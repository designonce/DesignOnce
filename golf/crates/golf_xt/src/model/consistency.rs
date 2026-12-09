/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Measures of how well a model's geometry agrees with its topology: distances from vertices
//! and edge samples to the curves and surfaces they should lie on, closed loops, the fins each
//! edge has, and the signs of face areas and solid volumes.
//!
//! Face areas and flux come from Green's theorem on the face's loops mapped into its surface's
//! parameter plane: `integral over D of g du dv = -(loop integral of H du)`, with
//! `H(u, v) = integral of g dv` from a reference `v`. On a surface periodic in `u`, `H` is
//! periodic and loops may wrap; a degenerate boundary (a pole) inside the face adds the integral
//! along it, found from how often the loops wrap. A face's area is negative when its loops do
//! not run with the face on their left seen from the side its normal points to. A closed solid's
//! volume, a third of the flux of `x - origin` through its faces, is negative when its face
//! normals point inwards.
//!
//! On a surface periodic in both directions (a torus, a spun circle), the loops are integrated
//! along the direction they wrap in. Two loops that wrap around the surface bound a band, and
//! the band on their left is taken whichever period each loop's projection fell in; two such
//! loops along the same curve bound the whole surface. Such a face's area is therefore
//! positive by construction; its orientation shows only in the volume of its solid.

use std::collections::HashSet;

use crate::model::Body;
use crate::model::BodyId;
use crate::model::BodyType;
use crate::model::CurveId;
use crate::model::EdgeId;
use crate::model::FaceId;
use crate::model::FinId;
use crate::model::LoopId;
use crate::model::Model;
use crate::model::Sense;
use crate::model::SurfaceId;
use crate::model::VertexId;
use crate::model::eval::EvalError;
use crate::model::eval::MAX_DEPTH;
use crate::model::eval::SurfaceDomain;
use crate::model::geometry::CurveKind;
use crate::model::nurbs::Knots;
use crate::model::vec;
use crate::model::vec::Vec3;

/// How densely the checks sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckOptions {
    /// Points measured along each edge, between its ends.
    pub edge_samples: usize,
    /// Baseline subdivisions per edge in the loop integrals for areas and volumes.
    pub integral_samples: usize,
    /// Whether to compute face areas and body volumes.
    pub volumes: bool,
    /// When to stop measuring: entities not reached by then are left out and the report says
    /// so. For runs over many files; a report cut short depends on the machine's speed.
    pub deadline: Option<std::time::Instant>,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self {
            edge_samples: 7,
            integral_samples: 24,
            volumes: true,
            deadline: None,
        }
    }
}

/// What a distance was measured between.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Measure {
    /// A vertex's point and the curve of an edge at it (or a tolerant edge's fin curve).
    VertexOnCurve,
    /// A vertex's point and the surface of a face around it.
    VertexOnSurface,
    /// A point of an edge's curve and the surface of a face on either side.
    EdgeOnSurface,
    /// A point of one fin curve of a tolerant edge and another fin's curve.
    FinCurves,
    /// An intersection's chart point and one of its two surfaces.
    ChartOnSurface,
}

/// The entity a [`Measurement`] or [`Failure`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Entity {
    /// A vertex, for [`VertexOnCurve`](Measure::VertexOnCurve) and
    /// [`VertexOnSurface`](Measure::VertexOnSurface).
    Vertex(VertexId),
    /// An edge, for [`EdgeOnSurface`](Measure::EdgeOnSurface).
    Edge(EdgeId),
    /// A fin of a tolerant edge, for [`FinCurves`](Measure::FinCurves).
    Fin(FinId),
    /// An intersection curve, for [`ChartOnSurface`](Measure::ChartOnSurface).
    Curve(CurveId),
}

/// One distance, in metres, with the tolerance it is held to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    /// What was measured.
    pub measure: Measure,
    /// The vertex, edge, fin or intersection curve measured.
    pub entity: Entity,
    /// The curve measured against: the edge's or fin's curve, the other fin's curve, or the
    /// intersection curve; `None` for [`VertexOnSurface`](Measure::VertexOnSurface).
    pub curve: Option<CurveId>,
    /// The surface measured against; `None` for [`VertexOnCurve`](Measure::VertexOnCurve) and
    /// [`FinCurves`](Measure::FinCurves).
    pub surface: Option<SurfaceId>,
    /// The distance found, in metres.
    pub distance: f64,
    /// The bound the distance is held to, in metres: the vertex's or edge's tolerance, else the
    /// model's [`precision`](Model::precision).
    pub tolerance: f64,
}

impl Measurement {
    /// Whether the distance is at most the tolerance.
    pub fn within(&self) -> bool {
        self.distance <= self.tolerance
    }
}

