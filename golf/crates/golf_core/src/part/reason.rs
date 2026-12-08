/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

/// Why a tolerance was raised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A fit kept short of its target.
    Fit,
    /// A gap measured or bounded between geometry that should meet.
    Gap,
    /// A gap between geometry that should meet, found at samples, so it may be larger between
    /// them.
    Sampled,
    /// Vertices, edges or faces merged.
    Merge,
}
