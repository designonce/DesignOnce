/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The pcurve part of the contract in src/geometry/CONTRACT.md.

use golf_core::geometry::Curve;
use golf_core::geometry::FitMethod;
use golf_core::geometry::FitOptions;
use golf_core::geometry::FitSampling;
use golf_core::geometry::Line;
use golf_core::geometry::Plane;
use golf_core::geometry::Polyline;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::fit_pcurve;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;

const METHODS: [FitMethod; 2] = [FitMethod::LeastSquares, FitMethod::Hermite];
const SAMPLING: [FitSampling; 2] = [FitSampling::Uniform, FitSampling::Marching];
const FIT_TOLERANCE: f64 = 1e-7;
const VALIDATION_STEPS: usize = 2048;

/// The plane `z = 0` with its parameter lines `u = const` bent along y: the point at `(u, v)` is
/// `(u, v + u^3, 0)`, or `(u, v + u / (u + 0.01), 0)` where `localised`, whose bend is mostly
/// near `u = 0`. A NURBS over `u` in `[0, 1]` and `v` in `[-2, 2]`, cubic in `u` and polynomial,
/// or quadratic and rational with weight `u + 0.01`; linear in `v`.
fn bent(localised: bool) -> Surface {
    // The Bernstein coefficients of the bend, and of the weight, over `u` in `[0, 1]`.
    let (u_knots, xs, bends, weights) = if localised {
        // `w = u + 0.01`, `w x = u^2 + 0.01 u` and `w (y - v) = u`.
        let weights = [0.01, 0.51, 1.01];
        (
            vec![0., 0., 0., 1., 1., 1.],
            vec![0., 0.005 / 0.51, 1.],
            vec![0., 0.5 / 0.51, 1. / 1.01],
            Some(weights),
        )
    } else {
        (
            vec![0., 0., 0., 0., 1., 1., 1., 1.],
            vec![0., 1. / 3., 2. / 3., 1.],
            vec![0., 0., 0., 1.],
            None,
        )
    };
    let degree = xs.len() - 1;
    let u = golf_core::nurbs::KnotVector::new(u_knots, degree, false).expect("valid knots");
    let v =
        golf_core::nurbs::KnotVector::new(vec![-2., -2., 2., 2.], 1, false).expect("valid knots");
    let points = xs
        .iter()
        .zip(&bends)
        .flat_map(|(&x, &bend)| [-2., 2.].map(|v| Point3::new(x, v + bend, 0.)))
        .collect();
    let weights = weights.map(|w| w.iter().flat_map(|&w| [w, w]).collect());
    let surface = golf_core::nurbs::SplineSurface::new(u, v, points, weights).expect("a valid net");
    Surface::Nurbs(golf_core::geometry::NurbsSurface::new(surface))
}

/// How far a point of [`bent`] may be from its formula by rounding.
const BENT_ROUNDING: f64 = 1e-14;

#[test]
fn the_bent_surfaces_follow_their_formulas() {
    for localised in [false, true] {
        let surface = bent(localised);
        for i in 0..=16 {
            for v in [-2., -0.5, 1.25, 2.] {
                let u = f64::from(i) / 16.;
                let bend = if localised { u / (u + 0.01) } else { u.powi(3) };
                let error =
                    (surface.point(UVmm::new(u, v)) - Point3::new(u, v + bend, 0.)).length();
                assert!(
                    error <= BENT_ROUNDING,
                    "localised={localised} at ({u}, {v}): {error}"
                );
            }
        }
    }
}

