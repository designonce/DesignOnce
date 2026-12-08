/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! `fillet_between`, from the fillets part of the contract in CONTRACT.md: the fillet between two
//! faces that need not share an edge, against closed forms.

use core::f64::consts::PI;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Ellipse;
use golf_core::geometry::Extrusion;
use golf_core::geometry::FrameMode;
use golf_core::geometry::Line;
use golf_core::geometry::Loft;
use golf_core::geometry::LoftSection;
use golf_core::geometry::Offset;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Revolution;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Torus;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::part::FaceKey;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::FilletArc;
use golf_ops::FilletBetween;
use golf_ops::FilletSection as Section;
use golf_ops::FilletSide as Side;
use golf_ops::OpError;
use golf_ops::fillet_between;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::rounding;

const TOLERANCE: f64 = golf_core::part::BASE_TOLERANCE;

/// A one-face sheet on the plane through `origin` with normal `normal` and `u` along `x_axis`,
/// over `[u0, v0, u1, v1]`, its normal the plane's.
fn plane(origin: Point3, normal: Vector3, x_axis: Vector3, rectangle: [f64; 4]) -> Part {
    let (plane, isometry) = Plane::about(origin, normal, x_axis).expect("a plane");
    let surface = Placed::new(
        Surface::Plane(plane),
        Rigid::new(isometry).expect("a finite placement"),
    );
    golf_ops::face_on_domain(surface, true, rectangle, TOLERANCE)
        .expect("a rectangle of a plane")
        .0
}

fn only_face(part: &Part) -> FaceKey {
    let faces = part.faces().map(|(k, _)| k).collect::<Vec<_>>();
    assert_eq!(faces.len(), 1);
    faces[0]
}

/// The face of `part` on a surface `keep` accepts.
fn face_on(part: &Part, keep: impl Fn(&Surface, Point3) -> bool) -> FaceKey {
    let found = part
        .faces()
        .filter(|(_, rec)| {
            let s = rec.surface_local();
            keep(s.geometry.as_ref(), s.isometry * Point3::ZERO)
        })
        .map(|(k, _)| k)
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 1);
    found[0]
}

fn options(radius: f64, sides: [Side; 2], section: Section) -> FilletBetween {
    FilletBetween {
        radius,
        sides,
        section,
        arc: FilletArc::Short,
    }
}

fn points(part: &Part) -> Vec<Point3> {
    part.vertices()
        .map(|(v, _)| {
            part.vertex_query(v)
                .expect("the vertex exists")
                .point()
                .expect("a placed vertex")
                .raw()
        })
        .collect()
}

/// Asserts `part`'s vertices are `expected`, each within the rounding of their size.
fn same_points(part: &Part, expected: &[Point3]) {
    let found = points(part);
    let bound = rounding::of(rounding::size_of(expected.iter().copied()));
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for e in expected {
        assert!(
            found.iter().any(|p| (p - e).length() <= bound),
            "no vertex at {e:?} in {found:?}"
        );
    }
}

/// Distance from the z axis and height of the middle of each edge of `part`.
fn edge_circles(part: &Part) -> Vec<(f64, f64)> {
    part.edges()
        .map(|(_, rec)| {
            let (from, to) = rec.range();
            let p = rec.curve_local().point(Umm((from.0 + to.0) / 2.));
            (p.truncate().length(), p.z)
        })
        .collect()
}

fn same_pairs(found: &[(f64, f64)], expected: &[(f64, f64)], size: f64) {
    let bound = rounding::of(size);
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for (r, z) in expected {
        assert!(
            found
                .iter()
                .any(|(fr, fz)| (fr - r).abs() <= bound && (fz - z).abs() <= bound),
            "no edge at radius {r} and height {z} in {found:?}"
        );
    }
}

/// The normal of `part`'s face at `p`, which is on it.
fn normal_at(part: &Part, face: FaceKey, p: Point3) -> Vector3 {
    part.face(face)
        .expect("the face exists")
        .surface_normal_at(golf_spaces::typed::Point::from_raw(p))
        .expect("the face has a normal there")
        .raw()
}

fn valid_sheet(part: &Part, sheets: usize) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(
        (
            part.sheets().count(),
            part.bodies().count(),
            part.faces().count()
        ),
        (sheets, 0, sheets)
    );
}

const SIDES: [[Side; 2]; 4] = [
    [Side::Front, Side::Front],
    [Side::Front, Side::Back],
    [Side::Back, Side::Front],
    [Side::Back, Side::Back],
];

/// Two crossing planes through the y axis, at angle `theta`, each 20 across and `length` along y,
/// from `from` to `to` along y for the second: z = 0 with normal z, and the plane along
/// (cos θ, 0, sin θ) with normal (sin θ, 0, −cos θ).
fn crossing(theta: f64, length: f64, [from, to]: [f64; 2]) -> (Part, Part) {
    let first = plane(
        Point3::ZERO,
        Vector3::Z,
        Vector3::X,
        [-10., 0., 10., length],
    );
    let along = Vector3::new(theta.cos(), 0., theta.sin());
    let normal = Vector3::new(theta.sin(), 0., -theta.cos());
    // The plane's v runs along normal × along, which is −y.
    let second = plane(Point3::ZERO, normal, along, [-10., -to, 10., -from]);
    (first, second)
}

#[test]
fn planes_at_several_angles_give_the_ball_in_each_quadrant() {
    let (r, length) = (1., 6.);
    for theta in [PI / 3., PI / 2., 2. * PI / 3., 5. * PI / 6.] {
        let (first, second) = crossing(theta, length, [0., length]);
        let (a, b) = (only_face(&first), only_face(&second));
        let nb = Vector3::new(theta.sin(), 0., -theta.cos());
        for sides in SIDES {
            let sign = sides.map(|s| match s {
                Side::Front => 1.,
                Side::Back => -1.,
            });
            // The centre is `sign[0] r` from z = 0 and `sign[1] r` from the second plane.
            let cz = sign[0] * r;
            let cx = (sign[1] * r + theta.cos() * cz) / theta.sin();
            let centre = Point3::new(cx, 0., cz);
            let contacts = [centre - Vector3::Z * cz, centre - nb * (sign[1] * r)];
            let expected = contacts
                .iter()
                .flat_map(|&p| [p, p + Vector3::Y * length])
                .collect::<Vec<_>>();
            for section in [Section::Circle, Section::Flat] {
                let (fillet, _) =
                    fillet_between(&first, a, &second, b, &options(r, sides, section))
                        .expect("the ball touches both planes");
                valid_sheet(&fillet, 1);
                same_points(&fillet, &expected);
                let face = only_face(&fillet);
                let surface = fillet.faces().next().expect("one face").1.surface_local();
                match (section, surface.geometry.as_ref()) {
                    (Section::Circle, Surface::Cylinder(c)) => {
                        assert!((c.radius() - r).abs() <= rounding::of(r));
                        // The centre is on the cylinder's axis.
                        let local = surface.isometry.inverse_transform_point(centre);
                        assert!(local.truncate().length() <= rounding::of(10.));
                    }
                    (Section::Flat, Surface::Plane(_)) => {}
                    (_, other) => panic!("a {section:?} fillet on {other:?}"),
                }
                let middle = contacts[0] + Vector3::Y * (length / 2.);
                let n = normal_at(&fillet, face, middle);
                // Agrees with the first plane's normal where they touch.
                assert!(n.dot(Vector3::Z) > 0., "{n:?} for {sides:?} at {theta}");
            }
        }
        // With the ball in front of both, the centre is r / sin(θ/2) along the bisector.
        let (fillet, _) = fillet_between(
            &first,
            a,
            &second,
            b,
            &options(r, [Side::Front; 2], Section::Circle),
        )
        .expect("the ball touches both planes");
        let bisector = Vector3::new((theta / 2.).cos(), 0., (theta / 2.).sin());
        let foot = r / (theta / 2.).tan();
        same_points(
            &fillet,
            &[
                Point3::new(foot, 0., 0.),
                Point3::new(foot, length, 0.),
                Point3::ZERO + (bisector * (r / (theta / 2.).sin())) - nb * r,
                Point3::ZERO + (bisector * (r / (theta / 2.).sin())) - nb * r + Vector3::Y * length,
            ],
        );
    }
}

#[test]
fn the_fillet_runs_only_where_both_faces_are() {
    let (first, second) = crossing(PI / 2., 10., [2., 8.]);
    let (fillet, _) = fillet_between(
        &first,
        only_face(&first),
        &second,
        only_face(&second),
        &options(1., [Side::Front; 2], Section::Circle),
    )
    .expect("the ball touches both planes");
    valid_sheet(&fillet, 1);
    same_points(
        &fillet,
        &[
            Point3::new(1., 2., 0.),
            Point3::new(1., 8., 0.),
            Point3::new(0., 2., 1.),
            Point3::new(0., 8., 1.),
        ],
    );
}

