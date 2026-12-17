/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The result: a new part from the regions kept, its edges the operands' edges cut at their
//! splits, each piece sharing its edge's curve, and the sections.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::Umm;
use golf_core::part::Batch;
use golf_core::part::BatchEntity;
use golf_core::part::BatchRef;
use golf_core::part::Coedge;
use golf_core::part::EdgeKey as RawEdgeKey;
use golf_core::part::Entity;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::Reason;
use golf_core::part::VertexKey as RawVertexKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::FaceId;
use super::OperandEdge;
use super::arrange::Piece;
use super::arrange::PieceKind;
use super::arrange::Region;
use super::sections::Found;
use super::sections::SectionCurve;
use super::sections::geometry;
use super::sections::on_surface;
use super::tolerances::Tolerances;
use crate::OpError;
use crate::curves::Uncertainty;
use crate::curves::pcurve_covers_edge;
use crate::curves::pcurve_over;

type EdgeKey = BatchRef<golf_core::part::Edge>;
type VertexKey = BatchRef<golf_core::part::Vertex>;
type DraftCoedge = Coedge<EdgeKey>;

struct EdgeInput {
    original: Option<OperandEdge>,
    curve: Arc<golf_core::geometry::SpaceCurve>,
    range: (Umm, Umm),
    tolerance: f64,
}

struct Builder<'e, 'b, 'i> {
    edit: &'e mut Batch<'b>,
    operands: [&'i Part; 2],
    found: &'i Found,
    tolerances: Tolerances,
    vertices: HashMap<usize, VertexKey>,
    /// Operand 0's vertex at each point that is one, which the result keeps.
    target_vertices: HashMap<usize, RawVertexKey>,
    /// Operand 0's edges whose ends are the vertices that stand for their points in the result.
    /// Where operand 0 has two vertices at one point, an edge at the other one cannot stay.
    staying_edges: &'i HashSet<RawEdgeKey>,
    /// Each new edge, and whether it runs against the piece or section it was looked up for.
    pieces: HashMap<(OperandEdge, usize), (EdgeKey, bool)>,
    sections: HashMap<usize, (EdgeKey, bool)>,
    /// The new edges by their end points, with the point halfway along each and the reach of the
    /// operand's edge it was made for (0 for a section), so that the operands' edges along one
    /// curve become one edge.
    by_ends: HashMap<[usize; 2], Vec<(EdgeKey, Point3, f64)>>,
    /// Operand 0's edges that stay and are not split, by their end points, with the point halfway
    /// along each and its reach, so that a new edge along one is that edge, whichever is made
    /// first.
    staying_by_ends: HashMap<[usize; 2], Vec<(RawEdgeKey, Point3, f64)>>,
    /// The curves of each operand's faces, each with the placements it has there.
    known: [KnownCurves; 2],
    inputs: HashMap<EdgeKey, EdgeInput>,
    tool_sources: Option<&'i super::Copied>,
    edge_origins: HashMap<EdgeKey, [bool; 2]>,
    /// The edges made along sections.
    section_edges: Vec<EdgeKey>,
    /// Edges made along parts of marks, which faces either side are not merged across.
    mark_edges: Vec<EdgeKey>,
}

