/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The estimated inspection-query contract in src/geometry/CONTRACT.md.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::FRAC_PI_4;
use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_core::geometry::inspection::Geometry;
use golf_core::geometry::inspection::Parameter;
use golf_core::geometry::inspection::SearchBudget;
use golf_core::geometry::inspection::distance;
use golf_core::geometry::*;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

const ROUNDING: f64 = 1e-8;
const DISPLAY_TARGET: f64 = 1e-4;

fn rectangle(lo: Point2, hi: Point2, inner: bool, first: u64) -> DomainLoop {
    let mut corners = [lo, Point2::new(hi.x, lo.y), hi, Point2::new(lo.x, hi.y)];
    if inner {
        corners.reverse();
    }
    DomainLoop {
        kind: if inner {
            LoopKind::Inner
        } else {
            LoopKind::Outer
        },
        coedges: (0..4)
            .map(|i| {
                let (line, isometry) = Line::between(&corners[i], &corners[(i + 1) % 4])
                    .expect("rectangle sides have length");
                DomainCoedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(first + i as u64),
                        reversed: false,
                        range: None,
                    },
                    pcurve: Pcurve::new(
                        Curve::Line(line),
                        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
                    ),
                    start: DomainCovertex {
                        uv: corners[i],
                        vertex: None,
                    },
                }
            })
            .collect(),
    }
}