/// A measurement that could not be made.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    /// What was to be measured.
    pub measure: Measure,
    /// The vertex, edge, fin or intersection curve whose measurement failed.
    pub entity: Entity,
    /// Why evaluation or projection failed.
    pub error: EvalError,
}

/// Areas and volume of one body.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyCheck {
    /// The body checked.
    pub body: BodyId,
    /// The body's type.
    pub body_type: BodyType,
    /// Whether the body is a solid whose every edge has two fins.
    pub closed: bool,
    /// The number of faces of the body.
    pub faces: usize,
    /// Each face's area, in square metres, or why it could not be found.
    pub face_areas: Vec<(FaceId, Result<f64, AreaError>)>,
    /// The volume, in cubic metres: a third of the flux through every face. `None` when the
    /// body is not [`closed`](Self::closed) or a face's flux could not be found.
    pub volume: Option<f64>,
}

/// Why a face's area could not be found.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum AreaError {
    /// The face, or the surface it names, is not in the model.
    #[error("the face has no surface")]
    NoSurface,
    /// A fin of a loop has no edge, or its edge has no curve and the fin no curve of its own.
    #[error("an edge has neither a curve nor a fin curve on the face's surface")]
    NoBoundary,
    /// The loops wrap around a periodic direction of the surface in a way the integral does
    /// not handle.
    #[error("the loops wrap around the surface in a way the integral does not handle")]
    Wrapping,
    /// The face has no loops, and its surface is not closed in both directions.
    #[error("the face has no loops and its surface is not closed")]
    Unbounded,
    /// The surface or a boundary curve could not be evaluated: any [`EvalError`].
    #[error(transparent)]
    Eval(#[from] EvalError),
}

/// Everything [`check`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Every distance measured.
    pub measurements: Vec<Measurement>,
    /// Every measurement that could not be made.
    pub failures: Vec<Failure>,
    /// The number of loops checked: every loop in the model.
    pub loops: usize,
    /// Loops in which a fin's end vertex is not the next fin's start vertex.
    pub open_loops: Vec<LoopId>,
    /// The number of edges checked for their fins: every edge of every body, each counted once.
    pub edges: usize,
    /// Edges whose fins do not suit their body's type: a solid's edge needs two fins of opposite
    /// senses, a sheet's one or two, a wire's none.
    pub wrong_fins: Vec<EdgeId>,
    /// The number of intersection chart segments whose chord runs with the tangent
    /// `n1 x n2` of the two surfaces' normals.
    pub chart_segments_forward: usize,
    /// The number of intersection chart segments whose chord runs against the tangent
    /// `n1 x n2`.
    pub chart_segments_backward: usize,
    /// The number of trimmed fin curves of tolerant edges whose `point_1` is nearer their fin's
    /// start vertex than its end vertex.
    pub fin_curves_with_fin: usize,
    /// The number of trimmed fin curves of tolerant edges whose `point_1` is nearer their fin's
    /// end vertex.
    pub fin_curves_against_fin: usize,
    /// The areas and volume of each body, when [`CheckOptions::volumes`] is set.
    pub bodies: Vec<BodyCheck>,
    /// Whether the deadline stopped the checks before every entity was measured.
    pub cut_short: bool,
}

/// Measures the model; see the module documentation.
pub fn check(model: &Model<'_>, options: &CheckOptions) -> Report {
    let mut report = Report::default();
    let precision = model.precision();
    let late = || late(options);
    check_loops(model, &mut report);
    check_fins(model, &mut report);
    for edge in model.edges() {
        if late() {
            report.cut_short = true;
            return report;
        }
        check_edge(model, edge.id, options, precision, &mut report);
    }
    for face in model.faces() {
        if late() {
            report.cut_short = true;
            return report;
        }
        check_face_vertices(model, face.id, options, precision, &mut report);
    }
    for curve in model.curves() {
        if late() {
            report.cut_short = true;
            return report;
        }
        if matches!(curve.kind, CurveKind::Intersection(_)) {
            check_chart(model, curve.id, precision, &mut report);
        }
    }
    if options.volumes {
        for body in model.bodies() {
            if late() {
                report.cut_short = true;
                return report;
            }
            let check = check_body(model, body, options);
            report.bodies.push(check);
            report.cut_short |= late();
        }
    }
    report
}

/// Whether the options' deadline has passed.
fn late(options: &CheckOptions) -> bool {
    options
        .deadline
        .is_some_and(|d| std::time::Instant::now() > d)
}

fn check_loops(model: &Model<'_>, report: &mut Report) {
    for l in model.loops() {
        report.loops += 1;
        let open = l.fins.iter().any(|&f| {
            let Some(fin) = model.fin(f) else {
                return true;
            };
            let Some(next) = fin.forward else {
                return true;
            };
            model.fin_start(next) != fin.vertex
        });
        if open {
            report.open_loops.push(l.id);
        }
    }
}

