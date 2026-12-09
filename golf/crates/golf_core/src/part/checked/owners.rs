/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The three records that hold shells: bodies, sheets and wireframes.

use super::*;

/// A body, sheet or wireframe staged in a batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BatchOwner {
    /// A body.
    Body(BatchRef<Body>),
    /// A sheet.
    Sheet(BatchRef<Sheet>),
    /// A wireframe.
    Wireframe(BatchRef<Wireframe>),
}

impl From<BatchRef<Body>> for BatchOwner {
    fn from(reference: BatchRef<Body>) -> Self {
        Self::Body(reference)
    }
}

impl From<BatchRef<Sheet>> for BatchOwner {
    fn from(reference: BatchRef<Sheet>) -> Self {
        Self::Sheet(reference)
    }
}

impl From<BatchRef<Wireframe>> for BatchOwner {
    fn from(reference: BatchRef<Wireframe>) -> Self {
        Self::Wireframe(reference)
    }
}

impl From<BatchOwner> for BatchEntity {
    fn from(owner: BatchOwner) -> Self {
        match owner {
            BatchOwner::Body(reference) => Self::Body(reference),
            BatchOwner::Sheet(reference) => Self::Sheet(reference),
            BatchOwner::Wireframe(reference) => Self::Wireframe(reference),
        }
    }
}

/// Some shells and their vertices, edges and faces, each once, in key order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Members {
    /// The shells.
    pub shells: BTreeSet<ShellKey>,
    /// Their vertices.
    pub vertices: BTreeSet<VertexKey>,
    /// Their edges.
    pub edges: BTreeSet<EdgeKey>,
    /// Their faces.
    pub faces: BTreeSet<FaceKey>,
}

/// The curves and surfaces the edges and faces of some shells lie on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Supports {
    /// The edges' curves.
    pub curves: BTreeSet<CurveKey>,
    /// The curves' supporting surfaces and the faces' surfaces.
    pub surfaces: BTreeSet<SurfaceKey>,
}

/// The shells and colour of an owner staged in a batch. Only a body has voids.
#[derive(Clone)]
pub(super) struct OwnerDraft {
    pub(super) bounding: BatchRef<Shell>,
    pub(super) voids: Vec<BatchRef<Shell>>,
    pub(super) colour: Option<Colour>,
}

/// One kind of owner's staged records in a batch.
#[derive(Default)]
pub(super) struct OwnerDrafts {
    pub(super) drafts: BTreeMap<DraftId, Option<OwnerDraft>>,
    pub(super) references: BTreeSet<DraftId>,
    pub(super) placements: BTreeMap<DraftId, BodyPlacement>,
}

impl OwnerDrafts {
    pub(super) fn is_empty(&self) -> bool {
        self.drafts.is_empty()
    }
}

/// What the part's tables, batches and revision maps need from each kind of owner.
pub(super) trait OwnerKind: Keyed<Kind = Self> + Clone + Sized + 'static {
    fn owner(key: Key<Self>) -> Owner;
    fn first_key(&self) -> Option<Key<Self>>;
    fn placement(&self) -> BodyPlacement;
    fn colour(&self) -> Option<Colour>;
    fn bounding(&self) -> ShellKey;
    fn voids(&self) -> &[ShellKey];
    fn coordinate_limit_local(&self) -> f64;
    fn set_coordinate_limit_local(&mut self, limit: f64);
    fn key_of(owner: Owner) -> Option<Key<Self>>;
    /// This record at `placement`, as a revision of the owner first made under `first_key`.
    fn placed(&self, first_key: Key<Self>, placement: BodyPlacement) -> Self;
    /// A record with these fields and a coordinate limit still to compute. A sheet or wireframe
    /// ignores `voids`, which its batch commands leave empty.
    fn made(
        first_key: Option<Key<Self>>,
        bounding: ShellKey,
        voids: Arc<[ShellKey]>,
        placement: BodyPlacement,
        colour: Option<Colour>,
    ) -> Self;
    fn table(part: &Part) -> &Arc<SlotMap<Self, Arc<Self>>>;
    fn table_mut(part: &mut Part) -> &mut Arc<SlotMap<Self, Arc<Self>>>;
    fn drafts<'b>(batch: &'b Batch<'_>) -> &'b OwnerDrafts;
    fn drafts_mut<'b>(batch: &'b mut Batch<'_>) -> &'b mut OwnerDrafts;

    fn entity(key: Key<Self>) -> Entity {
        Self::owner(key).into()
    }

    fn shells(&self) -> impl Iterator<Item = ShellKey> + '_ {
        std::iter::once(self.bounding()).chain(self.voids().iter().copied())
    }
}

