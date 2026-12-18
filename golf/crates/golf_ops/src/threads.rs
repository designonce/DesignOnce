/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Threads a part records on its cylinders, carried onto the faces an operation makes from them.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::Surface;
use golf_core::part::Entity;
use golf_core::part::EntityIdentity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::ThreadKey;
use golf_core::part::ThreadNote;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::OpError;

/// Brings the marks, threads and face notes of the operation's part into line with its faces after an
/// operation that may have rebuilt them, with `sources[0]` the part the operation edits and the
/// rest its other operands.
///
/// Each face that changed keeps the parts of its marks inside it; a face without marks takes those
/// of each face of a source it came from that lies on the same surface with the same parameters.
/// Records, for each face of a source, how many of its marks the result does not keep whole as
/// marks: those removed with their face or moved off it, cut short, or now part of a boundary.
///
/// A thread of a source keeps each face of the result that came from one of its faces and lies on
/// its cylinder, on its side: the same radius and axis, to the face's tolerance. A thread of
/// `sources[0]` that the operation removed stays removed, and one the operation copied, as it does
/// when it joins overlapping bodies, keeps its key and takes the copy's faces. A thread of another
/// source comes across as a new thread made from it; one a cut made on the other side, to mate
/// with it, is recorded as made. A thread left with no faces is removed and recorded as dropped.
/// Face notes follow their faces in the same way, onto faces of any surface, and are removed
/// without a record when no face is left.
///
/// An operation that runs other steps first calls it with the part it started from.
///
/// # Errors
///
/// [`OpError::Operation`] when a record of the operation's part or of a source cannot be read, or
/// its marks or threads cannot be set. Other errors when a mark cannot be clipped to its face.
pub fn settle(operation: &mut Operation, sources: &[&Part]) -> Result<(), OpError> {
    crate::marks::settle_marks(operation, sources)?;
    settle_threads(operation, sources)?;
    crate::face_notes::settle_face_notes(operation, sources)
}

enum Settled {
    Keep(ThreadKey, ThreadNote),
    Remove(ThreadKey),
    /// A new thread, made from a thread of a source: on its cylinder, or mating with it.
    Made(ThreadNote, Vec<FaceKey>, EntityIdentity, Carried),
}

/// How a new thread carries a thread of a source.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Carried {
    /// On the source thread's cylinder, as it is.
    Across,
    /// On the other side of the source thread's faces, mating with it.
    Mating,
}

fn settle_threads(operation: &mut Operation, sources: &[&Part]) -> Result<(), OpError> {
    if operation.part()?.threads().next().is_none()
        && sources.iter().all(|s| s.threads().next().is_none())
    {
        return Ok(());
    }
    let report = operation.report()?;
    let part = operation.part()?;
    // Each face of a source and the faces of the result made from it or kept as it.
    let mut into = BTreeMap::<(usize, FaceKey), BTreeSet<FaceKey>>::new();
    // Each thread of a source and the threads of the result copied from it.
    let mut copied = BTreeMap::<EntityIdentity, Vec<ThreadKey>>::new();
    for (made, source) in &report.sources {
        match (*made, source.key) {
            (Entity::Face(f), Entity::Face(s)) => {
                if let Some(i) = sources.iter().position(|p| p.key() == source.part) {
                    into.entry((i, s)).or_default().insert(f);
                }
            }
            (Entity::Thread(t), Entity::Thread(_)) if part.thread(t).is_ok() => {
                copied.entry(*source).or_default().push(t);
            }
            _ => {}
        }
    }
    let before = sources.first().copied().filter(|b| b.key() == report.input);
    if let Some(before) = before {
        for (_, thread) in before.threads() {
            for &s in &thread.faces {
                if let Some(f) = report.revisions.face(s)? {
                    into.entry((0, s)).or_default().insert(f);
                }
            }
        }
    }
    let own = |key: ThreadKey| before.is_some_and(|b| b.thread(key).is_ok());
    let mut settled = Vec::new();
    let mut dropped = Vec::new();
    let mut handled = BTreeSet::new();
    for (i, source) in sources.iter().enumerate() {
        for (key, thread) in source.threads() {
            let identity = EntityIdentity {
                part: source.key(),
                key: Entity::Thread(key),
            };
            let copies_made = (copied.get(&identity).into_iter().flatten().copied())
                .filter(|k| !handled.contains(k))
                .collect::<BTreeSet<_>>();
            let mut candidates = (thread.faces.iter())
                .filter_map(|&s| into.get(&(i, s)))
                .flatten()
                .copied()
                .collect::<BTreeSet<_>>();
            let copies = match i == 0 && before.is_some() {
                // A thread the operation removed stays removed.
                true if part.thread(key).is_err() => continue,
                // A copy the operation made of one of the part's own threads, as when it joins
                // the part's overlapping bodies, gives its faces back to that thread.
                true => {
                    for copy in copies_made {
                        handled.insert(copy);
                        candidates.extend(&part.thread(copy)?.faces);
                        settled.push(Settled::Remove(copy));
                    }
                    vec![key]
                }
                false => copies_made.into_iter().collect(),
            };
            if copies.is_empty() {
                let faces = on_cylinder_of(part, candidates.iter().copied(), thread)?;
                if !faces.is_empty() {
                    settled.push(Settled::Made(
                        thread.clone(),
                        faces,
                        identity,
                        Carried::Across,
                    ));
                    continue;
                }
                // A cut leaves the thread that mates with its tool's where the tool's was.
                if i > 0
                    && let Some(mate) = mating(thread)
                {
                    let faces = on_cylinder_of(part, candidates.iter().copied(), &mate)?;
                    if !faces.is_empty() {
                        settled.push(Settled::Made(mate, faces, identity, Carried::Mating));
                        continue;
                    }
                }
                dropped.push(identity);
                continue;
            }
            let mut kept = false;
            for copy in copies {
                handled.insert(copy);
                let note = part.thread(copy)?;
                let reach = candidates.iter().chain(&note.faces).copied();
                let faces = on_cylinder_of(part, reach, note)?;
                kept |= !faces.is_empty();
                if faces.is_empty() {
                    settled.push(Settled::Remove(copy));
                } else if !faces
                    .iter()
                    .eq(&note.faces.iter().copied().collect::<BTreeSet<_>>())
                {
                    settled.push(Settled::Keep(
                        copy,
                        ThreadNote {
                            faces,
                            ..note.clone()
                        },
                    ));
                }
            }
            if !kept {
                dropped.push(identity);
            }
        }
    }
    // Threads this operation added keep the faces they still have.
    for (key, thread) in part.threads() {
        if own(key) || handled.contains(&key) {
            continue;
        }
        let faces = (thread.faces.iter().copied())
            .filter(|&f| part.face_record(f).is_ok())
            .collect::<Vec<_>>();
        if faces.is_empty() {
            settled.push(Settled::Remove(key));
        } else if faces != thread.faces {
            settled.push(Settled::Keep(
                key,
                ThreadNote {
                    faces,
                    ..thread.clone()
                },
            ));
        }
    }
    let mut mates = Vec::new();
    if !settled.is_empty() {
        let mut batch = operation.batch()?;
        for edit in settled {
            match edit {
                Settled::Keep(key, thread) => {
                    batch.replace_thread(key, thread)?;
                }
                Settled::Remove(key) => batch.remove_thread(key)?,
                Settled::Made(thread, faces, from, carried) => {
                    let source = sources
                        .iter()
                        .find(|s| s.key() == from.part)
                        .ok_or(OpError::Invalid(
                            "a settled thread's source is not a source",
                        ))?
                        .source(from.key)?;
                    let faces = faces
                        .into_iter()
                        .map(|f| batch.face(f))
                        .collect::<Result<Vec<_>, _>>()?;
                    let index = batch.add_thread(thread, &faces, vec![source])?;
                    if carried == Carried::Mating {
                        mates.push((index, from));
                    }
                }
            }
        }
        let result = batch.materialize()?;
        for (index, from) in mates {
            operation.record_made_thread(result.threads()[index], from);
        }
    }
    for thread in dropped {
        operation.record_dropped_thread(thread);
    }
    Ok(())
}

