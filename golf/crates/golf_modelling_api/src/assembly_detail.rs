/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Detail for parts placed in assemblies: which faces, edges and vertices of the chosen owners
//! correspond, and where the placed solids differ, with every handle on the parts the members
//! place.
//!
//! A member is a part, the owners its placement chooses and its pose in one result frame. A pair
//! of placements has one member on each side; a split has one before and several after, a merge
//! the reverse. The caller composes the poses: for a pair compared in the first part's
//! coordinates, the first member at the identity and the second at the fit from its coordinates to
//! the first's; for a group in an assembly's frame, each member at its world pose, the after
//! members first moved by the transform from the after assembly to the before one.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::part::Entity;
use golf_core::part::Owner;
use golf_spaces::Tolerance;

use crate::Diff;
use crate::DiffOptions;
use crate::EntityHandle;
use crate::EntityId;
use crate::EntityMatches;
use crate::ErrorKind;
use crate::Location;
use crate::MatchSide;
use crate::ModelError;
use crate::ModellingBody;
use crate::ModellingFace;
use crate::Part;
use crate::Result;
use crate::entity_matches::compare_in_scope;

const ENTITIES: &str = "compare_member_entities";
const MATERIAL: &str = "material_diff";

/// A part as one placement places it: the owners it chooses, at a pose in the frame of a
/// comparison.
#[derive(Clone, Copy, Debug)]
pub struct DetailMember<'a> {
    /// The part placed, whose handles every result gives.
    pub part: &'a Part,
    /// The owners of `part` the placement chooses, from [`Part::selected_owners`]; `None` for its
    /// product. An empty selection is refused, never read as the product.
    pub owners: Option<&'a [Owner]>,
    /// Maps points of `part` into the frame the members are compared in.
    pub pose: Location,
}

/// The entity matches of one before member and one after member of a group.
#[derive(Clone, Debug)]
pub struct MemberEntityMatches {
    /// The index of the before member.
    pub before: usize,
    /// The index of the after member.
    pub after: usize,
    /// The matches, with handles on the two members' parts. Their transform maps the after
    /// member's coordinates into the before member's.
    pub matches: EntityMatches,
}

/// Which region of a [`MaterialDiff`] a body is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiffRole {
    /// Inside the before members and outside the after members.
    Removed,
    /// Inside the after members and outside the before members.
    Added,
    /// Inside both.
    Common,
}

impl DiffRole {
    /// `"removed"`, `"added"` or `"common"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Removed => "removed",
            Self::Added => "added",
            Self::Common => "common",
        }
    }
}

/// A face of a member's part that a face of a [`MaterialDiff`] lies on.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceFace {
    /// [`MatchSide::Before`] or [`MatchSide::After`].
    pub side: MatchSide,
    /// The index of the member on `side`.
    pub member: usize,
    /// The face of the member's part, as it was when compared.
    pub face: ModellingFace,
}

/// A face of [`MaterialDiff::part`] and the faces of the members it lies on.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialFace {
    /// The face of [`MaterialDiff::part`].
    pub face: ModellingFace,
    /// The members' faces it lies on, before members first; empty where none is known.
    pub sources: Vec<SourceFace>,
}

/// One region of a [`MaterialDiff`]: its role, its body where it was made, and its faces' sources.
#[derive(Clone, Debug)]
pub struct MaterialRegion {
    /// Removed, added or common.
    pub role: DiffRole,
    /// Its index in the [`Diff`]'s regions of that role.
    pub index: usize,
    /// The region's body in [`MaterialDiff::part`]; `None` where it could not be added there.
    pub body: Option<ModellingBody>,
    /// Each face of `body`, with the faces of the members it lies on.
    pub faces: Vec<MaterialFace>,
    /// How many faces of `body` lie on no known face of a member.
    pub unattributed: usize,
    /// Why some faces' sources could not be found, where the search for them failed. Their faces
    /// are left without sources; the region is kept.
    pub unattributed_reasons: Vec<String>,
    /// Why the region could not be added to [`MaterialDiff::part`], where it could not.
    pub error: Option<String>,
}

