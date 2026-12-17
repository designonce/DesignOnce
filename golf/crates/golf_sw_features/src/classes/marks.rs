/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Persistent marks, face references and body identifiers.

use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::classes::body::list_u32;
use crate::classes::sw_class;

sw_class! {
    /// A persistent mark. A null pointer omits just this id. The following lists
    /// belong to the owner and are present in both cases.
    pub struct PMarkRecord = "moPMarkRecord_c" {
        /// The mark id.
        id: u32,
    }
}

sw_class! {
    /// The body feature's fields after its pointer to a persistent mark.
    pub struct MarkHeader {
        /// Four words before the first list.
        state: [u32; 4],
        /// Pairs of body ids.
        first: Vec<[u32; 2]> = list_u32,
        /// A word between the lists.
        flags: u32,
        /// A second list of pairs.
        second: Vec<[u32; 2]> = list_u32,
        /// Two words before the time stamps.
        options: [u32; 2],
        /// Whether a list of time stamps follows.
        has_stamps: u32 = stamp_flag => since(4700),
        /// Time stamps and indices.
        stamps: Vec<MarkStamp> = list_u32 => when(has_stamps == Some(1)),
    }
}

sw_class! {
    /// The lists and options after the mark pointer.
    pub struct BodyMarks : MarkHeader as header {
        /// Component faces and their identifiers.
        faces: Vec<MarkedFace> = list_u32,
        /// The marked bodies and final options.
        tail: MarkTail,
    }
}

sw_class! {
    /// The fields that follow the last face identifier.
    pub struct MarkTail {
        /// Body ids and their identifiers.
        bodies: Vec<MarkedBody> = list_u32,
        /// Five shorts after the lists.
        settings: [u16; 5],
        /// Another word after the lists.
        extra: u32 => since(7000),
    }
}

sw_class! {
    /// A time stamp and the index it identifies.
    pub struct MarkStamp {
        /// The time stamp.
        stamp: u32,
        /// The index, or -1 for an extended entry.
        index: i32,
        /// Four further words when the index is -1.
        extended: [u32; 4] => when(index == -1),
    }
}

sw_class! {
    /// A face with a persistent identifier.
    pub struct MarkedFace {
        /// A component face.
        face: Pointer,
        /// A short before the identifier.
        flags: u16,
        /// A GUID in the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx.
        guid: String,
    }
}

sw_class! {
    /// A body with a persistent identifier.
    pub struct MarkedBody {
        /// A body id from the selection.
        id: u32,
        /// A GUID in the same form as in a face entry.
        guid: String,
    }
}

fn stamp_flag(r: &mut Reader<'_>) -> Result<u32, ReadError> {
    let offset = r.pos();
    match r.u32()? {
        flag @ 0..=1 => Ok(flag),
        _ => Err(ReadError::Value {
            offset,
            field: "mark time stamps",
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::BodyMarks;
    use super::PMarkRecord;
    use crate::archive::ClassTable;
    use crate::archive::Pointer;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn a_null_mark_omits_only_the_id() {
        for (version, tag) in [(6000, 0_u16), (7000, 0x8001)] {
            let mut table = ClassTable::new();
            table.set_class(1, PMarkRecord::CLASS);
            let mut bytes = tag.to_le_bytes().to_vec();
            if tag != 0 {
                bytes.extend(27_u32.to_le_bytes());
            }
            bytes.extend([0; 16]);
            bytes.extend(1_u32.to_le_bytes());
            bytes.extend(101_u32.to_le_bytes());
            bytes.extend(102_u32.to_le_bytes());
            bytes.extend([0; 16]);
            bytes.extend(1_u32.to_le_bytes());
            bytes.extend(1_u32.to_le_bytes());
            bytes.extend(1234_u32.to_le_bytes());
            bytes.extend((-1_i32).to_le_bytes());
            bytes.extend([0; 16]);
            bytes.extend([0; 18]);
            if version >= 7000 {
                bytes.extend([0; 4]);
            }
            let mut r = Reader::new(&bytes, 0, version, table, describe);
            let mark = r.object().expect("mark");
            assert_eq!(mark == Pointer::Null, tag == 0);
            let marks = BodyMarks::read(&mut r).expect("body marks");
            assert_eq!(marks.header.first, [[101, 102]]);
            assert_eq!(
                marks.header.stamps.expect("time stamps")[0].extended,
                Some([0; 4])
            );
            assert!(r.at_end());
        }
    }
}
