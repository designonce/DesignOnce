/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Tests of `golf` written against its public API.

// Only the README's doctest uses `golf`.
use golf as _;

/// The Rust example in the repository's README.md, run as a doctest.
#[cfg(doctest)]
#[doc = include_str!("../../README.md")]
pub struct ReadmeExample;
