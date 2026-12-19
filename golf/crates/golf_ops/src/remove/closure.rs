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
use golf_core::intersect::Branch;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::RemoveReason;
use super::combine::CombinationOutput;
use super::combine::assemble_closure;
use super::combine::solve_walk_combinations;
use super::edges::KeptContinuation;
use super::edges::PairCache;
use super::edges::WalkCurve;
use super::edges::kept_edge_corner_info;
use super::opening::BodyOpenings;
use super::opening::Opening;
use super::surfaces::PreparedSurface;
use super::surfaces::search_box_from;
use super::walk::search_all_starts;
use crate::OpError;

/// Maximum angle in radians between two neighbour surfaces' normals at an intersection point
/// for them to be refused as tangent. A design value, not rounding.
pub(super) const TANGENT_ANGLE: f64 = core::f64::consts::PI / 180.;

/// Search limits across one opening. Hitting any limit refuses the opening as `SearchLimit` even
/// if a candidate closure was already found.
///
/// `max_candidate_walks` limits the total candidate walks retained per start across all of its
/// stages (appended stages deduct candidates already retained from earlier stages so append and
/// fresh replay enforce the same bound).
///
/// `max_walk_expansions` limits the committed walks that are kept across the opening. Soft-capped
/// deferral turns off once discarded expansions reach `max_walk_expansions`, and discarded
/// soft-capped or stale reopened runs are capped at `2 * max_walk_expansions` (checked before each
/// run and refusing `SearchLimit` when exceeded), bounding total walk expansions to roughly
/// `3 * max_walk_expansions` plus at most one in-flight run.
#[derive(Clone, Copy, Debug)]
pub(super) struct SearchCaps {
    pub(super) max_walk_steps: usize,
    pub(super) max_candidate_walks: usize,
    pub(super) max_walk_expansions: usize,
    pub(super) max_combinations: usize,
}

/// Default search caps for one opening. Design values, not rounding.
pub(super) const DEFAULT_CAPS: SearchCaps = SearchCaps {
    max_walk_steps: 16,
    max_candidate_walks: 32,
    max_walk_expansions: 512,
    max_combinations: 256,
};

/// Tolerance multiplier when comparing two faces' independent walks along a shared edge: each
/// walk's curve and endpoints may sit up to one tolerance from the exact intersection.
pub(super) const SHARED_EDGE_AGREEMENT_FACTOR: f64 = 2.;

/// Sample points along a closed whole-loop curve used to check tangency and box containment.
pub(super) const CLOSED_CURVE_SAMPLES: usize = 16;

