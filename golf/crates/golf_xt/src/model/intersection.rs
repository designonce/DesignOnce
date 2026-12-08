/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Intersection curves: the parameters of the chart's points, and evaluation between and beyond
//! them. The rules follow the July 2022 edition of the Parasolid XT Format Reference.
//!
//! The first chart point's parameter is `base_parameter`. Each later point's parameter is the
//! previous one plus the length of the chord between them times a scale. The scale starts at
//! `base_scale`; at each inner point it is multiplied by `cos(b) / cos(a)`, with `b` and `a` the
//! angles from the tangent there to the chords before and after the point. The tangent is the
//! cross product of the two surfaces' normals, each with its surface's sense.
//!
//! At a parameter `t` between two chart points, the curve's point is on both surfaces and in the
//! plane orthogonal to the chord at the point that divides the chord as `t` divides the two
//! parameters.
//!
//! A terminator limit marks where a surface is singular or the two normals are parallel, a little
//! past the chart's last point. Its parameter comes from the same rule, with the terminator as the
//! next point. From the chart's end to the terminator, the curve's point is on one surface and in
//! two planes: the plane that holds the chord and that surface's normal at the terminator (or the
//! chart's tangent where there is no normal), and the plane orthogonal to the chord at the
//! dividing point. The second surface is the one used when the limit's `term_use` is `S`, when
//! the first is a BLEND_BOUND, or when the first has no normal at the terminator and the second
//! has one; otherwise the first.
//!
//! An intersection with a BLEND_BOUND, which the reference does not define, is the boundary of
//! the blend on its supporting surface, evaluated as the blend at `v = 0` or `v = 1`.

use crate::model::CurveId;
use crate::model::Model;
use crate::model::SurfaceId;
use crate::model::eval::CurveDomain;
use crate::model::eval::CurvePoint;
use crate::model::eval::EvalError;
use crate::model::geometry::*;
use crate::model::vec;
use crate::model::vec::Vec3;

/// What an intersection's point must lie on, for each of its two surfaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Side {
    Surface(SurfaceId),
    /// The boundary of a blend where it touches a supporting surface: the blend at this `v`.
    BlendBoundary {
        blend: SurfaceId,
        v: f64,
    },
}

/// A chart with its parameters and its points' positions on both sides.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChartFit {
    pub sides: [Side; 2],
    pub points: Vec<Vec3>,
    pub params: Vec<f64>,
    pub tangents: Vec<Vec3>,
    /// For each point, its parameters on each side: `(u, v)` on a surface, `(u, 0)` on a blend
    /// boundary.
    pub uv: Vec<[[f64; 2]; 2]>,
    /// For each point, its distance to each side.
    pub distances: Vec<[f64; 2]>,
    /// Whether each tangent came from the surfaces' normals, as opposed to a chord where the
    /// normals are parallel.
    pub tangent_from_normals: Vec<bool>,
    pub period: Option<f64>,
    /// The terminators before the chart's first point and after its last.
    pub terminators: [Option<Terminator>; 2],
}

/// A terminator beyond one end of a chart, and how the curve is evaluated up to it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Terminator {
    /// The singular point.
    pub point: Vec3,
    /// Its parameter on the curve.
    pub param: f64,
    /// The surface the curve lies on between the chart's end and the terminator.
    pub surface: SurfaceId,
    /// The `(u, v)` of the chart's end point and of the terminator on that surface.
    pub uv: [[f64; 2]; 2],
    /// The unit normal of the plane through the chord that holds the curve, when defined.
    pub across: Option<Vec3>,
}

/// The most steps moving a point onto both surfaces.
const STEPS: usize = 40;
/// Relative to the coordinates' size, a step this small ends the iteration.
const STOP: f64 = 1e-14;

