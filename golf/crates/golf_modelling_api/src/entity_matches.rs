/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which faces, edges and vertices of two parts correspond, and lookups of them in either
//! direction by the handles each part gave out when they were compared.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::str::FromStr;
use std::sync::Arc;

use golf_core::geometry::Key;
use golf_core::part::Edge;
use golf_core::part::Face;
use golf_core::part::PartKey;
use golf_core::part::PartStreamKey;
use golf_core::part::StableId;
use golf_core::part::Tracked;
use golf_core::part::TrackedId;
use golf_core::part::TrackedKind;
use golf_core::part::TrackingError;
use golf_core::part::TrackingTable;
use golf_core::part::Vertex;
use golf_ops::CompareError;
use golf_ops::ComparisonIssueCode;
use golf_ops::EntityComparison;
use golf_ops::EntityKey;
use golf_ops::EntityPairKeys;
use golf_ops::UncertainReason;
use golf_spaces::Isometry3;
use golf_spaces::Tolerance;

use crate::ErrorKind;
use crate::Location;
use crate::ModelError;
use crate::ModellingEdge;
use crate::ModellingFace;
use crate::ModellingVertex;
use crate::Part;
use crate::Result;
use crate::ShapeList;
use crate::topology::HandleIdentity;
use crate::topology::Loaded;
use crate::topology::TrackedHandle;

const OPERATION: &str = "compare_entities";
const SAVED_MATCHES_HEADER: &[u8] = b"GOLFMATCHES\x02";

/// How [`Part::compare_entities`] places and compares two parts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompareOptions {
    /// Maps points of the second part into the first part's frame. `None` fits a rigid
    /// alignment; [`Location::IDENTITY`] compares the parts where they are.
    pub transform: Option<Location>,
    /// How far apart two records may be and still coincide, for fitting and for the comparison.
    /// [`Tolerance::Default`] is 1e-6 mm, or the rounding of both parts' largest coordinate where
    /// that is larger.
    pub tolerance: Tolerance,
    /// Compare every body, sheet and wireframe of both parts, rather than each part's product.
    pub all_owners: bool,
    /// Include freeform geometry when fitting the transform. All geometry is compared either way.
    pub include_freeform: bool,
}

/// Which part of a comparison a [`MatchIssue`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MatchSide {
    /// The part `compare_entities` was called on.
    Before,
    /// The part it was compared with.
    After,
    /// The comparison as a whole.
    Both,
}

impl MatchSide {
    /// `"before"`, `"after"` or `"both"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
            Self::Both => "both",
        }
    }
}

impl FromStr for MatchSide {
    type Err = ModelError;

    /// The side [`as_str`](Self::as_str) writes as `text`.
    fn from_str(text: &str) -> Result<Self> {
        [Self::Before, Self::After, Self::Both]
            .into_iter()
            .find(|side| side.as_str() == text)
            .ok_or_else(|| ModelError::invalid("match_side", format!("no side is called {text:?}")))
    }
}

/// What kind of diagnostic a [`MatchIssue`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MatchIssueCode {
    /// Several alignments score the same, or the best is free to move; the first ranked was
    /// used.
    AmbiguousAlignment,
    /// The fitted alignment leaves matched points further apart than the tolerance.
    AlignmentResidual,
    /// Fitting reached a work limit, so a better alignment may exist.
    SearchLimit,
    /// Records may share an area or length too small to tell from rounding and the tolerance.
    Sliver,
    /// Records' surfaces or curves could not be shown to be one or distinct.
    UnprovenSupport,
    /// A record's geometry, bounds or trim could not be read or tested.
    Unreadable,
    /// The error of the fitted alignment could change whether records match.
    PoseResidual,
}

impl MatchIssueCode {
    const ALL: [Self; 7] = [
        Self::AmbiguousAlignment,
        Self::AlignmentResidual,
        Self::SearchLimit,
        Self::Sliver,
        Self::UnprovenSupport,
        Self::Unreadable,
        Self::PoseResidual,
    ];

    /// The code in snake case, such as `"ambiguous_alignment"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AmbiguousAlignment => ComparisonIssueCode::AmbiguousAlignment.as_str(),
            Self::AlignmentResidual => ComparisonIssueCode::AlignmentResidual.as_str(),
            Self::SearchLimit => ComparisonIssueCode::SearchLimit.as_str(),
            Self::Sliver => UncertainReason::Sliver.as_str(),
            Self::UnprovenSupport => UncertainReason::UnprovenSupport.as_str(),
            Self::Unreadable => UncertainReason::Unreadable.as_str(),
            Self::PoseResidual => UncertainReason::PoseResidual.as_str(),
        }
    }

    fn of_reason(reason: UncertainReason) -> Self {
        match reason {
            UncertainReason::Sliver => Self::Sliver,
            UncertainReason::UnprovenSupport => Self::UnprovenSupport,
            UncertainReason::Unreadable => Self::Unreadable,
            UncertainReason::PoseResidual => Self::PoseResidual,
        }
    }

    fn of_comparison(code: ComparisonIssueCode) -> Self {
        match code {
            ComparisonIssueCode::AmbiguousAlignment => Self::AmbiguousAlignment,
            ComparisonIssueCode::AlignmentResidual => Self::AlignmentResidual,
            ComparisonIssueCode::SearchLimit => Self::SearchLimit,
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Self::Sliver => "they may share an area or length too small to tell from the tolerance",
            Self::UnprovenSupport => {
                "their surfaces or curves could not be shown to be one or distinct"
            }
            Self::Unreadable => "a record's geometry, bounds or trim could not be read",
            Self::PoseResidual => "the error of the fitted alignment could change the result",
            Self::AmbiguousAlignment | Self::AlignmentResidual | Self::SearchLimit => "",
        }
    }
}

impl FromStr for MatchIssueCode {
    type Err = ModelError;

    /// The code [`as_str`](Self::as_str) writes as `text`.
    fn from_str(text: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|code| code.as_str() == text)
            .ok_or_else(|| {
                ModelError::invalid("match_issue_code", format!("no issue code is {text:?}"))
            })
    }
}

/// A diagnostic of an [`EntityMatches`], with the records of one side it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchIssue {
    /// What kind of diagnostic it is.
    pub code: MatchIssueCode,
    /// The diagnostic as a sentence.
    pub message: String,
    /// The side whose records the selections hold; [`MatchSide::Both`] for the comparison as a
    /// whole, with empty selections.
    pub side: MatchSide,
    /// The faces of `side` the diagnostic is about, as they were when the parts were compared.
    pub faces: ShapeList<ModellingFace>,
    /// The edges of `side` the diagnostic is about.
    pub edges: ShapeList<ModellingEdge>,
    /// The vertices of `side` the diagnostic is about.
    pub vertices: ShapeList<ModellingVertex>,
}

/// The records of one side of an [`EntityMatches`] that were searched completely and match
/// nothing, in key order, as they were when the parts were compared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnmatchedEntities {
    /// The faces.
    pub faces: ShapeList<ModellingFace>,
    /// The edges.
    pub edges: ShapeList<ModellingEdge>,
    /// The vertices.
    pub vertices: ShapeList<ModellingVertex>,
}

/// One side's records of one kind that were compared, in key order: the row of a record is its
/// place here.
#[derive(Debug)]
struct Rows<T: Tracked> {
    keys: Vec<Key<T>>,
    ids: Vec<StableId<T>>,
    index: BTreeMap<Key<T>, u32>,
    /// Rows whose counterparts could not be searched for, which no lookup can answer.
    unsearched: BTreeSet<u32>,
    /// For a side bound after a save, each row's record in the bound part where it still has the
    /// same identity there and no other record does.
    bound: Vec<Option<Key<T>>>,
}

impl<T: Tracked> Clone for Rows<T> {
    fn clone(&self) -> Self {
        Self {
            keys: self.keys.clone(),
            ids: self.ids.clone(),
            index: self.index.clone(),
            unsearched: self.unsearched.clone(),
            bound: self.bound.clone(),
        }
    }
}

impl<T: Tracked> Rows<T> {
    /// The rows of the records `ids` names, each a record of `table`.
    fn of(table: &TrackingTable, ids: &BTreeSet<StableId<T>>) -> Result<Self> {
        let rows = table
            .tracked::<T>()
            .filter(|(_, id)| ids.contains(id))
            .collect::<Vec<_>>();
        if rows.len() != ids.len() {
            return Err(ModelError::new(
                ErrorKind::Failed,
                OPERATION,
                format!("a compared {} has no record in its part", T::KIND),
            ));
        }
        let (keys, ids): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let index = keys
            .iter()
            .enumerate()
            .map(|(row, &key)| (key, row as u32))
            .collect();
        Ok(Self {
            keys,
            ids,
            index,
            unsearched: BTreeSet::new(),
            bound: Vec::new(),
        })
    }

