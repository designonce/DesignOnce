/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The contract in src/intersect/CONTRACT.md, on the faces of parts `golf_ops` builds.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_bvh::Aabb;
use golf_core::geometry::Circle;
use golf_core::geometry::CoedgeKind;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Domain;
use golf_core::geometry::DomainCoedge;
use golf_core::geometry::DomainCovertex;
use golf_core::geometry::DomainLoop;
use golf_core::geometry::EdgeId;
use golf_core::geometry::Extrusion;
use golf_core::geometry::FaceGeometry;
use golf_core::geometry::Line;
use golf_core::geometry::LoopKind;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Revolution;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::Umm;
use golf_core::intersect::Branch;
use golf_core::intersect::CurveMeeting;
use golf_core::intersect::CurveSurfaceMeeting;
use golf_core::intersect::Known;
use golf_core::intersect::Meeting;
use golf_core::intersect::Segment;
use golf_core::intersect::curve_face;
use golf_core::intersect::curve_surface;
use golf_core::intersect::face_face;
use golf_core::intersect::face_face_given;
use golf_core::intersect::on_one_surface;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// `golf_core::intersect::surfaces` to a positive tolerance, which it takes.
fn surfaces<'a, 'b>(
    a: impl Into<golf_core::geometry::PlacedOwnerRef<'a, Surface>>,
    b: impl Into<golf_core::geometry::PlacedOwnerRef<'b, Surface>>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
) -> golf_core::intersect::SurfaceIntersection {
    golf_core::intersect::surfaces(a, b, bounds, tolerance).expect("a positive tolerance")
}

const TOLERANCE: f64 = 1e-7;

/// How far a point computed in the part's coordinates may be from its closed form.
const ROUNDING: f64 = 1e-12;

/// A box's faces by their place in key order, as golf_ops' contract gives it: y = 0, x = its width,
/// y = its depth, x = 0, the bottom, the top.
const BOX_Y0: usize = 0;
const BOX_X: usize = 1;
const BOX_X0: usize = 3;
const BOX_BOTTOM: usize = 4;
const BOX_TOP: usize = 5;
/// A cylinder's top: its side, its bottom, then its top.
const CYLINDER_TOP: usize = 2;

/// The face at place `i` in `part`'s key order.
fn face(part: &Part, i: usize) -> FaceKey {
    part.faces().nth(i).expect("the part has the face").0
}

fn faces(part: &Part, kind: fn(&Surface) -> bool) -> Vec<FaceKey> {
    part.faces()
        .filter(|(_, f)| kind(f.surface_local().geometry))
        .map(|(k, _)| k)
        .collect()
}

fn meet(a: &Part, fa: FaceKey, b: &Part, fb: FaceKey) -> Meeting {
    meet_by(a, fa, b, fb, |ga, gb| face_face(ga, gb, TOLERANCE))
}

/// Where faces `fa` of `a` and `fb` of `b` meet, by `by`.
fn meet_by<F>(a: &Part, fa: FaceKey, b: &Part, fb: FaceKey, by: F) -> Meeting
where
    F: Fn(
        FaceGeometry<'_>,
        FaceGeometry<'_>,
    ) -> Result<Meeting, golf_core::intersect::IntersectError>,
{
    try_meet_by(a, fa, b, fb, by).expect("the faces intersect")
}

/// What `by` gives for faces `fa` of `a` and `fb` of `b`.
fn try_meet_by<F>(
    a: &Part,
    fa: FaceKey,
    b: &Part,
    fb: FaceKey,
    by: F,
) -> Result<Meeting, golf_core::intersect::IntersectError>
where
    F: Fn(
        FaceGeometry<'_>,
        FaceGeometry<'_>,
    ) -> Result<Meeting, golf_core::intersect::IntersectError>,
{
    fn geometry(
        part: &Part,
        f: FaceKey,
    ) -> (golf_core::geometry::PlacedOwnerRef<'_, Surface>, Domain) {
        let view = part.face(f).expect("the face exists");
        let held = view.domain().expect("the face has a domain");
        let domain = &held.parametric().expect("the face is on a surface").domain;
        (
            view.surface().expect("the face has a frame"),
            domain.as_ref().clone(),
        )
    }
    let (sa, da) = geometry(a, fa);
    let (sb, db) = geometry(b, fb);
    by(
        FaceGeometry {
            trim_precision: None,
            surface: sa,
            domain: (&da).into(),
            bounds: None,
            leaves: None,
            parts: None,
        },
        FaceGeometry {
            trim_precision: None,
            surface: sb,
            domain: (&db).into(),
            bounds: None,
            leaves: None,
            parts: None,
        },
    )
}

fn segments(m: Meeting) -> Vec<Segment> {
    match m {
        Meeting::Segments(s) => s,
        Meeting::Coincident => panic!("the faces are not one surface"),
    }
}

/// The furthest a segment strays from a surface, sampled along it.
fn off(segment: &Segment, part: &Part, f: FaceKey) -> f64 {
    let s = part
        .face(f)
        .expect("the face exists")
        .surface()
        .expect("the face has a frame");
    let span = segment.curve.span();
    (0..=64)
        .map(|k| {
            let p = segment.point(span * k as f64 / 64.);
            let local = s.isometry.inverse_transform_point(p);
            let uv = s
                .geometry
                .project(&local, None)
                .expect("the point projects");
            (s.geometry.point(uv) - local).length()
        })
        .fold(0., f64::max)
}

fn place_part(mut part: Part, at: &Isometry3) -> Part {
    part.edit(|op| op.move_by(at))
        .expect("rigid fixture movement");
    part
}

fn moved(part: Part, x: f64, y: f64, z: f64) -> Part {
    place_part(part, &Isometry3::translation(x, y, z))
}

#[test]
fn two_crossing_square_faces_meet_along_a_line_between_their_edges() {
    let (a, _) = golf_ops::cuboid(2., 2., 2.).expect("the box is valid");
    let b = moved(
        golf_ops::cuboid(2., 2., 2.).expect("the box is valid").0,
        1.,
        1.,
        1.,
    );
    // The top of the first box, z = 2, and the side of the second at x = 1.
    let top = face(&a, BOX_TOP);
    let side = face(&b, BOX_X0);
    let found = segments(meet(&a, top, &b, side));
    assert_eq!(found.len(), 1);
    // From (1, 1, 2) to (1, 2, 2), either way.
    let [p, q] = found[0].ends();
    let (lo, hi) = (p.y.min(q.y), p.y.max(q.y));
    assert!((p.x - 1.).abs() <= 1e-9 && (q.x - 1.).abs() <= 1e-9);
    assert!((p.z - 2.).abs() <= 1e-9 && (q.z - 2.).abs() <= 1e-9);
    assert!((lo - 1.).abs() <= 1e-9 && (hi - 2.).abs() <= 1e-9);
}

/// Zero, a negative distance, NaN and infinity are refused by `face_face`, `face_face_given`,
/// `surfaces`, `on_one_surface` and `meet_in_closed_form` before any work; the default tolerance gives what golf's base tolerance gives.
#[test]
fn a_tolerance_that_is_not_finite_and_above_zero_is_refused() {
    use golf_core::intersect::IntersectError;
    use golf_spaces::Tolerance;
    let (a, _) = golf_ops::cuboid(2., 2., 2.).expect("the box is valid");
    let b = moved(
        golf_ops::cuboid(2., 2., 2.).expect("the box is valid").0,
        1.,
        1.,
        1.,
    );
    let (top, side) = (face(&a, BOX_TOP), face(&b, BOX_X0));
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let tilted = placed(
        Surface::Plane(Plane),
        Isometry3::from_parts(Vector3::ZERO, golf_spaces::Rotation3::from_rotation_x(0.5)),
    );
    for refused in [0., -1e-7, f64::NAN, f64::INFINITY] {
        let given = try_meet_by(&a, top, &b, side, |ga, gb| {
            assert_eq!(
                on_one_surface(ga.clone(), gb.clone(), refused).map_err(|e| e.0.to_bits()),
                Err(refused.to_bits())
            );
            assert_eq!(
                golf_core::intersect::meet_in_closed_form(ga.surface, gb.surface, refused)
                    .map_err(|e| e.0.to_bits()),
                Err(refused.to_bits())
            );
            face_face(ga, gb, refused)
        });
        assert!(
            matches!(given, Err(IntersectError::Tolerance(_))),
            "{refused}: {given:?}"
        );
        let given = try_meet_by(&a, top, &b, side, |ga, gb| {
            face_face_given(ga, gb, Vec::new, &[], TOLERANCE, refused)
        });
        assert!(
            matches!(given, Err(IntersectError::Tolerance(_))),
            "{refused}: {given:?}"
        );
        let found = golf_core::intersect::surfaces(&plane, &tilted, &around(), refused);
        assert!(
            matches!(found, Err(IntersectError::Tolerance(_))),
            "{refused}: {found:?}"
        );
    }
    let by_default = segments(meet_by(&a, top, &b, side, |ga, gb| {
        face_face(ga, gb, Tolerance::Default)
    }));
    let by_base = segments(meet(&a, top, &b, side));
    assert_eq!(by_default.len(), 1);
    assert_eq!(by_default[0].ends(), by_base[0].ends());
    let found = golf_core::intersect::surfaces(&plane, &tilted, &around(), Tolerance::Default)
        .expect("the default tolerance is taken");
    assert_eq!(found.branches.len(), 1);
}

#[test]
fn a_cylinder_through_a_plane_face_meets_it_in_a_whole_circle() {
    let (plate, _) = golf_ops::cuboid(10., 10., 1.).expect("the box is valid");
    let rod = moved(
        golf_ops::cylinder(2., 5.).expect("the rod is valid").0,
        5.,
        5.,
        -2.,
    );
    let top = face(&plate, BOX_TOP);
    let side = faces(&rod, |s| matches!(s, Surface::Cylinder(_)))[0];
    let found = segments(meet(&plate, top, &rod, side));
    assert_eq!(found.len(), 1);
    assert!(found[0].closed);
    assert!((found[0].curve.span() - TAU * 2.).abs() <= 1e-9);
    assert!(off(&found[0], &plate, top) <= 1e-12);
    assert!(off(&found[0], &rod, side) <= 1e-12);
}

#[test]
fn a_sphere_cutting_a_square_face_meets_it_in_arcs_inside_the_square() {
    let (cube, _) = golf_ops::cuboid(8., 8., 8.).expect("the box is valid");
    let ball = moved(
        golf_ops::sphere(6.).expect("the sphere is valid").0,
        4.,
        4.,
        4.,
    );
    let top = face(&cube, BOX_TOP);
    let sphere = faces(&ball, |s| matches!(s, Surface::Sphere(_)))[0];
    let found = segments(meet(&cube, top, &ball, sphere));
    // The circle of radius √20 about the square's centre leaves the square of half-side 4 at each
    // side: four arcs, one round each corner.
    assert_eq!(found.len(), 4);
    for s in &found {
        assert!(!s.closed);
        assert!(off(s, &cube, top) <= 1e-9);
        assert!(off(s, &ball, sphere) <= 1e-9);
    }
}

#[test]
fn a_plane_through_a_spheres_poles_meets_it_in_two_meridians_inside_its_parameters() {
    const RADIUS: f64 = 3.;
    let ball = golf_ops::sphere(RADIUS).expect("the sphere is valid").0;
    let sphere = faces(&ball, |s| matches!(s, Surface::Sphere(_)))[0];
    let poles = FRAC_PI_2 * RADIUS;
    // A box's face x = 0 through the axis, turned about it: at no turn, its circle starts on the
    // seam; at 0.35, the middle of the circle is at a pole.
    for turn in [0., 0.35, FRAC_PI_2] {
        let (cube, _) = golf_ops::cuboid(10., 10., 10.).expect("the box is valid");
        let cube = place_part(
            moved(cube, 0., -5., -5.),
            &Isometry3::rotation(Vector3::Z * turn),
        );
        let side = face(&cube, BOX_X0);
        let found = segments(meet(&cube, side, &ball, sphere));
        assert_eq!(found.len(), 2, "{turn}");
        for s in &found {
            assert!(!s.closed);
            let span = s.curve.span();
            assert!((span - PI * RADIUS).abs() <= ROUNDING, "{span}");
            let pcurve = &s.pcurves[1];
            for k in 0..=64 {
                let v = pcurve.point(Umm(span * k as f64 / 64.)).0.y;
                assert!(v.abs() <= poles + ROUNDING, "{turn}: {v}");
                // On the sphere: its ends are at the poles, where every `u` is nearest.
                let p = s.point(span * k as f64 / 64.);
                assert!((p.length() - RADIUS).abs() <= ROUNDING, "{turn}: {p:?}");
            }
        }
    }
}

#[test]
fn a_plane_face_round_one_pole_of_a_turned_sphere_meets_it_in_two_arcs_that_end_there() {
    const RADIUS: f64 = 3.;
    // From the pole to (0, ±1, √8), where the arc leaves the face.
    let span = RADIUS * (1. / RADIUS).asin();
    // A box's face x = 0 from y = -1 to 1 and z = 2 to 5: the sphere's circle in it is an arc with
    // its middle at the north pole. Both are turned together about x, which puts the pole at
    // angles either side of where the circle's parameter starts.
    for turn in [0., 1., 2., 2.5, 3., 4., 5.] {
        let rotation = Isometry3::rotation(Vector3::X * turn);
        let ball = place_part(
            golf_ops::sphere(RADIUS).expect("the sphere is valid").0,
            &rotation,
        );
        let sphere = faces(&ball, |s| matches!(s, Surface::Sphere(_)))[0];
        let cube = place_part(
            moved(
                golf_ops::cuboid(10., 2., 3.).expect("the box is valid").0,
                0.,
                -1.,
                2.,
            ),
            &rotation,
        );
        let side = face(&cube, BOX_X0);
        let pole = rotation * Point3::new(0., 0., RADIUS);
        let found = segments(meet(&cube, side, &ball, sphere));
        assert_eq!(found.len(), 2, "{turn}");
        for s in &found {
            assert!(!s.closed);
            assert!((s.curve.span() - span).abs() <= ROUNDING, "{turn}");
            let at_pole = s
                .ends()
                .iter()
                .filter(|p| p.distance(pole) <= ROUNDING)
                .count();
            assert_eq!(at_pole, 1, "{turn}: {:?}", s.ends());
        }
    }
}

#[test]
fn a_rod_through_a_spheres_axis_meets_it_in_two_marched_pieces_from_each_pole_round_to_it() {
    const RADIUS: f64 = 6.;
    let ball = golf_ops::sphere(RADIUS).expect("the ball is valid").0;
    // Radius 1 about x = 1: its side runs along the sphere's axis, so each loop where it meets the
    // sphere, one above and one below, runs through a pole.
    let rod = moved(
        golf_ops::cylinder(1., 20.).expect("the rod is valid").0,
        1.,
        0.,
        -10.,
    );
    let sphere = faces(&ball, |s| matches!(s, Surface::Sphere(_)))[0];
    let side = faces(&rod, |s| matches!(s, Surface::Cylinder(_)))[0];
    let found = segments(meet(&ball, sphere, &rod, side));
    assert_eq!(found.len(), 2);
    for s in &found {
        assert!(!s.closed);
        assert!(s.complete);
        let [p, q] = s.ends();
        let pole = Point3::new(0., 0., RADIUS * p.z.signum());
        assert!(
            p.distance(pole) <= TOLERANCE && q.distance(pole) <= TOLERANCE,
            "{p:?} {q:?}"
        );
        let span = s.curve.span();
        // Measured in closed form, as at a pole every `u` of the sphere is nearest.
        let furthest = (0..=64)
            .map(|k| s.point(span * k as f64 / 64.))
            .map(|p| {
                let ball = (p.length() - RADIUS).abs();
                let rod = (Vector3::new(p.x - 1., p.y, 0.).length() - 1.).abs();
                ball.max(rod)
            })
            .fold(0., f64::max);
        assert!(furthest <= s.curve_error.bound(), "{furthest}");
        for (pcurve, part, face) in [(&s.pcurves[0], &ball, sphere), (&s.pcurves[1], &rod, side)] {
            let surface = part
                .face(face)
                .expect("the face exists")
                .surface()
                .expect("the face has a frame");
            let furthest = (0..=4000)
                .map(|k| {
                    let u = Umm(span * k as f64 / 4000.);
                    let uv = pcurve.point(u);
                    let raised = surface.isometry * surface.geometry.point(uv);
                    raised.distance(s.isometry * s.curve.point(u))
                })
                .fold(0., f64::max);
            assert!(furthest <= TOLERANCE, "{furthest}");
        }
    }
}

#[test]
fn crossing_cylinders_are_marched_into_closed_loops_on_both() {
    let (big, _) = golf_ops::cylinder(3., 20.).expect("the cylinder is valid");
    let turn = Isometry3::from_parts(
        Vector3::new(-10., 0., 10.),
        golf_spaces::Rotation3::from_axis_angle(Vector3::Y, core::f64::consts::FRAC_PI_2),
    );
    let small = place_part(
        golf_ops::cylinder(1.5, 20.)
            .expect("the cylinder is valid")
            .0,
        &turn,
    );
    let fa = faces(&big, |s| matches!(s, Surface::Cylinder(_)))[0];
    let fb = faces(&small, |s| matches!(s, Surface::Cylinder(_)))[0];
    let found = segments(meet(&big, fa, &small, fb));
    // A thinner cylinder through a thicker one: a loop where it enters and one where it leaves,
    // crossing it.
    assert_eq!(found.len(), 2);
    for s in &found {
        assert!(s.closed);
        assert!(s.complete);
        assert!(!s.touching);
        assert!(!s.curve_error.is_proven());
        assert!(s.curve_error.bound() <= TOLERANCE);
        // Each surface's distance from the curve, found by projecting, independently of the fit.
        assert!(
            off(s, &big, fa) <= s.curve_error.bound(),
            "{} past {:?}",
            off(s, &big, fa),
            s.curve_error
        );
        assert!(
            off(s, &small, fb) <= s.curve_error.bound(),
            "{} past {:?}",
            off(s, &small, fb),
            s.curve_error
        );
        // Each pcurve raised onto its surface, against the curve at the same `u`, at points of its
        // own between the fit's.
        for (pcurve, part, f) in [(&s.pcurves[0], &big, fa), (&s.pcurves[1], &small, fb)] {
            let surface = part
                .face(f)
                .expect("the face exists")
                .surface()
                .expect("the face has a frame");
            let span = s.curve.span();
            let apart = (0..=97)
                .map(|k| {
                    let u = span * f64::from(k) / 97.;
                    let on = surface.isometry
                        * surface
                            .geometry
                            .point(pcurve.point(golf_core::geometry::Umm(u)));
                    (on - s.point(u)).length()
                })
                .fold(0., f64::max);
            assert!(
                apart <= s.error.bound().max(TOLERANCE) * 2.,
                "{apart} past {:?}",
                s.error
            );
        }
    }
}

#[test]
fn a_thin_rod_through_a_wide_cylinder_meets_it_in_two_small_closed_loops() {
    // Loops 12.6 round in a box over 1000 across, whose longest step is 2.5.
    let (big, _) = golf_ops::cylinder(500., 20.).expect("the cylinder is valid");
    let turn = Isometry3::from_parts(
        Vector3::new(-600., 0., 10.),
        golf_spaces::Rotation3::from_axis_angle(Vector3::Y, core::f64::consts::FRAC_PI_2),
    );
    let rod = place_part(
        golf_ops::cylinder(2., 1200.)
            .expect("the cylinder is valid")
            .0,
        &turn,
    );
    let fa = faces(&big, |s| matches!(s, Surface::Cylinder(_)))[0];
    let fb = faces(&rod, |s| matches!(s, Surface::Cylinder(_)))[0];
    let found = segments(meet(&big, fa, &rod, fb));
    assert_eq!(found.len(), 2);
    for s in &found {
        assert!(s.closed);
        assert!(s.complete);
        assert!(
            off(s, &big, fa) <= s.curve_error.bound(),
            "{} past {:?}",
            off(s, &big, fa),
            s.curve_error
        );
        assert!(
            off(s, &rod, fb) <= s.curve_error.bound(),
            "{} past {:?}",
            off(s, &rod, fb),
            s.curve_error
        );
    }
}

#[test]
fn crossing_cylinders_of_one_radius_meet_in_two_ellipses() {
    let (a, _) = golf_ops::cylinder(3., 20.).expect("the cylinder is valid");
    let turn = Isometry3::from_parts(
        Vector3::new(-10., 0., 10.),
        golf_spaces::Rotation3::from_axis_angle(Vector3::Y, core::f64::consts::FRAC_PI_2),
    );
    let b = place_part(a.fork().expect("the comparison branch forks").0, &turn);
    let fa = faces(&a, |s| matches!(s, Surface::Cylinder(_)))[0];
    let fb = faces(&b, |s| matches!(s, Surface::Cylinder(_)))[0];
    let found = segments(meet(&a, fa, &b, fb));
    assert_eq!(found.len(), 2);
    for s in &found {
        assert!(s.closed);
        assert!(matches!(s.curve, golf_core::geometry::Curve::Ellipse(_)));
        assert!(off(s, &a, fa) <= TOLERANCE);
        assert!(off(s, &b, fb) <= TOLERANCE);
    }
}

#[test]
fn a_piece_just_inside_a_boundary_is_one_complete_piece_across_the_face() {
    // The side of the second box at x = 2 - 2e-6 crosses the first box's top 20 tolerances inside
    // its edge at x = 2, from one side of the top to the other.
    let (a, _) = golf_ops::cuboid(2., 2., 2.).expect("the box is valid");
    let b = moved(
        golf_ops::cuboid(2., 4., 2.).expect("the box is valid").0,
        -2e-6,
        -1.,
        1.,
    );
    let top = face(&a, BOX_TOP);
    let side = face(&b, BOX_X);
    let found = segments(meet(&a, top, &b, side));
    assert_eq!(found.len(), 1);
    assert!(found[0].complete);
    let mut ends = found[0].ends();
    ends.sort_by(|p, q| p.y.total_cmp(&q.y));
    let expected = [
        Point3::new(2. - 2e-6, 0., 2.),
        Point3::new(2. - 2e-6, 2., 2.),
    ];
    for (end, at) in ends.iter().zip(expected) {
        assert!(end.distance(at) <= ROUNDING, "{ends:?}");
    }
}

#[test]
fn a_circle_just_inside_a_disc_is_one_complete_piece() {
    let (disc, _) = golf_ops::cylinder(10., 10.).expect("the cylinder is valid");
    // Coaxial and taller: its side meets the disc's top in a circle 0.001 inside its edge.
    let tool = moved(
        golf_ops::cylinder(9.999, 12.)
            .expect("the cylinder is valid")
            .0,
        0.,
        0.,
        -1.,
    );
    let top = face(&disc, CYLINDER_TOP);
    let side = faces(&tool, |s| matches!(s, Surface::Cylinder(_)))[0];
    let found = segments(meet(&disc, top, &tool, side));
    assert_eq!(found.len(), 1);
    assert!(found[0].closed);
    assert!(found[0].complete);
}

#[test]
fn a_rod_all_but_parallel_to_a_plate_meets_its_top_along_two_lines_across_it() {
    // A rod of radius 1 along x, its axis 0.5 above the top of a plate 10 long, tilted about y:
    // the ellipse has major radius 1 / sin(tilt), over 1e11 at the smallest tilt.
    let plate = place_part(
        golf_ops::cuboid(10., 10., 1.).expect("the box is valid").0,
        &Isometry3::translation(0., -5., -1.),
    );
    let top = face(&plate, BOX_TOP);
    for tilt in [1e-9, 1e-11] {
        let rod = place_part(
            place_part(
                place_part(
                    golf_ops::cylinder(1., 12.)
                        .expect("the cylinder is valid")
                        .0,
                    &Isometry3::from_parts(
                        Vector3::new(-6., 0., 0.),
                        golf_spaces::Rotation3::from_axis_angle(
                            Vector3::Y,
                            core::f64::consts::FRAC_PI_2,
                        ),
                    ),
                ),
                &Isometry3::rotation(Vector3::Y * tilt),
            ),
            &Isometry3::translation(5., 0., 0.5),
        );
        let side = faces(&rod, |s| matches!(s, Surface::Cylinder(_)))[0];
        let found = segments(meet(&plate, top, &rod, side));
        assert_eq!(found.len(), 2, "tilt {tilt}");
        for s in &found {
            assert!(s.complete);
            // So flat over the plate that each piece comes back as its chord.
            assert!(matches!(s.curve, golf_core::geometry::Curve::Line(_)));
            assert!(s.curve_error.is_proven());
            assert!(s.curve_error.bound() <= TOLERANCE / 10.);
            assert!(off(s, &plate, top) <= TOLERANCE);
            assert!(off(s, &rod, side) <= TOLERANCE);
            // From one edge of the plate to the other.
            let mut x = s.ends().map(|p| p.x);
            x.sort_by(f64::total_cmp);
            assert!(
                x[0].abs() <= ROUNDING && (x[1] - 10.).abs() <= ROUNDING,
                "{x:?}"
            );
        }
    }
}

/// The line from `a` to `b` as a curve of its own.
fn line(a: Point3, b: Point3) -> SpaceCurve {
    let (line, isometry) = Line::between(&a, &b).expect("the ends differ");
    SpaceCurve::free(
        golf_core::geometry::Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("finite placement"),
    )
}

