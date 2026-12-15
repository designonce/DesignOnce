/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The curve parts of the contract in src/geometry/CONTRACT.md.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Ellipse;
use golf_core::geometry::FrameMode;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Polyline;
use golf_core::geometry::ProjectError;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Spiral;
use golf_core::geometry::Surface;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_core::nurbs::KnotVector;
use golf_spaces::Coords;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::MeshTolerance;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector1;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// Rounding from trigonometric evaluation over repeated turns and analytic derivatives.
const HELIX_ROUNDING: f64 = 1e-10;

/// The furthest the chords of `plan` stray from `curve`, sampled within each chord.
fn furthest_from_chords<V: Coords>(curve: &Curve<V>, plan: &[f64]) -> f64 {
    plan.windows(2)
        .flat_map(|w| {
            let (a, b) = (curve.point(Umm(w[0])), curve.point(Umm(w[1])));
            (1..16).map(move |k| {
                let s = k as f64 / 16.;
                let on_curve = curve.point(Umm(w[0] + (w[1] - w[0]) * s));
                let along = b - a;
                let t = ((on_curve - a).dot(along) / along.length_squared()).clamp(0., 1.);
                (a + along * t - on_curve).length()
            })
        })
        .fold(0., f64::max)
}

#[test]
fn a_circles_plan_is_its_closed_form() {
    // A whole circle of radius 10 at a chord of 0.01: each chord spans 2·acos(0.999) radians,
    // so the circle needs 71 of them.
    let circle = Curve::<Vector3>::Circle(Circle::full(10.).expect("the radius is positive"));
    let plan = circle.plan((Umm(0.), Umm(circle.span())), &MeshTolerance::new(0.01, 0.));
    assert_eq!(plan.value.len(), 72);
    assert!(plan.error.is_proven());
    assert!(plan.error.bound() <= 0.01);
}

#[test]
fn an_arc_on_the_flat_side_of_a_thin_ellipse_needs_few_points() {
    // Radii 10 and 0.5: the flat side curves by 0.005, its ends by 40. The arc is the 0.6 radians
    // about the middle of the flat side, at 5.25 (the mean radius) of `u` per radian.
    const HALF_ANGLE: f64 = 0.3;
    const PER_RADIAN: f64 = 5.25;
    let flat = Ellipse::new(
        10.,
        0.5,
        FRAC_PI_2 - HALF_ANGLE,
        2. * HALF_ANGLE * PER_RADIAN,
    )
    .expect("a valid arc");
    let curve = Curve::<Vector3>::Ellipse(flat);
    let tolerance = MeshTolerance::new(0.01, 15f64.to_radians());
    let plan = curve.plan((Umm(0.), Umm(curve.span())), &tolerance);
    assert_eq!(plan.value.len(), 5);
}

#[test]
fn a_thin_ellipse_s_plan_meets_its_tolerance_either_way_round() {
    let tolerance = MeshTolerance::new(0.01, 15f64.to_radians());
    for arc in [1., -1.] {
        let whole = Ellipse::new(10., 0.5, 0.3, arc * TAU * 5.25).expect("a valid arc");
        let curve = Curve::<Vector3>::Ellipse(whole);
        for range in [(0., curve.span()), (curve.span(), 0.), (3., 20.)] {
            let plan = curve.plan((Umm(range.0), Umm(range.1)), &tolerance);
            assert_eq!((plan.value[0], plan.value[plan.value.len() - 1]), range);
            assert!(
                plan.value
                    .windows(2)
                    .all(|w| (w[1] - w[0]) * (range.1 - range.0) > 0.)
            );
            assert!(plan.error.is_proven() && plan.error.bound() <= tolerance.chord);
            assert!(furthest_from_chords(&curve, &plan.value) <= plan.error.bound());
        }
    }
}

#[test]
fn a_line_needs_only_its_ends() {
    let line = Curve::<Vector3>::Line(Line::new(25.).expect("the length is positive"));
    let plan = line.plan((Umm(0.), Umm(25.)), &MeshTolerance::new(0.01, 0.1));
    assert_eq!(plan.value, vec![0., 25.]);
}

#[test]
fn a_plan_takes_at_most_its_most_steps_however_short_the_tolerance_asks() {
    let line = Curve::<Vector3>::Line(Line::new(25.).expect("the length is positive"));
    let tolerance = MeshTolerance {
        max_length: 1e-30,
        ..MeshTolerance::new(0.01, 0.)
    };
    let plan = line.plan((Umm(0.), Umm(25.)), &tolerance);
    assert_eq!(plan.value.len(), golf_core::geometry::MOST_STEPS + 1);
    assert_eq!(plan.value.last(), Some(&25.));
    // An ellipse's plan steps from point to point, at most as many steps, and its error holds the
    // longer chords' sag.
    let ellipse = Curve::<Vector3>::Ellipse(Ellipse::new(10., 0.5, 0.3, TAU).expect("an ellipse"));
    let range = (Umm(0.), Umm(ellipse.span()));
    let plan = ellipse.plan(range, &MeshTolerance::new(1e-30, 0.));
    assert!(plan.value.len() <= golf_core::geometry::MOST_STEPS + 1);
    assert_eq!(plan.value.last(), Some(&ellipse.span()));
    assert!(plan.error.bound() > 1e-30);
}

#[test]
fn a_polylines_plan_is_its_corners() {
    let polyline = Polyline::new(vec![
        Point2::new(0., 0.),
        Point2::new(3., 4.),
        Point2::new(3., 10.),
    ])
    .expect("the points differ");
    let curve = Curve::<Vector2>::Polyline(polyline);
    let plan = curve.plan((Umm(0.), Umm(11.)), &MeshTolerance::new(0.001, 0.01));
    assert_eq!(plan.value, vec![0., 5., 11.]);
    assert_eq!(curve.project(&Point2::new(3., 7.), None), Ok(Umm(8.)));
}

#[test]
fn a_nurbs_plan_meets_its_tolerance_where_it_says_it_is_proven() {
    let points = [
        (0., 0., 0.),
        (10., 30., 0.),
        (20., -10., 10.),
        (40., 20., 0.),
        (50., 0., 20.),
    ]
    .map(|(x, y, z)| Point3::new(x, y, z))
    .to_vec();
    let knots = KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false)
        .expect("clamped cubic knots");
    // Polynomial, then rational.
    for weights in [None, Some(vec![1., 2., 0.5, 3., 1.])] {
        let nurbs = golf_core::nurbs::Spline::new(knots.clone(), points.clone(), weights)
            .expect("five points for the knots");
        let (curve, _) = NurbsCurve::standardised(nurbs).expect("the curve has length");
        let curve = Curve::<Vector3>::Nurbs(curve);
        let tolerance = MeshTolerance::new(0.01, 0.);
        let plan = curve.plan((Umm(0.), Umm(curve.span())), &tolerance);
        assert!(plan.error.is_proven());
        assert!(plan.error.bound() <= tolerance.chord);
        assert!(furthest_from_chords(&curve, &plan.value) <= plan.error.bound());
    }
}

#[test]
fn a_mapped_curve_has_an_estimated_plan() {
    // The line along x from 0 to 4, its parameter mapped by the identity.
    let identity = golf_core::nurbs::Spline::new(
        KnotVector::new(vec![0., 0., 4., 4.], 1, false).expect("valid knots"),
        vec![Vector1::new(0.), Vector1::new(4.)],
        None,
    )
    .expect("two points");
    let line = Curve::<Vector3>::Line(Line::new(4.).expect("the length is positive"));
    let curve = Curve::Mapped(golf_core::geometry::Mapped::new(line, identity).expect("one deep"));
    assert_eq!(curve.point(Umm(2.)), Point3::new(2., 0., 0.));
    assert_eq!(curve.project(&Point3::new(3., 1., 0.), None), Ok(Umm(3.)));
    let plan = curve.plan((Umm(0.), Umm(4.)), &MeshTolerance::new(0.01, 0.));
    assert!(!plan.error.is_proven());
    assert_eq!(plan.value.first(), Some(&0.));
    assert_eq!(plan.value.last(), Some(&4.));
}

#[test]
fn a_conic_of_the_smallest_radius_is_smooth_with_no_continuities_to_report() {
    let tiny = f64::from_bits(1);
    let tolerance = golf_core::geometry::ContinuityTolerance {
        distance: 1e-9,
        angle: 1e-9,
        curvature: 1e-9,
    };
    for curve in [
        Curve::<Vector2>::Circle(Circle::full(tiny).expect("the radius is positive")),
        Curve::Ellipse(Ellipse::full(tiny, tiny).expect("the radii are positive")),
    ] {
        // Its sinusoid's coefficients do not survive the radius, but it has no breaks.
        assert_eq!(curve.sinusoid(), None, "{curve:?}");
        assert_eq!(curve.derivative_breaks(), Vec::new(), "{curve:?}");
        assert_eq!(
            curve.continuities(&tolerance),
            Some(Vec::new()),
            "{curve:?}"
        );
    }
}

#[test]
fn an_arc_flatter_than_a_tenth_of_its_tolerance_collapses_to_a_line() {
    // A 10 mm arc of a 1 km circle sags 1.25e-5 mm: under a tenth of 1e-3, but not of 1e-4.
    let arc = Curve::<Vector3>::Circle(Circle::new(1e6, 10.).expect("the arc is not zero"));
    let (line, placed, apart) = arc.collapsed(1e-3).expect("the arc is flat enough");
    let Curve::Line(l) = &line else {
        panic!("collapsed to {line:?}")
    };
    assert!((l.length() - 10.).abs() <= 1e-9);
    assert!(apart <= 1e-4);
    assert_eq!(placed * line.point(Umm(0.)), arc.point(Umm(0.)));
    assert!(arc.collapsed(1e-4).is_none());
}

/// How far a parameter projected back from its point may be from it by rounding.
const ROUND_TRIP_ROUNDING: f64 = 1e-12;

#[test]
fn a_point_of_an_arc_round_the_sharp_end_of_a_long_ellipse_projects_back_to_its_parameter() {
    // Nine times as long as it is wide, the arc runs over the end of its long axis, where the
    // distance from a point beside the arc curves down at the angles a search starts from.
    let ellipse = Curve::<Vector3>::Ellipse(
        golf_core::geometry::Ellipse::new(0.176, 1.564, -1.964, 0.51).expect("an arc"),
    );
    for k in 0..=32 {
        let u = ellipse.span() * f64::from(k) / 32.;
        let back = ellipse
            .project(&ellipse.point(Umm(u)), None)
            .expect("a point of the arc projects");
        assert!(
            (back.0 - u).abs() <= ROUND_TRIP_ROUNDING,
            "{u} came back as {}",
            back.0
        );
    }
}

#[test]
fn a_nearly_round_ellipse_collapses_to_a_circle() {
    let ellipse = Curve::<Vector3>::Ellipse(
        golf_core::geometry::Ellipse::full(5.000001, 5.).expect("the radii are positive"),
    );
    let (circle, placed, apart) = ellipse
        .collapsed(1e-4)
        .expect("the ellipse is round enough");
    let Curve::Circle(c) = &circle else {
        panic!("collapsed to {circle:?}")
    };
    // The distance recorded is at least the one measured densely, not the quarter of it that a
    // circle about the ellipse's centre would give.
    let centre = placed * Point3::ZERO;
    let measured = (0..=100_000)
        .map(|k| {
            let p = ellipse.point(Umm(ellipse.span() * f64::from(k) / 100_000.));
            ((p - centre).length() - c.radius()).abs()
        })
        .fold(0., f64::max);
    assert!(apart >= measured, "{apart} is under {measured}");
    assert!(measured > 1.9e-6, "the circle is {measured} off");
    assert!(apart <= 1e-5);
    assert!(ellipse.collapsed(1e-6).is_none());
}

#[test]
fn a_nurbs_is_recognised_within_a_tenth_of_the_tolerance_and_the_difference_is_kept() {
    // A quarter of the circle of radius 2, its middle control point lifted a little out of its
    // plane, so that no circle or ellipse is exactly it.
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("valid knots"),
        vec![
            Point3::new(2., 0., 0.),
            Point3::new(2., 2., 1e-5),
            Point3::new(0., 2., 0.),
        ],
        Some(vec![1., core::f64::consts::FRAC_1_SQRT_2, 1.]),
    )
    .expect("valid control points");
    let (curve, _, apart) = Curve::recognised(nurbs.clone(), 1e-3).expect("the curve has length");
    assert!(matches!(curve, Curve::Circle(_)), "{curve:?}");
    // Found at samples, so an estimate.
    assert!(!apart.is_proven());
    let apart = apart.bound();
    assert!(apart > 0. && apart <= 1e-4, "it is {apart} off");
    // With a tolerance whose tenth is under that difference, it is not that circle, and whatever
    // it is, it is within a tenth of the tolerance.
    let tighter = 9. * apart;
    let (curve, _, kept) = Curve::recognised(nurbs, tighter).expect("the curve has length");
    assert!(!matches!(curve, Curve::Circle(_)), "{curve:?}");
    assert!(kept.bound() <= tighter / 10., "it is {kept:?} off");
}