/// Where the placed solids of two groups of members differ, from [`material_diff`]: each side's
/// solids united, then removed, added and common regions, all in the frame of the members' poses.
#[derive(Debug)]
pub struct MaterialDiff {
    /// One part holding a body for each region that could be made, in the members' frame.
    pub part: Part,
    /// The diff of the two united sides, with its method, fallback, chord and ignored regions.
    pub diff: Diff,
    /// The regions, removed then added then common, each in the diff's order.
    pub regions: Vec<MaterialRegion>,
    /// Each side's united volume, in cubic millimetres.
    pub volumes: [f64; 2],
    /// Each side's volume shared by more than one of its solids, counted once in `volumes`, in
    /// cubic millimetres.
    pub overlap: [f64; 2],
    /// The removed and common volume less the before volume, and the added and common volume less
    /// the after volume, in cubic millimetres: zero within the method's accuracy.
    pub balance: [f64; 2],
}

impl MaterialDiff {
    /// The bodies of the regions of `role` that could be made, in the diff's order.
    pub fn bodies(&self, role: DiffRole) -> Vec<ModellingBody> {
        self.regions
            .iter()
            .filter(|region| region.role == role)
            .filter_map(|region| region.body)
            .collect()
    }

    /// How many regions could not be added to [`part`](Self::part). Their volumes still count in
    /// the totals.
    pub fn unmaterialised(&self) -> usize {
        self.regions
            .iter()
            .filter(|region| region.body.is_none())
            .count()
    }
}

impl Part {
    /// The owners a placement of this part places, sorted, each once: those of its product for
    /// `None`, otherwise those `bodies` became in this part. An empty selection gives none, never
    /// the product.
    ///
    /// # Errors
    ///
    /// The errors of [`ModellingBody::resolve`], and [`Untracked`](ErrorKind::Untracked) where an
    /// edit could not say what a product owner became.
    pub fn selected_owners(&self, bodies: Option<&[ModellingBody]>) -> Result<Vec<Owner>> {
        let owners = match bodies {
            None => self.product_owners("selected_owners")?,
            Some(bodies) => {
                let mut owners = Vec::new();
                for body in bodies {
                    owners.extend(
                        body.resolve(self)?
                            .iter()
                            .map(|body| Owner::Body(body.key())),
                    );
                }
                owners
            }
        };
        Ok(owners
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect())
    }

    /// Which faces, edges and vertices of this part's `before_owners` and `after`'s
    /// `after_owners` correspond, with `after` placed by `local`, which maps its coordinates into
    /// this part's. Nothing is fitted. `None` compares a part's product. Only the chosen owners'
    /// records are compared; lookups give handles on this part and `after`.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where a selection is empty or names an
    ///   owner the part does not have.
    /// - The errors of [`compare_entities`](Self::compare_entities).
    pub fn compare_entities_scoped(
        &self,
        before_owners: Option<&[Owner]>,
        after: &Part,
        after_owners: Option<&[Owner]>,
        local: Location,
        tolerance: Tolerance,
    ) -> Result<EntityMatches> {
        let before_scope = Scoped::of_owners(self, before_owners, "before", ENTITIES)?;
        let after_scope = Scoped::of_owners(after, after_owners, "after", ENTITIES)?;
        compare_in_scope(
            [self, after],
            [before_scope.part(), after_scope.part()],
            golf_ops::ComparePose::Given(local.pose()),
            tolerance,
        )
    }
}

/// The entity matches of each pair of a before member and an after member, each with the
/// transform the members' poses give: the inverse of the before pose after the after pose. One
/// side has one member: a pair of placements, a split or a merge. Nothing is fitted and no
/// Boolean runs.
///
/// # Errors
///
/// - [`InvalidArgument`](ErrorKind::InvalidArgument) where a side has no members, or both have
///   several.
/// - The errors of [`Part::compare_entities_scoped`].
pub fn compare_member_entities(
    before: &[DetailMember],
    after: &[DetailMember],
    tolerance: Tolerance,
) -> Result<Vec<MemberEntityMatches>> {
    check_group(before, after, ENTITIES)?;
    let mut results = Vec::with_capacity(before.len() * after.len());
    for (i, b) in before.iter().enumerate() {
        let to_before = b.pose.inverse()?;
        for (j, a) in after.iter().enumerate() {
            let local = (to_before * a.pose)?;
            let matches = b
                .part
                .compare_entities_scoped(b.owners, a.part, a.owners, local, tolerance)?;
            results.push(MemberEntityMatches {
                before: i,
                after: j,
                matches,
            });
        }
    }
    Ok(results)
}

