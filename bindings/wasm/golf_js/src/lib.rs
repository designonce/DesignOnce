/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The modelling API in JavaScript: the classes and functions `golf_bind` writes from its
//! descriptions, as a WebAssembly module.

#![forbid(unsafe_code)]

mod panic;

pub use golf_bind::__js::assembly::*;
pub use golf_bind::js::*;
