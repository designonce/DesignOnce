/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

mod fit;

use golf_spaces::rounding;
use golf_step::Id;
use golf_xt::model::EdgeId;
use golf_xt::model::Face;
use golf_xt::model::LoopKind;
use golf_xt::model::Sense;
use golf_xt::model::SurfaceDomain;
use golf_xt::model::SurfaceId;
use golf_xt::model::Vec3;
use golf_xt::model::nurbs::Knots;
use golf_xt::model::nurbs::NurbsCurve;
use golf_xt::model::nurbs::NurbsSurface;

use super::Converter;
use super::dot;
use super::geometry::StepSurface;
use super::norm;
use super::sub;
use crate::report::Omission;
use crate::writer::MM_PER_M;

/// The evenly spaced steps along each edge.
const EDGE_STEPS: usize = 32;
/// The share of the observed extent added at each end.
const EXTENT_PADDING: f64 = 1.0 / EDGE_STEPS as f64;
/// The most steps in a local projection onto the fit.
const PROJECTION_STEPS: usize = 8;
/// The most times a projection step is halved before it is discarded.
const BACKTRACKS: usize = 4;

struct EdgeSample {
    point: Vec3,
    uv: [f64; 2],
}

type Rectangle = [[f64; 2]; 2];

impl Converter<'_, '_, '_> {
    pub(super) fn blend_surface(
        &mut self,
        face: &Face,
        id: SurfaceId,
    ) -> Result<StepSurface, Omission> {
        let model = self.model;
        let domain = model
            .surface_domain(id)
            .map_err(|_| Omission::BlendNotEvaluated)?;
        if face.loops.is_empty() && domain.u_period.is_some() {
            return Err(Omission::ClosedBlend);
        }
        let mut samples = self.blend_boundary(face, id, &domain)?;
        let (ranges, closed) = extent(&samples, &domain)?;
        let (surface, deviation) = fit::fit_surface(
            |u| {
                let u = lerp(ranges[0], if closed && u == 1.0 { 0.0 } else { u });
                let section = model
                    .blend_section_points(id, principal_u(u, &domain))
                    .map_err(|_| Omission::BlendNotEvaluated)?;
                Ok(move |v| {
                    let point = section(lerp(ranges[1], v));
                    if point.iter().all(|x| x.is_finite()) {
                        Ok(point)
                    } else {
                        Err(Omission::BlendNotEvaluated)
                    }
                })
            },
            self.fit_tolerance,
            closed,
        )?;
        for sample in &mut samples {
            sample.uv = std::array::from_fn(|i| {
                let [lo, hi] = ranges[i];
                let t = (sample.uv[i] - lo) / (hi - lo);
                if closed && i == 0 {
                    t.rem_euclid(1.0)
                } else {
                    t.clamp(0.0, 1.0)
                }
            });
        }
        let gap = samples
            .iter()
            .map(|sample| fitted_gap(&surface, sample, self.fit_tolerance))
            .fold(0.0, f64::max);
        let id = self.b_spline_surface(&surface)?;
        self.tally
            .blend_fits
            .add([surface.n_u(), surface.n_v()], deviation, gap);
        *self
            .tally
            .geometry
            .entry("BLENDED_EDGE".to_owned())
            .or_default() += 1;
        Ok(StepSurface {
            id,
            reversed: false,
        })
    }

    fn blend_boundary(
        &mut self,
        face: &Face,
        id: SurfaceId,
        domain: &SurfaceDomain,
    ) -> Result<Vec<EdgeSample>, Omission> {
        let model = self.model;
        let mut samples: Vec<EdgeSample> = Vec::new();
        for &loop_id in &face.loops {
            let boundary = model.loop_(loop_id).ok_or(Omission::BadTopology)?;
            let points = match boundary.kind {
                LoopKind::Vertex(v) => vec![
                    model
                        .vertex(v)
                        .and_then(|v| v.point)
                        .ok_or(Omission::BadTopology)?,
                ],
                LoopKind::Fins => {
                    if boundary.fins.is_empty() {
                        return Err(Omission::BadTopology);
                    }
                    let mut points = Vec::new();
                    for &fin_id in &boundary.fins {
                        let fin = model.fin(fin_id).ok_or(Omission::BadTopology)?;
                        let edge = fin.edge.ok_or(Omission::BadTopology)?;
                        let mut sampled = self.blend_edge_samples(edge)?;
                        if fin.sense == Sense::Negative {
                            sampled.reverse();
                        }
                        points.extend(sampled);
                    }
                    points
                }
            };
            let offset = samples.len();
            for point in points {
                let previous = samples
                    .get(offset..)
                    .and_then(|span| span.last())
                    .map(|s| s.uv);
                let hint = previous.map(|[u, v]| [principal_u(u, domain), v]);
                let projection = model
                    .surface_project(id, point, hint)
                    .map_err(|_| Omission::BlendNotEvaluated)?;
                let u = match (domain.u_period, previous) {
                    (Some(period), Some([last, _])) => near_period(projection.u, last, period),
                    _ => projection.u,
                };
                let uv = [u, projection.v];
                if !point.iter().chain(&uv).all(|x| x.is_finite()) {
                    return Err(Omission::BlendNotEvaluated);
                }
                samples.push(EdgeSample { point, uv });
            }
            if let Some(period) = domain.u_period
                && let Some([lo, hi]) = u_extent(&samples[offset..])
                && let Some([first_lo, first_hi]) = u_extent(&samples[..offset])
            {
                let mid = lo + (hi - lo) / 2.0;
                let centre = first_lo + (first_hi - first_lo) / 2.0;
                let shift = near_period(mid, centre, period) - mid;
                samples[offset..]
                    .iter_mut()
                    .for_each(|sample| sample.uv[0] += shift);
            }
        }
        Ok(samples)
    }

    fn blend_edge_samples(&mut self, id: EdgeId) -> Result<Vec<Vec3>, Omission> {
        let model = self.model;
        let edge = model.edge(id).ok_or(Omission::BadTopology)?;
        let step = self.edge(id)?;
        let fractions = (0..=EDGE_STEPS).map(|k| k as f64 / EDGE_STEPS as f64);
        if edge
            .curve
            .is_none_or(|curve| self.fit_source(curve).is_some())
        {
            // Use the written spline, including any vertex correction.
            let spline = self
                .written_edge_spline(step)
                .ok_or(Omission::BadGeometry)?;
            let mut range = spline.knots.range();
            let record = self
                .writer
                .record(step, "EDGE_CURVE")
                .ok_or(Omission::BadGeometry)?;
            if !record.boolean(4).map_err(|_| Omission::BadGeometry)? {
                range.reverse();
            }
            return Ok(fractions.map(|s| spline.eval(lerp(range, s)).0).collect());
        }
        let bounds = model.edge_bounds(id).map_err(|_| Omission::BadGeometry)?;
        fractions
            .map(|s| {
                let t = lerp([bounds.start, bounds.end], s);
                model
                    .curve_eval(bounds.curve, t)
                    .map(|p| p.point)
                    .map_err(|_| Omission::CurveNotEvaluated)
            })
            .collect()
    }

    fn written_edge_spline(&self, edge: Id) -> Option<NurbsCurve> {
        let curve = self.writer.record(edge, "EDGE_CURVE")?.reference(3).ok()?;
        let spline = self.writer.record(curve, "B_SPLINE_CURVE_WITH_KNOTS")?;
        let rational = self.writer.record(curve, "RATIONAL_B_SPLINE_CURVE");
        let (basis, degree, poles, mults, parameters) = if rational.is_some() {
            (self.writer.record(curve, "B_SPLINE_CURVE")?, 0, 1, 0, 1)
        } else {
            (spline, 1, 2, 6, 7)
        };
        let points = basis.references(poles).ok()?;
        let degree = usize::try_from(basis.integer(degree).ok()?).ok()?;
        let multiplicities = spline
            .integers(mults)
            .ok()?
            .into_iter()
            .map(usize::try_from)
            .collect::<Result<_, _>>()
            .ok()?;
        let knots = Knots::new(
            degree,
            spline.reals(parameters).ok()?,
            multiplicities,
            points.len(),
            false,
        )
        .ok()?;
        let weights = match rational {
            Some(record) => record.reals(0).ok()?,
            None => vec![1.0; points.len()],
        };
        if weights.len() != points.len() {
            return None;
        }
        let mut values = Vec::new();
        for (point, weight) in points.into_iter().zip(weights) {
            let xyz = self
                .writer
                .record(point, "CARTESIAN_POINT")?
                .reals(1)
                .ok()?;
            values.extend(xyz.into_iter().map(|x| (x / MM_PER_M) * weight));
            if rational.is_some() {
                values.push(weight);
            }
        }
        let dim = if rational.is_some() { 4 } else { 3 };
        NurbsCurve::new(knots, &values, dim, rational.is_some()).ok()
    }
}