impl Model<'_> {
    pub(crate) fn chart_fit(&self, id: CurveId, depth: usize) -> Result<&ChartFit, EvalError> {
        let cell = self.charts.get(&id.0).ok_or(EvalError::Missing(id.0))?;
        cached(cell, self, id.0, || self.fit_chart(id, depth))
    }

    pub(crate) fn chart_parameters(
        &self,
        id: CurveId,
        depth: usize,
    ) -> Result<Vec<f64>, EvalError> {
        Ok(self.chart_fit(id, depth)?.params.clone())
    }

    pub(crate) fn intersection_domain(
        &self,
        id: CurveId,
        depth: usize,
    ) -> Result<CurveDomain, EvalError> {
        let fit = self.chart_fit(id, depth)?;
        let (Some(&first), Some(&last)) = (fit.params.first(), fit.params.last()) else {
            return Err(EvalError::Degenerate(id.0));
        };
        let lo = fit.terminators[0].as_ref().map_or(first, |e| e.param);
        let hi = fit.terminators[1].as_ref().map_or(last, |e| e.param);
        Ok(CurveDomain {
            range: [lo, hi],
            period: fit.period,
        })
    }

    fn sides(&self, id: CurveId, surfaces: [Option<SurfaceId>; 2]) -> Result<[Side; 2], EvalError> {
        let side = |s: Option<SurfaceId>| -> Result<Side, EvalError> {
            let s = s.ok_or(EvalError::Missing(id.0))?;
            let surface = self.surface(s).ok_or(EvalError::Missing(s.0))?;
            match &surface.kind {
                SurfaceKind::BlendBound(bb) => {
                    let blend = bb.blend.ok_or(EvalError::Missing(s.0))?;
                    let Some(SurfaceKind::BlendedEdge(be)) = self.surface(blend).map(|b| &b.kind)
                    else {
                        return Err(EvalError::Missing(blend.0));
                    };
                    // The supporting surface is surface[1 - boundary], touched at v = 0 for
                    // surface[0] and v = 1 for surface[1], swapped when the spine's sense is
                    // negative.
                    let support = 1 - bb.boundary.unwrap_or(0).clamp(0, 1);
                    let spine_negative = be
                        .spine
                        .and_then(|c| self.curve(c))
                        .is_some_and(|c| c.sense == crate::model::Sense::Negative);
                    let v = if spine_negative { support } else { 1 - support };
                    Ok(Side::BlendBoundary { blend, v: v as f64 })
                }
                _ => Ok(Side::Surface(s)),
            }
        };
        Ok([side(surfaces[0])?, side(surfaces[1])?])
    }

    fn fit_chart(&self, id: CurveId, depth: usize) -> Result<ChartFit, EvalError> {
        let curve = self.curve(id).ok_or(EvalError::Missing(id.0))?;
        let CurveKind::Intersection(ic) = &curve.kind else {
            return Err(EvalError::Missing(id.0));
        };
        let sides = self.sides(id, ic.surfaces)?;
        let points = ic.chart.points.clone();
        let n = points.len();
        let mut uv: Vec<[[f64; 2]; 2]> = Vec::with_capacity(n);
        let mut distances = Vec::with_capacity(n);
        let mut normals: Vec<[Option<Vec3>; 2]> = Vec::with_capacity(n);
        let mut boundary_tangents: Vec<[Option<Vec3>; 2]> = Vec::with_capacity(n);
        for (i, &p) in points.iter().enumerate() {
            let mut here = [[0.0; 2]; 2];
            let mut dist = [0.0; 2];
            let mut normal = [None; 2];
            let mut tangent = [None; 2];
            for k in 0..2 {
                let hint = (i > 0).then(|| uv[i - 1][k]);
                let foot = self.side_foot(sides[k], p, hint, depth + 1)?;
                here[k] = foot.uv;
                dist[k] = vec::dist(foot.point, p);
                normal[k] = foot.normal;
                tangent[k] = foot.tangent;
            }
            uv.push(here);
            distances.push(dist);
            normals.push(normal);
            boundary_tangents.push(tangent);
        }
        let chord = |i: usize| vec::sub(points[i + 1], points[i]);
        let mut tangents = Vec::with_capacity(n);
        let mut from_normals = Vec::with_capacity(n);
        for i in 0..n {
            let fallback = if i + 1 < n { chord(i) } else { chord(i - 1) };
            let crossed = match normals[i] {
                [Some(a), Some(b)] => vec::unit(vec::cross(a, b)),
                _ => None,
            };
            // A blend boundary has no normal: its tangent, turned to follow the chart.
            let along = boundary_tangents[i]
                .iter()
                .flatten()
                .next()
                .and_then(|&t| vec::unit(vec::scale(t, vec::dot(t, fallback).signum())));
            match crossed.or(along) {
                Some(t) => {
                    tangents.push(t);
                    from_normals.push(crossed.is_some());
                }
                None => {
                    tangents.push(vec::unit(fallback).unwrap_or([1.0, 0.0, 0.0]));
                    from_normals.push(false);
                }
            }
        }
        let mut params = Vec::with_capacity(n);
        let mut f = ic.chart.base_scale;
        let mut t = ic.chart.base_parameter;
        params.push(t);
        for (i, tangent) in tangents.iter().enumerate().skip(1) {
            let c_prev = vec::norm(chord(i - 1));
            t += c_prev * f;
            params.push(t);
            if i + 1 < n {
                let c_next = vec::norm(chord(i));
                let cos_b = vec::dot(*tangent, chord(i - 1)) / c_prev;
                let cos_a = vec::dot(*tangent, chord(i)) / c_next;
                let ratio = cos_b / cos_a;
                if ratio.is_finite() && ratio > 0.0 {
                    f *= ratio;
                }
            }
        }
        if params.iter().any(|t| !t.is_finite()) || params.windows(2).any(|w| w[0] >= w[1]) {
            return Err(EvalError::Degenerate(id.0));
        }
        let closed = ic.start.as_ref().is_some_and(|l| l.kind == LimitKind::Help)
            && vec::dist(points[0], points[n - 1])
                <= 1e-6 * vec::norm(chord(0)).max(f64::MIN_POSITIVE);
        let period = closed.then(|| params[n - 1] - params[0]);
        let mut terminators = [None, None];
        if period.is_none() {
            for (end, limit) in [(0, ic.start.as_ref()), (1, ic.end.as_ref())] {
                let Some(limit) = limit.filter(|l| l.kind == LimitKind::Terminator) else {
                    continue;
                };
                let Some(&point) = limit.points.first() else {
                    continue;
                };
                // The end point, its neighbour in the chart, and the sign of the direction from
                // the end point outwards against increasing parameter.
                let (here, inner, sign) = if end == 0 {
                    (0, 1, -1.0)
                } else {
                    (n - 1, n - 2, 1.0)
                };
                let out = vec::sub(point, points[here]);
                let inside = vec::sub(points[inner], points[here]);
                let (c_out, c_in) = (vec::norm(out), vec::norm(inside));
                if c_out == 0.0 {
                    continue;
                }
                // The rule with the terminator as the next point: after the last point,
                // f_(n-1) = f_(n-2) cos(b) / cos(a); before the first, f_(-1) = f_0 cos(a) / cos(b),
                // the cosines taken in the direction of increasing parameter.
                let cos_out = sign * vec::dot(tangents[here], out) / c_out;
                let cos_in = -sign * vec::dot(tangents[here], inside) / c_in;
                let ratio = cos_in / cos_out;
                let ratio = if ratio.is_finite() && ratio > 0.0 {
                    ratio
                } else {
                    1.0
                };
                let param = if end == 0 {
                    params[0] - c_out * ic.chart.base_scale * ratio
                } else {
                    let f_inner = (params[n - 1] - params[n - 2]) / c_in;
                    params[n - 1] + c_out * f_inner * ratio
                };
                if !param.is_finite() {
                    continue;
                }
                terminators[end] = self.terminator(
                    limit,
                    sides,
                    point,
                    param,
                    points[here],
                    tangents[here],
                    uv[here],
                    depth,
                );
            }
        }
        Ok(ChartFit {
            sides,
            points,
            params,
            tangents,
            uv,
            distances,
            tangent_from_normals: from_normals,
            period,
            terminators,
        })
    }

    /// The terminator `point` beyond the chart's end point `end`, with the surface and plane the
    /// curve is evaluated on up to it; `None` when the side to use is not a surface.
    #[allow(clippy::too_many_arguments)]
    fn terminator(
        &self,
        limit: &Limit,
        sides: [Side; 2],
        point: Vec3,
        param: f64,
        end: Vec3,
        tangent: Vec3,
        end_uv: [[f64; 2]; 2],
        depth: usize,
    ) -> Option<Terminator> {
        // The (u, v) of each side at the terminator, and its normal there.
        let at = |k: usize| -> Option<([f64; 2], Option<Vec3>)> {
            let Side::Surface(s) = sides[k] else {
                return None;
            };
            let (found, at) = self
                .surface_project_with_eval_at(s, point, Some(end_uv[k]), depth + 1)
                .ok()?;
            Some(([found.u, found.v], at.normal))
        };
        let found = [at(0), at(1)];
        let singular = |f: Option<([f64; 2], Option<Vec3>)>| f.is_none_or(|(_, n)| n.is_none());
        let use_second = limit.term_use == Some(b'S')
            || matches!(sides[0], Side::BlendBoundary { .. })
            || (singular(found[0]) && !singular(found[1]));
        let k = usize::from(use_second);
        let Side::Surface(surface) = sides[k] else {
            return None;
        };
        let (uv, normal) = found[k].unwrap_or((end_uv[k], None));
        let chord = vec::sub(point, end);
        let across = normal
            .and_then(|n| vec::unit(vec::cross(chord, n)))
            .or_else(|| vec::unit(vec::cross(chord, tangent)));
        Some(Terminator {
            point,
            param,
            surface,
            uv: [end_uv[k], uv],
            across,
        })
    }

    /// The point at `t` between a chart's end point and the terminator beyond it.
    fn terminator_eval(
        &self,
        id: CurveId,
        fit: &ChartFit,
        end: usize,
        t: f64,
        depth: usize,
    ) -> Result<CurvePoint, EvalError> {
        let Some(term) = &fit.terminators[end] else {
            return Err(EvalError::Missing(id.0));
        };
        let here = if end == 0 { 0 } else { fit.points.len() - 1 };
        let (p_end, t_end) = (fit.points[here], fit.params[here]);
        // From the end point (lambda 0) to the terminator (lambda 1).
        let lambda = (t - t_end) / (term.param - t_end);
        let chord = vec::sub(term.point, p_end);
        let derivative = vec::scale(chord, 1.0 / (term.param - t_end));
        let chord_point = vec::add_scaled(p_end, chord, lambda);
        let (Some(axis), Some(across)) = (vec::unit(chord), term.across) else {
            return Ok(CurvePoint {
                point: chord_point,
                derivative,
            });
        };
        if lambda >= 1.0 {
            return Ok(CurvePoint {
                point: chord_point,
                derivative,
            });
        }
        let mut hint = lerp_uv(term.uv[0], term.uv[1], lambda);
        let mut x = chord_point;
        let size = vec::norm(x).max(1e-3);
        let planes = [vec::dot(across, p_end), vec::dot(axis, chord_point)];
        for _ in 0..STEPS {
            let (found, at) =
                self.surface_project_with_eval_at(term.surface, x, Some(hint), depth + 1)?;
            hint = [found.u, found.v];
            let n = at.normal.ok_or(EvalError::NoConvergence(id.0))?;
            let rows = [n, across, axis];
            let rhs = [vec::dot(n, found.point), planes[0], planes[1]];
            let next = vec::solve3(rows, rhs).ok_or(EvalError::NoConvergence(id.0))?;
            let moved = vec::dist(next, x);
            x = next;
            if moved <= STOP * size {
                break;
            }
        }
        Ok(CurvePoint {
            point: x,
            derivative,
        })
    }

    /// The nearest point of one side of an intersection to `p`.
    fn side_foot(
        &self,
        side: Side,
        p: Vec3,
        hint: Option<[f64; 2]>,
        depth: usize,
    ) -> Result<Foot, EvalError> {
        match side {
            Side::Surface(s) => {
                let (found, at) = self.surface_project_with_eval_at(s, p, hint, depth)?;
                Ok(Foot {
                    point: found.point,
                    uv: [found.u, found.v],
                    normal: at.normal,
                    tangent: None,
                })
            }
            Side::BlendBoundary { blend, v } => {
                if let Some(spine) = self.cliff_edge_spine(blend) {
                    let previous = hint.map(|h| h[0]);
                    let found = self.curve_project_at(spine, p, previous, depth)?;
                    let at = self.curve_eval_at(spine, found.t, depth)?;
                    let period = self.curve_domain_at(spine, depth)?.period;
                    let u = match (previous, period) {
                        (Some(h), Some(period)) => {
                            found.t + ((h - found.t) / period).round() * period
                        }
                        _ => found.t,
                    };
                    return Ok(Foot {
                        point: at.point,
                        uv: [u, 0.0],
                        normal: None,
                        tangent: Some(at.derivative),
                    });
                }
                let found = self.surface_project_at(blend, p, hint.map(|h| [h[0], v]), depth)?;
                // The nearest point of the boundary, from the projection's u.
                let mut u = found.u;
                let mut at = self.surface_eval_at(blend, u, v, depth)?;
                for _ in 0..STEPS {
                    let speed2 = vec::dot(at.du, at.du);
                    if speed2 == 0.0 {
                        break;
                    }
                    let step = vec::dot(vec::sub(p, at.point), at.du) / speed2;
                    let next_u = u + step;
                    if next_u.to_bits() == u.to_bits() && u.is_finite() {
                        break;
                    }
                    let next = self.surface_eval_at(blend, next_u, v, depth)?;
                    let improved = vec::dist(next.point, p) <= vec::dist(at.point, p);
                    if !improved {
                        break;
                    }
                    let small = vec::dist(next.point, at.point) <= STOP * vec::norm(p).max(1e-3);
                    u = next_u;
                    at = next;
                    if small {
                        break;
                    }
                }
                Ok(Foot {
                    point: at.point,
                    uv: [u, 0.0],
                    normal: None,
                    tangent: Some(at.du),
                })
            }
        }
    }

    pub(crate) fn intersection_eval(
        &self,
        id: CurveId,
        t: f64,
        depth: usize,
    ) -> Result<CurvePoint, EvalError> {
        let fit = self.chart_fit(id, depth)?;
        let n = fit.params.len();
        let lo = fit.params[0];
        let t = match fit.period {
            Some(period) => lo + (t - lo).rem_euclid(period),
            None => t,
        };
        if t < lo && fit.terminators[0].is_some() {
            return self.terminator_eval(id, fit, 0, t, depth);
        }
        if t > fit.params[n - 1] && fit.terminators[1].is_some() {
            return self.terminator_eval(id, fit, 1, t, depth);
        }
        // The segment holding t; outside the chart, the end segment, extended.
        let i = fit.params.partition_point(|&p| p <= t).clamp(1, n - 1) - 1;
        let (t0, t1) = (fit.params[i], fit.params[i + 1]);
        let lambda = (t - t0) / (t1 - t0);
        let (p0, p1) = (fit.points[i], fit.points[i + 1]);
        let chord = vec::sub(p1, p0);
        let c = vec::norm(chord);
        let tangent = fit.tangents[i];
        let Some(across) = vec::unit(chord) else {
            return Err(EvalError::Degenerate(id.0));
        };
        // A cubic Hermite start between the chart points.
        let (h00, h10, h01, h11) = hermite(lambda);
        let guess = vec::add(
            vec::add(vec::scale(p0, h00), vec::scale(tangent, h10 * c)),
            vec::add(
                vec::scale(p1, h01),
                vec::scale(fit.tangents[i + 1], h11 * c),
            ),
        );
        let plane = vec::dot(across, p0) + lambda * c;
        let hints = [0, 1].map(|k| lerp_uv(fit.uv[i][k], fit.uv[i + 1][k], lambda));
        let (point, natural) = match fit.sides {
            [Side::Surface(a), Side::Surface(b)] => {
                self.onto_two_surfaces(id, [a, b], guess, hints, across, plane, depth)?
            }
            [Side::BlendBoundary { blend, v }, _] | [_, Side::BlendBoundary { blend, v }] => {
                let k = usize::from(matches!(fit.sides[0], Side::Surface(_)));
                let at = self.onto_boundary(id, blend, v, hints[k][0], across, plane, depth)?;
                let direction = self.cliff_edge_spine(blend).map(|_| at.derivative);
                (at.point, direction)
            }
        };
        // The tangent at the point and the parameter's rate along it.
        let direction = natural.unwrap_or(tangent);
        let rate = (t1 - t0) / c * vec::dot(across, direction);
        let derivative = if rate != 0.0 {
            vec::scale(direction, 1.0 / rate)
        } else {
            vec::scale(chord, 1.0 / (t1 - t0))
        };
        Ok(CurvePoint { point, derivative })
    }

    /// Moves `x` onto both surfaces within the plane `tangent . x = plane`, by alternately
    /// projecting onto each surface and solving the three linearised conditions.
    #[allow(clippy::too_many_arguments)]
    fn onto_two_surfaces(
        &self,
        id: CurveId,
        surfaces: [SurfaceId; 2],
        mut x: Vec3,
        mut hints: [[f64; 2]; 2],
        tangent: Vec3,
        plane: f64,
        depth: usize,
    ) -> Result<(Vec3, Option<Vec3>), EvalError> {
        let size = vec::norm(x).max(1e-3);
        let mut rows = [[0.0; 3]; 3];
        rows[2] = tangent;
        for _ in 0..STEPS {
            let mut rhs = [0.0; 3];
            for k in 0..2 {
                let (found, at) =
                    self.surface_project_with_eval_at(surfaces[k], x, Some(hints[k]), depth + 1)?;
                hints[k] = [found.u, found.v];
                let n = at.normal.ok_or(EvalError::NoConvergence(id.0))?;
                rows[k] = n;
                rhs[k] = vec::dot(n, found.point);
            }
            rhs[2] = plane;
            let next = vec::solve3(rows, rhs).ok_or(EvalError::NoConvergence(id.0))?;
            let moved = vec::dist(next, x);
            x = next;
            if moved <= STOP * size {
                break;
            }
        }
        // Converged as far as the surfaces' own evaluation allows.
        Ok((x, vec::unit(vec::cross(rows[0], rows[1]))))
    }

    /// The point of a blend's boundary at `v` in the plane `tangent . x = plane`, by Newton
    /// steps on the spine parameter from `u`.
    #[allow(clippy::too_many_arguments)]
    fn onto_boundary(
        &self,
        id: CurveId,
        blend: SurfaceId,
        v: f64,
        mut u: f64,
        tangent: Vec3,
        plane: f64,
        depth: usize,
    ) -> Result<CurvePoint, EvalError> {
        let cliff = self.cliff_edge_spine(blend);
        let domain = cliff
            .map(|spine| self.curve_domain_at(spine, depth + 1))
            .transpose()?;
        let at_parameter = |u| {
            if let Some(spine) = cliff {
                self.curve_eval_at(spine, u, depth + 1)
            } else {
                let at = self.surface_eval_at(blend, u, v, depth + 1)?;
                Ok(CurvePoint {
                    point: at.point,
                    derivative: at.du,
                })
            }
        };
        let keep = |u: f64| match domain {
            Some(CurveDomain {
                range: [lo, hi],
                period: None,
            }) => u.clamp(lo, hi),
            _ => u,
        };
        u = keep(u);
        let mut at = at_parameter(u)?;
        let size = vec::norm(at.point).max(1e-3);
        for _ in 0..STEPS {
            let rate = vec::dot(tangent, at.derivative);
            if rate == 0.0 {
                return Err(EvalError::NoConvergence(id.0));
            }
            let step = (plane - vec::dot(tangent, at.point)) / rate;
            let next_u = keep(u + step);
            if next_u.to_bits() == u.to_bits() && u.is_finite() {
                break;
            }
            u = next_u;
            let next = at_parameter(u)?;
            let moved = vec::dist(next.point, at.point);
            at = next;
            if moved <= STOP * size {
                break;
            }
        }
        Ok(at)
    }
}

