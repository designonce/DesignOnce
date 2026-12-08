/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Faces no wider than the file's tolerance, found before a part is built: a strip of one loop
//! whose long sides are within the tolerance of each other all along, and whose ends are shorter
//! than it or meet at a point. A strip is collapsed to one of its sides where its sides join the
//! faces beside the other within the tolerance; otherwise it is kept, read at a tighter tolerance.
//! A face that collapsing strips leaves with two edges between the same two vertices, within the
//! tolerance of each other, is collapsed with them, or else they are kept.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::geometry::Curve;
use golf_core::geometry::Isometry;
use golf_core::geometry::ProjectError;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::PlacedCurve;
use golf_core::geometry::meet::farthest_from;
use golf_core::geometry::meet::placed;
use golf_core::part::ShellKind;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_step::Id;
use golf_step::StepData;

use crate::geometry::Geometry;
use crate::geometry::trimmed;
use crate::shape::EdgeUse;
use crate::shape::face_bounds;
use crate::shape::shell;

/// Points sampled along each side of a strip to measure how far it is from the faces it would
/// join.
const SIDE_SAMPLES: usize = 16;
/// How closely, as a share of the tolerance, a side's nearest points on a face it would join are
/// found.
const PROJECTION_SHARE: f64 = 0.1;

/// The strips of one part: those collapsed, what replaces what, and those kept.
#[derive(Debug, Default)]
pub(crate) struct Slivers {
    /// Each face collapsed, with the furthest its two sides were found apart.
    pub faces: Vec<(Id, f64)>,
    /// Each strip kept, with the furthest its sides were found apart and its face, edges and
    /// vertices.
    pub kept: Vec<(Id, f64, Vec<Id>)>,
    /// The `EDGE_CURVE`s across the ends of the collapsed faces, which are left out.
    pub ends: HashSet<Id>,
    /// Each `VERTEX_POINT` merged into another, towards the one kept.
    vertices: HashMap<Id, Id>,
    /// Each `EDGE_CURVE` merged into another, towards the one kept.
    edges: HashMap<Id, Id>,
    /// The tolerance each kept `VERTEX_POINT` and `EDGE_CURVE` needs to cover what was merged into
    /// it.
    widened: HashMap<Id, f64>,
}

impl Slivers {
    /// The `VERTEX_POINT` kept for `id`.
    pub fn vertex(&self, id: Id) -> Id {
        root(&self.vertices, id)
    }

    /// The `EDGE_CURVE` kept for `id`.
    pub fn edge(&self, id: Id) -> Id {
        root(&self.edges, id)
    }

    /// The tolerance kept instance `id` needs, where merging gave it one.
    pub fn widened(&self, id: Id) -> f64 {
        self.widened.get(&id).copied().unwrap_or(0.)
    }
}

/// The instance `id` was merged into, through every merge.
fn root(merged: &HashMap<Id, Id>, mut id: Id) -> Id {
    while let Some(&next) = merged.get(&id) {
        id = next;
    }
    id
}

/// Merges `a` and `b`, keeping the lower id, so the result does not depend on which face was
/// collapsed first.
fn union(merged: &mut HashMap<Id, Id>, a: Id, b: Id) {
    let (a, b) = (root(merged, a), root(merged, b));
    if a != b {
        merged.insert(a.max(b), a.min(b));
    }
}

