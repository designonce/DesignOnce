/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! An exact reader of MFC `CArchive` data: numbers, strings, counts and objects, with the map of
//! classes and objects that `CArchive::ReadObject` keeps.

use crate::archive::ClassTable;
use crate::archive::MapEntry;
use crate::archive::ObjectTag;
use crate::archive::TagKind;

/// `CArchive`'s null pointer.
const NULL_TAG: u16 = 0;

/// `wNewClassTag`: a class written for the first time.
const NEW_CLASS_TAG: u16 = 0xFFFF;

/// `wBigObjectTag`: a u32 tag follows, once map indices pass `0x7FFE`.
const BIG_OBJECT_TAG: u16 = 0x7FFF;

/// `wClassTag`: the bit of a u16 tag that names a class.
const CLASS_TAG: u16 = 0x8000;

/// `dwBigClassTag`: the bit of a u32 tag that names a class.
const BIG_CLASS_TAG: u32 = 0x8000_0000;

/// The second u16 of a `CString` with UTF-16 text.
const UNICODE_MARK: u16 = 0xFFFE;

/// The first bytes of a `CString` of UTF-16 text: `ff`, then [`UNICODE_MARK`].
const UNICODE_START: [u8; 3] = [0xFF, 0xFE, 0xFF];

/// Maximum number of nested object descriptions on the call stack.
const MAX_NESTING: usize = 32;

/// Longest class name `CRuntimeClass::Load` accepts.
const MAX_CLASS_NAME: usize = 64;

/// Why the exact reader stopped.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The data ends inside a value.
    #[error("the data ends at {offset} inside a value")]
    End {
        /// Offset of the value.
        offset: usize,
    },
    /// A class tag names a map index that is not a class.
    #[error("the class tag at {offset} names entry {index}, which is not a class")]
    ClassTag {
        /// Offset of the tag.
        offset: usize,
        /// The map index the tag names.
        index: u32,
    },
    /// A pointer names a map index that is not an object read before it.
    #[error("the pointer at {offset} names entry {index}, which is not an object")]
    Pointer {
        /// Offset of the pointer.
        offset: usize,
        /// The map index the pointer names.
        index: u32,
    },
    /// A new-class tag whose name is not an identifier.
    #[error("the new-class tag at {offset} has no class name")]
    ClassName {
        /// Offset of the tag.
        offset: usize,
    },
    /// An object of a class that has no description.
    #[error("no description of {class} for the object at {offset}")]
    Undescribed {
        /// Offset of the object's first field.
        offset: usize,
        /// The class name.
        class: String,
    },
    /// The description ends at a known field boundary inside an object.
    #[error("no description of {field} at {offset}")]
    Incomplete {
        /// Offset of the first unread field.
        offset: usize,
        /// The field's name.
        field: &'static str,
    },
    /// A value that the description does not allow.
    #[error("{field} at {offset} does not have a value the description allows")]
    Value {
        /// Offset of the value.
        offset: usize,
        /// The field's name.
        field: &'static str,
    },
    /// A count larger than the bytes left could hold.
    #[error("the count {count} at {offset} is larger than the data")]
    Count {
        /// Offset of the count.
        offset: usize,
        /// The count.
        count: u64,
    },
}

impl ReadError {
    /// The offset where the reader stopped.
    pub fn offset(&self) -> usize {
        match self {
            Self::End { offset }
            | Self::ClassTag { offset, .. }
            | Self::Pointer { offset, .. }
            | Self::ClassName { offset }
            | Self::Undescribed { offset, .. }
            | Self::Incomplete { offset, .. }
            | Self::Value { offset, .. }
            | Self::Count { offset, .. } => *offset,
        }
    }
}

/// What a pointer field holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    /// The null pointer.
    Null,
    /// An object written here; its fields follow the tag.
    New {
        /// The object's map index.
        index: u32,
        /// The map index of its class.
        class: u32,
    },
    /// An object read earlier, by its map index.
    Old(u32),
}

/// An object `CArchive::MapObject` registers without writing it: it takes the next map index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapObject {
    /// The index it took.
    pub index: u32,
}

/// An object whose fields the reader is reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenObject {
    /// Offset of its tag.
    pub offset: usize,
    /// Offset of its first field.
    pub data: usize,
    /// The map index of its class.
    pub class: u32,
    /// Its own map index.
    pub index: u32,
}