thread_local! {
    /// The caches each thread is filling, by model address and node index, so that a fit that
    /// needs itself fails instead of waiting on itself.
    static FILLING: std::cell::RefCell<std::collections::HashSet<(usize, u32)>> =
        std::cell::RefCell::default();
}

/// The value of a cache cell, computed by `fit` when empty. A fit that needs its own cell gets
/// [`EvalError::Depth`]; a [`Depth`](EvalError::Depth) result is not kept, since a shallower
/// call may succeed.
pub(crate) fn cached<'c, T>(
    cell: &'c std::sync::OnceLock<Result<T, EvalError>>,
    model: &Model<'_>,
    index: u32,
    fit: impl FnOnce() -> Result<T, EvalError>,
) -> Result<&'c T, EvalError> {
    if let Some(done) = cell.get() {
        return done.as_ref().map_err(Clone::clone);
    }
    let key = (std::ptr::from_ref(model) as usize, index);
    if !FILLING.with(|f| f.borrow_mut().insert(key)) {
        return Err(EvalError::Depth(index));
    }
    let result = fit();
    FILLING.with(|f| f.borrow_mut().remove(&key));
    if let Err(EvalError::Depth(_)) = result {
        return Err(EvalError::Depth(index));
    }
    let _ = cell.set(result);
    match cell.get() {
        Some(done) => done.as_ref().map_err(Clone::clone),
        None => Err(EvalError::Missing(index)),
    }
}

/// The nearest point of an intersection's side, with what is known of its direction there.
struct Foot {
    point: Vec3,
    uv: [f64; 2],
    normal: Option<Vec3>,
    tangent: Option<Vec3>,
}

fn hermite(s: f64) -> (f64, f64, f64, f64) {
    let s2 = s * s;
    let s3 = s2 * s;
    (
        2.0 * s3 - 3.0 * s2 + 1.0,
        s3 - 2.0 * s2 + s,
        -2.0 * s3 + 3.0 * s2,
        s3 - s2,
    )
}

fn lerp_uv(a: [f64; 2], b: [f64; 2], s: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s]
}
