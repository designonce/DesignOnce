/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Half-space and curved-surface boundary-side checks for closure walks.

use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::part::FaceKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::closure::OpeningProblem;
use super::closure::TANGENT_ANGLE;
use super::edges::TravelMeeting;
use super::edges::WalkCurve;
use super::surfaces::PreparedSurface;
use super::walk::WalkFrame;

/// Fraction of a cylinder or cone's local radius probed along `±inward` at a boundary corner.
/// Design value, not rounding.
const CURVED_PROBE_RADIUS_SHARE: f64 = 0.01;

/// Fraction of the opening's search-box diagonal capping the curved boundary probe step. Design
/// value, not rounding.
const CURVED_PROBE_OPENING_SHARE: f64 = 0.01;

/// Minimum tolerance multiplier for the curved boundary probe step. Design value, not rounding.
const CURVED_PROBE_MIN_TOL_FACTOR: f64 = 10.;

/// Maximum chord-to-step multiplier accepted for a curved boundary probe point. Design value, not
/// rounding.
const CURVED_PROBE_DISTANCE_FACTOR: f64 = 2.;

/// Whether at least part of `group`'s original boundary (kept edges and rim edges against removed
/// faces) lies on the `inward` half-space of `origin`, or all boundary samples lie on the plane.
fn original_boundary_has_inward_side(
    problem: &OpeningProblem,
    group: FaceKey,
    origin: Point3,
    inward: Vector3,
    tolerance: f64,
) -> bool {
    let kept = problem
        .kept_edges
        .get(&group)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let rim = problem
        .rim_edges
        .get(&group)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if kept.is_empty() && rim.is_empty() {
        return true;
    }
    let mut any_off_line = false;
    let mut any_inward = false;
    for seg in kept.iter().chain(rim) {
        let (u0, u1) = seg.range;
        for frac in [0., 0.25, 0.5, 0.75, 1.] {
            let p = seg.curve.point(Umm(u0 + frac * (u1 - u0)));
            let d = (p - origin).dot(inward);
            if d > tolerance {
                any_off_line = true;
                any_inward = true;
            } else if d < -tolerance {
                any_off_line = true;
            }
        }
    }
    // If all original boundary edges of `group` lie on the dividing plane, `inward` cannot
    // distinguish the two signs here.
    !any_off_line || any_inward
}

/// Whether leaving `refined` along `t_out` on `surf_f` keeps the face's interior on the inward
/// side `N_f × t_out`:
/// - On a plane face along a line, at least part of `group`'s original boundary (kept edges and
///   rim edges against removed faces) must lie on the inward side.
/// - On a cylinder or cone, a coaxial circular cross-section must keep at least part of the
///   original boundary on the axial side `N_f × t_out` points toward; on the first step from a
///   corner on the face's own boundary, a short probe along `N_f × t_out` in the parameter plane
///   must not point strictly away from `group`'s original domain or onto another kept face.
///
/// Whenever the side cannot be judged, both directions are kept.
fn coaxial_circle_side_ok(
    problem: &OpeningProblem,
    group: FaceKey,
    axis: Vector3,
    refined: Point3,
    inward: Vector3,
    next_curve: &WalkCurve,
    tolerance: f64,
) -> bool {
    if !next_curve.curve.as_free().is_some_and(|(c, iso)| {
        matches!(c.as_ref(), golf_core::geometry::Curve::Circle(_))
            && (iso.rotation() * Vector3::Z).dot(axis).abs() >= real::cos(TANGENT_ANGLE)
    }) {
        return true;
    }
    let axial_dot = inward.dot(axis);
    if axial_dot.abs() <= real::sin(TANGENT_ANGLE) {
        return true;
    }
    let axial_inward = if axial_dot > 0. { axis } else { -axis };
    original_boundary_has_inward_side(problem, group, refined, axial_inward, tolerance)
}

pub(super) struct SideCheck<'a> {
    pub(super) group: FaceKey,
    pub(super) surface: &'a PreparedSurface,
    pub(super) point: Point3,
    pub(super) curve: &'a WalkCurve,
    pub(super) tangent: Vector3,
    pub(super) at_original_boundary: bool,
    pub(super) tolerance: f64,
}

