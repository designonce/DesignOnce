/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

pub(super) enum Input<'a, D, R> {
    Pending(&'a D),
    Stored(&'a R),
}

impl Batch<'_> {
    pub(super) fn input<'a, T: Keyed, D, R>(
        &'a self,
        reference: BatchRef<T>,
        pending: &'a BTreeMap<DraftId, Option<D>>,
        stored: impl FnOnce(&'a Part, Key<()>) -> Result<&'a R, AccessError>,
    ) -> Result<Input<'a, D, R>, OperationError> {
        let part = self.operation.part()?;
        if reference.batch != self.id {
            return Err(OperationError::ForeignBatch);
        }
        if let Some(value) = pending.get(&reference.id) {
            return value
                .as_ref()
                .map(Input::Pending)
                .ok_or(OperationError::Removed);
        }
        match reference.id {
            DraftId::Existing(key) => Ok(Input::Stored(stored(part, key)?)),
            DraftId::Added(_) => Err(OperationError::Removed),
        }
    }

    /// A coedge that uses the batch reference of `coedge`'s edge, with the same direction.
    ///
    /// # Errors
    ///
    /// As [`edge`](Self::edge) for the coedge's edge.
    pub fn coedge<L: crate::geometry::EdgeIdentity>(
        &mut self,
        coedge: &Coedge<L>,
    ) -> Result<Coedge<BatchRef<Edge>>, OperationError> {
        let edge = self.edge(coedge.edge_key())?;
        Ok(coedge.for_edge(edge))
    }

    fn note_tolerance(&mut self, target: provenance::DraftEntity, from: f64, to: f64) {
        if from != to {
            self.tolerances.push(provenance::PendingTolerance {
                target,
                from,
                to,
                reason: None,
            });
        }
    }

    fn tolerance_reason(&mut self, reason: crate::part::Reason) -> Result<(), OperationError> {
        match self.tolerances.last_mut() {
            Some(event) => {
                event.reason = Some(reason);
                Ok(())
            }
            None => self.operation.fail(ContextError::Inconsistent.into()),
        }
    }

    /// Attaches a working record's origins without publishing a source from this version.
    pub fn add_local_source(
        &mut self,
        target: BatchEntity,
        entity: Entity,
    ) -> Result<(), OperationError> {
        let source = self.operation.part()?.local_source(entity)?;
        self.add_source(target, source)
    }

    /// Records a working record as one that `target` continues, as
    /// [`add_continuation`](Self::add_continuation) does, without publishing a source from this
    /// version.
    pub fn add_local_continuation(
        &mut self,
        target: BatchEntity,
        entity: Entity,
    ) -> Result<(), OperationError> {
        let source = self.operation.part()?.local_source(entity)?;
        self.add_continuation(target, source)
    }

    /// Records `source`, a record of this or a committed part, as an origin of `target`, which the
    /// [`OperationReport`] then lists.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `target` is from another batch or was removed, and [`OperationError::UnacceptedSource`]
    /// where `source` comes from another operation that has not committed.
    pub fn add_source(
        &mut self,
        target: BatchEntity,
        source: SourceEntity,
    ) -> Result<(), OperationError> {
        self.add_origin(target, source, false)
    }

    /// Records `source`, as [`add_source`](Self::add_source) does, as a record that `target`
    /// continues: a piece of it, or it trimmed, moved or joined with others. A record of the
    /// operation's input part keeps its identity in the target or, where it has several
    /// continuations or the target continues several records, leads to theirs.
    ///
    /// # Errors
    ///
    /// As [`add_source`](Self::add_source).
    pub fn add_continuation(
        &mut self,
        target: BatchEntity,
        source: SourceEntity,
    ) -> Result<(), OperationError> {
        let continues = !source.contribution_only;
        self.add_origin(target, source, continues)
    }

    fn add_origin(
        &mut self,
        target: BatchEntity,
        source: SourceEntity,
        continues: bool,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let valid = match target {
            BatchEntity::Vertex(reference) => self.vertex_input(reference).map(|_| ()),
            BatchEntity::Curve(reference) => self.curve_input(reference).map(|_| ()),
            BatchEntity::Surface(reference) => self.surface_input(reference).map(|_| ()),
            BatchEntity::Edge(reference) => self.edge_input(reference).map(|_| ()),
            BatchEntity::Face(reference) => self.face_input(reference).map(|_| ()),
            BatchEntity::Body(reference) => self.body_input(reference).map(|_| ()),
            BatchEntity::Sheet(reference) => self.owner_input(reference).map(|_| ()),
            BatchEntity::Wireframe(reference) => self.owner_input(reference).map(|_| ()),
            BatchEntity::Shell(reference) => self.shell_input(reference).map(|_| ()),
        };
        if let Err(error) = valid {
            return self.operation.fail(error);
        }
        if let Err(error) = self.operation.check_source_context(&source.context) {
            return self.operation.fail(error);
        }
        self.sources
            .entry(target.draft())
            .or_default()
            .push((source, continues));
        Ok(())
    }

    /// Sets the part's colour, or clears it with `None`.
    pub fn set_colour(&mut self, colour: Option<Colour>) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.operation.part() {
            return self.operation.fail(error);
        }
        self.metadata.colour = Some(colour);
        Ok(())
    }

    /// Sets the part's name.
    pub fn set_name(&mut self, name: String) -> Result<(), OperationError> {
        self.operation.part()?;
        self.submitted = true;
        self.metadata.name = Some(name);
        Ok(())
    }

    /// Sets the program that wrote the file the part was read from.
    pub fn set_program(&mut self, program: String) -> Result<(), OperationError> {
        self.operation.part()?;
        self.submitted = true;
        self.metadata.program = Some(program);
        Ok(())
    }

    /// Sets which owners make up the part.
    ///
    /// # Errors
    ///
    /// [`OperationError::UnknownProductMember`] where a member is an identity the part's history
    /// never gave out.
    pub fn set_product(&mut self, product: Product) -> Result<(), OperationError> {
        let part = self.operation.part()?;
        if !part.knows_members(&product) {
            return self.operation.fail(OperationError::UnknownProductMember);
        }
        self.submitted = true;
        self.metadata.product = Some(product);
        Ok(())
    }

    /// Copies the boundary loops and their pcurves into an editable draft. Use face_input for
    /// inspection.
    pub(super) fn face_draft(&self, face: &Arc<Face>, colour: Option<Colour>) -> FaceDraft {
        let loops = face
            .loops
            .iter()
            .map(|row| {
                row.iter()
                    .map(|coedge| {
                        coedge
                            .clone()
                            .with_edge(self.reference(DraftId::Existing(coedge.edge.key.cast())))
                    })
                    .collect()
            })
            .collect();
        self.face_draft_with_loops(face, colour, loops)
    }

    /// Uses the supplied boundary and copies the stored face's remaining inputs into an editable
    /// draft.
    fn face_draft_with_loops(
        &self,
        face: &Arc<Face>,
        colour: Option<Colour>,
        loops: Vec<Vec<Coedge<BatchRef<Edge>>>>,
    ) -> FaceDraft {
        FaceDraft {
            surface: self.reference(DraftId::Existing(face.surface.key.cast())),
            placement: face.placement_local,
            same_sense: face.same_sense,
            loops,
            tolerance: face.tolerance,
            maximum: face.maximum,
            colour,
            original: Some(face.clone()),
            affected: FaceAffected::default(),
        }
    }

    /// Copies the ordered face membership into an editable draft. Use shell_input for inspection.
    pub(super) fn shell_draft(&self, shell: &Shell) -> ShellDraft {
        ShellDraft {
            contents: match shell.contents() {
                ShellContents::Faces(faces) => ShellContents::Faces(
                    faces
                        .iter()
                        .map(|f| self.reference(DraftId::Existing(f.key.cast())))
                        .collect(),
                ),
                ShellContents::Wire(edges) => ShellContents::Wire(
                    edges
                        .iter()
                        .map(|e| self.reference(DraftId::Existing(e.key.cast())))
                        .collect(),
                ),
                ShellContents::Point(vertex) => {
                    ShellContents::Point(self.reference(DraftId::Existing(vertex.key.cast())))
                }
            },
            affected: ShellAffected::default(),
        }
    }

    fn face_input(
        &self,
        reference: BatchRef<Face>,
    ) -> Result<Input<'_, FaceDraft, Arc<Face>>, OperationError> {
        self.input(reference, &self.faces, |part, key| {
            part.geometry
                .faces
                .get(key.cast())
                .ok_or(part.missing(Entity::Face(key.cast())))
        })
    }

    /// Takes the pending draft or copies the stored face, using supplied loops in place of its
    /// boundary.
    fn take_face_draft(
        &mut self,
        reference: BatchRef<Face>,
        loops: Option<Vec<Vec<Coedge<BatchRef<Edge>>>>>,
    ) -> Result<FaceDraft, OperationError> {
        match self.face_input(reference)? {
            Input::Stored(record) => {
                let key = reference.id.existing().ok_or(OperationError::Removed)?;
                let colour = self
                    .metadata
                    .faces
                    .get(&reference.id)
                    .copied()
                    .unwrap_or(self.operation.part()?.own_face_colour(key));
                Ok(match loops {
                    Some(loops) => self.face_draft_with_loops(record, colour, loops),
                    None => self.face_draft(record, colour),
                })
            }
            Input::Pending(_) => {
                let mut draft = self
                    .faces
                    .get_mut(&reference.id)
                    .and_then(Option::take)
                    .ok_or(OperationError::Removed)?;
                if let Some(loops) = loops {
                    draft.loops = loops;
                }
                Ok(draft)
            }
        }
    }

    pub(super) fn shell_input(
        &self,
        reference: BatchRef<Shell>,
    ) -> Result<Input<'_, ShellDraft, Shell>, OperationError> {
        self.input(reference, &self.shells, |part, key| {
            part.shell_record(key.cast())
        })
    }

    /// Takes the pending draft for mutation, copying the stored shell only on its first edit.
    fn take_shell_draft(
        &mut self,
        reference: BatchRef<Shell>,
    ) -> Result<ShellDraft, OperationError> {
        match self.shell_input(reference)? {
            Input::Stored(record) => Ok(self.shell_draft(record)),
            Input::Pending(_) => self
                .shells
                .get_mut(&reference.id)
                .and_then(Option::take)
                .ok_or(OperationError::Removed),
        }
    }

    /// A reference in this batch to the existing face `key`, for this batch's commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such face, and [`OperationError::Removed`]
    /// where this batch removed it.
    pub fn face(&mut self, key: FaceKey) -> Result<BatchRef<Face>, OperationError> {
        let reference = self.reference(DraftId::Existing(key.cast()));
        match self.face_input(reference) {
            Ok(_) => {
                self.face_references.insert(reference.id);
                Ok(reference)
            }
            Err(error) => self.operation.fail(error),
        }
    }

    /// A reference in this batch to the existing shell `key`, for this batch's commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such shell, and [`OperationError::Removed`]
    /// where this batch removed it.
    pub fn shell(&mut self, key: ShellKey) -> Result<BatchRef<Shell>, OperationError> {
        let reference = self.reference(DraftId::Existing(key.cast()));
        match self.shell_input(reference) {
            Ok(_) => {
                self.shell_references.insert(reference.id);
                Ok(reference)
            }
            Err(error) => self.operation.fail(error),
        }
    }

    fn check_face(&self, face: &FaceDraft) -> Result<(), OperationError> {
        self.surface_input(face.surface)?;
        self.check_face_loops(&face.loops)
    }

    fn check_face_loops(
        &self,
        loops: &[Vec<Coedge<BatchRef<Edge>>>],
    ) -> Result<(), OperationError> {
        loops.iter().enumerate().try_for_each(|(row, coedges)| {
            crate::part::input::check_loop_ends(
                row,
                coedges.iter().map(|coedge| {
                    let ends = match self.edge_input(coedge.edge)? {
                        Input::Pending(draft) => draft.ends.map(|end| end.id),
                        Input::Stored(edge) => edge.ends().map(|key| DraftId::Existing(key.cast())),
                    };
                    Ok([
                        ends[usize::from(coedge.reversed)],
                        ends[usize::from(!coedge.reversed)],
                    ])
                }),
            )
        })
    }

    /// Adds a face: the area of `surface` inside `loops`, with its normal along the surface's where
    /// `same_sense` is true. Each loop is a list of coedges joined end to end.
    ///
    /// `placement` places the geometry in the part, and must be finite and rigid. `tolerance` is in
    /// millimetres.
    ///
    /// # Errors
    ///
    /// [`OperationError::InvalidPlacement`] where the placement is not finite and rigid,
    /// [`PartError::Tolerance`](crate::part::PartError::Tolerance) where the tolerance is not one,
    /// [`PartError::EmptyLoop`](crate::part::PartError::EmptyLoop) or
    /// [`PartError::Unjoined`](crate::part::PartError::Unjoined) where a loop is empty or its
    /// coedges do not join, and [`ForeignBatch`](OperationError::ForeignBatch) or
    /// [`Removed`](OperationError::Removed) where a reference is from another batch or was removed.
    pub fn add_face(
        &mut self,
        surface: BatchRef<Surface>,
        placement: impl TryInto<golf_spaces::Rigid<crate::geometry::Isometry<3>>>,
        same_sense: bool,
        loops: Vec<Vec<Coedge<BatchRef<Edge>>>>,
        tolerance: f64,
    ) -> Result<BatchRef<Face>, OperationError> {
        self.submitted = true;
        let placement = match crate::part::input::canonical_input_frame(tolerance, placement) {
            Ok(placement) => placement,
            Err(error) => return self.operation.fail(error),
        };
        let draft = FaceDraft {
            surface,
            placement,
            same_sense,
            loops,
            tolerance,
            maximum: false,
            colour: None,
            original: None,
            affected: FaceAffected::ALL,
        };
        if let Err(error) = self.check_face(&draft) {
            return self.operation.fail(error);
        }
        let id = match self.added_id() {
            Ok(id) => id,
            Err(error) => return self.operation.fail(error),
        };
        self.faces.insert(id, Some(draft));
        self.face_references.insert(id);
        self.frames.tag(BatchEntity::Face(self.reference(id)));
        Ok(self.reference(id))
    }

    /// Sets the face's own colour, or clears it with `None`.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record.
    pub fn set_face_colour(
        &mut self,
        reference: BatchRef<Face>,
        colour: Option<Colour>,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.face_input(reference) {
            return self.operation.fail(error);
        }
        if let Some(Some(draft)) = self.faces.get_mut(&reference.id) {
            draft.colour = colour;
        } else {
            self.metadata.faces.insert(reference.id, colour);
        }
        Ok(())
    }

    /// Sets the marks of the face, in order, replacing any it has; none removes them. The marks are
    /// in the face's surface's parameters as the face has it when the batch is materialized. A
    /// mark of the part that no face holds afterwards is removed.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or was removed. Materializing fails with
    /// [`OperationError::Access`] where an input names a mark the part does not have, and
    /// [`OperationError::RepeatedMark`] where inputs keep or continue one mark twice.
    pub fn set_face_marks(
        &mut self,
        reference: BatchRef<Face>,
        marks: Vec<MarkInput>,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.face_input(reference) {
            return self.operation.fail(error);
        }
        self.metadata.marks.insert(reference.id, marks);
        Ok(())
    }

    /// Adds `profile` to the part. Its key is in the [`BatchResult`]'s
    /// [`profiles`](BatchResult::profiles) at the index this returns.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure.
    pub fn add_profile(&mut self, profile: Profile) -> Result<usize, OperationError> {
        self.operation.part()?;
        self.submitted = true;
        self.metadata.profiles.push(ProfileEdit::Add(profile));
        Ok(self.profile_count() - 1)
    }

    /// Replaces the part's profile `key` with `profile`, which keeps the key and its identity. The
    /// key is in the [`BatchResult`]'s [`profiles`](BatchResult::profiles) at the index this returns.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such profile.
    pub fn replace_profile(
        &mut self,
        key: ProfileKey,
        profile: Profile,
    ) -> Result<usize, OperationError> {
        if let Err(error) = self.operation.part()?.profile(key) {
            return self.operation.fail(error.into());
        }
        self.submitted = true;
        self.metadata
            .profiles
            .push(ProfileEdit::Replace(key, profile));
        Ok(self.profile_count() - 1)
    }

    /// Removes the part's profile `key`.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such profile.
    pub fn remove_profile(&mut self, key: ProfileKey) -> Result<(), OperationError> {
        if let Err(error) = self.operation.part()?.profile(key) {
            return self.operation.fail(error.into());
        }
        self.submitted = true;
        self.metadata.profiles.push(ProfileEdit::Remove(key));
        Ok(())
    }

    fn profile_count(&self) -> usize {
        self.metadata
            .profiles
            .iter()
            .filter(|edit| !matches!(edit, ProfileEdit::Remove(_)))
            .count()
    }

    /// Adds `thread` to the part on the faces `faces` name, in place of its own
    /// [`faces`](ThreadNote::faces), made from `sources`: threads of this part or of committed parts,
    /// each of which then leads to it. A face the batch replaces one for one is followed, and one it
    /// removes is left out. The new key is in the [`BatchResult`]'s
    /// [`threads`](BatchResult::threads) at the index this returns.
    ///
    /// # Errors
    ///
    /// [`OperationError::ThreadFaces`] where `faces` is empty, and
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// a reference is from another batch or was removed.
    pub fn add_thread(
        &mut self,
        thread: ThreadNote,
        faces: &[BatchRef<Face>],
        sources: Vec<SourceEntity>,
    ) -> Result<usize, OperationError> {
        let checked = match faces.is_empty() {
            true => Err(OperationError::ThreadFaces),
            false => faces
                .iter()
                .try_for_each(|&face| self.face_input(face).map(|_| ())),
        };
        if let Err(error) = checked {
            return self.operation.fail(error);
        }
        self.submitted = true;
        let faces = faces.iter().map(|face| face.id).collect();
        self.metadata
            .threads
            .push(ThreadEdit::Add(thread, faces, sources));
        Ok(self.thread_count() - 1)
    }

    /// Replaces the part's thread `key` with `thread`, which keeps the key and its identity. Its
    /// faces are keys of the part before this batch; a face the batch replaces one for one is
    /// followed, and one it removes is left out. The key is in the [`BatchResult`]'s
    /// [`threads`](BatchResult::threads) at the index this returns.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such thread or a face is not a face of the
    /// part.
    pub fn replace_thread(
        &mut self,
        key: ThreadKey,
        thread: ThreadNote,
    ) -> Result<usize, OperationError> {
        let checked = self
            .operation
            .part()?
            .thread(key)
            .map_err(OperationError::from)
            .and_then(|_| self.thread_faces(&thread));
        if let Err(error) = checked {
            return self.operation.fail(error);
        }
        self.submitted = true;
        self.metadata.threads.push(ThreadEdit::Replace(key, thread));
        Ok(self.thread_count() - 1)
    }

    /// Removes the part's thread `key`.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such thread.
    pub fn remove_thread(&mut self, key: ThreadKey) -> Result<(), OperationError> {
        if let Err(error) = self.operation.part()?.thread(key) {
            return self.operation.fail(error.into());
        }
        self.submitted = true;
        self.metadata.threads.push(ThreadEdit::Remove(key));
        Ok(())
    }

    fn thread_faces(&self, thread: &ThreadNote) -> Result<(), OperationError> {
        let part = self.operation.part()?;
        thread
            .faces
            .iter()
            .try_for_each(|&face| part.face_record(face).map(|_| ()))
            .map_err(OperationError::from)
    }

    /// Adds `note` to the part on the faces `faces` name, in place of its own
    /// [`faces`](FaceNote::faces), made from `sources`: face notes of this part or of committed
    /// parts, each of which then leads to it. A face the batch replaces one for one is followed,
    /// and one it removes is left out. The new key is in the [`BatchResult`]'s
    /// [`face_notes`](BatchResult::face_notes) at the index this returns.
    ///
    /// # Errors
    ///
    /// [`OperationError::FaceNoteFaces`] where `faces` is empty, and
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// a reference is from another batch or was removed.
    pub fn add_face_note(
        &mut self,
        note: FaceNote,
        faces: &[BatchRef<Face>],
        sources: Vec<SourceEntity>,
    ) -> Result<usize, OperationError> {
        let checked = match faces.is_empty() {
            true => Err(OperationError::FaceNoteFaces),
            false => faces
                .iter()
                .try_for_each(|&face| self.face_input(face).map(|_| ())),
        };
        if let Err(error) = checked {
            return self.operation.fail(error);
        }
        self.submitted = true;
        let faces = faces.iter().map(|face| face.id).collect();
        self.metadata
            .face_notes
            .push(FaceNoteEdit::Add(note, faces, sources));
        Ok(self
            .metadata
            .face_notes
            .iter()
            .filter(|edit| matches!(edit, FaceNoteEdit::Add(..)))
            .count()
            - 1)
    }

    /// Replaces the part's face note `key` with `note`, which keeps the key and its identity. Its
    /// faces are keys of the part before this batch, followed as
    /// [`replace_thread`](Self::replace_thread) follows a thread's.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such note or a face is not a face of the
    /// part.
    pub fn replace_face_note(
        &mut self,
        key: FaceNoteKey,
        note: FaceNote,
    ) -> Result<(), OperationError> {
        let checked = self.operation.part().and_then(|part| {
            part.face_note(key)?;
            note.faces
                .iter()
                .try_for_each(|&face| part.face_record(face).map(|_| ()))
                .map_err(OperationError::from)
        });
        if let Err(error) = checked {
            return self.operation.fail(error);
        }
        self.submitted = true;
        self.metadata
            .face_notes
            .push(FaceNoteEdit::Replace(key, note));
        Ok(())
    }

    /// Removes the part's face note `key`.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such note.
    pub fn remove_face_note(&mut self, key: FaceNoteKey) -> Result<(), OperationError> {
        if let Err(error) = self.operation.part()?.face_note(key) {
            return self.operation.fail(error.into());
        }
        self.submitted = true;
        self.metadata.face_notes.push(FaceNoteEdit::Remove(key));
        Ok(())
    }

    fn thread_count(&self) -> usize {
        self.metadata
            .threads
            .iter()
            .filter(|edit| !matches!(edit, ThreadEdit::Remove(_)))
            .count()
    }

    /// Sets the face's [tolerance](crate::part#terms), and whether it is a maximum, recorded in the
    /// [`OperationReport`] with no [`Reason`](crate::part::Reason).
    ///
    /// `tolerance` is in millimetres. `maximum` marks it as a known bound on how far the record's
    /// geometry is off, which readers use as it is rather than widening it.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record, and
    /// [`PartError::Tolerance`](crate::part::PartError::Tolerance) where `tolerance` is negative,
    /// infinite or NaN.
    pub fn set_face_tolerance(
        &mut self,
        reference: BatchRef<Face>,
        tolerance: f64,
        maximum: bool,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let mut face = match self.take_face_draft(reference, None) {
            Ok(face) => face,
            Err(error) => return self.operation.fail(error),
        };
        if let Err(error) = crate::part::input::check_tolerance(tolerance) {
            return self.operation.fail(error.into());
        }
        self.note_tolerance(
            provenance::DraftEntity::Face(reference.id),
            face.tolerance,
            tolerance,
        );
        face.affected.tolerance |= face.tolerance != tolerance;
        face.tolerance = tolerance;
        face.maximum = maximum;
        self.faces.insert(reference.id, Some(face));
        Ok(())
    }

    /// Raises the face's [tolerance](crate::part#terms) to `to` millimetres for `reason`, recorded
    /// in the [`OperationReport`]. A value no larger than the current tolerance changes nothing.
    /// Whether the tolerance is a maximum is kept.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record, and
    /// [`PartError::Tolerance`](crate::part::PartError::Tolerance) where `to` is negative, infinite
    /// or NaN.
    pub fn raise_face_tolerance(
        &mut self,
        reference: BatchRef<Face>,
        to: f64,
        reason: crate::part::Reason,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let (current, maximum) = match self.face_input(reference) {
            Ok(Input::Pending(draft)) => (draft.tolerance, draft.maximum),
            Ok(Input::Stored(record)) => (record.tolerance, record.maximum),
            Err(error) => return self.operation.fail(error),
        };
        if let Err(error) = crate::part::input::check_tolerance(to) {
            return self.operation.fail(error.into());
        }
        if to <= current {
            return Ok(());
        }
        self.set_face_tolerance(reference, to, maximum)?;
        self.tolerance_reason(reason)
    }

    /// Puts the face on `surface`, with its normal along the surface's where `same_sense` is true.
    /// The face keeps its loops. `placement` places the geometry in the part, and must be finite
    /// and rigid.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record or `surface`'s, and
    /// [`OperationError::InvalidPlacement`] where the placement is not finite and rigid.
    pub fn set_face_surface(
        &mut self,
        reference: BatchRef<Face>,
        surface: BatchRef<Surface>,
        placement: impl TryInto<golf_spaces::Rigid<crate::geometry::Isometry<3>>>,
        same_sense: bool,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let mut face = match self.take_face_draft(reference, None) {
            Ok(face) => face,
            Err(error) => return self.operation.fail(error),
        };
        face.affected.surface |= face.surface != surface;
        let placement = match crate::part::input::canonical_input_frame(face.tolerance, placement) {
            Ok(placement) => placement,
            Err(error) => return self.operation.fail(error),
        };
        face.affected.placement |= face.placement != placement;
        face.affected.orientation |= face.same_sense != same_sense;
        face.surface = surface;
        face.placement = placement;
        face.same_sense = same_sense;
        if let Err(error) = self.surface_input(surface) {
            return self.operation.fail(error);
        }
        self.faces.insert(reference.id, Some(face));
        Ok(())
    }

    /// Replaces the face's loops. Each loop is a list of coedges joined end to end.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record or a coedge's edge's, and
    /// [`PartError::EmptyLoop`](crate::part::PartError::EmptyLoop) or
    /// [`PartError::Unjoined`](crate::part::PartError::Unjoined) where a loop is empty or its
    /// coedges do not join.
    pub fn set_face_loops(
        &mut self,
        reference: BatchRef<Face>,
        loops: Vec<Vec<Coedge<BatchRef<Edge>>>>,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let mut face = match self.take_face_draft(reference, Some(loops)) {
            Ok(face) => face,
            Err(error) => return self.operation.fail(error),
        };
        face.affected.loops = true;
        if let Err(error) = self.check_face_loops(&face.loops) {
            return self.operation.fail(error);
        }
        self.faces.insert(reference.id, Some(face));
        Ok(())
    }

    /// Removes the face when the batch is materialized.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record. [`Batch::materialize`]
    /// fails with [`OperationError::RemovedMember`] if a record the batch keeps still uses it.
    pub fn remove_face(&mut self, reference: BatchRef<Face>) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.face_input(reference) {
            return self.operation.fail(error);
        }
        self.faces.insert(reference.id, None);
        Ok(())
    }

    fn body_input(
        &self,
        reference: BatchRef<Body>,
    ) -> Result<Input<'_, owners::OwnerDraft, Body>, OperationError> {
        self.owner_input(reference)
    }

    /// A reference in this batch to the existing body `key`, for this batch's commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such body, and [`OperationError::Removed`]
    /// where this batch removed it.
    pub fn body(&mut self, key: BodyKey) -> Result<BatchRef<Body>, OperationError> {
        match self.owner(Owner::Body(key))? {
            owners::BatchOwner::Body(reference) => Ok(reference),
            _ => self.operation.fail(ContextError::Inconsistent.into()),
        }
    }

    /// Adds a body: the space inside the closed shell `bounding` and outside each shell of `voids`,
    /// with `colour` or none.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// a shell reference is from another batch or was removed, and
    /// [`OperationError::RepeatedBodyShell`] where a shell is listed twice.
    pub fn add_body(
        &mut self,
        bounding: BatchRef<Shell>,
        voids: Vec<BatchRef<Shell>>,
        colour: Option<Colour>,
    ) -> Result<BatchRef<Body>, OperationError> {
        self.add_owner(bounding, voids, colour)
    }

    /// Replaces the body's bounding shell and void shells.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record or a shell's, and
    /// [`OperationError::RepeatedBodyShell`] where a shell is listed twice.
    pub fn set_body_shells(
        &mut self,
        reference: BatchRef<Body>,
        bounding: BatchRef<Shell>,
        voids: Vec<BatchRef<Shell>>,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let colour = match self.body_input(reference) {
            Ok(Input::Stored(body)) => body.colour,
            Ok(Input::Pending(body)) => body.colour,
            Err(error) => return self.operation.fail(error),
        };
        if let Err(error) = self.check_owner_shells(bounding, &voids) {
            return self.operation.fail(error);
        }
        self.bodies.drafts.insert(
            reference.id,
            Some(owners::OwnerDraft {
                bounding,
                voids,
                colour,
            }),
        );
        Ok(())
    }

    /// Sets the body's colour, or clears it with `None`.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record.
    pub fn set_body_colour(
        &mut self,
        reference: BatchRef<Body>,
        colour: Option<Colour>,
    ) -> Result<(), OperationError> {
        self.set_owner_colour_of(reference, colour)
    }

    /// Sets the placement of the body's records in the part.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record.
    pub fn set_body_placement(
        &mut self,
        reference: BatchRef<Body>,
        placement: BodyPlacement,
    ) -> Result<(), OperationError> {
        self.set_owner_placement_of(reference, placement)
    }

    /// Removes the body when the batch is materialized. Its shells are not removed with it.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record.
    pub fn remove_body(&mut self, reference: BatchRef<Body>) -> Result<(), OperationError> {
        self.remove_owner_of(reference)
    }

    /// Adds a shell of `faces`, joined at their edges.
    ///
    /// # Errors
    ///
    /// As [`add_shell_contents`](Self::add_shell_contents).
    pub fn add_shell(
        &mut self,
        faces: Vec<BatchRef<Face>>,
    ) -> Result<BatchRef<Shell>, OperationError> {
        self.add_shell_contents(ShellContents::Faces(faces))
    }

    fn check_shell_contents(&self, contents: &ShellInput) -> Result<(), OperationError> {
        self.operation.part()?;
        match contents {
            ShellContents::Faces(faces) => faces
                .iter()
                .try_for_each(|&f| self.face_input(f).map(|_| ())),
            ShellContents::Wire(edges) => edges
                .iter()
                .try_for_each(|&e| self.edge_input(e).map(|_| ())),
            ShellContents::Point(vertex) => self.vertex_input(*vertex).map(|_| ()),
        }
    }

    /// Adds a shell of faces, a wire of edges or one vertex.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// a reference in `contents` is from another batch or was removed. [`Batch::materialize`] fails
    /// with [`OperationError::InvalidWire`] where a wire's edges repeat or are not all joined.
    pub fn add_shell_contents(
        &mut self,
        contents: ShellInput,
    ) -> Result<BatchRef<Shell>, OperationError> {
        self.submitted = true;
        if let Err(error) = self.check_shell_contents(&contents) {
            return self.operation.fail(error);
        }
        let id = match self.added_id() {
            Ok(id) => id,
            Err(error) => return self.operation.fail(error),
        };
        self.shells.insert(
            id,
            Some(ShellDraft {
                contents,
                affected: ShellAffected {
                    membership: true,
                    ..Default::default()
                },
            }),
        );
        self.shell_references.insert(id);
        self.frames.tag(BatchEntity::Shell(self.reference(id)));
        Ok(self.reference(id))
    }

    /// Replaces the shell's contents with `faces`.
    ///
    /// # Errors
    ///
    /// As [`set_shell_contents`](Self::set_shell_contents).
    pub fn set_shell_faces(
        &mut self,
        reference: BatchRef<Shell>,
        faces: Vec<BatchRef<Face>>,
    ) -> Result<(), OperationError> {
        self.set_shell_contents(reference, ShellContents::Faces(faces))
    }

    /// Replaces the shell's contents with faces, a wire of edges or one vertex.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record, or a reference in
    /// `contents` is.
    pub fn set_shell_contents(
        &mut self,
        reference: BatchRef<Shell>,
        contents: ShellInput,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.check_shell_contents(&contents) {
            return self.operation.fail(error);
        }
        let mut draft = match self.take_shell_draft(reference) {
            Ok(shell) => shell,
            Err(error) => return self.operation.fail(error),
        };
        draft.affected.membership |= draft.contents != contents;
        draft.contents = contents;
        self.shells.insert(reference.id, Some(draft));
        Ok(())
    }

    /// Removes the shell when the batch is materialized.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record. [`Batch::materialize`]
    /// fails with [`OperationError::RemovedMember`] if a record the batch keeps still uses it.
    pub fn remove_shell(&mut self, reference: BatchRef<Shell>) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.shell_input(reference) {
            return self.operation.fail(error);
        }
        self.shells.insert(reference.id, None);
        Ok(())
    }

    /// Copies the curve, range and endpoint references into an editable draft. Use edge_input for
    /// inspection.
    pub(super) fn edge_draft(&self, edge: &Edge) -> EdgeDraft {
        EdgeDraft {
            curve: self.reference(DraftId::Existing(edge.curve.key.cast())),
            placement: edge.placement_local,
            range: edge.range,
            ends: edge
                .ends
                .each_ref()
                .map(|end| self.reference(DraftId::Existing(end.key.cast()))),
            tolerance: edge.tolerance,
            maximum: edge.maximum,
            affected: EdgeAffected::default(),
        }
    }

    fn edge_input(
        &self,
        reference: BatchRef<Edge>,
    ) -> Result<Input<'_, EdgeDraft, Edge>, OperationError> {
        self.input(reference, &self.edges, |part, key| {
            part.edge_record(key.cast())
        })
    }

    /// Takes the pending draft for mutation, copying the stored edge only on its first edit.
    fn take_edge_draft(&mut self, reference: BatchRef<Edge>) -> Result<EdgeDraft, OperationError> {
        match self.edge_input(reference)? {
            Input::Stored(record) => Ok(self.edge_draft(record)),
            Input::Pending(_) => self
                .edges
                .get_mut(&reference.id)
                .and_then(Option::take)
                .ok_or(OperationError::Removed),
        }
    }

    /// A reference in this batch to the existing edge `key`, for this batch's commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such edge, and [`OperationError::Removed`]
    /// where this batch removed it.
    pub fn edge(&mut self, key: EdgeKey) -> Result<BatchRef<Edge>, OperationError> {
        let reference = self.reference(DraftId::Existing(key.cast()));
        match self.edge_input(reference) {
            Ok(_) => {
                self.edge_references.insert(reference.id);
                Ok(reference)
            }
            Err(error) => self.operation.fail(error),
        }
    }

    fn check_edge(&self, edge: &EdgeDraft) -> Result<(), OperationError> {
        self.check_edge_ends(edge.ends)?;
        self.check_edge_curve(edge)
    }

    fn check_edge_ends(&self, ends: [BatchRef<Vertex>; 2]) -> Result<(), OperationError> {
        ends.into_iter()
            .try_for_each(|end| self.vertex_input(end).map(|_| ()))
    }

    fn check_edge_curve(&self, edge: &EdgeDraft) -> Result<(), OperationError> {
        let (span, period) = match self.curve_input(edge.curve)? {
            Input::Pending(CurveDraft::Free(curve)) | Input::Stored(StoredCurve::Free(curve)) => {
                (curve.span(), curve.period())
            }
            Input::Pending(CurveDraft::OnSurface {
                surface,
                pcurve,
                depth,
            }) => {
                self.curve_support_depth(*surface, *depth)?;
                (pcurve.span(), pcurve.curve().period())
            }
            Input::Stored(StoredCurve::OnSurface {
                surface,
                pcurve,
                depth,
                ..
            }) => {
                self.curve_support_depth(
                    self.reference(DraftId::Existing(surface.key.cast())),
                    Some(*depth),
                )?;
                (pcurve.span(), pcurve.curve().period())
            }
        };
        crate::geometry::check_parameter_range(span, period, edge.range)
            .map_err(crate::part::PartError::from)?;
        Ok(())
    }

    /// Adds an edge: the range `range` of `curve` from the vertex `ends[0]` to `ends[1]`.
    /// `placement` places the geometry in the part, and must be finite and rigid. `tolerance` is in
    /// millimetres.
    ///
    /// # Errors
    ///
    /// [`OperationError::InvalidPlacement`] where the placement is not finite and rigid,
    /// [`PartError::Tolerance`](crate::part::PartError::Tolerance) where the tolerance is not one,
    /// [`PartError::Geometry`](crate::part::PartError::Geometry) where the range does not increase
    /// or leaves the curve, and [`ForeignBatch`](OperationError::ForeignBatch) or
    /// [`Removed`](OperationError::Removed) where a reference is from another batch or was removed.
    pub fn add_edge(
        &mut self,
        curve: BatchRef<StoredCurve>,
        placement: impl TryInto<golf_spaces::Rigid<crate::geometry::Isometry<3>>>,
        range: (Umm, Umm),
        ends: [BatchRef<Vertex>; 2],
        tolerance: f64,
    ) -> Result<BatchRef<Edge>, OperationError> {
        self.submitted = true;
        let placement = match crate::part::input::canonical_input_frame(tolerance, placement) {
            Ok(placement) => placement,
            Err(error) => return self.operation.fail(error),
        };
        let draft = EdgeDraft {
            curve,
            placement,
            range,
            ends,
            tolerance,
            maximum: false,
            affected: EdgeAffected::default(),
        };
        if let Err(error) = self.check_edge(&draft) {
            return self.operation.fail(error);
        }
        let id = match self.added_id() {
            Ok(id) => id,
            Err(error) => return self.operation.fail(error),
        };
        self.edges.insert(id, Some(draft));
        self.edge_references.insert(id);
        self.frames.tag(BatchEntity::Edge(self.reference(id)));
        Ok(self.reference(id))
    }

    /// Sets the edge's start and end vertices.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record or an end's.
    pub fn set_edge_ends(
        &mut self,
        reference: BatchRef<Edge>,
        ends: [BatchRef<Vertex>; 2],
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let mut draft = match self.take_edge_draft(reference) {
            Ok(draft) => draft,
            Err(error) => return self.operation.fail(error),
        };
        draft.affected.vertices |= draft.ends != ends;
        draft.ends = ends;
        if let Err(error) = self.check_edge_ends(ends) {
            return self.operation.fail(error);
        }
        self.edges.insert(reference.id, Some(draft));
        Ok(())
    }

    /// Sets the edge's [tolerance](crate::part#terms), and whether it is a maximum, recorded in the
    /// [`OperationReport`] with no [`Reason`](crate::part::Reason).
    ///
    /// `tolerance` is in millimetres. `maximum` marks it as a known bound on how far the record's
    /// geometry is off, which readers use as it is rather than widening it.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record, and
    /// [`PartError::Tolerance`](crate::part::PartError::Tolerance) where `tolerance` is negative,
    /// infinite or NaN.
    pub fn set_edge_tolerance(
        &mut self,
        reference: BatchRef<Edge>,
        tolerance: f64,
        maximum: bool,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let mut edge = match self.take_edge_draft(reference) {
            Ok(edge) => edge,
            Err(error) => return self.operation.fail(error),
        };
        if let Err(error) = crate::part::input::check_tolerance(tolerance) {
            return self.operation.fail(error.into());
        }
        self.note_tolerance(
            provenance::DraftEntity::Edge(reference.id),
            edge.tolerance,
            tolerance,
        );
        edge.affected.tolerance |= edge.tolerance != tolerance;
        edge.tolerance = tolerance;
        edge.maximum = maximum;
        self.edges.insert(reference.id, Some(edge));
        Ok(())
    }

    /// Raises the edge's [tolerance](crate::part#terms) to `to` millimetres for `reason`, recorded
    /// in the [`OperationReport`]. A value no larger than the current tolerance changes nothing.
    /// Whether the tolerance is a maximum is kept.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record, and
    /// [`PartError::Tolerance`](crate::part::PartError::Tolerance) where `to` is negative, infinite
    /// or NaN.
    pub fn raise_edge_tolerance(
        &mut self,
        reference: BatchRef<Edge>,
        to: f64,
        reason: crate::part::Reason,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let (current, maximum) = match self.edge_input(reference) {
            Ok(Input::Pending(draft)) => (draft.tolerance, draft.maximum),
            Ok(Input::Stored(record)) => (record.tolerance, record.maximum),
            Err(error) => return self.operation.fail(error),
        };
        if let Err(error) = crate::part::input::check_tolerance(to) {
            return self.operation.fail(error.into());
        }
        if to <= current {
            return Ok(());
        }
        self.set_edge_tolerance(reference, to, maximum)?;
        self.tolerance_reason(reason)
    }

    /// Puts the edge on the range `range` of `curve`. The edge keeps its vertices. `placement`
    /// places the geometry in the part, and must be finite and rigid.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record or `curve`'s,
    /// [`OperationError::InvalidPlacement`] where the placement is not finite and rigid, and
    /// [`PartError::Geometry`](crate::part::PartError::Geometry) where the range does not increase
    /// or leaves the curve.
    pub fn set_edge_curve(
        &mut self,
        reference: BatchRef<Edge>,
        curve: BatchRef<StoredCurve>,
        placement: impl TryInto<golf_spaces::Rigid<crate::geometry::Isometry<3>>>,
        range: (Umm, Umm),
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let mut edge = match self.take_edge_draft(reference) {
            Ok(edge) => edge,
            Err(error) => return self.operation.fail(error),
        };
        edge.affected.curve |= edge.curve != curve;
        edge.affected.range |= edge.range != range;
        let placement = match crate::part::input::canonical_input_frame(edge.tolerance, placement) {
            Ok(placement) => placement,
            Err(error) => return self.operation.fail(error),
        };
        edge.affected.placement |= edge.placement != placement;
        edge.curve = curve;
        edge.placement = placement;
        edge.range = range;
        if let Err(error) = self.check_edge_curve(&edge) {
            return self.operation.fail(error);
        }
        self.edges.insert(reference.id, Some(edge));
        Ok(())
    }

    /// Removes the edge when the batch is materialized.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record. [`Batch::materialize`]
    /// fails with [`OperationError::RemovedMember`] if a record the batch keeps still uses it.
    pub fn remove_edge(&mut self, reference: BatchRef<Edge>) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.edge_input(reference) {
            return self.operation.fail(error);
        }
        self.edges.insert(reference.id, None);
        Ok(())
    }
    pub(super) fn added_id(&mut self) -> Result<DraftId, OperationError> {
        let id = DraftId::Added(self.added);
        self.added = self.added.checked_add(1).ok_or(ContextError::Exhausted)?;
        Ok(id)
    }

    pub(super) fn surface_input(
        &self,
        reference: BatchRef<Surface>,
    ) -> Result<&Arc<Surface>, OperationError> {
        match self.input(reference, &self.surfaces, |part, key| {
            part.geometry
                .surfaces
                .get(key.cast())
                .ok_or(part.missing(Entity::Surface(key.cast())))
        })? {
            Input::Pending(surface) | Input::Stored(surface) => Ok(surface),
        }
    }

    fn curve_input(
        &self,
        reference: BatchRef<StoredCurve>,
    ) -> Result<Input<'_, CurveDraft, StoredCurve>, OperationError> {
        self.input(reference, &self.curves, |part, key| part.curve(key.cast()))
    }

    /// A reference in this batch to the existing surface `key`, for this batch's commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such surface, and
    /// [`OperationError::Removed`] where this batch removed it.
    pub fn surface(&mut self, key: SurfaceKey) -> Result<BatchRef<Surface>, OperationError> {
        let reference = self.reference(DraftId::Existing(key.cast()));
        match self.surface_input(reference) {
            Ok(_) => {
                self.surface_references.insert(reference.id);
                Ok(reference)
            }
            Err(error) => self.operation.fail(error),
        }
    }

    /// A reference in this batch to the existing curve `key`, for this batch's commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such curve, and [`OperationError::Removed`]
    /// where this batch removed it.
    pub fn curve(&mut self, key: CurveKey) -> Result<BatchRef<StoredCurve>, OperationError> {
        let reference = self.reference(DraftId::Existing(key.cast()));
        match self.curve_input(reference) {
            Ok(_) => {
                self.curve_references.insert(reference.id);
                Ok(reference)
            }
            Err(error) => self.operation.fail(error),
        }
    }

    /// Adds `surface` and gives a reference to it. A surface this batch or the part already holds,
    /// the same [`Arc`], gives the reference to the one held, and adds no record. An equal surface
    /// in another [`Arc`] is a new record.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, or [`OperationError::Context`].
    pub fn add_surface(
        &mut self,
        surface: Arc<Surface>,
    ) -> Result<BatchRef<Surface>, OperationError> {
        self.submitted = true;
        let derived = match self.operation.part().and_then(|part| Ok(part.derived()?)) {
            Ok(derived) => derived,
            Err(error) => return self.operation.fail(error),
        };
        let address = Arc::as_ptr(&surface) as usize;
        let existing = self.registration.surfaces(address).next().or_else(|| {
            derived
                .registration
                .surfaces(address)
                .find(|key| !self.surfaces.contains_key(&DraftId::Existing(*key)))
                .map(DraftId::Existing)
        });
        if let Some(id) = existing {
            self.surface_references.insert(id);
            return Ok(self.reference(id));
        }
        let id = match self.added_id() {
            Ok(id) => id,
            Err(error) => return self.operation.fail(error),
        };
        self.surfaces.insert(id, Some(surface));
        self.registration.surface(id, Some(address));
        self.surface_references.insert(id);
        Ok(self.reference(id))
    }

    /// Replaces the surface's geometry with `surface`. A curve on it must be replaced or removed in
    /// the same batch.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record. [`Batch::materialize`]
    /// fails with [`OperationError::UnhandledSurfaceCurves`] where a curve on the surface is left
    /// as it was.
    pub fn replace_surface(
        &mut self,
        reference: BatchRef<Surface>,
        surface: Arc<Surface>,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.surface_input(reference) {
            return self.operation.fail(error);
        }
        let address = Arc::as_ptr(&surface) as usize;
        self.surfaces.insert(reference.id, Some(surface));
        self.registration.surface(reference.id, Some(address));
        self.refresh_curve_registration(reference.id);
        Ok(())
    }

    /// Removes the surface when the batch is materialized.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record. [`Batch::materialize`]
    /// fails with [`OperationError::RemovedMember`] if a record the batch keeps still uses it.
    pub fn remove_surface(&mut self, reference: BatchRef<Surface>) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.surface_input(reference) {
            return self.operation.fail(error);
        }
        self.surfaces.insert(reference.id, None);
        self.registration.surface(reference.id, None);
        self.refresh_curve_registration(reference.id);
        Ok(())
    }

    fn add_curve_draft(
        &mut self,
        draft: CurveDraft,
    ) -> Result<BatchRef<StoredCurve>, OperationError> {
        let derived = self.operation.part()?.derived()?;
        if let Some(id) = self.registered_curve(&draft, &derived.registration) {
            self.curve_references.insert(id);
            return Ok(self.reference(id));
        }
        let id = self.added_id()?;
        let identity = self.curve_identity(&draft);
        self.curves.insert(id, Some(draft));
        self.registration.curve(id, identity);
        self.curve_references.insert(id);
        Ok(self.reference(id))
    }

    /// Adds a curve that lies on no surface and gives a reference to it. A curve this batch or the
    /// part already holds, the same [`Arc`], gives the reference to the one held, and adds no
    /// record. An equal curve in another [`Arc`] is a new record.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, or [`OperationError::Context`].
    pub fn add_free_curve(
        &mut self,
        curve: Arc<Curve>,
    ) -> Result<BatchRef<StoredCurve>, OperationError> {
        self.submitted = true;
        match self.add_curve_draft(CurveDraft::Free(curve)) {
            Ok(reference) => Ok(reference),
            Err(error) => self.operation.fail(error),
        }
    }

    /// Adds a curve given by a pcurve on `surface` and gives a reference to it. A curve this batch
    /// or the part already holds with the same pcurve (the same [`Arc`]) on the same surface gives
    /// the reference to the one held, and adds no record.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `surface` is from another batch or was removed, and
    /// [`PartError::Geometry`](crate::part::PartError::Geometry) where the pcurve's parameter does
    /// not start at 0 or the curve would be nested deeper than
    /// [`MAX_DEPTH`](crate::geometry::MAX_DEPTH).
    pub fn add_surface_curve(
        &mut self,
        surface: BatchRef<Surface>,
        pcurve: Arc<Pcurve>,
    ) -> Result<BatchRef<StoredCurve>, OperationError> {
        self.add_supported_curve(surface, pcurve, None)
    }

    /// Adds a curve given by a pcurve on `surface`, as
    /// [`add_surface_curve`](Self::add_surface_curve), with the nesting depth `depth` rather than
    /// one more than the surface's, as when reading saved records.
    ///
    /// # Errors
    ///
    /// As [`add_surface_curve`](Self::add_surface_curve), and
    /// [`PartError::Geometry`](crate::part::PartError::Geometry) where `depth` is not more than
    /// the surface's.
    pub fn add_surface_curve_at_depth(
        &mut self,
        surface: BatchRef<Surface>,
        pcurve: Arc<Pcurve>,
        depth: u8,
    ) -> Result<BatchRef<StoredCurve>, OperationError> {
        self.add_supported_curve(surface, pcurve, Some(depth))
    }

    fn add_supported_curve(
        &mut self,
        surface: BatchRef<Surface>,
        pcurve: Arc<Pcurve>,
        depth: Option<u8>,
    ) -> Result<BatchRef<StoredCurve>, OperationError> {
        self.submitted = true;
        if pcurve.origin() != 0. {
            return self.operation.fail(
                crate::part::PartError::Geometry(crate::geometry::GeometryError::Start(
                    pcurve.origin(),
                ))
                .into(),
            );
        }
        if let Err(error) = self.curve_support_depth(surface, depth) {
            return self.operation.fail(error);
        }
        match self.add_curve_draft(CurveDraft::OnSurface {
            surface,
            pcurve,
            depth,
        }) {
            Ok(reference) => Ok(reference),
            Err(error) => self.operation.fail(error),
        }
    }

    /// Replaces the curve with `curve`, which lies on no surface.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record.
    pub fn replace_free_curve(
        &mut self,
        reference: BatchRef<StoredCurve>,
        curve: Arc<Curve>,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.curve_input(reference) {
            return self.operation.fail(error);
        }
        let draft = CurveDraft::Free(curve);
        let identity = self.curve_identity(&draft);
        self.curves.insert(reference.id, Some(draft));
        self.registration.curve(reference.id, identity);
        Ok(())
    }

    /// Replaces the curve with a pcurve on `surface`.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record or `surface`'s, and
    /// [`PartError::Geometry`](crate::part::PartError::Geometry) where the pcurve's parameter does
    /// not start at 0 or the curve would be nested deeper than
    /// [`MAX_DEPTH`](crate::geometry::MAX_DEPTH).
    pub fn replace_surface_curve(
        &mut self,
        reference: BatchRef<StoredCurve>,
        surface: BatchRef<Surface>,
        pcurve: Arc<Pcurve>,
    ) -> Result<(), OperationError> {
        self.replace_supported_curve(reference, surface, pcurve, None)
    }

    /// Replaces the curve with a pcurve on `surface`, as
    /// [`replace_surface_curve`](Self::replace_surface_curve), with the nesting depth `depth`
    /// rather than one more than the surface's, as when reading saved records.
    ///
    /// # Errors
    ///
    /// As [`replace_surface_curve`](Self::replace_surface_curve).
    pub fn replace_surface_curve_at_depth(
        &mut self,
        reference: BatchRef<StoredCurve>,
        surface: BatchRef<Surface>,
        pcurve: Arc<Pcurve>,
        depth: u8,
    ) -> Result<(), OperationError> {
        self.replace_supported_curve(reference, surface, pcurve, Some(depth))
    }

    fn replace_supported_curve(
        &mut self,
        reference: BatchRef<StoredCurve>,
        surface: BatchRef<Surface>,
        pcurve: Arc<Pcurve>,
        depth: Option<u8>,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        if pcurve.origin() != 0. {
            return self.operation.fail(
                crate::part::PartError::Geometry(crate::geometry::GeometryError::Start(
                    pcurve.origin(),
                ))
                .into(),
            );
        }
        if let Err(error) = self
            .curve_input(reference)
            .and_then(|_| self.curve_support_depth(surface, depth))
        {
            return self.operation.fail(error);
        }
        let draft = CurveDraft::OnSurface {
            surface,
            pcurve,
            depth,
        };
        let identity = self.curve_identity(&draft);
        self.curves.insert(reference.id, Some(draft));
        self.registration.curve(reference.id, identity);
        Ok(())
    }

    fn curve_support_depth(
        &self,
        surface: BatchRef<Surface>,
        depth: Option<u8>,
    ) -> Result<u8, OperationError> {
        let surface = self.surface_input(surface)?;
        let least = surface.depth().saturating_add(1);
        let depth = depth.unwrap_or(least);
        let error = match depth {
            depth if depth > crate::geometry::MAX_DEPTH => {
                crate::geometry::GeometryError::Depth(depth)
            }
            depth if depth < least => crate::geometry::GeometryError::ShallowDepth { depth, least },
            depth => return Ok(depth),
        };
        Err(crate::part::PartError::Geometry(error).into())
    }

    /// Removes the curve when the batch is materialized.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record. [`Batch::materialize`]
    /// fails with [`OperationError::RemovedMember`] if a record the batch keeps still uses it.
    pub fn remove_curve(&mut self, reference: BatchRef<StoredCurve>) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.curve_input(reference) {
            return self.operation.fail(error);
        }
        self.curves.insert(reference.id, None);
        self.registration.curve(reference.id, None);
        Ok(())
    }
    pub(super) fn reference<T: Keyed>(&self, id: DraftId) -> BatchRef<T> {
        BatchRef {
            batch: self.id,
            id,
            kind: PhantomData,
        }
    }

    fn vertex_record(
        &self,
        reference: BatchRef<Vertex>,
    ) -> Result<Input<'_, VertexDraft, Vertex>, OperationError> {
        self.input(reference, &self.vertices, |part, key| {
            part.vertex(key.cast())
        })
    }

    fn vertex_input(&self, reference: BatchRef<Vertex>) -> Result<&Vertex, OperationError> {
        Ok(match self.vertex_record(reference)? {
            Input::Pending(draft) => &draft.record,
            Input::Stored(record) => record,
        })
    }

    /// Copies the point, tolerance and pending effects for a vertex setter.
    /// Read the borrowed vertex_input when inspecting a vertex.
    fn vertex_draft(&self, reference: BatchRef<Vertex>) -> Result<VertexDraft, OperationError> {
        Ok(match self.vertex_record(reference)? {
            Input::Pending(draft) => draft.clone(),
            Input::Stored(record) => VertexDraft {
                record: record.clone(),
                point_changed: false,
                tolerance_changed: false,
            },
        })
    }

    /// A reference in this batch to the existing vertex `key`, for this batch's commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such vertex, and
    /// [`OperationError::Removed`] where this batch removed it.
    pub fn vertex(&mut self, key: VertexKey) -> Result<BatchRef<Vertex>, OperationError> {
        let reference = self.reference(DraftId::Existing(key.cast()));
        match self.vertex_input(reference) {
            Ok(_) => {
                self.references.insert(reference.id);
                Ok(reference)
            }
            Err(error) => self.operation.fail(error),
        }
    }

    /// Adds a vertex at `point`, with a tolerance in millimetres, and gives a reference to it.
    ///
    /// # Errors
    ///
    /// [`OperationError::InvalidPoint`] where `point` is not finite, and
    /// [`PartError::Tolerance`](crate::part::PartError::Tolerance) where `tolerance` is negative,
    /// infinite or NaN.
    pub fn add_vertex(
        &mut self,
        point: Point3,
        tolerance: f64,
    ) -> Result<BatchRef<Vertex>, OperationError> {
        self.submitted = true;
        let valid = self
            .operation
            .part()
            .map(|_| ())
            .and_then(|()| crate::part::input::check_vertex(point, tolerance));
        if let Err(error) = valid {
            return self.operation.fail(error);
        }
        let id = match self.added_id() {
            Ok(id) => id,
            Err(error) => return self.operation.fail(error),
        };
        self.vertices.insert(
            id,
            Some(VertexDraft {
                record: Vertex {
                    point_local: point,
                    tolerance,
                    maximum: false,
                },
                point_changed: true,
                tolerance_changed: true,
            }),
        );
        self.references.insert(id);
        self.frames.tag(BatchEntity::Vertex(self.reference(id)));
        Ok(self.reference(id))
    }

    /// Moves the vertex to `point`.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record, and
    /// [`OperationError::InvalidPoint`] where `point` is not finite.
    pub fn set_vertex_point(
        &mut self,
        reference: BatchRef<Vertex>,
        point: Point3,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let mut vertex = match self.vertex_draft(reference) {
            Ok(vertex) => vertex,
            Err(error) => return self.operation.fail(error),
        };
        if !point.is_finite() {
            return self.operation.fail(OperationError::InvalidPoint);
        }
        vertex.point_changed |= vertex.record.point_local != point;
        vertex.record.point_local = point;
        self.vertices.insert(reference.id, Some(vertex));
        Ok(())
    }

    /// Sets the vertex's [tolerance](crate::part#terms), and whether it is a maximum, recorded in
    /// the [`OperationReport`] with no [`Reason`](crate::part::Reason).
    ///
    /// `tolerance` is in millimetres. `maximum` marks it as a known bound on how far the record's
    /// geometry is off, which readers use as it is rather than widening it.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record, and
    /// [`PartError::Tolerance`](crate::part::PartError::Tolerance) where `tolerance` is negative,
    /// infinite or NaN.
    pub fn set_vertex_tolerance(
        &mut self,
        reference: BatchRef<Vertex>,
        tolerance: f64,
        maximum: bool,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let mut vertex = match self.vertex_draft(reference) {
            Ok(vertex) => vertex,
            Err(error) => return self.operation.fail(error),
        };
        if let Err(error) = crate::part::input::check_tolerance(tolerance) {
            return self.operation.fail(error.into());
        }
        self.note_tolerance(
            provenance::DraftEntity::Vertex(reference.id),
            vertex.record.tolerance,
            tolerance,
        );
        vertex.tolerance_changed |= vertex.record.tolerance != tolerance;
        vertex.record.tolerance = tolerance;
        vertex.record.maximum = maximum;
        self.vertices.insert(reference.id, Some(vertex));
        Ok(())
    }

    /// Raises the vertex's [tolerance](crate::part#terms) to `to` millimetres for `reason`,
    /// recorded in the [`OperationReport`]. A value no larger than the current tolerance changes
    /// nothing. Whether the tolerance is a maximum is kept.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record, and
    /// [`PartError::Tolerance`](crate::part::PartError::Tolerance) where `to` is negative, infinite
    /// or NaN.
    pub fn raise_vertex_tolerance(
        &mut self,
        reference: BatchRef<Vertex>,
        to: f64,
        reason: crate::part::Reason,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        let vertex = match self.vertex_input(reference) {
            Ok(vertex) => vertex,
            Err(error) => return self.operation.fail(error),
        };
        if let Err(error) = crate::part::input::check_tolerance(to) {
            return self.operation.fail(error.into());
        }
        if to <= vertex.tolerance {
            return Ok(());
        }
        self.set_vertex_tolerance(reference, to, vertex.maximum)?;
        self.tolerance_reason(reason)
    }

    /// Removes the vertex when the batch is materialized.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `reference` is from another batch or this batch removed its record. [`Batch::materialize`]
    /// fails with [`OperationError::RemovedMember`] if a record the batch keeps still uses it.
    pub fn remove_vertex(&mut self, reference: BatchRef<Vertex>) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.vertex_input(reference) {
            return self.operation.fail(error);
        }
        self.vertices.insert(reference.id, None);
        Ok(())
    }

    /// Applies the batch's commands to the operation's working part, and gives the keys of the
    /// records it added or bound.
    ///
    /// # Errors
    ///
    /// Fails the operation where the records do not fit together: among others
    /// [`OperationError::RemovedMember`] where a kept record uses a removed one,
    /// [`OperationError::UnhandledSurfaceCurves`] where a replaced or removed surface keeps a
    /// curve, [`OperationError::SharedShell`], [`OperationError::InvalidWire`] and
    /// [`OperationError::IncompleteOwnership`].
    pub fn materialize(mut self) -> Result<BatchResult, OperationError> {
        if let Err(error) = self.operation.part() {
            return self.operation.fail(error);
        }
        let result = self.install().and_then(|result| {
            self.install_frames(&result)?;
            self.record_provenance(&result)?;
            self.record_tolerances(&result);
            if result.changes.source() != result.changes.target() {
                let input = result.changes.source();
                let mut owners: Successors = result
                    .changes
                    .owner_replacements()
                    .map(|(owner, next)| (owner, next.into_iter().collect()))
                    .collect();
                let tables = self.operation.working.owner_tables();
                for (target, sources) in &self.sources {
                    if let Some(target) = target.resolved(&result).and_then(Entity::owner) {
                        for (source, _) in sources {
                            if source.context.key() == input
                                && let Some(old) = source.entity.owner()
                            {
                                owners
                                    .entry(old)
                                    .or_insert_with(|| {
                                        tables.contains(old).then_some(old).into_iter().collect()
                                    })
                                    .insert(target);
                            }
                        }
                    }
                }
                self.operation.retain_owner_history(Some((input, owners)))?;
            }
            Ok(result)
        });
        self.materialized = true;
        match result {
            Ok(result) => Ok(result),
            Err(error) => self.operation.fail(error),
        }
    }
}