/// Sample points along a boundary loop used for distance comparisons and period-wrap checks.
pub(super) const LOOP_SAMPLES_PER_EDGE: usize = 8;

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
    pub faces: Vec<FaceKey>,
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
    pub group_members: BTreeMap<FaceKey, Vec<FaceKey>>,
    pub surfaces: BTreeMap<FaceKey, PreparedSurface>,
    pub search_box: Aabb<Vector3>,
    pub tolerance: f64,
    pub starts: Vec<StartCorner>,
    pub ends: Vec<EndCorner>,
    pub kept_edges: BTreeMap<FaceKey, Vec<KeptEdgeSegment>>,
    /// Original rim edges of each neighbour group against the opening's removed faces.
    pub rim_edges: BTreeMap<FaceKey, Vec<KeptEdgeSegment>>,
    /// Per-rim-run local reach boxes for each neighbour group (grown from each contiguous rim run
    /// and the removed faces meeting it). Empty or absent falls back to `search_box`.
    pub group_reach_boxes: BTreeMap<FaceKey, Vec<Aabb<Vector3>>>,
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

    // Collect kept edges and original rim edges (against the opening's removed faces) of each
    // neighbour group, excluding group-internal edges.
    let mut kept_edges: BTreeMap<FaceKey, Vec<KeptEdgeSegment>> = BTreeMap::new();
    let mut rim_edges: BTreeMap<FaceKey, Vec<KeptEdgeSegment>> = BTreeMap::new();
    for &group in &opening.groups {
        let mut seen_kept = BTreeSet::new();
        let mut seen_rim = BTreeSet::new();
        let mut kept_segs = Vec::new();
        let mut rim_segs = Vec::new();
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
                    if body.group_internal_edges.contains(&c.edge) {
                        continue;
                    }
                    let is_rim = opening.boundary_edges.contains(&c.edge);
                    let seen = if is_rim {
                        &mut seen_rim
                    } else {
                        &mut seen_kept
                    };
                    if !seen.insert(c.edge) {
                        continue;
                    }
                    let edge = part.edge_record(c.edge)?;
                    let edge_faces = part.edge_faces(c.edge)?.iter().copied().collect();
                    let curve = (*edge.owned_curve_local()).clone();
                    let (u0, u1) = edge.range();
                    let bounds = part.edge(c.edge)?.bounds_local()?.map(|b| b.aabb);
                    let seg = KeptEdgeSegment {
                        edge: c.edge,
                        faces: edge_faces,
                        curve,
                        range: (u0.0, u1.0),
                        bounds,
                    };
                    if is_rim {
                        rim_segs.push(seg);
                    } else {
                        kept_segs.push(seg);
                    }
                }
            }
        }
        kept_edges.insert(group, kept_segs);
        rim_edges.insert(group, rim_segs);
    }

    let group_reach_boxes = build_group_reach_boxes(part, body, opening)?;

    let group_members = opening
        .groups
        .iter()
        .filter_map(|&g| {
            body.group_members
                .get(&g)
                .map(|members| (g, members.clone()))
        })
        .collect();

    Ok(OpeningProblem {
        groups: opening.groups.clone(),
        group_members,
        surfaces,
        search_box: opening.search_box,
        tolerance,
        starts,
        ends,
        kept_edges,
        rim_edges,
        group_reach_boxes,
        whole_loops,
    })
}

