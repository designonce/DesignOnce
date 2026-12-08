/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! Where a line or a plane through a point meets a curve, and the queries along a direction that
//! a curve's coordinates across it answer: against closed forms and dense sampling.

use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::meet::Flattened;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::Track;
use golf_core::geometry::meet::intersections;
use golf_core::geometry::meet::line_hits;
use golf_core::geometry::meet::nearest;
use golf_core::geometry::meet::placed;
use golf_core::geometry::meet::plane_hits;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// How near a point must come to a line to meet it, for the queries.
const EPSILON: f64 = 1e-9;
/// How far an answer in closed form may be from its value, by rounding.
const ROUNDING: f64 = 1e-12;
/// How far a parameter found by a search may be from its closed form.
const SEARCHED: f64 = 1e-7;
/// The steps a curve is sampled at, densely.
const SAMPLES: usize = 4000;

/// The unit circle about the origin in the plane `z = 0`, whole, from `x`.
fn unit_circle() -> (Curve<Vector3>, golf_spaces::Rigid<Isometry3>) {
    let (circle, iso) =
        Circle::from_centre(&Point3::ZERO, &Point3::X, &Vector3::Y, TAU).expect("a circle");
    (
        Curve::Circle(circle),
        golf_spaces::Rigid::new(iso).expect("a rigid motion"),
    )
}

/// Numbers from a fixed sequence, for cases that are many but the same on every run.
struct Numbers(u64);