#[test]
fn a_curve_on_a_surface_plans_by_the_surfaces_speed_and_is_proven_only_where_that_is() {
    // A helix as a line on a cylinder of radius 3: once round and 5 up.
    let cylinder = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Cylinder(
            golf_core::geometry::Cylinder::new(3.).expect("the radius is positive"),
        ),
        golf_spaces::Rigid::IDENTITY,
    ));
    let rise = Point2::new(core::f64::consts::TAU * 3., 5.);
    let (line, isometry) = Line::between(&Point2::ZERO, &rise).expect("the ends are apart");
    let pcurve = golf_core::geometry::Pcurve::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
    );
    let span = rise.length();
    let helix =
        golf_core::geometry::SpaceCurve::on_surface(cylinder, pcurve.clone()).expect("shallow");
    let tolerance = MeshTolerance::new(0.01, 0.);
    let plan = helix.plan((Umm(0.), Umm(span)), &tolerance);
    assert!(plan.error.is_proven());
    // Its chords in space are within the bound.
    let helix = &helix;
    let furthest = plan
        .value
        .windows(2)
        .flat_map(|w| {
            let (a, b) = (helix.point(Umm(w[0])), helix.point(Umm(w[1])));
            (1..16).map(move |k| {
                let s = f64::from(k) / 16.;
                let on = helix.point(Umm(w[0] + (w[1] - w[0]) * s));
                let t = ((on - a).dot(b - a) / (b - a).length_squared()).clamp(0., 1.);
                (a + (b - a) * t - on).length()
            })
        })
        .fold(0., f64::max);
    assert!(
        furthest <= plan.error.bound(),
        "{furthest} is past {}",
        plan.error.bound()
    );
    // On a loft, whose speed is only sampled, the same pcurve's plan is an estimate.
    let circle = |z: f64, r: f64| {
        let c = Circle::full(r).expect("the radius is positive");
        golf_core::geometry::LoftSection {
            curve: Curve::Circle(c),
            isometry: golf_spaces::Rigid::new(golf_spaces::Isometry3::translation(0., 0., z))
                .expect("finite section placement"),
            range: (0., Curve::<Vector3>::Circle(c).span()),
        }
    };
    let loft = golf_core::geometry::Loft::new(
        vec![circle(0., 3.), circle(5., 4.)],
        vec![0., 5.],
        core::f64::consts::TAU * 3.,
        true,
        None,
    )
    .expect("the sections are apart");
    let lofted = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Loft(Box::new(loft)),
        golf_spaces::Rigid::IDENTITY,
    ));
    let on_loft = golf_core::geometry::SpaceCurve::on_surface(lofted, pcurve).expect("shallow");
    assert!(
        !on_loft
            .plan((Umm(0.), Umm(span)), &tolerance)
            .error
            .is_proven()
    );
}

#[test]
fn a_curve_on_a_sweep_is_planned_finely_only_where_its_frame_turns_fast() {
    /// Steps of the turn, each small enough for the frame's pieces to be bounded.
    const STEPS: u32 = 9;
    /// How much of the path's parameter the frame takes to turn a quarter turn.
    const TURN: f64 = 0.02;
    // A ribbon 2 wide carried along a straight path 10 long, its frame turning a quarter turn
    // from the path's middle, and the curve along its side `x = -1`.
    let path = Placed::new(
        Curve::Nurbs(
            NurbsCurve::new(
                golf_core::nurbs::Spline::bezier(
                    (0..4)
                        .map(|i| Point3::new(0., 0., 10. * f64::from(i) / 3.))
                        .collect(),
                )
                .expect("a straight cubic"),
            )
            .expect("zero start parameter"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    let x = |k: u32| {
        let (sin, cos) = golf_spaces::real::sin_cos(FRAC_PI_2 * f64::from(k) / f64::from(STEPS));
        Vector3::new(cos, sin, 0.)
    };
    let samples = std::iter::once((Umm(0.), x(0)))
        .chain((0..=STEPS).map(|k| (Umm(0.5 + TURN * f64::from(k) / f64::from(STEPS)), x(k))))
        .chain(std::iter::once((Umm(1.), x(STEPS))))
        .collect::<Vec<_>>();
    let frame =
        golf_core::geometry::HermiteFrame::new(path, &samples).expect("each piece turns little");
    let profile = Pcurve::new(
        Curve::Line(Line::new(2.).expect("a positive length")),
        golf_spaces::Rigid::new(Isometry2::translation(-1., 0.)).expect("a finite placement"),
    );
    let sweep = golf_core::geometry::Sweep::new(
        profile,
        Arc::new(SweepFrame::interpolated(frame)),
        [Umm(0.), Umm(1.)],
    )
    .expect("the ribbon is regular");
    let ribbon = Arc::new(Placed::new(
        Surface::Sweep(Box::new(sweep)),
        golf_spaces::Rigid::IDENTITY,
    ));
    let (line, isometry) =
        Line::between(&Point2::ZERO, &Point2::new(0., 1.)).expect("the ends are apart");
    let pcurve = Pcurve::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("a finite placement"),
    );
    let side = SpaceCurve::on_surface(ribbon, pcurve).expect("shallow");
    let tolerance = MeshTolerance::new(0.01, 0.2);
    let plan = side.plan((Umm(0.), Umm(1.)), &tolerance);
    assert!(plan.error.bound() <= tolerance.chord, "{:?}", plan.error);
    // Away from the turn the ribbon is flat, and the plan takes few points there.
    let away = plan
        .value
        .iter()
        .filter(|&&u| !(0.4..=0.6).contains(&u))
        .count();
    assert_eq!((plan.value.len(), away), (3396, 6));
}

#[test]
fn a_curve_on_a_surface_plans_within_the_chord_tolerance() {
    // Circles in the parameters of a cylinder of radius 1, where both the pcurve's chords and the
    // surface's bend between them take part of the tolerance.
    let cylinder = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Cylinder(
            golf_core::geometry::Cylinder::new(1.).expect("the radius is positive"),
        ),
        golf_spaces::Rigid::IDENTITY,
    ));
    for (radius, chord) in [(0.5, 0.01), (0.3, 0.001)] {
        let circle = Circle::full(radius).expect("the radius is positive");
        let pcurve = golf_core::geometry::Pcurve::new(
            Curve::Circle(circle),
            golf_spaces::Rigid::new(golf_spaces::Isometry2::translation(2., 1.))
                .expect("finite pcurve placement"),
        );
        let span = pcurve.span();
        let on =
            golf_core::geometry::SpaceCurve::on_surface(cylinder.clone(), pcurve).expect("shallow");
        let plan = on.plan((Umm(0.), Umm(span)), &MeshTolerance::new(chord, 0.));
        assert!(
            plan.error.bound() <= chord,
            "{} is past {chord}",
            plan.error.bound()
        );
        let on = &on;
        let furthest = plan
            .value
            .windows(2)
            .flat_map(|w| {
                let (a, b) = (on.point(Umm(w[0])), on.point(Umm(w[1])));
                (1..16).map(move |k| {
                    let s = f64::from(k) / 16.;
                    let at = on.point(Umm(w[0] + (w[1] - w[0]) * s));
                    let t = ((at - a).dot(b - a) / (b - a).length_squared()).clamp(0., 1.);
                    (a + (b - a) * t - at).length()
                })
            })
            .fold(0., f64::max);
        assert!(
            furthest <= plan.error.bound(),
            "{furthest} is past {}",
            plan.error.bound()
        );
    }
}

#[test]
fn a_curve_mapped_past_the_depth_limit_is_refused_and_placing_one_keeps_its_depth() {
    let identity = |span: f64| {
        golf_core::nurbs::Spline::new(
            KnotVector::new(vec![0., 0., span, span], 1, false).expect("valid knots"),
            vec![Vector1::new(0.), Vector1::new(span)],
            None,
        )
        .expect("two points")
    };
    let mut curve = Curve::<Vector3>::Line(Line::new(2.).expect("the length is positive"));
    for depth in 1..=golf_core::geometry::MAX_DEPTH {
        curve = Curve::Mapped(
            golf_core::geometry::Mapped::new(curve, identity(2.)).expect("under the limit"),
        );
        assert_eq!(golf_core::geometry::Depth::depth(&curve), depth);
    }
    assert_eq!(
        golf_core::geometry::Mapped::new(curve.clone(), identity(2.)).map(|_| ()),
        Err(golf_core::geometry::GeometryError::Depth(
            golf_core::geometry::MAX_DEPTH + 1
        ))
    );
    let placed = golf_core::geometry::Placed::new(curve, golf_spaces::Rigid::IDENTITY);
    assert_eq!(placed.depth(), golf_core::geometry::MAX_DEPTH);
}

#[test]
fn an_ellipse_and_a_sinusoid_plan_within_the_tolerance_by_proven_bounds() {
    let ellipse = Curve::<Vector3>::Ellipse(
        golf_core::geometry::Ellipse::full(5., 2.).expect("the radii differ"),
    );
    // A helix-like wave along x.
    let sinusoid = Curve::<Vector3>::Sinusoid(
        golf_core::geometry::Sinusoid::new(Vector3::X, Vector3::Y * 2., Vector3::Z * 2., 1.5, 20.)
            .expect("the coefficients are valid"),
    );
    let tolerance = MeshTolerance::new(0.01, 0.);
    for curve in [ellipse, sinusoid] {
        let plan = curve.plan((Umm(0.), Umm(curve.span())), &tolerance);
        assert!(plan.error.is_proven(), "{curve:?}");
        assert!(plan.error.bound() <= tolerance.chord, "{curve:?}");
        assert!(
            furthest_from_chords(&curve, &plan.value) <= plan.error.bound(),
            "{curve:?}"
        );
    }
}

#[test]
fn rational_curve_derivatives_continue_above_the_polynomial_degree() {
    // C(t) = (t / (1 + t), 0), with alternating derivatives n! / (1 + t)^(n + 1).
    const ROUNDING: f64 = 1e-12;
    let curve: Curve<Vector2> = NurbsCurve::new(
        golf_core::nurbs::Spline::new(
            KnotVector::bezier(1).expect("linear knots"),
            vec![Point2::ZERO, Point2::new(0.5, 0.)],
            Some(vec![1., 2.]),
        )
        .expect("positive rational weights"),
    )
    .expect("valid domain")
    .into();
    let t: f64 = 0.5;
    let expected = [
        t / (1. + t),
        1. / (1. + t).powi(2),
        -2. / (1. + t).powi(3),
        6. / (1. + t).powi(4),
        -24. / (1. + t).powi(5),
    ];
    let derivatives = curve
        .derivatives::<5>(Umm(t))
        .expect("NURBS derivatives are supported");
    for (actual, expected) in derivatives.into_iter().zip(expected) {
        assert!((actual - Point2::new(expected, 0.)).length() <= ROUNDING);
    }
}

#[test]
fn repeated_knots_report_continuity_and_select_the_right_derivative() {
    let knots = KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 2., 2., 2., 2.], 3, false)
        .expect("two cubic spans");
    let points = (0..7)
        .map(|i| Point2::new(i as f64, if i < 4 { 0. } else { (i - 3) as f64 }))
        .collect();
    let curve: Curve<Vector2> = NurbsCurve::new(
        golf_core::nurbs::Spline::new(knots, points, None).expect("seven control points"),
    )
    .expect("valid curve")
    .into();
    assert_eq!(curve.derivative_breaks(), vec![(Umm(1.), 0)]);
    assert_eq!(
        curve.derivatives::<2>(Umm(1.)),
        Some([Point2::new(3., 0.), Point2::new(3., 3.)])
    );
    assert_eq!(
        curve.derivatives::<2>(Umm(2.)),
        Some([Point2::new(6., 3.), Point2::new(3., 3.)])
    );
}