/// On a face whose normal is its surface's reversed, `Front` is the side the face's normal points
/// to: the fillet in front of the reversed plane is the one behind the plane, point for point, and
/// its normal agrees with the reversed face's.
#[test]
fn the_front_of_a_reversed_face_is_behind_its_surface() {
    let (r, length, theta) = (1., 6., PI / 3.);
    let (first, second) = crossing(theta, length, [0., length]);
    let (flat, isometry) = Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("a plane");
    let surface = Placed::new(
        Surface::Plane(flat),
        Rigid::new(isometry).expect("a finite placement"),
    );
    let reversed = golf_ops::face_on_domain(surface, false, [-10., 0., 10., length], TOLERANCE)
        .expect("a rectangle of a plane")
        .0;
    let sorted = |part: &Part| {
        let mut found = points(part);
        found.sort_by(|a, b| {
            a.x.total_cmp(&b.x)
                .then(a.y.total_cmp(&b.y))
                .then(a.z.total_cmp(&b.z))
        });
        found
    };
    // The ball is below z = 0, where it touches it at x = (r + r cos θ) / sin θ.
    let middle = Point3::new(r * (1. + theta.cos()) / theta.sin(), length / 2., 0.);
    for section in [Section::Circle, Section::Flat] {
        let fillet = |a: &Part, side: Side| {
            fillet_between(
                a,
                only_face(a),
                &second,
                only_face(&second),
                &options(r, [side, Side::Front], section),
            )
            .expect("the ball touches both planes")
            .0
        };
        let (behind, front) = (fillet(&first, Side::Back), fillet(&reversed, Side::Front));
        valid_sheet(&front, 1);
        assert_eq!(sorted(&front), sorted(&behind));
        let n = normal_at(&behind, only_face(&behind), middle);
        assert!(n.dot(Vector3::Z) > 0., "{n:?}");
        let n = normal_at(&front, only_face(&front), middle);
        assert!(n.dot(Vector3::Z) < 0., "{n:?}");
    }
}

/// Both parts turned and moved by a million: the fillet is where the unmoved parts' is, moved.
#[test]
fn a_fillet_between_placed_parts_is_placed_with_them() {
    let (r, length, theta) = (1., 6., PI / 3.);
    let (first, second) = crossing(theta, length, [0., length]);
    let at = Isometry3::from_parts(
        Vector3::new(1e6, -1e6, 1e6),
        golf_spaces::Rotation3::from_rotation_x(0.7) * golf_spaces::Rotation3::from_rotation_z(0.3),
    );
    let moved = |part: &Part| {
        let (mut moved, _) = part.fork().expect("the part forks");
        moved
            .edit(|op| op.move_by(&at))
            .expect("the movement is rigid");
        moved
    };
    let (far_first, far_second) = (moved(&first), moved(&second));
    for section in [Section::Circle, Section::Flat] {
        let fillet = |a: &Part, b: &Part| {
            fillet_between(
                a,
                only_face(a),
                b,
                only_face(b),
                &options(r, [Side::Front, Side::Back], section),
            )
            .expect("the ball touches both planes")
            .0
        };
        let (near, far) = (fillet(&first, &second), fillet(&far_first, &far_second));
        valid_sheet(&far, 1);
        let expected = points(&near)
            .into_iter()
            .map(|p| at.transform_point(p))
            .collect::<Vec<_>>();
        same_points(&far, &expected);
    }
}

/// A cone of half angle 45° or −45° about z, its radius `radius` at z = 0, from z = 0 to `height`
/// and `turn` radians round.
fn cone(radius: f64, half_angle: f64, height: f64, turn: f64) -> Part {
    let cone = golf_core::geometry::Cone::new(radius, half_angle).expect("a cone");
    sheet_on(Surface::Cone(cone), [0., 0., turn * cone.u_scale(), height])
}

/// In a groove round z between the cones z = ρ − 4 and z = 6 − ρ, the ball of radius `R` touches
/// both at one height, `1 + R/√2`, and `R/√2` either side of ρ = 5: the flat fillet is the ring
/// of a plane between them, all round or over the part of a turn both cones have, its loops
/// running round it either way as its normal agrees with the first face's.
#[test]
fn a_flat_fillet_in_a_groove_is_a_ring_of_a_plane() {
    const R: f64 = 0.5;
    let reach = R / 2_f64.sqrt();
    let height = 1. + reach;
    for turn in [2. * PI, PI] {
        let inner = cone(4., PI / 4., 3., 2. * PI);
        let outer = cone(6., -PI / 4., 3., turn);
        let mut expected = vec![(5. - reach, height), (5. + reach, height)];
        if turn < 2. * PI {
            expected.extend([(5., height), (5., height)]);
        }
        for ((a, side_a), (b, side_b)) in [
            ((&inner, Side::Back), (&outer, Side::Front)),
            ((&outer, Side::Front), (&inner, Side::Back)),
        ] {
            let (fillet, _) = fillet_between(
                a,
                only_face(a),
                b,
                only_face(b),
                &options(R, [side_a, side_b], Section::Flat),
            )
            .expect("the ball touches both cones");
            valid_sheet(&fillet, 1);
            let (_, rec) = fillet.faces().next().expect("one face");
            assert!(matches!(
                rec.surface_local().geometry.as_ref(),
                Surface::Plane(_)
            ));
            same_pairs(&edge_circles(&fillet), &expected, 10.);
            let at = Point3::new(5. - reach, 0., height);
            let n = normal_at(&fillet, only_face(&fillet), at);
            let up = match side_a == Side::Front {
                true => n.z > 0.,
                false => n.z < 0.,
            };
            assert!(up, "{n:?} for {turn}");
        }
    }
}

/// In a groove opening towards z between the cones ρ = 5 + z and ρ = 7 − z, the ball of radius
/// `R` touches both at one radius, `6 − R/√2`, and at heights `1 ∓ R/√2`: the flat fillet is a
/// band of a cylinder, its axis either way along z as the first face is the lower or the upper.
#[test]
fn a_flat_fillet_in_a_groove_facing_the_axis_is_a_band_of_a_cylinder() {
    const R: f64 = 0.5;
    let reach = R / 2_f64.sqrt();
    let lower = cone(5., PI / 4., 2., 2. * PI);
    let upper = cone(7., -PI / 4., 2., 2. * PI);
    let expected = [(6. - reach, 1. - reach), (6. - reach, 1. + reach)];
    for (a, b) in [(&lower, &upper), (&upper, &lower)] {
        let (fillet, _) = fillet_between(
            a,
            only_face(a),
            b,
            only_face(b),
            &options(R, [Side::Back; 2], Section::Flat),
        )
        .expect("the ball touches both cones");
        valid_sheet(&fillet, 1);
        let (_, rec) = fillet.faces().next().expect("one face");
        let Surface::Cylinder(cylinder) = rec.surface_local().geometry.as_ref() else {
            panic!(
                "not a cylinder: {:?}",
                rec.surface_local().geometry.as_ref()
            );
        };
        assert!((cylinder.radius() - (6. - reach)).abs() <= rounding::of(10.));
        same_pairs(&edge_circles(&fillet), &expected, 10.);
    }
}

fn floor() -> Part {
    plane(Point3::ZERO, Vector3::Z, Vector3::X, [-10., -10., 10., 10.])
}

fn cylinder() -> (Part, FaceKey) {
    let part = golf_ops::cylinder(3., 5.).expect("a cylinder").0;
    let side = face_on(&part, |s, _| matches!(s, Surface::Cylinder(_)));
    (part, side)
}

#[test]
fn a_plane_across_a_cylinder_gives_a_torus_outside() {
    let floor = floor();
    let (cylinder, side) = cylinder();
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &cylinder,
        side,
        &options(1., [Side::Front; 2], Section::Circle),
    )
    .expect("the ball touches the floor and the cylinder");
    valid_sheet(&fillet, 1);
    let (_, rec) = fillet.faces().next().expect("one face");
    let surface = rec.surface_local();
    let Surface::Torus(torus) = surface.geometry.as_ref() else {
        panic!("not a torus: {:?}", surface.geometry.as_ref());
    };
    assert_eq!((torus.major_radius(), torus.minor_radius()), (4., 1.));
    assert!(
        (surface.isometry * Point3::ZERO - Point3::new(0., 0., 1.)).length() <= rounding::of(4.)
    );
    same_pairs(&edge_circles(&fillet), &[(4., 0.), (3., 1.)], 4.);
    let n = normal_at(&fillet, only_face(&fillet), Point3::new(4., 0., 0.));
    assert!(n.dot(Vector3::Z) > 0., "{n:?}");
}

/// How near an integrated area must be to its closed form, relative to it.
const AREA: f64 = 1e-9;

