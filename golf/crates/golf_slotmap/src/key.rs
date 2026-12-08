/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::cmp::Ordering;
use std::fmt;
use std::hash::Hash;
use std::hash::Hasher;
use std::marker::PhantomData;
use std::num::NonZeroU32;

/// A key into a [`SlotMap`](crate::SlotMap) of records of the kind `T`. `T` can be any type and
/// needs no traits.
pub struct Key<T> {
    index: u32,
    /// Odd for a key a map gave.
    version: NonZeroU32,
    kind: PhantomData<fn() -> T>,
}

impl<T> Key<T> {
    /// A key that no map gives.
    pub const fn null() -> Self {
        Self {
            index: u32::MAX,
            version: NonZeroU32::MIN,
            kind: PhantomData,
        }
    }

    /// Whether this is the [`null`](Self::null) key.
    pub fn is_null(self) -> bool {
        self == Self::null()
    }

    /// The key with this index and version, or `None` when `version` is zero. A map gives only
    /// keys with an odd version.
    pub fn from_parts(index: u32, version: u32) -> Option<Self> {
        Some(Self::new(index, NonZeroU32::new(version)?))
    }

    pub(crate) const fn new(index: u32, version: NonZeroU32) -> Self {
        Self {
            index,
            version,
            kind: PhantomData,
        }
    }

    /// The index of the key's slot in its map.
    pub fn index(self) -> u32 {
        self.index
    }

    /// The version of the key's slot when the key was given: odd for a key a map gave, never
    /// zero. Each insertion and removal at a slot raises its version by one.
    pub fn version(self) -> u32 {
        self.version.get()
    }

    pub(crate) fn nonzero_version(self) -> NonZeroU32 {
        self.version
    }

    /// The version in the high 32 bits and the index in the low 32 bits.
    pub fn to_bits(self) -> u64 {
        (u64::from(self.version.get()) << 32) | u64::from(self.index)
    }

    /// The key [`to_bits`](Self::to_bits) gave `bits`, or `None` when the version bits are zero.
    pub fn from_bits(bits: u64) -> Option<Self> {
        Self::from_parts(bits as u32, (bits >> 32) as u32)
    }

    /// The same index and version as a key of another kind.
    pub fn cast<U>(self) -> Key<U> {
        Key::new(self.index, self.version)
    }
}

impl<T> Clone for Key<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Key<T> {}

impl<T> Default for Key<T> {
    fn default() -> Self {
        Self::null()
    }
}

impl<T> PartialEq for Key<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.index, self.version) == (other.index, other.version)
    }
}

impl<T> Eq for Key<T> {}

/// Ordered by index, then by version.
impl<T> Ord for Key<T> {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.index, self.version).cmp(&(other.index, other.version))
    }
}

impl<T> PartialOrd for Key<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> Hash for Key<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.to_bits().hash(state);
    }
}

/// `3v1` for index 3 and version 1, or `null`.
impl<T> fmt::Display for Key<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_null() {
            f.write_str("null")
        } else {
            write!(f, "{}v{}", self.index, self.version)
        }
    }
}

/// `FaceKey(3v1)` for a key of the kind `Face`: the last path segment of `T`'s name, then
/// "Key".
impl<T> fmt::Debug for Key<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = std::any::type_name::<T>();
        let name = name.split('<').next().unwrap_or(name);
        let name = name.rsplit("::").next().unwrap_or(name);
        write!(f, "{name}Key({self})")
    }
}

/// A key is written as `{index, version}`, and reading one fails for a zero version.
#[cfg(feature = "serde")]
mod serde_impls {
    use std::num::NonZeroU32;

    use serde::Deserialize;
    use serde::Deserializer;
    use serde::Serialize;
    use serde::Serializer;

    use super::Key;

    #[derive(Serialize, Deserialize)]
    #[serde(rename = "Key")]
    struct Raw {
        index: u32,
        version: NonZeroU32,
    }

    impl<T> Serialize for Key<T> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            Raw {
                index: self.index,
                version: self.version,
            }
            .serialize(serializer)
        }
    }

    impl<'de, T> Deserialize<'de> for Key<T> {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let Raw { index, version } = Raw::deserialize(deserializer)?;
            Ok(Key::new(index, version))
        }
    }
}
