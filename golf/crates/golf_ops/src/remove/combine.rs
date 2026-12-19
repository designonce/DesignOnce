/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Walk support pruning, arc-consistency filtering, walk combination, and closure assembly.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_bvh::Aabb;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::intersect::Branch;
use golf_core::intersect::Stop;
use golf_core::part::FaceKey;
use golf_core::part::VertexKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::RemoveReason;
use super::closure::CLOSED_CURVE_SAMPLES;
use super::closure::CandidateWalk;
use super::closure::OpeningClosure;
use super::closure::OpeningProblem;
use super::closure::PRIO_DOES_NOT_CLOSE;
use super::closure::PlanVertex;
use super::closure::PlannedCoedge;
use super::closure::PlannedEdge;
use super::closure::PlannedEdgeKind;
use super::closure::SHARED_EDGE_AGREEMENT_FACTOR;
use super::closure::SearchCaps;
use super::closure::SearchFailure;
use super::closure::StepEndpoint;
use super::closure::WalkStep;
use super::closure::WholeLoopOutcome;
use super::closure::WholeLoopSpec;
use super::closure::expand_group_faces;
use super::closure::point_in_box;
use super::closure::reason_priority;
use super::closure::step_tolerance;
use super::closure::surfaces_tangent_at;
use super::edges::PairCache;
use crate::OpError;

/// Exact reverse-step support collected from neighbour groups whose starts have already finished
/// searching. Because any valid closure requires every step `(f -> g)` onto a non-whole-loop group
/// `g` to match a reverse step `(g -> f)` in some candidate of `g`, pruning steps and crossings
/// against `SolvedSupport` cannot drop any valid closure once no start is stale and every start in
/// the blocking closure has exhausted its needed fallback stages. While untried fallback stages
/// remain, `search_all_starts` keeps each start's raw candidates intact, records which groups
/// pruned each start, and reruns stale starts whenever those groups grow so refusals only happen
/// at a fixed point.
pub(super) struct SolvedSupport {
    cluster_tol: f64,
    pub(super) solved_groups: BTreeSet<FaceKey>,
    steps_by_pair: BTreeMap<(FaceKey, FaceKey), Vec<WalkStep>>,
}

pub(super) enum RebuildOutcome {
    Ready {
        support: SolvedSupport,
        filter_missing_groups: Vec<BTreeSet<FaceKey>>,
    },
    /// One or more solved starts emptied during arc-consistency filtering; `search_all_starts`
    /// applies targeted fallback expansion along the blocking closure before refusing.
    Emptied {
        untried: Vec<usize>,
        tried: Vec<(usize, FaceKey)>,
        filter_missing_groups: Vec<BTreeSet<FaceKey>>,
    },
}

enum FilterOutcome {
    Consistent {
        missing_groups: Vec<BTreeSet<FaceKey>>,
    },
    Emptied {
        untried: Vec<usize>,
        tried: Vec<(usize, FaceKey)>,
        missing_groups: Vec<BTreeSet<FaceKey>>,
    },
}

trait CandidateSlot {
    fn as_slice(&self) -> Option<&[CandidateWalk]>;
    fn retain_indices(&mut self, keep: &[usize]);
}

impl CandidateSlot for Vec<CandidateWalk> {
    fn as_slice(&self) -> Option<&[CandidateWalk]> {
        Some(self.as_slice())
    }

    fn retain_indices(&mut self, keep: &[usize]) {
        let old = std::mem::take(self);
        let mut keep_iter = keep.iter().copied().peekable();
        *self = old
            .into_iter()
            .enumerate()
            .filter(|&(idx, _)| {
                if keep_iter.peek() == Some(&idx) {
                    keep_iter.next();
                    true
                } else {
                    false
                }
            })
            .map(|(_, c)| c)
            .collect();
    }
}

impl CandidateSlot for Option<Vec<CandidateWalk>> {
    fn as_slice(&self) -> Option<&[CandidateWalk]> {
        self.as_deref()
    }

    fn retain_indices(&mut self, keep: &[usize]) {
        if let Some(vec) = self.as_mut() {
            vec.retain_indices(keep);
        }
    }
}

/// Drops candidate walks with any step onto a group satisfying `check_group` that no remaining
/// candidate on that group can agree with, repeating to a fixed point. Each pass scans every start
/// before deciding whether any start emptied, and records for every start which neighbour groups
/// caused candidate drops.
fn filter_arc_consistent<S: CandidateSlot>(
    problem: &OpeningProblem,
    slots: &mut [S],
    starts_by_group: &BTreeMap<FaceKey, Vec<usize>>,
    check_group: impl Fn(FaceKey) -> bool,
    has_untried: Option<&[bool]>,
    cluster_tol: f64,
) -> FilterOutcome {
    let mut missing_groups: Vec<BTreeSet<FaceKey>> = vec![BTreeSet::new(); slots.len()];
    loop {
        let mut changed = false;
        let mut emptied_untried: Vec<usize> = Vec::new();
        let mut emptied_tried: Vec<(usize, FaceKey)> = Vec::new();
        for start_idx in 0..slots.len() {
            let Some(cands) = slots[start_idx].as_slice() else {
                continue;
            };
            let mut kept = Vec::with_capacity(cands.len());
            let mut missing_other: Option<FaceKey> = None;
            for (cand_idx, cand) in cands.iter().enumerate() {
                let mut supported = true;
                for step in &cand.steps {
                    if !check_group(step.other_face) {
                        continue;
                    }
                    let has_support =
                        starts_by_group
                            .get(&step.other_face)
                            .is_some_and(|other_starts| {
                                other_starts.iter().any(|&os| {
                                    slots[os].as_slice().is_some_and(|oc| {
                                        oc.iter().any(|other_cand| {
                                            other_cand.steps.iter().any(|other_step| {
                                                steps_can_match(
                                                    problem,
                                                    cluster_tol,
                                                    step,
                                                    other_step,
                                                )
                                            })
                                        })
                                    })
                                })
                            });
                    if !has_support {
                        supported = false;
                        missing_groups[start_idx].insert(step.other_face);
                        missing_other.get_or_insert(step.other_face);
                        break;
                    }
                }
                if supported {
                    kept.push(cand_idx);
                }
            }
            if kept.len() != cands.len() {
                changed = true;
                if kept.is_empty() {
                    if has_untried.is_some_and(|untried| untried[start_idx]) {
                        emptied_untried.push(start_idx);
                    } else {
                        let other_face =
                            missing_other.unwrap_or(problem.starts[start_idx].other_group);
                        emptied_tried.push((start_idx, other_face));
                    }
                } else {
                    slots[start_idx].retain_indices(&kept);
                }
            }
        }
        if !emptied_untried.is_empty() || !emptied_tried.is_empty() {
            return FilterOutcome::Emptied {
                untried: emptied_untried,
                tried: emptied_tried,
                missing_groups,
            };
        }
        if !changed {
            return FilterOutcome::Consistent { missing_groups };
        }
    }
}

pub(super) struct SupportRebuildInput<'a> {
    pub(super) problem: &'a OpeningProblem,
    pub(super) raw_candidates: &'a [Vec<CandidateWalk>],
    pub(super) solved: &'a [bool],
    pub(super) starts_by_group: &'a BTreeMap<FaceKey, Vec<usize>>,
    pub(super) whole_loop_groups: &'a BTreeSet<FaceKey>,
    pub(super) has_untried: &'a [bool],
    pub(super) check_all_non_whole_loop: bool,
    pub(super) cluster_tol: f64,
}

impl SolvedSupport {
    pub(super) fn empty(cluster_tol: f64) -> Self {
        Self {
            cluster_tol,
            solved_groups: BTreeSet::new(),
            steps_by_pair: BTreeMap::new(),
        }
    }

    pub(super) fn remove_group(&mut self, group: FaceKey) -> bool {
        if !self.solved_groups.remove(&group) {
            return false;
        }
        self.steps_by_pair.retain(|&(g, _), _| g != group);
        true
    }

    pub(super) fn same_support(&self, other: &Self) -> bool {
        if self.solved_groups != other.solved_groups
            || self.steps_by_pair.len() != other.steps_by_pair.len()
        {
            return false;
        }
        self.steps_by_pair.iter().all(|(pair, steps)| {
            other.steps_by_pair.get(pair).is_some_and(|other_steps| {
                steps.len() == other_steps.len()
                    && steps.iter().zip(other_steps).all(|(a, b)| {
                        a.start == b.start
                            && a.end == b.end
                            && a.start_point == b.start_point
                            && a.end_point == b.end_point
                    })
            })
        })
    }

