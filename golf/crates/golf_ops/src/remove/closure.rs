/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Planning the closure of each opening as data before editing the part.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_bvh::Aabb;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::intersections;
use golf_core::intersect::Branch;
use golf_core::intersect::Stop;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::RemoveReason;
use super::edges::CurveSource;
use super::edges::KeptContinuation;
use super::edges::PairCache;
use super::edges::TravelMeeting;
use super::edges::WalkCurve;
use super::edges::kept_edge_corner_info;
use super::opening::BodyOpenings;
use super::opening::Opening;
use super::surfaces::PreparedSurface;
use crate::OpError;

/// Maximum angle in radians between two neighbour surfaces' normals at an intersection point
/// for them to be refused as tangent. A design value, not rounding.
pub(super) const TANGENT_ANGLE: f64 = core::f64::consts::PI / 180.;

/// Search limits across one opening. Hitting any limit refuses the opening as `Ambiguous` even if
/// a candidate closure was already found.
#[derive(Clone, Copy, Debug)]
struct SearchCaps {
    max_walk_steps: usize,
    max_candidate_walks: usize,
    max_walk_expansions: usize,
    max_combinations: usize,
}

/// Default search caps for one opening. Design values, not rounding.
const DEFAULT_CAPS: SearchCaps = SearchCaps {
    max_walk_steps: 16,
    max_candidate_walks: 32,
    max_walk_expansions: 512,
    max_combinations: 256,
};

/// Tolerance multiplier when comparing two faces' independent walks along a shared edge: each
/// walk's curve and endpoints may sit up to one tolerance from the exact intersection.
const SHARED_EDGE_AGREEMENT_FACTOR: f64 = 2.;

/// Maximum Newton iterations refining a triple-surface crossing vertex.
const REFINE_STEPS: usize = 12;

/// Sample points along a closed whole-loop curve used to check tangency and box containment.
const CLOSED_CURVE_SAMPLES: usize = 16;

/// Sample points along a boundary loop used for distance comparisons and period-wrap checks.
const LOOP_SAMPLES_PER_EDGE: usize = 8;

/// Endpoint of a planned edge: an existing corner vertex or a new vertex index in `new_vertices`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PlanVertex {
    Existing(VertexKey),
    New(usize),
}

/// Outward continuation state for a corner's kept edge.
#[derive(Clone, Debug)]
pub(super) enum KeptWalk {
    /// No kept edge separates the two groups at this corner (a four-face corner).
    None,
    /// Outward continuation of the kept edge built successfully.
    Ready(WalkCurve),
    /// Outward continuation failed (e.g. a spline hit a pole); preserved as its own state so an
    /// unused corner does not abort the opening and a used corner never falls back to a fresh
    /// unconstrained intersection search.
    Failed(OpError),
}

/// One start corner of a walk on `group`: kept edge `kept_edge` (when present) between `group`
/// and `other_group` ends at `vertex`, continuing along `walk_curve` into the opening. When
/// `kept_edge` is `None` (a four-face corner where `group` and `other_group` share no kept edge),
/// the walk starts directly along an intersection branch between them.
#[derive(Clone, Debug)]
pub(super) struct StartCorner {
    pub vertex: VertexKey,
    pub position: Point3,
    pub group: FaceKey,
    pub other_group: FaceKey,
    pub kept_edge: Option<EdgeKey>,
    /// Whether `vertex` is the end (`true`) or start (`false`) of `kept_edge`.
    pub kept_edge_end: Option<bool>,
    /// For a periodic outward `walk_curve` on a two-vertex kept edge, the travel distance along
    /// `walk_curve` (in its own parameter units) from `vertex` to the edge's far vertex.
    pub outward_periodic_limit: Option<f64>,
    pub walk_curve: KeptWalk,
    /// Inward walk strictly along `kept_edge`'s existing range, used when outward continuation
    /// finds no candidate or failed.
    pub inward_walk_curve: Option<WalkCurve>,
}

/// One target (end) corner on `group`: kept edge `kept_edge` (when present) between `group` and
/// `other_group` starts at `vertex`, leaving the opening. `walk_curve` continues `kept_edge` back
/// into the opening so a walk that meets `other_group` along a kept smooth edge can turn onto it.
#[derive(Clone, Debug)]
pub(super) struct EndCorner {
    pub vertex: VertexKey,
    pub position: Point3,
    pub group: FaceKey,
    pub other_group: FaceKey,
    pub kept_edge: Option<EdgeKey>,
    /// Whether `vertex` is the end (`true`) or start (`false`) of `kept_edge`.
    pub kept_edge_end: Option<bool>,
    pub walk_curve: KeptWalk,
    /// Inward walk strictly along `kept_edge`'s existing range, used to detect a closing crossing
    /// strictly inside `kept_edge`.
    pub inward_walk_curve: Option<WalkCurve>,
}

/// One kept edge of a neighbour group, used to detect curves that cross into the face's existing
/// boundary (`WouldShrink`).
#[derive(Clone, Debug)]
pub(super) struct KeptEdgeSegment {
    pub edge: EdgeKey,
    pub curve: SpaceCurve,
    pub range: (f64, f64),
    pub bounds: Option<Aabb<Vector3>>,
}

/// A boundary cycle that forms a whole loop on `group` (zero corners on the cycle).
#[derive(Clone, Debug)]
pub(super) struct WholeLoopSpec {
    pub cycle_index: usize,
    pub group: FaceKey,
    pub old_points: Vec<Point3>,
    pub droppable_inner: bool,
    pub old_sample_point: Point3,
    pub old_sample_tangent: Vector3,
}

/// Plain-data closure problem for one opening.
pub(super) struct OpeningProblem {
    pub groups: BTreeSet<FaceKey>,
    pub surfaces: BTreeMap<FaceKey, PreparedSurface>,
    pub search_box: Aabb<Vector3>,
    pub tolerance: f64,
    pub starts: Vec<StartCorner>,
    pub ends: Vec<EndCorner>,
    pub kept_edges: BTreeMap<FaceKey, Vec<KeptEdgeSegment>>,
    pub whole_loops: Vec<WholeLoopSpec>,
}

/// How a planned edge between `faces[0]` and `faces[1]` is built during editing.
#[derive(Clone, Debug)]
pub(super) enum PlannedEdgeKind {
    /// Extends `kept_edge` past one end to `target` (a new crossing vertex or an unmoved existing
    /// corner vertex lying within tolerance of the crossing).
    ExtendKept {
        kept_edge: EdgeKey,
        extend_end: bool,
        target: PlanVertex,
        continuation: KeptContinuation,
    },
    /// Shortens `kept_edge` by moving one end (`cut_end`: `true` for end vertex, `false` for
    /// start vertex) inward to `new_vertex`.
    ShortenKept {
        kept_edge: EdgeKey,
        cut_end: bool,
        new_vertex: usize,
    },
    /// Joins two kept edges on the same curve across the opening into the lower key.
    JoinKept {
        edges: [EdgeKey; 2],
        gap_vertices: [VertexKey; 2],
    },
    /// Closes one kept periodic edge all the way round into a whole turn with one vertex.
    CloseKept { kept_edge: EdgeKey },
    /// A new edge along an intersection branch between `faces[0]` and `faces[1]`.
    NewBranch {
        branch: Branch,
        range: (f64, f64),
        forward: bool,
    },
    /// A new closed intersection loop between `faces[0]` and `faces[1]`.
    ClosedBranch { branch: Branch, range: (f64, f64) },
}

/// One planned edge of an opening's closure.
#[derive(Clone, Debug)]
pub(super) struct PlannedEdge {
    pub id: usize,
    pub faces: [FaceKey; 2],
    pub start: PlanVertex,
    pub end: PlanVertex,
    pub start_point: Point3,
    pub end_point: Point3,
    pub kind: PlannedEdgeKind,
}

/// Directed reference to a [`PlannedEdge`] in a face's replacement chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PlannedCoedge {
    pub edge_id: usize,
    pub reversed: bool,
    pub start: PlanVertex,
    pub end: PlanVertex,
}

/// How a whole-loop boundary cycle is resolved.
#[derive(Clone, Debug)]
pub(super) enum WholeLoopOutcome {
    /// Drop the inner loop (plain hole or boss).
    Drop,
    /// Replace the loop with this closed chain of planned coedges.
    Replace(Vec<PlannedCoedge>),
}

/// Complete planned closure for one opening.
#[derive(Clone, Debug)]
pub(super) struct OpeningClosure {
    pub new_vertices: Vec<Point3>,
    pub edges: Vec<PlannedEdge>,
    /// `(start_index, end_vertex, coedges)` for each start corner in `OpeningProblem::starts`.
    pub walk_chains: Vec<(usize, VertexKey, Vec<PlannedCoedge>)>,
    /// Keyed by `cycle_index` in `Opening::cycles`.
    pub whole_loops: BTreeMap<usize, WholeLoopOutcome>,
}

/// Planned closures for all openings of a body.
#[derive(Clone, Debug)]
pub(super) struct BodyClosure {
    pub openings: Vec<OpeningClosure>,
}

