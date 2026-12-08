/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Points, derivatives, normals and parameter ranges of curves and surfaces.

use std::f64::consts::FRAC_PI_2;
use std::f64::consts::PI;
use std::f64::consts::TAU;

use crate::model::CurveId;
use crate::model::EdgeId;
use crate::model::Model;
use crate::model::Sense;
use crate::model::SurfaceId;
use crate::model::geometry::*;
use crate::model::real;
use crate::model::vec;
use crate::model::vec::Vec3;

/// Why a curve or surface could not be evaluated.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum EvalError {
    /// The node is not a curve or surface of the model, or one it refers to is missing.
    #[error("node {0} is not a usable curve or surface")]
    Missing(u32),
    /// Foreign geometry, blend boundary surfaces and unknown types have no evaluator.
    #[error("{type_name} {index} cannot be evaluated")]
    Unsupported {
        /// The node index of the curve or surface.
        index: u32,
        /// Its node type name, as `"PE_SURF"`.
        type_name: String,
    },
    /// Data that defines no curve or surface, such as a zero axis.
    #[error("{0} has degenerate data")]
    Degenerate(u32),
    /// References nest deeper than any real file does, as a cycle of references would.
    #[error("references from {0} nest too deeply")]
    Depth(u32),
    /// Moving a point onto two surfaces, or a ball onto a blend's supports, did not converge.
    #[error("{0}: the point could not be placed on its defining surfaces")]
    NoConvergence(u32),
    /// An edge without a curve.
    #[error("edge {0} has no curve")]
    NoCurve(u32),
}

/// A point on a curve with its first derivative by the parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvePoint {
    /// The point, in metres.
    pub point: Vec3,
    /// The first derivative of the point by the curve's parameter.
    pub derivative: Vec3,
}

/// A point on a surface with its first partial derivatives and unit normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfacePoint {
    /// The point, in metres.
    pub point: Vec3,
    /// The first derivative of the point by `u`.
    pub du: Vec3,
    /// The first derivative of the point by `v`.
    pub dv: Vec3,
    /// The natural normal `du x dv`, unit length, reversed when the surface's sense is
    /// negative. Where `du x dv` is zero, such as at a sphere's pole, its limit when the limit
    /// is known; `None` otherwise.
    pub normal: Option<Vec3>,
}

/// A curve's parameter range; either end may be infinite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveDomain {
    /// The lowest and highest parameter.
    pub range: [f64; 2],
    /// The period, for a periodic curve: evaluation repeats every period.
    pub period: Option<f64>,
}

/// A surface's parameter ranges; ends may be infinite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceDomain {
    /// The lowest and highest `u`.
    pub u: [f64; 2],
    /// The lowest and highest `v`.
    pub v: [f64; 2],
    /// The period in `u`, for a surface periodic in `u`.
    pub u_period: Option<f64>,
    /// The period in `v`, for a surface periodic in `v`.
    pub v_period: Option<f64>,
    /// Whether the boundary at the low and high end of `u` is a single point, as at a pole.
    pub u_degenerate: [bool; 2],
    /// Whether the boundary at the low and high end of `v` is a single point.
    pub v_degenerate: [bool; 2],
}

/// The parameters at an edge's ends on its curve, in the edge's direction: `start < end` when
/// the curve's sense is positive and `start > end` when negative. A closed edge spans a whole
/// period.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeBounds {
    /// The edge's curve.
    pub curve: CurveId,
    /// The curve parameter at the edge's start.
    pub start: f64,
    /// The curve parameter at the edge's end.
    pub end: f64,
}

/// How deeply curves and surfaces may refer to others.
pub(super) const MAX_DEPTH: usize = 12;