#[test]
fn a_point_over_a_hole_measures_to_the_raised_trim_boundary() {
    let surface = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
    let domain = Domain::new(vec![
        rectangle(Point2::splat(-2.), Point2::splat(2.), false, 0),
        rectangle(Point2::splat(-1.), Point2::splat(1.), true, 4),
    ]);
    let query = distance(
        Geometry::Point(Point3::new(0., 0., 3.)),
        Geometry::Face {
            surface: surface.borrowed(),
            domain: &domain,
            placement: golf_spaces::Rigid::IDENTITY,
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(10_000),
    )
    .expect("face boundary has a closest point");
    assert!(
        (query.distance - 10f64.sqrt()).abs() <= ROUNDING,
        "{query:?}"
    );
    assert!(matches!(
        query.sites[1].parameter,
        Parameter::Boundary { .. }
    ));
}

#[test]
fn disconnected_components_do_not_invent_a_plane_crossing() {
    let surface = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
    let domain = Domain::new(vec![
        rectangle(Point2::new(-3., -1.), Point2::new(-2., 1.), false, 0),
        rectangle(Point2::new(2., -1.), Point2::new(3., 1.), false, 4),
    ]);
    let query = distance(
        Geometry::Plane {
            origin: Point3::ZERO,
            normal: Vector3::X,
        },
        Geometry::Face {
            surface: surface.borrowed(),
            domain: &domain,
            placement: golf_spaces::Rigid::IDENTITY,
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(30_000),
    )
    .expect("components supply closest witnesses");
    assert!((query.distance - 2.).abs() <= ROUNDING, "{query:?}");
}

#[test]
fn a_cylinder_axis_has_a_valid_nonunique_closest_point() {
    let radius = 2.;
    let surface = Placed::new(
        Surface::Cylinder(Cylinder::new(radius).expect("positive radius")),
        golf_spaces::Rigid::IDENTITY,
    );
    let domain = Domain::new(vec![rectangle(
        Point2::ZERO,
        Point2::new(core::f64::consts::TAU * radius, 3.),
        false,
        0,
    )]);
    let query = distance(
        Geometry::Point(Point3::new(0., 0., 1.5)),
        Geometry::Face {
            surface: surface.borrowed(),
            domain: &domain,
            placement: golf_spaces::Rigid::IDENTITY,
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(10_000),
    )
    .expect("cylinder has a nearest point even on axis");
    assert!((query.distance - radius).abs() <= ROUNDING, "{query:?}");
}

#[test]
fn trimmed_curve_pairs_use_their_actual_ranges() {
    let a = SpaceCurve::free(
        Curve::Circle(Circle::full(2.).expect("positive radius")),
        golf_spaces::Rigid::IDENTITY,
    );
    let (line, tf) = Line::between(&Point3::new(-3., -1., 1.), &Point3::new(-3., 1., 1.))
        .expect("line endpoints differ");
    let b = SpaceCurve::free(
        Curve::Line(line),
        golf_spaces::Rigid::new(tf).expect("line placement"),
    );
    let query = distance(
        Geometry::Curve {
            curve: (&a).into(),
            range: (Umm(0.), Umm(core::f64::consts::PI)),
            placement: golf_spaces::Rigid::IDENTITY,
        },
        Geometry::Curve {
            curve: (&b).into(),
            range: (Umm(0.), Umm(2.)),
            placement: golf_spaces::Rigid::IDENTITY,
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(1000),
    )
    .expect("curves have closest points");
    let expected = (query.sites[0].point - query.sites[1].point).length();
    assert_eq!(query.distance, expected);
    let Parameter::Curve(u) = query.sites[0].parameter else {
        panic!("curve witness has a curve parameter")
    };
    assert!(u.0 >= 0. && u.0 <= core::f64::consts::PI);
    assert!(
        (query.distance - 11f64.sqrt()).abs() <= DISPLAY_TARGET,
        "{query:?}"
    );
}

#[test]
fn skew_axes_and_intersecting_planes_use_analytic_witnesses() {
    let a = Axis::new(Point3::ZERO, Vector3::X).expect("axis direction nonzero");
    let b = Axis::new(Point3::new(5., 0., 3.), Vector3::Y).expect("axis direction nonzero");
    let query = distance(
        Geometry::Axis(a),
        Geometry::Axis(b),
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(10),
    )
    .expect("axes have closest points");
    assert_eq!(query.distance, 3.);
    assert_eq!(query.sites[0].point, Point3::new(5., 0., 0.));
    assert_eq!(query.sites[1].point, Point3::new(5., 0., 3.));
    let query = distance(
        Geometry::Plane {
            origin: Point3::new(0., 0., 5.),
            normal: Vector3::Z,
        },
        Geometry::Plane {
            origin: Point3::new(2., 0., 0.),
            normal: Vector3::X,
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(10),
    )
    .expect("planes intersect");
    assert_eq!(query.distance, 0.);
    assert_eq!(query.sites[0].point, Point3::new(2., 0., 5.));
}

#[test]
fn a_faces_estimated_self_maximum_is_its_diagonal() {
    let surface = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
    let domain = Domain::new(vec![rectangle(Point2::ZERO, Point2::new(3., 4.), false, 0)]);
    let face = Geometry::Face {
        surface: surface.borrowed(),
        domain: &domain,
        placement: golf_spaces::Rigid::IDENTITY,
    };
    let query = distance(
        face,
        face,
        true,
        DISPLAY_TARGET,
        &mut SearchBudget::new(100_000),
    )
    .expect("bounded face has a maximum");
    assert!((query.distance - 5.).abs() <= DISPLAY_TARGET, "{query:?}");
}

#[test]
fn native_triangle_points_are_measured_on_original_facets() {
    let facets =
        golf_facets::FacetBody::new(vec![Point3::ZERO, Vector3::X, Vector3::Y], vec![[0, 1, 2]])
            .expect("triangle indices valid");
    let surface = Placed::new(
        Surface::Mesh(MeshPatch::new(facets).into()),
        golf_spaces::Rigid::IDENTITY,
    );
    let query = distance(
        Geometry::Point(Point3::new(0.25, 0.25, 2.)),
        Geometry::Mesh {
            surface: surface.borrowed(),
            placement: golf_spaces::Rigid::IDENTITY,
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(100),
    )
    .expect("triangle nearest exists");
    assert_eq!(query.distance, 2.);
    assert_eq!(query.sites[1].point, Point3::new(0.25, 0.25, 0.));
    assert_eq!(query.sites[1].parameter, Parameter::Triangle(0));
}

#[test]
fn a_trimmed_nurbs_surface_can_keep_a_different_interior_minimum() {
    let u =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 0., 1., 1., 1., 1., 1.], 4, false)
            .expect("quartic clamped knots");
    let v = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
        .expect("linear clamped knots");
    // x=4u-2, z=(x*x-1)^2: two wells, only the positive-x well is in the trim.
    let net = [(-2., 9.), (-1., -15.), (0., 59. / 3.), (1., -15.), (2., 9.)]
        .into_iter()
        .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
        .collect();
    let nurbs = golf_core::nurbs::NurbsSurface::new(u, v, net, None)
        .expect("quartic surface net is regular");
    let surface = Placed::new(
        Surface::Nurbs(Box::new(NurbsSurface::new(nurbs))),
        golf_spaces::Rigid::IDENTITY,
    );
    let domain = Domain::new(vec![rectangle(
        Point2::new(0.5, 0.),
        Point2::new(1., 1.),
        false,
        0,
    )]);
    let query = distance(
        Geometry::Point(Point3::new(0., 0.5, 0.)),
        Geometry::Face {
            surface: surface.borrowed(),
            domain: &domain,
            placement: golf_spaces::Rigid::IDENTITY,
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(100_000),
    )
    .expect("positive well supplies a closest point");
    let expected = (1. - 0.75 * golf_spaces::real::cbrt(0.25)).sqrt();
    assert!(
        (query.distance - expected).abs() <= DISPLAY_TARGET,
        "{query:?} expected {expected}"
    );
    let Parameter::Surface(uv) = query.sites[1].parameter else {
        panic!("closest point lies in face interior")
    };
    assert_eq!(domain.locate(uv, 0.), golf_core::geometry::Location::Inside);
}

#[test]
fn native_triangles_measure_against_parametric_faces_without_tessellation() {
    let facets =
        golf_facets::FacetBody::new(vec![Point3::ZERO, Vector3::X, Vector3::Y], vec![[0, 1, 2]])
            .expect("valid triangle");
    let mesh = Placed::new(
        Surface::Mesh(MeshPatch::new(facets).into()),
        golf_spaces::Rigid::IDENTITY,
    );
    let plane = Placed::new(
        Surface::Plane(Plane),
        golf_spaces::Rigid::new(Isometry3::translation(0., 0., 2.)).expect("finite placement"),
    );
    let domain = Domain::new(vec![rectangle(Point2::ZERO, Point2::ONE, false, 0)]);
    let query = distance(
        Geometry::Mesh {
            surface: mesh.borrowed(),
            placement: golf_spaces::Rigid::new(Isometry3::translation(10., 0., 0.))
                .expect("finite placement"),
        },
        Geometry::Face {
            surface: plane.borrowed(),
            domain: &domain,
            placement: golf_spaces::Rigid::new(Isometry3::translation(10., 0., 0.))
                .expect("finite placement"),
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(100_000),
    )
    .expect("mixed geometry gives witnesses");
    assert!((query.distance - 2.).abs() <= ROUNDING, "{query:?}");
    assert!(matches!(query.sites[0].parameter, Parameter::Triangle(0)));
}

#[test]
fn nearly_touching_sphere_patches_refine_to_their_gap() {
    const GAP: f64 = 0.002;
    let surface = Placed::new(
        Surface::Sphere(Sphere::new(1.).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    // A patch of longitude within one of `u`, either side of the equator.
    let patch = |u: f64| {
        Domain::new(vec![rectangle(
            Point2::new(u - 1., -1.),
            Point2::new(u + 1., 1.),
            false,
            0,
        )])
    };
    let (towards_y, away_from_y) = (patch(FRAC_PI_2), patch(3. * FRAC_PI_2));
    let query = distance(
        Geometry::Face {
            surface: surface.borrowed(),
            domain: &towards_y,
            placement: golf_spaces::Rigid::IDENTITY,
        },
        Geometry::Face {
            surface: surface.borrowed(),
            domain: &away_from_y,
            placement: golf_spaces::Rigid::new(Isometry3::translation(0., 2. + GAP, 0.))
                .expect("finite placement"),
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(10_000),
    )
    .expect("the patches have a nearest pair");
    assert!((query.distance - GAP).abs() <= ROUNDING, "{query:?}");
}

#[test]
fn a_sphere_beside_a_trim_edge_refines_along_the_edge() {
    const GAP: f64 = 0.002;
    // The sphere's centre is outside the plane's edge at y = 2 and below it, so its nearest point
    // of the plane face is on that edge at x = 0.3, between the edge's samples.
    let centre = Vector3::new(0.3, 2.3, -0.3);
    let radius = golf_spaces::real::hypot(0.3, 0.3) - GAP;
    let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
    let square = Domain::new(vec![rectangle(
        Point2::splat(-2.),
        Point2::splat(2.),
        false,
        0,
    )]);
    let sphere = Placed::new(
        Surface::Sphere(Sphere::new(radius).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    // A patch round the direction to the nearest point, longitude -90 and latitude 45 degrees,
    // placed so that none of its samples is in that direction.
    let patch = Domain::new(vec![rectangle(
        Point2::new((-FRAC_PI_2 - 0.7) * radius, (FRAC_PI_4 - 0.6) * radius),
        Point2::new((-FRAC_PI_2 + 1.3) * radius, (FRAC_PI_4 + 1.) * radius),
        false,
        4,
    )]);
    let query = distance(
        Geometry::Face {
            surface: plane.borrowed(),
            domain: &square,
            placement: golf_spaces::Rigid::IDENTITY,
        },
        Geometry::Face {
            surface: sphere.borrowed(),
            domain: &patch,
            placement: golf_spaces::Rigid::new(Isometry3::translation(
                centre.x, centre.y, centre.z,
            ))
            .expect("finite placement"),
        },
        false,
        DISPLAY_TARGET,
        &mut SearchBudget::new(10_000),
    )
    .expect("the faces have a nearest pair");
    assert!((query.distance - GAP).abs() <= ROUNDING, "{query:?}");
    assert!(
        matches!(query.sites[0].parameter, Parameter::Boundary { .. }),
        "{query:?}"
    );
}

/// How far a maximum found by the stationary-point searches may be from its closed form.
const MAXIMUM_ROUNDING: f64 = 1e-9;

/// The maximum distance from `p` to `target`, with a budget the search does not reach.
fn maximum_from(p: Point3, target: Geometry<'_>) -> f64 {
    distance(
        Geometry::Point(p),
        target,
        true,
        DISPLAY_TARGET,
        &mut SearchBudget::new(1_000_000),
    )
    .expect("a bounded target has a maximum")
    .distance
}

fn curve_target(curve: &SpaceCurve) -> Geometry<'_> {
    Geometry::Curve {
        curve: curve.into(),
        range: (Umm(0.), Umm(curve.span())),
        placement: golf_spaces::Rigid::IDENTITY,
    }
}

fn face_target<'a>(surface: &'a Placed<Surface>, domain: &'a Domain) -> Geometry<'a> {
    Geometry::Face {
        surface: surface.borrowed(),
        domain,
        placement: golf_spaces::Rigid::IDENTITY,
    }
}

#[test]
fn a_points_maximum_to_a_circle_and_an_ellipse_is_their_closed_form() {
    let circle = SpaceCurve::free(
        Curve::Circle(Circle::full(2.).expect("positive radius")),
        golf_spaces::Rigid::IDENTITY,
    );
    let p = Point3::new(0.5, 0.3, 0.4);
    let expected = real::hypot(2. + real::hypot(0.5, 0.3), 0.4);
    let found = maximum_from(p, curve_target(&circle));
    assert!(
        (found - expected).abs() <= MAXIMUM_ROUNDING,
        "{found} {expected}"
    );
    // From (0, c) on the minor axis of an ellipse of radii a > b, the farthest points have
    // sin t = -c b / (a² - b²), at a √(1 + c² / (a² - b²)).
    let (a, b, c) = (3., 1., 0.5);
    let ellipse = SpaceCurve::free(
        Curve::Ellipse(Ellipse::full(a, b).expect("positive radii")),
        golf_spaces::Rigid::IDENTITY,
    );
    let expected = a * (1. + c * c / (a * a - b * b)).sqrt();
    let found = maximum_from(Point3::new(0., c, 0.), curve_target(&ellipse));
    assert!(
        (found - expected).abs() <= MAXIMUM_ROUNDING,
        "{found} {expected}"
    );
}

#[test]
fn a_points_maximum_to_a_nurbs_curve_can_be_inside_its_range() {
    // The parabola y = 1 - 2x² from x = -0.8 to 0.7 is farthest from the origin at its vertex, one
    // away: its ends are nearer, and the other points where the distance is stationary are nearest.
    let (x0, x1) = (-0.8, 0.7);
    let y = |x: f64| 1. - 2. * x * x;
    let middle = (x0 + x1) / 2.;
    let control = Point3::new(middle, y(x0) - 4. * x0 * (middle - x0), 0.);
    let nurbs = golf_core::nurbs::NurbsCurve::bezier(vec![
        Point3::new(x0, y(x0), 0.),
        control,
        Point3::new(x1, y(x1), 0.),
    ])
    .expect("a Bézier curve");
    let curve = SpaceCurve::free(
        Curve::Nurbs(NurbsCurve::new(nurbs).expect("a valid curve")),
        golf_spaces::Rigid::IDENTITY,
    );
    let found = maximum_from(Point3::ZERO, curve_target(&curve));
    assert!((found - 1.).abs() <= MAXIMUM_ROUNDING, "{found}");
}

#[test]
fn a_points_maximum_to_a_sphere_patch_is_through_the_centre() {
    let radius = 2.;
    let sphere = Placed::new(
        Surface::Sphere(Sphere::new(radius).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    // Longitude from 180 - 40 to 180 + 74 degrees and latitude from -34 to 57, holding the
    // direction opposite the point.
    let patch = Domain::new(vec![rectangle(
        Point2::new((PI - 0.7) * radius, -0.6 * radius),
        Point2::new((PI + 1.3) * radius, radius),
        false,
        0,
    )]);
    let p = Point3::new(0.5, 0.2, 0.1);
    let found = maximum_from(p, face_target(&sphere, &patch));
    let expected = radius + (p - Point3::ZERO).length();
    assert!(
        (found - expected).abs() <= MAXIMUM_ROUNDING,
        "{found} {expected}"
    );
}

#[test]
fn a_points_maximum_to_a_cut_cylinder_is_on_its_far_edge() {
    let radius = 1.5;
    let cylinder = Placed::new(
        Surface::Cylinder(Cylinder::new(radius).expect("positive radius")),
        golf_spaces::Rigid::IDENTITY,
    );
    // From 0.3 to 4.5 radians round, and 3 high.
    let domain = Domain::new(vec![rectangle(
        Point2::new(0.3 * radius, 0.),
        Point2::new(4.5 * radius, 3.),
        false,
        0,
    )]);
    let p = Point3::new(0.4, 0.1, 1.);
    let found = maximum_from(p, face_target(&cylinder, &domain));
    let expected = real::hypot(radius + real::hypot(0.4, 0.1), 2.);
    assert!(
        (found - expected).abs() <= MAXIMUM_ROUNDING,
        "{found} {expected}"
    );
}

#[test]
fn a_points_maximum_to_a_disc_is_on_its_circle() {
    let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
    let radius = 2.;
    let (circle, isometry) = Circle::from_centre(
        &Point2::ZERO,
        &Point2::new(radius, 0.),
        &Point2::new(0., 1.),
        TAU * radius,
    )
    .expect("a circle");
    let disc = Domain::new(vec![DomainLoop {
        kind: LoopKind::Outer,
        coedges: vec![DomainCoedge {
            kind: CoedgeKind::Edge {
                edge: EdgeId(0),
                reversed: false,
                range: None,
            },
            pcurve: Pcurve::new(
                Curve::Circle(circle),
                golf_spaces::Rigid::new(isometry).expect("a rigid placement"),
            ),
            start: DomainCovertex {
                uv: Point2::new(radius, 0.),
                vertex: None,
            },
        }],
    }]);
    let p = Point3::new(0.7, 0.3, 1.5);
    let found = maximum_from(p, face_target(&plane, &disc));
    let expected = real::hypot(radius + real::hypot(0.7, 0.3), 1.5);
    assert!(
        (found - expected).abs() <= MAXIMUM_ROUNDING,
        "{found} {expected}"
    );
}

#[test]
fn a_points_maximum_to_a_nurbs_dome_can_be_inside_the_face() {
    // z = 1 - 2x² - 2y² over x and y from -0.6 to 0.55 is farthest from the origin at its top, one
    // away: its corners and sides are nearer.
    let (lo, width) = (-0.6, 1.15);
    let square = |x: f64| -2. * x * x;
    // The quadratic Bézier coefficients of `constant` - 2x² along a parameter.
    let along = |constant: f64| {
        [
            constant + square(lo),
            constant + square(lo) - 2. * lo * width,
            constant + square(lo + width),
        ]
    };
    let (zu, zv) = (along(1.), along(0.));
    let net = (0..3)
        .flat_map(|i| (0..3).map(move |j| (i, j)))
        .map(|(i, j)| {
            let x = lo + width * i as f64 / 2.;
            let y = lo + width * j as f64 / 2.;
            Point3::new(x, y, zu[i] + zv[j])
        })
        .collect();
    let knots = || golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false);
    let nurbs = golf_core::nurbs::NurbsSurface::new(
        knots().expect("quadratic clamped knots"),
        knots().expect("quadratic clamped knots"),
        net,
        None,
    )
    .expect("the net is regular");
    let surface = Placed::new(
        Surface::Nurbs(Box::new(NurbsSurface::new(nurbs))),
        golf_spaces::Rigid::IDENTITY,
    );
    let domain = Domain::new(vec![rectangle(Point2::ZERO, Point2::ONE, false, 0)]);
    let found = maximum_from(Point3::ZERO, face_target(&surface, &domain));
    assert!((found - 1.).abs() <= MAXIMUM_ROUNDING, "{found}");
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

    /// A point in the cube of half side `half` about the origin.
    fn point(&mut self, half: f64) -> Point3 {
        Point3::new(
            self.next(-half, half),
            self.next(-half, half),
            self.next(-half, half),
        )
    }
}

/// A random cubic NURBS of seven control points with random weights, in a box of side 8.
fn random_curve(n: &mut Numbers) -> SpaceCurve {
    let points = (0..7).map(|_| n.point(4.)).collect::<Vec<_>>();
    let weights = (0..7).map(|_| n.next(0.5, 2.)).collect::<Vec<_>>();
    let knots = golf_core::nurbs::KnotVector::new(
        vec![0., 0., 0., 0., 0.25, 0.5, 0.75, 1., 1., 1., 1.],
        3,
        false,
    )
    .expect("clamped knots");
    let nurbs = golf_core::nurbs::NurbsCurve::new(knots, points, Some(weights)).expect("a NURBS");
    SpaceCurve::free(
        Curve::Nurbs(NurbsCurve::new(nurbs).expect("a valid curve")),
        golf_spaces::Rigid::IDENTITY,
    )
}

/// A random rational cubic by quadratic patch over `[0, 1]²` with two spans along `u`, its net in
/// a box of side 4.
fn random_patch(n: &mut Numbers) -> Placed<Surface> {
    let u = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 0.5, 1., 1., 1., 1.], 3, false)
        .expect("clamped cubic knots");
    let v = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
        .expect("clamped quadratic knots");
    let points = (0..5)
        .flat_map(|i| (0..3).map(move |j| (i, j)))
        .map(|(i, j)| Point3::new(i as f64 - 2., j as f64 * 2. - 2., 0.))
        .map(|p| p + Vector3::new(n.next(-0.5, 0.5), n.next(-0.5, 0.5), n.next(-2., 2.)))
        .collect::<Vec<_>>();
    let weights = (0..15).map(|_| n.next(0.5, 2.)).collect();
    let nurbs =
        golf_core::nurbs::NurbsSurface::new(u, v, points, Some(weights)).expect("a valid net");
    Placed::new(
        Surface::Nurbs(Box::new(NurbsSurface::new(nurbs))),
        golf_spaces::Rigid::IDENTITY,
    )
}

/// The values from `lo` to `hi` in `count` equal steps.
fn steps(count: usize, lo: f64, hi: f64) -> impl Iterator<Item = f64> + Clone {
    (0..=count).map(move |i| lo + (hi - lo) * i as f64 / count as f64)
}

/// The points of `curve` at `count` equal steps of its parameter.
fn curve_samples(curve: &SpaceCurve, count: usize) -> Vec<Point3> {
    steps(count, 0., curve.span())
        .map(|u| curve.point(Umm(u)))
        .collect()
}

/// The greatest distance between a point of `a` and a point of `b`.
fn greatest_between(a: &[Point3], b: &[Point3]) -> f64 {
    a.iter()
        .flat_map(|p| b.iter().map(move |q| p.distance(*q)))
        .fold(f64::NEG_INFINITY, f64::max)
}

/// How far below the true maximum dense samples may be.
const SAMPLED: f64 = 1e-3;

/// The cases, of `found` and `sampled` maxima, where the found one is below the sampled one or
/// more than [`SAMPLED`] above it.
fn short_of_samples(cases: impl Iterator<Item = (f64, f64)>) -> Vec<(usize, f64, f64)> {
    cases
        .enumerate()
        .filter(|(_, (found, sampled))| {
            !(*found >= sampled - MAXIMUM_ROUNDING && *found <= sampled + SAMPLED)
        })
        .map(|(case, (found, sampled))| (case, found, sampled))
        .collect()
}

#[test]
fn a_points_maximum_to_random_nurbs_curves_is_at_least_the_largest_sample() {
    let mut n = Numbers(7);
    let short = short_of_samples((0..40).map(|_| {
        let curve = random_curve(&mut n);
        let p = n.point(6.);
        let sampled = greatest_between(&curve_samples(&curve, 20_000), &[p]);
        (maximum_from(p, curve_target(&curve)), sampled)
    }));
    assert_eq!(short, Vec::new());
}

#[test]
fn a_points_maximum_to_random_trimmed_patches_is_at_least_the_largest_sample() {
    let mut n = Numbers(11);
    let short = short_of_samples((0..60).map(|_| {
        let surface = random_patch(&mut n);
        let (lo, hi) = (
            Point2::new(n.next(0., 0.3), n.next(0., 0.3)),
            Point2::new(n.next(0.7, 1.), n.next(0.7, 1.)),
        );
        let domain = Domain::new(vec![rectangle(lo, hi, false, 0)]);
        let p = n.point(4.);
        let grid = steps(400, lo.x, hi.x)
            .flat_map(|u| steps(400, lo.y, hi.y).map(move |v| UVmm::new(u, v)))
            .map(|uv| surface.point(uv))
            .collect::<Vec<_>>();
        let sampled = greatest_between(&grid, &[p]);
        (maximum_from(p, face_target(&surface, &domain)), sampled)
    }));
    assert_eq!(short, Vec::new());
}

#[test]
fn the_maximum_between_random_nurbs_curves_is_at_least_the_largest_sample() {
    let mut n = Numbers(13);
    let short = short_of_samples((0..60).map(|_| {
        let (a, b) = (random_curve(&mut n), random_curve(&mut n));
        let sampled = greatest_between(&curve_samples(&a, 2000), &curve_samples(&b, 2000));
        let found = distance(
            curve_target(&a),
            curve_target(&b),
            true,
            DISPLAY_TARGET,
            &mut SearchBudget::new(1_000_000),
        )
        .expect("bounded curves have a maximum")
        .distance;
        (found, sampled)
    }));
    assert_eq!(short, Vec::new());
}

#[test]
fn a_borrowed_circle_with_a_rounded_rotation_meets_its_rim() -> Result<(), GeometryError> {
    let (sin, cos) = golf_spaces::real::sin_cos(4_f64.to_radians());
    let q =
        golf_spaces::Rotation3::from_array([0., 0., f64::from(sin as f32), f64::from(cos as f32)]);
    let placement = golf_spaces::Rigid::new(Isometry3::from_rotation(q))?;
    let circle = Curve::Circle(Circle::full(100.)?);
    let edge = Placed::borrowing(&circle, placement);
    let rim = q.normalize() * (100. * Vector3::X);
    let found = distance(
        Geometry::Curve {
            curve: SpaceCurveRef::Free(edge),
            range: (Umm(0.), Umm(circle.span())),
            placement: golf_spaces::Rigid::IDENTITY,
        },
        Geometry::Point(rim),
        false,
        ROUNDING,
        &mut SearchBudget::new(10_000),
    )
    .expect("circle and rim point");
    assert!(found.distance < 1e-10);
    Ok(())
}
