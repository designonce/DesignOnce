/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Contract tests for `golf_ops::remove_faces` (`golf_ops/CONTRACT.md`).

mod common;

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::FRAC_PI_4;
use core::f64::consts::PI;
use std::collections::BTreeSet;
use std::sync::Arc;

use common::edit_fork;
use common::placed;
use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::Spline;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_ops::BooleanOp;
use golf_ops::LoftMatching;
use golf_ops::OpError;
use golf_ops::RemoveReason;
use golf_ops::add_mark;
use golf_ops::boolean;
use golf_ops::chamfer;
use golf_ops::cone;
use golf_ops::cuboid;
use golf_ops::cylinder;
use golf_ops::extrude;
use golf_ops::fillet;
use golf_ops::imprint;
use golf_ops::loft;
use golf_ops::remove_faces;
use golf_sketch::Entity as SketchEntity;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// Position and parameter comparison bound for analytic record-by-record assertions.
const RECORD_TOL: f64 = 1e-5;

/// Normal-direction comparison bound for analytic surface comparisons.
const NORMAL_TOL: f64 = 1e-5;

/// Curve-to-surface and pcurve residual bound for traced and extended NURBS boundaries.
const FIT_TOL: f64 = 1e-4;

/// Agreement bound between an extended NURBS surface and the original surface over its old domain.
const EXTEND_DRIFT_TOL: f64 = 1e-6;

/// Edge and mark tolerance used when constructing synthetic test entities.
const TEST_ENTITY_TOL: f64 = 1e-6;

/// Minimum expected NURBS span growth when extending past a bevel.
const MIN_SPAN_GROWTH: f64 = 2e-3;

/// Minimum expected NURBS u-parameter shift when extending past a bevel.
const MIN_U_SHIFT: f64 = 1e-3;

/// Far-from-origin translation offset used to test coordinate-magnitude invariance.
const FAR_OFFSET: [f64; 3] = [1e6, 2e6, -1e6];

fn placed_box(x: f64, y: f64, z: f64, origin: [f64; 3]) -> Part {
    let (raw, _) = cuboid(x, y, z).expect("cuboid builds");
    placed(
        &raw,
        &Isometry3::from_translation(Point3::new(origin[0], origin[1], origin[2])),
    )
}

fn moved(part: &Part, x: f64, y: f64, z: f64) -> Part {
    placed(part, &Isometry3::from_translation(Point3::new(x, y, z)))
}

fn centred_cylinder(radius: f64, height: f64) -> Part {
    let (raw, _) = cylinder(radius, height).expect("cylinder builds");
    moved(&raw, 0., 0., -0.5 * height)
}

fn faces_where(part: &Part, pick: impl Fn(Point3) -> bool) -> Vec<FaceKey> {
    part.faces()
        .filter(|(f, _)| {
            part.face(*f)
                .ok()
                .and_then(|face| face.point_inside().expect("placed face"))
                .is_some_and(|(_, p)| pick(p.raw()))
        })
        .map(|(f, _)| f)
        .collect()
}

fn edges_where(part: &Part, pick: impl Fn(Point3, Point3) -> bool) -> Vec<EdgeKey> {
    part.edges()
        .filter(|(e, _)| {
            let Ok(edge) = part.edge(*e) else {
                return false;
            };
            let Ok([p0, p1]) = edge.vertex_positions() else {
                return false;
            };
            pick(p0.raw(), p1.raw())
        })
        .map(|(e, _)| e)
        .collect()
}

fn surface_kind_tag(s: &Surface) -> &'static str {
    match s {
        Surface::Plane(_) => "plane",
        Surface::Cylinder(_) => "cylinder",
        Surface::Cone(_) => "cone",
        Surface::Sphere(_) => "sphere",
        Surface::Torus(_) => "torus",
        Surface::Revolution(_) => "revolution",
        Surface::Extrusion(_) => "extrusion",
        Surface::Nurbs(_) => "nurbs",
        Surface::Loft(_) => "loft",
        Surface::Sweep(_) => "sweep",
        Surface::Helicoid(_) => "helicoid",
        Surface::Offset(_) => "offset",
        Surface::Mesh(_) => "mesh",
    }
}

fn curve_kind_tag(c: &Curve<Vector3>) -> &'static str {
    match c {
        Curve::Line(_) => "line",
        Curve::Circle(_) => "circle",
        Curve::Ellipse(_) => "ellipse",
        Curve::Nurbs(_) => "nurbs",
        _ => "other",
    }
}

/// Returns every face adjacent to `removed` that is not itself in `removed`.
fn neighbours_of(part: &Part, removed: &[FaceKey]) -> BTreeSet<FaceKey> {
    let removed_set: BTreeSet<FaceKey> = removed.iter().copied().collect();
    removed
        .iter()
        .flat_map(|&f| {
            part.face_record(f)
                .expect("removed face")
                .loops()
                .iter()
                .flatten()
                .flat_map(|c| part.edge_faces(c.edge_key()).expect("ef").iter().copied())
        })
        .filter(|f| !removed_set.contains(f))
        .collect()
}

/// Verifies that `actual` has the exact same face, edge, vertex, and surface key sets and geometry
/// as `snapshot`.
fn assert_part_unchanged(actual: &Part, snapshot: &Part, label: &str) {
    assert_eq!(
        snapshot.faces().map(|(f, _)| f).collect::<BTreeSet<_>>(),
        actual.faces().map(|(f, _)| f).collect::<BTreeSet<_>>(),
        "{label}: face keys changed"
    );
    assert_eq!(
        snapshot.edges().map(|(e, _)| e).collect::<BTreeSet<_>>(),
        actual.edges().map(|(e, _)| e).collect::<BTreeSet<_>>(),
        "{label}: edge keys changed"
    );
    assert_eq!(
        snapshot.vertices().map(|(v, _)| v).collect::<BTreeSet<_>>(),
        actual.vertices().map(|(v, _)| v).collect::<BTreeSet<_>>(),
        "{label}: vertex keys changed"
    );
    assert_eq!(
        snapshot.surfaces().map(|(s, _)| s).collect::<BTreeSet<_>>(),
        actual.surfaces().map(|(s, _)| s).collect::<BTreeSet<_>>(),
        "{label}: surface keys changed"
    );
    assert_matches_part(actual, snapshot, RECORD_TOL, label);
}

/// Checks whether two faces have geometrically identical surfaces (kind, parameters, and outward
/// sense) within `tol`.
fn same_face_geometry(a_part: &Part, fa: FaceKey, b_part: &Part, fb: FaceKey, tol: f64) -> bool {
    let qa = a_part.face(fa).expect("face a");
    let qb = b_part.face(fb).expect("face b");
    let sa = qa.surface().expect("placed surface a");
    let sb = qb.surface().expect("placed surface b");
    if surface_kind_tag(sa.geometry) != surface_kind_tag(sb.geometry) {
        return false;
    }
    let sense_a = qa.record().same_sense();
    let sense_b = qb.record().same_sense();
    match (sa.as_geometry(), sb.as_geometry()) {
        (Surface::Plane(_), Surface::Plane(_)) => {
            let na = sa.isometry.rotation() * Vector3::Z * if sense_a { 1. } else { -1. };
            let nb = sb.isometry.rotation() * Vector3::Z * if sense_b { 1. } else { -1. };
            if (na - nb).length() > NORMAL_TOL {
                return false;
            }
            let oa = sa.isometry * Point3::ZERO;
            let ob = sb.isometry * Point3::ZERO;
            (oa - ob).dot(nb).abs() <= tol
        }
        (Surface::Cylinder(ca), Surface::Cylinder(cb)) => {
            if (ca.radius() - cb.radius()).abs() > tol || sense_a != sense_b {
                return false;
            }
            let ax_a = sa.isometry.rotation() * Vector3::Z;
            let ax_b = sb.isometry.rotation() * Vector3::Z;
            if ax_a.cross(ax_b).length() > NORMAL_TOL {
                return false;
            }
            let oa = sa.isometry * Point3::ZERO;
            let ob = sb.isometry * Point3::ZERO;
            let diff = oa - ob;
            let perp = diff - ax_b * diff.dot(ax_b);
            perp.length() <= tol
        }
        (Surface::Cone(ca), Surface::Cone(cb)) => {
            if (ca.half_angle() - cb.half_angle()).abs() > NORMAL_TOL || sense_a != sense_b {
                return false;
            }
            let ax_a = sa.isometry.rotation() * Vector3::Z;
            let ax_b = sb.isometry.rotation() * Vector3::Z;
            if ax_a.cross(ax_b).length() > NORMAL_TOL {
                return false;
            }
            let Some((_, pa)) = qa.point_inside().expect("inside a") else {
                return false;
            };
            let p = pa.raw();
            let Ok(uv_b) = sb.project(&p, None) else {
                return false;
            };
            if (sb.point(uv_b) - p).length() > tol {
                return false;
            }
            let Ok(na) = sa.outward_normal_at(p, sense_a) else {
                return false;
            };
            let Ok(nb) = sb.outward_normal_at(p, sense_b) else {
                return false;
            };
            (na - nb).length() <= NORMAL_TOL
        }
        (Surface::Sphere(ga), Surface::Sphere(gb)) => {
            (ga.radius() - gb.radius()).abs() <= tol
                && sense_a == sense_b
                && (sa.isometry * Point3::ZERO - sb.isometry * Point3::ZERO).length() <= tol
        }
        (Surface::Torus(ga), Surface::Torus(gb)) => {
            if (ga.major_radius() - gb.major_radius()).abs() > tol
                || (ga.minor_radius() - gb.minor_radius()).abs() > tol
                || sense_a != sense_b
                || (sa.isometry * Point3::ZERO - sb.isometry * Point3::ZERO).length() > tol
            {
                return false;
            }
            let ax_a = sa.isometry.rotation() * Vector3::Z;
            let ax_b = sb.isometry.rotation() * Vector3::Z;
            ax_a.cross(ax_b).length() <= NORMAL_TOL
        }
        _ => {
            // Compare via interior point, outward normal, and a boundary edge midpoint.
            let Some((_, pa)) = qa.point_inside().expect("inside a") else {
                return false;
            };
            let p = pa.raw();
            let Ok(uv_b) = sb.project(&p, None) else {
                return false;
            };
            if (sb.point(uv_b) - p).length() > tol {
                return false;
            }
            let Ok(na) = sa.outward_normal_at(p, sense_a) else {
                return false;
            };
            let Ok(nb) = sb.outward_normal_at(p, sense_b) else {
                return false;
            };
            if (na - nb).length() > NORMAL_TOL {
                return false;
            }
            if let Some(c) = a_part
                .face_record(fa)
                .expect("fa")
                .loops()
                .iter()
                .flatten()
                .next()
            {
                let rec = a_part.edge_record(c.edge_key()).expect("edge");
                let (u0, u1) = rec.range();
                let mid = rec.curve_local().point(Umm(0.5 * (u0.0 + u1.0)));
                let Ok(uv_m) = sb.project(&mid, None) else {
                    return false;
                };
                if (sb.point(uv_m) - mid).length() > tol {
                    return false;
                }
            }
            true
        }
    }
}

/// Checks every edge's curve endpoints against its vertices and against its pcurves on every face.
fn assert_edges_and_pcurves_consistent(part: &Part, tol: f64, label: &str) {
    assert!(
        part.validate().is_empty(),
        "{label}: validation failed: {:?}",
        part.validate()
    );
    for (ek, rec) in part.edges() {
        let [v0, v1] = rec.ends();
        let p0 = part.vertex(v0).expect("v0").point_local();
        let p1 = part.vertex(v1).expect("v1").point_local();
        let (u0, u1) = rec.range();
        let curve = rec.curve_local();
        let c0 = curve.point(u0);
        let c1 = curve.point(u1);
        let etol = tol.max(rec.tolerance());
        assert!(
            (c0 - p0).length() <= etol,
            "{label}: edge {ek:?} start {c0:?} vs vertex {p0:?}"
        );
        assert!(
            (c1 - p1).length() <= etol,
            "{label}: edge {ek:?} end {c1:?} vs vertex {p1:?}"
        );
    }
    for (fk, _) in part.faces() {
        let face = part.face(fk).expect("face");
        let surf = face.surface_local();
        for l in face.loops() {
            for c in l {
                let rec = part.edge_record(c.edge_key()).expect("edge");
                let (u0, u1) = rec.range();
                let curve = rec.curve_local();
                let etol = tol.max(rec.tolerance()).max(face.record().tolerance());
                if let Some(pc) = &c.without_handle().pcurve {
                    for u in [u0, Umm(0.5 * (u0.0 + u1.0)), u1] {
                        let p3 = curve.point(u);
                        let ps = surf.point(pc.point(u));
                        assert!(
                            (p3 - ps).length() <= etol,
                            "{label}: face {fk:?} edge {:?} pcurve mismatch {} at {u:?}",
                            c.edge_key(),
                            (p3 - ps).length()
                        );
                    }
                }
            }
        }
    }
}

/// Compares `actual` against `expected` by records: exact counts, vertices, faces/surfaces, edges,
/// and edge/pcurve end agreement.
fn assert_matches_part(actual: &Part, expected: &Part, tol: f64, label: &str) {
    assert_edges_and_pcurves_consistent(actual, tol, label);
    assert_eq!(
        actual.faces().count(),
        expected.faces().count(),
        "{label}: face count"
    );
    assert_eq!(
        actual.edges().count(),
        expected.edges().count(),
        "{label}: edge count"
    );
    assert_eq!(
        actual.vertices().count(),
        expected.vertices().count(),
        "{label}: vertex count"
    );

    // Match vertices bijectively in part frame. A 1-vertex closed circle edge may have its seam
    // vertex anywhere on the circle, so vertices belonging solely to a closed periodic edge are
    // checked against the expected closed curves.
    let vertex_world = |part: &Part, vk: golf_core::part::VertexKey| -> Point3 {
        let edges = part.vertex_edges(vk).expect("vertex edges");
        if let Some(&ek) = edges.iter().next() {
            let eq = part.edge(ek).expect("edge");
            let [v0, _] = eq.ends();
            let [p0, p1] = eq.vertex_positions().expect("vertex positions");
            return if vk == v0 { p0.raw() } else { p1.raw() };
        }
        part.vertex(vk).expect("v").point_local()
    };
    let exp_verts: Vec<Point3> = expected
        .vertices()
        .map(|(vk, _)| vertex_world(expected, vk))
        .collect();
    let closed_exp_edges: Vec<EdgeKey> = expected
        .edges()
        .filter_map(|(ek, rec)| {
            let [v0, v1] = rec.ends();
            (v0 == v1).then_some(ek)
        })
        .collect();
    let point_on_edge = |part: &Part, ek: EdgeKey, p: Point3| -> bool {
        let eq = part.edge(ek).expect("edge");
        let curve = eq.curve().expect("placed curve");
        let (u0, u1) = eq.range();
        if let Ok(t) = curve.project(&p, None) {
            let t = match curve.period() {
                Some(period) => {
                    let w = u0.0 + (t.0 - u0.0).rem_euclid(period);
                    if w > u1.0 && u0.0 + period - w < w - u1.0 {
                        u0.0
                    } else {
                        w.min(u1.0)
                    }
                }
                None => t.0.clamp(u0.0, u1.0),
            };
            if (curve.point(Umm(t)) - p).length() <= tol {
                return true;
            }
        }
        false
    };
    let mut used_v = vec![false; exp_verts.len()];
    for (vk, _) in actual.vertices() {
        let p = vertex_world(actual, vk);
        if let Some(pos) = exp_verts
            .iter()
            .enumerate()
            .position(|(i, &q)| !used_v[i] && (p - q).length() <= tol)
        {
            used_v[pos] = true;
            continue;
        }
        // Check if this vertex is solely the seam vertex of a closed edge matching one in
        // `expected` (circles, ellipses, closed NURBS loops).
        let only_closed = actual
            .vertex_edges(vk)
            .expect("vertex edges")
            .iter()
            .all(|&ek| {
                let [e0, e1] = actual.edge_record(ek).expect("edge").ends();
                e0 == e1
            });
        let on_exp_closed = only_closed
            && closed_exp_edges
                .iter()
                .any(|&ek| point_on_edge(expected, ek, p));
        assert!(on_exp_closed, "{label}: unmatched vertex {p:?}");
    }

    // Match faces bijectively by surface geometry & interior point containment.
    let exp_faces: Vec<FaceKey> = expected.faces().map(|(f, _)| f).collect();
    let mut used_f = vec![false; exp_faces.len()];
    for (fa, _) in actual.faces() {
        let pos = exp_faces
            .iter()
            .enumerate()
            .position(|(i, &fb)| !used_f[i] && same_face_geometry(actual, fa, expected, fb, tol))
            .unwrap_or_else(|| panic!("{label}: unmatched face {fa:?}"));
        used_f[pos] = true;
    }

    // Match edges bijectively in part frame by curve kind and end/mid points.
    let edge_sig = |p: &Part, e: EdgeKey| -> (EdgeKey, &'static str, Point3, Point3, Point3) {
        let eq = p.edge(e).expect("edge");
        let curve = eq.curve().expect("placed curve");
        let kind = curve
            .as_free()
            .map_or("on_surface", |(g, _)| curve_kind_tag(g.as_ref()));
        let (u0, u1) = eq.range();
        (
            e,
            kind,
            curve.point(u0),
            curve.point(u1),
            curve.point(Umm(0.5 * (u0.0 + u1.0))),
        )
    };
    let exp_edges: Vec<_> = expected
        .edges()
        .map(|(e, _)| edge_sig(expected, e))
        .collect();
    let mut used_e = vec![false; exp_edges.len()];
    for (ea, _) in actual.edges() {
        let (_, ka, a0, a1, am) = edge_sig(actual, ea);
        let pos = exp_edges
            .iter()
            .enumerate()
            .position(|(i, &(eb, kb, b0, b1, bm))| {
                if used_e[i] || ka != kb {
                    return false;
                }
                let is_closed = (a0 - a1).length() <= tol && (b0 - b1).length() <= tol;
                if is_closed {
                    // For closed curves (circles, ellipses, closed NURBS), seam positions may
                    // differ; verify bidirectional point containment across 8 samples.
                    let eq_a = actual.edge(ea).expect("ea");
                    let ca = eq_a.curve().expect("ca");
                    let (ua0, ua1) = eq_a.range();
                    let eq_b = expected.edge(eb).expect("eb");
                    let cb = eq_b.curve().expect("cb");
                    let (ub0, ub1) = eq_b.range();
                    let a_on_b = (0..8).all(|k| {
                        let u = ua0.0 + (ua1.0 - ua0.0) * k as f64 / 8.;
                        point_on_edge(expected, eb, ca.point(Umm(u)))
                    });
                    let b_on_a = (0..8).all(|k| {
                        let u = ub0.0 + (ub1.0 - ub0.0) * k as f64 / 8.;
                        point_on_edge(actual, ea, cb.point(Umm(u)))
                    });
                    return a_on_b && b_on_a;
                }
                let ends_same = ((a0 - b0).length() <= tol && (a1 - b1).length() <= tol)
                    || ((a0 - b1).length() <= tol && (a1 - b0).length() <= tol);
                ends_same && (am - bm).length() <= tol
            })
            .unwrap_or_else(|| panic!("{label}: unmatched edge {ea:?} ({ka}, {a0:?} -> {a1:?})"));
        used_e[pos] = true;
    }
}

#[test]
fn removing_the_faces_of_a_hole_boss_or_pocket_leaves_the_part_without_it() {
    let plate = || placed_box(20., 20., 10., [-10., -10., -5.]);
    let with = |tool: Part, op| {
        edit_fork(&plate(), |target| boolean(target, &tool, op))
            .expect("the feature is made")
            .0
    };
    let inside = |p: Point3| p.x.abs() < 9. && p.y.abs() < 9. && p.z.abs() < 4.99;
    let above = |p: Point3| p.z > 5.;
    let expected = plate();
    for (name, part, pick) in [
        (
            "through hole",
            with(centred_cylinder(3., 20.), BooleanOp::Cut),
            &inside as &dyn Fn(Point3) -> bool,
        ),
        (
            "blind hole",
            with(moved(&centred_cylinder(3., 6.), 0., 0., 3.), BooleanOp::Cut),
            &inside,
        ),
        (
            "pocket",
            with(placed_box(6., 6., 6., [-3., -3., 0.]), BooleanOp::Cut),
            &inside,
        ),
        (
            "boss",
            with(
                moved(&centred_cylinder(3., 4.), 0., 0., 6.),
                BooleanOp::Fuse,
            ),
            &above,
        ),
    ] {
        let feature = faces_where(&part, pick);
        assert!(!feature.is_empty(), "the {name} has faces");
        let (plain, record) = edit_fork(&part, |target| remove_faces(target, &feature))
            .unwrap_or_else(|e| panic!("the {name} is removed: {e:?}"));
        assert_matches_part(&plain, &expected, RECORD_TOL, name);
        for f in &feature {
            assert!(
                record.removed.contains(&Entity::Face(*f)),
                "{name}: removed face missing from record"
            );
        }
    }

    // One side of the box does not close, naming the walking face and neighbour along the step.
    let box_ = plate();
    let side = faces_where(&box_, |p| p.x > 9.99);
    assert_eq!(side.len(), 1);
    let side_top = faces_where(&box_, |p| p.z > 4.99);
    let side_front = faces_where(&box_, |p| p.y < -9.99);
    assert_eq!(side_top.len(), 1);
    assert_eq!(side_front.len(), 1);
    let err = edit_fork(&box_, |target| remove_faces(target, &side))
        .expect_err("one side of a box does not close");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::DoesNotClose,
            faces: vec![side_top[0], side_front[0]],
        }
    );
}

#[test]
fn removing_hole_or_slot_across_box_edge_restores_sharp_edge() {
    let plain = placed_box(20., 20., 10., [0., 0., 0.]);
    // Hole breaking out across front-top edge (y = 0, z = 10) centred at (10, 0, 10).
    let hole_tool = moved(&centred_cylinder(3., 8.), 10., 0., 10.);
    let (with_hole, _) =
        edit_fork(&plain, |t| boolean(t, &hole_tool, BooleanOp::Cut)).expect("cut hole");
    let hole_faces = faces_where(&with_hole, |p| {
        p.x > 6. && p.x < 14. && p.y > 0.01 && p.y < 4. && p.z > 5.5 && p.z < 9.99
    });
    assert!(!hole_faces.is_empty());
    let hole_set: BTreeSet<FaceKey> = hole_faces.iter().copied().collect();
    let expected_neighbours = neighbours_of(&with_hole, &hole_faces);
    assert_eq!(expected_neighbours.len(), 2);
    let far_faces: BTreeSet<FaceKey> = with_hole
        .faces()
        .map(|(f, _)| f)
        .filter(|f| !hole_set.contains(f) && !expected_neighbours.contains(f))
        .collect();
    assert_eq!(far_faces.len(), 4);

    let (restored, record) =
        edit_fork(&with_hole, |t| remove_faces(t, &hole_faces)).expect("hole across edge removed");
    assert_matches_part(&restored, &plain, RECORD_TOL, "hole across box edge");
    for f in &hole_faces {
        assert!(record.removed.contains(&Entity::Face(*f)));
    }
    for &nf in &expected_neighbours {
        let after = record.revisions.face(nf).expect("rev").expect("survives");
        assert!(
            record.changed.contains(&Entity::Face(after)),
            "neighbour {nf:?} (after {after:?}) should be listed as changed"
        );
    }
    for &ff in &far_faces {
        assert!(
            !record.changed.contains(&Entity::Face(ff)),
            "far face {ff:?} should not be changed"
        );
        assert_eq!(
            record.revisions.face(ff).expect("rev"),
            Some(ff),
            "far face {ff:?} must keep its key"
        );
    }

    // Slot breaking out across front-top edge (x in [7, 13], y in [-1, 4], z in [6, 12]).
    let slot_tool = placed_box(6., 5., 6., [7., -1., 6.]);
    let (with_slot, _) =
        edit_fork(&plain, |t| boolean(t, &slot_tool, BooleanOp::Cut)).expect("cut slot");
    let slot_faces = faces_where(&with_slot, |p| {
        p.x > 6.5 && p.x < 13.5 && p.y > 0.01 && p.y < 4.5 && p.z > 5.5 && p.z < 9.99
    });
    assert_eq!(slot_faces.len(), 4);
    let (restored, _) =
        edit_fork(&with_slot, |t| remove_faces(t, &slot_faces)).expect("slot across edge removed");
    assert_matches_part(&restored, &plain, RECORD_TOL, "slot across box edge");
}

#[test]
fn removing_hole_at_box_corner_restores_corner_vertex() {
    let plain = placed_box(20., 20., 10., [0., 0., 0.]);
    let cut_box = placed_box(5., 5., 5., [-1., -1., 6.]);
    let (with_corner, _) =
        edit_fork(&plain, |t| boolean(t, &cut_box, BooleanOp::Cut)).expect("cut corner");
    let corner_faces = faces_where(&with_corner, |p| {
        p.x > 0.01 && p.x < 4.5 && p.y > 0.01 && p.y < 4.5 && p.z > 5.5 && p.z < 9.99
    });
    assert_eq!(corner_faces.len(), 3);
    let corner_set: BTreeSet<FaceKey> = corner_faces.iter().copied().collect();
    let neighbours = neighbours_of(&with_corner, &corner_faces);
    assert_eq!(neighbours.len(), 3);
    let far_faces: BTreeSet<FaceKey> = with_corner
        .faces()
        .map(|(f, _)| f)
        .filter(|f| !corner_set.contains(f) && !neighbours.contains(f))
        .collect();
    assert_eq!(far_faces.len(), 3);

    let (restored, record) =
        edit_fork(&with_corner, |t| remove_faces(t, &corner_faces)).expect("corner removed");
    assert_matches_part(&restored, &plain, RECORD_TOL, "hole at box corner");
    let made_verts: Vec<_> = record
        .made
        .iter()
        .filter(|e| matches!(e, Entity::Vertex(_)))
        .collect();
    assert_eq!(
        made_verts.len(),
        1,
        "one sharp corner vertex should be made"
    );
    for &nf in &neighbours {
        let after = record.revisions.face(nf).expect("rev").expect("survives");
        assert!(record.changed.contains(&Entity::Face(after)));
    }
    for &ff in &far_faces {
        assert_eq!(record.revisions.face(ff).expect("rev"), Some(ff));
    }

    // Reversed input order produces the exact same key order for newly made vertices.
    let mut rev_faces = corner_faces;
    rev_faces.reverse();
    let (restored_rev, record_rev) =
        edit_fork(&with_corner, |t| remove_faces(t, &rev_faces)).expect("reversed corner removed");
    assert_matches_part(&restored_rev, &plain, RECORD_TOL, "reversed corner");
    assert_eq!(
        record.made, record_rev.made,
        "new key order must be deterministic"
    );
}

#[test]
fn removing_hole_through_round_boss_top_edge_closes_circle_to_whole_turn() {
    let (plain, _) = cylinder(10., 10.).expect("boss cylinder builds");
    let hole_a = moved(&centred_cylinder(2.5, 6.), 10., 0., 10.);
    let (with_one, _) =
        edit_fork(&plain, |t| boolean(t, &hole_a, BooleanOp::Cut)).expect("cut rim hole A");
    let hole_a_faces = faces_where(&with_one, |p| {
        p.x > 7. && p.z > 6.5 && p.z < 9.99 && (p.x * p.x + p.y * p.y).sqrt() < 9.99
    });
    assert!(!hole_a_faces.is_empty());
    let (restored, _) =
        edit_fork(&with_one, |t| remove_faces(t, &hole_a_faces)).expect("boss rim hole removed");
    assert_matches_part(
        &restored,
        &plain,
        RECORD_TOL,
        "hole through boss top circle",
    );

    // Two blind cuts breaking opposite sides of the same circular rim removed in one call in both
    // orders must recognise the closed cycle of joins and restore the single full circle edge.
    let hole_b = moved(&centred_cylinder(2.5, 6.), -10., 0., 10.);
    let (with_two, _) =
        edit_fork(&with_one, |t| boolean(t, &hole_b, BooleanOp::Cut)).expect("cut rim hole B");
    let cut_a = faces_where(&with_two, |p| {
        p.x > 7. && p.z > 6.5 && p.z < 9.99 && (p.x * p.x + p.y * p.y).sqrt() < 9.99
    });
    let cut_b = faces_where(&with_two, |p| {
        p.x < -7. && p.z > 6.5 && p.z < 9.99 && (p.x * p.x + p.y * p.y).sqrt() < 9.99
    });
    assert!(!cut_a.is_empty() && !cut_b.is_empty());
    let order_ab: Vec<FaceKey> = cut_a.iter().chain(&cut_b).copied().collect();
    let order_ba: Vec<FaceKey> = cut_b.iter().chain(&cut_a).copied().collect();
    let (restored_ab, _) =
        edit_fork(&with_two, |t| remove_faces(t, &order_ab)).expect("both rim cuts order A");
    let (restored_ba, _) =
        edit_fork(&with_two, |t| remove_faces(t, &order_ba)).expect("both rim cuts order B");
    assert_matches_part(&restored_ab, &plain, RECORD_TOL, "two rim cuts order A");
    assert_matches_part(&restored_ba, &plain, RECORD_TOL, "two rim cuts order B");
}

#[test]
fn removing_convex_fillet_concave_fillet_and_chamfer_on_one_edge() {
    // Convex fillet on one box edge.
    let plain = placed_box(20., 20., 10., [0., 0., 0.]);
    let edge = edges_where(&plain, |a, b| {
        a.y.abs() < 0.01 && b.y.abs() < 0.01 && (a.z - 10.).abs() < 0.01 && (b.z - 10.).abs() < 0.01
    });
    assert_eq!(edge.len(), 1);
    let (filleted, _) = edit_fork(&plain, |t| fillet(t, &edge, 2.)).expect("convex fillet builds");
    let fillet_faces = faces_where(&filleted, |p| {
        p.y < 2. && p.z > 8. && p.y > 0.01 && p.z < 9.99
    });
    assert_eq!(fillet_faces.len(), 1);
    let (restored, _) =
        edit_fork(&filleted, |t| remove_faces(t, &fillet_faces)).expect("convex fillet removed");
    assert_matches_part(&restored, &plain, RECORD_TOL, "convex fillet");

    // Chamfer on one box edge.
    let (chamfered, _) = edit_fork(&plain, |t| chamfer(t, &edge, 2.)).expect("chamfer builds");
    let chamfer_faces = faces_where(&chamfered, |p| {
        p.y < 2. && p.z > 8. && p.y > 0.01 && p.z < 9.99
    });
    assert_eq!(chamfer_faces.len(), 1);
    let (restored, _) =
        edit_fork(&chamfered, |t| remove_faces(t, &chamfer_faces)).expect("chamfer removed");
    assert_matches_part(&restored, &plain, RECORD_TOL, "chamfer");

    // Concave fillet on an L-block inside corner.
    let base = placed_box(20., 20., 10., [0., 0., 0.]);
    let wall = placed_box(20., 8., 10., [0., 12., 10.]);
    let (l_block, _) =
        edit_fork(&base, |t| boolean(t, &wall, BooleanOp::Fuse)).expect("L-block fuses");
    let inside_edge = edges_where(&l_block, |a, b| {
        (a.y - 12.).abs() < 0.01
            && (b.y - 12.).abs() < 0.01
            && (a.z - 10.).abs() < 0.01
            && (b.z - 10.).abs() < 0.01
    });
    assert_eq!(inside_edge.len(), 1);
    let (l_filleted, _) =
        edit_fork(&l_block, |t| fillet(t, &inside_edge, 2.)).expect("concave fillet builds");
    let concave_faces = faces_where(&l_filleted, |p| {
        p.y > 9.99 && p.y < 11.99 && p.z > 10.01 && p.z < 12.01
    });
    assert_eq!(concave_faces.len(), 1);
    let (restored, _) = edit_fork(&l_filleted, |t| remove_faces(t, &concave_faces))
        .expect("concave fillet removed");
    assert_matches_part(&restored, &l_block, RECORD_TOL, "concave fillet");
}

#[test]
fn removing_fillet_ring_around_box_top_face_restores_box() {
    let plain = placed_box(20., 20., 10., [0., 0., 0.]);
    let top_edges = edges_where(&plain, |a, b| {
        (a.z - 10.).abs() < 0.01 && (b.z - 10.).abs() < 0.01
    });
    assert_eq!(top_edges.len(), 4);
    let (filleted, _) =
        edit_fork(&plain, |t| fillet(t, &top_edges, 2.)).expect("top fillet ring builds");
    let ring_faces = faces_where(&filleted, |p| {
        p.z > 8.01 && p.z < 9.99 && (p.x < 2. || p.x > 18. || p.y < 2. || p.y > 18.)
    });
    assert!(!ring_faces.is_empty());
    let (restored, _) =
        edit_fork(&filleted, |t| remove_faces(t, &ring_faces)).expect("top fillet ring removed");
    assert_matches_part(&restored, &plain, RECORD_TOL, "fillet ring around top face");
}

