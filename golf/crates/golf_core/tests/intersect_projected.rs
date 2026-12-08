/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! Curves projected onto surfaces, against closed forms: circles onto planes along their axis and
//! at an angle, a line onto a cylinder along a direction, a helix onto its own cylinder, and many
//! NURBS onto planes and spheres, densely sampled.

use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::meet::Track;
use golf_core::intersect::ProjectedCurve;
use golf_core::intersect::ProjectedCurveError;
use golf_core::intersect::Projection;
use golf_core::intersect::line_surface_nearest;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;

/// The tolerance projections are made to.
const TOLERANCE: f64 = 1e-6;
/// How far an exact projection may be from its closed form, by rounding.
const ROUNDING: f64 = 1e-12;

fn rigid(isometry: Isometry3) -> Rigid<Isometry3> {
    Rigid::new(isometry).expect("a rigid motion")
}
/// The steps a curve is sampled at.
const SAMPLES: usize = 200;
/// How far the lines of a projection along a direction reach.
const REACH: f64 = 100.;

fn plane(origin: Point3, normal: Vector3) -> Arc<Placed<Surface>> {
    let (p, iso) = Plane::about(origin, normal, Vector3::X).expect("a plane");
    Arc::new(Placed::new(Surface::Plane(p), rigid(iso)))
}

/// A circle of `r` about `c` square to z, whole, from x.
fn circle(c: Point3, r: f64) -> Placed<Curve<Vector3>> {
    let (circle, iso) =
        Circle::from_centre(&c, &(c + Vector3::X * r), &Vector3::Y, TAU * r).expect("a circle");
    Placed::new(Curve::Circle(circle), rigid(iso))
}

/// `circle` as a rational NURBS, of four quarter arcs, with `u` from 0 to 4.
fn nurbs_circle(c: Point3, r: f64) -> Placed<Curve<Vector3>> {
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let at = |x: f64, y: f64| c + Vector3::new(x * r, y * r, 0.);
    let points = vec![
        at(1., 0.),
        at(1., 1.),
        at(0., 1.),
        at(-1., 1.),
        at(-1., 0.),
        at(-1., -1.),
        at(0., -1.),
        at(1., -1.),
        at(1., 0.),
    ];
    let weights = vec![1., w, 1., w, 1., w, 1., w, 1.];
    let knots = golf_core::nurbs::KnotVector::new(
        vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
        2,
        false,
    )
    .expect("valid knots");
    let n = golf_core::nurbs::NurbsCurve::new(knots, points, Some(weights)).expect("a circle");
    Placed::new(
        Curve::Nurbs(NurbsCurve::new(n).expect("a curve")),
        Rigid::IDENTITY,
    )
}

/// The parameters of `SAMPLES` equal steps over `span`, both ends included.
fn samples(span: f64) -> impl Iterator<Item = f64> {
    (0..=SAMPLES).map(move |k| span * k as f64 / SAMPLES as f64)
}

/// The furthest the projection is from `expected` of the curve's point, over the samples.
fn furthest(
    projected: &ProjectedCurve,
    curve: &Placed<Curve<Vector3>>,
    expected: impl Fn(Point3) -> Point3,
) -> f64 {
    let curve = curve.as_ref();
    samples(curve.span())
        .map(|u| {
            projected
                .at(u)
                .distance(expected(curve.point(golf_core::geometry::Umm(u))))
        })
        .fold(0., f64::max)
}

#[test]
fn a_circle_projected_onto_a_plane_along_its_axis_is_the_same_circle_moved() {
    let base = nurbs_circle(Point3::new(1., 2., 3.), 2.);
    let onto = plane(Point3::new(0., 0., -1.), Vector3::Z);
    for projection in [
        Projection::Nearest,
        Projection::Along {
            direction: -Vector3::Z,
            reach: REACH,
        },
    ] {
        let projected = ProjectedCurve::new(base.as_ref(), onto.clone(), projection, TOLERANCE)
            .expect("the circle projects");
        assert_eq!(projected.error(), 0.);
        let far = furthest(&projected, &base, |p| Point3::new(p.x, p.y, -1.));
        assert!(far < ROUNDING, "{projection:?}: {far}");
    }
}

