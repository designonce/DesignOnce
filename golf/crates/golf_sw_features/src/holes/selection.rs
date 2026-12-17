/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Resume a scanned Hole Wizard feature at its selection of solid bodies.
//!
//! The sketches and threads are children in the middle of the feature header. The scanner
//! already records the component tags after them, even when it cannot name their owners.
//! A selection starts with a count and a solid body whose first field is such a component.
//! After the selection, read the mark, its lists and the end condition in stream order.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::archive::ClassTable;
use crate::archive::Pointer;
use crate::archive::Reader;
use crate::archive::Scan;
use crate::archive::TagKind;
use crate::archive::new_class_tag;
use crate::archive::u16_at;
use crate::archive::u32_at;
use crate::classes;
use crate::classes::BodyDetails;
use crate::classes::BodyIds;
use crate::classes::BodyMarks;
use crate::classes::CStringHandle;
use crate::classes::CompSolidBody;
use crate::classes::Component;
use crate::classes::ExtObject;
use crate::classes::FaceHeader;
use crate::classes::FaceSelection;
use crate::classes::FaceTail;
use crate::classes::HoleScope;
use crate::classes::MarkHeader;
use crate::classes::MarkTail;
use crate::classes::PMarkRecord;
use crate::classes::PlaneSelection;
use crate::classes::UnitComponent;

/// Bytes in the two words and the short before the first solid body.
const SCOPE_BYTES: usize = 10;
/// The first id SolidWorks assigns to a body.
const FIRST_BODY: u32 = 101;
/// Limits on alternatives when the scanner lost a surface class.
const MAX_ENDS: usize = 256;
/// Limit on nested patterns during recovery.
const MAX_PATTERNS: usize = 5;

/// The reader at the first word of the hole data, after the end condition and depth.
pub(super) fn after_selection<'a>(
    data: &'a [u8],
    scan: &Scan,
    table: &ClassTable,
    version: u32,
    range: Range<usize>,
) -> Option<(Reader<'a>, Option<u32>)> {
    let data = data.get(..range.end)?;
    let first = scan.objects.partition_point(|o| o.offset < range.start);
    let objects = scan.objects.get(first..)?;
    objects
        .iter()
        .take_while(|o| o.offset < range.end)
        .enumerate()
        .find_map(|(i, o)| {
            let (at, component) = match table.class_name(o.class)? {
                CompSolidBody::CLASS => (
                    o.offset,
                    u32::from(u16_at(data, o.data)?.checked_sub(0x8000)?),
                ),
                UnitComponent::CLASS => {
                    if i.checked_sub(1)
                        .and_then(|j| objects.get(j))
                        .is_some_and(|t| {
                            t.data == o.offset
                                && table.class_name(t.class) == Some(CompSolidBody::CLASS)
                        })
                    {
                        return None;
                    }
                    (o.offset.checked_sub(2)?, o.class)
                }
                _ => return None,
            };
            let scope = at.checked_sub(SCOPE_BYTES)?;
            if scope < range.start || u32_at(data, scope + 4)? != 1 {
                return None;
            }
            if at == o.offset {
                let mut map = table.clone();
                map.resize_to(o.index.checked_sub(if o.kind == TagKind::NewClass {
                    2
                } else {
                    1
                })?);
                let mut r = Reader::new(data, scope, version, map, classes::describe);
                if let Some(end) = read_selection(&mut r) {
                    return Some((r, end));
                }
            }
            // The scanner's map can be wrong past the first unsupported object. Give this
            // local read only the part and the component class, without changing that map.
            let mut map = ClassTable::new();
            map.resize_to(2);
            map.set_class(component, UnitComponent::CLASS);
            let mut r = Reader::new(data, scope, version, map, classes::describe);
            let selection = HoleScope::read(&mut r).ok()?;
            if selection.count == 0 || !matches!(selection.kind, 0 | 1 | 3) {
                return None;
            }
            for _ in 0..selection.count {
                class_tag(&mut r)?;
                face(&mut r, data, Following::Body)?;
                BodyIds::read(&mut r).ok()?;
            }
            before_mark(&mut r, selection.kind)?;
            marks(&mut r, data)?;
            let end = end_condition(&mut r, data, table)?;
            Some((r, end))
        })
}

/// Read with the map as it stood before the first selected body.
fn read_selection(r: &mut Reader<'_>) -> Option<Option<u32>> {
    let scope = HoleScope::read(r).ok()?;
    if scope.count == 0 || !matches!(scope.kind, 0 | 1 | 3) {
        return None;
    }
    for _ in 0..scope.count {
        let Pointer::New { class, .. } = r.object().ok()? else {
            return None;
        };
        if r.map().class_name(class)? != CompSolidBody::CLASS {
            return None;
        }
        BodyIds::read(r).ok()?;
    }
    before_mark(r, scope.kind)?;
    match r.object().ok()? {
        Pointer::Null => {}
        Pointer::New { class, .. } if r.map().class_name(class)? == PMarkRecord::CLASS => {}
        _ => return None,
    }
    let end = if r.version() < 4700 {
        MarkHeader::read(r).ok()?;
        None
    } else {
        BodyMarks::read(r).ok()?;
        let code = r.u32().ok()?;
        r.object().ok()?;
        Some(code)
    };
    r.f64().ok()?.is_finite().then_some(end)
}

