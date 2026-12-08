/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Putting a point on a boundary edge by triangulating the triangles beside it again.

use std::collections::BTreeSet;
use std::collections::HashMap;

use golf_spaces::Point2;

use super::Edge;
use super::EdgeId;
use super::EditError;
use super::Half;
use super::NONE;
use super::Split;
use super::TriMesh;
use super::Vertex;
use super::VertexId;
use super::next;
use super::prev;
use crate::mesh::domain::Offset;
use crate::mesh::domain::add;
use crate::mesh::domain::sub;
use crate::mesh::earcut::triangulate;
use crate::mesh::predicates::orient;
use crate::mesh::predicates::segments_meet;

/// The most triangles [`TriMesh::insert_on_boundary`] replaces around one point.
const MOST_REPLACED: usize = 16;

/// A corner of the outline of the triangles to replace.
#[derive(Clone, Copy, Debug)]
struct RingPoint {
    vertex: u32,
    /// Whole periods from the outline's first corner.
    offset: Offset,
    /// The half-edge from this corner to the next, in one of the triangles.
    inner: u32,
}

/// Triangles to replace, which make a disk with every vertex on its outline.
struct Cavity {
    /// Anticlockwise from the start of the boundary edge, so that the edge is its first side.
    ring: Vec<RingPoint>,
    triangles: Vec<u32>,
}

impl<V, E> TriMesh<V, E> {
    /// Puts a vertex at `at`, given in parameters unwrapped next to the start of boundary edge `e`,
    /// so that the boundary runs from the edge's start through the vertex to its end. Where
    /// [`Self::split_edge`] would fold a triangle, the triangles between the edge and the new sides
    /// are triangulated again; `spokes` are then the new edges inside them. A point outside the
    /// region and beyond the edge's ends is refused, as is one whose new sides would cross a
    /// constraint, leave a vertex outside the region, or need more than `MOST_REPLACED` triangles
    /// or ones with a vertex inside them.
    pub fn insert_on_boundary(&mut self, e: EdgeId, at: Point2, data: V) -> Result<Split, EditError>
    where
        E: Clone + Default,
    {
        if self.can_split_edge(e, at).is_ok() {
            return self.split_edge(e, at, data);
        }
        let h = self.edges[e.index()].half;
        if self.halves[h as usize].twin != NONE {
            return Err(EditError::Folds(e));
        }
        let m = self.domain.steps_of(at);
        let cavity = self.cavity(h, m).ok_or(EditError::Blocked(e))?;
        let mut points = cavity
            .ring
            .iter()
            .map(|&p| self.ring_steps(p))
            .collect::<Vec<_>>();
        points.insert(1, m);
        let outline = (0..points.len()).collect::<Vec<_>>();
        let (triangles, _) = triangulate(&points, &outline, &[], self.domain.step_scale())
            .map_err(|_| EditError::Blocked(e))?;
        if triangles.len() != cavity.triangles.len() + 1 {
            return Err(EditError::Blocked(e));
        }
        Ok(self.refill(e, &cavity, m, &triangles, data))
    }

    fn ring_steps(&self, p: RingPoint) -> Point2 {
        self.vertices[p.vertex as usize].at + self.domain.shift(p.offset)
    }

    /// The triangles, grown from the one beside boundary half-edge `h`, whose outline neither side
    /// from `h`'s ends to `m` crosses. `None` where `m` is outside the region beyond the edge's
    /// ends, or growing them would cross a constraint, meet a vertex twice or pass `MOST_REPLACED`.
    fn cavity(&self, h: u32, m: Point2) -> Option<Cavity> {
        let (h1, h2) = (next(h), prev(h));
        let k1 = self.halves[h as usize].offset;
        let mut cavity = Cavity {
            ring: vec![
                RingPoint {
                    vertex: self.origin(h),
                    offset: [0, 0],
                    inner: h,
                },
                RingPoint {
                    vertex: self.origin(h1),
                    offset: k1,
                    inner: h1,
                },
                RingPoint {
                    vertex: self.origin(h2),
                    offset: add(k1, self.halves[h1 as usize].offset),
                    inner: h2,
                },
            ],
            triangles: vec![h / 3],
        };
        let (a, b) = (
            self.ring_steps(cavity.ring[0]),
            self.ring_steps(cavity.ring[1]),
        );
        let scale = self.domain.step_scale();
        let along = ((m - a) * scale).dot((b - a) * scale);
        let beyond = along <= 0. || along >= ((b - a) * scale).length_squared();
        if orient(a, b, m) <= 0. && beyond {
            return None;
        }
        loop {
            let ring = &cavity.ring;
            let n = ring.len();
            let points = ring.iter().map(|&p| self.ring_steps(p)).collect::<Vec<_>>();
            let crossed = (1..n).find(|&i| {
                let (p, q) = (points[i], points[(i + 1) % n]);
                let by_am = match i == n - 1 {
                    true => overlap(a, m, p),
                    false => segments_meet(a, m, p, q),
                };
                let by_mb = match i == 1 {
                    true => overlap(b, m, q),
                    false => segments_meet(m, b, p, q),
                };
                by_am || by_mb
            });
            // With no side crossed, the outline from the edge's end back to its start lies all
            // inside or all outside the triangle the edge makes with `m`. Inside, the new outline
            // runs clockwise, and ear clipping refuses it.
            let Some(i) = crossed else {
                return Some(cavity);
            };
            let side = ring[i].inner;
            let twin = self.halves[side as usize].twin;
            let constraint = self.edges[self.halves[side as usize].edge as usize].constraint;
            if twin == NONE || constraint || cavity.triangles.len() >= MOST_REPLACED {
                return None;
            }
            let r = self.origin(prev(twin));
            if ring.iter().any(|p| p.vertex == r) {
                return None;
            }
            let offset = add(ring[i].offset, self.halves[next(twin) as usize].offset);
            cavity.ring[i].inner = next(twin);
            cavity.ring.insert(
                i + 1,
                RingPoint {
                    vertex: r,
                    offset,
                    inner: prev(twin),
                },
            );
            cavity.triangles.push(twin / 3);
        }
    }

