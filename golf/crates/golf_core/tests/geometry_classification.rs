/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The parts of the contract in src/geometry/CONTRACT.md on how flat and how smooth curves are, short
//! spans and the areas loops sweep.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;

use golf_core::geometry::Circle;
use golf_core::geometry::Continuity;
use golf_core::geometry::ContinuityTolerance;
use golf_core::geometry::Curve;
use golf_core::geometry::Flat;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::Umm;
use golf_core::geometry::winding;
use golf_core::nurbs::KnotVector;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;

/// How far a distance or area may be from its closed form by rounding.
const ROUNDING: f64 = 1e-12;
/// The precision asked of a deviation in these tests.
const PRECISION: f64 = 1e-9;

fn nurbs(degree: usize, knots: Vec<f64>, points: Vec<Vector3>) -> Curve<Vector3> {
    let knots = KnotVector::new(knots, degree, false).expect("the knots are clamped and ordered");
    let curve =
        golf_core::nurbs::Spline::new(knots, points, None).expect("the points fit the knots");
    Curve::Nurbs(NurbsCurve::new(curve).expect("the curve has a domain"))
}

/// The quadratic Bézier from (0, 0, 0) through (1, 1, 0) to (2, 0, 0), whose highest point is at
/// height a half.
fn arch() -> Curve<Vector3> {
    nurbs(
        2,
        vec![0., 0., 0., 1., 1., 1.],
        vec![
            Vector3::ZERO,
            Vector3::new(1., 1., 0.),
            Vector3::new(2., 0., 0.),
        ],
    )
}

#[test]
fn a_deviation_is_within_its_precision_above_the_furthest_distance() {
    let x_axis = Flat::Line {
        point: Vector3::ZERO,
        direction: Vector3::X,
    };
    let deviation = arch()
        .deviation(&x_axis, PRECISION)
        .expect("a NURBS has a deviation");
    assert!((0.5..=0.5 + PRECISION).contains(&deviation), "{deviation}");

    let circle = Curve::<Vector3>::Circle(Circle::full(3.).expect("the radius is positive"));
    let from_centre = circle
        .deviation(&Flat::Point(Vector3::ZERO), PRECISION)
        .expect("a circle has a deviation");
    assert!(
        (3. - ROUNDING..=3. + PRECISION).contains(&from_centre),
        "{from_centre}"
    );
    let across = Flat::Plane {
        point: Vector3::ZERO,
        normal: Vector3::Z,
    };
    assert_eq!(circle.deviation(&across, PRECISION), Ok(0.));
}

/// The full circle of `radius` about the origin in the XY plane, as a rational quadratic NURBS of
/// four quarters.
fn nurbs_circle(radius: f64) -> Curve<Vector3> {
    let corner = core::f64::consts::FRAC_1_SQRT_2;
    let points = [
        (1., 0.),
        (1., 1.),
        (0., 1.),
        (-1., 1.),
        (-1., 0.),
        (-1., -1.),
        (0., -1.),
        (1., -1.),
        (1., 0.),
    ]
    .map(|(x, y)| Vector3::new(x * radius, y * radius, 0.));
    let weights = (0..9)
        .map(|k| if k % 2 == 0 { 1. } else { corner })
        .collect();
    let knots = vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.];
    let knots = KnotVector::new(knots, 2, false).expect("the knots are clamped and ordered");
    let curve = golf_core::nurbs::Spline::new(knots, points.to_vec(), Some(weights))
        .expect("the points fit the knots");
    Curve::Nurbs(NurbsCurve::new(curve).expect("the curve has a domain"))
}

#[test]
fn a_circle_is_a_point_within_a_tolerance_only_where_its_radius_is_within_it() {
    // Every point of the circle is as far from its centre, so its deviation from the centre is
    // found to the precision only by cutting the whole circle finely.
    assert_eq!(nurbs_circle(8.).point_within(1e-9), Ok(None));
    let small = nurbs_circle(1e-10);
    let fit = small
        .point_within(1e-9)
        .expect("a NURBS has a deviation")
        .expect("the circle is within the tolerance of its centre");
    let deviation = small
        .deviation(&fit.flat, 1e-12)
        .expect("a NURBS has a deviation");
    assert_eq!(fit.deviation, deviation);
}

