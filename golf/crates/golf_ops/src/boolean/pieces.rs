/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_bvh::Aabb;
use golf_core::part::BatchEntity;
use golf_core::part::BodyKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::SheetKey;
use golf_core::part::ShellContents;
use golf_core::part::SourceEntity;
use golf_spaces::Vector3;

use super::BooleanOp;
use super::Copied;
use super::Placing;
use super::copy_into;
use super::plain_boolean;
use super::snap;
use crate::OpError;
use crate::check::Containment;
use crate::check::Empty;

/// Two parts as the solids and sheets of one part that each lies in one operand or both, with the
/// faces of different solids that lie on each other.
#[derive(Debug)]
pub struct Pieces {
    /// The new part that holds the pieces.
    pub part: Part,
    /// The record of the operation that made [`part`](Self::part).
    pub record: OperationRecord,
    /// The target less the tool first, then what both share, then the tool less the target. With a
    /// sheet tool, the target's pieces either side of the sheets.
    pub pieces: Vec<Piece>,
    /// The pairs of faces of two pieces that lie on each other.
    pub shared: Vec<SharedFaces>,
    /// With a sheet tool, the parts of its sheets outside the target, in the order of their first
    /// faces.
    /// For an entity sweep, only the sheets made by the sweep.
    pub sheets: Vec<SheetKey>,
}

const SHEETS_IN_TARGET: OpError =
    OpError::Unsupported("pieces of a part that holds sheets, wires or points by a sheet");

const NO_POINT: OpError = OpError::Invalid("a face with no point inside");

/// One solid of [`Pieces`] and the operands it lies inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    /// The solid in [`Pieces::part`].
    pub body: BodyKey,
    /// Whether the solid lies inside the target.
    pub in_target: bool,
    /// Whether the solid lies inside the tool.
    pub in_tool: bool,
}

/// Two faces of two pieces on one surface, facing opposite ways, over the same area. Faces that
/// touch over part of their area only are not reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SharedFaces {
    /// The face of the piece listed first in [`Pieces::pieces`].
    pub a: FaceKey,
    /// The face of the piece listed later.
    pub b: FaceKey,
}

/// Splits two closed parts into the target less the tool, what they share, and the tool less the
/// target: separate solids of one new part that share no records, with the pairs of their faces
/// that lie on each other. Refuses what the Booleans refuse, including wires and points.
///
/// A tool of sheets alone splits the target's solids as [`slice`](crate::slice()) does, each piece
/// a solid closed by the part of the sheets inside it, and keeps the parts of the sheets outside
/// the target as sheets. It refuses what the slice refuses, and a target that holds sheets.
///
/// # Errors
///
/// [`OpError::Operation`] when `target` or `tool` is not a committed version.
/// [`OpError::Unsupported`] when an operand holds wires, points or mesh faces, `target` holds
/// sheets, or the parts meet in a way not handled yet. Other errors as the Booleans and
/// [`slice`](crate::slice()) give them, or when a record cannot be read.
pub fn pieces(target: &Part, tool: &Part) -> Result<Pieces, OpError> {
    target.check_committed_source()?;
    tool.check_committed_source()?;
    let mut operation = Operation::new(Part::new()?)?;
    let (pieces, sheets) = add_pieces(&mut operation, target, tool)?;
    let (part, record) = operation.commit_report()?;
    let part = Arc::new(part);
    let shared = shared_faces(&part, &pieces)?;
    let part =
        Arc::try_unwrap(part).map_err(|_| OpError::Invalid("the pieces part is still borrowed"))?;
    Ok(Pieces {
        part,
        record,
        pieces,
        shared,
        sheets,
    })
}

