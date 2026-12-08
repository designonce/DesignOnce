/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The axes part of the contract in src/geometry/CONTRACT.md.

use core::f64::consts::FRAC_PI_2;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_core::geometry::Axis;
use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Revolution;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::Turned;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// How near a distance or unit vector worked out in floating point must be to its closed form.
const ROUNDING: f64 = 1e-14;

fn near(a: Vector3, b: Vector3) -> bool {
    (a - b).length() <= ROUNDING
}

fn cube(lo: f64, hi: f64) -> Aabb<Vector3> {
    Aabb {
        min: Vector3::splat(lo),
        max: Vector3::splat(hi),
    }
}

/// The axis through the origin tilted from z towards x by `angle` radians.
fn tilted(angle: f64) -> Axis {
    Axis::new(Point3::ZERO, Vector3::new(angle.sin(), 0., angle.cos())).expect("a direction")
}

#[test]
fn an_axis_has_a_unit_direction_and_refuses_a_zero_one() {
    let axis = Axis::new(Point3::new(1., 2., 3.), Vector3::new(0., 0., 4.)).expect("a direction");
    assert_eq!(axis.direction(), Vector3::Z);
    assert_eq!(axis.position_of(Point3::new(5., 5., 10.)), 7.);
    assert_eq!(
        Axis::new(Point3::ZERO, Vector3::new(0., 1e-13, 0.)),
        Err(GeometryError::ZeroAxis)
    );
}

#[test]
fn a_moved_axis_turns_its_direction_and_moves_its_origin() {
    let isometry = Isometry3::from_parts(
        Vector3::new(0., 0., 5.),
        Rotation3::from_rotation_z(FRAC_PI_2),
    );
    let moved = Axis::X.moved(golf_spaces::Rigid::new(isometry).expect("finite placement"));
    assert_eq!(moved.origin(), Point3::new(0., 0., 5.));
    assert!(near(moved.direction(), Vector3::Y));
}

#[test]
fn a_box_spans_the_positions_of_its_corners_along_an_axis() {
    let box_ = Aabb {
        min: Vector3::ZERO,
        max: Vector3::new(1., 2., 3.),
    };
    assert_eq!(Axis::Z.distance_to(Point3::new(3., 4., 7.)), 5.);
    assert_eq!(Axis::Z.span_over(&box_), (0., 3.));
    let diagonal = Axis::new(Point3::splat(1.), Vector3::splat(1.)).expect("a direction");
    let (lo, hi) = diagonal.span_over(&box_);
    assert!((lo + 3f64.sqrt()).abs() <= ROUNDING, "{lo}");
    assert!((hi - 3f64.sqrt()).abs() <= ROUNDING, "{hi}");
}

#[test]
fn a_tilted_axis_strays_further_the_further_along_it_is() {
    // From z, the axis tilted by an angle is the length along z times the sine of the angle away.
    let angle: f64 = 0.3;
    for (span, furthest) in [((0., 4.), 4.), ((-6., 2.), 6.)] {
        let found = Axis::Z.furthest_from(&tilted(angle), span);
        assert!(
            (found - furthest * angle.sin()).abs() <= ROUNDING,
            "{span:?}: {found}"
        );
    }
    let beside = Axis::new(Point3::new(0.25, 0., 0.), Vector3::Z).expect("a direction");
    assert_eq!(Axis::Z.furthest_from(&beside, (-100., 100.)), 0.25);
}

#[test]
fn axes_are_coaxial_within_the_tolerance_over_the_box() {
    let tolerance = 1e-6;
    let beside = Axis::new(Point3::new(tolerance, 0., 0.), Vector3::Z).expect("a direction");
    assert!(Axis::Z.coaxial(&beside, &cube(-5., 5.), tolerance));
    assert!(!Axis::Z.coaxial(&beside, &cube(-5., 5.), tolerance * (1. - 1e-9)));
    // A tilt of 1e-9 radians strays 1e-8 over a box 10 across, and 1e-5 over one 10⁴ across.
    let tilt = tilted(1e-9);
    assert!(Axis::Z.coaxial(&tilt, &cube(-5., 5.), tolerance));
    assert!(!Axis::Z.coaxial(&tilt, &cube(-5e3, 5e3), tolerance));
    // A box round no points holds no stretch of either axis to compare.
    assert!(!Axis::Z.coaxial(&Axis::Z, &cube(f64::INFINITY, f64::NEG_INFINITY), tolerance));
}

#[test]
fn a_direction_is_parallel_or_perpendicular_over_its_reach() {
    // At 1e-6 radians off, a stretch of half a millimetre strays 5e-7 and one of 2 mm 2e-6.
    let (angle, tolerance): (f64, f64) = (1e-6, 1e-6);
    let off_z = Vector3::new(angle.sin(), 0., angle.cos());
    assert!(Axis::Z.parallel(off_z, 0.5, tolerance));
    assert!(!Axis::Z.parallel(off_z, 2., tolerance));
    assert!(Axis::Z.parallel(-off_z, 0.5, tolerance));
    let off_x = Vector3::new(angle.cos(), 0., angle.sin());
    assert!(Axis::Z.perpendicular(off_x, 0.5, tolerance));
    assert!(!Axis::Z.perpendicular(off_x, 2., tolerance));
}

