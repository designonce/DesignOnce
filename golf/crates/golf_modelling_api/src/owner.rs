/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What the handles of bodies, sheets and wireframes share.

use golf_core::geometry::Key;
use golf_core::part::BodyKey;
use golf_core::part::ChangeMap;
use golf_core::part::OperationError;
use golf_core::part::Owner;
use golf_core::part::PartKey;
use golf_core::part::SheetKey;
use golf_core::part::StableId;
use golf_core::part::Tracked;
use golf_core::part::WireframeKey;

use crate::EntityId;
use crate::Location;
use crate::Part;
use crate::Result;
use crate::topology::Loaded;
use crate::topology::failed;
use crate::topology::home;
use crate::topology::single;
use crate::topology::tracked_keys;
use crate::topology::tracking_error;

/// The key of a body, sheet or wireframe.
pub(crate) trait OwnerKey: Copy + std::fmt::Debug + Into<Owner> + Into<EntityId> {
    /// The owner's record type.
    type Record: Tracked;

    fn replacement(changes: &ChangeMap, key: Self) -> Result<Option<Self>, OperationError>;
    fn record_key(self) -> Key<Self::Record>;
    fn from_record_key(key: Key<Self::Record>) -> Self;
}

impl OwnerKey for BodyKey {
    type Record = golf_core::part::Body;

    fn replacement(changes: &ChangeMap, key: Self) -> Result<Option<Self>, OperationError> {
        changes.body(key)
    }

    fn record_key(self) -> Key<Self::Record> {
        self
    }

    fn from_record_key(key: Key<Self::Record>) -> Self {
        key
    }
}

impl OwnerKey for SheetKey {
    type Record = golf_core::part::Sheet;

    fn replacement(changes: &ChangeMap, key: Self) -> Result<Option<Self>, OperationError> {
        changes.sheet(key)
    }

    fn record_key(self) -> Key<Self::Record> {
        self
    }

    fn from_record_key(key: Key<Self::Record>) -> Self {
        key
    }
}

impl OwnerKey for WireframeKey {
    type Record = golf_core::part::Wireframe;

    fn replacement(changes: &ChangeMap, key: Self) -> Result<Option<Self>, OperationError> {
        changes.wireframe(key)
    }

    fn record_key(self) -> Key<Self::Record> {
        self
    }

    fn from_record_key(key: Key<Self::Record>) -> Self {
        key
    }
}

/// A body, sheet or wireframe, the part version it was read from and its identity in that part's
/// history. Two handles are equal when they name the same identity of the same part, whichever
/// versions they were read from.
#[derive(Debug)]
pub(crate) struct OwnerHandle<K: OwnerKey> {
    pub(crate) read_at: PartKey,
    pub(crate) key: K,
    pub(crate) tracked: StableId<K::Record>,
    pub(crate) loaded: Option<Loaded<K::Record>>,
}

impl<K: OwnerKey> Clone for OwnerHandle<K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K: OwnerKey> Copy for OwnerHandle<K> {}

impl<K: OwnerKey> PartialEq for OwnerHandle<K> {
    fn eq(&self, other: &Self) -> bool {
        self.read_at.stream() == other.read_at.stream()
            && home(self.read_at, self.loaded) == home(other.read_at, other.loaded)
            && self.tracked == other.tracked
    }
}

impl<K: OwnerKey> Eq for OwnerHandle<K> {}

impl<K: OwnerKey> std::hash::Hash for OwnerHandle<K> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.read_at.stream().hash(state);
        home(self.read_at, self.loaded).hash(state);
        self.tracked.hash(state);
    }
}

impl<K: OwnerKey> OwnerHandle<K>
where
    Key<K::Record>: Into<EntityId>,
{
    pub(crate) fn new(part: &golf_core::part::Part, key: K) -> Result<Self> {
        let tracked = part
            .stable_id(key.record_key())
            .map_err(|error| tracking_error("select", key.into(), error))?;
        Ok(Self {
            read_at: part.key(),
            key,
            tracked,
            loaded: None,
        })
    }

    pub(crate) fn restored(read_at: PartKey, key: K, tracked: StableId<K::Record>) -> Self {
        Self {
            read_at,
            key,
            tracked,
            loaded: None,
        }
    }

    pub(crate) fn id(&self) -> EntityId {
        self.key.into()
    }

    pub(crate) fn history(&self) -> Option<golf_core::part::PartStreamKey> {
        crate::topology::home(self.read_at, self.loaded)
    }

    pub(crate) fn stable_entity_id(&self) -> crate::StableEntityId {
        crate::StableEntityId {
            history: self.read_at.stream(),
            kind: self.id().kind,
            number: self.tracked.value(),
        }
    }

    pub(crate) fn saved(&self) -> Result<Vec<u8>> {
        crate::topology::save_handle(
            self.read_at,
            self.key.record_key(),
            (self.tracked, self.loaded),
        )
    }

    pub(crate) fn from_saved(bytes: &[u8]) -> Result<Self> {
        let crate::topology::SavedSelection {
            read_at,
            key,
            tracked,
            origin,
        } = crate::topology::read_handle(bytes)?;
        Ok(Self {
            read_at,
            key: K::from_record_key(key),
            tracked,
            loaded: crate::topology::unbound(origin),
        })
    }

    pub(crate) fn from_saved_in(bytes: &[u8], part: &Part) -> Result<Self> {
        let crate::topology::LoadedHandle {
            read_at,
            key,
            tracked,
            loaded,
        } = crate::topology::load_handle(bytes, part)?;
        Ok(Self {
            read_at,
            key: K::from_record_key(key),
            tracked,
            loaded: Some(loaded),
        })
    }

    pub(crate) fn keys_at(
        &self,
        part: &Part,
        explicit: bool,
        operation: &'static str,
    ) -> Result<Vec<K>> {
        Ok(tracked_keys(
            part,
            self.read_at,
            (self.key.record_key(), self.id()),
            (self.tracked, self.loaded),
            explicit,
            operation,
        )?
        .into_iter()
        .map(K::from_record_key)
        .collect())
    }

    pub(crate) fn key_at(&self, part: &Part, operation: &'static str) -> Result<K> {
        single(&self.keys_at(part, false, operation)?, self.id(), operation)
    }

    pub(crate) fn resolve(&self, part: &Part) -> Result<Vec<Self>> {
        self.keys_at(part, true, "resolve")?
            .into_iter()
            .map(|key| Self::new(part.part(), key))
            .collect()
    }

    pub(crate) fn checked(&self, part: &Part, operation: &'static str) -> Result<Owner> {
        self.key_at(part, operation).map(Into::into)
    }

    pub(crate) fn colour(&self, part: &Part) -> Result<Option<crate::Colour>> {
        let owner = self.checked(part, "colour")?;
        part.part()
            .owner_colour(owner)
            .map_err(|e| failed("colour", e))
    }

    pub(crate) fn move_by(&self, part: &mut Part, location: &Location) -> Result<Self> {
        let owner = self.checked(part, "move_by")?;
        if location.pose() == golf_spaces::Rigid::IDENTITY {
            return Ok(*self);
        }
        let mut key = self.key_at(part, "move_by")?;
        part.edit_session("move_by", &[self.id()], |op| {
            let change = op.move_owner_by(owner, location.pose().raw())?;
            key = K::replacement(change.changes(), key)?.ok_or(OperationError::Removed)?;
            Ok(())
        })?;
        Self::new(part.part(), key)
    }
}