macro_rules! single_shell_owner {
    ($record:ident, $table:ident, $variant:ident) => {
        impl OwnerKind for $record {
            fn owner(key: Key<Self>) -> Owner {
                Owner::$variant(key)
            }
            fn first_key(&self) -> Option<Key<Self>> {
                self.first_key
            }
            fn placement(&self) -> BodyPlacement {
                self.placement
            }
            fn colour(&self) -> Option<Colour> {
                self.colour
            }
            fn bounding(&self) -> ShellKey {
                self.shell
            }
            fn voids(&self) -> &[ShellKey] {
                &[]
            }
            fn coordinate_limit_local(&self) -> f64 {
                self.coordinate_limit_local
            }
            fn set_coordinate_limit_local(&mut self, limit: f64) {
                self.coordinate_limit_local = limit;
            }
            fn key_of(owner: Owner) -> Option<Key<Self>> {
                match owner {
                    Owner::$variant(key) => Some(key),
                    _ => None,
                }
            }
            fn placed(&self, first_key: Key<Self>, placement: BodyPlacement) -> Self {
                Self {
                    first_key: Some(first_key),
                    placement,
                    ..self.clone()
                }
            }
            fn made(
                first_key: Option<Key<Self>>,
                bounding: ShellKey,
                _voids: Arc<[ShellKey]>,
                placement: BodyPlacement,
                colour: Option<Colour>,
            ) -> Self {
                Self {
                    first_key,
                    shell: bounding,
                    placement,
                    colour,
                    coordinate_limit_local: 0.,
                }
            }
            fn table(part: &Part) -> &Arc<SlotMap<Self, Arc<Self>>> {
                &part.owners.$table
            }
            fn table_mut(part: &mut Part) -> &mut Arc<SlotMap<Self, Arc<Self>>> {
                &mut part.owners.$table
            }
            fn drafts<'b>(batch: &'b Batch<'_>) -> &'b OwnerDrafts {
                &batch.$table
            }
            fn drafts_mut<'b>(batch: &'b mut Batch<'_>) -> &'b mut OwnerDrafts {
                &mut batch.$table
            }
        }
    };
}

single_shell_owner!(Sheet, sheets, Sheet);
single_shell_owner!(Wireframe, wireframes, Wireframe);

impl OwnerKind for Body {
    fn owner(key: Key<Self>) -> Owner {
        Owner::Body(key)
    }
    fn first_key(&self) -> Option<Key<Self>> {
        self.first_key
    }
    fn placement(&self) -> BodyPlacement {
        self.placement
    }
    fn colour(&self) -> Option<Colour> {
        self.colour
    }
    fn bounding(&self) -> ShellKey {
        self.bounding
    }
    fn voids(&self) -> &[ShellKey] {
        &self.voids
    }
    fn coordinate_limit_local(&self) -> f64 {
        self.coordinate_limit_local
    }
    fn set_coordinate_limit_local(&mut self, limit: f64) {
        self.coordinate_limit_local = limit;
    }
    fn key_of(owner: Owner) -> Option<Key<Self>> {
        owner.body()
    }
    fn placed(&self, first_key: Key<Self>, placement: BodyPlacement) -> Self {
        Self {
            first_key: Some(first_key),
            placement,
            ..self.clone()
        }
    }
    fn made(
        first_key: Option<Key<Self>>,
        bounding: ShellKey,
        voids: Arc<[ShellKey]>,
        placement: BodyPlacement,
        colour: Option<Colour>,
    ) -> Self {
        Self {
            first_key,
            bounding,
            voids,
            placement,
            colour,
            coordinate_limit_local: 0.,
        }
    }
    fn table(part: &Part) -> &Arc<SlotMap<Self, Arc<Self>>> {
        &part.owners.bodies
    }
    fn table_mut(part: &mut Part) -> &mut Arc<SlotMap<Self, Arc<Self>>> {
        &mut part.owners.bodies
    }
    fn drafts<'b>(batch: &'b Batch<'_>) -> &'b OwnerDrafts {
        &batch.bodies
    }
    fn drafts_mut<'b>(batch: &'b mut Batch<'_>) -> &'b mut OwnerDrafts {
        &mut batch.bodies
    }
}

