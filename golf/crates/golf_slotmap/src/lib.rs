/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Maps that give a typed key for each value they store, and maps from those keys to more values.
//!
//! # Features
#![doc = document_features::document_features!()]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod key;
mod secondary_map;
mod slot_map;

pub use key::Key;
pub use secondary_map::Entry;
pub use secondary_map::SecondaryMap;
pub use slot_map::SlotMap;
