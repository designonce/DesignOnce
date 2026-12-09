/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fmt;
use std::hash::Hash;
use std::hash::Hasher;
use std::marker::PhantomData;
use std::num::NonZeroU32;
use std::ops::Index;
use std::ops::IndexMut;

use crate::Key;

/// Values stored under keys of the kind `T`. A key stops finding a value once the value is
/// removed, and the map never gives that key again: a slot whose version cannot rise further is
/// not used again.
pub struct SlotMap<T, V> {
    /// Index 0 is never used, so the first key has index 1.
    slots: Vec<Slot<V>>,
    /// The vacant slot the next insertion uses; `slots.len()` when there is none.
    free_head: u32,
    len: usize,
    kind: PhantomData<fn() -> T>,
}

#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
enum Slot<V> {
    /// `version` is odd.
    Occupied { version: NonZeroU32, value: V },
    /// `version` is even. `next_free` is the vacant slot after this one in the free list. A slot
    /// emptied at version `u32::MAX` has version 0 and is on no free list.
    Vacant { version: u32, next_free: u32 },
}

impl<T, V> SlotMap<T, V> {
    /// An empty map.
    pub fn new() -> Self {
        Self::with_capacity(0)
    }

    /// An empty map with room for `capacity` values before it allocates again.
    pub fn with_capacity(capacity: usize) -> Self {
        let mut slots = Vec::with_capacity(capacity + 1);
        slots.push(Slot::Vacant {
            version: 0,
            next_free: 0,
        });
        Self {
            slots,
            free_head: 1,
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

    /// Stores `value` and returns its new key. Uses the most recently emptied slot first.
    ///
    /// # Panics
    ///
    /// When the map already has `u32::MAX - 1` slots and none is free.
    pub fn insert(&mut self, value: V) -> Key<T> {
        self.insert_with_key(|_| value)
    }

    /// Inserts the value `make` gives for the key it will be stored under.
    ///
    /// # Panics
    ///
    /// When the map already has `u32::MAX - 1` slots and none is free.
    pub fn insert_with_key(&mut self, make: impl FnOnce(Key<T>) -> V) -> Key<T> {
        let index = self.free_head;
        if let Some(slot) = self.slots.get_mut(index as usize)
            && let Slot::Vacant { version, next_free } = *slot
        {
            let version = NonZeroU32::MIN | version;
            let key = Key::new(index, version);
            *slot = Slot::Occupied {
                version,
                value: make(key),
            };
            self.free_head = next_free;
            self.len += 1;
            return key;
        }
        assert!(
            self.slots.len() < u32::MAX as usize,
            "a SlotMap holds fewer than u32::MAX slots"
        );
        let index = self.slots.len() as u32;
        let key = Key::new(index, NonZeroU32::MIN);
        self.slots.push(Slot::Occupied {
            version: NonZeroU32::MIN,
            value: make(key),
        });
        self.free_head = index + 1;
        self.len += 1;
        key
    }

    /// Whether a value is stored under `key`.
    pub fn contains_key(&self, key: Key<T>) -> bool {
        self.get(key).is_some()
    }

    /// The value stored under `key`, or `None` when there is none.
    pub fn get(&self, key: Key<T>) -> Option<&V> {
        match self.slots.get(key.index() as usize)? {
            Slot::Occupied { version, value } if *version == key.nonzero_version() => Some(value),
            _ => None,
        }
    }

    /// The value stored under `key`, to change, or `None` when there is none.
    pub fn get_mut(&mut self, key: Key<T>) -> Option<&mut V> {
        match self.slots.get_mut(key.index() as usize)? {
            Slot::Occupied { version, value } if *version == key.nonzero_version() => Some(value),
            _ => None,
        }
    }

    /// Removes the value stored under `key` and returns it, or `None` when there is none. The key
    /// finds nothing afterwards.
    pub fn remove(&mut self, key: Key<T>) -> Option<V> {
        let index = key.index() as usize;
        match self.slots.get(index)? {
            Slot::Occupied { version, .. } if *version == key.nonzero_version() => {
                self.vacate(index)
            }
            _ => None,
        }
    }

    /// Empties the slot at `index` and puts it at the head of the free list, unless its version
    /// cannot rise further. Returns `None` when the slot is already vacant.
    fn vacate(&mut self, index: usize) -> Option<V> {
        let slot = self.slots.get_mut(index)?;
        let Slot::Occupied { version, .. } = *slot else {
            return None;
        };
        let retired = version.get() == u32::MAX;
        let vacant = Slot::Vacant {
            version: version.get().wrapping_add(1),
            next_free: if retired { 0 } else { self.free_head },
        };
        let Slot::Occupied { value, .. } = std::mem::replace(slot, vacant) else {
            return None;
        };
        if !retired {
            self.free_head = index as u32;
        }
        self.len -= 1;
        Some(value)
    }

    /// Removes every value. No key given before finds a value afterwards.
    pub fn clear(&mut self) {
        (1..self.slots.len()).for_each(|index| {
            let _ = self.vacate(index);
        });
    }

    /// Keeps the values for which `keep` returns `true`.
    pub fn retain(&mut self, mut keep: impl FnMut(Key<T>, &mut V) -> bool) {
        (1..self.slots.len()).for_each(|index| {
            let Slot::Occupied { version, value } = &mut self.slots[index] else {
                return;
            };
            if !keep(Key::new(index as u32, *version), value) {
                let _ = self.vacate(index);
            }
        });
    }

    /// In key order.
    pub fn iter(&self) -> impl Iterator<Item = (Key<T>, &V)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| match slot {
                Slot::Occupied { version, value } => {
                    Some((Key::new(index as u32, *version), value))
                }
                Slot::Vacant { .. } => None,
            })
    }

