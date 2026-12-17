/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Sketches and chains: profiles a part keeps, their edits, and what is made from them.

use core::f64::consts::PI;
use std::collections::BTreeSet;

use golf_modelling_api::Chain;
use golf_modelling_api::EntityId;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Extruded;
use golf_modelling_api::Location;
use golf_modelling_api::ModellingBody;
use golf_modelling_api::ModellingChain;
use golf_modelling_api::ModellingFace;
use golf_modelling_api::ModellingSketch;
use golf_modelling_api::Part;
use golf_modelling_api::Point2;
use golf_modelling_api::Sketch;

/// How near, relative to it, an integrated volume must be to another.
const INTEGRATED: f64 = 1e-9;

fn near(a: f64, b: f64, size: f64) -> bool {
    (a - b).abs() <= golf_spaces::rounding::of(size)
}

fn rectangle(width: f64, height: f64, z: f64) -> Sketch {
    Sketch::rectangle(width, height)
        .and_then(|s| s.moved(&Location::translation(0., 0., z)?))
        .expect("a placed rectangle")
}

fn area(handle: &ModellingSketch, part: &Part) -> f64 {
    handle.sketch(part).expect("the sketch").area()
}

fn volume_of(part: &Part, body: &ModellingBody) -> f64 {
    part.with_only_bodies(&[*body])
        .and_then(|only| only.volume())
        .expect("the body's volume")
}

fn ids(faces: &[ModellingFace]) -> BTreeSet<EntityId> {
    faces.iter().map(ModellingFace::debug_record_key).collect()
}

/// Checks that each entry's faces are faces of its body.
fn faces_are_on_their_bodies(part: &Part, made: &[Extruded]) {
    for entry in made {
        let on_body = part
            .with_only_bodies(&[entry.body])
            .expect("the body alone")
            .faces()
            .iter()
            .map(ModellingFace::debug_record_key)
            .collect::<BTreeSet<_>>();
        for faces in [&entry.start_faces, &entry.end_faces, &entry.walls] {
            assert!(
                ids(faces).is_subset(&on_body),
                "{faces:?} not on {:?}",
                entry.body
            );
        }
    }
}

#[test]
fn an_edit_of_a_sketch_reaches_every_handle_and_not_a_copy() {
    let mut part = Part::empty().expect("an empty part");
    let sketch = part
        .add_sketch(&Sketch::rectangle(40., 20.).expect("a rectangle"))
        .expect("added");
    let alias = sketch;
    let copy = sketch.copy(&mut part).expect("a copy");
    assert_ne!(copy.debug_record_key(), sketch.debug_record_key());
    assert_eq!(sketch.debug_record_key().to_string(), "Sketch(1v1)");

    let rounded = sketch
        .edit(&mut part, "fillet_corners", |s| s.fillet_corners(5.))
        .expect("the corners round");
    assert_eq!(rounded.debug_record_key(), sketch.debug_record_key());
    let expected = 800. - (4. - PI) * 25.;
    for handle in [sketch, alias, rounded] {
        assert!(
            near(area(&handle, &part), expected, 800.),
            "{}",
            area(&handle, &part)
        );
    }
    assert!(near(area(&copy, &part), 800., 800.));
    assert_eq!(part.sketches().expect("its sketches").len(), 2);

    let before = part.part().key();
    let error = sketch
        .edit(&mut part, "fillet_corners", |s| s.fillet_corners(-1.))
        .expect_err("a negative radius is refused");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!(error.operation, "fillet_corners");
    assert_eq!(part.part().key(), before);
    assert!(near(area(&alias, &part), expected, 800.));
    assert!(near(area(&copy, &part), 800., 800.));
}