/// Reads the body of an object of a class with a description.
pub type ReadBody = fn(&mut Reader<'_>) -> Result<(), ReadError>;

/// An exact reader of one stream of an archive.
#[derive(Clone, Debug)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    version: u32,
    map: ClassTable,
    tags: Vec<ObjectTag>,
    open: Vec<OpenObject>,
    mapped: u32,
    describe: fn(&str) -> Option<ReadBody>,
}

impl<'a> Reader<'a> {
    /// A reader of `data` from `pos`, written by document version `version`, continuing `map`.
    /// `describe` gives the reader of each described class's body.
    pub fn new(
        data: &'a [u8],
        pos: usize,
        version: u32,
        map: ClassTable,
        describe: fn(&str) -> Option<ReadBody>,
    ) -> Self {
        Self {
            data,
            pos,
            version,
            map,
            tags: Vec::new(),
            open: Vec::new(),
            mapped: 1,
            describe,
        }
    }

    /// The writer's document version (`_MO_VERSION_<n>`).
    pub fn version(&self) -> u32 {
        self.version
    }

    /// The objects of another section that the stream gives map indices with
    /// `CArchive::MapObject`: 1 unless [`set_mapped`](Self::set_mapped) says otherwise.
    pub fn mapped(&self) -> u32 {
        self.mapped
    }

    /// Sets [`mapped`](Self::mapped): for `Config-<n>`, the header in `ModelHeader` and the
    /// objects of its ext list.
    pub fn set_mapped(&mut self, mapped: u32) {
        self.mapped = mapped;
    }

    /// The offset of the next value.
    pub fn pos(&self) -> usize {
        self.pos
    }

    /// Whether every byte has been read.
    pub fn at_end(&self) -> bool {
        self.pos == self.data.len()
    }

    /// The number of bytes left in this stream.
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// The map as read so far.
    pub fn map(&self) -> &ClassTable {
        &self.map
    }

    /// The tags of the objects read so far, in stream order.
    pub fn tags(&self) -> &[ObjectTag] {
        &self.tags
    }

    /// The objects whose fields are being read, outermost first. After an error, the last is
    /// the object whose fields the reader could not read.
    pub fn open(&self) -> &[OpenObject] {
        &self.open
    }

    /// The map and the tags read.
    pub fn into_parts(self) -> (ClassTable, Vec<ObjectTag>) {
        (self.map, self.tags)
    }