#[test]
fn a_mapped_curve_keeps_the_order_of_its_shape_s_breaks() {
    // A quadratic with a simple knot at 1, of continuity order 1 there, under the identity map.
    let knots =
        KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("two quadratic spans");
    let points = vec![
        Point2::new(0., 0.),
        Point2::new(1., 1.),
        Point2::new(2., 0.),
        Point2::new(3., 1.),
    ];
    let shape: Curve<Vector2> = NurbsCurve::new(
        golf_core::nurbs::Spline::new(knots, points, None).expect("four control points"),
    )
    .expect("valid curve")
    .into();
    assert_eq!(shape.derivative_breaks(), vec![(Umm(1.), 1)]);
    let identity = golf_core::nurbs::Spline::new(
        KnotVector::new(vec![0., 0., 2., 2.], 1, false).expect("one linear span"),
        vec![Vector1::new(0.), Vector1::new(2.)],
        None,
    )
    .expect("two points");
    let curve = Curve::Mapped(golf_core::geometry::Mapped::new(shape, identity).expect("one deep"));
    assert_eq!(curve.derivative_breaks(), vec![(Umm(1.), 1)]);
}

#[test]
fn a_shape_jump_at_a_map_piece_boundary_keeps_its_order() {
    // A line from 0 to 1, then one from 2 to 3: a jump at the double knot 1, of order -1.
    let knots = KnotVector::new(vec![0., 0., 1., 1., 2., 2.], 1, false).expect("two linear spans");
    let points = vec![
        Point2::new(0., 0.),
        Point2::new(1., 0.),
        Point2::new(2., 0.),
        Point2::new(3., 0.),
    ];
    let shape: Curve<Vector2> = NurbsCurve::new(
        golf_core::nurbs::Spline::new(knots, points, None).expect("four control points"),
    )
    .expect("valid curve")
    .into();
    assert_eq!(shape.derivative_breaks(), vec![(Umm(1.), -1)]);
    // The identity in two pieces, with a break of order 0 at 1, where the shape jumps.
    let piece = golf_core::geometry::Piece {
        offset: 0.,
        a: 1.,
        b: 0.,
        c: 0.,
    };
    let identity = golf_core::geometry::Turning::new(0., vec![0., 1., 2.], vec![piece, piece])
        .expect("two pieces");
    let curve =
        Curve::Mapped(golf_core::geometry::Mapped::turning(shape, identity).expect("one deep"));
    assert_eq!(curve.derivative_breaks(), vec![(Umm(1.), -1)]);
}

#[test]
fn a_shape_break_a_decreasing_map_reaches_only_at_its_start_is_not_inside() {
    // An L with its corner at 1, under s = 1 - u: only the first leg, the corner at u = 0.
    let shape = Curve::<Vector2>::Polyline(
        Polyline::new(vec![
            Point2::new(0., 0.),
            Point2::new(1., 0.),
            Point2::new(1., 1.),
        ])
        .expect("the points differ"),
    );
    assert_eq!(shape.derivative_breaks(), vec![(Umm(1.), 0)]);
    let backwards = golf_core::nurbs::Spline::bezier(vec![Vector1::new(1.), Vector1::new(0.)])
        .expect("a linear map");
    let curve =
        Curve::Mapped(golf_core::geometry::Mapped::new(shape, backwards).expect("one deep"));
    assert_eq!(curve.derivative_breaks(), Vec::new());
}

#[test]
fn a_helix_preserves_pitch_handedness_and_arc_length_parameters() {
    use std::f64::consts::TAU;

    let radius: f64 = 3.;
    let pitch: f64 = 2.;
    let per_turn = golf_spaces::real::hypot(TAU * radius, pitch);
    for turns in [-20., 20.] {
        let helix = Sinusoid::helix(radius, pitch, turns).expect("finite helix parameters");
        assert!((helix.span() - turns.abs() * per_turn).abs() <= HELIX_ROUNDING);
        for i in 0..=80 {
            let revolutions = i as f64 / 4.;
            let t = Umm(revolutions * per_turn);
            let angle = turns.signum() * TAU * revolutions;
            let expected = Point3::new(
                radius * golf_spaces::real::cos(angle),
                radius * golf_spaces::real::sin(angle),
                pitch * revolutions,
            );
            let [point, first, second, third, fourth] = helix.derivatives::<5>(t);
            assert!((point - expected).length() <= HELIX_ROUNDING);
            assert!((first.length() - 1.).abs() <= HELIX_ROUNDING);
            let w2 = helix.omega().powi(2);
            let radial = Point3::new(expected.x, expected.y, 0.);
            assert!((second + radial * w2).length() <= HELIX_ROUNDING);
            assert!((third + Point3::new(first.x, first.y, 0.) * w2).length() <= HELIX_ROUNDING);
            assert!((fourth - radial * w2 * w2).length() <= HELIX_ROUNDING);
            let projected = Curve::from(helix)
                .project(&point, Some(t))
                .expect("point lies on helix");
            assert!((projected.0 - t.0).abs() <= HELIX_ROUNDING);
        }
    }
}

#[test]
fn a_curve_built_on_a_plane_is_a_free_curve_with_the_same_parameters() {
    const LIFT_ROUNDING: f64 = 1e-12;
    let arch = Curve::Nurbs(
        NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                KnotVector::bezier(2).expect("quadratic knots"),
                vec![Point2::ZERO, Point2::new(1., 2.), Point2::new(3., 0.)],
                Some(vec![1., 0.5, 1.]),
            )
            .expect("positive weights"),
        )
        .expect("a valid domain"),
    );
    let wave = Curve::Sinusoid(
        Sinusoid::new(Vector2::X, Vector2::Y, Vector2::ZERO, 1., 3.).expect("a finite sinusoid"),
    );
    let zigzag = Curve::Polyline(
        Polyline::new(vec![Point2::ZERO, Point2::new(1., 1.), Point2::new(2., 0.)])
            .expect("three points"),
    );
    // A cubic map of `u` over `span`, from `from` to `to`.
    let map = |span: f64, from: f64, to: f64| {
        golf_core::nurbs::Spline::new(
            KnotVector::new(vec![0., 0., 0., 0., span, span, span, span], 3, false)
                .expect("clamped cubic knots"),
            [from, from + 0.2 * (to - from), from + 0.9 * (to - from), to]
                .map(Vector1::new)
                .to_vec(),
            None,
        )
        .expect("four values")
    };
    let line = Line::new(3.).expect("a length");
    let slowed = Curve::Mapped(
        golf_core::geometry::Mapped::new(Curve::Line(line), map(3., 0., 3.))
            .expect("under the limit"),
    );
    let mapped = Curve::Coordinates(
        golf_core::geometry::Coordinates::new(vec![
            golf_core::geometry::Map::nurbs(map(2., 0., 1.5)).expect("starts at zero"),
            golf_core::geometry::Map::nurbs(map(2., 1., -0.5)).expect("starts at zero"),
        ])
        .expect("the maps span the same"),
    );
    let plane = Arc::new(Placed::new(
        Surface::Plane(golf_core::geometry::Plane),
        golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::new(1., 2., 3.),
            golf_spaces::Rotation3::from_rotation_x(0.4),
        ))
        .expect("finite placement"),
    ));
    for curve in [arch, wave, zigzag, slowed, mapped] {
        let pcurve = Pcurve::new(
            curve,
            golf_spaces::Rigid::new(Isometry2::from_parts(
                Vector2::new(0.5, -1.),
                golf_spaces::Rotation2::from_angle(0.3),
            ))
            .expect("finite pcurve placement"),
        );
        let span = pcurve.span();
        let on_plane =
            SpaceCurve::on_surface(plane.clone(), pcurve).expect("the pcurve is on the plane");
        let (free, isometry) = on_plane.as_free().expect("a curve on a plane is free");
        for i in 0..=10 {
            let u = Umm(span * i as f64 / 10.);
            assert!((isometry * free.point(u) - on_plane.point(u)).length() <= LIFT_ROUNDING);
        }
    }
}

#[test]
fn a_straight_pcurve_on_a_loft_at_a_section_or_from_end_to_end_is_a_curve_of_its_own() {
    use golf_core::geometry::meet::Track;
    // Rounding in evaluating the loft both ways.
    const ROUNDING: f64 = 1e-12;
    // A quarter arc of radius 4 to a slanting line above it, placed away from the origin.
    let arc = Circle::new(4., core::f64::consts::FRAC_PI_2).expect("a quarter arc is valid");
    let length = Curve::<Vector3>::Circle(arc).span();
    let (line, along) = Line::between(&Point3::new(3., -3., 10.), &Point3::new(3., 3., 12.))
        .expect("the ends are apart");
    let loft = golf_core::geometry::Loft::new(
        vec![
            golf_core::geometry::LoftSection {
                curve: Curve::Circle(arc),
                isometry: golf_spaces::Rigid::new(Isometry3::from_parts(
                    Vector3::new(1., 2., 0.),
                    Rotation3::IDENTITY,
                ))
                .expect("finite section placement"),
                range: (0., length),
            },
            golf_core::geometry::LoftSection {
                curve: Curve::Line(line),
                isometry: golf_spaces::Rigid::new(along).expect("finite section placement"),
                range: (0., line.length()),
            },
        ],
        vec![0., 10.],
        length,
        false,
        None,
    )
    .expect("the sections are apart");
    let surface = Arc::new(Placed::new(
        Surface::Loft(Box::new(loft)),
        golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::new(-1., 0., 2.),
            Rotation3::from_rotation_x(0.4),
        ))
        .expect("finite placement"),
    ));
    let straight = |from: Point2, to: Point2| {
        let (line, isometry) = Line::between(&from, &to).expect("the ends are apart");
        Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        )
    };
    // Down the loft; and along the arc at one and a half times its rate, by a map of degree one.
    let down = straight(
        Point2::new(0.4 * length, 10.),
        Point2::new(0.4 * length, 0.),
    );
    let (unit, isometry) =
        Line::between(&Point2::new(0.5, 0.), &Point2::new(5.5, 0.)).expect("the ends are apart");
    let rate = golf_core::nurbs::Spline::new(
        KnotVector::new(vec![0., 0., 2., 2.], 1, false).expect("linear knots"),
        vec![Vector1::new(0.), Vector1::new(3.)],
        None,
    )
    .expect("two values");
    let along_arc = Pcurve::new(
        Curve::Mapped(golf_core::geometry::Mapped::new(Curve::Line(unit), rate).expect("shallow")),
        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
    );
    for (pcurve, nurbs) in [(down, true), (along_arc, false)] {
        let span = pcurve.span();
        let raised = golf_core::geometry::meet::Raised {
            surface: &surface,
            pcurve: &pcurve,
        };
        let (free, placed) = raised.as_free().expect("the pcurve is straight");
        let on_loft = SpaceCurve::on_surface(surface.clone(), pcurve.clone()).expect("shallow");
        assert_eq!(matches!(on_loft.curve(), Some((Curve::Nurbs(_), _))), nurbs);
        assert_eq!(on_loft.sinusoid().is_some(), !nurbs);
        for i in -1..=11 {
            let u = span * i as f64 / 10.;
            let p = surface.isometry * surface.geometry.point(pcurve.point(Umm(u)));
            if (0..=10).contains(&i) {
                assert!((placed * free.point(Umm(u)) - p).length() <= ROUNDING);
            }
            assert!((on_loft.point(Umm(u)) - p).length() <= ROUNDING);
            assert!((on_loft.tangent(Umm(u)) - raised.along(u)).length() <= ROUNDING);
        }
        let (own, isometry) = on_loft.as_free().expect("the loft curve is cached");
        for i in 0..=10 {
            let u = Umm(span * i as f64 / 10.);
            assert!((isometry * own.point(u) - on_loft.point(u)).length() <= ROUNDING);
            assert!(
                (isometry.rotation() * own.tangent(u) - on_loft.tangent(u)).length() <= ROUNDING
            );
        }
    }
    // A pcurve leaning across the loft is not one.
    let leaning = straight(Point2::new(1., 0.), Point2::new(2., 10.));
    let raised = golf_core::geometry::meet::Raised {
        surface: &surface,
        pcurve: &leaning,
    };
    assert!(raised.as_free().is_none());
}