fn check_fins(model: &Model<'_>, report: &mut Report) {
    let mut seen = HashSet::new();
    for body in model.bodies() {
        for &e in &body.edges {
            if !seen.insert(e) {
                continue;
            }
            report.edges += 1;
            let fins: Vec<Sense> = model.edge_fins(e).map(|f| f.sense).collect();
            let opposite = |f: &[Sense]| f.len() == 2 && f[0] != f[1];
            let ok = match body.body_type {
                BodyType::Solid => opposite(&fins),
                BodyType::Sheet => fins.len() == 1 || opposite(&fins),
                BodyType::Wire => fins.is_empty(),
                BodyType::General | BodyType::Other(_) => true,
            };
            if !ok {
                report.wrong_fins.push(e);
            }
        }
    }
}

/// The parameters of `n` points strictly between an edge's ends, in the edge's direction.
fn interior(start: f64, end: f64, n: usize) -> impl Iterator<Item = f64> {
    (1..=n).map(move |k| start + (end - start) * k as f64 / (n + 1) as f64)
}

fn check_edge(
    model: &Model<'_>,
    edge: EdgeId,
    options: &CheckOptions,
    precision: f64,
    report: &mut Report,
) {
    let Some(e) = model.edge(edge) else { return };
    let tolerance = e.tolerance.unwrap_or(precision);
    let fins: Vec<&crate::model::Fin> = model.edge_fins(edge).collect();
    let Some(curve) = e.curve else {
        check_fin_curves(model, edge, &fins, tolerance, options, precision, report);
        return;
    };
    // The vertices on the curve.
    for v in [e.start, e.end].into_iter().flatten() {
        measure_vertex_on_curve(model, v, curve, precision, report);
    }
    let bounds = match model.edge_bounds(edge) {
        Ok(b) => b,
        Err(error) => {
            report.failures.push(Failure {
                measure: Measure::EdgeOnSurface,
                entity: Entity::Edge(edge),
                error,
            });
            return;
        }
    };
    let points: Vec<Result<Vec3, EvalError>> =
        interior(bounds.start, bounds.end, options.edge_samples)
            .map(|t| model.curve_eval(curve, t).map(|c| c.point))
            .collect();
    let surfaces = crate::model::topology::unique(
        fins.iter()
            .filter_map(|f| model.fin_face(f.id))
            .filter_map(|f| model.face(f)?.surface),
    );
    for surface in surfaces {
        let mut hint = None;
        for p in &points {
            if late(options) {
                report.cut_short = true;
                return;
            }
            let p = match p {
                Ok(p) => *p,
                Err(error) => {
                    report.failures.push(Failure {
                        measure: Measure::EdgeOnSurface,
                        entity: Entity::Edge(edge),
                        error: error.clone(),
                    });
                    continue;
                }
            };
            match project_surface(model, surface, p, hint, tolerance) {
                Ok((uv, distance)) => {
                    hint = Some(uv);
                    report.measurements.push(Measurement {
                        measure: Measure::EdgeOnSurface,
                        entity: Entity::Edge(edge),
                        curve: Some(curve),
                        surface: Some(surface),
                        distance,
                        tolerance,
                    });
                }
                Err(error) => report.failures.push(Failure {
                    measure: Measure::EdgeOnSurface,
                    entity: Entity::Edge(edge),
                    error,
                }),
            }
        }
    }
}

/// Projects `p` onto a surface, from `hint` when given; a distance beyond `tolerance` is
/// checked again from the surface's samples, so a poor start cannot report a false distance.
fn project_surface(
    model: &Model<'_>,
    surface: SurfaceId,
    p: Vec3,
    hint: Option<[f64; 2]>,
    tolerance: f64,
) -> Result<([f64; 2], f64), EvalError> {
    let first = model.surface_project(surface, p, hint);
    if let Ok(found) = &first
        && (found.distance <= tolerance || hint.is_none())
    {
        return Ok(([found.u, found.v], found.distance));
    }
    let again = model.surface_project(surface, p, None)?;
    match first {
        Ok(found) if found.distance < again.distance => Ok(([found.u, found.v], found.distance)),
        _ => Ok(([again.u, again.v], again.distance)),
    }
}

fn measure_vertex_on_curve(
    model: &Model<'_>,
    v: VertexId,
    curve: CurveId,
    precision: f64,
    report: &mut Report,
) {
    let Some(vertex) = model.vertex(v) else {
        return;
    };
    let Some(point) = vertex.point else { return };
    let tolerance = vertex.tolerance.unwrap_or(precision);
    match model.curve_project(curve, point, None) {
        Ok(found) => report.measurements.push(Measurement {
            measure: Measure::VertexOnCurve,
            entity: Entity::Vertex(v),
            curve: Some(curve),
            surface: None,
            distance: found.distance,
            tolerance,
        }),
        Err(error) => report.failures.push(Failure {
            measure: Measure::VertexOnCurve,
            entity: Entity::Vertex(v),
            error,
        }),
    }
}

