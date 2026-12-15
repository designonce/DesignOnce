/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The surface and placed-geometry parts of the contract in src/geometry/CONTRACT.md.

use std::sync::Arc;

use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::FrameMode;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Line;
use golf_core::geometry::MAX_DEPTH;
use golf_core::geometry::Offset;
use golf_core::geometry::OffsetOptions;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Torus;
use golf_core::geometry::TurnedOver;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::MeshTolerance;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// `curve` under `depth` maps that keep its parameter, so `depth` deeper.
fn mapped(mut curve: Curve<Vector2>, depth: u8) -> Curve<Vector2> {
    for _ in 0..depth {
        let span = curve.span();
        let identity = golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., span, span], 1, false)
                .expect("linear knots"),
            vec![
                golf_spaces::Vector1::new(0.),
                golf_spaces::Vector1::new(span),
            ],
            None,
        )
        .expect("two points");
        curve = Curve::Mapped(
            golf_core::geometry::Mapped::new(curve, identity).expect("under the limit"),
        );
    }
    curve
}

/// An extrusion one deeper than its section, a line `depth - 1` deep.
fn extrusion_of_depth(depth: u8) -> Surface {
    let section = mapped(
        Curve::Line(Line::new(4.).expect("the length is positive")),
        depth - 1,
    );
    Surface::Extrusion(Box::new(
        golf_core::geometry::Extrusion::new(section, Isometry2::IDENTITY)
            .expect("the extrusion is within the depth limit"),
    ))
}

#[test]
fn placed_geometry_shares_storage_and_keeps_depth_through_movement() {
    let original = Placed::new(extrusion_of_depth(2), golf_spaces::Rigid::IDENTITY);
    let placement = golf_spaces::Rigid::new(Isometry3::from_parts(
        Vector3::new(3., 4., 5.),
        golf_spaces::real::rotation3(Vector3::X, std::f64::consts::FRAC_PI_2),
    ))
    .expect("finite placement");
    let moved = original.moved(placement).expect("finite move");
    let borrowed = original.as_ref().moved(placement).expect("finite move");
    assert!(Arc::ptr_eq(&original.geometry, &moved.geometry));
    assert!(std::ptr::eq(borrowed.geometry, original.as_geometry()));
    assert_eq!(original.depth(), 2);
    assert_eq!(moved.depth(), 2);
    assert_eq!(borrowed.depth(), 2);
    let uv = UVmm::new(2., 3.);
    assert_eq!(moved.point(uv), placement * original.point(uv));
    assert_eq!(borrowed.point(uv), moved.point(uv));
    assert_eq!(borrowed.normal(uv), moved.normal(uv));
    let rebuilt = Placed::from_storage(original.geometry.clone(), placement);
    assert_eq!(rebuilt.depth(), 2);
    assert_eq!(rebuilt.point(uv), moved.point(uv));
}

#[test]
fn borrowed_curve_placements_compose_without_copying_geometry_or_changing_parameters() {
    const FRAME_ROUNDING: f64 = 1e-12;
    let first = golf_spaces::Rigid::new(Isometry3::from_parts(
        Vector3::new(3., 4., 5.),
        golf_spaces::real::rotation3(Vector3::X, std::f64::consts::FRAC_PI_2),
    ))
    .expect("finite placement");
    let second = golf_spaces::Rigid::new(Isometry3::from_parts(
        Vector3::new(-1., 2., 3.),
        golf_spaces::real::rotation3(Vector3::Z, std::f64::consts::FRAC_PI_2),
    ))
    .expect("finite placement");
    let curves = [
        SpaceCurve::free(
            Curve::Line(Line::new(4.).expect("the span is positive")),
            golf_spaces::Rigid::new(Isometry3::from_translation(Vector3::X))
                .expect("finite placement"),
        ),
        circle_on_a_cylinder().1,
    ];
    for curve in curves {
        let original = curve.borrowed();
        let moved = original
            .moved(first)
            .expect("finite move")
            .moved(second)
            .expect("finite move");
        assert_eq!(moved.span(), original.span());
        assert_eq!(moved.period(), original.period());
        assert_eq!(moved.depth(), original.depth());
        assert!(!moved.same_curve(&original));
        match (original, moved) {
            (
                golf_core::geometry::SpaceCurveRef::Free(a),
                golf_core::geometry::SpaceCurveRef::Free(b),
            ) => {
                assert!(std::ptr::eq(a.geometry, b.geometry));
            }
            (
                golf_core::geometry::SpaceCurveRef::OnSurface {
                    surface: a,
                    pcurve: ap,
                    ..
                },
                golf_core::geometry::SpaceCurveRef::OnSurface {
                    surface: b,
                    pcurve: bp,
                    ..
                },
            ) => {
                assert!(std::ptr::eq(a.geometry, b.geometry));
                assert!(std::ptr::eq(ap, bp));
            }
            _ => panic!("moving a curve preserves its representation"),
        }
        for u in [-1., 0., 1., curve.span(), curve.span() + 1.] {
            let expected = second * (first * original.point(Umm(u)));
            let tangent = second.rotation() * (first.rotation() * original.tangent(Umm(u)));
            assert!((moved.point(Umm(u)) - expected).length() <= FRAME_ROUNDING);
            assert!((moved.tangent(Umm(u)) - tangent).length() <= FRAME_ROUNDING);
        }
        let point = moved.point(Umm(1.));
        let projected = moved
            .project(&point, Some(Umm(1.)))
            .expect("the moved curve projects its own point");
        assert!((projected.0 - 1.).abs() <= FRAME_ROUNDING);
    }
}

#[test]
fn placed_identity_requires_shared_geometry_and_exact_transform() {
    let surface = Arc::new(Surface::Cylinder(
        Cylinder::new(2.).expect("the radius is positive"),
    ));
    let placement = golf_spaces::Rigid::new(Isometry3::from_parts(
        Vector3::new(3., 4., 5.),
        golf_spaces::real::rotation3(Vector3::X, std::f64::consts::FRAC_PI_2),
    ))
    .expect("finite placement");
    let a = Placed::from_storage(surface.clone(), placement);
    let shared = Placed::from_storage(surface.clone(), placement);
    let borrowed = Placed::borrowing(surface.as_ref(), placement);
    assert!(a.same_geometry(&shared));
    assert!(a.same_geometry(&borrowed));
    assert!(a.same_geometry(&a.borrowed()));
    assert!(borrowed.same_geometry(&a));
    assert!(!a.same_geometry(&Placed::new(surface.as_ref().clone(), placement)));
    let translated = Placed::from_storage(
        surface.clone(),
        golf_spaces::Rigid::new(Isometry3::from_translation(Vector3::Z) * *placement.raw())
            .expect("finite placement"),
    );
    assert!(!a.same_geometry(&translated));
    let rotated = Placed::from_storage(
        surface.clone(),
        golf_spaces::Rigid::new(
            *placement.raw()
                * Isometry3::from_parts(
                    Vector3::ZERO,
                    golf_spaces::real::rotation3(Vector3::Z, std::f64::consts::FRAC_PI_2),
                ),
        )
        .expect("finite placement"),
    );
    assert!(!a.same_geometry(&rotated));
    let shifted = Placed::from_storage(
        surface.clone(),
        golf_spaces::Rigid::new(Isometry3::from_parts(
            placement.translation() + Vector3::new(f64::EPSILON * 4., 0., 0.),
            placement.rotation(),
        ))
        .expect("finite placement"),
    );
    assert!(!a.same_geometry(&shifted));
}

#[test]
fn shared_and_borrowed_curve_comparisons_preserve_support_and_parameter_identity() {
    let (surface, curve) = circle_on_a_cylinder();
    let cloned = curve.clone();
    assert!(curve.same_curve(&cloned));
    assert!(curve.borrowed().same_curve(&cloned.borrowed()));
    let independent = SpaceCurve::on_surface(
        surface.clone(),
        match &curve {
            SpaceCurve::OnSurface { pcurve, .. } => pcurve.as_ref().clone(),
            SpaceCurve::Free(_) => panic!("the fixture uses a supported curve"),
        },
    )
    .expect("the pcurve is within the nesting limit");
    assert!(!curve.same_curve(&independent));
    assert!(!curve.borrowed().same_curve(&independent.borrowed()));
    let SpaceCurve::OnSurface { pcurve, depth, .. } = &curve else {
        panic!("the fixture uses a supported curve");
    };
    let same_support =
        SpaceCurve::on_surface_at_depth(Arc::new(surface.as_ref().clone()), pcurve.clone(), *depth)
            .expect("zero-origin pcurve");
    assert!(curve.same_curve(&same_support));
    let least = surface.depth() + 1;
    assert_eq!(
        SpaceCurve::on_surface_at_depth(
            Arc::new(surface.as_ref().clone()),
            pcurve.clone(),
            least - 1
        )
        .map(|_| ()),
        Err(GeometryError::ShallowDepth {
            depth: least - 1,
            least
        })
    );
    let rebuilt_support = SpaceCurve::on_surface_at_depth(
        Arc::new(Placed::new(surface.as_geometry().clone(), surface.isometry)),
        pcurve.clone(),
        *depth,
    )
    .expect("zero-origin pcurve");
    assert!(!curve.same_curve(&rebuilt_support));
    let movement =
        golf_spaces::Rigid::new(Isometry3::from_translation(Vector3::Z)).expect("finite placement");
    let moved = match &curve {
        SpaceCurve::OnSurface { pcurve, depth, .. } => SpaceCurve::on_surface_at_depth(
            Arc::new(surface.moved(movement).expect("finite move")),
            pcurve.clone(),
            *depth,
        )
        .expect("zero-origin pcurve"),
        SpaceCurve::Free(_) => panic!("the fixture uses a supported curve"),
    };
    assert!(!curve.same_curve(&moved));
    assert!(!curve.borrowed().same_curve(&moved.borrowed()));
    let free = SpaceCurve::free(
        Curve::Line(Line::new(2.).expect("the span is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    assert!(free.same_curve(&free.clone()));
    assert!(free.borrowed().same_curve(&free.borrowed()));
    let moved_free: SpaceCurve = match &free {
        SpaceCurve::Free(placed) => {
            SpaceCurve::Free(Arc::new(placed.moved(movement).expect("finite move")))
        }
        SpaceCurve::OnSurface { .. } => panic!("the fixture uses a free curve"),
    };
    assert!(!free.same_curve(&moved_free));
    let made_apart = SpaceCurve::free(
        Curve::Line(Line::new(2.).expect("the span is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    assert!(!free.same_curve(&made_apart));
    assert!(!free.same_curve(&curve));
}

#[test]
fn placed_surfaces_evaluate_borrowed_and_shared_geometry_in_the_same_frame() {
    const PLACEMENT_ROUNDING: f64 = 64. * f64::EPSILON;
    const EXPECTED_POINT: Point3 = Point3::new(5., 1., 5.);
    let surface = Arc::new(Surface::Cylinder(
        Cylinder::new(2.).expect("the radius is positive"),
    ));
    let transform = golf_spaces::Rigid::new(Isometry3::from_parts(
        Point3::new(3., 4., 5.),
        golf_spaces::real::rotation3(Vector3::X, std::f64::consts::FRAC_PI_2),
    ))
    .expect("finite placement");
    let shared = Placed::from_storage(surface.clone(), transform);
    let borrowed = Placed::borrowing(surface.as_ref(), transform);
    let owned = Placed::new(surface.as_ref().clone(), transform);
    let uv = UVmm::new(0., 3.);
    for (point, normal, projected) in [
        (
            shared.point(uv),
            shared.normal(uv),
            shared.project(&EXPECTED_POINT, None),
        ),
        (
            borrowed.point(uv),
            borrowed.normal(uv),
            borrowed.project(&EXPECTED_POINT, None),
        ),
        (
            owned.as_ref().point(uv),
            owned.as_ref().normal(uv),
            owned.as_ref().project(&EXPECTED_POINT, None),
        ),
    ] {
        assert!((point - EXPECTED_POINT).length() <= PLACEMENT_ROUNDING);
        assert_eq!(normal, Vector3::X);
        assert!(
            (projected.expect("the cylinder projects its own point").0 - uv.0).length()
                <= PLACEMENT_ROUNDING
        );
    }
    assert_eq!(
        shared.point_and_derivatives(uv),
        borrowed.point_and_derivatives(uv)
    );
    assert_eq!(
        shared.point_and_derivatives(uv),
        owned.point_and_derivatives(uv)
    );
    assert_eq!(
        shared.normal_at(EXPECTED_POINT),
        borrowed.normal_at(EXPECTED_POINT)
    );
}

#[test]
fn a_cylinders_spacing_is_its_closed_form_round_and_unlimited_along() {
    // A chord over `h` of a radius 10 circle sags `h²/80`, so 0.01 allows `h = √0.8`.
    let cylinder = Surface::Cylinder(Cylinder::new(10.).expect("the radius is positive"));
    let spacing = cylinder.spacing(
        UVmm::new(0., 0.),
        UVmm::new(20., 5.),
        &MeshTolerance::new(0.01, 0.),
    );
    assert!(spacing.error.is_proven());
    assert_eq!(spacing.value, [0.8f64.sqrt(), f64::INFINITY]);
}

#[test]
fn a_nurbs_side_collapsed_within_rounding_is_spaced_by_its_bend_not_its_angle() {
    // A quarter cone: a line from its apex to the rim turned a quarter, the apex's row of control
    // points apart only by rounding, as a turn leaves a point on its axis.
    let (r, w) = (10., core::f64::consts::FRAC_1_SQRT_2);
    let apex = [(0., 0.), (1e-15, 1e-15), (0., 1e-15)];
    let rim = [(r, 0.), (r, r), (0., r)];
    let points = apex
        .iter()
        .map(|&(x, y)| Point3::new(x, y, 0.))
        .chain(rim.iter().map(|&(x, y)| Point3::new(x, y, 5.)))
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("quadratic knots"),
        points,
        Some(vec![1., w, 1., 1., w, 1.]),
    )
    .expect("one weight per control point");
    let (surface, _) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the cone has area");
    let (min, max) = surface.spline().domain();
    let surface = Surface::Nurbs(surface);
    let (lo, hi) = (UVmm::new(min.x, min.y), UVmm::new(min.x, max.y));
    let tolerance = MeshTolerance::new(0.01, 0.2);
    let [_, uv, vv] = surface.second_bounds(lo, hi).value;
    let spacing = surface.spacing(lo, hi, &tolerance);
    assert_eq!(spacing.value[1], (8. * tolerance.chord / (vv + uv)).sqrt());
}

#[test]
fn a_nurbs_side_collapsed_within_its_points_rounding_far_from_the_origin_sets_no_angle_step() {
    // The quarter cone above, a million from the origin and not moved back to it: its apex's
    // control points are apart by less than the rounding of their coordinates, though by more than
    // the rounding of the surface's speeds.
    let (r, w, far) = (10., core::f64::consts::FRAC_1_SQRT_2, 1e6);
    let apex = [(0., 0.), (1e-9, 1e-9), (0., 1e-9)];
    let rim = [(r, 0.), (r, r), (0., r)];
    let points = apex
        .iter()
        .map(|&(x, y)| Point3::new(far + x, far + y, 0.))
        .chain(rim.iter().map(|&(x, y)| Point3::new(far + x, far + y, 5.)))
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("quadratic knots"),
        points,
        Some(vec![1., w, 1., 1., w, 1.]),
    )
    .expect("one weight per control point");
    let surface = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs));
    let (lo, hi) = (UVmm::new(0., 0.), UVmm::new(0., 1.));
    let tolerance = MeshTolerance::new(0.01, 0.2);
    let [_, uv, vv] = surface.second_bounds(lo, hi).value;
    let spacing = surface.spacing(lo, hi, &tolerance);
    assert_eq!(spacing.value[1], (8. * tolerance.chord / (vv + uv)).sqrt());
}

#[test]
fn a_surface_s_spacing_takes_at_most_most_steps_across_its_box_and_says_how_far_past() {
    let sphere = Surface::Sphere(Sphere::new(4.).expect("the radius is positive"));
    let (lo, hi) = (UVmm::new(0., -5.), UVmm::new(12., 5.));
    let tolerance = MeshTolerance::new(1e-20, 0.);
    let spacing = sphere.spacing(lo, hi, &tolerance);
    let most = golf_core::geometry::MOST_STEPS as f64;
    assert_eq!(spacing.value, [12. / most, 10. / most]);
    assert!(spacing.error.bound() > 0.);
}

#[test]
fn an_offsets_spacing_floored_past_its_longest_side_is_not_proven() {
    let (base, _, range) = parabolic_offset_base(false);
    let offset = golf_core::geometry::offset_surface(base, 0.05, range, &OffsetOptions::default())
        .expect("a regular offset of the parabola");
    let [lo, hi] = offset.domain;
    let surface = offset.surface.as_geometry();
    // The offset's speeds have a proven bound, so a step by the longest side alone is proven,
    // until the floor of `MOST_STEPS` steps takes it past that side.
    let side = |max_length: f64| MeshTolerance {
        max_length,
        ..MeshTolerance::new(0.5, 0.)
    };
    assert!(surface.spacing(lo, hi, &side(0.1)).error.is_proven());
    let floored = surface.spacing(lo, hi, &side(1e-9));
    let most = golf_core::geometry::MOST_STEPS as f64;
    assert_eq!(
        floored.value,
        [hi.u() - lo.u(), hi.v() - lo.v()].map(|span| span / most)
    );
    assert!(!floored.error.is_proven());
}

#[test]
fn an_offsets_spacing_by_angle_rests_on_sampled_speeds_and_is_not_proven() {
    let (base, _, range) = parabolic_offset_base(false);
    let offset = golf_core::geometry::offset_surface(base, 0.05, range, &OffsetOptions::default())
        .expect("a regular offset of the parabola");
    let [lo, hi] = offset.domain;
    let surface = offset.surface.as_geometry();
    assert!(
        surface
            .spacing(lo, hi, &MeshTolerance::new(0.01, 0.))
            .error
            .is_proven()
    );
    assert!(
        !surface
            .spacing(lo, hi, &MeshTolerance::new(0.01, 0.2))
            .error
            .is_proven()
    );
}

#[test]
fn a_spheres_bounds_hold_at_sampled_points() {
    let sphere = Surface::Sphere(Sphere::new(4.).expect("the radius is positive"));
    let (lo, hi) = (UVmm::new(0., -5.), UVmm::new(12., 5.));
    let bounds = sphere.second_bounds(lo, hi);
    assert!(bounds.error.is_proven());
    let h = 1e-4;
    for i in 0..=20 {
        for j in 0..=20 {
            let at = UVmm::new(12. * i as f64 / 20., -5. + 10. * j as f64 / 20.);
            let [su, sv] = sphere.derivatives(at);
            let [su_u, sv_u] = sphere.derivatives(UVmm::new(at.u() + h, at.v()));
            let [_, sv_v] = sphere.derivatives(UVmm::new(at.u(), at.v() + h));
            let measured = [
                ((su_u - su) / h).length(),
                ((sv_u - sv) / h).length(),
                ((sv_v - sv) / h).length(),
            ];
            for (k, (m, b)) in measured.iter().zip(bounds.value).enumerate() {
                assert!(*m <= b + 1e-3, "{k}: {m} over {b}");
            }
        }
    }
}

#[test]
fn a_spline_revolutions_bounds_are_proven_and_hold_at_sampled_points() {
    // A wavy cubic, placed off the axis and turned about it.
    let profile = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 0.4, 1.5, 3., 3., 3., 3.], 3, false)
            .expect("clamped cubic knots"),
        [
            (0., 0.),
            (3., 0.5),
            (0.5, 1.5),
            (4., 2.),
            (1., 3.),
            (2., 4.),
        ]
        .map(|(x, z)| Vector2::new(x, z))
        .to_vec(),
        None,
    )
    .expect("a control point for each basis function");
    let profile =
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(profile).expect("the profile has size"));
    let revolution =
        golf_core::geometry::Revolution::new(profile, Isometry2::translation(1.5, -1.))
            .expect("the profile is off the axis");
    let turn = core::f64::consts::TAU * revolution.u_scale();
    let surface = Surface::Revolution(Box::new(revolution));
    // Part of the profile, across a knot.
    let (lo, hi) = (UVmm::new(0., 0.2), UVmm::new(turn, 1.1));
    let bounds = surface.second_bounds(lo, hi);
    assert!(bounds.error.is_proven());
    let h = 1e-5;
    for i in 0..=20 {
        for j in 0..=20 {
            let at = UVmm::new(
                lo.u() + (hi.u() - lo.u()) * f64::from(i) / 20.,
                lo.v() + (hi.v() - lo.v() - h) * f64::from(j) / 20.,
            );
            let [su, sv] = surface.derivatives(at);
            let [su_u, sv_u] = surface.derivatives(UVmm::new(at.u() + h, at.v()));
            let [_, sv_v] = surface.derivatives(UVmm::new(at.u(), at.v() + h));
            let measured = [
                ((su_u - su) / h).length(),
                ((sv_u - sv) / h).length(),
                ((sv_v - sv) / h).length(),
            ];
            for (k, (m, b)) in measured.iter().zip(bounds.value).enumerate() {
                assert!(*m <= b + 1e-3, "{k}: {m} over {b}");
            }
        }
    }
}

/// The circle at height 2 round a radius 3 cylinder, as a straight pcurve along `u`.
fn circle_on_a_cylinder() -> (Arc<Placed<Surface>>, SpaceCurve) {
    let cylinder = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(3.).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let pcurve = Pcurve::new(
        Curve::Line(Line::new(6. * core::f64::consts::PI).expect("the length is positive")),
        golf_spaces::Rigid::new(Isometry2::translation(0., 2.)).expect("finite pcurve placement"),
    );
    let curve =
        SpaceCurve::on_surface(cylinder.clone(), pcurve).expect("one deep is within the limit");
    (cylinder, curve)
}

#[test]
fn a_curve_on_a_surface_lies_on_it_and_projects_back() {
    let (_, curve) = circle_on_a_cylinder();
    assert_eq!(curve.depth(), 1);
    let quarter = Umm(1.5 * core::f64::consts::PI);
    let p = curve.point(quarter);
    assert!((p - Point3::new(0., 3., 2.)).length() <= 1e-12);
    let back = curve
        .project(&p, None)
        .expect("a curve on a cylinder projects");
    assert!((back.0 - quarter.0).abs() <= 1e-9);
    assert!((curve.tangent(quarter).length() - 1.).abs() <= 1e-12);
}

#[test]
fn geometry_past_the_depth_limit_is_refused() {
    let deep = Placed::new(extrusion_of_depth(MAX_DEPTH), golf_spaces::Rigid::IDENTITY);
    assert_eq!(deep.depth(), MAX_DEPTH);
    let pcurve = Pcurve::new(
        Curve::Line(Line::new(1.).expect("the length is positive")),
        golf_spaces::Rigid::new(Isometry2::translation(0., 0.)).expect("finite pcurve placement"),
    );
    assert_eq!(
        SpaceCurve::on_surface(Arc::new(deep), pcurve).map(|c| c.depth()),
        Err(GeometryError::Depth(MAX_DEPTH + 1))
    );
}

#[test]
fn a_cone_steep_enough_collapses_to_a_cylinder() {
    // Over heights within 10, a half angle of 1e-7 changes the radius by at most 1e-6.
    let cone = Surface::Cone(Cone::new(5., 1e-7).expect("the half angle is valid"));
    let (simpler, apart) = cone.collapsed(2e-5, (-10., 10.)).expect("steep enough");
    assert!(matches!(simpler, Surface::Cylinder(_)));
    // Within a tenth of the tolerance.
    assert!(apart <= 2e-6);
    assert!(cone.collapsed(1e-6, (-10., 10.)).is_none());
}

/// How near a loft's derivatives must be to its differences over a step of 1e-6, relative to their
/// size.
const LOFT_SLOPE: f64 = 1e-6;
/// How near a projected point's parameters must be to where it was made.
const LOFT_PROJECTED: f64 = 1e-9;

fn loft_sections() -> Vec<golf_core::geometry::LoftSection> {
    [(0., 4.), (4., 2.), (9., 6.)]
        .into_iter()
        .map(|(z, radius)| {
            let c = golf_core::geometry::Circle::full(radius).expect("the radius is positive");
            golf_core::geometry::LoftSection {
                curve: Curve::Circle(c),
                isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
                    .expect("finite section placement"),
                range: (0., Curve::<Vector3>::Circle(c).span()),
            }
        })
        .collect()
}

#[test]
fn a_lofts_point_derivatives_and_projection_agree() {
    let span = 8. * core::f64::consts::PI;
    let v = vec![0., 4., 9.];
    // Three sections take one quadratic span, with no inner knots.
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 9., 9., 9.], 2, false)
        .expect("clamped quadratic knots");
    let matrix = nalgebra::DMatrix::from_fn(3, 3, |j, k| knots.basis_values(v[j])[k]);
    let spline = golf_core::geometry::LoftSpline {
        knots,
        inverse: matrix
            .try_inverse()
            .expect("the basis is independent at the sections"),
    };
    let loft = golf_core::geometry::Loft::new(loft_sections(), v, span, true, Some(spline))
        .expect("the sections are apart");
    let surface = Surface::Loft(Box::new(loft));
    assert_eq!(surface.periods(), [Some(span), None]);
    let h = 1e-6;
    for (u, v) in [(1., 0.5), (6., 4.), (11., 8.5)] {
        let at = UVmm::new(u, v);
        let [su, sv] = surface.derivatives(at);
        let du =
            (surface.point(UVmm::new(u + h, v)) - surface.point(UVmm::new(u - h, v))) / (2. * h);
        let dv =
            (surface.point(UVmm::new(u, v + h)) - surface.point(UVmm::new(u, v - h))) / (2. * h);
        assert!((su - du).length() <= LOFT_SLOPE * su.length().max(1.));
        assert!((sv - dv).length() <= LOFT_SLOPE * sv.length().max(1.));
        let back = surface
            .project(&surface.point(at), Some(at))
            .expect("the point is on the loft");
        assert!((back.u() - u).abs() <= LOFT_PROJECTED && (back.v() - v).abs() <= LOFT_PROJECTED);
    }
    // Past the first and last sections, where it runs on straight.
    for (u, v) in [(1., -1.5), (11., 10.5)] {
        let [_, sv] = surface.derivatives(UVmm::new(u, v));
        let dv =
            (surface.point(UVmm::new(u, v + h)) - surface.point(UVmm::new(u, v - h))) / (2. * h);
        assert!(
            (sv - dv).length() <= LOFT_SLOPE * sv.length().max(1.),
            "{sv:?} against {dv:?}"
        );
    }
    // Exactly each section at its `v`.
    let p = surface.point(UVmm::new(span / 4., 4.));
    assert!((p - Point3::new(0., 2., 4.)).length() <= 1e-12);
}