/// Plans closures for every opening of `body`, extending bounded neighbour surfaces lazily per
/// neighbour only when walks or whole-loop intersections need them.
pub(super) fn plan_body(
    part: &Part,
    body: &mut BodyOpenings,
    tolerance: f64,
) -> Result<BodyClosure, OpError> {
    let mut closures = Vec::with_capacity(body.openings.len());
    for opening_index in 0..body.openings.len() {
        let mut corner_groups = BTreeSet::new();
        let mut non_droppable_wl_groups = BTreeSet::new();
        let mut droppable_cycles = BTreeMap::new();
        for (cycle_index, cycle) in body.openings[opening_index].cycles.iter().enumerate() {
            if cycle.corners.is_empty() {
                let droppable = is_droppable_inner_loop(part, body, &cycle.coedges)?;
                droppable_cycles.insert(cycle_index, droppable);
                if !droppable && let Some(first) = cycle.coedges.first() {
                    non_droppable_wl_groups.insert(first.group);
                }
            } else {
                for coedge in &cycle.coedges {
                    corner_groups.insert(coedge.group);
                }
            }
        }

        // First extend only groups participating in cornered cycles, leaving whole-loop-only
        // neighbours (such as a lofted or NURBS face losing only an inner hole) untouched.
        for &g in &corner_groups {
            body.surfaces.ensure_extended(g)?;
        }

        let try_solve = |body: &BodyOpenings| -> Result<OpeningClosure, OpError> {
            let problem = build_problem(
                part,
                body,
                &body.openings[opening_index],
                &droppable_cycles,
                tolerance,
            )?;
            solve_opening(&problem, |group, point| {
                group_contains_point(part, body, group, point, tolerance)
            })
        };

        let mut result = try_solve(body);
        if let Err(first_err) = result {
            if !matches!(
                first_err,
                OpError::RemoveFailed {
                    reason: RemoveReason::NotExtended | RemoveReason::DoesNotClose,
                    ..
                }
            ) {
                return Err(first_err);
            }
            // Retry after extending non-droppable whole-loop groups, skipping any group whose
            // extension fails so an unrelated unextendable face does not mask `first_err`.
            let mut extended_any = false;
            for &g in &non_droppable_wl_groups {
                if !body.surfaces.is_extended(g) && body.surfaces.ensure_extended(g).is_ok() {
                    extended_any = true;
                }
            }
            result = if extended_any {
                try_solve(body)
            } else {
                Err(first_err.clone())
            };
            if let Err(OpError::RemoveFailed {
                reason: RemoveReason::NotExtended | RemoveReason::DoesNotClose,
                ref faces,
            }) = result
            {
                let to_extend: Vec<FaceKey> = faces
                    .iter()
                    .copied()
                    .filter(|g| {
                        body.openings[opening_index].groups.contains(g)
                            && !body.surfaces.is_extended(*g)
                    })
                    .collect();
                let mut extended_named = false;
                for g in to_extend {
                    if body.surfaces.ensure_extended(g).is_ok() {
                        extended_named = true;
                    }
                }
                if extended_named {
                    result = try_solve(body);
                }
            }
            if matches!(
                result,
                Err(OpError::RemoveFailed {
                    reason: RemoveReason::DoesNotClose,
                    ..
                })
            ) {
                result = Err(first_err);
            }
        }
        closures.push(result?);
    }
    Ok(BodyClosure { openings: closures })
}

/// Whether `point` lies inside or on the present face(s) of `group` in `part`.
fn group_contains_point(
    part: &Part,
    body: &BodyOpenings,
    group: FaceKey,
    point: Point3,
    tolerance: f64,
) -> bool {
    let members = body
        .group_members
        .get(&group)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    members.iter().any(|&f| {
        let Ok(face) = part.face(f) else {
            return false;
        };
        let Some(geom) = face.parametric_geometry_local() else {
            return false;
        };
        let tol = tolerance.max(face.record().tolerance());
        geom.holds(&point, geom.low(), tol)
    })
}

/// Builds an [`OpeningProblem`] from `part` and an analysed [`Opening`].
fn build_problem(
    part: &Part,
    body: &BodyOpenings,
    opening: &Opening,
    droppable_cycles: &BTreeMap<usize, bool>,
    tolerance: f64,
) -> Result<OpeningProblem, OpError> {
    let mut surfaces = BTreeMap::new();
    for &g in &opening.groups {
        let surf = body
            .surfaces
            .get(g)
            .cloned()
            .ok_or_else(|| OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: vec![g],
            })?;
        surfaces.insert(g, surf);
    }

    let mut starts = Vec::new();
    let mut ends = Vec::new();
    let mut whole_loops = Vec::new();

    for (cycle_index, cycle) in opening.cycles.iter().enumerate() {
        if cycle.corners.is_empty() {
            let Some(first) = cycle.coedges.first() else {
                continue;
            };
            let group = first.group;
            let (old_points, old_sample_point, old_sample_tangent) =
                sample_cycle_points(part, &cycle.coedges)?;
            let droppable_inner = droppable_cycles.get(&cycle_index).copied().unwrap_or(false);
            whole_loops.push(WholeLoopSpec {
                cycle_index,
                group,
                old_points,
                droppable_inner,
                old_sample_point,
                old_sample_tangent,
            });
            continue;
        }

        for corner in &cycle.corners {
            let position = part.vertex(corner.vertex)?.point_local();
            // `corner.next_group` starts a boundary run at `corner.vertex`; its kept edge with
            // `corner.prev_group` (when present) ends at `corner.vertex`.
            let (kept_edge_end, outward_periodic_limit, walk_curve, inward_walk_curve) =
                match corner.kept_edge {
                    Some(kept_edge) => {
                        let pair = [corner.next_group, corner.prev_group];
                        let info = kept_edge_corner_info(part, kept_edge, corner.vertex, pair)?;
                        let outward = match WalkCurve::from_kept_edge(
                            part,
                            kept_edge,
                            corner.vertex,
                            &opening.search_box,
                            pair,
                        ) {
                            Ok(wc) => KeptWalk::Ready(wc),
                            Err(err @ OpError::RemoveFailed { .. }) => KeptWalk::Failed(err),
                            Err(err) => return Err(err),
                        };
                        // Periodic kept walks stay in the stored curve's parameterisation, so
                        // derive the far-vertex limit from `info.far_u` directly (staying `None`
                        // only for a one-vertex closed loop).
                        let outward_periodic_limit = match &outward {
                            KeptWalk::Ready(wc) if wc.period.is_some() => {
                                info.far_u.and_then(|far_u| wc.u_to_travel(far_u, 0.))
                            }
                            _ => None,
                        };
                        let inward =
                            WalkCurve::inward_from_kept_edge(part, kept_edge, corner.vertex, pair)?;
                        (
                            Some(info.at_end),
                            outward_periodic_limit,
                            outward,
                            Some(inward),
                        )
                    }
                    None => (None, None, KeptWalk::None, None),
                };
            starts.push(StartCorner {
                vertex: corner.vertex,
                position,
                group: corner.next_group,
                other_group: corner.prev_group,
                kept_edge: corner.kept_edge,
                kept_edge_end,
                outward_periodic_limit,
                walk_curve: walk_curve.clone(),
                inward_walk_curve: inward_walk_curve.clone(),
            });
            // `corner.prev_group` ends a boundary run at `corner.vertex`; its next kept edge with
            // `corner.next_group` (when present) starts at `corner.vertex`.
            ends.push(EndCorner {
                vertex: corner.vertex,
                position,
                group: corner.prev_group,
                other_group: corner.next_group,
                kept_edge: corner.kept_edge,
                kept_edge_end,
                walk_curve,
                inward_walk_curve,
            });
        }
    }

    // Collect kept edges of each neighbour group (excluding removed/boundary/group-internal edges).
    let mut kept_edges: BTreeMap<FaceKey, Vec<KeptEdgeSegment>> = BTreeMap::new();
    for &group in &opening.groups {
        let mut seen = BTreeSet::new();
        let mut segs = Vec::new();
        let members = body
            .group_members
            .get(&group)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for &face_key in members {
            let Some(nloops) = body.neighbour_loops.get(&face_key) else {
                continue;
            };
            for l in &nloops.loops {
                for c in l {
                    if opening.boundary_edges.contains(&c.edge)
                        || body.group_internal_edges.contains(&c.edge)
                        || !seen.insert(c.edge)
                    {
                        continue;
                    }
                    let edge = part.edge_record(c.edge)?;
                    let curve = (*edge.owned_curve_local()).clone();
                    let (u0, u1) = edge.range();
                    let bounds = part.edge(c.edge)?.bounds_local()?.map(|b| b.aabb);
                    segs.push(KeptEdgeSegment {
                        edge: c.edge,
                        curve,
                        range: (u0.0, u1.0),
                        bounds,
                    });
                }
            }
        }
        kept_edges.insert(group, segs);
    }

    Ok(OpeningProblem {
        groups: opening.groups.clone(),
        surfaces,
        search_box: opening.search_box,
        tolerance,
        starts,
        ends,
        kept_edges,
        whole_loops,
    })
}

fn sample_cycle_points(
    part: &Part,
    coedges: &[super::opening::BoundaryCoedge],
) -> Result<(Vec<Point3>, Point3, Vector3), OpError> {
    let mut pts = Vec::new();
    let mut sample_point = Point3::ZERO;
    let mut sample_tangent = Vector3::X;
    let mut got_sample = false;
    for bc in coedges {
        let edge = part.edge_record(bc.edge)?;
        let curve = edge.curve_local();
        let (u0, u1) = edge.range();
        for k in 0..LOOP_SAMPLES_PER_EDGE {
            let frac = k as f64 / LOOP_SAMPLES_PER_EDGE as f64;
            let u = match bc.reversed {
                false => u0.0 + (u1.0 - u0.0) * frac,
                true => u1.0 - (u1.0 - u0.0) * frac,
            };
            pts.push(curve.point(Umm(u)));
        }
        if !got_sample {
            let mid = 0.5 * (u0.0 + u1.0);
            sample_point = curve.point(Umm(mid));
            let t = curve.tangent(Umm(mid)) * if bc.reversed { -1. } else { 1. };
            let p0 = curve.point(u0);
            let p1 = curve.point(u1);
            let extent = (p1 - p0).length().max((sample_point - p0).length());
            let zero = rounding::to_t(rounding::of(extent), (u1.0 - u0.0).abs())
                .unwrap_or(rounding::of(1.));
            let len = t.length();
            if len > zero {
                sample_tangent = t / len;
                got_sample = true;
            }
        }
    }
    Ok((pts, sample_point, sample_tangent))
}