impl Model<'_> {
    /// The point and first derivative of a curve at `t`, with the reference's parametrisation.
    /// A periodic curve takes any `t`; others are evaluated outside their range where their
    /// formula allows it, and a B-curve clamps `t` to its range.
    pub fn curve_eval(&self, id: CurveId, t: f64) -> Result<CurvePoint, EvalError> {
        self.curve_eval_at(id, t, 0)
    }

    pub(crate) fn curve_eval_at(
        &self,
        id: CurveId,
        t: f64,
        depth: usize,
    ) -> Result<CurvePoint, EvalError> {
        if depth > MAX_DEPTH {
            return Err(EvalError::Depth(id.0));
        }
        let curve = self.curve(id).ok_or(EvalError::Missing(id.0))?;
        match &curve.kind {
            CurveKind::Line(l) => Ok(CurvePoint {
                point: vec::add_scaled(l.origin, l.direction, t),
                derivative: l.direction,
            }),
            CurveKind::Circle(c) => {
                Ok(conic(c.centre, c.x_axis, c.y_axis(), c.radius, c.radius, t))
            }
            CurveKind::Ellipse(e) => Ok(conic(
                e.centre,
                e.x_axis,
                e.y_axis(),
                e.major_radius,
                e.minor_radius,
                t,
            )),
            CurveKind::BCurve(b) => {
                let (point, derivative) = b.nurbs.eval(t);
                Ok(CurvePoint { point, derivative })
            }
            CurveKind::Intersection(_) => self.intersection_eval(id, t, depth),
            CurveKind::Trimmed(tc) => {
                let basis = tc.basis.ok_or(EvalError::Missing(id.0))?;
                self.curve_eval_at(basis, t, depth + 1)
            }
            CurveKind::Sp(sp) => {
                let (surface, nurbs) = sp_parts(id, sp)?;
                let (uv, duv) = nurbs.eval(t);
                let s = self.surface_eval_at(surface, uv[0], uv[1], depth + 1)?;
                Ok(CurvePoint {
                    point: s.point,
                    derivative: vec::add(vec::scale(s.du, duv[0]), vec::scale(s.dv, duv[1])),
                })
            }
            CurveKind::Pe(_) | CurveKind::Unknown { .. } => Err(EvalError::Unsupported {
                index: id.0,
                type_name: curve.kind.type_name().to_owned(),
            }),
        }
    }

    /// The parameter range and period of a curve.
    pub fn curve_domain(&self, id: CurveId) -> Result<CurveDomain, EvalError> {
        self.curve_domain_at(id, 0)
    }

    pub(crate) fn curve_domain_at(
        &self,
        id: CurveId,
        depth: usize,
    ) -> Result<CurveDomain, EvalError> {
        if depth > MAX_DEPTH {
            return Err(EvalError::Depth(id.0));
        }
        let curve = self.curve(id).ok_or(EvalError::Missing(id.0))?;
        let periodic = |range: [f64; 2], periodic: bool| CurveDomain {
            range,
            period: periodic.then(|| range[1] - range[0]),
        };
        match &curve.kind {
            CurveKind::Line(_) => Ok(periodic([f64::NEG_INFINITY, f64::INFINITY], false)),
            CurveKind::Circle(_) | CurveKind::Ellipse(_) => Ok(periodic([0.0, TAU], true)),
            CurveKind::BCurve(b) => Ok(periodic(b.nurbs.knots.range(), b.nurbs.knots.periodic)),
            CurveKind::Intersection(_) => self.intersection_domain(id, depth),
            CurveKind::Trimmed(tc) => Ok(periodic(
                [tc.parm_1.min(tc.parm_2), tc.parm_1.max(tc.parm_2)],
                false,
            )),
            CurveKind::Sp(sp) => {
                let (_, nurbs) = sp_parts(id, sp)?;
                Ok(periodic(nurbs.knots.range(), nurbs.knots.periodic))
            }
            CurveKind::Pe(_) | CurveKind::Unknown { .. } => Err(EvalError::Unsupported {
                index: id.0,
                type_name: curve.kind.type_name().to_owned(),
            }),
        }
    }

    /// The direction an edge on the curve runs: the curve's sense, times its basis curve's
    /// direction for a trimmed curve, whose parameter is the basis parameter.
    pub fn curve_direction(&self, id: CurveId) -> Result<Sense, EvalError> {
        let mut sense = Sense::Positive;
        let mut at = id;
        for _ in 0..=MAX_DEPTH {
            let curve = self.curve(at).ok_or(EvalError::Missing(at.0))?;
            sense = sense.times(curve.sense);
            match &curve.kind {
                CurveKind::Trimmed(tc) => at = tc.basis.ok_or(EvalError::Missing(at.0))?,
                _ => return Ok(sense),
            }
        }
        Err(EvalError::Depth(id.0))
    }

    /// The point, partial derivatives and normal of a surface at `(u, v)`, with the reference's
    /// parametrisation.
    pub fn surface_eval(&self, id: SurfaceId, u: f64, v: f64) -> Result<SurfacePoint, EvalError> {
        self.surface_eval_at(id, u, v, 0)
    }

    pub(crate) fn surface_eval_at(
        &self,
        id: SurfaceId,
        u: f64,
        v: f64,
        depth: usize,
    ) -> Result<SurfacePoint, EvalError> {
        if depth > MAX_DEPTH {
            return Err(EvalError::Depth(id.0));
        }
        let surface = self.surface(id).ok_or(EvalError::Missing(id.0))?;
        let natural = self.natural_eval(id, surface, u, v, depth)?;
        Ok(SurfacePoint {
            normal: natural.normal.map(|n| vec::scale(n, surface.sense.sign())),
            ..natural
        })
    }

    /// The surface point with its natural normal, before the surface's sense is applied.
    fn natural_eval(
        &self,
        id: SurfaceId,
        surface: &Surface,
        u: f64,
        v: f64,
        depth: usize,
    ) -> Result<SurfacePoint, EvalError> {
        let point = |point: Vec3, du: Vec3, dv: Vec3| SurfacePoint {
            point,
            du,
            dv,
            normal: vec::unit(vec::cross(du, dv)),
        };
        match &surface.kind {
            SurfaceKind::Plane(p) => {
                let y = vec::cross(p.normal, p.x_axis);
                Ok(point(
                    vec::add(vec::add_scaled(p.origin, p.x_axis, u), vec::scale(y, v)),
                    p.x_axis,
                    y,
                ))
            }
            SurfaceKind::Cylinder(c) => {
                let (rho, drho) = ring(c.x_axis, vec::cross(c.axis, c.x_axis), u);
                Ok(point(
                    vec::add(
                        vec::add_scaled(c.origin, rho, c.radius),
                        vec::scale(c.axis, v),
                    ),
                    vec::scale(drho, c.radius),
                    c.axis,
                ))
            }
            SurfaceKind::Cone(c) => {
                if c.cos_half_angle == 0.0 {
                    return Err(EvalError::Degenerate(id.0));
                }
                let tan = c.sin_half_angle / c.cos_half_angle;
                let (rho, drho) = ring(c.x_axis, vec::cross(c.axis, c.x_axis), u);
                let radius = c.radius + v * tan;
                let du = vec::scale(drho, radius);
                let dv = vec::add_scaled(c.axis, rho, tan);
                let mut p = point(
                    vec::add_scaled(vec::add_scaled(c.origin, c.axis, v), rho, radius),
                    du,
                    dv,
                );
                if p.normal.is_none() {
                    // At the apex: the limit from the half in use.
                    p.normal = vec::unit(vec::sub(
                        vec::scale(rho, c.cos_half_angle),
                        vec::scale(c.axis, c.sin_half_angle),
                    ));
                }
                Ok(p)
            }
            SurfaceKind::Sphere(s) => {
                let (rho, drho) = ring(s.x_axis, vec::cross(s.axis, s.x_axis), u);
                let (sv, cv) = real::sin_cos(v);
                let radial = vec::add(vec::scale(rho, cv), vec::scale(s.axis, sv));
                Ok(SurfacePoint {
                    point: vec::add_scaled(s.centre, radial, s.radius),
                    du: vec::scale(drho, s.radius * cv),
                    dv: vec::scale(
                        vec::add(vec::scale(rho, -sv), vec::scale(s.axis, cv)),
                        s.radius,
                    ),
                    normal: vec::unit(vec::scale(radial, s.radius.signum())),
                })
            }
            SurfaceKind::Torus(t) => {
                let (rho, drho) = ring(t.x_axis, vec::cross(t.axis, t.x_axis), u);
                let (sv, cv) = real::sin_cos(v);
                let (a, b) = (t.major_radius, t.minor_radius);
                let radius = a + b * cv;
                let tube = vec::add(vec::scale(rho, cv), vec::scale(t.axis, sv));
                let mut normal = vec::unit(vec::scale(tube, radius.signum() * b.signum()));
                if radius == 0.0 {
                    normal = None;
                }
                Ok(SurfacePoint {
                    point: vec::add(
                        vec::add_scaled(t.centre, rho, radius),
                        vec::scale(t.axis, b * sv),
                    ),
                    du: vec::scale(drho, radius),
                    dv: vec::scale(vec::add(vec::scale(rho, -sv), vec::scale(t.axis, cv)), b),
                    normal,
                })
            }
            SurfaceKind::BSurface(b) => {
                let (p, du, dv) = b.nurbs.eval(u, v);
                let mut sp = point(p, du, dv);
                if sp.normal.is_none() {
                    sp.normal = self.limit_normal(id, u, v, depth);
                }
                Ok(sp)
            }
            SurfaceKind::Offset(o) => {
                let base_id = o.surface.ok_or(EvalError::Missing(id.0))?;
                let domain = self.surface_domain_at(base_id, depth + 1)?;
                let offset_at = |u: f64, v: f64| -> Result<(Vec3, Option<Vec3>), EvalError> {
                    let base = self.extended_base_eval(base_id, u, v, &domain, depth + 1)?;
                    let n = base.normal.ok_or(EvalError::Degenerate(id.0))?;
                    let natural = self.surface(base_id).map(|s| vec::scale(n, s.sense.sign()));
                    Ok((vec::add_scaled(base.point, n, o.offset), natural))
                };
                let (p, normal) = offset_at(u, v)?;
                let du = central(
                    |s| offset_at(s, v).map(|x| x.0),
                    u,
                    difference_step(domain.u, u),
                )?;
                let dv = central(
                    |s| offset_at(u, s).map(|x| x.0),
                    v,
                    difference_step(domain.v, v),
                )?;
                Ok(SurfacePoint {
                    point: p,
                    du,
                    dv,
                    normal,
                })
            }
            SurfaceKind::Swept(s) => {
                let section = s.section.ok_or(EvalError::Missing(id.0))?;
                let c = self.curve_eval_at(section, u, depth + 1)?;
                Ok(point(
                    vec::add_scaled(c.point, s.sweep, v),
                    c.derivative,
                    s.sweep,
                ))
            }
            SurfaceKind::Spun(s) => {
                let profile = s.profile.ok_or(EvalError::Missing(id.0))?;
                let c = self.curve_eval_at(profile, u, depth + 1)?;
                let q = vec::sub(c.point, s.base);
                let z = vec::scale(s.axis, vec::dot(q, s.axis));
                let r = vec::sub(q, z);
                let dz = vec::scale(s.axis, vec::dot(c.derivative, s.axis));
                let dr = vec::sub(c.derivative, dz);
                let (sv, cv) = real::sin_cos(v);
                let ar = vec::cross(s.axis, r);
                let adr = vec::cross(s.axis, dr);
                let p = vec::add(
                    vec::add(vec::add(s.base, z), vec::scale(r, cv)),
                    vec::scale(ar, sv),
                );
                let du = vec::add(vec::add(dz, vec::scale(dr, cv)), vec::scale(adr, sv));
                let dv = vec::add(vec::scale(r, -sv), vec::scale(ar, cv));
                let mut sp = point(p, du, dv);
                if sp.normal.is_none() {
                    sp.normal = self.limit_normal(id, u, v, depth);
                }
                Ok(sp)
            }
            SurfaceKind::BlendedEdge(_) => self.blend_eval(id, u, v, depth),
            SurfaceKind::BlendBound(_) | SurfaceKind::Pe(_) | SurfaceKind::Unknown { .. } => {
                Err(EvalError::Unsupported {
                    index: id.0,
                    type_name: surface.kind.type_name().to_owned(),
                })
            }
        }
    }

    fn extended_base_eval(
        &self,
        id: SurfaceId,
        u: f64,
        v: f64,
        domain: &SurfaceDomain,
        depth: usize,
    ) -> Result<SurfacePoint, EvalError> {
        let boundary = |t, [lo, hi]: [f64; 2], period: Option<f64>| match period {
            None if t < lo => lo,
            None if t > hi => hi,
            _ => t,
        };
        let uc = boundary(u, domain.u, domain.u_period);
        let vc = boundary(v, domain.v, domain.v_period);
        let mut base = self.surface_eval_at(id, uc, vc, depth)?;
        if u != uc {
            base.point = vec::add_scaled(base.point, base.du, u - uc);
        }
        if v != vc {
            base.point = vec::add_scaled(base.point, base.dv, v - vc);
        }
        Ok(base)
    }

    /// The natural normal near `(u, v)` where `du x dv` vanishes there: the normal a small step
    /// into the domain, which is the limit at a degenerate boundary.
    fn limit_normal(&self, id: SurfaceId, u: f64, v: f64, depth: usize) -> Option<Vec3> {
        let domain = self.surface_domain_at(id, depth).ok()?;
        let step = |range: [f64; 2], x: f64| {
            let span = range[1] - range[0];
            let h = if span.is_finite() { span * 1e-7 } else { 1e-7 };
            if x + h <= range[1] { h } else { -h }
        };
        let (hu, hv) = (step(domain.u, u), step(domain.v, v));
        let surface = self.surface(id)?;
        [(0.0, hv), (hu, 0.0), (hu, hv)]
            .into_iter()
            .find_map(|(du, dv)| {
                let p = self.natural_eval_shallow(id, surface, u + du, v + dv, depth)?;
                vec::unit(vec::cross(p.0, p.1))
            })
    }

    /// The partial derivatives without a normal, for `limit_normal`.
    fn natural_eval_shallow(
        &self,
        id: SurfaceId,
        surface: &Surface,
        u: f64,
        v: f64,
        depth: usize,
    ) -> Option<(Vec3, Vec3)> {
        match &surface.kind {
            SurfaceKind::BSurface(b) => {
                let (_, du, dv) = b.nurbs.eval(u, v);
                Some((du, dv))
            }
            SurfaceKind::Spun(_) => {
                let p = self.natural_eval(id, surface, u, v, depth + 1).ok()?;
                Some((p.du, p.dv))
            }
            _ => None,
        }
    }

    /// The parameter ranges, periods and degenerate boundaries of a surface.
    pub fn surface_domain(&self, id: SurfaceId) -> Result<SurfaceDomain, EvalError> {
        self.surface_domain_at(id, 0)
    }

    pub(crate) fn surface_domain_at(
        &self,
        id: SurfaceId,
        depth: usize,
    ) -> Result<SurfaceDomain, EvalError> {
        if depth > MAX_DEPTH {
            return Err(EvalError::Depth(id.0));
        }
        let surface = self.surface(id).ok_or(EvalError::Missing(id.0))?;
        const ALL: [f64; 2] = [f64::NEG_INFINITY, f64::INFINITY];
        let domain = |u, v, u_period, v_period| SurfaceDomain {
            u,
            v,
            u_period,
            v_period,
            u_degenerate: [false; 2],
            v_degenerate: [false; 2],
        };
        match &surface.kind {
            SurfaceKind::Plane(_) => Ok(domain(ALL, ALL, None, None)),
            SurfaceKind::Cylinder(_) => Ok(domain([0.0, TAU], ALL, Some(TAU), None)),
            SurfaceKind::Cone(c) => {
                let mut d = domain([0.0, TAU], ALL, Some(TAU), None);
                if c.sin_half_angle != 0.0 {
                    // The apex, where radius + v tan(a) = 0.
                    let apex = -c.radius * c.cos_half_angle / c.sin_half_angle;
                    if c.sin_half_angle > 0.0 {
                        d.v = [apex, f64::INFINITY];
                        d.v_degenerate = [true, false];
                    } else {
                        d.v = [f64::NEG_INFINITY, apex];
                        d.v_degenerate = [false, true];
                    }
                }
                Ok(d)
            }
            SurfaceKind::Sphere(_) => {
                let mut d = domain([0.0, TAU], [-FRAC_PI_2, FRAC_PI_2], Some(TAU), None);
                d.v_degenerate = [true, true];
                Ok(d)
            }
            SurfaceKind::Torus(t) => {
                let (a, b) = (t.major_radius, t.minor_radius.abs());
                if a > b {
                    Ok(domain([0.0, TAU], [-PI, PI], Some(TAU), Some(TAU)))
                } else if b > 0.0 && a.abs() <= b {
                    let half = real::acos((-a / b).clamp(-1.0, 1.0));
                    let mut d = domain([0.0, TAU], [-half, half], Some(TAU), None);
                    d.v_degenerate = [true, true];
                    Ok(d)
                } else {
                    Err(EvalError::Degenerate(id.0))
                }
            }
            SurfaceKind::BSurface(b) => {
                let n = &b.nurbs;
                let (u, v) = (n.u_knots.range(), n.v_knots.range());
                let mut d = domain(
                    u,
                    v,
                    n.u_knots.periodic.then(|| u[1] - u[0]),
                    n.v_knots.periodic.then(|| v[1] - v[0]),
                );
                d.u_degenerate =
                    [0, n.n_u() - 1].map(|i| collapsed((0..n.n_v()).map(|j| n.pole(i, j))));
                d.v_degenerate =
                    [0, n.n_v() - 1].map(|j| collapsed((0..n.n_u()).map(|i| n.pole(i, j))));
                Ok(d)
            }
            SurfaceKind::Offset(o) => {
                let base = o.surface.ok_or(EvalError::Missing(id.0))?;
                let mut d = self.surface_domain_at(base, depth + 1)?;
                // An offset of a degenerate boundary is a circle, not a point.
                d.u_degenerate = [false; 2];
                d.v_degenerate = [false; 2];
                Ok(d)
            }
            SurfaceKind::Swept(s) => {
                let section = s.section.ok_or(EvalError::Missing(id.0))?;
                let c = self.curve_domain_at(section, depth + 1)?;
                Ok(domain(c.range, ALL, c.period, None))
            }
            SurfaceKind::Spun(s) => {
                let profile = s.profile.ok_or(EvalError::Missing(id.0))?;
                let c = self.curve_domain_at(profile, depth + 1)?;
                let mut u = c.range;
                let mut u_period = c.period;
                let mut u_degenerate = [false; 2];
                if let Some(start) = s.start_param {
                    u[0] = start;
                    u_degenerate[0] = true;
                    u_period = None;
                }
                if let Some(end) = s.end_param {
                    u[1] = end;
                    u_degenerate[1] = true;
                    u_period = None;
                }
                let mut d = domain(u, [0.0, TAU], u_period, Some(TAU));
                d.u_degenerate = u_degenerate;
                Ok(d)
            }
            SurfaceKind::BlendedEdge(b) => {
                let spine = b.spine.ok_or(EvalError::Missing(id.0))?;
                let c = self.curve_domain_at(spine, depth + 1)?;
                Ok(domain(c.range, [0.0, 1.0], c.period, None))
            }
            SurfaceKind::BlendBound(_) | SurfaceKind::Pe(_) | SurfaceKind::Unknown { .. } => {
                Err(EvalError::Unsupported {
                    index: id.0,
                    type_name: surface.kind.type_name().to_owned(),
                })
            }
        }
    }

    /// An edge's parameters on its curve at its start and end vertices; see [`EdgeBounds`].
    pub fn edge_bounds(&self, edge: EdgeId) -> Result<EdgeBounds, EvalError> {
        let e = self.edge(edge).ok_or(EvalError::Missing(edge.0))?;
        let curve = e.curve.ok_or(EvalError::NoCurve(edge.0))?;
        let sign = self.curve_direction(curve)?.sign();
        let domain = self.curve_domain(curve)?;
        let points = (|| {
            let start = self.vertex(e.start?)?.point?;
            let end = self.vertex(e.end?)?.point?;
            Some((start, end))
        })();
        // The whole curve, or a trimmed curve's trimmed part, for an edge that is a ring or that
        // starts and ends at one vertex on a curve that is not periodic.
        let whole = || -> Result<EdgeBounds, EvalError> {
            if let Some([start, end]) = self.trimmed_span(curve) {
                return Ok(EdgeBounds { curve, start, end });
            }
            let [lo, hi] = domain.range;
            if !(lo.is_finite() && hi.is_finite()) {
                return Err(EvalError::Degenerate(edge.0));
            }
            let (start, end) = if sign > 0.0 { (lo, hi) } else { (hi, lo) };
            Ok(EdgeBounds { curve, start, end })
        };
        let Some((start_point, end_point)) = points else {
            return whole();
        };
        if domain.period.is_none() && e.start == e.end {
            return whole();
        }
        let start = self.curve_project(curve, start_point, None)?.t;
        let mut end = self.curve_project(curve, end_point, None)?.t;
        if let Some(period) = domain.period {
            let ahead = (sign * (end - start)).rem_euclid(period);
            let closed = e.start == e.end;
            // A closed edge spans the period; a projection a rounding short of the start counts.
            let ahead = if closed && (ahead < period * 1e-9 || period - ahead < period * 1e-9) {
                period
            } else {
                ahead
            };
            end = start + sign * ahead;
        }
        Ok(EdgeBounds { curve, start, end })
    }
}