/// Adds the solids of [`pieces`], and with a sheet tool the parts of its sheets outside the
/// target, to the operation's part, beside what it holds, and returns them.
fn add_pieces(
    operation: &mut Operation,
    target: &Part,
    tool: &Part,
) -> Result<(Vec<Piece>, Vec<SheetKey>), OpError> {
    let staged = match tool.sheets().next() {
        Some(_) => {
            if !super::solids_only(target)? {
                return Err(SHEETS_IN_TARGET);
            }
            vec![
                Staged::sliced(target, tool)?,
                Staged::outside(tool, target)?,
            ]
        }
        None => vec![
            Staged::new(target, tool, BooleanOp::Cut, [true, false])?,
            Staged::new(target, tool, BooleanOp::Common, [true, true])?,
            Staged::new(tool, target, BooleanOp::Cut, [false, true])?,
        ],
    };
    for stage in &staged {
        for dropped in &stage.record.dropped_marks {
            let mut face = dropped.face;
            if face.part == stage.record.input {
                face.part = stage.input.key();
            }
            operation.record_dropped_marks(face, dropped.count);
        }
        for &dropped in &stage.record.dropped_threads {
            let mut thread = dropped;
            if thread.part == stage.record.input {
                thread.part = stage.input.key();
            }
            operation.record_dropped_thread(thread);
        }
    }
    let mut pieces = Vec::new();
    let mut sheets = Vec::new();
    operation.step(|operation| {
        let colour = target.colour();
        let mut batch = operation.batch()?;
        batch.set_colour(colour)?;
        if let Some(name) = target.name() {
            batch.set_name(name.to_owned())?;
        }
        let mut bodies = Vec::new();
        let mut made_sheets = Vec::new();
        for stage in &staged {
            let originals = stage.originals()?;
            let mut copied = Vec::new();
            copy_into(
                &mut batch,
                &stage.result,
                Placing::Rigid(golf_spaces::Rigid::IDENTITY),
                colour,
                &mut copied,
                None,
            )?;
            for (new, source) in copied {
                let entity = source.identity().key;
                if let (BatchEntity::Body(body), Entity::Body(key)) = (new, entity) {
                    let [targets, tools] = stage.body_sources(key, &originals)?;
                    targets
                        .iter()
                        .chain(&tools)
                        .try_for_each(|source| batch.add_continuation(new, source.clone()))?;
                    bodies.push((body, targets, tools, stage.inside));
                    continue;
                }
                if let BatchEntity::Sheet(sheet) = new {
                    made_sheets.push(sheet);
                }
                if let Some(inputs) = originals.get(&entity) {
                    inputs
                        .iter()
                        .try_for_each(|input| batch.add_continuation(new, input.clone()))?;
                }
            }
        }
        let installed = batch.materialize()?;
        sheets = made_sheets
            .into_iter()
            .map(|sheet| installed.sheet(sheet))
            .collect::<Result<Vec<_>, _>>()?;
        for (body, targets, tools, [in_target, in_tool]) in bodies {
            let body = installed.body(body)?;
            operation.record_body_sources(body, &targets, &tools)?;
            pieces.push(Piece {
                body,
                in_target,
                in_tool,
            });
        }
        crate::check::validate_from(operation, Empty::Allowed, Containment::Returned, &[])
    })?;
    Ok((pieces, sheets))
}