    /// In key order.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (Key<T>, &mut V)> {
        self.slots
            .iter_mut()
            .enumerate()
            .filter_map(|(index, slot)| match slot {
                Slot::Occupied { version, value } => {
                    Some((Key::new(index as u32, *version), value))
                }
                Slot::Vacant { .. } => None,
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

    /// The values, to change, in key order.
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.iter_mut().map(|(_, value)| value)
    }

    /// A map with `map` of each value under the same key. Both maps give the same keys to the same
    /// later insertions.
    pub fn try_map<U, E>(
        &self,
        mut map: impl FnMut(Key<T>, &V) -> Result<U, E>,
    ) -> Result<SlotMap<T, U>, E> {
        let slots = self
            .slots
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                Ok(match *slot {
                    Slot::Occupied { version, ref value } => Slot::Occupied {
                        version,
                        value: map(Key::new(index as u32, version), value)?,
                    },
                    Slot::Vacant { version, next_free } => Slot::Vacant { version, next_free },
                })
            })
            .collect::<Result<_, E>>()?;
        Ok(SlotMap {
            slots,
            free_head: self.free_head,
            len: self.len,
            kind: PhantomData,
        })
    }

    /// [`try_map`](Self::try_map) for a `map` that cannot fail.
    pub fn map<U>(&self, mut map: impl FnMut(Key<T>, &V) -> U) -> SlotMap<T, U> {
        match self.try_map(|key, value| Ok::<_, std::convert::Infallible>(map(key, value))) {
            Ok(mapped) => mapped,
            Err(never) => match never {},
        }
    }
}

/// Keeping keys across copies of a map and reading slots by index.
///
/// golf's part history uses these so that an edited copy of a part gives the same keys as the part
/// it came from. A map used on its own rarely needs them.
impl<T, V> SlotMap<T, V> {
    /// The key and value at the slot `index`, or `None` when it is empty. The slot may hold another
    /// value than when its index was read: check the value when that matters.
    pub fn occupied_at(&self, index: u32) -> Option<(Key<T>, &V)> {
        match self.slots.get(index as usize)? {
            Slot::Occupied { version, value } => Some((Key::new(index, *version), value)),
            _ => None,
        }
    }

    /// The versions of the empty slots, in index order. A slot that is never used again has
    /// version 0. With [`keys`](Self::keys) they are what
    /// [`with_key_order`](Self::with_key_order) needs to make a map that gives the same keys.
    pub fn vacant_versions(&self) -> Vec<u32> {
        self.slots
            .iter()
            .skip(1)
            .filter_map(|slot| match slot {
                Slot::Vacant { version, .. } => Some(*version),
                Slot::Occupied { .. } => None,
            })
            .collect()
    }