fn u_extent(samples: &[EdgeSample]) -> Option<[f64; 2]> {
    let first = samples.first()?.uv[0];
    Some(samples.iter().fold([first, first], |[lo, hi], sample| {
        [lo.min(sample.uv[0]), hi.max(sample.uv[0])]
    }))
}

fn extent(samples: &[EdgeSample], domain: &SurfaceDomain) -> Result<(Rectangle, bool), Omission> {
    let [u_lo, u_hi] = u_extent(samples).ok_or(Omission::BlendExtent)?;
    let [v_lo, v_hi] = samples
        .iter()
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], sample| {
            [lo.min(sample.uv[1]), hi.max(sample.uv[1])]
        });
    let widen = |[lo, hi]: [f64; 2], [min, max]: [f64; 2], cap: f64| {
        let lo = lo.clamp(min, max);
        let hi = hi.clamp(min, max);
        let pad = ((hi - lo) * EXTENT_PADDING).min(cap);
        [(lo - pad).max(min), (hi + pad).min(max)]
    };
    let (u, closed) = if let Some(period) = domain.u_period {
        let left = period - (u_hi - u_lo);
        if left <= rounding::period_margin(u_lo, u_hi, period) {
            // Like a full cylinder, the face keeps its bounds. The reader supplies the seam.
            ([domain.u[0], domain.u[0] + period], true)
        } else {
            (
                widen([u_lo, u_hi], [f64::NEG_INFINITY, f64::INFINITY], left / 4.0),
                false,
            )
        }
    } else {
        (widen([u_lo, u_hi], domain.u, f64::INFINITY), false)
    };
    let v = widen([v_lo, v_hi], domain.v, f64::INFINITY);
    if [u, v].iter().any(|&[lo, hi]| {
        !(hi - lo).is_finite() || rounding::params_equal(lo, hi, rounding::range_size(lo, hi))
    }) {
        return Err(Omission::BlendExtent);
    }
    Ok(([u, v], closed))
}

