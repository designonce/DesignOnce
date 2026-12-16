/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, threads.

use golf_core::geometry::Surface;
use golf_core::part::FaceKey;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_core::part::ThreadBound;
use golf_core::part::ThreadEnd;
use golf_core::part::ThreadKey;
use golf_core::part::ThreadNote;
use golf_modelling_api as api;
use golf_transfer::Change;
use golf_transfer::Error;
use golf_transfer::File;
use golf_transfer::Model;
use golf_transfer::Options;
use golf_transfer::PartChange;
use golf_transfer::ThreadHand;
use golf_transfer::ThreadSide;
use golf_transfer::ThreadSpec;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

/// A rod of radius 3 along z from -5 to 5.
fn rod() -> Part {
    let (part, _) = api::Part::cylinder(3., 10., None)
        .expect("a rod")
        .into_part()
        .fork()
        .expect("an editable rod");
    part
}

fn cylinder_faces(part: &Part) -> Vec<FaceKey> {
    part.faces()
        .filter(|(_, face)| matches!(**face.surface_local().geometry, Surface::Cylinder(_)))
        .map(|(key, _)| key)
        .collect()
}

/// An M6 thread over the rod's whole length, on no faces yet.
fn m6() -> ThreadNote {
    ThreadNote {
        faces: Vec::new(),
        spec: golf_threads::Spec::named("M6").expect("M6 is listed"),
        side: golf_threads::Side::External,
        frame: golf_spaces::Rigid::IDENTITY,
        radius: 3.,
        band: [ThreadBound::End(-5.), ThreadBound::End(5.)],
        ends: [None, None],
        phase: 0.,
    }
}

/// Records `thread` on the rod's cylinder.
fn record(part: &mut Part, thread: ThreadNote) {
    let faces = cylinder_faces(part);
    part.edit(|op| {
        let mut batch = op.batch()?;
        let faces = faces
            .iter()
            .map(|&face| batch.face(face))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        batch.add_thread(thread, &faces, Vec::new())?;
        batch.materialize()?;
        Ok::<_, OperationError>(())
    })
    .expect("the thread is recorded");
}

fn threads(part: &Part) -> Vec<(ThreadKey, ThreadNote)> {
    part.threads()
        .map(|(key, thread)| (key, thread.clone()))
        .collect()
}

fn model(part: &Part) -> std::result::Result<Model, Error> {
    let (written, _) = golf_transfer::Part::from_part(part, &Options::default())?;
    Ok(Model {
        parts: vec![written],
        ..Model::default()
    })
}

/// The model read back from its file's bytes.
fn through_bytes(model: Model) -> std::result::Result<Box<Model>, Box<dyn std::error::Error>> {
    let bytes = File::Model {
        model: Box::new(model),
    }
    .to_bytes()?;
    match File::from_bytes(&bytes)? {
        File::Model { model } => Ok(model),
        File::Change { .. } => Err("not a model".into()),
    }
}

#[test]
fn a_threaded_part_reads_back_with_the_same_thread() -> Result {
    let mut part = rod();
    record(
        &mut part,
        ThreadNote {
            band: [ThreadBound::At(2.), ThreadBound::End(5.)],
            ends: [Some(ThreadEnd::RunOut), Some(ThreadEnd::Chamfer)],
            phase: 0.25,
            ..m6()
        },
    );
    let model = through_bytes(model(&part)?)?;
    let [row] = model.parts[0].threads.as_slice() else {
        return Err("the part has one thread".into());
    };
    let [(key, thread)] = threads(&part).try_into().map_err(|_| "one thread")?;
    assert_eq!(row.id, golf_transfer::Id::from(key));
    assert_eq!(
        row.spec,
        ThreadSpec::Listed {
            designation: "M6".into(),
            allowance: None
        }
    );
    assert_eq!(row.designation, "M6");
    assert_eq!(row.side, ThreadSide::External);
    assert_eq!(row.hand, ThreadHand::Right);
    assert_eq!(row.starts, 1);
    assert_eq!(row.pitch, 1.);
    assert_eq!(row.band, [2., 5.]);
    assert_eq!(row.band_ends, [false, true]);
    assert_eq!(row.extent, [2., 5.]);
    let diameters = thread.spec.diameters(golf_threads::Side::External);
    assert_eq!([row.major, row.minor], [diameters.major, diameters.minor]);

    let (read, map) = model.parts[0].to_part()?;
    let [(read_key, read_thread)] = threads(&read).try_into().map_err(|_| "one thread")?;
    assert_eq!(map.threads.get(&row.id), Some(&read_key));
    // The faces are the rebuilt faces of the file's ids.
    let faces = thread
        .faces
        .iter()
        .flat_map(|&face| map.faces[&golf_transfer::Id::from(face)].clone())
        .collect::<Vec<_>>();
    assert_eq!(read_thread, ThreadNote { faces, ..thread });
    Ok(())
}