#[test]
fn a_circle_projected_onto_a_tilted_plane_is_an_ellipse() {
    // Onto the plane through the origin at 60° to the circle's: along the circle's axis the
    // ellipse's radii are r / cos 60° and r, and to the nearest points r cos 60° and r.
    let r = 2.;
    let normal = Vector3::new(0.75_f64.sqrt(), 0., 0.5);
    let onto = plane(Point3::ZERO, normal);
    for base in [
        nurbs_circle(Point3::new(0., 0., 3.), r),
        circle(Point3::new(0., 0., 3.), r),
    ] {
        let along = ProjectedCurve::new(
            base.as_ref(),
            onto.clone(),
            Projection::Along {
                direction: Vector3::Z,
                reach: REACH,
            },
            TOLERANCE,
        )
        .expect("the circle projects along z");
        let far = furthest(&along, &base, |p| {
            p - Vector3::Z * (p.dot(normal) / normal.z)
        });
        let nearest =
            ProjectedCurve::new(base.as_ref(), onto.clone(), Projection::Nearest, TOLERANCE)
                .expect("the circle projects to its nearest points");
        let near = furthest(&nearest, &base, |p| p - normal * p.dot(normal));
        let exact = matches!(*base.as_geometry(), Curve::Nurbs(_));
        let allowed = if exact { ROUNDING } else { TOLERANCE };
        assert!(far < allowed && near < allowed, "{far} {near}");
        // The radii of the ellipses about the projections of the centre.
        let radii = |p: &ProjectedCurve, centre: Point3| {
            samples(base.geometry.span())
                .map(|u| p.at(u).distance(centre))
                .fold((f64::INFINITY, 0f64), |(lo, hi), d| (lo.min(d), hi.max(d)))
        };
        let centre = Point3::new(0., 0., 3.);
        let (lo, hi) = radii(
            &along,
            centre - Vector3::Z * (centre.dot(normal) / normal.z),
        );
        assert!(
            (lo - r).abs() < 1e-3 && (hi - 2. * r).abs() < 1e-3,
            "{lo} {hi}"
        );
        let (lo, hi) = radii(&nearest, centre - normal * centre.dot(normal));
        assert!(
            (lo - r / 2.).abs() < 1e-3 && (hi - r).abs() < 1e-3,
            "{lo} {hi}"
        );
    }
}

#[test]
fn a_circle_projected_from_a_point_onto_a_parallel_plane_is_a_circle_scaled_about_it() {
    let base = nurbs_circle(Point3::new(0., 0., 2.), 1.);
    let onto = plane(Point3::ZERO, Vector3::Z);
    let eye = Point3::new(0.5, 0., 4.);
    let projected = ProjectedCurve::new(
        base.as_ref(),
        onto,
        Projection::From { eye, reach: REACH },
        TOLERANCE,
    )
    .expect("the circle projects from the eye");
    assert_eq!(projected.error(), 0.);
    let far = furthest(&projected, &base, |p| eye + (p - eye) * 2.);
    assert!(far < ROUNDING, "{far}");
    // From an eye between the circle and the plane, the circle is turned through the eye.
    let between = Point3::new(0.5, 0., 1.);
    let through = ProjectedCurve::new(
        base.as_ref(),
        projected.surface().clone(),
        Projection::From {
            eye: between,
            reach: REACH,
        },
        TOLERANCE,
    )
    .expect("the circle projects through the eye");
    assert_eq!(through.error(), 0.);
    let far = furthest(&through, &base, |p| between - (p - between));
    assert!(far < ROUNDING, "{far}");
}

