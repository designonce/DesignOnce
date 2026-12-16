/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use golf_ops::MatchOptions;
use golf_ops::PartComparison;
use golf_ops::PartMatcher;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use serde::Serialize;

use crate::ConstraintError;
use crate::Constraints;
use crate::Corrections;
use crate::Snapshot;

pub(crate) fn pose_key(transform: Rigid<Isometry3>) -> [u64; 7] {
    let mut q = transform.rotation().to_array();
    if [q[3], q[0], q[1], q[2]]
        .iter()
        .find(|&&value| value != 0.)
        .is_some_and(|value| *value < 0.)
    {
        q.iter_mut().for_each(|value| *value = -*value);
    }
    let t = transform.translation();
    [q[0], q[1], q[2], q[3], t.x, t.y, t.z]
        .map(|value| if value == 0. { 0 } else { value.to_bits() })
}

/// Default total index-node, descriptor and posting visits across an assembly comparison.
const POSTING_LIMIT: usize = 1_000_000;
/// Default retained definition pairs across an assembly comparison.
const CANDIDATE_LIMIT: usize = 50_000;
/// Default part-pair comparisons across an assembly comparison.
const PART_PAIR_LIMIT: usize = 10_000;
/// Default full classifications across an assembly comparison.
const CLASSIFICATION_LIMIT: usize = 10_000;
/// Default indexed context visits and context evidence evaluations.
const CONTEXT_LIMIT: usize = 200_000;
/// Default total indexed occurrence visits and occurrence mapping evaluations.
const OCCURRENCE_LIMIT: usize = 200_000;
/// Default exact structural duplicate checks, independent of full classifications.
const REUSE_LIMIT: usize = 100_000;
/// Default geometry groups considered after inverse-frequency feature ranking.
const GEOMETRY_GROUP_LIMIT: usize = 8;
/// Default candidate definitions selected from one verified geometry group.
const GROUP_MEMBER_LIMIT: usize = 8;
/// Default compact deferred candidate group records.
const GROUP_DETAIL_LIMIT: usize = 10_000;
/// Default group member and parent-entity checks across both report outcomes.
const GROUP_CHECK_LIMIT: usize = 200_000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct GeometryOptions {
    /// Zero disables exhaustive reference retrieval; otherwise bounds the input pair product.
    pub exhaustive_pair_limit: usize,
    pub pair: MatchOptions,
    pub max_posting_visits: usize,
    pub max_candidates: usize,
    pub max_part_pairs: usize,
    pub max_reuse_checks: usize,
    pub max_geometry_groups: usize,
    pub max_group_members: usize,
    pub max_group_details: usize,
    pub max_group_checks: usize,
    pub max_classifications: usize,
    pub max_context_checks: usize,
    pub max_occurrence_checks: usize,
    pub pose: crate::PoseTolerance,
}