/// How the faces built from the regions become the result's shells.
#[derive(Clone, Copy)]
pub(crate) enum Assembly<'a> {
    /// The faces are grouped into shells and bodies again, and faces either side of a new edge on
    /// one surface are merged. Holds the sources of the second operand's entities where it is a
    /// copy.
    Boolean(Option<&'a super::Copied>),
    /// Each face built from a region of a face goes into that face's shells. No faces are merged,
    /// and no edges are joined at a vertex the first operand had.
    Split(Option<&'a super::Copied>),
}

/// The shares of the way along a piece at which it is checked to lie on another face's surface.
const PIECE_SHARES: [f64; 3] = [0., 0.5, 1.];
/// How many times the furthest a face's edges run off its surface the surface is carried on.
const SURFACE_MARGIN: f64 = 2.;

/// A coedge's fitted pcurve, the distance it was fitted to, and its edge's tolerance.
type Fit = (golf_core::geometry::Pcurve, f64, f64);

pub(crate) fn build(
    operation: &mut Operation,
    operands: [&Part; 2],
    kept: &[(&Region, bool, bool)],
    groups: &super::body_groups::Groups,
    found: &Found,
    tolerances: Tolerances,
    assembly: Assembly<'_>,
) -> Result<super::EdgeOrigins, OpError> {
    let (tool_sources, split) = match assembly {
        Assembly::Boolean(sources) => (sources, false),
        Assembly::Split(sources) => (sources, true),
    };
    operation.step(|operation| {
        let target_vertices = found
            .vertices
            .iter()
            .filter(|((o, _), _)| *o == 0)
            .map(|(&(_, v), &id)| (id, v))
            .collect::<HashMap<_, _>>();
        let staying_edges = operands[0]
            .edges()
            .filter(|(_, e)| {
                e.ends().iter().all(|v| {
                    found
                        .vertices
                        .get(&(0, *v))
                        .is_some_and(|id| target_vertices.get(id) == Some(v))
                })
            })
            .map(|(k, _)| k)
            .collect::<HashSet<_>>();
        let staying_by_ends = operands[0]
            .edges()
            .filter(|&(k, _)| {
                staying_edges.contains(&k) && !found.splits.contains_key(&OperandEdge(0, k))
            })
            .filter_map(|(k, e)| {
                let [a, b] = e
                    .ends()
                    .map(|v| found.vertices.get(&(0, v)).map(|&id| found.points.root(id)));
                let (from, to) = e.range();
                let middle = e.curve_local().point(Umm((from.0 + to.0) / 2.));
                let reach = tolerances.reach(found.owns.edge(0, k));
                Some(([a?, b?], k, middle, reach))
            })
            .fold(
                HashMap::<[usize; 2], Vec<(RawEdgeKey, Point3, f64)>>::new(),
                |mut map, (ends, k, middle, reach)| {
                    map.entry(ends).or_default().push((k, middle, reach));
                    map
                },
            );
        // Faces of operand 0 that nothing cuts, on no face of the other.
        let untouched = |f: golf_core::part::FaceKey| {
            let face = FaceId(0, f);
            found.on(face).next().is_none()
                && !found.coincident.iter().any(|&(a, _, _)| a == face)
                && operands[0].face_record(f).is_ok_and(|r| {
                    r.loops().iter().flatten().all(|coedge| {
                        let e = coedge.edge_key();
                        staying_edges.contains(&e) && !found.splits.contains_key(&OperandEdge(0, e))
                    })
                })
        };
        let mut edit = operation.batch()?;
        let mut b = Builder {
            edit: &mut edit,
            operands,
            inputs: HashMap::new(),
            tool_sources,
            edge_origins: HashMap::new(),
            section_edges: Vec::new(),
            mark_edges: Vec::new(),
            found,
            tolerances,
            vertices: HashMap::new(),
            target_vertices,
            staying_edges: &staying_edges,
            pieces: HashMap::new(),
            sections: HashMap::new(),
            by_ends: HashMap::new(),
            staying_by_ends,
            known: [0, 1].map(|o| {
                let sections = found.sections.iter().filter_map(|s| match &s.curve {
                    SectionCurve::New(c) => Some(c.borrowed()),
                    SectionCurve::Edge(_) => None,
                });
                operands[o]
                    .edges()
                    .map(|(_, e)| e.curve_local())
                    .chain(sections)
                    .collect()
            }),
        };
        // Operand 0's faces still in the result.
        let mut staying = HashSet::new();
        let mut face_groups = Vec::new();
        // Each face for a region of operand 0's faces, and the face it comes from.
        let mut face_from = Vec::new();
        // Faces added for regions of operand 0's faces, by the face they come from.
        let mut added =
            HashMap::<golf_core::part::FaceKey, Vec<BatchRef<golf_core::part::Face>>>::new();
        for &(region, flip, on) in kept {
            let (operand, from) = (region.face.0, region.face.1);
            // In a split, a region with no loops is a face nothing cuts, kept as it is even where
            // it lies on a face of the other operand.
            if operand == 0 && !flip && (untouched(from) || (split && region.loops.is_empty())) {
                // Its edges stay, so that the other operand's edges along them join them.
                for e in operands[0].face_record(from)?.edges_uncached() {
                    let stops = b.stops(OperandEdge(0, e))?;
                    b.piece(OperandEdge(0, e), 0, &stops)?;
                }
                face_groups.push((b.edit.face(from)?, groups.faces[&region.face]));
                face_from.push((b.edit.face(from)?, from));
                staying.insert(from);
                continue;
            }
            let face = operands[operand].face_record(from)?;
            let mut loops = Vec::new();
            for l in &region.loops {
                let mut coedges = Vec::new();
                for piece in l {
                    coedges.extend(b.coedges(piece)?);
                }
                // Pieces of a loop between points the result makes one are one coedge.
                let same =
                    |x: &DraftCoedge, y: &DraftCoedge| x.edge == y.edge && x.reversed == y.reversed;
                coedges.dedup_by(|x, y| same(x, y));
                while coedges.len() > 1 && same(&coedges[0], &coedges[coedges.len() - 1]) {
                    coedges.pop();
                }
                if !l.is_empty() && coedges.is_empty() {
                    continue;
                }
                if flip {
                    coedges = crate::orient::reversed(coedges);
                }
                loops.push(coedges);
            }
            if !region.loops.is_empty() && loops.is_empty() {
                continue;
            }
            let (mut surface, same_sense, surface_tolerance) =
                b.surface(region, face.same_sense() != flip, on)?;
            let kept = surface.same_geometry(&face.surface_local());
            let mut fits = b.fitted(&loops, &surface, surface_tolerance, operand, kept)?;
            // Where edges run off the surface further than their tolerances, as past where it
            // ends, the surface carried on that far is taken if they lie nearer it.
            let off = fits.iter().flatten().map(|f| f.1 - f.2).fold(0., f64::max);
            let mut carried = false;
            if off > tolerances.base()
                && let Some((longer, _)) = surface.geometry.extended(SURFACE_MARGIN * off)
            {
                let longer = Arc::new(golf_core::geometry::Placed::new(longer, surface.isometry));
                let refits = b.fitted(&loops, &longer, surface_tolerance, operand, false)?;
                let worst =
                    |fits: &[Option<Fit>]| fits.iter().flatten().map(|f| f.1).fold(0., f64::max);
                if worst(&refits) + tolerances.base() < worst(&fits) {
                    (surface, fits, carried) = (longer, refits, true);
                }
            }
            for (c, fit) in loops.iter_mut().flatten().zip(fits) {
                if let Some((pcurve, error, _)) = fit {
                    c.set_pcurve(Some(Arc::new(pcurve)));
                    // The edge must hold its fitted pcurve.
                    b.edit.raise_edge_tolerance(c.edge, error, Reason::Fit)?;
                    let input = b
                        .inputs
                        .get_mut(&c.edge)
                        .ok_or(OpError::Invalid("an edge has no construction input"))?;
                    input.tolerance = input.tolerance.max(error);
                }
            }
            let sources = b.sources(operand, Entity::Face(from))?;
            // The first retained region replaces the target face; later regions are additions.
            if operand == 0 && !flip && !staying.contains(&from) {
                let reference = b.edit.face(from)?;
                if carried {
                    let shape = b.edit.add_surface(surface.geometry.clone())?;
                    b.edit
                        .set_face_surface(reference, shape, surface.isometry, same_sense)?;
                }
                b.edit.set_face_loops(reference, loops)?;
                for source in sources {
                    b.edit
                        .add_continuation(BatchEntity::Face(reference), source)?;
                }
                face_groups.push((b.edit.face(from)?, groups.faces[&region.face]));
                face_from.push((b.edit.face(from)?, from));
                staying.insert(from);
                continue;
            }
            let made = b
                .edit
                .add_placed_face(&surface, same_sense, loops, surface_tolerance)?;
            b.edit
                .set_face_tolerance(made, surface_tolerance, face.tolerance_is_maximum())?;
            for source in sources {
                b.edit.add_continuation(BatchEntity::Face(made), source)?;
            }
            let source = operands[operand];
            b.edit.set_face_colour(made, source.own_face_colour(from))?;
            let marks = source
                .face_marks(from)
                .map(|(key, mark)| {
                    let curve = mark.curve_on(face.owned_surface_local())?;
                    let (pcurve, error) = pcurve_over(
                        &surface,
                        &curve,
                        mark.range(),
                        tolerances.base(),
                        Uncertainty {
                            curve: mark.tolerance,
                            surface: face.tolerance(),
                        },
                    )?;
                    let mut moved = mark.with_pcurve(pcurve, mark.range())?;
                    moved.tolerance = moved.tolerance.max(error);
                    Ok(golf_core::part::MarkInput::Made(
                        moved,
                        b.sources(operand, Entity::Mark(key))?,
                    ))
                })
                .collect::<Result<Vec<_>, OpError>>()?;
            if !marks.is_empty() {
                b.edit.set_face_marks(made, marks)?;
            }
            face_groups.push((made, groups.faces[&region.face]));
            if operand == 0 {
                added.entry(from).or_default().push(made);
                face_from.push((made, from));
            }
        }
        let edge_origins = b.edge_origins;
        let section_edges = b.section_edges;
        let mark_edges = b.mark_edges;
        for (f, _) in operands[0].faces() {
            if !staying.contains(&f) {
                let reference = edit.face(f)?;
                edit.remove_face(reference)?;
            }
        }
        for (key, shell) in operands[0].shells() {
            let faces = shell.face_keys().collect::<Vec<_>>();
            let grows = split && faces.iter().any(|f| added.contains_key(f));
            if grows || faces.iter().any(|face| !staying.contains(face)) {
                let mut retained = faces
                    .iter()
                    .filter(|face| staying.contains(face))
                    .map(|&face| edit.face(face))
                    .collect::<Result<Vec<_>, _>>()?;
                if split {
                    retained.extend(faces.iter().flat_map(|f| added.get(f)).flatten().copied());
                }
                let reference = edit.shell(key)?;
                edit.set_shell_faces(reference, retained)?;
            }
        }
        let result = edit.materialize()?;
        let mut origins = super::EdgeOrigins::default();
        for (face, group) in face_groups {
            origins.1.insert(result.face(face)?, group);
        }
        for (face, from) in face_from {
            origins.3.insert(result.face(face)?, from);
        }
        for (edge, operands) in edge_origins {
            // An edge made for pieces that no loop kept is not in the result.
            match result.edge(edge) {
                Ok(key) => origins.add(key, operands),
                Err(golf_core::part::OperationError::Removed) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let section_edges = match split {
            true => section_edges,
            false => mark_edges,
        };
        for edge in section_edges {
            match result.edge(edge) {
                Ok(key) => {
                    origins.2.insert(key);
                }
                Err(golf_core::part::OperationError::Removed) => {}
                Err(error) => return Err(error.into()),
            }
        }
        origins.remap(operation.remove_unused()?.changes(), [])?;
        if split {
            // Every face and vertex the part had stays: only edges this split made are joined.
            let mut before = operands[0]
                .vertices()
                .map(|(v, _)| v)
                .collect::<HashSet<_>>();
            before.extend(kept_vertices(operation.part()?, found));
            super::clean::join_edges(
                operation,
                tolerances.base(),
                &mut origins,
                super::clean::Scope::Touched,
                HashSet::new(),
                &before,
            )?;
            return Ok(origins);
        }
        super::clean::remove_slits(operation, &mut origins)?;
        crate::assemble::part_shared_edges(operation, &mut origins)?;
        crate::assemble::part_shared_vertices(operation, &mut origins)?;
        let changes = crate::assemble::shells_with_groups(operation, Some((groups, &origins.1)))?;
        origins.remap(&changes, [])?;
        let kept = kept_vertices(operation.part()?, found);
        super::clean::clean(
            operation,
            tolerances.base(),
            &mut origins,
            super::clean::Scope::Touched,
            &kept,
        )?;
        Ok(origins)
    })
}

/// The vertices of `part` within reach of a point `found` keeps.
fn kept_vertices(part: &Part, found: &Found) -> HashSet<golf_core::part::VertexKey> {
    if found.kept_points.is_empty() {
        return HashSet::new();
    }
    part.vertices()
        .filter(|(_, v)| {
            found
                .kept_points
                .iter()
                .any(|&(p, reach)| (v.point_local() - p).length() <= reach)
        })
        .map(|(k, _)| k)
        .collect()
}

impl Builder<'_, '_, '_> {
    fn sources(
        &self,
        operand: usize,
        entity: Entity,
    ) -> Result<Vec<golf_core::part::SourceEntity>, OpError> {
        if operand == 1
            && let Some(sources) = self.tool_sources.and_then(|map| map.get(&entity))
        {
            return Ok(sources.clone());
        }
        Ok(vec![self.operands[operand].source(entity)?])
    }

    /// The surface for a face from `region`, its sense on it, and the face's tolerance: where the
    /// region's face, of the second operand, lies on a face of the first, the first's surface,
    /// with the larger of the two faces' tolerances, so that cleaning can merge faces on it. A
    /// region not `on` that face takes it only where the region lies on its surface.
    fn surface(
        &self,
        region: &Region,
        same_sense: bool,
        on: bool,
    ) -> Result<
        (
            Arc<golf_core::geometry::Placed<golf_core::geometry::Surface>>,
            bool,
            f64,
        ),
        OpError,
    > {
        let face = region.face;
        let own = self.operands[face.0].face_record(face.1)?;
        let partner = self
            .found
            .coincident
            .iter()
            .find(|&&(_, fb, _)| face.0 == 1 && fb == face);
        let Some(&(fa, _, same)) = partner else {
            return Ok((own.owned_surface_local(), same_sense, own.tolerance()));
        };
        let theirs = self.operands[0].face_record(fa.1)?;
        // A region off the other face is made on its surface only where it lies on it: the
        // surface may end before the region does, or move away from it.
        let reach = self.tolerances.reach(self.found.owns.faces(fa, face));
        let lies_on = geometry(self.operands[0].view(), fa.1)
            .is_some_and(|g| on_surface(g.surface, &region.inside, reach));
        if !on && !lies_on {
            return Ok((own.owned_surface_local(), same_sense, own.tolerance()));
        }
        // Nor where its boundary runs off the surface, as past where the surface ends: its edges'
        // pcurves on it would stop there.
        let tolerance = own
            .tolerance()
            .max(theirs.tolerance())
            .max(self.tolerances.base());
        let covers = geometry(self.operands[0].view(), fa.1).is_some_and(|g| {
            region
                .loops
                .iter()
                .flatten()
                .flat_map(|piece| {
                    PIECE_SHARES
                        .map(|f| self.piece_point(piece, piece.from + (piece.to - piece.from) * f))
                })
                .all(|p| p.is_none_or(|p| on_surface(g.surface, &p, tolerance)))
        });
        if !covers {
            return Ok((own.owned_surface_local(), same_sense, own.tolerance()));
        }
        // Whether the two surfaces' normals agree.
        let agree = (own.same_sense() == theirs.same_sense()) == same;
        Ok((
            theirs.owned_surface_local(),
            same_sense == agree,
            own.tolerance().max(theirs.tolerance()),
        ))
    }

    fn piece_point(&self, piece: &Piece, t: f64) -> Option<Point3> {
        let edge = |e: OperandEdge| {
            Some(
                self.operands[e.0]
                    .edge(e.1)
                    .ok()?
                    .curve_local()
                    .point(Umm(t)),
            )
        };
        match piece.kind {
            PieceKind::Edge(e) => edge(e),
            PieceKind::Section(index) => match &self.found.sections.get(index)?.curve {
                SectionCurve::Edge(e) => edge(*e),
                SectionCurve::New(curve) => Some(curve.point(Umm(t))),
            },
        }
    }

    /// Whether `curve` is one of operand `o`'s edge curves or a section's, so that its pcurves on
    /// `o`'s faces are already known.
    /// For each coedge of `loops`, a pcurve on `surface` where it needs one: every coedge's
    /// unless `kept`, the surface of its face, and then those on another operand's curve or with
    /// none.
    fn fitted(
        &self,
        loops: &[Vec<DraftCoedge>],
        surface: &golf_core::geometry::Placed<golf_core::geometry::Surface>,
        surface_tolerance: f64,
        operand: usize,
        kept: bool,
    ) -> Result<Vec<Option<Fit>>, OpError> {
        loops
            .iter()
            .flatten()
            .map(|c| {
                let edge = self
                    .inputs
                    .get(&c.edge)
                    .ok_or(OpError::Invalid("an edge has no construction input"))?;
                let curve = edge.curve.borrowed();
                if kept && self.own(operand, curve) && c.pcurve.is_some() {
                    return Ok(None);
                }
                let uncertainty = Uncertainty {
                    curve: edge.tolerance,
                    surface: surface_tolerance,
                };
                let (pcurve, error) = pcurve_over(
                    surface,
                    curve,
                    edge.range,
                    self.tolerances.base(),
                    uncertainty,
                )?;
                let replacement = unstalled(&pcurve, surface, edge, self.tolerances.base());
                let (pcurve, sampled) = replacement.unwrap_or((pcurve, 0.));
                Ok(Some((pcurve, error.max(sampled), edge.tolerance)))
            })
            .collect()
    }

    fn own(&self, o: usize, curve: golf_core::geometry::SpaceCurveRef<'_>) -> bool {
        self.known[o].contains(curve)
    }

    /// Find an edge between the same ends whose interior passes the check in `off`,
    /// which may tighten the search reach for original spans. Return the edge and
    /// whether it runs back. A closed edge, whose ends are one point, runs back where `back` says
    /// it does at `middle`.
    fn along_ends<K: Copy>(
        edges: &HashMap<[usize; 2], Vec<(K, Point3, f64)>>,
        ends: [usize; 2],
        middle: Point3,
        near: f64,
        reach: f64,
        off: impl Fn(K, f64) -> Option<f64>,
        back: impl Fn(K) -> bool,
    ) -> Option<(K, bool)> {
        [(ends, false), ([ends[1], ends[0]], true)]
            .into_iter()
            .find_map(|(key, opposite)| {
                edges
                    .get(&key)?
                    .iter()
                    .find(|&&(e, m, r)| {
                        let budget = near.max(r).max(reach);
                        off(e, budget).is_some_and(|d| (m - middle).length() <= near || d <= budget)
                    })
                    .map(|&(e, ..)| match ends[0] == ends[1] {
                        true => (e, back(e)),
                        false => (e, opposite),
                    })
            })
    }

    /// The new edge from `ends[0]` to `ends[1]` through `middle`, running along `direction`
    /// there, made by `make` where there is none, and whether an existing one runs the other way.
    fn shared(
        &mut self,
        ends: [usize; 2],
        (middle, direction): (Point3, Vector3),
        source: Option<(OperandEdge, [Point3; 2], [Point3; 2])>,
        reach: f64,
        make: impl FnOnce(&mut Self) -> Result<EdgeKey, OpError>,
    ) -> Result<(EdgeKey, bool), OpError> {
        let ends = ends.map(|id| self.found.points.root(id));
        let near = self.tolerances.merge();
        // Edges between points joined from further apart can be that far apart between them.
        let reach = ends
            .iter()
            .map(|&id| self.found.points.joined_tolerance(id))
            .fold(reach, f64::max);
        let foot = |curve: golf_core::geometry::SpaceCurveRef<'_>| {
            curve.project_for_or(&middle, None, ProjectionRequest::Foot(near.max(reach)))
        };
        // The distance from the middle to the nearest point of an edge, within its range.
        let off = |original: Option<OperandEdge>,
                   curve: golf_core::geometry::SpaceCurveRef<'_>,
                   (from, to): (Umm, Umm),
                   budget: f64| {
            // Joined corners and a common midpoint alone cannot establish
            // that two original spans agree. Check the interior on either
            // side in the other edge's own parameter range.
            let mut budget = budget;
            if let Some((input, points, samples)) = source {
                if let Some(old) = original
                    && input.0 != old.0
                {
                    // A common endpoint can have been fitted at two different
                    // positions. Only allow that measured discrepancy, never
                    // the full spread of unrelated edges meeting there.
                    let shared = [old, input]
                        .map(|e| self.tolerances.reach(self.found.owns.edge(e.0, e.1)))
                        .into_iter()
                        .fold(budget, f64::min);
                    let [a, b] = [from, to].map(|t| curve.point(t));
                    let gap = |[p, q]: [Point3; 2]| (a - p).length().max((b - q).length());
                    let offset = gap(points).min(gap([points[1], points[0]]));
                    budget = budget.min(shared + offset);
                }
                if !follows(curve, (from, to), samples, budget) {
                    return None;
                }
            }
            let t = foot(curve).ok()?.0;
            let t = super::sections::in_range(t, (from.0, to.0), curve.period());
            let d = (curve.point(Umm(t)) - middle).length();
            (d <= budget).then_some(d)
        };
        // Whether an edge runs against `direction` where it passes nearest the middle.
        let back = |curve: golf_core::geometry::SpaceCurveRef<'_>| {
            foot(curve).is_ok_and(|t| curve.tangent(t).dot(direction) < 0.)
        };
        if let Some(found) = Self::along_ends(
            &self.by_ends,
            ends,
            middle,
            near,
            reach,
            |key, budget| {
                let edge = self.inputs.get(&key)?;
                off(edge.original, edge.curve.borrowed(), edge.range, budget)
            },
            |key| {
                self.inputs
                    .get(&key)
                    .is_some_and(|edge| back(edge.curve.borrowed()))
            },
        ) {
            return Ok(found);
        }
        // An edge of operand 0 that stays and has not been reached yet.
        if let Some((e, opposite)) = Self::along_ends(
            &self.staying_by_ends,
            ends,
            middle,
            near,
            reach,
            |key, budget| {
                let edge = self.operands[0].edge_record(key).ok()?;
                off(
                    Some(OperandEdge(0, key)),
                    edge.curve_local(),
                    edge.range(),
                    budget,
                )
            },
            |key| {
                self.operands[0]
                    .edge_record(key)
                    .is_ok_and(|edge| back(edge.curve_local()))
            },
        ) {
            let edge = OperandEdge(0, e);
            let stops = self.stops(edge)?;
            let (reference, _) = self.piece(edge, 0, &stops)?;
            return Ok((reference, opposite));
        }
        let e = make(self)?;
        self.by_ends
            .entry(ends)
            .or_default()
            .push((e, middle, reach));
        Ok((e, false))
    }

    fn vertex(&mut self, id: usize) -> Result<VertexKey, OpError> {
        let id = self.found.points.root(id);
        if let Some(&v) = self.vertices.get(&id) {
            return Ok(v);
        }
        let found = self.found;
        let tolerance = self
            .tolerances
            .base()
            .max(found.points.joined_tolerance(id));
        let v = match self.target_vertices.get(&id) {
            // Operand 0's vertex there, raised where points further from it were merged into it.
            Some(&v) => {
                let reference = self.edit.vertex(v)?;
                self.edit
                    .raise_vertex_tolerance(reference, tolerance, Reason::Merge)?;
                reference
            }
            None => self.edit.add_vertex(found.points.points[id], tolerance)?,
        };
        self.vertices.insert(id, v);
        Ok(v)
    }

    /// Each point along an operand's edge where it is cut: its parameter and point, increasing.
    fn stops(&self, edge: OperandEdge) -> Result<Vec<(f64, usize)>, OpError> {
        let rec = self.operands[edge.0].edge_record(edge.1)?;
        let (from, to) = rec.range();
        let [a, b] = rec
            .ends()
            .map(|v| self.found.vertices.get(&(edge.0, v)).copied());
        let (Some(a), Some(b)) = (a, b) else {
            return Err(OpError::Invalid("an edge whose vertices were not read"));
        };
        let mut stops = vec![(from.0, a)];
        stops.extend(self.found.splits.get(&edge).into_iter().flatten().copied());
        stops.push((to.0, b));
        // Stops at points found to be one are one stop: the first, or the end.
        let points = &self.found.points;
        let stops = stops
            .into_iter()
            .map(|(t, id)| (t, points.root(id)))
            .collect::<Vec<_>>();
        let last = stops.len() - 1;
        let keep = (0..stops.len())
            .map(|k| {
                k == 0 || k == last || (stops[k].1 != stops[k - 1].1 && stops[k].1 != stops[last].1)
            })
            .collect::<Vec<_>>();
        Ok(stops
            .into_iter()
            .zip(keep)
            .filter_map(|(stop, keep)| keep.then_some(stop))
            .collect())
    }

    /// The new edge for piece `k` of an operand's edge between its stops, and whether it runs
    /// against the piece.
    fn piece(
        &mut self,
        edge: OperandEdge,
        k: usize,
        stops: &[(f64, usize)],
    ) -> Result<(EdgeKey, bool), OpError> {
        let made = self.piece_input(edge, k, stops)?;
        self.edge_origins.entry(made.0).or_default()[edge.0] = true;
        Ok(made)
    }

    fn piece_input(
        &mut self,
        edge: OperandEdge,
        k: usize,
        stops: &[(f64, usize)],
    ) -> Result<(EdgeKey, bool), OpError> {
        if let Some(&e) = self.pieces.get(&(edge, k)) {
            return Ok(e);
        }
        let rec = self.operands[edge.0].edge_record(edge.1)?;
        let half = Umm((stops[k].0 + stops[k + 1].0) / 2.);
        let (middle, direction) = (
            rec.curve_local().point(half),
            rec.curve_local().tangent(half),
        );
        // A loose incident face cannot make two different arcs one.
        let reach = self.tolerances.reach(self.found.owns.edge(edge.0, edge.1));
        // An edge of operand 0 that is not split, and whose ends stay, keeps its key.
        if edge.0 == 0 && stops.len() == 2 && self.staying_edges.contains(&edge.1) {
            for &id in &[stops[0].1, stops[1].1] {
                self.vertex(id)?;
            }
            let ends = [stops[0].1, stops[1].1].map(|id| self.found.points.root(id));
            let reference = self.edit.edge(edge.1)?;
            self.inputs.insert(
                reference,
                EdgeInput {
                    original: Some(edge),
                    curve: rec.owned_curve_local(),
                    range: rec.range(),
                    tolerance: rec.tolerance(),
                },
            );
            self.by_ends
                .entry(ends)
                .or_default()
                .push((reference, middle, reach));
            self.pieces.insert((edge, k), (reference, false));
            return Ok((reference, false));
        }
        let made = self.shared(
            [stops[k].1, stops[k + 1].1],
            (middle, direction),
            Some((
                edge,
                [stops[k].0, stops[k + 1].0].map(|t| rec.curve_local().point(Umm(t))),
                [stops[k].0, stops[k + 1].0]
                    .map(|t| rec.curve_local().point(Umm((half.0 + t) / 2.))),
            )),
            reach,
            |b| {
                let ends = [b.vertex(stops[k].1)?, b.vertex(stops[k + 1].1)?];
                let made = b.edit.add_placed_edge(
                    &rec.owned_curve_local(),
                    (Umm(stops[k].0), Umm(stops[k + 1].0)),
                    ends,
                    rec.tolerance(),
                )?;
                b.edit
                    .set_edge_tolerance(made, rec.tolerance(), rec.tolerance_is_maximum())?;
                b.inputs.insert(
                    made,
                    EdgeInput {
                        original: Some(edge),
                        curve: rec.owned_curve_local(),
                        range: (Umm(stops[k].0), Umm(stops[k + 1].0)),
                        tolerance: rec.tolerance(),
                    },
                );
                // A new edge along the second operand's edge lies where it cuts a face of the
                // first, as a section's does.
                if edge.0 == 1 {
                    b.section_edges.push(made);
                }
                Ok(made)
            },
        )?;
        // Also where an edge of the other operand along it made it first.
        for source in self.sources(edge.0, Entity::Edge(edge.1))? {
            self.edit
                .add_continuation(BatchEntity::Edge(made.0), source)?;
        }
        self.pieces.insert((edge, k), made);
        Ok(made)
    }

    /// The coedges along part of an operand's edge, in the direction it runs from `from` to `to`.
    /// On a closed edge the part can run past the range's end into its start, or all the way round.
    fn along_edge(
        &mut self,
        edge: OperandEdge,
        from: f64,
        to: f64,
        pcurve: &Arc<golf_core::geometry::Pcurve>,
    ) -> Result<Vec<DraftCoedge>, OpError> {
        let stops = self.stops(edge)?;
        let (lo, hi) = (stops[0].0, stops[stops.len() - 1].0);
        let period = hi - lo;
        let count = stops.len() - 1;
        let same = Tolerances::same_parameter(period);
        let near = |x: f64, y: f64| (x - y).abs() <= same;
        let curve = self.operands[edge.0].edge_record(edge.1)?.curve_local();
        let merge = self.tolerances.merge();
        let points = &self.found.points;
        let snapped = |t: f64| {
            snapped_to_stop(
                t,
                &stops,
                |s| curve.point(Umm(s)),
                |id| merge + points.joined_tolerance(id),
            )
        };
        let (from, to) = (snapped(from), snapped(to));
        // The pieces between stops, in order along the part, by where each starts.
        let forward = to > from;
        let wrapped = |t: f64| match (t > hi && !near(t, hi), t < lo && !near(t, lo)) {
            (true, _) => t - period,
            (_, true) => t + period,
            _ => t,
        };
        let length = (to - from).abs();
        let mut ks = Vec::new();
        for step in 0..count * 2 {
            let k = match forward {
                true => step % count,
                false => count - 1 - step % count,
            };
            let (a, b) = match forward {
                true => (stops[k].0, stops[k + 1].0),
                false => (stops[k + 1].0, stops[k].0),
            };
            // Where along the part this piece starts and ends, carried round past the wrap.
            let lap = (step / count) as f64 * period;
            let along = |t: f64| match forward {
                true => t - lo + lap - (wrapped(from) - lo),
                false => hi - t + lap - (hi - wrapped(from)),
            };
            let (sa, sb) = (along(a), along(b));
            if sb <= same || sa >= length - same {
                continue;
            }
            ks.push(k);
            if sb >= length - same {
                break;
            }
        }
        let mut coedges = Vec::new();
        for k in ks {
            let (e, opposite) = self.piece(edge, k, &stops)?;
            // The piece's pcurve holds only for an edge on its edge's curve: an edge along another
            // curve, made first for another edge along this one, gets its pcurve fitted.
            let along = self.inputs[&e].curve.borrowed().same_curve(&curve)
                && pcurve_covers_edge(pcurve, curve, self.inputs[&e].range);
            coedges.push(
                Coedge::new(e, forward == opposite).with_pcurve(along.then(|| pcurve.clone())),
            );
        }
        Ok(coedges)
    }

    fn coedges(&mut self, piece: &Piece) -> Result<Vec<DraftCoedge>, OpError> {
        match piece.kind {
            PieceKind::Edge(e) => self.along_edge(e, piece.from, piece.to, &piece.pcurve),
            PieceKind::Section(index) => {
                let section = &self.found.sections[index];
                match &section.curve {
                    SectionCurve::Edge(e) => {
                        self.along_edge(*e, piece.from, piece.to, &piece.pcurve)
                    }
                    SectionCurve::New(curve) => {
                        let (edge, opposite) = match self.sections.get(&index) {
                            Some(&e) => e,
                            None => {
                                let half = Umm((section.range.0 + section.range.1) / 2.);
                                let at = (curve.point(half), curve.tangent(half));
                                let e = self.shared(section.ends, at, None, 0., |b| {
                                    let ends =
                                        [b.vertex(section.ends[0])?, b.vertex(section.ends[1])?];
                                    let made = b.edit.add_placed_edge(
                                        curve,
                                        (Umm(section.range.0), Umm(section.range.1)),
                                        ends,
                                        section.tolerance,
                                    )?;
                                    b.inputs.insert(
                                        made,
                                        EdgeInput {
                                            original: None,
                                            curve: curve.clone(),
                                            range: (Umm(section.range.0), Umm(section.range.1)),
                                            tolerance: section.tolerance,
                                        },
                                    );
                                    // Where the faces it cuts cross.
                                    b.section_edges.push(made);
                                    if let Some(&(face, mark)) = index
                                        .checked_sub(b.found.first_mark)
                                        .and_then(|i| b.found.mark_places.get(i))
                                    {
                                        b.mark_edges.push(made);
                                        for source in b.sources(face.0, Entity::Mark(mark))? {
                                            b.edit.add_source(BatchEntity::Edge(made), source)?;
                                        }
                                    }
                                    for &(face, ..) in &section.cuts {
                                        b.edge_origins.entry(made).or_default()[face.0] = true;
                                        for source in b.sources(face.0, Entity::Face(face.1))? {
                                            b.edit.add_source(BatchEntity::Edge(made), source)?;
                                        }
                                    }
                                    Ok(made)
                                })?;
                                self.sections.insert(index, e);
                                e
                            }
                        };
                        let along = self.inputs[&edge]
                            .curve
                            .borrowed()
                            .same_curve(&curve.borrowed())
                            && pcurve_covers_edge(
                                &piece.pcurve,
                                curve.borrowed(),
                                self.inputs[&edge].range,
                            );
                        Ok(vec![
                            Coedge::new(edge, (piece.from > piece.to) != opposite)
                                .with_pcurve(along.then(|| piece.pcurve.clone())),
                        ])
                    }
                }
            }
        }
    }
}

