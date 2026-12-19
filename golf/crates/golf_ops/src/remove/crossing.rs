/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Planned loop assembly, `FaceGeometry` construction, growth checks, and face-crossing checks.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::CurveKey;
use golf_core::geometry::DomainRef;
use golf_core::geometry::EdgeId;
use golf_core::geometry::FaceGeometry;
use golf_core::geometry::Line;
use golf_core::geometry::Location;
use golf_core::geometry::LoopKind;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Open;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::VertexId;
use golf_core::geometry::close;
use golf_core::intersect;
use golf_core::intersect::Known;
use golf_core::intersect::Meeting;
use golf_core::part::Coedge;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::RemoveReason;
use super::closure::BodyClosure;
use super::closure::PlanVertex;
use super::closure::PlannedCoedge;
use super::closure::PlannedEdgeKind;
use super::closure::WholeLoopOutcome;
use super::edges::BuiltBranchCurve;
use super::edges::KeptContinuation;
use super::edges::build_branch_curve;
use super::opening::BodyOpenings;
use super::surfaces::PreparedSurface;
use super::surfaces::is_analytic;
use crate::OpError;
use crate::curves::Uncertainty;
use crate::curves::pcurve_over;

/// Reach multiplier matching `golf_core::intersect::face_face`'s `BOUNDARY_REACH`.
const BOUNDARY_REACH: f64 = 20.;

/// Sample points per coedge checked when verifying that every neighbour only grows.
const GROWTH_SAMPLES: usize = 8;

/// Sample points per coedge checked when comparing trimmed areas of coincident faces.
const COINCIDENT_SAMPLES: usize = 8;

/// Global identifier for an edge in the planned result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PlanEdgeRef {
    Kept(EdgeKey),
    New(usize),
}

/// Geometry produced when extending, joining, or closing an existing kept edge.
#[derive(Clone, Debug)]
pub(super) struct ExtendedCurveGeometry {
    pub curve: Curve<Vector3>,
    pub isometry: Rigid<Isometry3>,
    pub range: (Umm, Umm),
    /// Whether the edge's existing stored curve record can be reused without adding a new one.
    pub reuse_stored_curve: bool,
}

/// Planned update to an existing kept edge (extended, shortened, joined, closed, or far-arc joined).
#[derive(Clone, Debug)]
pub(super) struct KeptEdgeUpdate {
    pub new_range_in_keep: (f64, f64),
    pub new_ends: [PlanVertex; 2],
    pub geometry: ExtendedCurveGeometry,
    pub space_curve: SpaceCurve,
    pub tolerance: f64,
    /// Cut-off parameter spans in `keep`'s original parameter space when this edge was shortened.
    pub shortened_spans: Vec<(f64, f64)>,
}

/// A brand-new edge created by an opening's closure.
#[derive(Clone, Debug)]
pub(super) struct NewEdgePlan {
    pub faces: [FaceKey; 2],
    pub start: PlanVertex,
    pub end: PlanVertex,
    pub built: BuiltBranchCurve,
    pub space_curve: SpaceCurve,
}

/// One coedge in a planned face loop, ready for both `crossing` checks and `edit`.
#[derive(Clone, Debug)]
pub(super) struct PlannedLoopCoedge {
    pub edge: PlanEdgeRef,
    pub reversed: bool,
    pub start: PlanVertex,
    pub end: PlanVertex,
    pub pcurve: Pcurve,
    pub range: (Umm, Umm),
}

/// Complete planned state for one surviving neighbour face.
#[derive(Clone)]
pub(super) struct PlannedFace {
    pub rep: FaceKey,
    pub members: Vec<FaceKey>,
    pub removed_members: Vec<FaceKey>,
    pub surface: PreparedSurface,
    pub loops: Vec<Vec<PlannedLoopCoedge>>,
    pub tolerance: f64,
}

/// Loop update for a face outside any opening whose edges changed (e.g. split cylinder far arcs
/// joined into one circle edge).
#[derive(Clone)]
pub(super) struct ExtraFaceUpdate {
    pub face: FaceKey,
    pub loops: Vec<Vec<PlannedLoopCoedge>>,
}

/// Everything planned and validated before any edit is submitted to the part.
pub(super) struct PlannedBody {
    pub new_vertices: Vec<(Point3, f64)>,
    pub kept_edge_updates: BTreeMap<EdgeKey, KeptEdgeUpdate>,
    pub absorbed_edges: BTreeMap<EdgeKey, (EdgeKey, bool)>,
    pub new_edges: Vec<NewEdgePlan>,
    pub planned_faces: BTreeMap<FaceKey, PlannedFace>,
    pub member_to_survivor: BTreeMap<FaceKey, FaceKey>,
    pub extra_face_updates: Vec<ExtraFaceUpdate>,
    pub removed_faces: BTreeSet<FaceKey>,
}

/// Computes the replacement curve, placement, and increasing range for putting `edge_key` onto
/// `new_range` (in `edge_key`'s original curve parameter space). Shared by `crossing` and `edit`.
pub(super) fn compute_extended_curve(
    part: &Part,
    edge_key: EdgeKey,
    new_range: (f64, f64),
) -> Result<ExtendedCurveGeometry, OpError> {
    let edge = part.edge_record(edge_key)?;
    let (u0, u1) = new_range;
    if !(u0.is_finite() && u1.is_finite() && u0 < u1) {
        return Err(OpError::Invalid("extended edge range must increase"));
    }
    let curve_ref = edge.curve_local();
    let Some((geom, iso)) = curve_ref.as_free() else {
        return Err(OpError::Unsupported(
            "extending a curve stored on a surface",
        ));
    };
    let shared = is_curve_shared(part, edge.curve_key(), edge_key);
    match geom.as_ref() {
        Curve::Line(_) => {
            let p0 = iso * Point3::new(u0, 0., 0.);
            let p1 = iso * Point3::new(u1, 0., 0.);
            let (line, line_iso) = Line::between(&p0, &p1)?;
            let len = line.length();
            Ok(ExtendedCurveGeometry {
                curve: Curve::Line(line),
                isometry: Rigid::new(line_iso)?,
                range: (Umm(0.), Umm(len)),
                reuse_stored_curve: false,
            })
        }
        Curve::Circle(c) => {
            let period = c.period();
            let width = (u1 - u0).min(period);
            let start = u0.rem_euclid(period);
            let final_range = (Umm(start), Umm(start + width));
            let reuse = !shared;
            let curve = if reuse {
                Curve::Circle(*c)
            } else {
                Curve::Circle(Circle::new(c.radius(), c.arc().signum() * period)?)
            };
            Ok(ExtendedCurveGeometry {
                curve,
                isometry: iso,
                range: final_range,
                reuse_stored_curve: reuse,
            })
        }
        Curve::Ellipse(e) => {
            let period = e.period();
            let width = (u1 - u0).min(period);
            let start = u0.rem_euclid(period);
            let final_range = (Umm(start), Umm(start + width));
            let reuse = !shared;
            let curve = if reuse {
                Curve::Ellipse(*e)
            } else {
                Curve::Ellipse(golf_core::geometry::Ellipse::new(
                    e.x_radius(),
                    e.y_radius(),
                    e.start(),
                    e.arc().signum() * period,
                )?)
            };
            Ok(ExtendedCurveGeometry {
                curve,
                isometry: iso,
                range: final_range,
                reuse_stored_curve: reuse,
            })
        }
        Curve::Nurbs(n) => {
            let spline = n.spline();
            if let Some(period) = n.period() {
                let width = (u1 - u0).min(period);
                let start = u0.rem_euclid(period);
                return Ok(ExtendedCurveGeometry {
                    curve: Curve::Nurbs(n.clone()),
                    isometry: iso,
                    range: (Umm(start), Umm(start + width)),
                    reuse_stored_curve: !shared,
                });
            }
            let (dom_lo, dom_hi) = spline.domain();
            let before = (dom_lo - u0).max(0.);
            let after = (u1 - dom_hi).max(0.);
            if before == 0. && after == 0. {
                return Ok(ExtendedCurveGeometry {
                    curve: Curve::Nurbs(n.clone()),
                    isometry: iso,
                    range: (Umm(u0), Umm(u1)),
                    reuse_stored_curve: !shared,
                });
            }
            let extended = super::surfaces::extend_spline_in_pieces(spline, before, after)?;
            let shift = dom_lo - extended.domain().0;
            let nurbs = NurbsCurve::new(extended)?;
            Ok(ExtendedCurveGeometry {
                curve: Curve::Nurbs(nurbs),
                isometry: iso,
                range: (Umm(u0 + shift), Umm(u1 + shift)),
                reuse_stored_curve: false,
            })
        }
        _ => Err(OpError::Unsupported("extending this curve kind")),
    }
}

fn is_curve_shared(part: &Part, curve_key: CurveKey, edge_key: EdgeKey) -> bool {
    part.edges()
        .any(|(ek, rec)| ek != edge_key && rec.curve_key() == curve_key)
}

/// Assembles all planned edges and face loops, then checks growth and face-face crossings on the
/// planned geometry before any edit to `part`.
pub(super) fn build_and_check(
    part: &Part,
    openings: &mut BodyOpenings,
    closure: &BodyClosure,
    tolerance: f64,
) -> Result<PlannedBody, OpError> {
    let planned = assemble_planned_body(part, openings, closure, tolerance)?;
    check_growth_and_crossings(part, openings, &planned, tolerance)?;
    Ok(planned)
}

