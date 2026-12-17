/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The scanner: object tags found by their bytes where no description of a class reads them.

use std::ops::Range;

use crate::archive::ClassTable;
use crate::archive::MapEntry;
use crate::archive::ReadBody;
use crate::archive::Reader;

/// Longest class name accepted in a new-class tag.
const MAX_CLASS_NAME: usize = 64;

/// The identifier that starts a SolidWorks zlib block.
const BLOCK_ID: [u8; 16] = [
    0x23, 0x1D, 0xD5, 0x71, 0xDA, 0x81, 0x48, 0xA2, 0xA8, 0x58, 0x98, 0xB2, 0x1B, 0x89, 0xEF, 0x99,
];

/// Most hidden entries added so the name class gets the index its
/// references give.
const MAX_NAME_RESYNC: u32 = 64;

/// `wBigObjectTag`: a u32 tag follows.
const BIG_TAG: u16 = 0x7FFF;

/// The bit of a u32 tag that names a class.
const BIG_CLASS_BIT: u32 = 0x8000_0000;

/// Last bytes of doubles of magnitude 2^-15 to 2^15, either sign.
const DOUBLE_HIGH_BYTES: [u8; 8] = [0x3E, 0x3F, 0x40, 0x41, 0xBE, 0xBF, 0xC0, 0xC1];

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
    /// An old-class tag the exact reader read, or one inside an object the
    /// scanner read with its class's description. Certain where the map's count is.
    Read,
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
    /// The descriptions to read objects of described classes with, and the
    /// writer's document version. The scanner reads such an object at its tag
    /// and skips its fields when they read.
    pub describe: Option<Describe>,
}