/// The ball of radius 1 on the floor against the cylinder of radius 3 is centred 4 from the axis
/// at height 1, and touches at (4, 0) and (3, 1) in distance from the axis and height. Mirrored,
/// the circle is about the foot, (3, 0), and the normal at the floor's contact is the floor's
/// reflected about the line between the contacts, towards the axis. By Pappus, an arc of radius
/// `a` about (`d`, `h`) from angle `from` to `to` turns into the area `2π a (d (to - from) + a
/// (sin to - sin from))`.
#[test]
fn a_mirrored_or_longer_arc_round_a_cylinder_is_a_torus_about_its_closed_form_circle() {
    let floor = floor();
    let (cylinder, side) = cylinder();
    let band = |d: f64, [from, to]: [f64; 2]| 2. * PI * (d * (to - from) + (to.sin() - from.sin()));
    let cases = [
        (FilletArc::Short, (4., 1.), [-PI, -PI / 2.], Vector3::Z),
        (FilletArc::Complement, (4., 1.), [-PI / 2., PI], Vector3::Z),
        (FilletArc::Mirror, (3., 0.), [0., PI / 2.], -Vector3::X),
        (
            FilletArc::MirrorComplement,
            (3., 0.),
            [PI / 2., 2. * PI],
            -Vector3::X,
        ),
    ];
    for (arc, (major, height), turn, towards) in cases {
        let (fillet, _) = fillet_between(
            &floor,
            only_face(&floor),
            &cylinder,
            side,
            &FilletBetween { arc, ..round(1.) },
        )
        .expect("the ball touches the floor and the cylinder");
        valid_sheet(&fillet, 1);
        let (face, rec) = fillet.faces().next().expect("one face");
        let surface = rec.surface_local();
        let Surface::Torus(torus) = surface.geometry.as_ref() else {
            panic!("{arc:?}: not a torus: {:?}", surface.geometry.as_ref());
        };
        assert_eq!((torus.major_radius(), torus.minor_radius()), (major, 1.));
        let origin = surface.isometry * Point3::ZERO;
        assert!(
            (origin - Point3::new(0., 0., height)).length() <= rounding::of(4.),
            "{arc:?}: {origin:?}"
        );
        same_pairs(&edge_circles(&fillet), &[(4., 0.), (3., 1.)], 4.);
        let area = fillet
            .face(face)
            .expect("the face")
            .area()
            .expect("a domain");
        let expected = band(major, turn);
        assert!(
            (area - expected).abs() <= AREA * expected,
            "{arc:?}: {area} not {expected}"
        );
        let n = normal_at(&fillet, face, Point3::new(4., 0., 0.));
        assert!((n - towards).length() <= rounding::of(4.), "{arc:?}: {n:?}");
    }
}

#[test]
fn a_flat_fillet_round_a_cylinder_is_a_cone() {
    let floor = floor();
    let (cylinder, side) = cylinder();
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &cylinder,
        side,
        &options(1., [Side::Front; 2], Section::Flat),
    )
    .expect("the ball touches the floor and the cylinder");
    valid_sheet(&fillet, 1);
    let (_, rec) = fillet.faces().next().expect("one face");
    assert!(matches!(
        rec.surface_local().geometry.as_ref(),
        Surface::Cone(_)
    ));
    same_pairs(&edge_circles(&fillet), &[(4., 0.), (3., 1.)], 4.);
}

/// The cylinder's side and its bottom, with the ball inside: a torus, or the arc turned where the
/// ball is no further from the axis than its radius.
#[test]
fn a_cylinders_bottom_and_side_give_a_torus_or_a_turned_arc_inside() {
    let (cylinder, side) = cylinder();
    let bottom = face_on(&cylinder, |s, o| {
        matches!(s, Surface::Plane(_)) && o.z == 0.
    });
    for (r, torus) in [(1., true), (2., false)] {
        let (fillet, _) = fillet_between(
            &cylinder,
            bottom,
            &cylinder,
            side,
            &options(r, [Side::Back; 2], Section::Circle),
        )
        .expect("the ball fits inside");
        valid_sheet(&fillet, 1);
        let (_, rec) = fillet.faces().next().expect("one face");
        match (torus, rec.surface_local().geometry.as_ref()) {
            (true, Surface::Torus(t)) => {
                assert_eq!((t.major_radius(), t.minor_radius()), (3. - r, r))
            }
            (false, Surface::Revolution(_)) => {}
            (_, other) => panic!("radius {r} gave {other:?}"),
        }
        same_pairs(&edge_circles(&fillet), &[(3. - r, 0.), (3., r)], 3.);
        // Agrees with the bottom's outward normal, −z.
        let n = normal_at(&fillet, only_face(&fillet), Point3::new(3. - r, 0., 0.));
        assert!(n.dot(Vector3::Z) < 0., "{n:?}");
    }
    let too_large = fillet_between(
        &cylinder,
        bottom,
        &cylinder,
        side,
        &options(4., [Side::Back; 2], Section::Circle),
    );
    assert_eq!(
        too_large.err(),
        Some(OpError::Invalid(
            "a fillet's ball is too large for a face's curvature"
        ))
    );
}

/// A plane along the cylinder's axis, 4.5 from it: the ball of radius 1 has its centre 3.5 from
/// the plane's foot on the axis and 4 from the axis, on two lines.
#[test]
fn a_plane_along_a_cylinder_gives_two_sheets() {
    let wall = plane(
        Point3::new(4.5, 0., 0.),
        -Vector3::X,
        Vector3::Y,
        [-5., -6., 5., 1.],
    );
    let (cylinder, side) = cylinder();
    let (fillet, _) = fillet_between(
        &wall,
        only_face(&wall),
        &cylinder,
        side,
        &options(1., [Side::Front; 2], Section::Circle),
    )
    .expect("the ball touches the wall and the cylinder");
    valid_sheet(&fillet, 2);
    let y = (4f64.powi(2) - 3.5f64.powi(2)).sqrt();
    let expected = [y, -y]
        .into_iter()
        .flat_map(|y| {
            [0., 5.]
                .into_iter()
                .flat_map(move |z| [Point3::new(4.5, y, z), Point3::new(3.5 * 0.75, y * 0.75, z)])
        })
        .collect::<Vec<_>>();
    same_points(&fillet, &expected);
}

#[test]
fn refuses_a_radius_that_is_not_positive() {
    let floor = floor();
    let (cylinder, side) = cylinder();
    for radius in [0., -1., f64::NAN, f64::INFINITY] {
        let result = fillet_between(
            &floor,
            only_face(&floor),
            &cylinder,
            side,
            &options(radius, [Side::Front; 2], Section::Circle),
        );
        assert_eq!(
            result.err(),
            Some(OpError::Invalid("a fillet needs a positive radius")),
            "{radius}"
        );
    }
}

#[test]
fn refuses_parallel_planes_too_far_apart_or_one_when_moved() {
    let floor = floor();
    for (height, expected) in [
        (10., "no ball of this radius touches both faces"),
        (2., "the two faces moved by the radius are one surface"),
    ] {
        let ceiling = plane(
            Point3::new(0., 0., height),
            -Vector3::Z,
            Vector3::X,
            [-10., -10., 10., 10.],
        );
        let result = fillet_between(
            &floor,
            only_face(&floor),
            &ceiling,
            only_face(&ceiling),
            &options(1., [Side::Front; 2], Section::Circle),
        );
        assert_eq!(result.err(), Some(OpError::Invalid(expected)), "{height}");
    }
}

/// A wall 5 from the axis of a cylinder of radius 3: the ball of radius 1 touches both only
/// where the moved faces touch.
#[test]
fn refuses_faces_whose_moved_surfaces_only_touch() {
    let wall = plane(
        Point3::new(5., 0., 0.),
        -Vector3::X,
        Vector3::Y,
        [-5., -6., 5., 1.],
    );
    let (cylinder, side) = cylinder();
    let result = fillet_between(
        &wall,
        only_face(&wall),
        &cylinder,
        side,
        &options(1., [Side::Front; 2], Section::Circle),
    );
    assert_eq!(
        result.err(),
        Some(OpError::Invalid(
            "the faces are tangent where the ball touches them"
        ))
    );
}

/// A ball of radius 1 on a plane 2 below the centre of a sphere of radius 3, outside the sphere:
/// its centre runs round a circle of radius √((3 + 1)² − (2 − 1)²) = √15, 1 above the plane.
#[test]
fn a_sphere_on_a_plane_gives_a_torus() {
    let sphere = golf_ops::sphere(3.).expect("a sphere").0;
    let ball = face_on(&sphere, |s, _| !matches!(s, Surface::Plane(_)));
    let below = plane(
        Point3::new(0., 0., -2.),
        Vector3::Z,
        Vector3::X,
        [-10., -10., 10., 10.],
    );
    let (fillet, _) = fillet_between(
        &below,
        only_face(&below),
        &sphere,
        ball,
        &options(1., [Side::Front; 2], Section::Circle),
    )
    .expect("the ball touches the plane and the sphere");
    valid_sheet(&fillet, 1);
    let (_, rec) = fillet.faces().next().expect("one face");
    let Surface::Torus(torus) = rec.surface_local().geometry.as_ref() else {
        panic!("not a torus: {:?}", rec.surface_local().geometry.as_ref());
    };
    let spine = 15f64.sqrt();
    assert!((torus.major_radius() - spine).abs() <= rounding::of(4.));
    assert_eq!(torus.minor_radius(), 1.);
    same_pairs(
        &edge_circles(&fillet),
        &[(spine, -2.), (spine * 0.75, -0.75)],
        4.,
    );
}

/// Steps along each face of a fillet, and along each edge, at which it is sampled.
const SAMPLES: usize = 16;

/// How far `p` is along unit `normal` from the plane through `origin` with that normal.
fn from_plane(p: Point3, origin: Point3, normal: Vector3) -> f64 {
    (p - origin).dot(normal)
}

/// How far `p` is from the line through `origin` along unit `axis`.
fn from_axis(p: Point3, origin: Point3, axis: Vector3) -> f64 {
    let e = p - origin;
    (e - axis * e.dot(axis)).length()
}

