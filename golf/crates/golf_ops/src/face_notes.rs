/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Face notes, carried onto the faces an operation makes from their faces.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::part::Entity;
use golf_core::part::EntityIdentity;
use golf_core::part::FaceKey;
use golf_core::part::FaceNote;
use golf_core::part::FaceNoteKey;
use golf_core::part::Operation;
use golf_core::part::Part;

use crate::OpError;

enum Settled {
    Keep(FaceNoteKey, FaceNote),
    Remove(FaceNoteKey),
    Made(FaceNote, Vec<FaceKey>, EntityIdentity),
}

/// Gives each face note of the operation's part the faces of the result that came from its faces,
/// with `sources[0]` the part the operation edits and the rest its other operands, as
/// [`settle`](crate::settle) does for threads, whatever surface the faces are on. A note of
/// `sources[0]` the operation removed stays removed; a note of another source comes across as a
/// note made from it; a note left with no faces is removed.
pub(crate) fn settle_face_notes(
    operation: &mut Operation,
    sources: &[&Part],
) -> Result<(), OpError> {
    if operation.part()?.face_notes().next().is_none()
        && sources.iter().all(|s| s.face_notes().next().is_none())
    {
        return Ok(());
    }
    let report = operation.report()?;
    let part = operation.part()?;
    let mut into = BTreeMap::<(usize, FaceKey), BTreeSet<FaceKey>>::new();
    let mut copied = BTreeMap::<EntityIdentity, Vec<FaceNoteKey>>::new();
    for (made, source) in &report.sources {
        match (*made, source.key) {
            (Entity::Face(f), Entity::Face(s)) => {
                if let Some(i) = sources.iter().position(|p| p.key() == source.part) {
                    into.entry((i, s)).or_default().insert(f);
                }
            }
            (Entity::FaceNote(n), Entity::FaceNote(_)) if part.face_note(n).is_ok() => {
                copied.entry(*source).or_default().push(n);
            }
            _ => {}
        }
    }
    let before = sources.first().copied().filter(|b| b.key() == report.input);
    if let Some(before) = before {
        for (_, note) in before.face_notes() {
            for &s in &note.faces {
                if let Some(f) = report.revisions.face(s)? {
                    into.entry((0, s)).or_default().insert(f);
                }
            }
        }
    }
    let own = |key: FaceNoteKey| before.is_some_and(|b| b.face_note(key).is_ok());
    let alive = |faces: &mut dyn Iterator<Item = FaceKey>| {
        faces
            .filter(|&f| part.face_record(f).is_ok())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    };
    let mut settled = Vec::new();
    let mut handled = BTreeSet::new();
    for (i, source) in sources.iter().enumerate() {
        for (key, note) in source.face_notes() {
            let identity = EntityIdentity {
                part: source.key(),
                key: Entity::FaceNote(key),
            };
            let copies = match i == 0 && before.is_some() {
                true if part.face_note(key).is_err() => continue,
                true => vec![key],
                false => (copied.get(&identity).into_iter().flatten().copied())
                    .filter(|k| !own(*k) && !handled.contains(k))
                    .collect(),
            };
            let reached = (note.faces.iter())
                .filter_map(|&s| into.get(&(i, s)))
                .flatten()
                .copied()
                .collect::<Vec<_>>();
            if copies.is_empty() {
                let faces = alive(&mut reached.iter().copied());
                if !faces.is_empty() {
                    settled.push(Settled::Made(note.clone(), faces, identity));
                }
                continue;
            }
            for copy in copies {
                handled.insert(copy);
                let held = part.face_note(copy)?;
                let faces = alive(&mut reached.iter().chain(&held.faces).copied());
                if faces.is_empty() {
                    settled.push(Settled::Remove(copy));
                } else if faces != held.faces {
                    settled.push(Settled::Keep(
                        copy,
                        FaceNote {
                            faces,
                            ..held.clone()
                        },
                    ));
                }
            }
        }
    }
    // Notes this operation added keep the faces they still have.
    for (key, note) in part.face_notes() {
        if own(key) || handled.contains(&key) {
            continue;
        }
        let faces = alive(&mut note.faces.iter().copied());
        if faces.is_empty() {
            settled.push(Settled::Remove(key));
        } else if faces != note.faces {
            settled.push(Settled::Keep(
                key,
                FaceNote {
                    faces,
                    ..note.clone()
                },
            ));
        }
    }
    if settled.is_empty() {
        return Ok(());
    }
    let mut batch = operation.batch()?;
    for edit in settled {
        match edit {
            Settled::Keep(key, note) => batch.replace_face_note(key, note)?,
            Settled::Remove(key) => batch.remove_face_note(key)?,
            Settled::Made(note, faces, from) => {
                let source = sources
                    .iter()
                    .find(|s| s.key() == from.part)
                    .ok_or(OpError::Invalid(
                        "a settled face note's source is not a source",
                    ))?
                    .source(from.key)?;
                let faces = faces
                    .into_iter()
                    .map(|f| batch.face(f))
                    .collect::<Result<Vec<_>, _>>()?;
                batch.add_face_note(note, &faces, vec![source])?;
            }
        }
    }
    batch.materialize()?;
    Ok(())
}
