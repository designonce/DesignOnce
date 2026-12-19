/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Walk search from each opening start corner, self-crossing checks, and triple-point refinement.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::intersections;
use golf_core::intersect::Branch;
use golf_core::intersect::Stop;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::RemoveReason;
use super::closure::CandidateWalk;
use super::closure::KeptEdgeSegment;
use super::closure::KeptWalk;
use super::closure::OpeningProblem;
use super::closure::PRIO_AMBIGUOUS;
use super::closure::PRIO_DOES_NOT_CLOSE;
use super::closure::PRIO_NOT_EXTENDED;
use super::closure::PRIO_SUPPORT_PRUNED;
use super::closure::PRIO_TANGENT;
use super::closure::PRIO_WOULD_SHRINK;
use super::closure::SearchCaps;
use super::closure::SearchFailure;
use super::closure::StartCorner;
use super::closure::StepEndpoint;
use super::closure::TANGENT_ANGLE;
use super::closure::WalkStep;
use super::closure::expand_group_faces;
use super::closure::hit_kept_edge_faces;
use super::closure::point_in_box;
use super::closure::reason_priority;
use super::closure::search_limit_err;
use super::closure::surfaces_tangent_at;
use super::closure::two_point_aabb;
use super::combine::RebuildOutcome;
use super::combine::SolvedSupport;
use super::combine::SupportRebuildInput;
use super::combine::cluster_tolerance;
use super::edges::CurveSource;
use super::edges::PairCache;
use super::edges::TravelMeeting;
use super::edges::WalkCurve;
use super::side::SideCheck;
use super::side::backwards_meets_inside;
use super::side::side_of_travel_ok;
use super::surfaces::PreparedSurface;
use crate::OpError;

/// Progressive per-start expansion soft caps across deferred search rounds. Design values, not
/// rounding.
const DEFERRED_ROUND_CAPS: [usize; 3] = [32, 64, 128];

/// Fraction denominator limiting each deferred round's soft cap against `max_walk_expansions`.
/// Design value, not rounding.
const DEFERRED_ROUND_BUDGET_DIVISOR: usize = 4;

/// Multiplier on `max_walk_expansions` capping discarded expansions across soft-capped deferred
/// rounds and stale reopenings. Design value, not rounding.
const DEFERRED_RERUN_BUDGET_FACTOR: usize = 2;

/// Maximum Newton iterations refining a triple-surface crossing vertex.
const REFINE_STEPS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WalkCapKind {
    SoftExpansion,
    NeedsMoreSupport,
    HardLimit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DeferredAt {
    Expansion {
        support_version: u64,
        cap: usize,
        cands: usize,
    },
    StepOrCandidate {
        support_version: u64,
        cands: usize,
        cap_faces: Vec<FaceKey>,
    },
    WaitingForPending {
        state_version: u64,
    },
}

/// Ordered search stages for one start corner. Stages advance monotonically so every untried
/// fallback (inward shortening and coincident crossing separately) remains recoverable until
/// `Exhausted`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SearchStage {
    Primary,
    Inward,
    Coincident,
    Exhausted,
}

#[cfg(test)]
#[derive(Default, Debug)]
pub(super) struct WalkSearchTrace {
    /// When true, schedule unsolved starts strictly in their input index order rather than by
    /// remaining-starts-per-group heuristics, so tests can verify opposite schedules explicitly.
    pub(super) force_input_order: bool,
    /// Optional per-start initial `target_stage` overrides for control tests (e.g. forcing a
    /// start's `Inward` stage to run alongside `Primary` to verify `Ambiguous`).
    pub(super) force_target_stages: BTreeMap<usize, SearchStage>,
    /// Stages executed on each start index, in execution order.
    pub(super) stages_ran: Vec<Vec<SearchStage>>,
    /// Neighbour groups in the order they first completed all of their starts.
    pub(super) group_finish_order: Vec<FaceKey>,
    /// Final committed expansion total across starts at completion.
    pub(super) committed_expansions: usize,
    /// Total discarded expansions from soft-capped deferred rounds and stale reopenings.
    pub(super) discarded_expansions: usize,
}

fn initial_stage(start: &StartCorner) -> SearchStage {
    match start.walk_curve {
        KeptWalk::Ready(_) | KeptWalk::None => SearchStage::Primary,
        KeptWalk::Failed(_) => {
            if start.inward_walk_curve.is_some() {
                SearchStage::Inward
            } else {
                SearchStage::Coincident
            }
        }
    }
}

fn stage_after(start: &StartCorner, stage: SearchStage) -> SearchStage {
    match stage {
        SearchStage::Primary => {
            if start.inward_walk_curve.is_some() {
                SearchStage::Inward
            } else if matches!(start.walk_curve, KeptWalk::None) {
                SearchStage::Exhausted
            } else {
                SearchStage::Coincident
            }
        }
        SearchStage::Inward => SearchStage::Coincident,
        SearchStage::Coincident | SearchStage::Exhausted => SearchStage::Exhausted,
    }
}

/// Tracks start-corner search progress using one general rule so the closure does not depend on
/// start order:
///
/// 1. **Monotonic stage targets and raw candidate retention.** Each start `s` has a monotonically
///    non-decreasing `target_stage[s]` and retains all walks found across
///    `min_stage[s]..=ran_stage[s]` in `raw_candidates[s]`. Arc-consistency filtering always runs
///    on a working copy, so filtering never discards a walk permanently.
/// 2. **Stale invalidation across walk pruning and filter dependencies.** Whenever a search prunes
///    a geometrically valid step, crossing, or coincident neighbour against `SolvedSupport`, each
///    blocking group `g` is recorded in `pruned_groups[s]` with `group_growth_version[g]` at
///    search time. Whenever any group `h` advances a start's stage target or has a start
///    invalidated, `bump_group_growth` bumps `h` and transitively bumps every group `u` whose
///    candidates were filtered by `h` (`filter_missing_groups`), removing each bumped group from
///    `SolvedSupport`. Every start with cached stages (`ran_stage.is_some()`, whether solved or
///    waiting for an append) that pruned against a bumped group is invalidated to rerun fresh from
///    `min_stage` through its `target_stage`, moving its discarded expansions out of
///    `final_expansions` immediately. Starts deferred on `WaitingForPending` do not record
///    `pruned_groups` and rerun whenever `state_version` advances.
/// 3. **Targeted fallback expansion.** Whether a start comes back empty after support pruning or
///    arc-consistency empties solved starts, both paths follow the same rule: seed the blocking
///    closure over `pruned_groups` and `filter_missing_groups` from the blocking groups, expand
///    the untried starts in that closure, wait if nothing there can expand but a start in the
///    closure is still pending, and expand the emptied start's own stage only when nothing in the
///    closure can expand and nothing is pending. The closure visits every start in each reached
///    group on purpose (a conservative superset so a walk prune in one order matches a filter drop
///    in another). Unrelated starts outside the blocking closure never expand fallbacks.
/// 4. **Fixed-point refusal.** A refusal is final only when no start is stale and no targeted
///    expansion is pending in the blocking closure.
struct StartSearchTracker {
    raw_candidates: Vec<Vec<CandidateWalk>>,
    solved: Vec<bool>,
    /// Earliest stage that can still yield walks (skips stages that already returned empty with no
    /// support pruning and no recorded geometric failure).
    min_stage: Vec<SearchStage>,
    /// Highest stage this start is required to have searched up through.
    target_stage: Vec<SearchStage>,
    /// Highest stage currently included in `raw_candidates[s]`, or `None` when `s` needs a fresh
    /// run from `min_stage[s]`.
    ran_stage: Vec<Option<SearchStage>>,
    /// Solved groups whose `SolvedSupport` pruned a branch, crossing, or step while building
    /// `raw_candidates[s]`, mapped to each group's `group_growth_version` at the oldest search
    /// that pruned against it.
    pruned_groups: Vec<BTreeMap<FaceKey, u64>>,
    /// Groups whose missing reverse steps caused arc-consistency filtering to drop candidates from
    /// `raw_candidates[s]` in the latest rebuild.
    filter_missing_groups: Vec<BTreeSet<FaceKey>>,
    group_growth_version: BTreeMap<FaceKey, u64>,
    final_expansions: Vec<usize>,
    discarded_expansions: usize,
    last_deferred: Vec<Option<DeferredAt>>,
    start_failure: Vec<Option<SearchFailure>>,
    support: SolvedSupport,
    support_version: u64,
    /// Monotonic counter incremented whenever any start solves, expands, or invalidates, used to
    /// wake starts deferred on `WaitingForPending`.
    state_version: u64,
}

impl StartSearchTracker {
    fn new(problem: &OpeningProblem, cluster_tol: f64) -> Self {
        let n = problem.starts.len();
        let initial: Vec<SearchStage> = problem.starts.iter().map(initial_stage).collect();
        Self {
            raw_candidates: vec![Vec::new(); n],
            solved: vec![false; n],
            min_stage: initial.clone(),
            target_stage: initial,
            ran_stage: vec![None; n],
            pruned_groups: vec![BTreeMap::new(); n],
            filter_missing_groups: vec![BTreeSet::new(); n],
            group_growth_version: BTreeMap::new(),
            final_expansions: vec![0; n],
            discarded_expansions: 0,
            last_deferred: vec![None; n],
            start_failure: vec![None; n],
            support: SolvedSupport::empty(cluster_tol),
            support_version: 0,
            state_version: 0,
        }
    }

    fn has_untried_stage(&self, problem: &OpeningProblem, s: usize) -> bool {
        stage_after(&problem.starts[s], self.target_stage[s]) != SearchStage::Exhausted
    }

    fn has_untried(&self, problem: &OpeningProblem) -> Vec<bool> {
        (0..self.solved.len())
            .map(|s| self.has_untried_stage(problem, s))
            .collect()
    }

    fn group_version(&self, group: FaceKey) -> u64 {
        self.group_growth_version.get(&group).copied().unwrap_or(0)
    }

    /// Advances `group_growth_version` for `root_group` and transitively for every group whose
    /// filtered `SolvedSupport` depended on it (`filter_missing_groups`), visiting each group at
    /// most once per call and removing bumped groups from `self.support`.
    fn bump_group_growth(&mut self, problem: &OpeningProblem, root_group: FaceKey) {
        let mut visited: BTreeSet<FaceKey> = BTreeSet::new();
        let mut queue: Vec<FaceKey> = vec![root_group];
        visited.insert(root_group);
        while let Some(group) = queue.pop() {
            let ver = self.group_growth_version.entry(group).or_insert(0);
            *ver += 1;
            if self.support.remove_group(group) {
                self.support_version += 1;
            }
            self.state_version += 1;
            for (u, missing) in self.filter_missing_groups.iter().enumerate() {
                if missing.contains(&group) {
                    let u_group = problem.starts[u].group;
                    if visited.insert(u_group) {
                        queue.push(u_group);
                    }
                }
            }
        }
    }

    fn record_pruned_groups(
        &mut self,
        start_index: usize,
        groups: BTreeSet<FaceKey>,
        replace: bool,
    ) {
        if replace {
            self.pruned_groups[start_index].clear();
        }
        for g in groups {
            let ver = self.group_version(g);
            self.pruned_groups[start_index].entry(g).or_insert(ver);
        }
    }

    fn is_stale(&self, s: usize) -> bool {
        self.ran_stage[s].is_some()
            && self.pruned_groups[s]
                .iter()
                .any(|(&g, &ver)| self.group_version(g) > ver)
    }

    /// Invalidates every start — solved or waiting — whose cached candidates had steps pruned
    /// against a group whose support has since grown or relaxed, cascading until a fixed point.
    fn invalidate_stale_starts(&mut self, problem: &OpeningProblem) {
        loop {
            let mut changed = false;
            for p in 0..self.solved.len() {
                if !self.is_stale(p) {
                    continue;
                }
                self.discarded_expansions += self.final_expansions[p];
                self.final_expansions[p] = 0;
                self.solved[p] = false;
                self.ran_stage[p] = None;
                self.raw_candidates[p].clear();
                self.pruned_groups[p].clear();
                // Waiting starts keep `filter_missing_groups[p]` until the next `Ready` rebuild;
                // a larger dependency set can only trigger extra bumps, which is safe.
                self.last_deferred[p] = None;
                self.start_failure[p] = None;
                self.bump_group_growth(problem, problem.starts[p].group);
                changed = true;
            }
            if !changed {
                break;
            }
        }
    }

    /// Advances `target_stage[s]` by one fallback stage while keeping `s`'s existing candidates
    /// and their committed expansion count intact, then invalidates any starts pruned against
    /// `s`'s group (or any group whose filtered support depended on it).
    fn expand_stage(&mut self, problem: &OpeningProblem, s: usize) {
        let next = stage_after(&problem.starts[s], self.target_stage[s]);
        if next == SearchStage::Exhausted {
            return;
        }
        self.target_stage[s] = next;
        self.solved[s] = false;
        self.last_deferred[s] = None;
        self.bump_group_growth(problem, problem.starts[s].group);
        self.invalidate_stale_starts(problem);
    }

    /// Follows `pruned_groups` and `filter_missing_groups` from `seed_groups` and returns
    /// `(untried_solved_to_expand, has_pending_in_closure)`. Starts outside this closure never
    /// blocked the failed start and are never expanded.
    fn untried_in_blocking_closure(
        &self,
        problem: &OpeningProblem,
        starts_by_group: &BTreeMap<FaceKey, Vec<usize>>,
        seed_groups: impl IntoIterator<Item = FaceKey>,
        exclude_start: Option<usize>,
    ) -> (Vec<usize>, bool) {
        let mut visited_groups: BTreeSet<FaceKey> = BTreeSet::new();
        let mut queue: Vec<FaceKey> = Vec::new();
        for g in seed_groups {
            if visited_groups.insert(g) {
                queue.push(g);
            }
        }
        let mut targets: BTreeSet<usize> = BTreeSet::new();
        let mut has_pending = false;
        while let Some(g) = queue.pop() {
            let Some(starts) = starts_by_group.get(&g) else {
                continue;
            };
            for &u in starts {
                if !self.solved[u] {
                    if Some(u) != exclude_start {
                        has_pending = true;
                    }
                } else if self.has_untried_stage(problem, u) {
                    targets.insert(u);
                }
                for &dep in self.pruned_groups[u]
                    .keys()
                    .chain(self.filter_missing_groups[u].iter())
                {
                    if visited_groups.insert(dep) {
                        queue.push(dep);
                    }
                }
            }
        }
        (targets.into_iter().collect(), has_pending)
    }

    fn update_support(&mut self, next: SolvedSupport) {
        if !self.support.same_support(&next) {
            self.support_version += 1;
        }
        self.support = next;
    }

    fn rebuild_support(
        &mut self,
        problem: &OpeningProblem,
        starts_by_group: &BTreeMap<FaceKey, Vec<usize>>,
        whole_loop_groups: &BTreeSet<FaceKey>,
        check_all_non_whole_loop: bool,
        cluster_tol: f64,
    ) -> Result<(), OpError> {
        loop {
            let has_untried = self.has_untried(problem);
            let check_all = check_all_non_whole_loop && self.solved.iter().all(|&ok| ok);
            match SolvedSupport::rebuild(&SupportRebuildInput {
                problem,
                raw_candidates: &self.raw_candidates,
                solved: &self.solved,
                starts_by_group,
                whole_loop_groups,
                has_untried: &has_untried,
                check_all_non_whole_loop: check_all,
                cluster_tol,
            })? {
                RebuildOutcome::Ready {
                    support,
                    filter_missing_groups,
                } => {
                    self.filter_missing_groups = filter_missing_groups;
                    self.update_support(support);
                    return Ok(());
                }
                RebuildOutcome::Emptied {
                    untried,
                    tried,
                    filter_missing_groups,
                } => {
                    // Merge rather than overwrite so filter dependencies of the still-active
                    // `self.support` remain visible to `bump_group_growth` while expanding.
                    for (slot, extra) in self
                        .filter_missing_groups
                        .iter_mut()
                        .zip(filter_missing_groups)
                    {
                        slot.extend(extra);
                    }
                    // Follow the same rule as the walk-pruned path: seed the blocking closure from
                    // the emptied starts' blocking groups, expand untried starts in that closure
                    // first, wait if a blocker is still pending, and expand the emptied starts'
                    // own stages only when nothing in the closure can expand and nothing is
                    // pending.
                    let mut seed_groups: BTreeSet<FaceKey> = BTreeSet::new();
                    for &s in &untried {
                        seed_groups.extend(self.pruned_groups[s].keys().copied());
                        seed_groups.extend(self.filter_missing_groups[s].iter().copied());
                    }
                    for &(s, other_face) in &tried {
                        seed_groups.insert(other_face);
                        seed_groups.extend(self.pruned_groups[s].keys().copied());
                        seed_groups.extend(self.filter_missing_groups[s].iter().copied());
                    }
                    let (mut to_expand, has_pending) = self.untried_in_blocking_closure(
                        problem,
                        starts_by_group,
                        seed_groups,
                        None,
                    );
                    // Exclude the emptied untried starts themselves (matching `exclude_start` on
                    // the walk-pruned path where the running start is unsolved) so mutual pruning
                    // expands blockers first and only expands emptied starts in the fallback step
                    // below.
                    to_expand.retain(|s| !untried.contains(s));
                    if !to_expand.is_empty() {
                        for s in to_expand {
                            self.expand_stage(problem, s);
                        }
                        continue;
                    }
                    if has_pending {
                        return Ok(());
                    }
                    if !untried.is_empty() {
                        for s in untried {
                            self.expand_stage(problem, s);
                        }
                        continue;
                    }
                    let mut iter = tried.into_iter();
                    if let Some((first_s, first_other)) = iter.next() {
                        let mut best = SearchFailure::new(
                            PRIO_DOES_NOT_CLOSE,
                            RemoveReason::DoesNotClose,
                            expand_group_faces(
                                problem,
                                [problem.starts[first_s].group, first_other],
                            ),
                        );
                        if let Some(f) = &self.start_failure[first_s] {
                            best.replace_if_higher(f.clone());
                        }
                        for (s, other_face) in iter {
                            if let Some(f) = &self.start_failure[s] {
                                best.replace_if_higher(f.clone());
                            }
                            best.replace_if_higher(SearchFailure::new(
                                PRIO_DOES_NOT_CLOSE,
                                RemoveReason::DoesNotClose,
                                expand_group_faces(problem, [problem.starts[s].group, other_face]),
                            ));
                        }
                        return Err(best.error);
                    }
                    return Ok(());
                }
            }
        }
    }
}