/// Where the solids of the `after` members differ from those of the `before` members, each
/// member's chosen bodies placed at its pose and each side's solids united so that volume they
/// share counts once. The regions are made once, by the method `options` asks for, and gathered
/// into one part. Each face of it names the faces of the members it lies on.
///
/// # Errors
///
/// - [`InvalidArgument`](ErrorKind::InvalidArgument) where a side has no members, or a
///   selection is empty or names an owner its part does not have.
/// - [`Unsupported`](ErrorKind::Unsupported) where a member chooses sheets or wireframes, or a
///   product with no bodies.
/// - [`Failed`](ErrorKind::Failed) where a side's solids cannot be united, and the errors of
///   [`Part::diff`].
pub fn material_diff(
    before: &[DetailMember],
    after: &[DetailMember],
    options: &DiffOptions,
) -> Result<MaterialDiff> {
    material_diff_matching(before, after, options, &|part, placed| {
        part.match_faces(placed, Tolerance::Default)
    })
}

/// Which faces of a part lie on which faces of a placed member, as [`Part::match_faces`] says.
type Matcher<'a> = &'a dyn Fn(&Part, &Part) -> Result<Vec<crate::FaceMatch>>;

/// [`material_diff`], with the faces of regions and members matched by `matcher`.
fn material_diff_matching(
    before: &[DetailMember],
    after: &[DetailMember],
    options: &DiffOptions,
    matcher: Matcher,
) -> Result<MaterialDiff> {
    for (members, side) in [(before, "before"), (after, "after")] {
        if members.is_empty() {
            return Err(ModelError::invalid(
                MATERIAL,
                format!("the {side} side has no members"),
            ));
        }
    }
    let sides = [
        Side::placed(before, "before")?,
        Side::placed(after, "after")?,
    ];
    let diff = sides[0].united.diff(&sides[1].united, options)?;
    let totals = diff.totals();
    let balance = [
        totals.removed + totals.common - sides[0].volume,
        totals.added + totals.common - sides[1].volume,
    ];
    // The faces of the united sides are needed only to attribute the faces of mesh regions.
    let mut united: Option<[Attribution; 2]> = None;
    let mut gathered = Gathered::default();
    let mut regions = Vec::new();
    for (role, list) in [
        (DiffRole::Removed, &diff.removed),
        (DiffRole::Added, &diff.added),
        (DiffRole::Common, &diff.common),
    ] {
        for (index, region) in list.iter().enumerate() {
            let united = match region.is_exact() {
                true => None,
                false => Some(&*united.get_or_insert_with(|| {
                    [
                        sides[0].united_sources([before, after], MatchSide::Before, matcher),
                        sides[1].united_sources([before, after], MatchSide::After, matcher),
                    ]
                })),
            };
            let made = region_faces(region, &sides, [before, after], united, matcher)
                .and_then(|(part, sources)| gathered.add(&part, sources));
            regions.push(match made {
                Ok(made) => MaterialRegion {
                    role,
                    index,
                    body: Some(made.body),
                    faces: made.faces,
                    unattributed: made.unattributed,
                    unattributed_reasons: made.reasons,
                    error: None,
                },
                Err(error) => MaterialRegion {
                    role,
                    index,
                    body: None,
                    faces: Vec::new(),
                    unattributed: 0,
                    unattributed_reasons: Vec::new(),
                    error: Some(error.message),
                },
            });
        }
    }
    let part = gathered.finish(&mut regions)?;
    Ok(MaterialDiff {
        part,
        diff,
        regions,
        volumes: [sides[0].volume, sides[1].volume],
        overlap: [sides[0].overlap, sides[1].overlap],
        balance,
    })
}

/// An error unless one of `before` and `after` has one member and neither is empty.
fn check_group(
    before: &[DetailMember],
    after: &[DetailMember],
    operation: &'static str,
) -> Result<()> {
    match (before.len(), after.len()) {
        (0, _) | (_, 0) => Err(ModelError::invalid(
            operation,
            "a side has no members; give at least one on each side",
        )),
        (1, _) | (_, 1) => Ok(()),
        (b, a) => Err(ModelError::invalid(
            operation,
            format!(
                "{b} before and {a} after members: one side must have one member, as a pair, a \
                 split or a merge"
            ),
        )),
    }
}

/// A member's part, or a copy of it holding only the chosen owners with their ids.
enum Scoped<'a> {
    Held(&'a Part),
    Owned(Box<Part>),
}