#[test]
fn an_iso_form_left_hand_thread_with_an_allowance_reads_back() -> Result {
    let spec = golf_threads::Spec::iso_form(6.5, 0.75)?
        .with_starts(2)?
        .left_handed()
        .with_class("6g")?
        .with_allowance(0.01)?;
    let mut part = rod();
    record(
        &mut part,
        ThreadNote {
            spec,
            radius: 3.25,
            ..m6()
        },
    );
    let model = through_bytes(model(&part)?)?;
    let row = &model.parts[0].threads[0];
    assert_eq!(
        row.spec,
        ThreadSpec::IsoForm {
            diameter: 6.5,
            pitch: 0.75,
            starts: 2,
            hand: ThreadHand::Left,
            class: Some("6g".into()),
            allowance: Some(0.01),
        }
    );
    assert_eq!(row.designation, "M6.5x0.75-6g");
    assert_eq!(
        (row.hand, row.starts, row.pitch),
        (ThreadHand::Left, 2, 0.75)
    );
    let (read, _) = model.parts[0].to_part()?;
    assert_eq!(threads(&read)[0].1.spec, spec);
    Ok(())
}

#[test]
fn a_thread_end_that_follows_the_cylinder_is_written_where_the_faces_end() -> Result {
    let mut part = rod();
    // Placed when the rod was longer: the end that follows the cylinder is at the rod's end now.
    record(
        &mut part,
        ThreadNote {
            band: [ThreadBound::End(-6.), ThreadBound::End(7.)],
            ..m6()
        },
    );
    let (row, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
    let row = &row.threads[0];
    assert_eq!(row.band, [-6., 7.]);
    assert_eq!(row.extent, [-5., 5.]);
    Ok(())
}

#[test]
fn reading_refuses_a_thread_golf_does_not_list() -> Result {
    let mut part = rod();
    record(&mut part, m6());
    let mut model = model(&part)?;
    model.parts[0].threads[0].spec = ThreadSpec::Listed {
        designation: "M6.3".into(),
        allowance: None,
    };
    let model = through_bytes(model)?;
    assert!(matches!(model.parts[0].to_part(), Err(Error::Thread(_))));
    Ok(())
}

/// The change from `before` to `after` through a file's bytes, applied to the model of `before`,
/// gives the model of `after`; gives the change.
fn applied(
    before: &Part,
    after: &Part,
) -> std::result::Result<PartChange, Box<dyn std::error::Error>> {
    let (change, _) = PartChange::between(before, after, &Options::default())?;
    let bytes = File::Change {
        change: Box::new(Change {
            parts: vec![change.clone()],
            ..Default::default()
        }),
    }
    .to_bytes()?;
    let File::Change { change: read } = File::from_bytes(&bytes)? else {
        return Err("not a change".into());
    };
    let mut model = model(before)?;
    model.apply(&read)?;
    let expected = Model {
        assembly: model.assembly.clone(),
        ..self::model(after)?
    };
    assert_eq!(model, expected);
    Ok(change)
}

#[test]
fn a_change_adds_changes_and_removes_a_thread() -> Result {
    let mut part = rod();
    let plain = part.snapshot()?;
    record(&mut part, m6());
    let threaded = part.snapshot()?;
    let change = applied(&plain, &threaded)?;
    assert!(change.added.faces.is_empty());
    assert_eq!(change.added.threads.len(), 1);
    assert!(change.removed.threads.is_empty());
    let [(key, thread)] = threads(&threaded).try_into().map_err(|_| "one thread")?;

    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.replace_thread(
            key,
            ThreadNote {
                ends: [None, Some(ThreadEnd::RunOut)],
                ..thread.clone()
            },
        )?;
        batch.materialize()?;
        Ok::<_, OperationError>(())
    })?;
    let changed = part.snapshot()?;
    let change = applied(&threaded, &changed)?;
    let [row] = change.added.threads.as_slice() else {
        return Err("the change has the changed thread".into());
    };
    assert_eq!(row.id, golf_transfer::Id::from(key));
    assert_eq!(row.ends, [None, Some(golf_transfer::ThreadEnd::RunOut)]);
    // The thread's face is not new, so the row names it by id.
    assert!(
        row.faces
            .iter()
            .all(|face| matches!(face, golf_transfer::Reference::Id { .. }))
    );
    assert!(change.removed.threads.is_empty());

    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.remove_thread(key)?;
        batch.materialize()?;
        Ok::<_, OperationError>(())
    })?;
    let change = applied(&changed, &part)?;
    assert!(change.added.threads.is_empty());
    assert_eq!(change.removed.threads, [golf_transfer::Id::from(key)]);
    Ok(())
}

#[test]
fn applying_a_change_refuses_a_thread_on_a_missing_face() -> Result {
    let mut part = rod();
    let plain = part.snapshot()?;
    record(&mut part, m6());
    let (mut change, _) = PartChange::between(&plain, &part, &Options::default())?;
    change.added.threads[0].faces = vec![golf_transfer::Reference::Id {
        id: golf_transfer::Id {
            index: 999,
            version: 1,
        },
    }];
    let mut model = model(&plain)?;
    let unchanged = model.clone();
    let error = model
        .apply(&Change {
            parts: vec![change],
            ..Default::default()
        })
        .expect_err("the thread's face is missing");
    assert!(matches!(
        error,
        Error::Change(golf_transfer::ChangeError::ThreadsMissingFace)
    ));
    assert_eq!(model, unchanged);
    Ok(())
}