/// Each kind's records, shared with the part they were read from.
#[derive(Clone, Debug, Default)]
pub(super) struct OwnerTables {
    pub(super) bodies: Arc<SlotMap<Body, Arc<Body>>>,
    pub(super) sheets: Arc<SlotMap<Sheet, Arc<Sheet>>>,
    pub(super) wireframes: Arc<SlotMap<Wireframe, Arc<Wireframe>>>,
}

impl OwnerTables {
    pub(super) fn contains(&self, owner: Owner) -> bool {
        match owner {
            Owner::Body(key) => self.bodies.contains_key(key),
            Owner::Sheet(key) => self.sheets.contains_key(key),
            Owner::Wireframe(key) => self.wireframes.contains_key(key),
        }
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = Owner> + '_ {
        self.bodies
            .keys()
            .map(Owner::Body)
            .chain(self.sheets.keys().map(Owner::Sheet))
            .chain(self.wireframes.keys().map(Owner::Wireframe))
    }

    /// The owner's first key, which stays the same through its revisions.
    pub(super) fn first_key(&self, owner: Owner) -> Option<Owner> {
        Some(match owner {
            Owner::Body(key) => Owner::Body(self.bodies.get(key)?.first_key.unwrap_or(key)),
            Owner::Sheet(key) => Owner::Sheet(self.sheets.get(key)?.first_key.unwrap_or(key)),
            Owner::Wireframe(key) => {
                Owner::Wireframe(self.wireframes.get(key)?.first_key.unwrap_or(key))
            }
        })
    }

    /// The current key of the owner first made under `first`.
    pub(super) fn current(&self, first: Owner, retired: &BTreeMap<Owner, u32>) -> Option<Owner> {
        match first {
            Owner::Body(key) => current_key(key, &self.bodies, retired).map(Owner::Body),
            Owner::Sheet(key) => current_key(key, &self.sheets, retired).map(Owner::Sheet),
            Owner::Wireframe(key) => {
                current_key(key, &self.wireframes, retired).map(Owner::Wireframe)
            }
        }
    }

    pub(super) fn placement(&self, owner: Owner) -> Option<BodyPlacement> {
        match owner {
            Owner::Body(key) => self.bodies.get(key).map(|r| r.placement),
            Owner::Sheet(key) => self.sheets.get(key).map(|r| r.placement),
            Owner::Wireframe(key) => self.wireframes.get(key).map(|r| r.placement),
        }
    }

    pub(super) fn colour(&self, owner: Owner) -> Option<Colour> {
        match owner {
            Owner::Body(key) => self.bodies.get(key)?.colour,
            Owner::Sheet(key) => self.sheets.get(key)?.colour,
            Owner::Wireframe(key) => self.wireframes.get(key)?.colour,
        }
    }

    pub(super) fn shells(&self, owner: Owner) -> Option<Vec<ShellKey>> {
        match owner {
            Owner::Body(key) => self.bodies.get(key).map(|r| r.shells().collect()),
            Owner::Sheet(key) => self.sheets.get(key).map(|r| vec![r.shell]),
            Owner::Wireframe(key) => self.wireframes.get(key).map(|r| vec![r.shell]),
        }
    }
}

pub(super) fn current_key<R: OwnerKind>(
    first: Key<R>,
    table: &SlotMap<R, Arc<R>>,
    retired: &BTreeMap<Owner, u32>,
) -> Option<Key<R>> {
    let index = retired
        .get(&R::owner(first))
        .copied()
        .unwrap_or(first.index());
    let (key, record) = table.occupied_at(index)?;
    (record.first_key().unwrap_or(key) == first).then_some(key)
}

impl Part {
    pub(super) fn owner_tables(&self) -> &OwnerTables {
        &self.owners
    }

    pub(super) fn owner_record<R: OwnerKind>(&self, key: Key<R>) -> Result<&R, AccessError> {
        R::table(self)
            .get(key)
            .map(Arc::as_ref)
            .ok_or(self.missing(R::entity(key)))
    }