#[test]
fn a_straight_pcurve_along_a_nurbs_surface_is_the_surface_curve_there() {
    /// How near the free curve's points are to the surface's, from rounding in evaluation.
    const ROUNDING: f64 = 1e-12;
    // A line from (3, 0, 0) to (3, 4, 2) turned a quarter about z: a rational patch, its u along
    // the line and its v round the turn.
    let weight = golf_spaces::real::cos(core::f64::consts::FRAC_PI_4);
    let turned = |p: Point3| {
        [
            p,
            Point3::new(p.x - p.y, p.x + p.y, p.z),
            Point3::new(-p.y, p.x, p.z),
        ]
    };
    let points = [Point3::new(3., 0., 0.), Point3::new(3., 4., 2.)]
        .into_iter()
        .flat_map(turned)
        .collect::<Vec<_>>();
    let nurbs = golf_core::nurbs::SplineSurface::new(
        KnotVector::bezier(1).expect("linear knots"),
        KnotVector::bezier(2).expect("quadratic knots"),
        points,
        Some(vec![1., weight, 1., 1., weight, 1.]),
    )
    .expect("a valid net");
    let surface = Arc::new(Placed::new(
        Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs)),
        golf_spaces::Rigid::new(Isometry3::from_translation(Vector3::new(1., -2., 0.5)))
            .expect("finite placement"),
    ));
    let straight = |from: Point2, to: Point2| {
        let (line, isometry) = Line::between(&from, &to).expect("the ends are apart");
        Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        )
    };
    // Along u at v = 0.3, and back along v at u = 0.6 over part of its range.
    for pcurve in [
        straight(Point2::new(0., 0.3), Point2::new(1., 0.3)),
        straight(Point2::new(0.6, 0.9), Point2::new(0.6, 0.2)),
    ] {
        let raised = golf_core::geometry::meet::Raised {
            surface: &surface,
            pcurve: &pcurve,
        };
        let (free, placed) = raised.as_free().expect("the pcurve runs along a parameter");
        let span = pcurve.span();
        for i in 0..=10 {
            let u = span * i as f64 / 10.;
            let p = surface.isometry * surface.geometry.point(pcurve.point(Umm(u)));
            assert!((placed * free.point(Umm(u)) - p).length() <= ROUNDING);
        }
    }
    let leaning = straight(Point2::new(0., 0.), Point2::new(1., 1.));
    let raised = golf_core::geometry::meet::Raised {
        surface: &surface,
        pcurve: &leaning,
    };
    assert!(raised.as_free().is_none());
}

#[test]
fn a_hermite_frame_takes_samples_from_end_to_end_in_order_and_at_each_knot() {
    // A cubic of two spans in the XY plane, its knot at 1, or a double knot there where its
    // curvature may jump; its control points' x at their knots' averages, so that x runs evenly.
    let path = |knots: Vec<f64>, points: Vec<Point3>| {
        let nurbs = golf_core::nurbs::Spline::new(
            KnotVector::new(knots, 3, false).expect("clamped cubic knots"),
            points,
            None,
        )
        .expect("a cubic");
        Placed::new(
            Curve::Nurbs(NurbsCurve::new(nurbs).expect("its parameter starts at zero")),
            golf_spaces::Rigid::IDENTITY,
        )
    };
    let smooth = path(
        vec![0., 0., 0., 0., 1., 2., 2., 2., 2.],
        [
            (0., 0.),
            (2. / 3., 0.1),
            (2., 0.15),
            (10. / 3., 0.1),
            (4., 0.),
        ]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec(),
    );
    let x = Vector3::Z;
    let frame = |path: &Placed<Curve<Vector3>>, samples: &[(f64, Vector3)]| {
        let samples = samples
            .iter()
            .map(|&(u, x)| (Umm(u), x))
            .collect::<Vec<_>>();
        golf_core::geometry::HermiteFrame::new(path.clone(), &samples)
    };
    // Every quarter, the knot at 1 among them.
    let quarters = (0..=8).map(|i| (i as f64 / 4., x)).collect::<Vec<_>>();
    assert!(frame(&smooth, &quarters).is_ok());
    let without = |k: usize| [&quarters[..k], &quarters[k + 1..]].concat();
    let repeated = [&quarters[..5], &quarters[4..]].concat();
    let mut not_finite = quarters.clone();
    not_finite[3].1 = Vector3::new(f64::NAN, 0., 1.);
    for samples in [
        quarters[..1].to_vec(),
        without(0),
        without(8),
        without(4),
        repeated,
        not_finite,
    ] {
        assert!(
            matches!(frame(&smooth, &samples), Err(GeometryError::FrameSamples)),
            "{samples:?}"
        );
    }
    let kinked = path(
        vec![0., 0., 0., 0., 1., 1., 2., 2., 2., 2.],
        [
            (0., 0.),
            (2. / 3., 0.1),
            (4. / 3., 0.15),
            (8. / 3., 0.15),
            (10. / 3., 0.1),
            (4., 0.),
        ]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec(),
    );
    assert!(matches!(
        frame(&kinked, &quarters),
        Err(GeometryError::FrameSamples)
    ));
}

#[test]
fn a_frame_axis_stays_put_along_a_circle_or_a_plane_curve_through_directions_across_or_in_it() {
    let arc = Placed::new(
        Curve::Circle(Circle::new(5., 4.).expect("an arc")),
        golf_spaces::Rigid::IDENTITY,
    );
    let analytic = |x: Vector3, mode| {
        SweepFrame::analytic(arc.clone(), x, mode)
            .expect("a frame")
            .constant_axis()
    };
    for mode in [FrameMode::Frenet, FrameMode::RotationMinimizing] {
        assert_eq!(analytic(Vector3::Z, mode), Some(0), "{mode:?}");
        assert_eq!(analytic(-Vector3::X, mode), Some(1), "{mode:?}");
        assert_eq!(analytic(Vector3::new(-1., 0., 1.), mode), None, "{mode:?}");
    }
    let helix = Placed::new(
        Curve::Sinusoid(Sinusoid::helix(5., 2., 0.5).expect("a helix")),
        golf_spaces::Rigid::IDENTITY,
    );
    let frame =
        SweepFrame::analytic(helix, Vector3::Z, FrameMode::RotationMinimizing).expect("a frame");
    assert_eq!(frame.constant_axis(), None);
    // A cubic in the XY plane, or lifted off it at one end.
    let cubic = |rise: f64| {
        let path = NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                KnotVector::bezier(3).expect("degree 3"),
                vec![
                    Point3::ZERO,
                    Point3::new(3., 1., 0.),
                    Point3::new(6., -1., 0.),
                    Point3::new(9., 0., rise),
                ],
                None,
            )
            .expect("a cubic"),
        )
        .expect("a path");
        Placed::new(Curve::Nurbs(path), golf_spaces::Rigid::IDENTITY)
    };
    let interpolated = |path: Placed<Curve<Vector3>>, x: Vector3| {
        let span = path.geometry.span();
        let samples = (0..=16)
            .map(|i| (Umm(span * i as f64 / 16.), x))
            .collect::<Vec<_>>();
        SweepFrame::interpolated(
            golf_core::geometry::HermiteFrame::new(path, &samples).expect("a frame"),
        )
        .constant_axis()
    };
    assert_eq!(interpolated(cubic(0.), Vector3::Z), Some(0));
    assert_eq!(interpolated(cubic(0.), Vector3::Y), Some(1));
    assert_eq!(interpolated(cubic(1.), Vector3::Z), None);
    assert_eq!(interpolated(cubic(1.), Vector3::Y), None);
}

#[test]
fn analytic_frame_bounds_cover_both_derivative_orders_and_parameter_scales() {
    const BOUND_ROUNDING: f64 = 2e-12;
    for mode in [FrameMode::Frenet, FrameMode::RotationMinimizing] {
        for (pitch, turns, scale) in [(2., 5., 1.), (-2., -5., 0.17), (0., -1., 3.)] {
            let helix = Sinusoid::helix(3., pitch, turns).expect("regular circular helix");
            let path = Sinusoid::new(
                helix.d() * scale,
                helix.a(),
                helix.b(),
                helix.omega() * scale,
                helix.span() / scale,
            )
            .expect("parameter scaling preserves the helix");
            let frame = SweepFrame::analytic(
                Placed::new(
                    path.into(),
                    golf_spaces::Rigid::new(Isometry3::translation(3., -5., 8.))
                        .expect("finite placement"),
                ),
                Vector3::new(1., 0., 0.3),
                mode,
            )
            .expect("analytic frame");
            let bounds = frame
                .bounds(Umm(0.), Umm(path.span()))
                .expect("full domain");
            assert!((bounds.minimum_speed - scale).abs() <= BOUND_ROUNDING);
            for i in 0..=1000 {
                let at = frame
                    .derivatives::<3>(Umm(path.span() * (i as f64 / 1000.)))
                    .expect("frame inside domain");
                assert!(at.origin[1].length() + BOUND_ROUNDING >= bounds.minimum_speed);
                for order in 0..2 {
                    assert!(at.origin[order + 1].length() <= bounds.origin[order] + BOUND_ROUNDING);
                    for axis in 0..3 {
                        assert!(
                            at.axes[axis][order + 1].length()
                                <= bounds.axes[axis][order] + BOUND_ROUNDING
                        );
                    }
                }
            }
            for (from, to) in [
                (-1., 0.),
                (0., path.span().next_up()),
                (1., 0.),
                (f64::NAN, 1.),
            ] {
                assert_eq!(frame.bounds(Umm(from), Umm(to)), None);
            }
        }
    }
}

#[test]
fn hermite_frame_bounds_cover_rational_paths_and_localize_to_the_requested_interval() {
    const BOUND_ROUNDING: f64 = 2e-10;
    let knots = KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false)
        .expect("two C2 cubic spans");
    let points = vec![
        Point3::new(0., 1., 0.),
        Point3::new(1., 0., 0.),
        Point3::new(3., 0., 0.),
        Point3::new(5., 0., 0.),
        Point3::new(6., 0., 0.),
    ];
    for weights in [None, Some(vec![1., 0.9, 1.1, 1., 1.])] {
        let polynomial = weights.is_none();
        let curve = NurbsCurve::new(
            golf_core::nurbs::Spline::new(knots.clone(), points.clone(), weights)
                .expect("positive weights"),
        )
        .expect("finite path");
        let samples = (0..=256)
            .map(|i| (Umm(i as f64 / 128.), Vector3::Z))
            .collect::<Vec<_>>();
        let frame = golf_core::geometry::HermiteFrame::new(
            Placed::new(curve.into(), golf_spaces::Rigid::IDENTITY),
            &samples,
        )
        .expect("regular planar path, including its interior knot");
        for interval in frame.interval_bounds() {
            let [from, to] = interval.range;
            let bounds = frame.bounds(from, to).expect("valid frame interval");
            for i in 0..=16 {
                let u = Umm(from.0 + (to.0 - from.0) * (i as f64 / 16.));
                let at = frame.derivatives::<3>(u).expect("frame inside domain");
                assert!(at.origin[1].length() + BOUND_ROUNDING >= bounds.minimum_speed);
                for order in 0..2 {
                    assert!(at.origin[order + 1].length() <= bounds.origin[order] + BOUND_ROUNDING);
                    for axis in 0..3 {
                        assert!(
                            at.axes[axis][order + 1].length()
                                <= bounds.axes[axis][order] + BOUND_ROUNDING
                        );
                    }
                }
            }
        }
        if polynomial {
            let bound = frame.bounds(Umm(1.5), Umm(2.)).expect("straight subrange");
            assert_eq!(bound.axes, [[0., 0., 0.]; 3]);
            assert_eq!(bound.origin[0], 3.);
            assert_eq!(bound.minimum_speed, 3.);
            assert_eq!(bound.origin[1], 0.);
        }
        for (from, to) in [(-1., 0.), (0., 3.), (1., 0.), (0., f64::NAN)] {
            assert_eq!(frame.bounds(Umm(from), Umm(to)), None);
        }
    }
}