/// How far a second difference over a step of 1e-4 may be past a bound on the second derivative,
/// relative to the bound and absolutely, by the step and rounding.
const SECOND_DIFFERENCED: (f64, f64) = (1e-3, 1e-6);

#[test]
fn a_loft_from_an_arc_to_a_line_has_proven_bounds_on_its_second_derivatives() {
    let arc = golf_core::geometry::Circle::new(4., core::f64::consts::FRAC_PI_2)
        .expect("a quarter arc is valid");
    let (line, along) = Line::between(&Point3::new(3., -3., 10.), &Point3::new(3., 3., 10.))
        .expect("the ends are apart");
    let length = Curve::<Vector3>::Circle(arc).span();
    let sections = vec![
        golf_core::geometry::LoftSection {
            curve: Curve::Circle(arc),
            isometry: golf_spaces::Rigid::new(Isometry3::rotation(
                Vector3::Z * -core::f64::consts::FRAC_PI_4,
            ))
            .expect("finite section placement"),
            range: (0., length),
        },
        golf_core::geometry::LoftSection {
            curve: Curve::Line(line),
            isometry: golf_spaces::Rigid::new(along).expect("finite section placement"),
            range: (0., line.length()),
        },
    ];
    let loft = golf_core::geometry::Loft::new(sections, vec![0., 10.], length, false, None)
        .expect("the sections are apart");
    let surface = Surface::Loft(Box::new(loft));
    let (lo, hi) = (UVmm::new(0., 0.), UVmm::new(length, 10.));
    let bounds = surface.second_bounds(lo, hi);
    assert!(bounds.error.is_proven());
    // Second differences on a grid inside the face stay within the bounds.
    let (h, (share, floor)) = (1e-4, SECOND_DIFFERENCED);
    for i in 1..20 {
        for j in 1..20 {
            let at = UVmm::new(length * i as f64 / 20., 10. * j as f64 / 20.);
            let p = |du: f64, dv: f64| surface.point(UVmm::new(at.u() + du, at.v() + dv));
            let suu = (p(h, 0.) - p(0., 0.) * 2. + p(-h, 0.)).length() / (h * h);
            let suv = (p(h, h) - p(h, -h) - p(-h, h) + p(-h, -h)).length() / (4. * h * h);
            let svv = (p(0., h) - p(0., 0.) * 2. + p(0., -h)).length() / (h * h);
            for (k, found) in [suu, suv, svv].into_iter().enumerate() {
                assert!(
                    found <= bounds.value[k] * (1. + share) + floor,
                    "{found} past {:?} at {at:?}",
                    bounds.value
                );
            }
        }
    }
}

#[test]
fn a_box_across_the_end_of_a_periodic_nurbs_holds_the_bend_just_past_its_start() {
    // A closed quadratic profile, smooth across its seam, that turns sharply just after its start
    // and runs straight into its end, swept 3 up.
    let profile = [
        (2., 0.),
        (2., 0.3),
        (1.2, 1.),
        (-2., 1.),
        (2., -0.6),
        (2., -0.3),
        (2., 0.),
    ];
    let net = profile
        .iter()
        .flat_map(|&(x, y)| [Point3::new(x, y, 0.), Point3::new(x, y, 3.)])
        .collect::<Vec<_>>();
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 2., 3., 4., 5., 5., 5.], 2, true)
            .expect("closed quadratic knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots"),
        net,
        None,
    )
    .expect("one point per control point");
    let (surface, _) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the surface has size");
    let surface = Surface::Nurbs(surface);
    let period = surface.periods()[0].expect("the profile closes");
    let (min, max) = match &surface {
        Surface::Nurbs(n) => n.spline().domain(),
        _ => unreachable!("a NURBS surface"),
    };
    // A tenth of the period either side of the end.
    let (lo, hi) = (
        UVmm::new(max.x - period / 10., min.y),
        UVmm::new(max.x + period / 10., max.y),
    );
    let bound = surface.second_bounds(lo, hi);
    assert!(bound.error.is_proven());
    // |S_uu| sampled over the box, past the end by the surface's own wrapping.
    let steps = 400;
    let h = (hi.u() - lo.u()) / steps as f64;
    let sampled = (0..steps)
        .map(|k| {
            let u = lo.u() + h * k as f64;
            let at = |u: f64| surface.derivatives(UVmm::new(u, min.y))[0];
            ((at(u + h / 10.) - at(u)) / (h / 10.)).length()
        })
        .fold(0., f64::max);
    // The start's span bends at a constant rate, which the bound is exactly; the differences
    // carry rounding.
    assert!(
        bound.value[0] >= sampled * (1. - DIFFERENCED),
        "{} is under {sampled}",
        bound.value[0]
    );
}

/// How much, relative to it, a second derivative found by differences may exceed its true value.
const DIFFERENCED: f64 = 1e-9;

#[test]
fn a_point_and_its_derivatives_together_are_each_on_its_own() {
    let profile = {
        let (line, isometry) = Line::between(
            &golf_spaces::Point2::new(2., -1.),
            &golf_spaces::Point2::new(3., 2.),
        )
        .expect("the ends are apart");
        golf_core::geometry::Revolution::new(Curve::Line(line), isometry).expect("off the axis")
    };
    let surfaces = [
        Surface::Cylinder(Cylinder::new(3.).expect("the radius is positive")),
        Surface::Cone(Cone::new(2., 0.4).expect("the cone is valid")),
        Surface::Sphere(Sphere::new(2.).expect("the radius is positive")),
        Surface::Torus(golf_core::geometry::Torus::new(5., 1.5).expect("the torus is valid")),
        Surface::Revolution(Box::new(profile)),
    ];
    for surface in &surfaces {
        for uv in [
            UVmm::new(0.3, 0.2),
            UVmm::new(-4.1, 1.7),
            UVmm::new(11.5, -0.6),
        ] {
            assert_eq!(
                surface.point_and_derivatives(uv),
                (surface.point(uv), surface.derivatives(uv)),
                "{surface:?} at {uv:?}"
            );
        }
    }
}

#[test]
fn a_surfaces_speed_bound_is_proven_where_its_speeds_have_closed_forms() {
    let (lo, hi) = (UVmm::new(0., 0.), UVmm::new(5., 3.));
    let cylinder = Surface::Cylinder(Cylinder::new(3.).expect("the radius is positive"));
    let speed = cylinder.speed_bound(lo, hi);
    assert!(speed.error.is_proven());
    assert_eq!(speed.value, 1.);
    // `|S_u|` is the radius over the radius at `v = 0`, largest at the top; `|S_v|` the length
    // along a ruling per unit of height.
    let cone = Surface::Cone(Cone::new(2., 0.4).expect("the cone is valid"));
    let speed = cone.speed_bound(lo, hi);
    let slope = 0.4f64.tan();
    let expected = ((2. + 3. * slope) / 2.).max((1. + slope * slope).sqrt());
    assert!(speed.error.is_proven());
    assert!(
        (speed.value - expected).abs() <= SPEED_ROUNDING,
        "{speed:?}"
    );
    // A loft's speeds are sampled.
    let loft =
        golf_core::geometry::Loft::new(loft_sections()[..2].to_vec(), vec![0., 4.], 8., true, None)
            .expect("the sections are apart");
    assert!(
        !Surface::Loft(Box::new(loft))
            .speed_bound(lo, hi)
            .error
            .is_proven()
    );
}

/// How near a closed form of a speed bound must be to its value.
const SPEED_ROUNDING: f64 = 1e-15;

#[test]
fn a_revolutions_second_bounds_are_estimated() {
    let (line, isometry) = Line::between(
        &golf_spaces::Point2::new(2., -1.),
        &golf_spaces::Point2::new(3., 2.),
    )
    .expect("the ends are apart");
    let revolution =
        golf_core::geometry::Revolution::new(Curve::Line(line), isometry).expect("off the axis");
    let surface = Surface::Revolution(Box::new(revolution));
    let (lo, hi) = (UVmm::new(0., 0.), UVmm::new(1., 1.));
    assert!(!surface.second_bounds(lo, hi).error.is_proven());
}

#[test]
fn a_mesh_patch_is_measured_by_its_triangles_and_its_normal_is_its_nearest_triangles() {
    // A unit square in z = 0 and a unit triangle standing up from its far side.
    let points = vec![
        Point3::new(0., 0., 0.),
        Point3::new(1., 0., 0.),
        Point3::new(1., 1., 0.),
        Point3::new(0., 1., 0.),
        Point3::new(0., 1., 1.),
    ];
    let facets = golf_facets::FacetBody::new(points, vec![[0, 1, 2], [0, 2, 3], [3, 2, 4]])
        .expect("the triangles index the points");
    let patch = golf_core::geometry::MeshPatch::new(facets);
    assert_eq!(patch.area(), 1.5);
    let surface = Surface::Mesh(Arc::new(patch));
    for (p, normal) in [
        (Point3::new(0.7, 0.2, 0.), Vector3::Z),
        (Point3::new(0.2, 1., 0.5), -Vector3::Y),
    ] {
        let uv = surface.project(&p, None).expect("a mesh projects");
        assert!((surface.point(uv) - p).length() <= MESH_ROUNDING, "{uv:?}");
        let [su, sv] = surface.derivatives(uv);
        assert!(
            (su.cross(sv) - normal).length() <= MESH_ROUNDING,
            "{su:?} {sv:?}"
        );
    }
}

/// How near a mesh patch's point and normal must be to the triangle's: rounding.
const MESH_ROUNDING: f64 = 1e-15;

#[test]
fn a_nurbs_cylinder_is_recognised_within_a_tenth_of_the_tolerance_as_an_estimate() {
    // A quarter of the tube of radius 2, 3 high, as a rational quadratic swept straight up.
    let net = [(2., 0.), (2., 2.), (0., 2.)]
        .into_iter()
        .flat_map(|(x, y)| [Point3::new(x, y, 0.), Point3::new(x, y, 3.)])
        .collect::<Vec<_>>();
    let weights = [1., core::f64::consts::FRAC_1_SQRT_2, 1.]
        .into_iter()
        .flat_map(|w| [w, w])
        .collect::<Vec<_>>();
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("clamped quadratic knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots"),
        net,
        Some(weights),
    )
    .expect("one point and weight per control point");
    let tolerance = 1e-6;
    let found = Surface::recognised(&nurbs, tolerance).expect("the tube is a cylinder");
    let Surface::Cylinder(cylinder) = found.surface else {
        panic!("{:?} is not a cylinder", found.surface);
    };
    assert!((cylinder.radius() - 2.).abs() <= tolerance / 10.);
    assert!(!found.apart.is_proven());
    assert!(found.apart.bound() <= tolerance / 10.);
}

/// A cubic arch from `(0, 0)` up over `(5, 6)` to `(10, 0)`, standardised, as an extrusion's
/// section.
fn arch() -> golf_core::geometry::Extrusion {
    let points = vec![
        golf_spaces::Point2::new(0., 0.),
        golf_spaces::Point2::new(3., 8.),
        golf_spaces::Point2::new(7., 8.),
        golf_spaces::Point2::new(10., 0.),
    ];
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("degree 3 is valid"),
        points,
        None,
    )
    .expect("four points make a cubic");
    let (section, placed) =
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("the arch has length");
    golf_core::geometry::Extrusion::new(Curve::Nurbs(section), placed).expect("one deep")
}

/// How far a point projected onto an extrusion may come back from where it was: the NURBS
/// section's projection settles to rounding.
const EXTRUSION_PROJECTION: f64 = 1e-12;

#[test]
fn an_extrusions_point_derivatives_and_projection_agree_at_any_height() {
    let extrusion = arch();
    let span = extrusion.section().span();
    let surface = Surface::from(extrusion.clone());
    for uv in [
        UVmm::new(0.3 * span, -40.),
        UVmm::new(0.7 * span, 0.),
        UVmm::new(0.5 * span, 1e4),
    ] {
        let flat = extrusion.placed() * extrusion.section().point(Umm(uv.u()));
        assert_eq!(surface.point(uv), Point3::new(flat.x, flat.y, uv.v()));
        let along = extrusion.placed().rotation() * extrusion.section().tangent(Umm(uv.u()));
        assert_eq!(
            surface.derivatives(uv),
            [Vector3::new(along.x, along.y, 0.), Vector3::Z]
        );
        // A point off the surface, along its normal, comes back to the same parameters.
        let [su, sv] = surface.derivatives(uv);
        let off = surface.point(uv) + su.cross(sv).normalize() * 0.5;
        let found = surface.project(&off, None).expect("the arch is not round");
        assert!(
            (found.0 - uv.0).length() <= EXTRUSION_PROJECTION * uv.0.length(),
            "{found:?} for {uv:?}"
        );
    }
    assert_eq!(surface.periods(), [None, None]);
}

#[test]
fn an_extrusions_bounds_are_proven_and_hold_at_sampled_points() {
    let arch = arch();
    let span = arch.section().span();
    let surface = Surface::from(arch);
    let (lo, hi) = (UVmm::new(0., -5.), UVmm::new(span, 5.));
    let bounds = surface.second_bounds(lo, hi);
    assert!(bounds.error.is_proven());
    assert_eq!(bounds.value[1..], [0., 0.]);
    assert!(!surface.costly_bounds());
    let h = 1e-4;
    for i in 0..20 {
        let at = UVmm::new(span * i as f64 / 20., 0.);
        let [su, _] = surface.derivatives(at);
        let [su_u, _] = surface.derivatives(UVmm::new(at.u() + h, 0.));
        let measured = ((su_u - su) / h).length();
        assert!(
            measured <= bounds.value[0] * (1. + DIFFERENCED),
            "{measured} over {:?}",
            bounds.value
        );
    }
    // The speed along the arch is bounded from its control points; an ellipse's has a closed form.
    let speed = surface.speed_bound(lo, hi);
    assert!(speed.error.is_proven());
    for i in 0..=20 {
        let [su, sv] = surface.derivatives(UVmm::new(span * i as f64 / 20., 0.));
        assert!(su.length() <= speed.value && sv.length() <= speed.value);
    }
    let ellipse = golf_core::geometry::Extrusion::new(
        Curve::Ellipse(golf_core::geometry::Ellipse::full(3., 2.).expect("the radii are positive")),
        Isometry2::IDENTITY,
    )
    .expect("one deep");
    let ellipse = Surface::from(ellipse);
    assert!(ellipse.speed_bound(lo, hi).error.is_proven());
    assert!(ellipse.second_bounds(lo, hi).error.is_proven());
}

/// A quarter of the circle of radius 2 about the origin in z = 0, from `+x` to `+y`, as a
/// rational quadratic.
fn quarter_circle() -> golf_core::nurbs::Spline<Vector3> {
    golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(2).expect("degree 2 is valid"),
        vec![
            Point3::new(2., 0., 0.),
            Point3::new(2., 2., 0.),
            Point3::new(0., 2., 0.),
        ],
        Some(vec![1., core::f64::consts::FRAC_1_SQRT_2, 1.]),
    )
    .expect("three points and weights make a quadratic")
}

/// How far a point moved along an extrusion's direction may be found from the surface: rounding.
const EXTRUDED_ROUNDING: f64 = 1e-12;

/// Whether `point` is on `found`, to rounding.
fn on(found: &golf_core::geometry::Recognised, point: Point3) -> bool {
    let local = found.isometry.inverse_transform_point(point);
    let uv = found
        .surface
        .project(&local, None)
        .expect("the point is not on an axis");
    (found.surface.point(uv) - local).length() <= EXTRUDED_ROUNDING * point.length().max(1.)
}

#[test]
fn a_profile_is_extruded_as_a_plane_a_cylinder_or_an_extrusion_without_end() {
    const TOLERANCE: f64 = 1e-6;
    let line = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(1).expect("degree 1 is valid"),
        vec![Point3::new(0., 0., 0.), Point3::new(10., 0., 5.)],
        None,
    )
    .expect("two points make a line");
    let plane = Surface::extruded(&line, Vector3::new(0., 0., 2.), TOLERANCE)
        .expect("the line is across the direction");
    assert!(matches!(plane.surface, Surface::Plane(_)), "{plane:?}");
    assert!(!plane.reversed);
    assert!(on(&plane, Point3::new(4., 0., 2. + 1e3)));

    let cylinder = Surface::extruded(&quarter_circle(), Vector3::new(0., 0., 3.), TOLERANCE)
        .expect("the arc is across the direction");
    let Surface::Cylinder(c) = &cylinder.surface else {
        panic!("{cylinder:?} is not a cylinder");
    };
    assert!((c.radius() - 2.).abs() <= TOLERANCE / 10.);
    // The arc turns from +x to +y, so the file's normal, its tangent across the direction, points
    // out, as the cylinder's does.
    assert!(!cylinder.reversed);
    assert!(on(&cylinder, Point3::new(0., 2., -50.)));

    // Seen along a direction tilted by 45° towards x, the circle is an ellipse of radii 2 and √2.
    let tilted = Surface::extruded(&quarter_circle(), Vector3::new(1., 0., 1.), TOLERANCE)
        .expect("the arc is across the direction");
    let Surface::Extrusion(e) = &tilted.surface else {
        panic!("{tilted:?} is not an extrusion");
    };
    let Curve::Ellipse(ellipse) = e.section() else {
        panic!("{:?} is not an ellipse", e.section());
    };
    let radii = [ellipse.x_radius(), ellipse.y_radius()];
    let (small, large) = (radii[0].min(radii[1]), radii[0].max(radii[1]));
    assert!((large - 2.).abs() <= TOLERANCE / 10., "{radii:?}");
    assert!(
        (small - core::f64::consts::SQRT_2).abs() <= TOLERANCE / 10.,
        "{radii:?}"
    );
    assert!(on(&tilted, Point3::new(2. + 300., 0., 300.)));

    // A profile that bends, whose second leg is far along the direction from its start.
    let bent = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 2., 2.], 1, false).expect("valid knots"),
        vec![
            Point3::new(0., 0., 0.),
            Point3::new(10., 0., 100.),
            Point3::new(20., 10., 100.),
        ],
        None,
    )
    .expect("three points make two legs");
    let extruded = Surface::extruded(&bent, Vector3::Z, TOLERANCE).expect("the legs are across z");
    assert!(
        matches!(extruded.surface, Surface::Extrusion(_)),
        "{extruded:?}"
    );
    assert!(!extruded.reversed);
    for z in [-1e3, 0., 105., 1e3] {
        assert!(on(&extruded, Point3::new(15., 5., z)), "at height {z}");
    }

    assert!(Surface::extruded(&line, Vector3::new(10., 0., 5.), TOLERANCE).is_err());
}

/// How far a singular point may be from its closed form, by rounding.
const SINGULAR_ROUNDING: f64 = 1e-14;

#[test]
fn a_surface_collapses_at_its_poles_apex_and_degenerate_sides() {
    let points = |surface: &Surface, tolerance: f64| surface.singular_points(tolerance);
    let near = |found: &[Point3], expected: &[Point3]| {
        assert_eq!(found.len(), expected.len(), "{found:?}");
        for (f, e) in found.iter().zip(expected) {
            assert!((f - e).length() <= SINGULAR_ROUNDING, "{f:?} is not {e:?}");
        }
    };
    let sphere = Surface::Sphere(Sphere::new(4.).expect("the radius is positive"));
    near(
        &points(&sphere, 1e-6),
        &[Point3::new(0., 0., -4.), Point3::new(0., 0., 4.)],
    );
    // Radius 2 at v = 0, narrowing by a half per unit down to its apex at v = -4.
    let cone = Surface::Cone(Cone::new(2., 0.5f64.atan()).expect("the cone is valid"));
    near(&points(&cone, 1e-6), &[Point3::new(0., 0., -4.)]);
    let cylinder = Surface::Cylinder(Cylinder::new(1.).expect("the radius is positive"));
    assert_eq!(points(&cylinder, 1e-6), Vec::<Point3>::new());
    // A bilinear patch whose side at u = 0 is 1e-8 long: one point within 1e-6, not within 1e-9.
    let nurbs = |gap: f64| {
        let net = vec![
            Point3::new(0., 0., 0.),
            Point3::new(0., gap, 0.),
            Point3::new(1., 0., 0.),
            Point3::new(1., 1., 0.),
        ];
        let linear = || golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false);
        let surface = golf_core::nurbs::SplineSurface::new(
            linear().expect("linear knots"),
            linear().expect("linear knots"),
            net,
            None,
        )
        .expect("one point per control point");
        let (surface, isometry) =
            golf_core::geometry::NurbsSurface::standardised(surface).expect("the patch has area");
        (Surface::Nurbs(surface), isometry)
    };
    let (patch, isometry) = nurbs(1e-8);
    let found = points(&patch, 1e-6)
        .into_iter()
        .map(|p| isometry * p)
        .collect::<Vec<_>>();
    near(&found, &[Point3::ZERO]);
    assert_eq!(points(&patch, 1e-9), Vec::<Point3>::new());
}

#[test]
fn creases_are_lines_of_a_nurbs_surface_and_of_a_nurbs_section_or_profile() {
    // Quadratic knots with a crease at 1 inside the domain; their start is not one.
    let creased = || {
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 2., 2., 2.], 2, false)
            .expect("clamped quadratic knots")
    };
    // Linear closed knots: the knot inside is a crease, and so is the start.
    let closed = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 2., 2.], 1, true)
        .expect("closed linear knots");
    // The last column of control points is the first, so the surface is closed along v.
    let net = (0..5)
        .flat_map(|i| (0..3).map(move |j| Point3::new(f64::from(i), f64::from(j % 2), 0.)))
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(creased(), closed, net, None)
        .expect("fifteen points for the knots");
    let nurbs = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs));
    assert_eq!(nurbs.crease_lines(), [vec![1.], vec![0., 1.]]);

    // A curve off the axis, its parameter starting at zero, with a corner at 1.
    let curve = || {
        let points = [(1., 0.), (2., 1.), (2., 2.), (2., 3.), (1., 4.)]
            .map(|(x, y)| Point2::new(x, y))
            .to_vec();
        let spline = golf_core::nurbs::Spline::new(creased(), points, None)
            .expect("five points for the knots");
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(spline).expect("it starts at zero"))
    };
    let extrusion = golf_core::geometry::Extrusion::new(curve(), Isometry2::IDENTITY)
        .expect("a section in the plane");
    assert_eq!(
        Surface::Extrusion(Box::new(extrusion)).crease_lines(),
        [vec![1.], vec![]]
    );
    let revolution = golf_core::geometry::Revolution::new(curve(), Isometry2::IDENTITY)
        .expect("a profile off the axis");
    assert_eq!(
        Surface::Revolution(Box::new(revolution)).crease_lines(),
        [vec![], vec![1.]]
    );
    let cylinder = Surface::Cylinder(Cylinder::new(1.).expect("the radius is positive"));
    assert_eq!(cylinder.crease_lines(), [Vec::<f64>::new(), vec![]]);
}

#[test]
fn rows_and_prepared_points_give_the_surface_s_points_and_derivatives() {
    /// How far a row's evaluation may be from the surface's, relative to the derivatives' size.
    const ROW_ROUNDING: f64 = 1e-14;
    // A rational quadratic both ways, closed along `u`, its net waving round.
    let net = (0..7)
        .flat_map(|i| {
            (0..4).map(move |j| {
                let angle = core::f64::consts::TAU * f64::from(i % 6) / 6.;
                let radius = 5. + f64::from(j) + 0.5 * (angle * 2.).sin();
                Point3::new(radius * angle.cos(), radius * angle.sin(), f64::from(j * j))
            })
        })
        .collect::<Vec<_>>();
    let weights = (0..7)
        .flat_map(|i| (0..4).map(move |j| 1. + 0.25 * f64::from((i % 6 + j) % 3)))
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 3.], 2, true)
            .expect("closed quadratic knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false)
            .expect("clamped quadratic knots"),
        net,
        Some(weights),
    )
    .expect("one point and weight per control point");
    let (standard, _) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the surface has size");
    let (lo, hi) = standard.spline().domain();
    let cylinder = Surface::Cylinder(Cylinder::new(3.).expect("the radius is positive"));
    // A wavy cubic profile turned about the axis.
    let profile = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 0.4, 1.5, 3., 3., 3., 3.], 3, false)
            .expect("clamped cubic knots"),
        [
            (2., 0.),
            (3., 0.5),
            (2.5, 1.5),
            (4., 2.),
            (3., 3.),
            (2., 4.),
        ]
        .map(|(x, z)| golf_spaces::Vector2::new(x, z))
        .to_vec(),
        None,
    )
    .expect("a control point for each basis function");
    let profile = golf_core::geometry::Curve::Nurbs(
        golf_core::geometry::NurbsCurve::new(profile).expect("the profile has size"),
    );
    let revolution = golf_core::geometry::Revolution::new(profile, Isometry2::IDENTITY)
        .expect("the profile is off the axis");
    let (turn, height) = (core::f64::consts::TAU * revolution.u_scale(), 3.);
    let revolution = Surface::Revolution(Box::new(revolution));
    for (surface, lo, hi) in [
        (Surface::Nurbs(standard), lo, hi),
        (cylinder, lo, hi),
        (revolution, Point2::ZERO, Point2::new(turn, height)),
    ] {
        let mut row = surface.row(lo.y);
        for j in 0..=10 {
            let v = lo.y + (hi.y - lo.y) * f64::from(j) / 10.;
            row.move_to(v);
            // Past the end of the domain too, where the NURBS wraps round.
            for i in 0..=30 {
                let u = lo.x + (hi.x - lo.x) * f64::from(i) / 20.;
                let (point, [su, sv]) = surface.point_and_derivatives(UVmm::new(u, v));
                let size = 1. + su.length().max(sv.length()) + point.length();
                for (p, [du, dv]) in [
                    row.point_and_derivatives(u),
                    row.point_and_derivatives_with(&surface.row_u(u)),
                ] {
                    for (got, want) in [(p, point), (du, su), (dv, sv)] {
                        assert!(
                            (got - want).length() <= ROW_ROUNDING * size,
                            "{got:?} against {want:?} at {u}, {v}"
                        );
                    }
                }
            }
        }
    }
}

/// How much further than the nearest of a dense grid of a loft's points a projection may be, by
/// rounding.
const LOFT_GRID_ROUNDING: f64 = 1e-9;

