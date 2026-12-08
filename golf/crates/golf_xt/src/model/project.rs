/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The nearest point of a curve or surface to a given point.
//!
//! Analytic types are projected in closed form. Other types are sampled for a start, unless the
//! caller gives one, and refined by Gauss-Newton steps on the squared distance, halved while
//! they do not reduce it.

use std::f64::consts::TAU;

use crate::model::CurveId;
use crate::model::Model;
use crate::model::SurfaceId;
use crate::model::eval::EvalError;
use crate::model::eval::SurfacePoint;
use crate::model::geometry::*;
use crate::model::real;
use crate::model::vec;
use crate::model::vec::Vec3;

/// The nearest point found on a curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveProjection {
    /// The curve parameter of the point.
    pub t: f64,
    /// The point on the curve, in metres.
    pub point: Vec3,
    /// The distance from the given point to `point`, in metres.
    pub distance: f64,
}

/// The nearest point found on a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceProjection {
    /// The surface's `u` at the point.
    pub u: f64,
    /// The surface's `v` at the point.
    pub v: f64,
    /// The point on the surface, in metres.
    pub point: Vec3,
    /// The distance from the given point to `point`, in metres.
    pub distance: f64,
}

/// The most refinement steps.
const STEPS: usize = 60;
/// The most samples taken along a curve or over a surface for a starting point.
const MAX_SAMPLES: usize = 4096;
/// A step this small relative to the coordinates' size ends refinement: it is below the rounding
/// of the coordinates themselves.
const STOP: f64 = 1e-15;