pub(super) fn side_of_travel_ok(
    problem: &OpeningProblem,
    check: &SideCheck<'_>,
    contains_point: &impl Fn(FaceKey, Point3) -> bool,
) -> bool {
    let Ok(normal) = check
        .surface
        .surface
        .outward_normal_at(check.point, check.surface.same_sense)
    else {
        return true;
    };
    let inward_raw = normal.cross(check.tangent);
    let inward_len = inward_raw.length();
    if inward_len <= rounding::of(1.) {
        return true;
    }
    let inward = inward_raw / inward_len;

    match check.surface.surface.as_geometry() {
        Surface::Plane(_) => {
            if !check
                .curve
                .curve
                .as_free()
                .is_some_and(|(c, _)| matches!(c.as_ref(), golf_core::geometry::Curve::Line(_)))
            {
                return true;
            }
            original_boundary_has_inward_side(
                problem,
                check.group,
                check.point,
                inward,
                check.tolerance,
            )
        }
        Surface::Cylinder(cyl) => {
            let axis = check.surface.surface.isometry.rotation() * Vector3::Z;
            if !coaxial_circle_side_ok(
                problem,
                check.group,
                axis,
                check.point,
                inward,
                check.curve,
                check.tolerance,
            ) {
                return false;
            }
            if !check.at_original_boundary {
                return true;
            }
            curved_boundary_probe_ok(
                problem,
                check,
                inward,
                cyl.radius(),
                Some(cyl.u_period()),
                contains_point,
            )
        }
        Surface::Cone(cone) => {
            let axis = check.surface.surface.isometry.rotation() * Vector3::Z;
            if !coaxial_circle_side_ok(
                problem,
                check.group,
                axis,
                check.point,
                inward,
                check.curve,
                check.tolerance,
            ) {
                return false;
            }
            if !check.at_original_boundary {
                return true;
            }
            let Ok(uv) = check.surface.surface.project(&check.point, None) else {
                return true;
            };
            let local_radius = (cone.radius() + uv.v() * real::tan(cone.half_angle()))
                .abs()
                .max(cone.u_scale());
            curved_boundary_probe_ok(
                problem,
                check,
                inward,
                local_radius,
                Some(cone.u_period()),
                contains_point,
            )
        }
        _ => true,
    }
}

/// Probes a short step in the parameter plane of a cylinder or cone along `±inward` from a corner
/// on `group`'s original boundary. Refuses when `+inward` clearly leaves `group`'s domain while
/// `-inward` stays inside, or when `+inward` lands on another kept face while `-inward` does not.
fn curved_boundary_probe_ok(
    problem: &OpeningProblem,
    check: &SideCheck<'_>,
    inward: Vector3,
    local_radius: f64,
    u_period: Option<f64>,
    contains_point: &impl Fn(FaceKey, Point3) -> bool,
) -> bool {
    let Ok(uv) = check.surface.surface.project(&check.point, None) else {
        return true;
    };
    let (_, [du, dv]) = check.surface.surface.point_and_derivatives(uv);
    let du_sq = du.length_squared();
    let dv_sq = dv.length_squared();
    let min_deriv_sq = rounding::squared(rounding::of(1.));
    if du_sq <= min_deriv_sq || dv_sq <= min_deriv_sq {
        return true;
    }
    let a_u = inward.dot(du) / du_sq;
    let a_v = inward.dot(dv) / dv_sq;
    let min_step = CURVED_PROBE_MIN_TOL_FACTOR * check.tolerance;
    let opening_diag = (problem.search_box.max - problem.search_box.min).length();
    let max_step =
        (CURVED_PROBE_RADIUS_SHARE * local_radius).min(CURVED_PROBE_OPENING_SHARE * opening_diag);
    if !min_step.is_finite() || !max_step.is_finite() || min_step > max_step {
        return true;
    }
    let step = max_step;
    let eval_probe = |delta: f64| -> Option<Point3> {
        let u_raw = uv.u() + delta * a_u;
        let u = match u_period {
            Some(p) => u_raw.rem_euclid(p),
            None => u_raw,
        };
        let v = uv.v() + delta * a_v;
        let p = check.surface.surface.point(UVmm::new(u, v));
        ((p - check.point).length() <= CURVED_PROBE_DISTANCE_FACTOR * delta.abs() + check.tolerance)
            .then_some(p)
    };
    let (Some(p_in), Some(p_out)) = (eval_probe(step), eval_probe(-step)) else {
        return true;
    };
    let in_own = contains_point(check.group, p_in);
    let out_own = contains_point(check.group, p_out);
    if !in_own && out_own {
        return false;
    }
    if !in_own && !out_own {
        let in_other = problem
            .groups
            .iter()
            .any(|&other| other != check.group && contains_point(other, p_in));
        let out_other = problem
            .groups
            .iter()
            .any(|&other| other != check.group && contains_point(other, p_out));
        if in_other && !out_other {
            return false;
        }
    }
    true
}