/// The strips of `shells`, whose edges are `uses`, no wider than `tolerance`: which are collapsed,
/// and the vertices and edges that collapsing them merges, and which are kept. Fails where a search
/// for a nearest point needs more than the reader's search limit.
pub(crate) fn find(
    geometry: &Geometry,
    shells: &[(Id, ShellKind)],
    uses: &HashMap<Id, EdgeUse>,
    tolerance: f64,
) -> Result<Slivers, ProjectError> {
    let data = geometry.data;
    let mut faces = shells
        .iter()
        .filter_map(|&(s, _)| shell(data, s).ok())
        .flat_map(|(faces, _)| faces)
        .collect::<Vec<_>>();
    faces.sort();
    faces.dedup();
    let strips = faces
        .into_iter()
        .filter_map(|face| {
            let strip = strip(data, uses, face, tolerance)?;
            let width = side_width(geometry, strip.sides, tolerance)?;
            (width <= tolerance).then_some((face, strip, width))
        })
        .collect::<Vec<_>>();
    // The strips that join their neighbours, given which others collapse, with the faces their
    // ends leave with no width: each strip refused is kept, and a neighbour that would have joined
    // across it, or a face beside its ends, is checked again.
    let mut collapsing = strips
        .iter()
        .map(|(face, ..)| *face)
        .collect::<HashSet<_>>();
    let narrow = loop {
        let left = left_beside_ends(geometry, uses, &strips, &collapsing, tolerance);
        let all = collapsing
            .iter()
            .copied()
            .chain(left.narrow.iter().map(|n| n.face))
            .collect::<HashSet<_>>();
        let joins = |strip: &Strip| -> Result<bool, ProjectError> {
            Ok(strip.manifold
                && join_gap(geometry, strip, &all)?.is_some_and(|gap| gap <= tolerance))
        };
        let mut refused = HashSet::new();
        for (face, strip, _) in strips.iter().filter(|(face, ..)| collapsing.contains(face)) {
            if !joins(strip)? {
                refused.insert(*face);
            }
        }
        for narrow in &left.narrow {
            if !joins(&narrow.strip)? {
                refused.extend(narrow.lost_to.iter().copied());
            }
        }
        for lost_to in &left.broken {
            refused.extend(lost_to.iter().copied());
        }
        refused.extend(too_wide(
            geometry,
            &strips,
            &collapsing,
            &left.narrow,
            tolerance,
        ));
        if refused.is_empty() {
            break left.narrow;
        }
        collapsing.retain(|face| !refused.contains(face));
    };
    let mut slivers = Slivers::default();
    for (face, strip, width) in strips {
        if !collapsing.contains(&face) {
            let records = [face]
                .into_iter()
                .chain(strip.sides)
                .chain(strip.ends.iter().copied())
                .chain(strip.vertices())
                .collect();
            slivers.kept.push((face, width, records));
            continue;
        }
        slivers.faces.push((face, width));
        slivers.ends.extend(strip.ends.iter().copied());
        for &(a, b) in &strip.pairs {
            union(&mut slivers.vertices, a, b);
        }
        union(&mut slivers.edges, strip.sides[0], strip.sides[1]);
    }
    for narrow in narrow {
        slivers.faces.push((narrow.face, narrow.width));
        union(
            &mut slivers.edges,
            narrow.strip.sides[0],
            narrow.strip.sides[1],
        );
    }
    slivers.faces.sort_by_key(|&(face, _)| face);
    // Measured from the side kept, so that a side merged through a chain of strips is covered.
    let merged = slivers.edges.keys().copied().collect::<Vec<_>>();
    for e in merged {
        let kept = slivers.edge(e);
        if let Some(width) = side_width(geometry, [kept, e], tolerance) {
            let widened = slivers.widened.entry(kept).or_insert(0.);
            *widened = widened.max(width);
        }
    }
    let merged = slivers.vertices.keys().copied().collect::<Vec<_>>();
    for v in merged {
        let kept = slivers.vertex(v);
        if let (Ok(p), Ok(q)) = (geometry.vertex_point(v), geometry.vertex_point(kept)) {
            let widened = slivers.widened.entry(kept).or_insert(0.);
            *widened = widened.max((p - q).length());
        }
    }
    Ok(slivers)
}