#[test]
fn a_loft_projects_points_on_it_and_off_it_to_the_nearest_point_a_dense_grid_finds() {
    let span = 8. * core::f64::consts::PI;
    let v = vec![0., 4., 9.];
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 9., 9., 9.], 2, false)
        .expect("clamped quadratic knots");
    let matrix = nalgebra::DMatrix::from_fn(3, 3, |j, k| knots.basis_values(v[j])[k]);
    let spline = golf_core::geometry::LoftSpline {
        knots,
        inverse: matrix
            .try_inverse()
            .expect("the basis is independent at the sections"),
    };
    let loft = golf_core::geometry::Loft::new(loft_sections(), v, span, true, Some(spline))
        .expect("the sections are apart");
    let surface = Surface::Loft(Box::new(loft));
    let grid = (0..=300)
        .flat_map(|i| (0..=300).map(move |j| (i, j)))
        .map(|(i, j)| surface.point(UVmm::new(span * i as f64 / 300., 9. * j as f64 / 300.)))
        .collect::<Vec<_>>();
    // Points on the loft and up to 4 off it, beyond its waist and its ends too, from a fixed
    // sequence.
    let mut state = 12345u64;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    for k in 0..300 {
        let (u, v) = (next() * span, next() * 9.);
        let off = Vector3::new(next() - 0.5, next() - 0.5, next() - 0.5) * (8. * next());
        let p = surface.point(UVmm::new(u, v)) + if k % 4 == 0 { Vector3::ZERO } else { off };
        let found = surface.project(&p, None).expect("the projection settles");
        let distance = (surface.point(found) - p).length();
        let nearest = grid
            .iter()
            .map(|q| (q - p).length())
            .fold(f64::INFINITY, f64::min);
        // A point on the loft is found on it; one off it no further than the grid's nearest.
        let allowed = match k % 4 {
            0 => LOFT_GRID_ROUNDING,
            _ => nearest + LOFT_GRID_ROUNDING,
        };
        assert!(
            distance <= allowed,
            "{p}: {distance} at {found:?}, a grid point at {nearest}"
        );
    }
}

/// A loft through circles about the z axis, each `(z, radius)` at `v = z`, turned through `turn`
/// radians, by the spline of `degree` through them with knots at the averages of their `v`, as
/// `golf_surfacing::loft_spline` makes it.
fn loft_through(
    sections: &[(f64, f64)],
    degree: usize,
    turn: f64,
) -> Result<golf_core::geometry::Loft, golf_core::geometry::GeometryError> {
    let n = sections.len();
    let v = sections.iter().map(|&(z, _)| z).collect::<Vec<_>>();
    let curves = sections
        .iter()
        .map(|&(z, radius)| {
            let c = golf_core::geometry::Circle::new(radius, radius * turn)
                .expect("the arc is not empty");
            golf_core::geometry::LoftSection {
                curve: Curve::Circle(c),
                isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
                    .expect("finite section placement"),
                range: (0., Curve::<Vector3>::Circle(c).span()),
            }
        })
        .collect();
    let spline = (n > 2).then(|| {
        let mut knots = vec![v[0]; degree + 1];
        for j in 1..n - degree {
            knots.push(v[j..j + degree].iter().sum::<f64>() / degree as f64);
        }
        knots.extend(std::iter::repeat_n(v[n - 1], degree + 1));
        let knots = golf_core::nurbs::KnotVector::new(knots, degree, false)
            .expect("clamped increasing knots");
        let matrix = nalgebra::DMatrix::from_fn(n, n, |j, k| knots.basis_values(v[j])[k]);
        golf_core::geometry::LoftSpline {
            knots,
            inverse: matrix
                .try_inverse()
                .unwrap_or_else(|| nalgebra::DMatrix::zeros(n, n)),
        }
    });
    let closed = turn >= core::f64::consts::TAU;
    golf_core::geometry::Loft::new(curves, v, 8. * turn, closed, spline)
}

/// Five circles about the z axis, as `(z, radius)`.
const FIVE: [(f64, f64); 5] = [(0., 4.), (2., 3.), (4., 2.), (7., 3.), (9., 5.)];

#[test]
fn a_loft_spline_above_degree_three_is_refused() {
    let full = core::f64::consts::TAU;
    assert!(loft_through(&FIVE, 3, full).is_ok());
    assert!(matches!(
        loft_through(&FIVE, 4, full),
        Err(golf_core::geometry::GeometryError::Loft)
    ));
}

#[test]
fn a_loft_through_five_sections_passes_through_each_and_projects_back_with_or_without_a_hint() {
    let turn = core::f64::consts::TAU;
    let surface = Surface::Loft(Box::new(
        loft_through(&FIVE, 3, turn).expect("the sections are apart"),
    ));
    let span = 8. * turn;
    for (z, radius) in FIVE {
        for share in [0., 0.3, 0.7] {
            let angle = turn * share;
            let p = surface.point(UVmm::new(span * share, z));
            let expected = Point3::new(radius * angle.cos(), radius * angle.sin(), z);
            assert!((p - expected).length() <= 1e-12, "{p} against {expected}");
        }
    }
    for (u, v) in [(1., 1.), (20., 3.), (35., 5.5), (49., 8.)] {
        let at = UVmm::new(u, v);
        let p = surface.point(at);
        for hint in [None, Some(at), Some(UVmm::new(u + 10., 9. - v))] {
            let back = surface.project(&p, hint).expect("the point is on the loft");
            assert!(
                (surface.point(back) - p).length() <= LOFT_GRID_ROUNDING,
                "{at:?} from {hint:?}: {back:?}"
            );
        }
    }
}

#[test]
fn an_open_loft_projects_points_past_its_edges_and_corners_to_the_nearest_point_on_it() {
    // A quarter turn of three circles: its edges are the arcs' ends and the first and last sections.
    let turn = core::f64::consts::FRAC_PI_2;
    let sections = [(0., 4.), (4., 2.), (9., 6.)];
    let surface = Surface::Loft(Box::new(
        loft_through(&sections, 2, turn).expect("the sections are apart"),
    ));
    let span = 8. * turn;
    let grid = (0..=300)
        .flat_map(|i| (0..=300).map(move |j| (i, j)))
        .map(|(i, j)| surface.point(UVmm::new(span * i as f64 / 300., 9. * j as f64 / 300.)))
        .collect::<Vec<_>>();
    // Beyond each edge, and beyond each corner along both.
    let points = [
        Point3::new(3., -1., 2.),
        Point3::new(-1., 3., 5.),
        Point3::new(2., 2., -1.),
        Point3::new(3., 3., 10.),
        Point3::new(5., -1., -1.),
        Point3::new(-1., 5., -1.),
        Point3::new(7., -1., 10.),
        Point3::new(-1., 7., 10.),
    ];
    for p in points {
        let found = surface.project(&p, None).expect("the projection settles");
        let distance = (surface.point(found) - p).length();
        let nearest = grid
            .iter()
            .map(|q| (q - p).length())
            .fold(f64::INFINITY, f64::min);
        assert!(
            distance <= nearest + LOFT_GRID_ROUNDING,
            "{p}: {distance} at {found:?}, a grid point at {nearest}"
        );
    }
}

#[test]
fn a_regular_extrusion_takes_sections_whose_tangent_does_not_jump() {
    let pcurve = |curve| golf_core::geometry::Pcurve::new(curve, golf_spaces::Rigid::IDENTITY);
    let section = |points: Vec<golf_spaces::Point2>, knots: Vec<f64>| {
        Curve::Nurbs(
            golf_core::geometry::NurbsCurve::new(
                golf_core::nurbs::Spline::new(
                    golf_core::nurbs::KnotVector::new(knots, 2, false)
                        .expect("clamped quadratic knots"),
                    points,
                    None,
                )
                .expect("one point per control point"),
            )
            .expect("a valid domain"),
        )
    };
    let smooth = section(
        vec![
            golf_spaces::Point2::ZERO,
            golf_spaces::Point2::new(1., 1.),
            golf_spaces::Point2::new(2., 0.),
            golf_spaces::Point2::new(3., 1.),
        ],
        vec![0., 0., 0., 1., 2., 2., 2.],
    );
    assert!(golf_core::geometry::Extrusion::regular(pcurve(smooth)).is_ok());
    // A knot repeated to the degree leaves a corner there.
    let cornered = section(
        vec![
            golf_spaces::Point2::ZERO,
            golf_spaces::Point2::new(1., 1.),
            golf_spaces::Point2::new(2., 0.),
            golf_spaces::Point2::new(3., 1.),
            golf_spaces::Point2::new(4., 0.),
        ],
        vec![0., 0., 0., 1., 1., 2., 2., 2.],
    );
    assert!(matches!(
        golf_core::geometry::Extrusion::regular(pcurve(cornered)),
        Err(golf_core::geometry::GeometryError::UnsupportedCurve)
    ));
    let polyline = Curve::Polyline(
        golf_core::geometry::Polyline::new(vec![
            golf_spaces::Vector2::ZERO,
            golf_spaces::Vector2::X,
            golf_spaces::Vector2::new(1., 1.),
        ])
        .expect("the corners are apart"),
    );
    assert!(matches!(
        golf_core::geometry::Extrusion::regular(pcurve(polyline)),
        Err(golf_core::geometry::GeometryError::UnsupportedCurve)
    ));
}

/// A circle of `radius` swept along a helix about z of radius `around` and `pitch`, `turns` turns
/// long, with its frame's x along +x at the start.
fn helix_sweep(radius: f64, around: f64, pitch: f64, turns: f64) -> Sweep {
    let helix =
        golf_core::geometry::Sinusoid::helix(around, pitch, turns).expect("a regular helix");
    let span = helix.span();
    let frame = SweepFrame::analytic(
        Placed::new(Curve::from(helix), golf_spaces::Rigid::IDENTITY),
        Vector3::X,
        FrameMode::RotationMinimizing,
    )
    .expect("a helix has a frame");
    let profile = Pcurve::new(
        golf_core::geometry::Circle::full(radius)
            .expect("the radius is positive")
            .into(),
        golf_spaces::Rigid::IDENTITY,
    );
    Sweep::new(profile, Arc::new(frame), [Umm(0.), Umm(span)]).expect("the tube is thin enough")
}

#[test]
fn a_circle_swept_round_an_arc_is_on_its_torus_within_its_bounds() {
    const BIG: f64 = 5.;
    const SMALL: f64 = 0.25;
    /// Rounding in evaluating the sweep and its derivatives.
    const ROUNDING: f64 = 1e-12;
    let path = golf_core::geometry::Circle::new(BIG, 1.8 * std::f64::consts::PI).expect("an arc");
    let span = path.span();
    let frame = SweepFrame::analytic(
        Placed::new(Curve::from(path), golf_spaces::Rigid::IDENTITY),
        -Vector3::X,
        FrameMode::Frenet,
    )
    .expect("an arc has a frame");
    let profile = Pcurve::new(
        golf_core::geometry::Circle::full(SMALL)
            .expect("the radius is positive")
            .into(),
        golf_spaces::Rigid::IDENTITY,
    );
    let sweep = Sweep::new(profile, Arc::new(frame), [Umm(0.), Umm(span)])
        .expect("the profile is smaller than the arc");
    let [lo, hi] = sweep.rectangle();
    let bounds = sweep
        .derivative_bounds(lo, hi)
        .expect("the bounds are finite");
    assert!((bounds.minimum_jacobian - (1. - SMALL / BIG)).abs() <= ROUNDING);
    for i in 0..=16 {
        for j in 0..=16 {
            let uv = UVmm::new(hi.u() * i as f64 / 16., hi.v() * j as f64 / 16.);
            let d = sweep
                .partial_derivatives::<3>(uv)
                .expect("up to second derivatives");
            let p = d[0][0];
            let off = ((p.x.hypot(p.y) - BIG).hypot(p.z) - SMALL).abs();
            assert!(off <= ROUNDING, "{p:?} is {off} off the torus");
            assert!(d[1][0].length() <= bounds.first[0] + ROUNDING);
            assert!(d[0][1].length() <= bounds.first[1] + ROUNDING);
            assert!(d[2][0].length() <= bounds.second[0] + ROUNDING);
            assert!(d[1][1].length() <= bounds.second[1] + ROUNDING);
            assert!(d[0][2].length() <= bounds.second[2] + ROUNDING);
            assert!(d[1][0].cross(d[0][1]).length() + ROUNDING >= bounds.minimum_jacobian);
        }
    }
    let surface = Surface::from(sweep);
    assert!(surface.second_bounds(lo, hi).error.is_proven());
    assert!(surface.speed_bound(lo, hi).error.is_proven());
}

#[test]
fn a_sweep_is_clamped_outside_its_rectangle_and_wraps_round_a_whole_profile() {
    let sweep = helix_sweep(0.5, 3., 2., 2.);
    let [lo, hi] = sweep.rectangle();
    let period = sweep.periods()[0].expect("a whole circle goes round");
    assert_eq!(period, hi.u());
    let at = |u: f64, v: f64| sweep.point(UVmm::new(u, v));
    assert_eq!(at(-1., 1.), at((-1f64).rem_euclid(period), 1.));
    assert_eq!(at(1., hi.v() + 3.), at(1., hi.v()));
    assert_eq!(at(1., lo.v() - 3.), at(1., lo.v()));
    // A line across the path does not go round, and is clamped at its ends.
    let line = Pcurve::new(
        Line::new(1.).expect("the length is positive").into(),
        golf_spaces::Rigid::new(Isometry2::translation(-0.5, 0.)).expect("finite pcurve placement"),
    );
    let open = Sweep::new(line, sweep.frame().clone(), [lo.v(), hi.v()].map(Umm))
        .expect("a short line across a helix");
    assert_eq!(open.periods(), [None, None]);
    assert_eq!(
        open.point(UVmm::new(-2., 1.)),
        open.point(UVmm::new(0., 1.))
    );
    assert_eq!(open.point(UVmm::new(3., 1.)), open.point(UVmm::new(1., 1.)));
}

/// `sweep`, and a line along `v` of it at `u` from `v = from`, `length` long, one way or the
/// other along it, from `origin` in its own `u`.
fn along_v(
    sweep: Sweep,
    u: f64,
    from: f64,
    length: f64,
    forward: bool,
    origin: f64,
) -> (Placed<Surface>, Pcurve) {
    let turn = match forward {
        true => core::f64::consts::FRAC_PI_2,
        false => -core::f64::consts::FRAC_PI_2,
    };
    let pcurve = Pcurve::at_origin(
        Line::new(length).expect("the length is positive").into(),
        golf_spaces::Rigid::new(Isometry2::from_parts(
            Vector2::new(u, from),
            golf_spaces::Rotation2::new(turn),
        ))
        .expect("finite pcurve placement"),
        origin,
    )
    .expect("a finite origin");
    (
        Placed::new(Surface::from(sweep), golf_spaces::Rigid::IDENTITY),
        pcurve,
    )
}

#[test]
fn a_line_along_a_sweep_whose_frame_does_not_roll_is_its_circle_or_helix() {
    use golf_core::geometry::CurveKind;
    use golf_core::geometry::meet::Raised;
    use golf_core::geometry::meet::Track;
    /// Rounding in the sweep's and the sinusoid's points, about 5 from the origin.
    const POINT_ROUNDING: f64 = 1e-12 * 32.;
    /// Angles within which a pcurve runs along `v`, and radii below which a circle is a point.
    const ANGULAR: f64 = 1e-9;
    const LEAST_RADIUS: f64 = 1e-6;
    const LENGTH: f64 = 6.;
    let across = Pcurve::new(
        Line::new(1.).expect("the length is positive").into(),
        golf_spaces::Rigid::new(Isometry2::translation(-0.5, 0.2))
            .expect("finite pcurve placement"),
    );
    let sweep_along = |path: Curve<Vector3>, mode: FrameMode| {
        let span = path.span();
        let frame = SweepFrame::analytic(
            Placed::new(path, golf_spaces::Rigid::IDENTITY),
            Vector3::new(0.3, -1., 0.4),
            mode,
        )
        .expect("a frame along the path");
        Sweep::new(across.clone(), Arc::new(frame), [Umm(0.), Umm(span)])
            .expect("the profile is smaller than the path's bend")
    };
    let helix =
        Curve::from(golf_core::geometry::Sinusoid::helix(3., 2., 2.).expect("a regular helix"));
    let arc = Curve::from(
        golf_core::geometry::Circle::new(5., 9. * core::f64::consts::PI).expect("an arc"),
    );
    let shape = |(surface, pcurve): (Placed<Surface>, Pcurve)| {
        SpaceCurve::on_surface(Arc::new(surface), pcurve)
            .expect("one deep is within the limit")
            .borrowed()
            .shape((Umm(0.), Umm(LENGTH)), ANGULAR, LEAST_RADIUS)
    };
    for (path, kind) in [(helix.clone(), CurveKind::Helix), (arc, CurveKind::Circle)] {
        let sweep = sweep_along(path, FrameMode::Frenet);
        for (forward, from, origin) in [(true, 1., 0.), (false, 9., 2.5)] {
            let (surface, pcurve) = along_v(sweep.clone(), 0.3, from, LENGTH, forward, origin);
            let raised = Raised {
                surface: &surface,
                pcurve: &pcurve,
            };
            let (wave, placed) = raised.sinusoid().expect("a circle or helix");
            assert!(wave.constant_speed().is_some(), "{wave:?}");
            for i in 0..=12 {
                let s = LENGTH * f64::from(i) / 12.;
                let found = placed * wave.point(Umm(s));
                let expected = raised.at(origin + s);
                assert!(
                    (found - expected).length() <= POINT_ROUNDING,
                    "{kind:?} at {s}: {found:?} against {expected:?}"
                );
            }
        }
        let (surface, pcurve) = along_v(sweep, 0.3, 1., LENGTH, true, 0.);
        let start = Raised {
            surface: &surface,
            pcurve: &pcurve,
        }
        .at(0.);
        let (found, radius) = shape((surface, pcurve));
        assert_eq!(found, kind);
        if let Some(radius) = radius {
            assert!((radius - start.x.hypot(start.y)).abs() <= POINT_ROUNDING);
        }
    }
    let rolling = sweep_along(helix, FrameMode::RotationMinimizing);
    let (surface, pcurve) = along_v(rolling.clone(), 0.3, 1., LENGTH, true, 0.);
    let raised = Raised {
        surface: &surface,
        pcurve: &pcurve,
    };
    assert!(raised.sinusoid().is_none());
    assert_eq!(
        shape(along_v(rolling, 0.3, 1., LENGTH, true, 0.)).0,
        CurveKind::Nurbs
    );
}