/// Builds the planned vertices, edges, updated faces, and loops from `closure`.
fn assemble_planned_body(
    part: &Part,
    openings: &mut BodyOpenings,
    closure: &BodyClosure,
    tolerance: f64,
) -> Result<PlannedBody, OpError> {
    // 1. Collect global new vertices in deterministic order (by opening, then walk order).
    let mut new_vertices: Vec<(Point3, f64)> = Vec::new();
    let mut opening_v_offsets: Vec<usize> = Vec::with_capacity(closure.openings.len());
    for op_cl in &closure.openings {
        opening_v_offsets.push(new_vertices.len());
        for &pt in &op_cl.new_vertices {
            new_vertices.push((pt, tolerance));
        }
    }
    let map_vertex = |op_idx: usize, v: PlanVertex| -> PlanVertex {
        match v {
            PlanVertex::Existing(vk) => PlanVertex::Existing(vk),
            PlanVertex::New(local) => PlanVertex::New(opening_v_offsets[op_idx] + local),
        }
    };

    // 2. Collect all kept-edge operations (ExtendKept, ShortenKept, JoinKept, CloseKept) and
    //    brand-new branch edges across all openings.
    struct ExtendOp {
        edge: EdgeKey,
        extend_end: bool,
        target: PlanVertex,
        new_point: Point3,
        continuation: KeptContinuation,
    }
    struct ShortenOp {
        edge: EdgeKey,
        cut_end: bool,
        new_vertex: usize,
        new_point: Point3,
    }
    struct JoinOp {
        edges: [EdgeKey; 2],
        gap_vertices: [VertexKey; 2],
    }

    let mut extend_ops: Vec<ExtendOp> = Vec::new();
    let mut shorten_ops: Vec<ShortenOp> = Vec::new();
    let mut join_ops: Vec<JoinOp> = Vec::new();
    let mut close_ops: BTreeSet<EdgeKey> = BTreeSet::new();
    let mut new_edges: Vec<NewEdgePlan> = Vec::new();
    // Map (opening_idx, local_edge_id) -> global NewEdgePlan id (only for NewBranch/ClosedBranch).
    let mut local_to_global_new: BTreeMap<(usize, usize), usize> = BTreeMap::new();

    for (op_idx, op_cl) in closure.openings.iter().enumerate() {
        for pe in &op_cl.edges {
            match &pe.kind {
                PlannedEdgeKind::ExtendKept {
                    kept_edge,
                    extend_end,
                    target,
                    continuation,
                } => {
                    let gtarget = map_vertex(op_idx, *target);
                    let new_point = match gtarget {
                        PlanVertex::New(gvid) => new_vertices[gvid].0,
                        PlanVertex::Existing(vk) => part.vertex(vk)?.point_local(),
                    };
                    extend_ops.push(ExtendOp {
                        edge: *kept_edge,
                        extend_end: *extend_end,
                        target: gtarget,
                        new_point,
                        continuation: continuation.clone(),
                    });
                }
                PlannedEdgeKind::ShortenKept {
                    kept_edge,
                    cut_end,
                    new_vertex,
                } => {
                    let gvid = opening_v_offsets[op_idx] + new_vertex;
                    shorten_ops.push(ShortenOp {
                        edge: *kept_edge,
                        cut_end: *cut_end,
                        new_vertex: gvid,
                        new_point: new_vertices[gvid].0,
                    });
                }
                PlannedEdgeKind::JoinKept {
                    edges,
                    gap_vertices,
                } => {
                    join_ops.push(JoinOp {
                        edges: *edges,
                        gap_vertices: *gap_vertices,
                    });
                }
                PlannedEdgeKind::CloseKept { kept_edge } => {
                    close_ops.insert(*kept_edge);
                }
                PlannedEdgeKind::NewBranch {
                    branch,
                    range,
                    forward,
                } => {
                    let gstart = map_vertex(op_idx, pe.start);
                    let gend = map_vertex(op_idx, pe.end);
                    let sa = openings.surfaces.get(pe.faces[0]).ok_or_else(|| {
                        OpError::RemoveFailed {
                            reason: RemoveReason::NotExtended,
                            faces: vec![pe.faces[0]],
                        }
                    })?;
                    let sb = openings.surfaces.get(pe.faces[1]).ok_or_else(|| {
                        OpError::RemoveFailed {
                            reason: RemoveReason::NotExtended,
                            faces: vec![pe.faces[1]],
                        }
                    })?;
                    let ends = match *forward {
                        true => [Some(pe.start_point), Some(pe.end_point)],
                        false => [Some(pe.end_point), Some(pe.start_point)],
                    };
                    let built =
                        build_branch_curve(branch, *range, ends, pe.faces, [sa, sb], tolerance)?;
                    let space_curve = SpaceCurve::Free(Arc::new(Placed::new(
                        built.curve.clone(),
                        built.isometry,
                    )));
                    let id = new_edges.len();
                    // Note: `built` runs along increasing branch parameter (`s0 -> s1`).
                    // If `forward` is false, `pe.start -> pe.end` runs opposite to `built`.
                    let (edge_start, edge_end) = match *forward {
                        true => (gstart, gend),
                        false => (gend, gstart),
                    };
                    new_edges.push(NewEdgePlan {
                        faces: pe.faces,
                        start: edge_start,
                        end: edge_end,
                        built,
                        space_curve,
                    });
                    local_to_global_new.insert((op_idx, pe.id), id);
                }
                PlannedEdgeKind::ClosedBranch { branch, range, .. } => {
                    let gstart = map_vertex(op_idx, pe.start);
                    let sa = openings.surfaces.get(pe.faces[0]).ok_or_else(|| {
                        OpError::RemoveFailed {
                            reason: RemoveReason::NotExtended,
                            faces: vec![pe.faces[0]],
                        }
                    })?;
                    let sb = openings.surfaces.get(pe.faces[1]).ok_or_else(|| {
                        OpError::RemoveFailed {
                            reason: RemoveReason::NotExtended,
                            faces: vec![pe.faces[1]],
                        }
                    })?;
                    let built = build_branch_curve(
                        branch,
                        *range,
                        [None, None],
                        pe.faces,
                        [sa, sb],
                        tolerance,
                    )?;
                    let space_curve = SpaceCurve::Free(Arc::new(Placed::new(
                        built.curve.clone(),
                        built.isometry,
                    )));
                    // Snap the seam vertex to the fitted curve's exact u = 0 point.
                    if let PlanVertex::New(gvid) = gstart {
                        new_vertices[gvid].0 = space_curve.point(Umm(0.));
                    }
                    let id = new_edges.len();
                    new_edges.push(NewEdgePlan {
                        faces: pe.faces,
                        start: gstart,
                        end: gstart,
                        built,
                        space_curve,
                    });
                    local_to_global_new.insert((op_idx, pe.id), id);
                }
            }
        }
    }

    // Also store whether each local NewBranch had `forward == false` so coedge reversed flips match.
    let mut local_new_flipped: BTreeMap<(usize, usize), bool> = BTreeMap::new();
    for (op_idx, op_cl) in closure.openings.iter().enumerate() {
        for pe in &op_cl.edges {
            if let PlannedEdgeKind::NewBranch { forward, .. } = pe.kind {
                local_new_flipped.insert((op_idx, pe.id), !forward);
            }
        }
    }

    // 3. Resolve kept-edge update components (JoinKept + ExtendKept + ShortenKept + CloseKept).
    let mut touched_edges: BTreeSet<EdgeKey> = BTreeSet::new();
    for op in &extend_ops {
        touched_edges.insert(op.edge);
    }
    for op in &shorten_ops {
        touched_edges.insert(op.edge);
    }
    for op in &join_ops {
        touched_edges.insert(op.edges[0]);
        touched_edges.insert(op.edges[1]);
    }
    for &e in &close_ops {
        touched_edges.insert(e);
    }

    // Union-find on touched kept edges connected by JoinKept.
    let mut parent: BTreeMap<EdgeKey, EdgeKey> = touched_edges.iter().map(|&e| (e, e)).collect();
    let find = |parent: &mut BTreeMap<EdgeKey, EdgeKey>, mut x: EdgeKey| -> EdgeKey {
        while let Some(&p) = parent.get(&x) {
            if p == x {
                return x;
            }
            let gp = parent.get(&p).copied().unwrap_or(p);
            parent.insert(x, gp);
            x = gp;
        }
        x
    };
    for op in &join_ops {
        let ra = find(&mut parent, op.edges[0]);
        let rb = find(&mut parent, op.edges[1]);
        if ra < rb {
            parent.insert(rb, ra);
        } else if rb < ra {
            parent.insert(ra, rb);
        }
    }
    let mut components: BTreeMap<EdgeKey, Vec<EdgeKey>> = BTreeMap::new();
    for &e in &touched_edges {
        let root = find(&mut parent, e);
        components.entry(root).or_default().push(e);
    }

    let mut kept_edge_updates: BTreeMap<EdgeKey, KeptEdgeUpdate> = BTreeMap::new();
    let mut absorbed_edges: BTreeMap<EdgeKey, (EdgeKey, bool)> = BTreeMap::new();

    for (keep, comp) in components {
        let keep_rec = part.edge_record(keep)?;
        let (keep_u0, keep_u1) = (keep_rec.range().0.0, keep_rec.range().1.0);
        let [keep_v0, keep_v1] = keep_rec.ends();
        let keep_curve = keep_rec.curve_local();
        let period = keep_curve.period();
        let mut max_tol = keep_rec.tolerance();

        let is_closed = comp.iter().any(|e| close_ops.contains(e));
        let comp_shortens: Vec<&ShortenOp> = shorten_ops
            .iter()
            .filter(|op| comp.contains(&op.edge))
            .collect();
        if !comp_shortens.is_empty() {
            let mut faces: Vec<FaceKey> = part.edge_faces(keep)?.iter().copied().collect();
            faces.sort();
            if comp.len() > 1 || is_closed || extend_ops.iter().any(|op| comp.contains(&op.edge)) {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::WouldShrink,
                    faces,
                });
            }
            let edge_tol = tolerance.max(max_tol);
            let param_tol_at = |u: f64| {
                let speed = keep_curve.tangent(Umm(u)).length();
                rounding::to_t(edge_tol, speed)
                    .unwrap_or(rounding::of(rounding::range_size(keep_u0, keep_u1)))
            };
            let param_tol_0 = param_tol_at(keep_u0);
            let param_tol_1 = param_tol_at(keep_u1);
            let mut new_u0 = keep_u0;
            let mut new_u1 = keep_u1;
            let mut new_ends = [PlanVertex::Existing(keep_v0), PlanVertex::Existing(keep_v1)];
            let mut cut_start_done = false;
            let mut cut_end_done = false;
            let mut shortened_spans = Vec::with_capacity(comp_shortens.len());
            for op in comp_shortens {
                let Some(u_in) = project_shortened_point_onto_keep(
                    keep_curve,
                    (keep_u0, keep_u1),
                    op.new_point,
                    edge_tol,
                )?
                else {
                    return Err(OpError::RemoveFailed {
                        reason: RemoveReason::WouldShrink,
                        faces,
                    });
                };
                if op.cut_end {
                    if cut_end_done
                        || u_in >= keep_u1 - param_tol_1
                        || u_in <= keep_u0 + param_tol_0
                    {
                        return Err(OpError::RemoveFailed {
                            reason: RemoveReason::WouldShrink,
                            faces,
                        });
                    }
                    cut_end_done = true;
                    new_u1 = u_in;
                    new_ends[1] = PlanVertex::New(op.new_vertex);
                    shortened_spans.push((u_in, keep_u1));
                } else {
                    if cut_start_done
                        || u_in <= keep_u0 + param_tol_0
                        || u_in >= keep_u1 - param_tol_1
                    {
                        return Err(OpError::RemoveFailed {
                            reason: RemoveReason::WouldShrink,
                            faces,
                        });
                    }
                    cut_start_done = true;
                    new_u0 = u_in;
                    new_ends[0] = PlanVertex::New(op.new_vertex);
                    shortened_spans.push((keep_u0, u_in));
                }
            }
            let mid_param_tol = param_tol_at(0.5 * (new_u0 + new_u1));
            if new_u0 >= new_u1 - mid_param_tol
                || (period.is_none()
                    && (keep_curve.point(Umm(new_u1)) - keep_curve.point(Umm(new_u0))).length()
                        <= edge_tol)
            {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::WouldShrink,
                    faces,
                });
            }
            let final_range = (new_u0, new_u1);
            let geom = compute_extended_curve(part, keep, final_range)?;
            let space_curve =
                SpaceCurve::Free(Arc::new(Placed::new(geom.curve.clone(), geom.isometry)));
            kept_edge_updates.insert(
                keep,
                KeptEdgeUpdate {
                    new_range_in_keep: final_range,
                    new_ends,
                    geometry: geom,
                    space_curve,
                    tolerance: max_tol,
                    shortened_spans,
                },
            );
            continue;
        }

        if is_closed {
            let Some(period) = period else {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::DoesNotClose,
                    faces: part.edge_faces(keep)?.iter().copied().collect(),
                });
            };
            let new_range = (keep_u0, keep_u0 + period);
            let geom = compute_extended_curve(part, keep, new_range)?;
            let space_curve =
                SpaceCurve::Free(Arc::new(Placed::new(geom.curve.clone(), geom.isometry)));
            let absorbed: Vec<EdgeKey> = comp.into_iter().filter(|&e| e != keep).collect();
            for &ae in &absorbed {
                let ae_rec = part.edge_record(ae)?;
                max_tol = max_tol.max(ae_rec.tolerance());
                let same_dir = edge_same_direction(keep_curve, (keep_u0, keep_u1), ae_rec)?;
                absorbed_edges.insert(ae, (keep, !same_dir));
            }
            kept_edge_updates.insert(
                keep,
                KeptEdgeUpdate {
                    new_range_in_keep: new_range,
                    new_ends: [PlanVertex::Existing(keep_v0), PlanVertex::Existing(keep_v0)],
                    geometry: geom,
                    space_curve,
                    tolerance: max_tol,
                    shortened_spans: Vec::new(),
                },
            );
            continue;
        }

        // Map every edge in `comp` into `keep`'s parameter space, tracking its two ends and
        // marking bridged internal vertices from `join_ops`.
        let mut bridged: BTreeSet<(EdgeKey, VertexKey)> = BTreeSet::new();
        for op in &join_ops {
            if comp.contains(&op.edges[0]) && comp.contains(&op.edges[1]) {
                bridged.insert((op.edges[0], op.gap_vertices[0]));
                bridged.insert((op.edges[1], op.gap_vertices[1]));
            }
        }

        let mut outer_ends: Vec<(f64, PlanVertex)> = Vec::new();
        for &e in &comp {
            let rec = part.edge_record(e)?;
            max_tol = max_tol.max(rec.tolerance());
            let [ev0, ev1] = rec.ends();
            let (eu0, eu1, same_dir) = if e == keep {
                (keep_u0, keep_u1, true)
            } else {
                let p0 = part.vertex(ev0)?.point_local();
                let p1 = part.vertex(ev1)?.point_local();
                let same = edge_same_direction(keep_curve, (keep_u0, keep_u1), rec)?;
                let (u0, u1) = project_pair_onto_keep(keep_curve, (keep_u0, keep_u1), p0, p1)?;
                absorbed_edges.insert(e, (keep, !same));
                (u0, u1, same)
            };

            // Check start end (ev0) and finish end (ev1) of `e`: bridged, extended, or kept outer.
            let ends_info = [(false, ev0, eu0), (true, ev1, eu1)];
            for (is_end, v, u_orig) in ends_info {
                if bridged.contains(&(e, v)) {
                    continue;
                }
                if let Some(ext) = extend_ops
                    .iter()
                    .find(|op| op.edge == e && op.extend_end == is_end)
                {
                    let u_new = project_point_onto_keep(
                        keep_curve,
                        u_orig,
                        ext.new_point,
                        is_end == same_dir,
                        (e == keep).then_some(&ext.continuation),
                    )?;
                    outer_ends.push((u_new, ext.target));
                } else {
                    outer_ends.push((u_orig, PlanVertex::Existing(v)));
                }
            }
        }

        // A closed cycle of joins on one periodic curve leaves zero outer ends: keep one vertex
        // and span a full period.
        let (final_range, final_ends) = if outer_ends.is_empty() {
            let Some(period) = period else {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::DoesNotClose,
                    faces: part.edge_faces(keep)?.iter().copied().collect(),
                });
            };
            (
                (keep_u0, keep_u0 + period),
                [PlanVertex::Existing(keep_v0), PlanVertex::Existing(keep_v0)],
            )
        } else {
            resolve_component_range(period, (keep_u0, keep_u1), &outer_ends, part, keep)?
        };

        let bounded_nurbs = extend_ops
            .iter()
            .filter(|op| op.edge == keep)
            .find_map(|op| match &op.continuation {
                KeptContinuation::ExtendedNurbs { nurbs, shift } => Some((nurbs, *shift)),
                _ => None,
            });
        let geom = if let Some((nurbs, shift)) = bounded_nurbs
            && let Some((_, iso)) = keep_curve.as_free()
            && let (ext_lo, ext_hi) = nurbs.spline().domain()
            && let near = rounding::of(rounding::range_size(ext_lo, ext_hi))
            && final_range.0 + shift >= ext_lo - near
            && final_range.1 + shift <= ext_hi + near
        {
            let from = (final_range.0 + shift).clamp(ext_lo, ext_hi);
            let to = (final_range.1 + shift).clamp(ext_lo, ext_hi);
            let trimmed = nurbs.spline().segment(from, to)?;
            let trimmed_nurbs = NurbsCurve::new(trimmed)?;
            let span = trimmed_nurbs.span();
            ExtendedCurveGeometry {
                curve: Curve::Nurbs(trimmed_nurbs),
                isometry: iso,
                range: (Umm(0.), Umm(span)),
                reuse_stored_curve: false,
            }
        } else {
            compute_extended_curve(part, keep, final_range)?
        };
        let space_curve =
            SpaceCurve::Free(Arc::new(Placed::new(geom.curve.clone(), geom.isometry)));
        kept_edge_updates.insert(
            keep,
            KeptEdgeUpdate {
                new_range_in_keep: final_range,
                new_ends: final_ends,
                geometry: geom,
                space_curve,
                tolerance: max_tol,
                shortened_spans: Vec::new(),
            },
        );
    }

    // 4. Assemble planned loops for every neighbour group representative face.
    let all_boundary_edges: BTreeSet<EdgeKey> = openings
        .openings
        .iter()
        .flat_map(|op| op.boundary_edges.iter().copied())
        .collect();

    // Collect brand-new planned coedges contributed to each group from all openings.
    let mut group_new_coedges: BTreeMap<FaceKey, Vec<PlannedCoedge>> = BTreeMap::new();
    let mut whole_loop_edge_evidence: BTreeMap<(FaceKey, usize), BTreeSet<FaceKey>> =
        BTreeMap::new();
    for (op_idx, (op, op_cl)) in openings.openings.iter().zip(&closure.openings).enumerate() {
        // From corner walks:
        for (start_idx, _, chain) in &op_cl.walk_chains {
            // Find which group owns this walk by scanning the opening's corners.
            let owner_group = find_start_corner_group(op, *start_idx);
            let Some(group) = owner_group else {
                continue;
            };
            for &pc in chain {
                if let Some(&gid) = local_to_global_new.get(&(op_idx, pc.edge_id)) {
                    let flip = local_new_flipped
                        .get(&(op_idx, pc.edge_id))
                        .copied()
                        .unwrap_or(false);
                    group_new_coedges
                        .entry(group)
                        .or_default()
                        .push(PlannedCoedge {
                            edge_id: gid,
                            reversed: pc.reversed ^ flip,
                            start: map_vertex(op_idx, pc.start),
                            end: map_vertex(op_idx, pc.end),
                        });
                }
            }
        }
        // From whole-loop replacements:
        for (&cycle_idx, outcome) in &op_cl.whole_loops {
            let WholeLoopOutcome::Replace(chain) = outcome else {
                continue;
            };
            let Some(cycle) = op.cycles.get(cycle_idx) else {
                continue;
            };
            let Some(group) = cycle.coedges.first().map(|bc| bc.group) else {
                continue;
            };
            let cycle_faces: BTreeSet<FaceKey> = cycle.coedges.iter().map(|bc| bc.face).collect();
            for &pc in chain {
                if let Some(&gid) = local_to_global_new.get(&(op_idx, pc.edge_id)) {
                    let flip = local_new_flipped
                        .get(&(op_idx, pc.edge_id))
                        .copied()
                        .unwrap_or(false);
                    whole_loop_edge_evidence
                        .entry((group, gid))
                        .or_default()
                        .extend(cycle_faces.iter().copied());
                    group_new_coedges
                        .entry(group)
                        .or_default()
                        .push(PlannedCoedge {
                            edge_id: gid,
                            reversed: pc.reversed ^ flip,
                            start: map_vertex(op_idx, pc.start),
                            end: map_vertex(op_idx, pc.end),
                        });
                }
            }
        }
    }

    // Track split-cylinder far-arc joins so we update both the merged cylinder and the far face.
    let mut extra_face_updates: Vec<ExtraFaceUpdate> = Vec::new();
    let mut far_arc_joins_done: BTreeSet<EdgeKey> = BTreeSet::new();

    // Pre-detect far-arc joins for coincident groups that have `group_internal_edges` (split
    // cylinders whose two split lines meet two circle arcs on the far loop).
    detect_far_arc_joins(
        part,
        openings,
        &all_boundary_edges,
        &mut kept_edge_updates,
        &mut absorbed_edges,
        &mut far_arc_joins_done,
        tolerance,
    )?;

    // Build planned faces for each neighbour group, partitioning coincident members that stay in
    // separate connected regions before scheduling any deletions.
    let mut planned_faces: BTreeMap<FaceKey, PlannedFace> = BTreeMap::new();
    let mut member_to_survivor: BTreeMap<FaceKey, FaceKey> = BTreeMap::new();
    let mut removed_faces = openings.removed.clone();

    let groups_snapshot: Vec<(FaceKey, Vec<FaceKey>)> = openings
        .group_members
        .iter()
        .map(|(&rep, members)| (rep, members.clone()))
        .collect();

    for (rep, members) in groups_snapshot {
        let rep_surf =
            openings
                .surfaces
                .get(rep)
                .cloned()
                .ok_or_else(|| OpError::RemoveFailed {
                    reason: RemoveReason::NotExtended,
                    faces: vec![rep],
                })?;

        // Gather all surviving kept coedges across all members of this group, keeping each
        // contributing member's original coedge so partitioned survivors keep their own pcurves.
        let mut directed: Vec<PlannedLoopCoedge> = Vec::new();
        let mut seen_kept: BTreeSet<(EdgeKey, bool)> = BTreeSet::new();
        let mut kept_coedge_sources: BTreeMap<(EdgeKey, bool), Vec<(FaceKey, Coedge)>> =
            BTreeMap::new();

        for &member in &members {
            let Some(nloops) = openings.neighbour_loops.get(&member) else {
                continue;
            };
            for l in &nloops.loops {
                for c in l {
                    if all_boundary_edges.contains(&c.edge)
                        || openings.group_internal_edges.contains(&c.edge)
                    {
                        continue;
                    }
                    let (final_edge, final_rev) = match absorbed_edges.get(&c.edge) {
                        Some(&(keep, flip)) => (keep, c.reversed ^ flip),
                        None => (c.edge, c.reversed),
                    };
                    kept_coedge_sources
                        .entry((final_edge, final_rev))
                        .or_default()
                        .push((member, c.clone()));
                    // Deduplicate when two absorbed/kept edges mapped to the same joined edge.
                    if !seen_kept.insert((final_edge, final_rev)) {
                        continue;
                    }

                    let (ends, range, pcurve) =
                        if let Some(upd) = kept_edge_updates.get(&final_edge) {
                            let pc = fit_pcurve_for_face(
                                &rep_surf,
                                &upd.space_curve,
                                upd.geometry.range,
                                tolerance,
                                upd.tolerance,
                                rep,
                            )?;
                            (upd.new_ends, upd.geometry.range, pc)
                        } else {
                            let rec = part.edge_record(final_edge)?;
                            let [v0, v1] = rec.ends();
                            let ends = [PlanVertex::Existing(v0), PlanVertex::Existing(v1)];
                            let range = rec.range();
                            let pc = kept_coedge_pcurve(member, rep, &rep_surf, c, rec, tolerance)?;
                            (ends, range, pc)
                        };
                    let (start, end) = match final_rev {
                        false => (ends[0], ends[1]),
                        true => (ends[1], ends[0]),
                    };
                    directed.push(PlannedLoopCoedge {
                        edge: PlanEdgeRef::Kept(final_edge),
                        reversed: final_rev,
                        start,
                        end,
                        pcurve,
                        range,
                    });
                }
            }
        }

        // Add all brand-new edges belonging to this group.
        if let Some(new_list) = group_new_coedges.get(&rep) {
            for pc in new_list {
                let ne = &new_edges[pc.edge_id];
                let pcurve = if ne.faces[0] == rep {
                    ne.built.pcurves[0].clone()
                } else {
                    ne.built.pcurves[1].clone()
                };
                directed.push(PlannedLoopCoedge {
                    edge: PlanEdgeRef::New(pc.edge_id),
                    reversed: pc.reversed,
                    start: pc.start,
                    end: pc.end,
                    pcurve,
                    range: ne.built.range,
                });
            }
        }

        // Chain directed coedges into closed loops, then partition by connected regions before
        // deciding which members survive and which are merged away.
        let loops = chain_planned_loops(directed, rep)?;
        let partition_ctx = GroupPartitionContext {
            kept_coedge_sources: &kept_coedge_sources,
            kept_edge_updates: &kept_edge_updates,
            new_edges: &new_edges,
            whole_loop_edge_evidence: &whole_loop_edge_evidence,
            tolerance,
        };
        let group_planned = partition_group_into_planned_faces(
            part,
            openings,
            rep,
            &members,
            &rep_surf,
            loops,
            &partition_ctx,
        )?;
        for pf in group_planned {
            for &m in &pf.removed_members {
                removed_faces.insert(m);
            }
            for &m in &pf.members {
                member_to_survivor.insert(m, pf.rep);
            }
            planned_faces.insert(pf.rep, pf);
        }
    }

    // Build ExtraFaceUpdates for any untouched face outside any opening whose edges were absorbed
    // or updated (such as the bottom face of a split cylinder whose far arcs were joined).
    let mut extra_faces: BTreeSet<FaceKey> = BTreeSet::new();
    for (&ae, &(keep, _)) in &absorbed_edges {
        for edge_k in [ae, keep] {
            for &f in part.edge_faces(edge_k)? {
                if !removed_faces.contains(&f) && !planned_faces.contains_key(&f) {
                    extra_faces.insert(f);
                }
            }
        }
    }
    for &keep in kept_edge_updates.keys() {
        for &f in part.edge_faces(keep)? {
            if !removed_faces.contains(&f) && !planned_faces.contains_key(&f) {
                extra_faces.insert(f);
            }
        }
    }
    for face_key in extra_faces {
        let face = part.face(face_key)?;
        let surf = PreparedSurface {
            surface: face.surface_local().retained(),
            shift: [0., 0.],
            replaced: false,
            same_sense: face.record().same_sense(),
            tolerance: face.record().tolerance(),
        };
        let mut directed = Vec::new();
        let mut seen_kept = BTreeSet::new();
        for l in face.loops() {
            for c_ref in l {
                let c = c_ref.without_handle();
                let (final_edge, final_rev) = match absorbed_edges.get(&c.edge) {
                    Some(&(keep, flip)) => (keep, c.reversed ^ flip),
                    None => (c.edge, c.reversed),
                };
                if !seen_kept.insert((final_edge, final_rev)) {
                    continue;
                }
                let (ends, range, pcurve) = if let Some(upd) = kept_edge_updates.get(&final_edge) {
                    let pc = fit_pcurve_for_face(
                        &surf,
                        &upd.space_curve,
                        upd.geometry.range,
                        tolerance,
                        upd.tolerance,
                        face_key,
                    )?;
                    (upd.new_ends, upd.geometry.range, pc)
                } else {
                    let rec = part.edge_record(final_edge)?;
                    let [v0, v1] = rec.ends();
                    let pc = kept_coedge_pcurve(face_key, face_key, &surf, &c, rec, tolerance)?;
                    (
                        [PlanVertex::Existing(v0), PlanVertex::Existing(v1)],
                        rec.range(),
                        pc,
                    )
                };
                let (start, end) = match final_rev {
                    false => (ends[0], ends[1]),
                    true => (ends[1], ends[0]),
                };
                directed.push(PlannedLoopCoedge {
                    edge: PlanEdgeRef::Kept(final_edge),
                    reversed: final_rev,
                    start,
                    end,
                    pcurve,
                    range,
                });
            }
        }
        let mut loops = chain_planned_loops(directed, face_key)?;
        order_outer_loop_first(&mut loops, &surf);
        extra_face_updates.push(ExtraFaceUpdate {
            face: face_key,
            loops,
        });
    }

    Ok(PlannedBody {
        new_vertices,
        kept_edge_updates,
        absorbed_edges,
        new_edges,
        planned_faces,
        member_to_survivor,
        extra_face_updates,
        removed_faces,
    })
}