impl Model<'_> {
    /// The point of a curve nearest to `p`, within its parameter range. With `hint`, the search
    /// starts there and finds the nearest point locally; without, it starts from the nearest of
    /// samples along the curve.
    pub fn curve_project(
        &self,
        id: CurveId,
        p: Vec3,
        hint: Option<f64>,
    ) -> Result<CurveProjection, EvalError> {
        self.curve_project_at(id, p, hint, 0)
    }

    pub(crate) fn curve_project_at(
        &self,
        id: CurveId,
        p: Vec3,
        hint: Option<f64>,
        depth: usize,
    ) -> Result<CurveProjection, EvalError> {
        let curve = self.curve(id).ok_or(EvalError::Missing(id.0))?;
        let closed_form = match &curve.kind {
            CurveKind::Line(l) => {
                let dd = vec::dot(l.direction, l.direction);
                if dd == 0.0 {
                    return Err(EvalError::Degenerate(id.0));
                }
                Some(vec::dot(vec::sub(p, l.origin), l.direction) / dd)
            }
            CurveKind::Circle(c) => {
                let q = vec::sub(p, c.centre);
                Some(real::atan2(vec::dot(q, c.y_axis()), vec::dot(q, c.x_axis)).rem_euclid(TAU))
            }
            CurveKind::Trimmed(tc) => {
                let basis = tc.basis.ok_or(EvalError::Missing(id.0))?;
                return self.trimmed_project(id, tc, basis, p, hint, depth);
            }
            _ => None,
        };
        let domain = self.curve_domain_at(id, depth)?;
        let starts = match (closed_form, hint) {
            (Some(t), _) => vec![t],
            (None, Some(t)) => vec![t],
            (None, None) => {
                let mut starts = vec![self.curve_start(id, curve, p, depth)?];
                let nurbs = match &curve.kind {
                    CurveKind::BCurve(b) => Some(&b.nurbs),
                    _ => None,
                };
                starts.extend(nurbs.map(|n| nearest_curve_poles(n, p)).unwrap_or_default());
                starts
            }
        };
        let refine = !matches!(curve.kind, CurveKind::Line(_) | CurveKind::Circle(_));
        let mut best: Option<CurveProjection> = None;
        for start in starts {
            let (t, point) = if refine {
                self.refine_curve(id, p, start, depth)?
            } else {
                let t = match domain.period {
                    Some(_) => start,
                    None => start.clamp(domain.range[0], domain.range[1]),
                };
                (t, self.curve_eval_at(id, t, depth)?.point)
            };
            let found = CurveProjection {
                t,
                point,
                distance: vec::dist(point, p),
            };
            if best.is_none_or(|b| found.distance < b.distance) {
                best = Some(found);
            }
        }
        best.ok_or(EvalError::NoConvergence(id.0))
    }

    fn trimmed_project(
        &self,
        id: CurveId,
        tc: &TrimmedCurve,
        basis: CurveId,
        p: Vec3,
        hint: Option<f64>,
        depth: usize,
    ) -> Result<CurveProjection, EvalError> {
        if depth > 12 {
            return Err(EvalError::Depth(id.0));
        }
        let found = self.curve_project_at(basis, p, hint, depth + 1)?;
        let (lo, hi) = (tc.parm_1.min(tc.parm_2), tc.parm_1.max(tc.parm_2));
        let period = self.curve_domain_at(basis, depth + 1)?.period;
        let mut t = found.t;
        if let Some(period) = period {
            t = lo + (t - lo).rem_euclid(period);
        }
        if (lo..=hi).contains(&t) {
            let point = self.curve_eval_at(basis, t, depth + 1)?.point;
            return Ok(CurveProjection {
                t,
                point,
                distance: vec::dist(point, p),
            });
        }
        // Outside the trimmed part: the nearer end.
        [lo, hi]
            .into_iter()
            .map(|t| {
                let point = self.curve_eval_at(basis, t, depth + 1)?.point;
                Ok(CurveProjection {
                    t,
                    point,
                    distance: vec::dist(point, p),
                })
            })
            .collect::<Result<Vec<_>, EvalError>>()?
            .into_iter()
            .min_by(|a, b| a.distance.total_cmp(&b.distance))
            .ok_or(EvalError::Missing(id.0))
    }

    /// The parameters at which a curve is sampled for a starting point near `p`.
    fn curve_samples(
        &self,
        id: CurveId,
        curve: &Curve,
        p: Vec3,
        depth: usize,
    ) -> Result<Vec<f64>, EvalError> {
        let per_span = |knots: &crate::model::nurbs::Knots| -> Vec<f64> {
            let distinct = &knots.values;
            let [lo, hi] = knots.range();
            let per = (MAX_SAMPLES / distinct.len().max(1)).clamp(1, 4) + knots.degree / 2;
            let mut out: Vec<f64> = distinct
                .windows(2)
                .filter(|w| w[1] > lo && w[0] < hi)
                .flat_map(|w| {
                    let (a, b) = (w[0].max(lo), w[1].min(hi));
                    (0..per).map(move |i| a + (b - a) * i as f64 / per as f64)
                })
                .collect();
            out.push(hi);
            out
        };
        let uniform =
            |lo: f64, hi: f64, n: usize| (0..=n).map(move |i| lo + (hi - lo) * i as f64 / n as f64);
        Ok(match &curve.kind {
            CurveKind::BCurve(b) => per_span(&b.nurbs.knots),
            CurveKind::Sp(sp) => match &sp.nurbs {
                Some(n) => per_span(&n.knots),
                None => return Err(EvalError::Missing(id.0)),
            },
            CurveKind::Intersection(_) => {
                // The chart's points, and the terminators beyond its ends.
                let mut params = self.chart_parameters(id, depth)?;
                let [lo, hi] = self.intersection_domain(id, depth)?.range;
                params.insert(0, lo);
                params.push(hi);
                params
            }
            CurveKind::Line(l) => {
                let t0 = vec::dot(vec::sub(p, l.origin), l.direction);
                vec![t0]
            }
            _ => {
                let d = self.curve_domain_at(id, depth)?;
                let [lo, hi] = d.range;
                if lo.is_finite() && hi.is_finite() {
                    uniform(lo, hi, 32).collect()
                } else {
                    return Err(EvalError::Degenerate(id.0));
                }
            }
        })
    }

    fn curve_start(
        &self,
        id: CurveId,
        curve: &Curve,
        p: Vec3,
        depth: usize,
    ) -> Result<f64, EvalError> {
        let samples = self.curve_samples(id, curve, p, depth)?;
        let mut best: Option<(f64, f64)> = None;
        for t in samples {
            let Ok(c) = self.curve_eval_at(id, t, depth) else {
                continue;
            };
            let d = vec::dist(c.point, p);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((t, d));
            }
        }
        best.map(|(t, _)| t).ok_or(EvalError::NoConvergence(id.0))
    }

    /// Gauss-Newton steps on `|C(t) - p|^2` from `t`.
    fn refine_curve(
        &self,
        id: CurveId,
        p: Vec3,
        mut t: f64,
        depth: usize,
    ) -> Result<(f64, Vec3), EvalError> {
        let domain = self.curve_domain_at(id, depth)?;
        let keep = |t: f64| match domain.period {
            Some(_) => t,
            None => t.clamp(domain.range[0], domain.range[1]),
        };
        t = keep(t);
        let mut c = self.curve_eval_at(id, t, depth)?;
        let mut dist = vec::dist(c.point, p);
        let size = vec::norm(p).max(vec::norm(c.point)).max(1e-3);
        for _ in 0..STEPS {
            let speed2 = vec::dot(c.derivative, c.derivative);
            if speed2 == 0.0 || !speed2.is_finite() {
                break;
            }
            let mut step = vec::dot(vec::sub(p, c.point), c.derivative) / speed2;
            let mut moved = false;
            for _ in 0..12 {
                let next = keep(t + step);
                if next.to_bits() == t.to_bits() && dist.is_finite() {
                    break;
                }
                let Ok(nc) = self.curve_eval_at(id, next, depth) else {
                    step *= 0.5;
                    continue;
                };
                let nd = vec::dist(nc.point, p);
                if nd <= dist {
                    let moved_by = (next - t).abs() * speed2.sqrt();
                    t = next;
                    c = nc;
                    dist = nd;
                    moved = moved_by > STOP * size;
                    break;
                }
                step *= 0.5;
            }
            if !moved {
                break;
            }
        }
        Ok((t, c.point))
    }

    /// The point of a surface nearest to `p`. With `hint`, the search starts there and finds the
    /// nearest point locally; without, it starts from closed forms or from samples.
    pub fn surface_project(
        &self,
        id: SurfaceId,
        p: Vec3,
        hint: Option<[f64; 2]>,
    ) -> Result<SurfaceProjection, EvalError> {
        self.surface_project_at(id, p, hint, 0)
    }

    pub(crate) fn surface_project_at(
        &self,
        id: SurfaceId,
        p: Vec3,
        hint: Option<[f64; 2]>,
        depth: usize,
    ) -> Result<SurfaceProjection, EvalError> {
        self.surface_project_with_eval_at(id, p, hint, depth)
            .map(|(projection, _)| projection)
    }

    pub(crate) fn surface_project_with_eval_at(
        &self,
        id: SurfaceId,
        p: Vec3,
        hint: Option<[f64; 2]>,
        depth: usize,
    ) -> Result<(SurfaceProjection, SurfacePoint), EvalError> {
        if depth > 12 {
            return Err(EvalError::Depth(id.0));
        }
        let surface = self.surface(id).ok_or(EvalError::Missing(id.0))?;
        let (start, refine) = match &surface.kind {
            SurfaceKind::Plane(pl) => {
                let q = vec::sub(p, pl.origin);
                let y = vec::cross(pl.normal, pl.x_axis);
                ([vec::dot(q, pl.x_axis), vec::dot(q, y)], false)
            }
            SurfaceKind::Cylinder(c) => {
                let q = vec::sub(p, c.origin);
                let y = vec::cross(c.axis, c.x_axis);
                (
                    [
                        real::atan2(vec::dot(q, y), vec::dot(q, c.x_axis)).rem_euclid(TAU),
                        vec::dot(q, c.axis),
                    ],
                    false,
                )
            }
            SurfaceKind::Sphere(s) => {
                let q = vec::sub(p, s.centre);
                let y = vec::cross(s.axis, s.x_axis);
                let (x, yy, z) = (vec::dot(q, s.x_axis), vec::dot(q, y), vec::dot(q, s.axis));
                (
                    [
                        real::atan2(yy, x).rem_euclid(TAU),
                        real::atan2(z, real::hypot(x, yy)),
                    ],
                    false,
                )
            }
            SurfaceKind::Cone(c) => (self.cone_start(c, p), false),
            SurfaceKind::Torus(t) => {
                let q = vec::sub(p, t.centre);
                let y = vec::cross(t.axis, t.x_axis);
                let (x, yy, z) = (vec::dot(q, t.x_axis), vec::dot(q, y), vec::dot(q, t.axis));
                let u = real::atan2(yy, x).rem_euclid(TAU);
                let radial = real::hypot(x, yy);
                ([u, real::atan2(z, radial - t.major_radius)], true)
            }
            SurfaceKind::Offset(o) => {
                let start = match hint {
                    Some(uv) => uv,
                    None => {
                        let base = o.surface.ok_or(EvalError::Missing(id.0))?;
                        let b = self.surface_project_at(base, p, None, depth + 1)?;
                        [b.u, b.v]
                    }
                };
                (start, true)
            }
            SurfaceKind::BlendedEdge(_) => {
                let ([u, v], mut at) = self.blend_project(id, p, hint.map(|h| h[0]), depth)?;
                at.normal = at.normal.map(|n| vec::scale(n, surface.sense.sign()));
                return Ok((projection(p, [u, v], at.point), at));
            }
            SurfaceKind::BSurface(b) if hint.is_none() => {
                return self.best_projection(id, p, depth, nearest_poles(&b.nurbs, p));
            }
            _ => match hint {
                Some(h) => (h, true),
                None => (self.surface_start(id, surface, p, depth)?, true),
            },
        };
        let (uv, at) = if refine {
            self.refine_surface(id, p, start, depth)?
        } else {
            (start, self.surface_eval_at(id, start[0], start[1], depth)?)
        };
        Ok((projection(p, uv, at.point), at))
    }

    /// The nearest of the points found by refining from each start.
    fn best_projection(
        &self,
        id: SurfaceId,
        p: Vec3,
        depth: usize,
        starts: Vec<[f64; 2]>,
    ) -> Result<(SurfaceProjection, SurfacePoint), EvalError> {
        let mut best: Option<(SurfaceProjection, SurfacePoint)> = None;
        let mut error = EvalError::NoConvergence(id.0);
        for start in starts {
            let found = self
                .refine_surface(id, p, start, depth)
                .map(|(uv, at)| (projection(p, uv, at.point), at));
            match found {
                Ok(f) if best.is_none_or(|b| f.0.distance < b.0.distance) => best = Some(f),
                Ok(_) => {}
                Err(e) => error = e,
            }
        }
        best.ok_or(error)
    }

    /// The nearest point of a cone's half in use, in the half-planes through `p` and opposite.
    fn cone_start(&self, c: &Cone, p: Vec3) -> [f64; 2] {
        let q = vec::sub(p, c.origin);
        let y = vec::cross(c.axis, c.x_axis);
        let (x, yy) = (vec::dot(q, c.x_axis), vec::dot(q, y));
        let axial = vec::dot(q, c.axis);
        let radial = real::hypot(x, yy);
        let u = real::atan2(yy, x).rem_euclid(TAU);
        let (s, co) = (c.sin_half_angle, c.cos_half_angle);
        // In a half-plane at signed radial distance rho, the generator is (r + v tan a, v).
        let foot = |rho: f64| s * co * (rho - c.radius) + co * co * axial;
        let apex = if s != 0.0 {
            -c.radius * co / s
        } else {
            f64::NEG_INFINITY
        };
        let clamp = |v: f64| if s >= 0.0 { v.max(apex) } else { v.min(apex) };
        let dist = |rho: f64, v: f64| {
            let r = c.radius + v * s / co;
            real::hypot(r - rho, v - axial)
        };
        let v1 = clamp(foot(radial));
        let v2 = clamp(foot(-radial));
        if dist(radial, v1) <= dist(-radial, v2) {
            [u, v1]
        } else {
            [(u + TAU / 2.0).rem_euclid(TAU), v2]
        }
    }

    /// A starting point for a surface without a closed-form projection: the nearest of samples.
    fn surface_start(
        &self,
        id: SurfaceId,
        surface: &Surface,
        p: Vec3,
        depth: usize,
    ) -> Result<[f64; 2], EvalError> {
        let domain = self.surface_domain_at(id, depth)?;
        let grid =
            |range: [f64; 2], knots: Option<&crate::model::nurbs::Knots>, n: usize| -> Vec<f64> {
                match knots {
                    Some(k) => {
                        let [lo, hi] = k.range();
                        let mut out: Vec<f64> = k
                            .values
                            .windows(2)
                            .filter(|w| w[1] > lo && w[0] < hi)
                            .flat_map(|w| {
                                let (a, b) = (w[0].max(lo), w[1].min(hi));
                                (0..3).map(move |i| a + (b - a) * f64::from(i) / 3.0)
                            })
                            .collect();
                        out.push(hi);
                        out
                    }
                    None => (0..=n)
                        .map(|i| range[0] + (range[1] - range[0]) * i as f64 / n as f64)
                        .collect(),
                }
            };
        let thin = |mut v: Vec<f64>, limit: usize| {
            if v.len() > limit {
                let step = v.len().div_ceil(limit);
                v = v.into_iter().step_by(step).collect();
            }
            v
        };
        let (us, vs): (Vec<f64>, Vec<f64>) = match &surface.kind {
            SurfaceKind::BSurface(b) => (
                thin(grid(domain.u, Some(&b.nurbs.u_knots), 0), 64),
                thin(grid(domain.v, Some(&b.nurbs.v_knots), 0), 64),
            ),
            SurfaceKind::Swept(s) => {
                let section = s.section.ok_or(EvalError::Missing(id.0))?;
                let c = self.curve(section).ok_or(EvalError::Missing(section.0))?;
                let us = self.curve_samples(section, c, p, depth + 1)?;
                return self.best_of(
                    id,
                    p,
                    depth,
                    us.into_iter().filter_map(|u| {
                        let cp = self.curve_eval_at(section, u, depth + 1).ok()?;
                        Some([u, vec::dot(vec::sub(p, cp.point), s.sweep)])
                    }),
                );
            }
            SurfaceKind::Spun(s) => {
                let profile = s.profile.ok_or(EvalError::Missing(id.0))?;
                let c = self.curve(profile).ok_or(EvalError::Missing(profile.0))?;
                let us: Vec<f64> = match &c.kind {
                    CurveKind::Line(l) => {
                        let reach = vec::dist(p, s.base) + vec::dist(l.origin, s.base);
                        (-16..=16).map(|k| f64::from(k) * reach / 16.0).collect()
                    }
                    _ => self.curve_samples(profile, c, p, depth + 1)?,
                };
                let [lo, hi] = domain.u;
                return self.best_of(
                    id,
                    p,
                    depth,
                    us.into_iter().map(|u| u.clamp(lo, hi)).filter_map(|u| {
                        let cp = self.curve_eval_at(profile, u, depth + 1).ok()?;
                        Some([u, spun_angle(s, cp.point, p)])
                    }),
                );
            }
            SurfaceKind::BlendedEdge(b) => {
                let spine = b.spine.ok_or(EvalError::Missing(id.0))?;
                let c = self.curve(spine).ok_or(EvalError::Missing(spine.0))?;
                let us = self.curve_samples(spine, c, p, depth + 1)?;
                let vs = [0.0, 0.25, 0.5, 0.75, 1.0];
                return self.best_of(
                    id,
                    p,
                    depth,
                    us.iter().flat_map(|&u| vs.iter().map(move |&v| [u, v])),
                );
            }
            _ => {
                let finite = |r: [f64; 2]| r[0].is_finite() && r[1].is_finite();
                if !finite(domain.u) || !finite(domain.v) {
                    return Err(EvalError::Degenerate(id.0));
                }
                (grid(domain.u, None, 16), grid(domain.v, None, 16))
            }
        };
        self.best_of(
            id,
            p,
            depth,
            us.iter().flat_map(|&u| vs.iter().map(move |&v| [u, v])),
        )
    }

    fn best_of(
        &self,
        id: SurfaceId,
        p: Vec3,
        depth: usize,
        candidates: impl Iterator<Item = [f64; 2]>,
    ) -> Result<[f64; 2], EvalError> {
        let mut best: Option<([f64; 2], f64)> = None;
        for uv in candidates.take(MAX_SAMPLES) {
            let Ok(s) = self.surface_eval_at(id, uv[0], uv[1], depth) else {
                continue;
            };
            let d = vec::dist(s.point, p);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((uv, d));
            }
        }
        best.map(|(uv, _)| uv).ok_or(EvalError::NoConvergence(id.0))
    }

    /// Gauss-Newton steps on `|S(u, v) - p|^2` from `uv`, with extensions for offsets and blends.
    fn refine_surface(
        &self,
        id: SurfaceId,
        p: Vec3,
        uv: [f64; 2],
        depth: usize,
    ) -> Result<([f64; 2], SurfacePoint), EvalError> {
        let domain = self.surface_domain_at(id, depth)?;
        let kind = self.surface(id).map(|s| &s.kind);
        let extended = matches!(kind, Some(SurfaceKind::Offset(_)));
        // A blend continues around its ball beyond the boundaries at v = 0 and 1.
        let v_free = matches!(kind, Some(SurfaceKind::BlendedEdge(_)));
        let keep = |[u, v]: [f64; 2]| {
            if extended {
                return [u, v];
            }
            let u = match domain.u_period {
                Some(_) => u,
                None => u.clamp(domain.u[0], domain.u[1]),
            };
            let v = match domain.v_period {
                Some(_) => v,
                None if v_free => v.clamp(domain.v[0] - 0.5, domain.v[1] + 0.5),
                None => v.clamp(domain.v[0], domain.v[1]),
            };
            [u, v]
        };
        let mut uv = keep(uv);
        let mut s = self.surface_eval_at(id, uv[0], uv[1], depth)?;
        let mut dist = vec::dist(s.point, p);
        let size = vec::norm(p).max(vec::norm(s.point)).max(1e-3);
        for _ in 0..STEPS {
            let r = vec::sub(p, s.point);
            let (a, b, c) = (
                vec::dot(s.du, s.du),
                vec::dot(s.du, s.dv),
                vec::dot(s.dv, s.dv),
            );
            let rhs = [vec::dot(r, s.du), vec::dot(r, s.dv)];
            let step = match vec::solve2_sym(a, b, c, rhs) {
                Some(step) => step,
                // At a degenerate point, move along the direction that is not degenerate.
                None if a > 0.0 => [rhs[0] / a, 0.0],
                None if c > 0.0 => [0.0, rhs[1] / c],
                None => break,
            };
            let mut scale = 1.0;
            let mut moved = false;
            for _ in 0..12 {
                let next = keep([uv[0] + step[0] * scale, uv[1] + step[1] * scale]);
                if next.map(f64::to_bits) == uv.map(f64::to_bits) && dist.is_finite() {
                    break;
                }
                let Ok(ns) = self.surface_eval_at(id, next[0], next[1], depth) else {
                    scale *= 0.5;
                    continue;
                };
                let nd = vec::dist(ns.point, p);
                if nd <= dist {
                    let moved_by = vec::dist(ns.point, s.point);
                    uv = next;
                    s = ns;
                    dist = nd;
                    moved = moved_by > STOP * size;
                    break;
                }
                scale *= 0.5;
            }
            if !moved {
                break;
            }
        }
        Ok((uv, s))
    }
}