    fn len(&self) -> u32 {
        self.keys.len() as u32
    }

    /// Notes each row's record in `part`, bound to a side whose identities `table` holds, where
    /// the row's identity there leads to that one record with the same identity.
    fn bind(&mut self, table: &TrackingTable, part: &golf_core::part::Part) {
        self.bound = self
            .ids
            .iter()
            .map(|&id| {
                match part.resolve(TrackedId {
                    issuer: table.revision(),
                    id,
                }) {
                    Ok(keys) => match keys.as_slice() {
                        &[key] if part.stable_id(key) == Ok(id) => Some(key),
                        _ => None,
                    },
                    Err(_) => None,
                }
            })
            .collect();
    }
}

/// The records of one kind of both sides, and which correspond.
#[derive(Debug)]
struct KindMatches<T: Tracked> {
    rows: [Rows<T>; 2],
    /// Pairs of rows, before then after, sorted and distinct.
    pairs: Vec<[u32; 2]>,
    /// For each side, each row's partners on the other side, sorted.
    partners: [Vec<Vec<u32>>; 2],
    /// Pairs of rows whose correspondence could not be decided, sorted and distinct.
    uncertain: Vec<[u32; 2]>,
    /// For each side, each row's possible partners on the other side, sorted.
    possible: [Vec<Vec<u32>>; 2],
}

impl<T: Tracked> Clone for KindMatches<T> {
    fn clone(&self) -> Self {
        Self {
            rows: self.rows.clone(),
            pairs: self.pairs.clone(),
            partners: self.partners.clone(),
            uncertain: self.uncertain.clone(),
            possible: self.possible.clone(),
        }
    }
}

impl<T: Tracked> KindMatches<T> {
    fn new(rows: [Rows<T>; 2], pairs: Vec<[u32; 2]>, uncertain: Vec<[u32; 2]>) -> Result<Self> {
        let Indexed { pairs, partners } = Indexed::of(&rows, pairs)?;
        let Indexed {
            pairs: uncertain,
            partners: possible,
        } = Indexed::of(&rows, uncertain)?;
        Ok(Self {
            rows,
            pairs,
            partners,
            uncertain,
            possible,
        })
    }

    /// Whether the comparison decided every match of every row.
    fn decided(&self) -> bool {
        self.uncertain.is_empty() && self.rows.iter().all(|rows| rows.unsearched.is_empty())
    }
}

/// Pairs of rows sorted and distinct, with each side's partners of each row, sorted.
struct Indexed {
    pairs: Vec<[u32; 2]>,
    partners: [Vec<Vec<u32>>; 2],
}

impl Indexed {
    fn of<T: Tracked>(rows: &[Rows<T>; 2], mut pairs: Vec<[u32; 2]>) -> Result<Self> {
        pairs.sort_unstable();
        pairs.dedup();
        let mut partners = rows
            .each_ref()
            .map(|rows| vec![Vec::new(); rows.len() as usize]);
        for pair in &pairs {
            for side in 0..2 {
                partners[side]
                    .get_mut(pair[side] as usize)
                    .ok_or_else(|| crate::pickle::decode_error("a pair names no compared record"))?
                    .push(pair[1 - side]);
            }
        }
        partners[1].iter_mut().for_each(|rows| rows.sort_unstable());
        Ok(Self { pairs, partners })
    }
}

/// A record kind an [`EntityMatches`] compares.
trait Compared: Tracked + Sized {
    type Handle: TrackedHandle<Record = Self>;

    fn of(matches: &EntityMatches) -> &KindMatches<Self>;
}

impl Compared for Face {
    type Handle = ModellingFace;

    fn of(matches: &EntityMatches) -> &KindMatches<Self> {
        &matches.faces
    }
}

impl Compared for Edge {
    type Handle = ModellingEdge;

    fn of(matches: &EntityMatches) -> &KindMatches<Self> {
        &matches.edges
    }
}

impl Compared for Vertex {
    type Handle = ModellingVertex;

    fn of(matches: &EntityMatches) -> &KindMatches<Self> {
        &matches.vertices
    }
}

/// One part of a comparison: its identities when compared, and the part its handles are used
/// on.
#[derive(Clone, Debug)]
struct Side {
    table: Arc<TrackingTable>,
    /// The history the side's handles are bound to, or were last bound to while detached.
    binding: PartStreamKey,
    bound: bool,
    /// The version of the part a side was bound to after a save.
    bound_at: Option<PartKey>,
    /// The table's history and each history restored from it, directly or through other
    /// restores, that a part bound to this side descends from. Each numbers the identities it
    /// shares with the table as the table does.
    restores: BTreeSet<PartStreamKey>,
}

impl Side {
    fn new(table: Arc<TrackingTable>) -> Self {
        let stream = table.revision().stream();
        Self {
            table,
            binding: stream,
            bound: true,
            bound_at: None,
            restores: BTreeSet::from([stream]),
        }
    }

    /// The identity `found` as the table numbers it: under the table's version where `found`
    /// was given out by a history of [`restores`](Self::restores).
    fn resolve<T: Tracked>(
        &self,
        found: TrackedId<T>,
    ) -> std::result::Result<Vec<Key<T>>, TrackingError> {
        let issuer = match self.restores.contains(&found.issuer.stream()) {
            true => self.table.revision(),
            false => found.issuer,
        };
        self.table.resolve(TrackedId {
            issuer,
            id: found.id,
        })
    }

    /// The handle of `row`: the record compared, or where the side was bound after a save, the
    /// bound part's own handle of it while that part keeps its identity.
    fn handle<T: Compared>(&self, rows: &Rows<T>, row: u32) -> T::Handle {
        let compared = self.table.revision();
        let id = rows.ids[row as usize];
        let (read_at, key) = match (self.bound_at, rows.bound.get(row as usize)) {
            (Some(at), Some(&Some(key))) => (at, key),
            _ => (compared, rows.keys[row as usize]),
        };
        let loaded = Some(Loaded::compared(
            TrackedId {
                issuer: compared,
                id,
            },
            self.binding,
            self.bound,
        ));
        T::Handle::bound_as(read_at, key, id, loaded)
    }
}

/// The rows of each kind a diagnostic is about, on its side.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct IssueRows {
    code: String,
    message: String,
    side: String,
    faces: Vec<u32>,
    edges: Vec<u32>,
    vertices: Vec<u32>,
}

/// Which faces, edges and vertices of two parts correspond, from
/// [`Part::compare_entities`]: faces that share area on one surface facing the same way, edges
/// that share length on one curve, and vertices at one position.
///
/// It holds no part and no geometry, only the identities each part gave out when they were
/// compared. Lookups return those handles; `resolve(part)` follows them through later edits.
#[derive(Clone, Debug)]
pub struct EntityMatches {
    transform: Location,
    ambiguous: bool,
    sides: [Side; 2],
    faces: KindMatches<Face>,
    edges: KindMatches<Edge>,
    vertices: KindMatches<Vertex>,
    /// For each edge pair, whether the edges run the same way along each stretch they share,
    /// where known.
    edge_directions: Vec<Vec<Option<bool>>>,
    issue_rows: Vec<IssueRows>,
    issues: Vec<MatchIssue>,
}

impl Part {
    /// Which faces, edges and vertices of this part and `after` correspond, with `after` placed
    /// as `options` says.
    ///
    /// Faces correspond where they lie on one surface, face the same way and share positive area;
    /// edges where they lie on one curve and share positive length, either way along it; vertices
    /// where they are at one position. Each part's product is compared, or every owner with
    /// [`CompareOptions::all_owners`]. Neither part changes.
    ///
    /// # Errors
    ///
    /// - [`Alignment`](ErrorKind::Alignment) where fitting finds no usable alignment, including
    ///   where either part has nothing to compare.
    /// - [`Untracked`](ErrorKind::Untracked) where an edit could not say what a product owner
    ///   became.
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where a part's geometry is not finite,
    ///   and [`Failed`](ErrorKind::Failed) where a record cannot be read.
    pub fn compare_entities(&self, after: &Part, options: CompareOptions) -> Result<EntityMatches> {
        let scoped = match options.all_owners {
            true => [self, after],
            false => [
                self.product_part_for(OPERATION)?,
                after.product_part_for(OPERATION)?,
            ],
        };
        let pose = match options.transform {
            Some(transform) => golf_ops::ComparePose::Given(transform.pose()),
            None if options.include_freeform => golf_ops::ComparePose::FitFreeform,
            None => golf_ops::ComparePose::Fit,
        };
        compare_in_scope([self, after], scoped, pose, options.tolerance)
    }
}

