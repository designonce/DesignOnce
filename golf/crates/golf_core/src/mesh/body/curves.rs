/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Each edge's points (level 3a), planned once by its own curve or taken as kept on the part, and
//! one face's view of them, with the extra points the face adds.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::sync::Arc;

use golf_spaces::Error;
use golf_spaces::Point3;
use golf_spaces::Toleranced;

use super::Corner;
use crate::geometry::EdgeKey;
use crate::geometry::SpaceCurveRef;
use crate::geometry::Umm;
use crate::geometry::VertexKey;
use crate::mesh::MeshError;
use crate::mesh::Tolerance;
use crate::part::Members;
use crate::part::Part;

/// How far apart a parameter and an end of an edge's range can be and still be the end, relative
/// to the larger of the range's span and 1.
const AT_END: f64 = 1e-12;

/// The parameters one edge is sampled at for one request (level 3a).
#[derive(Clone, Debug, PartialEq)]
pub struct EdgePlan {
    /// The tolerance the plan was made for.
    pub tolerance: Tolerance,
    /// The parameters of the curve the edge covers, start below end.
    pub range: (f64, f64),
    /// Increasing from one end of the range to the other, both ends included, with how far the
    /// chords between them can stray from the curve.
    pub params: Toleranced<Vec<f64>>,
}

#[derive(Clone, Debug)]
struct PlannedEdge<'a> {
    plan: Arc<EdgePlan>,
    curve: SpaceCurveRef<'a>,
    ends: [VertexKey; 2],
    /// The edge's own tolerance, within which two points on it are one.
    joins_within: f64,
}

/// A vertex, its point and its own tolerance.
pub(in crate::mesh) type PlanVertex = (VertexKey, Point3, f64);

/// The points of the edges of a scope, by key, with the scope's vertices.
#[derive(Clone, Debug)]
pub struct EdgePlans<'a> {
    edges: BTreeMap<EdgeKey, PlannedEdge<'a>>,
    vertices: Vec<PlanVertex>,
    error: Error,
}

/// Plans for a request, and those of them that were made for it and are not kept yet.
pub struct Planned<'a> {
    /// Every edge's plan, kept or made.
    pub plans: EdgePlans<'a>,
    /// The plans made for this request, by edge.
    pub made: Vec<(EdgeKey, Arc<EdgePlan>)>,
}

impl<'a> EdgePlans<'a> {
    /// Each of `edges` with the plan kept on the part for `tolerance` and the edge's range, or
    /// else the plan its curve makes, which is returned in `made`. An edge named twice is planned
    /// once and is in `made` once. The vertices are `members.vertices`.
    pub fn plan(
        part: &'a Part,
        members: &Members,
        edges: impl IntoIterator<Item = EdgeKey>,
        tolerance: &Tolerance,
    ) -> Result<Planned<'a>, MeshError> {
        part.validate_read()?;
        let mut made = Vec::new();
        let plans = edges
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|edge| {
                let record = part.edge_record(edge)?;
                let range = (record.range().0.0, record.range().1.0);
                let fits = |k: &EdgePlan| k.tolerance == *tolerance && k.range == range;
                if let Some(kept) = part.edge_plans(edge)?.find(fits)? {
                    return Ok((edge, kept));
                }
                let plan = Arc::new(EdgePlan {
                    tolerance: *tolerance,
                    range,
                    params: record
                        .curve_local()
                        .plan((Umm(range.0), Umm(range.1)), tolerance),
                });
                made.push((edge, plan.clone()));
                Ok((edge, plan))
            })
            .collect::<Result<Vec<_>, MeshError>>()?;
        Ok(Planned {
            plans: Self::from_plans(part, members, plans)?,
            made,
        })
    }

    /// [`Self::plan`] of every edge of `members`.
    pub fn plan_all(
        part: &'a Part,
        members: &Members,
        tolerance: &Tolerance,
    ) -> Result<Planned<'a>, MeshError> {
        Self::plan(part, members, members.edges.iter().copied(), tolerance)
    }

    /// The given plans as they are, the last of an edge given twice, with the vertices of
    /// `members`; an `Access` error where the part cannot be read, or for an edge or a vertex it
    /// does not have.
    pub fn from_plans(
        part: &'a Part,
        members: &Members,
        plans: impl IntoIterator<Item = (EdgeKey, Arc<EdgePlan>)>,
    ) -> Result<Self, MeshError> {
        part.validate_read()?;
        let edges = plans
            .into_iter()
            .map(|(edge, plan)| {
                let record = part.edge_record(edge)?;
                let planned = PlannedEdge {
                    plan,
                    curve: record.curve_local(),
                    ends: record.ends(),
                    joins_within: record.tolerance(),
                };
                Ok((edge, planned))
            })
            .collect::<Result<BTreeMap<_, _>, MeshError>>()?;
        let error = edges
            .values()
            .map(|planned| planned.plan.params.error)
            .fold(Error::ZERO, Error::max);
        let vertices = members
            .vertices
            .iter()
            .map(|&key| {
                let vertex = part.vertex(key)?;
                Ok((key, vertex.point_local(), vertex.tolerance()))
            })
            .collect::<Result<_, MeshError>>()?;
        Ok(Self {
            edges,
            vertices,
            error,
        })
    }

    /// The parameters of the edge's points, both ends included.
    pub fn params(&self, edge: EdgeKey) -> &[f64] {
        self.edges
            .get(&edge)
            .map_or(&[][..], |p| p.plan.params.value.as_slice())
    }

    /// How far the chords between the edges' points can stray from the edges.
    pub fn error(&self) -> Error {
        self.error
    }

    /// The edge's own tolerance.
    pub fn tolerance(&self, edge: EdgeKey) -> f64 {
        self.edges.get(&edge).map_or(0., |p| p.joins_within)
    }

    /// The point of the edge's curve at `t`, in the body's frame; `None` for an edge not planned.
    pub fn point(&self, edge: EdgeKey, t: f64) -> Option<Point3> {
        Some(self.edges.get(&edge)?.curve.point(Umm(t)))
    }

    pub(in crate::mesh) fn vertices(&self) -> &[PlanVertex] {
        &self.vertices
    }

    pub(in crate::mesh) fn edges(&self) -> impl Iterator<Item = (EdgeKey, &[f64], [VertexKey; 2])> {
        self.edges
            .iter()
            .map(|(&e, p)| (e, p.plan.params.value.as_slice(), p.ends))
    }

    /// The edge's range, where it starts and ends at one vertex.
    fn closed(&self, edge: EdgeKey) -> Option<(f64, f64)> {
        self.edges
            .get(&edge)
            .filter(|p| p.ends[0] == p.ends[1])
            .map(|p| p.plan.range)
    }
}

