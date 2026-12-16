/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::BatchEntity;
use golf_core::part::Entity;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::PartKey;

use super::BooleanOp;
use super::Mapping;
use super::Placing;
use super::apply_boolean;
use super::copy_into;
use super::plain_boolean;
use super::snap;
use crate::OpError;
use crate::check::Containment;

/// The reverse cut's history and the original operand versions for a staged exclusive-or.
#[derive(Clone, Debug)]
pub struct ReverseCutReport {
    target: PartKey,
    tool: PartKey,
    history: OperationRecord,
}

impl ReverseCutReport {
    /// The record of the cut of the tool by the target.
    pub fn history(&self) -> &OperationRecord {
        &self.history
    }
}

/// Cuts a fork of `tool` by `target` and records both versions. Both must be committed versions.
///
/// # Errors
///
/// [`OpError::Operation`] when `target` or `tool` is not a committed version.
/// [`OpError::Unsupported`] when an operand holds sheets, wires, points or mesh faces, or the
/// operands meet in a way not handled yet. [`OpError::Opened`] when the result would leave a body
/// open. [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails
/// its other checks. Other errors when a record of an operand cannot be read or the result cannot
/// be built.
pub fn reverse_cut(target: &Part, tool: &Part) -> Result<(Part, ReverseCutReport), OpError> {
    tool.check_committed_source()?;
    let (mut reverse, _) = tool.fork()?;
    let history = plain_boolean(&mut reverse, target, BooleanOp::Cut)?;
    Ok((
        reverse,
        ReverseCutReport {
            target: target.key(),
            tool: tool.key(),
            history,
        },
    ))
}

/// Makes `target` what is inside exactly one of two closed bodies: the solids of `target` less
/// `tool`, beside those of `tool` less `target`, not combined with them. Returns the operation
/// record.
///
/// # Errors
///
/// [`OpError::Operation`] when `target` or `tool` is not a committed version.
/// [`OpError::Unsupported`] when an operand holds sheets, wires, points or mesh faces, or the
/// operands meet in a way not handled yet. [`OpError::Opened`] when the result would leave a body
/// open. [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails
/// its other checks. Other errors when a record of an operand cannot be read or the result cannot
/// be built.
pub fn exclusive_or(target: &mut Part, tool: &Part) -> Result<OperationRecord, OpError> {
    let (tool_less_target, cut) = reverse_cut(target, tool)?;
    target
        .edit_with_report(|operation| apply_exclusive_or(operation, tool, &tool_less_target, &cut))
}