#[test]
fn both_fitters_and_samplers_follow_the_edge_parameter_between_samples() {
    let curve = Curve::Line(Line::new(1.).expect("positive length"));
    let edge = golf_core::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY);
    for localised in [false, true] {
        let surface = bent(localised);
        for method in METHODS {
            for sampling in SAMPLING {
                let options = FitOptions {
                    method,
                    sampling,
                    tolerance: FIT_TOLERANCE,
                    ..Default::default()
                };
                let fitted = fit_pcurve(&surface, &golf_spaces::Rigid::IDENTITY, edge, &options)
                    .unwrap_or_else(|error| {
                        panic!("{method:?}/{sampling:?}, localised={localised}: {error:?}")
                    });
                assert_eq!(fitted.method, Some(method));
                assert!(fitted.converged);
                for i in 0..=VALIDATION_STEPS {
                    let t = Umm(i as f64 / VALIDATION_STEPS as f64);
                    let error = (surface.point(fitted.point(t)) - edge.point(t)).length();
                    assert!(
                        error <= FIT_TOLERANCE,
                        "{method:?}/{sampling:?}, localised={localised}, t={t:?}: {error}"
                    );
                }
            }
        }
    }
}

#[test]
fn all_combinations_report_a_fit_that_exhausted_its_span_limit() {
    let surface = bent(true);
    let curve = Curve::Line(Line::new(1.).expect("positive length"));
    let edge = golf_core::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY);
    for method in METHODS {
        for sampling in SAMPLING {
            let options = FitOptions {
                method,
                sampling,
                tolerance: FIT_TOLERANCE,
                max_spans: 1,
                keep_best: false,
                ..Default::default()
            };
            let result = fit_pcurve(&surface, &golf_spaces::Rigid::IDENTITY, edge, &options);
            assert!(
                matches!(
                    result,
                    Err(golf_core::geometry::FitError::NotConverged { spans: 1, .. })
                ),
                "{method:?}/{sampling:?}: {result:?}"
            );
            let kept = fit_pcurve(
                &surface,
                &golf_spaces::Rigid::IDENTITY,
                edge,
                &FitOptions {
                    keep_best: true,
                    ..options
                },
            )
            .expect("the best finite fit is retained");
            assert!(!kept.converged);
            assert_eq!(kept.method, Some(method));
        }
    }
}

#[test]
fn input_uncertainty_preserves_a_cheap_exact_projection_and_reports_its_gap() {
    const UNCERTAINTY: f64 = 1e-3;
    const TARGET: f64 = 1e-4;
    const MIN_TARGET: f64 = 1e-9;
    let surface = Surface::Plane(Plane);
    let curve = Curve::Line(Line::new(1.).expect("positive length"));
    for gap in [0., 2. * UNCERTAINTY] {
        let placement = Isometry3::translation(0., 0., gap);
        let edge = golf_core::geometry::Placed::borrowing(
            &curve,
            golf_spaces::Rigid::new(placement).expect("finite placement"),
        );
        for (curve_tolerance, surface_tolerance, target) in [
            (UNCERTAINTY, UNCERTAINTY, TARGET),
            (UNCERTAINTY, 0., TARGET),
            (0., UNCERTAINTY, TARGET),
            (0., 0., MIN_TARGET),
        ] {
            let options = FitOptions {
                curve_tolerance,
                surface_tolerance,
                ..Default::default()
            };
            let fitted = fit_pcurve(&surface, &golf_spaces::Rigid::IDENTITY, edge, &options)
                .expect("a parallel line has an exact projected line");
            assert_eq!(options.target(), target);
            assert!(fitted.converged && fitted.target_met);
            assert_eq!(fitted.method, None);
            assert!(matches!(fitted.pcurve.curve(), Curve::Line(_)));
            assert_eq!(fitted.error, 0.);
            assert_eq!(fitted.gap, gap);
        }
    }
}

#[test]
fn a_large_gap_does_not_relax_the_fitting_target() {
    const GAP: f64 = 10.;
    let surface = bent(true);
    let curve = Curve::Line(Line::new(1.).expect("positive length"));
    let placement = Isometry3::translation(0., 0., GAP);
    let edge = golf_core::geometry::Placed::borrowing(
        &curve,
        golf_spaces::Rigid::new(placement).expect("finite placement"),
    );
    let options = FitOptions {
        tolerance: FIT_TOLERANCE,
        max_spans: 1,
        ..Default::default()
    };
    let result = fit_pcurve(&surface, &golf_spaces::Rigid::IDENTITY, edge, &options);
    assert!(
        matches!(
            result,
            Err(golf_core::geometry::FitError::NotConverged { .. })
        ),
        "{result:?}"
    );
    let kept = fit_pcurve(
        &surface,
        &golf_spaces::Rigid::IDENTITY,
        edge,
        &FitOptions {
            keep_best: true,
            ..options
        },
    )
    .expect("an unconverged fit can be retained explicitly");
    assert!(!kept.converged && !kept.target_met);
    assert_eq!(kept.gap, GAP);
}

