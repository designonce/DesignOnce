/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Planar faces as sketch regions, and Booleans of sheets in one plane.

use core::f64::consts::PI;

use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_ops::OpError;
use golf_ops::combine_sheets;
use golf_ops::face_from_region;
use golf_ops::region_of_face;
use golf_sketch::Combine;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

/// How far apart a sketch's curve ends may be and still join.
const JOIN: f64 = 1e-9;
/// The tolerance the sheets are combined within.
const TOLERANCE: f64 = 1e-7;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn region(sketch: &Sketch) -> Region {
    let mut found = regions(&wires(sketch, JOIN).expect("the curves join"));
    assert_eq!(found.len(), 1);
    found.remove(0)
}

fn sheet(region: &Region, plane: &Isometry3) -> Part {
    face_from_region(region, plane)
        .expect("the region is a sheet")
        .0
}

/// A square sheet in the xy plane with its lowest corner at `(x, y)`.
fn square(x: f64, y: f64, side: f64) -> Part {
    rectangle(x, y, side, side)
}

fn rectangle(x: f64, y: f64, width: f64, height: f64) -> Part {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[
        p(x, y),
        p(x + width, y),
        p(x + width, y + height),
        p(x, y + height),
    ]);
    sheet(&region(&sketch), &Isometry3::IDENTITY)
}

fn disc(radius: f64) -> Part {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.circle(p(0., 0.), radius);
    sheet(&region(&sketch), &Isometry3::IDENTITY)
}

/// The faces of the part's sheets, one for each sheet.
fn sheet_faces(part: &Part) -> Vec<FaceKey> {
    part.sheets()
        .map(|(_, sheet)| {
            let faces = part
                .shell_record(sheet.shell)
                .expect("the sheet's shell")
                .face_keys()
                .collect::<Vec<_>>();
            let [face] = faces[..] else {
                panic!("one face in each sheet, not {faces:?}")
            };
            face
        })
        .collect()
}

/// Asserts the area of `face` as a region of the xy plane, within the area a boundary of
/// `perimeter` moved by the rounding of coordinates of `size` sweeps.
fn assert_area(part: &Part, face: FaceKey, area: f64, perimeter: f64, size: f64) {
    let found = region_of_face(part, face, &Isometry3::IDENTITY)
        .expect("the face is in the plane")
        .area();
    let error = perimeter * rounding::of(size);
    assert!(
        (found - area).abs() <= error,
        "the area is {found}, not {area} within {error}"
    );
}

/// Two 2 by 2 squares overlapping by a 1 by 1 square, with SMLib's counts of edges and vertices
/// for each result.
#[test]
fn overlapping_squares_fuse_cut_and_intersect() -> Result<(), OpError> {
    for (op, edges, area) in [
        (Combine::Fuse, 8, 7.),
        (Combine::Intersect, 4, 1.),
        (Combine::Cut, 6, 3.),
    ] {
        let mut target = square(0., 0., 2.);
        combine_sheets(&mut target, &square(1., 1., 2.), op, TOLERANCE)?;
        let faces = sheet_faces(&target);
        assert_eq!(faces.len(), 1, "{op:?}");
        assert_eq!(target.edges().count(), edges, "{op:?}");
        assert_eq!(target.vertices().count(), edges, "{op:?}");
        // The fused outline's perimeter, the longest of the three.
        assert_area(&target, faces[0], area, 12., 3.);
    }
    Ok(())
}

#[test]
fn a_tolerance_that_is_not_finite_and_above_zero_is_refused() -> Result<(), OpError> {
    for tolerance in [0., -TOLERANCE, f64::NAN, f64::INFINITY] {
        let mut target = square(0., 0., 2.);
        let refused = combine_sheets(&mut target, &square(1., 1., 2.), Combine::Fuse, tolerance);
        assert!(
            matches!(refused, Err(OpError::Tolerance(_))),
            "{tolerance}: {refused:?}"
        );
    }
    let mut target = square(0., 0., 2.);
    combine_sheets(
        &mut target,
        &square(1., 1., 2.),
        Combine::Fuse,
        golf_spaces::Tolerance::Default,
    )?;
    let faces = sheet_faces(&target);
    assert_eq!(faces.len(), 1);
    assert_area(&target, faces[0], 7., 12., 3.);
    Ok(())
}

