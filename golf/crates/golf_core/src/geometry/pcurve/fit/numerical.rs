/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::iter::repeat_n;

use golf_spaces::Coords;
use golf_spaces::Isometry2;
use golf_spaces::Matrix2;
use golf_spaces::Vector1;
use golf_spaces::Vector2;
use golf_spaces::rounding;
use itertools::Itertools;

use super::FitError;
use super::FitSampling;
use super::STEPS_PER_SPAN;
use super::Sample;
use super::Target;
use super::Track;
use crate::geometry::Coordinates;
use crate::geometry::Curve;
use crate::geometry::Map;
use crate::geometry::Mapped;
use crate::geometry::NurbsCurve;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::nurbs::KnotVector;
use crate::nurbs::NurbsError;

/// The share of the edge's parameter range used for numerical projection derivatives. It is also
/// the share of the fit's tolerance that a foot used in a difference is refined to: a difference
/// over a step `h` divides the feet's error by `h`, so the feet are found as much finer than the
/// tolerance as the step is shorter than the range.
const DIFFERENCE_STEP: f64 = 1e-5;
/// Minimum finite-difference half-step as a multiple of unit roundoff at the parameter scale so
/// all three stencil abscissas stay distinct in `f64`.
const MIN_STENCIL_ULPS: f64 = 4.;
/// Initial marching steps per fitting interval, before adapting their lengths.
const MARCH_STEPS: usize = 8;
/// Maximum halvings of one initial marching step.
const MARCH_HALVINGS: i32 = 24;
/// Degree of the interpolating spline.
const DEGREE: usize = 3;

pub(super) struct Sampler<'a, 'g> {
    track: &'a Track<'g>,
    sampling: FitSampling,
    /// Piece-local seed samples on the target periodic sheet, ordered by increasing `t`.
    seed: &'a [Sample],
    samples: BTreeMap<u64, Sample>,
    slopes: BTreeMap<u64, (UVmm, Vector2)>,
    observed_gap: &'a std::cell::Cell<f64>,
}

impl<'a, 'g> Sampler<'a, 'g> {
    pub(super) fn new(
        track: &'a Track<'g>,
        sampling: FitSampling,
        seed: &'a [Sample],
        observed_gap: &'a std::cell::Cell<f64>,
    ) -> Self {
        super::record_gap(
            observed_gap,
            super::largest(seed.iter().map(|s| s.gap).filter(|g| g.is_finite())),
        );
        Self {
            track,
            sampling,
            seed,
            samples: BTreeMap::new(),
            slopes: BTreeMap::new(),
            observed_gap,
        }
    }

    fn record_gap(&self, gap: f64) {
        super::record_gap(self.observed_gap, gap);
    }

    fn project(&mut self, t: f64, hint: Option<UVmm>) -> Result<Sample, FitError> {
        let t = Umm(t);
        let uv = self.track.project(&self.track.local(t), hint)?;
        let sample = self.track.sample(t, uv);
        self.record_gap(sample.gap);
        Ok(sample)
    }

    /// The edge's nearest point at `t` on the surface, refined from `hint` beside it within `need`.
    fn refined(&self, t: f64, hint: UVmm, need: f64) -> Result<UVmm, FitError> {
        self.track
            .refined(&self.track.local(Umm(t)), hint, need, 0.)
    }

    fn sample(&mut self, t: f64, hint: UVmm) -> Result<Sample, FitError> {
        if let Some(sample) = self.samples.get(&t.to_bits()) {
            return Ok(*sample);
        }
        let sample = self.project(t, Some(hint))?;
        self.samples.insert(t.to_bits(), sample);
        Ok(sample)
    }