/// The strips in `collapsing`, and those whose ends a face in `narrow` lost, whose sides merge with
/// others' into one side further than `tolerance` from one of the sides merged into it.
fn too_wide(
    geometry: &Geometry,
    strips: &[(Id, Strip, f64)],
    collapsing: &HashSet<Id>,
    narrow: &[Narrow],
    tolerance: f64,
) -> Vec<Id> {
    let merging = strips
        .iter()
        .filter(|(face, ..)| collapsing.contains(face))
        .map(|(face, strip, _)| (vec![*face], strip.sides))
        .chain(narrow.iter().map(|n| (n.lost_to.clone(), n.strip.sides)))
        .collect::<Vec<_>>();
    let merged = merging
        .iter()
        .fold(HashMap::new(), |mut merged, &(_, [a, b])| {
            union(&mut merged, a, b);
            merged
        });
    let sides = merging
        .iter()
        .flat_map(|(_, sides)| *sides)
        .collect::<HashSet<_>>();
    let members = sides.iter().fold(HashMap::<Id, usize>::new(), |mut n, &e| {
        *n.entry(root(&merged, e)).or_default() += 1;
        n
    });
    // A strip on its own is no wider than the tolerance: only chains of them are measured.
    let wide = sides
        .iter()
        .filter(|&&e| {
            let kept = root(&merged, e);
            members[&kept] > 2
                && e != kept
                && side_width(geometry, [kept, e], tolerance).is_none_or(|width| width > tolerance)
        })
        .map(|&e| root(&merged, e))
        .collect::<HashSet<_>>();
    merging
        .into_iter()
        .filter(|(_, [a, _])| wide.contains(&root(&merged, *a)))
        .flat_map(|(faces, _)| faces)
        .collect()
}

/// A face of one loop: two long sides, and between them at each end an edge whose vertices are
/// no further apart than the tolerance, or a vertex the sides share.
struct Strip {
    /// The two `EDGE_CURVE`s merged: long, except in a [`Narrow`] face.
    sides: [Id; 2],
    /// The `VERTEX_POINT`s that meet across each short edge.
    pairs: Vec<(Id, Id)>,
    /// The short `EDGE_CURVE`s.
    ends: Vec<Id>,
    /// The faces beside each side, other than the strip.
    beside: [Vec<Id>; 2],
    /// Whether merging the sides leaves an edge with no more than two faces.
    manifold: bool,
    /// The vertices of each side, from where the loop meets it.
    side_vertices: [[Id; 2]; 2],
}

impl Strip {
    fn vertices(&self) -> Vec<Id> {
        let mut all = self.side_vertices.concat();
        all.sort();
        all.dedup();
        all
    }
}

/// `face` as a strip of four edges, two long sides and two short ends, or three, two long sides
/// that meet at a point and one short end. `None` for any other face.
fn strip(data: &StepData, uses: &HashMap<Id, EdgeUse>, face: Id, tolerance: f64) -> Option<Strip> {
    let bounds = face_bounds(data, face, false).ok()?;
    let [edges] = bounds.uses.as_slice() else {
        return None;
    };
    let n = edges.len();
    if !(3..=4).contains(&n) || edges.iter().map(|&(e, _)| e).collect::<HashSet<_>>().len() != n {
        return None;
    }
    let used = |e: Id| uses.get(&e);
    let short =
        |e: Id| used(e).is_some_and(|u| u.vertices[0] != u.vertices[1] && u.chord <= tolerance);
    let long =
        |e: Id| used(e).is_some_and(|u| u.vertices[0] != u.vertices[1] && u.chord > tolerance);
    let at = |i: usize| edges[i % n].0;
    // Where the loop is long, short, long, then short again or back to the start.
    let turn = (0..n).find(|&r| {
        long(at(r)) && short(at(r + 1)) && long(at(r + 2)) && (n == 3 || short(at(r + 3)))
    })?;
    let [a, b] = [edges[turn], edges[(turn + 2) % n]];
    let ends = match n {
        3 => vec![at(turn + 1)],
        _ => vec![at(turn + 1), at(turn + 3)],
    };
    // Each side as the loop runs along it: from its first vertex to its second.
    let along = |(e, forward): (Id, bool)| {
        let [p, q] = used(e)?.vertices;
        Some(match forward {
            true => [p, q],
            false => [q, p],
        })
    };
    let ([a0, a1], [b0, b1]) = (along(a)?, along(b)?);
    // The loop runs a0 to a1, across an end to b0, along to b1 and back to a0, across the other
    // end or at it.
    let pairs = match n {
        3 if b1 == a0 => vec![(a1, b0)],
        3 => return None,
        _ => vec![(a1, b0), (a0, b1)],
    };
    let beside = [a.0, b.0].map(|side| beside(uses, face, side));
    Some(Strip {
        sides: [a.0, b.0],
        pairs,
        ends,
        manifold: manifold(&beside),
        beside,
        side_vertices: [[a0, a1], [b0, b1]],
    })
}