#[test]
fn a_line_projected_onto_a_cylinder_along_a_direction_follows_its_side() {
    let radius = 2.;
    let cylinder = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(radius).expect("a cylinder")),
        Rigid::IDENTITY,
    ));
    let (line, iso) =
        Line::between(&Point3::new(-1.5, 5., 1.), &Point3::new(1.5, 5., 1.)).expect("a line");
    let base = Placed::new(Curve::Line(line), rigid(iso));
    let projected = ProjectedCurve::new(
        base.as_ref(),
        cylinder,
        Projection::Along {
            direction: -Vector3::Y,
            reach: REACH,
        },
        TOLERANCE,
    )
    .expect("the line projects");
    let far = furthest(&projected, &base, |p| {
        Point3::new(p.x, (radius * radius - p.x * p.x).sqrt(), p.z)
    });
    assert!(far < TOLERANCE, "{far}");
    // Past the cylinder's side the lines meet it nowhere.
    let (wide, iso) =
        Line::between(&Point3::new(-3., 5., 1.), &Point3::new(3., 5., 1.)).expect("a line");
    let wide = Placed::new(Curve::Line(wide), rigid(iso));
    let missed = ProjectedCurve::new(
        wide.as_ref(),
        projected.surface().clone(),
        Projection::Along {
            direction: -Vector3::Y,
            reach: REACH,
        },
        TOLERANCE,
    );
    assert!(
        matches!(missed, Err(ProjectedCurveError::Missed { .. })),
        "{missed:?}"
    );
}

#[test]
fn a_helix_projected_to_its_nearest_points_on_its_cylinder_is_the_helix() {
    let radius = 1.5;
    let helix = Sinusoid::new(
        Vector3::new(0., 0., 0.3),
        Vector3::new(radius, 0., 0.),
        Vector3::new(0., radius, 0.),
        1.,
        2. * TAU,
    )
    .expect("a helix");
    let base = Placed::new(Curve::Sinusoid(helix), Rigid::IDENTITY);
    let cylinder = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(radius).expect("a cylinder")),
        Rigid::IDENTITY,
    ));
    let projected = ProjectedCurve::new(base.as_ref(), cylinder, Projection::Nearest, TOLERANCE)
        .expect("the helix projects");
    let far = furthest(&projected, &base, |p| p);
    assert!(far < TOLERANCE, "{far}");
}

/// Numbers from a fixed sequence, for cases that are many but the same on every run.
struct Numbers(u64);

impl Numbers {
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

    /// A rational cubic with two spans.
    fn nurbs(&mut self, size: f64) -> Placed<Curve<Vector3>> {
        let points = (0..5).map(|_| self.point(size)).collect();
        let weights = (0..5).map(|_| self.next(0.5, 2.)).collect();
        let knots =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 0.4, 1., 1., 1., 1.], 3, false)
                .expect("valid knots");
        let n = golf_core::nurbs::NurbsCurve::new(knots, points, Some(weights)).expect("a curve");
        Placed::new(
            Curve::Nurbs(NurbsCurve::new(n).expect("a curve")),
            Rigid::IDENTITY,
        )
    }
}

#[test]
fn many_nurbs_project_onto_planes_exactly_and_onto_spheres_within_the_tolerance() {
    let mut n = Numbers(3);
    for case in 0..20 {
        let base = n.nurbs(2.);
        let normal = n.point(1.).normalize();
        let origin = Point3::new(0., 0., 0.) - normal * 5.;
        let direction = (normal + n.point(0.5)).normalize();
        let flat = ProjectedCurve::new(
            base.as_ref(),
            plane(origin, normal),
            Projection::Along {
                direction,
                reach: REACH,
            },
            TOLERANCE,
        )
        .expect("the curve projects onto the plane");
        let far = furthest(&flat, &base, |p| {
            p - direction * ((p - origin).dot(normal) / direction.dot(normal))
        });
        assert!(far < ROUNDING * 100., "case {case}: {far}");
        // Onto a sphere round the curve, along lines from its centre, and to its nearest points:
        // both the point of the sphere along the ray from its centre.
        let radius = 10.;
        let centre = n.point(0.5);
        let sphere = Arc::new(Placed::new(
            Surface::Sphere(Sphere::new(radius).expect("a sphere")),
            rigid(Isometry3::from_translation(centre)),
        ));
        let expected = |p: Point3| centre + (p - centre).normalize() * radius;
        for projection in [
            Projection::Nearest,
            Projection::From {
                eye: centre,
                reach: REACH,
            },
        ] {
            let round = ProjectedCurve::new(base.as_ref(), sphere.clone(), projection, TOLERANCE)
                .expect("the curve projects onto the sphere");
            let far = furthest(&round, &base, expected);
            assert!(far < TOLERANCE, "case {case}, {projection:?}: {far}");
        }
    }
}

