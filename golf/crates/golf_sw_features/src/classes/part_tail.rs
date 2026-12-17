/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Annotation views, persistent marks and the exploded view manager at the end of a part.

use crate::archive::Pointer;
use crate::archive::list_u16;
use crate::classes::Feature;
use crate::classes::View;
use crate::classes::body::list_u32;
use crate::classes::sw_class;

sw_class! {
    /// A view on which to display annotations.
    pub struct AnnotationView = "moAnnotationView_c" : View as view {
        /// A word before the optional reference plane.
        mode: u32,
        /// A component reference plane, for example on a custom annotation view.
        plane: Pointer,
        /// The plane definition, or null for a saved plane.
        definition: Pointer => when(plane != Pointer::Null),
        /// A word after the definition.
        reference: u32 => when(plane != Pointer::Null),
        /// Settings after the plane.
        options: [u32; 4],
        /// A short after the settings.
        kind: u16,
        /// A short and a word.
        flags: u16,
        /// The word before the additional fields.
        state: u32,
        /// An extra short.
        extra: u16 => since(10000),
        /// Four indices in later documents.
        indices: [i32; 4] => since(12000),
    }
}

sw_class! {
    /// An entry in the list of persistent marks.
    pub struct MarkEntry {
        /// The index.
        id: u32,
        /// A short after the index.
        flags: u16,
    }
}

sw_class! {
    /// The part's fields after the list of annotation views.
    pub struct PartTail {
        /// The last view id allocated.
        last_view: u32,
        /// The initial view id, normally 199.
        first_view: u32,
        /// The selected view ids.
        selected: Vec<u32> = list_u32,
        /// A short before the options.
        flags: u16,
        /// Annotation settings.
        settings: [u32; 2],
        /// A short before the favorites.
        before: u16,
        /// Saved geometric tolerance favorites.
        favorites: Vec<Pointer> = list_u16,
        /// Three more annotation settings.
        after_favorites: [u32; 3],
        /// An additional word before the mark.
        option: u32 => since(12000),
        /// A persistent mark, or null.
        mark: Pointer,
        /// A word before the marked items.
        state: u32,
        /// The marked items.
        entries: Vec<MarkEntry> = list_u32,
        /// Whether a feature follows.
        has_feature: u32,
        /// The feature and its state.
        feature: EmbeddedFeature => when(has_feature == 1),
        /// Two words before the extra options.
        options: [u32; 2],
        /// An additional word.
        kind: u32 => since(5000),
        /// Two more settings.
        mode: [u32; 2] => since(6000),
        /// Two more words.
        display: [u32; 2] => since(8000),
        /// A final word before the notes.
        extra: u32 => since(9000),
        /// The Notes Area view list.
        notes: Pointer => since(10000),
        /// A word after the list.
        after: u32 => since(10000),
        /// Two names.
        names: [String; 2] => since(11000),
        /// The cosmetic thread reference manager.
        threads: Pointer => since(11000),
        /// Bend note formatting.
        bend_notes: Pointer => since(12000),
        /// A word before the last byte flag.
        data: u32 => since(9000),
        /// The byte before the last options.
        flag: u8,
        /// Two settings.
        values: [u32; 2],
        /// An additional setting.
        setting: u32 => since(5000),
        /// The last word before the exploded view manager.
        last: u32 => since(6000),
        /// The exploded view manager.
        exploded: Pointer => since(5000),
    }
}

sw_class! {
    /// An inline feature with one additional word.
    pub struct EmbeddedFeature : Feature as feature {
        /// The state after the feature fields.
        state: u32,
    }
}

sw_class! {
    /// The cosmetic thread references of a part.
    pub struct ThreadReferences = "moCThreadRefMgr_c" {
        /// The references.
        references: Vec<Pointer> = list_u32,
    }
}

sw_class! {
    /// The exploded view manager and the last part settings.
    pub struct ExplodedViews = "moPrtExplViewManager_c" : Feature as feature {
        /// Three words before the indices.
        options: [u32; 3],
        /// Two indices, usually -1.
        indices: [i32; 2],
        /// A short before the id.
        flags: u16,
        /// The manager id.
        id: u32,
        /// Whether a word follows the top-level objects in ResolvedFeatures.
        has_trailer: u32 => since(6000),
        /// Two words after the flag.
        state: [u32; 2] => since(6000),
        /// Another word.
        extra: u32 => since(9000),
        /// Three additional words, including a body id.
        values: [u32; 3] => since(10000),
        /// The last word of the part.
        last: u32 => since(11000),
    }
}

#[cfg(test)]
mod tests {
    use super::PartTail;
    use crate::archive::ClassTable;
    use crate::archive::Pointer;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn an_empty_annotation_list_can_have_a_null_mark() {
        let mut bytes = 199_u32.to_le_bytes().repeat(2);
        bytes.extend([0; 32]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0; 25]);
        let mut r = Reader::new(&bytes, 0, 4700, ClassTable::new(), describe);
        let tail = PartTail::read(&mut r).expect("part tail");
        assert_eq!(tail.mark, Pointer::Null);
        assert!(tail.entries.is_empty());
        assert!(r.at_end());
    }
}