/// One face's view of the edge plans: refined where the face could not be started otherwise, and
/// the extra points the face adds on its edges.
pub(in crate::mesh) struct FaceCurves<'p> {
    plans: &'p EdgePlans<'p>,
    refined: BTreeMap<EdgeKey, Vec<f64>>,
    /// Pairs of points of the face's edges that are one point in its parameters: the second is
    /// placed where the first is.
    pub touches: Vec<[(EdgeKey, f64); 2]>,
    pub extras: Vec<(EdgeKey, f64)>,
    index: HashMap<(EdgeKey, u64), u32>,
}

impl<'p> FaceCurves<'p> {
    pub fn new(plans: &'p EdgePlans<'p>) -> Self {
        Self {
            plans,
            refined: BTreeMap::new(),
            touches: Vec::new(),
            extras: Vec::new(),
            index: HashMap::new(),
        }
    }

    pub fn plans(&self) -> &'p EdgePlans<'p> {
        self.plans
    }

    /// Forgets the extra points, for a new attempt at starting the face.
    pub fn clear_extras(&mut self) {
        self.extras.clear();
        self.index.clear();
    }

    pub fn params(&self, edge: EdgeKey) -> &[f64] {
        match self.refined.get(&edge) {
            Some(params) => params,
            None => self.plans.params(edge),
        }
    }

    pub fn closed(&self, edge: EdgeKey) -> Option<(f64, f64)> {
        self.plans.closed(edge)
    }

    /// The point at parameter `t` of the edge: a vertex at an end of its range, one of its planned
    /// points, or else one of the face's extra points, added the first time it is asked for.
    pub fn corner_at(&mut self, edge: EdgeKey, t: f64) -> Corner {
        if let Some(p) = self.plans.edges.get(&edge) {
            let range = p.plan.range;
            let near = AT_END * (range.1 - range.0).abs().max(1.);
            if (t - range.0).abs() <= near {
                return Corner::Vertex(p.ends[0]);
            }
            if (t - range.1).abs() <= near {
                return Corner::Vertex(p.ends[1]);
            }
            if let Ok(k) = p.plan.params.value.binary_search_by(|s| s.total_cmp(&t)) {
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

    /// Forgets the extra points added since the face had `count`, as one no chord took.
    pub fn forget_extras_from(&mut self, count: usize) {
        for (edge, t) in self.extras.drain(count.min(self.extras.len())..) {
            self.index.remove(&(edge, t.to_bits()));
        }
    }

    /// Adds the point at parameter `t` to the edge's points, where it is inside its range and not
    /// one of them already. Whether it was added.
    pub fn include(&mut self, edge: EdgeKey, t: f64) -> bool {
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
    pub fn touch(&mut self, pair: [(EdgeKey, f64); 2]) -> bool {
        let taken = self.touches.iter().flatten().any(|p| pair.contains(p));
        if !taken {
            self.touches.push(pair);
        }
        !taken
    }

    /// Each segment of the edge's points split in two, unless it already has `limit` times the
    /// segments of its plan. Whether it was.
    pub fn refine(&mut self, edge: EdgeKey, limit: usize) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::AccessError;
    use crate::geometry::ContextError;
    use crate::mesh::test_parts::TOLERANCE;
    use crate::mesh::test_parts::cube;
    use crate::mesh::test_parts::equal_chords;
    use crate::part::Operation;

    #[test]
    fn plans_given_for_an_ended_edit_are_refused() {
        let mut operation = Operation::new(cube()).expect("the cube is current");
        let pending = operation.snapshot().expect("the edit has a version");
        let owner = pending.owners().next().expect("the cube is a body");
        let members = pending.owner_members(owner).expect("the edit is open");
        drop(operation);
        let plans = EdgePlans::from_plans(&pending, &members, []).map(|_| ());
        assert_eq!(
            plans,
            Err(MeshError::Access(AccessError::Context(
                ContextError::Aborted
            )))
        );
    }

    #[test]
    fn an_edge_given_twice_takes_its_last_plan_and_that_plan_s_error() {
        let part = cube();
        let owner = part.owners().next().expect("the cube is a body");
        let members = part.owner_members(owner).expect("the cube is current");
        let edge = *members.edges.first().expect("the cube has edges");
        let plan = |error: Error| {
            Arc::new(EdgePlan {
                tolerance: TOLERANCE,
                range: (0., 1.),
                params: equal_chords(0., 1., 1, error),
            })
        };
        let given = [
            (edge, plan(Error::estimated(0.5))),
            (edge, plan(Error::ZERO)),
        ];
        let plans = EdgePlans::from_plans(&part, &members, given).expect("the cube is current");
        assert_eq!(plans.error(), Error::ZERO);
    }
}