#[test]
fn a_line_meets_a_sphere_nearest_its_start_ahead_or_behind() {
    let sphere = Placed::new(
        Surface::Sphere(Sphere::new(1.).expect("a sphere")),
        Rigid::IDENTITY,
    );
    // From 0.5 along x inside the sphere: 0.5 ahead, 1.5 behind.
    let found = line_surface_nearest(
        Point3::new(0.5, 0., 0.),
        Vector3::X,
        REACH,
        (&sphere).into(),
        TOLERANCE,
    )
    .expect("the line meets the sphere");
    assert!((found.t - 0.5).abs() < ROUNDING, "{found:?}");
    let behind = line_surface_nearest(
        Point3::new(-0.5, 0., 0.),
        Vector3::X,
        REACH,
        (&sphere).into(),
        TOLERANCE,
    )
    .expect("the line meets the sphere");
    assert!((behind.t + 0.5).abs() < ROUNDING, "{behind:?}");
    let missed = line_surface_nearest(
        Point3::new(0., 2., 0.),
        Vector3::X,
        REACH,
        (&sphere).into(),
        TOLERANCE,
    );
    assert!(missed.is_none(), "{missed:?}");
}

#[test]
fn a_line_along_a_cylinder_s_side_meets_it_at_its_start() {
    let cylinder = Placed::new(
        Surface::Cylinder(Cylinder::new(1.).expect("a cylinder")),
        Rigid::IDENTITY,
    );
    let found = line_surface_nearest(
        Point3::new(1., 0., 0.),
        Vector3::Z,
        REACH,
        (&cylinder).into(),
        TOLERANCE,
    )
    .expect("the line lies on the cylinder");
    assert_eq!(found.t, 0.);
    assert_eq!(found.point, Point3::new(1., 0., 0.));
}

#[test]
fn trimmed_reversed_and_moved_projections_keep_their_points() {
    let base = nurbs_circle(Point3::new(0., 0., 3.), 2.);
    let onto = plane(Point3::ZERO, Vector3::new(0.3, 0., 1.));
    let projected = ProjectedCurve::new(base.as_ref(), onto, Projection::Nearest, TOLERANCE)
        .expect("the circle projects");
    let span = projected.span();
    let trimmed = projected.trimmed(1., 2.5).expect("a part");
    let reversed = projected.reversed().expect("reversed");
    let shift = Isometry3::from_translation(Vector3::new(1., -2., 0.5));
    let moved = projected.moved(rigid(shift)).expect("a small move");
    for u in samples(span) {
        let p = projected.at(u);
        assert!(reversed.at(span - u).distance(p) < ROUNDING, "{u}");
        assert!(
            moved.at(u).distance(shift.transform_point(p)) < ROUNDING,
            "{u}"
        );
        if (1. ..=2.5).contains(&u) {
            assert!(trimmed.at(u - 1.).distance(p) < ROUNDING, "{u}");
        }
    }
    let [p, d] = projected
        .derivatives::<2>(golf_core::geometry::Umm(0.7))
        .expect("on a plane");
    assert!(p.distance(projected.at(0.7)) < ROUNDING);
    assert!(d.distance(projected.along(0.7)) < ROUNDING);
    let approximation = projected.approximate(TOLERANCE).expect("an approximation");
    assert!(samples(span).all(|u| {
        approximation
            .point(golf_core::geometry::Umm(u))
            .distance(projected.at(u))
            < TOLERANCE
    }),);
}

