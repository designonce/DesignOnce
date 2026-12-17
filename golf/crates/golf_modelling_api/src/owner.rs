/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What the handles of bodies, sheets and wireframes share.

use std::collections::BTreeSet;

use golf_core::geometry::Key;
use golf_core::part::BodyKey;
use golf_core::part::ChangeMap;
use golf_core::part::OperationError;
use golf_core::part::Owner;
use golf_core::part::PartKey;
use golf_core::part::Product;
use golf_core::part::SheetKey;
use golf_core::part::StableId;
use golf_core::part::Tracked;
use golf_core::part::WireframeKey;

use crate::EntityId;
use crate::ErrorKind;
use crate::Location;
use crate::Part;
use crate::Result;
use crate::topology::Loaded;
use crate::topology::failed;
use crate::topology::identity_scope;
use crate::topology::single;
use crate::topology::tracked_keys;
use crate::topology::tracking_error;

/// The key of a body, sheet or wireframe.
pub(crate) trait OwnerKey: Copy + std::fmt::Debug + Into<Owner> + Into<EntityId> {
    /// The owner's record type.
    type Record: Tracked;
    fn selection(handle: OwnerHandle<Self>) -> crate::EntityHandle;

    fn replacement(changes: &ChangeMap, key: Self) -> Result<Option<Self>, OperationError>;
    fn record_key(self) -> Key<Self::Record>;
    fn from_record_key(key: Key<Self::Record>) -> Self;
}

impl OwnerKey for BodyKey {
    type Record = golf_core::part::Body;
    fn selection(handle: OwnerHandle<Self>) -> crate::EntityHandle {
        crate::ModellingBody(handle).into()
    }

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
    fn selection(handle: OwnerHandle<Self>) -> crate::EntityHandle {
        crate::ModellingSheet(handle).into()
    }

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
    fn selection(handle: OwnerHandle<Self>) -> crate::EntityHandle {
        crate::ModellingWireframe(handle).into()
    }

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
        identity_scope(self.read_at, self.loaded) == identity_scope(other.read_at, other.loaded)
            && self.tracked == other.tracked
    }
}

impl<K: OwnerKey> Eq for OwnerHandle<K> {}

impl<K: OwnerKey> std::hash::Hash for OwnerHandle<K> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        identity_scope(self.read_at, self.loaded).hash(state);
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

    pub(crate) fn historical(mut self) -> Self {
        self.loaded = Some(Loaded::historical(self.loaded, self.read_at, self.tracked));
        self
    }

    pub(crate) fn debug_record_key(&self) -> EntityId {
        self.key.into()
    }

    pub(crate) fn history(&self) -> Option<golf_core::part::PartStreamKey> {
        crate::topology::home(self.read_at, self.loaded)
    }

    pub(crate) fn saved_history(&self) -> golf_core::part::PartStreamKey {
        self.loaded
            .map_or(self.read_at.stream(), |loaded| loaded.stream)
    }

    pub(crate) fn stable_entity_id(&self) -> crate::StableEntityId {
        crate::StableEntityId {
            history: self.read_at.stream(),
            kind: self.debug_record_key().kind,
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
            historical,
            read_at,
            key,
            tracked,
            origin,
            binding,
        } = crate::topology::read_handle(bytes)?;
        Ok(Self {
            read_at,
            key: K::from_record_key(key),
            tracked,
            loaded: crate::topology::unbound(origin, binding, historical),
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
            (self.key.record_key(), self.debug_record_key()),
            (self.tracked, self.loaded),
            explicit,
            operation,
        )
        .map_err(|error| error.selection(K::selection(*self)))?
        .into_iter()
        .map(K::from_record_key)
        .collect())
    }

    pub(crate) fn key_at(&self, part: &Part, operation: &'static str) -> Result<K> {
        single(
            &self.keys_at(part, false, operation)?,
            self.debug_record_key(),
            operation,
        )
        .map_err(|error| error.selection(K::selection(*self)))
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

    pub(crate) fn mesh(&self, part: &Part, chord: f64, angle: f64) -> Result<crate::Mesh> {
        part.owners_mesh([self.checked(part, "mesh")?], chord, angle)
    }

    /// A new part of this owner alone, keeping its key and identity, whose product is that owner
    /// in the mode of `part`'s product.
    pub(crate) fn isolated(&self, part: &Part) -> Result<Part> {
        const OPERATION: &str = "isolated";
        let owner = self.checked(part, OPERATION)?;
        let (fork, _) = part
            .part()
            .fork_owners(&[owner])
            .map_err(|e| failed(OPERATION, e))?;
        let mut isolated = Part::from_part(fork).map_err(|e| e.during(OPERATION))?;
        // The product of an explicit source that leaves the owner out resolves to nothing here, and
        // one with a member an edit could not follow does not resolve.
        let inherited = match isolated.product_owners(OPERATION) {
            Ok(owners) => owners == [owner],
            Err(error) if error.kind == ErrorKind::Untracked => false,
            Err(error) => return Err(error),
        };
        if !inherited {
            let member = isolated
                .part()
                .product_member(owner)
                .map_err(|e| failed(OPERATION, e))?;
            isolated.edit_metadata(OPERATION, &[], |batch| {
                batch.set_product(Product::Explicit(BTreeSet::from([member])))
            })?;
        }
        Ok(isolated)
    }

    pub(crate) fn move_by(&self, part: &mut Part, location: &Location) -> Result<Self> {
        let owner = self.checked(part, "move_by")?;
        if location.pose() == golf_spaces::Rigid::IDENTITY {
            return Ok(*self);
        }
        let mut key = self.key_at(part, "move_by")?;
        part.edit_session("move_by", &[self.debug_record_key()], |op| {
            let change = op.move_owner_by(owner, location.pose().raw())?;
            key = K::replacement(change.changes(), key)?.ok_or(OperationError::Removed)?;
            Ok(())
        })?;
        Self::new(part.part(), key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Axis;
    use crate::Filter;
    use crate::ModellingSheet;

    #[test]
    fn an_owner_is_isolated_where_another_member_of_the_product_is_untracked() -> Result<()> {
        let cube = Part::cuboid(2., 2., 2., None)?;
        let ends = cube.faces().filter_by(&cube, &Filter::Parallel(Axis::Z))?;
        let mut part = ModellingSheet::from_faces(&cube, &ends)?;
        let [lost, kept]: [_; 2] = part
            .part()
            .sheets()
            .map(|(key, _)| key)
            .collect::<Vec<_>>()
            .try_into()
            .expect("a sheet of each end");
        let sheet = ModellingSheet::new(part.part(), kept)?;
        part.set_product(&[], &part.sheets(), &[])?;
        // An edit that cannot say what one sheet of the product became, as a sheet Boolean that
        // cannot decide an overlap records it.
        part.edit_session("forget", &[], |operation| {
            operation.record_unresolved(golf_core::part::Entity::Sheet(lost))?;
            let mut batch = operation.batch()?;
            batch.set_colour(None)?;
            batch.materialize()?;
            Ok(())
        })?;
        assert_eq!(
            part.product_sheets().map_err(|error| error.kind),
            Err(ErrorKind::Untracked)
        );
        let isolated = sheet.isolated(&part)?;
        let [there]: [_; 1] = sheet
            .resolve(&isolated)?
            .try_into()
            .expect("the sheet resolves to one sheet of its isolated part");
        assert_eq!(there.debug_record_key(), sheet.debug_record_key());
        assert!(!isolated.product_is_automatic());
        assert_eq!(isolated.product_sheets()?, [there]);
        assert_eq!(isolated.sheets(), [there]);
        Ok(())
    }
}