#[test]
fn removing_chamfer_and_fillet_on_hole_entry_and_boss_base() {
    // Round hole in a plate.
    let plate = placed_box(20., 20., 10., [-10., -10., 0.]);
    let hole = moved(&centred_cylinder(4., 20.), 0., 0., 5.);
    let (with_hole, _) =
        edit_fork(&plate, |t| boolean(t, &hole, BooleanOp::Cut)).expect("cut hole");
    let top_rim = edges_where(&with_hole, |a, b| {
        (a.z - 10.).abs() < 0.01 && (b.z - 10.).abs() < 0.01 && (a.x * a.x + a.y * a.y).sqrt() < 5.
    });
    assert_eq!(top_rim.len(), 1);

    // Chamfer on hole entry.
    let (chamfered, rec) =
        edit_fork(&with_hole, |t| chamfer(t, &top_rim, 1.)).expect("hole chamfer builds");
    let c_faces: Vec<FaceKey> = rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(!c_faces.is_empty());
    let (restored, _) =
        edit_fork(&chamfered, |t| remove_faces(t, &c_faces)).expect("hole chamfer removed");
    assert_matches_part(&restored, &with_hole, RECORD_TOL, "hole entry chamfer");

    // Fillet on hole entry.
    let (filleted, rec) =
        edit_fork(&with_hole, |t| fillet(t, &top_rim, 1.)).expect("hole fillet builds");
    let f_faces: Vec<FaceKey> = rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(!f_faces.is_empty());
    let (restored, _) =
        edit_fork(&filleted, |t| remove_faces(t, &f_faces)).expect("hole fillet removed");
    assert_matches_part(&restored, &with_hole, RECORD_TOL, "hole entry fillet");

    // Round boss base fillet.
    let boss = moved(&centred_cylinder(4., 8.), 0., 0., 14.);
    let (with_boss, _) =
        edit_fork(&plate, |t| boolean(t, &boss, BooleanOp::Fuse)).expect("fuse boss");
    let base_rim = edges_where(&with_boss, |a, b| {
        (a.z - 10.).abs() < 0.01 && (b.z - 10.).abs() < 0.01 && (a.x * a.x + a.y * a.y).sqrt() < 5.
    });
    assert_eq!(base_rim.len(), 1);
    let (boss_filleted, rec) =
        edit_fork(&with_boss, |t| fillet(t, &base_rim, 1.)).expect("boss base fillet builds");
    let bf_faces: Vec<FaceKey> = rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(!bf_faces.is_empty());
    let (restored, _) = edit_fork(&boss_filleted, |t| remove_faces(t, &bf_faces))
        .expect("boss base fillet removed");
    assert_matches_part(&restored, &with_boss, RECORD_TOL, "boss base fillet");

    // Rectangular boss base fillet.
    let rect_boss = placed_box(8., 8., 6., [-4., -4., 10.]);
    let (with_rboss, _) =
        edit_fork(&plate, |t| boolean(t, &rect_boss, BooleanOp::Fuse)).expect("fuse rect boss");
    let rbase_edges = edges_where(&with_rboss, |a, b| {
        (a.z - 10.).abs() < 0.01
            && (b.z - 10.).abs() < 0.01
            && a.x.abs() < 5.
            && b.x.abs() < 5.
            && a.y.abs() < 5.
            && b.y.abs() < 5.
    });
    assert_eq!(rbase_edges.len(), 4);
    let (rb_filleted, _) = edit_fork(&with_rboss, |t| fillet(t, &rbase_edges, 1.))
        .expect("rect boss base fillet builds");
    let rbf_faces = faces_where(&rb_filleted, |p| {
        p.z > 10.01 && p.z < 10.99 && p.x.abs() < 5.5 && p.y.abs() < 5.5
    });
    assert!(!rbf_faces.is_empty());
    let (restored, _) = edit_fork(&rb_filleted, |t| remove_faces(t, &rbf_faces))
        .expect("rect boss base fillet removed");
    assert_matches_part(&restored, &with_rboss, RECORD_TOL, "rect boss base fillet");
}

#[test]
fn removing_slot_through_whole_width_joins_split_face_and_keeps_hole() {
    let plate = placed_box(20., 20., 10., [0., 0., 0.]);
    let hole = moved(&centred_cylinder(2., 20.), 10., 4., 5.);
    let (expected, _) =
        edit_fork(&plate, |t| boolean(t, &hole, BooleanOp::Cut)).expect("cut kept hole");
    let slot = placed_box(24., 4., 5., [-2., 8., 6.]);
    let (with_slot, _) =
        edit_fork(&expected, |t| boolean(t, &slot, BooleanOp::Cut)).expect("cut through slot");
    let slot_faces = faces_where(&with_slot, |p| {
        p.y > 7.99 && p.y < 12.01 && p.z > 5.99 && p.z < 9.99 && p.x > 0.01 && p.x < 19.99
    });
    assert_eq!(slot_faces.len(), 3);
    let (restored, _) =
        edit_fork(&with_slot, |t| remove_faces(t, &slot_faces)).expect("through slot removed");
    assert_matches_part(
        &restored,
        &expected,
        RECORD_TOL,
        "slot through width with kept hole",
    );

    // Removing the slot AND the separate hole in one call (both orders) must merge the split top
    // face and drop the hole's inner loop on one of its pieces, restoring the plain plate.
    let hole_face = faces_where(&with_slot, |p| {
        (p.x - 10.).abs() < 2.5 && (p.y - 4.).abs() < 2.5 && p.z > 0.1 && p.z < 9.9
    });
    assert_eq!(hole_face.len(), 1);
    let both_a: Vec<FaceKey> = slot_faces.iter().chain(&hole_face).copied().collect();
    let both_b: Vec<FaceKey> = hole_face.iter().chain(&slot_faces).copied().collect();
    let (plain_a, _) =
        edit_fork(&with_slot, |t| remove_faces(t, &both_a)).expect("slot + hole order A");
    let (plain_b, _) =
        edit_fork(&with_slot, |t| remove_faces(t, &both_b)).expect("slot + hole order B");
    assert_matches_part(&plain_a, &plate, RECORD_TOL, "slot + hole order A");
    assert_matches_part(&plain_b, &plate, RECORD_TOL, "slot + hole order B");
}

#[test]
fn removing_two_holes_in_one_call_in_both_orders_keeps_third_hole() {
    let plate = placed_box(30., 20., 10., [0., 0., 0.]);
    let h1 = moved(&centred_cylinder(2., 20.), 6., 10., 5.);
    let h2 = moved(&centred_cylinder(2., 20.), 15., 10., 5.);
    let h3 = moved(&centred_cylinder(2., 20.), 24., 10., 5.);
    let (expected, _) = edit_fork(&plate, |t| boolean(t, &h3, BooleanOp::Cut)).expect("h3");
    let (p1, _) = edit_fork(&expected, |t| boolean(t, &h1, BooleanOp::Cut)).expect("h1");
    let (with_three, _) = edit_fork(&p1, |t| boolean(t, &h2, BooleanOp::Cut)).expect("h2");

    let f1 = faces_where(&with_three, |p| {
        (p.x - 6.).abs() < 2.5 && (p.y - 10.).abs() < 2.5 && p.z > 0.1 && p.z < 9.9
    });
    let f2 = faces_where(&with_three, |p| {
        (p.x - 15.).abs() < 2.5 && (p.y - 10.).abs() < 2.5 && p.z > 0.1 && p.z < 9.9
    });
    assert_eq!(f1.len(), 1);
    assert_eq!(f2.len(), 1);
    let order_a: Vec<FaceKey> = f1.iter().chain(&f2).copied().collect();
    let order_b: Vec<FaceKey> = f2.iter().chain(&f1).copied().collect();

    let (res_a, _) = edit_fork(&with_three, |t| remove_faces(t, &order_a)).expect("order a");
    let (res_b, _) = edit_fork(&with_three, |t| remove_faces(t, &order_b)).expect("order b");
    assert_matches_part(&res_a, &expected, RECORD_TOL, "two holes order A");
    assert_matches_part(&res_b, &expected, RECORD_TOL, "two holes order B");
}

#[test]
fn removing_hole_across_tangent_edge_and_on_rotated_part() {
    // Hole across the tangent edge between a plate's top face and a rounded edge.
    let plain = placed_box(20., 20., 10., [0., 0., 0.]);
    let front_top = edges_where(&plain, |a, b| {
        a.y.abs() < 0.01 && b.y.abs() < 0.01 && (a.z - 10.).abs() < 0.01 && (b.z - 10.).abs() < 0.01
    });
    let (rounded, _) =
        edit_fork(&plain, |t| fillet(t, &front_top, 3.)).expect("rounded edge builds");
    let hole = moved(&centred_cylinder(2., 8.), 10., 3., 10.);
    let (with_hole, _) =
        edit_fork(&rounded, |t| boolean(t, &hole, BooleanOp::Cut)).expect("cut tangent hole");
    // Select only the vertical hole cylinder (radius 2) and its bottom floor (z = 6), NOT the
    // horizontal fillet cylinder (radius 3).
    let hole_faces: Vec<FaceKey> = with_hole
        .faces()
        .filter(|&(f, _)| {
            let face = with_hole.face(f).expect("f");
            let surf = face.surface_local();
            match surf.as_geometry() {
                Surface::Cylinder(c) => (c.radius() - 2.).abs() < 0.01,
                Surface::Plane(_) => face
                    .point_inside()
                    .expect("inside")
                    .is_some_and(|(_, p)| (p.raw().z - 6.).abs() < 0.01),
                _ => false,
            }
        })
        .map(|(f, _)| f)
        .collect();
    assert_eq!(hole_faces.len(), 2);
    let (restored, _) = edit_fork(&with_hole, |t| remove_faces(t, &hole_faces))
        .expect("hole across tangent edge removed");
    assert_matches_part(&restored, &rounded, RECORD_TOL, "hole across tangent edge");

    // Rotated part + reversed face order on box corner, hole across box edge, and straight fillet.
    let rot = Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_x(FRAC_PI_4))
        * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_z(0.6))
        * Isometry3::from_translation(Point3::new(15., -8., 4.));
    let plain_rot = placed(&plain, &rot);
    let cut_rot = placed(&placed_box(5., 5., 5., [-1., -1., 6.]), &rot);
    let (with_corner_rot, _) =
        edit_fork(&plain_rot, |t| boolean(t, &cut_rot, BooleanOp::Cut)).expect("rot cut");
    let mut corner_faces = faces_where(&with_corner_rot, |p| {
        let lp = rot.inverse_transform_point(p);
        lp.x > 0.01 && lp.x < 4.5 && lp.y > 0.01 && lp.y < 4.5 && lp.z > 5.5 && lp.z < 9.99
    });
    assert_eq!(corner_faces.len(), 3);
    corner_faces.reverse();
    let (restored_rot, _) = edit_fork(&with_corner_rot, |t| remove_faces(t, &corner_faces))
        .expect("rotated corner removed");
    assert_matches_part(&restored_rot, &plain_rot, RECORD_TOL, "rotated corner");

    // Rotated hole across box edge with reversed face order.
    let edge_hole_rot = placed(&moved(&centred_cylinder(3., 8.), 10., 0., 10.), &rot);
    let (with_edge_hole_rot, _) =
        edit_fork(&plain_rot, |t| boolean(t, &edge_hole_rot, BooleanOp::Cut))
            .expect("rot edge hole");
    let mut eh_faces = faces_where(&with_edge_hole_rot, |p| {
        let lp = rot.inverse_transform_point(p);
        lp.x > 6. && lp.x < 14. && lp.y > 0.01 && lp.y < 4. && lp.z > 5.5 && lp.z < 9.99
    });
    assert!(!eh_faces.is_empty());
    eh_faces.reverse();
    let (restored_eh, _) = edit_fork(&with_edge_hole_rot, |t| remove_faces(t, &eh_faces))
        .expect("rotated edge hole removed");
    assert_matches_part(&restored_eh, &plain_rot, RECORD_TOL, "rotated edge hole");

    // Rotated straight convex fillet.
    let rot_front_top = edges_where(&plain_rot, |a, b| {
        let la = rot.inverse_transform_point(a);
        let lb = rot.inverse_transform_point(b);
        la.y.abs() < 0.01
            && lb.y.abs() < 0.01
            && (la.z - 10.).abs() < 0.01
            && (lb.z - 10.).abs() < 0.01
    });
    assert_eq!(rot_front_top.len(), 1);
    let (rot_filleted, f_rec) =
        edit_fork(&plain_rot, |t| fillet(t, &rot_front_top, 2.)).expect("rot fillet");
    let rot_fillet_faces: Vec<FaceKey> = f_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(rot_fillet_faces.len(), 1);
    let (restored_rf, _) = edit_fork(&rot_filleted, |t| remove_faces(t, &rot_fillet_faces))
        .expect("rotated fillet removed");
    assert_matches_part(&restored_rf, &plain_rot, RECORD_TOL, "rotated fillet");
}

#[test]
fn refusal_would_shrink_rib_annulus_and_marks_in_lost_spandrel() {
    // 1. Rib top whose sides meet below it -> WouldShrink naming the first neighbour that shrinks.
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(-6., 0.),
        Point2::new(6., 0.),
        Point2::new(6., 8.),
        Point2::new(2., 8.),
        Point2::new(4., 14.),
        Point2::new(-4., 14.),
        Point2::new(-2., 8.),
        Point2::new(-6., 8.),
    ]);
    let region = regions(&wires(&sketch, 1e-9).expect("wires"))
        .into_iter()
        .next()
        .expect("region");
    let (dovetail, _) = extrude(&region, &Isometry3::IDENTITY, 10.).expect("dovetail extrudes");
    let rib_top = faces_where(&dovetail, |p| p.y > 13.99);
    assert_eq!(rib_top.len(), 1);
    let rib_top_cap = faces_where(&dovetail, |p| (p.z - 10.).abs() < 0.01);
    let rib_right_slope = faces_where(&dovetail, |p| p.x > 2.1 && p.y > 8.5 && p.y < 13.5);
    assert_eq!(rib_top_cap.len(), 1);
    assert_eq!(rib_right_slope.len(), 1);
    let err = edit_fork(&dovetail, |t| remove_faces(t, &rib_top))
        .expect_err("dovetail rib top would shrink");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::WouldShrink,
            faces: vec![rib_top_cap[0], rib_right_slope[0]],
        }
    );

    // 2. Ring whose replacement would shrink -> WouldShrink naming the annulus face.
    let (base_cyl, _) = cylinder(10., 10.).expect("base cyl");
    let (neck_raw, _) = cylinder(4., 3.).expect("neck cyl");
    let neck = moved(&neck_raw, 0., 0., 9.5);
    let (head_raw, _) = cone(7., 4., 4.).expect("head cone");
    let head = moved(&head_raw, 0., 0., 12.);
    let (p1, _) = edit_fork(&base_cyl, |t| boolean(t, &neck, BooleanOp::Fuse)).expect("fuse neck");
    let (ring_part, _) = edit_fork(&p1, |t| boolean(t, &head, BooleanOp::Fuse)).expect("fuse head");
    let neck_and_underside = faces_where(&ring_part, |p| {
        (p.z > 10.01 && p.z < 11.99)
            || ((p.z - 12.).abs() < 0.01 && (p.x * p.x + p.y * p.y).sqrt() < 7.1)
    });
    assert_eq!(neck_and_underside.len(), 2);
    let base_top_annulus = faces_where(&ring_part, |p| (p.z - 10.).abs() < 0.01);
    assert_eq!(base_top_annulus.len(), 1);
    let err = edit_fork(&ring_part, |t| remove_faces(t, &neck_and_underside))
        .expect_err("shrinking annulus refuses");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::WouldShrink,
            faces: base_top_annulus,
        }
    );

    // 3. Concave fillet end face with a mark inside the lost spandrel -> WouldShrink, and a long
    //    diagonal mark whose 9 sample points miss the narrow lost corner (11.8 < y < 12, z > 10)
    //    also refuses as WouldShrink naming the end cap, leaving the mark unchanged.
    let l_base = placed_box(20., 20., 10., [0., 0., 0.]);
    let l_wall = placed_box(20., 8., 10., [0., 12., 10.]);
    let (l_block, _) =
        edit_fork(&l_base, |t| boolean(t, &l_wall, BooleanOp::Fuse)).expect("L-block fuses");
    let inside_edge = edges_where(&l_block, |a, b| {
        (a.y - 12.).abs() < 0.01
            && (b.y - 12.).abs() < 0.01
            && (a.z - 10.).abs() < 0.01
            && (b.z - 10.).abs() < 0.01
    });
    let (l_filleted, _) =
        edit_fork(&l_block, |t| fillet(t, &inside_edge, 2.)).expect("L-fillet builds");
    let left_cap = faces_where(&l_filleted, |p| p.x.abs() < 0.01);
    assert_eq!(left_cap.len(), 1);
    let concave_fillet_face = faces_where(&l_filleted, |p| {
        p.y > 9.99 && p.y < 11.99 && p.z > 10.01 && p.z < 12.01
    });
    assert_eq!(concave_fillet_face.len(), 1);

    for (label, p0, p1) in [
        (
            "mark wholly inside lost spandrel",
            Point3::new(0., 11.5, 10.2),
            Point3::new(0., 11.8, 10.5),
        ),
        (
            "diagonal mark clipping lost corner between samples",
            Point3::new(0., 3., 1.2),
            Point3::new(0., 17., 15.2),
        ),
    ] {
        let mut l_marked = l_filleted.fork().expect("fork").0;
        let (mark_line, mark_iso) = Line::between(&p0, &p1).expect("mark line");
        let mark_len = mark_line.length();
        let mark_curve = SpaceCurve::Free(std::sync::Arc::new(Placed::new(
            Curve::Line(mark_line),
            Rigid::new(mark_iso).expect("rigid"),
        )));
        add_mark(
            &mut l_marked,
            left_cap[0],
            &mark_curve,
            (0., mark_len),
            TEST_ENTITY_TOL,
        )
        .unwrap_or_else(|e| panic!("{label}: add_mark failed: {e:?}"));
        let marks_before: Vec<_> = l_marked
            .face_marks(left_cap[0])
            .map(|(k, m)| (k, m.clone()))
            .collect();
        assert_eq!(marks_before.len(), 1, "{label}: expected one mark");

        let err = remove_faces(&mut l_marked, &concave_fillet_face)
            .expect_err("mark crossing lost spandrel must refuse");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::WouldShrink,
                faces: left_cap.clone(),
            },
            "{label}"
        );
        let marks_after: Vec<_> = l_marked
            .face_marks(left_cap[0])
            .map(|(k, m)| (k, m.clone()))
            .collect();
        assert_eq!(
            marks_before, marks_after,
            "{label}: mark must survive refusal completely unchanged"
        );
    }
}

#[test]
fn refusal_crosses_hook_with_and_without_shared_edge() {
    // 1. Face grown into a nearby hook -> Crosses naming the grown face and the crossed hook face.
    let plate = placed_box(20., 20., 10., [0., 0., 0.]);
    let slot = placed_box(12., 7., 5., [4., -1., 6.]);
    let (with_slot, _) =
        edit_fork(&plate, |t| boolean(t, &slot, BooleanOp::Cut)).expect("slot cuts");
    let arm_out = placed_box(2., 3., 2., [9., -3., 2.]);
    let arm_up = placed_box(2., 2., 10., [9., -3., 2.]);
    let arm_in = placed_box(2., 6., 4., [9., -3., 8.]);
    let (p1, _) = edit_fork(&with_slot, |t| boolean(t, &arm_out, BooleanOp::Fuse)).expect("arm1");
    let (p2, _) = edit_fork(&p1, |t| boolean(t, &arm_up, BooleanOp::Fuse)).expect("arm2");
    let (with_hook, _) = edit_fork(&p2, |t| boolean(t, &arm_in, BooleanOp::Fuse)).expect("arm3");
    let slot_faces = faces_where(&with_hook, |p| {
        ((p.x - 4.).abs() < 0.01 && p.y < 6.1 && p.z > 5.9)
            || ((p.x - 16.).abs() < 0.01 && p.y < 6.1 && p.z > 5.9)
            || ((p.y - 6.).abs() < 0.01 && p.x > 3.9 && p.x < 16.1 && p.z > 5.9)
            || ((p.z - 6.).abs() < 0.01 && p.x > 3.9 && p.x < 16.1 && p.y < 6.1)
    });
    assert_eq!(slot_faces.len(), 4);
    let hook_front = faces_where(&with_hook, |p| p.y.abs() < 0.01);
    let hook_side_x11 = faces_where(&with_hook, |p| (p.x - 11.).abs() < 0.01);
    assert_eq!(hook_front.len(), 1);
    assert_eq!(hook_side_x11.len(), 1);
    let err = edit_fork(&with_hook, |t| remove_faces(t, &slot_faces))
        .expect_err("growing top into hook refuses");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::Crosses,
            faces: vec![hook_front[0], hook_side_x11[0]],
        }
    );

    // 2. Two faces that already share a kept edge and cross again away from that shared edge ->
    //    Crosses (tests `face_face_given` with `Known` stretches).
    let back_pillar = placed_box(2., 5., 3., [9., 7., 10.]);
    let top_span = placed_box(2., 13., 2., [9., -1., 11.]);
    let (p_back, _) =
        edit_fork(&with_hook, |t| boolean(t, &back_pillar, BooleanOp::Fuse)).expect("pillar");
    let (with_shared_hook, _) =
        edit_fork(&p_back, |t| boolean(t, &top_span, BooleanOp::Fuse)).expect("top span");
    let shared_slot_faces = faces_where(&with_shared_hook, |p| {
        ((p.x - 4.).abs() < 0.01 && p.y < 6.1 && p.z > 5.9 && p.z < 9.99)
            || ((p.x - 16.).abs() < 0.01 && p.y < 6.1 && p.z > 5.9 && p.z < 9.99)
            || ((p.y - 6.).abs() < 0.01 && p.x > 3.9 && p.x < 16.1 && p.z > 5.9 && p.z < 9.99)
            || ((p.z - 6.).abs() < 0.01 && p.x > 3.9 && p.x < 16.1 && p.y < 6.1)
    });
    assert_eq!(shared_slot_faces.len(), 4);
    let shared_front = faces_where(&with_shared_hook, |p| p.y.abs() < 0.01);
    let shared_side_x11 = faces_where(&with_shared_hook, |p| (p.x - 11.).abs() < 0.01);
    assert_eq!(shared_front.len(), 1);
    assert_eq!(shared_side_x11.len(), 1);
    let err = edit_fork(&with_shared_hook, |t| remove_faces(t, &shared_slot_faces))
        .expect_err("crossing away from shared edge refuses");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::Crosses,
            faces: vec![shared_front[0], shared_side_x11[0]],
        }
    );
}

#[test]
fn refusal_does_not_close_full_round_between_parallel_walls() {
    let mut stadium = Sketch::new(SketchSurface::XY);
    stadium.segment(Point2::new(0., 0.), Point2::new(14., 0.));
    stadium
        .arc(Point2::new(14., 3.), Point2::new(14., 0.), PI)
        .expect("right semicircle");
    stadium.segment(Point2::new(14., 6.), Point2::new(0., 6.));
    stadium
        .arc(Point2::new(0., 3.), Point2::new(0., 6.), PI)
        .expect("left semicircle");
    let stad_region = regions(&wires(&stadium, 1e-9).expect("stadium wires"))
        .into_iter()
        .next()
        .expect("stadium region");
    let (rib, _) = extrude(&stad_region, &Isometry3::IDENTITY, 8.).expect("rib extrudes");
    let full_round = faces_where(&rib, |p| p.x > 14.5);
    assert_eq!(full_round.len(), 1);
    let top_cap = faces_where(&rib, |p| (p.z - 8.).abs() < 0.01);
    let front_wall = faces_where(&rib, |p| p.y.abs() < 0.01);
    assert_eq!(top_cap.len(), 1);
    assert_eq!(front_wall.len(), 1);
    let err = edit_fork(&rib, |t| remove_faces(t, &full_round))
        .expect_err("full round between parallel walls does not close");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::DoesNotClose,
            faces: vec![top_cap[0], front_wall[0]],
        }
    );
}

#[test]
fn refusal_not_extended_loft_needing_extension() {
    let mut sq = Sketch::new(SketchSurface::XY);
    sq.polygon(&[
        Point2::new(-5., -5.),
        Point2::new(5., -5.),
        Point2::new(5., 5.),
        Point2::new(-5., 5.),
    ]);
    let sq_reg = regions(&wires(&sq, 1e-9).expect("sq wires"))
        .into_iter()
        .next()
        .expect("sq reg");
    let mut circ = Sketch::new(SketchSurface::XY);
    circ.circle(Point2::ZERO, 4.);
    let circ_reg = regions(&wires(&circ, 1e-9).expect("circ wires"))
        .into_iter()
        .next()
        .expect("circ reg");
    let (lofted, _) = loft(
        &[
            (&sq_reg, Isometry3::IDENTITY),
            (&circ_reg, Isometry3::translation(0., 0., 10.)),
        ],
        LoftMatching::Length,
    )
    .expect("loft builds");
    let loft_top = faces_where(&lofted, |p| (p.z - 10.).abs() < 0.01);
    assert_eq!(loft_top.len(), 1);
    let first_loft_side = lofted
        .faces()
        .filter(|&(f, _)| {
            matches!(
                lofted.face(f).expect("f").surface_local().as_geometry(),
                Surface::Loft(_)
            )
        })
        .map(|(f, _)| f)
        .min()
        .expect("loft side face");
    let err =
        edit_fork(&lofted, |t| remove_faces(t, &loft_top)).expect_err("loft neighbour refuses");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: vec![first_loft_side],
        }
    );
}

#[test]
fn refusal_tangent_plane_and_cylinder_neighbours() {
    let mut tan_sk = Sketch::new(SketchSurface::XY);
    tan_sk.segment(Point2::new(6., 0.), Point2::new(20., 0.));
    tan_sk.segment(Point2::new(20., 0.), Point2::new(20., 14.));
    tan_sk.segment(Point2::new(20., 14.), Point2::new(0., 14.));
    tan_sk.segment(Point2::new(0., 14.), Point2::new(0., 6.));
    tan_sk
        .arc(Point2::new(6., 6.), Point2::new(0., 6.), FRAC_PI_2)
        .expect("tangent arc");
    let tan_reg = regions(&wires(&tan_sk, 1e-9).expect("tan wires"))
        .into_iter()
        .next()
        .expect("tan reg");
    let (tan_base, _) = extrude(&tan_reg, &Isometry3::IDENTITY, 10.).expect("tan extrudes");
    let bevel_box = placed(
        &placed_box(12., 4., 14., [-6., -4., -2.]),
        &(Isometry3::translation(6., 0.25, 0.)
            * Isometry3::from_rotation(Rotation3::from_rotation_z(-0.15))),
    );
    let (with_bevel, bevel_rec) =
        edit_fork(&tan_base, |t| boolean(t, &bevel_box, BooleanOp::Cut)).expect("bevel cuts");
    let bevel_faces: Vec<FaceKey> = bevel_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(bevel_faces.len(), 1);
    let tan_plane = faces_where(&with_bevel, |p| p.y.abs() < 0.01);
    let tan_cyl: Vec<FaceKey> = with_bevel
        .faces()
        .filter(|&(f, _)| {
            matches!(
                with_bevel.face(f).expect("f").surface_local().as_geometry(),
                Surface::Cylinder(_)
            )
        })
        .map(|(f, _)| f)
        .collect();
    assert_eq!(tan_plane.len(), 1);
    assert_eq!(tan_cyl.len(), 1);
    let expected_tan_pair: BTreeSet<FaceKey> = BTreeSet::from([tan_plane[0], tan_cyl[0]]);
    let err = edit_fork(&with_bevel, |t| remove_faces(t, &bevel_faces))
        .expect_err("tangent plane and cylinder refuse");
    assert!(
        matches!(
            &err,
            OpError::RemoveFailed {
                reason: RemoveReason::Tangent,
                faces,
            } if faces.iter().copied().collect::<BTreeSet<_>>() == expected_tan_pair
        ),
        "expected Tangent naming {expected_tan_pair:?}, got {err:?}"
    );
}

#[test]
fn refusal_opposite_sense_coincident_neighbours() {
    // Z-step solid: left block z in [0, 10] (top at z = 10 facing +Z) + right block z in [10, 20]
    // (bottom at z = 10 facing -Z) + bridge z in [8, 12]; removing front face y = 0 exposes both
    // opposite-sense z = 10 faces in one opening.
    let z_left = placed_box(10., 10., 10., [0., 0., 0.]);
    let z_right = placed_box(10., 10., 10., [11., 0., 10.]);
    let z_bridge = placed_box(5., 10., 4., [8., 0., 8.]);
    let (z1, _) = edit_fork(&z_left, |t| boolean(t, &z_bridge, BooleanOp::Fuse)).expect("z1");
    let (z_step, _) = edit_fork(&z1, |t| boolean(t, &z_right, BooleanOp::Fuse)).expect("z_step");
    let z_front = faces_where(&z_step, |p| p.y.abs() < 0.01);
    assert_eq!(z_front.len(), 1);
    let z_opp: BTreeSet<FaceKey> = faces_where(&z_step, |p| (p.z - 10.).abs() < 0.01)
        .into_iter()
        .collect();
    assert_eq!(z_opp.len(), 2);
    let err = edit_fork(&z_step, |t| remove_faces(t, &z_front))
        .expect_err("opposite-sense coincident neighbours must refuse");
    assert!(
        matches!(
            &err,
            OpError::RemoveFailed {
                reason: RemoveReason::OppositeSense,
                faces,
            } if faces.iter().copied().collect::<BTreeSet<_>>() == z_opp
        ),
        "expected OppositeSense naming {z_opp:?}, got {err:?}"
    );
}

#[test]
fn refusal_ambiguous_equidistant_whole_loop_candidates() {
    // Lower hemisphere (R = 10 centred at origin) + flat ring at z = 0 (r in [6, 10]) + upper
    // cylinder (r = 6, z in [0, 10]): removing the flat ring leaves two equidistant intersection
    // circles of the sphere and cylinder at z = +8 and z = -8.
    let mut amb_sk = Sketch::new(SketchSurface::XY);
    amb_sk.segment(Point2::new(0., -10.), Point2::new(0., 10.));
    amb_sk.segment(Point2::new(0., 10.), Point2::new(6., 10.));
    amb_sk.segment(Point2::new(6., 10.), Point2::new(6., 0.));
    amb_sk.segment(Point2::new(6., 0.), Point2::new(10., 0.));
    amb_sk
        .arc(Point2::new(0., 0.), Point2::new(10., 0.), -FRAC_PI_2)
        .expect("hemisphere arc");
    let amb_reg = regions(&wires(&amb_sk, 1e-9).expect("amb wires"))
        .into_iter()
        .next()
        .expect("amb reg");
    let xz_plane = Isometry3::from_rotation(Rotation3::from_rotation_x(FRAC_PI_2));
    let axis_z = golf_ops::Axis {
        origin: Point2::ZERO,
        direction: Vector2::Y,
    };
    let (amb_part, _) = golf_ops::revolve(&amb_reg, &xz_plane, axis_z, core::f64::consts::TAU)
        .expect("ambiguous revolved part builds");
    let flat_ring = faces_where(&amb_part, |p| p.z.abs() < 0.01);
    assert_eq!(flat_ring.len(), 1);
    let amb_expected: BTreeSet<FaceKey> = amb_part
        .faces()
        .filter(|&(f, _)| {
            matches!(
                amb_part.face(f).expect("f").surface_local().as_geometry(),
                Surface::Sphere(_) | Surface::Cylinder(_)
            )
        })
        .map(|(f, _)| f)
        .collect();
    assert_eq!(amb_expected.len(), 2);
    let err = edit_fork(&amb_part, |t| remove_faces(t, &flat_ring))
        .expect_err("equidistant sphere-cylinder circles must refuse as Ambiguous");
    assert!(
        matches!(
            &err,
            OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces,
            } if faces.iter().copied().collect::<BTreeSet<_>>() == amb_expected
        ),
        "expected Ambiguous naming {amb_expected:?}, got {err:?}"
    );
}

