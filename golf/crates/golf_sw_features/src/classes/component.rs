/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! References to the part and to features within it.

use crate::archive::Pointer;
use crate::classes::sw_class;

sw_class! {
    /// The part that owns a component reference.
    pub struct UnitComponent = "moUnitComponent_c" {
        /// A pointer back to the part.
        part: Pointer,
        /// The component flag.
        flags: u8,
    }
}

sw_class! {
    /// The fields common to component references.
    pub struct Component {
        /// The component that owns the entity.
        component: Pointer,
        /// Reference flags.
        flags: u32,
        /// Two object identifiers.
        ids: [u32; 2],
        /// A word after the ids.
        data: u32,
        /// Five additional words.
        details: [u32; 5] => since(4100),
        /// One additional word before the indices.
        option: u32 => since(4700),
        /// Four indices, usually -1.
        indices: [i32; 4] => since(11000),
        /// Two words after the indices.
        extra: [u32; 2] => since(11000),
        /// Two additional words.
        state: [u32; 2] => since(12000),
        /// One more word.
        options: u32 => since(13000),
        /// The document version.
        version: u32 => since(17000),
    }
}

sw_class! {
    /// A feature in a component, identified by the same pair as in a face reference.
    pub struct CompFeature = "moCompFeature_c" : Component as reference {
        /// The feature id.
        id: i32,
        /// The feature time stamp.
        stamp: u32,
    }
}
