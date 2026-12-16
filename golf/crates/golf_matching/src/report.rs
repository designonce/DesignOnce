/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::part::PartView;
use golf_ops::Alignment;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use serde::Serialize;

use crate::CandidateRoute;
use crate::Constraints;
use crate::Correction;
use crate::EntityKind;
use crate::EntityRef;
use crate::Evidence;
use crate::GeometryReport;
use crate::GeometryWork;
use crate::Manifest;
use crate::MissingEvidence;
use crate::NameMatch;
use crate::PairGeometry;
use crate::Relationship;
use crate::Score;
use crate::ScoreError;
use crate::Snapshot;

pub const REPORT_VERSION: u32 = 2;

fn pair_limits(work: golf_ops::MatchWork) -> BTreeSet<&'static str> {
    [
        (
            work.pairs_limited,
            "configuration.pair.max_pairs (--pair-options)",
        ),
        (
            work.proposals_limited,
            "configuration.pair.max_proposals (--pair-options)",
        ),
        (
            work.votes_limited,
            "configuration.pair.max_vote_checks (--pair-options)",
        ),
        (
            work.identity_limited,
            "configuration.pair.max_identity_checks (--pair-options)",
        ),
        (
            work.frames_limited,
            "configuration.pair.max_frame_checks (--pair-options)",
        ),
        (
            work.witnesses_limited,
            "configuration.pair.max_witness_checks (--pair-options)",
        ),
        (
            work.verification_limited,
            "configuration.pair.max_verifications (--pair-options)",
        ),
    ]
    .into_iter()
    .filter_map(|(limited, name)| limited.then_some(name))
    .collect()
}
/// Minimum whole-edge and face overlap on each applicable operand for geometry admission.
const GEOMETRY_FLOOR: f64 = 0.2;
/// Minimum common-frame envelope similarity for version-stripped name admission.
const EXTENT_FLOOR: f64 = 0.8;
/// Provisional score difference that requests review of the next viable candidate.
const CLOSE_GAP: f64 = 0.05;
/// Default retained candidate detail records per report.
const DETAIL_LIMIT: usize = 10_000;
/// Default alternatives retained per definition, also subject to the report detail limit.
const ALTERNATIVE_LIMIT: usize = 4;
/// The number of Cartesian axes used in extent similarity.
const AXES: f64 = 3.;
/// Default relationship diagnostics per outcome.
const GROUP_DIAGNOSTIC_LIMIT: usize = 1_000;
/// Default parent-entity details retained across one relationship's members.
const PARENT_DETAIL_LIMIT: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ReportOptions {
    pub max_candidate_details: usize,
    pub max_alternatives: usize,
    pub max_group_diagnostics: usize,
    pub max_parent_entity_details: usize,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            max_candidate_details: DETAIL_LIMIT,
            max_alternatives: ALTERNATIVE_LIMIT,
            max_group_diagnostics: GROUP_DIAGNOSTIC_LIMIT,
            max_parent_entity_details: PARENT_DETAIL_LIMIT,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RigidTransform {
    pub translation: [f64; 3],
    /// Quaternion components in x, y, z, w order.
    pub rotation: [f64; 4],
}

impl From<Rigid<Isometry3>> for RigidTransform {
    fn from(transform: Rigid<Isometry3>) -> Self {
        (*transform.raw()).into()
    }
}

impl From<Isometry3> for RigidTransform {
    fn from(transform: Isometry3) -> Self {
        Self {
            translation: transform.translation.to_array(),
            rotation: transform.rotation.to_array(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub vertices: [usize; 2],
    pub whole_edges: [usize; 2],
    pub partial_edges: usize,
    pub faces: [usize; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometryChange {
    Unchanged,
    Modified,
    Ambiguous,
    Incomplete,
    Unavailable,
    NotCompared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewReason {
    CloseAlternative,
    CompetingDefinitionClaims,
    NameGeometryConflict,
    WeakGeometry,
    GeometryUnavailable,
    GeometryIncomplete,
    GeometryAmbiguous,
    NotCompared,
    TruncatedSearch,
    ImportIncomplete,
    BranchingAncestry,
    SplitIntent,
    MergeIntent,
    PlacementUnresolved,
    SymmetricPlacement,
    OccurrenceCountChanged,
    CompetingOccurrenceClaims,
    GroupGeometryConflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Admission {
    ExactName,
    Geometry,
    FuzzyEnvelope,
    ProvisionalName,
    Clarified,
    Rejected,
}

#[derive(Clone, Debug, Serialize)]
pub struct CandidateEvidence {
    pub old: EntityRef,
    pub new: EntityRef,
    pub score: Score,
    pub context: Option<ContextRecord>,
    pub admission: Admission,
    pub routes: Vec<CandidateRoute>,
    pub geometry: GeometryChange,
    pub exact_geometry: bool,
    pub coverage: Option<[Counts; 2]>,
    pub source_to_target: Option<RigidTransform>,
    pub alignment_alternatives: usize,
    pub underconstrained: bool,
    pub reasons: BTreeSet<ReviewReason>,
    pub truncated_by: BTreeSet<&'static str>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ContextRecord {
    pub old_occurrence: EntityRef,
    pub new_occurrence: EntityRef,
    pub evidence: [Evidence; 3],
    pub world_movement: Option<RigidTransform>,
    pub limited: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Alternative {
    pub old: EntityRef,
    pub score: f64,
    pub supported_weight: f64,
    pub admission: Admission,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DefinitionStatus {
    Continued,
    New,
    Unresolved,
}

#[derive(Clone, Debug, Serialize)]
pub struct DefinitionDecision {
    pub new: EntityRef,
    pub old: Vec<EntityRef>,
    pub status: DefinitionStatus,
    pub clarified: bool,
    pub provisional: bool,
    pub original_preference: Option<EntityRef>,
    pub alternatives: Vec<Alternative>,
    pub alternatives_omitted: usize,
    pub score_gap: Option<f64>,
    pub reasons: BTreeSet<ReviewReason>,
    pub truncated_by: BTreeSet<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Absence {
    pub old: EntityRef,
    pub clarified: bool,
    pub provisional: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReviewItem {
    pub entity: EntityRef,
    pub reasons: BTreeSet<ReviewReason>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub continued: usize,
    pub occurrences_continued: usize,
    pub occurrences_new: usize,
    pub occurrences_unresolved: usize,
    pub occurrences_removed: usize,
    pub new: usize,
    pub unresolved: usize,
    pub removed: usize,
    pub clarified: usize,
    pub review: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Outcome {
    pub groups: Vec<crate::GroupDiagnostic>,
    pub group_details_omitted: usize,
    pub groups_limited: bool,
    pub summary: Summary,
    pub definitions: Vec<DefinitionDecision>,
    pub occurrences: Vec<crate::OccurrenceDecision>,
    pub removed_occurrences: Vec<Absence>,
    pub removed: Vec<Absence>,
    pub splits: Vec<Relationship>,
    pub merges: Vec<Relationship>,
    pub candidates: Vec<CandidateEvidence>,
    pub candidate_details_omitted: usize,
    pub review: Vec<ReviewItem>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub retrieval: Vec<crate::Retrieval>,
    pub geometry_groups: Vec<crate::GeometryGroup>,
    pub deferred_candidates: Vec<crate::DeferredCandidates>,
    pub deferred_candidate_details_omitted: usize,
    pub schema_version: u32,
    pub score_version: u32,
    pub matching_version: u32,
    pub snapshots: [Manifest; 2],
    pub configuration: crate::GeometryOptions,
    pub report_options: ReportOptions,
    pub definitions: [Vec<DefinitionRecord>; 2],
    pub occurrences: [Vec<OccurrenceRecord>; 2],
    pub corrections: Vec<Correction>,
    pub automatic: Outcome,
    pub effective: Outcome,
    pub work: GeometryWork,
}

#[derive(Clone, Debug, Serialize)]
pub struct DefinitionRecord {
    pub geometry_group: usize,
    pub reference: EntityRef,
    pub name: String,
    pub name_origin: crate::NameOrigin,
}

#[derive(Clone, Debug, Serialize)]
pub struct OccurrenceRecord {
    pub reference: EntityRef,
    pub definition: EntityRef,
    pub path: Vec<usize>,
    pub names: Vec<String>,
    pub placement: RigidTransform,
}

impl Snapshot {
    pub(crate) fn definition_records(&self, groups: &[usize]) -> Vec<DefinitionRecord> {
        self.definitions()
            .enumerate()
            .map(|(ordinal, part)| DefinitionRecord {
                geometry_group: groups[ordinal],
                reference: EntityRef {
                    snapshot: self.manifest().id.clone(),
                    kind: EntityKind::Definition,
                    ordinal,
                },
                name: part.name.clone(),
                name_origin: self.manifest().definition_names[ordinal],
            })
            .collect()
    }

    pub(crate) fn occurrence_records(&self) -> Vec<OccurrenceRecord> {
        self.occurrences()
            .iter()
            .enumerate()
            .filter_map(|(ordinal, occurrence)| {
                Some(OccurrenceRecord {
                    reference: self.reference(EntityKind::Occurrence, ordinal)?,
                    definition: self
                        .reference(EntityKind::Definition, self.occurrence_definition(ordinal)?)?,
                    path: occurrence.path.clone(),
                    names: self
                        .ancestry(ordinal)?
                        .iter()
                        .map(|node| node.name.to_owned())
                        .collect(),
                    placement: (*occurrence.placement.raw()).into(),
                })
            })
            .collect()
    }
}

pub(crate) fn outcome(
    old: &Snapshot,
    new: &Snapshot,
    report: &GeometryReport,
    constraints: &Constraints,
    options: ReportOptions,
    automatic: bool,
    group_remaining: &mut usize,
) -> Result<Outcome, ScoreError> {
    let visible_pairs = report
        .pairs
        .iter()
        .filter(|pair| {
            let old_ref = EntityRef {
                snapshot: old.manifest().id.clone(),
                kind: EntityKind::Definition,
                ordinal: pair.old,
            };
            let new_ref = EntityRef {
                snapshot: new.manifest().id.clone(),
                kind: EntityKind::Definition,
                ordinal: pair.new,
            };
            (!automatic
                || pair
                    .routes
                    .iter()
                    .any(|route| *route != CandidateRoute::Clarified))
                && !constraints.rejected().contains(&(pair.old, pair.new))
                && !constraints.marked_removed().contains(&old_ref)
                && !constraints.marked_new().contains(&new_ref)
        })
        .collect::<Vec<_>>();
    let mut evidence = visible_pairs
        .iter()
        .map(|pair| {
            candidate(
                old,
                new,
                pair,
                !automatic
                    && constraints
                        .definition_claims()
                        .contains(&(pair.old, pair.new)),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    evidence.sort_by(|a, b| {
        b.score
            .total()
            .total_cmp(&a.score.total())
            .then_with(|| {
                b.score
                    .supported_weight()
                    .total_cmp(&a.score.supported_weight())
            })
            .then(a.old.cmp(&b.old))
            .then(a.new.cmp(&b.new))
    });
    let mut by_new = vec![Vec::new(); new.definitions().count()];
    evidence.iter().enumerate().for_each(|(i, candidate)| {
        if candidate.admission != Admission::Rejected {
            by_new[candidate.new.ordinal].push(i);
        }
    });
    let mut assigned = BTreeMap::<usize, Vec<usize>>::new();
    let mut claimed = BTreeSet::new();
    let clarified_new = constraints
        .definition_claims()
        .iter()
        .map(|&(_, b)| b)
        .collect::<BTreeSet<_>>();
    let branch_counts = constraints.definition_claims().iter().fold(
        BTreeMap::<usize, usize>::new(),
        |mut counts, &(a, _)| {
            *counts.entry(a).or_default() += 1;
            counts
        },
    );
    let explicit_split_members = constraints
        .splits()
        .iter()
        .flat_map(|group| group.new.iter())
        .filter(|member| member.kind == EntityKind::Definition)
        .map(|member| member.ordinal)
        .collect::<BTreeSet<_>>();
    constraints.definition_claims().iter().for_each(|&(a, b)| {
        assigned.entry(b).or_default().push(a);
        claimed.insert(a);
    });
    for candidate in &evidence {
        let (a, b) = (candidate.old.ordinal, candidate.new.ordinal);
        if candidate.admission == Admission::Rejected
            || assigned.contains_key(&b)
            || claimed.contains(&a)
        {
            continue;
        }
        assigned.insert(b, vec![a]);
        claimed.insert(a);
    }
    let preferences = by_new
        .iter()
        .filter_map(|indices| indices.first().map(|&i| evidence[i].old.ordinal))
        .fold(BTreeMap::<usize, usize>::new(), |mut counts, old| {
            *counts.entry(old).or_default() += 1;
            counts
        });
    let deferred_rows = visible_pairs
        .iter()
        .filter(|pair| {
            pair.comparison.is_none()
                || pair
                    .comparison
                    .as_ref()
                    .is_some_and(|comparison| comparison.work.exhausted())
        })
        .map(|pair| pair.new)
        .collect::<BTreeSet<_>>();
    let failed_rows = visible_pairs
        .iter()
        .filter(|pair| pair.error.is_some())
        .map(|pair| pair.new)
        .collect::<BTreeSet<_>>();
    let identity_uncertain = |b| {
        !clarified_new.contains(&b)
            && !constraints.marked_new().contains(&EntityRef {
                snapshot: new.manifest().id.clone(),
                kind: EntityKind::Definition,
                ordinal: b,
            })
    };
    let unavailable_old = report.unavailable[0]
        .iter()
        .copied()
        .filter(|&a| {
            !constraints.marked_removed().contains(&EntityRef {
                snapshot: old.manifest().id.clone(),
                kind: EntityKind::Definition,
                ordinal: a,
            })
        })
        .collect::<BTreeSet<_>>();
    let (rejected_missing_by_new, rejected_missing_by_old) = constraints
        .rejected()
        .iter()
        .filter(|(a, _)| unavailable_old.contains(a))
        .fold(
            (
                BTreeMap::<usize, usize>::new(),
                BTreeMap::<usize, usize>::new(),
            ),
            |mut counts, &(a, b)| {
                *counts.0.entry(b).or_default() += 1;
                if identity_uncertain(b) {
                    *counts.1.entry(a).or_default() += 1;
                }
                counts
            },
        );
    let uncertain_search = deferred_rows.iter().any(|&b| identity_uncertain(b))
        || report
            .retrieval
            .iter()
            .any(|row| row.limited && identity_uncertain(row.new));
    let selected_pairs = assigned
        .iter()
        .flat_map(|(&b, olds)| olds.iter().map(move |&a| (a, b)))
        .collect::<BTreeSet<_>>();
    let alternative_budget = options
        .max_candidate_details
        .saturating_sub(selected_pairs.len());
    let mut detail_remaining = alternative_budget;
    let mut definitions = Vec::new();
    for (b, indices) in by_new.iter().enumerate() {
        let new_ref = EntityRef {
            snapshot: new.manifest().id.clone(),
            kind: EntityKind::Definition,
            ordinal: b,
        };
        let olds = assigned.get(&b).cloned().unwrap_or_default();
        let original = indices.first().map(|&i| &evidence[i]);
        let original_preference = original.map(|c| c.old.clone());
        let chosen = indices
            .iter()
            .map(|&i| &evidence[i])
            .filter(|candidate| olds.contains(&candidate.old.ordinal))
            .collect::<Vec<_>>();
        let clarified = clarified_new.contains(&b) || constraints.marked_new().contains(&new_ref);
        let mut reasons = chosen
            .iter()
            .flat_map(|c| c.reasons.iter().copied())
            .collect::<BTreeSet<_>>();
        let mut truncated_by = visible_pairs
            .iter()
            .filter(|pair| pair.new == b)
            .flat_map(|pair| {
                let mut limits = pair
                    .comparison
                    .as_ref()
                    .map_or_else(BTreeSet::new, |c| pair_limits(c.work));
                if pair.context_limited {
                    limits.insert("configuration.max_context_checks (--max-context-checks)");
                }
                limits
            })
            .collect::<BTreeSet<_>>();
        let competing = original.is_some_and(|c| {
            preferences.get(&c.old.ordinal).copied().unwrap_or_default() > 1
                || (!olds.is_empty() && !olds.contains(&c.old.ordinal))
        });
        if competing && !clarified {
            reasons.insert(ReviewReason::CompetingDefinitionClaims);
        }
        let score_gap = match (original, indices.get(1)) {
            (Some(first), Some(&second)) => {
                Some(first.score.total() - evidence[second].score.total())
            }
            _ => None,
        };
        if !clarified && score_gap.is_some_and(|gap| gap <= CLOSE_GAP) {
            reasons.insert(ReviewReason::CloseAlternative);
        }
        let geometry_unavailable = report.unavailable[1].contains(&b)
            || unavailable_old.len() > rejected_missing_by_new.get(&b).copied().unwrap_or_default()
            || failed_rows.contains(&b);
        if geometry_unavailable && chosen.is_empty() {
            reasons.insert(ReviewReason::GeometryUnavailable);
        }
        let not_compared = visible_pairs
            .iter()
            .any(|pair| pair.new == b && pair.comparison.is_none() && pair.error.is_none());
        let row_limited = report.retrieval.get(b).is_some_and(|r| r.limited)
            || deferred_rows.contains(&b)
            || (not_compared && (report.work.pairs_limited || report.work.classifications_limited));
        if row_limited && !clarified {
            reasons.insert(ReviewReason::TruncatedSearch);
            truncated_by.extend(report.retrieval[b].truncated_by.iter().copied());
            if not_compared && report.work.pairs_limited {
                truncated_by.insert("configuration.max_part_pairs (--max-part-pairs)");
            }
            if not_compared && report.work.classifications_limited {
                truncated_by.insert("configuration.max_classifications (--max-classifications)");
            }
        }
        if old.manifest().incomplete || new.manifest().incomplete {
            reasons.insert(ReviewReason::ImportIncomplete);
        }
        if olds
            .iter()
            .any(|old| branch_counts.get(old).copied().unwrap_or_default() > 1)
            && !explicit_split_members.contains(&b)
        {
            reasons.insert(ReviewReason::BranchingAncestry);
        }
        let missing_parent = chosen.len() < olds.len();
        if missing_parent {
            reasons.insert(ReviewReason::NotCompared);
        }
        let status = if !olds.is_empty() {
            DefinitionStatus::Continued
        } else if !indices.is_empty() || row_limited || geometry_unavailable {
            DefinitionStatus::Unresolved
        } else {
            DefinitionStatus::New
        };
        let marked_new = constraints.marked_new().contains(&new_ref);
        let status = if marked_new {
            DefinitionStatus::New
        } else {
            status
        };
        if status == DefinitionStatus::Unresolved && reasons.is_empty() {
            reasons.insert(if indices.is_empty() {
                ReviewReason::NotCompared
            } else {
                ReviewReason::CompetingDefinitionClaims
            });
        }
        let alternatives = indices
            .iter()
            .map(|&i| &evidence[i])
            .filter(|candidate| !olds.contains(&candidate.old.ordinal))
            .take(options.max_alternatives.min(detail_remaining))
            .map(|candidate| Alternative {
                old: candidate.old.clone(),
                score: candidate.score.total(),
                supported_weight: candidate.score.supported_weight(),
                admission: candidate.admission,
            })
            .collect::<Vec<_>>();
        detail_remaining -= alternatives.len();
        let alternative_count = indices
            .iter()
            .filter(|&&i| !olds.contains(&evidence[i].old.ordinal))
            .count();
        let provisional = !marked_new
            && (status == DefinitionStatus::Unresolved
                || missing_parent
                || (row_limited && !clarified)
                || old.manifest().incomplete
                || new.manifest().incomplete
                || chosen.iter().any(|c| {
                    matches!(
                        c.geometry,
                        GeometryChange::Incomplete
                            | GeometryChange::Ambiguous
                            | GeometryChange::Unavailable
                            | GeometryChange::NotCompared
                    )
                }));
        definitions.push(DefinitionDecision {
            new: new_ref,
            old: olds
                .into_iter()
                .map(|ordinal| EntityRef {
                    snapshot: old.manifest().id.clone(),
                    kind: EntityKind::Definition,
                    ordinal,
                })
                .collect(),
            status,
            clarified,
            provisional,
            original_preference,
            alternatives_omitted: alternative_count - alternatives.len(),
            alternatives,
            score_gap,
            reasons,
            truncated_by,
        });
    }
    let groups = crate::groups::analyze(
        [old, new],
        report,
        constraints,
        &evidence,
        [
            options.max_group_diagnostics,
            options.max_parent_entity_details,
        ],
        group_remaining,
    );
    for group in &groups.diagnostics {
        let reason = group.review_reason();
        for member in &group.relationship.new {
            if member.kind != EntityKind::Definition {
                continue;
            }
            if let Some(row) = definitions.get_mut(member.ordinal) {
                if let Some(reason) = reason {
                    row.reasons.insert(reason);
                }
                if !group.clarified && !row.clarified {
                    row.provisional = true;
                    if row.status == DefinitionStatus::New {
                        row.status = DefinitionStatus::Unresolved;
                    }
                }
                if group.limited {
                    row.reasons.insert(ReviewReason::TruncatedSearch);
                    row.truncated_by
                        .insert("configuration.max_group_checks (--max-group-checks)");
                }
            }
        }
    }
    let uncertain_new_count = definitions.iter().filter(|d| !d.clarified).count();
    let has_uncertain = unavailable_old.iter().any(|a| {
        !claimed.contains(a)
            && rejected_missing_by_old.get(a).copied().unwrap_or_default() < uncertain_new_count
    }) || definitions
        .iter()
        .any(|d| !d.clarified && (d.provisional || !d.reasons.is_empty()));
    let removed = old
        .definitions()
        .enumerate()
        .filter(|(a, _)| !claimed.contains(a))
        .map(|(ordinal, _)| {
            let reference = EntityRef {
                snapshot: old.manifest().id.clone(),
                kind: EntityKind::Definition,
                ordinal,
            };
            let clarified = constraints.marked_removed().contains(&reference);
            Absence {
                old: reference,
                clarified,
                provisional: !clarified
                    && (has_uncertain
                        || uncertain_search
                        || old.manifest().incomplete
                        || new.manifest().incomplete),
            }
        })
        .collect::<Vec<_>>();
    let review = definitions
        .iter()
        .filter(|d| !d.reasons.is_empty())
        .map(|d| ReviewItem {
            entity: d.new.clone(),
            reasons: d.reasons.clone(),
        })
        .collect::<Vec<_>>();
    let summary = Summary {
        occurrences_continued: 0,
        occurrences_new: 0,
        occurrences_unresolved: 0,
        occurrences_removed: 0,
        continued: definitions
            .iter()
            .filter(|d| d.status == DefinitionStatus::Continued)
            .count(),
        new: definitions
            .iter()
            .filter(|d| d.status == DefinitionStatus::New)
            .count(),
        unresolved: definitions
            .iter()
            .filter(|d| d.status == DefinitionStatus::Unresolved)
            .count(),
        clarified: definitions.iter().filter(|d| d.clarified).count(),
        removed: removed.len(),
        review: review.len(),
    };
    let candidate_budget = options.max_candidate_details - (alternative_budget - detail_remaining);
    evidence.sort_by_key(|candidate| {
        !selected_pairs.contains(&(candidate.old.ordinal, candidate.new.ordinal))
    });
    let candidate_details_omitted = evidence.len().saturating_sub(candidate_budget);
    evidence.truncate(candidate_budget);
    Ok(Outcome {
        groups: groups.diagnostics,
        group_details_omitted: groups.omitted,
        groups_limited: groups.limited,
        summary,
        definitions,
        occurrences: Vec::new(),
        removed_occurrences: Vec::new(),
        removed,
        splits: constraints.splits().to_vec(),
        merges: constraints.merges().to_vec(),
        candidates: evidence,
        candidate_details_omitted,
        review,
    })
}

fn candidate(
    old: &Snapshot,
    new: &Snapshot,
    pair: &PairGeometry,
    nominated: bool,
) -> Result<CandidateEvidence, ScoreError> {
    let name = match (old.definition(pair.old), new.definition(pair.new)) {
        (Some(a), Some(b)) => NameMatch::of(
            &a.name,
            old.manifest().definition_names[pair.old],
            &b.name,
            new.manifest().definition_names[pair.new],
        ),
        _ => NameMatch::Unavailable,
    };
    let alignment = pair.comparison.as_ref().and_then(|c| {
        c.alignments.get(
            pair.context
                .as_ref()
                .and_then(|context| context.alignment)
                .unwrap_or(0),
        )
    });
    let mut reasons = BTreeSet::new();
    let geometry = match alignment {
        Some(alignment) => {
            let change = if pair.exact_geometry && alignment.complete {
                GeometryChange::Unchanged
            } else {
                alignment_change(alignment)
            };
            if change == GeometryChange::Incomplete {
                reasons.insert(ReviewReason::GeometryIncomplete);
            }
            if change == GeometryChange::Ambiguous {
                reasons.insert(ReviewReason::GeometryAmbiguous);
            }
            change
        }
        None if pair.comparison.is_some() || pair.error.is_some() => {
            reasons.insert(ReviewReason::GeometryUnavailable);
            GeometryChange::Unavailable
        }
        None => {
            reasons.insert(ReviewReason::NotCompared);
            GeometryChange::NotCompared
        }
    };
    let mut truncated_by = pair
        .comparison
        .as_ref()
        .map_or_else(BTreeSet::new, |c| pair_limits(c.work));
    if !truncated_by.is_empty() {
        reasons.insert(ReviewReason::TruncatedSearch);
    }
    let missing = Evidence::Unavailable(match geometry {
        GeometryChange::NotCompared => MissingEvidence::NotCompared,
        GeometryChange::Incomplete => MissingEvidence::GeometryIncomplete,
        _ => MissingEvidence::GeometryUnavailable,
    });
    let (faces, edges) = alignment
        .filter(|a| a.complete)
        .map(|a| {
            (
                Evidence::fraction(a.coverage[0].faces.matched, a.coverage[0].faces.total),
                Evidence::fraction(a.coverage[0].edges.matched, a.coverage[0].edges.total),
            )
        })
        .unwrap_or((missing, missing));
    let context = pair.context.as_ref().map(|context| ContextRecord {
        old_occurrence: EntityRef {
            snapshot: old.manifest().id.clone(),
            kind: EntityKind::Occurrence,
            ordinal: context.occurrences[0],
        },
        new_occurrence: EntityRef {
            snapshot: new.manifest().id.clone(),
            kind: EntityKind::Occurrence,
            ordinal: context.occurrences[1],
        },
        evidence: context.evidence,
        world_movement: context.world_movement.map(Into::into),
        limited: context.limited,
    });
    let context_values = context.as_ref().map_or(
        [Evidence::Unavailable(MissingEvidence::Context); 3],
        |context| context.evidence,
    );
    let score = Score::new([
        name.evidence(),
        context_values[0],
        context_values[1],
        context_values[2],
        faces,
        edges,
    ])?;
    if pair.context_limited {
        reasons.insert(ReviewReason::TruncatedSearch);
        truncated_by.insert("configuration.max_context_checks (--max-context-checks)");
    }
    let geometry_viable = alignment.is_some_and(ordinary_geometry);
    let similarity = || {
        alignment.and_then(|alignment| {
            let source = golf_core::part::PlacedPart::in_frame(
                old.definition(pair.old)?.part.as_ref(),
                alignment.fitted_transform(),
            )
            .ok()?;
            let target = &new.definition(pair.new)?.part;
            extent_similarity(source.view(), target.view())
        })
    };
    let admission = admit(nominated, name, geometry_viable, similarity);
    if !geometry_viable {
        reasons.insert(ReviewReason::WeakGeometry);
    }
    if name == NameMatch::Exact && !geometry_viable {
        reasons.insert(ReviewReason::NameGeometryConflict);
    }
    Ok(CandidateEvidence {
        old: EntityRef {
            snapshot: old.manifest().id.clone(),
            kind: EntityKind::Definition,
            ordinal: pair.old,
        },
        new: EntityRef {
            snapshot: new.manifest().id.clone(),
            kind: EntityKind::Definition,
            ordinal: pair.new,
        },
        score,
        context,
        admission,
        routes: pair.routes.clone(),
        geometry,
        exact_geometry: pair.exact_geometry,
        coverage: alignment.map(|a| a.coverage.map(Counts::from)),
        source_to_target: alignment.map(|a| a.fitted_transform().into()),
        alignment_alternatives: pair
            .comparison
            .as_ref()
            .map_or(0, |c| c.alignments.len().saturating_sub(1)),
        underconstrained: alignment.is_some_and(|a| a.underconstrained),
        reasons,
        truncated_by,
        error: pair.error.clone(),
    })
}

fn ordinary_geometry(alignment: &Alignment) -> bool {
    alignment.complete
        && alignment.coverage.iter().all(|coverage| {
            let categories = [coverage.edges, coverage.faces];
            categories.iter().any(|c| c.matched > 0)
                && categories
                    .iter()
                    .all(|c| c.total == 0 || c.matched as f64 / c.total as f64 >= GEOMETRY_FLOOR)
        })
}

fn admit(
    nominated: bool,
    name: NameMatch,
    geometry_viable: bool,
    extent_similarity: impl FnOnce() -> Option<f64>,
) -> Admission {
    if nominated {
        Admission::Clarified
    } else if name == NameMatch::Exact {
        Admission::ExactName
    } else if geometry_viable {
        Admission::Geometry
    } else if name == NameMatch::Fuzzy {
        match extent_similarity() {
            Some(value) if value >= EXTENT_FLOOR => Admission::FuzzyEnvelope,
            Some(_) => Admission::Rejected,
            None => Admission::ProvisionalName,
        }
    } else {
        Admission::Rejected
    }
}

fn extent_similarity(source: PartView<'_>, target: PartView<'_>) -> Option<f64> {
    let (a, b) = (reliable_extent(source)?, reliable_extent(target)?);
    Some(
        a.into_iter()
            .zip(b)
            .map(|(a, b)| {
                if a == 0. && b == 0. {
                    1.
                } else {
                    a.min(b) / a.max(b)
                }
            })
            .sum::<f64>()
            / AXES,
    )
}

fn reliable_extent(part: PartView<'_>) -> Option<[f64; 3]> {
    let bounds = part.faces().try_fold(None, |all, (key, _)| {
        let bounds = part.face(key).ok()?.tight_bounds().ok()?.raw();
        Some(Some(match all {
            None => bounds,
            Some(all) => bounds.union(&all),
        }))
    })??;
    let extent = bounds.max - bounds.min;
    extent.is_finite().then(|| extent.to_array())
}

impl From<golf_ops::Coverage> for Counts {
    fn from(c: golf_ops::Coverage) -> Self {
        Self {
            vertices: [c.vertices.matched, c.vertices.total],
            whole_edges: [c.edges.matched, c.edges.total],
            partial_edges: c.partial_edges,
            faces: [c.faces.matched, c.faces.total],
        }
    }
}

pub(crate) fn alignment_change(alignment: &Alignment) -> GeometryChange {
    if !alignment.complete {
        return GeometryChange::Incomplete;
    }
    if alignment.same_bodies == Some(false) {
        return GeometryChange::Modified;
    }
    let full = alignment
        .coverage
        .iter()
        .all(|c| c.vertices.all() && c.edges.all() && c.faces.all())
        && alignment
            .coverage
            .iter()
            .any(|c| c.edges.matched > 0 || c.faces.matched > 0);
    if full
        && alignment
            .faces
            .iter()
            .all(|face| face.change == golf_ops::FaceChange::Identical)
    {
        if alignment.same_bodies.is_some() {
            GeometryChange::Unchanged
        } else {
            GeometryChange::Ambiguous
        }
    } else if full
        && alignment
            .faces
            .iter()
            .any(|face| face.change == golf_ops::FaceChange::Regrouped)
        && alignment.faces.iter().all(|face| {
            matches!(
                face.change,
                golf_ops::FaceChange::Identical | golf_ops::FaceChange::Regrouped
            )
        })
    {
        GeometryChange::Ambiguous
    } else {
        GeometryChange::Modified
    }
}

#[cfg(test)]
mod envelope_tests {
    use super::*;

    #[test]
    fn weak_geometry_uses_both_placed_boxes_for_fuzzy_admission() -> Result<(), golf_ops::OpError> {
        let mut pair = golf_ops::cuboid(2., 2., 2.)?.0;
        let mut other = pair.fork()?.0;
        other.edit(|op| op.move_by(&Isometry3::translation(20., 0., 0.)))?;
        golf_ops::boolean(&mut pair, &other, golf_ops::BooleanOp::Fuse)?;
        let mut baked = pair.fork()?.0;
        baked.edit(|op| op.express_in_frame(golf_core::geometry::BodyPlacement::identity()))?;
        let source = golf_core::part::PlacedPart::in_frame(&baked, Rigid::IDENTITY)?;
        for target in [&baked, &pair] {
            let similarity = extent_similarity(source.view(), target.view());
            assert_eq!(
                admit(false, NameMatch::Fuzzy, false, || similarity),
                Admission::FuzzyEnvelope
            );
        }
        Ok(())
    }
}
