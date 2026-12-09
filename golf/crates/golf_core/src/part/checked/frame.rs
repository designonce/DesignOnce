/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The body, sheet or wireframe in whose coordinates a batch stages its topology.

use itertools::Itertools;

use super::*;

/// A frame that a [`Batch`] stages new records in: the coordinates of a new or existing body,
/// sheet or wireframe, from [`Batch::reserve_body`] or [`Batch::stage_in_owner`].
///
/// Records staged in a new owner's frame must be bound to an owner, by
/// [`Batch::bind_frame`] or a `finish_` method, before the operation commits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BodyFrame(u64);

pub(super) struct PendingFrame {
    placement: BodyPlacement,
    owner: Option<Owner>,
    members: Vec<Entity>,
}

#[derive(Default)]
pub(super) struct StagedFrames {
    active: Option<BodyFrame>,
    members: Vec<(BodyFrame, BatchEntity)>,
    owners: BTreeMap<BodyFrame, BatchOwner>,
}

impl StagedFrames {
    pub(super) fn tag(&mut self, entity: BatchEntity) {
        if let Some(frame) = self.active {
            self.members.push((frame, entity));
        }
    }
}

impl Batch<'_> {
    fn open_frame(
        &mut self,
        owner: Option<Owner>,
        placement: BodyPlacement,
    ) -> Result<BodyFrame, OperationError> {
        self.operation.part()?;
        self.submitted = true;
        let frame = BodyFrame(BatchId::new()?.0);
        self.operation.frames.insert(
            frame,
            PendingFrame {
                placement,
                owner,
                members: Vec::new(),
            },
        );
        self.frames.active = Some(frame);
        Ok(frame)
    }

    /// Stages subsequent topology in a new owner's frame. Bind its shells before publishing.
    pub fn reserve_body(
        &mut self,
        placement: golf_spaces::typed::Isometry<golf_spaces::Body, golf_spaces::Part, 3>,
    ) -> Result<BodyFrame, OperationError> {
        self.open_frame(None, placement)
    }

    /// Stages subsequent topology in an existing body's frame.
    pub fn stage_in_body(&mut self, body: BodyKey) -> Result<BodyFrame, OperationError> {
        self.stage_in_owner(Owner::Body(body))
    }

    /// Stages subsequent topology in an existing body's, sheet's or wireframe's frame.
    pub fn stage_in_owner(&mut self, owner: Owner) -> Result<BodyFrame, OperationError> {
        let placement = match self.operation.part()?.owner_placement(owner) {
            Ok(placement) => placement,
            Err(error) => return self.operation.fail(error.into()),
        };
        self.open_frame(Some(owner), placement)
    }

    /// Returns to a frame opened in this edit, including one from an earlier batch.
    pub fn stage_in_frame(&mut self, frame: BodyFrame) -> Result<(), OperationError> {
        if let Some(first) = self.operation.bound_frames.remove(&frame) {
            let part = self.operation.part()?;
            let Some(key) = part.owner_tables().current(first, &part.retired_slots) else {
                return self.operation.fail(OperationError::ForeignFrame);
            };
            let placement = part.owner_placement(key)?;
            self.operation.frames.insert(
                frame,
                PendingFrame {
                    placement,
                    owner: Some(key),
                    members: Vec::new(),
                },
            );
        }
        if !self.operation.frames.contains_key(&frame) {
            return self.operation.fail(OperationError::ForeignFrame);
        }
        self.frames.active = Some(frame);
        Ok(())
    }

    /// Adds a body of `bounding` and `voids`, with `colour` or none, at the placement of `frame`,
    /// which then holds the topology staged in it, as [`finish_sheet`](Self::finish_sheet) does for
    /// a sheet.
    ///
    /// # Errors
    ///
    /// [`OperationError::ForeignFrame`] where `frame` was not opened in this operation or is
    /// already bound to an owner, and the errors of [`add_body`](Self::add_body).
    pub fn finish_body(
        &mut self,
        frame: BodyFrame,
        bounding: BatchRef<Shell>,
        voids: Vec<BatchRef<Shell>>,
        colour: Option<Colour>,
    ) -> Result<BatchRef<Body>, OperationError> {
        let owner = self.add_body(bounding, voids, colour)?;
        self.finish_owner(frame, owner)?;
        Ok(owner)
    }

    /// A new sheet of `shell` at the reserved frame's placement, holding its staged topology.
    pub fn finish_sheet(
        &mut self,
        frame: BodyFrame,
        shell: BatchRef<Shell>,
        colour: Option<Colour>,
    ) -> Result<BatchRef<Sheet>, OperationError> {
        let owner = self.add_sheet(shell, colour)?;
        self.finish_owner(frame, owner)?;
        Ok(owner)
    }

    /// A new wireframe of `shell` at the reserved frame's placement, holding its staged topology.
    pub fn finish_wireframe(
        &mut self,
        frame: BodyFrame,
        shell: BatchRef<Shell>,
        colour: Option<Colour>,
    ) -> Result<BatchRef<Wireframe>, OperationError> {
        let owner = self.add_wireframe(shell, colour)?;
        self.finish_owner(frame, owner)?;
        Ok(owner)
    }

    fn finish_owner(
        &mut self,
        frame: BodyFrame,
        owner: impl Into<BatchOwner>,
    ) -> Result<(), OperationError> {
        let owner = owner.into();
        let placement = self
            .operation
            .frames
            .get(&frame)
            .ok_or(OperationError::ForeignFrame)?
            .placement;
        self.set_owner_placement(owner, placement)?;
        self.bind_frame(frame, owner)
    }

    /// Attaches staged topology to the body, sheet or wireframe that contains it after shell
    /// grouping.
    pub fn bind_frame(
        &mut self,
        frame: BodyFrame,
        owner: impl Into<BatchOwner>,
    ) -> Result<(), OperationError> {
        let owner = owner.into();
        let Some(state) = self.operation.frames.get(&frame) else {
            return self.operation.fail(OperationError::ForeignFrame);
        };
        if state.owner.is_some() || self.frames.owners.contains_key(&frame) {
            return self.operation.fail(OperationError::ForeignFrame);
        }
        let placement = state.placement;
        match self.owner_placement(owner) {
            Ok(target) if target == placement => {}
            Ok(_) => return self.operation.fail(OperationError::BodyPlacement),
            Err(error) => return self.operation.fail(error),
        }
        self.frames.owners.insert(frame, owner);
        Ok(())
    }

    pub(super) fn install_frames(&mut self, result: &BatchResult) -> Result<(), OperationError> {
        if self.operation.frames.is_empty() {
            return Ok(());
        }
        let mut retired = Vec::new();
        for (&frame, state) in &mut self.operation.frames {
            if let Some(owner) = state.owner {
                state.owner = result.changes().owner(owner)?;
                if state.owner.is_none() {
                    retired.push(frame);
                }
            }
            let mut members = Vec::with_capacity(state.members.len());
            for entity in state.members.drain(..) {
                members.extend(result.changes().entity(entity)?);
            }
            state.members = members;
        }
        for (frame, reference) in self.frames.members.drain(..) {
            match result.resolve(reference) {
                Ok(key) => self
                    .operation
                    .frames
                    .get_mut(&frame)
                    .ok_or(OperationError::ForeignFrame)?
                    .members
                    .push(key),
                Err(OperationError::Removed) => {}
                Err(error) => return Err(error),
            }
        }
        for (frame, owner) in &self.frames.owners {
            self.operation
                .frames
                .get_mut(frame)
                .ok_or(OperationError::ForeignFrame)?
                .owner = Some(result.owner(*owner)?);
        }
        for frame in retired {
            let state = self
                .operation
                .frames
                .remove(&frame)
                .ok_or(OperationError::ForeignFrame)?;
            if let Some(&entity) = state.members.first() {
                return Err(OperationError::WrongFrame(entity));
            }
        }
        let part = &self.operation.working;
        for state in self.operation.frames.values_mut() {
            let Some(owner) = state.owner else { continue };
            state.placement = part.owner_placement(owner)?;
            let mut loose = Vec::new();
            for key in state.members.drain(..) {
                let shell = match key {
                    Entity::Vertex(v) => part
                        .vertex_shells(v)?
                        .iter()
                        .copied()
                        .collect_array::<1>()
                        .map(|[s]| s),
                    Entity::Edge(e) => part
                        .edge_shells(e)?
                        .iter()
                        .copied()
                        .collect_array::<1>()
                        .map(|[s]| s),
                    Entity::Face(f) => part
                        .face_shells(f)?
                        .iter()
                        .copied()
                        .collect_array::<1>()
                        .map(|[s]| s),
                    Entity::Shell(s) => Some(s),
                    _ => return Err(OperationError::WrongFrame(key)),
                };
                match shell.and_then(|s| part.owner_of(s)) {
                    Some(actual) if actual == owner => {}
                    Some(_) => return Err(OperationError::WrongFrame(key)),
                    None => loose.push(key),
                }
            }
            state.members = loose;
        }
        for (frame, state) in self.operation.frames.extract_if(.., |_, state| {
            state.owner.is_some() && state.members.is_empty()
        }) {
            if let Some(key) = state.owner {
                let first = part
                    .owner_tables()
                    .first_key(key)
                    .ok_or(ContextError::Inconsistent)?;
                self.operation.bound_frames.insert(frame, first);
            }
        }
        self.operation.working.working_frames = self
            .operation
            .frames
            .values()
            .flat_map(|frame| {
                frame
                    .members
                    .iter()
                    .map(move |&entity| (entity, frame.placement))
            })
            .collect::<BTreeMap<_, _>>()
            .into();
        Ok(())
    }
}

