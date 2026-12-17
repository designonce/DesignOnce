/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Features that operate on bodies.

use crate::archive::ArchiveRead;
use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::archive::list_u16;
use crate::classes::BodyMarks;
use crate::classes::Feature;
use crate::classes::sw_class;

sw_class! {
    /// The body selection at the start of a body feature.
    pub struct BodySelection {
        /// Five shorts before the input lists.
        state: [u16; 5],
        /// Whether another short follows the input lists.
        has_option: u16,
        /// A short before the first list.
        flags: u16,
        /// Input object references.
        inputs: Vec<Pointer> = list_u16,
        /// Whether there is a second list.
        has_outputs: u32,
        /// Output object references.
        outputs: Vec<Pointer> = list_u16 => when(has_outputs == 1),
        /// A short after the lists.
        option: u16 => when(has_option != 0),
        /// The selected body ids.
        ids: Vec<u32> = list_u32,
        /// Selection type.
        kind: u32,
        /// Whether the selection specifies groups of bodies.
        groups: u32,
    }
}

sw_class! {
    /// The ungrouped selection used by imported bodies.
    pub struct BodyFeature : Feature as feature {
        /// Input and output bodies.
        selection: BodySelection,
        /// The selection's ungrouped form.
        details: BodyDetails => when(selection.groups == 0),
    }
}

sw_class! {
    /// The fields after an ungrouped selection.
    pub struct BodyDetails {
        /// A word before the options.
        entry: u32,
        /// A short before the body flags.
        mode: u16,
        /// The body flags.
        flags: u16 => when(mode == 0),
        /// Nine shorts before the mark pointer.
        settings: [u16; 9] => when(mode == 0),
        /// A word before the mark pointer.
        state: u32 => when(mode == 0),
    }
}

sw_class! {
    /// An imported body and the name under which it was imported.
    pub struct BaseBody = "moBaseBody_c" : BodyFeature as body {
        /// Reject other selection forms before reading the mark.
        layout: () = grouped => when(body.details.is_none()),
        /// The persistent mark, or null.
        mark: Pointer,
        /// The marked faces and bodies.
        marks: BodyMarks,
        /// The first string, usually empty.
        source: String,
        /// A word before the name.
        flags: u32,
        /// The original name. The feature can have been renamed.
        name: String,
        /// A word after the name.
        state: u32 => since(12000),
    }
}

fn grouped(r: &mut Reader<'_>) -> Result<(), ReadError> {
    Err(ReadError::Value {
        offset: r.pos(),
        field: "grouped base body",
    })
}

/// A list with a 32-bit length, unlike MFC's variable-width count.
pub(super) fn list_u32<T: ArchiveRead>(r: &mut Reader<'_>) -> Result<Vec<T>, ReadError> {
    (0..r.u32()?).map(|_| T::read(r)).collect()
}

#[cfg(test)]
mod tests {
    use super::BodySelection;
    use crate::archive::ClassTable;
    use crate::archive::Pointer;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn selection_lists_have_different_count_widths() {
        let mut bytes = vec![0; 10];
        bytes.extend([1, 0, 0, 0]);
        bytes.extend([1, 0, 0, 0]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0, 0, 3, 0]);
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(101_u32.to_le_bytes());
        bytes.extend(102_u32.to_le_bytes());
        bytes.extend([0; 8]);
        let mut r = Reader::new(&bytes, 0, 10000, ClassTable::new(), describe);
        let body = BodySelection::read(&mut r).expect("selection");
        assert_eq!(body.inputs, [Pointer::Null]);
        assert_eq!(body.outputs, Some(Vec::new()));
        assert_eq!(body.option, Some(3));
        assert_eq!(body.ids, [101, 102]);
        assert!(r.at_end());
    }
}
