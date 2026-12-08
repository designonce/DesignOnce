/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A part's faces cut where another part's faces cross them, with every region kept.

use golf_core::part::EdgeKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::PartKey;

use super::mapping::Mapping;
use super::poles;
use super::sections;
use super::sections::Found;
use super::snap;
use super::split::cut_all;
use super::tolerances::Tolerances;
use crate::OpError;

const WIRE_TOOL: OpError = OpError::Unsupported("imprinting with a wire");

const ONTO_WIRE: OpError = OpError::Unsupported("imprinting onto a wire");

const MESH: OpError = OpError::Unsupported("imprinting with mesh faces");

/// Cuts the operation's part's faces along where `tool`'s faces cross them, and along `tool`'s
/// edges that lie on them, keeping every region, and returns the edges made along those curves
/// and the key of the part the faces are sources in. Validates the result.
pub(crate) fn imprint(
    operation: &mut Operation,
    tool: &Part,
) -> Result<(Vec<EdgeKey>, PartKey), OpError> {
    operation.step(|operation| {
        if operation.part()?.wireframes().next().is_some() {
            return Err(ONTO_WIRE);
        }
        if tool.wireframes().next().is_some() {
            return Err(WIRE_TOOL);
        }
        if super::has_mesh_faces(operation.part()?) || super::has_mesh_faces(tool) {
            return Err(MESH);
        }
        let target = operation.part()?;
        let input = target.key();
        let owners = target.owners().collect::<Vec<_>>();
        let tools = tool
            .owners()
            .map(|owner| enclosure(tool, owner))
            .collect::<Result<Vec<_>, _>>()?;
        let mut candidates = Vec::new();
        for &owner in &owners {
            let bounds = enclosure(target, owner)?;
            if tools
                .iter()
                .any(|&other| bounds.zip(other).is_none_or(|(a, b)| a.overlaps(&b)))
            {
                candidates.push(owner);
            }
        }
        let mut edges = Vec::new();
        for owner in candidates {
            let frame = operation.part()?.owner_placement(owner)?;
            let local;
            let originals;
            let sources = None;
            let (tool, sources) = match super::in_frame(tool, frame)? {
                true => (tool, sources),
                false => {
                    let (mut copy, mut revisions) = tool.fork()?;
                    let (_, changes) = copy.edit(|op| op.express_in_frame(frame))?;
                    revisions.then(&changes)?;
                    originals = snap::sources(tool, &revisions, sources)?;
                    local = copy;
                    (&local, Some(&originals))
                }
            };
            let edit = |op: &mut Operation| {
                let (_, made) = imprint_in_frame(
                    op,
                    tool,
                    sources,
                    if owners.len() == 1 {
                        Stage::Edit
                    } else {
                        Stage::Confirmed
                    },
                )?;
                if !made.is_empty() {
                    super::place_new_owners(op, frame, |_| true)?;
                }
                Ok::<_, OpError>(made)
            };
            if owners.len() == 1 {
                edges.extend(edit(operation)?);
            } else {
                let (mut probe, _) = operation.part()?.detach()?.0.fork_owners(&[owner])?;
                let (hit, _) = probe
                    .edit(|op| imprint_in_frame(op, tool, sources, Stage::Discover).map(|r| r.0))?;
                if hit {
                    edges.extend(operation.with_owners(&[owner], edit)?);
                }
            }
        }
        edges.sort();
        Ok((edges, input))
    })
}