/// Adds to the operation's part the solids that split `target`, where given, and `tools` against
/// each other, beside what it holds, and returns them: one solid for each connected set of points
/// that lie inside the same operands. Each piece is inside the target or not, and inside one or
/// more tools or none. The pieces come operand by operand: those of the target and the first
/// tool, then each further tool's split of the pieces before it, then what of that tool is outside
/// them all.
pub(crate) fn add_cells(
    operation: &mut Operation,
    target: Option<&Part>,
    tools: &[Part],
) -> Result<Vec<Piece>, OpError> {
    let target_key = target.map(Part::key);
    let mut cells = target
        .map(|part| Cell::operand(part, true))
        .into_iter()
        .collect::<Vec<_>>();
    for tool in tools {
        let mut next = Vec::new();
        let mut rest = Some(Cell::operand(tool, false));
        let tool = Cell::operand(tool, false);
        for cell in &cells {
            next.extend(cell.boolean(&tool, BooleanOp::Cut, operation)?);
            next.extend(cell.boolean(&tool, BooleanOp::Common, operation)?);
            rest = match rest {
                Some(left) => left.boolean(cell, BooleanOp::Cut, operation)?,
                None => None,
            };
        }
        next.extend(rest);
        cells = next;
    }
    let colour = target.or(tools.first()).and_then(Part::colour);
    let name = target.and_then(Part::name).map(str::to_owned);
    let mut pieces = Vec::new();
    operation.step(|operation| {
        let mut batch = operation.batch()?;
        batch.set_colour(colour)?;
        if let Some(name) = &name {
            batch.set_name(name.clone())?;
        }
        let mut bodies = Vec::new();
        for cell in &cells {
            let mut copied = Vec::new();
            copy_into(
                &mut batch,
                cell.part(),
                Placing::Rigid(golf_spaces::Rigid::IDENTITY),
                colour,
                &mut copied,
                None,
            )?;
            for (new, source) in copied {
                let entity = source.identity().key;
                let sources = cell.of(entity)?;
                sources
                    .iter()
                    .try_for_each(|source| batch.add_continuation(new, source.clone()))?;
                if let BatchEntity::Body(body) = new {
                    let (targets, tools): (Vec<_>, Vec<_>) = sources
                        .into_iter()
                        .partition(|source| Some(source.identity().part) == target_key);
                    bodies.push((body, targets, tools, cell.in_target, cell.in_tool));
                }
            }
        }
        let installed = batch.materialize()?;
        for (body, targets, tools, in_target, in_tool) in bodies {
            let body = installed.body(body)?;
            operation.record_body_sources(body, &targets, &tools)?;
            pieces.push(Piece {
                body,
                in_target,
                in_tool,
            });
        }
        crate::check::validate_from(operation, Empty::Allowed, Containment::Returned, &[])
    })?;
    Ok(pieces)
}

/// A part made by Booleans of the operands of [`add_cells`], with where its entities came from.
struct Cell<'a> {
    part: Held<'a>,
    /// The operands' entities each entity of `part` came from, where they are not its own.
    sources: Option<Copied>,
    in_target: bool,
    in_tool: bool,
}

/// An operand, or a part made from them.
enum Held<'a> {
    Operand(&'a Part),
    Made(Box<Part>),
}

impl<'a> Cell<'a> {
    fn operand(part: &'a Part, target: bool) -> Self {
        Self {
            part: Held::Operand(part),
            sources: None,
            in_target: target,
            in_tool: !target,
        }
    }

    /// The operands' entities `entity` of the part came from.
    fn of(&self, entity: Entity) -> Result<Vec<SourceEntity>, OpError> {
        Ok(
            match self.sources.as_ref().and_then(|map| map.get(&entity)) {
                Some(sources) => sources.clone(),
                None => vec![self.part().source(entity)?],
            },
        )
    }

    fn part(&self) -> &Part {
        match &self.part {
            Held::Operand(part) => part,
            Held::Made(part) => part,
        }
    }

    /// This part cut by or in common with `other`, or `None` where nothing is left.
    fn boolean(
        &self,
        other: &Cell,
        op: BooleanOp,
        operation: &mut Operation,
    ) -> Result<Option<Cell<'a>>, OpError> {
        let (mut result, _) = self.part().fork()?;
        let record = plain_boolean(&mut result, other.part(), op)?;
        let mut sources = snap::sources(self.part(), &record.revisions, self.sources.as_ref())?;
        let cell_of = |part| {
            if part == record.input {
                Ok(self)
            } else if part == other.part().key() {
                Ok(other)
            } else {
                Err(OpError::Invalid(
                    "a Boolean source belongs to another part version",
                ))
            }
        };
        for dropped in &record.dropped_marks {
            for source in cell_of(dropped.face.part)?.of(dropped.face.key)? {
                operation.record_dropped_marks(source.identity(), dropped.count);
            }
        }
        for dropped in &record.dropped_threads {
            for source in cell_of(dropped.part)?.of(dropped.key)? {
                operation.record_dropped_thread(source.identity());
            }
        }
        if result.bodies().next().is_none() {
            return Ok(None);
        }
        for &(entity, source) in &record.sources {
            sources
                .entry(entity)
                .or_default()
                .extend(cell_of(source.part)?.of(source.key)?);
        }
        for (&body, row) in &record.body_sources {
            let mut from = Vec::new();
            for &(part, key) in row.targets.iter().chain(&row.tools) {
                from.extend(cell_of(part)?.of(Entity::Body(key))?);
            }
            sources.insert(Entity::Body(body), from);
        }
        let common = op == BooleanOp::Common;
        Ok(Some(Cell {
            part: Held::Made(Box::new(result)),
            sources: Some(sources),
            in_target: self.in_target || common && other.in_target,
            in_tool: self.in_tool || common && other.in_tool,
        }))
    }
}