#[test]
fn a_polyline_on_a_plane_has_an_exact_polyline_pcurve() {
    let points = vec![
        Point3::new(0., 0., 2.),
        Point3::new(3., 4., 2.),
        Point3::new(3., 10., 2.),
    ];
    let curve = Curve::Polyline(Polyline::new(points.clone()).expect("the points differ"));
    let edge = golf_core::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY);
    let plane = Surface::Plane(Plane);
    let fitted = fit_pcurve(
        &plane,
        &golf_spaces::Rigid::new(Isometry3::translation(0., 0., 2.)).expect("finite placement"),
        edge,
        &FitOptions::default(),
    )
    .expect("a polyline on a plane fits");
    assert!(matches!(fitted.pcurve.curve(), Curve::Polyline(_)));
    assert!(fitted.error <= 1e-12);
    // The fit's error is found at the points it was checked, so it is an estimate.
    let toleranced = fitted.toleranced(FitOptions::default().tolerance);
    assert!(!toleranced.error.is_proven());
    let pcurve = toleranced.value;
    let corner = pcurve.point(Umm(5.));
    assert!((corner.0 - golf_spaces::Point2::new(3., 4.)).length() <= 1e-12);
}

/// How far a pcurve along a limit of a surface's parameters may be from it by rounding.
const LIMIT_ROUNDING: f64 = 1e-12;

/// A domed NURBS patch over `[0, 1]²`, its side `u = 1` collapsed to one point where `collapsed`.
fn dome(collapsed: bool) -> Surface {
    let knots = || golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false);
    let points = (0..3)
        .flat_map(|i| {
            (0..3).map(move |j| match (collapsed, i) {
                (true, 2) => Point3::new(2., 1., 0.),
                _ => Point3::new(i as f64, j as f64, f64::from(u8::from(i == 1 && j == 1))),
            })
        })
        .collect();
    let surface = golf_core::nurbs::SplineSurface::new(
        knots().expect("valid knots"),
        knots().expect("valid knots"),
        points,
        None,
    )
    .expect("a valid net");
    Surface::Nurbs(golf_core::geometry::NurbsSurface::new(surface))
}

/// A cubic through `point` at steps of its parameter from 0 to 1, as an edge's curve.
fn edge_through(point: impl Fn(f64) -> Point3) -> (Curve, Isometry3) {
    const SPANS: usize = 32;
    let breaks = (0..=SPANS)
        .map(|i| i as f64 / SPANS as f64)
        .collect::<Vec<_>>();
    let points = (0..=SPANS * 8)
        .map(|i| {
            let t = i as f64 / (SPANS * 8) as f64;
            (t, point(t))
        })
        .collect::<Vec<_>>();
    let (curve, isometry) = golf_core::geometry::NurbsCurve::fit_and_standardised(&breaks, &points)
        .expect("enough points");
    (curve.into(), isometry)
}

/// The input uncertainty the edges of the tests of a surface's limits are given.
const UNCERTAINTY: f64 = 1e-3;

/// The edge's pcurve on `surface`, fitted with `options`.
fn fit_on(
    surface: &Surface,
    (curve, placed): &(Curve, Isometry3),
    options: &FitOptions,
) -> Result<golf_core::geometry::Fitted, golf_core::geometry::FitError> {
    let edge = golf_core::geometry::Placed::borrowing(
        curve,
        golf_spaces::Rigid::new(*placed).expect("finite placement"),
    );
    fit_pcurve(surface, &golf_spaces::Rigid::IDENTITY, edge, options)
}

fn fitted_on(surface: &Surface, edge: &(Curve, Isometry3)) -> golf_core::geometry::Fitted {
    let options = FitOptions {
        curve_tolerance: UNCERTAINTY,
        ..Default::default()
    };
    fit_on(surface, edge, &options).expect("the edge fits")
}

