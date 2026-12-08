/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! golf_js's panic hook, with a function that panics and a class to make objects of.

use wasm_bindgen::prelude::wasm_bindgen;

#[path = "../src/panic.rs"]
mod panic;

#[wasm_bindgen]
pub fn fail(message: &str) {
    panic!("{message}");
}

#[wasm_bindgen]
pub struct Counter(u32);

#[wasm_bindgen]
impl Counter {
    #[wasm_bindgen(constructor)]
    pub fn new(start: u32) -> Self {
        Self(start)
    }

    pub fn step(&mut self) -> u32 {
        self.0 += 1;
        self.0
    }
}
