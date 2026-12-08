/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! How one face's triangulation is refined, on its own.

use std::collections::HashSet;

use golf_spaces::Point2;

use super::Corner;
use super::boundary::Chord;
use super::boundary::EdgeUses;
use crate::mesh::EdgeId as TriEdge;
use crate::mesh::MeshSource;
use crate::mesh::Sag;
use crate::mesh::TriMesh;
use crate::mesh::orient;
use crate::mesh::refine::FlipRule;
use crate::mesh::refine::RefineRule;

/// A chord of an edge, whichever way a face runs it: the edge and its two parameters' bits.
pub(in crate::mesh) type ChordKey<E> = (E, u64, u64);

pub(in crate::mesh) fn chord_key<E>(edge: E, a: f64, b: f64) -> ChordKey<E> {
    (edge, a.min(b).to_bits(), a.max(b).to_bits())
}

pub(in crate::mesh) type Triangulation<V, E> = TriMesh<Corner<V, E>, Chord<E>>;

/// Refines a face by [`Sag`] inside it, and asks for a chord of an edge to be split where the edge
/// leaves the chord's triangle, the chord spans too much of a period, or the surface's normal turns
/// past the angle between its ends.
pub(in crate::mesh) struct FaceRule<'a, S: MeshSource + 'a> {
    pub source: &'a S,
    pub face: S::Face,
    pub sag: Sag<S::Surface<'a>>,
    pub uses: EdgeUses<S::Edge>,
    pub periods: [Option<f64>; 2],
    /// Chords that could not be split; not asked about again.
    pub blocked: HashSet<ChordKey<S::Edge>>,
}

impl<S: MeshSource> FlipRule<Corner<S::Vertex, S::Edge>, Chord<S::Edge>> for FaceRule<'_, S> {
    fn should_flip(&mut self, mesh: &Triangulation<S::Vertex, S::Edge>, e: TriEdge) -> bool {
        self.sag.should_flip(mesh, e)
    }
}

impl<S: MeshSource> RefineRule<Corner<S::Vertex, S::Edge>, Chord<S::Edge>> for FaceRule<'_, S> {
    fn priority(&mut self, mesh: &Triangulation<S::Vertex, S::Edge>, e: TriEdge) -> Option<f64> {
        match *mesh.edge(e) {
            Chord::Interior => self.sag.priority(mesh, e),
            Chord::Pole => None,
            Chord::Edge { edge, from, to } => {
                match self.blocked.contains(&chord_key(edge, from, to)) {
                    true => None,
                    false => self.chord_priority(mesh, e),
                }
            }
        }
    }

    fn split_point(
        &mut self,
        mesh: &Triangulation<S::Vertex, S::Edge>,
        e: TriEdge,
    ) -> (Point2, Corner<S::Vertex, S::Edge>) {
        self.sag.split_point(mesh, e)
    }

    fn inside(&mut self, at: Point2) -> bool {
        self.source.inside(self.face, at)
    }

    fn helps(&mut self, mesh: &Triangulation<S::Vertex, S::Edge>, e: TriEdge, at: Point2) -> bool {
        self.sag.helps(mesh, e, at)
    }
}

/// How far, as a share of the chord, the edge must pass a side of the chord's triangle to count as
/// leaving it.
const BEYOND: f64 = 1e-2;

impl<S: MeshSource> FaceRule<'_, S> {
    /// How much chord `e` of an edge needs splitting, whether or not it is blocked; `None` for a
    /// side along no edge, or one that needs none.
    fn chord_priority(
        &mut self,
        mesh: &Triangulation<S::Vertex, S::Edge>,
        e: TriEdge,
    ) -> Option<f64> {
        let Chord::Edge { edge, from, to } = *mesh.edge(e) else {
            return None;
        };
        let [pa, pb] = mesh.edge_points(e);
        let spans = (0..2)
            .any(|i| self.periods[i].is_some_and(|period| (pb[i] - pa[i]).abs() > period / 3.));
        let own = (spans || self.leaves_its_triangle(mesh, e, edge, from, to)).then_some(2.);
        // The edge's plan follows its curve, not how the surface's normal turns along it: where
        // that turns past the angle, no facet beside the chord can be within it.
        let turn = Some(self.sag.turn_excess(mesh, e)).filter(|&t| t > 1.);
        own.into_iter()
            .chain(turn)
            .chain(self.sag.priority(mesh, e))
            .reduce(f64::max)
    }

    /// Whether the edge, between the chord's ends, crosses one of the other sides of the triangle
    /// beside the chord.
    fn leaves_its_triangle(
        &self,
        mesh: &Triangulation<S::Vertex, S::Edge>,
        e: TriEdge,
        edge: S::Edge,
        from: f64,
        to: f64,
    ) -> bool {
        let (t, _) = mesh.edge_triangles(e);
        let [a, b] = mesh.edge_ends(e);
        let corners = mesh.triangle(t);
        let points = mesh.triangle_points(t);
        let Some(i) = corners.iter().position(|&v| v == a) else {
            return false;
        };
        let (pa, pb, pc) = (points[i], points[(i + 1) % 3], points[(i + 2) % 3]);
        if corners[(i + 1) % 3] != b {
            return false;
        }
        let middle = (pa + pb) / 2.;
        let margin = BEYOND * (pb - pa).length();
        let beyond = |p: Point2, q: Point2, x: Point2| {
            let side = (q - p).length();
            side > 0. && orient(p, q, x) < 0. && (q - p).perp_dot(x - p).abs() / side > margin
        };
        [0.25, 0.5, 0.75].iter().any(|s| {
            self.uses
                .uv(
                    self.source,
                    self.face,
                    edge,
                    from + (to - from) * s,
                    middle,
                    self.periods,
                )
                .is_some_and(|p| beyond(pb, pc, p) || beyond(pc, pa, p))
        })
    }
}
