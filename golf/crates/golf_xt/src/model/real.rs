/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The `f64` functions the system math library and the `libm` crate round differently, from
//! `libm` on every target, so native and wasm32 builds compute the same bits.

/// `(sin(x), cos(x))`.
pub fn sin_cos(x: f64) -> (f64, f64) {
    libm::sincos(x)
}

pub fn atan2(y: f64, x: f64) -> f64 {
    libm::atan2(y, x)
}

pub fn hypot(x: f64, y: f64) -> f64 {
    libm::hypot(x, y)
}

pub fn acos(x: f64) -> f64 {
    libm::acos(x)
}