    /// Replaces the cavity's triangles with `triangles`, given as corners of its outline with `m`
    /// after the first, in their slots and one more.
    fn refill(
        &mut self,
        e: EdgeId,
        cavity: &Cavity,
        m: Point2,
        triangles: &[[usize; 3]],
        data: V,
    ) -> Split
    where
        E: Clone + Default,
    {
        let (cell, k_m) = self.domain.wrap(m);
        let vm = self.vertices.len() as u32;
        self.vertices.push(Vertex {
            at: cell,
            out: NONE,
            data,
        });
        let e_mb = self.edges.len() as u32;
        let chord = &self.edges[e.index()];
        let second = Edge {
            half: NONE,
            constraint: chord.constraint,
            version: 0,
            data: chord.data.clone(),
        };
        self.edges.push(second);
        let ring = &cavity.ring;
        let corners = [(ring[0].vertex, ring[0].offset), (vm, k_m)]
            .into_iter()
            .chain(ring[1..].iter().map(|p| (p.vertex, p.offset)))
            .collect::<Vec<_>>();
        // Each side of the new outline: its edge and the half-edge outside it.
        let sides = [(e.0, NONE), (e_mb, NONE)]
            .into_iter()
            .chain(ring[1..].iter().map(|p| {
                let half = self.halves[p.inner as usize];
                (half.edge, half.twin)
            }))
            .collect::<Vec<_>>();
        let mut free = cavity
            .triangles
            .iter()
            .flat_map(|&t| (t * 3..t * 3 + 3).map(|h| self.halves[h as usize].edge))
            .filter(|edge| sides.iter().all(|&(side, _)| side != *edge))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        for &(edge, _) in &sides[2..] {
            self.edges[edge as usize].version += 1;
        }
        self.edges[e.index()].version += 1;
        let slots = cavity
            .triangles
            .iter()
            .copied()
            .chain([self.triangle_count() as u32])
            .collect::<Vec<_>>();
        let filler = self.halves[self.edges[e.index()].half as usize];
        self.halves.extend([filler; 3]);
        let n = corners.len();
        let mut open: HashMap<(usize, usize), u32> = HashMap::new();
        let mut spokes = Vec::new();
        for (tri, &slot) in triangles.iter().zip(&slots) {
            for k in 0..3 {
                let (i, j) = (tri[k], tri[(k + 1) % 3]);
                let h = slot * 3 + k as u32;
                let (edge, twin) = match (j == (i + 1) % n, open.remove(&(j, i))) {
                    (true, _) => sides[i],
                    (false, Some(other)) => (self.halves[other as usize].edge, other),
                    (false, None) => {
                        let edge = free.pop().unwrap_or(self.edges.len() as u32);
                        let fresh = Edge {
                            half: NONE,
                            constraint: false,
                            version: 0,
                            data: E::default(),
                        };
                        match self.edges.get_mut(edge as usize) {
                            Some(old) => {
                                *old = Edge {
                                    version: old.version + 1,
                                    ..fresh
                                }
                            }
                            None => self.edges.push(fresh),
                        }
                        spokes.push(EdgeId(edge));
                        open.insert((i, j), h);
                        (edge, NONE)
                    }
                };
                self.place(
                    h,
                    Half {
                        origin: corners[i].0,
                        twin,
                        edge,
                        offset: sub(corners[j].1, corners[i].1),
                    },
                );
            }
        }
        for &(v, _) in &corners {
            self.settle_out(v);
        }
        Split {
            vertex: VertexId(vm),
            halves: [e, EdgeId(e_mb)],
            spokes,
        }
    }
}