    fn seed_for(&mut self, params: &[Umm]) -> Result<Sample, FitError> {
        let first = *params.first().ok_or(FitError::Ambiguous)?;
        if let Some(sample) = self.samples.get(&first.0.to_bits()) {
            return Ok(*sample);
        }
        if let Some((hint, _)) = super::seeded_hint_and_span(self.seed, first.0) {
            if let Some(exact) = self.seed.iter().find(|s| s.t == first) {
                return Ok(*exact);
            }
            return self.project(first.0, Some(hint));
        }
        let sample = self.track.sample(
            first,
            self.track
                .start(params)?
                .first()
                .copied()
                .ok_or(FitError::Ambiguous)?,
        );
        self.record_gap(sample.gap);
        Ok(sample)
    }

    fn hint_for(&self, t: f64, previous: Sample) -> UVmm {
        if let Some((seed_hint, bracket)) = super::seeded_hint_and_span(self.seed, t)
            && bracket < (t - previous.t.0).abs()
        {
            return seed_hint;
        }
        previous.uv
    }

    pub(super) fn samples(&mut self, params: &[Umm]) -> Result<Vec<Sample>, FitError> {
        if self.sampling == FitSampling::Uniform {
            return self
                .track
                .samples_seeded(params, self.seed, Some(self.observed_gap));
        }
        if params.is_empty() {
            return Ok(Vec::new());
        }
        let seed = self.seed_for(params)?;
        self.samples.insert(seed.t.0.to_bits(), seed);
        params
            .iter()
            .try_fold(
                (Vec::with_capacity(params.len()), seed),
                |(mut out, previous), t| {
                    let hint = self.hint_for(t.0, previous);
                    let sample = self.sample(t.0, hint)?;
                    out.push(sample);
                    Ok((out, sample))
                },
            )
            .map(|(samples, _)| samples)
    }

    fn slope(&mut self, sample: Sample) -> Result<Vector2, FitError> {
        if let Some(&(uv, slope)) = self.slopes.get(&sample.t.0.to_bits())
            && uv == sample.uv
        {
            return Ok(slope);
        }
        let [du, dv] = self.track.surface.derivatives(sample.uv);
        let (aa, ab, bb) = (du.length_squared(), du.dot(dv), dv.length_squared());
        let determinant = aa * bb - ab * ab;
        let (from, to) = (self.track.from(), self.track.to());
        let span = to - from;
        let edge = self.track.edge.point(sample.t);
        let size = rounding::size_of([
            sample.foot,
            self.track.isometry.inverse_transform_point(edge),
            edge,
            self.track.edge.isometry.translation(),
            self.track.isometry.translation(),
        ]);
        let stop = rounding::stop(self.track.tolerance, size);
        let direct = (determinant > 0. && sample.gap <= rounding::solved(size, stop)).then(|| {
            let tangent =
                self.track.isometry.rotation().inverse() * self.track.edge.tangent(sample.t);
            let (a, b) = (du.dot(tangent), dv.dot(tangent));
            let slope = Vector2::new(
                (bb * a - ab * b) / determinant,
                (aa * b - ab * a) / determinant,
            );
            let gram = Matrix2::from_cols_array(&[aa, ab, ab, bb]);
            let scale = slope.length() * span * (aa + bb).sqrt();
            (
                slope,
                rounding::solution_error(rounding::condition2(gram), scale),
            )
        });
        let slope = if let Some((slope, error)) = direct
            && error <= stop
        {
            slope
        } else {
            // Off the surface, the edge's tangent omits the change in its projection.
            // Choose a balanced representable 3-point stencil inside `[from, to]` and evaluate the
            // quadratic Lagrange derivative in shifted UV `(a - b, c - b)` to avoid offset
            // cancellation.
            let t = sample.t.0;
            let min_step = MIN_STENCIL_ULPS * f64::EPSILON * rounding::range_size(from, to);
            let h = (DIFFERENCE_STEP * span).max(min_step).min(span / 2.);
            let mut lo = (t - h).max(from);
            let mut hi = (t + h).min(to);
            if t - lo < h {
                hi = (lo + 2. * h).min(to);
            }
            if hi - t < h {
                lo = (hi - 2. * h).max(from);
            }
            let mid = lo + (hi - lo) / 2.;
            let (h1, h2, h12) = (mid - lo, hi - mid, hi - lo);
            if !(lo >= from && hi <= to && h1 > 0. && h2 > 0. && h12 > 0.) {
                return Err(FitError::Ambiguous);
            }
            let need = (h1.min(h2) / span) * self.track.tolerance;
            let a = self.refined(lo, sample.uv, need)?.0;
            let b = self.refined(mid, sample.uv, need)?.0;
            let c = self.refined(hi, sample.uv, need)?.0;
            let u = (t - mid) / h12;
            let (r1, r2) = (h1 / h12, h2 / h12);
            ((a - b) / h1) * (2. * u - r2) + ((c - b) / h2) * (2. * u + r1)
        };
        if !slope.is_finite() {
            return Err(FitError::Ambiguous);
        }
        self.slopes.insert(sample.t.0.to_bits(), (sample.uv, slope));
        Ok(slope)
    }

