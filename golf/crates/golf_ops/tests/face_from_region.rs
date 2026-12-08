/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sheets of one planar face from a sketch region.

use core::f64::consts::PI;
use std::collections::BTreeSet;

use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::OpError;
use golf_ops::face_from_region;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

/// How near a face's integrated area must be to its closed form, relative to it.
const AREA: f64 = 1e-9;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn region(sketch: &Sketch) -> Region {
    let mut found = regions(&wires(sketch, 1e-9).expect("the curves join"));
    assert_eq!(found.len(), 1);
    found.remove(0)
}

/// A 4 by 3 rectangle with its corner at the origin.
fn rectangle() -> Region {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[p(0., 0.), p(4., 0.), p(4., 3.), p(0., 3.)]);
    region(&sketch)
}

/// A 4 by 4 square with a round hole of radius 1 in its middle.
fn square_with_hole() -> Region {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[p(0., 0.), p(4., 0.), p(4., 4.), p(0., 4.)]);
    sketch.circle(p(2., 2.), 1.);
    region(&sketch)
}

/// The part's one sheet's one face.
fn the_face(part: &Part) -> golf_core::part::FaceKey {
    let [(_, sheet)] = part.sheets().collect::<Vec<_>>()[..] else {
        panic!("one sheet")
    };
    let faces = part
        .shell_record(sheet.shell)
        .expect("the sheet's shell")
        .face_keys()
        .collect::<Vec<_>>();
    let [face] = faces[..] else {
        panic!("one face, not {faces:?}")
    };
    face
}

/// The perimeters of [`rectangle`] and [`square_with_hole`], with the hole's.
const RECTANGLE_PERIMETER: f64 = 14.;
const SQUARE_WITH_HOLE_PERIMETER: f64 = 16. + 2. * PI;

/// Asserts the area of the part's face within the integration's error, and the area a boundary of
/// `perimeter` moved by the rounding of the face's coordinates sweeps.
fn assert_area(part: &Part, area: f64, perimeter: f64) {
    let face = part.face(the_face(part)).expect("the face");
    let measured = face.area().expect("the face has a domain");
    let bounds = part.bounds().expect("a box").expect("the face has a box");
    let size = golf_spaces::rounding::size_of([bounds.min, bounds.max]);
    let error = AREA * area + perimeter * golf_spaces::rounding::of(size);
    assert!(
        (measured - area).abs() <= error,
        "the face's area is {measured}, not {area} within {error}"
    );
}

#[test]
fn a_rectangle_is_one_sheet_of_its_area_that_is_no_body() {
    let (part, record) =
        face_from_region(&rectangle(), &Isometry3::IDENTITY).expect("a rectangle is a region");
    assert_eq!(part.bodies().count(), 0);
    assert_eq!(part.validate(), []);
    assert_eq!(part.validate_solid(), []);
    assert_area(&part, 12., RECTANGLE_PERIMETER);
    assert_eq!((part.edges().count(), part.vertices().count()), (4, 4));
    assert_eq!(
        record.made.iter().collect::<BTreeSet<_>>(),
        part.entities().collect::<BTreeSet<_>>().iter().collect()
    );
    let face = part.face(the_face(&part)).expect("the face");
    assert!(face.same_sense());
    assert_eq!(
        face.surface_local().isometry.rotation() * Vector3::Z,
        Vector3::Z
    );

    // The same shell as a body is open: each edge has one face.
    let mut body = part.fork().expect("a copy").0;
    let (sheet, shell) = body
        .sheets()
        .next()
        .map(|(key, sheet)| (key, sheet.shell))
        .expect("the sheet");
    body.edit(|op| {
        let mut batch = op.batch()?;
        let sheet = batch.sheet(sheet)?;
        batch.remove_owner(sheet.into())?;
        let shell = batch.shell(shell)?;
        batch.add_body(shell, Vec::new(), None)?;
        batch.materialize().map(|_| ())
    })
    .expect("a body of one open shell is structurally whole");
    let issues = body.validate_solid();
    assert_eq!(issues.len(), 4);
    assert!(
        issues
            .iter()
            .all(|issue| matches!(issue, Issue::Unpaired { uses: 1, .. })),
        "{issues:?}"
    );
}