/// A disc of radius 1 about the origin and a 2 by 2 square with a corner at its centre.
#[test]
fn a_disc_and_a_square() -> Result<(), OpError> {
    let quarter = PI / 4.;
    for (op, area) in [
        (Combine::Fuse, 4. + 3. * quarter),
        (Combine::Intersect, quarter),
        (Combine::Cut, PI - quarter),
    ] {
        let mut target = disc(1.);
        combine_sheets(&mut target, &square(0., 0., 2.), op, TOLERANCE)?;
        let faces = sheet_faces(&target);
        assert_eq!(faces.len(), 1, "{op:?}");
        assert_area(&target, faces[0], area, 8. + 2. * PI, 2.);
    }
    Ok(())
}

/// A strip cut across its middle by a taller strip is two sheets, one each side.
#[test]
fn a_result_of_two_regions_is_two_sheets() -> Result<(), OpError> {
    let mut target = rectangle(0., 0., 3., 1.);
    combine_sheets(
        &mut target,
        &rectangle(1., -1., 1., 3.),
        Combine::Cut,
        TOLERANCE,
    )?;
    let faces = sheet_faces(&target);
    assert_eq!(faces.len(), 2);
    for face in faces {
        assert_area(&target, face, 1., 4., 3.);
    }
    Ok(())
}

/// The new face names each face of both operands' sheets as its source.
#[test]
fn the_new_faces_name_both_operands_faces() -> Result<(), OpError> {
    let mut target = square(0., 0., 2.);
    let tool = square(1., 1., 2.);
    let [ours] = sheet_faces(&target)[..] else {
        panic!("one face")
    };
    let [theirs] = sheet_faces(&tool)[..] else {
        panic!("one face")
    };
    let record = combine_sheets(&mut target, &tool, Combine::Fuse, TOLERANCE)?;
    let [made] = sheet_faces(&target)[..] else {
        panic!("one face")
    };
    for (part, face) in [(record.input, ours), (tool.key(), theirs)] {
        assert!(record.sources.contains(&(
            Entity::Face(made),
            golf_core::part::EntityIdentity {
                part,
                key: Entity::Face(face)
            }
        )));
    }
    Ok(())
}

#[test]
fn sheets_not_in_one_plane_are_refused() {
    let raised = sheet(
        &{
            let mut sketch = Sketch::new(SketchSurface::XY);
            sketch.polygon(&[p(1., 1.), p(3., 1.), p(3., 3.), p(1., 3.)]);
            region(&sketch)
        },
        &Isometry3::translation(0., 0., 1.),
    );
    let mut target = square(0., 0., 2.);
    let before = target.key();
    assert_eq!(
        combine_sheets(&mut target, &raised, Combine::Fuse, TOLERANCE),
        Err(OpError::Unsupported("sheets that are not all in one plane"))
    );
    assert_eq!(target.key(), before);
}

/// A disc turned about the x axis keeps its one vertex, at (1, 0, 0), in the plane z = 0.
#[test]
fn a_disc_tilted_about_its_vertex_is_not_in_the_plane() {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.circle(p(0., 0.), 1.);
    let turn = Isometry3::from_parts(
        Vector3::ZERO,
        Rotation3::from_axis_angle(Vector3::X, PI / 2.),
    );
    let tilted = sheet(&region(&sketch), &turn);
    let [face] = sheet_faces(&tilted)[..] else {
        panic!("one face")
    };
    assert_eq!(
        region_of_face(&tilted, face, &Isometry3::IDENTITY).map(|_| ()),
        Err(OpError::Invalid("a face that does not lie in the plane"))
    );
    let mut target = disc(1.);
    let before = target.key();
    assert_eq!(
        combine_sheets(&mut target, &tilted, Combine::Cut, TOLERANCE),
        Err(OpError::Unsupported("sheets that are not all in one plane"))
    );
    assert_eq!(target.key(), before);
}

/// The angle a sheet turned through a chain of rotations may be off its plane by: its points move
/// far less than its tolerance.
const TILT: f64 = 1e-10;