/// The faces that use `side`, other than `face`.
fn beside(uses: &HashMap<Id, EdgeUse>, face: Id, side: Id) -> Vec<Id> {
    uses.get(&side)
        .map(|u| u.faces.iter().copied().filter(|&f| f != face).collect())
        .unwrap_or_default()
}

/// Whether merging two sides, with these faces beside each, leaves an edge with no more than two
/// faces.
fn manifold(beside: &[Vec<Id>; 2]) -> bool {
    beside[0].len() + beside[1].len() <= 2 && !beside[0].iter().any(|f| beside[1].contains(f))
}

/// A face that collapsing strips leaves with one loop of two edges between the same two vertices,
/// no further apart than the tolerance: a strip of those two sides, with no ends of its own.
struct Narrow {
    face: Id,
    strip: Strip,
    /// The furthest its two sides were found apart.
    width: f64,
    /// The strips whose ends it lost.
    lost_to: Vec<Id>,
}

/// What collapsing strips leaves of the faces beside their ends, where it leaves them no width.
#[derive(Default)]
struct Left {
    /// The faces to collapse with the strips.
    narrow: Vec<Narrow>,
    /// For each face left with a loop that bounds nothing and that can't be collapsed, the strips
    /// whose ends it lost: a loop of fewer than two edges, or of two no wider than the tolerance
    /// in a face of more than one loop.
    broken: Vec<Vec<Id>>,
}

/// The faces, other than strips in `collapsing`, that lose an end of a strip in `collapsing`, as
/// their loops are left once those ends are left out and the vertices across them merged.
fn left_beside_ends(
    geometry: &Geometry,
    uses: &HashMap<Id, EdgeUse>,
    strips: &[(Id, Strip, f64)],
    collapsing: &HashSet<Id>,
    tolerance: f64,
) -> Left {
    let mut ends = HashSet::new();
    let mut vertices = HashMap::new();
    let mut lost = BTreeMap::<Id, Vec<Id>>::new();
    for (face, strip, _) in strips.iter().filter(|(f, ..)| collapsing.contains(f)) {
        ends.extend(strip.ends.iter().copied());
        for &(a, b) in &strip.pairs {
            union(&mut vertices, a, b);
        }
        for end in &strip.ends {
            for other in beside(uses, *face, *end) {
                if !collapsing.contains(&other) {
                    lost.entry(other).or_default().push(*face);
                }
            }
        }
    }
    // An edge's vertices once merged, in order, to compare the two edges of a loop.
    let merged = |e: Id| {
        let mut ends = uses.get(&e)?.vertices.map(|v| root(&vertices, v));
        ends.sort();
        Some(ends)
    };
    let mut left = Left::default();
    for (face, lost_to) in lost {
        let Ok(bounds) = face_bounds(geometry.data, face, false) else {
            continue;
        };
        let loops = bounds.uses.len();
        for edges in &bounds.uses {
            let kept = edges
                .iter()
                .map(|&(e, _)| e)
                .filter(|e| !ends.contains(e))
                .collect::<Vec<_>>();
            if kept.len() == edges.len() {
                continue;
            }
            let [a, b] = kept[..] else {
                if kept.len() < 2 {
                    left.broken.push(lost_to.clone());
                }
                continue;
            };
            let Some([p, q]) = merged(a) else {
                continue;
            };
            if a == b || p == q || merged(b) != Some([p, q]) {
                continue;
            }
            let Some(width) = side_width(geometry, [a, b], tolerance).filter(|&w| w <= tolerance)
            else {
                continue;
            };
            if loops > 1 {
                left.broken.push(lost_to.clone());
                continue;
            }
            let beside = [a, b].map(|side| beside(uses, face, side));
            let side_vertices = [a, b].map(|e| uses.get(&e).map_or([p, q], |u| u.vertices));
            left.narrow.push(Narrow {
                face,
                strip: Strip {
                    sides: [a, b],
                    pairs: Vec::new(),
                    ends: Vec::new(),
                    manifold: manifold(&beside),
                    beside,
                    side_vertices,
                },
                width,
                lost_to: lost_to.clone(),
            });
        }
    }
    left
}