    /// An empty map whose first insertions get `keys`, in order. Every other slot is empty, with
    /// the next version from `vacancies` in index order, so keys a map gave before for those slots
    /// find nothing.
    ///
    /// `vacancies` is as [`vacant_versions`](Self::vacant_versions) gives it. Returns `None` when
    /// a key has index 0, an even version or an index past `keys.len() + vacancies.len()`, two keys
    /// share an index, a vacancy version is odd, or `vacancies` is too short.
    pub fn with_key_order(keys: &[Key<T>], vacancies: &[u32]) -> Option<Self> {
        let end = u32::try_from(keys.len().checked_add(vacancies.len())?.checked_add(1)?).ok()?;
        let mut map = Self::with_capacity(end as usize - 1);
        map.slots.resize_with(end as usize, || Slot::Vacant {
            version: 0,
            next_free: 0,
        });
        map.free_head = end;
        // next_free is nonzero on every slot reserved for a restored key.
        for key in keys.iter().rev() {
            let index = key.index();
            if index == 0 || key.version() % 2 == 0 {
                return None;
            }
            let slot = map.slots.get_mut(index as usize)?;
            if !matches!(slot, Slot::Vacant { next_free: 0, .. }) {
                return None;
            }
            *slot = Slot::Vacant {
                version: key.version() - 1,
                next_free: map.free_head,
            };
            map.free_head = index;
        }
        let mut generations = vacancies.iter().copied();
        let mut next_vacant = end;
        for (index, slot) in map.slots.iter_mut().enumerate().skip(1) {
            if matches!(slot, Slot::Vacant { next_free: 0, .. }) {
                let version = generations.next()?;
                if version % 2 != 0 {
                    return None;
                }
                // A removed slot at maximum generation is retired permanently.
                if version != 0 {
                    *slot = Slot::Vacant {
                        version,
                        next_free: next_vacant,
                    };
                    next_vacant = index as u32;
                }
            }
        }
        if let Some(last) = keys.last() {
            if let Slot::Vacant { next_free, .. } = &mut map.slots[last.index() as usize] {
                *next_free = next_vacant;
            }
        } else {
            map.free_head = next_vacant;
        }
        Some(map)
    }

    /// Removes the value stored under `key` and keeps its slot for that key: insertions do not
    /// use it, and [`restore_from`](Self::restore_from) can put a value back. Returns `None` when
    /// no value is stored under `key`.
    pub fn reserve(&mut self, key: Key<T>) -> Option<V> {
        let slot = self.slots.get_mut(key.index() as usize)?;
        if !matches!(slot, Slot::Occupied { version, .. } if *version == key.nonzero_version()) {
            return None;
        }
        let Slot::Occupied { value, .. } = std::mem::replace(
            slot,
            Slot::Vacant {
                version: 0,
                next_free: key.nonzero_version().get(),
            },
        ) else {
            return None;
        };
        self.len -= 1;
        Some(value)
    }

    /// Stores `original`'s value for `key` back under `key`, in a slot kept by
    /// [`reserve`](Self::reserve). Returns `false`, and changes nothing, when `original` has no
    /// value under `key` or this map did not reserve the slot for `key`.
    pub fn restore_from(&mut self, original: &Self, key: Key<T>) -> bool
    where
        V: Clone,
    {
        let Some(value) = original.get(key) else {
            return false;
        };
        let Some(slot) = self.slots.get_mut(key.index() as usize) else {
            return false;
        };
        if !matches!(slot, Slot::Vacant { version: 0, next_free } if *next_free == key.nonzero_version().get())
        {
            return false;
        }
        *slot = Slot::Occupied {
            version: key.nonzero_version(),
            value: value.clone(),
        };
        self.len += 1;
        true
    }
}

impl<T, V> Default for SlotMap<T, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, V: Clone> Clone for SlotMap<T, V> {
    fn clone(&self) -> Self {
        Self {
            slots: self.slots.clone(),
            free_head: self.free_head,
            len: self.len,
            kind: PhantomData,
        }
    }
}

impl<T, V: fmt::Debug> fmt::Debug for SlotMap<T, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

/// Equal when both maps hold equal values under the same keys. Their later insertions may still
/// give different keys.
impl<T, V: PartialEq> PartialEq for SlotMap<T, V> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && self
                .iter()
                .all(|(key, value)| other.get(key) == Some(value))
    }
}

impl<T, V: Eq> Eq for SlotMap<T, V> {}

impl<T, V: Hash> Hash for SlotMap<T, V> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_usize(self.len);
        self.iter().for_each(|entry| entry.hash(state));
    }
}

/// # Panics
///
/// When the key finds no value.
impl<T, V> Index<Key<T>> for SlotMap<T, V> {
    type Output = V;

    fn index(&self, key: Key<T>) -> &V {
        match self.get(key) {
            Some(value) => value,
            None => panic!("{key} finds no value in this SlotMap"),
        }
    }
}

