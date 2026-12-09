/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_core::part::BASE_TOLERANCE;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::segment_distance;

use super::MatchOptions;
use super::MatchWork;
use super::prepare::Family;
use super::prepare::Prepared;
use super::prepare::PreparedEdge;
use super::prepare::rounding;
use crate::boolean::Own;
use crate::boolean::Tolerances;

pub(super) struct EdgeIndex<'a, 'part> {
    target: &'a Prepared<'part>,
    bounds: Bvh<Vector3>,
    anchors: Vec<(usize, Point3)>,
    anchor_bounds: Bvh<Vector3>,
    known: bool,
}

impl<'a, 'part> EdgeIndex<'a, 'part> {
    pub fn new(target: &'a Prepared<'part>, options: MatchOptions) -> Self {
        let tolerances = Tolerances::new(options.position_slack.max(BASE_TOLERANCE));
        let boxes = target
            .edges
            .iter()
            .map(|e| {
                bounds(e).map(|b| {
                    b.grown(
                        tolerances.reach(Own::of(e.uncertainty))
                            + rounding(&e.points)
                            + rounding(&[b.min, b.max]),
                    )
                })
            })
            .collect::<Vec<_>>();
        let known = boxes.iter().all(Option::is_some) && target.edges.len() == target.report.edges;
        let bounds = Bvh::new(
            &boxes
                .into_iter()
                .map(|b| {
                    b.unwrap_or(Aabb {
                        min: Vector3::splat(f64::NEG_INFINITY),
                        max: Vector3::splat(f64::INFINITY),
                    })
                })
                .collect::<Vec<_>>(),
        );
        let anchors = target
            .edges
            .iter()
            .enumerate()
            .flat_map(|(i, e)| {
                if let Some(c) = e.conic.as_ref().filter(|_| e.full(options)) {
                    vec![(i, c.centre)]
                } else {
                    vec![(i, e.points[0]), (i, e.points[2])]
                }
            })
            .collect::<Vec<_>>();
        let anchor_bounds = Bvh::new(
            &anchors
                .iter()
                .map(|&(i, p)| {
                    Aabb { min: p, max: p }.grown(
                        options.position_slack
                            + target.edges[i].uncertainty
                            + rounding(&target.edges[i].points),
                    )
                })
                .collect::<Vec<_>>(),
        );
        Self {
            target,
            bounds,
            anchors,
            anchor_bounds,
            known,
        }
    }

    pub fn identity_pairs<'s>(
        &'s self,
        source: &'s Prepared<'_>,
        options: MatchOptions,
    ) -> impl Iterator<Item = [usize; 2]> + 's {
        source.edges.iter().enumerate().flat_map(move |(i, a)| {
            let point = a
                .conic
                .as_ref()
                .filter(|_| a.full(options))
                .map_or(a.points[0], |c| c.centre);
            let slack = a.uncertainty + rounding(&a.points);
            let mut targets = Vec::new();
            self.anchor_bounds.visit(
                |b| b.distance_squared(&point) <= slack * slack,
                |entry| targets.push(self.anchors[entry].0),
            );
            targets.sort_by_key(|&j| self.target.edges[j].key);
            targets.dedup();
            targets.into_iter().map(move |j| [i, j])
        })
    }

    /// True only when the transform cannot give every source edge a whole-edge counterpart.
    pub fn cannot_match_all(
        &self,
        source: &Prepared<'_>,
        transform: Rigid<Isometry3>,
        options: MatchOptions,
        work: &mut MatchWork,
    ) -> bool {
        if !self.known || work.screen_limited {
            return false;
        }
        let tolerances = Tolerances::new(options.position_slack.max(BASE_TOLERANCE));
        for a in &source.edges {
            let points = a.points.map(|p| transform * p);
            if !points.iter().all(|p| p.is_finite()) {
                return false;
            }
            let reach = tolerances.reach(Own::of(a.uncertainty)) + rounding(&points);
            let found = self.bounds.find(
                |b| b.distance_squared(&points[0]) <= reach * reach,
                |j| {
                    if work.screen_checks == options.max_screen_checks {
                        work.screen_limited = true;
                        return true;
                    }
                    work.screen_checks += 1;
                    let b = &self.target.edges[j];
                    let own = b.points.map(|p| transform.inverse_transform_point(p));
                    let slack = tolerances.reach(Own::of(a.uncertainty.max(b.uncertainty)))
                        + rounding(&points)
                        + rounding(&b.points)
                        + rounding(&own)
                        + rounding(&a.points);
                    contains(b, points, slack) && contains(a, own, slack)
                },
            );
            if work.screen_limited {
                return false;
            }
            if found.is_none() {
                return true;
            }
        }
        false
    }
}

fn bounds(edge: &PreparedEdge) -> Option<Aabb<Vector3>> {
    if edge.family == Some(Family::Line) {
        return Some(Aabb::around([edge.points[0], edge.points[2]].into_iter()));
    }
    let c = edge.conic.as_ref()?;
    let x = c.x * c.radii[0];
    let y = c.normal.cross(c.x) * c.radii[1];
    let extent = Vector3::from_array(std::array::from_fn(|i| real::hypot(x[i], y[i])));
    Some(Aabb {
        min: c.centre - extent,
        max: c.centre + extent,
    })
}

fn contains(edge: &PreparedEdge, points: [Point3; 3], reach: f64) -> bool {
    if edge.family == Some(Family::Line) {
        return !points
            .iter()
            .any(|&p| segment_distance(&[edge.points[0], edge.points[2]], p) > reach);
    }
    if let Some(c) = &edge.conic
        && c.radii[0] == c.radii[1]
    {
        return !points.iter().any(|&p| {
            let d = p - c.centre;
            let z = d.dot(c.normal);
            real::hypot((d - c.normal * z).length() - c.radii[0], z) > reach
        });
    }
    bounds(edge).is_none_or(|b| {
        let reach = reach + rounding(&[b.min, b.max]);
        !points.iter().any(|p| b.distance_squared(p) > reach * reach)
    })
}
