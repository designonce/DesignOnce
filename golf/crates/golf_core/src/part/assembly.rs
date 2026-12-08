/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Stored part versions and a tree of placed bodies.

/// A tree of nodes, each a [`Placement`](crate::part::Placement) of its children, whose leaves
/// place bodies, sheets and wireframes of stored part versions.
///
/// The leaves are [`PlacedBody`](crate::part::PlacedBody) values, each named by a
/// [`LeafKey`](crate::part::LeafKey). The assembly keeps every part version a placed body uses,
/// and remembers which placed bodies were split or removed.
#[derive(Clone, Debug, Default)]
pub struct Assembly {
    pub(in crate::part) occurrences: crate::part::placed_body::Occurrences,
}

impl Assembly {
    /// An assembly with only an empty root node.
    pub fn new() -> Self {
        Self::default()
    }
}
