/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::ops::Range;

use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

/// Maximum points examined in one leaf.
const LEAF_SIZE: usize = 8;

struct Node {
    min: Point3,
    max: Point3,
    first: usize,
    live: usize,
    parent: Option<usize>,
    children: Option<[usize; 2]>,
    range: Range<usize>,
}

pub(crate) struct PointIndex {
    points: Vec<(usize, Point3)>,
    nodes: Vec<Node>,
    leaves: BTreeMap<usize, usize>,
    removed: std::collections::BTreeSet<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Nearest {
    pub ordinal: Option<usize>,
    pub distance: f64,
    pub limited: bool,
}

impl PointIndex {
    pub fn new(points: Vec<(usize, Point3)>) -> Self {
        let mut result = Self {
            points,
            nodes: Vec::new(),
            leaves: BTreeMap::new(),
            removed: Default::default(),
        };
        if !result.points.is_empty() {
            result.build(0..result.points.len(), None);
        }
        result
    }

    fn build(&mut self, range: Range<usize>, parent: Option<usize>) -> usize {
        let (min, max, first) = self.points[range.clone()].iter().fold(
            (
                Vector3::splat(f64::INFINITY),
                Vector3::splat(f64::NEG_INFINITY),
                usize::MAX,
            ),
            |(min, max, first), (ordinal, point)| {
                (min.min(*point), max.max(*point), first.min(*ordinal))
            },
        );
        let at = self.nodes.len();
        self.nodes.push(Node {
            min,
            max,
            first,
            live: range.len(),
            parent,
            children: None,
            range: range.clone(),
        });
        if range.len() <= LEAF_SIZE {
            self.points[range].iter().for_each(|(ordinal, _)| {
                self.leaves.insert(*ordinal, at);
            });
        } else {
            let axis = (max - min).max_position();
            let middle = range.len() / 2;
            self.points[range.clone()].select_nth_unstable_by(middle, |a, b| {
                a.1[axis].total_cmp(&b.1[axis]).then(a.0.cmp(&b.0))
            });
            let middle = range.start + middle;
            let children = [
                self.build(range.start..middle, Some(at)),
                self.build(middle..range.end, Some(at)),
            ];
            self.nodes[at].children = Some(children);
        }
        at
    }

    pub fn remove(&mut self, ordinal: usize) {
        let Some(&leaf) = self.leaves.get(&ordinal) else {
            return;
        };
        if !self.removed.insert(ordinal) {
            return;
        }
        self.refresh(leaf);
    }

    pub fn restore(&mut self, ordinal: usize) {
        let Some(&leaf) = self.leaves.get(&ordinal) else {
            return;
        };
        if !self.removed.remove(&ordinal) {
            return;
        }
        self.refresh(leaf);
    }

    fn refresh(&mut self, leaf: usize) {
        let live = self.points[self.nodes[leaf].range.clone()]
            .iter()
            .filter(|(i, _)| !self.removed.contains(i))
            .map(|(i, _)| *i)
            .collect::<Vec<_>>();
        self.nodes[leaf].live = live.len();
        self.nodes[leaf].first = live.into_iter().min().unwrap_or(usize::MAX);
        let mut parent = self.nodes[leaf].parent;
        while let Some(at) = parent {
            if let Some(children) = self.nodes[at].children {
                self.nodes[at].live = children.iter().map(|&i| self.nodes[i].live).sum();
                self.nodes[at].first = children
                    .iter()
                    .map(|&i| self.nodes[i].first)
                    .min()
                    .unwrap_or(usize::MAX);
            }
            parent = self.nodes[at].parent;
        }
    }

    /// `distance` must be at least the point's Euclidean distance divided by `scale`.
    pub fn nearest(
        &self,
        query: Point3,
        scale: f64,
        remaining: &mut usize,
        distance: impl Fn(usize) -> f64,
    ) -> Nearest {
        self.search(query, scale, remaining, distance, None)
    }

    pub fn nearest_better(
        &self,
        query: Point3,
        scale: f64,
        remaining: &mut usize,
        incumbent: (f64, usize),
        distance: impl Fn(usize) -> f64,
    ) -> Nearest {
        self.search(query, scale, remaining, distance, Some(incumbent))
    }

    pub fn first_live(&self) -> Option<usize> {
        self.nodes
            .first()
            .filter(|node| node.live > 0)
            .map(|node| node.first)
    }

    fn search(
        &self,
        query: Point3,
        scale: f64,
        remaining: &mut usize,
        distance: impl Fn(usize) -> f64,
        incumbent: Option<(f64, usize)>,
    ) -> Nearest {
        let mut nearest = Nearest {
            ordinal: incumbent.map(|(_, ordinal)| ordinal),
            distance: incumbent.map_or(f64::INFINITY, |(distance, _)| distance),
            limited: false,
        };
        if !query.is_finite() {
            nearest.ordinal = None;
            nearest.limited = true;
            return nearest;
        }
        if !self.nodes.is_empty() {
            self.visit(0, query, scale, remaining, &distance, &mut nearest);
        }
        if incumbent.is_some_and(|(distance, ordinal)| {
            nearest.distance == distance && nearest.ordinal == Some(ordinal)
        }) {
            nearest.ordinal = None;
        }
        nearest
    }