#[test]
fn a_line_running_past_a_cylinder_lands_where_it_crosses_it_and_projects_there() {
    let radius = 2.;
    let cylinder = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(radius).expect("a cylinder")),
        Rigid::IDENTITY,
    ));
    let (line, iso) =
        Line::between(&Point3::new(-3., 5., 1.), &Point3::new(3., 5., 1.)).expect("a line");
    let base = Placed::new(Curve::Line(line), rigid(iso));
    let projection = Projection::Along {
        direction: -Vector3::Y,
        reach: REACH,
    };
    let runs = ProjectedCurve::landing(
        base.as_ref(),
        (0., base.as_ref().span()),
        (&*cylinder).into(),
        projection,
        TOLERANCE,
    );
    // The line is over the cylinder from x = -2 to x = 2, at u = 1 to u = 5. Each end is found
    // within the step it is halved to, one tolerance at unit speed, and the meeting's half
    // tolerance.
    let [(from, to)] = runs[..] else {
        panic!("one run: {runs:?}");
    };
    let within = 1.5 * TOLERANCE;
    assert!((from - 1.).abs() <= within, "{from}");
    assert!((to - 5.).abs() <= within, "{to}");
    // Inside the run, short of where the lines graze the cylinder, it projects onto its side.
    let (lo, hi) = (1.5, 4.5);
    let projected = ProjectedCurve::over(base.as_ref(), (lo, hi), cylinder, projection, TOLERANCE)
        .expect("the run projects");
    let far = samples(hi - lo)
        .map(|u| {
            let p = base.as_ref().point(golf_core::geometry::Umm(lo + u));
            let expected = Point3::new(p.x, (radius * radius - p.x * p.x).sqrt(), p.z);
            projected.at(u).distance(expected)
        })
        .fold(0., f64::max);
    assert!(far < TOLERANCE, "{far}");
}

#[test]
fn a_part_of_a_line_projected_to_its_nearest_points_on_a_cylinder_has_u_from_zero_there() {
    let radius = 2.;
    let cylinder = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(radius).expect("a cylinder")),
        Rigid::IDENTITY,
    ));
    let (line, iso) =
        Line::between(&Point3::new(-3., 5., 1.), &Point3::new(3., 5., 1.)).expect("a line");
    let base = Placed::new(Curve::Line(line), rigid(iso));
    let (lo, hi) = (1.5, 4.5);
    let projected = ProjectedCurve::over(
        base.as_ref(),
        (lo, hi),
        cylinder,
        Projection::Nearest,
        TOLERANCE,
    )
    .expect("the part projects");
    assert!(
        (projected.span() - (hi - lo)).abs() < ROUNDING,
        "{}",
        projected.span()
    );
    // The nearest point of the cylinder is along the line's point's radius from the axis.
    let far = samples(hi - lo)
        .map(|u| {
            let p = base.as_ref().point(golf_core::geometry::Umm(lo + u));
            let out = Vector3::new(p.x, p.y, 0.).normalize() * radius;
            projected.at(u).distance(Point3::new(out.x, out.y, p.z))
        })
        .fold(0., f64::max);
    assert!(far < TOLERANCE, "{far}");
}

#[test]
fn a_part_of_a_line_projected_onto_a_plane_is_that_part_of_the_whole_projection() {
    let (line, iso) =
        Line::between(&Point3::new(0., 0., 3.), &Point3::new(4., 2., 5.)).expect("a line");
    let base = Placed::new(Curve::Line(line), rigid(iso));
    let onto = plane(Point3::ZERO, Vector3::Z);
    let projection = Projection::Along {
        direction: Vector3::new(0.1, 0., -1.),
        reach: REACH,
    };
    let whole = ProjectedCurve::new(base.as_ref(), onto.clone(), projection, TOLERANCE)
        .expect("the line projects");
    let (lo, hi) = (1., 3.);
    let part = ProjectedCurve::over(base.as_ref(), (lo, hi), onto, projection, TOLERANCE)
        .expect("the part projects");
    assert_eq!(part.error(), 0.);
    assert!(
        (part.span() - (hi - lo)).abs() < ROUNDING,
        "{}",
        part.span()
    );
    let far = samples(hi - lo)
        .map(|u| part.at(u).distance(whole.at(lo + u)))
        .fold(0., f64::max);
    assert!(far < ROUNDING, "{far}");
    let outside = ProjectedCurve::over(
        base.as_ref(),
        (lo, 2. * base.as_ref().span()),
        part.surface().clone(),
        projection,
        TOLERANCE,
    );
    assert!(
        matches!(outside, Err(ProjectedCurveError::Geometry(_))),
        "{outside:?}"
    );
}

