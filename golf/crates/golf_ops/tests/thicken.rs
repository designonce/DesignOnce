/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! Thickening sheets and offsetting sheets in CONTRACT.md's "Thickening" section: `thicken`, and
//! `offset` on a part holding sheets.

use core::f64::consts::PI;

use golf_core::geometry::Cone;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Isometry;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Surface;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_core::part::SheetKey;
use golf_ops::OpError;
use golf_ops::face_from_region;
use golf_ops::face_on_domain;
use golf_ops::into_sheet;
use golf_ops::offset;
use golf_ops::thicken;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

const TOLERANCE: f64 = golf_core::part::BASE_TOLERANCE;
/// How near a result's volume, integrated over its faces, must be to the true volume, relative to
/// it.
const VOLUME: f64 = 1e-9;
const SIDE: f64 = 2.;
const RADIUS: f64 = 2.;
const HEIGHT: f64 = 3.;

/// The square of side [`SIDE`] on the plane z = 0, from the origin along x and y, facing up.
fn square() -> Part {
    let plane = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
    face_on_domain(plane, true, [0., 0., SIDE, SIDE], TOLERANCE)
        .expect("a square is a sheet")
        .0
}

/// The whole cylinder of [`RADIUS`] about z, from z = 0 to [`HEIGHT`], facing out.
fn tube() -> Part {
    let cylinder = Placed::new(
        Surface::Cylinder(Cylinder::new(RADIUS).expect("a positive radius")),
        Rigid::IDENTITY,
    );
    let round = 2. * PI * RADIUS;
    face_on_domain(cylinder, true, [0., 0., round, HEIGHT], TOLERANCE)
        .expect("a cylinder is a sheet")
        .0
}

fn only_sheet(part: &Part) -> SheetKey {
    let sheets = part.sheets().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(sheets.len(), 1, "one sheet");
    sheets[0]
}

/// Checks that `part` is one valid solid of `volume` and `faces` faces, and no sheet.
fn check_solid(part: &Part, volume: f64, faces: usize) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(
        (
            part.bodies().count(),
            part.sheets().count(),
            part.faces().count()
        ),
        (1, 0, faces)
    );
    let found = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!(
        (found - volume).abs() <= VOLUME * volume,
        "the volume is {found}, not {volume}"
    );
}

#[test]
fn a_square_sheet_thickened_either_way_is_a_box_of_its_area_times_the_distance() -> Result {
    for distance in [0.5, -0.5] {
        let mut part = square();
        let sheet = only_sheet(&part);
        let (bodies, record) = thicken(&mut part, &[sheet], distance)?;
        assert_eq!(bodies.len(), 1);
        check_solid(&part, SIDE * SIDE * distance.abs(), 6);
        // Every vertex is on the square or moved along its normal by the distance.
        for (_, vertex) in part.vertices() {
            let z = vertex.point_local().z;
            assert!(
                z == 0. || (z - distance).abs() <= rounding::of(SIDE + distance.abs()),
                "a vertex at z = {z}"
            );
        }
        assert!(
            record
                .sources
                .iter()
                .any(|(_, source)| matches!(source.key, Entity::Face(_))),
            "a face of the solid records the sheet's face it came from"
        );
    }
    Ok(())
}

#[test]
fn a_cylindrical_sheet_thickened_either_way_is_the_ring_between_its_radii() -> Result {
    for distance in [0.5, -0.5] {
        let mut part = tube();
        let sheet = only_sheet(&part);
        thicken(&mut part, &[sheet], distance)?;
        let outer = RADIUS + distance.max(0.);
        let inner = RADIUS + distance.min(0.);
        check_solid(&part, PI * (outer * outer - inner * inner) * HEIGHT, 4);
    }
    Ok(())
}

#[test]
fn thickening_twice_from_the_same_sheet_gives_the_same_keys() -> Result {
    let run = || -> std::result::Result<_, OpError> {
        let mut part = square();
        let sheet = only_sheet(&part);
        let (bodies, _) = thicken(&mut part, &[sheet], 0.5)?;
        Ok((
            bodies,
            part.faces().map(|(key, _)| key).collect::<Vec<_>>(),
            part.edges().map(|(key, _)| key).collect::<Vec<_>>(),
            part.vertices().map(|(key, _)| key).collect::<Vec<_>>(),
        ))
    };
    assert_eq!(run()?, run()?);
    Ok(())
}