fn projection(target: Vec3, [u, v]: [f64; 2], point: Vec3) -> SurfaceProjection {
    SurfaceProjection {
        u,
        v,
        point,
        distance: vec::dist(point, target),
    }
}

/// The angle `v` that turns the profile point `c` about a spun surface's axis nearest to `p`.
fn spun_angle(s: &SpunSurface, c: Vec3, p: Vec3) -> f64 {
    let perpendicular = |x: Vec3| {
        let q = vec::sub(x, s.base);
        vec::sub(q, vec::scale(s.axis, vec::dot(q, s.axis)))
    };
    let r = perpendicular(c);
    let rp = perpendicular(p);
    real::atan2(vec::dot(s.axis, vec::cross(r, rp)), vec::dot(r, rp)).rem_euclid(TAU)
}

/// How many of the nearest control points start a search on a B-surface or B-curve.
const NEAREST_POLES: usize = 6;

/// The Greville parameter of control point `i`: the mean of the `degree` knots after knot `i`,
/// near where that point has the most influence.
fn greville(knots: &crate::model::nurbs::Knots, i: usize) -> f64 {
    let k = knots.expanded();
    let p = knots.degree;
    let [lo, hi] = knots.range();
    let sum: f64 = k.iter().skip(i + 1).take(p).sum();
    (sum / p as f64).clamp(lo, hi)
}

