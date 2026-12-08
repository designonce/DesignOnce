/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A body cut into pieces by sheets through it, each piece closed by the part of the sheets inside
//! it.
//!
//! The sheets' regions inside the body are built twice, once facing each way, so that each edge
//! round such a region has four faces; the build then pairs them round the edge, which gives each
//! side its own shell.

use std::collections::HashMap;

use golf_core::part::EdgeKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_spaces::rounding;

use super::Copied;
use super::OperandEdge;
use super::Side;
use super::arrange::PieceKind;
use super::arrange::Region;
use super::body_groups::Groups;
use super::build;
use super::classify;
use super::mapping::Mapping;
use super::poles;
use super::sections;
use super::sections::Found;
use super::sections::SectionCurve;
use super::snap;
use super::tolerances::Tolerances;
use crate::OpError;
use crate::check::Empty;

pub(crate) const NOT_THROUGH: OpError = OpError::Unsupported("the tool does not cut through");

const UNDIVIDED: OpError =
    OpError::Unsupported("the tool cuts the body but leaves it in one piece");

pub(crate) const TOUCHES: OpError = OpError::Unsupported("the tool only touches");

const ALONG: OpError = OpError::Unsupported("a tool that lies along a face of the target");

/// What slicing does where sheets touch a body without cutting into it, or lie along one of its
/// faces.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Contact {
    Refused,
    /// A body the sheets only touch is left as it is, and parts of the sheets along its faces add
    /// nothing.
    Allowed,
}

/// Cuts the operation's part, which holds one body and nothing else, by `tool`'s sheets, and
/// returns whether they cut it. Leaves the body as it is where the sheets miss it. Refuses sheets
/// that end inside the body, and where `contact` refuses it, sheets that only touch it or lie
/// along one of its faces. Validates the result.
pub(crate) fn slice_body(
    operation: &mut Operation,
    tool: &Part,
    sources: Option<&Copied>,
    contact: Contact,
) -> Result<bool, OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let Some(frame) = part.bodies().next().map(|(_, body)| body.placement) else {
            return Ok(false);
        };
        let local;
        let originals;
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
        let cut = slice_in_frame(operation, tool, sources, contact)?;
        if cut {
            super::place_new_owners(operation, frame, |owner| {
                matches!(owner, golf_core::part::Owner::Body(_))
            })?;
        }
        Ok(cut)
    })
}

fn slice_in_frame(
    operation: &mut Operation,
    tool: &Part,
    sources: Option<&Copied>,
    contact: Contact,
) -> Result<bool, OpError> {
    // Each entity's own tolerance is added to these where it is compared.
    let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
    // Where the operands are copies of one shape, the tool takes the body's geometry.
    let snapped = snap::snap(operation.part()?, tool, tolerances)?
        .map(|(part, changes)| Ok::<_, OpError>((snap::sources(tool, &changes, sources)?, part)))
        .transpose()?;
    let (tool, sources) = match &snapped {
        Some((map, part)) => (part, Some(map)),
        None => (tool, sources),
    };
    // Whole spheres with a pole on the other operand are turned to put their poles off it.
    let body_turns = poles::turns(operation.part()?, tool, tolerances)?;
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
    let marks = super::marks::add_marks(&mut found, operands, 0, tolerances)?;
    let (regions, loose) = super::all_regions(operands, &[0, 1], &found, tolerances)?;
    let (mark_loose, loose) = loose
        .into_iter()
        .partition::<Vec<_>, _>(|&(s, ..)| marks.holds(s));
    // The body's faces come first.
    let first_tool = regions
        .iter()
        .position(|r| r.face.0 == 1)
        .unwrap_or(regions.len());
    let tool_sides = classify::classify(operands, &regions[first_tool..], &found, tolerances)?;
    let inside = regions[first_tool..]
        .iter()
        .zip(&tool_sides)
        .filter(|(_, side)| **side == Side::Inside)
        .map(|(region, _)| region)
        .collect::<Vec<_>>();
    let free = free_edges(tool);
    if inside
        .iter()
        .any(|region| ends_inside(region, &free, &found))
    {
        return Err(NOT_THROUGH);
    }
    let on = tool_sides
        .iter()
        .any(|side| matches!(side, Side::OnSame | Side::OnOpposite));
    if inside.is_empty() {
        if contact == Contact::Refused && (on || !found.sections.is_empty()) {
            return Err(TOUCHES);
        }
        return Ok(false);
    }
    if on && contact == Contact::Refused {
        return Err(ALONG);
    }
    // A loose part of a section where the body only touches the tool, as along an edge lying on
    // it, cuts nothing.
    let cutting_loose = loose
        .iter()
        .map(|&(s, ..)| only_touches(operands, &found, s))
        .collect::<Result<Vec<_>, _>>()?
        .contains(&false);
    if cutting_loose || super::loose_bounds(&regions, &loose, &found) {
        return Err(NOT_THROUGH);
    }
    let mut kept = regions[..first_tool]
        .iter()
        .map(|region| (region, false, false))
        .collect::<Vec<_>>();
    kept.extend(
        inside
            .iter()
            .flat_map(|&region| [(region, false, false), (region, true, false)]),
    );
    // The body's regions are tested against no body of the tool, so their sides are not read.
    let sides = std::iter::repeat_n(Side::Outside, first_tool)
        .chain(tool_sides)
        .collect::<Vec<_>>();
    let groups = Groups::new(operands, &regions, &sides, &found, sources)?;
    let origins = build::build(
        operation,
        operands,
        &kept,
        &groups,
        &found,
        tolerances,
        build::Assembly::Boolean(sources),
    )?;
    let placed = marks
        .faces
        .iter()
        .map(|&f| super::marks::loose_marks(&found, f, &mark_loose, &marks, false))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    crate::marks::place_marks(operation, operands[0], &origins.3, &marks.faces, placed)?;
    origins.validate(operation, Empty::Refused, &operands)?;
    // Sheets that cut through the body without dividing it, as through one side of a ring, leave
    // it in one piece.
    if operation.part()?.bodies().nth(1).is_none() {
        return Err(UNDIVIDED);
    }
    Ok(true)
}