#[test]
fn a_sweep_refuses_profiles_that_fold_it_and_ranges_off_its_path() {
    let helix = golf_core::geometry::Sinusoid::helix(2., 0., 0.5).expect("a half circle");
    let span = helix.span();
    let frame = Arc::new(
        SweepFrame::analytic(
            Placed::new(Curve::from(helix), golf_spaces::Rigid::IDENTITY),
            -Vector3::X,
            FrameMode::Frenet,
        )
        .expect("an arc has a frame"),
    );
    let circle = |radius| {
        Pcurve::new(
            golf_core::geometry::Circle::full(radius)
                .expect("the radius is positive")
                .into(),
            golf_spaces::Rigid::IDENTITY,
        )
    };
    // A profile reaching the path's axis folds the surface there.
    for radius in [2., 3.] {
        assert!(matches!(
            Sweep::new(circle(radius), frame.clone(), [Umm(0.), Umm(span)]),
            Err(GeometryError::SweepRegularity)
        ));
    }
    assert!(matches!(
        Sweep::new(circle(0.1), frame.clone(), [Umm(0.), Umm(span.next_up())]),
        Err(GeometryError::ParameterRange { .. })
    ));
    // A conic of the smallest positive radius bends too sharply to bound.
    let tiny = f64::from_bits(1);
    for profile in [
        Curve::Circle(golf_core::geometry::Circle::full(tiny).expect("the radius is positive")),
        Curve::Ellipse(
            golf_core::geometry::Ellipse::full(tiny, tiny).expect("the radii are positive"),
        ),
    ] {
        let profile = Pcurve::new(profile, golf_spaces::Rigid::IDENTITY);
        assert_eq!(
            Sweep::new(profile, frame.clone(), [Umm(0.), Umm(span)]).map(|_| ()),
            Err(GeometryError::Coefficient)
        );
    }
    let polyline = Pcurve::new(
        Curve::Polyline(
            golf_core::geometry::Polyline::new(vec![
                golf_spaces::Vector2::ZERO,
                golf_spaces::Vector2::new(0.1, 0.),
                golf_spaces::Vector2::new(0.1, 0.1),
            ])
            .expect("the corners are apart"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    assert!(matches!(
        Sweep::new(polyline, frame, [Umm(0.), Umm(span)]),
        Err(GeometryError::UnsupportedCurve)
    ));
}

#[test]
fn an_ellipse_swept_round_an_arc_is_where_its_frame_puts_it() {
    /// Rounding in evaluating the sweep and the frame.
    const ROUNDING: f64 = 1e-12;
    let half =
        golf_core::geometry::Circle::new(5., 5. * std::f64::consts::PI).expect("a half circle");
    let span = half.span();
    let frame = Arc::new(
        SweepFrame::analytic(
            Placed::new(Curve::from(half), golf_spaces::Rigid::IDENTITY),
            Vector3::Z,
            FrameMode::RotationMinimizing,
        )
        .expect("an arc has a frame"),
    );
    let profile = Pcurve::new(
        Curve::Ellipse(golf_core::geometry::Ellipse::full(0.5, 0.25).expect("positive radii")),
        golf_spaces::Rigid::new(Isometry2::translation(0.2, -0.1))
            .expect("finite pcurve placement"),
    );
    let sweep = Sweep::new(profile.clone(), frame.clone(), [Umm(0.), Umm(span)])
        .expect("the ellipse is small beside the arc");
    assert_eq!(sweep.periods()[0], Some(profile.span()));
    for i in 0..=8 {
        for j in 0..=8 {
            let (u, v) = (profile.span() * i as f64 / 8., span * j as f64 / 8.);
            let f = frame.derivatives::<1>(Umm(v)).expect("on the path");
            let e = profile.point(Umm(u)).0;
            let expected = f.origin[0] + f.axes[0][0] * e.x + f.axes[1][0] * e.y;
            let off = (sweep.point(UVmm::new(u, v)) - expected).length();
            assert!(off <= ROUNDING, "{off} at ({u}, {v})");
        }
    }
}

#[test]
fn a_profile_far_along_a_frame_axis_that_stays_the_same_sweeps_round_a_tighter_turn() {
    // A half circle of radius 2, and a line 1 long across the path 3 along its binormal, which
    // stays the same along a circle: only the line's reach towards the centre, 0.5, meets the turn.
    let half =
        golf_core::geometry::Circle::new(2., 2. * std::f64::consts::PI).expect("a half circle");
    let range = [Umm(0.), Umm(half.span())];
    let frame = |x: Vector3| {
        Arc::new(
            SweepFrame::analytic(
                Placed::new(Curve::from(half), golf_spaces::Rigid::IDENTITY),
                x,
                FrameMode::Frenet,
            )
            .expect("an arc has a frame"),
        )
    };
    let line = Pcurve::new(
        Line::new(1.).expect("the length is positive").into(),
        golf_spaces::Rigid::new(Isometry2::translation(-0.5, 3.)).expect("finite pcurve placement"),
    );
    let along_the_normal = frame(-Vector3::X);
    assert_eq!(along_the_normal.constant_axis(), Some(1));
    assert!(Sweep::new(line.clone(), along_the_normal, range).is_ok());
    // With x leaning out of the arc's plane neither axis stays the same, and the line's whole
    // reach, more than the radius, may meet the turn.
    let leaning = frame(Vector3::new(-1., 0., 0.3));
    assert_eq!(leaning.constant_axis(), None);
    assert!(matches!(
        Sweep::new(line, leaning, range),
        Err(GeometryError::SweepRegularity)
    ));
}

#[test]
fn points_off_a_sweep_of_many_turns_project_back_to_where_they_came_from() {
    /// How far off the surface the points are.
    const OFF: f64 = 0.05;
    /// How far the distance found may be from `OFF`: it is least there, so the parameters' rounding
    /// changes it only to second order.
    const DISTANCE_ROUNDING: f64 = 1e-12;
    /// How far the point found may be from where the point came from: far less than the 0.9
    /// between turns and the 0.3 across the wire, and above how flat the distance is there.
    const SAME_POINT: f64 = 1e-7;
    // A coil of 20 turns, 0.9 apart between turns, of wire 0.3 across.
    let sweep = helix_sweep(0.15, 2.1, 1.2, 20.);
    let [lo, hi] = sweep.rectangle();
    let surface = Surface::from(sweep);
    for i in 0..7 {
        for j in 0..=40 {
            let uv = UVmm::new(
                hi.u() * i as f64 / 7.,
                lo.v() + (hi.v() - lo.v()) * j as f64 / 40.,
            );
            let (p, [su, sv]) = surface.point_and_derivatives(uv);
            for off in [-OFF, OFF] {
                let q = p + su.cross(sv).normalize() * off;
                let found = surface.project(&q, None).expect("the projection settles");
                let back = surface.point(found);
                assert!(
                    ((back - q).length() - OFF).abs() <= DISTANCE_ROUNDING,
                    "{uv:?} {off} came back at {found:?}"
                );
                assert!(
                    (back - p).length() <= SAME_POINT,
                    "{uv:?} {off} came back at {found:?}"
                );
            }
        }
    }
}

fn parabolic_offset_base(rational: bool) -> (Arc<Surface>, Isometry3, [UVmm; 2]) {
    let (points, weights) = if rational {
        (
            [(0., 0.), (0.25, 0.), (0.5, 0.25)],
            Some(vec![1., 1., 2., 2., 4., 4.]),
        )
    } else {
        ([(-1., 1.), (0., -1.), (1., 1.)], None)
    };
    let surface = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::bezier(2).expect("quadratic knots"),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        points
            .into_iter()
            .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
            .collect(),
        weights,
    )
    .expect("parabolic cylinder patch");
    let (surface, back) =
        golf_core::geometry::NurbsSurface::standardised(surface).expect("regular parabolic base");
    let (lo, hi) = surface.spline().domain();
    (Arc::new(surface.into()), back, [UVmm(lo), UVmm(hi)])
}

#[test]
fn an_offsets_bounds_through_its_surface_are_proven_and_hold_at_sampled_points() {
    /// Rounding in evaluating the offset's derivatives.
    const ROUNDING: f64 = 1e-12;
    let (base, _, range) = parabolic_offset_base(false);
    let offset = golf_core::geometry::offset_surface(base, 0.05, range, &OffsetOptions::default())
        .expect("a regular offset of the parabola");
    let surface = offset.surface.as_geometry();
    assert!(matches!(surface, Surface::Offset(_)));
    let [lo, hi] = offset.domain;
    let second = surface.second_bounds(lo, hi);
    let speed = surface.speed_bound(lo, hi);
    assert!(second.error.is_proven() && speed.error.is_proven());
    for i in 0..=8 {
        for j in 0..=8 {
            let uv = UVmm::new(
                lo.u() + (hi.u() - lo.u()) * i as f64 / 8.,
                lo.v() + (hi.v() - lo.v()) * j as f64 / 8.,
            );
            let d = surface
                .partial_derivatives::<3>(uv)
                .expect("an offset gives its second derivatives");
            assert!(d[1][0].length().max(d[0][1].length()) <= speed.value + ROUNDING);
            assert!(d[2][0].length() <= second.value[0] + ROUNDING);
            assert!(d[1][1].length() <= second.value[1] + ROUNDING);
            assert!(d[0][2].length() <= second.value[2] + ROUNDING);
        }
    }
}

#[test]
fn analytic_offset_reductions_preserve_points_parameters_and_orientation() {
    const REDUCTION_ROUNDING: f64 = 2e-12;
    for base in [
        Surface::from(golf_core::geometry::Plane),
        Cylinder::new(2.).expect("positive radius").into(),
        Sphere::new(2.).expect("positive radius").into(),
        Torus::new(5., 2.).expect("ring torus").into(),
    ] {
        let range = [UVmm::new(-2., -1.), UVmm::new(3., 1.)];
        for distance in [-3., -0.5, 0., 0.5] {
            let result = golf_core::geometry::offset_surface(
                Arc::new(base.clone()),
                distance,
                range,
                &OffsetOptions::default(),
            )
            .expect("regular analytic reduction");
            assert_eq!(
                std::mem::discriminant(result.surface.as_geometry()),
                std::mem::discriminant(&base)
            );
            assert_eq!(
                result.parameters.reverses_orientation(),
                matches!(base, Surface::Sphere(_)) && distance < -2.
            );
            for i in 0..=8 {
                for j in 0..=8 {
                    let uv = UVmm::new(
                        range[0].u() + (range[1].u() - range[0].u()) * i as f64 / 8.,
                        range[0].v() + (range[1].v() - range[0].v()) * j as f64 / 8.,
                    );
                    let mapped = result.parameters.apply(uv).expect("finite mapping");
                    let roundtrip = result.parameters.inverse(mapped).expect("finite inverse");
                    assert!((roundtrip.0 - uv.0).length() <= REDUCTION_ROUNDING);
                    let (point, [u, v]) = base.point_and_derivatives(uv);
                    let expected = point + distance * u.cross(v).normalize();
                    let actual = result
                        .surface
                        .isometry
                        .transform_point(result.surface.geometry.point(mapped));
                    assert!((actual - expected).length() <= REDUCTION_ROUNDING);
                    assert!(
                        mapped.u() >= result.domain[0].u()
                            && mapped.u() <= result.domain[1].u()
                            && mapped.v() >= result.domain[0].v()
                            && mapped.v() <= result.domain[1].v()
                    );
                    let (actual, [su, sv]) = result.surface.geometry.point_and_derivatives(mapped);
                    let projected = result
                        .surface
                        .geometry
                        .project(&actual, Some(mapped))
                        .expect("hinted analytic projection");
                    assert!((projected.0 - mapped.0).length() <= REDUCTION_ROUNDING);
                    let mapped_normal = (su * result.parameters.scale().x)
                        .cross(sv * result.parameters.scale().y)
                        .normalize();
                    let source_normal = u.cross(v).normalize();
                    let orientation = if distance < -2.
                        && matches!(base, Surface::Cylinder(_) | Surface::Torus(_))
                    {
                        -1.
                    } else {
                        1.
                    };
                    assert!(
                        (mapped_normal - orientation * source_normal).length()
                            <= REDUCTION_ROUNDING
                    );
                }
            }
        }
    }
}

#[test]
fn reduced_offsets_map_pcurves_without_changing_their_edge_parameters() {
    const MAPPING_ROUNDING: f64 = 3e-12;
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 3., 3., 3.], 2, false)
            .expect("quadratic knots"),
        vec![
            golf_spaces::Point2::ZERO,
            golf_spaces::Point2::new(1., 2.),
            golf_spaces::Point2::new(3., 0.),
        ],
        Some(vec![1., 0.5, 2.]),
    )
    .expect("rational pcurve");
    // A shape's parameter that runs from 0 to 3 at an uneven rate over 2 of the mapped curve's.
    let map = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 2., 2., 2.], 2, false)
            .expect("quadratic knots"),
        vec![
            golf_spaces::Vector1::new(0.),
            golf_spaces::Vector1::new(0.5),
            golf_spaces::Vector1::new(3.),
        ],
        None,
    )
    .expect("a map");
    let unevenly = |shape: Curve<golf_spaces::Vector2>| {
        Curve::Mapped(golf_core::geometry::Mapped::new(shape, map.clone()).expect("a mapped curve"))
    };
    let curves = [
        unevenly(Line::new(3.).expect("positive length").into()),
        unevenly(
            golf_core::geometry::Circle::new(2., 3.)
                .expect("circular arc")
                .into(),
        ),
        Curve::from(Line::new(3.).expect("positive length")),
        golf_core::geometry::Circle::new(2., 2.)
            .expect("circular arc")
            .into(),
        golf_core::geometry::Ellipse::new(3., 1., 0.3, 1.7)
            .expect("ellipse arc")
            .into(),
        golf_core::geometry::NurbsCurve::new(nurbs)
            .expect("parameter starts at zero")
            .into(),
    ];
    // A cylinder whose radius goes negative, which shifts `u`; a sphere offset past its centre,
    // which reverses an axis; and a torus whose tube turns inside out, which shifts `v`.
    /// How the offset's parameters are mapped from the base's.
    #[derive(Debug)]
    enum Mapped {
        ShiftedU,
        Reversed,
        ShiftedV,
    }
    let bases = [
        (
            Surface::from(Cylinder::new(2.).expect("positive radius")),
            -3.,
            Mapped::ShiftedU,
        ),
        (
            Surface::from(Sphere::new(3.).expect("positive radius")),
            -5.,
            Mapped::Reversed,
        ),
        (
            Surface::from(Torus::new(6., 1.).expect("a ring torus")),
            -2.,
            Mapped::ShiftedV,
        ),
    ];
    for (base, distance, mapped) in bases {
        let base = Arc::new(base);
        let result = golf_core::geometry::offset_surface(
            base.clone(),
            distance,
            [UVmm::new(-10., -4.), UVmm::new(10., 4.)],
            &OffsetOptions::default(),
        )
        .expect("the offset is the same kind");
        let map = &result.parameters;
        let as_said = match mapped {
            Mapped::ShiftedU => map.translation().x != 0.,
            Mapped::Reversed => map.reverses_orientation(),
            Mapped::ShiftedV => map.translation().y != 0.,
        };
        assert!(as_said, "{mapped:?} {map:?}");
        for curve in curves.clone() {
            let source = Pcurve::new(
                curve,
                golf_spaces::Rigid::new(Isometry2::new(golf_spaces::Point2::new(0.2, -0.3), 0.4))
                    .expect("finite pcurve placement"),
            );
            let mapped = result
                .parameters
                .pcurve(&source)
                .expect("exact affine pcurve mapping");
            assert_eq!(mapped.span(), source.span());
            for i in 0..=20 {
                let u = Umm(source.span() * i as f64 / 20.);
                let expected = result
                    .parameters
                    .apply(source.point(u))
                    .expect("finite mapping");
                assert!((mapped.point(u) - expected).length() <= MAPPING_ROUNDING);
                assert!(
                    (mapped.tangent(u) - source.tangent(u) * result.parameters.scale()).length()
                        <= MAPPING_ROUNDING
                );
                let (point, [su, sv]) = base.point_and_derivatives(source.point(u));
                let actual = result.surface.geometry.point(mapped.point(u));
                let moved = point + distance * su.cross(sv).normalize();
                assert!((actual - moved).length() <= MAPPING_ROUNDING, "{base:?}");
            }
        }
        let polyline = Pcurve::new(
            Curve::Polyline(
                golf_core::geometry::Polyline::new(vec![
                    golf_spaces::Vector2::ZERO,
                    golf_spaces::Vector2::new(1., 0.),
                    golf_spaces::Vector2::new(1., 1.),
                ])
                .expect("the corners are apart"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(matches!(
            result.parameters.pcurve(&polyline),
            Err(GeometryError::UnsupportedCurve)
        ));
        let along_polyline = Pcurve::new(
            unevenly(Curve::Polyline(
                golf_core::geometry::Polyline::new(vec![
                    golf_spaces::Vector2::ZERO,
                    golf_spaces::Vector2::new(1., 0.),
                    golf_spaces::Vector2::new(1., 2.),
                ])
                .expect("the corners are apart"),
            )),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(matches!(
            result.parameters.pcurve(&along_polyline),
            Err(GeometryError::UnsupportedCurve)
        ));
    }
}

#[test]
fn offset_reductions_handle_pole_endpoints_and_reject_singular_radii() {
    const POLE_ROUNDING: f64 = 2e-12;
    let sphere = Arc::new(Surface::from(Sphere::new(2.).expect("positive radius")));
    let range = [
        UVmm::new(0., -std::f64::consts::PI),
        UVmm::new(4. * std::f64::consts::PI, std::f64::consts::PI),
    ];
    for distance in [-3., 1.] {
        let result = golf_core::geometry::offset_surface(
            sphere.clone(),
            distance,
            range,
            &OffsetOptions::default(),
        )
        .expect("sphere poles have a continuous radial normal");
        for uv in range {
            let mapped = result.parameters.apply(uv).expect("finite mapping");
            let actual = result.surface.geometry.point(mapped);
            assert!((actual - sphere.point(uv) * (2. + distance) / 2.).length() <= POLE_ROUNDING);
        }
    }
    for base in [
        sphere,
        Arc::new(Cylinder::new(2.).expect("positive radius").into()),
        Arc::new(Torus::new(5., 2.).expect("ring torus").into()),
    ] {
        for distance in [-2., -2_f64.next_down(), -2_f64.next_up()] {
            assert!(matches!(
                golf_core::geometry::offset_surface(
                    base.clone(),
                    distance,
                    range,
                    &OffsetOptions::default()
                ),
                Err(GeometryError::OffsetRegularity)
            ));
        }
    }
    let (base, _, range) = parabolic_offset_base(false);
    let zero =
        golf_core::geometry::offset_surface(base.clone(), 0., range, &OffsetOptions::default())
            .expect("zero offset preserves the base");
    assert!(matches!(zero.surface.as_geometry(), Surface::Nurbs(_)));
    assert_eq!(zero.domain, range);
    let general = golf_core::geometry::offset_surface(base, 0.2, range, &OffsetOptions::default())
        .expect("nonanalytic offsets use the certified wrapper");
    assert!(matches!(general.surface.as_geometry(), Surface::Offset(_)));
}

#[test]
fn an_offsets_range_past_a_nurbs_open_sides_or_a_spheres_poles_is_cut_back_to_them() {
    let options = OffsetOptions::default();
    let (base, _, [lo, hi]) = parabolic_offset_base(false);
    let past = (hi.0 - lo.0) * 0.01;
    let offset = golf_core::geometry::offset_surface(
        base.clone(),
        0.05,
        [UVmm(lo.0 - past), UVmm(hi.0 + past)],
        &options,
    )
    .expect("the range is cut back to the domain");
    assert_eq!(offset.domain, [lo, hi]);
    let Surface::Offset(cut) = offset.surface.as_geometry() else {
        panic!("a parabola's offset is an Offset");
    };
    assert_eq!(cut.rectangle(), [lo, hi]);
    let beyond = [
        UVmm::new(hi.u() + 1., lo.v()),
        UVmm::new(hi.u() + 2., hi.v()),
    ];
    assert!(matches!(
        golf_core::geometry::offset_surface(base, 0.05, beyond, &options),
        Err(GeometryError::SurfaceDomain)
    ));

    let sphere = Arc::new(Surface::from(Sphere::new(0.5).expect("positive radius")));
    let pole = std::f64::consts::FRAC_PI_2 * 0.5;
    let range = |top: f64| [UVmm::new(3.9, 0.), UVmm::new(4.7, top)];
    let to_pole = golf_core::geometry::offset_surface(sphere.clone(), 0.02, range(pole), &options)
        .expect("a range up to the pole");
    let past_pole = golf_core::geometry::offset_surface(
        sphere,
        0.02,
        range(pole.next_up().next_up()),
        &options,
    )
    .expect("the range is cut back to the pole");
    assert_eq!(past_pole.domain, to_pole.domain);
}

#[test]
fn torus_offsets_beyond_the_ring_type_certify_only_regular_regions() {
    const EVALUATION_ROUNDING: f64 = 3e-12;
    let base = Arc::new(Surface::from(Torus::new(5., 2.).expect("ring torus")));
    let range = [UVmm::new(-1., -0.4), UVmm::new(1., 0.4)];
    for distance in [3., 4., -8.] {
        let result = golf_core::geometry::offset_surface(
            base.clone(),
            distance,
            range,
            &OffsetOptions::default(),
        )
        .expect("the outer patch remains regular");
        assert!(matches!(result.surface.as_geometry(), Surface::Offset(_)));
        assert_eq!(result.parameters.scale(), golf_spaces::Vector2::ONE);
        assert_eq!(result.parameters.translation(), golf_spaces::Vector2::ZERO);
        for i in 0..=8 {
            for j in 0..=8 {
                let uv = UVmm::new(-1. + i as f64 / 4., -0.4 + j as f64 / 10.);
                let (p, [su, sv]) = base.point_and_derivatives(uv);
                let expected = p + distance * su.cross(sv).normalize();
                assert!(
                    (result.surface.geometry.point(uv) - expected).length() <= EVALUATION_ROUNDING
                );
            }
        }
    }
    let complete = [
        UVmm::new(0., 0.),
        UVmm::new(10. * std::f64::consts::PI, 4. * std::f64::consts::PI),
    ];
    for distance in [3., 4., -8.] {
        assert!(matches!(
            golf_core::geometry::offset_surface(
                base.clone(),
                distance,
                complete,
                &OffsetOptions::default()
            ),
            Err(GeometryError::OffsetRegularity)
        ));
    }
}

#[test]
fn torus_offset_bounds_include_interior_trigonometric_extrema_and_period_shifts() {
    let base = Arc::new(Surface::from(Torus::new(5., 2.).expect("ring torus")));
    for centre in [0., 2. * std::f64::consts::PI, 40. * std::f64::consts::PI] {
        for distance in [4., -8.] {
            let range = [UVmm::new(-1., centre - 0.4), UVmm::new(1., centre + 0.4)];
            let offset = Offset::new(base.clone(), distance, range, &OffsetOptions::default())
                .expect("regular inner or outer torus region");
            let bounds = offset
                .derivative_bounds(range[0], range[1])
                .expect("certified bounds");
            for i in 0..=16 {
                let uv =
                    UVmm((range[0].0 + (range[1].0 - range[0].0) * i as f64 / 16.).min(range[1].0));
                let at = offset.partial_derivatives::<3>(uv).expect("finite domain");
                assert_eq!(offset.partial_derivatives::<1>(uv), Some([[at[0][0]]]));
                assert_eq!(
                    offset.partial_derivatives::<2>(uv),
                    Some([[at[0][0], at[0][1]], [at[1][0], Vector3::ZERO]])
                );
                for (derivative, bound) in [
                    (at[1][0], bounds.first[0]),
                    (at[0][1], bounds.first[1]),
                    (at[2][0], bounds.second[0]),
                    (at[1][1], bounds.second[1]),
                    (at[0][2], bounds.second[2]),
                ] {
                    assert!(derivative.length() <= bound);
                }
                assert!(bounds.minimum_jacobian <= at[1][0].cross(at[0][1]).length());
            }
        }
    }
}

#[test]
fn offset_reductions_reject_nonfinite_parameter_arithmetic() {
    let options = OffsetOptions::default();
    let plane = Arc::new(Surface::from(golf_core::geometry::Plane));
    assert!(matches!(
        golf_core::geometry::offset_surface(
            plane,
            1.,
            [UVmm::new(-f64::MAX, 0.), UVmm::new(f64::MAX, 1.)],
            &options
        ),
        Err(GeometryError::SurfaceDomain)
    ));
    let tiny = Arc::new(Surface::from(
        Cylinder::new(1e-300).expect("finite positive radius"),
    ));
    assert!(matches!(
        golf_core::geometry::offset_surface(
            tiny,
            1e-300,
            [UVmm::new(0., 0.), UVmm::new(1e-300, 1.)],
            &options
        ),
        Err(GeometryError::Coefficient)
    ));
}

#[test]
fn polynomial_and_rational_offsets_match_parabola_derivatives_and_bounds() {
    const DERIVATIVE_ROUNDING: f64 = 2e-11;
    for rational in [false, true] {
        let (base, back, range) = parabolic_offset_base(rational);
        let width = range[1].0 - range[0].0;
        for distance in [-0.2, 0., 0.2, 0.49] {
            let offset = Offset::new(base.clone(), distance, range, &OffsetOptions::default())
                .unwrap_or_else(|error| {
                    panic!("regular offset: rational={rational}, distance={distance}: {error}")
                });
            let bounds = offset
                .derivative_bounds(range[0], range[1])
                .expect("certified bounds");
            for i in 0..=20 {
                let t = i as f64 / 20.;
                let (x, dx, ddx) = if rational {
                    (
                        t / (1. + t),
                        1. / ((1. + t).powi(2) * width.x),
                        -2. / ((1. + t).powi(3) * width.x.powi(2)),
                    )
                } else {
                    (2. * t - 1., 2. / width.x, 0.)
                };
                let g = (1. + 4. * x * x).sqrt();
                let ox = Point3::new(
                    1. - 2. * distance / g.powi(3),
                    0.,
                    2. * x - 4. * distance * x / g.powi(3),
                );
                let oxx = Point3::new(
                    24. * distance * x / g.powi(5),
                    0.,
                    2. - 4. * distance / g.powi(3) + 48. * distance * x * x / g.powi(5),
                );
                for j in 0..=4 {
                    let v = j as f64 / 4.;
                    let uv = UVmm::new(range[0].u() + t * width.x, range[0].v() + v * width.y);
                    let actual = offset
                        .partial_derivatives::<3>(uv)
                        .expect("in-domain evaluation");
                    assert_eq!(offset.partial_derivatives::<1>(uv), Some([[actual[0][0]]]));
                    assert_eq!(
                        offset.partial_derivatives::<2>(uv),
                        Some([[actual[0][0], actual[0][1]], [actual[1][0], Vector3::ZERO]])
                    );
                    let expected_point =
                        Point3::new(x - 2. * distance * x / g, v, x * x + distance / g);
                    assert!(
                        (back.transform_point(actual[0][0]) - expected_point).length()
                            <= DERIVATIVE_ROUNDING
                    );
                    for (actual, expected) in [
                        (actual[1][0], ox * dx),
                        (actual[0][1], Vector3::Y / width.y),
                        (actual[2][0], oxx * dx * dx + ox * ddx),
                        (actual[1][1], Vector3::ZERO),
                        (actual[0][2], Vector3::ZERO),
                    ] {
                        assert!((actual - expected).length() <= DERIVATIVE_ROUNDING);
                    }
                    assert!(actual[1][0].length() <= bounds.first[0]);
                    assert!(actual[0][1].length() <= bounds.first[1]);
                    assert!(actual[2][0].length() <= bounds.second[0]);
                    assert!(bounds.minimum_jacobian <= actual[1][0].cross(actual[0][1]).length());
                }
            }
            assert!(offset.partial_derivatives::<4>(range[0]).is_none());
            assert_eq!(offset.partial_derivatives::<0>(range[0]), Some([]));
        }
    }
}

#[test]
fn closed_nurbs_offsets_match_uniform_cubic_reference_on_either_axis() {
    /// Rounding in cubic rational evaluation, normal differentiation and length reparameterization.
    const EVALUATION_ROUNDING: f64 = 2e-11;
    const PROJECTION_TOLERANCE: f64 = 1e-7;
    let controls = [
        3. * Vector3::X,
        3. * Vector3::Y,
        -3. * Vector3::X,
        -3. * Vector3::Y,
    ];
    for rational in [false, true] {
        for axis in 0..2 {
            let weights = if rational { [1., 2., 1., 2.] } else { [1.; 4] };
            let around =
                golf_core::nurbs::KnotVector::new((-3..=7).map(f64::from).collect(), 3, true)
                    .expect("unclamped periodic cubic knots");
            let along = golf_core::nurbs::KnotVector::bezier(1).expect("linear axial knots");
            let (u, v) = if axis == 0 {
                (around, along)
            } else {
                (along, around)
            };
            let indices = (0..14).map(|i| {
                if axis == 0 {
                    (i / 2, i % 2)
                } else {
                    (i % 7, i / 7)
                }
            });
            let points = indices
                .clone()
                .map(|(i, j)| controls[i % 4] + 2. * j as f64 * Vector3::Z)
                .collect();
            let net_weights = rational.then(|| indices.map(|(i, _)| weights[i % 4]).collect());
            let base = golf_core::nurbs::SplineSurface::new(u, v, points, net_weights)
                .expect("periodic tube control net");
            let (base, back) = golf_core::geometry::NurbsSurface::standardised(base)
                .expect("regular periodic tube");
            let (lo, hi) = base.spline().domain();
            let width = hi - lo;
            let parameter = |t, z| {
                let mut uv = lo;
                uv[axis] += width[axis] * t / 4.;
                uv[1 - axis] += width[1 - axis] * z / 2.;
                UVmm(uv)
            };
            // Explicit uniform cubic basis, independent of the kernel's knot evaluation.
            let reference = |t: f64, distance: f64| {
                let span = (t.floor() as usize).min(3);
                let t = t - span as f64;
                let basis = [
                    [
                        (1. - t).powi(3),
                        3. * t.powi(3) - 6. * t * t + 4.,
                        -3. * t.powi(3) + 3. * t * t + 3. * t + 1.,
                        t.powi(3),
                    ],
                    [
                        -3. * (1. - t).powi(2),
                        9. * t * t - 12. * t,
                        -9. * t * t + 6. * t + 3.,
                        3. * t * t,
                    ],
                    [6. * (1. - t), 18. * t - 12., -18. * t + 6., 6. * t],
                    [-6., 18., -18., 6.],
                ];
                let w = basis.map(|row| {
                    (0..4)
                        .map(|i| row[i] * weights[(span + i) % 4] / 6.)
                        .sum::<f64>()
                });
                let a = basis.map(|row| {
                    (0..4)
                        .map(|i| controls[(span + i) % 4] * (row[i] * weights[(span + i) % 4] / 6.))
                        .sum::<Vector3>()
                });
                let p = a[0] / w[0];
                let first = (a[1] - p * w[1]) / w[0];
                let second = (a[2] - 2. * first * w[1] - p * w[2]) / w[0];
                let third = (a[3] - 3. * second * w[1] - 3. * first * w[2] - p * w[3]) / w[0];
                let right = |v: Vector3| Vector3::new(v.y, -v.x, 0.);
                let speed = first.length();
                let dot = first.dot(second);
                let normal = right(first) / speed;
                let normal_first = right(second) / speed - right(first) * (dot / speed.powi(3));
                let normal_second = right(third) / speed
                    - 2. * right(second) * (dot / speed.powi(3))
                    - right(first) * ((second.length_squared() + first.dot(third)) / speed.powi(3))
                    + 3. * right(first) * (dot * dot / speed.powi(5));
                let signed = if axis == 0 { distance } else { -distance };
                [
                    p + signed * normal,
                    first + signed * normal_first,
                    second + signed * normal_second,
                ]
            };
            let base = Arc::new(Surface::from(base));
            for distance in [-0.1, 0.1] {
                let range = [UVmm(lo), UVmm(hi)];
                let offset = Offset::new(base.clone(), distance, range, &OffsetOptions::default())
                    .expect("a closed base admits a bounded regular offset");
                let bounds = offset
                    .derivative_bounds(range[0], range[1])
                    .expect("certified bounds");
                assert_eq!(
                    offset.derivative_breaks()[axis],
                    (1..4)
                        .map(|k| lo[axis] + width[axis] * f64::from(k) / 4.)
                        .collect::<Vec<_>>()
                );
                for i in 0..=32 {
                    let t = f64::from(i) / 8.;
                    let expected = reference(t, distance);
                    let at = offset
                        .partial_derivatives::<3>(parameter(t, 1.))
                        .expect("bounded evaluation including both seam ends");
                    assert_eq!(
                        offset.partial_derivatives::<1>(parameter(t, 1.)),
                        Some([[at[0][0]]])
                    );
                    assert_eq!(
                        offset.partial_derivatives::<2>(parameter(t, 1.)),
                        Some([[at[0][0], at[0][1]], [at[1][0], Vector3::ZERO]])
                    );
                    assert!(
                        (back.transform_point(at[0][0]) - expected[0] - Vector3::Z).length()
                            <= EVALUATION_ROUNDING
                    );
                    let first = if axis == 0 { at[1][0] } else { at[0][1] };
                    let second = if axis == 0 { at[2][0] } else { at[0][2] };
                    assert!(
                        (first - expected[1] * (4. / width[axis])).length() <= EVALUATION_ROUNDING
                    );
                    // The final boundary uses the left third derivative of the base.
                    assert!(
                        (second - expected[2] * (4. / width[axis]).powi(2)).length()
                            <= EVALUATION_ROUNDING
                    );
                    assert!(first.length() <= bounds.first[axis]);
                    assert!(second.length() <= bounds.second[2 * axis]);
                    assert!(bounds.minimum_jacobian <= at[1][0].cross(at[0][1]).length());
                }
                for t in [0., 0.01, 3.99, 4.] {
                    let expected =
                        back.inverse_transform_point(reference(t, distance)[0] + Vector3::Z);
                    let projected = Surface::from(offset.clone())
                        .project(&expected, Some(parameter(2., 1.)))
                        .expect("the search finds the seam's neighbourhood");
                    let found = offset
                        .partial_derivatives::<1>(projected)
                        .expect("projection stays in the bounded domain")[0][0];
                    assert!((found - expected).length() <= PROJECTION_TOLERANCE);
                }
                assert_eq!(Surface::from(offset).periods(), [None, None]);
            }
        }
    }
}

#[test]
fn closed_base_flags_do_not_wrap_bounded_offsets_or_hide_boundary_discontinuity() {
    const EVALUATION_ROUNDING: f64 = 2e-12;
    let base = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, true)
            .expect("closed flag does not certify matching ends"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, true)
            .expect("closed flag on the other axis"),
        [(-1., 1.), (0., -1.), (1., 1.)]
            .into_iter()
            .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
            .collect(),
        None,
    )
    .expect("parabolic patch marked closed");
    let (base, back) =
        golf_core::geometry::NurbsSurface::standardised(base).expect("regular patch");
    let (lo, hi) = base.spline().domain();
    let base = Arc::new(Surface::from(base));
    let offset = Offset::new(base.clone(), 0.2, [UVmm(lo), UVmm(hi)], &Default::default())
        .expect("finite rectangle does not join its opposite sides");
    for (uv, x, y) in [(UVmm(lo), -1., 0.), (UVmm(hi), 1., 1.)] {
        let expected = Point3::new(x - 0.4 * x / 5_f64.sqrt(), y, 1. + 0.2 / 5_f64.sqrt());
        let actual = offset
            .partial_derivatives::<1>(uv)
            .expect("boundary evaluation")[0][0];
        assert!((back.transform_point(actual) - expected).length() <= EVALUATION_ROUNDING);
    }
    for range in [
        [UVmm(lo), UVmm(hi + (hi - lo))],
        [UVmm(lo - (hi - lo)), UVmm(hi)],
    ] {
        assert!(matches!(
            Offset::new(base.clone(), 0.2, range, &Default::default()),
            Err(GeometryError::SurfaceDomain)
        ));
    }
    assert_eq!(Surface::from(offset).periods(), [None, None]);
}

#[test]
fn offset_certification_refuses_focal_singularities_and_resource_exhaustion() {
    let (base, _, range) = parabolic_offset_base(false);
    for distance in [0.5, 0.6] {
        assert!(matches!(
            Offset::new(base.clone(), distance, range, &OffsetOptions::default()),
            Err(GeometryError::OffsetRegularity)
        ));
    }
    assert!(matches!(
        Offset::new(
            base.clone(),
            0.2,
            range,
            &OffsetOptions {
                max_patches: 1,
                ..OffsetOptions::default()
            }
        ),
        Err(GeometryError::OffsetRegularity)
    ));
    assert!(matches!(
        Offset::new(base.clone(), f64::NAN, range, &OffsetOptions::default()),
        Err(GeometryError::Coefficient)
    ));
    assert!(matches!(
        Offset::new(base, 0.2, [range[1], range[0]], &OffsetOptions::default()),
        Err(GeometryError::SurfaceDomain)
    ));
}

#[test]
fn offset_projection_finds_an_interior_foot_and_a_finite_boundary() {
    const PARAMETER_ROUNDING: f64 = 1e-8;
    let (base, _, range) = parabolic_offset_base(false);
    let offset = Offset::new(base, -0.2, range, &OffsetOptions::default()).expect("regular offset");
    let surface = Surface::from(offset.clone());
    for boundary in [false, true] {
        let uv = UVmm::new(
            (range[0].u() + range[1].u()) / 2.,
            if boundary {
                range[1].v()
            } else {
                (range[0].v() + range[1].v()) / 2.
            },
        );
        let at = offset.partial_derivatives::<2>(uv).expect("in domain");
        let query = at[0][0] - Vector3::Z * 0.1
            + if boundary {
                Vector3::Y * 0.1
            } else {
                Vector3::ZERO
            };
        for hint in [None, Some(range[0]), Some(uv)] {
            let found = surface.project(&query, hint).expect("a nearest point");
            assert!((found.0 - uv.0).length() <= PARAMETER_ROUNDING);
        }
    }
}

#[test]
fn a_saddle_offset_has_the_analytic_mixed_normal_derivatives() {
    const DERIVATIVE_ROUNDING: f64 = 2e-12;
    let base = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        vec![Point3::ZERO, Point3::Y, Point3::X, Point3::new(1., 1., 1.)],
        None,
    )
    .expect("bilinear saddle");
    let (base, back) =
        golf_core::geometry::NurbsSurface::standardised(base).expect("regular graph");
    let (lo, hi) = base.spline().domain();
    let width = hi - lo;
    let offset = Offset::new(
        Arc::new(base.into()),
        0.1,
        [UVmm(lo), UVmm(hi)],
        &OffsetOptions::default(),
    )
    .expect("regular saddle offset");
    for i in 0..=8 {
        for j in 0..=8 {
            let (u, v) = (i as f64 / 8., j as f64 / 8.);
            let g = (1. + u * u + v * v).sqrt();
            let w = Vector3::new(-v, -u, 1.);
            let n_u = -Vector3::Y / g - w * u / g.powi(3);
            let n_v = -Vector3::X / g - w * v / g.powi(3);
            let n_uu = 2. * Vector3::Y * u / g.powi(3) - w / g.powi(3) + 3. * w * u * u / g.powi(5);
            let n_uv = (Vector3::Y * v + Vector3::X * u) / g.powi(3) + 3. * w * u * v / g.powi(5);
            let n_vv = 2. * Vector3::X * v / g.powi(3) - w / g.powi(3) + 3. * w * v * v / g.powi(5);
            let at = offset
                .partial_derivatives::<3>(UVmm::new(lo.x + u * width.x, lo.y + v * width.y))
                .expect("in-domain offset");
            assert!(
                (back.transform_point(at[0][0]) - (Point3::new(u, v, u * v) + 0.1 * w / g))
                    .length()
                    <= DERIVATIVE_ROUNDING
            );
            for (actual, expected) in [
                (at[1][0], (Vector3::new(1., 0., v) + 0.1 * n_u) / width.x),
                (at[0][1], (Vector3::new(0., 1., u) + 0.1 * n_v) / width.y),
                (at[2][0], 0.1 * n_uu / width.x.powi(2)),
                (at[1][1], (Vector3::Z + 0.1 * n_uv) / (width.x * width.y)),
                (at[0][2], 0.1 * n_vv / width.y.powi(2)),
            ] {
                assert!((actual - expected).length() <= DERIVATIVE_ROUNDING);
            }
        }
    }
}

