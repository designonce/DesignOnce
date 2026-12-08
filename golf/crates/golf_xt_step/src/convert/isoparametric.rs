/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::rounding;
use golf_step::Id;
use golf_xt::model::CurveKind;
use golf_xt::model::Edge;
use golf_xt::model::Fin;
use golf_xt::model::Sense;
use golf_xt::model::SurfaceKind;
use golf_xt::model::nurbs::Knots;
use golf_xt::model::nurbs::NurbsCurve;

use super::Converter;
use super::fitted::usable;
use super::norm;
use super::sub;
use crate::report::Omission;
use crate::writer::logical;
use crate::writer::r;
use crate::writer::s;

/// The interior samples checked in each knot span, in addition to its ends.
const SPAN_CHECK_STEPS: usize = 4;

pub(super) struct IsoparametricEdge {
    curve: NurbsCurve,
    forward: bool,
    gap: f64,
}

impl Converter<'_, '_, '_> {
    pub(super) fn isoparametric_edge(&self, edge: &Edge, fin: &Fin) -> Option<IsoparametricEdge> {
        let model = self.model;
        let CurveKind::Trimmed(trim) = &model.curve(fin.curve?)?.kind else {
            return None;
        };
        let CurveKind::Sp(sp) = &model.curve(trim.basis?)?.kind else {
            return None;
        };
        let source = sp.surface?;
        let SurfaceKind::BSurface(surface) = &model.surface(source)?.kind else {
            return None;
        };
        let uv = sp.nurbs.as_ref()?;
        if uv.dim != 2 || uv.knots.periodic || uv.knots.degree != 1 || uv.knots.vertices() != 2 {
            return None;
        }
        let uv_poles = uv.poles();
        let first = uv_poles.first()?;
        // Positive weights keep the spline on the line if every pole has one fixed coordinate.
        let fixed = (0..2).find(|&i| uv_poles.iter().all(|p| p[i] == first[i]))?;
        let free = 1 - fixed;
        let [t0, t1] = uv.knots.range();
        if ![trim.parm_1, trim.parm_2]
            .into_iter()
            .all(|t| (t0..=t1).contains(&t))
        {
            return None;
        }
        let [from, to] = [trim.parm_1, trim.parm_2].map(|t| uv.eval(t).0[free]);
        let (fixed_knots, free_knots) = match fixed {
            0 => (&surface.nurbs.u_knots, &surface.nurbs.v_knots),
            _ => (&surface.nurbs.v_knots, &surface.nurbs.u_knots),
        };
        let [lo, hi] = fixed_knots.range();
        let coordinate = rounding::snap(first[fixed], [lo, hi], lo.abs().max(hi.abs()))?;
        if !(lo..=hi).contains(&coordinate) || !from.is_finite() || !to.is_finite() {
            return None;
        }

        // Restrict the tensor product in homogeneous coordinates, one column at a time.
        let fixed_parameter = fixed_knots.wrap(coordinate);
        let fixed_expanded = fixed_knots.expanded();
        let degree = fixed_knots.degree;
        let span = (fixed_expanded.partition_point(|&k| k <= fixed_parameter) - 1)
            .min(fixed_knots.vertices() - 1);
        let first_row = span - degree;
        let mut poles = (0..free_knots.vertices())
            .map(|j| {
                let mut column = (first_row..=span)
                    .map(|i| {
                        match fixed {
                            0 => surface.nurbs.pole(i, j),
                            _ => surface.nurbs.pole(j, i),
                        }
                        .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, w])
                    })
                    .collect::<Option<Vec<_>>>()?;
                for level in 1..=degree {
                    for j in (level..=degree).rev() {
                        let i = first_row + j;
                        let (a, b) = (fixed_expanded[i], fixed_expanded[i + degree + 1 - level]);
                        if a >= b {
                            return None;
                        }
                        column[j] =
                            interpolate(column[j - 1], column[j], (fixed_parameter - a) / (b - a));
                    }
                }
                Some(column[degree])
            })
            .collect::<Option<Vec<_>>>()?;

        let mut knots = free_knots.expanded().to_vec();
        let [lo, hi] = free_knots.range();
        let [start, end] = [from.min(to), from.max(to)];
        let [start, end] = rounding::snap_range(start, end, &[lo, hi], lo.abs().max(hi.abs()))?;
        if !(lo <= start && start < end && end <= hi) {
            return None;
        }
        // Interior trims on a periodic spline can use its stored interval, but cannot wrap.
        let (knots, mut cut) = trim_spline(&mut knots, &mut poles, free_knots.degree, start, end)?;
        let forward = (from < to) == (fin.sense == Sense::Positive);
        let accuracy = self.fit_tolerance.max(usable(edge.tolerance));

        let mut vertex_ids = [edge.start.or(edge.end), edge.end.or(edge.start)];
        if !forward {
            vertex_ids.reverse();
        }
        let mut trim_points = [trim.point_1, trim.point_2];
        if from > to {
            trim_points.reverse();
        }
        let mut gap = 0.0_f64;
        let mut end_tolerances = [accuracy; 2];
        let last = cut.len().checked_sub(1)?;
        for (i, index) in [0, last].into_iter().enumerate() {
            let [x, y, z, w] = cut[index];
            let point = [x / w, y / w, z / w];
            if norm(sub(point, trim_points[i]))
                .partial_cmp(&accuracy)
                .is_none_or(|ordering| ordering.is_gt())
            {
                return None;
            }
            if let Some(id) = vertex_ids[i] {
                let vertex = model.vertex(id)?;
                let end = vertex.point?;
                let moved = norm(sub(point, end));
                end_tolerances[i] = accuracy.max(usable(vertex.tolerance));
                if moved
                    .partial_cmp(&end_tolerances[i])
                    .is_none_or(|ordering| ordering.is_gt())
                {
                    return None;
                }
                gap = gap.max(moved);
                cut[index] = [end[0] * w, end[1] * w, end[2] * w, w];
            }
        }
        let rational = surface.nurbs.rational;
        let dim = if rational { 4 } else { 3 };
        let values: Vec<_> = cut.iter().flat_map(|p| p[..dim].iter().copied()).collect();
        let mut curve = NurbsCurve::new(knots, &values, dim, rational).ok()?;
        let (first, last) = (curve.eval(start).0, curve.eval(end).0);
        let ring = edge.start.is_none() && edge.end.is_none();
        if ring
            && norm(sub(first, last))
                .partial_cmp(&accuracy)
                .is_none_or(|ordering| ordering.is_gt())
        {
            return None;
        }
        curve.closed = ring || edge.start == edge.end;

        let supports = model
            .edge_fins(edge.id)
            .filter(|other| other.id != fin.id)
            .map(|other| model.face(model.fin_face(other.id)?)?.surface)
            .collect::<Option<Vec<_>>>()?;
        // Positive weights bound the gap to the source by the largest end-pole correction.
        // Sample the opposite supports, and the source if the correction exceeds that tolerance.
        for support in supports
            .into_iter()
            .filter(|&s| s != source)
            .chain((gap > accuracy).then_some(source))
        {
            let mut hint = None;
            let samples = curve
                .knots
                .values
                .windows(2)
                .flat_map(|span| {
                    (0..SPAN_CHECK_STEPS).map(move |i| {
                        span[0] + (span[1] - span[0]) * (i as f64 / SPAN_CHECK_STEPS as f64)
                    })
                })
                .chain(std::iter::once(end));
            for t in samples {
                let point = curve.eval(t).0;
                let projected = model.surface_project(support, point, hint).ok()?;
                let allowed = if t == start {
                    end_tolerances[0]
                } else if t == end {
                    end_tolerances[1]
                } else {
                    accuracy
                };
                if projected
                    .distance
                    .partial_cmp(&allowed)
                    .is_none_or(|ordering| ordering.is_gt())
                {
                    return None;
                }
                hint = Some([projected.u, projected.v]);
            }
        }
        Some(IsoparametricEdge {
            curve,
            forward,
            gap,
        })
    }

    pub(super) fn write_isoparametric_edge(
        &mut self,
        edge: &Edge,
        iso: IsoparametricEdge,
    ) -> Result<Id, Omission> {
        let spline = self.b_spline_curve(&iso.curve, None)?;
        let (start, end) = match (edge.start, edge.end) {
            (Some(a), Some(b)) => (self.vertex(a)?, self.vertex(b)?),
            (Some(v), None) | (None, Some(v)) => {
                let vertex = self.vertex(v)?;
                (vertex, vertex)
            }
            (None, None) => {
                let range = iso.curve.knots.range();
                let first = iso.curve.eval(range[usize::from(!iso.forward)]).0;
                let point = self.writer.point(first);
                let vertex = self.writer.add("VERTEX_POINT", vec![s(""), r(point)]);
                self.tally.ring_vertices += 1;
                (vertex, vertex)
            }
        };
        self.tally.isoparametric_edges += 1;
        self.tally.isoparametric_vertex_gap_max =
            self.tally.isoparametric_vertex_gap_max.max(iso.gap);
        Ok(self.writer.add(
            "EDGE_CURVE",
            vec![s(""), r(start), r(end), r(spline), logical(iso.forward)],
        ))
    }
}

