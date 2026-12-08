/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Checks that a test built for wasm32-wasip1 or wasm32-wasip2 runs as it does natively.

#[test]
fn arithmetic() {
    let sum: f64 = (1..=10).map(|i| 1.0 / f64::from(i)).sum();
    assert!((sum - 2.928_968_253_968_254).abs() < 1e-15);
    let bits = if cfg!(target_arch = "wasm32") { 32 } else { 64 };
    assert_eq!(usize::BITS, bits);
}

#[test]
fn reads_a_file_from_the_environment() {
    let path = std::env::var("FIXTURE").unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "fixture\n");
}