#[test]
fn a_hole_is_an_inner_loop_of_the_one_face() {
    let (part, _) = face_from_region(&square_with_hole(), &Isometry3::IDENTITY)
        .expect("a square with a hole is a region");
    assert_eq!(part.validate(), []);
    assert_area(&part, 16. - PI, SQUARE_WITH_HOLE_PERIMETER);
    let face = part.face(the_face(&part)).expect("the face");
    let loops = face.loops().iter().map(Vec::len).collect::<Vec<_>>();
    assert_eq!(loops, [4, 1]);
    assert_eq!((part.edges().count(), part.vertices().count()), (5, 5));
}

#[test]
fn a_face_far_from_the_origin_and_turned_has_the_same_area() {
    let plane = Isometry3::from_parts(
        Point3::new(1e6, -2f64.powi(30), 3.),
        golf_spaces::real::rotation3(Vector3::new(1., 2., 3.).normalize(), 0.7),
    );
    let (part, _) = face_from_region(&square_with_hole(), &plane).expect("the region is placed");
    assert_eq!(part.validate(), []);
    assert_area(&part, 16. - PI, SQUARE_WITH_HOLE_PERIMETER);
}

#[test]
fn a_face_writes_to_step_and_reads_back_as_one_sheet_of_its_area() {
    let (part, _) = face_from_region(&square_with_hole(), &Isometry3::IDENTITY)
        .expect("a square with a hole is a region");
    let sheet = part.sheets().next().expect("the sheet").0;
    let mut assembly = golf_core::part::Assembly::new();
    let key = assembly.store_part(part.into()).expect("a whole part");
    assembly
        .place_body(
            assembly.root_key(),
            golf_core::part::PlacedBody {
                part: key,
                owner: golf_core::part::Owner::Sheet(sheet),
                name: "face".into(),
                placement: golf_spaces::typed::Isometry::identity(),
                colour: None,
            },
        )
        .expect("the sheet is placed");
    let (text, report) =
        golf_step_io::write_reported(&assembly, &Default::default()).expect("the part writes");
    assert_eq!(report.approximated, 0);
    let read = golf_step_io::read(text.as_bytes(), &Default::default()).expect("the file reads");
    let [(_, read)] = read.assembly.parts().collect::<Vec<_>>()[..] else {
        panic!("one part")
    };
    assert_eq!(read.bodies().count(), 0);
    assert_eq!(read.validate(), []);
    assert_area(read, 16. - PI, SQUARE_WITH_HOLE_PERIMETER);
}

/// The wire run the other way.
fn reversed(wire: &Wire) -> Wire {
    Wire {
        curves: wire
            .curves
            .iter()
            .rev()
            .map(|c| WireCurve {
                pcurve: c.pcurve.clone(),
                reversed: !c.reversed,
            })
            .collect(),
        closed: wire.closed,
    }
}

#[test]
fn loops_that_run_the_wrong_way_or_do_not_close_are_refused() {
    let invalid = |region: &Region| match face_from_region(region, &Isometry3::IDENTITY).map(|_| ())
    {
        Err(OpError::Invalid(why)) => why,
        other => panic!("refused as invalid, not {other:?}"),
    };
    let turned = "a region's outer loop must run anticlockwise and its holes clockwise";
    let square = square_with_hole();
    let clockwise = Region {
        outer: reversed(&square.outer),
        holes: square.holes.clone(),
    };
    assert_eq!(invalid(&clockwise), turned);
    let anticlockwise_hole = Region {
        outer: square.outer.clone(),
        holes: square.holes.iter().map(reversed).collect(),
    };
    assert_eq!(invalid(&anticlockwise_hole), turned);
    let mut open = rectangle();
    open.outer.closed = false;
    assert_eq!(
        invalid(&open),
        "profile loops must be closed and have curves"
    );
}