#[test]
fn thickening_refuses_a_closed_sheet_and_a_distance_of_zero() -> Result {
    let (mut part, _) = golf_ops::cuboid(1., 1., 1.)?;
    let (body, _) = part.bodies().next().expect("a box");
    let (sheets, _) = into_sheet(&mut part, body)?;
    let before = part.key();
    let error = thicken(&mut part, &sheets, 0.1).expect_err("a closed sheet has no side faces");
    assert_eq!(
        error,
        OpError::Invalid(
            "thickening a closed sheet, which has no boundary for side faces to join its two sides"
        )
    );
    assert_eq!(part.key(), before, "a refusal leaves the part as it was");

    let mut part = square();
    let sheet = only_sheet(&part);
    let error = thicken(&mut part, &[sheet], 0.).expect_err("no distance");
    assert!(matches!(error, OpError::Invalid(_)), "{error:?}");
    let error = thicken(&mut part, &[], 1.).expect_err("no sheets");
    assert!(matches!(error, OpError::Invalid(_)), "{error:?}");
    Ok(())
}

/// The unit square on the plane z = 0 from (`x`, 0), facing up.
fn unit_square(x: f64) -> Part {
    let plane = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
    face_on_domain(plane, true, [x, 0., x + 1., 1.], TOLERANCE)
        .expect("a square is a sheet")
        .0
}

/// The faces of `parts` sewn into one part.
fn sewn(parts: &[Part]) -> Part {
    let faces = parts
        .iter()
        .flat_map(|part| part.faces().map(move |(face, _)| (part, face)))
        .collect::<Vec<_>>();
    golf_ops::sew(&faces, TOLERANCE).expect("the faces sew").0
}

#[test]
fn thickening_several_sheets_gives_a_solid_for_each_key_given() -> Result {
    let mut part = sewn(&[unit_square(0.), unit_square(10.)]);
    let sheets = part.sheets().map(|(key, _)| key).collect::<Vec<_>>();
    let [a, b] = sheets[..] else {
        panic!("two sheets, not {}", sheets.len());
    };
    let (bodies, _) = thicken(&mut part, &[a, b, a], 0.5)?;
    assert_eq!(bodies.len(), 3);
    assert_eq!(
        bodies[0], bodies[2],
        "a sheet given twice gives its solid twice"
    );
    assert_ne!(bodies[0], bodies[1]);
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(
        (
            part.bodies().count(),
            part.sheets().count(),
            part.faces().count()
        ),
        (2, 0, 12)
    );
    let volume = part.mass_properties()?.volume;
    assert!((volume - 1.).abs() <= VOLUME, "the volume is {volume}");
    Ok(())
}

#[test]
fn an_offset_that_cannot_move_one_sheet_leaves_the_part_as_it_was() -> Result {
    let mut part = sewn(&[unit_square(10.), tube()]);
    assert_eq!(part.sheets().count(), 2);
    let before = part.key();
    let error = offset(&mut part, -1.5 * RADIUS).expect_err("the tube cannot move past its axis");
    assert_eq!(
        error,
        OpError::Invalid("an offset past a face's axis or centre")
    );
    assert_eq!(part.key(), before);
    Ok(())
}

#[test]
fn an_offset_closed_sheet_stays_one_closed_sheet() -> Result {
    let t = 0.1;
    let closed = || -> std::result::Result<Part, OpError> {
        let (mut part, _) = golf_ops::cuboid(1., 1., 1.)?;
        let (body, _) = part.bodies().next().expect("a box");
        into_sheet(&mut part, body)?;
        Ok(part)
    };
    let mut part = closed()?;
    offset(&mut part, t)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // The 6 faces moved, a quarter cylinder on each of the 12 edges and an eighth of a sphere at
    // each of the 8 corners.
    assert_eq!(
        (
            part.bodies().count(),
            part.sheets().count(),
            part.faces().count()
        ),
        (0, 1, 26)
    );
    let expected = 6. + 6. * PI * t + 4. * PI * t * t;
    let area = part.mass_properties()?.area;
    assert!(
        (area - expected).abs() <= VOLUME * expected,
        "the area is {area}"
    );

    let mut part = closed()?;
    offset(&mut part, -t)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!((part.sheets().count(), part.faces().count()), (1, 6));
    let side = 1. - 2. * t;
    let expected = 6. * side * side;
    let area = part.mass_properties()?.area;
    assert!(
        (area - expected).abs() <= VOLUME * expected,
        "the area is {area}"
    );
    Ok(())
}

