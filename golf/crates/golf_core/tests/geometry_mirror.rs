/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The mirror part of the contract in src/geometry/CONTRACT.md.

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Angle;
use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Coordinates;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Ellipse;
use golf_core::geometry::Extrusion;
use golf_core::geometry::FrameMode;
use golf_core::geometry::GeometryError;
use golf_core::geometry::HermiteFrame;
use golf_core::geometry::Line;
use golf_core::geometry::Loft;
use golf_core::geometry::LoftSection;
use golf_core::geometry::Map;
use golf_core::geometry::Mapped;
use golf_core::geometry::Mirror;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Offset;
use golf_core::geometry::OffsetOptions;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Piece;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Polyline;
use golf_core::geometry::Revolution;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::Sphere;
use golf_core::geometry::Spiral;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Torus;
use golf_core::geometry::Turning;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::UvMap;
use golf_core::nurbs::KnotVector;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation2;
use golf_spaces::Rotation3;
use golf_spaces::Vector1;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// How far a reflected point may be from the point reflected, in millimetres, on geometry a few
/// millimetres across.
const ROUNDING: f64 = 1e-12;
/// How near two unit normals must be.
const NORMAL_ROUNDING: f64 = 1e-12;
/// How long the cross product of a surface's derivatives must be for its normal to be compared:
/// shorter only at a pole or apex.
const DEGENERATE: f64 = 1e-9;

fn mirror() -> Mirror {
    Mirror::new(Point3::new(1., -2., 0.5), Vector3::new(0.3, 1., -0.6)).expect("a plane")
}

/// A placement turned about no axis of its frame and moved off the origin.
fn placed() -> golf_spaces::Rigid<Isometry3> {
    golf_spaces::Rigid::new(Isometry3::from_parts(
        Vector3::new(2., 1., -3.),
        Rotation3::from_axis_angle(Vector3::new(1., 2., 3.).normalize(), 0.7),
    ))
    .expect("finite placement")
}

fn cubic(points: [Point2; 4]) -> golf_core::nurbs::NurbsCurve<Vector2> {
    golf_core::nurbs::NurbsCurve::new(
        KnotVector::bezier(3).expect("degree 3"),
        points.to_vec(),
        None,
    )
    .expect("a cubic")
}

/// A map from zero to `span` that is a cubic in `u`, not linear.
fn bent(span: f64, to: f64) -> Map {
    Map::nurbs(
        golf_core::nurbs::NurbsCurve::new(
            KnotVector::new(vec![0., 0., 0., 0., span, span, span, span], 3, false)
                .expect("clamped cubic knots"),
            [0.1, 0.9 * to, 0.3 * to, to].map(Vector1::new).to_vec(),
            None,
        )
        .expect("four points"),
    )
    .expect("starts at zero")
}