#[test]
fn offset_subdomains_use_interior_knot_derivatives_and_reject_internal_creases() {
    const DERIVATIVE_ROUNDING: f64 = 2e-12;
    let base = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0., 0., 1., 1., 1., 2., 2., 2., 2.],
            3,
            false,
        )
        .expect("two cubic spans"),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        [
            (0., 0.),
            (1. / 3., 0.),
            (2. / 3., 0.),
            (1., 1.),
            (4. / 3., 2.),
            (5. / 3., 4.),
            (2., 9.),
        ]
        .into_iter()
        .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
        .collect(),
        None,
    )
    .expect("piecewise cubic");
    let (base, _) = golf_core::geometry::NurbsSurface::standardised(base).expect("regular graph");
    let (lo, hi) = base.spline().domain();
    let u = base.spline().u_knots().knots()[4];
    let du = 2. / (hi.x - lo.x);
    let base = Arc::new(Surface::from(base));
    assert!(matches!(
        Offset::new(
            base.clone(),
            0.1,
            [UVmm(lo), UVmm(hi)],
            &OffsetOptions::default()
        ),
        Err(GeometryError::OffsetContinuity)
    ));
    for (range, third) in [
        ([UVmm(lo), UVmm::new(u, hi.y)], 6.),
        ([UVmm::new(u, lo.y), UVmm(hi)], 12.),
    ] {
        let offset = Offset::new(base.clone(), 0.1, range, &OffsetOptions::default())
            .expect("each smooth side admits an offset");
        let actual = offset
            .partial_derivatives::<3>(UVmm::new(u, (lo.y + hi.y) / 2.))
            .expect("the knot is on the declared boundary");
        // At x=1, z'=3 and z''=6; only z''' differs between the two cubic pieces.
        let g = 10_f64.sqrt();
        let n_xx = Vector3::new(
            -third / g.powi(3) + 324. / g.powi(5),
            0.,
            -(36. + 3. * third) / g.powi(3) + 972. / g.powi(5),
        );
        let expected = (Vector3::new(0., 0., 6.) + 0.1 * n_xx) * du * du;
        assert!((actual[2][0] - expected).length() <= DERIVATIVE_ROUNDING);
    }
}

#[test]
fn offset_second_derivatives_use_the_declared_side_of_a_c2_join() {
    const DERIVATIVE_ROUNDING: f64 = 2e-12;
    // S(u,v)=(u,v,max(u-1,0)³), with one simple cubic knot at u=1.
    let base = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false)
            .expect("C2 cubic join"),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        [(0., 0.), (1. / 3., 0.), (1., 0.), (5. / 3., 0.), (2., 1.)]
            .into_iter()
            .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
            .collect(),
        None,
    )
    .expect("piecewise cubic graph");
    let (base, _) = golf_core::geometry::NurbsSurface::standardised(base).expect("regular graph");
    let (lo, hi) = base.spline().domain();
    let knot = base.spline().u_knots().knots()[4];
    let du = 2. / (hi.x - lo.x);
    let base = Arc::new(Surface::from(base));
    for whole in [false, true] {
        let end = if whole {
            UVmm(hi)
        } else {
            UVmm::new(knot, hi.y)
        };
        let offset = Offset::new(
            base.clone(),
            0.1,
            [UVmm(lo), end],
            &OffsetOptions::default(),
        )
        .expect("C2 bases admit C1 offsets");
        let expected_breaks = if whole {
            [vec![knot], vec![]]
        } else {
            [vec![], vec![]]
        };
        assert_eq!(offset.derivative_breaks(), expected_breaks);
        let at = offset
            .partial_derivatives::<3>(UVmm::new(knot, (lo.y + hi.y) / 2.))
            .expect("join evaluation");
        let expected = if whole {
            -0.6 * du * du * Vector3::X
        } else {
            Vector3::ZERO
        };
        assert!((at[2][0] - expected).length() <= DERIVATIVE_ROUNDING);
    }
}

#[test]
fn an_offset_is_clamped_outside_its_rectangle() {
    let (base, _, range) = parabolic_offset_base(false);
    let offset = Offset::new(base, -0.2, range, &OffsetOptions::default()).expect("regular offset");
    let [lo, hi] = offset.rectangle();
    let middle = UVmm(lo.0 + (hi.0 - lo.0) / 2.);
    for (outside, inside) in [
        (
            UVmm::new(lo.u() - 1., middle.v()),
            UVmm::new(lo.u(), middle.v()),
        ),
        (
            UVmm::new(hi.u() + 1., middle.v()),
            UVmm::new(hi.u(), middle.v()),
        ),
        (
            UVmm::new(middle.u(), lo.v() - 1.),
            UVmm::new(middle.u(), lo.v()),
        ),
        (
            UVmm::new(middle.u(), hi.v() + 1.),
            UVmm::new(middle.u(), hi.v()),
        ),
    ] {
        assert_eq!(
            offset.partial_derivatives::<3>(outside),
            offset.partial_derivatives::<3>(inside)
        );
    }
}

#[test]
fn a_cones_offset_is_a_cone_moved_along_its_axis() {
    /// Rounding in evaluating both cones.
    const REDUCTION_ROUNDING: f64 = 1e-12;
    let options = OffsetOptions::default();
    for (radius, half_angle, heights) in [
        (2., 0.3, (0., 3.)),
        (2., -0.3, (0., 3.)),
        // Past the apex the radius is negative and the normal points the other way.
        (2., 0.3, (-15., -10.)),
    ] {
        let base = Arc::new(Surface::from(
            Cone::new(radius, half_angle).expect("a valid cone"),
        ));
        let range = [UVmm::new(0., heights.0), UVmm::new(4., heights.1)];
        for distance in [0.5, -0.5] {
            let offset =
                golf_core::geometry::offset_surface(base.clone(), distance, range, &options)
                    .expect("the offset stays clear of the apex");
            assert!(matches!(offset.surface.as_geometry(), Surface::Cone(_)));
            assert!(!offset.parameters.reverses_orientation());
            for i in 0..=8 {
                for j in 0..=8 {
                    let uv = UVmm::new(
                        4. * i as f64 / 8.,
                        heights.0 + (heights.1 - heights.0) * j as f64 / 8.,
                    );
                    let (p, [su, sv]) = base.point_and_derivatives(uv);
                    let expected = p + su.cross(sv).normalize() * distance;
                    let at = offset.parameters.apply(uv).expect("finite parameters");
                    let found = offset.surface.isometry * offset.surface.geometry.point(at);
                    assert!((found - expected).length() <= REDUCTION_ROUNDING, "{uv:?}");
                }
            }
        }
    }
    // An offset inwards that reaches the axis at the narrow end.
    let base = Arc::new(Surface::from(Cone::new(1., 0.3).expect("a valid cone")));
    let range = [UVmm::new(0., 0.), UVmm::new(4., 3.)];
    assert!(matches!(
        golf_core::geometry::offset_surface(base, -1.5, range, &options),
        Err(GeometryError::OffsetRegularity)
    ));
}

#[test]
fn partial_derivatives_agree_with_the_first_derivatives_and_their_differences() {
    /// How far the point and first derivatives may be from `point_and_derivatives`, by rounding.
    const SAME_ROUNDING: f64 = 1e-12;
    /// The step of the central differences of the first derivatives.
    const STEP: f64 = 1e-5;
    /// How far a second derivative may be from the central difference of the first ones, relative
    /// to its size: the third derivative's term in the step squared, and rounding over the step.
    const DIFFERENCED_SECOND: f64 = 1e-6;
    let revolution = golf_core::geometry::Revolution::new(
        Curve::Circle(golf_core::geometry::Circle::new(1., 2.).expect("an arc")),
        Isometry2::translation(3., 0.),
    )
    .expect("one deep");
    let (nurbs, _, _) = parabolic_offset_base(true);
    let surfaces = [
        Surface::Plane(golf_core::geometry::Plane),
        Surface::from(Cylinder::new(2.).expect("a radius")),
        Surface::from(Cone::new(2., 0.3).expect("a cone")),
        Surface::from(Sphere::new(3.).expect("a radius")),
        Surface::from(Torus::new(5., 1.).expect("a ring torus")),
        Surface::from(revolution),
        Surface::from(arch()),
        nurbs.as_ref().clone(),
    ];
    for surface in surfaces {
        for (u, v) in [(0.1, 0.2), (0.3, 0.45), (0.5, 0.8)] {
            let uv = UVmm::new(u, v);
            let d = surface
                .partial_derivatives::<3>(uv)
                .expect("the kind has derivatives");
            let (p, [su, sv]) = surface.point_and_derivatives(uv);
            assert!(
                (d[0][0] - p).length() <= SAME_ROUNDING * (1. + p.length()),
                "{surface:?}"
            );
            assert!((d[1][0] - su).length() <= SAME_ROUNDING * (1. + su.length()));
            assert!((d[0][1] - sv).length() <= SAME_ROUNDING * (1. + sv.length()));
            let along = |du: f64, dv: f64| surface.derivatives(UVmm::new(u + du, v + dv));
            let [uu, uv_] = [
                (along(STEP, 0.)[0] - along(-STEP, 0.)[0]) / (2. * STEP),
                (along(0., STEP)[0] - along(0., -STEP)[0]) / (2. * STEP),
            ];
            let vv = (along(0., STEP)[1] - along(0., -STEP)[1]) / (2. * STEP);
            for (exact, differenced) in [(d[2][0], uu), (d[1][1], uv_), (d[0][2], vv)] {
                assert!(
                    (exact - differenced).length() <= DIFFERENCED_SECOND * (1. + exact.length()),
                    "{surface:?} at {uv:?}: {exact:?} against {differenced:?}"
                );
            }
        }
    }
}

#[test]
fn an_offset_of_a_base_with_no_offset_is_unsupported_and_an_offset_keeps_its_base() {
    let range = [UVmm::new(0., 0.), UVmm::new(1., 1.)];
    let extrusion = Arc::new(Surface::from(arch()));
    assert!(matches!(
        golf_core::geometry::offset_surface(
            extrusion.clone(),
            0.1,
            range,
            &OffsetOptions::default()
        ),
        Err(GeometryError::UnsupportedOffset)
    ));
    assert!(matches!(
        Offset::new(extrusion, 0.1, range, &OffsetOptions::default()),
        Err(GeometryError::UnsupportedOffset)
    ));
    let (base, _, range) = parabolic_offset_base(false);
    let offset =
        Offset::new(base.clone(), -0.2, range, &OffsetOptions::default()).expect("regular offset");
    assert!(Arc::ptr_eq(offset.base(), &base));
    assert_eq!(offset.distance(), -0.2);
}

#[test]
fn a_placed_nurbs_profile_swept_along_a_line_is_where_its_frame_puts_it() {
    const ROUNDING: f64 = 1e-12;
    // Along x, with the frame's x along y: the profile's x goes to y and its y to z.
    let path = Placed::new(
        Curve::Line(Line::new(4.).expect("a length")),
        golf_spaces::Rigid::IDENTITY,
    );
    let frame = golf_core::geometry::HermiteFrame::new(
        path,
        &[
            (Umm(0.), Vector3::Y),
            (Umm(2.), Vector3::Y),
            (Umm(4.), Vector3::Y),
        ],
    )
    .expect("a steady frame along a line");
    let arc = golf_core::geometry::NurbsCurve::new(
        golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::bezier(2).expect("quadratic knots"),
            vec![
                golf_spaces::Point2::new(0.3, 0.),
                golf_spaces::Point2::new(0.3, 0.3),
                golf_spaces::Point2::new(0., 0.3),
            ],
            Some(vec![1., core::f64::consts::FRAC_1_SQRT_2, 1.]),
        )
        .expect("a quarter circle"),
    )
    .expect("a valid domain");
    let profile = Pcurve::new(
        Curve::Nurbs(arc),
        golf_spaces::Rigid::new(Isometry2::from_parts(
            golf_spaces::Vector2::new(0.1, -0.2),
            golf_spaces::Rotation2::from_angle(0.4),
        ))
        .expect("finite pcurve placement"),
    );
    let sweep = Sweep::new(
        profile.clone(),
        Arc::new(SweepFrame::interpolated(frame)),
        [Umm(0.5), Umm(3.5)],
    )
    .expect("a short profile along a line");
    let [lo, hi] = sweep.rectangle();
    let bounds = sweep.derivative_bounds(lo, hi).expect("finite bounds");
    for i in 0..=8 {
        for j in 0..=8 {
            let uv = UVmm::new(
                hi.u() * i as f64 / 8.,
                lo.v() + (hi.v() - lo.v()) * j as f64 / 8.,
            );
            let q = profile.point(Umm(uv.u())).0;
            let expected = Point3::new(uv.v(), q.x, q.y);
            let d = sweep
                .partial_derivatives::<3>(uv)
                .expect("second derivatives");
            assert!((d[0][0] - expected).length() <= ROUNDING, "{uv:?}");
            assert!(d[1][0].length() <= bounds.first[0]);
            assert!(d[0][1].length() <= bounds.first[1]);
            assert!(d[2][0].length() <= bounds.second[0]);
            assert!(d[1][0].cross(d[0][1]).length() >= bounds.minimum_jacobian);
        }
    }
}

