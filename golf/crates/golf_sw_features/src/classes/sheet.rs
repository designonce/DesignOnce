/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sheet metal bend note text and the values substituted into it.

use crate::archive::Pointer;
use crate::classes::sw_class;

sw_class! {
    /// The bend direction, angle and radius template.
    pub struct BendNoteFormat = "moBendNoteFormat_c" {
        /// Format string with angle bracket placeholders.
        template: String,
        /// The string map that supplies the placeholder values.
        replacements: Pointer,
    }
}

sw_class! {
    /// An MFC map with string keys and string values.
    pub struct StringMap = "su_CMapStringToString" {
        /// The key and value of each entry, in archive order.
        entries: Vec<[String; 2]>,
    }
}