/// The matches of the records of `scoped`, each a part holding some owners of the matching part
/// of `parts` with their ids, as `pose` places them. Lookups give handles on `parts`.
pub(crate) fn compare_in_scope(
    parts: [&Part; 2],
    scoped: [&Part; 2],
    pose: golf_ops::ComparePose,
    tolerance: Tolerance,
) -> Result<EntityMatches> {
    let comparison = golf_ops::compare_entities(
        scoped[0].part(),
        scoped[1].part(),
        golf_ops::CompareOptions { pose, tolerance },
    )
    .map_err(|error| match error {
        CompareError::Alignment(failure) => {
            let limit = match failure.work.exhausted() {
                true => " The search for an alignment reached its work limit.",
                false => "",
            };
            ModelError::new(
                ErrorKind::Alignment,
                OPERATION,
                format!("{}{limit}", failure.reason),
            )
        }
        CompareError::Op(error) => ModelError::kernel(OPERATION, error, &[]),
    })?;
    EntityMatches::new(parts.map(Part::part), scoped.map(Part::part), comparison)
}

/// The rows of one kind of a comparison's two sides, and for each side the row of each record
/// of the scoped part compared.
struct ScopedRows<T: Tracked> {
    rows: [Rows<T>; 2],
    scoped: [BTreeMap<Key<T>, u32>; 2],
}

fn rows_of<T: Tracked>(
    tables: &[Arc<TrackingTable>; 2],
    scoped: [&golf_core::part::Part; 2],
) -> Result<ScopedRows<T>> {
    let mut rows = Vec::with_capacity(2);
    let mut scoped_rows = Vec::with_capacity(2);
    for (table, scoped) in tables.iter().zip(scoped) {
        let ids = scoped.tracked::<T>().map(|(_, id)| id).collect();
        let side = Rows::of(table, &ids)?;
        let by_id = side
            .ids
            .iter()
            .enumerate()
            .map(|(row, &id)| (id, row as u32))
            .collect::<BTreeMap<_, _>>();
        scoped_rows.push(
            scoped
                .tracked::<T>()
                .map(|(key, id)| (key, by_id[&id]))
                .collect::<BTreeMap<_, _>>(),
        );
        rows.push(side);
    }
    Ok(ScopedRows {
        rows: two(rows)?,
        scoped: two(scoped_rows)?,
    })
}

/// The two sides of `sides`, the first part's first.
fn two<T>(sides: Vec<T>) -> Result<[T; 2]> {
    sides
        .try_into()
        .map_err(|_| crate::pickle::decode_error("a comparison has two sides"))
}

/// The row of each side's record of `keys`.
fn pair_rows<T: Tracked>(maps: &[BTreeMap<Key<T>, u32>; 2], keys: [Key<T>; 2]) -> Result<[u32; 2]> {
    let row = |side: usize| {
        maps[side].get(&keys[side]).copied().ok_or_else(|| {
            crate::topology::failed(OPERATION, "a match names a record of no compared part")
        })
    };
    Ok([row(0)?, row(1)?])
}

/// Each side's rows an uncertain pair or unsearched record makes incomplete, by reason.
#[derive(Default)]
struct Undecided {
    rows: BTreeMap<(MatchIssueCode, usize), [BTreeSet<u32>; 3]>,
    pairs: BTreeMap<MatchIssueCode, usize>,
}

impl EntityMatches {
    fn new(
        parts: [&golf_core::part::Part; 2],
        scoped: [&golf_core::part::Part; 2],
        comparison: EntityComparison,
    ) -> Result<Self> {
        let tables = parts.map(|part| {
            Arc::new(part.tracking_table(&[
                TrackedKind::Vertex,
                TrackedKind::Edge,
                TrackedKind::Face,
            ]))
        });
        let ScopedRows {
            rows: face_rows,
            scoped: face_maps,
        } = rows_of::<Face>(&tables, scoped)?;
        let ScopedRows {
            rows: edge_rows,
            scoped: edge_maps,
        } = rows_of::<Edge>(&tables, scoped)?;
        let ScopedRows {
            rows: vertex_rows,
            scoped: vertex_maps,
        } = rows_of::<Vertex>(&tables, scoped)?;
        let faces = comparison
            .faces
            .iter()
            .map(|pair| pair_rows(&face_maps, pair.keys))
            .collect::<Result<Vec<_>>>()?;
        let mut edges = comparison
            .edges
            .iter()
            .map(|pair| {
                let directions = pair.spans.iter().map(|span| span.same_direction).collect();
                Ok((pair_rows(&edge_maps, pair.keys)?, directions))
            })
            .collect::<Result<Vec<([u32; 2], Vec<Option<bool>>)>>>()?;
        edges.sort_by_key(|(rows, _)| *rows);
        edges.dedup_by_key(|(rows, _)| *rows);
        let vertices = comparison
            .vertices
            .iter()
            .map(|&keys| pair_rows(&vertex_maps, keys))
            .collect::<Result<Vec<_>>>()?;

        let mut undecided = Undecided::default();
        let mut uncertain: [Vec<[u32; 2]>; 3] = Default::default();
        for pair in &comparison.uncertain {
            let code = MatchIssueCode::of_reason(pair.reason);
            *undecided.pairs.entry(code).or_default() += 1;
            let (kind, rows) = match pair.keys {
                EntityPairKeys::Face(keys) => (0, pair_rows(&face_maps, keys)?),
                EntityPairKeys::Edge(keys) => (1, pair_rows(&edge_maps, keys)?),
                EntityPairKeys::Vertex(keys) => (2, pair_rows(&vertex_maps, keys)?),
            };
            uncertain[kind].push(rows);
            for (side, row) in rows.into_iter().enumerate() {
                undecided.rows.entry((code, side)).or_default()[kind].insert(row);
            }
        }
        let mut unsearched: [[BTreeSet<u32>; 3]; 2] = Default::default();
        for entity in &comparison.unsearched {
            let code = MatchIssueCode::of_reason(entity.reason);
            let side = entity.side.min(1);
            let (kind, row) = match entity.key {
                EntityKey::Face(key) => (0, face_maps[side].get(&key)),
                EntityKey::Edge(key) => (1, edge_maps[side].get(&key)),
                EntityKey::Vertex(key) => (2, vertex_maps[side].get(&key)),
            };
            let row = *row.ok_or_else(|| {
                crate::topology::failed(OPERATION, "an unsearched record of no compared part")
            })?;
            unsearched[side][kind].insert(row);
            undecided.rows.entry((code, side)).or_default()[kind].insert(row);
        }

        let ambiguous = matches!(
            comparison.pose,
            golf_ops::PoseEvidence::Fitted {
                status: golf_ops::MatchStatus::Ambiguous,
                ..
            }
        );
        let mut issue_rows = comparison
            .issues
            .iter()
            .map(|issue| IssueRows {
                code: MatchIssueCode::of_comparison(issue.code)
                    .as_str()
                    .to_owned(),
                message: issue.message.clone(),
                side: MatchSide::Both.as_str().to_owned(),
                faces: Vec::new(),
                edges: Vec::new(),
                vertices: Vec::new(),
            })
            .collect::<Vec<_>>();
        let ambiguity_noted = comparison
            .issues
            .iter()
            .any(|issue| issue.code == ComparisonIssueCode::AmbiguousAlignment);
        if ambiguous && !ambiguity_noted {
            issue_rows.insert(
                0,
                IssueRows {
                    code: MatchIssueCode::AmbiguousAlignment.as_str().to_owned(),
                    message: "several alignments fit the parts equally well, or the best is free \
                              to move; the first ranked was used"
                        .to_owned(),
                    side: MatchSide::Both.as_str().to_owned(),
                    faces: Vec::new(),
                    edges: Vec::new(),
                    vertices: Vec::new(),
                },
            );
        }
        let mut face_rows = face_rows;
        let mut edge_rows = edge_rows;
        let mut vertex_rows = vertex_rows;
        for (side, [faces, edges, vertices]) in unsearched.into_iter().enumerate() {
            face_rows[side].unsearched = faces;
            edge_rows[side].unsearched = edges;
            vertex_rows[side].unsearched = vertices;
        }
        for ((code, side), [faces, edges, vertices]) in undecided.rows {
            let pairs = undecided.pairs.get(&code).copied().unwrap_or(0);
            let what = match pairs {
                0 => "some records could not be searched".to_owned(),
                1 => "1 pair of records could not be decided".to_owned(),
                n => format!("{n} pairs of records could not be decided"),
            };
            issue_rows.push(IssueRows {
                code: code.as_str().to_owned(),
                message: format!("{what}: {}", code.reason()),
                side: [MatchSide::Before, MatchSide::After][side]
                    .as_str()
                    .to_owned(),
                faces: faces.into_iter().collect(),
                edges: edges.into_iter().collect(),
                vertices: vertices.into_iter().collect(),
            });
        }

        let sides = tables.map(Side::new);
        let (edges, edge_directions): (Vec<_>, Vec<_>) = edges.into_iter().unzip();
        let [face_uncertain, edge_uncertain, vertex_uncertain] = uncertain;
        let transform = Location::from_pose(*comparison.after_to_before.raw())?;
        let mut matches = Self {
            transform,
            ambiguous,
            sides,
            faces: KindMatches::new(face_rows, faces, face_uncertain)?,
            edges: KindMatches::new(edge_rows, edges, edge_uncertain)?,
            vertices: KindMatches::new(vertex_rows, vertices, vertex_uncertain)?,
            edge_directions,
            issue_rows,
            issues: Vec::new(),
        };
        matches.issues = matches.bound_issues()?;
        Ok(matches)
    }