impl Model<'_> {
    pub(super) fn resolve_ring_trims(&mut self) {
        let trims: Vec<_> = self
            .edges()
            .filter(|e| e.curve.is_none() && e.start.is_none() && e.end.is_none())
            .filter_map(|e| Some((e, e.tolerance?)))
            .filter(|(_, tolerance)| tolerance.is_finite() && *tolerance > 0.0)
            .flat_map(|(edge, tolerance)| {
                self.edge_fins(edge.id)
                    .filter_map(move |fin| Some((fin.curve?, tolerance)))
            })
            .filter_map(|(curve, tolerance)| Some((curve, self.ring_trim_range(curve, tolerance)?)))
            .collect();
        for (id, [start, end]) in trims {
            if let Some(CurveKind::Trimmed(trim)) = self.curves.get_mut(&id.0).map(|c| &mut c.kind)
            {
                trim.parm_1 = start;
                trim.parm_2 = end;
            }
        }
    }

    fn ring_trim_range(&self, id: CurveId, tolerance: f64) -> Option<[f64; 2]> {
        /// Relative rounding allowance for a stored parameter or a difference of parameters.
        const PARAMETER_ROUNDING: f64 = 1e-12;
        let CurveKind::Trimmed(trim) = &self.curve(id)?.kind else {
            return None;
        };
        let sp = self.curve(trim.basis?)?;
        let CurveKind::Sp(basis) = &sp.kind else {
            return None;
        };
        let (surface, nurbs) = sp_parts(sp.id, basis).ok()?;
        if nurbs.knots.periodic || sp.sense != Sense::Negative {
            return None;
        }
        let [lo, hi] = nurbs.knots.range();
        let equal = |a: f64, b: f64, size: f64| (a - b).abs() <= PARAMETER_ROUNDING * size;
        let size = lo.abs().max(hi.abs());
        if trim.parm_2 >= lo
            || !equal(trim.parm_1, lo, size)
            || !equal(trim.parm_2, lo - (hi - lo), size)
        {
            return None;
        }

        // The spline is open in UV but one turn on the surface can close it in 3D.
        let domain = self.surface_domain(surface).ok()?;
        let (first, _) = nurbs.eval(hi);
        let (last, _) = nurbs.eval(lo);
        let wraps = |axis: usize, period: Option<f64>| {
            let other = 1 - axis;
            period.is_some_and(|p| equal((last[axis] - first[axis]).abs(), p, p))
                && equal(
                    first[other],
                    last[other],
                    first[other].abs().max(last[other].abs()),
                )
        };
        if !(wraps(0, domain.u_period) || wraps(1, domain.v_period)) {
            return None;
        }
        let start = self.surface_eval(surface, first[0], first[1]).ok()?.point;
        let end = self.surface_eval(surface, last[0], last[1]).ok()?.point;
        (vec::dist(start, end) <= tolerance
            && vec::dist(start, trim.point_1) <= tolerance
            && vec::dist(end, trim.point_2) <= tolerance)
            .then_some([hi, lo])
    }

    /// A trimmed curve's parameters in the direction it runs: from `parm_1` to `parm_2` when its
    /// sense is positive, else back. `None` for other curves.
    pub(crate) fn trimmed_span(&self, curve: CurveId) -> Option<[f64; 2]> {
        let c = self.curve(curve)?;
        let CurveKind::Trimmed(tc) = &c.kind else {
            return None;
        };
        Some(match c.sense {
            Sense::Positive => [tc.parm_1, tc.parm_2],
            Sense::Negative => [tc.parm_2, tc.parm_1],
        })
    }
}