/// For a tolerant edge: each fin curve near the vertices and near the other fins' curves.
fn check_fin_curves(
    model: &Model<'_>,
    edge: EdgeId,
    fins: &[&crate::model::Fin],
    tolerance: f64,
    options: &CheckOptions,
    precision: f64,
    report: &mut Report,
) {
    let Some(e) = model.edge(edge) else { return };
    let curves: Vec<(FinId, CurveId)> =
        fins.iter().filter_map(|f| Some((f.id, f.curve?))).collect();
    for &(fin, curve) in &curves {
        for v in [e.start, e.end].into_iter().flatten() {
            measure_vertex_on_curve(model, v, curve, precision, report);
        }
        if let Some(CurveKind::Trimmed(tc)) = model.curve(curve).map(|c| &c.kind) {
            let start = model.fin_start(fin).and_then(|v| model.vertex(v)?.point);
            let end = model.fin(fin).and_then(|f| model.vertex(f.vertex?)?.point);
            if let (Some(s), Some(en)) = (start, end) {
                if vec::dist(tc.point_1, s) <= vec::dist(tc.point_1, en) {
                    report.fin_curves_with_fin += 1;
                } else {
                    report.fin_curves_against_fin += 1;
                }
            }
        }
        let Ok(domain) = model.curve_domain(curve) else {
            continue;
        };
        let [lo, hi] = domain.range;
        let samples: Vec<Vec3> = interior(lo, hi, options.edge_samples)
            .filter_map(|t| model.curve_eval(curve, t).ok())
            .map(|c| c.point)
            .collect();
        for &(other_fin, other) in &curves {
            if other_fin == fin {
                continue;
            }
            for &p in &samples {
                if late(options) {
                    report.cut_short = true;
                    return;
                }
                match model.curve_project(other, p, None) {
                    Ok(found) => report.measurements.push(Measurement {
                        measure: Measure::FinCurves,
                        entity: Entity::Fin(fin),
                        curve: Some(other),
                        surface: None,
                        distance: found.distance,
                        tolerance,
                    }),
                    Err(error) => report.failures.push(Failure {
                        measure: Measure::FinCurves,
                        entity: Entity::Fin(fin),
                        error,
                    }),
                }
            }
        }
    }
}

fn check_face_vertices(
    model: &Model<'_>,
    face: FaceId,
    options: &CheckOptions,
    precision: f64,
    report: &mut Report,
) {
    let Some(surface) = model.face(face).and_then(|f| f.surface) else {
        return;
    };
    for v in model.face_vertices(face) {
        if late(options) {
            report.cut_short = true;
            return;
        }
        let Some(vertex) = model.vertex(v) else {
            continue;
        };
        let Some(point) = vertex.point else { continue };
        let tolerance = vertex.tolerance.unwrap_or(precision);
        match project_surface(model, surface, point, None, tolerance) {
            Ok((_, distance)) => report.measurements.push(Measurement {
                measure: Measure::VertexOnSurface,
                entity: Entity::Vertex(v),
                curve: None,
                surface: Some(surface),
                distance,
                tolerance,
            }),
            Err(error) => report.failures.push(Failure {
                measure: Measure::VertexOnSurface,
                entity: Entity::Vertex(v),
                error,
            }),
        }
    }
}

fn check_chart(model: &Model<'_>, curve: CurveId, precision: f64, report: &mut Report) {
    let fit = match model.chart_fit(curve, 0) {
        Ok(fit) => fit,
        Err(error) => {
            report.failures.push(Failure {
                measure: Measure::ChartOnSurface,
                entity: Entity::Curve(curve),
                error,
            });
            return;
        }
    };
    for (k, side) in fit.sides.iter().enumerate() {
        let surface = match *side {
            crate::model::intersection::Side::Surface(s) => s,
            crate::model::intersection::Side::BlendBoundary { blend, .. } => blend,
        };
        for d in &fit.distances {
            report.measurements.push(Measurement {
                measure: Measure::ChartOnSurface,
                entity: Entity::Curve(curve),
                curve: Some(curve),
                surface: Some(surface),
                distance: d[k],
                tolerance: precision,
            });
        }
    }
    for i in 0..fit.points.len().saturating_sub(1) {
        if !fit.tangent_from_normals[i] {
            continue;
        }
        let chord = vec::sub(fit.points[i + 1], fit.points[i]);
        if vec::dot(chord, fit.tangents[i]) >= 0.0 {
            report.chart_segments_forward += 1;
        } else {
            report.chart_segments_backward += 1;
        }
    }
}