    /// The transform that maps points of the second part into the first part's frame: the one
    /// given, or the alignment fitting chose.
    pub fn transform(&self) -> Location {
        self.transform
    }

    /// Whether fitting found several equally good alignments, or a best one free to move, and
    /// used the first ranked. Never for a given transform.
    pub fn ambiguous(&self) -> bool {
        self.ambiguous
    }

    /// Whether every record compared was searched completely, so that no lookup can raise
    /// [`IncompleteMatch`](ErrorKind::IncompleteMatch). Ambiguity alone does not make a
    /// comparison incomplete.
    pub fn complete(&self) -> bool {
        self.faces.decided() && self.edges.decided() && self.vertices.decided()
    }

    /// The comparison's diagnostics: an ambiguous alignment, how well the alignment fits, and
    /// the records of each side whose matches could not be decided.
    pub fn issues(&self) -> &[MatchIssue] {
        &self.issues
    }

    /// The faces of the second part that share area with any of `faces`, faces of the first
    /// part, each once in key order.
    ///
    /// # Errors
    ///
    /// As [`forward_vertices`](Self::forward_vertices).
    pub fn forward_faces(&self, faces: &[ModellingFace]) -> Result<ShapeList<ModellingFace>> {
        self.lookup(0, faces, "forward_faces")
    }

    /// The edges of the second part that share length with any of `edges`, edges of the first
    /// part, each once in key order.
    ///
    /// # Errors
    ///
    /// As [`forward_vertices`](Self::forward_vertices).
    pub fn forward_edges(&self, edges: &[ModellingEdge]) -> Result<ShapeList<ModellingEdge>> {
        self.lookup(0, edges, "forward_edges")
    }

    /// The vertices of the second part at the position of any of `vertices`, vertices of the
    /// first part, each once in key order.
    ///
    /// A handle names what its identity led to when the parts were compared; a result is a
    /// handle as the second part gave it out then. A handle of a record removed by then gives
    /// nothing.
    ///
    /// # Errors
    ///
    /// - [`WrongPart`](ErrorKind::WrongPart) where a handle is not of the first part, or of the
    ///   part it was bound to after a save.
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where a handle's identity was given out
    ///   after the comparison, or names only records outside the owners compared.
    /// - [`Untracked`](ErrorKind::Untracked) where an edit could not say what a handle's record
    ///   became.
    /// - [`IncompleteMatch`](ErrorKind::IncompleteMatch) where the comparison could not decide
    ///   every match of a handle's records, naming those handles.
    pub fn forward_vertices(
        &self,
        vertices: &[ModellingVertex],
    ) -> Result<ShapeList<ModellingVertex>> {
        self.lookup(0, vertices, "forward_vertices")
    }

    /// The faces of the first part that share area with any of `faces`, faces of the second
    /// part, each once in key order.
    ///
    /// # Errors
    ///
    /// As [`forward_vertices`](Self::forward_vertices), with the parts swapped.
    pub fn reverse_faces(&self, faces: &[ModellingFace]) -> Result<ShapeList<ModellingFace>> {
        self.lookup(1, faces, "reverse_faces")
    }

    /// The edges of the first part that share length with any of `edges`, edges of the second
    /// part, each once in key order.
    ///
    /// # Errors
    ///
    /// As [`forward_vertices`](Self::forward_vertices), with the parts swapped.
    pub fn reverse_edges(&self, edges: &[ModellingEdge]) -> Result<ShapeList<ModellingEdge>> {
        self.lookup(1, edges, "reverse_edges")
    }

    /// The vertices of the first part at the position of any of `vertices`, vertices of the
    /// second part, each once in key order.
    ///
    /// # Errors
    ///
    /// As [`forward_vertices`](Self::forward_vertices), with the parts swapped.
    pub fn reverse_vertices(
        &self,
        vertices: &[ModellingVertex],
    ) -> Result<ShapeList<ModellingVertex>> {
        self.lookup(1, vertices, "reverse_vertices")
    }

    /// The first part's faces, edges and vertices that were searched completely and match
    /// nothing.
    pub fn unmatched_before(&self) -> UnmatchedEntities {
        self.unmatched(0)
    }

    /// The second part's faces, edges and vertices that were searched completely and match
    /// nothing.
    pub fn unmatched_after(&self) -> UnmatchedEntities {
        self.unmatched(1)
    }

    /// The history each side's handles are bound to, first part first: the part it was compared
    /// or loaded with, or while detached the one it was last bound to.
    #[doc(hidden)]
    pub fn saved_history_tokens(&self) -> [String; 2] {
        self.sides.each_ref().map(|side| side.binding.to_string())
    }

    fn unmatched(&self, side: usize) -> UnmatchedEntities {
        UnmatchedEntities {
            faces: self.unmatched_of::<Face>(side),
            edges: self.unmatched_of::<Edge>(side),
            vertices: self.unmatched_of::<Vertex>(side),
        }
    }

    fn unmatched_of<T: Compared>(&self, side: usize) -> ShapeList<T::Handle> {
        let kind = T::of(self);
        let rows = &kind.rows[side];
        (0..rows.len())
            .filter(|row| {
                kind.partners[side][*row as usize].is_empty()
                    && kind.possible[side][*row as usize].is_empty()
                    && !rows.unsearched.contains(row)
            })
            .map(|row| self.sides[side].handle(rows, row))
            .collect()
    }