    /// The next `n` bytes.
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], ReadError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|e| *e <= self.data.len())
            .ok_or(ReadError::End { offset: self.pos })?;
        let out = &self.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    /// The next `n` bytes, without reading them.
    pub fn peek(&self, n: usize) -> Result<&'a [u8], ReadError> {
        self.pos
            .checked_add(n)
            .and_then(|end| self.data.get(self.pos..end))
            .ok_or(ReadError::End { offset: self.pos })
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], ReadError> {
        let mut out = [0; N];
        out.copy_from_slice(self.bytes(N)?);
        Ok(out)
    }

    /// A u8.
    pub fn u8(&mut self) -> Result<u8, ReadError> {
        Ok(self.array::<1>()?[0])
    }

    /// A little-endian u16.
    pub fn u16(&mut self) -> Result<u16, ReadError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    /// A little-endian u32.
    pub fn u32(&mut self) -> Result<u32, ReadError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    /// A little-endian u64.
    pub fn u64(&mut self) -> Result<u64, ReadError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// A little-endian i16.
    pub fn i16(&mut self) -> Result<i16, ReadError> {
        Ok(i16::from_le_bytes(self.array()?))
    }

    /// A little-endian i32.
    pub fn i32(&mut self) -> Result<i32, ReadError> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    /// A little-endian f32.
    pub fn f32(&mut self) -> Result<f32, ReadError> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    /// A little-endian f64.
    pub fn f64(&mut self) -> Result<f64, ReadError> {
        Ok(f64::from_le_bytes(self.array()?))
    }

    /// `CArchive::ReadCount`: a u16; `ffff` then a u32; `ffffffff` then a u64. Fails when the
    /// count is larger than the bytes left, as each element takes at least one byte.
    pub fn count(&mut self) -> Result<usize, ReadError> {
        let offset = self.pos;
        let count = match self.u16()? {
            0xFFFF => match self.u32()? {
                0xFFFF_FFFF => self.u64()?,
                n => u64::from(n),
            },
            n => u64::from(n),
        };
        usize::try_from(count)
            .ok()
            .filter(|n| *n <= self.data.len() - self.pos)
            .ok_or(ReadError::Count { offset, count })
    }

    /// An MFC `CString`. The length is a u8; `ff` then a u16; `ff ffff` then a u32. A u16
    /// `fffe` in place of the length marks UTF-16 text, whose length in units follows in the same
    /// forms. Other text is one byte a character, read as Latin-1.
    pub fn cstring(&mut self) -> Result<String, ReadError> {
        let (units, wide) = self.string_length(false)?;
        match wide {
            true => {
                let bytes = self.bytes(
                    units
                        .checked_mul(2)
                        .ok_or(ReadError::End { offset: self.pos })?,
                )?;
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                Ok(String::from_utf16_lossy(&units))
            }
            false => Ok(self.bytes(units)?.iter().map(|&b| char::from(b)).collect()),
        }
    }

    /// A `CString` of UTF-16 text, the only form SOLIDWORKS writes. Other forms fail with
    /// [`ReadError::Value`], so that a description does not read arbitrary bytes as text.
    pub fn text(&mut self) -> Result<String, ReadError> {
        let offset = self.pos;
        match self.peek(UNICODE_START.len())? == UNICODE_START {
            true => self.cstring(),
            false => Err(ReadError::Value {
                offset,
                field: "text",
            }),
        }
    }

    fn string_length(&mut self, wide: bool) -> Result<(usize, bool), ReadError> {
        let offset = self.pos;
        let short = self.u8()?;
        if short != 0xFF {
            return Ok((usize::from(short), wide));
        }
        let length = match self.u16()? {
            UNICODE_MARK if !wide => return self.string_length(true),
            0xFFFF => self.u32()?,
            n => u32::from(n),
        };
        let length = usize::try_from(length).map_err(|_| ReadError::Count {
            offset,
            count: u64::from(length),
        })?;
        Ok((length, wide))
    }

    /// `CArchive::ReadObject`: a null pointer, an object read earlier, or a new object, whose
    /// class's description reads its fields. A new object takes the next map index, after its
    /// class when the class is new.
    ///
    /// # Errors
    ///
    /// [`ReadError::Undescribed`] for an object of a class without a description, after its tag;
    /// the reader is then at its first field.
    pub fn object(&mut self) -> Result<Pointer, ReadError> {
        let offset = self.pos;
        let tag = self.u16()?;
        let class = match tag {
            NULL_TAG => return Ok(Pointer::Null),
            NEW_CLASS_TAG => self.new_class(offset)?,
            BIG_OBJECT_TAG => {
                let big = self.u32()?;
                match big & BIG_CLASS_TAG {
                    0 => return self.old_object(offset, big),
                    _ => self.class_at(offset, big & !BIG_CLASS_TAG)?,
                }
            }
            t if t & CLASS_TAG != 0 => self.class_at(offset, u32::from(t & !CLASS_TAG))?,
            t => return self.old_object(offset, u32::from(t)),
        };
        if self.open.len() >= MAX_NESTING {
            return Err(ReadError::Value {
                offset,
                field: "object nesting",
            });
        }
        let index = self.map.push(MapEntry::Object { class });
        self.tags.push(ObjectTag {
            offset,
            data: self.pos,
            kind: match tag {
                NEW_CLASS_TAG => TagKind::NewClass,
                _ => TagKind::Read,
            },
            class,
            index,
        });
        self.open.push(OpenObject {
            offset,
            data: self.pos,
            class,
            index,
        });
        let name = self.map.class_name(class).unwrap_or_default().to_string();
        let read = (self.describe)(&name).ok_or(ReadError::Undescribed {
            offset: self.pos,
            class: name,
        })?;
        read(self)?;
        self.open.pop();
        Ok(Pointer::New { index, class })
    }

    /// `CArchive::MapObject`: the next map index, given to an object not written here.
    pub fn map_object(&mut self) -> MapObject {
        MapObject {
            index: self.map.push(MapEntry::Hidden),
        }
    }

    fn new_class(&mut self, offset: usize) -> Result<u32, ReadError> {
        let schema = self.u16()?;
        let length = usize::from(self.u16()?);
        let name = self.bytes(length)?;
        let valid = (1..=MAX_CLASS_NAME).contains(&length)
            && (name[0].is_ascii_alphabetic() || name[0] == b'_')
            && name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_');
        if !valid {
            return Err(ReadError::ClassName { offset });
        }
        let name = name.iter().map(|&b| char::from(b)).collect();
        Ok(self.map.push(MapEntry::Class {
            name: Some(name),
            schema,
        }))
    }

    fn class_at(&self, offset: usize, index: u32) -> Result<u32, ReadError> {
        match self.map.is_class(index) {
            true => Ok(index),
            false => Err(ReadError::ClassTag { offset, index }),
        }
    }

    fn old_object(&self, offset: usize, index: u32) -> Result<Pointer, ReadError> {
        match self.map.get(index) {
            Some(MapEntry::Object { .. } | MapEntry::Hidden) if index != 0 => {
                Ok(Pointer::Old(index))
            }
            _ => Err(ReadError::Pointer { offset, index }),
        }
    }
}

