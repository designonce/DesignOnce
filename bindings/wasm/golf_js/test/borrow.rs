/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Exercises the binding macro with an optional location.

use golf::modelling_api as api;
use wasm_bindgen::prelude::wasm_bindgen;

mod js {
    use super::*;

    #[wasm_bindgen]
    pub struct Location(pub(crate) api::Location);

    #[wasm_bindgen]
    impl Location {
        #[wasm_bindgen(constructor)]
        pub fn new(x: f64) -> Result<Self, wasm_bindgen::JsError> {
            api::Location::translation(x, 0., 0.)
                .map(Self)
                .map_err(|err| wasm_bindgen::JsError::new(&err.to_string()))
        }
    }
}

#[golf_bind_macro::function]
fn position(location: Option<&api::Location>) -> f64 {
    location.map_or(0., |at| at.position().x)
}