#[test]
fn a_sketch_copied_to_another_part_is_its_own() {
    let mut bracket = Part::cuboid(60., 40., 5., None).expect("a bracket");
    let pattern = bracket
        .add_sketch(&rectangle(40., 20., 2.5))
        .expect("a mounting pattern");
    let mut plate = Part::cuboid(80., 50., 3., None).expect("a plate");
    let copy = pattern
        .copy_to(&bracket, &mut plate)
        .expect("copied to the plate");
    copy.edit(&mut plate, "fillet_corners", |s| s.fillet_corners(4.))
        .expect("the plate's copy rounds");

    assert!(near(area(&pattern, &bracket), 800., 800.));
    assert!(near(area(&copy, &plate), 800. - (4. - PI) * 16., 800.));
    assert_eq!(copy.resolve(&plate).expect("it resolves"), vec![copy]);
    assert_eq!(plate.sketches().expect("its sketches"), vec![copy]);
    assert_eq!(bracket.sketches().expect("its sketches"), vec![pattern]);
}

#[test]
fn an_extrusion_clear_of_its_target_changes_nothing() {
    let mut part = Part::cuboid(10., 10., 10., None).expect("a box");
    let target = part.bodies()[0];
    let sketch = part
        .add_sketch(
            &rectangle(4., 4., 5.)
                .translated(50., 0.)
                .expect("moved clear"),
        )
        .expect("added");
    let before = part.part().key();

    let error = sketch
        .extrude_add(&mut part, &target, 3.)
        .expect_err("a detached boss is refused");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert!(error.message.contains("region 0"), "{}", error.message);
    assert_eq!(part.part().key(), before);
    assert_eq!(part.bodies(), vec![target]);
    assert_eq!(sketch.resolve(&part).expect("the sketch"), vec![sketch]);
    assert_eq!(target.resolve(&part).expect("the target"), vec![target]);
}

#[test]
fn a_cut_into_islands_keeps_one_sketch_and_extrudes_a_body_each() {
    let mut part = Part::empty().expect("an empty part");
    let sketch = part
        .add_sketch(&Sketch::rectangle(40., 20.).expect("a rectangle"))
        .expect("added");
    let strip = Sketch::rectangle(4., 30.).expect("a strip");
    sketch
        .edit(&mut part, "cut", |s| s.cut(&strip))
        .expect("the strip cuts it in two");
    assert_eq!(sketch.resolve(&part).expect("it resolves"), vec![sketch]);
    assert_eq!(part.sketches().expect("its sketches"), vec![sketch]);

    let made = sketch
        .extrude(&mut part, 5.)
        .expect("both islands extrude")
        .regions;
    assert_eq!(made.len(), 2);
    assert_ne!(
        made[0].body.debug_record_key(),
        made[1].body.debug_record_key()
    );
    for entry in &made {
        assert_eq!(
            [
                entry.start_faces.len(),
                entry.end_faces.len(),
                entry.walls.len()
            ],
            [1, 1, 4]
        );
        assert!(near(
            entry.start_faces[0].normal(&part).expect("a normal").z,
            -1.,
            1.
        ));
        assert!(near(
            entry.end_faces[0].normal(&part).expect("a normal").z,
            1.,
            1.
        ));
    }
    faces_are_on_their_bodies(&part, &made);
    assert_eq!(part.sketches().expect("its sketches"), vec![sketch]);
}

