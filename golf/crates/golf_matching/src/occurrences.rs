/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::rc::Rc;

use golf_ops::Alignment;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use serde::Serialize;

use crate::Absence;
use crate::Constraints;
use crate::Counts;
use crate::DefinitionStatus;
use crate::EntityKind;
use crate::EntityRef;
use crate::GeometryChange;
use crate::GeometryOptions;
use crate::GeometryReport;
use crate::GeometryWork;
use crate::Outcome;
use crate::PairGeometry;
use crate::ReviewItem;
use crate::ReviewReason;
use crate::RigidTransform;
use crate::Snapshot;
use crate::point_index::PointIndex;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Movement {
    Unmoved,
    CompatibleUnmoved,
    Moved,
    Unresolved,
}

#[derive(Clone, Debug, Serialize)]
pub struct OccurrenceMapping {
    pub old: EntityRef,
    pub source_to_target: Option<RigidTransform>,
    pub world_movement: Option<RigidTransform>,
    pub movement: Movement,
    pub rotation_ambiguous: bool,
    pub geometry: GeometryChange,
    pub coverage: Option<[Counts; 2]>,
}

#[derive(Clone, Debug, Serialize)]
pub struct OccurrenceDecision {
    pub new: EntityRef,
    pub old: Vec<EntityRef>,
    pub mappings: Vec<OccurrenceMapping>,
    pub clarified: bool,
    pub status: DefinitionStatus,
    pub provisional: bool,
    pub reasons: BTreeSet<ReviewReason>,
    pub truncated_by: BTreeSet<&'static str>,
}

#[derive(Clone, Copy)]
enum Phase {
    Unmoved,
    Context,
    Nearest,
}

struct Choice {
    old: usize,
    alignment: Option<usize>,
    limited: bool,
}

#[derive(Clone, Default)]
struct Owner {
    count: usize,
    definitions: BTreeSet<usize>,
    in_split: bool,
}

struct Owners(Vec<Owner>);

impl Owners {
    fn claim(&mut self, old: usize, new_definition: usize, split: Option<&BTreeSet<usize>>) {
        let owner = &mut self.0[old];
        let valid = split.is_some_and(|targets| targets.contains(&new_definition));
        owner.in_split = valid && (owner.count == 0 || owner.in_split);
        owner.count += 1;
        owner.definitions.insert(new_definition);
    }

    fn permits(&self, old: usize, new_definition: usize, split: bool) -> bool {
        let owner = &self.0[old];
        owner.count == 0
            || (split && owner.in_split && !owner.definitions.contains(&new_definition))
    }

    fn claimed(&self, old: usize) -> bool {
        self.0[old].count > 0
    }
}

type ScopedPose = ([golf_core::part::PartKey; 2], [u64; 7]);

pub(crate) struct OccurrenceMatcher<'a> {
    poses: RefCell<BTreeMap<ScopedPose, Option<Alignment>>>,
    bodies: RefCell<BTreeMap<[golf_core::part::PartKey; 2], Rc<PairGeometry>>>,
    old: &'a Snapshot,
    new: &'a Snapshot,
    pairs: BTreeMap<(usize, usize), &'a PairGeometry>,
    constraints: &'a Constraints,
    options: GeometryOptions,
}

impl<'a> OccurrenceMatcher<'a> {
    pub fn new(
        old: &'a Snapshot,
        new: &'a Snapshot,
        report: &'a GeometryReport,
        constraints: &'a Constraints,
        options: GeometryOptions,
    ) -> Self {
        Self {
            old,
            new,
            bodies: RefCell::default(),
            poses: RefCell::default(),
            pairs: report
                .pairs
                .iter()
                .map(|pair| ((pair.old, pair.new), pair))
                .collect(),
            constraints,
            options,
        }
    }