#[test]
fn frenet_frame_preserves_roll_placement_and_analytic_derivatives() {
    const ROUNDING: f64 = 2e-12;
    let radius: f64 = 3.;
    let roll: f64 = 0.37;
    let (sr, cr) = golf_spaces::real::sin_cos(roll);
    let placement = Isometry3::from_parts(
        Point3::new(4., -2., 7.),
        Rotation3::from_axis_angle(Vector3::new(1., 2., 3.).normalize(), 0.71),
    );
    for (pitch, turns) in [(2., 20.), (2., -20.), (-2., 20.), (-2., -20.)] {
        let curve = Sinusoid::helix(radius, pitch, turns).expect("regular helix");
        let h = pitch / std::f64::consts::TAU;
        let q = golf_spaces::real::hypot(radius, h);
        let w = 1. / q;
        let handedness = turns.signum();
        let rise = h / q;
        let across = radius / q;
        let n0 = -Vector3::X;
        let b0 = Vector3::new(0., -rise, handedness * across);
        let t0 = Vector3::new(0., handedness * across, rise);
        let frame = SweepFrame::analytic(
            Placed::new(
                curve.into(),
                golf_spaces::Rigid::new(placement).expect("finite placement"),
            ),
            placement.rotation * (n0 * cr + b0 * sr + t0 * 5.),
            FrameMode::Frenet,
        )
        .expect("a placed circular helix admits an analytic frame");
        for fraction in [0., 0.013, 0.27, 0.53, 0.999, 1.] {
            let u = Umm(curve.span() * fraction);
            let (s, c) = golf_spaces::real::sin_cos(w * u.0);
            let normal = [
                Vector3::new(-c, -handedness * s, 0.),
                Vector3::new(w * s, -handedness * w * c, 0.),
                Vector3::new(w * w * c, handedness * w * w * s, 0.),
            ];
            let binormal = [
                Vector3::new(handedness * rise * s, -rise * c, handedness * across),
                Vector3::new(handedness * rise * w * c, rise * w * s, 0.),
                Vector3::new(-handedness * rise * w * w * s, rise * w * w * c, 0.),
            ];
            let actual = frame.derivatives::<3>(u).expect("second derivatives exist");
            let path = curve.derivatives::<4>(u);
            for order in 0..3 {
                let expected_x = placement.rotation * (normal[order] * cr + binormal[order] * sr);
                let expected_y = placement.rotation * (binormal[order] * cr - normal[order] * sr);
                let expected_origin = if order == 0 {
                    placement * path[order]
                } else {
                    placement.rotation * path[order]
                };
                assert!((actual.axes[0][order] - expected_x).length() <= ROUNDING);
                assert!((actual.axes[1][order] - expected_y).length() <= ROUNDING);
                assert!(
                    (actual.axes[2][order] - placement.rotation * path[order + 1]).length()
                        <= ROUNDING
                );
                assert!((actual.origin[order] - expected_origin).length() <= ROUNDING);
            }
            let [x, y, t] = actual.axes.map(|axis| axis[0]);
            assert!((x.cross(y) - t).length() <= ROUNDING);
            assert!((x.length() - 1.).abs() <= ROUNDING);
            assert!((y.length() - 1.).abs() <= ROUNDING);
            assert!((t.length() - 1.).abs() <= ROUNDING);
        }
    }
}

#[test]
fn analytic_rotation_minimizing_frames_satisfy_transport_through_many_turns() {
    const ROUNDING: f64 = 2e-12;
    for (pitch, turns) in [(4., 30.), (4., -30.), (-4., 30.), (0., 30.)] {
        let curve = Sinusoid::helix(2., pitch, turns).expect("regular helix or circle");
        let frame = Arc::new(
            SweepFrame::analytic(
                Placed::new(curve.into(), golf_spaces::Rigid::IDENTITY),
                -Vector3::X,
                FrameMode::RotationMinimizing,
            )
            .expect("analytic rotation-minimizing frame"),
        );
        let evaluate = |u| {
            frame
                .derivatives::<3>(Umm(u))
                .expect("second derivatives exist")
        };
        let first = evaluate(0.);
        assert!((first.axes[0][0] + Vector3::X).length() <= ROUNDING);
        let parameters = (0..=100)
            .map(|i| curve.span() * i as f64 / 100.)
            .collect::<Vec<_>>();
        let samples = parameters.iter().map(|&u| evaluate(u)).collect::<Vec<_>>();
        for sample in &samples {
            let [t, dt, ddt] = sample.axes[2];
            for [x, dx, ddx] in &sample.axes[..2] {
                let expected_dx = -t * dt.dot(*x);
                let expected_ddx = -dt * dt.dot(*x) - t * (ddt.dot(*x) + dt.dot(*dx));
                assert!((*dx - expected_dx).length() <= ROUNDING);
                assert!((*ddx - expected_ddx).length() <= ROUNDING);
                assert!((x.length() - 1.).abs() <= ROUNDING);
                assert!(x.dot(t).abs() <= ROUNDING);
            }
        }
        let reverse = parameters
            .iter()
            .rev()
            .map(|&u| evaluate(u))
            .collect::<Vec<_>>();
        assert_eq!(
            samples.iter().rev().collect::<Vec<_>>(),
            reverse.iter().collect::<Vec<_>>()
        );
        let concurrent = std::thread::scope(|scope| {
            let jobs = parameters
                .iter()
                .map(|&u| {
                    let frame = frame.clone();
                    scope.spawn(move || frame.derivatives::<3>(Umm(u)))
                })
                .collect::<Vec<_>>();
            jobs.into_iter()
                .map(|job| {
                    job.join()
                        .expect("frame evaluation does not panic")
                        .expect("second derivatives exist")
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(samples, concurrent);
    }
}

#[test]
fn analytic_frame_rejects_degenerate_and_unsupported_paths_and_directions() {
    let path: Curve = Sinusoid::helix(2., 3., 1.).expect("regular helix").into();
    let tangent = path.tangent(Umm(0.));
    for mode in [FrameMode::Frenet, FrameMode::RotationMinimizing] {
        let make = |curve, x| {
            SweepFrame::analytic(Placed::new(curve, golf_spaces::Rigid::IDENTITY), x, mode)
        };
        assert!(matches!(
            make(path.clone(), Vector3::ZERO),
            Err(GeometryError::ZeroAxis)
        ));
        assert!(matches!(
            make(path.clone(), tangent),
            Err(GeometryError::ParallelAxes)
        ));
        assert!(matches!(
            make(path.clone(), tangent + Vector3::X * 1e-14),
            Err(GeometryError::ParallelAxes)
        ));
        let straight = Sinusoid::new(Vector3::Z, Vector3::ZERO, Vector3::ZERO, 0., 10.)
            .expect("straight sinusoid");
        assert!(matches!(
            make(straight.into(), Vector3::X),
            Err(GeometryError::UndefinedFrame)
        ));
        let elliptical = Sinusoid::new(Vector3::Z, Vector3::X, Vector3::Y * 2., 1., 10.)
            .expect("elliptical helix");
        assert!(matches!(
            make(elliptical.into(), Vector3::X),
            Err(GeometryError::UnsupportedCurve)
        ));
        let frame = make(path.clone(), Vector3::X).expect("regular helix");
        assert_eq!(frame.derivatives::<1>(Umm(-1.)), None);
        assert_eq!(frame.derivatives::<1>(Umm(path.span().next_up())), None);
        assert_eq!(frame.derivatives::<1>(Umm(f64::NAN)), None);
        assert_eq!(frame.derivatives::<4>(Umm(0.)), None);
        assert_eq!(
            frame
                .derivatives::<0>(Umm(0.))
                .expect("zero requested values")
                .origin,
            []
        );
    }
}

#[test]
fn circular_arc_frames_follow_the_arc_direction_without_transport_twist() {
    const ROUNDING: f64 = 1e-12;
    for arc in [-7., 7.] {
        let circle = Circle::new(3., arc).expect("finite circular arc");
        let path = Placed::new(circle.into(), golf_spaces::Rigid::IDENTITY);
        let frenet = SweepFrame::analytic(path.clone(), -Vector3::X, FrameMode::Frenet)
            .expect("a circular arc has nonzero curvature");
        let rmf = SweepFrame::analytic(path, -Vector3::X, FrameMode::RotationMinimizing)
            .expect("a circular arc has zero torsion");
        for u in [0., 1.3, circle.span()] {
            let f = frenet.derivatives::<3>(Umm(u)).expect("second derivatives");
            let r = rmf.derivatives::<3>(Umm(u)).expect("second derivatives");
            assert_eq!(f, r);
            assert!((f.origin[0] - circle.point::<Vector3>(Umm(u))).length() <= ROUNDING);
            assert!((f.axes[0][0] + f.origin[0] / circle.radius()).length() <= ROUNDING);
            assert!((f.axes[1][0] - Vector3::Z * arc.signum()).length() <= ROUNDING);
        }
    }
}

#[test]
fn frame_derivatives_use_the_path_parameter_instead_of_arc_length() {
    const ROUNDING: f64 = 2e-12;
    let original = Sinusoid::helix(3., -2., -4.).expect("regular helix");
    let scale: f64 = 3.7;
    let changed = Sinusoid::new(
        original.d() * scale,
        original.a(),
        original.b(),
        original.omega() * scale,
        original.span() / scale,
    )
    .expect("the same curve with rescaled parameters");
    for mode in [FrameMode::Frenet, FrameMode::RotationMinimizing] {
        let frame = |s: Sinusoid<Vector3>| {
            SweepFrame::analytic(
                Placed::new(s.into(), golf_spaces::Rigid::IDENTITY),
                Vector3::X,
                mode,
            )
            .expect("analytic circular helix frame")
        };
        let original_frame = frame(original);
        let changed_frame = frame(changed);
        for fraction in [0., 0.13, 0.73, 1.] {
            let a = original_frame
                .derivatives::<3>(Umm(original.span() * fraction))
                .expect("second derivatives exist");
            let b = changed_frame
                .derivatives::<3>(Umm(changed.span() * fraction))
                .expect("second derivatives exist");
            for order in 0..3 {
                let multiplier = scale.powi(order as i32);
                assert!((b.origin[order] - a.origin[order] * multiplier).length() <= ROUNDING);
                for axis in 0..3 {
                    assert!(
                        (b.axes[axis][order] - a.axes[axis][order] * multiplier).length()
                            <= ROUNDING
                    );
                }
            }
        }
    }
}

#[test]
fn hermite_frame_derivatives_differentiate_the_projected_normalized_interpolant() {
    const STEP: f64 = 1e-4;
    const FIRST_DIFFERENCE_ROUNDING: f64 = 1e-7;
    const SECOND_DIFFERENCE_ROUNDING: f64 = 1e-6;
    let curve = Sinusoid::helix(3., 2., 1.).expect("regular helix");
    let path = Placed::new(curve.into(), golf_spaces::Rigid::IDENTITY);
    let exact = SweepFrame::analytic(path.clone(), Vector3::X, FrameMode::RotationMinimizing)
        .expect("analytic reference directions");
    let nodes = (0..=64)
        .map(|i| {
            let u = Umm(curve.span() * (i as f64 / 64.));
            (
                u,
                exact.derivatives::<1>(u).expect("frame point").axes[0][0],
            )
        })
        .collect::<Vec<_>>();
    let frame = golf_core::geometry::HermiteFrame::new(path, &nodes)
        .expect("short intervals certify regularity");
    const NODE_ROUNDING: f64 = 2e-12;
    for &(u, _) in &nodes[1..nodes.len() - 1] {
        let left = frame
            .derivatives::<3>(Umm(u.0.next_down()))
            .expect("left node limit");
        let at = frame.derivatives::<3>(u).expect("node evaluation");
        let right = frame
            .derivatives::<3>(Umm(u.0.next_up()))
            .expect("right node limit");
        for axis in 0..3 {
            for order in 0..=1 {
                assert!((at.axes[axis][order] - left.axes[axis][order]).length() <= NODE_ROUNDING);
            }
            for order in 0..=2 {
                assert!((at.axes[axis][order] - right.axes[axis][order]).length() <= NODE_ROUNDING);
            }
        }
    }
    for fraction in [0.13, 0.31, 0.53, 0.79] {
        let u = curve.span() * fraction;
        let current = frame.derivatives::<3>(Umm(u)).expect("frame derivatives");
        let before = frame
            .derivatives::<1>(Umm(u - STEP))
            .expect("interior parameter");
        let after = frame
            .derivatives::<1>(Umm(u + STEP))
            .expect("interior parameter");
        for axis in 0..3 {
            let first = (after.axes[axis][0] - before.axes[axis][0]) / (2. * STEP);
            let second = (after.axes[axis][0] - current.axes[axis][0] * 2. + before.axes[axis][0])
                / STEP.powi(2);
            assert!((current.axes[axis][1] - first).length() <= FIRST_DIFFERENCE_ROUNDING);
            assert!((current.axes[axis][2] - second).length() <= SECOND_DIFFERENCE_ROUNDING);
        }
    }
}

#[test]
fn hermite_frames_refuse_uncertified_speed_and_reference_normalization() {
    let line = Placed::new(
        Line::new(1.).expect("finite line").into(),
        golf_spaces::Rigid::IDENTITY,
    );
    assert!(matches!(
        golf_core::geometry::HermiteFrame::new(
            line,
            &[(Umm(0.), Vector3::Y), (Umm(1.), -Vector3::Y)]
        ),
        Err(GeometryError::FrameInterval { from: 0., to: 1. })
    ));
    let cusp = NurbsCurve::new(
        golf_core::nurbs::Spline::bezier(vec![
            Point3::new(-0.125, 0., 0.),
            Point3::new(0.125, 0., 0.),
            Point3::new(-0.125, 0., 0.),
            Point3::new(0.125, 0., 0.),
        ])
        .expect("C(t)=(t-0.5)^3"),
    )
    .expect("valid cubic curve");
    assert!(matches!(
        golf_core::geometry::HermiteFrame::new(
            Placed::new(cusp.into(), golf_spaces::Rigid::IDENTITY),
            &[(Umm(0.), Vector3::Y), (Umm(1.), Vector3::Y)]
        ),
        Err(GeometryError::FrameInterval { from: 0., to: 1. })
    ));
}

#[test]
fn analytic_frames_refuse_nonfinite_coefficients_and_excessive_depth() {
    let curve: Curve = Sinusoid::helix(2., 3., 1.).expect("regular helix").into();
    let mut nested = curve.clone();
    for _ in 0..golf_core::geometry::MAX_DEPTH {
        let span = nested.span();
        let identity = golf_core::nurbs::Spline::new(
            KnotVector::new(vec![0., 0., span, span], 1, false).expect("linear knots"),
            vec![Vector1::new(0.), Vector1::new(span)],
            None,
        )
        .expect("two points");
        nested = Curve::Mapped(
            golf_core::geometry::Mapped::new(nested, identity).expect("under the limit"),
        );
    }
    let deep = Placed::new(nested, golf_spaces::Rigid::IDENTITY);
    assert_eq!(deep.depth(), golf_core::geometry::MAX_DEPTH);
    assert!(matches!(
        SweepFrame::analytic(deep, Vector3::X, FrameMode::Frenet),
        Err(GeometryError::Depth(depth)) if depth == golf_core::geometry::MAX_DEPTH + 1
    ));
    for x in [
        Vector3::new(f64::NAN, 0., 0.),
        Vector3::new(f64::INFINITY, 0., 0.),
    ] {
        assert!(matches!(
            SweepFrame::analytic(
                Placed::new(curve.clone(), golf_spaces::Rigid::IDENTITY),
                x,
                FrameMode::Frenet
            ),
            Err(GeometryError::Coefficient)
        ));
    }
    let placement = Isometry3::from_parts(Vector3::splat(f64::MAX), Rotation3::IDENTITY);
    assert!(matches!(
        SweepFrame::analytic(
            Placed::new(
                curve,
                golf_spaces::Rigid::new(placement).expect("finite placement")
            ),
            Vector3::X,
            FrameMode::Frenet
        ),
        Err(GeometryError::Coefficient)
    ));
}

#[test]
fn a_polyline_is_at_its_corners_exactly_at_their_parameters() {
    let points = vec![Point2::new(0.3, 0.9), Point2::new(0.3, 0.1)];
    let line = Polyline::new(points.clone()).expect("the corners are apart");
    assert_eq!(
        line.corners()
            .iter()
            .map(|&t| line.point(Umm(t)))
            .collect::<Vec<_>>(),
        points
    );
}

#[test]
fn a_placed_curves_and_a_pcurves_derivatives_start_at_their_placed_point() {
    let line = Line::new(4.).expect("a length");
    let pcurve = Pcurve::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(Isometry2::from_parts(
            Vector2::new(1., -2.),
            golf_spaces::Rotation2::new(0.7),
        ))
        .expect("finite pcurve placement"),
    );
    let [point, along] = pcurve
        .derivatives::<2>(Umm(1.))
        .expect("a line's derivatives");
    assert_eq!(
        (point, along),
        (pcurve.point(Umm(1.)).0, pcurve.tangent(Umm(1.)))
    );
    let placed = Placed::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::new(1., -2., 3.),
            Rotation3::IDENTITY,
        ))
        .expect("finite placement"),
    );
    let [point] = placed
        .derivatives::<1>(Umm(1.))
        .expect("a line's derivatives");
    assert_eq!(point, Vector3::new(2., -2., 3.));
}

