/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Splines: the builder's parameters, knots and ends, build123d's spline in a
//! sketch, and the inputs that are refused.

use core::f64::consts::SQRT_2;

use golf_core::nurbs::NurbsCurve;
use golf_modelling_api::EndCondition;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Knots;
use golf_modelling_api::Path;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::Spacing;
use golf_modelling_api::SplineBuilder;
use golf_modelling_api::Vector2;
use golf_modelling_api::Vector3;

/// How far a spline's point may be from the polynomial it reproduces, by rounding.
const SPLINE_ROUNDING: f64 = 1e-12;
/// How far a spline's knots and control points may be from build123d's, by rounding in either.
const BUILD123D_ROUNDING: f64 = 1e-12;

fn cubic(t: f64) -> Vector3 {
    Vector3::new(t * t * t - t, 2. * t * t, 1. - t)
}

fn reproduces(curve: &NurbsCurve<Vector3>, polynomial: impl Fn(f64) -> Vector3, until: f64) {
    for i in 0..=12 {
        let t = until * i as f64 / 12.;
        let off = (curve.point(t) - polynomial(t)).length();
        assert!(off <= SPLINE_ROUNDING, "{off} at {t}");
    }
}

#[test]
fn spacings_place_the_parameters_from_zero() {
    let builder = SplineBuilder::new().points([
        Point2::new(0., 0.),
        Point2::new(3., 4.),
        Point2::new(3., 13.),
    ]);
    assert_eq!(builder.parameters(), Ok(vec![0., 5., 14.]));
    assert_eq!(
        builder.clone().spacing(Spacing::Uniform).parameters(),
        Ok(vec![0., 1., 2.])
    );
    let root_five = 5_f64.sqrt();
    assert_eq!(
        builder.spacing(Spacing::Centripetal).parameters(),
        Ok(vec![0., root_five, root_five + 3.])
    );
}

#[test]
fn knots_at_the_parameters_with_given_end_derivatives_reproduce_a_cubic() {
    let slope = |t: f64| Vector3::new(3. * t * t - 1., 4. * t, -1.);
    let parameters = [0., 0.5, 1.25, 2., 3.];
    let curve = parameters
        .iter()
        .fold(SplineBuilder::new(), |b, &t| b.point_at(cubic(t), t))
        .start(EndCondition::Derivative(slope(0.)))
        .end(EndCondition::Derivative(slope(3.)))
        .build()
        .expect("five points and two end derivatives");
    assert_eq!(
        curve.knots().knots(),
        &[0., 0., 0., 0., 0.5, 1.25, 2., 3., 3., 3., 3.]
    );
    reproduces(&curve, cubic, 3.);
}

#[test]
fn estimated_ends_follow_the_polynomial_through_the_nearest_points() {
    // Every four points in a row lie on the cubic, so the spline is the cubic.
    let curve = [0., 0.4, 1., 1.8, 2.5, 3.]
        .iter()
        .fold(SplineBuilder::new(), |b, &t| b.point_at(cubic(t), t))
        .start(EndCondition::Estimated)
        .end(EndCondition::Estimated)
        .build()
        .expect("six points and estimated ends");
    reproduces(&curve, cubic, 3.);
}

#[test]
fn averaged_knots_fit_as_few_points_as_the_degree_needs() {
    // Three points and no end derivatives make one quadratic piece: the parabola through them.
    let parabola = |t: f64| Vector3::new(t, t * (2. - t), 0.);
    let curve = SplineBuilder::new()
        .points([0., 1., 2.].map(parabola))
        .spacing(Spacing::Uniform)
        .degree(2)
        .knots(Knots::Averaged)
        .build()
        .expect("a parabola");
    assert_eq!(curve.knots().knots(), &[0., 0., 0., 2., 2., 2.]);
    reproduces(&curve, parabola, 2.);
}