fn check_body(model: &Model<'_>, b: &Body, options: &CheckOptions) -> BodyCheck {
    let closed = b.body_type == BodyType::Solid
        && !b.faces.is_empty()
        && b.edges.iter().all(|&e| model.edge_fins(e).count() == 2);
    let points: Vec<Vec3> = b
        .vertices
        .iter()
        .filter_map(|&v| model.vertex(v)?.point)
        .collect();
    let origin = if points.is_empty() {
        [0.0; 3]
    } else {
        vec::scale(
            points.iter().fold([0.0; 3], |a, &p| vec::add(a, p)),
            1.0 / points.len() as f64,
        )
    };
    let mut face_areas = Vec::with_capacity(b.faces.len());
    let mut flux = Some(0.0);
    for &f in &b.faces {
        if late(options) {
            flux = None;
            break;
        }
        let result = face_integrals(model, f, origin, options.integral_samples);
        match &result {
            Ok(i) => flux = flux.map(|x| x + i.flux),
            Err(_) => flux = None,
        }
        face_areas.push((f, result.map(|i| i.area)));
    }
    BodyCheck {
        body: b.id,
        body_type: b.body_type,
        closed,
        faces: b.faces.len(),
        face_areas,
        volume: if closed { flux.map(|x| x / 3.0) } else { None },
    }
}

/// A face's area and the flux of `x - origin` through it along its normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceIntegrals {
    /// The area, in square metres; negative when the loops run the wrong way round the face.
    pub area: f64,
    /// The flux of `x - origin` through the face along its normal, in cubic metres.
    pub flux: f64,
}

/// How a uv point lies on a degenerate boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pole {
    None,
    ULo,
    UHi,
    VLo,
    VHi,
}