#[test]
fn an_edge_along_a_limit_of_the_surface_passing_outside_it_and_back_runs_along_the_limit() {
    const WANDER: f64 = 1e-4;
    let surface = dome(false);
    // Along `v = 1` at a rate that grows, by `WANDER` past the surface's edge and back inside it,
    // three times.
    let edge = edge_through(|t| {
        let uv = UVmm::new(t * t, 1.);
        let [_, dv] = surface.derivatives(uv);
        surface.point(uv)
            + dv.normalize() * WANDER * golf_spaces::real::sin(6. * core::f64::consts::PI * t)
    });
    let fitted = fitted_on(&surface, &edge);
    assert!(
        matches!(fitted.pcurve.curve(), Curve::Mapped(_)),
        "{:?}",
        fitted.pcurve
    );
    // Inside the surface, and nowhere near following the edge out and back.
    (0..=VALIDATION_STEPS).for_each(|i| {
        let t = edge.0.span() * i as f64 / VALIDATION_STEPS as f64;
        let v = fitted.point(Umm(t)).0.y;
        assert!(
            v <= 1. + LIMIT_ROUNDING && 1. - v <= WANDER / 1e3,
            "v {v} at {t}"
        );
    });
}

#[test]
fn an_edge_from_a_side_the_surface_collapses_to_passing_outside_it_and_back_runs_along_the_limit() {
    const WANDER: f64 = 1e-4;
    let surface = dome(true);
    // Along `v = 0` from the collapsed side `u = 1` at a rate that grows, by `WANDER` past the
    // surface's edge and back.
    let edge = edge_through(|t| {
        let uv = UVmm::new(1. - t * t, 0.);
        let [_, dv] = surface.derivatives(uv);
        let out = dv.try_normalize().unwrap_or(Vector3::ZERO);
        surface.point(uv) - out * WANDER * golf_spaces::real::sin(6. * core::f64::consts::PI * t)
    });
    let fitted = fitted_on(&surface, &edge);
    assert!(
        matches!(fitted.pcurve.curve(), Curve::Mapped(_)),
        "{:?}",
        fitted.pcurve
    );
    (0..=VALIDATION_STEPS).for_each(|i| {
        let t = edge.0.span() * i as f64 / VALIDATION_STEPS as f64;
        let v = fitted.point(Umm(t)).0.y;
        assert!(
            (-LIMIT_ROUNDING..=WANDER / 1e3).contains(&v),
            "v {v} at {t}"
        );
    });
}

#[test]
fn an_edge_from_or_to_a_side_the_surface_collapses_to_meets_it_where_it_runs_on_to_it() {
    const V: f64 = 0.3;
    let surface = dome(true);
    // From the side towards `u = 0.2`, and back.
    for (from, at_side) in [(true, 0.), (false, 1.)] {
        let along = |t: f64| match from {
            true => 1. - 0.8 * t,
            false => 0.2 + 0.8 * t,
        };
        let edge = edge_through(|t| surface.point(UVmm::new(along(t), V)));
        let fitted = fitted_on(&surface, &edge);
        let end = fitted.point(Umm(edge.0.span() * at_side)).0;
        assert!(
            (end - golf_spaces::Point2::new(1., V)).length() <= UNCERTAINTY,
            "{end:?}"
        );
    }
}

#[test]
fn an_edge_inside_a_limit_of_the_surface_that_never_reaches_it_is_not_taken_onto_it() {
    let surface = dome(false);
    // Between `NEAREST` and three times it inside `v = 1`, nearer it than the input uncertainty.
    const NEAREST: f64 = 5e-5;
    let edge = edge_through(|t| {
        let v = 1. - NEAREST * (2. + golf_spaces::real::sin(6. * core::f64::consts::PI * t));
        surface.point(UVmm::new(t * t, v))
    });
    let fitted = fitted_on(&surface, &edge);
    (0..=VALIDATION_STEPS).for_each(|i| {
        let t = edge.0.span() * i as f64 / VALIDATION_STEPS as f64;
        let v = fitted.point(Umm(t)).0.y;
        assert!(v <= 1. - NEAREST / 5., "v {v} at {t}");
    });
}

