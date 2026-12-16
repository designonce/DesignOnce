/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use golf_ops::PartCandidateIndex;
use golf_ops::PartComparison;
use golf_ops::PartMatcher;
use golf_ops::PartReuse;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use serde::Serialize;

use crate::CandidateRoute;
use crate::Constraints;
use crate::EntityKind;
use crate::EntityRef;
use crate::GeometryOptions;
use crate::GeometryWork;
use crate::NameMatch;
use crate::NameOrigin;
use crate::Snapshot;
use crate::point_index::PointIndex;

struct DefinitionSet {
    definitions: Vec<usize>,
    positions: PointIndex,
}

pub(crate) struct DefinitionIndex {
    geometry: PartCandidateIndex,
    geometry_ids: Vec<usize>,
    groups: BTreeMap<usize, DefinitionSet>,
    names: BTreeMap<String, Vec<(usize, DefinitionSet)>>,
    stems: BTreeMap<Vec<String>, Vec<(usize, DefinitionSet)>>,
    old_groups: Vec<usize>,
    world: Vec<Rigid<Isometry3>>,
    positions: PointIndex,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeferredCandidates {
    pub new: EntityRef,
    pub old_geometry_group: usize,
    pub eligible_members: usize,
    pub retained_members: usize,
}

pub(crate) struct Search<'a, 'part> {
    pub old: &'a Snapshot,
    pub new: &'a Snapshot,
    pub prepared: &'a [PartMatcher<'part>],
    pub new_groups: &'a [usize],
    pub new_maps: &'a [Arc<PartReuse>],
    pub options: GeometryOptions,
    pub constraints: &'a Constraints,
    pub keep_automatic: bool,
}

impl Search<'_, '_> {
    fn eligible(&self, a: usize, b: usize) -> bool {
        self.keep_automatic
            || (!self.constraints.rejected().contains(&(a, b))
                && !self.constraints.marked_removed().contains(&EntityRef {
                    snapshot: self.old.manifest().id.clone(),
                    kind: EntityKind::Definition,
                    ordinal: a,
                })
                && !self.marked_new(b))
    }

    fn marked_new(&self, b: usize) -> bool {
        !self.keep_automatic
            && self.constraints.marked_new().contains(&EntityRef {
                snapshot: self.new.manifest().id.clone(),
                kind: EntityKind::Definition,
                ordinal: b,
            })
    }
}

struct MemberRequest<'a> {
    new: usize,
    group: usize,
    set: &'a DefinitionSet,
    route: CandidateRoute,
}

pub(crate) struct Selection {
    pub pairs: Vec<(usize, usize, Vec<CandidateRoute>)>,
    pub limited: Vec<bool>,
    pub limits: Vec<BTreeSet<&'static str>>,
    pub deferred: Vec<DeferredCandidates>,
    pub deferred_omitted: usize,
    pub name_group_counts: Vec<[usize; 2]>,
}

struct Retained<'index> {
    pairs: BTreeMap<(usize, usize), BTreeSet<CandidateRoute>>,
    order: Vec<(usize, usize)>,
    groups: BTreeMap<(usize, usize), BTreeSet<usize>>,
    limited: Vec<bool>,
    limits: Vec<BTreeSet<&'static str>>,
    scopes: BTreeMap<(usize, usize), &'index DefinitionSet>,
}

impl<'index> Retained<'index> {
    fn limit(&mut self, b: usize, name: &'static str) {
        self.limited[b] = true;
        self.limits[b].insert(name);
    }

    fn exhausted(&mut self, b: usize, options: GeometryOptions, work: &GeometryWork) -> bool {
        if work.posting_visits == options.max_posting_visits {
            self.limit(b, "configuration.max_posting_visits (--max-posting-visits)");
        }
        if self.pairs.len() == options.max_candidates {
            self.limit(b, "configuration.max_candidates (--max-candidates)");
        }
        work.posting_visits == options.max_posting_visits
            || self.pairs.len() == options.max_candidates
    }