#[test]
fn a_chain_edit_reaches_its_aliases_and_a_saved_chain_sweeps_again() {
    let mut part = Part::empty().expect("an empty part");
    let line = Chain::polyline(&[
        Point2::new(0., 0.),
        Point2::new(10., 0.),
        Point2::new(10., 8.),
    ])
    .expect("a chain");
    let chain = part.add_chain(&line).expect("added");
    let record = part.debug_record().expect("adding the chain was recorded");
    assert_eq!(record.made_keys, [chain.debug_record_key()]);
    assert_eq!(
        record.made_handles,
        [Some(golf_modelling_api::EntityHandle::Chain(chain))]
    );
    let alias = chain;
    let copy = chain.copy(&mut part).expect("a copy");
    assert_eq!(chain.debug_record_key().to_string(), "Chain(1v1)");
    assert_ne!(copy.debug_record_key(), chain.debug_record_key());

    chain
        .edit(&mut part, "translated", |c| c.translated(0., 5.))
        .expect("the chain moves");
    let moved = line.translated(0., 5.).expect("moved");
    assert_eq!(
        alias.chain(&part).expect("the alias").curves(),
        moved.curves()
    );
    assert_eq!(copy.chain(&part).expect("the copy").curves(), line.curves());

    let made = chain
        .make(&mut part, "extrude_open", |c| c.extrude_open(4.))
        .expect("the chain sweeps a sheet");
    assert_eq!((made.bodies.len(), made.sheets.len()), (0, 1));
    assert_eq!(part.chains().expect("its chains"), vec![chain, copy]);

    let bytes = part.pickle_bytes().expect("the part saves");
    let saved = chain.saved().expect("the handle saves");
    let mut loaded = Part::from_pickle_bytes(&bytes).expect("the part loads");
    let restored = ModellingChain::from_saved_in(&saved, &loaded).expect("the handle loads");
    assert_eq!(
        restored.chain(&loaded).expect("the chain").curves(),
        moved.curves()
    );
    let again = restored
        .make(&mut loaded, "extrude_open", |c| c.extrude_open(-4.))
        .expect("it sweeps again");
    assert_eq!(again.sheets.len(), 1);
    assert_eq!(loaded.sheets().len(), 2);
    assert_eq!(loaded.chains().expect("its chains").len(), 2);
}

/// Two 20 x 20 x 10 boxes 50 apart, each about z = 0.
fn two_boxes() -> Part {
    let a = Part::cuboid(20., 20., 10., None).expect("a box");
    let b = Part::cuboid(
        20.,
        20.,
        10.,
        Some(&Location::translation(50., 0., 0.).expect("moved")),
    )
    .expect("a box");
    let part = Part::union(&[&a, &b]).expect("two bodies");
    assert_eq!(part.num_solids(), 2);
    part
}

#[test]
fn a_boss_and_a_pocket_on_one_body_leave_its_sibling() {
    let mut part = two_boxes();
    let target = part.bodies()[0];
    let sibling = part.bodies()[1];
    let sibling_volume = volume_of(&part, &sibling);
    let boss = Sketch::circle(3.)
        .and_then(|s| s.moved(&Location::translation(0., 0., 5.)?))
        .expect("a circle on the top");
    let boss_handle = part.add_sketch(&boss).expect("added");

    let mut by_boolean = part
        .with_only_bodies(&[target])
        .and_then(|only| only.fork())
        .expect("the target alone");
    by_boolean
        .fuse(&boss.extrude(4.).expect("a pin"))
        .expect("fused");
    let added = boss_handle
        .extrude_add(&mut part, &target, 4.)
        .expect("the boss is added")
        .regions;
    assert_eq!(added.len(), 1);
    assert_eq!(
        [
            added[0].start_faces.len(),
            added[0].end_faces.len(),
            added[0].walls.len()
        ],
        [0, 1, 1]
    );
    faces_are_on_their_bodies(&part, &added);
    let target = added[0].body;
    let volume = volume_of(&part, &target);
    let expected = by_boolean.volume().expect("a volume");
    assert!(
        (volume - expected).abs() <= INTEGRATED * expected,
        "{volume} against {expected}"
    );

    let pocket = part
        .add_sketch(&rectangle(4., 4., 5.).translated(6., 0.).expect("moved"))
        .expect("added");
    let cut = pocket
        .extrude_cut(&mut part, &target, -3.)
        .expect("a blind pocket")
        .regions;
    assert_eq!(cut.len(), 1);
    assert_eq!(
        [
            cut[0].start_faces.len(),
            cut[0].end_faces.len(),
            cut[0].walls.len()
        ],
        [0, 1, 4]
    );
    assert!(near(
        cut[0].end_faces[0].normal(&part).expect("a normal").z,
        1.,
        1.
    ));
    faces_are_on_their_bodies(&part, &cut);
    let after = volume_of(&part, &cut[0].body);
    assert!(
        (after - (volume - 48.)).abs() <= INTEGRATED * volume,
        "{after}"
    );

    let hole = part
        .add_sketch(
            &Sketch::circle(2.)
                .and_then(|s| s.translated(-5., -5.))
                .expect("a circle"),
        )
        .expect("added");
    let hole = hole
        .edit(&mut part, "moved", |s| {
            s.moved(&Location::translation(0., 0., 5.)?)
        })
        .expect("on the top");
    let through = hole
        .extrude_cut(&mut part, &cut[0].body, -12.)
        .expect("a hole through")
        .regions;
    assert_eq!(
        [
            through[0].start_faces.len(),
            through[0].end_faces.len(),
            through[0].walls.len()
        ],
        [0, 0, 1]
    );

    assert_eq!(part.num_solids(), 2);
    assert_eq!(sibling.resolve(&part).expect("the sibling"), vec![sibling]);
    assert!((volume_of(&part, &sibling) - sibling_volume).abs() <= INTEGRATED * sibling_volume);
    assert_eq!(
        part.sketches().expect("its sketches"),
        vec![boss_handle, pocket, hole]
    );
    let loaded = Part::from_pickle_bytes(&part.pickle_bytes().expect("saved")).expect("loaded");
    assert_eq!(loaded.num_solids(), 2);
    assert_eq!(loaded.sketches().expect("its sketches").len(), 3);
}