    /// Each initial interval must have at least one span available in `limit.max(1)`.
    pub(super) fn march(
        &mut self,
        breaks: &[f64],
        target: f64,
        limit: usize,
    ) -> Result<Vec<f64>, FitError> {
        let params = breaks.iter().map(|&t| Umm(t)).collect::<Vec<_>>();
        let first = self.seed_for(&params)?;
        self.samples.insert(first.t.0.to_bits(), first);
        let mut accepted = vec![first.t.0];
        let mut a = first;
        for (index, window) in breaks.array_windows().enumerate() {
            let &[from, to] = window;
            let longest = (to - from) / MARCH_STEPS as f64;
            let shortest = longest * 2f64.powi(-MARCH_HALVINGS);
            let remaining = breaks.len() - index - 1;
            let quota = (limit.max(1) - (accepted.len() - 1)) / remaining;
            let mut slots = quota;
            let mut step = longest;
            while a.t.0 < to {
                // Reserve an equal share of the remaining interval for every available span.
                let coverage = (to - a.t.0) / slots as f64;
                step = step.max(coverage);
                let rounding = rounding::of(rounding::range_size(a.t.0, to));
                let end = if to - a.t.0 <= step + rounding {
                    to
                } else {
                    a.t.0 + step
                };
                if end <= a.t.0 {
                    accepted.extend_from_slice(&breaks[index + 1..]);
                    return Ok(accepted);
                }
                let b_hint = self.hint_for(end, a);
                let b = self.sample(end, b_hint)?;
                let length = end - a.t.0;
                let mid_t = a.t.0 + length / 2.;
                let chord_mid = UVmm((a.uv.0 + b.uv.0) / 2.);
                let mid_hint = match super::seeded_hint_and_span(self.seed, mid_t) {
                    Some((seed_hint, bracket)) if bracket < length / 2. => seed_hint,
                    _ => chord_mid,
                };
                let middle = self.sample(mid_t, mid_hint)?;
                // A near-singular projection can resolve a foot without resolving its slope.
                // Check the straight chord against the measured midpoint in that case.
                let predicted = match self.slope(a).and_then(|da| self.slope(b).map(|db| da - db)) {
                    Ok(change) => UVmm(chord_mid.0 + length * change / 8.),
                    Err(FitError::Ambiguous) => chord_mid,
                    Err(error) => return Err(error),
                };
                let error = (self.track.surface.point(predicted) - middle.foot).length();
                let far = a.far_from(&middle, self.track.surface.periods())
                    || middle.far_from(&b, self.track.surface.periods());
                if (error <= target && !far) || step <= shortest || step <= coverage {
                    accepted.push(end);
                    a = b;
                    slots -= 1;
                    step = (2. * step).min(longest);
                } else {
                    self.samples.remove(&end.to_bits());
                    self.slopes.remove(&end.to_bits());
                    self.samples.remove(&mid_t.to_bits());
                    self.slopes.remove(&mid_t.to_bits());
                    step = (step / 2.).max(coverage);
                }
            }
        }
        Ok(accepted)
    }

