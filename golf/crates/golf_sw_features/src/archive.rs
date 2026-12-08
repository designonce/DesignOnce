/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The MFC `CArchive` encoding SolidWorks uses for its object sections.
//!
//! [`scan`] finds the [`ObjectTag`]s of one stream and extends a [`ClassTable`], the map of
//! classes and objects that the streams of one archive share. [`read_cstring`] reads one string.

use std::ops::Range;

/// Longest class name accepted in a new-class tag.
const MAX_CLASS_NAME: usize = 64;

/// The identifier that starts a SolidWorks zlib block.
const BLOCK_ID: [u8; 16] = [
    0x23, 0x1D, 0xD5, 0x71, 0xDA, 0x81, 0x48, 0xA2, 0xA8, 0x58, 0x98, 0xB2, 0x1B, 0x89, 0xEF, 0x99,
];

/// Most hidden entries added so the name class gets the index its
/// references give.
const MAX_NAME_RESYNC: u32 = 64;

/// Last bytes of doubles of magnitude 2^-15 to 2^15, either sign.
const DOUBLE_HIGH_BYTES: [u8; 8] = [0x3E, 0x3F, 0x40, 0x41, 0xBE, 0xBF, 0xC0, 0xC1];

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
    pub(crate) fn count(&self) -> u32 {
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

    fn push(&mut self, entry: MapEntry) -> u32 {
        self.entries.push(entry);
        self.count()
    }

    /// Makes `index` a class of unknown name, growing the map with hidden
    /// entries when it is shorter. Returns whether the entry changed.
    fn pin_class(&mut self, index: u32, limit: u32) -> bool {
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

/// How the scanner found an object's tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagKind {
    /// A new-class tag: `ff ff`, schema, name length, name. Certain.
    NewClass,
    /// A u16 with the top bit set naming a class already in the map, accepted
    /// by the scanner's rules. Not certain: data can hold the same bytes.
    OldClass,
    /// An old-class tag right before a name object, whose class index the
    /// map did not hold; the index was added to the map as a class.
    Pinned,
}

/// The start of an object in a stream.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectTag {
    /// Offset of the tag in the stream.
    pub offset: usize,
    /// Offset of the object's first field.
    pub data: usize,
    /// How the tag was found.
    pub kind: TagKind,
    /// The map index of the object's class.
    pub class: u32,
    /// The object's own index in the map.
    pub index: u32,
}

/// One stream of an archive, scanned for object tags.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    /// Objects in stream order.
    pub objects: Vec<ObjectTag>,
    /// SolidWorks zlib blocks (feature bodies as XT), skipped by the scanner.
    pub blocks: Vec<Range<usize>>,
    /// The map's count before the stream.
    pub start_count: u32,
    /// The map's count after the stream.
    pub end_count: u32,
    /// Map indices the scanner had to add as classes (see [`TagKind::Pinned`]).
    pub pinned: usize,
    /// Candidates rejected because they lie inside a double or a time stamp.
    pub rejected: usize,
    /// Hidden entries added before the name class (see [`ScanRules::name_class`]).
    pub resynced: usize,
}

/// Rules the scanner applies.
#[derive(Clone, Debug, Default)]
pub struct ScanRules {
    /// Index of the name class (`moNodeName_c`), when known. Its tags anchor
    /// the objects that own a name, and its new-class tag is given this index.
    pub name_class: Option<u32>,
    /// Add a hidden map entry after the first object when the second class is
    /// not `moHeader_c` (the part's header is then stored in its own section).
    pub header_entry: bool,
    /// An index never read as an old-class tag: the document class, which has
    /// one object.
    pub root_class: Option<u32>,
}

/// Reads an MFC Unicode `CString` at `pos`: `ff fe ff`, a length in UTF-16
/// units (u8; `ff` then u16; `ffff` then u32), UTF-16LE. Returns the text and
/// the end offset; `None` when the bytes there are not one.
pub fn read_cstring(data: &[u8], pos: usize) -> Option<(String, usize)> {
    if data.get(pos..pos.checked_add(3)?)? != [0xFF, 0xFE, 0xFF] {
        return None;
    }
    let mut at = pos + 3;
    let mut len = usize::from(*data.get(at)?);
    at += 1;
    if len == 0xFF {
        len = usize::from(u16_at(data, at)?);
        at += 2;
        if len == 0xFFFF {
            len = usize::try_from(u32_at(data, at)?).ok()?;
            at += 4;
        }
    }
    let end = at.checked_add(len.checked_mul(2)?)?;
    let bytes = data.get(at..end)?;
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some((String::from_utf16_lossy(&units), end))
}