impl Operation {
    /// The reservations of shells whose final body is still to be assigned.
    pub fn shell_frames(&self) -> Result<BTreeMap<ShellKey, BodyFrame>, OperationError> {
        self.part()?;
        Ok(self
            .frames
            .iter()
            .filter(|(_, state)| state.owner.is_none())
            .flat_map(|(&frame, state)| {
                state.members.iter().filter_map(move |entity| match entity {
                    Entity::Shell(shell) => Some((*shell, frame)),
                    _ => None,
                })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reserved_frame_owns_its_records_across_batches() -> Result<(), OperationError> {
        let mut op = Operation::construction()?;
        let mut batch = op.batch()?;
        let frame = batch
            .reserve_body(BodyPlacement::translation_by(8., 0., 0.).expect("finite translation"))?;
        let point = batch.add_vertex(Point3::X, crate::part::BASE_TOLERANCE)?;
        let result = batch.materialize()?;
        let key = result.vertex(point)?;
        let loose = Arc::new(op.part()?.shared());
        let loose_view = loose.vertex_query(key)?;
        assert_eq!(loose_view.point()?.raw(), 9. * Point3::X);
        assert!(matches!(
            op.snapshot(),
            Err(OperationError::IncompleteOwnership { .. })
        ));
        let mut batch = op.batch()?;
        batch.stage_in_frame(frame)?;
        let point = batch.vertex(key)?;
        let shell = batch.add_shell_contents(ShellContents::Point(point))?;
        let body = batch.finish_body(frame, shell, Vec::new(), None)?;
        let result = batch.materialize()?;
        let body = result.body(body)?;
        let shell = result.shell(shell)?;
        let part = op.snapshot()?;
        assert_eq!(part.body(body)?.bounding, shell);
        assert_eq!(loose_view.point()?, part.vertex_query(key)?.point()?);
        assert_eq!(part.vertex(key)?.point_local, Point3::X);
        assert_eq!(part.vertex_shells(key)?, &BTreeSet::from([shell]));
        assert!(op.frames.is_empty());
        let mut batch = op.batch()?;
        batch.stage_in_frame(frame)?;
        let p = batch.vertex(key)?;
        batch.set_vertex_point(p, Point3::Y)?;
        let result = batch.materialize()?;
        let point = result.vertex(p)?;
        let [shell] = op
            .part()?
            .vertex_shells(point)?
            .iter()
            .copied()
            .collect_array()
            .expect("one owning shell");
        assert_eq!(op.part()?.shell_body(shell)?, result.changes().body(body)?);
        assert!(op.frames.is_empty());
        op.commit()?;
        Ok(())
    }

    #[test]
    fn topology_cannot_be_published_in_another_reserved_frame() -> Result<(), OperationError> {
        let mut op = Operation::construction()?;
        let mut batch = op.batch()?;
        let first = batch.reserve_body(golf_spaces::typed::Isometry::identity())?;
        let point = batch.add_vertex(Point3::X, crate::part::BASE_TOLERANCE)?;
        let second = batch.reserve_body(golf_spaces::typed::Isometry::identity())?;
        let other = batch.add_vertex(Point3::Y, crate::part::BASE_TOLERANCE)?;
        let shell = batch.add_shell_contents(ShellContents::Point(point))?;
        batch.finish_body(second, shell, Vec::new(), None)?;
        batch.stage_in_frame(first)?;
        let shell = batch.add_shell_contents(ShellContents::Point(other))?;
        batch.finish_body(first, shell, Vec::new(), None)?;
        assert!(matches!(
            batch.materialize(),
            Err(OperationError::WrongFrame(Entity::Vertex(_)))
        ));
        assert!(op.commit().is_err());
        Ok(())
    }
}