    fn lower_bound(&self, at: usize, query: Point3, scale: f64) -> f64 {
        let node = &self.nodes[at];
        let offset = (node.min - query).max(query - node.max).max(Vector3::ZERO);
        let distance =
            golf_spaces::real::hypot(golf_spaces::real::hypot(offset.x, offset.y), offset.z);
        let error = rounding::of(rounding::size_of([query, node.min, node.max]));
        (distance - error).max(0.) / scale
    }

    fn visit(
        &self,
        at: usize,
        query: Point3,
        scale: f64,
        remaining: &mut usize,
        distance: &impl Fn(usize) -> f64,
        nearest: &mut Nearest,
    ) {
        let node = &self.nodes[at];
        if node.live == 0 {
            return;
        }
        let lower = self.lower_bound(at, query, scale);
        if lower > nearest.distance
            || (lower == nearest.distance && nearest.ordinal.is_some_and(|i| node.first >= i))
        {
            return;
        }
        if *remaining == 0 {
            nearest.limited = true;
            return;
        }
        *remaining -= 1;
        if let Some(mut children) = node.children {
            children.sort_by(|&a, &b| {
                self.lower_bound(a, query, scale)
                    .total_cmp(&self.lower_bound(b, query, scale))
                    .then(self.nodes[a].first.cmp(&self.nodes[b].first))
            });
            children
                .iter()
                .for_each(|&child| self.visit(child, query, scale, remaining, distance, nearest));
        } else {
            for &(ordinal, _) in &self.points[node.range.clone()] {
                if self.removed.contains(&ordinal) {
                    continue;
                }
                if *remaining == 0 {
                    nearest.limited = true;
                    break;
                }
                *remaining -= 1;
                let value = distance(ordinal);
                if value.is_finite()
                    && (value < nearest.distance
                        || (value == nearest.distance
                            && nearest.ordinal.is_none_or(|old| ordinal < old)))
                {
                    nearest.ordinal = Some(ordinal);
                    nearest.distance = value;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nearby_box_at_large_coordinates_needs_a_visit_to_rule_out_a_match() {
        let query = Vector3::X * 1e9;
        let scale = 2.;
        let index = PointIndex::new(vec![(0, query + Vector3::X)]);
        let limited = |gap| {
            index
                .nearest_better(query, scale, &mut 0, ((1. - gap) / scale, 1), |_| {
                    panic!("no visits allowed")
                })
                .limited
        };
        assert!(limited(0.0005));
        assert!(!limited(0.002));
    }

    #[test]
    fn nearest_and_removal_agree_with_exhaustive_points() {
        let points = (0..97)
            .map(|i| {
                (
                    i,
                    Vector3::new((i % 11) as f64, (i / 11) as f64, (i % 7) as f64),
                )
            })
            .collect::<Vec<_>>();
        let mut index = PointIndex::new(points.clone());
        for query in [
            Vector3::ZERO,
            Vector3::new(4.5, 2., 1.),
            Vector3::splat(20.),
        ] {
            let distance = |i: usize| points[i].1.distance(query);
            let expected = points
                .iter()
                .filter(|(i, _)| !index.removed.contains(i))
                .min_by(|a, b| distance(a.0).total_cmp(&distance(b.0)).then(a.0.cmp(&b.0)))
                .map(|(i, _)| *i);
            let mut remaining = usize::MAX;
            let found = index.nearest(query, 1., &mut remaining, distance);
            assert_eq!(found.ordinal, expected);
            assert!(!found.limited);
            index.remove(found.ordinal.expect("nonempty index"));
        }
    }

    #[test]
    fn duplicate_locations_keep_stable_ownership_under_bounded_work() {
        const COPIES: usize = 4096;
        const QUERY_BUDGET: usize = 64;
        let mut index = PointIndex::new((0..COPIES).map(|i| (i, Vector3::ZERO)).collect());
        for expected in 0..3 {
            let mut remaining = QUERY_BUDGET;
            let found = index.nearest(Vector3::ZERO, 1., &mut remaining, |_| 0.);
            assert_eq!(found.ordinal, Some(expected));
            assert!(!found.limited);
            index.remove(expected);
        }
        let missing = index.nearest(Vector3::ZERO, 1., &mut 0, |_| 0.);
        assert_eq!(missing.ordinal, None);
        assert!(missing.limited);
    }

    #[test]
    fn an_incumbent_keeps_lower_ordinal_ties_and_prunes_hopeless_frames() {
        let points = [Vector3::ZERO, Vector3::new(10., 0., 0.)];
        let index = PointIndex::new(points.into_iter().enumerate().collect());
        let mut remaining = usize::MAX;
        let first = index.nearest(points[1], 1., &mut remaining, |i| {
            points[i].distance(points[1])
        });
        assert_eq!(first.ordinal, Some(1));
        assert_eq!(first.distance, 0.);
        let tied = index.nearest_better(points[0], 1., &mut remaining, (first.distance, 1), |i| {
            points[i].distance(points[0])
        });
        assert_eq!(tied.ordinal, Some(0));
        assert_eq!(tied.distance, 0.);
        let before = remaining;
        let far = Vector3::new(100., 0., 0.);
        let hopeless = index.nearest_better(far, 1., &mut remaining, (tied.distance, 0), |i| {
            points[i].distance(far)
        });
        assert_eq!(hopeless.ordinal, None);
        assert!(!hopeless.limited);
        assert_eq!(remaining, before);
    }
}
