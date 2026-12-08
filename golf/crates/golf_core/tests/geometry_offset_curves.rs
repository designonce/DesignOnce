/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The offset curve parts of the contract in src/geometry/CONTRACT.md.

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Ellipse;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::OffsetCurve;
use golf_core::geometry::Umm;
use golf_core::geometry::meet;
use golf_core::geometry::meet::Track;
use golf_core::nurbs::KnotVector;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

/// Rounding of points and derivatives evaluated from trigonometric and NURBS closed forms, within a
/// few operations of their sizes here (below 100).
const CLOSED_FORM: f64 = 1e-10;
/// Points sampled along a curve, many more than an approximation checks.
const SAMPLES: usize = 2000;

fn samples(lo: f64, hi: f64) -> impl Iterator<Item = f64> {
    (0..=SAMPLES).map(move |k| lo + (hi - lo) * k as f64 / SAMPLES as f64)
}

/// A circle of radius 2 about `(1, -3)`, run anticlockwise, in two dimensions.
fn circle() -> OffsetCurve<Vector2> {
    let circle = Circle::full(2.).expect("positive radius");
    OffsetCurve::new(
        Curve::Circle(circle),
        Isometry2::from_translation(Vector2::new(1., -3.)),
        Vector3::Z,
        0.5,
    )
    .expect("finite distance and a normal along z")
}

#[test]
fn a_circle_moved_to_its_right_is_a_larger_circle_at_its_parameters() {
    let offset = circle();
    let centre = Vector2::new(1., -3.);
    let (exact, isometry) = offset.exact().expect("a circle's offset is a circle");
    assert!(matches!(exact, Curve::Sinusoid(_)));
    for u in samples(0., offset.range().1) {
        let angle = u / 2.;
        let expected = centre + Vector2::new(angle.cos(), angle.sin()) * 2.5;
        let point = offset.point(Umm(u)).expect("a circle has a tangent");
        assert!((point - expected).length() <= CLOSED_FORM);
        assert!((isometry * exact.point(Umm(u)) - expected).length() <= CLOSED_FORM);
        let [_, d1, d2] = offset
            .derivatives::<3>(Umm(u))
            .expect("a circle has derivatives");
        let along = Vector2::new(-angle.sin(), angle.cos()) * 1.25;
        let inward = -Vector2::new(angle.cos(), angle.sin()) * 0.625;
        assert!((d1 - along).length() <= CLOSED_FORM);
        assert!((d2 - inward).length() <= CLOSED_FORM);
        assert!((offset.along(u) - along).length() <= CLOSED_FORM);
    }
}

#[test]
fn a_circle_moved_past_its_centre_is_evaluated_through_it() {
    let offset = OffsetCurve::new(
        Curve::<Vector2>::Circle(Circle::full(2.).expect("positive radius")),
        Isometry2::IDENTITY,
        Vector3::Z,
        -3.,
    )
    .expect("finite distance");
    for u in samples(0., offset.range().1) {
        let angle = u / 2.;
        let expected = -Vector2::new(angle.cos(), angle.sin());
        let point = offset.point(Umm(u)).expect("a circle has a tangent");
        assert!((point - expected).length() <= CLOSED_FORM);
    }
    let onto_centre = OffsetCurve::new(
        Curve::<Vector2>::Circle(Circle::full(2.).expect("positive radius")),
        Isometry2::IDENTITY,
        Vector3::Z,
        -2.,
    )
    .expect("finite distance");
    assert!(onto_centre.exact().is_none());
}