#[test]
fn refusal_seam_unremovable_periodic_seam() {
    let (mut seam_part, _) = cylinder(5., 10.).expect("seam base cyl");
    let cyl_lateral = seam_part
        .faces()
        .find(|&(f, _)| {
            matches!(
                seam_part.face(f).expect("f").surface_local().as_geometry(),
                Surface::Cylinder(_)
            )
        })
        .expect("cyl lateral")
        .0;
    let cyl_top = faces_where(&seam_part, |p| (p.z - 10.).abs() < 0.01)[0];
    let top_edge = seam_part.face_record(cyl_top).expect("top").loops()[0][0].edge_key();
    let bot_face = faces_where(&seam_part, |p| p.z.abs() < 0.01)[0];
    let bot_edge = seam_part.face_record(bot_face).expect("bot").loops()[0][0].edge_key();
    let v_top = seam_part.edge_record(top_edge).expect("te").ends()[0];
    let v_bot = seam_part.edge_record(bot_edge).expect("be").ends()[0];
    let p_top = seam_part.vertex(v_top).expect("vt").point_local();
    let p_bot = seam_part.vertex(v_bot).expect("vb").point_local();
    let (seam_line, seam_iso) = Line::between(&p_bot, &p_top).expect("seam line");
    let seam_len = seam_line.length();
    let (ret_line, ret_iso) = Line::between(&p_top, &p_bot).expect("return line");
    let ret_len = ret_line.length();
    let seam_rep = seam_part
        .edit_with_report(|op| {
            let mut batch = op.batch()?;
            let c_seam = batch.add_free_curve(std::sync::Arc::new(Curve::Line(seam_line)))?;
            let c_ret1 = batch.add_free_curve(std::sync::Arc::new(Curve::Line(ret_line)))?;
            let c_ret2 = batch.add_free_curve(std::sync::Arc::new(Curve::Line(ret_line)))?;
            let vb = batch.vertex(v_bot)?;
            let vt = batch.vertex(v_top)?;
            let seam_e = batch.add_edge(
                c_seam,
                Rigid::new(seam_iso)?,
                (Umm(0.), Umm(seam_len)),
                [vb, vt],
                TEST_ENTITY_TOL,
            )?;
            let ret1 = batch.add_edge(
                c_ret1,
                Rigid::new(ret_iso)?,
                (Umm(0.), Umm(ret_len)),
                [vt, vb],
                TEST_ENTITY_TOL,
            )?;
            let ret2 = batch.add_edge(
                c_ret2,
                Rigid::new(ret_iso)?,
                (Umm(0.), Umm(ret_len)),
                [vt, vb],
                TEST_ENTITY_TOL,
            )?;
            let te_ref = batch.edge(top_edge)?;
            let lat_ref = batch.face(cyl_lateral)?;
            batch.set_face_loops(
                lat_ref,
                vec![vec![
                    golf_core::part::Coedge::new(seam_e, false),
                    golf_core::part::Coedge::new(te_ref, true),
                    golf_core::part::Coedge::new(ret1, false),
                    golf_core::part::Coedge::new(seam_e, false),
                    golf_core::part::Coedge::new(ret2, false),
                ]],
            )?;
            batch.materialize()?;
            Ok::<_, OpError>(())
        })
        .expect("seamed test part edits");
    let cyl_top_after = seam_rep.revisions.face(cyl_top).expect("rev").expect("top");
    let cyl_lat_after = seam_rep
        .revisions
        .face(cyl_lateral)
        .expect("rev")
        .expect("lat");
    let err = edit_fork(&seam_part, |t| remove_faces(t, &[cyl_top_after]))
        .expect_err("unremovable seam must refuse as Seam");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::Seam,
            faces: vec![cyl_lat_after],
        }
    );
}

#[test]
fn refusal_mixed_valid_and_invalid_openings_leaves_part_unchanged() {
    let plate_h = placed_box(20., 20., 10., [-10., -10., -5.]);
    let hole = centred_cylinder(3., 20.);
    let (mut with_h, _) = edit_fork(&plate_h, |t| boolean(t, &hole, BooleanOp::Cut)).expect("hole");
    let before_snapshot = with_h.fork().expect("snapshot").0;
    let mut mixed = faces_where(&with_h, |p| {
        p.x.abs() < 5. && p.y.abs() < 5. && p.z.abs() < 4.99
    });
    let outer_side = faces_where(&with_h, |p| p.x > 9.99);
    assert_eq!(outer_side.len(), 1);
    let top_face = faces_where(&with_h, |p| p.z > 4.99);
    let front_face = faces_where(&with_h, |p| p.y < -9.99);
    assert_eq!(top_face.len(), 1);
    assert_eq!(front_face.len(), 1);
    mixed.extend(outer_side);
    let err = remove_faces(&mut with_h, &mixed).expect_err("mixed call refuses");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::DoesNotClose,
            faces: vec![top_face[0], front_face[0]],
        }
    );
    assert_part_unchanged(&with_h, &before_snapshot, "rollback unchanged");
}

#[test]
fn removing_hole_across_box_edge_breaking_into_step_face() {
    let base = placed_box(20., 20., 10., [0., 0., 0.]);
    let step = placed_box(10., 18., 5., [10., 2., 10.]);
    let (stepped, _) =
        edit_fork(&base, |t| boolean(t, &step, BooleanOp::Fuse)).expect("stepped block fuses");
    let hole = moved(&centred_cylinder(4., 12.), 10., 0., 10.);
    let (with_hole, _) =
        edit_fork(&stepped, |t| boolean(t, &hole, BooleanOp::Cut)).expect("cut step hole");
    let hole_faces: Vec<FaceKey> = with_hole
        .faces()
        .filter(|&(f, _)| {
            let face = with_hole.face(f).expect("f");
            match face.surface_local().as_geometry() {
                Surface::Cylinder(_) => true,
                Surface::Plane(_) => face
                    .point_inside()
                    .expect("inside")
                    .is_some_and(|(_, p)| (p.raw().z - 4.).abs() < 0.01),
                _ => false,
            }
        })
        .map(|(f, _)| f)
        .collect();
    assert_eq!(hole_faces.len(), 2);
    let (restored, _) = edit_fork(&with_hole, |t| remove_faces(t, &hole_faces))
        .expect("hole breaking into step face removed");
    assert_matches_part(&restored, &stepped, RECORD_TOL, "hole into step face");
}

fn read_step(text: &str) -> Part {
    let read = golf_step_io::read(text.as_bytes(), &Default::default()).expect("STEP reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    entry.fork().expect("independent STEP part").0
}

/// Plate `[-10, 10] x [-10, 10] x [0, 10]` with a through-bore (`r = 3, z in [0, 7]`) split into
/// two half cylinders whose reference directions are 180 degrees apart (`+X` and `-X`), plus a
/// counterbore (`r = 5, z in [7, 10]`) and horizontal shelf (`z = 7`).
const SPLIT_BORE_COUNTERBORE: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=DIRECTION('',(0.,0.,1.));
#2=DIRECTION('',(1.,0.,0.));
#3=DIRECTION('',(-1.,0.,0.));
#4=DIRECTION('',(0.,1.,0.));
#5=DIRECTION('',(0.,-1.,0.));
#6=CARTESIAN_POINT('',(0.,0.,0.));
#7=CARTESIAN_POINT('',(0.,0.,7.));
#8=CARTESIAN_POINT('',(0.,0.,10.));
#9=AXIS2_PLACEMENT_3D('',#6,#1,#2);
#10=AXIS2_PLACEMENT_3D('',#6,#1,#3);
#11=AXIS2_PLACEMENT_3D('',#7,#1,#2);
#12=AXIS2_PLACEMENT_3D('',#8,#1,#2);
#13=VECTOR('',#1,1.);
#14=VECTOR('',#2,1.);
#15=VECTOR('',#4,1.);
#20=CARTESIAN_POINT('',(-10.,-10.,0.));
#21=CARTESIAN_POINT('',(10.,-10.,0.));
#22=CARTESIAN_POINT('',(10.,10.,0.));
#23=CARTESIAN_POINT('',(-10.,10.,0.));
#24=CARTESIAN_POINT('',(-10.,-10.,10.));
#25=CARTESIAN_POINT('',(10.,-10.,10.));
#26=CARTESIAN_POINT('',(10.,10.,10.));
#27=CARTESIAN_POINT('',(-10.,10.,10.));
#28=VERTEX_POINT('',#20);
#29=VERTEX_POINT('',#21);
#30=VERTEX_POINT('',#22);
#31=VERTEX_POINT('',#23);
#32=VERTEX_POINT('',#24);
#33=VERTEX_POINT('',#25);
#34=VERTEX_POINT('',#26);
#35=VERTEX_POINT('',#27);
#40=LINE('',#20,#14);
#41=LINE('',#21,#15);
#42=LINE('',#23,#14);
#43=LINE('',#20,#15);
#44=LINE('',#24,#14);
#45=LINE('',#25,#15);
#46=LINE('',#27,#14);
#47=LINE('',#24,#15);
#48=LINE('',#20,#13);
#49=LINE('',#21,#13);
#50=LINE('',#22,#13);
#51=LINE('',#23,#13);
#60=EDGE_CURVE('',#28,#29,#40,.T.);
#61=EDGE_CURVE('',#29,#30,#41,.T.);
#62=EDGE_CURVE('',#31,#30,#42,.T.);
#63=EDGE_CURVE('',#28,#31,#43,.T.);
#64=EDGE_CURVE('',#32,#33,#44,.T.);
#65=EDGE_CURVE('',#33,#34,#45,.T.);
#66=EDGE_CURVE('',#35,#34,#46,.T.);
#67=EDGE_CURVE('',#32,#35,#47,.T.);
#68=EDGE_CURVE('',#28,#32,#48,.T.);
#69=EDGE_CURVE('',#29,#33,#49,.T.);
#70=EDGE_CURVE('',#30,#34,#50,.T.);
#71=EDGE_CURVE('',#31,#35,#51,.T.);
#80=CARTESIAN_POINT('',(3.,0.,0.));
#81=CARTESIAN_POINT('',(-3.,0.,0.));
#82=CARTESIAN_POINT('',(3.,0.,7.));
#83=CARTESIAN_POINT('',(-3.,0.,7.));
#84=CARTESIAN_POINT('',(5.,0.,7.));
#85=CARTESIAN_POINT('',(5.,0.,10.));
#86=VERTEX_POINT('',#80);
#87=VERTEX_POINT('',#81);
#88=VERTEX_POINT('',#82);
#89=VERTEX_POINT('',#83);
#90=VERTEX_POINT('',#84);
#91=VERTEX_POINT('',#85);
#92=CIRCLE('',#9,3.);
#93=CIRCLE('',#11,3.);
#94=CIRCLE('',#11,5.);
#95=CIRCLE('',#12,5.);
#96=LINE('',#80,#13);
#97=LINE('',#81,#13);
#98=LINE('',#84,#13);
#100=EDGE_CURVE('',#86,#87,#92,.T.);
#101=EDGE_CURVE('',#87,#86,#92,.T.);
#102=EDGE_CURVE('',#88,#89,#93,.T.);
#103=EDGE_CURVE('',#89,#88,#93,.T.);
#104=EDGE_CURVE('',#86,#88,#96,.T.);
#105=EDGE_CURVE('',#87,#89,#97,.T.);
#106=EDGE_CURVE('',#90,#90,#94,.T.);
#107=EDGE_CURVE('',#91,#91,#95,.T.);
#108=EDGE_CURVE('',#90,#91,#98,.T.);
#110=AXIS2_PLACEMENT_3D('',#20,#5,#2);
#111=AXIS2_PLACEMENT_3D('',#21,#2,#4);
#112=AXIS2_PLACEMENT_3D('',#22,#4,#3);
#113=AXIS2_PLACEMENT_3D('',#23,#3,#5);
#114=PLANE('',#110);
#115=PLANE('',#111);
#116=PLANE('',#112);
#117=PLANE('',#113);
#118=PLANE('',#9);
#119=PLANE('',#11);
#120=PLANE('',#12);
#121=CYLINDRICAL_SURFACE('',#9,3.);
#122=CYLINDRICAL_SURFACE('',#10,3.);
#123=CYLINDRICAL_SURFACE('',#11,5.);
#130=ORIENTED_EDGE('',*,*,#60,.T.);
#131=ORIENTED_EDGE('',*,*,#69,.T.);
#132=ORIENTED_EDGE('',*,*,#64,.F.);
#133=ORIENTED_EDGE('',*,*,#68,.F.);
#134=EDGE_LOOP('',(#130,#131,#132,#133));
#135=FACE_OUTER_BOUND('',#134,.T.);
#136=ADVANCED_FACE('',(#135),#114,.T.);
#140=ORIENTED_EDGE('',*,*,#61,.T.);
#141=ORIENTED_EDGE('',*,*,#70,.T.);
#142=ORIENTED_EDGE('',*,*,#65,.F.);
#143=ORIENTED_EDGE('',*,*,#69,.F.);
#144=EDGE_LOOP('',(#140,#141,#142,#143));
#145=FACE_OUTER_BOUND('',#144,.T.);
#146=ADVANCED_FACE('',(#145),#115,.T.);
#150=ORIENTED_EDGE('',*,*,#62,.F.);
#151=ORIENTED_EDGE('',*,*,#71,.T.);
#152=ORIENTED_EDGE('',*,*,#66,.T.);
#153=ORIENTED_EDGE('',*,*,#70,.F.);
#154=EDGE_LOOP('',(#150,#151,#152,#153));
#155=FACE_OUTER_BOUND('',#154,.T.);
#156=ADVANCED_FACE('',(#155),#116,.T.);
#160=ORIENTED_EDGE('',*,*,#63,.F.);
#161=ORIENTED_EDGE('',*,*,#68,.T.);
#162=ORIENTED_EDGE('',*,*,#67,.T.);
#163=ORIENTED_EDGE('',*,*,#71,.F.);
#164=EDGE_LOOP('',(#160,#161,#162,#163));
#165=FACE_OUTER_BOUND('',#164,.T.);
#166=ADVANCED_FACE('',(#165),#117,.T.);
#170=ORIENTED_EDGE('',*,*,#63,.T.);
#171=ORIENTED_EDGE('',*,*,#62,.T.);
#172=ORIENTED_EDGE('',*,*,#61,.F.);
#173=ORIENTED_EDGE('',*,*,#60,.F.);
#174=EDGE_LOOP('',(#170,#171,#172,#173));
#175=FACE_OUTER_BOUND('',#174,.T.);
#176=ORIENTED_EDGE('',*,*,#100,.T.);
#177=ORIENTED_EDGE('',*,*,#101,.T.);
#178=EDGE_LOOP('',(#176,#177));
#179=FACE_BOUND('',#178,.T.);
#180=ADVANCED_FACE('',(#175,#179),#118,.F.);
#190=ORIENTED_EDGE('',*,*,#64,.T.);
#191=ORIENTED_EDGE('',*,*,#65,.T.);
#192=ORIENTED_EDGE('',*,*,#66,.F.);
#193=ORIENTED_EDGE('',*,*,#67,.F.);
#194=EDGE_LOOP('',(#190,#191,#192,#193));
#195=FACE_OUTER_BOUND('',#194,.T.);
#196=ORIENTED_EDGE('',*,*,#107,.F.);
#197=EDGE_LOOP('',(#196));
#198=FACE_BOUND('',#197,.T.);
#199=ADVANCED_FACE('',(#195,#198),#120,.T.);
#200=ORIENTED_EDGE('',*,*,#100,.F.);
#201=ORIENTED_EDGE('',*,*,#104,.T.);
#202=ORIENTED_EDGE('',*,*,#102,.T.);
#203=ORIENTED_EDGE('',*,*,#105,.F.);
#204=EDGE_LOOP('',(#200,#201,#202,#203));
#205=FACE_OUTER_BOUND('',#204,.T.);
#206=ADVANCED_FACE('',(#205),#121,.F.);
#210=ORIENTED_EDGE('',*,*,#101,.F.);
#211=ORIENTED_EDGE('',*,*,#105,.T.);
#212=ORIENTED_EDGE('',*,*,#103,.T.);
#213=ORIENTED_EDGE('',*,*,#104,.F.);
#214=EDGE_LOOP('',(#210,#211,#212,#213));
#215=FACE_OUTER_BOUND('',#214,.T.);
#216=ADVANCED_FACE('',(#215),#122,.F.);
#220=ORIENTED_EDGE('',*,*,#106,.T.);
#221=EDGE_LOOP('',(#220));
#222=FACE_OUTER_BOUND('',#221,.T.);
#223=ORIENTED_EDGE('',*,*,#102,.F.);
#224=ORIENTED_EDGE('',*,*,#103,.F.);
#225=EDGE_LOOP('',(#223,#224));
#226=FACE_BOUND('',#225,.T.);
#227=ADVANCED_FACE('',(#222,#226),#119,.T.);
#230=ORIENTED_EDGE('',*,*,#106,.F.);
#231=ORIENTED_EDGE('',*,*,#108,.T.);
#232=ORIENTED_EDGE('',*,*,#107,.T.);
#233=ORIENTED_EDGE('',*,*,#108,.F.);
#234=EDGE_LOOP('',(#230,#231,#232,#233));
#235=FACE_OUTER_BOUND('',#234,.T.);
#236=ADVANCED_FACE('',(#235),#123,.F.);
#240=CLOSED_SHELL('',(#136,#146,#156,#166,#180,#199,#206,#216,#227,#236));
#241=MANIFOLD_SOLID_BREP('',#240);
#242=AXIS2_PLACEMENT_3D('',#6,$,$);
#243=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#244=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#243))REPRESENTATION_CONTEXT('',''));
#245=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#242,#241),#244);
ENDSEC;
END-ISO-10303-21;";

/// Same plate and counterbore as [`SPLIT_BORE_COUNTERBORE`], except the through-bore is one
/// seamed cylinder with a seam edge along `(-3, 0, z)`.
const SEAMED_BORE_COUNTERBORE: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=DIRECTION('',(0.,0.,1.));
#2=DIRECTION('',(1.,0.,0.));
#3=DIRECTION('',(-1.,0.,0.));
#4=DIRECTION('',(0.,1.,0.));
#5=DIRECTION('',(0.,-1.,0.));
#6=CARTESIAN_POINT('',(0.,0.,0.));
#7=CARTESIAN_POINT('',(0.,0.,7.));
#8=CARTESIAN_POINT('',(0.,0.,10.));
#9=AXIS2_PLACEMENT_3D('',#6,#1,#2);
#11=AXIS2_PLACEMENT_3D('',#7,#1,#2);
#12=AXIS2_PLACEMENT_3D('',#8,#1,#2);
#13=VECTOR('',#1,1.);
#14=VECTOR('',#2,1.);
#15=VECTOR('',#4,1.);
#20=CARTESIAN_POINT('',(-10.,-10.,0.));
#21=CARTESIAN_POINT('',(10.,-10.,0.));
#22=CARTESIAN_POINT('',(10.,10.,0.));
#23=CARTESIAN_POINT('',(-10.,10.,0.));
#24=CARTESIAN_POINT('',(-10.,-10.,10.));
#25=CARTESIAN_POINT('',(10.,-10.,10.));
#26=CARTESIAN_POINT('',(10.,10.,10.));
#27=CARTESIAN_POINT('',(-10.,10.,10.));
#28=VERTEX_POINT('',#20);
#29=VERTEX_POINT('',#21);
#30=VERTEX_POINT('',#22);
#31=VERTEX_POINT('',#23);
#32=VERTEX_POINT('',#24);
#33=VERTEX_POINT('',#25);
#34=VERTEX_POINT('',#26);
#35=VERTEX_POINT('',#27);
#40=LINE('',#20,#14);
#41=LINE('',#21,#15);
#42=LINE('',#23,#14);
#43=LINE('',#20,#15);
#44=LINE('',#24,#14);
#45=LINE('',#25,#15);
#46=LINE('',#27,#14);
#47=LINE('',#24,#15);
#48=LINE('',#20,#13);
#49=LINE('',#21,#13);
#50=LINE('',#22,#13);
#51=LINE('',#23,#13);
#60=EDGE_CURVE('',#28,#29,#40,.T.);
#61=EDGE_CURVE('',#29,#30,#41,.T.);
#62=EDGE_CURVE('',#31,#30,#42,.T.);
#63=EDGE_CURVE('',#28,#31,#43,.T.);
#64=EDGE_CURVE('',#32,#33,#44,.T.);
#65=EDGE_CURVE('',#33,#34,#45,.T.);
#66=EDGE_CURVE('',#35,#34,#46,.T.);
#67=EDGE_CURVE('',#32,#35,#47,.T.);
#68=EDGE_CURVE('',#28,#32,#48,.T.);
#69=EDGE_CURVE('',#29,#33,#49,.T.);
#70=EDGE_CURVE('',#30,#34,#50,.T.);
#71=EDGE_CURVE('',#31,#35,#51,.T.);
#81=CARTESIAN_POINT('',(-3.,0.,0.));
#83=CARTESIAN_POINT('',(-3.,0.,7.));
#84=CARTESIAN_POINT('',(5.,0.,7.));
#85=CARTESIAN_POINT('',(5.,0.,10.));
#87=VERTEX_POINT('',#81);
#89=VERTEX_POINT('',#83);
#90=VERTEX_POINT('',#84);
#91=VERTEX_POINT('',#85);
#92=CIRCLE('',#9,3.);
#93=CIRCLE('',#11,3.);
#94=CIRCLE('',#11,5.);
#95=CIRCLE('',#12,5.);
#97=LINE('',#81,#13);
#98=LINE('',#84,#13);
#100=EDGE_CURVE('',#87,#87,#92,.T.);
#102=EDGE_CURVE('',#89,#89,#93,.T.);
#105=EDGE_CURVE('',#87,#89,#97,.T.);
#106=EDGE_CURVE('',#90,#90,#94,.T.);
#107=EDGE_CURVE('',#91,#91,#95,.T.);
#108=EDGE_CURVE('',#90,#91,#98,.T.);
#110=AXIS2_PLACEMENT_3D('',#20,#5,#2);
#111=AXIS2_PLACEMENT_3D('',#21,#2,#4);
#112=AXIS2_PLACEMENT_3D('',#22,#4,#3);
#113=AXIS2_PLACEMENT_3D('',#23,#3,#5);
#114=PLANE('',#110);
#115=PLANE('',#111);
#116=PLANE('',#112);
#117=PLANE('',#113);
#118=PLANE('',#9);
#119=PLANE('',#11);
#120=PLANE('',#12);
#121=CYLINDRICAL_SURFACE('',#9,3.);
#123=CYLINDRICAL_SURFACE('',#11,5.);
#130=ORIENTED_EDGE('',*,*,#60,.T.);
#131=ORIENTED_EDGE('',*,*,#69,.T.);
#132=ORIENTED_EDGE('',*,*,#64,.F.);
#133=ORIENTED_EDGE('',*,*,#68,.F.);
#134=EDGE_LOOP('',(#130,#131,#132,#133));
#135=FACE_OUTER_BOUND('',#134,.T.);
#136=ADVANCED_FACE('',(#135),#114,.T.);
#140=ORIENTED_EDGE('',*,*,#61,.T.);
#141=ORIENTED_EDGE('',*,*,#70,.T.);
#142=ORIENTED_EDGE('',*,*,#65,.F.);
#143=ORIENTED_EDGE('',*,*,#69,.F.);
#144=EDGE_LOOP('',(#140,#141,#142,#143));
#145=FACE_OUTER_BOUND('',#144,.T.);
#146=ADVANCED_FACE('',(#145),#115,.T.);
#150=ORIENTED_EDGE('',*,*,#62,.F.);
#151=ORIENTED_EDGE('',*,*,#71,.T.);
#152=ORIENTED_EDGE('',*,*,#66,.T.);
#153=ORIENTED_EDGE('',*,*,#70,.F.);
#154=EDGE_LOOP('',(#150,#151,#152,#153));
#155=FACE_OUTER_BOUND('',#154,.T.);
#156=ADVANCED_FACE('',(#155),#116,.T.);
#160=ORIENTED_EDGE('',*,*,#63,.F.);
#161=ORIENTED_EDGE('',*,*,#68,.T.);
#162=ORIENTED_EDGE('',*,*,#67,.T.);
#163=ORIENTED_EDGE('',*,*,#71,.F.);
#164=EDGE_LOOP('',(#160,#161,#162,#163));
#165=FACE_OUTER_BOUND('',#164,.T.);
#166=ADVANCED_FACE('',(#165),#117,.T.);
#170=ORIENTED_EDGE('',*,*,#63,.T.);
#171=ORIENTED_EDGE('',*,*,#62,.T.);
#172=ORIENTED_EDGE('',*,*,#61,.F.);
#173=ORIENTED_EDGE('',*,*,#60,.F.);
#174=EDGE_LOOP('',(#170,#171,#172,#173));
#175=FACE_OUTER_BOUND('',#174,.T.);
#176=ORIENTED_EDGE('',*,*,#100,.T.);
#178=EDGE_LOOP('',(#176));
#179=FACE_BOUND('',#178,.T.);
#180=ADVANCED_FACE('',(#175,#179),#118,.F.);
#190=ORIENTED_EDGE('',*,*,#64,.T.);
#191=ORIENTED_EDGE('',*,*,#65,.T.);
#192=ORIENTED_EDGE('',*,*,#66,.F.);
#193=ORIENTED_EDGE('',*,*,#67,.F.);
#194=EDGE_LOOP('',(#190,#191,#192,#193));
#195=FACE_OUTER_BOUND('',#194,.T.);
#196=ORIENTED_EDGE('',*,*,#107,.F.);
#197=EDGE_LOOP('',(#196));
#198=FACE_BOUND('',#197,.T.);
#199=ADVANCED_FACE('',(#195,#198),#120,.T.);
#200=ORIENTED_EDGE('',*,*,#100,.F.);
#201=ORIENTED_EDGE('',*,*,#105,.T.);
#202=ORIENTED_EDGE('',*,*,#102,.T.);
#203=ORIENTED_EDGE('',*,*,#105,.F.);
#204=EDGE_LOOP('',(#200,#201,#202,#203));
#205=FACE_OUTER_BOUND('',#204,.T.);
#206=ADVANCED_FACE('',(#205),#121,.F.);
#220=ORIENTED_EDGE('',*,*,#106,.T.);
#221=EDGE_LOOP('',(#220));
#222=FACE_OUTER_BOUND('',#221,.T.);
#223=ORIENTED_EDGE('',*,*,#102,.F.);
#225=EDGE_LOOP('',(#223));
#226=FACE_BOUND('',#225,.T.);
#227=ADVANCED_FACE('',(#222,#226),#119,.T.);
#230=ORIENTED_EDGE('',*,*,#106,.F.);
#231=ORIENTED_EDGE('',*,*,#108,.T.);
#232=ORIENTED_EDGE('',*,*,#107,.T.);
#233=ORIENTED_EDGE('',*,*,#108,.F.);
#234=EDGE_LOOP('',(#230,#231,#232,#233));
#235=FACE_OUTER_BOUND('',#234,.T.);
#236=ADVANCED_FACE('',(#235),#123,.F.);
#240=CLOSED_SHELL('',(#136,#146,#156,#166,#180,#199,#206,#227,#236));
#241=MANIFOLD_SOLID_BREP('',#240);
#242=AXIS2_PLACEMENT_3D('',#6,$,$);
#243=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#244=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#243))REPRESENTATION_CONTEXT('',''));
#245=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#242,#241),#244);
ENDSEC;
END-ISO-10303-21;";

#[test]
fn removing_counterbore_from_split_and_seamed_step_cylinders() {
    let plate = placed_box(20., 20., 10., [-10., -10., 0.]);
    let bore = moved(&centred_cylinder(3., 20.), 0., 0., 5.);
    let (expected, _) =
        edit_fork(&plate, |t| boolean(t, &bore, BooleanOp::Cut)).expect("expected hollow plate");

    // 1. Split cylinder (two halves with 180-degree shifted reference directions).
    let split = read_step(SPLIT_BORE_COUNTERBORE);
    assert!(split.validate().is_empty(), "split fixture valid");
    let bore_halves: Vec<FaceKey> = split
        .faces()
        .filter(|&(f, _)| {
            matches!(
                split.face(f).expect("f").surface_local().as_geometry(),
                Surface::Cylinder(c) if (c.radius() - 3.).abs() < 0.01
            )
        })
        .map(|(f, _)| f)
        .collect();
    assert_eq!(bore_halves.len(), 2);
    assert_ne!(
        split.face(bore_halves[0]).expect("h0").surface_key(),
        split.face(bore_halves[1]).expect("h1").surface_key()
    );
    let bottom_face = faces_where(&split, |p| p.z.abs() < 0.01);
    assert_eq!(bottom_face.len(), 1);
    let bottom_key = bottom_face[0];
    let cbore = faces_where(&split, |p| {
        let r = (p.x * p.x + p.y * p.y).sqrt();
        ((r - 5.).abs() < 0.1 && p.z > 7. && p.z < 10.) || ((p.z - 7.).abs() < 0.01 && r < 5.5)
    });
    assert_eq!(cbore.len(), 2);
    let (restored_split, rec) =
        edit_fork(&split, |t| remove_faces(t, &cbore)).expect("split counterbore removed");
    assert_matches_part(
        &restored_split,
        &expected,
        RECORD_TOL,
        "split bore counterbore",
    );
    let bottom_after = rec
        .revisions
        .face(bottom_key)
        .expect("revisions")
        .expect("bottom face survives");
    assert!(
        rec.changed.contains(&Entity::Face(bottom_after)),
        "bottom face should be listed as changed after joining far arcs"
    );
    assert!(
        restored_split.face_record(bottom_after).is_ok(),
        "bottom face survives with its revised key"
    );
    let low_bore = bore_halves[0].min(bore_halves[1]);
    let high_bore = bore_halves[0].max(bore_halves[1]);
    let low_bore_after = rec
        .revisions
        .face(low_bore)
        .expect("revisions")
        .expect("lower bore half survives");
    assert!(restored_split.face_record(low_bore_after).is_ok());
    assert!(rec.removed.contains(&Entity::Face(high_bore)));

    // 2. Seamed cylinder from STEP.
    let seamed = read_step(SEAMED_BORE_COUNTERBORE);
    assert!(seamed.validate().is_empty(), "seamed fixture valid");
    let cbore_s = faces_where(&seamed, |p| {
        let r = (p.x * p.x + p.y * p.y).sqrt();
        ((r - 5.).abs() < 0.1 && p.z > 7. && p.z < 10.) || ((p.z - 7.).abs() < 0.01 && r < 5.5)
    });
    assert_eq!(cbore_s.len(), 2);
    let (restored_seamed, _) =
        edit_fork(&seamed, |t| remove_faces(t, &cbore_s)).expect("seamed counterbore removed");
    assert_matches_part(
        &restored_seamed,
        &expected,
        RECORD_TOL,
        "seamed bore counterbore",
    );
}

#[test]
fn removing_bevel_on_nurbs_extrusion_extends_surface_with_shift_and_keeps_inner_loop() {
    let knots =
        KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false).expect("cubic knots");
    let spline = Spline::new(
        knots,
        vec![
            Vector2::new(4., 0.),
            Vector2::new(9., -2.5),
            Vector2::new(15., -2.5),
            Vector2::new(20., 0.),
        ],
        None,
    )
    .expect("cubic spline builds");
    let mut sk = Sketch::new(SketchSurface::XY);
    sk.add(SketchEntity::Spline(spline));
    sk.segment(Point2::new(20., 0.), Point2::new(20., 12.));
    sk.segment(Point2::new(20., 12.), Point2::new(0., 12.));
    sk.segment(Point2::new(0., 12.), Point2::new(0., 4.));
    sk.segment(Point2::new(0., 4.), Point2::new(4., 0.));
    let reg = regions(&wires(&sk, 1e-9).expect("nurbs wires"))
        .into_iter()
        .next()
        .expect("nurbs region");
    let (bevelled, _) = extrude(&reg, &Isometry3::IDENTITY, 10.).expect("nurbs extrudes");

    // Cut a small through-hole along Y through the curved NURBS front face so it has a kept inner
    // loop.
    let (cyl_raw, _) = cylinder(1.5, 24.).expect("hole cyl");
    let hole = placed(
        &cyl_raw,
        &(Isometry3::translation(12., -6., 5.)
            * Isometry3::from_rotation(Rotation3::from_rotation_x(-FRAC_PI_2))),
    );
    let (with_hole, _) =
        edit_fork(&bevelled, |t| boolean(t, &hole, BooleanOp::Cut)).expect("cut kept inner hole");

    // Identify the NURBS/extrusion front face and the bevel face (from (0, 4) to (4, 0)).
    let nurbs_face = with_hole
        .faces()
        .find(|&(f, _)| {
            matches!(
                with_hole.face(f).expect("f").surface_local().as_geometry(),
                Surface::Extrusion(_) | Surface::Nurbs(_)
            )
        })
        .expect("nurbs face exists")
        .0;
    let old_surface = with_hole
        .face(nurbs_face)
        .expect("nf")
        .surface_local()
        .retained();
    let bevel_faces = faces_where(&with_hole, |p| {
        p.x > 0.1 && p.x < 3.9 && p.y > 0.1 && p.y < 3.9 && p.z > 0.1 && p.z < 9.9
    });
    assert_eq!(bevel_faces.len(), 1);

    let (restored, nurbs_rec) = edit_fork(&with_hole, |t| remove_faces(t, &bevel_faces))
        .expect("bevel on NURBS extrusion removed");
    assert_edges_and_pcurves_consistent(&restored, FIT_TOL, "extended NURBS extrusion");

    let new_nurbs_key = nurbs_rec
        .revisions
        .face(nurbs_face)
        .expect("revisions")
        .expect("nurbs face survives");
    let new_face = restored.face(new_nurbs_key).expect("nurbs face exists");
    assert_eq!(
        new_face.loops().len(),
        2,
        "kept inner hole loop must survive NURBS extension"
    );
    let new_surf = new_face.surface_local();
    let (old_u_span, new_u_span) = match (old_surface.as_geometry(), new_surf.as_geometry()) {
        (Surface::Extrusion(old_ext), Surface::Extrusion(new_ext)) => (
            old_ext.profile().expect("old profile").0.span(),
            new_ext.profile().expect("new profile").0.span(),
        ),
        (Surface::Nurbs(old_n), Surface::Nurbs(new_n)) => {
            let (o0, o1) = old_n.spline().domain();
            let (n0, n1) = new_n.spline().domain();
            (o1.x - o0.x, n1.x - n0.x)
        }
        (old_s, new_s) => panic!(
            "expected extended NURBS/Extrusion surface, got {} -> {}",
            surface_kind_tag(old_s),
            surface_kind_tag(new_s)
        ),
    };
    assert!(
        new_u_span > old_u_span + MIN_SPAN_GROWTH,
        "extended NURBS u span ({new_u_span}) should grow past old span ({old_u_span})"
    );
    let probe_u = 0.5 * old_u_span;
    let probe_old = old_surface.point(UVmm::new(probe_u, 5.));
    let probe_new = new_surf.project(&probe_old, None).expect("project probe");
    let shift_u = probe_new.0.x - probe_u;
    let shift_v = probe_new.0.y - 5.;
    assert!(
        shift_u > MIN_U_SHIFT,
        "expected positive parameter shift in u, got shift_u={shift_u}"
    );
    let expected_shift_u = 0.5 * (new_u_span - old_u_span);
    assert!(
        (shift_u - expected_shift_u).abs() <= EXTEND_DRIFT_TOL,
        "symmetric NURBS extension shift_u ({shift_u}) should equal half the span growth ({expected_shift_u})"
    );
    assert!(
        shift_v.abs() <= EXTEND_DRIFT_TOL,
        "extrusion v parameter must not shift, got shift_v={shift_v}"
    );
    for iu in 0..=8 {
        let u = old_u_span * iu as f64 / 8.;
        for iv in 0..=4 {
            let v = 10. * iv as f64 / 4.;
            let p_old = old_surface.point(UVmm::new(u, v));
            let p_new = new_surf.point(UVmm::new(u + shift_u, v + shift_v));
            assert!(
                (p_old - p_new).length() <= EXTEND_DRIFT_TOL,
                "extended surface drifted from old surface at ({u}, {v}): {}",
                (p_old - p_new).length()
            );
        }
    }
    // Check residuals along every boundary edge of the extended NURBS face (including new edges).
    for c in new_face.loops().iter().flatten() {
        let ek = c.edge_key();
        let erec = restored.edge_record(ek).expect("edge");
        let (u0, u1) = erec.range();
        let curve = erec.curve_local();
        for k in 0..=8 {
            let u = u0.0 + (u1.0 - u0.0) * k as f64 / 8.;
            let p = curve.point(Umm(u));
            let uv = new_surf.project(&p, None).expect("project boundary");
            assert!(
                (new_surf.point(uv) - p).length() <= FIT_TOL,
                "NURBS boundary edge {ek:?} drifted off extended surface"
            );
        }
    }
}