    /// Every body, sheet and wireframe, bodies first, each kind in key order.
    pub fn owners(&self) -> impl Iterator<Item = Owner> + '_ {
        self.owners.keys()
    }

    /// Every sheet with its key, in key order.
    pub fn sheets(&self) -> impl Iterator<Item = (SheetKey, &Sheet)> {
        self.owners
            .sheets
            .iter()
            .map(|(key, sheet)| (key, sheet.as_ref()))
    }

    /// The sheet `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such sheet.
    pub fn sheet(&self, key: SheetKey) -> Result<&Sheet, AccessError> {
        self.owner_record(key)
    }

    /// Every wireframe with its key, in key order.
    pub fn wireframes(&self) -> impl Iterator<Item = (WireframeKey, &Wireframe)> {
        self.owners
            .wireframes
            .iter()
            .map(|(key, wireframe)| (key, wireframe.as_ref()))
    }

    /// The wireframe `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such wireframe.
    pub fn wireframe(&self, key: WireframeKey) -> Result<&Wireframe, AccessError> {
        self.owner_record(key)
    }

    /// The shells of a body, sheet or wireframe: a body's bounding shell first, then its voids.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such owner.
    pub fn owner_shells(&self, owner: Owner) -> Result<Vec<ShellKey>, AccessError> {
        self.owner_tables()
            .shells(owner)
            .ok_or(self.missing(owner.into()))
    }

    /// The shells of a body, sheet or wireframe, and their records.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such owner or one of its records.
    pub fn owner_members(&self, owner: Owner) -> Result<Members, AccessError> {
        self.shell_members(self.owner_shells(owner)?)
    }

    /// The shells given and their records: a face shell's faces, their coedges' edges and those
    /// edges' ends; a wire's edges and their ends; a point's vertex.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such shell.
    pub fn shell_members(
        &self,
        shells: impl IntoIterator<Item = ShellKey>,
    ) -> Result<Members, AccessError> {
        shells
            .into_iter()
            .try_fold(Members::default(), |mut members, key| {
                let shell = self.shell_record(key)?;
                members.shells.insert(key);
                members.vertices.extend(shell.vertex_keys());
                members.edges.extend(shell.edge_keys());
                members.faces.extend(shell.face_keys());
                Ok(members)
            })
    }

    /// Each edge's curve, that curve's supporting surface where it has one, and each face's
    /// surface.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such edge, face or curve.
    pub fn supports(&self, members: &Members) -> Result<Supports, AccessError> {
        let curves = members
            .edges
            .iter()
            .map(|&edge| Ok(self.edge_record(edge)?.curve_key()))
            .collect::<Result<BTreeSet<_>, AccessError>>()?;
        let on_curves = curves
            .iter()
            .map(|&curve| self.supporting_surface(curve))
            .filter_map(Result::transpose);
        let of_faces = members
            .faces
            .iter()
            .map(|&face| Ok(self.face_record(face)?.surface_key()));
        let surfaces = on_curves
            .chain(of_faces)
            .collect::<Result<BTreeSet<_>, AccessError>>()?;
        Ok(Supports { curves, surfaces })
    }

    /// The placement of the owner's records in the part.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such owner.
    pub fn owner_placement(&self, owner: Owner) -> Result<BodyPlacement, AccessError> {
        self.owner_tables()
            .placement(owner)
            .ok_or(self.missing(owner.into()))
    }

    /// The owner's own colour, or `None` where it has none.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such owner.
    pub fn owner_colour(&self, owner: Owner) -> Result<Option<Colour>, AccessError> {
        self.owner_placement(owner)?;
        Ok(self.owner_tables().colour(owner))
    }

    /// The body, sheet or wireframe that has the shell; `None` where it has no owner.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such shell.
    pub fn shell_owner(&self, key: ShellKey) -> Result<Option<Owner>, AccessError> {
        self.shell_record(key)?;
        Ok(self.owner_of(key))
    }

    /// The sheet that has the shell; `None` where its owner is not a sheet, or it has none.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such shell.
    pub fn shell_sheet(&self, key: ShellKey) -> Result<Option<SheetKey>, AccessError> {
        Ok(self.shell_owner(key)?.and_then(Owner::sheet))
    }

    /// The wireframe that has the shell; `None` where its owner is not a wireframe, or it has none.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such shell.
    pub fn shell_wireframe(&self, key: ShellKey) -> Result<Option<WireframeKey>, AccessError> {
        Ok(self.shell_owner(key)?.and_then(Owner::wireframe))
    }

    pub(super) fn owner_of(&self, shell: ShellKey) -> Option<Owner> {
        let first = *self.shell_owners.get(&shell)?;
        self.owner_tables().current(first, &self.retired_slots)
    }
}

