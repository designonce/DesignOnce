/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Tracked handles: what a handle names after edits and forks.

use std::collections::BTreeSet;

use golf_modelling_api::Axis;
use golf_modelling_api::Colour;
use golf_modelling_api::EntityHandle;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Location;
use golf_modelling_api::ModellingBody;
use golf_modelling_api::ModellingEdge;
use golf_modelling_api::ModellingFace;
use golf_modelling_api::ModellingSheet;
use golf_modelling_api::Part;
use golf_modelling_api::Sketch;

const RED: Colour = Colour {
    red: 1.,
    green: 0.,
    blue: 0.,
    alpha: None,
};
/// How far a refined bounding box may be from its closed form, in millimetres.
const BOX_ROUNDING: f64 = 1e-9;

fn top_of(part: &Part) -> ModellingFace {
    let tops = part.faces().highest(part, &Axis::Z).expect("its top");
    assert_eq!(tops.len(), 1);
    tops[0]
}

/// A 10 x 20 x 30 box about the origin and its top, at z = 15.
fn box_and_top() -> (Part, ModellingFace) {
    let part = Part::cuboid(10., 20., 30., None).expect("a box");
    let top = top_of(&part);
    (part, top)
}

/// A rectangle whose long sides cross the box's top, cutting it in three.
fn across_top() -> Sketch {
    Sketch::rectangle(4., 40.)
        .and_then(|s| s.moved(&Location::translation(0., 0., 15.)?))
        .expect("a placed rectangle")
}

fn stable_ids(faces: &[ModellingFace]) -> BTreeSet<String> {
    faces
        .iter()
        .map(|face| format!("{:?}", face.stable_id()))
        .collect()
}

#[test]
fn a_moved_part_keeps_every_face_s_identity() {
    let (mut part, _) = box_and_top();
    let faces = part.faces();
    part.move_by(&Location::translation(5., 0., 0.).expect("a move"))
        .expect("the box moves");
    for face in faces.iter() {
        assert_eq!(face.resolve(&part).expect("it resolves"), [*face]);
    }
    assert_eq!(part.faces(), faces);
}

#[test]
fn between_follows_splits_of_both_the_rim_and_the_cap() -> golf_modelling_api::Result<()> {
    let (mut part, top) = box_and_top();
    let mut rim = top.edges(&part)?;
    let sides = part
        .faces()
        .filter_out(&part, &golf_modelling_api::Filter::Parallel(Axis::Z))?;
    part.split_face(&top, &across_top())?;
    let pieces = rim
        .iter()
        .map(|e| e.resolve(&part))
        .collect::<Result<Vec<_>, _>>()?;
    let expected = pieces.into_iter().flatten().collect::<Vec<_>>();
    assert_eq!(expected.len(), 8);
    rim.push(rim[0]);
    assert_eq!(&rim.between(&part, &[top], &sides)?[..], expected);
    assert_eq!(part.edges().between(&part, &[top], &[top])?.len(), 2);
    Ok(())
}

#[test]
fn a_split_face_resolves_to_its_pieces_and_a_single_face_edit_gives_the_count() {
    let (mut part, top) = box_and_top();
    let split = part
        .split_face(&top, &across_top())
        .expect("the top splits");
    let pieces = top.resolve(&part).expect("the top resolves");
    let continuation = split
        .changes
        .continuations
        .iter()
        .find(|row| row.before == EntityHandle::Face(top))
        .expect("a continuation for the split face");
    assert_eq!(&continuation.after.faces[..], pieces);
    assert!(split.changes.created.faces.is_empty());
    assert!(split.changes.removed.faces.is_empty());
    assert!(split.changes.unresolved.faces.is_empty());
    let highest = part.faces().highest(&part, &Axis::Z).expect("the pieces");
    assert_eq!(pieces.len(), 3);
    assert_eq!(stable_ids(&pieces), stable_ids(&highest));
    assert!(!stable_ids(&pieces).contains(&format!("{:?}", top.stable_id())));

    let version = part.part().key();
    let error = part
        .set_face_colour(&top, Some(RED))
        .expect_err("three faces for one");
    assert_eq!(
        (error.kind, error.debug_record_keys),
        (ErrorKind::Ambiguous, vec![top.debug_record_key()])
    );
    assert!(error.message.contains('3'), "{}", error.message);
    assert_eq!(part.part().key(), version);

    part.set_face_colour(&pieces[0], Some(RED))
        .expect("one piece is one face");
    assert_eq!(top.resolve(&part).expect("the top resolves"), pieces);
}