    fn add(
        &mut self,
        a: usize,
        b: usize,
        route: CandidateRoute,
        search: &Search<'_, '_>,
        old_group: usize,
    ) -> bool {
        if !search.eligible(a, b) {
            return false;
        }
        if !self.pairs.contains_key(&(a, b)) {
            if self.pairs.len() == search.options.max_candidates {
                self.limit(b, "configuration.max_candidates (--max-candidates)");
                return false;
            }
            self.order.push((a, b));
            self.groups.entry((b, old_group)).or_default().insert(a);
        }
        self.pairs.entry((a, b)).or_default().insert(route);
        true
    }

    fn note(&mut self, b: usize, group: usize, set: &'index DefinitionSet) {
        let scope = self.scopes.entry((b, group)).or_insert(set);
        if scope.definitions.len() < set.definitions.len() {
            *scope = set;
        }
    }
}

impl DefinitionIndex {
    pub fn new(
        old: &Snapshot,
        prepared: &[PartMatcher<'_>],
        groups: &[usize],
        maps: &[Arc<PartReuse>],
        options: GeometryOptions,
    ) -> Result<Self, golf_ops::OpError> {
        let old_groups = groups.to_vec();
        let world = old
            .occurrences()
            .iter()
            .enumerate()
            .map(|(i, occurrence)| {
                old.occurrence_definition(i).map_or(
                    Ok(occurrence.placement.rigid()),
                    |definition| {
                        occurrence
                            .placement
                            .rigid()
                            .compose(maps[definition].representative_to_member())
                    },
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut members = BTreeMap::<usize, Vec<usize>>::new();
        let mut names = BTreeMap::<String, BTreeMap<usize, Vec<usize>>>::new();
        let mut stems = BTreeMap::<Vec<String>, BTreeMap<usize, Vec<usize>>>::new();
        old.definitions().enumerate().for_each(|(i, definition)| {
            let group = groups[i];
            members.entry(group).or_default().push(i);
            if old.manifest().definition_names[i] != NameOrigin::Generated
                && !definition.name.is_empty()
            {
                names
                    .entry(definition.name.clone())
                    .or_default()
                    .entry(group)
                    .or_default()
                    .push(i);
                let tokens = NameMatch::tokens(&definition.name);
                if !tokens.is_empty() {
                    stems
                        .entry(tokens)
                        .or_default()
                        .entry(group)
                        .or_default()
                        .push(i);
                }
            }
        });
        let make_set = |definitions: Vec<usize>| {
            let positions = PointIndex::new(
                definitions
                    .iter()
                    .flat_map(|&i| {
                        old.definition_occurrences(i)
                            .iter()
                            .map(|&ordinal| (ordinal, world[ordinal].translation()))
                    })
                    .collect(),
            );
            DefinitionSet {
                definitions,
                positions,
            }
        };
        let geometry_ids = members.keys().copied().collect::<Vec<_>>();
        let geometry =
            PartCandidateIndex::new(geometry_ids.iter().map(|&i| &prepared[i]), options.pair)?;
        let groups = members
            .into_iter()
            .map(|(id, members)| (id, make_set(members)))
            .collect();
        let names = names
            .into_iter()
            .map(|(name, groups)| {
                (
                    name,
                    groups
                        .into_iter()
                        .map(|(id, members)| (id, make_set(members)))
                        .collect(),
                )
            })
            .collect();
        let stems = stems
            .into_iter()
            .map(|(name, groups)| {
                (
                    name,
                    groups
                        .into_iter()
                        .map(|(id, members)| (id, make_set(members)))
                        .collect(),
                )
            })
            .collect();
        let positions = PointIndex::new(
            world
                .iter()
                .enumerate()
                .map(|(i, pose)| (i, pose.translation()))
                .collect(),
        );
        Ok(Self {
            geometry,
            geometry_ids,
            groups,
            names,
            stems,
            old_groups,
            world,
            positions,
        })
    }

    pub fn retrieve(
        &self,
        search: Search<'_, '_>,
        work: &mut GeometryWork,
        mut fetch: impl FnMut(
            usize,
            usize,
            &mut GeometryWork,
        ) -> Option<Result<Arc<PartComparison>, golf_ops::OpError>>,
    ) -> Selection {
        let mut retained = Retained {
            pairs: BTreeMap::new(),
            order: Vec::new(),
            groups: BTreeMap::new(),
            limited: vec![false; search.new_groups.len()],
            limits: vec![BTreeSet::new(); search.new_groups.len()],
            scopes: BTreeMap::new(),
        };
        for &(a, b) in search.constraints.definition_pairs() {
            if retained.add(a, b, CandidateRoute::Clarified, &search, self.old_groups[a]) {
                let _ = fetch(a, b, work);
            }
        }
        for (b, group) in search.new_groups.iter().enumerate() {
            if search.marked_new(b) {
                continue;
            }
            if let Some(set) = self.groups.get(group) {
                self.members(
                    &search,
                    MemberRequest {
                        new: b,
                        group: *group,
                        set,
                        route: CandidateRoute::StructuralGeometry,
                    },
                    work,
                    &mut retained,
                    &mut fetch,
                );
            }
        }
        let mut queried = BTreeMap::new();
        let mut name_group_counts = vec![[0; 2]; search.new_groups.len()];
        let mut reference_complete = vec![false; search.new_groups.len()];
        for (b, definition) in search.new.definitions().enumerate() {
            if search.marked_new(b)
                || search.new.manifest().definition_names[b] == NameOrigin::Generated
                || definition.name.is_empty()
            {
                continue;
            }
            for (route, sets) in [
                (CandidateRoute::ExactName, self.names.get(&definition.name)),
                (
                    CandidateRoute::NameStem,
                    self.stems.get(&NameMatch::tokens(&definition.name)),
                ),
            ] {
                let Some(sets) = sets else { continue };
                let limit = search.options.max_geometry_groups.max(1);
                let selected = if sets.len() <= limit {
                    sets.iter().collect::<Vec<_>>()
                } else {
                    let source_group = search.new_groups[b];
                    let hits = queried.entry(source_group).or_insert_with(|| {
                        let hits = self.geometry.candidates(
                            &search.prepared[source_group],
                            search.options.max_posting_visits - work.posting_visits,
                            self.geometry_ids.len(),
                        );
                        work.posting_visits += hits.visits;
                        hits
                    });
                    if hits.limited {
                        retained
                            .limit(b, "configuration.max_posting_visits (--max-posting-visits)");
                    }
                    let feature_limit = if limit == 1 { 1 } else { limit - 1 };
                    let mut selected = Vec::new();
                    for &id in &hits.ranked {
                        if selected.len() == feature_limit {
                            break;
                        }
                        if work.posting_visits == search.options.max_posting_visits {
                            retained.limit(
                                b,
                                "configuration.max_posting_visits (--max-posting-visits)",
                            );
                            break;
                        }
                        work.posting_visits += 1;
                        if let Ok(i) =
                            sets.binary_search_by_key(&self.geometry_ids[id], |(group, _)| *group)
                        {
                            selected.push(&sets[i]);
                        }
                    }
                    if selected.len() < limit {
                        let mut best: Option<(f64, usize)> = None;
                        for &occurrence in search.new.definition_occurrences(b) {
                            let Ok(pose) = search.new.occurrences()[occurrence]
                                .placement
                                .rigid()
                                .compose(search.new_maps[b].representative_to_member())
                            else {
                                continue;
                            };
                            let mut remaining =
                                search.options.max_posting_visits - work.posting_visits;
                            let found = self.positions.nearest(
                                pose.translation(),
                                search.options.pose.position,
                                &mut remaining,
                                |ordinal| {
                                    let Some(a) = search.old.occurrence_definition(ordinal) else {
                                        return f64::INFINITY;
                                    };
                                    if !search.eligible(a, b)
                                        || sets
                                            .binary_search_by_key(
                                                &self.old_groups[a],
                                                |(group, _)| *group,
                                            )
                                            .is_err()
                                    {
                                        f64::INFINITY
                                    } else {
                                        self.world[ordinal]
                                            .translation()
                                            .distance(pose.translation())
                                            / search.options.pose.position
                                    }
                                },
                            );
                            work.posting_visits = search.options.max_posting_visits - remaining;
                            if found.limited {
                                retained.limit(
                                    b,
                                    "configuration.max_posting_visits (--max-posting-visits)",
                                );
                            }
                            if let Some(ordinal) = found.ordinal {
                                let candidate = (found.distance, ordinal);
                                if best.is_none_or(|best| candidate < best) {
                                    best = Some(candidate);
                                }
                            }
                            if remaining == 0
                                || best.is_some_and(|(distance, ordinal)| {
                                    distance == 0. && Some(ordinal) == self.positions.first_live()
                                })
                            {
                                break;
                            }
                        }
                        if let Some((_, ordinal)) = best
                            && let Some(a) = search.old.occurrence_definition(ordinal)
                            && let Ok(i) =
                                sets.binary_search_by_key(&self.old_groups[a], |(group, _)| *group)
                            && !selected
                                .iter()
                                .any(|(group, _)| *group == self.old_groups[a])
                        {
                            selected.push(&sets[i]);
                        }
                    }
                    for set in sets {
                        if selected.len() == limit {
                            break;
                        }
                        if work.posting_visits == search.options.max_posting_visits {
                            retained.limit(
                                b,
                                "configuration.max_posting_visits (--max-posting-visits)",
                            );
                            break;
                        }
                        work.posting_visits += 1;
                        if !selected.iter().any(|(group, _)| *group == set.0) {
                            selected.push(set);
                        }
                    }
                    selected
                };
                name_group_counts[b][0] += sets.len();
                name_group_counts[b][1] += sets.len() - selected.len();
                if selected.len() < sets.len() {
                    retained.limit(
                        b,
                        "configuration.max_geometry_groups (--max-geometry-groups)",
                    );
                }
                for (group, set) in selected {
                    self.members(
                        &search,
                        MemberRequest {
                            new: b,
                            group: *group,
                            set,
                            route,
                        },
                        work,
                        &mut retained,
                        &mut fetch,
                    );
                    if retained.exhausted(b, search.options, work) {
                        break;
                    }
                }
            }
        }
        for (b, (&source_group, reference)) in search
            .new_groups
            .iter()
            .zip(&mut reference_complete)
            .enumerate()
        {
            if search.marked_new(b) {
                continue;
            }
            if search.options.exhaustive_pair_limit > 0 {
                let mut complete = true;
                for (a, &group) in self.old_groups.iter().enumerate() {
                    if retained.exhausted(b, search.options, work) {
                        for later in b + 1..retained.limited.len() {
                            retained.exhausted(later, search.options, work);
                        }
                        complete = false;
                        break;
                    }
                    work.posting_visits += 1;
                    if retained.add(a, b, CandidateRoute::Exhaustive, &search, group) {
                        let _ = fetch(a, b, work);
                    }
                }
                *reference = complete;
                continue;
            }
            let hits = queried.entry(source_group).or_insert_with(|| {
                let hits = self.geometry.candidates(
                    &search.prepared[source_group],
                    search.options.max_posting_visits - work.posting_visits,
                    self.geometry_ids.len(),
                );
                work.posting_visits += hits.visits;
                hits
            });
            if hits.limited {
                retained.limit(b, "configuration.max_posting_visits (--max-posting-visits)");
            }
            if hits.ranked.len() > search.options.max_geometry_groups {
                retained.limit(
                    b,
                    "configuration.max_geometry_groups (--max-geometry-groups)",
                );
            }
            for &old in hits.ranked.iter().take(search.options.max_geometry_groups) {
                let group = self.geometry_ids[old];
                if let Some(set) = self.groups.get(&group) {
                    self.members(
                        &search,
                        MemberRequest {
                            new: b,
                            group,
                            set,
                            route: CandidateRoute::SharedEdge,
                        },
                        work,
                        &mut retained,
                        &mut fetch,
                    );
                }
                if retained.exhausted(b, search.options, work) {
                    break;
                }
            }
        }
        reference_complete
            .iter()
            .enumerate()
            .filter(|(_, complete)| **complete)
            .for_each(|(b, _)| {
                retained.limited[b] = false;
                retained.limits[b].clear();
                name_group_counts[b][1] = 0;
            });
        let mut deferred = Vec::new();
        let mut deferred_omitted = 0;
        for (&(b, group), set) in &retained.scopes {
            if reference_complete[b] {
                continue;
            }
            let retained_members = retained.groups.get(&(b, group)).map_or(0, |members| {
                members
                    .iter()
                    .filter(|member| set.definitions.binary_search(member).is_ok())
                    .count()
            });
            if retained_members == set.definitions.len() {
                continue;
            }
            retained.limited[b] = true;
            if deferred.len() == search.options.max_group_details {
                deferred_omitted += 1;
                continue;
            }
            deferred.push(DeferredCandidates {
                new: EntityRef {
                    snapshot: search.new.manifest().id.clone(),
                    kind: EntityKind::Definition,
                    ordinal: b,
                },
                old_geometry_group: group,
                eligible_members: set.definitions.len(),
                retained_members,
            });
        }
        let limits = retained
            .limited
            .iter()
            .enumerate()
            .map(|(b, &limited)| {
                let mut limits = retained.limits[b].clone();
                if limited
                    && retained.scopes.iter().any(|(&(new, group), set)| {
                        new == b
                            && set.definitions.len() > search.options.max_group_members
                            && retained.groups.get(&(b, group)).map_or(0, |members| {
                                members
                                    .iter()
                                    .filter(|member| set.definitions.binary_search(member).is_ok())
                                    .count()
                            }) < set.definitions.len()
                    })
                {
                    limits.insert("configuration.max_group_members (--max-group-members)");
                }
                limits
            })
            .collect();
        let pairs = retained
            .order
            .into_iter()
            .filter_map(|(a, b)| {
                retained
                    .pairs
                    .remove(&(a, b))
                    .map(|routes| (a, b, routes.into_iter().collect()))
            })
            .collect();
        Selection {
            pairs,
            limited: retained.limited,
            limits,
            deferred,
            deferred_omitted,
            name_group_counts,
        }
    }

    fn members<'index>(
        &'index self,
        search: &Search<'_, '_>,
        request: MemberRequest<'index>,
        work: &mut GeometryWork,
        retained: &mut Retained<'index>,
        fetch: &mut impl FnMut(
            usize,
            usize,
            &mut GeometryWork,
        ) -> Option<Result<Arc<PartComparison>, golf_ops::OpError>>,
    ) {
        let MemberRequest {
            new: b,
            group,
            set,
            route,
        } = request;
        if search.options.max_group_members == 0 {
            retained.limit(b, "configuration.max_group_members (--max-group-members)");
            retained.note(b, group, set);
            return;
        }
        if work.posting_visits == search.options.max_posting_visits {
            retained.limit(b, "configuration.max_posting_visits (--max-posting-visits)");
            retained.note(b, group, set);
            return;
        }
        work.posting_visits += 1;
        if set.definitions.len() <= search.options.max_group_members {
            for &a in &set.definitions {
                if work.posting_visits == search.options.max_posting_visits {
                    retained.limit(b, "configuration.max_posting_visits (--max-posting-visits)");
                    break;
                }
                work.posting_visits += 1;
                if retained.add(a, b, route, search, group) {
                    let _ = fetch(a, b, work);
                }
            }
        } else if retained.pairs.len() < search.options.max_candidates {
            let comparison = match set.definitions.first().and_then(|&a| fetch(a, b, work)) {
                Some(Ok(comparison)) => Some(comparison),
                Some(Err(_)) | None => None,
            };
            let unknown_rotation = comparison.as_ref().is_some_and(|comparison| {
                comparison
                    .alignments
                    .iter()
                    .any(|alignment| alignment.underconstrained)
            });
            let mut transforms = comparison
                .as_ref()
                .map(|comparison| {
                    crate::geometry::tied_alignments(comparison)
                        .map(|(_, a)| a.fitted_transform())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if transforms.is_empty() {
                transforms.push(Rigid::IDENTITY);
            }
            let mut chosen = BTreeSet::new();
            if set.positions.first_live().is_some() {
                for _ in 0..search.options.max_group_members {
                    let mut best: Option<(f64, usize)> = None;
                    for &occurrence in search.new.definition_occurrences(b) {
                        for &transform in &transforms {
                            let Ok(pose) = search.new.occurrences()[occurrence]
                                .placement
                                .rigid()
                                .compose(search.new_maps[b].representative_to_member())
                                .and_then(|at| at.compose(transform))
                            else {
                                continue;
                            };
                            let mut remaining =
                                search.options.max_posting_visits - work.posting_visits;
                            let distance = |old_occurrence: usize| {
                                let Some(a) = search.old.occurrence_definition(old_occurrence)
                                else {
                                    return f64::INFINITY;
                                };
                                if chosen.contains(&a) || !search.eligible(a, b) {
                                    f64::INFINITY
                                } else {
                                    if unknown_rotation {
                                        self.world[old_occurrence]
                                            .translation()
                                            .distance(pose.translation())
                                            / search.options.pose.position
                                    } else {
                                        search
                                            .options
                                            .pose
                                            .distance(self.world[old_occurrence], pose)
                                    }
                                }
                            };
                            let nearest = match best {
                                Some(incumbent) => set.positions.nearest_better(
                                    pose.translation(),
                                    search.options.pose.position,
                                    &mut remaining,
                                    incumbent,
                                    distance,
                                ),
                                None => set.positions.nearest(
                                    pose.translation(),
                                    search.options.pose.position,
                                    &mut remaining,
                                    distance,
                                ),
                            };
                            work.posting_visits = search.options.max_posting_visits - remaining;
                            if nearest.limited {
                                retained.limit(
                                    b,
                                    "configuration.max_posting_visits (--max-posting-visits)",
                                );
                            }
                            if let Some(ordinal) = nearest.ordinal {
                                best = Some((nearest.distance, ordinal));
                            }
                            if remaining == 0 {
                                break;
                            }
                        }
                        if work.posting_visits == search.options.max_posting_visits
                            || best.is_some_and(|(distance, ordinal)| {
                                distance == 0. && Some(ordinal) == set.positions.first_live()
                            })
                        {
                            break;
                        }
                    }
                    let Some((_, a)) = best.and_then(|(distance, ordinal)| {
                        search
                            .old
                            .occurrence_definition(ordinal)
                            .map(|a| (distance, a))
                    }) else {
                        break;
                    };
                    chosen.insert(a);
                    retained.add(a, b, route, search, group);
                    if retained.exhausted(b, search.options, work) {
                        break;
                    }
                }
            }
            if chosen.is_empty() {
                for &a in &set.definitions {
                    if work.posting_visits == search.options.max_posting_visits {
                        retained
                            .limit(b, "configuration.max_posting_visits (--max-posting-visits)");
                        break;
                    }
                    work.posting_visits += 1;
                    if retained.add(a, b, route, search, group) {
                        chosen.insert(a);
                    }
                    if chosen.len() == search.options.max_group_members {
                        break;
                    }
                }
            }
        }
        retained.note(b, group, set);
    }
}