/// The centres of the ball along each pipe face of `part`, the origins of its sweep's frame,
/// after checking that each point of the face's surface across them is `r` from its centre.
fn ball_centres(part: &Part, r: f64) -> Vec<Point3> {
    part.faces()
        .flat_map(|(_, rec)| {
            let surface = rec.surface_local();
            let Surface::Sweep(sweep) = surface.geometry.as_ref() else {
                panic!("not a pipe: {:?}", surface.geometry.as_ref());
            };
            let [from, to] = sweep.range().map(|u| u.0);
            let isometry = surface.isometry;
            (0..=SAMPLES)
                .map(|k| {
                    let v = from + (to - from) * k as f64 / SAMPLES as f64;
                    let frame = sweep
                        .frame()
                        .derivatives::<1>(Umm(v))
                        .expect("the frame is defined over the sweep's range");
                    let centre = isometry * frame.origin[0];
                    for j in 0..SAMPLES {
                        let u = 2. * PI * r * j as f64 / SAMPLES as f64;
                        let p = isometry * sweep.point(golf_core::geometry::UVmm::new(u, v));
                        let error = ((p - centre).length() - r).abs();
                        assert!(error <= rounding::of(centre.length() + r), "{error}");
                    }
                    centre
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The points of each edge of `part` at its ends and [`SAMPLES`] steps along it.
fn edge_samples(part: &Part) -> Vec<Vec<Point3>> {
    part.edges()
        .map(|(_, rec)| {
            let (from, to) = rec.range();
            (0..=SAMPLES)
                .map(|k| {
                    let u = from.0 + (to.0 - from.0) * k as f64 / SAMPLES as f64;
                    rec.curve_local().point(Umm(u))
                })
                .collect()
        })
        .collect()
}

/// How many of `edges` lie on the surface whose signed distance is `distance`, within `bound`.
fn edges_on(edges: &[Vec<Point3>], distance: impl Fn(Point3) -> f64, bound: f64) -> usize {
    edges
        .iter()
        .filter(|points| points.iter().all(|&p| distance(p).abs() <= bound))
        .count()
}

/// The plane through (0, 0, `height`) with `normal`, `u` along x, over `[-10, 10]` in `v` and from
/// -10 to `reach` in `u`; and its unit normal.
fn tilted(height: f64, normal: Vector3, reach: f64) -> (Part, Vector3) {
    let face = plane(
        Point3::new(0., 0., height),
        normal,
        Vector3::X,
        [-10., -10., reach, 10.],
    );
    (face, normal.normalize())
}

/// Tilted to the cylinder's axis, the plane moved by the radius cuts the cylinder moved by the
/// radius in an ellipse: the fillet is the pipe about it, closed.
#[test]
fn a_tilted_plane_round_a_cylinder_gives_a_closed_pipe() {
    let r = 0.5;
    let (floor, up) = tilted(2., Vector3::new(0., 0.3, 1.), 10.);
    let origin = Point3::new(0., 0., 2.);
    let (cylinder, side) = cylinder();
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &cylinder,
        side,
        &options(r, [Side::Front; 2], Section::Circle),
    )
    .expect("the ball touches the plane and the cylinder all round");
    assert_eq!(fillet.validate(), Vec::<Issue>::new());
    assert_eq!((fillet.sheets().count(), fillet.faces().count()), (1, 2));
    // The ellipse is in closed form: the centres are on it to rounding.
    let bound = rounding::of(10.);
    for c in ball_centres(&fillet, r) {
        assert!((from_plane(c, origin, up) - r).abs() <= bound, "{c:?}");
        assert!(
            (from_axis(c, Point3::ZERO, Vector3::Z) - 3. - r).abs() <= bound,
            "{c:?}"
        );
    }
    // Each contact is two edges, one on each face, and the faces meet in two arcs.
    let edges = edge_samples(&fillet);
    assert_eq!(edges.len(), 6);
    let on_plane = edges_on(&edges, |p| from_plane(p, origin, up), TOLERANCE);
    let on_cylinder = edges_on(
        &edges,
        |p| from_axis(p, Point3::ZERO, Vector3::Z) - 3.,
        TOLERANCE,
    );
    assert_eq!((on_plane, on_cylinder), (2, 2));
    // The fillet's normal agrees with the plane's where it touches it.
    let touching = edges
        .iter()
        .find(|points| {
            points
                .iter()
                .all(|&p| from_plane(p, origin, up).abs() <= TOLERANCE)
        })
        .expect("an edge on the plane")[SAMPLES / 2];
    for (face, _) in fillet.faces() {
        assert!(normal_at(&fillet, face, touching).dot(up) > 0.);
    }
}

/// The same plane cut short at x = 1: the spine is an open arc of the ellipse, the pipe ends in
/// two arcs across it at x = 1, and so does each contact.
#[test]
fn a_plane_cut_short_gives_an_open_pipe() {
    let r = 0.5;
    let (floor, up) = tilted(2., Vector3::new(0., 0.3, 1.), 1.);
    let origin = Point3::new(0., 0., 2.);
    let (cylinder, side) = cylinder();
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &cylinder,
        side,
        &options(r, [Side::Front; 2], Section::Circle),
    )
    .expect("the ball touches the plane and the cylinder");
    valid_sheet(&fillet, 1);
    let bound = rounding::of(10.);
    for c in ball_centres(&fillet, r) {
        assert!((from_plane(c, origin, up) - r).abs() <= bound, "{c:?}");
        assert!(
            (from_axis(c, Point3::ZERO, Vector3::Z) - 3. - r).abs() <= bound,
            "{c:?}"
        );
    }
    let edges = edge_samples(&fillet);
    assert_eq!(edges.len(), 4);
    assert_eq!(
        edges_on(&edges, |p| from_plane(p, origin, up), TOLERANCE),
        1
    );
    let ends = points(&fillet);
    assert_eq!(ends.len(), 4);
    let on_plane = ends
        .iter()
        .filter(|p| from_plane(**p, origin, up).abs() <= TOLERANCE)
        .collect::<Vec<_>>();
    assert_eq!(on_plane.len(), 2);
    // The plane's contacts end on its edge at x = 1.
    for p in on_plane {
        assert!((p.x - 1.).abs() <= TOLERANCE, "{p:?}");
    }
}

/// The floor and a quarter of the elliptic wall with the arc mirrored: the ball's contacts are
/// `c - r z` and `c - r n`, `n` the wall's normal, so the reflected centre `c - r z - r n` is on
/// the floor at the wall's foot, and the pipe about it holds the contacts. Each end arc runs about
/// the reflected centre, the shorter way or, for the longer arc, the longer way.
#[test]
fn a_mirrored_arc_along_the_foot_of_a_wall_is_the_pipe_about_the_foot() {
    let r = 0.5;
    let floor = floor();
    let quarter = Ellipse::full(3., 2.).expect("an ellipse").period() / 4.;
    let wall = sheet_on(
        Extrusion::new(
            Curve::Ellipse(Ellipse::full(3., 2.).expect("an ellipse")),
            Isometry2::IDENTITY,
        )
        .expect("an extrusion")
        .into(),
        [0., 0., quarter, 5.],
    );
    let wall_face = only_face(&wall);
    let bound = TOLERANCE + rounding::of(10.);
    for (arc, long) in [
        (FilletArc::Mirror, false),
        (FilletArc::MirrorComplement, true),
    ] {
        let (fillet, _) = fillet_between(
            &floor,
            only_face(&floor),
            &wall,
            wall_face,
            &FilletBetween { arc, ..round(r) },
        )
        .expect("the ball touches the floor and the wall");
        valid_sheet(&fillet, 1);
        for mirrored in ball_centres(&fillet, r) {
            assert!(mirrored.z.abs() <= bound, "{arc:?}: {mirrored:?}");
            let off = from_surface(&wall, wall_face, mirrored);
            assert!(off <= bound, "{arc:?}: {mirrored:?} is {off} off the wall");
        }
        let edges = edge_samples(&fillet);
        assert_eq!(edges.len(), 4);
        let on_floor = |p: Point3| p.z.abs() <= bound;
        let on_wall = |p: Point3| from_surface(&wall, wall_face, p) <= bound;
        let ends = edges
            .iter()
            .filter(|points| !points.iter().all(|&p| on_floor(p) || on_wall(p)))
            .collect::<Vec<_>>();
        assert_eq!(ends.len(), 2, "{arc:?}");
        for points in ends {
            let (first, last) = (points[0], points[SAMPLES]);
            let [touching, other] = match on_floor(first) {
                true => [first, last],
                false => [last, first],
            };
            let mirrored = touching + (other - (touching + Vector3::Z * r));
            let bisector = ((touching - mirrored) + (other - mirrored)).normalize();
            let middle = match long {
                true => mirrored - bisector * r,
                false => mirrored + bisector * r,
            };
            let found = points[SAMPLES / 2];
            assert!(
                (found - middle).length() <= bound,
                "{arc:?}: {found:?} not {middle:?}"
            );
        }
    }
}

/// Round a cylinder from a tilted plane, the ball's centre `c` runs round the ellipse where the
/// plane moved by `r` cuts the cylinder of radius `3 + r`, touching the plane at `c - r n` and the
/// cylinder at `c` brought to radius 3. The mirrored circle is about the reflected centre, the sum
/// of the contacts less `c`, in the plane square to the ellipse's heading at `c`; those centres do
/// not run square to the planes, so the circles are not a pipe's about them.
#[test]
fn a_mirrored_arc_round_a_cylinder_from_a_tilted_plane_keeps_the_sections_of_the_ball() {
    let r = 0.5;
    let (floor, up) = tilted(2., Vector3::new(0., 0.3, 1.), 10.);
    let origin = Point3::new(0., 0., 2.);
    let (cylinder, side) = cylinder();
    // The offset of the circles' centres is fitted within a quarter of the tolerance.
    let fitted = TOLERANCE / 4.;
    let bound = rounding::of(10.);
    let mut leaning = 0_f64;
    for arc in [FilletArc::Mirror, FilletArc::MirrorComplement] {
        let (fillet, _) = fillet_between(
            &floor,
            only_face(&floor),
            &cylinder,
            side,
            &FilletBetween { arc, ..round(r) },
        )
        .expect("the mirrored circles hold the contacts");
        assert_eq!(fillet.validate(), Vec::<Issue>::new());
        assert_eq!((fillet.sheets().count(), fillet.faces().count()), (1, 2));
        for (_, rec) in fillet.faces() {
            let surface = rec.surface_local();
            let Surface::Sweep(sweep) = surface.geometry.as_ref() else {
                panic!("{arc:?}: not a sweep: {:?}", surface.geometry.as_ref());
            };
            let (base, _) = sweep.frame().shift().expect("a shifted frame");
            let [from, to] = sweep.range().map(|u| u.0);
            for k in 0..=SAMPLES {
                let v = from + (to - from) * k as f64 / SAMPLES as f64;
                let plain = base.derivatives::<1>(Umm(v)).expect("inside the range");
                let at = sweep.frame().derivatives::<2>(Umm(v)).expect("inside");
                let (c, heading) = (surface.isometry * plain.origin[0], plain.axes[2][0]);
                assert!((from_plane(c, origin, up) - r).abs() <= bound, "{c:?}");
                assert!((from_axis(c, Point3::ZERO, Vector3::Z) - 3. - r).abs() <= bound);
                let outward = Vector3::new(c.x, c.y, 0.).normalize();
                let ball = up.cross(outward).normalize();
                assert!(
                    heading.cross(ball).length() <= bound,
                    "{arc:?}: {heading:?}"
                );
                let [on_plane, on_cylinder] = [c - up * r, c - outward * r];
                let reflected = on_plane + (on_cylinder - c);
                let centre = surface.isometry * at.origin[0];
                assert!(
                    (centre - reflected).length() <= fitted,
                    "{arc:?}: {centre:?} not {reflected:?}"
                );
                for j in 0..SAMPLES {
                    let u = 2. * PI * r * j as f64 / SAMPLES as f64;
                    let p = surface.isometry * sweep.point(UVmm::new(u, v));
                    assert!(
                        (p - c).dot(heading).abs() <= bound,
                        "{arc:?}: off the section"
                    );
                    let off = ((p - reflected).length() - r).abs();
                    assert!(off <= fitted + bound, "{arc:?}: {p:?} is {off} off");
                }
                let along = at.origin[1].normalize();
                leaning = leaning.max(along.cross(heading).length());
            }
        }
        let edges = edge_samples(&fillet);
        let on_plane = edges_on(&edges, |p| from_plane(p, origin, up), TOLERANCE);
        let on_cylinder = edges_on(
            &edges,
            |p| from_axis(p, Point3::ZERO, Vector3::Z) - 3.,
            TOLERANCE,
        );
        assert_eq!((on_plane, on_cylinder), (2, 2), "{arc:?}");
    }
    // A pipe about the reflected centres would tilt its circles by the lean, moving their points
    // by up to `r` times it, far past the tolerance.
    assert!(r * leaning > 100. * TOLERANCE, "{leaning}");
}

/// Flat: the strip between the two contacts, all round.
#[test]
fn a_flat_fillet_round_a_tilted_plane_is_a_closed_strip() {
    let (floor, up) = tilted(2., Vector3::new(0., 0.3, 1.), 10.);
    let origin = Point3::new(0., 0., 2.);
    let (cylinder, side) = cylinder();
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &cylinder,
        side,
        &options(0.5, [Side::Front; 2], Section::Flat),
    )
    .expect("the ball touches the plane and the cylinder all round");
    valid_sheet(&fillet, 1);
    let (_, rec) = fillet.faces().next().expect("one face");
    assert!(matches!(
        rec.surface_local().geometry.as_ref(),
        Surface::Loft(_)
    ));
    let edges = edge_samples(&fillet);
    assert_eq!(edges.len(), 2);
    let on_plane = edges_on(&edges, |p| from_plane(p, origin, up), TOLERANCE);
    let on_cylinder = edges_on(
        &edges,
        |p| from_axis(p, Point3::ZERO, Vector3::Z) - 3.,
        TOLERANCE,
    );
    assert_eq!((on_plane, on_cylinder), (1, 1));
}

/// A cylinder of radius 1 along x through a cylinder of radius 3 along z: with the ball outside
/// both, its centre runs round two closed loops, each 3.5 from the first axis and 1.5 from the
/// second, which are marched.
#[test]
fn crossing_cylinders_give_two_closed_pipes() {
    let r = 0.5;
    let (pipe, isometry) =
        golf_core::geometry::Cylinder::about(Point3::new(-6., 0., 2.5), Vector3::X, Vector3::Z, 1.)
            .expect("a cylinder");
    let surface = Placed::new(
        Surface::Cylinder(pipe),
        Rigid::new(isometry).expect("a finite placement"),
    );
    let across = golf_ops::face_on_domain(surface, true, [0., 0., 2. * PI, 12.], TOLERANCE)
        .expect("a whole cylinder")
        .0;
    let (cylinder, side) = cylinder();
    let (fillet, _) = fillet_between(
        &cylinder,
        side,
        &across,
        only_face(&across),
        &options(r, [Side::Front; 2], Section::Circle),
    )
    .expect("the ball touches both cylinders");
    assert_eq!(fillet.validate(), Vec::<Issue>::new());
    assert_eq!((fillet.sheets().count(), fillet.faces().count()), (2, 4));
    let second = Point3::new(0., 0., 2.5);
    let bound = TOLERANCE + rounding::of(10.);
    for c in ball_centres(&fillet, r) {
        assert!(
            (from_axis(c, Point3::ZERO, Vector3::Z) - 3.5).abs() <= bound,
            "{c:?}"
        );
        assert!(
            (from_axis(c, second, Vector3::X) - 1.5).abs() <= bound,
            "{c:?}"
        );
    }
    let edges = edge_samples(&fillet);
    let on_first = edges_on(
        &edges,
        |p| from_axis(p, Point3::ZERO, Vector3::Z) - 3.,
        TOLERANCE,
    );
    let on_second = edges_on(&edges, |p| from_axis(p, second, Vector3::X) - 1., TOLERANCE);
    assert_eq!((edges.len(), on_first, on_second), (12, 4, 4));
}

/// The crossing cylinders with the arc mirrored, along the marched loops: each circle is about
/// the ball's centre `c` reflected about the line between its contacts, `c` brought to radius 3
/// from z and to radius 1 from the second axis, and the contacts are on its edges.
#[test]
fn a_mirrored_arc_between_crossing_cylinders_is_about_the_reflected_centres() {
    let r = 0.25;
    let (pipe, isometry) =
        golf_core::geometry::Cylinder::about(Point3::new(-6., 0., 2.5), Vector3::X, Vector3::Z, 1.)
            .expect("a cylinder");
    let surface = Placed::new(
        Surface::Cylinder(pipe),
        Rigid::new(isometry).expect("a finite placement"),
    );
    let across = golf_ops::face_on_domain(surface, true, [0., 0., 2. * PI, 12.], TOLERANCE)
        .expect("a whole cylinder")
        .0;
    let (cylinder, side) = cylinder();
    let (fillet, _) = fillet_between(
        &cylinder,
        side,
        &across,
        only_face(&across),
        &FilletBetween {
            arc: FilletArc::Mirror,
            ..round(r)
        },
    )
    .expect("the mirrored circles hold the contacts");
    assert_eq!(fillet.validate(), Vec::<Issue>::new());
    assert_eq!((fillet.sheets().count(), fillet.faces().count()), (2, 4));
    let second = Point3::new(0., 0., 2.5);
    let towards = |p: Point3, origin: Point3, axis: Vector3, radius: f64| {
        let e = p - origin;
        let radial = e - axis * e.dot(axis);
        p - radial * (1. - radius / radial.length())
    };
    for (_, rec) in fillet.faces() {
        let surface = rec.surface_local();
        let Surface::Sweep(sweep) = surface.geometry.as_ref() else {
            panic!("not a sweep: {:?}", surface.geometry.as_ref());
        };
        let (base, _) = sweep.frame().shift().expect("a shifted frame");
        let [from, to] = sweep.range().map(|u| u.0);
        for k in 0..=SAMPLES {
            let v = from + (to - from) * k as f64 / SAMPLES as f64;
            let c = surface.isometry * base.derivatives::<1>(Umm(v)).expect("inside").origin[0];
            let at = sweep.frame().derivatives::<1>(Umm(v)).expect("inside");
            let centre = surface.isometry * at.origin[0];
            let heading = base.derivatives::<1>(Umm(v)).expect("inside").axes[2][0];
            // The ball's centre nearest the path's, on both cylinders moved by `r`, and the
            // heading there, square to both normals.
            let ball = (0..64).fold(c, |q, _| {
                towards(
                    towards(q, Point3::ZERO, Vector3::Z, 3. + r),
                    second,
                    Vector3::X,
                    1. + r,
                )
            });
            let normals = [
                towards(ball, Point3::ZERO, Vector3::Z, 3. + r)
                    - towards(ball, Point3::ZERO, Vector3::Z, 3.),
                ball - towards(ball, second, Vector3::X, 1.),
            ];
            let tilt = heading
                .cross(normals[0].cross(normals[1]).normalize())
                .length();
            let reflected = towards(ball, Point3::ZERO, Vector3::Z, 3.)
                + (towards(ball, second, Vector3::X, 1.) - ball);
            // The offset is fitted within a quarter of the tolerance. The path's distance from the
            // ball's centre moves the circle's centre and each contact by at most that, and the
            // path's tilt from the heading moves each contact, `r` from the centre, by `r` times
            // it; the circle's points move by the tilt once more.
            let bound =
                TOLERANCE / 4. + 3. * (c - ball).length() + 2. * r * tilt + rounding::of(10.);
            assert!(
                (centre - reflected).length() <= bound,
                "{centre:?} not {reflected:?}"
            );
            for j in 0..SAMPLES {
                let u = 2. * PI * r * j as f64 / SAMPLES as f64;
                let p = surface.isometry * sweep.point(UVmm::new(u, v));
                assert!(
                    (p - c).dot(heading).abs() <= rounding::of(10.),
                    "off the section"
                );
                let off = ((p - reflected).length() - r).abs();
                assert!(off <= bound + r * tilt, "{p:?} is {off} off");
            }
        }
    }
    let edges = edge_samples(&fillet);
    let on_first = edges_on(
        &edges,
        |p| from_axis(p, Point3::ZERO, Vector3::Z) - 3.,
        TOLERANCE,
    );
    let on_second = edges_on(&edges, |p| from_axis(p, second, Vector3::X) - 1., TOLERANCE);
    assert_eq!((edges.len(), on_first, on_second), (12, 4, 4));
}

/// Inside a cylinder of radius 3, a ball of radius 1.5 on a plane tilted at 45° has its centre on
/// an ellipse whose least radius of curvature is 1.5 cos 45°.
#[test]
fn refuses_a_radius_not_below_the_spines_curvature() {
    let (floor, _) = tilted(0.5, Vector3::new(0., 1., 1.), 10.);
    let (cylinder, side) = cylinder();
    let result = fillet_between(
        &floor,
        only_face(&floor),
        &cylinder,
        side,
        &options(1.5, [Side::Front, Side::Back], Section::Circle),
    );
    assert_eq!(
        result.err(),
        Some(OpError::Unsupported(
            "a fillet whose radius is not below its spine's radius of curvature"
        ))
    );
}

/// How far `p` is from the surface of `face` of `part`, by projection onto it.
fn from_surface(part: &Part, face: FaceKey, p: Point3) -> f64 {
    let rec = part.face(face).expect("the face exists");
    let surface = rec.surface_local();
    let local = surface.isometry.inverse_transform_point(p);
    let uv = surface
        .geometry
        .as_ref()
        .project(&local, None)
        .expect("the point projects onto the surface");
    (surface.geometry.as_ref().point(uv) - local).length()
}

/// The share of the tolerance the contract gives each fit of a pipe: its path, the turning of the
/// path's ends and its contacts' pcurves; the placing of a contact in a circle's plane takes the
/// solver's share of it.
const FIT_SHARE: f64 = 0.25;

/// How many times the tolerance of the faces a pipe's tolerance, and how far its contacts are from
/// the faces, may be, as the contract gives it: twice the spine's distance from its contacts, which
/// is within the tolerance, and the fits.
const PIPE_TOLERANCES: f64 = 2. + 3. * FIT_SHARE + rounding::SOLVER_SHARE * FIT_SHARE;

/// Checks a round fillet of radius `r` between `faces`: `sheets` sheets, each ball centre `r` from
/// both faces' surfaces within the tolerance, each face's tolerance within [`PIPE_TOLERANCES`]
/// times the faces' and rounding, and `contacts` of its edges on each face within that.
fn rolls_between(
    fillet: &Part,
    r: f64,
    faces: [(&Part, FaceKey); 2],
    sheets: usize,
    contacts: usize,
) {
    assert_eq!(fillet.validate(), Vec::<Issue>::new());
    assert_eq!(
        (fillet.sheets().count(), fillet.bodies().count()),
        (sheets, 0)
    );
    let bound = TOLERANCE + rounding::of(10.);
    for c in ball_centres(fillet, r) {
        for (part, face) in faces {
            let error = (from_surface(part, face, c) - r).abs();
            assert!(error <= bound, "{c:?} is {error} off");
        }
    }
    let allowed = PIPE_TOLERANCES * TOLERANCE + rounding::of(10.);
    for (_, rec) in fillet.faces() {
        assert!(rec.tolerance() <= allowed, "{}", rec.tolerance());
    }
    let edges = edge_samples(fillet);
    for (part, face) in faces {
        assert_eq!(
            edges_on(&edges, |p| from_surface(part, face, p), allowed),
            contacts
        );
    }
}

/// A one-face sheet on `surface` over `[u0, v0, u1, v1]`, its normal the surface's.
fn sheet_on(surface: Surface, rectangle: [f64; 4]) -> Part {
    golf_ops::face_on_domain(
        Placed::new(surface, Rigid::IDENTITY),
        true,
        rectangle,
        TOLERANCE,
    )
    .expect("a face on the surface")
    .0
}

/// An ellipse of radii 3 and 2 about z, moved along z from `from` to `to`, as an extrusion.
fn elliptic_wall(from: f64, to: f64) -> Part {
    let ellipse = Ellipse::full(3., 2.).expect("an ellipse");
    let wall = Extrusion::new(Curve::Ellipse(ellipse), Isometry2::IDENTITY).expect("an extrusion");
    sheet_on(wall.into(), [0., from, ellipse.period(), to])
}

fn round(r: f64) -> FilletBetween {
    options(r, [Side::Front; 2], Section::Circle)
}

/// The ball runs all round the foot of an elliptic wall: a closed pipe of two faces.
#[test]
fn a_plane_and_an_extrusion_give_a_closed_pipe() {
    let floor = floor();
    let wall = elliptic_wall(0., 5.);
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &wall,
        only_face(&wall),
        &round(0.5),
    )
    .expect("the ball touches the floor and the wall all round");
    assert_eq!(fillet.faces().count(), 2);
    rolls_between(
        &fillet,
        0.5,
        [(&floor, only_face(&floor)), (&wall, only_face(&wall))],
        1,
        2,
    );
}

/// A cubic profile from (3, 0) out to x = 4 and back to (3, 3), turned all the way about z.
fn vase() -> Part {
    let nurbs = golf_core::nurbs::NurbsCurve::new(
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
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("a long profile");
    let span = profile.span();
    let turned = Revolution::new(Curve::Nurbs(profile), back).expect("clear of the axis");
    let u = 2. * PI * turned.u_scale();
    sheet_on(turned.into(), [0., 0., u, span])
}

#[test]
fn a_plane_and_a_revolution_of_a_curve_give_a_closed_pipe() {
    let floor = floor();
    let vase = vase();
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &vase,
        only_face(&vase),
        &round(0.5),
    )
    .expect("the ball touches the floor and the vase all round");
    rolls_between(
        &fillet,
        0.5,
        [(&floor, only_face(&floor)), (&vase, only_face(&vase))],
        1,
        2,
    );
}

/// A loft from a circle of radius 3 at z = 0 to an ellipse of radii 2 and 1.5 at z = 4, round.
fn round_loft() -> Part {
    let circle = Circle::full(3.).expect("a circle");
    let ellipse = Ellipse::full(2., 1.5).expect("an ellipse");
    let sections = vec![
        LoftSection {
            curve: Curve::Circle(circle),
            isometry: Rigid::IDENTITY,
            range: (0., circle.period()),
        },
        LoftSection {
            curve: Curve::Ellipse(ellipse),
            isometry: Rigid::new(Isometry3::translation(0., 0., 4.)).expect("a placement"),
            range: (0., ellipse.period()),
        },
    ];
    let loft = Loft::new(sections, vec![0., 4.], 2. * PI, true, None).expect("a loft");
    sheet_on(loft.into(), [0., 0., 2. * PI, 4.])
}

#[test]
fn a_plane_and_a_loft_give_a_closed_pipe() {
    let floor = floor();
    let loft = round_loft();
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &loft,
        only_face(&loft),
        &round(0.5),
    )
    .expect("the ball touches the floor and the loft all round");
    rolls_between(
        &fillet,
        0.5,
        [(&floor, only_face(&floor)), (&loft, only_face(&loft))],
        1,
        2,
    );
}