#[test]
fn saved_feature_roles_keep_their_order_and_issuers_when_faces_merge() {
    use golf_modelling_api::FeatureFaces;
    use golf_modelling_api::FeatureRow;

    let (mut part, top) = box_and_top();
    part.split_face(&top, &across_top())
        .expect("the top splits");
    let pieces = top.resolve(&part).expect("two pieces");
    let original = FeatureFaces {
        faces: vec![pieces[1], pieces[0], pieces[1]],
    };
    part.heal().expect("the pieces join");
    let mut row = original.clone();
    for _ in 0..2 {
        let (_, handles) = row.pack().expect("ordered roles");
        assert_eq!(handles.faces.len(), 2);
        let bytes = row.saved().expect("saved roles");
        part = Part::from_pickle_bytes(&part.pickle_bytes().expect("part bytes")).expect("part");
        row = FeatureFaces::from_saved(&bytes, Some(&part)).expect("paired restore");
        assert_eq!(row, original);
        assert_ne!(
            row.faces[0].stable_entity_id(),
            row.faces[1].stable_entity_id()
        );
        for face in &row.faces {
            assert_eq!(face.resolve(&part).expect("merged"), [top_of(&part)]);
        }
    }
}

#[test]
fn healing_merges_the_pieces_into_one_face_that_a_later_split_divides_again() {
    let (mut part, top) = box_and_top();
    part.split_face(&top, &across_top())
        .expect("the top splits");
    let pieces = top.resolve(&part).expect("the top resolves");
    let changes = part.heal().expect("the pieces join");
    let healed = top.resolve(&part).expect("the top resolves");
    assert_eq!(
        &changes
            .modified
            .faces
            .highest(&part, &Axis::Z)
            .expect("the healed top")[..],
        healed
    );
    assert!(changes.created.faces.is_empty());
    assert!(changes.removed.faces.is_empty());
    for piece in &pieces {
        let continuation = changes
            .continuations
            .iter()
            .find(|row| row.before == EntityHandle::Face(*piece))
            .expect("a continuation for each input piece");
        assert_eq!(&continuation.after.faces[..], healed);
    }
    assert_eq!(healed, [top_of(&part)]);
    for piece in &pieces {
        assert_eq!(piece.resolve(&part).expect("a piece resolves"), healed);
    }
    assert!(!stable_ids(&pieces).contains(&format!("{:?}", healed[0].stable_id())));

    part.split_face(&healed[0], &across_top())
        .expect("the healed top splits");
    let again = stable_ids(&part.faces().highest(&part, &Axis::Z).expect("the pieces"));
    assert_eq!(stable_ids(&top.resolve(&part).expect("the top")), again);
    assert_eq!(
        stable_ids(&pieces[1].resolve(&part).expect("a piece")),
        again
    );
}