/// [`exclusive_or`] of the current candidate and `tool`, given `tool_less_target`, `tool` less the
/// candidate, and the report of that cut. The caller commits the operation.
///
/// # Errors
///
/// [`OpError::Invalid`] when `cut` is not the report of the cut of `tool` by the candidate, or
/// `tool_less_target` is not its result. [`OpError::Operation`] when `tool_less_target` is not a
/// committed version. [`OpError::Unsupported`] when an operand holds sheets, wires, points or mesh
/// faces, or the operands meet in a way not handled yet. [`OpError::Opened`] when the result would
/// leave a body open. [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the
/// result fails its other checks. Other errors when a record of an operand cannot be read or the
/// result cannot be built.
pub fn apply_exclusive_or(
    operation: &mut Operation,
    tool: &Part,
    tool_less_target: &Part,
    cut: &ReverseCutReport,
) -> Result<(), OpError> {
    operation.step(|operation| {
        if cut.target != operation.part()?.key() || cut.tool != tool.key() {
            return Err(OpError::Invalid(
                "the reverse cut belongs to different operands",
            ));
        }
        let cut = &cut.history;
        if cut.output != tool_less_target.key()
            || cut.revisions.target() != cut.output
            || cut.revisions.source() != cut.input
        {
            return Err(OpError::Invalid(
                "the reverse cut report belongs to another part version",
            ));
        }
        operation.check_source_part(tool_less_target)?;
        let target = operation.snapshot()?;
        let foreign = || OpError::Invalid("the reverse cut source belongs to another part version");
        let mut originals = snap::sources(tool, &cut.revisions, None)?;
        for &(result, source) in &cut.sources {
            let operand = if source.part == cut.input {
                tool
            } else if source.part == target.key() {
                &target
            } else {
                return Err(foreign());
            };
            originals
                .entry(result)
                .or_default()
                .push(operand.source(source.key)?);
        }
        apply_boolean(
            operation,
            tool,
            BooleanOp::Cut,
            Mapping::new(),
            None,
            super::ToolThreads::Plain,
        )?;
        let colour = operation.part()?.colour();
        let mut batch = operation.batch()?;
        let mut copied = Vec::new();
        copy_into(
            &mut batch,
            tool_less_target,
            Placing::Rigid(golf_spaces::Rigid::IDENTITY),
            colour,
            &mut copied,
            None,
        )?;
        let mut bodies = Vec::new();
        for (new, source) in copied {
            let entity = source.identity().key;
            if let (BatchEntity::Body(body), Entity::Body(key)) = (new, entity) {
                let row = cut
                    .body_sources
                    .get(&key)
                    .ok_or(OpError::Invalid("missing reverse cut body sources"))?;
                let resolve_bodies =
                    |sources: &[(golf_core::part::PartKey, golf_core::part::BodyKey)],
                     expected,
                     operand: &Part| {
                        sources
                            .iter()
                            .map(|&(part, key)| {
                                if part != expected {
                                    return Err(foreign());
                                }
                                Ok(operand.source(Entity::Body(key))?)
                            })
                            .collect::<Result<Vec<_>, OpError>>()
                    };
                let targets = resolve_bodies(&row.tools, target.key(), &target)?;
                let tools = resolve_bodies(&row.targets, cut.input, tool)?;
                targets
                    .iter()
                    .chain(&tools)
                    .try_for_each(|source| batch.add_continuation(new, source.clone()))?;
                bodies.push((body, targets, tools));
            } else if let Some(inputs) = originals.get(&entity) {
                inputs
                    .iter()
                    .try_for_each(|input| batch.add_continuation(new, input.clone()))?;
            }
        }
        let installed = batch.materialize()?;
        bodies.into_iter().try_for_each(|(body, targets, tools)| {
            operation.record_body_sources(installed.body(body)?, &targets, &tools)
        })?;
        crate::check::validate_from(
            operation,
            crate::check::Empty::Allowed,
            Containment::Returned,
            &[],
        )
    })
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry3;

    use super::*;
    #[test]
    fn exclusive_or_rejects_foreign_entity_and_body_sources()
    -> Result<(), Box<dyn std::error::Error>> {
        let (mut target, _) = crate::cuboid(2., 2., 2.)?;
        target.edit(|op| op.move_by(&Isometry3::translation(-1., -1., -1.)))?;
        let (tool, _) = crate::cuboid(2., 2., 2.)?;
        let (reverse, cut) = reverse_cut(&target, &tool)?;
        let foreign = target.fork()?.0.key();
        let before = target.key();
        let stale = target.edit_with_report(|operation| {
            operation.move_by(&Isometry3::translation(1., 0., 0.))?;
            apply_exclusive_or(operation, &tool, &reverse, &cut)
        });
        assert!(matches!(stale, Err(OpError::Invalid(_))));
        assert_eq!(target.key(), before);
        let mut entity = cut.clone();
        entity
            .history
            .sources
            .first_mut()
            .expect("cut sources")
            .1
            .part = foreign;
        let mut target_row = cut.clone();
        target_row
            .history
            .body_sources
            .values_mut()
            .next()
            .expect("cut body")
            .targets[0]
            .0 = foreign;
        let mut tool_row = cut;
        tool_row
            .history
            .body_sources
            .values_mut()
            .next()
            .expect("cut body")
            .tools[0]
            .0 = foreign;
        for report in [entity, target_row, tool_row] {
            let result = target.edit_with_report(|operation| {
                assert_eq!(operation.snapshot()?.key(), before);
                apply_exclusive_or(operation, &tool, &reverse, &report)
            });
            assert!(matches!(result, Err(OpError::Invalid(_))));
            assert_eq!(target.key(), before);
        }
        Ok(())
    }
}