/// A loft through `count` circles about z of the unit sphere, at heights from -0.5 to 0.5, with
/// the cubic spline through them: near a zone of the sphere.
fn sphere_zone(count: usize) -> Part {
    let heights = (0..count)
        .map(|k| -0.5 + k as f64 / (count - 1) as f64)
        .collect::<Vec<_>>();
    sphere_zone_between(&heights)
}

/// A loft through the circles about z of the unit sphere at `heights`, increasing, with the cubic
/// spline through them.
fn sphere_zone_between(heights: &[f64]) -> Part {
    let sections = heights
        .iter()
        .map(|&z| {
            let circle = Circle::full((1. - z * z).sqrt()).expect("a circle");
            LoftSection {
                curve: Curve::Circle(circle),
                isometry: Rigid::new(Isometry3::translation(0., 0., z)).expect("a placement"),
                range: (0., circle.period()),
            }
        })
        .collect();
    let spline = golf_surfacing::loft_spline(heights).expect("the heights increase");
    let (lowest, highest) = (heights[0], heights[heights.len() - 1]);
    let loft = Loft::new(sections, heights.to_vec(), 2. * PI, true, spline).expect("a loft");
    sheet_on(loft.into(), [0., lowest, 2. * PI, highest])
}

/// A ball of 0.3 outside and inside a loft through nine circles of a sphere, and on a floor at
/// `z = -0.3`: the loft's offset is proven regular, and the ball's centre runs round the loft at
/// `z = 0`.
#[test]
fn a_plane_and_a_loft_through_many_sections_give_a_closed_pipe() {
    let r = 0.3;
    let floor = plane(
        Point3::new(0., 0., -r),
        Vector3::Z,
        Vector3::X,
        [-10., -10., 10., 10.],
    );
    let zone = sphere_zone(9);
    let faces = [(&zone, only_face(&zone)), (&floor, only_face(&floor))];
    for side in [Side::Front, Side::Back] {
        let options = options(r, [side, Side::Front], Section::Circle);
        let (fillet, _) = fillet_between(&zone, faces[0].1, &floor, faces[1].1, &options)
            .expect("the ball rolls round the loft on the floor");
        rolls_between(&fillet, r, faces, 1, 2);
        let bound = TOLERANCE + rounding::of(10.);
        for c in ball_centres(&fillet, r) {
            assert!(c.z.abs() <= bound, "{side:?}: {c:?}");
        }
    }
}