    fn lookup<H>(&self, from: usize, handles: &[H], operation: &'static str) -> Result<ShapeList<H>>
    where
        H: TrackedHandle,
        H::Record: Compared<Handle = H>,
    {
        let kind = H::Record::of(self);
        let rows = &kind.rows[from];
        let mut found = BTreeSet::new();
        let mut incomplete = Vec::new();
        let mut possible = Vec::new();
        for handle in handles {
            let selection: crate::EntityHandle = (*handle).into();
            let id = selection.debug_record_key();
            let keys = self.table_keys(from, handle, operation)?;
            let chosen = keys
                .iter()
                .filter_map(|key| rows.index.get(key).copied())
                .collect::<Vec<_>>();
            if chosen.is_empty() && !keys.is_empty() {
                return Err(ModelError::invalid(
                    operation,
                    format!(
                        "{id} is not among the owners compared; compare with all_owners, or \
                         choose its owner, to include it"
                    ),
                )
                .selection(selection));
            }
            found.extend(
                chosen
                    .iter()
                    .flat_map(|&row| kind.partners[from][row as usize].iter().copied()),
            );
            possible.push((
                selection,
                chosen
                    .iter()
                    .flat_map(|&row| kind.possible[from][row as usize].iter().copied())
                    .collect::<Vec<_>>(),
            ));
        }
        // An undecided pair leaves the result incomplete only where its partner is not already
        // a match of the lookup.
        for (id, rows) in possible {
            if rows.iter().any(|row| !found.contains(row)) && !incomplete.contains(&id) {
                incomplete.push(id);
            }
        }
        if !incomplete.is_empty() {
            return Err(ModelError::new(
                ErrorKind::IncompleteMatch,
                operation,
                "the comparison could not decide every match of these records; issues() says why",
            )
            .selections(incomplete));
        }
        let to = 1 - from;
        Ok(found
            .into_iter()
            .map(|row| self.sides[to].handle(&kind.rows[to], row))
            .collect())
    }

    /// The records of side `from`, when the parts were compared, that `handle` names.
    fn table_keys<H: TrackedHandle>(
        &self,
        from: usize,
        handle: &H,
        operation: &'static str,
    ) -> Result<Vec<Key<H::Record>>> {
        let side = &self.sides[from];
        let selection: crate::EntityHandle = (*handle).into();
        let id = selection.debug_record_key();
        let HandleIdentity {
            read_at,
            tracked,
            loaded,
        } = handle.identity();
        let home = crate::topology::home(read_at, loaded);
        let on_side = match side.bound {
            true => home == Some(side.binding),
            false => {
                home.is_none() && loaded.map_or(read_at.stream(), |l| l.stream) == side.binding
            }
        };
        if !on_side {
            let name = ["first", "second"][from];
            return Err(ModelError::new(
                ErrorKind::WrongPart,
                operation,
                format!("{id} is not a handle of the {name} part compared"),
            )
            .selection(selection));
        }
        let own = TrackedId {
            issuer: read_at,
            id: tracked,
        };
        // A loaded handle whose identity differs from the one it was saved as was given the one
        // record its saved identity led to on loading: the saved identity is what was selected.
        let found = match loaded
            .map(|loaded| loaded.saved)
            .filter(|saved| *saved != own)
        {
            Some(saved) => match side.resolve(saved) {
                Err(TrackingError::ForeignPart { .. } | TrackingError::NotInherited { .. }) => {
                    side.resolve(own)
                }
                found => found,
            },
            None => side.resolve(own),
        };
        found.map_err(|error| match error {
            TrackingError::ForeignPart { .. } | TrackingError::NotInherited { .. } => {
                ModelError::invalid(
                    operation,
                    format!(
                        "{id} was given out after the parts were compared; look up handles \
                         selected before compare_entities"
                    ),
                )
                .selection(selection)
            }
            error => crate::topology::tracking_error(operation, id, error).selection(selection),
        })
    }

    fn bound_issues(&self) -> Result<Vec<MatchIssue>> {
        self.issue_rows
            .iter()
            .map(|issue| {
                let side = MatchSide::from_str(&issue.side)
                    .map_err(|_| crate::pickle::decode_error("an issue's side is not a side"))?;
                let select = |rows: &[u32], kind: usize| -> Result<()> {
                    let count = match kind {
                        0 => self.faces.rows.get(side_index(side)).map(Rows::len),
                        1 => self.edges.rows.get(side_index(side)).map(Rows::len),
                        _ => self.vertices.rows.get(side_index(side)).map(Rows::len),
                    };
                    match rows
                        .iter()
                        .all(|&row| count.is_some_and(|count| row < count))
                    {
                        true => Ok(()),
                        false => Err(crate::pickle::decode_error(
                            "an issue names no compared record",
                        )),
                    }
                };
                select(&issue.faces, 0)?;
                select(&issue.edges, 1)?;
                select(&issue.vertices, 2)?;
                Ok(MatchIssue {
                    code: MatchIssueCode::from_str(&issue.code).map_err(|_| {
                        crate::pickle::decode_error("an issue's code is not an issue code")
                    })?,
                    message: issue.message.clone(),
                    side,
                    faces: self.issue_handles::<Face>(side, &issue.faces),
                    edges: self.issue_handles::<Edge>(side, &issue.edges),
                    vertices: self.issue_handles::<Vertex>(side, &issue.vertices),
                })
            })
            .collect()
    }

    fn issue_handles<T: Compared>(&self, side: MatchSide, rows: &[u32]) -> ShapeList<T::Handle> {
        let side = side_index(side);
        match self.sides.get(side) {
            Some(found) => rows
                .iter()
                .map(|&row| found.handle(&T::of(self).rows[side], row))
                .collect(),
            None => ShapeList::default(),
        }
    }
}

/// The index of a side's records, or 2 for [`MatchSide::Both`], which has none.
fn side_index(side: MatchSide) -> usize {
    match side {
        MatchSide::Before => 0,
        MatchSide::After => 1,
        MatchSide::Both => 2,
    }
}

/// An [`EntityMatches`] as [`EntityMatches::saved`] writes it.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedMatches {
    translation: [f64; 3],
    rotation: [f64; 4],
    ambiguous: bool,
    sides: [SavedSide; 2],
    faces: Vec<[u32; 2]>,
    edges: Vec<[u32; 2]>,
    edge_directions: Vec<Vec<Option<bool>>>,
    vertices: Vec<[u32; 2]>,
    /// Undecided pairs of faces, edges and vertices.
    uncertain: [Vec<[u32; 2]>; 3],
    issues: Vec<IssueRows>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedSide {
    table: TrackingTable,
    binding: PartStreamKey,
    restores: BTreeSet<PartStreamKey>,
    faces: SavedRows,
    edges: SavedRows,
    vertices: SavedRows,
}

/// Whether `current` is `compared` or a later version of its history, or was restored, through
/// saves only, from one of them.
fn holds_version(current: &golf_core::part::Part, compared: PartKey) -> bool {
    let key = current.key();
    if key.stream() == compared.stream() {
        return key.version() >= compared.version();
    }
    current
        .ancestry()
        .iter()
        .rev()
        .take_while(|link| link.restored)
        .find(|link| link.source.stream() == compared.stream())
        .is_some_and(|link| link.source.version() >= compared.version())
}

/// One kind's rows of a side as identity numbers, with the rows that were not searched.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedRows {
    ids: Vec<u64>,
    unsearched: Vec<u32>,
}

impl SavedRows {
    fn of<T: Tracked>(rows: &Rows<T>) -> Self {
        Self {
            ids: rows.ids.iter().map(|id| id.value()).collect(),
            unsearched: rows.unsearched.iter().copied().collect(),
        }
    }

    fn rows<T: Tracked>(&self, table: &TrackingTable) -> Result<Rows<T>> {
        let ids = self
            .ids
            .iter()
            .map(|&id| StableId::new(id))
            .collect::<BTreeSet<_>>();
        let mut rows = match ids.len() == self.ids.len() {
            true => Rows::of(table, &ids)
                .map_err(|_| crate::pickle::decode_error("a saved row names no record"))?,
            false => return Err(crate::pickle::decode_error("a saved row is repeated")),
        };
        if rows
            .ids
            .iter()
            .map(|id| id.value())
            .ne(self.ids.iter().copied())
        {
            return Err(crate::pickle::decode_error("saved rows out of key order"));
        }
        if self.unsearched.iter().any(|&row| row >= rows.len()) {
            return Err(crate::pickle::decode_error(
                "an unsearched row names no record",
            ));
        }
        rows.unsearched = self.unsearched.iter().copied().collect();
        Ok(rows)
    }
}

impl EntityMatches {
    /// The comparison as bytes that [`from_saved`](Self::from_saved) and
    /// [`from_saved_in`](Self::from_saved_in) read. They hold each side's identities and the
    /// matches, and no geometry.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the bytes cannot be written.
    pub fn saved(&self) -> Result<Vec<u8>> {
        let pose = self.transform.pose();
        let side = |index: usize| SavedSide {
            table: (*self.sides[index].table).clone(),
            binding: self.sides[index].binding,
            restores: self.sides[index].restores.clone(),
            faces: SavedRows::of(&self.faces.rows[index]),
            edges: SavedRows::of(&self.edges.rows[index]),
            vertices: SavedRows::of(&self.vertices.rows[index]),
        };
        crate::pickle::encode(
            SAVED_MATCHES_HEADER,
            &SavedMatches {
                translation: pose.translation().to_array(),
                rotation: pose.rotation().to_array(),
                ambiguous: self.ambiguous,
                sides: [side(0), side(1)],
                faces: self.faces.pairs.clone(),
                edges: self.edges.pairs.clone(),
                edge_directions: self.edge_directions.clone(),
                vertices: self.vertices.pairs.clone(),
                uncertain: [
                    self.faces.uncertain.clone(),
                    self.edges.uncertain.clone(),
                    self.vertices.uncertain.clone(),
                ],
                issues: self.issue_rows.clone(),
            },
        )
    }

    /// The comparison [`saved`](Self::saved) wrote, with neither side bound to a part: lookups
    /// take handles read back without a part from the same save, and give such handles.
    ///
    /// # Errors
    ///
    /// [`Io`](ErrorKind::Io) where `bytes` is not a saved comparison.
    pub fn from_saved(bytes: &[u8]) -> Result<Self> {
        Self::from_saved_in(bytes, None, None)
    }

