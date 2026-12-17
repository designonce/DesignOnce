/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The face matching part of the contract in CONTRACT.md.

use golf_modelling_api::Axis;
use golf_modelling_api::CompareOptions;
use golf_modelling_api::EntityId;
use golf_modelling_api::EntityMatches;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::FaceChange;
use golf_modelling_api::FaceMatch;
use golf_modelling_api::Keep;
use golf_modelling_api::Location;
use golf_modelling_api::ModellingFace;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point3;
use golf_modelling_api::Sketch;
use golf_modelling_api::Tolerance;
use golf_modelling_api::Vector3;
use golf_modelling_api::export_step;
use golf_modelling_api::import_step;

/// How far a computed radius or normal may be from its closed form by rounding.
const ROUNDING: f64 = 1e-9;
/// The default comparison distance in millimetres, within which a fitted alignment places points.
const DEFAULT_COMPARISON: f64 = 1e-6;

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
            .flat_map(|m| m.faces[i].iter().map(|f| f.debug_record_key()))
            .collect::<Vec<EntityId>>();
        faces.sort();
        faces
    };
    let own = |p: &Part| {
        let mut faces = p
            .faces()
            .iter()
            .map(|f| f.debug_record_key())
            .collect::<Vec<_>>();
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
    let wall = added.faces[1][0];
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
    let first = block();
    let matches = first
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
    let normal = |part: &Part, face: &golf_modelling_api::ModellingFace| {
        face.normal(part).expect("a face of the part has a normal")
    };
    let normals = [
        normal(&first, &flipped.faces[0][0]),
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

/// Options that compare two parts where they are.
fn in_place() -> CompareOptions {
    CompareOptions {
        transform: Some(Location::IDENTITY),
        ..CompareOptions::default()
    }
}

fn top_of(part: &Part) -> ModellingFace {
    let tops = part.faces().highest(part, &Axis::Z).expect("its top");
    assert_eq!(tops.len(), 1);
    tops[0]
}

/// A rectangle whose long sides cross the block's top, cutting it in three.
fn across_top() -> Sketch {
    Sketch::rectangle(4., 40.)
        .and_then(|s| s.moved(&Location::translation(0., 0., 5.)?))
        .expect("a placed rectangle")
}

#[test]
fn every_face_edge_and_vertex_of_two_equal_boxes_matches_its_counterpart_both_ways() {
    let (before, after) = (block(), block());
    let versions = [before.part().key(), after.part().key()];
    let matches = before
        .compare_entities(&after, in_place())
        .expect("the boxes compare");
    assert_eq!([before.part().key(), after.part().key()], versions);
    for (a, b) in before.faces().iter().zip(after.faces().iter()) {
        assert_eq!(*matches.forward_faces(&[*a]).expect("a face"), [*b]);
        assert_eq!(*matches.reverse_faces(&[*b]).expect("a face"), [*a]);
    }
    for (a, b) in before.edges().iter().zip(after.edges().iter()) {
        assert_eq!(*matches.forward_edges(&[*a]).expect("an edge"), [*b]);
    }
    for (a, b) in before.vertices().iter().zip(after.vertices().iter()) {
        assert_eq!(*matches.forward_vertices(&[*a]).expect("a vertex"), [*b]);
    }
    assert_eq!(matches.transform(), Location::IDENTITY);
    assert!(!matches.ambiguous());
    assert!(matches.complete());
    assert!(matches.issues().is_empty());
    for unmatched in [matches.unmatched_before(), matches.unmatched_after()] {
        assert!(unmatched.faces.is_empty() && unmatched.edges.is_empty());
        assert!(unmatched.vertices.is_empty());
    }
}

#[test]
fn a_hole_leaves_the_top_matched_and_its_wall_unmatched() {
    let before = block();
    let mut after = block();
    after
        .cut(&Part::cylinder(3., 10., None).expect("a pin"))
        .expect("a hole through the box");
    let matches = before
        .compare_entities(&after, in_place())
        .expect("the parts compare");
    let (top, holed_top) = (top_of(&before), top_of(&after));
    assert_eq!(
        *matches.forward_faces(&[top]).expect("the top"),
        [holed_top]
    );
    let wall = after
        .faces()
        .iter()
        .copied()
        .filter(|face| face.radius(&after).expect("a radius").is_some())
        .collect::<Vec<_>>();
    assert_eq!(*matches.unmatched_after().faces, wall);
    assert!(matches.unmatched_before().faces.is_empty());
    assert!(matches.reverse_faces(&wall).expect("the wall").is_empty());
}

#[test]
fn edits_after_the_comparison_change_nothing_it_returns() {
    let (mut before, mut after) = (block(), block());
    let (top, other) = (top_of(&before), top_of(&after));
    let matches = before
        .compare_entities(&after, in_place())
        .expect("the boxes compare");
    after
        .split_face(&other, &across_top())
        .expect("the top splits");
    let found = matches.forward_faces(&[top]).expect("the top");
    assert_eq!(*found, [other]);
    assert_eq!(found[0].resolve(&after).expect("its pieces").len(), 3);

    before
        .split_face(&top, &across_top())
        .expect("the top splits");
    let pieces = top.resolve(&before).expect("its pieces");
    assert_eq!(
        *matches.reverse_faces(&[other]).expect("the other top"),
        [top]
    );
    assert_eq!(
        matches
            .forward_faces(&pieces)
            .expect_err("pieces made later")
            .kind,
        ErrorKind::InvalidArgument
    );
    assert_eq!(
        matches
            .forward_faces(&[other])
            .expect_err("the other part")
            .kind,
        ErrorKind::WrongPart
    );
}

/// A box with a pin beside it as a second body, the box alone its product.
fn box_and_tool() -> Part {
    let pin = Part::cylinder(
        2.,
        10.,
        Some(&Location::translation(30., 0., 0.).expect("aside")),
    )
    .expect("a pin");
    let mut part = Part::union(&[&block(), &pin]).expect("two bodies");
    let boxed = part
        .bodies()
        .into_iter()
        .find(|body| {
            body.isolated(&part)
                .and_then(|p| p.bounding_box())
                .is_ok_and(|b| b.min.x < 0.)
        })
        .expect("the box body");
    part.set_product(&[boxed], &[], &[]).expect("the box alone");
    part
}

#[test]
fn only_each_product_is_compared_unless_every_owner_is_asked_for() {
    let (before, after) = (box_and_tool(), box_and_tool());
    let pin_face = |part: &Part| {
        part.faces()
            .iter()
            .copied()
            .find(|face| face.radius(part).expect("a radius").is_some())
            .expect("the pin's wall")
    };
    let matches = before
        .compare_entities(&after, in_place())
        .expect("the products compare");
    assert_eq!(
        matches
            .forward_faces(&[pin_face(&before)])
            .expect_err("not compared")
            .kind,
        ErrorKind::InvalidArgument
    );
    assert_eq!(matches.unmatched_after().faces.len(), 0);
    let every = before
        .compare_entities(
            &after,
            CompareOptions {
                all_owners: true,
                ..in_place()
            },
        )
        .expect("every owner compares");
    assert_eq!(
        *every.forward_faces(&[pin_face(&before)]).expect("the pin"),
        [pin_face(&after)]
    );
}

#[test]
fn an_empty_product_compares_in_place_and_cannot_be_fitted() {
    let mut empty = block();
    empty.set_product(&[], &[], &[]).expect("nothing chosen");
    let other = block();
    let matches = empty
        .compare_entities(&other, in_place())
        .expect("an empty product compares in place");
    assert_eq!(*matches.unmatched_after().faces, *other.faces());
    assert!(matches.unmatched_before().faces.is_empty());
    let error = empty
        .compare_entities(&other, CompareOptions::default())
        .expect_err("nothing to fit");
    assert_eq!(error.kind, ErrorKind::Alignment);
}

#[test]
fn two_reads_of_one_step_file_match_and_the_result_reads_back_from_its_bytes() {
    let mut part = block();
    part.cut(&Part::cylinder(3., 10., None).expect("a pin"))
        .expect("a hole through the box");
    let text = export_step(&[&part]).expect("the part writes");
    let read = || {
        import_step(text.as_bytes(), &Default::default())
            .expect("the file reads")
            .parts
            .remove(0)
    };
    let (first, second) = (read(), read());
    let matches = first
        .compare_entities(&second, in_place())
        .expect("the reads compare");
    let top = top_of(&first);
    assert_eq!(
        *matches.forward_faces(&[top]).expect("the top"),
        [top_of(&second)]
    );

    let bytes = matches.saved().expect("the comparison saves");
    let detached = EntityMatches::from_saved(&bytes).expect("it reads back");
    let saved_top = ModellingFace::from_saved(&top.saved().expect("saves")).expect("reads");
    let found = detached.forward_faces(&[saved_top]).expect("the top");
    assert_eq!(found[0].resolve(&second).expect("found"), [top_of(&second)]);
    assert_eq!(detached.transform(), matches.transform());
    assert_eq!(detached.complete(), matches.complete());
}

#[test]
fn a_fitted_comparison_gives_the_transform_from_the_second_part_into_the_first() {
    let mut before = block();
    before
        .cut(
            &Part::cylinder(
                2.,
                10.,
                Some(&Location::translation(5., 3., 0.).expect("aside")),
            )
            .expect("a pin"),
        )
        .expect("a hole off centre");
    let moved = (Location::translation(40., -7., 12.).expect("a shift")
        * Location::rotation(0., 0., 30.).expect("a turn"))
    .expect("a move");
    let mut after = before.fork().expect("a copy");
    after.move_by(&moved).expect("the copy moves");
    let matches = before
        .compare_entities(&after, CompareOptions::default())
        .expect("the parts fit");
    let point = Point3::new(1., 2., 3.);
    let back = matches.transform().point(moved.point(point));
    assert!((back - point).length() < DEFAULT_COMPARISON, "{back:?}");
    let top = top_of(&before);
    assert_eq!(matches.forward_faces(&[top]).expect("the top").len(), 1);
    assert!(!matches.ambiguous());
}

/// `block` cut through by a slot across its middle into two solids, and the top before the cut.
fn through_slot() -> (Part, ModellingFace) {
    let mut part = block();
    let top = top_of(&part);
    part.cut(&Part::cuboid(4., 40., 20., None).expect("a slot"))
        .expect("the slot cuts the block in two");
    assert_eq!(part.bodies().len(), 2);
    (part, top)
}

/// The faces of `part` at its top whose centres have negative x, then positive.
fn tops_by_side(part: &Part) -> [ModellingFace; 2] {
    let mut tops = part
        .faces()
        .highest(part, &Axis::Z)
        .expect("the tops")
        .into_vec();
    tops.sort_by(|a, b| {
        let x = |f: &ModellingFace| f.centre(part).expect("a centre").x;
        x(a).total_cmp(&x(b))
    });
    tops.try_into().expect("two pieces of the top")
}

#[test]
fn a_handle_split_across_owners_looks_up_only_its_pieces_that_were_compared() {
    let (mut before, top) = through_slot();
    let left = before
        .bodies()
        .into_iter()
        .find(|body| {
            body.isolated(&before)
                .and_then(|p| p.bounding_box())
                .is_ok_and(|b| b.max.x < 0.)
        })
        .expect("the body at negative x");
    before.set_product(&[left], &[], &[]).expect("one body");
    let (after, _) = through_slot();
    let [after_left, after_right] = tops_by_side(&after);

    let products = before
        .compare_entities(&after, in_place())
        .expect("the parts compare");
    assert_eq!(
        *products.forward_faces(&[top]).expect("the top"),
        [after_left]
    );
    let every = before
        .compare_entities(
            &after,
            CompareOptions {
                all_owners: true,
                ..in_place()
            },
        )
        .expect("every owner compares");
    assert_eq!(
        *every.forward_faces(&[top]).expect("the top"),
        [after_left, after_right]
    );
}

fn moved_by(x: f64) -> Location {
    Location::translation(x, 0., 0.).expect("finite location")
}

/// A block about the origin and another 50 along x, as two bodies of one part, with the body of
/// each.
fn two_blocks() -> (Part, [golf_modelling_api::ModellingBody; 2]) {
    let part = Part::union(&[&block(), &block_at(50.)]).expect("two separate blocks");
    let bodies = part.bodies();
    assert_eq!(bodies.len(), 2);
    let near = |body: &golf_modelling_api::ModellingBody| {
        let only = part.with_only_bodies(&[*body]).expect("one body");
        only.bounding_box().expect("its box").min.x < 0.
    };
    let [a, b] = [bodies[0], bodies[1]];
    match near(&a) {
        true => (part, [a, b]),
        false => (part, [b, a]),
    }
}

#[test]
fn a_scoped_comparison_compares_only_the_chosen_bodies_and_gives_the_original_handles() {
    let (part, [near, far]) = two_blocks();
    let owners = part
        .selected_owners(Some(&[near]))
        .expect("the body's owner");
    assert_eq!(owners.len(), 1);
    let both = part
        .selected_owners(Some(&[far, near, far]))
        .expect("both owners");
    assert_eq!(both.len(), 2, "each owner once, whatever the order");
    let product = part.selected_owners(None).expect("the product's owners");
    assert_eq!(product, both);
    let matches = part
        .compare_entities_scoped(
            Some(&owners),
            &part,
            Some(&owners),
            Location::IDENTITY,
            Tolerance::Default,
        )
        .expect("the chosen bodies compare");
    assert!(matches.complete());
    let tops = part.faces().highest(&part, &Axis::Z).expect("the tops");
    assert_eq!(tops.len(), 2);
    let (chosen, other): (Vec<ModellingFace>, Vec<ModellingFace>) = tops
        .iter()
        .partition(|face| matches.forward_faces(&[**face]).is_ok());
    assert_eq!(chosen.len(), 1);
    assert_eq!(
        matches.forward_faces(&[chosen[0]]).expect("a lookup")[0],
        chosen[0],
        "the handle is the original part's own"
    );
    let error = matches
        .forward_faces(&[other[0]])
        .expect_err("the other body was not compared");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn an_empty_selection_is_refused_and_never_read_as_the_product() {
    let (part, _) = two_blocks();
    assert!(
        part.selected_owners(Some(&[]))
            .expect("no owners")
            .is_empty()
    );
    let error = part
        .compare_entities_scoped(
            Some(&[]),
            &part,
            None,
            Location::IDENTITY,
            Tolerance::Default,
        )
        .expect_err("nothing to compare");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

/// A 10 x 20 x 10 half of [`block`] about the origin.
fn half() -> Part {
    Part::cuboid(10., 20., 10., None).expect("a half")
}

#[test]
fn each_piece_of_a_split_matches_the_whole_under_the_group_transform_alone() {
    use golf_modelling_api::DetailMember;
    let whole = block();
    let (left, right) = (half(), half());
    // The after assembly is 100 along x from the before one, and the group 20 further.
    let worlds = [moved_by(115.), moved_by(125.)];
    let members = |group: Location| -> Vec<(Location, &Part)> {
        worlds
            .iter()
            .zip([&left, &right])
            .map(|(world, part)| ((group * *world).expect("a pose"), part))
            .collect()
    };
    let compare = |group: Location| {
        let after = members(group)
            .into_iter()
            .map(|(pose, part)| DetailMember {
                part,
                owners: None,
                pose,
            })
            .collect::<Vec<_>>();
        let before = [DetailMember {
            part: &whole,
            owners: None,
            pose: Location::IDENTITY,
        }];
        golf_modelling_api::compare_member_entities(&before, &after, Tolerance::Default)
            .expect("the members compare")
    };
    let results = compare(moved_by(-120.));
    assert_eq!(results.len(), 2);
    let top = top_of(&whole);
    for (result, (piece, x)) in results.iter().zip([(&left, -5.), (&right, 5.)]) {
        let shift = result.matches.transform().position();
        assert!((shift.x - x).abs() < ROUNDING && shift.y.abs() < ROUNDING);
        let forward = result.matches.forward_faces(&[top]).expect("a lookup");
        assert_eq!(forward.to_vec(), vec![top_of(piece)]);
        let back = result
            .matches
            .reverse_faces(&[top_of(piece)])
            .expect("a lookup");
        assert_eq!(back.to_vec(), vec![top]);
    }
    // The assembly transform alone leaves the pieces 20 away, where the tops share no area.
    for result in compare(moved_by(-100.)) {
        assert!(
            result
                .matches
                .forward_faces(&[top])
                .expect("a lookup")
                .is_empty()
        );
    }
}

#[test]
fn a_group_needs_one_member_on_a_side() {
    use golf_modelling_api::DetailMember;
    let part = block();
    let member = DetailMember {
        part: &part,
        owners: None,
        pose: Location::IDENTITY,
    };
    for (before, after) in [
        (vec![member, member], vec![member, member]),
        (Vec::<DetailMember>::new(), vec![member]),
    ] {
        let error =
            golf_modelling_api::compare_member_entities(&before, &after, Tolerance::Default)
                .expect_err("not a pair, split or merge");
        assert_eq!(error.kind, ErrorKind::InvalidArgument);
    }
}
