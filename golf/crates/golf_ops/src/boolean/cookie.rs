/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The faces of a Boolean's target that its result keeps, without the tool's faces.

use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::SheetKey;

use super::BooleanOp;
use crate::OpError;

/// `target`'s faces, cut where the tool's faces cross them, whose regions the Boolean `op` of
/// `target` and `tool` keeps, as sheets; each face's source is the target's face it lies in.
/// Refuses what the Booleans refuse.
///
/// # Errors
///
/// [`OpError::Operation`] when `tool` is not a committed version. [`OpError::Unsupported`] when an
/// operand holds sheets, wires, points or mesh faces, or the operands meet in a way not handled
/// yet. [`OpError::Context`] holding the issue when the result fails its check. Other errors when a
/// record of an operand cannot be read or the result cannot be built.
pub fn cookie_cut(
    target: &mut Part,
    tool: &Part,
    op: BooleanOp,
) -> Result<(Vec<SheetKey>, OperationRecord), OpError> {
    tool.check_committed_source()?;
    let mut sheets = Vec::new();
    let record = target.edit_with_report(|operation| {
        sheets = apply_cookie_cut(operation, tool, op)?;
        Ok::<_, OpError>(())
    })?;
    Ok((sheets, record))
}

/// [`cookie_cut`] in the caller's operation, validating its result. Each sheet is one set of faces
/// that join through edges or vertices, in the order of their first faces; none where the Boolean
/// keeps no face of the target, which leaves the part empty.
///
/// # Errors
///
/// [`OpError::Operation`] when `tool` is neither a committed version nor a version made in this
/// operation. [`OpError::Unsupported`] when an operand holds sheets, wires, points or mesh faces,
/// or the operands meet in a way not handled yet. [`OpError::Context`] holding the issue when the
/// result fails its check. Other errors when a record of an operand cannot be read or the result
/// cannot be built.
pub fn apply_cookie_cut(
    operation: &mut Operation,
    tool: &Part,
    op: BooleanOp,
) -> Result<Vec<SheetKey>, OpError> {
    operation.step(|operation| {
        operation.check_source_part(tool)?;
        for part in [operation.part()?, tool] {
            if !super::solids_only(part)? {
                return Err(SHEET_OPERAND);
            }
            if super::has_mesh_faces(part) {
                return Err(MESH);
            }
        }
        // Regions are classified by counting where rays cross the tool's faces, which gives the
        // wrong side inside bodies that overlap, so those are united first.
        let united;
        let tool = match super::has_body_candidates(tool)? {
            true => {
                united = super::union_of_bodies(tool, None)?.0;
                &united
            }
            false => tool,
        };
        super::imprint::with_sections(
            operation,
            tool,
            |operation, operands, found, tolerances| {
                super::split::cut_kept(operation, operands, found, tolerances, op)
            },
        )?;
        let kept = operation
            .part()?
            .faces()
            .map(|(key, _)| key)
            .collect::<Vec<FaceKey>>();
        match kept.is_empty() {
            true => crate::retain_shells(operation, &[]).map(|()| Vec::new()),
            false => crate::apply_sheets_from_faces(operation, &kept),
        }
    })
}

const MESH: OpError = OpError::Unsupported("Booleans with mesh faces");

const SHEET_OPERAND: OpError = OpError::Unsupported("Boolean operations on a sheet, wire or point");