impl Numbers {
    /// The next number, from `lo` up to `hi`.
    fn next(&mut self, lo: f64, hi: f64) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        lo + (hi - lo) * (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn point(&mut self, size: f64) -> Point3 {
        Point3::new(
            self.next(-size, size),
            self.next(-size, size),
            self.next(-size, size),
        )
    }

    fn direction(&mut self) -> Vector3 {
        self.point(1.).normalize()
    }

    /// A quartic Bézier curve.
    fn bezier(&mut self) -> Curve<Vector3> {
        let points = (0..5).map(|_| self.point(3.)).collect();
        let bezier = golf_core::nurbs::NurbsCurve::bezier(points).expect("a Bézier curve");
        Curve::Nurbs(NurbsCurve::new(bezier).expect("a valid curve"))
    }
}

#[test]
fn a_line_meets_a_circle_where_the_circle_s_points_are_on_it() {
    let (c, ic) = unit_circle();
    let track = placed(&c, ic);
    let range = (0., c.span());
    // Along x through the centre: at angles 0 and π, one ahead and one behind.
    let hits = line_hits(&track, range, Vector3::ZERO, Vector3::X, EPSILON);
    let [first, second] = hits.as_slice() else {
        panic!("{hits:?} is not two hits");
    };
    assert!(
        first.u.abs() < SEARCHED && (first.along - 1.).abs() < ROUNDING,
        "{first:?}"
    );
    assert!(
        (second.u - PI).abs() < SEARCHED && (second.along + 1.).abs() < ROUNDING,
        "{second:?}"
    );
    // Down through the point at 60°, from 5 above it.
    let at = Vector3::new(0.5, 0.75_f64.sqrt(), 0.);
    let hits = line_hits(&track, range, at + Vector3::Z * 5., -Vector3::Z, EPSILON);
    let [hit] = hits.as_slice() else {
        panic!("{hits:?} is not one hit");
    };
    assert!(
        (hit.u - PI / 3.).abs() < SEARCHED && (hit.along - 5.).abs() < ROUNDING,
        "{hit:?}"
    );
    // Down through the centre, and down just outside the circle: none.
    for origin in [Vector3::Z, Vector3::new(1. + 10. * EPSILON, 0., 1.)] {
        let missed = line_hits(&track, range, origin, -Vector3::Z, EPSILON);
        assert!(missed.is_empty(), "{origin}: {missed:?}");
    }
    // Down just inside the epsilon of it: one.
    let grazing = line_hits(
        &track,
        range,
        Vector3::new(1. + EPSILON / 2., 0., 1.),
        -Vector3::Z,
        EPSILON,
    );
    assert_eq!(grazing.len(), 1, "{grazing:?}");
}

#[test]
fn a_circle_crosses_a_plane_through_its_chord_at_the_chord_s_ends() {
    let (c, ic) = unit_circle();
    let track = placed(&c, ic);
    let found = plane_hits(
        &track,
        (0., c.span()),
        Vector3::new(0.5, 7., -3.),
        Vector3::X,
        EPSILON,
    );
    let [a, b] = found.as_slice() else {
        panic!("{found:?} is not two crossings");
    };
    assert!((a - PI / 3.).abs() < SEARCHED, "{found:?}");
    assert!((b - 5. * PI / 3.).abs() < SEARCHED, "{found:?}");
}

#[test]
fn a_circle_seen_along_a_tilted_direction_is_nearest_a_point_where_its_ellipse_is() {
    // Seen along a direction 60° from the axis, the unit circle is an ellipse of radii 1 and 1/2;
    // a point along the direction from the centre is seen at its centre and is nearest the ends of
    // its short axis.
    let (c, ic) = unit_circle();
    let track = placed(&c, ic);
    let direction = Vector3::new(0., 0.75_f64.sqrt(), 0.5);
    let flat = Flattened::across(&track, direction);
    let o: Vector2 = flat.flatten(direction * 7.);
    let found = nearest(&flat, (0., c.span()), o);
    assert!((found.distance - 0.5).abs() < SEARCHED, "{found:?}");
    let angle = found.u % PI;
    assert!((angle - PI / 2.).abs() < 1e-4, "{found:?}");
}

#[test]
fn for_many_nurbs_a_line_through_a_point_of_one_meets_it_there_and_nowhere_sampling_misses() {
    let mut n = Numbers(11);
    for case in 0..100 {
        let curve = n.bezier();
        let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
        let range = (0., curve.span());
        let u = n.next(0.05, 0.95) * curve.span();
        let direction = n.direction();
        let origin = track.at(u) - direction * n.next(-4., 4.);
        let hits = line_hits(&track, range, origin, direction, EPSILON);
        let gap = |p: Vector3| (p - origin).cross(direction).length();
        assert!(
            hits.iter()
                .all(|h| (gap(track.at(h.u)) - h.gap).abs() < ROUNDING && h.gap <= EPSILON),
            "case {case}: {hits:?}"
        );
        assert!(
            hits.iter()
                .any(|h| track.at(h.u).distance(track.at(u)) < SEARCHED),
            "case {case}: no hit at {u} in {hits:?}"
        );
        // Where dense sampling finds the curve within a hair of the line, a hit is near.
        let near = (0..=SAMPLES)
            .map(|k| curve.span() * k as f64 / SAMPLES as f64)
            .filter(|&t| gap(track.at(t)) < 1e-6)
            .collect::<Vec<_>>();
        assert!(
            near.iter().all(|&t| hits
                .iter()
                .any(|h| track.at(h.u).distance(track.at(t)) < 1e-3)),
            "case {case}: sampled near {near:?}, found {hits:?}"
        );
    }
}

#[test]
fn for_many_nurbs_the_plane_crossings_are_where_dense_sampling_changes_side() {
    let mut n = Numbers(5);
    for case in 0..100 {
        let curve = n.bezier();
        let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
        let normal = n.direction();
        let origin = n.point(1.);
        let found = plane_hits(&track, (0., curve.span()), origin, normal, EPSILON);
        let side = |t: f64| (track.at(t) - origin).dot(normal);
        assert!(
            found.iter().all(|&t| side(t).abs() <= EPSILON),
            "case {case}: {found:?}"
        );
        let changes = (0..SAMPLES)
            .map(|k| curve.span() * k as f64 / SAMPLES as f64)
            .filter(|&t| {
                let next = t + curve.span() / SAMPLES as f64;
                side(t).signum() != side(next).signum()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            found.len(),
            changes.len(),
            "case {case}: {found:?} against {changes:?}"
        );
    }
}

#[test]
fn a_loop_from_a_cusp_crosses_a_plane_through_it_twice() {
    let p1 = Point3::new(-26.006749509770323, 4.574272775806001, -26.275425480373382);
    let d2 = Vector3::new(-12.094377971760693, 25.50703376108116, 0.10383640233637692);
    let bezier =
        golf_core::nurbs::NurbsCurve::bezier(vec![p1, p1, p1 - d2 / 3., p1]).expect("a loop");
    let curve = Curve::Nurbs(NurbsCurve::new(bezier).expect("a valid curve"));
    let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
    let v0 = Vector3::new(
        -0.9546258354442632,
        -0.051631263540621974,
        0.9447758445749688,
    );
    let v1 = Vector3::new(0.4995453827349876, 0.9390247808975292, 0.43016731548215725);
    let origin = Point3::new(-24.144006435043856, 2.5205018014630647, -25.54623460307378);
    let found = plane_hits(&track, (0., 1.), origin, v1.cross(v0).normalize(), EPSILON);
    let [a, b] = found.as_slice() else {
        panic!("{found:?} is not two crossings");
    };
    assert!(
        (a - 0.49572).abs() < 1e-4 && (b - 0.81211).abs() < 1e-4,
        "{found:?}"
    );
    // A line through its point at 0.3 meets it there.
    let hits = line_hits(
        &track,
        (0., 1.),
        track.at(0.3) - v1 * 2.,
        v1.normalize(),
        EPSILON,
    );
    assert!(
        hits.iter().any(|h| (h.u - 0.3).abs() < SEARCHED),
        "{hits:?}"
    );
}

/// Two cubics seen along a direction cross once, and the second's start is seen 0.30 from the
/// first, within the tolerance 0.5, though between the two it goes over 0.6 away: two meetings.
#[test]
fn a_curve_s_start_within_the_tolerance_of_the_other_is_a_meeting() {
    let hermite = |p1: [f64; 2], d1: [f64; 2], p2: [f64; 2], d2: [f64; 2]| {
        let [p1, d1, p2, d2] = [p1, d1, p2, d2].map(|[x, y]| Point3::new(x, y, 0.));
        let points = vec![p1, p1 + d1 / 3., p2 - d2 / 3., p2];
        let bezier = golf_core::nurbs::NurbsCurve::bezier(points).expect("a cubic");
        Curve::Nurbs(NurbsCurve::new(bezier).expect("a valid curve"))
    };
    let c1 = hermite(
        [20.24794196098776, 8.005064233202518],
        [41.13136801710958, 20.946037417539316],
        [26.64663442568896, 30.9849512619801],
        [-0.4817656940884447, 36.34686590668193],
    );
    let c2 = hermite(
        [29.292125048702744, 17.61663914170034],
        [24.841350986671046, 9.692254281238363],
        [-16.401029539465462, -15.343694843636042],
        [15.38021396428806, -18.141898788868772],
    );
    let across = Vector3::new(0.8708174521123734, -0.18786134724570921, 0.4542962461957412);
    let (t1, t2) = (
        placed(&c1, golf_spaces::Rigid::IDENTITY),
        placed(&c2, golf_spaces::Rigid::IDENTITY),
    );
    let (f1, f2) = (
        Flattened::across(&t1, across),
        Flattened::across(&t2, across),
    );
    let found: Vec<Meet<Vector2>> = intersections(&f1, (0., 1.), &f2, (0., 1.), 0.5);
    let points = found
        .iter()
        .map(|m| match *m {
            Meet::Point { a, b, distance, .. } => (a, b, distance),
            Meet::Overlap { .. } => panic!("{found:?} has an overlap"),
        })
        .collect::<Vec<_>>();
    // The crossing, and the start of the second curve with its nearest point on the first, from
    // sampling each curve at 200 001 points.
    let [crossing, start] = points[..] else {
        panic!("{found:?} is not two meetings");
    };
    assert!(
        (crossing.0 - 0.46356).abs() < 1e-4 && (crossing.1 - 0.15968).abs() < 1e-4,
        "{found:?}"
    );
    assert_eq!(start.1, 0., "{found:?}");
    assert!(
        (start.0 - 0.50745).abs() < 1e-4 && (start.2 - 0.30003).abs() < 1e-4,
        "{found:?}"
    );
}