    pub(super) fn rebuild(input: &SupportRebuildInput<'_>) -> Result<RebuildOutcome, OpError> {
        let solved_groups: BTreeSet<FaceKey> = input
            .starts_by_group
            .iter()
            .filter(|(g, starts)| {
                !input.whole_loop_groups.contains(g)
                    && !starts.is_empty()
                    && starts.iter().all(|&s| input.solved[s])
            })
            .map(|(&g, _)| g)
            .collect();

        // Filter a working copy to arc-consistency among solved groups without discarding raw
        // candidates, so expanding an untried fallback later can still restore matching walks.
        let mut working: Vec<Option<Vec<CandidateWalk>>> = (0..input.raw_candidates.len())
            .map(|s| input.solved[s].then(|| input.raw_candidates[s].clone()))
            .collect();
        let filter_missing_groups = match filter_arc_consistent(
            input.problem,
            &mut working,
            input.starts_by_group,
            |g| {
                if input.check_all_non_whole_loop {
                    !input.whole_loop_groups.contains(&g)
                } else {
                    solved_groups.contains(&g)
                }
            },
            Some(input.has_untried),
            input.cluster_tol,
        ) {
            FilterOutcome::Consistent { missing_groups } => missing_groups,
            FilterOutcome::Emptied {
                untried,
                tried,
                missing_groups,
            } => {
                return Ok(RebuildOutcome::Emptied {
                    untried,
                    tried,
                    filter_missing_groups: missing_groups,
                });
            }
        };

        let mut steps_by_pair: BTreeMap<(FaceKey, FaceKey), Vec<WalkStep>> = BTreeMap::new();
        for &g in &solved_groups {
            if let Some(starts) = input.starts_by_group.get(&g) {
                for &s in starts {
                    if let Some(cands) = working[s].as_ref() {
                        for cand in cands {
                            for step in &cand.steps {
                                steps_by_pair
                                    .entry((step.from_face, step.other_face))
                                    .or_default()
                                    .push(step.clone());
                            }
                        }
                    }
                }
            }
        }

        Ok(RebuildOutcome::Ready {
            support: Self {
                cluster_tol: input.cluster_tol,
                solved_groups,
                steps_by_pair,
            },
            filter_missing_groups,
        })
    }

    pub(super) fn group_can_meet(&self, h: FaceKey, f: FaceKey) -> bool {
        if !self.solved_groups.contains(&h) {
            return true;
        }
        self.steps_by_pair
            .get(&(h, f))
            .is_some_and(|steps| !steps.is_empty())
    }

    pub(super) fn crossing_supported(
        &self,
        h: FaceKey,
        f: FaceKey,
        point: Point3,
        margin: f64,
    ) -> bool {
        if !self.solved_groups.contains(&h) {
            return true;
        }
        let lim = self.cluster_tol + margin;
        self.steps_by_pair
            .get(&(h, f))
            .is_some_and(|steps| steps.iter().any(|b| (point - b.end_point).length() <= lim))
    }

    pub(super) fn step_supported(&self, problem: &OpeningProblem, step: &WalkStep) -> bool {
        if !self.solved_groups.contains(&step.other_face) {
            return true;
        }
        self.steps_by_pair
            .get(&(step.other_face, step.from_face))
            .is_some_and(|steps| {
                steps
                    .iter()
                    .any(|b| steps_can_match(problem, self.cluster_tol, step, b))
            })
    }
}

pub(super) fn cluster_tolerance(problem: &OpeningProblem) -> f64 {
    let max_tol = problem
        .surfaces
        .values()
        .map(|s| s.tolerance)
        .fold(problem.tolerance, f64::max);
    SHARED_EDGE_AGREEMENT_FACTOR * max_tol
}

fn endpoints_can_match(
    ea: StepEndpoint,
    pa: Point3,
    eb: StepEndpoint,
    pb: Point3,
    cluster_tol: f64,
) -> bool {
    match (ea, eb) {
        (StepEndpoint::Existing(va), StepEndpoint::Existing(vb)) => va == vb,
        _ => (pa - pb).length() <= cluster_tol,
    }
}

fn steps_can_match(problem: &OpeningProblem, cluster_tol: f64, a: &WalkStep, b: &WalkStep) -> bool {
    if b.from_face != a.other_face || b.other_face != a.from_face {
        return false;
    }
    if !endpoints_can_match(a.end, a.end_point, b.start, b.start_point, cluster_tol)
        || !endpoints_can_match(a.start, a.start_point, b.end, b.end_point, cluster_tol)
    {
        return false;
    }
    let agree_tol =
        SHARED_EDGE_AGREEMENT_FACTOR * step_tolerance(problem, a.from_face, a.other_face);
    a.agrees_with(b, agree_tol)
}

/// Drops candidate walks with any step onto a non-whole-loop group that no remaining candidate on
/// that group can agree with, repeating to a fixed point.
fn filter_candidates_arc_consistent(
    problem: &OpeningProblem,
    all_candidates: &mut [Vec<CandidateWalk>],
    starts_by_group: &BTreeMap<FaceKey, Vec<usize>>,
    whole_loop_groups: &BTreeSet<FaceKey>,
    cluster_tol: f64,
) -> Result<(), OpError> {
    match filter_arc_consistent(
        problem,
        all_candidates,
        starts_by_group,
        |g| !whole_loop_groups.contains(&g),
        None,
        cluster_tol,
    ) {
        FilterOutcome::Consistent { .. } => Ok(()),
        FilterOutcome::Emptied { tried, .. } => {
            let (start_idx, other_face) = tried[0];
            let start_face = problem.starts[start_idx].group;
            Err(OpError::RemoveFailed {
                reason: RemoveReason::DoesNotClose,
                faces: expand_group_faces(problem, [start_face, other_face]),
            })
        }
    }
}

/// Shared immutable inputs for combining candidate walks across start corners.
struct CombinationCtx<'a> {
    problem: &'a OpeningProblem,
    all_candidates: &'a [Vec<CandidateWalk>],
    starts_by_group: &'a BTreeMap<FaceKey, Vec<usize>>,
    whole_loop_groups: &'a BTreeSet<FaceKey>,
    cluster_tol: f64,
    caps: SearchCaps,
}

/// Checks whether choosing `cand_idx` for `start_idx` agrees with every group whose starts are all
/// chosen (both forward steps from `cand_idx` and backward steps into `start_idx`'s group once its
/// last start is chosen). Returns the first disagreeing pair of faces on mismatch.
fn candidate_disagreement(
    ctx: &CombinationCtx<'_>,
    chosen: &[Option<usize>],
    start_idx: usize,
    cand_idx: usize,
) -> Option<(FaceKey, FaceKey)> {
    let f = ctx.problem.starts[start_idx].group;
    let cand = &ctx.all_candidates[start_idx][cand_idx];

    for step in &cand.steps {
        let g = step.other_face;
        if ctx.whole_loop_groups.contains(&g) {
            continue;
        }
        let Some(other_starts) = ctx.starts_by_group.get(&g) else {
            return Some((f, g));
        };
        if other_starts.iter().all(|&j| chosen[j].is_some()) {
            let matched = other_starts.iter().any(|&j| {
                let cj = chosen[j].expect("checked all starts on g are chosen");
                ctx.all_candidates[j][cj].steps.iter().any(|other_step| {
                    steps_can_match(ctx.problem, ctx.cluster_tol, step, other_step)
                })
            });
            if !matched {
                return Some((f, g));
            }
        }
    }

    if !ctx.whole_loop_groups.contains(&f)
        && let Some(f_starts) = ctx.starts_by_group.get(&f)
        && f_starts
            .iter()
            .all(|&k| k == start_idx || chosen[k].is_some())
    {
        for (j, maybe_cj) in chosen.iter().enumerate() {
            let Some(cj) = *maybe_cj else {
                continue;
            };
            if ctx.problem.starts[j].group == f {
                continue;
            }
            for other_step in &ctx.all_candidates[j][cj].steps {
                if other_step.other_face != f {
                    continue;
                }
                let matched = f_starts.iter().any(|&k| {
                    let ck = if k == start_idx {
                        cand_idx
                    } else {
                        chosen[k].expect("checked all starts on f are chosen")
                    };
                    ctx.all_candidates[k][ck].steps.iter().any(|step_f| {
                        steps_can_match(ctx.problem, ctx.cluster_tol, other_step, step_f)
                    })
                });
                if !matched {
                    return Some((other_step.from_face, f));
                }
            }
        }
    }

    None
}