/// Returns the neighbour face group owning the `start_idx`-th start corner in `opening`.
fn find_start_corner_group(opening: &super::opening::Opening, start_idx: usize) -> Option<FaceKey> {
    let mut idx = 0usize;
    for cycle in &opening.cycles {
        if cycle.corners.is_empty() {
            continue;
        }
        for corner in &cycle.corners {
            if idx == start_idx {
                return Some(corner.next_group);
            }
            idx += 1;
        }
    }
    None
}

/// Detects pairs of circular arcs on the far loop of a merged coincident group (such as a split
/// hole cylinder) where internal split lines ended, and joins them into one circle edge if the
/// other face across both arcs is one single kept face.
fn detect_far_arc_joins(
    part: &Part,
    openings: &BodyOpenings,
    all_boundary_edges: &BTreeSet<EdgeKey>,
    kept_edge_updates: &mut BTreeMap<EdgeKey, KeptEdgeUpdate>,
    absorbed_edges: &mut BTreeMap<EdgeKey, (EdgeKey, bool)>,
    done: &mut BTreeSet<EdgeKey>,
    tolerance: f64,
) -> Result<(), OpError> {
    if openings.group_internal_edges.is_empty() {
        return Ok(());
    }
    // Vertices at ends of internal split lines that are NOT on the opening boundary.
    let mut split_vertices: BTreeMap<FaceKey, BTreeSet<VertexKey>> = BTreeMap::new();
    for &se in &openings.group_internal_edges {
        let beside = part.edge_faces(se)?;
        let Some(&first_face) = beside.iter().next() else {
            continue;
        };
        let Some(&group) = openings.group_of.get(&first_face) else {
            continue;
        };
        for v in part.edge_record(se)?.ends() {
            split_vertices.entry(group).or_default().insert(v);
        }
    }

    for (group, verts) in split_vertices {
        let Some(members) = openings.group_members.get(&group) else {
            continue;
        };
        let member_set: BTreeSet<FaceKey> = members.iter().copied().collect();
        for v in verts {
            // Find kept edges incident to `v` that belong to `group` and are not internal or boundary.
            let mut arcs: Vec<EdgeKey> = Vec::new();
            for &e in part.vertex_edges(v)? {
                if all_boundary_edges.contains(&e)
                    || openings.group_internal_edges.contains(&e)
                    || done.contains(&e)
                    || kept_edge_updates.contains_key(&e)
                    || absorbed_edges.contains_key(&e)
                {
                    continue;
                }
                let beside = part.edge_faces(e)?;
                if beside.iter().any(|f| member_set.contains(f)) {
                    arcs.push(e);
                }
            }
            if arcs.len() != 2 {
                continue;
            }
            let (e0, e1) = (arcs[0].min(arcs[1]), arcs[0].max(arcs[1]));
            // Check that the other face (outside `group`) is the SAME single kept face for both arcs.
            let other_of = |e: EdgeKey| -> Result<Option<FaceKey>, OpError> {
                let beside = part.edge_faces(e)?;
                Ok(beside
                    .iter()
                    .copied()
                    .find(|f| !member_set.contains(f) && !openings.removed.contains(f)))
            };
            let (Some(o0), Some(o1)) = (other_of(e0)?, other_of(e1)?) else {
                continue;
            };
            if o0 != o1 {
                continue;
            }
            // Check that both arcs are circles on the same geometric circle.
            let r0 = part.edge_record(e0)?;
            let r1 = part.edge_record(e1)?;
            let Some((c0, iso0)) = r0.curve_local().as_free() else {
                continue;
            };
            let Some((c1, iso1)) = r1.curve_local().as_free() else {
                continue;
            };
            let (Curve::Circle(circ0), Curve::Circle(circ1)) = (c0.as_ref(), c1.as_ref()) else {
                continue;
            };
            let tol = tolerance.max(r0.tolerance()).max(r1.tolerance());
            let centre_gap = (iso0 * Point3::ZERO - iso1 * Point3::ZERO).length();
            let n0 = iso0.rotation() * Vector3::Z;
            let n1 = iso1.rotation() * Vector3::Z;
            if centre_gap > tol
                || (circ0.radius() - circ1.radius()).abs() > tol
                || n0.cross(n1).length() > rounding::of(1.)
            {
                continue;
            }
            // Check if the two arcs meet at BOTH their endpoints (two halves of a full circle).
            let ends0 = r0.ends();
            let ends1 = r1.ends();
            let shared_both = (ends0[0] == ends1[0] && ends0[1] == ends1[1])
                || (ends0[0] == ends1[1] && ends0[1] == ends1[0]);
            if !shared_both {
                continue;
            }
            let period = circ0.period();
            let u0 = r0.range().0.0;
            let new_range = (u0, u0 + period);
            let geom = compute_extended_curve(part, e0, new_range)?;
            let space_curve =
                SpaceCurve::Free(Arc::new(Placed::new(geom.curve.clone(), geom.isometry)));
            let keep_v = ends0[0];
            let same_dir = (n0.dot(n1) > 0.) == (circ0.arc().signum() == circ1.arc().signum());
            absorbed_edges.insert(e1, (e0, !same_dir));
            kept_edge_updates.insert(
                e0,
                KeptEdgeUpdate {
                    new_range_in_keep: new_range,
                    new_ends: [PlanVertex::Existing(keep_v), PlanVertex::Existing(keep_v)],
                    geometry: geom,
                    space_curve,
                    tolerance: tol,
                    shortened_spans: Vec::new(),
                },
            );
            done.insert(e0);
            done.insert(e1);
        }
    }
    Ok(())
}