#[test]
fn removing_fillet_ring_on_pipe_tee_traces_cylinder_intersection() {
    let (main_raw, _) = cylinder(10., 40.).expect("main pipe");
    let main_pipe = placed(
        &main_raw,
        &(Isometry3::translation(-20., 0., 0.)
            * Isometry3::from_rotation(Rotation3::from_rotation_y(FRAC_PI_2))),
    );
    let (branch_pipe, _) = cylinder(5., 20.).expect("branch pipe");
    let (plain_tee, _) =
        edit_fork(&main_pipe, |t| boolean(t, &branch_pipe, BooleanOp::Fuse)).expect("tee fuses");

    let junction_edges: Vec<EdgeKey> = plain_tee
        .edges()
        .filter(|&(ek, _)| {
            let Ok(faces) = plain_tee.edge_faces(ek) else {
                return false;
            };
            faces.len() == 2
                && faces.iter().all(|&f| {
                    matches!(
                        plain_tee.face(f).expect("f").surface_local().as_geometry(),
                        Surface::Cylinder(_)
                    )
                })
        })
        .map(|(ek, _)| ek)
        .collect();
    assert!(!junction_edges.is_empty());

    let (filleted_tee, f_rec) =
        edit_fork(&plain_tee, |t| fillet(t, &junction_edges, 1.5)).expect("tee fillet builds");
    let fillet_faces: Vec<FaceKey> = f_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(!fillet_faces.is_empty());

    let (restored_tee, _) = edit_fork(&filleted_tee, |t| remove_faces(t, &fillet_faces))
        .expect("pipe tee fillet removed");
    assert_edges_and_pcurves_consistent(&restored_tee, FIT_TOL, "pipe tee");
    assert_matches_part(&restored_tee, &plain_tee, FIT_TOL, "pipe tee");

    // Find the new traced cylinder-cylinder intersection edge, verify the pair actually yields
    // `Branch::Points` from `golf_core::intersect::surfaces`, and verify curve residuals against
    // `FIT_TOL` directly.
    let traced_edges: Vec<EdgeKey> = restored_tee
        .edges()
        .filter(|&(ek, _)| {
            let Ok(faces) = restored_tee.edge_faces(ek) else {
                return false;
            };
            faces.len() == 2
                && faces.iter().all(|&f| {
                    matches!(
                        restored_tee
                            .face(f)
                            .expect("f")
                            .surface_local()
                            .as_geometry(),
                        Surface::Cylinder(_)
                    )
                })
        })
        .map(|(ek, _)| ek)
        .collect();
    assert_eq!(traced_edges.len(), 1);
    let te = traced_edges[0];
    let rec = restored_tee.edge_record(te).expect("traced edge");
    let (geom, _) = rec.curve_local().as_free().expect("free curve");
    assert!(
        matches!(geom.as_ref(), Curve::Nurbs(_)),
        "expected traced NURBS curve for cylinder-cylinder junction"
    );
    let beside: Vec<FaceKey> = restored_tee
        .edge_faces(te)
        .expect("faces")
        .iter()
        .copied()
        .collect();
    let s0 = restored_tee.face(beside[0]).expect("s0").surface_local();
    let s1 = restored_tee.face(beside[1]).expect("s1").surface_local();
    let probe_box = golf_bvh::Aabb {
        min: Point3::new(-25., -15., -15.),
        max: Point3::new(25., 15., 25.),
    };
    let hit = golf_core::intersect::surfaces(s0, s1, &probe_box, FIT_TOL)
        .expect("cylinder intersection traces");
    assert!(
        hit.branches
            .iter()
            .any(|b| matches!(b, golf_core::intersect::Branch::Points { .. })),
        "pipe tee cylinder intersection must produce a traced Branch::Points"
    );
    let (u0, u1) = rec.range();
    for k in 0..=32 {
        let u = u0.0 + (u1.0 - u0.0) * k as f64 / 32.;
        let p = rec.curve_local().point(Umm(u));
        assert!(
            p.z > 0.,
            "traced pipe-tee edge must lie on branch pipe's side (z > 0), got {p:?}"
        );
        let q0 = s0.point(s0.project(&p, None).expect("proj s0"));
        let q1 = s1.point(s1.project(&p, None).expect("proj s1"));
        assert!(
            (p - q0).length() <= FIT_TOL,
            "off cylinder 0: {}",
            (p - q0).length()
        );
        assert!(
            (p - q1).length() <= FIT_TOL,
            "off cylinder 1: {}",
            (p - q1).length()
        );
    }
}

#[test]
fn coplanar_non_overlapping_pad_passes_and_split_coplanar_neighbour_stays_split() {
    // 1. Coplanar non-overlapping pad near opening: U-block with two arms at z = 14; notch cut
    //    into left arm's front-top edge; right arm's top face is coplanar at z = 14 but disjoint.
    let base = placed_box(20., 20., 6., [0., 0., 0.]);
    let left_arm = placed_box(6., 20., 8., [0., 0., 6.]);
    let right_arm = placed_box(6., 20., 8., [14., 0., 6.]);
    let (u1, _) = edit_fork(&base, |t| boolean(t, &left_arm, BooleanOp::Fuse)).expect("left arm");
    let (u_block, _) =
        edit_fork(&u1, |t| boolean(t, &right_arm, BooleanOp::Fuse)).expect("right arm");
    let notch = placed_box(3., 4., 4., [1.5, -1., 11.]);
    let (with_notch, cut_rec) =
        edit_fork(&u_block, |t| boolean(t, &notch, BooleanOp::Cut)).expect("cut arm notch");
    let notch_faces: Vec<FaceKey> = cut_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    let (restored, _) = edit_fork(&with_notch, |t| remove_faces(t, &notch_faces))
        .expect("coplanar non-overlapping pad must not refuse");
    assert_matches_part(
        &restored,
        &u_block,
        RECORD_TOL,
        "coplanar non-overlapping pad",
    );

    // 2. Coplanar neighbour already split from another face stays split.
    let base_plate = placed_box(20., 20., 10., [0., 0., 0.]);
    let splitter = placed_box(10., 24., 12., [10., -2., 5.]);
    let mut expected_split = base_plate.fork().expect("fork").0;
    imprint(&mut expected_split, &splitter).expect("imprint expected");
    assert_eq!(
        faces_where(&expected_split, |p| (p.z - 10.).abs() < 0.01).len(),
        2
    );
    let hole = moved(&centred_cylinder(2., 6.), 5., 10., 10.);
    let (mut with_hole, _) =
        edit_fork(&base_plate, |t| boolean(t, &hole, BooleanOp::Cut)).expect("cut blind hole");
    imprint(&mut with_hole, &splitter).expect("imprint splits top face after hole");
    assert_eq!(
        faces_where(&with_hole, |p| (p.z - 10.).abs() < 0.01).len(),
        2
    );
    let hole_faces = faces_where(&with_hole, |p| {
        (p.x - 5.).abs() < 2.5 && (p.y - 10.).abs() < 2.5 && p.z > 6.5 && p.z < 9.99
    });
    assert_eq!(hole_faces.len(), 2);
    let (restored_split, _) = edit_fork(&with_hole, |t| remove_faces(t, &hole_faces))
        .expect("hole on split coplanar face removed");
    let top_after = faces_where(&restored_split, |p| (p.z - 10.).abs() < 0.01);
    assert_eq!(
        top_after.len(),
        2,
        "coplanar neighbour already split from another face must stay split"
    );
    assert_matches_part(
        &restored_split,
        &expected_split,
        RECORD_TOL,
        "split coplanar neighbour stays split",
    );
}

#[test]
fn partial_tangent_fillet_chain_refuses_while_whole_chain_and_mitred_pair_succeed() {
    // 1. Three box edges meeting at corner (0, 0, 10) filleted together form one smooth chain of
    //    four patches (three cylinders + one spherical corner). Removing a subset refuses as
    //    Tangent naming the kept chain face(s); removing the whole chain restores the cuboid.
    let plain = placed_box(20., 20., 10., [0., 0., 0.]);
    let corner_edges = edges_where(&plain, |a, b| {
        let at_corner =
            |p: Point3| p.x.abs() < 0.01 && p.y.abs() < 0.01 && (p.z - 10.).abs() < 0.01;
        at_corner(a) || at_corner(b)
    });
    assert_eq!(corner_edges.len(), 3);
    let (mut rounded, rec) =
        edit_fork(&plain, |t| fillet(t, &corner_edges, 2.)).expect("3-edge corner fillet builds");
    let chain_faces: Vec<FaceKey> = rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(chain_faces.len(), 4);
    let sphere_face = chain_faces
        .iter()
        .copied()
        .find(|&f| {
            matches!(
                rounded.face(f).expect("f").surface_local().as_geometry(),
                Surface::Sphere(_)
            )
        })
        .expect("spherical corner patch");
    let one_cylinder = chain_faces
        .iter()
        .copied()
        .find(|&f| {
            matches!(
                rounded.face(f).expect("f").surface_local().as_geometry(),
                Surface::Cylinder(_)
            )
        })
        .expect("cylindrical fillet patch");

    let before_snapshot = rounded.fork().expect("snapshot").0;
    let err = remove_faces(&mut rounded, &[one_cylinder])
        .expect_err("removing one patch of a tangent fillet chain refuses");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::Tangent,
            faces: vec![sphere_face],
        }
    );
    assert_part_unchanged(&rounded, &before_snapshot, "partial fillet chain refusal");

    // Removing the whole chain succeeds and restores the sharp cuboid.
    let (restored, _) =
        edit_fork(&rounded, |t| remove_faces(t, &chain_faces)).expect("whole chain removed");
    assert_matches_part(&restored, &plain, RECORD_TOL, "whole tangent fillet chain");

    // 2. Two box edges meeting at a corner have a sharp mitre edge, so they are separate fillets
    //    and removing one alone succeeds.
    let front_top = edges_where(&plain, |a, b| {
        a.y.abs() < 0.01 && b.y.abs() < 0.01 && (a.z - 10.).abs() < 0.01 && (b.z - 10.).abs() < 0.01
    });
    let left_top = edges_where(&plain, |a, b| {
        a.x.abs() < 0.01 && b.x.abs() < 0.01 && (a.z - 10.).abs() < 0.01 && (b.z - 10.).abs() < 0.01
    });
    assert_eq!(front_top.len(), 1);
    assert_eq!(left_top.len(), 1);
    let mut two_edges = front_top.clone();
    two_edges.extend(left_top.iter().copied());
    let (two_fillets, _) =
        edit_fork(&plain, |t| fillet(t, &two_edges, 2.)).expect("two mitred fillets build");
    let (only_left_expected, _) =
        edit_fork(&plain, |t| fillet(t, &left_top, 2.)).expect("single left fillet builds");
    let front_fillet = faces_where(&two_fillets, |p| {
        p.x > 2.5 && p.y < 2. && p.y > 0.01 && p.z > 8. && p.z < 9.99
    });
    assert_eq!(front_fillet.len(), 1);
    let (one_left, _) = edit_fork(&two_fillets, |t| remove_faces(t, &front_fillet))
        .expect("removing one mitred fillet alone succeeds");
    assert_matches_part(
        &one_left,
        &only_left_expected,
        RECORD_TOL,
        "one mitred fillet removed",
    );
}

#[test]
fn removing_plain_hole_through_loft_and_nurbs_faces_keeps_surface_records() {
    // 1. Plain hole through a lofted face succeeds and keeps the loft face's exact surface record.
    let mut bot_sk = Sketch::new(SketchSurface::XY);
    bot_sk.polygon(&[
        Point2::new(-8., -8.),
        Point2::new(8., -8.),
        Point2::new(8., 8.),
        Point2::new(-8., 8.),
    ]);
    let bot_reg = regions(&wires(&bot_sk, 1e-9).expect("bot wires"))
        .into_iter()
        .next()
        .expect("bot reg");
    let mut top_sk = Sketch::new(SketchSurface::XY);
    top_sk.polygon(&[
        Point2::new(-6., -6.),
        Point2::new(6., -6.),
        Point2::new(6., 6.),
        Point2::new(-6., 6.),
    ]);
    let top_reg = regions(&wires(&top_sk, 1e-9).expect("top wires"))
        .into_iter()
        .next()
        .expect("top reg");
    let (plain_loft, _) = loft(
        &[
            (&bot_reg, Isometry3::IDENTITY),
            (
                &top_reg,
                Isometry3::translation(0., 0., 12.)
                    * Isometry3::from_rotation(Rotation3::from_rotation_z(0.35)),
            ),
        ],
        LoftMatching::Length,
    )
    .expect("twisted loft builds");
    let (hole_raw, _) = cylinder(1.5, 30.).expect("hole cyl");
    let hole_y = placed(
        &hole_raw,
        &(Isometry3::translation(0., -15., 6.)
            * Isometry3::from_rotation(Rotation3::from_rotation_x(-FRAC_PI_2))),
    );
    let (loft_with_hole, cut_rec) = edit_fork(&plain_loft, |t| boolean(t, &hole_y, BooleanOp::Cut))
        .expect("hole through loft cuts");
    let hole_faces: Vec<FaceKey> = cut_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(!hole_faces.is_empty());
    let loft_before: Vec<(FaceKey, _)> = loft_with_hole
        .faces()
        .filter(|&(f, _)| {
            matches!(
                loft_with_hole
                    .face(f)
                    .expect("f")
                    .surface_local()
                    .as_geometry(),
                Surface::Loft(_)
            )
        })
        .map(|(f, _)| {
            (
                f,
                loft_with_hole
                    .face(f)
                    .expect("f")
                    .surface_local()
                    .retained(),
            )
        })
        .collect();
    assert!(!loft_before.is_empty());

    let (loft_restored, rm_rec) = edit_fork(&loft_with_hole, |t| remove_faces(t, &hole_faces))
        .expect("plain hole through lofted face must succeed without extending loft");
    assert_matches_part(&loft_restored, &plain_loft, FIT_TOL, "hole through loft");
    for (fk, old_surf) in loft_before {
        let new_fk = rm_rec.revisions.face(fk).expect("rev").expect("survives");
        let new_surf = loft_restored.face(new_fk).expect("f").surface_local();
        assert!(
            new_surf.as_ref().same_geometry(&old_surf.as_ref()),
            "loft face {fk:?} must keep its original surface geometry"
        );
    }

    // 2. Plain hole through a NURBS extrusion face succeeds and keeps the NURBS surface record.
    let knots =
        KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false).expect("cubic knots");
    let spline = Spline::new(
        knots,
        vec![
            Vector2::new(0., 0.),
            Vector2::new(6., -2.5),
            Vector2::new(14., -2.5),
            Vector2::new(20., 0.),
        ],
        None,
    )
    .expect("cubic spline");
    let mut sk = Sketch::new(SketchSurface::XY);
    sk.add(SketchEntity::Spline(spline));
    sk.segment(Point2::new(20., 0.), Point2::new(20., 12.));
    sk.segment(Point2::new(20., 12.), Point2::new(0., 12.));
    sk.segment(Point2::new(0., 12.), Point2::new(0., 0.));
    let reg = regions(&wires(&sk, 1e-9).expect("wires"))
        .into_iter()
        .next()
        .expect("reg");
    let (plain_nurbs, _) = extrude(&reg, &Isometry3::IDENTITY, 10.).expect("nurbs extrudes");
    let hole_nurbs = placed(
        &hole_raw,
        &(Isometry3::translation(10., -6., 5.)
            * Isometry3::from_rotation(Rotation3::from_rotation_x(-FRAC_PI_2))),
    );
    let (nurbs_with_hole, cut_rec) =
        edit_fork(&plain_nurbs, |t| boolean(t, &hole_nurbs, BooleanOp::Cut))
            .expect("hole through nurbs cuts");
    let nhole_faces: Vec<FaceKey> = cut_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    let nurbs_face = nurbs_with_hole
        .faces()
        .find(|&(f, _)| {
            matches!(
                nurbs_with_hole
                    .face(f)
                    .expect("f")
                    .surface_local()
                    .as_geometry(),
                Surface::Extrusion(_) | Surface::Nurbs(_)
            )
        })
        .expect("nurbs face")
        .0;
    let old_nurbs_surf = nurbs_with_hole
        .face(nurbs_face)
        .expect("nf")
        .surface_local()
        .retained();

    let (nurbs_restored, rm_rec) = edit_fork(&nurbs_with_hole, |t| remove_faces(t, &nhole_faces))
        .expect("plain hole through NURBS face succeeds without replacing surface");
    assert_matches_part(&nurbs_restored, &plain_nurbs, FIT_TOL, "hole through NURBS");
    let new_nf = rm_rec
        .revisions
        .face(nurbs_face)
        .expect("rev")
        .expect("survives");
    assert!(
        nurbs_restored
            .face(new_nf)
            .expect("nf")
            .surface_local()
            .as_ref()
            .same_geometry(&old_nurbs_surf.as_ref()),
        "NURBS face must keep its original un-extended surface record"
    );
}

#[test]
fn on_surface_edge_curves_preserve_placement_and_unchanged_support() {
    // Build the bevelled NURBS extrusion placed at a non-identity placement (in body-local frame,
    // via extrude's placement frame) so the NURBS face has a non-identity surface placement.
    let knots =
        KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false).expect("cubic knots");
    let spline = Spline::new(
        knots,
        vec![
            Vector2::new(4., 0.),
            Vector2::new(9., -2.5),
            Vector2::new(15., -2.5),
            Vector2::new(20., 0.),
        ],
        None,
    )
    .expect("cubic spline");
    let mut sk = Sketch::new(SketchSurface::XY);
    sk.add(SketchEntity::Spline(spline));
    sk.segment(Point2::new(20., 0.), Point2::new(20., 12.));
    sk.segment(Point2::new(20., 12.), Point2::new(0., 12.));
    sk.segment(Point2::new(0., 12.), Point2::new(0., 4.));
    sk.segment(Point2::new(0., 4.), Point2::new(4., 0.));
    let reg = regions(&wires(&sk, 1e-9).expect("wires"))
        .into_iter()
        .next()
        .expect("reg");
    let frame = Isometry3::translation(5., -3., 2.)
        * Isometry3::from_rotation(Rotation3::from_rotation_z(0.4));
    let (mut bevelled, _) = extrude(&reg, &frame, 10.).expect("placed nurbs extrudes");

    let nurbs_face = bevelled
        .faces()
        .find(|&(f, _)| {
            matches!(
                bevelled.face(f).expect("f").surface_local().as_geometry(),
                Surface::Extrusion(_) | Surface::Nurbs(_)
            )
        })
        .expect("nurbs face")
        .0;
    let bevel_faces: Vec<FaceKey> = bevelled
        .faces()
        .filter(|&(f, _)| {
            bevelled
                .face(f)
                .expect("f")
                .point_inside()
                .expect("inside")
                .is_some_and(|(_, p)| {
                    let lp = frame.inverse_transform_point(p.raw());
                    lp.x > 0.1 && lp.x < 3.9 && lp.y > 0.1 && lp.y < 3.9 && lp.z > 0.1 && lp.z < 9.9
                })
        })
        .map(|(f, _)| f)
        .collect();
    assert_eq!(bevel_faces.len(), 1);

    // Find two untouched kept edges on `nurbs_face` that stay un-extended when `bevel_faces` is
    // removed: convert one to an `OnSurface` curve on `nurbs_face` (with `nurbs_face`'s
    // non-identity placement) and the other to an `OnSurface` curve on the adjacent unchanged
    // planar face (z = 10 or right wall).
    let bevel_edges: BTreeSet<EdgeKey> = bevelled
        .face_record(bevel_faces[0])
        .expect("bf")
        .loops()
        .iter()
        .flatten()
        .map(|c| c.edge_key())
        .collect();
    let bevel_verts: BTreeSet<_> = bevel_edges
        .iter()
        .flat_map(|&e| bevelled.edge_record(e).expect("e").ends())
        .collect();
    let untouched_nurbs_edges: Vec<(EdgeKey, FaceKey)> = bevelled
        .face_record(nurbs_face)
        .expect("nf")
        .loops()
        .iter()
        .flatten()
        .filter_map(|c| {
            let ek = c.edge_key();
            let ends = bevelled.edge_record(ek).expect("e").ends();
            if bevel_edges.contains(&ek) || ends.iter().any(|v| bevel_verts.contains(v)) {
                return None;
            }
            let other = bevelled
                .edge_faces(ek)
                .expect("ef")
                .iter()
                .copied()
                .find(|&f| f != nurbs_face)?;
            Some((ek, other))
        })
        .collect();
    assert!(
        !untouched_nurbs_edges.is_empty(),
        "expected an untouched edge on the NURBS face"
    );
    let (e_on_nurbs, other_face) = untouched_nurbs_edges[0];
    let nurbs_sk = bevelled.face(nurbs_face).expect("nf").surface_key();
    let nurbs_iso = bevelled
        .face(nurbs_face)
        .expect("nf")
        .surface_local()
        .isometry;
    assert_ne!(
        nurbs_iso,
        Rigid::IDENTITY,
        "test requires non-identity surface placement"
    );
    let other_sk = bevelled.face(other_face).expect("of").surface_key();
    let other_iso = bevelled
        .face(other_face)
        .expect("of")
        .surface_local()
        .isometry;

    // Helper: set `ek`'s stored curve to `OnSurface` on `support_face` using that face's pcurve.
    let rebind_edge_on_face = |part: &mut Part, ek: EdgeKey, support_face: FaceKey| {
        let support_sk = part.face(support_face).expect("sf").surface_key();
        let support_iso = part
            .face(support_face)
            .expect("sf")
            .surface_local()
            .isometry;
        let pc = part
            .face_record(support_face)
            .expect("sf")
            .loops()
            .iter()
            .flatten()
            .find(|c| c.edge_key() == ek)
            .and_then(|c| c.pcurve.as_ref())
            .expect("coedge pcurve")
            .clone();
        let range = part.edge_record(ek).expect("e").range();
        assert_eq!(range.0.0, 0., "expected zero-start edge range");
        assert_eq!(pc.origin(), 0., "expected zero-origin coedge pcurve");
        let trimmed_pc = pc.trimmed(range.0.0, range.1.0).expect("trim pcurve");
        let incident_faces: Vec<FaceKey> =
            part.edge_faces(ek).expect("ef").iter().copied().collect();
        let saved_loops: Vec<_> = incident_faces
            .iter()
            .map(|&fk| {
                let loops: Vec<Vec<_>> = part
                    .face_record(fk)
                    .expect("f")
                    .loops()
                    .iter()
                    .map(|l| {
                        l.iter()
                            .map(|c| {
                                (
                                    c.edge_key(),
                                    c.reversed,
                                    c.pcurve.as_ref().map(|p| (**p).clone()),
                                )
                            })
                            .collect()
                    })
                    .collect();
                (fk, loops)
            })
            .collect();
        part.edit_with_report(|op| {
            let mut batch = op.batch()?;
            let sref = batch.surface(support_sk)?;
            let cref = batch.add_surface_curve(sref, std::sync::Arc::new(trimmed_pc))?;
            let eref = batch.edge(ek)?;
            batch.set_edge_curve(eref, cref, support_iso, range)?;
            for (fk, loops) in &saved_loops {
                let fref = batch.face(*fk)?;
                let mut built = Vec::with_capacity(loops.len());
                for l in loops {
                    let mut row = Vec::with_capacity(l.len());
                    for (lek, rev, opt_pc) in l {
                        let leref = batch.edge(*lek)?;
                        row.push(
                            golf_core::part::Coedge::new(leref, *rev)
                                .with_pcurve(opt_pc.clone().map(std::sync::Arc::new)),
                        );
                    }
                    built.push(row);
                }
                batch.set_face_loops(fref, built)?;
            }
            batch.materialize()?;
            Ok::<_, OpError>(())
        })
        .expect("rebind edge to OnSurface")
    };

    // Case A: edge curve stored `OnSurface` on the replaced NURBS face with non-identity placement.
    let mut part_a = bevelled.fork().expect("fork a").0;
    let rebind_a = rebind_edge_on_face(&mut part_a, e_on_nurbs, nurbs_face);
    let e_a_before = rebind_a
        .revisions
        .edge(e_on_nurbs)
        .expect("rev")
        .expect("edge");
    let nf_a_before = rebind_a
        .revisions
        .face(nurbs_face)
        .expect("rev")
        .expect("face");
    let bevel_a: Vec<FaceKey> = bevel_faces
        .iter()
        .map(|&f| rebind_a.revisions.face(f).expect("rev").expect("bevel"))
        .collect();
    let (res_a, rec_a) = edit_fork(&part_a, |t| remove_faces(t, &bevel_a))
        .expect("bevel removal with OnSurface curve on placed NURBS face succeeds");
    assert_edges_and_pcurves_consistent(&res_a, FIT_TOL, "OnSurface placed NURBS");
    let e_a_after = rec_a
        .revisions
        .edge(e_a_before)
        .expect("rev")
        .expect("edge survives");
    let e_a_rec = res_a.edge_record(e_a_after).expect("edge record");
    assert_eq!(
        e_a_rec.placement_local, nurbs_iso,
        "OnSurface edge curve must keep its non-identity placement"
    );
    let new_nf_a = rec_a
        .revisions
        .face(nf_a_before)
        .expect("rev")
        .expect("survives");
    assert_eq!(
        e_a_rec.curve_data().supporting_surface(),
        Some(res_a.face(new_nf_a).expect("nf").surface_key()),
        "OnSurface edge curve must point at the replaced NURBS surface"
    );
    assert_ne!(
        e_a_rec.curve_data().supporting_surface(),
        Some(nurbs_sk),
        "NURBS surface should have been replaced"
    );

    // Case B: edge curve stored `OnSurface` on the UNCHANGED adjacent plane must stay on that plane.
    let rebind_b = rebind_edge_on_face(&mut bevelled, e_on_nurbs, other_face);
    let e_b_before = rebind_b
        .revisions
        .edge(e_on_nurbs)
        .expect("rev")
        .expect("edge");
    let bevel_b: Vec<FaceKey> = bevel_faces
        .iter()
        .map(|&f| rebind_b.revisions.face(f).expect("rev").expect("bevel"))
        .collect();
    let (res_b, rec_b) = edit_fork(&bevelled, |t| remove_faces(t, &bevel_b))
        .expect("bevel removal with OnSurface curve on unchanged adjacent plane succeeds");
    assert_edges_and_pcurves_consistent(&res_b, FIT_TOL, "OnSurface unchanged plane");
    let e_b_after = rec_b
        .revisions
        .edge(e_b_before)
        .expect("rev")
        .expect("edge survives");
    let e_b_rec = res_b.edge_record(e_b_after).expect("edge record");
    assert_eq!(
        e_b_rec.curve_data().supporting_surface(),
        Some(other_sk),
        "OnSurface edge curve on unchanged adjacent plane must stay on that plane's surface"
    );
    assert_eq!(
        e_b_rec.placement_local, other_iso,
        "OnSurface edge curve on unchanged plane must keep its original placement"
    );
}

#[test]
fn removing_features_translated_far_from_origin() {
    let shift = Isometry3::translation(FAR_OFFSET[0], FAR_OFFSET[1], FAR_OFFSET[2]);
    let plain = placed(&placed_box(20., 20., 10., [0., 0., 0.]), &shift);

    // 1. Plain through-hole far from the origin.
    let hole = placed(&moved(&centred_cylinder(3., 20.), 10., 10., 5.), &shift);
    let (with_hole, cut_rec) =
        edit_fork(&plain, |t| boolean(t, &hole, BooleanOp::Cut)).expect("far hole cuts");
    let hole_faces: Vec<FaceKey> = cut_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    let (restored_h, _) =
        edit_fork(&with_hole, |t| remove_faces(t, &hole_faces)).expect("far hole removed");
    assert_matches_part(&restored_h, &plain, RECORD_TOL, "far hole");

    // 2. Straight convex fillet far from the origin.
    let front_top = edges_where(&plain, |a, b| {
        let la = shift.inverse_transform_point(a);
        let lb = shift.inverse_transform_point(b);
        la.y.abs() < 0.01
            && lb.y.abs() < 0.01
            && (la.z - 10.).abs() < 0.01
            && (lb.z - 10.).abs() < 0.01
    });
    assert_eq!(front_top.len(), 1);
    let (filleted, f_rec) =
        edit_fork(&plain, |t| fillet(t, &front_top, 2.)).expect("far fillet builds");
    let f_faces: Vec<FaceKey> = f_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    let (restored_f, _) =
        edit_fork(&filleted, |t| remove_faces(t, &f_faces)).expect("far fillet removed");
    assert_matches_part(&restored_f, &plain, RECORD_TOL, "far fillet");
}