/// Mutable search state carried across [`combine_walks`].
struct CombinationState<'a> {
    cache: &'a mut PairCache,
    chosen: Vec<Option<usize>>,
    used_ends: BTreeSet<(FaceKey, VertexKey)>,
    combo_count: &'a mut usize,
    valid: &'a mut Vec<OpeningClosure>,
    valid_choices: &'a mut Vec<Vec<usize>>,
    combo_failure: &'a mut Option<SearchFailure>,
    cap_hit: &'a mut bool,
}

#[derive(Debug)]
pub(super) struct CombinationOutput {
    pub(super) valid_closures: Vec<OpeningClosure>,
    pub(super) valid_choices: Vec<Vec<usize>>,
    pub(super) combo_count: usize,
    pub(super) combo_failure: Option<SearchFailure>,
    pub(super) cap_hit: bool,
}

pub(super) fn solve_walk_combinations(
    problem: &OpeningProblem,
    all_candidates: &mut [Vec<CandidateWalk>],
    whole_loop_groups: &BTreeSet<FaceKey>,
    cache: &mut PairCache,
    caps: SearchCaps,
) -> Result<CombinationOutput, OpError> {
    let mut starts_by_group: BTreeMap<FaceKey, Vec<usize>> = BTreeMap::new();
    for (idx, start) in problem.starts.iter().enumerate() {
        starts_by_group.entry(start.group).or_default().push(idx);
    }
    let cluster_tol = cluster_tolerance(problem);
    filter_candidates_arc_consistent(
        problem,
        all_candidates,
        &starts_by_group,
        whole_loop_groups,
        cluster_tol,
    )?;
    let ctx = CombinationCtx {
        problem,
        all_candidates,
        starts_by_group: &starts_by_group,
        whole_loop_groups,
        cluster_tol,
        caps,
    };
    let mut out = CombinationOutput {
        valid_closures: Vec::new(),
        valid_choices: Vec::new(),
        combo_count: 0,
        combo_failure: None,
        cap_hit: false,
    };
    let mut state = CombinationState {
        cache,
        chosen: vec![None; all_candidates.len()],
        used_ends: BTreeSet::new(),
        combo_count: &mut out.combo_count,
        valid: &mut out.valid_closures,
        valid_choices: &mut out.valid_choices,
        combo_failure: &mut out.combo_failure,
        cap_hit: &mut out.cap_hit,
    };
    combine_walks(&ctx, 0, &mut state)?;
    Ok(out)
}

fn combine_walks(
    ctx: &CombinationCtx<'_>,
    chosen_count: usize,
    state: &mut CombinationState<'_>,
) -> Result<(), OpError> {
    if state.valid.len() > 1 || *state.cap_hit {
        return Ok(());
    }
    if chosen_count == ctx.all_candidates.len() {
        *state.combo_count += 1;
        if *state.combo_count > ctx.caps.max_combinations {
            *state.cap_hit = true;
            return Ok(());
        }
        if state.used_ends.len() != ctx.problem.ends.len() {
            return Ok(());
        }
        let choices: Vec<usize> = state
            .chosen
            .iter()
            .map(|c| c.expect("all starts chosen at leaf"))
            .collect();
        let walks: Vec<&CandidateWalk> = choices
            .iter()
            .enumerate()
            .map(|(i, &c)| &ctx.all_candidates[i][c])
            .collect();
        match assemble_closure(ctx.problem, state.cache, &walks, ctx.whole_loop_groups) {
            Ok(closure) => {
                state.valid.push(closure);
                state.valid_choices.push(choices);
            }
            Err(OpError::RemoveFailed { reason, faces }) => {
                SearchFailure::record(state.combo_failure, reason_priority(reason), reason, faces);
            }
            Err(e) => return Err(e),
        }
        return Ok(());
    }

    // Pick the unchosen start with the fewest currently compatible candidates (breaking ties by
    // original start index). Any start with zero compatible candidates prunes the branch at once.
    let mut best_start: Option<usize> = None;
    let mut best_cands: Vec<usize> = Vec::new();
    for start_idx in 0..ctx.all_candidates.len() {
        if state.chosen[start_idx].is_some() {
            continue;
        }
        let group = ctx.problem.starts[start_idx].group;
        let mut feasible = Vec::new();
        let mut mismatch: Option<(FaceKey, FaceKey)> = None;
        for (cand_idx, cand) in ctx.all_candidates[start_idx].iter().enumerate() {
            if state.used_ends.contains(&(group, cand.end_vertex)) {
                continue;
            }
            if let Some(pair) = candidate_disagreement(ctx, &state.chosen, start_idx, cand_idx) {
                mismatch.get_or_insert(pair);
                continue;
            }
            feasible.push(cand_idx);
        }
        if feasible.is_empty() {
            if let Some((fa, fb)) = mismatch {
                SearchFailure::record(
                    state.combo_failure,
                    PRIO_DOES_NOT_CLOSE,
                    RemoveReason::DoesNotClose,
                    expand_group_faces(ctx.problem, [fa, fb]),
                );
            }
            return Ok(());
        }
        if best_start.is_none() || feasible.len() < best_cands.len() {
            best_start = Some(start_idx);
            best_cands = feasible;
            if best_cands.len() == 1 {
                break;
            }
        }
    }

    let start_idx = best_start.expect("unchosen start exists when chosen_count < len");
    let group = ctx.problem.starts[start_idx].group;
    for cand_idx in best_cands {
        let end_vertex = ctx.all_candidates[start_idx][cand_idx].end_vertex;
        let key = (group, end_vertex);
        let inserted = state.used_ends.insert(key);
        debug_assert!(inserted);
        state.chosen[start_idx] = Some(cand_idx);
        combine_walks(ctx, chosen_count + 1, state)?;
        state.chosen[start_idx] = None;
        state.used_ends.remove(&key);
        if state.valid.len() > 1 || *state.cap_hit {
            return Ok(());
        }
    }
    Ok(())
}

