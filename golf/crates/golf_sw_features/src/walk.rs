/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reads a configuration's two streams in order: `Config-<n>`, then `ResolvedFeatures` with the
//! map `Config-<n>` left. Each is read exactly, with the descriptions of [`crate::classes`], up to
//! the first object the reader cannot read; the scanner reads the rest of the stream.

use crate::archive::ClassTable;
use crate::archive::Describe;
use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::archive::Scan;
use crate::archive::ScanRules;
use crate::archive::scan;
use crate::classes;
use crate::classes::ExplodedViews;
use crate::classes::ExtObjectList;
use crate::classes::Header;

/// How far the exact reader read one stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamRead {
    /// Whether it read every byte of the stream.
    pub to_end: bool,
    /// Offset where the scanner continued. This is the length for a complete stream.
    /// A partial description keeps the fields before its first unsupported field.
    /// A failed description restarts at the first field of the object.
    pub stopped_at: usize,
    /// The class of the object whose fields it could not read: a class without a description,
    /// one whose description does not fit the object, or the part object whose later fields are
    /// not described. `None` when it read to the end or stopped between top-level objects.
    pub stopped_class: Option<String>,
    /// Why it stopped; `None` when it read to the end or every object it began.
    pub error: Option<ReadError>,
    /// The objects it read, nested ones included.
    pub objects: usize,
}

/// One stream as the walk read it: its objects in stream order, from the exact reader and then
/// from the scanner.
pub(crate) struct Walked {
    /// The objects and the scanner's counts.
    pub scan: Scan,
    /// How far the exact reader read; `None` without the writer's document version.
    pub read: Option<StreamRead>,
}

/// Reads `Config-<n>`: its one object, the part. `model_header` is the configuration's
/// `ModelHeader` section, whose header and ext objects the part maps from document version 11000.
/// `name_class` is the name class's index found from the data alone, which the scanner uses.
pub(crate) fn configuration(
    data: &[u8],
    model_header: Option<&[u8]>,
    version: Option<u32>,
    table: &mut ClassTable,
    name_class: Option<u32>,
) -> Walked {
    let Some(version) = version else {
        let mut first = ClassTable::new();
        let rules = ScanRules {
            header_entry: true,
            ..ScanRules::default()
        };
        scan(data, &mut first, &rules);
        let rules = ScanRules {
            name_class: name_class.or_else(|| first.index_of("moNodeName_c")),
            header_entry: true,
            root_class: root_class(&first),
            describe: None,
        };
        return Walked {
            scan: scan(data, table, &rules),
            read: None,
        };
    };
    let mapped = model_header.and_then(|m| model_header_objects(m, version));
    walk(data, 0, version, table, name_class, |r| {
        if let Some(mapped) = mapped {
            r.set_mapped(mapped);
        }
        match r.object()? {
            Pointer::New { class, .. } => Ok(Some(class)),
            _ => Ok(None),
        }
    })
}

/// The objects of `ModelHeader` that `Config-<n>` maps: the header and each object of its ext
/// list. `None` where the header does not read.
fn model_header_objects(data: &[u8], version: u32) -> Option<u32> {
    let mut r = Reader::new(data, 0, version, ClassTable::new(), classes::describe);
    let Pointer::New { class, .. } = r.object().ok()? else {
        return None;
    };
    if r.map().class_name(class) != Some(Header::CLASS) || !r.at_end() {
        return None;
    }
    let list = r
        .tags()
        .iter()
        .find(|t| r.map().class_name(t.class) == Some(ExtObjectList::CLASS));
    match list {
        Some(tag) => Some(1 + u32::from(crate::archive::u16_at(data, tag.data)?)),
        None => Some(1),
    }
}

/// The final object of the part controls a field in the next stream. Its name
/// pointer is null and its child list empty, so it needs no previous map entries.
/// Require the complete manager even when the scanner found its declaration.
pub(crate) fn feature_trailer(data: &[u8], scan: &Scan, table: &ClassTable, version: u32) -> bool {
    let Some(tag) = scan
        .objects
        .iter()
        .rev()
        .find(|o| table.class_name(o.class) == Some(ExplodedViews::CLASS))
    else {
        return false;
    };
    let mut r = Reader::new(
        data,
        tag.data,
        version,
        ClassTable::new(),
        classes::describe,
    );
    ExplodedViews::read(&mut r).is_ok_and(|manager| r.at_end() && manager.has_trailer == Some(1))
}