fn enclosure(
    part: &Part,
    owner: golf_core::part::Owner,
) -> Result<Option<golf_bvh::Aabb<golf_spaces::Vector3>>, OpError> {
    match owner {
        golf_core::part::Owner::Body(key) => super::body_enclosure(part, part.body(key)?),
        golf_core::part::Owner::Sheet(key) => {
            let sheet = part.sheet(key)?;
            let tolerance = Tolerances::new(golf_core::part::BASE_TOLERANCE);
            Ok(part
                .shell_record(sheet.shell)?
                .face_enclosure(sheet.placement)
                .map(|(b, t)| {
                    b.grown(tolerance.reach(super::tolerances::Own::of(
                        t.max(golf_core::part::BASE_TOLERANCE),
                    )))
                }))
        }
        golf_core::part::Owner::Wireframe(_) => Ok(None),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Discover,
    Edit,
    Confirmed,
}

fn imprint_in_frame(
    operation: &mut Operation,
    tool: &Part,
    sources: Option<&super::Copied>,
    stage: Stage,
) -> Result<(bool, Vec<EdgeKey>), OpError> {
    let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
    let snapped = snap::snap(operation.part()?, tool, tolerances)?
        .map(|(part, changes)| Ok::<_, OpError>((snap::sources(tool, &changes, sources)?, part)))
        .transpose()?;
    let (tool, sources) = match &snapped {
        Some((map, part)) => (part, Some(map)),
        None => (tool, sources),
    };
    // Whole spheres with a pole on the other operand are turned to put their poles off it.
    let body_turns = poles::turns(operation.part()?, tool, tolerances)?;
    if !body_turns.is_empty() && stage == Stage::Edit {
        let (mut probe, _) = operation.part()?.detach()?;
        let ((hit, _), _) =
            probe.edit(|op| imprint_in_frame(op, tool, sources, Stage::Discover))?;
        if !hit {
            return Ok((false, Vec::new()));
        }
    }
    if !body_turns.is_empty() {
        poles::turn(operation, &body_turns)?;
    }
    let tool_turns = poles::turns(tool, operation.part()?, tolerances)?;
    let turned = match tool_turns.is_empty() {
        true => None,
        false => {
            let (part, changes) = poles::turned_copy(tool, &tool_turns)?;
            Some((snap::sources(tool, &changes, sources)?, part))
        }
    };
    let (tool, sources) = match &turned {
        Some((map, part)) => (part, Some(map)),
        None => (tool, sources),
    };
    let model = crate::read_snapshot(operation)?;
    let operands = [&*model, tool];
    let mut found = sections::sections(
        operands.map(|part| part.view()),
        tolerances,
        Mapping::default(),
    )?;
    let hit = !found.sections.is_empty() || !found.splits.is_empty();
    let edges = if hit && stage != Stage::Discover {
        let marks = super::marks::add_marks(&mut found, operands, 0, tolerances)?;
        cut_all(operation, operands, &mut found, tolerances, sources, &marks)?
    } else {
        Vec::new()
    };
    Ok((hit, edges))
}

/// Runs `cut` on a snapshot of the operation's part and `tool`, both in the frame of the part's
/// first owner, with where their faces cross, then places the owners `cut` makes in that frame.
/// Returns `None`, running nothing, where the part has no owner.
pub(super) fn with_sections<T>(
    operation: &mut Operation,
    tool: &Part,
    cut: impl FnOnce(&mut Operation, [&Part; 2], &mut Found, Tolerances) -> Result<T, OpError>,
) -> Result<Option<T>, OpError> {
    let target = operation.part()?;
    let Some(frame) = target
        .owners()
        .next()
        .map(|o| target.owner_placement(o))
        .transpose()?
    else {
        return Ok(None);
    };
    if !super::in_frame(target, frame)? {
        operation.express_in_frame(frame)?;
    }
    let local;
    let tool = match !super::in_frame(tool, frame)? {
        true => {
            let (mut copy, _) = tool.fork()?;
            copy.edit(|op| op.express_in_frame(frame))?;
            local = copy;
            &local
        }
        false => tool,
    };
    let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
    // Where the parts are copies of one shape, the tool takes the target's geometry.
    let snapped = snap::snap(operation.part()?, tool, tolerances)?.map(|(part, _)| part);
    let tool = snapped.as_ref().unwrap_or(tool);
    // Whole spheres with a pole on the other part are turned to put their poles off it.
    let target_turns = poles::turns(operation.part()?, tool, tolerances)?;
    if !target_turns.is_empty() {
        poles::turn(operation, &target_turns)?;
    }
    let tool_turns = poles::turns(tool, operation.part()?, tolerances)?;
    let turned = match tool_turns.is_empty() {
        true => None,
        false => Some(poles::turned_copy(tool, &tool_turns)?.0),
    };
    let tool = turned.as_ref().unwrap_or(tool);
    let model = crate::read_snapshot(operation)?;
    let operands = [&*model, tool];
    let mut found = sections::sections(
        operands.map(|part| part.view()),
        tolerances,
        Mapping::default(),
    )?;
    let made = cut(operation, operands, &mut found, tolerances)?;
    // Every owner was expressed in `frame`, so one at the identity is new or was expressed.
    super::place_new_owners(operation, frame, |_| true)?;
    Ok(Some(made))
}
