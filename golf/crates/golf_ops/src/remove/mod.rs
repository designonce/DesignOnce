/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Removing faces from a solid and extending their neighbours' surfaces to close each opening.

mod closure;
mod crossing;
mod edges;
mod edit;
mod opening;
mod surfaces;

use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;

use crate::OpError;
use crate::check::Empty;
use crate::check::tolerance_for;
use crate::check::validate;

/// Why [`remove_faces`] could not close an opening over the removed faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RemoveReason {
    /// A neighbour face's surface cannot be extended far enough to close the opening.
    #[error("surface cannot be extended")]
    NotExtended,
    /// The extended neighbour surfaces do not close over the opening.
    #[error("opening does not close")]
    DoesNotClose,
    /// Closing the opening would make a neighbour face lose area.
    #[error("closing the opening would shrink a neighbour face")]
    WouldShrink,
    /// Two neighbour faces meet tangentially, or a partial fillet chain is removed.
    #[error("neighbour faces meet tangentially")]
    Tangent,
    /// More than one closure agrees, or two events meet within tolerance.
    #[error("closure is ambiguous")]
    Ambiguous,
    /// A grown neighbour face crosses another kept face.
    #[error("grown face crosses another face")]
    Crosses,
    /// Two coincident neighbour faces face opposite ways.
    #[error("coincident neighbour faces have opposite senses")]
    OppositeSense,
    /// A neighbour face's seam edges cannot be taken out without opening its loops.
    #[error("seam edges cannot be removed from face")]
    Seam,
    /// A surface or face intersection trace failed to complete.
    #[error("surface intersection trace failed")]
    TraceFailed,
}

/// Removes `faces` from `target` and extends the neighbour faces' surfaces to close each opening.
///
/// Neighbour faces keep their existing area, except for cut-off regions bounded only by boundary
/// edges against the removed faces and the neighbour's own new or lengthened edges (with no kept
/// edge shortened, no kept vertex, inner loop or mark inside the lost region, and the face
/// staying one non-empty piece). Any case that would otherwise lose area, cannot be extended,
/// does not close, is ambiguous, is tangent, crosses another face, has opposite-sense coincident
/// neighbours, has unremovable seams, or fails an intersection trace is refused.
///
/// # Errors
///
/// [`OpError::Invalid`] when `faces` is empty or an edge has more than two faces.
/// [`OpError::Operation`] when a face is not of the part. [`OpError::Unsupported`] when a face is
/// on a sheet. [`OpError::RemoveFailed`] with a [`RemoveReason`] and the input faces involved when
/// an opening cannot be closed. [`OpError::EmptyResult`] when the result has no faces.
/// [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open. Other errors
/// when a record cannot be read or changed.
pub fn remove_faces(target: &mut Part, faces: &[FaceKey]) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_remove_faces(operation, faces))
}

/// Applies [`remove_faces`] in the caller's operation and validates its result.
///
/// # Errors
///
/// The same errors as [`remove_faces`].
pub fn apply_remove_faces(operation: &mut Operation, faces: &[FaceKey]) -> Result<(), OpError> {
    crate::solids::selected(operation, faces, crate::solids::face_owner, |op, keys| {
        apply_remove_faces_local(op, keys)
    })
}

fn apply_remove_faces_local(operation: &mut Operation, faces: &[FaceKey]) -> Result<(), OpError> {
    let (planned, tolerance) = {
        let part = operation.part()?;
        let tolerance = tolerance_for(golf_spaces::Tolerance::Default, [part])?;
        let mut openings = opening::analyse(part, faces, tolerance)?;
        let closure = closure::plan_body(part, &mut openings, tolerance)?;
        let planned = crossing::build_and_check(part, &openings, &closure, tolerance)?;
        (planned, tolerance)
    };
    edit::apply(operation, &planned, tolerance)?;
    validate(operation, Empty::Refused)
}