#[test]
fn thicken_refuses_a_distance_no_more_than_the_tolerance_and_offset_does_not() -> Result {
    let refused = OpError::Invalid(
        "moving a sheet by a distance no more than its largest face or edge tolerance",
    );
    for distance in [TOLERANCE, -TOLERANCE, TOLERANCE / 2.] {
        let mut part = square();
        let sheet = only_sheet(&part);
        let before = part.key();
        assert_eq!(
            thicken(&mut part, &[sheet], distance).err(),
            Some(refused.clone())
        );
        assert_eq!(part.key(), before, "a refusal leaves the part as it was");
    }
    let distance = 10. * TOLERANCE;
    let mut part = square();
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], distance)?;
    check_solid(&part, SIDE * SIDE * distance, 6);

    let distance = TOLERANCE / 2.;
    let mut part = square();
    offset(&mut part, distance)?;
    only_sheet(&part);
    assert_eq!(part.faces().count(), 1);
    for (_, vertex) in part.vertices() {
        let z = vertex.point_local().z;
        assert!(
            (z - distance).abs() <= rounding::of(SIDE),
            "a vertex at z = {z}"
        );
    }
    Ok(())
}

#[test]
fn a_cylindrical_sheet_thickened_in_short_of_its_axis_is_a_ring_and_past_it_is_refused() -> Result {
    let short = 0.99 * RADIUS;
    let mut part = tube();
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], -short)?;
    let inner = RADIUS - short;
    check_solid(&part, PI * (RADIUS * RADIUS - inner * inner) * HEIGHT, 4);

    let mut part = tube();
    let sheet = only_sheet(&part);
    let error = thicken(&mut part, &[sheet], -1.01 * RADIUS).expect_err("past the axis");
    assert_eq!(
        error,
        OpError::Invalid("an offset past a face's axis or centre")
    );
    Ok(())
}

#[test]
fn a_square_sheet_with_a_round_hole_thickens_with_a_side_face_round_the_hole() -> Result {
    let (side, hole) = (4., 1.);
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(0., 0.),
        Point2::new(side, 0.),
        Point2::new(side, side),
        Point2::new(0., side),
    ]);
    sketch.circle(Point2::new(side / 2., side / 2.), hole);
    let mut found = regions(&wires(&sketch, 1e-9)?);
    assert_eq!(found.len(), 1, "one region, with a hole");
    let region = found.remove(0);
    let identity: Isometry<3> = Isometry3::IDENTITY;
    for t in [0.5, -0.5] {
        let (mut part, _) = face_from_region(&region, &identity)?;
        let sheet = only_sheet(&part);
        thicken(&mut part, &[sheet], t)?;
        // The face, its moved copy, a side on each of the square's four edges and a cylinder round
        // the hole.
        check_solid(&part, (side * side - PI * hole * hole) * t.abs(), 7);
        assert_eq!(
            cylinders(&part).iter().map(|&(r, _)| r).collect::<Vec<_>>(),
            vec![hole]
        );
    }
    Ok(())
}

