/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Each edge's points (level 3a), planned once by its own curve, and one
//! face's view of them, with the extra points the face adds.

use std::collections::BTreeMap;
use std::collections::HashMap;

use golf_spaces::Error;
use golf_spaces::Point3;

use super::Corner;
use super::SourceError;
use crate::mesh::CurveMap;
use crate::mesh::MeshError;
use crate::mesh::MeshSource;
use crate::mesh::Tolerance;

/// How far apart a parameter and an end of an edge's range can be and still be the end, relative
/// to the larger of the range's span and 1.
const AT_END: f64 = 1e-12;

#[derive(Clone, Debug)]
struct EdgePoints<V> {
    /// Increasing, from one end of the range to the other.
    params: Vec<f64>,
    ends: [V; 2],
    range: (f64, f64),
    tolerance: f64,
}

/// A vertex, its point and its own tolerance.
pub(in crate::mesh) type PlanVertex<V> = (V, Point3, f64);

/// The points of every edge of a source (level 3a), by the source's vertex and edge keys.
#[derive(Clone, Debug)]
pub struct EdgePlans<V, E> {
    edges: BTreeMap<E, EdgePoints<V>>,
    vertices: Vec<PlanVertex<V>>,
    error: Error,
}

impl<V: Copy + Eq, E: Copy + Ord + core::fmt::Debug> EdgePlans<V, E> {
    /// The points of every edge of `source`; an [`Edge`](crate::mesh::MeshError::Edge) error for an
    /// edge it lists but cannot give.
    pub fn new<S: MeshSource<Vertex = V, Edge = E>>(
        source: &S,
        tolerance: &Tolerance,
    ) -> Result<Self, SourceError<S>> {
        Self::for_edges(source, source.edges(), tolerance)
    }

    /// The points of `edges` only, as meshing some of the faces needs; an
    /// [`Edge`](crate::mesh::MeshError::Edge) error for one the source cannot give.
    pub fn for_edges<S: MeshSource<Vertex = V, Edge = E>>(
        source: &S,
        edges: impl IntoIterator<Item = E>,
        tolerance: &Tolerance,
    ) -> Result<Self, SourceError<S>> {
        let mut error = Error::ZERO;
        let edges = edges
            .into_iter()
            .map(|edge| {
                let e = source.edge(edge).ok_or(MeshError::Edge { edge })?;
                let plan = e.curve.plan(e.range.0, e.range.1, tolerance);
                error = error.max(plan.error);
                let points = EdgePoints {
                    params: plan.value,
                    ends: e.ends,
                    range: e.range,
                    tolerance: source.edge_tolerance(edge),
                };
                Ok((edge, points))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            edges,
            vertices: source
                .vertices()
                .into_iter()
                .map(|(v, p)| (v, p, source.vertex_tolerance(v)))
                .collect(),
            error,
        })
    }
}

impl<V: Copy + Eq, E: Copy + Ord> EdgePlans<V, E> {
    /// The parameters of the edge's points, both ends included.
    pub fn params(&self, edge: E) -> &[f64] {
        self.edges
            .get(&edge)
            .map_or(&[][..], |p| p.params.as_slice())
    }

    /// How far the chords between the edges' points can stray from the edges.
    pub fn error(&self) -> Error {
        self.error
    }

    /// The edge's own tolerance, as its source gives it.
    pub fn tolerance(&self, edge: E) -> f64 {
        self.edges.get(&edge).map_or(0., |p| p.tolerance)
    }

    pub(in crate::mesh) fn vertices(&self) -> &[PlanVertex<V>] {
        &self.vertices
    }

    pub(in crate::mesh) fn edges(&self) -> impl Iterator<Item = (E, &[f64], [V; 2])> {
        self.edges
            .iter()
            .map(|(&e, p)| (e, p.params.as_slice(), p.ends))
    }

    /// The edge's range, where it starts and ends at one vertex.
    fn closed(&self, edge: E) -> Option<(f64, f64)> {
        self.edges
            .get(&edge)
            .filter(|p| p.ends[0] == p.ends[1])
            .map(|p| p.range)
    }
}