/// Checks whether walking backwards from the start corner reaches a target corner or a crossing
/// with another neighbour surface inside `frame.group`'s present area (`WouldShrink`).
pub(super) fn backwards_meets_inside(
    problem: &OpeningProblem,
    frame: &WalkFrame,
    contains_point: &impl Fn(FaceKey, Point3) -> bool,
    tolerance: f64,
) -> bool {
    let back = frame.curve.reversed();
    let min_travel = back.param_tol_at(0., tolerance);
    for end in &problem.ends {
        if end.group == frame.group
            && back
                .travel_to_point(end.position, min_travel, tolerance)
                .is_some()
            && contains_point(frame.group, end.position)
        {
            return true;
        }
    }
    for &h in &problem.groups {
        if h == frame.group || h == frame.other_group {
            continue;
        }
        let Some(surf_h) = problem.surfaces.get(&h) else {
            continue;
        };
        let h_tol = tolerance.max(surf_h.tolerance);
        for m in back.meetings_with_surface(&surf_h.surface, min_travel, h_tol) {
            if let TravelMeeting::Point { point, .. } = m
                && contains_point(frame.group, point)
            {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use golf_bvh::Aabb;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Placed;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::isometry_from_axes;
    use golf_core::part::EdgeKey;
    use golf_spaces::Rigid;

    use super::*;
    use crate::remove::closure::KeptEdgeSegment;
    use crate::remove::closure::tests::TOL;
    use crate::remove::closure::tests::circle_walk_curve;
    use crate::remove::closure::tests::harvest_keys;
    use crate::remove::closure::tests::line_walk_curve;
    use crate::remove::closure::tests::plane_surface;

    #[test]
    fn side_of_travel_uses_rim_edges_and_refuses_wholly_outward_original_area() {
        let (f, e, _v) = harvest_keys();
        let wall = f[0];
        let search_box = Aabb {
            min: Point3::new(-50., -50., -50.),
            max: Point3::new(50., 50., 50.),
        };
        let surf_wall = plane_surface(Point3::new(0., 7., 0.), -Vector3::Y, Vector3::X);

        let make_seg = |ek: EdgeKey, a: Point3, b: Point3| -> KeptEdgeSegment {
            let (line, iso) = Line::between(&a, &b).expect("segment");
            let len = line.length();
            let placed = Placed::new(Curve::Line(line), Rigid::new(iso).expect("rigid"));
            KeptEdgeSegment {
                edge: ek,
                faces: vec![wall],
                curve: SpaceCurve::Free(Arc::new(placed)),
                range: (0., len),
                bounds: None,
            }
        };

        // L-shaped wall on y = 7 (outward normal -Y) whose kept edges all sit at z >= 8 while its
        // rim edge against removed fillets sits at z = 5.
        let mut surfaces = BTreeMap::new();
        surfaces.insert(wall, surf_wall.clone());
        let mut kept_edges = BTreeMap::new();
        kept_edges.insert(
            wall,
            vec![
                make_seg(e[0], Point3::new(6., 7., 12.), Point3::new(15., 7., 12.)),
                make_seg(e[1], Point3::new(15., 7., 12.), Point3::new(15., 7., 8.)),
                make_seg(e[2], Point3::new(15., 7., 8.), Point3::new(20., 7., 8.)),
            ],
        );
        let mut rim_edges = BTreeMap::new();
        rim_edges.insert(
            wall,
            vec![make_seg(
                e[3],
                Point3::new(6., 7., 5.),
                Point3::new(20., 7., 5.),
            )],
        );
        let problem = OpeningProblem {
            groups: BTreeSet::from([wall]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: Vec::new(),
            ends: Vec::new(),
            kept_edges,
            rim_edges,
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let corner = Point3::new(22., 7., 8.);
        let step_neg_x = line_walk_curve(corner, -Vector3::X, &search_box);
        assert!(
            side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: wall,
                    surface: &surf_wall,
                    point: corner,
                    curve: &step_neg_x,
                    tangent: -Vector3::X,
                    at_original_boundary: false,
                    tolerance: TOL,
                },
                &|_, _| false,
            ),
            "rim edge at z = 5 lies on the inward -Z side of t_out = -X"
        );

        // If a grown region bends round below z = 5 so a step line at z = 5 has inward = -Z
        // (putting the entire original boundary — both kept and rim edges, all at z >= 5 — on the
        // outward side), `side_of_travel_ok` refuses it.
        let below = Point3::new(22., 7., 5.);
        let step_below_neg_x = line_walk_curve(below, -Vector3::X, &search_box);
        assert!(
            !side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: wall,
                    surface: &surf_wall,
                    point: below,
                    curve: &step_below_neg_x,
                    tangent: -Vector3::X,
                    at_original_boundary: false,
                    tolerance: TOL,
                },
                &|_, _| false,
            ),
            "step whose inward half-plane contains none of the original boundary is refused"
        );
    }

    #[test]
    fn side_of_travel_on_cylinder_and_cone_checks_axial_circle_and_boundary_probe() {
        let (f, e, _v) = harvest_keys();
        let (cyl_face, cone_face, other_face) = (f[0], f[1], f[2]);
        let search_box = Aabb {
            min: Point3::new(-30., -30., -30.),
            max: Point3::new(30., 30., 30.),
        };

        // Cylinder of radius 5 along Z with outward normal +radial (same_sense = true), spanning
        // z in [0, 10] and angle u around 0 (u in [2π - 1, 2π] U [0, 1]).
        let cyl_iso = isometry_from_axes(Point3::ZERO, Vector3::Z, Vector3::X).expect("cyl iso");
        let cyl = golf_core::geometry::Cylinder::new(5.).expect("cyl");
        let cyl_surf = PreparedSurface {
            surface: Placed::new(Surface::Cylinder(cyl), Rigid::new(cyl_iso).expect("rigid")),
            shift: [0., 0.],
            replaced: false,
            same_sense: true,
            tolerance: TOL,
        };

        // Cone along Z with base radius 5 at z = 0, half-angle 0.25 rad, spanning z in [0, 8].
        let cone = golf_core::geometry::Cone::new(5., 0.25).expect("cone");
        let cone_surf = PreparedSurface {
            surface: Placed::new(Surface::Cone(cone), Rigid::new(cyl_iso).expect("rigid")),
            shift: [0., 0.],
            replaced: false,
            same_sense: true,
            tolerance: TOL,
        };

        let make_line_seg = |ek: EdgeKey, face: FaceKey, a: Point3, b: Point3| -> KeptEdgeSegment {
            let (line, iso) = Line::between(&a, &b).expect("seg");
            let len = line.length();
            let placed = Placed::new(Curve::Line(line), Rigid::new(iso).expect("rigid"));
            KeptEdgeSegment {
                edge: ek,
                faces: vec![face],
                curve: SpaceCurve::Free(Arc::new(placed)),
                range: (0., len),
                bounds: None,
            }
        };

        let mut surfaces = BTreeMap::new();
        surfaces.insert(cyl_face, cyl_surf.clone());
        surfaces.insert(cone_face, cone_surf.clone());
        let mut kept_edges = BTreeMap::new();
        kept_edges.insert(
            cyl_face,
            vec![make_line_seg(
                e[0],
                cyl_face,
                Point3::new(5., 0., 0.),
                Point3::new(5., 0., 10.),
            )],
        );
        kept_edges.insert(
            cone_face,
            vec![make_line_seg(
                e[1],
                cone_face,
                Point3::new(5., 0., 0.),
                Point3::new(5. + 8. * real::tan(0.25), 0., 8.),
            )],
        );
        let problem = OpeningProblem {
            groups: BTreeSet::from([cyl_face, cone_face, other_face]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: Vec::new(),
            ends: Vec::new(),
            kept_edges,
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        // 1. Coaxial circle at top rim z = 10 of cylinder: outward normal is +X at (5, 0, 10).
        //    t_out = -Y => inward = (+X) x (-Y) = -Z (points into cylinder z in [0, 10]) -> OK.
        //    t_out = +Y => inward = (+X) x (+Y) = +Z (above z = 10, no boundary) -> refused.
        let top_corner = Point3::new(5., 0., 10.);
        let top_circle_ccw =
            circle_walk_curve(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X, 5., 0., 1.);
        let top_circle_cw = circle_walk_curve(
            Point3::new(0., 0., 10.),
            Vector3::Z,
            Vector3::X,
            5.,
            0.,
            -1.,
        );
        assert!(
            side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: top_corner,
                    curve: &top_circle_cw,
                    tangent: -Vector3::Y,
                    at_original_boundary: false,
                    tolerance: TOL,
                },
                &|_, _| false,
            ),
            "coaxial circle with inward = -Z must be allowed"
        );
        assert!(
            !side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: top_corner,
                    curve: &top_circle_ccw,
                    tangent: Vector3::Y,
                    at_original_boundary: false,
                    tolerance: TOL,
                },
                &|_, _| false,
            ),
            "coaxial circle with inward = +Z above the cylinder must be refused"
        );

        // 2. First-step vertical line at periodic seam u = 0 on cylinder (at_original_boundary = true):
        //    Own face covers y < 0 (wrapping across u = 0 into u near 2π), y > 0 is outside.
        //    t_out = -Z => inward = (+X) x (-Z) = +Y (outside own face) vs -inward = -Y (inside) -> refused.
        //    t_out = +Z => inward = (+X) x (+Z) = -Y (inside own face across seam) -> allowed.
        let seam_pt = Point3::new(5., 0., 5.);
        let vert_up = line_walk_curve(seam_pt, Vector3::Z, &search_box);
        let vert_down = line_walk_curve(seam_pt, -Vector3::Z, &search_box);
        let own_below_seam = |fk: FaceKey, p: Point3| fk == cyl_face && p.y < 0.;
        assert!(
            side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: seam_pt,
                    curve: &vert_up,
                    tangent: Vector3::Z,
                    at_original_boundary: true,
                    tolerance: TOL,
                },
                &own_below_seam,
            ),
            "vertical line whose inward probe wraps across u = 0 into own face must be allowed"
        );
        assert!(
            !side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: seam_pt,
                    curve: &vert_down,
                    tangent: -Vector3::Z,
                    at_original_boundary: true,
                    tolerance: TOL,
                },
                &own_below_seam,
            ),
            "vertical line whose outward probe is in own face and inward is outside must be refused"
        );
        // When both probes are outside all faces (ambiguous), both directions stay allowed.
        assert!(
            side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: seam_pt,
                    curve: &vert_down,
                    tangent: -Vector3::Z,
                    at_original_boundary: true,
                    tolerance: TOL,
                },
                &|_, _| false,
            ),
            "ambiguous boundary probe must keep both directions"
        );
        // When +inward lands on another kept face while -inward does not, refuse it.
        let other_above_seam = |fk: FaceKey, p: Point3| fk == other_face && p.y > 0.;
        assert!(
            !side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: seam_pt,
                    curve: &vert_down,
                    tangent: -Vector3::Z,
                    at_original_boundary: true,
                    tolerance: TOL,
                },
                &other_above_seam,
            ),
            "inward probe landing on another kept face must be refused"
        );

        // 3. Cone coaxial circle at top rim z = 8: refuses +Z axial half-plane, allows -Z.
        let r_top = 5. + 8. * real::tan(0.25);
        let cone_top = Point3::new(r_top, 0., 8.);
        let cone_circle_ccw = circle_walk_curve(
            Point3::new(0., 0., 8.),
            Vector3::Z,
            Vector3::X,
            r_top,
            0.,
            1.,
        );
        let cone_circle_cw = circle_walk_curve(
            Point3::new(0., 0., 8.),
            Vector3::Z,
            Vector3::X,
            r_top,
            0.,
            -1.,
        );
        assert!(
            side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cone_face,
                    surface: &cone_surf,
                    point: cone_top,
                    curve: &cone_circle_cw,
                    tangent: -Vector3::Y,
                    at_original_boundary: false,
                    tolerance: TOL,
                },
                &|_, _| false,
            ),
            "cone coaxial circle with inward towards z < 8 must be allowed"
        );
        assert!(
            !side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cone_face,
                    surface: &cone_surf,
                    point: cone_top,
                    curve: &cone_circle_ccw,
                    tangent: Vector3::Y,
                    at_original_boundary: false,
                    tolerance: TOL,
                },
                &|_, _| false,
            ),
            "cone coaxial circle with inward towards z > 8 must be refused"
        );

        // 4. Coarse tolerance: just below 0.005 mm (0.004 mm, min_step 0.04 <= max_step 0.05)
        //    still probes and refuses the outward direction; at 0.01 mm (min_step 0.1 > max_step
        //    0.05), the probe does not panic and keeps both directions.
        assert!(
            !side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: seam_pt,
                    curve: &vert_down,
                    tangent: -Vector3::Z,
                    at_original_boundary: true,
                    tolerance: 0.004,
                },
                &own_below_seam,
            ),
            "tolerance 0.004 mm (below 0.005) still probes and refuses outward direction"
        );
        assert!(
            side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: seam_pt,
                    curve: &vert_down,
                    tangent: -Vector3::Z,
                    at_original_boundary: true,
                    tolerance: 0.01,
                },
                &own_below_seam,
            ),
            "tolerance 0.01 mm (above 0.005) must not panic and must keep both directions"
        );
        let cone_mid = Point3::new(5. + 4. * real::tan(0.25), 0., 4.);
        let cone_gen_down = line_walk_curve(
            cone_mid,
            Vector3::new(-real::sin(0.25), 0., -real::cos(0.25)),
            &search_box,
        );
        assert!(
            side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cone_face,
                    surface: &cone_surf,
                    point: cone_mid,
                    curve: &cone_gen_down,
                    tangent: Vector3::new(-real::sin(0.25), 0., -real::cos(0.25)),
                    at_original_boundary: true,
                    tolerance: 0.01,
                },
                &|fk, p| fk == cone_face && p.y < 0.,
            ),
            "cone boundary probe at tolerance 0.01 mm must not panic and must keep both directions"
        );
    }

    #[test]
    fn curved_boundary_probe_rejects_outward_step_that_would_shrink() {
        let (f, _e, _v) = harvest_keys();
        let cyl_face = f[0];
        let search_box = Aabb {
            min: Point3::new(-20., -20., -20.),
            max: Point3::new(20., 20., 20.),
        };
        let cyl = golf_core::geometry::Cylinder::new(5.).expect("cyl");
        let cyl_surf = PreparedSurface {
            surface: Placed::new(Surface::Cylinder(cyl), Rigid::IDENTITY),
            shift: [0., 0.],
            replaced: false,
            same_sense: true,
            tolerance: TOL,
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(cyl_face, cyl_surf.clone());
        let problem = OpeningProblem {
            groups: BTreeSet::from([cyl_face]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: Vec::new(),
            ends: Vec::new(),
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        // Cylinder patch spans `y > 0` (`u in [0, PI/2]`). At `(5, 0, 5)` (`N = +X`), stepping
        // along `+Z` puts `N x t_out = -Y` outside the face (outward/shrinking), while `-Z` puts
        // `N x t_out = +Y` inside the face.
        let pt = Point3::new(5., 0., 5.);
        let own_patch = |fk: FaceKey, p: Point3| fk == cyl_face && p.y > 0.;
        let step_outward = line_walk_curve(pt, Vector3::Z, &search_box);
        let step_inward = line_walk_curve(pt, -Vector3::Z, &search_box);

        assert!(
            !side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: pt,
                    curve: &step_outward,
                    tangent: Vector3::Z,
                    at_original_boundary: true,
                    tolerance: TOL,
                },
                &own_patch,
            ),
            "curved probe must reject outward step whose inward side lies outside the face"
        );
        assert!(
            side_of_travel_ok(
                &problem,
                &SideCheck {
                    group: cyl_face,
                    surface: &cyl_surf,
                    point: pt,
                    curve: &step_inward,
                    tangent: -Vector3::Z,
                    at_original_boundary: true,
                    tolerance: TOL,
                },
                &own_patch,
            ),
            "curved probe must accept step whose inward side lies inside the face"
        );
    }
}