    pub fn assign(
        &self,
        outcome: &mut Outcome,
        work: &mut GeometryWork,
        known: &mut impl FnMut([usize; 2], Rigid<Isometry3>, &mut GeometryWork) -> Option<Alignment>,
    ) {
        let reference = |snapshot: &Snapshot, kind, ordinal| EntityRef {
            snapshot: snapshot.manifest().id.clone(),
            kind,
            ordinal,
        };
        let mut decisions = self
            .new
            .occurrences()
            .iter()
            .enumerate()
            .map(|(ordinal, _)| {
                let new = reference(self.new, EntityKind::Occurrence, ordinal);
                let marked = self.constraints.marked_new().contains(&new)
                    || self.new.occurrence_definition(ordinal).is_some_and(|i| {
                        self.constraints.marked_new().contains(&reference(
                            self.new,
                            EntityKind::Definition,
                            i,
                        ))
                    });
                OccurrenceDecision {
                    new,
                    old: Vec::new(),
                    mappings: Vec::new(),
                    clarified: marked,
                    status: if marked {
                        DefinitionStatus::New
                    } else {
                        DefinitionStatus::Unresolved
                    },
                    provisional: !marked,
                    reasons: BTreeSet::new(),
                    truncated_by: BTreeSet::new(),
                }
            })
            .collect::<Vec<_>>();
        let mut owners = Owners(vec![Owner::default(); self.old.occurrences().len()]);
        let mut fulfilled = BTreeSet::new();
        let mut positions = self
            .old
            .definitions()
            .enumerate()
            .map(|(i, _)| {
                PointIndex::new(
                    self.old
                        .definition_occurrences(i)
                        .iter()
                        .map(|&a| (a, self.old.occurrences()[a].placement.raw().translation))
                        .collect(),
                )
            })
            .collect::<Vec<_>>();
        self.old
            .occurrences()
            .iter()
            .enumerate()
            .for_each(|(a, _)| {
                if let Some(definition) = self.old.occurrence_definition(a)
                    && (self.constraints.marked_removed().contains(&reference(
                        self.old,
                        EntityKind::Occurrence,
                        a,
                    )) || self.constraints.marked_removed().contains(&reference(
                        self.old,
                        EntityKind::Definition,
                        definition,
                    )))
                {
                    positions[definition].remove(a);
                }
            });
        let split_targets = self
            .constraints
            .splits()
            .iter()
            .filter(|group| group.old[0].kind == EntityKind::Definition)
            .map(|group| {
                (
                    group.old[0].ordinal,
                    group.new.iter().map(|r| r.ordinal).collect::<BTreeSet<_>>(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut used_by_branch = BTreeMap::<(usize, usize), Vec<usize>>::new();
        for &(a, b) in self.constraints.occurrence_pairs() {
            let mapping = if work.occurrence_checks < self.options.max_occurrence_checks {
                work.occurrence_checks += 1;
                self.mapping(a, b, None, work, known)
            } else {
                work.occurrences_limited = true;
                decisions[b].reasons.insert(ReviewReason::TruncatedSearch);
                decisions[b]
                    .truncated_by
                    .insert("configuration.max_occurrence_checks (--max-occurrence-checks)");
                self.unresolved(a)
            };
            decisions[b]
                .old
                .push(reference(self.old, EntityKind::Occurrence, a));
            decisions[b].mappings.push(mapping);
            decisions[b].clarified = true;
            if let (Some(ad), Some(bd)) = (
                self.old.occurrence_definition(a),
                self.new.occurrence_definition(b),
            ) {
                owners.claim(a, bd, split_targets.get(&ad));
                fulfilled.insert((ad, b));
                if split_targets
                    .get(&ad)
                    .is_some_and(|targets| targets.contains(&bd))
                {
                    used_by_branch.entry((ad, bd)).or_default().push(a);
                } else {
                    positions[ad].remove(a);
                }
            }
        }
        for phase in [Phase::Unmoved, Phase::Context, Phase::Nearest] {
            for definition in &outcome.definitions {
                let new_definition = definition.new.ordinal;
                for source in &definition.old {
                    let old_definition = source.ordinal;
                    let split = split_targets
                        .get(&old_definition)
                        .is_some_and(|targets| targets.contains(&new_definition));
                    if split
                        && let Some(used) = used_by_branch.get(&(old_definition, new_definition))
                    {
                        used.iter()
                            .for_each(|&a| positions[old_definition].remove(a));
                    }
                    for &b in self.new.definition_occurrences(new_definition) {
                        if decisions[b].status == DefinitionStatus::New
                            || (decisions[b].clarified && !decisions[b].old.is_empty())
                            || fulfilled.contains(&(old_definition, b))
                        {
                            continue;
                        }
                        if work.occurrence_checks == self.options.max_occurrence_checks {
                            work.occurrences_limited = true;
                            break;
                        }
                        let allowed = |a: usize| owners.permits(a, new_definition, split);
                        let pair = self.pairs.get(&(old_definition, new_definition)).copied();
                        let choice = if self.old.has_scoped_owners(old_definition)
                            || self.new.has_scoped_owners(new_definition)
                        {
                            self.body_choice(old_definition, b, work, allowed)
                        } else if matches!(phase, Phase::Context) {
                            pair.and_then(|pair| pair.context.as_ref())
                                .filter(|context| {
                                    context.occurrences[1] == b && allowed(context.occurrences[0])
                                })
                                .map(|context| Choice {
                                    old: context.occurrences[0],
                                    alignment: context.alignment,
                                    limited: context.limited,
                                })
                        } else {
                            self.nearest(b, pair, &positions[old_definition], work, allowed)
                        };
                        let Some(choice) = choice else { continue };
                        if work.occurrence_checks == self.options.max_occurrence_checks {
                            work.occurrences_limited = true;
                            break;
                        }
                        work.occurrence_checks += 1;
                        let mapping = self.mapping(choice.old, b, choice.alignment, work, known);
                        if matches!(phase, Phase::Unmoved)
                            && !matches!(
                                mapping.movement,
                                Movement::Unmoved | Movement::CompatibleUnmoved
                            )
                        {
                            continue;
                        }
                        if choice.limited {
                            decisions[b].reasons.insert(ReviewReason::TruncatedSearch);
                            decisions[b].truncated_by.insert(
                                "configuration.max_occurrence_checks (--max-occurrence-checks)",
                            );
                        }
                        owners.claim(
                            choice.old,
                            new_definition,
                            split_targets.get(&old_definition),
                        );
                        fulfilled.insert((old_definition, b));
                        decisions[b].old.push(reference(
                            self.old,
                            EntityKind::Occurrence,
                            choice.old,
                        ));
                        decisions[b].mappings.push(mapping);
                        positions[old_definition].remove(choice.old);
                        if split {
                            used_by_branch
                                .entry((old_definition, new_definition))
                                .or_default()
                                .push(choice.old);
                        }
                    }
                    if split
                        && let Some(used) = used_by_branch.get(&(old_definition, new_definition))
                    {
                        used.iter()
                            .for_each(|&a| positions[old_definition].restore(a));
                    }
                }
            }
        }
        for group in &outcome.groups {
            for member in &group.relationship.new {
                if member.kind != EntityKind::Occurrence {
                    continue;
                }
                if let Some(decision) = decisions.get_mut(member.ordinal) {
                    if let Some(reason) = group.review_reason() {
                        decision.reasons.insert(reason);
                    }
                    if group.limited {
                        decision.reasons.insert(ReviewReason::TruncatedSearch);
                        decision
                            .truncated_by
                            .insert("configuration.max_group_checks (--max-group-checks)");
                    }
                }
            }
        }
        let count_changes = outcome
            .definitions
            .iter()
            .filter(|definition| {
                definition.old.iter().any(|old| {
                    self.old.definition_occurrences(old.ordinal).len()
                        != self
                            .new
                            .definition_occurrences(definition.new.ordinal)
                            .len()
                })
            })
            .map(|definition| definition.new.ordinal)
            .collect::<BTreeSet<_>>();
        for (b, decision) in decisions.iter_mut().enumerate() {
            let definition = self
                .new
                .occurrence_definition(b)
                .and_then(|i| outcome.definitions.get(i));
            if !decision.old.is_empty() {
                decision.status = DefinitionStatus::Continued;
            } else if definition
                .is_some_and(|d| d.status == DefinitionStatus::New && !d.provisional)
            {
                decision.status = DefinitionStatus::New;
            }
            if let Some(definition) = definition {
                if !decision.clarified {
                    decision.reasons.extend(definition.reasons.iter().copied());
                }
                let count_changed = count_changes.contains(&definition.new.ordinal);
                if count_changed && !decision.clarified {
                    decision
                        .reasons
                        .insert(ReviewReason::OccurrenceCountChanged);
                }
            }
            if decision
                .mappings
                .iter()
                .any(|m| m.movement == Movement::Unresolved)
            {
                decision.reasons.insert(ReviewReason::PlacementUnresolved);
            }
            if decision.mappings.iter().any(|m| m.rotation_ambiguous) {
                decision.reasons.insert(ReviewReason::SymmetricPlacement);
            }
            if decision
                .mappings
                .iter()
                .any(|m| m.geometry == GeometryChange::Ambiguous)
            {
                decision.reasons.insert(ReviewReason::GeometryAmbiguous);
            }
            if decision.mappings.iter().any(|m| {
                matches!(
                    m.geometry,
                    GeometryChange::Unavailable
                        | GeometryChange::NotCompared
                        | GeometryChange::Incomplete
                )
            }) {
                decision.reasons.insert(ReviewReason::GeometryIncomplete);
            }
            if decision.status == DefinitionStatus::Unresolved {
                if work.occurrences_limited {
                    decision.reasons.insert(ReviewReason::TruncatedSearch);
                    decision
                        .truncated_by
                        .insert("configuration.max_occurrence_checks (--max-occurrence-checks)");
                } else {
                    decision
                        .reasons
                        .insert(ReviewReason::CompetingOccurrenceClaims);
                }
            }
            if self.old.manifest().incomplete || self.new.manifest().incomplete {
                decision.reasons.insert(ReviewReason::ImportIncomplete);
            }
            decision.provisional = decision.status == DefinitionStatus::Unresolved
                || decision
                    .reasons
                    .iter()
                    .any(|r| !matches!(r, ReviewReason::SymmetricPlacement));
        }
        let mut provisional_definitions = outcome
            .removed
            .iter()
            .filter(|absence| absence.provisional)
            .map(|absence| absence.old.ordinal)
            .collect::<BTreeSet<_>>();
        let has_automatic = decisions.iter().any(|d| !d.clarified);
        let uncertain = decisions
            .iter()
            .filter(|decision| {
                decision.status == DefinitionStatus::Unresolved
                    || (!decision.clarified && decision.provisional)
            })
            .fold(false, |global, decision| {
                let definition = self
                    .new
                    .occurrence_definition(decision.new.ordinal)
                    .and_then(|ordinal| outcome.definitions.get(ordinal));
                if let Some(definition) = definition.filter(|definition| definition.clarified) {
                    provisional_definitions.extend(definition.old.iter().map(|old| old.ordinal));
                    global
                } else {
                    true
                }
            })
            || self.old.manifest().incomplete
            || self.new.manifest().incomplete;
        outcome.removed_occurrences = self
            .old
            .occurrences()
            .iter()
            .enumerate()
            .filter(|(i, _)| !owners.claimed(*i))
            .map(|(a, _)| {
                let old = reference(self.old, EntityKind::Occurrence, a);
                let clarified = self.constraints.marked_removed().contains(&old)
                    || self.old.occurrence_definition(a).is_some_and(|i| {
                        self.constraints.marked_removed().contains(&reference(
                            self.old,
                            EntityKind::Definition,
                            i,
                        ))
                    });
                Absence {
                    old,
                    clarified,
                    provisional: !clarified
                        && (uncertain
                            || (has_automatic
                                && self.old.occurrence_definition(a).is_some_and(|definition| {
                                    provisional_definitions.contains(&definition)
                                }))),
                }
            })
            .collect();
        outcome
            .review
            .extend(
                decisions
                    .iter()
                    .filter(|d| !d.reasons.is_empty())
                    .map(|d| ReviewItem {
                        entity: d.new.clone(),
                        reasons: d.reasons.clone(),
                    }),
            );
        outcome.summary.occurrences_continued = decisions
            .iter()
            .filter(|d| d.status == DefinitionStatus::Continued)
            .count();
        outcome.summary.occurrences_new = decisions
            .iter()
            .filter(|d| d.status == DefinitionStatus::New)
            .count();
        outcome.summary.occurrences_unresolved = decisions
            .iter()
            .filter(|d| d.status == DefinitionStatus::Unresolved)
            .count();
        outcome.summary.occurrences_removed = outcome.removed_occurrences.len();
        outcome.summary.review = outcome.review.len();
        outcome.occurrences = decisions;
    }

    fn classify_body(
        &self,
        a: usize,
        b: usize,
        pose: Rigid<Isometry3>,
        work: &mut GeometryWork,
    ) -> Option<Alignment> {
        let source = self.old.occurrence_part(a)?;
        let target = self.new.occurrence_part(b)?;
        let key = (
            [source.key(), target.key()],
            crate::geometry::pose_key(pose),
        );
        if let Some(result) = self.poses.borrow().get(&key) {
            work.cache_hits += 1;
            return result.clone();
        }
        if work.classifications + work.error_classification_reservations
            >= self.options.max_classifications
        {
            work.classifications_limited = true;
            work.occurrences_limited = true;
            return None;
        }
        work.known_frame_checks += 1;
        let alignment = golf_ops::PartMatcher::new(source)
            .classify_at(
                &golf_ops::PartMatcher::new(target),
                pose,
                self.options.pair.position_slack,
            )
            .ok();
        if alignment.is_some() {
            work.classifications += 1;
        } else {
            work.error_classification_reservations += 1;
        }
        self.poses.borrow_mut().insert(key, alignment.clone());
        alignment
    }

    fn body_pair(&self, a: usize, b: usize, work: &mut GeometryWork) -> Option<Rc<PairGeometry>> {
        let source = self.old.occurrence_part(a)?;
        let target = self.new.occurrence_part(b)?;
        let key = [source.key(), target.key()];
        if let Some(pair) = self.bodies.borrow().get(&key) {
            return Some(pair.clone());
        }
        let charged = work.classifications + work.error_classification_reservations;
        if work.part_pairs >= self.options.max_part_pairs
            || charged >= self.options.max_classifications
        {
            work.classifications_limited |= charged >= self.options.max_classifications;
            work.occurrences_limited = true;
            return None;
        }
        let left = golf_ops::PartMatcher::new(source);
        let right = golf_ops::PartMatcher::new(target);
        let mut options = self.options.pair;
        options.max_verifications = options
            .max_verifications
            .min(self.options.max_classifications - charged);
        let exact = left.exact_reuse(&right, options);
        let result = left.compare(&right, options);
        work.part_pairs += 1;
        let pair = match result {
            Ok(mut comparison) => {
                work.classifications += comparison.work.verified;
                let exact = exact.ok().flatten();
                if comparison.alignments.is_empty()
                    && let Some(reuse) = &exact
                {
                    let alignment =
                        self.classify_body(a, b, reuse.representative_to_member(), work)?;
                    comparison.alignments.push(alignment);
                }
                PairGeometry {
                    old: a,
                    new: b,
                    comparison: Some(comparison),
                    exact_geometry: exact.is_some(),
                    error: None,
                    nominated: true,
                    routes: Vec::new(),
                    context: None,
                    context_limited: false,
                }
            }
            Err(error) => {
                work.error_classification_reservations += options.max_verifications;
                PairGeometry {
                    old: a,
                    new: b,
                    comparison: None,
                    exact_geometry: false,
                    error: Some(error.to_string()),
                    nominated: true,
                    routes: Vec::new(),
                    context: None,
                    context_limited: false,
                }
            }
        };
        let pair = Rc::new(pair);
        self.bodies.borrow_mut().insert(key, pair.clone());
        Some(pair)
    }

    fn body_choice(
        &self,
        definition: usize,
        b: usize,
        work: &mut GeometryWork,
        allowed: impl Fn(usize) -> bool,
    ) -> Option<Choice> {
        let mut best = None;
        for &a in self
            .old
            .definition_occurrences(definition)
            .iter()
            .filter(|&&a| allowed(a))
        {
            if work.occurrence_checks >= self.options.max_occurrence_checks {
                work.occurrences_limited = true;
                break;
            }
            work.occurrence_checks += 1;
            let Some(pair) = self.body_pair(a, b, work) else {
                continue;
            };
            let same_name = self
                .old
                .ancestry(a)
                .and_then(|path| path.last().map(|m| m.name))
                .zip(
                    self.new
                        .ancestry(b)
                        .and_then(|path| path.last().map(|m| m.name)),
                )
                .is_some_and(|(a, b)| !a.is_empty() && a == b);
            let ancestors = self
                .old
                .ancestor_signature(a)
                .into_iter()
                .zip(self.new.ancestor_signature(b))
                .take_while(|(a, b)| a == b)
                .count();
            for (index, alignment) in pair.tied_alignments() {
                let rank = (
                    pair.exact_geometry,
                    crate::report::alignment_change(alignment) == GeometryChange::Unchanged,
                    alignment.has_verified_overlap(),
                    same_name,
                    ancestors,
                );
                let distance = self.new.occurrences()[b]
                    .placement
                    .rigid()
                    .compose(alignment.fitted_transform())
                    .map_or(f64::INFINITY, |pose| {
                        self.options
                            .pose
                            .distance(self.old.occurrences()[a].placement.rigid(), pose)
                    });
                if best.as_ref().is_none_or(|(old, prior, _)| {
                    rank > *old || (rank == *old && distance < *prior)
                }) {
                    best = Some((
                        rank,
                        distance,
                        Choice {
                            old: a,
                            alignment: Some(index),
                            limited: false,
                        },
                    ));
                }
            }
        }
        best.map(|(_, _, choice)| choice)
    }

    fn nearest(
        &self,
        b: usize,
        pair: Option<&PairGeometry>,
        index: &PointIndex,
        work: &mut GeometryWork,
        allowed: impl Fn(usize) -> bool,
    ) -> Option<Choice> {
        let unknown_rotation = pair.is_some_and(|pair| {
            pair.tied_alignments()
                .iter()
                .any(|(_, alignment)| alignment.underconstrained)
        });
        let mut transforms = pair
            .map(|pair| {
                pair.tied_alignments()
                    .into_iter()
                    .map(|(i, a)| (Some(i), a.fitted_transform()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if transforms.is_empty() {
            transforms.push((None, Rigid::IDENTITY));
        }
        let mut chosen: Option<Choice> = None;
        let mut best_distance = f64::INFINITY;
        let mut limited = false;
        for (alignment, transform) in transforms {
            let Ok(pose) = self.new.occurrences()[b]
                .placement
                .rigid()
                .compose(transform)
            else {
                continue;
            };
            let mut remaining = self.options.max_occurrence_checks - work.occurrence_checks;
            let distance = |a| {
                if allowed(a) {
                    let old_pose = self.old.occurrences()[a].placement.rigid();
                    if unknown_rotation {
                        old_pose.translation().distance(pose.translation())
                            / self.options.pose.position
                    } else {
                        self.options.pose.distance(old_pose, pose)
                    }
                } else {
                    f64::INFINITY
                }
            };
            let found = match &chosen {
                Some(choice) => index.nearest_better(
                    pose.translation(),
                    self.options.pose.position,
                    &mut remaining,
                    (best_distance, choice.old),
                    distance,
                ),
                None => index.nearest(
                    pose.translation(),
                    self.options.pose.position,
                    &mut remaining,
                    distance,
                ),
            };
            work.occurrence_checks = self.options.max_occurrence_checks - remaining;
            work.occurrences_limited |= found.limited;
            limited |= found.limited;
            if let Some(a) = found.ordinal
                && (found.distance < best_distance
                    || (found.distance == best_distance
                        && chosen.as_ref().is_none_or(|choice: &Choice| {
                            (a, alignment) < (choice.old, choice.alignment)
                        })))
            {
                best_distance = found.distance;
                chosen = Some(Choice {
                    old: a,
                    alignment,
                    limited: false,
                });
            }
            if best_distance == 0.
                && chosen
                    .as_ref()
                    .is_some_and(|choice| Some(choice.old) == index.first_live())
            {
                break;
            }
        }
        if let Some(chosen) = &mut chosen {
            chosen.limited = limited;
        }
        chosen
    }

    fn unresolved(&self, a: usize) -> OccurrenceMapping {
        OccurrenceMapping {
            old: EntityRef {
                snapshot: self.old.manifest().id.clone(),
                kind: EntityKind::Occurrence,
                ordinal: a,
            },
            source_to_target: None,
            world_movement: None,
            movement: Movement::Unresolved,
            rotation_ambiguous: false,
            geometry: GeometryChange::NotCompared,
            coverage: None,
        }
    }

    fn mapping(
        &self,
        a: usize,
        b: usize,
        selected: Option<usize>,
        work: &mut GeometryWork,
        known: &mut impl FnMut([usize; 2], Rigid<Isometry3>, &mut GeometryWork) -> Option<Alignment>,
    ) -> OccurrenceMapping {
        let Some(ad) = self.old.occurrence_definition(a) else {
            return self.unresolved(a);
        };
        let Some(bd) = self.new.occurrence_definition(b) else {
            return self.unresolved(a);
        };
        let scoped = self.old.has_scoped_owners(ad) || self.new.has_scoped_owners(bd);
        let body_pair = if scoped {
            self.body_pair(a, b, work)
        } else {
            None
        };
        let pair = if scoped {
            body_pair.as_deref()
        } else {
            self.pairs.get(&(ad, bd)).copied()
        };
        let Some(pair) = pair else {
            return self.unresolved(a);
        };
        let tied = pair.tied_alignments();
        let preferred = selected
            .or_else(|| pair.context.as_ref().and_then(|c| c.alignment))
            .unwrap_or(0);
        let Some(baseline) = pair
            .comparison
            .as_ref()
            .and_then(|c| c.alignments.get(preferred))
        else {
            let mut unresolved = self.unresolved(a);
            if pair.comparison.is_some() || pair.error.is_some() {
                unresolved.geometry = GeometryChange::Unavailable;
            }
            return unresolved;
        };
        let old_pose = self.old.occurrences()[a].placement.rigid();
        let new_pose = self.new.occurrences()[b].placement.rigid();
        let ambiguous = baseline.underconstrained
            || tied.len() > 1
            || pair.comparison.as_ref().is_some_and(|c| c.work.exhausted());
        let world_delta = |transform| {
            new_pose
                .compose(transform)
                .and_then(|pose| pose.compose(old_pose.inverse()?))
        };
        let mut selected = baseline;
        for (_, alignment) in &tied {
            let delta = world_delta(alignment.fitted_transform());
            if delta.is_ok_and(|d| self.options.pose.same_delta(d)) {
                selected = alignment;
                break;
            }
        }
        let mut transform = selected.fitted_transform();
        let mut delta = world_delta(transform);
        let movement = if !selected.complete || delta.is_err() {
            Movement::Unresolved
        } else if delta.is_ok_and(|d| self.options.pose.same_delta(d)) {
            if ambiguous {
                Movement::CompatibleUnmoved
            } else {
                Movement::Unmoved
            }
        } else if ambiguous {
            let unmoved = new_pose
                .inverse()
                .and_then(|inv| inv.compose(old_pose))
                .ok();
            let classification = unmoved.and_then(|unmoved| {
                if scoped {
                    self.classify_body(a, b, unmoved, work)
                } else {
                    known([ad, bd], unmoved, work)
                }
            });
            match (unmoved, classification) {
                (Some(unmoved), Some(alignment)) if consistent(&alignment, baseline) => {
                    transform = unmoved;
                    delta = world_delta(transform);
                    Movement::CompatibleUnmoved
                }
                (_, Some(alignment)) if alignment.complete => Movement::Moved,
                _ => Movement::Unresolved,
            }
        } else {
            Movement::Moved
        };
        OccurrenceMapping {
            old: EntityRef {
                snapshot: self.old.manifest().id.clone(),
                kind: EntityKind::Occurrence,
                ordinal: a,
            },
            source_to_target: Some(transform.into()),
            world_movement: delta.ok().map(Into::into),
            movement,
            rotation_ambiguous: ambiguous,
            geometry: if pair.exact_geometry && selected.complete {
                GeometryChange::Unchanged
            } else {
                crate::report::alignment_change(selected)
            },
            coverage: Some(selected.coverage.map(Counts::from)),
        }
    }
}

pub(crate) fn consistent(alignment: &Alignment, baseline: &Alignment) -> bool {
    alignment.has_verified_overlap()
        && alignment
            .coverage
            .iter()
            .zip(&baseline.coverage)
            .all(|(a, b)| {
                a.edges.matched >= b.edges.matched && a.faces.matched >= b.faces.matched
                    // A free rotation can move the seam vertices of a cylinder.
                    && (baseline.underconstrained || a.vertices.matched >= b.vertices.matched)
            })
}
