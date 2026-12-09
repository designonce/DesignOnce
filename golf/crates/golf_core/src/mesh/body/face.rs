/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! How one face's triangulation is refined, on its own.

use std::collections::HashSet;

use golf_spaces::Point2;

use super::Corner;
use super::boundary::Chord;
use super::boundary::EdgeUses;
use super::prepared::PreparedFace;
use crate::geometry::EdgeKey;
use crate::mesh::EdgeId as TriEdge;
use crate::mesh::Sag;
use crate::mesh::TriMesh;
use crate::mesh::orient;
use crate::mesh::refine::FlipRule;
use crate::mesh::refine::RefineRule;

/// A chord of an edge, whichever way a face runs it: the edge and its two parameters' bits.
pub(in crate::mesh) type ChordKey = (EdgeKey, u64, u64);

pub(in crate::mesh) fn chord_key(edge: EdgeKey, a: f64, b: f64) -> ChordKey {
    (edge, a.min(b).to_bits(), a.max(b).to_bits())
}

pub(in crate::mesh) type Triangulation = TriMesh<Corner, Chord>;

/// Refines a face by [`Sag`] inside it, and asks for a chord of an edge to be split where the edge
/// leaves the chord's triangle, the chord spans too much of a period, or the surface's normal turns
/// past the angle between its ends.
pub(in crate::mesh) struct FaceRule<'a> {
    pub face: &'a PreparedFace<'a>,
    pub sag: Sag<'a>,
    pub uses: EdgeUses,
    pub periods: [Option<f64>; 2],
    /// Chords that could not be split; not asked about again.
    pub blocked: HashSet<ChordKey>,
}

impl FlipRule<Corner, Chord> for FaceRule<'_> {
    fn should_flip(&mut self, mesh: &Triangulation, e: TriEdge) -> bool {
        self.sag.should_flip(mesh, e)
    }
}

impl RefineRule<Corner, Chord> for FaceRule<'_> {
    fn priority(&mut self, mesh: &Triangulation, e: TriEdge) -> Option<f64> {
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

    fn split_point(&mut self, mesh: &Triangulation, e: TriEdge) -> (Point2, Corner) {
        self.sag.split_point(mesh, e)
    }

    fn inside(&mut self, at: Point2) -> bool {
        self.face.holds(at)
    }

    fn helps(&mut self, mesh: &Triangulation, e: TriEdge, at: Point2) -> bool {
        self.sag.helps(mesh, e, at)
    }
}

/// How far, as a share of the chord, the edge must pass a side of the chord's triangle to count as
/// leaving it.
const BEYOND: f64 = 1e-2;

impl FaceRule<'_> {
    /// How much chord `e` of an edge needs splitting, whether or not it is blocked; `None` for a
    /// side along no edge, or one that needs none.
    fn chord_priority(&mut self, mesh: &Triangulation, e: TriEdge) -> Option<f64> {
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
        mesh: &Triangulation,
        e: TriEdge,
        edge: EdgeKey,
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
                .uv(self.face, edge, from + (to - from) * s, middle)
                .is_some_and(|p| beyond(pb, pc, p) || beyond(pc, pa, p))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Axis;
    use crate::mesh::Domain;
    use crate::mesh::Tolerance;
    use crate::mesh::body::boundary::Poles;
    use crate::mesh::body::boundary::face_boundary;
    use crate::mesh::body::curves::FaceCurves;
    use crate::mesh::body::face_mesh::chord_index;
    use crate::mesh::refine::Refiner;
    use crate::mesh::refine::Step;
    use crate::mesh::test_parts::LEAST;
    use crate::mesh::test_parts::TOLERANCE;
    use crate::mesh::test_parts::capped_cylinder;
    use crate::mesh::test_parts::domain_loops;
    use crate::mesh::test_parts::set_domain;

    #[test]
    fn refinement_adds_no_point_a_face_does_not_hold() {
        // The side of a capped cylinder triangulated from its boundary, with sides no longer than
        // 0.5, refined inside, its chords along its circles left alone. Fenced, it has the domain
        // of the side of a cylinder half as high.
        let h = 3.;
        let limited = Tolerance {
            max_length: 0.5,
            ..TOLERANCE
        };
        let body = capped_cylinder(1., h);
        let half = capped_cylinder(1., h / 2.);
        let lower = domain_loops(half.scope().face(half.faces[0]).expect("the side is read"));
        let plans = body.plans(None, &limited);
        let scope = body.scope();
        let side = scope.face(body.faces[0]).expect("the side is read");
        let built = face_boundary(
            side,
            &mut FaceCurves::new(&plans),
            &mut Poles::new(LEAST),
            1. / 3.,
        )
        .expect("the side's boundary is made");
        let periods = side.periods();
        let domain = Domain::new(periods.map(|p| match p {
            Some(period) => Axis::Periodic { period },
            None => Axis::Open,
        }));
        let start =
            TriMesh::from_boundaries(domain, built.boundaries).expect("the side is triangulated");
        let blocked = chord_index(&start).into_keys().collect::<HashSet<_>>();
        let mut fenced = body.scope();
        set_domain(
            fenced.face_mut(body.faces[0]).expect("the side is read"),
            lower,
        );
        let above = |face: &PreparedFace<'_>| {
            let mut mesh = start.clone();
            let mut rule = FaceRule {
                face,
                sag: Sag::new(face.surface, limited),
                uses: built.uses.clone(),
                periods,
                blocked: blocked.clone(),
            };
            let mut refiner = Refiner::new(&mut mesh, &mut rule, 1_000_000);
            assert_eq!(refiner.run(&mut mesh, &mut rule), Step::Done);
            mesh.vertex_ids()
                .filter(|&v| matches!(mesh.vertex(v), Corner::Own) && mesh.position(v).y > h / 2.)
                .count()
        };
        // Without the fence, refinement adds points above it.
        assert_eq!(above(side), 138);
        assert_eq!(
            above(fenced.face(body.faces[0]).expect("the side is read")),
            0
        );
    }
}
