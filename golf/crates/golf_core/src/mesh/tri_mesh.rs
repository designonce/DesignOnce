/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;

use golf_spaces::Point2;
use golf_spaces::real;

use crate::mesh::domain::Domain;
use crate::mesh::domain::Offset;
use crate::mesh::domain::add;
use crate::mesh::domain::neg;
use crate::mesh::domain::sub;
use crate::mesh::predicates::orient;

mod insert;

macro_rules! id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub(in crate::mesh) u32);

        impl $name {
            /// The index this names, from zero up to the count in its [`TriMesh`].
            pub fn index(self) -> usize {
                self.0 as usize
            }
        }
    };
}

id!(
    /// A vertex of a [`TriMesh`].
    VertexId
);
id!(
    /// An edge of a [`TriMesh`]: both of its half-edges.
    EdgeId
);
id!(
    /// A triangle of a [`TriMesh`].
    TriId
);

/// No half-edge: the twin of a half-edge on the boundary.
pub(in crate::mesh) const NONE: u32 = u32::MAX;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(in crate::mesh) struct Vertex<V> {
    /// In steps, inside the first period.
    pub at: Point2,
    /// An outgoing half-edge; the one along the boundary where the vertex is on it.
    pub out: u32,
    pub data: V,
}

/// Half-edges come three to a triangle, anticlockwise: half-edge `h` is in triangle `h / 3`.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::mesh) struct Half {
    pub origin: u32,
    pub twin: u32,
    pub edge: u32,
    /// Whole periods from the origin to the next half-edge's origin.
    pub offset: Offset,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(in crate::mesh) struct Edge<E> {
    pub half: u32,
    pub constraint: bool,
    pub version: u32,
    pub data: E,
}

/// A triangulation of a region of a [`Domain`]. Every triangle is anticlockwise and inside the
/// region; edges on the region's boundary have one triangle.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TriMesh<V, E> {
    pub(in crate::mesh) domain: Domain,
    pub(in crate::mesh) vertices: Vec<Vertex<V>>,
    pub(in crate::mesh) halves: Vec<Half>,
    pub(in crate::mesh) edges: Vec<Edge<E>>,
    /// Vertices less edges plus triangles, which no edit changes.
    pub(in crate::mesh) euler: i64,
}

/// Two triangles either side of an edge from `a` to `b`: `c` is left of it and `d` right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    /// The vertices `a`, `b`, `c` and `d`.
    pub vertices: [VertexId; 4],
    /// Parameters of `a`, `b`, `c`, `d`, unwrapped next to `a`.
    pub points: [Point2; 4],
}

/// What an edit that adds a vertex on an edge made.
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    /// The vertex added.
    pub vertex: VertexId,
    /// The halves of the split edge: the original id from its start, and a new one to its end.
    pub halves: [EdgeId; 2],
    /// The new edges inside the triangles the edit made.
    pub spokes: Vec<EdgeId>,
}

/// Why a flip or split of a [`TriMesh`] edge was refused. Each variant holds the edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    /// The edge to flip is a constraint, which flips never change.
    #[error("edge {0:?} is a constraint")]
    Constraint(EdgeId),
    /// The edge to flip is on the boundary, with a triangle on one side only.
    #[error("edge {0:?} is on the boundary")]
    Boundary(EdgeId),
    /// The triangles either side of the edge to flip do not make a strictly convex quad.
    #[error("the triangles either side of edge {0:?} do not make a strictly convex quad")]
    NotConvex(EdgeId),
    /// The point to split the edge at is not strictly inside the triangles beside it.
    #[error("the point is not strictly inside the triangles beside edge {0:?}")]
    Folds(EdgeId),
    /// The triangles either side of the edge to flip share a side other than the edge.
    #[error("the triangles either side of edge {0:?} share another side")]
    SharedSides(EdgeId),
    /// The point to add beside a boundary edge cannot be joined to the edge's ends inside the
    /// region.
    #[error("the point cannot be joined to the ends of edge {0:?} inside the region")]
    Blocked(EdgeId),
}

/// An invariant of a [`TriMesh`] that [`TriMesh::validate`] found broken.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum InvalidMesh {
    /// The half-edge with this index and its twin do not name each other, the same edge, each
    /// other's ends and opposite offsets.
    #[error("half-edge {0} and its twin do not agree")]
    Twin(u32),
    /// The whole periods a triangle's sides move by do not sum to zero round it.
    #[error("the offsets round triangle {0:?} do not sum to zero")]
    Offsets(TriId),
    /// The triangle is not anticlockwise in the domain's parameters.
    #[error("triangle {0:?} is not anticlockwise")]
    Inverted(TriId),
    /// The edge names no half-edge, or one that does not name it back.
    #[error("edge {0:?} does not name a half-edge of its own")]
    Edge(EdgeId),
    /// The edge is on the boundary but is not a constraint.
    #[error("boundary edge {0:?} is not a constraint")]
    LooseBoundary(EdgeId),
    /// Walking round the vertex from triangle to triangle does not reach every edge at it.
    #[error("vertex {0:?}: walking round it does not reach every edge at it")]
    Fan(VertexId),
    /// The triangles round the vertex, which is inside the region, do not go round it once.
    #[error("the triangles round interior vertex {0:?} do not go round it exactly once")]
    Winding(VertexId),
    /// Vertices less edges plus triangles differs from the value the mesh was made with.
    #[error("vertices less edges plus triangles is {found}, not {expected}")]
    Euler {
        /// Vertices less edges plus triangles, as the mesh now is.
        found: i64,
        /// The value the mesh was made with, which no edit changes.
        expected: i64,
    },
}