fn interpolate(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    std::array::from_fn(|i| a[i] * (1.0 - t) + b[i] * t)
}

fn trim_spline(
    knots: &mut Vec<f64>,
    poles: &mut Vec<[f64; 4]>,
    degree: usize,
    from: f64,
    to: f64,
) -> Option<(Knots, Vec<[f64; 4]>)> {
    for t in [from, to] {
        let first = knots.partition_point(|&k| k < t);
        let mut after = knots.partition_point(|&k| k <= t);
        let mut multiplicity = after - first;
        if multiplicity > degree + 1 {
            return None;
        }
        while multiplicity < degree {
            let span = after.checked_sub(1)?;
            let last = span.checked_sub(multiplicity)?;
            let first = span.checked_sub(degree)? + 1;
            poles.insert(last, *poles.get(last)?);
            for i in (first..=last).rev() {
                let fraction = (t - knots[i]) / (knots[i + degree] - knots[i]);
                poles[i] = interpolate(poles[i - 1], poles[i], fraction);
            }
            knots.insert(after, t);
            after += 1;
            multiplicity += 1;
        }
    }
    let first = knots.partition_point(|&k| k <= from).checked_sub(degree)?;
    let end = knots.partition_point(|&k| k < to);
    let cut = poles.get(first.checked_sub(1)?..end)?.to_vec();
    let last = end.checked_add(degree)?;
    let trimmed = std::iter::once(from)
        .chain(knots.get(first..last)?.iter().copied())
        .chain(std::iter::once(to));
    let mut values = Vec::new();
    let mut multiplicities = Vec::new();
    for knot in trimmed {
        if values.last() == Some(&knot) {
            *multiplicities.last_mut()? += 1;
        } else {
            values.push(knot);
            multiplicities.push(1);
        }
    }
    Some((
        Knots::new(degree, values, multiplicities, cut.len(), false).ok()?,
        cut,
    ))
}
