/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Rolling-ball blends, evaluated from the reference's definition.
//!
//! At spine parameter `u` the ball's centre is `C(u)` and its radius `r = |range|`. It touches
//! each supporting surface at the foot of `C(u)` on it, `B_k(u)`. With `X` the unit vector from
//! `C` to the foot on the surface where `v = 0` and `Y` the unit vector perpendicular to it
//! towards the other foot, at angle `a` from `X`:
//! `R(u, v) = C(u) + r (X cos(v a) + Y sin(v a))`. The feet are found by projecting the centre,
//! starting from feet found along the spine when first needed. `dR/du` is a central difference.
//!
//! Where the spine ends at a terminator, the supports touch and the ball touches both at one
//! point: the angle is 0 and the cross-section is that point for every `v`. There `dR/dv` is zero
//! and the normal is the limit of the normals beside it, along `X`.

use crate::model::CurveId;
use crate::model::Model;
use crate::model::Sense;
use crate::model::SurfaceId;
use crate::model::eval::CurvePoint;
use crate::model::eval::EvalError;
use crate::model::eval::SurfacePoint;
use crate::model::geometry::*;
use crate::model::intersection::cached;
use crate::model::project::SurfaceProjection;
use crate::model::real;
use crate::model::vec;
use crate::model::vec::Vec3;

/// The feet of the ball on each supporting surface at sample points of the spine.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BlendFit {
    pub params: Vec<f64>,
    pub feet: Vec<[[f64; 2]; 2]>,
}

/// How many spine samples a blend's fit takes when the spine is not an intersection.
const FIT_SAMPLES: usize = 32;

/// The arc between the feet, as a fraction of the model's precision, below which a cross-section
/// is one point.
const POINT_SECTION: f64 = 1e-3;

/// A distance along the spine this small relative to the coordinates' size ends the search for
/// the normal plane through a point: it is below the coordinates' rounding.
const STOP: f64 = 1e-15;

