/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Evidence for a rigid pose, without curve intersections or point projections.
//! The mapping is private to the fit. It contains vertex pairs and whole analytic
//! edges for refinement and residuals, never a claim about trimmed face overlap.

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_core::geometry::Surface;
use golf_core::part::Face;
use golf_core::part::PartView;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;

use super::Alignment;
use super::Coverage;
use super::MatchCount;
use super::MatchIssue;
use super::MatchIssueKind;
use super::MatchOptions;
use super::prepare::Prepared;
use super::prepare::PreparedEdge;
use crate::EdgeAlong;
use crate::EdgeMatch;
use crate::Mapping;
use crate::OpError;
use crate::VertexMatch;
use crate::boolean::Own;
use crate::boolean::Tolerances;

fn around(p: Point3, reach: f64) -> Aabb<Vector3> {
    Aabb { min: p, max: p }.grown(reach)
}

fn vertices(
    parts: [PartView<'_>; 2],
    distances: &Tolerances,
    mapping: &mut Mapping,
    counts: &mut [Coverage; 2],
) {
    for side in [0, 1] {
        let targets = parts[1 - side]
            .vertices()
            .map(|(key, v)| (key, v.point_local(), distances.reach(Own::vertex(v))))
            .collect::<Vec<_>>();
        let tree = Bvh::new(
            &targets
                .iter()
                .map(|&(_, p, r)| around(p, r))
                .collect::<Vec<_>>(),
        );
        for (key, v) in parts[side].vertices() {
            counts[side].vertices.total += 1;
            let p = v.point_local();
            let reach = distances.reach(Own::vertex(v));
            let mut closest = None;
            tree.overlapping(&around(p, reach), |i| {
                let (other, q, r) = targets[i];
                let d = p.distance(q);
                if d <= reach.max(r) && closest.is_none_or(|old| (d, other) < old) {
                    closest = Some((d, other));
                }
            });
            if let Some((_, other)) = closest {
                counts[side].vertices.matched += 1;
                mapping.set_vertex(side, key, VertexMatch::Vertex(other));
            }
        }
    }
}

fn anchor(edge: &PreparedEdge) -> Point3 {
    edge.conic
        .as_ref()
        .map_or_else(|| (edge.points[0] + edge.points[2]) * 0.5, |c| c.centre)
}

/// The endpoints fix a segment. For a conic also check the frame and radii.
/// The signed sweep determines travel about the frame normal. This distinguishes
/// complementary arcs that share both endpoints, including semicircles.
fn whole(
    a: &PreparedEdge,
    b: &PreparedEdge,
    by: Rigid<Isometry3>,
    reach: f64,
    options: MatchOptions,
) -> Option<bool> {
    if a.family != b.family {
        return None;
    }
    if let (Some(x), Some(y)) = (&a.conic, &b.conic) {
        let rotation = by.rotation();
        let normal = rotation * x.normal;
        if (by * x.centre).distance(y.centre) > reach
            || x.radii
                .into_iter()
                .zip(y.radii)
                .any(|(u, v)| (u - v).abs() > reach)
            || normal.cross(y.normal).length() * x.radii[0] > reach
            || (rotation * x.x).cross(y.x).length() * (x.radii[0] - x.radii[1]) > reach
        {
            return None;
        }
        let same = (normal.dot(y.normal) >= 0.) == (x.positive == y.positive);
        if a.full(options) || b.full(options) {
            return (a.full(options) && b.full(options)).then_some(same);
        }
        let [start, _, end] = b.points;
        let (first, last) = if same { (start, end) } else { (end, start) };
        return ((by * a.points[0]).distance(first) <= reach
            && (by * a.points[2]).distance(last) <= reach)
            .then_some(same);
    }
    let [p, _, q] = a.points.map(|p| by * p);
    let [r, _, s] = b.points;
    let same = p.distance(r).max(q.distance(s));
    let reverse = p.distance(s).max(q.distance(r));
    (same.min(reverse) <= reach).then_some(same <= reverse)
}

fn edges(
    prepared: [&Prepared<'_>; 2],
    by: Rigid<Isometry3>,
    options: MatchOptions,
    mapping: &mut Mapping,
    counts: &mut [Coverage; 2],
) {
    let [a, b] = prepared.map(|p| &p.edges);
    let distances = Tolerances::new(options.position_slack);
    let reach = |e: &PreparedEdge| distances.reach(Own::of(e.uncertainty));
    let tree = Bvh::new(
        &b.iter()
            .map(|e| around(anchor(e), reach(e)))
            .collect::<Vec<_>>(),
    );
    let mut hits = [
        vec![EdgeMatch::default(); a.len()],
        vec![EdgeMatch::default(); b.len()],
    ];
    for (i, x) in a.iter().enumerate() {
        tree.overlapping(&around(by * anchor(x), reach(x)), |j| {
            let y = &b[j];
            if let Some(same_direction) = whole(x, y, by, reach(x).max(reach(y)), options) {
                hits[0][i].along.push(EdgeAlong::Whole {
                    edge: y.key,
                    same_direction,
                });
                hits[1][j].along.push(EdgeAlong::Whole {
                    edge: x.key,
                    same_direction,
                });
            }
        });
    }
    for (side, found) in hits.into_iter().enumerate() {
        counts[side].edges.total = found.len();
        for (edge, m) in prepared[side].edges.iter().zip(found) {
            if !m.along.is_empty() {
                mapping.set_edge(side, edge.key, m);
                counts[side].edges.matched += 1;
            }
        }
    }
}

/// Rank approximate poses near the trims. The final comparison requires a
/// bound on the whole support or a geometric check, not this local estimate.
fn same_support(a: &Face, b: &Face, at: Point3, reach: f64, angle: f64) -> bool {
    let x = a.surface_local();
    let y = b.surface_local();
    let p = x.isometry.translation();
    let q = y.isometry.translation();
    let u = x.isometry.rotation() * Vector3::Z;
    let v = y.isometry.rotation() * Vector3::Z;
    let parallel = u.cross(v).length() <= angle;
    // Surface origins need not be anywhere near the faces. Resolve the
    // distance from the overlap centre to each plane or axis in its frame.
    let normal = |origin: Point3, axis: Vector3| axis * (at - origin).dot(axis);
    let radial = |origin: Point3, axis: Vector3| (at - origin) - normal(origin, axis);
    match (x.as_geometry(), y.as_geometry()) {
        (Surface::Plane(_), Surface::Plane(_)) => {
            parallel && normal(p, u).distance(normal(q, v)) <= reach
        }
        (Surface::Cylinder(a), Surface::Cylinder(b)) => {
            parallel
                && (a.radius() - b.radius()).abs() <= reach
                && radial(p, u).distance(radial(q, v)) <= reach
        }
        (Surface::Sphere(a), Surface::Sphere(b)) => {
            p.distance(q) <= reach && (a.radius() - b.radius()).abs() <= reach
        }
        (Surface::Torus(a), Surface::Torus(b)) => {
            parallel
                && p.distance(q) <= reach
                && (a.major_radius() - b.major_radius()).abs() <= reach
                && (a.minor_radius() - b.minor_radius()).abs() <= reach
        }
        (Surface::Cone(a), Surface::Cone(b)) => {
            parallel
                && (a.half_angle() - b.half_angle() * u.dot(v).signum()).abs() <= angle
                && a.apex()
                    .zip(b.apex())
                    .is_some_and(|(h, k)| (p + u * h).distance(q + v * k) <= reach)
        }
        _ => false,
    }
}

struct BoundedFace<'a> {
    face: &'a Face,
    bounds: Aabb<Vector3>,
    reach: f64,
}

fn face_records<'a>(
    part: PartView<'a>,
    distances: &Tolerances,
    issues: &mut Vec<MatchIssue>,
) -> Result<Vec<BoundedFace<'a>>, OpError> {
    let mut records = Vec::new();
    for (key, f) in part.faces() {
        if !matches!(
            f.surface_local().as_geometry(),
            Surface::Plane(_)
                | Surface::Cylinder(_)
                | Surface::Sphere(_)
                | Surface::Cone(_)
                | Surface::Torus(_)
        ) {
            continue;
        }
        let face = part.face(key)?;
        let bounds = match face.bounds_local() {
            Ok(bounds) => bounds,
            Err(error) => {
                issues.push(MatchIssue {
                    kind: MatchIssueKind::FaceDomain,
                    face: Some(key),
                    edge: None,
                    detail: Some(error.to_string()),
                });
                continue;
            }
        };
        let reach = distances.reach(Own::face(f));
        records.push(BoundedFace {
            face: f,
            bounds: bounds.grown(reach),
            reach,
        });
    }
    Ok(records)
}