/// A flat fillet of 0.3 inside a loft through three circles of the unit sphere, at heights -0.2,
/// 0 and 0.2, on a floor at `z = -0.3`: one loft face all the way round, between the unit circle
/// at `z = 0` and the circle of radius 0.7 on the floor, whose box is theirs.
#[test]
fn a_flat_fillet_all_the_way_round_a_loft_has_the_box_of_its_contacts() {
    let r = 0.3;
    let zone = sphere_zone_between(&[-0.2, 0., 0.2]);
    let floor = floor_below(r);
    let options = options(r, [Side::Back, Side::Front], Section::Flat);
    let (fillet, _) = fillet_between(&zone, only_face(&zone), &floor, only_face(&floor), &options)
        .expect("the ball rolls round inside the loft on the floor");
    let (key, rec) = fillet.faces().next().expect("one face");
    assert!(matches!(
        rec.surface_local().geometry.as_ref(),
        Surface::Loft(_)
    ));
    let found = fillet
        .face(key)
        .expect("a face of the fillet")
        .tight_bounds_local()
        .expect("the face's box");
    let bound = rec.tolerance() + rounding::of(10.);
    for (found, expected) in [(found.min, [-1., -1., -r]), (found.max, [1., 1., 0.])] {
        let gap = (found - Vector3::from(expected)).abs().max_element();
        assert!(gap <= bound, "{found:?} against {expected:?}");
    }
}