/// Checks edge agreement across `walks`, clusters new vertices, builds `PlannedEdge`s, and
/// resolves every whole-loop cycle.
pub(super) fn assemble_closure(
    problem: &OpeningProblem,
    cache: &mut PairCache,
    walks: &[&CandidateWalk],
    whole_loop_groups: &BTreeSet<FaceKey>,
) -> Result<OpeningClosure, OpError> {
    // Existing corner vertices that are kept unmoved by all walks (no step extends or shortens a
    // kept edge at them). A `New` crossing landing within tolerance of such a corner merges with
    // it rather than shortening the kept edge or introducing a duplicate vertex.
    let mut moved_kept_verts: BTreeSet<VertexKey> = BTreeSet::new();
    for walk in walks {
        for step in &walk.steps {
            if step.start_kept_edge.is_some()
                && let StepEndpoint::Existing(v) = step.start
            {
                moved_kept_verts.insert(v);
            }
            if step.end_kept_edge.is_some()
                && let StepEndpoint::Existing(v) = step.end
            {
                moved_kept_verts.insert(v);
            }
        }
    }
    let mut coincident_vertices: BTreeSet<VertexKey> = BTreeSet::new();
    for walk in walks {
        for step in &walk.steps {
            if step.from_coincident_start
                && let StepEndpoint::Existing(v) = step.start
            {
                coincident_vertices.insert(v);
            }
        }
    }
    let mut unmoved_existing: Vec<(VertexKey, Point3)> = Vec::new();
    let mut seen_unmoved: BTreeSet<VertexKey> = BTreeSet::new();
    for walk in walks {
        for step in &walk.steps {
            for (ep, pos) in [(step.start, step.start_point), (step.end, step.end_point)] {
                if let StepEndpoint::Existing(v) = ep
                    && !moved_kept_verts.contains(&v)
                    && seen_unmoved.insert(v)
                {
                    unmoved_existing.push((v, pos));
                }
            }
        }
    }

    // Cluster new vertex positions in deterministic walk order using the incident faces' tolerances.
    let mut new_vertices: Vec<(Point3, f64)> = Vec::new();
    let mut cluster_vertex = |ep: StepEndpoint, pos: Point3, v_tol: f64| -> PlanVertex {
        match ep {
            StepEndpoint::Existing(v) => PlanVertex::Existing(v),
            StepEndpoint::New => {
                if let Some(&(v, _)) = unmoved_existing
                    .iter()
                    .find(|(_, v_pos)| (*v_pos - pos).length() <= v_tol)
                {
                    return PlanVertex::Existing(v);
                }
                if let Some((idx, (_, existing_tol))) =
                    new_vertices
                        .iter_mut()
                        .enumerate()
                        .find(|(_, (existing, existing_tol))| {
                            (*existing - pos).length() <= (*existing_tol).max(v_tol)
                        })
                {
                    *existing_tol = (*existing_tol).max(v_tol);
                    PlanVertex::New(idx)
                } else {
                    let idx = new_vertices.len();
                    new_vertices.push((pos, v_tol));
                    PlanVertex::New(idx)
                }
            }
        }
    };

    // Flatten every walk step with resolved `PlanVertex` ends.
    struct ResolvedStep<'a> {
        walk_pos: usize,
        step_pos: usize,
        step: &'a WalkStep,
        start: PlanVertex,
        end: PlanVertex,
    }
    let mut all_steps: Vec<ResolvedStep<'_>> = Vec::new();
    for (walk_pos, walk) in walks.iter().enumerate() {
        for (step_pos, step) in walk.steps.iter().enumerate() {
            let step_tol = step_tolerance(problem, step.from_face, step.other_face);
            let start = cluster_vertex(step.start, step.start_point, step_tol);
            let end = cluster_vertex(step.end, step.end_point, step_tol);
            all_steps.push(ResolvedStep {
                walk_pos,
                step_pos,
                step,
                start,
                end,
            });
        }
    }
    let mut new_vertices: Vec<Point3> = new_vertices.into_iter().map(|(p, _)| p).collect();

    // Pair each directed step `(f, g, start -> end)` with its opposite `(g, f, end -> start)`, or
    // record it as supplying a coedge to `g`'s whole-loop cycle.
    let mut matched = vec![false; all_steps.len()];
    let mut edges: Vec<PlannedEdge> = Vec::new();
    let mut step_to_coedge: BTreeMap<(usize, usize), PlannedCoedge> = BTreeMap::new();
    let mut whole_loop_supply: BTreeMap<FaceKey, Vec<PlannedCoedge>> = BTreeMap::new();

    for i in 0..all_steps.len() {
        if matched[i] {
            continue;
        }
        let a = &all_steps[i];
        let step_tol = step_tolerance(problem, a.step.from_face, a.step.other_face);

        // Search for the matching opposite step from `other_face` to `from_face`.
        let opp_matches: Vec<usize> = (i + 1..all_steps.len())
            .filter(|&j| {
                if matched[j] {
                    return false;
                }
                let b = &all_steps[j];
                b.step.from_face == a.step.other_face
                    && b.step.other_face == a.step.from_face
                    && b.start == a.end
                    && b.end == a.start
                    && a.step
                        .agrees_with(b.step, SHARED_EDGE_AGREEMENT_FACTOR * step_tol)
            })
            .collect();

        let edge_id = edges.len();
        if opp_matches.len() > 1 {
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces: expand_group_faces(problem, [a.step.from_face, a.step.other_face]),
            });
        }

        if let Some(&j) = opp_matches.first() {
            matched[i] = true;
            matched[j] = true;
            let b = &all_steps[j];
            let kind = resolve_edge_kind(a.step, b.step, a.start, a.end, &coincident_vertices)?;
            edges.push(PlannedEdge {
                id: edge_id,
                faces: [a.step.from_face, a.step.other_face],
                start: a.start,
                end: a.end,
                start_point: a.step.start_point,
                end_point: a.step.end_point,
                kind,
            });
            step_to_coedge.insert(
                (a.walk_pos, a.step_pos),
                PlannedCoedge {
                    edge_id,
                    reversed: false,
                    start: a.start,
                    end: a.end,
                },
            );
            step_to_coedge.insert(
                (b.walk_pos, b.step_pos),
                PlannedCoedge {
                    edge_id,
                    reversed: true,
                    start: b.start,
                    end: b.end,
                },
            );
        } else if whole_loop_groups.contains(&a.step.other_face) {
            matched[i] = true;
            let kind = resolve_single_edge_kind(a.step, a.start, a.end, &coincident_vertices)?;
            edges.push(PlannedEdge {
                id: edge_id,
                faces: [a.step.from_face, a.step.other_face],
                start: a.start,
                end: a.end,
                start_point: a.step.start_point,
                end_point: a.step.end_point,
                kind,
            });
            step_to_coedge.insert(
                (a.walk_pos, a.step_pos),
                PlannedCoedge {
                    edge_id,
                    reversed: false,
                    start: a.start,
                    end: a.end,
                },
            );
            whole_loop_supply
                .entry(a.step.other_face)
                .or_default()
                .push(PlannedCoedge {
                    edge_id,
                    reversed: true,
                    start: a.end,
                    end: a.start,
                });
        } else {
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces: expand_group_faces(problem, [a.step.from_face, a.step.other_face]),
            });
        }
    }

    // Build per-walk coedge chains.
    let mut walk_chains = Vec::with_capacity(walks.len());
    for (walk_pos, walk) in walks.iter().enumerate() {
        let mut chain = Vec::with_capacity(walk.steps.len());
        for step_pos in 0..walk.steps.len() {
            let coedge = step_to_coedge
                .get(&(walk_pos, step_pos))
                .copied()
                .ok_or_else(|| OpError::RemoveFailed {
                    reason: RemoveReason::Ambiguous,
                    faces: vec![problem.starts[walk.start_index].group],
                })?;
            chain.push(coedge);
        }
        walk_chains.push((walk.start_index, walk.end_vertex, chain));
    }

    // Resolve whole-loop cycles from walk-supplied chains, closed surface-surface intersections,
    // or droppable inner loops.
    let mut whole_loops_out: BTreeMap<usize, WholeLoopOutcome> = BTreeMap::new();
    let mut unresolved_whole: Vec<&WholeLoopSpec> = Vec::new();

    for wl in &problem.whole_loops {
        if let Some(supplied) = whole_loop_supply.remove(&wl.group) {
            let ordered = order_closed_chain(&supplied).ok_or_else(|| OpError::RemoveFailed {
                reason: RemoveReason::DoesNotClose,
                faces: vec![wl.group],
            })?;
            whole_loops_out.insert(wl.cycle_index, WholeLoopOutcome::Replace(ordered));
        } else {
            unresolved_whole.push(wl);
        }
    }

    resolve_closed_whole_loops(
        problem,
        cache,
        &unresolved_whole,
        &mut new_vertices,
        &mut edges,
        &mut whole_loops_out,
    )?;

    Ok(OpeningClosure {
        new_vertices,
        edges,
        walk_chains,
        whole_loops: whole_loops_out,
    })
}