pub(in crate::mesh) fn next(h: u32) -> u32 {
    h - h % 3 + (h % 3 + 1) % 3
}

pub(in crate::mesh) fn prev(h: u32) -> u32 {
    h - h % 3 + (h % 3 + 2) % 3
}

impl<V, E> TriMesh<V, E> {
    /// The parameter space the mesh lies in.
    pub fn domain(&self) -> &Domain {
        &self.domain
    }

    /// The number of vertices.
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// The number of edges.
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// The number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.halves.len() / 3
    }

    /// Every vertex, in order of index.
    pub fn vertex_ids(
        &self,
    ) -> impl ExactSizeIterator<Item = VertexId> + DoubleEndedIterator + use<V, E> {
        (0..self.vertices.len() as u32).map(VertexId)
    }

    /// Every edge, in order of index.
    pub fn edge_ids(
        &self,
    ) -> impl ExactSizeIterator<Item = EdgeId> + DoubleEndedIterator + use<V, E> {
        (0..self.edges.len() as u32).map(EdgeId)
    }

    /// Every triangle, in order of index.
    pub fn triangle_ids(
        &self,
    ) -> impl ExactSizeIterator<Item = TriId> + DoubleEndedIterator + use<V, E> {
        (0..self.triangle_count() as u32).map(TriId)
    }

    /// The data kept with vertex `v`.
    pub fn vertex(&self, v: VertexId) -> &V {
        &self.vertices[v.index()].data
    }

    /// The data kept with vertex `v`, to change.
    pub fn vertex_mut(&mut self, v: VertexId) -> &mut V {
        &mut self.vertices[v.index()].data
    }

    /// The vertex's parameters, inside the first period.
    pub fn position(&self, v: VertexId) -> Point2 {
        self.domain.params_of(self.vertices[v.index()].at)
    }

    /// The data kept with edge `e`.
    pub fn edge(&self, e: EdgeId) -> &E {
        &self.edges[e.index()].data
    }

    /// The data kept with edge `e`, to change.
    pub fn edge_mut(&mut self, e: EdgeId) -> &mut E {
        &mut self.edges[e.index()].data
    }

    /// Whether edge `e` is a constraint, which flips never change: every boundary edge is one.
    pub fn is_constraint(&self, e: EdgeId) -> bool {
        self.edges[e.index()].constraint
    }

    /// Whether edge `e` is on the region's boundary, with a triangle on its left only.
    pub fn is_boundary(&self, e: EdgeId) -> bool {
        self.halves[self.edges[e.index()].half as usize].twin == NONE
    }

    /// Changes whenever a split or a flip changes the edge or a triangle beside it.
    pub fn version(&self, e: EdgeId) -> u32 {
        self.edges[e.index()].version
    }

    /// The edge's start and end. A boundary edge runs with the region on its left.
    pub fn edge_ends(&self, e: EdgeId) -> [VertexId; 2] {
        let h = self.edges[e.index()].half;
        [VertexId(self.origin(h)), VertexId(self.dest(h))]
    }

    /// The parameters of the edge's ends, the end unwrapped next to the start.
    pub fn edge_points(&self, e: EdgeId) -> [Point2; 2] {
        let h = self.edges[e.index()].half;
        let a = self.vertices[self.origin(h) as usize].at;
        let b = self.vertices[self.dest(h) as usize].at
            + self.domain.shift(self.halves[h as usize].offset);
        [self.domain.params_of(a), self.domain.params_of(b)]
    }

    /// The triangle left of the edge, from its start to its end, and the one right of it.
    pub fn edge_triangles(&self, e: EdgeId) -> (TriId, Option<TriId>) {
        let h = self.edges[e.index()].half;
        let twin = self.halves[h as usize].twin;
        (TriId(h / 3), (twin != NONE).then_some(TriId(twin / 3)))
    }

    /// The corners of triangle `t`, anticlockwise.
    pub fn triangle(&self, t: TriId) -> [VertexId; 3] {
        let h = t.0 * 3;
        [h, h + 1, h + 2].map(|h| VertexId(self.origin(h)))
    }

    /// The edges from the first corner to the second, the second to the third, and the third to the
    /// first.
    pub fn triangle_edges(&self, t: TriId) -> [EdgeId; 3] {
        let h = t.0 * 3;
        [h, h + 1, h + 2].map(|h| EdgeId(self.halves[h as usize].edge))
    }

    /// The parameters of the corners, unwrapped next to the first.
    pub fn triangle_points(&self, t: TriId) -> [Point2; 3] {
        self.corner_steps(t.0 * 3).map(|p| self.domain.params_of(p))
    }

    /// The parameters of the corners across the edge in the triangles beside it, unwrapped next to
    /// the edge's start.
    pub fn across(&self, e: EdgeId) -> Vec<Point2> {
        let h = self.edges[e.index()].half;
        let steps = match self.halves[h as usize].twin == NONE {
            true => self.corner_steps(h)[2..].to_vec(),
            false => self.quad_steps(h)[2..].to_vec(),
        };
        steps
            .into_iter()
            .map(|p| self.domain.params_of(p))
            .collect()
    }

    /// The quad around an edge with a triangle on each side.
    pub fn quad(&self, e: EdgeId) -> Option<Quad> {
        let h = self.edges[e.index()].half;
        let t = self.halves[h as usize].twin;
        if t == NONE {
            return None;
        }
        let steps = self.quad_steps(h);
        Some(Quad {
            vertices: [
                self.origin(h),
                self.dest(h),
                self.origin(prev(h)),
                self.origin(prev(t)),
            ]
            .map(VertexId),
            points: steps.map(|p| self.domain.params_of(p)),
        })
    }

    /// The edges at a vertex, anticlockwise.
    pub fn edges_around(&self, v: VertexId) -> Vec<EdgeId> {
        let outgoing = self.outgoing(v.0);
        let mut edges = outgoing
            .iter()
            .map(|&h| EdgeId(self.halves[h as usize].edge))
            .collect::<Vec<_>>();
        // On the boundary, the last edge comes in along it and is no outgoing half-edge.
        if let Some(&last) = outgoing.last() {
            let back = prev(last);
            if self.halves[back as usize].twin == NONE {
                edges.push(EdgeId(self.halves[back as usize].edge));
            }
        }
        edges
    }

    /// The triangles at a vertex, anticlockwise.
    pub fn triangles_around(&self, v: VertexId) -> Vec<TriId> {
        self.outgoing(v.0)
            .into_iter()
            .map(|h| TriId(h / 3))
            .collect()
    }

    pub(in crate::mesh) fn origin(&self, h: u32) -> u32 {
        self.halves[h as usize].origin
    }

    pub(in crate::mesh) fn dest(&self, h: u32) -> u32 {
        self.halves[next(h) as usize].origin
    }

    /// The outgoing half-edges at a vertex, anticlockwise from `out`; none at a vertex no triangle
    /// uses.
    pub(in crate::mesh) fn outgoing(&self, v: u32) -> Vec<u32> {
        let start = self.vertices[v as usize].out;
        if start == NONE {
            return Vec::new();
        }
        let mut found = vec![start];
        let mut h = start;
        loop {
            let t = self.halves[prev(h) as usize].twin;
            if t == NONE || t == start || found.len() > self.halves.len() {
                break;
            }
            found.push(t);
            h = t;
        }
        found
    }

    /// The corners of half-edge `h`'s triangle in steps, from `h`'s origin, unwrapped next to it.
    pub(in crate::mesh) fn corner_steps(&self, h: u32) -> [Point2; 3] {
        let (h1, h2) = (next(h), prev(h));
        let k1 = self.halves[h as usize].offset;
        let k2 = add(k1, self.halves[h1 as usize].offset);
        [
            self.vertices[self.origin(h) as usize].at,
            self.vertices[self.origin(h1) as usize].at + self.domain.shift(k1),
            self.vertices[self.origin(h2) as usize].at + self.domain.shift(k2),
        ]
    }

    /// `a`, `b`, `c`, `d` of the quad around `h` (from `a` to `b`) in steps, unwrapped next to `a`.
    fn quad_steps(&self, h: u32) -> [Point2; 4] {
        let t = self.halves[h as usize].twin;
        let [a, b, c] = self.corner_steps(h);
        let ad = self.halves[next(t) as usize].offset;
        let d = self.vertices[self.origin(prev(t)) as usize].at + self.domain.shift(ad);
        [a, b, c, d]
    }

    /// Checks that edge `e` can be replaced by the other diagonal of its [`Quad`].
    ///
    /// # Errors
    ///
    /// [`EditError::Constraint`], [`EditError::Boundary`], [`EditError::SharedSides`] or
    /// [`EditError::NotConvex`], as each describes.
    pub fn can_flip(&self, e: EdgeId) -> Result<(), EditError> {
        let edge = &self.edges[e.index()];
        if edge.constraint {
            return Err(EditError::Constraint(e));
        }
        if self.halves[edge.half as usize].twin == NONE {
            return Err(EditError::Boundary(e));
        }
        let (h, t) = (edge.half, self.halves[edge.half as usize].twin);
        let sides = [next(h), prev(h), next(t), prev(t)];
        if sides.iter().any(|&s| {
            let twin = self.halves[s as usize].twin;
            twin != NONE && (twin / 3 == h / 3 || twin / 3 == t / 3)
        }) {
            return Err(EditError::SharedSides(e));
        }
        let [a, b, c, d] = self.quad_steps(h);
        match orient(c, a, d) > 0. && orient(d, b, c) > 0. {
            true => Ok(()),
            false => Err(EditError::NotConvex(e)),
        }
    }

    /// The middle of the vertices joined to `v`, in the mesh's own coordinates next to it.
    pub(in crate::mesh) fn ring_middle(&self, v: VertexId) -> Point2 {
        let out = self.outgoing(v.0);
        let sum = out
            .iter()
            .map(|&h| self.corner_steps(h)[1])
            .fold(Point2::ZERO, |sum, p| sum + p);
        self.domain
            .steps_of(self.domain.params_of(sum / out.len().max(1) as f64))
    }

    /// Moves vertex `v` to `at`, in the mesh's own coordinates, where that keeps it in the first
    /// period and every triangle round it anticlockwise; returns where it was. A
    /// [`crate::mesh::Sag`] that has measured the vertex keeps its old point.
    pub(in crate::mesh) fn move_vertex(&mut self, v: VertexId, at: Point2) -> Option<Point2> {
        let (_, periods) = self.domain.wrap(at);
        if periods != [0; 2] {
            return None;
        }
        let was = std::mem::replace(&mut self.vertices[v.index()].at, at);
        let anticlockwise = self.outgoing(v.0).iter().all(|&h| {
            let [a, b, c] = self.corner_steps(h);
            orient(a, b, c) > 0.
        });
        if !anticlockwise {
            self.vertices[v.index()].at = was;
            return None;
        }
        for h in self.outgoing(v.0) {
            for side in [h, next(h), prev(h)] {
                let edge = self.halves[side as usize].edge;
                self.edges[edge as usize].version += 1;
            }
        }
        Some(was)
    }

    /// Replaces the edge with the other diagonal of its quad, keeping its id. The edge then runs
    /// from the quad's `d` to its `c`.
    pub fn flip(&mut self, e: EdgeId) -> Result<(), EditError> {
        self.can_flip(e)?;
        self.flip_checked(e);
        Ok(())
    }

    /// [`Self::flip`] for an edge [`Self::can_flip`] has allowed, with no edit since.
    pub(in crate::mesh) fn flip_checked(&mut self, e: EdgeId) {
        let h = self.edges[e.index()].half;
        let t = self.halves[h as usize].twin;
        let (hbc, hca) = (self.halves[next(h) as usize], self.halves[prev(h) as usize]);
        let (had, hdb) = (self.halves[next(t) as usize], self.halves[prev(t) as usize]);
        let (c, d) = (hca.origin, hdb.origin);
        let dc = add(hdb.offset, hbc.offset);
        let (base1, base2) = (h - h % 3, t - t % 3);
        let diagonal = |origin, twin, offset| Half {
            origin,
            twin,
            edge: e.0,
            offset,
        };
        let (a, b) = (had.origin, hbc.origin);
        // Each side's slot before and after, and the diagonal's two halves, which leave `a` and
        // `b`: those then go out along their sides of the quad.
        let moves = [
            (next(h), base2 + 1),
            (prev(h), base1),
            (next(t), base1 + 1),
            (prev(t), base2),
            (h, base1 + 1),
            (t, base2 + 1),
        ];
        let outs = [a, b, c, d].map(|v| self.vertices[v as usize].out);
        // (c, a, d) and (d, b, c).
        self.put(base1, hca);
        self.put(base1 + 1, had);
        self.put(base1 + 2, diagonal(d, base2 + 2, dc));
        self.put(base2, hdb);
        self.put(base2 + 1, hbc);
        self.put(base2 + 2, diagonal(c, base1 + 2, neg(dc)));
        for edge in [e.0, hbc.edge, hca.edge, had.edge, hdb.edge] {
            self.edges[edge as usize].version += 1;
        }
        for (v, out) in [a, b, c, d].into_iter().zip(outs) {
            if let Some(&(_, to)) = moves.iter().find(|&&(from, _)| from == out) {
                self.vertices[v as usize].out = to;
            }
        }
    }

    /// Puts `half` in slot `h`, pointing its twin and its edge back at it.
    fn put(&mut self, h: u32, half: Half) {
        self.halves[h as usize] = half;
        if half.twin != NONE {
            self.halves[half.twin as usize].twin = h;
        }
        self.edges[half.edge as usize].half = h;
    }

    /// [`Self::put`], and makes `h` its origin's outgoing half-edge.
    fn place(&mut self, h: u32, half: Half) {
        self.put(h, half);
        self.vertices[half.origin as usize].out = h;
    }

    /// Moves a vertex's `out` to the half-edge along the boundary, where it is on it.
    fn settle_out(&mut self, v: u32) {
        let start = self.vertices[v as usize].out;
        let mut h = start;
        for _ in 0..self.halves.len() {
            let t = self.halves[h as usize].twin;
            if t == NONE {
                break;
            }
            h = next(t);
            if h == start {
                break;
            }
        }
        self.vertices[v as usize].out = h;
    }

    /// Whether [`Self::split_edge`] would succeed.
    pub fn can_split_edge(&self, e: EdgeId, at: Point2) -> Result<(), EditError> {
        let h = self.edges[e.index()].half;
        let m = self.domain.steps_of(at);
        let [a, b, c] = self.corner_steps(h);
        let mut fine = orient(a, m, c) > 0. && orient(m, b, c) > 0.;
        if self.halves[h as usize].twin != NONE {
            let [_, _, _, d] = self.quad_steps(h);
            fine &= orient(b, m, d) > 0. && orient(m, a, d) > 0.;
        }
        match fine {
            true => Ok(()),
            false => Err(EditError::Folds(e)),
        }
    }

    /// Splits the edge at `at`, given in parameters unwrapped next to the edge's start, and joins
    /// the new vertex to the opposite corners. The halves keep the edge's constraint flag and data;
    /// the new edges get `E::default()`.
    pub fn split_edge(&mut self, e: EdgeId, at: Point2, data: V) -> Result<Split, EditError>
    where
        E: Clone + Default,
    {
        self.can_split_edge(e, at)?;
        let (cell, k_am) = self.domain.wrap(self.domain.steps_of(at));
        let h = self.edges[e.index()].half;
        let t = self.halves[h as usize].twin;
        let t1 = h - h % 3;
        let t3 = self.halves.len() as u32;
        let t2 = t.wrapping_sub(t % 3);
        let t4 = t3 + 3;
        // Where the sides of the two triangles move to. On a narrow periodic band the triangles
        // either side of an edge can share another side, so a side's twin may be moved too.
        let moved = match t {
            NONE => vec![(next(h), t3 + 1), (prev(h), t1 + 2)],
            _ => vec![
                (next(h), t3 + 1),
                (prev(h), t1 + 2),
                (next(t), t4 + 1),
                (prev(t), t2 + 2),
            ],
        };
        let side = |slot: u32| {
            let mut half = self.halves[slot as usize];
            if let Some(&(_, new)) = moved.iter().find(|(old, _)| *old == half.twin) {
                half.twin = new;
            }
            half
        };
        let (hab, hbc, hca) = (self.halves[h as usize], side(next(h)), side(prev(h)));
        let other = (t != NONE).then(|| (self.halves[t as usize], side(next(t)), side(prev(t))));
        let (a, b, c) = (hab.origin, hbc.origin, hca.origin);
        let k_mb = sub(hab.offset, k_am);
        let k_mc = sub(add(hab.offset, hbc.offset), k_am);

        let m = self.vertices.len() as u32;
        let (constraint, edge_data) = (
            self.edges[e.index()].constraint,
            self.edges[e.index()].data.clone(),
        );
        let e_mb = self.edges.len() as u32;
        let e_mc = e_mb + 1;
        self.edges.push(Edge {
            half: NONE,
            constraint,
            version: 0,
            data: edge_data,
        });
        self.edges.push(Edge {
            half: NONE,
            constraint: false,
            version: 0,
            data: E::default(),
        });
        self.vertices.push(Vertex {
            at: cell,
            out: NONE,
            data,
        });

        self.halves.extend([hab; 3]);
        let mut spokes = vec![EdgeId(e_mc)];
        let half = |origin, twin, edge, offset| Half {
            origin,
            twin,
            edge,
            offset,
        };
        if let Some((hba, had, hdb)) = other {
            let d = hdb.origin;
            let k_md = sub(had.offset, k_am);
            let e_md = self.edges.len() as u32;
            self.edges.push(Edge {
                half: NONE,
                constraint: false,
                version: 0,
                data: E::default(),
            });
            spokes.push(EdgeId(e_md));
            self.halves.extend([hba; 3]);
            // (a, m, c), (m, b, c), (b, m, d), (m, a, d).
            self.place(t1, half(a, t4, e.0, k_am));
            self.place(t1 + 1, half(m, t3 + 2, e_mc, k_mc));
            self.place(t1 + 2, hca);
            self.place(t3, half(m, t2, e_mb, k_mb));
            self.place(t3 + 1, hbc);
            self.place(t3 + 2, half(c, t1 + 1, e_mc, neg(k_mc)));
            self.place(t2, half(b, t3, e_mb, neg(k_mb)));
            self.place(t2 + 1, half(m, t4 + 2, e_md, k_md));
            self.place(t2 + 2, hdb);
            self.place(t4, half(m, t1, e.0, neg(k_am)));
            self.place(t4 + 1, had);
            self.place(t4 + 2, half(d, t2 + 1, e_md, neg(k_md)));
            self.settle_out(d);
        } else {
            // (a, m, c) and (m, b, c).
            self.place(t1, half(a, NONE, e.0, k_am));
            self.place(t1 + 1, half(m, t3 + 2, e_mc, k_mc));
            self.place(t1 + 2, hca);
            self.place(t3, half(m, NONE, e_mb, k_mb));
            self.place(t3 + 1, hbc);
            self.place(t3 + 2, half(c, t1 + 1, e_mc, neg(k_mc)));
        }
        for edge in [e.0, hbc.edge, hca.edge] {
            self.edges[edge as usize].version += 1;
        }
        if t != NONE {
            for slot in [t2 + 2, t4 + 1] {
                let edge = self.halves[slot as usize].edge;
                self.edges[edge as usize].version += 1;
            }
        }
        for v in [a, b, c, m] {
            self.settle_out(v);
        }
        Ok(Split {
            vertex: VertexId(m),
            halves: [e, EdgeId(e_mb)],
            spokes,
        })
    }

    /// Checks every invariant of the mesh.
    pub fn validate(&self) -> Result<(), InvalidMesh> {
        for (h, half) in self.halves.iter().enumerate() {
            let h = h as u32;
            if half.twin != NONE {
                let twin = self.halves[half.twin as usize];
                if twin.twin != h
                    || twin.edge != half.edge
                    || twin.origin != self.dest(h)
                    || twin.offset != neg(half.offset)
                {
                    return Err(InvalidMesh::Twin(h));
                }
            }
        }
        for t in self.triangle_ids() {
            let h = t.0 * 3;
            let sum = (h..h + 3).fold([0, 0], |k, h| add(k, self.halves[h as usize].offset));
            if sum != [0, 0] {
                return Err(InvalidMesh::Offsets(t));
            }
            let [a, b, c] = self.corner_steps(h);
            if orient(a, b, c) <= 0. {
                return Err(InvalidMesh::Inverted(t));
            }
        }
        for (i, edge) in self.edges.iter().enumerate() {
            let e = EdgeId(i as u32);
            let Some(half) = self.halves.get(edge.half as usize) else {
                return Err(InvalidMesh::Edge(e));
            };
            if half.edge != e.0 {
                return Err(InvalidMesh::Edge(e));
            }
            if half.twin == NONE && !edge.constraint {
                return Err(InvalidMesh::LooseBoundary(e));
            }
        }
        let mut seen = vec![0usize; self.vertices.len()];
        for half in &self.halves {
            seen[half.origin as usize] += 1;
        }
        for (v, count) in seen.into_iter().enumerate() {
            if self.outgoing(v as u32).len() != count {
                return Err(InvalidMesh::Fan(VertexId(v as u32)));
            }
        }
        for v in 0..self.vertices.len() as u32 {
            let outgoing = self.outgoing(v);
            let interior = outgoing
                .last()
                .is_some_and(|&h| self.halves[prev(h) as usize].twin != NONE);
            if !interior {
                continue;
            }
            // The corners' angles, in steps: a linear map of the parameters, so a fan that goes
            // round once still sums to a whole turn. Every triangle is anticlockwise, checked
            // exactly above, so each angle is positive.
            let turn = outgoing
                .iter()
                .map(|&h| {
                    let [p, q, r] = self.corner_steps(h);
                    let (a, b) = (q - p, r - p);
                    real::atan2(a.perp_dot(b).abs(), a.dot(b))
                })
                .sum::<f64>();
            if (turn - core::f64::consts::TAU).abs() > 1e-6 {
                return Err(InvalidMesh::Winding(VertexId(v)));
            }
        }
        let found =
            self.vertices.len() as i64 - self.edges.len() as i64 + self.triangle_count() as i64;
        if found != self.euler {
            return Err(InvalidMesh::Euler {
                found,
                expected: self.euler,
            });
        }
        Ok(())
    }
}