#[test]
fn removing_connected_slot_and_drain_hole_keeps_loft_and_nurbs_underside_surfaces() {
    // 1. Slot open at the top/back of a plate with a drain hole from the slot inner wall straight
    //    through a lofted underside: removed as ONE connected opening. Only the cornered planar
    //    slot neighbours are extended; the lofted underside keeps its exact surface record.
    let knots =
        KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false).expect("cubic knots");
    let bot_spline = Spline::new(
        knots.clone(),
        vec![
            Vector2::new(0., 0.),
            Vector2::new(6., -2.),
            Vector2::new(14., -2.),
            Vector2::new(20., 0.),
        ],
        None,
    )
    .expect("bot spline");
    let mut bot_sk = Sketch::new(SketchSurface::XY);
    bot_sk.add(SketchEntity::Spline(bot_spline));
    bot_sk.segment(Point2::new(20., 0.), Point2::new(20., 20.));
    bot_sk.segment(Point2::new(20., 20.), Point2::new(0., 20.));
    bot_sk.segment(Point2::new(0., 20.), Point2::new(0., 0.));
    let bot_reg = regions(&wires(&bot_sk, 1e-9).expect("bot wires"))
        .into_iter()
        .next()
        .expect("bot reg");

    let top_spline = Spline::new(
        knots.clone(),
        vec![
            Vector2::new(0., 0.),
            Vector2::new(6., -3.5),
            Vector2::new(14., -3.5),
            Vector2::new(20., 0.),
        ],
        None,
    )
    .expect("top spline");
    let mut top_sk = Sketch::new(SketchSurface::XY);
    top_sk.add(SketchEntity::Spline(top_spline));
    top_sk.segment(Point2::new(20., 0.), Point2::new(20., 20.));
    top_sk.segment(Point2::new(20., 20.), Point2::new(0., 20.));
    top_sk.segment(Point2::new(0., 20.), Point2::new(0., 0.));
    let top_reg = regions(&wires(&top_sk, 1e-9).expect("top wires"))
        .into_iter()
        .next()
        .expect("top reg");

    let (plain_loft, _) = loft(
        &[
            (&bot_reg, Isometry3::IDENTITY),
            (&top_reg, Isometry3::translation(0., 0., 12.)),
        ],
        LoftMatching::Length,
    )
    .expect("lofted plate builds");

    let slot = placed_box(6., 14., 8., [7., 8., 6.]);
    let (with_slot, slot_rec) =
        edit_fork(&plain_loft, |t| boolean(t, &slot, BooleanOp::Cut)).expect("slot cuts");
    let (drain_raw, _) = cylinder(1.5, 16.).expect("drain cyl");
    let drain = placed(
        &drain_raw,
        &(Isometry3::translation(10., -6., 9.)
            * Isometry3::from_rotation(Rotation3::from_rotation_x(-FRAC_PI_2))),
    );
    let (with_slot_and_drain, drain_rec) =
        edit_fork(&with_slot, |t| boolean(t, &drain, BooleanOp::Cut)).expect("drain cuts");

    let mut feature_faces: Vec<FaceKey> = slot_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => drain_rec.revisions.face(f).expect("rev"),
            _ => None,
        })
        .collect();
    feature_faces.extend(drain_rec.made.iter().filter_map(|e| match *e {
        Entity::Face(f) => Some(f),
        _ => None,
    }));
    assert_eq!(feature_faces.len(), 5, "4 slot faces + 1 drain bore face");

    let loft_face = with_slot_and_drain
        .faces()
        .find(|&(f, _)| {
            matches!(
                with_slot_and_drain
                    .face(f)
                    .expect("f")
                    .surface_local()
                    .as_geometry(),
                Surface::Loft(_)
            )
        })
        .expect("lofted underside face")
        .0;
    let old_loft_sk = with_slot_and_drain
        .face(loft_face)
        .expect("lf")
        .surface_key();
    let old_loft_surf = with_slot_and_drain
        .face(loft_face)
        .expect("lf")
        .surface_local()
        .retained();

    let (restored_loft, rm_rec) =
        edit_fork(&with_slot_and_drain, |t| remove_faces(t, &feature_faces))
            .expect("connected slot + drain through lofted underside succeeds");
    assert_matches_part(
        &restored_loft,
        &plain_loft,
        FIT_TOL,
        "connected slot + drain through loft",
    );
    let new_lf = rm_rec
        .revisions
        .face(loft_face)
        .expect("rev")
        .expect("loft face survives");
    assert_eq!(
        restored_loft.face(new_lf).expect("lf").surface_key(),
        old_loft_sk,
        "lofted underside must keep its exact surface record"
    );
    assert!(
        restored_loft
            .face(new_lf)
            .expect("lf")
            .surface_local()
            .as_ref()
            .same_geometry(&old_loft_surf.as_ref())
    );

    // 2. Same connected slot + drain hole through a NURBS extrusion underside.
    let (plain_nurbs, _) = extrude(&bot_reg, &Isometry3::IDENTITY, 12.).expect("nurbs plate");
    let (n_with_slot, n_slot_rec) =
        edit_fork(&plain_nurbs, |t| boolean(t, &slot, BooleanOp::Cut)).expect("nurbs slot cuts");
    let (n_with_both, n_drain_rec) =
        edit_fork(&n_with_slot, |t| boolean(t, &drain, BooleanOp::Cut)).expect("nurbs drain cuts");
    let mut n_feature_faces: Vec<FaceKey> = n_slot_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => n_drain_rec.revisions.face(f).expect("rev"),
            _ => None,
        })
        .collect();
    n_feature_faces.extend(n_drain_rec.made.iter().filter_map(|e| match *e {
        Entity::Face(f) => Some(f),
        _ => None,
    }));
    assert_eq!(n_feature_faces.len(), 5);

    let nurbs_face = n_with_both
        .faces()
        .find(|&(f, _)| {
            matches!(
                n_with_both
                    .face(f)
                    .expect("f")
                    .surface_local()
                    .as_geometry(),
                Surface::Extrusion(_) | Surface::Nurbs(_)
            )
        })
        .expect("nurbs underside face")
        .0;
    let old_nurbs_sk = n_with_both.face(nurbs_face).expect("nf").surface_key();
    let old_nurbs_surf = n_with_both
        .face(nurbs_face)
        .expect("nf")
        .surface_local()
        .retained();

    let (restored_nurbs, n_rm_rec) = edit_fork(&n_with_both, |t| remove_faces(t, &n_feature_faces))
        .expect("connected slot + drain through NURBS underside succeeds");
    assert_matches_part(
        &restored_nurbs,
        &plain_nurbs,
        FIT_TOL,
        "connected slot + drain through NURBS",
    );
    let new_nf = n_rm_rec
        .revisions
        .face(nurbs_face)
        .expect("rev")
        .expect("nurbs face survives");
    assert_eq!(
        restored_nurbs.face(new_nf).expect("nf").surface_key(),
        old_nurbs_sk,
        "NURBS underside must keep its exact surface record without extension"
    );
    assert!(
        restored_nurbs
            .face(new_nf)
            .expect("nf")
            .surface_local()
            .as_ref()
            .same_geometry(&old_nurbs_surf.as_ref())
    );
}

#[test]
fn removing_two_openings_in_one_call_orders_new_keys_by_opening() {
    // Build a 20 x 20 x 10 block with two separate radius-2 vertical edge fillets at (0, 0) and
    // (20, 0) via a single extrude, so both openings allocate fresh keys in deterministic
    // submission order. Removing both fillets in one call makes 2 new vertices and 1 new edge per
    // opening; CONTRACT.md guarantees new vertex and edge keys are ordered by opening (lowest
    // removed FaceKey first), independent of input slice order.
    let plain = placed_box(20., 20., 10., [0., 0., 0.]);
    let mut sk = Sketch::new(SketchSurface::XY);
    sk.segment(Point2::new(2., 0.), Point2::new(18., 0.));
    sk.arc(Point2::new(18., 2.), Point2::new(18., 0.), FRAC_PI_2)
        .expect("right corner arc");
    sk.segment(Point2::new(20., 2.), Point2::new(20., 20.));
    sk.segment(Point2::new(20., 20.), Point2::new(0., 20.));
    sk.segment(Point2::new(0., 20.), Point2::new(0., 2.));
    sk.arc(Point2::new(2., 2.), Point2::new(0., 2.), FRAC_PI_2)
        .expect("left corner arc");
    let reg = regions(&wires(&sk, 1e-9).expect("wires"))
        .into_iter()
        .next()
        .expect("reg");
    let (with_both, _) = extrude(&reg, &Isometry3::IDENTITY, 10.).expect("two-fillet block builds");

    let f_left = with_both
        .faces()
        .find(|&(f, _)| {
            matches!(
                with_both.face(f).expect("f").surface_local().as_geometry(),
                Surface::Cylinder(_)
            ) && with_both
                .face(f)
                .expect("f")
                .point_inside()
                .expect("inside")
                .is_some_and(|(_, p)| p.raw().x < 5.)
        })
        .expect("left fillet face")
        .0;
    let f_right = with_both
        .faces()
        .find(|&(f, _)| {
            matches!(
                with_both.face(f).expect("f").surface_local().as_geometry(),
                Surface::Cylinder(_)
            ) && with_both
                .face(f)
                .expect("f")
                .point_inside()
                .expect("inside")
                .is_some_and(|(_, p)| p.raw().x > 15.)
        })
        .expect("right fillet face")
        .0;

    let (lo_x, hi_x) = if f_left < f_right {
        (0., 20.)
    } else {
        (20., 0.)
    };

    let (restored_fwd, rec_fwd) =
        edit_fork(&with_both, |t| remove_faces(t, &[f_left, f_right])).expect("fwd removes");
    let (restored_rev, rec_rev) =
        edit_fork(&with_both, |t| remove_faces(t, &[f_right, f_left])).expect("rev removes");
    assert_matches_part(&restored_fwd, &plain, RECORD_TOL, "two openings fwd");
    assert_matches_part(&restored_rev, &plain, RECORD_TOL, "two openings rev");
    assert_eq!(
        rec_fwd.made, rec_rev.made,
        "new key order must be independent of input slice order"
    );

    let check_order = |restored: &Part, rec: &golf_core::part::OperationReport, label: &str| {
        let made_verts: Vec<_> = rec
            .made
            .iter()
            .filter_map(|e| match *e {
                Entity::Vertex(vk) => Some(vk),
                _ => None,
            })
            .collect();
        let made_edges: Vec<_> = rec
            .made
            .iter()
            .filter_map(|e| match *e {
                Entity::Edge(ek) => Some(ek),
                _ => None,
            })
            .collect();
        assert_eq!(
            made_verts.len(),
            4,
            "{label}: two corner vertices per opening"
        );
        assert_eq!(made_edges.len(), 2, "{label}: one sharp edge per opening");

        for &vk in &made_verts[..2] {
            let p = restored.vertex(vk).expect("v").point_local();
            assert!(
                (p.x - lo_x).abs() <= RECORD_TOL,
                "{label}: first two new vertices should belong to lower-key opening at x={lo_x}, got {p:?}"
            );
        }
        for &vk in &made_verts[2..] {
            let p = restored.vertex(vk).expect("v").point_local();
            assert!(
                (p.x - hi_x).abs() <= RECORD_TOL,
                "{label}: next two new vertices should belong to higher-key opening at x={hi_x}, got {p:?}"
            );
        }
        let e0_mid = {
            let eq = restored.edge(made_edges[0]).expect("e0");
            let (u0, u1) = eq.range();
            eq.curve().expect("c0").point(Umm(0.5 * (u0.0 + u1.0)))
        };
        let e1_mid = {
            let eq = restored.edge(made_edges[1]).expect("e1");
            let (u0, u1) = eq.range();
            eq.curve().expect("c1").point(Umm(0.5 * (u0.0 + u1.0)))
        };
        assert!(
            (e0_mid.x - lo_x).abs() <= RECORD_TOL,
            "{label}: first new edge should belong to lower-key opening at x={lo_x}, got {e0_mid:?}"
        );
        assert!(
            (e1_mid.x - hi_x).abs() <= RECORD_TOL,
            "{label}: second new edge should belong to higher-key opening at x={hi_x}, got {e1_mid:?}"
        );
    };
    check_order(&restored_fwd, &rec_fwd, "fwd");
    check_order(&restored_rev, &rec_rev, "rev");
}

#[test]
fn removing_feature_at_four_face_corner_restores_sharp_part() {
    // Helper: half-space box cutting away points with `n · (p - anchor) > 0` for a 45° slope.
    let slope_cutter = |anchor: Point3, rot: Rotation3| -> Part {
        // Box covering z in [0, 30] in its local frame; rotated so local +Z points along outward
        // slope normal.
        placed(
            &placed_box(40., 40., 30., [-20., -20., 0.]),
            &(Isometry3::from_translation(anchor) * Isometry3::from_rotation(rot)),
        )
    };
    let cut_xp = slope_cutter(
        Point3::new(0., 0., 10.),
        Rotation3::from_rotation_y(FRAC_PI_4),
    );
    let cut_xm = slope_cutter(
        Point3::new(0., 0., 10.),
        Rotation3::from_rotation_y(-FRAC_PI_4),
    );
    let cut_yp = slope_cutter(
        Point3::new(0., 0., 10.),
        Rotation3::from_rotation_x(-FRAC_PI_4),
    );
    let cut_ym = slope_cutter(
        Point3::new(0., 0., 10.),
        Rotation3::from_rotation_x(FRAC_PI_4),
    );

    // 1. Hip roof meeting an existing 4-face vertex with NO kept edge between the two side slopes
    //    at the apex (exercises the `Corner::kept_edge == None` walk start directly on `f ∩ g`):
    //    removing the +Y hip face restores the sharp gabled house.
    let apex_pt = Point3::new(10., 10., 10.);
    let h_xp = slope_cutter(apex_pt, Rotation3::from_rotation_y(FRAC_PI_4));
    let h_xm = slope_cutter(apex_pt, Rotation3::from_rotation_y(-FRAC_PI_4));
    let h_yp = slope_cutter(apex_pt, Rotation3::from_rotation_x(-FRAC_PI_4));
    let h_ym = slope_cutter(apex_pt, Rotation3::from_rotation_x(FRAC_PI_4));
    let (house_base, _) = cuboid(20., 16., 12.).expect("house cuboid");
    let (h1, _) = edit_fork(&house_base, |t| boolean(t, &h_xp, BooleanOp::Cut)).expect("h xp");
    let (h2, _) = edit_fork(&h1, |t| boolean(t, &h_xm, BooleanOp::Cut)).expect("h xm");
    let (plain_house, _) = edit_fork(&h2, |t| boolean(t, &h_ym, BooleanOp::Cut)).expect("h ym");
    let (with_hip, hip_rec) =
        edit_fork(&plain_house, |t| boolean(t, &h_yp, BooleanOp::Cut)).expect("h yp");
    let hip_faces: Vec<FaceKey> = hip_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(hip_faces.len(), 1);
    let apex_vert = with_hip
        .vertices()
        .find(|&(vk, _)| {
            (with_hip.vertex(vk).expect("v").point_local() - apex_pt).length() <= RECORD_TOL
        })
        .expect("4-face apex vertex in hip roof")
        .0;
    assert_eq!(
        with_hip.vertex_edges(apex_vert).expect("ve").len(),
        4,
        "input apex vertex must have four incident faces/edges"
    );
    let (restored_house, _) = edit_fork(&with_hip, |t| remove_faces(t, &hip_faces))
        .expect("removing +Y hip at 4-face apex without kept edge succeeds");
    assert_matches_part(
        &restored_house,
        &plain_house,
        RECORD_TOL,
        "hip roof at 4-face corner",
    );

    // 2. Truncated square pyramid: walks from the four slant corners reach both opposite slopes at
    //    the exact same travel distance at the new 4-face apex (0, 0, 10), which tied-event
    //    handling refuses as Ambiguous naming the three meeting slopes.
    let pyr_base = placed_box(20., 20., 12., [-10., -10., 0.]);
    let (p1, _) = edit_fork(&pyr_base, |t| boolean(t, &cut_xp, BooleanOp::Cut)).expect("xp");
    let (p2, _) = edit_fork(&p1, |t| boolean(t, &cut_xm, BooleanOp::Cut)).expect("xm");
    let (p3, _) = edit_fork(&p2, |t| boolean(t, &cut_yp, BooleanOp::Cut)).expect("yp");
    let (sharp_pyramid, _) = edit_fork(&p3, |t| boolean(t, &cut_ym, BooleanOp::Cut)).expect("ym");
    let cap_cutter = placed_box(20., 20., 6., [-10., -10., 8.]);
    let (truncated_pyramid, _) =
        edit_fork(&sharp_pyramid, |t| boolean(t, &cap_cutter, BooleanOp::Cut))
            .expect("truncate apex");
    let top_cap = faces_where(&truncated_pyramid, |p| (p.z - 8.).abs() < 0.01);
    assert_eq!(top_cap.len(), 1);
    let slope_xp = faces_where(&truncated_pyramid, |p| {
        p.x > p.y.abs() + 0.5 && p.z < 7.99 && p.z > 0.01
    });
    let slope_xm = faces_where(&truncated_pyramid, |p| {
        p.x < -p.y.abs() - 0.5 && p.z < 7.99 && p.z > 0.01
    });
    let slope_yp = faces_where(&truncated_pyramid, |p| {
        p.y > p.x.abs() + 0.5 && p.z < 7.99 && p.z > 0.01
    });
    let slope_ym = faces_where(&truncated_pyramid, |p| {
        p.y < -p.x.abs() - 0.5 && p.z < 7.99 && p.z > 0.01
    });
    assert_eq!(slope_xp.len(), 1);
    assert_eq!(slope_xm.len(), 1);
    assert_eq!(slope_yp.len(), 1);
    assert_eq!(slope_ym.len(), 1);
    let err = edit_fork(&truncated_pyramid, |t| remove_faces(t, &top_cap))
        .expect_err("new 4-face apex with tied crossings refuses as Ambiguous");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::Ambiguous,
            faces: vec![slope_yp[0], slope_ym[0], slope_xp[0]],
        }
    );
}

fn relief_corner_270_step(seam_a_deg: f64, seam_b_deg: f64, circle_ref_deg: f64) -> String {
    let r = 2.0_f64;
    let h = 5.0_f64;
    let pt = |deg: f64| {
        let (s, c) = golf_spaces::real::sin_cos(deg.to_radians());
        (r * c, r * s)
    };
    let dir = |deg: f64| {
        let (s, c) = golf_spaces::real::sin_cos(deg.to_radians());
        (c, s)
    };
    let (x0, y0) = pt(135.);
    let (x1, y1) = pt(30.);
    let (x2, y2) = pt(-30.);
    let (x3, y3) = pt(-135.);
    let (sa_x, sa_y) = dir(seam_a_deg);
    let (sb_x, sb_y) = dir(seam_b_deg);
    let (cr_x, cr_y) = dir(circle_ref_deg);
    format!(
        "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=DIRECTION('',(0.,0.,1.));
#2=DIRECTION('',(1.,0.,0.));
#3=DIRECTION('',(-1.,0.,0.));
#4=DIRECTION('',(0.,1.,0.));
#5=DIRECTION('',(0.,-1.,0.));
#6=DIRECTION('',({sa_x:.15},{sa_y:.15},0.));
#7=DIRECTION('',({sb_x:.15},{sb_y:.15},0.));
#8=DIRECTION('',({cr_x:.15},{cr_y:.15},0.));
#10=CARTESIAN_POINT('',(0.,0.,0.));
#11=CARTESIAN_POINT('',(0.,0.,{h:.15}));
#12=AXIS2_PLACEMENT_3D('',#10,#1,#8);
#13=AXIS2_PLACEMENT_3D('',#11,#1,#8);
#14=AXIS2_PLACEMENT_3D('',#10,#1,#6);
#15=AXIS2_PLACEMENT_3D('',#10,#1,#7);
#16=AXIS2_PLACEMENT_3D('',#10,#1,#2);
#17=AXIS2_PLACEMENT_3D('',#11,#1,#2);
#18=VECTOR('',#1,1.);
#19=VECTOR('',#2,1.);
#20=VECTOR('',#3,1.);
#21=VECTOR('',#4,1.);
#22=VECTOR('',#5,1.);
#30=CARTESIAN_POINT('',({x0:.15},{y0:.15},0.));
#31=CARTESIAN_POINT('',({x1:.15},{y1:.15},0.));
#32=CARTESIAN_POINT('',({x2:.15},{y2:.15},0.));
#33=CARTESIAN_POINT('',({x3:.15},{y3:.15},0.));
#34=CARTESIAN_POINT('',(-10.,{y3:.15},0.));
#35=CARTESIAN_POINT('',(-10.,-10.,0.));
#36=CARTESIAN_POINT('',(10.,-10.,0.));
#37=CARTESIAN_POINT('',(10.,10.,0.));
#38=CARTESIAN_POINT('',(-10.,10.,0.));
#39=CARTESIAN_POINT('',(-10.,{y0:.15},0.));
#40=CARTESIAN_POINT('',({x0:.15},{y0:.15},{h:.15}));
#41=CARTESIAN_POINT('',({x1:.15},{y1:.15},{h:.15}));
#42=CARTESIAN_POINT('',({x2:.15},{y2:.15},{h:.15}));
#43=CARTESIAN_POINT('',({x3:.15},{y3:.15},{h:.15}));
#44=CARTESIAN_POINT('',(-10.,{y3:.15},{h:.15}));
#45=CARTESIAN_POINT('',(-10.,-10.,{h:.15}));
#46=CARTESIAN_POINT('',(10.,-10.,{h:.15}));
#47=CARTESIAN_POINT('',(10.,10.,{h:.15}));
#48=CARTESIAN_POINT('',(-10.,10.,{h:.15}));
#49=CARTESIAN_POINT('',(-10.,{y0:.15},{h:.15}));
#50=VERTEX_POINT('',#30);
#51=VERTEX_POINT('',#31);
#52=VERTEX_POINT('',#32);
#53=VERTEX_POINT('',#33);
#54=VERTEX_POINT('',#34);
#55=VERTEX_POINT('',#35);
#56=VERTEX_POINT('',#36);
#57=VERTEX_POINT('',#37);
#58=VERTEX_POINT('',#38);
#59=VERTEX_POINT('',#39);
#60=VERTEX_POINT('',#40);
#61=VERTEX_POINT('',#41);
#62=VERTEX_POINT('',#42);
#63=VERTEX_POINT('',#43);
#64=VERTEX_POINT('',#44);
#65=VERTEX_POINT('',#45);
#66=VERTEX_POINT('',#46);
#67=VERTEX_POINT('',#47);
#68=VERTEX_POINT('',#48);
#69=VERTEX_POINT('',#49);
#70=CIRCLE('',#12,{r:.15});
#71=CIRCLE('',#13,{r:.15});
#72=LINE('',#31,#22);
#73=LINE('',#41,#22);
#74=LINE('',#33,#20);
#75=LINE('',#43,#20);
#76=LINE('',#34,#22);
#77=LINE('',#44,#22);
#78=LINE('',#35,#19);
#79=LINE('',#45,#19);
#80=LINE('',#36,#21);
#81=LINE('',#46,#21);
#82=LINE('',#37,#20);
#83=LINE('',#47,#20);
#84=LINE('',#38,#22);
#85=LINE('',#48,#22);
#86=LINE('',#39,#19);
#87=LINE('',#49,#19);
#88=LINE('',#30,#18);
#89=LINE('',#31,#18);
#90=LINE('',#32,#18);
#91=LINE('',#33,#18);
#92=LINE('',#34,#18);
#93=LINE('',#35,#18);
#94=LINE('',#36,#18);
#95=LINE('',#37,#18);
#96=LINE('',#38,#18);
#97=LINE('',#39,#18);
#100=EDGE_CURVE('',#51,#50,#70,.T.);
#101=EDGE_CURVE('',#51,#52,#72,.T.);
#102=EDGE_CURVE('',#53,#52,#70,.T.);
#103=EDGE_CURVE('',#53,#54,#74,.T.);
#104=EDGE_CURVE('',#54,#55,#76,.T.);
#105=EDGE_CURVE('',#55,#56,#78,.T.);
#106=EDGE_CURVE('',#56,#57,#80,.T.);
#107=EDGE_CURVE('',#57,#58,#82,.T.);
#108=EDGE_CURVE('',#58,#59,#84,.T.);
#109=EDGE_CURVE('',#59,#50,#86,.T.);
#110=EDGE_CURVE('',#61,#60,#71,.T.);
#111=EDGE_CURVE('',#61,#62,#73,.T.);
#112=EDGE_CURVE('',#63,#62,#71,.T.);
#113=EDGE_CURVE('',#63,#64,#75,.T.);
#114=EDGE_CURVE('',#64,#65,#77,.T.);
#115=EDGE_CURVE('',#65,#66,#79,.T.);
#116=EDGE_CURVE('',#66,#67,#81,.T.);
#117=EDGE_CURVE('',#67,#68,#83,.T.);
#118=EDGE_CURVE('',#68,#69,#85,.T.);
#119=EDGE_CURVE('',#69,#60,#87,.T.);
#120=EDGE_CURVE('',#50,#60,#88,.T.);
#121=EDGE_CURVE('',#51,#61,#89,.T.);
#122=EDGE_CURVE('',#52,#62,#90,.T.);
#123=EDGE_CURVE('',#53,#63,#91,.T.);
#124=EDGE_CURVE('',#54,#64,#92,.T.);
#125=EDGE_CURVE('',#55,#65,#93,.T.);
#126=EDGE_CURVE('',#56,#66,#94,.T.);
#127=EDGE_CURVE('',#57,#67,#95,.T.);
#128=EDGE_CURVE('',#58,#68,#96,.T.);
#129=EDGE_CURVE('',#59,#69,#97,.T.);
#130=AXIS2_PLACEMENT_3D('',#31,#3,#5);
#131=AXIS2_PLACEMENT_3D('',#33,#4,#3);
#132=AXIS2_PLACEMENT_3D('',#34,#3,#5);
#133=AXIS2_PLACEMENT_3D('',#35,#5,#2);
#134=AXIS2_PLACEMENT_3D('',#36,#2,#4);
#135=AXIS2_PLACEMENT_3D('',#37,#4,#3);
#136=AXIS2_PLACEMENT_3D('',#38,#3,#5);
#137=AXIS2_PLACEMENT_3D('',#39,#5,#2);
#140=PLANE('',#16);
#141=PLANE('',#17);
#142=CYLINDRICAL_SURFACE('',#14,{r:.15});
#143=CYLINDRICAL_SURFACE('',#15,{r:.15});
#144=PLANE('',#130);
#145=PLANE('',#131);
#146=PLANE('',#132);
#147=PLANE('',#133);
#148=PLANE('',#134);
#149=PLANE('',#135);
#150=PLANE('',#136);
#151=PLANE('',#137);
#160=ORIENTED_EDGE('',*,*,#109,.F.);
#161=ORIENTED_EDGE('',*,*,#108,.F.);
#162=ORIENTED_EDGE('',*,*,#107,.F.);
#163=ORIENTED_EDGE('',*,*,#106,.F.);
#164=ORIENTED_EDGE('',*,*,#105,.F.);
#165=ORIENTED_EDGE('',*,*,#104,.F.);
#166=ORIENTED_EDGE('',*,*,#103,.F.);
#167=ORIENTED_EDGE('',*,*,#102,.T.);
#168=ORIENTED_EDGE('',*,*,#101,.F.);
#169=ORIENTED_EDGE('',*,*,#100,.T.);
#170=EDGE_LOOP('',(#160,#161,#162,#163,#164,#165,#166,#167,#168,#169));
#171=FACE_OUTER_BOUND('',#170,.T.);
#172=ADVANCED_FACE('',(#171),#140,.F.);
#180=ORIENTED_EDGE('',*,*,#110,.F.);
#181=ORIENTED_EDGE('',*,*,#111,.T.);
#182=ORIENTED_EDGE('',*,*,#112,.F.);
#183=ORIENTED_EDGE('',*,*,#113,.T.);
#184=ORIENTED_EDGE('',*,*,#114,.T.);
#185=ORIENTED_EDGE('',*,*,#115,.T.);
#186=ORIENTED_EDGE('',*,*,#116,.T.);
#187=ORIENTED_EDGE('',*,*,#117,.T.);
#188=ORIENTED_EDGE('',*,*,#118,.T.);
#189=ORIENTED_EDGE('',*,*,#119,.T.);
#190=EDGE_LOOP('',(#180,#181,#182,#183,#184,#185,#186,#187,#188,#189));
#191=FACE_OUTER_BOUND('',#190,.T.);
#192=ADVANCED_FACE('',(#191),#141,.T.);
#200=ORIENTED_EDGE('',*,*,#100,.F.);
#201=ORIENTED_EDGE('',*,*,#121,.T.);
#202=ORIENTED_EDGE('',*,*,#110,.T.);
#203=ORIENTED_EDGE('',*,*,#120,.F.);
#204=EDGE_LOOP('',(#200,#201,#202,#203));
#205=FACE_OUTER_BOUND('',#204,.T.);
#206=ADVANCED_FACE('',(#205),#142,.F.);
#210=ORIENTED_EDGE('',*,*,#101,.T.);
#211=ORIENTED_EDGE('',*,*,#122,.T.);
#212=ORIENTED_EDGE('',*,*,#111,.F.);
#213=ORIENTED_EDGE('',*,*,#121,.F.);
#214=EDGE_LOOP('',(#210,#211,#212,#213));
#215=FACE_OUTER_BOUND('',#214,.T.);
#216=ADVANCED_FACE('',(#215),#144,.T.);
#220=ORIENTED_EDGE('',*,*,#102,.F.);
#221=ORIENTED_EDGE('',*,*,#123,.T.);
#222=ORIENTED_EDGE('',*,*,#112,.T.);
#223=ORIENTED_EDGE('',*,*,#122,.F.);
#224=EDGE_LOOP('',(#220,#221,#222,#223));
#225=FACE_OUTER_BOUND('',#224,.T.);
#226=ADVANCED_FACE('',(#225),#143,.F.);
#230=ORIENTED_EDGE('',*,*,#103,.T.);
#231=ORIENTED_EDGE('',*,*,#124,.T.);
#232=ORIENTED_EDGE('',*,*,#113,.F.);
#233=ORIENTED_EDGE('',*,*,#123,.F.);
#234=EDGE_LOOP('',(#230,#231,#232,#233));
#235=FACE_OUTER_BOUND('',#234,.T.);
#236=ADVANCED_FACE('',(#235),#145,.T.);
#240=ORIENTED_EDGE('',*,*,#104,.T.);
#241=ORIENTED_EDGE('',*,*,#125,.T.);
#242=ORIENTED_EDGE('',*,*,#114,.F.);
#243=ORIENTED_EDGE('',*,*,#124,.F.);
#244=EDGE_LOOP('',(#240,#241,#242,#243));
#245=FACE_OUTER_BOUND('',#244,.T.);
#246=ADVANCED_FACE('',(#245),#146,.T.);
#250=ORIENTED_EDGE('',*,*,#105,.T.);
#251=ORIENTED_EDGE('',*,*,#126,.T.);
#252=ORIENTED_EDGE('',*,*,#115,.F.);
#253=ORIENTED_EDGE('',*,*,#125,.F.);
#254=EDGE_LOOP('',(#250,#251,#252,#253));
#255=FACE_OUTER_BOUND('',#254,.T.);
#256=ADVANCED_FACE('',(#255),#147,.T.);
#260=ORIENTED_EDGE('',*,*,#106,.T.);
#261=ORIENTED_EDGE('',*,*,#127,.T.);
#262=ORIENTED_EDGE('',*,*,#116,.F.);
#263=ORIENTED_EDGE('',*,*,#126,.F.);
#264=EDGE_LOOP('',(#260,#261,#262,#263));
#265=FACE_OUTER_BOUND('',#264,.T.);
#266=ADVANCED_FACE('',(#265),#148,.T.);
#270=ORIENTED_EDGE('',*,*,#107,.T.);
#271=ORIENTED_EDGE('',*,*,#128,.T.);
#272=ORIENTED_EDGE('',*,*,#117,.F.);
#273=ORIENTED_EDGE('',*,*,#127,.F.);
#274=EDGE_LOOP('',(#270,#271,#272,#273));
#275=FACE_OUTER_BOUND('',#274,.T.);
#276=ADVANCED_FACE('',(#275),#149,.T.);
#280=ORIENTED_EDGE('',*,*,#108,.T.);
#281=ORIENTED_EDGE('',*,*,#129,.T.);
#282=ORIENTED_EDGE('',*,*,#118,.F.);
#283=ORIENTED_EDGE('',*,*,#128,.F.);
#284=EDGE_LOOP('',(#280,#281,#282,#283));
#285=FACE_OUTER_BOUND('',#284,.T.);
#286=ADVANCED_FACE('',(#285),#150,.T.);
#290=ORIENTED_EDGE('',*,*,#109,.T.);
#291=ORIENTED_EDGE('',*,*,#120,.T.);
#292=ORIENTED_EDGE('',*,*,#119,.F.);
#293=ORIENTED_EDGE('',*,*,#129,.F.);
#294=EDGE_LOOP('',(#290,#291,#292,#293));
#295=FACE_OUTER_BOUND('',#294,.T.);
#296=ADVANCED_FACE('',(#295),#151,.T.);
#300=CLOSED_SHELL('',(#172,#192,#206,#216,#226,#236,#246,#256,#266,#276,#286,#296));
#301=MANIFOLD_SOLID_BREP('',#300);
#302=AXIS2_PLACEMENT_3D('',#10,$,$);
#303=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#304=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#303))REPRESENTATION_CONTEXT('',''));
#305=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#302,#301),#304);
ENDSEC;
END-ISO-10303-21;"
    )
}