/// # Panics
///
/// When the key finds no value.
impl<T, V> IndexMut<Key<T>> for SlotMap<T, V> {
    fn index_mut(&mut self, key: Key<T>) -> &mut V {
        match self.get_mut(key) {
            Some(value) => value,
            None => panic!("{key} finds no value in this SlotMap"),
        }
    }
}

/// A map is written as its slots and the head of its free list, so a map read back gives the same
/// keys to later insertions. Reading fails when the slots and free list are not ones a map makes.
#[cfg(feature = "serde")]
mod serde_impls {
    use std::fmt;
    use std::marker::PhantomData;

    use serde::Deserialize;
    use serde::Deserializer;
    use serde::Serialize;
    use serde::Serializer;
    use serde::de::Error;
    use serde::ser::SerializeStruct;

    use super::Slot;
    use super::SlotMap;

    impl<T, V: Serialize> Serialize for SlotMap<T, V> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut map = serializer.serialize_struct("SlotMap", 2)?;
            map.serialize_field("slots", &self.slots)?;
            map.serialize_field("free_head", &self.free_head)?;
            map.end()
        }
    }

    #[derive(Deserialize)]
    #[serde(rename = "SlotMap")]
    struct Raw<V> {
        slots: Vec<Slot<V>>,
        free_head: u32,
    }

    impl<'de, T, V: Deserialize<'de>> Deserialize<'de> for SlotMap<T, V> {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let Raw { slots, free_head } = Raw::deserialize(deserializer)?;
            let len = occupied(&slots, free_head).map_err(D::Error::custom)?;
            Ok(SlotMap {
                slots,
                free_head,
                len,
                kind: PhantomData,
            })
        }
    }

    enum Invalid {
        Sentinel,
        TooManySlots,
        Version(usize),
        FreeList(usize),
        Unlisted,
    }

    impl fmt::Display for Invalid {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::Sentinel => f.write_str("slot 0 is not vacant with version 0"),
                Self::TooManySlots => f.write_str("a SlotMap holds fewer than u32::MAX slots"),
                Self::Version(index) => write!(
                    f,
                    "slot {index} is occupied with an even version or vacant with an odd one"
                ),
                Self::FreeList(index) => write!(
                    f,
                    "the free list reaches slot {index}, which is not a vacant slot it has not reached before"
                ),
                Self::Unlisted => f.write_str("a vacant slot is not on the free list"),
            }
        }
    }

    /// The number of occupied slots, when the slots and free list are ones a map makes.
    fn occupied<V>(slots: &[Slot<V>], free_head: u32) -> Result<usize, Invalid> {
        if !matches!(slots.first(), Some(Slot::Vacant { version: 0, .. })) {
            return Err(Invalid::Sentinel);
        }
        if slots.len() >= u32::MAX as usize {
            return Err(Invalid::TooManySlots);
        }
        if let Some(index) = slots
            .iter()
            .enumerate()
            .skip(1)
            .position(|(_, slot)| match slot {
                Slot::Occupied { version, .. } => version.get() % 2 == 0,
                Slot::Vacant { version, .. } => version % 2 == 1,
            })
        {
            return Err(Invalid::Version(index + 1));
        }
        let mut reached = vec![false; slots.len()];
        let mut at = free_head as usize;
        while at != slots.len() {
            match slots.get(at) {
                Some(Slot::Vacant { version, next_free })
                    if at != 0 && *version != 0 && !reached[at] =>
                {
                    reached[at] = true;
                    at = *next_free as usize;
                }
                _ => return Err(Invalid::FreeList(at)),
            }
        }
        let vacant = slots[1..]
            .iter()
            .filter(|slot| matches!(slot, Slot::Vacant { .. }))
            .count();
        let retired = slots[1..]
            .iter()
            .filter(|slot| matches!(slot, Slot::Vacant { version: 0, .. }))
            .count();
        if reached.iter().filter(|&&r| r).count() != vacant - retired {
            return Err(Invalid::Unlisted);
        }
        Ok(slots.len() - 1 - vacant)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_emptied_at_the_last_version_is_not_used_again() {
        let mut map = SlotMap::<(), u8>::new();
        let key = map.insert(1);
        map.slots[1] = Slot::Occupied {
            version: NonZeroU32::MAX,
            value: 1,
        };
        let last = Key::new(key.index(), NonZeroU32::MAX);
        assert_eq!(map.remove(last), Some(1));
        let next = map.insert(2);
        assert_ne!(next.index(), key.index());
        assert_eq!(map.get(Key::new(key.index(), NonZeroU32::MIN)), None);
        let again = map.insert(3);
        assert_ne!(again.index(), key.index());
    }
}
