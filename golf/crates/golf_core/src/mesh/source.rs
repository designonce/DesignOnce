/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What the mesher needs from a boundary representation, with no dependency on any
//! one: vertices, edges as curves over ranges, and faces as surfaces bounded by loops in their
//! parameters, or as triangles already made.

use core::fmt::Debug;
use core::hash::Hash;

use golf_spaces::Point2;
use golf_spaces::Point3;

use crate::mesh::CurveMap;
use crate::mesh::SurfaceMap;

/// A body to mesh. Keys are the source's own; the mesher reports faces and edges by them.
pub trait MeshSource {
    /// The source's key for a vertex.
    type Vertex: Copy + Eq + Hash + Ord + Debug;
    /// The source's key for an edge.
    type Edge: Copy + Eq + Hash + Ord + Debug;
    /// The source's key for a face.
    type Face: Copy + Eq + Hash + Ord + Debug;
    /// An edge's curve, as the mesher reads it.
    type Curve<'a>: CurveMap
    where
        Self: 'a;
    /// A face's surface, as the mesher reads it.
    type Surface<'a>: SurfaceMap
    where
        Self: 'a;

    /// Every vertex and its point, in a fixed order.
    fn vertices(&self) -> Vec<(Self::Vertex, Point3)>;

    /// Every edge, in a fixed order.
    fn edges(&self) -> Vec<Self::Edge>;

    /// How near a point must be to the vertex to be it: its own tolerance. Points merge within the
    /// larger of this and the mesher's least distance, which is all a source without tolerances
    /// gives.
    fn vertex_tolerance(&self, _vertex: Self::Vertex) -> f64 {
        0.
    }

    /// How near two points on the edge must be to be one: its own tolerance, as for
    /// [`Self::vertex_tolerance`].
    fn edge_tolerance(&self, _edge: Self::Edge) -> f64 {
        0.
    }

    /// The edge's curve, the range of its parameter it covers, and its vertices at the start and
    /// the end of the range; `None` for a key [`Self::edges`] did not list.
    fn edge(&self, edge: Self::Edge) -> Option<EdgeSource<Self::Curve<'_>, Self::Vertex>>;

    /// Every face, in a fixed order.
    fn faces(&self) -> Vec<Self::Face>;

    /// The face as a surface with its loops, or as triangles already made. Only called with a
    /// key [`Self::faces`] listed.
    fn face(&self, face: Self::Face) -> FaceSource<Self::Surface<'_>, Self::Edge, Self::Vertex>;

    /// Whether the body is closed, so that its mesh must use every side once each way: by default,
    /// whether every edge is used by exactly two coedges of faces on surfaces.
    fn closed(&self) -> bool {
        let mut uses = self
            .edges()
            .into_iter()
            .map(|e| (e, 0usize))
            .collect::<std::collections::HashMap<_, _>>();
        for face in self.faces() {
            if let FaceSource::Surface { loops, .. } = self.face(face) {
                for c in loops.iter().flatten() {
                    if let SourceKind::Edge { edge, .. } = c.kind {
                        *uses.entry(edge).or_default() += 1;
                    }
                }
            }
        }
        !uses.is_empty() && uses.values().all(|&n| n == 2)
    }

    /// Whether `uv`, a point of the face's parameters, is inside the face or on its boundary, by
    /// the curves of its loops. By default, every point is.
    fn inside(&self, _face: Self::Face, _uv: Point2) -> bool {
        true
    }

    /// The point of the face's parameters at parameter `t` of the coedge at `loop_index` and
    /// `coedge_index` of its loops: its pcurve's, or the edge's point projected onto the surface,
    /// the copy by whole periods nearest `near`.
    fn coedge_uv(
        &self,
        face: Self::Face,
        loop_index: usize,
        coedge_index: usize,
        t: f64,
        near: Point2,
    ) -> Option<Point2>;
}

/// An edge as [`MeshSource::edge`] gives it.
pub struct EdgeSource<C, V> {
    /// The edge's curve.
    pub curve: C,
    /// The parameters of the curve the edge covers, start below end.
    pub range: (f64, f64),
    /// The vertices at the start and the end of `range`.
    pub ends: [V; 2],
}

/// A face as [`MeshSource::face`] gives it.
pub enum FaceSource<S, E, V> {
    /// A face on a surface, bounded by loops closed inside one period of its parameters.
    Surface {
        /// The face's surface.
        surface: S,
        /// Whether the face's normal is the surface's.
        same_sense: bool,
        /// The face's loops, each its coedges in order.
        loops: Vec<Vec<SourceCoedge<E, V>>>,
    },
    /// A mesh face: its triangles are passed through.
    Triangulated {
        /// Points and, where a point is a vertex of the body, that vertex.
        points: Vec<(Point3, Option<V>)>,
        /// The triangles, each three indices of `points`.
        triangles: Vec<[u32; 3]>,
    },
}

/// One coedge of a face's loop in its parameters.
#[derive(Clone, Copy, Debug)]
pub struct SourceCoedge<E, V> {
    /// What the coedge runs along.
    pub kind: SourceKind<E>,
    /// Where the coedge starts in the face's parameters.
    pub start: Point2,
    /// The vertex it starts at, where it starts at one.
    pub start_vertex: Option<V>,
}

/// What a [`SourceCoedge`] runs along.
#[derive(Clone, Copy, Debug)]
pub enum SourceKind<E> {
    /// Part of an edge: the loop runs along it from parameter `from` to `to`.
    Edge {
        /// The edge.
        edge: E,
        /// The parameter of the edge's curve where the coedge starts.
        from: f64,
        /// The parameter of the edge's curve where the coedge ends.
        to: f64,
    },
    /// Along a cut of a periodic parameter, which the mesh crosses without a vertex.
    Period {
        /// The parameter, 0 for `u` and 1 for `v`, that is constant along the cut.
        axis: usize,
    },
    /// Along a pole or an apex, where every point is one vertex.
    Pole {
        /// The parameter, 0 for `u` and 1 for `v`, that is constant along the pole.
        axis: usize,
    },
}