impl Model<'_> {
    pub(super) fn cliff_edge_spine(&self, id: SurfaceId) -> Option<CurveId> {
        match &self.surface(id)?.kind {
            SurfaceKind::BlendedEdge(b) if b.blend_type == b'R' && b.range == [0.0; 2] => b.spine,
            _ => None,
        }
    }

    fn blend_parts(
        &self,
        id: SurfaceId,
    ) -> Result<(&BlendedEdge, CurveId, [SurfaceId; 2]), EvalError> {
        let surface = self.surface(id).ok_or(EvalError::Missing(id.0))?;
        let SurfaceKind::BlendedEdge(b) = &surface.kind else {
            return Err(EvalError::Missing(id.0));
        };
        let spine = b.spine.ok_or(EvalError::Missing(id.0))?;
        let [Some(s0), Some(s1)] = b.surfaces else {
            return Err(EvalError::Missing(id.0));
        };
        Ok((b, spine, [s0, s1]))
    }

    pub(crate) fn blend_fit(&self, id: SurfaceId, depth: usize) -> Result<&BlendFit, EvalError> {
        let cell = self.blends.get(&id.0).ok_or(EvalError::Missing(id.0))?;
        cached(cell, self, id.0, || {
            let (_, spine, supports) = self.blend_parts(id)?;
            let params = match self.curve(spine).map(|c| &c.kind) {
                Some(CurveKind::Intersection(_)) => self.chart_parameters(spine, depth + 1)?,
                _ => {
                    let d = self.curve_domain_at(spine, depth + 1)?;
                    let [lo, hi] = d.range;
                    if !(lo.is_finite() && hi.is_finite()) {
                        return Err(EvalError::Degenerate(id.0));
                    }
                    (0..=FIT_SAMPLES)
                        .map(|i| lo + (hi - lo) * i as f64 / FIT_SAMPLES as f64)
                        .collect()
                }
            };
            let mut feet: Vec<[[f64; 2]; 2]> = Vec::with_capacity(params.len());
            for &t in &params {
                let centre = self.curve_eval_at(spine, t, depth + 1)?.point;
                let mut here = [[0.0; 2]; 2];
                for k in 0..2 {
                    let hint = feet.last().map(|f| f[k]);
                    let found = self.surface_project_at(supports[k], centre, hint, depth + 1)?;
                    here[k] = [found.u, found.v];
                }
                feet.push(here);
            }
            Ok(BlendFit { params, feet })
        })
    }

    /// The ball's centre and its feet on the supports at spine parameter `u`, the feet in the
    /// order `v = 0`, `v = 1`, and the radius.
    fn blend_frame(
        &self,
        id: SurfaceId,
        u: f64,
        depth: usize,
    ) -> Result<(Vec3, [Vec3; 2], f64), EvalError> {
        let (b, spine, supports) = self.blend_parts(id)?;
        let fit = self.blend_fit(id, depth)?;
        let centre = self.curve_eval_at(spine, u, depth + 1)?.point;
        let nearest = fit
            .params
            .iter()
            .enumerate()
            .min_by(|a, c| (a.1 - u).abs().total_cmp(&(c.1 - u).abs()))
            .map(|(i, _)| i)
            .ok_or(EvalError::Degenerate(id.0))?;
        let mut feet = [[0.0; 3]; 2];
        for k in 0..2 {
            let found = self.surface_project_at(
                supports[k],
                centre,
                Some(fit.feet[nearest][k]),
                depth + 1,
            )?;
            feet[k] = self.ball_foot(supports[k], b.range[k], centre, found, depth);
        }
        let spine_negative = self
            .curve(spine)
            .is_some_and(|c| c.sense == Sense::Negative);
        if !spine_negative {
            feet.swap(0, 1);
        }
        let radius = 0.5 * (b.range[0].abs() + b.range[1].abs());
        Ok((centre, feet, radius))
    }

    /// Where a ball centred at `centre` touches a support whose offset by `range` holds the
    /// centre, given the support's point nearest the centre. That is the foot unless it is not at
    /// the distance `|range|`: a concave support that curves more tightly than the ball (a fillet
    /// smaller than the ball) holds the centre itself, and the ball touches it on the far side.
    /// There the foot is the point the normal line through the centre meets at `|range|`.
    fn ball_foot(
        &self,
        support: SurfaceId,
        range: f64,
        centre: Vec3,
        nearest: SurfaceProjection,
        depth: usize,
    ) -> Vec3 {
        if self.cliff_edge_spine(support).is_some()
            || (nearest.distance - range.abs()).abs() <= 0.5 * range.abs()
        {
            return nearest.point;
        }
        // The support's point at `uv`, how far its offset there is from the centre, and its
        // normal.
        let miss = |uv: [f64; 2]| -> Option<(Vec3, f64, Vec3)> {
            let at = self
                .surface_eval_at(support, uv[0], uv[1], depth + 1)
                .ok()?;
            let n = at.normal?;
            Some((
                at.point,
                vec::dist(vec::add_scaled(at.point, n, range), centre),
                n,
            ))
        };
        let hint = [nearest.u, nearest.v];
        let Some((_, nearest_miss, normal)) = miss(hint) else {
            return nearest.point;
        };
        [range, -range]
            .into_iter()
            .filter_map(|step| {
                let target = vec::add_scaled(centre, normal, step);
                let found = self
                    .surface_project_at(support, target, Some(hint), depth + 1)
                    .ok()?;
                miss([found.u, found.v])
            })
            .filter(|&(_, m, _)| m < nearest_miss)
            .min_by(|a, c| a.1.total_cmp(&c.1))
            .map_or(nearest.point, |(p, _, _)| p)
    }

    /// The spine parameter near `u` at which `p - C(u)` is orthogonal to the spine, by secant
    /// steps on that product. The nearest-point refinement converges slowly for a point at the
    /// ball's radius from a spine that curves with a radius near the ball's.
    fn normal_plane_parameter(&self, spine: CurveId, p: Vec3, u: f64, depth: usize) -> f64 {
        /// The most secant steps.
        const STEPS: usize = 12;
        let Ok(domain) = self.curve_domain_at(spine, depth + 1) else {
            return u;
        };
        let keep = |t: f64| match domain.period {
            Some(_) => t,
            None => t.clamp(domain.range[0], domain.range[1]),
        };
        // At an end of the spine the nearest point is the end itself, not a point whose normal
        // plane holds `p`: a point beyond the end, or at a terminator where the ball closes to a
        // point.
        if domain.period.is_none() && (u <= domain.range[0] || u >= domain.range[1]) {
            return u;
        }
        // The length of `p - C(t)` along the spine's unit tangent, and the spine's speed.
        let along = |t: f64| -> Option<(f64, f64)> {
            let c = self.curve_eval_at(spine, t, depth + 1).ok()?;
            let speed = vec::norm(c.derivative);
            (speed > 0.0 && speed.is_finite())
                .then(|| (vec::dot(vec::sub(p, c.point), c.derivative) / speed, speed))
        };
        let Some((start, speed)) = along(u) else {
            return u;
        };
        let stop = STOP * vec::norm(p).max(1e-3);
        if start.abs() <= stop {
            return u;
        }
        let (mut t0, mut g0) = (u, start);
        let mut t1 = keep(u + start / speed);
        let mut best = (u, start.abs());
        for _ in 0..STEPS {
            let Some((g1, _)) = along(t1) else { break };
            if g1.is_finite() && g1.abs() < best.1 {
                best = (t1, g1.abs());
            }
            if g1.abs() <= stop || g1 == g0 {
                break;
            }
            let next = keep(t1 - g1 * (t1 - t0) / (g1 - g0));
            if !next.is_finite() || next == t1 {
                break;
            }
            (t0, g0, t1) = (t1, g1, next);
        }
        best.0
    }

    /// The ball's cross-section at spine parameter `u`.
    fn blend_section(&self, id: SurfaceId, u: f64, depth: usize) -> Result<Section, EvalError> {
        let (centre, feet, radius) = self.blend_frame(id, u, depth)?;
        let x = vec::unit(vec::sub(feet[0], centre)).ok_or(EvalError::Degenerate(id.0))?;
        let e = vec::sub(feet[1], centre);
        let threshold = POINT_SECTION * self.precision();
        // A subtraction along x can leave a radial rounding error when the feet coincide.
        let axis = vec::cross(x, e);
        let angle = real::atan2(vec::norm(axis), vec::dot(e, x));
        let turn = vec::unit(axis)
            .filter(|_| angle * radius > threshold)
            .map(|axis| (vec::cross(axis, x), angle));
        Ok(Section {
            centre,
            radius,
            x,
            turn,
        })
    }

    /// The point of a blend nearest to `p`: the spine point whose normal plane holds `p`, then
    /// the angle of `p` round the ball there. `hint` is a start for the spine parameter. Where
    /// the cross-section is a single point, `v` is 0.
    pub(crate) fn blend_project(
        &self,
        id: SurfaceId,
        p: Vec3,
        hint: Option<f64>,
        depth: usize,
    ) -> Result<([f64; 2], SurfacePoint), EvalError> {
        if let Some(spine) = self.cliff_edge_spine(id) {
            let found = self.curve_project_at(spine, p, hint, depth + 1)?;
            let at = self.curve_eval_at(spine, found.t, depth + 1)?;
            return Ok(([found.t, 0.0], cliff_edge_point(at)));
        }
        let (_, spine, _) = self.blend_parts(id)?;
        let u = self.curve_project_at(spine, p, hint, depth + 1)?.t;
        let u = self.normal_plane_parameter(spine, p, u, depth);
        let section = self.blend_section(id, u, depth)?;
        let v = section.turn.map_or(0.0, |(y, angle)| {
            let q = vec::sub(p, section.centre);
            real::atan2(vec::dot(q, y), vec::dot(q, section.x)) / angle
        });
        let at = self.blend_partials(id, spine, u, v, section.at(v), depth)?;
        Ok(([u, v], at))
    }

    /// Evaluates a blend at a fixed spine parameter, reusing its section for every `v`.
    pub fn blend_section_points(
        &self,
        id: SurfaceId,
        u: f64,
    ) -> Result<impl Fn(f64) -> Vec3 + use<>, EvalError> {
        let (point, section) = if let Some(spine) = self.cliff_edge_spine(id) {
            (self.curve_eval_at(spine, u, 1)?.point, None)
        } else {
            let section = self.blend_section(id, u, 0)?;
            let spine = self.blend_parts(id)?.1;
            // Keep the evaluation errors of surface_eval at this spine parameter.
            self.blend_partials(id, spine, u, 0.0, section.at(0.0), 0)?;
            ([0.0; 3], Some(section))
        };
        Ok(move |v| section.as_ref().map_or(point, |s| s.at(v).point))
    }

    pub(crate) fn blend_eval(
        &self,
        id: SurfaceId,
        u: f64,
        v: f64,
        depth: usize,
    ) -> Result<SurfacePoint, EvalError> {
        if let Some(spine) = self.cliff_edge_spine(id) {
            return self
                .curve_eval_at(spine, u, depth + 1)
                .map(cliff_edge_point);
        }
        let here = self.blend_section(id, u, depth)?.at(v);
        let spine = self.blend_parts(id)?.1;
        self.blend_partials(id, spine, u, v, here, depth)
    }

    fn blend_partials(
        &self,
        id: SurfaceId,
        spine: CurveId,
        u: f64,
        v: f64,
        here: BlendPoint,
        depth: usize,
    ) -> Result<SurfacePoint, EvalError> {
        let range = self.curve_domain_at(spine, depth + 1)?.range;
        let h = crate::model::eval::difference_step(range, u);
        let before = self.blend_section(id, u - h, depth).map(|s| s.at(v));
        let after = self.blend_section(id, u + h, depth).map(|s| s.at(v));
        // A central difference, or one-sided where the point on one side cannot be made.
        let du = match (&before, &after) {
            (Ok(a), Ok(b)) => vec::scale(vec::sub(b.point, a.point), 0.5 / h),
            (Ok(a), Err(_)) => vec::scale(vec::sub(here.point, a.point), 1.0 / h),
            (Err(_), Ok(b)) => vec::scale(vec::sub(b.point, here.point), 1.0 / h),
            (Err(e), Err(_)) => return Err(e.clone()),
        };
        // The natural normal is along the ball's radius, on the side du x dv points to. Where the
        // cross-section is a point, dv is zero; the side is that of the neighbouring point inside
        // the spine's range, so the normal there is the limit of the normals beside it.
        let (inner, outer) = if u + h > range[1] {
            (&before, &after)
        } else {
            (&after, &before)
        };
        let along_v = here
            .along_v
            .or_else(|| inner.as_ref().ok().and_then(|p| p.along_v))
            .or_else(|| outer.as_ref().ok().and_then(|p| p.along_v));
        let side = along_v.map_or(0.0, |t| vec::dot(vec::cross(du, t), here.radial));
        let normal = (side != 0.0).then(|| vec::scale(here.radial, side.signum()));
        Ok(SurfacePoint {
            point: here.point,
            du,
            dv: here.dv,
            normal,
        })
    }
}