pub(super) fn search_all_starts<F: Fn(FaceKey, Point3) -> bool>(
    problem: &OpeningProblem,
    contains_point: &F,
    whole_loop_groups: &BTreeSet<FaceKey>,
    cache: &mut PairCache,
    caps: SearchCaps,
    #[cfg(test)] mut trace: Option<&mut WalkSearchTrace>,
) -> Result<Vec<Vec<CandidateWalk>>, OpError> {
    let mut starts_by_group: BTreeMap<FaceKey, Vec<usize>> = BTreeMap::new();
    for (idx, start) in problem.starts.iter().enumerate() {
        starts_by_group.entry(start.group).or_default().push(idx);
    }
    #[cfg(test)]
    if let Some(t) = trace.as_deref_mut() {
        t.stages_ran = vec![Vec::new(); problem.starts.len()];
        t.group_finish_order.clear();
    }
    let cluster_tol = cluster_tolerance(problem);
    let max_discarded_expansions = DEFERRED_RERUN_BUDGET_FACTOR * caps.max_walk_expansions;
    let mut tracker = StartSearchTracker::new(problem, cluster_tol);
    #[cfg(test)]
    if let Some(t) = trace.as_deref() {
        for (&idx, &stage) in &t.force_target_stages {
            if idx < tracker.target_stage.len() {
                tracker.target_stage[idx] = tracker.target_stage[idx].max(stage);
            }
        }
    }
    let mut final_budget_pass = problem.starts.len() <= 1;
    let mut cap_idx = 0usize;

    while tracker.solved.iter().any(|&ok| !ok) {
        let remaining_starts = tracker.solved.iter().filter(|&&ok| !ok).count();
        let soft_exp = if final_budget_pass
            || remaining_starts <= 1
            || tracker.discarded_expansions >= caps.max_walk_expansions
        {
            usize::MAX
        } else {
            let base = DEFERRED_ROUND_CAPS[cap_idx.min(DEFERRED_ROUND_CAPS.len() - 1)];
            let share = (caps.max_walk_expansions / DEFERRED_ROUND_BUDGET_DIVISOR).max(1);
            base.min(share)
        };
        let mut progress = false;
        let mut first_deferred: Option<(usize, Vec<FaceKey>)> = None;

        // Try starts with fewer candidates seen so far first, preferring groups with only one
        // unsolved start left (so solving them immediately expands `SolvedSupport`), then starts
        // touching an already-solved neighbour, breaking ties by fewest overlapping reach boxes.
        let mut order: Vec<usize> = (0..problem.starts.len())
            .filter(|&i| !tracker.solved[i])
            .collect();
        #[cfg(test)]
        let force_input_order = trace.as_deref().is_some_and(|t| t.force_input_order);
        #[cfg(not(test))]
        let force_input_order = false;
        if !force_input_order {
            order.sort_by_key(|&i| {
                let start = &problem.starts[i];
                let prev_cands = match &tracker.last_deferred[i] {
                    Some(DeferredAt::Expansion { cands, .. })
                    | Some(DeferredAt::StepOrCandidate { cands, .. }) => *cands,
                    Some(DeferredAt::WaitingForPending { .. }) | None => 0,
                };
                let rem_in_group = starts_by_group.get(&start.group).map_or(1usize, |starts| {
                    starts.iter().filter(|&&s| !tracker.solved[s]).count()
                });
                let prio = if tracker.support.solved_groups.contains(&start.other_group) {
                    0u8
                } else if problem.ends.iter().any(|e| {
                    e.group == start.group && tracker.support.solved_groups.contains(&e.other_group)
                }) {
                    1u8
                } else {
                    2u8
                };
                let overlap = problem
                    .group_reach_boxes
                    .get(&start.group)
                    .filter(|b| !b.is_empty())
                    .map_or(0usize, |my_boxes| {
                        problem
                            .groups
                            .iter()
                            .filter(|&&h| {
                                h != start.group
                                    && problem.group_reach_boxes.get(&h).is_none_or(|hb| {
                                        hb.is_empty()
                                            || my_boxes
                                                .iter()
                                                .any(|a| hb.iter().any(|b| a.overlaps(b)))
                                    })
                            })
                            .count()
                    });
                (prev_cands, rem_in_group, prio, overlap, i)
            });
        }

        for start_index in order {
            if tracker.solved[start_index] {
                continue;
            }
            if tracker.discarded_expansions > max_discarded_expansions {
                let cap_faces = first_deferred
                    .map(|(_, f)| f)
                    .unwrap_or_else(|| expand_group_faces(problem, problem.groups.iter().copied()));
                return Err(search_limit_err(cap_faces));
            }
            let start = &problem.starts[start_index];
            let committed_exp: usize = tracker.final_expansions.iter().sum();
            let global_left = caps.max_walk_expansions.saturating_sub(committed_exp);
            let is_soft_cap = soft_exp < global_left;
            let run_exp_cap = soft_exp.min(global_left);
            match &tracker.last_deferred[start_index] {
                Some(DeferredAt::Expansion {
                    support_version,
                    cap,
                    ..
                }) if tracker.support_version == *support_version
                    && run_exp_cap <= *cap
                    && !final_budget_pass =>
                {
                    continue;
                }
                Some(DeferredAt::StepOrCandidate {
                    support_version, ..
                }) if tracker.support_version == *support_version => {
                    continue;
                }
                Some(DeferredAt::WaitingForPending { state_version })
                    if tracker.state_version == *state_version =>
                {
                    continue;
                }
                _ => {}
            }
            let kept_candidates = if tracker.ran_stage[start_index].is_some() {
                tracker.raw_candidates[start_index].len()
            } else {
                0
            };
            let run_caps = SearchCaps {
                max_walk_expansions: run_exp_cap,
                max_candidate_walks: caps.max_candidate_walks.saturating_sub(kept_candidates),
                ..caps
            };
            let ctx = WalkSearchCtx {
                problem,
                contains_point,
                whole_loop_groups,
                caps: run_caps,
                is_soft_cap,
                support: &tracker.support,
            };
            let mut start_exp = 0usize;
            let mut start_cap_kind: Option<WalkCapKind> = None;
            let mut start_cap_faces: Vec<FaceKey> = Vec::new();
            let mut start_pruned_groups: BTreeSet<FaceKey> = BTreeSet::new();
            let mut state = WalkSearchState {
                cache,
                visited: Vec::new(),
                steps: Vec::new(),
                candidates: Vec::new(),
                failure: None,
                expansions: &mut start_exp,
                cap_kind: &mut start_cap_kind,
                cap_faces: &mut start_cap_faces,
                pruned_groups: &mut start_pruned_groups,
            };

            if let KeptWalk::Failed(OpError::RemoveFailed { reason, faces }) = &start.walk_curve {
                SearchFailure::record(
                    &mut state.failure,
                    reason_priority(*reason),
                    *reason,
                    faces.clone(),
                );
            }

            let prev_ran = tracker.ran_stage[start_index];
            let target = tracker.target_stage[start_index];
            let mut new_min_stage = tracker.min_stage[start_index];
            let mut still_unpruned_empty = prev_ran.is_none();
            let mut stage = match prev_ran {
                None => new_min_stage,
                Some(ran) => stage_after(start, ran),
            };
            let mut last_ran = prev_ran.unwrap_or(new_min_stage);

            while stage != SearchStage::Exhausted
                && state.cap_kind.is_none()
                && (stage <= target
                    || (prev_ran.is_none()
                        && state.candidates.is_empty()
                        && state.pruned_groups.is_empty()))
            {
                #[cfg(test)]
                if let Some(t) = trace.as_deref_mut() {
                    t.stages_ran[start_index].push(stage);
                }
                run_start_stage(&ctx, start_index, start, stage, &mut state)?;
                last_ran = stage;
                let next_stage = stage_after(start, stage);
                if still_unpruned_empty
                    && state.candidates.is_empty()
                    && state.pruned_groups.is_empty()
                    && state.failure.is_none()
                    && state.cap_kind.is_none()
                {
                    new_min_stage = next_stage;
                } else {
                    still_unpruned_empty = false;
                }
                stage = next_stage;
            }

            let WalkSearchState {
                candidates,
                failure,
                ..
            } = state;
            match start_cap_kind {
                Some(WalkCapKind::SoftExpansion) => {
                    tracker.discarded_expansions += start_exp;
                    tracker.last_deferred[start_index] = Some(DeferredAt::Expansion {
                        support_version: tracker.support_version,
                        cap: run_exp_cap,
                        cands: candidates.len(),
                    });
                    if first_deferred.is_none() {
                        first_deferred = Some((start_index, start_cap_faces));
                    }
                    continue;
                }
                Some(WalkCapKind::NeedsMoreSupport) => {
                    tracker.discarded_expansions += start_exp;
                    tracker.last_deferred[start_index] = Some(DeferredAt::StepOrCandidate {
                        support_version: tracker.support_version,
                        cands: candidates.len(),
                        cap_faces: start_cap_faces.clone(),
                    });
                    if first_deferred.is_none() {
                        first_deferred = Some((start_index, start_cap_faces));
                    }
                    continue;
                }
                Some(WalkCapKind::HardLimit) => {
                    return Err(search_limit_err(start_cap_faces));
                }
                None => {}
            }

            if prev_ran.is_none() {
                tracker.min_stage[start_index] = new_min_stage;
            }

            if candidates.is_empty() {
                // If support pruning dropped walks on this start, expand only starts inside the
                // blocking closure over `pruned_groups` and `filter_missing_groups` before
                // refusing. Unrelated starts outside the closure never expand.
                if !start_pruned_groups.is_empty() {
                    let (to_expand, has_pending) = tracker.untried_in_blocking_closure(
                        problem,
                        &starts_by_group,
                        start_pruned_groups.iter().copied(),
                        Some(start_index),
                    );
                    if !to_expand.is_empty() {
                        tracker.discarded_expansions += start_exp;
                        for u in to_expand {
                            tracker.expand_stage(problem, u);
                        }
                        tracker.rebuild_support(
                            problem,
                            &starts_by_group,
                            whole_loop_groups,
                            false,
                            cluster_tol,
                        )?;
                        tracker.last_deferred[start_index] = None;
                        progress = true;
                        continue;
                    }
                    if has_pending {
                        tracker.discarded_expansions += start_exp;
                        tracker.last_deferred[start_index] = Some(DeferredAt::WaitingForPending {
                            state_version: tracker.state_version,
                        });
                        if let Some(f) = failure {
                            match &mut tracker.start_failure[start_index] {
                                Some(prev) if prev_ran.is_some() => prev.replace_if_higher(f),
                                slot => *slot = Some(f),
                            }
                        } else if prev_ran.is_none() {
                            tracker.start_failure[start_index] = None;
                        }
                        continue;
                    }
                }
                if prev_ran.is_none() {
                    tracker.target_stage[start_index] =
                        tracker.target_stage[start_index].max(last_ran);
                    if tracker.has_untried_stage(problem, start_index) {
                        tracker.discarded_expansions += start_exp;
                        tracker.expand_stage(problem, start_index);
                        tracker.rebuild_support(
                            problem,
                            &starts_by_group,
                            whole_loop_groups,
                            false,
                            cluster_tol,
                        )?;
                        tracker.last_deferred[start_index] = None;
                        progress = true;
                        continue;
                    }
                    return Err(match failure {
                        Some(f) => f.error,
                        None => OpError::RemoveFailed {
                            reason: RemoveReason::DoesNotClose,
                            faces: expand_group_faces(problem, [start.group, start.other_group]),
                        },
                    });
                }
                // Appending later stages found no new walks; commit the completed stage and let
                // `rebuild_support` re-evaluate.
                tracker.record_pruned_groups(start_index, start_pruned_groups, false);
                tracker.ran_stage[start_index] = Some(last_ran);
                tracker.target_stage[start_index] = tracker.target_stage[start_index].max(last_ran);
                tracker.final_expansions[start_index] += start_exp;
                tracker.solved[start_index] = true;
                tracker.state_version += 1;
                if let Some(f) = failure {
                    match &mut tracker.start_failure[start_index] {
                        Some(prev) => prev.replace_if_higher(f),
                        slot @ None => *slot = Some(f),
                    }
                }
                progress = true;
                tracker.rebuild_support(
                    problem,
                    &starts_by_group,
                    whole_loop_groups,
                    false,
                    cluster_tol,
                )?;
                continue;
            }

            if prev_ran.is_some() {
                tracker.raw_candidates[start_index].extend(candidates);
                tracker.record_pruned_groups(start_index, start_pruned_groups, false);
                tracker.final_expansions[start_index] += start_exp;
            } else {
                tracker.raw_candidates[start_index] = candidates;
                tracker.record_pruned_groups(start_index, start_pruned_groups, true);
                tracker.final_expansions[start_index] = start_exp;
            }
            tracker.ran_stage[start_index] = Some(last_ran);
            tracker.target_stage[start_index] = tracker.target_stage[start_index].max(last_ran);
            tracker.solved[start_index] = true;
            tracker.state_version += 1;
            if prev_ran.is_some() {
                if let Some(f) = failure {
                    match &mut tracker.start_failure[start_index] {
                        Some(prev) => prev.replace_if_higher(f),
                        slot @ None => *slot = Some(f),
                    }
                }
            } else {
                tracker.start_failure[start_index] = failure;
            }
            progress = true;

            let group_done = !whole_loop_groups.contains(&start.group)
                && starts_by_group
                    .get(&start.group)
                    .is_some_and(|starts| starts.iter().all(|&s| tracker.solved[s]));
            if group_done {
                #[cfg(test)]
                if let Some(t) = trace.as_deref_mut()
                    && !t.group_finish_order.contains(&start.group)
                {
                    t.group_finish_order.push(start.group);
                }
                tracker.rebuild_support(
                    problem,
                    &starts_by_group,
                    whole_loop_groups,
                    false,
                    cluster_tol,
                )?;
            }
        }

        if tracker.solved.iter().all(|&ok| ok) {
            tracker.rebuild_support(
                problem,
                &starts_by_group,
                whole_loop_groups,
                true,
                cluster_tol,
            )?;
            if tracker.solved.iter().all(|&ok| ok) {
                break;
            }
            continue;
        }
        let committed_exp: usize = tracker.final_expansions.iter().sum();
        if committed_exp > caps.max_walk_expansions
            || tracker.discarded_expansions > max_discarded_expansions
        {
            let cap_faces = first_deferred
                .map(|(_, f)| f)
                .unwrap_or_else(|| expand_group_faces(problem, problem.groups.iter().copied()));
            return Err(search_limit_err(cap_faces));
        }
        if progress {
            continue;
        }
        let any_needs_more_expansions = (0..problem.starts.len()).any(|i| {
            !tracker.solved[i]
                && !matches!(
                    tracker.last_deferred[i],
                    Some(DeferredAt::StepOrCandidate {
                        support_version, ..
                    }) if support_version == tracker.support_version
                )
                && !matches!(
                    tracker.last_deferred[i],
                    Some(DeferredAt::WaitingForPending { state_version })
                        if state_version == tracker.state_version
                )
        });
        if !final_budget_pass && soft_exp < usize::MAX && any_needs_more_expansions {
            if cap_idx + 1 < DEFERRED_ROUND_CAPS.len() {
                cap_idx += 1;
            } else {
                final_budget_pass = true;
            }
            continue;
        }
        if let Some((_, cap_faces)) = first_deferred {
            return Err(search_limit_err(cap_faces));
        }
        if let Some(cap_faces) = (0..problem.starts.len()).find_map(|i| {
            (!tracker.solved[i])
                .then(|| match &tracker.last_deferred[i] {
                    Some(DeferredAt::StepOrCandidate { cap_faces, .. }) => Some(cap_faces.clone()),
                    _ => None,
                })
                .flatten()
        }) {
            return Err(search_limit_err(cap_faces));
        }
        if let Some(i) = (0..problem.starts.len()).find(|&i| !tracker.solved[i]) {
            let start = &problem.starts[i];
            return Err(match tracker.start_failure[i].take() {
                Some(f) => f.error,
                None => OpError::RemoveFailed {
                    reason: RemoveReason::DoesNotClose,
                    faces: expand_group_faces(problem, [start.group, start.other_group]),
                },
            });
        }
        let cap_faces = expand_group_faces(problem, problem.groups.iter().copied());
        return Err(search_limit_err(cap_faces));
    }

    debug_assert!(tracker.solved.iter().all(|&ok| ok));

    #[cfg(test)]
    if let Some(t) = trace {
        t.committed_expansions = tracker.final_expansions.iter().sum();
        t.discarded_expansions = tracker.discarded_expansions;
    }

    Ok(tracker.raw_candidates)
}

fn run_start_stage(
    ctx: &WalkSearchCtx<'_, impl Fn(FaceKey, Point3) -> bool>,
    start_index: usize,
    start: &StartCorner,
    stage: SearchStage,
    state: &mut WalkSearchState<'_>,
) -> Result<(), OpError> {
    match stage {
        SearchStage::Primary => run_primary_stage(ctx, start_index, start, state),
        SearchStage::Inward => {
            let start_kept_edge_end = match &start.walk_curve {
                KeptWalk::Ready(wc) => start.kept_edge_end.or(Some(wc.sign > 0.)),
                _ => start.kept_edge_end,
            };
            if let Some(inward) = &start.inward_walk_curve {
                walk_dfs(
                    ctx,
                    WalkFrame {
                        start_index,
                        group: start.group,
                        other_group: start.other_group,
                        start_endpoint: StepEndpoint::Existing(start.vertex),
                        start_point: start.position,
                        start_kept_edge: start.kept_edge,
                        start_kept_edge_end,
                        curve: inward.clone(),
                        is_continued_kept: true,
                        shortens_kept: true,
                        outward_periodic_limit: None,
                        from_coincident_start: false,
                    },
                    state,
                )?;
            }
            Ok(())
        }
        SearchStage::Coincident => try_start_at_coincident_crossing(ctx, start_index, start, state),
        SearchStage::Exhausted => Ok(()),
    }
}