/// A tube of radius `radius` about `path`, placed, with its frame.
fn tube(radius: f64, frame: SweepFrame) -> Part {
    let span = frame.path().geometry.span();
    let profile = golf_core::geometry::Pcurve::new(
        Circle::full(radius).expect("a radius").into(),
        Rigid::IDENTITY,
    );
    let sweep = Sweep::new(profile, Arc::new(frame), [Umm(0.), Umm(span)]).expect("a tube");
    let [lo, hi] = sweep.rectangle();
    sheet_on(sweep.into(), [lo.u(), lo.v(), hi.u(), hi.v()])
}

/// A tube of radius 0.5 round three quarters of a circle of radius 5, 0.8 above the floor: the
/// ball of radius 0.5 rolls along it on both sides.
#[test]
fn a_plane_and_a_sweep_along_an_arc_give_two_pipes() {
    let arc = Circle::new(5., 7.5 * PI).expect("three quarters of a circle");
    let frame = SweepFrame::analytic(
        Placed::new(
            Curve::Circle(arc),
            Rigid::new(Isometry3::translation(0., 0., 0.8)).expect("a placement"),
        ),
        Vector3::Z,
        FrameMode::RotationMinimizing,
    )
    .expect("a frame");
    let floor = floor();
    let tube = tube(0.5, frame);
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &tube,
        only_face(&tube),
        &round(0.5),
    )
    .expect("the ball touches the floor and the tube");
    rolls_between(
        &fillet,
        0.5,
        [(&floor, only_face(&floor)), (&tube, only_face(&tube))],
        2,
        2,
    );
}

/// A tube of radius 0.4 along a cubic 0.7 above the floor, its frame interpolated: the ball of
/// radius 0.3 rolls along it on both sides.
#[test]
fn a_plane_and_a_sweep_along_a_spline_give_two_pipes() {
    let nurbs = golf_core::nurbs::NurbsCurve::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("cubic knots"),
        vec![
            Point3::new(-4., 0., 0.7),
            Point3::new(-1., 2., 0.7),
            Point3::new(2., -2., 0.7),
            Point3::new(5., 0., 0.7),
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
        Placed::new(Curve::Nurbs(path), Rigid::new(back).expect("a placement")),
        &samples,
    )
    .expect("a frame");
    let floor = floor();
    let tube = tube(0.4, SweepFrame::interpolated(frame));
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &tube,
        only_face(&tube),
        &round(0.3),
    )
    .expect("the ball touches the floor and the tube");
    rolls_between(
        &fillet,
        0.3,
        [(&floor, only_face(&floor)), (&tube, only_face(&tube))],
        2,
        2,
    );
}

/// Half of the elliptic wall moved out by 0.5, as an offset: the ball rolls on it as on the wall
/// moved by 0.5 more than the radius.
#[test]
fn a_plane_and_an_offset_give_a_pipe_on_its_base_moved_by_both() {
    let ellipse = Ellipse::full(3., 2.).expect("an ellipse");
    let wall = Extrusion::new(Curve::Ellipse(ellipse), Isometry2::IDENTITY).expect("an extrusion");
    let half = [UVmm::new(0., 0.), UVmm::new(ellipse.period() / 2., 5.)];
    let options = golf_core::geometry::OffsetOptions {
        bases: golf_core::geometry::OffsetBases::Every,
        ..golf_core::geometry::OffsetOptions::default()
    };
    let base = Arc::new(Surface::from(wall));
    let moved = Offset::new(base.clone(), 0.5, half, &options).expect("regular");
    let floor = floor();
    let offset = sheet_on(
        moved.into(),
        [half[0].u(), half[0].v(), half[1].u(), half[1].v()],
    );
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &offset,
        only_face(&offset),
        &round(0.5),
    )
    .expect("the ball touches the floor and the offset");
    rolls_between(
        &fillet,
        0.5,
        [(&floor, only_face(&floor)), (&offset, only_face(&offset))],
        1,
        1,
    );
    let wall = sheet_on(
        base.as_ref().clone(),
        [half[0].u(), half[0].v(), half[1].u(), half[1].v()],
    );
    let bound = TOLERANCE + rounding::of(10.);
    for c in ball_centres(&fillet, 0.5) {
        let error = (from_surface(&wall, only_face(&wall), c) - 1.).abs();
        assert!(error <= bound, "{c:?} is {error} off");
    }
}

/// A wall along a quadratic whose curvature jumps at its middle knot.
#[test]
fn a_plane_and_a_nurbs_whose_curvature_jumps_give_a_pipe() {
    let net = golf_core::nurbs::NurbsSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false)
            .expect("two quadratic spans"),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        [(-4., 0.), (-1., 2.), (2., -1.), (5., 1.)]
            .into_iter()
            .flat_map(|(x, y)| [Point3::new(x, y, 0.), Point3::new(x, y, 4.)])
            .collect(),
        None,
    )
    .expect("a net");
    let floor = floor();
    let wall = sheet_on(
        Surface::from(golf_core::geometry::NurbsSurface::new(net)),
        [0., 0., 2., 1.],
    );
    let (fillet, _) = fillet_between(
        &floor,
        only_face(&floor),
        &wall,
        only_face(&wall),
        &round(0.5),
    )
    .expect("the ball touches the floor and the wall");
    rolls_between(
        &fillet,
        0.5,
        [(&floor, only_face(&floor)), (&wall, only_face(&wall))],
        1,
        1,
    );
}

/// The elliptic wall standing on a loft of two lines, a plane tilted along y.
#[test]
fn a_loft_and_an_extrusion_give_a_closed_pipe() {
    let line = Line::new(20.).expect("a line");
    let sections = [(-10., 0.), (10., 1.)]
        .map(|(y, z)| LoftSection {
            curve: Curve::Line(line),
            isometry: Rigid::new(Isometry3::translation(-10., y, z)).expect("a placement"),
            range: (0., 20.),
        })
        .to_vec();
    let loft = Loft::new(sections, vec![0., 1.], 20., false, None).expect("a loft");
    let ramp = sheet_on(loft.into(), [0., 0., 20., 1.]);
    let wall = elliptic_wall(-1., 5.);
    let (fillet, _) = fillet_between(
        &ramp,
        only_face(&ramp),
        &wall,
        only_face(&wall),
        &round(0.5),
    )
    .expect("the ball touches the ramp and the wall all round");
    rolls_between(
        &fillet,
        0.5,
        [(&ramp, only_face(&ramp)), (&wall, only_face(&wall))],
        1,
        2,
    );
}

