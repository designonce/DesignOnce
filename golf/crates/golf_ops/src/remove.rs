/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Features taken out of a part by removing their faces, as holes, bosses and pockets are.

use std::collections::BTreeSet;

use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;

use crate::OpError;
use crate::check::Empty;
use crate::check::validate;

/// `target` with `faces` removed, and each loop of another face along which they meet it removed
/// from that face too, so that its surface closes over where they were: a hole is filled and a
/// boss or pocket taken away. The faces must meet the rest of the part only along whole loops of
/// the faces beside them, other than those faces' outer loops.
///
/// # Errors
///
/// [`OpError::Invalid`] when `faces` is empty. [`OpError::Operation`] when a face is not of the
/// part. [`OpError::Unsupported`] when a face is on a sheet, or the faces meet a face other than
/// along whole inner loops of it. [`OpError::EmptyResult`] when the result has no faces.
/// [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open. Other errors
/// when a record cannot be read or changed.
pub fn remove_faces(target: &mut Part, faces: &[FaceKey]) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_remove_faces(operation, faces))
}

/// [`remove_faces`] in the caller's operation, validating its result.
///
/// # Errors
///
/// [`OpError::Invalid`] when `faces` is empty. [`OpError::Operation`] when a face is not of the
/// part. [`OpError::Unsupported`] when a face is on a sheet, or the faces meet a face other than
/// along whole inner loops of it. [`OpError::EmptyResult`] when the result has no faces.
/// [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open. Other errors
/// when a record cannot be read or changed.
pub fn apply_remove_faces(operation: &mut Operation, faces: &[FaceKey]) -> Result<(), OpError> {
    crate::solids::selected(operation, faces, crate::solids::face_owner, |op, keys| {
        apply_remove_faces_local(op, keys)
    })
}

fn apply_remove_faces_local(operation: &mut Operation, faces: &[FaceKey]) -> Result<(), OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        if faces.is_empty() {
            return Err(OpError::Invalid("no faces to remove"));
        }
        let removed = faces.iter().copied().collect::<BTreeSet<_>>();
        if removed.iter().any(|&f| part.face_record(f).is_err()) {
            return Err(OpError::Invalid("a face to remove that is not of the part"));
        }
        // Each edge of the removed faces either has all its faces removed, or is a boundary of the
        // feature with one face on each side.
        let mut boundary = BTreeSet::<EdgeKey>::new();
        for &f in &removed {
            for c in part.face_record(f)?.loops().iter().flatten() {
                let e = c.edge_key();
                let beside = part.edge_faces(e)?;
                if beside.iter().any(|g| !removed.contains(g)) {
                    boundary.insert(e);
                }
            }
        }
        // The faces beside the feature lose the loops it meets them along.
        let mut kept_loops = Vec::new();
        let beside = boundary
            .iter()
            .map(|&e| {
                part.edge_faces(e)
                    .map(|fs| fs.iter().copied().collect::<Vec<_>>())
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .filter(|g| !removed.contains(g))
            .collect::<BTreeSet<_>>();
        for &g in &beside {
            let loops = part.face_record(g)?.loops();
            let mut kept = Vec::new();
            for (k, l) in loops.iter().enumerate() {
                let on = l
                    .iter()
                    .filter(|c| boundary.contains(&c.edge_key()))
                    .count();
                match (on, k) {
                    (0, _) => kept.push(l.iter().map(|c| c.without_handle()).collect::<Vec<_>>()),
                    (n, k) if n == l.len() && k > 0 => {}
                    _ => {
                        return Err(OpError::Unsupported(
                            "removing faces that meet a face other than along whole inner loops",
                        ));
                    }
                }
            }
            kept_loops.push((g, kept));
        }
        let shells = part
            .shells()
            .map(|(s, rec)| (s, rec.face_keys().collect::<Vec<_>>()))
            .filter(|(_, members)| members.iter().any(|f| removed.contains(f)))
            .collect::<Vec<_>>();
        let mut batch = operation.batch()?;
        for (g, loops) in kept_loops {
            let face = batch.face(g)?;
            let loops = loops
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|c| batch.coedge(c))
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            batch.set_face_loops(face, loops)?;
        }
        for (s, members) in shells {
            let kept = members
                .into_iter()
                .filter(|f| !removed.contains(f))
                .map(|f| batch.face(f))
                .collect::<Result<Vec<_>, _>>()?;
            let shell = batch.shell(s)?;
            batch.set_shell_faces(shell, kept)?;
        }
        for &f in &removed {
            let face = batch.face(f)?;
            batch.remove_face(face)?;
        }
        batch.materialize()?;
        operation.remove_unused()?;
        Ok(())
    })?;
    validate(operation, Empty::Refused)
}