/// Along x with the frame's x along y, the offset `(k v, c v²)` puts the origin at
/// `(v, k v, c v²)` while the sections stay in the planes `x = v`: a circle of radius `r` swept
/// so is `(y - k x)² + (z - c x²)² = r²`, not the pipe about the origin's curve.
#[test]
fn a_circle_swept_on_a_shifted_frame_keeps_its_sections_square_to_the_base_path() {
    const ROUNDING: f64 = 1e-12;
    let (length, k, c, r) = (4., 0.5, 0.25, 0.3);
    let path = Placed::new(
        Curve::Line(Line::new(length).expect("a length")),
        golf_spaces::Rigid::IDENTITY,
    );
    let base = SweepFrame::interpolated(
        golf_core::geometry::HermiteFrame::new(
            path,
            &[(Umm(0.), Vector3::Y), (Umm(length), Vector3::Y)],
        )
        .expect("a steady frame along a line"),
    );
    let offset = Pcurve::new(
        Curve::Nurbs(
            golf_core::geometry::NurbsCurve::new(
                golf_core::nurbs::Spline::new(
                    golf_core::nurbs::KnotVector::new(
                        vec![0., 0., 0., length, length, length],
                        2,
                        false,
                    )
                    .expect("quadratic knots"),
                    vec![
                        Point2::new(0., 0.),
                        Point2::new(k * length / 2., 0.),
                        Point2::new(k * length, c * length * length),
                    ],
                    None,
                )
                .expect("a parabola"),
            )
            .expect("a valid domain"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    let frame = SweepFrame::shifted(base, offset.clone()).expect("a shifted frame");
    assert!(frame.shift().is_some());
    assert_eq!(frame.constant_axis(), None);
    let bounds = frame.bounds(Umm(0.), Umm(length)).expect("inside the path");
    // The tangent stays put, so the origin runs along it at speed one.
    assert_eq!(bounds.minimum_speed, 1.);
    for j in 0..=16 {
        let v = length * j as f64 / 16.;
        let at = frame.derivatives::<3>(Umm(v)).expect("inside the path");
        let expected = [
            Vector3::new(v, k * v, c * v * v),
            Vector3::new(1., k, 2. * c * v),
            Vector3::new(0., 0., 2. * c),
        ];
        for (found, expected) in at.origin.iter().zip(expected) {
            assert!((*found - expected).length() <= ROUNDING, "{v}: {found:?}");
        }
        assert_eq!(at.axes[0][0], Vector3::Y);
        assert!(at.origin[1].length() <= bounds.origin[0] + ROUNDING);
        assert!(at.origin[2].length() <= bounds.origin[1] + ROUNDING);
    }
    let frame = Arc::new(frame);
    let profile = Pcurve::new(
        golf_core::geometry::Circle::full(r)
            .expect("the radius is positive")
            .into(),
        golf_spaces::Rigid::IDENTITY,
    );
    let sweep = Sweep::new(profile, frame.clone(), [Umm(0.), Umm(length)]).expect("a slanted tube");
    let [lo, hi] = sweep.rectangle();
    for i in 0..=8 {
        for j in 0..=8 {
            let uv = UVmm::new(
                hi.u() * i as f64 / 8.,
                lo.v() + (hi.v() - lo.v()) * j as f64 / 8.,
            );
            let p = sweep.point(uv);
            assert!((p.x - uv.v()).abs() <= ROUNDING, "{uv:?}: {p:?}");
            let off = golf_spaces::real::hypot(p.y - k * p.x, p.z - c * p.x * p.x) - r;
            assert!(off.abs() <= ROUNDING, "{uv:?}: {off}");
        }
    }
    // Reflected, the origin is reflected and the section planes with it.
    let mirror =
        golf_core::geometry::Mirror::new(Point3::new(1., -2., 0.5), Vector3::new(0.3, 1., -0.6))
            .expect("a plane");
    let mirrored = frame.mirrored(&mirror).expect("a reflected frame");
    for j in 0..=8 {
        let v = Umm(length * j as f64 / 8.);
        let [before, after] = [&*frame, &mirrored].map(|f| f.derivatives::<1>(v).expect("inside"));
        assert!(
            (after.origin[0] - mirror.point(before.origin[0])).length() <= ROUNDING,
            "{v:?}"
        );
        assert!((after.axes[0][0] - mirror.vector(before.axes[0][0])).length() <= ROUNDING);
        assert!((after.axes[1][0] + mirror.vector(before.axes[1][0])).length() <= ROUNDING);
    }
    // A shifted frame is not shifted again.
    assert_eq!(
        SweepFrame::shifted((*frame).clone(), offset).err(),
        Some(GeometryError::UndefinedFrame)
    );
}

/// Round a circle of radius 5 with x towards its centre, a steady offset `(d, e)` puts the
/// origin on the circle of radius `5 - d`, which runs along the tangent at `1 - d / 5` of the
/// path's speed: at least the bound's `1 - |(d, e)| / 5`.
#[test]
fn a_shifted_frame_round_a_circle_bounds_its_origin_and_its_speed_along_the_tangent() {
    const ROUNDING: f64 = 1e-12;
    let (d, e) = (1.5, -0.8);
    let path = Placed::new(
        Curve::Circle(golf_core::geometry::Circle::new(5., 6.).expect("an arc")),
        golf_spaces::Rigid::IDENTITY,
    );
    let base = SweepFrame::analytic(path, -Vector3::X, FrameMode::Frenet).expect("a frame");
    let offset = Pcurve::new(
        Curve::Nurbs(
            golf_core::geometry::NurbsCurve::new(
                golf_core::nurbs::Spline::new(
                    golf_core::nurbs::KnotVector::new(vec![0., 0., 6., 6.], 1, false)
                        .expect("linear knots"),
                    vec![Point2::new(d, e), Point2::new(d, e)],
                    None,
                )
                .expect("a steady point"),
            )
            .expect("a valid domain"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    let frame = SweepFrame::shifted(base, offset).expect("a shifted frame");
    let bounds = frame.bounds(Umm(0.), Umm(6.)).expect("inside the path");
    // The path's speed is one and its tangent turns at a fifth, less the offset's reach times that.
    assert_eq!(
        bounds.minimum_speed,
        1. - golf_spaces::Vector2::new(d, e).length() * 0.2
    );
    for j in 0..=16 {
        let at = frame
            .derivatives::<3>(Umm(6. * j as f64 / 16.))
            .expect("inside the path");
        let radial = Vector3::new(at.origin[0].x, at.origin[0].y, 0.);
        assert!((radial.length() - (5. - d)).abs() <= ROUNDING, "{j}");
        assert!((at.origin[0].z.abs() - e.abs()).abs() <= ROUNDING, "{j}");
        let along = at.origin[1].dot(at.axes[2][0]);
        assert!((along - (1. - d / 5.)).abs() <= ROUNDING, "{j}: {along}");
        assert!(at.origin[1].length() <= bounds.origin[0] + ROUNDING);
        assert!(at.origin[2].length() <= bounds.origin[1] + ROUNDING);
    }
}

#[test]
fn a_sweep_on_an_interpolated_frame_breaks_at_its_nodes_within_its_bounds() {
    const ROUNDING: f64 = 1e-12;
    // A planar spline in z = 0, with the frame's x along z all the way.
    let spline = golf_core::geometry::NurbsCurve::new(
        golf_core::nurbs::Spline::bezier(vec![
            Point3::new(0., -0.5, 0.),
            Point3::new(4. / 3., 0.5, 0.),
            Point3::new(8. / 3., -0.5, 0.),
            Point3::new(4., 0.5, 0.),
        ])
        .expect("a cubic"),
    )
    .expect("a valid domain");
    let span = spline.span();
    let nodes: [Umm; 11] = std::array::from_fn(|i| Umm(span * i as f64 / 10.));
    let frame = golf_core::geometry::HermiteFrame::new(
        Placed::new(Curve::Nurbs(spline), golf_spaces::Rigid::IDENTITY),
        &nodes.map(|u| (u, Vector3::Z)),
    )
    .expect("x across a planar path");
    let profile = Pcurve::new(
        golf_core::geometry::Circle::full(0.05)
            .expect("the radius is positive")
            .into(),
        golf_spaces::Rigid::IDENTITY,
    );
    let sweep = Sweep::new(
        profile,
        Arc::new(SweepFrame::interpolated(frame)),
        [nodes[0], nodes[10]],
    )
    .expect("a thin tube");
    assert_eq!(
        sweep.derivative_breaks()[1],
        nodes[1..10].iter().map(|n| n.0).collect::<Vec<_>>()
    );
    let [lo, hi] = sweep.rectangle();
    let bounds = sweep.derivative_bounds(lo, hi).expect("finite bounds");
    // Either side of each node, and between them.
    let vs = nodes[1..10]
        .iter()
        .flat_map(|n| [n.0 - 1e-9, n.0, n.0 + 1e-9])
        .chain((0..=16).map(|j| span * j as f64 / 16.));
    for v in vs {
        for i in 0..=8 {
            let uv = UVmm::new(hi.u() * i as f64 / 8., v);
            let d = sweep
                .partial_derivatives::<3>(uv)
                .expect("second derivatives");
            for (derivative, bound) in [
                (d[1][0], bounds.first[0]),
                (d[0][1], bounds.first[1]),
                (d[2][0], bounds.second[0]),
                (d[1][1], bounds.second[1]),
                (d[0][2], bounds.second[2]),
            ] {
                assert!(derivative.length() <= bound + ROUNDING, "{uv:?}");
            }
            assert!(d[1][0].cross(d[0][1]).length() + ROUNDING >= bounds.minimum_jacobian);
        }
    }
}

#[test]
fn a_loft_refined_from_a_hint_keeps_to_the_nearest_point_beside_it() {
    // Half a cylinder of radius 5, from (5, 0) round to (-5, 0), 10 high. Below it each end of the
    // arc is nearer than the points beside it, and the end at x = -5 is the nearer.
    let arc =
        golf_core::geometry::Circle::new(5., 5. * core::f64::consts::PI).expect("half a circle");
    let length = Curve::<Vector3>::Circle(arc).span();
    let at = |z: f64| golf_core::geometry::LoftSection {
        curve: Curve::Circle(arc),
        isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
            .expect("finite section placement"),
        range: (0., length),
    };
    let loft =
        golf_core::geometry::Loft::new(vec![at(0.), at(10.)], vec![0., 10.], length, false, None)
            .expect("the sections are apart");
    let surface = Surface::Loft(Box::new(loft));
    let p = Point3::new(-0.5, -3., 5.);
    // The heights to the rounding of the steps that find them.
    const ROUNDING: f64 = 1e-9;
    let nearest = surface.project(&p, None).expect("the point projects");
    assert_eq!(nearest.u(), length);
    let beside = surface
        .refine_from(&p, UVmm::new(0.2, 4.), 0.)
        .expect("the point is refined");
    assert_eq!(beside.u(), 0.);
    for uv in [nearest, beside] {
        assert!((uv.v() - 5.).abs() <= ROUNDING, "{uv:?}");
    }
}

#[test]
fn an_offset_of_a_turned_arc_is_the_arc_grown_or_shrunk_and_turned() {
    const TURNED_ROUNDING: f64 = 2e-12;
    let quarter = 3. * core::f64::consts::FRAC_PI_2;
    let up = |at: f64| {
        Isometry2::from_parts(
            golf_spaces::Vector2::new(at, 0.),
            golf_spaces::Rotation2::new(core::f64::consts::FRAC_PI_2),
        )
    };
    let turned = |arc: f64, placed: Isometry2| {
        let circle = golf_core::geometry::Circle::new(3., arc).expect("the arc is not zero");
        Arc::new(Surface::from(
            golf_core::geometry::Revolution::new(Curve::Circle(circle), placed)
                .expect("the profile is off the axis"),
        ))
    };
    let range = [UVmm::new(0., 0.), UVmm::new(2., quarter)];
    // A quarter of a circle of radius 3 about (3, 0), between its point furthest out and its top,
    // turned: a quarter of a torus whose tube reaches the axis. It runs up from the point furthest
    // out, turning anticlockwise, and down from the top, turning clockwise.
    // The normal points out from the centre of the arc turning anticlockwise, and in towards the
    // centre of the other, which a distance of 3 that way shrinks to its centre.
    for (base, shrunk) in [
        (turned(quarter, Isometry2::translation(3., 0.)), -3.),
        (turned(-quarter, up(3.)), 3.),
    ] {
        for distance in [-2., -0.5, 0.5, 1.] {
            let result = golf_core::geometry::offset_surface(
                base.clone(),
                distance,
                range,
                &OffsetOptions::default(),
            )
            .expect("the arc stays off the axis");
            assert!(matches!(
                result.surface.as_geometry(),
                Surface::Revolution(_)
            ));
            for i in 0..=8 {
                for j in 0..=8 {
                    let uv = UVmm::new(range[1].u() * i as f64 / 8., range[1].v() * j as f64 / 8.);
                    let mapped = result.parameters.apply(uv).expect("finite mapping");
                    let (point, [u, v]) = base.point_and_derivatives(uv);
                    let expected = point + distance * u.cross(v).normalize();
                    let actual = result
                        .surface
                        .isometry
                        .transform_point(result.surface.geometry.point(mapped));
                    assert!((actual - expected).length() <= TURNED_ROUNDING);
                    assert!(
                        mapped.u() >= result.domain[0].u() - TURNED_ROUNDING
                            && mapped.u() <= result.domain[1].u() + TURNED_ROUNDING
                            && mapped.v() >= result.domain[0].v() - TURNED_ROUNDING
                            && mapped.v() <= result.domain[1].v() + TURNED_ROUNDING
                    );
                }
            }
        }
        assert!(matches!(
            golf_core::geometry::offset_surface(base, shrunk, range, &OffsetOptions::default()),
            Err(GeometryError::OffsetRegularity)
        ));
    }
    // From the top round to where it touches the axis: grown, it would cross it.
    let inner = turned(quarter, up(3.));
    assert!(
        golf_core::geometry::offset_surface(inner.clone(), -0.5, range, &OffsetOptions::default())
            .is_ok()
    );
    assert!(matches!(
        golf_core::geometry::offset_surface(inner, 0.5, range, &OffsetOptions::default()),
        Err(GeometryError::OffsetRegularity)
    ));
}

#[test]
fn nurbs_extrusion_clones_reuse_section_preparation_for_local_bounds() {
    use golf_core::geometry::Extrusion;
    use golf_core::geometry::NurbsCurve;
    use golf_spaces::Point2;

    let section = Curve::Nurbs(
        NurbsCurve::new(
            golf_core::nurbs::Spline::bezier(vec![
                Point2::new(0., 0.),
                Point2::new(1. / 3., 0.),
                Point2::new(2. / 3., 0.),
                Point2::new(1., 1.),
            ])
            .expect("a cubic graph (t, t³)"),
        )
        .expect("a finite section"),
    );
    let extrusion = Extrusion::new(section, Isometry2::IDENTITY).expect("one deep");
    let copy = extrusion.clone();
    let span_bounds = |extrusion: &Extrusion| match extrusion.section() {
        Curve::Nurbs(n) => n.span_bounds().as_ptr(),
        _ => panic!("the section is a NURBS"),
    };
    assert_eq!(span_bounds(&copy), span_bounds(&extrusion));
    let (original, copy) = (Surface::from(extrusion), Surface::from(copy));
    [(0., 0.25), (0.25, 0.5), (0.75, 1.), (0., 1.)]
        .into_iter()
        .for_each(|(lo, hi)| {
            let (from, to) = (UVmm::new(lo, -2.), UVmm::new(hi, 3.));
            let bounds = original.second_bounds(from, to);
            assert!(bounds.error.is_proven());
            assert_eq!(bounds, copy.second_bounds(from, to));
            // The one span's `6·|P3 − 2·P2 + P1|`, whatever part of it the range covers.
            assert_eq!(bounds.value, [6., 0., 0.], "{lo}, {hi}");
        });
    assert!(
        !original
            .second_bounds(UVmm::new(-1., 0.), UVmm::new(0.5, 1.))
            .error
            .is_proven()
    );
}

/// How far a standardised patch's parameters may be from the lengths of its straight sides, by
/// rounding in measuring them.
const SIDE_ROUNDING: f64 = 1e-12;

#[test]
fn a_nurbs_surface_s_projections_stay_in_its_domain_its_clamped_rectangle() {
    // A flat patch over x and y from 0 to 1.
    let corners = [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec();
    let knots =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots");
    let nurbs = golf_core::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
        .expect("one point per control point");
    let (surface, isometry) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the patch has size");
    let surface = Surface::Nurbs(surface);
    // Standardised, each parameter runs along a side of the patch from 0 to its length, 1.
    let Some([UVmm(min), UVmm(max)]) = surface.clamped_rectangle() else {
        panic!("a NURBS surface has a clamped rectangle");
    };
    assert!(
        min.length() <= SIDE_ROUNDING
            && (max - golf_spaces::Point2::new(1., 1.)).length() <= SIDE_ROUNDING,
        "{min:?} {max:?}"
    );
    // A point past the patch's side projects to the side, inside the rectangle.
    let far = isometry.inverse_transform_point(Point3::new(3., 0.5, 0.));
    let uv = surface.project(&far, None).expect("the point projects");
    assert!(
        (0..2).all(|k| min[k] <= uv.0[k] && uv.0[k] <= max[k]),
        "{uv:?}"
    );
}

#[test]
fn an_imported_nurbs_collapses_sides_that_share_a_corner_to_one_point_and_says_how_far() {
    /// The length of the two short sides, in millimetres.
    const SHORT: f64 = 1. / 1024.;
    // A biquadratic patch whose sides u = 0 and v = 0 each run from the origin to (SHORT, 0, 0),
    // its other corners millimetres apart.
    let short = Point3::new(SHORT, 0., 0.);
    let net = vec![
        Point3::ZERO,
        short,
        short,
        short,
        Point3::new(1., 1., 1.),
        Point3::new(1., 3., 2.),
        short,
        Point3::new(3., 1., 2.),
        Point3::new(3., 3., 4.),
    ];
    let size = golf_spaces::rounding::size_of(net.iter().copied());
    let quadratic = || golf_core::nurbs::KnotVector::bezier(2).expect("degree 2 is valid");
    let surface = golf_core::nurbs::SplineSurface::new(quadratic(), quadratic(), net, None)
        .expect("nine points for two quadratics");
    let (imported, back, moved) = golf_core::geometry::NurbsSurface::imported(surface, 1e-3)
        .expect("clamped knots in both parameters");
    // Both sides go to the middle of their box, (SHORT / 2, 0, 0): no control point moves further
    // than half a side.
    assert_eq!(moved, SHORT / 2.);
    assert_eq!(
        imported.spline().degenerate_edges_within(0.),
        golf_core::nurbs::DegenerateEdges {
            u: [Some(0.), None],
            v: [Some(0.), None]
        }
    );
    let (min, _) = imported.spline().domain();
    let corner = back * imported.spline().point(min);
    assert!(
        (corner - Point3::new(SHORT / 2., 0., 0.)).length() <= golf_spaces::rounding::of(size),
        "{corner:?}"
    );
}

#[test]
fn an_imported_nurbs_is_closed_where_its_end_edges_meet_and_refused_where_unclamped_ones_do_not() {
    // Linear both ways; along v on unclamped knots over [1, 4], whose edges there are the first
    // and the last control points of each row.
    let surface = |last: Point3| {
        let row = [Point3::ZERO, Point3::X, Point3::new(1., 1., 0.), last];
        let net = [0., 1.]
            .into_iter()
            .flat_map(|z| row.map(|p| p + Vector3::new(0., 0., z)))
            .collect();
        golf_core::nurbs::SplineSurface::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
                .expect("clamped linear knots"),
            golf_core::nurbs::KnotVector::unclamped(vec![0., 1., 2., 3., 4., 5.], 1)
                .expect("knots in order"),
            net,
            None,
        )
        .expect("eight points for the knots")
    };
    let (closed, _, moved) =
        golf_core::geometry::NurbsSurface::imported(surface(Point3::ZERO), 1e-6)
            .expect("the ends along v meet");
    assert!(closed.spline().v_knots().is_closed());
    assert!(!closed.spline().u_knots().is_closed());
    assert_eq!(moved, 0.);
    assert_eq!(
        golf_core::geometry::NurbsSurface::imported(surface(Point3::Y), 1e-6).err(),
        Some(GeometryError::UnclampedStart { count: 2 })
    );
}

/// `nurbs` as a surface whose knots are its parameters, and its own tolerance.
fn nurbs_surface(nurbs: golf_core::nurbs::SplineSurface) -> (Surface, f64) {
    let surface = golf_core::geometry::NurbsSurface::new(nurbs);
    let tolerance = surface.tolerance();
    (Surface::Nurbs(surface), tolerance)
}

/// The point of `surface` nearest `p` that a projection with `hint` finds to `tolerance`, its
/// parameters and its distance from `p`.
fn projected(surface: &Surface, p: &Point3, hint: Option<UVmm>, tolerance: f64) -> (UVmm, f64) {
    let uv = surface
        .project_within(p, hint, tolerance)
        .expect("a NURBS projection settles");
    (uv, (surface.point(uv) - p).length())
}

/// The least distance from `p` to points of `surface` at a grid of `count` steps each way over its
/// domain.
fn sampled_nearest(
    surface: &golf_core::nurbs::SplineSurface,
    p: &Point3,
    count: [usize; 2],
) -> f64 {
    let (min, max) = surface.domain();
    (0..=count[0])
        .flat_map(|i| (0..=count[1]).map(move |j| (i, j)))
        .map(|(i, j)| {
            let st =
                golf_spaces::Vector2::new(i as f64 / count[0] as f64, j as f64 / count[1] as f64);
            (surface.point(min + (max - min) * st) - p).length()
        })
        .fold(f64::INFINITY, f64::min)
}

/// A parabolic sheet `S(u, v) = (u, v, u²)` over `u` in -2..2 and `v` in 0..1.
fn parabolic_sheet() -> golf_core::nurbs::SplineSurface {
    golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![-2., -2., -2., 2., 2., 2.], 2, false)
            .expect("valid"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid"),
        vec![
            Point3::new(-2., 0., 4.),
            Point3::new(-2., 1., 4.),
            Point3::new(0., 0., -4.),
            Point3::new(0., 1., -4.),
            Point3::new(2., 0., 4.),
            Point3::new(2., 1., 4.),
        ],
        None,
    )
    .expect("a degree 2 by 1 patch with matching knots is valid")
}

/// At `uv = (1, 0.5)` the line from the sheet to the query is normal to both derivatives, so Newton
/// iteration from there stops on the spot. The projection must search from a seed too.
#[test]
fn a_nurbs_projection_does_not_settle_for_a_hint_that_stopped_short() {
    let on_sheet = Point3::new(-1.5, 0.5, 2.25);
    let stationary_hint = golf_spaces::Point2::new(1., 0.5);
    let nurbs = golf_core::geometry::NurbsSurface::new(parabolic_sheet());
    assert_eq!(
        nurbs
            .newton_steps(
                &on_sheet,
                stationary_hint,
                golf_core::nurbs::DEFAULT_TOLERANCE
            )
            .uv,
        stationary_hint,
        "from the hint alone"
    );
    let (sheet, tolerance) = nurbs_surface(parabolic_sheet());
    let (_, distance) = projected(&sheet, &on_sheet, Some(UVmm(stationary_hint)), 0.);
    assert!(distance <= tolerance, "{distance} from the sheet");
}

#[test]
fn a_point_off_a_nurbs_sheet_projects_onto_it() {
    // u is the root of 4u³ + 6u - 1 = 0.
    const FOOT: UVmm = UVmm(golf_spaces::Point2::new(0.16374000103666317, 0.25));
    let (sheet, tolerance) = nurbs_surface(parabolic_sheet());
    let (uv, _) = projected(&sheet, &Point3::new(0.5, 0.25, -1.), None, 0.);
    let apart = (sheet.point(uv) - sheet.point(FOOT)).length();
    assert!(apart <= tolerance, "{uv:?} is {apart} from the foot");
}

/// The same point and sheet a million units out. Rounding there is several hundred times the
/// rounding near the origin, and still the foot is found within the tolerance.
#[test]
fn a_point_off_a_nurbs_sheet_a_million_units_out() {
    /// How far from its closed form the foot may be found by rounding a million units out: the
    /// gap between neighbouring values there, eight times over, as a search settles.
    const FAR_ROUNDING: f64 = 8. * f64::EPSILON * 1e6;
    // The root of 4u³ + 6u - 1 = 0, and the foot is at v = 0.25.
    const FOOT: UVmm = UVmm(golf_spaces::Point2::new(0.16374000103666317, 0.25));
    let offset = Vector3::new(6e5, 8e5, 0.);
    let sheet = parabolic_sheet();
    let net = sheet
        .homogeneous()
        .iter()
        .map(|h| golf_core::nurbs::Homogeneous::new(h.point() + offset, h.weight))
        .collect();
    let far = golf_core::nurbs::SplineSurface::from_homogeneous(
        sheet.u_knots().clone(),
        sheet.v_knots().clone(),
        net,
    )
    .expect("valid");
    let (far, _) = nurbs_surface(far);
    let (uv, _) = projected(&far, &(Point3::new(0.5, 0.25, -1.) + offset), None, 0.);
    let apart = (far.point(uv) - far.point(FOOT)).length();
    assert!(apart <= FAR_ROUNDING, "{uv:?} is {apart} from the foot");
}

/// A rational bicubic Bézier patch from `No000261_ASSY`, `#4`: half a sphere of radius 6.35
/// whose `u` edges are its poles.
fn half_sphere() -> golf_core::nurbs::SplineSurface {
    const NET: [(f64, f64, f64, f64); 16] = [
        (6.349999904632568, 0.0, -8.881784197001252e-16, 1.0),
        (
            6.350000381469727,
            0.0,
            -8.881784197001252e-16,
            0.3333333432674408,
        ),
        (
            6.350000381469727,
            0.0,
            -8.881784197001252e-16,
            0.3333333432674408,
        ),
        (6.349999904632568, 0.0, -8.881784197001252e-16, 1.0),
        (
            6.350000381469727,
            -12.700000762939453,
            -8.881784197001252e-16,
            0.3333333432674408,
        ),
        (
            6.349999904632568,
            -12.699999809265137,
            -25.399999618530273,
            0.1111111119389534,
        ),
        (
            6.349999904632568,
            12.699999809265137,
            -25.399999618530273,
            0.1111111119389534,
        ),
        (
            6.350000381469727,
            12.700000762939453,
            -2.4434797768995006e-15,
            0.3333333432674408,
        ),
        (
            -6.350000381469727,
            -12.700000762939453,
            -8.881784197001252e-16,
            0.3333333432674408,
        ),
        (
            -6.349999904632568,
            -12.699999809265137,
            -25.399999618530273,
            0.1111111119389534,
        ),
        (
            -6.349999904632568,
            12.699999809265137,
            -25.399999618530273,
            0.1111111119389534,
        ),
        (
            -6.350000381469727,
            12.700000762939453,
            -2.4434797768995006e-15,
            0.3333333432674408,
        ),
        (
            -6.349999904632568,
            -7.776507315392469e-16,
            -8.881784197001252e-16,
            1.0,
        ),
        (
            -6.350000381469727,
            -7.776507315392469e-16,
            -2.4434797768995006e-15,
            0.3333333432674408,
        ),
        (
            -6.350000381469727,
            7.776507315392469e-16,
            -2.4434797768995006e-15,
            0.3333333432674408,
        ),
        (
            -6.349999904632568,
            7.776507315392469e-16,
            -8.881784197001252e-16,
            1.0,
        ),
    ];
    const END: f64 = 19.949113845825195;
    golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., END, END, END, END], 3, false)
            .expect("valid"),
        golf_core::nurbs::KnotVector::bezier(3).expect("valid"),
        NET.iter()
            .map(|&(x, y, z, _)| Point3::new(x, y, z))
            .collect(),
        Some(NET.iter().map(|&(.., w)| w).collect()),
    )
    .expect("valid")
}

/// A rational bicubic Bézier patch from `No000261_ASSY`, `#24`: half a sphere of radius 9
/// whose `u` edges are its poles.
fn larger_half_sphere() -> golf_core::nurbs::SplineSurface {
    const NET: [(f64, f64, f64, f64); 16] = [
        (9.0, 5.329070518200751e-15, 0.0, 1.0),
        (9.0, 5.329070518200751e-15, 0.0, 0.3333333432674408),
        (9.0, 5.329070518200751e-15, 0.0, 0.3333333432674408),
        (9.0, 5.329070518200751e-15, 0.0, 1.0),
        (9.0, 18.0, 0.0, 0.3333333432674408),
        (9.0, 18.0, 36.0, 0.1111111119389534),
        (9.0, -18.0, 36.0, 0.1111111119389534),
        (9.0, -18.0, 2.204364281713743e-15, 0.3333333432674408),
        (-9.0, 18.0, 0.0, 0.3333333432674408),
        (-9.0, 18.0, 36.0, 0.1111111119389534),
        (-9.0, -18.0, 36.0, 0.1111111119389534),
        (-9.0, -18.0, 2.204364281713743e-15, 0.3333333432674408),
        (-9.0, 6.431252659057623e-15, 0.0, 1.0),
        (
            -9.0,
            6.4312530825740965e-15,
            2.204364281713743e-15,
            0.3333333432674408,
        ),
        (
            -9.0,
            4.22688837734388e-15,
            2.204364281713743e-15,
            0.3333333432674408,
        ),
        (-9.0, 4.22688837734388e-15, 1.3497838402737923e-31, 1.0),
    ];
    const END: f64 = 28.274333953857422;
    golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., END, END, END, END], 3, false)
            .expect("valid"),
        golf_core::nurbs::KnotVector::bezier(3).expect("valid"),
        NET.iter()
            .map(|&(x, y, z, _)| Point3::new(x, y, z))
            .collect(),
        Some(NET.iter().map(|&(.., w)| w).collect()),
    )
    .expect("valid")
}

/// How far a point found on a surface may be from where it was taken, by rounding.
const ON_NURBS: f64 = 1e-13;

/// Points this close to a pole were once left stuck on it.
#[test]
fn points_beside_a_nurbs_degenerate_edge_project_onto_themselves() {
    let (surface, _) = nurbs_surface(half_sphere());
    let distances = [
        golf_spaces::Point2::new(0.0054232200655869554, 0.7353366413171623),
        golf_spaces::Point2::new(19.938317670237268, 0.22617559646569896),
    ]
    .map(|uv| projected(&surface, &surface.point(UVmm(uv)), None, 0.).1);
    assert!(distances.iter().all(|&d| d <= ON_NURBS), "{distances:?}");
}

/// A point whose nearest point is on an edge of the domain, of a patch whose edges are not square
/// to each other. Clamping a step to the edge does not reach the nearest point on it.
#[test]
fn a_point_nearest_an_edge_of_a_skewed_nurbs_patch() {
    const DISTANCE: f64 = 1.118033988749895;
    let patch = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::bezier(1).expect("valid"),
        golf_core::nurbs::KnotVector::bezier(1).expect("valid"),
        vec![
            Point3::new(0., 0., 0.),
            Point3::new(3., 1., 0.),
            Point3::new(1., 0., 0.),
            Point3::new(4., 1., 0.),
        ],
        None,
    )
    .expect("valid");
    let (patch, _) = nurbs_surface(patch);
    let (uv, distance) = projected(&patch, &Point3::new(-1., 0.5, 0.), None, 0.);
    assert_eq!(uv, UVmm::new(0., 0.));
    assert_eq!(distance, DISTANCE, "Expected {DISTANCE} to the corner");
}

/// A search that holds `u` on a pole steps along it by dividing by a derivative that vanishes
/// there. This point once looped forever on the result.
#[test]
fn a_point_just_off_a_nurbs_surface_near_its_pole() {
    const OFF: f64 = 1e-3;
    let (surface, _) = nurbs_surface(larger_half_sphere());
    let uv = UVmm::new(0.1040042152239911, 0.21838185134943222);
    let [su, sv] = surface.derivatives(uv);
    let off = surface.point(uv) + su.cross(sv).normalize() * OFF;
    let (_, distance) = projected(&surface, &off, None, 0.);
    assert!((distance - OFF).abs() <= ON_NURBS, "{distance}");
}

/// A quarter of a cone with its apex at the origin: the `u = 0` edge collapses to it.
#[test]
fn a_point_on_a_nurbs_cone_projects_onto_itself() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let rim = [
        Point3::new(1., 0., 1.),
        Point3::new(1., 1., 1.),
        Point3::new(0., 1., 1.),
    ];
    let cone = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::bezier(1).expect("valid"),
        golf_core::nurbs::KnotVector::bezier(2).expect("valid"),
        std::iter::repeat_n(Point3::ZERO, 3).chain(rim).collect(),
        Some(vec![1., w, 1., 1., w, 1.]),
    )
    .expect("valid");
    let (cone, _) = nurbs_surface(cone);
    let on_cone = cone.point(UVmm::new(0.5, 0.25));
    let (_, distance) = projected(&cone, &on_cone, None, 0.);
    assert!(distance <= ON_NURBS, "{distance}");
}

/// A closed quadratic over the domain 2 to 6, its first two control points repeated at its end,
/// swept along a line: closed along u and open along v.
fn closed_nurbs_surface() -> golf_core::nurbs::SplineSurface {
    let points = [(1., 0., 0.), (0., 2., 1.), (-1., 1., 0.), (-1., -1., 2.)]
        .map(|(x, y, z)| Point3::new(x, y, z));
    let curve = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new((0..9).map(f64::from).collect(), 2, true)
            .expect("knots in order"),
        points.iter().chain(&points[..2]).copied().collect(),
        None,
    )
    .expect("six points for the knots");
    golf_core::nurbs::SplineSurface::new(
        curve.knots().clone(),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        curve
            .control_points()
            .flat_map(|p| [p, p + Vector3::new(0.5, 0., 3.)])
            .collect(),
        None,
    )
    .expect("a 6 by 2 net")
}

/// A rational bicubic-by-quadratic surface with two spans each way.
fn open_nurbs_surface() -> golf_core::nurbs::SplineSurface {
    let net = (0..5)
        .flat_map(|i| {
            (0..4).map(move |j| {
                let (x, y) = (i as f64, j as f64);
                Point3::new(x, y, ((x * 1.3).sin() + (y * 0.7).cos()) * 1.5)
            })
        })
        .collect();
    golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false)
            .expect("clamped"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false)
            .expect("clamped"),
        net,
        Some((0..20).map(|k| 1. + 0.4 * (k % 3) as f64).collect()),
    )
    .expect("a 5 by 4 net")
}

#[test]
fn nurbs_projections_are_as_near_as_any_point_sampled_from_the_surface() {
    for nurbs in [open_nurbs_surface(), closed_nurbs_surface()] {
        let aabb = nurbs.control_box();
        let (lo, hi) = (aabb.min - Vector3::ONE, aabb.max + Vector3::ONE);
        let (surface, tolerance) = nurbs_surface(nurbs.clone());
        let step = |k: usize| k as f64 / 4.;
        let around = (0..5)
            .flat_map(|i| (0..5).flat_map(move |j| (0..5).map(move |k| (i, j, k))))
            .map(|(i, j, k)| lo + (hi - lo) * Vector3::new(step(i), step(j), step(k)));
        for p in around {
            let (_, distance) = projected(&surface, &p, None, 0.);
            let nearest = sampled_nearest(&nurbs, &p, [150, 150]);
            assert!(
                distance <= nearest + tolerance,
                "{p}: {distance} from the surface, but a sampled point is {nearest}"
            );
        }
    }
}