#[test]
fn a_cubic_that_misses_an_interpolation_point_is_refused() {
    let parameters = [0., 0.3, 0.300001, 0.300002, 0.7, 1.];
    let builder = parameters.into_iter().enumerate().fold(
        SplineBuilder::new().knots(Knots::Averaged),
        |builder, (i, t)| builder.point_at(Point2::new(t, (i % 2) as f64), t),
    );
    let error = builder.build().expect_err("the cubic misses a point");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn a_chord_length_cubic_passes_through_its_points() {
    let p = Point2::new;
    let points = [p(0., 0.), p(3., 4.), p(3., 6.), p(7., 3.)];
    let curve = SplineBuilder::new()
        .points(points)
        .start(EndCondition::Estimated)
        .end(EndCondition::Estimated)
        .build()
        .expect("a chord-length cubic");
    for (t, point) in [0., 5., 7., 12.].into_iter().zip(points) {
        assert!(curve.point(t).distance(point) <= SPLINE_ROUNDING, "at {t}");
    }
}

#[test]
fn points_parameters_and_settings_that_fix_no_spline_are_refused() {
    let p = Point2::new;
    let three = [p(0., 0.), p(1., 0.), p(2., 1.)];
    let cases = [
        SplineBuilder::new().point(p(0., 0.)),
        SplineBuilder::new().points([p(0., 0.), p(1., 0.), p(1., 1e-7)]),
        SplineBuilder::new().points([p(0., 0.), p(f64::NAN, 0.)]),
        SplineBuilder::new()
            .point_at(p(0., 0.), 0.)
            .point(p(1., 0.)),
        SplineBuilder::new()
            .point_at(p(0., 0.), 1.)
            .point_at(p(1., 0.), 1.),
        SplineBuilder::new().points(three).degree(0),
        // A cubic with knots at the parameters needs a derivative at both ends.
        SplineBuilder::new()
            .points(three)
            .start(EndCondition::Estimated),
        SplineBuilder::new().points(three).knots(Knots::Averaged),
        SplineBuilder::new()
            .points(three)
            .degree(1)
            .knots(Knots::Averaged)
            .end(EndCondition::Derivative(p(f64::INFINITY, 0.))),
    ];
    for builder in cases {
        let error = builder.build().expect_err("no spline");
        assert_eq!(
            error.kind,
            ErrorKind::InvalidArgument,
            "{builder:?}: {error}"
        );
    }
}

/// Knots each repeated by its multiplicity, as build123d gives them.
fn repeated(knots: &[(f64, usize)]) -> Vec<f64> {
    knots
        .iter()
        .flat_map(|&(k, m)| std::iter::repeat_n(k, m))
        .collect()
}

fn is_build123ds(curve: &SketchCurve, knots: &[(f64, usize)], poles: &[[f64; 2]]) {
    let SketchCurve::Spline(curve) = curve else {
        panic!("{curve:?} is not a spline");
    };
    let expected = repeated(knots);
    assert_eq!(curve.knots().knots().len(), expected.len());
    for (k, e) in curve.knots().knots().iter().zip(&expected) {
        assert!(
            (k - e).abs() <= BUILD123D_ROUNDING,
            "knot {k}, expected {e}"
        );
    }
    assert_eq!(curve.control_points().len(), poles.len());
    for (p, e) in curve.control_points().zip(poles) {
        let e = Point2::new(e[0], e[1]);
        assert!(
            (p - e).length() <= BUILD123D_ROUNDING,
            "pole {p:?}, expected {e:?}"
        );
    }
}

#[test]
fn a_sketch_spline_is_build123ds() {
    let p = Point2::new;
    // build123d's `Spline((0, 0), (1, 1), (3, 2), (6, 0))`.
    is_build123ds(
        &SketchCurve::spline(&[p(0., 0.), p(1., 1.), p(3., 2.), p(6., 0.)], None).expect("a cubic"),
        &[
            (0., 4),
            (SQRT_2, 1),
            (3.6502815398728847, 1),
            (7.255832815336873, 4),
        ],
        &[
            [0., 0.],
            [0.278329899523572, 0.3471543073826849],
            [1.1595018087284052, 1.2411783571653663],
            [3.4260977243892956, 2.490005559004825],
            [5.262554582638938, 1.7598619728051617],
            [6., 0.],
        ],
    );
    // build123d's `Spline((0, 0), (1, 1), (3, 0), tangents=[(0.3, 0.4), (-6, 8)])`.
    is_build123ds(
        &SketchCurve::spline(
            &[p(0., 0.), p(1., 1.), p(3., 0.)],
            Some([Vector2::new(0.3, 0.4), Vector2::new(-6., 8.)]),
        )
        .expect("a cubic"),
        &[(0., 4), (SQRT_2, 1), (3.6502815398728847, 4)],
        &[
            [0., 0.],
            [0.3614031611621005, 0.4818708815494674],
            [0.6538535789891753, 2.0172394911798284],
            [3.691103191404517, -0.9214709218726898],
            [3., 0.],
        ],
    );
}

#[test]
fn a_spline_of_one_point_coincident_points_or_a_tangent_of_no_length_is_refused() {
    let p = Point3::new;
    let errors = [
        Path::spline(&[p(0., 0., 0.)], None).expect_err("one point"),
        Path::spline(&[p(0., 0., 0.), p(0., 0., 0.), p(1., 0., 0.)], None)
            .expect_err("a point twice"),
        Path::spline(
            &[p(0., 0., 0.), p(1., 0., 0.)],
            Some([Vector3::X, Vector3::ZERO]),
        )
        .expect_err("a tangent of no length"),
        SketchCurve::spline(&[Point2::ZERO], None).expect_err("one point"),
    ];
    for error in errors {
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

#[test]
fn a_path_from_a_builder_runs_along_its_spline_and_an_invalid_builder_is_refused() {
    let slope = |t: f64| Vector3::new(3. * t * t - 1., 4. * t, -1.);
    // The builder's spline is the cubic from t = 0 to 3.
    let path = Path::spline_from(
        &[0., 0.5, 1.25, 2., 3.]
            .iter()
            .fold(SplineBuilder::new(), |b, &t| b.point_at(cubic(t), t))
            .start(EndCondition::Derivative(slope(0.)))
            .end(EndCondition::Derivative(slope(3.))),
    )
    .expect("five points and two end derivatives");
    let found = [
        path.start().expect("a start"),
        path.end().expect("an end"),
        path.start_direction().expect("a direction"),
    ];
    let expected = [cubic(0.), cubic(3.), slope(0.).normalize()];
    for (found, expected) in found.into_iter().zip(expected) {
        assert!(
            (found - expected).length() <= SPLINE_ROUNDING,
            "{found:?}, expected {expected:?}"
        );
    }
    let error =
        Path::spline_from(&SplineBuilder::new().point(Vector3::ZERO)).expect_err("one point");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}