impl<'a> Scoped<'a> {
    fn part(&self) -> &Part {
        match self {
            Self::Held(part) => part,
            Self::Owned(part) => part,
        }
    }

    /// The owners `owners` chooses of `part`, every owner kind: its product for `None`.
    fn of_owners(
        part: &'a Part,
        owners: Option<&[Owner]>,
        side: &str,
        operation: &'static str,
    ) -> Result<Self> {
        match owners {
            None => Ok(Self::Held(part.product_part_for(operation)?)),
            Some(owners) => Ok(Self::Owned(Box::new(chosen(
                part, owners, side, operation,
            )?))),
        }
    }

    /// The bodies `owners` chooses of `part`: its product's for `None`.
    fn of_solids(part: &'a Part, owners: Option<&[Owner]>, side: &str) -> Result<Self> {
        match owners {
            None => {
                let product = part.product_owners(MATERIAL)?;
                if !product.is_empty() && !product.iter().any(|o| matches!(o, Owner::Body(_))) {
                    return Err(ModelError::new(
                        ErrorKind::Unsupported,
                        MATERIAL,
                        format!(
                            "a {side} member's product has no solids; a material diff compares \
                             solids"
                        ),
                    ));
                }
                Ok(Self::Held(part.solid_part(MATERIAL)?))
            }
            Some(owners) => {
                if let Some(owner) = owners.iter().find(|o| !matches!(o, Owner::Body(_))) {
                    return Err(ModelError::new(
                        ErrorKind::Unsupported,
                        MATERIAL,
                        format!(
                            "a {side} member chooses {owner:?}, which is not a body; a material \
                             diff compares solids"
                        ),
                    ));
                }
                Ok(Self::Owned(Box::new(chosen(part, owners, side, MATERIAL)?)))
            }
        }
    }
}

/// A copy of `part` with only `owners`, refused where they are none or not all its own.
fn chosen(part: &Part, owners: &[Owner], side: &str, operation: &'static str) -> Result<Part> {
    if owners.is_empty() {
        return Err(ModelError::invalid(
            operation,
            format!(
                "a {side} member chooses no owners; an empty selection has nothing to compare and \
                 is never read as the product"
            ),
        ));
    }
    let own = part.part().owners().collect::<BTreeSet<_>>();
    if let Some(owner) = owners.iter().find(|owner| !own.contains(owner)) {
        return Err(ModelError::invalid(
            operation,
            format!("a {side} member chooses {owner:?}, which its part does not have now"),
        ));
    }
    part.retaining(owners, operation)
}

/// One side of a material diff: each member's solids placed, and the union of all their solids.
struct Side {
    /// Each member's chosen solids at its pose, keeping the ids of the member's part.
    placed: Vec<Part>,
    united: Part,
    /// The member whose one solid `united` is, keeping its ids, where the side has one solid.
    single: Option<usize>,
    volume: f64,
    overlap: f64,
}

impl Side {
    fn placed(members: &[DetailMember], side: &str) -> Result<Self> {
        let placed = members
            .iter()
            .map(|member| {
                let solids = Scoped::of_solids(member.part, member.owners, side)?;
                let mut placed = solids.part().fork()?;
                placed.move_by(&member.pose)?;
                Ok(placed)
            })
            .collect::<Result<Vec<_>>>()?;
        // Every solid of every member, so that solids that overlap, in one member or across
        // members, are united and their shared volume counts once.
        let mut solid = Vec::new();
        let mut from = Vec::new();
        for (member, part) in placed.iter().enumerate() {
            if part.part().owners().next().is_some() {
                let solids = part.solids()?;
                from.extend(std::iter::repeat_n(member, solids.len()));
                solid.extend(solids);
            }
        }
        let single = match from.as_slice() {
            [member] => Some(*member),
            _ => None,
        };
        let united = match solid.as_slice() {
            [] => placed[0].fork()?,
            [one] => one.fork()?,
            several => Part::union(&several.iter().collect::<Vec<_>>()).map_err(|error| {
                ModelError::new(
                    ErrorKind::Failed,
                    MATERIAL,
                    format!(
                        "the {side} side's solids could not be united: {}",
                        error.message
                    ),
                )
            })?,
        };
        let volume = solid_volume(&united)?;
        let total = solid.iter().map(solid_volume).sum::<Result<f64>>()?;
        Ok(Self {
            placed,
            united,
            single,
            volume,
            overlap: (total - volume).max(0.),
        })
    }