#[test]
fn cone_sheets_of_either_half_angle_facing_either_way_thicken_with_cones_at_their_rims() -> Result {
    let t = 0.25;
    for half in [0.3, -0.3] {
        for facing_out in [true, false] {
            let cone = Placed::new(
                Surface::Cone(Cone::new(RADIUS, half).expect("a cone")),
                Rigid::IDENTITY,
            );
            let round = 2. * PI * RADIUS;
            let domain = [0., 0., round, HEIGHT];
            let (mut part, _) = face_on_domain(cone, facing_out, domain, TOLERANCE)?;
            let sheet = only_sheet(&part);
            thicken(&mut part, &[sheet], t)?;
            // The sheet's section through the axis is a segment of slant length `HEIGHT / cos`;
            // thickened along the normal it is a rectangle `t` wide, whose volume of revolution is
            // its area times the length of the circle its centre turns round.
            let (cos, tan) = (half.cos(), half.tan());
            let slant = HEIGHT / cos;
            let way = if facing_out { 1. } else { -1. };
            let centre = RADIUS + HEIGHT * tan / 2. + way * t * cos / 2.;
            // The cone, its moved copy, and a cone along each rim.
            check_solid(&part, 2. * PI * centre * slant * t, 4);
            let cones = part
                .faces()
                .filter(|(_, record)| {
                    matches!(*record.surface_local().as_geometry(), Surface::Cone(_))
                })
                .count();
            assert_eq!(cones, 4, "half angle {half}, facing out {facing_out}");
        }
    }
    Ok(())
}

#[test]
fn an_offset_sheet_stays_a_sheet_at_the_distance() -> Result {
    let distance = 0.25;
    let mut part = square();
    offset(&mut part, distance)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(
        (
            part.bodies().count(),
            part.sheets().count(),
            part.faces().count()
        ),
        (0, 1, 1)
    );
    for (_, vertex) in part.vertices() {
        let z = vertex.point_local().z;
        assert!(
            (z - distance).abs() <= rounding::of(SIDE + distance),
            "a vertex at z = {z}"
        );
    }

    let mut part = tube();
    offset(&mut part, distance)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!((part.sheets().count(), part.faces().count()), (1, 1));
    for (_, vertex) in part.vertices() {
        let p = vertex.point_local();
        let across = (p.x * p.x + p.y * p.y).sqrt();
        assert!(
            (across - (RADIUS + distance)).abs() <= rounding::of(RADIUS + distance),
            "a vertex {across} from the axis"
        );
    }
    let area = part.mass_properties()?.area;
    let expected = 2. * PI * (RADIUS + distance) * HEIGHT;
    assert!(
        (area - expected).abs() <= VOLUME * expected,
        "the area is {area}"
    );
    Ok(())
}

#[test]
fn a_sheet_of_two_squares_side_by_side_thickens_across_the_edge_they_share() -> Result {
    let flat = |x: f64| {
        let plane = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
        face_on_domain(plane, true, [x, 0., x + 1., 1.], TOLERANCE)
            .expect("a square is a sheet")
            .0
    };
    let squares = [flat(0.), flat(1.)];
    let faces = squares
        .iter()
        .flat_map(|part| part.faces().map(move |(face, _)| (part, face)))
        .collect::<Vec<_>>();
    let (mut part, _) = golf_ops::sew(&faces, TOLERANCE)?;
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], 0.5)?;
    // The two squares, their moved copies and a side on each of the six boundary edges.
    check_solid(&part, 2. * 0.5, 10);
    Ok(())
}

#[test]
fn a_crease_whose_rounded_face_would_be_narrower_than_the_tolerance_is_moved_as_smooth() -> Result {
    let distance = 0.5;
    // The squares' normals are at an angle whose rounded face would be half the tolerance wide.
    let angle = TOLERANCE / (2. * distance);
    for distance in [distance, -distance] {
        let mut part = squares_at(angle);
        let sheet = only_sheet(&part);
        thicken(&mut part, &[sheet], distance)?;
        assert_eq!(part.validate(), Vec::<Issue>::new());
        // The two squares, their moved copies and a side on each of the six boundary edges, and
        // no face about the crease.
        assert_eq!(
            (
                part.bodies().count(),
                part.sheets().count(),
                part.faces().count()
            ),
            (1, 0, 10)
        );
        assert!(cylinders(&part).is_empty(), "no rounded face");
    }
    Ok(())
}

#[test]
fn a_crease_whose_rounded_face_would_be_twice_the_tolerance_wide_is_rounded() -> Result {
    let distance = 0.5;
    let angle = 2. * TOLERANCE / distance;
    // The second square turns down from the first, away from their normals, so the crease opens
    // where they move along their normals.
    let mut part = squares_at(angle);
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], distance)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let found = cylinders(&part);
    assert_eq!(found.len(), 1, "one rounded face");
    assert_eq!(found[0].0, distance);
    Ok(())
}