/// Each surface kind `Mirror` reflects, with parameters inside it to look at.
fn surfaces() -> Vec<(&'static str, Surface, Vec<UVmm>)> {
    let grid = |u: [f64; 2], v: [f64; 2]| {
        (0..=3)
            .flat_map(|i| {
                (0..=3).map(move |j| {
                    UVmm::new(
                        u[0] + (u[1] - u[0]) * i as f64 / 3.,
                        v[0] + (v[1] - v[0]) * j as f64 / 3.,
                    )
                })
            })
            .collect::<Vec<_>>()
    };
    let p = Point2::new;
    let nurbs = golf_core::nurbs::NurbsSurface::new(
        KnotVector::bezier(2).expect("degree 2"),
        KnotVector::bezier(2).expect("degree 2"),
        (0..3)
            .flat_map(|i| {
                (0..3).map(move |j| {
                    Point3::new(i as f64, j as f64, 0.5 * ((i * j) as f64 - 1.).abs())
                })
            })
            .collect(),
        Some(vec![1., 0.8, 1., 1.2, 1., 0.9, 1., 1.1, 1.]),
    )
    .expect("a rational patch");
    let ring = |radius: f64, z: f64| LoftSection {
        curve: Curve::Circle(Circle::new(radius, TAU).expect("a whole circle")),
        isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
            .expect("finite section placement"),
        range: (0., TAU * radius),
    };
    let loft = Loft::new(
        vec![ring(2., 0.), ring(3., 4.)],
        vec![0., 4.],
        10.,
        true,
        None,
    )
    .expect("a loft between two rings");
    let helix = |mode| {
        let path = golf_core::geometry::Sinusoid::helix(3., 2., 1.5).expect("a helix");
        let span = path.span();
        let frame = SweepFrame::analytic(
            Placed::new(Curve::Sinusoid(path), golf_spaces::Rigid::IDENTITY),
            Vector3::new(-1., 0., 0.3),
            mode,
        )
        .expect("a frame");
        let profile = Pcurve::new(
            Curve::Ellipse(Ellipse::new(0.5, 0.3, 0.2, 5.).expect("an arc")),
            golf_spaces::Rigid::new(Isometry2::from_parts(
                Vector2::new(0.1, -0.2),
                Rotation2::new(0.4),
            ))
            .expect("finite pcurve placement"),
        );
        let sweep =
            Sweep::new(profile, Arc::new(frame), [Umm(0.5), Umm(span - 0.5)]).expect("a sweep");
        Surface::from(sweep)
    };
    let interpolated = {
        let path = NurbsCurve::new(
            golf_core::nurbs::NurbsCurve::new(
                KnotVector::bezier(3).expect("degree 3"),
                vec![
                    Point3::ZERO,
                    Point3::new(3., 1., 0.),
                    Point3::new(6., -1., 2.),
                    Point3::new(9., 0., 1.),
                ],
                None,
            )
            .expect("a cubic"),
        )
        .expect("a path");
        let span = path.span();
        let samples = (0..=16)
            .map(|i| {
                let t = i as f64 / 16.;
                (Umm(t * span), Vector3::new(0., 0.2 * t, 1.))
            })
            .collect::<Vec<_>>();
        let frame = HermiteFrame::new(
            Placed::new(Curve::Nurbs(path), golf_spaces::Rigid::IDENTITY),
            &samples,
        )
        .expect("a frame through the directions");
        let profile = Pcurve::new(
            Curve::Line(Line::new(1.5).expect("a length")),
            golf_spaces::Rigid::new(Isometry2::from_parts(
                Vector2::new(-0.5, 0.3),
                Rotation2::new(1.),
            ))
            .expect("finite pcurve placement"),
        );
        Surface::from(
            Sweep::new(
                profile,
                Arc::new(SweepFrame::interpolated(frame)),
                [Umm(0.), Umm(span)],
            )
            .expect("a sweep"),
        )
    };
    let tube = Offset::new(
        Arc::new(Surface::Torus(Torus::new(4., 1.).expect("a torus"))),
        0.5,
        [UVmm::new(1., 0.5), UVmm::new(9., 4.)],
        &OffsetOptions::default(),
    )
    .expect("an outer offset");
    let raised = Offset::new(
        Arc::new(Surface::Nurbs(Box::new(
            golf_core::geometry::NurbsSurface::new(nurbs.clone()),
        ))),
        0.1,
        [UVmm::new(0.05, 0.05), UVmm::new(0.95, 0.95)],
        &OffsetOptions::default(),
    )
    .expect("an offset of the rational patch");
    vec![
        ("a plane", Surface::Plane(Plane), grid([-2., 3.], [-1., 4.])),
        (
            "a cylinder",
            Surface::Cylinder(Cylinder::new(2.).expect("a radius")),
            grid([0., 10.], [-1., 3.]),
        ),
        (
            "a cone widening",
            Surface::Cone(Cone::new(3., 0.3).expect("a cone")),
            grid([0., 15.], [-1., 3.]),
        ),
        (
            "a cone narrowing",
            Surface::Cone(Cone::new(1., -0.3).expect("a cone")),
            grid([0., 5.], [0., 2.]),
        ),
        (
            "a cone from its apex",
            Surface::Cone(Cone::new(0., 0.4).expect("a cone")),
            grid([0., 4.], [0., 2.]),
        ),
        (
            "a sphere",
            Surface::Sphere(Sphere::new(2.).expect("a radius")),
            grid([0., 10.], [-3., 3.]),
        ),
        (
            "a torus",
            Surface::Torus(Torus::new(4., 1.).expect("a torus")),
            grid([0., 20.], [0., 6.]),
        ),
        (
            "a half circle turned",
            Surface::Revolution(Box::new(
                Revolution::new(
                    Curve::Circle(Circle::new(1., PI).expect("an arc")),
                    Isometry2::from_parts(Vector2::new(3., 0.5), Rotation2::new(-PI / 2.)),
                )
                .expect("off the axis"),
            )),
            grid([0., 20.], [0., 3.]),
        ),
        (
            "a spline extruded",
            Surface::Extrusion(Box::new(
                Extrusion::new(
                    Curve::Nurbs(
                        NurbsCurve::new(cubic([p(0., 0.), p(2., 3.), p(4., -1.), p(6., 1.)]))
                            .expect("a spline"),
                    ),
                    Isometry2::from_parts(Vector2::new(1., 1.), Rotation2::new(0.4)),
                )
                .expect("a section"),
            )),
            grid([0., 7.], [-2., 3.]),
        ),
        (
            "a rational patch",
            Surface::Nurbs(Box::new(golf_core::geometry::NurbsSurface::new(nurbs))),
            grid([0.05, 0.95], [0.05, 0.95]),
        ),
        (
            "a loft between rings",
            Surface::Loft(Box::new(loft)),
            grid([0., 10.], [0., 4.]),
        ),
        (
            "an ellipse's arc swept along a helix by its Frenet frame",
            helix(FrameMode::Frenet),
            grid([0., 4.], [0.5, 20.]),
        ),
        (
            "an ellipse's arc swept along a helix turning as little as it can",
            helix(FrameMode::RotationMinimizing),
            grid([0., 4.], [0.5, 20.]),
        ),
        (
            "a line swept along a spline by an interpolated frame",
            interpolated,
            grid([0., 1.5], [0., 9.]),
        ),
        (
            "a torus offset outwards",
            Surface::Offset(Box::new(tube)),
            grid([1., 9.], [0.5, 4.]),
        ),
        (
            "a rational patch offset",
            Surface::Offset(Box::new(raised)),
            grid([0.05, 0.95], [0.05, 0.95]),
        ),
    ]
}