    pub(super) fn hermite(
        &mut self,
        samples: &[Sample],
        target: Target<'_>,
    ) -> Result<(Curve<Vector2>, Isometry2), FitError> {
        let origin = self.track.from();
        let len = self.track.length();
        let step_nodes = samples.iter().step_by(STEPS_PER_SPAN).collect_vec();
        let last_idx = step_nodes.len().saturating_sub(1);
        let nodes = step_nodes
            .into_iter()
            .enumerate()
            .map(|(i, &s)| {
                let local_t = match i {
                    0 => 0.,
                    idx if idx == last_idx => len,
                    _ => s.t.0 - origin,
                };
                Ok((local_t, s.uv.0, self.slope(s)?))
            })
            .collect::<Result<Vec<_>, FitError>>()?;
        match target {
            Target::Free => {
                let (curve, translation) = interpolate(&nodes)?.recentred()?;
                Ok((
                    Curve::Nurbs(NurbsCurve::new(curve)?),
                    Isometry2::from_translation(-translation),
                ))
            }
            Target::Along(along) => {
                let nodes = nodes
                    .iter()
                    .map(|&(t, p, d)| {
                        (
                            t,
                            Vector1::new(along.at(UVmm(p))),
                            Vector1::new(along.placed.inverse_transform_vector(d).x),
                        )
                    })
                    .collect_vec();
                Ok((
                    Curve::Mapped(Mapped::new(Curve::Line(along.line), interpolate(&nodes)?)?),
                    *along.placed.raw(),
                ))
            }
            Target::Height(height) => {
                let nodes = nodes
                    .iter()
                    .map(|&(t, p, d)| (t, Vector1::new(p.x), Vector1::new(d.x)))
                    .collect_vec();
                let u = Map::nurbs(interpolate(&nodes)?)?;
                Ok((
                    Curve::Coordinates(Coordinates::new(vec![u, height.clone()])?),
                    Isometry2::IDENTITY,
                ))
            }
        }
    }
}