/// Builds per-rim-run local reach boxes for each neighbour group from the opening's boundary
/// cycles and the removed faces incident to each contiguous rim run of a neighbour face.
fn build_group_reach_boxes(
    part: &Part,
    body: &BodyOpenings,
    opening: &Opening,
) -> Result<BTreeMap<FaceKey, Vec<Aabb<Vector3>>>, OpError> {
    let mut face_bounds: BTreeMap<FaceKey, Aabb<Vector3>> = BTreeMap::new();
    let mut reach: BTreeMap<FaceKey, Vec<Aabb<Vector3>>> = BTreeMap::new();

    for cycle in &opening.cycles {
        if cycle.coedges.is_empty() {
            continue;
        }
        let mut runs: Vec<(FaceKey, FaceKey, Vec<EdgeKey>)> = Vec::new();
        for bc in &cycle.coedges {
            if let Some(last) = runs.last_mut()
                && last.0 == bc.face
                && last.1 == bc.group
            {
                last.2.push(bc.edge);
            } else {
                runs.push((bc.face, bc.group, vec![bc.edge]));
            }
        }
        if runs.len() > 1
            && runs.first().map(|r| (r.0, r.1)) == runs.last().map(|r| (r.0, r.1))
            && let Some(last) = runs.pop()
        {
            runs[0].2.extend(last.2);
        }

        for (_, group, edges) in runs {
            let mut raw: Option<Aabb<Vector3>> = None;
            let mut union_box = |b: Aabb<Vector3>| {
                raw = Some(match raw {
                    Some(acc) => acc.union(&b),
                    None => b,
                });
            };
            for edge in edges {
                if let Some(eb) = part.edge(edge)?.bounds_local()? {
                    union_box(eb.aabb);
                }
                for &f in part.edge_faces(edge)? {
                    if !body.removed.contains(&f) {
                        continue;
                    }
                    let fb = match face_bounds.get(&f) {
                        Some(&b) => b,
                        None => {
                            let b = part.face(f)?.bounds_local()?;
                            face_bounds.insert(f, b);
                            b
                        }
                    };
                    union_box(fb);
                }
            }
            if let Some(raw_box) = raw {
                reach
                    .entry(group)
                    .or_default()
                    .push(search_box_from(&raw_box));
            }
        }
    }
    Ok(reach)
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
pub(super) struct WalkStep {
    pub(super) from_face: FaceKey,
    pub(super) other_face: FaceKey,
    pub(super) start: StepEndpoint,
    pub(super) end: StepEndpoint,
    pub(super) start_point: Point3,
    pub(super) end_point: Point3,
    pub(super) mid_point: Point3,
    pub(super) curve: WalkCurve,
    pub(super) travel: f64,
    /// Kept edge continued from start corner (if this is the first step of the walk).
    pub(super) start_kept_edge: Option<EdgeKey>,
    /// Kept edge reached at target corner (if this is the last step of the walk and it is the
    /// same curve as `end_corner.kept_edge`).
    pub(super) end_kept_edge: Option<EdgeKey>,
    /// Branch details when not solely extending/joining/closing a kept edge.
    pub(super) branch_info: Option<(Branch, (f64, f64), bool)>,
    /// Which end (`true` = end, `false` = start) of `start_kept_edge` changes.
    pub(super) start_kept_edge_end: Option<bool>,
    /// Which end (`true` = end, `false` = start) of `end_kept_edge` changes.
    pub(super) end_kept_edge_end: Option<bool>,
    /// Whether this step shortens `start_kept_edge` inward from its corner vertex.
    pub(super) start_shortens: bool,
    /// Whether this step closes onto `end_kept_edge` by shortening it inward from its corner vertex.
    pub(super) end_shortens: bool,
    /// Whether this step was launched directly from an unmoved corner vertex by
    /// `try_start_at_coincident_crossing`.
    pub(super) from_coincident_start: bool,
}

impl WalkStep {
    /// Whether `self` and `other` follow the same curve stretch between opposite ends, allowing
    /// for different parameterisations (such as spline parameter vs arc length).
    pub(super) fn agrees_with(&self, other: &Self, tolerance: f64) -> bool {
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
pub(super) enum StepEndpoint {
    Existing(VertexKey),
    New,
}

/// One complete candidate walk from a [`StartCorner`] to an [`EndCorner`] on the same group.
#[derive(Clone, Debug)]
pub(super) struct CandidateWalk {
    pub(super) start_index: usize,
    pub(super) end_vertex: VertexKey,
    pub(super) steps: Vec<WalkStep>,
}

/// Priority failure recorded while searching candidate walks (used when no candidate closes).
#[derive(Clone, Debug)]
pub(super) struct SearchFailure {
    priority: u8,
    pub(super) error: OpError,
}

impl SearchFailure {
    pub(super) fn new(priority: u8, reason: RemoveReason, faces: Vec<FaceKey>) -> Self {
        Self {
            priority,
            error: OpError::RemoveFailed { reason, faces },
        }
    }

    pub(super) fn record(
        slot: &mut Option<Self>,
        priority: u8,
        reason: RemoveReason,
        faces: Vec<FaceKey>,
    ) {
        if slot.as_ref().is_none_or(|cur| priority > cur.priority) {
            *slot = Some(Self::new(priority, reason, faces));
        }
    }

    pub(super) fn replace_if_higher(&mut self, other: Self) {
        if other.priority > self.priority {
            *self = other;
        }
    }
}

/// Priority order when a walk produces no valid candidates.
pub(super) const PRIO_SUPPORT_PRUNED: u8 = 0;
pub(super) const PRIO_DOES_NOT_CLOSE: u8 = 1;
pub(super) const PRIO_NOT_EXTENDED: u8 = 2;
pub(super) const PRIO_AMBIGUOUS: u8 = 3;
pub(super) const PRIO_TANGENT: u8 = 4;
pub(super) const PRIO_WOULD_SHRINK: u8 = 5;

pub(super) fn reason_priority(reason: RemoveReason) -> u8 {
    match reason {
        RemoveReason::WouldShrink => PRIO_WOULD_SHRINK,
        RemoveReason::Tangent => PRIO_TANGENT,
        RemoveReason::Ambiguous => PRIO_AMBIGUOUS,
        RemoveReason::NotExtended => PRIO_NOT_EXTENDED,
        _ => PRIO_DOES_NOT_CLOSE,
    }
}

pub(super) fn two_point_aabb(a: Point3, b: Point3) -> Aabb<Vector3> {
    Aabb {
        min: Point3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
        max: Point3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SearchStats {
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

pub(super) fn expand_group_faces(
    problem: &OpeningProblem,
    groups: impl IntoIterator<Item = FaceKey>,
) -> Vec<FaceKey> {
    let mut out = Vec::new();
    for g in groups {
        match problem.group_members.get(&g) {
            Some(members) if !members.is_empty() => {
                for &m in members {
                    if !out.contains(&m) {
                        out.push(m);
                    }
                }
            }
            _ => {
                if !out.contains(&g) {
                    out.push(g);
                }
            }
        }
    }
    out
}

pub(super) fn hit_kept_edge_faces(
    problem: &OpeningProblem,
    hit: &KeptEdgeSegment,
    fallback: [FaceKey; 2],
) -> Vec<FaceKey> {
    if hit.faces.is_empty() {
        expand_group_faces(problem, fallback)
    } else {
        hit.faces.clone()
    }
}

pub(super) fn search_limit_err(faces: Vec<FaceKey>) -> OpError {
    OpError::RemoveFailed {
        reason: RemoveReason::SearchLimit,
        faces,
    }
}

pub(super) fn solve_opening_with_caps(
    problem: &OpeningProblem,
    contains_point: impl Fn(FaceKey, Point3) -> bool,
    caps: SearchCaps,
    #[cfg(test)] stats: Option<&mut SearchStats>,
) -> Result<OpeningClosure, OpError> {
    #[cfg(test)]
    {
        solve_opening_inner(problem, contains_point, caps, stats, None)
    }
    #[cfg(not(test))]
    {
        solve_opening_inner(problem, contains_point, caps)
    }
}

#[cfg(test)]
pub(super) fn solve_opening_with_trace(
    problem: &OpeningProblem,
    contains_point: impl Fn(FaceKey, Point3) -> bool,
    caps: SearchCaps,
    trace: &mut super::walk::WalkSearchTrace,
) -> Result<OpeningClosure, OpError> {
    solve_opening_inner(problem, contains_point, caps, None, Some(trace))
}

fn solve_opening_inner(
    problem: &OpeningProblem,
    contains_point: impl Fn(FaceKey, Point3) -> bool,
    caps: SearchCaps,
    #[cfg(test)] stats: Option<&mut SearchStats>,
    #[cfg(test)] trace: Option<&mut super::walk::WalkSearchTrace>,
) -> Result<OpeningClosure, OpError> {
    let mut cache = PairCache::new(problem.search_box, problem.tolerance);
    let whole_loop_groups: BTreeSet<FaceKey> =
        problem.whole_loops.iter().map(|wl| wl.group).collect();
    let mut all_candidates = match search_all_starts(
        problem,
        &contains_point,
        &whole_loop_groups,
        &mut cache,
        caps,
        #[cfg(test)]
        trace,
    ) {
        Ok(cands) => cands,
        Err(err) => {
            #[cfg(test)]
            if matches!(
                err,
                OpError::RemoveFailed {
                    reason: RemoveReason::SearchLimit,
                    ..
                }
            ) && let Some(s) = stats
            {
                *s = SearchStats {
                    valid_closures: 0,
                    cap_hit: true,
                };
            }
            return Err(err);
        }
    };
    // Find all combinations of candidate walks across start corners that form a bijection on end
    // corners and agree on every shared edge.
    let mut combos = if problem.starts.is_empty() {
        let closure = assemble_closure(problem, &mut cache, &[], &whole_loop_groups)?;
        CombinationOutput {
            valid_closures: vec![closure],
            valid_choices: vec![Vec::new()],
            combo_count: 0,
            combo_failure: None,
            cap_hit: false,
        }
    } else {
        solve_walk_combinations(
            problem,
            &mut all_candidates,
            &whole_loop_groups,
            &mut cache,
            caps,
        )?
    };
    let cap_hit = combos.cap_hit;
    let valid_closures = &mut combos.valid_closures;
    let valid_choices = &combos.valid_choices;
    let combo_failure = combos.combo_failure;

    #[cfg(test)]
    if let Some(s) = stats {
        *s = SearchStats {
            valid_closures: valid_closures.len(),
            cap_hit,
        };
    }
    if cap_hit {
        let multi = all_candidates
            .iter()
            .enumerate()
            .filter(|(_, cands)| cands.len() > 1)
            .map(|(i, _)| problem.starts[i].group);
        let mut faces = expand_group_faces(problem, multi);
        if faces.is_empty() {
            faces = expand_group_faces(problem, problem.groups.iter().copied());
        }
        return Err(search_limit_err(faces));
    }

    match valid_closures.len() {
        0 => Err(match combo_failure {
            Some(f) => f.error,
            None => OpError::RemoveFailed {
                reason: RemoveReason::DoesNotClose,
                faces: expand_group_faces(problem, problem.groups.iter().copied()),
            },
        }),
        1 => Ok(valid_closures.remove(0)),
        _ => {
            let differing = valid_choices[0]
                .iter()
                .zip(&valid_choices[1])
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(i, _)| problem.starts[i].group);
            let mut faces = expand_group_faces(problem, differing);
            if faces.is_empty() {
                faces = expand_group_faces(problem, problem.groups.iter().copied());
            }
            Err(OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces,
            })
        }
    }
}

pub(super) fn surfaces_tangent_at(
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

pub(super) fn point_in_box(bounds: &Aabb<Vector3>, p: Point3, margin: f64) -> bool {
    p.x >= bounds.min.x - margin
        && p.x <= bounds.max.x + margin
        && p.y >= bounds.min.y - margin
        && p.y <= bounds.max.y + margin
        && p.z >= bounds.min.z - margin
        && p.z <= bounds.max.z + margin
}

pub(super) fn step_tolerance(
    problem: &OpeningProblem,
    from_face: FaceKey,
    other_face: FaceKey,
) -> f64 {
    problem
        .tolerance
        .max(problem.surfaces.get(&from_face).map_or(0., |s| s.tolerance))
        .max(
            problem
                .surfaces
                .get(&other_face)
                .map_or(0., |s| s.tolerance),
        )
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Plane;
    use golf_core::geometry::isometry_from_axes;
    use golf_spaces::Rigid;

    use super::*;
    use crate::remove::edges::CurveSource;
    use crate::remove::edges::KeptContinuation;

    pub(in crate::remove) const TOL: f64 = 1e-6;
    const POS_ROUNDING: f64 = 1e-11;

    pub(in crate::remove) fn plane_surface(
        origin: Point3,
        normal: Vector3,
        x_axis: Vector3,
    ) -> PreparedSurface {
        let iso = isometry_from_axes(origin, normal, x_axis).expect("plane frame is valid");
        PreparedSurface {
            surface: Placed::new(Surface::Plane(Plane), Rigid::new(iso).expect("rigid")),
            shift: [0., 0.],
            replaced: false,
            same_sense: true,
            tolerance: TOL,
        }
    }

    pub(in crate::remove) fn line_walk_curve(
        start: Point3,
        dir: Vector3,
        search_box: &Aabb<Vector3>,
    ) -> WalkCurve {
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

    pub(in crate::remove) fn harvest_keys() -> (Vec<FaceKey>, Vec<EdgeKey>, Vec<VertexKey>) {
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
            group_members: BTreeMap::new(),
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
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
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
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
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
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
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
            group_members: BTreeMap::new(),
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
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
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
            group_members: BTreeMap::new(),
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
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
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

        let problem = OpeningProblem {
            groups: BTreeSet::from([top, front]),
            group_members: BTreeMap::new(),
            surfaces,
            search_box,
            tolerance: TOL,
            starts: vec![
                // Put `p3` before `p1` so travel sorting picks `p3 -> p4` first, forcing the
                // valid bijection `{p3->p4, p1->p2, p4->p3, p2->p1}` to assemble on combination 1
                // before combination 2 `{p3->p2, p1->p4, p2->p3, p4->p1}` (which also agrees on
                // every step and survives arc-consistency filtering) trips `max_combinations = 1`.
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
                    walk_curve: KeptWalk::Ready(line_walk_curve(p4, -Vector3::X, &search_box)),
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
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
            whole_loops: Vec::new(),
        };

        let mut default_stats = SearchStats::default();
        let amb = solve_opening_with_caps(
            &problem,
            |_, _| false,
            DEFAULT_CAPS,
            Some(&mut default_stats),
        )
        .expect_err("both agreeing combinations are valid closures");
        assert_eq!(default_stats.valid_closures, 2);
        assert!(!default_stats.cap_hit);
        assert_eq!(
            amb,
            OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces: vec![top, front],
            }
        );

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
                reason: RemoveReason::SearchLimit,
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
                reason: RemoveReason::SearchLimit,
                faces: vec![front, top],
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
            group_members: BTreeMap::new(),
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
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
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
            group_members: BTreeMap::new(),
            surfaces: surfaces_stretch,
            search_box,
            tolerance: TOL,
            starts: problem_tie.starts.clone(),
            ends: problem_tie.ends.clone(),
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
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
            group_members: BTreeMap::new(),
            surfaces: surfaces_start_stretch,
            search_box,
            tolerance: TOL,
            starts: problem_tie.starts,
            ends: problem_tie.ends,
            kept_edges: BTreeMap::new(),
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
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
            group_members: BTreeMap::new(),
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
            rim_edges: BTreeMap::new(),
            group_reach_boxes: BTreeMap::new(),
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

    pub(in crate::remove) fn synthetic_step(
        faces: [FaceKey; 2],
        ends: [StepEndpoint; 2],
        points: [Point3; 3],
        curve: WalkCurve,
        travel: f64,
    ) -> WalkStep {
        WalkStep {
            from_face: faces[0],
            other_face: faces[1],
            start: ends[0],
            end: ends[1],
            start_point: points[0],
            end_point: points[1],
            mid_point: points[2],
            curve,
            travel,
            start_kept_edge: None,
            end_kept_edge: None,
            branch_info: None,
            start_kept_edge_end: None,
            end_kept_edge_end: None,
            start_shortens: false,
            end_shortens: false,
            from_coincident_start: false,
        }
    }

    pub(in crate::remove) fn straight_step(
        faces: [FaceKey; 2],
        ends: [StepEndpoint; 2],
        points: [Point3; 2],
        search_box: &Aabb<Vector3>,
    ) -> WalkStep {
        let dir = (points[1] - points[0]).normalize();
        let travel = (points[1] - points[0]).length();
        let mid_point = points[0] + (points[1] - points[0]) * 0.5;
        let curve = line_walk_curve(points[0], dir, search_box);
        synthetic_step(
            faces,
            ends,
            [points[0], points[1], mid_point],
            curve,
            travel,
        )
    }

    pub(in crate::remove) fn straight_kept_step(
        faces: [FaceKey; 2],
        ends: [StepEndpoint; 2],
        points: [Point3; 2],
        kept: [Option<EdgeKey>; 2],
        search_box: &Aabb<Vector3>,
    ) -> WalkStep {
        let mut step = straight_step(faces, ends, points, search_box);
        step.start_kept_edge = kept[0];
        step.end_kept_edge = kept[1];
        step
    }

    pub(in crate::remove) fn circle_walk_curve(
        centre: Point3,
        axis: Vector3,
        x_axis: Vector3,
        radius: f64,
        start_u: f64,
        sign: f64,
    ) -> WalkCurve {
        let iso = isometry_from_axes(centre, axis, x_axis).expect("circle frame");
        let circle = golf_core::geometry::Circle::full(radius).expect("circle");
        let period = circle.period();
        let placed = Placed::new(Curve::Circle(circle), Rigid::new(iso).expect("rigid"));
        WalkCurve {
            curve: SpaceCurve::Free(Arc::new(placed)),
            valid_range: (0., period),
            period: Some(period),
            start_u,
            sign,
            max_travel_override: None,
            source: CurveSource::Continued(KeptContinuation::Stored),
        }
    }

    #[test]
    fn build_group_reach_boxes_orders_without_dropping_extension_outside_local_box() {
        use golf_sketch::Sketch;
        use golf_sketch::SketchSurface;
        use golf_sketch::regions;
        use golf_sketch::wires;
        use golf_spaces::Isometry3;
        use golf_spaces::Point2;

        // Tolerance-based bound for comparing the restored sharp corner against exact (0, 10, z).
        const CORNER_TOL: f64 = 10. * TOL;

        // Thin 1 mm plate whose top-left corner is cut by a tiny 0.5 mm bevel next to a long
        // 9.5 mm shallow bevel. Removing both bevels must extend the top wall (y = 10, x in
        // [10, 20]) to meet the left wall (x = 0) at x = 0, y = 10 — well outside both the old
        // trimmed face and the top wall's per-rim-run reach box around the 0.5 mm bevel.
        let mut sketch = Sketch::new(SketchSurface::XY);
        sketch.polygon(&[
            Point2::new(0., 0.),
            Point2::new(20., 0.),
            Point2::new(20., 10.),
            Point2::new(10., 10.),
            Point2::new(9.5, 9.5),
            Point2::new(0., 8.5),
        ]);
        let region = regions(&wires(&sketch, 1e-9).expect("wires"))
            .into_iter()
            .next()
            .expect("region");
        let (mut part, _) =
            crate::extrude(&region, &Isometry3::IDENTITY, 1.).expect("beveled plate extrudes");

        let find_face = |pred: &dyn Fn(Point3, Vector3) -> bool| -> FaceKey {
            part.faces()
                .find_map(|(fk, _)| {
                    let fq = part.face(fk).ok()?;
                    let b = fq.bounds_local().ok()?;
                    let mid = Point3::new(
                        0.5 * (b.min.x + b.max.x),
                        0.5 * (b.min.y + b.max.y),
                        0.5 * (b.min.z + b.max.z),
                    );
                    let n = fq
                        .record()
                        .surface_local()
                        .outward_normal_at(mid, fq.record().same_sense())
                        .ok()?;
                    pred(mid, n).then_some(fk)
                })
                .expect("expected face exists")
        };

        let small_bevel = find_face(&|m, n| m.x > 9.5 && m.x < 10. && m.y > 9.5 && n.z.abs() < 0.1);
        let long_bevel = find_face(&|m, n| m.x > 0.1 && m.x < 9.5 && m.y > 8.4 && n.z.abs() < 0.1);
        let top_wall = find_face(&|m, n| m.x > 10. && (m.y - 10.).abs() < 0.1 && n.y > 0.9);

        let body = super::super::opening::analyse(&part, &[small_bevel, long_bevel], TOL)
            .expect("opening analysis succeeds");
        assert_eq!(body.openings.len(), 1);
        let reach =
            build_group_reach_boxes(&part, &body, &body.openings[0]).expect("reach boxes build");
        let top_boxes = reach
            .get(&top_wall)
            .expect("top wall has a local reach box");
        let new_corner_bot = Point3::new(0., 10., 0.);
        let new_corner_top = Point3::new(0., 10., 1.);
        assert!(
            !top_boxes
                .iter()
                .any(|b| point_in_box(b, new_corner_bot, TOL)
                    || point_in_box(b, new_corner_top, TOL)),
            "genuine new corner (0, 10, z) must lie outside top wall's local reach box {top_boxes:?}"
        );

        crate::remove_faces(&mut part, &[small_bevel, long_bevel])
            .expect("removal must keep the genuine extension outside the local reach box");
        assert!(part.validate().is_empty(), "restored plate must validate");
        let has_corner = |z: f64| {
            part.vertices().any(|(vk, _)| {
                let p = part.vertex(vk).expect("vertex").point_local();
                (p - Point3::new(0., 10., z)).length() <= CORNER_TOL
            })
        };
        assert!(
            has_corner(0.),
            "missing restored sharp corner at (0, 10, 0)"
        );
        assert!(
            has_corner(1.),
            "missing restored sharp corner at (0, 10, 1)"
        );
    }
}
