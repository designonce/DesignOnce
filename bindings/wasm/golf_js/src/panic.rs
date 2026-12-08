/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A panic throws a JavaScript `Error` with the panic's message, and the module starts again on
//! its next call. Objects made before the panic then throw when used.

use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen(start, skip_typescript)]
fn start() {
    std::panic::set_hook(Box::new(|info| {
        // A panic leaves Rust's state unknown, so the next call gets a new instance.
        // `schedule_reinit` is `#[doc(hidden)]` in wasm-bindgen 0.2.129, so a wasm-bindgen update
        // can change or remove it: the panic test in test/fixtures.mjs checks it.
        wasm_bindgen::handler::schedule_reinit();
        wasm_bindgen::throw_str(&format!("golf {info}"));
    }));
}
