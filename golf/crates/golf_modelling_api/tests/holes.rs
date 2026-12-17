/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Holes and splits.

use core::f64::consts::PI;

use golf_modelling_api::ErrorKind;
use golf_modelling_api::HoleOptions;
use golf_modelling_api::Keep;
use golf_modelling_api::Location;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Vector3;

/// How near, relative to its closed form, an integrated volume must be.
const INTEGRATED: f64 = 1e-9;
/// How far a refined box may be from its closed form, in millimetres.
const ROUNDING: f64 = 1e-9;

fn volume_is(part: &Part, expected: f64) {
    assert!(part.is_valid(), "{:?}", part.validate());
    let volume = part.volume().expect("a closed part");
    assert!(
        (volume - expected).abs() <= INTEGRATED * expected,
        "{volume} mm³, expected {expected}"
    );
}

/// A box 10 × 10 × 4 about the origin, and the location at the middle of its top, facing up.
fn plate() -> (Part, Location) {
    (
        Part::cuboid(10., 10., 4., None).expect("a plate"),
        Location::translation(0., 0., 2.).expect("finite location"),
    )
}

#[test]
fn a_hole_goes_down_from_its_location_through_the_part_or_as_deep_as_asked() {
    let (plate, top) = plate();
    volume_is(
        &{
            let mut part = plate.fork().expect("the alternative uses its own stream");
            part.hole(&[top], 1., None).expect("a hole through");
            part
        },
        400. - 4. * PI,
    );
    let mut blind = plate.fork().expect("the alternative uses its own stream");
    blind.hole(&[top], 1., Some(1.)).expect("a blind hole");
    volume_is(&blind, 400. - PI);
    assert_eq!(blind.faces().len(), 8);
    // From the side: the location's z points out of the face at x = 5.
    let side = (Location::translation(5., 0., 0.).expect("finite location")
        * Location::rotation(0., 90., 0.).expect("finite location"))
    .expect("finite product");
    volume_is(
        &{
            let mut part = plate.fork().expect("the alternative uses its own stream");
            part.hole(&[side], 1., None).expect("a hole across");
            part
        },
        400. - 10. * PI,
    );
}

#[test]
fn drill_depth_excludes_the_point_and_each_location_keeps_its_bore()
-> golf_modelling_api::Result<()> {
    let (mut part, _) = plate();
    let options = HoleOptions {
        depth: Some(2.),
        tip_angle: Some(118.),
    };
    let locations =
        [2., 12., -2.].map(|x| Location::translation(x, 0., 2.).expect("finite position"));
    let cut = part.hole(&locations, 1., options)?;
    let point = 1. / golf_spaces::real::tan(59_f64.to_radians());
    volume_is(&part, 400. - 2. * PI * (2. + point / 3.));
    assert_eq!(cut.holes.len(), 3);
    assert_eq!(cut.changes.created.faces.len(), 4);
    let miss = &cut.holes[1];
    assert!(miss.faces.is_empty() && miss.bore_faces.is_empty() && miss.entry_rim.is_none());
    for i in [0, 2] {
        let hole = &cut.holes[i];
        assert_eq!(hole.faces.len(), 2);
        assert_eq!(hole.bore_faces.len(), 1);
        let wall = hole.bore_faces[0];
        assert!(hole.faces.contains(&wall));
        assert_eq!(wall.kind(&part)?, golf_modelling_api::SurfaceKind::Cylinder);
        let bounds = wall.bounding_box(&part)?;
        assert!(bounds.min.z.abs() <= ROUNDING && (bounds.max.z - 2.).abs() <= ROUNDING);
        let rim = hole.entry_rim.expect("a circular mouth");
        assert!(wall.edges(&part)?.contains(&rim));
        let centre = rim.axis(&part)?.expect("circle").origin();
        assert!((centre - locations[i].position()).length() <= ROUNDING);
    }
    Ok(())
}