/// Parameter `t` of an edge found some other way, as the stop of `stops` nearest it whose point is
/// within `reach` of its own: the merging distance, and the distance points joined at the stop
/// were apart, as a point joined there may be that far from the stop's point. `t` where none is.
fn snapped_to_stop(
    t: f64,
    stops: &[(f64, usize)],
    point: impl Fn(f64) -> Point3,
    reach: impl Fn(usize) -> f64,
) -> f64 {
    let at = point(t);
    stops
        .iter()
        .filter(|&&(s, id)| (point(s) - at).length() <= reach(id))
        .map(|&(s, _)| s)
        .min_by(|x, y| (x - t).abs().total_cmp(&(y - t).abs()))
        .unwrap_or(t)
}

/// The allocations a curve is evaluated from: its free curve, or its pcurve with its
/// surface and its depth. Two live curves with equal sources share those allocations.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CurveSource {
    curve: usize,
    surface: Option<usize>,
    depth: u8,
}

impl From<golf_core::geometry::SpaceCurveRef<'_>> for CurveSource {
    fn from(curve: golf_core::geometry::SpaceCurveRef<'_>) -> Self {
        match curve {
            golf_core::geometry::SpaceCurveRef::Free(curve) => Self {
                curve: curve.geometry as *const _ as usize,
                surface: None,
                depth: 0,
            },
            golf_core::geometry::SpaceCurveRef::OnSurface {
                surface,
                pcurve,
                depth,
                ..
            } => Self {
                curve: pcurve as *const _ as usize,
                surface: Some(surface.geometry as *const _ as usize),
                depth,
            },
        }
    }
}