/// The furthest either side of `strip` is from a face beside the other side, which it joins once
/// the two are merged, at samples along it; faces in `collapsing` are passed over, as they are
/// collapsed too. `None` where a side, a face or a nearest point can't be read; an error where a
/// search for a nearest point needs more than the reader's search limit.
fn join_gap(
    geometry: &Geometry,
    strip: &Strip,
    collapsing: &HashSet<Id>,
) -> Result<Option<f64>, ProjectError> {
    let precision = PROJECTION_SHARE * geometry.tolerance;
    let limit = geometry.search_limit;
    let mut furthest = 0f64;
    for (side, faces) in [
        (strip.sides[0], &strip.beside[1]),
        (strip.sides[1], &strip.beside[0]),
    ] {
        let Some((curve, at)) = side_curve(geometry, side) else {
            return Ok(None);
        };
        for &face in faces.iter().filter(|f| !collapsing.contains(f)) {
            let Some((surface, placed)) = face_surface(geometry, face) else {
                return Ok(None);
            };
            if matches!(surface, Surface::Mesh(_)) {
                continue;
            }
            let mut hint = None;
            for k in 0..=SIDE_SAMPLES {
                let t = curve.span() * k as f64 / SIDE_SAMPLES as f64;
                let local = placed.inverse_transform_point(at * curve.point(Umm(t)));
                let request = ProjectionRequest::Distance(precision);
                let uv = match surface.project_for_limited(&local, hint, request, limit) {
                    Err(e) if !matches!(e, ProjectError::SearchLimit(_)) => {
                        surface.project_within_limited(&local, None, precision, limit)
                    }
                    result => result,
                };
                let uv = match uv {
                    Ok(uv) => uv,
                    Err(e @ ProjectError::SearchLimit(_)) => return Err(e),
                    Err(_) => return Ok(None),
                };
                hint = Some(uv);
                furthest = furthest.max((surface.point(uv) - local).length());
            }
        }
    }
    Ok(Some(furthest))
}

/// A face's surface as the file gives it, and where it is placed.
fn face_surface(
    geometry: &Geometry,
    face: Id,
) -> Option<(Surface, golf_spaces::Rigid<Isometry<3>>)> {
    let bounds = face_bounds(geometry.data, face, false).ok()?;
    let points = bounds
        .uses
        .iter()
        .flatten()
        .filter_map(|&(e, _)| geometry.edge_vertices(e).ok())
        .flatten()
        .filter_map(|v| geometry.vertex_point(v).ok())
        .collect::<Vec<_>>();
    let read = geometry.surface(bounds.surface, &points).ok()?;
    Some((read.surface, read.isometry))
}

