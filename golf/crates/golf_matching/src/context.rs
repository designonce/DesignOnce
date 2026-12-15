/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use serde::Serialize;

use crate::Evidence;
use crate::MissingEvidence;
use crate::NameOrigin;
use crate::PairGeometry;
use crate::Snapshot;
use crate::point_index::PointIndex;
use crate::scoring::CONTEXT_WEIGHTS;

/// Default distance tolerance for reported placement equality, in millimetres.
const POSITION_TOLERANCE: f64 = 1e-3;
/// Default rotation tolerance for reported placement equality, in radians.
const ROTATION_TOLERANCE: f64 = 1e-4;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PoseTolerance {
    pub position: f64,
    pub angle: f64,
}

impl Default for PoseTolerance {
    fn default() -> Self {
        Self {
            position: POSITION_TOLERANCE,
            angle: ROTATION_TOLERANCE,
        }
    }
}

impl PoseTolerance {
    pub(crate) fn validate(self) -> Result<(), golf_ops::OpError> {
        if !self.position.is_finite()
            || self.position <= 0.
            || !self.angle.is_finite()
            || self.angle <= 0.
            || self.angle > core::f64::consts::PI
        {
            return Err(golf_ops::OpError::Invalid(
                "pose tolerances must be finite and positive, with angle at most pi",
            ));
        }
        Ok(())
    }

    pub(crate) fn same_delta(self, delta: Rigid<Isometry3>) -> bool {
        delta.translation().length() <= self.position
            && golf_spaces::rotation_distance(delta.rotation(), golf_spaces::Rotation3::IDENTITY)
                <= self.angle
    }

    pub(crate) fn distance(self, a: Rigid<Isometry3>, b: Rigid<Isometry3>) -> f64 {
        (a.translation().distance(b.translation()) / self.position)
            .max(golf_spaces::rotation_distance(a.rotation(), b.rotation()) / self.angle)
    }
}

#[derive(Clone, Debug)]
pub struct PairContext {
    pub alignment: Option<usize>,
    pub occurrences: [usize; 2],
    pub evidence: [Evidence; 3],
    pub world_movement: Option<Rigid<Isometry3>>,
    pub limited: bool,
}

impl PairContext {
    fn total(&self) -> f64 {
        self.evidence
            .iter()
            .zip(CONTEXT_WEIGHTS)
            .map(|(evidence, weight)| match evidence {
                Evidence::Available(value) => value * weight,
                _ => 0.,
            })
            .sum()
    }
}

pub(crate) struct OccurrenceIndex {
    pub by_definition: Vec<OccurrenceGroup>,
}

pub(crate) struct OccurrenceGroup {
    pub ordinals: Vec<usize>,
    pub positions: PointIndex,
    names: BTreeMap<Vec<String>, PointIndex>,
}

impl OccurrenceIndex {
    pub fn new(snapshot: &Snapshot) -> Self {
        let mut ordinals = vec![Vec::new(); snapshot.definitions().count()];
        snapshot
            .occurrences()
            .iter()
            .enumerate()
            .for_each(|(i, _)| {
                if let Some(definition) = snapshot.occurrence_definition(i) {
                    ordinals[definition].push(i);
                }
            });
        let by_definition = ordinals
            .into_iter()
            .map(|ordinals| {
                let point = |&i: &usize| (i, snapshot.occurrences()[i].placement.raw().translation);
                let positions = PointIndex::new(ordinals.iter().map(point).collect());
                let mut names = BTreeMap::<Vec<String>, Vec<usize>>::new();
                ordinals.iter().for_each(|&i| {
                    let signature = snapshot.ancestor_signature(i);
                    (1..=signature.len()).for_each(|length| {
                        names
                            .entry(signature[..length].to_vec())
                            .or_default()
                            .push(i);
                    });
                });
                let names = names
                    .into_iter()
                    .map(|(name, indices)| {
                        (name, PointIndex::new(indices.iter().map(point).collect()))
                    })
                    .collect();
                OccurrenceGroup {
                    ordinals,
                    positions,
                    names,
                }
            })
            .collect();
        Self { by_definition }
    }