#[test]
fn an_ellipse_moved_is_its_point_plus_the_distance_along_its_right_normal() {
    let (a, b, distance) = (5., 2., 0.75);
    let ellipse = Ellipse::full(a, b).expect("positive radii");
    let offset = OffsetCurve::new(
        Curve::<Vector2>::Ellipse(ellipse),
        Isometry2::IDENTITY,
        Vector3::Z,
        distance,
    )
    .expect("finite distance");
    assert!(offset.exact().is_none());
    // The ellipse's `u` is its angle times its scale, and its right normal points outward.
    let scale = ellipse.scale();
    let expected = |u: f64| {
        let (sin, cos) = (u / scale).sin_cos();
        let outward = Vector2::new(b * cos, a * sin);
        Vector2::new(a * cos, b * sin) + outward.normalize() * distance
    };
    for u in samples(0., ellipse.span()) {
        let point = offset.point(Umm(u)).expect("an ellipse has a tangent");
        assert!((point - expected(u)).length() <= CLOSED_FORM);
        // The offset's tangent is the ellipse's times `1 + d κ`.
        let (sin, cos) = (u / scale).sin_cos();
        let speed = (a * a * sin * sin + b * b * cos * cos).sqrt();
        let curvature = a * b / speed.powi(3);
        let tangent = Vector2::new(-a * sin, b * cos) / scale * (1. + distance * curvature);
        let [_, d1] = offset
            .derivatives::<2>(Umm(u))
            .expect("an ellipse has derivatives");
        assert!((d1 - tangent).length() <= CLOSED_FORM);
    }
    let tolerance = 1e-4;
    let fit = offset.approximate(tolerance).expect("a smooth offset fits");
    let furthest = samples(0., ellipse.span())
        .map(|u| (fit.point(Umm(u)) - expected(u)).length())
        .fold(0., f64::max);
    assert!(furthest <= tolerance, "{furthest} past {tolerance}");
}

/// A planar cubic B-spline with an interior knot, in two dimensions.
fn spline() -> Curve<Vector2> {
    let knots = KnotVector::new(vec![0., 0., 0., 0., 4., 10., 10., 10., 10.], 3, false)
        .expect("clamped knots");
    let points = [(0., 0.), (3., 4.), (6., -2.), (9., 3.), (12., 0.)]
        .map(|(x, y)| Vector2::new(x, y))
        .to_vec();
    let nurbs = golf_core::nurbs::NurbsCurve::new(knots, points, None).expect("valid cubic");
    Curve::Nurbs(NurbsCurve::new(nurbs).expect("finite cubic"))
}

#[test]
fn a_cubic_moved_is_approximated_within_the_tolerance_at_its_parameters() {
    let base = spline();
    let distance = -0.3;
    let offset = OffsetCurve::new(base.clone(), Isometry2::IDENTITY, Vector3::Z, distance)
        .expect("finite distance");
    let expected = |u: f64| {
        let t = base.tangent(Umm(u));
        base.point(Umm(u)) + Vector2::new(t.y, -t.x).normalize() * distance
    };
    for tolerance in [1e-2, 1e-4, 1e-6] {
        let (curve, isometry, start) = offset.as_curve(tolerance).expect("a smooth offset fits");
        assert!(matches!(curve, Curve::Nurbs(_)));
        let furthest = samples(0., base.span())
            .map(|u| (isometry * curve.point(Umm(u - start.0)) - expected(u)).length())
            .fold(0., f64::max);
        assert!(furthest <= tolerance, "{furthest} past {tolerance}");
    }
    assert_eq!(offset.breaks(0., 10.), vec![4.]);
    assert_eq!(offset.reversed().breaks(0., 10.), vec![6.]);
}

#[test]
fn reversing_trimming_and_moving_keep_the_points() {
    let offset =
        OffsetCurve::new(spline(), Isometry2::IDENTITY, Vector3::Z, 0.4).expect("finite distance");
    let trimmed = offset.trimmed(1., 7.).expect("an increasing range");
    let reversed = trimmed.reversed();
    let by = Isometry2::new(Vector2::new(3., -8.), 0.7);
    let moved = offset.transformed(by).expect("a rigid motion");
    for v in samples(1., 7.) {
        // The reversed curve's `v` is the base's `1 + 7 - v`, computed as it computes it.
        let u = 1. + 7. - v;
        let [p, d1, d2, d3] = trimmed
            .derivatives::<4>(Umm(u))
            .expect("a cubic has derivatives");
        let [q, e1, e2, e3] = reversed
            .derivatives::<4>(Umm(v))
            .expect("a cubic has derivatives");
        assert_eq!(p, q);
        assert_eq!([e1, e2, e3], [-d1, d2, -d3]);
        let point = moved.point(Umm(u)).expect("the cubic has a tangent");
        assert!((point - by * p).length() <= CLOSED_FORM);
    }
    assert!(matches!(
        offset.trimmed(3., 3.),
        Err(GeometryError::ParameterRange { .. })
    ));
}