#[test]
fn label_runs_finds_each_change_to_the_resolution() {
    let resolution = 1e-9;
    let label = |u: f64| match u {
        u if u < 0.3 => 'a',
        u if u < 0.7 => 'b',
        _ => 'a',
    };
    let runs = golf_core::intersect::label_runs((0., 1.), resolution, label);
    let values = runs.iter().map(|(l, _)| *l).collect::<Vec<_>>();
    assert_eq!(values, ['a', 'b', 'a']);
    let ends = [(0., 0.3), (0.3, 0.7), (0.7, 1.)];
    for ((_, (from, to)), (a, b)) in runs.iter().zip(ends) {
        assert!((from - a).abs() <= resolution, "{runs:?}");
        assert!((to - b).abs() <= resolution, "{runs:?}");
    }
}

#[test]
fn a_finite_projection_can_miss_a_plane_over_a_subrange() {
    let base = nurbs_circle(Point3::new(0., 0., 5.), 2.);
    let onto = plane(Point3::ZERO, Vector3::Z);
    for projection in [
        Projection::Along {
            direction: Vector3::Z,
            reach: 1.,
        },
        Projection::From {
            eye: Point3::new(0., 0., 10.),
            reach: 1.,
        },
    ] {
        assert!(
            ProjectedCurve::landing(
                base.as_ref(),
                (0., 4.),
                (&*onto).into(),
                projection,
                TOLERANCE
            )
            .is_empty()
        );
        assert!(
            matches!(ProjectedCurve::over(base.as_ref(), (1., 2.), onto.clone(), projection, TOLERANCE), Err(ProjectedCurveError::Missed {u}) if (1. ..=2.).contains(&u)),
            "{projection:?}"
        );
    }
}

#[test]
fn the_in_reach_part_of_an_oblique_line_has_an_exact_planar_projection() {
    let (line, iso) =
        Line::between(&Point3::new(0., 0., 0.), &Point3::new(4., 0., 4.)).expect("a line");
    let base = Placed::new(Curve::Line(line), rigid(iso));
    let onto = plane(Point3::ZERO, Vector3::Z);
    for projection in [
        Projection::Along {
            direction: Vector3::Z,
            reach: 2.,
        },
        Projection::From {
            eye: Point3::new(0., 0., 10.),
            reach: 2.,
        },
    ] {
        let valid = ProjectedCurve::over(
            base.as_ref(),
            (0.1, 1.),
            onto.clone(),
            projection,
            TOLERANCE,
        )
        .expect("the whole trim lands within reach");
        assert_eq!(valid.error(), 0.);
        let crossing =
            ProjectedCurve::over(base.as_ref(), (1., 5.), onto.clone(), projection, TOLERANCE);
        assert!(
            matches!(crossing, Err(ProjectedCurveError::Missed { u }) if (1. ..=5.).contains(&u))
        );
    }
}

#[test]
fn a_grazing_projection_uses_the_point_at_the_reach_limit() {
    let direction = Vector3::new(1., 0., -0.1).normalize();
    let height = -direction.z + 0.4 * TOLERANCE;
    let (line, at) =
        Line::between(&Point3::new(0., 0., height), &Point3::new(0., 1., height)).expect("line");
    let curve = Placed::new(Curve::Line(line), rigid(at));
    let surface = plane(Point3::ZERO, Vector3::Z);
    let projection = Projection::Along {
        direction,
        reach: 1.,
    };
    let projected = ProjectedCurve::new(curve.as_ref(), surface.clone(), projection, TOLERANCE)
        .expect("line endpoint meets to tolerance");
    let meeting = projection
        .meeting(Point3::new(0., 0.5, height), (&*surface).into(), TOLERANCE)
        .expect("endpoint");
    assert!(projected.at(0.5).distance(surface.point(meeting.uv)) <= TOLERANCE);
}
