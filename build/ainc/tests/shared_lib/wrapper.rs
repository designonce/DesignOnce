/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

/// Adds one to counter's count from inside this shared library.
pub fn bump_from_wrapper() -> usize {
    counter::bump()
}