/// How far a trimmed pcurve's point may be from the untrimmed one's at the same place.
const TRIM_ROUNDING: f64 = 1e-12;

#[test]
fn a_trimmed_pcurve_runs_along_the_same_points_from_zero() {
    let placed = Isometry2::from_parts(Vector2::new(1., -2.), golf_spaces::Rotation2::new(0.7));
    let arch = golf_core::nurbs::Spline::new(
        KnotVector::bezier(3).expect("degree 3 is valid"),
        vec![
            Point2::new(0., 0.),
            Point2::new(3., 8.),
            Point2::new(7., 8.),
            Point2::new(10., 0.),
        ],
        None,
    )
    .expect("four points make a cubic");
    let (arch, arch_placed) = NurbsCurve::standardised(arch).expect("the arch has length");
    let curves = [
        (Curve::Line(Line::new(6.).expect("a length")), placed),
        (
            Curve::Circle(Circle::new(2., -5.).expect("an arc turning away")),
            placed,
        ),
        (
            Curve::Ellipse(golf_core::geometry::Ellipse::new(3., 1., 0.4, 7.).expect("an arc")),
            placed,
        ),
        (
            Curve::Polyline(
                Polyline::new(vec![Point2::ZERO, Point2::new(2., 0.), Point2::new(2., 3.)])
                    .expect("a polyline"),
            ),
            placed,
        ),
        (Curve::Nurbs(arch), placed * arch_placed),
    ];
    for (curve, isometry) in curves {
        let pcurve = Pcurve::new(
            curve,
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        );
        let span = pcurve.span();
        let (from, to) = (span * 0.3, span * 0.8);
        let piece = pcurve.trimmed(from, to).expect("a piece");
        assert!(
            (piece.span() - (to - from)).abs() <= TRIM_ROUNDING * span,
            "{:?}",
            pcurve.curve()
        );
        for t in [0., 0.25, 0.5, 1.] {
            let u = (to - from) * t;
            let off = (piece.point(Umm(u)).0 - pcurve.point(Umm(from + u)).0).length();
            assert!(off <= TRIM_ROUNDING * span, "{off} on {:?}", pcurve.curve());
        }
    }
    let line = Pcurve::new(
        Curve::Line(Line::new(1.).expect("a length")),
        golf_spaces::Rigid::IDENTITY,
    );
    assert_eq!(
        line.trimmed(0.5, 0.5).map(|_| ()),
        Err(GeometryError::ParameterRange {
            from: 0.5,
            to: 0.5,
            span: 1.
        })
    );
    // A sinusoid that runs along as it turns has no trimmed form.
    let wave = Pcurve::new(
        Curve::Sinusoid(Sinusoid::new(Vector2::X, Vector2::X, Vector2::Y, 1., 5.).expect("a wave")),
        golf_spaces::Rigid::IDENTITY,
    );
    assert_eq!(
        wave.trimmed(1., 2.).map(|_| ()),
        Err(GeometryError::UnsupportedCurve)
    );
}

#[test]
fn a_polyline_trimmed_from_a_point_that_rounds_onto_a_corner_keeps_the_corner_once() {
    // Far from the origin, points a step short of the corner round onto it.
    let polyline = Polyline::new(vec![
        Point2::new(1e8, 0.),
        Point2::new(1e8 + 1., 0.),
        Point2::new(1e8 + 1., 1.),
    ])
    .expect("a polyline");
    let corner = polyline.corners()[1];
    let pcurve = Pcurve::new(Curve::Polyline(polyline), golf_spaces::Rigid::IDENTITY);
    let rounds = (1..64)
        .scan(corner, |u, _| {
            *u = u.next_down();
            Some(*u)
        })
        .find(|&u| pcurve.point(Umm(u)).0 == Point2::new(1e8 + 1., 0.))
        .expect("a parameter short of the corner whose point is the corner");
    let piece = pcurve.trimmed(rounds, pcurve.span()).expect("a piece");
    let Curve::Polyline(trimmed) = piece.curve() else {
        panic!("a polyline trims to a polyline");
    };
    assert_eq!(trimmed.points().len(), 2);
}

/// How far a projection's Newton steps may leave a parameter from the one the point was made at.
const PROJECTION_ROUNDING: f64 = 1e-12;

#[test]
fn a_point_just_before_a_closed_curve_on_a_surface_starts_projects_round_its_period() {
    // A whole circle of radius 0.55 on the plane z = 0, from the x axis round, and a point a
    // little round from it the other way: from the circle's start it is a little before it, and
    // with no hint a little before the period's end.
    let plane = Arc::new(Placed::new(
        Surface::Plane(golf_core::geometry::Plane),
        golf_spaces::Rigid::IDENTITY,
    ));
    let circle = Circle::full(0.55).expect("the radius is positive");
    let pcurve = Pcurve::new(Curve::Circle(circle), golf_spaces::Rigid::IDENTITY);
    let curve = SpaceCurve::on_surface(plane, pcurve).expect("one deep");
    let period = circle.period();
    let back = 0.0135;
    let p = curve.point(Umm(period - back));
    for (hint, expected) in [(Some(Umm(0.)), -back), (None, period - back)] {
        let u = curve
            .project(&p, hint)
            .expect("the point is off the centre");
        assert!((u.0 - expected).abs() <= PROJECTION_ROUNDING, "{u:?}");
    }
}

#[test]
fn a_borrowed_surface_curve_evaluates_without_an_owning_surface() {
    const ROUNDING: f64 = 1e-10;
    let placement =
        Isometry3::from_parts(Vector3::new(4., -2., 7.), Rotation3::from_rotation_x(0.5));
    let surface = Placed::new(
        Surface::Cylinder(golf_core::geometry::Cylinder::new(3.).expect("the radius is positive")),
        golf_spaces::Rigid::new(placement).expect("finite placement"),
    );
    let rise = Point2::new(TAU * 3., 5.);
    let (line, isometry) = Line::between(&Point2::ZERO, &rise).expect("the ends differ");
    let pcurve = Pcurve::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
    );
    let curve = golf_core::geometry::SpaceCurveRef::OnSurface {
        surface: surface.as_ref(),
        pcurve: &pcurve,
        depth: 1,
        free: None,
    };
    let span = rise.length();
    assert_eq!(curve.depth(), 1);
    assert_eq!(curve.span(), span);
    assert_eq!(curve.period(), None);
    for share in [0., 0.25, 0.5, 0.75, 1.] {
        let angle = TAU * share;
        let (sin, cos) = golf_spaces::real::sin_cos(angle);
        let expected = placement * Point3::new(3. * cos, 3. * sin, 5. * share);
        let tangent = placement.rotation
            * Vector3::new(-3. * sin * TAU / span, 3. * cos * TAU / span, 5. / span);
        let u = Umm(span * share);
        assert!((curve.point(u) - expected).length() <= ROUNDING);
        assert!((curve.tangent(u) - tangent).length() <= ROUNDING);
        assert!(
            (curve
                .project(&expected, Some(u))
                .expect("the helix projects")
                .0
                - u.0)
                .abs()
                <= ROUNDING
        );
    }
    let tolerance = MeshTolerance::new(0.01, 0.);
    let borrowed_plan = curve.plan((Umm(0.), Umm(span)), &tolerance);
    let owned = SpaceCurve::on_surface(Arc::new(surface), pcurve).expect("one level is permitted");
    let owned_plan = owned.plan((Umm(0.), Umm(span)), &tolerance);
    assert_eq!(borrowed_plan.value, owned_plan.value);
    assert_eq!(borrowed_plan.error.bound(), owned_plan.error.bound());
    assert_eq!(
        borrowed_plan.error.is_proven(),
        owned_plan.error.is_proven()
    );
}

/// The tolerance a projection onto `nurbs` works to by default: a share of its control points' box.
fn own_tolerance<V: Coords>(nurbs: &golf_core::nurbs::Spline<V>) -> f64 {
    golf_core::geometry::NurbsCurve::new(nurbs.clone())
        .expect("the knots move to start at zero")
        .tolerance()
}

#[test]
fn a_point_on_a_nurbs_projects_to_its_parameter_and_one_above_it_to_its_top() {
    const EXPECTED: Umm = Umm(1.3);
    // A quadratic with an interior knot at 1, over 0..2.
    let nurbs = golf_core::nurbs::Spline::new(
        KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("clamped knots"),
        vec![
            Point2::new(0., 0.),
            Point2::new(1., 1.),
            Point2::new(2., 1.),
            Point2::new(3., 0.),
        ],
        None,
    )
    .expect("four points for the knots");
    let tolerance = own_tolerance(&nurbs);
    let curve = Curve::Nurbs(NurbsCurve::new(nurbs).expect("the domain starts at zero"));
    let on = curve.point(EXPECTED);
    assert_eq!(curve.project(&on, None), Ok(EXPECTED));
    // Above the top of the curve, at u = 1.
    let above = curve.point(
        curve
            .project(&Point2::new(1.5, 3.), None)
            .expect("a NURBS projects"),
    );
    assert!(
        (above - Point2::new(1.5, 1.)).length() <= tolerance,
        "{above:?}"
    );
}

