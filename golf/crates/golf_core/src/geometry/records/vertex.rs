/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Point3;

/// A point: the vertex record of a part.
#[derive(Clone, Debug)]
pub struct Vertex {
    /// The point, in the frame of the body, sheet or wireframe that owns the vertex.
    pub point_local: Point3,
    /// The vertex's [tolerance](crate::part#terms), in millimetres.
    pub tolerance: f64,
    /// Whether [`tolerance`](Self::tolerance) is the most that work on the record may take it to
    /// be.
    pub maximum: bool,
}

impl Vertex {
    /// The point, in the frame of the body, sheet or wireframe that owns the vertex.
    pub fn point_local(&self) -> Point3 {
        self.point_local
    }

    /// The vertex's [tolerance](crate::part#terms), in millimetres.
    pub fn tolerance(&self) -> f64 {
        self.tolerance
    }

    /// Whether the tolerance is the most that work on the record may take it to be.
    pub fn tolerance_is_maximum(&self) -> bool {
        self.maximum
    }
}
