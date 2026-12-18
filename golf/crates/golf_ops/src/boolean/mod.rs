/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Booleans of two parts, in six stages:
//!
//! 1. [`sections`]: where each pair of faces whose boxes meet crosses, as section edges with their
//!    pcurve on both faces, and where they split the faces' boundary edges. Faces lying on each
//!    other take the boundary edges of one that lie on the other as sections.
//! 2. [`arrange`]: each face cut along its sections into regions, traced in its parameters.
//! 3. [`classify`]: each region inside or outside the other part, or on a face of it.
//! 4. Selection: the regions the operation keeps.
//! 5. [`build`]: a new part from them, sharing the inputs' surfaces and curves.
//! 6. [`clean`]: faces on one surface and edges along one curve joined.

mod arrange;
pub(crate) mod body_groups;
mod build;
mod classify;
mod clean;
mod cookie;
mod exclusive;
mod imprint;
mod marks;
mod mating;
pub(crate) use clean::Scope;
pub(crate) use clean::clean;
pub(crate) use imprint::imprint;
pub(crate) use slice::Contact;
pub(crate) use slice::slice_body;
pub(crate) use split::split_faces;
mod mapping;
pub(crate) use mapping::Coincidence;
mod pieces;
mod poles;
pub(crate) mod rays;
mod sections;
mod slice;
mod snap;
mod split;
pub(crate) mod tolerances;

pub(super) fn cmp_f64_first<U>(a: &(f64, U), b: &(f64, U)) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0)
}

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

pub use cookie::apply_cookie_cut;
pub use cookie::cookie_cut;
pub use exclusive::ReverseCutReport;
pub use exclusive::apply_exclusive_or;
pub use exclusive::exclusive_or;
pub use exclusive::reverse_cut;
use golf_core::geometry::Umm;
use golf_core::part::BatchEntity;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::SourceEntity;
pub(crate) use golf_sketch::Side;
pub use mapping::EdgeAlong;
pub use mapping::EdgeMatch;
pub use mapping::Mapping;
pub use mapping::SharedFace;
pub use mapping::VertexMatch;
pub use pieces::Piece;
pub use pieces::Pieces;
pub use pieces::SharedFaces;
pub(crate) use pieces::add_cells;
pub use pieces::pieces;
pub(crate) use pieces::shared_faces;
pub(crate) use sections::geometry;
pub(crate) use tolerances::Own;
pub(crate) use tolerances::Tolerances;

use crate::OpError;
use crate::check::Containment;
use crate::check::Empty;

/// Which Boolean operation to apply to two parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooleanOp {
    /// Everything in either part.
    Fuse,
    /// The first part less the second.
    Cut,
    /// What the parts share.
    Common,
}

/// What a cut does where a tool records a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolThreads {
    /// Cuts the thread that mates with it, as [`mating::mated_tool`] makes the tool: a modelling
    /// edit's cut.
    Mate,
    /// Cuts the tool's space as it is: a query's, a comparison's or another operation's own cut.
    Plain,
}

/// One of the two operands' faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct FaceId(pub usize, pub FaceKey);

/// One of the two operands' edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct OperandEdge(pub usize, pub EdgeKey);

impl BooleanOp {
    /// The 2D operation of the same name, whose table of what is kept this one shares.
    fn combine(self) -> golf_sketch::Combine {
        match self {
            BooleanOp::Fuse => golf_sketch::Combine::Fuse,
            BooleanOp::Cut => golf_sketch::Combine::Cut,
            BooleanOp::Common => golf_sketch::Combine::Intersect,
        }
    }
}

/// Whether `op` may give an empty part from `operands`: a fuse only when they are all empty.
fn empty_result<'a>(op: BooleanOp, operands: impl IntoIterator<Item = &'a Part>) -> Empty {
    match op {
        BooleanOp::Fuse if operands.into_iter().any(|b| b.faces().next().is_some()) => {
            Empty::Refused
        }
        _ => Empty::Allowed,
    }
}

/// Combines the target with the tool in place and returns the operation record.
///
/// A cut leaves, where the tool records a thread on a cylinder, the thread that mates with it:
/// over the thread's band the tool cuts at the mating thread's [blank
/// diameter](golf_threads::Spec::blank_diameter), and the faces it cuts there record the mating
/// thread. The report lists those threads in `made_threads`.
///
/// # Errors
///
/// [`OpError::Operation`] when `tool` is not a committed version. [`OpError::Unsupported`] when an
/// operand holds sheets, wires, points or mesh faces, or the operands meet in a way not handled
/// yet. [`OpError::EmptyResult`] when a fuse of parts with faces has none. [`OpError::Opened`] when
/// the result would leave a body open. [`OpError::NotPositive`], or [`OpError::Context`] holding
/// the issue, when the result fails its other checks. Other errors when a record of an operand
/// cannot be read or the result cannot be built.
pub fn boolean(target: &mut Part, tool: &Part, op: BooleanOp) -> Result<OperationRecord, OpError> {
    boolean_with(target, tool, op, Mapping::new())
}

/// Uses `mapping` for already established relationships between the operands.
///
/// # Errors
///
/// [`OpError::Operation`] when `tool` is not a committed version. [`OpError::Unsupported`] when an
/// operand holds sheets, wires, points or mesh faces, or the operands meet in a way not handled
/// yet. [`OpError::EmptyResult`] when a fuse of parts with faces has none. [`OpError::Opened`] when
/// the result would leave a body open. [`OpError::NotPositive`], or [`OpError::Context`] holding
/// the issue, when the result fails its other checks. Other errors when a record of an operand
/// cannot be read or the result cannot be built.
pub fn boolean_with(
    target: &mut Part,
    tool: &Part,
    op: BooleanOp,
    mapping: Mapping,
) -> Result<OperationRecord, OpError> {
    edit_boolean(target, tool, op, mapping, ToolThreads::Mate)
}

/// [`boolean`] as a query or another operation's step needs it: a cut leaves no mating threads.
pub(crate) fn plain_boolean(
    target: &mut Part,
    tool: &Part,
    op: BooleanOp,
) -> Result<OperationRecord, OpError> {
    edit_boolean(target, tool, op, Mapping::new(), ToolThreads::Plain)
}

fn edit_boolean(
    target: &mut Part,
    tool: &Part,
    op: BooleanOp,
    mapping: Mapping,
    threads: ToolThreads,
) -> Result<OperationRecord, OpError> {
    tool.check_committed_source()?;
    target.edit_with_report(|operation| {
        let before = if operation.part()?.annotated() || tool.annotated() {
            Some(crate::read_snapshot(operation)?)
        } else {
            None
        };
        apply_boolean(operation, tool, op, mapping, None, threads)?;
        match before {
            Some(before) => crate::threads::settle(operation, &[&before, tool]),
            None => crate::threads::settle(operation, &[]),
        }
    })
}

pub(crate) fn apply_boolean(
    operation: &mut Operation,
    tool: &Part,
    op: BooleanOp,
    mapping: Mapping,
    sources: Option<&Copied>,
    threads: ToolThreads,
) -> Result<(), OpError> {
    operation.step(|operation| {
        if let Some(copied) = sources {
            let mut inputs = Vec::new();
            for (key, _) in tool.bodies() {
                if let Some(origins) = copied.get(&Entity::Body(key)) {
                    inputs.extend(origins.iter().filter_map(|source| {
                        let id = source.identity();
                        match id.key {
                            Entity::Body(key) => Some((id.part, key)),
                            _ => None,
                        }
                    }));
                } else {
                    inputs.push((tool.key(), key));
                }
            }
            operation.register_body_operands(inputs);
        } else {
            operation.register_body_operands(tool.bodies().map(|(key, _)| (tool.key(), key)));
        }
        build_boolean(operation, tool, op, mapping, sources, &[tool], threads)
    })
}

fn build_boolean(
    operation: &mut Operation,
    tool: &Part,
    op: BooleanOp,
    mapping: Mapping,
    sources: Option<&Copied>,
    prior_inputs: &[&Part],
    threads: ToolThreads,
) -> Result<(), OpError> {
    if op == BooleanOp::Cut && threads == ToolThreads::Mate && tool.threads().next().is_some() {
        let (mated, origins) = mating::mated_tool(tool, sources)?;
        return build_boolean(
            operation,
            &mated,
            op,
            Mapping::new(),
            Some(&origins),
            prior_inputs,
            ToolThreads::Plain,
        );
    }
    for part in [operation.part()?, tool] {
        if !solids_only(part)? {
            return Err(OpError::Unsupported(
                "Boolean operations on a sheet, wire or point",
            ));
        }
    }
    let target = operation.part()?;
    let groups = contact_groups(target, tool, op)?;
    let separate = groups.iter().all(|[targets, tools]| {
        if op == BooleanOp::Fuse {
            tools.is_empty() || (targets.is_empty() && tools.len() == 1)
        } else {
            targets.is_empty() || tools.is_empty()
        }
    });
    if separate {
        return apply_separated(operation, tool, op, sources);
    }
    if groups.len() == 1 {
        return build_component(operation, tool, op, mapping, sources, prior_inputs);
    }
    for [targets, tools] in groups {
        if tools.is_empty() && op != BooleanOp::Common {
            for key in targets {
                let source = operation.part()?.source(Entity::Body(key))?;
                operation.record_body_sources(key, &[source], &[])?;
            }
            continue;
        }
        if targets.is_empty() && op != BooleanOp::Fuse {
            continue;
        }
        let (subset, changes) = tool.fork_bodies(&tools)?;
        let origins = snap::sources(tool, &changes, sources)?;
        operation.with_bodies(&targets, |operation| {
            if tools.is_empty() && op == BooleanOp::Common {
                return crate::solids::retain_shells(operation, &[]);
            }
            if targets.is_empty() && tools.len() == 1 {
                return apply_separated(operation, &subset, op, Some(&origins));
            }
            let mapped = mapping.for_parts([operation.part()?, &subset]);
            build_component(operation, &subset, op, mapped, Some(&origins), prior_inputs)
        })?;
    }
    Ok(())
}

fn has_body_candidates(part: &Part) -> Result<bool, OpError> {
    if part.bodies().nth(1).is_none() {
        return Ok(false);
    }
    let mut boxes = Vec::new();
    for (_, body) in part.bodies() {
        let bounds = body_enclosure(part, body)?;
        if boxes
            .iter()
            .any(|&other| bounds.zip(other).is_none_or(|(a, b)| a.overlaps(&b)))
        {
            return Ok(true);
        }
        boxes.push(bounds);
    }
    Ok(false)
}