#[test]
fn a_fillet_keeps_the_faces_it_trims_and_names_its_round_face_afresh() {
    let (mut part, top) = box_and_top();
    let edges = top.edges(&part).expect("the top's edges");
    let edge = edges[0];
    let ends = edge.vertices(&part).expect("its ends");
    let (next, apart): (Vec<ModellingEdge>, Vec<ModellingEdge>) =
        edges.iter().skip(1).partition(|other| {
            other
                .vertices(&part)
                .expect("its ends")
                .iter()
                .any(|v| ends.contains(v))
        });
    let (next, opposite) = (next[0], apart[0]);
    let beside = edge.faces(&part).expect("the edge's faces");
    let before = part.faces();
    let result = part.fillet(&[edge], 1.).expect("the edge rounds");
    assert_eq!(result.treatment_faces, result.changes.created.faces);
    assert_eq!(result.treatment_faces.len(), 1);
    assert_eq!(&result.changes.removed.edges[..], &[edge]);

    for face in beside.iter() {
        assert_eq!(face.resolve(&part).expect("it resolves").len(), 1);
    }
    assert_eq!(edge.resolve(&part).expect("it resolves"), []);
    assert_eq!(next.resolve(&part).expect("it resolves").len(), 1);
    assert_eq!(opposite.resolve(&part).expect("it resolves"), [opposite]);
    let kept = before
        .iter()
        .flat_map(|face| face.resolve(&part).expect("it resolves"))
        .collect::<Vec<_>>();
    let made = part
        .faces()
        .iter()
        .filter(|face| !kept.contains(face))
        .copied()
        .collect::<Vec<_>>();
    assert_eq!(made.len(), 1);
    assert!(
        !stable_ids(&before.iter().copied().collect::<Vec<_>>())
            .contains(&format!("{:?}", made[0].stable_id()))
    );

    let version = part.part().key();
    let error = part
        .fillet(&[opposite, edge], 1.)
        .expect_err("the first edge was rounded away");
    assert_eq!(
        (error.kind, error.debug_record_keys),
        (ErrorKind::NotFound, vec![edge.debug_record_key()])
    );
    assert_eq!(part.part().key(), version);
    let survivors = [opposite, edge]
        .iter()
        .flat_map(|edge| edge.resolve(&part).expect("it resolves"))
        .collect::<Vec<_>>();
    assert_eq!(survivors.len(), 1);
    part.fillet(&survivors, 1.).expect("the survivor rounds");
}

#[test]
fn a_thickened_face_resolves_to_both_skins_and_not_the_walls() {
    let (part, top) = box_and_top();
    let mut sheet = ModellingSheet::from_faces(&part, &[top]).expect("a sheet of the top");
    let face = sheet.faces()[0];
    let held = sheet.sheets()[0];
    sheet.thicken(2.).expect("the sheet thickens");
    assert_eq!(sheet.faces().len(), 6);
    let skins = face.resolve(&sheet).expect("the face resolves");
    let mut heights = skins
        .iter()
        .map(|skin| skin.bounding_box(&sheet).expect("a box").min.z)
        .collect::<Vec<_>>();
    heights.sort_by(f64::total_cmp);
    assert_eq!(heights.len(), 2);
    assert!(
        (heights[0] - 15.).abs() <= BOX_ROUNDING && (heights[1] - 17.).abs() <= BOX_ROUNDING,
        "{heights:?}"
    );
    assert_eq!(held.resolve(&sheet).expect("the sheet resolves"), []);
    assert_eq!(sheet.sheets(), []);
}

#[test]
fn a_fork_resolves_its_source_s_handles_explicitly_and_refuses_them_implicitly() {
    let (part, top) = box_and_top();
    let mut fork = part.fork().expect("a fork");
    fork.split_face(&top.resolve(&fork).expect("the top")[0], &across_top())
        .expect("the fork's top splits");
    assert_eq!(top.resolve(&part).expect("the source's top"), [top]);
    assert_eq!(top.resolve(&fork).expect("the fork's top").len(), 3);
    assert_eq!(
        top.area(&fork).expect_err("another part's handle").kind,
        ErrorKind::WrongPart
    );
}

#[test]
fn a_restored_pickle_takes_the_handles_saved_with_it_and_its_forks_do_not() {
    let (mut part, top) = box_and_top();
    part.split_face(&top, &across_top())
        .expect("the top splits");
    let pieces = top.resolve(&part).expect("the top resolves");
    let mut restored =
        Part::from_pickle_bytes(&part.pickle_bytes().expect("a pickle")).expect("a restored part");
    assert_eq!(
        stable_ids(&top.resolve(&restored).expect("the top resolves")),
        stable_ids(&pieces)
    );
    assert_eq!(
        top.area(&restored)
            .expect_err("not restored with the part")
            .kind,
        ErrorKind::WrongPart
    );
    let saved = top.saved().expect("the top saves");
    let loaded = ModellingFace::from_saved_in(&saved, &restored).expect("the top loads");
    assert_eq!(
        loaded
            .area(&restored)
            .expect_err("three faces for one")
            .kind,
        ErrorKind::Ambiguous
    );
    assert_eq!(
        pieces[0]
            .area(&restored.fork().expect("a fork"))
            .expect_err("a fork's handle")
            .kind,
        ErrorKind::WrongPart
    );
    assert_eq!(restored.part().unchanged_origin(), part.part().key());

    restored.heal().expect("the pieces join");
    assert_eq!(
        top.resolve(&restored).expect("the top"),
        [top_of(&restored)]
    );
    assert_eq!(top.resolve(&part).expect("the top").len(), 3);
}