/// Where `curve` over its first `length` crosses `part`'s face `f`.
fn crossings(curve: &SpaceCurve, length: f64, part: &Part, f: FaceKey) -> Vec<f64> {
    let view = part.face(f).expect("the face exists");
    let held = view.domain().expect("the face has a domain");
    let domain = &held.parametric().expect("the face is on a surface").domain;
    let face = FaceGeometry {
        trim_precision: None,
        surface: view.surface().expect("the face has a frame"),
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    curve_face(curve, (Umm(0.), Umm(length)), face, TOLERANCE)
}

#[test]
fn a_line_crosses_a_sphere_at_two_points() {
    let ball = golf_ops::sphere(2.).expect("the sphere is valid").0;
    let face = ball.faces().next().expect("one face").0;
    let through = line(Point3::new(-5., 0., 0.), Point3::new(5., 0., 0.));
    let found = crossings(&through, 10., &ball, face);
    assert_eq!(found.len(), 2);
    assert!((found[0] - 3.).abs() <= 1e-9 && (found[1] - 7.).abs() <= 1e-9);
    // Nearly touching, the line crosses in a chord of 0.01, inside one step between samples.
    let d = (4f64 - 2.5e-5).sqrt();
    let near = line(Point3::new(-5., d, 0.), Point3::new(5., d, 0.));
    let found = crossings(&near, 10., &ball, face);
    assert_eq!(found.len(), 2);
    assert!((found[0] - 4.995).abs() <= 1e-9 && (found[1] - 5.005).abs() <= 1e-9);
}

#[test]
fn a_line_crosses_a_cone_near_its_tip_twice() {
    // A cone of radius 100 at z = 0, and a line across it where its radius is 1e-6.
    const RADIUS: f64 = 100.;
    const SECTION: f64 = 1e-6;
    /// How far a meeting may be from its closed form: the cone's radius near its tip is rounded at
    /// the size of its radius at z = 0.
    const TIP_ROUNDING: f64 = 64. * f64::EPSILON * RADIUS;
    let angle = core::f64::consts::FRAC_PI_4;
    let z = (SECTION - RADIUS) / angle.tan();
    let cone = Placed::new(
        Surface::Cone(golf_core::geometry::Cone::new(RADIUS, angle).expect("the cone is valid")),
        golf_spaces::Rigid::IDENTITY,
    );
    let across = line(
        Point3::new(-10. * SECTION, 0., z),
        Point3::new(10. * SECTION, 0., z),
    );
    let found = point_meetings(&across, (0., 20. * SECTION), &cone, TOLERANCE);
    let meetings = found.iter().map(|m| (m.t, m.touching)).collect::<Vec<_>>();
    assert_eq!(meetings.len(), 2, "{found:?}");
    for ((t, touching), expected) in meetings.into_iter().zip([9. * SECTION, 11. * SECTION]) {
        assert!(!touching, "{found:?}");
        assert!(
            (t - expected).abs() <= TIP_ROUNDING,
            "{t} against {expected}"
        );
    }
}

#[test]
fn a_line_crossing_a_face_s_surface_outside_the_face_does_not_cross_the_face() {
    let (plate, _) = golf_ops::cuboid(10., 10., 1.).expect("the box is valid");
    let top = face(&plate, BOX_TOP);
    let outside = line(Point3::new(20., 5., -1.), Point3::new(20., 5., 3.));
    assert_eq!(crossings(&outside, 4., &plate, top), Vec::<f64>::new());
    let inside = line(Point3::new(5., 5., -1.), Point3::new(5., 5., 3.));
    assert_eq!(crossings(&inside, 4., &plate, top), vec![2.]);
}

#[test]
fn a_plane_tilted_a_millionth_of_a_radian_against_a_cone_is_not_cut_in_a_circle() {
    // A cone widening by one along each unit of height, cut at height 50, where its radius is 51:
    // tilted 1e-6 rad, the plane is up to 5e-5 from the circle across the cone.
    let cone = golf_ops::cone(1., 101., 100.).expect("the cone is valid").0;
    let plate = place_part(
        place_part(
            golf_ops::cuboid(200., 200., 1.)
                .expect("the box is valid")
                .0,
            &Isometry3::translation(-100., -100., 49.),
        ),
        &Isometry3::rotation(Vector3::X * 1e-6),
    );
    let top = face(&plate, BOX_TOP);
    let side = faces(&cone, |s| matches!(s, Surface::Cone(_)))[0];
    let found = segments(meet(&plate, top, &cone, side));
    // One loop round the cone, marched.
    assert_eq!(found.len(), 1);
    assert!(found[0].closed);
    assert!(matches!(
        found[0].curve,
        golf_core::geometry::Curve::Nurbs(_)
    ));
    for segment in &found {
        assert!(
            off(segment, &plate, top) <= segment.curve_error.bound(),
            "{} past {:?}",
            off(segment, &plate, top),
            segment.curve_error
        );
        assert!(
            off(segment, &cone, side) <= segment.curve_error.bound(),
            "{} past {:?}",
            off(segment, &cone, side),
            segment.curve_error
        );
    }
}

#[test]
fn identical_cones_and_tori_are_one_surface() {
    let cone = golf_ops::cone(2., 1., 3.).expect("the cone is valid").0;
    let torus = golf_ops::torus(5., 1.).expect("the torus is valid").0;
    for (part, kind) in [
        (
            &cone,
            (|s: &Surface| matches!(s, Surface::Cone(_))) as fn(&Surface) -> bool,
        ),
        (&torus, |s: &Surface| matches!(s, Surface::Torus(_))),
    ] {
        let side = faces(part, kind)[0];
        let copy = place_part(
            part.fork().expect("the comparison branch forks").0,
            &Isometry3::IDENTITY,
        );
        assert!(matches!(meet(part, side, &copy, side), Meeting::Coincident));
    }
}

#[test]
fn nearly_equal_crossing_cylinders_meet_in_two_nearby_loops_either_way_round() {
    // Radius 1 through radius 1.05: the loops where it enters and leaves come within
    // 2·√(1.05² − 1) ≈ 0.64 of each other.
    let (big, _) = golf_ops::cylinder(1.05, 10.).expect("the cylinder is valid");
    let turn = Isometry3::from_parts(
        Vector3::new(-5., 0., 5.),
        golf_spaces::Rotation3::from_axis_angle(Vector3::Y, core::f64::consts::FRAC_PI_2),
    );
    let small = place_part(
        golf_ops::cylinder(1., 10.)
            .expect("the cylinder is valid")
            .0,
        &turn,
    );
    let fa = faces(&big, |s| matches!(s, Surface::Cylinder(_)))[0];
    let fb = faces(&small, |s| matches!(s, Surface::Cylinder(_)))[0];
    for found in [
        segments(meet(&big, fa, &small, fb)),
        segments(meet(&small, fb, &big, fa)),
    ] {
        assert_eq!(found.len(), 2);
        for s in &found {
            assert!(s.closed);
            assert!(
                off(s, &big, fa) <= s.curve_error.bound(),
                "{} past {:?}",
                off(s, &big, fa),
                s.curve_error
            );
            assert!(
                off(s, &small, fb) <= s.curve_error.bound(),
                "{} past {:?}",
                off(s, &small, fb),
                s.curve_error
            );
        }
    }
}

#[test]
fn plane_faces_one_over_their_overlap_are_one_whatever_boxes_they_are_given() {
    // A unit square in z = 0, and one on a plane turned 3e-8 rad about the x axis: the turned
    // square strays at most 3e-8 from z = 0, inside the tolerance, but the planes part by more
    // than the tolerance 5 from the axis.
    const TURN: f64 = 3e-8;
    const GROWN: [f64; 3] = [1., 10., 1000.];
    let flat = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let turned = placed(
        Surface::Plane(Plane),
        Isometry3::from_parts(Vector3::ZERO, golf_spaces::Rotation3::from_rotation_x(TURN)),
    );
    let square = rectangle(
        golf_spaces::Point2::new(0., 0.),
        golf_spaces::Point2::new(1., 1.),
    );
    for by in GROWN {
        // Boxes about the squares' middles, `by` times as wide.
        let boxed = Aabb {
            min: Point3::new(0.5, 0.5, 0.) - Vector3::new(0.5, 0.5, 0.5) * by,
            max: Point3::new(0.5, 0.5, 0.) + Vector3::new(0.5, 0.5, 0.5) * by,
        };
        let [a, b] = [&flat, &turned].map(|surface| FaceGeometry {
            trim_precision: None,
            surface: surface.borrowed(),
            domain: (&square).into(),
            bounds: Some(boxed),
            leaves: None,
            parts: None,
        });
        assert!(
            on_one_surface(a.clone(), b.clone(), TOLERANCE) == Ok(true),
            "boxes {by} times as wide"
        );
        assert!(
            matches!(
                face_face(a, b, TOLERANCE).expect("the faces meet"),
                Meeting::Coincident
            ),
            "boxes {by} times as wide"
        );
    }
}

#[test]
fn a_ray_past_a_nurbs_face_s_edge_misses_it_whatever_box_the_face_is_given() {
    // A flat quadratic patch whose points move half as fast as its `u` at the face's edge nearer
    // x = 100, and as fast as its `v`, and a face of it over the middle of its parameters. A ray
    // straight down meets the patch 1.2 tolerances past that edge in space, 2.4 in the parameters,
    // so off the face; one 0.8 tolerances past it is on its boundary and cannot be counted; one
    // through the face's middle crosses it once.
    const TOLERANCE: f64 = 1e-3;
    const PAST: f64 = 1.2 * TOLERANCE;
    const NEAR: f64 = 0.8 * TOLERANCE;
    let knots = |degree: usize| {
        golf_core::nurbs::KnotVector::new(
            [vec![0.; degree + 1], vec![1.; degree + 1]].concat(),
            degree,
            false,
        )
        .expect("a valid knot vector")
    };
    let points = [0., 100., 100.]
        .into_iter()
        .flat_map(|x| [0., 10.].map(|y| Point3::new(x, y, 0.)))
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(knots(2), knots(1), points, None)
        .expect("a quadratic patch");
    let (surface, isometry) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the patch has size");
    let (lo, hi) = surface.spline().domain();
    let patch = placed(Surface::Nurbs(surface), isometry);
    // The face over the middle half of `u`, all of `v`.
    let (a, b) = (lo.x + (hi.x - lo.x) / 4., lo.x + (hi.x - lo.x) * 3. / 4.);
    let face_domain = rectangle(
        golf_spaces::Point2::new(a, lo.y),
        golf_spaces::Point2::new(b, hi.y),
    );
    let edge = patch.isometry * patch.geometry.point(golf_core::geometry::UVmm::new(b, 5.));
    let middle = patch.isometry
        * patch
            .geometry
            .point(golf_core::geometry::UVmm::new((a + b) / 2., 5.));
    let tight = golf_core::geometry::face_bounds(&patch.geometry, patch.isometry, &face_domain);
    for by in [1., 1000.] {
        let (centre, half) = ((tight.min + tight.max) / 2., (tight.max - tight.min) / 2.);
        let bounds = Aabb {
            min: centre - half * by - Vector3::splat(by - 1.),
            max: centre + half * by + Vector3::splat(by - 1.),
        };
        let face = FaceGeometry {
            trim_precision: None,
            surface: patch.borrowed(),
            domain: (&face_domain).into(),
            bounds: Some(bounds),
            leaves: None,
            parts: None,
        };
        let walls = golf_core::geometry::Walls::new(vec![Some(face)], TOLERANCE);
        let down = -Vector3::Z;
        let past = edge + Vector3::new(PAST, 0., 10.);
        assert_eq!(
            walls.crossed(&past, &down),
            Some(Vec::new()),
            "box {by} times as wide"
        );
        let near = edge + Vector3::new(NEAR, 0., 10.);
        assert_eq!(walls.crossed(&near, &down), None, "box {by} times as wide");
        assert_eq!(
            walls.crossed(&(middle + Vector3::Z * 10.), &down),
            Some(vec![0]),
            "box {by} times as wide"
        );
    }
}

#[test]
fn a_piece_on_a_bridge_narrower_than_the_samples_is_found() {
    // A plate left with a bridge 0.01 wide across its middle, between two cut-outs.
    let (plate, _) = golf_ops::cuboid(100., 100., 1.).expect("the box is valid");
    let cut = |x0: f64, x1: f64| {
        place_part(
            golf_ops::cuboid(x1 - x0, 80., 3.)
                .expect("the box is valid")
                .0,
            &Isometry3::translation(x0, 10., -1.),
        )
    };
    let mut bridged = plate.fork().expect("the cut branch forks").0;
    let report = golf_ops::boolean_all(
        &mut bridged,
        &[&cut(1., 49.995), &cut(50.005, 99.)],
        golf_ops::BooleanOp::Cut,
    )
    .expect("the cut-outs cut the plate");
    let top = report
        .revisions
        .face(face(&plate, BOX_TOP))
        .expect("the top maps")
        .expect("the top survives");
    let wall = place_part(
        golf_ops::cuboid(120., 1., 20.).expect("the box is valid").0,
        &Isometry3::translation(-10., 50., -10.),
    );
    let side = face(&wall, BOX_Y0);
    for found in [
        segments(meet(&bridged, top, &wall, side)),
        segments(meet(&wall, side, &bridged, top)),
    ] {
        let mut lengths = found.iter().map(|s| s.curve.span()).collect::<Vec<_>>();
        lengths.sort_by(f64::total_cmp);
        assert_eq!(lengths.len(), 3);
        assert!((lengths[0] - 0.01).abs() <= 1e-9, "{lengths:?}");
        assert!((lengths[1] - 1.).abs() <= 1e-9 && (lengths[2] - 1.).abs() <= 1e-9);
    }
}

fn placed(surface: Surface, isometry: Isometry3) -> Placed<Surface> {
    Placed::new(
        surface,
        golf_spaces::Rigid::new(isometry).expect("finite placement"),
    )
}

fn cylinder_at(radius: f64, x: f64) -> Placed<Surface> {
    placed(
        Surface::Cylinder(Cylinder::new(radius).expect("the radius is positive")),
        Isometry3::translation(x, 0., 0.),
    )
}

/// A box round the origin, over all the curves the touching tests look for.
fn around() -> Aabb<Vector3> {
    Aabb {
        min: Point3::splat(-10.),
        max: Point3::splat(10.),
    }
}

fn face_of<'a>(surface: &'a Placed<Surface>, domain: &'a Domain) -> FaceGeometry<'a> {
    FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: domain.into(),
        bounds: None,
        leaves: None,
        parts: None,
    }
}

/// The start of each coedge of each loop.
fn loop_starts(domain: &Domain) -> Vec<Vec<Point2>> {
    domain
        .loops()
        .iter()
        .map(|l| l.coedges.iter().map(|c| c.start.uv).collect())
        .collect()
}

/// Half way round a cylinder of radius 2 placed off the origin, moved out by 1: the cylinder of
/// radius 3 placed where it was, its `u` and the loops' scaled by 3/2; moved in by 3, past its
/// axis: the cylinder of radius 1, its `u` turned half way round.
#[test]
fn offset_face_moves_a_cylinders_face_and_its_loops() {
    let options = golf_core::geometry::OffsetOptions::default();
    let cylinder = placed(
        Surface::Cylinder(Cylinder::new(2.).expect("the radius is positive")),
        Isometry3::from_parts(
            Vector3::new(3., -1., 2.),
            golf_spaces::Rotation3::from_rotation_x(0.4),
        ),
    );
    let domain = rectangle(Point2::new(0., 0.), Point2::new(2. * PI, 4.));
    let out = golf_core::intersect::offset_face(&face_of(&cylinder, &domain), 1., &options)
        .expect("the cylinder moves out");
    let Surface::Cylinder(moved) = out.surface.as_geometry() else {
        panic!("{:?} is not a cylinder", out.surface.geometry);
    };
    assert_eq!(moved.radius(), 3.);
    assert_eq!(out.surface.isometry, cylinder.isometry);
    assert_eq!(out.parameters.scale(), Vector2::new(1.5, 1.));
    assert_eq!(out.parameters.translation(), Vector2::ZERO);
    let bound = golf_spaces::rounding::of(3. * PI);
    let expected = [(0., 0.), (3. * PI, 0.), (3. * PI, 4.), (0., 4.)];
    let starts = loop_starts(&out.domain);
    assert_eq!(starts.len(), 1);
    for (found, (u, v)) in starts[0].iter().zip(expected) {
        assert!((found - Point2::new(u, v)).length() <= bound, "{found:?}");
    }
    let through = golf_core::intersect::offset_face(&face_of(&cylinder, &domain), -3., &options)
        .expect("the cylinder moves past its axis");
    let Surface::Cylinder(moved) = through.surface.as_geometry() else {
        panic!("{:?} is not a cylinder", through.surface.geometry);
    };
    assert_eq!(moved.radius(), 1.);
    assert_eq!(through.parameters.scale(), Vector2::new(0.5, 1.));
    assert_eq!(through.parameters.translation(), Vector2::new(PI, 0.));
}

/// A sphere's face moved past its centre has its parameters the other way round; an extrusion's
/// moves only with `OffsetBases::Every`; a face with no loops has no box of parameters.
#[test]
fn offset_face_says_why_a_face_does_not_move() {
    use golf_core::intersect::OffsetFaceError;
    let default = golf_core::geometry::OffsetOptions::default();
    let every = golf_core::geometry::OffsetOptions {
        bases: golf_core::geometry::OffsetBases::Every,
        ..default
    };
    let sphere = placed(
        Surface::Sphere(Sphere::new(1.).expect("the radius is positive")),
        Isometry3::IDENTITY,
    );
    let cap = rectangle(Point2::new(0., -0.5), Point2::new(PI, 0.5));
    assert_eq!(
        golf_core::intersect::offset_face(&face_of(&sphere, &cap), -1.5, &default).err(),
        Some(OffsetFaceError::Reversed)
    );
    let ellipse = golf_core::geometry::Ellipse::full(2., 1.).expect("an ellipse");
    let wall = placed(
        Surface::from(
            Extrusion::new(Curve::Ellipse(ellipse), Isometry2::IDENTITY).expect("an extrusion"),
        ),
        Isometry3::IDENTITY,
    );
    let side = rectangle(Point2::new(0., 0.), Point2::new(ellipse.period(), 3.));
    assert_eq!(
        golf_core::intersect::offset_face(&face_of(&wall, &side), 0.5, &default).err(),
        Some(OffsetFaceError::Unsupported(
            golf_core::geometry::GeometryError::UnsupportedOffset
        ))
    );
    let out = golf_core::intersect::offset_face(&face_of(&wall, &side), 0.5, &every)
        .expect("the wall moves out");
    assert!(matches!(*out.surface.as_geometry(), Surface::Offset(_)));
    assert_eq!(loop_starts(&out.domain), loop_starts(&side));
    assert_eq!(
        golf_core::intersect::offset_face(&face_of(&wall, &Domain::new(Vec::new())), 0.5, &every)
            .err(),
        Some(OffsetFaceError::NoBox)
    );
}

#[test]
fn two_cones_about_one_axis_meet_in_the_circle_where_their_sides_cross() {
    // Radius 2 at z = 0 widening at 30°, and radius 4 at z = 0 narrowing at 30°: their sides
    // cross where both have radius 3, at z = 1 / tan 30°.
    let cone = |radius: f64, half_angle: f64| {
        placed(
            Surface::Cone(golf_core::geometry::Cone::new(radius, half_angle).expect("a cone")),
            Isometry3::IDENTITY,
        )
    };
    let angle = 30f64.to_radians();
    let found = surfaces(&cone(2., angle), &cone(4., -angle), &around(), TOLERANCE);
    assert!(!found.touching, "{found:?}");
    let [
        Branch::Circle {
            centre,
            normal,
            radius,
        },
    ] = found.branches.as_slice()
    else {
        panic!("one circle: {found:?}");
    };
    assert!((*radius - 3.).abs() <= ROUNDING, "{radius}");
    assert!(
        (centre.z - 1. / angle.tan()).abs() <= ROUNDING,
        "{centre:?}"
    );
    assert!((centre.x.hypot(centre.y)) <= ROUNDING, "{centre:?}");
    assert!(normal.cross(Vector3::Z).length() <= ROUNDING, "{normal:?}");
}

#[test]
fn surfaces_within_the_tolerance_of_each_other_touch_along_one_curve() {
    let sphere = |radius: f64| {
        placed(
            Surface::Sphere(Sphere::new(radius).expect("the radius is positive")),
            Isometry3::IDENTITY,
        )
    };
    let torus = placed(
        Surface::Torus(Torus::new(5., 1.).expect("the radii are valid")),
        Isometry3::IDENTITY,
    );
    let plane_at = |z: f64| placed(Surface::Plane(Plane), Isometry3::translation(0., 0., z));
    let near = TOLERANCE / 2.;
    let cases = [
        // Unit cylinders side by side, overlapping or apart by less than the tolerance.
        (cylinder_at(1., 0.), cylinder_at(1., 2. - 1e-9)),
        (cylinder_at(1., 0.), cylinder_at(1., 2. + near)),
        // One inside the other, either way round.
        (cylinder_at(2., 0.), cylinder_at(1., 1. + near)),
        (cylinder_at(1., 0.), cylinder_at(2., -1. - near)),
        // A sphere on a cylinder's axis, a little larger or smaller than it.
        (cylinder_at(1., 0.), sphere(1. + near)),
        (cylinder_at(1., 0.), sphere(1. - near)),
        // A plane across a torus's axis, on the top or bottom of its tube.
        (plane_at(1. + near), torus.clone()),
        (plane_at(-1. + near), torus.clone()),
        // A sphere on a torus's axis, against the inside of its tube: two profiles that are
        // circles touch.
        (sphere(4. + near), torus.clone()),
    ];
    for (k, (a, b)) in cases.iter().enumerate() {
        let found = surfaces(a, b, &around(), TOLERANCE);
        assert_eq!(found.branches.len(), 1, "case {k}: {found:?}");
        assert!(found.touching, "case {k}: {found:?}");
        // The curve is where they touch: within the tolerance of both.
        for s in [-1., 0., 1.] {
            let p = found.branches[0].point(s);
            let gaps = [from_surface(a, &p), from_surface(b, &p)];
            assert!(
                gaps.iter().all(|&gap| gap <= TOLERANCE),
                "case {k}: {gaps:?} at {p}"
            );
        }
    }
}

/// How far `p` is from `surface`, by projecting onto it.
fn from_surface(surface: &Placed<Surface>, p: &Point3) -> f64 {
    let local = surface.isometry.inverse_transform_point(*p);
    let uv = surface
        .geometry
        .project(&local, None)
        .expect("the point projects");
    (surface.geometry.point(uv) - local).length()
}

#[test]
fn surfaces_further_apart_than_the_tolerance_cross_or_miss() {
    // Unit cylinders overlapping by 0.1 cross along two lines; apart by twice the tolerance, they
    // miss.
    let crossing = surfaces(
        &cylinder_at(1., 0.),
        &cylinder_at(1., 1.9),
        &around(),
        TOLERANCE,
    );
    assert_eq!(crossing.branches.len(), 2);
    assert!(!crossing.touching);
    let apart = surfaces(
        &cylinder_at(1., 0.),
        &cylinder_at(1., 2. + 2. * TOLERANCE),
        &around(),
        TOLERANCE,
    );
    assert_eq!(apart.branches.len(), 0);
}

/// A flat NURBS patch over the unit square in z = 0, and a domain of all of it.
fn flat_patch() -> (Placed<Surface>, Domain) {
    let corners = [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec();
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid");
    let nurbs = golf_core::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
        .expect("four corners");
    whole_patch(nurbs)
}

/// The NURBS as a placed surface, and the domain of all of it.
fn whole_patch(nurbs: golf_core::nurbs::SplineSurface) -> (Placed<Surface>, Domain) {
    let (surface, isometry) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the patch has size");
    let (lo, hi) = surface.spline().domain();
    (placed(Surface::Nurbs(surface), isometry), rectangle(lo, hi))
}

/// The domain of the rectangle of parameters from `lo` to `hi`.
fn rectangle(lo: golf_spaces::Point2, hi: golf_spaces::Point2) -> Domain {
    Domain::new(vec![rectangle_loop(lo, hi, LoopKind::Outer, 0)])
}

/// The loop round the rectangle of parameters from `lo` to `hi`, anticlockwise as an outer loop
/// and clockwise as an inner one, its edges numbered from `first`.
fn rectangle_loop(
    lo: golf_spaces::Point2,
    hi: golf_spaces::Point2,
    kind: LoopKind,
    first: u64,
) -> DomainLoop {
    let mut corners = [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)]
        .map(|(u, v)| golf_spaces::Point2::new(u, v));
    if kind == LoopKind::Inner {
        corners.reverse();
    }
    let coedges = (0..4)
        .map(|i| {
            let (line, isometry) =
                Line::between(&corners[i], &corners[(i + 1) % 4]).expect("the corners differ");
            DomainCoedge {
                kind: CoedgeKind::Edge {
                    edge: EdgeId(first + i as u64),
                    reversed: false,
                    range: None,
                },
                pcurve: Pcurve::new(
                    golf_core::geometry::Curve::Line(line),
                    golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
                ),
                start: DomainCovertex {
                    uv: corners[i],
                    vertex: None,
                },
            }
        })
        .collect();
    DomainLoop { kind, coedges }
}

