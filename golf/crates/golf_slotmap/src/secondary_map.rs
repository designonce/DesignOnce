/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fmt;
use std::hash::Hash;
use std::hash::Hasher;
use std::marker::PhantomData;
use std::num::NonZeroU32;

use crate::Key;

/// Values stored under keys a [`SlotMap`](crate::SlotMap) of the kind `T` gave. Inserting under
/// a key replaces a value under an older key with the same index.
pub struct SecondaryMap<T, V> {
    /// The version of the key each value is stored under, by the key's index.
    slots: Vec<Option<(NonZeroU32, V)>>,
    len: usize,
    kind: PhantomData<fn() -> T>,
}

/// A place for the value of one key in a [`SecondaryMap`], found by
/// [`SecondaryMap::entry`].
pub struct Entry<'a, V> {
    slot: &'a mut Option<(NonZeroU32, V)>,
    version: NonZeroU32,
    len: &'a mut usize,
}

impl<V: fmt::Debug> fmt::Debug for Entry<'_, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let current = match &*self.slot {
            Some((version, value)) if *version == self.version => Some(value),
            _ => None,
        };
        f.debug_struct("Entry")
            .field("version", &self.version)
            .field("value", &current)
            .finish()
    }
}

impl<'a, V> Entry<'a, V> {
    /// Stores `value` under the key and returns the value it replaces, including one stored under
    /// an older key with the same index.
    pub fn replace(self, value: V) -> Option<V> {
        if self.slot.is_none() {
            *self.len += 1;
        }
        self.slot
            .replace((self.version, value))
            .map(|(_, value)| value)
    }

    /// The value under the key, after storing the value `make` gives when there is none. A value
    /// under an older key with the same index is dropped first.
    pub fn or_insert_with(self, make: impl FnOnce() -> V) -> &'a mut V {
        let Self { slot, version, len } = self;
        match slot {
            Some((stored, _)) if *stored == version => {}
            Some(_) => *slot = None,
            None => *len += 1,
        }
        &mut slot.get_or_insert_with(|| (version, make())).1
    }

    /// The value under the key, after storing `value` when there is none. A value under an older
    /// key with the same index is dropped first.
    pub fn or_insert(self, value: V) -> &'a mut V {
        self.or_insert_with(|| value)
    }

    /// The value under the key, after storing [`Default::default`] when there is none. A value
    /// under an older key with the same index is dropped first.
    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }
}

