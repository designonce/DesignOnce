/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The fields every feature writes first, and the folders at the top of `ResolvedFeatures`.

use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::archive::list_u16;
use crate::classes::sw_class;

sw_class! {
    /// The name and id that every feature, folder and the part write first.
    pub struct Named {
        /// The [`NodeName`](crate::classes::NodeName).
        name: Pointer,
        /// Seven bytes after the name. Some features store a code at offset four.
        pad: [u8; 7],
        /// `0x40` or `0xc0` in the files seen.
        flags: u8,
        /// The feature id; -1 for objects without one.
        id: i32,
        /// A u32 after the id.
        after_id: u32,
        /// A second name, from document version 10000; usually empty.
        second_name: String => since(10000),
    }
}

sw_class! {
    /// The fields every feature and folder writes after its name: versions, dates, a third
    /// name and a `FILETIME`.
    pub struct Feature : Named as named {
        /// Nothing: fails before document version 4700, whose features write other fields.
        layout: () = from_4700,
        /// A short before the child list.
        gap: u16,
        /// An additional word before the count.
        after_gap: u32 => since(6000),
        /// The features inside this one, after a u16 count: a folder's contents, such as the
        /// cut list folders of a bodies folder or the design table of the configuration table
        /// folder.
        children: Vec<Pointer> = list_u16,
        /// Three words after the children.
        gap2: [u32; 3],
        /// A number: `0x65` for most folders.
        kind: u32,
        /// A u32.
        kind_extra: u32,
        /// A byte.
        state: u8,
        /// The document version that created the feature.
        created_version: u32,
        /// When the feature was created.
        created_date: u32,
        /// The document version that last changed it.
        version: u32,
        /// Two u32.
        unknown: [u32; 2],
        /// When it was last changed.
        date: u32,
        /// A u16.
        after_date: u16,
        /// A third name; usually empty.
        third_name: String,
        /// A byte.
        mark: u8,
        /// `ffff0000` in the files seen.
        mask: u32,
        /// A byte.
        mark2: u8,
        /// Eight `ff` bytes.
        ones: [u8; 8],
        /// -1 in the files seen.
        scale: f32,
        /// Twenty-four bytes.
        reserved: [u8; 24],
        /// `ffffffff` in the files seen.
        none: u32,
        /// A Windows `FILETIME`.
        filetime: u64,
        /// A u16.
        after_time: u16,
        /// A u32, from document version 10000.
        since_10000: u32 => since(10000),
        /// A u32, 1 in the files seen, from document version 11000.
        since_11000: u32 => since(11000),
    }
}

sw_class! {
    /// A folder with no fields of its own after the folder's two: comments, documents,
    /// equations, sensors, reference axes, configuration tables, tables and mesh
    /// bodies.
    pub struct Folder = "moCommentsFolder_c" : Feature as feature {
        /// 0 for the comments folder, 1 for the others seen.
        shown: u32,
        /// 0, from document version 11000.
        since_11000: u32 => since(11000),
    }
}

sw_class! {
    /// The material folder: the material's name.
    pub struct MaterialFolder = "moMaterialFolder_c" : Folder as folder {
        /// The material's name.
        material: String,
        /// A u32, from document version 6000.
        after_material: u32 => since(6000),
    }
}

sw_class! {
    /// The favorites folder.
    pub struct FavoriteFolder = "moFavoriteFolder_c" : Folder as folder {
        /// A u16, in document versions 6000 and 7000.
        old: u16 => versions(6000, 8000),
        /// Two u32, from document version 8000.
        values: [u32; 2] => since(8000),
    }
}

sw_class! {
    /// The history folder: the features it lists.
    pub struct HistoryFolder = "moHistoryFolder_c" : Folder as folder {
        /// `moHistoryFeatItemData_c` objects, after a u16 count.
        items: Vec<Pointer> = list_u16,
    }
}

sw_class! {
    /// The selection sets folder.
    pub struct SelectionSetFolder = "moSelectionSetFolder_c" : Folder as folder {
        /// The selection sets (`moSelectionSetData_c`), after a u16 count, from document
        /// version 8000.
        sets: Vec<Pointer> = list_u16 => since(8000),
        /// 1, from document version 8000.
        value: u32 => since(8000),
    }
}

sw_class! {
    /// A folder of bodies: solid or surface bodies, or those of a feature.
    pub struct SolidBodyFolder = "moSolidBodyFolder_c" : Folder as folder {
        /// Ten bytes, before document version 10000.
        old: [u8; 10] => before(10000),
        /// Ten bytes, from document version 10000.
        bytes: [u8; 10] => since(10000),
        /// The cut list's sort options (`moCutListSortOptions_c`), from document version 10000;
        /// null in most files.
        sort_options: Pointer => since(10000),
    }
}

/// The first document version whose features write the fields of [`Feature`].
const FEATURE_VERSION: u32 = 4700;

/// Fails before [`FEATURE_VERSION`].
fn from_4700(r: &mut Reader<'_>) -> Result<(), ReadError> {
    match r.version() >= FEATURE_VERSION {
        true => Ok(()),
        false => Err(ReadError::Value {
            offset: r.pos(),
            field: "layout",
        }),
    }
}

sw_class! {
    /// A history entry names its feature by reference.
    pub struct HistoryFeatItemData = "moHistoryFeatItemData_c" : Named as named {
        /// The component feature.
        feature: Pointer,
    }
}

sw_class! {
    /// The annotations folder and its two scale factors.
    pub struct DetailCabinet = "moDetailCabinet_c" : Feature as feature {
        /// The folder display state.
        shown: u32,
        /// Pointers after the display state.
        references: Vec<Pointer> = list_u16,
        /// The two scale factors.
        scale: [f64; 2],
        /// Options after the scale factors.
        options: u16,
        /// A word after the options.
        extra: u32 => since(11000),
        /// An additional word.
        state: u32 => since(12000),
    }
}

sw_class! {
    /// A folder with paired start and end entries.
    pub struct FeatureFolder = "moFtrFolder_c" : Folder as folder {
        /// The other entry of the pair.
        partner: Pointer,
        /// Two words after the pointer.
        flags: [u32; 2],
        /// A third word.
        extra: u32 => since(11000),
    }
}

sw_class! {
    /// A Notes folder in the annotations folder.
    pub struct NotesAreaFolder = "moNotesAreaFtrFolder_c" : FeatureFolder as pair {
        /// A word after the paired folder fields.
        options: u32,
    }
}