/// Whether `rec`'s curve runs in the same direction as `keep_curve` at `rec`'s midpoint.
fn edge_same_direction(
    keep_curve: golf_core::geometry::SpaceCurveRef<'_>,
    keep_range: (f64, f64),
    rec: &golf_core::geometry::Edge,
) -> Result<bool, OpError> {
    let (r0, r1) = rec.range();
    let mid_u = Umm(0.5 * (r0.0 + r1.0));
    let e_curve = rec.curve_local();
    let p_mid = e_curve.point(mid_u);
    let t_e = e_curve.tangent(mid_u);
    let u_keep = keep_curve.project(&p_mid, Some(Umm(0.5 * (keep_range.0 + keep_range.1))))?;
    let t_keep = keep_curve.tangent(u_keep);
    Ok(t_e.dot(t_keep) >= 0.)
}

/// Projects two endpoints of an absorbed edge onto `keep`'s curve, unwrapping along `keep` if
/// periodic.
fn project_pair_onto_keep(
    keep_curve: golf_core::geometry::SpaceCurveRef<'_>,
    keep_range: (f64, f64),
    p0: Point3,
    p1: Point3,
) -> Result<(f64, f64), OpError> {
    if let Some((geom, iso)) = keep_curve.as_free()
        && matches!(geom.as_ref(), Curve::Line(_))
    {
        let origin = iso * Point3::ZERO;
        let dir = (iso.rotation() * Vector3::X).normalize();
        return Ok(((p0 - origin).dot(dir), (p1 - origin).dot(dir)));
    }
    let hint = Some(Umm(0.5 * (keep_range.0 + keep_range.1)));
    let u0 = keep_curve.project(&p0, hint)?.0;
    let u1 = keep_curve.project(&p1, Some(Umm(u0)))?.0;
    Ok((u0, u1))
}

fn project_shortened_point_onto_keep(
    keep_curve: golf_core::geometry::SpaceCurveRef<'_>,
    keep_range: (f64, f64),
    point: Point3,
    tolerance: f64,
) -> Result<Option<f64>, OpError> {
    let (keep_u0, keep_u1) = keep_range;
    if let Some((geom, iso)) = keep_curve.as_free()
        && matches!(geom.as_ref(), Curve::Line(_))
    {
        let origin = iso * Point3::ZERO;
        let dir = (iso.rotation() * Vector3::X).normalize();
        let u = (point - origin).dot(dir);
        if (keep_curve.point(Umm(u)) - point).length() > tolerance {
            return Ok(None);
        }
        return Ok(Some(u));
    }
    let hint = Some(Umm(0.5 * (keep_u0 + keep_u1)));
    let Ok(u_raw) = keep_curve.project(&point, hint) else {
        return Ok(None);
    };
    if (keep_curve.point(u_raw) - point).length() > tolerance {
        return Ok(None);
    }
    let u = match keep_curve.period() {
        Some(period) => {
            let delta = (u_raw.0 - keep_u0).rem_euclid(period);
            let candidate = keep_u0 + delta;
            if candidate > keep_u1 {
                return Ok(None);
            }
            candidate
        }
        None => u_raw.0,
    };
    Ok(Some(u))
}

fn project_point_onto_keep(
    keep_curve: golf_core::geometry::SpaceCurveRef<'_>,
    hint_u: f64,
    point: Point3,
    forward: bool,
    continuation: Option<&KeptContinuation>,
) -> Result<f64, OpError> {
    if let Some((geom, iso)) = keep_curve.as_free() {
        match geom.as_ref() {
            Curve::Line(_) => {
                let origin = iso * Point3::ZERO;
                let dir = (iso.rotation() * Vector3::X).normalize();
                return Ok((point - origin).dot(dir));
            }
            Curve::Nurbs(n) if n.period().is_none() => {
                // Project onto the walk's own bounded continuation without extending again.
                if let Some(KeptContinuation::ExtendedNurbs { nurbs, shift }) = continuation {
                    let placed = Placed::new(Curve::Nurbs(nurbs.clone()), iso);
                    let u_ext = placed.project(&point, Some(Umm(hint_u + *shift)))?.0;
                    return Ok(u_ext - *shift);
                }
                let u = keep_curve.project(&point, Some(Umm(hint_u)))?.0;
                return Ok(u);
            }
            _ => {}
        }
    }
    let mut u = keep_curve.project(&point, Some(Umm(hint_u)))?.0;
    if let Some(period) = keep_curve.period() {
        let delta = (u - hint_u).rem_euclid(period);
        u = match forward {
            true => hint_u + if delta == 0. { period } else { delta },
            false => hint_u - if delta == 0. { period } else { period - delta },
        };
    }
    Ok(u)
}

fn resolve_component_range(
    period: Option<f64>,
    keep_range: (f64, f64),
    outer_ends: &[(f64, PlanVertex)],
    part: &Part,
    keep: EdgeKey,
) -> Result<((f64, f64), [PlanVertex; 2]), OpError> {
    if outer_ends.len() != 2 {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::DoesNotClose,
            faces: part.edge_faces(keep)?.iter().copied().collect(),
        });
    }
    let (mut a, mut b) = (outer_ends[0], outer_ends[1]);
    if let Some(period) = period {
        let keep_mid = 0.5 * (keep_range.0 + keep_range.1);
        let a_rel = (a.0 - keep_mid).rem_euclid(period);
        let b_rel = (b.0 - keep_mid).rem_euclid(period);
        let (lo_pt, hi_pt) = if a_rel > b_rel {
            ((keep_mid + a_rel - period, a.1), (keep_mid + b_rel, b.1))
        } else {
            ((keep_mid + b_rel - period, b.1), (keep_mid + a_rel, a.1))
        };
        let width = hi_pt.0 - lo_pt.0;
        if width >= period - rounding::period_margin(lo_pt.0, hi_pt.0, period) {
            return Ok(((lo_pt.0, lo_pt.0 + period), [lo_pt.1, lo_pt.1]));
        }
        return Ok(((lo_pt.0, hi_pt.0), [lo_pt.1, hi_pt.1]));
    }
    if a.0 > b.0 {
        std::mem::swap(&mut a, &mut b);
    }
    Ok(((a.0, b.0), [a.1, b.1]))
}

fn kept_coedge_pcurve(
    member: FaceKey,
    rep: FaceKey,
    rep_surf: &PreparedSurface,
    coedge: &Coedge,
    edge_rec: &golf_core::geometry::Edge,
    tolerance: f64,
) -> Result<Pcurve, OpError> {
    // If this coedge stays on the same unreplaced face with zero shift and already has a pcurve,
    // keep its pcurve untouched.
    if member == rep
        && !rep_surf.replaced
        && rep_surf.shift == [0., 0.]
        && let Some(pc) = &coedge.pcurve
    {
        return Ok((**pc).clone());
    }
    // If same face and replaced with a pure shift, translate its existing pcurve directly.
    if member == rep
        && rep_surf.replaced
        && let Some(pc) = &coedge.pcurve
    {
        let shifted = pc.translated(Vector2::new(rep_surf.shift[0], rep_surf.shift[1]))?;
        return Ok(shifted);
    }
    fit_pcurve_for_face(
        rep_surf,
        &edge_rec.owned_curve_local(),
        edge_rec.range(),
        tolerance,
        edge_rec.tolerance(),
        rep,
    )
}

fn fit_pcurve_for_face(
    surf: &PreparedSurface,
    curve: &SpaceCurve,
    range: (Umm, Umm),
    tolerance: f64,
    edge_tol: f64,
    face_key: FaceKey,
) -> Result<Pcurve, OpError> {
    let tol = tolerance.max(surf.tolerance).max(edge_tol);
    let uncertainty = Uncertainty {
        curve: edge_tol,
        surface: surf.tolerance,
    };
    let (pc, error) = pcurve_over(&surf.surface, curve, range, tol, uncertainty).map_err(|_| {
        OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: vec![face_key],
        }
    })?;
    if error > tol {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: vec![face_key],
        });
    }
    Ok(pc)
}

/// Orders a face's planned coedges into closed vertex-to-vertex loops.
fn chain_planned_loops(
    coedges: Vec<PlannedLoopCoedge>,
    face_key: FaceKey,
) -> Result<Vec<Vec<PlannedLoopCoedge>>, OpError> {
    let mut remaining = coedges;
    let mut loops = Vec::new();
    while !remaining.is_empty() {
        let first = remaining.remove(0);
        let mut loop_c = vec![first];
        loop {
            let last_end = loop_c
                .last()
                .map(|c| c.end)
                .ok_or_else(|| OpError::RemoveFailed {
                    reason: RemoveReason::DoesNotClose,
                    faces: vec![face_key],
                })?;
            let first_start = loop_c[0].start;
            if last_end == first_start {
                break;
            }
            let Some(pos) = remaining.iter().position(|c| c.start == last_end) else {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::DoesNotClose,
                    faces: vec![face_key],
                });
            };
            loop_c.push(remaining.remove(pos));
        }
        loops.push(loop_c);
    }
    Ok(loops)
}

/// Places the outer loop at index 0 (largest positive signed area matching `same_sense` on
/// non-periodic faces; non-inner / periodic-wrapping loop first on periodic faces).
fn order_outer_loop_first(loops: &mut [Vec<PlannedLoopCoedge>], surf: &PreparedSurface) {
    if loops.len() <= 1 {
        return;
    }
    let periods = surf.surface.as_geometry().periods();
    let is_periodic = periods.iter().any(Option::is_some);
    let score = |l: &[PlannedLoopCoedge]| -> (u8, f64) {
        let mut delta = Vector2::ZERO;
        let mut area2 = 0.;
        let mut prev: Option<UVmm> = None;
        let mut first: Option<UVmm> = None;
        for c in l {
            let (u0, u1) = (c.range.0.0, c.range.1.0);
            for k in 0..GROWTH_SAMPLES {
                let frac = k as f64 / GROWTH_SAMPLES as f64;
                let u = match c.reversed {
                    false => u0 + (u1 - u0) * frac,
                    true => u1 - (u1 - u0) * frac,
                };
                let mut uv = c.pcurve.point(Umm(u));
                if let Some(p) = prev {
                    uv.0 += uv.period_offset(p, periods);
                    delta += uv.0 - p.0;
                    area2 += p.0.x * uv.0.y - uv.0.x * p.0.y;
                } else {
                    first = Some(uv);
                }
                prev = Some(uv);
            }
        }
        if let (Some(mut f), Some(p)) = (first, prev) {
            f.0 += f.period_offset(p, periods);
            delta += f.0 - p.0;
            area2 += p.0.x * f.0.y - f.0.x * p.0.y;
        }
        let wraps = is_periodic
            && periods
                .into_iter()
                .enumerate()
                .any(|(axis, p)| p.is_some_and(|per| delta[axis].abs() > 0.5 * per));
        let oriented_area = if surf.same_sense { area2 } else { -area2 };
        let tier = if wraps {
            2
        } else if oriented_area > 0. {
            1
        } else {
            0
        };
        (tier, oriented_area)
    };
    if let Some((best_idx, _)) = loops.iter().enumerate().max_by(|(_, a), (_, b)| {
        let sa = score(a);
        let sb = score(b);
        sa.0.cmp(&sb.0).then_with(|| sa.1.total_cmp(&sb.1))
    }) && best_idx != 0
    {
        loops.swap(0, best_idx);
    }
}

/// Closes `loops` into a `Domain` on `surface`, assigning one `EdgeId` per unique `PlanEdgeRef`
/// (so seam coedges share an `EdgeId`) and returning the `EdgeId -> loop_indices` lookup.
fn build_planned_domain(
    loops: &[Vec<PlannedLoopCoedge>],
    surface: &Placed<Surface>,
    same_sense: bool,
    face_key: FaceKey,
    tolerance: f64,
) -> Result<(golf_core::geometry::Domain, BTreeMap<EdgeId, Vec<usize>>), OpError> {
    let mut edge_ids: BTreeMap<PlanEdgeRef, EdgeId> = BTreeMap::new();
    let mut edge_to_loops: BTreeMap<EdgeId, Vec<usize>> = BTreeMap::new();
    let mut vert_ids: BTreeMap<PlanVertex, VertexId> = BTreeMap::new();
    let mut open_loops: Vec<Vec<Open>> = Vec::with_capacity(loops.len());

    for (loop_idx, l) in loops.iter().enumerate() {
        let mut open_loop = Vec::with_capacity(l.len());
        for c in l {
            let next_e = edge_ids.len() as u64;
            let eid = *edge_ids.entry(c.edge).or_insert(EdgeId(next_e));
            let holders = edge_to_loops.entry(eid).or_default();
            if !holders.contains(&loop_idx) {
                holders.push(loop_idx);
            }
            let next_vs = vert_ids.len() as u64;
            let sv = *vert_ids.entry(c.start).or_insert(VertexId(next_vs));
            let next_ve = vert_ids.len() as u64;
            let ev = *vert_ids.entry(c.end).or_insert(VertexId(next_ve));
            open_loop.push(Open {
                edge: eid,
                reversed: c.reversed,
                pcurve: c.pcurve.clone(),
                range: (c.range.0.0, c.range.1.0),
                start: sv,
                end: ev,
            });
        }
        open_loops.push(open_loop);
    }

    let domain =
        close(surface.as_geometry(), same_sense, &open_loops, tolerance).map_err(|_| {
            OpError::RemoveFailed {
                reason: RemoveReason::DoesNotClose,
                faces: vec![face_key],
            }
        })?;
    Ok((domain, edge_to_loops))
}