#[test]
fn the_bore_starts_below_the_recess() -> golf_modelling_api::Result<()> {
    let (plate, top) = plate();
    let options = HoleOptions {
        depth: Some(2.5),
        tip_angle: Some(90.),
    };
    for counterbore in [true, false] {
        let mut part = plate.fork()?;
        let edit = if counterbore {
            part.counter_bore_hole(&[top], 1., 2., 1., options)?
        } else {
            // The sink's tip is past the cylinder, inside the drill point.
            let shallow = HoleOptions {
                depth: Some(1.5),
                ..options
            };
            part.counter_sink_hole(&[top], 1., 2., shallow, 90.)?
        };
        let hole = &edit.holes[0];
        assert_eq!(hole.bore_faces.len(), 1);
        let rim = hole.entry_rim.expect("the start of the narrow wall");
        assert!((rim.radius(&part)?.expect("circle") - 1.).abs() <= ROUNDING);
        assert!((rim.axis(&part)?.expect("circle").origin().z - 1.).abs() <= ROUNDING);
    }
    Ok(())
}

#[test]
fn a_side_drill_finds_its_rim_far_from_the_origin() -> golf_modelling_api::Result<()> {
    let offset = Location::translation(1e6, -1e6, 1e6)?;
    let mut part = Part::cuboid(10., 10., 10., Some(&offset))?;
    let side = ((offset * Location::translation(5., 0., 0.)?)? * Location::rotation(0., 90., 0.)?)?;
    let options = HoleOptions {
        depth: Some(2.),
        tip_angle: Some(118.),
    };
    let cut = part.hole(&[side], 1., options)?;
    let rim = cut.holes[0].entry_rim.expect("a circular entry");
    let centre = rim.axis(&part)?.expect("circle").origin();
    assert!((centre - side.position()).length() <= ROUNDING);
    Ok(())
}

#[test]
fn a_drill_without_a_circular_entry_does_not_report_the_point_as_its_rim()
-> golf_modelling_api::Result<()> {
    let (mut part, top) = plate();
    let tilted = (top * Location::rotation(0., 25., 0.)?)?;
    let options = HoleOptions {
        depth: Some(2.),
        tip_angle: Some(118.),
    };
    let cut = part.hole(&[tilted, tilted], 1., options)?;
    assert_eq!(cut.holes.len(), 2);
    assert_eq!(cut.holes[0].bore_faces.len(), 1);
    assert!(cut.holes[0].entry_rim.is_none());
    assert!(cut.holes[1].faces.is_empty());
    assert!(cut.holes[1].bore_faces.is_empty() && cut.holes[1].entry_rim.is_none());
    Ok(())
}

#[test]
fn an_invalid_drill_point_leaves_the_part_unchanged() {
    let (mut part, top) = plate();
    let revision = part.part().key();
    for (depth, angle) in [
        (None, 118.),
        (Some(1.), 0.),
        (Some(1.), 180.),
        (Some(1.), 180.0_f64.next_down()),
        (Some(1.), f64::NAN),
    ] {
        let options = HoleOptions {
            depth,
            tip_angle: Some(angle),
        };
        let error = part
            .hole(&[top], 1., options)
            .expect_err("invalid drill point");
        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(part.part().key(), revision);
    }
    let options = HoleOptions {
        depth: Some(1.),
        tip_angle: Some(118.),
    };
    for result in [
        part.counter_bore_hole(&[top], 1., 2., 1., options),
        part.counter_sink_hole(&[top], 1., 2., options, 90.),
        part.counter_sink_hole(
            &[top],
            1.,
            2.,
            HoleOptions {
                depth: Some(1.25),
                ..options
            },
            90.,
        ),
    ] {
        assert_eq!(
            result.expect_err("recess reaches the point").kind,
            ErrorKind::InvalidArgument
        );
    }
    assert_eq!(part.part().key(), revision);
}

