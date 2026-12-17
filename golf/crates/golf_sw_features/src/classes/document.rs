/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The part's second section, starting with its body table.

use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::classes::DrawingStandard;
use crate::classes::Named;
use crate::classes::PartTail;
use crate::classes::Views;
use crate::classes::body::list_u32;
use crate::classes::styles::styles;
use crate::classes::sw_class;

sw_class! {
    /// The body table and document settings.
    pub struct DocumentSettings {
        /// The size of this section, excluding the size field.
        size: u32 = section_size,
        /// A short and a word before the last body id.
        flags: u16,
        /// The word after the flags.
        state: u32,
        /// The highest body id allocated, initially 100.
        last_body: u32,
        /// The bodies, each an atom.
        bodies: Vec<Pointer> = list_u32,
        /// The version that created the document.
        created: u32,
        /// The last id allocated in the next table.
        last_id: u32,
        /// The high four bits select the format, the low 28 give the entry count.
        format_count: u32,
        /// Entries in the second format, eight words each.
        entries: Vec<[u32; 8]> = entries(format_count),
        /// The relation manager.
        relations: Pointer,
        /// The drawing standard for the document.
        standard: Option<Box<DrawingStandard>> = styles(relations),
        /// The lights, cameras and scene.
        environment: Pointer => when(standard.is_some()),
        /// The standard views.
        views: Views => when(environment.is_some()),
        /// Marks and view managers at the end of the part.
        tail: PartTail => when(views.is_some()),
    }
}

sw_class! {
    /// A body and the features associated with it.
    pub struct Atom = "moAtom_c" : Named as named {
        /// Two words and, in later files, a third.
        state: [u32; 2],
        /// The third word.
        extra: u32 => since(6000),
        /// Body id, as in body selections.
        id: u32,
        /// A body flag.
        flags: u32,
        /// Two feature ids.
        features: [u32; 2],
        /// Four state words.
        settings: [u32; 4],
        /// An index, usually -1.
        index: i32,
        /// Two time stamps with a word after each.
        stamps: [[u32; 2]; 2],
    }
}

// Both section lengths are checks on the field descriptions. Neither advances the reader.
pub(super) fn document(
    r: &mut Reader<'_>,
    first: &Option<u32>,
) -> Result<Option<Box<DocumentSettings>>, ReadError> {
    let Some((root, length)) = r.open().first().zip(*first) else {
        return Ok(None);
    };
    let read = r.pos().checked_sub(root.data + 4);
    if r.version() < 4700 || read != usize::try_from(length).ok() {
        return Ok(None);
    }
    DocumentSettings::read(r).map(Box::new).map(Some)
}

fn section_size(r: &mut Reader<'_>) -> Result<u32, ReadError> {
    let offset = r.pos();
    let size = r.u32()?;
    if usize::try_from(size).ok() != Some(r.remaining()) {
        return Err(ReadError::Value {
            offset,
            field: "second part section size",
        });
    }
    Ok(size)
}

fn entries(r: &mut Reader<'_>, format_count: &u32) -> Result<Vec<[u32; 8]>, ReadError> {
    use crate::archive::ArchiveRead;
    let count = format_count & 0x0fff_ffff;
    match format_count >> 28 {
        1 if count == 0 => Ok(Vec::new()),
        2 => (0..count).map(|_| <[u32; 8]>::read(r)).collect(),
        _ => Err(ReadError::Value {
            offset: r.pos() - 4,
            field: "part table format",
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::DocumentSettings;
    use crate::archive::ClassTable;
    use crate::archive::Pointer;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn atom_and_table_entries_precede_the_relation_manager() {
        let mut map = ClassTable::new();
        map.set_class(1, "moAtom_c");
        let mut bytes = vec![0; 10];
        bytes.extend(101_u32.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(0x8001_u16.to_le_bytes());
        bytes.extend([0; 78]);
        bytes.extend([0; 8]);
        bytes.extend(0x2000_0001_u32.to_le_bytes());
        bytes.extend([0; 32]);
        bytes.extend(2_u16.to_le_bytes());
        let size = u32::try_from(bytes.len() - 4).expect("small section");
        bytes[..4].copy_from_slice(&size.to_le_bytes());
        let mut r = Reader::new(&bytes, 0, 4700, map, describe);
        let settings = DocumentSettings::read(&mut r).expect("second section");
        assert_eq!(settings.bodies.len(), 1);
        assert_eq!(settings.entries.len(), 1);
        assert_eq!(settings.relations, Pointer::Old(2));
        assert!(r.at_end());
    }
}