fn would_shrink_err(faces: &[FaceKey]) -> OpError {
    OpError::RemoveFailed {
        reason: RemoveReason::WouldShrink,
        faces: faces.to_vec(),
    }
}

struct GroupPartitionContext<'a> {
    kept_coedge_sources: &'a BTreeMap<(EdgeKey, bool), Vec<(FaceKey, Coedge)>>,
    kept_edge_updates: &'a BTreeMap<EdgeKey, KeptEdgeUpdate>,
    new_edges: &'a [NewEdgePlan],
    whole_loop_edge_evidence: &'a BTreeMap<(FaceKey, usize), BTreeSet<FaceKey>>,
    tolerance: f64,
}

/// Partitions a coincident neighbour group's chained loops into one [`PlannedFace`] per connected
/// region, preserving separate surviving members with their own surface frames while keeping true
/// merges under the lowest face key. Refuses when one old face would split into two regions or
/// when a whole replacement loop has no unambiguous original face evidence.
fn partition_group_into_planned_faces(
    part: &Part,
    openings: &mut BodyOpenings,
    rep: FaceKey,
    members: &[FaceKey],
    rep_surf: &PreparedSurface,
    mut loops: Vec<Vec<PlannedLoopCoedge>>,
    ctx: &GroupPartitionContext<'_>,
) -> Result<Vec<PlannedFace>, OpError> {
    let domain_tol = ctx.tolerance.max(rep_surf.tolerance);
    let (domain, edge_to_loops) = build_planned_domain(
        &loops,
        &rep_surf.surface,
        rep_surf.same_sense,
        rep,
        domain_tol,
    )?;
    let outers: Vec<&golf_core::geometry::DomainLoop> = domain
        .loops()
        .iter()
        .filter(|l| l.kind == LoopKind::Outer)
        .collect();
    let inners: Vec<&golf_core::geometry::DomainLoop> = domain
        .loops()
        .iter()
        .filter(|l| l.kind == LoopKind::Inner)
        .collect();

    if outers.is_empty() {
        return Err(would_shrink_err(members));
    }

    // Single connected region (including periodic bands bounded by two wrapping rims): keep the
    // group representative and merge all other members into it.
    if outers.len() == 1 {
        order_outer_loop_first(&mut loops, rep_surf);
        let removed_members: Vec<FaceKey> = members.iter().copied().filter(|&m| m != rep).collect();
        return Ok(vec![PlannedFace {
            rep,
            members: members.to_vec(),
            removed_members,
            surface: rep_surf.clone(),
            loops,
            tolerance: rep_surf.tolerance,
        }]);
    }

    // Multiple connected regions from one original face means that face would split.
    if members.len() <= 1 {
        return Err(would_shrink_err(&[rep]));
    }

    let num_regions = outers.len();
    let mut region_loops: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); num_regions];
    let mut assigned_loop: Vec<Option<usize>> = vec![None; loops.len()];

    for (r, outer) in outers.iter().enumerate() {
        for c in &outer.coedges {
            let Some(eid) = c.edge() else {
                continue;
            };
            let Some(loop_indices) = edge_to_loops.get(&eid) else {
                continue;
            };
            for &loop_idx in loop_indices {
                if let Some(prev_r) = assigned_loop[loop_idx]
                    && prev_r != r
                {
                    return Err(would_shrink_err(members));
                }
                assigned_loop[loop_idx] = Some(r);
                region_loops[r].insert(loop_idx);
            }
        }
        if region_loops[r].is_empty() {
            return Err(would_shrink_err(members));
        }
    }

    // Assign each inner loop to its unique innermost enclosing outer region.
    if !inners.is_empty() {
        let check_tol = domain_tol;
        let mut outer_domains: Vec<Arc<golf_core::geometry::Domain>> =
            Vec::with_capacity(num_regions);
        for loop_set in &region_loops {
            let outer_slice: Vec<Vec<PlannedLoopCoedge>> =
                loop_set.iter().map(|&idx| loops[idx].clone()).collect();
            let (dom, _) = build_planned_domain(
                &outer_slice,
                &rep_surf.surface,
                rep_surf.same_sense,
                rep,
                domain_tol,
            )?;
            outer_domains.push(Arc::new(dom));
        }
        let outer_geoms: Vec<FaceGeometry<'_>> = outer_domains
            .iter()
            .map(|dom| FaceGeometry {
                surface: (&rep_surf.surface).into(),
                domain: DomainRef::Shared(dom.clone()),
                bounds: None,
                leaves: None,
                parts: None,
                trim_precision: None,
            })
            .collect();
        let outer_lows: Vec<golf_spaces::Point2> =
            outer_geoms.iter().map(FaceGeometry::low).collect();
        // Decide outer-loop nesting from points on each region's outer boundary rather than an
        // interior point (which for an enclosing ring can fall inside a concentric inner island).
        let outer_boundary_pts: Vec<Vec<Point3>> = outers
            .iter()
            .map(|outer| {
                outer
                    .coedges
                    .iter()
                    .filter(|c| c.edge().is_some())
                    .map(|c| {
                        let (from, to) = c.ends();
                        let uv = c.pcurve.point(Umm(0.5 * (from.0 + to.0)));
                        rep_surf.surface.point(uv)
                    })
                    .collect()
            })
            .collect();

        for inner in &inners {
            let mut inner_indices = BTreeSet::new();
            let mut sample_pts = Vec::new();
            for c in &inner.coedges {
                if let Some(eid) = c.edge()
                    && let Some(loop_indices) = edge_to_loops.get(&eid)
                {
                    inner_indices.extend(loop_indices.iter().copied());
                    let (from, to) = c.ends();
                    let uv = c.pcurve.point(Umm(0.5 * (from.0 + to.0)));
                    sample_pts.push(rep_surf.surface.point(uv));
                }
            }
            if inner_indices.is_empty() || sample_pts.is_empty() {
                return Err(would_shrink_err(members));
            }
            let enclosing: Vec<usize> = (0..num_regions)
                .filter(|&r| {
                    sample_pts
                        .iter()
                        .all(|pt| outer_geoms[r].holds(pt, outer_lows[r], check_tol))
                })
                .collect();
            let target_r = match enclosing.as_slice() {
                [only] => *only,
                [] => return Err(would_shrink_err(members)),
                many => {
                    let innermost: Vec<usize> = many
                        .iter()
                        .copied()
                        .filter(|&r| {
                            !outer_boundary_pts[r].is_empty()
                                && many.iter().all(|&other| {
                                    other == r
                                        || outer_boundary_pts[r].iter().all(|pt| {
                                            outer_geoms[other].holds(
                                                pt,
                                                outer_lows[other],
                                                check_tol,
                                            )
                                        })
                                })
                        })
                        .collect();
                    match innermost.as_slice() {
                        [only] => *only,
                        _ => return Err(would_shrink_err(members)),
                    }
                }
            };
            for loop_idx in inner_indices {
                if let Some(prev_r) = assigned_loop[loop_idx]
                    && prev_r != target_r
                {
                    return Err(would_shrink_err(members));
                }
                assigned_loop[loop_idx] = Some(target_r);
                region_loops[target_r].insert(loop_idx);
            }
        }
    }

    if assigned_loop.iter().any(Option::is_none) {
        return Err(would_shrink_err(members));
    }

    // Determine which original members belong to each connected region.
    let mut region_owners: Vec<BTreeSet<FaceKey>> = vec![BTreeSet::new(); num_regions];
    for (r, loop_set) in region_loops.iter().enumerate() {
        for &loop_idx in loop_set {
            for c in &loops[loop_idx] {
                if let PlanEdgeRef::Kept(ek) = c.edge
                    && let Some(sources) = ctx.kept_coedge_sources.get(&(ek, c.reversed))
                {
                    for &(member, _) in sources {
                        region_owners[r].insert(member);
                    }
                }
            }
        }
    }

    // Any region with no kept edges (whole replacement loop) must be assigned from unambiguous
    // original face evidence, or the removal refuses.
    for (r, loop_set) in region_loops.iter().enumerate() {
        if !region_owners[r].is_empty() {
            continue;
        }
        let region_slice: Vec<Vec<PlannedLoopCoedge>> =
            loop_set.iter().map(|&idx| loops[idx].clone()).collect();
        let (dom, _) = build_planned_domain(
            &region_slice,
            &rep_surf.surface,
            rep_surf.same_sense,
            rep,
            domain_tol,
        )?;
        let geom = FaceGeometry {
            surface: (&rep_surf.surface).into(),
            domain: DomainRef::Shared(Arc::new(dom)),
            bounds: None,
            leaves: None,
            parts: None,
            trim_precision: None,
        };
        let low = geom.low();
        let check_tol = domain_tol;

        let mut from_interior = BTreeSet::new();
        for &member in members {
            if region_owners.iter().any(|owners| owners.contains(&member)) {
                continue;
            }
            let face = part.face(member)?;
            if let Some(old_geom) = face.parametric_geometry_local()
                && let Some(uv_in) = old_geom.domain.interior_point()
                && geom.holds(&old_geom.surface.point(uv_in), low, check_tol)
            {
                from_interior.insert(member);
            }
        }
        if from_interior.len() == 1 {
            region_owners[r] = from_interior;
            continue;
        }
        if from_interior.len() > 1 {
            return Err(would_shrink_err(members));
        }
        let mut from_cycle = BTreeSet::new();
        for &loop_idx in loop_set {
            for c in &loops[loop_idx] {
                if let PlanEdgeRef::New(nid) = c.edge
                    && let Some(faces) = ctx.whole_loop_edge_evidence.get(&(rep, nid))
                {
                    from_cycle.extend(faces.iter().copied().filter(|f| members.contains(f)));
                }
            }
        }
        if from_cycle.len() != 1 {
            return Err(would_shrink_err(members));
        }
        region_owners[r] = from_cycle;
    }

    // Refuse if any old member face would split into two regions or lose its area altogether.
    for &member in members {
        let count = region_owners
            .iter()
            .filter(|owners| owners.contains(&member))
            .count();
        if count != 1 {
            return Err(would_shrink_err(&[member]));
        }
    }

    // Emit one PlannedFace per region using the surviving (lowest-key) member's own surface frame.
    let mut out = Vec::with_capacity(num_regions);
    for (r, loop_set) in region_loops.iter().enumerate() {
        let Some(&survivor) = region_owners[r].first() else {
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::WouldShrink,
                faces: members.to_vec(),
            });
        };
        let region_members: Vec<FaceKey> = region_owners[r].iter().copied().collect();
        let removed_members: Vec<FaceKey> = region_members
            .iter()
            .copied()
            .filter(|&m| m != survivor)
            .collect();
        let raw_loops: Vec<Vec<PlannedLoopCoedge>> =
            loop_set.iter().map(|&idx| loops[idx].clone()).collect();
        let (survivor_surf, mut survivor_loops) = if survivor == rep {
            (rep_surf.clone(), raw_loops)
        } else {
            rebuild_loops_for_survivor(part, openings, survivor, &raw_loops, ctx)?
        };
        order_outer_loop_first(&mut survivor_loops, &survivor_surf);
        let tol = survivor_surf.tolerance;
        out.push(PlannedFace {
            rep: survivor,
            members: region_members,
            removed_members,
            surface: survivor_surf,
            loops: survivor_loops,
            tolerance: tol,
        });
    }

    Ok(out)
}

/// Rebuilds a partitioned survivor face's loop pcurves on that member's own surface frame,
/// preserving its untouched kept pcurves and lazily extending bounded non-analytic surfaces if
/// needed.
fn rebuild_loops_for_survivor(
    part: &Part,
    openings: &mut BodyOpenings,
    survivor: FaceKey,
    raw_loops: &[Vec<PlannedLoopCoedge>],
    ctx: &GroupPartitionContext<'_>,
) -> Result<(PreparedSurface, Vec<Vec<PlannedLoopCoedge>>), OpError> {
    for attempt in 0..2 {
        let surf =
            openings
                .surfaces
                .get(survivor)
                .cloned()
                .ok_or_else(|| OpError::RemoveFailed {
                    reason: RemoveReason::NotExtended,
                    faces: vec![survivor],
                })?;
        let built: Result<Vec<Vec<PlannedLoopCoedge>>, OpError> = raw_loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|c| {
                        let pcurve = match c.edge {
                            PlanEdgeRef::Kept(final_edge) => {
                                if let Some(upd) = ctx.kept_edge_updates.get(&final_edge) {
                                    fit_pcurve_for_face(
                                        &surf,
                                        &upd.space_curve,
                                        upd.geometry.range,
                                        ctx.tolerance,
                                        upd.tolerance,
                                        survivor,
                                    )?
                                } else {
                                    let rec = part.edge_record(final_edge)?;
                                    let source = ctx
                                        .kept_coedge_sources
                                        .get(&(final_edge, c.reversed))
                                        .and_then(|list| {
                                            list.iter()
                                                .find(|&&(m, _)| m == survivor)
                                                .or_else(|| list.first())
                                        });
                                    if let Some((member, orig_coedge)) = source {
                                        kept_coedge_pcurve(
                                            *member,
                                            survivor,
                                            &surf,
                                            orig_coedge,
                                            rec,
                                            ctx.tolerance,
                                        )?
                                    } else {
                                        fit_pcurve_for_face(
                                            &surf,
                                            &rec.owned_curve_local(),
                                            rec.range(),
                                            ctx.tolerance,
                                            rec.tolerance(),
                                            survivor,
                                        )?
                                    }
                                }
                            }
                            PlanEdgeRef::New(nid) => {
                                let ne = &ctx.new_edges[nid];
                                fit_pcurve_for_face(
                                    &surf,
                                    &ne.space_curve,
                                    ne.built.range,
                                    ctx.tolerance,
                                    ne.built.tolerance,
                                    survivor,
                                )?
                            }
                        };
                        Ok(PlannedLoopCoedge {
                            edge: c.edge,
                            reversed: c.reversed,
                            start: c.start,
                            end: c.end,
                            pcurve,
                            range: c.range,
                        })
                    })
                    .collect()
            })
            .collect();
        match built {
            Ok(rebuilt) => return Ok((surf, rebuilt)),
            Err(OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                ..
            }) if attempt == 0
                && !openings.surfaces.is_extended(survivor)
                && !is_analytic(surf.surface.as_geometry()) =>
            {
                openings.surfaces.ensure_extended(survivor)?;
            }
            Err(err) => return Err(err),
        }
    }
    Err(OpError::RemoveFailed {
        reason: RemoveReason::NotExtended,
        faces: vec![survivor],
    })
}