fn run_primary_stage(
    ctx: &WalkSearchCtx<'_, impl Fn(FaceKey, Point3) -> bool>,
    start_index: usize,
    start: &StartCorner,
    state: &mut WalkSearchState<'_>,
) -> Result<(), OpError> {
    let problem = ctx.problem;
    match &start.walk_curve {
        KeptWalk::Ready(wc) => {
            let start_kept_edge_end = start.kept_edge_end.or(Some(wc.sign > 0.));
            walk_dfs(
                ctx,
                WalkFrame {
                    start_index,
                    group: start.group,
                    other_group: start.other_group,
                    start_endpoint: StepEndpoint::Existing(start.vertex),
                    start_point: start.position,
                    start_kept_edge: start.kept_edge,
                    start_kept_edge_end,
                    curve: wc.clone(),
                    is_continued_kept: true,
                    shortens_kept: false,
                    outward_periodic_limit: start.outward_periodic_limit,
                    from_coincident_start: false,
                },
                state,
            )?;
        }
        KeptWalk::Failed(_) => {}
        KeptWalk::None => {
            // Four-face corner: `group` and `other_group` share no kept edge at `start.vertex`,
            // so start directly along an intersection branch between them passing through it.
            let surf_f =
                problem
                    .surfaces
                    .get(&start.group)
                    .ok_or_else(|| OpError::RemoveFailed {
                        reason: RemoveReason::NotExtended,
                        faces: expand_group_faces(problem, [start.group]),
                    })?;
            let surf_g =
                problem
                    .surfaces
                    .get(&start.other_group)
                    .ok_or_else(|| OpError::RemoveFailed {
                        reason: RemoveReason::NotExtended,
                        faces: expand_group_faces(problem, [start.other_group]),
                    })?;
            let pair_tol = problem
                .tolerance
                .max(surf_f.tolerance)
                .max(surf_g.tolerance);
            if surfaces_tangent_at(
                &surf_f.surface,
                surf_f.same_sense,
                &surf_g.surface,
                surf_g.same_sense,
                start.position,
            ) {
                SearchFailure::record(
                    &mut state.failure,
                    PRIO_TANGENT,
                    RemoveReason::Tangent,
                    expand_group_faces(problem, [start.group, start.other_group]),
                );
            } else {
                let hit = match state
                    .cache
                    .get(start.group, start.other_group, surf_f, surf_g)
                {
                    Ok(hit) => Some(hit.clone()),
                    Err(OpError::RemoveFailed { reason, faces }) => {
                        SearchFailure::record(&mut state.failure, PRIO_NOT_EXTENDED, reason, faces);
                        None
                    }
                    Err(err) => return Err(err),
                };
                if let Some(hit) = hit
                    && !hit.coincident
                {
                    for (branch_idx, branch) in hit.branches.iter().enumerate() {
                        if let Branch::Points { stopped, .. } = branch
                            && stopped.iter().any(Stop::short)
                        {
                            SearchFailure::record(
                                &mut state.failure,
                                PRIO_NOT_EXTENDED,
                                RemoveReason::NotExtended,
                                expand_group_faces(problem, [start.group, start.other_group]),
                            );
                            continue;
                        }
                        for sign in [1., -1.] {
                            let Some(wc) = WalkCurve::from_branch(
                                branch,
                                [&surf_f.surface, &surf_g.surface],
                                [start.group, start.other_group],
                                &problem.search_box,
                                start.position,
                                sign,
                                pair_tol,
                            )?
                            else {
                                continue;
                            };
                            if let Some(t_out) = wc.tangent_at_travel(0.)
                                && !side_of_travel_ok(
                                    problem,
                                    &SideCheck {
                                        group: start.group,
                                        surface: surf_f,
                                        point: start.position,
                                        curve: &wc,
                                        tangent: t_out,
                                        at_original_boundary: true,
                                        tolerance: pair_tol,
                                    },
                                    ctx.contains_point,
                                )
                            {
                                continue;
                            }
                            let visited_state = (start.other_group, branch_idx, sign > 0.);
                            state.visited.push(visited_state);
                            walk_dfs(
                                ctx,
                                WalkFrame {
                                    start_index,
                                    group: start.group,
                                    other_group: start.other_group,
                                    start_endpoint: StepEndpoint::Existing(start.vertex),
                                    start_point: start.position,
                                    start_kept_edge: None,
                                    start_kept_edge_end: None,
                                    curve: wc,
                                    is_continued_kept: false,
                                    shortens_kept: false,
                                    outward_periodic_limit: None,
                                    from_coincident_start: false,
                                },
                                state,
                            )?;
                            state.visited.pop();
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

struct WalkSearchCtx<'a, F> {
    problem: &'a OpeningProblem,
    contains_point: &'a F,
    whole_loop_groups: &'a BTreeSet<FaceKey>,
    caps: SearchCaps,
    is_soft_cap: bool,
    support: &'a SolvedSupport,
}

struct WalkSearchState<'a> {
    cache: &'a mut PairCache,
    visited: Vec<(FaceKey, usize, bool)>,
    steps: Vec<WalkStep>,
    candidates: Vec<CandidateWalk>,
    failure: Option<SearchFailure>,
    expansions: &'a mut usize,
    cap_kind: &'a mut Option<WalkCapKind>,
    cap_faces: &'a mut Vec<FaceKey>,
    pruned_groups: &'a mut BTreeSet<FaceKey>,
}

struct CrossingHit<'a> {
    surf_f: &'a PreparedSurface,
    surf_h: &'a PreparedSurface,
    h: FaceKey,
    travel: f64,
    mid_point: Point3,
    refined: Point3,
    h_tol: f64,
}

/// When a third neighbour surface passes within tolerance of a start corner `V`, its crossing with
/// the kept edge lies at `V` itself: branch directly from `Existing(V)` onto `(group, h)` without
/// moving `V` or changing the kept edge.
fn try_start_at_coincident_crossing(
    ctx: &WalkSearchCtx<'_, impl Fn(FaceKey, Point3) -> bool>,
    start_index: usize,
    start: &StartCorner,
    state: &mut WalkSearchState<'_>,
) -> Result<(), OpError> {
    let problem = ctx.problem;
    let Some(surf_f) = problem.surfaces.get(&start.group) else {
        return Ok(());
    };
    let Some(surf_g) = problem.surfaces.get(&start.other_group) else {
        return Ok(());
    };
    let base_tol = problem
        .tolerance
        .max(surf_f.tolerance)
        .max(surf_g.tolerance);
    for &h in &problem.groups {
        if state.cap_kind.is_some() {
            return Ok(());
        }
        if h == start.group || h == start.other_group {
            continue;
        }
        let Some(surf_h) = problem.surfaces.get(&h) else {
            continue;
        };
        if surf_h
            .surface
            .as_ref()
            .same_geometry(&surf_f.surface.as_ref())
            || surf_h
                .surface
                .as_ref()
                .same_geometry(&surf_g.surface.as_ref())
        {
            continue;
        }
        let h_tol = base_tol.max(surf_h.tolerance);
        let Ok(uv_h) = surf_h.surface.project(&start.position, None) else {
            continue;
        };
        if (surf_h.surface.point(uv_h) - start.position).length() > h_tol {
            continue;
        }
        if surfaces_tangent_at(
            &surf_f.surface,
            surf_f.same_sense,
            &surf_h.surface,
            surf_h.same_sense,
            start.position,
        ) {
            continue;
        }
        if !ctx.support.group_can_meet(h, start.group) {
            state.pruned_groups.insert(h);
            continue;
        }
        let hit = match state.cache.get(start.group, h, surf_f, surf_h) {
            Ok(hit) => hit.clone(),
            Err(OpError::RemoveFailed { .. }) => continue,
            Err(err) => return Err(err),
        };
        if hit.coincident {
            continue;
        }
        for (branch_idx, branch) in hit.branches.iter().enumerate() {
            if let Branch::Points { stopped, .. } = branch
                && stopped.iter().any(Stop::short)
            {
                continue;
            }
            for sign in [1., -1.] {
                let Some(wc) = WalkCurve::from_branch(
                    branch,
                    [&surf_f.surface, &surf_h.surface],
                    [start.group, h],
                    &problem.search_box,
                    start.position,
                    sign,
                    h_tol,
                )?
                else {
                    continue;
                };
                if let Some(t_out) = wc.tangent_at_travel(0.)
                    && !side_of_travel_ok(
                        problem,
                        &SideCheck {
                            group: start.group,
                            surface: surf_f,
                            point: start.position,
                            curve: &wc,
                            tangent: t_out,
                            at_original_boundary: true,
                            tolerance: h_tol,
                        },
                        ctx.contains_point,
                    )
                {
                    continue;
                }
                let visited_state = (h, branch_idx, sign > 0.);
                state.visited.push(visited_state);
                walk_dfs(
                    ctx,
                    WalkFrame {
                        start_index,
                        group: start.group,
                        other_group: h,
                        start_endpoint: StepEndpoint::Existing(start.vertex),
                        start_point: start.position,
                        start_kept_edge: None,
                        start_kept_edge_end: None,
                        curve: wc,
                        is_continued_kept: false,
                        shortens_kept: false,
                        outward_periodic_limit: None,
                        from_coincident_start: true,
                    },
                    state,
                )?;
                state.visited.pop();
            }
        }
    }
    Ok(())
}

pub(super) struct WalkFrame {
    start_index: usize,
    pub(super) group: FaceKey,
    pub(super) other_group: FaceKey,
    start_endpoint: StepEndpoint,
    start_point: Point3,
    start_kept_edge: Option<EdgeKey>,
    start_kept_edge_end: Option<bool>,
    pub(super) curve: WalkCurve,
    is_continued_kept: bool,
    shortens_kept: bool,
    /// For an outward continuation of a periodic kept edge, the travel distance along `curve`
    /// (in `curve`'s own parameter units) from `start_u` to the edge's far vertex, preventing
    /// crossings that re-enter the kept edge's interior.
    outward_periodic_limit: Option<f64>,
    /// Whether this frame was launched directly from an unmoved corner vertex by
    /// `try_start_at_coincident_crossing`.
    from_coincident_start: bool,
}

#[derive(Clone, Copy, Debug)]
enum WalkEvent {
    Target {
        travel: f64,
        end_index: usize,
    },
    Crossing {
        travel: f64,
        point: Point3,
        surface_group: FaceKey,
    },
    Stretch {
        travel: f64,
        surface_group: FaceKey,
    },
}

impl WalkEvent {
    fn travel(&self) -> f64 {
        match self {
            WalkEvent::Target { travel, .. } => *travel,
            WalkEvent::Crossing { travel, .. } => *travel,
            WalkEvent::Stretch { travel, .. } => *travel,
        }
    }
}

fn walk_dfs(
    ctx: &WalkSearchCtx<'_, impl Fn(FaceKey, Point3) -> bool>,
    frame: WalkFrame,
    state: &mut WalkSearchState<'_>,
) -> Result<(), OpError> {
    let problem = ctx.problem;
    let caps = ctx.caps;
    if state.cap_kind.is_some() {
        return Ok(());
    }
    *state.expansions += 1;
    if state.steps.len() >= caps.max_walk_steps
        || state.candidates.len() >= caps.max_candidate_walks
    {
        *state.cap_kind = Some(if ctx.is_soft_cap {
            WalkCapKind::NeedsMoreSupport
        } else {
            WalkCapKind::HardLimit
        });
        *state.cap_faces = expand_group_faces(problem, [frame.group, frame.other_group]);
        return Ok(());
    }
    if *state.expansions > caps.max_walk_expansions {
        *state.cap_kind = Some(if ctx.is_soft_cap {
            WalkCapKind::SoftExpansion
        } else {
            WalkCapKind::HardLimit
        });
        *state.cap_faces = expand_group_faces(problem, [frame.group, frame.other_group]);
        return Ok(());
    }

    let surf_f = problem
        .surfaces
        .get(&frame.group)
        .ok_or_else(|| OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: expand_group_faces(problem, [frame.group]),
        })?;
    let surf_g = problem
        .surfaces
        .get(&frame.other_group)
        .ok_or_else(|| OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: expand_group_faces(problem, [frame.other_group]),
        })?;
    let tol = problem
        .tolerance
        .max(surf_f.tolerance)
        .max(surf_g.tolerance);
    let min_travel = frame.curve.param_tol_at(0., tol);

    // Collect candidate events strictly ahead of start_u.
    let mut events: Vec<WalkEvent> = Vec::new();

    // Targets: any end corner of `frame.group` on the curve ahead (skipped on an inward
    // shortening walk, which only looks for a crossing strictly inside the kept edge's range).
    if !frame.shortens_kept {
        let limit_tol = frame
            .outward_periodic_limit
            .map(|limit| frame.curve.param_tol_at(limit, tol));
        for (end_index, end) in problem.ends.iter().enumerate() {
            if end.group != frame.group {
                continue;
            }
            if frame.start_endpoint == StepEndpoint::Existing(end.vertex)
                && frame.curve.period.is_none()
            {
                continue;
            }
            if let Some(travel) = frame.curve.travel_to_point(end.position, min_travel, tol)
                && frame
                    .outward_periodic_limit
                    .zip(limit_tol)
                    .is_none_or(|(limit, l_tol)| travel <= limit + l_tol)
                && point_in_box(&problem.search_box, end.position, tol)
            {
                events.push(WalkEvent::Target { travel, end_index });
            }
        }
    }

    // Crossings with every other neighbour surface `h` of the opening (leaving out `f`'s and
    // `g`'s own groups and any group whose surface is coincident with `f` or `g`).
    let inward_span = frame.shortens_kept.then(|| frame.curve.max_travel());
    let inward_far_point = inward_span.map(|span| frame.curve.point_at_travel(span));
    let periodic_far_point = frame
        .outward_periodic_limit
        .map(|limit| frame.curve.point_at_travel(limit));
    for &h in &problem.groups {
        if h == frame.group || h == frame.other_group {
            continue;
        }
        let Some(surf_h) = problem.surfaces.get(&h) else {
            continue;
        };
        if surf_h
            .surface
            .as_ref()
            .same_geometry(&surf_f.surface.as_ref())
            || surf_h
                .surface
                .as_ref()
                .same_geometry(&surf_g.surface.as_ref())
        {
            continue;
        }
        let h_tol = tol.max(surf_h.tolerance);
        let meetings = frame
            .curve
            .meetings_with_surface(&surf_h.surface, min_travel, h_tol);
        if meetings.is_empty() {
            continue;
        }
        let can_meet = ctx.support.group_can_meet(h, frame.group);
        let limit_tol_h = frame
            .outward_periodic_limit
            .map(|limit| frame.curve.param_tol_at(limit, h_tol));
        let inward_start_tol = inward_span.map(|_| frame.curve.param_tol_at(0., h_tol));
        let inward_end_tol = inward_span.map(|span| frame.curve.param_tol_at(span, h_tol));
        for m in meetings {
            match m {
                TravelMeeting::Stretch { travel_start } => {
                    if let (Some(limit), Some(l_tol)) = (frame.outward_periodic_limit, limit_tol_h)
                        && travel_start >= limit - l_tol
                    {
                        continue;
                    }
                    let p = frame.curve.point_at_travel(travel_start);
                    if !point_in_box(&problem.search_box, p, h_tol) {
                        continue;
                    }
                    if !can_meet {
                        state.pruned_groups.insert(h);
                        continue;
                    }
                    events.push(WalkEvent::Stretch {
                        travel: travel_start,
                        surface_group: h,
                    });
                }
                TravelMeeting::Point { travel, point } => {
                    if let (Some(limit), Some(l_tol), Some(far_pt)) = (
                        frame.outward_periodic_limit,
                        limit_tol_h,
                        periodic_far_point,
                    ) && (travel >= limit - l_tol || (point - far_pt).length() <= h_tol)
                    {
                        continue;
                    }
                    if let (Some(span), Some(start_t), Some(end_t), Some(far_pt)) = (
                        inward_span,
                        inward_start_tol,
                        inward_end_tol,
                        inward_far_point,
                    ) {
                        if travel <= start_t || (point - frame.start_point).length() <= h_tol {
                            continue;
                        }
                        if travel >= span - end_t || (point - far_pt).length() <= h_tol {
                            SearchFailure::record(
                                &mut state.failure,
                                PRIO_WOULD_SHRINK,
                                RemoveReason::WouldShrink,
                                expand_group_faces(problem, [frame.group, frame.other_group]),
                            );
                            continue;
                        }
                    }
                    if !point_in_box(&problem.search_box, point, h_tol) {
                        continue;
                    }
                    let travel_tol = frame.curve.param_tol_at(travel, h_tol);
                    let is_target_surface = events.iter().any(|ev| match ev {
                        WalkEvent::Target {
                            travel: t_ev,
                            end_index,
                        } => {
                            problem.ends[*end_index].other_group == h
                                && ((travel - *t_ev).abs() <= travel_tol
                                    || (point - problem.ends[*end_index].position).length()
                                        <= h_tol)
                        }
                        _ => false,
                    });
                    if is_target_surface {
                        continue;
                    }
                    if !can_meet {
                        state.pruned_groups.insert(h);
                        continue;
                    }
                    events.push(WalkEvent::Crossing {
                        travel,
                        point,
                        surface_group: h,
                    });
                }
            }
        }
    }

    events.sort_by(|a, b| a.travel().total_cmp(&b.travel()));

    // If no events ahead inside the search box, check backwards for WouldShrink before giving up.
    if events.is_empty() {
        if let CurveSource::Intersection {
            branch: Branch::Points { stopped, .. },
            ..
        } = &frame.curve.source
            && !stopped.is_empty()
        {
            SearchFailure::record(
                &mut state.failure,
                PRIO_NOT_EXTENDED,
                RemoveReason::NotExtended,
                expand_group_faces(problem, [frame.group, frame.other_group]),
            );
            return Ok(());
        }
        if !frame.shortens_kept
            && state.steps.is_empty()
            && backwards_meets_inside(problem, &frame, ctx.contains_point, tol)
        {
            SearchFailure::record(
                &mut state.failure,
                PRIO_WOULD_SHRINK,
                RemoveReason::WouldShrink,
                expand_group_faces(problem, [frame.group, frame.other_group]),
            );
        } else {
            SearchFailure::record(
                &mut state.failure,
                PRIO_DOES_NOT_CLOSE,
                RemoveReason::DoesNotClose,
                expand_group_faces(problem, [frame.group, frame.other_group]),
            );
        }
        return Ok(());
    }

    // Try events in order of increasing travel distance. Check ties only between the event being
    // taken and the next one; stop at a tie or a stretch so earlier valid events are still tried.
    for (idx, &ev) in events.iter().enumerate() {
        if state.cap_kind.is_some() {
            return Ok(());
        }
        let tie_tol = frame.curve.param_tol_at(ev.travel(), tol);
        if let Some(&next_ev) = events.get(idx + 1)
            && (next_ev.travel() - ev.travel()).abs() <= tie_tol
        {
            let faces = match (ev, next_ev) {
                (
                    WalkEvent::Crossing {
                        surface_group: h1, ..
                    },
                    WalkEvent::Crossing {
                        surface_group: h2, ..
                    },
                ) => expand_group_faces(problem, [frame.group, h1, h2]),
                _ => expand_group_faces(problem, [frame.group, frame.other_group]),
            };
            SearchFailure::record(
                &mut state.failure,
                PRIO_AMBIGUOUS,
                RemoveReason::Ambiguous,
                faces,
            );
            break;
        }
        if let WalkEvent::Stretch {
            surface_group: h, ..
        } = ev
        {
            SearchFailure::record(
                &mut state.failure,
                PRIO_AMBIGUOUS,
                RemoveReason::Ambiguous,
                expand_group_faces(problem, [frame.group, h]),
            );
            break;
        }

        let travel = ev.travel();

        let mid_point = frame.curve.point_at_travel(0.5 * travel);
        if !point_in_box(&problem.search_box, mid_point, tol) {
            continue;
        }
        if frame.is_continued_kept
            && !frame
                .curve
                .lies_on_surfaces(travel, &surf_f.surface, &surf_g.surface, tol)
        {
            SearchFailure::record(
                &mut state.failure,
                PRIO_NOT_EXTENDED,
                RemoveReason::NotExtended,
                expand_group_faces(problem, [frame.group, frame.other_group]),
            );
            continue;
        }

        match ev {
            WalkEvent::Stretch { .. } => unreachable!("handled above"),
            WalkEvent::Target { end_index, .. } => {
                let end = &problem.ends[end_index];
                // Do not let a non-shortening branch walk land on a kept edge from inside that
                // edge's own range (arriving in the edge's outward continuation direction); that
                // case is handled explicitly by `try_close_on_shortened_end`.
                let end_out_tangent = match &end.walk_curve {
                    KeptWalk::Ready(end_outward) => end_outward.tangent_at_travel(0.),
                    KeptWalk::Failed(_) => end
                        .inward_walk_curve
                        .as_ref()
                        .and_then(|inw| inw.tangent_at_travel(0.))
                        .map(|t| -t),
                    KeptWalk::None => None,
                };
                if !state.steps.is_empty()
                    && end.other_group == frame.other_group
                    && let (Some(t_arrive), Some(t_out)) =
                        (frame.curve.tangent_at_travel(travel), end_out_tangent)
                    && t_arrive.dot(t_out) > 0.
                {
                    continue;
                }
                let edge_check = KeptEdgeCheck {
                    walk_curve: &frame.curve,
                    travel,
                    ignore_start: frame.start_kept_edge,
                    ignore_end: end.kept_edge,
                    start_point: frame.start_point,
                    end_point: end.position,
                    tolerance: tol,
                };
                if let Some(hit) = crosses_kept_edge(problem, frame.group, &edge_check) {
                    SearchFailure::record(
                        &mut state.failure,
                        PRIO_WOULD_SHRINK,
                        RemoveReason::WouldShrink,
                        hit_kept_edge_faces(problem, hit, [frame.group, frame.other_group]),
                    );
                    continue;
                }
                if !ctx.whole_loop_groups.contains(&frame.other_group)
                    && crosses_other_kept_edge(problem, frame.other_group, frame.group, &edge_check)
                        .is_some()
                {
                    continue;
                }

                if crosses_earlier_steps(
                    &state.steps,
                    &frame.curve,
                    travel,
                    frame.start_point,
                    end.position,
                    true,
                    tol,
                ) {
                    continue;
                }

                let end_kept_edge = (end.other_group == frame.other_group)
                    .then_some(end.kept_edge)
                    .flatten();
                let end_kept_edge_end = end_kept_edge.and(end.kept_edge_end);
                let branch_info = frame
                    .curve
                    .branch_range_for_travel(travel, frame.start_point, end.position)
                    .map(|(b, r, fwd)| (b.clone(), r, fwd));

                let step = WalkStep {
                    from_face: frame.group,
                    other_face: frame.other_group,
                    start: frame.start_endpoint,
                    end: StepEndpoint::Existing(end.vertex),
                    start_point: frame.start_point,
                    end_point: end.position,
                    mid_point,
                    curve: frame.curve.clone(),
                    travel,
                    start_kept_edge: frame.start_kept_edge,
                    end_kept_edge,
                    branch_info,
                    start_kept_edge_end: frame.start_kept_edge_end,
                    end_kept_edge_end,
                    start_shortens: frame.shortens_kept,
                    end_shortens: false,
                    from_coincident_start: frame.from_coincident_start,
                };
                if !ctx.support.step_supported(problem, &step) {
                    state.pruned_groups.insert(step.other_face);
                    SearchFailure::record(
                        &mut state.failure,
                        PRIO_SUPPORT_PRUNED,
                        RemoveReason::DoesNotClose,
                        expand_group_faces(problem, [frame.group, frame.other_group]),
                    );
                    continue;
                }
                if state.candidates.len() >= caps.max_candidate_walks {
                    *state.cap_kind = Some(if ctx.is_soft_cap {
                        WalkCapKind::NeedsMoreSupport
                    } else {
                        WalkCapKind::HardLimit
                    });
                    *state.cap_faces =
                        expand_group_faces(problem, [frame.group, frame.other_group]);
                    return Ok(());
                }
                state.steps.push(step);
                state.candidates.push(CandidateWalk {
                    start_index: frame.start_index,
                    end_vertex: end.vertex,
                    steps: state.steps.clone(),
                });
                state.steps.pop();
            }
            WalkEvent::Crossing {
                point,
                surface_group: h,
                ..
            } => {
                let Some(surf_h) = problem.surfaces.get(&h) else {
                    continue;
                };
                let h_tol = tol.max(surf_h.tolerance);
                let refined = match refine_triple_point(
                    point,
                    [&surf_f.surface, &surf_g.surface, &surf_h.surface],
                    h_tol,
                ) {
                    Some(p) if point_in_box(&problem.search_box, p, h_tol) => p,
                    _ => continue,
                };
                if let Some(far_pt) = inward_far_point {
                    if (refined - frame.start_point).length() <= h_tol {
                        continue;
                    }
                    if (refined - far_pt).length() <= h_tol {
                        SearchFailure::record(
                            &mut state.failure,
                            PRIO_WOULD_SHRINK,
                            RemoveReason::WouldShrink,
                            expand_group_faces(problem, [frame.group, frame.other_group]),
                        );
                        continue;
                    }
                }
                if !ctx.support.crossing_supported(h, frame.group, refined, 0.) {
                    state.pruned_groups.insert(h);
                    SearchFailure::record(
                        &mut state.failure,
                        PRIO_SUPPORT_PRUNED,
                        RemoveReason::DoesNotClose,
                        expand_group_faces(problem, [frame.group, h]),
                    );
                    continue;
                }

                let crossing = CrossingHit {
                    surf_f,
                    surf_h,
                    h,
                    travel,
                    mid_point,
                    refined,
                    h_tol,
                };

                // Check tangency between `group` and `h` at the crossing vertex. A continuation
                // along an existing kept smooth edge (extending or shortening) to an end corner of
                // `group` is allowed; any new tangent intersection is refused.
                if surfaces_tangent_at(
                    &surf_f.surface,
                    surf_f.same_sense,
                    &surf_h.surface,
                    surf_h.same_sense,
                    refined,
                ) {
                    let mut continued_kept_smooth = false;
                    for end in &problem.ends {
                        if end.group != frame.group || end.other_group != h {
                            continue;
                        }
                        let (Some(ek), KeptWalk::Ready(end_curve)) =
                            (end.kept_edge, &end.walk_curve)
                        else {
                            continue;
                        };
                        let end_min_travel = end_curve.param_tol_at(0., h_tol);
                        let Some(dist) = end_curve.travel_to_point(refined, end_min_travel, h_tol)
                        else {
                            continue;
                        };
                        let mut to_end = end_curve.clone();
                        to_end.start_u = end_curve.u_at_travel(dist);
                        to_end.sign = -end_curve.sign;
                        let end_mid = to_end.point_at_travel(0.5 * dist);
                        if !point_in_box(&problem.search_box, end_mid, h_tol)
                            || !to_end.lies_on_surfaces(
                                dist,
                                &surf_f.surface,
                                &surf_h.surface,
                                h_tol,
                            )
                        {
                            continue;
                        }
                        if let Some(hit) = crosses_kept_edge(
                            problem,
                            frame.group,
                            &KeptEdgeCheck {
                                walk_curve: &frame.curve,
                                travel,
                                ignore_start: frame.start_kept_edge,
                                ignore_end: None,
                                start_point: frame.start_point,
                                end_point: refined,
                                tolerance: h_tol,
                            },
                        )
                        .or_else(|| {
                            crosses_kept_edge(
                                problem,
                                frame.group,
                                &KeptEdgeCheck {
                                    walk_curve: &to_end,
                                    travel: dist,
                                    ignore_start: None,
                                    ignore_end: Some(ek),
                                    start_point: refined,
                                    end_point: end.position,
                                    tolerance: h_tol,
                                },
                            )
                        }) {
                            SearchFailure::record(
                                &mut state.failure,
                                PRIO_WOULD_SHRINK,
                                RemoveReason::WouldShrink,
                                hit_kept_edge_faces(problem, hit, [frame.group, frame.other_group]),
                            );
                            continued_kept_smooth = true;
                            continue;
                        }
                        if crosses_earlier_steps(
                            &state.steps,
                            &frame.curve,
                            travel,
                            frame.start_point,
                            refined,
                            false,
                            h_tol,
                        ) {
                            continue;
                        }
                        if state.candidates.len() >= caps.max_candidate_walks {
                            *state.cap_kind = Some(if ctx.is_soft_cap {
                                WalkCapKind::NeedsMoreSupport
                            } else {
                                WalkCapKind::HardLimit
                            });
                            *state.cap_faces =
                                expand_group_faces(problem, [frame.group, frame.other_group]);
                            return Ok(());
                        }
                        let branch_info = frame
                            .curve
                            .branch_range_for_travel(travel, frame.start_point, refined)
                            .map(|(b, r, fwd)| (b.clone(), r, fwd));
                        let first_step = WalkStep {
                            from_face: frame.group,
                            other_face: frame.other_group,
                            start: frame.start_endpoint,
                            end: StepEndpoint::New,
                            start_point: frame.start_point,
                            end_point: refined,
                            mid_point,
                            curve: frame.curve.clone(),
                            travel,
                            start_kept_edge: frame.start_kept_edge,
                            end_kept_edge: None,
                            branch_info,
                            start_kept_edge_end: frame.start_kept_edge_end,
                            end_kept_edge_end: None,
                            start_shortens: frame.shortens_kept,
                            end_shortens: false,
                            from_coincident_start: frame.from_coincident_start,
                        };
                        if !ctx.support.step_supported(problem, &first_step) {
                            state.pruned_groups.insert(first_step.other_face);
                            SearchFailure::record(
                                &mut state.failure,
                                PRIO_SUPPORT_PRUNED,
                                RemoveReason::DoesNotClose,
                                expand_group_faces(problem, [frame.group, frame.other_group]),
                            );
                            continue;
                        }
                        let second_step = WalkStep {
                            from_face: frame.group,
                            other_face: h,
                            start: StepEndpoint::New,
                            end: StepEndpoint::Existing(end.vertex),
                            start_point: refined,
                            end_point: end.position,
                            mid_point: end_mid,
                            curve: to_end.clone(),
                            travel: dist,
                            start_kept_edge: None,
                            end_kept_edge: Some(ek),
                            branch_info: None,
                            start_kept_edge_end: None,
                            end_kept_edge_end: end.kept_edge_end.or(Some(end_curve.sign > 0.)),
                            start_shortens: false,
                            end_shortens: false,
                            from_coincident_start: false,
                        };
                        if !ctx.support.step_supported(problem, &second_step) {
                            state.pruned_groups.insert(second_step.other_face);
                            SearchFailure::record(
                                &mut state.failure,
                                PRIO_SUPPORT_PRUNED,
                                RemoveReason::DoesNotClose,
                                expand_group_faces(problem, [frame.group, h]),
                            );
                            continue;
                        }
                        state.steps.push(first_step);
                        if crosses_earlier_steps(
                            &state.steps,
                            &to_end,
                            dist,
                            refined,
                            end.position,
                            true,
                            h_tol,
                        ) {
                            state.steps.pop();
                            continue;
                        }
                        state.steps.push(second_step);
                        state.candidates.push(CandidateWalk {
                            start_index: frame.start_index,
                            end_vertex: end.vertex,
                            steps: state.steps.clone(),
                        });
                        state.steps.pop();
                        state.steps.pop();
                        continued_kept_smooth = true;
                    }
                    if try_close_on_shortened_end(ctx, &frame, &crossing, state) {
                        continued_kept_smooth = true;
                    }
                    if state.cap_kind.is_some() {
                        return Ok(());
                    }
                    if !continued_kept_smooth {
                        SearchFailure::record(
                            &mut state.failure,
                            PRIO_TANGENT,
                            RemoveReason::Tangent,
                            expand_group_faces(problem, [frame.group, h]),
                        );
                    }
                    continue;
                }

                // If `refined` lands strictly inside a kept edge shared between `frame.group` and
                // `h` at an end corner, offer a closing shortening step onto that edge.
                let _ = try_close_on_shortened_end(ctx, &frame, &crossing, state);
                if state.cap_kind.is_some() {
                    return Ok(());
                }

                let edge_check = KeptEdgeCheck {
                    walk_curve: &frame.curve,
                    travel,
                    ignore_start: frame.start_kept_edge,
                    ignore_end: None,
                    start_point: frame.start_point,
                    end_point: refined,
                    tolerance: h_tol,
                };
                if let Some(hit) = crosses_kept_edge(problem, frame.group, &edge_check) {
                    SearchFailure::record(
                        &mut state.failure,
                        PRIO_WOULD_SHRINK,
                        RemoveReason::WouldShrink,
                        hit_kept_edge_faces(problem, hit, [frame.group, frame.other_group]),
                    );
                    continue;
                }
                if !ctx.whole_loop_groups.contains(&frame.other_group)
                    && crosses_other_kept_edge(problem, frame.other_group, frame.group, &edge_check)
                        .is_some()
                {
                    continue;
                }

                if crosses_earlier_steps(
                    &state.steps,
                    &frame.curve,
                    travel,
                    frame.start_point,
                    refined,
                    false,
                    h_tol,
                ) {
                    continue;
                }

                let branch_info = frame
                    .curve
                    .branch_range_for_travel(travel, frame.start_point, refined)
                    .map(|(b, r, fwd)| (b.clone(), r, fwd));

                let hit = match state.cache.get(frame.group, h, surf_f, surf_h) {
                    Ok(hit) => hit.clone(),
                    Err(OpError::RemoveFailed { reason, faces }) => {
                        SearchFailure::record(&mut state.failure, PRIO_NOT_EXTENDED, reason, faces);
                        continue;
                    }
                    Err(err) => return Err(err),
                };
                if hit.coincident {
                    continue;
                }

                let step = WalkStep {
                    from_face: frame.group,
                    other_face: frame.other_group,
                    start: frame.start_endpoint,
                    end: StepEndpoint::New,
                    start_point: frame.start_point,
                    end_point: refined,
                    mid_point,
                    curve: frame.curve.clone(),
                    travel,
                    start_kept_edge: frame.start_kept_edge,
                    end_kept_edge: None,
                    branch_info,
                    start_kept_edge_end: frame.start_kept_edge_end,
                    end_kept_edge_end: None,
                    start_shortens: frame.shortens_kept,
                    end_shortens: false,
                    from_coincident_start: frame.from_coincident_start,
                };
                if !ctx.support.step_supported(problem, &step) {
                    state.pruned_groups.insert(step.other_face);
                    SearchFailure::record(
                        &mut state.failure,
                        PRIO_SUPPORT_PRUNED,
                        RemoveReason::DoesNotClose,
                        expand_group_faces(problem, [frame.group, frame.other_group]),
                    );
                    continue;
                }
                state.steps.push(step);

                let incoming_tangent = frame.curve.tangent_at_travel(travel);
                for (branch_idx, branch) in hit.branches.iter().enumerate() {
                    if let Branch::Points { stopped, .. } = branch
                        && stopped.iter().any(Stop::short)
                    {
                        SearchFailure::record(
                            &mut state.failure,
                            PRIO_NOT_EXTENDED,
                            RemoveReason::NotExtended,
                            expand_group_faces(problem, [frame.group, h]),
                        );
                        continue;
                    }
                    for sign in [1., -1.] {
                        let visited_state = (h, branch_idx, sign > 0.);
                        if state.visited.contains(&visited_state) {
                            continue;
                        }
                        let Some(next_curve) = WalkCurve::from_branch(
                            branch,
                            [&surf_f.surface, &surf_h.surface],
                            [frame.group, h],
                            &problem.search_box,
                            refined,
                            sign,
                            h_tol,
                        )?
                        else {
                            continue;
                        };
                        if let Some(t_out) = next_curve.tangent_at_travel(0.) {
                            if let Some(t_in) = incoming_tangent
                                && t_in.dot(t_out) <= -real::cos(TANGENT_ANGLE)
                            {
                                continue;
                            }
                            if !side_of_travel_ok(
                                problem,
                                &SideCheck {
                                    group: frame.group,
                                    surface: surf_f,
                                    point: refined,
                                    curve: &next_curve,
                                    tangent: t_out,
                                    at_original_boundary: false,
                                    tolerance: h_tol,
                                },
                                ctx.contains_point,
                            ) || !reverse_step_side_ok(
                                ctx,
                                frame.group,
                                &SideCheck {
                                    group: h,
                                    surface: surf_h,
                                    point: refined,
                                    curve: &next_curve,
                                    tangent: -t_out,
                                    at_original_boundary: false,
                                    tolerance: h_tol,
                                },
                            ) {
                                continue;
                            }
                        }
                        state.visited.push(visited_state);
                        walk_dfs(
                            ctx,
                            WalkFrame {
                                start_index: frame.start_index,
                                group: frame.group,
                                other_group: h,
                                start_endpoint: StepEndpoint::New,
                                start_point: refined,
                                start_kept_edge: None,
                                start_kept_edge_end: None,
                                curve: next_curve,
                                is_continued_kept: false,
                                shortens_kept: false,
                                outward_periodic_limit: None,
                                from_coincident_start: false,
                            },
                            state,
                        )?;
                        state.visited.pop();
                    }
                }

                state.steps.pop();
            }
        }
    }
    Ok(())
}

/// Tries to complete the current walk at crossing `hit.refined` by shortening an end corner's kept
/// edge between `frame.group` and `hit.h` inward from its corner vertex. Returns `true` if any end
/// corner matched (including when rejected for crossing another kept edge).
///
/// This extra candidate cannot compete with a valid non-shortening continuation from `hit.refined`:
/// because `hit.refined` lies strictly inside `end`'s kept edge `ek`, continuing onward toward
/// `end.vertex` arrives in `ek`'s outward direction and is skipped by `walk_dfs`'s target-arrival
/// guard, while walking the other way into `ek` cannot pair with `hit.h`'s outward extension of
/// `ek` (which never enters `ek`'s interior).
fn try_close_on_shortened_end(
    ctx: &WalkSearchCtx<'_, impl Fn(FaceKey, Point3) -> bool>,
    frame: &WalkFrame,
    hit: &CrossingHit<'_>,
    state: &mut WalkSearchState<'_>,
) -> bool {
    let problem = ctx.problem;
    let mut matched = false;
    for end in &problem.ends {
        if end.group != frame.group || end.other_group != hit.h {
            continue;
        }
        let (Some(ek), Some(inward)) = (end.kept_edge, &end.inward_walk_curve) else {
            continue;
        };
        let span = inward.max_travel();
        let start_param_tol = inward.param_tol_at(0., hit.h_tol);
        let end_param_tol = inward.param_tol_at(span, hit.h_tol);
        let Some(dist) = inward.travel_to_point(hit.refined, start_param_tol, hit.h_tol) else {
            continue;
        };
        if dist <= start_param_tol || (hit.refined - end.position).length() <= hit.h_tol {
            continue;
        }
        if dist >= span - end_param_tol
            || (hit.refined - inward.point_at_travel(span)).length() <= hit.h_tol
        {
            SearchFailure::record(
                &mut state.failure,
                PRIO_WOULD_SHRINK,
                RemoveReason::WouldShrink,
                expand_group_faces(problem, [frame.group, hit.h]),
            );
            matched = true;
            continue;
        }
        let mut to_end = inward.clone();
        to_end.start_u = inward.u_at_travel(dist);
        to_end.sign = -inward.sign;
        to_end.max_travel_override = Some(dist);
        let end_mid = to_end.point_at_travel(0.5 * dist);
        if !point_in_box(&problem.search_box, end_mid, hit.h_tol)
            || !to_end.lies_on_surfaces(dist, &hit.surf_f.surface, &hit.surf_h.surface, hit.h_tol)
        {
            continue;
        }
        if let Some(edge_hit) = crosses_kept_edge(
            problem,
            frame.group,
            &KeptEdgeCheck {
                walk_curve: &frame.curve,
                travel: hit.travel,
                ignore_start: frame.start_kept_edge,
                ignore_end: None,
                start_point: frame.start_point,
                end_point: hit.refined,
                tolerance: hit.h_tol,
            },
        )
        .or_else(|| {
            crosses_kept_edge(
                problem,
                frame.group,
                &KeptEdgeCheck {
                    walk_curve: &to_end,
                    travel: dist,
                    ignore_start: None,
                    ignore_end: Some(ek),
                    start_point: hit.refined,
                    end_point: end.position,
                    tolerance: hit.h_tol,
                },
            )
        }) {
            SearchFailure::record(
                &mut state.failure,
                PRIO_WOULD_SHRINK,
                RemoveReason::WouldShrink,
                hit_kept_edge_faces(problem, edge_hit, [frame.group, frame.other_group]),
            );
            matched = true;
            continue;
        }
        if crosses_earlier_steps(
            &state.steps,
            &frame.curve,
            hit.travel,
            frame.start_point,
            hit.refined,
            false,
            hit.h_tol,
        ) {
            continue;
        }
        if state.candidates.len() >= ctx.caps.max_candidate_walks {
            *state.cap_kind = Some(if ctx.is_soft_cap {
                WalkCapKind::NeedsMoreSupport
            } else {
                WalkCapKind::HardLimit
            });
            *state.cap_faces = expand_group_faces(problem, [frame.group, frame.other_group]);
            return true;
        }
        let branch_info = frame
            .curve
            .branch_range_for_travel(hit.travel, frame.start_point, hit.refined)
            .map(|(b, r, fwd)| (b.clone(), r, fwd));
        let first_step = WalkStep {
            from_face: frame.group,
            other_face: frame.other_group,
            start: frame.start_endpoint,
            end: StepEndpoint::New,
            start_point: frame.start_point,
            end_point: hit.refined,
            mid_point: hit.mid_point,
            curve: frame.curve.clone(),
            travel: hit.travel,
            start_kept_edge: frame.start_kept_edge,
            end_kept_edge: None,
            branch_info,
            start_kept_edge_end: frame.start_kept_edge_end,
            end_kept_edge_end: None,
            start_shortens: frame.shortens_kept,
            end_shortens: false,
            from_coincident_start: frame.from_coincident_start,
        };
        if !ctx.support.step_supported(problem, &first_step) {
            state.pruned_groups.insert(first_step.other_face);
            SearchFailure::record(
                &mut state.failure,
                PRIO_SUPPORT_PRUNED,
                RemoveReason::DoesNotClose,
                expand_group_faces(problem, [frame.group, frame.other_group]),
            );
            continue;
        }
        let second_step = WalkStep {
            from_face: frame.group,
            other_face: hit.h,
            start: StepEndpoint::New,
            end: StepEndpoint::Existing(end.vertex),
            start_point: hit.refined,
            end_point: end.position,
            mid_point: end_mid,
            curve: to_end.clone(),
            travel: dist,
            start_kept_edge: None,
            end_kept_edge: Some(ek),
            branch_info: None,
            start_kept_edge_end: None,
            end_kept_edge_end: end.kept_edge_end,
            start_shortens: false,
            end_shortens: true,
            from_coincident_start: false,
        };
        if !ctx.support.step_supported(problem, &second_step) {
            state.pruned_groups.insert(second_step.other_face);
            SearchFailure::record(
                &mut state.failure,
                PRIO_SUPPORT_PRUNED,
                RemoveReason::DoesNotClose,
                expand_group_faces(problem, [frame.group, hit.h]),
            );
            continue;
        }
        state.steps.push(first_step);
        if crosses_earlier_steps(
            &state.steps,
            &to_end,
            dist,
            hit.refined,
            end.position,
            true,
            hit.h_tol,
        ) {
            state.steps.pop();
            continue;
        }
        state.steps.push(second_step);
        state.candidates.push(CandidateWalk {
            start_index: frame.start_index,
            end_vertex: end.vertex,
            steps: state.steps.clone(),
        });
        state.steps.pop();
        state.steps.pop();
        matched = true;
    }
    matched
}

fn walk_curve_ranges(walk_curve: &WalkCurve, travel: f64) -> Vec<(f64, f64)> {
    let (u0, u1) = walk_curve.curve_range_for_travel(travel);
    let Some(p) = walk_curve.period else {
        return vec![(u0, u1)];
    };
    let span = u1 - u0;
    if span >= p {
        return vec![(0., p)];
    }
    let a = u0.rem_euclid(p);
    let b = a + span;
    if b <= p {
        vec![(a, b)]
    } else {
        vec![(a, p), (0., b - p)]
    }
}

/// Whether a proposed step crosses an earlier step of the same walk (other than at the shared end
/// with the immediately preceding step, or at the original start vertex when closing onto it) or
/// overlaps an already-used stretch of a curve. Separate disjoint stretches on one supporting line
/// stay allowed.
fn crosses_earlier_steps(
    steps: &[WalkStep],
    new_curve: &WalkCurve,
    new_travel: f64,
    new_start: Point3,
    new_end: Point3,
    is_closing_target: bool,
    tolerance: f64,
) -> bool {
    if new_curve
        .period
        .is_some_and(|p| new_travel > p + new_curve.param_tol_at(p, tolerance))
    {
        return true;
    }
    if steps.is_empty() {
        return false;
    }
    let new_ranges = walk_curve_ranges(new_curve, new_travel);
    let new_ref = new_curve.curve.borrowed();
    let new_is_line = new_curve
        .curve
        .as_free()
        .is_some_and(|(c, _)| matches!(c.as_ref(), golf_core::geometry::Curve::Line(_)));
    let new_line_box = new_is_line.then(|| two_point_aabb(new_start, new_end).grown(tolerance));

    for (idx, prev) in steps.iter().enumerate() {
        let is_adjacent = idx + 1 == steps.len();
        let allow_close_to_start =
            is_closing_target && idx == 0 && (new_end - prev.start_point).length() <= tolerance;

        if let Some(ref nb) = new_line_box
            && prev
                .curve
                .curve
                .as_free()
                .is_some_and(|(c, _)| matches!(c.as_ref(), golf_core::geometry::Curve::Line(_)))
        {
            let pb = two_point_aabb(prev.start_point, prev.end_point).grown(tolerance);
            if !nb.overlaps(&pb) {
                continue;
            }
        }

        let prev_ranges = walk_curve_ranges(&prev.curve, prev.travel);
        let prev_ref = prev.curve.curve.borrowed();
        for &(r0, r1) in &new_ranges {
            if r0 >= r1 {
                continue;
            }
            for &(p0, p1) in &prev_ranges {
                if p0 >= p1 {
                    continue;
                }
                let meets = intersections(&new_ref, (r0, r1), &prev_ref, (p0, p1), tolerance);
                for meet in meets {
                    match meet {
                        Meet::Overlap { a, .. } => {
                            let pt_tol = new_curve.param_tol_at(0.5 * (a.0 + a.1), tolerance);
                            if (a.1 - a.0).abs() > pt_tol {
                                return true;
                            }
                        }
                        Meet::Point { point, .. } => {
                            if is_adjacent && (point - new_start).length() <= tolerance {
                                continue;
                            }
                            if allow_close_to_start
                                && (point - new_end).length() <= tolerance
                                && (point - prev.start_point).length() <= tolerance
                            {
                                continue;
                            }
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

/// Whether the mandatory reverse step `(check.group -> from_group)` ending at `check.point` with
/// tangent `check.tangent` can pass `side_of_travel_ok` on `check.group`. Only tests cases where
/// the half-space test is invariant along the curve (`Plane` along `Line`, `Cylinder`/`Cone` along
/// a coaxial `Circle`) and where `check.group` cannot enter or leave `(check.group, from_group)`
/// on a kept edge without calling `side_of_travel_ok`.
fn reverse_step_side_ok(
    ctx: &WalkSearchCtx<'_, impl Fn(FaceKey, Point3) -> bool>,
    from_group: FaceKey,
    check: &SideCheck<'_>,
) -> bool {
    let other_group = check.group;
    if ctx.whole_loop_groups.contains(&other_group)
        || ctx
            .problem
            .starts
            .iter()
            .any(|s| s.group == other_group && s.other_group == from_group && s.kept_edge.is_some())
        || ctx
            .problem
            .ends
            .iter()
            .any(|e| e.group == other_group && e.other_group == from_group && e.kept_edge.is_some())
    {
        return true;
    }
    side_of_travel_ok(ctx.problem, check, ctx.contains_point)
}

struct KeptEdgeCheck<'a> {
    walk_curve: &'a WalkCurve,
    travel: f64,
    ignore_start: Option<EdgeKey>,
    ignore_end: Option<EdgeKey>,
    start_point: Point3,
    end_point: Point3,
    tolerance: f64,
}

/// Checks whether a step along `(from_group, other_group)` strictly crosses a kept edge of
/// `other_group` that is not shared with `from_group`. Such a step can never have a valid reverse
/// step on `other_group`.
fn crosses_other_kept_edge<'a>(
    problem: &'a OpeningProblem,
    other_group: FaceKey,
    from_group: FaceKey,
    check: &KeptEdgeCheck<'_>,
) -> Option<&'a KeptEdgeSegment> {
    let other_kept = problem.kept_edges.get(&other_group)?;
    let from_kept = problem
        .kept_edges
        .get(&from_group)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let step_ranges = walk_curve_ranges(check.walk_curve, check.travel);
    let line_box = check
        .walk_curve
        .curve
        .as_free()
        .is_some_and(|(c, _)| matches!(c.as_ref(), golf_core::geometry::Curve::Line(_)))
        .then(|| two_point_aabb(check.start_point, check.end_point).grown(check.tolerance));
    let curve_ref = check.walk_curve.curve.borrowed();
    for seg in other_kept {
        if check.ignore_start == Some(seg.edge)
            || check.ignore_end == Some(seg.edge)
            || from_kept.iter().any(|k| k.edge == seg.edge)
        {
            continue;
        }
        if let (Some(lb), Some(sb)) = (&line_box, &seg.bounds)
            && !lb.overlaps(sb)
        {
            continue;
        }
        let seg_ref = seg.curve.borrowed();
        for &(r0, r1) in &step_ranges {
            if r0 >= r1 {
                continue;
            }
            let meets = intersections(&curve_ref, (r0, r1), &seg_ref, seg.range, check.tolerance);
            for meet in meets {
                let point = match meet {
                    Meet::Point { point, .. } => point,
                    Meet::Overlap { a, .. } => check.walk_curve.curve.point(Umm(0.5 * (a.0 + a.1))),
                };
                if (point - check.start_point).length() <= check.tolerance
                    || (point - check.end_point).length() <= check.tolerance
                {
                    continue;
                }
                return Some(seg);
            }
        }
    }
    None
}

fn crosses_kept_edge<'a>(
    problem: &'a OpeningProblem,
    group: FaceKey,
    check: &KeptEdgeCheck<'_>,
) -> Option<&'a KeptEdgeSegment> {
    let kept = problem.kept_edges.get(&group)?;
    let step_ranges = walk_curve_ranges(check.walk_curve, check.travel);
    let line_box = check
        .walk_curve
        .curve
        .as_free()
        .is_some_and(|(c, _)| matches!(c.as_ref(), golf_core::geometry::Curve::Line(_)))
        .then(|| two_point_aabb(check.start_point, check.end_point).grown(check.tolerance));
    let curve_ref = check.walk_curve.curve.borrowed();
    for seg in kept {
        if check.ignore_start == Some(seg.edge) || check.ignore_end == Some(seg.edge) {
            continue;
        }
        if let (Some(lb), Some(sb)) = (&line_box, &seg.bounds)
            && !lb.overlaps(sb)
        {
            continue;
        }
        let seg_ref = seg.curve.borrowed();
        for &(r0, r1) in &step_ranges {
            if r0 >= r1 {
                continue;
            }
            let meets = intersections(&curve_ref, (r0, r1), &seg_ref, seg.range, check.tolerance);
            for meet in meets {
                let point = match meet {
                    Meet::Point { point, .. } => point,
                    Meet::Overlap { a, .. } => check.walk_curve.curve.point(Umm(0.5 * (a.0 + a.1))),
                };
                if (point - check.start_point).length() <= check.tolerance
                    || (point - check.end_point).length() <= check.tolerance
                {
                    continue;
                }
                return Some(seg);
            }
        }
    }
    None
}

/// Refines a candidate intersection point onto three placed surfaces using Newton's method on the
/// tangent-plane 3x3 system relative to the current point.
fn refine_triple_point(
    initial: Point3,
    surfaces: [&Placed<Surface>; 3],
    tolerance: f64,
) -> Option<Point3> {
    let mut p = initial;
    let mut hints = [None; 3];
    let size = rounding::size_of([initial]);
    let stop = rounding::stop(tolerance, size);

    for _ in 0..REFINE_STEPS {
        let mut normals = [Vector3::ZERO; 3];
        let mut rhs = [0.; 3];
        let mut max_off = 0_f64;
        for i in 0..3 {
            let uv = surfaces[i].project(&p, hints[i]).ok()?;
            hints[i] = Some(uv);
            let q = surfaces[i].point(uv);
            let n = surfaces[i].outward_normal(uv, true)?;
            let d = (q - p).dot(n);
            normals[i] = n;
            rhs[i] = d;
            max_off = max_off.max((q - p).length());
        }
        if max_off <= stop {
            return Some(p);
        }
        let Some(step) = solve_3x3(normals, rhs) else {
            // Linearly dependent normals (e.g. a kept smooth edge crossed transversely by a third
            // surface): keep the current iterate and let the tolerance check below decide.
            break;
        };
        p += step;
        if step.length() <= stop {
            break;
        }
    }

    // Verify the refined point lies on all three surfaces within tolerance.
    for i in 0..3 {
        let uv = surfaces[i].project(&p, hints[i]).ok()?;
        if (surfaces[i].point(uv) - p).length() > tolerance {
            return None;
        }
    }
    Some(p)
}

/// Solves `n_i · x = rhs_i` for `i = 0..3` using Cramer's rule with cross products.
fn solve_3x3(n: [Vector3; 3], rhs: [f64; 3]) -> Option<Vector3> {
    let c0 = n[1].cross(n[2]);
    let det = n[0].dot(c0);
    if det.abs() <= rounding::of(1.) {
        return None;
    }
    let c1 = n[2].cross(n[0]);
    let c2 = n[0].cross(n[1]);
    Some((c0 * rhs[0] + c1 * rhs[1] + c2 * rhs[2]) / det)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::collections::BTreeSet;

    use golf_bvh::Aabb;

    use super::*;
    use crate::remove::closure::DEFAULT_CAPS;
    use crate::remove::closure::EndCorner;
    use crate::remove::closure::OpeningClosure;
    use crate::remove::closure::solve_opening_with_caps;
    use crate::remove::closure::solve_opening_with_trace;
    use crate::remove::closure::tests::TOL;
    use crate::remove::closure::tests::circle_walk_curve;
    use crate::remove::closure::tests::harvest_keys;
    use crate::remove::closure::tests::line_walk_curve;
    use crate::remove::closure::tests::plane_surface;
    use crate::remove::closure::tests::straight_kept_step;
    use crate::remove::closure::tests::synthetic_step;

    #[test]
    fn crosses_earlier_steps_refuses_crossing_overlap_and_wrap_but_allows_disjoint_and_closing() {
        let (f, e, v) = harvest_keys();
        let (top, front, right, back) = (f[0], f[1], f[2], f[3]);
        let search_box = Aabb {
            min: Point3::new(-20., -20., -20.),
            max: Point3::new(30., 30., 30.),
        };

        let p0 = Point3::new(0., 0., 0.);
        let p1 = Point3::new(10., 0., 0.);
        let p2 = Point3::new(10., 10., 0.);
        let p3 = Point3::new(0., 10., 0.);

        let s0 = straight_kept_step(
            [top, front],
            [StepEndpoint::Existing(v[0]), StepEndpoint::Existing(v[1])],
            [p0, p1],
            [Some(e[0]), None],
            &search_box,
        );
        let s1 = straight_kept_step(
            [top, right],
            [StepEndpoint::Existing(v[1]), StepEndpoint::Existing(v[2])],
            [p1, p2],
            [None, None],
            &search_box,
        );

        // 1. Backtracking overlap along the immediately preceding step is refused.
        let back_on_s1 = line_walk_curve(p2, -Vector3::Y, &search_box);
        assert!(
            crosses_earlier_steps(
                &[s0.clone(), s1.clone()],
                &back_on_s1,
                5.,
                p2,
                Point3::new(10., 5., 0.),
                false,
                TOL,
            ),
            "backtracking along previous step must be refused"
        );

        // 2. Interior crossing of an earlier non-adjacent step is refused.
        let cross_s0 = line_walk_curve(Point3::new(5., 5., 0.), -Vector3::Y, &search_box);
        assert!(
            crosses_earlier_steps(
                &[s0.clone(), s1.clone()],
                &cross_s0,
                10.,
                Point3::new(5., 5., 0.),
                Point3::new(5., -5., 0.),
                false,
                TOL,
            ),
            "crossing an earlier step at an interior point must be refused"
        );

        // 3. A disjoint stretch on the same supporting line as s0 stays allowed.
        let p_far_a = Point3::new(15., 0., 0.);
        let p_far_b = Point3::new(20., 0., 0.);
        let disjoint_on_x = line_walk_curve(p_far_a, Vector3::X, &search_box);
        assert!(
            !crosses_earlier_steps(
                &[s0.clone(), s1.clone()],
                &disjoint_on_x,
                5.,
                p_far_a,
                p_far_b,
                false,
                TOL,
            ),
            "disjoint stretch on the same supporting line must stay allowed"
        );

        // 4. Closing back onto steps[0].start_point is allowed when is_closing_target is true,
        //    and refused when it is an intermediate non-closing step.
        let s2 = straight_kept_step(
            [top, back],
            [StepEndpoint::Existing(v[2]), StepEndpoint::Existing(v[3])],
            [p2, p3],
            [None, None],
            &search_box,
        );
        let closing = line_walk_curve(p3, -Vector3::Y, &search_box);
        assert!(
            !crosses_earlier_steps(
                &[s0.clone(), s1.clone(), s2.clone()],
                &closing,
                10.,
                p3,
                p0,
                true,
                TOL,
            ),
            "closing onto the start vertex must be allowed"
        );
        assert!(
            crosses_earlier_steps(&[s0, s1, s2], &closing, 10., p3, p0, false, TOL,),
            "touching steps[0].start_point on a non-closing step must be refused"
        );

        // 5. Periodic circle: travel past a full turn is refused, and wrapping overlap across
        //    seam u = 0 with an earlier arc is refused.
        let circ_r = 5.;
        let circ_first = circle_walk_curve(Point3::ZERO, Vector3::Z, Vector3::X, circ_r, 0., 1.);
        let full = circ_first.period.expect("circle period");
        assert!(
            crosses_earlier_steps(
                &[],
                &circ_first,
                full + 0.5,
                Point3::new(circ_r, 0., 0.),
                Point3::new(circ_r, 0., 0.),
                false,
                TOL,
            ),
            "periodic step exceeding one full turn must be refused"
        );
        let first_travel = 0.25 * full;
        let first_end = circ_first.point_at_travel(first_travel);
        let first_mid = circ_first.point_at_travel(0.5 * first_travel);
        let first_step = synthetic_step(
            [top, front],
            [StepEndpoint::Existing(v[0]), StepEndpoint::Existing(v[1])],
            [Point3::new(circ_r, 0., 0.), first_end, first_mid],
            circ_first,
            first_travel,
        );
        // Second arc starts at 3/4 turn and wraps across 0 into [0, 1/8 turn], overlapping first_step.
        let circ_wrap = circle_walk_curve(
            Point3::ZERO,
            Vector3::Z,
            Vector3::X,
            circ_r,
            0.75 * full,
            1.,
        );
        let wrap_travel = 0.375 * full;
        assert!(
            crosses_earlier_steps(
                &[first_step],
                &circ_wrap,
                wrap_travel,
                circ_wrap.point_at_travel(0.),
                circ_wrap.point_at_travel(wrap_travel),
                false,
                TOL,
            ),
            "periodic arc wrapping across u = 0 into an earlier arc must be refused"
        );

        // 6. A disjoint periodic arc that wraps across seam u = 0 while staying clear of the
        //    earlier arc [1/4, 1/2] must stay allowed.
        let circ_mid = circle_walk_curve(
            Point3::ZERO,
            Vector3::Z,
            Vector3::X,
            circ_r,
            0.25 * full,
            1.,
        );
        let mid_travel = 0.25 * full;
        let mid_step = synthetic_step(
            [top, front],
            [StepEndpoint::Existing(v[0]), StepEndpoint::Existing(v[1])],
            [
                circ_mid.point_at_travel(0.),
                circ_mid.point_at_travel(mid_travel),
                circ_mid.point_at_travel(0.5 * mid_travel),
            ],
            circ_mid,
            mid_travel,
        );
        assert!(
            !crosses_earlier_steps(
                &[mid_step],
                &circ_wrap,
                wrap_travel,
                circ_wrap.point_at_travel(0.),
                circ_wrap.point_at_travel(wrap_travel),
                false,
                TOL,
            ),
            "disjoint periodic arc wrapping across seam u = 0 must stay allowed"
        );
    }

    #[test]
    fn support_pruning_fallback_is_start_order_independent() {
        let (f, e, v) = harvest_keys();
        let (top, front, left, decoy_y, decoy_x) = (f[0], f[1], f[2], f[3], f[4]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );
        surfaces.insert(
            decoy_x,
            plane_surface(Point3::new(-2., 0., 0.), -Vector3::X, Vector3::Y),
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);

        let start_top = StartCorner {
            vertex: v[0],
            position: p_tl,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            // Outward -Y finds a spurious walk via decoy_y (y = 0) and decoy_x (x = -2);
            // only the inward +Y shortening walk matches front and left at (0, 6, 10).
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_tl.clone()),
        };
        let start_front = StartCorner {
            vertex: v[1],
            position: p_tf,
            group: front,
            other_group: top,
            kept_edge: Some(e[1]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
            inward_walk_curve: None,
        };
        let start_left = StartCorner {
            vertex: v[2],
            position: p_fl,
            group: left,
            other_group: front,
            kept_edge: Some(e[2]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
            inward_walk_curve: None,
        };

        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p_tf,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[2],
                position: p_fl,
                group: front,
                other_group: left,
                kept_edge: Some(e[2]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p_tl,
                group: left,
                other_group: top,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                inward_walk_curve: Some(inward_tl),
            },
        ];

        // Order A solves `top` first (outward walk succeeds before `left` is solved, then
        // `SolvedSupport::rebuild` empties `top` and triggers its inward fallback);
        // Order B solves `left` and `front` first (support prunes `top`'s outward walk directly).
        let build = |starts: Vec<StartCorner>| OpeningProblem {
            groups: BTreeSet::from([top, front, left, decoy_y, decoy_x]),
            group_members: BTreeMap::new(),
            surfaces: surfaces.clone(),
            search_box,
            tolerance: TOL,
            starts,
            ends: ends.clone(),
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let closure_a = solve_opening_with_caps(
            &build(vec![
                start_top.clone(),
                start_front.clone(),
                start_left.clone(),
            ]),
            |_, _| false,
            DEFAULT_CAPS,
            None,
        )
        .expect("order A (top first) must recover inward fallback after support empties top");
        let closure_b = solve_opening_with_caps(
            &build(vec![start_left, start_front, start_top]),
            |_, _| false,
            DEFAULT_CAPS,
            None,
        )
        .expect("order B (left/front first) must find the same inward fallback");

        let expected = Point3::new(0., 6., 10.);
        assert_eq!(closure_a.new_vertices.len(), 1);
        assert_eq!(closure_b.new_vertices.len(), 1);
        assert!(
            (closure_a.new_vertices[0] - expected).length() <= 10. * TOL,
            "order A corner should sit at (0, 6, 10), got {:?}",
            closure_a.new_vertices[0]
        );
        assert!(
            (closure_b.new_vertices[0] - expected).length() <= 10. * TOL,
            "order B corner should sit at (0, 6, 10), got {:?}",
            closure_b.new_vertices[0]
        );
        assert_eq!(closure_a.edges.len(), closure_b.edges.len());
        assert_eq!(
            edge_face_pairs(&closure_a),
            edge_face_pairs(&closure_b),
            "both start orders must produce the same edge face pairs"
        );
        assert_eq!(
            edge_face_pairs(&closure_a),
            BTreeSet::from([
                sorted_pair(top, left),
                sorted_pair(top, front),
                sorted_pair(front, left),
            ])
        );
    }

    fn sorted_pair(a: FaceKey, b: FaceKey) -> [FaceKey; 2] {
        if a <= b { [a, b] } else { [b, a] }
    }

    fn edge_face_pairs(closure: &OpeningClosure) -> BTreeSet<[FaceKey; 2]> {
        closure
            .edges
            .iter()
            .map(|e| sorted_pair(e.faces[0], e.faces[1]))
            .collect()
    }

    #[test]
    fn support_pruning_three_start_reopens_pruned_start_after_fallback_in_both_orders() {
        // Three-start case (Y = top, X = front, Z = left):
        // - `top` (Y) solves first via an outward detour hitting `decoy_y` (y = 0) and `decoy_m`
        //   (x = 2), producing a step `(top, front)` from `(2, 6, 10)` to `(4, 6, 10)`.
        // - `front` (X, `KeptWalk::None`) has two routes: a decoy route via `decoy_m`/`decoy_z`
        //   whose `(front, top)` step matches Y's outward detour, and the true route straight to
        //   `(0, 6, 10)` which matches Y's inward fallback. When Y solves before X, Y's outward
        //   support prunes X's true route.
        // - `left` (Z) only closes at `(0, 6, 10)`, emptying Y and triggering Y's inward fallback.
        //   X must reopen and recover its pruned true route in every start order.
        let (f, e, v) = harvest_keys();
        let (top, front, left, decoy_y, decoy_m, decoy_z) = (f[0], f[1], f[2], f[3], f[4], f[5]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );
        surfaces.insert(
            decoy_m,
            plane_surface(Point3::new(2., 0., 0.), -Vector3::X, Vector3::Y),
        );
        // Plane `-y + 2z = 10` meets `front` (y = 6) at `z = 8` (between v[2] and top) and `top`
        // (z = 10) at `y = 10` (outside `[0, 6]`), so it gives X a decoy route without colliding
        // with v[2] or matching Y's outward `(0, 4, 10) -> (0, 0, 10)` step.
        let decoy_z_n = Vector3::new(0., -1., 2.).normalize();
        surfaces.insert(
            decoy_z,
            plane_surface(Point3::new(0., 6., 8.), decoy_z_n, Vector3::X),
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);

        let start_y = StartCorner {
            vertex: v[0],
            position: p_tl,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_tl.clone()),
        };
        let start_x = StartCorner {
            vertex: v[1],
            position: p_tf,
            group: front,
            other_group: top,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let start_z = StartCorner {
            vertex: v[2],
            position: p_fl,
            group: left,
            other_group: front,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };

        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p_tf,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[2],
                position: p_fl,
                group: front,
                other_group: left,
                kept_edge: Some(e[2]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p_tl,
                group: left,
                other_group: top,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                inward_walk_curve: Some(inward_tl),
            },
        ];

        let expected_pairs = BTreeSet::from([
            sorted_pair(top, left),
            sorted_pair(top, front),
            sorted_pair(front, left),
        ]);
        let expected_corner = Point3::new(0., 6., 10.);

        for (label, starts) in [
            (
                "Y, X, Z",
                vec![start_y.clone(), start_x.clone(), start_z.clone()],
            ),
            ("X, Y, Z", vec![start_x, start_y, start_z]),
        ] {
            let problem = OpeningProblem {
                groups: BTreeSet::from([top, front, left, decoy_y, decoy_m, decoy_z]),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: BTreeMap::new(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let closure = solve_opening_with_caps(&problem, |_, _| false, DEFAULT_CAPS, None)
                .unwrap_or_else(|e| panic!("order {label} must close, got {e:?}"));
            assert_eq!(closure.new_vertices.len(), 1, "order {label}");
            assert!(
                (closure.new_vertices[0] - expected_corner).length() <= 10. * TOL,
                "order {label} corner {:?} != {expected_corner:?}",
                closure.new_vertices[0]
            );
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "order {label} edge face pairs must match"
            );
        }
    }

    #[test]
    fn support_pruning_tried_start_triggers_other_solved_starts_untried_fallback() {
        // Tried start A (`front`, `KeptWalk::None`) solves first with the walk that pairs with B's
        // (`top`'s) inward fallback; B solves second with an outward detour onto unsolved decoy
        // group `decoy_y` that never steps onto A. Support filtering empties A (`Exhausted`) while
        // B is untouched and still has an untried inward fallback; B's fallback must run before
        // refusing in both schedules.
        let (f, e, v) = harvest_keys();
        let (top, front, left, right, decoy_y) = (f[0], f[1], f[2], f[3], f[4]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            right,
            plane_surface(Point3::new(10., 0., 0.), Vector3::X, Vector3::Y),
        );
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let p_tr_start = Point3::new(10., 4., 10.);
        let p_tr_end = Point3::new(10., 2., 10.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);

        let start_a = StartCorner {
            vertex: v[1],
            position: p_tf,
            group: front,
            other_group: top,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let start_b = StartCorner {
            vertex: v[0],
            position: p_tl,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_tl.clone()),
        };
        let start_d = StartCorner {
            vertex: v[4],
            position: p_tr_start,
            group: top,
            other_group: right,
            kept_edge: Some(e[4]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_start, -Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };
        let start_c = StartCorner {
            vertex: v[2],
            position: p_fl,
            group: left,
            other_group: front,
            kept_edge: Some(e[2]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
            inward_walk_curve: None,
        };
        let start_r = StartCorner {
            vertex: v[3],
            position: p_tr_end,
            group: right,
            other_group: top,
            kept_edge: Some(e[3]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_end, Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };

        // `top` has two starts (`B` and `D`) and two ends (`v[1]` on front, `v[3]` on right).
        // `B`'s outward walk closes on `v[3]` via `decoy_y` without ever touching `front` (A), so
        // when `A` solves first and `B`+`D` solve second, `rebuild` empties `A` (`Exhausted`)
        // while `B` is untouched and still has its untried inward fallback onto `v[1]`.
        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p_tf,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[3],
                position: p_tr_end,
                group: top,
                other_group: right,
                kept_edge: Some(e[3]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_end, Vector3::Y, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[2],
                position: p_fl,
                group: front,
                other_group: left,
                kept_edge: Some(e[2]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p_tl,
                group: left,
                other_group: top,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                inward_walk_curve: Some(inward_tl),
            },
            EndCorner {
                vertex: v[4],
                position: p_tr_start,
                group: right,
                other_group: top,
                kept_edge: Some(e[4]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_start, -Vector3::Y, &search_box)),
                inward_walk_curve: None,
            },
        ];

        let expected_pairs = BTreeSet::from([
            sorted_pair(top, left),
            sorted_pair(top, front),
            sorted_pair(front, left),
            sorted_pair(top, right),
        ]);
        let expected_corner = Point3::new(0., 6., 10.);

        for (label, expected_first_group, b_idx, starts) in [
            (
                "A, B, D, C, R",
                front,
                1usize,
                vec![
                    start_a.clone(),
                    start_b.clone(),
                    start_d.clone(),
                    start_c.clone(),
                    start_r.clone(),
                ],
            ),
            (
                "B, D, A, C, R",
                top,
                0usize,
                vec![start_b, start_d, start_a, start_c, start_r],
            ),
        ] {
            let problem = OpeningProblem {
                groups: BTreeSet::from([top, front, left, right, decoy_y]),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: BTreeMap::new(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let mut trace = WalkSearchTrace {
                force_input_order: true,
                ..WalkSearchTrace::default()
            };
            let closure =
                solve_opening_with_trace(&problem, |_, _| false, DEFAULT_CAPS, &mut trace)
                    .unwrap_or_else(|e| panic!("order {label} must close, got {e:?}"));
            assert_eq!(
                trace.group_finish_order.first().copied(),
                Some(expected_first_group),
                "order {label} must actually finish {expected_first_group:?} first; got {:?}",
                trace.group_finish_order
            );
            assert!(
                trace.stages_ran[b_idx].contains(&SearchStage::Inward),
                "order {label} must run B's inward fallback; got {:?}",
                trace.stages_ran[b_idx]
            );
            assert_eq!(closure.new_vertices.len(), 1, "order {label}");
            assert!(
                (closure.new_vertices[0] - expected_corner).length() <= 10. * TOL,
                "order {label} corner {:?} != {expected_corner:?}",
                closure.new_vertices[0]
            );
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "order {label} edge face pairs must match"
            );
        }
    }

    #[test]
    fn support_pruning_simultaneous_reopen_refreshes_waiting_start_in_both_orders() {
        // Simultaneous reopening of two starts (Y = top, X = front, Z = left):
        // - `top` (Y) has an outward detour onto `decoy_y`/`decoy_m` and an inward fallback to
        //   `(0, 6, 10)`.
        // - `front` (X) has a continued kept edge along `(front, top)` AND an untried inward
        //   fallback (pointing away from the corner). Its primary walk has both a decoy route
        //   matching Y's outward detour and the true route matching Y's inward fallback.
        // - When Y solves first, Y's outward support prunes X's true primary walk; Z then empties
        //   both X and Y, reopening both together. Even when Y runs before X after reopening,
        //   waiting start X must still rerun its primary walk (and preserve its inward target)
        //   so both start schedules close identically.
        let (f, e, v) = harvest_keys();
        let (top, front, left, decoy_y, decoy_m, decoy_z) = (f[0], f[1], f[2], f[3], f[4], f[5]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );
        surfaces.insert(
            decoy_m,
            plane_surface(Point3::new(2., 0., 0.), -Vector3::X, Vector3::Y),
        );
        let decoy_z_n = Vector3::new(0., -1., 2.).normalize();
        surfaces.insert(
            decoy_z,
            plane_surface(Point3::new(0., 6., 8.), decoy_z_n, Vector3::X),
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);
        let mut inward_tf = line_walk_curve(p_tf, Vector3::X, &search_box);
        inward_tf.max_travel_override = Some(2.);

        let start_y = StartCorner {
            vertex: v[0],
            position: p_tl,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_tl.clone()),
        };
        let start_x = StartCorner {
            vertex: v[1],
            position: p_tf,
            group: front,
            other_group: top,
            kept_edge: Some(e[1]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
            inward_walk_curve: Some(inward_tf),
        };
        let start_z = StartCorner {
            vertex: v[2],
            position: p_fl,
            group: left,
            other_group: front,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };

        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p_tf,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[2],
                position: p_fl,
                group: front,
                other_group: left,
                kept_edge: Some(e[2]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p_tl,
                group: left,
                other_group: top,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                inward_walk_curve: Some(inward_tl),
            },
        ];

        let expected_pairs = BTreeSet::from([
            sorted_pair(top, left),
            sorted_pair(top, front),
            sorted_pair(front, left),
        ]);
        let expected_corner = Point3::new(0., 6., 10.);

        for (label, expected_first_group, y_idx, x_idx, starts) in [
            (
                "Y, X, Z",
                top,
                0usize,
                1usize,
                vec![start_y.clone(), start_x.clone(), start_z.clone()],
            ),
            (
                "X, Y, Z",
                front,
                1usize,
                0usize,
                vec![start_x, start_y, start_z],
            ),
        ] {
            let problem = OpeningProblem {
                groups: BTreeSet::from([top, front, left, decoy_y, decoy_m, decoy_z]),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: BTreeMap::new(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let mut trace = WalkSearchTrace {
                force_input_order: true,
                ..WalkSearchTrace::default()
            };
            let closure =
                solve_opening_with_trace(&problem, |_, _| false, DEFAULT_CAPS, &mut trace)
                    .unwrap_or_else(|e| panic!("order {label} must close, got {e:?}"));
            assert_eq!(
                trace.group_finish_order.first().copied(),
                Some(expected_first_group),
                "order {label} must finish {expected_first_group:?} first; got {:?}",
                trace.group_finish_order
            );
            assert!(
                trace.stages_ran[y_idx].contains(&SearchStage::Inward),
                "order {label} must run Y's inward fallback; got {:?}",
                trace.stages_ran[y_idx]
            );
            if expected_first_group == top {
                let x_primary_runs = trace.stages_ran[x_idx]
                    .iter()
                    .filter(|&&s| s == SearchStage::Primary)
                    .count();
                assert!(
                    x_primary_runs >= 2,
                    "order {label}: stale waiting start X must rerun Primary after Y expands; got {:?}",
                    trace.stages_ran[x_idx]
                );
                assert!(
                    trace.stages_ran[x_idx].contains(&SearchStage::Inward),
                    "order {label}: stale waiting start X must still run its requested Inward target; got {:?}",
                    trace.stages_ran[x_idx]
                );
            }
            assert_eq!(closure.new_vertices.len(), 1, "order {label}");
            assert!(
                (closure.new_vertices[0] - expected_corner).length() <= 10. * TOL,
                "order {label} corner {:?} != {expected_corner:?}",
                closure.new_vertices[0]
            );
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "order {label} edge face pairs must match"
            );
        }
    }

    #[test]
    fn support_pruning_targeted_expansion_skips_unrelated_start_fallback_in_both_orders() {
        // Two independent components in one opening:
        // - Component 1 (`top`, `front`, `left`, `right`, `decoy_y`): tried start A (`front`) is
        //   emptied when `top` solves via its outward detour, triggering targeted expansion of
        //   B (`top`) to its inward fallback.
        // - Component 2 (in a rotated local `(u, v, w)` frame around `(34, 24, 14)` so none of its
        //   surfaces meet Component 1 rays inside `search_box`: `extra_top` `w = 0`, `extra_left`
        //   `u = -2`, `extra_right` `u = +2`, and `extra_cyl` radius-2 cylinder along `u` at
        //   `v^2 + w^2 = 4`): unrelated start Z on `extra_top` closes cleanly in `+v` (`Primary`),
        //   and its real `Inward` stage (`shortens_kept = true` along `-v`, crossing `extra_cyl`
        //   strictly inside `(0, 4)` at local `(-2, -2, 0)`) forms a genuine second closure that
        //   turns the opening `Ambiguous` when forced.
        // Targeted expansion along the blocking closure must never run Z's inward fallback in
        // either start order.
        let (mut filleted, _) = crate::cuboid(10., 10., 10.).expect("cuboid builds");
        let edges_to_fillet: Vec<EdgeKey> = filleted.edges().take(3).map(|(k, _)| k).collect();
        for ek in edges_to_fillet {
            if filleted.edges().any(|(k, _)| k == ek) {
                let _ = crate::fillet(&mut filleted, &[ek], 1.);
            }
        }
        let f: Vec<FaceKey> = filleted.faces().map(|(k, _)| k).collect();
        let e: Vec<EdgeKey> = filleted.edges().map(|(k, _)| k).collect();
        let v: Vec<golf_core::part::VertexKey> = filleted.vertices().map(|(k, _)| k).collect();
        assert!(f.len() >= 9 && e.len() >= 10 && v.len() >= 9);
        let (top, front, left, right, decoy_y, extra_top, extra_cyl, extra_left, extra_right) =
            (f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7], f[8]);
        let search_box = Aabb {
            min: Point3::new(-6., -6., -6.),
            max: Point3::new(38., 38., 38.),
        };

        // Orthonormal frame for Component 2 placed at (34, 24, 14) so none of its surfaces
        // intersect any Component 1 ray inside `search_box`.
        let ax = Vector3::new(1., 1., 1.).normalize();
        let ay = Vector3::new(1., -1., 0.).normalize();
        let az = Vector3::new(1., 1., -2.).normalize();
        let c2 = Point3::new(34., 24., 14.);
        let p2 = |u: f64, v: f64, w: f64| c2 + ax * u + ay * v + az * w;

        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            right,
            plane_surface(Point3::new(10., 0., 0.), Vector3::X, Vector3::Y),
        );
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );
        surfaces.insert(extra_top, plane_surface(c2, az, ax));
        surfaces.insert(extra_left, plane_surface(p2(-2., 0., 0.), -ax, ay));
        surfaces.insert(extra_right, plane_surface(p2(2., 0., 0.), ax, ay));
        let cyl_iso = golf_core::geometry::isometry_from_axes(c2, ax, ay).expect("cyl iso");
        let cyl = golf_core::geometry::Cylinder::new(2.).expect("radius 2 cylinder");
        surfaces.insert(
            extra_cyl,
            PreparedSurface {
                surface: Placed::new(
                    Surface::Cylinder(cyl),
                    golf_spaces::Rigid::new(cyl_iso).expect("rigid"),
                ),
                shift: [0., 0.],
                replaced: false,
                same_sense: true,
                tolerance: TOL,
            },
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let p_tr_start = Point3::new(10., 4., 10.);
        let p_tr_end = Point3::new(10., 2., 10.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);

        let p_ztl = p2(-2., 0., 0.);
        let p_ztr = p2(2., 0., 0.);
        let p_zcl = p2(-2., 0., -2.);
        let p_zcr = p2(2., 0., -2.);
        let z_primary = line_walk_curve(p_ztl, ay, &search_box);
        let mut z_inward = line_walk_curve(p_ztl, -ay, &search_box);
        z_inward.max_travel_override = Some(4.);

        let start_a = StartCorner {
            vertex: v[1],
            position: p_tf,
            group: front,
            other_group: top,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let start_b = StartCorner {
            vertex: v[0],
            position: p_tl,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_tl.clone()),
        };
        let start_d = StartCorner {
            vertex: v[4],
            position: p_tr_start,
            group: top,
            other_group: right,
            kept_edge: Some(e[4]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_start, -Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };
        let start_c = StartCorner {
            vertex: v[2],
            position: p_fl,
            group: left,
            other_group: front,
            kept_edge: Some(e[2]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
            inward_walk_curve: None,
        };
        let start_r = StartCorner {
            vertex: v[3],
            position: p_tr_end,
            group: right,
            other_group: top,
            kept_edge: Some(e[3]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_end, Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };
        let start_z = StartCorner {
            vertex: v[5],
            position: p_ztl,
            group: extra_top,
            other_group: extra_left,
            kept_edge: Some(e[5]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(z_primary.clone()),
            inward_walk_curve: Some(z_inward.clone()),
        };
        let start_zl = StartCorner {
            vertex: v[6],
            position: p_zcl,
            group: extra_left,
            other_group: extra_cyl,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let start_zr = StartCorner {
            vertex: v[7],
            position: p_ztr,
            group: extra_right,
            other_group: extra_top,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let start_zc = StartCorner {
            vertex: v[8],
            position: p_zcr,
            group: extra_cyl,
            other_group: extra_right,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };

        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p_tf,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[3],
                position: p_tr_end,
                group: top,
                other_group: right,
                kept_edge: Some(e[3]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_end, Vector3::Y, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[2],
                position: p_fl,
                group: front,
                other_group: left,
                kept_edge: Some(e[2]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p_tl,
                group: left,
                other_group: top,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                inward_walk_curve: Some(inward_tl),
            },
            EndCorner {
                vertex: v[4],
                position: p_tr_start,
                group: right,
                other_group: top,
                kept_edge: Some(e[4]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_start, -Vector3::Y, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[7],
                position: p_ztr,
                group: extra_top,
                other_group: extra_right,
                kept_edge: Some(e[7]),
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[5],
                position: p_ztl,
                group: extra_left,
                other_group: extra_top,
                kept_edge: Some(e[5]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(z_primary),
                inward_walk_curve: Some(z_inward),
            },
            EndCorner {
                vertex: v[8],
                position: p_zcr,
                group: extra_right,
                other_group: extra_cyl,
                kept_edge: Some(e[8]),
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[6],
                position: p_zcl,
                group: extra_cyl,
                other_group: extra_left,
                kept_edge: Some(e[6]),
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            },
        ];

        let all_groups = BTreeSet::from([
            top,
            front,
            left,
            right,
            decoy_y,
            extra_top,
            extra_cyl,
            extra_left,
            extra_right,
        ]);

        // Block the 3/4-turn arcs over the top of `extra_cyl` (`w = +2`) with a kept edge so only
        // the two bottom quarter-arcs (`+ay` for `Primary`, `-ay` for `Inward`) are valid.
        let make_kept_line = |ek: EdgeKey, faces: Vec<FaceKey>, a: Point3, b: Point3| {
            let (line, iso) = golf_core::geometry::Line::between(&a, &b).expect("kept line");
            let len = line.length();
            let placed = Placed::new(
                golf_core::geometry::Curve::Line(line),
                golf_spaces::Rigid::new(iso).expect("rigid"),
            );
            KeptEdgeSegment {
                edge: ek,
                faces,
                curve: golf_core::geometry::SpaceCurve::Free(std::sync::Arc::new(placed)),
                range: (0., len),
                bounds: Some(two_point_aabb(a, b)),
            }
        };
        let mut kept_edges: BTreeMap<FaceKey, Vec<KeptEdgeSegment>> = BTreeMap::new();
        kept_edges.insert(
            extra_cyl,
            vec![make_kept_line(
                e[9],
                vec![extra_cyl],
                p2(-3., 0., 2.),
                p2(3., 0., 2.),
            )],
        );

        // Control: forcing Z's real `SearchStage::Inward` (`shortens_kept = true`) to run
        // alongside `Primary` must produce two valid closures and refuse `Ambiguous`.
        let control_problem = OpeningProblem {
            groups: all_groups.clone(),
            group_members: BTreeMap::new(),
            surfaces: surfaces.clone(),
            search_box,
            tolerance: TOL,
            starts: vec![
                start_z.clone(),
                start_zl.clone(),
                start_zr.clone(),
                start_zc.clone(),
                start_b.clone(),
                start_d.clone(),
                start_a.clone(),
                start_c.clone(),
                start_r.clone(),
            ],
            ends: ends.clone(),
            kept_edges: kept_edges.clone(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };
        let mut control_trace = WalkSearchTrace {
            force_input_order: true,
            force_target_stages: BTreeMap::from([(0usize, SearchStage::Inward)]),
            ..WalkSearchTrace::default()
        };
        let control_err = solve_opening_with_trace(
            &control_problem,
            |_, _| false,
            DEFAULT_CAPS,
            &mut control_trace,
        )
        .expect_err("forcing Z's real Inward stage alongside Primary must refuse Ambiguous");
        assert!(
            matches!(
                control_err,
                OpError::RemoveFailed {
                    reason: RemoveReason::Ambiguous,
                    ..
                }
            ),
            "expected Ambiguous when Z's real Inward stage runs, got {control_err:?}"
        );
        assert!(
            control_trace.stages_ran[0].contains(&SearchStage::Inward),
            "control must actually exercise Z's real Inward stage; got {:?}",
            control_trace.stages_ran[0]
        );

        let expected_pairs = BTreeSet::from([
            sorted_pair(top, left),
            sorted_pair(top, front),
            sorted_pair(front, left),
            sorted_pair(top, right),
            sorted_pair(extra_top, extra_left),
            sorted_pair(extra_top, extra_cyl),
            sorted_pair(extra_top, extra_right),
            sorted_pair(extra_left, extra_cyl),
            sorted_pair(extra_right, extra_cyl),
        ]);

        for (label, expected_first_group, z_before_top, z_idx, starts) in [
            (
                "A, Z, ZL, ZR, ZC, B, D, C, R",
                front,
                false,
                1usize,
                vec![
                    start_a.clone(),
                    start_z.clone(),
                    start_zl.clone(),
                    start_zr.clone(),
                    start_zc.clone(),
                    start_b.clone(),
                    start_d.clone(),
                    start_c.clone(),
                    start_r.clone(),
                ],
            ),
            (
                "ZL, ZR, Z, ZC, B, D, A, C, R",
                extra_left,
                true,
                2usize,
                vec![
                    start_zl, start_zr, start_z, start_zc, start_b, start_d, start_a, start_c,
                    start_r,
                ],
            ),
        ] {
            let problem = OpeningProblem {
                groups: all_groups.clone(),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: kept_edges.clone(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let mut trace = WalkSearchTrace {
                force_input_order: true,
                ..WalkSearchTrace::default()
            };
            let closure =
                solve_opening_with_trace(&problem, |_, _| false, DEFAULT_CAPS, &mut trace)
                    .unwrap_or_else(|e| {
                        panic!("order {label} must close (not Ambiguous), got {e:?}")
                    });
            assert_eq!(
                trace.group_finish_order.first().copied(),
                Some(expected_first_group),
                "order {label} must finish {expected_first_group:?} first; got {:?}",
                trace.group_finish_order
            );
            if z_before_top {
                let z_pos = trace
                    .group_finish_order
                    .iter()
                    .position(|&g| g == extra_top)
                    .expect("extra_top must finish");
                let top_pos = trace
                    .group_finish_order
                    .iter()
                    .position(|&g| g == top)
                    .expect("top must finish");
                assert!(
                    z_pos < top_pos,
                    "order {label}: unrelated start Z must solve before Component 1 expands; got {:?}",
                    trace.group_finish_order
                );
            }
            assert_eq!(
                trace.stages_ran[z_idx],
                vec![SearchStage::Primary],
                "order {label}: unrelated start Z must never expand its inward fallback"
            );
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "order {label} edge face pairs must match"
            );
        }
    }

    #[test]
    fn support_pruning_filter_restored_support_invalidates_pruned_start_in_both_orders() {
        // Support growth through filtering:
        // 1. `front` (G) solves first while `top` (H) is unsolved, keeping both its true walk
        //    (via `(0, 6, 10)`) and its decoy walk (via `decoy_m` at `x = 2` and `decoy_z` at
        //    `z = 8`).
        // 2. `top` (H) solves second via its outward detour matching only `front`'s decoy walk;
        //    arc-consistency filtering drops `front`'s true walk (`filter_missing_groups[G] = {H}`)
        //    and publishes `SolvedSupport[G]` with only the decoy step onto `left` (S).
        // 3. `left` (S) solves third: its true walk through `(0, 6, 10)` is pruned against `G`
        //    (`pruned_groups[S] = {G}` without `H`) while its decoy walk via `decoy_z`/`decoy_y`
        //    succeeds.
        // 4. Final filtering empties the decoy detour and expands `H` to `Inward`. Propagating
        //    `bump_group_growth(H)` through `filter_missing_groups[G]` bumps `G` and invalidates
        //    `S`, so `S` reruns `Primary` and recovers its true walk in both start orders.
        let (f, e, v) = harvest_keys();
        let (top, front, left, decoy_y, decoy_m, decoy_z) = (f[0], f[1], f[2], f[3], f[4], f[5]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );
        surfaces.insert(
            decoy_m,
            plane_surface(Point3::new(2., 0., 0.), -Vector3::X, Vector3::Y),
        );
        let decoy_z_n = Vector3::new(0., -1., 2.).normalize();
        surfaces.insert(
            decoy_z,
            plane_surface(Point3::new(0., 6., 8.), decoy_z_n, Vector3::X),
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);

        let start_g = StartCorner {
            vertex: v[1],
            position: p_tf,
            group: front,
            other_group: top,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let start_h = StartCorner {
            vertex: v[0],
            position: p_tl,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_tl.clone()),
        };
        let start_s = StartCorner {
            vertex: v[2],
            position: p_fl,
            group: left,
            other_group: front,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };

        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p_tf,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[2],
                position: p_fl,
                group: front,
                other_group: left,
                kept_edge: Some(e[2]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p_tl,
                group: left,
                other_group: top,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                inward_walk_curve: Some(inward_tl),
            },
        ];

        let expected_pairs = BTreeSet::from([
            sorted_pair(top, left),
            sorted_pair(top, front),
            sorted_pair(front, left),
        ]);
        let expected_corner = Point3::new(0., 6., 10.);

        for (label, expected_first_group, s_idx, expect_s_rerun, starts) in [
            (
                "G, H, S",
                front,
                2usize,
                true,
                vec![start_g.clone(), start_h.clone(), start_s.clone()],
            ),
            (
                "S, G, H",
                left,
                0usize,
                false,
                vec![start_s, start_g, start_h],
            ),
        ] {
            let problem = OpeningProblem {
                groups: BTreeSet::from([top, front, left, decoy_y, decoy_m, decoy_z]),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: BTreeMap::new(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let mut trace = WalkSearchTrace {
                force_input_order: true,
                ..WalkSearchTrace::default()
            };
            let closure =
                solve_opening_with_trace(&problem, |_, _| false, DEFAULT_CAPS, &mut trace)
                    .unwrap_or_else(|e| panic!("order {label} must close, got {e:?}"));
            assert_eq!(
                trace.group_finish_order.first().copied(),
                Some(expected_first_group),
                "order {label} must finish {expected_first_group:?} first; got {:?}",
                trace.group_finish_order
            );
            if expect_s_rerun {
                let s_primary_runs = trace.stages_ran[s_idx]
                    .iter()
                    .filter(|&&st| st == SearchStage::Primary)
                    .count();
                assert!(
                    s_primary_runs >= 2,
                    "order {label}: S pruned against filter-shrunk G must rerun Primary after H expands; got {:?}",
                    trace.stages_ran[s_idx]
                );
            }
            assert_eq!(closure.new_vertices.len(), 1, "order {label}");
            assert!(
                (closure.new_vertices[0] - expected_corner).length() <= 10. * TOL,
                "order {label} corner {:?} != {expected_corner:?}",
                closure.new_vertices[0]
            );
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "order {label} edge face pairs must match"
            );
        }
    }

    #[test]
    fn support_pruning_empty_primary_does_not_auto_advance_to_inward_in_both_orders() {
        // Start X (`front`, with untried `Inward`) steps onto `top` (starts B and D; B has an
        // untried `Inward` and both B and D solve `Primary` onto `right` without stepping onto
        // `front`). Whether X is emptied during its walk (`B, D, R, X, Z`) or by arc-consistency
        // filtering (`X, B, D, R, Z`), both paths follow the same rule: expand the blocking
        // closure (B) first, leaving X at `Primary`, and expand X's own `Inward` only when the
        // blocking closure is exhausted (Part B).
        let (f, e, v) = harvest_keys();
        let (top, front, left, right, decoy_y) = (f[0], f[1], f[2], f[3], f[4]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        // Vertical cylinder centered at `(10, 1, z)` with radius 2 stays inside `y in [-1, 3]`,
        // so `top`'s primary walks along `decoy_y` (`y = 0`) and `right` can never geometrically
        // cross `front` (`y = 6`).
        let right_iso = golf_core::geometry::isometry_from_axes(
            Point3::new(10., 1., 0.),
            Vector3::Z,
            Vector3::X,
        )
        .expect("right cyl iso");
        surfaces.insert(
            right,
            PreparedSurface {
                surface: Placed::new(
                    Surface::Cylinder(
                        golf_core::geometry::Cylinder::new(2.).expect("radius 2 cylinder"),
                    ),
                    golf_spaces::Rigid::new(right_iso).expect("rigid"),
                ),
                shift: [0., 0.],
                replaced: false,
                same_sense: true,
                tolerance: TOL,
            },
        );
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );

        // Block the 3/4-turn arc on `right` at `(12, 1, 10)` so the circle between `v[3]` and
        // `v[4]` has only the short quarter-turn closure.
        let make_block = |ek: EdgeKey, face: FaceKey, a: Point3, b: Point3| {
            let (line, iso) = golf_core::geometry::Line::between(&a, &b).expect("block line");
            let len = line.length();
            let placed = Placed::new(
                golf_core::geometry::Curve::Line(line),
                golf_spaces::Rigid::new(iso).expect("rigid"),
            );
            KeptEdgeSegment {
                edge: ek,
                faces: vec![face],
                curve: golf_core::geometry::SpaceCurve::Free(std::sync::Arc::new(placed)),
                range: (0., len),
                bounds: Some(two_point_aabb(a, b)),
            }
        };
        let mut kept_edges: BTreeMap<FaceKey, Vec<KeptEdgeSegment>> = BTreeMap::new();
        kept_edges.insert(
            right,
            vec![make_block(
                e[5],
                right,
                Point3::new(12., 1., 9.),
                Point3::new(12., 1., 11.),
            )],
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let p_tr_start = Point3::new(10., 3., 10.);
        let p_tr_end = Point3::new(8., 1., 10.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);
        let mut inward_tf = line_walk_curve(p_tf, Vector3::X, &search_box);
        inward_tf.max_travel_override = Some(8.);

        let start_b = StartCorner {
            vertex: v[0],
            position: p_tl,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_tl.clone()),
        };
        let start_d = StartCorner {
            vertex: v[4],
            position: p_tr_start,
            group: top,
            other_group: right,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let start_x = StartCorner {
            vertex: v[1],
            position: p_tf,
            group: front,
            other_group: top,
            kept_edge: Some(e[1]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
            inward_walk_curve: Some(inward_tf),
        };
        let start_z = StartCorner {
            vertex: v[2],
            position: p_fl,
            group: left,
            other_group: front,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let start_r = StartCorner {
            vertex: v[3],
            position: p_tr_end,
            group: right,
            other_group: top,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };

        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p_tf,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[3],
                position: p_tr_end,
                group: top,
                other_group: right,
                kept_edge: None,
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[2],
                position: p_fl,
                group: front,
                other_group: left,
                kept_edge: Some(e[2]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p_tl,
                group: left,
                other_group: top,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                inward_walk_curve: Some(inward_tl),
            },
            EndCorner {
                vertex: v[4],
                position: p_tr_start,
                group: right,
                other_group: top,
                kept_edge: None,
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            },
        ];

        let expected_pairs = BTreeSet::from([
            sorted_pair(top, left),
            sorted_pair(top, front),
            sorted_pair(front, left),
            sorted_pair(top, right),
        ]);
        let expected_corner = Point3::new(0., 6., 10.);
        let all_groups = BTreeSet::from([top, front, left, right, decoy_y]);

        // Part A: B (`top`) has an untried Inward fallback, so whether X (`front`) is emptied
        // during its walk (`B, D, R, X, Z`) or by arc-consistency filtering (`X, B, D, R, Z`),
        // both paths must expand `top`'s blocking closure rather than advancing X into Inward.
        for (label, expected_first_group, b_idx, x_idx, z_idx, starts) in [
            (
                "Y (B, D), R, X, Z",
                top,
                0usize,
                3usize,
                4usize,
                vec![
                    start_b.clone(),
                    start_d.clone(),
                    start_r.clone(),
                    start_x.clone(),
                    start_z.clone(),
                ],
            ),
            (
                "Z, X, R, Y (B, D)",
                left,
                3usize,
                1usize,
                0usize,
                vec![
                    start_z.clone(),
                    start_x.clone(),
                    start_r.clone(),
                    start_b.clone(),
                    start_d.clone(),
                ],
            ),
            (
                "X, Y (B, D), R, Z",
                front,
                1usize,
                0usize,
                4usize,
                vec![
                    start_x.clone(),
                    start_b.clone(),
                    start_d.clone(),
                    start_r.clone(),
                    start_z.clone(),
                ],
            ),
        ] {
            let problem = OpeningProblem {
                groups: all_groups.clone(),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: kept_edges.clone(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let mut trace = WalkSearchTrace {
                force_input_order: true,
                ..WalkSearchTrace::default()
            };
            let closure =
                solve_opening_with_trace(&problem, |_, _| false, DEFAULT_CAPS, &mut trace)
                    .unwrap_or_else(|e| panic!("order {label} must close, got {e:?}"));
            assert_eq!(
                trace.group_finish_order.first().copied(),
                Some(expected_first_group),
                "order {label} must finish {expected_first_group:?} first; got {:?}",
                trace.group_finish_order
            );
            assert_eq!(
                trace.stages_ran[x_idx]
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>(),
                BTreeSet::from([SearchStage::Primary]),
                "order {label}: X must stay at Primary when Y has an untried fallback; got {:?}",
                trace.stages_ran[x_idx]
            );
            assert_eq!(
                trace.stages_ran[b_idx]
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>(),
                BTreeSet::from([SearchStage::Primary, SearchStage::Inward]),
                "order {label}: B must expand from Primary to Inward; got {:?}",
                trace.stages_ran[b_idx]
            );
            assert_eq!(
                trace.stages_ran[z_idx]
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>(),
                BTreeSet::from([SearchStage::Primary]),
                "order {label}: Z must stay at Primary; got {:?}",
                trace.stages_ran[z_idx]
            );
            assert_eq!(closure.new_vertices.len(), 1, "order {label}");
            assert!(
                (closure.new_vertices[0] - expected_corner).length() <= 10. * TOL,
                "order {label} corner {:?} != {expected_corner:?}",
                closure.new_vertices[0]
            );
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "order {label} edge face pairs must match"
            );
        }

        // Part B: when blocking group `top` has no inward fallback (so B and D exhaust after
        // `Coincident`), both the walk-pruned order (`B, D, X`) and the filter order (`X, B, D`)
        // must expand X's own stage to Inward before refusing.
        let exhausted_b = StartCorner {
            inward_walk_curve: None,
            ..start_b.clone()
        };
        for (label, x_idx, starts) in [
            (
                "exhausted Y (B, D), X",
                2usize,
                vec![exhausted_b.clone(), start_d.clone(), start_x.clone()],
            ),
            (
                "X, exhausted Y (B, D)",
                0usize,
                vec![start_x.clone(), exhausted_b, start_d.clone()],
            ),
        ] {
            let problem_b = OpeningProblem {
                groups: all_groups.clone(),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: kept_edges.clone(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let mut trace_b = WalkSearchTrace {
                force_input_order: true,
                ..WalkSearchTrace::default()
            };
            let _ = solve_opening_with_trace(&problem_b, |_, _| false, DEFAULT_CAPS, &mut trace_b);
            assert!(
                trace_b.stages_ran[x_idx].contains(&SearchStage::Inward),
                "Part B ({label}): once blocking group Y is exhausted, X must expand its own Inward stage; got {:?}",
                trace_b.stages_ran[x_idx]
            );
        }

        // Part C (mutual pruning): replace `right` with plane `x = 10` so in `X, B, D, R, Z`
        // B keeps its `right` primary walk while its overshoot past `v[3]` onto `front` at
        // `(10, 6, 10)` records `pruned_groups[B] = {front}`. Excluding emptied `untried` starts
        // from `to_expand` keeps X at `Primary` in both orders instead of expanding X alongside B.
        let mut mutual_surfaces = surfaces;
        mutual_surfaces.insert(
            right,
            plane_surface(Point3::new(10., 0., 0.), Vector3::X, Vector3::Y),
        );
        let p_mr_start = Point3::new(10., 2., 10.);
        let p_mr_end = Point3::new(10., 4., 10.);
        let start_md = StartCorner {
            vertex: v[4],
            position: p_mr_start,
            group: top,
            other_group: right,
            kept_edge: Some(e[4]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_mr_start, Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };
        let start_mr = StartCorner {
            vertex: v[3],
            position: p_mr_end,
            group: right,
            other_group: top,
            kept_edge: Some(e[3]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_mr_end, -Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };
        let mut mutual_ends = ends;
        mutual_ends[1] = EndCorner {
            vertex: v[3],
            position: p_mr_end,
            group: top,
            other_group: right,
            kept_edge: Some(e[3]),
            kept_edge_end: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        mutual_ends[4] = EndCorner {
            vertex: v[4],
            position: p_mr_start,
            group: right,
            other_group: top,
            kept_edge: Some(e[4]),
            kept_edge_end: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_mr_start, Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };
        for (label, expected_first_group, b_idx, x_idx, starts) in [
            (
                "mutual B, D, R, X, Z",
                top,
                0usize,
                3usize,
                vec![
                    start_b.clone(),
                    start_md.clone(),
                    start_mr.clone(),
                    start_x.clone(),
                    start_z.clone(),
                ],
            ),
            (
                "mutual X, B, D, R, Z",
                front,
                1usize,
                0usize,
                vec![start_x, start_b, start_md, start_mr, start_z],
            ),
        ] {
            let problem_c = OpeningProblem {
                groups: all_groups.clone(),
                group_members: BTreeMap::new(),
                surfaces: mutual_surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: mutual_ends.clone(),
                kept_edges: BTreeMap::new(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let mut trace_c = WalkSearchTrace {
                force_input_order: true,
                ..WalkSearchTrace::default()
            };
            let closure =
                solve_opening_with_trace(&problem_c, |_, _| false, DEFAULT_CAPS, &mut trace_c)
                    .unwrap_or_else(|e| panic!("Part C ({label}) must close, got {e:?}"));
            assert_eq!(
                trace_c.group_finish_order.first().copied(),
                Some(expected_first_group),
                "Part C ({label}) must finish {expected_first_group:?} first; got {:?}",
                trace_c.group_finish_order
            );
            assert_eq!(
                trace_c.stages_ran[x_idx]
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>(),
                BTreeSet::from([SearchStage::Primary]),
                "Part C ({label}): mutual pruning must not expand emptied X; stages={:?}, order={:?}",
                trace_c.stages_ran,
                trace_c.group_finish_order
            );
            assert_eq!(
                trace_c.stages_ran[b_idx]
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>(),
                BTreeSet::from([SearchStage::Primary, SearchStage::Inward]),
                "Part C ({label}): B must expand from Primary to Inward; got {:?}",
                trace_c.stages_ran[b_idx]
            );
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "Part C ({label}) edge face pairs must match"
            );
        }
    }

    #[test]
    fn appended_stage_shares_max_candidate_walks_with_retained_candidates() {
        // `max_candidate_walks` is per start across all stages. On `top`, `Primary` finds 1
        // candidate via `decoy_y -> decoy_m` and `Inward` finds 1 candidate via `front` (followed
        // by the opposite `-X` turn entering `walk_dfs`). With `max_candidate_walks = 2`,
        // `Primary` fits (`1 < 2`), while appending `Inward` deducts the 1 retained candidate
        // (leaving 1, so the `-X` frame after the 1st new candidate hits `SearchLimit`), matching
        // a forced replay of `Primary + Inward`; with cap = 3, both append and replay close with
        // the same edge face pairs.
        let (f, e, v) = harvest_keys();
        let (top, front, left, decoy_y, decoy_m) = (f[0], f[1], f[2], f[3], f[4]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );
        surfaces.insert(
            decoy_m,
            plane_surface(Point3::new(2., 0., 0.), -Vector3::X, Vector3::Y),
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front, left, decoy_y, decoy_m]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                StartCorner {
                    vertex: v[0],
                    position: p_tl,
                    group: top,
                    other_group: left,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                    inward_walk_curve: Some(inward_tl.clone()),
                },
                StartCorner {
                    vertex: v[1],
                    position: p_tf,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[2],
                    position: p_fl,
                    group: left,
                    other_group: front,
                    kept_edge: None,
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p_tf,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[2],
                    position: p_fl,
                    group: front,
                    other_group: left,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p_tl,
                    group: left,
                    other_group: top,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                    inward_walk_curve: Some(inward_tl),
                },
            ],
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let expected_pairs = BTreeSet::from([
            sorted_pair(top, left),
            sorted_pair(top, front),
            sorted_pair(front, left),
        ]);
        let tight_caps = SearchCaps {
            max_candidate_walks: 2,
            ..DEFAULT_CAPS
        };
        let loose_caps = SearchCaps {
            max_candidate_walks: 3,
            ..DEFAULT_CAPS
        };
        let mut append_tight_trace = WalkSearchTrace {
            force_input_order: true,
            ..WalkSearchTrace::default()
        };
        let append_tight_err =
            solve_opening_with_trace(&problem, |_, _| false, tight_caps, &mut append_tight_trace)
                .expect_err(
                    "append with cap = 2 must refuse SearchLimit once kept candidate is deducted",
                );
        assert!(
            matches!(
                append_tight_err,
                OpError::RemoveFailed {
                    reason: RemoveReason::SearchLimit,
                    ..
                }
            ),
            "(append, cap = 2): expected SearchLimit, got {append_tight_err:?}"
        );
        let mut append_loose_trace = WalkSearchTrace {
            force_input_order: true,
            ..WalkSearchTrace::default()
        };
        let closure =
            solve_opening_with_trace(&problem, |_, _| false, loose_caps, &mut append_loose_trace)
                .unwrap_or_else(|e| panic!("(append, cap = 3) must close, got {e:?}"));
        assert_eq!(
            edge_face_pairs(&closure),
            expected_pairs,
            "(append, cap = 3) edge face pairs must match"
        );

        // Fresh replay of `top` alone (`Primary + Inward` in one run) hits the exact same cap = 2
        // vs cap = 3 boundary.
        let replay_top_problem = OpeningProblem {
            starts: vec![problem.starts[0].clone()],
            ..problem
        };
        let mut replay_tight_trace = WalkSearchTrace {
            force_input_order: true,
            force_target_stages: BTreeMap::from([(0usize, SearchStage::Inward)]),
            ..WalkSearchTrace::default()
        };
        let replay_tight_err = solve_opening_with_trace(
            &replay_top_problem,
            |_, _| false,
            tight_caps,
            &mut replay_tight_trace,
        )
        .expect_err("replay of top with cap = 2 must refuse SearchLimit");
        assert!(
            matches!(
                replay_tight_err,
                OpError::RemoveFailed {
                    reason: RemoveReason::SearchLimit,
                    ..
                }
            ),
            "(replay, cap = 2): expected SearchLimit, got {replay_tight_err:?}"
        );
        let mut replay_loose_trace = WalkSearchTrace {
            force_input_order: true,
            force_target_stages: BTreeMap::from([(0usize, SearchStage::Inward)]),
            ..WalkSearchTrace::default()
        };
        let replay_loose = solve_opening_with_trace(
            &replay_top_problem,
            |_, _| false,
            loose_caps,
            &mut replay_loose_trace,
        );
        assert!(
            !matches!(
                replay_loose,
                Err(OpError::RemoveFailed {
                    reason: RemoveReason::SearchLimit,
                    ..
                })
            ),
            "(replay, cap = 3): must not hit SearchLimit, got {replay_loose:?}"
        );
    }

    #[test]
    fn support_pruning_parallel_plane_is_not_a_fallback_target() {
        // Solved plane `parallel` (z = -5, parallel to `top` z = 10, paired with distant cylinder
        // `partner`) with an untried inward stage solves before exhausted start A (`front`,
        // `KeptWalk::None`) whose only real crossing needs B (`top`)'s inward fallback. Because
        // `parallel` cannot geometrically meet any Component 1 ray in `search_box`, it must not
        // enter A's pruned groups or expand its inward fallback in either start order.
        let (mut filleted, _) = crate::cuboid(10., 10., 10.).expect("cuboid builds");
        let first_edge = filleted.edges().next().expect("cuboid has edges").0;
        crate::fillet(&mut filleted, &[first_edge], 1.).expect("fillet adds a 7th face");
        let f: Vec<FaceKey> = filleted.faces().map(|(k, _)| k).collect();
        let e: Vec<EdgeKey> = filleted.edges().map(|(k, _)| k).collect();
        let v: Vec<golf_core::part::VertexKey> = filleted.vertices().map(|(k, _)| k).collect();
        let (top, front, left, right, decoy_y, parallel, partner) =
            (f[0], f[1], f[2], f[3], f[4], f[5], f[6]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(35., 35., 35.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            right,
            plane_surface(Point3::new(10., 0., 0.), Vector3::X, Vector3::Y),
        );
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );
        // Plane parallel to `top` (z = 10) at z = -5, paired with distant cylinder `partner`
        // (radius 2 along Z centered at (22, 22, 0)). Neither `top` (z = 10, parallel), `front`
        // (pruned on `top` before turning onto `left`), `left` (walks `+Z` from z = 6), nor
        // `right` (walks along z = 10) has any geometric crossing with `parallel` or `partner`.
        surfaces.insert(
            parallel,
            plane_surface(Point3::new(22., 22., -5.), Vector3::Z, Vector3::X),
        );
        let cyl_iso = golf_core::geometry::isometry_from_axes(
            Point3::new(22., 22., 0.),
            Vector3::Z,
            Vector3::X,
        )
        .expect("cyl iso");
        let cyl = golf_core::geometry::Cylinder::new(2.).expect("radius 2 cylinder");
        surfaces.insert(
            partner,
            PreparedSurface {
                surface: Placed::new(
                    Surface::Cylinder(cyl),
                    golf_spaces::Rigid::new(cyl_iso).expect("rigid"),
                ),
                shift: [0., 0.],
                replaced: false,
                same_sense: true,
                tolerance: TOL,
            },
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let p_tr_start = Point3::new(10., 4., 10.);
        let p_tr_end = Point3::new(10., 2., 10.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);

        let p_p0 = Point3::new(24., 22., -5.);
        let p_p1 = Point3::new(20., 22., -5.);
        let p_primary = circle_walk_curve(
            Point3::new(22., 22., -5.),
            Vector3::Z,
            Vector3::X,
            2.,
            0.,
            1.,
        );
        let mut inward_p = circle_walk_curve(
            Point3::new(22., 22., -5.),
            Vector3::Z,
            Vector3::X,
            2.,
            0.,
            -1.,
        );
        inward_p.max_travel_override = Some(0.5 * inward_p.period.expect("circle period") + 0.5);
        let q_primary = circle_walk_curve(
            Point3::new(22., 22., -5.),
            Vector3::Z,
            Vector3::X,
            2.,
            0.5 * p_primary.period.expect("circle period"),
            -1.,
        );

        let start_a = StartCorner {
            vertex: v[1],
            position: p_tf,
            group: front,
            other_group: top,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let start_b = StartCorner {
            vertex: v[0],
            position: p_tl,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_tl.clone()),
        };
        let start_d = StartCorner {
            vertex: v[4],
            position: p_tr_start,
            group: top,
            other_group: right,
            kept_edge: Some(e[4]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_start, -Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };
        let start_c = StartCorner {
            vertex: v[2],
            position: p_fl,
            group: left,
            other_group: front,
            kept_edge: Some(e[2]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
            inward_walk_curve: None,
        };
        let start_r = StartCorner {
            vertex: v[3],
            position: p_tr_end,
            group: right,
            other_group: top,
            kept_edge: Some(e[3]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_end, Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };
        let start_p = StartCorner {
            vertex: v[5],
            position: p_p0,
            group: parallel,
            other_group: partner,
            kept_edge: Some(e[5]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(p_primary.clone()),
            inward_walk_curve: Some(inward_p),
        };
        let start_q = StartCorner {
            vertex: v[6],
            position: p_p1,
            group: partner,
            other_group: parallel,
            kept_edge: Some(e[6]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(q_primary.clone()),
            inward_walk_curve: None,
        };

        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p_tf,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[3],
                position: p_tr_end,
                group: top,
                other_group: right,
                kept_edge: Some(e[3]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_end, Vector3::Y, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[2],
                position: p_fl,
                group: front,
                other_group: left,
                kept_edge: Some(e[2]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p_tl,
                group: left,
                other_group: top,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                inward_walk_curve: Some(inward_tl),
            },
            EndCorner {
                vertex: v[4],
                position: p_tr_start,
                group: right,
                other_group: top,
                kept_edge: Some(e[4]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tr_start, -Vector3::Y, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[6],
                position: p_p1,
                group: parallel,
                other_group: partner,
                kept_edge: Some(e[6]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(q_primary),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[5],
                position: p_p0,
                group: partner,
                other_group: parallel,
                kept_edge: Some(e[5]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(p_primary),
                inward_walk_curve: None,
            },
        ];

        let expected_pairs = BTreeSet::from([
            sorted_pair(top, left),
            sorted_pair(top, front),
            sorted_pair(front, left),
            sorted_pair(top, right),
            sorted_pair(parallel, partner),
        ]);

        for (label, expected_first_group, p_idx, b_idx, starts) in [
            (
                "P, Q, B, D, A, C, R",
                parallel,
                0usize,
                2usize,
                vec![
                    start_p.clone(),
                    start_q.clone(),
                    start_b.clone(),
                    start_d.clone(),
                    start_a.clone(),
                    start_c.clone(),
                    start_r.clone(),
                ],
            ),
            (
                "A, B, D, C, R, P, Q",
                front,
                5usize,
                1usize,
                vec![
                    start_a, start_b, start_d, start_c, start_r, start_p, start_q,
                ],
            ),
        ] {
            let problem = OpeningProblem {
                groups: BTreeSet::from([top, front, left, right, decoy_y, parallel, partner]),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: BTreeMap::new(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let mut trace = WalkSearchTrace {
                force_input_order: true,
                ..WalkSearchTrace::default()
            };
            let closure =
                solve_opening_with_trace(&problem, |_, _| false, DEFAULT_CAPS, &mut trace)
                    .unwrap_or_else(|e| panic!("order {label} must close, got {e:?}"));
            assert_eq!(
                trace.group_finish_order.first().copied(),
                Some(expected_first_group),
                "order {label} must finish {expected_first_group:?} first; got {:?}",
                trace.group_finish_order
            );
            assert!(
                trace.stages_ran[b_idx].contains(&SearchStage::Inward),
                "order {label} must expand B's inward fallback; got {:?}",
                trace.stages_ran[b_idx]
            );
            assert_eq!(
                trace.stages_ran[p_idx],
                vec![SearchStage::Primary],
                "order {label}: solved parallel plane P must never be expanded as a fallback target"
            );
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "order {label} edge face pairs must match"
            );
        }
    }

    #[test]
    fn support_pruning_multi_start_neighbour_preserves_walk_matching_other_faces_fallback() {
        // Multi-start neighbour: `front` has two starts (B0 on the left corner and B1 on the right
        // corner) and `top` has two starts (A0 with outward detour + inward fallback, A1 on the
        // right corner). B0 has both a decoy walk matching A0's outward detour and a true walk
        // matching A0's inward fallback; both lists already exist when filtering starts.
        let (mut filleted, _) = crate::cuboid(10., 10., 10.).expect("cuboid builds");
        let first_edge = filleted.edges().next().expect("cuboid has edges").0;
        crate::fillet(&mut filleted, &[first_edge], 1.).expect("fillet adds a 7th face");
        let f: Vec<FaceKey> = filleted.faces().map(|(k, _)| k).collect();
        let e: Vec<EdgeKey> = filleted.edges().map(|(k, _)| k).collect();
        let v: Vec<golf_core::part::VertexKey> = filleted.vertices().map(|(k, _)| k).collect();
        let (top, front, left, right, decoy_y, decoy_m, decoy_z) =
            (f[0], f[1], f[2], f[3], f[4], f[5], f[6]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            right,
            plane_surface(Point3::new(10., 0., 0.), Vector3::X, Vector3::Y),
        );
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );
        surfaces.insert(
            decoy_m,
            plane_surface(Point3::new(2., 0., 0.), -Vector3::X, Vector3::Y),
        );
        // Plane `-y + 2z = 10` meets `front` (y = 6) at `z = 8` (between v[2] and top) and `top`
        // (z = 10) at `y = 10` (outside `[0, 6]`), so it gives X a decoy route without colliding
        // with v[2] or matching Y's outward `(0, 4, 10) -> (0, 0, 10)` step.
        let decoy_z_n = Vector3::new(0., -1., 2.).normalize();
        surfaces.insert(
            decoy_z,
            plane_surface(Point3::new(0., 6., 8.), decoy_z_n, Vector3::X),
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf_l = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let p_tr = Point3::new(10., 4., 10.);
        let p_tf_r = Point3::new(8., 6., 10.);
        let p_fr = Point3::new(10., 6., 6.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);

        let a0 = StartCorner {
            vertex: v[0],
            position: p_tl,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_tl.clone()),
        };
        let b0 = StartCorner {
            vertex: v[1],
            position: p_tf_l,
            group: front,
            other_group: top,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let s_left = StartCorner {
            vertex: v[2],
            position: p_fl,
            group: left,
            other_group: front,
            kept_edge: None,
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::None,
            inward_walk_curve: None,
        };
        let a1 = StartCorner {
            vertex: v[3],
            position: p_tr,
            group: top,
            other_group: right,
            kept_edge: Some(e[3]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tr, Vector3::Y, &search_box)),
            inward_walk_curve: None,
        };
        let b1 = StartCorner {
            vertex: v[4],
            position: p_tf_r,
            group: front,
            other_group: top,
            kept_edge: Some(e[4]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_tf_r, Vector3::X, &search_box)),
            inward_walk_curve: None,
        };
        let s_right = StartCorner {
            vertex: v[5],
            position: p_fr,
            group: right,
            other_group: front,
            kept_edge: Some(e[5]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p_fr, Vector3::Z, &search_box)),
            inward_walk_curve: None,
        };

        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p_tf_l,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf_l, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[2],
                position: p_fl,
                group: front,
                other_group: left,
                kept_edge: Some(e[2]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p_tl,
                group: left,
                other_group: top,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                inward_walk_curve: Some(inward_tl),
            },
            EndCorner {
                vertex: v[4],
                position: p_tf_r,
                group: top,
                other_group: front,
                kept_edge: Some(e[4]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tf_r, Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[5],
                position: p_fr,
                group: front,
                other_group: right,
                kept_edge: Some(e[5]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_fr, Vector3::Z, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[3],
                position: p_tr,
                group: right,
                other_group: top,
                kept_edge: Some(e[3]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p_tr, Vector3::Y, &search_box)),
                inward_walk_curve: None,
            },
        ];

        let expected_pairs = BTreeSet::from([
            sorted_pair(top, left),
            sorted_pair(top, front),
            sorted_pair(front, left),
            sorted_pair(top, right),
            sorted_pair(front, right),
        ]);

        for (label, starts) in [
            (
                "B0, A0, A1, B1, left, right",
                vec![
                    b0.clone(),
                    a0.clone(),
                    a1.clone(),
                    b1.clone(),
                    s_left.clone(),
                    s_right.clone(),
                ],
            ),
            (
                "A0, A1, B0, B1, right, left",
                vec![a0, a1, b0, b1, s_right, s_left],
            ),
        ] {
            let problem = OpeningProblem {
                groups: BTreeSet::from([top, front, left, right, decoy_y, decoy_m, decoy_z]),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: BTreeMap::new(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let closure = solve_opening_with_caps(&problem, |_, _| false, DEFAULT_CAPS, None)
                .unwrap_or_else(|e| panic!("order {label} must close, got {e:?}"));
            assert_eq!(closure.new_vertices.len(), 2, "order {label}");
            for target in [Point3::new(0., 6., 10.), Point3::new(10., 6., 10.)] {
                assert!(
                    closure
                        .new_vertices
                        .iter()
                        .any(|&p| (p - target).length() <= 10. * TOL),
                    "order {label} missing corner {target:?} in {:?}",
                    closure.new_vertices
                );
            }
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "order {label} edge face pairs must match"
            );
        }
    }

    #[test]
    fn support_pruning_coincident_start_runs_after_inward_candidate_is_removed() {
        // Coincident fallback: `top`'s outward walk finds nothing, its inward walk finds a
        // spurious detour via `decoy_y2`/`decoy_r`, and only its coincident start along
        // `(top, front)` from `v[0] = (0, 6, 10)` matches `front`'s walk. Tracking coincident
        // separately from inward keeps the coincident stage available after support drops the
        // inward candidate in both start orders.
        let (f, e, v) = harvest_keys();
        let (top, front, left, decoy_y2, decoy_r) = (f[0], f[1], f[2], f[3], f[4]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            decoy_y2,
            plane_surface(Point3::new(0., 8., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(
            decoy_r,
            plane_surface(Point3::new(6., 0., 0.), Vector3::X, Vector3::Y),
        );

        let p0 = Point3::new(0., 6., 10.);
        let p1 = Point3::new(4., 6., 10.);
        let mut inward_top = line_walk_curve(p0, Vector3::Y, &search_box);
        inward_top.max_travel_override = Some(6.);

        let start_top = StartCorner {
            vertex: v[0],
            position: p0,
            group: top,
            other_group: left,
            kept_edge: Some(e[0]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p0, -Vector3::Y, &search_box)),
            inward_walk_curve: Some(inward_top),
        };
        let start_front = StartCorner {
            vertex: v[1],
            position: p1,
            group: front,
            other_group: top,
            kept_edge: Some(e[1]),
            kept_edge_end: None,
            outward_periodic_limit: None,
            walk_curve: KeptWalk::Ready(line_walk_curve(p1, -Vector3::X, &search_box)),
            inward_walk_curve: None,
        };
        let ends = vec![
            EndCorner {
                vertex: v[1],
                position: p1,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p1, -Vector3::X, &search_box)),
                inward_walk_curve: None,
            },
            EndCorner {
                vertex: v[0],
                position: p0,
                group: front,
                other_group: left,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                walk_curve: KeptWalk::Ready(line_walk_curve(p0, -Vector3::Y, &search_box)),
                inward_walk_curve: None,
            },
        ];

        let expected_pairs = BTreeSet::from([sorted_pair(top, front)]);

        for (label, starts) in [
            ("top, front", vec![start_top.clone(), start_front.clone()]),
            ("front, top", vec![start_front, start_top]),
        ] {
            let problem = OpeningProblem {
                groups: BTreeSet::from([top, front, left, decoy_y2, decoy_r]),
                group_members: BTreeMap::new(),
                surfaces: surfaces.clone(),
                search_box,
                tolerance: TOL,
                starts,
                ends: ends.clone(),
                kept_edges: BTreeMap::new(),
                rim_edges: BTreeMap::new(),
                group_reach_boxes: BTreeMap::new(),
                whole_loops: Vec::new(),
            };
            let closure = solve_opening_with_caps(&problem, |_, _| false, DEFAULT_CAPS, None)
                .unwrap_or_else(|e| panic!("order {label} must close, got {e:?}"));
            assert!(
                closure.new_vertices.is_empty(),
                "order {label} should connect existing vertices directly"
            );
            assert_eq!(
                edge_face_pairs(&closure),
                expected_pairs,
                "order {label} edge face pairs must match"
            );
        }
    }

    #[test]
    fn reopened_start_moves_discarded_expansions_out_of_final_budget() {
        // When `front` (X) is invalidated as stale after `top` (Y) expands to its inward fallback,
        // X's discarded primary expansions must leave `final_expansions` before `global_left` is
        // computed, while Y's retained outward expansions remain committed alongside its appended
        // inward run.
        let (f, e, v) = harvest_keys();
        let (top, front, left, decoy_y, decoy_m, decoy_z) = (f[0], f[1], f[2], f[3], f[4], f[5]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 6., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));
        surfaces.insert(
            decoy_y,
            plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X),
        );
        surfaces.insert(
            decoy_m,
            plane_surface(Point3::new(2., 0., 0.), -Vector3::X, Vector3::Y),
        );
        let decoy_z_n = Vector3::new(0., -1., 2.).normalize();
        surfaces.insert(
            decoy_z,
            plane_surface(Point3::new(0., 6., 8.), decoy_z_n, Vector3::X),
        );

        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 6., 10.);
        let p_fl = Point3::new(0., 6., 6.);
        let mut inward_tl = line_walk_curve(p_tl, Vector3::Y, &search_box);
        inward_tl.max_travel_override = Some(6.);

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front, left, decoy_y, decoy_m, decoy_z]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                StartCorner {
                    vertex: v[0],
                    position: p_tl,
                    group: top,
                    other_group: left,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                    inward_walk_curve: Some(inward_tl.clone()),
                },
                StartCorner {
                    vertex: v[1],
                    position: p_tf,
                    group: front,
                    other_group: top,
                    kept_edge: None,
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[2],
                    position: p_fl,
                    group: left,
                    other_group: front,
                    kept_edge: None,
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p_tf,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_tf, -Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[2],
                    position: p_fl,
                    group: front,
                    other_group: left,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p_tl,
                    group: left,
                    other_group: top,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_tl, -Vector3::Y, &search_box)),
                    inward_walk_curve: Some(inward_tl),
                },
            ],
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        // Measure the exact committed vs discarded expansions in forced `Y, X, Z` order where
        // `X` is invalidated and rerun fresh after `Y` expands.
        let mut baseline = WalkSearchTrace {
            force_input_order: true,
            ..WalkSearchTrace::default()
        };
        solve_opening_with_trace(&problem, |_, _| false, DEFAULT_CAPS, &mut baseline)
            .expect("three-start stale-reopen problem must close under default caps");
        assert!(
            baseline.stages_ran[1]
                .iter()
                .filter(|&&s| s == SearchStage::Primary)
                .count()
                >= 2,
            "X must rerun fresh after Y expands; got {:?}",
            baseline.stages_ran[1]
        );
        assert!(
            baseline.discarded_expansions > 0,
            "stale reopen of X must move its discarded expansions out of final_expansions"
        );

        // With `max_walk_expansions` set right at `committed_expansions` (strictly below
        // `committed + discarded`), the opening must still close because X's stale expansions left
        // `final_expansions` before X reran.
        let tight_caps = SearchCaps {
            max_walk_expansions: baseline.committed_expansions,
            ..DEFAULT_CAPS
        };
        let mut tight_trace = WalkSearchTrace {
            force_input_order: true,
            ..WalkSearchTrace::default()
        };
        let closure =
            solve_opening_with_trace(&problem, |_, _| false, tight_caps, &mut tight_trace).expect(
                "reopened start's replacement run must not be charged for its discarded run",
            );
        assert_eq!(closure.new_vertices.len(), 1);
        assert!((closure.new_vertices[0] - Point3::new(0., 6., 10.)).length() <= 10. * TOL);

        // One below the committed minimum must still refuse with SearchLimit.
        let mut too_tight_trace = WalkSearchTrace {
            force_input_order: true,
            ..WalkSearchTrace::default()
        };
        let too_tight = SearchCaps {
            max_walk_expansions: baseline.committed_expansions - 1,
            ..DEFAULT_CAPS
        };
        let err = solve_opening_with_trace(&problem, |_, _| false, too_tight, &mut too_tight_trace)
            .expect_err("cap below committed expansions must still refuse with SearchLimit");
        assert!(matches!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::SearchLimit,
                ..
            }
        ));
    }
}