/// `centre + a X cos t + b Y sin t` and its derivative.
fn conic(centre: Vec3, x: Vec3, y: Vec3, a: f64, b: f64, t: f64) -> CurvePoint {
    let (s, c) = real::sin_cos(t);
    CurvePoint {
        point: vec::add(vec::add_scaled(centre, x, a * c), vec::scale(y, b * s)),
        derivative: vec::add(vec::scale(x, -a * s), vec::scale(y, b * c)),
    }
}

/// `X cos u + Y sin u` and its derivative.
fn ring(x: Vec3, y: Vec3, u: f64) -> (Vec3, Vec3) {
    let (s, c) = real::sin_cos(u);
    (
        vec::add(vec::scale(x, c), vec::scale(y, s)),
        vec::add(vec::scale(x, -s), vec::scale(y, c)),
    )
}

/// The derivative of `f` at `x` by a central difference.
fn central(f: impl Fn(f64) -> Result<Vec3, EvalError>, x: f64, h: f64) -> Result<Vec3, EvalError> {
    let a = f(x - h)?;
    let b = f(x + h)?;
    Ok(vec::scale(vec::sub(b, a), 0.5 / h))
}

/// The step of a central difference in a parameter with this range: a millionth of the range,
/// or of the parameter's size when the range is unbounded.
pub(crate) fn difference_step(range: [f64; 2], x: f64) -> f64 {
    /// Small enough that the difference's truncation error is far below the derivative, large
    /// enough that rounding in the two points stays far below it too.
    const RELATIVE_STEP: f64 = 1e-6;
    let span = range[1] - range[0];
    if span.is_finite() && span > 0.0 {
        RELATIVE_STEP * span
    } else {
        RELATIVE_STEP * x.abs().max(1.0)
    }
}

/// Whether all the points are the same, to a rounding of their size: a boundary of a B-surface
/// that collapses to a point.
fn collapsed(mut points: impl Iterator<Item = Option<(Vec3, f64)>>) -> bool {
    /// The relative spread of coincident control points written by a CAD system.
    const COINCIDENT: f64 = 1e-12;
    let Some(Some((first, _))) = points.next() else {
        return false;
    };
    let size = vec::norm(first).max(1e-3);
    points.all(|p| p.is_some_and(|(p, _)| vec::dist(p, first) <= COINCIDENT * size))
}

fn sp_parts(
    id: CurveId,
    sp: &SpCurve,
) -> Result<(SurfaceId, &crate::model::nurbs::NurbsCurve), EvalError> {
    let surface = sp.surface.ok_or(EvalError::Missing(id.0))?;
    let nurbs = sp.nurbs.as_ref().ok_or(EvalError::Missing(id.0))?;
    if nurbs.dim != 2 {
        return Err(EvalError::Degenerate(id.0));
    }
    Ok((surface, nurbs))
}