#[test]
fn merging_periodic_cylinder_halves_across_parameter_seam() {
    let r = 2.0_f64;
    let h = 5.0_f64;
    let y_slot = r * golf_spaces::real::sin(135_f64.to_radians());
    let block = placed_box(20., 20., h, [-10., -10., 0.]);
    let cyl = moved(&centred_cylinder(r, h + 2.), 0., 0., 0.5 * h);
    let slot = placed_box(12. - y_slot, 2. * y_slot, h + 2., [-12., -y_slot, -1.]);
    let (with_cyl, _) = edit_fork(&block, |t| boolean(t, &cyl, BooleanOp::Cut)).expect("cut cyl");
    let (expected, _) =
        edit_fork(&with_cyl, |t| boolean(t, &slot, BooleanOp::Cut)).expect("cut slot");

    let bevel_x = r * golf_spaces::real::cos(30_f64.to_radians());
    for &(seam_a, seam_b, circ_ref) in &[
        (0., 0., 0.),
        (45., 45., 0.),
        (90., 90., 0.),
        (135., 135., 0.),
        (180., 180., 0.),
        (-90., -90., 0.),
        (-45., -45., 0.),
        (90., -90., 180.),
        (180., 0., 90.),
    ] {
        let text = relief_corner_270_step(seam_a, seam_b, circ_ref);
        let part = read_step(&text);
        assert!(
            part.validate().is_empty(),
            "invalid fixture for seam=({seam_a}, {seam_b}, {circ_ref}): {:?}",
            part.validate()
        );
        let cyl_halves: Vec<FaceKey> = part
            .faces()
            .filter(|&(f, _)| {
                matches!(
                    part.face(f).expect("f").surface_local().as_geometry(),
                    Surface::Cylinder(c) if (c.radius() - r).abs() < 0.01
                )
            })
            .map(|(f, _)| f)
            .collect();
        assert_eq!(cyl_halves.len(), 2);
        let bevel = faces_where(&part, |p| (p.x - bevel_x).abs() < 0.01 && p.y.abs() < 0.9);
        assert_eq!(bevel.len(), 1);
        let (restored, rec) = edit_fork(&part, |t| remove_faces(t, &bevel)).unwrap_or_else(|e| {
            panic!("seam=({seam_a}, {seam_b}, {circ_ref}) failed to remove bevel: {e:?}")
        });
        assert_matches_part(
            &restored,
            &expected,
            RECORD_TOL,
            &format!("270-degree relief corner seam=({seam_a}, {seam_b}, {circ_ref})"),
        );
        let low_cyl = cyl_halves[0].min(cyl_halves[1]);
        let high_cyl = cyl_halves[0].max(cyl_halves[1]);
        let low_after = rec
            .revisions
            .face(low_cyl)
            .expect("revisions")
            .expect("lower cylinder half survives");
        assert!(restored.face_record(low_after).is_ok());
        assert!(rec.removed.contains(&Entity::Face(high_cyl)));
        assert!(rec.removed.contains(&Entity::Face(bevel[0])));
    }
}

#[test]
fn removing_convex_fillet_ending_under_ceiling_and_on_floor_shortens_kept_edge() {
    let base = placed_box(20., 20., 10., [0., 0., 0.]);

    // 1. Ceiling (chain 18 shape): convex vertical fillet ending under a notch ceiling.
    let notch = placed_box(12., 12., 6., [10., -2., -1.]);
    let (notched, _) = edit_fork(&base, |t| boolean(t, &notch, BooleanOp::Cut)).expect("notch");
    let v_edge = edges_where(&notched, |a, b| {
        (a.x - 10.).abs() < 0.01
            && (b.x - 10.).abs() < 0.01
            && a.y.abs() < 0.01
            && b.y.abs() < 0.01
            && (a.z - b.z).abs() > 4.
    });
    assert_eq!(v_edge.len(), 1);
    let (filleted, fil_rec) =
        edit_fork(&notched, |t| fillet(t, &v_edge, 2.)).expect("ceiling fillet builds");
    let fillet_faces: Vec<FaceKey> = fil_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(fillet_faces.len(), 1);
    let e_fg = edges_where(&filleted, |a, b| {
        a.y.abs() < 0.01
            && b.y.abs() < 0.01
            && (a.z - 5.).abs() < 0.01
            && (b.z - 5.).abs() < 0.01
            && (a.x.min(b.x) - 8.).abs() < 0.01
            && (a.x.max(b.x) - 20.).abs() < 0.01
    });
    assert_eq!(e_fg.len(), 1);
    let (restored, rec) = edit_fork(&filleted, |t| remove_faces(t, &fillet_faces))
        .expect("ceiling convex fillet removed");
    assert_matches_part(&restored, &notched, RECORD_TOL, "ceiling shortened edge");
    let e_fg_after = rec
        .revisions
        .edge(e_fg[0])
        .expect("revisions")
        .expect("shortened ceiling-wall edge keeps its key");
    let [p0, p1] = restored
        .edge(e_fg_after)
        .expect("edge")
        .vertex_positions()
        .expect("ends");
    assert!((p0.raw().x.min(p1.raw().x) - 10.).abs() <= RECORD_TOL);
    assert!((p0.raw().x.max(p1.raw().x) - 20.).abs() <= RECORD_TOL);
    assert!(rec.removed.contains(&Entity::Face(fillet_faces[0])));

    // 2. Floor (chain 25 shape): convex vertical fillet ending on a ledge floor.
    let ledge_cut = placed_box(12., 12., 6., [10., -2., 5.]);
    let (ledged, _) = edit_fork(&base, |t| boolean(t, &ledge_cut, BooleanOp::Cut)).expect("ledge");
    let v_edge_f = edges_where(&ledged, |a, b| {
        (a.x - 10.).abs() < 0.01
            && (b.x - 10.).abs() < 0.01
            && a.y.abs() < 0.01
            && b.y.abs() < 0.01
            && (a.z - b.z).abs() > 4.
    });
    assert_eq!(v_edge_f.len(), 1);
    let (filleted_f, fil_rec_f) =
        edit_fork(&ledged, |t| fillet(t, &v_edge_f, 2.)).expect("floor fillet builds");
    let fillet_faces_f: Vec<FaceKey> = fil_rec_f
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(fillet_faces_f.len(), 1);
    let e_fg_f = edges_where(&filleted_f, |a, b| {
        a.y.abs() < 0.01
            && b.y.abs() < 0.01
            && (a.z - 5.).abs() < 0.01
            && (b.z - 5.).abs() < 0.01
            && (a.x.min(b.x) - 8.).abs() < 0.01
            && (a.x.max(b.x) - 20.).abs() < 0.01
    });
    assert_eq!(e_fg_f.len(), 1);
    let (restored_f, rec_f) = edit_fork(&filleted_f, |t| remove_faces(t, &fillet_faces_f))
        .expect("floor convex fillet removed");
    assert_matches_part(&restored_f, &ledged, RECORD_TOL, "floor shortened edge");
    let e_fg_f_after = rec_f
        .revisions
        .edge(e_fg_f[0])
        .expect("revisions")
        .expect("shortened floor-wall edge keeps its key");
    let [fp0, fp1] = restored_f
        .edge(e_fg_f_after)
        .expect("edge")
        .vertex_positions()
        .expect("ends");
    assert!((fp0.raw().x.min(fp1.raw().x) - 10.).abs() <= RECORD_TOL);
    assert!((fp0.raw().x.max(fp1.raw().x) - 20.).abs() <= RECORD_TOL);
    assert!(rec_f.removed.contains(&Entity::Face(fillet_faces_f[0])));
}

#[test]
fn removing_convex_fillet_shortening_circular_arc_kept_edge() {
    // 1. 180-degree circular arc between cylindrical wall and notch ceiling shortened by fillet
    //    removal.
    let (cyl_raw, _) = cylinder(10., 10.).expect("cyl");
    let cyl_notch = placed_box(12., 24., 6., [0., -12., -1.]);
    let (cyl_notched, _) =
        edit_fork(&cyl_raw, |t| boolean(t, &cyl_notch, BooleanOp::Cut)).expect("cyl notch");
    let arc_v_edge = edges_where(&cyl_notched, |a, b| {
        a.x.abs() < 0.01
            && b.x.abs() < 0.01
            && (a.y - 10.).abs() < 0.01
            && (b.y - 10.).abs() < 0.01
            && (a.z - b.z).abs() > 4.
    });
    assert_eq!(arc_v_edge.len(), 1);
    let (cyl_filleted, cyl_rec) =
        edit_fork(&cyl_notched, |t| fillet(t, &arc_v_edge, 2.)).expect("arc fillet builds");
    let cyl_fillet_faces: Vec<FaceKey> = cyl_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(cyl_fillet_faces.len(), 1);
    let arc_edges: Vec<EdgeKey> = cyl_filleted
        .edges()
        .filter(|&(ek, rec)| {
            rec.curve_local().as_free().is_some_and(|(c, _)| {
                matches!(c.as_ref(), Curve::Circle(circ) if (circ.radius() - 10.).abs() < 0.01)
            }) && cyl_filleted
                .edge(ek)
                .expect("e")
                .vertex_positions()
                .is_ok_and(|[a, b]| (a.raw().z - 5.).abs() < 0.01 && (b.raw().z - 5.).abs() < 0.01)
        })
        .map(|(ek, _)| ek)
        .collect();
    assert_eq!(arc_edges.len(), 1);
    let (restored, rec) = edit_fork(&cyl_filleted, |t| remove_faces(t, &cyl_fillet_faces))
        .expect("circular arc shortened cleanly");
    assert_matches_part(
        &restored,
        &cyl_notched,
        RECORD_TOL,
        "shortened circular arc",
    );
    let arc_after = rec
        .revisions
        .edge(arc_edges[0])
        .expect("revisions")
        .expect("shortened circular arc keeps its key");
    let (a0, a1) = restored.edge_record(arc_after).expect("arc rec").range();
    assert!(((a1.0 - a0.0) - PI * 10.).abs() <= RECORD_TOL);

    // 1b. Same circular rim with its far vertex offset from the circle by 5e-5 mm (well above
    //     edge tolerance 1e-7 mm, within validation's `vertex_tol + edge_tol` allowance): the
    //     periodic outward walk limit and shortened result are unchanged.
    let far_v = cyl_filleted
        .edge_record(arc_edges[0])
        .expect("arc rec")
        .ends()
        .into_iter()
        .find(|&v| cyl_filleted.vertex(v).expect("v").point_local().y < 0.)
        .expect("far vertex at y = -10");
    let far_pt = cyl_filleted.vertex(far_v).expect("v").point_local();
    let (cyl_filleted_copy, _) = cyl_filleted.fork().expect("fork");
    let mut op = Operation::new(cyl_filleted_copy).expect("op opens");
    {
        let mut batch = op.batch().expect("batch opens");
        let vref = batch.vertex(far_v).expect("vref");
        batch
            .set_vertex_point(vref, far_pt + Vector3::new(0., -5e-5, 0.))
            .expect("offset far vertex");
        batch
            .set_vertex_tolerance(vref, 1e-4, false)
            .expect("raise vertex tolerance");
        batch.materialize().expect("materialize");
    }
    let (perturbed, p_changes) = op.commit().expect("commit");
    assert!(
        perturbed.validate().is_empty(),
        "perturbed rim validates: {:?}",
        perturbed.validate()
    );
    let perturbed_fillet: Vec<FaceKey> = cyl_fillet_faces
        .iter()
        .map(|&f| p_changes.face(f).expect("f").expect("fillet face kept"))
        .collect();
    let perturbed_arc = p_changes
        .edge(arc_edges[0])
        .expect("e")
        .expect("arc edge kept");
    let (restored_offset, rec_offset) =
        edit_fork(&perturbed, |t| remove_faces(t, &perturbed_fillet))
            .expect("circular arc with offset far vertex shortens cleanly");
    assert!(
        restored_offset.validate().is_empty(),
        "restored offset rim validates: {:?}",
        restored_offset.validate()
    );
    assert_eq!(restored_offset.faces().count(), cyl_notched.faces().count());
    assert_eq!(restored_offset.edges().count(), cyl_notched.edges().count());
    assert_eq!(
        restored_offset.vertices().count(),
        cyl_notched.vertices().count()
    );
    let arc_offset_after = rec_offset
        .revisions
        .edge(perturbed_arc)
        .expect("revisions")
        .expect("offset circular arc keeps its key");
    let (oa0, oa1) = restored_offset
        .edge_record(arc_offset_after)
        .expect("arc rec")
        .range();
    assert!(((oa1.0 - oa0.0) - (a1.0 - a0.0)).abs() <= RECORD_TOL);

    // 2. Cut passes the old midpoint of the circular arc while the entire circle sits inside the
    //    opening's search box (tall r = 5 half-cylinder, surviving arc ~11.5 deg vs old ~45.6 deg).
    let (tall_cyl, _) = cylinder(5., 20.).expect("tall cyl");
    let half_cut = placed_box(10., 20., 22., [-10., -10., -1.]);
    let (half_cyl, _) =
        edit_fork(&tall_cyl, |t| boolean(t, &half_cut, BooleanOp::Cut)).expect("half cyl");
    let small_notch = placed_box(2., 10., 16., [-1., 0., -1.]);
    let (expected_short, _) = edit_fork(&half_cyl, |t| boolean(t, &small_notch, BooleanOp::Cut))
        .expect("small notch cuts");
    let short_v_edge = edges_where(&expected_short, |a, b| {
        (a.x - 1.).abs() < 0.01
            && (b.x - 1.).abs() < 0.01
            && a.y > 4.5
            && b.y > 4.5
            && (a.z - b.z).abs() > 10.
    });
    assert_eq!(short_v_edge.len(), 1);
    let (filleted_short, short_rec) =
        edit_fork(&expected_short, |t| fillet(t, &short_v_edge, 1.5)).expect("short arc fillet");
    let short_fillet_faces: Vec<FaceKey> = short_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(short_fillet_faces.len(), 1);
    let short_arc_edges: Vec<EdgeKey> = filleted_short
        .edges()
        .filter(|&(ek, rec)| {
            rec.curve_local().as_free().is_some_and(|(c, _)| {
                matches!(c.as_ref(), Curve::Circle(circ) if (circ.radius() - 5.).abs() < 0.01)
            }) && filleted_short
                .edge(ek)
                .expect("e")
                .vertex_positions()
                .is_ok_and(|[a, b]| {
                    (a.raw().z - 15.).abs() < 0.01 && (b.raw().z - 15.).abs() < 0.01
                })
        })
        .map(|(ek, _)| ek)
        .collect();
    assert_eq!(short_arc_edges.len(), 1);
    let (old_lo, old_hi) = filleted_short
        .edge_record(short_arc_edges[0])
        .expect("old arc")
        .range();
    let old_span = old_hi.0 - old_lo.0;
    let (restored_short, rec_short) =
        edit_fork(&filleted_short, |t| remove_faces(t, &short_fillet_faces))
            .expect("arc cut past old midpoint succeeds without taking long way round");
    assert_matches_part(
        &restored_short,
        &expected_short,
        RECORD_TOL,
        "arc cut past old midpoint",
    );
    let short_arc_after = rec_short
        .revisions
        .edge(short_arc_edges[0])
        .expect("revisions")
        .expect("short arc keeps its key");
    let (new_lo, new_hi) = restored_short
        .edge_record(short_arc_after)
        .expect("new arc")
        .range();
    let new_span = new_hi.0 - new_lo.0;
    assert!(
        new_span < 0.5 * old_span,
        "cut must pass the old midpoint (old_span={old_span}, new_span={new_span})"
    );
}

#[test]
fn refusal_would_shrink_shortened_edge_marks_far_vertex_and_joined_component() {
    let base = placed_box(20., 20., 10., [0., 0., 0.]);
    let notch = placed_box(12., 12., 6., [10., -2., -1.]);
    let (notched, _) = edit_fork(&base, |t| boolean(t, &notch, BooleanOp::Cut)).expect("notch");
    let v_edge = edges_where(&notched, |a, b| {
        (a.x - 10.).abs() < 0.01
            && (b.x - 10.).abs() < 0.01
            && a.y.abs() < 0.01
            && b.y.abs() < 0.01
            && (a.z - b.z).abs() > 4.
    });
    assert_eq!(v_edge.len(), 1);
    let (filleted, fil_rec) =
        edit_fork(&notched, |t| fillet(t, &v_edge, 2.)).expect("ceiling fillet builds");
    let fillet_faces: Vec<FaceKey> = fil_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(fillet_faces.len(), 1);
    let ceiling = faces_where(&filleted, |p| (p.z - 5.).abs() < 0.01);
    assert_eq!(ceiling.len(), 1);
    let outer_wall = faces_where(&filleted, |p| p.y.abs() < 0.01);
    assert_eq!(outer_wall.len(), 1);

    // 1. Mark inside the ceiling's lost sliver -> WouldShrink naming ceiling, part unchanged.
    {
        let mut marked = filleted.fork().expect("fork").0;
        let (mark_line, mark_iso) =
            Line::between(&Point3::new(8.5, 0.2, 5.), &Point3::new(9.8, 0.2, 5.))
                .expect("mark line");
        let mark_len = mark_line.length();
        let mark_curve = SpaceCurve::Free(std::sync::Arc::new(Placed::new(
            Curve::Line(mark_line),
            Rigid::new(mark_iso).expect("rigid"),
        )));
        let mark_rec = add_mark(
            &mut marked,
            ceiling[0],
            &mark_curve,
            (0., mark_len),
            TEST_ENTITY_TOL,
        )
        .expect("mark adds");
        let marked_fillet = mark_rec
            .record
            .revisions
            .face(fillet_faces[0])
            .expect("rev")
            .expect("fillet survives");
        let marked_ceiling = mark_rec
            .record
            .revisions
            .face(ceiling[0])
            .expect("rev")
            .expect("ceiling survives");
        let snapshot = marked.fork().expect("snap").0;
        let err = remove_faces(&mut marked, &[marked_fillet])
            .expect_err("mark in lost sliver must refuse");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::WouldShrink,
                faces: vec![marked_ceiling],
            }
        );
        assert_part_unchanged(&marked, &snapshot, "mark in shortened-edge lost sliver");
    }

    // 2. Cut reaching E's far vertex -> WouldShrink, part unchanged.
    {
        let block = placed_box(10., 10., 10., [0., 0., 0.]);
        let mut sk = Sketch::new(SketchSurface::XY);
        sk.polygon(&[
            Point2::new(8., -1.),
            Point2::new(11., -1.),
            Point2::new(11., 8.),
            Point2::new(6., 8.),
            Point2::new(8., 4.),
        ]);
        let reg = regions(&wires(&sk, 1e-9).expect("wires"))
            .into_iter()
            .next()
            .expect("region");
        let (cutter_raw, _) =
            extrude(&reg, &Isometry3::IDENTITY, 6.).expect("wedge notch extrudes");
        let cutter = moved(&cutter_raw, 0., 0., -1.);
        let (with_wedge, _) =
            edit_fork(&block, |t| boolean(t, &cutter, BooleanOp::Cut)).expect("wedge cuts");
        let bevel = faces_where(&with_wedge, |p| {
            (p.x - 8.).abs() < 0.01 && p.y > 0.1 && p.y < 3.9 && p.z < 4.99
        });
        assert_eq!(bevel.len(), 1);
        let snapshot = with_wedge.fork().expect("snap").0;
        let mut attempt = with_wedge;
        let err = remove_faces(&mut attempt, &bevel)
            .expect_err("cut reaching E's far vertex must refuse");
        assert!(
            matches!(
                err,
                OpError::RemoveFailed {
                    reason: RemoveReason::WouldShrink,
                    ..
                }
            ),
            "expected WouldShrink when cut reaches E's far vertex, got {err:?}"
        );
        assert_part_unchanged(&attempt, &snapshot, "cut reaching far vertex");
    }

    // 3. Shortened edge that is also a member of a JoinKept component -> WouldShrink naming F and G.
    {
        let slot = placed_box(2., 4., 4., [14., -1., 3.]);
        let (with_slot, slot_rec) =
            edit_fork(&filleted, |t| boolean(t, &slot, BooleanOp::Cut)).expect("slot cuts");
        let slot_faces: Vec<FaceKey> = slot_rec
            .made
            .iter()
            .filter_map(|e| match *e {
                Entity::Face(f) => Some(f),
                _ => None,
            })
            .collect();
        let fil_after = slot_rec
            .revisions
            .face(fillet_faces[0])
            .expect("rev")
            .expect("fillet survives");
        let ceil_after = slot_rec
            .revisions
            .face(ceiling[0])
            .expect("rev")
            .expect("ceiling survives");
        let wall_after = slot_rec
            .revisions
            .face(outer_wall[0])
            .expect("rev")
            .expect("wall survives");
        let mut to_remove = vec![fil_after];
        to_remove.extend(slot_faces);
        let mut expected_faces = vec![ceil_after, wall_after];
        expected_faces.sort();
        let snapshot = with_slot.fork().expect("snap").0;
        let mut attempt = with_slot;
        let err = remove_faces(&mut attempt, &to_remove)
            .expect_err("shortened edge in joined component must refuse");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::WouldShrink,
                faces: expected_faces,
            }
        );
        assert_part_unchanged(&attempt, &snapshot, "shortened edge in joined component");
    }

    // 4. One end of E shortened while the other end is extended -> WouldShrink naming F and G.
    {
        let far_edge = edges_where(&filleted, |a, b| {
            (a.x - 20.).abs() < 0.01
                && (b.x - 20.).abs() < 0.01
                && a.y.abs() < 0.01
                && b.y.abs() < 0.01
                && (a.z - b.z).abs() > 4.
        });
        assert_eq!(far_edge.len(), 1);
        let (with_chamfer, ch_rec) =
            edit_fork(&filleted, |t| chamfer(t, &far_edge, 2.)).expect("far chamfer builds");
        let ch_faces: Vec<FaceKey> = ch_rec
            .made
            .iter()
            .filter_map(|e| match *e {
                Entity::Face(f) => Some(f),
                _ => None,
            })
            .collect();
        assert_eq!(ch_faces.len(), 1);
        let fil_after = ch_rec
            .revisions
            .face(fillet_faces[0])
            .expect("rev")
            .expect("fillet survives");
        let ceil_after = ch_rec
            .revisions
            .face(ceiling[0])
            .expect("rev")
            .expect("ceiling survives");
        let wall_after = ch_rec
            .revisions
            .face(outer_wall[0])
            .expect("rev")
            .expect("wall survives");
        let mut expected_faces = vec![ceil_after, wall_after];
        expected_faces.sort();
        let snapshot = with_chamfer.fork().expect("snap").0;
        let mut attempt = with_chamfer;
        let err = remove_faces(&mut attempt, &[fil_after, ch_faces[0]])
            .expect_err("shortening one end while extending the other must refuse");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::WouldShrink,
                faces: expected_faces,
            }
        );
        assert_part_unchanged(&attempt, &snapshot, "shorten plus extend on one edge");
    }
}

#[test]
fn removing_opening_with_crossing_within_tolerance_of_corner_leaves_kept_edge_unchanged() {
    // Wall H runs from (10, 10) through W = (12 + eps, 0), strictly inside kept edge E (x in
    // [12, 20], y = 0, z = 6) at distance `eps` well below check_tol from corner V = (12, 0, 6).
    // Two removed step faces R1 ((12, 0) -> (10, 4)) and R2 ((10, 4) -> (x_H(4), 4)) keep every
    // input edge well above tolerance while placing H's crossing within check_tol of V.
    let eps = 0.25 * golf_core::part::BASE_TOLERANCE;
    let x_h_at_4 = 12. + eps - 0.4 * (2. + eps);
    let block = placed_box(20., 20., 10., [0., 0., 0.]);
    let mut notch_sk = Sketch::new(SketchSurface::XY);
    notch_sk.polygon(&[
        Point2::new(22., -2.),
        Point2::new(22., 10.),
        Point2::new(10., 10.),
        Point2::new(x_h_at_4, 4.),
        Point2::new(10., 4.),
        Point2::new(13., -2.),
    ]);
    let notch_reg = regions(&wires(&notch_sk, 1e-9).expect("notch wires"))
        .into_iter()
        .next()
        .expect("notch region");
    let (cutter_raw, _) = extrude(&notch_reg, &Isometry3::IDENTITY, 7.).expect("cutter extrudes");
    let cutter = moved(&cutter_raw, 0., 0., -1.);
    let (stepped, _) =
        edit_fork(&block, |t| boolean(t, &cutter, BooleanOp::Cut)).expect("stepped notch cuts");

    let mut expected_sk = Sketch::new(SketchSurface::XY);
    expected_sk.polygon(&[
        Point2::new(22., -2.),
        Point2::new(22., 10.),
        Point2::new(10., 10.),
        Point2::new(12. + eps + 0.2 * (2. + eps), -2.),
    ]);
    let expected_reg = regions(&wires(&expected_sk, 1e-9).expect("expected wires"))
        .into_iter()
        .next()
        .expect("expected region");
    let (expected_cutter_raw, _) =
        extrude(&expected_reg, &Isometry3::IDENTITY, 7.).expect("expected cutter extrudes");
    let expected_cutter = moved(&expected_cutter_raw, 0., 0., -1.);
    let (expected, _) = edit_fork(&block, |t| boolean(t, &expected_cutter, BooleanOp::Cut))
        .expect("expected notch cuts");

    let r1 = faces_where(&stepped, |p| {
        p.z > 0.5 && p.z < 5.5 && p.y > 0.5 && p.y < 3.5 && (p.x - (12. - 0.5 * p.y)).abs() < 0.05
    });
    let r2 = faces_where(&stepped, |p| {
        p.z > 0.5 && p.z < 5.5 && (p.y - 4.).abs() < 0.05 && p.x > 10.05 && p.x < x_h_at_4 - 0.05
    });
    assert_eq!(r1.len(), 1);
    assert_eq!(r2.len(), 1);

    let e_fg = edges_where(&stepped, |a, b| {
        a.y.abs() < 0.01
            && b.y.abs() < 0.01
            && (a.z - 6.).abs() < 0.01
            && (b.z - 6.).abs() < 0.01
            && (a.x.min(b.x) - 12.).abs() < 0.01
            && (a.x.max(b.x) - 20.).abs() < 0.01
    });
    assert_eq!(e_fg.len(), 1);
    let e_before_range = stepped.edge_record(e_fg[0]).expect("e").range();
    let e_before_ends = stepped.edge_record(e_fg[0]).expect("e").ends();

    let (restored, rec) =
        edit_fork(&stepped, |t| remove_faces(t, &[r1[0], r2[0]])).expect("within-tol closes");
    assert_matches_part(&restored, &expected, RECORD_TOL, "crossing within tol of V");

    let e_after = rec
        .revisions
        .edge(e_fg[0])
        .expect("revisions")
        .expect("kept edge keeps its key");
    let e_after_rec = restored.edge_record(e_after).expect("e after");
    assert_eq!(
        e_after_rec.range(),
        e_before_range,
        "kept edge range must be unchanged when crossing lies within tolerance of V"
    );
    assert_eq!(
        e_after_rec.ends().map(|v| v.index()),
        e_before_ends.map(|v| v.index()),
        "kept edge vertices must be unchanged when crossing lies within tolerance of V"
    );
}

#[test]
fn removing_corner_patch_and_vertical_fillet_extends_kept_base_fillet_to_wall() {
    // Pocket corner with chain 6's structure: a convex vertical fillet (r = 2) between wall
    // x = 10 and outer wall y = 0, ending under ceiling z = 6; a concave ceiling fillet (r = 0.5)
    // runs along wall x = 10 under ceiling z = 6 and wraps round the vertical fillet in a concave
    // torus corner patch while y = 0 and z = 6 meet in a sharp edge.
    let base = placed_box(20., 20., 12., [0., 0., 0.]);
    let notch = placed_box(12., 12., 7., [10., -2., -1.]);
    let (notched, _) = edit_fork(&base, |t| boolean(t, &notch, BooleanOp::Cut)).expect("notch");

    let vert_edge = edges_where(&notched, |a, b| {
        (a.x - 10.).abs() < 0.01
            && (b.x - 10.).abs() < 0.01
            && a.y.abs() < 0.01
            && b.y.abs() < 0.01
            && (a.z - b.z).abs() > 4.
    });
    assert_eq!(vert_edge.len(), 1);
    let ceil_edge_expected = edges_where(&notched, |a, b| {
        (a.x - 10.).abs() < 0.01
            && (b.x - 10.).abs() < 0.01
            && (a.z - 6.).abs() < 0.01
            && (b.z - 6.).abs() < 0.01
            && (a.y - b.y).abs() > 5.
    });
    assert_eq!(ceil_edge_expected.len(), 1);

    // Expected part: sharp vertical corner with the ceiling fillet run out to outer wall y = 0.
    let (expected, _) =
        edit_fork(&notched, |t| fillet(t, &ceil_edge_expected, 0.5)).expect("expected fillet");

    // Input part: vertical convex fillet first, then concave ceiling fillet + torus corner patch.
    let (with_vert, vert_rec) =
        edit_fork(&notched, |t| fillet(t, &vert_edge, 2.)).expect("vertical fillet builds");
    let vert_fillet_orig: Vec<FaceKey> = vert_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(vert_fillet_orig.len(), 1);

    let ceil_chain_edges = edges_where(&with_vert, |a, b| {
        (a.z - 6.).abs() < 0.01
            && (b.z - 6.).abs() < 0.01
            && a.x <= 10.01
            && b.x <= 10.01
            && a.x >= 7.99
            && b.x >= 7.99
            && a.y <= 10.01
            && b.y <= 10.01
            && !(a.y.abs() < 0.01 && b.y.abs() < 0.01)
            && !((a.y - 10.).abs() < 0.01 && (b.y - 10.).abs() < 0.01)
    });
    assert_eq!(ceil_chain_edges.len(), 2);
    let (corner, ceil_rec) =
        edit_fork(&with_vert, |t| fillet(t, &ceil_chain_edges, 0.5)).expect("ceiling chain builds");

    let vert_fillet = ceil_rec
        .revisions
        .face(vert_fillet_orig[0])
        .expect("revisions")
        .expect("vertical fillet survives");
    let ceil_made: Vec<FaceKey> = ceil_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(ceil_made.len(), 2);
    let torus_patch = ceil_made
        .iter()
        .copied()
        .find(|&f| {
            matches!(
                corner.face(f).expect("f").surface_local().as_geometry(),
                Surface::Torus(_)
            )
        })
        .expect("torus corner patch");
    let kept_base_fillet = ceil_made
        .iter()
        .copied()
        .find(|&f| {
            matches!(
                corner.face(f).expect("f").surface_local().as_geometry(),
                Surface::Cylinder(_)
            )
        })
        .expect("kept base cylinder fillet");

    // Verify `fillet_chains` matches headstage's chain structure: the kept base fillet and torus
    // corner patch belong to one concave chain while the vertical fillet is its own convex chain.
    let all_fillets: Vec<_> = corner
        .faces()
        .filter_map(|(fk, _)| golf_ops::blends::fillet_face(&corner, fk).ok().flatten())
        .collect();
    let (chains, skipped) = golf_ops::blends::fillet_chains(&corner, &all_fillets);
    assert!(skipped.is_empty(), "unexpected blend skips: {skipped:?}");
    let base_chain = chains
        .iter()
        .find(|c| c.faces.contains(&kept_base_fillet))
        .expect("kept base fillet chain");
    assert!(
        base_chain.faces.contains(&torus_patch),
        "torus patch must share a fillet chain with the kept base fillet"
    );
    assert!(
        !base_chain.faces.contains(&vert_fillet),
        "vertical fillet must be in its own separate chain"
    );
    let vert_chain = chains
        .iter()
        .find(|c| c.faces.contains(&vert_fillet))
        .expect("vertical fillet chain");
    assert_eq!(vert_chain.faces, vec![vert_fillet]);

    let sharp_edge_before = edges_where(&corner, |a, b| {
        a.y.abs() < 0.01
            && b.y.abs() < 0.01
            && (a.z - 6.).abs() < 0.01
            && (b.z - 6.).abs() < 0.01
            && (a.x.max(b.x) - 20.).abs() < 0.01
    });
    assert_eq!(sharp_edge_before.len(), 1);

    let (restored, rec) = edit_fork(&corner, |t| remove_faces(t, &[vert_fillet, torus_patch]))
        .expect("removing vertical fillet and torus keeps and extends base fillet");
    assert_matches_part(
        &restored,
        &expected,
        RECORD_TOL,
        "corner patch removed keeping base fillet",
    );
    assert!(rec.removed.contains(&Entity::Face(vert_fillet)));
    assert!(rec.removed.contains(&Entity::Face(torus_patch)));
    let base_after = rec
        .revisions
        .face(kept_base_fillet)
        .expect("revisions")
        .expect("base fillet survives");
    let base_touches_front = restored
        .face(base_after)
        .expect("base face")
        .loops()
        .iter()
        .flatten()
        .any(|c| {
            restored
                .edge(c.edge_key())
                .expect("e")
                .vertex_positions()
                .is_ok_and(|[a, b]| a.raw().y.abs() < 0.01 && b.raw().y.abs() < 0.01)
        });
    assert!(
        base_touches_front,
        "extended base fillet must reach the outer wall y = 0"
    );
    let sharp_edge_after = rec
        .revisions
        .edge(sharp_edge_before[0])
        .expect("revisions")
        .expect("shortened sharp edge keeps its key");
    let [sp0, sp1] = restored
        .edge(sharp_edge_after)
        .expect("sharp edge")
        .vertex_positions()
        .expect("ends");
    assert!((sp0.raw().x.min(sp1.raw().x) - 10.5).abs() <= RECORD_TOL);
    assert!((sp0.raw().x.max(sp1.raw().x) - 20.).abs() <= RECORD_TOL);
}

