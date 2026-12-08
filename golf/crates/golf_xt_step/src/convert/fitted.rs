/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Edges whose geometry STEP cannot hold exactly: edges on INTERSECTION curves and SP-curves,
//! and tolerant edges, which have no curve and an SP-curve on each fin. Each is written on a
//! cubic B-spline fitted to the model's curve between its vertices, in the edge's direction, so
//! its `EDGE_CURVE.same_sense` is true.
//!
//! Where a vertex is off the model's curve within the tolerances, the curve fitted is the
//! model's curve moved by the vertex gaps, blended linearly in the parameter from the start
//! vertex's gap to the end vertex's, so the fit meets both vertices exactly. A gap larger than
//! that leaves the edge out.

use golf_step::Id;
use golf_step::Value;
use golf_xt::model::CurveId;
use golf_xt::model::CurveKind;
use golf_xt::model::EdgeId;
use golf_xt::model::Sense;
use golf_xt::model::Vec3;
use golf_xt::model::Vertex;

use super::Converter;
use super::finite_point;
use super::norm;
use super::sub;
use crate::fit;
use crate::fit::FitError;
use crate::report::FitSource;
use crate::report::Omission;
use crate::writer::MM_PER_M;
use crate::writer::enumeration;
use crate::writer::logical;
use crate::writer::r;
use crate::writer::reals;
use crate::writer::s;

/// The chords summed to estimate an edge's length, which sets the fit's parameter range so that
/// it is about a millimetre per unit.
const LENGTH_SAMPLES: usize = 32;