fn resolve_edge_kind(
    a: &WalkStep,
    b: &WalkStep,
    start: PlanVertex,
    end: PlanVertex,
    coincident_vertices: &BTreeSet<VertexKey>,
) -> Result<PlannedEdgeKind, OpError> {
    let kept_a = a.start_kept_edge.or(b.end_kept_edge);
    let kept_b = a.end_kept_edge.or(b.start_kept_edge);
    let can_extend_to = |target: PlanVertex| match target {
        PlanVertex::New(_) => true,
        PlanVertex::Existing(v) => coincident_vertices.contains(&v),
    };
    if a.start_kept_edge.is_some()
        && b.end_kept_edge.is_some()
        && a.start_shortens != b.end_shortens
    {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::Ambiguous,
            faces: vec![a.from_face, a.other_face],
        });
    }
    if a.end_kept_edge.is_some()
        && b.start_kept_edge.is_some()
        && a.end_shortens != b.start_shortens
    {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::Ambiguous,
            faces: vec![a.from_face, a.other_face],
        });
    }
    let shortens_a = a.start_shortens || b.end_shortens;
    let shortens_b = a.end_shortens || b.start_shortens;

    let continued = a
        .curve
        .continued_continuation()
        .or_else(|| b.curve.continued_continuation())
        .cloned()
        .unwrap_or_default();

    match (kept_a, kept_b, start, end) {
        (Some(e1), Some(e2), PlanVertex::Existing(_), PlanVertex::Existing(_))
            if !shortens_a && !shortens_b && e1 == e2 =>
        {
            Ok(PlannedEdgeKind::CloseKept { kept_edge: e1 })
        }
        (Some(e1), Some(e2), PlanVertex::Existing(v0), PlanVertex::Existing(v1))
            if !shortens_a && !shortens_b =>
        {
            Ok(PlannedEdgeKind::JoinKept {
                edges: [e1, e2],
                gap_vertices: [v0, v1],
            })
        }
        (Some(kept_edge), None, PlanVertex::Existing(_), PlanVertex::New(new_vertex))
            if shortens_a =>
        {
            let edge_end = a
                .start_kept_edge_end
                .or(b.end_kept_edge_end)
                .unwrap_or(true);
            Ok(PlannedEdgeKind::ShortenKept {
                kept_edge,
                cut_end: edge_end,
                new_vertex,
            })
        }
        (Some(kept_edge), None, PlanVertex::Existing(_), target)
            if !shortens_a && can_extend_to(target) =>
        {
            let edge_end = a
                .start_kept_edge_end
                .or(b.end_kept_edge_end)
                .unwrap_or(true);
            Ok(PlannedEdgeKind::ExtendKept {
                kept_edge,
                extend_end: edge_end,
                target,
                continuation: continued,
            })
        }
        (None, Some(kept_edge), PlanVertex::New(new_vertex), PlanVertex::Existing(_))
            if shortens_b =>
        {
            let edge_end = a
                .end_kept_edge_end
                .or(b.start_kept_edge_end)
                .unwrap_or(true);
            Ok(PlannedEdgeKind::ShortenKept {
                kept_edge,
                cut_end: edge_end,
                new_vertex,
            })
        }
        (None, Some(kept_edge), target, PlanVertex::Existing(_))
            if !shortens_b && can_extend_to(target) =>
        {
            let edge_end = a
                .end_kept_edge_end
                .or(b.start_kept_edge_end)
                .unwrap_or(true);
            Ok(PlannedEdgeKind::ExtendKept {
                kept_edge,
                extend_end: edge_end,
                target,
                continuation: continued,
            })
        }
        _ => resolve_single_edge_kind(a, start, end, coincident_vertices),
    }
}

fn resolve_single_edge_kind(
    a: &WalkStep,
    start: PlanVertex,
    end: PlanVertex,
    coincident_vertices: &BTreeSet<VertexKey>,
) -> Result<PlannedEdgeKind, OpError> {
    let can_extend_to = |target: PlanVertex| match target {
        PlanVertex::New(_) => true,
        PlanVertex::Existing(v) => coincident_vertices.contains(&v),
    };
    if let (Some(kept_edge), PlanVertex::Existing(_), PlanVertex::New(new_vertex)) =
        (a.start_kept_edge, start, end)
        && a.start_shortens
    {
        let edge_end = a.start_kept_edge_end.unwrap_or(true);
        return Ok(PlannedEdgeKind::ShortenKept {
            kept_edge,
            cut_end: edge_end,
            new_vertex,
        });
    }
    if let (Some(kept_edge), PlanVertex::Existing(_), target) = (a.start_kept_edge, start, end)
        && !a.start_shortens
        && can_extend_to(target)
    {
        let edge_end = a.start_kept_edge_end.unwrap_or(true);
        return Ok(PlannedEdgeKind::ExtendKept {
            kept_edge,
            extend_end: edge_end,
            target,
            continuation: a
                .curve
                .continued_continuation()
                .cloned()
                .unwrap_or_default(),
        });
    }
    let Some((branch, range, forward)) = &a.branch_info else {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::Ambiguous,
            faces: vec![a.from_face, a.other_face],
        });
    };
    Ok(PlannedEdgeKind::NewBranch {
        branch: branch.clone(),
        range: *range,
        forward: *forward,
    })
}

/// Orders `coedges` into a single closed end-to-start chain, returning `None` if they do not form
/// one single closed loop.
fn order_closed_chain(coedges: &[PlannedCoedge]) -> Option<Vec<PlannedCoedge>> {
    if coedges.is_empty() {
        return None;
    }
    let mut remaining: Vec<PlannedCoedge> = coedges.to_vec();
    let first = remaining.remove(0);
    let mut chain = vec![first];
    while let Some(last) = chain.last().copied() {
        if remaining.is_empty() {
            return (last.end == first.start).then_some(chain);
        }
        let pos = remaining.iter().position(|c| c.start == last.end)?;
        chain.push(remaining.remove(pos));
    }
    None
}

/// Resolves whole-loop cycles that received no edges from corner walks: pairs them across closed
/// surface-surface intersection curves, or drops contractible inner loops when no intersection
/// closes them.
fn resolve_closed_whole_loops(
    problem: &OpeningProblem,
    cache: &mut PairCache,
    unresolved: &[&WholeLoopSpec],
    new_vertices: &mut Vec<Point3>,
    edges: &mut Vec<PlannedEdge>,
    out: &mut BTreeMap<usize, WholeLoopOutcome>,
) -> Result<(), OpError> {
    let mut paired = BTreeSet::<usize>::new();

    for (i, wl_a) in unresolved.iter().enumerate() {
        if paired.contains(&wl_a.cycle_index) {
            continue;
        }
        let Some(surf_a) = problem.surfaces.get(&wl_a.group) else {
            continue;
        };

        // Collect all closed intersection candidates with every other unresolved whole-loop cycle.
        struct ClosedCandidate {
            other_idx: usize,
            other_group: FaceKey,
            branch: Branch,
            period: f64,
            dist: f64,
            forward_a: bool,
        }
        let mut cands: Vec<ClosedCandidate> = Vec::new();
        let mut tangent_error: Option<Vec<FaceKey>> = None;

        for (j, wl_b) in unresolved.iter().enumerate() {
            if i == j || paired.contains(&wl_b.cycle_index) || wl_b.group == wl_a.group {
                continue;
            }
            let Some(surf_b) = problem.surfaces.get(&wl_b.group) else {
                continue;
            };
            let pair_tol = problem
                .tolerance
                .max(surf_a.tolerance)
                .max(surf_b.tolerance);
            let hit = cache.get(wl_a.group, wl_b.group, surf_a, surf_b)?.clone();
            if hit.coincident {
                continue;
            }
            for branch in hit.branches {
                if let Branch::Points { stopped, .. } = &branch
                    && stopped.iter().any(Stop::short)
                {
                    return Err(OpError::RemoveFailed {
                        reason: RemoveReason::NotExtended,
                        faces: expand_group_faces(problem, [wl_a.group, wl_b.group]),
                    });
                }
                let Some(period) = branch.period() else {
                    continue;
                };
                if !branch.closed() || period <= pair_tol {
                    continue;
                }
                if !closed_branch_in_box(&branch, period, &problem.search_box, pair_tol) {
                    continue;
                }
                if closed_branch_is_tangent(
                    &branch,
                    period,
                    &surf_a.surface,
                    surf_a.same_sense,
                    &surf_b.surface,
                    surf_b.same_sense,
                ) {
                    tangent_error = Some(vec![wl_a.group, wl_b.group]);
                    continue;
                }
                let dist_a = mean_distance_to_branch(&branch, period, &wl_a.old_points);
                let dist_b = mean_distance_to_branch(&branch, period, &wl_b.old_points);
                let forward_a = closed_branch_same_direction(
                    &branch,
                    period,
                    wl_a.old_sample_point,
                    wl_a.old_sample_tangent,
                );
                let forward_b = closed_branch_same_direction(
                    &branch,
                    period,
                    wl_b.old_sample_point,
                    wl_b.old_sample_tangent,
                );
                if forward_a == forward_b {
                    continue;
                }
                cands.push(ClosedCandidate {
                    other_idx: j,
                    other_group: wl_b.group,
                    branch,
                    period,
                    dist: 0.5 * (dist_a + dist_b),
                    forward_a,
                });
            }
        }

        if cands.is_empty() {
            if let Some(faces) = tangent_error {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::Tangent,
                    faces,
                });
            }
            if wl_a.droppable_inner {
                out.insert(wl_a.cycle_index, WholeLoopOutcome::Drop);
                continue;
            }
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::DoesNotClose,
                faces: vec![wl_a.group],
            });
        }

        cands.sort_by(|x, y| x.dist.total_cmp(&y.dist));
        if cands.len() >= 2 && (cands[1].dist - cands[0].dist).abs() <= problem.tolerance {
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces: vec![wl_a.group, cands[0].other_group],
            });
        }

        let best = cands.remove(0);
        let wl_b = unresolved[best.other_idx];
        paired.insert(wl_a.cycle_index);
        paired.insert(wl_b.cycle_index);

        let seam_pt = best.branch.point(0.);
        let vid = new_vertices.len();
        new_vertices.push(seam_pt);
        let v = PlanVertex::New(vid);
        let edge_id = edges.len();
        edges.push(PlannedEdge {
            id: edge_id,
            faces: [wl_a.group, wl_b.group],
            start: v,
            end: v,
            start_point: seam_pt,
            end_point: seam_pt,
            kind: PlannedEdgeKind::ClosedBranch {
                branch: best.branch,
                range: (0., best.period),
            },
        });
        out.insert(
            wl_a.cycle_index,
            WholeLoopOutcome::Replace(vec![PlannedCoedge {
                edge_id,
                reversed: !best.forward_a,
                start: v,
                end: v,
            }]),
        );
        out.insert(
            wl_b.cycle_index,
            WholeLoopOutcome::Replace(vec![PlannedCoedge {
                edge_id,
                reversed: best.forward_a,
                start: v,
                end: v,
            }]),
        );
    }

    Ok(())
}

