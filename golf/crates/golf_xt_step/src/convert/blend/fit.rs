/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use golf_core::geometry::Curve;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Umm;
use golf_spaces::Vector3;
use golf_xt::model::Vec3;
use golf_xt::model::nurbs::Knots;
use golf_xt::model::nurbs::NurbsSurface;

use crate::fit::DEGREE;
use crate::report::Omission;

/// The most control points in a single blend surface.
const MAX_SURFACE_CONTROL_POINTS: usize = 4096;
/// The largest number of refinement rounds, counting refinements in either direction.
const MAX_REFINEMENTS: usize = 30;
/// The number of fitting steps in one knot span, with a check between each pair of points.
const STEPS_PER_SPAN: usize = 4;
/// The share of the tolerance reserved for each sampled section's fit in v.
const SECTION_SHARE: f64 = 0.25;
/// The share of the tolerance the surface must meet at the sampled points.
const SURFACE_SHARE: f64 = 0.5;

struct Sample {
    t: f64,
    span: usize,
    training: bool,
}

struct Axis {
    breaks: Vec<f64>,
    samples: Vec<Sample>,
}

impl Axis {
    fn new(breaks: Vec<f64>) -> Self {
        let steps = STEPS_PER_SPAN * 2;
        let spans = breaks.len() - 1;
        let samples = breaks
            .windows(2)
            .enumerate()
            .flat_map(|(span, pair)| {
                let (lo, hi) = (pair[0], pair[1]);
                (0..steps).map(move |k| Sample {
                    t: lo + (hi - lo) * k as f64 / steps as f64,
                    span,
                    training: k % 2 == 0,
                })
            })
            .chain([Sample {
                t: 1.0,
                span: spans - 1,
                training: true,
            }])
            .collect();
        Self { breaks, samples }
    }

    fn controls(&self) -> usize {
        self.breaks.len() - 1 + DEGREE
    }

    fn knots(&self) -> Result<Knots, Omission> {
        let mut multiplicities = vec![1; self.breaks.len()];
        multiplicities[0] = DEGREE + 1;
        multiplicities[self.breaks.len() - 1] = DEGREE + 1;
        Knots::new(
            DEGREE,
            self.breaks.clone(),
            multiplicities,
            self.controls(),
            false,
        )
        .map_err(|_| Omission::BlendFitTooLarge)
    }

    fn refine(&self, split: &[bool]) -> Self {
        let breaks = self
            .breaks
            .windows(2)
            .zip(split)
            .flat_map(|(span, &split)| {
                [Some(span[0]), split.then(|| (span[0] + span[1]) / 2.0)]
                    .into_iter()
                    .flatten()
            })
            .chain([1.0])
            .collect();
        Self::new(breaks)
    }

    fn solve(
        &self,
        points: &[(f64, Vector3)],
    ) -> Result<(NurbsCurve, golf_spaces::Isometry3), Omission> {
        let (curve, place) = NurbsCurve::fit_and_standardised(&self.breaks, points)
            .map_err(|_| Omission::BlendFitTooLarge)?;
        match curve {
            Curve::Nurbs(curve) => Ok((curve, place)),
            _ => Err(Omission::BlendFitTooLarge),
        }
    }
}

pub(super) fn fit_surface<Section: Fn(f64) -> Result<Vec3, Omission>>(
    section_at: impl Fn(f64) -> Result<Section, Omission>,
    tolerance: f64,
    closed: bool,
) -> Result<(NurbsSurface, f64), Omission> {
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(Omission::BlendFitTooLarge);
    }
    let (mut u, mut v) = (Axis::new(vec![0.0, 1.0]), Axis::new(vec![0.0, 1.0]));
    let mut cache = HashMap::new();
    let mut sections = HashMap::new();
    for _ in 0..=MAX_REFINEMENTS {
        if u.controls() * v.controls() > MAX_SURFACE_CONTROL_POINTS {
            break;
        }
        let mut split_v = vec![false; v.breaks.len() - 1];
        let mut rows = Vec::new();
        for su in &u.samples {
            let u_key = su.t.to_bits();
            let evaluate = match sections.entry(u_key) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(section_at(su.t)?),
            };
            let points = v
                .samples
                .iter()
                .map(|sv| {
                    let key = (u_key, sv.t.to_bits());
                    match cache.entry(key) {
                        Entry::Occupied(entry) => Ok(*entry.get()),
                        Entry::Vacant(entry) => Ok(*entry.insert(Vector3::from(evaluate(sv.t)?))),
                    }
                })
                .collect::<Result<Vec<_>, Omission>>()?;
            let training = v
                .samples
                .iter()
                .zip(&points)
                .filter(|(s, _)| s.training)
                .map(|(s, &p)| (s.t, p))
                .collect::<Vec<_>>();
            let (section, place) = v.solve(&training)?;
            for (sv, p) in v.samples.iter().zip(points) {
                let error = (place * section.point(Umm(sv.t)) - p).length();
                split_v[sv.span] |= !error.is_finite() || error > SECTION_SHARE * tolerance;
            }
            if su.training {
                rows.push((
                    su.t,
                    section
                        .nurbs()
                        .control_points()
                        .map(|p| place * p)
                        .collect::<Vec<_>>(),
                ));
            }
        }
        if split_v.contains(&true) {
            v = v.refine(&split_v);
            continue;
        }

        let mut net = vec![0.0; 3 * u.controls() * v.controls()];
        for j in 0..v.controls() {
            let points = rows.iter().map(|(t, row)| (*t, row[j])).collect::<Vec<_>>();
            let (column, place) = u.solve(&points)?;
            for (i, pole) in column.nurbs().control_points().enumerate() {
                let p = place * pole;
                let offset = 3 * (i * v.controls() + j);
                net[offset..offset + 3].copy_from_slice(&[p[0], p[1], p[2]]);
            }
        }
        if closed {
            // The end sections use the same samples. Keep both seam rows bit-for-bit equal.
            let row = 3 * v.controls();
            net.copy_within(..row, (u.controls() - 1) * row);
        }
        let mut surface = NurbsSurface::new(u.knots()?, v.knots()?, &net, 3, false)
            .map_err(|_| Omission::BlendFitTooLarge)?;
        surface.u_closed = closed;
        let mut split_u = vec![false; u.breaks.len() - 1];
        let mut deviation: f64 = 0.0;
        for su in &u.samples {
            for sv in &v.samples {
                let target = cache[&(su.t.to_bits(), sv.t.to_bits())];
                let error = (Vector3::from(surface.eval(su.t, sv.t).0) - target).length();
                if !error.is_finite() {
                    return Err(Omission::BlendFitTooLarge);
                }
                deviation = deviation.max(error);
                split_u[su.span] |= error > SURFACE_SHARE * tolerance;
            }
        }
        if !split_u.contains(&true) {
            return Ok((surface, deviation));
        }
        u = u.refine(&split_u);
    }
    Err(Omission::BlendFitTooLarge)
}