#[test]
fn surfaces_of_revolution_are_turned_about_their_axes_and_spheres_about_their_centres() {
    let (at, along) = (Point3::new(1., 2., 3.), Vector3::Y);
    let axis_of = |surface: Surface, isometry: Isometry3| match Placed::new(
        surface,
        golf_spaces::Rigid::new(isometry).expect("finite placement"),
    )
    .turned_about()
    {
        Some(Turned::Axis(axis)) => axis,
        other => panic!("not turned about an axis: {other:?}"),
    };
    let (cylinder, iso) = Cylinder::about(at, along, Vector3::X, 2.).expect("a cylinder");
    let (cone, cone_iso) = Cone::about(at, along, Vector3::X, 2., 0.4).expect("a cone");
    let (torus, torus_iso) = Torus::about(at, along, Vector3::X, 5., 1.).expect("a torus");
    let (line, placed) =
        Line::between(&Point2::new(2., 0.), &Point2::new(2., 3.)).expect("the ends are apart");
    let revolution = Revolution::new(Curve::Line(line), placed).expect("a profile");
    for axis in [
        axis_of(Surface::Cylinder(cylinder), iso),
        axis_of(Surface::Cone(cone), cone_iso),
        axis_of(Surface::Torus(torus), torus_iso),
        axis_of(Surface::Revolution(Box::new(revolution)), iso),
    ] {
        assert!(
            near(axis.origin(), at) && near(axis.direction(), along),
            "{axis:?}"
        );
    }
    let (sphere, sphere_iso) = Sphere::about(at, along, Vector3::X, 2.).expect("a sphere");
    assert_eq!(
        Placed::new(
            Surface::Sphere(sphere),
            golf_spaces::Rigid::new(sphere_iso).expect("finite placement")
        )
        .turned_about(),
        Some(Turned::Centre(at))
    );
    let (plane, plane_iso) = Plane::about(at, along, Vector3::X).expect("a plane");
    assert_eq!(
        Placed::new(
            Surface::Plane(plane),
            golf_spaces::Rigid::new(plane_iso).expect("finite placement")
        )
        .turned_about(),
        None
    );
}

#[test]
fn a_circle_turns_anticlockwise_about_its_axis_and_a_line_has_none() {
    let centre = Point3::new(1., 2., 3.);
    let start = centre + Vector3::X * 2.;
    for (length, direction) in [(3., Vector3::Z), (-3., -Vector3::Z)] {
        let (circle, iso) =
            Circle::from_centre(&centre, &start, &Vector3::Y, length).expect("a circle");
        let axis = SpaceCurve::free(
            Curve::Circle(circle),
            golf_spaces::Rigid::new(iso).expect("finite placement"),
        )
        .turned_about()
        .expect("a circle has an axis");
        assert!(
            near(axis.origin(), centre) && near(axis.direction(), direction),
            "{length}: {axis:?}"
        );
    }
    // A circle on a plane with no free curve kept is raised through the plane.
    let (plane, plane_iso) = Plane::about(centre, Vector3::Z, Vector3::X).expect("a plane");
    let (round, round_iso) =
        Circle::from_centre(&Point2::ZERO, &Point2::new(2., 0.), &Vector2::Y, 3.)
            .expect("a circle");
    let on_plane = SpaceCurve::OnSurface {
        surface: Arc::new(Placed::new(
            Surface::Plane(plane),
            golf_spaces::Rigid::new(plane_iso).expect("finite placement"),
        )),
        pcurve: Arc::new(Pcurve::new(
            Curve::Circle(round),
            golf_spaces::Rigid::new(round_iso).expect("finite pcurve placement"),
        )),
        depth: 1,
        free: None,
    };
    let axis = on_plane.turned_about().expect("a circle has an axis");
    assert!(
        near(axis.origin(), centre) && near(axis.direction(), Vector3::Z),
        "{axis:?}"
    );
    let (line, iso) = Line::between(&centre, &start).expect("apart");
    assert_eq!(
        SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("finite placement")
        )
        .turned_about(),
        None
    );
}

#[test]
fn nearest_axis_points_cover_skew_intersecting_and_parallel_axes() {
    let cases = [
        (
            Axis::X,
            Axis::new(Point3::new(5., 0., 3.), Vector3::Y).expect("unit direction"),
            [Point3::new(5., 0., 0.), Point3::new(5., 0., 3.)],
        ),
        (Axis::X, Axis::Y, [Point3::ZERO, Point3::ZERO]),
        (
            Axis::Z,
            Axis::new(Point3::new(2., 0., 4.), Vector3::NEG_Z).expect("unit direction"),
            [Point3::new(0., 0., 4.), Point3::new(2., 0., 4.)],
        ),
    ];
    for (a, b, expected) in cases {
        let points = a.nearest_points(&b, 0.);
        assert_eq!(points, expected);
        let reversed = b.nearest_points(&a, 0.);
        assert_eq!(
            reversed[0].distance(reversed[1]),
            points[0].distance(points[1])
        );
    }
}

#[test]
fn axes_within_the_parallel_tolerance_are_offset_by_their_perpendicular_gap() {
    let tilted =
        Axis::new(Point3::new(5., 0., 3.), Vector3::new(1e-16, 0., 1.)).expect("unit direction");
    let points = Axis::Z.nearest_points(&tilted, 1e-12);
    assert_eq!(points, [Point3::new(0., 0., 3.), Point3::new(5., 0., 3.)]);
}

#[test]
fn an_axis_gives_its_nearest_point_and_its_angle_to_another_either_way() {
    let axis = Axis::new(Point3::new(1., 2., 7.), -Vector3::Z).expect("a direction");
    let nearest = axis.closest_point(Point3::new(4., 2., -3.));
    assert_eq!(nearest, Point3::new(1., 2., -3.));
    assert_eq!(axis.angle_to(&Axis::Z), 0.);
    assert_eq!(Axis::X.angle_to(&Axis::Z), std::f64::consts::FRAC_PI_2);
    let tilted = Axis::new(Point3::ZERO, Vector3::new(1., 0., 1.)).expect("a direction");
    let angle = tilted.angle_to(&Axis::Z);
    assert!(
        (angle - std::f64::consts::FRAC_PI_4).abs() <= ROUNDING,
        "{angle}"
    );
}