/// Whether a whole-loop boundary cycle is a contractible inner loop that may be dropped when no
/// closed intersection curve replaces it. Outer loops and periodic-wrapping loops are never
/// dropped.
fn is_droppable_inner_loop(
    part: &Part,
    body: &BodyOpenings,
    coedges: &[super::opening::BoundaryCoedge],
) -> Result<bool, OpError> {
    let Some(first) = coedges.first() else {
        return Ok(false);
    };
    let face_key = first.face;
    // A loop spread across multiple merged members (like a split cylinder rim) is not an inner hole.
    if coedges.iter().any(|bc| bc.face != face_key) {
        return Ok(false);
    }
    let Some(nloops) = body.neighbour_loops.get(&face_key) else {
        return Ok(false);
    };
    if nloops.loops.len() <= 1 {
        // The face's only loop cannot be dropped.
        return Ok(false);
    }
    let loop_index = first.loop_index;
    if coedges.iter().any(|bc| bc.loop_index != loop_index) {
        return Ok(false);
    }
    let face = part.face(face_key)?;
    let periods = face.surface_local().geometry.periods();
    let surface = face.surface_local();
    let mut total_delta = golf_spaces::Vector2::ZERO;
    let mut signed_area2 = 0.;
    let mut max_uv_extent = 0_f64;
    let mut sample_count = 0usize;
    let mut prev_uv: Option<golf_core::geometry::UVmm> = None;
    let mut first_uv: Option<golf_core::geometry::UVmm> = None;
    for bc in coedges {
        let edge = part.edge_record(bc.edge)?;
        let curve = edge.curve_local();
        let (u0, u1) = edge.range();
        for k in 0..LOOP_SAMPLES_PER_EDGE {
            let frac = k as f64 / LOOP_SAMPLES_PER_EDGE as f64;
            let u = match bc.reversed {
                false => u0.0 + (u1.0 - u0.0) * frac,
                true => u1.0 - (u1.0 - u0.0) * frac,
            };
            let p = curve.point(Umm(u));
            let Ok(mut uv) = surface.project(&p, prev_uv) else {
                return Ok(false);
            };
            if let (Some(prev), Some(origin)) = (prev_uv, first_uv) {
                uv.0 += uv.period_offset(prev, periods);
                let step = uv.0 - prev.0;
                total_delta += step;
                let a = prev.0 - origin.0;
                let b = uv.0 - origin.0;
                max_uv_extent = max_uv_extent.max(b.abs().max_element());
                signed_area2 += a.x * b.y - b.x * a.y;
                sample_count += 1;
            } else {
                first_uv = Some(uv);
            }
            prev_uv = Some(uv);
        }
    }
    if let (Some(mut last_target), Some(prev), Some(origin)) = (first_uv, prev_uv, first_uv) {
        last_target.0 += last_target.period_offset(prev, periods);
        total_delta += last_target.0 - prev.0;
        let a = prev.0 - origin.0;
        let b = last_target.0 - origin.0;
        max_uv_extent = max_uv_extent.max(b.abs().max_element());
        signed_area2 += a.x * b.y - b.x * a.y;
        sample_count += 1;
    }
    for (axis, period) in periods.into_iter().enumerate() {
        if let Some(period) = period
            && total_delta[axis].abs() > 0.5 * period
        {
            return Ok(false);
        }
    }
    let area_bound = rounding::over(sample_count.max(1), max_uv_extent * max_uv_extent)
        .max(rounding::squared(rounding::of(1.)));
    // Contractible loop: inner hole iff its signed area opposes same_sense.
    let same_sense = face.record().same_sense();
    let is_inner = match same_sense {
        true => signed_area2 < -area_bound,
        false => signed_area2 > area_bound,
    };
    Ok(is_inner)
}

/// One directed step inside a candidate walk on `from_face`.
#[derive(Clone, Debug)]
struct WalkStep {
    from_face: FaceKey,
    other_face: FaceKey,
    start: StepEndpoint,
    end: StepEndpoint,
    start_point: Point3,
    end_point: Point3,
    mid_point: Point3,
    curve: WalkCurve,
    travel: f64,
    /// Kept edge continued from start corner (if this is the first step of the walk).
    start_kept_edge: Option<EdgeKey>,
    /// Kept edge reached at target corner (if this is the last step of the walk and it is the
    /// same curve as `end_corner.kept_edge`).
    end_kept_edge: Option<EdgeKey>,
    /// Branch details when not solely extending/joining/closing a kept edge.
    branch_info: Option<(Branch, (f64, f64), bool)>,
    /// Which end (`true` = end, `false` = start) of `start_kept_edge` changes.
    start_kept_edge_end: Option<bool>,
    /// Which end (`true` = end, `false` = start) of `end_kept_edge` changes.
    end_kept_edge_end: Option<bool>,
    /// Whether this step shortens `start_kept_edge` inward from its corner vertex.
    start_shortens: bool,
    /// Whether this step closes onto `end_kept_edge` by shortening it inward from its corner vertex.
    end_shortens: bool,
    /// Whether this step was launched directly from an unmoved corner vertex by
    /// `try_start_at_coincident_crossing`.
    from_coincident_start: bool,
}