#[test]
fn bodies_a_fuse_merges_resolve_to_the_merged_body_after_a_pickle() {
    let at = |x: f64| Location::translation(x, 0., 0.).expect("a translation");
    let mut part = Part::union(&[
        &Part::cylinder(2., 20., None).expect("a shaft"),
        &Part::cylinder(4., 3., Some(&at(10.))).expect("a collar"),
    ])
    .expect("the shaft and collar apart");
    let [shaft, collar]: [_; 2] = part.bodies().try_into().expect("two bodies");
    part.fuse(&Part::cuboid(10., 1., 1., Some(&at(5.))).expect("a bar"))
        .expect("the bar joins them");
    let [merged]: [_; 1] = part.bodies().try_into().expect("one body");
    let restored =
        Part::from_pickle_bytes(&part.pickle_bytes().expect("pickled")).expect("restored");
    for part in [&part, &restored] {
        let [found]: [_; 1] = part.bodies().try_into().expect("one body");
        for body in [shaft, collar, merged] {
            assert_eq!(body.resolve(part).expect("tracked"), [found]);
        }
    }
}

#[test]
fn a_handle_loaded_with_one_restored_part_edits_only_it_and_resolves_in_another() {
    let (part, top) = box_and_top();
    let bytes = part.pickle_bytes().expect("a pickle");
    let saved = top.saved().expect("the top saves");
    let mut first = Part::from_pickle_bytes(&bytes).expect("a first load");
    let second = Part::from_pickle_bytes(&bytes).expect("a second load");
    let mine = ModellingFace::from_saved_in(&saved, &first).expect("the top of the first");
    let other = ModellingFace::from_saved_in(&saved, &second).expect("the top of the second");
    assert_eq!(mine, top_of(&first));
    assert_eq!(other, top_of(&second));
    assert_ne!(mine, other);
    assert_eq!(
        mine.area(&second).expect_err("another load's handle").kind,
        ErrorKind::WrongPart
    );
    assert_eq!(mine.resolve(&second).expect("the second's top"), [other]);
    assert_eq!(
        first
            .split_face(&other, &across_top())
            .expect_err("another load's handle")
            .kind,
        ErrorKind::WrongPart
    );
    first
        .split_face(&mine, &across_top())
        .expect("the first load's top splits");
    assert_eq!(mine.resolve(&first).expect("its pieces").len(), 3);
    assert_eq!(top_of(&second), other);
}

