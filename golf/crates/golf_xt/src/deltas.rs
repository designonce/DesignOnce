/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::file::Node;

/// One section of a deltas file: nodes up to a terminator, then, except in the last section,
/// a list of nodes named by index and a second set of nodes up to a terminator.
#[derive(Clone, Debug, PartialEq)]
pub struct Delta {
    /// The nodes written first: `TYPE_3` and `TYPE_4` nodes, and nodes with indices the
    /// partition does not use.
    pub added: Vec<Node>,
    /// Nodes named by index and type, with indices of the partition's nodes.
    pub removed: Vec<NodeName>,
    /// The count written before the changed nodes; `None` in a last section that has none. It
    /// can be larger than the number of changed nodes written.
    pub changed_count: Option<i32>,
    /// Nodes written in full with indices of the partition's nodes.
    pub changed: Vec<Node>,
}

/// A node named by its index and type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeName {
    /// The node's index.
    pub index: u32,
    /// The node's type code.
    pub type_code: u16,
}