#[test]
fn a_nurbs_projection_finds_the_nearest_point_of_the_whole_surface() {
    const WHOLE_NET: [(f64, f64, f64); 15] = [
        (0.2844580419789386, 0.6472997505639949, 2.4447162571510823),
        (0.24310924133372655, 1.3794683911403611, 1.3527063473075427),
        (0.4195973257381906, 2.3424920286855624, 2.171394190017815),
        (0.7128822585858544, 3.294245192185792, 0.1304212565855597),
        (0.11428987733590264, 4.758637995753153, 2.7158313130207845),
        (1.3166650976769905, 0.5506047688483012, 0.46401683798786186),
        (1.1258607057252257, 1.3357895043812742, 1.8236375097040467),
        (1.0857569311028707, 2.441574730761938, 0.5886063786236834),
        (1.3405121694528352, 3.327591592776841, 0.12448491458087241),
        (1.1292382272109782, 4.03365652403683, 0.49793130901682925),
        (2.0332894269223156, 0.6892332785729188, 0.16421973437350423),
        (2.2229841055951844, 1.213001613747135, 2.10321465452909),
        (2.5745246663066905, 2.617130020043802, 0.4599721748253236),
        (2.626961193680949, 3.0451152343769636, 2.8245780473960065),
        (2.4028275444062785, 4.421868710107478, 2.2339576264734475),
    ];
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 2., 2.], 1, false)
            .expect("linear knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false)
            .expect("cubic knots"),
        WHOLE_NET.map(|(x, y, z)| Point3::new(x, y, z)).to_vec(),
        None,
    )
    .expect("a 3 by 5 net for the knots");
    let p = Point3::new(-0.9445411173606452, 3.2475056419088135, 4.4152458745509975);
    let (surface, tolerance) = nurbs_surface(nurbs.clone());
    let (uv, distance) = projected(&surface, &p, None, 0.);
    assert_eq!(uv, UVmm::new(0., 2.));
    let sampled = sampled_nearest(&nurbs, &p, [200, 200]);
    assert!(
        distance <= sampled + tolerance,
        "{distance} from the point, but a sampled point is {sampled}"
    );
}

/// A cubic profile 3 long swept 0.01 along x, closed across the sweep though its two sides are
/// apart: a search that steps past one side wraps round to the other.
#[test]
fn a_projection_onto_a_nurbs_closed_where_its_sides_are_apart_is_within_the_tolerance() {
    const TOLERANCE: f64 = 0.002;
    const WIDTH: f64 = 0.01;
    let profile = [(0., 0.), (1., 0.5), (2., 0.5), (3., 0.)];
    let net = profile
        .iter()
        .flat_map(|&(y, z)| [Point3::new(0., y, z), Point3::new(WIDTH, y, z)])
        .collect::<Vec<_>>();
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("cubic knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, true)
            .expect("closed linear knots"),
        net,
        None,
    )
    .expect("a 4 by 2 net for the knots");
    // Off the side at x = WIDTH, a quarter of the way along.
    let p = Point3::new(WIDTH + 0.005, 0.75, 0.3);
    let (surface, _) = nurbs_surface(nurbs.clone());
    let (_, distance) = projected(&surface, &p, None, TOLERANCE);
    let sampled = sampled_nearest(&nurbs, &p, [400, 10]);
    assert!(
        distance <= sampled + TOLERANCE,
        "{distance} from the surface, but a sampled point is {sampled}"
    );
}

/// How far apart an extended surface and the original may be over the original's parameters.
const EXTENDED: f64 = 1e-11;

#[test]
fn an_extrusion_carried_on_past_its_section_ends_is_the_same_where_it_was() {
    let arch = arch();
    let span = arch.section().span();
    let surface = Surface::Extrusion(Box::new(arch));
    let (longer, shift) = surface.extended(0.5).expect("a NURBS section carries on");
    assert_eq!(shift, [0.5, 0.]);
    let Surface::Extrusion(extended) = &longer else {
        panic!("still an extrusion");
    };
    assert!((extended.section().span() - (span + 1.)).abs() <= EXTENDED);
    for k in 0..=10 {
        for v in [-2., 0., 3.] {
            let u = span * f64::from(k) / 10.;
            let moved = UVmm::new(u + shift[0], v + shift[1]);
            assert!((longer.point(moved) - surface.point(UVmm::new(u, v))).length() <= EXTENDED);
        }
    }
}

#[test]
fn an_extrusion_of_a_nurbs_section_is_a_nurbs_surface_with_its_parameters() {
    let arch = arch();
    let span = arch.section().span();
    let nurbs = arch
        .nurbs([-2., 3.])
        .expect("a valid surface")
        .expect("a NURBS section");
    assert_eq!(nurbs.v_knots().domain(), (-2., 3.));
    let nurbs = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs));
    let surface = Surface::Extrusion(Box::new(arch));
    for k in 0..=10 {
        for v in [-2., 0., 3.] {
            let uv = UVmm::new(span * f64::from(k) / 10., v);
            assert!((nurbs.point(uv) - surface.point(uv)).length() <= EXTENDED);
        }
    }
}

#[test]
fn a_nurbs_surface_carried_on_is_the_same_where_it_was_and_other_kinds_are_not_carried_on() {
    let knots = || {
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false)
            .expect("in order")
    };
    let net = (0..4)
        .flat_map(|i| {
            (0..4).map(move |j| Point3::new(f64::from(i), f64::from(j), f64::from(i * j) / 4.))
        })
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(knots(), knots(), net, None).expect("a patch");
    let surface = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs));
    let (longer, shift) = surface.extended(0.25).expect("a NURBS surface carries on");
    assert_eq!(shift, [0., 0.]);
    for i in 0..=8 {
        for j in 0..=8 {
            let uv = UVmm::new(0.25 * f64::from(i), 0.25 * f64::from(j));
            assert!((longer.point(uv) - surface.point(uv)).length() <= EXTENDED);
        }
    }
    assert!(
        Surface::Plane(golf_core::geometry::Plane)
            .extended(1.)
            .is_none()
    );
}

#[test]
fn a_nurbs_surface_carried_on_along_its_open_direction_keeps_the_period_of_its_closed_one() {
    let surface = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(
        closed_nurbs_surface(),
    ));
    assert_eq!(surface.periods(), [Some(4.), None]);
    let (longer, shift) = surface.extended(0.25).expect("a NURBS surface carries on");
    assert_eq!(shift, [0., 0.]);
    assert_eq!(longer.periods(), [Some(4.), None]);
    for i in 0..=8 {
        for j in 0..=4 {
            let uv = UVmm::new(2. + 0.5 * f64::from(i), 0.25 * f64::from(j));
            assert!((longer.point(uv) - surface.point(uv)).length() <= EXTENDED);
        }
    }
}

#[test]
fn a_sized_surface_at_parameters_times_the_factor_is_the_point_times_the_factor() {
    const BY: f64 = 2.5;
    // Rounding of the points, a few lengths long.
    const ROUNDING: f64 = 1e-12;
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 3., 3.], 1, false).expect("valid knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 2., 2.], 1, false).expect("valid knots"),
        vec![
            Point3::new(0., 0., 0.),
            Point3::new(0., 2., 1.),
            Point3::new(3., 0., 0.5),
            Point3::new(3., 2., 2.),
        ],
        None,
    )
    .expect("a bilinear patch");
    for surface in [
        Surface::Plane(golf_core::geometry::Plane),
        Surface::Cylinder(Cylinder::new(2.).expect("a radius")),
        Surface::Cone(Cone::new(2., 0.3).expect("a cone")),
        Surface::Sphere(Sphere::new(3.).expect("a radius")),
        Surface::Torus(Torus::new(5., 1.).expect("radii")),
        Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs)),
    ] {
        let sized = surface.sized(BY).expect("the surface sizes");
        for uv in [UVmm::new(0.3, 0.7), UVmm::new(1.1, 1.9)] {
            let at = sized.point(UVmm::new(uv.u() * BY, uv.v() * BY));
            assert!(
                (at - surface.point(uv) * BY).length() <= ROUNDING,
                "{surface:?} at {uv:?}"
            );
        }
    }
    assert_eq!(
        Surface::Cone(Cone::new(0., 0.3).expect("a cone to a point"))
            .sized(BY)
            .err(),
        Some(GeometryError::UnsupportedSurface)
    );
}

/// The polyline of the curve test of a request between two branches, a million from the origin,
/// run straight up z. A parameter request at `(X + 0.5, h, 0.5)` is unresolved, without a hint or
/// with one on either the first or the third sheet, where `h` is below the rounding of the
/// coordinates, `1e-6`, and finds the third sheet where `h` is well above it.
#[test]
fn a_parameter_request_between_two_sheets_as_near_within_rounding_is_unresolved() {
    const X: f64 = 1e6;
    const NEED: f64 = 1e-5;
    let surface = |h: f64| {
        let net = [(X, 0.), (X + 1., 0.), (X + 1., h), (X, h)]
            .iter()
            .flat_map(|&(x, y)| [Point3::new(x, y, 0.), Point3::new(x, y, 1.)])
            .collect::<Vec<_>>();
        let nurbs = golf_core::nurbs::SplineSurface::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 2., 3., 3.], 1, false)
                .expect("three linear spans"),
            golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
                .expect("linear knots"),
            net,
            None,
        )
        .expect("one point per control point");
        Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs))
    };
    let request = golf_core::geometry::ProjectionRequest::Parameter(NEED);
    for hint in [Some(UVmm::new(0.5, 0.5)), Some(UVmm::new(2.5, 0.5)), None] {
        for close in [1e-9, 1e-7] {
            assert_eq!(
                surface(close).project_for(&Point3::new(X + 0.5, close, 0.5), hint, request),
                Err(golf_core::geometry::ProjectError::Unsettled),
                "{close} from {hint:?}"
            );
        }
        let apart = 1e-3;
        let found = surface(apart)
            .project_for(&Point3::new(X + 0.5, apart, 0.5), hint, request)
            .expect("the third sheet is nearer by far more than rounding");
        assert!((found.u() - 2.5).abs() <= NEED && (found.v() - 0.5).abs() <= NEED);
    }
}

/// The bowl `S(u, v) = (u, v, u² + v²)` over `u` and `v` in -2..2, as one biquadratic Bézier patch.
fn bowl() -> Surface {
    /// The Bézier coefficients of `u²` over -2..2; those of `u` are -2, 0 and 2.
    const SQUARE: [f64; 3] = [4., -4., 4.];
    let net = (0..3)
        .flat_map(|i| {
            (0..3).map(move |j| {
                Point3::new(
                    2. * i as f64 - 2.,
                    2. * j as f64 - 2.,
                    SQUARE[i] + SQUARE[j],
                )
            })
        })
        .collect();
    let knots = golf_core::nurbs::KnotVector::new(vec![-2., -2., -2., 2., 2., 2.], 2, false)
        .expect("clamped quadratic knots");
    Surface::Nurbs(golf_core::geometry::NurbsSurface::new(
        golf_core::nurbs::SplineSurface::new(knots.clone(), knots, net, None)
            .expect("one point per control point"),
    ))
}

/// Points below the bowl, each moved off `S(u, v)` along the normal by 0.1 or 1 on an 11 by 11
/// grid of `(u, v)`, with that `(u, v)`. The bowl bounds the convex region above it, so each
/// point is nearest `S(u, v)`.
fn below_the_bowl() -> impl Iterator<Item = (Point3, UVmm)> {
    (0..=10)
        .flat_map(|i| (0..=10).map(move |j| (i, j)))
        .flat_map(|(i, j)| {
            let uv = UVmm::new(-1.8 + 0.36 * i as f64, -1.8 + 0.36 * j as f64);
            let up = Vector3::new(-2. * uv.u(), -2. * uv.v(), 1.).normalize();
            let on = Point3::new(uv.u(), uv.v(), uv.0.length_squared());
            [0.1, 1.].map(|off| (on - up * off, uv))
        })
}

/// A parameter request with no hint finds the point below the bowl at its `(u, v)`.
#[test]
fn points_below_a_bowl_project_without_a_hint_to_where_they_came_from() {
    /// How near the parameters found must be to `(u, v)`: the accuracy the request asks for.
    const NEED: f64 = 1e-6;
    let surface = bowl();
    let request = golf_core::geometry::ProjectionRequest::Parameter(NEED);
    for (p, uv) in below_the_bowl() {
        let found = surface
            .project_for(&p, None, request)
            .expect("the nearest point is unique");
        assert!(
            (found.0 - uv.0).length() <= NEED,
            "{p:?} from {uv:?} came back at {found:?}"
        );
    }
}

/// Parameter and foot requests with no hint at a need far above the coordinates' rounding find the
/// point below the bowl at its `(u, v)`.
#[test]
#[ignore = "a fine request with no hint onto a NURBS surface gives ProjectError::Unsettled for \
            about 30% of these points, though the nearest point is unique: the unhinted search \
            refuses answers it should give"]
fn points_below_a_bowl_project_finely_without_a_hint_to_where_they_came_from() {
    /// How near the parameters, or the point, found must be to `(u, v)`, or `S(u, v)`.
    const NEED: f64 = 1e-9;
    let surface = bowl();
    for (p, uv) in below_the_bowl() {
        let parameter = golf_core::geometry::ProjectionRequest::Parameter(NEED);
        let found = surface
            .project_for(&p, None, parameter)
            .expect("the nearest point is unique");
        assert!(
            (found.0 - uv.0).length() <= NEED,
            "{p:?} from {uv:?} came back at {found:?}"
        );
        let foot = golf_core::geometry::ProjectionRequest::Foot(NEED);
        let found = surface
            .project_for(&p, None, foot)
            .expect("the nearest point is unique");
        assert!(
            (surface.point(found) - surface.point(uv)).length() <= NEED,
            "{p:?} from {uv:?} came back at {found:?}"
        );
    }
}

#[test]
fn offset_cylinder_maps_a_rounded_trim_rotation_consistently() -> Result<(), GeometryError> {
    let offset = golf_core::geometry::offset_surface(
        Arc::new(Surface::from(Cylinder::new(100.)?)),
        10.,
        [UVmm::new(-150., -150.), UVmm::new(150., 150.)],
        &OffsetOptions::default(),
    )?;
    let (sin, cos) = golf_spaces::real::sin_cos(4_f64.to_radians());
    let rotation = golf_spaces::Rotation2::from_cos_sin_unchecked(
        f64::from(cos as f32),
        f64::from(sin as f32),
    );
    let source = Pcurve::new(
        Curve::Circle(golf_core::geometry::Circle::full(100.)?),
        golf_spaces::Rigid::new(Isometry2::from_rotation(rotation))?,
    );
    let trim = offset.parameters.pcurve(&source)?;
    for t in [0., source.span() / 4., source.span()] {
        let intended = offset
            .parameters
            .apply(source.point(Umm(t)))
            .expect("finite parameters");
        let actual = offset.surface.point(trim.point(Umm(t)));
        assert!(
            actual.distance(offset.surface.point(intended)) < golf_core::geometry::BASE_TOLERANCE
        );
    }
    Ok(())
}

#[test]
fn a_point_projects_onto_a_surface_on_a_line_at_its_foot_on_the_line() {
    // Every control point is on the line through the origin along (1, 2, 0), so the surface is
    // a stretch of that line, and every point of a curve across its parameters is nearest.
    let along = Point3::new(1., 2., 0.);
    let net = (0..6)
        .flat_map(|i| (0..4).map(move |j| along * f64::from(i + j)))
        .collect::<Vec<_>>();
    let u = [0.5839274421107752, 2.1075425159803065, 2.28231189300812];
    let v = [1.065271407258996, 3.5971866897542752];
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(
            vec![u[0], u[0], u[0], u[0], u[1], u[1], u[2], u[2], u[2], u[2]],
            3,
            false,
        )
        .expect("clamped cubic knots"),
        golf_core::nurbs::KnotVector::new(
            vec![v[0], v[0], v[0], v[0], v[1], v[1], v[1], v[1]],
            3,
            false,
        )
        .expect("clamped cubic knots"),
        net,
        None,
    )
    .expect("one point per control point");
    let surface = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs));
    let p = Point3::new(3.0707109425535455, 6.058062449191787, 0.08691809182645502);
    let uv = surface
        .project(&p, None)
        .expect("the surface has a nearest point");
    let foot = along * (p.dot(along) / along.length_squared());
    let rounding = golf_spaces::rounding::over(3, golf_spaces::rounding::size_of([p, foot]));
    assert!(
        surface.point(uv).distance(foot) <= rounding,
        "{:?} against {foot:?}",
        surface.point(uv)
    );
}

fn every_base() -> OffsetOptions {
    OffsetOptions {
        bases: golf_core::geometry::OffsetBases::Every,
        ..OffsetOptions::default()
    }
}

/// Checks `offset` of `base` at a grid inside its rectangle: each point is the base's moved
/// `distance` along its unit normal; its second derivatives agree with differences of its first;
/// and its derivatives are within the bounds it proved, its `|S_u × S_v|` above the least it
/// proved.
fn agrees_with_its_base(base: &Surface, offset: &Offset) {
    /// Rounding in evaluating the base, its normal and the offset.
    const SAME_ROUNDING: f64 = 1e-11;
    /// The step of the central differences of the first derivatives.
    const STEP: f64 = 1e-5;
    /// How far a second derivative may be from the central difference of the first ones, relative
    /// to its size: the third derivative's term in the step squared, and rounding over the step.
    const DIFFERENCED_SECOND: f64 = 1e-6;
    const GRID: usize = 6;
    let [lo, hi] = offset.rectangle();
    let bounds = offset
        .derivative_bounds(lo, hi)
        .expect("the offset is proven regular");
    for i in 0..=GRID {
        for j in 0..=GRID {
            let share = |k: usize| 0.05 + 0.9 * k as f64 / GRID as f64;
            let uv = UVmm::new(
                lo.u() + (hi.u() - lo.u()) * share(i),
                lo.v() + (hi.v() - lo.v()) * share(j),
            );
            let (p, [su, sv]) = base.point_and_derivatives(uv);
            let expected = p + su.cross(sv).normalize() * offset.distance();
            assert!(
                (offset.point(uv) - expected).length() <= SAME_ROUNDING,
                "{uv:?}: {:?} against {expected:?}",
                offset.point(uv)
            );
            let d = offset
                .partial_derivatives::<3>(uv)
                .expect("the offset has second derivatives");
            let along = |du: f64, dv: f64| offset.derivatives(UVmm::new(uv.u() + du, uv.v() + dv));
            let differenced = [
                (along(STEP, 0.)[0] - along(-STEP, 0.)[0]) / (2. * STEP),
                (along(0., STEP)[0] - along(0., -STEP)[0]) / (2. * STEP),
                (along(0., STEP)[1] - along(0., -STEP)[1]) / (2. * STEP),
            ];
            for (exact, differenced) in [d[2][0], d[1][1], d[0][2]].into_iter().zip(differenced) {
                assert!(
                    (exact - differenced).length() <= DIFFERENCED_SECOND * (1. + exact.length()),
                    "{uv:?}: {exact:?} against {differenced:?}"
                );
            }
            let first = [d[1][0], d[0][1]].map(|d| d.length());
            let second = [d[2][0], d[1][1], d[0][2]].map(|d| d.length());
            assert!(
                first
                    .iter()
                    .zip(bounds.first)
                    .all(|(d, b)| *d <= b + SAME_ROUNDING),
                "{uv:?}"
            );
            assert!(
                second
                    .iter()
                    .zip(bounds.second)
                    .all(|(d, b)| *d <= b + SAME_ROUNDING),
                "{uv:?}"
            );
            assert!(
                d[1][0].cross(d[0][1]).length() >= bounds.minimum_jacobian,
                "{uv:?}"
            );
        }
    }
}

/// An ellipse of radii 2 and 1 moved along z: its least radius of curvature is `1² / 2`.
fn elliptic_wall() -> Surface {
    let ellipse = golf_core::geometry::Ellipse::full(2., 1.).expect("an ellipse");
    golf_core::geometry::Extrusion::new(Curve::Ellipse(ellipse), Isometry2::IDENTITY)
        .expect("an extrusion")
        .into()
}

fn wall_range(wall: &Surface) -> [UVmm; 2] {
    let Surface::Extrusion(wall) = wall else {
        unreachable!("an extrusion")
    };
    [UVmm::new(0., 0.), UVmm::new(wall.section().span(), 3.)]
}

#[test]
fn every_base_moves_an_extrusion_where_its_section_allows() {
    let base = Arc::new(elliptic_wall());
    let range = wall_range(&base);
    assert!(matches!(
        golf_core::geometry::offset_surface(base.clone(), 0.4, range, &OffsetOptions::default()),
        Err(GeometryError::UnsupportedOffset)
    ));
    // Out from the ellipse any distance; in, short of the least radius of curvature, 0.5.
    for distance in [1., -0.4] {
        let moved =
            golf_core::geometry::offset_surface(base.clone(), distance, range, &every_base())
                .expect("regular");
        let Surface::Offset(offset) = moved.surface.as_geometry() else {
            panic!("not an offset: {:?}", moved.surface.geometry);
        };
        agrees_with_its_base(&base, offset);
    }
    assert!(matches!(
        golf_core::geometry::offset_surface(base, -0.6, range, &every_base()),
        Err(GeometryError::OffsetRegularity)
    ));
}

#[test]
fn every_base_says_why_an_offset_is_not_proven() {
    let base = Arc::new(elliptic_wall());
    let range = wall_range(&base);
    // Past the least radius of curvature the offset folds; short of it, two boxes are too few.
    assert!(matches!(
        golf_core::geometry::offset_surface(base.clone(), -0.6, range, &every_base()),
        Err(GeometryError::OffsetRegularity)
    ));
    let few = OffsetOptions {
        max_patches: 2,
        ..every_base()
    };
    assert_eq!(
        golf_core::geometry::offset_surface(base, 1., range, &few).err(),
        Some(GeometryError::OffsetPatchLimit(2))
    );
    // A profile turned from a point on the axis: there `S_u` vanishes.
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("cubic knots"),
        vec![
            Point2::new(0., 0.),
            Point2::new(3., 1.),
            Point2::new(3., 2.),
            Point2::new(2., 3.),
        ],
        None,
    )
    .expect("a cubic");
    let (profile, back) =
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("a long profile");
    let turned =
        golf_core::geometry::Revolution::new(Curve::Nurbs(profile), back).expect("a revolution");
    let range = [
        UVmm::new(0., 0.),
        UVmm::new(turned.u_scale(), turned.profile().span()),
    ];
    assert_eq!(
        golf_core::geometry::offset_surface(Arc::new(turned.into()), 0.3, range, &every_base())
            .err(),
        Some(GeometryError::OffsetBaseIrregular)
    );
}

/// A cubic profile from (2, 0) out to x = 3 and back to (2, 3), turned about z.
fn turned_cubic() -> Surface {
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("cubic knots"),
        vec![
            Point2::new(2., 0.),
            Point2::new(3., 1.),
            Point2::new(3., 2.),
            Point2::new(2., 3.),
        ],
        None,
    )
    .expect("a cubic");
    let (profile, back) =
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("a long profile");
    golf_core::geometry::Revolution::new(Curve::Nurbs(profile), back)
        .expect("clear of the axis")
        .into()
}

#[test]
fn every_base_moves_a_revolution_of_a_profile_that_is_not_a_circle() {
    let base = Arc::new(turned_cubic());
    let Surface::Revolution(turned) = base.as_ref() else {
        unreachable!("a revolution")
    };
    let range = [
        UVmm::new(0., 0.),
        UVmm::new(1.5 * turned.u_scale(), turned.profile().span()),
    ];
    for distance in [0.3, -0.3] {
        let offset = Offset::new(base.clone(), distance, range, &every_base()).expect("regular");
        agrees_with_its_base(&base, &offset);
    }
}

/// Far along its axis, the profile is no further from it, so its offset is proven within as few
/// boxes as near the origin.
#[test]
fn every_base_moves_a_revolution_far_along_its_axis() {
    let near = Arc::new(turned_cubic());
    let Surface::Revolution(turned) = near.as_ref() else {
        unreachable!("a revolution")
    };
    let far = golf_core::geometry::Revolution::new(
        turned.profile().clone(),
        Isometry2::from_translation(golf_spaces::Vector2::new(0., 1000.)) * turned.placed().raw(),
    )
    .expect("clear of the axis");
    let range = [
        UVmm::new(0., 0.),
        UVmm::new(1.5 * turned.u_scale(), turned.profile().span()),
    ];
    let within = |max_patches: usize| OffsetOptions {
        max_patches,
        ..every_base()
    };
    let few = (4..=14)
        .map(|k| within(1 << k))
        .find(|options| Offset::new(near.clone(), 0.3, range, options).is_ok())
        .expect("regular near the origin");
    let far = Arc::new(Surface::from(far));
    let offset = Offset::new(far.clone(), 0.3, range, &few).expect("regular far along the axis");
    agrees_with_its_base(&far, &offset);
}

/// A loft from a circle of radius 3 at z = 0 to an ellipse of radii 2 and 1.5 at z = 4, round.
fn round_loft() -> golf_core::geometry::Loft {
    let circle = golf_core::geometry::Circle::full(3.).expect("a circle");
    let ellipse = golf_core::geometry::Ellipse::full(2., 1.5).expect("an ellipse");
    let sections = vec![
        golf_core::geometry::LoftSection {
            curve: Curve::Circle(circle),
            isometry: golf_spaces::Rigid::IDENTITY,
            range: (0., circle.period()),
        },
        golf_core::geometry::LoftSection {
            curve: Curve::Ellipse(ellipse),
            isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., 4.))
                .expect("a placement"),
            range: (0., ellipse.period()),
        },
    ];
    golf_core::geometry::Loft::new(sections, vec![0., 4.], std::f64::consts::TAU, true, None)
        .expect("a loft")
}

#[test]
fn every_base_moves_a_loft() {
    let base = Arc::new(Surface::from(round_loft()));
    let range = [UVmm::new(0., 0.), UVmm::new(std::f64::consts::TAU, 4.)];
    for distance in [0.5, -0.5] {
        let offset = Offset::new(base.clone(), distance, range, &every_base()).expect("regular");
        agrees_with_its_base(&base, &offset);
    }
}