#[test]
fn a_nurbs_projection_is_as_near_as_any_point_sampled_from_the_curve() {
    // A cubic of three spans in space, and a closed quadratic, its first two control points
    // repeated at its end.
    let open = golf_core::nurbs::Spline::new(
        KnotVector::new(vec![0., 0., 0., 0., 1., 2., 3., 3., 3., 3.], 3, false)
            .expect("clamped knots"),
        [
            (0., 0., 0.),
            (1., 3., 0.),
            (2., -1., 1.),
            (4., 2., 0.),
            (5., 0., 2.),
            (7., 1., 0.),
        ]
        .map(Point3::from)
        .to_vec(),
        None,
    )
    .expect("six points for the knots");
    let points = [(1., 0., 0.), (0., 2., 1.), (-1., 1., 0.), (-1., -1., 2.)].map(Point3::from);
    let closed = golf_core::nurbs::Spline::new(
        KnotVector::new((0..9).map(f64::from).collect(), 2, true).expect("knots in order"),
        points.iter().chain(&points[..2]).copied().collect(),
        None,
    )
    .expect("six points for the knots");
    // Points round the control points' box, six each way.
    let step = |k: usize| k as f64 / 5.;
    for nurbs in [open, closed] {
        let tolerance = own_tolerance(&nurbs);
        let aabb = nurbs.control_box();
        let curve = Curve::Nurbs(NurbsCurve::new(nurbs).expect("the knots move to start at zero"));
        let sampled = (0..=4000)
            .map(|k| curve.point(Umm(curve.span() * k as f64 / 4000.)))
            .collect::<Vec<_>>();
        let (lo, hi) = (aabb.min - Point3::ONE, aabb.max + Point3::ONE);
        let around = (0..6)
            .flat_map(|i| (0..6).flat_map(move |j| (0..6).map(move |k| (i, j, k))))
            .map(|(i, j, k)| lo + (hi - lo) * Point3::new(step(i), step(j), step(k)));
        for p in around {
            let u = curve.project(&p, None).expect("a NURBS projects");
            let projected = curve.point(u).distance(p);
            let nearest = sampled
                .iter()
                .map(|q| q.distance(p))
                .fold(f64::INFINITY, f64::min);
            assert!(
                projected <= nearest + tolerance,
                "{p}: {projected} from the curve, but a sampled point is {nearest}"
            );
        }
    }
}

#[test]
fn a_nurbs_projection_from_a_hint_lands_where_the_whole_search_does() {
    // The parabola `(t, t²)` for `t` in -2..2, with its knots moved to start at zero.
    const TOLERANCE: f64 = 1e-5;
    let parabola = Curve::Nurbs(
        NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                KnotVector::new(vec![-2., -2., -2., 2., 2., 2.], 2, false).expect("clamped knots"),
                vec![
                    Point2::new(-2., 4.),
                    Point2::new(0., -4.),
                    Point2::new(2., 4.),
                ],
                None,
            )
            .expect("three points for the knots"),
        )
        .expect("the knots move"),
    );
    let projected = |p: &Point2, hint: Option<Umm>, tolerance: f64| {
        let u = parabola
            .project_within(p, hint, tolerance)
            .expect("a NURBS projects");
        parabola.point(u)
    };
    for k in 0..=20 {
        let u = 0.1 + 3.8 * f64::from(k) / 20.;
        let t = u - 2.;
        // Off the curve on the side away from its axis, by up to a millimetre.
        let normal = Vector2::new(-2. * t, 1.).normalize();
        let p = parabola.point(Umm(u)) + normal * 1e-3 * f64::from(k % 3);
        let hinted = projected(&p, Some(Umm(u + 0.05)), TOLERANCE);
        let anywhere = projected(&p, None, 0.);
        assert!(
            (hinted - anywhere).length() <= TOLERANCE,
            "{u}: {hinted:?} against {anywhere:?}"
        );
    }
    // On the curve at t = -1.5, hinted from t = 1, from which Newton steps settle elsewhere.
    let p = parabola.point(Umm(0.5));
    let found = projected(&p, Some(Umm(3.)), TOLERANCE);
    assert!((found - p).length() <= TOLERANCE, "{found:?}");
}

#[test]
fn a_sized_curve_at_parameters_times_the_factor_is_the_point_times_the_factor() {
    const BY: f64 = 2.5;
    // Rounding of the points, a few lengths long.
    const ROUNDING: f64 = 1e-12;
    let spline = golf_core::nurbs::Spline::new(
        KnotVector::new(vec![0., 0., 0., 2., 4., 4., 4.], 2, false).expect("valid knots"),
        vec![
            Vector3::new(0., 0., 0.),
            Vector3::new(1., 2., 0.),
            Vector3::new(3., 1., 1.),
            Vector3::new(4., 3., 0.),
        ],
        None,
    )
    .expect("four points make two spans");
    for curve in [
        Curve::Line(Line::new(3.).expect("a length")),
        Curve::Circle(Circle::new(2., TAU).expect("a circle")),
        Curve::Sinusoid(
            Sinusoid::new(Vector3::Z, Vector3::X * 2., Vector3::Y, 0.7, 5.).expect("a helix"),
        ),
        Curve::Nurbs(NurbsCurve::new(spline).expect("a valid curve")),
    ] {
        let sized = curve.sized(BY).expect("the curve sizes");
        assert!((sized.span() - curve.span() * BY).abs() <= ROUNDING);
        for u in [0.4, 1.7, 3.1] {
            let at = sized.point(Umm(u * BY));
            assert!(
                (at - curve.point(Umm(u)) * BY).length() <= ROUNDING,
                "{curve:?} at {u}"
            );
        }
    }
}

#[test]
fn an_approximation_is_within_its_tolerance_of_the_curve_and_at_its_ends() {
    /// How far the fit's ends may be from the curve's by rounding in moving it back.
    const END_ROUNDING: f64 = 1e-12;
    /// Points checked along the fit for each of its control points, many more than it checks.
    const SAMPLES: usize = 64;
    let arc = Curve::Circle(Circle::new(7., 4.).expect("finite positive radius and arc"));
    let helix = Curve::Sinusoid(Sinusoid::helix(3., 2.5, -2.75).expect("finite helix"));
    for (curve, range) in [
        (&arc, (Umm(0.5), Umm(20.))),
        (&helix, (Umm(0.), Umm(helix.span()))),
    ] {
        for tolerance in [1e-2, 1e-4, 1e-6] {
            let fit = NurbsCurve::approximate(|u| curve.point(u), range, tolerance)
                .expect("a smooth curve fits");
            assert_eq!(fit.curve.spline().degree(), 3);
            assert!(fit.error <= 0.5 * tolerance);
            for u in [range.0, range.1] {
                assert!((fit.point(u) - curve.point(u)).length() <= END_ROUNDING);
            }
            let steps = fit.curve.spline().control_points().len() * SAMPLES;
            let furthest = (0..=steps)
                .map(|k| {
                    let u = Umm(range.0.0 + (range.1.0 - range.0.0) * k as f64 / steps as f64);
                    (fit.point(u) - curve.point(u)).length()
                })
                .fold(0., f64::max);
            assert!(furthest <= tolerance, "{furthest} past {tolerance}");
        }
    }
}

#[test]
fn an_approximation_refuses_an_empty_range_and_a_tolerance_not_positive() {
    let line = Curve::<Vector3>::Line(Line::new(5.).expect("positive length"));
    let point = |u| line.point(u);
    assert!(matches!(
        NurbsCurve::approximate(point, (Umm(2.), Umm(2.)), 1e-3),
        Err(GeometryError::ParameterRange { .. })
    ));
    assert!(matches!(
        NurbsCurve::approximate(point, (Umm(0.), Umm(5.)), 0.),
        Err(GeometryError::Tolerance(_))
    ));
}

/// An open polyline from `(X, 0)` to `(X + 1, 0)`, up `h` and back, a million from the origin.
/// `(X + 0.5, h)` is on the third segment, at `t = 2.5`, and `h` from the first, at `t = 0.5`.
/// Where `h` is below the rounding of the coordinates, `1e-6`, the two cannot be told apart, so a
/// parameter request is unresolved, without a hint or with one on either segment; where `h` is
/// well above it, the third segment's parameter is found.
#[test]
fn a_parameter_request_between_two_branches_as_near_within_rounding_is_unresolved() {
    const X: f64 = 1e6;
    const NEED: f64 = 1e-5;
    let curve = |h: f64| {
        let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 2., 3., 3.], 1, false)
            .expect("three linear spans");
        let points = vec![
            Point2::new(X, 0.),
            Point2::new(X + 1., 0.),
            Point2::new(X + 1., h),
            Point2::new(X, h),
        ];
        let raw = golf_core::nurbs::Spline::new(knots, points, None).expect("an open polyline");
        Curve::Nurbs(NurbsCurve::new(raw).expect("starts at zero"))
    };
    let request = golf_core::geometry::ProjectionRequest::Parameter(NEED);
    for hint in [Some(Umm(0.5)), Some(Umm(2.5)), None] {
        for close in [1e-9, 1e-7] {
            assert_eq!(
                curve(close).project_for(&Point2::new(X + 0.5, close), hint, request),
                Err(ProjectError::Unsettled),
                "{close} from {hint:?}"
            );
        }
        let apart = 1e-3;
        let found = curve(apart)
            .project_for(&Point2::new(X + 0.5, apart), hint, request)
            .expect("the third segment is nearer by far more than rounding");
        assert!((found.0 - 2.5).abs() <= NEED);
    }
}

#[test]
fn supported_curve_keeps_its_free_form_when_one_view_overflows()
-> Result<(), golf_core::geometry::GeometryError> {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Handle;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Polyline;
    use golf_core::geometry::SpaceCurveRef;
    use golf_core::geometry::StoredCurve;
    use golf_core::geometry::Surface;
    use golf_core::geometry::SurfaceKey;
    use golf_core::geometry::Umm;
    use golf_core::geometry::meet::Ranged;
    use golf_core::geometry::meet::intersections;
    use golf_spaces::Isometry3;
    use golf_spaces::Point2;
    use golf_spaces::Rigid;
    use golf_spaces::Vector3;
    let at_limit = Rigid::new(Isometry3::translation(f64::MAX, 0., 0.))?;
    let free = Arc::new(Placed::new(
        Curve::Polyline(Polyline::new(vec![
            Vector3::new(-f64::MAX, 0., 0.),
            Vector3::new(-f64::MAX, 1., 0.),
        ])?),
        at_limit,
    ));
    let surface = Handle::new(
        SurfaceKey::default(),
        Arc::new(Surface::Plane(golf_core::geometry::Plane)),
    );
    let pcurve = Arc::new(Pcurve::new(
        Curve::Polyline(Polyline::new(vec![Point2::ZERO, Point2::Y])?),
        Rigid::IDENTITY,
    ));
    let record = |free| StoredCurve::OnSurface {
        surface: surface.clone(),
        pcurve: pcurve.clone(),
        depth: 1,
        free,
    };
    let accelerated = record(Some(free.clone()));
    let ordinary = record(None);
    let actual = accelerated.borrowed(at_limit);
    let expected = ordinary.borrowed(at_limit);
    assert!(matches!(
        actual,
        SpaceCurveRef::OnSurface { free: None, .. }
    ));
    assert!(matches!(
        accelerated.placed(at_limit).borrowed(),
        SpaceCurveRef::OnSurface { free: None, .. }
    ));
    assert!(matches!(
        accelerated.borrowed(Rigid::IDENTITY),
        SpaceCurveRef::OnSurface { free: Some(_), .. }
    ));
    assert!(matches!(
        free.moved(at_limit),
        Err(golf_spaces::PlacementError::Overflow)
    ));
    let range = (0., 1.);
    for u in [0., 0.5, 1.] {
        assert_eq!(actual.point(Umm(u)), expected.point(Umm(u)));
        assert_eq!(actual.point(Umm(u)), Vector3::new(f64::MAX, u, 0.));
    }
    assert_eq!(
        Ranged::new(&actual, range).aabb(),
        Ranged::new(&expected, range).aabb()
    );
    let cross = Placed::new(
        Curve::Polyline(Polyline::new(vec![
            Vector3::new(0., 0.5, -0.5),
            Vector3::new(0., 0.5, 0.5),
        ])?),
        at_limit,
    );
    let cross = SpaceCurveRef::Free(cross.as_ref());
    let hits = |curve: &SpaceCurveRef<'_>| intersections(curve, range, &cross, range, 1e-8);
    assert_eq!(hits(&actual), hits(&expected));
    Ok(())
}

/// A conical helix of three turns about z, from radius 2 to 5, rising 1.5 a turn.
fn conical() -> Spiral<Vector3> {
    Spiral::helix(2., 5., 1.5, 3.).expect("the radii differ")
}