/// The NURBS patch made by turning a profile once round the z axis, its first parameter round the
/// axis from +x, with a period, and its second along the profile from its first point, on the
/// axis. `down` gives the profile's weighted points, as a distance from the axis and a height, on
/// `knots` of `degree`. With the domain of all of it: its side on the axis a limit where it
/// collapses, its sides round the period limits there, and its rim an edge.
fn surface_of_revolution(
    down: &[(f64, f64, f64)],
    knots: Vec<f64>,
    degree: usize,
) -> (Placed<Surface>, Domain) {
    let h = core::f64::consts::FRAC_1_SQRT_2;
    let round = [
        (1., 0., 1.),
        (1., 1., h),
        (0., 1., 1.),
        (-1., 1., h),
        (-1., 0., 1.),
        (-1., -1., h),
        (0., -1., 1.),
        (1., -1., h),
        (1., 0., 1.),
    ];
    let (points, weights): (Vec<_>, Vec<_>) = round
        .iter()
        .flat_map(|&(x, y, wu)| {
            down.iter()
                .map(move |&(r, z, wv)| (Point3::new(r * x, r * y, z), wu * wv))
        })
        .unzip();
    let knots_u = golf_core::nurbs::KnotVector::new(
        vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.],
        2,
        true,
    )
    .expect("valid");
    let knots_v = golf_core::nurbs::KnotVector::new(knots, degree, false).expect("valid");
    let nurbs = golf_core::nurbs::SplineSurface::new(knots_u, knots_v, points, Some(weights))
        .expect("a rational net");
    let (surface, isometry) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the patch has size");
    let (lo, hi) = surface.spline().domain();
    let surface = placed(Surface::Nurbs(surface), isometry);
    assert_eq!(
        surface.geometry.singularities(TOLERANCE),
        [[None, None], [Some(lo.y), None]],
        "the patch collapses on the axis alone"
    );
    // Anticlockwise from (lo, lo): along the axis, up the period's high side, back along the rim,
    // and down the period's low side.
    let mut domain = rectangle_loop(lo, hi, LoopKind::Outer, 0);
    let limits = [
        Some(golf_core::geometry::Limit::Singularity { axis: 1, at: lo.y }),
        Some(golf_core::geometry::Limit::Period { axis: 0, at: hi.x }),
        None,
        Some(golf_core::geometry::Limit::Period { axis: 0, at: lo.x }),
    ];
    for (coedge, limit) in domain.coedges.iter_mut().zip(limits) {
        if let Some(limit) = limit {
            coedge.kind = CoedgeKind::Limit(limit);
        }
    }
    (surface, Domain::new(vec![domain]))
}

/// The unit hemisphere above z = 0 as a NURBS patch ([`surface_of_revolution`]), its point on the
/// axis the pole.
fn dome() -> (Placed<Surface>, Domain) {
    let h = core::f64::consts::FRAC_1_SQRT_2;
    surface_of_revolution(
        &[(0., 1., 1.), (1., 1., h), (1., 0., 1.)],
        vec![0., 0., 0., 1., 1., 1.],
        2,
    )
}

/// A plane through `at`, with its normal along `normal`.
fn plane_through(at: Point3, normal: Vector3) -> Placed<Surface> {
    placed(
        Surface::Plane(Plane),
        golf_core::geometry::isometry_from_axes(at, normal, Vector3::Y.cross(normal))
            .expect("independent axes"),
    )
}

#[test]
fn a_branch_that_stops_at_the_apex_of_a_nurbs_cone_stops_short_of_its_end() {
    // A unit cone, its apex at (0, 0, 1), and a plane through the apex tilted across its axis: they
    // meet in two lines up the cone's side that meet at the apex, where neither goes on.
    let (cone, _) = surface_of_revolution(&[(0., 1., 1.), (1., 0., 1.)], vec![0., 0., 1., 1.], 1);
    let apex = cone.isometry * cone.geometry.singular_points(TOLERANCE)[0];
    let bounds = Aabb {
        min: Vector3::new(-2., -2., -1.),
        max: Vector3::new(2., 2., 2.),
    };
    let across = plane_through(apex, Vector3::new(0.8, 0.1, 0.6).normalize());
    let found = surfaces(&cone, &across, &bounds, TOLERANCE);
    assert_eq!(found.branches.len(), 2);
    for branch in &found.branches {
        let Branch::Points { stopped, .. } = branch else {
            panic!("the branch is marched");
        };
        // From the rim, where the surface ends, to the apex, where its side collapses, which is
        // no end of it.
        let ends = [
            golf_core::intersect::Stop::SurfaceEnd,
            golf_core::intersect::Stop::Corrector,
        ]
        .map(|stop| stopped.iter().filter(|&&s| s == stop).count());
        assert_eq!(ends, [1, 1], "{stopped:?}");
    }
}