/// The area of a face and the flux of `x - origin` through it, by Green's theorem; see the
/// module documentation.
pub fn face_integrals(
    model: &Model<'_>,
    face: FaceId,
    origin: Vec3,
    samples: usize,
) -> Result<FaceIntegrals, AreaError> {
    let f = model.face(face).ok_or(AreaError::NoSurface)?;
    let surface = f.surface.ok_or(AreaError::NoSurface)?;
    let surface_sense = model.surface(surface).ok_or(AreaError::NoSurface)?.sense;
    let s = f.sense.times(surface_sense).sign();
    let domain = model.surface_domain(surface)?;
    let integrand = |u: f64, v: f64| -> Result<[f64; 2], EvalError> {
        let p = model.surface_eval(surface, u, v)?;
        let n = vec::cross(p.du, p.dv);
        Ok([vec::norm(n), vec::dot(vec::sub(p.point, origin), n)])
    };
    let mut paths: Vec<Vec<[f64; 2]>> = Vec::new();
    for &l in &f.loops {
        let Some(lp) = model.loop_(l) else { continue };
        if lp.fins.is_empty() {
            continue;
        }
        let mut path = loop_path(model, &lp.fins, surface, &domain, samples)?;
        if s < 0.0 {
            path.reverse();
        }
        paths.push(fix_poles(path, &domain));
    }
    let turns = |sum: f64, period: Option<f64>| match period {
        Some(p) => (sum / p).round(),
        None => 0.0,
    };
    let winding =
        |path: &[[f64; 2]], k: usize| -> f64 { path.windows(2).map(|w| w[1][k] - w[0][k]).sum() };
    let wraps = |k: usize, period: Option<f64>| {
        paths
            .iter()
            .any(|path| turns(winding(path, k), period) != 0.0)
    };
    // Integrate in v (H du) unless only v is periodic, or both are and the loops wrap only in v.
    let in_v = match (domain.u_period, domain.v_period) {
        (None, Some(_)) => false,
        (Some(_), Some(_)) => !(wraps(1, domain.v_period) && !wraps(0, domain.u_period)),
        _ => true,
    };
    if !in_v {
        // Swapping u and v reverses the plane's orientation; reversing the paths restores the
        // face on their left.
        for path in &mut paths {
            path.reverse();
        }
    }
    // Swap roles so that `a` is the coordinate integrated along the loops and `b` the one H
    // integrates over.
    let (a_period, b_period, b_range, b_degenerate) = if in_v {
        (
            domain.u_period,
            domain.v_period,
            domain.v,
            domain.v_degenerate,
        )
    } else {
        (
            domain.v_period,
            domain.u_period,
            domain.u,
            domain.u_degenerate,
        )
    };
    let swap = |p: [f64; 2]| if in_v { p } else { [p[1], p[0]] };
    let (ai, bi) = if in_v { (0, 1) } else { (1, 0) };
    if paths
        .iter()
        .any(|path| turns(winding(path, bi), b_period) != 0.0)
    {
        return Err(AreaError::Wrapping);
    }
    if let Some(period) = b_period {
        // The band left of the loops that wrap in `a`: each loop running backwards in `a` lies
        // above the first loop running forwards, within one period, and each other loop running
        // forwards lies at or above it.
        let mean_b =
            |path: &[[f64; 2]]| path.iter().map(|q| q[bi]).sum::<f64>() / path.len().max(1) as f64;
        let first = paths
            .iter()
            .find(|path| turns(winding(path, ai), a_period) > 0.0)
            .map(|path| mean_b(path));
        // Loops this close to one another, relative to the period, run along the same curve.
        const SAME: f64 = 1e-9;
        if let Some(b0) = first {
            for path in &mut paths {
                let w = turns(winding(path, ai), a_period);
                let m = mean_b(path);
                let k = if w > 0.0 {
                    ((b0 - m) / period - SAME).ceil()
                } else if w < 0.0 {
                    ((b0 + period - m) / period + SAME).floor()
                } else {
                    continue;
                };
                for q in path.iter_mut() {
                    q[bi] += k * period;
                }
            }
        }
    }
    let g = |a: f64, b: f64| {
        let [u, v] = swap([a, b]);
        integrand(u, v)
    };
    let b_ref = if b_degenerate[0] {
        b_range[0]
    } else if b_degenerate[1] {
        b_range[1]
    } else if b_range[0].is_finite() {
        b_range[0]
    } else {
        0.0
    };
    let b_span = b_range[1] - b_range[0];
    let piece = if b_span.is_finite() {
        b_span / 8.0
    } else {
        f64::INFINITY
    };
    let h = |a: f64, b: f64| -> Result<[f64; 2], EvalError> { gauss(|x| g(a, x), b_ref, b, piece) };
    if paths.is_empty() {
        // The whole surface: closed in both directions.
        let closed = |period: Option<f64>, d: [bool; 2]| period.is_some() || d == [true, true];
        let (a_range, a_degenerate) = if in_v {
            (domain.u, domain.u_degenerate)
        } else {
            (domain.v, domain.v_degenerate)
        };
        if !closed(a_period, a_degenerate) || !closed(b_period, b_degenerate) {
            return Err(AreaError::Unbounded);
        }
        let whole = whole_integral(&h, a_range, b_range[1])?;
        return Ok(FaceIntegrals {
            area: whole[0],
            flux: whole[1] * s,
        });
    }
    let mut total = [0.0; 2];
    let mut winding_a = 0.0;
    for path in &paths {
        for w in path.windows(2) {
            let (p, q) = (swap(w[0]), swap(w[1]));
            winding_a += q[0] - p[0];
            let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
            let (hp, hm, hq) = (h(p[0], p[1])?, h(mid[0], mid[1])?, h(q[0], q[1])?);
            for k in 0..2 {
                total[k] -= (hp[k] + 4.0 * hm[k] + hq[k]) / 6.0 * (q[0] - p[0]);
            }
        }
    }
    // Loops that wrap once enclose a degenerate boundary line of b: add the integral along it.
    let w = turns(winding_a, a_period);
    let a_range = if in_v { domain.u } else { domain.v };
    let line = |b: f64| -> Result<[f64; 2], AreaError> { Ok(whole_integral(&h, a_range, b)?) };
    let hi_line = |total: &mut [f64; 2]| -> Result<(), AreaError> {
        let add = line(b_range[1])?;
        total[0] += add[0];
        total[1] += add[1];
        Ok(())
    };
    let lo_line = |total: &mut [f64; 2]| -> Result<(), AreaError> {
        let add = line(b_range[0])?;
        total[0] -= add[0];
        total[1] -= add[1];
        Ok(())
    };
    match w {
        0.0 => {
            if total[0] < 0.0 && b_degenerate == [true, true] && a_period.is_some() {
                // The loops enclose neither pole as drawn, so the face holds both.
                hi_line(&mut total)?;
                lo_line(&mut total)?;
            }
        }
        1.0 if b_degenerate[1] => hi_line(&mut total)?,
        -1.0 if b_degenerate[0] => lo_line(&mut total)?,
        _ => return Err(AreaError::Wrapping),
    }
    Ok(FaceIntegrals {
        area: total[0],
        flux: total[1] * s,
    })
}

/// `integral over a of H(a, b) da` across the whole period or range of `a`.
fn whole_integral(
    h: &impl Fn(f64, f64) -> Result<[f64; 2], EvalError>,
    a_range: [f64; 2],
    b: f64,
) -> Result<[f64; 2], EvalError> {
    gauss(
        |a| h(a, b),
        a_range[0],
        a_range[1],
        (a_range[1] - a_range[0]) / 16.0,
    )
}