/// One Boolean of the operands, before it is copied into the pieces part.
struct Staged<'a> {
    result: Part,
    record: OperationRecord,
    /// The operand the Boolean edited a fork of.
    input: &'a Part,
    other: &'a Part,
    /// Whether its solids lie inside the target and inside the tool.
    inside: [bool; 2],
}

impl<'a> Staged<'a> {
    fn new(
        input: &'a Part,
        other: &'a Part,
        op: BooleanOp,
        inside: [bool; 2],
    ) -> Result<Self, OpError> {
        let (mut result, _) = input.fork()?;
        let record = plain_boolean(&mut result, other, op)?;
        Ok(Self {
            result,
            record,
            input,
            other,
            inside,
        })
    }

    /// `target`'s solids cut by `tool`'s sheets, each piece inside the target only.
    fn sliced(target: &'a Part, tool: &'a Part) -> Result<Self, OpError> {
        let (mut result, _) = target.fork()?;
        let record = crate::slice(&mut result, tool)?;
        Ok(Self {
            result,
            record,
            input: target,
            other: tool,
            inside: [true, false],
        })
    }

    /// The faces of `sheets`, cut where `target`'s faces cross them, that lie outside `target`'s
    /// solids, as sheets; none where every face lies inside.
    fn outside(sheets: &'a Part, target: &'a Part) -> Result<Self, OpError> {
        let (mut world, _) = target.fork()?;
        let identity = golf_core::geometry::BodyPlacement::identity();
        if !super::in_frame(target, identity)? {
            world.edit(|operation| operation.express_in_frame(identity))?;
        }
        // A point within the largest of the target's face tolerances of a face is on it.
        let tolerance = world
            .faces()
            .try_fold(golf_core::part::BASE_TOLERANCE, |most, (key, _)| {
                Ok::<_, OpError>(most.max(world.face_record(key)?.tolerance))
            })?;
        let walls = world.face_walls_local(tolerance)?;
        let (mut result, _) = sheets.fork()?;
        let mut record = result.edit_with_report(|operation| {
            crate::apply_imprint(operation, target)?;
            let part = operation.part()?;
            let mut outside = Vec::new();
            for (face, _) in part.faces() {
                let (_, point) = part.face(face)?.point_inside()?.ok_or(NO_POINT)?;
                if !super::rays::encloses(&walls, &point.raw())? {
                    outside.push(face);
                }
            }
            match outside.is_empty() {
                true => crate::retain_shells(operation, &[]),
                false => crate::apply_sheets_from_faces(operation, &outside).map(|_| ()),
            }
        })?;
        // The imprint names the copy of `target` it makes in the sheets' frame as the source of
        // the edges along its faces; those sources are left out.
        record
            .sources
            .retain(|(_, source)| [record.input, target.key()].contains(&source.part));
        Ok(Self {
            result,
            record,
            input: sheets,
            other: target,
            inside: [false, false],
        })
    }

    /// The operand entities each entity of the result came from.
    fn originals(&self) -> Result<Copied, OpError> {
        let mut originals = snap::sources(self.input, &self.record.revisions, None)?;
        for &(result, source) in &self.record.sources {
            let operand = self.operand(source.part)?;
            originals
                .entry(result)
                .or_default()
                .push(operand.source(source.key)?);
        }
        Ok(originals)
    }