impl WalkStep {
    /// Whether `self` and `other` follow the same curve stretch between opposite ends, allowing
    /// for different parameterisations (such as spline parameter vs arc length).
    fn agrees_with(&self, other: &Self, tolerance: f64) -> bool {
        if (self.mid_point - other.mid_point).length() <= tolerance {
            return true;
        }
        let on_curve = |step: &Self, pt: Point3| {
            let end_tol = step.curve.param_tol_at(step.travel, tolerance);
            step.curve
                .travel_to_point(pt, 0., tolerance)
                .is_some_and(|t| t <= step.travel + end_tol)
        };
        on_curve(self, other.mid_point) && on_curve(other, self.mid_point)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepEndpoint {
    Existing(VertexKey),
    New,
}

/// One complete candidate walk from a [`StartCorner`] to an [`EndCorner`] on the same group.
#[derive(Clone, Debug)]
struct CandidateWalk {
    start_index: usize,
    end_vertex: VertexKey,
    steps: Vec<WalkStep>,
}

/// Priority failure recorded while searching candidate walks (used when no candidate closes).
#[derive(Clone, Debug)]
struct SearchFailure {
    priority: u8,
    error: OpError,
}

impl SearchFailure {
    fn record(slot: &mut Option<Self>, priority: u8, reason: RemoveReason, faces: Vec<FaceKey>) {
        if slot.as_ref().is_none_or(|cur| priority > cur.priority) {
            *slot = Some(Self {
                priority,
                error: OpError::RemoveFailed { reason, faces },
            });
        }
    }
}

/// Priority order when a walk produces no valid candidates.
const PRIO_DOES_NOT_CLOSE: u8 = 1;
const PRIO_NOT_EXTENDED: u8 = 2;
const PRIO_AMBIGUOUS: u8 = 3;
const PRIO_TANGENT: u8 = 4;
const PRIO_WOULD_SHRINK: u8 = 5;

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
struct SearchStats {
    valid_closures: usize,
    cap_hit: bool,
}

pub(super) fn solve_opening(
    problem: &OpeningProblem,
    contains_point: impl Fn(FaceKey, Point3) -> bool,
) -> Result<OpeningClosure, OpError> {
    #[cfg(test)]
    {
        solve_opening_with_caps(problem, contains_point, DEFAULT_CAPS, None)
    }
    #[cfg(not(test))]
    {
        solve_opening_with_caps(problem, contains_point, DEFAULT_CAPS)
    }
}

fn solve_opening_with_caps(
    problem: &OpeningProblem,
    contains_point: impl Fn(FaceKey, Point3) -> bool,
    caps: SearchCaps,
    #[cfg(test)] mut stats: Option<&mut SearchStats>,
) -> Result<OpeningClosure, OpError> {
    let mut cache = PairCache::new(problem.search_box, problem.tolerance);
    let mut cap_hit = false;
    let mut walk_expansions = 0usize;

    // For every start corner, search for all candidate walks reaching an end corner of its group.
    let ctx = WalkSearchCtx {
        problem,
        contains_point: &contains_point,
        caps,
    };
    let mut all_candidates: Vec<Vec<CandidateWalk>> = Vec::with_capacity(problem.starts.len());
    for (start_index, start) in problem.starts.iter().enumerate() {
        let mut state = WalkSearchState {
            cache: &mut cache,
            visited: Vec::new(),
            steps: Vec::new(),
            candidates: Vec::new(),
            failure: None,
            expansions: &mut walk_expansions,
            cap_hit: &mut cap_hit,
        };

        match &start.walk_curve {
            KeptWalk::Ready(wc) => {
                let start_kept_edge_end = start.kept_edge_end.or(Some(wc.sign > 0.));
                walk_dfs(
                    &ctx,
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
                    &mut state,
                )?;
                if state.candidates.is_empty()
                    && !*state.cap_hit
                    && let Some(inward) = &start.inward_walk_curve
                {
                    walk_dfs(
                        &ctx,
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
                        &mut state,
                    )?;
                }
                if state.candidates.is_empty() && !*state.cap_hit {
                    // If a third neighbour surface passes within tolerance of `start.position`, the
                    // crossing lies within tolerance of `start.vertex`, so the kept edge does not
                    // move and the walk leaves `start.vertex` directly along the branch with that
                    // neighbour.
                    try_start_at_coincident_crossing(&ctx, start_index, start, &mut state)?;
                }
            }
            KeptWalk::Failed(err) => {
                if let OpError::RemoveFailed { reason, faces } = err {
                    let prio = match reason {
                        RemoveReason::WouldShrink => PRIO_WOULD_SHRINK,
                        RemoveReason::Tangent => PRIO_TANGENT,
                        RemoveReason::Ambiguous => PRIO_AMBIGUOUS,
                        RemoveReason::NotExtended => PRIO_NOT_EXTENDED,
                        _ => PRIO_DOES_NOT_CLOSE,
                    };
                    SearchFailure::record(&mut state.failure, prio, *reason, faces.clone());
                }
                if let Some(inward) = &start.inward_walk_curve {
                    walk_dfs(
                        &ctx,
                        WalkFrame {
                            start_index,
                            group: start.group,
                            other_group: start.other_group,
                            start_endpoint: StepEndpoint::Existing(start.vertex),
                            start_point: start.position,
                            start_kept_edge: start.kept_edge,
                            start_kept_edge_end: start.kept_edge_end,
                            curve: inward.clone(),
                            is_continued_kept: true,
                            shortens_kept: true,
                            outward_periodic_limit: None,
                            from_coincident_start: false,
                        },
                        &mut state,
                    )?;
                }
                if state.candidates.is_empty() && !*state.cap_hit {
                    try_start_at_coincident_crossing(&ctx, start_index, start, &mut state)?;
                }
            }
            KeptWalk::None => {
                // Four-face corner: `group` and `other_group` share no kept edge at `start.vertex`,
                // so start directly along an intersection branch between them passing through it.
                let surf_f =
                    problem
                        .surfaces
                        .get(&start.group)
                        .ok_or_else(|| OpError::RemoveFailed {
                            reason: RemoveReason::NotExtended,
                            faces: vec![start.group],
                        })?;
                let surf_g = problem.surfaces.get(&start.other_group).ok_or_else(|| {
                    OpError::RemoveFailed {
                        reason: RemoveReason::NotExtended,
                        faces: vec![start.other_group],
                    }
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
                        vec![start.group, start.other_group],
                    );
                } else {
                    let hit = match state
                        .cache
                        .get(start.group, start.other_group, surf_f, surf_g)
                    {
                        Ok(hit) => Some(hit.clone()),
                        Err(OpError::RemoveFailed { reason, faces }) => {
                            SearchFailure::record(
                                &mut state.failure,
                                PRIO_NOT_EXTENDED,
                                reason,
                                faces,
                            );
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
                                    vec![start.group, start.other_group],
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
                                        start.group,
                                        surf_f,
                                        start.position,
                                        &wc,
                                        t_out,
                                        pair_tol,
                                    )
                                {
                                    continue;
                                }
                                let visited_state = (start.other_group, branch_idx, sign > 0.);
                                state.visited.push(visited_state);
                                walk_dfs(
                                    &ctx,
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
                                    &mut state,
                                )?;
                                state.visited.pop();
                            }
                        }
                    }
                }
            }
        }

        let WalkSearchState {
            candidates,
            failure,
            ..
        } = state;
        if cap_hit {
            #[cfg(test)]
            if let Some(s) = stats.as_deref_mut() {
                *s = SearchStats {
                    valid_closures: 0,
                    cap_hit: true,
                };
            }
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces: problem.groups.iter().copied().collect(),
            });
        }
        if candidates.is_empty() {
            return Err(match failure {
                Some(f) => f.error,
                None => OpError::RemoveFailed {
                    reason: RemoveReason::DoesNotClose,
                    faces: vec![start.group],
                },
            });
        }
        all_candidates.push(candidates);
    }

    // Find all combinations of candidate walks across start corners that form a bijection on end
    // corners and agree on every shared edge.
    let whole_loop_groups: BTreeSet<FaceKey> =
        problem.whole_loops.iter().map(|wl| wl.group).collect();
    let mut valid_closures: Vec<OpeningClosure> = Vec::new();
    let mut combo_count = 0usize;
    let mut combo_failure: Option<SearchFailure> = None;

    if problem.starts.is_empty() {
        let closure = assemble_closure(problem, &mut cache, &[], &whole_loop_groups)?;
        valid_closures.push(closure);
    } else {
        let mut chosen: Vec<usize> = Vec::with_capacity(all_candidates.len());
        let mut used_ends: BTreeSet<(FaceKey, VertexKey)> = BTreeSet::new();
        combine_walks(
            problem,
            &all_candidates,
            &whole_loop_groups,
            &mut cache,
            caps,
            &mut chosen,
            &mut used_ends,
            &mut combo_count,
            &mut valid_closures,
            &mut combo_failure,
            &mut cap_hit,
        )?;
    }

    #[cfg(test)]
    if let Some(s) = stats {
        *s = SearchStats {
            valid_closures: valid_closures.len(),
            cap_hit,
        };
    }
    if cap_hit {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::Ambiguous,
            faces: problem.groups.iter().copied().collect(),
        });
    }

    match valid_closures.len() {
        0 => Err(match combo_failure {
            Some(f) => f.error,
            None => OpError::RemoveFailed {
                reason: RemoveReason::DoesNotClose,
                faces: problem.groups.iter().copied().collect(),
            },
        }),
        1 => Ok(valid_closures.remove(0)),
        _ => Err(OpError::RemoveFailed {
            reason: RemoveReason::Ambiguous,
            faces: problem.groups.iter().copied().collect(),
        }),
    }
}

/// Immutable inputs shared across one start corner's walk search.
struct WalkSearchCtx<'a, F> {
    problem: &'a OpeningProblem,
    contains_point: &'a F,
    caps: SearchCaps,
}

/// Mutable search state carried across `walk_dfs` and its helper routines.
struct WalkSearchState<'a> {
    cache: &'a mut PairCache,
    visited: Vec<(FaceKey, usize, bool)>,
    steps: Vec<WalkStep>,
    candidates: Vec<CandidateWalk>,
    failure: Option<SearchFailure>,
    expansions: &'a mut usize,
    cap_hit: &'a mut bool,
}