fn closed_branch_in_box(branch: &Branch, period: f64, bounds: &Aabb<Vector3>, margin: f64) -> bool {
    (0..CLOSED_CURVE_SAMPLES).all(|k| {
        let s = period * k as f64 / CLOSED_CURVE_SAMPLES as f64;
        point_in_box(bounds, branch.point(s), margin)
    })
}

fn closed_branch_is_tangent(
    branch: &Branch,
    period: f64,
    sa: &Placed<Surface>,
    sense_a: bool,
    sb: &Placed<Surface>,
    sense_b: bool,
) -> bool {
    (0..CLOSED_CURVE_SAMPLES).any(|k| {
        let s = period * k as f64 / CLOSED_CURVE_SAMPLES as f64;
        surfaces_tangent_at(sa, sense_a, sb, sense_b, branch.point(s))
    })
}

fn mean_distance_to_branch(branch: &Branch, period: f64, points: &[Point3]) -> f64 {
    if points.is_empty() {
        return f64::INFINITY;
    }
    let samples: Vec<Point3> = (0..CLOSED_CURVE_SAMPLES * 2)
        .map(|k| branch.point(period * k as f64 / (CLOSED_CURVE_SAMPLES * 2) as f64))
        .collect();
    let sum: f64 = points
        .iter()
        .map(|&p| {
            samples
                .iter()
                .map(|&q| (q - p).length())
                .fold(f64::INFINITY, f64::min)
        })
        .sum();
    sum / points.len() as f64
}