/// `uv` on the mirrored surface, by `map`.
fn mapped(map: UvMap, uv: UVmm) -> UVmm {
    match map {
        UvMap::Same => uv,
        UvMap::NegateU => UVmm::new(-uv.u(), uv.v()),
        UvMap::NegateV => UVmm::new(uv.u(), -uv.v()),
    }
}

fn unit_normal(placed: &Placed<Surface>, uv: UVmm) -> Option<Vector3> {
    let [su, sv] = placed.geometry.derivatives(uv);
    let n = placed.isometry.rotation() * su.cross(sv);
    (n.length() > DEGENERATE).then(|| n.normalize())
}

#[test]
fn conjugated_placement_matches_reflect_place_reflect() {
    let mirror = Mirror::new(Point3::new(2., -1., 3.), Vector3::new(1., 2., 3.))
        .expect("the normal is nonzero");
    let placement = Isometry3::from_parts(
        Vector3::new(4., 5., -2.),
        golf_spaces::real::rotation3(Vector3::Y, PI / 3.),
    );
    let conjugated = mirror
        .conjugate(golf_spaces::Rigid::new(placement).expect("finite placement"))
        .expect("finite conjugate");
    for point in [Point3::ZERO, Point3::X, Point3::Y, Point3::new(2., 3., 4.)] {
        let expected = mirror.point(placement * mirror.point(point));
        assert!((conjugated * point - expected).length() <= ROUNDING);
    }
}

#[test]
fn a_mirrored_surface_at_its_mapped_parameters_is_the_surface_reflected() {
    let mirror = mirror();
    for (name, surface, at) in surfaces() {
        let placed = Placed::new(surface, placed());
        let (mirrored, map) = mirror.surface(&placed).expect("the kind is reflected");
        assert_eq!(
            core::mem::discriminant(mirrored.as_geometry()),
            core::mem::discriminant(placed.as_geometry()),
            "{name}"
        );
        for &uv in &at {
            let reflected = mirror.point(placed.isometry * placed.geometry.point(uv));
            let found = mirrored.isometry * mirrored.geometry.point(mapped(map, uv));
            assert!(
                (found - reflected).length() <= ROUNDING,
                "{name} at {uv:?}: {found:?} against {reflected:?}"
            );
            // A reflection turns a normal against the surface's, unless the map turns it back.
            if let (Some(n), Some(m)) = (
                unit_normal(&placed, uv),
                unit_normal(&mirrored, mapped(map, uv)),
            ) {
                let expected = match map.turns_over() {
                    true => mirror.vector(n),
                    false => -mirror.vector(n),
                };
                assert!(
                    (m - expected).length() <= NORMAL_ROUNDING,
                    "{name} at {uv:?}: {m:?} against {expected:?}"
                );
            }
        }
    }
}

