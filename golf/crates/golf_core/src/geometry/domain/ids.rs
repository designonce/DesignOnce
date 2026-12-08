/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::geometry::EdgeId;
use crate::geometry::EdgeKey;
use crate::geometry::VertexId;
use crate::geometry::VertexKey;

/// The identifier a face domain uses for an edge.
pub fn edge_id(e: EdgeKey) -> EdgeId {
    EdgeId(e.to_bits())
}

/// The edge an identifier from a face domain names; the null key for an identifier [`edge_id`]
/// does not give.
pub fn edge_key(e: EdgeId) -> EdgeKey {
    EdgeKey::from_bits(e.0).unwrap_or_default()
}

/// The identifier a face domain uses for a vertex.
pub fn vertex_id(v: VertexKey) -> VertexId {
    VertexId(v.to_bits())
}

/// The vertex an identifier from a face domain names; the null key for an identifier
/// [`vertex_id`] does not give.
pub fn vertex_key(v: VertexId) -> VertexKey {
    VertexKey::from_bits(v.0).unwrap_or_default()
}