/// Builds a `FaceGeometry` for each planned face, checks growth against every old member face,
/// and checks face-face crossings against every kept face whose box overlaps.
fn check_growth_and_crossings(
    part: &Part,
    openings: &BodyOpenings,
    planned: &PlannedBody,
    tolerance: f64,
) -> Result<(), OpError> {
    // Build planned FaceGeometry for every grown neighbour group, borrowing surfaces directly.
    let mut planned_geoms: BTreeMap<FaceKey, (FaceGeometry<'_>, Aabb<Vector3>)> = BTreeMap::new();
    let mut planned_edges_by_face: BTreeMap<FaceKey, Vec<FaceEdgeGeom>> = BTreeMap::new();
    for (&rep, pf) in &planned.planned_faces {
        let surf_ref = &pf.surface.surface;
        let (domain, _) = build_planned_domain(
            &pf.loops,
            surf_ref,
            pf.surface.same_sense,
            pf.rep,
            tolerance.max(pf.tolerance),
        )?;
        let geom = FaceGeometry {
            trim_precision: None,
            surface: surf_ref.into(),
            domain: DomainRef::Shared(Arc::new(domain)),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let bounds = geom.bounds();
        planned_geoms.insert(rep, (geom, bounds));
        planned_edges_by_face.insert(rep, face_plan_edges(pf, part, planned)?);
    }

    // Growth check with the cut-off region exception:
    // - Each planned face stays one non-empty piece.
    // - No kept edge of any old member face is shortened or leaves the new area (checked both by
    //   sampling and by intersecting kept edges with the new or lengthened boundary edges).
    // - No mark of any old member face crosses outside the new area (checked by intersecting each
    //   mark with the planned boundary edges and classifying every span).
    // - No whole replacement loop (zero kept edges) lies strictly inside the old area.
    // - A face with kept edges may lose a cut-off region bounded only by its boundary edges
    //   against the removed faces and its own new or lengthened edges.
    let all_boundary_edges: BTreeSet<EdgeKey> = openings
        .openings
        .iter()
        .flat_map(|op| op.boundary_edges.iter().copied())
        .collect();

    for (&rep, pf) in &planned.planned_faces {
        let Some((new_geom, _)) = planned_geoms.get(&rep) else {
            continue;
        };
        let members = pf.members.as_slice();
        let outer_count = new_geom
            .domain
            .loops()
            .iter()
            .filter(|l| l.kind == LoopKind::Outer)
            .count();
        if outer_count != 1 || new_geom.domain.interior_point().is_none() {
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::WouldShrink,
                faces: members.to_vec(),
            });
        }

        let new_low = new_geom.low();
        let pf_edges = &planned_edges_by_face[&rep];
        let new_or_updated_edges: Vec<&FaceEdgeGeom> = pf_edges
            .iter()
            .filter(|e| match e.id {
                PlanEdgeRef::New(_) => true,
                PlanEdgeRef::Kept(ek) => planned.kept_edge_updates.contains_key(&ek),
            })
            .collect();
        for &old_face in members {
            let face = part.face(old_face)?;
            let Some(old_geom) = face.parametric_geometry_local() else {
                continue;
            };
            let check_tol = tolerance.max(face.record().tolerance()).max(pf.tolerance);

            // Check whether any old boundary edge against removed faces actually lies outside the
            // new face (required for a valid cut-off region when a mixed-loop new edge enters the
            // old area).
            let mut has_cut_off_boundary = false;
            let mut has_any_kept_edge = false;
            for l in face.loops() {
                for c in l {
                    let ek = c.edge_key();
                    if openings.group_internal_edges.contains(&ek) {
                        continue;
                    }
                    if all_boundary_edges.contains(&ek) {
                        let edge = part.edge_record(ek)?;
                        let (u0, u1) = edge.range();
                        let curve = edge.curve_local();
                        for k in 1..GROWTH_SAMPLES {
                            let u = u0.0 + (u1.0 - u0.0) * k as f64 / GROWTH_SAMPLES as f64;
                            if !new_geom.holds(&curve.point(Umm(u)), new_low, check_tol) {
                                has_cut_off_boundary = true;
                                break;
                            }
                        }
                        continue;
                    }
                    has_any_kept_edge = true;
                    let edge = part.edge_record(ek)?;
                    let (u0, u1) = edge.range();
                    let curve = edge.curve_local();
                    let mut check_range = (u0.0, u1.0);
                    if let Some(upd) = planned.kept_edge_updates.get(&ek) {
                        if !upd.shortened_spans.is_empty() {
                            let beside: Vec<FaceKey> =
                                part.edge_faces(ek)?.iter().copied().collect();
                            let [fa, fb] = match beside.as_slice() {
                                [a, b] => [*a, *b],
                                _ => {
                                    return Err(OpError::RemoveFailed {
                                        reason: RemoveReason::WouldShrink,
                                        faces: vec![old_face],
                                    });
                                }
                            };
                            let (Some(&rep_a), Some(&rep_b)) = (
                                planned.member_to_survivor.get(&fa),
                                planned.member_to_survivor.get(&fb),
                            ) else {
                                return Err(OpError::RemoveFailed {
                                    reason: RemoveReason::WouldShrink,
                                    faces: vec![old_face],
                                });
                            };
                            let (Some((ga, _)), Some((gb, _))) =
                                (planned_geoms.get(&rep_a), planned_geoms.get(&rep_b))
                            else {
                                return Err(OpError::RemoveFailed {
                                    reason: RemoveReason::WouldShrink,
                                    faces: vec![old_face],
                                });
                            };
                            if rep_a == rep_b {
                                return Err(OpError::RemoveFailed {
                                    reason: RemoveReason::WouldShrink,
                                    faces: vec![old_face],
                                });
                            }
                            let tol_a = tolerance
                                .max(planned.planned_faces[&rep_a].tolerance)
                                .max(edge.tolerance());
                            let tol_b = tolerance
                                .max(planned.planned_faces[&rep_b].tolerance)
                                .max(edge.tolerance());
                            let low_a = ga.low();
                            let low_b = gb.low();
                            let edges_a = &planned_edges_by_face[&rep_a];
                            let edges_b = &planned_edges_by_face[&rep_b];
                            for &(cut_lo, cut_hi) in &upd.shortened_spans {
                                let covered = cut_span_strictly_inside_face(
                                    &curve,
                                    (cut_lo, cut_hi),
                                    ga,
                                    low_a,
                                    edges_a,
                                    tol_a,
                                ) || cut_span_strictly_inside_face(
                                    &curve,
                                    (cut_lo, cut_hi),
                                    gb,
                                    low_b,
                                    edges_b,
                                    tol_b,
                                );
                                if !covered {
                                    return Err(OpError::RemoveFailed {
                                        reason: RemoveReason::WouldShrink,
                                        faces: vec![old_face],
                                    });
                                }
                            }
                            check_range = upd.new_range_in_keep;
                        } else {
                            let shortened = match curve.period() {
                                Some(period) => {
                                    let speed = curve.tangent(Umm(0.5 * (u0.0 + u1.0))).length();
                                    let param_tol = rounding::to_t(check_tol, speed)
                                        .unwrap_or(rounding::of(period));
                                    (upd.new_range_in_keep.1 - upd.new_range_in_keep.0) + param_tol
                                        < (u1.0 - u0.0)
                                }
                                None => {
                                    let start_cut = upd.new_range_in_keep.0 > u0.0
                                        && (curve.point(Umm(upd.new_range_in_keep.0))
                                            - curve.point(u0))
                                        .length()
                                            > check_tol;
                                    let end_cut = upd.new_range_in_keep.1 < u1.0
                                        && (curve.point(Umm(upd.new_range_in_keep.1))
                                            - curve.point(u1))
                                        .length()
                                            > check_tol;
                                    start_cut || end_cut
                                }
                            };
                            if shortened {
                                return Err(OpError::RemoveFailed {
                                    reason: RemoveReason::WouldShrink,
                                    faces: vec![old_face],
                                });
                            }
                        }
                    }
                    // Verify the surviving kept edge stays inside `new_geom`, including between
                    // samples where a new or updated boundary edge might cross it.
                    let kept_ref = PlanEdgeRef::Kept(ek);
                    let (cr0, cr1) = check_range;
                    let mut stops = vec![cr0, cr1];
                    for k in 1..GROWTH_SAMPLES {
                        stops.push(cr0 + (cr1 - cr0) * k as f64 / GROWTH_SAMPLES as f64);
                    }
                    for other in &new_or_updated_edges {
                        if other.id == kept_ref {
                            continue;
                        }
                        let meet_tol = check_tol.max(edge.tolerance()).max(other.tolerance);
                        for meet in golf_core::geometry::meet::intersections(
                            &curve,
                            (cr0, cr1),
                            &other.curve.borrowed(),
                            other.range,
                            meet_tol,
                        ) {
                            match meet {
                                golf_core::geometry::meet::Meet::Point { a, .. } => stops.push(a),
                                golf_core::geometry::meet::Meet::Overlap { a, .. } => {
                                    stops.push(a.0);
                                    stops.push(a.1);
                                }
                            }
                        }
                    }
                    if !curve_spans_stay_in_face(&curve, stops, new_geom, new_low, check_tol) {
                        return Err(OpError::RemoveFailed {
                            reason: RemoveReason::WouldShrink,
                            faces: vec![old_face],
                        });
                    }
                }
            }

            // Marks on `old_face` must stay wholly inside or on the new face: intersect each mark
            // with every planned boundary edge and classify every resulting span.
            let old_surface = part.face_record(old_face)?.owned_surface_local();
            for (_, mark) in part.face_marks(old_face) {
                let (m0, m1) = mark.range();
                let mark_tol = check_tol.max(mark.tolerance);
                let mark_curve = mark.curve_on(old_surface.clone())?;
                let mark_ref = mark_curve.borrowed();
                let mut stops = vec![m0.0, m1.0];
                for edge_geom in pf_edges {
                    let meet_tol = mark_tol.max(edge_geom.tolerance);
                    for meet in golf_core::geometry::meet::intersections(
                        &mark_ref,
                        (m0.0, m1.0),
                        &edge_geom.curve.borrowed(),
                        edge_geom.range,
                        meet_tol,
                    ) {
                        match meet {
                            golf_core::geometry::meet::Meet::Point { a, .. } => stops.push(a),
                            golf_core::geometry::meet::Meet::Overlap { a, .. } => {
                                stops.push(a.0);
                                stops.push(a.1);
                            }
                        }
                    }
                }
                if !curve_spans_stay_in_face(&mark_ref, stops, new_geom, new_low, mark_tol) {
                    return Err(OpError::RemoveFailed {
                        reason: RemoveReason::WouldShrink,
                        faces: vec![old_face],
                    });
                }
            }

            // If the old face had no kept edges at all (every edge was on the opening boundary,
            // e.g. a top face surrounded by a fillet ring), its old interior must stay inside the
            // new face.
            if !has_any_kept_edge
                && let Some(uv_in) = old_geom.domain.interior_point()
                && !new_geom.holds(&old_geom.surface.point(uv_in), new_low, check_tol)
            {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::WouldShrink,
                    faces: vec![old_face],
                });
            }

            // Check new edges on every loop against `old_geom`:
            // - A whole replacement loop (zero kept edges) may never lie strictly inside `old_geom`.
            // - A new edge in a mixed loop may enter `old_geom` only when a cut-off region bounded
            //   by old boundary edges actually exists (`has_cut_off_boundary`).
            let old_low = old_geom.low();
            for l in &pf.loops {
                let is_whole_new_loop = l.iter().all(|c| matches!(c.edge, PlanEdgeRef::New(_)));
                for c in l {
                    if !is_whole_new_loop && !matches!(c.edge, PlanEdgeRef::New(_)) {
                        continue;
                    }
                    let (u0, u1) = (c.range.0.0, c.range.1.0);
                    for k in 1..GROWTH_SAMPLES {
                        let u = u0 + (u1 - u0) * k as f64 / GROWTH_SAMPLES as f64;
                        let uv_new = c.pcurve.point(Umm(u));
                        let p = pf.surface.surface.point(uv_new);
                        if point_strictly_inside_face(&old_geom, old_low, p, check_tol)
                            && (is_whole_new_loop || !has_cut_off_boundary)
                        {
                            return Err(OpError::RemoveFailed {
                                reason: RemoveReason::WouldShrink,
                                faces: vec![old_face],
                            });
                        }
                    }
                }
            }
        }
    }

    // Crossings check: every grown neighbour against every other kept face (including other grown
    // neighbours) whose bounding box overlaps its new box.
    let grown_keys: Vec<FaceKey> = planned.planned_faces.keys().copied().collect();

    // Grown neighbour vs grown neighbour.
    for (i, &fa) in grown_keys.iter().enumerate() {
        for &fb in &grown_keys[i + 1..] {
            let (Some((ga, ba)), Some((gb, bb))) = (planned_geoms.get(&fa), planned_geoms.get(&fb))
            else {
                continue;
            };
            let pair_tol = tolerance
                .max(planned.planned_faces[&fa].tolerance)
                .max(planned.planned_faces[&fb].tolerance);
            if !ba.grown(pair_tol).overlaps(bb) {
                continue;
            }
            check_face_pair_crossing(
                fa,
                fb,
                ga,
                gb,
                &planned_edges_by_face[&fa],
                &planned_edges_by_face[&fb],
                pair_tol,
            )?;
        }
    }

    // Precompute the union box of all grown faces and cache each overlapping untouched face's
    // bounds once instead of recomputing them per grown face.
    let mut grown_union: Option<Aabb<Vector3>> = None;
    let mut max_grown_tol = tolerance;
    for &fa in &grown_keys {
        if let Some((_, ba)) = planned_geoms.get(&fa) {
            max_grown_tol = max_grown_tol.max(planned.planned_faces[&fa].tolerance);
            grown_union = Some(match grown_union {
                Some(acc) => acc.union(ba),
                None => *ba,
            });
        }
    }
    let Some(grown_union) = grown_union else {
        return Ok(());
    };
    let kept_others: Vec<(FaceKey, Aabb<Vector3>, f64)> = part
        .faces()
        .map(|(f, _)| f)
        .filter(|f| !planned.removed_faces.contains(f) && !planned.planned_faces.contains_key(f))
        .filter_map(|fb| {
            let face_b = match part.face(fb) {
                Ok(f) => f,
                Err(err) => return Some(Err(OpError::from(err))),
            };
            let f_tol = face_b.record().tolerance();
            let bb = match face_b.bounds_local() {
                Ok(b) => b,
                Err(err) => return Some(Err(OpError::from(err))),
            };
            let pre_tol = max_grown_tol.max(f_tol);
            grown_union
                .grown(pre_tol)
                .overlaps(&bb)
                .then_some(Ok((fb, bb, f_tol)))
        })
        .collect::<Result<Vec<_>, OpError>>()?;

    // Grown neighbour vs untouched kept face.
    for &fa in &grown_keys {
        let Some((ga, ba)) = planned_geoms.get(&fa) else {
            continue;
        };
        let edges_a = &planned_edges_by_face[&fa];
        let fa_tol = planned.planned_faces[&fa].tolerance;
        for &(fb, bb, fb_tol) in &kept_others {
            let pair_tol = tolerance.max(fa_tol).max(fb_tol);
            if !ba.grown(pair_tol).overlaps(&bb) {
                continue;
            }
            let face_b = part.face(fb)?;
            let Some(gb) = face_b.parametric_geometry_local() else {
                continue;
            };
            let edges_b = kept_face_edges(part, fb, planned)?;
            check_face_pair_crossing(fa, fb, ga, &gb, edges_a, &edges_b, pair_tol)?;
        }
    }

    Ok(())
}