impl<T, V> SecondaryMap<T, V> {
    /// An empty map.
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            len: 0,
            kind: PhantomData,
        }
    }

    /// The number of values stored.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the map stores no value.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether a value is stored under `key`. A key with the same index and another version finds
    /// nothing.
    pub fn contains_key(&self, key: Key<T>) -> bool {
        self.get(key).is_some()
    }

    /// The value stored under `key`, or `None` when there is none.
    pub fn get(&self, key: Key<T>) -> Option<&V> {
        match self.slots.get(key.index() as usize)? {
            Some((version, value)) if *version == key.nonzero_version() => Some(value),
            _ => None,
        }
    }

    /// The value stored under `key`, to change, or `None` when there is none.
    pub fn get_mut(&mut self, key: Key<T>) -> Option<&mut V> {
        match self.slots.get_mut(key.index() as usize)? {
            Some((version, value)) if *version == key.nonzero_version() => Some(value),
            _ => None,
        }
    }

    /// The place for `key`'s value, or `None` when the key has index [`u32::MAX`], as the null key
    /// does, or a value is stored under a newer key with the same index. The map makes room for
    /// every index up to the key's.
    pub fn entry(&mut self, key: Key<T>) -> Option<Entry<'_, V>> {
        if key.index() == u32::MAX {
            return None;
        }
        let index = key.index() as usize;
        if self.slots.len() <= index {
            self.slots.resize_with(index + 1, || None);
        }
        let slot = &mut self.slots[index];
        if slot
            .as_ref()
            .is_some_and(|(version, _)| key.version() < version.get())
        {
            return None;
        }
        Some(Entry {
            slot,
            version: key.nonzero_version(),
            len: &mut self.len,
        })
    }

    /// Stores `value` under `key` and returns the value stored under `key` before. Inserts
    /// nothing, and returns `None`, when the key has index [`u32::MAX`], as the null key does, or a
    /// value is stored under a newer key with the same index.
    pub fn insert(&mut self, key: Key<T>, value: V) -> Option<V> {
        let entry = self.entry(key)?;
        let current = matches!(entry.slot, Some((version, _)) if *version == entry.version);
        if entry.slot.is_none() {
            *entry.len += 1;
        }
        let old = entry.slot.replace((entry.version, value));
        old.filter(|_| current).map(|(_, value)| value)
    }

    /// Removes the value stored under `key` and returns it, or `None` when there is none.
    pub fn remove(&mut self, key: Key<T>) -> Option<V> {
        let slot = self.slots.get_mut(key.index() as usize)?;
        if !matches!(slot, Some((version, _)) if *version == key.nonzero_version()) {
            return None;
        }
        self.len -= 1;
        slot.take().map(|(_, value)| value)
    }

    /// Removes every value.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.len = 0;
    }

    /// In key order.
    pub fn iter(&self) -> impl Iterator<Item = (Key<T>, &V)> {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            let (version, value) = slot.as_ref()?;
            Some((Key::new(index as u32, *version), value))
        })
    }

    /// In key order.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (Key<T>, &mut V)> {
        self.slots
            .iter_mut()
            .enumerate()
            .filter_map(|(index, slot)| {
                let (version, value) = slot.as_mut()?;
                Some((Key::new(index as u32, *version), value))
            })
    }

    /// The keys that have a value, in key order.
    pub fn keys(&self) -> impl Iterator<Item = Key<T>> {
        self.iter().map(|(key, _)| key)
    }

    /// The values, in key order.
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, value)| value)
    }
}

impl<T, V> Default for SecondaryMap<T, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, V: Clone> Clone for SecondaryMap<T, V> {
    fn clone(&self) -> Self {
        Self {
            slots: self.slots.clone(),
            len: self.len,
            kind: PhantomData,
        }
    }
}

impl<T, V: fmt::Debug> fmt::Debug for SecondaryMap<T, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<T, V: PartialEq> PartialEq for SecondaryMap<T, V> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && self
                .iter()
                .all(|(key, value)| other.get(key) == Some(value))
    }
}

impl<T, V: Eq> Eq for SecondaryMap<T, V> {}

impl<T, V: Hash> Hash for SecondaryMap<T, V> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_usize(self.len);
        self.iter().for_each(|entry| entry.hash(state));
    }
}

impl<T, V> FromIterator<(Key<T>, V)> for SecondaryMap<T, V> {
    fn from_iter<I: IntoIterator<Item = (Key<T>, V)>>(iter: I) -> Self {
        let mut map = Self::new();
        iter.into_iter().for_each(|(key, value)| {
            let _ = map.insert(key, value);
        });
        map
    }
}

/// A map is written as a list of `(key, value)` pairs in key order, and read back as
/// [`FromIterator`] inserts them.
#[cfg(feature = "serde")]
mod serde_impls {
    use serde::Deserialize;
    use serde::Deserializer;
    use serde::Serialize;
    use serde::Serializer;

    use super::SecondaryMap;
    use crate::Key;

    impl<T, V: Serialize> Serialize for SecondaryMap<T, V> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.collect_seq(self.iter())
        }
    }

    impl<'de, T, V: Deserialize<'de>> Deserialize<'de> for SecondaryMap<T, V> {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            Ok(Vec::<(Key<T>, V)>::deserialize(deserializer)?
                .into_iter()
                .collect())
        }
    }
}