#[test]
fn derivatives_match_differences_of_the_points() {
    /// Parameter step of the central differences, away from the cubic's knot.
    const STEP: f64 = 1e-4;
    /// What a central difference of that step leaves, by truncation and rounding, of curves of
    /// this size and curvature, relative to the derivative's length or one.
    const DIFFERENCE: f64 = 1e-5;
    let offset =
        OffsetCurve::new(spline(), Isometry2::IDENTITY, Vector3::Z, 0.4).expect("finite distance");
    let point = |u: f64| offset.point(Umm(u)).expect("the cubic has a tangent");
    for u in [0.5, 2., 3.5, 6., 9.] {
        let [_, d1, d2] = offset
            .derivatives::<3>(Umm(u))
            .expect("a cubic has derivatives");
        let first = (point(u + STEP) - point(u - STEP)) / (2. * STEP);
        assert!((first - d1).length() <= DIFFERENCE * d1.length().max(1.));
        let second = (point(u + STEP) - point(u) * 2. + point(u - STEP)) / (STEP * STEP);
        assert!((second - d2).length() <= DIFFERENCE * d2.length().max(1.));
    }
}

#[test]
fn a_line_in_space_moves_along_its_direction_crossed_with_the_normal() {
    let line = Line::new(4.).expect("positive length");
    let isometry =
        Isometry3::from_parts(Vector3::new(1e6, 2., 3.), Rotation3::from_rotation_z(0.5));
    let normal = Vector3::new(0., 1., 1.);
    let offset =
        OffsetCurve::<Vector3>::new(Curve::Line(line), isometry, normal, 2.).expect("finite");
    let direction = isometry.transform_vector(Vector3::X);
    let shift = direction.cross(normal.normalize()).normalize() * 2.;
    let (exact, placed) = offset.exact().expect("a line's offset is a line");
    assert!(matches!(exact, Curve::Line(_)));
    let size = rounding::of(1e6);
    for u in samples(0., 4.) {
        let expected = isometry.transform_point(Vector3::new(u, 0., 0.)) + shift;
        let point = offset.point(Umm(u)).expect("a line has a tangent");
        assert!((point - expected).length() <= size);
        assert!((placed * exact.point(Umm(u)) - expected).length() <= size);
    }
    let along = OffsetCurve::<Vector3>::new(Curve::Line(line), Isometry3::IDENTITY, Vector3::X, 1.)
        .expect("finite distance");
    assert!(along.point(Umm(1.)).is_none());
    assert!(along.exact().is_none());
}

#[test]
fn an_offset_of_an_offset_adds_the_distances_of_a_circle() {
    let inner = circle();
    let outer = OffsetCurve::of_offset(inner, Vector3::Z, -1.25).expect("finite distance");
    for u in samples(0., outer.range().1) {
        let angle = u / 2.;
        let expected = Vector2::new(1., -3.) + Vector2::new(angle.cos(), angle.sin()) * 1.25;
        let point = outer.point(Umm(u)).expect("a circle has a tangent");
        assert!((point - expected).length() <= CLOSED_FORM);
    }
}

#[test]
fn queries_on_curves_work_on_an_offset() {
    let offset =
        OffsetCurve::new(spline(), Isometry2::IDENTITY, Vector3::Z, 0.4).expect("finite distance");
    let u = 5.;
    let on = offset.point(Umm(u)).expect("the cubic has a tangent");
    let [_, tangent] = offset
        .derivatives::<2>(Umm(u))
        .expect("a cubic has derivatives");
    // A point off the curve along its normal there has its foot there.
    let away = on + Vector2::new(-tangent.y, tangent.x).normalize() * 0.05;
    let nearest = meet::nearest(&offset, (0., 10.), away);
    assert!((nearest.u - u).abs() <= 1e-6, "{} for {u}", nearest.u);
    assert!((nearest.distance - 0.05).abs() <= 1e-9);
}