fn faces(
    parts: [PartView<'_>; 2],
    distances: &Tolerances,
    options: MatchOptions,
    counts: &mut [Coverage; 2],
    issues: &mut [Vec<MatchIssue>; 2],
) -> Result<(), OpError> {
    let records = [
        face_records(parts[0], distances, &mut issues[0])?,
        face_records(parts[1], distances, &mut issues[1])?,
    ];
    let [a, b] = &records;
    let tree = Bvh::new(&b.iter().map(|r| r.bounds).collect::<Vec<_>>());
    let mut found = [vec![false; a.len()], vec![false; b.len()]];
    for (i, x) in a.iter().enumerate() {
        tree.overlapping(&x.bounds, |j| {
            let y = &b[j];
            let at = x.bounds.min.max(y.bounds.min) * 0.5 + x.bounds.max.min(y.bounds.max) * 0.5;
            if same_support(
                x.face,
                y.face,
                at,
                x.reach.max(y.reach),
                options.angle_slack,
            ) {
                found[0][i] = true;
                found[1][j] = true;
            }
        });
    }
    for (side, hits) in found.iter().enumerate() {
        counts[side].faces = MatchCount {
            total: hits.len(),
            matched: hits.iter().filter(|&&x| x).count(),
        };
    }
    Ok(())
}

pub(super) fn classify(
    prepared: [&Prepared<'_>; 2],
    parts: [PartView<'_>; 2],
    by: Rigid<Isometry3>,
    options: MatchOptions,
    complete: bool,
) -> Result<Alignment, OpError> {
    let distances = Tolerances::new(options.position_slack);
    let mut mapping = Mapping::new();
    let mut coverage = [Coverage::default(); 2];
    vertices(parts, &distances, &mut mapping, &mut coverage);
    edges(prepared, by, options, &mut mapping, &mut coverage);
    let mut issues = Default::default();
    faces(parts, &distances, options, &mut coverage, &mut issues)?;
    Ok(Alignment {
        source_to_target: by,
        refined: None,
        coverage,
        mapping,
        same_bodies: None,
        faces: Vec::new(),
        support: Vec::new(),
        residual: None,
        underconstrained: true,
        complete: complete && issues.iter().all(Vec::is_empty),
        issues,
    })
}

#[test]
fn a_small_tilt_is_measured_where_the_planes_are_compared() {
    use golf_core::part::PlacedPart;
    use golf_spaces::Rotation3;

    let part = crate::cuboid(10., 10., 10.).expect("box").0;
    let (key, face) = part.faces().next().expect("a plane");
    let frame = face.surface_local().isometry;
    let origin = frame.translation();
    let far = origin + frame.rotation() * Vector3::X * 1000.;
    let tilt = Rotation3::from_axis_angle(frame.rotation() * Vector3::Y, 1e-7);
    // Put a distant parameter origin on a plane through the first origin.
    let by = Isometry3::from_parts(origin + tilt * (far - origin) - tilt * origin, tilt);
    let moved = PlacedPart::in_frame(&part, Rigid::new(by).expect("pose")).expect("moved");
    let other = moved.view().face_record(key).expect("the same plane");
    assert!(same_support(face, other, origin, 1e-6, 1e-6));
    assert!(!same_support(face, other, far, 1e-6, 1e-6));
}