#[test]
fn a_loaded_split_handle_does_not_edit_the_part_it_was_saved_from() {
    let mut part = Part::cuboid(4., 4., 4., None).expect("a cube");
    let [body]: [_; 1] = part.bodies().try_into().expect("one body");
    part.cut(&Part::cuboid(1., 8., 8., None).expect("a slab"))
        .expect("the slab cuts the cube in two");
    let saved = body.saved().expect("the body saves");
    let loaded = Part::from_pickle_bytes(&part.pickle_bytes().expect("a pickle")).expect("a load");
    let mine = ModellingBody::from_saved_in(&saved, &loaded).expect("the loaded handle");
    let again = mine.saved().expect("save the split handle again");
    let detached = ModellingBody::from_saved(&again).expect("detached");
    assert_eq!(detached.history(), None);
    assert_eq!(detached.saved_history(), mine.saved_history());
    let mut obsolete = again.clone();
    obsolete[b"GOLFHANDLE".len()] = 2;
    assert!(ModellingBody::from_saved(&obsolete).is_err());
    let sibling =
        Part::from_pickle_bytes(&part.pickle_bytes().expect("a pickle")).expect("sibling");
    assert_eq!(mine.saved_history(), loaded.part().key().stream());
    assert_eq!(
        ModellingBody::from_saved_in(&again, &sibling)
            .expect_err("a different load")
            .kind,
        ErrorKind::WrongPart
    );
    let selector = ModellingBody::from_saved_selection_in(&again, &sibling).expect("detached");
    assert_eq!(selector.history(), None);
    assert_eq!(selector.saved_history(), mine.saved_history());
    assert_eq!(
        selector.resolve(&sibling).expect("explicitly"),
        sibling.bodies()
    );
    let own = Part::from_pickle_bytes(&loaded.pickle_bytes().expect("save again")).expect("own");
    ModellingBody::from_saved_in(&again, &own).expect("same chain of loads");
    let [piece, _]: [_; 2] = part.bodies().try_into().expect("two pieces");
    piece.remove(&mut part).expect("one piece goes");
    let version = part.part().key();
    assert_eq!(
        mine.move_by(
            &mut part,
            &Location::translation(10., 0., 0.).expect("a move")
        )
        .expect_err("the part it was saved from")
        .kind,
        ErrorKind::WrongPart
    );
    assert_eq!(part.part().key(), version);
    assert_eq!(mine.resolve(&part).expect("explicitly"), part.bodies());
    assert_eq!(
        mine.resolve(&loaded).expect("its own load"),
        loaded.bodies()
    );
}

#[test]
fn a_handle_read_without_a_part_keeps_its_first_identity_and_edits_nothing() {
    let parent = Part::cuboid(4., 4., 4., None).expect("a cube");
    let child = parent.fork().expect("a fork");
    let [body]: [_; 1] = parent.bodies().try_into().expect("one body");
    let face = top_of(&parent);
    let mut loaded =
        Part::from_pickle_bytes(&parent.pickle_bytes().expect("a pickle")).expect("a load");
    let body = ModellingBody::from_saved_in(&body.saved().expect("saves"), &loaded)
        .expect("bound to the load");
    let face = ModellingFace::from_saved_in(&face.saved().expect("saves"), &loaded)
        .expect("bound to the load");
    // Saved again, and read back with no part.
    let body = ModellingBody::from_saved(&body.saved().expect("saves again")).expect("unbound");
    let face = ModellingFace::from_saved(&face.saved().expect("saves again")).expect("unbound");
    assert_eq!((body.history(), face.history()), (None, None));
    assert_eq!(body.resolve(&child).expect("inherited"), child.bodies());
    assert_eq!(
        face.resolve(&child).expect("inherited"),
        vec![top_of(&child)]
    );
    assert_eq!(body.resolve(&loaded).expect("explicitly"), loaded.bodies());
    let version = loaded.part().key();
    assert_eq!(
        body.move_by(
            &mut loaded,
            &Location::translation(1., 0., 0.).expect("a move")
        )
        .expect_err("used only through resolve")
        .kind,
        ErrorKind::WrongPart
    );
    assert_eq!(
        face.colour(&loaded)
            .expect_err("used only through resolve")
            .kind,
        ErrorKind::WrongPart
    );
    assert_eq!(loaded.part().key(), version);
}