#[test]
fn a_counterbore_and_a_countersink_widen_the_top_of_a_hole() {
    let (plate, top) = plate();
    let mut bored = plate.fork().expect("the alternative uses its own stream");
    bored
        .counter_bore_hole(&[top], 1., 2., 1., None)
        .expect("a counterbore");
    volume_is(&bored, 400. - 3. * PI - 4. * PI);
    // Sides 90° apart: the cone narrows from 2 to 1 over a depth of 1.
    let mut sunk = plate.fork().expect("the alternative uses its own stream");
    sunk.counter_sink_hole(&[top], 1., 2., None, 90.)
        .expect("a countersink");
    volume_is(&sunk, 400. - PI * (4. + 2. + 1.) / 3. - 3. * PI);
}

#[test]
fn a_bore_deeper_than_its_hole_and_a_countersink_past_its_floor_cut_as_build123ds_do() {
    let (plate, top) = plate();
    // The bore is all of a hole 2 deep under a bore 3 deep.
    let mut bored = plate.fork().expect("the alternative uses its own stream");
    bored
        .counter_bore_hole(&[top], 1., 2., 3., Some(2.))
        .expect("a deep counterbore");
    volume_is(&bored, 400. - 12. * PI);
    // A cone narrowing from 2 at the top by 1 for each 1 down: it meets the hole 1 down and its
    // tip, 2 down, is past a floor 1.5 down.
    let mut sunk = plate.fork().expect("the alternative uses its own stream");
    sunk.counter_sink_hole(&[top], 1., 2., Some(1.5), 90.)
        .expect("a countersink past the floor");
    let tip = PI * 0.5 * 0.5 * 0.5 / 3.;
    volume_is(&sunk, 400. - 7. * PI / 3. - 0.5 * PI - tip);
    // Only 0.5 deep: the hole is inside the cone.
    let mut sunk = plate.fork().expect("the alternative uses its own stream");
    sunk.counter_sink_hole(&[top], 1., 2., Some(0.5), 90.)
        .expect("a countersink deeper than its hole");
    volume_is(&sunk, 400. - PI * 4. * 2. / 3.);
}

#[test]
fn holes_at_several_locations_are_cut_together() {
    let (plate, _) = plate();
    let tops = [-2.5, 2.5].map(|x| Location::translation(x, 0., 2.).expect("finite location"));
    volume_is(
        &{
            let mut part = plate.fork().expect("the alternative uses its own stream");
            part.hole(&tops, 1., None).expect("two holes");
            part
        },
        400. - 8. * PI,
    );
}