/// A three-piece map from zero to `span`, of each kind made of pieces.
fn pieced(span: f64) -> [Map; 2] {
    let breaks = vec![0., span / 3., 2. * span / 3., span];
    let pieces = |offsets: [f64; 3]| {
        offsets
            .iter()
            .map(|&offset| Piece {
                offset,
                a: 0.8,
                b: 0.2,
                c: 0.1,
            })
            .collect::<Vec<_>>()
    };
    [
        Map::Turning(
            Turning::new(0.5, breaks.clone(), pieces([0., 0.3, 0.6])).expect("a turning map"),
        ),
        Map::Angle(Angle::new(1.5, breaks, pieces([0.1, 0.5, 0.9])).expect("an angle map")),
    ]
}

/// Each curve kind `reflected` handles, of coordinates `V`, from 2D points lifted by `lift`.
fn curves<V: golf_spaces::Coords>(lift: impl Fn(Point2) -> V) -> Vec<(&'static str, Curve<V>)> {
    let p = Point2::new;
    let nurbs = |points: [Point2; 4]| {
        let net = points.map(&lift);
        NurbsCurve::new(
            golf_core::nurbs::NurbsCurve::new(
                KnotVector::bezier(3).expect("degree 3"),
                net.to_vec(),
                Some(vec![1., 0.7, 1.3, 1.]),
            )
            .expect("a rational cubic"),
        )
        .expect("a spline")
    };
    let circle = Curve::Circle(Circle::new(2., -2.).expect("an arc"));
    let [turning, angle] = pieced(5.);
    let coordinates = Coordinates::new(
        (0..V::DIM)
            .map(|i| match i {
                0 => bent(5., 4.),
                1 => turning.clone(),
                _ => angle.clone(),
            })
            .collect(),
    )
    .expect("the maps span the same");
    let angles = Coordinates::new(
        (0..V::DIM)
            .map(|i| match i {
                0 => turning.clone(),
                1 => angle.clone(),
                _ => bent(5., -2.),
            })
            .collect(),
    )
    .expect("the maps span the same");
    vec![
        ("a line", Curve::Line(Line::new(3.).expect("a length"))),
        ("an arc run backwards", circle.clone()),
        (
            "a circle",
            Curve::Circle(Circle::new(1.5, TAU).expect("a whole circle")),
        ),
        (
            "an ellipse's arc from part way round, run backwards",
            Curve::Ellipse(Ellipse::new(3., 1., 0.7, -2.).expect("an arc")),
        ),
        (
            "a rational spline",
            Curve::Nurbs(nurbs([p(0., 0.), p(1., 2.), p(3., -1.), p(4., 1.)])),
        ),
        (
            "a sinusoid",
            Curve::Sinusoid(
                Sinusoid::new(
                    lift(p(1., 0.2)),
                    lift(p(0.3, -1.)),
                    lift(p(-0.5, 0.7)),
                    1.3,
                    6.,
                )
                .expect("a sinusoid"),
            ),
        ),
        (
            "a spiral",
            Curve::Spiral(
                Spiral::new(
                    lift(p(1., 0.2)),
                    lift(p(0.3, -1.)),
                    lift(p(-0.5, 0.7)),
                    lift(p(0.2, 0.1)),
                    lift(p(-0.1, 0.3)),
                    1.3,
                    6.,
                )
                .expect("a spiral"),
            ),
        ),
        (
            "a polyline",
            Curve::Polyline(
                Polyline::new(vec![lift(p(0., 0.)), lift(p(2., 1.)), lift(p(3., -2.))])
                    .expect("three points"),
            ),
        ),
        (
            "an arc at a rate of its own",
            Curve::Mapped(
                Mapped::new(
                    circle,
                    golf_core::nurbs::NurbsCurve::new(
                        KnotVector::new(vec![0., 0., 0., 3., 3., 3.], 2, false)
                            .expect("clamped quadratic knots"),
                        [0., 3., 4.].map(Vector1::new).to_vec(),
                        None,
                    )
                    .expect("three points"),
                )
                .expect("under the limit"),
            ),
        ),
        (
            "coordinates of a spline and pieces",
            Curve::Coordinates(coordinates),
        ),
        ("coordinates of pieces", Curve::Coordinates(angles)),
    ]
}