pub(crate) fn u16_at(data: &[u8], pos: usize) -> Option<u16> {
    let b = data.get(pos..pos.checked_add(2)?)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

pub(crate) fn u32_at(data: &[u8], pos: usize) -> Option<u32> {
    let b = data.get(pos..pos.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub(crate) fn i32_at(data: &[u8], pos: usize) -> Option<i32> {
    u32_at(data, pos).map(|v| i32::from_le_bytes(v.to_le_bytes()))
}

pub(crate) fn f64_at(data: &[u8], pos: usize) -> Option<f64> {
    let b = data.get(pos..pos.checked_add(8)?)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(b);
    Some(f64::from_le_bytes(a))
}

/// A new-class tag at `pos`: (schema, name, end).
pub(crate) fn new_class_tag(data: &[u8], pos: usize) -> Option<(u16, &str, usize)> {
    if u16_at(data, pos)? != 0xFFFF {
        return None;
    }
    let schema = u16_at(data, pos + 2)?;
    let len = usize::from(u16_at(data, pos + 4)?);
    if len == 0 || len > MAX_CLASS_NAME {
        return None;
    }
    let name = data.get(pos + 6..pos + 6 + len)?;
    let first_ok = name[0].is_ascii_alphabetic() || name[0] == b'_';
    if !first_ok || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_') {
        return None;
    }
    Some((schema, std::str::from_utf8(name).ok()?, pos + 6 + len))
}

/// Is `pos` the identifier of a SolidWorks zlib block framed by its length?
/// Returns the range from the identifier to the end of the block.
fn block_at(data: &[u8], pos: usize) -> Option<Range<usize>> {
    if data.get(pos..pos + 16)? != BLOCK_ID {
        return None;
    }
    let frame = usize::try_from(u32_at(data, pos.checked_sub(4)?)?).ok()?;
    let end = pos.checked_add(frame)?;
    (frame >= 24 && end <= data.len()).then_some(pos..end)
}

/// Does a plausible double end at `pos` (its last byte at `pos`)?
fn double_ends_at(data: &[u8], pos: usize) -> bool {
    let Some(start) = pos.checked_sub(7) else {
        return false;
    };
    let Some(x) = f64_at(data, start) else {
        return false;
    };
    let a = x.abs();
    x.is_finite() && a > 1e-7 && a < 1e7 && data.get(pos - 1).is_some_and(|b| *b != 0)
}

/// Is `pos` inside the 8-byte time stamp that follows `ff ff ff ff` in
/// feature headers (a FILETIME high word, `xx xx d2 01`, then the low word)?
fn in_stamp(data: &[u8], pos: usize) -> bool {
    (pos.saturating_sub(7)..=pos).any(|s| {
        s >= 4
            && data.get(s - 4..s) == Some(&[0xFF; 4][..])
            && data.get(s + 3) == Some(&0x01)
            && data.get(s + 2).is_some_and(|b| (0xB0..=0xEF).contains(b))
            && pos + 1 < s + 8
    })
}

/// Scans `data` for object tags, extending `table`.
///
/// New-class tags are certain. Old-class tags are u16s with the top bit set
/// whose index is a class in the map, except where they lie inside a plausible
/// double or a time stamp; a tag consumes its two bytes. Each new class adds
/// two map entries (class and object) and each old-class tag one.
pub fn scan(data: &[u8], table: &mut ClassTable, rules: &ScanRules) -> Scan {
    let mut out = Scan {
        start_count: table.count(),
        ..Scan::default()
    };
    let mut classes_seen = 0usize;
    let mut pos = 0usize;
    while pos + 1 < data.len() {
        if let Some(range) = block_at(data, pos) {
            pos = range.end;
            out.blocks.push(range);
            continue;
        }
        if let Some((schema, name, end)) = new_class_tag(data, pos) {
            classes_seen += 1;
            if classes_seen == 2
                && rules.header_entry
                && name != "moHeader_c"
                && out.objects.len() == 1
            {
                table.push(MapEntry::Hidden);
            }
            if let Some(n) = rules.name_class.filter(|_| name == "moNodeName_c") {
                // The name class's index is known from its references: entries
                // the count missed before it are added as hidden ones.
                let next = table.count().saturating_add(1);
                if n > next && n - next <= MAX_NAME_RESYNC {
                    (next..n).for_each(|_| {
                        table.push(MapEntry::Hidden);
                    });
                    out.resynced += (n - next) as usize;
                }
            }
            let class = table.push(MapEntry::Class {
                name: Some(name.to_string()),
                schema,
            });
            let index = table.push(MapEntry::Object { class });
            out.objects.push(ObjectTag {
                offset: pos,
                data: end,
                kind: TagKind::NewClass,
                class,
                index,
            });
            pos = end;
            continue;
        }
        let Some(value) = u16_at(data, pos) else {
            break;
        };
        if value & 0x8000 != 0 && value != 0xFFFF {
            let class = u32::from(value & 0x7FFF);
            let is_name = rules.name_class == Some(class)
                && data.get(pos + 2..pos + 5) == Some(&[0xFF, 0xFE, 0xFF][..]);
            if is_name {
                pin_owner(data, pos, table, &mut out);
            }
            let accept = table.is_class(class)
                && rules.root_class != Some(class)
                && (is_name
                    || !((DOUBLE_HIGH_BYTES.contains(&data[pos]) && double_ends_at(data, pos))
                        || in_stamp(data, pos)));
            if accept {
                let index = table.push(MapEntry::Object { class });
                out.objects.push(ObjectTag {
                    offset: pos,
                    data: pos + 2,
                    kind: TagKind::OldClass,
                    class,
                    index,
                });
                pos += 2;
                continue;
            }
            if table.is_class(class) {
                out.rejected += 1;
            }
        }
        pos += 1;
    }
    out.end_count = table.count();
    out
}

/// Before a name object at `pos`: when the two bytes before it are a
/// top-bit u16 the scan did not take as a tag, they are the owner's
/// old-class tag. Records it, adding its index to the map as a class when
/// the map does not have one there.
fn pin_owner(data: &[u8], pos: usize, table: &mut ClassTable, out: &mut Scan) {
    let Some(at) = pos.checked_sub(2) else {
        return;
    };
    if out.objects.last().is_some_and(|o| o.data == pos) {
        return;
    }
    let Some(value) = u16_at(data, at) else {
        return;
    };
    if value & 0x8000 == 0 || value == 0xFFFF {
        return;
    }
    let class = u32::from(value & 0x7FFF);
    // A u16 tag reaches at most index 0x7ffe, which bounds the growth.
    let limit = 0x7FFE;
    if !table.is_class(class) && !table.pin_class(class, limit) {
        return;
    }
    out.pinned += 1;
    let index = table.push(MapEntry::Object { class });
    out.objects.push(ObjectTag {
        offset: at,
        data: pos,
        kind: TagKind::Pinned,
        class,
        index,
    });
}