/// Starts for projecting `p` onto a B-surface: the Greville parameters of the control points
/// nearest `p`.
fn nearest_poles(n: &crate::model::nurbs::NurbsSurface, p: Vec3) -> Vec<[f64; 2]> {
    let mut poles: Vec<(f64, usize, usize)> = (0..n.n_u())
        .flat_map(|i| (0..n.n_v()).map(move |j| (i, j)))
        .filter_map(|(i, j)| Some((vec::dist(n.pole(i, j)?.0, p), i, j)))
        .collect();
    let keep = NEAREST_POLES.min(poles.len());
    if keep == 0 {
        return Vec::new();
    }
    poles.select_nth_unstable_by(keep - 1, |a, b| a.0.total_cmp(&b.0));
    poles
        .iter()
        .take(keep)
        .map(|&(_, i, j)| [greville(&n.u_knots, i), greville(&n.v_knots, j)])
        .collect()
}

/// Starts for projecting `p` onto a B-curve: the Greville parameters of the control points
/// nearest `p`.
fn nearest_curve_poles(n: &crate::model::nurbs::NurbsCurve, p: Vec3) -> Vec<f64> {
    let mut poles: Vec<(f64, usize)> = n
        .poles()
        .into_iter()
        .enumerate()
        .map(|(i, q)| (vec::dist(q, p), i))
        .collect();
    let keep = NEAREST_POLES.min(poles.len());
    if keep == 0 {
        return Vec::new();
    }
    poles.select_nth_unstable_by(keep - 1, |a, b| a.0.total_cmp(&b.0));
    poles
        .iter()
        .take(keep)
        .map(|&(_, i)| greville(&n.knots, i))
        .collect()
}