    fn operand(&self, part: golf_core::part::PartKey) -> Result<&'a Part, OpError> {
        if part == self.record.input {
            Ok(self.input)
        } else if part == self.other.key() {
            Ok(self.other)
        } else {
            Err(OpError::Invalid(
                "a Boolean source belongs to another part version",
            ))
        }
    }

    /// The target's and the tool's bodies that a result body came from.
    fn body_sources(
        &self,
        body: BodyKey,
        originals: &Copied,
    ) -> Result<[Vec<SourceEntity>; 2], OpError> {
        let [from_input, from_other] = match self.record.body_sources.get(&body) {
            Some(row) => [&row.targets, &row.tools].map(|inputs| {
                inputs
                    .iter()
                    .map(|&(part, key)| Ok(self.operand(part)?.source(Entity::Body(key))?))
                    .collect::<Result<Vec<_>, OpError>>()
            }),
            None => [
                originals
                    .get(&Entity::Body(body))
                    .cloned()
                    .ok_or(OpError::Invalid("missing Boolean body sources")),
                Ok(Vec::new()),
            ],
        };
        let (from_input, from_other) = (from_input?, from_other?);
        Ok(if self.inside[0] {
            [from_input, from_other]
        } else {
            [from_other, from_input]
        })
    }
}

/// The pairs of faces of different pieces that lie on each other, facing opposite ways.
pub(crate) fn shared_faces(
    part: &Arc<Part>,
    pieces: &[Piece],
) -> Result<Vec<SharedFaces>, OpError> {
    let faces = pieces
        .iter()
        .map(|piece| body_faces(part, piece.body))
        .collect::<Result<Vec<_>, _>>()?;
    let mut shared = Vec::new();
    for (i, first) in faces.iter().enumerate() {
        for second in &faces[i + 1..] {
            for &(a, a_bounds) in first {
                for &(b, b_bounds) in second {
                    if a_bounds.intersection(&b_bounds).is_some() && lie_on_each_other(part, a, b)?
                    {
                        shared.push(SharedFaces { a, b });
                    }
                }
            }
        }
    }
    Ok(shared)
}

/// Each face of a body with its box grown by the face's tolerance.
fn body_faces(part: &Part, body: BodyKey) -> Result<Vec<(FaceKey, Aabb<Vector3>)>, OpError> {
    let mut faces = Vec::new();
    for shell in part.body(body)?.shells() {
        if let ShellContents::Faces(members) = part.shell_record(shell)?.contents() {
            for member in members {
                let bounds = part.face(member.key)?.bounds()?.raw();
                let reach = Vector3::splat(part.face_record(member.key)?.tolerance);
                faces.push((
                    member.key,
                    Aabb {
                        min: bounds.min - reach,
                        max: bounds.max + reach,
                    },
                ));
            }
        }
    }
    Ok(faces)
}

/// Whether each face's interior point and vertices lie on the other within their tolerances, and
/// the faces face opposite ways there.
fn lie_on_each_other(part: &Part, a: FaceKey, b: FaceKey) -> Result<bool, OpError> {
    let reach = part.face_record(a)?.tolerance + part.face_record(b)?.tolerance;
    let views = [part.face(a)?, part.face(b)?];
    for (from, onto) in [(0, 1), (1, 0)] {
        let Some((uv, inside)) = views[from].point_inside()? else {
            return Ok(false);
        };
        let on = |point| -> Result<bool, OpError> {
            Ok(views[onto]
                .foot(point)?
                .is_some_and(|foot| foot.distance(&point) <= reach))
        };
        if !on(inside)? {
            return Ok(false);
        }
        let normal = views[from].normal(uv)?.ok_or(OpError::Unsupported(
            "a face with no normal at its interior point",
        ))?;
        if normal.dot(&views[onto].surface_normal_at(inside)?) >= 0. {
            return Ok(false);
        }
        for &edge in views[from].edges()?.iter() {
            for point in part.edge(edge)?.vertex_positions()? {
                if !on(point)? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}