/// Unite an operand's overlapping bodies, keeping the original sources of its boundary.
fn union_of_bodies(tool: &Part, sources: Option<&Copied>) -> Result<(Part, Copied), OpError> {
    let keys = tool.bodies().map(|(key, _)| key).collect::<Vec<_>>();
    let (first, changes) = tool.fork_bodies(&keys[..1])?;
    let first_key = first.key();
    let first_sources = snap::sources(tool, &changes, sources)?;
    let mut united = Operation::new(first)?;
    for &key in &keys[1..] {
        let (body, changes) = tool.fork_bodies(&[key])?;
        let origins = snap::sources(tool, &changes, None)?;
        build_boolean(
            &mut united,
            &body,
            BooleanOp::Fuse,
            Mapping::new(),
            Some(&origins),
            &[],
            ToolThreads::Plain,
        )?;
    }
    let (union, report) = united.commit_report()?;
    let mut origins = Copied::new();
    for (entity, original) in &first_sources {
        if let Some(result) = report.revisions.entity(*entity)? {
            origins
                .entry(result)
                .or_default()
                .extend(original.iter().cloned());
        }
    }
    for (result, source) in report.sources {
        if source.part == first_key {
            origins.entry(result).or_default().extend(
                first_sources
                    .get(&source.key)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
        } else if source.part == tool.key() {
            let row = origins.entry(result).or_default();
            if let Some(original) = sources.and_then(|map| map.get(&source.key)) {
                row.extend(original.iter().cloned());
            } else {
                row.push(tool.source(source.key)?);
            }
        }
    }
    for (body, row) in report.body_sources {
        let mut inputs = Vec::new();
        for (part, key) in row.targets.into_iter().chain(row.tools) {
            let entity = Entity::Body(key);
            if part == first_key {
                inputs.extend(first_sources.get(&entity).into_iter().flatten().cloned());
            } else if part == tool.key() {
                if let Some(original) = sources.and_then(|map| map.get(&entity)) {
                    inputs.extend(original.iter().cloned());
                } else {
                    inputs.push(tool.source(entity)?);
                }
            }
        }
        inputs.sort_by_key(SourceEntity::identity);
        inputs.dedup_by_key(|source| source.identity());
        origins.insert(Entity::Body(body), inputs);
    }
    Ok((union, origins))
}

fn build_component(
    operation: &mut Operation,
    tool: &Part,
    op: BooleanOp,
    mut mapping: Mapping,
    sources: Option<&Copied>,
    prior_inputs: &[&Part],
) -> Result<(), OpError> {
    let target = operation.part()?;
    if op != BooleanOp::Fuse && target.bodies().nth(1).is_some() {
        let keys: Vec<_> = target.bodies().map(|(key, _)| key).collect();
        for key in keys {
            operation.with_bodies(&[key], |edit| {
                let mapped = mapping.for_parts([edit.part()?, tool]);
                build_component(edit, tool, op, mapped, sources, prior_inputs)
            })?;
        }
        return Ok(());
    }
    if has_body_candidates(target)? {
        let (copy, originals) = combined_in_frames(
            &[(target, golf_core::geometry::Isometry::<3>::IDENTITY)],
            target.colour(),
            None,
        )?;
        let (union, origins) = union_of_bodies(&copy, Some(&originals))?;
        if union.bodies().count() < copy.bodies().count() {
            for (key, _) in union.bodies() {
                let inputs = &origins[&Entity::Body(key)];
                if inputs.len() > 1 {
                    let subset = union.fork_bodies(&[key])?.0;
                    install_joined_target(operation, &subset, &origins, inputs)?;
                    mapping = Mapping::new();
                }
            }
        }
    }
    if has_body_candidates(tool)? {
        let (union, origins) = union_of_bodies(tool, sources)?;
        if union.bodies().count() < tool.bodies().count() {
            return build_in_frame(
                operation,
                &union,
                op,
                Mapping::new(),
                Some(&origins),
                prior_inputs,
            );
        }
    }
    build_in_frame(operation, tool, op, mapping, sources, prior_inputs)
}

/// Give the first input body the joined shells and retire the remaining inputs.
fn install_joined_target(
    operation: &mut Operation,
    union: &Part,
    origins: &Copied,
    inputs: &[SourceEntity],
) -> Result<(), OpError> {
    let keys = inputs
        .iter()
        .filter_map(|source| match source.identity().key {
            Entity::Body(key) => Some(key),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [first, rest @ ..] = keys.as_slice() else {
        return Err(OpError::Invalid("joined body without a target"));
    };
    let added = append_operand(operation, union, Some(origins))?;
    let [new] = added.as_slice() else {
        return Err(OpError::Invalid("joined target must have one body"));
    };
    let part = operation.part()?;
    let joined = part.body(*new)?.clone();
    let mut gone = Vec::new();
    for &key in &keys {
        for shell in part.body(key)?.shells() {
            gone.push((
                shell,
                part.shell_record(shell)?.face_keys().collect::<Vec<_>>(),
            ));
        }
    }
    let mut batch = operation.batch()?;
    let owner = batch.body(*first)?;
    let bounding = batch.shell(joined.bounding)?;
    let voids = joined
        .voids
        .iter()
        .map(|&shell| batch.shell(shell))
        .collect::<Result<_, _>>()?;
    batch.set_body_shells(owner, bounding, voids)?;
    batch.set_body_placement(owner, joined.placement)?;
    for &key in rest.iter().chain([new]) {
        let old = batch.body(key)?;
        batch.remove_body(old)?;
    }
    for (shell, faces) in gone {
        let old = batch.shell(shell)?;
        batch.remove_shell(old)?;
        for face in faces {
            let old = batch.face(face)?;
            batch.remove_face(old)?;
        }
    }
    for source in inputs {
        batch.add_continuation(BatchEntity::Body(owner), source.clone())?;
    }
    let installed = batch.materialize()?;
    operation.record_body_sources(installed.body(owner)?, inputs, &[])?;
    operation.remove_unused()?;
    Ok(())
}

fn build_in_frame(
    operation: &mut Operation,
    tool: &Part,
    op: BooleanOp,
    mapping: Mapping,
    sources: Option<&Copied>,
    prior_inputs: &[&Part],
) -> Result<(), OpError> {
    let target = operation.part()?;
    let identity = golf_core::geometry::BodyPlacement::identity();
    let frame = target
        .bodies()
        .chain(tool.bodies())
        .next()
        .map_or(identity, |(_, b)| b.placement);
    let same_frame = target.bodies().all(|(_, body)| body.placement == frame);
    let built = if same_frame && tool.bodies().all(|(_, body)| body.placement == frame) {
        build_local_boolean(
            operation,
            tool,
            op,
            mapping,
            sources,
            prior_inputs,
            LocalAction::Build(frame),
        )?
    } else {
        let (mut local_tool, mut revisions) = tool.fork()?;
        let (_, changes) = local_tool.edit(|op| op.express_in_frame(frame))?;
        revisions.then(&changes)?;
        let originals = snap::sources(tool, &revisions, sources)?;
        let mapping = if same_frame {
            mapping.revised([&golf_core::part::ChangeMap::identity(target), &revisions])?
        } else {
            let changes = operation.express_in_frame(frame)?;
            mapping.revised([changes.changes(), &revisions])?
        };
        build_local_boolean(
            operation,
            &local_tool,
            op,
            mapping,
            Some(&originals),
            prior_inputs,
            LocalAction::Build(frame),
        )?
    };
    if !built {
        return apply_separated(operation, tool, op, sources);
    }
    Ok(())
}

/// Places at `frame` each owner of the operation's part that `chosen` takes and that is placed at
/// the identity, as those a build in `frame`'s coordinates makes are.
pub(crate) fn place_new_owners(
    operation: &mut Operation,
    frame: golf_core::geometry::BodyPlacement,
    chosen: impl Fn(golf_core::part::Owner) -> bool,
) -> Result<(), OpError> {
    let identity = golf_core::geometry::BodyPlacement::identity();
    if frame == identity {
        return Ok(());
    }
    let part = operation.part()?;
    let moved = part
        .owners()
        .filter(|&owner| chosen(owner))
        .map(|owner| Ok((owner, part.owner_placement(owner)?)))
        .filter_map(|found| match found {
            Ok((owner, placement)) => (placement == identity).then_some(Ok(owner)),
            Err(error) => Some(Err(error)),
        })
        .collect::<Result<Vec<_>, golf_core::part::OperationError>>()?;
    if !moved.is_empty() {
        let mut batch = operation.batch()?;
        for key in moved {
            let owner = batch.owner(key)?;
            batch.set_owner_placement(owner, frame)?;
        }
        batch.materialize()?;
    }
    Ok(())
}

/// Whether any face of `part` is on a mesh.
pub(crate) fn has_mesh_faces(part: &Part) -> bool {
    part.faces().any(|(_, f)| {
        matches!(
            *f.surface_local().as_geometry(),
            golf_core::geometry::Surface::Mesh(_)
        )
    })
}

/// A missing face enclosure keeps the pair in the geometric test.
fn body_enclosure(
    part: &Part,
    body: &golf_core::part::Body,
) -> Result<Option<golf_bvh::Aabb<golf_spaces::Vector3>>, OpError> {
    let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
    let mut bounds = None;
    let mut tolerance = golf_core::part::BASE_TOLERANCE;
    for shell in body.shells() {
        let shell = part.shell_record(shell)?;
        let Some((b, largest)) = shell.face_enclosure(body.placement) else {
            return Ok(None);
        };
        bounds = Some(bounds.map_or(b, |previous| b.union(&previous)));
        tolerance = tolerance.max(largest);
    }
    Ok(bounds.map(|b| b.grown(tolerances.reach(Own::of(tolerance)))))
}

fn copy_body_for_contact(part: &Part, key: golf_core::part::BodyKey) -> Result<Part, OpError> {
    let mut operation = Operation::construction()?;
    let mut batch = operation.batch()?;
    copy_records(
        &mut batch,
        part,
        Some(key.into()),
        Placing::Rigid(golf_spaces::Rigid::IDENTITY),
        part.colour(),
        &mut Vec::new(),
        None,
    )?;
    batch.materialize()?;
    Ok(operation.commit()?.0)
}

/// Whether every body and sheet of `part` is placed at `frame`.
fn in_frame(part: &Part, frame: golf_core::geometry::BodyPlacement) -> Result<bool, OpError> {
    for owner in part.owners() {
        if part.owner_placement(owner)? != frame {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether every owner of `part` is a closed body: it holds no sheet or wireframe.
fn solids_only(part: &Part) -> Result<bool, OpError> {
    if part.sheets().next().is_some() || part.wireframes().next().is_some() {
        return Ok(false);
    }
    for (_, body) in part.bodies() {
        if !part.shell_record(body.bounding)?.closed_by_face_uses() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Groups candidate bodies. Compound fuses require actual contact.
fn contact_groups(
    a: &Part,
    b: &Part,
    op: BooleanOp,
) -> Result<Vec<[Vec<golf_core::part::BodyKey>; 2]>, OpError> {
    let mut boxes = Vec::new();
    for (side, part) in [a, b].into_iter().enumerate() {
        for (key, body) in part.bodies() {
            boxes.push((side, key, body_enclosure(part, body)?));
        }
    }
    let compound_target = a.bodies().nth(1).is_some();
    let compound_fuse = op == BooleanOp::Fuse && b.bodies().nth(1).is_some();
    let mut parents: Vec<_> = (0..boxes.len()).collect();
    for (i, (side, key, bounds)) in boxes.iter().enumerate() {
        for (j, (other_side, other_key, other)) in boxes[..i].iter().enumerate() {
            if *side == 0 && *other_side == 0 {
                continue;
            }
            if bounds.zip(*other).is_some_and(|(a, b)| !a.overlaps(&b)) {
                continue;
            }
            if (compound_target && *other_side == 0) || compound_fuse {
                let left = copy_body_for_contact([a, b][*other_side], *other_key)?;
                let frame = left
                    .bodies()
                    .next()
                    .ok_or(OpError::Invalid("missing target body"))?
                    .1
                    .placement;
                let mut right = copy_body_for_contact(b, *key)?;
                if right.bodies().any(|(_, body)| body.placement != frame) {
                    right.edit(|operation| operation.express_in_frame(frame))?;
                }
                let mut probe = Operation::new(left)?;
                if !build_local_boolean(
                    &mut probe,
                    &right,
                    op,
                    Mapping::new(),
                    None,
                    &[],
                    LocalAction::Probe,
                )? {
                    continue;
                }
            }
            crate::assemble::join(&mut parents, i, j);
        }
    }
    let mut groups = std::collections::BTreeMap::<_, [Vec<_>; 2]>::new();
    for (i, (side, key, _)) in boxes.into_iter().enumerate() {
        groups
            .entry(crate::assemble::root(&mut parents, i))
            .or_default()[side]
            .push(key);
    }
    Ok(groups.into_values().collect())
}

fn apply_separated(
    operation: &mut Operation,
    tool: &Part,
    op: BooleanOp,
    originals: Option<&Copied>,
) -> Result<(), OpError> {
    if op == BooleanOp::Common {
        return crate::solids::retain_shells(operation, &[]);
    }
    let part = operation.part()?;
    let target_sources = part
        .bodies()
        .map(|(key, _)| Ok((key, part.source(Entity::Body(key))?)))
        .collect::<Result<Vec<_>, OpError>>()?;
    for (key, source) in target_sources {
        operation.record_body_sources(key, &[source], &[])?;
    }
    if op == BooleanOp::Fuse {
        append_operand(operation, tool, originals)?;
    }
    Ok(())
}

fn append_operand(
    operation: &mut Operation,
    tool: &Part,
    originals: Option<&Copied>,
) -> Result<Vec<golf_core::part::BodyKey>, OpError> {
    append_operands(operation, &[(tool, originals)])
}

fn append_operands(
    operation: &mut Operation,
    tools: &[(&Part, Option<&Copied>)],
) -> Result<Vec<golf_core::part::BodyKey>, OpError> {
    let colour = operation.part()?.colour();
    let mut batch = operation.batch()?;
    let mut bodies = Vec::new();
    for &(tool, originals) in tools {
        let mut origins = Vec::new();
        copy_into(
            &mut batch,
            tool,
            Placing::Rigid(golf_spaces::Rigid::IDENTITY),
            colour,
            &mut origins,
            originals,
        )?;
        for (new, source) in origins {
            let inputs = originals
                .and_then(|map| map.get(&source.identity().key))
                .map_or_else(|| vec![source], Clone::clone);
            for input in &inputs {
                batch.add_source(new, input.clone())?;
            }
            if let BatchEntity::Body(body) = new {
                bodies.push((body, inputs));
            }
        }
    }
    let result = batch.materialize()?;
    let mut added = Vec::new();
    for (body, inputs) in bodies {
        let key = result.body(body)?;
        operation.record_body_sources(key, &[], &inputs)?;
        added.push(key);
    }
    Ok(added)
}

#[derive(Clone, Copy, PartialEq)]
enum LocalAction {
    Probe,
    Build(golf_core::geometry::BodyPlacement),
}

fn build_local_boolean(
    operation: &mut Operation,
    tool: &Part,
    op: BooleanOp,
    mapping: Mapping,
    sources: Option<&Copied>,
    prior_inputs: &[&Part],
    action: LocalAction,
) -> Result<bool, OpError> {
    // Each entity's own tolerance is added to these where it is compared.
    let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
    // Where the operands are copies of one shape, the second takes the first's geometry.
    let snapped = snap::snap(operation.part()?, tool, tolerances)?
        .map(|(part, changes)| Ok::<_, OpError>((snap::sources(tool, &changes, sources)?, part)))
        .transpose()?;
    let (tool, sources) = match &snapped {
        Some((map, part)) => (part, Some(map)),
        None => (tool, sources),
    };
    // Whole spheres with a pole on the other operand are turned to put their poles off it.
    let target_turns = poles::turns(operation.part()?, tool, tolerances)?;
    if !target_turns.is_empty() {
        if matches!(action, LocalAction::Build(_)) {
            // Turning a sphere replaces its face even when only the untrimmed supports touch.
            let mut probe = Operation::new(operation.part()?.fork()?.0)?;
            if !build_local_boolean(
                &mut probe,
                tool,
                op,
                mapping.clone(),
                sources,
                &[],
                LocalAction::Probe,
            )? {
                return Ok(false);
            }
        }
        poles::turn(operation, &target_turns)?;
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
    let operands = [operation.part()?, tool];
    let empty = empty_result(op, operands);
    if operands.into_iter().any(has_mesh_faces) {
        return Err(OpError::Unsupported("Booleans with mesh faces"));
    }
    let found = sections::sections(operands.map(|part| part.view()), tolerances, mapping)?;
    let (regions, loose) = all_regions(operands, &[0, 1], &found, tolerances)?;
    // A part of a section where the faces cross, left loose on one face it cuts and bounding
    // regions of another, would be an edge of only one face of the result.
    if loose_bounds(&regions, &loose, &found) {
        return Err(LOOSE_BOUNDS);
    }
    let sides = classify::classify(operands, &regions, &found, tolerances)?;
    let kept = regions
        .iter()
        .zip(&sides)
        .filter_map(|(region, &side)| {
            golf_sketch::keeps(op.combine(), region.face.0, side).map(|flip| {
                let on = matches!(side, Side::OnSame | Side::OnOpposite);
                (region, flip, on)
            })
        })
        .collect::<Vec<_>>();
    let groups = body_groups::Groups::new(operands, &regions, &sides, &found, sources)?;
    if groups
        .members
        .iter()
        .all(|[targets, tools]| targets.is_empty() || tools.is_empty())
    {
        return Ok(false);
    }
    let LocalAction::Build(frame) = action else {
        return Ok(true);
    };
    let model = crate::read_snapshot(operation)?;
    let origins = build::build(
        operation,
        [&model, tool],
        &kept,
        &groups,
        &found,
        tolerances,
        build::Assembly::Boolean(sources),
    )?;
    #[cfg(test)]
    BEFORE_BOOLEAN_VALIDATION.with_borrow_mut(|hook| {
        if let Some(hook) = hook.take() {
            hook(operation);
        }
    });
    let operands = [&*model, tool];
    // New bodies use the construction coordinates until they receive their placement.
    // Crossing validation compares their geometry with the placed input geometry.
    place_new_owners(operation, frame, |owner| {
        matches!(owner, golf_core::part::Owner::Body(_))
    })?;
    if prior_inputs.is_empty() {
        origins.validate(operation, empty, &operands)?;
        return Ok(true);
    }
    let inputs = operands
        .into_iter()
        .chain(prior_inputs.iter().copied())
        .collect::<Vec<_>>();
    origins.validate(operation, empty, &inputs)?;
    Ok(true)
}

#[cfg(test)]
type BeforeBooleanValidation = Box<dyn FnOnce(&mut Operation)>;

#[cfg(test)]
thread_local! {
    static BEFORE_BOOLEAN_VALIDATION: std::cell::RefCell<Option<BeforeBooleanValidation>> = Default::default();
}

const LOOSE_BOUNDS: OpError = OpError::Unsupported(
    "a section that ends inside one face it cuts and bounds regions of another",
);

/// The regions of every face of the operands `of` between the sections of `found`, and the parts
/// of sections left loose inside a face.
fn all_regions(
    operands: [&Part; 2],
    of: &[usize],
    found: &sections::Found,
    tolerances: Tolerances,
) -> Result<(Vec<arrange::Region>, Vec<arrange::LoosePart>), OpError> {
    let tolerance = tolerances.base();
    let mut regions = Vec::new();
    let mut loose = Vec::new();
    let mut narrow = Vec::new();
    for &operand in of {
        let part = operands[operand];
        for (f, _) in part.faces() {
            let face = FaceId(operand, f);
            // The face's own tolerance, or its edges', where larger than the operation's.
            let local = Own::of(tolerance).looser(found.owns.face(operand, f));
            // Its shortest coedge, or its width at its point inside, in its parameters.
            let size = part
                .face(f)
                .ok()
                .and_then(|q| q.domain().ok()?.parametric()?.domain.interior())
                .map_or(f64::INFINITY, |i| i.shortest_coedge.min(2. * i.clearance));
            let epsilon = tolerances.face_epsilon(local, size);
            regions.extend(arrange::regions(
                operands,
                face,
                found,
                epsilon,
                tolerances,
                arrange::LooseParts::Boolean(&mut loose),
                &mut narrow,
            )?);
        }
    }
    drop_across_narrow(operands, &mut regions, &narrow)?;
    Ok((regions, loose))
}

/// Leaves out the two regions across from each region in `narrow` whose faces fold back on each
/// other there, as either side of the edge along a cusp of a solid: with the narrow region, they
/// bound a part of it narrower than reach. Regions across from one whose faces carry on from each
/// other are kept.
fn drop_across_narrow(
    operands: [&Part; 2],
    regions: &mut Vec<arrange::Region>,
    narrow: &[arrange::Narrow],
) -> Result<(), OpError> {
    let across = |&(edge, from, to): &(OperandEdge, f64, f64)| {
        regions.iter().position(|region| {
            region.loops.iter().flatten().any(|p| {
                let (lo, hi) = (p.from.min(p.to), p.from.max(p.to));
                let near = Tolerances::same_parameter(hi - lo);
                matches!(p.kind, arrange::PieceKind::Edge(e) if e == edge)
                    && lo.max(from) + near < hi.min(to)
            })
        })
    };
    // `None` where the surface has no normal there.
    let normal = |i: usize, at| {
        let face = regions[i].face;
        Ok::<_, OpError>(
            operands[face.0]
                .face(face.1)?
                .surface_normal_at_local(at)
                .ok(),
        )
    };
    let mut dropped = HashSet::new();
    for n in narrow {
        let [Some(a), Some(b)] = n.sides.map(|side| across(&side)) else {
            continue;
        };
        if let (Some(p), Some(q)) = (normal(a, n.at)?, normal(b, n.at)?)
            && p.dot(q) < 0.
        {
            dropped.extend([a, b]);
        }
    }
    *regions = std::mem::take(regions)
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !dropped.contains(i))
        .map(|(_, region)| region)
        .collect();
    Ok(())
}

/// Whether a part of a section where the faces cross, left loose on one face it cuts, bounds
/// regions of another.
fn loose_bounds(
    regions: &[arrange::Region],
    loose: &[arrange::LoosePart],
    found: &sections::Found,
) -> bool {
    regions
        .iter()
        .flat_map(|r| r.loops.iter().flatten())
        .any(|p| {
            let arrange::PieceKind::Section(s) = p.kind else {
                return false;
            };
            !found.sections[s].touching && overlaps_loose(loose, s, (p.from, p.to))
        })
}

#[derive(Default)]
pub(crate) struct EdgeOrigins(
    HashMap<EdgeKey, [bool; 2]>,
    HashMap<FaceKey, body_groups::FaceOrigin>,
    /// Edges that faces either side of are not merged across.
    std::collections::HashSet<EdgeKey>,
    /// Each face made or kept for a region of a face of the first operand, and that face.
    pub(crate) HashMap<FaceKey, FaceKey>,
);

impl EdgeOrigins {
    pub(crate) fn add(&mut self, edge: EdgeKey, operands: [bool; 2]) {
        self.0
            .entry(edge)
            .or_default()
            .iter_mut()
            .zip(operands)
            .for_each(|(held, made)| *held |= made);
    }

    pub(crate) fn remap(
        &mut self,
        changes: &golf_core::part::ChangeMap,
        copies: impl IntoIterator<Item = (EdgeKey, EdgeKey)>,
    ) -> Result<(), OpError> {
        for (face, group) in std::mem::take(&mut self.1) {
            if let Some(new) = changes.face(face)? {
                self.1.insert(new, group);
            }
        }
        for (face, from) in std::mem::take(&mut self.3) {
            if let Some(new) = changes.face(face)? {
                self.3.insert(new, from);
            }
        }
        let previous = std::mem::take(&mut self.0);
        for (&old, &operands) in &previous {
            if let Some(edge) = changes.edge(old)? {
                self.add(edge, operands);
            }
        }
        let kept = std::mem::take(&mut self.2);
        for &old in &kept {
            if let Some(edge) = changes.edge(old)? {
                self.2.insert(edge);
            }
        }
        for (old, new) in copies {
            if let Some(&operands) = previous.get(&old) {
                self.add(new, operands);
            }
            if kept.contains(&old) {
                self.2.insert(new);
            }
        }
        Ok(())
    }

    fn along_both(&self, part: &Part) -> bool {
        /// The coedge uses of a closed manifold edge.
        const MANIFOLD_USES: usize = 2;
        let uses = part
            .faces()
            .flat_map(|(_, face)| {
                face.loops()
                    .iter()
                    .flatten()
                    .map(|coedge| coedge.edge_key())
            })
            .fold(HashMap::<EdgeKey, usize>::new(), |mut uses, edge| {
                *uses.entry(edge).or_default() += 1;
                uses
            });
        uses.into_iter()
            .any(|(edge, count)| count > MANIFOLD_USES && self.0.get(&edge) == Some(&[true; 2]))
    }

    fn validate(
        &self,
        operation: &mut Operation,
        empty: Empty,
        inputs: &[&Part],
    ) -> Result<(), OpError> {
        let unsupported = self.along_both(operation.part()?);
        crate::check::validate_from(operation, empty, Containment::Returned, inputs).map_err(
            |error| match unsupported {
                true => OpError::Unsupported("parts that touch along an edge of both"),
                false => error,
            },
        )
    }
}

/// Whether the part of section `s` over `range`, either way round, overlaps a part of it in
/// `loose` by more than rounding.
fn overlaps_loose(loose: &[arrange::LoosePart], s: usize, range: (f64, f64)) -> bool {
    let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
    let near = Tolerances::same_parameter(hi - lo);
    loose
        .iter()
        .any(|&(l, from, to)| l == s && lo.max(from) + near < hi.min(to))
}

/// Applies tools in order. A cut leaves the threads that mate with the tools', as [`boolean`]'s
/// does.
///
/// # Errors
///
/// [`OpError::Operation`] when a tool is neither a committed version nor a version made in this
/// operation. [`OpError::Unsupported`] when an operand holds sheets, wires, points or mesh faces,
/// or the operands meet in a way not handled yet. [`OpError::EmptyResult`] when a fuse of parts
/// with faces has none. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails its
/// other checks. Other errors when a record of an operand cannot be read or the result cannot be
/// built.
pub fn boolean_all(
    target: &mut Part,
    tools: &[&Part],
    op: BooleanOp,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_booleans(operation, tools, op))
}

/// The caller commits the operation after applying the tools. A cut leaves the threads that mate
/// with the tools', as [`boolean`]'s does.
///
/// # Errors
///
/// [`OpError::Operation`] when a tool is neither a committed version nor a version made in this
/// operation. [`OpError::Unsupported`] when an operand holds sheets, wires, points or mesh faces,
/// or the operands meet in a way not handled yet. [`OpError::EmptyResult`] when a fuse of parts
/// with faces has none. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails its
/// other checks. Other errors when a record of an operand cannot be read or the result cannot be
/// built.
pub fn apply_booleans(
    operation: &mut Operation,
    tools: &[&Part],
    op: BooleanOp,
) -> Result<(), OpError> {
    apply_booleans_with(operation, tools, op, ToolThreads::Mate)
}

fn apply_booleans_with(
    operation: &mut Operation,
    tools: &[&Part],
    op: BooleanOp,
    threads: ToolThreads,
) -> Result<(), OpError> {
    let marked = operation.part()?.annotated() || tools.iter().any(|t| t.annotated());
    let before = if marked && operation.report()?.input == operation.part()?.key() {
        Some(crate::read_snapshot(operation)?)
    } else {
        None
    };
    operation.step(|operation| {
        boolean_steps(operation, tools, op, threads)?;
        // Marks and threads are carried from the parts the operation started from.
        if let Some(before) = before {
            let sources = std::iter::once(&*before)
                .chain(tools.iter().copied())
                .collect::<Vec<_>>();
            crate::threads::settle(operation, &sources)?;
        }
        Ok(())
    })
}

fn boolean_steps(
    operation: &mut Operation,
    tools: &[&Part],
    op: BooleanOp,
    threads: ToolThreads,
) -> Result<(), OpError> {
    operation.step(|operation| {
        tools
            .iter()
            .try_for_each(|tool| operation.check_source_part(tool))?;
        operation.register_body_operands(
            tools
                .iter()
                .flat_map(|tool| tool.bodies().map(|(key, _)| (tool.key(), key))),
        );
        if let [tool] = tools {
            return build_boolean(operation, tool, op, Mapping::new(), None, &[], threads);
        }
        if op == BooleanOp::Fuse && tools.len() > 1 {
            let part = operation.part()?;
            let operands = std::iter::once(part)
                .chain(tools.iter().copied())
                .collect::<Vec<_>>();
            if tools.iter().all(|part| part.bodies().nth(1).is_none())
                && operands
                    .iter()
                    .all(|part| solids_only(part).is_ok_and(|solids| solids))
                && apart(&operands)?.len() == 1
            {
                let targets = part
                    .bodies()
                    .map(|(key, _)| Ok((key, part.source(Entity::Body(key))?)))
                    .collect::<Result<Vec<_>, OpError>>()?;
                for (key, source) in targets {
                    operation.record_body_sources(key, &[source], &[])?;
                }
                let operands = tools.iter().map(|&tool| (tool, None)).collect::<Vec<_>>();
                append_operands(operation, &operands)?;
                return Ok(());
            }
        }
        let groups = match op {
            BooleanOp::Common => (0..tools.len()).map(|i| vec![i]).collect(),
            BooleanOp::Fuse | BooleanOp::Cut => apart(tools)?,
        };
        if groups.is_empty() {
            return Ok(());
        }
        let initial = operation.snapshot()?;
        let inputs = std::iter::once(&*initial)
            .chain(tools.iter().copied())
            .collect::<Vec<_>>();
        for group in groups {
            match group.as_slice() {
                &[one] => build_boolean(
                    operation,
                    tools[one],
                    op,
                    Mapping::new(),
                    None,
                    &inputs,
                    threads,
                )?,
                many => {
                    let operands = many
                        .iter()
                        .map(|&i| (tools[i], golf_core::geometry::Isometry::<3>::IDENTITY))
                        .collect::<Vec<_>>();
                    let (tool, sources) =
                        combined_in_frames(&operands, operation.part()?.colour(), None)?;
                    build_boolean(
                        operation,
                        &tool,
                        op,
                        Mapping::new(),
                        Some(&sources),
                        &inputs,
                        threads,
                    )?;
                }
            }
        }
        Ok(())
    })
}

/// The tools' indices in groups, in order, each group's boxes apart from one another.
fn apart(tools: &[&Part]) -> Result<Vec<Vec<usize>>, OpError> {
    let mut boxes = Vec::new();
    for &tool in tools {
        tool.check_ownership()?;
        let mut enclosing = None;
        for (_, body) in tool.bodies() {
            let Some(b) = body_enclosure(tool, body)? else {
                enclosing = None;
                break;
            };
            enclosing = Some(enclosing.map_or(b, |previous| b.union(&previous)));
        }
        boxes.push(enclosing);
    }
    let meet = |i: usize, j: usize| {
        tools[i].bodies().next().is_some()
            && tools[j].bodies().next().is_some()
            && boxes[i].zip(boxes[j]).is_none_or(|(a, b)| a.overlaps(&b))
    };
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for i in 0..tools.len() {
        match groups.last_mut().filter(|g| g.iter().all(|&j| !meet(i, j))) {
            Some(g) => g.push(i),
            None => groups.push(vec![i]),
        }
    }
    Ok(groups)
}

/// The records of [`combined_in_frames`]' result, each with the records of the operands it was
/// copied from: a [`HashMap`] from [`Entity`] to [`SourceEntity`]s.
pub type Copied = HashMap<Entity, Vec<SourceEntity>>;

/// A new part that holds a copy of each operand, placed by its isometry, with no Boolean
/// between them: bodies that overlap stay separate.
///
/// The result has the colour `base_colour` and the name `name`. Each copied body keeps its own
/// colour, or else its operand's colour where that differs from `base_colour`.
///
/// # Errors
///
/// [`OpError::Geometry`] when a placement is not a rigid transform; other errors when a record
/// of an operand cannot be read or copied.
pub fn combined_in_frames(
    operands: &[(&Part, golf_core::geometry::Isometry<3>)],
    base_colour: Option<golf_core::part::Colour>,
    name: Option<&str>,
) -> Result<(Part, Copied), OpError> {
    let mut operation = Operation::construction()?;
    let mut batch = operation.batch()?;
    batch.set_colour(base_colour)?;
    if let Some(name) = name {
        batch.set_name(name.to_owned())?;
    }
    let mut origins = Vec::new();
    for &(part, placement) in operands {
        copy_into(
            &mut batch,
            part,
            Placing::Rigid(golf_spaces::Rigid::new(placement)?),
            base_colour,
            &mut origins,
            None,
        )?;
    }
    let result = batch.materialize()?;
    let mut origins =
        origins
            .into_iter()
            .try_fold(Copied::new(), |mut map, (reference, source)| {
                map.entry(result.resolve(reference)?)
                    .or_default()
                    .push(source);
                Ok::<_, OpError>(map)
            })?;
    origins.extend(
        (result.made_threads().iter())
            .map(|(key, sources)| (Entity::Thread(*key), sources.clone())),
    );
    Ok((operation.commit()?.0, origins))
}

/// How [`copy_into`] places its copy.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Placing {
    /// Moved rigidly.
    Rigid(golf_spaces::Rigid<golf_core::geometry::Isometry<3>>),
    /// Scaled about the origin by the factor, every length and parameter with it.
    Scaled(f64),
}

impl Placing {
    fn point(self, p: golf_spaces::Point3) -> golf_spaces::Point3 {
        match self {
            Placing::Rigid(isometry) => isometry * p,
            Placing::Scaled(by) => p * by,
        }
    }

    fn placement(
        self,
        p: golf_spaces::Rigid<golf_core::geometry::Isometry<3>>,
    ) -> Result<golf_spaces::Rigid<golf_core::geometry::Isometry<3>>, golf_spaces::PlacementError>
    {
        match self {
            Placing::Rigid(isometry) => isometry.compose(p),
            Placing::Scaled(by) => golf_spaces::Rigid::new(golf_spaces::Isometry3::from_parts(
                p.translation() * by,
                p.rotation(),
            )),
        }
    }

    fn length(self, x: f64) -> f64 {
        match self {
            Placing::Rigid(_) => x,
            Placing::Scaled(by) => x * by,
        }
    }

    fn range(self, (from, to): (Umm, Umm)) -> (Umm, Umm) {
        (Umm(self.length(from.0)), Umm(self.length(to.0)))
    }

    fn surface(
        self,
        shape: &Arc<golf_core::geometry::Surface>,
    ) -> Result<Arc<golf_core::geometry::Surface>, OpError> {
        match self {
            Placing::Rigid(_) => Ok(shape.clone()),
            Placing::Scaled(by) => Ok(Arc::new(shape.sized(by).map_err(unscalable)?)),
        }
    }

    fn curve(
        self,
        shape: &Arc<golf_core::geometry::Curve>,
    ) -> Result<Arc<golf_core::geometry::Curve>, OpError> {
        match self {
            Placing::Rigid(_) => Ok(shape.clone()),
            Placing::Scaled(by) => Ok(Arc::new(shape.sized(by).map_err(unscalable)?)),
        }
    }

    fn pcurve(
        self,
        pcurve: &Arc<golf_core::geometry::Pcurve>,
    ) -> Result<Arc<golf_core::geometry::Pcurve>, OpError> {
        match self {
            Placing::Rigid(_) => Ok(pcurve.clone()),
            Placing::Scaled(by) => Ok(Arc::new(pcurve.sized(by).map_err(unscalable)?)),
        }
    }
}

/// A surface or curve that cannot be scaled as unsupported.
fn unscalable(error: golf_core::geometry::GeometryError) -> OpError {
    match error {
        golf_core::geometry::GeometryError::UnsupportedSurface
        | golf_core::geometry::GeometryError::UnsupportedCurve => {
            OpError::Unsupported("scaling a surface or curve of this kind")
        }
        other => other.into(),
    }
}

/// Copies a whole part with its explicit colours and body defaults. Each copied thread comes from
/// the sources `originals` gives its thread, or else from that thread.
pub(crate) fn copy_into(
    batch: &mut golf_core::part::Batch<'_>,
    part: &Part,
    placing: Placing,
    base_colour: Option<golf_core::part::Colour>,
    origins: &mut Vec<(BatchEntity, SourceEntity)>,
    originals: Option<&Copied>,
) -> Result<(), OpError> {
    copy_records(batch, part, None, placing, base_colour, origins, originals)
}

pub(crate) fn copy_records(
    batch: &mut golf_core::part::Batch<'_>,
    part: &Part,
    body: Option<golf_core::part::Owner>,
    placing: Placing,
    base_colour: Option<golf_core::part::Colour>,
    origins: &mut Vec<(BatchEntity, SourceEntity)>,
    originals: Option<&Copied>,
) -> Result<(), OpError> {
    let golf_core::part::Supports {
        curves: curve_keys,
        surfaces: surface_keys,
    } = match body {
        Some(key) => part.supports(&part.owner_members(key)?)?,
        None => golf_core::part::Supports {
            curves: part.curves().map(|(key, _)| key).collect(),
            surfaces: part.surfaces().map(|(key, _)| key).collect(),
        },
    };
    let mut surfaces = HashMap::new();
    for key in surface_keys {
        let shape = part.surface_handle(key)?;
        let made = batch.add_surface(placing.surface(&shape.pointer)?)?;
        origins.push((
            BatchEntity::Surface(made),
            part.source(Entity::Surface(key))?,
        ));
        surfaces.insert(key, made);
    }
    let mut curves = HashMap::new();
    for key in curve_keys {
        let rec = part.curve(key)?;
        let made = match rec {
            golf_core::geometry::StoredCurve::Free(shape) => {
                batch.add_free_curve(placing.curve(shape)?)?
            }
            golf_core::geometry::StoredCurve::OnSurface {
                surface,
                pcurve,
                depth,
                ..
            } => batch.add_surface_curve_at_depth(
                surfaces[&surface.key],
                placing.pcurve(pcurve)?,
                *depth,
            )?,
        };
        origins.push((BatchEntity::Curve(made), part.source(Entity::Curve(key))?));
        curves.insert(key, made);
    }
    let copying = Copying {
        surfaces,
        curves,
        originals,
    };
    if body.is_none() && part.owners().nth(1).is_some() {
        for key in part.owners() {
            copy_body(
                batch,
                part,
                Some(key),
                placing,
                base_colour,
                origins,
                &copying,
            )?;
        }
        return Ok(());
    }
    copy_body(batch, part, body, placing, base_colour, origins, &copying)
}

/// The supports a copy has made, and the sources it gives the threads it copies.
struct Copying<'a> {
    surfaces: HashMap<
        golf_core::geometry::SurfaceKey,
        golf_core::part::BatchRef<golf_core::geometry::Surface>,
    >,
    curves: HashMap<
        golf_core::geometry::CurveKey,
        golf_core::part::BatchRef<golf_core::geometry::StoredCurve>,
    >,
    /// The sources of the copied part's threads, where a thread has others than its own.
    originals: Option<&'a Copied>,
}

fn copy_body(
    batch: &mut golf_core::part::Batch<'_>,
    part: &Part,
    body: Option<golf_core::part::Owner>,
    placing: Placing,
    base_colour: Option<golf_core::part::Colour>,
    origins: &mut Vec<(BatchEntity, SourceEntity)>,
    copying: &Copying,
) -> Result<(), OpError> {
    let owner = body.or_else(|| part.owners().next());
    // A thread's sizes are fixed, so a scaled copy leaves its threads out.
    let motion = match placing {
        Placing::Rigid(motion) => Some(motion),
        Placing::Scaled(_) => None,
    };
    let placement = owner
        .map(|key| part.owner_placement(key))
        .transpose()?
        .unwrap_or_else(golf_core::geometry::BodyPlacement::identity);
    let (frame, placing, offset) = match placing {
        Placing::Rigid(motion) => (
            golf_core::geometry::BodyPlacement::from_rigid(motion.compose(placement.rigid())?),
            Placing::Rigid(golf_spaces::Rigid::IDENTITY),
            golf_spaces::Vector3::ZERO,
        ),
        // Scaling about the part origin adds R⁻¹ (s - 1)t in body coordinates.
        Placing::Scaled(scale) => (
            placement,
            placing,
            placement.rotation().conjugate() * ((scale - 1.) * placement.rigid().translation()),
        ),
    };
    let frame = owner.map(|_| batch.reserve_body(frame)).transpose()?;
    let local_placement = |pose| placing.placement(pose)?.translated(offset);
    let used = body
        .map(|body| part.owner_members(body))
        .transpose()?
        .unwrap_or_default();
    let mut vertices = HashMap::new();
    let keys = match body {
        Some(_) => used.vertices.iter().copied().collect::<Vec<_>>(),
        None => part.vertices().map(|(key, _)| key).collect(),
    };
    for key in keys {
        let rec = part.vertex(key)?;
        let tolerance = placing.length(rec.tolerance());
        let made = batch.add_vertex(placing.point(rec.point_local()) + offset, tolerance)?;
        batch.set_vertex_tolerance(made, tolerance, rec.tolerance_is_maximum())?;
        origins.push((BatchEntity::Vertex(made), part.source(Entity::Vertex(key))?));
        vertices.insert(key, made);
    }
    let mut edges = HashMap::new();
    let keys = match body {
        Some(_) => used.edges.iter().copied().collect::<Vec<_>>(),
        None => part.edges().map(|(key, _)| key).collect(),
    };
    for key in keys {
        let rec = part.edge_record(key)?;
        let tolerance = placing.length(rec.tolerance());
        let made = batch.add_edge(
            copying.curves[&rec.curve_key()],
            local_placement(rec.placement_local)?,
            placing.range(rec.range()),
            rec.ends().map(|v| vertices[&v]),
            tolerance,
        )?;
        batch.set_edge_tolerance(made, tolerance, rec.tolerance_is_maximum())?;
        origins.push((BatchEntity::Edge(made), part.source(Entity::Edge(key))?));
        edges.insert(key, made);
    }
    let mut faces = HashMap::new();
    let keys = match body {
        Some(_) => used.faces.iter().copied().collect::<Vec<_>>(),
        None => part.faces().map(|(key, _)| key).collect(),
    };
    for key in keys {
        let rec = part.face_record(key)?;
        let loops = rec
            .loops()
            .iter()
            .map(|row| {
                row.iter()
                    .map(|c| {
                        let copy = c.for_edge(edges[&c.edge_key()]);
                        match placing {
                            Placing::Rigid(_) => Ok(copy),
                            Placing::Scaled(_) => {
                                let pcurve =
                                    c.pcurve.as_ref().map(|p| placing.pcurve(p)).transpose()?;
                                Ok(copy.with_pcurve(pcurve))
                            }
                        }
                    })
                    .collect::<Result<_, OpError>>()
            })
            .collect::<Result<_, OpError>>()?;
        let tolerance = placing.length(rec.tolerance());
        let made = batch.add_face(
            copying.surfaces[&rec.surface_key()],
            local_placement(rec.placement_local)?,
            rec.same_sense(),
            loops,
            tolerance,
        )?;
        batch.set_face_tolerance(made, tolerance, rec.tolerance_is_maximum())?;
        batch.set_face_colour(made, part.own_face_colour(key))?;
        let marks = part
            .face_marks(key)
            .map(|(old, mark)| {
                let sized = match placing {
                    Placing::Rigid(_) => mark.clone(),
                    Placing::Scaled(by) => {
                        let (from, to) = mark.range();
                        let mut sized = mark.with_pcurve(
                            (*placing.pcurve(mark.pcurve())?).clone(),
                            (Umm(from.0 * by), Umm(to.0 * by)),
                        )?;
                        sized.tolerance = placing.length(mark.tolerance);
                        sized
                    }
                };
                Ok(golf_core::part::MarkInput::Made(
                    sized,
                    vec![part.source(Entity::Mark(old))?],
                ))
            })
            .collect::<Result<Vec<_>, OpError>>()?;
        if !marks.is_empty() {
            batch.set_face_marks(made, marks)?;
        }
        origins.push((BatchEntity::Face(made), part.source(Entity::Face(key))?));
        faces.insert(key, made);
    }
    if let Some(motion) = motion {
        for (key, thread) in part.threads() {
            let on = (thread.faces.iter())
                .filter_map(|face| faces.get(face).copied())
                .collect::<Vec<_>>();
            if !on.is_empty() {
                let sources =
                    match (copying.originals).and_then(|map| map.get(&Entity::Thread(key))) {
                        Some(sources) => sources.clone(),
                        None => vec![part.source(Entity::Thread(key))?],
                    };
                batch.add_thread(thread.moved(motion)?, &on, sources)?;
            }
        }
    }
    for (key, note) in part.face_notes() {
        let on = (note.faces.iter())
            .filter_map(|face| faces.get(face).copied())
            .collect::<Vec<_>>();
        if !on.is_empty() {
            let source = part.source(Entity::FaceNote(key))?;
            batch.add_face_note(note.clone(), &on, vec![source])?;
        }
    }
    let mut shells = HashMap::new();
    let keys = match body {
        Some(_) => used.shells.iter().copied().collect::<Vec<_>>(),
        None => part.shells().map(|(key, _)| key).collect(),
    };
    for key in keys {
        let rec = part.shell_record(key)?;
        let contents = match rec.contents() {
            golf_core::part::ShellContents::Faces(members) => {
                golf_core::part::ShellContents::Faces(
                    members.iter().map(|f| faces[&f.key]).collect(),
                )
            }
            golf_core::part::ShellContents::Wire(members) => golf_core::part::ShellContents::Wire(
                members.iter().map(|e| edges[&e.key]).collect(),
            ),
            golf_core::part::ShellContents::Point(vertex) => {
                golf_core::part::ShellContents::Point(vertices[&vertex.key])
            }
        };
        let made = batch.add_shell_contents(contents)?;
        origins.push((BatchEntity::Shell(made), part.source(Entity::Shell(key))?));
        shells.insert(key, made);
    }
    if let Some(key) = owner {
        let frame = frame.ok_or(golf_core::part::OperationError::ForeignFrame)?;
        let part_colour = part.colour().filter(|colour| Some(*colour) != base_colour);
        let made: golf_core::part::BatchOwner = match key {
            golf_core::part::Owner::Body(key) => {
                let rec = part.body(key)?;
                batch
                    .finish_body(
                        frame,
                        shells[&rec.bounding],
                        rec.voids.iter().map(|key| shells[key]).collect(),
                        rec.colour.or(part_colour),
                    )?
                    .into()
            }
            golf_core::part::Owner::Sheet(key) => {
                let rec = part.sheet(key)?;
                batch
                    .finish_sheet(frame, shells[&rec.shell], rec.colour.or(part_colour))?
                    .into()
            }
            golf_core::part::Owner::Wireframe(key) => {
                let rec = part.wireframe(key)?;
                batch
                    .finish_wireframe(frame, shells[&rec.shell], rec.colour.or(part_colour))?
                    .into()
            }
        };
        origins.push((made.into(), part.source(key.into())?));
    }
    Ok(())
}

/// Adds a copy of each of `others` to the operation's part as solids of their own, beside its
/// own and not combined with them, each entity with its source.
///
/// # Errors
///
/// [`OpError::Opened`] when a copy would leave a body open. [`OpError::NotPositive`], or
/// [`OpError::Context`] holding the issue, when the result fails its other checks, such as where
/// solids overlap. Other errors when a record of a part cannot be read or copied.
pub fn apply_gather(operation: &mut Operation, others: &[&Part]) -> Result<(), OpError> {
    gather(operation, others, Containment::Refused)
}

pub(crate) fn gather(
    operation: &mut Operation,
    others: &[&Part],
    containment: Containment,
) -> Result<(), OpError> {
    operation.step(|operation| {
        let base_colour = operation.part()?.colour();
        let mut batch = operation.batch()?;
        let mut origins = Vec::new();
        for &part in others {
            copy_into(
                &mut batch,
                part,
                Placing::Rigid(golf_spaces::Rigid::IDENTITY),
                base_colour,
                &mut origins,
                None,
            )?;
        }
        for (entity, source) in origins {
            batch.add_source(entity, source)?;
        }
        batch.materialize()?;
        crate::check::validate_from(operation, Empty::Allowed, containment, &[])
    })
}

/// Original sources grouped by operand position: target first, tool second.
pub type QuerySources = [Vec<(Entity, golf_core::part::EntityIdentity)>; 2];

/// Computes a Boolean without editing inputs or copying memo values.
/// The callback receives the result, its report, and original sources grouped by operand position.
/// A cut is of the space `b` holds: where `b` records a thread, it does not cut the mating one.
///
/// # Errors
///
/// [`OpError::Operation`] when `a` or `b` is not a committed version. [`OpError::Geometry`] when a
/// frame is not a rigid transform. [`OpError::Unsupported`] when an operand holds sheets, wires,
/// points or mesh faces, or the operands meet in a way not handled yet. [`OpError::EmptyResult`]
/// when a fuse of parts with faces has none. [`OpError::Opened`] when the result would leave a body
/// open. [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails
/// its other checks. Other errors when a record of an operand cannot be read or the result cannot
/// be built.
pub fn query_boolean<T>(
    a: &Part,
    a_frame: golf_core::geometry::Isometry<3>,
    b: &Part,
    b_frame: golf_core::geometry::Isometry<3>,
    op: BooleanOp,
    query: impl FnOnce(&Arc<Part>, &OperationRecord, &QuerySources) -> T,
) -> Result<T, OpError> {
    let (result, report, operands) = boolean_in_frames(a, a_frame, b, b_frame, op)?;
    Ok(query(&Arc::new(result), &report, &operands))
}

/// Returns the Boolean result in the supplied frames with its completed cache and operand sources.
/// A cut is of the space `b` holds, for queries and comparisons: where `b` records a thread, it
/// does not cut the mating one, as [`named_boolean_in_frames`] does.
///
/// # Errors
///
/// [`OpError::Operation`] when `a` or `b` is not a committed version. [`OpError::Geometry`] when a
/// frame is not a rigid transform. [`OpError::Unsupported`] when an operand holds sheets, wires,
/// points or mesh faces, or the operands meet in a way not handled yet. [`OpError::EmptyResult`]
/// when a fuse of parts with faces has none. [`OpError::Opened`] when the result would leave a body
/// open. [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails
/// its other checks. Other errors when a record of an operand cannot be read or the result cannot
/// be built.
pub fn boolean_in_frames(
    a: &Part,
    a_frame: golf_core::geometry::Isometry<3>,
    b: &Part,
    b_frame: golf_core::geometry::Isometry<3>,
    op: BooleanOp,
) -> Result<(Part, OperationRecord, QuerySources), OpError> {
    in_frames(a, a_frame, b, b_frame, op, None, ToolThreads::Plain)
}

/// Gives the result the supplied name in the same operation as its geometry. A cut, as an edit,
/// leaves the threads that mate with those `b` records, as [`boolean`] does.
///
/// # Errors
///
/// [`OpError::Operation`] when `a` or `b` is not a committed version. [`OpError::Geometry`] when a
/// frame is not a rigid transform. [`OpError::Unsupported`] when an operand holds sheets, wires,
/// points or mesh faces, or the operands meet in a way not handled yet. [`OpError::EmptyResult`]
/// when a fuse of parts with faces has none. [`OpError::Opened`] when the result would leave a body
/// open. [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails
/// its other checks. Other errors when a record of an operand cannot be read or the result cannot
/// be built.
pub fn named_boolean_in_frames(
    a: &Part,
    a_frame: golf_core::geometry::Isometry<3>,
    b: &Part,
    b_frame: golf_core::geometry::Isometry<3>,
    op: BooleanOp,
    name: Option<&str>,
) -> Result<(Part, OperationRecord, QuerySources), OpError> {
    in_frames(a, a_frame, b, b_frame, op, name, ToolThreads::Mate)
}

fn in_frames(
    a: &Part,
    a_frame: golf_core::geometry::Isometry<3>,
    b: &Part,
    b_frame: golf_core::geometry::Isometry<3>,
    op: BooleanOp,
    name: Option<&str>,
    threads: ToolThreads,
) -> Result<(Part, OperationRecord, QuerySources), OpError> {
    a.check_committed_source()?;
    b.check_committed_source()?;
    let (left, left_sources) = combined_in_frames(&[(a, a_frame)], a.colour(), name)?;
    let (right, right_sources) = combined_in_frames(&[(b, b_frame)], b.colour(), None)?;
    let left_key = left.key();
    let mut operation = Operation::new(left)?;
    apply_booleans_with(&mut operation, &[&right], op, threads)?;
    let (result, mut report) = operation.commit_report()?;
    let mut operands: QuerySources = std::array::from_fn(|_| Vec::new());
    for (entity, source) in std::mem::take(&mut report.sources) {
        let (operand, sources) = if source.part == left_key {
            (0, &left_sources)
        } else {
            (1, &right_sources)
        };
        operands[operand].extend(
            sources
                .get(&source.key)
                .into_iter()
                .flatten()
                .map(|source| (entity, source.identity())),
        );
    }
    operands.iter_mut().for_each(|sources| {
        sources.sort();
        sources.dedup();
    });
    report.sources = operands.iter().flatten().copied().collect();
    report.sources.sort();
    report.sources.dedup();
    for row in report.body_sources.values_mut() {
        for (inputs, copied) in [
            (&mut row.targets, &left_sources),
            (&mut row.tools, &right_sources),
        ] {
            let mut originals = Vec::new();
            for (_, body) in inputs.drain(..) {
                let sources = copied
                    .get(&Entity::Body(body))
                    .ok_or(OpError::Invalid("missing Boolean body source"))?;
                for source in sources {
                    let id = source.identity();
                    if let Entity::Body(key) = id.key {
                        let original = (id.part, key);
                        if !originals.contains(&original) {
                            originals.push(original);
                        }
                    }
                }
            }
            *inputs = originals;
        }
    }
    Ok((result, report, operands))
}

#[cfg(test)]
mod query_tests {
    use super::*;

    #[test]
    fn placed_booleans_require_committed_provenance_from_both_operands() {
        let part = crate::cuboid(1., 1., 1.).expect("unit box").0;
        let live_part = part;
        let part = live_part.snapshot().expect("complete part snapshot");
        let mut edit = Operation::new(live_part).expect("start the edit");
        let mut batch = edit.batch().expect("metadata batch");
        batch.set_colour(None).expect("valid metadata");
        batch.materialize().expect("install the candidate");
        let pending = edit.snapshot().expect("speculative operand");
        let frame = golf_core::geometry::Isometry::<3>::IDENTITY;
        for (a, b) in [(pending.as_ref(), &part), (&part, pending.as_ref())] {
            assert!(matches!(
                boolean_in_frames(a, frame, b, frame, BooleanOp::Common),
                Err(OpError::Operation(
                    golf_core::part::OperationError::UnacceptedSource
                ))
            ));
        }
        drop(edit);
        assert!(matches!(
            boolean_in_frames(&pending, frame, &part, frame, BooleanOp::Common),
            Err(OpError::Operation(
                golf_core::part::OperationError::Context(
                    golf_core::geometry::ContextError::Aborted
                )
            ))
        ));
    }

    #[test]
    fn grouping_distinguishes_an_empty_tool_from_a_revoked_tool() {
        let live = Part::new().expect("empty tool");
        let part = live.snapshot().expect("complete part snapshot");
        assert_eq!(apart(&[&part, &part]), Ok(vec![vec![0, 1]]));
        let mut edit = Operation::new(live).expect("start the edit");
        let mut batch = edit.batch().expect("metadata batch");
        batch.set_colour(None).expect("valid metadata");
        batch.materialize().expect("install the candidate");
        let revoked = edit.snapshot().expect("speculative operand");
        drop(edit);
        assert_eq!(
            apart(&[&part, &revoked]),
            Err(OpError::from(golf_core::part::OperationError::from(
                golf_core::geometry::ContextError::Aborted
            )))
        );
    }

    #[test]
    fn placed_boolean_queries_leave_the_source_snapshot_unchanged() {
        const BOUNDS_ROUNDING: f64 = 1e-12;
        let mut live_part = crate::cuboid(1., 1., 1.).expect("unit box").0;
        let part = live_part.snapshot().expect("complete part snapshot");
        let key = part.key();
        let bounds = query_boolean(
            &part,
            golf_core::geometry::Isometry::<3>::IDENTITY,
            &part,
            golf_core::geometry::Isometry::<3>::translation(0.5, 0., 0.),
            BooleanOp::Common,
            |result, report, operands| {
                assert!(report.sources.iter().all(|(_, source)| source.part == key));
                assert_eq!(
                    operands.each_ref().map(|sources| sources.is_empty()),
                    [false; 2]
                );
                assert_eq!(result.faces().count(), 6);
                result
                    .bounds()
                    .expect("the result context is valid")
                    .expect("intersection bounds")
            },
        )
        .expect("query reads the snapshot");
        assert!((bounds.min - golf_spaces::Point3::new(0.5, 0., 0.)).length() <= BOUNDS_ROUNDING);
        assert!((bounds.max - golf_spaces::Point3::new(1., 1., 1.)).length() <= BOUNDS_ROUNDING);
        assert_eq!(part.key(), key);
        live_part
            .edit(|op| op.move_by(&golf_core::geometry::Isometry::<3>::translation(1., 0., 0.)))
            .expect("the source stays editable after the query");
    }
    fn circular_faces(shared: bool) -> Part {
        let mut operation = Operation::construction().expect("a new stream is available");
        let mut batch = operation.batch().expect("the surface model can be staged");
        let vertex = batch
            .add_vertex(golf_spaces::Point3::X, golf_core::part::BASE_TOLERANCE)
            .expect("a finite point");
        let curve = Arc::new(golf_core::geometry::SpaceCurve::free(
            golf_core::geometry::Curve::Circle(
                golf_core::geometry::Circle::full(1.).expect("positive radius"),
            ),
            golf_spaces::Rigid::IDENTITY,
        ));
        let surface = Arc::new(golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        ));
        let mut first = None;
        let mut faces = Vec::new();
        for _ in 0..3 {
            let edge = match first.filter(|_| shared) {
                Some(edge) => edge,
                None => batch
                    .add_placed_edge(
                        &curve,
                        (
                            golf_core::geometry::Umm(0.),
                            golf_core::geometry::Umm(curve.span()),
                        ),
                        [vertex; 2],
                        golf_core::part::BASE_TOLERANCE,
                    )
                    .expect("the circle closes at its vertex"),
            };
            first = Some(edge);
            let face = batch
                .add_placed_face(
                    &surface,
                    true,
                    vec![vec![golf_core::part::Coedge::new(edge, false)]],
                    golf_core::part::BASE_TOLERANCE,
                )
                .expect("the disk has a closed boundary");
            faces.push(face);
        }
        let shell = batch.add_shell(faces).expect("test shell");
        batch.add_body(shell, Vec::new(), None).expect("test body");
        batch
            .materialize()
            .expect("the surface model is structurally valid");
        operation
            .commit()
            .expect("structural acceptance permits open surface models")
            .0
    }

    #[test]
    fn operand_positions_classify_nonmanifold_results_without_public_sources() {
        let part = circular_faces(true);
        let edge = part.edges().next().expect("the common boundary exists").0;
        let mut origins = EdgeOrigins::default();
        origins.add(edge, [true, false]);
        assert!(!origins.along_both(&part));
        origins.add(edge, [false, true]);
        assert!(origins.along_both(&part));
        let mut operation = Operation::new(part).expect("the model is current");
        assert_eq!(
            operation.report().expect("the report is readable").sources,
            Vec::new()
        );
        assert_eq!(
            origins.validate(&mut operation, Empty::Refused, &[]),
            Err(OpError::Unsupported(
                "parts that touch along an edge of both"
            )),
        );
    }

    #[test]
    fn operand_origins_survive_shared_vertex_copying_and_rekeys() {
        let part = circular_faces(false);
        let original = part
            .edges()
            .map(|(key, _)| key)
            .collect::<std::collections::BTreeSet<_>>();
        let mut origins = EdgeOrigins::default();
        original
            .iter()
            .for_each(|&edge| origins.add(edge, [true; 2]));
        let mut operation = Operation::new(part).expect("the model is current");
        crate::assemble::part_shared_vertices(&mut operation, &mut origins)
            .expect("the independent circle fans separate");
        let current = operation
            .part()
            .expect("the candidate is valid")
            .edges()
            .map(|(key, _)| key)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(original.intersection(&current).count(), 1);
        assert_eq!(
            origins.0,
            current.iter().map(|&key| (key, [true; 2])).collect()
        );
        let edge = *current.first().expect("the boundary remains");
        let mut batch = operation.batch().expect("the candidate can be edited");
        let edge = batch.edge(edge).expect("the edge remains");
        batch
            .raise_edge_tolerance(
                edge,
                2. * golf_core::part::BASE_TOLERANCE,
                golf_core::part::Reason::Fit,
            )
            .expect("a finite positive tolerance");
        let result = batch.materialize().expect("the edge and its parents rekey");
        origins
            .remap(result.changes(), [])
            .expect("the origin follows the revision");
        let expected = operation
            .part()
            .expect("the candidate is valid")
            .edges()
            .map(|(key, _)| (key, [true; 2]))
            .collect::<HashMap<_, _>>();
        assert_eq!(origins.0, expected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_split_keeps_inherited_crossings_but_rejects_new_ones() {
        use std::sync::Arc;

        use golf_core::geometry::Curve;
        use golf_core::geometry::NurbsCurve;
        use golf_core::geometry::Pcurve;
        use golf_spaces::Isometry3;
        use golf_spaces::Point2;

        let mut target = crate::cuboid(3., 1., 1.).expect("target box").0;
        let cap = target
            .faces()
            .find(|(_, face)| {
                face.loops()
                    .iter()
                    .flatten()
                    .all(|c| c.edge.vertex_positions_local().iter().all(|p| p.x == 3.))
            })
            .expect("right cap")
            .0;
        let domain = target
            .face(cap)
            .expect("cap")
            .bound_domain()
            .expect("cap domain");
        let coedge = &domain
            .domain
            .parametric()
            .expect("plane domain")
            .domain
            .loops()[0]
            .coedges[0];
        let (a, b) = coedge.ends();
        let [p, q] = [a, b].map(|u| coedge.pcurve.point(u).0);
        let (lo, hi) = domain
            .domain
            .parametric()
            .expect("plane domain")
            .domain
            .parameter_box()
            .expect("cap bounds");
        let inward = ((lo + hi) / 2. - (p + q) / 2.).normalize();
        let edge = domain.bindings.edges[&coedge.edge().expect("cap edge")].key;
        let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("quadratic knots");
        let [pcurve, new_pcurve] = [3., 4.].map(|height| {
            let poles: Vec<Point2> = vec![p, (p + q) / 2. + inward * height, q];
            let spline =
                golf_core::nurbs::Spline::new(knots.clone(), poles, None).expect("bowed trim");
            let (curve, placement) = NurbsCurve::standardised(spline).expect("nonconstant trim");
            Arc::new(Pcurve::new(
                Curve::Nurbs(curve),
                golf_spaces::Rigid::new(placement).expect("rigid pcurve"),
            ))
        });
        target
            .edit(|op| -> Result<(), golf_core::part::OperationError> {
                let record = op.part()?.face_record(cap)?.clone();
                let mut batch = op.batch()?;
                let loops = record
                    .loops()
                    .iter()
                    .map(|l| {
                        l.iter()
                            .map(|c| {
                                let mut coedge = golf_core::part::Coedge::new(
                                    batch.edge(c.edge.key)?,
                                    c.reversed,
                                );
                                if c.edge.key == edge {
                                    coedge.set_pcurve(Some(pcurve.clone()));
                                }
                                Ok(coedge)
                            })
                            .collect::<Result<Vec<_>, golf_core::part::OperationError>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let face = batch.face(cap)?;
                batch.set_face_loops(face, loops)?;
                batch.materialize().map(|_| ())
            })
            .expect("install crossing trim");
        target
            .edit(|op| op.move_by(&Isometry3::translation(10., 20., 30.)))
            .expect("placed target");
        let crossing_faces = |part: &Part| {
            part.faces()
                .filter(|(f, _)| {
                    part.face(*f)
                        .expect("face")
                        .domain()
                        .expect("domain")
                        .parametric()
                        .is_some_and(|d| d.domain.loops_cross())
                })
                .map(|(f, _)| f)
                .collect::<Vec<_>>()
        };
        assert_eq!(crossing_faces(&target).len(), 1);
        let mut tool = crate::cuboid(1., 3., 3.).expect("splitting tool").0;
        tool.edit(|op| op.move_by(&Isometry3::translation(11., 19., 29.)))
            .expect("placed tool");
        for new_crossing in [false, true] {
            let (mut result, _) = target.fork().expect("independent split");
            let revision = result.key();
            let new_pcurve = new_pcurve.clone();
            BEFORE_BOOLEAN_VALIDATION.with_borrow_mut(|hook| {
                *hook = Some(Box::new(move |op| {
                    let part = op.part().expect("assembled candidate");
                    assert_eq!(part.bodies().count(), 2);
                    assert!(part.bodies().all(
                        |(_, b)| b.placement == golf_core::geometry::BodyPlacement::identity()
                    ));
                    let f = crossing_faces(part)[0];
                    let face = part.face_record(f).expect("crossing cap").clone();
                    let mut batch = op.batch().expect("edit candidate");
                    let reference = batch.face(f).expect("retained cap");
                    // Make the retained cap a changed face so result validation checks it too.
                    batch
                        .set_face_tolerance(reference, face.tolerance() * 2., false)
                        .expect("touch cap");
                    if new_crossing {
                        let loops = face
                            .loops()
                            .iter()
                            .map(|l| {
                                l.iter()
                                    .map(|c| {
                                        let mut made = golf_core::part::Coedge::new(
                                            batch.edge(c.edge.key).expect("cap edge"),
                                            c.reversed,
                                        );
                                        if c.pcurve.is_some() {
                                            made.set_pcurve(Some(new_pcurve.clone()));
                                        }
                                        made
                                    })
                                    .collect()
                            })
                            .collect();
                        batch
                            .set_face_loops(reference, loops)
                            .expect("new crossing locations");
                    }
                    batch.materialize().expect("changed cap");
                }))
            });
            let outcome = boolean(&mut result, &tool, BooleanOp::Cut);
            if new_crossing {
                assert!(
                    matches!(outcome, Err(OpError::Context { source, .. }) if matches!(*source, OpError::CrossingLoops(_))),
                    "new crossing must be refused"
                );
                assert_eq!(result.key(), revision);
            } else {
                outcome.expect("inherited crossing survives a split");
                assert_eq!(result.bodies().count(), 2);
                assert_eq!(result.validate(), vec![]);
                assert_eq!(crossing_faces(&result).len(), 1);
                assert!(result.bodies().all(|(_, b)| b.placement
                    == target.bodies().next().expect("target body").1.placement));
            }
        }
    }

    #[test]
    fn a_part_of_a_section_meets_its_loose_parts_only_where_they_overlap() {
        // Section 3 is loose from 0 to 1 on one face, section 5 from 2 to 4.
        let loose = [(3, 0., 1.), (5, 2., 4.)];
        assert_eq!(
            [
                // Its own loose part, either way round, and a part across its end.
                overlaps_loose(&loose, 3, (0., 1.)),
                overlaps_loose(&loose, 3, (1., 0.)),
                overlaps_loose(&loose, 3, (0.5, 1.5)),
                // A part that only meets it at its end, or lies beyond it.
                overlaps_loose(&loose, 3, (1., 2.)),
                overlaps_loose(&loose, 3, (2., 4.)),
                // Another section's loose part over the same range.
                overlaps_loose(&loose, 5, (0., 1.)),
            ],
            [true, true, true, false, false, false]
        );
    }
}

#[cfg(test)]
mod snapshot_tool_tests {
    use super::*;

    #[test]
    fn an_earlier_sphere_snapshot_turns_its_pole_during_the_boolean() {
        let source = crate::sphere(2.).expect("sphere").0;
        let tool = source.snapshot().expect("complete part snapshot");
        let (_, face) = tool.faces().next().expect("whole sphere");
        let placement = face.surface_local().isometry;
        let axis = placement.rotation() * golf_spaces::Vector3::Z;
        let turn = golf_spaces::Isometry3::rotation(
            axis.any_orthonormal_vector() * std::f64::consts::FRAC_PI_2,
        );
        let centre = placement.translation();
        let motion = golf_spaces::Isometry3::from_parts(
            centre + 4. * axis - turn.rotation * centre,
            turn.rotation,
        );
        let mut target = source;
        target
            .edit(|op| op.move_by(&motion))
            .expect("touch the earlier sphere at its pole");
        let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        let mut local_target = target.fork().expect("working-frame fixture").0;
        local_target
            .edit(|op| op.express_in_frame(golf_core::geometry::BodyPlacement::identity()))
            .expect("records in the tool frame");
        assert_eq!(
            poles::turns(&tool, &local_target, tolerances)
                .expect("turns")
                .len(),
            1
        );
        boolean(&mut target, &tool, BooleanOp::Cut).expect("subtract a tangent sphere");
        assert_eq!(target.faces().count(), 1);
        assert!(target.validate().is_empty());
    }

    #[test]
    fn a_cut_imprints_its_earlier_box_snapshot() {
        let source = crate::cuboid(4., 4., 4.).expect("cube").0;
        let tool = source.snapshot().expect("complete part snapshot");
        let gap = golf_core::part::BASE_TOLERANCE / 2.;
        let mut target = source;
        target
            .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(gap, 0., 0.)))
            .expect("move within imprint reach");
        let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        assert!(
            snap::snap(&target, &tool, tolerances)
                .expect("imprint")
                .is_some()
        );
        boolean(&mut target, &tool, BooleanOp::Cut).expect("subtract the imprinted box");
        assert_eq!(target.faces().count(), 0);
        assert!(target.validate().is_empty());
    }

    #[test]
    fn scaled_placing_scales_shifted_pcurve_origin_and_geometry() {
        const SCALE: f64 = 2.5;
        const ORIGIN: f64 = 4.;
        const SPAN: f64 = 3.;
        const ROUNDING: f64 = 1e-12;
        let line = golf_core::geometry::Line::new(SPAN).expect("positive span");
        let pcurve = Arc::new(
            golf_core::geometry::Pcurve::at_origin(
                golf_core::geometry::Curve::Line(line),
                golf_spaces::Rigid::new(golf_spaces::Isometry2::translation(1., -2.))
                    .expect("rigid"),
                ORIGIN,
            )
            .expect("valid shifted pcurve"),
        );
        let scaled = Placing::Scaled(SCALE)
            .pcurve(&pcurve)
            .expect("scaled shifted pcurve");
        assert_eq!(scaled.origin(), ORIGIN * SCALE);
        let expected_start = golf_spaces::Point2::new(SCALE, -2. * SCALE);
        assert!(
            (scaled.point(golf_core::geometry::Umm(ORIGIN * SCALE)).0 - expected_start).length()
                <= ROUNDING
        );
    }
}