/// The class descriptions the scanner reads objects with.
#[derive(Clone, Copy, Debug)]
pub struct Describe {
    /// The writer's document version (`_MO_VERSION_<n>`).
    pub version: u32,
    /// The reader of a class's fields, by class name; `None` for a class without a description.
    pub classes: fn(&str) -> Option<ReadBody>,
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

/// A tag can also straddle the mantissa and exponent of a double. Require all five
/// preceding mantissa bytes to be nonzero. Otherwise a tag after a zero field with a
/// plausible first byte of its own would reject many real objects.
fn in_double(data: &[u8], pos: usize) -> bool {
    (DOUBLE_HIGH_BYTES.contains(&data[pos]) && double_ends_at(data, pos))
        || (data
            .get(pos + 2)
            .is_some_and(|b| DOUBLE_HIGH_BYTES.contains(b))
            && double_ends_at(data, pos + 2)
            && !data[pos - 5..pos].contains(&0))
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
/// double or a time stamp; a tag consumes its two bytes. Once the map passes
/// index `0x7ffe`, `ff 7f` and a u32 is a tag too: a class's with bit 31 set,
/// else a pointer to an earlier object, which is skipped. Each new class adds
/// two map entries (class and object) and each old-class tag one. An object of
/// a class that [`ScanRules::describe`] describes is read with its description
/// and its fields skipped, when they read.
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
            pos = object(
                data,
                (pos, end, TagKind::NewClass, class),
                table,
                rules,
                &mut out,
            );
            continue;
        }
        let Some(value) = u16_at(data, pos) else {
            break;
        };
        if value == BIG_TAG
            && table.count() >= u32::from(BIG_TAG)
            && let Some(big) = u32_at(data, pos + 2)
        {
            let index = big & !BIG_CLASS_BIT;
            if big & BIG_CLASS_BIT != 0 && table.is_class(index) {
                pos = object(
                    data,
                    (pos, pos + 6, TagKind::OldClass, index),
                    table,
                    rules,
                    &mut out,
                );
                continue;
            }
            if big & BIG_CLASS_BIT == 0 && index != 0 && index <= table.count() {
                pos += 6;
                continue;
            }
        }
        if value & 0x8000 != 0 && value != 0xFFFF {
            let class = u32::from(value & 0x7FFF);
            // A shifted class index can span the last byte of the owner's tag
            // and the first byte of the name tag. Keep the complete name.
            if name_at(data, pos + 1, rules.name_class) {
                pos += 1;
                continue;
            }
            let is_name = name_at(data, pos, rules.name_class);
            if is_name {
                pin_owner(data, pos, table, &mut out);
            }
            let is_component = table.class_name(class) == Some("moUnitComponent_c")
                && data.get(pos + 2..pos + 5) == Some(&[2, 0, 0][..]);
            let accept = table.is_class(class)
                && rules.root_class != Some(class)
                && (is_name || is_component || !(in_double(data, pos) || in_stamp(data, pos)));
            if accept {
                pos = object(
                    data,
                    (pos, pos + 2, TagKind::OldClass, class),
                    table,
                    rules,
                    &mut out,
                );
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

/// Records an object of `class` whose tag is at `at` and whose fields start at
/// `body`, found as `kind`. Returns where scanning goes on: after its fields when its class's
/// description reads them, else at `body`. A failed read leaves `table` as it was.
fn object(
    data: &[u8],
    (at, body, kind, class): (usize, usize, TagKind, u32),
    table: &mut ClassTable,
    rules: &ScanRules,
    out: &mut Scan,
) -> usize {
    let index = table.push(MapEntry::Object { class });
    out.objects.push(ObjectTag {
        offset: at,
        data: body,
        kind,
        class,
        index,
    });
    let Some((describe, read)) = rules.describe.and_then(|d| {
        let read = (d.classes)(table.class_name(class)?)?;
        Some((d, read))
    }) else {
        return body;
    };
    let before = table.count();
    let mut reader = Reader::new(
        data,
        body,
        describe.version,
        std::mem::take(table),
        describe.classes,
    );
    let read = read(&mut reader);
    let end = reader.pos();
    let (map, tags) = reader.into_parts();
    *table = map;
    match read {
        Ok(()) if !missed_tag(data, body, end, rules.name_class, &tags) => {
            out.objects.extend(tags);
            end
        }
        Ok(()) | Err(_) => {
            table.resize_to(before);
            body
        }
    }
}

fn name_at(data: &[u8], at: usize, class: Option<u32>) -> bool {
    class.and_then(|n| u16::try_from(n).ok()).is_some_and(|n| {
        data.get(at) == Some(&n.to_le_bytes()[0])
            && u16_at(data, at) == Some(n | 0x8000)
            && data.get(at + 2..at + 5) == Some(&[0xff, 0xfe, 0xff])
    })
}

/// A shifted map can give an unrelated class to an old tag. Even a successful read
/// of that class cannot consume a new class declaration or a name as scalar fields.
/// The exact walk has no such ambiguity and does not need this check.
fn missed_tag(
    data: &[u8],
    body: usize,
    end: usize,
    name_class: Option<u32>,
    tags: &[ObjectTag],
) -> bool {
    (body..end).any(|at| {
        let declaration = data[at] == 0xff && new_class_tag(data, at).is_some();
        let named = name_at(data, at, name_class);
        if !(declaration || named) {
            return false;
        }
        let Ok(i) = tags.binary_search_by_key(&at, |t| t.offset) else {
            return true;
        };
        // A wrongly identified surface can consume the owner's tag as a scalar
        // and then read the name itself as its feature reference.
        named && at >= body + 2 && data[at - 1] & 0x80 != 0 && (i == 0 || tags[i - 1].data != at)
    })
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

#[cfg(test)]
mod tests {
    use super::ClassTable;
    use super::ScanRules;
    use super::scan;

    #[test]
    fn an_overlapping_old_tag_cannot_take_the_first_byte_of_a_name() {
        let mut table = ClassTable::new();
        table.set_class(0x0d8b, "moAbsolutePoint_c");
        table.set_class(0x8d, "moNodeName_c");
        let bytes = [
            0x80, 0x8b, 0x8d, 0x80, 0xff, 0xfe, 0xff, 2, b'D', 0, b'1', 0,
        ];
        let rules = ScanRules {
            name_class: Some(0x8d),
            ..ScanRules::default()
        };
        let result = scan(&bytes, &mut table, &rules);
        assert_eq!(
            result.objects.iter().map(|o| o.offset).collect::<Vec<_>>(),
            [0, 2]
        );
        assert_eq!(result.pinned, 1);
    }

    #[test]
    fn a_shifted_surface_class_cannot_swallow_the_owner_of_a_name() {
        let mut table = ClassTable::new();
        table.set_class(1, "moSimpleSurfIdRep_c");
        table.set_class(2, "moNodeName_c");
        let mut bytes = vec![1, 0x80, 3, 0x80, 2, 0x80, 0xff, 0xfe, 0xff, 1, b'X', 0];
        bytes.extend([0; 4]);
        let rules = ScanRules {
            name_class: Some(2),
            describe: Some(super::Describe {
                version: 6000,
                classes: crate::classes::describe,
            }),
            ..ScanRules::default()
        };
        let scan = scan(&bytes, &mut table, &rules);
        assert_eq!(
            scan.objects.iter().map(|o| o.offset).collect::<Vec<_>>(),
            [0, 2, 4]
        );
    }

    #[test]
    fn a_tag_in_the_mantissa_of_eight_millimetres_takes_no_map_entry() {
        // In Telescopic Profile, 62 80 inside the double names the string handle class.
        let mut table = ClassTable::new();
        table.set_class(98, "moCStringHandle_c");
        let mut data = 0.008_f64.to_le_bytes().to_vec();
        data.extend(0x8062_u16.to_le_bytes());
        data.extend([0xff, 0xfe, 0xff, 0]);
        let result = scan(&data, &mut table, &ScanRules::default());
        assert_eq!(result.rejected, 1);
        assert_eq!(result.end_count, 99);
        assert_eq!(result.objects.len(), 1);
        assert_eq!(result.objects[0].offset, 8);
    }
}