#[test]
fn where_the_base_has_no_tangent_the_point_moves_along_its_second_derivative() {
    // A cubic Bézier curve over `[0, 1]` whose first two control points are one: its tangent is
    // zero at the start, and its second derivative there is `6 (P₂ - P₀)`; at the end of the range
    // the limit from inside is the opposite.
    let (p0, p2, p3) = (
        Vector2::new(1e6, 0.),
        Vector2::new(1e6 + 3., 4.),
        Vector2::new(1e6 + 6., 0.),
    );
    let nurbs = golf_core::nurbs::NurbsCurve::bezier(vec![p0, p0, p2, p3]).expect("valid cubic");
    let base = Curve::Nurbs(NurbsCurve::new(nurbs).expect("finite cubic"));
    let offset =
        OffsetCurve::new(base, Isometry2::IDENTITY, Vector3::Z, 0.5).expect("finite distance");
    let bent = p2 - p0;
    let right = Vector2::new(bent.y, -bent.x).normalize() * 0.5;
    let point = offset.point(Umm(0.)).expect("a second derivative");
    assert!((point - (p0 + right)).length() <= rounding::of(1e6));
    assert!(offset.derivatives::<2>(Umm(0.)).is_none());
    let ending = offset.trimmed(-1., 0.).expect("an increasing range");
    let point = ending.point(Umm(0.)).expect("a second derivative");
    assert!((point - (p0 - right)).length() <= rounding::of(1e6));
}

#[test]
fn a_normal_of_no_length_and_a_distance_not_finite_are_refused() {
    let line = || Curve::<Vector2>::Line(Line::new(1.).expect("positive length"));
    assert!(matches!(
        OffsetCurve::new(line(), Isometry2::IDENTITY, Vector3::X, 1.),
        Err(GeometryError::ZeroAxis)
    ));
    assert!(matches!(
        OffsetCurve::new(line(), Isometry2::IDENTITY, Vector3::Z, f64::NAN),
        Err(GeometryError::Coefficient)
    ));
}

#[test]
fn the_farthest_bound_covers_the_closed_form_and_every_sampled_point() {
    // Over half a turn of the circle moved to radius 2.5, the farthest point from the start is
    // the opposite one, 5 away.
    let offset = circle();
    let half = (0., 2. * std::f64::consts::PI);
    let start = offset.at(half.0);
    let bound = offset
        .farthest_bound(half, start)
        .expect("a circle's leaves");
    assert!(5. <= bound, "{bound}");
    let reversed = offset.reversed().trimmed(half.0, half.1).expect("a range");
    let back = reversed
        .farthest_bound(half, reversed.at(half.1))
        .expect("a circle's leaves");
    assert!(5. <= back, "{back}");
    // Every point of a moved ellipse over part of it is within the bound of its start.
    let ellipse = OffsetCurve::new(
        Curve::<Vector2>::Ellipse(Ellipse::full(5., 2.).expect("positive radii")),
        Isometry2::from_translation(Vector2::new(-1., 4.)),
        Vector3::Z,
        -1.5,
    )
    .expect("finite distance");
    let part = (0.5, 4.);
    let from = ellipse.at(part.0);
    let bound = ellipse
        .farthest_bound(part, from)
        .expect("an ellipse's leaves");
    let farthest = samples(part.0, part.1)
        .map(|u| ellipse.at(u).distance(from))
        .fold(0., f64::max);
    assert!(farthest <= bound, "{farthest} {bound}");
    assert_eq!(ellipse.farthest_bound((4., 0.5), from), None);
    let twice = OffsetCurve::of_offset(ellipse, Vector3::Z, 0.5).expect("an offset");
    assert_eq!(twice.farthest_bound(part, from), None);
}