/// Crossing details passed to `try_close_on_shortened_end`.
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
        if *state.cap_hit {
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
                        start.group,
                        surf_f,
                        start.position,
                        &wc,
                        t_out,
                        h_tol,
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

struct WalkFrame {
    start_index: usize,
    group: FaceKey,
    other_group: FaceKey,
    start_endpoint: StepEndpoint,
    start_point: Point3,
    start_kept_edge: Option<EdgeKey>,
    start_kept_edge_end: Option<bool>,
    curve: WalkCurve,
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
    if *state.cap_hit {
        return Ok(());
    }
    *state.expansions += 1;
    if state.steps.len() >= caps.max_walk_steps
        || state.candidates.len() >= caps.max_candidate_walks
        || *state.expansions > caps.max_walk_expansions
    {
        *state.cap_hit = true;
        SearchFailure::record(
            &mut state.failure,
            PRIO_AMBIGUOUS,
            RemoveReason::Ambiguous,
            vec![frame.group],
        );
        return Ok(());
    }

    let surf_f = problem
        .surfaces
        .get(&frame.group)
        .ok_or_else(|| OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: vec![frame.group],
        })?;
    let surf_g = problem
        .surfaces
        .get(&frame.other_group)
        .ok_or_else(|| OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: vec![frame.other_group],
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
                                vec![frame.group],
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
                vec![frame.group, frame.other_group],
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
                vec![frame.group],
            );
        } else {
            SearchFailure::record(
                &mut state.failure,
                PRIO_DOES_NOT_CLOSE,
                RemoveReason::DoesNotClose,
                vec![frame.group],
            );
        }
        return Ok(());
    }

    // Try events in order of increasing travel distance. Check ties only between the event being
    // taken and the next one; stop at a tie or a stretch so earlier valid events are still tried.
    for (idx, &ev) in events.iter().enumerate() {
        if *state.cap_hit {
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
                ) => vec![frame.group, h1, h2],
                _ => vec![frame.group, frame.other_group],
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
                vec![frame.group, h],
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
                vec![frame.group, frame.other_group],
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
                if crosses_kept_edge(
                    problem,
                    frame.group,
                    &frame.curve,
                    travel,
                    frame.start_kept_edge,
                    end.kept_edge,
                    frame.start_point,
                    end.position,
                    tol,
                ) {
                    SearchFailure::record(
                        &mut state.failure,
                        PRIO_WOULD_SHRINK,
                        RemoveReason::WouldShrink,
                        vec![frame.group],
                    );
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

                state.steps.push(WalkStep {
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
                });
                if state.candidates.len() >= caps.max_candidate_walks {
                    *state.cap_hit = true;
                    state.steps.pop();
                    return Ok(());
                }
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
                            vec![frame.group],
                        );
                        continue;
                    }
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
                        if crosses_kept_edge(
                            problem,
                            frame.group,
                            &frame.curve,
                            travel,
                            frame.start_kept_edge,
                            None,
                            frame.start_point,
                            refined,
                            h_tol,
                        ) || crosses_kept_edge(
                            problem,
                            frame.group,
                            &to_end,
                            dist,
                            None,
                            Some(ek),
                            refined,
                            end.position,
                            h_tol,
                        ) {
                            SearchFailure::record(
                                &mut state.failure,
                                PRIO_WOULD_SHRINK,
                                RemoveReason::WouldShrink,
                                vec![frame.group],
                            );
                            continued_kept_smooth = true;
                            continue;
                        }
                        if state.candidates.len() >= caps.max_candidate_walks {
                            *state.cap_hit = true;
                            return Ok(());
                        }
                        let branch_info = frame
                            .curve
                            .branch_range_for_travel(travel, frame.start_point, refined)
                            .map(|(b, r, fwd)| (b.clone(), r, fwd));
                        state.steps.push(WalkStep {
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
                        });
                        state.steps.push(WalkStep {
                            from_face: frame.group,
                            other_face: h,
                            start: StepEndpoint::New,
                            end: StepEndpoint::Existing(end.vertex),
                            start_point: refined,
                            end_point: end.position,
                            mid_point: end_mid,
                            curve: to_end,
                            travel: dist,
                            start_kept_edge: None,
                            end_kept_edge: Some(ek),
                            branch_info: None,
                            start_kept_edge_end: None,
                            end_kept_edge_end: end.kept_edge_end.or(Some(end_curve.sign > 0.)),
                            start_shortens: false,
                            end_shortens: false,
                            from_coincident_start: false,
                        });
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
                    if *state.cap_hit {
                        return Ok(());
                    }
                    if !continued_kept_smooth {
                        SearchFailure::record(
                            &mut state.failure,
                            PRIO_TANGENT,
                            RemoveReason::Tangent,
                            vec![frame.group, h],
                        );
                    }
                    continue;
                }

                // If `refined` lands strictly inside a kept edge shared between `frame.group` and
                // `h` at an end corner, offer a closing shortening step onto that edge.
                let _ = try_close_on_shortened_end(ctx, &frame, &crossing, state);
                if *state.cap_hit {
                    return Ok(());
                }

                if crosses_kept_edge(
                    problem,
                    frame.group,
                    &frame.curve,
                    travel,
                    frame.start_kept_edge,
                    None,
                    frame.start_point,
                    refined,
                    h_tol,
                ) {
                    SearchFailure::record(
                        &mut state.failure,
                        PRIO_WOULD_SHRINK,
                        RemoveReason::WouldShrink,
                        vec![frame.group],
                    );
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

                state.steps.push(WalkStep {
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
                });

                let incoming_tangent = frame.curve.tangent_at_travel(travel);
                for (branch_idx, branch) in hit.branches.iter().enumerate() {
                    if let Branch::Points { stopped, .. } = branch
                        && stopped.iter().any(Stop::short)
                    {
                        SearchFailure::record(
                            &mut state.failure,
                            PRIO_NOT_EXTENDED,
                            RemoveReason::NotExtended,
                            vec![frame.group, h],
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
                                frame.group,
                                surf_f,
                                refined,
                                &next_curve,
                                t_out,
                                h_tol,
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
                vec![frame.group],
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
        if crosses_kept_edge(
            problem,
            frame.group,
            &frame.curve,
            hit.travel,
            frame.start_kept_edge,
            None,
            frame.start_point,
            hit.refined,
            hit.h_tol,
        ) || crosses_kept_edge(
            problem,
            frame.group,
            &to_end,
            dist,
            None,
            Some(ek),
            hit.refined,
            end.position,
            hit.h_tol,
        ) {
            SearchFailure::record(
                &mut state.failure,
                PRIO_WOULD_SHRINK,
                RemoveReason::WouldShrink,
                vec![frame.group],
            );
            matched = true;
            continue;
        }
        if state.candidates.len() >= ctx.caps.max_candidate_walks {
            *state.cap_hit = true;
            return true;
        }
        let branch_info = frame
            .curve
            .branch_range_for_travel(hit.travel, frame.start_point, hit.refined)
            .map(|(b, r, fwd)| (b.clone(), r, fwd));
        state.steps.push(WalkStep {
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
        });
        state.steps.push(WalkStep {
            from_face: frame.group,
            other_face: hit.h,
            start: StepEndpoint::New,
            end: StepEndpoint::Existing(end.vertex),
            start_point: hit.refined,
            end_point: end.position,
            mid_point: end_mid,
            curve: to_end,
            travel: dist,
            start_kept_edge: None,
            end_kept_edge: Some(ek),
            branch_info: None,
            start_kept_edge_end: None,
            end_kept_edge_end: end.kept_edge_end,
            start_shortens: false,
            end_shortens: true,
            from_coincident_start: false,
        });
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

/// Whether leaving `refined` along `t_out` on `surf_f` keeps `group`'s kept area on the inward
/// side `N_f × t_out` of a straight boundary edge on a planar face.
fn side_of_travel_ok(
    problem: &OpeningProblem,
    group: FaceKey,
    surf_f: &PreparedSurface,
    refined: Point3,
    next_curve: &WalkCurve,
    t_out: Vector3,
    tolerance: f64,
) -> bool {
    if !matches!(surf_f.surface.as_geometry(), Surface::Plane(_))
        || !next_curve
            .curve
            .as_free()
            .is_some_and(|(c, _)| matches!(c.as_ref(), golf_core::geometry::Curve::Line(_)))
    {
        return true;
    }
    let Some(kept) = problem.kept_edges.get(&group) else {
        return true;
    };
    if kept.is_empty() {
        return true;
    }
    let Ok(normal) = surf_f.surface.outward_normal_at(refined, surf_f.same_sense) else {
        return true;
    };
    let inward = normal.cross(t_out);
    let mut any_off_line = false;
    let mut any_inward = false;
    for seg in kept {
        let p0 = seg.curve.point(Umm(seg.range.0));
        let p1 = seg.curve.point(Umm(seg.range.1));
        let pm = seg.curve.point(Umm(0.5 * (seg.range.0 + seg.range.1)));
        for p in [p0, pm, p1] {
            let d = (p - refined).dot(inward);
            if d > tolerance {
                any_off_line = true;
                any_inward = true;
            } else if d < -tolerance {
                any_off_line = true;
            }
        }
    }
    // If all kept edges of `group` are collinear with `next_curve` (e.g. a pocket wall whose only
    // kept edge lies along its top rim), `inward` cannot distinguish the two signs here.
    !any_off_line || any_inward
}

/// Checks whether walking backwards from the start corner reaches a target corner or a crossing
/// with another neighbour surface inside `frame.group`'s present area (`WouldShrink`).
fn backwards_meets_inside(
    problem: &OpeningProblem,
    frame: &WalkFrame,
    contains_point: &impl Fn(FaceKey, Point3) -> bool,
    tolerance: f64,
) -> bool {
    let back = frame.curve.reversed();
    let min_travel = back.param_tol_at(0., tolerance);
    for end in &problem.ends {
        if end.group == frame.group
            && back
                .travel_to_point(end.position, min_travel, tolerance)
                .is_some()
            && contains_point(frame.group, end.position)
        {
            return true;
        }
    }
    for &h in &problem.groups {
        if h == frame.group || h == frame.other_group {
            continue;
        }
        let Some(surf_h) = problem.surfaces.get(&h) else {
            continue;
        };
        let h_tol = tolerance.max(surf_h.tolerance);
        for m in back.meetings_with_surface(&surf_h.surface, min_travel, h_tol) {
            if let TravelMeeting::Point { point, .. } = m
                && contains_point(frame.group, point)
            {
                return true;
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn crosses_kept_edge(
    problem: &OpeningProblem,
    group: FaceKey,
    walk_curve: &WalkCurve,
    travel: f64,
    ignore_start: Option<EdgeKey>,
    ignore_end: Option<EdgeKey>,
    start_point: Point3,
    end_point: Point3,
    tolerance: f64,
) -> bool {
    let Some(kept) = problem.kept_edges.get(&group) else {
        return false;
    };
    let (u0, u1) = walk_curve.curve_range_for_travel(travel);
    let step_ranges: Vec<(f64, f64)> = match walk_curve.period {
        Some(p) if u1 > p => vec![(u0, p), (0., u1 - p)],
        Some(p) if u0 < 0. => vec![(u0 + p, p), (0., u1)],
        _ => vec![(u0, u1)],
    };
    let line_box = walk_curve
        .curve
        .as_free()
        .is_some_and(|(c, _)| matches!(c.as_ref(), golf_core::geometry::Curve::Line(_)))
        .then(|| {
            Aabb {
                min: Point3::new(
                    start_point.x.min(end_point.x),
                    start_point.y.min(end_point.y),
                    start_point.z.min(end_point.z),
                ),
                max: Point3::new(
                    start_point.x.max(end_point.x),
                    start_point.y.max(end_point.y),
                    start_point.z.max(end_point.z),
                ),
            }
            .grown(tolerance)
        });
    let curve_ref = walk_curve.curve.borrowed();
    for seg in kept {
        if ignore_start == Some(seg.edge) || ignore_end == Some(seg.edge) {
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
            let meets = intersections(&curve_ref, (r0, r1), &seg_ref, seg.range, tolerance);
            for meet in meets {
                let point = match meet {
                    Meet::Point { point, .. } => point,
                    Meet::Overlap { a, .. } => walk_curve.curve.point(Umm(0.5 * (a.0 + a.1))),
                };
                if (point - start_point).length() <= tolerance
                    || (point - end_point).length() <= tolerance
                {
                    continue;
                }
                return true;
            }
        }
    }
    false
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

fn surfaces_tangent_at(
    sa: &Placed<Surface>,
    sense_a: bool,
    sb: &Placed<Surface>,
    sense_b: bool,
    point: Point3,
) -> bool {
    let Ok(na) = sa.outward_normal_at(point, sense_a) else {
        return false;
    };
    let Ok(nb) = sb.outward_normal_at(point, sense_b) else {
        return false;
    };
    na.cross(nb).length() <= real::sin(TANGENT_ANGLE)
}

fn point_in_box(bounds: &Aabb<Vector3>, p: Point3, margin: f64) -> bool {
    p.x >= bounds.min.x - margin
        && p.x <= bounds.max.x + margin
        && p.y >= bounds.min.y - margin
        && p.y <= bounds.max.y + margin
        && p.z >= bounds.min.z - margin
        && p.z <= bounds.max.z + margin
}

#[allow(clippy::too_many_arguments)]
fn combine_walks(
    problem: &OpeningProblem,
    all_candidates: &[Vec<CandidateWalk>],
    whole_loop_groups: &BTreeSet<FaceKey>,
    cache: &mut PairCache,
    caps: SearchCaps,
    chosen: &mut Vec<usize>,
    used_ends: &mut BTreeSet<(FaceKey, VertexKey)>,
    combo_count: &mut usize,
    valid: &mut Vec<OpeningClosure>,
    combo_failure: &mut Option<SearchFailure>,
    cap_hit: &mut bool,
) -> Result<(), OpError> {
    if valid.len() > 1 || *cap_hit {
        return Ok(());
    }
    let depth = chosen.len();
    if depth == all_candidates.len() {
        *combo_count += 1;
        if *combo_count > caps.max_combinations {
            *cap_hit = true;
            SearchFailure::record(
                combo_failure,
                PRIO_AMBIGUOUS,
                RemoveReason::Ambiguous,
                problem.groups.iter().copied().collect(),
            );
            return Ok(());
        }
        if used_ends.len() != problem.ends.len() {
            return Ok(());
        }
        let walks: Vec<&CandidateWalk> = chosen
            .iter()
            .enumerate()
            .map(|(i, &c)| &all_candidates[i][c])
            .collect();
        match assemble_closure(problem, cache, &walks, whole_loop_groups) {
            Ok(closure) => valid.push(closure),
            Err(OpError::RemoveFailed { reason, faces }) => {
                let prio = match reason {
                    RemoveReason::WouldShrink => PRIO_WOULD_SHRINK,
                    RemoveReason::Tangent => PRIO_TANGENT,
                    RemoveReason::Ambiguous => PRIO_AMBIGUOUS,
                    RemoveReason::NotExtended => PRIO_NOT_EXTENDED,
                    _ => PRIO_DOES_NOT_CLOSE,
                };
                SearchFailure::record(combo_failure, prio, reason, faces);
            }
            Err(e) => return Err(e),
        }
        return Ok(());
    }

    for cand_idx in 0..all_candidates[depth].len() {
        let cand = &all_candidates[depth][cand_idx];
        let key = (problem.starts[cand.start_index].group, cand.end_vertex);
        if !used_ends.insert(key) {
            continue;
        }
        chosen.push(cand_idx);
        combine_walks(
            problem,
            all_candidates,
            whole_loop_groups,
            cache,
            caps,
            chosen,
            used_ends,
            combo_count,
            valid,
            combo_failure,
            cap_hit,
        )?;
        chosen.pop();
        used_ends.remove(&key);
        if valid.len() > 1 || *cap_hit {
            return Ok(());
        }
    }
    Ok(())
}

/// Checks edge agreement across `walks`, clusters new vertices, builds `PlannedEdge`s, and
/// resolves every whole-loop cycle.
fn assemble_closure(
    problem: &OpeningProblem,
    cache: &mut PairCache,
    walks: &[&CandidateWalk],
    whole_loop_groups: &BTreeSet<FaceKey>,
) -> Result<OpeningClosure, OpError> {
    let tol = problem.tolerance;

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
            let step_tol = tol
                .max(
                    problem
                        .surfaces
                        .get(&step.from_face)
                        .map_or(0., |s| s.tolerance),
                )
                .max(
                    problem
                        .surfaces
                        .get(&step.other_face)
                        .map_or(0., |s| s.tolerance),
                );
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
        let step_tol = tol
            .max(
                problem
                    .surfaces
                    .get(&a.step.from_face)
                    .map_or(0., |s| s.tolerance),
            )
            .max(
                problem
                    .surfaces
                    .get(&a.step.other_face)
                    .map_or(0., |s| s.tolerance),
            );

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
                faces: vec![a.step.from_face, a.step.other_face],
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
                faces: vec![a.step.from_face, a.step.other_face],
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
                        faces: vec![wl_a.group, wl_b.group],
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
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Plane;
    use golf_core::geometry::isometry_from_axes;
    use golf_spaces::Rigid;

    use super::*;

    const TOL: f64 = 1e-6;
    const POS_ROUNDING: f64 = 1e-11;

    fn plane_surface(origin: Point3, normal: Vector3, x_axis: Vector3) -> PreparedSurface {
        let iso = isometry_from_axes(origin, normal, x_axis).expect("plane frame is valid");
        PreparedSurface {
            surface: Placed::new(Surface::Plane(Plane), Rigid::new(iso).expect("rigid")),
            shift: [0., 0.],
            replaced: false,
            same_sense: true,
            tolerance: TOL,
        }
    }

    fn line_walk_curve(start: Point3, dir: Vector3, search_box: &Aabb<Vector3>) -> WalkCurve {
        let dir = dir.normalize();
        let pad = (search_box.max - search_box.min).length().max(1.);
        let p_lo = start - dir * pad;
        let p_hi = start + dir * pad;
        let (line, iso) = Line::between(&p_lo, &p_hi).expect("line is valid");
        let len = line.length();
        let placed = Placed::new(Curve::Line(line), Rigid::new(iso).expect("rigid"));
        WalkCurve {
            curve: SpaceCurve::Free(Arc::new(placed)),
            valid_range: (0., len),
            period: None,
            start_u: pad,
            sign: 1.,
            max_travel_override: None,
            source: CurveSource::Continued(KeptContinuation::Stored),
        }
    }

    fn harvest_keys() -> (Vec<FaceKey>, Vec<EdgeKey>, Vec<VertexKey>) {
        let (part, _) = crate::cuboid(10., 10., 10.).expect("cuboid builds");
        (
            part.faces().map(|(k, _)| k).collect(),
            part.edges().map(|(k, _)| k).collect(),
            part.vertices().map(|(k, _)| k).collect(),
        )
    }

    #[test]
    fn closure_hole_across_box_edge_reuses_corners_with_no_new_vertex() {
        let (f, e, v) = harvest_keys();
        let (top, front) = (f[0], f[1]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let p1 = Point3::new(7., 0., 10.);
        let p2 = Point3::new(13., 0., 10.);
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front]),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                StartCorner {
                    vertex: v[0],
                    position: p1,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p1, Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[1],
                    position: p2,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p2, -Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p2,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p1,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let closure = solve_opening(&problem, |_, _| false).expect("hole across edge closes");
        assert_eq!(closure.new_vertices.len(), 0);
        assert_eq!(closure.edges.len(), 1);
        assert!(matches!(
            closure.edges[0].kind,
            PlannedEdgeKind::JoinKept { .. }
        ));
        assert_eq!(closure.walk_chains.len(), 2);
        assert_eq!(closure.walk_chains[0].2.len(), 1);
        assert_eq!(closure.walk_chains[1].2.len(), 1);
        assert_ne!(
            closure.walk_chains[0].2[0].reversed,
            closure.walk_chains[1].2[0].reversed
        );
    }

    #[test]
    fn closure_box_corner_shares_one_new_vertex_across_three_walks() {
        let (f, e, v) = harvest_keys();
        let (top, front, left) = (f[0], f[1], f[2]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let p_tl = Point3::new(0., 4., 10.);
        let p_tf = Point3::new(4., 0., 10.);
        let p_fl = Point3::new(0., 0., 6.);
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front, left]),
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
                    inward_walk_curve: None,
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
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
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
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p_tl,
                    group: left,
                    other_group: top,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let closure = solve_opening(&problem, |_, _| false).expect("box corner closes");
        assert_eq!(closure.new_vertices.len(), 1);
        assert!((closure.new_vertices[0] - Point3::new(0., 0., 10.)).length() <= POS_ROUNDING);
        assert_eq!(closure.edges.len(), 3);
        assert!(
            closure
                .edges
                .iter()
                .all(|edge| matches!(edge.kind, PlannedEdgeKind::ExtendKept { .. }))
        );
    }

    #[test]
    fn closure_straight_fillet_finds_two_new_vertices_and_middle_edge_from_both_sides() {
        let (f, e, v) = harvest_keys();
        let (top, right, front, left) = (f[0], f[1], f[2], f[3]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let p_tl = Point3::new(0., 2., 10.);
        let p_tr = Point3::new(10., 2., 10.);
        let p_fr = Point3::new(10., 0., 8.);
        let p_fl = Point3::new(0., 0., 8.);
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            right,
            plane_surface(Point3::new(10., 0., 0.), Vector3::X, Vector3::Y),
        );
        surfaces.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, right, front, left]),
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
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[1],
                    position: p_tr,
                    group: right,
                    other_group: top,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_tr, -Vector3::Y, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[2],
                    position: p_fr,
                    group: front,
                    other_group: right,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_fr, Vector3::Z, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[3],
                    position: p_fl,
                    group: left,
                    other_group: front,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_fl, Vector3::Z, &search_box)),
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p_tr,
                    group: top,
                    other_group: right,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[2],
                    position: p_fr,
                    group: right,
                    other_group: front,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[3],
                    position: p_fl,
                    group: front,
                    other_group: left,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p_tl,
                    group: left,
                    other_group: top,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let closure = solve_opening(&problem, |_, _| false).expect("straight fillet closes");
        assert_eq!(closure.new_vertices.len(), 2);
        assert_eq!(closure.edges.len(), 5);
        let middle: Vec<&PlannedEdge> = closure
            .edges
            .iter()
            .filter(|edge| matches!(edge.kind, PlannedEdgeKind::NewBranch { .. }))
            .collect();
        assert_eq!(middle.len(), 1);
        let mid_id = middle[0].id;
        let top_mid = closure.walk_chains[0]
            .2
            .iter()
            .find(|c| c.edge_id == mid_id)
            .expect("top uses middle edge");
        let front_mid = closure.walk_chains[2]
            .2
            .iter()
            .find(|c| c.edge_id == mid_id)
            .expect("front uses middle edge");
        assert_ne!(top_mid.reversed, front_mid.reversed);
    }

    #[test]
    fn closure_fillet_ring_around_top_face_assembles_whole_outer_loop() {
        let (f, e, v) = harvest_keys();
        let (top, front, right, back, left) = (f[0], f[1], f[2], f[3], f[4]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let p_fr = Point3::new(10., 0., 8.);
        let p_rb = Point3::new(10., 10., 8.);
        let p_bl = Point3::new(0., 10., 8.);
        let p_lf = Point3::new(0., 0., 8.);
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
        surfaces.insert(
            back,
            plane_surface(Point3::new(0., 10., 0.), Vector3::Y, -Vector3::X),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front, right, back, left]),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                StartCorner {
                    vertex: v[0],
                    position: p_fr,
                    group: front,
                    other_group: right,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_fr, Vector3::Z, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[1],
                    position: p_lf,
                    group: left,
                    other_group: front,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_lf, Vector3::Z, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[2],
                    position: p_bl,
                    group: back,
                    other_group: left,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_bl, Vector3::Z, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[3],
                    position: p_rb,
                    group: right,
                    other_group: back,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_rb, Vector3::Z, &search_box)),
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p_lf,
                    group: front,
                    other_group: left,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[2],
                    position: p_bl,
                    group: left,
                    other_group: back,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[3],
                    position: p_rb,
                    group: back,
                    other_group: right,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p_fr,
                    group: right,
                    other_group: front,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            whole_loops: vec![WholeLoopSpec {
                cycle_index: 0,
                group: top,
                old_points: vec![
                    Point3::new(2., 2., 10.),
                    Point3::new(8., 2., 10.),
                    Point3::new(8., 8., 10.),
                    Point3::new(2., 8., 10.),
                ],
                droppable_inner: false,
                old_sample_point: Point3::new(5., 2., 10.),
                old_sample_tangent: Vector3::X,
            }],
        };

        let closure = solve_opening(&problem, |_, _| false).expect("fillet ring closes");
        assert_eq!(closure.new_vertices.len(), 4);
        assert_eq!(closure.edges.len(), 8);
        let Some(WholeLoopOutcome::Replace(top_loop)) = closure.whole_loops.get(&0) else {
            panic!("expected top whole loop replacement");
        };
        assert_eq!(top_loop.len(), 4);
        for w in 0..4 {
            assert_eq!(top_loop[w].end, top_loop[(w + 1) % 4].start);
        }
    }

    #[test]
    fn closure_slot_through_width_joins_both_cut_edges_of_coincident_top_group() {
        let (f, e, v) = harvest_keys();
        let (top, right, left) = (f[0], f[1], f[2]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(40., 40., 30.),
        };
        let p_r1 = Point3::new(20., 8., 10.);
        let p_r2 = Point3::new(20., 12., 10.);
        let p_l2 = Point3::new(0., 12., 10.);
        let p_l1 = Point3::new(0., 8., 10.);
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(
            right,
            plane_surface(Point3::new(20., 0., 0.), Vector3::X, Vector3::Y),
        );
        surfaces.insert(left, plane_surface(Point3::ZERO, -Vector3::X, Vector3::Y));

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, right, left]),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                StartCorner {
                    vertex: v[0],
                    position: p_r1,
                    group: top,
                    other_group: right,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_r1, Vector3::Y, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[1],
                    position: p_r2,
                    group: right,
                    other_group: top,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_r2, -Vector3::Y, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[2],
                    position: p_l2,
                    group: top,
                    other_group: left,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_l2, -Vector3::Y, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[3],
                    position: p_l1,
                    group: left,
                    other_group: top,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p_l1, Vector3::Y, &search_box)),
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p_r2,
                    group: top,
                    other_group: right,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p_r1,
                    group: right,
                    other_group: top,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[3],
                    position: p_l1,
                    group: top,
                    other_group: left,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[2],
                    position: p_l2,
                    group: left,
                    other_group: top,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let closure = solve_opening(&problem, |_, _| false).expect("through-width slot closes");
        assert_eq!(closure.new_vertices.len(), 0);
        assert_eq!(closure.edges.len(), 2);
        assert!(
            closure
                .edges
                .iter()
                .all(|edge| matches!(edge.kind, PlannedEdgeKind::JoinKept { .. }))
        );
    }

    #[test]
    fn closure_cap_hit_refuses_even_after_early_valid_closure() {
        // Two nested gaps along `y = 0, z = 10`: outer `(p1 = 0 -> p2 = 10)` and inner
        // `(p3 = 4 -> p4 = 6)`. Both starts on `top` see two targets (`p4` and `p2`), while on
        // `front` the start at `p4` has a short valid range reaching only `p3` (so only one
        // bijection agrees with `front`). Under `DEFAULT_CAPS` the unique closure succeeds; with
        // `max_combinations = 1` the early valid closure is found and then the second combination
        // hits the cap, which must refuse as Ambiguous rather than returning the early closure.
        let (f, e, v) = harvest_keys();
        let (top, front) = (f[0], f[1]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let p1 = Point3::new(0., 0., 10.);
        let p3 = Point3::new(4., 0., 10.);
        let p4 = Point3::new(6., 0., 10.);
        let p2 = Point3::new(10., 0., 10.);
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));

        let short_p4_curve = {
            let p_lo = p4 - Vector3::X * 3.;
            let p_hi = p4 + Vector3::X * 1.;
            let (line, iso) = Line::between(&p_lo, &p_hi).expect("short line");
            let len = line.length();
            let placed = Placed::new(Curve::Line(line), Rigid::new(iso).expect("rigid"));
            WalkCurve {
                curve: SpaceCurve::Free(Arc::new(placed)),
                valid_range: (0., len),
                period: None,
                start_u: 3.,
                sign: -1.,
                max_travel_override: None,
                source: CurveSource::Continued(KeptContinuation::Stored),
            }
        };

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front]),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                // Put `p3` before `p1` so travel sorting picks `p3 -> p4` first, forcing the
                // valid bijection `{p3->p4, p1->p2, p4->p3, p2->p1}` to assemble on combination 1
                // before combination 2 trips `max_combinations = 1`.
                StartCorner {
                    vertex: v[2],
                    position: p3,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p3, Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[0],
                    position: p1,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p1, Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[3],
                    position: p4,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(short_p4_curve),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[1],
                    position: p2,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p2, -Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p2,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[3],
                    position: p4,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[3]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[2],
                    position: p3,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[2]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p1,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let ok = solve_opening(&problem, |_, _| false).expect("unique closure succeeds");
        assert_eq!(ok.edges.len(), 2);

        let tight_combo = SearchCaps {
            max_combinations: 1,
            ..DEFAULT_CAPS
        };
        let mut combo_stats = SearchStats::default();
        let err =
            solve_opening_with_caps(&problem, |_, _| false, tight_combo, Some(&mut combo_stats))
                .expect_err("combination cap hit must refuse even after an early closure");
        assert_eq!(
            combo_stats.valid_closures, 1,
            "first combination must assemble a valid closure before cap is hit"
        );
        assert!(
            combo_stats.cap_hit,
            "combination cap must be tripped on second combination"
        );
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces: vec![top, front],
            }
        );

        let tight_exp = SearchCaps {
            max_walk_expansions: 2,
            ..DEFAULT_CAPS
        };
        let mut exp_stats = SearchStats::default();
        let err = solve_opening_with_caps(&problem, |_, _| false, tight_exp, Some(&mut exp_stats))
            .expect_err("walk expansion cap hit must refuse");
        assert!(exp_stats.cap_hit, "walk expansion cap must be tripped");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces: vec![top, front],
            }
        );
    }

    #[test]
    fn closure_ignores_far_stretch_and_far_tied_crossings_beyond_target() {
        let (f, e, v) = harvest_keys();
        let (top, front, far_a, far_b) = (f[0], f[1], f[2], f[3]);
        let search_box = Aabb {
            min: Point3::new(-10., -10., -10.),
            max: Point3::new(30., 30., 30.),
        };
        let p1 = Point3::new(7., 0., 10.);
        let p2 = Point3::new(13., 0., 10.);

        // Case 1: two far planes `far_a` (x = 20) and `far_b` (x + y = 20) meet at the exact same
        // point (20, 0, 10) on the continued line strictly beyond target p2 = (13, 0, 10).
        let mut surfaces_tie = BTreeMap::new();
        surfaces_tie.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces_tie.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));
        surfaces_tie.insert(
            far_a,
            plane_surface(Point3::new(20., 0., 0.), Vector3::X, Vector3::Y),
        );
        surfaces_tie.insert(
            far_b,
            plane_surface(
                Point3::new(20., 0., 0.),
                Vector3::new(1., 1., 0.).normalize(),
                Vector3::new(-1., 1., 0.).normalize(),
            ),
        );
        let problem_tie = OpeningProblem {
            groups: BTreeSet::from([top, front, far_a, far_b]),
            surfaces: surfaces_tie,
            search_box,
            tolerance: TOL,
            starts: vec![
                StartCorner {
                    vertex: v[0],
                    position: p1,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p1, Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v[1],
                    position: p2,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p2, -Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v[1],
                    position: p2,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e[1]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v[0],
                    position: p1,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e[0]),
                    kept_edge_end: None,
                    walk_curve: KeptWalk::None,
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            whole_loops: Vec::new(),
        };
        let closure_tie =
            solve_opening(&problem_tie, |_, _| false).expect("far tied crossings do not abort");
        assert_eq!(closure_tie.edges.len(), 1);
        assert!(matches!(
            closure_tie.edges[0].kind,
            PlannedEdgeKind::JoinKept { .. }
        ));

        // Case 2: a far bounded planar NURBS patch at z = 10 spanning x in [18, 24] lies along the
        // continued line strictly beyond target p2 = (13, 0, 10), producing a Stretch event after
        // the target.
        let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
            .expect("linear knots");
        let patch_pts = vec![
            Point3::new(18., -2., 10.),
            Point3::new(18., 2., 10.),
            Point3::new(24., -2., 10.),
            Point3::new(24., 2., 10.),
        ];
        let patch_spline =
            golf_core::nurbs::SplineSurface::new(knots.clone(), knots, patch_pts, None)
                .expect("planar patch");
        let far_patch = PreparedSurface {
            surface: Placed::new(
                Surface::Nurbs(golf_core::geometry::NurbsSurface::new(patch_spline)),
                Rigid::IDENTITY,
            ),
            shift: [0., 0.],
            replaced: false,
            same_sense: true,
            tolerance: TOL,
        };
        let mut surfaces_stretch = BTreeMap::new();
        surfaces_stretch.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces_stretch.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));
        surfaces_stretch.insert(far_a, far_patch);
        let problem_stretch = OpeningProblem {
            groups: BTreeSet::from([top, front, far_a]),
            surfaces: surfaces_stretch,
            search_box,
            tolerance: TOL,
            starts: problem_tie.starts.clone(),
            ends: problem_tie.ends.clone(),
            kept_edges: BTreeMap::new(),
            whole_loops: Vec::new(),
        };
        let closure_stretch =
            solve_opening(&problem_stretch, |_, _| false).expect("far stretch does not abort");
        assert_eq!(closure_stretch.edges.len(), 1);
        assert!(matches!(
            closure_stretch.edges[0].kind,
            PlannedEdgeKind::JoinKept { .. }
        ));

        // Case 3: a third plane `y + z = 10` contains the continued line from its start, creating
        // a stretch already in progress at travel 0 that must refuse as Ambiguous.
        let mut surfaces_start_stretch = BTreeMap::new();
        surfaces_start_stretch.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces_start_stretch.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));
        surfaces_start_stretch.insert(
            far_a,
            plane_surface(
                Point3::new(0., 0., 10.),
                Vector3::new(0., 1., 1.).normalize(),
                Vector3::X,
            ),
        );
        let problem_start_stretch = OpeningProblem {
            groups: BTreeSet::from([top, front, far_a]),
            surfaces: surfaces_start_stretch,
            search_box,
            tolerance: TOL,
            starts: problem_tie.starts,
            ends: problem_tie.ends,
            kept_edges: BTreeMap::new(),
            whole_loops: Vec::new(),
        };
        let err = solve_opening(&problem_start_stretch, |_, _| false)
            .expect_err("plane containing the walk line from its start must refuse as Ambiguous");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces: vec![top, far_a],
            }
        );
    }

    #[test]
    fn failed_kept_continuation_keeps_constraint_and_reports_not_extended() {
        // Two planes meeting along `y = 0, z = 10` across a gap from x = 3 to x = 7. Even though
        // the two planes intersect cleanly along that line, a corner whose kept-edge continuation
        // failed (`KeptWalk::Failed`) must not drop the kept-edge constraint by falling back to a
        // fresh four-face intersection search; with no inward shortening candidate, it reports its
        // recorded `NotExtended` failure.
        let (faces, edges, verts) = harvest_keys();
        let (top, front) = (faces[0], faces[1]);
        let (v1, v2) = (verts[0], verts[1]);
        let (e1, e2) = (edges[0], edges[1]);
        let p1 = Point3::new(3., 0., 10.);
        let p2 = Point3::new(7., 0., 10.);
        let search_box = Aabb {
            min: Point3::new(-5., -5., -5.),
            max: Point3::new(15., 15., 15.),
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            top,
            plane_surface(Point3::new(0., 0., 10.), Vector3::Z, Vector3::X),
        );
        surfaces.insert(front, plane_surface(Point3::ZERO, -Vector3::Y, Vector3::X));
        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front]),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                StartCorner {
                    vertex: v1,
                    position: p1,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e1),
                    kept_edge_end: Some(true),
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Failed(OpError::RemoveFailed {
                        reason: RemoveReason::NotExtended,
                        faces: vec![top, front],
                    }),
                    inward_walk_curve: None,
                },
                StartCorner {
                    vertex: v2,
                    position: p2,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e2),
                    kept_edge_end: Some(false),
                    outward_periodic_limit: None,
                    walk_curve: KeptWalk::Ready(line_walk_curve(p2, -Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
            ],
            ends: vec![
                EndCorner {
                    vertex: v2,
                    position: p2,
                    group: top,
                    other_group: front,
                    kept_edge: Some(e2),
                    kept_edge_end: Some(false),
                    walk_curve: KeptWalk::Ready(line_walk_curve(p2, -Vector3::X, &search_box)),
                    inward_walk_curve: None,
                },
                EndCorner {
                    vertex: v1,
                    position: p1,
                    group: front,
                    other_group: top,
                    kept_edge: Some(e1),
                    kept_edge_end: Some(true),
                    walk_curve: KeptWalk::Failed(OpError::RemoveFailed {
                        reason: RemoveReason::NotExtended,
                        faces: vec![top, front],
                    }),
                    inward_walk_curve: None,
                },
            ],
            kept_edges: BTreeMap::new(),
            whole_loops: Vec::new(),
        };
        let err = solve_opening(&problem, |_, _| false)
            .expect_err("failed kept continuation must not fall back to unconstrained branch walk");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: vec![top, front],
            }
        );
    }

    #[test]
    fn outward_periodic_limit_uses_stored_parameters_when_far_vertex_is_offset() {
        let (cyl, _) = crate::cylinder(10., 10.).expect("cylinder builds");
        let (mut notch, _) = crate::cuboid(12., 24., 6.).expect("notch cuboid");
        notch
            .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(0., -12., -1.)))
            .expect("notch translates");
        let (mut notched, _) = cyl.fork().expect("cyl forks");
        crate::boolean(&mut notched, &notch, crate::BooleanOp::Cut).expect("notch cuts");
        let v_edges: Vec<EdgeKey> = notched
            .edges()
            .filter(|&(ek, _)| {
                notched
                    .edge(ek)
                    .expect("edge")
                    .vertex_positions()
                    .is_ok_and(|[a, b]| {
                        a.raw().x.abs() < 0.01
                            && b.raw().x.abs() < 0.01
                            && (a.raw().y - 10.).abs() < 0.01
                            && (b.raw().y - 10.).abs() < 0.01
                            && (a.raw().z - b.raw().z).abs() > 4.
                    })
            })
            .map(|(ek, _)| ek)
            .collect();
        assert_eq!(v_edges.len(), 1);
        let (mut filleted, _) = notched.fork().expect("notched forks");
        let fil_rec = crate::fillet(&mut filleted, &v_edges, 2.).expect("fillet builds");
        let fillet_faces: Vec<FaceKey> = fil_rec
            .made
            .iter()
            .filter_map(|e| match *e {
                golf_core::part::Entity::Face(f) => Some(f),
                _ => None,
            })
            .collect();
        assert_eq!(fillet_faces.len(), 1);

        let arc_edge = filleted
            .edges()
            .find_map(|(ek, rec)| {
                rec.curve_local()
                    .as_free()
                    .is_some_and(|(c, _)| matches!(c.as_ref(), Curve::Circle(_)))
                    .then(|| {
                        let [a, b] = filleted.edge(ek).expect("e").vertex_positions().expect("p");
                        ((a.raw().z - 5.).abs() < 0.01 && (b.raw().z - 5.).abs() < 0.01)
                            .then_some(ek)
                    })
                    .flatten()
            })
            .expect("circular arc rim exists");
        let arc_rec = filleted.edge_record(arc_edge).expect("arc rec");
        let [v0, v1] = arc_rec.ends();
        let far_v = [v0, v1]
            .into_iter()
            .find(|&v| filleted.vertex(v).expect("v").point_local().y < 0.)
            .expect("far vertex at y = -10");
        let far_pt = filleted.vertex(far_v).expect("v").point_local();
        let expected_limit = {
            let period = arc_rec.curve_local().period().expect("circle is periodic");
            let (u0, u1) = arc_rec.range();
            period - (u1.0 - u0.0)
        };

        let rim_limit = |part: &Part, removed: &[FaceKey], edge: EdgeKey| -> Option<f64> {
            let body =
                super::super::opening::analyse(part, removed, golf_core::part::BASE_TOLERANCE)
                    .expect("analyse succeeds");
            let droppable = BTreeMap::new();
            let problem = build_problem(
                part,
                &body,
                &body.openings[0],
                &droppable,
                golf_core::part::BASE_TOLERANCE,
            )
            .expect("build_problem succeeds");
            problem
                .starts
                .iter()
                .find(|s| s.kept_edge == Some(edge))
                .expect("start corner for circular arc exists")
                .outward_periodic_limit
        };

        let base_limit = rim_limit(&filleted, &fillet_faces, arc_edge)
            .expect("two-vertex rim has outward periodic limit");
        assert!((base_limit - expected_limit).abs() <= POS_ROUNDING);

        // Offset `far_v` radially off the circle by 5e-5 mm (> edge tolerance 1e-7 mm) while
        // keeping it within validation's `vertex_tol + edge_tol` allowance (1e-4 + 1e-7 mm).
        let mut op = golf_core::part::Operation::new(filleted).expect("op opens");
        {
            let mut batch = op.batch().expect("batch opens");
            let vref = batch.vertex(far_v).expect("vref");
            batch
                .set_vertex_point(vref, far_pt + Vector3::new(0., -5e-5, 0.))
                .expect("set point");
            batch
                .set_vertex_tolerance(vref, 1e-4, false)
                .expect("set tolerance");
            batch.materialize().expect("materialize");
        }
        let (perturbed, changes) = op.commit().expect("commit");
        assert!(
            perturbed.validate().is_empty(),
            "perturbed part validates: {:?}",
            perturbed.validate()
        );
        let perturbed_faces: Vec<FaceKey> = fillet_faces
            .iter()
            .map(|&f| changes.face(f).expect("f").expect("f kept"))
            .collect();
        let perturbed_arc = changes.edge(arc_edge).expect("e").expect("arc kept");
        let perturbed_limit = rim_limit(&perturbed, &perturbed_faces, perturbed_arc)
            .expect("offset far vertex still yields outward periodic limit");
        assert!((perturbed_limit - base_limit).abs() <= POS_ROUNDING);
    }
}