#[test]
fn a_saved_sketch_extrudes_again_and_each_extrusion_keeps_its_faces() {
    let mut part = Part::empty().expect("an empty part");
    let sketch = part
        .add_sketch(&Sketch::rectangle(30., 20.).expect("a rectangle"))
        .expect("added");
    let plate = sketch.extrude(&mut part, 4.).expect("a plate").regions;
    assert_eq!(plate.len(), 1);
    let top = plate[0].end_faces[0];
    let walls = plate[0].walls.clone();

    let hole = part
        .add_sketch(
            &Sketch::circle(2.)
                .and_then(|s| s.placed_on(&top.plane(&part)?))
                .expect("on the top"),
        )
        .expect("added");
    hole.extrude_cut(&mut part, &plate[0].body, -4.)
        .expect("a hole through the plate");

    let bytes = part.pickle_bytes().expect("the part saves");
    let saved = (
        sketch.saved().expect("saved"),
        top.saved().expect("saved"),
        walls
            .iter()
            .map(|w| w.saved().expect("saved"))
            .collect::<Vec<_>>(),
    );
    let mut loaded = Part::from_pickle_bytes(&bytes).expect("loaded");
    let sketch = ModellingSketch::from_saved_in(&saved.0, &loaded).expect("the sketch");
    let top = ModellingFace::from_saved_in(&saved.1, &loaded).expect("the top");
    assert_eq!(top.resolve(&loaded).expect("the top").len(), 1);
    assert!(near(top.normal(&loaded).expect("a normal").z, 1., 1.));
    for (wall, bytes) in walls.iter().zip(&saved.2) {
        let restored = ModellingFace::from_saved_in(bytes, &loaded).expect("a wall");
        assert_eq!(restored.debug_record_key(), wall.debug_record_key());
        assert_eq!(restored.resolve(&loaded).expect("the wall").len(), 1);
    }

    let below = sketch
        .extrude(&mut loaded, -4.)
        .expect("it extrudes the other way")
        .regions;
    assert_eq!(below.len(), 1);
    assert_ne!(
        below[0].body.debug_record_key(),
        plate[0].body.debug_record_key()
    );
    assert!(near(
        below[0].end_faces[0].normal(&loaded).expect("a normal").z,
        -1.,
        1.
    ));
    assert!(ids(&below[0].walls).is_disjoint(&ids(&walls)));
    assert_eq!(loaded.num_solids(), 2);
    let found = sketch.resolve(&loaded).expect("the sketch");
    assert_eq!(
        found
            .iter()
            .map(ModellingSketch::debug_record_key)
            .collect::<Vec<_>>(),
        vec![sketch.debug_record_key()]
    );
}

/// A 40 x 30 x 4 plate about the origin, its top at z = 2.
fn plate() -> Part {
    Part::cuboid(40., 30., 4., None).expect("a plate")
}