    /// The faces of the members of this side that each face of `part`, in the members' frame,
    /// lies on, by the face's id. A member whose faces cannot be matched leaves them unknown.
    fn sources_of(
        &self,
        part: &Part,
        members: [&[DetailMember]; 2],
        side: MatchSide,
        matcher: Matcher,
    ) -> Attribution {
        let mut found = Attribution::default();
        for (member, placed) in self.placed.iter().enumerate() {
            let groups = match matcher(part, placed) {
                Ok(groups) => groups,
                Err(error) => {
                    found.unknown.push(format!(
                        "the faces of {} member {member} could not be matched: {}",
                        side.as_str(),
                        error.message
                    ));
                    continue;
                }
            };
            for group in groups {
                let [faces, on] = group.faces;
                for at in &on {
                    found.add(
                        &faces,
                        side,
                        member,
                        members[side_index(side)][member].part,
                        at,
                    );
                }
            }
        }
        found
    }

    /// The faces of the members of this side that each face of the united solids lies on. Where
    /// the side is one member's one solid, its faces keep the member's ids and need no matching.
    fn united_sources(
        &self,
        members: [&[DetailMember]; 2],
        side: MatchSide,
        matcher: Matcher,
    ) -> Attribution {
        let Some(member) = self.single else {
            return self.sources_of(&self.united, members, side, matcher);
        };
        let mut found = Attribution::default();
        let part = members[side_index(side)][member].part;
        for face in self.united.faces().iter() {
            found.add(&[*face], side, member, part, face);
        }
        found
    }
}

/// 0 for the before side, 1 for the after side.
fn side_index(side: MatchSide) -> usize {
    match side {
        MatchSide::After => 1,
        _ => 0,
    }
}

/// The sources found for faces, by the face's id, and why some could not be found.
#[derive(Default)]
struct Attribution {
    sources: BTreeMap<EntityId, Vec<SourceFace>>,
    unknown: Vec<String>,
}

impl Attribution {
    /// Records that each of `faces` lies on `at`, a face of a placed copy of `part` with its ids.
    fn add(
        &mut self,
        faces: &[ModellingFace],
        side: MatchSide,
        member: usize,
        part: &Part,
        at: &ModellingFace,
    ) {
        match part.debug_face_by_record_key(&at.debug_record_key()) {
            Ok(face) => {
                for f in faces {
                    self.sources
                        .entry(f.debug_record_key())
                        .or_default()
                        .push(SourceFace { side, member, face });
                }
            }
            Err(error) => self.unknown.push(format!(
                "a face of {} member {member} has no handle on its part: {}",
                side.as_str(),
                error.message
            )),
        }
    }

    fn extend(&mut self, other: Attribution) {
        for (id, found) in other.sources {
            self.sources.entry(id).or_default().extend(found);
        }
        self.unknown.extend(other.unknown);
    }
}

/// The volume of `part`'s solids; none for an empty part.
fn solid_volume(part: &Part) -> Result<f64> {
    match part.part().owners().next() {
        None => Ok(0.),
        Some(_) => part.volume(),
    }
}

/// A region's part, and for each of its faces by id, the faces of the members it lies on. Only
/// making the region's part can fail; sources that cannot be found are left unknown. `united` is
/// the attribution of the united sides' faces, given for a mesh region.
fn region_faces(
    region: &crate::DiffRegion,
    sides: &[Side; 2],
    members: [&[DetailMember]; 2],
    united: Option<&[Attribution; 2]>,
    matcher: Matcher,
) -> Result<(Part, Attribution)> {
    let Some(united) = united else {
        let part = region.part()?;
        let mut found = sides[0].sources_of(&part, members, MatchSide::Before, matcher);
        found.extend(sides[1].sources_of(&part, members, MatchSide::After, matcher));
        return Ok((part, found));
    };
    // A mesh region knows the faces of the united sides its faces lie on.
    let mut found = Attribution {
        sources: BTreeMap::new(),
        unknown: united.iter().flat_map(|u| u.unknown.clone()).collect(),
    };
    let (part, rows) = match region.part_with_sources() {
        Ok(made) => made,
        Err(error) => {
            found.unknown.push(format!(
                "the region's faces could not be paired with its sources: {}",
                error.message
            ));
            return Ok((region.part()?, found));
        }
    };
    for row in rows {
        let sources = row
            .sources
            .iter()
            .zip(united)
            .flat_map(|(faces, united)| {
                faces.iter().flat_map(|face| {
                    united
                        .sources
                        .get(&face.debug_record_key())
                        .into_iter()
                        .flatten()
                        .cloned()
                })
            })
            .collect::<Vec<_>>();
        found.sources.insert(row.face.debug_record_key(), sources);
    }
    Ok((part, found))
}