fn before_mark(r: &mut Reader<'_>, kind: u32) -> Option<()> {
    // A grouped selection writes the body options after its last group.
    let flag = if kind == 3 {
        BodyDetails::read(r).ok()?.state?
    } else {
        r.u32().ok()?
    };
    (flag == 1).then_some(())
}

/// The mark can be null even in a hole with many marked faces.
fn marks(r: &mut Reader<'_>, data: &[u8]) -> Option<()> {
    if u16_at(data, r.pos())? == 0 {
        r.u16().ok()?;
    } else {
        class_tag(r)?;
        PMarkRecord::read(r).ok()?;
    }
    MarkHeader::read(r).ok()?;
    if r.version() < 4700 {
        return Some(());
    }
    for _ in 0..r.u32().ok()? {
        class_tag(r)?;
        face(r, data, Following::Guid)?;
        r.u16().ok()?;
        r.text().ok()?;
    }
    MarkTail::read(r).ok()?;
    Some(())
}

fn end_condition(r: &mut Reader<'_>, data: &[u8], table: &ClassTable) -> Option<Option<u32>> {
    if r.version() < 4700 {
        return r.f64().ok()?.is_finite().then_some(None);
    }
    let condition = r.u32().ok()?;
    if u16_at(data, r.pos())? == 0 {
        r.u16().ok()?;
    } else {
        class_tag(r)?;
        let class = class_tag(r)?;
        if table.class_name(class) == Some("moCompRefPlane_c") {
            classes::CompFeature::read(r).ok()?;
            PlaneSelection::read(r).ok()?;
        } else {
            face(r, data, Following::Selection)?;
            FaceSelection::read(r).ok()?;
        }
    }
    r.f64().ok()?.is_finite().then_some(Some(condition))
}

/// Read the tag of an inline object whose type follows from its position.
fn class_tag(r: &mut Reader<'_>) -> Option<u32> {
    let remaining = r.peek(r.remaining()).ok()?;
    match r.u16().ok()? {
        0xffff => {
            let (_, _, end) = new_class_tag(remaining, 0)?;
            r.bytes(end - 2).ok()?;
            Some(0)
        }
        0x7fff => r
            .u32()
            .ok()?
            .checked_sub(0x8000_0000)
            .filter(|&index| index != 0),
        tag @ 0x8001..=0xfffe => Some(u32::from(tag & 0x7fff)),
        _ => None,
    }
}

/// The field following a component's face reference.
#[derive(Clone, Copy)]
enum Following {
    Body,
    Guid,
    Selection,
}

impl Following {
    fn fits(self, data: &[u8], pos: usize) -> Option<()> {
        match self {
            Self::Body => {
                let count = usize::try_from(u32_at(data, pos)?).ok()?;
                let ids = data.get(pos + 4..pos + 4 + count.checked_mul(4)?)?;
                (!ids.is_empty()
                    && ids
                        .chunks_exact(4)
                        .all(|b| u32_at(b, 0).is_some_and(|id| id >= FIRST_BODY)))
                .then_some(())
            }
            Self::Guid => (data.get(pos + 2..pos + 6)? == [0xff, 0xfe, 0xff, 36]).then_some(()),
            Self::Selection => (u32_at(data, pos + 10)? == FIRST_BODY).then_some(()),
        }
    }
}

/// Read the counted identity list. With a shifted class map, an old tag alone cannot
/// distinguish the one-, two- and three-index surface classes. Keep the possible ends of
/// each identity and require a unique boundary with the next field of the owner.
fn face(r: &mut Reader<'_>, data: &[u8], following: Following) -> Option<()> {
    Component::read(r).ok()?;
    if !matches!(following, Following::Body) && r.u8().ok()? != 0 {
        r.text().ok()?;
    }
    class_tag(r)?;
    let header = FaceHeader::read(r).ok()?;
    let mut positions = BTreeSet::from([r.pos()]);
    for _ in 0..header.count {
        let mut next = BTreeSet::new();
        for pos in positions {
            if let Some(ends) = identity(data, pos, r.version(), 0) {
                next.extend(ends);
            }
        }
        if next.is_empty() || next.len() > MAX_ENDS {
            return None;
        }
        positions = next;
    }
    let mut ends = positions.into_iter().filter_map(|pos| {
        let mut tail = Reader::new(data, pos, r.version(), ClassTable::new(), classes::describe);
        let fields = FaceTail::read(&mut tail).ok()?;
        if fields.after != [0; 2] {
            return None;
        }
        following.fits(data, tail.pos())?;
        Some(tail.pos())
    });
    let end = ends.next()?;
    if ends.next().is_some() {
        return None;
    }
    r.bytes(end.checked_sub(r.pos())?).ok()?;
    Some(())
}