/// A value a description reads with [`Reader`].
pub trait ArchiveRead: Sized {
    /// Reads one value.
    ///
    /// # Errors
    ///
    /// The [`ReadError`] of the first value that does not read.
    fn read(r: &mut Reader<'_>) -> Result<Self, ReadError>;
}

macro_rules! numbers {
    ($($t:ident),*) => {$(
        impl ArchiveRead for $t {
            fn read(r: &mut Reader<'_>) -> Result<Self, ReadError> {
                r.$t()
            }
        }
    )*};
}

numbers!(u8, u16, u32, u64, i16, i32, f32, f64);

impl ArchiveRead for String {
    fn read(r: &mut Reader<'_>) -> Result<Self, ReadError> {
        r.text()
    }
}

impl ArchiveRead for Pointer {
    fn read(r: &mut Reader<'_>) -> Result<Self, ReadError> {
        r.object()
    }
}

impl ArchiveRead for MapObject {
    fn read(r: &mut Reader<'_>) -> Result<Self, ReadError> {
        Ok(r.map_object())
    }
}

/// A list read with [`Reader::count`] (`CArchive::ReadCount`) and that many elements.
impl<T: ArchiveRead> ArchiveRead for Vec<T> {
    fn read(r: &mut Reader<'_>) -> Result<Self, ReadError> {
        let n = r.count()?;
        (0..n).map(|_| T::read(r)).collect()
    }
}

impl<T: ArchiveRead, const N: usize> ArchiveRead for [T; N] {
    fn read(r: &mut Reader<'_>) -> Result<Self, ReadError> {
        let offset = r.pos();
        let items = (0..N).map(|_| T::read(r)).collect::<Result<Vec<_>, _>>()?;
        items.try_into().map_err(|_| ReadError::End { offset })
    }
}

/// A list of `u16` count and that many elements.
pub fn list_u16<T: ArchiveRead>(r: &mut Reader<'_>) -> Result<Vec<T>, ReadError> {
    let n = r.u16()?;
    (0..n).map(|_| T::read(r)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_lists_stop_at_the_depth_limit() {
        let mut table = ClassTable::new();
        table.set_class(1, "suObList");
        let bytes = [1, 0x80, 1, 0].repeat(MAX_NESTING + 1);
        let mut r = Reader::new(&bytes, 0, 9000, table, crate::classes::describe);
        assert_eq!(
            r.object(),
            Err(ReadError::Value {
                offset: MAX_NESTING * 4,
                field: "object nesting",
            })
        );
    }

    fn none(_: &str) -> Option<ReadBody> {
        None
    }

    fn leaf(name: &str) -> Option<ReadBody> {
        (name == "moLeaf_c").then_some(|r| r.u32().map(drop))
    }

    fn reader(data: &[u8], describe: fn(&str) -> Option<ReadBody>) -> Reader<'_> {
        Reader::new(data, 0, 18000, ClassTable::new(), describe)
    }

    #[test]
    fn cstrings_read_every_length_form() {
        let mut data = vec![2, b'a', b'b', 0xFF, 1, 0, b'c'];
        data.extend([0xFF, 0xFF, 0xFF, 1, 0, 0, 0, b'd']);
        data.extend([0xFF, 0xFE, 0xFF, 1, 0x41, 0x00]);
        data.extend([0xFF, 0xFE, 0xFF, 0xFF, 1, 0, 0xE9, 0x00]);
        data.extend([0xFF, 0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0, 0x42, 0x00]);
        let mut r = reader(&data, none);
        let strings = (0..6)
            .map(|_| r.cstring())
            .collect::<Result<Vec<_>, _>>()
            .expect("every form reads");
        assert_eq!(strings, ["ab", "c", "d", "A", "é", "B"]);
        assert!(r.at_end());
        assert_eq!(
            reader(&[2, b'a', b'b'], none).text(),
            Err(ReadError::Value {
                offset: 0,
                field: "text"
            })
        );
        assert_eq!(
            reader(&[0xFF, 0xFE, 0xFF, 2, 0x41], none).cstring(),
            Err(ReadError::End { offset: 4 })
        );
    }

    #[test]
    fn counts_read_their_three_forms_and_refuse_more_than_the_data() {
        let mut data = vec![3, 0, 0xFF, 0xFF, 2, 0, 0, 0];
        data.extend([0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0, 0, 0, 0, 0]);
        // The one element the last count counts.
        data.push(0);
        let mut r = reader(&data, none);
        assert_eq!((r.count(), r.count(), r.count()), (Ok(3), Ok(2), Ok(1)));
        assert_eq!(
            reader(&[9, 0, 1], none).count(),
            Err(ReadError::Count {
                offset: 0,
                count: 9
            })
        );
    }

    #[test]
    fn objects_take_map_indices_in_order_and_old_pointers_resolve() {
        let mut data = vec![0xFF, 0xFF, 1, 0, 8, 0];
        data.extend(b"moLeaf_c");
        data.extend([1, 0, 0, 0]);
        // A second object of class 1, the first again, null, a map entry, then a pointer to it.
        data.extend([0x01, 0x80, 2, 0, 0, 0]);
        data.extend([0x02, 0x00, 0x00, 0x00]);
        data.extend([0x04, 0x00]);
        let mut r = reader(&data, leaf);
        assert_eq!(r.object(), Ok(Pointer::New { index: 2, class: 1 }));
        assert_eq!(r.object(), Ok(Pointer::New { index: 3, class: 1 }));
        assert_eq!(r.object(), Ok(Pointer::Old(2)));
        assert_eq!(r.object(), Ok(Pointer::Null));
        assert_eq!(r.map_object(), MapObject { index: 4 });
        assert_eq!(r.object(), Ok(Pointer::Old(4)));
        assert!(r.at_end());
        let kinds = r.tags().iter().map(|t| t.kind).collect::<Vec<_>>();
        assert_eq!(kinds, [TagKind::NewClass, TagKind::Read]);
    }

    #[test]
    fn big_tags_name_classes_and_objects_past_index_0x7ffe() {
        let mut map = ClassTable::new();
        map.resize_to(0x8000);
        map.set_class(0x8001, "moLeaf_c");
        let mut data = vec![0xFF, 0x7F];
        data.extend((0x8001u32 | BIG_CLASS_TAG).to_le_bytes());
        data.extend([5, 0, 0, 0]);
        data.extend([0xFF, 0x7F]);
        data.extend(0x8002u32.to_le_bytes());
        let mut r = Reader::new(&data, 0, 18000, map, leaf);
        assert_eq!(
            r.object(),
            Ok(Pointer::New {
                index: 0x8002,
                class: 0x8001
            })
        );
        assert_eq!(r.object(), Ok(Pointer::Old(0x8002)));
        assert!(r.at_end());
    }

    #[test]
    fn tags_and_pointers_that_do_not_resolve_stop_the_reader() {
        let mut data = vec![0xFF, 0xFF, 1, 0, 8, 0];
        data.extend(b"moLeaf_c");
        data.extend([1, 0, 0, 0]);
        let with_tail = |tail: &[u8]| [data.as_slice(), tail].concat();
        // Index 2 is an object, not a class; index 1 a class, not an object; 9 is past the map.
        for (tail, error) in [
            (
                [0x02, 0x80],
                ReadError::ClassTag {
                    offset: 18,
                    index: 2,
                },
            ),
            (
                [0x01, 0x00],
                ReadError::Pointer {
                    offset: 18,
                    index: 1,
                },
            ),
            (
                [0x09, 0x00],
                ReadError::Pointer {
                    offset: 18,
                    index: 9,
                },
            ),
        ] {
            let bytes = with_tail(&tail);
            let mut r = reader(&bytes, leaf);
            assert!(r.object().is_ok());
            assert_eq!(r.object(), Err(error));
        }
        let mut undescribed = vec![0xFF, 0xFF, 1, 0, 5, 0];
        undescribed.extend(b"moX_c");
        assert_eq!(
            reader(&undescribed, leaf).object(),
            Err(ReadError::Undescribed {
                offset: 11,
                class: "moX_c".to_owned()
            })
        );
    }
}
