/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The map of classes and objects that `CArchive` keeps while it reads.

/// What an index of the archive's map stands for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MapEntry {
    /// A class, with its name when its new-class tag was read.
    Class { name: Option<String>, schema: u16 },
    /// An object of the class at this index of the map.
    Object { class: u32 },
    /// An entry the writer added without a tag in the data.
    Hidden,
}

/// The archive's map: index 0 is the null reference, then one entry per class
/// and object in the order the writer met them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClassTable {
    entries: Vec<MapEntry>,
}

impl ClassTable {
    /// A map that holds only the null reference at index 0.
    pub fn new() -> Self {
        Self {
            entries: vec![MapEntry::Hidden],
        }
    }

    /// The number of indices given out so far.
    pub fn count(&self) -> u32 {
        u32::try_from(self.entries.len().saturating_sub(1)).unwrap_or(u32::MAX)
    }

    pub(crate) fn get(&self, index: u32) -> Option<&MapEntry> {
        self.entries.get(usize::try_from(index).ok()?)
    }

    /// The class name at `index`, when the entry is a class whose name is known.
    pub fn class_name(&self, index: u32) -> Option<&str> {
        match self.get(index)? {
            MapEntry::Class { name, .. } => name.as_deref(),
            _ => None,
        }
    }

    pub(crate) fn is_class(&self, index: u32) -> bool {
        matches!(self.get(index), Some(MapEntry::Class { .. }))
    }

    /// The lowest index of a class with this name.
    pub(crate) fn index_of(&self, name: &str) -> Option<u32> {
        self.entries
            .iter()
            .position(|e| matches!(e, MapEntry::Class { name: Some(n), .. } if n == name))
            .and_then(|i| u32::try_from(i).ok())
    }

    /// Grows with hidden entries, or drops entries, so the count is `count`.
    pub(crate) fn resize_to(&mut self, count: u32) {
        if let Some(n) = usize::try_from(count).ok().and_then(|n| n.checked_add(1)) {
            self.entries.resize(n, MapEntry::Hidden);
        }
    }

    /// Makes `index` the class `name`, growing the map when needed.
    pub fn set_class(&mut self, index: u32, name: &str) {
        let Ok(i) = usize::try_from(index) else {
            return;
        };
        if index == 0 || i > self.entries.len().saturating_add(1 << 20) {
            return;
        }
        if i >= self.entries.len() {
            self.entries.resize(i + 1, MapEntry::Hidden);
        }
        self.entries[i] = MapEntry::Class {
            name: Some(name.to_string()),
            schema: 0,
        };
    }

    pub(crate) fn push(&mut self, entry: MapEntry) -> u32 {
        self.entries.push(entry);
        self.count()
    }

    /// Makes `index` a class of unknown name, growing the map with hidden
    /// entries when it is shorter. Returns whether the entry changed.
    pub(crate) fn pin_class(&mut self, index: u32, limit: u32) -> bool {
        let Ok(i) = usize::try_from(index) else {
            return false;
        };
        if index == 0 || index > limit {
            return false;
        }
        if i >= self.entries.len() {
            self.entries.resize(i + 1, MapEntry::Hidden);
        }
        match &self.entries[i] {
            MapEntry::Class { .. } => false,
            _ => {
                self.entries[i] = MapEntry::Class {
                    name: None,
                    schema: 0,
                };
                true
            }
        }
    }
}
