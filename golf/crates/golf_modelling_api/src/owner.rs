/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What the handles of bodies, sheets and wireframes share.

use golf_core::part::BodyKey;
use golf_core::part::ChangeMap;
use golf_core::part::OperationError;
use golf_core::part::Owner;
use golf_core::part::PartKey;
use golf_core::part::SheetKey;
use golf_core::part::WireframeKey;

use crate::EntityId;
use crate::ErrorKind;
use crate::Location;
use crate::ModelError;
use crate::Part;
use crate::Result;
use crate::topology::failed;

/// The key of a body, sheet or wireframe.
pub(crate) trait OwnerKey: Copy + Into<Owner> + Into<EntityId> {
    fn replacement(changes: &ChangeMap, key: Self) -> Result<Option<Self>, OperationError>;
}

impl OwnerKey for BodyKey {
    fn replacement(changes: &ChangeMap, key: Self) -> Result<Option<Self>, OperationError> {
        changes.body(key)
    }
}

impl OwnerKey for SheetKey {
    fn replacement(changes: &ChangeMap, key: Self) -> Result<Option<Self>, OperationError> {
        changes.sheet(key)
    }
}

impl OwnerKey for WireframeKey {
    fn replacement(changes: &ChangeMap, key: Self) -> Result<Option<Self>, OperationError> {
        changes.wireframe(key)
    }
}

/// A body, sheet or wireframe, and the part version it was read from. Two handles are equal when
/// they name the same entity of the same part, whichever versions they were read from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OwnerHandle<K> {
    pub(crate) read_at: PartKey,
    pub(crate) key: K,
}

impl<K: PartialEq> PartialEq for OwnerHandle<K> {
    fn eq(&self, other: &Self) -> bool {
        self.read_at.index() == other.read_at.index() && self.key == other.key
    }
}

impl<K: Eq> Eq for OwnerHandle<K> {}

impl<K: std::hash::Hash> std::hash::Hash for OwnerHandle<K> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.read_at.index().hash(state);
        self.key.hash(state);
    }
}

impl<K: OwnerKey> OwnerHandle<K> {
    pub(crate) fn new(read_at: PartKey, key: K) -> Self {
        Self { read_at, key }
    }

    pub(crate) fn id(&self) -> EntityId {
        self.key.into()
    }

    pub(crate) fn checked(&self, part: &Part, operation: &'static str) -> Result<Owner> {
        let current = part.part().key();
        if current.index() != self.read_at.index() {
            return Err(ModelError::new(
                ErrorKind::WrongPart,
                operation,
                format!("{} belongs to another part", self.id()),
            )
            .with_entities([self.id()]));
        }
        let owner = self.key.into();
        part.part()
            .owner_placement(owner)
            .map(|_| owner)
            .map_err(|_| {
                ModelError::new(
                    ErrorKind::NotFound,
                    operation,
                    format!(
                        "{} was read at part {} and is missing at part {}",
                        self.id(),
                        self.read_at,
                        current
                    ),
                )
                .with_entities([self.id()])
            })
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
        let mut key = self.key;
        part.edit_session("move_by", &[self.id()], |op| {
            let change = op.move_owner_by(owner, location.pose().raw())?;
            key = K::replacement(change.changes(), key)?.ok_or(OperationError::Removed)?;
            Ok(())
        })?;
        Ok(Self::new(part.part().key(), key))
    }
}