#[test]
fn holes_that_cannot_be_made_are_refused() {
    let (mut plate, top) = plate();
    for result in [
        plate.hole(&[], 1., None),
        plate.hole(&[top], 0., None),
        plate.counter_bore_hole(&[top], 2., 1., 1., None),
        plate.counter_sink_hole(&[top], 2., 1., None, 90.),
        plate.counter_sink_hole(&[top], 1., 2., None, 180.),
    ] {
        let error = result.expect_err("a hole that cannot be made");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

#[test]
fn a_split_keeping_both_sides_gives_each_as_a_solid_of_its_own() {
    let (plate, _) = plate();
    let mut both = plate.fork().expect("the alternative uses its own stream");
    both.split(&Plane::XY, Keep::Both).expect("both halves");
    assert_eq!(both.num_solids(), 2);
    volume_is(&both, 400.);
    let halves = both.solids().expect("its solids");
    let mut heights = halves
        .iter()
        .map(|half| {
            volume_is(half, 200.);
            let b = half.bounding_box().expect("a box");
            (b.min.z, b.max.z)
        })
        .collect::<Vec<_>>();
    heights.sort_by(|a, b| a.0.total_cmp(&b.0));
    for ((low, high), (want_low, want_high)) in heights.into_iter().zip([(-2., 0.), (0., 2.)]) {
        assert!(
            (low - want_low).abs() <= ROUNDING && (high - want_high).abs() <= ROUNDING,
            "a half from {low} to {high}"
        );
    }
}

#[test]
fn a_split_keeps_the_side_of_the_plane_asked_for() {
    let (plate, _) = plate();
    let mut above = plate.fork().expect("the alternative uses its own stream");
    above
        .split(&Plane::XY, Keep::Above)
        .expect("the upper half");
    volume_is(&above, 200.);
    let b = above.bounding_box().expect("a box");
    assert!(
        (b.min.z - 0.).abs() <= ROUNDING && (b.max.z - 2.).abs() <= ROUNDING,
        "{b:?}"
    );
    let mut below = plate.fork().expect("the alternative uses its own stream");
    below
        .split(&Plane::XY, Keep::Below)
        .expect("the lower half");
    let b = below.bounding_box().expect("a box");
    assert!(
        (b.min.z + 2.).abs() <= ROUNDING && (b.max.z - 0.).abs() <= ROUNDING,
        "{b:?}"
    );
    // A plane through the middle at 45° halves a cube.
    let mut cube = Part::cuboid(10., 10., 10., None).expect("a cube");
    let tilted = Plane::new(
        golf_modelling_api::Point3::ZERO,
        Vector3::Y,
        Vector3::new(1., 0., 1.),
    )
    .expect("a plane");
    volume_is(
        &{
            cube.split(&tilted, Keep::Above).expect("half a cube");
            cube
        },
        500.,
    );
    // A plane far from the part keeps all of it on one side and none on the other.
    let mut high = plate.fork().expect("the alternative uses its own stream");
    high.move_by(&Location::translation(0., 0., 40.).expect("finite location"))
        .expect("the fixture operation accepts");
    volume_is(
        &{
            let mut part = high.fork().expect("the alternative uses its own stream");
            part.split(&Plane::XY, Keep::Above).expect("all of it");
            part
        },
        400.,
    );
    let mut none = high.fork().expect("the alternative uses its own stream");
    none.split(&Plane::XY, Keep::Below).expect("none of it");
    assert_eq!(none.faces().len(), 0);
}

/// How near, relative to the larger, two integrated areas or volumes of one shape must be.
const SAME_MEASURE: f64 = 1e-9;

/// `part` intersected with a box on the side of `plane` that `side` says, 1 for the side its normal
/// points to and -1 for the other, reaching past the part: a split as an intersection.
fn through_a_box(part: &Part, plane: &Plane, side: f64) -> Part {
    let bounds = part.bounding_box().expect("a box");
    let diagonal = bounds.size().length();
    let middle = plane.to_local(bounds.centre());
    let (width, depth) = (2. * diagonal + 1., middle.z.abs() + diagonal + 1.);
    let at = (plane.location().expect("a plane's location")
        * Location::translation(middle.x, middle.y, side * depth / 2.).expect("finite"))
    .expect("a location");
    let half = Part::cuboid(width, width, depth, Some(&at)).expect("a box");
    let mut kept = part.fork().expect("the alternative uses its own stream");
    kept.intersect(&half).expect("the intersection");
    kept
}

/// Solids, faces, edges, vertices, then volume and area.
fn measures(part: &Part) -> ([usize; 4], [f64; 2]) {
    let measured = match part.num_faces() {
        0 => [0.; 2],
        _ => [
            part.volume().expect("a closed part"),
            part.area().expect("faces with domains"),
        ],
    };
    (
        [
            part.num_solids(),
            part.num_faces(),
            part.num_edges(),
            part.num_vertices(),
        ],
        measured,
    )
}

fn same_measures(found: &Part, expected: &Part) {
    let (counts, [volume, area]) = measures(found);
    let (want_counts, [want_volume, want_area]) = measures(expected);
    assert_eq!(counts, want_counts);
    for (x, want) in [(volume, want_volume), (area, want_area)] {
        assert!(
            (x - want).abs() <= SAME_MEASURE * x.abs().max(want.abs()),
            "{x}, not {want}"
        );
    }
}

/// A plate 10 × 10 × 4 about the origin with a hole of radius 2 through it, and a block 10 × 10 × 4
/// with a step 5 wide and 2 high on its top.
fn split_fixtures() -> Vec<Part> {
    let (plate, _) = plate();
    let hole = Part::cylinder(
        2.,
        10.,
        Some(&Location::translation(0., 0., -5.).expect("finite")),
    )
    .expect("a cylinder");
    let holed = Part::difference(&plate, &[&hole]).expect("a holed plate");
    let mut stepped = plate.fork().expect("the alternative uses its own stream");
    let step = Part::cuboid(
        5.,
        10.,
        2.,
        Some(&Location::translation(2.5, 0., 3.).expect("finite")),
    )
    .expect("a step");
    stepped.fuse(&step).expect("a stepped block");
    vec![plate, holed, stepped]
}

#[test]
fn a_split_gives_what_intersecting_with_a_box_on_that_side_gives() {
    let tilted = Plane::new(
        golf_modelling_api::Point3::new(0.5, 0., 0.25),
        Vector3::Y,
        Vector3::new(1., 0., 1.),
    )
    .expect("a plane");
    let planes = [
        Plane::XY,
        Plane::XZ,
        tilted,
        // Along the stepped block's step and the plate's top.
        Plane::XY.offset(2.).expect("a plane"),
    ];
    for part in split_fixtures() {
        for plane in &planes {
            for (keep, side) in [(Keep::Above, 1.), (Keep::Below, -1.)] {
                let mut split = part.fork().expect("the alternative uses its own stream");
                split.split(plane, keep).expect("the split");
                assert!(split.is_valid(), "{:?}", split.validate());
                same_measures(&split, &through_a_box(&part, plane, side));
            }
        }
    }
}

#[test]
fn a_split_keeping_both_sides_gives_each_solid_of_the_two_halves() {
    let tilted = Plane::new(
        golf_modelling_api::Point3::new(0.5, 0., 0.25),
        Vector3::Y,
        Vector3::new(1., 0., 1.),
    )
    .expect("a plane");
    let planes = [Plane::XZ, Plane::XY.offset(1.).expect("a plane"), tilted];
    for part in split_fixtures() {
        for plane in &planes {
            let mut both = part.fork().expect("the alternative uses its own stream");
            both.split(plane, Keep::Both).expect("both sides");
            assert!(both.is_valid(), "{:?}", both.validate());
            // In order of how far the middle of each solid's box is along the plane's normal.
            let by_side = |solids: Vec<Part>| {
                let mut solids = solids
                    .into_iter()
                    .map(|s| {
                        let middle = s.bounding_box().expect("a box").centre();
                        (plane.to_local(middle).z, s)
                    })
                    .collect::<Vec<_>>();
                solids.sort_by(|a, b| a.0.total_cmp(&b.0));
                solids.into_iter().map(|(_, s)| s).collect::<Vec<_>>()
            };
            let found = by_side(both.solids().expect("its solids"));
            let expected = by_side(
                [1., -1.]
                    .into_iter()
                    .flat_map(|side| {
                        through_a_box(&part, plane, side)
                            .solids()
                            .expect("its solids")
                    })
                    .collect(),
            );
            assert_eq!(found.len(), expected.len());
            for (found, expected) in found.iter().zip(&expected) {
                same_measures(found, expected);
                let (b, want) = (
                    found.bounding_box().expect("a box"),
                    expected.bounding_box().expect("a box"),
                );
                assert!(
                    (b.min - want.min).length() <= ROUNDING
                        && (b.max - want.max).length() <= ROUNDING,
                    "{b:?}, not {want:?}"
                );
            }
        }
    }
}

/// A 40 by 40 square sheet in the plane at height `z`, facing up.
fn sheet_at(z: f64) -> Part {
    golf_modelling_api::Sketch::rectangle(40., 40.)
        .and_then(|s| s.face())
        .and_then(|sheet| sheet.placed_at(&[Location::translation(0., 0., z)?]))
        .expect("a sheet")
        .remove(0)
}

#[test]
fn a_split_by_a_sheet_keeps_the_side_its_face_points_to_or_both() {
    let (plate, _) = plate();
    let mut above = plate.fork().expect("the alternative uses its own stream");
    above.split_by(&sheet_at(1.), Keep::Above).expect("the top");
    volume_is(&above, 100.);
    let mut below = plate.fork().expect("the alternative uses its own stream");
    below
        .split_by(&sheet_at(1.), Keep::Below)
        .expect("the bottom");
    volume_is(&below, 300.);
    let mut both = plate.fork().expect("the alternative uses its own stream");
    both.split_by(&sheet_at(1.), Keep::Both).expect("both");
    assert_eq!(both.num_solids(), 2);
    volume_is(&both, 400.);
    // A sheet resting on the top only touches it.
    let error = plate
        .fork()
        .expect("the alternative uses its own stream")
        .split_by(&sheet_at(2.), Keep::Both)
        .expect_err("a sheet that only touches");
    assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
}

#[test]
fn a_split_by_a_sheet_facing_down_keeps_the_side_below_as_above() {
    let (plate, _) = plate();
    let mut down = sheet_at(0.);
    down.move_by(
        &(Location::translation(0., 0., 1.).expect("finite location")
            * Location::rotation(180., 0., 0.).expect("finite location"))
        .expect("finite product"),
    )
    .expect("the fixture operation accepts");
    for (keep, volume) in [(Keep::Above, 300.), (Keep::Below, 100.)] {
        let mut split = plate.fork().expect("the alternative uses its own stream");
        split.split_by(&down, keep).expect("the split");
        assert_eq!(split.num_solids(), 1);
        volume_is(&split, volume);
    }
}

#[test]
fn a_split_by_a_sheet_that_cuts_no_solid_is_refused_and_solids_it_misses_take_its_surfaces_side() {
    let (plate, _) = plate();
    for keep in [Keep::Above, Keep::Below, Keep::Both] {
        let error = plate
            .fork()
            .expect("the alternative uses its own stream")
            .split_by(&sheet_at(100.), keep)
            .expect_err("a sheet that cuts no solid");
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert_eq!(
            error.message,
            "a tool that cuts no solid is not supported yet"
        );
    }
    // A second plate past the sheet's edge and above its plane, beside the plate it cuts.
    let mut two = plate.fork().expect("the alternative uses its own stream");
    let mut beside = plate.fork().expect("the alternative uses its own stream");
    beside
        .move_by(&Location::translation(30., 0., 20.).expect("finite location"))
        .expect("the fixture operation accepts");
    two.fuse(&beside).expect("two plates apart");
    assert_eq!(two.num_solids(), 2);
    for (keep, volume) in [(Keep::Above, 500.), (Keep::Below, 300.)] {
        let mut split = two.fork().expect("the alternative uses its own stream");
        split.split_by(&sheet_at(1.), keep).expect("the split");
        volume_is(&split, volume);
    }
}

/// Sheets at z = 0 and z = 1, both facing up, leave the middle of the plate between them on both
/// sides: keeping both takes it, keeping one side is refused.
#[test]
fn a_split_by_two_sheets_facing_the_same_way_keeps_both_sides_and_refuses_one() {
    let (plate, _) = plate();
    let lower = sheet_at(0.);
    let upper = sheet_at(1.);
    let (mut tool, _) = lower.part().fork().expect("the sheet forks");
    tool.edit(|op| golf_ops::apply_gather(op, &[upper.part()]).map(|_| ()))
        .expect("the sheets are gathered");
    let tool = Part::from_part(tool).expect("a part");
    let mut both = plate.fork().expect("the alternative uses its own stream");
    both.split_by(&tool, Keep::Both).expect("both sides");
    assert_eq!(both.num_solids(), 3);
    volume_is(&both, 400.);
    for keep in [Keep::Above, Keep::Below] {
        let error = plate
            .fork()
            .expect("the alternative uses its own stream")
            .split_by(&tool, keep)
            .expect_err("a solid on both sides");
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
    }
}

/// The plate with a 40 by 40 sheet at z = -10, facing up, and a point at (0, 0, 10) beside its
/// solid.
fn plate_with_a_sheet_and_a_point() -> Part {
    let (plate, _) = plate();
    let sheet = sheet_at(-10.);
    let (mut part, _) = plate.part().fork().expect("the plate forks");
    part.edit(|op| {
        golf_ops::apply_gather(op, &[sheet.part()])?;
        let mut batch = op.batch()?;
        let point = batch.add_vertex(
            golf_modelling_api::Point3::new(0., 0., 10.),
            golf_core::part::BASE_TOLERANCE,
        )?;
        let shell = batch.add_shell_contents(golf_core::part::ShellContents::Point(point))?;
        batch.add_wireframe(shell, None)?;
        batch.materialize()?;
        Ok::<_, golf_ops::OpError>(())
    })
    .expect("the sheet and the point are added");
    Part::from_part(part).expect("a part")
}

#[test]
fn a_split_cuts_only_solids_and_leaves_sheets_and_wires_as_they_are() {
    let part = plate_with_a_sheet_and_a_point();
    assert_eq!(
        (part.num_solids(), part.num_sheets(), part.num_wireframes()),
        (1, 1, 1)
    );
    for (keep, solids, volume) in [
        (Keep::Above, 1, 100.),
        (Keep::Below, 1, 300.),
        (Keep::Both, 2, 400.),
    ] {
        let mut split = part.fork().expect("the alternative uses its own stream");
        split
            .split(&Plane::XY.offset(1.).expect("a plane"), keep)
            .expect("the split");
        let mut split_by = part.fork().expect("the alternative uses its own stream");
        split_by.split_by(&sheet_at(1.), keep).expect("the split");
        for found in [split, split_by] {
            assert!(found.is_valid(), "{:?}", found.validate());
            assert_eq!(
                (
                    found.num_solids(),
                    found.num_sheets(),
                    found.num_wireframes()
                ),
                (solids, 1, 1),
                "{keep:?}"
            );
            let ids = |part: &Part| {
                (
                    part.sheets()
                        .iter()
                        .map(|s| s.debug_record_key())
                        .collect::<Vec<_>>(),
                    part.wireframes()
                        .iter()
                        .map(|w| w.debug_record_key())
                        .collect::<Vec<_>>(),
                )
            };
            assert_eq!(ids(&found), ids(&part), "{keep:?}");
            let solid_volume = found
                .solids()
                .expect("its solids")
                .iter()
                .map(|s| s.volume().expect("a closed solid"))
                .sum::<f64>();
            assert!(
                (solid_volume - volume).abs() <= INTEGRATED * volume,
                "{solid_volume} mm³, expected {volume}"
            );
        }
    }
}

#[test]
fn drilling_groups_faces_by_the_locations_that_cut_them() -> golf_modelling_api::Result<()> {
    let mut plate = Part::cuboid(20., 10., 4., None)?;
    let locations = [
        Location::translation(-4., 0., 2.)?,
        Location::translation(50., 0., 2.)?,
        Location::translation(4., 0., 2.)?,
    ];
    let before = plate
        .faces()
        .highest(&plate, &golf_modelling_api::Axis::Z)?[0];
    let edit = plate.hole(&locations, 1., None)?;
    assert_eq!(
        edit.holes
            .iter()
            .map(|hole| hole.faces.len())
            .collect::<Vec<_>>(),
        [1, 0, 1]
    );
    assert_ne!(edit.holes[0].faces[0], edit.holes[2].faces[0]);
    assert_eq!(edit.changes.created.faces.len(), 2);
    assert!(edit.changes.modified.faces.contains(&before));
    Ok(())
}
