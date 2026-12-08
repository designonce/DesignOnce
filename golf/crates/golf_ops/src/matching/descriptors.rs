/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::ops::Range;

use super::MatchOptions;
use super::prepare::Family;
use super::prepare::PreparedEdge;
use super::prepare::rounding;

/// Chord, two half-chords, four quarter-chords and two analytic radii.
pub(super) const DIMENSIONS: usize = 9;
/// The first seven descriptor coordinates are sampled distances in millimetres.
pub(super) const DISTANCES: usize = 7;
/// The most target descriptions examined individually at a tree leaf.
const LEAF_SIZE: usize = 8;
/// Both endpoints contribute to the uncertainty of a sampled distance.
const ENDPOINTS: f64 = 2.;

#[derive(Clone, Copy)]
pub(super) struct Description {
    values: [f64; DIMENSIONS],
    error: f64,
    unresolved_bend: bool,
}

impl Description {
    pub fn key(self) -> ([u64; DIMENSIONS], u64, bool) {
        (
            self.values.map(f64::to_bits),
            self.error.to_bits(),
            self.unresolved_bend,
        )
    }
    pub fn new(edge: &PreparedEdge, options: MatchOptions) -> Self {
        let mut values = edge.signature;
        let mut error = ENDPOINTS * (edge.uncertainty + edge.signature_rounding);
        let mut unresolved_bend = false;
        // Three defining samples can agree across different NURBS parameterizations.
        if edge.family == Some(Family::Nurbs) {
            values[3..DISTANCES].fill(0.);
            let rounding = rounding(&edge.points);
            error = ENDPOINTS * (edge.uncertainty + rounding);
            unresolved_bend = (edge.points[2] - edge.points[0])
                .try_normalize()
                .is_none_or(|axis| {
                    let altitude = axis.cross(edge.points[1] - edge.points[0]).length();
                    !altitude.is_finite()
                        || altitude <= options.tolerance + edge.uncertainty + rounding
                });
        }
        if edge.full(options) {
            values[..DISTANCES].fill(0.);
            error = 0.;
        } else if !values[..DISTANCES].iter().all(|v| v.is_finite()) {
            values[..DISTANCES].fill(0.);
            error = f64::INFINITY;
        }
        Self {
            values,
            error,
            unresolved_bend,
        }
    }

    pub fn matches(&self, other: &Self, options: MatchOptions) -> bool {
        (0..DIMENSIONS).all(|axis| {
            let other_error = other.error_at(axis);
            (self.values[axis] - other.values[axis]).abs()
                <= self.width(axis, options) + other_error
        })
    }

    pub fn query(self, options: MatchOptions) -> Bounds {
        self.bounds(std::array::from_fn(|axis| self.width(axis, options)))
    }

    fn width(&self, axis: usize, options: MatchOptions) -> f64 {
        if axis < DISTANCES {
            let candidate = if axis == 0 {
                options.candidate_tolerance
            } else {
                ENDPOINTS * options.candidate_tolerance
            };
            candidate + self.error_at(axis)
        } else {
            options.dimension_tolerance
        }
    }

    fn error_at(&self, axis: usize) -> f64 {
        if axis >= DISTANCES {
            0.
        } else if self.unresolved_bend && (axis == 1 || axis == 2) {
            f64::INFINITY
        } else {
            self.error
        }
    }

    fn bounds(self, widths: [f64; DIMENSIONS]) -> Bounds {
        Bounds {
            low: std::array::from_fn(|i| (self.values[i] - widths[i]).next_down()),
            high: std::array::from_fn(|i| (self.values[i] + widths[i]).next_up()),
        }
    }