/// A loft through nine circles of the unit sphere about z, at heights from -0.5 to 0.5, with the
/// cubic spline through them whose knots average the heights.
fn sphere_zone() -> golf_core::geometry::Loft {
    let v = (0..9).map(|k| -0.5 + k as f64 / 8.).collect::<Vec<_>>();
    let sections = v
        .iter()
        .map(|&z| {
            let circle = golf_core::geometry::Circle::full((1. - z * z).sqrt()).expect("a circle");
            golf_core::geometry::LoftSection {
                curve: Curve::Circle(circle),
                isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
                    .expect("a placement"),
                range: (0., circle.period()),
            }
        })
        .collect();
    let knots = std::iter::repeat_n(v[0], 4)
        .chain((1..6).map(|j| v[j..j + 3].iter().sum::<f64>() / 3.))
        .chain(std::iter::repeat_n(v[8], 4))
        .collect::<Vec<_>>();
    let knots =
        golf_core::nurbs::KnotVector::new(knots, 3, false).expect("clamped increasing knots");
    let matrix = nalgebra::DMatrix::from_fn(9, 9, |j, k| knots.basis_values(v[j])[k]);
    let spline = golf_core::geometry::LoftSpline {
        knots,
        inverse: matrix
            .try_inverse()
            .expect("the basis is independent at the sections"),
    };
    golf_core::geometry::Loft::new(sections, v, std::f64::consts::TAU, true, Some(spline))
        .expect("the sections are apart")
}

/// A loft through many sections moves within the default number of boxes: the bounds of its
/// derivatives sum the sections before taking sizes, which keeps the sections' cancelling. The
/// range stops short of the last section so that no point checked is at a knot in `v`, where the
/// third derivative jumps.
#[test]
fn every_base_moves_a_loft_through_many_sections() {
    let base = Arc::new(Surface::from(sphere_zone()));
    let range = [UVmm::new(0., -0.5), UVmm::new(std::f64::consts::TAU, 0.45)];
    for distance in [0.3, -0.3] {
        let offset = Offset::new(base.clone(), distance, range, &every_base()).expect("regular");
        agrees_with_its_base(&base, &offset);
    }
}

/// A circle of radius 0.4 swept along a cubic in the plane z = 0, its frame's x along z.
fn wavy_pipe() -> Sweep {
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("cubic knots"),
        vec![
            Point3::new(0., 0., 0.),
            Point3::new(3., 2., 0.),
            Point3::new(6., -2., 0.),
            Point3::new(9., 0., 0.),
        ],
        None,
    )
    .expect("a cubic");
    let (path, back) = golf_core::geometry::NurbsCurve::standardised(nurbs).expect("a long path");
    let span = path.span();
    let samples = (0..=16)
        .map(|k| (Umm(span * k as f64 / 16.), Vector3::Z))
        .collect::<Vec<_>>();
    let frame = golf_core::geometry::HermiteFrame::new(
        Placed::new(
            Curve::Nurbs(path),
            golf_spaces::Rigid::new(back).expect("a placement"),
        ),
        &samples,
    )
    .expect("a frame");
    let profile = Pcurve::new(
        golf_core::geometry::Circle::full(0.4)
            .expect("the radius is positive")
            .into(),
        golf_spaces::Rigid::IDENTITY,
    );
    Sweep::new(
        profile,
        Arc::new(SweepFrame::interpolated(frame)),
        [Umm(0.), Umm(span)],
    )
    .expect("thin enough")
}

#[test]
fn every_base_moves_sweeps_along_helices_and_interpolated_frames() {
    // A tube's offset is proven regular over boxes a fraction of its radius across.
    let options = OffsetOptions {
        max_patches: 1 << 18,
        ..every_base()
    };
    for sweep in [helix_sweep(0.5, 3., 2., 1.5), wavy_pipe()] {
        let [lo, hi] = sweep.rectangle();
        let base = Arc::new(Surface::from(sweep));
        for distance in [0.2, -0.2] {
            let offset = Offset::new(base.clone(), distance, [lo, hi], &options).expect("regular");
            agrees_with_its_base(&base, &offset);
        }
    }
}

#[test]
fn every_base_moves_an_offset_by_the_sum_of_the_distances() {
    let base = Arc::new(elliptic_wall());
    let range = wall_range(&base);
    let inner = Offset::new(base.clone(), 0.2, range, &every_base()).expect("regular");
    let inner = Arc::new(Surface::from(inner));
    let moved = golf_core::geometry::offset_surface(inner.clone(), 0.3, range, &every_base())
        .expect("regular");
    let Surface::Offset(offset) = moved.surface.as_geometry() else {
        panic!("not an offset: {:?}", moved.surface.geometry);
    };
    assert!(Arc::ptr_eq(offset.base(), &base));
    assert_eq!(offset.distance(), 0.5);
    let back = golf_core::geometry::offset_surface(inner.clone(), -0.2, range, &every_base())
        .expect("regular");
    assert!(matches!(back.surface.as_geometry(), Surface::Extrusion(_)));
    assert!(matches!(
        golf_core::geometry::offset_surface(inner, 0.3, range, &OffsetOptions::default()),
        Err(GeometryError::UnsupportedOffset)
    ));
}

/// A quadratic in x and z whose second derivative jumps at its middle knot, moved along y.
fn bent_nurbs() -> Arc<Surface> {
    let net = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false)
            .expect("two quadratic spans"),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        [(0., 0.), (1., 1.), (2., 1.), (3., 3.)]
            .into_iter()
            .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
            .collect(),
        None,
    )
    .expect("a net");
    Arc::new(Surface::from(golf_core::geometry::NurbsSurface::new(net)))
}

#[test]
fn every_base_moves_a_nurbs_whose_second_derivatives_jump() {
    let base = bent_nurbs();
    let range = [UVmm::new(0., 0.), UVmm::new(2., 1.)];
    assert!(matches!(
        Offset::new(base.clone(), 0.2, range, &OffsetOptions::default()),
        Err(GeometryError::OffsetContinuity)
    ));
    let offset = Offset::new(base.clone(), 0.2, range, &every_base()).expect("regular");
    assert_eq!(offset.derivative_breaks(), [vec![1.], Vec::new()]);
    for half in [
        [UVmm::new(0., 0.), UVmm::new(1., 1.)],
        [UVmm::new(1., 0.), UVmm::new(2., 1.)],
    ] {
        let piece = Offset::new(base.clone(), 0.2, half, &every_base()).expect("regular");
        agrees_with_its_base(&base, &piece);
    }
}

/// Past the elliptic wall's greatest radius of curvature, 4, its offset is regular with its normal
/// reversed all over.
#[test]
fn every_base_moves_an_extrusion_past_every_radius_of_curvature_with_its_normal_reversed() {
    let base = Arc::new(elliptic_wall());
    let offset = Offset::new(base.clone(), -5., wall_range(&base), &every_base()).expect("regular");
    assert_eq!(offset.normal_sense(), Ok(-1.));
    assert_eq!(offset.turned_over(), Ok(TurnedOver::One));
    agrees_with_its_base(&base, &offset);
}

/// Tangents `1e-7` rad apart, moved by `A` with eigenvalues of one sign: the sign decides it,
/// however near the tangents are to each other. `A` scales by 0.5 and `-2` along `e₁` and by 0.25
/// and `-3` along `e₂`, both self-adjoint.
#[test]
fn turned_over_is_decided_for_tangents_nearly_along_each_other() {
    let su = Vector3::X;
    let sv = Vector3::new(1., 1e-7, 0.);
    let moved = |[a, b]: [f64; 2]| {
        let apply = |t: Vector3| Vector3::new(a * t.x, b * t.y, 0.);
        [apply(su), apply(sv)]
    };
    assert_eq!(
        TurnedOver::of([su, sv], moved([0.5, 0.25])),
        Some(TurnedOver::Neither)
    );
    assert_eq!(
        TurnedOver::of([su, sv], moved([-2., -3.])),
        Some(TurnedOver::Both)
    );
    assert_eq!(
        TurnedOver::of([su, sv], moved([0.5, -3.])),
        Some(TurnedOver::One)
    );
}

/// The torus of radii 1 and 0.5 within 30° of its outer equator has radii of curvature, from
/// inside, of 0.5 round the tube and 1.5 to 1.655 round the axis. Moved in by 1 it is past the
/// first only, its normal reversed; by 1.7, 2 or 3 past both, its normal kept but the surface
/// turned inside out; by 1.55 it folds.
#[test]
fn offsets_say_how_many_radii_of_curvature_they_are_past() {
    let base = Arc::new(Surface::from(Torus::new(1., 0.5).expect("a ring torus")));
    let tube = 0.5 * std::f64::consts::FRAC_PI_6;
    let range = [
        UVmm::new(0., -tube),
        UVmm::new(std::f64::consts::FRAC_PI_2, tube),
    ];
    let options = OffsetOptions::default();
    for (distance, turned) in [
        (0.3, TurnedOver::Neither),
        (-0.3, TurnedOver::Neither),
        (-1., TurnedOver::One),
        (-1.7, TurnedOver::Both),
        (-2., TurnedOver::Both),
        (-3., TurnedOver::Both),
    ] {
        let offset = Offset::new(base.clone(), distance, range, &options).expect("regular");
        assert_eq!(offset.turned_over(), Ok(turned), "{distance}");
        assert_eq!(
            offset.normal_sense(),
            Ok(turned.normal_sense()),
            "{distance}"
        );
        let moved = golf_core::geometry::offset_surface(base.clone(), distance, range, &options)
            .expect("regular");
        assert_eq!(moved.turned_over, turned, "{distance}");
    }
    assert_eq!(
        Offset::new(base.clone(), -1.55, range, &options).err(),
        Some(GeometryError::OffsetRegularity)
    );
    let cylinder = Arc::new(Surface::from(Cylinder::new(1.).expect("a positive radius")));
    let sphere = Arc::new(Surface::from(Sphere::new(1.).expect("a positive radius")));
    let square = [UVmm::new(0., -0.5), UVmm::new(1., 0.5)];
    for (surface, turned) in [(cylinder, TurnedOver::One), (sphere, TurnedOver::Both)] {
        let moved =
            golf_core::geometry::offset_surface(surface, -1.5, square, &options).expect("regular");
        assert_eq!(moved.turned_over, turned);
    }
}

/// The bent NURBS's first piece turns one way, with radii of curvature from 0.5 to 11.3, and its
/// second the other, from 0.25 to 22.4. Moved 20 towards the first piece's centres, each piece is
/// regular, the first turned over and the second not, so the offset folds along the knot between
/// them; moved 20 the other way, the second piece folds inside.
#[test]
fn every_base_refuses_an_offset_turned_over_on_one_piece_of_a_nurbs_only() {
    let base = bent_nurbs();
    let range = [UVmm::new(0., 0.), UVmm::new(2., 1.)];
    for half in [
        [UVmm::new(0., 0.), UVmm::new(1., 1.)],
        [UVmm::new(1., 0.), UVmm::new(2., 1.)],
    ] {
        Offset::new(base.clone(), -20., half, &every_base()).expect("each piece is regular");
    }
    for distance in [-20., 20.] {
        assert_eq!(
            Offset::new(base.clone(), distance, range, &every_base()).err(),
            Some(GeometryError::OffsetRegularity)
        );
    }
}

/// A periodic quadratic whose control points are the corners of a square of side 4 about the
/// origin, its second derivative jumping at every knot, the seam among them; and its knots from
/// the seam once round.
fn periodic_quadratic() -> (Curve<golf_spaces::Vector2>, Vec<f64>) {
    let corners = [(2., 2.), (-2., 2.), (-2., -2.), (2., -2.)];
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new((-2..=6).map(f64::from).collect(), 2, true)
            .expect("periodic quadratic knots"),
        (0..6)
            .map(|i| {
                let (x, y) = corners[i % 4];
                Point2::new(x, y)
            })
            .collect(),
        None,
    )
    .expect("a periodic quadratic");
    let (curve, _) = golf_core::geometry::NurbsCurve::standardised(nurbs).expect("a long curve");
    let knots = curve.spline().knots().knots()[2..=6].to_vec();
    (Curve::Nurbs(curve), knots)
}

/// Over a range across the seam of a periodic section, the seam is a break like any other knot.
#[test]
fn every_base_breaks_an_extrusion_of_a_periodic_section_at_its_seam() {
    let (section, knots) = periodic_quadratic();
    assert_eq!((knots[0], knots[4]), (0., section.span()));
    let wall: Surface = golf_core::geometry::Extrusion::new(section, Isometry2::IDENTITY)
        .expect("an extrusion")
        .into();
    let base = Arc::new(wall);
    let quarter = knots[1];
    let range = [UVmm::new(-quarter / 2., 0.), UVmm::new(quarter * 1.5, 3.)];
    let offset = Offset::new(base.clone(), 0.2, range, &every_base()).expect("regular");
    assert_eq!(offset.derivative_breaks(), [vec![0., knots[1]], Vec::new()]);
    agrees_with_its_base(&base, &offset);
}

/// A closed loft of two teardrops, each a quadratic from its point out and back to it, smooth but
/// for a corner at its ends: the corner is where the loft's `u` comes round, so its offset over a
/// whole turn does not close.
#[test]
fn every_base_refuses_a_closed_loft_whose_sections_turn_a_corner_where_they_close() {
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false)
            .expect("two quadratic spans"),
        vec![
            Point3::new(0., 0., 0.),
            Point3::new(4., 3., 0.),
            Point3::new(-4., 3., 0.),
            Point3::new(0., 0., 0.),
        ],
        None,
    )
    .expect("a quadratic");
    let (curve, back) = golf_core::geometry::NurbsCurve::standardised(nurbs).expect("a long curve");
    let span = curve.span();
    let sections = [0., 4.]
        .map(|z| golf_core::geometry::LoftSection {
            curve: Curve::Nurbs(curve.clone()),
            isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z) * back)
                .expect("a placement"),
            range: (0., span),
        })
        .to_vec();
    let loft =
        golf_core::geometry::Loft::new(sections, vec![0., 4.], span, true, None).expect("a loft");
    let base = Arc::new(Surface::from(loft));
    let range = [UVmm::new(0., 0.), UVmm::new(span, 4.)];
    for distance in [0.05, -0.05] {
        assert_eq!(
            Offset::new(base.clone(), distance, range, &every_base()).err(),
            Some(GeometryError::OffsetContinuity)
        );
    }
}

/// The clamped cubic loop through `(2, 0)` with its last control point but one at `(2, -end)`, and
/// the closed loft of it at `z = 0` and `z = 4`. Its ends meet with equal first derivatives where
/// `end` is 1.
fn clamped_loop_loft(end: f64) -> (Arc<Surface>, golf_core::geometry::NurbsCurve<Vector3>) {
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0., 0., 1., 2., 3., 4., 4., 4., 4.],
            3,
            false,
        )
        .expect("four clamped cubic spans"),
        [
            (2., 0.),
            (2., 1.),
            (0., 2.),
            (-2., 0.),
            (0., -2.),
            (2., -end),
            (2., 0.),
        ]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec(),
        None,
    )
    .expect("a cubic");
    let (curve, back) = golf_core::geometry::NurbsCurve::standardised(nurbs).expect("a long curve");
    let span = curve.span();
    let sections = [0., 4.]
        .map(|z| golf_core::geometry::LoftSection {
            curve: Curve::Nurbs(curve.clone()),
            isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z) * back)
                .expect("a placement"),
            range: (0., span),
        })
        .to_vec();
    let loft =
        golf_core::geometry::Loft::new(sections, vec![0., 4.], span, true, None).expect("a loft");
    (Arc::new(Surface::from(loft)), curve)
}

/// The loop of [`clamped_loop_loft`] with its end first derivatives `1e-9` of their length apart,
/// more than rounding: it may turn a corner where the loft's `u` comes round.
#[test]
fn every_base_refuses_a_closed_loft_whose_sections_end_derivatives_differ_past_rounding() {
    let (base, curve) = clamped_loop_loft(1. + 1e-9);
    let range = [UVmm::new(0., 0.), UVmm::new(curve.span(), 4.)];
    for distance in [0.05, -0.05] {
        assert_eq!(
            Offset::new(base.clone(), distance, range, &every_base()).err(),
            Some(GeometryError::OffsetContinuity)
        );
    }
}

/// A closed loft of two clamped cubics that are not periodic, but whose ends meet with one first
/// derivative: smooth where the loft's `u` comes round, which is a break there, as are the
/// cubics' knots.
#[test]
fn every_base_moves_a_closed_loft_whose_clamped_sections_close_smoothly() {
    let (base, curve) = clamped_loop_loft(1.);
    assert_eq!(curve.period(), None);
    let span = curve.span();
    let knots = curve.spline().knots().knots()[4..7].to_vec();
    // The checks of `agrees_with_its_base` fall between the knots of each range.
    for distance in [0.05, -0.05] {
        let whole = [UVmm::new(0., 0.), UVmm::new(span, 4.)];
        let offset = Offset::new(base.clone(), distance, whole, &every_base()).expect("regular");
        assert_eq!(offset.derivative_breaks(), [knots.clone(), Vec::new()]);
        assert_eq!(offset.periods(), [Some(span), None]);
        let turn = [UVmm::new(span / 8., 0.), UVmm::new(span * 9. / 8., 4.)];
        let offset = Offset::new(base.clone(), distance, turn, &every_base()).expect("regular");
        let mut breaks = knots.clone();
        breaks.push(span);
        assert_eq!(offset.derivative_breaks(), [breaks, Vec::new()]);
        agrees_with_its_base(&base, &offset);
        let across = [UVmm::new(span * 0.7, 0.), UVmm::new(span * 1.2, 4.)];
        let offset = Offset::new(base.clone(), distance, across, &every_base()).expect("regular");
        assert_eq!(
            offset.derivative_breaks(),
            [vec![knots[2], span], Vec::new()]
        );
        agrees_with_its_base(&base, &offset);
    }
}

#[test]
fn a_spindle_projects_its_inner_equator() {
    for minor in [1.5, 2., 2.5] {
        let s = Surface::from(golf_core::geometry::Revolution::torus(1., minor).expect("spindle"));
        let query = Point3::X;
        // Every point on the near profile circle is minor from its centre. On the far
        // longitude the nearest foot on the inner equator is only |2 - minor| away.
        let expected = Point3::X * (minor - 1.);
        let uv = s.project(&query, None).expect("unique inner equator");
        assert!(s.point(uv).distance(expected) < 1e-12);
        let uv = s
            .project_for(
                &query,
                Some(uv),
                golf_core::geometry::ProjectionRequest::Parameter(1e-9),
            )
            .expect("hinted foot");
        assert!(s.point(uv).distance(expected) < 1e-12);
        assert_eq!(
            s.project(&Point3::ZERO, None),
            Err(golf_core::geometry::ProjectError::Ambiguous)
        );
    }
}

#[test]
fn a_profile_can_cross_the_axis_between_samples() {
    for arc in [core::f64::consts::TAU * 2., -core::f64::consts::TAU * 2.] {
        let profile = Curve::Circle(golf_core::geometry::Circle::new(2., arc).expect("circle"));
        for centre in [-2.001, -2., -1.999] {
            let placement =
                Isometry2::from_parts(Point2::new(centre, 0.), golf_spaces::real::rotation2(0.049));
            let result = golf_core::geometry::Revolution::new(profile.clone(), placement);
            if centre <= -2. {
                assert!(matches!(result, Err(GeometryError::Radius(_))));
            } else {
                let revolution = result.expect("positive lobe");
                assert!((revolution.u_scale() - 0.001).abs() < 1e-10);
                assert!(revolution.uses_extent_scale());
                let s = Surface::from(revolution);
                let uv = UVmm::new(0., 0.);
                let point = s.point(uv);
                assert!(
                    s.point(s.project(&point, Some(uv)).expect("project back"))
                        .distance(point)
                        < 1e-10
                );
            }
        }
    }
}

#[test]
fn a_knot_snapped_to_the_offset_boundary_keeps_legacy_support() {
    use golf_core::geometry::OffsetBases;
    let knots =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 1., 2., 2., 2., 2.], 3, false)
            .expect("cubic with a C1 join");
    assert_eq!(
        OffsetBases::spline_axis(&knots, [0., 1. + f64::EPSILON]).expect("snapped interval"),
        (OffsetBases::TorusAndSmoothNurbs, [0., 1.])
    );
    assert_eq!(
        OffsetBases::spline_axis(&knots, [0., 1.1])
            .expect("crosses the join")
            .0,
        OffsetBases::Every
    );
}

#[test]
fn curvature_bounds_of_elementary_surfaces_are_their_largest_principal_curvatures() {
    // A torus's curvatures are `1 / r` and `cos θ / (R + r cos θ)`, the second `1 / (R - r)` at
    // its inner equator.
    let torus =
        Surface::Torus(golf_core::geometry::Torus::new(5., 1.5).expect("the torus is valid"));
    let (lo, hi) = (UVmm::new(0., 0.), UVmm::new(1., 1.));
    assert_eq!(torus.curvature_bound(lo, hi), Some(1. / 1.5));
    let thin =
        Surface::Torus(golf_core::geometry::Torus::new(2., 1.5).expect("the torus is valid"));
    assert_eq!(thin.curvature_bound(lo, hi), Some(1. / (2. - 1.5)));
    // A cone's is `cos(half angle) / radius`, largest at its smallest radius over the box; none
    // across its apex.
    let cone = Surface::Cone(Cone::new(2., 0.4).expect("the cone is valid"));
    let tan = 0.4_f64.tan();
    let bound = cone
        .curvature_bound(UVmm::new(0., 1.), UVmm::new(1., 3.))
        .expect("the box is off the apex");
    let exact = 0.4_f64.cos() / (2. + tan);
    assert!(
        (bound - exact).abs() <= golf_spaces::rounding::of(exact),
        "{bound} {exact}"
    );
    let apex = -2. / tan;
    assert_eq!(
        cone.curvature_bound(UVmm::new(0., apex - 1.), UVmm::new(1., 0.)),
        None
    );
}

/// Each surface's proven bounds on its first and second derivatives over a box hold at a grid of
/// points in it; a plane's are exact, and kinds with no such bounds give none.
#[test]
fn box_derivative_bounds_hold_over_the_box() {
    let ellipse = golf_core::geometry::Ellipse::full(3., 2.).expect("the radii are positive");
    let extrusion = Surface::from(
        golf_core::geometry::Extrusion::new(Curve::Ellipse(ellipse), Isometry2::IDENTITY)
            .expect("an extrusion"),
    );
    let profile = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("cubic knots"),
        vec![
            Point2::new(3., 0.),
            Point2::new(4., 1.),
            Point2::new(4., 2.),
            Point2::new(3., 3.),
        ],
        None,
    )
    .expect("a cubic");
    let (profile, back) =
        golf_core::geometry::NurbsCurve::standardised(profile).expect("a profile");
    let revolution = Surface::from(
        golf_core::geometry::Revolution::new(Curve::Nurbs(profile), back)
            .expect("clear of the axis"),
    );
    let loft = Surface::from(
        golf_core::geometry::Loft::new(loft_sections()[..2].to_vec(), vec![0., 4.], 8., true, None)
            .expect("the sections are apart"),
    );
    let path = golf_core::geometry::Circle::full(10.).expect("a circle");
    let frame = SweepFrame::analytic(
        Placed::new(Curve::Circle(path), golf_spaces::Rigid::IDENTITY),
        Vector3::X,
        FrameMode::RotationMinimizing,
    )
    .expect("a frame");
    let tube = Pcurve::new(
        golf_core::geometry::Circle::full(3.)
            .expect("a circle")
            .into(),
        golf_spaces::Rigid::IDENTITY,
    );
    let sweep = Surface::from(
        Sweep::new(tube, Arc::new(frame), [Umm(0.), Umm(path.period())]).expect("a tube"),
    );
    let range = [UVmm::new(0., 0.), UVmm::new(ellipse.period(), 5.)];
    let options = OffsetOptions {
        bases: golf_core::geometry::OffsetBases::Every,
        ..OffsetOptions::default()
    };
    let offset = Surface::from(
        Offset::new(Arc::new(extrusion.clone()), 0.5, range, &options).expect("regular"),
    );
    let (lo, hi) = (UVmm::new(1., 0.5), UVmm::new(4., 2.5));
    for surface in [&extrusion, &revolution, &loft, &sweep, &offset] {
        let bounds = surface
            .box_derivative_bounds(lo, hi)
            .expect("proven bounds");
        for i in 0..=8 {
            for j in 0..=8 {
                let uv = UVmm::new(
                    lo.u() + (hi.u() - lo.u()) * f64::from(i) / 8.,
                    lo.v() + (hi.v() - lo.v()) * f64::from(j) / 8.,
                );
                // A loft gives its first derivatives alone: its second come from central
                // differences of them.
                let found = match surface.partial_derivatives::<3>(uv) {
                    Some(d) => [d[1][0], d[0][1], d[2][0], d[1][1], d[0][2]].map(|v| v.length()),
                    None => {
                        let [su, sv] = surface.derivatives(uv);
                        let along = |du: f64, dv: f64| {
                            let [a, b] = surface.derivatives(UVmm::new(uv.u() + du, uv.v() + dv));
                            let [c, d] = surface.derivatives(UVmm::new(uv.u() - du, uv.v() - dv));
                            [(a - c) / (2. * (du + dv)), (b - d) / (2. * (du + dv))]
                        };
                        let ([suu, suv], [_, svv]) = (along(DIFFERENCE, 0.), along(0., DIFFERENCE));
                        // Each difference also holds the rounding of the derivatives over the step.
                        let noise =
                            golf_spaces::rounding::of(su.length().max(sv.length())) / DIFFERENCE;
                        let second =
                            |v: Vector3| (v.length() - noise).max(0.) * (1. - DIFFERENCE_SHARE);
                        [
                            su.length(),
                            sv.length(),
                            second(suu),
                            second(suv),
                            second(svv),
                        ]
                    }
                };
                for k in 0..5 {
                    assert!(
                        found[k] <= bounds[k],
                        "{surface:?} at {uv:?}: {found:?} {bounds:?}"
                    );
                }
            }
        }
    }
    assert_eq!(
        Surface::Plane(golf_core::geometry::Plane).box_derivative_bounds(lo, hi),
        Some([1., 1., 0., 0., 0.])
    );
    let cylinder = Surface::Cylinder(Cylinder::new(3.).expect("the radius is positive"));
    assert_eq!(cylinder.box_derivative_bounds(lo, hi), None);
    // Past the end of a parameter that is not periodic there is no bound; along a periodic one,
    // past the range, there are, at least those inside it.
    let below = UVmm::new(lo.u(), -0.5);
    assert_eq!(sweep.box_derivative_bounds(below, hi), None);
    assert_eq!(offset.box_derivative_bounds(below, hi), None);
    let round = UVmm::new(ellipse.period() + 1., hi.v());
    let past = extrusion
        .box_derivative_bounds(lo, round)
        .expect("bounds round the period");
    let inside = extrusion
        .box_derivative_bounds(lo, hi)
        .expect("bounds inside");
    assert!((0..5).all(|k| past[k] >= inside[k]), "{past:?} {inside:?}");
}

/// The step of the central differences of a loft's first derivatives.
const DIFFERENCE: f64 = 1e-5;
/// The share of a central difference of step [`DIFFERENCE`] that its truncation error, below the
/// step squared times the third derivatives over 6, and its rounding may take for these smooth
/// sections.
const DIFFERENCE_SHARE: f64 = 1e-4;