/// The edges of `part` that only one face uses, once.
fn free_edges(part: &Part) -> Vec<EdgeKey> {
    let uses = part
        .faces()
        .flat_map(|(_, face)| face.loops().iter().flatten().map(|c| c.edge_key()))
        .fold(HashMap::<EdgeKey, usize>::new(), |mut uses, edge| {
            *uses.entry(edge).or_default() += 1;
            uses
        });
    let mut free = uses
        .into_iter()
        .filter_map(|(edge, count)| (count == 1).then_some(edge))
        .collect::<Vec<_>>();
    free.sort();
    free
}

/// Whether a region of the tool is bounded by part of one of the tool's `free` edges that lies on
/// no face of the body.
fn ends_inside(region: &Region, free: &[EdgeKey], found: &Found) -> bool {
    region.loops.iter().flatten().any(|piece| match piece.kind {
        PieceKind::Edge(OperandEdge(1, e)) => {
            free.binary_search(&e).is_ok()
                && !found
                    .sections
                    .iter()
                    .any(|s| matches!(s.curve, SectionCurve::Edge(x) if x == OperandEdge(1, e)))
        }
        _ => false,
    })
}

/// Whether section `s` separates nothing: one marked touching, or one along an edge of the body
/// whose faces both lie on one side of the tool's face there.
fn only_touches(operands: [&Part; 2], found: &Found, s: usize) -> Result<bool, OpError> {
    let section = &found.sections[s];
    if section.touching {
        return Ok(true);
    }
    let (&SectionCurve::Edge(OperandEdge(0, e)), Some(&(tool_face, _, _))) =
        (&section.curve, section.cuts.first())
    else {
        return Ok(false);
    };
    if tool_face.0 != 1 {
        return Ok(false);
    }
    let body = operands[0];
    let edge = body.edge_record(e)?;
    let u = golf_core::geometry::Umm((section.range.0 + section.range.1) / 2.);
    let p = edge.curve_local().point(u);
    let tangent = edge.curve_local().tangent(u);
    let normal = operands[1].face(tool_face.1)?.surface_normal_at_local(p)?;
    let mut sides = [false; 2];
    for &f in body.edge_faces(e)? {
        let face = body.face(f)?;
        let face_normal = face.surface_normal_at_local(p)?;
        for coedge in face.loops().iter().flatten().filter(|c| c.edge_key() == e) {
            let along = if coedge.reversed { -tangent } else { tangent };
            // A loop has its face on its left, seen from the side its normal points to.
            let into = face_normal.cross(along);
            let error = rounding::of(into.length() * normal.length());
            match rounding::sign(into.dot(normal), error) {
                rounding::Sign::Positive => sides[1] = true,
                rounding::Sign::Negative => sides[0] = true,
                rounding::Sign::Zero | rounding::Sign::Unknown => return Ok(false),
            }
        }
    }
    Ok(sides[0] != sides[1])
}