    /// The comparison [`saved`](Self::saved) wrote, with each side given a part bound to it:
    /// lookups on that side take and give handles of that part, the part restored from the same
    /// save. A side given no part stays detached, and a later save keeps its last binding.
    ///
    /// # Errors
    ///
    /// [`Io`](ErrorKind::Io) where `bytes` is not a saved comparison, and
    /// [`WrongPart`](ErrorKind::WrongPart) where a part was not restored from its side's part.
    pub fn from_saved_in(
        bytes: &[u8],
        before: Option<&Part>,
        after: Option<&Part>,
    ) -> Result<Self> {
        let saved: SavedMatches = crate::pickle::decode(SAVED_MATCHES_HEADER, bytes)?;
        let [first, second] = saved.sides;
        let mut sides = Vec::with_capacity(2);
        let mut faces = Vec::with_capacity(2);
        let mut edges = Vec::with_capacity(2);
        let mut vertices = Vec::with_capacity(2);
        for (index, (saved, part)) in [(first, before), (second, after)].into_iter().enumerate() {
            if let Some(part) = part
                && !crate::topology::saved_with(part.part(), saved.table.revision(), saved.binding)
            {
                let name = ["first", "second"][index];
                return Err(ModelError::new(
                    ErrorKind::WrongPart,
                    "load",
                    format!(
                        "the {name} part of a saved comparison was restored with a part \
                         it was not saved with"
                    ),
                ));
            }
            let mut face_rows = saved.faces.rows::<Face>(&saved.table)?;
            let mut edge_rows = saved.edges.rows::<Edge>(&saved.table)?;
            let mut vertex_rows = saved.vertices.rows::<Vertex>(&saved.table)?;
            if let Some(part) = part {
                face_rows.bind(&saved.table, part.part());
                edge_rows.bind(&saved.table, part.part());
                vertex_rows.bind(&saved.table, part.part());
            }
            faces.push(face_rows);
            edges.push(edge_rows);
            vertices.push(vertex_rows);
            let side = match part {
                None => Side {
                    table: Arc::new(saved.table),
                    binding: saved.binding,
                    bound: false,
                    bound_at: None,
                    restores: saved.restores,
                },
                Some(part) => {
                    let current = part.part();
                    if !holds_version(current, saved.table.revision()) {
                        let name = ["first", "second"][index];
                        return Err(ModelError::new(
                            ErrorKind::WrongPart,
                            "load",
                            format!(
                                "the {name} part of a saved comparison was restored from a save \
                                 older than the version compared"
                            ),
                        ));
                    }
                    let compared = saved.table.revision().stream();
                    let mut restores = saved.restores;
                    // The restores from the compared history to this one. `holds_version` found
                    // the compared history among them, or this is the compared history itself.
                    restores.extend(
                        std::iter::once(current.key().stream())
                            .chain(
                                current
                                    .ancestry()
                                    .iter()
                                    .rev()
                                    .take_while(|link| link.restored)
                                    .map(|link| link.source.stream()),
                            )
                            .take_while(|&stream| stream != compared),
                    );
                    Side {
                        table: Arc::new(saved.table),
                        binding: current.key().stream(),
                        bound: true,
                        bound_at: Some(current.key()),
                        restores,
                    }
                }
            };
            sides.push(side);
        }
        if saved.edge_directions.len() != saved.edges.len() {
            return Err(crate::pickle::decode_error(
                "an edge pair has no saved directions",
            ));
        }
        let pose = Isometry3::from_parts(
            golf_spaces::Vector3::from_array(saved.translation),
            golf_spaces::Rotation3::from_array(saved.rotation),
        );
        let transform = Location::from_pose(pose).map_err(crate::pickle::decode_error)?;
        let [face_uncertain, edge_uncertain, vertex_uncertain] = saved.uncertain;
        let edge_pairs = KindMatches::new(two(edges)?, saved.edges.clone(), edge_uncertain)?;
        if edge_pairs.pairs != saved.edges {
            return Err(crate::pickle::decode_error("saved edge pairs out of order"));
        }
        let mut matches = Self {
            transform,
            ambiguous: saved.ambiguous,
            sides: two(sides)?,
            faces: KindMatches::new(two(faces)?, saved.faces, face_uncertain)?,
            edges: edge_pairs,
            vertices: KindMatches::new(two(vertices)?, saved.vertices, vertex_uncertain)?,
            edge_directions: saved.edge_directions,
            issue_rows: saved.issues,
            issues: Vec::new(),
        };
        matches.issues = matches.bound_issues()?;
        Ok(matches)
    }
}

#[cfg(test)]
mod tests {
    use golf_ops::FacePair;
    use golf_ops::PoseEvidence;
    use golf_ops::UncertainPair;
    use golf_ops::UnsearchedEntity;

    use super::*;
    use crate::Axis;
    use crate::Sketch;

    /// A 10 x 20 x 30 box about the origin.
    fn block() -> Part {
        Part::cuboid(10., 20., 30., None).expect("a box")
    }

    /// The top of `part`.
    fn top_of(part: &Part) -> ModellingFace {
        let tops = part.faces().highest(part, &Axis::Z).expect("its top");
        assert_eq!(tops.len(), 1);
        tops[0]
    }

    /// A rectangle whose long sides cross the box's top, cutting it in three.
    fn across_top() -> Sketch {
        Sketch::rectangle(4., 40.)
            .and_then(|s| s.moved(&Location::translation(0., 0., 15.)?))
            .expect("a placed rectangle")
    }

    /// A comparison of `before` and `after` as given, with these face pairs and undecided pairs,
    /// in place of what golf_ops finds.
    fn compared(
        before: &Part,
        after: &Part,
        pairs: &[(ModellingFace, ModellingFace)],
        undecided: &[(ModellingFace, ModellingFace)],
    ) -> EntityMatches {
        compared_with(before, after, pairs, undecided, &[])
    }

    /// `compared` with the faces of `before` in `unsearched` read as unreadable, and each pair of
    /// `undecided` undecided for that reason.
    fn compared_with(
        before: &Part,
        after: &Part,
        pairs: &[(ModellingFace, ModellingFace)],
        undecided: &[(ModellingFace, ModellingFace)],
        unsearched: &[ModellingFace],
    ) -> EntityMatches {
        let reason = match unsearched.is_empty() {
            true => UncertainReason::Sliver,
            false => UncertainReason::Unreadable,
        };
        let keys = |(a, b): &(ModellingFace, ModellingFace)| {
            [
                a.key_at(before, "test").expect("a face of the first part"),
                b.key_at(after, "test").expect("a face of the second part"),
            ]
        };
        let comparison = EntityComparison {
            after_to_before: Location::IDENTITY.pose(),
            pose: PoseEvidence::Given,
            tolerance: 1e-6,
            faces: pairs
                .iter()
                .map(|pair| FacePair { keys: keys(pair) })
                .collect(),
            edges: Vec::new(),
            vertices: Vec::new(),
            uncertain: undecided
                .iter()
                .map(|pair| UncertainPair {
                    keys: EntityPairKeys::Face(keys(pair)),
                    reason,
                })
                .collect(),
            unsearched: unsearched
                .iter()
                .map(|face| UnsearchedEntity {
                    side: 0,
                    key: EntityKey::Face(face.key_at(before, "test").expect("a face of the first")),
                    reason,
                })
                .collect(),
            issues: Vec::new(),
        };
        EntityMatches::new(
            [before.part(), after.part()],
            [before.part(), after.part()],
            comparison,
        )
        .expect("the comparison reads")
    }

    fn kind<T: std::fmt::Debug>(result: Result<T>) -> ErrorKind {
        result.expect_err("the lookup fails").kind
    }

    #[test]
    fn lookups_give_each_match_once_in_key_order_both_ways() {
        let (before, after) = (block(), block());
        let [a, b, ..] = *before.faces() else {
            panic!("a box has six faces")
        };
        let [x, y, z, ..] = *after.faces() else {
            panic!("a box has six faces")
        };
        let matches = compared(&before, &after, &[(a, z), (a, x), (b, x)], &[]);
        assert_eq!(*matches.forward_faces(&[a]).expect("a looks up"), [x, z]);
        assert_eq!(*matches.forward_faces(&[a, b, a]).expect("both"), [x, z]);
        assert_eq!(*matches.reverse_faces(&[x]).expect("x looks up"), [a, b]);
        assert!(matches.forward_faces(&[]).expect("nothing").is_empty());
        assert!(matches.reverse_faces(&[y]).expect("y").is_empty());
        assert_eq!(
            *matches.unmatched_after().faces,
            [y].into_iter()
                .chain(after.faces().iter().copied().skip(3))
                .collect::<Vec<_>>()
        );
        assert!(matches.complete());
        assert!(matches.issues().is_empty());
    }

    #[test]
    fn a_handle_of_the_other_part_a_fork_or_another_load_is_the_wrong_part() {
        let (before, after) = (block(), block());
        let (a, x) = (before.faces()[0], after.faces()[0]);
        let matches = compared(&before, &after, &[(a, x)], &[]);
        assert_eq!(kind(matches.forward_faces(&[x])), ErrorKind::WrongPart);
        assert_eq!(kind(matches.reverse_faces(&[a])), ErrorKind::WrongPart);
        let fork = before.fork().expect("a fork");
        let forked = a.resolve(&fork).expect("a in the fork");
        assert_eq!(kind(matches.forward_faces(&forked)), ErrorKind::WrongPart);
        let loaded =
            Part::from_pickle_bytes(&before.pickle_bytes().expect("saved")).expect("loaded");
        let other = ModellingFace::from_saved_in(&a.saved().expect("a saves"), &loaded)
            .expect("a loads with the copy");
        assert_eq!(kind(matches.forward_faces(&[other])), ErrorKind::WrongPart);
    }