#[test]
fn a_placed_body_read_back_with_its_part_is_bound_to_that_part() {
    let mut part = Part::cuboid(4., 4., 4., None).expect("a cube");
    let [body]: [_; 1] = part.bodies().try_into().expect("one body");
    let chosen = body.chosen();
    part.move_by(&Location::translation(1., 0., 0.).expect("a move"))
        .expect("the part moves");
    let first = Part::from_pickle_bytes(&part.pickle_bytes().expect("a pickle")).expect("a load");
    let second = Part::from_pickle_bytes(&part.pickle_bytes().expect("a pickle")).expect("a load");
    let placed = ModellingBody::from_chosen_in(chosen, &first).expect("bound to its load");
    assert_eq!(placed.history(), Some(first.part().key().stream()));
    assert_eq!(placed.stable_id(), body.stable_id());
    assert_eq!(
        placed.resolve(&first).expect("its own load"),
        first.bodies()
    );
    assert_eq!(placed.colour(&first).expect("its own load"), None);
    assert_eq!(
        placed.colour(&second).expect_err("another load").kind,
        ErrorKind::WrongPart
    );
    assert_eq!(
        placed.resolve(&second).expect("explicitly"),
        second.bodies()
    );
    let other = Part::cuboid(1., 1., 1., None).expect("a cube");
    let unbound = ModellingBody::from_chosen_in(chosen, &other).expect("read without a part");
    assert_eq!(unbound.history(), None);
    assert_eq!(
        unbound.resolve(&other).expect_err("another part").kind,
        ErrorKind::WrongPart
    );
    assert_eq!(unbound.resolve(&first).expect("explicitly"), first.bodies());
}

#[test]
fn a_handle_saved_twice_still_resolves_in_a_fork_of_its_first_part() {
    let parent = Part::cuboid(4., 4., 4., None).expect("a cube");
    let child = parent.fork().expect("a fork");
    let [body]: [_; 1] = parent.bodies().try_into().expect("one body");
    let save = |parent: &Part, child: &Part, body: &ModellingBody| {
        (
            parent.pickle_bytes().expect("the parent pickles"),
            child.pickle_bytes().expect("the child pickles"),
            body.saved().expect("the body saves"),
        )
    };
    let load = |(parent, child, body): &(Vec<u8>, Vec<u8>, Vec<u8>)| {
        let parent = Part::from_pickle_bytes(parent).expect("the parent loads");
        let child = Part::from_pickle_bytes(child).expect("the child loads");
        let body = ModellingBody::from_saved_in(body, &parent).expect("the body loads");
        (parent, child, body)
    };
    let (parent, child, body) = load(&save(&parent, &child, &body));
    assert_eq!(body.resolve(&child).expect("inherited"), child.bodies());
    let (parent, child, body) = load(&save(&parent, &child, &body));
    assert_eq!(body, parent.bodies()[0]);
    assert_eq!(
        body.resolve(&child).expect("still inherited"),
        child.bodies()
    );
    assert_eq!(
        parent.bodies()[0]
            .resolve(&child)
            .expect_err("a handle the loaded parent gave out")
            .kind,
        ErrorKind::WrongPart
    );
}

#[test]
fn a_continued_face_keeps_its_stable_id_through_a_mirror_and_a_flatten() {
    let (mut part, top) = box_and_top();
    let [body]: [_; 1] = part.bodies().try_into().expect("one body");
    let stable = top.stable_entity_id();
    assert_eq!(
        stable.to_string(),
        format!("Face#{}@{}", stable.number, part.part().key().stream())
    );
    part.mirror_by(&golf_modelling_api::Plane::XY)
        .expect("the box mirrors");
    let [mirrored]: [_; 1] = top
        .resolve(&part)
        .expect("the top continues")
        .try_into()
        .expect("one face");
    assert_ne!(mirrored.debug_record_key(), top.debug_record_key());
    assert_eq!(mirrored.stable_entity_id(), stable);
    assert_eq!(part.bodies()[0].stable_entity_id(), body.stable_entity_id());

    let version = part.part().key();
    part.flatten_tracking();
    assert_eq!(part.part().key(), version);
    assert_eq!(
        top.resolve(&part).expect("the top still resolves"),
        [mirrored]
    );
    assert_eq!(mirrored.stable_entity_id(), stable);

    // A fork is a history of its own.
    let fork = part.fork().expect("a fork");
    let [forked]: [_; 1] = top
        .resolve(&fork)
        .expect("the fork inherits the top")
        .try_into()
        .expect("one face");
    assert_eq!(forked.stable_entity_id().number, stable.number);
    assert_ne!(forked.stable_entity_id(), stable);
}