/// The placements each curve of an operand's faces has there. The operands must outlive it, as it
/// finds curves by the addresses of their allocations.
#[derive(Default)]
struct KnownCurves(HashMap<CurveSource, Vec<golf_spaces::Rigid<golf_core::geometry::Isometry<3>>>>);

impl<'a> FromIterator<golf_core::geometry::SpaceCurveRef<'a>> for KnownCurves {
    fn from_iter<T: IntoIterator<Item = golf_core::geometry::SpaceCurveRef<'a>>>(
        curves: T,
    ) -> Self {
        Self(curves.into_iter().fold(HashMap::new(), |mut known, curve| {
            let placements = known.entry(CurveSource::from(curve)).or_default();
            if !placements.contains(&curve.placement()) {
                placements.push(curve.placement());
            }
            known
        }))
    }
}

impl KnownCurves {
    fn contains(&self, curve: golf_core::geometry::SpaceCurveRef<'_>) -> bool {
        self.0
            .get(&CurveSource::from(curve))
            .is_some_and(|placements| placements.contains(&curve.placement()))
    }
}

fn follows(
    curve: golf_core::geometry::SpaceCurveRef<'_>,
    (from, to): (Umm, Umm),
    samples: [Point3; 2],
    budget: f64,
) -> bool {
    samples.into_iter().all(|p| {
        curve
            .project_for_or(&p, None, ProjectionRequest::Foot(budget))
            .is_ok_and(|u| {
                let t = super::sections::in_range(u.0, (from.0, to.0), curve.period());
                (curve.point(Umm(t)) - p).length() <= budget
            })
    })
}

