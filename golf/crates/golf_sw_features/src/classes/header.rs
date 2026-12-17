/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The part object that `Config-<n>` holds, its header and the header's lists.

use crate::archive::MapObject;
use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::archive::list_u16;
use crate::classes::DocumentSettings;
use crate::classes::Named;
use crate::classes::PartSettings;
use crate::classes::document::document;
use crate::classes::sw_class;

sw_class! {
    /// The part at the root of a configuration.
    pub struct Part = "moPart_c" {
        /// The size of the first section, excluding this word.
        first: u32 => since(3400),
        /// The embedded header in older documents.
        header: Pointer => before(11000),
        /// Indices for the separate header and its external references.
        model_header: Vec<MapObject> = mapped => since(11000),
        /// The part flags and the document version in which the part was created.
        versions: [u32; 2],
        /// The name and id in older documents.
        old_name: Pointer => before(3400),
        /// The flags and id after the old name.
        old_flags: [u32; 3] => before(3400),
        /// The part name and id.
        named: Named => since(3400),
        /// A nonzero value precedes a list of features in the part stream.
        after_name: u32 => since(6000),
        /// Features stored with the part, including mate references.
        features: Vec<Pointer> = list_u16 => when(named.as_ref().is_none_or(|n| after_name.unwrap_or(n.after_id) != 0)),
        /// The part's visual properties.
        visual_properties: Pointer,
        /// The table of units follows the visual properties.
        units: Pointer => when(visual_properties != Pointer::Null),
        /// The component shared by feature and face references.
        component: Pointer => when(units.is_some()),
        /// Settings after the unit component.
        settings: Option<PartSettings> = settings(component),
        /// The second section, when the first section read to its end.
        document: Option<Box<DocumentSettings>> = document(first),
    }
}

sw_class! {
    /// The part's history, external references and saved bounds.
    pub struct Header = "moHeader_c" {
        /// Header format number.
        first: u32 => since(15000),
        /// Author names.
        authors: Pointer,
        /// A second string array.
        names: Pointer,
        /// The list of history entries.
        logs: Pointer,
        /// A time stamp.
        stamp: u32,
        /// Header flags.
        flags: u32,
        /// The external references, or null.
        ext_list: Pointer,
        /// The id before the document's own reference.
        ext_id: u32,
        /// The document's own reference.
        ext: Pointer,
        /// Three words before the creation time.
        values: [u32; 3],
        /// The creation time, also in the document reference.
        created: u32,
        /// Three words and a short.
        state: [u32; 3],
        /// The last two bytes of the state.
        state_end: u16,
        /// Two additional words in later documents.
        extra: u32 => since(3100),
        /// The second additional word.
        options: u32 => since(3400),
        /// Another time stamp.
        changed: u32 => since(4100),
        /// An optional object list.
        objects: Pointer => since(4100),
        /// Two words before the bounds flag.
        before_bounds: [u32; 2] => since(5000),
        /// Whether the file includes the bounds.
        has_bounds: u32 => since(5000),
        /// Three points and a length in metres.
        bounds: [f64; 10] => when(has_bounds == Some(1)),
        /// The last fields in a separate model header.
        indices: [i32; 3] => since(11000),
        /// A word after the indices.
        state_id: u32 => since(12000),
        /// Six words after the state id.
        data: [u32; 6] => since(13000),
        /// An additional word.
        mode: u32 => since(14000),
        /// Eight more words.
        settings: [u32; 8] => since(16000),
        /// Last word of the header.
        last: u32 => since(17000),
    }
}

sw_class! {
    /// A list of external document references.
    pub struct ExtObjectList = "moExtObjectList_c" {
        /// The references in map order.
        objects: Vec<Pointer> = list_u16,
    }
}

sw_class! {
    /// A reference to a document and configuration.
    pub struct ExtObject = "moExtObject_c" {
        /// A file definition in older files, a string handle for the path in later files.
        file: Pointer,
        /// A string handle for the document name.
        name: Pointer => since(4100),
        /// Document type, such as 2 for a part and 3 for an assembly.
        kind: u16,
        /// A byte before the creation time.
        flags: u8 => since(4100),
        /// The creation time.
        created: u32 => since(4100),
        /// The first additional string.
        first: String => since(9000),
        /// The second additional string.
        second: String => since(10000),
        /// The third additional string.
        third: String => since(13000),
        /// A byte after the strings.
        mark: u8 => since(4100),
        /// An additional flag.
        extra: u8 => since(14000),
        /// A word before the reference state.
        value: u32 => since(4100),
        /// Three words before the configuration.
        state: [i32; 3],
        /// The configuration name, which can be empty.
        configuration: String,
        /// Two words after the name.
        indices: [i32; 2],
        /// Another word after the indices.
        after: u32 => since(4100),
        /// The last word in recent documents.
        last: u32 => since(17000),
    }
}

sw_class! {
    /// The document name and path in early external references.
    pub struct ObjFileDef = "moObjFileDef_c" {
        /// A string handle for the document name.
        name: Pointer,
        /// The creation time.
        created: u32,
        /// A string handle for the path.
        path: Pointer,
        /// A second time stamp.
        changed: u32,
        /// A word after the time stamp.
        flags: u32,
    }
}

sw_class! {
    /// A shared string in an external reference.
    pub struct CStringHandle = "moCStringHandle_c" {
        /// The path or document name.
        text: String,
    }
}

sw_class! {
    /// MFC's `CStringArray`: a count and that many `CString`s.
    pub struct CStringArray = "su_CStringArray" {
        /// The strings.
        strings: Vec<String>,
    }
}

sw_class! {
    /// MFC's `CObList`: a count and that many object pointers.
    pub struct ObList = "suObList" {
        /// The objects.
        objects: Vec<Pointer>,
    }
}

sw_class! {
    /// One entry of the header's history: its stamps, an id and a name.
    pub struct Logs = "moLogs_c" {
        /// [`Stamp`]s, after a u16 count.
        stamps: Vec<Pointer> = list_u16,
        /// An id.
        id: u32,
        /// The name, such as `Part1`.
        name: String,
    }
}

sw_class! {
    /// A time stamp with a label.
    pub struct Stamp = "moStamp_c" {
        /// A u16.
        kind: u16,
        /// A u32.
        value: u32,
        /// The time.
        time: u32,
        /// The label, such as `Created`.
        label: String,
    }
}

sw_class! {
    /// The name of a feature, folder or other object, which the object writes first.
    pub struct NodeName = "moNodeName_c" {
        /// The name SolidWorks shows.
        name: String,
    }
}

/// One map index for each object of another section the stream maps ([`Reader::mapped`]).
fn mapped(r: &mut Reader<'_>) -> Result<Vec<MapObject>, ReadError> {
    Ok((0..r.mapped()).map(|_| r.map_object()).collect())
}

fn settings(
    r: &mut Reader<'_>,
    component: &Option<Pointer>,
) -> Result<Option<PartSettings>, ReadError> {
    if r.version() < 4100 || component.is_none() {
        return Ok(None);
    }
    PartSettings::read(r).map(Some)
}
