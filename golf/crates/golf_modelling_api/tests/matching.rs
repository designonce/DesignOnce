/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The face matching part of the contract in CONTRACT.md.

use golf_modelling_api::EntityId;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::FaceChange;
use golf_modelling_api::FaceMatch;
use golf_modelling_api::Keep;
use golf_modelling_api::Location;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Tolerance;
use golf_modelling_api::Vector3;
use golf_modelling_api::export_step;
use golf_modelling_api::import_step;

/// How far a computed radius or normal may be from its closed form by rounding.
const ROUNDING: f64 = 1e-9;

fn changes(matches: &[FaceMatch]) -> Vec<FaceChange> {
    let mut changes = matches.iter().map(|m| m.change).collect::<Vec<_>>();
    changes.sort();
    changes
}

/// A 20 x 20 x 10 box about the origin.
fn block() -> Part {
    Part::cuboid(20., 20., 10., None).expect("a box")
}

#[test]
fn a_part_read_back_from_a_step_file_has_every_face_identical_under_other_ids() {
    let mut part = block();
    part.cut(&Part::cylinder(3., 10., None).expect("a pin"))
        .expect("a hole through the box");
    let text = export_step(&[&part]).expect("the part writes");
    let read = import_step(text.as_bytes(), &Default::default())
        .expect("the file reads back")
        .parts
        .remove(0);
    let matches = part.match_faces(&read, 1e-6).expect("the parts match");
    assert_eq!(changes(&matches), vec![FaceChange::Identical; 7]);
    // Each face of each part is in one match.
    let side = |i: usize| {
        let mut faces = matches
            .iter()
            .flat_map(|m| m.faces[i].iter().copied())
            .collect::<Vec<EntityId>>();
        faces.sort();
        faces
    };
    let own = |p: &Part| {
        let mut faces = p.faces().iter().map(|f| f.id()).collect::<Vec<_>>();
        faces.sort();
        faces
    };
    assert_eq!((side(0), side(1)), (own(&part), own(&read)));
}

#[test]
fn a_hole_added_reshapes_the_faces_it_goes_through_and_adds_its_wall() {
    let mut holed = block();
    holed
        .cut(&Part::cylinder(3., 10., None).expect("a pin"))
        .expect("a hole through the box");
    let matches = block()
        .match_faces(&holed, Tolerance::Default)
        .expect("the parts match");
    assert_eq!(
        changes(&matches),
        [
            vec![FaceChange::Identical; 4],
            vec![FaceChange::Reshaped; 2],
            vec![FaceChange::Added],
        ]
        .concat()
    );
    let added = matches
        .iter()
        .find(|m| m.change == FaceChange::Added)
        .expect("the hole's wall");
    assert!(added.faces[0].is_empty());
    let wall = holed
        .face(&added.faces[1][0])
        .expect("a face of the holed box");
    let radius = wall
        .radius(&holed)
        .expect("the radius is found")
        .expect("a round face");
    assert!((radius - 3.).abs() <= ROUNDING, "{radius}");
}

