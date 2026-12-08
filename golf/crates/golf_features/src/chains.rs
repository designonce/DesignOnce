/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;

use golf_core::geometry::EdgeKey;
use golf_core::geometry::edge_graph::EdgeGraph;
use golf_core::part::Part;

/// Edges joined end to end at shared vertices.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeChain {
    /// In key order.
    pub edges: Vec<EdgeKey>,
}

/// The chains `edges` of `part` make, in the order of their first edges; an edge that shares no
/// vertex with another is a chain of its own.
pub(crate) fn chains(part: &Part, edges: impl IntoIterator<Item = EdgeKey>) -> Vec<EdgeChain> {
    let edges = edges.into_iter().collect::<BTreeSet<_>>();
    // An edge not in the part ends at a vertex of its own.
    let ends = edges.iter().map(|&key| {
        let ends = part
            .edge_record(key)
            .map_or([Err(key); 2], |edge| edge.ends().map(Ok));
        (key, ends)
    });
    EdgeGraph::new(ends)
        .connected()
        .into_iter()
        .map(|edges| EdgeChain { edges })
        .collect()
}