/// A region gathered into the result part.
struct Made {
    body: ModellingBody,
    faces: Vec<MaterialFace>,
    unattributed: usize,
    reasons: Vec<String>,
}

/// The part the regions are gathered into, as each is added.
#[derive(Default)]
struct Gathered {
    part: Option<Part>,
}

impl Gathered {
    /// Adds `region` as a body of its own, with its faces' sources by the ids its faces take.
    fn add(&mut self, region: &Part, found: Attribution) -> Result<Made> {
        let (body, made_faces) = match &mut self.part {
            None => {
                // The first region is the part, with its own ids.
                let part = region.fork()?;
                let [body] = <[ModellingBody; 1]>::try_from(part.bodies()).map_err(|bodies| {
                    failed(format!("a region has {} bodies, not one", bodies.len()))
                })?;
                let faces = part
                    .faces()
                    .iter()
                    .map(|face| (face.debug_record_key(), face.debug_record_key()))
                    .collect::<Vec<_>>();
                self.part = Some(part);
                (body.debug_record_key(), faces)
            }
            Some(part) => {
                let before = part
                    .bodies()
                    .iter()
                    .map(ModellingBody::debug_record_key)
                    .collect::<BTreeSet<_>>();
                let mut next = part.fork()?;
                next.edit_session(MATERIAL, &[], |op| {
                    golf_ops::apply_gather(op, &[region.part()])
                })?;
                let bodies = next.bodies();
                let mut added = bodies
                    .iter()
                    .map(ModellingBody::debug_record_key)
                    .filter(|id| !before.contains(id));
                let (Some(body), None) = (added.next(), added.next()) else {
                    return Err(failed("a region did not add one body"));
                };
                let source_part = region.part().key();
                let faces = next
                    .operation_record()
                    .into_iter()
                    .flat_map(|record| &record.sources)
                    .filter_map(|&(made, source)| match (made, source.key) {
                        (Entity::Face(made), Entity::Face(from)) if source.part == source_part => {
                            Some((
                                EntityId::from(Entity::Face(made)),
                                EntityId::from(Entity::Face(from)),
                            ))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                *part = next;
                (body, faces)
            }
        };
        let part = self
            .part
            .as_ref()
            .ok_or_else(|| failed("no part was made"))?;
        let body = part.debug_body_by_record_key(&body)?;
        let Attribution {
            sources,
            unknown: mut reasons,
        } = found;
        // The region is in the part now: a face without a handle loses only its sources.
        let mut faces = Vec::with_capacity(made_faces.len());
        for (made, from) in made_faces {
            match part.debug_entity_by_record_key(made) {
                Some(EntityHandle::Face(face)) => faces.push(MaterialFace {
                    face,
                    sources: sources.get(&from).cloned().unwrap_or_default(),
                }),
                _ => reasons.push(format!("the gathered face {made:?} has no handle")),
            }
        }
        let unattributed = faces.iter().filter(|f| f.sources.is_empty()).count();
        Ok(Made {
            body,
            faces,
            unattributed,
            reasons,
        })
    }

    /// The part, with every region's handles bound to its last version; an empty part where no
    /// region was made.
    fn finish(self, regions: &mut [MaterialRegion]) -> Result<Part> {
        let Some(part) = self.part else {
            return Part::empty();
        };
        for region in regions.iter_mut() {
            if let Some(body) = &mut region.body {
                *body = part.debug_body_by_record_key(&body.debug_record_key())?;
            }
            for face in &mut region.faces {
                face.face = part.debug_face_by_record_key(&face.face.debug_record_key())?;
            }
        }
        Ok(part)
    }
}

fn failed(message: impl Into<String>) -> ModelError {
    ModelError::new(ErrorKind::Failed, MATERIAL, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drilled block placed away from the origin.
    fn drilled() -> Part {
        let mut part = Part::cuboid(20., 20., 10., None).expect("a block");
        part.cut(&Part::cylinder(3., 10., None).expect("a pin"))
            .expect("a hole");
        part
    }

    #[test]
    fn a_side_of_one_solid_gives_the_sources_matching_gives_without_matching() {
        let part = drilled();
        let pose = Location::translation(5., -3., 2.).expect("finite location");
        let members = [DetailMember {
            part: &part,
            owners: None,
            pose,
        }];
        let side = Side::placed(&members, "before").expect("a side");
        assert_eq!(side.single, Some(0));
        let direct = side.united_sources([&members, &members], MatchSide::Before, MATCH);
        let matched = side.sources_of(&side.united, [&members, &members], MatchSide::Before, MATCH);
        assert!(direct.unknown.is_empty() && matched.unknown.is_empty());
        assert_eq!(direct.sources.len(), part.faces().len());
        assert_eq!(direct.sources, matched.sources);
    }

    #[test]
    fn a_side_of_several_solids_has_no_single_member() {
        let (a, b) = (drilled(), drilled());
        let members = [
            DetailMember {
                part: &a,
                owners: None,
                pose: Location::IDENTITY,
            },
            DetailMember {
                part: &b,
                owners: None,
                pose: Location::translation(30., 0., 0.).expect("finite location"),
            },
        ];
        let side = Side::placed(&members, "after").expect("a side");
        assert_eq!(side.single, None);
        let found = side.united_sources([&members, &members], MatchSide::After, MATCH);
        assert!(found.unknown.is_empty());
        assert_eq!(found.sources.len(), 2 * part_faces(&a));
    }

    fn part_faces(part: &Part) -> usize {
        part.faces().len()
    }

    const MATCH: Matcher = &|part, placed| part.match_faces(placed, Tolerance::Default);

    /// A matcher that fails, as matching a face golf cannot read does.
    const FAILING: Matcher = &|_, _| Err(failed("this face cannot be read"));

    fn half(x: f64) -> (Part, Location) {
        let part = Part::cuboid(10., 20., 10., None).expect("a half");
        (
            part,
            Location::translation(x, 0., 0.).expect("finite location"),
        )
    }

    #[test]
    fn regions_whose_faces_cannot_be_matched_are_kept_unattributed_with_the_reason() {
        let (whole, (left, at_left), (right, at_right)) = (
            Part::cuboid(20., 20., 10., None).expect("a block"),
            half(-5.),
            {
                let (mut part, at) = half(5.);
                part.cut(&Part::cylinder(2., 10., None).expect("a pin"))
                    .expect("a hole");
                (part, at)
            },
        );
        let before = [DetailMember {
            part: &whole,
            owners: None,
            pose: Location::IDENTITY,
        }];
        let after = [
            DetailMember {
                part: &left,
                owners: None,
                pose: at_left,
            },
            DetailMember {
                part: &right,
                owners: None,
                pose: at_right,
            },
        ];
        for method in [crate::DiffMethod::Exact, crate::DiffMethod::Mesh] {
            let options = DiffOptions {
                method,
                chord: Some(0.05),
                ..DiffOptions::default()
            };
            let delta = material_diff_matching(&before, &after, &options, FAILING)
                .expect("the diff stands when its faces cannot be matched");
            let expected = material_diff(&before, &after, &options).expect("a material diff");
            assert_eq!(delta.diff.totals(), expected.diff.totals());
            assert_eq!(delta.unmaterialised(), 0, "{method:?}");
            assert_eq!(delta.regions.len(), expected.regions.len());
            for region in &delta.regions {
                assert!(region.body.is_some() && region.error.is_none());
                assert!(!region.faces.is_empty());
                // The before side is one block, whose faces keep its ids: a mesh region can still
                // name them without matching. Nothing else is guessed.
                let unnamed = region.faces.iter().filter(|f| f.sources.is_empty()).count();
                assert_eq!(region.unattributed, unnamed);
                assert!(
                    region
                        .faces
                        .iter()
                        .flat_map(|f| &f.sources)
                        .all(|s| method == crate::DiffMethod::Mesh && s.side == MatchSide::Before)
                );
                assert!(region.unattributed > 0, "{method:?} {:?}", region.role);
                assert!(
                    region
                        .unattributed_reasons
                        .iter()
                        .any(|reason| reason.contains("this face cannot be read")),
                    "{:?}",
                    region.unattributed_reasons
                );
            }
        }
    }
}