/// One face's view of the edge plans: refined where the face could not be started otherwise, and
/// the extra points the face adds on its edges.
pub(in crate::mesh) struct FaceCurves<'p, V, E> {
    plans: &'p EdgePlans<V, E>,
    refined: BTreeMap<E, Vec<f64>>,
    /// Pairs of points of the face's edges that are one point in its parameters: the second is
    /// placed where the first is.
    pub touches: Vec<[(E, f64); 2]>,
    pub extras: Vec<(E, f64)>,
    index: HashMap<(E, u64), u32>,
}

impl<'p, V: Copy + Eq, E: Copy + Ord + core::hash::Hash> FaceCurves<'p, V, E> {
    pub fn new(plans: &'p EdgePlans<V, E>) -> Self {
        Self {
            plans,
            refined: BTreeMap::new(),
            touches: Vec::new(),
            extras: Vec::new(),
            index: HashMap::new(),
        }
    }

    pub fn plans(&self) -> &'p EdgePlans<V, E> {
        self.plans
    }

    /// Forgets the extra points, for a new attempt at starting the face.
    pub fn clear_extras(&mut self) {
        self.extras.clear();
        self.index.clear();
    }

    pub fn params(&self, edge: E) -> &[f64] {
        match self.refined.get(&edge) {
            Some(params) => params,
            None => self.plans.params(edge),
        }
    }

    pub fn closed(&self, edge: E) -> Option<(f64, f64)> {
        self.plans.closed(edge)
    }

    /// The point at parameter `t` of the edge: a vertex at an end of its range, one of its planned
    /// points, or else one of the face's extra points, added the first time it is asked for.
    pub fn corner_at(&mut self, edge: E, t: f64) -> Corner<V, E> {
        if let Some(p) = self.plans.edges.get(&edge) {
            let near = AT_END * (p.range.1 - p.range.0).abs().max(1.);
            if (t - p.range.0).abs() <= near {
                return Corner::Vertex(p.ends[0]);
            }
            if (t - p.range.1).abs() <= near {
                return Corner::Vertex(p.ends[1]);
            }
            if let Ok(k) = p.params.binary_search_by(|s| s.total_cmp(&t)) {
                return Corner::Edge(edge, k as u32);
            }
        }
        let extras = &mut self.extras;
        let k = *self.index.entry((edge, t.to_bits())).or_insert_with(|| {
            extras.push((edge, t));
            extras.len() as u32 - 1
        });
        Corner::Extra(k)
    }

    /// Adds the point at parameter `t` to the edge's points, where it is inside its range and not
    /// one of them already. Whether it was added.
    pub fn include(&mut self, edge: E, t: f64) -> bool {
        let params = self.params(edge);
        let (Some(&first), Some(&last)) = (params.first(), params.last()) else {
            return false;
        };
        if t <= first.min(last) || t >= first.max(last) || params.contains(&t) {
            return false;
        }
        let mut params = params.to_vec();
        params.push(t);
        match first <= last {
            true => params.sort_by(f64::total_cmp),
            false => params.sort_by(|a, b| b.total_cmp(a)),
        }
        self.refined.insert(edge, params);
        true
    }

    /// Places the point `pair[1]` where `pair[0]` is in the face's parameters, unless either is
    /// in a pair already. Whether it was added.
    pub fn touch(&mut self, pair: [(E, f64); 2]) -> bool {
        let taken = self.touches.iter().flatten().any(|p| pair.contains(p));
        if !taken {
            self.touches.push(pair);
        }
        !taken
    }

    /// Each segment of the edge's points split in two, unless it already has `limit` times the
    /// segments of its plan. Whether it was.
    pub fn refine(&mut self, edge: E, limit: usize) -> bool {
        let first = self.plans.params(edge).len().saturating_sub(1).max(1);
        let params = self.params(edge);
        if params.len().saturating_sub(1) >= first * limit {
            return false;
        }
        let mut refined = Vec::with_capacity(params.len() * 2);
        for w in params.windows(2) {
            refined.push(w[0]);
            refined.push((w[0] + w[1]) / 2.);
        }
        refined.extend(params.last());
        self.refined.insert(edge, refined);
        true
    }
}