/// One sketch of `part`: circles of radius 2 about `centres`, on the plate's top.
fn circles(part: &mut Part, centres: &[(f64, f64)]) -> ModellingSketch {
    let placed = centres
        .iter()
        .map(|&(x, y)| Sketch::circle(2.).and_then(|c| c.moved(&Location::translation(x, y, 2.)?)))
        .collect::<golf_modelling_api::Result<Vec<_>>>()
        .expect("placed circles");
    let (first, rest) = placed.split_first().expect("a circle");
    part.add_sketch(&first.fuse_all(rest).expect("the circles"))
        .expect("added")
}

/// The indices, in the order an extrusion gives the sketch's regions, of the regions beyond `x`.
fn regions_beyond(part: &Part, sketch: &ModellingSketch, x: f64) -> Vec<usize> {
    let mut probe = Part::empty().expect("an empty part");
    let made = sketch
        .copy_to(part, &mut probe)
        .and_then(|copy| copy.extrude(&mut probe, 1.))
        .expect("the regions extruded")
        .regions;
    (0..made.len())
        .filter(|&i| {
            probe
                .with_only_bodies(&[made[i].body])
                .and_then(|only| only.centre())
                .expect("its centre")
                .x
                > x
        })
        .collect()
}

/// Checks that a refused extrusion named `regions` and left the part, its sketch and its body as
/// they were.
fn refused_at(
    error: golf_modelling_api::ModelError,
    regions: &[usize],
    what: &str,
    part: &Part,
    before: (golf_core::part::PartKey, f64),
    sketch: &ModellingSketch,
    target: &ModellingBody,
) {
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert!(
        error.message.contains(&format!(
            "region {} of the sketch {what}",
            regions
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )),
        "{}",
        error.message
    );
    assert_eq!(part.part().key(), before.0);
    assert_eq!(part.bodies(), vec![*target]);
    assert_eq!(volume_of(part, target), before.1);
    assert_eq!(sketch.resolve(part).expect("the sketch"), vec![*sketch]);
    assert_eq!(target.resolve(part).expect("the target"), vec![*target]);
}

#[test]
fn a_notch_across_the_edge_cuts_and_a_pattern_with_a_hole_off_the_plate_cuts_none() {
    let mut part = plate();
    let target = part.bodies()[0];
    let full = volume_of(&part, &target);
    let notch = circles(&mut part, &[(20., 0.)]);
    let [cut]: [_; 1] = notch
        .extrude_cut(&mut part, &target, -4.)
        .expect("the notch cuts")
        .regions
        .try_into()
        .expect("one body");
    let notched = volume_of(&part, &cut.body);
    assert!(near(notched, full - 0.5 * PI * 4. * 4., full));

    let pattern = circles(&mut part, &[(-10., -8.), (-10., 8.), (100., 0.), (10., 8.)]);
    let clear = regions_beyond(&part, &pattern, 50.);
    let before = (part.part().key(), notched);
    let error = pattern
        .extrude_cut(&mut part, &cut.body, -4.)
        .expect_err("a hole off the plate is refused");
    refused_at(
        error,
        &clear,
        "would remove no material from the body",
        &part,
        before,
        &pattern,
        &cut.body,
    );
}

#[test]
fn bosses_with_one_clear_of_the_plate_add_neither() {
    let mut part = plate();
    let target = part.bodies()[0];
    let bosses = circles(&mut part, &[(0., 0.), (100., 0.)]);
    let clear = regions_beyond(&part, &bosses, 50.);
    let before = (part.part().key(), volume_of(&part, &target));
    let error = bosses
        .extrude_add(&mut part, &target, 5.)
        .expect_err("a detached boss is refused");
    refused_at(
        error,
        &clear,
        "would not touch the body",
        &part,
        before,
        &bosses,
        &target,
    );
}