#[test]
fn refusal_partial_fillet_chain_sphere_corner_and_split_cylinder() {
    // 1. At a 3-fillet box corner (one sphere + three cylinders in one fillet chain), removing the
    //    sphere alone or removing the sphere plus one cylinder both still refuse with Tangent
    //    naming the kept chain faces in key order.
    let plain = placed_box(16., 16., 16., [0., 0., 0.]);
    let corner_edges = edges_where(&plain, |a, b| {
        (a.x.abs() < 0.01 && a.y.abs() < 0.01 && a.z.abs() < 0.01)
            || (b.x.abs() < 0.01 && b.y.abs() < 0.01 && b.z.abs() < 0.01)
    });
    assert_eq!(corner_edges.len(), 3);
    let (rounded, rec) =
        edit_fork(&plain, |t| fillet(t, &corner_edges, 2.)).expect("3-fillet corner builds");
    let made_faces: Vec<FaceKey> = rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(made_faces.len(), 4);
    let sphere = made_faces
        .iter()
        .copied()
        .find(|&f| {
            matches!(
                rounded.face(f).expect("f").surface_local().as_geometry(),
                Surface::Sphere(_)
            )
        })
        .expect("sphere corner");
    let mut cyls: Vec<FaceKey> = made_faces
        .iter()
        .copied()
        .filter(|&f| {
            matches!(
                rounded.face(f).expect("f").surface_local().as_geometry(),
                Surface::Cylinder(_)
            )
        })
        .collect();
    cyls.sort();
    assert_eq!(cyls.len(), 3);

    // 1a. Sphere alone.
    {
        let snapshot = rounded.fork().expect("snap").0;
        let mut attempt = rounded.fork().expect("attempt").0;
        let err = remove_faces(&mut attempt, &[sphere]).expect_err("sphere alone must refuse");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::Tangent,
                faces: cyls.clone(),
            }
        );
        assert_part_unchanged(&attempt, &snapshot, "sphere alone refusal");
    }

    // 1b. Sphere plus one cylinder.
    {
        let snapshot = rounded.fork().expect("snap").0;
        let mut attempt = rounded.fork().expect("attempt").0;
        let err = remove_faces(&mut attempt, &[sphere, cyls[0]])
            .expect_err("sphere plus one cylinder must refuse");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::Tangent,
                faces: vec![cyls[1], cyls[2]],
            }
        );
        assert_part_unchanged(&attempt, &snapshot, "sphere plus one cylinder refusal");
    }

    // 2. One piece of a cylinder fillet split into two co-cylindrical faces refuses with Tangent
    //    naming the kept sibling piece.
    let bar = placed_box(20., 10., 10., [0., 0., 0.]);
    let front_top = edges_where(&bar, |a, b| {
        a.y.abs() < 0.01 && b.y.abs() < 0.01 && (a.z - 10.).abs() < 0.01 && (b.z - 10.).abs() < 0.01
    });
    assert_eq!(front_top.len(), 1);
    let (filleted_bar, _) =
        edit_fork(&bar, |t| fillet(t, &front_top, 2.)).expect("bar fillet builds");
    let splitter = placed_box(10., 14., 14., [0., -2., -2.]);
    let mut split_bar = filleted_bar.fork().expect("fork").0;
    golf_ops::imprint(&mut split_bar, &splitter).expect("imprint splits fillet into two pieces");
    let mut split_cyls: Vec<FaceKey> = split_bar
        .faces()
        .filter(|&(fk, _)| {
            matches!(
                split_bar.face(fk).expect("f").surface_local().as_geometry(),
                Surface::Cylinder(_)
            )
        })
        .map(|(fk, _)| fk)
        .collect();
    split_cyls.sort();
    assert_eq!(
        split_cyls.len(),
        2,
        "fillet must be split into two cylinders"
    );

    let snapshot = split_bar.fork().expect("snap").0;
    let err = remove_faces(&mut split_bar, &[split_cyls[0]])
        .expect_err("removing one piece of a split fillet must refuse");
    assert_eq!(
        err,
        OpError::RemoveFailed {
            reason: RemoveReason::Tangent,
            faces: vec![split_cyls[1]],
        }
    );
    assert_part_unchanged(&split_bar, &snapshot, "split cylinder piece refusal");
}

/// Flips the stored curve direction of every `EDGE_CURVE` whose curve is a rational B-spline in
/// `step_text` by reversing the spline's control points, weights, knot multiplicities and knots,
/// swapping the `EDGE_CURVE` vertices, and flipping every referencing `ORIENTED_EDGE`'s sense.
fn flip_rational_nurbs_edges_in_step(step_text: &str) -> String {
    fn split_top_level(s: &str) -> Vec<&str> {
        let mut parts = Vec::new();
        let mut depth = 0usize;
        let mut start = 0usize;
        for (i, ch) in s.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    parts.push(s[start..i].trim());
                    start = i + 1;
                }
                _ => {}
            }
        }
        parts.push(s[start..].trim());
        parts
    }

    fn paren_group_at(s: &str, open_idx: usize) -> Option<(usize, usize)> {
        let mut depth = 0usize;
        for (off, ch) in s[open_idx..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((open_idx, open_idx + off));
                    }
                }
                _ => {}
            }
        }
        None
    }

    let mut lines: Vec<String> = step_text.lines().map(str::to_owned).collect();
    let mut curve_ids: BTreeSet<String> = BTreeSet::new();

    for line in &mut lines {
        if !line.contains("RATIONAL_B_SPLINE_CURVE") {
            continue;
        }
        if let Some(eq) = line.find('=') {
            curve_ids.insert(line[..eq].trim().to_owned());
        }
        // Reverse control point list in `B_SPLINE_CURVE(deg,(#p0,...),...)`.
        if let Some(tag) = line.find("B_SPLINE_CURVE(") {
            let open = tag + "B_SPLINE_CURVE".len();
            if let Some((a, b)) = paren_group_at(line, open) {
                let inner = &line[a + 1..b];
                let args = split_top_level(inner);
                if args.len() == 5 && args[1].starts_with('(') && args[1].ends_with(')') {
                    let pts: Vec<&str> = split_top_level(&args[1][1..args[1].len() - 1])
                        .into_iter()
                        .rev()
                        .collect();
                    let rebuilt = format!(
                        "({},({}),{},{},{})",
                        args[0],
                        pts.join(","),
                        args[2],
                        args[3],
                        args[4]
                    );
                    line.replace_range(a..=b, &rebuilt);
                }
            }
        }
        // Reverse multiplicities and knots in `B_SPLINE_CURVE_WITH_KNOTS((m...),(k...),...)`.
        if let Some(tag) = line.find("B_SPLINE_CURVE_WITH_KNOTS(") {
            let open = tag + "B_SPLINE_CURVE_WITH_KNOTS".len();
            if let Some((a, b)) = paren_group_at(line, open) {
                let inner = &line[a + 1..b];
                let args = split_top_level(inner);
                if args.len() == 3
                    && args[0].starts_with('(')
                    && args[0].ends_with(')')
                    && args[1].starts_with('(')
                    && args[1].ends_with(')')
                {
                    let mults: Vec<&str> = split_top_level(&args[0][1..args[0].len() - 1])
                        .into_iter()
                        .rev()
                        .collect();
                    let knots: Vec<f64> = split_top_level(&args[1][1..args[1].len() - 1])
                        .into_iter()
                        .map(|k| k.parse::<f64>().expect("knot"))
                        .collect();
                    let k_sum =
                        knots.first().copied().unwrap_or(0.) + knots.last().copied().unwrap_or(0.);
                    let rev_knots: Vec<String> = knots
                        .into_iter()
                        .rev()
                        .map(|k| format!("{:.17E}", k_sum - k))
                        .collect();
                    let rebuilt = format!(
                        "(({}),({}),{})",
                        mults.join(","),
                        rev_knots.join(","),
                        args[2]
                    );
                    line.replace_range(a..=b, &rebuilt);
                }
            }
        }
        // Reverse weights in `RATIONAL_B_SPLINE_CURVE((w0,...))`.
        if let Some(tag) = line.find("RATIONAL_B_SPLINE_CURVE(") {
            let open = tag + "RATIONAL_B_SPLINE_CURVE".len();
            if let Some((a, b)) = paren_group_at(line, open) {
                let inner = line[a + 1..b].trim();
                if inner.starts_with('(') && inner.ends_with(')') {
                    let ws: Vec<&str> = split_top_level(&inner[1..inner.len() - 1])
                        .into_iter()
                        .rev()
                        .collect();
                    let rebuilt = format!("(({}))", ws.join(","));
                    line.replace_range(a..=b, &rebuilt);
                }
            }
        }
    }

    let mut flipped_edges: BTreeSet<String> = BTreeSet::new();
    for line in &mut lines {
        if let Some(tag) = line.find("EDGE_CURVE(") {
            let open = tag + "EDGE_CURVE".len();
            if let Some((a, b)) = paren_group_at(line, open) {
                let args = split_top_level(&line[a + 1..b]);
                if args.len() == 5 && curve_ids.contains(args[3]) {
                    if let Some(eq) = line.find('=') {
                        flipped_edges.insert(line[..eq].trim().to_owned());
                    }
                    let rebuilt = format!(
                        "({},{},{},{},{})",
                        args[0], args[2], args[1], args[3], args[4]
                    );
                    line.replace_range(a..=b, &rebuilt);
                }
            }
        }
    }

    for line in &mut lines {
        if let Some(tag) = line.find("ORIENTED_EDGE(") {
            let open = tag + "ORIENTED_EDGE".len();
            if let Some((a, b)) = paren_group_at(line, open) {
                let args = split_top_level(&line[a + 1..b]);
                if args.len() == 5 && flipped_edges.contains(args[3]) {
                    let flipped_sense = match args[4] {
                        ".T." => ".F.",
                        ".F." => ".T.",
                        other => other,
                    };
                    let rebuilt = format!(
                        "({},{},{},{},{})",
                        args[0], args[1], args[2], args[3], flipped_sense
                    );
                    line.replace_range(a..=b, &rebuilt);
                }
            }
        }
    }

    lines.join("\n")
}

#[test]
fn removing_fillet_next_to_cone_plane_hyperbola_nurbs_kept_edge_in_both_directions() {
    // Countersunk hole cut by a flat plane (y = 12.5) parallel to the cone axis so the
    // cone/plane edge is a hyperbola arc stored as a rational NURBS; a fillet on the cone's top
    // rim trims the hyperbola, and removing that fillet must extend the hyperbola back to z = 12
    // in both stored curve directions.
    let block = placed_box(20., 12.5, 12., [0., 0., 0.]);
    let mut cs_sk = Sketch::new(SketchSurface::XY);
    cs_sk.polygon(&[
        Point2::new(0., -1.),
        Point2::new(2., -1.),
        Point2::new(2., 8.),
        Point2::new(7., 13.),
        Point2::new(0., 13.),
    ]);
    let cs_reg = regions(&wires(&cs_sk, 1e-9).expect("cs wires"))
        .into_iter()
        .next()
        .expect("cs reg");
    let xz_plane = Isometry3::from_rotation(Rotation3::from_rotation_x(FRAC_PI_2));
    let axis_z = golf_ops::Axis {
        origin: Point2::ZERO,
        direction: Vector2::Y,
    };
    let (tool_raw, _) = golf_ops::revolve(&cs_reg, &xz_plane, axis_z, core::f64::consts::TAU)
        .expect("countersink tool revolves");
    let tool = moved(&tool_raw, 10., 10., 0.);
    let (expected, _) =
        edit_fork(&block, |t| boolean(t, &tool, BooleanOp::Cut)).expect("countersink cuts");

    let back_top_left = edges_where(&expected, |a, b| {
        (a.z - 12.).abs() < 0.01
            && (b.z - 12.).abs() < 0.01
            && (a.y - 12.5).abs() < 0.01
            && (b.y - 12.5).abs() < 0.01
            && a.x < 9.
            && b.x < 9.
    });
    assert_eq!(back_top_left.len(), 1);
    let (filleted, _) = edit_fork(&expected, |t| fillet(t, &back_top_left, 1.))
        .expect("back-top fillet meeting cone builds");

    let owners: Vec<_> = filleted.owners().collect();
    let mut asm = golf_core::part::Assembly::new();
    let pid = asm
        .store_part(filleted.into())
        .expect("complete part stores");
    for owner in owners {
        asm.place_body(
            asm.root_key(),
            golf_core::part::PlacedBody {
                part: pid,
                owner,
                name: "hyperbola".into(),
                placement: golf_spaces::typed::Isometry::identity(),
                colour: None,
            },
        )
        .expect("body places");
    }
    let step_fwd = golf_step_io::write(&asm, &Default::default()).expect("write STEP");
    assert!(
        step_fwd.contains("RATIONAL_B_SPLINE_CURVE"),
        "STEP export must store the cone/plane hyperbola as a rational B-spline"
    );
    let step_rev = flip_rational_nurbs_edges_in_step(&step_fwd);

    let find_hyperbola_edge = |part: &Part| -> EdgeKey {
        let edges: Vec<EdgeKey> = part
            .edges()
            .filter(|&(ek, _)| {
                let beside = part.edge_faces(ek).expect("faces");
                beside.len() == 2
                    && beside.iter().any(|&f| {
                        matches!(
                            part.face(f).expect("f").surface_local().as_geometry(),
                            Surface::Cone(_)
                        )
                    })
                    && beside.iter().any(|&f| {
                        let face = part.face(f).expect("f");
                        matches!(face.surface_local().as_geometry(), Surface::Plane(_))
                            && face
                                .point_inside()
                                .ok()
                                .flatten()
                                .is_some_and(|(_, p)| (p.raw().y - 12.5).abs() < 0.01)
                    })
            })
            .map(|(ek, _)| ek)
            .collect();
        assert_eq!(edges.len(), 1, "expected one cone/plane hyperbola edge");
        edges[0]
    };

    let part_fwd = read_step(&step_fwd);
    let part_rev = read_step(&step_rev);
    let hyp_fwd = find_hyperbola_edge(&part_fwd);
    let hyp_rev = find_hyperbola_edge(&part_rev);

    // Assert input representation: both parts store the hyperbola as a rational NURBS curve in
    // opposite stored directions.
    let mid_tangent = |part: &Part, ek: EdgeKey| -> Vector3 {
        let rec = part.edge_record(ek).expect("rec");
        let curve = rec.curve_local();
        let (geom, _) = curve.as_free().expect("free curve");
        let Curve::Nurbs(n) = geom.as_ref() else {
            panic!("cone/plane edge must be stored as a NURBS curve");
        };
        assert!(n.spline().is_rational(), "hyperbola NURBS must be rational");
        let (u0, u1) = rec.range();
        curve.tangent(Umm(0.5 * (u0.0 + u1.0))).normalize()
    };
    let t_fwd = mid_tangent(&part_fwd, hyp_fwd);
    let t_rev = mid_tangent(&part_rev, hyp_rev);
    assert!(
        t_fwd.dot(t_rev) < -0.99,
        "flipped STEP must reverse the stored hyperbola curve direction (dot={})",
        t_fwd.dot(t_rev)
    );

    for (label, part, hyp_edge) in [
        ("forward hyperbola NURBS", part_fwd, hyp_fwd),
        ("reversed hyperbola NURBS", part_rev, hyp_rev),
    ] {
        let fillet_faces: Vec<FaceKey> = part
            .faces()
            .filter(|&(fk, _)| {
                matches!(
                    part.face(fk).expect("f").surface_local().as_geometry(),
                    Surface::Cylinder(c) if (c.radius() - 1.).abs() < 0.01
                )
            })
            .map(|(fk, _)| fk)
            .collect();
        assert_eq!(
            fillet_faces.len(),
            1,
            "{label}: one r=1 cylinder fillet face"
        );
        let (restored, rec) = edit_fork(&part, |t| remove_faces(t, &fillet_faces)).expect(label);
        assert_matches_part(&restored, &expected, FIT_TOL, label);
        let hyp_after = rec
            .revisions
            .edge(hyp_edge)
            .expect("revisions")
            .expect("hyperbola edge keeps its key");
        let [p0, p1] = restored
            .edge(hyp_after)
            .expect("edge")
            .vertex_positions()
            .expect("ends");
        assert!(
            (p0.raw().z - 12.).abs() <= FIT_TOL && (p1.raw().z - 12.).abs() <= FIT_TOL,
            "{label}: extended hyperbola must reach z = 12 at both ends ({p0:?}, {p1:?})"
        );
    }
}

#[test]
fn removing_chamfer_on_rational_nurbs_extrusion_uses_bounded_one_sided_extension() {
    // Degree-2 rational Bezier section with weights [1, 1.5, 1] has its weight pole at
    // delta = (sqrt(5) - 1)/2 ~= 0.618 of its domain past either end: a short extension (0.1 *
    // domain) on the walking end stays positive-weight while a full-domain extension (1.0 *
    // domain) hits negative weights.
    let knots = KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("quad knots");
    let section = Spline::new(
        knots,
        vec![
            Vector2::new(0., 0.),
            Vector2::new(15., -4.),
            Vector2::new(30., 0.),
        ],
        Some(vec![1., 1.5, 1.]),
    )
    .expect("rational quad");
    let mut sk = Sketch::new(SketchSurface::XY);
    sk.add(SketchEntity::Spline(section));
    sk.segment(Point2::new(30., 0.), Point2::new(30., 1.5));
    sk.segment(Point2::new(30., 1.5), Point2::new(0., 1.5));
    sk.segment(Point2::new(0., 1.5), Point2::new(0., 0.));
    let reg = regions(&wires(&sk, 1e-9).expect("wires"))
        .into_iter()
        .next()
        .expect("reg");
    let (plain, _) = extrude(&reg, &Isometry3::IDENTITY, 2.).expect("rational nurbs extrudes");

    // Cut a top-right bevel plane (`x + z >= 31` across `y`) using boolean Cut. This cuts back the
    // top rational NURBS edge on `z = 2` while leaving the lower portion of the vertical `Line`
    // edge at `(30, 0, z)` intact so `remove_faces` restores every edge with its original curve
    // kind.
    let mut bevel_sk = Sketch::new(SketchSurface::XY);
    bevel_sk.polygon(&[
        Point2::new(29., 2.),
        Point2::new(29., 3.),
        Point2::new(32., 3.),
        Point2::new(32., 1.),
        Point2::new(30., 1.),
    ]);
    let bevel_reg = regions(&wires(&bevel_sk, 1e-9).expect("bevel wires"))
        .into_iter()
        .next()
        .expect("bevel reg");
    let (bevel_raw, _) = extrude(
        &bevel_reg,
        &Isometry3::from_rotation(Rotation3::from_rotation_x(FRAC_PI_2)),
        20.,
    )
    .expect("bevel extrudes");
    let bevel_tool = moved(&bevel_raw, 0., 15., 0.);
    let (chamfered, ch_rec) = edit_fork(&plain, |t| boolean(t, &bevel_tool, BooleanOp::Cut))
        .expect("bevel cuts rational NURBS extrusion");
    let ch_faces: Vec<FaceKey> = ch_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(ch_faces.len(), 1);

    // Find the kept rational NURBS edge on z = 2 and verify its short one-sided extension succeeds
    // while full-domain extension on the walking end fails (negative weights).
    let nurbs_top_edges: Vec<EdgeKey> = chamfered
        .edges()
        .filter(|&(ek, rec)| {
            rec.curve_local().as_free().is_some_and(
                |(c, _)| matches!(c.as_ref(), Curve::Nurbs(n) if n.spline().is_rational()),
            ) && chamfered
                .edge(ek)
                .expect("e")
                .vertex_positions()
                .is_ok_and(|[a, b]| (a.raw().z - 2.).abs() < 0.01 && (b.raw().z - 2.).abs() < 0.01)
        })
        .map(|(ek, _)| ek)
        .collect();
    assert_eq!(nurbs_top_edges.len(), 1);
    let rec = chamfered.edge_record(nurbs_top_edges[0]).expect("rec");
    let (geom, _) = rec.curve_local().as_free().expect("free");
    let Curve::Nurbs(n) = geom.as_ref() else {
        unreachable!("filtered above");
    };
    let spline = n.spline();
    let (dom_lo, dom_hi) = spline.domain();
    let dom_span = dom_hi - dom_lo;
    let [p0, p1] = chamfered
        .edge(nurbs_top_edges[0])
        .expect("e")
        .vertex_positions()
        .expect("ends");
    let walking_after = p1.raw().x > p0.raw().x;
    let (short_before, short_after) = if walking_after {
        (0., 0.1 * dom_span)
    } else {
        (0.1 * dom_span, 0.)
    };
    let (full_before, full_after) = if walking_after {
        (0., dom_span)
    } else {
        (dom_span, 0.)
    };
    assert!(
        spline
            .extended_in_pieces(short_before, short_after, 64)
            .is_ok(),
        "short extension on walking end must stay positive-weight"
    );
    assert!(
        spline
            .extended_in_pieces(full_before, full_after, 64)
            .is_err(),
        "full-domain extension on walking end must hit negative weights"
    );

    let (restored, rm_rec) = edit_fork(&chamfered, |t| remove_faces(t, &ch_faces))
        .expect("bounded one-sided NURBS continuation restores extruded block");
    assert_matches_part(&restored, &plain, FIT_TOL, "bounded one-sided NURBS");
    let edge_after = rm_rec
        .revisions
        .edge(nurbs_top_edges[0])
        .expect("revisions")
        .expect("NURBS kept edge keeps its key");
    let [rp0, rp1] = restored
        .edge(edge_after)
        .expect("edge")
        .vertex_positions()
        .expect("ends");
    assert!((rp0.raw().x.max(rp1.raw().x) - 30.).abs() <= FIT_TOL);
    assert!((rp0.raw().x.min(rp1.raw().x)).abs() <= FIT_TOL);
}

#[test]
fn removing_chamfer_next_to_pipe_tee_extends_polynomial_cylinder_nurbs_on_spline_path() {
    let (main_raw, _) = cylinder(10., 40.).expect("main pipe");
    let main_pipe = placed(
        &main_raw,
        &(Isometry3::translation(-20., 0., 0.)
            * Isometry3::from_rotation(Rotation3::from_rotation_y(FRAC_PI_2))),
    );
    let (branch_pipe, _) = cylinder(5., 20.).expect("branch pipe");
    let (plain_tee, _) =
        edit_fork(&main_pipe, |t| boolean(t, &branch_pipe, BooleanOp::Fuse)).expect("tee fuses");
    // Cut `x > 0` away so `branch_pipe` is a 180-degree half-cylinder (no seam) and the
    // cylinder/cylinder polynomial NURBS junction ends on the `x = 0` plane at `(0, +-5, sqrt(75))`.
    let side_cut = placed_box(25., 30., 40., [0., -15., -15.]);
    let (cut_tee, _) =
        edit_fork(&plain_tee, |t| boolean(t, &side_cut, BooleanOp::Cut)).expect("cut tee cuts");

    let cyl_nurbs_edges: Vec<EdgeKey> = cut_tee
        .edges()
        .filter(|&(ek, rec)| {
            let Ok(faces) = cut_tee.edge_faces(ek) else {
                return false;
            };
            faces.len() == 2
                && faces.iter().all(|&f| {
                    matches!(
                        cut_tee.face(f).expect("f").surface_local().as_geometry(),
                        Surface::Cylinder(_)
                    )
                })
                && rec.curve_local().as_free().is_some_and(
                    |(c, _)| matches!(c.as_ref(), Curve::Nurbs(n) if !n.spline().is_rational()),
                )
        })
        .map(|(ek, _)| ek)
        .collect();
    assert!(
        !cyl_nurbs_edges.is_empty(),
        "cut pipe tee has open polynomial NURBS edges between its two cylinders"
    );

    // Cut a single slanted planar bevel (`x >= -0.1 * (y - 4)` for `y >= 4`) touching only the
    // `x = 0` plane, top cap `z = 20`, branch cylinder, and main cylinder, cutting back the open
    // polynomial cylinder/cylinder NURBS edge near `(0, 5, sqrt(75))`.
    let mut bevel_sk = Sketch::new(SketchSurface::XY);
    bevel_sk.polygon(&[
        Point2::new(0., 4.),
        Point2::new(10., 4.),
        Point2::new(10., 14.),
        Point2::new(-1., 14.),
    ]);
    let bevel_reg = regions(&wires(&bevel_sk, 1e-9).expect("bevel wires"))
        .into_iter()
        .next()
        .expect("bevel reg");
    let (bevel_raw, _) = extrude(&bevel_reg, &Isometry3::IDENTITY, 40.).expect("bevel extrudes");
    let bevel_tool = moved(&bevel_raw, 0., 0., -15.);
    let (chamfered, ch_rec) = edit_fork(&cut_tee, |t| boolean(t, &bevel_tool, BooleanOp::Cut))
        .expect("pipe tee bevel builds");
    let ch_faces: Vec<FaceKey> = ch_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(ch_faces.len(), 1);

    let kept_nurbs_edges: Vec<EdgeKey> = chamfered
        .edges()
        .filter(|&(ek, rec)| {
            let Ok(faces) = chamfered.edge_faces(ek) else {
                return false;
            };
            faces.len() == 2
                && faces.iter().all(|&f| {
                    matches!(
                        chamfered.face(f).expect("f").surface_local().as_geometry(),
                        Surface::Cylinder(_)
                    )
                })
                && rec.curve_local().as_free().is_some_and(
                    |(c, _)| matches!(c.as_ref(), Curve::Nurbs(n) if !n.spline().is_rational()),
                )
                && chamfered
                    .edge(ek)
                    .expect("e")
                    .vertex_positions()
                    .is_ok_and(|[a, b]| a.raw().y > 4. || b.raw().y > 4.)
        })
        .map(|(ek, _)| ek)
        .collect();
    assert_eq!(
        kept_nurbs_edges.len(),
        1,
        "chamfered cut pipe tee keeps the y > 4 polynomial cylinder/cylinder NURBS edge"
    );
    let kept_nurbs_before = kept_nurbs_edges[0];
    let [bp0, bp1] = chamfered
        .edge(kept_nurbs_before)
        .expect("edge")
        .vertex_positions()
        .expect("ends");
    assert!(
        bp0.raw().x.max(bp1.raw().x) < -0.05,
        "bevel cuts back the polynomial cylinder/cylinder NURBS edge before x = 0"
    );

    let (restored, rm_rec) = edit_fork(&chamfered, |t| remove_faces(t, &ch_faces))
        .expect("removing bevel restores cut pipe tee via spline continuation");
    assert_matches_part(&restored, &cut_tee, FIT_TOL, "cut pipe tee");
    let kept_nurbs_after = rm_rec
        .revisions
        .edge(kept_nurbs_before)
        .expect("rev")
        .expect("polynomial cylinder/cylinder NURBS edge keeps its key");
    let [ap0, ap1] = restored
        .edge(kept_nurbs_after)
        .expect("edge")
        .vertex_positions()
        .expect("ends");
    assert!(
        ap0.raw().x.max(ap1.raw().x).abs() <= FIT_TOL,
        "polynomial cylinder/cylinder NURBS edge extends back to x = 0"
    );
    assert!(
        restored
            .edge_record(kept_nurbs_after)
            .expect("rec")
            .curve_local()
            .as_free()
            .is_some_and(
                |(c, _)| matches!(c.as_ref(), Curve::Nurbs(n) if !n.spline().is_rational())
            ),
        "restored edge stays a polynomial NURBS on the spline path"
    );
}