// Projection onto a bounded surface can stall at its limit, then turn back
// before leaving the limit. Replace only the stalled end of a fitted spline.
fn unstalled(
    pc: &golf_core::geometry::Pcurve,
    surface: &golf_core::geometry::Placed<golf_core::geometry::Surface>,
    edge: &EdgeInput,
    base: f64,
) -> Option<(golf_core::geometry::Pcurve, f64)> {
    let (Umm(lo), Umm(hi)) = edge.range;
    let first = repair_end(pc, surface, edge, base, lo, hi);
    let (current, error) = first.as_ref().map_or((pc, 0.), |(p, e)| (p, *e));
    match repair_end(current, surface, edge, base, hi, lo) {
        Some((p, e)) => Some((p, error.max(e))),
        None => first,
    }
}

fn repair_end(
    pc: &golf_core::geometry::Pcurve,
    surface: &golf_core::geometry::Placed<golf_core::geometry::Surface>,
    edge: &EdgeInput,
    base: f64,
    start: f64,
    other: f64,
) -> Option<(golf_core::geometry::Pcurve, f64)> {
    use golf_core::geometry::Curve;
    use golf_core::geometry::NurbsCurve;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Surface;
    use golf_core::nurbs::KnotVector;
    use golf_core::nurbs::Spline;
    const END_SAMPLES: usize = 16;
    if !matches!(*surface.geometry, Surface::Nurbs(_)) {
        return None;
    }
    let Curve::Nurbs(curve) = pc.curve() else {
        return None;
    };
    let spline = curve.spline();
    if spline.is_rational() {
        return None;
    }
    let lift = |p: &Pcurve, t| surface.isometry * surface.geometry.point(p.point(Umm(t)));
    let (Umm(lo), Umm(hi)) = edge.range;
    let p = edge.curve.point(Umm(start));
    let foot = lift(pc, start);
    let gap = (p - foot).length();
    // A stationary first eighth is meaningful only if normal motion there
    // would be measurable. Do not straighten ordinary near-tolerance fits.
    const PROBE_DIVISOR: f64 = 8.;
    if gap <= PROBE_DIVISOR * base || !gap.is_finite() {
        return None;
    }
    // Bracket the end by chord length, independently of its parameter scale.
    // A chord of two to four gaps extends past the overhang while
    // keeping the replacement local. Its first eighth should still
    // project to the same point to operation precision.
    let mut distance = other - start;
    let mut span = false;
    const MAX_HALVINGS: usize = 40; // Resolve a local span down to about a trillionth of the range.
    for _ in 0..MAX_HALVINGS {
        let length = (edge.curve.point(Umm(start + distance)) - p).length();
        if length <= 4. * gap {
            span = length >= 2. * gap;
            break;
        }
        distance *= 0.5;
    }
    if !span || distance.abs() >= (hi - lo) * 0.5 {
        return None;
    }
    if (lift(pc, start + distance / PROBE_DIVISOR) - foot).length() > base
        || (lift(pc, start + distance) - foot).length() <= base
    {
        return None;
    }
    let join = start + distance;
    let (a, b) = if start == lo { (join, hi) } else { (lo, join) };
    let segment = spline.segment(a - pc.origin(), b - pc.origin()).ok()?;
    let degree = segment.degree();
    let mut knots = segment.knots().knots().to_vec();
    let mut points: Vec<_> = segment.control_points().collect();
    let x = curve.point(Umm(start - pc.origin()));
    let y = curve.point(Umm(join - pc.origin()));
    // A straight Bezier span of the same degree joins the clamped
    // segment at a knot of multiplicity degree. The edge keeps its u.
    let line = (0..degree).map(|i| x + (y - x) * (i as f64 / degree as f64));
    if start == lo {
        knots.splice(0..1, std::iter::repeat_n(lo - pc.origin(), degree + 1));
        points.splice(0..0, line);
    } else {
        knots.pop();
        knots.extend(std::iter::repeat_n(hi - pc.origin(), degree + 1));
        points.extend(line.rev());
    }
    let spline = Spline::new(KnotVector::new(knots, degree, false).ok()?, points, None).ok()?;
    let result = Pcurve::at_origin(
        Curve::Nurbs(NurbsCurve::new(spline).ok()?),
        pc.isometry(),
        lo,
    )
    .ok()?;
    let mut sampled = 0_f64;
    for i in 0..=END_SAMPLES {
        let t = start + distance * (i as f64 / END_SAMPLES as f64);
        let deviation = (edge.curve.point(Umm(t)) - lift(&result, t)).length();
        if !deviation.is_finite() || deviation > gap + base {
            return None;
        }
        sampled = sampled.max(deviation);
    }
    Some((result, sampled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_projection_advances_from_the_corner_without_moving_the_rest() {
        use golf_core::geometry::Curve;
        use golf_core::geometry::Line;
        use golf_core::geometry::NurbsCurve;
        use golf_core::geometry::NurbsSurface;
        use golf_core::geometry::Pcurve;
        use golf_core::geometry::Placed;
        use golf_core::geometry::SpaceCurve;
        use golf_core::geometry::Surface;
        use golf_core::nurbs::KnotVector;
        use golf_core::nurbs::Spline;
        use golf_core::nurbs::SplineSurface;
        use golf_spaces::Rigid;
        use golf_spaces::Vector2;
        let knots = || KnotVector::bezier(1).expect("linear");
        let gap = 1. / 1024.;
        let width = 0.25;
        let origin = 2.;
        let corners = [(gap, 0.), (gap, 1.), (gap + width, 0.), (gap + width, 1.)]
            .map(|(x, y)| Point3::new(origin + x, y, 0.))
            .to_vec();
        let patch = SplineSurface::new(knots(), knots(), corners, None).expect("rectangle");
        let surface = Placed::new(Surface::Nurbs(NurbsSurface::new(patch)), Rigid::IDENTITY);
        let edge = EdgeInput {
            original: None,
            curve: Arc::new(SpaceCurve::free(
                Curve::Line(Line::new(origin + width + 2. * gap).expect("line")),
                Rigid::IDENTITY,
            )),
            range: (Umm(origin), Umm(origin + width + 2. * gap)),
            tolerance: gap,
        };
        let flat = Spline::new(
            KnotVector::new(
                vec![0., 0., gap, width + gap, width + 2. * gap, width + 2. * gap],
                1,
                false,
            )
            .expect("linear pieces"),
            vec![Vector2::ZERO, Vector2::ZERO, Vector2::X, Vector2::X],
            None,
        )
        .expect("clamped end");
        let pc = Pcurve::at_origin(
            Curve::Nurbs(NurbsCurve::new(flat).expect("valid")),
            Rigid::IDENTITY,
            origin,
        )
        .expect("shifted");
        let base = golf_core::part::BASE_TOLERANCE;

        let (fit, sampled) =
            unstalled(&pc, &surface, &edge, base).expect("the projection leaves the limit");
        assert_eq!(sampled, gap);
        assert_eq!(fit.point(Umm(origin)), pc.point(Umm(origin)));
        assert!(fit.point(Umm(origin + gap / 2.)).0.x > 0.);
        assert!(fit.point(Umm(origin + width + 1.5 * gap)).0.x < 1.);
        for t in [width / 2., width * 0.75, width + 2. * gap] {
            let delta = fit.point(Umm(origin + t)).0 - pc.point(Umm(origin + t)).0;
            assert!(delta.length() <= golf_spaces::rounding::of(1.));
        }
        assert!(unstalled(&fit, &surface, &edge, base).is_none());
    }

    #[test]
    fn an_end_beside_a_stop_where_points_were_joined_is_that_stop() {
        // Stops at 0 and 1 along the x axis; at 1 points as far apart as `joined` were made one,
        // and the stop's point is the merging distance from where they were joined.
        let (merge, joined) = (1e-6, 4.75e-6);
        let stops = [(0., 1), (1., 2)];
        let point = |t: f64| Point3::new(t, 0., 0.);
        let reach = |id: usize| match id {
            2 => merge + joined,
            _ => merge,
        };
        let beside = 1. + joined + merge / 2.;
        assert_eq!(snapped_to_stop(beside, &stops, point, reach), 1.);
        assert_eq!(snapped_to_stop(1.1, &stops, point, reach), 1.1);
    }

    /// One edge, `7`, from point 1 to point 2 with its middle at the origin and `reach`.
    fn one_edge(reach: f64) -> HashMap<[usize; 2], Vec<(usize, Point3, f64)>> {
        HashMap::from([([1, 2], vec![(7, Point3::ZERO, reach)])])
    }

    #[test]
    fn an_edge_between_the_same_ends_is_matched_within_the_looser_reach_of_the_two() {
        let middle = Point3::new(0., 2e-6, 0.);
        let off = |_, _| Some(2e-6);
        let never = |_| false;
        // Further apart than the merging distance, but within the reach of either edge.
        for (theirs, ours) in [(1e-3, 0.), (0., 1e-3), (1e-3, 1e-3)] {
            assert_eq!(
                Builder::along_ends(&one_edge(theirs), [1, 2], middle, 1e-7, ours, off, never),
                Some((7, false))
            );
            assert_eq!(
                Builder::along_ends(&one_edge(theirs), [2, 1], middle, 1e-7, ours, off, never),
                Some((7, true))
            );
        }
        assert_eq!(
            Builder::along_ends(&one_edge(1e-6), [1, 2], middle, 1e-7, 0., off, never),
            None
        );
    }

    #[test]
    fn arcs_between_the_same_corners_must_agree_inside_the_tighter_reach() {
        use golf_core::geometry::Circle;
        use golf_core::geometry::Curve;
        use golf_core::geometry::SpaceCurve;
        let arc = |h| {
            let (circle, pose) =
                Circle::through(&-Point3::X, &(h * Point3::Y), &Point3::X).expect("arc");
            SpaceCurve::free(
                Curve::Circle(circle),
                golf_spaces::Rigid::new(pose).expect("placement"),
            )
        };
        let old = arc(1.);
        let range = (Umm(0.), Umm(core::f64::consts::PI));
        for (height, expected) in [(1.0005, false), (1.0000001, true)] {
            let candidate = arc(height);
            let samples = [0.25, 0.75].map(|f| candidate.point(Umm(f * range.1.0)));
            assert!(follows((&old).into(), range, samples, 0.01));
            assert_eq!(follows((&old).into(), range, samples, 2e-6), expected);
        }
    }

    #[test]
    fn a_common_midpoint_cannot_override_incompatible_interiors() {
        assert_eq!(
            Builder::along_ends(
                &one_edge(1e-6),
                [1, 2],
                Point3::ZERO,
                1e-7,
                0.,
                |_, _| None,
                |_| false
            ),
            None
        );
    }

    #[test]
    fn a_closed_edge_runs_back_where_its_direction_says_so() {
        let edges = HashMap::from([([3, 3], vec![(7, Point3::ZERO, 0.)])]);
        for back in [false, true] {
            assert_eq!(
                Builder::along_ends(
                    &edges,
                    [3, 3],
                    Point3::ZERO,
                    1e-7,
                    0.,
                    |_, _| Some(0.),
                    |_| back
                ),
                Some((7, back))
            );
        }
    }

    #[test]
    fn known_curve_sources_require_the_same_data_and_exact_placement() {
        let curves = [
            golf_core::geometry::SpaceCurve::free(
                golf_core::geometry::Curve::Line(
                    golf_core::geometry::Line::new(2.).expect("the span is positive"),
                ),
                golf_spaces::Rigid::IDENTITY,
            ),
            golf_core::geometry::SpaceCurve::on_surface(
                Arc::new(golf_core::geometry::Placed::new(
                    golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
                    golf_spaces::Rigid::IDENTITY,
                )),
                golf_core::geometry::Pcurve::new(
                    golf_core::geometry::Curve::Line(
                        golf_core::geometry::Line::new(2.).expect("the span is positive"),
                    ),
                    golf_spaces::Rigid::IDENTITY,
                ),
            )
            .expect("the supported curve is within the depth limit"),
        ];
        for curve in curves {
            let input = curve.borrowed();
            let moved = input
                .moved(
                    golf_spaces::Rigid::new(golf_spaces::Isometry3::from_translation(Point3::X))
                        .expect("finite translation"),
                )
                .expect("finite move");
            let known = [input].into_iter().collect::<KnownCurves>();
            assert!(known.contains(input));
            assert!(!known.contains(moved));
            let both = [input, moved, moved].into_iter().collect::<KnownCurves>();
            assert!(both.contains(input));
            assert!(both.contains(moved));
            let independent = golf_core::geometry::SpaceCurve::free(
                golf_core::geometry::Curve::Line(
                    golf_core::geometry::Line::new(2.).expect("the span is positive"),
                ),
                golf_spaces::Rigid::IDENTITY,
            );
            assert!(!both.contains(independent.borrowed()));
        }
    }
}
