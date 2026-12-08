/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::part::Part;
use golf_ops::Alignment;
use golf_ops::EdgeAlong;
use golf_ops::VertexMatch;
use serde::Serialize;

use crate::CandidateEvidence;
use crate::Constraints;
use crate::EntityKind;
use crate::EntityRef;
use crate::GeometryReport;
use crate::Relationship;
use crate::RigidTransform;
use crate::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupFinding {
    FragmentCandidates,
    OverlappingCopiesOrVariants,
    Inconclusive,
}

#[derive(Clone, Debug, Serialize)]
pub struct ParentInterval {
    pub edge: usize,
    /// Increasing parameters on the parent's original edge.
    pub range: [f64; 2],
}

#[derive(Clone, Debug, Serialize)]
pub struct ParentFaceGroup {
    pub parent_faces: Vec<usize>,
    pub other_faces: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ParentEntities {
    pub vertices: Vec<usize>,
    pub whole_edges: Vec<usize>,
    pub faces: Vec<usize>,
    pub partial_edges: Vec<ParentInterval>,
    pub face_groups: Vec<ParentFaceGroup>,
    pub details_omitted: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct FragmentEvidence {
    pub old: EntityRef,
    pub new: EntityRef,
    pub source_to_target: Option<RigidTransform>,
    pub complete: bool,
    pub parent_entities: ParentEntities,
    /// Verified counts and totals for the parent and the fragment, respectively.
    pub coverage: Option<[crate::Counts; 2]>,
}

#[derive(Clone, Debug, Serialize)]
pub struct GroupDiagnostic {
    pub relationship: Relationship,
    pub clarified: bool,
    pub finding: GroupFinding,
    pub fragments: Vec<FragmentEvidence>,
    pub fragments_omitted: usize,
    pub parent_totals: [usize; 3],
    /// Union of parent vertex, whole-edge and shared-face sets, in that order.
    pub union: [usize; 3],
    /// Parent entities shared by at least two fragments, in the same order.
    pub overlap: [usize; 3],
    /// Mean covered and multiply covered fractions across the parent's edge parameter ranges.
    /// These fractions measure parameter coverage, not physical length or volume.
    pub edge_parameter_coverage: [f64; 2],
    pub limited: bool,
}

impl GroupDiagnostic {
    pub(crate) fn review_reason(&self) -> Option<crate::ReviewReason> {
        if !self.clarified {
            Some(match self.finding {
                GroupFinding::OverlappingCopiesOrVariants => crate::ReviewReason::BranchingAncestry,
                _ => crate::ReviewReason::SplitIntent,
            })
        } else if self.finding == GroupFinding::OverlappingCopiesOrVariants {
            Some(crate::ReviewReason::GroupGeometryConflict)
        } else {
            None
        }
    }
}

struct Footprint {
    vertices: BTreeSet<usize>,
    whole_edges: BTreeSet<usize>,
    faces: BTreeSet<usize>,
    intervals: BTreeMap<usize, Vec<(f64, f64)>>,
    groups: Vec<ParentFaceGroup>,
}

impl Footprint {
    fn read(
        parent: &Part,
        alignment: &Alignment,
        side: usize,
        remaining: &mut usize,
    ) -> Option<Self> {
        let cost = parent
            .vertices()
            .count()
            .saturating_add(parent.edges().count())
            .saturating_add(parent.faces().count())
            .saturating_add(
                alignment
                    .faces
                    .iter()
                    .map(|g| g.faces[side].len())
                    .sum::<usize>(),
            );
        if cost > *remaining {
            *remaining = 0;
            return None;
        }
        *remaining -= cost;
        let vertices = parent
            .vertices()
            .enumerate()
            .filter_map(|(ordinal, (key, _))| {
                matches!(
                    alignment.mapping.vertex(side, key),
                    Some(VertexMatch::Vertex(_))
                )
                .then_some(ordinal)
            })
            .collect();
        let mut whole_edges = BTreeSet::new();
        let mut intervals = BTreeMap::new();
        for (ordinal, (key, edge)) in parent.edges().enumerate() {
            let Some(found) = alignment.mapping.edge(side, key) else {
                continue;
            };
            let mut ranges = Vec::new();
            for along in &found.along {
                if *remaining == 0 {
                    return None;
                }
                *remaining -= 1;
                match along {
                    EdgeAlong::Whole { .. } => {
                        whole_edges.insert(ordinal);
                        ranges.push((edge.range.0.0, edge.range.1.0));
                    }
                    EdgeAlong::Part { own, .. } => ranges.push(*own),
                }
            }
            let lo = edge.range.0.0;
            let hi = edge.range.1.0;
            ranges = ranges
                .into_iter()
                .filter_map(|(a, b)| {
                    let (a, b) = (a.max(lo), b.min(hi));
                    (a.is_finite() && b.is_finite() && b > a).then_some((a, b))
                })
                .collect();
            ranges.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            let mut merged = Vec::<(f64, f64)>::new();
            for (a, b) in ranges {
                if let Some(last) = merged.last_mut().filter(|last| a <= last.1) {
                    last.1 = last.1.max(b);
                } else {
                    merged.push((a, b));
                }
            }
            if !merged.is_empty() {
                intervals.insert(ordinal, merged);
            }
        }
        let face_ordinals = parent
            .faces()
            .enumerate()
            .map(|(i, (k, _))| (k, i))
            .collect::<BTreeMap<_, _>>();
        let groups = alignment
            .faces
            .iter()
            .filter(|group| !group.faces[1 - side].is_empty())
            .map(|group| ParentFaceGroup {
                parent_faces: group.faces[side]
                    .iter()
                    .filter_map(|key| face_ordinals.get(key).copied())
                    .collect(),
                other_faces: group.faces[1 - side].len(),
            })
            .filter(|group| !group.parent_faces.is_empty())
            .collect::<Vec<_>>();
        let faces = groups
            .iter()
            .flat_map(|group| group.parent_faces.iter().copied())
            .collect();
        Some(Self {
            vertices,
            whole_edges,
            faces,
            intervals,
            groups,
        })
    }

    fn details(&self, remaining: &mut usize) -> ParentEntities {
        let mut take = |values: &BTreeSet<usize>| {
            let result = values.iter().copied().take(*remaining).collect::<Vec<_>>();
            *remaining -= result.len();
            result
        };
        let vertices = take(&self.vertices);
        let whole_edges = take(&self.whole_edges);
        let faces = take(&self.faces);
        let partial_count = self
            .intervals
            .iter()
            .filter(|(edge, _)| !self.whole_edges.contains(edge))
            .map(|(_, ranges)| ranges.len())
            .sum::<usize>();
        let partial_edges = self
            .intervals
            .iter()
            .filter(|(edge, _)| !self.whole_edges.contains(edge))
            .flat_map(|(&edge, ranges)| {
                ranges.iter().map(move |&(a, b)| ParentInterval {
                    edge,
                    range: [a, b],
                })
            })
            .take(*remaining)
            .collect::<Vec<_>>();
        *remaining -= partial_edges.len();
        let mut face_groups = Vec::new();
        let mut group_details = 0;
        for group in &self.groups {
            let cost = group.parent_faces.len() + 1;
            if cost > *remaining {
                break;
            }
            *remaining -= cost;
            group_details += cost;
            face_groups.push(ParentFaceGroup {
                parent_faces: group.parent_faces.clone(),
                other_faces: group.other_faces,
            });
        }
        let details_omitted = self.vertices.len()
            + self.whole_edges.len()
            + self.faces.len()
            + partial_count
            + self
                .groups
                .iter()
                .map(|group| group.parent_faces.len() + 1)
                .sum::<usize>()
            - vertices.len()
            - whole_edges.len()
            - faces.len()
            - partial_edges.len()
            - group_details;
        ParentEntities {
            vertices,
            whole_edges,
            faces,
            partial_edges,
            face_groups,
            details_omitted,
        }
    }
}

pub(crate) struct GroupResults {
    pub diagnostics: Vec<GroupDiagnostic>,
    pub omitted: usize,
    pub limited: bool,
}

pub(crate) fn analyze(
    snapshots: [&Snapshot; 2],
    report: &GeometryReport,
    constraints: &Constraints,
    evidence: &[CandidateEvidence],
    limits: [usize; 2],
    remaining: &mut usize,
) -> GroupResults {
    let [old, new] = snapshots;
    let mut preferred = BTreeSet::new();
    let mut branches = BTreeMap::<usize, Vec<EntityRef>>::new();
    for candidate in evidence {
        if !matches!(
            candidate.geometry,
            crate::GeometryChange::Unchanged
                | crate::GeometryChange::Modified
                | crate::GeometryChange::Ambiguous
        ) || !candidate.coverage.is_some_and(|c| {
            c.iter()
                .all(|c| c.whole_edges[0] > 0 || c.partial_edges > 0)
        }) || !preferred.insert(candidate.new.ordinal)
        {
            continue;
        }
        branches
            .entry(candidate.old.ordinal)
            .or_default()
            .push(candidate.new.clone());
    }
    let mut requested = BTreeMap::<(Vec<EntityRef>, Vec<EntityRef>), bool>::new();
    for group in constraints.splits().iter().chain(constraints.merges()) {
        requested.insert((group.old.clone(), group.new.clone()), true);
    }
    let declared_branches = constraints.definition_claims().iter().fold(
        BTreeMap::<usize, Vec<EntityRef>>::new(),
        |mut groups, &(a, b)| {
            groups.entry(a).or_default().push(EntityRef {
                snapshot: new.manifest().id.clone(),
                kind: EntityKind::Definition,
                ordinal: b,
            });
            groups
        },
    );
    for (parent, mut children) in declared_branches {
        if children.len() < 2 {
            continue;
        }
        children.sort();
        requested
            .entry((
                vec![EntityRef {
                    snapshot: old.manifest().id.clone(),
                    kind: EntityKind::Definition,
                    ordinal: parent,
                }],
                children,
            ))
            .or_insert(false);
    }
    for (parent, mut children) in branches {
        if children.len() < 2 {
            continue;
        }
        children.sort();
        let parent = EntityRef {
            snapshot: old.manifest().id.clone(),
            kind: EntityKind::Definition,
            ordinal: parent,
        };
        requested.entry((vec![parent], children)).or_insert(false);
    }
    let pairs = report
        .pairs
        .iter()
        .map(|pair| ((pair.old, pair.new), pair))
        .collect::<BTreeMap<_, _>>();
    let mut diagnostics = Vec::new();
    let mut limited = false;
    let omitted = requested.len().saturating_sub(limits[0]);
    let mut requested = requested.into_iter().collect::<Vec<_>>();
    requested.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for ((olds, news), clarified) in requested.into_iter().take(limits[0]) {
        if *remaining == 0 {
            limited = true;
        }
        let parent_side = usize::from(olds.len() > 1);
        let parent_ref = if parent_side == 0 {
            olds.first()
        } else {
            news.first()
        };
        let parent_definition =
            parent_ref.and_then(|reference| resolve(snapshots[parent_side], reference));
        let parent = parent_definition
            .and_then(|ordinal| snapshots[parent_side].definition(ordinal))
            .map(|entry| entry.part.as_ref());
        let parent_totals = parent.map_or([0; 3], |part| {
            [
                part.vertices().count(),
                part.edges().count(),
                part.faces().count(),
            ]
        });
        let mut union_counts = [
            BTreeMap::<usize, usize>::new(),
            BTreeMap::new(),
            BTreeMap::new(),
        ];
        let mut intervals = BTreeMap::<usize, Vec<(f64, i32)>>::new();
        let mut fragments = Vec::new();
        let mut fragments_omitted = 0;
        let mut details = limits[1];
        let mut group_limited = false;
        let mut complete = true;
        let mut all_full = true;
        let plural = if parent_side == 0 { &news } else { &olds };
        for child in plural {
            if *remaining == 0 {
                group_limited = true;
                fragments_omitted += 1;
                complete = false;
                continue;
            }
            *remaining -= 1;
            let (a, b) = if parent_side == 0 {
                (olds.first(), Some(child))
            } else {
                (Some(child), news.first())
            };
            let pair = a
                .zip(b)
                .and_then(|(a, b)| resolve(old, a).zip(resolve(new, b)))
                .and_then(|ids| pairs.get(&ids));
            let alignment = pair.and_then(|pair| {
                pair.comparison.as_ref().and_then(|comparison| {
                    comparison.alignments.get(
                        pair.context
                            .as_ref()
                            .and_then(|context| context.alignment)
                            .unwrap_or(0),
                    )
                })
            });
            let footprint = parent.zip(alignment).and_then(|(parent, alignment)| {
                Footprint::read(parent, alignment, parent_side, remaining)
            });
            complete &=
                alignment.is_some_and(|alignment| alignment.complete) && footprint.is_some();
            all_full &= alignment.is_some_and(|alignment| {
                let coverage = alignment.coverage[parent_side];
                coverage.edges[0] == coverage.edges[1] && coverage.faces[0] == coverage.faces[1]
            });
            if footprint.is_none() && *remaining == 0 {
                group_limited = true;
            }
            if let Some(footprint) = &footprint {
                for (counts, entities) in union_counts.iter_mut().zip([
                    &footprint.vertices,
                    &footprint.whole_edges,
                    &footprint.faces,
                ]) {
                    entities
                        .iter()
                        .for_each(|&entity| *counts.entry(entity).or_default() += 1);
                }
                footprint.intervals.iter().for_each(|(&edge, ranges)| {
                    let events = intervals.entry(edge).or_default();
                    ranges.iter().for_each(|&(a, b)| {
                        events.push((a, 1));
                        events.push((b, -1));
                    });
                });
            }
            if fragments.len() == limits[1] {
                fragments_omitted += 1;
                continue;
            }
            if let Some((a, b)) = a.zip(b) {
                fragments.push(FragmentEvidence {
                    old: a.clone(),
                    new: b.clone(),
                    source_to_target: alignment.map(|a| a.source_to_target.into()),
                    complete: alignment.is_some_and(|a| a.complete) && footprint.is_some(),
                    parent_entities: footprint
                        .map_or_else(ParentEntities::default, |f| f.details(&mut details)),
                    coverage: alignment.map(|a| {
                        [a.coverage[parent_side], a.coverage[1 - parent_side]]
                            .map(crate::Counts::from)
                    }),
                });
            }
        }
        let union = union_counts.each_ref().map(|counts| counts.len());
        let overlap = union_counts
            .each_ref()
            .map(|counts| counts.values().filter(|&&n| n > 1).count());
        let ranges = parent
            .map(|part| {
                part.edges()
                    .map(|(_, edge)| (edge.range.0.0, edge.range.1.0))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut parameter_coverage = [0.; 2];
        for (edge, mut events) in intervals {
            events.sort_by(|a, b| a.0.total_cmp(&b.0));
            let Some(&(lo, hi)) = ranges.get(edge).filter(|(lo, hi)| hi > lo) else {
                continue;
            };
            let mut count = 0;
            let mut last = lo;
            for (position, change) in events {
                let share = (position - last) / (hi - lo);
                if count > 0 {
                    parameter_coverage[0] += share;
                }
                if count > 1 {
                    parameter_coverage[1] += share;
                }
                count += change;
                last = position;
            }
        }
        if parent_totals[1] > 0 {
            parameter_coverage
                .iter_mut()
                .for_each(|n| *n /= parent_totals[1] as f64);
        }
        let full_copies = parent_totals[1] > 0 && overlap[1] == parent_totals[1] && all_full;
        let distinct_support =
            union[0] > overlap[0] || parameter_coverage[0] > parameter_coverage[1];
        let finding = if !complete {
            GroupFinding::Inconclusive
        } else if full_copies {
            GroupFinding::OverlappingCopiesOrVariants
        } else if distinct_support {
            GroupFinding::FragmentCandidates
        } else {
            GroupFinding::Inconclusive
        };
        limited |= group_limited;
        diagnostics.push(GroupDiagnostic {
            relationship: Relationship {
                old: olds,
                new: news,
            },
            clarified,
            finding,
            fragments,
            fragments_omitted,
            parent_totals,
            union,
            overlap,
            edge_parameter_coverage: parameter_coverage,
            limited: group_limited,
        });
    }
    GroupResults {
        diagnostics,
        omitted,
        limited: limited || omitted > 0,
    }
}

fn resolve(snapshot: &Snapshot, reference: &EntityRef) -> Option<usize> {
    match reference.kind {
        EntityKind::Definition => Some(reference.ordinal),
        EntityKind::Occurrence => snapshot.occurrence_definition(reference.ordinal),
    }
}