    #[test]
    fn a_split_after_the_comparison_keeps_the_handles_it_gave_and_refuses_new_pieces() {
        let (mut before, mut after) = (block(), block());
        let (top, other) = (top_of(&before), top_of(&after));
        let matches = compared(&before, &after, &[(top, other)], &[]);
        after
            .split_face(&other, &across_top())
            .expect("the top splits");
        let found = matches.forward_faces(&[top]).expect("the top looks up");
        assert_eq!(*found, [other]);
        assert_eq!(found[0].resolve(&after).expect("its pieces").len(), 3);

        before
            .split_face(&top, &across_top())
            .expect("the top splits");
        assert_eq!(
            *matches.forward_faces(&[top]).expect("still the top"),
            [other]
        );
        let pieces = top.resolve(&before).expect("its pieces");
        assert_eq!(
            kind(matches.forward_faces(&pieces[..1])),
            ErrorKind::InvalidArgument
        );
    }

    #[test]
    fn a_face_removed_before_the_comparison_matches_nothing() {
        let mut before = block();
        let top = top_of(&before);
        before
            .cut(
                &Part::cuboid(
                    20.,
                    30.,
                    10.,
                    Some(&Location::translation(0., 0., 15.).expect("up")),
                )
                .expect("a slab"),
            )
            .expect("the top is cut away");
        let after = block();
        let matches = compared(&before, &after, &[], &[]);
        assert!(
            matches
                .forward_faces(&[top])
                .expect("the top looks up")
                .is_empty()
        );
    }

    #[test]
    fn an_undecided_pair_refuses_its_lookups_and_answers_the_rest() {
        let (before, after) = (block(), block());
        let [a, b, c, ..] = *before.faces() else {
            panic!("a box has six faces")
        };
        let [x, y, ..] = *after.faces() else {
            panic!("a box has six faces")
        };
        let matches = compared(&before, &after, &[(a, x), (c, y)], &[(a, y)]);
        let error = matches
            .forward_faces(&[a, b])
            .expect_err("a may have two matches");
        assert_eq!(
            (error.kind, error.entities),
            (ErrorKind::IncompleteMatch, vec![Some(a.into())])
        );
        assert_eq!(
            kind(matches.reverse_faces(&[y])),
            ErrorKind::IncompleteMatch
        );
        assert_eq!(*matches.forward_faces(&[c]).expect("c is decided"), [y]);
        assert_eq!(*matches.reverse_faces(&[x]).expect("x is decided"), [a]);
        let restored = EntityMatches::from_saved_in(
            &matches.saved().expect("the comparison saves"),
            Some(&before),
            Some(&after),
        )
        .expect("it reads back with its parts");
        for matches in [&matches, &restored] {
            assert_eq!(*matches.forward_faces(&[a, c]).expect("y is c's"), [x, y]);
            assert_eq!(
                *matches.forward_faces(&[c, a]).expect("either order"),
                [x, y]
            );
            assert_eq!(*matches.reverse_faces(&[x, y]).expect("a is x's"), [a, c]);
            assert_eq!(
                kind(matches.forward_faces(&[a])),
                ErrorKind::IncompleteMatch
            );
        }
        assert!(!restored.complete());
        assert!(!matches.complete());
        assert!(!matches.unmatched_before().faces.contains(&a));
        let sides = matches
            .issues()
            .iter()
            .map(|issue| (issue.code, issue.side, issue.faces.to_vec()))
            .collect::<Vec<_>>();
        assert_eq!(
            sides,
            [
                (MatchIssueCode::Sliver, MatchSide::Before, vec![a]),
                (MatchIssueCode::Sliver, MatchSide::After, vec![y]),
            ]
        );
    }