/// A unit square at the origin and one beside it along x, turned down about their shared edge by
/// `angle`, sewn into one sheet facing up.
fn squares_at(angle: f64) -> Part {
    let plane = Placed::new(
        Surface::Plane(Plane),
        Rigid::new(Isometry3::from_parts(
            Vector3::X,
            Rotation3::from_rotation_y(angle),
        ))
        .expect("a rigid placement"),
    );
    let tilted = face_on_domain(plane, true, [0., 0., 1., 1.], TOLERANCE)
        .expect("a square is a sheet")
        .0;
    sewn(&[unit_square(0.), tilted])
}

/// The faces of the cuboid from the origin to `size` whose outward normals `keep` accepts, sewn
/// into one sheet, facing out of the cuboid.
fn box_faces(size: [f64; 3], keep: impl Fn(Vector3) -> bool) -> Part {
    let (cuboid, _) = golf_ops::cuboid(size[0], size[1], size[2]).expect("a cuboid");
    let kept = cuboid
        .faces()
        .map(|(face, _)| face)
        .filter(|&face| keep(normal(&cuboid, face)))
        .map(|face| (&cuboid, face))
        .collect::<Vec<_>>();
    let (part, _) = golf_ops::sew(&kept, TOLERANCE).expect("the faces join");
    only_sheet(&part);
    part
}

/// The normal of `face` at a point inside it.
fn normal(part: &Part, face: FaceKey) -> Vector3 {
    let view = part.face(face).expect("a face");
    let (_, at) = view.point_inside_local().expect("a point inside the face");
    view.surface_normal_at_local(at).expect("a normal")
}

/// The faces of `part` on a cylinder, each with its radius and a point inside it.
fn cylinders(part: &Part) -> Vec<(f64, Point3)> {
    part.faces()
        .filter_map(
            |(face, record)| match record.surface_local().as_geometry() {
                Surface::Cylinder(cylinder) => {
                    let view = part.face(face).expect("a face");
                    let (_, at) = view.point_inside_local().expect("a point inside the face");
                    Some((cylinder.radius(), at))
                }
                _ => None,
            },
        )
        .collect()
}

/// The sides of the box [`open_box`] makes.
const BOX: [f64; 3] = [3., 2., 1.];

/// The cuboid of [`BOX`] without its top, facing out.
fn open_box() -> Part {
    box_faces(BOX, |n| n.z < 0.5)
}

fn polygon(corners: &[(f64, f64)]) -> Region {
    let corners = corners
        .iter()
        .map(|&(x, y)| Point2::new(x, y))
        .collect::<Vec<_>>();
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&corners);
    let mut found = regions(&wires(&sketch, 1e-9).expect("the sides join"));
    assert_eq!(found.len(), 1);
    found.remove(0)
}

/// An L of six sides, with one corner that turns the other way.
const ELL: [(f64, f64); 6] = [(0., 0.), (2., 0.), (2., 1.), (1., 1.), (1., 2.), (0., 2.)];

/// The sides of `corners`, a polygon, extruded by [`HEIGHT`] without caps, facing out.
fn walls(corners: &[(f64, f64)]) -> Part {
    let identity: Isometry<3> = Isometry3::IDENTITY;
    golf_ops::extrude_open((&polygon(corners)).into(), &identity, HEIGHT)
        .expect("the walls are a sheet")
        .0
}