/// The largest coordinate of [`conical`], for rounding bounds.
const CONICAL_SIZE: f64 = 5.;

/// Parameters at equal shares of `span`, ends included.
fn shares(span: f64) -> impl Iterator<Item = Umm> {
    (0..=64).map(move |i| Umm(span * f64::from(i) / 64.))
}

#[test]
fn a_tapered_helix_with_equal_radii_is_the_helix_of_that_radius() {
    for turns in [2.5, -2.5] {
        assert_eq!(
            Curve::helix_tapered(3., 3., 2., turns),
            Ok(Curve::Sinusoid(
                Sinusoid::helix(3., 2., turns).expect("a helix")
            ))
        );
        assert_eq!(
            Curve::helix_tapered(3., 1., 2., turns),
            Ok(Curve::Spiral(
                Spiral::helix(3., 1., 2., turns).expect("the radii differ")
            ))
        );
    }
    assert_eq!(
        Curve::helix_tapered(0., 0., 2., 1.),
        Err(GeometryError::Radius(0.))
    );
    assert_eq!(
        Curve::helix_tapered(-1., 2., 2., 1.),
        Err(GeometryError::Radius(-1.))
    );
    assert_eq!(
        Curve::helix_tapered(1., 2., 2., 0.),
        Err(GeometryError::Arc(0.))
    );
}

#[test]
fn a_spiral_is_a_helix_with_no_period_breaks_or_sinusoid() {
    let spiral = Curve::Spiral(conical());
    assert_eq!(spiral.kind(), golf_core::geometry::CurveKind::Helix);
    assert_eq!(spiral.span(), conical().span());
    assert_eq!(spiral.period(), None);
    assert_eq!(spiral.sinusoid(), None);
    assert_eq!(spiral.derivative_breaks(), Vec::new());
    assert_eq!(
        spiral.derivatives::<3>(Umm(1.)),
        Some(conical().derivatives::<3>(Umm(1.)))
    );
    assert_eq!(spiral.point(Umm(0.)), Point3::new(2., 0., 0.));
}

/// Scaling keeps `u` and scales every point; sizing scales every point and stretches `u`; lifting
/// a flat spiral into space keeps its points with z zero.
#[test]
fn a_spiral_scaled_sized_or_lifted_moves_its_points_as_the_closed_form_says() {
    const BY: f64 = 2.5;
    let spiral = Curve::Spiral(conical());
    let span = spiral.span();
    let scaled = spiral.scaled(BY).expect("a spiral scales");
    let sized = spiral.sized(BY).expect("a spiral sizes");
    assert_eq!(sized.span(), span * BY);
    let bound = golf_spaces::rounding::over(4, BY * CONICAL_SIZE);
    for u in shares(span) {
        let expected = spiral.point(u) * BY;
        assert!((scaled.point(u) - expected).length() <= bound, "{u:?}");
        assert!(
            (sized.point(Umm(u.0 * BY)) - expected).length() <= bound,
            "{u:?}"
        );
    }
    let flat = Curve::Spiral(
        Spiral::new(
            Vector2::new(0.1, 0.),
            Vector2::new(1., 0.),
            Vector2::new(0., 0.5),
            Vector2::new(0.2, 0.),
            Vector2::new(0., 0.3),
            1.5,
            9.,
        )
        .expect("a spiral"),
    );
    let lifted = flat.in_xy_plane().expect("a spiral lifts");
    for u in shares(flat.span()) {
        let p = flat.point(u);
        assert_eq!(lifted.point(u), Point3::new(p.x, p.y, 0.));
    }
}

/// Run backwards through a map from `u` to `span - u`, a spiral is the same points in the other
/// order, and a point projects to where it is on the reversed curve.
#[test]
fn a_spiral_run_backwards_is_its_points_in_the_other_order() {
    let spiral = Curve::Spiral(conical());
    let span = spiral.span();
    let backwards = golf_core::nurbs::Spline::new(
        KnotVector::new(vec![0., 0., span, span], 1, false).expect("linear knots"),
        vec![Vector1::new(span), Vector1::new(0.)],
        None,
    )
    .expect("a linear map");
    let reversed = Curve::Mapped(
        golf_core::geometry::Mapped::new(spiral.clone(), backwards).expect("under the limit"),
    );
    // The map rounds `span - u`, and the speed is at most one.
    let bound = golf_spaces::rounding::over(4, CONICAL_SIZE) + golf_spaces::rounding::of(span);
    for u in shares(span) {
        let expected = spiral.point(Umm(span - u.0));
        assert!((reversed.point(u) - expected).length() <= bound, "{u:?}");
    }
    let u = Umm(0.37 * span);
    let on = reversed.point(u);
    let found = reversed.project(&on, None).expect("the curve projects");
    assert!(
        (reversed.point(found) - on).length() <= bound,
        "{u:?} gave {found:?}"
    );
}

/// A spiral's plan over its span or a part of it, either way round, meets the chord tolerance by
/// proven bounds.
#[test]
fn a_spiral_plans_within_the_tolerance_by_proven_bounds_over_its_span_or_a_part() {
    let spiral = Curve::Spiral(conical());
    let span = spiral.span();
    let tolerance = MeshTolerance::new(0.01, 0.);
    for range in [
        (0., span),
        (0.2 * span, 0.45 * span),
        (0.8 * span, 0.3 * span),
    ] {
        let plan = spiral.plan((Umm(range.0), Umm(range.1)), &tolerance);
        assert!(plan.error.is_proven());
        assert!(plan.error.bound() <= tolerance.chord);
        assert!(furthest_from_chords(&spiral, &plan.value) <= plan.error.bound());
    }
}

/// A projection request is met on a spiral: the parameter of a point on it comes back within the
/// need.
#[test]
fn a_spiral_meets_a_requested_projection_accuracy() {
    const NEED: f64 = 1e-9;
    let spiral = Curve::Spiral(conical());
    let u = Umm(0.61 * spiral.span());
    let found = spiral
        .project_for(
            &spiral.point(u),
            None,
            golf_core::geometry::ProjectionRequest::Parameter(NEED),
        )
        .expect("the request is met");
    assert!((found.0 - u.0).abs() <= NEED, "{found:?}");
}

/// A flat spiral is within a tolerance of its plane; a conical helix, rising 4.5, is not within 1
/// of any plane or line.
#[test]
fn a_flat_spiral_is_within_its_plane_and_a_conical_one_is_not() {
    const TOLERANCE: f64 = 1e-6;
    let flat = Curve::Spiral(Spiral::helix(1., 4., 0., 2.).expect("the radii differ"));
    let fit = flat
        .plane_within(TOLERANCE)
        .expect("a spiral's distance is bounded")
        .expect("the spiral is flat");
    assert!(fit.deviation <= TOLERANCE);
    let conical = Curve::Spiral(conical());
    assert_eq!(conical.plane_within(1.), Ok(None));
    assert_eq!(conical.line_within(1.), Ok(None));
}

/// Asserts each moment is within `bound` of its size: the length times `reach` to the power of the
/// coordinates it multiplies.
fn moments_are(
    found: &golf_core::geometry::CurveMoments,
    expected: [f64; 10],
    reach: f64,
    bound: impl Fn(f64) -> f64,
) {
    let values = values(found);
    let powers = [0, 1, 1, 1, 2, 2, 2, 2, 2, 2];
    for ((value, expected), power) in values.iter().zip(expected).zip(powers) {
        let size = expected.abs().max(found.length * reach.powi(power));
        assert!(
            (value - expected).abs() <= bound(size),
            "{values:?}, expected {expected}"
        );
    }
    assert!(found.converged);
}

fn values(m: &golf_core::geometry::CurveMoments) -> [f64; 10] {
    [
        m.length,
        m.first.x,
        m.first.y,
        m.first.z,
        m.squares.x,
        m.squares.y,
        m.squares.z,
        m.products.x,
        m.products.y,
        m.products.z,
    ]
}

/// The agreement the integrated moments are asked for in these tests.
const AGREE: f64 = 1e-10;

#[test]
fn a_line_s_moments_are_its_closed_form() {
    // From (1, 2, 3) to (4, 6, 3), of length 5: x = 1 + 3t, y = 2 + 4t, z = 3 for t in [0, 1].
    let (line, at) = Line::between(&Point3::new(1., 2., 3.), &Point3::new(4., 6., 3.))
        .expect("the ends are apart");
    let curve = SpaceCurve::free(
        Curve::Line(line),
        golf_spaces::Rigid::new(at).expect("a rigid placement"),
    );
    let moments = curve.borrowed().moments((Umm(0.), Umm(5.)), AGREE);
    moments_are(
        &moments,
        [5., 12.5, 20., 15., 35., 260. / 3., 45., 60., 37.5, 55.],
        10.,
        golf_spaces::rounding::of,
    );
}

/// The quarter of the circle of radius 2 about (1, 1, 0) from (3, 1, 0) to (1, 3, 0): with X and Y
/// from its centre, the integrals of X and Y are r², of X² and Y² π r³ / 4 and of XY r³ / 2.
const QUARTER: [f64; 10] = [
    PI,
    PI + 4.,
    PI + 4.,
    0.,
    3. * PI + 8.,
    3. * PI + 8.,
    0.,
    0.,
    0.,
    PI + 12.,
];

fn arc(start: Point3, towards: Point3, length: f64) -> SpaceCurve {
    let (circle, at) =
        Circle::from_centre(&Point3::new(1., 1., 0.), &start, &towards, length).expect("an arc");
    SpaceCurve::free(
        Curve::Circle(circle),
        golf_spaces::Rigid::new(at).expect("a rigid placement"),
    )
}

#[test]
fn an_arc_s_moments_are_their_closed_form_either_way_round() {
    let reach = 6.;
    moments_are(
        &arc(Point3::new(3., 1., 0.), Point3::Y, PI)
            .borrowed()
            .moments((Umm(0.), Umm(PI)), AGREE),
        QUARTER,
        reach,
        golf_spaces::rounding::of,
    );
    // The same quarter from (1, 3, 0), turning away from -x.
    moments_are(
        &arc(Point3::new(1., 3., 0.), -Point3::X, -PI)
            .borrowed()
            .moments((Umm(0.), Umm(PI)), AGREE),
        QUARTER,
        reach,
        golf_spaces::rounding::of,
    );
}

#[test]
fn a_nurbs_arc_s_moments_agree_with_the_circle_s() {
    let nurbs = |turn: f64| {
        let arc = golf_core::nurbs::Spline::arc(
            Point3::new(1., 1., 0.),
            [Vector3::X * 2., Vector3::Y * 2.],
            0.,
            turn,
            false,
        )
        .expect("an arc");
        let (curve, back) = NurbsCurve::standardised(arc).expect("an arc has a length");
        let span = curve.span();
        (
            SpaceCurve::free(
                Curve::Nurbs(curve),
                golf_spaces::Rigid::new(back).expect("a rigid placement"),
            ),
            span,
        )
    };
    let (quarter, span) = nurbs(FRAC_PI_2);
    moments_are(
        &quarter.borrowed().moments((Umm(0.), Umm(span)), AGREE),
        QUARTER,
        6.,
        |size| AGREE * size,
    );
    // Three quarters, in three rational pieces with knots between them, against the circle.
    let (three, span) = nurbs(3. * FRAC_PI_2);
    let exact = arc(Point3::new(3., 1., 0.), Point3::Y, 3. * PI)
        .borrowed()
        .moments((Umm(0.), Umm(3. * PI)), AGREE);
    moments_are(
        &three.borrowed().moments((Umm(0.), Umm(span)), AGREE),
        values(&exact),
        3. * PI + 2.,
        |size| AGREE * size,
    );
}

#[test]
fn a_polyline_s_moments_are_its_segments_summed() {
    // From the origin 3 along x, then 4 along y: each segment's integrals in closed form.
    let polyline = Polyline::new(vec![
        Point3::ZERO,
        Point3::new(3., 0., 0.),
        Point3::new(3., 4., 0.),
    ])
    .expect("three points apart");
    let curve = Curve::Polyline(polyline);
    assert_eq!(curve.derivative_breaks(), vec![(Umm(3.), 0)]);
    let span = curve.span();
    let edge = SpaceCurve::free(curve, golf_spaces::Rigid::IDENTITY);
    moments_are(
        &edge.borrowed().moments((Umm(0.), Umm(span)), AGREE),
        [7., 4.5 + 12., 8., 0., 9. + 36., 64. / 3., 0., 0., 0., 24.],
        7.,
        |size| AGREE * size,
    );
}