fn interpolate<V: Coords>(
    nodes: &[(f64, V, V)],
) -> Result<crate::nurbs::NurbsCurve<V>, NurbsError> {
    let (Some(&(first, point, _)), Some(&(last, _, _))) = (nodes.first(), nodes.last()) else {
        return Err(NurbsError::EmptyDomain);
    };
    let knots = repeat_n(first, DEGREE + 1)
        .chain(
            nodes
                .iter()
                .skip(1)
                .take(nodes.len().saturating_sub(2))
                .flat_map(|&(t, _, _)| repeat_n(t, DEGREE)),
        )
        .chain(repeat_n(last, DEGREE + 1))
        .collect_vec();
    let points = std::iter::once(point)
        .chain(
            nodes
                .array_windows()
                .flat_map(|&[(ta, a, da), (tb, b, db)]| {
                    let third = (tb - ta) / DEGREE as f64;
                    [a + da * third, b - db * third, b]
                }),
        )
        .collect_vec();
    crate::nurbs::NurbsCurve::new(KnotVector::new(knots, DEGREE, false)?, points, None)
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry3;
    use golf_spaces::Vector3;

    use super::*;
    use crate::geometry::Cylinder;
    use crate::geometry::Line;
    use crate::geometry::Plane;
    use crate::geometry::Sinusoid;
    use crate::geometry::Sphere;
    use crate::geometry::Surface;

    #[test]
    fn marching_snaps_the_step_to_an_end_within_parameter_rounding() {
        const FROM: f64 = 1e6;
        let plane = Surface::Plane(Plane);
        let line = Curve::Line(Line::new(FROM + 1.).expect("positive length"));
        let track = Track {
            surface: &plane,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(&line, golf_spaces::Rigid::IDENTITY),
            range: (Umm(FROM), Umm(FROM + 1.)),
            tolerance: 1e-6,
        };
        for (span, reaches_end) in [(1e-6, true), (2e-6, false)] {
            let to = FROM + span;
            let track = Track {
                range: (Umm(FROM), Umm(to)),
                ..track
            };
            let gap = std::cell::Cell::new(0.);
            let breaks = Sampler::new(&track, FitSampling::Marching, &[], &gap)
                .march(&[FROM, to], 1e-6, 32)
                .expect("straight interval");
            assert_eq!(breaks[1] == to, reaches_end);
            assert_eq!(breaks.last(), Some(&to));
        }
    }

    #[test]
    fn marching_does_not_leave_a_roundoff_interval_at_the_end() {
        const SPAN: f64 = 0.1;
        let surface = Surface::Plane(Plane);
        let curve = Curve::Line(Line::new(SPAN).expect("positive length"));
        let track = Track {
            surface: &surface,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY),
            range: (Umm(0.), Umm(SPAN)),
            tolerance: 1e-6,
        };
        let gap = std::cell::Cell::new(0.);
        let breaks = Sampler::new(&track, FitSampling::Marching, &[], &gap)
            .march(&[0., SPAN], 1e-6, 32)
            .expect("a straight projected edge can be marched");
        assert_eq!(breaks.len(), MARCH_STEPS + 1);
        assert_eq!(breaks.last(), Some(&SPAN));
    }

    #[test]
    fn marching_reserves_coverage_with_a_small_span_budget() {
        let surface = Surface::Plane(Plane);
        let curve = Curve::Sinusoid(
            Sinusoid::new(Vector3::X, Vector3::ZERO, Vector3::Y, 3., 1.)
                .expect("a regular bent curve"),
        );
        let track = Track {
            surface: &surface,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY),
            range: (Umm(0.), Umm(1.)),
            tolerance: 0.,
        };
        for initial in [&[0., 1.][..], &[0., 0.5, 1.][..]] {
            for limit in [1, 2, 4, 8].into_iter().filter(|&n| n >= initial.len() - 1) {
                let gap = std::cell::Cell::new(0.);
                let breaks = Sampler::new(&track, FitSampling::Marching, &[], &gap)
                    .march(initial, 0., limit)
                    .expect("coverage is retained even when the requested error is impossible");
                let expected = (0..=limit).map(|i| i as f64 / limit as f64).collect_vec();
                assert_eq!(breaks, expected);
            }
        }
    }

    #[test]
    fn marching_recovers_a_start_at_a_pole_from_a_later_break() {
        const ROUNDING: f64 = 1e-14;
        let surface = Surface::Sphere(Sphere::new(1.).expect("positive radius"));
        let curve = Curve::Line(Line::new(1.).expect("positive length"));
        let placement = Isometry3::translation(0., 0., 1.);
        let track = Track {
            surface: &surface,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(
                &curve,
                golf_spaces::Rigid::new(placement).expect("finite placement"),
            ),
            range: (Umm(0.), Umm(1.)),
            tolerance: 1e-6,
        };
        let expected = track
            .samples(&[Umm(0.), Umm(1.)])
            .expect("the later point resolves the pole");
        let gap = std::cell::Cell::new(0.);
        let mut sampler = Sampler::new(&track, FitSampling::Marching, &[], &gap);
        assert!(sampler.project(0., None).is_err());
        let breaks = sampler
            .march(&[0., 1.], 1e-6, 32)
            .expect("recover the pole");
        assert_eq!(breaks.first(), Some(&0.));
        assert_eq!(breaks.last(), Some(&1.));
        assert!(breaks.len() - 1 <= 32);
        let samples = sampler
            .samples(&breaks.iter().copied().map(Umm).collect_vec())
            .expect("continuous projection");
        assert_eq!(samples[0].uv, expected[0].uv);
        samples.iter().for_each(|sample| {
            let point = track.edge.point(sample.t).normalize();
            assert!((sample.foot - point).length() <= ROUNDING);
        });
    }

    #[test]
    fn hermite_preserves_cubic_positions_and_derivatives_with_unequal_intervals() {
        const ROUNDING: f64 = 1e-12;
        let at = |t: f64| Vector2::new(t.powi(3), t * t);
        let derivative = |t: f64| Vector2::new(3. * t * t, 2. * t);
        let nodes = [0., 0.25, 2.].map(|t| (t, at(t), derivative(t)));
        let curve = interpolate(&nodes).expect("ordered Hermite nodes");
        for t in [0., 0.1, 0.25, 0.5, 1., 2.] {
            let [point, slope] = curve.derivatives::<2>(t);
            assert!((point - at(t)).length() <= ROUNDING);
            assert!((slope - derivative(t)).length() <= ROUNDING);
        }
    }

    #[test]
    fn longitude_slope_on_either_side_of_the_conditioning_limit() {
        const NEED: f64 = 1e-8;
        let surface = Surface::Sphere(Sphere::new(1.).expect("positive radius"));
        for radius in [1e-2_f64, 1e-4] {
            let curve = Curve::Circle(
                crate::geometry::Circle::new(radius, radius).expect("one radian of latitude"),
            );
            let pose = Isometry3::translation(0., 0., (1. - radius * radius).sqrt());
            let track = Track {
                surface: &surface,
                isometry: &golf_spaces::Rigid::IDENTITY,
                edge: crate::geometry::Placed::borrowing(
                    &curve,
                    golf_spaces::Rigid::new(pose).expect("valid test placement"),
                ),
                range: (Umm(0.), Umm(curve.span())),
                tolerance: NEED,
            };
            let gap = std::cell::Cell::new(0.);
            let mut sampler = Sampler::new(&track, FitSampling::Uniform, &[], &gap);
            let sample = sampler.project(radius / 2., None).expect("off the pole");
            let slope = sampler.slope(sample).expect("longitude is determined");
            assert!((slope * radius - Vector2::X).length() <= NEED);
        }
    }

    #[test]
    fn an_offset_edges_slope_is_the_derivative_of_its_projection() {
        const DERIVATIVE_ROUNDING: f64 = 1e-8;
        let surface = Surface::Cylinder(Cylinder::new(1.).expect("positive radius"));
        let curve = Curve::Line(Line::new(1.).expect("positive length"));
        let placement = Isometry3::translation(0., 2., 0.);
        let track = Track {
            surface: &surface,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(
                &curve,
                golf_spaces::Rigid::new(placement).expect("finite placement"),
            ),
            range: (Umm(0.), Umm(curve.span())),
            tolerance: 1e-6,
        };
        let gap = std::cell::Cell::new(0.);
        let mut sampler = Sampler::new(&track, FitSampling::Uniform, &[], &gap);
        for t in [0., 0.5, 1.] {
            let sample = sampler
                .project(t, None)
                .expect("unique cylinder projection");
            let slope = sampler.slope(sample).expect("regular projected curve");
            let expected = Vector2::new(-2. / (t * t + 4.), 0.);
            assert!(
                (slope - expected).length() <= DERIVATIVE_ROUNDING,
                "{t}: {slope:?}"
            );
        }
    }

    #[test]
    fn offset_slope_handles_large_shifts_near_ends_uv_offsets_and_unresolvable_stencils() {
        const DERIVATIVE_ROUNDING: f64 = 1e-6;
        const CONSTANT_UV_ROUNDING: f64 = 1e-11;
        let surface = Surface::Cylinder(Cylinder::new(1.).expect("positive radius"));
        let circle =
            Curve::Circle(crate::geometry::Circle::full(2.).expect("radius 2 off cylinder"));
        for shift in [-1e6_f64, 1e6_f64] {
            let range = (Umm(shift), Umm(shift + 2.));
            let track = Track {
                surface: &surface,
                isometry: &golf_spaces::Rigid::IDENTITY,
                edge: crate::geometry::Placed::borrowing(&circle, golf_spaces::Rigid::IDENTITY),
                range,
                tolerance: 1e-6,
            };
            let gap = std::cell::Cell::new(0.);
            let mut sampler = Sampler::new(&track, FitSampling::Uniform, &[], &gap);
            for t in [range.0.0, (range.0.0 + range.1.0) / 2., range.1.0] {
                let sample = sampler.project(t, None).expect("cylinder projection");
                let slope = sampler.slope(sample).expect("finite-difference slope");
                // Radius-2 circle has dθ/dt = 0.5 -> cylinder radius 1 gives du/dt = 0.5.
                assert!(
                    (slope - Vector2::new(0.5, 0.)).length() <= DERIVATIVE_ROUNDING,
                    "shift={shift} t={t}: {slope:?}"
                );
            }
        }

        // Near-endpoint t = from + 1.5 * rounding::of(1.) stays well-conditioned (balanced mid),
        // and a constant UV offset of 1e6 does not cancel into spurious derivative noise.
        let plane = Surface::Plane(Plane);
        let lifted = Curve::Line(Line::new(1.).expect("unit line"));
        let track = Track {
            surface: &plane,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(
                &lifted,
                golf_spaces::Rigid::new(Isometry3::translation(0., 1e6, 1.))
                    .expect("finite placement"),
            ),
            range: (Umm(0.), Umm(1.)),
            tolerance: 1e-6,
        };
        let gap = std::cell::Cell::new(0.);
        let mut sampler = Sampler::new(&track, FitSampling::Uniform, &[], &gap);
        let near_end = 1.5 * rounding::of(1.);
        for t in [0., near_end, 0.5, 1. - near_end, 1.] {
            let sample = sampler.project(t, None).expect("plane projection");
            let slope = sampler.slope(sample).expect("offset slope");
            assert!(
                (slope - Vector2::X).length() <= CONSTANT_UV_ROUNDING,
                "t={t}: {slope:?}"
            );
        }

        // At 1e16, ulp is 2.0, so [1e16, 1e16 + 2.0] has no interior representable f64 stencil.
        let unresolvable = Track {
            surface: &surface,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(&circle, golf_spaces::Rigid::IDENTITY),
            range: (Umm(1e16), Umm(1e16 + 2.)),
            tolerance: 1e-6,
        };
        let gap = std::cell::Cell::new(0.);
        let mut sampler = Sampler::new(&unresolvable, FitSampling::Uniform, &[], &gap);
        let sample = sampler.project(1e16, None).expect("endpoint projection");
        assert!(matches!(sampler.slope(sample), Err(FitError::Ambiguous)));
    }

    #[test]
    fn offset_slope_avoids_underflow_on_tiny_interval_and_retains_evicted_marching_gap() {
        const TINY_SPAN: f64 = 1e-160;
        const SLOPE_ROUNDING: f64 = 1e-9;
        let plane = Surface::Plane(Plane);
        let line = Curve::Line(Line::new(TINY_SPAN).expect("positive tiny length"));
        let track = Track {
            surface: &plane,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(
                &line,
                golf_spaces::Rigid::new(Isometry3::translation(0., 0., 1.))
                    .expect("finite placement"),
            ),
            range: (Umm(0.), Umm(TINY_SPAN)),
            tolerance: 1e-165,
        };
        let gap = std::cell::Cell::new(0.);
        let mut sampler = Sampler::new(&track, FitSampling::Uniform, &[], &gap);
        for t in [0., 0.5 * TINY_SPAN, TINY_SPAN] {
            let sample = sampler.project(t, None).expect("tiny interval projection");
            let slope = sampler
                .slope(sample)
                .expect("finite slope without underflow");
            assert!(
                (slope - Vector2::X).length() <= SLOPE_ROUNDING,
                "t={t:e}: {slope:?}"
            );
        }

        // A narrow spike centered at the first marching trial's midpoint `span / 16` causes that
        // trial to fail and evict its midpoint, while `limit = 9` forces `coverage = span / 9` to
        // step past the spike without ever retaining a sample on it.
        const SPIKE: f64 = 0.5;
        const LATERAL: f64 = 0.25;
        const GAP_ROUNDING: f64 = 1e-12;
        const BASE_HALF: f64 = 0.01;
        let leg = (BASE_HALF * BASE_HALF + LATERAL * LATERAL + SPIKE * SPIKE).sqrt();
        // Choose flat prefix `pre` and suffix `post` so the spike peak sits at `total / 16` while
        // the spike base `[pre, pre + 2 * leg]` stays strictly inside `(total / 18, total / 9)`.
        let total = 100.;
        let peak_t = total / (2. * MARCH_STEPS as f64);
        let pre = peak_t - leg;
        let post = total - (peak_t + leg);
        let poly = Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                golf_spaces::Point3::new(0., 0., 0.),
                golf_spaces::Point3::new(pre, 0., 0.),
                golf_spaces::Point3::new(pre + BASE_HALF, LATERAL, SPIKE),
                golf_spaces::Point3::new(pre + 2. * BASE_HALF, 0., 0.),
                golf_spaces::Point3::new(pre + 2. * BASE_HALF + post, 0., 0.),
            ])
            .expect("narrow spike polyline"),
        );
        let span = poly.span();
        assert!((span - total).abs() <= GAP_ROUNDING);
        let track = Track {
            surface: &plane,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(&poly, golf_spaces::Rigid::IDENTITY),
            range: (Umm(0.), Umm(span)),
            tolerance: 1e-6,
        };
        let gap = std::cell::Cell::new(0.);
        let mut sampler = Sampler::new(&track, FitSampling::Marching, &[], &gap);
        let _ = sampler
            .march(&[0., span], 1e-6, MARCH_STEPS + 1)
            .expect("march completes");
        assert!(
            sampler.samples.values().all(|s| s.gap <= GAP_ROUNDING),
            "expected all surviving marching samples on the plane, got {:?}",
            sampler.samples.values().map(|s| s.gap).collect_vec()
        );
        assert!(
            (gap.get() - SPIKE).abs() <= GAP_ROUNDING,
            "evicted marching peak {SPIKE} not preserved: {}",
            gap.get()
        );

        // Nearly parallel surface partials trigger conditioning fallback cleanly in `slope`.
        const SHEAR: f64 = 1e-5;
        const TANGENT_ROUNDING: f64 = 1e-5;
        let knots = KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots");
        let patch = Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(
            crate::nurbs::NurbsSurface::new(
                knots.clone(),
                knots,
                vec![
                    golf_spaces::Point3::new(0., 0., 0.),
                    golf_spaces::Point3::new(1., SHEAR, 0.),
                    golf_spaces::Point3::new(1., 0., 0.),
                    golf_spaces::Point3::new(2., SHEAR, 0.),
                ],
                None,
            )
            .expect("sheared bilinear patch"),
        )));
        let line = Curve::Line(Line::new(0.5).expect("unit line"));
        let track = Track {
            surface: &patch,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(
                &line,
                golf_spaces::Rigid::new(Isometry3::translation(0.5, 0.25 * SHEAR, 0.))
                    .expect("finite placement"),
            ),
            range: (Umm(0.), Umm(0.5)),
            tolerance: 1e-6,
        };
        let gap = std::cell::Cell::new(0.);
        let mut sampler = Sampler::new(&track, FitSampling::Uniform, &[], &gap);
        let sample = sampler
            .project(0.25, None)
            .expect("projection on sheared patch");
        let slope = sampler
            .slope(sample)
            .expect("finite slope on sheared patch");
        assert!(slope.is_finite());
        let [du, dv] = patch.derivatives(sample.uv);
        assert!(
            (du * slope.x + dv * slope.y - Vector3::X).length() <= TANGENT_ROUNDING,
            "reconstructed tangent missed: {slope:?}"
        );
    }
}