/// Inside the elliptic wall, a ball wider than its least radius of curvature, 4/3, folds the wall
/// moved by it; a profile turned from a point on the axis has no normal there.
#[test]
fn says_why_a_face_cannot_be_moved() {
    let floor = floor();
    let wall = elliptic_wall(0., 5.);
    let inside = options(1.5, [Side::Front, Side::Back], Section::Circle);
    assert_eq!(
        fillet_between(&floor, only_face(&floor), &wall, only_face(&wall), &inside).err(),
        Some(OpError::Invalid(
            "a fillet's ball is too large for a face's curvature"
        ))
    );
    let nurbs = golf_core::nurbs::NurbsCurve::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("cubic knots"),
        vec![
            Point2::new(0., 3.),
            Point2::new(4., 2.),
            Point2::new(4., 1.),
            Point2::new(3., 0.),
        ],
        None,
    )
    .expect("a cubic");
    let (profile, back) =
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("a long profile");
    let span = profile.span();
    let turned = Revolution::new(Curve::Nurbs(profile), back).expect("a revolution");
    let u = 2. * PI * turned.u_scale();
    let dome = sheet_on(turned.into(), [0., 0., u, span]);
    assert_eq!(
        fillet_between(
            &floor,
            only_face(&floor),
            &dome,
            only_face(&dome),
            &round(0.5)
        )
        .err(),
        Some(OpError::Invalid(
            "a fillet on a face whose parameters do not run across each other everywhere"
        ))
    );
}

/// Inside the elliptic wall, whose greatest radius of curvature is 4.5, a ball of radius 5 turns
/// the wall moved by it over everywhere, which leaves it regular: refused at the wall, flat or
/// round.
#[test]
fn refuses_a_ball_wider_than_every_radius_of_curvature_of_a_face() {
    let floor = floor();
    let wall = elliptic_wall(0., 12.);
    for section in [Section::Flat, Section::Circle] {
        let inside = options(5., [Side::Front, Side::Back], section);
        assert_eq!(
            fillet_between(&floor, only_face(&floor), &wall, only_face(&wall), &inside).err(),
            Some(OpError::Invalid(
                "a fillet's ball is too large for a face's curvature"
            )),
            "{section:?}"
        );
    }
}

/// A quarter turn about z of the torus of radii 1 and 0.5, within 30° of its outer equator. From
/// inside the tube its radii of curvature are 0.5 across and 1.5 to 1.655 round the axis.
fn torus_wall(same_sense: bool) -> Part {
    let torus = Torus::new(1., 0.5).expect("a ring torus");
    let surface = Placed::new(Surface::Torus(torus), Rigid::IDENTITY);
    let tube = 0.5 * core::f64::consts::FRAC_PI_6;
    let rectangle = [0., -tube, core::f64::consts::FRAC_PI_2, tube];
    golf_ops::face_on_domain(surface, same_sense, rectangle, TOLERANCE)
        .expect("a rectangle of a torus")
        .0
}

/// The plane `z = -radius` facing up, so that a ball on it is centred at `z = 0`.
fn floor_below(radius: f64) -> Part {
    plane(
        Point3::new(0., 0., -radius),
        Vector3::Z,
        Vector3::X,
        [-10., -10., 10., 10.],
    )
}

/// Inside the torus wall, a ball wider than both of its radii of curvature everywhere turns the
/// wall moved by it over both ways, which leaves its normal as it was: refused at the wall, flat
/// or round, and on a reversed face from its front. A ball on the convex side is taken.
#[test]
fn refuses_a_ball_wider_than_both_radii_of_curvature_of_a_face() {
    let message = Some(OpError::Invalid(
        "a fillet's ball is too large for a face's curvature",
    ));
    for (same_sense, inside) in [(true, Side::Back), (false, Side::Front)] {
        let wall = torus_wall(same_sense);
        for radius in [1.55, 1.7, 2., 3.] {
            let floor = floor_below(radius);
            for section in [Section::Flat, Section::Circle] {
                let options = options(radius, [Side::Front, inside], section);
                let result =
                    fillet_between(&floor, only_face(&floor), &wall, only_face(&wall), &options);
                assert_eq!(result.err(), message, "{same_sense} {radius} {section:?}");
            }
        }
    }
    for (same_sense, outside) in [(true, Side::Front), (false, Side::Back)] {
        let wall = torus_wall(same_sense);
        let floor = floor_below(1.);
        for section in [Section::Flat, Section::Circle] {
            let options = options(1., [Side::Front, outside], section);
            fillet_between(&floor, only_face(&floor), &wall, only_face(&wall), &options)
                .unwrap_or_else(|e| panic!("{same_sense} {section:?}: {e}"));
        }
    }
}

/// Near a torus's inner equator its surface is a saddle, with radii of curvature 0.5 on each side.
/// Moved 0.7 away from the axis, past the tube's centre, the offset is a convex face of radii 0.2
/// and 1.2. A ball on its back wider than 1.2 moves it past the axis: past one radius of the torus
/// as the face is, but past both of the face's own, so it is refused; so is one past 0.2 only.
#[test]
fn refuses_a_ball_wider_than_both_radii_of_curvature_of_an_offset_of_a_saddle() {
    let torus = Torus::new(1., 0.5).expect("a ring torus");
    // The torus's parameters are lengths: its inner equator is at `v = 0.5 π`.
    let range = [
        UVmm::new(0., PI / 2. - 0.1),
        UVmm::new(PI / 2., PI / 2. + 0.1),
    ];
    let every = golf_core::geometry::OffsetOptions {
        bases: golf_core::geometry::OffsetBases::Every,
        ..golf_core::geometry::OffsetOptions::default()
    };
    let moved = Offset::new(Arc::new(Surface::Torus(torus)), -0.7, range, &every)
        .expect("regular past the tube's centre");
    assert_eq!(
        moved.turned_over(),
        Ok(golf_core::geometry::TurnedOver::One)
    );
    let face = sheet_on(
        moved.into(),
        [range[0].u(), range[0].v(), range[1].u(), range[1].v()],
    );
    for radius in [0.5, 1.3] {
        let floor = floor_below(radius);
        let options = options(radius, [Side::Front, Side::Back], Section::Circle);
        let result = fillet_between(&floor, only_face(&floor), &face, only_face(&face), &options);
        assert_eq!(
            result.err(),
            Some(OpError::Invalid(
                "a fillet's ball is too large for a face's curvature"
            )),
            "radius {radius}"
        );
    }
}

#[test]
fn refuses_a_face_of_triangles() {
    let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
    let points = vec![p(0., 0., 1.), p(1., 0., 1.), p(0., 1., 1.), p(0., 0., 2.)];
    let tetrahedron =
        golf_facets::FacetBody::new(points, vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]])
            .expect("the triangles name their points");
    let mesh = golf_core::part::from_facets(&tetrahedron, 0.5).expect("the faces group");
    let face = mesh.faces().next().expect("a face").0;
    let floor = floor();
    let result = fillet_between(&floor, only_face(&floor), &mesh, face, &round(0.5));
    assert_eq!(
        result.err(),
        Some(OpError::Unsupported("a fillet on a face of triangles"))
    );
}

/// Outside the torus wall and on a floor at `z = -r`, the ball's centre runs round the circle of
/// radius `1.5 + r` about z at `z = 0`, a quarter turn: the pipe about the traced spine is within
/// the contract's tolerance at every radius, past the minor radius and the major too.
#[test]
fn a_torus_wall_and_a_floor_give_a_pipe_within_the_tolerance_at_any_radius() {
    for r in [1., 1.55, 2., 3.] {
        let floor = floor_below(r);
        let wall = torus_wall(true);
        let faces = [(&wall, only_face(&wall)), (&floor, only_face(&floor))];
        let (fillet, _) = fillet_between(&wall, faces[0].1, &floor, faces[1].1, &round(r))
            .expect("the ball rolls round outside the wall on the floor");
        rolls_between(&fillet, r, faces, 1, 1);
        let bound = TOLERANCE + rounding::of(10.);
        for c in ball_centres(&fillet, r) {
            let error = ((c.x.hypot(c.y) - (1.5 + r)).abs()).max(c.z.abs());
            assert!(error <= bound, "radius {r}: centre {c:?} is {error} off");
        }
    }
}

#[test]
fn disconnected_two_sheets_sources() {
    let wall = plane(
        Point3::new(4.5, 0., 0.),
        -Vector3::X,
        Vector3::Y,
        [-5., -6., 5., 1.],
    );
    let (rod, side) = cylinder();
    let (fillet, record) = fillet_between(
        &wall,
        only_face(&wall),
        &rod,
        side,
        &options(1., [Side::Front; 2], Section::Circle),
    )
    .expect("two-piece fillet between the wall and rod");
    valid_sheet(&fillet, 2);
    assert!(record.sources.is_empty());
    let made: std::collections::BTreeSet<_> = record.made.into_iter().collect();
    assert_eq!(made, fillet.entities().collect());
}