fn cliff_edge_point(at: CurvePoint) -> SurfacePoint {
    SurfacePoint {
        point: at.point,
        du: at.derivative,
        dv: [0.0; 3],
        normal: None,
    }
}

/// A rolling ball's cross-section: the circle round `centre` from the foot where `v = 0`, at
/// `centre + radius x`.
struct Section {
    centre: Vec3,
    radius: f64,
    x: Vec3,
    /// The unit vector perpendicular to `x` towards the other foot, and the angle between the
    /// feet; `None` where the feet are the same point and the cross-section is that point.
    turn: Option<(Vec3, f64)>,
}

impl Section {
    fn at(&self, v: f64) -> BlendPoint {
        let Some((y, angle)) = self.turn else {
            return BlendPoint {
                point: vec::add_scaled(self.centre, self.x, self.radius),
                dv: [0.0; 3],
                radial: self.x,
                along_v: None,
            };
        };
        let (sin, cos) = real::sin_cos(v * angle);
        let radial = vec::add(vec::scale(self.x, cos), vec::scale(y, sin));
        let along_v = vec::add(vec::scale(self.x, -sin), vec::scale(y, cos));
        BlendPoint {
            point: vec::add_scaled(self.centre, radial, self.radius),
            dv: vec::scale(along_v, self.radius * angle),
            radial,
            along_v: Some(along_v),
        }
    }
}

/// A point of a blend with its derivative in `v`, the unit vector from the ball's centre to it,
/// and the unit tangent in the direction `v` increases (`None` where the cross-section is a
/// point).
struct BlendPoint {
    point: Vec3,
    dv: Vec3,
    radial: Vec3,
    along_v: Option<Vec3>,
}