#[test]
fn two_squares_at_a_right_angle_thicken_round_the_crease_outward_and_trimmed_inward() -> Result {
    // The bottom and front of a cube, meeting along the x axis, facing down and towards -y.
    for distance in [0.5, -0.5] {
        let mut part = box_faces([SIDE; 3], |n| n.z < -0.5 || n.y < -0.5);
        let sheet = only_sheet(&part);
        thicken(&mut part, &[sheet], distance)?;
        let t = distance.abs();
        if distance > 0. {
            // The squares, their moved copies, a quarter cylinder about the crease, the six side
            // faces and a quarter disc at each end of the crease. At each end the quarter disc and
            // the two side faces beside it lie on one plane, but stay three faces: sew does not
            // merge faces.
            check_solid(&part, 2. * SIDE * SIDE * t + PI / 4. * t * t * SIDE, 13);
            let found = cylinders(&part);
            assert_eq!(found.len(), 1, "one rounded face");
            let (radius, at) = found[0];
            assert_eq!(radius, t);
            assert!(
                at.y < 0. && at.z < 0.,
                "the rounded face is outside the cube, at {at:?}"
            );
        } else {
            // The moved squares overlap along the crease by a square of side t, which is trimmed.
            // The squares, their moved copies and the six side faces; the two side faces at each
            // end of the crease lie on one plane and stay two faces.
            check_solid(&part, 2. * SIDE * SIDE * t - SIDE * t * t, 10);
            assert!(cylinders(&part).is_empty(), "no rounded face");
        }
    }
    Ok(())
}

#[test]
fn an_open_box_thickens_outward_with_rounded_creases_and_corners_and_inward_trimmed() -> Result {
    let [w, d, h] = BOX;
    let area = w * d + 2. * (w + d) * h;
    let creases = 4. * h + 2. * (w + d);
    let t = 0.25;
    let mut part = open_box();
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], t)?;
    // A quarter cylinder along each of the eight creases and an eighth of a sphere at each of
    // the four corners of the bottom.
    let volume = area * t + PI / 4. * t * t * creases + 4. * PI / 6. * t * t * t;
    // The 5 faces, their moved copies, 8 rounded creases, 4 corners, 4 sides along the rim and 4
    // quarter discs where the creases meet it. The sides and quarter discs all lie on the rim's
    // plane, but stay 8 faces: sew does not merge faces.
    check_solid(&part, volume, 30);
    assert_eq!(cylinders(&part).len(), 8);

    let mut part = open_box();
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], -t)?;
    let inside = (w - 2. * t) * (d - 2. * t) * (h - t);
    // The 5 faces, their moved copies and the 4 sides along the rim, which lie on one plane and
    // stay 4 faces.
    check_solid(&part, w * d * h - inside, 14);
    assert!(cylinders(&part).is_empty());
    Ok(())
}

#[test]
fn walls_with_creases_of_30_and_150_degrees_thicken_both_ways() -> Result {
    let (a, b, angle) = (4., 2., PI / 6.);
    let (c, s) = (angle.cos(), angle.sin());
    let corners = [(0., 0.), (a, 0.), (a + b * c, b * s), (b * c, b * s)];
    let t = 0.2;
    let mut part = walls(&corners);
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], t)?;
    // The rounded creases turn once round between them.
    let perimeter = 2. * (a + b);
    // The 4 walls, their moved copies, 4 rounded creases, 8 sides along the top and bottom and a
    // flat face at each end of each rounded crease. The sides and flat faces at the top lie on one
    // plane, as do those at the bottom, but stay separate faces: sew does not merge faces.
    check_solid(&part, HEIGHT * (perimeter * t + PI * t * t), 28);
    assert_eq!(cylinders(&part).len(), 4);

    let mut part = walls(&corners);
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], -t)?;
    // The walls of the parallelogram whose sides are each t further in.
    let (across_a, across_b) = (b * s, a * s);
    let inside = (across_a - 2. * t) * (across_b - 2. * t) / s;
    // The 4 walls, their moved copies and 8 sides; the 4 sides at the top lie on one plane, as do
    // the 4 at the bottom, and stay separate faces.
    check_solid(&part, HEIGHT * (a * b * s - inside), 16);
    Ok(())
}

#[test]
fn walls_whose_creases_open_and_close_thicken_with_each_crease_as_it_moves() -> Result {
    let t = 0.25;
    let mut part = walls(&ELL);
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], t)?;
    // A quarter disc at each of the five corners that open, and a square of side t trimmed at
    // the one that closes.
    let ring = 8. * t + 5. * PI / 4. * t * t - t * t;
    // The 6 walls, their 6 moved copies, the 5 rounded creases, the 12 sides along the top and
    // bottom and the 10 quarter discs at the ends of the rounded creases. The sides and quarter
    // discs at the top lie on one plane, as do those at the bottom, but stay separate faces: sew
    // does not merge faces.
    check_solid(&part, HEIGHT * ring, 6 + 6 + 5 + 12 + 10);
    assert_eq!(cylinders(&part).len(), 5);
    Ok(())
}