/// The furthest either of two edges is from the other, found to the solver stop for a reader
/// who needs it within `tolerance`, below it; `None` where either can't be read.
fn side_width(geometry: &Geometry, sides: [Id; 2], tolerance: f64) -> Option<f64> {
    let [a, b] = sides.map(|e| side_curve(geometry, e));
    let (a, b) = (a?, b?);
    let ends = [&a, &b]
        .into_iter()
        .flat_map(|(curve, at)| [0., curve.span()].map(|u| *at * curve.point(Umm(u))));
    width(&a, &b, rounding::stop(tolerance, rounding::size_of(ends)))
}

/// The furthest either of two placed curves is from the other, within `tolerance` below it;
/// `None` where either placement is not rigid.
fn width(a: &(Curve, Isometry<3>), b: &(Curve, Isometry<3>), tolerance: f64) -> Option<f64> {
    let (a, b) = (
        (placed(&a.0, Rigid::new(a.1).ok()?), (0., a.0.span())),
        (placed(&b.0, Rigid::new(b.1).ok()?), (0., b.0.span())),
    );
    let from = |(p, rp): &(PlacedCurve<Vector3>, _), (q, rq): &(PlacedCurve<Vector3>, _)| {
        farthest_from(p, *rp, q, *rq, tolerance).distance
    };
    Some(from(&a, &b).max(from(&b, &a)))
}

/// An edge's curve cut to its vertices, and where it is placed.
fn side_curve(geometry: &Geometry, edge: Id) -> Option<(Curve, Isometry<3>)> {
    let [p, q] = geometry.edge_vertices(edge).ok()?;
    let (p, q) = (
        geometry.vertex_point(p).ok()?,
        geometry.vertex_point(q).ok()?,
    );
    let r = geometry.data.record(edge, "EDGE_CURVE").ok()?;
    let curve = geometry.curve(r.reference(3).ok()?).ok()?;
    let same_sense = r.boolean(4).ok()?;
    let (curve, isometry, _) =
        trimmed(&curve, &p, &q, false, same_sense, geometry.tolerance).ok()??;
    Some((curve, isometry))
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Line;
    use golf_core::geometry::NurbsCurve;
    use golf_spaces::Isometry3;

    use super::*;

    /// The tolerance the widths are found to.
    const TOLERANCE: f64 = 1e-7;

    #[test]
    fn two_arcs_about_one_centre_are_their_radii_apart() {
        let arc = |radius: f64| {
            let circle = Circle::new(radius, radius).expect("a positive radius");
            (Curve::Circle(circle), Isometry3::IDENTITY)
        };
        let found = width(&arc(2.), &arc(2.5), TOLERANCE).expect("rigid placements");
        assert!((found - 0.5).abs() <= TOLERANCE, "{found}");
    }

    #[test]
    fn a_parabola_is_its_vertexs_distance_from_a_line_level_with_its_first_end() {
        // y = x² for x from -1 to 1.2, and the line y = 1 over the same x: the parabola is 1 from
        // the line at its vertex, and the line no further than that from the parabola.
        let bezier = golf_core::nurbs::NurbsCurve::new(
            golf_core::nurbs::KnotVector::bezier(2).expect("degree 2"),
            vec![
                Vector3::new(-1., 1., 0.),
                Vector3::new(0.1, -1.2, 0.),
                Vector3::new(1.2, 1.44, 0.),
            ],
            None,
        )
        .expect("a quadratic");
        let parabola = (
            Curve::Nurbs(NurbsCurve::new(bezier).expect("a valid curve")),
            Isometry3::IDENTITY,
        );
        let line = (
            Curve::Line(Line::new(2.2).expect("a positive length")),
            Isometry3::from_translation(Vector3::new(-1., 1., 0.)),
        );
        let found = width(&parabola, &line, TOLERANCE).expect("rigid placements");
        assert!((found - 1.).abs() <= TOLERANCE, "{found}");
    }
}
