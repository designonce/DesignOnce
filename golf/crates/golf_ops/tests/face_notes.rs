/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Face notes a part keeps on its faces, and how edits carry them.

use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Surface;
use golf_core::part::Entity;
use golf_core::part::EntityIdentity;
use golf_core::part::FaceKey;
use golf_core::part::FaceNote;
use golf_core::part::FaceNoteKey;
use golf_core::part::FaceNoteKind;
use golf_core::part::Part;
use golf_ops::BooleanOp;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;

const RADIUS: f64 = 3.;
const LENGTH: f64 = 10.;

fn faces_on(part: &Part, cylinder: bool) -> Vec<FaceKey> {
    part.faces()
        .filter(|(_, face)| {
            matches!(**face.surface_local().geometry, Surface::Cylinder(_)) == cylinder
        })
        .map(|(key, _)| key)
        .collect()
}

fn callout() -> FaceNote {
    FaceNote {
        faces: Vec::new(),
        kind: FaceNoteKind::Callout,
        text: "4X M6x1-6H THRU".to_owned(),
    }
}

/// Adds `note` on `faces` of `part`; gives its key.
fn add(part: &mut Part, note: FaceNote, faces: &[FaceKey]) -> FaceNoteKey {
    part.edit(|op| {
        let mut batch = op.batch()?;
        let faces = faces
            .iter()
            .map(|&f| batch.face(f))
            .collect::<Result<Vec<_>, _>>()?;
        batch.add_face_note(note, &faces, Vec::new())?;
        batch.materialize().map(|_| ())
    })
    .expect("the note is added");
    only_note(part).0
}

/// A rod along z from 0 to [`LENGTH`] with a callout on its cylinder.
fn rod() -> (Part, FaceNoteKey) {
    let (mut part, _) = golf_ops::cylinder(RADIUS, LENGTH).expect("a rod");
    let faces = faces_on(&part, true);
    let key = add(&mut part, callout(), &faces);
    (part, key)
}

fn only_note(part: &Part) -> (FaceNoteKey, FaceNote) {
    let notes = part
        .face_notes()
        .map(|(key, note)| (key, note.clone()))
        .collect::<Vec<_>>();
    assert_eq!(notes.len(), 1, "one face note");
    notes[0].clone()
}

/// Runs `edit` on `part` and settles it against the part before it.
fn settled(
    part: &mut Part,
    edit: impl FnOnce(&mut golf_core::part::Operation) -> Result<(), golf_ops::OpError>,
) {
    let before = part.snapshot().expect("a snapshot of the part");
    part.edit_with_report(|op| {
        edit(op)?;
        golf_ops::settle(op, &[&before])
    })
    .expect("the edit succeeds");
}

#[test]
fn a_note_keeps_both_pieces_of_a_split_face() {
    let (mut part, key) = rod();
    let id = part.tracked_id(key).expect("the note is tracked");
    settled(&mut part, |op| {
        let isometry = golf_core::geometry::isometry_from_axes(
            Point3::new(0., 0., LENGTH / 2.),
            Vector3::Z,
            Vector3::X,
        )
        .expect("a unit normal");
        let plane = Placed::new(
            Surface::Plane(Plane),
            Rigid::new(isometry).expect("a finite placement"),
        );
        golf_ops::apply_slice_by_surface(op, plane, true).map(|_| ())
    });
    let faces = faces_on(&part, true);
    assert_eq!(faces.len(), 2);
    let (kept, note) = only_note(&part);
    assert_eq!(kept, key);
    assert_eq!(part.resolve(id), Ok(vec![kept]));
    assert_eq!(note.faces, faces);
    assert_eq!(note.text, callout().text);
}

#[test]
fn a_note_follows_its_faces_onto_other_surfaces() {
    let (mut part, _) = rod();
    settled(&mut part, |op| golf_ops::apply_offset(op, 1.));
    assert_eq!(only_note(&part).1.faces, faces_on(&part, true));
}

#[test]
fn forks_keep_a_note_where_its_faces_are() {
    let (rod, _) = rod();
    let (block, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let (both, _) = golf_ops::combined_in_frames(
        &[
            (&rod, Isometry3::IDENTITY),
            (&block, Isometry3::translation(10., 0., 0.)),
        ],
        None,
        None,
    )
    .expect("the parts combine");
    let (_, note) = only_note(&both);
    assert_eq!(note.faces, faces_on(&both, true));
    assert_eq!(only_note(&both.snapshot().expect("a snapshot")).1, note);
    let noted = both
        .owners()
        .find(|&owner| {
            both.owner_members(owner)
                .is_ok_and(|members| note.faces.iter().all(|f| members.faces.contains(f)))
        })
        .expect("an owner holds the faces");
    let other = both
        .owners()
        .find(|&owner| owner != noted)
        .expect("the box");
    let (own, _) = both.fork_owners(&[noted]).expect("a fork of the rod");
    assert_eq!(only_note(&own).1, note);
    let (other, _) = both.fork_owners(&[other]).expect("a fork of the box");
    assert_eq!(other.face_notes().count(), 0);
}

/// A box from (-5, -5, -5) to (5, 5, 5), which holds the rod's lower half.
fn block() -> Part {
    let (mut part, _) = golf_ops::cuboid(10., 10., 10.).expect("a box");
    part.edit(|op| op.move_by(&Isometry3::translation(-5., -5., -5.)))
        .expect("the box moves");
    part
}

#[test]
fn a_fused_tool_brings_its_note() {
    let (rod, key) = rod();
    let mut part = block();
    let record = golf_ops::boolean(&mut part, &rod, BooleanOp::Fuse).expect("the rod joins");
    let (made, note) = only_note(&part);
    assert_eq!(note.faces, faces_on(&part, true));
    assert_eq!(note.text, callout().text);
    let source = EntityIdentity {
        part: rod.key(),
        key: Entity::FaceNote(key),
    };
    assert!(record.sources.contains(&(Entity::FaceNote(made), source)));
}

#[test]
fn a_note_whose_faces_are_cut_away_is_removed() {
    let (mut part, _) = golf_ops::cylinder(RADIUS, LENGTH).expect("a rod");
    let top = faces_on(&part, false)
        .into_iter()
        .find(|&face| {
            let (_, point) = part
                .face(face)
                .expect("a face of the rod")
                .point_inside()
                .expect("a point inside the face")
                .expect("the face has loops");
            point.raw().z > LENGTH / 2.
        })
        .expect("the rod's top");
    add(&mut part, callout(), &[top]);
    let mut cap = block();
    cap.edit(|op| op.move_by(&Isometry3::translation(0., 0., LENGTH)))
        .expect("the box moves over the top");
    golf_ops::boolean(&mut part, &cap, BooleanOp::Cut).expect("the box cuts the top off");
    assert_eq!(part.face_notes().count(), 0);
}