#[test]
fn a_longer_box_moves_its_end_and_reshapes_its_sides() {
    let mut longer = Part::cuboid(30., 20., 10., None).expect("a box");
    longer
        .move_by(&Location::translation(5., 0., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    let matches = block()
        .match_faces(&longer, Tolerance::Default)
        .expect("the parts match");
    // The end at x = -10 stays; the one at x = 10 is now at x = 20.
    assert_eq!(
        changes(&matches),
        [
            vec![FaceChange::Identical],
            vec![FaceChange::Reshaped; 4],
            vec![FaceChange::Added, FaceChange::Removed],
        ]
        .concat()
    );
}

/// A slot 4 wide and 4 deep across the top of [`block`], along `y` where `along_y`, else along x.
fn slotted(along_y: bool) -> Part {
    let (x, y) = match along_y {
        true => (4., 30.),
        false => (30., 4.),
    };
    let mut slot = Part::cuboid(x, y, 4., None).expect("a slot");
    slot.move_by(&Location::translation(0., 0., 5.).expect("finite location"))
        .expect("the fixture operation accepts");
    let mut part = block();
    part.cut(&slot).expect("a slot across the top");
    part
}

#[test]
fn a_slot_across_the_top_splits_it_and_filling_the_slot_merges_it() {
    let slotted = slotted(true);
    let matches = block()
        .match_faces(&slotted, Tolerance::Default)
        .expect("the parts match");
    // The bottom and the ends stay; the two long sides are cut by the slot, whose walls and
    // floor are new.
    assert_eq!(
        changes(&matches),
        [
            vec![FaceChange::Identical; 3],
            vec![FaceChange::Reshaped; 2],
            vec![FaceChange::Split],
            vec![FaceChange::Added; 3],
        ]
        .concat()
    );
    let split = matches
        .iter()
        .find(|m| m.change == FaceChange::Split)
        .expect("the top is split");
    assert_eq!((split.faces[0].len(), split.faces[1].len()), (1, 2));
    let back = slotted
        .match_faces(&block(), Tolerance::Default)
        .expect("the parts match");
    assert_eq!(
        changes(&back),
        [
            vec![FaceChange::Identical; 3],
            vec![FaceChange::Reshaped; 2],
            vec![FaceChange::Merged],
            vec![FaceChange::Removed; 3],
        ]
        .concat()
    );
}

#[test]
fn a_slot_turned_across_the_other_way_regroups_the_top() {
    let matches = slotted(true)
        .match_faces(&slotted(false), Tolerance::Default)
        .expect("the parts match");
    // The two halves of the top each overlap both halves of the other's; the floors overlap
    // where the slots cross, and each slot's walls are on no surface of the other part.
    assert_eq!(
        changes(&matches),
        [
            vec![FaceChange::Identical],
            vec![FaceChange::Reshaped; 5],
            vec![FaceChange::Regrouped],
            vec![FaceChange::Added; 2],
            vec![FaceChange::Removed; 2],
        ]
        .concat()
    );
    let regrouped = matches
        .iter()
        .find(|m| m.change == FaceChange::Regrouped)
        .expect("the top is regrouped");
    assert_eq!((regrouped.faces[0].len(), regrouped.faces[1].len()), (2, 2));
}

#[test]
fn blocks_end_to_end_have_the_faces_where_they_meet_flipped() {
    let mut next = block();
    next.move_by(&Location::translation(20., 0., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    let matches = block()
        .match_faces(&next, Tolerance::Default)
        .expect("the parts match");
    // The sides meet along x = 10; the far ends are on no surface of the other block.
    assert_eq!(
        changes(&matches),
        [
            vec![FaceChange::Reshaped; 4],
            vec![FaceChange::Flipped],
            vec![FaceChange::Added, FaceChange::Removed],
        ]
        .concat()
    );
    let flipped = matches
        .iter()
        .find(|m| m.change == FaceChange::Flipped)
        .expect("the ends that meet");
    let normal = |part: &Part, id: &EntityId| {
        part.face(id)
            .and_then(|f| f.normal(part))
            .expect("a face of the part has a normal")
    };
    let normals = [
        normal(&block(), &flipped.faces[0][0]),
        normal(&next, &flipped.faces[1][0]),
    ];
    assert!(
        (normals[0] - Vector3::X).length() <= ROUNDING
            && (normals[1] + Vector3::X).length() <= ROUNDING,
        "{normals:?}"
    );
}

#[test]
fn halves_of_a_closed_surface_with_the_same_edges_are_reshaped_not_identical() {
    let halves = |part: Part| {
        [Keep::Above, Keep::Below].map(|keep| {
            let mut part = part.fork().expect("the half uses an independent stream");
            part.split(&Plane::XY, keep).expect("a half");
            part
        })
    };
    for part in [
        Part::sphere(5., None).expect("a sphere"),
        Part::torus(10., 2., None).expect("a torus"),
    ] {
        let [upper, lower] = halves(part);
        let matches = upper
            .match_faces(&lower, Tolerance::Default)
            .expect("the parts match");
        // The round faces share their edges only; the flat faces face opposite ways.
        assert_eq!(
            changes(&matches),
            vec![FaceChange::Reshaped, FaceChange::Flipped]
        );
    }
}

#[test]
fn a_tolerance_that_is_not_finite_and_above_zero_is_refused() {
    for tolerance in [0., -0., -1., f64::NAN, f64::INFINITY] {
        let error = block()
            .match_faces(&block(), tolerance)
            .expect_err("the tolerance is refused");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

/// [`block`] moved `x` along the x axis.
fn block_at(x: f64) -> Part {
    let mut part = block();
    part.move_by(&Location::translation(x, 0., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    part
}

#[test]
fn the_default_tolerance_grows_with_the_parts_size() {
    // A million millimetres out, the rounding of the coordinates, 1e-6, is more than golf's base
    // tolerance, and a box moved half of it along x is the same box by default.
    let far = 1e6;
    let shift = 0.5 * golf_spaces::rounding::of(far);
    let (a, b) = (block_at(far), block_at(far + shift));
    let by_default = a
        .match_faces(&b, Tolerance::Default)
        .expect("the parts match");
    assert_eq!(changes(&by_default), vec![FaceChange::Identical; 6]);
    let by_base = a
        .match_faces(&b, golf_core::part::BASE_TOLERANCE)
        .expect("the parts match");
    assert_ne!(changes(&by_base), vec![FaceChange::Identical; 6]);
}