impl Batch<'_> {
    pub(super) fn owner_input<R: OwnerKind>(
        &self,
        reference: BatchRef<R>,
    ) -> Result<commands::Input<'_, OwnerDraft, R>, OperationError> {
        self.input(reference, &R::drafts(self).drafts, |part, key| {
            part.owner_record(key.cast())
        })
    }

    fn owner_reference<R: OwnerKind>(
        &mut self,
        key: Key<R>,
    ) -> Result<BatchRef<R>, OperationError> {
        let reference = self.reference(DraftId::Existing(key.cast()));
        if let Err(error) = self.owner_input(reference) {
            return self.operation.fail(error);
        }
        R::drafts_mut(self).references.insert(reference.id);
        Ok(reference)
    }

    pub(super) fn check_owner_shells(
        &self,
        bounding: BatchRef<Shell>,
        voids: &[BatchRef<Shell>],
    ) -> Result<(), OperationError> {
        let mut seen = BTreeSet::new();
        std::iter::once(bounding)
            .chain(voids.iter().copied())
            .try_for_each(|shell| {
                self.shell_input(shell)?;
                if !seen.insert(shell.id) {
                    return Err(OperationError::RepeatedBodyShell);
                }
                Ok(())
            })
    }

    pub(super) fn add_owner<R: OwnerKind>(
        &mut self,
        bounding: BatchRef<Shell>,
        voids: Vec<BatchRef<Shell>>,
        colour: Option<Colour>,
    ) -> Result<BatchRef<R>, OperationError> {
        self.submitted = true;
        if let Err(error) = self.check_owner_shells(bounding, &voids) {
            return self.operation.fail(error);
        }
        let id = match self.added_id() {
            Ok(id) => id,
            Err(error) => return self.operation.fail(error),
        };
        let drafts = R::drafts_mut(self);
        drafts.drafts.insert(
            id,
            Some(OwnerDraft {
                bounding,
                voids,
                colour,
            }),
        );
        drafts.references.insert(id);
        Ok(self.reference(id))
    }

    pub(super) fn set_owner_colour_of<R: OwnerKind>(
        &mut self,
        reference: BatchRef<R>,
        colour: Option<Colour>,
    ) -> Result<(), OperationError> {
        let draft = match self.owner_input(reference) {
            Ok(commands::Input::Stored(record)) if record.colour() == colour => return Ok(()),
            Ok(commands::Input::Pending(draft)) if draft.colour == colour => return Ok(()),
            Ok(commands::Input::Stored(record)) => OwnerDraft {
                bounding: self.reference(DraftId::Existing(record.bounding().cast())),
                voids: record
                    .voids()
                    .iter()
                    .map(|key| self.reference(DraftId::Existing(key.cast())))
                    .collect(),
                colour,
            },
            Ok(commands::Input::Pending(draft)) => OwnerDraft {
                colour,
                ..draft.clone()
            },
            Err(error) => return self.operation.fail(error),
        };
        self.submitted = true;
        R::drafts_mut(self).drafts.insert(reference.id, Some(draft));
        Ok(())
    }

    pub(super) fn owner_placement_of<R: OwnerKind>(
        &self,
        reference: BatchRef<R>,
    ) -> Result<BodyPlacement, OperationError> {
        self.owner_input(reference)?;
        Ok(R::drafts(self)
            .placements
            .get(&reference.id)
            .copied()
            .or_else(|| {
                reference
                    .id
                    .existing()
                    .and_then(|key| R::table(&self.operation.working).get(key))
                    .map(|record| record.placement())
            })
            .unwrap_or_else(BodyPlacement::identity))
    }

    pub(super) fn set_owner_placement_of<R: OwnerKind>(
        &mut self,
        reference: BatchRef<R>,
        placement: BodyPlacement,
    ) -> Result<(), OperationError> {
        match self.owner_placement_of(reference) {
            Ok(current) if current == placement => return Ok(()),
            Ok(_) => {}
            Err(error) => return self.operation.fail(error),
        }
        R::drafts_mut(self)
            .placements
            .insert(reference.id, placement);
        self.submitted = true;
        Ok(())
    }

    pub(super) fn remove_owner_of<R: OwnerKind>(
        &mut self,
        reference: BatchRef<R>,
    ) -> Result<(), OperationError> {
        self.submitted = true;
        if let Err(error) = self.owner_input(reference) {
            return self.operation.fail(error);
        }
        let drafts = R::drafts_mut(self);
        drafts.placements.remove(&reference.id);
        drafts.drafts.insert(reference.id, None);
        Ok(())
    }

    /// A reference in this batch to the existing body, sheet or wireframe `owner`, for this batch's
    /// commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such owner, and [`OperationError::Removed`]
    /// where this batch removed it.
    pub fn owner(&mut self, owner: Owner) -> Result<BatchOwner, OperationError> {
        match owner {
            Owner::Body(key) => self.owner_reference(key).map(BatchOwner::Body),
            Owner::Sheet(key) => self.owner_reference(key).map(BatchOwner::Sheet),
            Owner::Wireframe(key) => self.owner_reference(key).map(BatchOwner::Wireframe),
        }
    }

    /// A reference in this batch to the existing sheet `key`, for this batch's commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such sheet, and [`OperationError::Removed`]
    /// where this batch removed it.
    pub fn sheet(&mut self, key: SheetKey) -> Result<BatchRef<Sheet>, OperationError> {
        self.owner_reference(key)
    }

    /// A reference in this batch to the existing wireframe `key`, for this batch's commands to use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such wireframe, and
    /// [`OperationError::Removed`] where this batch removed it.
    pub fn wireframe(&mut self, key: WireframeKey) -> Result<BatchRef<Wireframe>, OperationError> {
        self.owner_reference(key)
    }

    /// Adds a sheet of the face shell `shell`, with `colour` or none, and gives a reference to it.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `shell` is from another batch or was removed.
    pub fn add_sheet(
        &mut self,
        shell: BatchRef<Shell>,
        colour: Option<Colour>,
    ) -> Result<BatchRef<Sheet>, OperationError> {
        self.add_owner(shell, Vec::new(), colour)
    }

    /// Adds a wireframe of the wire or point shell `shell`, with `colour` or none, and gives a
    /// reference to it.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `shell` is from another batch or was removed.
    pub fn add_wireframe(
        &mut self,
        shell: BatchRef<Shell>,
        colour: Option<Colour>,
    ) -> Result<BatchRef<Wireframe>, OperationError> {
        self.add_owner(shell, Vec::new(), colour)
    }

    /// Sets the owner's colour, or clears it with `None`.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `owner` is from another batch or this batch removed it.
    pub fn set_owner_colour(
        &mut self,
        owner: BatchOwner,
        colour: Option<Colour>,
    ) -> Result<(), OperationError> {
        match owner {
            BatchOwner::Body(reference) => self.set_owner_colour_of(reference, colour),
            BatchOwner::Sheet(reference) => self.set_owner_colour_of(reference, colour),
            BatchOwner::Wireframe(reference) => self.set_owner_colour_of(reference, colour),
        }
    }

    pub(super) fn owner_placement(
        &self,
        owner: BatchOwner,
    ) -> Result<BodyPlacement, OperationError> {
        match owner {
            BatchOwner::Body(reference) => self.owner_placement_of(reference),
            BatchOwner::Sheet(reference) => self.owner_placement_of(reference),
            BatchOwner::Wireframe(reference) => self.owner_placement_of(reference),
        }
    }

    /// Sets the placement of the owner's records in the part.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `owner` is from another batch or this batch removed it.
    pub fn set_owner_placement(
        &mut self,
        owner: BatchOwner,
        placement: BodyPlacement,
    ) -> Result<(), OperationError> {
        match owner {
            BatchOwner::Body(reference) => self.set_owner_placement_of(reference, placement),
            BatchOwner::Sheet(reference) => self.set_owner_placement_of(reference, placement),
            BatchOwner::Wireframe(reference) => self.set_owner_placement_of(reference, placement),
        }
    }

    /// Removes the owner when the batch is materialized. Its shells are not removed with it.
    ///
    /// # Errors
    ///
    /// [`ForeignBatch`](OperationError::ForeignBatch) or [`Removed`](OperationError::Removed) where
    /// `owner` is from another batch or this batch removed it.
    pub fn remove_owner(&mut self, owner: BatchOwner) -> Result<(), OperationError> {
        match owner {
            BatchOwner::Body(reference) => self.remove_owner_of(reference),
            BatchOwner::Sheet(reference) => self.remove_owner_of(reference),
            BatchOwner::Wireframe(reference) => self.remove_owner_of(reference),
        }
    }
}