/// A centred 4 x 4 x 2 box, with a sketch of an 8 x 8 square at z = -2 and circles of radius 1
/// about `(x, 0)` for each of `far`.
fn box_in_a_square(far: &[f64]) -> (Part, ModellingBody, ModellingSketch) {
    let mut part = Part::cuboid(4., 4., 2., None).expect("a box");
    let target = part.bodies()[0];
    let circles = far
        .iter()
        .map(|&x| Sketch::circle(1.).and_then(|c| c.moved(&Location::translation(x, 0., -2.)?)))
        .collect::<golf_modelling_api::Result<Vec<_>>>()
        .expect("the circles");
    let sketch = rectangle(8., 8., -2.)
        .fuse_all(&circles)
        .expect("the square and circles");
    let sketch = part.add_sketch(&sketch).expect("added");
    (part, target, sketch)
}

#[test]
fn a_square_round_the_box_cuts_it_away_and_a_circle_off_it_cuts_nothing() {
    let (mut part, target, square) = box_in_a_square(&[]);
    let left = square
        .extrude_cut(&mut part, &target, 4.)
        .expect("the square takes the box away");
    assert!(left.regions.is_empty());
    assert_eq!(left.changes.removed.bodies, vec![target]);
    assert!(part.bodies().is_empty());
    assert_eq!(target.resolve(&part).expect("the box"), vec![]);

    for far in [&[15.][..], &[15., 25.]] {
        let (mut part, target, sketch) = box_in_a_square(far);
        let missed = regions_beyond(&part, &sketch, 10.);
        assert_eq!(missed.len(), far.len());
        let before = (part.part().key(), volume_of(&part, &target));
        let error = sketch
            .extrude_cut(&mut part, &target, 4.)
            .expect_err("a circle off the box is refused");
        refused_at(
            error,
            &missed,
            "would remove no material from the body",
            &part,
            before,
            &sketch,
            &target,
        );
    }
}

#[test]
fn a_square_round_the_box_adds_to_it_and_a_circle_off_it_adds_nothing() {
    let (mut part, target, square) = box_in_a_square(&[]);
    let [grown]: [_; 1] = square
        .extrude_add(&mut part, &target, 4.)
        .expect("the square takes in the box")
        .regions
        .try_into()
        .expect("one body");
    assert_eq!(part.bodies(), vec![grown.body]);
    assert_eq!(target.resolve(&part).expect("the box"), vec![grown.body]);
    let volume = volume_of(&part, &grown.body);
    assert!(near(volume, 256., 256.), "{volume}");

    for far in [&[15.][..], &[15., 25.]] {
        let (mut part, target, sketch) = box_in_a_square(far);
        let missed = regions_beyond(&part, &sketch, 10.);
        let before = (part.part().key(), volume_of(&part, &target));
        let error = sketch
            .extrude_add(&mut part, &target, 4.)
            .expect_err("a circle off the box is refused");
        refused_at(
            error,
            &missed,
            "would not touch the body",
            &part,
            before,
            &sketch,
            &target,
        );
    }
}

#[test]
fn a_targeted_extrusion_attributes_the_target_to_the_part_before_the_edit() {
    // A box and a block far from it; the boss goes on the box alone.
    let mut part = Part::union(&[
        &Part::cuboid(10., 10., 10., None).expect("a box"),
        &Part::cuboid(
            2.,
            2.,
            2.,
            Some(&golf_modelling_api::Location::translation(30., 0., 0.).expect("finite")),
        )
        .expect("a block"),
    ])
    .expect("two bodies");
    let [target, block]: [_; 2] = part.bodies().try_into().expect("two bodies");
    let sketch = part.add_sketch(&rectangle(4., 4., 5.)).expect("added");
    let before = part.part().key();
    sketch
        .extrude_add(&mut part, &target, 3.)
        .expect("a boss on the box");
    let record = part.debug_record().expect("the extrusion");
    // No source names a version of the part the edit made on its way, only the one it began from.
    let own = record
        .sources
        .iter()
        .chain(record.body_operands.iter().flatten())
        .map(|source| source.part)
        .filter(|key| key.stream() == before.stream())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(own, std::collections::BTreeSet::from([before]));
    assert_eq!(
        record.body_operands[0]
            .iter()
            .map(|source| (source.part, source.from))
            .collect::<Vec<_>>(),
        vec![(before, target.debug_record_key())]
    );
    assert_eq!(block.resolve(&part).expect("the block"), vec![block]);
}