/// The thread on the other side that mates with `thread`, on its axis and band, at its phase, on
/// no faces yet: at the mating spec's [blank diameter](golf_threads::Spec::blank_diameter), with
/// its ends left to the default. `None` where that cylinder is not on the far side of the thread's
/// own, as for no standard thread, and for a taper thread, whose mating cone a cut does not make.
pub(crate) fn mating(thread: &ThreadNote) -> Option<ThreadNote> {
    if thread.spec.taper().is_some() {
        return None;
    }
    let spec = thread.spec.mating();
    let side = thread.side.other();
    let radius = spec.blank_diameter(side) / 2.;
    let beyond = match side {
        golf_threads::Side::Internal => radius < thread.radius,
        golf_threads::Side::External => radius > thread.radius,
    };
    beyond.then(|| ThreadNote {
        faces: Vec::new(),
        spec,
        side,
        frame: thread.frame,
        radius,
        band: thread.band,
        ends: [None, None],
        phase: thread.phase,
    })
}

/// Those of `faces` that are faces of `part` on the cylinder of `thread`, in key order, once each.
fn on_cylinder_of(
    part: &Part,
    faces: impl IntoIterator<Item = FaceKey>,
    thread: &ThreadNote,
) -> Result<Vec<FaceKey>, OpError> {
    let mut kept = BTreeSet::new();
    for face in faces {
        if part.face_record(face).is_ok() && on_cylinder(part, face, thread)? {
            kept.insert(face);
        }
    }
    Ok(kept.into_iter().collect())
}

/// Whether `face` of `part` lies on the cylinder of `thread`, or on the cone of a taper thread,
/// with its material on the thread's side: its radius within the face's tolerance of the thread's,
/// and its axis within that of the thread's axis, at both ends of the thread's band.
pub(crate) fn on_cylinder(
    part: &Part,
    face: FaceKey,
    thread: &ThreadNote,
) -> Result<bool, OpError> {
    let record = part.face_record(face)?;
    let surface = record.surface_local();
    // The face's radius at the plane through its surface's origin, and how much it grows along
    // its surface's z.
    let (radius, slope) = match (&**surface.geometry, thread.slope()) {
        (Surface::Cylinder(cylinder), 0.) => (cylinder.radius(), 0.),
        (Surface::Cone(cone), slope) if slope != 0. => (cone.radius(), cone.slope()),
        _ => return Ok(false),
    };
    // A cylinder's or a narrow cone's own normal points away from its axis.
    let side = match record.same_sense {
        true => golf_threads::Side::External,
        false => golf_threads::Side::Internal,
    };
    if side != thread.side {
        return Ok(false);
    }
    let reach = golf_core::part::BASE_TOLERANCE.max(record.tolerance());
    let placement = part.body_placement(Entity::Face(face))?.rigid();
    let origin: Point3 = placement * surface.isometry.translation();
    let axis = placement.transform_vector(surface.isometry.transform_vector(Vector3::Z));
    Ok(thread.band.iter().all(|bound| {
        let z = bound.at();
        let on_thread = thread.frame * Point3::new(0., 0., z);
        let off = on_thread - origin;
        let height = off.dot(axis);
        (off - axis * height).length() <= reach
            && (radius + slope * height - thread.radius_at(z)).abs() <= reach
    }))
}