#[test]
fn a_top_face_resolves_through_each_operation_to_the_faces_that_continue_it()
-> golf_modelling_api::Result<()> {
    use golf_modelling_api::Keep;
    use golf_modelling_api::Plane;
    use golf_modelling_api::Vector3;

    type Edit = fn(&mut Part, &ModellingFace) -> golf_modelling_api::Result<()>;
    let cases: [(&str, Edit, &[Vector3]); 9] = [
        (
            "rotate",
            |p, _| p.move_by(&Location::rotation(0., 0., 90.)?),
            &[Vector3::Z],
        ),
        (
            "split",
            |p, _| p.split(&Plane::YZ, Keep::Both).map(drop),
            &[Vector3::Z, Vector3::Z],
        ),
        (
            "cut",
            |p, _| p.cut(&Part::cylinder(1., 40., None)?).map(drop),
            &[Vector3::Z],
        ),
        (
            "intersect",
            |p, _| p.intersect(&Part::cuboid(8., 8., 40., None)?).map(drop),
            &[Vector3::Z],
        ),
        (
            "chamfer",
            |p, top| {
                let edge = top.edges(p)?.into_vec()[0];
                p.chamfer(&[edge], 1.).map(drop)
            },
            &[Vector3::Z],
        ),
        ("offset", |p, _| p.offset(1.).map(drop), &[Vector3::Z]),
        (
            "shell",
            |p, _| {
                let bottom = p.faces().lowest(p, &Axis::Z)?.into_vec();
                p.shell(1., &bottom).map(drop)
            },
            &[Vector3::Z, Vector3::NEG_Z],
        ),
        (
            "draft",
            |p, _| {
                let side = p.faces().highest(p, &Axis::X)?.into_vec();
                p.draft(&side, &Plane::XY, 5.).map(drop)
            },
            &[Vector3::Z],
        ),
        (
            "queries",
            |p, _| {
                let key = p.part().key();
                p.volume()?;
                p.bounding_box()?;
                assert_eq!(p.part().key(), key);
                Ok(())
            },
            &[Vector3::Z],
        ),
    ];
    for (name, edit, normals) in cases {
        let (mut part, top) = box_and_top();
        edit(&mut part, &top)?;
        let found = top.resolve(&part)?;
        assert_eq!(found.len(), normals.len(), "{name}");
        for (face, normal) in found.iter().zip(normals) {
            let n = face.normal(&part)?;
            assert!(
                (n - *normal).abs().max_element() <= BOX_ROUNDING,
                "{name}: {n:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_historical_edit_handle_has_no_identity_in_an_older_restored_snapshot()
-> golf_modelling_api::Result<()> {
    let mut part = Part::empty()?;
    let saved = part.pickle_bytes()?;
    let sketch = part.add_sketch(&Sketch::rectangle(2., 2.)?)?;
    let future = sketch.extrude(&mut part, 2.)?.changes.created.bodies[0];

    let mut older = Part::from_pickle_bytes(&saved)?;
    let restored = ModellingBody::from_saved_in(&future.saved()?, &older)?;
    let other = older.add_sketch(&Sketch::rectangle(3., 3.)?)?;
    let other = other.extrude(&mut older, 3.)?.regions[0].body;

    assert_eq!(restored.stable_id(), other.stable_id());
    assert_ne!(restored, other);
    assert_eq!(
        restored
            .resolve(&older)
            .expect_err("the older snapshot did not inherit this body")
            .kind,
        ErrorKind::WrongPart
    );
    Ok(())
}

#[test]
fn profile_removal_reports_the_input_kind_and_survives_metadata_edits()
-> golf_modelling_api::Result<()> {
    let mut part = Part::empty()?;
    let sketch = part.add_sketch(&Sketch::rectangle(8., 4.)?)?;
    let chain = part.add_chain(&golf_modelling_api::Chain::polyline(&[
        golf_modelling_api::Point2::new(0., 0.),
        golf_modelling_api::Point2::new(1., 0.),
    ])?)?;
    let revision = part.part().key();
    let noop = part.cut_all([])?;
    assert_eq!(noop.changes, golf_modelling_api::Changes::default());
    assert_eq!(part.part().key(), revision);

    let deleted_chain = chain.remove(&mut part)?;
    let record = part.debug_record().expect("the removal report");
    assert_eq!(record.removed_keys, vec![chain.debug_record_key()]);
    let deleted_sketch = sketch.remove(&mut part)?;
    part.set_name("updated")?;
    assert_eq!(deleted_chain.removed.chains, vec![chain]);
    assert!(deleted_chain.removed.sketches.is_empty());
    assert_eq!(deleted_sketch.removed.sketches, vec![sketch]);
    assert!(deleted_sketch.removed.chains.is_empty());
    let restored = Part::from_pickle_bytes(&part.pickle_bytes()?)?;
    assert_eq!(chain.resolve(&restored)?, []);
    assert_eq!(sketch.resolve(&restored)?, []);
    Ok(())
}

/// A rod of radius 3 along z from 0 to 10, with an M6 thread recorded on its cylinder through the
/// kernel.
fn threaded_rod() -> Part {
    use golf_core::geometry::Surface;
    use golf_core::part::ThreadBound;
    use golf_core::part::ThreadNote;
    let (mut part, _) = Part::cylinder(3., 10., None)
        .expect("a rod")
        .into_part()
        .fork()
        .expect("an editable rod");
    let faces = part
        .faces()
        .filter(|(_, face)| matches!(**face.surface_local().geometry, Surface::Cylinder(_)))
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    let thread = ThreadNote {
        faces: Vec::new(),
        spec: golf_threads::Spec::named("M6").expect("M6 is listed"),
        side: golf_threads::Side::External,
        frame: golf_spaces::Rigid::IDENTITY,
        radius: 3.,
        band: [ThreadBound::End(0.), ThreadBound::End(10.)],
        ends: [None, None],
        phase: 0.,
    };
    part.edit(|op| {
        let mut batch = op.batch()?;
        let faces = faces
            .iter()
            .map(|&face| batch.face(face))
            .collect::<Result<Vec<_>, _>>()?;
        batch.add_thread(thread, &faces, Vec::new())?;
        batch.materialize()?;
        Ok::<_, golf_core::part::OperationError>(())
    })
    .expect("the thread is recorded");
    Part::from_part(part).expect("a part")
}

/// The part's one thread.
fn only_thread(part: &Part) -> (golf_core::part::ThreadKey, golf_core::part::ThreadNote) {
    let threads = part
        .part()
        .threads()
        .map(|(key, thread)| (key, thread.clone()))
        .collect::<Vec<_>>();
    assert_eq!(threads.len(), 1, "one thread");
    threads[0].clone()
}

#[test]
fn a_loaded_part_group_and_assembly_keep_their_threads_and_identities() {
    use std::sync::Arc;

    use golf_modelling_api::AssemblyModel;
    use golf_modelling_api::Group;
    use golf_modelling_api::Member;

    let part = threaded_rod();
    let (key, thread) = only_thread(&part);
    let id = part.part().tracked_id(key).expect("the thread is tracked");
    let check = |loaded: &Part| {
        let (loaded_key, loaded_thread) = only_thread(loaded);
        assert_eq!(loaded_thread, thread);
        assert_eq!(loaded.part().resolve(id), Ok(vec![loaded_key]));
    };
    check(&Part::from_pickle_bytes(&part.pickle_bytes().expect("a pickle")).expect("a load"));

    let group = Group {
        name: String::new(),
        members: vec![Member::Part(Arc::new(part.snapshot()))],
    };
    let restored = Group::from_pickle_bytes(&group.pickle_bytes().expect("a group pickle"))
        .expect("the group loads");
    let [Member::Part(loaded)] = restored.members.as_slice() else {
        panic!("the group holds its part");
    };
    check(loaded);

    let model = AssemblyModel {
        parts: vec![Arc::new(part.snapshot())],
        layout: golf_transfer::AssemblyLayout {
            assemblies: Vec::new(),
            roots: Vec::new(),
            occurrence_id: Default::default(),
            name: "model".into(),
        },
    };
    let restored = AssemblyModel::from_pickle_bytes(&model.pickle_bytes().expect("a pickle"))
        .expect("the assembly loads");
    let [loaded] = restored.parts.as_slice() else {
        panic!("the assembly holds its part");
    };
    check(loaded);
}