#[test]
fn a_circle_is_in_its_plane_and_a_helix_is_not_in_any() {
    let circle = Curve::<Vector3>::Circle(Circle::new(2., 3.).expect("the arc is valid"));
    let fit = circle
        .plane_within(1e-9)
        .expect("a circle has a deviation")
        .expect("the circle is in its plane");
    let Flat::Plane { normal, .. } = fit.flat else {
        panic!("a plane was fitted");
    };
    assert!((normal.z.abs() - 1.).abs() <= ROUNDING, "{normal}");
    assert!(fit.deviation <= ROUNDING, "{}", fit.deviation);
    // One turn of radius 2 rising 1: its ends are 1 apart along the axis and its points 2 from
    // it, so it strays from any plane by more than 0.4.
    let helix = Curve::Sinusoid(Sinusoid::helix(2., 1., 1.).expect("the helix is valid"));
    assert_eq!(helix.plane_within(0.4), Ok(None));
    assert!(matches!(helix.plane_within(3.), Ok(Some(_))));
}

#[test]
fn a_curve_is_straight_or_a_point_where_it_is_within_the_tolerance_of_one() {
    let straight = nurbs(
        2,
        vec![0., 0., 0., 1., 2., 2., 2.],
        vec![
            Vector3::ZERO,
            Vector3::new(1., 1., 1.),
            Vector3::new(2., 2., 2.),
            Vector3::new(4., 4., 4.),
        ],
    );
    let fit = straight
        .line_within(1e-9)
        .expect("a NURBS has a deviation")
        .expect("the curve is straight");
    assert!(fit.deviation <= ROUNDING, "{}", fit.deviation);
    // The arch rises a half, so no line is within a quarter of it.
    assert_eq!(arch().line_within(0.2), Ok(None));
    assert!(matches!(arch().line_within(0.3), Ok(Some(_))));

    let point = Vector3::new(1., 2., 3.);
    let dot = nurbs(
        1,
        vec![0., 0., 1., 1.],
        vec![point, point + Vector3::X * 1e-9],
    );
    let fit = dot
        .point_within(1e-6)
        .expect("a NURBS has a deviation")
        .expect("the curve is within 1e-6 of a point");
    assert!(fit.deviation <= 1e-9, "{}", fit.deviation);
    assert_eq!(arch().point_within(1e-6), Ok(None));
}

#[test]
fn continuity_at_a_knot_follows_the_control_points_round_it() {
    let tolerance = ContinuityTolerance {
        distance: 1e-9,
        angle: 1e-9,
        curvature: 1e-9,
    };
    // A corner of a polyline.
    let corner = nurbs(
        1,
        vec![0., 0., 1., 2., 2.],
        vec![Vector3::ZERO, Vector3::X, Vector3::new(1., 1., 0.)],
    );
    assert_eq!(corner.continuity(Umm(1.), &tolerance), Some(Continuity::G0));
    // A double knot of a quadratic whose control points round it are on one line: the tangent
    // keeps its direction but its curvature jumps from the arch's to none.
    let tangent = nurbs(
        2,
        vec![0., 0., 0., 1., 1., 2., 2., 2.],
        vec![
            Vector3::ZERO,
            Vector3::new(1., 1., 0.),
            Vector3::new(2., 1., 0.),
            Vector3::new(3., 1., 0.),
            Vector3::new(4., 1., 0.),
        ],
    );
    assert_eq!(
        tangent.continuities(&tolerance),
        Some(vec![(Umm(1.), Continuity::G1)])
    );
    // A single knot of a cubic.
    let smooth = nurbs(
        3,
        vec![0., 0., 0., 0., 1., 2., 2., 2., 2.],
        vec![
            Vector3::ZERO,
            Vector3::new(1., 2., 0.),
            Vector3::new(2., -1., 0.),
            Vector3::new(3., 2., 1.),
            Vector3::new(4., 0., 0.),
        ],
    );
    assert_eq!(smooth.continuity(Umm(1.), &tolerance), Some(Continuity::G2));
    assert_eq!(
        Continuity::between(
            [Vector3::ZERO, Vector3::X, Vector3::ZERO],
            [Vector3::Y, Vector3::X, Vector3::ZERO],
            &tolerance
        ),
        Continuity::Broken
    );
}