/// A triangle of [`assemble`]'s input: corners as (vertex, whole periods it is moved by).
pub(in crate::mesh) type LiftedTriangle = [(u32, Offset); 3];

/// Why the triangles of a region could not be joined into a [`TriMesh`]. Each variant holds the
/// indices of the edge's start and end vertices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AssembleError {
    /// Two triangles run the edge the same way, so they overlap there.
    #[error("two triangles use the same side of the edge from vertex {0} to vertex {1}")]
    NonManifold(u32, u32),
    /// The edge has a triangle on one side only but is not one of the boundaries' segments.
    #[error("the boundary edge from vertex {0} to vertex {1} is not a constraint")]
    LooseBoundary(u32, u32),
}

/// A mesh from triangles given by their corners, joined where two triangles have an edge between
/// the same vertices with opposite offsets. Constraints are keyed by (start, end, offset).
pub(in crate::mesh) fn assemble<V, E: Default>(
    domain: Domain,
    vertices: Vec<(Point2, V)>,
    triangles: &[LiftedTriangle],
    mut constraints: HashMap<(u32, u32, Offset), E>,
    euler: i64,
) -> Result<TriMesh<V, E>, AssembleError> {
    let mut mesh = TriMesh {
        domain,
        vertices: vertices
            .into_iter()
            .map(|(at, data)| Vertex {
                at,
                out: NONE,
                data,
            })
            .collect(),
        halves: Vec::with_capacity(triangles.len() * 3),
        edges: Vec::new(),
        euler,
    };
    let mut open: HashMap<(u32, u32, Offset), u32> = HashMap::with_capacity(3 * triangles.len());
    for tri in triangles {
        for i in 0..3 {
            let (origin, k0) = tri[i];
            let (dest, k1) = tri[(i + 1) % 3];
            let offset = sub(k1, k0);
            let h = mesh.halves.len() as u32;
            let key = (origin, dest, offset);
            if open.contains_key(&key) {
                return Err(AssembleError::NonManifold(origin, dest));
            }
            let (twin, edge) = match open.get(&(dest, origin, neg(offset))) {
                Some(&t) => {
                    mesh.halves[t as usize].twin = h;
                    (t, mesh.halves[t as usize].edge)
                }
                None => {
                    let edge = mesh.edges.len() as u32;
                    let data = constraints
                        .remove(&key)
                        .or_else(|| constraints.remove(&(dest, origin, neg(offset))));
                    mesh.edges.push(Edge {
                        half: h,
                        constraint: data.is_some(),
                        version: 0,
                        data: data.unwrap_or_default(),
                    });
                    (NONE, edge)
                }
            };
            open.insert(key, h);
            mesh.halves.push(Half {
                origin,
                twin,
                edge,
                offset,
            });
            mesh.vertices[origin as usize].out = h;
        }
    }
    for (i, half) in mesh.halves.iter().enumerate() {
        if half.twin == NONE && !mesh.edges[half.edge as usize].constraint {
            return Err(AssembleError::LooseBoundary(
                half.origin,
                mesh.dest(i as u32),
            ));
        }
    }
    for v in 0..mesh.vertices.len() as u32 {
        if mesh.vertices[v as usize].out != NONE {
            mesh.settle_out(v);
        }
    }
    Ok(mesh)
}

