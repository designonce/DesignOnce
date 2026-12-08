/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A part's faces on one surface, and edges along one curve, joined, as a file's often are not.

use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;

use crate::OpError;
use crate::boolean::EdgeOrigins;
use crate::boolean::Scope;
use crate::boolean::clean;
use crate::check::Empty;
use crate::check::validate;

/// `target` with faces that meet along an edge and lie on one surface, the same way round, joined
/// into one; seams taken out of faces that go all the way round; and edges that meet at a vertex
/// only they use, along one curve, joined into one. Its shape is unchanged.
///
/// # Errors
///
/// [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open. Other errors
/// when a record of the part cannot be read or the faces and edges cannot be joined.
pub fn heal(target: &mut Part) -> Result<OperationRecord, OpError> {
    target.edit_with_report(apply_heal)
}

/// [`heal`] in the caller's operation, validating its result.
///
/// # Errors
///
/// [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open. Other errors
/// when a record of the part cannot be read or the faces and edges cannot be joined.
pub fn apply_heal(operation: &mut Operation) -> Result<(), OpError> {
    crate::solids::each_owner(operation, crate::solids::Owners::All, apply_heal_local)
}

fn apply_heal_local(operation: &mut Operation) -> Result<(), OpError> {
    operation.step(|operation| {
        let mut origins = EdgeOrigins::default();
        clean(
            operation,
            BASE_TOLERANCE,
            &mut origins,
            Scope::All,
            &Default::default(),
        )?;
        crate::seams::remove_seams(operation)?;
        // Edges that met at a seam's ends meet only each other now.
        clean(
            operation,
            BASE_TOLERANCE,
            &mut origins,
            Scope::All,
            &Default::default(),
        )
    })?;
    validate(operation, Empty::Allowed)
}
