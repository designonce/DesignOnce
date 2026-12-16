/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, face notes and the program a part was read from.

use golf_core::geometry::Surface;
use golf_core::part::FaceKey;
use golf_core::part::FaceNote;
use golf_core::part::FaceNoteKind;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_modelling_api as api;
use golf_transfer::Change;
use golf_transfer::File;
use golf_transfer::Model;
use golf_transfer::Options;
use golf_transfer::PartChange;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

/// A rod of radius 3.
fn rod() -> Part {
    let (part, _) = api::Part::cylinder(3., 10., None)
        .expect("a rod")
        .into_part()
        .fork()
        .expect("an editable rod");
    part
}

/// Gives the rod a callout on its cylinder and the program its file came from.
fn note(part: &mut Part) {
    let faces = part
        .faces()
        .filter(|(_, face)| matches!(**face.surface_local().geometry, Surface::Cylinder(_)))
        .map(|(key, _)| key)
        .collect::<Vec<FaceKey>>();
    part.edit(|op| {
        let mut batch = op.batch()?;
        let faces = faces
            .iter()
            .map(|&face| batch.face(face))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        batch.add_face_note(
            FaceNote {
                faces: Vec::new(),
                kind: FaceNoteKind::Callout,
                text: "M6x1-6g".to_owned(),
            },
            &faces,
            Vec::new(),
        )?;
        batch.set_program("SolidWorks 2024".to_owned())?;
        batch.materialize()?;
        Ok::<_, OperationError>(())
    })
    .expect("the note is added");
}

fn noted_rod() -> Part {
    let mut part = rod();
    note(&mut part);
    part
}

fn model(part: &Part) -> std::result::Result<Model, golf_transfer::Error> {
    let (written, _) = golf_transfer::Part::from_part(part, &Options::default())?;
    Ok(Model {
        parts: vec![written],
        ..Model::default()
    })
}

#[test]
fn a_part_reads_back_with_its_face_notes_and_program() -> Result {
    let part = noted_rod();
    let bytes = File::Model {
        model: Box::new(model(&part)?),
    }
    .to_bytes()?;
    let File::Model { model } = File::from_bytes(&bytes)? else {
        return Err("not a model".into());
    };
    let written = &model.parts[0];
    assert_eq!(written.program.as_deref(), Some("SolidWorks 2024"));
    let [row] = written.face_notes.as_slice() else {
        return Err("the part has one face note".into());
    };
    assert_eq!(row.kind, golf_transfer::FaceNoteKind::Callout);
    assert_eq!(row.text, "M6x1-6g");
    let (read, map) = written.to_part()?;
    assert_eq!(read.program(), Some("SolidWorks 2024"));
    let (key, note) = part.face_notes().next().ok_or("a note")?;
    let (read_key, read_note) = read.face_notes().next().ok_or("a read note")?;
    assert_eq!(row.id, golf_transfer::Id::from(key));
    assert_eq!(map.face_notes.get(&row.id), Some(&read_key));
    let faces = note
        .faces
        .iter()
        .flat_map(|&face| map.faces[&golf_transfer::Id::from(face)].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        read_note,
        &FaceNote {
            faces,
            ..note.clone()
        }
    );
    Ok(())
}

/// The change from `before` to `after`, applied to the model of `before`, gives the model of
/// `after`; gives the change.
fn applied(
    before: &Part,
    after: &Part,
) -> std::result::Result<PartChange, Box<dyn std::error::Error>> {
    let (change, _) = PartChange::between(before, after, &Options::default())?;
    let mut model = model(before)?;
    model.apply(&Change {
        parts: vec![change.clone()],
        ..Default::default()
    })?;
    let expected = Model {
        assembly: model.assembly.clone(),
        ..self::model(after)?
    };
    assert_eq!(model, expected);
    Ok(change)
}

#[test]
fn a_change_adds_and_removes_a_face_note() -> Result {
    let mut part = rod();
    let plain = part.snapshot()?;
    note(&mut part);
    let noted = part.snapshot()?;
    let change = applied(&plain, &noted)?;
    assert_eq!(change.added.face_notes.len(), 1);
    assert_eq!(change.added.program.as_deref(), Some("SolidWorks 2024"));
    let (key, _) = noted.face_notes().next().ok_or("a note")?;
    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.remove_face_note(key)?;
        batch.materialize()?;
        Ok::<_, OperationError>(())
    })?;
    let change = applied(&noted, &part)?;
    assert!(change.added.face_notes.is_empty());
    assert_eq!(change.removed.face_notes, [golf_transfer::Id::from(key)]);
    Ok(())
}