/// Whether the segments `s`–`x` and `s`–`y` share a point other than `s`.
fn overlap(s: Point2, x: Point2, y: Point2) -> bool {
    orient(s, x, y) == 0. && (x - s).dot(y - s) > 0.
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;

    use super::*;
    use crate::mesh::domain::Axis;
    use crate::mesh::domain::Domain;
    use crate::mesh::tri_mesh::assemble;

    /// A mesh of `points`, each moved by `shift` along the first parameter, with `outline`'s sides
    /// as its boundary.
    fn mesh_of(
        domain: Domain,
        shift: f64,
        points: &[(f64, f64)],
        tris: &[[u32; 3]],
        outline: &[u32],
    ) -> TriMesh<(), ()> {
        let (cells, offsets): (Vec<_>, Vec<_>) = points
            .iter()
            .map(|&(x, y)| domain.wrap(domain.steps_of(Point2::new(x + shift, y))))
            .unzip();
        let vertices = cells.into_iter().map(|p| (p, ())).collect();
        let tris = tris
            .iter()
            .map(|t| t.map(|v| (v, offsets[v as usize])))
            .collect::<Vec<_>>();
        let constraints = (0..outline.len())
            .map(|i| {
                let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
                ((a, b, sub(offsets[b as usize], offsets[a as usize])), ())
            })
            .collect();
        assemble(domain, vertices, &tris, constraints, 1).expect("the mesh assembles")
    }

    /// A boundary edge from (0, 0) to (1, 0) whose triangle is a sliver: its third corner is just
    /// past the edge's end, a hundredth of the edge's length off it. The triangle above it reaches
    /// (0.5, 1).
    fn sliver(domain: Domain, shift: f64) -> TriMesh<(), ()> {
        let points = [(0., 0.), (1., 0.), (1.1, 0.01), (0.5, 1.)];
        mesh_of(
            domain,
            shift,
            &points,
            &[[0, 1, 2], [0, 2, 3]],
            &[0, 1, 2, 3],
        )
    }

    fn edge_from(mesh: &TriMesh<(), ()>, a: u32, b: u32) -> EdgeId {
        mesh.edge_ids()
            .find(|&e| mesh.edge_ends(e).map(|v| v.0) == [a, b])
            .expect("the edge exists")
    }

    #[test]
    fn a_point_past_the_sliver_beside_an_edge_is_put_on_the_boundary() {
        let cylinder = Domain::new([Axis::Periodic { period: 4. }, Axis::Open]);
        // On the cylinder, the period's cut lies between the edge's start and its end.
        for (domain, shift) in [(Domain::plane(), 0.), (cylinder, 3.5)] {
            let mut mesh = sliver(domain, shift);
            let e = edge_from(&mesh, 0, 1);
            let at = Point2::new(0.5 + shift, 0.05);
            assert_eq!(mesh.can_split_edge(e, at), Err(EditError::Folds(e)));
            let split = mesh
                .insert_on_boundary(e, at, ())
                .expect("the triangle above the sliver has room for the point");
            assert_eq!(mesh.validate(), Ok(()));
            assert_eq!(
                (
                    mesh.vertex_count(),
                    mesh.edge_count(),
                    mesh.triangle_count()
                ),
                (5, 7, 3)
            );
            let ends = split.halves.map(|h| mesh.edge_ends(h).map(|v| v.0));
            assert_eq!(ends, [[0, 4], [4, 1]]);
            assert!(split.halves.iter().all(|&h| mesh.is_boundary(h)));
            assert_eq!(split.spokes.len(), 2);
        }
    }

    #[test]
    fn a_point_outside_beyond_the_edge_s_end_is_refused() {
        let mut mesh = sliver(Domain::plane(), 0.);
        let e = edge_from(&mesh, 0, 1);
        let at = Point2::new(1.5, -0.001);
        assert_eq!(mesh.can_split_edge(e, at), Err(EditError::Folds(e)));
        assert_eq!(
            mesh.insert_on_boundary(e, at, ()),
            Err(EditError::Blocked(e))
        );
    }

    #[test]
    fn a_point_whose_sides_would_cross_the_boundary_is_refused() {
        let mut mesh = sliver(Domain::plane(), 0.);
        let e = edge_from(&mesh, 2, 3);
        // The side from (1.1, 0.01) to this point crosses the boundary from (0.5, 1) to (0, 0).
        let at = Point2::new(-0.5, 0.2);
        assert_eq!(mesh.can_split_edge(e, at), Err(EditError::Folds(e)));
        assert_eq!(
            mesh.insert_on_boundary(e, at, ()),
            Err(EditError::Blocked(e))
        );
    }

    #[test]
    fn a_point_whose_sides_would_leave_a_vertex_outside_is_refused() {
        // A square with a vertex at (0.5, 0.1), above the middle of its bottom side.
        let points = [(0., 0.), (1., 0.), (0.5, 0.1), (1., 1.), (0., 1.)];
        let tris = [[0, 1, 2], [1, 3, 2], [2, 3, 4], [0, 2, 4]];
        let mut mesh = mesh_of(Domain::plane(), 0., &points, &tris, &[0, 1, 3, 4]);
        let e = edge_from(&mesh, 0, 1);
        let at = Point2::new(0.5, 0.5);
        assert_eq!(mesh.can_split_edge(e, at), Err(EditError::Folds(e)));
        assert_eq!(
            mesh.insert_on_boundary(e, at, ()),
            Err(EditError::Blocked(e))
        );
    }
}
