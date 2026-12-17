/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The MFC `CArchive` encoding SolidWorks uses for its object sections.
//!
//! [`Reader`] reads values and objects exactly, as `CArchive` does, with the descriptions of
//! [`crate::classes`]. [`scan`] finds the [`ObjectTag`]s of a stream by their bytes, for the
//! objects of classes without a description. Both extend a [`ClassTable`], the map of classes and
//! objects that the streams of one archive share. [`read_cstring`] reads one string.

mod map;
mod reader;
mod scan;

pub use map::ClassTable;
pub(crate) use map::MapEntry;
pub use reader::ArchiveRead;
pub use reader::MapObject;
pub use reader::OpenObject;
pub use reader::Pointer;
pub use reader::ReadBody;
pub use reader::ReadError;
pub use reader::Reader;
pub use reader::list_u16;
pub use scan::Describe;
pub use scan::ObjectTag;
pub use scan::Scan;
pub use scan::ScanRules;
pub use scan::TagKind;
pub(crate) use scan::f64_at;
pub(crate) use scan::i32_at;
pub(crate) use scan::new_class_tag;
pub use scan::read_cstring;
pub use scan::scan;
pub(crate) use scan::u16_at;
pub(crate) use scan::u32_at;