#[test]
fn a_corner_of_a_closed_curve_is_the_same_corner_a_period_on() {
    let tolerance = ContinuityTolerance {
        distance: 1e-9,
        angle: 1e-9,
        curvature: 1e-9,
    };
    // A triangle with its corners at `u` = 0, 1 and 2, round over a period of 3.
    let knots = KnotVector::new(vec![0., 0., 1., 2., 3., 3.], 1, true).expect("closed knots");
    let triangle = golf_core::nurbs::Spline::new(
        knots,
        vec![Vector3::ZERO, Vector3::X, Vector3::Y, Vector3::ZERO],
        None,
    )
    .expect("the points fit the knots");
    let triangle = Curve::Nurbs(NurbsCurve::new(triangle).expect("the curve has a domain"));
    for u in [1., 4.] {
        assert_eq!(
            triangle.continuity(Umm(u), &tolerance),
            Some(Continuity::G0),
            "{u}"
        );
    }
}

#[test]
fn a_short_span_is_found_and_cut_out() {
    let short = Vector3::new(1. + 1e-9, 0., 0.);
    let curve = nurbs(
        1,
        vec![0., 0., 1., 2., 3., 3.],
        vec![Vector3::ZERO, Vector3::X, short, Vector3::new(2., 0., 0.)],
    );
    let Curve::Nurbs(curve) = curve else {
        panic!("a NURBS was made");
    };
    assert_eq!(curve.degenerate_spans(1e-6), Ok(vec![(Umm(1.), Umm(2.))]));
    let (without, runs) = curve
        .without_degenerate_spans(1e-6)
        .expect("the parts join")
        .expect("the curve is longer than its short span");
    assert_eq!(runs, 1);
    assert_eq!(without.spline().knots().knots(), &[0., 0., 1., 2., 2.]);
    assert_eq!(
        without.spline().control_points().collect::<Vec<_>>(),
        vec![
            Vector3::ZERO,
            Vector3::X.midpoint(short),
            Vector3::new(2., 0., 0.)
        ]
    );
    assert_eq!(curve.without_degenerate_spans(10.), Ok(None));
}

#[test]
fn a_loop_sweeps_the_area_it_encloses_about_the_way_it_turns() {
    let circle = Curve::<Vector3>::Circle(Circle::full(2.).expect("the radius is positive"));
    let swept = circle.swept_area();
    assert!(
        (swept - Vector3::Z * 4. * PI).length() <= ROUNDING,
        "{swept}"
    );

    // A unit square in the plane z = 5, from lines placed round it anticlockwise about z.
    let side = Curve::<Vector3>::Line(Line::new(1.).expect("the length is positive"));
    let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)];
    let placed = corners
        .iter()
        .enumerate()
        .map(|(k, &(x, y))| {
            Isometry3::from_parts(
                Vector3::new(x, y, 5.),
                Rotation3::from_rotation_z(FRAC_PI_2 * k as f64),
            )
        })
        .collect::<Vec<_>>();
    let area = winding::loop_area(placed.iter().map(|i| (&side, i, false)));
    assert!((area - Vector3::Z).length() <= ROUNDING, "{area}");
    let backwards = winding::loop_area(placed.iter().rev().map(|i| (&side, i, true)));
    assert!((backwards + Vector3::Z).length() <= ROUNDING, "{backwards}");

    let square = corners.map(|(x, y)| Point3::new(x, y, 5.));
    assert_eq!(winding::polygon_area(&square), Vector3::Z);
}