fn identity(data: &[u8], pos: usize, version: u32, depth: usize) -> Option<BTreeSet<usize>> {
    if depth > MAX_PATTERNS {
        return None;
    }
    if u16_at(data, pos)? < 0x8000 {
        return Some(BTreeSet::from([pos + 2]));
    }
    let mut r = Reader::new(data, pos, version, ClassTable::new(), classes::describe);
    if let Some((_, name, _)) = new_class_tag(data, pos)
        && !name.ends_with("IdRep_c")
    {
        return None;
    }
    class_tag(&mut r)?;
    if r.u16().ok()? != 0 {
        return None;
    }
    class_tag(&mut r)?;
    // An moFR_c usually refers back to the part. It can also introduce an external document.
    if u16_at(data, r.pos())? >= 0x8000 {
        class_tag(&mut r)?;
        let mut map = ClassTable::new();
        let file = u16_at(data, r.pos())?;
        if file >= 0x8000 {
            map.set_class(u32::from(file & 0x7fff), CStringHandle::CLASS);
        } else {
            map.resize_to(u32::from(file.max(u16_at(data, r.pos() + 2)?)));
        }
        r = Reader::new(data, r.pos(), version, map, classes::describe);
        ExtObject::read(&mut r).ok()?;
    } else {
        r.u16().ok()?;
    }
    r.i32().ok()?;
    r.u32().ok()?;
    let at = r.pos();
    if u16_at(data, at)? >= 0x8000 && u16_at(data, at + 2)? == 0 && u16_at(data, at + 4)? >= 0x8000
    {
        let seeds = identity(data, at, version, depth + 1)?;
        Some(
            seeds
                .into_iter()
                .flat_map(|seed| [seed, seed + 4, seed + 8])
                .collect(),
        )
    } else {
        Some(BTreeSet::from([at + 4, at + 8, at + 12]))
    }
}

#[cfg(test)]
mod tests {
    use super::after_selection;
    use crate::archive::ClassTable;
    use crate::archive::ObjectTag;
    use crate::archive::Scan;
    use crate::archive::TagKind;
    use crate::classes::CompSolidBody;
    use crate::classes::FaceReference;
    use crate::classes::PMarkRecord;
    use crate::classes::UnitComponent;

    #[test]
    fn a_hole_starts_after_its_body_mark_and_depth() {
        let mut table = ClassTable::new();
        table.set_class(3, CompSolidBody::CLASS);
        table.set_class(4, UnitComponent::CLASS);
        table.set_class(5, FaceReference::CLASS);
        table.set_class(6, PMarkRecord::CLASS);
        let mut bytes = vec![0; 4];
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        let tag = bytes.len();
        bytes.extend(0x8003_u16.to_le_bytes());
        bytes.extend(0x8004_u16.to_le_bytes());
        bytes.extend([2, 0, 0]);
        bytes.extend([0; 40]);
        bytes.extend(0x8005_u16.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0; 16]);
        bytes.extend(0x54b2_49ad_2594_c37d_u64.to_le_bytes().repeat(2));
        bytes.extend([0; 10]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(101_u32.to_le_bytes());
        bytes.extend(35_u32.to_le_bytes());
        bytes.extend([0; 8]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(0x8006_u16.to_le_bytes());
        bytes.extend(24_u32.to_le_bytes());
        bytes.extend([0; 62]);
        bytes.extend([0; 6]);
        bytes.extend(0.012_f64.to_le_bytes());
        let end = bytes.len();
        bytes.extend(1_u32.to_le_bytes());
        let mut scan = Scan::default();
        let read = |scan: &Scan| after_selection(&bytes, scan, &table, 7000, 0..bytes.len());
        assert!(read(&scan).is_none());
        scan.objects.push(ObjectTag {
            offset: tag,
            data: tag + 2,
            kind: TagKind::OldClass,
            class: 3,
            index: 7,
        });
        let (r, condition) = read(&scan).expect("body selection");
        assert_eq!(condition, Some(0));
        assert_eq!(r.pos(), end);
        assert_eq!(r.map().count(), 10);
        assert_eq!(table.count(), 6);
        // With only the component tag, the scanner can still follow the same selection.
        scan.objects[0] = ObjectTag {
            offset: tag + 2,
            data: tag + 4,
            kind: TagKind::OldClass,
            class: 4,
            index: 8,
        };
        assert_eq!(read(&scan).expect("component tag").0.pos(), end);
    }
}