#[test]
fn with_no_input_uncertainty_a_pcurve_meets_the_tolerance_asked_for() {
    let surface = dome(false);
    let strict = FitOptions {
        tolerance: 1e-6,
        ..Default::default()
    };
    for wander in [1e-7, 5e-7, 1e-6, 2e-6] {
        let edge = edge_through(|t| {
            let uv = UVmm::new(t * t, 1.);
            let [_, dv] = surface.derivatives(uv);
            surface.point(uv)
                + dv.normalize() * wander * golf_spaces::real::sin(6. * core::f64::consts::PI * t)
        });
        if let Ok(fitted) = fit_on(&surface, &edge, &strict) {
            assert!(fitted.target_met, "{wander}: {fitted:?}");
        }
    }
}

#[test]
fn a_curve_meeting_a_twisted_patch_fits_to_its_nearest_points() {
    // The curve's first point is on the patch; the patch has a farther local nearest point to it.
    let knots = |lo: f64, hi: f64| {
        golf_core::nurbs::KnotVector::new(vec![lo, lo, hi, hi], 1, false).expect("linear knots")
    };
    let u = knots(-0.830_789_186_010_619_9, 1.470_208_703_329_347_4);
    let v = knots(-0.707_927_848_015_263_9, 0.656_369_161_846_147_1);
    let net = [
        [
            -0.28281977714161965,
            0.5213512702232341,
            0.03551585267307633,
        ],
        [0.7111444964779181, 0.5707014758386819, -0.2130430095567848],
        [0.1651176619973238, 0.08822553280538781, -0.28705595941247],
        [-0.2609008071017651, 0.8552747302638364, 0.402223421798368],
    ];
    let points = net.iter().map(|&p| Point3::from(p)).collect();
    let patch = golf_core::nurbs::SplineSurface::new(u, v, points, None).expect("a bilinear net");
    let surface = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(patch));
    let cpts = [
        [
            0.03790017391825125,
            0.5216075662291162,
            0.029272760980368996,
        ],
        [
            0.03353761362989106,
            0.3386442136200738,
            -0.09910981101328971,
        ],
        [
            0.0030972497350391006,
            0.4126763672929266,
            -0.06933902790942002,
        ],
        [
            0.18703434200347305,
            0.5378684131515901,
            -0.07209365954042987,
        ],
    ];
    let bezier = golf_core::nurbs::Spline::bezier(cpts.iter().map(|&p| Point3::from(p)).collect())
        .expect("a cubic");
    let curve = Curve::Nurbs(golf_core::geometry::NurbsCurve::new(bezier).expect("a valid curve"));
    let edge = golf_core::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY);
    let options = FitOptions {
        tolerance: 1e-6,
        ..FitOptions::default()
    };
    let fitted = fit_pcurve(&surface, &golf_spaces::Rigid::IDENTITY, edge, &options)
        .expect("the curve's nearest points run smoothly");
    assert!(fitted.target_met, "{fitted:?}");
}

#[test]
fn a_piece_whose_end_rounds_to_a_neighbour_of_its_start_and_length_is_cut() {
    // From 2^-26 to the span, the piece's start plus its length is a neighbour of the span.
    let (from, to) = (0.000000014901161138336505, 0.5773502691896258);
    assert_ne!(from + (to - from), to);
    let (line, isometry) = Line::between(
        &golf_spaces::Point2::ZERO,
        &golf_spaces::Point2::new(to, 0.),
    )
    .expect("the ends are apart");
    let pcurve = golf_core::geometry::Pcurve::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("the placement is rigid"),
    );
    let piece = pcurve
        .piece(from, to)
        .expect("the range is inside the line");
    assert_eq!(piece.domain().0, Umm(from));
    let end = piece.point(piece.domain().1).0;
    assert!(
        (end.x - to).abs() <= golf_spaces::rounding::of(to),
        "{end:?}"
    );
}