#[test]
fn thickening_refuses_a_corner_where_creases_that_open_and_close_meet() -> Result {
    // The L of walls with a bottom: at the bottom of the crease that closes, the two creases of
    // the bottom open.
    let identity: Isometry<3> = Isometry3::IDENTITY;
    let (solid, _) = golf_ops::extrude(&polygon(&ELL), &identity, HEIGHT)?;
    let kept = solid
        .faces()
        .map(|(face, _)| face)
        .filter(|&face| normal(&solid, face).z < 0.5)
        .map(|face| (&solid, face))
        .collect::<Vec<_>>();
    let (mut part, _) = golf_ops::sew(&kept, TOLERANCE)?;
    let sheet = only_sheet(&part);
    let before = part.key();
    let error = thicken(&mut part, &[sheet], 0.25).expect_err("creases of both kinds at a corner");
    assert_eq!(
        error,
        OpError::Unsupported(
            "moving a sheet at a vertex where a crease that opens meets one that closes"
        )
    );
    assert_eq!(part.key(), before);
    Ok(())
}

#[test]
fn a_cup_thickens_round_its_circular_crease_outward_and_trimmed_inward() -> Result {
    // The side and bottom of a cylinder, meeting along a circle.
    let cup = || {
        let (solid, _) = golf_ops::cylinder(RADIUS, HEIGHT).expect("a cylinder");
        let kept = solid
            .faces()
            .map(|(face, _)| face)
            .filter(|&face| normal(&solid, face).z < 0.5)
            .map(|face| (&solid, face))
            .collect::<Vec<_>>();
        golf_ops::sew(&kept, TOLERANCE).expect("the faces join").0
    };
    let t = 0.25;
    let mut part = cup();
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], t)?;
    // A quarter of a ring of radius t round the crease, by Pappus' theorem.
    let ring = 2. * PI * (RADIUS + 4. * t / (3. * PI)) * PI * t * t / 4.;
    let volume = PI * RADIUS * RADIUS * t + PI * ((RADIUS + t).powi(2) - RADIUS * RADIUS) * HEIGHT;
    // The two faces, their moved copies, the rounded face and the side along the rim.
    check_solid(&part, volume + ring, 6);
    let tori = part
        .faces()
        .filter(|(_, record)| matches!(*record.surface_local().as_geometry(), Surface::Torus(_)))
        .count();
    assert_eq!(tori, 1);

    let mut part = cup();
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], -t)?;
    let inside = PI * (RADIUS - t).powi(2) * (HEIGHT - t);
    // The two faces, their moved copies and the side along the rim.
    check_solid(&part, PI * RADIUS * RADIUS * HEIGHT - inside, 5);
    Ok(())
}

#[test]
fn a_cup_thickened_outward_by_no_less_than_its_radius_is_refused() -> Result {
    for distance in [RADIUS, 1.25 * RADIUS] {
        let (solid, _) = golf_ops::cylinder(RADIUS, HEIGHT)?;
        let kept = solid
            .faces()
            .map(|(face, _)| face)
            .filter(|&face| normal(&solid, face).z < 0.5)
            .map(|face| (&solid, face))
            .collect::<Vec<_>>();
        let (mut part, _) = golf_ops::sew(&kept, TOLERANCE)?;
        let sheet = only_sheet(&part);
        let before = part.key();
        let error = thicken(&mut part, &[sheet], distance).expect_err("no torus fits the crease");
        assert_eq!(
            error,
            OpError::Unsupported(
                "rounding a circular crease whose radius is no more than the distance"
            )
        );
        assert_eq!(part.key(), before);
    }
    Ok(())
}