    #[test]
    fn a_saved_comparison_reads_back_detached_and_bound_to_its_parts() {
        let (before, after) = (block(), block());
        let [a, b, ..] = *before.faces() else {
            panic!("a box has six faces")
        };
        let [x, y, ..] = *after.faces() else {
            panic!("a box has six faces")
        };
        let matches = compared(&before, &after, &[(a, x)], &[(b, y)]);
        let bytes = matches.saved().expect("the comparison saves");

        let detached = EntityMatches::from_saved(&bytes).expect("it reads back");
        let a_saved = ModellingFace::from_saved(&a.saved().expect("a saves")).expect("a reads");
        let found = detached.forward_faces(&[a_saved]).expect("a looks up");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].history(), None);
        assert_eq!(found[0].resolve(&after).expect("x"), [x]);
        assert_eq!(kind(detached.forward_faces(&[a])), ErrorKind::WrongPart);
        assert_eq!(detached.issues().len(), 2);
        assert!(!detached.complete());
        assert_eq!(detached.saved().expect("saves again"), bytes);

        let parts = [&before, &after]
            .map(|p| Part::from_pickle_bytes(&p.pickle_bytes().expect("saved")).expect("loaded"));
        let bound = EntityMatches::from_saved_in(&bytes, Some(&parts[0]), None)
            .expect("it reads back with the first part");
        let a_loaded =
            ModellingFace::from_saved_in(&a.saved().expect("a saves"), &parts[0]).expect("a");
        let found = bound.forward_faces(&[a_loaded]).expect("a looks up");
        assert_eq!(found[0].history(), None);
        assert_eq!(found[0].saved_history(), after.part().key().stream());
        let back = bound.reverse_faces(&found).expect("x looks back");
        assert_eq!(*back, [a_loaded]);
        assert_eq!(
            back[0].area(&parts[0]).expect("a's area"),
            a.area(&before).expect("area")
        );
        assert_eq!(
            bound.saved_history_tokens(),
            [parts[0].part().key().stream(), after.part().key().stream()]
                .map(|stream| stream.to_string())
        );
        assert_eq!(
            EntityMatches::from_saved_in(&bytes, Some(&parts[1]), None)
                .expect_err("the second part as the first")
                .kind,
            ErrorKind::WrongPart
        );
    }

    #[test]
    fn faces_merged_after_the_comparison_keep_their_own_matches_through_two_saves() {
        let mut before = block();
        before
            .split_face(&top_of(&before), &across_top())
            .expect("the top splits");
        let pieces = before
            .faces()
            .highest(&before, &Axis::Z)
            .expect("three pieces");
        let after = block();
        let [x, y, ..] = *after.faces() else {
            panic!("a box has six faces")
        };
        let matches = compared(&before, &after, &[(pieces[0], x), (pieces[2], y)], &[]);
        before.heal().expect("the pieces join");

        let mut part = before;
        let mut handles = [pieces[0], pieces[2]].map(|p| p.saved().expect("a piece saves"));
        let mut bytes = matches.saved().expect("the comparison saves");
        for _ in 0..2 {
            let loaded =
                Part::from_pickle_bytes(&part.pickle_bytes().expect("saved")).expect("loaded");
            let restored = EntityMatches::from_saved_in(&bytes, Some(&loaded), None)
                .expect("the comparison reads back");
            let read = handles
                .each_ref()
                .map(|h| ModellingFace::from_saved_in(h, &loaded).expect("a piece loads"));
            assert_eq!(read[0], read[1], "both name the merged face");
            let ids = |faces: ShapeList<ModellingFace>| {
                faces
                    .iter()
                    .map(ModellingFace::stable_entity_id)
                    .collect::<Vec<_>>()
            };
            let [x_id, y_id] = [x, y].map(|f| f.stable_entity_id());
            assert_eq!(
                ids(restored.forward_faces(&read[..1]).expect("first")),
                [x_id]
            );
            assert_eq!(
                ids(restored.forward_faces(&read[1..]).expect("second")),
                [y_id]
            );
            assert_eq!(
                ids(restored.forward_faces(&read).expect("both")),
                [x_id, y_id]
            );
            handles = read.map(|h| h.saved().expect("saves again"));
            bytes = restored.saved().expect("saves again");
            part = loaded;
        }
    }

    /// `block` cut through by a slot across its middle into two solids, and its top before the
    /// cut.
    fn through_slot() -> (Part, ModellingFace) {
        let mut part = block();
        let top = top_of(&part);
        part.cut(&Part::cuboid(4., 40., 40., None).expect("a slot"))
            .expect("the slot cuts the block in two");
        assert_eq!(part.bodies().len(), 2);
        (part, top)
    }

    /// The faces of `part` at its top, the one at negative x first.
    fn tops_by_side(part: &Part) -> [ModellingFace; 2] {
        let mut tops = part
            .faces()
            .highest(part, &Axis::Z)
            .expect("the tops")
            .into_vec();
        tops.sort_by(|a, b| {
            let x = |f: &ModellingFace| f.centre(part).expect("a centre").x;
            x(a).total_cmp(&x(b))
        });
        tops.try_into().expect("two pieces of the top")
    }

    fn stable_ids(faces: &[ModellingFace]) -> Vec<crate::StableEntityId> {
        faces.iter().map(ModellingFace::stable_entity_id).collect()
    }

    fn reloaded(part: &Part) -> Part {
        Part::from_pickle_bytes(&part.pickle_bytes().expect("the part saves")).expect("it loads")
    }

    #[test]
    fn a_piece_removed_after_the_comparison_leaves_an_earlier_handle_naming_both() {
        let (mut before, top) = through_slot();
        let pieces = tops_by_side(&before);
        let (after, _) = through_slot();
        let others = tops_by_side(&after);
        let matches = compared(
            &before,
            &after,
            &[(pieces[0], others[0]), (pieces[1], others[1])],
            &[],
        );
        let right = before
            .bodies()
            .into_iter()
            .find(|body| {
                body.isolated(&before)
                    .and_then(|p| p.bounding_box())
                    .is_ok_and(|b| b.min.x > 0.)
            })
            .expect("the body at positive x");
        right.remove(&mut before).expect("the right body goes");

        let mut part = before;
        let mut handles = [top, pieces[0]].map(|h| h.saved().expect("a handle saves"));
        let mut bytes = matches.saved().expect("the comparison saves");
        for _ in 0..2 {
            let loaded = reloaded(&part);
            let restored = EntityMatches::from_saved_in(&bytes, Some(&loaded), None)
                .expect("the comparison reads back");
            let read = handles
                .each_ref()
                .map(|h| ModellingFace::from_saved_in(h, &loaded).expect("a handle loads"));
            assert_eq!(read[0], read[1], "both name the left piece now");
            assert_eq!(
                stable_ids(&restored.forward_faces(&read[..1]).expect("the old top")),
                stable_ids(&others)
            );
            assert_eq!(
                stable_ids(&restored.forward_faces(&read[1..]).expect("the left piece")),
                stable_ids(&others[..1])
            );
            handles = read.map(|h| h.saved().expect("saves again"));
            bytes = restored.saved().expect("saves again");
            part = loaded;
        }
    }

    #[test]
    fn pieces_selected_on_a_load_and_merged_there_keep_their_matches_on_the_next() {
        let (before, _) = through_slot();
        let pieces = tops_by_side(&before);
        let (after, _) = through_slot();
        let others = tops_by_side(&after);
        let matches = compared(
            &before,
            &after,
            &[(pieces[0], others[0]), (pieces[1], others[1])],
            &[],
        );
        let mut first = reloaded(&before);
        let restored =
            EntityMatches::from_saved_in(&matches.saved().expect("saves"), Some(&first), None)
                .expect("the comparison reads back");
        let selected = tops_by_side(&first);
        assert_eq!(
            stable_ids(&restored.forward_faces(&selected).expect("both")),
            stable_ids(&others)
        );
        first
            .fuse(&Part::cuboid(4., 20., 30., None).expect("a filler"))
            .expect("the slot fills");
        let bytes = restored.saved().expect("the comparison saves again");
        let handles = selected.map(|h| h.saved().expect("a piece saves"));

        let second = reloaded(&first);
        let again = EntityMatches::from_saved_in(&bytes, Some(&second), None)
            .expect("the comparison reads back again");
        let read = handles
            .each_ref()
            .map(|h| ModellingFace::from_saved_in(h, &second).expect("a piece loads"));
        assert_eq!(read[0], read[1], "both name the merged top");
        for (handle, other) in read.iter().zip(&others) {
            assert_eq!(
                stable_ids(&again.forward_faces(&[*handle]).expect("a piece")),
                stable_ids(&[*other])
            );
        }
        assert_eq!(
            stable_ids(&again.forward_faces(&read).expect("both pieces")),
            stable_ids(&others)
        );
        let sibling = reloaded(&first);
        let elsewhere = ModellingFace::from_saved_in(&handles[0], &sibling).expect("loads");
        assert_eq!(
            kind(again.forward_faces(&[elsewhere])),
            ErrorKind::WrongPart
        );
    }

    #[test]
    fn an_unreadable_face_looks_up_once_every_counterpart_it_may_have_is_found() {
        let (before, after) = (block(), block());
        let [u, _, c, ..] = *before.faces() else {
            panic!("a box has six faces")
        };
        let [x, ..] = *after.faces() else {
            panic!("a box has six faces")
        };
        let matches = compared_with(&before, &after, &[(c, x)], &[(u, x)], &[u]);
        let restored = EntityMatches::from_saved_in(
            &matches.saved().expect("the comparison saves"),
            Some(&before),
            Some(&after),
        )
        .expect("it reads back with its parts");
        for matches in [&matches, &restored] {
            let error = matches.forward_faces(&[u]).expect_err("u may match x");
            assert_eq!(
                (error.kind, error.entities),
                (ErrorKind::IncompleteMatch, vec![Some(u.into())])
            );
            assert_eq!(*matches.forward_faces(&[u, c]).expect("x is c's"), [x]);
            assert!(!matches.complete());
            assert!(!matches.unmatched_before().faces.contains(&u));
            let issues = matches
                .issues()
                .iter()
                .map(|issue| (issue.code, issue.side, issue.faces.to_vec()))
                .collect::<Vec<_>>();
            assert_eq!(
                issues,
                [
                    (MatchIssueCode::Unreadable, MatchSide::Before, vec![u]),
                    (MatchIssueCode::Unreadable, MatchSide::After, vec![x]),
                ]
            );
        }
    }

    #[test]
    fn a_comparison_refuses_a_part_restored_from_a_save_older_than_the_version_compared() {
        let mut before = block();
        let older = before.pickle_bytes().expect("the block saves");
        let top = top_of(&before);
        before
            .cut(&Part::cuboid(4., 40., 40., None).expect("a slot"))
            .expect("the slot cuts the block");
        let later = before.pickle_bytes().expect("the cut block saves");
        let bytes = compared(&before, &block(), &[], &[])
            .saved()
            .expect("the comparison saves");

        let old = Part::from_pickle_bytes(&older).expect("the older save loads");
        let error = EntityMatches::from_saved_in(&bytes, Some(&old), None)
            .expect_err("the older save lacks the cut's records");
        assert_eq!(error.kind, ErrorKind::WrongPart);

        let new = Part::from_pickle_bytes(&later).expect("the later save loads");
        let matches = EntityMatches::from_saved_in(&bytes, Some(&new), None)
            .expect("the save of the version compared reads it back");
        let pieces = ModellingFace::from_saved_in(&top.saved().expect("saves"), &new)
            .expect("the top loads");
        assert_eq!(*matches.forward_faces(&[pieces]).expect("no matches"), []);
    }

    #[test]
    fn a_comparison_read_back_with_its_own_part_refuses_what_the_part_never_inherited() {
        let mut source = block();
        let top = top_of(&source).saved().expect("the top saves");
        let mut before = reloaded(&source);
        let slot = Part::cuboid(4., 40., 40., None).expect("a slot");
        before.cut(&slot).expect("the slot cuts the copy");
        let pieces = tops_by_side(&before);
        let mut after = block();
        after.cut(&slot).expect("the slot cuts the other block");
        let others = tops_by_side(&after);
        let matches = compared(
            &before,
            &after,
            &[(pieces[0], others[0]), (pieces[1], others[1])],
            &[],
        );
        source.cut(&slot).expect("the slot cuts the source later");
        let later = tops_by_side(&source)[0]
            .saved()
            .expect("a later piece saves");
        let stray = ModellingFace::from_saved_in(&later, &before).expect("it reads with the copy");
        // Both histories gave out the same number for their own new piece.
        assert_eq!(
            stray.stable_entity_id().number,
            pieces[0].stable_entity_id().number
        );
        assert_ne!(
            stray.stable_entity_id().history,
            pieces[0].stable_entity_id().history
        );
        let inherited = ModellingFace::from_saved_in(&top, &before).expect("the top reads back");

        let restored = EntityMatches::from_saved_in(
            &matches.saved().expect("the comparison saves"),
            Some(&before),
            None,
        )
        .expect("it reads back with its own part");
        for matches in [&matches, &restored] {
            assert_eq!(
                kind(matches.forward_faces(&[stray])),
                ErrorKind::InvalidArgument
            );
            assert_eq!(
                stable_ids(
                    &matches
                        .forward_faces(&[inherited])
                        .expect("the top's pieces")
                ),
                stable_ids(&others)
            );
        }
    }
}