impl Converter<'_, '_, '_> {
    /// An edge on an INTERSECTION curve or SP_CURVE, or on a trimmed curve over one, between the
    /// parameters `edge_bounds` gives its vertices.
    pub(super) fn curve_fit_edge(&mut self, id: EdgeId, source: FitSource) -> Result<Id, Omission> {
        let model = self.model;
        let edge = model.edge(id).ok_or(Omission::BadTopology)?;
        let bounds = model
            .edge_bounds(id)
            .map_err(|_| Omission::CurveNotEvaluated)?;
        let (mut start, mut end) = (bounds.start, bounds.end);
        // A closed edge on a curve that is not periodic: its vertex projects to one parameter,
        // and the edge spans the curve's range.
        let closed = edge.start.is_some() && edge.start == edge.end;
        if closed && (end - start).abs() <= 1e-12 * start.abs().max(1.0) {
            let [lo, hi] = model
                .curve_domain(bounds.curve)
                .map_err(|_| Omission::CurveNotEvaluated)?
                .range;
            let direction = model
                .curve_direction(bounds.curve)
                .map_err(|_| Omission::BadGeometry)?;
            (start, end) = match direction {
                Sense::Positive => (lo, hi),
                Sense::Negative => (hi, lo),
            };
        }
        let curve = bounds.curve;
        let at = move |t: f64| model.curve_eval(curve, t).ok().map(|p| p.point);
        self.fitted_edge(id, source, &at, [start, end])
    }

    pub(super) fn tolerant_edge(&mut self, id: EdgeId) -> Result<Id, Omission> {
        let model = self.model;
        let edge = model.edge(id).ok_or(Omission::BadTopology)?;
        for fin in model.edge_fins(id) {
            if let Some(curve) = self.isoparametric_edge(edge, fin) {
                return self.write_isoparametric_edge(edge, curve);
            }
        }
        let (sense, curve) = model
            .edge_fins(id)
            .find_map(|f| Some((f.sense, f.curve?)))
            .ok_or(Omission::NoEdgeCurve)?;
        let [a, b] = self.fin_curve_range(curve)?;
        let range = match sense {
            Sense::Positive => [a, b],
            Sense::Negative => [b, a],
        };
        let at = move |t: f64| model.curve_eval(curve, t).ok().map(|p| p.point);
        self.fitted_edge(id, FitSource::TolerantEdge, &at, range)
    }

    /// The parameters of a fin's curve at the fin's start and end: `parm_1` and `parm_2` of a
    /// trimmed curve, which the format orders by the basis curve's sense and keeps within a
    /// period; for any other curve its range in its direction.
    fn fin_curve_range(&self, curve: CurveId) -> Result<[f64; 2], Omission> {
        let model = self.model;
        let c = model.curve(curve).ok_or(Omission::BadGeometry)?;
        if let CurveKind::Trimmed(t) = &c.kind {
            return Ok([t.parm_1, t.parm_2]);
        }
        let [lo, hi] = model
            .curve_domain(curve)
            .map_err(|_| Omission::CurveNotEvaluated)?
            .range;
        let direction = model
            .curve_direction(curve)
            .map_err(|_| Omission::BadGeometry)?;
        Ok(match direction {
            Sense::Positive => [lo, hi],
            Sense::Negative => [hi, lo],
        })
    }

    /// Writes the `EDGE_CURVE` of edge `id` on a B-spline fitted to `curve` from parameter
    /// `range[0]` at its start vertex to `range[1]` at its end vertex. A ring edge gets one
    /// vertex at the curve's start.
    fn fitted_edge(
        &mut self,
        id: EdgeId,
        source: FitSource,
        curve: &dyn Fn(f64) -> Option<Vec3>,
        [t0, t1]: [f64; 2],
    ) -> Result<Id, Omission> {
        let model = self.model;
        let edge = model.edge(id).ok_or(Omission::BadTopology)?;
        if !(t0.is_finite() && t1.is_finite()) || t0 == t1 {
            return Err(Omission::BadGeometry);
        }
        let point = |t: f64| -> Result<Vec3, Omission> {
            curve(t)
                .filter(|p| p.iter().all(|x| x.is_finite()))
                .ok_or(Omission::CurveNotEvaluated)
        };
        let (first, last) = (point(t0)?, point(t1)?);
        let edge_tolerance = usable(edge.tolerance);
        let allowed = |vertex: Option<&Vertex>| {
            self.fit_tolerance
                .max(edge_tolerance)
                .max(usable(vertex.and_then(|v| v.tolerance)))
        };
        let ends = match (edge.start, edge.end) {
            (Some(a), Some(b)) => Some((a, b)),
            (Some(v), None) | (None, Some(v)) => Some((v, v)),
            (None, None) => None,
        };
        let (start_point, end_point, start_allowed, end_allowed) = match ends {
            Some((a, b)) => {
                let va = model.vertex(a).ok_or(Omission::BadTopology)?;
                let vb = model.vertex(b).ok_or(Omission::BadTopology)?;
                (
                    finite_point(va.point.ok_or(Omission::BadTopology)?)?,
                    finite_point(vb.point.ok_or(Omission::BadTopology)?)?,
                    allowed(Some(va)),
                    allowed(Some(vb)),
                )
            }
            None => (first, first, allowed(None), allowed(None)),
        };
        let (d0, d1) = (sub(start_point, first), sub(end_point, last));
        let gaps = [norm(d0), norm(d1)];
        if !(gaps[0] <= start_allowed && gaps[1] <= end_allowed) {
            return Err(Omission::VertexOffCurve);
        }
        // The model's curve moved to meet the vertices, in millimetres, at the share `sigma` of
        // the way from `t0` to `t1`.
        let moved = |sigma: f64| -> Option<Vec3> {
            let p = curve(t0 + (t1 - t0) * sigma)?;
            Some([0, 1, 2].map(|i| (p[i] + d0[i] * (1.0 - sigma) + d1[i] * sigma) * MM_PER_M))
        };
        let mut length = 0.0;
        let mut previous = moved(0.0).ok_or(Omission::CurveNotEvaluated)?;
        for k in 1..=LENGTH_SAMPLES {
            let p = moved(k as f64 / LENGTH_SAMPLES as f64).ok_or(Omission::CurveNotEvaluated)?;
            length += norm(sub(p, previous));
            previous = p;
        }
        if !length.is_finite() {
            return Err(Omission::CurveNotEvaluated);
        }
        if length <= 0.0 {
            return Err(Omission::BadGeometry);
        }
        let fitted = fit::fit(|u| moved(u / length), length, self.fit_tolerance * MM_PER_M)
            .map_err(|e| match e {
                FitError::NotEvaluated => Omission::CurveNotEvaluated,
                FitError::TooLarge => Omission::FitTooLarge,
                FitError::Degenerate => Omission::BadGeometry,
            })?;
        // The end control points of a clamped spline are its ends: exactly the vertices, as
        // their `CARTESIAN_POINT`s give them.
        let mut points = fitted.points;
        if let Some(p) = points.first_mut() {
            *p = start_point.map(|x| x * MM_PER_M);
        }
        if let Some(p) = points.last_mut() {
            *p = end_point.map(|x| x * MM_PER_M);
        }
        let count = points.len();
        let multiplicities = fitted
            .multiplicities
            .iter()
            .map(|&m| i64::try_from(m).map(Value::Integer))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Omission::BadGeometry)?;
        let point_ids: Vec<Value> = points
            .into_iter()
            .map(|p| r(self.writer.add("CARTESIAN_POINT", vec![s(""), reals(p)])))
            .collect();
        let closed = ends.is_none_or(|(a, b)| a == b);
        let spline = self.writer.add(
            "B_SPLINE_CURVE_WITH_KNOTS",
            vec![
                s(""),
                Value::Integer(fit::DEGREE as i64),
                Value::List(point_ids),
                enumeration("UNSPECIFIED"),
                logical(closed),
                logical(false),
                Value::List(multiplicities),
                reals(fitted.knots),
                enumeration("UNSPECIFIED"),
            ],
        );
        let (start, end) = match ends {
            Some((a, b)) => (self.vertex(a)?, self.vertex(b)?),
            None => {
                let cartesian = self.writer.point(first);
                let vertex = self.writer.add("VERTEX_POINT", vec![s(""), r(cartesian)]);
                self.tally.ring_vertices += 1;
                (vertex, vertex)
            }
        };
        let tally = &mut self.tally;
        *tally.curves_fitted.entry(source).or_default() += 1;
        let deviation = fitted.deviation / MM_PER_M;
        tally.fit_deviation_max = tally.fit_deviation_max.max(deviation);
        tally.fit_vertex_gap_max = tally.fit_vertex_gap_max.max(gaps[0].max(gaps[1]));
        tally.fit_control_points_max = tally.fit_control_points_max.max(count);
        *tally.fit_deviations.entry(decade(deviation)).or_default() += 1;
        *tally
            .fit_sizes
            .entry(count.next_power_of_two())
            .or_default() += 1;
        Ok(self.writer.add(
            "EDGE_CURVE",
            vec![s(""), r(start), r(end), r(spline), logical(true)],
        ))
    }
}

/// A tolerance that is set, finite and positive, else zero.
pub(super) fn usable(tolerance: Option<f64>) -> f64 {
    tolerance
        .filter(|t| t.is_finite() && *t > 0.0)
        .unwrap_or(0.0)
}

/// The smallest `k` from -16 to 0 with `x <= 10^k`, or 0 for anything larger.
fn decade(x: f64) -> i32 {
    (-16..=0)
        .find(|&k| x <= libm::pow(10.0, f64::from(k)))
        .unwrap_or(0)
}