/// Gauss-Legendre quadrature of a pair of functions from `lo` to `hi`, in pieces no longer than
/// `piece`.
fn gauss(
    f: impl Fn(f64) -> Result<[f64; 2], EvalError>,
    lo: f64,
    hi: f64,
    piece: f64,
) -> Result<[f64; 2], EvalError> {
    const NODES: [(f64, f64); 4] = [
        (0.183_434_642_495_649_8, 0.362_683_783_378_362),
        (0.525_532_409_916_329, 0.313_706_645_877_887_3),
        (0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
        (0.960_289_856_497_536_3, 0.101_228_536_290_376_3),
    ];
    if lo == hi {
        return Ok([0.0; 2]);
    }
    let pieces = if piece.is_finite() && piece > 0.0 {
        ((hi - lo).abs() / piece).ceil().clamp(1.0, 64.0) as usize
    } else {
        1
    };
    let step = (hi - lo) / pieces as f64;
    let mut sum = [0.0; 2];
    for k in 0..pieces {
        let mid = lo + step * (k as f64 + 0.5);
        let half = step / 2.0;
        for (x, w) in NODES {
            for xs in [mid - half * x, mid + half * x] {
                let v = f(xs)?;
                sum[0] += v[0] * w * half;
                sum[1] += v[1] * w * half;
            }
        }
    }
    Ok(sum)
}

/// The points of a loop in its surface's parameter plane, in loop direction, with periodic
/// parameters kept continuous, and each point flagged when on a degenerate boundary.
fn loop_path(
    model: &Model<'_>,
    fins: &[FinId],
    surface: SurfaceId,
    domain: &SurfaceDomain,
    samples: usize,
) -> Result<Vec<([f64; 2], Pole)>, AreaError> {
    let mut path: Vec<([f64; 2], Pole)> = Vec::new();
    for &fin_id in fins {
        let fin = model.fin(fin_id).ok_or(AreaError::NoBoundary)?;
        let edge_id = fin.edge.ok_or(AreaError::NoBoundary)?;
        let edge = model.edge(edge_id).ok_or(AreaError::NoBoundary)?;
        let points: Vec<Vec3> = if let Some(curve) = edge.curve {
            let b = model.edge_bounds(edge_id)?;
            let (from, to) = match fin.sense {
                Sense::Positive => (b.start, b.end),
                Sense::Negative => (b.end, b.start),
            };
            let samples = integral_subdivisions(model, curve, samples);
            (0..=samples)
                .map(|k| {
                    model
                        .curve_eval(curve, from + (to - from) * k as f64 / samples as f64)
                        .map(|c| c.point)
                })
                .collect::<Result<_, _>>()?
        } else {
            fin_curve_points(model, fin_id, samples)?
        };
        for p in points {
            let hint = path.last().map(|(uv, _)| *uv);
            let found = model.surface_project(surface, p, hint)?;
            let mut uv = [found.u, found.v];
            if let Some((last, _)) = path.last() {
                uv = near(uv, *last, domain);
            }
            path.push((uv, pole(uv, domain)));
        }
    }
    Ok(path)
}

fn integral_subdivisions(model: &Model<'_>, mut curve: CurveId, samples: usize) -> usize {
    const MAX_POINTS: usize = 4096;
    const POINTS_PER_SPAN: usize = 4;
    const POINTS_PER_CHART_POINT: usize = 2;

    let spline_points = |knots: &Knots| {
        let [lo, hi] = knots.range();
        let first = knots.values.partition_point(|&k| k <= lo);
        let last = knots.values.partition_point(|&k| k < hi);
        (last - first + 1).saturating_mul(POINTS_PER_SPAN)
    };
    let mut points = 0;
    for _ in 0..=MAX_DEPTH {
        points = match model.curve(curve).map(|c| &c.kind) {
            Some(CurveKind::Trimmed(tc)) if let Some(basis) = tc.basis => {
                curve = basis;
                continue;
            }
            Some(CurveKind::BCurve(b)) => spline_points(&b.nurbs.knots),
            Some(CurveKind::Sp(sp)) => sp.nurbs.as_ref().map_or(0, |n| spline_points(&n.knots)),
            Some(CurveKind::Intersection(ic)) => {
                ic.chart.points.len().saturating_mul(POINTS_PER_CHART_POINT)
            }
            _ => 0,
        };
        break;
    }
    samples
        .max(points.saturating_sub(1))
        .clamp(1, MAX_POINTS - 1)
}

/// The points of a tolerant edge's fin curve, in the fin's direction: a trimmed curve runs from
/// `parm_1` to `parm_2` when its sense is positive, and is reversed if its end is nearer the fin's
/// start vertex.
fn fin_curve_points(model: &Model<'_>, fin: FinId, samples: usize) -> Result<Vec<Vec3>, AreaError> {
    let curve = model
        .fin(fin)
        .and_then(|f| f.curve)
        .ok_or(AreaError::NoBoundary)?;
    let samples = integral_subdivisions(model, curve, samples);
    let [lo, hi] = match model.trimmed_span(curve) {
        Some(span) => span,
        None => model.curve_domain(curve)?.range,
    };
    let mut points: Vec<Vec3> = (0..=samples)
        .map(|k| {
            model
                .curve_eval(curve, lo + (hi - lo) * k as f64 / samples as f64)
                .map(|c| c.point)
        })
        .collect::<Result<_, _>>()?;
    let start = model.fin_start(fin).and_then(|v| model.vertex(v)?.point);
    if let (Some(s), Some(first), Some(last)) = (start, points.first(), points.last())
        && vec::dist(*last, s) < vec::dist(*first, s)
    {
        points.reverse();
    }
    Ok(points)
}

/// `uv` moved by whole periods to be nearest `last`.
fn near(uv: [f64; 2], last: [f64; 2], domain: &SurfaceDomain) -> [f64; 2] {
    let shift = |x: f64, to: f64, period: Option<f64>| match period {
        Some(p) => x + ((to - x) / p).round() * p,
        None => x,
    };
    [
        shift(uv[0], last[0], domain.u_period),
        shift(uv[1], last[1], domain.v_period),
    ]
}

fn pole(uv: [f64; 2], domain: &SurfaceDomain) -> Pole {
    /// A parameter this close to a degenerate boundary, relative to its range, is on it.
    const ON_POLE: f64 = 1e-9;
    let at = |x: f64, end: f64, span: f64| (x - end).abs() <= ON_POLE * span.abs().max(1.0);
    let su = domain.u[1] - domain.u[0];
    let sv = domain.v[1] - domain.v[0];
    if domain.v_degenerate[0] && at(uv[1], domain.v[0], sv) {
        Pole::VLo
    } else if domain.v_degenerate[1] && at(uv[1], domain.v[1], sv) {
        Pole::VHi
    } else if domain.u_degenerate[0] && at(uv[0], domain.u[0], su) {
        Pole::ULo
    } else if domain.u_degenerate[1] && at(uv[0], domain.u[1], su) {
        Pole::UHi
    } else {
        Pole::None
    }
}

/// The path with each point on a degenerate boundary replaced by a walk along that boundary from
/// where the path arrives to where it leaves, in the direction that keeps the face on the left,
/// and later points shifted to stay continuous. The path is closed: it ends where it starts.
fn fix_poles(path: Vec<([f64; 2], Pole)>, domain: &SurfaceDomain) -> Vec<[f64; 2]> {
    let n = path.len();
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(n + 8);
    let regular = |i: usize| path[i % n].1 == Pole::None;
    for i in 0..n {
        let (uv, kind) = path[i];
        if kind == Pole::None {
            let uv = match out.last() {
                Some(&last) => near(uv, last, domain),
                None => uv,
            };
            out.push(uv);
            continue;
        }
        // The neighbouring regular points.
        let before = (1..n).map(|k| (i + n - k) % n).find(|&j| regular(j));
        let after = (1..n).map(|k| (i + k) % n).find(|&j| regular(j));
        let (Some(before), Some(after)) = (before, after) else {
            out.push(uv);
            continue;
        };
        let (in_uv, out_uv) = (path[before].0, path[after].0);
        // Index 0 walks u along a v boundary; 1 walks v along a u boundary.
        let (walk, period, forward) = match kind {
            Pole::VLo => (0, domain.u_period, true),
            Pole::VHi => (0, domain.u_period, false),
            Pole::ULo => (1, domain.v_period, false),
            Pole::UHi => (1, domain.v_period, true),
            Pole::None => continue,
        };
        let start = match out.last() {
            Some(&last) => last[walk],
            None => in_uv[walk],
        };
        let target = out_uv[walk];
        let delta = match period {
            Some(p) if forward => (target - start).rem_euclid(p),
            Some(p) => -(start - target).rem_euclid(p),
            None => target - start,
        };
        let mut a = uv;
        a[walk] = start;
        let mut b = uv;
        b[walk] = start + delta;
        out.push(a);
        out.push(b);
    }
    // Close the path.
    if let (Some(&first), Some(&last)) = (out.first(), out.last()) {
        out.push(near(first, last, domain));
    }
    // Long steps, such as walks along a boundary, are split so the quadrature follows them.
    let step = |period: Option<f64>, range: [f64; 2]| match period {
        Some(p) => p / 32.0,
        None if (range[1] - range[0]).is_finite() => (range[1] - range[0]) / 32.0,
        None => f64::INFINITY,
    };
    let (su, sv) = (
        step(domain.u_period, domain.u),
        step(domain.v_period, domain.v),
    );
    let mut split = Vec::with_capacity(out.len());
    for w in out.windows(2) {
        let (p, q) = (w[0], w[1]);
        let pieces = ((q[0] - p[0]).abs() / su)
            .max((q[1] - p[1]).abs() / sv)
            .ceil()
            .clamp(1.0, 256.0) as usize;
        for k in 0..pieces {
            let t = k as f64 / pieces as f64;
            split.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
        }
    }
    if let Some(&last) = out.last() {
        split.push(last);
    }
    split
}
