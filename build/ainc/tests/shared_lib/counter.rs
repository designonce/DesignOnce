/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

static COUNT: AtomicUsize = AtomicUsize::new(0);

/// Adds one to the count and returns the new count. Never inlined, so a crate that uses it has no
/// copy of its own, and the test can tell which library its code is in.
#[inline(never)]
pub fn bump() -> usize {
    COUNT.fetch_add(1, Ordering::Relaxed) + 1
}