/// Reads `ResolvedFeatures` from `start`, the u16 count of its top-level objects, with the map
/// `Config-<n>` left; without the document version, the scanner reads it from `start + 2`.
pub(crate) fn features(
    data: &[u8],
    start: usize,
    version: Option<u32>,
    table: &mut ClassTable,
    name_class: Option<u32>,
    has_trailer: bool,
) -> Walked {
    let Some(version) = version else {
        let body = start + 2;
        let rules = ScanRules {
            name_class,
            header_entry: false,
            root_class: root_class(table),
            describe: None,
        };
        let mut s = scan(data.get(body..).unwrap_or_default(), table, &rules);
        shift(&mut s, body);
        return Walked {
            scan: s,
            read: None,
        };
    };
    walk(data, start, version, table, name_class, |r| {
        let n = r.u16()?;
        for _ in 0..n {
            r.object()?;
        }
        if has_trailer {
            let offset = r.pos();
            if r.u32()? != 0 {
                return Err(ReadError::Value {
                    offset,
                    field: "feature trailer",
                });
            }
        }
        Ok(None)
    })
}

/// Reads `data` from `start` with `read`, which gives the class of an object whose later fields
/// are not described, then scans the rest. Where the reader fails inside an object, the object's
/// children are dropped from the map and the scanner starts at its first field.
/// An incomplete description stops deliberately and keeps its children.
fn walk(
    data: &[u8],
    start: usize,
    version: u32,
    table: &mut ClassTable,
    name_class: Option<u32>,
    read: impl FnOnce(&mut Reader<'_>) -> Result<Option<u32>, ReadError>,
) -> Walked {
    let start_count = table.count();
    let mut reader = Reader::new(
        data,
        start,
        version,
        std::mem::take(table),
        classes::describe,
    );
    let result = read(&mut reader);
    let pos = reader.pos();
    let failed = reader.open().last().copied();
    let (map, mut tags) = reader.into_parts();
    *table = map;
    let class_name = |table: &ClassTable, class: u32| table.class_name(class).map(str::to_owned);
    let (stopped_at, stopped_class, error) = match (result, failed) {
        (Ok(_), _) if pos == data.len() => (pos, None, None),
        (Ok(root), _) => (pos, root.and_then(|c| class_name(table, c)), None),
        // The prefix includes nested objects whose map entries the next fields can use.
        (Err(error @ ReadError::Incomplete { .. }), Some(object)) => {
            (pos, class_name(table, object.class), Some(error))
        }
        (Err(error), Some(object)) => {
            table.resize_to(object.index);
            tags.retain(|t| t.index <= object.index);
            (object.data, class_name(table, object.class), Some(error))
        }
        (Err(error), None) => (error.offset(), None, Some(error)),
    };
    let rules = ScanRules {
        name_class: name_class.or_else(|| table.index_of("moNodeName_c")),
        header_entry: false,
        root_class: root_class(table),
        describe: Some(Describe {
            version,
            classes: classes::describe,
        }),
    };
    let mut rest = scan(data.get(stopped_at..).unwrap_or_default(), table, &rules);
    shift(&mut rest, stopped_at);
    let read = StreamRead {
        to_end: stopped_at == data.len() && error.is_none(),
        stopped_at,
        stopped_class,
        error,
        objects: tags.len(),
    };
    tags.append(&mut rest.objects);
    rest.objects = tags;
    rest.start_count = start_count;
    Walked {
        scan: rest,
        read: Some(read),
    }
}

/// Moves the offsets of a scan of `data[by..]` to offsets in `data`.
fn shift(s: &mut Scan, by: usize) {
    s.objects.iter_mut().for_each(|o| {
        o.offset += by;
        o.data += by;
    });
    s.blocks
        .iter_mut()
        .for_each(|b| *b = b.start + by..b.end + by);
}

/// The document class: the map's first entry when it is the part, assembly or drawing object.
pub(crate) fn root_class(table: &ClassTable) -> Option<u32> {
    (1..=2).find(|&i| {
        table
            .class_name(i)
            .is_some_and(|n| matches!(n, "moPart_c" | "moAssembly_c" | "moDrawing_c"))
    })
}

#[cfg(test)]
mod tests {
    use super::features;
    use crate::archive::ClassTable;

    #[test]
    fn the_part_flag_controls_the_word_after_the_last_feature() {
        for (flag, word, complete) in [(false, 0_u32, false), (true, 0, true), (true, 1, false)] {
            let mut bytes = vec![0, 0];
            bytes.extend(word.to_le_bytes());
            let walked = features(&bytes, 0, Some(6000), &mut ClassTable::new(), None, flag);
            assert_eq!(walked.read.expect("known version").to_end, complete);
        }
    }
}
