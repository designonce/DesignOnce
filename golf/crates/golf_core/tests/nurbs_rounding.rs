/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The sizes `golf_spaces::rounding` takes for NURBS cover their evaluation error, checked against
//! results that are exact in binary or computed another way.

use golf_core::nurbs::KnotVector;
use golf_core::nurbs::NurbsCurve;
use golf_core::nurbs::NurbsSurface;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

/// An offset whose sum with a small dyadic coordinate is exact in binary.
const FAR: f64 = 1_073_741_824.;

/// Parameters whose points on the curves below are exact in binary.
const DYADIC: [f64; 4] = [0., 0.25, 0.5, 0.75];

fn line(from: Point3, to: Point3) -> NurbsCurve {
    NurbsCurve::new(
        KnotVector::bezier(1).expect("degree one"),
        vec![from, to],
        None,
    )
    .expect("two points for a line")
}

#[test]
fn a_line_translated_through_its_control_points_is_within_the_rounding_of_its_points() {
    let shift = Vector3::new(FAR, -FAR, FAR);
    let curve = line(shift, Point3::new(1., 2., 0.) + shift);
    DYADIC.iter().for_each(|&t| {
        let exact = Point3::new(t, 2. * t, 0.) + shift;
        let point = curve.point(t);
        let error = (point - exact).abs().max_element();
        assert!(
            error <= rounding::of(rounding::size_of([point])),
            "{t}: {error}"
        );
    });
}

#[test]
fn scaling_the_knots_by_a_hundred_divides_the_derivative_bound_by_a_hundred() {
    let points = vec![
        Point3::ZERO,
        Point3::new(1., 2., 0.),
        Point3::new(3., -1., 1.),
        Point3::new(4., 0., 0.),
    ];
    let bound = |scale: f64| {
        let knots = KnotVector::new(
            [0., 0., 0., 0., 1., 1., 1., 1.].map(|k| k * scale).to_vec(),
            3,
            false,
        )
        .expect("clamped knots");
        let curve = NurbsCurve::new(knots, points.clone(), None).expect("a cubic");
        let [segment] = curve.bezier_segments().try_into().expect("one span");
        let [_, first] = segment
            .derivative_bounds::<2>()
            .expect("a polynomial span has bounds");
        first
    };
    let ratio = bound(1.) / bound(100.);
    assert!((ratio - 100.).abs() <= rounding::of(100.), "{ratio}");
}

#[test]
fn scaling_u_and_v_apart_scales_each_derivative_bound_alone() {
    let net = (0..3)
        .flat_map(|i| (0..3).map(move |j| (i, j)))
        .map(|(i, j)| Point3::new(f64::from(i), f64::from(j), f64::from((i * j) % 2)))
        .collect::<Vec<_>>();
    let bounds = |[su, sv]: [f64; 2]| {
        let knots = |scale: f64| {
            KnotVector::new(
                [0., 0., 0., 1., 1., 1.].map(|k| k * scale).to_vec(),
                2,
                false,
            )
            .expect("clamped knots")
        };
        let surface = NurbsSurface::new(knots(su), knots(sv), net.clone(), None)
            .expect("a biquadratic patch");
        let [patch] = surface.second_bounds().try_into().expect("one patch");
        [patch.uu, patch.uv, patch.vv]
    };
    let [uu, uv, vv] = bounds([1., 1.]);
    let [uu_scaled, uv_scaled, vv_scaled] = bounds([100., 1.]);
    let near = |a: f64, b: f64| (a - b).abs() <= rounding::of(a.abs().max(b.abs()));
    assert!(near(uu_scaled * 1e4, uu), "{uu_scaled} {uu}");
    assert!(near(uv_scaled * 1e2, uv), "{uv_scaled} {uv}");
    assert!(near(vv_scaled, vv), "{vv_scaled} {vv}");
}

#[test]
fn a_rational_curve_with_a_large_weight_ratio_is_within_the_rounding_of_its_points() {
    let shift = Vector3::new(FAR, FAR, -FAR);
    let weight = 1024.;
    let points = [
        Point3::ZERO,
        Point3::new(1., 1., 0.),
        Point3::new(2., 0., 0.),
    ];
    let curve = NurbsCurve::new(
        KnotVector::bezier(2).expect("degree two"),
        points.iter().map(|&p| p + shift).collect(),
        Some(vec![1., weight, 1.]),
    )
    .expect("a rational quadratic");
    // At t = 1/2 the point is the weighted mean of the control points, with weights 1, 2w and 1.
    let exact = Point3::new(1., 2. * weight / (2. + 2. * weight), 0.) + shift;
    let point = curve.point(0.5);
    let error = (point - exact).abs().max_element();
    assert!(error <= rounding::of(rounding::size_of([point])), "{error}");
}

#[test]
fn a_patch_far_from_its_frame_moved_back_needs_the_size_of_its_local_coordinates() {
    let far = 2_f64.powi(40);
    let corner = Vector3::new(far, far, 0.);
    let surface = NurbsSurface::new(
        KnotVector::bezier(1).expect("degree one"),
        KnotVector::bezier(1).expect("degree one"),
        [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
            .map(|(x, y)| Point3::new(x, y, 0.) + corner)
            .to_vec(),
        None,
    )
    .expect("a bilinear patch");
    let placement = Isometry3::from_translation(-corner);
    let uv = Point2::new(0.3, 0.7);
    let local = surface.point(uv);
    let placed = placement * local;
    let error = (placed - Point3::new(uv.x, uv.y, 0.)).abs().max_element();
    let size = rounding::size_of([local, placement.translation, placed]);
    assert!(error <= rounding::of(size), "{error}");
    assert!(error > rounding::of(rounding::size_of([placed])), "{error}");
}