    pub fn select(
        &self,
        old: &Snapshot,
        new: &Snapshot,
        pair: &PairGeometry,
        poses: PoseTolerance,
        remaining: &mut usize,
    ) -> Option<PairContext> {
        if *remaining == 0 {
            return None;
        }
        let group = self.by_definition.get(pair.old)?;
        let new_occurrences = new.definition_occurrences(pair.new);
        let mut tied = pair
            .tied_alignments()
            .into_iter()
            .map(|(i, a)| (Some(i), Some(a.fitted_transform())))
            .collect::<Vec<_>>();
        if tied.is_empty() {
            tied.push((None, None));
        }
        let [old_depth, old_names] = old.context_bounds(pair.old);
        let [new_depth, new_names] = new.context_bounds(pair.new);
        let ratio = |count: usize| count as f64 / (count + 1) as f64;
        let maximum = [
            if tied[0].1.is_some() { 1. } else { 0. },
            ratio(old_names.min(new_names)),
            ratio(old_depth.min(new_depth)),
        ]
        .iter()
        .zip(CONTEXT_WEIGHTS)
        .map(|(value, weight)| value * weight)
        .sum::<f64>();
        let first_alignment = tied[0].0;
        let first_occurrences = [
            group.ordinals.first().copied(),
            new_occurrences.first().copied(),
        ];
        let mut selected: Option<PairContext> = None;
        let mut limited = false;
        let possible = group
            .ordinals
            .len()
            .saturating_mul(new_occurrences.len())
            .saturating_mul(tied.len());
        let mut examined = 0;
        for (alignment, transform) in tied {
            for &b in new_occurrences {
                if *remaining == 0 {
                    limited = true;
                    break;
                }
                let new_pose = new.occurrences()[b].placement.rigid();
                let Ok(query_pose) =
                    transform.map_or(Ok(new_pose), |transform| new_pose.compose(transform))
                else {
                    continue;
                };
                let unknown_rotation = alignment
                    .and_then(|i| pair.comparison.as_ref()?.alignments.get(i))
                    .is_some_and(|a| a.underconstrained);
                let distance = |a: usize| {
                    let pose = old.occurrences()[a].placement.rigid();
                    if unknown_rotation {
                        pose.translation().distance(query_pose.translation()) / poses.position
                    } else {
                        poses.distance(pose, query_pose)
                    }
                };
                let mut candidates = BTreeSet::new();
                let nearest = group.positions.nearest(
                    query_pose.translation(),
                    poses.position,
                    remaining,
                    distance,
                );
                limited |= nearest.limited;
                if let Some(a) = nearest.ordinal {
                    candidates.insert(a);
                }
                let signature = new.ancestor_signature(b);
                if let Some(index) = (1..=signature.len())
                    .rev()
                    .find_map(|length| group.names.get(&signature[..length]))
                {
                    let named = index.nearest(
                        query_pose.translation(),
                        poses.position,
                        remaining,
                        distance,
                    );
                    limited |= named.limited;
                    if let Some(a) = named.ordinal {
                        candidates.insert(a);
                    }
                }
                for a in candidates {
                    if *remaining == 0 {
                        limited = true;
                        break;
                    }
                    *remaining -= 1;
                    examined += 1;
                    let delta = transform.and_then(|_| {
                        query_pose
                            .compose(old.occurrences()[a].placement.rigid().inverse().ok()?)
                            .ok()
                    });
                    let [names, transforms] = old.context_ancestors(a, new, b, poses);
                    let candidate = PairContext {
                        alignment,
                        occurrences: [a, b],
                        evidence: [
                            delta.map_or(
                                Evidence::Unavailable(MissingEvidence::GeometryUnavailable),
                                |delta| {
                                    Evidence::Available(if poses.same_delta(delta) {
                                        1.
                                    } else {
                                        0.
                                    })
                                },
                            ),
                            names,
                            transforms,
                        ],
                        world_movement: delta,
                        limited: false,
                    };
                    let replace = selected.as_ref().is_none_or(|best| {
                        candidate.total() > best.total()
                            || (candidate.total() == best.total()
                                && (candidate.occurrences, candidate.alignment)
                                    < (best.occurrences, best.alignment))
                    });
                    if replace {
                        let complete = candidate.total() >= maximum
                            && [
                                Some(candidate.occurrences[0]),
                                Some(candidate.occurrences[1]),
                            ] == first_occurrences
                            && candidate.alignment == first_alignment;
                        selected = Some(candidate);
                        if complete {
                            return selected;
                        }
                    }
                }
            }
        }
        if let Some(selected) = &mut selected {
            selected.limited = limited || examined < possible;
        }
        selected
    }
}

impl Snapshot {
    pub(crate) fn ancestor_signature(&self, ordinal: usize) -> Vec<String> {
        let Some(nodes) = self.ancestry(ordinal) else {
            return Vec::new();
        };
        let path = &self.occurrences()[ordinal].path;
        nodes
            .iter()
            .enumerate()
            .rev()
            .skip(1)
            .take_while(|(depth, node)| {
                self.node_name_origin(&path[..*depth]) != NameOrigin::Generated
                    && !node.name.is_empty()
            })
            .map(|(_, node)| node.name.to_owned())
            .collect()
    }

    fn context_ancestors(
        &self,
        a: usize,
        target: &Snapshot,
        b: usize,
        poses: PoseTolerance,
    ) -> [Evidence; 2] {
        let (Some(old), Some(new)) = (self.ancestry(a), target.ancestry(b)) else {
            return [Evidence::Unavailable(MissingEvidence::Context); 2];
        };
        if old.len() <= 1 || new.len() <= 1 {
            return [Evidence::Unavailable(MissingEvidence::EmptyCategory); 2];
        }
        let old_path = &self.occurrences()[a].path;
        let new_path = &target.occurrences()[b].path;
        let denominator = old.len().max(new.len());
        let ancestors = old
            .iter()
            .enumerate()
            .rev()
            .skip(1)
            .zip(new.iter().enumerate().rev().skip(1))
            .collect::<Vec<_>>();
        let reliable = ancestors.first().is_some_and(|((i, a), (j, b))| {
            self.node_name_origin(&old_path[..*i]) != NameOrigin::Generated
                && target.node_name_origin(&new_path[..*j]) != NameOrigin::Generated
                && !a.name.is_empty()
                && !b.name.is_empty()
        });
        let names = if reliable {
            let run = ancestors
                .iter()
                .take_while(|((i, a), (j, b))| {
                    self.node_name_origin(&old_path[..*i]) != NameOrigin::Generated
                        && target.node_name_origin(&new_path[..*j]) != NameOrigin::Generated
                        && !a.name.is_empty()
                        && a.name == b.name
                })
                .count();
            Evidence::fraction(run, denominator)
        } else {
            Evidence::Unavailable(MissingEvidence::Name)
        };
        let transforms = ancestors
            .iter()
            .take_while(|((_, a), (_, b))| {
                a.placement
                    .rigid()
                    .inverse()
                    .and_then(|inv| b.placement.rigid().compose(inv))
                    .is_ok_and(|delta| poses.same_delta(delta))
            })
            .count();
        [names, Evidence::fraction(transforms, denominator)]
    }
}
