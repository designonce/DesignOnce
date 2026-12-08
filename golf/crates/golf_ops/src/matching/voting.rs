/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;

use super::MatchOptions;
use super::MatchWork;
use super::frames::Proposal;
use super::prepare::Prepared;
use super::prepare::rounding;

pub(super) fn angle(a: Rigid<Isometry3>, b: Rigid<Isometry3>) -> f64 {
    golf_spaces::rotation_distance(a.rotation(), b.rotation())
}

pub(super) fn canonical(transform: Rigid<Isometry3>) -> [f64; 7] {
    let mut q = transform.rotation().to_array();
    let negative = [q[3], q[0], q[1], q[2]]
        .iter()
        .find(|x| **x != 0.)
        .is_some_and(|x| *x < 0.);
    if negative {
        q.iter_mut().for_each(|x| *x = -*x);
    }
    let t = transform.translation();
    [q[0], q[1], q[2], q[3], t.x, t.y, t.z].map(|x| if x == 0. { 0. } else { x })
}

pub(super) fn transform_order(a: Rigid<Isometry3>, b: Rigid<Isometry3>) -> std::cmp::Ordering {
    angle(a, Rigid::IDENTITY)
        .total_cmp(&angle(b, Rigid::IDENTITY))
        .then(
            a.translation()
                .length_squared()
                .total_cmp(&b.translation().length_squared()),
        )
        .then_with(|| {
            canonical(a)
                .iter()
                .zip(canonical(b))
                .map(|(a, b)| a.total_cmp(&b))
                .find(|o| !o.is_eq())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

pub(super) struct Cluster {
    pub transform: Rigid<Isometry3>,
    pub proposals: Vec<Proposal>,
}

impl Cluster {
    pub fn votes(&self) -> usize {
        let pairs = self
            .proposals
            .iter()
            .map(|p| p.pair)
            .collect::<BTreeSet<_>>();
        let mut used = [BTreeSet::new(), BTreeSet::new()];
        pairs
            .into_iter()
            .filter(|pair| {
                if used[0].contains(&pair[0]) || used[1].contains(&pair[1]) {
                    return false;
                }
                used[0].insert(pair[0]);
                used[1].insert(pair[1]);
                true
            })
            .count()
    }
}

pub(super) fn near(
    a: Rigid<Isometry3>,
    b: Rigid<Isometry3>,
    origin: Point3,
    options: MatchOptions,
) -> bool {
    (a * origin).distance(b * origin) <= options.vote_distance && angle(a, b) <= options.vote_angle
}

pub(super) fn cluster(
    proposals: Vec<Proposal>,
    prepared: [&Prepared<'_>; 2],
    options: MatchOptions,
    work: &mut MatchWork,
) -> Vec<Cluster> {
    let origin = prepared[0]
        .edges
        .first()
        .map_or(Point3::ZERO, |e| e.points[0]);
    let mut clusters = Vec::<Cluster>::new();
    let mut positions = BTreeMap::<u64, Vec<usize>>::new();
    let mut unindexed = Vec::new();
    for proposal in proposals {
        let anchor = proposal.transform * origin;
        let mut nearby = if anchor.is_finite() {
            let slack = options.vote_distance + rounding(&[anchor]);
            positions
                .range(coordinate_key(anchor.x - slack)..=coordinate_key(anchor.x + slack))
                .flat_map(|(_, indices)| indices.iter().copied())
                .chain(unindexed.iter().copied())
                .collect::<Vec<_>>()
        } else {
            (0..clusters.len()).collect()
        };
        nearby.sort_unstable();
        let mut found = None;
        for i in nearby {
            let cluster = &clusters[i];
            if work.vote_checks == options.max_vote_checks {
                work.votes_limited = true;
                break;
            }
            work.vote_checks += 1;
            if near(proposal.transform, cluster.transform, origin, options) {
                found = Some(i);
                break;
            }
        }
        if work.votes_limited {
            break;
        }
        match found {
            Some(i) => clusters[i].proposals.push(proposal),
            None => {
                let i = clusters.len();
                if anchor.is_finite() {
                    positions
                        .entry(coordinate_key(anchor.x))
                        .or_default()
                        .push(i);
                } else {
                    unindexed.push(i);
                }
                clusters.push(Cluster {
                    transform: proposal.transform,
                    proposals: vec![proposal],
                });
            }
        }
    }
    clusters.sort_by(|a, b| {
        b.votes()
            .cmp(&a.votes())
            .then_with(|| transform_order(a.transform, b.transform))
    });
    // Identity is verified explicitly, even when a fitted near-identity frame has a small residual.
    if let Some(index) = clusters.iter().position(|c| c.transform == Rigid::IDENTITY) {
        let identity = clusters.remove(index);
        clusters.insert(0, identity);
    } else {
        let proposals = clusters
            .iter()
            .find(|c| near(c.transform, Rigid::IDENTITY, origin, options))
            .map_or_else(Vec::new, |c| c.proposals.clone());
        clusters.insert(
            0,
            Cluster {
                transform: Rigid::IDENTITY,
                proposals,
            },
        );
    }
    clusters
}

/// The sign bit separates negative IEEE-754 values, whose bit order is reversed.
const SIGN_BIT: u64 = 1 << 63;

fn coordinate_key(value: f64) -> u64 {
    let bits = if value == 0. { 0 } else { value.to_bits() };
    if bits & SIGN_BIT == 0 {
        bits | SIGN_BIT
    } else {
        !bits
    }
}