    fn uncertainty(self) -> Bounds {
        self.bounds(std::array::from_fn(|i| self.error_at(i)))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Bounds {
    low: [f64; DIMENSIONS],
    high: [f64; DIMENSIONS],
}

impl Bounds {
    fn overlaps(&self, other: &Self) -> bool {
        (0..DIMENSIONS).all(|i| self.low[i] <= other.high[i] && self.high[i] >= other.low[i])
    }
}

struct Node {
    outer: Bounds,
    inner: Bounds,
    range: Range<usize>,
    children: Option<[usize; 2]>,
}

pub(super) struct Index {
    indices: Vec<usize>,
    nodes: Vec<Node>,
}

impl Index {
    /// Counts tree nodes and individually tested descriptions against `remaining`.
    /// The visitor can charge additional posting work and stop traversal by returning false.
    pub fn visit_bounded(
        &self,
        query: Bounds,
        descriptions: &[Description],
        remaining: &mut usize,
        visitor: &mut impl FnMut(usize, &mut usize) -> bool,
    ) -> bool {
        self.nodes.is_empty() || self.visit_bounded_at(0, query, descriptions, remaining, visitor)
    }

    fn visit_bounded_at(
        &self,
        at: usize,
        query: Bounds,
        descriptions: &[Description],
        remaining: &mut usize,
        visitor: &mut impl FnMut(usize, &mut usize) -> bool,
    ) -> bool {
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        let node = &self.nodes[at];
        if !query.overlaps(&node.outer) {
            return true;
        }
        if let Some(children) = node.children {
            return children.iter().all(|&child| {
                self.visit_bounded_at(child, query, descriptions, remaining, visitor)
            });
        }
        for &i in &self.indices[node.range.clone()] {
            if *remaining == 0 {
                return false;
            }
            *remaining -= 1;
            if query.overlaps(&descriptions[i].uncertainty()) && !visitor(i, remaining) {
                return false;
            }
        }
        true
    }

    pub fn new(indices: Vec<usize>, descriptions: &[Description]) -> Self {
        let mut index = Self {
            indices,
            nodes: Vec::new(),
        };
        if !index.indices.is_empty() {
            index.build(0..index.indices.len(), descriptions);
        }
        index
    }

    fn build(&mut self, range: Range<usize>, descriptions: &[Description]) -> usize {
        let (outer, inner) = self.indices[range.clone()]
            .iter()
            .map(|&i| descriptions[i].uncertainty())
            .fold(
                (
                    Bounds {
                        low: [f64::INFINITY; DIMENSIONS],
                        high: [f64::NEG_INFINITY; DIMENSIONS],
                    },
                    Bounds {
                        low: [f64::NEG_INFINITY; DIMENSIONS],
                        high: [f64::INFINITY; DIMENSIONS],
                    },
                ),
                |(mut outer, mut inner), b| {
                    for i in 0..DIMENSIONS {
                        outer.low[i] = outer.low[i].min(b.low[i]);
                        outer.high[i] = outer.high[i].max(b.high[i]);
                        inner.low[i] = inner.low[i].max(b.low[i]);
                        inner.high[i] = inner.high[i].min(b.high[i]);
                    }
                    (outer, inner)
                },
            );
        let at = self.nodes.len();
        self.nodes.push(Node {
            outer,
            inner,
            range: range.clone(),
            children: None,
        });
        if range.len() > LEAF_SIZE {
            let axis = (0..DIMENSIONS)
                .filter(|&i| (outer.high[i] - outer.low[i]).is_finite())
                .max_by(|&a, &b| {
                    (outer.high[a] - outer.low[a]).total_cmp(&(outer.high[b] - outer.low[b]))
                })
                .unwrap_or(0);
            let middle = range.len() / 2;
            self.indices[range.clone()].select_nth_unstable_by(middle, |&a, &b| {
                descriptions[a].values[axis]
                    .total_cmp(&descriptions[b].values[axis])
                    .then_with(|| descriptions[a].error.total_cmp(&descriptions[b].error))
                    .then(a.cmp(&b))
            });
            let middle = range.start + middle;
            let children = [
                self.build(range.start..middle, descriptions),
                self.build(middle..range.end, descriptions),
            ];
            self.nodes[at].children = Some(children);
        }
        at
    }

    pub fn count(&self, query: Bounds, descriptions: &[Description]) -> usize {
        if self.nodes.is_empty() {
            0
        } else {
            self.count_at(0, query, descriptions)
        }
    }

    fn count_at(&self, at: usize, query: Bounds, descriptions: &[Description]) -> usize {
        let node = &self.nodes[at];
        if !query.overlaps(&node.outer) {
            return 0;
        }
        // These bounds also cover a query spanning every disjoint target interval.
        if query.overlaps(&node.inner) {
            return node.range.len();
        }
        match node.children {
            Some(children) => children
                .iter()
                .map(|&i| self.count_at(i, query, descriptions))
                .sum(),
            None => self.indices[node.range.clone()]
                .iter()
                .filter(|&&i| query.overlaps(&descriptions[i].uncertainty()))
                .count(),
        }
    }

    pub fn matching(&self, query: Bounds, descriptions: &[Description]) -> Vec<usize> {
        let mut result = Vec::new();
        if !self.nodes.is_empty() {
            self.visit(0, query, descriptions, &mut result);
        }
        result
    }

    fn visit(
        &self,
        at: usize,
        query: Bounds,
        descriptions: &[Description],
        result: &mut Vec<usize>,
    ) {
        let node = &self.nodes[at];
        if !query.overlaps(&node.outer) {
            return;
        }
        if query.overlaps(&node.inner) {
            result.extend_from_slice(&self.indices[node.range.clone()]);
            return;
        }
        match node.children {
            Some(children) => children
                .iter()
                .for_each(|&i| self.visit(i, query, descriptions, result)),
            None => result.extend(
                self.indices[node.range.clone()]
                    .iter()
                    .copied()
                    .filter(|&i| query.overlaps(&descriptions[i].uncertainty())),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joint_range_lookup_and_counts_agree_with_exhaustive_intersections() {
        const ITEMS: usize = 257;
        let descriptions = (0..ITEMS)
            .map(|i| Description {
                values: std::array::from_fn(|axis| ((i * (axis + 1)) % 17) as f64 / 8. - 1.),
                error: (i % 5) as f64 / 1024.,
                unresolved_bend: i % 13 == 0,
            })
            .collect::<Vec<_>>();
        let index = Index::new((0..ITEMS).collect(), &descriptions);
        for slack in [0., 1. / 64., 100.] {
            let options = MatchOptions {
                candidate_tolerance: slack,
                dimension_tolerance: slack,
                ..MatchOptions::default()
            };
            for query in descriptions.iter().step_by(7) {
                let bounds = query.query(options);
                let raw = descriptions
                    .iter()
                    .enumerate()
                    .filter_map(|(i, d)| bounds.overlaps(&d.uncertainty()).then_some(i))
                    .collect::<Vec<_>>();
                let mut actual = index.matching(bounds, &descriptions);
                actual.sort_unstable();
                assert_eq!(actual, raw);
                assert_eq!(index.count(bounds, &descriptions), raw.len());
                let expected = descriptions
                    .iter()
                    .enumerate()
                    .filter_map(|(i, d)| query.matches(d, options).then_some(i))
                    .collect::<Vec<_>>();
                actual.retain(|&i| query.matches(&descriptions[i], options));
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    fn duplicate_descriptors_count_as_a_group_with_different_uncertainties() {
        const ITEMS: usize = 10_000;
        let descriptions = (0..ITEMS)
            .map(|i| Description {
                values: [0.; DIMENSIONS],
                error: i as f64 / 1024.,
                unresolved_bend: false,
            })
            .collect::<Vec<_>>();
        let query = Description {
            values: [0.; DIMENSIONS],
            error: 0.,
            unresolved_bend: false,
        }
        .query(MatchOptions::default());
        let index = Index::new((0..ITEMS).collect(), &descriptions);
        assert_eq!(index.count(query, &descriptions), ITEMS);
    }
}