fn principal_u(u: f64, domain: &SurfaceDomain) -> f64 {
    domain.u_period.map_or(u, |period| {
        domain.u[0] + (u - domain.u[0]).rem_euclid(period)
    })
}

fn near_period(u: f64, near: f64, period: f64) -> f64 {
    u + ((near - u) / period).round() * period
}

fn lerp([a, b]: [f64; 2], t: f64) -> f64 {
    if t == 1.0 { b } else { a + (b - a) * t }
}

fn fitted_gap(surface: &NurbsSurface, sample: &EdgeSample, tolerance: f64) -> f64 {
    let [mut u, mut v] = sample.uv;
    let mut eval = surface.eval(u, v);
    let mut gap = norm(sub(sample.point, eval.0));
    let stop = rounding::stop(tolerance, norm(sample.point));
    for _ in 0..PROJECTION_STEPS {
        let (point, du, dv) = eval;
        let offset = sub(sample.point, point);
        let along = |offset: Vec3, axis: Vec3| {
            let length = norm(axis);
            if length > rounding::of(norm(offset)) {
                dot(offset, axis.map(|x| x / length)) / length
            } else {
                0.0
            }
        };
        let weight = along(dv, du);
        let perpendicular = std::array::from_fn(|i| dv[i] - weight * du[i]);
        let step_u = along(offset, du);
        let step_v = along(offset, dv);
        let joint_v = along(offset, perpendicular);
        let mut best = None;
        let mut best_gap = gap;
        // Separate axis steps let the projection move along a side of the rectangle.
        for [a, b] in [
            [step_u - weight * joint_v, joint_v],
            [step_u, 0.0],
            [0.0, step_v],
        ] {
            let mut scale = 1.0;
            for _ in 0..=BACKTRACKS {
                let s = u + a * scale;
                let s = if surface.u_closed {
                    s.rem_euclid(1.0)
                } else {
                    s.clamp(0.0, 1.0)
                };
                let t = (v + b * scale).clamp(0.0, 1.0);
                if !(s.is_finite() && t.is_finite()) || (s == u && t == v) {
                    break;
                }
                let next = surface.eval(s, t);
                let error = norm(sub(sample.point, next.0));
                if error < best_gap {
                    best_gap = error;
                    best = Some((s, t, next));
                    break;
                }
                scale *= 0.5;
            }
        }
        let Some(next) = best else { break };
        (u, v, eval) = next;
        let improvement = gap - best_gap;
        gap = best_gap;
        if improvement <= stop {
            break;
        }
    }
    gap
}