/// The distance from `p`, a point outside the box from the origin to `size`, to the box.
fn outside(size: [f64; 3], p: Point3) -> f64 {
    let gap = |v: f64, hi: f64| (-v).max(v - hi).max(0.);
    Vector3::new(gap(p.x, size[0]), gap(p.y, size[1]), gap(p.z, size[2])).length()
}

#[test]
fn an_offset_open_box_stays_one_sheet_at_the_distance() -> Result {
    let [w, d, h] = BOX;
    let t = 0.25;
    let mut part = open_box();
    offset(&mut part, t)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // The 5 faces moved, 8 rounded creases and 4 rounded corners.
    assert_eq!(
        (
            part.bodies().count(),
            part.sheets().count(),
            part.faces().count()
        ),
        (0, 1, 17)
    );
    for (_, vertex) in part.vertices() {
        let p = vertex.point_local();
        let off = outside(BOX, p);
        assert!(
            (off - t).abs() <= rounding::of(w + t),
            "a vertex {off} from the box at {p:?}"
        );
    }
    let creases = 4. * h + 2. * (w + d);
    let expected = w * d + 2. * (w + d) * h + PI / 2. * t * creases + 2. * PI * t * t;
    let area = part.mass_properties()?.area;
    assert!(
        (area - expected).abs() <= VOLUME * expected,
        "the area is {area}"
    );

    let mut part = open_box();
    offset(&mut part, -t)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!((part.sheets().count(), part.faces().count()), (1, 5));
    let expected = (w - 2. * t) * (d - 2. * t) + 2. * (w + d - 4. * t) * (h - t);
    let area = part.mass_properties()?.area;
    assert!(
        (area - expected).abs() <= VOLUME * expected,
        "the area is {area}"
    );
    Ok(())
}

#[test]
fn thickening_a_creased_sheet_twice_gives_the_same_keys() -> Result {
    let run = |distance: f64| -> std::result::Result<_, OpError> {
        let mut part = open_box();
        let sheet = only_sheet(&part);
        let (bodies, _) = thicken(&mut part, &[sheet], distance)?;
        Ok((
            bodies,
            part.faces().map(|(key, _)| key).collect::<Vec<_>>(),
            part.edges().map(|(key, _)| key).collect::<Vec<_>>(),
            part.vertices().map(|(key, _)| key).collect::<Vec<_>>(),
        ))
    };
    for distance in [0.25, -0.25] {
        assert_eq!(run(distance)?, run(distance)?);
    }
    Ok(())
}

#[test]
fn a_sixty_degree_crease_rounds_when_its_arc_exceeds_tolerance() -> Result {
    let distance = 1.1 * TOLERANCE;
    let angle = core::f64::consts::FRAC_PI_3;
    // The second square turns down from the first, away from their normals, so the crease opens
    // where they move along their normals.
    let mut part = squares_at(angle);
    let sheet = only_sheet(&part);
    thicken(&mut part, &[sheet], distance)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let found = cylinders(&part);
    assert_eq!(found.len(), 1, "one rounded face");
    assert_eq!(found[0].0, distance);
    Ok(())
}

#[test]
fn a_sharp_offset_sheet_is_trimmed_where_its_faces_meet_and_refused_where_they_move_apart() -> Result
{
    // The bottom and front of a cube, meeting along the x axis, facing down and towards -y.
    let part = box_faces([SIDE; 3], |n| n.z < -0.5 || n.y < -0.5);
    let mut apart = part.fork()?.0;
    assert_eq!(
        golf_ops::offset_sharp(&mut apart, 0.5).map(|_| ()),
        Err(OpError::Unsupported(
            "a sharp offset of a sheet whose faces move apart at a crease"
        ))
    );
    let t = 0.5;
    let mut trimmed = part.fork()?.0;
    golf_ops::offset_sharp(&mut trimmed, -t)?;
    assert_eq!(trimmed.validate(), Vec::<Issue>::new());
    assert_eq!((trimmed.sheets().count(), trimmed.faces().count()), (1, 2));
    // Each square, moved into the cube, loses a strip t wide along the crease.
    let area = trimmed.mass_properties()?.area;
    let expected = 2. * SIDE * (SIDE - t);
    assert!(
        (area - expected).abs() <= VOLUME * expected,
        "the area is {area}"
    );
    Ok(())
}