/// A square from (1, 1) to (3, 3) turned by `TILT` about the x axis is at most 3e-10 off the plane
/// z = 0, within its tolerance, so it is in that plane.
#[test]
fn a_sheet_tilted_by_far_less_than_its_tolerance_is_in_the_plane() -> Result<(), OpError> {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[p(1., 1.), p(3., 1.), p(3., 3.), p(1., 3.)]);
    let turn = Isometry3::from_parts(Vector3::ZERO, Rotation3::from_axis_angle(Vector3::X, TILT));
    let tilted = sheet(&region(&sketch), &turn);
    let [face] = sheet_faces(&tilted)[..] else {
        panic!("one face")
    };
    assert_area(&tilted, face, 4., 8., 3.);
    let mut target = square(0., 0., 2.);
    combine_sheets(&mut target, &tilted, Combine::Fuse, TOLERANCE)?;
    let faces = sheet_faces(&target);
    assert_eq!(faces.len(), 1);
    assert_area(&target, faces[0], 7., 12., 3.);
    Ok(())
}

/// The new sheets keep the target's sheet colour and the colour its sheet faces share.
#[test]
fn the_result_keeps_the_target_s_colours() -> Result<(), OpError> {
    let colour = |red, green, blue| golf_core::part::Colour {
        red,
        green,
        blue,
        alpha: None,
    };
    let (red, blue) = (colour(1., 0., 0.), colour(0., 0., 1.));
    let mut target = square(0., 0., 2.);
    let (sheet, _) = target.sheets().next().expect("the target's sheet");
    let [face] = sheet_faces(&target)[..] else {
        panic!("one face")
    };
    target.edit(|op| {
        let mut batch = op.batch()?;
        let owner = batch.owner(golf_core::part::Owner::Sheet(sheet))?;
        batch.set_owner_colour(owner, Some(red))?;
        let face = batch.face(face)?;
        batch.set_face_colour(face, Some(blue))?;
        batch.materialize()?;
        Ok::<_, golf_core::part::OperationError>(())
    })?;
    combine_sheets(&mut target, &square(1., 1., 2.), Combine::Fuse, TOLERANCE)?;
    let [(_, sheet)] = target.sheets().collect::<Vec<_>>()[..] else {
        panic!("one sheet")
    };
    assert_eq!(sheet.colour, Some(red));
    let [face] = sheet_faces(&target)[..] else {
        panic!("one face")
    };
    assert_eq!(target.own_face_colour(face), Some(blue));
    Ok(())
}

/// A solid beside the target's sheet is kept as it was.
#[test]
fn a_solid_in_the_target_is_untouched() -> Result<(), OpError> {
    let cube = golf_ops::cuboid(1., 1., 1.)?.0;
    let mut target = square(0., 0., 2.);
    target.edit(|op| golf_ops::apply_gather(op, &[&cube]))?;
    let solid = |part: &Part| {
        let [(body, rec)] = part.bodies().collect::<Vec<_>>()[..] else {
            panic!("one body")
        };
        let faces = rec
            .shells()
            .map(|s| part.shell_record(s).expect("the shell").face_keys().count())
            .sum::<usize>();
        (body, faces)
    };
    let before = solid(&target);
    combine_sheets(&mut target, &square(1., 1., 2.), Combine::Fuse, TOLERANCE)?;
    assert_eq!(solid(&target), before);
    assert_eq!(sheet_faces(&target).len(), 1);
    Ok(())
}

/// A face whose normal points against the plane's z axis gives the same region.
#[test]
fn a_face_turned_over_gives_the_same_region() {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[p(0., 0.), p(2., 0.), p(2., 1.), p(0., 1.)]);
    let over = Isometry3::from_parts(Vector3::ZERO, Rotation3::from_xyzw(1., 0., 0., 0.));
    let part = sheet(&region(&sketch), &over);
    let [face] = sheet_faces(&part)[..] else {
        panic!("one face")
    };
    let found = region_of_face(&part, face, &Isometry3::IDENTITY).expect("the face is in z = 0");
    assert_eq!(found.holes.len(), 0);
    let error = 6. * rounding::of(2.);
    assert!((found.area() - 2.).abs() <= error, "{}", found.area());
    let corners = found
        .outer
        .curves
        .iter()
        .map(|c| c.ends()[0])
        .collect::<Vec<_>>();
    // The rectangle turned over about x lies at negative y.
    let expected = [p(0., 0.), p(2., 0.), p(2., -1.), p(0., -1.)];
    assert_eq!(corners.len(), expected.len());
    for e in expected {
        assert!(
            corners
                .iter()
                .any(|c| (*c - e).length() <= rounding::of(2.)),
            "{e:?} not among {corners:?}"
        );
    }
}