fn closed_branch_same_direction(
    branch: &Branch,
    period: f64,
    sample_point: Point3,
    sample_tangent: Vector3,
) -> bool {
    use golf_core::geometry::meet::Track;
    let best_s = (0..CLOSED_CURVE_SAMPLES * 4)
        .map(|k| period * k as f64 / (CLOSED_CURVE_SAMPLES * 4) as f64)
        .min_by(|&a, &b| {
            (branch.point(a) - sample_point)
                .length_squared()
                .total_cmp(&(branch.point(b) - sample_point).length_squared())
        })
        .unwrap_or(0.);
    branch.along(best_s).dot(sample_tangent) > 0.
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::SpaceCurve;
    use golf_spaces::Rigid;

    use super::*;
    use crate::remove::closure::DEFAULT_CAPS;
    use crate::remove::closure::EndCorner;
    use crate::remove::closure::KeptWalk;
    use crate::remove::closure::StartCorner;
    use crate::remove::closure::tests::TOL;
    use crate::remove::closure::tests::harvest_keys;
    use crate::remove::closure::tests::plane_surface;
    use crate::remove::closure::tests::straight_kept_step;
    use crate::remove::closure::tests::straight_step;
    use crate::remove::closure::tests::synthetic_step;
    use crate::remove::edges::CurveSource;
    use crate::remove::edges::KeptContinuation;
    use crate::remove::edges::WalkCurve;

    #[test]
    fn combine_walks_prunes_disagreeing_walks_before_hitting_combination_cap() {
        let (f, e, v) = harvest_keys();
        let (top, front, right) = (f[0], f[1], f[2]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(100., 100., 100.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));
        surfaces.insert(
            right,
            plane_surface(Point3::new(50., 0., 0.), Vector3::X, Vector3::Y),
        );

        // Four independent pairs along `top <-> front` at distinct x stretches, where each start
        // on `top` and `front` has 1 genuine step plus 3 bogus steps to `right` (which has no
        // matching starts). Naive combinations = 4^8 = 65536 >> DEFAULT_CAPS.max_combinations.
        let pairs = [
            (
                v[0],
                v[1],
                e[0],
                e[1],
                Point3::new(0., 0., 10.),
                Point3::new(2., 0., 10.),
            ),
            (
                v[2],
                v[3],
                e[2],
                e[3],
                Point3::new(6., 0., 10.),
                Point3::new(8., 0., 10.),
            ),
            (
                v[4],
                v[5],
                e[4],
                e[5],
                Point3::new(12., 0., 10.),
                Point3::new(14., 0., 10.),
            ),
            (
                v[6],
                v[7],
                e[6],
                e[7],
                Point3::new(18., 0., 10.),
                Point3::new(20., 0., 10.),
            ),
        ];

        let mut starts = Vec::new();
        let mut ends = Vec::new();
        let mut all_candidates = Vec::new();

        for (i, &(vs, ve, es, ee, ps, pe)) in pairs.iter().enumerate() {
            starts.push(StartCorner {
                vertex: vs,
                position: ps,
                group: top,
                other_group: front,
                kept_edge: Some(es),
                kept_edge_end: None,
                outward_periodic_limit: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            });
            ends.push(EndCorner {
                vertex: ve,
                position: pe,
                group: top,
                other_group: front,
                kept_edge: Some(ee),
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            });
            let mut cands = Vec::new();
            // Three bogus detours via `right` placed first so naive search hits the cap before
            // reaching the agreeing combination.
            for k in 1..=3 {
                let detour = Point3::new(50., k as f64, 10.);
                cands.push(CandidateWalk {
                    start_index: i,
                    end_vertex: ve,
                    steps: vec![
                        straight_step(
                            [top, right],
                            [StepEndpoint::Existing(vs), StepEndpoint::New],
                            [ps, detour],
                            &search_box,
                        ),
                        straight_step(
                            [top, right],
                            [StepEndpoint::New, StepEndpoint::Existing(ve)],
                            [detour, pe],
                            &search_box,
                        ),
                    ],
                });
            }
            cands.push(CandidateWalk {
                start_index: i,
                end_vertex: ve,
                steps: vec![straight_kept_step(
                    [top, front],
                    [StepEndpoint::Existing(vs), StepEndpoint::Existing(ve)],
                    [ps, pe],
                    [Some(es), Some(ee)],
                    &search_box,
                )],
            });
            all_candidates.push(cands);
        }

        for (i, &(vs, ve, es, ee, ps, pe)) in pairs.iter().enumerate() {
            let start_index = 4 + i;
            starts.push(StartCorner {
                vertex: ve,
                position: pe,
                group: front,
                other_group: top,
                kept_edge: Some(ee),
                kept_edge_end: None,
                outward_periodic_limit: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            });
            ends.push(EndCorner {
                vertex: vs,
                position: ps,
                group: front,
                other_group: top,
                kept_edge: Some(es),
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            });
            let mut cands = Vec::new();
            for k in 1..=3 {
                let detour = Point3::new(50., 0., 10. - k as f64);
                cands.push(CandidateWalk {
                    start_index,
                    end_vertex: vs,
                    steps: vec![
                        straight_step(
                            [front, right],
                            [StepEndpoint::Existing(ve), StepEndpoint::New],
                            [pe, detour],
                            &search_box,
                        ),
                        straight_step(
                            [front, right],
                            [StepEndpoint::New, StepEndpoint::Existing(vs)],
                            [detour, ps],
                            &search_box,
                        ),
                    ],
                });
            }
            cands.push(CandidateWalk {
                start_index,
                end_vertex: vs,
                steps: vec![straight_kept_step(
                    [front, top],
                    [StepEndpoint::Existing(ve), StepEndpoint::Existing(vs)],
                    [pe, ps],
                    [Some(ee), Some(es)],
                    &search_box,
                )],
            });
            all_candidates.push(cands);
        }

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front, right]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts,
            ends,
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let mut cache = PairCache::new(problem.search_box, problem.tolerance);
        let whole_loop_groups = BTreeSet::new();
        let out = solve_walk_combinations(
            &problem,
            &mut all_candidates,
            &whole_loop_groups,
            &mut cache,
            DEFAULT_CAPS,
        )
        .expect("solve_walk_combinations succeeds");
        assert!(!out.cap_hit, "must not hit combination cap");
        assert_eq!(
            out.combo_count, 1,
            "arc-consistency filter leaves one combination"
        );
        assert_eq!(
            out.valid_closures.len(),
            1,
            "unique agreeing closure must be found"
        );
        assert_eq!(out.valid_closures[0].edges.len(), 4);
    }

    #[test]
    fn combine_walks_keeps_differently_parameterised_agreeing_steps() {
        use golf_core::geometry::NurbsCurve;
        use golf_core::nurbs::KnotVector;
        use golf_core::nurbs::Spline;

        let (f, e, v) = harvest_keys();
        let (top, front) = (f[0], f[1]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let p0 = Point3::new(0., 0., 10.);
        let p1 = Point3::new(10., 0., 10.);
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));

        // Build a non-uniform cubic NURBS along the exact same line segment from p1 to p0 whose
        // parameter midpoint u = 0.5 evaluates to x = 8.525 (3.525 mm away from the line midpoint
        // x = 5.0), so `agrees_with` must accept via its on-curve projection path.
        let knots =
            KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false).expect("cubic knots");
        let spline = Spline::new(
            knots,
            vec![
                Vector3::new(10., 0., 10.),
                Vector3::new(9.9, 0., 10.),
                Vector3::new(9.5, 0., 10.),
                Vector3::new(0., 0., 10.),
            ],
            None,
        )
        .expect("non-uniform straight cubic builds");
        let nurbs = NurbsCurve::new(spline).expect("nurbs curve builds");
        let placed = Placed::new(Curve::Nurbs(nurbs), Rigid::IDENTITY);
        let nurbs_curve = WalkCurve {
            curve: SpaceCurve::Free(Arc::new(placed)),
            valid_range: (0., 1.),
            period: None,
            start_u: 0.,
            sign: 1.,
            max_travel_override: None,
            source: CurveSource::Continued(KeptContinuation::Stored),
        };
        let nurbs_mid = nurbs_curve.point_at_travel(0.5);
        assert!(
            (nurbs_mid - Point3::new(5., 0., 10.)).length() > 1.0,
            "NURBS midpoint must differ sharply from arc-length midpoint"
        );

        let line_step = straight_kept_step(
            [top, front],
            [StepEndpoint::Existing(v[0]), StepEndpoint::Existing(v[1])],
            [p0, p1],
            [Some(e[0]), Some(e[1])],
            &search_box,
        );
        let mut nurbs_step = synthetic_step(
            [front, top],
            [StepEndpoint::Existing(v[1]), StepEndpoint::Existing(v[0])],
            [p1, p0, nurbs_mid],
            nurbs_curve,
            1.0,
        );
        nurbs_step.start_kept_edge = Some(e[1]);
        nurbs_step.end_kept_edge = Some(e[0]);

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                StartCorner {
                    vertex: v[0],
                    position: p0,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[1],
                    position: p1,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p1,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p0,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let mut all_candidates = vec![
            vec![CandidateWalk {
                start_index: 0,
                end_vertex: v[1],
                steps: vec![line_step],
            }],
            vec![CandidateWalk {
                start_index: 1,
                end_vertex: v[0],
                steps: vec![nurbs_step],
            }],
        ];

        let mut cache = PairCache::new(problem.search_box, problem.tolerance);
        let whole_loop_groups = BTreeSet::new();
        let out = solve_walk_combinations(
            &problem,
            &mut all_candidates,
            &whole_loop_groups,
            &mut cache,
            DEFAULT_CAPS,
        )
        .expect("differently parameterised steps stay agreeing");
        assert_eq!(out.valid_closures.len(), 1);
        assert_eq!(out.valid_closures[0].edges.len(), 1);
    }

    #[test]
    fn combine_walks_two_start_face_first_walk_without_match_second_supplies_it_at_full_tol() {
        let (f, e, v) = harvest_keys();
        let (top, front, right, left) = (f[0], f[1], f[2], f[3]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));
        surfaces.insert(
            right,
            plane_surface(Point3::new(10., 0., 0.), Vector3::X, Vector3::Y),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));

        // `front` has two starts:
        //   - start 0 on `front` (1 candidate, chosen first by MRV): connects `front <-> left`
        //     (does NOT supply the step matching `right -> front`).
        //   - start 1 on `front` (2 candidates, chosen later): candidate 0 is a decoy; candidate 1
        //     supplies the `front -> right` step with its midpoint shifted by `1.5 * step_tol`
        //     (within `SHARED_EDGE_AGREEMENT_FACTOR * step_tol = 2 * step_tol`).
        // Start 2 (`left`, 1 candidate) matches start 0; start 3 (`right`, 1 candidate) matches
        // start 1's second candidate. Also start 0 and start 1 both supply edges to `top`
        // (a whole-loop group, exempt from opposite-step matching) in a small test of mixing
        // whole-loop and multi-start faces.
        let p_fl0 = Point3::new(0., 0., 2.);
        let p_fl1 = Point3::new(0., 0., 8.);
        let p_fr0 = Point3::new(10., 0., 8.);
        let p_fr1 = Point3::new(10., 0., 2.);

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front, right, left]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                StartCorner {
                    vertex: v[0],
                    position: p_fl0,
                    group: front,
                    other_group: left,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[2],
                    position: p_fr0,
                    group: front,
                    other_group: right,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[1],
                    position: p_fl1,
                    group: left,
                    other_group: front,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[3],
                    position: p_fr1,
                    group: right,
                    other_group: front,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p_fl1,
                    group: front,
                    other_group: left,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[3],
                    position: p_fr1,
                    group: front,
                    other_group: right,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p_fl0,
                    group: left,
                    other_group: front,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[2],
                    position: p_fr0,
                    group: right,
                    other_group: front,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let mut step_fr_shifted = straight_kept_step(
            [front, right],
            [StepEndpoint::Existing(v[2]), StepEndpoint::Existing(v[3])],
            [p_fr0, p_fr1],
            [Some(e[2]), Some(e[3])],
            &search_box,
        );
        // Shift midpoint by 1.5 * TOL (> TOL, <= 2 * TOL = SHARED_EDGE_AGREEMENT_FACTOR * TOL).
        step_fr_shifted.mid_point += Vector3::new(0., 1.5 * TOL, 0.);

        let mut all_candidates = vec![
            // Start 0 (front -> left): 1 candidate, does NOT supply `front -> right`.
            vec![CandidateWalk {
                start_index: 0,
                end_vertex: v[1],
                steps: vec![straight_kept_step(
                    [front, left],
                    [StepEndpoint::Existing(v[0]), StepEndpoint::Existing(v[1])],
                    [p_fl0, p_fl1],
                    [Some(e[0]), Some(e[1])],
                    &search_box,
                )],
            }],
            // Start 1 (front -> right): 2 candidates; candidate 0 steps to `top` (whole loop) and
            // does NOT supply `front -> right`; candidate 1 supplies `front -> right`.
            vec![
                CandidateWalk {
                    start_index: 1,
                    end_vertex: v[3],
                    steps: vec![straight_kept_step(
                        [front, top],
                        [StepEndpoint::Existing(v[2]), StepEndpoint::Existing(v[3])],
                        [p_fr0, p_fr1],
                        [Some(e[2]), Some(e[3])],
                        &search_box,
                    )],
                },
                CandidateWalk {
                    start_index: 1,
                    end_vertex: v[3],
                    steps: vec![step_fr_shifted],
                },
            ],
            // Start 2 (left -> front): 1 candidate.
            vec![CandidateWalk {
                start_index: 2,
                end_vertex: v[0],
                steps: vec![straight_kept_step(
                    [left, front],
                    [StepEndpoint::Existing(v[1]), StepEndpoint::Existing(v[0])],
                    [p_fl1, p_fl0],
                    [Some(e[1]), Some(e[0])],
                    &search_box,
                )],
            }],
            // Start 3 (right -> front): 1 candidate.
            vec![CandidateWalk {
                start_index: 3,
                end_vertex: v[2],
                steps: vec![straight_kept_step(
                    [right, front],
                    [StepEndpoint::Existing(v[3]), StepEndpoint::Existing(v[2])],
                    [p_fr1, p_fr0],
                    [Some(e[3]), Some(e[2])],
                    &search_box,
                )],
            }],
        ];

        // Treat `top` as a whole-loop group so candidate 0 on start 1 survives pre-filtering
        // (testing that MRV + backward check still keeps start 1's candidate 1 after start 0 and
        // start 3 are already chosen).
        let whole_loop_groups = BTreeSet::from([top]);
        let mut cache = PairCache::new(problem.search_box, problem.tolerance);
        let out = solve_walk_combinations(
            &problem,
            &mut all_candidates,
            &whole_loop_groups,
            &mut cache,
            DEFAULT_CAPS,
        )
        .expect("second start on front supplies matching step at full agreement tolerance");
        assert!(!out.cap_hit);
        assert_eq!(
            out.combo_count, 1,
            "backward check prunes candidate 0 before assembly"
        );
        assert_eq!(out.valid_closures.len(), 1);
        assert_eq!(out.valid_closures[0].edges.len(), 2);
        // Verify original start order is preserved in walk_chains.
        assert_eq!(
            out.valid_closures[0]
                .walk_chains
                .iter()
                .map(|(i, _, _)| *i)
                .collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
    }

    #[test]
    fn combine_walks_filter_emptying_start_refuses_does_not_close_naming_both_faces() {
        let (f, e, v) = harvest_keys();
        let (top, front, right) = (f[0], f[1], f[2]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let p0 = Point3::new(0., 0., 10.);
        let p1 = Point3::new(10., 0., 10.);
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));
        surfaces.insert(
            right,
            plane_surface(Point3::new(10., 0., 0.), Vector3::X, Vector3::Y),
        );

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front, right]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![StartCorner {
                vertex: v[0],
                position: p0,
                group: top,
                other_group: front,
                kept_edge: Some(e[0]),
                kept_edge_end: None,
                outward_periodic_limit: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            }],
            ends: vec![EndCorner {
                vertex: v[1],
                position: p1,
                group: top,
                other_group: front,
                kept_edge: Some(e[1]),
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            }],
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let mut all_candidates = vec![vec![CandidateWalk {
            start_index: 0,
            end_vertex: v[1],
            steps: vec![straight_kept_step(
                [top, front],
                [StepEndpoint::Existing(v[0]), StepEndpoint::Existing(v[1])],
                [p0, p1],
                [Some(e[0]), Some(e[1])],
                &search_box,
            )],
        }]];

        let mut cache = PairCache::new(problem.search_box, problem.tolerance);
        let whole_loop_groups = BTreeSet::new();
        let err = solve_walk_combinations(
            &problem,
            &mut all_candidates,
            &whole_loop_groups,
            &mut cache,
            DEFAULT_CAPS,
        )
        .expect_err("start with no agreeing step on front must refuse");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::DoesNotClose,
                faces: vec![top, front],
            }
        );
    }

    #[test]
    fn k4_keeps_new_endpoints_1_5_tol_apart_clustering_to_earlier_point() {
        let (f, e, v) = harvest_keys();
        let (top, front, left) = (f[0], f[1], f[2]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(20., 20., 20.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            front,
            plane_surface(Point3::new(0., 0., 0.), -Vector3::Y, Vector3::X),
        );
        surfaces.insert(
            left,
            plane_surface(Point3::new(0., 0., 0.), -Vector3::X, Vector3::Y),
        );

        let p_top_left = Point3::new(0., 10., 10.);
        let p_front_right = Point3::new(10., 0., 10.);
        let p_left_bot = Point3::new(0., 0., 0.);
        // Earlier vertex at (0, 0, 10); two later `New` endpoints sit at ±0.75 * TOL along X
        // (1.5 * TOL apart from each other, each within 1.0 * TOL of the earlier point so both
        // cluster to it in `assemble_closure`).
        let p_center = Point3::new(0., 0., 10.);
        let p_minus = Point3::new(-0.75 * TOL, 0., 10.);
        let p_plus = Point3::new(0.75 * TOL, 0., 10.);

        let mk_start =
            |group: FaceKey, other_group: FaceKey, vertex: VertexKey, pos: Point3| StartCorner {
                group,
                other_group,
                vertex,
                position: pos,
                kept_edge: None,
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
                outward_periodic_limit: None,
            };
        let mk_end =
            |group: FaceKey, other_group: FaceKey, vertex: VertexKey, pos: Point3| EndCorner {
                group,
                other_group,
                vertex,
                position: pos,
                kept_edge: None,
                kept_edge_end: None,
                walk_curve: KeptWalk::None,
                inward_walk_curve: None,
            };

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front, left]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                mk_start(left, top, v[0], p_top_left),
                mk_start(top, front, v[1], p_front_right),
                mk_start(front, left, v[2], p_left_bot),
            ],
            ends: vec![
                mk_end(left, front, v[2], p_left_bot),
                mk_end(top, left, v[0], p_top_left),
                mk_end(front, top, v[1], p_front_right),
            ],
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        // Walk 0 (left): v[0] -> New(p_center) on (left, top), then New(p_center) -> v[2] on (left, front).
        let walk_left = CandidateWalk {
            start_index: 0,
            end_vertex: v[2],
            steps: vec![
                straight_kept_step(
                    [left, top],
                    [StepEndpoint::Existing(v[0]), StepEndpoint::New],
                    [p_top_left, p_center],
                    [Some(e[0]), None],
                    &search_box,
                ),
                straight_kept_step(
                    [left, front],
                    [StepEndpoint::New, StepEndpoint::Existing(v[2])],
                    [p_center, p_left_bot],
                    [None, Some(e[1])],
                    &search_box,
                ),
            ],
        };
        // Walk 1 (top): v[1] -> New(p_minus) on (top, front), then New(p_minus) -> v[0] on (top, left).
        let walk_top = CandidateWalk {
            start_index: 1,
            end_vertex: v[0],
            steps: vec![
                straight_kept_step(
                    [top, front],
                    [StepEndpoint::Existing(v[1]), StepEndpoint::New],
                    [p_front_right, p_minus],
                    [Some(e[2]), None],
                    &search_box,
                ),
                straight_kept_step(
                    [top, left],
                    [StepEndpoint::New, StepEndpoint::Existing(v[0])],
                    [p_minus, p_top_left],
                    [None, Some(e[0])],
                    &search_box,
                ),
            ],
        };
        // Walk 2 (front): v[2] -> New(p_plus) on (front, left), then New(p_plus) -> v[1] on (front, top).
        let walk_front = CandidateWalk {
            start_index: 2,
            end_vertex: v[1],
            steps: vec![
                straight_kept_step(
                    [front, left],
                    [StepEndpoint::Existing(v[2]), StepEndpoint::New],
                    [p_left_bot, p_plus],
                    [Some(e[1]), None],
                    &search_box,
                ),
                straight_kept_step(
                    [front, top],
                    [StepEndpoint::New, StepEndpoint::Existing(v[1])],
                    [p_plus, p_front_right],
                    [None, Some(e[2])],
                    &search_box,
                ),
            ],
        };

        let mut all_candidates = vec![vec![walk_left], vec![walk_top], vec![walk_front]];
        let starts_by_group = BTreeMap::from([(left, vec![0]), (top, vec![1]), (front, vec![2])]);
        let whole_loops = BTreeSet::new();
        let c_tol = cluster_tolerance(&problem);
        assert!(
            (p_plus - p_minus).length() > TOL && (p_plus - p_minus).length() < c_tol,
            "the two new endpoints must be 1.5 tolerances apart (above TOL, below 2 * TOL)"
        );

        filter_candidates_arc_consistent(
            &problem,
            &mut all_candidates,
            &starts_by_group,
            &whole_loops,
            c_tol,
        )
        .expect("arc consistency must keep pair whose endpoints are 1.5 * tol apart");
        assert!(all_candidates.iter().all(|c| c.len() == 1));

        let mut cache = PairCache::new(search_box, TOL);
        let walks: Vec<&CandidateWalk> = all_candidates.iter().map(|c| &c[0]).collect();
        let closure = assemble_closure(&problem, &mut cache, &walks, &whole_loops)
            .expect("assemble_closure clusters both endpoints to the earlier third point");
        assert_eq!(closure.new_vertices.len(), 1);
    }
}