#[test]
fn a_plane_through_the_pole_of_a_nurbs_dome_meets_it_in_two_marched_pieces_that_end_there() {
    let (dome, domain) = dome();
    let pole = dome.isometry * dome.geometry.singular_points(TOLERANCE)[0];
    // Turned 60 degrees from level about y: its circle on the sphere runs from the rim up through
    // the pole and down to the rim again.
    let plane = plane_through(pole, Vector3::new(3f64.sqrt() / 2., 0., 0.5));
    let square = rectangle(
        golf_spaces::Point2::new(-3., -3.),
        golf_spaces::Point2::new(3., 3.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let found = segments(
        face_face(
            face(dome.borrowed(), &domain),
            face(plane.borrowed(), &square),
            TOLERANCE,
        )
        .expect("the faces intersect"),
    );
    assert_eq!(found.len(), 2);
    for s in &found {
        assert!(!s.closed);
        assert!(s.complete);
        let at_pole = s
            .ends()
            .iter()
            .filter(|p| p.distance(pole) <= TOLERANCE)
            .count();
        assert_eq!(at_pole, 1, "{:?}", s.ends());
        let span = s.curve.span();
        let furthest = (0..=4000)
            .map(|k| {
                let u = Umm(span * k as f64 / 4000.);
                let uv = s.pcurves[0].point(u);
                let raised = dome.isometry * dome.geometry.point(uv);
                raised.distance(s.isometry * s.curve.point(u))
            })
            .fold(0., f64::max);
        assert!(furthest <= TOLERANCE, "{furthest}");
    }
}

#[test]
fn a_rod_sunk_into_a_patch_by_less_than_the_tolerance_touches_it_and_one_sunk_further_crosses() {
    // A rod along x over the flat NURBS patch: sunk into it, they meet in two lines along it,
    // marched; by half the tolerance the patch stays within the tolerance of the rod between them.
    const RADIUS: f64 = 0.25;
    let (patch, domain) = flat_patch();
    for (depth, touching) in [(0.5 * TOLERANCE, true), (1e-3, false)] {
        let rod = placed(
            Surface::Cylinder(Cylinder::new(RADIUS).expect("the radius is positive")),
            Isometry3::from_parts(
                Vector3::new(0., 0.5, RADIUS - depth),
                golf_spaces::Rotation3::from_rotation_y(FRAC_PI_2),
            ),
        );
        let round = rectangle(
            golf_spaces::Point2::new(0., -0.5),
            golf_spaces::Point2::new(TAU * RADIUS, 1.5),
        );
        let face = |surface, domain| FaceGeometry {
            trim_precision: None,
            surface,
            domain: golf_core::geometry::DomainRef::Borrowed(domain),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let found = segments(
            face_face(
                face(patch.borrowed(), &domain),
                face(rod.borrowed(), &round),
                TOLERANCE,
            )
            .expect("the faces intersect"),
        );
        assert_eq!(found.len(), 2, "{depth}");
        for s in &found {
            assert!(
                matches!(s.curve, golf_core::geometry::Curve::Nurbs(_)),
                "{depth}"
            );
            assert_eq!(s.touching, touching, "{depth}");
        }
    }
}

#[test]
fn identical_thin_bands_round_a_nurbs_dome_are_on_one_surface() {
    let (dome, _) = dome();
    let Surface::Nurbs(nurbs) = dome.as_geometry() else {
        panic!("the dome is a NURBS");
    };
    let (lo, hi) = nurbs.spline().domain();
    // All the way round, over a fiftieth of the way from the pole to the rim: few points of a
    // grid over the band's box are nearest a point of the band.
    let at = |share: f64| lo.y + (hi.y - lo.y) * share;
    let mut band = rectangle_loop(
        golf_spaces::Point2::new(lo.x, at(0.6)),
        golf_spaces::Point2::new(hi.x, at(0.62)),
        LoopKind::Outer,
        0,
    );
    band.coedges[1].kind =
        CoedgeKind::Limit(golf_core::geometry::Limit::Period { axis: 0, at: hi.x });
    band.coedges[3].kind =
        CoedgeKind::Limit(golf_core::geometry::Limit::Period { axis: 0, at: lo.x });
    let band = Domain::new(vec![band]);
    let copy = dome.clone();
    let face = |surface| FaceGeometry {
        trim_precision: None,
        surface,
        domain: (&band).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    assert_eq!(
        on_one_surface(face(dome.borrowed()), face(copy.borrowed()), TOLERANCE),
        Ok(true)
    );
    assert!(matches!(
        face_face(face(dome.borrowed()), face(copy.borrowed()), TOLERANCE),
        Ok(Meeting::Coincident)
    ));
}

#[test]
fn a_bowl_touching_a_small_square_at_one_point_is_not_one_surface_with_it() {
    // The bowl z = x² + y² over [-1, 1]², and a square 0.02 across in z = 0 about the origin:
    // they touch only at the origin, and the bowl is 2e-4 above the square's corners.
    const HALF: f64 = 0.01;
    let knots = golf_core::nurbs::KnotVector::new(vec![-1., -1., -1., 1., 1., 1.], 2, false)
        .expect("a valid knot vector");
    let (xs, zs) = ([-1., 0., 1.], [1., -1., 1.]);
    let points = (0..3)
        .flat_map(|i| (0..3).map(move |j| Point3::new(xs[i], xs[j], zs[i] + zs[j])))
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(knots.clone(), knots, points, None)
        .expect("a quadratic bowl");
    let (surface, isometry) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the bowl has size");
    let (lo, hi) = surface.spline().domain();
    let bowl = placed(Surface::Nurbs(surface), isometry);
    let flat = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let whole = rectangle(lo, hi);
    let square = rectangle(
        golf_spaces::Point2::new(-HALF, -HALF),
        golf_spaces::Point2::new(HALF, HALF),
    );
    let [a, b] = [(&bowl, &whole), (&flat, &square)].map(|(surface, domain)| FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    });
    for (a, b) in [(a.clone(), b.clone()), (b, a)] {
        assert_eq!(on_one_surface(a.clone(), b.clone(), TOLERANCE), Ok(false));
        assert!(!matches!(
            face_face(a, b, TOLERANCE),
            Ok(Meeting::Coincident)
        ));
    }
}

#[test]
fn nurbs_faces_one_over_their_overlap_are_one_whatever_boxes_they_are_given() {
    // A band round a NURBS dome, as above, and the same band of a copy of the dome, given boxes
    // about the band 1, 10 and 1000 times as wide as its own.
    let (dome, _) = dome();
    let Surface::Nurbs(nurbs) = dome.as_geometry() else {
        panic!("the dome is a NURBS");
    };
    let (lo, hi) = nurbs.spline().domain();
    let at = |share: f64| lo.y + (hi.y - lo.y) * share;
    let mut band = rectangle_loop(
        golf_spaces::Point2::new(lo.x, at(0.6)),
        golf_spaces::Point2::new(hi.x, at(0.62)),
        LoopKind::Outer,
        0,
    );
    band.coedges[1].kind =
        CoedgeKind::Limit(golf_core::geometry::Limit::Period { axis: 0, at: hi.x });
    band.coedges[3].kind =
        CoedgeKind::Limit(golf_core::geometry::Limit::Period { axis: 0, at: lo.x });
    let band = Domain::new(vec![band]);
    let copy = dome.clone();
    let tight = golf_core::geometry::face_bounds(&dome.geometry, dome.isometry, &band);
    let (centre, half) = ((tight.min + tight.max) / 2., (tight.max - tight.min) / 2.);
    for by in [1., 10., 1000.] {
        let face = |surface| FaceGeometry {
            trim_precision: None,
            surface,
            domain: (&band).into(),
            bounds: Some(Aabb {
                min: centre - half * by,
                max: centre + half * by,
            }),
            leaves: None,
            parts: None,
        };
        let (a, b) = (face(dome.borrowed()), face(copy.borrowed()));
        assert!(
            on_one_surface(a.clone(), b.clone(), TOLERANCE) == Ok(true),
            "boxes {by} times as wide"
        );
        assert!(
            matches!(face_face(a, b, TOLERANCE), Ok(Meeting::Coincident)),
            "boxes {by} times as wide"
        );
    }
}

#[test]
fn a_line_passing_beside_a_bounded_patch_does_not_cross_it() {
    let (surface, domain) = flat_patch();
    let face = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    // Through the patch's plane 1 and 1.5 beyond its edge at x = 1, upright and slanted.
    for (a, b) in [
        (Point3::new(2., 0.5, -1.), Point3::new(2., 0.5, 1.)),
        (Point3::new(2., 0.5, -1.), Point3::new(3., 0.5, 1.)),
    ] {
        let found = curve_face(
            &line(a, b),
            (Umm(0.), Umm((b - a).length())),
            face.clone(),
            TOLERANCE,
        );
        assert_eq!(found, Vec::<f64>::new());
    }
    // Through the patch, it crosses half way.
    let through = line(Point3::new(0.5, 0.5, -1.), Point3::new(0.5, 0.5, 1.));
    assert_eq!(
        curve_face(&through, (Umm(0.), Umm(2.)), face, TOLERANCE),
        vec![1.]
    );
}

#[test]
fn a_plane_across_a_patch_between_two_holes_meets_it_either_side_of_and_between_them() {
    // The flat unit patch with two holes across the middle of its first parameter, one above the
    // other in its second, and the plane upright through the patch where its first parameter is in
    // the middle: they meet in three pieces, each traced from the points where the patch's edges
    // and the holes' edges meet the plane.
    let (patch, _) = flat_patch();
    let Surface::Nurbs(nurbs) = patch.as_geometry() else {
        panic!("the patch is a NURBS");
    };
    let (lo, hi) = nurbs.spline().domain();
    let at = |u: f64, v: f64| {
        golf_spaces::Point2::new(lo.x + (hi.x - lo.x) * u, lo.y + (hi.y - lo.y) * v)
    };
    let domain = Domain::new(vec![
        rectangle_loop(lo, hi, LoopKind::Outer, 0),
        rectangle_loop(at(0.3, 0.2), at(0.7, 0.4), LoopKind::Inner, 4),
        rectangle_loop(at(0.3, 0.6), at(0.7, 0.8), LoopKind::Inner, 8),
    ]);
    let point =
        |u: f64, v: f64| patch.isometry * patch.geometry.point(golf_core::geometry::UVmm(at(u, v)));
    let (start, end) = (point(0.5, 0.), point(0.5, 1.));
    let upright = placed(
        Surface::Plane(Plane),
        golf_core::geometry::isometry_from_axes(
            start,
            (end - start).cross(Vector3::Z),
            end - start,
        )
        .expect("the axes are apart"),
    );
    let square = rectangle(
        golf_spaces::Point2::new(-2., -2.),
        golf_spaces::Point2::new(2., 2.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let pieces = segments(
        face_face(
            face(patch.borrowed(), &domain),
            face(upright.borrowed(), &square),
            TOLERANCE,
        )
        .expect("the faces meet"),
    );
    // Each piece runs between two of the points where the line meets an edge.
    let mut found = pieces
        .iter()
        .map(|s| {
            let [p, q] = s
                .ends()
                .map(|e| (e - start).dot(end - start) / (end - start).length_squared());
            (p.min(q), p.max(q))
        })
        .collect::<Vec<_>>();
    found.sort_by(|x, y| x.0.total_cmp(&y.0));
    let expected = [(0., 0.2), (0.4, 0.6), (0.8, 1.)];
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for (f, e) in found.iter().zip(expected) {
        assert!(
            (f.0 - e.0).abs().max((f.1 - e.1).abs()) <= 1e-6,
            "{found:?}"
        );
    }
}

#[test]
fn a_line_beside_a_bounded_patch_meets_its_surface_nowhere() {
    let (patch, _) = flat_patch();
    // Upright through the patch's plane 1 beyond its edge at x = 1, where the patch's nearest point
    // is on that edge, at its own height.
    let beside = line(Point3::new(2., 0.5, -1.), Point3::new(2., 0.5, 1.));
    assert_eq!(meetings(&beside, (0., 2.), &patch), Vec::new());
    let through = line(Point3::new(0.5, 0.5, -1.), Point3::new(0.5, 0.5, 1.));
    assert!(near_each(
        &meetings(&through, (0., 2.), &patch),
        &[(1., false)],
        ROUNDING
    ));
}

#[test]
fn a_line_ending_by_a_surface_or_passing_it_within_the_tolerance_meets_it_there() {
    // Down a slope of 1 in 10 to half the tolerance above the plane z = 0: the line would reach
    // the plane five tolerances past its end, but its end is within the tolerance of it.
    let length = (101_f64).sqrt();
    let shallow = line(
        Point3::new(0., 0., 1. + TOLERANCE / 2.),
        Point3::new(10., 0., TOLERANCE / 2.),
    );
    assert!(near_each(
        &meetings(&shallow, (0., length), &level_plane(0.)),
        &[(length, false)],
        ROUNDING
    ));
    // Past a sphere of radius 2 by half the tolerance: a touch where it comes nearest.
    let ball = Placed::new(
        Surface::Sphere(Sphere::new(2.).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    let past = line(
        Point3::new(-5., 2. + TOLERANCE / 2., 0.),
        Point3::new(5., 2. + TOLERANCE / 2., 0.),
    );
    assert!(near_each(
        &meetings(&past, (0., 10.), &ball),
        &[(5., true)],
        ROUNDING
    ));
    // Past it by twice the tolerance: nowhere.
    let apart = line(
        Point3::new(-5., 2. + 2. * TOLERANCE, 0.),
        Point3::new(5., 2. + 2. * TOLERANCE, 0.),
    );
    assert_eq!(meetings(&apart, (0., 10.), &ball), Vec::new());
}

#[test]
fn a_curve_meets_a_face_s_leaves_where_it_meets_the_surface_there() {
    // A circle upright across the flat unit patch's middle, starting on it, meets the patch's
    // surface at its start, half way round and back at its start; a line upright beside the
    // patch, where the face's leaves are not, meets it nowhere.
    let (patch, domain) = flat_patch();
    let leaves = golf_core::geometry::face_leaves(&patch.geometry, &domain);
    let parts = golf_core::geometry::FaceLeafParts::new(&patch.geometry, &leaves)
        .expect("a patch has leaves");
    let near = |curve: &SpaceCurve, range: (f64, f64)| {
        golf_core::intersect::curve_surface_near(curve, range, &patch, &parts, TOLERANCE)
            .into_iter()
            .map(|m| (m.t, m.touching))
            .collect::<Vec<_>>()
    };
    // Its parameter is its length, a quarter of a turn's angle.
    let round = TAU / 4.;
    let (circle, isometry) = golf_core::geometry::Circle::from_centre(
        &Point3::new(0.5, 0.5, 0.),
        &Point3::new(0.75, 0.5, 0.),
        &Vector3::Z,
        round,
    )
    .expect("a circle of radius 1/4");
    let circle = SpaceCurve::free(
        golf_core::geometry::Curve::Circle(circle),
        golf_spaces::Rigid::new(isometry).expect("finite placement"),
    );
    let found = near(&circle, (0., round));
    assert!(
        near_each(&found, &meetings(&circle, (0., round), &patch), 1e-9),
        "{found:?}"
    );
    assert!(
        near_each(
            &found,
            &[(0., false), (round / 2., false), (round, false)],
            1e-9
        ),
        "{found:?}"
    );
    let beside = line(Point3::new(2., 0.5, -1.), Point3::new(2., 0.5, 1.));
    assert_eq!(near(&beside, (0., 2.)), Vec::new());
}

#[test]
fn a_curve_meets_a_whole_sphere_with_no_loops_through_its_leaves() {
    // A sphere of radius 2 whose face has no edges, as a file may give it, and a whole circle of
    // radius 2 about (2, 0, 0) across it: the circle meets it in two points, as the search over the
    // whole sphere finds them.
    let sphere = placed(
        Surface::Sphere(Sphere::new(2.).expect("the radius is positive")),
        Isometry3::IDENTITY,
    );
    let (domain, _) = golf_core::geometry::face_domain(
        &sphere.geometry,
        &sphere.isometry,
        true,
        &[],
        &golf_core::geometry::DomainOptions {
            fit: golf_core::geometry::FitOptions::default(),
            tolerance: TOLERANCE,
        },
    )
    .expect("a whole sphere has a domain");
    let leaves = golf_core::geometry::face_leaves(&sphere.geometry, &domain);
    let parts = golf_core::geometry::FaceLeafParts::new(&sphere.geometry, &leaves)
        .expect("a sphere has leaves");
    // Its parameter is its length.
    let (circle, isometry) = golf_core::geometry::Circle::from_centre(
        &Point3::new(2., 0., 0.),
        &Point3::new(4., 0., 0.),
        &Vector3::Z,
        2. * TAU,
    )
    .expect("a circle of radius 2");
    let circle = SpaceCurve::free(
        golf_core::geometry::Curve::Circle(circle),
        golf_spaces::Rigid::new(isometry).expect("finite placement"),
    );
    let span = circle.span();
    let points = |meetings: Vec<golf_core::intersect::CurveMeeting>| {
        meetings.into_iter().map(|m| m.point).collect::<Vec<_>>()
    };
    let near = points(golf_core::intersect::curve_surface_near(
        &circle,
        (0., span),
        &sphere,
        &parts,
        TOLERANCE,
    ));
    let everywhere = points(point_meetings(&circle, (0., span), &sphere, TOLERANCE));
    assert_eq!(everywhere.len(), 2, "{everywhere:?}");
    assert_eq!(near, everywhere);
}

#[test]
fn a_line_touching_a_sphere_does_not_cross_it() {
    let ball = golf_ops::sphere(2.).expect("the sphere is valid").0;
    let face = ball.faces().next().expect("one face").0;
    let touching = line(Point3::new(-5., 2., 0.), Point3::new(5., 2., 0.));
    assert_eq!(crossings(&touching, 10., &ball, face), Vec::<f64>::new());
}

/// How many times the closed polygon through `points`, seen from above, winds round `centre`.
fn winding(points: &[Point3], centre: golf_spaces::Point2) -> i32 {
    let turned = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| {
            let (a, b) = (a.truncate() - centre, b.truncate() - centre);
            a.perp_dot(b).atan2(a.dot(b))
        })
        .sum::<f64>();
    (turned / core::f64::consts::TAU).round() as i32
}

/// The side of the bumpy patch's net.
const NET: usize = 16;
/// The bumpy patch's regions above the plane, counted on a 600 by 600 grid of the parameters.
const BUMPS: usize = 72;

/// The bumpy patch's control point `(i, j)`, from -1 to 1 each way, and whether it is raised.
fn bump(i: usize, j: usize) -> (golf_spaces::Point2, bool) {
    let at = |k: usize| -1. + 2. * k as f64 / (NET - 1) as f64;
    let up = i > 0 && j > 0 && i + 1 < NET && j + 1 < NET && (i + j).is_multiple_of(2);
    (golf_spaces::Point2::new(at(i), at(j)), up)
}

/// A cubic NURBS over [-1, 1]² on a 16 by 16 net, its inner control heights alternating ±0.1, its
/// domain, and the plane z = 0.003, which meets it in one small closed loop round each bump.
fn bumpy_patch() -> (Placed<Surface>, Domain, Placed<Surface>) {
    let mut knots = vec![0.; 4];
    knots.extend((1..NET - 3).map(|i| i as f64 / (NET - 3) as f64));
    knots.extend([1.; 4]);
    let knots = golf_core::nurbs::KnotVector::new(knots, 3, false).expect("valid");
    let corners = (0..NET)
        .flat_map(|i| {
            (0..NET).map(move |j| {
                let height = match bump(i, j).1 {
                    true => 0.1,
                    false => -0.1,
                };
                bump(i, j).0.extend(height)
            })
        })
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
        .expect("a net of control points");
    let (patch, patch_domain) = whole_patch(nurbs);
    let plane = placed(Surface::Plane(Plane), Isometry3::translation(0., 0., 0.003));
    (patch, patch_domain, plane)
}

#[test]
#[ignore = "since NURBS leaves are cut by the rule from their Bézier nets, the seeds miss one loop"]
fn a_plane_just_above_the_middle_of_a_bumpy_patch_meets_it_round_every_bump() {
    let (patch, _, plane) = bumpy_patch();
    let bounds = Aabb {
        min: Point3::splat(-1.),
        max: Point3::splat(1.),
    };
    // Seeded from a grid of points: each loop found is closed and goes round a bump of its own,
    // the raised control point it winds round.
    let found = surfaces(&patch, &plane, &bounds, TOLERANCE);
    let bumps = found
        .branches
        .iter()
        .map(|branch| {
            let Branch::Points {
                points,
                closed: true,
                ..
            } = branch
            else {
                panic!("an open branch: {branch:?}");
            };
            let middle = points.iter().fold(Point3::ZERO, |sum, p| sum + *p) / points.len() as f64;
            let (i, j) = (0..NET)
                .flat_map(|i| (0..NET).map(move |j| (i, j)))
                .filter(|&(i, j)| bump(i, j).1)
                .min_by(|a, b| {
                    let off = |(i, j): (usize, usize)| (bump(i, j).0 - middle.truncate()).length();
                    off(*a).total_cmp(&off(*b))
                })
                .expect("the net has raised points");
            let turns = winding(points, bump(i, j).0);
            assert_eq!(
                turns.abs(),
                1,
                "a loop round ({i}, {j}) winds {turns} times"
            );
            (i, j)
        })
        .collect::<Vec<_>>();
    let distinct = bumps.iter().collect::<std::collections::HashSet<_>>();
    assert_eq!(
        distinct.len(),
        bumps.len(),
        "two loops round one bump: {bumps:?}"
    );
    assert_eq!(bumps.len(), BUMPS);
}

#[test]
fn a_plane_just_above_the_middle_of_a_bumpy_patch_meets_its_face_round_every_bump() {
    let (patch, patch_domain, plane) = bumpy_patch();
    // As faces whose edges do not meet the other face, they meet in the same loops with no
    // points to start from, as each loop holds a point where the normals are parallel.
    let square = rectangle(
        golf_spaces::Point2::new(-2., -2.),
        golf_spaces::Point2::new(2., 2.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let meeting = face_face_given(
        face(patch.borrowed(), &patch_domain),
        face(plane.borrowed(), &square),
        Vec::new,
        &[],
        20. * TOLERANCE,
        TOLERANCE,
    )
    .expect("the loops are traced");
    let pieces = segments(meeting);
    assert_eq!(pieces.len(), BUMPS);
    assert!(pieces.iter().all(|s| s.closed && s.complete));
}

#[test]
fn a_precise_trim_stays_precise_beside_a_loose_edge() {
    const LOOSE: f64 = 1e-3;
    let (patch, _) = flat_patch();
    let domain = rectangle(Point2::new(0., 0.5), Point2::new(1., 1.));
    let plane = plane_through(
        Point3::new(0.5, 0.5, 0.),
        Vector3::new(0.001, 1., 0.).normalize(),
    );
    let square = rectangle(Point2::splat(-2.), Point2::splat(2.));
    let starts = [Point3::new(0., 0.5005, 0.), Point3::new(0.5, 0.5, 0.)];
    let precise = FaceGeometry {
        trim_precision: Some(std::sync::Arc::new(golf_core::geometry::TrimPrecision {
            coedges: vec![vec![TOLERANCE, TOLERANCE, LOOSE, TOLERANCE]],
        })),
        ..face_of(&patch, &domain)
    };
    let meeting = face_face_given(
        precise,
        face_of(&plane, &square),
        || starts.to_vec(),
        &[],
        20. * LOOSE,
        LOOSE,
    )
    .expect("the shallow crossing is traced");
    let pieces = segments(meeting);
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    assert!(pieces[0].complete);
    for end in pieces[0].ends() {
        assert!(
            end.y >= 0.5 - TOLERANCE,
            "end outside the precise trim: {end:?}"
        );
    }
}

#[test]
fn a_plane_inside_a_revolution_contact_keeps_the_complete_crossing() {
    const DEPTH: f64 = 1e-3;
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
        .expect("clamped quadratic");
    let profile = golf_core::nurbs::Spline::new(
        knots,
        vec![
            Point2::new(5. - 1. / 24., -1.),
            Point2::new(5. + 1. / 24., -0.5),
            Point2::new(5. - 1. / 24., 0.),
        ],
        None,
    )
    .expect("quadratic profile");
    let (curve, at) =
        golf_core::geometry::NurbsCurve::standardised(profile).expect("profile has length");
    let revolution = golf_core::geometry::Revolution::new(Curve::Nurbs(curve), at)
        .expect("profile is off the axis");
    let domain = rectangle(Point2::ZERO, Point2::new(1., revolution.profile().span()));
    let round = Placed::new(
        Surface::Revolution(Box::new(revolution)),
        golf_spaces::Rigid::IDENTITY,
    );
    let plane = plane_through(Point3::new(5. - DEPTH, 0., -0.5), Vector3::X);
    let square = rectangle(Point2::splat(-2.), Point2::splat(2.));
    let dz = (6. * DEPTH).sqrt();
    let starts = [-dz, dz].map(|z| Point3::new(5. - DEPTH, 0., -0.5 + z));
    let faces = [face_of(&round, &domain), face_of(&plane, &square)];
    for [a, b] in [faces.clone(), [faces[1].clone(), faces[0].clone()]] {
        let pieces = segments(
            face_face_given(a, b, || starts.to_vec(), &[], 10. * TOLERANCE, TOLERANCE)
                .expect("the inward plane cuts the revolution"),
        );
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        assert!(pieces[0].complete);
        assert!(!pieces[0].touching);
    }
}

#[test]
fn faces_whose_normals_are_never_parallel_meet_only_between_the_points_given() {
    // The unit square z = 0, as a NURBS, and the plane x = 0.5 over a square of its own: they meet
    // in the line from (0.5, 0, 0) to (0.5, 1, 0), where the patch's sides y = 0 and 1 cross the
    // plane.
    let (patch, patch_domain) = flat_patch();
    let upright = placed(
        Surface::Plane(Plane),
        Isometry3::from_parts(
            Vector3::new(0.5, 0., 0.),
            golf_spaces::real::rotation3(Vector3::Y, core::f64::consts::FRAC_PI_2),
        ),
    );
    let square = rectangle(
        golf_spaces::Point2::new(-2., -2.),
        golf_spaces::Point2::new(2., 2.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let ends = [Point3::new(0.5, 0., 0.), Point3::new(0.5, 1., 0.)];
    let meeting = face_face_given(
        face(patch.borrowed(), &patch_domain),
        face(upright.borrowed(), &square),
        || ends.to_vec(),
        &[],
        20. * TOLERANCE,
        TOLERANCE,
    )
    .expect("the line is traced");
    let pieces = segments(meeting);
    assert_eq!(pieces.len(), 1);
    let found = pieces[0].ends();
    let matched = |a: [Point3; 2], b: [Point3; 2]| {
        (a[0] - b[0]).length().max((a[1] - b[1]).length()) <= TOLERANCE
    };
    assert!(
        matched(found, ends) || matched(found, [ends[1], ends[0]]),
        "{found:?}"
    );
    assert!(!pieces[0].closed && pieces[0].complete);
}

#[test]
fn faces_meeting_along_a_known_stretch_give_no_piece_along_it() {
    // The unit square z = 0, as a NURBS and as a plane, and the plane y = 0 over a square of its
    // own: they meet along the square's side y = 0, which lies on the plane. The square's sides
    // x = 0 and 1 meet the plane at that side's ends.
    let (patch, patch_domain) = flat_patch();
    let flat = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let unit = rectangle(
        golf_spaces::Point2::new(0., 0.),
        golf_spaces::Point2::new(1., 1.),
    );
    let upright = placed(
        Surface::Plane(Plane),
        Isometry3::from_parts(
            Vector3::ZERO,
            golf_spaces::real::rotation3(Vector3::X, core::f64::consts::FRAC_PI_2),
        ),
    );
    let square = rectangle(
        golf_spaces::Point2::new(-2., -2.),
        golf_spaces::Point2::new(2., 2.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    // How near a point must be to the side to be on it, and to an edge to end there.
    let reach = 20. * TOLERANCE;
    let ends = [Point3::new(0., 0., 0.), Point3::new(1., 0., 0.)];
    let side = line(ends[0], ends[1]);
    let known = [Known {
        curve: side.borrowed(),
        range: (0., 1.),
        bounds: None,
        reach,
    }];
    for (surface, domain) in [(&patch, &patch_domain), (&flat, &unit)] {
        let meet = |known: &[Known<'_>]| {
            segments(
                face_face_given(
                    face(surface.borrowed(), domain),
                    face(upright.borrowed(), &square),
                    || ends.to_vec(),
                    known,
                    reach,
                    TOLERANCE,
                )
                .expect("the faces meet"),
            )
        };
        // Given nothing, the faces meet along the side, to within the reach of its ends.
        let found = meet(&[]);
        let length = found.iter().map(|s| s.curve.span()).sum::<f64>();
        assert!((length - 1.).abs() <= 2. * reach, "{length}");
        for s in &found {
            let middle = s.point(s.curve.span() / 2.);
            assert!(middle.y.abs().max(middle.z.abs()) <= reach, "{middle:?}");
        }
        // Given the side, they meet nowhere else.
        assert!(meet(&known).is_empty());
    }
}

#[test]
fn a_known_stretch_ending_a_little_short_of_where_a_surface_ends_gives_no_piece_past_it() {
    // The slope z = y over x in [-1, 3e-6], as a NURBS, and the plane z = 0, which cross along
    // y = 0, known from x = -1 to the origin: past the stretch's end the surfaces meet only for the
    // slope's last 3 µm, which is no piece.
    let corners = [(-1., -1.), (-1., 1.), (3e-6, -1.), (3e-6, 1.)]
        .map(|(x, y)| Point3::new(x, y, y))
        .to_vec();
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid");
    let (slope, slope_domain) = whole_patch(
        golf_core::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
            .expect("four corners"),
    );
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let square = rectangle(
        golf_spaces::Point2::new(-2., -2.),
        golf_spaces::Point2::new(2., 2.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let reach = 20. * TOLERANCE;
    let side = line(Point3::new(-1., 0., 0.), Point3::new(0., 0., 0.));
    let known = [Known {
        curve: side.borrowed(),
        range: (0., 1.),
        bounds: None,
        reach,
    }];
    let found = segments(
        face_face_given(
            face(slope.borrowed(), &slope_domain),
            face(plane.borrowed(), &square),
            || vec![Point3::new(0., 0., 0.)],
            &known,
            reach,
            TOLERANCE,
        )
        .expect("the faces meet"),
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_branch_to_a_known_stretch_where_the_surfaces_touch_and_one_ends_ends_on_it() {
    // The saddle z = x y over [-1, 1] × [0, 1.37], as a NURBS, and the plane z = 0 tangent to it at
    // the origin meet in its side y = 0 and the line x = 0, which cross there. Given that side,
    // the line x = 0 is one piece from where the side y = 1.37 crosses the plane to the origin,
    // though the surfaces' normals are parallel there and the saddle ends.
    let corners = [(-1., 0.), (-1., 1.37), (1., 0.), (1., 1.37)]
        .map(|(x, y)| Point3::new(x, y, x * y))
        .to_vec();
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid");
    let (saddle, saddle_domain) = whole_patch(
        golf_core::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
            .expect("four corners"),
    );
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let square = rectangle(
        golf_spaces::Point2::new(-2., -2.),
        golf_spaces::Point2::new(2., 2.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let reach = 20. * TOLERANCE;
    let side = line(Point3::new(-1., 0., 0.), Point3::new(1., 0., 0.));
    let known = [Known {
        curve: side.borrowed(),
        range: (0., 2.),
        bounds: None,
        reach,
    }];
    let start = Point3::new(0., 1.37, 0.);
    let found = segments(
        face_face_given(
            face(saddle.borrowed(), &saddle_domain),
            face(plane.borrowed(), &square),
            || vec![start],
            &known,
            reach,
            TOLERANCE,
        )
        .expect("the faces meet"),
    );
    assert_eq!(found.len(), 1, "{found:?}");
    let [from, to] = found[0].ends();
    let (end, crossing) = match from.length() < to.length() {
        true => (to, from),
        false => (from, to),
    };
    assert!((end - start).length() <= reach, "{end:?}");
    assert!(crossing.length() <= TOLERANCE, "{crossing:?}");
    let middle = found[0].point(found[0].curve.span() / 2.);
    assert!(
        middle.x.abs().max(middle.z.abs()) <= TOLERANCE,
        "{middle:?}"
    );
}

#[test]
fn a_branch_marched_along_a_face_s_edge_to_a_known_stretch_where_the_surfaces_touch_ends_on_it() {
    // As above, but the plane's face ends a micron past the line x = 0, so that the piece runs
    // along the face's edge and is marched from where the faces come near rather than walked from
    // the points.
    let corners = [(-1., 0.), (-1., 1.37), (1., 0.), (1., 1.37)]
        .map(|(x, y)| Point3::new(x, y, x * y))
        .to_vec();
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid");
    let (saddle, saddle_domain) = whole_patch(
        golf_core::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
            .expect("four corners"),
    );
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let square = rectangle(
        golf_spaces::Point2::new(-2., -2.),
        golf_spaces::Point2::new(1e-6, 2.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let reach = 20. * TOLERANCE;
    let side = line(Point3::new(-1., 0., 0.), Point3::new(1., 0., 0.));
    let known = [Known {
        curve: side.borrowed(),
        range: (0., 2.),
        bounds: None,
        reach,
    }];
    let start = Point3::new(0., 1.37, 0.);
    let found = segments(
        face_face_given(
            face(saddle.borrowed(), &saddle_domain),
            face(plane.borrowed(), &square),
            || vec![start],
            &known,
            reach,
            TOLERANCE,
        )
        .expect("the faces meet"),
    );
    // Marched pieces may run along the known side too; the one across it is along x = 0.
    let across = found
        .iter()
        .filter(|s| s.point(s.curve.span() / 2.).x.abs() <= TOLERANCE)
        .collect::<Vec<_>>();
    assert_eq!(across.len(), 1, "{found:?}");
    let [from, to] = across[0].ends();
    let (end, crossing) = match from.length() < to.length() {
        true => (to, from),
        false => (from, to),
    };
    assert!((end - start).length() <= reach, "{end:?}");
    assert!(crossing.length() <= TOLERANCE, "{crossing:?}");
    let middle = across[0].point(across[0].curve.span() / 2.);
    assert!(
        middle.x.abs().max(middle.z.abs()) <= TOLERANCE,
        "{middle:?}"
    );
}

/// The saddle `z = x y` over `[-1, 1] × [0, 1.37]`, the plane `z = 0` over `[-2, right] × [-2, 2]`,
/// and the pieces they meet in from `(0, 1.37, 0)`, given the saddle's side `y = 0` from `x = -1`
/// to `x = 0` as known: the side ends where the line `x = 0` crosses it.
fn saddle_to_a_known_side_ending_at_the_crossing(right: f64) -> Vec<Segment> {
    let corners = [(-1., 0.), (-1., 1.37), (1., 0.), (1., 1.37)]
        .map(|(x, y)| Point3::new(x, y, x * y))
        .to_vec();
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid");
    let (saddle, saddle_domain) = whole_patch(
        golf_core::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
            .expect("four corners"),
    );
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let square = rectangle(
        golf_spaces::Point2::new(-2., -2.),
        golf_spaces::Point2::new(right, 2.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let reach = 20. * TOLERANCE;
    let side = line(Point3::new(-1., 0., 0.), Point3::new(0., 0., 0.));
    let known = [Known {
        curve: side.borrowed(),
        range: (0., 1.),
        bounds: None,
        reach,
    }];
    segments(
        face_face_given(
            face(saddle.borrowed(), &saddle_domain),
            face(plane.borrowed(), &square),
            || vec![Point3::new(0., 1.37, 0.)],
            &known,
            reach,
            TOLERANCE,
        )
        .expect("the faces meet"),
    )
}

/// The pieces of `found` along the line `x = 0`, each checked to run from within the reach of
/// `(0, 1.37, 0)` to within the tolerance of the origin.
fn along_x_zero(found: &[Segment]) -> Vec<&Segment> {
    let across = found
        .iter()
        .filter(|s| s.point(s.curve.span() / 2.).x.abs() <= TOLERANCE)
        .collect::<Vec<_>>();
    for piece in &across {
        let [from, to] = piece.ends();
        let (end, crossing) = match from.length() < to.length() {
            true => (to, from),
            false => (from, to),
        };
        assert!(
            (end - Point3::new(0., 1.37, 0.)).length() <= 20. * TOLERANCE,
            "{end:?}"
        );
        assert!(crossing.length() <= TOLERANCE, "{crossing:?}");
        assert!(piece.complete, "{piece:?}");
    }
    across
}

#[test]
fn a_branch_to_where_a_known_stretch_ends_with_the_surfaces_touching_ends_there() {
    // As above, with the known side ending at the origin, where the normals are parallel: no sign
    // change of their turn shows the crossing, but the side's end does.
    let found = saddle_to_a_known_side_ending_at_the_crossing(2.);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(along_x_zero(&found).len(), 1, "{found:?}");
}

#[test]
fn a_marched_branch_to_where_a_known_stretch_ends_with_the_surfaces_touching_ends_there() {
    // With the plane's face ending a micron past x = 0 the pieces are marched from where the faces
    // come near.
    let found = saddle_to_a_known_side_ending_at_the_crossing(1e-6);
    assert_eq!(along_x_zero(&found).len(), 1, "{found:?}");
}

/// How far a curve found in closed form through placed surfaces may be from its own closed form.
const CLOSED_FORM: f64 = 1e-12;

/// The one branch of `found`, where the surfaces cross.
fn one(found: &golf_core::intersect::SurfaceIntersection) -> &Branch {
    assert!(!found.coincident && !found.touching, "{found:?}");
    assert_eq!(found.branches.len(), 1, "{found:?}");
    &found.branches[0]
}

/// Checks that `branch` is the line through `through` along `along`.
fn is_line(branch: &Branch, through: Point3, along: Vector3) {
    let Branch::Line { origin, direction } = branch else {
        panic!("{branch:?} is not a line");
    };
    assert!(direction.cross(along).length() <= CLOSED_FORM, "{branch:?}");
    assert!(
        (origin - through).cross(along).length() <= CLOSED_FORM,
        "{branch:?}"
    );
}

/// The two branches of `found`, both circles, lowest along `axis` first.
fn by_height(found: &golf_core::intersect::SurfaceIntersection, axis: Vector3) -> [&Branch; 2] {
    let height = |b: &Branch| match b {
        Branch::Circle { centre, .. } => centre.dot(axis),
        _ => panic!("{b:?} is not a circle"),
    };
    let [a, b] = found.branches.as_slice() else {
        panic!("{found:?} has not two branches");
    };
    match height(a) <= height(b) {
        true => [a, b],
        false => [b, a],
    }
}

/// Checks that `branch` is the circle of `radius` about `centre` across `normal`.
fn is_circle(branch: &Branch, centre: Point3, normal: Vector3, radius: f64) {
    let Branch::Circle {
        centre: c,
        normal: n,
        radius: r,
    } = branch
    else {
        panic!("{branch:?} is not a circle");
    };
    assert!((c - centre).length() <= CLOSED_FORM, "{branch:?}");
    assert!(n.cross(normal).length() <= CLOSED_FORM, "{branch:?}");
    assert!((r - radius).abs() <= CLOSED_FORM, "{branch:?}");
}

/// A placed surface about the z axis turned by `turn` radians about y.
fn turned(surface: Surface, turn: f64) -> Placed<Surface> {
    placed(surface, Isometry3::rotation(Vector3::Y * turn))
}

#[test]
fn planes_meet_cylinders_in_lines_ellipses_and_circles() {
    let cylinder = || Surface::Cylinder(Cylinder::new(1.).expect("the radius is positive"));
    // Along the plane z = 0.6, a cylinder about x is cut in two lines 0.8 either side.
    let along_x = turned(cylinder(), core::f64::consts::FRAC_PI_2);
    let found = surfaces(
        &placed(Surface::Plane(Plane), Isometry3::translation(0., 0., 0.6)),
        &along_x,
        &around(),
        TOLERANCE,
    );
    assert_eq!(found.branches.len(), 2, "{found:?}");
    for (branch, y) in found.branches.iter().zip([0.8, -0.8]) {
        is_line(branch, Point3::new(0., y, 0.6), Vector3::X);
    }
    // Tilted by half a radian, the plane through the origin cuts a cylinder about z in an ellipse.
    let tilted = turned(Surface::Plane(Plane), 0.5);
    let found = surfaces(
        &tilted,
        &placed(cylinder(), Isometry3::IDENTITY),
        &around(),
        TOLERANCE,
    );
    let Branch::Ellipse { centre, radii, .. } = one(&found) else {
        panic!("{found:?} is not an ellipse");
    };
    assert!(centre.length() <= CLOSED_FORM);
    assert!(
        (radii.0 - 1. / 0.5f64.cos()).abs() <= CLOSED_FORM && (radii.1 - 1.).abs() <= CLOSED_FORM
    );
    // Across the axis, a circle.
    let found = surfaces(
        &placed(Surface::Plane(Plane), Isometry3::translation(0., 0., 3.)),
        &placed(cylinder(), Isometry3::IDENTITY),
        &around(),
        TOLERANCE,
    );
    is_circle(one(&found), Point3::new(0., 0., 3.), Vector3::Z, 1.);
}

#[test]
fn an_axis_counts_as_along_a_plane_by_the_sine_of_its_angle_to_it() {
    // The plane x = 0.5, and a unit cylinder about z turned about y: by 1e-13, below the sine
    // that counts as parallel, it is cut in lines; by 1e-11, in an ellipse.
    let wall = turned(Surface::Plane(Plane), core::f64::consts::FRAC_PI_2);
    let wall = wall
        .moved(
            golf_spaces::Rigid::new(Isometry3::translation(0.5, 0., 0.)).expect("finite placement"),
        )
        .expect("finite move");
    let cylinder = |turn: f64| {
        turned(
            Surface::Cylinder(Cylinder::new(1.).expect("the radius is positive")),
            turn,
        )
    };
    let lines = surfaces(&wall, &cylinder(1e-13), &around(), TOLERANCE);
    assert_eq!(lines.branches.len(), 2, "{lines:?}");
    assert!(
        lines
            .branches
            .iter()
            .all(|b| matches!(b, Branch::Line { .. }))
    );
    let ellipse = surfaces(&wall, &cylinder(1e-11), &around(), TOLERANCE);
    assert!(matches!(one(&ellipse), Branch::Ellipse { .. }));
}

#[test]
fn planes_across_the_axes_of_cones_and_tori_meet_them_in_circles() {
    // A cone of radius 1 at z = 0 widening by one a unit up, cut at z = 2: radius 3.
    let cone = placed(
        Surface::Cone(
            golf_core::geometry::Cone::new(1., core::f64::consts::FRAC_PI_4)
                .expect("the cone is valid"),
        ),
        Isometry3::IDENTITY,
    );
    let at = |z: f64| placed(Surface::Plane(Plane), Isometry3::translation(0., 0., z));
    let found = surfaces(&at(2.), &cone, &around(), TOLERANCE);
    is_circle(one(&found), Point3::new(0., 0., 2.), Vector3::Z, 3.);
    // A torus of radii 5 and 1 cut at z = 0.6: circles 0.8 inside and outside its middle.
    let torus = placed(
        Surface::Torus(Torus::new(5., 1.).expect("the radii are valid")),
        Isometry3::IDENTITY,
    );
    let found = surfaces(&at(0.6), &torus, &around(), TOLERANCE);
    assert_eq!(found.branches.len(), 2, "{found:?}");
    for (branch, radius) in found.branches.iter().zip([4.2, 5.8]) {
        is_circle(branch, Point3::new(0., 0., 0.6), Vector3::Z, radius);
    }
}

#[test]
fn planes_through_a_cone_s_apex_meet_it_in_the_lines_along_its_side() {
    // A cone of radius 1 at z = 0 widening by one a unit up: its apex is at z = -1.
    let cone = placed(
        Surface::Cone(
            golf_core::geometry::Cone::new(1., core::f64::consts::FRAC_PI_4)
                .expect("the cone is valid"),
        ),
        Isometry3::IDENTITY,
    );
    let apex = Point3::new(0., 0., -1.);
    // Whether the branch is a line through the apex along `along`, either way.
    let is_line = |branch: &Branch, along: Vector3| {
        let Branch::Line { origin, direction } = *branch else {
            return false;
        };
        (origin - apex).length() <= ROUNDING
            && direction.cross(along.normalize()).length() <= ROUNDING
    };
    // Through the axis: the two lines up its sides in the plane.
    let halving = placed(
        Surface::Plane(Plane),
        golf_core::geometry::isometry_from_axes(apex, Vector3::Y, Vector3::Z)
            .expect("independent axes"),
    );
    let found = surfaces(&halving, &cone, &around(), TOLERANCE);
    assert!(!found.touching, "{found:?}");
    assert_eq!(found.branches.len(), 2, "{found:?}");
    for along in [Vector3::new(1., 0., 1.), Vector3::new(-1., 0., 1.)] {
        assert!(
            found.branches.iter().any(|b| is_line(b, along)),
            "no line along {along:?}: {found:?}"
        );
    }
    // Leaning on its side along x = z + 1: that line alone, where the plane only touches it.
    let touching = surfaces(
        &plane_through(apex, Vector3::new(1., 0., -1.).normalize()),
        &cone,
        &around(),
        TOLERANCE,
    );
    assert!(touching.touching, "{touching:?}");
    assert_eq!(touching.branches.len(), 1, "{touching:?}");
    assert!(
        is_line(&touching.branches[0], Vector3::new(1., 0., 1.)),
        "{touching:?}"
    );
    // Leaning less steeply than its side: only the apex.
    let apart = surfaces(
        &plane_through(apex, Vector3::new(1., 0., -2.).normalize()),
        &cone,
        &around(),
        TOLERANCE,
    );
    assert_eq!(apart.branches.len(), 0, "{apart:?}");
}

/// Checks that `found` is two hyperbola branches, one either side of the apex, whose points on
/// both sides of their vertices are on `plane` (through `at` with unit `normal`) and on the cone
/// about the z axis with its apex at z = -1, widening by one a unit up.
fn is_hyperbola_on_the_cone(
    found: &golf_core::intersect::SurfaceIntersection,
    at: Point3,
    normal: Vector3,
) {
    assert!(!found.coincident && !found.touching, "{found:?}");
    assert_eq!(found.branches.len(), 2, "{found:?}");
    let mut below = 0;
    for branch in &found.branches {
        assert!(
            matches!(branch, Branch::Hyperbola { .. }),
            "{branch:?} is not a hyperbola"
        );
        for s in [-1.5, -0.4, 0., 0.3, 1.2] {
            let p = branch.point(s);
            assert!(
                (p - at).dot(normal).abs() <= CLOSED_FORM,
                "{p:?} off the plane"
            );
            let off = p.x.hypot(p.y) - (p.z + 1.).abs();
            assert!(off.abs() <= CLOSED_FORM, "{p:?} is {off} off the cone");
        }
        below += usize::from(branch.point(0.).z < -1.);
    }
    assert_eq!(below, 1, "{found:?}");
}

#[test]
fn planes_steeper_than_a_cone_s_side_and_off_its_apex_meet_it_in_hyperbolas() {
    // A cone of radius 1 at z = 0 widening by one a unit up: its apex is at z = -1.
    let cone = placed(
        Surface::Cone(
            golf_core::geometry::Cone::new(1., core::f64::consts::FRAC_PI_4)
                .expect("the cone is valid"),
        ),
        Isometry3::IDENTITY,
    );
    // Along the axis, half a unit from it: `y² = (z + 1)² - 0.25` in x = 0.5, both branches with
    // their vertices half a unit from the apex.
    let at = Point3::new(0.5, 0., 0.);
    let found = surfaces(&plane_through(at, Vector3::X), &cone, &around(), TOLERANCE);
    is_hyperbola_on_the_cone(&found, at, Vector3::X);
    for branch in &found.branches {
        let Branch::Hyperbola {
            centre,
            major,
            radii,
            ..
        } = *branch
        else {
            unreachable!("checked above");
        };
        assert!(
            (centre - Point3::new(0.5, 0., -1.)).length() <= CLOSED_FORM,
            "{branch:?}"
        );
        assert!(
            major.cross(Vector3::Z).length() <= CLOSED_FORM,
            "{branch:?}"
        );
        assert!((radii.0 - 0.5).abs() <= CLOSED_FORM, "{branch:?}");
        assert!((radii.1 - 0.5).abs() <= CLOSED_FORM, "{branch:?}");
    }
    // Leaning, but more steeply than its side.
    let (at, normal) = (
        Point3::new(0.2, 0., 0.3),
        Vector3::new(1., 0., -0.5).normalize(),
    );
    let found = surfaces(&plane_through(at, normal), &cone, &around(), TOLERANCE);
    is_hyperbola_on_the_cone(&found, at, normal);
}

#[test]
fn cones_with_parallel_axes_and_one_slope_meet_where_the_plane_halving_their_apexes_does() {
    let cone = |x: f64, turned: bool| {
        // Turned over about x, with its origin moved so that its apex stays at z = -1.
        let isometry = match turned {
            false => Isometry3::translation(x, 0., 0.),
            true => Isometry3::from_parts(
                Point3::new(x, 0., -2.),
                golf_spaces::Rotation3::from_axis_angle(Vector3::X, PI),
            ),
        };
        placed(
            Surface::Cone(
                golf_core::geometry::Cone::new(1., core::f64::consts::FRAC_PI_4)
                    .expect("the cone is valid"),
            ),
            isometry,
        )
    };
    // Apexes 0.01 apart across the axis: x = 0.005, near the apex, where the cones are within a
    // thousandth of a radian of tangent at the rim.
    for turned in [false, true] {
        let found = surfaces(&cone(0., false), &cone(0.01, turned), &around(), TOLERANCE);
        is_hyperbola_on_the_cone(&found, Point3::new(0.005, 0., 0.), Vector3::X);
    }
}

#[test]
fn spheres_and_cylinders_meet_in_their_closed_forms() {
    let sphere = |radius: f64, x: f64| {
        placed(
            Surface::Sphere(Sphere::new(radius).expect("the radius is positive")),
            Isometry3::translation(x, 0., 0.),
        )
    };
    // Spheres of radius 2 with centres 2 apart: a circle of radius √3 half way.
    let found = surfaces(&sphere(2., 0.), &sphere(2., 2.), &around(), TOLERANCE);
    is_circle(
        one(&found),
        Point3::new(1., 0., 0.),
        Vector3::X,
        3f64.sqrt(),
    );
    // Unit cylinders about z with axes 1.2 apart: lines 0.8 either side of half way.
    let found = surfaces(
        &cylinder_at(1., 0.),
        &cylinder_at(1., 1.2),
        &around(),
        TOLERANCE,
    );
    assert_eq!(found.branches.len(), 2, "{found:?}");
    for (branch, y) in found.branches.iter().zip([0.8, -0.8]) {
        is_line(branch, Point3::new(0.6, y, 0.), Vector3::Z);
    }
    // A sphere of radius √2 on a unit cylinder's axis: circles a unit either side.
    let found = surfaces(
        &cylinder_at(1., 0.),
        &sphere(2f64.sqrt(), 0.),
        &around(),
        TOLERANCE,
    );
    assert_eq!(found.branches.len(), 2, "{found:?}");
    for (branch, z) in found.branches.iter().zip([-1., 1.]) {
        is_circle(branch, Point3::new(0., 0., z), Vector3::Z, 1.);
    }
}

#[test]
fn surfaces_of_one_closed_form_are_coincident() {
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let sphere = placed(
        Surface::Sphere(Sphere::new(2.).expect("the radius is positive")),
        Isometry3::IDENTITY,
    );
    for (a, b) in [
        (plane.clone(), plane),
        (sphere.clone(), sphere),
        (cylinder_at(1., 0.), cylinder_at(1., 0.)),
    ] {
        let found = surfaces(&a, &b, &around(), TOLERANCE);
        assert!(found.coincident, "{found:?}");
        assert_eq!(found.branches.len(), 0);
    }
}

/// A turn that moves no corner of `around()`, at most 10√3 from the origin, more than 1.8e-8,
/// inside the tolerance.
const SMALL_TURN: f64 = 1e-9;

/// A turn that moves the corners of `around()` up to 1.7e-5, past the tolerance.
const LARGE_TURN: f64 = 1e-6;

/// A turn by `angle` about an axis through the origin along none of x, y or z.
fn turn(angle: f64) -> Isometry3 {
    Isometry3::rotation(Vector3::new(1., 2., 3.).normalize() * angle)
}

fn turned_by(surface: &Placed<Surface>, angle: f64) -> Placed<Surface> {
    placed(
        surface.as_geometry().clone(),
        turn(angle) * *surface.isometry.raw(),
    )
}

#[test]
fn planes_and_cylinders_turned_within_the_tolerance_over_the_box_are_one_surface() {
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    // Half a turn about x reverses the normal and the axis, and leaves the surfaces where they are.
    let reversed = |s: &Placed<Surface>| {
        placed(
            s.as_geometry().clone(),
            Isometry3::rotation(Vector3::X * core::f64::consts::PI) * *s.isometry.raw(),
        )
    };
    for a in [plane, cylinder_at(1., 0.)] {
        for b in [a.clone(), reversed(&a)] {
            let found = surfaces(&a, &turned_by(&b, SMALL_TURN), &around(), TOLERANCE);
            assert!(found.coincident, "{found:?}");
            assert_eq!(found.branches.len(), 0);
        }
    }
}

#[test]
fn planes_and_cylinders_turned_past_the_tolerance_over_the_box_cross() {
    // The planes cross in a line, and the cylinders, whose axes meet at the origin, in two ellipses.
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    for (a, branches) in [(plane, 1), (cylinder_at(1., 0.), 2)] {
        let found = surfaces(&a, &turned_by(&a, LARGE_TURN), &around(), TOLERANCE);
        assert!(!found.coincident, "{found:?}");
        assert_eq!(found.branches.len(), branches, "{found:?}");
    }
}

#[test]
fn a_patch_of_a_cylinder_far_from_its_axis_turned_within_the_tolerance_over_it_is_one_surface() {
    // A cylinder of radius 1000 turned by 1e-8 about y through (1000, 0, 0): its axis moves
    // 1e-5, but over the unit box round that point its side moves at most 5e-9.
    let a = cylinder_at(1000., 0.);
    let about = Vector3::new(1000., 0., 0.);
    let turn = Isometry3::translation(about.x, about.y, about.z)
        * Isometry3::rotation(Vector3::Y * 1e-8)
        * Isometry3::translation(-about.x, -about.y, -about.z);
    let b = placed(a.as_geometry().clone(), turn * *a.isometry.raw());
    let bounds = Aabb {
        min: Point3::new(999.5, -0.5, -0.5),
        max: Point3::new(1000.5, 0.5, 0.5),
    };
    let found = surfaces(&a, &b, &bounds, TOLERANCE);
    assert!(found.coincident, "{found:?}");
    assert_eq!(found.branches.len(), 0);
}

#[test]
fn cones_and_tori_turned_within_the_tolerance_are_one_surface_and_past_it_are_not() {
    // A turn of 1e-5 moves no point of either part, within 6 of the origin, more than 6e-5: inside
    // a tolerance of 1e-3 and past the usual one.
    const LOOSE: f64 = 1e-3;
    let cone = golf_ops::cone(2., 1., 3.).expect("the cone is valid").0;
    let torus = golf_ops::torus(5., 1.).expect("the torus is valid").0;
    for (part, kind) in [
        (
            &cone,
            (|s: &Surface| matches!(s, Surface::Cone(_))) as fn(&Surface) -> bool,
        ),
        (&torus, |s: &Surface| matches!(s, Surface::Torus(_))),
    ] {
        let side = faces(part, kind)[0];
        let mut turned = part.fork().expect("the comparison branch forks").0;
        let (_, changes) = turned
            .edit(|op| op.move_by(&turn(1e-5)))
            .expect("rigid fixture movement");
        let turned_side = changes
            .face(side)
            .expect("the side maps")
            .expect("the side survives");
        assert!(matches!(
            meet_by(part, side, &turned, turned_side, |ga, gb| face_face(
                ga, gb, LOOSE
            )),
            Meeting::Coincident
        ));
        assert!(matches!(
            meet(part, side, &turned, turned_side),
            Meeting::Segments(_)
        ));
    }
}

#[test]
fn a_whole_circle_cut_once_away_from_its_start_is_one_closed_piece() {
    // A plane across a cylinder of radius 7.9375 at half its height, given the point where a seam
    // half way round from the circle's start would cross it. The piece from that point round to
    // it again is the whole circle, though its parameters' span rounds a little short of the
    // period.
    const RADIUS: f64 = 7.9375;
    let cylinder = golf_ops::cylinder(RADIUS, 10.)
        .expect("the cylinder is valid")
        .0;
    let plane = place_part(
        golf_ops::cuboid(20., 20., 10.).expect("the box is valid").0,
        &Isometry3::translation(-10., -10., 5.),
    );
    let side = faces(&cylinder, |s| matches!(s, Surface::Cylinder(_)))[0];
    let seam = Point3::new(-RADIUS, 0., 5.);
    let pieces = segments(meet_by(
        &cylinder,
        side,
        &plane,
        face(&plane, BOX_BOTTOM),
        |ga, gb| face_face_given(ga, gb, || vec![seam], &[], 20. * TOLERANCE, TOLERANCE),
    ));
    assert_eq!(pieces.len(), 1);
    assert!(pieces[0].closed);
}

#[test]
fn a_plane_along_a_thin_tube_meets_it_in_closed_loops_at_a_loose_tolerance() {
    // A torus whose tube is 0.127 in radius, so that a step of ten tolerances turns the loops
    // where the plane x = 7.5 meets it, about y = ±5.1, by more than the most a step may.
    const LOOSE: f64 = 1e-3;
    let torus = placed(
        Surface::Torus(Torus::new(9.095, 0.127).expect("the radii are valid")),
        Isometry3::IDENTITY,
    );
    let plane = placed(
        Surface::Plane(Plane),
        Isometry3::from_parts(
            Vector3::new(7.5, 0., 0.),
            golf_spaces::real::rotation3(Vector3::Y, core::f64::consts::FRAC_PI_2),
        ),
    );
    let bounds = Aabb {
        min: Point3::new(7., -10., -1.),
        max: Point3::new(8., 10., 1.),
    };
    let found = surfaces(&torus, &plane, &bounds, LOOSE);
    assert_eq!(found.branches.len(), 2, "{found:?}");
    assert!(found.branches.iter().all(Branch::closed), "{found:?}");
}

#[test]
fn a_marched_piece_ends_on_its_faces_edge_however_far_its_chords_sag() {
    // A cylinder through a cone's side and out through its top: the marched curve's chords sag
    // further from the cone than the tolerance where it crosses the rim at z = 6.
    let (cone, _) = golf_ops::cone(4., 1., 6.).expect("the cone is valid");
    let tool = moved(
        golf_ops::cylinder(1.5, 10.)
            .expect("the cylinder is valid")
            .0,
        2.,
        0.,
        -1.,
    );
    let side = faces(&cone, |s| matches!(s, Surface::Cone(_)))[0];
    let round = faces(&tool, |s| matches!(s, Surface::Cylinder(_)))[0];
    let found = segments(meet(&cone, side, &tool, round));
    // One piece across the side from the rim and back to it: each end is where the branch's chord
    // crosses the rim, corrected onto both surfaces, so within the ten tolerances points are merged
    // within, not where the branch leaves its box.
    assert_eq!(found.len(), 1);
    let reach = 10. * TOLERANCE;
    for s in &found {
        for end in s.ends() {
            assert!((end.z - 6.).abs() <= reach, "{:?}", s.ends());
        }
        assert!(off(s, &cone, side) <= TOLERANCE);
        assert!(off(s, &tool, round) <= TOLERANCE);
    }
}

/// How far a central difference over a step of 1e-6 may be from a tangent, by the step and rounding.
const DIFFERENCED: f64 = 1e-8;

#[test]
fn a_branch_s_points_tangents_and_closed_form_agree() {
    use golf_core::geometry::meet::Track;
    let branches = [
        Branch::Line {
            origin: Point3::new(1., -2., 0.5),
            direction: Vector3::new(1., 2., -2.) / 3.,
        },
        Branch::Circle {
            centre: Point3::new(0., 1., 2.),
            normal: Vector3::new(0., 0.6, 0.8),
            radius: 1.5,
        },
        Branch::Ellipse {
            centre: Point3::new(3., 0., -1.),
            major: Vector3::X,
            normal: Vector3::Z,
            radii: (4., 1.),
            start: 0.7,
        },
    ];
    let h = 1e-6;
    for branch in &branches {
        let (s, isometry) = branch
            .sinusoid()
            .expect("a line, circle or ellipse has one");
        for t in [-1.3, 0., 0.4, 2.9] {
            let closed = isometry * s.point(golf_core::geometry::Umm(t));
            assert!(
                closed.distance(branch.point(t)) <= ROUNDING,
                "{branch:?} at {t}"
            );
            let differenced = (branch.point(t + h) - branch.point(t - h)) / (2. * h);
            assert!(
                (branch.along(t) - differenced).length() <= DIFFERENCED,
                "{branch:?} at {t}"
            );
        }
    }
    // A marched branch is straight between its points, its corners its breaks.
    let points = Branch::points(
        vec![
            Point3::ZERO,
            Point3::new(1., 0., 0.),
            Point3::new(1., 2., 0.),
        ],
        false,
        Vec::new(),
    );
    assert!(points.sinusoid().is_none() && points.straight_between_breaks());
    assert_eq!(points.breaks(0., 3.), vec![1.]);
    assert_eq!(points.along(2.), Vector3::Y);
}

#[test]
fn a_marched_loop_is_fitted_with_no_more_spans_than_its_shape_needs() {
    // A rod of radius 1 through a ball of radius 6, its axis 4 from the ball's centre: two loops,
    // each marched, about 7.5 long and smooth.
    let ball = golf_ops::sphere(6.).expect("the ball is valid").0;
    let rod = moved(
        golf_ops::cylinder(1., 20.).expect("the rod is valid").0,
        4.,
        0.,
        -10.,
    );
    let sphere = faces(&ball, |s| matches!(s, Surface::Sphere(_)))[0];
    let side = faces(&rod, |s| matches!(s, Surface::Cylinder(_)))[0];
    let found = segments(meet(&ball, sphere, &rod, side));
    assert_eq!(found.len(), 2);
    for s in &found {
        let golf_core::geometry::Curve::Nurbs(curve) = &s.curve else {
            panic!("a marched loop is fitted as a NURBS");
        };
        let spans = curve.spline().knots().spans().count();
        assert_eq!(spans, 256);
        assert!(s.complete);
        assert!(off(s, &ball, sphere) <= TOLERANCE);
        assert!(off(s, &rod, side) <= TOLERANCE);
        // Each pcurve, fitted with the curve, raised onto its surface follows the curve at its own
        // `u`, between the points they were fitted through as well as at them.
        for (pcurve, part, face) in [(&s.pcurves[0], &ball, sphere), (&s.pcurves[1], &rod, side)] {
            let surface = part
                .face(face)
                .expect("the face exists")
                .surface()
                .expect("the face has a frame");
            let span = s.curve.span();
            let furthest = (0..=4000)
                .map(|k| {
                    let u = golf_core::geometry::Umm(span * k as f64 / 4000.);
                    let uv = pcurve.point(u);
                    let raised = surface.isometry * surface.geometry.point(uv);
                    raised.distance(s.isometry * s.curve.point(u))
                })
                .fold(0., f64::max);
            assert!(furthest <= TOLERANCE, "{furthest}");
        }
    }
}

/// A profile with `corners`, in a frame's x and y, swept along the spline through `points`, ending
/// along `ends` where given, by a frame whose x is `x` all along, which must be across the path.
fn swept(
    points: &[Point3],
    ends: [Option<Vector3>; 2],
    x: Vector3,
    corners: &[golf_spaces::Point2],
) -> Part {
    let parameters = core::iter::once(0.)
        .chain(points.windows(2).scan(0., |at, w| {
            *at += (w[1] - w[0]).length();
            Some(*at)
        }))
        .collect::<Vec<_>>();
    let conditions = points.len() + ends.iter().flatten().count();
    let spline =
        golf_core::nurbs::Spline::interpolate(&parameters, points, (conditions - 1).min(3), ends)
            .expect("a spline");
    let path = golf_core::geometry::NurbsCurve::new(spline).expect("a path");
    let span = path.span();
    let samples = (0..=16)
        .map(|i| (Umm(span * i as f64 / 16.), x))
        .collect::<Vec<_>>();
    let frame = golf_core::geometry::HermiteFrame::new(
        Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
        &samples,
    )
    .expect("a frame");
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.polygon(corners);
    let profile = golf_sketch::regions(&golf_sketch::wires(&sketch, TOLERANCE).expect("a polygon"))
        .pop()
        .expect("one profile");
    golf_ops::sweep_framed(
        &profile,
        std::sync::Arc::new(golf_core::geometry::SweepFrame::interpolated(frame)),
        [Umm(0.), Umm(span)],
        &Default::default(),
    )
    .expect("a sweep")
    .0
}

fn is_sweep(s: &Surface) -> bool {
    matches!(s, Surface::Sweep(_))
}

#[test]
fn a_meeting_along_a_sweeps_edge_ends_with_the_sweep_and_gives_nothing_off_the_other_face() {
    // A blade standing on the plane z = 0: its walls are sweeps, which end at its foot.
    let p = golf_spaces::Point2::new;
    let blade = swept(
        &[
            Point3::ZERO,
            Point3::new(3., 1., 0.),
            Point3::new(6., 0., 0.),
        ],
        [None, None],
        Vector3::Z,
        &[p(0., -0.25), p(2., -0.25), p(2., 0.25), p(0., 0.25)],
    );
    let walls = faces(&blade, is_sweep);
    assert_eq!(walls.len(), 2);
    let apart = place_part(
        golf_ops::cuboid(4., 4., 1.).expect("a box").0,
        &Isometry3::translation(20., 0., -1.),
    );
    let under = place_part(
        golf_ops::cuboid(10., 6., 1.).expect("a box").0,
        &Isometry3::translation(-2., -3., -1.),
    );
    for &wall in &walls {
        let away = segments(meet(&apart, face(&apart, BOX_TOP), &blade, wall));
        assert_eq!(away.len(), 0);
        let along = segments(meet(&under, face(&under, BOX_TOP), &blade, wall));
        assert_eq!(along.len(), 1);
        // A marched piece is fitted within the tolerance of points that are themselves within
        // its curve error, an estimate, of the surfaces.
        let o = off(&along[0], &blade, wall);
        assert!(along[0].complete);
        assert!(o <= TOLERANCE + along[0].curve_error.bound(), "{o}");
    }
}

#[test]
fn a_marched_piece_s_pcurves_follow_its_curve_at_its_u_however_its_loop_lies() {
    let ball = golf_ops::sphere(6.).expect("the ball is valid").0;
    let rod = |radius: f64, x: f64| {
        moved(
            golf_ops::cylinder(radius, 20.).expect("the rod is valid").0,
            x,
            0.,
            -10.,
        )
    };
    let cone = golf_ops::cone(3., 0.001, 6.).expect("the cone is valid").0;
    let small =
        |x: f64, z: f64| moved(golf_ops::sphere(1.).expect("the ball is valid").0, x, 0., z);
    // Rods through the ball, one across its parameters' seam and the others nearer its axis and
    // so its pole, and small balls on a cone's side, one beside its apex.
    let cases = [
        (&ball, rod(1., -4.)),
        (&ball, rod(2., 3.)),
        (&ball, rod(3., 2.)),
        (&ball, rod(1., 0.05)),
        (&ball, rod(1., 0.02)),
        (&cone, small(0.8, 4.)),
        (&cone, small(0.3, 5.)),
    ];
    let curved = |part: &Part| faces(part, |s| !matches!(s, Surface::Plane(_)))[0];
    for (a, b) in &cases {
        let (fa, fb) = (curved(a), curved(b));
        let found = segments(meet(a, fa, b, fb));
        assert!(!found.is_empty());
        for s in &found {
            assert!(s.complete);
            for (pcurve, part, face) in [(&s.pcurves[0], *a, fa), (&s.pcurves[1], b, fb)] {
                assert!(off(s, part, face) <= TOLERANCE);
                let surface = part
                    .face(face)
                    .expect("the face exists")
                    .surface()
                    .expect("the face has a frame");
                let span = s.curve.span();
                // The pcurve raised onto the surface is within the tolerance of the curve at the
                // corrected points, and the curve is within its curve error of the surface.
                let furthest = (0..=4000)
                    .map(|k| {
                        let u = golf_core::geometry::Umm(span * k as f64 / 4000.);
                        let uv = pcurve.point(u);
                        let raised = surface.isometry * surface.geometry.point(uv);
                        raised.distance(s.isometry * s.curve.point(u))
                    })
                    .fold(0., f64::max);
                assert!(furthest <= TOLERANCE + s.curve_error.bound(), "{furthest}");
            }
        }
    }
}

#[test]
fn a_marched_piece_cut_where_it_leaves_a_face_ends_on_the_faces_edge() {
    // A strip bowed in the XZ plane passing out through a cylinder's side above its bottom: where
    // its curved sides leave the side face they meet its bottom circle, at a shallow angle, so that
    // a marched chord's sag would move the end along the circle by far more than the tolerance.
    let p = golf_spaces::Point2::new;
    let arm = swept(
        &[
            Point3::new(4.05, 0., 113.5),
            Point3::new(4.65, 0., 106.),
            Point3::new(5.4, 0., 95.),
        ],
        [Some(-Vector3::Z), None],
        Vector3::Y,
        &[p(-1.2, -0.3), p(1.2, -0.3), p(1.2, 0.3), p(-1.2, 0.3)],
    );
    let ring = place_part(
        golf_ops::cylinder(4.2, 6.).expect("a cylinder").0,
        &Isometry3::translation(0., 0., 108.),
    );
    let side = faces(&ring, |s| matches!(s, Surface::Cylinder(_)))[0];
    let ends = faces(&arm, is_sweep)
        .into_iter()
        .flat_map(|f| segments(meet(&ring, side, &arm, f)))
        .flat_map(|s| s.ends())
        .filter(|e| (e.z - 108.).abs() <= 1e-3)
        .collect::<Vec<_>>();
    assert_eq!(ends.len(), 2);
    for e in ends {
        assert!((e.z - 108.).abs() <= TOLERANCE, "{e:?}");
        assert!((e.x.hypot(e.y) - 4.2).abs() <= TOLERANCE, "{e:?}");
    }
}

#[test]
fn every_piece_of_a_closed_marched_meeting_cut_by_a_boundary_is_whole_and_ends_on_it() {
    // A round tube slanting through the plane z = 0 meets it in a closed curve, marched; the top
    // of a box over x < c, or over x > c, takes part of it. Wherever the march started, one of the
    // two holds the curve's start, and its piece runs on past it.
    let tube = {
        let points = [
            Point3::new(0., 0., -3.),
            Point3::new(1., 0., 0.),
            Point3::new(2., 0., 3.),
        ];
        let parameters = [
            0.,
            points[1].distance(points[0]),
            points[1].distance(points[0]) * 2.,
        ];
        let spline = golf_core::nurbs::Spline::interpolate(&parameters, &points, 2, [None, None])
            .expect("a spline");
        let path = golf_core::geometry::NurbsCurve::new(spline).expect("a path");
        let span = path.span();
        let samples = (0..=16)
            .map(|i| (Umm(span * i as f64 / 16.), Vector3::Y))
            .collect::<Vec<_>>();
        let frame = golf_core::geometry::HermiteFrame::new(
            Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
            &samples,
        )
        .expect("a frame");
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.circle(golf_spaces::Point2::ZERO, 1.);
        let profile =
            golf_sketch::regions(&golf_sketch::wires(&sketch, TOLERANCE).expect("a circle"))
                .pop()
                .expect("one profile");
        golf_ops::sweep_framed(
            &profile,
            std::sync::Arc::new(golf_core::geometry::SweepFrame::interpolated(frame)),
            [Umm(0.), Umm(span)],
            &Default::default(),
        )
        .expect("a tube")
        .0
    };
    let side = faces(&tube, is_sweep)[0];
    let block = place_part(
        golf_ops::cuboid(10., 10., 1.).expect("a box").0,
        &Isometry3::translation(-4., -5., -1.),
    );
    for (x, y) in [(0., 0.), (2., 0.), (1., 1.), (1., -1.)] {
        let mut holed = block.fork().expect("the cut branch forks").0;
        let pin = place_part(
            golf_ops::cylinder(0.8, 3.).expect("a pin").0,
            &Isometry3::translation(x, y, -2.),
        );
        golf_ops::boolean(&mut holed, &pin, golf_ops::BooleanOp::Cut).expect("a hole");
        let top = holed
            .faces()
            .find(|(key, f)| {
                matches!(*f.surface_local().as_geometry(), Surface::Plane(_))
                    && f.loops().len() == 2
                    && holed
                        .face(*key)
                        .expect("face")
                        .surface()
                        .expect("placed face")
                        .isometry
                        .translation()
                        .z
                        == 0.
            })
            .map(|(k, _)| k)
            .expect("the holed top");
        let found = segments(meet(&holed, top, &tube, side));
        assert_eq!(found.len(), 1, "hole at {x}, {y}");
        let piece = &found[0];
        assert!(piece.complete, "hole at {x}, {y}");
        let allowed = TOLERANCE + piece.curve_error.bound();
        assert!(off(piece, &tube, side) <= allowed, "hole at {x}, {y}");
        assert!(off(piece, &holed, top) <= allowed, "hole at {x}, {y}");
        for end in piece.ends() {
            let from_axis = (end.x - x).hypot(end.y - y);
            assert!(
                (from_axis - 0.8).abs() <= TOLERANCE,
                "hole at {x}, {y}: {end:?}"
            );
        }
    }
}

/// The region inside a circle about the origin of radius `circle`, if given, and a square about
/// it of half-width `square`, if given.
fn circle_and_square(circle: Option<f64>, square: Option<f64>) -> golf_sketch::Region {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let p = golf_spaces::Point2::new;
    if let Some(r) = circle {
        sketch.circle(p(0., 0.), r);
    }
    if let Some(h) = square {
        sketch.polygon(&[p(-h, -h), p(h, -h), p(h, h), p(-h, h)]);
    }
    golf_sketch::regions(&golf_sketch::wires(&sketch, TOLERANCE).expect("closed loops"))
        .pop()
        .expect("one region")
}

/// A loft from a circle of radius `5 - inset` at z = 0 to a square of half-width `6 - inset` at
/// z = 10.
fn circle_to_square(inset: f64) -> Part {
    let (a, b) = (
        circle_and_square(Some(5. - inset), None),
        circle_and_square(None, Some(6. - inset)),
    );
    golf_ops::loft(
        &[
            (&a, Isometry3::IDENTITY),
            (&b, Isometry3::translation(0., 0., 10.)),
        ],
        golf_ops::LoftMatching::Length,
    )
    .expect("a loft")
    .0
}

fn is_loft(s: &Surface) -> bool {
    matches!(s, Surface::Loft(_))
}

#[test]
fn facing_faces_of_nested_lofts_do_not_meet_and_a_plane_across_one_does() {
    // Lofts from a circle to a square, one inside the other about 1 apart, and a plane across.
    let (outer, inner) = (circle_to_square(0.), circle_to_square(1.));
    let sides = |part: &Part| faces(part, is_loft);
    assert_eq!(sides(&outer).len(), 5);
    for &a in &sides(&outer) {
        for &b in &sides(&inner) {
            assert_eq!(segments(meet(&outer, a, &inner, b)).len(), 0);
        }
    }
    let slab = place_part(
        golf_ops::cuboid(30., 30., 1.).expect("a slab").0,
        &Isometry3::translation(-15., -15., 4.5),
    );
    for &a in &sides(&outer) {
        assert_eq!(
            segments(meet(&slab, face(&slab, BOX_TOP), &outer, a)).len(),
            1
        );
    }
}

#[test]
fn a_loft_through_a_hole_in_a_plate_meets_no_face_of_it() {
    // The plate's faces' boxes hold the loft's sides across it, which run to their ends there, as a
    // loft's side ends where its section does.
    let ring = circle_and_square(Some(10.), Some(15.));
    let plate = golf_ops::extrude(&ring, &Isometry3::translation(0., 0., 4.5), 1.)
        .expect("a plate")
        .0;
    let loft = circle_to_square(0.);
    for (a, _) in plate.faces() {
        for &b in &faces(&loft, is_loft) {
            assert_eq!(segments(meet(&plate, a, &loft, b)).len(), 0);
        }
    }
}

/// A rectangle `w` by `d` about the origin with its corners rounded to radius `r`.
fn rounded_rectangle(w: f64, d: f64, r: f64) -> golf_sketch::Region {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let p = golf_spaces::Point2::new;
    let (x, y) = (w / 2. - r, d / 2. - r);
    for (k, (cx, cy)) in [(x, -y), (x, y), (-x, y), (-x, -y)].into_iter().enumerate() {
        let turn = |angle: f64| golf_spaces::Vector2::from_angle(angle) * r;
        let a = k as f64 * core::f64::consts::FRAC_PI_2;
        sketch
            .arc(
                p(cx, cy),
                p(cx, cy) + turn(a - core::f64::consts::FRAC_PI_2),
                core::f64::consts::FRAC_PI_2,
            )
            .expect("a quarter circle");
        let (nx, ny) = [(x, -y), (x, y), (-x, y), (-x, -y)][(k + 1) % 4];
        sketch.segment(p(cx, cy) + turn(a), p(nx, ny) + turn(a));
    }
    golf_sketch::regions(&golf_sketch::wires(&sketch, TOLERANCE).expect("a closed loop"))
        .pop()
        .expect("one region")
}

#[test]
fn a_loft_whose_last_section_is_a_prism_s_profile_meets_its_sides_only_along_that_section() {
    // The prism's sides meet the loft's only along that section, the loft's end. Where an arc of
    // the section meets a line, the prism's side along the arc is tangent to the loft's side along
    // the line. Two first sections, which split the loft's sides differently.
    for first in [(1.8, 26.4, 23.4, 7.2), (1.8, 26.58, 23.58, 7.38)] {
        let sections = [
            first,
            (10., 27.4, 24.4, 8.2),
            (70., 28.4, 24.4, 9.2),
            (130., 23.4, 21.4, 8.2),
            (165., 18.4, 17.4, 7.2),
        ]
        .map(|(z, w, d, r)| {
            (
                rounded_rectangle(w, d, r),
                Isometry3::translation(0., 0., z),
            )
        });
        let loft = golf_ops::loft(
            &sections.iter().map(|(r, i)| (r, *i)).collect::<Vec<_>>(),
            golf_ops::LoftMatching::Length,
        )
        .expect("a loft")
        .0;
        let prism = golf_ops::extrude(
            &rounded_rectangle(18.4, 17.4, 7.2),
            &Isometry3::translation(0., 0., 164.),
            3.,
        )
        .expect("a prism")
        .0;
        // Each side of the loft meets the prism's sides in one piece along the last section, which
        // runs to the ends of both faces.
        let sides = faces(&loft, is_loft);
        assert_eq!(sides.len(), 40);
        for &b in &sides {
            let found = prism
                .faces()
                .flat_map(|(a, _)| segments(meet(&prism, a, &loft, b)))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1);
            assert!(found[0].complete);
            for end in found[0].ends() {
                assert!((end.z - 165.).abs() <= TOLERANCE, "{end:?}");
            }
        }
    }
}

#[test]
fn a_plane_along_a_loft_s_last_section_meets_each_side_along_its_edge_however_short() {
    // Sections whose corners differ split the loft's sides where either section's pieces end, so
    // that two sides are 0.04 wide at the top, in a box much wider than that.
    let sections = [(130., 23.4, 21.4, 8.2), (165., 18.4, 17.4, 7.2)].map(|(z, w, d, r)| {
        (
            rounded_rectangle(w, d, r),
            Isometry3::translation(0., 0., z),
        )
    });
    let loft = golf_ops::loft(
        &sections.iter().map(|(r, i)| (r, *i)).collect::<Vec<_>>(),
        golf_ops::LoftMatching::Length,
    )
    .expect("a loft")
    .0;
    let slab = moved(
        golf_ops::cuboid(40., 40., 10.).expect("a slab").0,
        -20.,
        -20.,
        155.,
    );
    let sides = faces(&loft, is_loft);
    assert_eq!(sides.len(), 12);
    for &b in &sides {
        let found = segments(meet(&slab, face(&slab, BOX_TOP), &loft, b));
        assert_eq!(found.len(), 1);
        assert!(found[0].complete);
        for end in found[0].ends() {
            assert!((end.z - 165.).abs() <= TOLERANCE, "{end:?}");
        }
    }
}

#[test]
fn neighbouring_sides_of_a_loft_are_not_one_surface_beside_their_edge() {
    // In a box running from the middle of the edge two sides share into one of them, along its
    // section, each point of the other side nearest a point of the box is on the edge, where that
    // side stops, and so on both, which are tangent there.
    let sections = [
        (130., 23.4, 21.4, 8.2),
        (147., 22., 20., 7.8),
        (165., 18.4, 17.4, 7.2),
    ]
    .map(|(z, w, d, r)| {
        (
            rounded_rectangle(w, d, r),
            Isometry3::translation(0., 0., z),
        )
    });
    let loft = golf_ops::loft(
        &sections.iter().map(|(r, i)| (r, *i)).collect::<Vec<_>>(),
        golf_ops::LoftMatching::Length,
    )
    .expect("a loft")
    .0;
    let sides = faces(&loft, is_loft);
    let edges = |f: FaceKey| {
        loft.face(f)
            .expect("a side")
            .edges()
            .expect("the listed side has edges")
    };
    let surface = |f: FaceKey| loft.face(f).expect("a side").surface_local();
    let mut neighbours = 0;
    for &a in &sides {
        for &b in &sides {
            let Some(&shared) = edges(a).iter().find(|e| a != b && edges(b).contains(e)) else {
                continue;
            };
            neighbours += 1;
            let edge = loft.edge(shared).expect("the edge");
            let (t0, t1) = (edge.range().0.0, edge.range().1.0);
            let e = edge.curve_local().point(Umm((t0 + t1) / 2.));
            // Along `b`'s section, away from the edge.
            let sb = surface(b);
            let uv = sb
                .geometry
                .project(&sb.isometry.inverse_transform_point(e), None)
                .expect("the edge is on the side");
            let [lo, hi] = sb.geometry.clamped_rectangle().expect("a loft ends");
            let [su, _] = sb.geometry.derivatives(uv);
            let into = match uv.u() - lo.u() < hi.u() - uv.u() {
                true => su,
                false => -su,
            };
            let far = e + (sb.isometry.rotation() * into).normalize() * 0.05;
            let bounds = Aabb {
                min: e.min(far),
                max: e.max(far),
            };
            let found = surfaces(surface(a), sb, &bounds, TOLERANCE);
            assert!(!found.coincident, "{a:?} {b:?}");
        }
    }
    assert_eq!(neighbours, 2 * sides.len());
}

#[test]
fn a_marched_piece_whose_end_is_moved_past_a_marched_point_is_complete() {
    // The plane x = 4.5 crosses a side of the handle's loft and the next, the end at their shared
    // edge put on it past the first point marched.
    let sections = [
        (0., 30., 27., 9.),
        (10., 31., 28., 10.),
        (70., 32., 28., 11.),
        (130., 27., 25., 10.),
        (165., 22., 21., 9.),
    ]
    .map(|(z, w, d, r)| {
        (
            rounded_rectangle(w, d, r),
            Isometry3::translation(0., 0., z),
        )
    });
    let loft = golf_ops::loft(
        &sections.iter().map(|(r, i)| (r, *i)).collect::<Vec<_>>(),
        golf_ops::LoftMatching::Length,
    )
    .expect("a loft")
    .0;
    let slab = moved(
        golf_ops::cuboid(5.5, 20., 9.).expect("a box").0,
        4.5,
        0.,
        120.5,
    );
    let found = faces(&loft, is_loft)
        .into_iter()
        .flat_map(|b| segments(meet(&slab, face(&slab, BOX_X0), &loft, b)))
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|s| s.complete));
    // Both end on the shared edge, at one point.
    let [_, shared] = found[0].ends();
    let [other, _] = found[1].ends();
    assert!(
        (shared - other).length() <= TOLERANCE,
        "{shared:?} {other:?}"
    );
}

#[test]
fn a_plate_across_a_loft_meets_its_narrowest_sides() {
    // The handle's loft inset by 4.8, whose sides are split where any section's pieces end, some
    // 0.1 wide where the plate's top crosses them, in a box 2e-7 high.
    let sections = [
        (0., 20.4, 17.4, 4.2),
        (10., 21.4, 18.4, 5.2),
        (70., 22.4, 18.4, 6.2),
        (130., 17.4, 15.4, 5.2),
        (165., 12.4, 11.4, 4.2),
    ]
    .map(|(z, w, d, r)| {
        (
            rounded_rectangle(w, d, r),
            Isometry3::translation(0., 0., z),
        )
    });
    let loft = golf_ops::loft(
        &sections.iter().map(|(r, i)| (r, *i)).collect::<Vec<_>>(),
        golf_ops::LoftMatching::Length,
    )
    .expect("a loft")
    .0;
    let plate = moved(
        golf_ops::cuboid(40., 18., 1.2).expect("a plate").0,
        -20.,
        -20.5,
        75.4,
    );
    let found = faces(&loft, is_loft)
        .into_iter()
        .flat_map(|b| segments(meet(&plate, face(&plate, BOX_TOP), &loft, b)))
        .collect::<Vec<_>>();
    // One piece on each of the 19 sides the plate's half crosses.
    assert_eq!(found.len(), 19);
    assert!(found.iter().all(|s| s.complete));
    // The pieces join end to end, from the plate's side y = -2.5 round to it again.
    let ends = found.iter().flat_map(Segment::ends).collect::<Vec<_>>();
    let alone = ends
        .iter()
        .filter(|p| {
            ends.iter()
                .filter(|q| (*p - *q).length() <= TOLERANCE)
                .count()
                == 1
        })
        .collect::<Vec<_>>();
    assert_eq!(alone.len(), 2, "{alone:?}");
    assert!(
        alone.iter().all(|p| (p.y + 2.5).abs() <= TOLERANCE),
        "{alone:?}"
    );
}

#[test]
fn surfaces_turned_about_one_axis_meet_in_circles_where_their_profiles_meet() {
    // About one slanted axis through (1, 2, 3).
    let frame = Isometry3::from_parts(
        Vector3::new(1., 2., 3.),
        golf_spaces::Rotation3::from_axis_angle(Vector3::X, 0.3),
    );
    let on = |s: Surface| placed(s, frame);
    let at = |z: f64| frame * Point3::new(0., 0., z);
    let axis = frame.rotation * Vector3::Z;
    let bounds = Aabb {
        min: Point3::splat(-20.),
        max: Point3::splat(20.),
    };
    let torus = || {
        on(Surface::Torus(
            Torus::new(5., 1.).expect("the radii are valid"),
        ))
    };
    let cylinder = |r: f64| {
        on(Surface::Cylinder(
            Cylinder::new(r).expect("the radius is valid"),
        ))
    };
    // The tube's inside touches a cylinder of radius 4 round its middle.
    let found = surfaces(&torus(), &cylinder(4.), &bounds, TOLERANCE);
    assert!(found.touching);
    assert_eq!(found.branches.len(), 1, "{found:?}");
    is_circle(&found.branches[0], at(0.), axis, 4.);
    // A cylinder through the tube's middle crosses it above and below.
    let found = surfaces(&cylinder(5.), &torus(), &bounds, TOLERANCE);
    assert!(!found.touching);
    for (branch, z) in by_height(&found, axis).into_iter().zip([-1., 1.]) {
        is_circle(branch, at(z), axis, 5.);
    }
    // A sphere of radius 5 about the ring's centre: 4.9 out, at heights of ±√0.99.
    let sphere = on(Surface::Sphere(
        Sphere::new(5.).expect("the radius is valid"),
    ));
    let found = surfaces(&sphere, &torus(), &bounds, TOLERANCE);
    assert!(!found.touching);
    let h = 0.99f64.sqrt();
    for (branch, z) in by_height(&found, axis).into_iter().zip([-h, h]) {
        is_circle(branch, at(z), axis, 4.9);
    }
    // A cone of radius 1 at its origin, widening by one a unit up, crosses a cylinder of radius 3
    // at a height of 2.
    let cone = on(Surface::Cone(
        golf_core::geometry::Cone::new(1., core::f64::consts::FRAC_PI_4)
            .expect("the cone is valid"),
    ));
    let found = surfaces(&cone, &cylinder(3.), &bounds, TOLERANCE);
    assert!(!found.touching);
    is_circle(one(&found), at(2.), axis, 3.);
}

#[test]
fn cylinder_faces_apart_whose_whole_surfaces_touch_meet_nowhere() {
    // A block's top edge rounded by 3, turned 45° about z, and a cylinder of radius 4 standing 7
    // from the blend's axis: the two whole cylinders touch, below the blend's quarter, and have no
    // closed form; the faces are 3 apart and their boxes overlap.
    let block = golf_ops::cuboid(20., 20., 18.).expect("the box is valid").0;
    let top = block
        .edges()
        .filter(|(_, rec)| {
            let [a, b] = rec
                .ends()
                .map(|v| block.vertex(v).expect("the vertex exists").point_local());
            a.y == 20. && b.y == 20. && a.z == 18. && b.z == 18.
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    let mut round = block.fork().expect("the fillet branch forks").0;
    golf_ops::fillet(&mut round, &top, 3.).expect("the edge rounds");
    let turn = Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_z(
        core::f64::consts::FRAC_PI_4,
    ));
    let round = place_part(round.fork().expect("the comparison branch forks").0, &turn);
    let boss = place_part(
        moved(
            golf_ops::cylinder(4., 12.)
                .expect("the cylinder is valid")
                .0,
            10.,
            10.,
            5.,
        ),
        &turn,
    );
    let is_cylinder = |s: &Surface| matches!(s, Surface::Cylinder(_));
    let blend = faces(&round, is_cylinder);
    let side = faces(&boss, is_cylinder);
    assert_eq!((blend.len(), side.len()), (1, 1));
    let found = segments(meet(&round, blend[0], &boss, side[0]));
    assert_eq!(found.len(), 0);
}

#[test]
fn a_plane_across_an_extrusion_of_an_open_spline_is_traced_until_the_surface_ends() {
    // An arch from (0, 0) up through (3, 8) and (7, 8) down to (10, 0), extruded along z, and the
    // plane z = 1 across it, in a box reaching past the arch's ends, where its surface ends.
    let points = [(0., 0.), (3., 8.), (7., 8.), (10., 0.)]
        .map(|(x, y)| golf_spaces::Point2::new(x, y))
        .to_vec();
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("degree 3 is valid"),
        points,
        None,
    )
    .expect("four points make a cubic");
    let (section, placed_section) =
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("the arch has length");
    let arch = golf_core::geometry::Extrusion::new(
        golf_core::geometry::Curve::Nurbs(section),
        placed_section,
    )
    .expect("one deep");
    let bounds = Aabb {
        min: Point3::new(-2., -2., 0.),
        max: Point3::new(12., 10., 2.),
    };
    let found = surfaces(
        &placed(Surface::from(arch), Isometry3::IDENTITY),
        &placed(Surface::Plane(Plane), Isometry3::translation(0., 0., 1.)),
        &bounds,
        TOLERANCE,
    );
    let [Branch::Points { stopped, .. }] = found.branches.as_slice() else {
        panic!("{found:?} is not one traced branch");
    };
    assert_eq!(stopped, &[golf_core::intersect::Stop::SurfaceEnd; 2]);
}

/// [`curve_surface`]'s meetings, each of which must be at a point.
fn point_meetings<'a, 's>(
    curve: impl Into<golf_core::geometry::SpaceCurveRef<'a>>,
    range: (f64, f64),
    surface: impl Into<golf_core::geometry::PlacedOwnerRef<'s, Surface>>,
    tolerance: f64,
) -> Vec<CurveMeeting> {
    curve_surface(curve, range, surface, tolerance)
        .into_iter()
        .map(|m| match m {
            CurveSurfaceMeeting::Point(m) => m,
            stretch @ CurveSurfaceMeeting::Stretch { .. } => {
                panic!("{stretch:?} is a stretch, where a point was expected")
            }
        })
        .collect()
}

/// The one stretch `found` holds: its range, and its points.
fn one_stretch(found: &[CurveSurfaceMeeting]) -> ((f64, f64), [Point3; 2]) {
    let [CurveSurfaceMeeting::Stretch { t, points, .. }] = found else {
        panic!("{found:?} is not one stretch");
    };
    (*t, *points)
}

/// The parameters and touches of where `curve` over `range` meets `surface`.
fn meetings(curve: &SpaceCurve, range: (f64, f64), surface: &Placed<Surface>) -> Vec<(f64, bool)> {
    point_meetings(curve, range, surface, TOLERANCE)
        .into_iter()
        .map(|m| (m.t, m.touching))
        .collect()
}

/// Whether each of `found` is within `within` of the parameter `expected` gives, with its touch.
fn near_each(found: &[(f64, bool)], expected: &[(f64, bool)], within: f64) -> bool {
    found.len() == expected.len()
        && found
            .iter()
            .zip(expected)
            .all(|(f, e)| (f.0 - e.0).abs() <= within && f.1 == e.1)
}

#[test]
fn a_whole_circle_crossing_a_cylinder_slowly_beside_its_start_meets_it_at_the_crossing() {
    // A circle of radius 5 about the z axis and a cylinder of radius 5 about a line beside it,
    // `off` along -y: they cross at y = -off / 2, at off / 5 rad. The circle's start, at
    // (5, 0, 0), is off² / 10 from the cylinder, within the tolerance, and its end there is
    // past the crossing beside it, which is where it meets it at that end.
    let (r, off) = (5., 5e-4);
    let circle = golf_core::geometry::Circle::new(r, TAU * r).expect("a whole circle");
    let length = circle.span();
    let circle = SpaceCurve::free(
        golf_core::geometry::Curve::Circle(circle),
        golf_spaces::Rigid::IDENTITY,
    );
    let cylinder = placed(
        Surface::Cylinder(Cylinder::new(r).expect("the radius is positive")),
        Isometry3::translation(0., -off, 0.),
    );
    let past = r * (off / (2. * r)).asin();
    // A root is placed to the rounding of the distance, along the curve that times the angle's
    // inverse.
    let within = ROUNDING * r / off;
    let found = meetings(&circle, (0., length), &cylinder);
    assert!(
        near_each(
            &found,
            &[
                (0., false),
                (length / 2. + past, false),
                (length - past, false)
            ],
            within
        ),
        "{found:?}"
    );
}

/// A circle of radius 1 about the origin in the plane y = 0, from (1, 0, 0) towards +z, its
/// parameter the angle.
fn upright_circle() -> SpaceCurve {
    let (circle, isometry) = golf_core::geometry::Circle::from_centre(
        &Point3::ZERO,
        &Point3::new(1., 0., 0.),
        &Vector3::Z,
        TAU,
    )
    .expect("a circle of radius 1");
    SpaceCurve::free(
        golf_core::geometry::Curve::Circle(circle),
        golf_spaces::Rigid::new(isometry).expect("finite placement"),
    )
}

fn level_plane(z: f64) -> Placed<Surface> {
    Placed::new(
        Surface::Plane(Plane),
        golf_spaces::Rigid::new(Isometry3::translation(0., 0., z)).expect("finite placement"),
    )
}

#[test]
fn a_line_within_the_tolerance_of_a_cylinder_at_its_ends_and_middle_but_not_between_crosses_it() {
    const RADIUS: f64 = 10.;
    let rod = Placed::new(
        Surface::Cylinder(Cylinder::new(RADIUS).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    // Across the axis at 1.2 tolerances inside the surface, from y = -w to 3w, where w is how far
    // along the line it comes back out by 0.22 tolerances: -0.98, -0.98 and 0.78 tolerances from
    // the surface at its ends and middle, and 1.2 inside at y = 0.
    let x = RADIUS - 1.2 * TOLERANCE;
    let w = (2. * RADIUS * 0.22 * TOLERANCE).sqrt();
    let across = line(Point3::new(x, -w, 0.), Point3::new(x, 3. * w, 0.));
    let out = (RADIUS * RADIUS - x * x).sqrt();
    // A parameter is found to the rounding of a point, over the sine of the angle at the surface.
    let within = ROUNDING * RADIUS / out;
    let found = meetings(&across, (0., 4. * w), &rod);
    assert!(
        near_each(
            &found,
            &[(0., false), (w + out, false), (4. * w, false)],
            within
        ),
        "{found:?}"
    );
}

#[test]
fn a_line_crosses_a_sphere_twice_touches_it_once_and_meets_a_plane_it_lies_on_along_it() {
    let ball = Placed::new(
        Surface::Sphere(Sphere::new(2.).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    let through = line(Point3::new(-5., 0., 0.), Point3::new(5., 0., 0.));
    assert!(near_each(
        &meetings(&through, (0., 10.), &ball),
        &[(3., false), (7., false)],
        ROUNDING
    ));
    let tangent = line(Point3::new(-5., 2., 0.), Point3::new(5., 2., 0.));
    assert!(near_each(
        &meetings(&tangent, (0., 10.), &ball),
        &[(5., true)],
        ROUNDING
    ));
    let found = curve_surface(&through, (0., 10.), &level_plane(0.), TOLERANCE);
    assert_eq!(one_stretch(&found).0, (0., 10.));
}

#[test]
fn a_segment_in_a_plane_meets_it_along_the_segment_and_a_crossing_line_at_a_point() {
    let along = line(Point3::new(0., 1., 0.), Point3::new(10., 1., 0.));
    let found = curve_surface(&along, (7., 2.), &level_plane(0.), TOLERANCE);
    let (t, points) = one_stretch(&found);
    assert_eq!(t, (2., 7.));
    for (point, x) in points.into_iter().zip([2., 7.]) {
        assert!(
            point.distance(Point3::new(x, 1., 0.)) <= ROUNDING,
            "{found:?}"
        );
    }
    let CurveSurfaceMeeting::Stretch { uv, .. } = found[0] else {
        panic!("{found:?} is not a stretch");
    };
    for (uv, x) in uv.into_iter().zip([2., 7.]) {
        assert!(
            (uv.u() - x).abs().max((uv.v() - 1.).abs()) <= ROUNDING,
            "{found:?}"
        );
    }
    let across = line(Point3::new(5., 5., -1.), Point3::new(5., 5., 1.));
    assert!(near_each(
        &meetings(&across, (0., 2.), &level_plane(0.)),
        &[(1., false)],
        ROUNDING
    ));
}

#[test]
fn a_line_along_a_cylinder_s_or_cone_s_side_meets_it_along_the_line() {
    let side = line(Point3::new(2., 0., -5.), Point3::new(2., 0., 5.));
    let found = curve_surface(&side, (1., 9.), &cylinder_at(2., 0.), TOLERANCE);
    assert_eq!(one_stretch(&found).0, (1., 9.));
    // The cone's radius is 1 at z = 0 and grows by 1 for each unit of z.
    let cone = placed(
        Surface::Cone(
            golf_core::geometry::Cone::new(1., core::f64::consts::FRAC_PI_4)
                .expect("the cone is valid"),
        ),
        Isometry3::IDENTITY,
    );
    let ruling = line(Point3::new(1., 0., 0.), Point3::new(3., 0., 2.));
    let length = 8_f64.sqrt();
    let found = curve_surface(&ruling, (0., length), &cone, TOLERANCE);
    assert_eq!(one_stretch(&found).0, (0., length));
}

#[test]
fn a_circle_lying_in_a_plane_meets_it_along_its_whole_range() {
    let (circle, isometry) = golf_core::geometry::Circle::from_centre(
        &Point3::new(1., 2., 3.),
        &Point3::new(3., 2., 3.),
        &Vector3::Y,
        2. * TAU,
    )
    .expect("a circle of radius 2");
    let circle = SpaceCurve::free(
        golf_core::geometry::Curve::Circle(circle),
        golf_spaces::Rigid::new(isometry).expect("finite placement"),
    );
    let span = circle.span();
    let found = curve_surface(&circle, (0., span), &level_plane(3.), TOLERANCE);
    assert_eq!(one_stretch(&found).0, (0., span));
    let found = curve_surface(&circle, (0., span / 4.), &level_plane(3.), TOLERANCE);
    assert_eq!(one_stretch(&found).0, (0., span / 4.));
}

#[test]
fn a_sampled_stretch_ends_where_the_curve_leaves_the_tolerance() {
    // Along the flat unit patch from its middle and off its edge at x = 1, half way along the
    // range: the distance from the patch grows as fast as the parameter past the edge.
    let (patch, _) = flat_patch();
    let off = line(Point3::new(0.5, 0.5, 0.), Point3::new(1.7, 0.5, 0.));
    let found = curve_surface(&off, (0., 1.2), &patch, TOLERANCE);
    let (t, points) = one_stretch(&found);
    assert_eq!(t.0, 0.);
    // The last point within the tolerance is the tolerance past the edge.
    assert!((t.1 - (0.5 + TOLERANCE)).abs() <= ROUNDING, "{found:?}");
    assert!(
        points[1].distance(Point3::new(1. + TOLERANCE, 0.5, 0.)) <= ROUNDING,
        "{found:?}"
    );
}

#[test]
fn near_meetings_and_section_seeds_give_points_where_curve_surface_gives_a_stretch() {
    let (patch, domain) = flat_patch();
    let leaves = golf_core::geometry::face_leaves(&patch.geometry, &domain);
    let parts = golf_core::geometry::FaceLeafParts::new(&patch.geometry, &leaves)
        .expect("a patch has leaves");
    let across = line(Point3::new(0.25, 0.5, 0.), Point3::new(0.75, 0.5, 0.));
    let found = curve_surface(&across, (0., 0.5), &patch, TOLERANCE);
    assert_eq!(one_stretch(&found).0, (0., 0.5));
    // A sampled stretch gives the near functions its end points.
    let ends =
        |found: Vec<CurveMeeting>| found.iter().map(|m| (m.t, m.touching)).collect::<Vec<_>>();
    let near =
        golf_core::intersect::curve_surface_near(&across, (0., 0.5), &patch, &parts, TOLERANCE);
    let seeds =
        golf_core::intersect::section_seeds_near(&across, (0., 0.5), &patch, &parts, TOLERANCE);
    assert_eq!(ends(near), vec![(0., false), (0.5, false)]);
    assert_eq!(ends(seeds), vec![(0., false), (0.5, false)]);
    // A line in a plane gives them no meeting.
    let plane = level_plane(0.);
    let plane_leaves = golf_core::geometry::face_leaves(&plane.geometry, &domain);
    let plane_parts = golf_core::geometry::FaceLeafParts::new(&plane.geometry, &plane_leaves)
        .expect("a plane has leaves");
    let near = golf_core::intersect::curve_surface_near(
        &across,
        (0., 0.5),
        &plane,
        &plane_parts,
        TOLERANCE,
    );
    let seeds = golf_core::intersect::section_seeds_near(
        &across,
        (0., 0.5),
        &plane,
        &plane_parts,
        TOLERANCE,
    );
    assert_eq!(near, Vec::new());
    assert_eq!(seeds, Vec::new());
}

#[test]
fn a_line_crossing_a_cylinder_at_a_shallow_angle_meets_it_twice_wherever_its_parameter_starts() {
    // The line y = 15 crosses the cylinder of radius 15 + 5e-6 at x = ±√(1.5e-4 + 2.5e-11),
    // 0.0122 either side of where it comes nearest the axis, where it is 5e-6 inside it.
    let cylinder = cylinder_at(15. + 5e-6, 0.);
    let x = (5e-6_f64 * (30. + 5e-6)).sqrt();
    for start in [0., 40., -1000.] {
        let across = line(
            Point3::new(start, 15., 0.),
            Point3::new(start + 1., 15., 0.),
        );
        assert!(
            near_each(
                &meetings(&across, (-start - 1., -start + 1.), &cylinder),
                &[(-start - x, false), (-start + x, false)],
                1e-9
            ),
            "{start}"
        );
    }
}

#[test]
fn a_circle_crosses_a_plane_twice_touches_one_at_its_top_and_meets_one_at_its_start() {
    let circle = upright_circle();
    // sin θ = 1/2.
    let sixth = core::f64::consts::PI / 6.;
    assert!(near_each(
        &meetings(&circle, (0., TAU), &level_plane(0.5)),
        &[(sixth, false), (5. * sixth, false)],
        1e-9
    ));
    // A touch is found to where the circle comes nearest the plane: within its square root of the
    // tolerance in angle, as the gap grows with the angle squared there.
    assert!(near_each(
        &meetings(&circle, (0., TAU), &level_plane(1.)),
        &[(core::f64::consts::FRAC_PI_2, true)],
        1e-3
    ));
    // The quarter circle from (1, 0, 0) starts on the plane z = 0 and leaves it.
    assert!(near_each(
        &meetings(
            &circle,
            (0., core::f64::consts::FRAC_PI_2),
            &level_plane(0.)
        ),
        &[(0., false)],
        ROUNDING
    ));
}

#[test]
fn a_tube_through_the_side_of_a_box_meets_it_in_a_loop_round_the_tube_with_no_points_given() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    // A tube of radius 0.2 round a quarter turn of a helix of radius 3, through the side y = 1 of a
    // box: the tube's face goes round its profile, and neither face's edges meet the other face,
    // so the loop round the tube is found from nothing but the faces.
    let path = Sinusoid::helix(3., 2., 0.25).expect("a regular helix");
    let span = path.span();
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
            -Vector3::X,
            FrameMode::RotationMinimizing,
        )
        .expect("a helix has a frame"),
    );
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.circle(golf_spaces::Point2::ZERO, 0.2);
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, TOLERANCE).expect("a circle"))
        .pop()
        .expect("one profile");
    let (tube, _) =
        golf_ops::sweep_framed(&region, frame, [Umm(0.), Umm(span)], &Default::default())
            .expect("a thin tube");
    let side = faces(&tube, |s| matches!(s, Surface::Sweep(_)));
    let (target, _) = golf_ops::cuboid(3., 3., 3.).expect("the box is valid");
    let target = moved(target, 2., 1., -1.);
    let y0 = face(&target, BOX_Y0);
    let found = segments(meet_by(&target, y0, &tube, side[0], |ga, gb| {
        face_face_given(ga, gb, Vec::new, &[], 20. * TOLERANCE, TOLERANCE)
    }));
    assert_eq!(found.len(), 1);
    assert!(found[0].closed && found[0].complete);
}

/// A patch over x and y from 0 to 10 in z = 0 with a bump, `height` high at (7.5, 7.5), over x
/// and y from 6 to 9: a cubic B-spline whose parameters are x and y. With the domain of all of it.
fn bumped_patch(height: f64) -> (Placed<Surface>, Domain) {
    let knots = || {
        golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0., 0., 6., 7., 7.5, 8., 9., 10., 10., 10., 10.],
            3,
            false,
        )
        .expect("valid")
    };
    // Each control point's x or y: the mean of the three knots after its first.
    let at = [0., 2., 13. / 3., 41. / 6., 7.5, 49. / 6., 9., 29. / 3., 10.];
    // The middle point's basis function is at most 3/4 each way, at 7.5, so 9/16 of it together.
    let top = height * 16. / 9.;
    let points = at
        .iter()
        .enumerate()
        .flat_map(|(i, &x)| {
            at.iter()
                .enumerate()
                .map(move |(j, &y)| Point3::new(x, y, if (i, j) == (4, 4) { top } else { 0. }))
        })
        .collect();
    whole_patch(
        golf_core::nurbs::SplineSurface::new(knots(), knots(), points, None)
            .expect("a cubic patch"),
    )
}

#[test]
fn a_plane_face_on_a_patch_but_for_a_bump_is_one_with_it_round_the_bump() {
    // The plane z = 0 over a square from 1 to 9, and a patch over it in z = 0 but for a bump from
    // 6 to 9: the faces are one round the bump, inside one closed curve where the bump is half the
    // tolerance high, which lies on the patch. Either face may be given first.
    let (patch, domain) = bumped_patch(0.25);
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let square = rectangle(
        golf_spaces::Point2::new(1., 1.),
        golf_spaces::Point2::new(9., 9.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let faces = [
        (face(plane.borrowed(), &square), &plane),
        (face(patch.borrowed(), &domain), &patch),
    ];
    // The plane is under the bump along the patch's normal, +z, and the patch over the plane
    // along the plane's.
    for (first, second, apart) in [(0, 1, -0.5 * TOLERANCE), (1, 0, 0.5 * TOLERANCE)] {
        let found = segments(
            face_face(faces[first].0.clone(), faces[second].0.clone(), TOLERANCE)
                .expect("the faces meet"),
        );
        assert_eq!(found.len(), 1);
        let s = &found[0];
        assert!(s.closed && s.complete && !s.touching);
        assert_eq!(s.apart, Some(apart));
        let surfaces = [faces[first].1, faces[second].1];
        for k in 0..16 {
            let u = s.curve.span() * k as f64 / 16.;
            let p = s.point(u);
            assert!(
                p.x > 6. && p.x < 9. && p.y > 6. && p.y < 9.,
                "{p:?} is round the bump"
            );
            assert!((p.z - 0.5 * TOLERANCE).abs() <= s.curve_error.bound() + ROUNDING);
            for (pcurve, surface) in s.pcurves.iter().zip(surfaces) {
                let raised = surface.isometry
                    * surface
                        .geometry
                        .point(golf_core::geometry::UVmm(pcurve.point(Umm(u)).0));
                assert!((raised - p).length() <= s.error.bound() + ROUNDING);
            }
        }
    }
}

#[test]
fn a_small_part_where_a_patch_is_on_a_plane_is_bounded_wherever_it_falls_on_the_grid() {
    // A quadratic patch over the unit square, half the tolerance above z = 0 where its parameters
    // are `centre` each way and rising as the square of the distance from there, a quarter of the
    // tolerance higher 1.2/32 from it: the patch is within half the tolerance of the plane only
    // round that point, a little over two steps of the band's grid across. The point is at a step
    // of the grid, odd or even. The patch is above the plane along its normal.
    let tolerance: f64 = 1e-5;
    let radius: f64 = 1.2 / 32.;
    for step in [15., 16.] {
        let centre = step / 32.;
        // The quadratic Bézier coefficients of (x - centre)² over 0 to 1.
        let z = [
            centre * centre,
            centre * (centre - 1.),
            (1. - centre) * (1. - centre),
        ];
        let points = (0..3)
            .flat_map(|i| {
                (0..3).map(move |j| {
                    let height = 0.25 * tolerance * (1. + (z[i] + z[j]) / radius.powi(2));
                    Point3::new(i as f64 / 2., j as f64 / 2., height)
                })
            })
            .collect();
        let knots = golf_core::nurbs::KnotVector::bezier(2).expect("quadratic");
        let (patch, domain) = whole_patch(
            golf_core::nurbs::SplineSurface::new(knots.clone(), knots, points, None)
                .expect("a quadratic patch"),
        );
        let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
        let square = rectangle(golf_spaces::Point2::ZERO, golf_spaces::Point2::ONE);
        let face = |surface, domain| FaceGeometry {
            trim_precision: None,
            surface,
            domain: golf_core::geometry::DomainRef::Borrowed(domain),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let found = segments(
            face_face(
                face(patch.borrowed(), &domain),
                face(plane.borrowed(), &square),
                tolerance,
            )
            .expect("the faces meet"),
        );
        let bounding = found
            .iter()
            .filter(|s| s.apart.is_some())
            .map(|s| (s.closed, s.complete, s.apart))
            .collect::<Vec<_>>();
        assert_eq!(
            bounding,
            vec![(true, true, Some(0.5 * tolerance))],
            "the part round step {step}"
        );
    }
}

#[test]
fn two_copies_of_a_bumped_patch_are_coincident_through_face_face_given() {
    // Two patches with the same control points, made apart: one surface wherever they overlap,
    // so no curve bounds a part where they are one.
    let [(first, domain), (second, _)] = [bumped_patch(1.), bumped_patch(1.)];
    let face = |surface| FaceGeometry {
        trim_precision: None,
        surface,
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let meeting = face_face_given(
        face(first.borrowed()),
        face(second.borrowed()),
        Vec::new,
        &[],
        20. * TOLERANCE,
        TOLERANCE,
    )
    .expect("the patches meet");
    assert!(matches!(meeting, Meeting::Coincident));
}

#[test]
fn a_plane_face_on_a_patch_but_for_two_bumps_is_bounded_round_each() {
    // As `a_plane_face_on_a_patch_but_for_a_bump_is_one_with_it_round_the_bump`, with bumps 0.25
    // high at (2.5, 2.5) and at (7.5, 7.5), over x and y from 1 to 4 and from 6 to 9: the part
    // where the faces are one has two curves round its holes, each traced.
    let knots = || {
        golf_core::nurbs::KnotVector::new(
            vec![
                0., 0., 0., 0., 1., 2., 2.5, 3., 4., 6., 7., 7.5, 8., 9., 10., 10., 10., 10.,
            ],
            3,
            false,
        )
        .expect("valid")
    };
    // Each control point's x or y: the mean of the three knots after its first.
    let at = knots()
        .knots()
        .windows(4)
        .map(|w| (w[1] + w[2] + w[3]) / 3.)
        .take(14)
        .collect::<Vec<_>>();
    // The points whose basis functions run over 1 to 4 and 6 to 9.
    let raised = [4, 9];
    let top = 0.25 * 16. / 9.;
    let points = at
        .iter()
        .enumerate()
        .flat_map(|(i, &x)| {
            at.iter().enumerate().map(move |(j, &y)| {
                let z = if i == j && raised.contains(&i) {
                    top
                } else {
                    0.
                };
                Point3::new(x, y, z)
            })
        })
        .collect();
    let (patch, domain) = whole_patch(
        golf_core::nurbs::SplineSurface::new(knots(), knots(), points, None)
            .expect("a cubic patch"),
    );
    let plane = placed(Surface::Plane(Plane), Isometry3::IDENTITY);
    let square = rectangle(
        golf_spaces::Point2::new(1., 1.),
        golf_spaces::Point2::new(9., 9.),
    );
    let face = |surface, domain| FaceGeometry {
        trim_precision: None,
        surface,
        domain: golf_core::geometry::DomainRef::Borrowed(domain),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let found = segments(
        face_face(
            face(plane.borrowed(), &square),
            face(patch.borrowed(), &domain),
            TOLERANCE,
        )
        .expect("the faces meet"),
    );
    let mut round = found
        .iter()
        .map(|s| {
            let p = s.point(0.);
            ((p.x > 5.), s.closed, s.complete, s.apart)
        })
        .collect::<Vec<_>>();
    round.sort_by_key(|r| r.0);
    let bound = Some(-0.5 * TOLERANCE);
    assert_eq!(
        round,
        vec![(false, true, true, bound), (true, true, true, bound)]
    );
}

#[test]
fn a_patch_collapsed_to_a_curve_meets_a_plane_it_does_not_reach_in_nothing() {
    // Both rows of the net are the segment from (0, 0, 0) to (1, 0, 0), so the patch is that
    // segment, which never reaches the plane z = 1.
    let row = [Point3::new(0., 0., 0.), Point3::new(1., 0., 0.)];
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid");
    let nurbs =
        golf_core::nurbs::SplineSurface::new(knots.clone(), knots, [row, row].concat(), None)
            .expect("a bilinear net");
    let segment = placed(
        Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs)),
        Isometry3::IDENTITY,
    );
    let above = placed(Surface::Plane(Plane), Isometry3::translation(0., 0., 1.));
    let found = surfaces(&segment, &above, &around(), TOLERANCE);
    assert!(found.branches.is_empty(), "{found:?}");
    assert!(!found.coincident && !found.touching, "{found:?}");
}

#[test]
fn a_cubic_patch_collapsed_to_a_curve_meets_a_plane_in_nothing_and_stops() {
    let row = [
        (
            -0.12094986561989246,
            0.09324685062493598,
            -0.06233849583736287,
        ),
        (
            -0.08062315557452955,
            0.9282967634697731,
            0.04564117883281603,
        ),
        (0.0907295473876853, 1.8927482151090946, -0.31727403767989454),
        (0.15165857650601017, 3.140969850011507, -0.3669884085703575),
        (
            -0.17574300490527195,
            3.980980815068972,
            -0.29877240847016695,
        ),
        (
            -0.15124630061648656,
            5.161389824136252,
            -0.18768198675766307,
        ),
    ]
    .map(|(x, y, z)| Point3::new(x, y, z));
    let (u0, u1) = (1.0506730969578157, 2.876782950627449);
    let (v0, v1) = (-0.9090677072043278, 1.3890786399216282);
    let u = golf_core::nurbs::KnotVector::new(vec![u0, u0, u1, u1], 1, false).expect("valid");
    let v = golf_core::nurbs::KnotVector::new(
        vec![
            v0,
            v0,
            v0,
            v0,
            0.5271508286454014,
            0.9239097553423903,
            v1,
            v1,
            v1,
            v1,
        ],
        3,
        false,
    )
    .expect("valid");
    let nurbs =
        golf_core::nurbs::SplineSurface::new(u, v, [row, row].concat(), None).expect("a net");
    let curve = placed(
        Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs)),
        Isometry3::IDENTITY,
    );
    let plane = plane_through(
        Point3::new(3.0569023894855345, -2.64625934858104, 3.0032102379903236),
        Vector3::new(0.6002809028695089, 0.45994117525134426, -0.5923341153936383).normalize(),
    );
    let around_curve = Aabb::around(row.into_iter());
    let bounds = around_curve.grown(0.05 * (around_curve.max - around_curve.min).length());
    let found = surfaces(&curve, &plane, &bounds, 5e-9);
    assert!(found.branches.is_empty(), "{found:?}");
}

#[test]
fn shallow_parabola_crossings_and_tangent_are_independent_of_placement() {
    let knots = golf_core::nurbs::KnotVector::bezier(2).expect("quadratic Bezier knots");
    for depth in [0., 5e-8_f64] {
        // x = t - 1/2, z = x² - depth.
        let points =
            [(-0.5, 0.25), (0., -0.25), (0.5, 0.25)].map(|(x, z)| Point3::new(x, 0., z - depth));
        let spline = golf_core::nurbs::Spline::new(knots.clone(), points.to_vec(), None)
            .expect("quadratic parabola");
        let curve = golf_core::geometry::Curve::Nurbs(
            golf_core::geometry::NurbsCurve::new(spline).expect("finite curve"),
        );
        for x in [0., 1e6] {
            let placement = Isometry3::translation(x, 0., x);
            let path = golf_core::geometry::SpaceCurve::free(
                curve.clone(),
                golf_spaces::Rigid::new(placement).expect("finite placement"),
            );
            let plane = placed(Surface::Plane(Plane), placement);
            let meetings = point_meetings(&path, (0., 1.), &plane, 1e-7);
            if depth == 0. {
                assert_eq!(meetings.len(), 1);
                assert!(meetings[0].touching);
                assert!((meetings[0].t - 0.5).abs() <= golf_spaces::rounding::of(1.));
            } else {
                assert_eq!(meetings.len(), 2);
                for (meeting, t) in meetings
                    .iter()
                    .zip([0.5 - depth.sqrt(), 0.5 + depth.sqrt()])
                {
                    assert!(!meeting.touching);
                    assert!((meeting.t - t).abs() <= golf_spaces::rounding::of(1.));
                }
            }
        }
    }
}

fn quadratic_path(scale: f64, depth: f64, frame: Isometry3) -> golf_core::geometry::SpaceCurve {
    let knots = golf_core::nurbs::KnotVector::bezier(2).expect("quadratic knots");
    let points = [(-0.5, 0.25), (0., -0.25), (0.5, 0.25)]
        .map(|(x, z)| frame * Point3::new(scale * x, 0., z - depth));
    let spline =
        golf_core::nurbs::Spline::new(knots, points.to_vec(), None).expect("quadratic spline");
    golf_core::geometry::SpaceCurve::free(
        golf_core::geometry::Curve::Nurbs(
            golf_core::geometry::NurbsCurve::new(spline).expect("finite spline"),
        ),
        golf_spaces::Rigid::IDENTITY,
    )
}

#[test]
fn a_rotated_parabola_touches_once_at_its_midpoint() {
    let frame = Isometry3::from_parts(
        Vector3::new(37., -23., 19.),
        golf_spaces::Rotation3::from_rotation_y(0.71)
            * golf_spaces::Rotation3::from_rotation_x(0.39),
    );
    let path = quadratic_path(1., 0., frame);
    let hits = point_meetings(&path, (0., 1.), &placed(Surface::Plane(Plane), frame), 1e-7);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(
        hits[0].touching && (hits[0].t - 0.5).abs() < 1e-12,
        "{hits:?}"
    );
}

#[test]
fn translated_controls_preserve_both_crossings_of_a_shallow_dip() {
    let frame = Isometry3::translation(1e6, 0., 1e6);
    let path = quadratic_path(1., 5e-8, frame);
    let hits = point_meetings(&path, (0., 1.), &placed(Surface::Plane(Plane), frame), 1e-7);
    assert_eq!(hits.len(), 2, "{hits:?}");
    for (hit, sign) in hits.iter().zip([-1., 1.]) {
        assert!(
            !hit.touching && (hit.t - 0.5 - sign * 5e-8_f64.sqrt()).abs() < 1e-6,
            "{hits:?}"
        );
    }
}

#[test]
fn stretching_a_parabola_along_the_plane_preserves_both_crossings() {
    let path = quadratic_path(1e7, 5e-8, Isometry3::IDENTITY);
    let hits = point_meetings(
        &path,
        (0., 1.),
        &placed(Surface::Plane(Plane), Isometry3::IDENTITY),
        1e-7,
    );
    assert_eq!(hits.len(), 2, "{hits:?}");
    for (hit, sign) in hits.iter().zip([-1., 1.]) {
        assert!(
            !hit.touching && (hit.t - 0.5 - sign * 5e-8_f64.sqrt()).abs() < 1e-12,
            "{hits:?}"
        );
    }
}

#[test]
fn a_meeting_in_distant_frames_lies_on_the_original_curve() {
    let path = quadratic_path(1., 0., Isometry3::translation(0.3, 0., 0.));
    let plane = placed(
        Surface::Plane(Plane),
        Isometry3::translation(2_f64.powi(50), 0., 0.),
    );
    let hits = point_meetings(&path, (0., 1.), &plane, 1e-7);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].point, path.point(Umm(hits[0].t)));
}

#[test]
fn opposed_projection_feet_at_the_axis_give_one_distance_minimum() {
    // Opposite sides of the cylinder give opposite normal feet where the curve crosses its axis.
    let radius = 5e-8;
    let cylinder = placed(
        Surface::Cylinder(Cylinder::new(radius).expect("positive radius")),
        Isometry3::IDENTITY,
    );
    let path = quadratic_path(1., 0., Isometry3::IDENTITY);
    let hits = point_meetings(&path, (0., 1.), &cylinder, 2. * radius);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].touching, "{hits:?}");
    assert!((hits[0].point.x.abs() - radius).abs() < 1e-12, "{hits:?}");
}

#[test]
fn a_shallow_dip_has_two_roots_and_one_boundary_seed_within_the_section_tolerance() {
    let (patch, domain) = flat_patch();
    let leaves = golf_core::geometry::face_leaves(&patch.geometry, &domain);
    let parts = golf_core::geometry::FaceLeafParts::new(&patch.geometry, &leaves)
        .expect("a patch has leaves");
    let tolerance = 1e-7;
    for (depth, seed_count) in [(tolerance / 2., 1), (2. * tolerance, 2)] {
        let path = quadratic_path(1., depth, Isometry3::translation(0.5, 0.5, 0.));
        let roots =
            golf_core::intersect::curve_surface_near(&path, (0., 1.), &patch, &parts, tolerance);
        let seeds =
            golf_core::intersect::section_seeds_near(&path, (0., 1.), &patch, &parts, tolerance);
        assert_eq!(roots.len(), 2, "{roots:?}");
        assert!(roots.iter().all(|m| !m.touching));
        let full = golf_core::intersect::section_events(&path, (0., 1.), &patch, tolerance);
        assert_eq!(full.len(), seed_count, "{full:?}");
        assert!(full.iter().all(|m| {
            m.as_point()
                .is_some_and(|p| p.touching == (seed_count == 1))
        }));
        assert_eq!(seeds.len(), seed_count, "{seeds:?}");
        assert!(seeds.iter().all(|m| m.touching == (seed_count == 1)));
    }
}

#[test]
fn an_exact_translation_in_the_controls_preserves_a_resolved_dip() {
    let depth = 2_f64.powi(-25);
    for z in [0., 2_f64.powi(24)] {
        let frame = Isometry3::translation(0., 0., z);
        let path = quadratic_path(1., depth, frame);
        let hits = point_meetings(&path, (0., 1.), &placed(Surface::Plane(Plane), frame), 1e-7);
        assert_eq!(hits.len(), 2, "{hits:?}");
        for (hit, t) in hits.iter().zip([0.5 - depth.sqrt(), 0.5 + depth.sqrt()]) {
            assert!(!hit.touching && (hit.t - t).abs() < 1e-12, "{hit:?}");
        }
    }
}

#[test]
fn a_rotated_spline_crosses_a_plane_with_a_distant_tangential_origin() {
    let knots = golf_core::nurbs::KnotVector::bezier(1).expect("linear knots");
    let points = vec![Point3::new(0., 0., -0.01), Point3::new(0., 1., 0.01)];
    let spline = golf_core::nurbs::Spline::new(knots, points, None).expect("linear spline");
    let curve = SpaceCurve::free(
        golf_core::geometry::Curve::Nurbs(
            golf_core::geometry::NurbsCurve::new(spline).expect("finite spline"),
        ),
        golf_spaces::Rigid::new(Isometry3::from_rotation(golf_spaces::Rotation3::from_xyzw(
            0., 0.6, 0., 0.8,
        )))
        .expect("finite placement"),
    );
    let plane = placed(
        Surface::Plane(Plane),
        Isometry3::translation(2_f64.powi(50), 0., 0.),
    );
    let hits = point_meetings(&curve, (0., 1.), &plane, 1e-7);
    let [hit] = hits.as_slice() else {
        panic!("expected one crossing, got {hits:?}");
    };
    assert!(!hit.touching);
    assert_eq!(hit.t, 0.5);
    assert_eq!(hit.point, Point3::new(0., 0.5, 0.));
}

#[test]
fn crossings_on_a_short_knot_span_stay_separate_in_space() {
    let w = 2_f64.powi(-20);
    let depth = 2_f64.powi(-26);
    let a = 0.5 - w;
    let b = 0.5 + w;
    let knots =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., a, a, b, b, 1., 1., 1.], 2, false)
            .expect("three quadratic spans");
    let pts = [
        (0., 1. + 2. * a / w),
        (a / 2., 1. + a / w),
        (a, 1.),
        (0.5, -1.),
        (b, 1.),
        ((1. + b) / 2., 1. + a / w),
        (1., 1. + 2. * a / w),
    ]
    .map(|(t, z)| Point3::new(1e7 * (t - 0.5), 0., z - depth));
    let spline =
        golf_core::nurbs::Spline::new(knots, pts.to_vec(), None).expect("piecewise parabola");
    let path = golf_core::geometry::SpaceCurve::free(
        golf_core::geometry::Curve::Nurbs(
            golf_core::geometry::NurbsCurve::new(spline).expect("finite spline"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    let hits = point_meetings(
        &path,
        (0., 1.),
        &placed(Surface::Plane(Plane), Isometry3::IDENTITY),
        1e-7,
    );
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(hits.iter().all(|h| !h.touching));
    for (hit, t) in hits
        .iter()
        .zip([0.5 - w * depth.sqrt(), 0.5 + w * depth.sqrt()])
    {
        assert!((hit.t - t).abs() < 1e-15, "{hit:?}");
    }
}

/// The surface made by turning `profile`, in the plane of distance from the axis and height,
/// about the z axis moved to `at`.
fn revolution(profile: (Curve<Vector2>, Isometry2), at: Vector3) -> Placed<Surface> {
    placed(
        Surface::Revolution(Box::new(
            Revolution::new(profile.0, profile.1).expect("the profile is off the axis"),
        )),
        Isometry3::translation(at.x, at.y, at.z),
    )
}

/// The surface made by moving `profile`, in the plane z = 0, along z, moved to `at`.
fn extrusion(profile: (Curve<Vector2>, Isometry2), at: Vector3) -> Placed<Surface> {
    placed(
        Surface::Extrusion(Box::new(
            Extrusion::new(profile.0, profile.1).expect("an extrusion"),
        )),
        Isometry3::translation(at.x, at.y, at.z),
    )
}

fn line_profile(a: [f64; 2], b: [f64; 2]) -> (Curve<Vector2>, Isometry2) {
    let (line, isometry) = Line::between(&Point2::from(a), &Point2::from(b)).expect("a line");
    (Curve::Line(line), isometry)
}

fn circle_profile(centre: [f64; 2], radius: f64) -> (Curve<Vector2>, Isometry2) {
    (
        Curve::Circle(Circle::full(radius).expect("the radius is positive")),
        Isometry2::new(Vector2::from(centre), 0.),
    )
}

/// The radius of a circle branch.
fn radius_of(branch: &Branch) -> f64 {
    match branch {
        Branch::Circle { radius, .. } => *radius,
        _ => panic!("{branch:?} is not a circle"),
    }
}

#[test]
fn turned_lines_and_circles_meet_in_their_closed_forms() {
    let at = Vector3::new(0.3, -0.2, 0.7);
    let up = |z: f64| Point3::from(at) + Vector3::Z * z;
    // A tube of radius 0.5 round a circle of radius 2, and the plane a quarter above its middle:
    // circles of radius 2 ± √(0.5² - 0.25²).
    let torus = revolution(circle_profile([2., 0.], 0.5), at);
    let plane = revolution(line_profile([0.5, 0.25], [3., 0.25]), at);
    let found = surfaces(&torus, &plane, &around(), TOLERANCE);
    let mut circles = found.branches.iter().collect::<Vec<_>>();
    circles.sort_by(|a, b| radius_of(a).total_cmp(&radius_of(b)));
    let off = (0.5f64.powi(2) - 0.25f64.powi(2)).sqrt();
    assert_eq!(circles.len(), 2, "{found:?}");
    is_circle(circles[0], up(0.25), Vector3::Z, 2. - off);
    is_circle(circles[1], up(0.25), Vector3::Z, 2. + off);
    // The cone of radius 1 + z, from either end of its profile, and the sphere of radius 2 about
    // its axis: `(1 + z)² + z² = 4` where the radius is positive, at z = (√7 - 1) / 2.
    let sphere = revolution(circle_profile([0., 0.], 2.), at);
    let z = (7f64.sqrt() - 1.) / 2.;
    for (a, b) in [([1., 0.], [2., 1.]), ([2., 1.], [1., 0.])] {
        let cone = revolution(line_profile(a, b), at);
        let found = surfaces(&cone, &sphere, &around(), TOLERANCE);
        is_circle(one(&found), up(z), Vector3::Z, 1. + z);
    }
    // A unit cylinder and the plane 0.3 up: the unit circle there.
    let cylinder = revolution(line_profile([1., -1.], [1., 1.]), at);
    let plane = revolution(line_profile([0.5, 0.3], [3., 0.3]), at);
    let found = surfaces(&cylinder, &plane, &around(), TOLERANCE);
    is_circle(one(&found), up(0.3), Vector3::Z, 1.);
}

#[test]
fn moved_lines_and_circles_meet_in_their_closed_forms() {
    // A unit circle and the line x = 0.5, moved along z: lines along z at y = ±√0.75.
    let at = Vector3::new(0.3, -0.2, 0.7);
    let tube = extrusion(circle_profile([0., 0.], 1.), at);
    let wall = extrusion(line_profile([0.5, -3.], [0.5, 3.]), at);
    let found = surfaces(&tube, &wall, &around(), TOLERANCE);
    assert_eq!(found.branches.len(), 2, "{found:?}");
    for branch in &found.branches {
        let Branch::Line { origin, .. } = branch else {
            panic!("{branch:?} is not a line");
        };
        let y = 0.75f64.sqrt() * (origin.y - at.y).signum();
        is_line(
            branch,
            Point3::from(at) + Vector3::new(0.5, y, 0.),
            Vector3::Z,
        );
    }
}

#[test]
fn cylinders_as_cones_of_no_angle_touching_along_a_line_meet_along_it() {
    // Two cones of radius 1 and half angle 0 about z, 2 apart along x, all the way round and 3
    // high: they touch along x = 1, y = 0, and have no closed form, so they are marched. Across a
    // line where surfaces touch their gap grows with the square of the distance, so the ends are
    // checked to be on both surfaces at the ends' heights, not to be on the line.
    for shift in [Vector3::ZERO, Vector3::splat(1e6)] {
        let cone = |x: f64| {
            placed(
                Surface::Cone(golf_core::geometry::Cone::new(1., 0.).expect("a cone")),
                Isometry3::from_translation(Vector3::new(x, 0., 0.) + shift),
            )
        };
        let (a, b) = (cone(0.), cone(2.));
        let domain = rectangle(
            golf_spaces::Point2::new(0., 0.),
            golf_spaces::Point2::new(TAU, 3.),
        );
        let face = |surface| FaceGeometry {
            trim_precision: None,
            surface,
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let found = segments(
            face_face(face(a.borrowed()), face(b.borrowed()), TOLERANCE).expect("the faces meet"),
        );
        assert_eq!(found.len(), 1, "{found:?}");
        let mut ends = found[0].ends().map(|p| p - shift);
        ends.sort_by(|p, q| p.z.total_cmp(&q.z));
        for (end, height) in ends.into_iter().zip([0., 3.]) {
            assert!((end.z - height).abs() <= TOLERANCE, "{end:?}");
            for x in [0., 2.] {
                let off = ((end.x - x).hypot(end.y) - 1.).abs();
                assert!(off <= TOLERANCE, "{end:?}");
            }
        }
    }
}

#[test]
fn a_nurbs_sphere_touching_a_torus_along_a_circle_meets_it_all_the_way_round() {
    // The unit hemisphere above z = 0, and a torus about z whose tube circle has radius 2 at z = 1
    // and whose tube radius is √5 - 1, so that the tube reaches the sphere: they touch along the
    // circle towards (2, 0, 1), of radius 2 / √5 at z = 1 / √5. The NURBS has no closed form with
    // the torus, so they are marched.
    let (dome, _) = dome();
    let (major, height) = (2., 1.);
    let minor = 5f64.sqrt() - 1.;
    let torus = placed(
        Surface::Torus(Torus::new(major, minor).expect("the radii are valid")),
        Isometry3::from_translation(Vector3::new(0., 0., height)),
    );
    let bounds = Aabb {
        min: Vector3::new(-1.5, -1.5, -0.5),
        max: Vector3::new(1.5, 1.5, 1.5),
    };
    let found = surfaces(&dome, &torus, &bounds, TOLERANCE);
    assert_eq!(found.branches.len(), 1, "{found:?}");
    let Branch::Points { points, closed, .. } = &found.branches[0] else {
        panic!("the branch is marched");
    };
    assert!(closed, "{found:?}");
    for p in points {
        let from_tube = (p.x.hypot(p.y) - major).hypot(p.z - height) - minor;
        assert!((p.length() - 1.).abs() <= TOLERANCE, "{p:?}");
        assert!(from_tube.abs() <= TOLERANCE, "{p:?}");
    }
}

/// The points of each branch, which must all be traced.
fn branch_points(found: &golf_core::intersect::SurfaceIntersection) -> Vec<&[Point3]> {
    found
        .branches
        .iter()
        .map(|branch| match branch {
            Branch::Points { points, .. } => points.as_slice(),
            _ => panic!("{branch:?} is not traced"),
        })
        .collect()
}

#[test]
fn a_plane_across_a_spindle_torus_meets_it_in_two_circles() {
    // The spindle torus of major radius 1 and minor radius 2, and the plane 1 above its middle:
    // circles of radius 1 + √3 and, past the axis, √3 - 1. There is no closed form for a spindle,
    // so they are traced.
    let at = Vector3::new(0.3, -0.2, 0.7);
    let spindle = placed(
        Surface::Revolution(Box::new(
            Revolution::torus(1., 2.).expect("the radii are positive"),
        )),
        Isometry3::translation(at.x, at.y, at.z),
    );
    let plane = revolution(line_profile([0.5, 1.], [5., 1.]), at);
    let found = surfaces(&spindle, &plane, &around(), TOLERANCE);
    let mut radii = branch_points(&found)
        .into_iter()
        .map(|points| {
            let radius = (points[0] - Point3::from(at)).truncate().length();
            for p in points {
                let local = *p - Point3::from(at);
                assert!((local.z - 1.).abs() <= TOLERANCE, "{p:?}");
                assert!(
                    (local.truncate().length() - radius).abs() <= TOLERANCE,
                    "{p:?}"
                );
            }
            radius
        })
        .collect::<Vec<_>>();
    radii.sort_by(f64::total_cmp);
    let off = 3f64.sqrt();
    assert_eq!(radii.len(), 2, "{found:?}");
    assert!((radii[0] - (off - 1.)).abs() <= TOLERANCE, "{radii:?}");
    assert!((radii[1] - (off + 1.)).abs() <= TOLERANCE, "{radii:?}");
}

#[test]
fn a_plane_through_the_axis_of_a_spindle_torus_meets_it_in_two_crossing_circles() {
    // The spindle torus of major radius 1 and minor radius 2, and the plane y = 0 through its
    // axis: the circles of radius 2 about x = ±1, which cross on the axis at z = ±√3.
    let spindle = placed(
        Surface::Revolution(Box::new(
            Revolution::torus(1., 2.).expect("the radii are positive"),
        )),
        Isometry3::IDENTITY,
    );
    let plane = placed(
        Surface::Plane(Plane),
        Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_x(
            core::f64::consts::FRAC_PI_2,
        )),
    );
    let found = surfaces(&spindle, &plane, &around(), TOLERANCE);
    // Each branch is closed and on one of the circles, the first about x = -1.
    let mut centres = found
        .branches
        .iter()
        .map(|branch| {
            let Branch::Points { points, closed, .. } = branch else {
                panic!("{branch:?} is not traced");
            };
            assert!(closed, "{branch:?}");
            let x = [-1., 1.]
                .into_iter()
                .find(|x| {
                    (Vector2::new(points[0].x - x, points[0].z).length() - 2.).abs() <= TOLERANCE
                })
                .expect("the first point is on a circle");
            for p in points {
                assert!(p.y.abs() <= TOLERANCE, "{p:?}");
                assert!(
                    (Vector2::new(p.x - x, p.z).length() - 2.).abs() <= TOLERANCE,
                    "{p:?}"
                );
            }
            x
        })
        .collect::<Vec<_>>();
    centres.sort_by(f64::total_cmp);
    assert_eq!(centres, [-1., 1.]);
}

#[test]
fn hyperbola_arc_matches_branch_and_refuses_bad_ranges() {
    // A plane x = 2 cutting a cone of half-angle 45 degrees about the z axis (radius 1 at z = 0)
    // yields a hyperbola branch.
    let cone = placed(
        Surface::Cone(
            golf_core::geometry::Cone::new(1., core::f64::consts::FRAC_PI_4).expect("a cone"),
        ),
        Isometry3::IDENTITY,
    );
    let plane = placed(
        Surface::Plane(Plane),
        Isometry3::translation(2., 0., 0.)
            * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_y(
                core::f64::consts::FRAC_PI_2,
            )),
    );
    let found = surfaces(&cone, &plane, &around(), TOLERANCE);
    let hyperbola = found
        .branches
        .iter()
        .find_map(|b| match b {
            Branch::Hyperbola {
                centre,
                major,
                normal,
                radii,
                start,
            } => Some((*centre, *major, *normal, *radii, *start, b)),
            _ => None,
        })
        .expect("a hyperbola branch");
    let (centre, major, normal, radii, start, branch) = hyperbola;

    let spline =
        golf_core::intersect::hyperbola_arc((&centre, &major, &normal), radii, start, (-1.2, 1.4))
            .expect("increasing finite range builds a rational hyperbola arc");
    let (d0, d1) = spline.domain();
    for k in 0..=16 {
        let frac = k as f64 / 16.;
        let p = spline.point(d0 + (d1 - d0) * frac);
        assert!(
            from_surface(&cone, &p) <= TOLERANCE,
            "cone gap at {k}: {p:?}"
        );
        assert!(
            from_surface(&plane, &p) <= TOLERANCE,
            "plane gap at {k}: {p:?}"
        );
    }
    assert!(
        (spline.point(d0) - branch.point(-1.2)).length() <= ROUNDING,
        "start matches branch"
    );
    assert!(
        (spline.point(d1) - branch.point(1.4)).length() <= ROUNDING,
        "end matches branch"
    );

    // Non-increasing and non-finite ranges must fail with GeometryError.
    for bad in [
        (1., 1.),
        (2., 1.),
        (f64::NAN, 1.),
        (0., f64::INFINITY),
        (f64::NEG_INFINITY, 0.),
    ] {
        assert!(
            golf_core::intersect::hyperbola_arc((&centre, &major, &normal), radii, start, bad)
                .is_err(),
            "range {bad:?} must be refused"
        );
    }
}

#[test]
fn fit_branch_points_fits_surfaces_honours_ends_and_handles_negative_closed_start() {
    // Two crossing cylinders of different radii trace a closed Branch::Points curve.
    let cyl_z = placed(
        Surface::Cylinder(Cylinder::new(3.).expect("cylinder")),
        Isometry3::IDENTITY,
    );
    let cyl_x = placed(
        Surface::Cylinder(Cylinder::new(2.).expect("cylinder")),
        Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_y(
            core::f64::consts::FRAC_PI_2,
        )),
    );
    let found = surfaces(&cyl_z, &cyl_x, &around(), TOLERANCE);
    let branch = found
        .branches
        .iter()
        .find(|b| matches!(b, Branch::Points { closed: true, .. }))
        .expect("closed traced intersection branch");
    let (points, lengths) = match branch {
        Branch::Points {
            points, lengths, ..
        } => (points.as_slice(), lengths.as_slice()),
        _ => unreachable!(),
    };
    let period = branch.period().expect("closed branch has period");

    // Standard open sub-range with exact on-surface endpoints: curve stays within tolerance of
    // both cylinders, hits both endpoints, and produces pcurves for both curved surfaces.
    let i0 = points.len() / 6;
    let i1 = points.len() / 2;
    let (s0, s1) = (lengths[i0], lengths[i1]);
    let (p0, p1) = (points[i0], points[i1]);
    let fitted = golf_core::intersect::fit_branch_points(
        branch,
        (s0, s1),
        &cyl_z,
        &cyl_x,
        [Some(p0), Some(p1)],
        TOLERANCE,
    )
    .expect("fits open sub-range");
    assert!(fitted.met, "fit met tolerance: worst={}", fitted.worst);
    let placed_curve = golf_core::geometry::Placed::new(fitted.curve.clone(), fitted.isometry);
    let span = fitted.curve.span();
    assert!((placed_curve.point(golf_core::geometry::Umm(0.)) - p0).length() <= ROUNDING);
    assert!((placed_curve.point(golf_core::geometry::Umm(span)) - p1).length() <= ROUNDING);
    for k in 0..=16 {
        let u = span * k as f64 / 16.;
        let pt = placed_curve.point(golf_core::geometry::Umm(u));
        assert!(from_surface(&cyl_z, &pt) <= TOLERANCE, "cyl_z gap at {k}");
        assert!(from_surface(&cyl_x, &pt) <= TOLERANCE, "cyl_x gap at {k}");
    }
    assert!(fitted.pcurves[0].is_some() && fitted.pcurves[1].is_some());

    // Negative s0 wrapping across s = 0 on a closed branch with explicit ends must keep
    // intermediate points on the negative lap as well.
    let i_neg = points.len() * 4 / 5;
    let i_pos = points.len() / 5;
    let neg_s0 = lengths[i_neg] - period;
    let pos_s1 = lengths[i_pos];
    let (neg_p0, pos_p1) = (points[i_neg], points[i_pos]);
    let wrapped = golf_core::intersect::fit_branch_points(
        branch,
        (neg_s0, pos_s1),
        &cyl_z,
        &cyl_x,
        [Some(neg_p0), Some(pos_p1)],
        TOLERANCE,
    )
    .expect("fits wrapped negative-to-positive sub-range");
    assert!(
        wrapped.met,
        "wrapped fit met tolerance: worst={}",
        wrapped.worst
    );
    let wrapped_curve = golf_core::geometry::Placed::new(wrapped.curve.clone(), wrapped.isometry);
    let w_span = wrapped.curve.span();
    assert!((wrapped_curve.point(golf_core::geometry::Umm(0.)) - neg_p0).length() <= ROUNDING);
    assert!((wrapped_curve.point(golf_core::geometry::Umm(w_span)) - pos_p1).length() <= ROUNDING);
    // Verify the fitted curve takes the wrapped arc across s = 0 (passing through points[0] and
    // matching the short arc length) rather than the long way round the closed branch. The short
    // wrapped arc (0.4 * period) and opposite arc (0.6 * period) differ by 0.2 * period, so a 5%
    // period allowance accommodates chord discretization while ruling out the long way round.
    const WRAPPED_LEN_SHARE_TOL: f64 = 0.05;
    let expected_wrapped_len = pos_s1 - neg_s0;
    let fitted_wrapped_len: f64 = (0..64)
        .map(|k| {
            let a = wrapped_curve.point(golf_core::geometry::Umm(w_span * k as f64 / 64.));
            let b = wrapped_curve.point(golf_core::geometry::Umm(w_span * (k + 1) as f64 / 64.));
            (b - a).length()
        })
        .sum();
    assert!(
        (fitted_wrapped_len - expected_wrapped_len).abs() < WRAPPED_LEN_SHARE_TOL * period,
        "wrapped arc length {fitted_wrapped_len} should match expected {expected_wrapped_len} (period={period})"
    );
    let seam_u = wrapped_curve
        .project(&points[0], None)
        .expect("s = 0 point projects onto wrapped arc");
    assert!(
        (wrapped_curve.point(seam_u) - points[0]).length() <= TOLERANCE,
        "wrapped arc must pass through the s = 0 branch point"
    );
    let opp = points[points.len() / 2];
    let opp_dist = wrapped_curve
        .project(&opp, None)
        .map(|u| (wrapped_curve.point(u) - opp).length())
        .unwrap_or(f64::INFINITY);
    assert!(
        opp_dist > 1.,
        "wrapped arc must not take the opposite long way round (dist to midpoint = {opp_dist})"
    );
    for k in 0..=16 {
        let u = w_span * k as f64 / 16.;
        let pt = wrapped_curve.point(golf_core::geometry::Umm(u));
        assert!(
            from_surface(&cyl_z, &pt) <= TOLERANCE,
            "wrapped cyl_z gap at {k}"
        );
        assert!(
            from_surface(&cyl_x, &pt) <= TOLERANCE,
            "wrapped cyl_x gap at {k}"
        );
    }

    // Invalid tolerance and non-increasing range must be refused.
    assert!(
        golf_core::intersect::fit_branch_points(branch, (s0, s1), &cyl_z, &cyl_x, [None; 2], 0.)
            .is_err()
    );
    assert!(
        golf_core::intersect::fit_branch_points(
            branch,
            (s1, s0),
            &cyl_z,
            &cyl_x,
            [None; 2],
            TOLERANCE
        )
        .is_err()
    );
}