impl Default for GeometryOptions {
    fn default() -> Self {
        Self {
            exhaustive_pair_limit: 0,
            pair: MatchOptions::default(),
            max_posting_visits: POSTING_LIMIT,
            max_candidates: CANDIDATE_LIMIT,
            max_part_pairs: PART_PAIR_LIMIT,
            max_reuse_checks: REUSE_LIMIT,
            max_geometry_groups: GEOMETRY_GROUP_LIMIT,
            max_group_members: GROUP_MEMBER_LIMIT,
            max_group_details: GROUP_DETAIL_LIMIT,
            max_group_checks: GROUP_CHECK_LIMIT,
            max_classifications: CLASSIFICATION_LIMIT,
            max_context_checks: CONTEXT_LIMIT,
            max_occurrence_checks: OCCURRENCE_LIMIT,
            pose: crate::PoseTolerance::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct GeometryWork {
    pub unavailable_parts: [usize; 2],
    pub posting_visits: usize,
    pub part_pairs: usize,
    pub definition_pairs: usize,
    pub comparison_reuses: usize,
    pub reuse_checks: usize,
    pub reuse_limited: bool,
    pub geometry_groups: usize,
    pub structural_classifications: usize,
    pub classifications: usize,
    pub context_checks: usize,
    pub group_checks: usize,
    pub groups_limited: bool,
    pub occurrence_checks: usize,
    pub occurrences_limited: bool,
    pub context_limited: bool,
    pub known_frame_checks: usize,
    /// Reserved allowance after a failed comparison whose partial work is unavailable.
    pub error_classification_reservations: usize,
    pub cache_hits: usize,
    pub retrieval_limited: bool,
    pub pairs_limited: bool,
    pub classifications_limited: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateRoute {
    Clarified,
    StructuralGeometry,
    ExactName,
    NameStem,
    SharedEdge,
    Exhaustive,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Retrieval {
    pub new: usize,
    pub limited: bool,
    pub truncated_by: BTreeSet<&'static str>,
    pub geometry_unavailable: bool,
    /// Eligible and skipped geometry-group visits across exact-name and stem-name routes.
    pub name_group_counts: [usize; 2],
}

#[derive(Clone, Debug)]
pub struct PairGeometry {
    pub old: usize,
    pub new: usize,
    pub comparison: Option<PartComparison>,
    pub error: Option<String>,
    pub nominated: bool,
    pub routes: Vec<CandidateRoute>,
    pub context: Option<crate::PairContext>,
    pub context_limited: bool,
    pub exact_geometry: bool,
}

type KnownFrameKey = (usize, usize, [u64; 7]);
type KnownFrameResult = Result<golf_ops::Alignment, golf_ops::OpError>;
pub(crate) type KnownFrames = BTreeMap<KnownFrameKey, Option<golf_ops::Alignment>>;

pub struct GeometryReport {
    pub constraints: Constraints,
    pub pairs: Vec<PairGeometry>,
    pub retrieval: Vec<Retrieval>,
    pub work: GeometryWork,
    pub(crate) known: KnownFrames,
    pub(crate) unavailable: [BTreeSet<usize>; 2],
    pub deferred_candidates: Vec<crate::DeferredCandidates>,
    pub deferred_candidate_details_omitted: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum CompareError {
    #[error(
        "exhaustive pair limit {limit} is too low: requires {pairs} pairs; raise --exhaustive-pair-limit to at least {pairs}"
    )]
    ReferenceLimit { pairs: usize, limit: usize },
    #[error(transparent)]
    Score(#[from] crate::ScoreError),
    #[error(transparent)]
    Constraints(#[from] ConstraintError),
    #[error(transparent)]
    Geometry(#[from] golf_ops::OpError),
}

/// Caches geometric evidence for two immutable snapshots and fixed matching options.
/// Cached comparisons consume the same logical budgets as fresh comparisons.
pub struct AssemblyMatcher<'a> {
    old: &'a Snapshot,
    new: &'a Snapshot,
    prepared: Vec<PartMatcher<'a>>,
    reuse_maps: [Vec<Arc<golf_ops::PartReuse>>; 2],
    groups: Vec<crate::GeometryGroup>,
    reuse_checks: usize,
    reuse_limited: bool,
    definitions: [Vec<usize>; 2],
    options: GeometryOptions,
    index: Arc<crate::candidates::DefinitionIndex>,
    cache: crate::evidence::ComparisonCache,
    known_cache: BTreeMap<KnownFrameKey, KnownFrameResult>,
    reuse_error: Option<golf_ops::OpError>,
}

impl<'a> AssemblyMatcher<'a> {
    pub fn report(
        &mut self,
        corrections: &Corrections,
        options: crate::ReportOptions,
    ) -> Result<crate::Report, CompareError> {
        corrections.validate(self.old, self.new)?;
        let automatic = Corrections {
            version: crate::CORRECTION_VERSION,
            old_snapshot: self.old.manifest().id.clone(),
            new_snapshot: self.new.manifest().id.clone(),
            corrections: Vec::new(),
        };
        let automatic_constraints = automatic.validate(self.old, self.new)?;
        let mut corrected = self.geometry_impl(corrections, true)?;
        let mut group_remaining = self.options.max_group_checks;
        let mut effective = crate::report::outcome(
            self.old,
            self.new,
            &corrected,
            &corrected.constraints,
            options,
            false,
            &mut group_remaining,
        )?;
        let mut automatic = if corrected.constraints.effective().is_empty() {
            effective.clone()
        } else {
            crate::report::outcome(
                self.old,
                self.new,
                &corrected,
                &automatic_constraints,
                options,
                true,
                &mut group_remaining,
            )?
        };
        let mut known_frames = std::mem::take(&mut corrected.known);
        let mut work = std::mem::take(&mut corrected.work);
        work.group_checks = self.options.max_group_checks - group_remaining;
        work.groups_limited = effective.groups_limited || automatic.groups_limited;
        let (old, new, geometry_options) = (self.old, self.new, self.options);
        let mut verify = |definitions, transform, work: &mut GeometryWork| {
            self.known_frame(definitions, transform, work, &mut known_frames)
        };
        crate::occurrences::OccurrenceMatcher::new(
            old,
            new,
            &corrected,
            &corrected.constraints,
            geometry_options,
        )
        .assign(&mut effective, &mut work, &mut verify);
        if corrected.constraints.effective().is_empty() {
            automatic = effective.clone();
        } else {
            crate::occurrences::OccurrenceMatcher::new(
                old,
                new,
                &corrected,
                &automatic_constraints,
                geometry_options,
            )
            .assign(&mut automatic, &mut work, &mut verify);
        }
        if let Some(error) = self.reuse_error.take() {
            return Err(error.into());
        }
        corrected.work = work;
        effective
            .definitions
            .iter_mut()
            .zip(&automatic.definitions)
            .for_each(|(effective, automatic)| {
                effective.original_preference = automatic.original_preference.clone();
            });
        Ok(crate::Report {
            schema_version: crate::REPORT_VERSION,
            score_version: crate::SCORE_VERSION,
            matching_version: crate::MATCHING_VERSION,
            snapshots: [self.old.manifest().clone(), self.new.manifest().clone()],
            configuration: self.options,
            report_options: options,
            retrieval: corrected.retrieval.clone(),
            geometry_groups: self.groups.clone(),
            deferred_candidates: corrected.deferred_candidates.clone(),
            deferred_candidate_details_omitted: corrected.deferred_candidate_details_omitted,
            definitions: [
                self.old.definition_records(&self.definitions[0]),
                self.new.definition_records(&self.definitions[1]),
            ],
            occurrences: [self.old.occurrence_records(), self.new.occurrence_records()],
            corrections: corrected.constraints.effective().to_vec(),
            automatic,
            effective,
            work: corrected.work,
        })
    }

    pub fn new(
        old: &'a Snapshot,
        new: &'a Snapshot,
        options: GeometryOptions,
    ) -> Result<Self, CompareError> {
        options.pose.validate()?;
        let pairs = old
            .definitions()
            .count()
            .saturating_mul(new.definitions().count());
        if options.exhaustive_pair_limit > 0 && pairs > options.exhaustive_pair_limit {
            return Err(CompareError::ReferenceLimit {
                pairs,
                limit: options.exhaustive_pair_limit,
            });
        }
        let grouped = crate::reuse::PreparedGroups::new(old, new, options)?;
        for (side, snapshot) in [old, new].into_iter().enumerate() {
            if snapshot
                .occurrences()
                .iter()
                .enumerate()
                .any(|(ordinal, occurrence)| {
                    snapshot
                        .occurrence_definition(ordinal)
                        .is_none_or(|definition| {
                            occurrence
                                .placement
                                .rigid()
                                .compose(grouped.maps[side][definition].representative_to_member())
                                .is_err()
                        })
                })
            {
                return Err(golf_ops::OpError::Invalid(
                    "canonical occurrence placement is nonfinite or nonrigid",
                )
                .into());
            }
        }
        let prepared = grouped.prepared;
        let definitions = grouped.definitions;
        let index = Arc::new(crate::candidates::DefinitionIndex::new(
            old,
            &prepared,
            &definitions[0],
            &grouped.maps[0],
            options,
        )?);
        Ok(Self {
            old,
            new,
            prepared,
            reuse_maps: grouped.maps,
            groups: grouped.groups,
            reuse_checks: grouped.checks,
            reuse_limited: grouped.limited,
            definitions,
            options,
            index,
            cache: BTreeMap::new(),
            known_cache: BTreeMap::new(),
            reuse_error: None,
        })
    }

    fn known_frame(
        &mut self,
        definitions: [usize; 2],
        transform: Rigid<Isometry3>,
        work: &mut GeometryWork,
        seen: &mut KnownFrames,
    ) -> Option<golf_ops::Alignment> {
        let [a, b] = definitions;
        let actual_to_representative = self.reuse_maps[1][b]
            .representative_to_member()
            .inverse()
            .ok()?;
        let transform = actual_to_representative
            .compose(transform)
            .ok()?
            .compose(self.reuse_maps[0][a].representative_to_member())
            .ok()?;
        let key = (
            self.definitions[0][a],
            self.definitions[1][b],
            pose_key(transform),
        );
        if let Some(found) = seen.get(&key) {
            return found
                .as_ref()
                .and_then(|alignment| self.remap_known(a, b, alignment));
        }
        if work.classifications + work.error_classification_reservations
            == self.options.max_classifications
        {
            work.classifications_limited = true;
            return None;
        }
        work.known_frame_checks += 1;
        let result = match self.known_cache.get(&key) {
            Some(result) => {
                work.cache_hits += 1;
                result.clone()
            }
            None => {
                let result = self.prepared[key.0].classify_at(
                    &self.prepared[key.1],
                    transform,
                    self.options.pair.position_slack,
                );
                self.known_cache.insert(key, result.clone());
                result
            }
        };
        let found = match result {
            Ok(alignment) => {
                work.classifications += 1;
                Some(alignment)
            }
            Err(_) => {
                work.error_classification_reservations += 1;
                None
            }
        };
        seen.insert(key, found.clone());
        found
            .as_ref()
            .and_then(|alignment| self.remap_known(a, b, alignment))
    }

    fn remap_known(
        &mut self,
        a: usize,
        b: usize,
        alignment: &golf_ops::Alignment,
    ) -> Option<golf_ops::Alignment> {
        match self.reuse_maps[0][a].alignment(&self.reuse_maps[1][b], alignment) {
            Ok(alignment) => Some(alignment),
            Err(error) => {
                self.reuse_error = Some(error);
                None
            }
        }
    }

    pub fn geometry(&mut self, corrections: &Corrections) -> Result<GeometryReport, CompareError> {
        self.geometry_impl(corrections, false)
    }

    fn geometry_impl(
        &mut self,
        corrections: &Corrections,
        keep_automatic: bool,
    ) -> Result<GeometryReport, CompareError> {
        let constraints = corrections.validate(self.old, self.new)?;
        let unavailable: [BTreeSet<usize>; 2] = std::array::from_fn(|side| {
            self.definitions[side]
                .iter()
                .enumerate()
                .filter(|&(_, &i)| {
                    let report = self.prepared[i].preparation();
                    report.prepared == 0 || report.prepared < report.edges
                })
                .map(|(ordinal, _)| ordinal)
                .collect()
        });
        let mut work = GeometryWork {
            unavailable_parts: unavailable.each_ref().map(BTreeSet::len),
            reuse_checks: self.reuse_checks,
            reuse_limited: self.reuse_limited,
            geometry_groups: self.prepared.len(),
            ..GeometryWork::default()
        };
        let mut retrieval = (0..self.definitions[1].len())
            .map(|new| Retrieval {
                new,
                limited: false,
                truncated_by: BTreeSet::new(),
                name_group_counts: [0; 2],
                geometry_unavailable: {
                    let source = self.prepared[self.definitions[1][new]].preparation();
                    source.prepared == 0
                        || source.prepared < source.edges
                        || work.unavailable_parts[0] > 0
                },
            })
            .collect::<Vec<_>>();
        let index = Arc::clone(&self.index);
        let (
            limited,
            limits,
            name_group_counts,
            deferred_candidates,
            deferred_candidate_details_omitted,
            slots,
        ) = {
            let mut comparisons = crate::evidence::GroupComparisons::new(
                &self.prepared,
                &self.definitions,
                &self.reuse_maps,
                self.options,
                &mut self.cache,
            );
            let selection = index.retrieve(
                crate::candidates::Search {
                    old: self.old,
                    new: self.new,
                    prepared: &self.prepared,
                    new_groups: &self.definitions[1],
                    new_maps: &self.reuse_maps[1],
                    options: self.options,
                    constraints: &constraints,
                    keep_automatic,
                },
                &mut work,
                |a, b, work| comparisons.get(a, b, work),
            );
            let slots = selection
                .pairs
                .into_iter()
                .map(|(a, b, routes)| {
                    let comparison = comparisons.get(a, b, &mut work);
                    (a, b, routes, comparison)
                })
                .collect::<Vec<_>>();
            (
                selection.limited,
                selection.limits,
                selection.name_group_counts,
                selection.deferred,
                selection.deferred_omitted,
                slots,
            )
        };
        for (((record, limited), limits), counts) in retrieval
            .iter_mut()
            .zip(limited)
            .zip(limits)
            .zip(name_group_counts)
        {
            record.limited = limited;
            record.truncated_by = limits;
            record.name_group_counts = counts;
        }
        work.retrieval_limited = retrieval.iter().any(|record| record.limited);
        let mut pairs = Vec::new();
        let mut known = KnownFrames::new();
        for (a, b, routes, comparison) in slots {
            let nominated = constraints.definition_pairs().contains(&(a, b));
            let exact_geometry = self.definitions[0][a] == self.definitions[1][b];
            let Some(comparison) = comparison else {
                pairs.push(PairGeometry {
                    old: a,
                    new: b,
                    comparison: None,
                    error: None,
                    nominated,
                    routes,
                    context: None,
                    context_limited: false,
                    exact_geometry,
                });
                continue;
            };
            work.definition_pairs += 1;
            let comparison = comparison.and_then(|comparison| {
                self.reuse_maps[0][a].comparison(&self.reuse_maps[1][b], &comparison)
            });
            match comparison {
                Ok(mut comparison) => {
                    if comparison.alignments.is_empty()
                        && comparison.preparation.iter().any(|p| p.edges == 0)
                        && self.options.pair.max_verifications > 0
                        && let Some(alignment) =
                            self.known_frame([a, b], Rigid::IDENTITY, &mut work, &mut known)
                        && alignment.has_verified_overlap()
                    {
                        comparison.alignments.push(alignment);
                        comparison.status = golf_ops::MatchStatus::Ambiguous;
                        comparison.work.verified += 1;
                    }
                    pairs.push(PairGeometry {
                        old: a,
                        new: b,
                        comparison: Some(comparison),
                        error: None,
                        nominated,
                        routes,
                        context: None,
                        context_limited: false,
                        exact_geometry,
                    });
                }
                Err(error) => pairs.push(PairGeometry {
                    old: a,
                    new: b,
                    comparison: None,
                    error: Some(error.to_string()),
                    nominated,
                    routes,
                    context: None,
                    context_limited: false,
                    exact_geometry,
                }),
            }
        }
        work.comparison_reuses = work.definition_pairs.saturating_sub(work.part_pairs);
        let index = crate::context::OccurrenceIndex::new(self.old);
        let mut remaining = self.options.max_context_checks;
        for pair in &mut pairs {
            pair.context =
                index.select(self.old, self.new, pair, self.options.pose, &mut remaining);
            let needs_frame = pair.comparison.as_ref().is_some_and(|comparison| {
                (comparison.alignments.is_empty()
                    && comparison.preparation.iter().any(|p| p.edges == 0))
                    || (comparison
                        .alignments
                        .first()
                        .is_some_and(|alignment| alignment.underconstrained)
                        && (!pair.exact_geometry
                            || pair.context.as_ref().is_some_and(|context| {
                                context.world_movement.is_some_and(|delta| {
                                    golf_spaces::rotation_distance(
                                        delta.rotation(),
                                        golf_spaces::Rotation3::IDENTITY,
                                    ) > self.options.pose.angle
                                })
                            })))
            }) && pair.context.as_ref().is_some_and(|context| {
                context
                    .world_movement
                    .is_none_or(|delta| !self.options.pose.same_delta(delta))
            });
            if needs_frame
                && let Some(context) = &pair.context
                && self.options.pair.max_verifications > 0
            {
                let [a, b] = context.occurrences;
                let transform = self.new.occurrences()[b]
                    .placement
                    .rigid()
                    .inverse()
                    .and_then(|inv| inv.compose(self.old.occurrences()[a].placement.rigid()));
                match transform.ok().and_then(|transform| {
                    self.known_frame([pair.old, pair.new], transform, &mut work, &mut known)
                }) {
                    Some(alignment)
                        if alignment.has_verified_overlap()
                            && pair.comparison.as_ref().is_some_and(|comparison| {
                                comparison.alignments.first().is_none_or(|baseline| {
                                    crate::occurrences::consistent(&alignment, baseline)
                                })
                            }) =>
                    {
                        if let Some(comparison) = &mut pair.comparison {
                            comparison.alignments.push(alignment);
                            comparison.status = golf_ops::MatchStatus::Ambiguous;
                            comparison.work.verified += 1;
                        }
                        pair.context = index.select(
                            self.old,
                            self.new,
                            pair,
                            self.options.pose,
                            &mut remaining,
                        );
                    }
                    None => {
                        if let Some(context) = &mut pair.context {
                            context.evidence[0] = crate::Evidence::Unavailable(
                                crate::MissingEvidence::GeometryUnavailable,
                            );
                            context.world_movement = None;
                        }
                    }
                    Some(_) => {}
                }
            }
            pair.context_limited = pair.context.as_ref().is_some_and(|context| context.limited)
                || (remaining == 0
                    && pair.context.is_none()
                    && !self.old.definition_occurrences(pair.old).is_empty()
                    && !self.new.definition_occurrences(pair.new).is_empty());
            work.context_limited |= pair.context_limited;
        }
        work.context_checks = self.options.max_context_checks - remaining;
        if let Some(error) = self.reuse_error.take() {
            return Err(error.into());
        }
        Ok(GeometryReport {
            constraints,
            pairs,
            retrieval,
            work,
            known,
            unavailable,
            deferred_candidates,
            deferred_candidate_details_omitted,
        })
    }
}

pub(crate) fn tied_alignments(
    comparison: &PartComparison,
) -> impl Iterator<Item = (usize, &golf_ops::Alignment)> {
    let first = comparison.alignments.first();
    comparison
        .alignments
        .iter()
        .enumerate()
        .filter(move |(_, alignment)| {
            first.is_some_and(|first| {
                // A turn about a free axis moves the seam vertices of a cylinder.
                // Keep a verified unmoved frame eligible for occurrence placement.
                first.tied_with(alignment)
                    || (first.underconstrained
                        && first.complete == alignment.complete
                        && first
                            .coverage
                            .iter()
                            .zip(alignment.coverage)
                            .all(|(a, b)| a.edges == b.edges && a.faces == b.faces))
            })
        })
}

impl PairGeometry {
    pub(crate) fn tied_alignments(&self) -> Vec<(usize, &golf_ops::Alignment)> {
        self.comparison.iter().flat_map(tied_alignments).collect()
    }
}