/// Checks that the open cut-off span `(cut_lo, cut_hi)` of a shortened kept edge lies strictly
/// inside `face`'s planned area (every interior sample and sub-interval midpoint between boundary
/// crossings).
fn cut_span_strictly_inside_face(
    curve: &golf_core::geometry::SpaceCurveRef<'_>,
    (cut_lo, cut_hi): (f64, f64),
    face: &FaceGeometry<'_>,
    low: golf_spaces::Point2,
    face_edges: &[FaceEdgeGeom],
    tolerance: f64,
) -> bool {
    if cut_hi <= cut_lo {
        return false;
    }
    let mut stops = vec![cut_lo, cut_hi];
    for k in 1..GROWTH_SAMPLES {
        stops.push(cut_lo + (cut_hi - cut_lo) * k as f64 / GROWTH_SAMPLES as f64);
    }
    for edge_geom in face_edges {
        let meet_tol = tolerance.max(edge_geom.tolerance);
        for meet in golf_core::geometry::meet::intersections(
            curve,
            (cut_lo, cut_hi),
            &edge_geom.curve.borrowed(),
            edge_geom.range,
            meet_tol,
        ) {
            match meet {
                golf_core::geometry::meet::Meet::Point { a, .. } => stops.push(a),
                golf_core::geometry::meet::Meet::Overlap { a, .. } => {
                    stops.push(a.0);
                    stops.push(a.1);
                }
            }
        }
    }
    stops.sort_by(f64::total_cmp);
    let near = rounding::of(rounding::range_size(cut_lo, cut_hi));
    let mut unique = Vec::with_capacity(stops.len());
    for t in stops {
        if t < cut_lo - near || t > cut_hi + near {
            continue;
        }
        let clamped = t.clamp(cut_lo, cut_hi);
        if unique.last().is_none_or(|&prev| clamped - prev > near) {
            unique.push(clamped);
        }
    }
    if unique.len() < 2 {
        return false;
    }
    for &t in &unique[1..unique.len() - 1] {
        if !point_strictly_inside_face(face, low, curve.point(Umm(t)), tolerance) {
            return false;
        }
    }
    for w in unique.windows(2) {
        let mid = 0.5 * (w[0] + w[1]);
        if !point_strictly_inside_face(face, low, curve.point(Umm(mid)), tolerance) {
            return false;
        }
    }
    true
}

/// Checks that the endpoints and every sub-interval midpoint between `stops` on `curve` stay
/// inside or on `face`.
fn curve_spans_stay_in_face(
    curve: &golf_core::geometry::SpaceCurveRef<'_>,
    mut stops: Vec<f64>,
    face: &FaceGeometry<'_>,
    low: golf_spaces::Point2,
    tolerance: f64,
) -> bool {
    if stops.len() < 2 {
        return true;
    }
    stops.sort_by(f64::total_cmp);
    let near = rounding::of(rounding::range_size(stops[0], stops[stops.len() - 1]));
    let mut unique = Vec::with_capacity(stops.len());
    for t in stops {
        if unique.last().is_none_or(|&prev| t - prev > near) {
            unique.push(t);
        }
    }
    for &t in &unique {
        if !face.holds(&curve.point(Umm(t)), low, tolerance) {
            return false;
        }
    }
    for w in unique.windows(2) {
        let mid = 0.5 * (w[0] + w[1]);
        if !face.holds(&curve.point(Umm(mid)), low, tolerance) {
            return false;
        }
    }
    true
}

/// Edge geometry summary for building `Known` stretches and boundary meeting seeds.
struct FaceEdgeGeom {
    id: PlanEdgeRef,
    curve: SpaceCurve,
    range: (f64, f64),
    tolerance: f64,
}

fn face_plan_edges(
    pf: &PlannedFace,
    part: &Part,
    planned: &PlannedBody,
) -> Result<Vec<FaceEdgeGeom>, OpError> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for c in pf.loops.iter().flatten() {
        if !seen.insert(c.edge) {
            continue;
        }
        let (curve, range, tol) = match c.edge {
            PlanEdgeRef::Kept(ek) => {
                if let Some(upd) = planned.kept_edge_updates.get(&ek) {
                    (
                        upd.space_curve.clone(),
                        (upd.geometry.range.0.0, upd.geometry.range.1.0),
                        upd.tolerance,
                    )
                } else {
                    let rec = part.edge_record(ek)?;
                    let (u0, u1) = rec.range();
                    (
                        (*rec.owned_curve_local()).clone(),
                        (u0.0, u1.0),
                        rec.tolerance(),
                    )
                }
            }
            PlanEdgeRef::New(nid) => {
                let ne = &planned.new_edges[nid];
                (
                    ne.space_curve.clone(),
                    (ne.built.range.0.0, ne.built.range.1.0),
                    ne.built.tolerance,
                )
            }
        };
        out.push(FaceEdgeGeom {
            id: c.edge,
            curve,
            range,
            tolerance: tol,
        });
    }
    Ok(out)
}

fn kept_face_edges(
    part: &Part,
    face_key: FaceKey,
    planned: &PlannedBody,
) -> Result<Vec<FaceEdgeGeom>, OpError> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for c in part.face_record(face_key)?.loops().iter().flatten() {
        let ek = match planned.absorbed_edges.get(&c.edge_key()) {
            Some(&(keep, _)) => keep,
            None => c.edge_key(),
        };
        let id = PlanEdgeRef::Kept(ek);
        if !seen.insert(id) {
            continue;
        }
        let (curve, range, tol) = if let Some(upd) = planned.kept_edge_updates.get(&ek) {
            (
                upd.space_curve.clone(),
                (upd.geometry.range.0.0, upd.geometry.range.1.0),
                upd.tolerance,
            )
        } else {
            let rec = part.edge_record(ek)?;
            let (u0, u1) = rec.range();
            (
                (*rec.owned_curve_local()).clone(),
                (u0.0, u1.0),
                rec.tolerance(),
            )
        };
        out.push(FaceEdgeGeom {
            id,
            curve,
            range,
            tolerance: tol,
        });
    }
    Ok(out)
}

/// Checks whether faces `fa` and `fb` cross away from their shared edges, or overlap when
/// coincident.
fn check_face_pair_crossing(
    fa: FaceKey,
    fb: FaceKey,
    ga: &FaceGeometry<'_>,
    gb: &FaceGeometry<'_>,
    edges_a: &[FaceEdgeGeom],
    edges_b: &[FaceEdgeGeom],
    pair_tol: f64,
) -> Result<(), OpError> {
    let reach = BOUNDARY_REACH * pair_tol;
    let ids_b: BTreeSet<PlanEdgeRef> = edges_b.iter().map(|e| e.id).collect();
    let shared_ids: BTreeSet<PlanEdgeRef> = edges_a
        .iter()
        .filter(|e| ids_b.contains(&e.id))
        .map(|e| e.id)
        .collect();

    let known: Vec<Known<'_>> = edges_a
        .iter()
        .filter(|e| shared_ids.contains(&e.id))
        .map(|e| Known {
            curve: e.curve.borrowed(),
            range: e.range,
            bounds: None,
            reach: reach.max(e.tolerance),
        })
        .collect();

    let low_a = ga.low();
    let low_b = gb.low();
    let points_cb = || {
        let mut pts = Vec::new();
        for e in edges_a {
            if shared_ids.contains(&e.id) {
                continue;
            }
            for m in intersect::curve_surface(e.curve.borrowed(), e.range, gb.surface, pair_tol) {
                for cm in m.ends() {
                    if gb.holds(&cm.point, low_b, reach) {
                        pts.push(cm.point);
                    }
                }
            }
        }
        for e in edges_b {
            if shared_ids.contains(&e.id) {
                continue;
            }
            for m in intersect::curve_surface(e.curve.borrowed(), e.range, ga.surface, pair_tol) {
                for cm in m.ends() {
                    if ga.holds(&cm.point, low_a, reach) {
                        pts.push(cm.point);
                    }
                }
            }
        }
        pts
    };

    let meeting =
        intersect::face_face_given(ga.clone(), gb.clone(), points_cb, &known, reach, pair_tol)
            .map_err(|_| OpError::RemoveFailed {
                reason: RemoveReason::TraceFailed,
                faces: vec![fa, fb],
            })?;

    match meeting {
        Meeting::Segments(segs) => {
            let shared_edges: Vec<&FaceEdgeGeom> = edges_a
                .iter()
                .filter(|e| shared_ids.contains(&e.id))
                .collect();
            let real_crossing = segs.iter().any(|seg| {
                !segment_is_point_touch(seg, pair_tol)
                    && !segment_lies_on_shared_edge(seg, &shared_edges, pair_tol)
            });
            if real_crossing {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::Crosses,
                    faces: vec![fa, fb],
                });
            }
        }
        Meeting::Coincident => {
            if coincident_faces_overlap(ga, gb, edges_a, edges_b, &shared_ids, pair_tol) {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::Crosses,
                    faces: vec![fa, fb],
                });
            }
        }
    }
    Ok(())
}

/// Whether `seg` is a degenerate point-only touch within `tolerance`.
fn segment_is_point_touch(seg: &golf_core::intersect::Segment, tolerance: f64) -> bool {
    if seg.closed {
        return false;
    }
    let span = seg.curve.span();
    if span <= tolerance {
        return true;
    }
    let at = |share: f64| seg.point(span * share);
    (at(0.) - at(1.)).length() <= tolerance
        && [0.125, 0.25, 0.375]
            .iter()
            .all(|&s| (at(s) - at(1. - s)).length() <= tolerance)
}

/// Whether `seg` lies wholly along one of `shared_edges`.
fn segment_lies_on_shared_edge(
    seg: &golf_core::intersect::Segment,
    shared_edges: &[&FaceEdgeGeom],
    tolerance: f64,
) -> bool {
    let span = seg.curve.span();
    let samples = [0.25, 0.5, 0.75].map(|s| seg.point(span * s));
    shared_edges.iter().any(|edge| {
        let edge_tol = tolerance.max(edge.tolerance);
        samples.iter().all(|p| {
            let Ok(t) = edge.curve.project(p, None) else {
                return false;
            };
            let (lo, hi) = edge.range;
            let t = match edge.curve.period() {
                Some(period) => {
                    let wrapped = lo + (t.0 - lo).rem_euclid(period);
                    if wrapped > hi && lo + period - wrapped < wrapped - hi {
                        lo
                    } else {
                        wrapped.min(hi)
                    }
                }
                None => t.0.clamp(lo, hi),
            };
            (edge.curve.point(Umm(t)) - *p).length() <= edge_tol
        })
    })
}

/// Checks whether two coincident faces have overlapping trimmed interiors.
fn coincident_faces_overlap(
    ga: &FaceGeometry<'_>,
    gb: &FaceGeometry<'_>,
    edges_a: &[FaceEdgeGeom],
    edges_b: &[FaceEdgeGeom],
    shared_ids: &BTreeSet<PlanEdgeRef>,
    tolerance: f64,
) -> bool {
    let low_a = ga.low();
    let low_b = gb.low();
    // 1. Interior point of either face strictly inside the other.
    if let Some(uv_a) = ga.domain.interior_point() {
        let p = ga.surface.point(uv_a);
        if point_strictly_inside_face(gb, low_b, p, tolerance) {
            return true;
        }
    }
    if let Some(uv_b) = gb.domain.interior_point() {
        let p = gb.surface.point(uv_b);
        if point_strictly_inside_face(ga, low_a, p, tolerance) {
            return true;
        }
    }
    // 2. Non-shared boundary points of either face strictly inside the other.
    for e in edges_a {
        if shared_ids.contains(&e.id) {
            continue;
        }
        for k in 0..=COINCIDENT_SAMPLES {
            let u = e.range.0 + (e.range.1 - e.range.0) * k as f64 / COINCIDENT_SAMPLES as f64;
            let p = e.curve.point(Umm(u));
            if point_strictly_inside_face(gb, low_b, p, tolerance) {
                return true;
            }
        }
    }
    for e in edges_b {
        if shared_ids.contains(&e.id) {
            continue;
        }
        for k in 0..=COINCIDENT_SAMPLES {
            let u = e.range.0 + (e.range.1 - e.range.0) * k as f64 / COINCIDENT_SAMPLES as f64;
            let p = e.curve.point(Umm(u));
            if point_strictly_inside_face(ga, low_a, p, tolerance) {
                return true;
            }
        }
    }
    false
}