#[cfg(test)]
pub(in crate::mesh) mod tests {
    use super::*;
    use crate::mesh::domain::Axis;

    /// A unit square split by its diagonal from (0, 0) to (1, 1), every side a constraint.
    pub(in crate::mesh) fn square() -> TriMesh<(), ()> {
        let points = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)];
        let vertices = points.map(|(x, y)| (Point2::new(x, y), ())).to_vec();
        let constraints = (0..4).map(|i| ((i, (i + 1) % 4, [0, 0]), ())).collect();
        let tris = [[0, 1, 2], [0, 2, 3]].map(|t| t.map(|v| (v, [0, 0])));
        assemble(Domain::plane(), vertices, &tris, constraints, 1).expect("the square assembles")
    }

    fn edge_between(mesh: &TriMesh<(), ()>, a: u32, b: u32) -> EdgeId {
        mesh.edge_ids()
            .find(|&e| {
                let [x, y] = mesh.edge_ends(e);
                (x.0, y.0) == (a, b) || (x.0, y.0) == (b, a)
            })
            .expect("the edge exists")
    }

    #[test]
    fn the_square_is_valid() {
        let mesh = square();
        assert_eq!(mesh.validate(), Ok(()));
        assert_eq!(
            (
                mesh.vertex_count(),
                mesh.edge_count(),
                mesh.triangle_count()
            ),
            (4, 5, 2)
        );
    }

    #[test]
    fn flipping_the_diagonal_joins_the_other_corners() {
        let mut mesh = square();
        let diagonal = edge_between(&mesh, 0, 2);
        mesh.flip(diagonal).expect("the square is convex");
        assert_eq!(mesh.validate(), Ok(()));
        let mut ends = mesh.edge_ends(diagonal).map(|v| v.0);
        ends.sort();
        assert_eq!(ends, [1, 3]);
    }

    #[test]
    fn constraints_and_boundaries_do_not_flip() {
        let mut mesh = square();
        let side = edge_between(&mesh, 0, 1);
        assert_eq!(mesh.flip(side), Err(EditError::Constraint(side)));
    }

    #[test]
    fn splitting_the_diagonal_makes_four_triangles() {
        let mut mesh = square();
        let diagonal = edge_between(&mesh, 0, 2);
        let split = mesh
            .split_edge(diagonal, Point2::new(0.5, 0.5), ())
            .expect("the middle is inside");
        assert_eq!(mesh.validate(), Ok(()));
        assert_eq!(
            (
                mesh.vertex_count(),
                mesh.edge_count(),
                mesh.triangle_count()
            ),
            (5, 8, 4)
        );
        assert_eq!(split.spokes.len(), 2);
        assert_eq!(mesh.edges_around(split.vertex).len(), 4);
    }

    #[test]
    fn splitting_a_side_keeps_it_a_constraint() {
        let mut mesh = square();
        let side = edge_between(&mesh, 0, 1);
        let split = mesh
            .split_edge(side, Point2::new(0.5, 0.), ())
            .expect("on the side");
        assert_eq!(mesh.validate(), Ok(()));
        assert!(
            split
                .halves
                .iter()
                .all(|&e| mesh.is_constraint(e) && mesh.is_boundary(e))
        );
        assert_eq!(mesh.edges_around(split.vertex).len(), 3);
    }

    #[test]
    fn a_split_point_off_the_edge_past_a_corner_folds() {
        let mut mesh = square();
        let diagonal = edge_between(&mesh, 0, 2);
        assert_eq!(
            mesh.split_edge(diagonal, Point2::new(2., 0.5), ()),
            Err(EditError::Folds(diagonal))
        );
    }

    /// A strip one period round a cylinder of period 4: vertices 0, 1, 2 at 0.5, 1.5, 2.5 along the
    /// bottom and 3, 4, 5 along the top, each triangle's corners unwrapped next to each other.
    pub(in crate::mesh) fn band() -> TriMesh<(), ()> {
        let domain = Domain::new([Axis::Periodic { period: 4. }, Axis::Open]);
        let step = |x: f64| domain.steps_of(Point2::new(x, 0.)).x;
        let vertices = (0..6)
            .map(|i| (Point2::new(step((i % 3) as f64 + 0.5), (i / 3) as f64), ()))
            .collect();
        let tris = (0..3u32)
            .flat_map(|i| {
                let j = (i + 1) % 3;
                let k = if j == 0 { [1, 0] } else { [0, 0] };
                [
                    [(i, [0, 0]), (j, k), (j + 3, k)],
                    [(i, [0, 0]), (j + 3, k), (i + 3, [0, 0])],
                ]
            })
            .collect::<Vec<_>>();
        let constraints = (0..3u32)
            .flat_map(|i| {
                let j = (i + 1) % 3;
                let k = if j == 0 { [1, 0] } else { [0, 0] };
                [((i, j, k), ()), ((j + 3, i + 3, neg(k)), ())]
            })
            .collect();
        assemble(domain, vertices, &tris, constraints, 0).expect("the band assembles")
    }

    #[test]
    fn a_band_round_a_cylinder_is_valid() {
        let mesh = band();
        assert_eq!(mesh.validate(), Ok(()));
        assert_eq!(
            (
                mesh.vertex_count(),
                mesh.edge_count(),
                mesh.triangle_count()
            ),
            (6, 12, 6)
        );
    }

    #[test]
    fn an_edge_across_the_cut_splits_past_it() {
        let mut mesh = band();
        // The bottom edge from vertex 2 (at 2) to vertex 0 (at 3, a period on).
        let e = edge_between(&mesh, 2, 0);
        let [a, b] = mesh.edge_points(e);
        assert_eq!((a.x, b.x), (2.5, 4.5));
        let split = mesh
            .split_edge(e, Point2::new(4.25, 0.), ())
            .expect("the point is on the edge, past the cut");
        assert_eq!(mesh.validate(), Ok(()));
        assert_eq!(mesh.position(split.vertex), Point2::new(0.25, 0.));
        let before = mesh
            .split_edge(split.halves[0], Point2::new(3.5, 0.), ())
            .expect("the point is on the edge, before the cut");
        assert_eq!(mesh.validate(), Ok(()));
        assert_eq!(mesh.position(before.vertex), Point2::new(3.5, 0.));
    }

    /// A torus of period 4 both ways, of one vertex and two triangles. Every edge's two triangles
    /// share both their other sides.
    fn one_vertex_torus() -> TriMesh<(), ()> {
        let domain = Domain::new([Axis::Periodic { period: 4. }, Axis::Periodic { period: 4. }]);
        let tris = [
            [(0, [0, 0]), (0, [1, 0]), (0, [1, 1])],
            [(0, [0, 0]), (0, [1, 1]), (0, [0, 1])],
        ];
        assemble(domain, vec![(Point2::ZERO, ())], &tris, HashMap::new(), 0)
            .expect("the torus assembles")
    }

    #[test]
    fn splitting_an_edge_whose_triangles_share_their_other_sides() {
        let mut mesh = one_vertex_torus();
        assert_eq!(mesh.validate(), Ok(()));
        let diagonal = mesh
            .edge_ids()
            .find(|&e| {
                let [a, b] = mesh.edge_points(e);
                (b - a).x.abs() == 4. && (b - a).y.abs() == 4.
            })
            .expect("the diagonal is an edge");
        let [a, b] = mesh.edge_points(diagonal);
        let middle = (a + b) / 2.;
        mesh.split_edge(diagonal, middle, ())
            .expect("the middle is inside");
        assert_eq!(mesh.validate(), Ok(()));
        assert_eq!(
            (
                mesh.vertex_count(),
                mesh.edge_count(),
                mesh.triangle_count()
            ),
            (2, 6, 4)
        );
    }

    #[test]
    fn diagonals_across_the_cut_flip() {
        let mut mesh = band();
        let e = edge_between(&mesh, 2, 3);
        mesh.flip(e).expect("the quad is a square");
        assert_eq!(mesh.validate(), Ok(()));
        let [a, b] = mesh.edge_points(e);
        assert_eq!((b - a).x.abs(), 2.);
    }
}