#[test]
fn removing_bevel_shortening_unit_domain_nurbs_edge_near_far_vertex() {
    // Build a 2000 mm block with a notch wall at `x = 1999.9999` (`1e-4 mm` = 1000 * BASE_TOLERANCE
    // from the far end at `x = 2000`), then cut a large bevel so the ceiling-front kept edge runs
    // from `x = 500` to `x = 2000` (length 1500 mm). Reparameterise that kept edge to a `[0, 1]`
    // NURBS curve (speed = 1500 mm/unit): the cut lands `6.67e-8` parameter units from the far
    // vertex — smaller than `BASE_TOLERANCE` in mm (`1e-7`) yet 1000x larger in world space.
    let base = placed_box(2000., 500., 10., [0., 0., 0.]);
    let far_gap = 1e-4;
    let notch_x = 2000. - far_gap;
    let notch = placed_box(20., 400., 6., [notch_x, -2., -1.]);
    let (notched, _) = edit_fork(&base, |t| boolean(t, &notch, BooleanOp::Cut)).expect("notch");

    let mut bevel_sk = Sketch::new(SketchSurface::XY);
    bevel_sk.polygon(&[
        Point2::new(500., -10.),
        Point2::new(2020., -10.),
        Point2::new(2020., 300.),
        Point2::new(notch_x, 300.),
        Point2::new(500., 0.),
    ]);
    let bevel_reg = regions(&wires(&bevel_sk, 1e-9).expect("bevel wires"))
        .into_iter()
        .next()
        .expect("bevel reg");
    let (bevel_raw, _) = extrude(&bevel_reg, &Isometry3::IDENTITY, 6.).expect("bevel extrudes");
    let bevel_tool = moved(&bevel_raw, 0., 0., -1.);
    let (beveled, bv_rec) =
        edit_fork(&notched, |t| boolean(t, &bevel_tool, BooleanOp::Cut)).expect("bevel cuts");
    let bevel_faces: Vec<FaceKey> = bv_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(bevel_faces.len(), 1);

    let e_fg_list = edges_where(&beveled, |a, b| {
        a.y.abs() < 0.01
            && b.y.abs() < 0.01
            && (a.z - 5.).abs() < 0.01
            && (b.z - 5.).abs() < 0.01
            && (a.x.min(b.x) - 500.).abs() < 0.01
            && (a.x.max(b.x) - 2000.).abs() < 0.01
    });
    assert_eq!(e_fg_list.len(), 1);
    let e_fg = e_fg_list[0];

    // Replace `e_fg`'s curve and its two planar pcurves with a degree-1 NURBS on domain `[0, 1]`.
    let [p0, p1] = beveled
        .edge(e_fg)
        .expect("edge")
        .vertex_positions()
        .expect("ends");
    let knots = KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots");
    let curve_3d = Curve::Nurbs(
        NurbsCurve::new(Spline::new(knots.clone(), vec![p0.raw(), p1.raw()], None).expect("3d"))
            .expect("nurbs 3d"),
    );
    let incident: Vec<FaceKey> = beveled
        .edge_faces(e_fg)
        .expect("faces")
        .iter()
        .copied()
        .collect();
    let face_updates: Vec<_> = incident
        .iter()
        .map(|&fk| {
            let face_q = beveled.face(fk).expect("face");
            let surf = face_q.surface_local();
            let uv0 = surf.project(&p0.raw(), None).expect("uv0").0;
            let uv1 = surf.project(&p1.raw(), None).expect("uv1").0;
            let pc_nurbs = NurbsCurve::new(
                Spline::new(knots.clone(), vec![uv0, uv1], None).expect("2d spline"),
            )
            .expect("2d nurbs");
            let pcurve = Arc::new(golf_core::geometry::Pcurve::new(
                Curve::Nurbs(pc_nurbs),
                Rigid::IDENTITY,
            ));
            let loops: Vec<Vec<_>> = face_q
                .record()
                .loops()
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|c| {
                            let pc = if c.edge_key() == e_fg {
                                Some(Arc::clone(&pcurve))
                            } else {
                                c.pcurve.as_ref().map(|p| Arc::new((**p).clone()))
                            };
                            (c.edge_key(), c.reversed, pc)
                        })
                        .collect()
                })
                .collect();
            (fk, loops)
        })
        .collect();
    let mut op = Operation::new(beveled).expect("op opens");
    {
        let mut batch = op.batch().expect("batch");
        let eref = batch.edge(e_fg).expect("eref");
        let cref = batch.add_free_curve(Arc::new(curve_3d)).expect("cref");
        batch
            .set_edge_curve(eref, cref, Rigid::IDENTITY, (Umm(0.), Umm(1.)))
            .expect("set curve");
        for (fk, raw_loops) in face_updates {
            let loops = raw_loops
                .into_iter()
                .map(|l| {
                    l.into_iter()
                        .map(|(ek, rev, pc)| {
                            let ce = batch.edge(ek).expect("ce");
                            golf_core::part::Coedge::new(ce, rev).with_pcurve(pc)
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            let fref = batch.face(fk).expect("fref");
            batch.set_face_loops(fref, loops).expect("set loops");
        }
        batch.materialize().expect("materialize");
    }
    let (unit_domain_part, rep_changes) = op.commit().expect("commit");
    assert!(
        unit_domain_part.validate().is_empty(),
        "reparameterised part validates: {:?}",
        unit_domain_part.validate()
    );
    let bevel_faces_unit: Vec<FaceKey> = bevel_faces
        .iter()
        .map(|&f| {
            rep_changes
                .face(f)
                .expect("face map")
                .expect("bevel face survives")
        })
        .collect();
    let e_fg_unit = rep_changes
        .edge(e_fg)
        .expect("edge map")
        .expect("unit-domain edge survives");

    let (restored, rm_rec) = edit_fork(&unit_domain_part, |t| remove_faces(t, &bevel_faces_unit))
        .expect("shortening a [0, 1] NURBS edge 1e-4 mm from its far vertex succeeds");
    assert_edges_and_pcurves_consistent(&restored, FIT_TOL, "unit-domain shortened NURBS");
    assert_eq!(restored.faces().count(), notched.faces().count());
    assert_eq!(restored.edges().count(), notched.edges().count());
    assert_eq!(restored.vertices().count(), notched.vertices().count());
    let e_fg_after = rm_rec
        .revisions
        .edge(e_fg_unit)
        .expect("rev")
        .expect("shortened unit-domain NURBS edge keeps its key");
    let [q0, q1] = restored
        .edge(e_fg_after)
        .expect("edge")
        .vertex_positions()
        .expect("ends");
    assert!((q0.raw().x.min(q1.raw().x) - notch_x).abs() <= RECORD_TOL);
    assert!((q0.raw().x.max(q1.raw().x) - 2000.).abs() <= RECORD_TOL);
}

#[test]
fn refusal_message_lists_faces_and_search_limit() {
    let (box_part, _) = cuboid(10., 10., 10.).expect("cuboid");
    let keys: Vec<FaceKey> = box_part.faces().map(|(k, _)| k).collect();
    assert_eq!(keys.len(), 6);

    let none = OpError::RemoveFailed {
        reason: RemoveReason::SearchLimit,
        faces: Vec::new(),
    };
    assert_eq!(
        none.to_string(),
        "cannot remove faces: the closure search reached its limit"
    );

    let two = OpError::RemoveFailed {
        reason: RemoveReason::DoesNotClose,
        faces: vec![keys[0], keys[1]],
    };
    assert_eq!(
        two.to_string(),
        format!(
            "cannot remove faces: opening does not close (Face({}), Face({}))",
            keys[0], keys[1]
        )
    );

    let six = OpError::RemoveFailed {
        reason: RemoveReason::SearchLimit,
        faces: keys.clone(),
    };
    let six_list = keys
        .iter()
        .map(|k| format!("Face({k})"))
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(
        six.to_string(),
        format!("cannot remove faces: the closure search reached its limit ({six_list})")
    );

    let mut eight_keys = keys.clone();
    eight_keys.push(keys[0]);
    eight_keys.push(keys[1]);
    let eight = OpError::RemoveFailed {
        reason: RemoveReason::WouldShrink,
        faces: eight_keys,
    };
    assert_eq!(
        eight.to_string(),
        format!(
            "cannot remove faces: closing the opening would shrink a neighbour face ({six_list}, and 2 more)"
        )
    );
}

#[test]
fn remove_fillets_on_stepped_pocket_with_l_shaped_wall() {
    // Stepped block (left z = 12, right shelf z = 8) with a rectangular pocket spanning the step.
    // The back pocket wall (y = 16) is L-shaped: its only kept edges lie at z >= 8 once the four
    // vertical pocket corners and the floor loop are filleted, while its rim against the removed
    // fillets extends down to z = 5. Removing the 12-face pocket blend group must close the
    // L-shaped wall cleanly (matching the sharp stepped pocket) without exhausting the search in
    // the opposite line direction.
    let (mut sharp, _) = cuboid(30., 20., 12.).expect("base block");
    let (mut step, _) = cuboid(16., 22., 5.).expect("step cut");
    step.edit(|op| op.move_by(&Isometry3::from_translation(Vector3::new(15., -1., 8.))))
        .expect("move step");
    boolean(&mut sharp, &step, BooleanOp::Cut).expect("cut step");

    let (mut pocket_tool, _) = cuboid(17., 12., 10.).expect("pocket tool");
    pocket_tool
        .edit(|op| op.move_by(&Isometry3::from_translation(Vector3::new(5., 4., 4.))))
        .expect("move pocket");
    boolean(&mut sharp, &pocket_tool, BooleanOp::Cut).expect("cut pocket");
    assert!(
        sharp.validate().is_empty(),
        "sharp stepped pocket validates"
    );

    let (mut filleted, _) = sharp.fork().expect("fork");
    let vert_edges: Vec<EdgeKey> = filleted
        .edges()
        .filter(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            ((p.x - 5.).abs() < 0.01 || (p.x - 22.).abs() < 0.01)
                && ((p.y - 4.).abs() < 0.01 || (p.y - 16.).abs() < 0.01)
        })
        .map(|(k, _)| k)
        .collect();
    assert_eq!(vert_edges.len(), 4, "four vertical pocket corner edges");
    fillet(&mut filleted, &vert_edges, 1.5).expect("vertical pocket corner fillets");

    let floor_edges: Vec<EdgeKey> = filleted
        .edges()
        .filter(|(_, e)| (e.point_at_share_local(0.5).z - 4.).abs() < 0.01)
        .map(|(k, _)| k)
        .collect();
    fillet(&mut filleted, &floor_edges, 1.0).expect("pocket floor fillets");
    assert!(
        filleted.validate().is_empty(),
        "filleted stepped pocket validates"
    );

    let blend_faces: Vec<FaceKey> = filleted
        .faces()
        .filter_map(|(k, f)| {
            (!matches!(f.surface_local().geometry.as_ref(), Surface::Plane(_))).then_some(k)
        })
        .collect();
    assert!(!blend_faces.is_empty());

    remove_faces(&mut filleted, &blend_faces)
        .expect("removing pocket fillets on L-shaped wall succeeds");
    assert!(
        filleted.validate().is_empty(),
        "after-removal part validates"
    );
    assert_matches_part(
        &filleted,
        &sharp,
        RECORD_TOL,
        "stepped pocket with L-shaped wall",
    );
}

#[test]
fn remove_keyhole_pocket_fillets_and_rim_chamfer() {
    // Keyhole pocket: a >180-degree cylindrical chamber (r = 5 around (11, 15)) meeting a narrow
    // straight slot (y in [13, 17], exiting the right face at x = 30). Each flat slot wall
    // intersects the chamber cylinder along two vertical lines — the genuine slot edge at x > 11
    // and a far spurious line across the chamber at x < 11. Filleting the two vertical
    // chamber-to-slot junctions and chamfering the keyhole top rim produces a five-face curved
    // group (two vertical fillets and three conical rim bevels) next to the wide cylinder and
    // planar slot chamfers.
    let base = placed_box(30., 30., 14., [0., 0., 0.]);
    let chamber = moved(&centred_cylinder(5., 12.), 11., 15., 10.);
    let slot = placed_box(21., 4., 12., [11., 13., 4.]);
    let (tool, _) =
        edit_fork(&chamber, |t| boolean(t, &slot, BooleanOp::Fuse)).expect("keyhole tool");
    let (sharp, _) =
        edit_fork(&base, |t| boolean(t, &tool, BooleanOp::Cut)).expect("sharp keyhole pocket");
    assert!(sharp.validate().is_empty(), "sharp keyhole validates");

    // Expected part when only the 2 vertical fillets + 3 conical rim bevels are removed (leaving
    // the 2 planar chamfers along the straight slot top rim): cut the planar slot first, chamfer
    // its two open top edges, then cut the sharp chamber.
    let (slot_only, _) =
        edit_fork(&base, |t| boolean(t, &slot, BooleanOp::Cut)).expect("slot only");
    let slot_top_edges = edges_where(&slot_only, |a, b| {
        let mid = a + (b - a) * 0.5;
        (mid.z - 14.).abs() < 0.01 && mid.x > 11.5 && mid.x < 29.9 && mid.y > 12.5 && mid.y < 17.5
    });
    assert_eq!(
        slot_top_edges.len(),
        2,
        "two straight top edges along the open keyhole slot"
    );
    let (slot_chamfered, _) =
        edit_fork(&slot_only, |t| chamfer(t, &slot_top_edges, 0.6)).expect("chamfer slot top");
    let (expected_slot_chamfered, _) =
        edit_fork(&slot_chamfered, |t| boolean(t, &chamber, BooleanOp::Cut))
            .expect("sharp chamber cut into chamfered slot");
    assert!(
        expected_slot_chamfered.validate().is_empty(),
        "expected slot-chamfered keyhole validates"
    );

    let (mut blended, _) = sharp.fork().expect("fork sharp");
    let vert_junctions = edges_where(&blended, |a, b| {
        let mid = a + (b - a) * 0.5;
        mid.x > 14.
            && mid.x < 17.
            && mid.z > 6.
            && mid.z < 12.
            && ((mid.y - 13.).abs() < 0.01 || (mid.y - 17.).abs() < 0.01)
    });
    assert_eq!(
        vert_junctions.len(),
        2,
        "two vertical chamber-to-slot junction edges"
    );
    let fillet_rec = fillet(&mut blended, &vert_junctions, 1.0).expect("vertical keyhole fillets");
    let fillet_faces: BTreeSet<FaceKey> = fillet_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(fillet_faces.len(), 2);

    let top_rim_edges = edges_where(&blended, |a, b| {
        let mid = a + (b - a) * 0.5;
        (mid.z - 14.).abs() < 0.01 && mid.x > 5. && mid.x < 29.9 && mid.y > 9. && mid.y < 21.
    });
    assert_eq!(
        top_rim_edges.len(),
        5,
        "five keyhole top rim edges (chamber, two fillets, two slot walls)"
    );
    let chamfer_rec = chamfer(&mut blended, &top_rim_edges, 0.6).expect("keyhole top rim chamfer");
    assert!(blended.validate().is_empty(), "blended keyhole validates");

    // 1. Removing the 5 curved blend faces (2 vertical fillets + 3 conical rim bevels) shortens
    //    the kept planar slot chamfers and matches the sharp keyhole with slot chamfers.
    let mut five_face_group: Vec<FaceKey> = blended
        .faces()
        .filter_map(|(k, f)| {
            if matches!(f.surface_local().geometry.as_ref(), Surface::Cone(_)) {
                return Some(k);
            }
            if fillet_faces
                .iter()
                .any(|&orig| chamfer_rec.revisions.face(orig).ok().flatten() == Some(k))
            {
                return Some(k);
            }
            None
        })
        .collect();
    five_face_group.sort();
    assert_eq!(
        five_face_group.len(),
        5,
        "two vertical fillets plus three conical rim bevels"
    );

    let (restored_five, _) = edit_fork(&blended, |t| remove_faces(t, &five_face_group))
        .expect("removing the 5-face keyhole blend group succeeds");
    assert!(
        restored_five.validate().is_empty(),
        "5-face keyhole removal validates"
    );
    assert_matches_part(
        &restored_five,
        &expected_slot_chamfered,
        RECORD_TOL,
        "keyhole 5-face blend group removal",
    );

    // 2. Removing all 7 keyhole blend faces (2 vertical fillets + all 5 top rim chamfers)
    //    restores the sharp keyhole pocket.
    let mut seven_face_group = five_face_group;
    for e in &chamfer_rec.made {
        if let Entity::Face(f) = *e
            && !seven_face_group.contains(&f)
        {
            seven_face_group.push(f);
        }
    }
    assert_eq!(seven_face_group.len(), 7);
    let (restored_sharp, _) = edit_fork(&blended, |t| remove_faces(t, &seven_face_group))
        .expect("removing all 7 keyhole blend faces succeeds");
    assert!(
        restored_sharp.validate().is_empty(),
        "7-face keyhole removal validates"
    );
    assert_matches_part(
        &restored_sharp,
        &sharp,
        RECORD_TOL,
        "keyhole full blend removal",
    );
}

#[test]
fn coplanar_shelves_across_notch_stay_separate_with_handles_hole_and_pcurves() {
    // Two coplanar shelves at z = 10 on either side of a central notch (x in [12, 18]), built from
    // separate placed blocks so each shelf has its own plane frame origin ((0, 0, 10) vs
    // (18, 0, 10)). The second (right) shelf also has an inner blind hole and a face mark. A
    // single bridging bar fused along the raised back wall touches both shelves in one connected
    // opening; removing the bar's faces must keep both shelves as separate faces with their own
    // handles, surface frames, hole, mark, and new/updated coedge pcurves.
    let base = placed_box(30., 16., 4., [0., 0., 0.]);
    let left_block = placed_box(12., 12., 6., [0., 0., 4.]);
    let right_block = placed_box(12., 12., 6., [18., 0., 4.]);
    let back_wall = placed_box(30., 4., 11., [0., 12., 4.]);
    let (p1, _) = edit_fork(&base, |t| boolean(t, &left_block, BooleanOp::Fuse)).expect("left");
    let (p2, _) = edit_fork(&p1, |t| boolean(t, &right_block, BooleanOp::Fuse)).expect("right");
    let (p3, _) = edit_fork(&p2, |t| boolean(t, &back_wall, BooleanOp::Fuse)).expect("back wall");
    let hole_tool = moved(&centred_cylinder(2., 6.), 24., 5., 10.);
    let (mut sharp, _) =
        edit_fork(&p3, |t| boolean(t, &hole_tool, BooleanOp::Cut)).expect("right shelf hole");
    let right_shelf_sharp = faces_where(&sharp, |p| (p.z - 10.).abs() < 0.01 && p.x > 18.);
    assert_eq!(right_shelf_sharp.len(), 1, "one right shelf face");
    let (mark_line, mark_iso) =
        Line::between(&Point3::new(20., 2., 10.), &Point3::new(28., 2., 10.)).expect("mark line");
    let mark_len = mark_line.length();
    let mark_curve = SpaceCurve::Free(std::sync::Arc::new(Placed::new(
        Curve::Line(mark_line),
        Rigid::new(mark_iso).expect("rigid"),
    )));
    add_mark(
        &mut sharp,
        right_shelf_sharp[0],
        &mark_curve,
        (0., mark_len),
        TEST_ENTITY_TOL,
    )
    .expect("add mark on right shelf");
    assert!(sharp.validate().is_empty(), "sharp shelf part validates");

    // Fuse a bridging bar across the notch along the back wall (down to the notch floor z = 4) so
    // both shelves border one connected opening.
    let bridge = placed_box(22., 2., 8., [4., 10., 4.]);
    let (with_bridge, bridge_rec) =
        edit_fork(&sharp, |t| boolean(t, &bridge, BooleanOp::Fuse)).expect("fuse bridge");
    assert!(
        with_bridge.validate().is_empty(),
        "bridged shelf part validates"
    );

    let bridge_faces: Vec<FaceKey> = bridge_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(!bridge_faces.is_empty());

    let left_before = faces_where(&with_bridge, |p| (p.z - 10.).abs() < 0.01 && p.x < 12.);
    let right_before = faces_where(&with_bridge, |p| (p.z - 10.).abs() < 0.01 && p.x > 18.);
    assert_eq!(left_before.len(), 1);
    assert_eq!(right_before.len(), 1);
    let shelf_a = left_before[0];
    let shelf_b = right_before[0];
    assert_ne!(shelf_a, shelf_b);

    let origin_a = with_bridge
        .face(shelf_a)
        .expect("shelf_a")
        .surface_local()
        .isometry
        * Point3::ZERO;
    let origin_b = with_bridge
        .face(shelf_b)
        .expect("shelf_b")
        .surface_local()
        .isometry
        * Point3::ZERO;
    assert!(
        (origin_a - origin_b).length() > 1.,
        "the two shelves should have distinct surface frames ({origin_a:?} vs {origin_b:?})"
    );
    assert_eq!(
        with_bridge
            .face_record(shelf_b)
            .expect("shelf_b rec")
            .loops()
            .len(),
        2,
        "second shelf has outer loop plus inner hole"
    );
    assert_eq!(
        with_bridge.face_marks(shelf_b).count(),
        1,
        "second shelf starts with one mark"
    );

    let (restored, remove_rec) = edit_fork(&with_bridge, |t| remove_faces(t, &bridge_faces))
        .expect("removing bridge across coplanar shelves succeeds");
    assert!(restored.validate().is_empty(), "restored part validates");
    assert_matches_part(
        &restored,
        &sharp,
        RECORD_TOL,
        "coplanar shelves across notch",
    );

    // Both shelves must survive with their own handles, surface frames, hole, mark, and coedges.
    let a_after = remove_rec
        .revisions
        .face(shelf_a)
        .expect("shelf_a revision")
        .expect("left shelf survives");
    let b_after = remove_rec
        .revisions
        .face(shelf_b)
        .expect("shelf_b revision")
        .expect("right shelf survives");
    assert_ne!(a_after, b_after, "both shelves remain distinct faces");

    let b_origin_after = restored
        .face(b_after)
        .expect("b_after")
        .surface_local()
        .isometry
        * Point3::ZERO;
    // Tight rounding bound (mm) for verifying an untouched plane frame origin stays identical.
    const FRAME_ORIGIN_TOL: f64 = 1e-9;
    assert!(
        (b_origin_after - origin_b).length() < FRAME_ORIGIN_TOL,
        "second shelf keeps its own surface frame ({b_origin_after:?} vs {origin_b:?})"
    );
    assert_eq!(
        restored
            .face_record(b_after)
            .expect("b_after rec")
            .loops()
            .len(),
        2,
        "second shelf retains its inner hole loop"
    );
    assert_eq!(
        restored.face_marks(b_after).count(),
        1,
        "second shelf retains its mark"
    );
    assert_eq!(
        restored.face_marks(a_after).count(),
        0,
        "first shelf does not absorb second shelf's mark"
    );

    // Verify the rebuilt back edge on the second shelf (y = 12, z = 10, x > 18) is owned by
    // b_after (not a_after) and all pcurves on restored match their 3D edges.
    let right_back_edges = edges_where(&restored, |a, b| {
        let mid = a + (b - a) * 0.5;
        (mid.y - 12.).abs() < 0.01 && (mid.z - 10.).abs() < 0.01 && mid.x > 18.
    });
    assert_eq!(
        right_back_edges.len(),
        1,
        "one rebuilt edge along right shelf back"
    );
    let right_back_faces = restored
        .edge_faces(right_back_edges[0])
        .expect("right back edge faces");
    assert!(
        right_back_faces.contains(&b_after) && !right_back_faces.contains(&a_after),
        "rebuilt edge on second shelf must belong to b_after, got {right_back_faces:?}"
    );
    assert_edges_and_pcurves_consistent(&restored, FIT_TOL, "coplanar shelves across notch");
}

#[test]
fn coplanar_concentric_island_with_hole_inside_ring_stays_separate() {
    // A coplanar outer ring ([0..30]^2 minus [6..24]^2) and a concentric coplanar inner island
    // ([10..20]^2) at z = 10, where the inner island carries a circular blind hole centered at
    // (15, 15). Because the outer ring's filled outer loop has interior_point() at (15, 15) inside
    // the island, assigning the island's inner hole must decide outer-loop nesting from points on
    // the outer boundaries rather than interior points.
    let outer_slab = placed_box(30., 30., 10., [0., 0., 0.]);
    let moat_cut = placed_box(18., 18., 8., [6., 6., 4.]);
    let (ring_part, _) =
        edit_fork(&outer_slab, |t| boolean(t, &moat_cut, BooleanOp::Cut)).expect("moat cut");
    let island_block = placed_box(10., 10., 6., [10., 10., 4.]);
    let (with_island, _) =
        edit_fork(&ring_part, |t| boolean(t, &island_block, BooleanOp::Fuse)).expect("island");
    let hole_tool = moved(&centred_cylinder(2., 6.), 15., 15., 10.);
    let (sharp, _) =
        edit_fork(&with_island, |t| boolean(t, &hole_tool, BooleanOp::Cut)).expect("island hole");
    assert!(sharp.validate().is_empty(), "concentric sharp validates");

    // Fuse a bridging bar across the moat connecting the outer ring and the inner island in one
    // connected opening.
    let bridge = placed_box(8., 2., 8., [4., 14., 4.]);
    let (with_bridge, bridge_rec) =
        edit_fork(&sharp, |t| boolean(t, &bridge, BooleanOp::Fuse)).expect("fuse moat bridge");
    assert!(
        with_bridge.validate().is_empty(),
        "concentric bridged part validates"
    );
    let bridge_faces: Vec<FaceKey> = bridge_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(!bridge_faces.is_empty());

    let ring_before = faces_where(&with_bridge, |p| (p.z - 10.).abs() < 0.01 && p.x < 5.);
    let island_before = faces_where(&with_bridge, |p| {
        (p.z - 10.).abs() < 0.01 && p.x > 11. && p.x < 19. && p.y > 11. && p.y < 19.
    });
    assert_eq!(ring_before.len(), 1, "one outer ring top face");
    assert_eq!(island_before.len(), 1, "one inner island top face");
    assert_ne!(ring_before[0], island_before[0]);

    let (restored, remove_rec) = edit_fork(&with_bridge, |t| remove_faces(t, &bridge_faces))
        .expect("removing bridge between concentric ring and holed island succeeds");
    assert!(
        restored.validate().is_empty(),
        "restored concentric part validates"
    );
    assert_matches_part(
        &restored,
        &sharp,
        RECORD_TOL,
        "concentric coplanar island with hole inside ring",
    );

    let ring_after = remove_rec
        .revisions
        .face(ring_before[0])
        .expect("ring rev")
        .expect("ring survives");
    let island_after = remove_rec
        .revisions
        .face(island_before[0])
        .expect("island rev")
        .expect("island survives");
    assert_ne!(ring_after, island_after);
    assert_eq!(
        restored
            .face_record(island_after)
            .expect("island rec")
            .loops()
            .len(),
        2,
        "inner island keeps its outer loop and circular hole"
    );
    assert_eq!(
        restored
            .face_record(ring_after)
            .expect("ring rec")
            .loops()
            .len(),
        2,
        "outer ring keeps its outer loop and moat inner loop"
    );
}

#[test]
fn coincident_member_that_would_split_into_two_regions_refuses_would_shrink() {
    // Two coplanar z = 10 faces in one coincident group: an H-shaped front face `F1` whose two
    // posts ([0..10] x [0..14] and [20..30] x [0..14]) are joined by a recessed elevated neck
    // ([10..20] x [10..12], z in [6..10] over an open tunnel z in [2..6]), and a separate back
    // shelf `F2` ([0..30] x [18..24]). A narrower plug ([11..19] x [12..18]) connects `F1` and
    // `F2` across the moat without sharing planes with x = 10 or x = 20. Removing the plug
    // together with the neck's front, back, and underside faces forms one connected opening with a
    // unique geometric closure that cuts `F1`'s neck off, splitting `F1` into two regions
    // (`count != 1`).
    let base = placed_box(30., 24., 2., [0., 0., 0.]);
    let left_post = placed_box(10., 14., 8., [0., 0., 2.]);
    let right_post = placed_box(10., 14., 8., [20., 0., 2.]);
    let neck = placed_box(10., 2., 4., [10., 10., 6.]);
    let back_shelf = placed_box(30., 6., 8., [0., 18., 2.]);
    let plug = placed_box(8., 6., 12., [11., 12., 2.]);

    let (p1, _) = edit_fork(&base, |t| boolean(t, &left_post, BooleanOp::Fuse)).expect("left");
    let (p2, _) = edit_fork(&p1, |t| boolean(t, &right_post, BooleanOp::Fuse)).expect("right");
    let (p3, _) = edit_fork(&p2, |t| boolean(t, &neck, BooleanOp::Fuse)).expect("neck");
    let (p4, _) = edit_fork(&p3, |t| boolean(t, &back_shelf, BooleanOp::Fuse)).expect("back");
    let (part, plug_rec) =
        edit_fork(&p4, |t| boolean(t, &plug, BooleanOp::Fuse)).expect("fuse plug");
    assert!(part.validate().is_empty(), "split-member setup validates");

    let front_top = faces_where(&part, |p| (p.z - 10.).abs() < 0.01 && p.y < 14.);
    let back_top = faces_where(&part, |p| (p.z - 10.).abs() < 0.01 && p.y > 18.);
    assert_eq!(front_top.len(), 1, "front top starts as one H-shaped face");
    assert_eq!(back_top.len(), 1, "back top is a second coplanar face");
    let f1 = front_top[0];

    let mut to_remove: Vec<FaceKey> = plug_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    // Add the neck's underside (z = 6), front wall (y = 10, z in [6..10]), and exposed back strips
    // (y = 12, x in [10..20], z in [6..10]).
    for f in faces_where(&part, |p| {
        p.x > 10.1
            && p.x < 19.9
            && (((p.z - 6.).abs() < 0.01 && p.y > 10.1 && p.y < 11.9)
                || ((p.y - 10.).abs() < 0.01 && p.z > 6.5 && p.z < 9.5)
                || ((p.y - 12.).abs() < 0.01 && p.z > 6.5 && p.z < 9.5))
    }) {
        if !to_remove.contains(&f) {
            to_remove.push(f);
        }
    }
    assert!(
        to_remove.len() >= 4,
        "plug + neck underside + neck front + neck back"
    );

    let err = edit_fork(&part, |t| remove_faces(t, &to_remove))
        .expect_err("splitting one coincident member into two regions must refuse");
    match err {
        OpError::RemoveFailed { reason, faces } => {
            assert_eq!(
                reason,
                RemoveReason::WouldShrink,
                "expected WouldShrink, got {reason:?} on {faces:?}"
            );
            assert_eq!(
                faces,
                vec![f1],
                "refusal should name the splitting coincident member {f1:?}"
            );
        }
        other => panic!("expected RemoveFailed::WouldShrink, got {other:?}"),
    }
}

#[test]
fn coincident_non_rep_survivor_absorbs_marked_member_while_rep_stays_separate() {
    // Three coplanar z = 10 faces in one coincident group:
    // - `f1` (lowest key, group representative): left shelf [0..10] x [0..12], stays separate;
    // - `f2` (middle key, non-rep survivor): right-front shelf [16..30] x [0..5];
    // - `f3` (highest key, absorbed): right-back shelf [16..30] x [7..12], carrying a face mark.
    // A single rib [8..30] x [5..7] x [4..14] borders all three faces in one connected opening.
    // Removing the rib keeps `f1` separate and merges `f2` + `f3` into survivor `f2` (not `f1`),
    // migrating `f3`'s mark onto `f2` while preserving `f2`'s surface frame.
    let base = placed_box(30., 12., 4., [0., 0., 0.]);
    let left_block = placed_box(10., 12., 6., [0., 0., 4.]);
    let right_whole = placed_box(14., 12., 6., [16., 0., 4.]);
    let (p1, _) = edit_fork(&base, |t| boolean(t, &left_block, BooleanOp::Fuse)).expect("left");
    let (mut sharp, _) =
        edit_fork(&p1, |t| boolean(t, &right_whole, BooleanOp::Fuse)).expect("right whole");

    let right_sharp = faces_where(&sharp, |p| (p.z - 10.).abs() < 0.01 && p.x > 16.);
    assert_eq!(right_sharp.len(), 1);
    let (mark_line, mark_iso) =
        Line::between(&Point3::new(18., 9.5, 10.), &Point3::new(28., 9.5, 10.)).expect("mark line");
    let mark_len = mark_line.length();
    let mark_curve = SpaceCurve::Free(std::sync::Arc::new(Placed::new(
        Curve::Line(mark_line),
        Rigid::new(mark_iso).expect("rigid"),
    )));
    add_mark(
        &mut sharp,
        right_sharp[0],
        &mark_curve,
        (0., mark_len),
        TEST_ENTITY_TOL,
    )
    .expect("mark on sharp right shelf");
    assert!(sharp.validate().is_empty(), "sharp 3-member part validates");

    // Build the 3-member starting part directly: left shelf `f1`, right-front `f2`, right-back
    // `f3` (marked), plus the bridging rib `[8..30] x [5..7] x [4..14]`.
    let right_front = placed_box(14., 5., 6., [16., 0., 4.]);
    let right_back = placed_box(14., 5., 6., [16., 7., 4.]);
    let rib = placed_box(22., 2., 10., [8., 5., 4.]);
    let (q1, _) = edit_fork(&p1, |t| boolean(t, &right_front, BooleanOp::Fuse)).expect("rf");
    let (mut q2, _) = edit_fork(&q1, |t| boolean(t, &right_back, BooleanOp::Fuse)).expect("rb");
    let f3_before_rib = faces_where(&q2, |p| (p.z - 10.).abs() < 0.01 && p.x > 16. && p.y > 7.);
    assert_eq!(f3_before_rib.len(), 1);
    add_mark(
        &mut q2,
        f3_before_rib[0],
        &mark_curve,
        (0., mark_len),
        TEST_ENTITY_TOL,
    )
    .expect("mark on f3");
    let (with_rib, rib_rec) =
        edit_fork(&q2, |t| boolean(t, &rib, BooleanOp::Fuse)).expect("fuse rib");
    assert!(with_rib.validate().is_empty(), "ribbed part validates");

    let rib_faces: Vec<FaceKey> = rib_rec
        .made
        .iter()
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(!rib_faces.is_empty());

    let f1 = faces_where(&with_rib, |p| (p.z - 10.).abs() < 0.01 && p.x < 10.)[0];
    let f2 = faces_where(&with_rib, |p| {
        (p.z - 10.).abs() < 0.01 && p.x > 16. && p.y < 5.
    })[0];
    let f3 = faces_where(&with_rib, |p| {
        (p.z - 10.).abs() < 0.01 && p.x > 16. && p.y > 7.
    })[0];
    assert!(
        f1 < f2 && f2 < f3,
        "group representative must be f1 ({f1:?}), with non-rep survivor f2 ({f2:?}) absorbing f3 ({f3:?})"
    );
    assert_eq!(with_rib.face_marks(f1).count(), 0);
    assert_eq!(with_rib.face_marks(f2).count(), 0);
    assert_eq!(with_rib.face_marks(f3).count(), 1);

    let origin_f2 = with_rib.face(f2).expect("f2").surface_local().isometry * Point3::ZERO;

    let (restored, remove_rec) = edit_fork(&with_rib, |t| remove_faces(t, &rib_faces))
        .expect("removing rib merges f2 and f3 into non-rep survivor f2");
    assert!(restored.validate().is_empty(), "restored validates");
    assert_matches_part(
        &restored,
        &sharp,
        RECORD_TOL,
        "non-rep survivor absorbs marked member while rep stays separate",
    );

    let f1_after = remove_rec
        .revisions
        .face(f1)
        .expect("f1 rev")
        .expect("rep f1 survives");
    let f2_after = remove_rec
        .revisions
        .face(f2)
        .expect("f2 rev")
        .expect("non-rep f2 survives");
    assert!(
        remove_rec.revisions.face(f3).expect("f3 rev").is_none(),
        "f3 is absorbed into f2"
    );
    assert_ne!(f1_after, f2_after);

    const FRAME_ORIGIN_TOL: f64 = 1e-9;
    let origin_f2_after = restored
        .face(f2_after)
        .expect("f2_after")
        .surface_local()
        .isometry
        * Point3::ZERO;
    assert!(
        (origin_f2_after - origin_f2).length() < FRAME_ORIGIN_TOL,
        "non-rep survivor keeps its own plane frame ({origin_f2_after:?} vs {origin_f2:?})"
    );
    assert_eq!(
        restored.face_marks(f1_after).count(),
        0,
        "rep f1 must not receive f3's mark"
    );
    assert_eq!(
        restored.face_marks(f2_after).count(),
        1,
        "non-rep survivor f2 must inherit f3's mark"
    );
}