/// Whether `point` lies strictly inside `geom`'s trimmed area (not outside and not on its boundary
/// within `tolerance`).
fn point_strictly_inside_face(
    geom: &FaceGeometry<'_>,
    low: golf_spaces::Point2,
    point: Point3,
    tolerance: f64,
) -> bool {
    let Ok(mut uv) = geom.surface.project(&point, None) else {
        return false;
    };
    if (geom.surface.point(uv) - point).length() > tolerance {
        return false;
    }
    let periods = geom.surface.as_geometry().periods();
    for (axis, period) in periods.into_iter().enumerate() {
        if let Some(period) = period {
            uv.0[axis] = low[axis] + (uv.0[axis] - low[axis]).rem_euclid(period);
        }
    }
    // Convert spatial tolerance to parameter tolerance using local surface speed.
    let [du, dv] = geom.surface.as_geometry().derivatives(uv);
    let speed = du.length().min(dv.length());
    let uv_tol = if speed > rounding::of(1.) {
        tolerance / speed
    } else {
        tolerance
    };
    geom.domain.locate(uv, uv_tol) == Location::Inside
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Line;
    use golf_core::geometry::Plane;
    use golf_spaces::Rigid;

    use super::*;

    #[test]
    fn fit_pcurve_for_face_refuses_not_extended_when_fit_error_exceeds_bound() {
        const TOL: f64 = 1e-6;
        const OFF_SURFACE_Z: f64 = 0.05;

        let (part, _) = crate::cuboid(10., 10., 10.).expect("cuboid builds");
        let face_key = part.faces().next().expect("face").0;
        let surf = PreparedSurface {
            surface: Placed::new(Surface::Plane(Plane), Rigid::IDENTITY),
            shift: [0., 0.],
            replaced: false,
            same_sense: true,
            tolerance: TOL,
        };

        // Curve lying on the plane succeeds within bound.
        let (on_line, on_iso) =
            Line::between(&Point3::new(0., 0., 0.), &Point3::new(10., 0., 0.)).expect("on line");
        let on_len = on_line.length();
        let on_curve = SpaceCurve::Free(Arc::new(Placed::new(
            Curve::Line(on_line),
            Rigid::new(on_iso).expect("rigid"),
        )));
        fit_pcurve_for_face(&surf, &on_curve, (Umm(0.), Umm(on_len)), TOL, TOL, face_key)
            .expect("on-surface curve fits within tolerance");

        // Curve lifted off the plane projects cleanly in `pcurve_over` with `error == 0.05 > tol`,
        // which `fit_pcurve_for_face` must refuse as `NotExtended` naming `face_key`.
        let (off_line, off_iso) = Line::between(
            &Point3::new(0., 0., OFF_SURFACE_Z),
            &Point3::new(10., 0., OFF_SURFACE_Z),
        )
        .expect("off line");
        let off_len = off_line.length();
        let off_curve = SpaceCurve::Free(Arc::new(Placed::new(
            Curve::Line(off_line),
            Rigid::new(off_iso).expect("rigid"),
        )));
        // Confirm `pcurve_over` itself succeeds with an error exceeding `TOL`, so the refusal
        // below exercises the explicit error-bound check rather than a projection failure.
        let (_, raw_error) = pcurve_over(
            &surf.surface,
            &off_curve,
            (Umm(0.), Umm(off_len)),
            TOL,
            Uncertainty {
                curve: TOL,
                surface: TOL,
            },
        )
        .expect("pcurve_over projects the offset line cleanly");
        assert!(
            (raw_error - OFF_SURFACE_Z).abs() <= TOL && raw_error > TOL,
            "expected pcurve_over error ~{OFF_SURFACE_Z} > {TOL}, got {raw_error}"
        );
        let err = fit_pcurve_for_face(
            &surf,
            &off_curve,
            (Umm(0.), Umm(off_len)),
            TOL,
            TOL,
            face_key,
        )
        .expect_err("off-surface curve exceeding fit bound must refuse");
        assert_eq!(
            err,
            OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: vec![face_key],
            }
        );
    }

    #[test]
    fn partition_group_whole_new_region_ownership_filters_members_and_requires_unique_owner() {
        use golf_spaces::Isometry3;

        use crate::remove::edges::BuiltBranchCurve;
        use crate::remove::surfaces::NeighbourSurfaces;

        const TOL: f64 = 1e-6;

        // Build one solid with three coplanar top faces at `z = 10` (`x in [0, 9]`, `[11, 19]`,
        // `[21, 30]`) by cutting two grooves across a 30x10x10 block.
        let (mut part, _) = crate::cuboid(30., 10., 10.).expect("base block");
        let (mut cut1, _) = crate::cuboid(2., 12., 3.).expect("cut 1");
        cut1.edit(|op| op.move_by(&Isometry3::from_translation(Point3::new(9., -1., 8.))))
            .expect("move cut 1");
        let (mut cut2, _) = crate::cuboid(2., 12., 3.).expect("cut 2");
        cut2.edit(|op| op.move_by(&Isometry3::from_translation(Point3::new(19., -1., 8.))))
            .expect("move cut 2");
        crate::boolean(&mut part, &cut1, crate::BooleanOp::Cut).expect("cut groove 1");
        crate::boolean(&mut part, &cut2, crate::BooleanOp::Cut).expect("cut groove 2");

        let mut top_faces: Vec<(f64, FaceKey)> = Vec::new();
        let mut non_top_faces: Vec<FaceKey> = Vec::new();
        let all_face_keys: Vec<FaceKey> = part.faces().map(|(fk, _)| fk).collect();
        for fk in all_face_keys {
            let face = part.face(fk).expect("face");
            let geom = face.parametric_geometry_local().expect("face geom");
            let uv = geom.domain.interior_point().expect("interior");
            let pt = geom.surface.point(uv);
            let n = geom.surface.normal(uv) * if face.same_sense() { 1. } else { -1. };
            if (pt.z - 10.).abs() < 1e-4 && n.z > 0.99 {
                top_faces.push((pt.x, fk));
            } else {
                non_top_faces.push(fk);
            }
        }
        top_faces.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(top_faces.len(), 3, "expected 3 coplanar top faces");
        let (f1, f2, f3) = (top_faces[0].1, top_faces[1].1, top_faces[2].1);
        non_top_faces.sort();
        let f_other = non_top_faces[0];
        assert!(
            f_other < f2,
            "need a foreign-group face with lower key than f2 ({f_other:?} vs {f2:?})"
        );

        let rep = f1;
        let rep_surfaces =
            NeighbourSurfaces::new(&part, BTreeMap::from([(rep, TOL)])).expect("rep surface");
        let rep_surf = rep_surfaces.base(rep).expect("rep base").clone();

        // Helper building a 4-edge CCW rectangular loop on `rep_surf` (`z = 10`).
        let make_rect_new_edges = |corners: [Point3; 4],
                                   base_id: usize,
                                   new_edges: &mut Vec<NewEdgePlan>|
         -> Vec<PlannedLoopCoedge> {
            let mut loop_coedges = Vec::with_capacity(4);
            for i in 0..4 {
                let a = corners[i];
                let b = corners[(i + 1) % 4];
                let (line, iso) = Line::between(&a, &b).expect("rect edge");
                let len = line.length();
                let rigid = Rigid::new(iso).expect("rigid");
                let space_curve = SpaceCurve::Free(Arc::new(Placed::new(Curve::Line(line), rigid)));
                let range = (Umm(0.), Umm(len));
                let pcurve = fit_pcurve_for_face(&rep_surf, &space_curve, range, TOL, TOL, rep)
                    .expect("fit rect pcurve");
                let nid = base_id + i;
                new_edges.push(NewEdgePlan {
                    faces: [rep, f_other],
                    start: PlanVertex::New(nid),
                    end: PlanVertex::New(base_id + (i + 1) % 4),
                    built: BuiltBranchCurve {
                        curve: Curve::Line(line),
                        isometry: rigid,
                        range,
                        pcurves: [pcurve.clone(), pcurve.clone()],
                        tolerance: TOL,
                    },
                    space_curve,
                });
                loop_coedges.push(PlannedLoopCoedge {
                    edge: PlanEdgeRef::New(nid),
                    reversed: false,
                    start: PlanVertex::New(nid),
                    end: PlanVertex::New(base_id + (i + 1) % 4),
                    pcurve,
                    range,
                });
            }
            loop_coedges
        };

        // Build Loop 0 from `f1`'s actual kept boundary coedges so region 0 is owned by `f1`.
        let mut kept_coedge_sources: BTreeMap<(EdgeKey, bool), Vec<(FaceKey, Coedge)>> =
            BTreeMap::new();
        let mut loop0 = Vec::new();
        let f1_outer = &part.face_record(f1).expect("f1").loops()[0];
        for raw_coedge in f1_outer {
            let coedge = raw_coedge.without_handle();
            let ek = coedge.edge;
            let rec = part.edge_record(ek).expect("edge record");
            let [v0, v1] = rec.ends();
            let (s_vk, e_vk) = if coedge.reversed { (v1, v0) } else { (v0, v1) };
            let range = rec.range();
            let pcurve =
                kept_coedge_pcurve(f1, rep, &rep_surf, &coedge, rec, TOL).expect("kept pcurve");
            kept_coedge_sources
                .entry((ek, coedge.reversed))
                .or_default()
                .push((f1, coedge.clone()));
            loop0.push(PlannedLoopCoedge {
                edge: PlanEdgeRef::Kept(ek),
                reversed: coedge.reversed,
                start: PlanVertex::Existing(s_vk),
                end: PlanVertex::Existing(e_vk),
                pcurve,
                range,
            });
        }

        let make_openings = |members: &[FaceKey]| {
            let reaches: BTreeMap<FaceKey, f64> = members.iter().map(|&m| (m, TOL)).collect();
            let mut group_of = BTreeMap::new();
            for &m in members {
                group_of.insert(m, rep);
            }
            let mut group_members = BTreeMap::new();
            group_members.insert(rep, members.to_vec());
            BodyOpenings {
                removed: BTreeSet::new(),
                openings: Vec::new(),
                neighbour_loops: BTreeMap::new(),
                group_of,
                group_members,
                surfaces: NeighbourSurfaces::new(&part, reaches).expect("surfaces"),
                group_internal_edges: BTreeSet::new(),
            }
        };

        let kept_edge_updates = BTreeMap::new();

        // Case A: a whole-new region covering both `f2` and `f3` (`from_interior` finds 2 members)
        // must refuse with `WouldShrink`.
        {
            let mut members = vec![f1, f2, f3];
            members.sort();
            let mut new_edges = Vec::new();
            let loop1 = make_rect_new_edges(
                [
                    Point3::new(11., 0., 10.),
                    Point3::new(30., 0., 10.),
                    Point3::new(30., 10., 10.),
                    Point3::new(11., 10., 10.),
                ],
                0,
                &mut new_edges,
            );
            let mut openings = make_openings(&members);
            let evidence = BTreeMap::new();
            let ctx = GroupPartitionContext {
                kept_coedge_sources: &kept_coedge_sources,
                kept_edge_updates: &kept_edge_updates,
                new_edges: &new_edges,
                whole_loop_edge_evidence: &evidence,
                tolerance: TOL,
            };
            let err = partition_group_into_planned_faces(
                &part,
                &mut openings,
                rep,
                &members,
                &rep_surf,
                vec![loop0.clone(), loop1],
                &ctx,
            )
            .err()
            .expect("whole-new region enclosing two members must refuse");
            assert!(
                matches!(
                    err,
                    OpError::RemoveFailed {
                        reason: RemoveReason::WouldShrink,
                        ..
                    }
                ),
                "expected WouldShrink, got {err:?}"
            );
        }

        // Case B: a whole-new region outside original interiors falls back to `from_cycle`; a
        // foreign face (`f_other < f2`) in `whole_loop_edge_evidence` must be filtered out so
        // `f2` is chosen as the sole owner (and not `f_other`).
        {
            let mut members = vec![f1, f2];
            members.sort();
            let mut new_edges = Vec::new();
            let loop1 = make_rect_new_edges(
                [
                    Point3::new(100., 0., 10.),
                    Point3::new(110., 0., 10.),
                    Point3::new(110., 10., 10.),
                    Point3::new(100., 10., 10.),
                ],
                0,
                &mut new_edges,
            );
            let mut openings = make_openings(&members);
            let mut evidence = BTreeMap::new();
            evidence.insert((rep, 0), BTreeSet::from([f_other, f2]));
            let ctx = GroupPartitionContext {
                kept_coedge_sources: &kept_coedge_sources,
                kept_edge_updates: &kept_edge_updates,
                new_edges: &new_edges,
                whole_loop_edge_evidence: &evidence,
                tolerance: TOL,
            };
            let planned = partition_group_into_planned_faces(
                &part,
                &mut openings,
                rep,
                &members,
                &rep_surf,
                vec![loop0.clone(), loop1],
                &ctx,
            )
            .expect("foreign-group face in evidence must be filtered out leaving f2");
            assert_eq!(planned.len(), 2);
            assert_eq!(planned[0].rep, f1);
            assert_eq!(
                planned[1].rep, f2,
                "foreign face {f_other:?} must not become the region survivor"
            );
            assert_eq!(planned[1].members, vec![f2]);
        }

        // Case C: when `whole_loop_edge_evidence` names two members of the group (`f2` and `f3`)
        // on one whole-new region, `from_cycle.len() != 1` must refuse with `WouldShrink`.
        {
            let mut members = vec![f1, f2, f3];
            members.sort();
            let mut new_edges = Vec::new();
            let loop1 = make_rect_new_edges(
                [
                    Point3::new(100., 0., 10.),
                    Point3::new(110., 0., 10.),
                    Point3::new(110., 10., 10.),
                    Point3::new(100., 10., 10.),
                ],
                0,
                &mut new_edges,
            );
            let mut openings = make_openings(&members);
            let mut evidence = BTreeMap::new();
            evidence.insert((rep, 0), BTreeSet::from([f2, f3]));
            let ctx = GroupPartitionContext {
                kept_coedge_sources: &kept_coedge_sources,
                kept_edge_updates: &kept_edge_updates,
                new_edges: &new_edges,
                whole_loop_edge_evidence: &evidence,
                tolerance: TOL,
            };
            let err = partition_group_into_planned_faces(
                &part,
                &mut openings,
                rep,
                &members,
                &rep_surf,
                vec![loop0, loop1],
                &ctx,
            )
            .err()
            .expect("whole-new region with two member faces in evidence must refuse");
            assert!(
                matches!(
                    err,
                    OpError::RemoveFailed {
                        reason: RemoveReason::WouldShrink,
                        ..
                    }
                ),
                "expected WouldShrink, got {err:?}"
            );
        }
    }
}