/// Parameters along `curve`, ends included.
fn along<V: golf_spaces::Coords>(curve: &Curve<V>) -> impl Iterator<Item = Umm> {
    let span = curve.span();
    (0..=12).map(move |i| Umm(span * i as f64 / 12.))
}

#[test]
fn a_mirrored_curve_at_the_same_parameter_is_the_curve_reflected() {
    let mirror = mirror();
    let lift = |q: Point2| Vector3::new(q.x, q.y, 0.3 * q.x - 0.2 * q.y);
    for (name, curve) in curves(lift) {
        let placed = Placed::new(curve, placed());
        let mirrored = mirror.curve(&placed).expect("the kind is reflected");
        for u in along(&placed.geometry) {
            let reflected = mirror.point(placed.isometry * placed.geometry.point(u));
            let found = mirrored.isometry * mirrored.geometry.point(u);
            assert!(
                (found - reflected).length() <= ROUNDING,
                "{name} at {u:?}: {found:?} against {reflected:?}"
            );
        }
    }
}

#[test]
fn a_mapped_pcurve_at_the_same_parameter_is_the_pcurve_mapped() {
    let isometry = Isometry2::from_parts(Vector2::new(1., -2.), Rotation2::new(0.9));
    for map in [UvMap::Same, UvMap::NegateU, UvMap::NegateV] {
        for (name, curve) in curves(|q| q) {
            let pcurve = Pcurve::at_origin(
                curve,
                golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
                7.25,
            )
            .expect("valid shifted pcurve");
            let mapped_pcurve = map.pcurve(&pcurve).expect("the kind is reflected");
            assert_eq!(mapped_pcurve.origin(), pcurve.origin());
            for u in along(pcurve.curve()) {
                let u = Umm(u.0 + pcurve.origin());
                let expected = mapped(map, pcurve.point(u));
                let found = mapped_pcurve.point(u);
                assert!(
                    (found.0 - expected.0).length() <= ROUNDING,
                    "{name} by {map:?} at {u:?}: {found:?} against {expected:?}"
                );
            }
        }
    }
}

#[test]
fn a_plane_of_no_normal_and_meshes_are_refused() {
    assert_eq!(
        Mirror::new(Point3::new(1., 2., 3.), Vector3::ZERO),
        Err(GeometryError::ZeroAxis)
    );
    let triangle = golf_facets::FacetBody::new(
        vec![Point3::ZERO, Point3::X, Point3::new(0., 1., 0.)],
        vec![[0, 1, 2]],
    )
    .expect("the triangle indexes the points");
    let surface = Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(triangle)));
    let error = mirror()
        .surface(&Placed::new(surface, placed()))
        .expect_err("a mesh is refused");
    assert_eq!(error, GeometryError::UnsupportedSurface);
}

#[test]
fn every_curve_kind_but_a_polyline_scales_about_its_origin_at_the_same_u() {
    const BY: f64 = 1.25;
    for (name, curve) in curves(|q| q) {
        let scaled = curve.scaled(BY);
        if matches!(curve, Curve::Polyline(_)) {
            assert!(scaled.is_err(), "{name}");
            continue;
        }
        let scaled = scaled.expect("every other kind scales");
        let back = scaled.scaled(1. / BY).expect("a scaled curve scales again");
        assert!((scaled.span() - curve.span()).abs() <= ROUNDING, "{name}");
        for i in 0..=32 {
            let u = Umm(curve.span() * i as f64 / 32.);
            let p = curve.point(u);
            let scale = 1. + p.length();
            assert!(
                (scaled.point(u) - p * BY).length() <= ROUNDING * scale,
                "{name} at {u:?}"
            );
            assert!(
                (back.point(u) - p).length() <= ROUNDING * scale,
                "{name} at {u:?}"
            );
        }
    }
}

#[test]
fn a_conjugate_placement_moves_a_reflected_point_to_the_reflection_of_the_moved_point() {
    let (mirror, placement) = (mirror(), placed());
    let conjugate = mirror.conjugate(placement).expect("finite conjugate");
    for p in [
        Point3::ZERO,
        Point3::new(1., 2., -3.),
        Point3::new(-0.5, 0.25, 4.),
    ] {
        let moved = conjugate * mirror.point(p);
        let expected = mirror.point(placement * p);
        assert!((moved - expected).length() <= ROUNDING);
    }
}
