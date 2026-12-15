/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Bounds on a surface's second derivatives over a box of its parameters, and the spacing a mesh
//! tolerance needs from them.

use golf_spaces::Error;
use golf_spaces::MeshTolerance;
use golf_spaces::Point2;
use golf_spaces::Toleranced;
use golf_spaces::real;
use golf_spaces::rounding;

use super::Surface;
use crate::geometry::UVmm;

/// Samples across a box each way, for surfaces with no bound of their own.
const SAMPLES: usize = 8;
/// Room added to a bound estimated from samples, for the peaks between them.
const ESTIMATE_MARGIN: f64 = 1.25;

impl Surface {
    /// Proven bounds on `|S_u|`, `|S_v|`, `|S_uu|`, `|S_uv|` and `|S_vv|` over the box from `lo` to
    /// `hi`, with the rounding in evaluating them, for planes, offsets, and extrusions,
    /// revolutions, lofts and sweeps whose curves have bounds there. Along a periodic parameter a
    /// box past the surface's range is taken as the whole period. `None` for other kinds, where
    /// the box leaves the range of a parameter that is not periodic, as evaluation there stops at
    /// the range's end, or where a bound is not finite.
    pub fn box_derivative_bounds(&self, lo: UVmm, hi: UVmm) -> Option<[f64; 5]> {
        let (mut lo, mut hi) = (lo.0.min(hi.0), lo.0.max(hi.0));
        let bounded = super::offset_bounds::Bounded::new(self).ok();
        let everywhere = [
            golf_spaces::Vector2::splat(f64::NEG_INFINITY),
            golf_spaces::Vector2::splat(f64::INFINITY),
        ];
        let [mut low, mut high] = bounded.as_ref().map_or(everywhere, |b| b.domain());
        if let Some([a, b]) = self.clamped_rectangle() {
            low = low.max(golf_spaces::Vector2::new(a.u(), a.v()));
            high = high.min(golf_spaces::Vector2::new(b.u(), b.v()));
        }
        let periods = self.periods();
        for axis in 0..2 {
            let outside = lo[axis] < low[axis] || hi[axis] > high[axis];
            match (periods[axis], outside) {
                (_, false) => {}
                (Some(_), true) => {
                    lo[axis] = low[axis];
                    hi[axis] = high[axis];
                }
                (None, true) => return None,
            }
        }
        let (lo, hi) = (UVmm(lo), UVmm(hi));
        let joined = |b: crate::nurbs::SurfaceBounds| {
            [
                b.first[0],
                b.first[1],
                b.second[0],
                b.second[1],
                b.second[2],
            ]
        };
        let bounds = match (self, bounded) {
            (Surface::Plane(_), _) => [1., 1., 0., 0., 0.],
            (Surface::Sweep(s), _) => joined(s.derivative_bounds(lo, hi)?),
            (Surface::Helicoid(s), _) => joined(s.derivative_bounds(lo, hi)?),
            (Surface::Offset(s), _) => joined(s.derivative_bounds(lo, hi)?),
            (_, Some(bounded)) => {
                let b = bounded.bounds([lo, hi])?;
                let d = b.derivatives;
                [
                    d[1][0] + b.first_error[0],
                    d[0][1] + b.first_error[1],
                    d[2][0] + b.second_error[0],
                    d[1][1] + b.second_error[1],
                    d[0][2] + b.second_error[2],
                ]
            }
            _ => return None,
        };
        bounds.iter().all(|b| b.is_finite()).then_some(bounds)
    }

    /// Bounds on `|S_uu|`, `|S_uv|` and `|S_vv|` over the box from `lo` to `hi`. Proven for
    /// planes, cylinders, cones, spheres, tori, NURBS and extrusions whose section's kind has a
    /// bound; estimated from samples otherwise.
    pub fn second_bounds(&self, lo: UVmm, hi: UVmm) -> Toleranced<[f64; 3]> {
        let proven = |bounds| Toleranced::exact(bounds);
        match self {
            Surface::Plane(_) => proven([0.; 3]),
            Surface::Cylinder(c) => proven([1. / c.radius(), 0., 0.]),
            Surface::Cone(c) => {
                let (s, tan) = (c.u_scale(), c.slope());
                let radius = (c.radius() + lo.v() * tan)
                    .abs()
                    .max((c.radius() + hi.v() * tan).abs());
                proven([radius / (s * s), tan.abs() / s, 0.])
            }
            Surface::Sphere(s) => {
                let r = s.radius();
                proven([1. / r, 1. / r, 1. / r])
            }
            Surface::Torus(t) => {
                let (big, small) = (t.major_radius(), t.minor_radius());
                proven([(big + small) / (big * big), 1. / big, 1. / small])
            }
            Surface::Nurbs(n) => {
                // On a periodic axis the box is taken into the base period, in two parts where it
                // crosses the end, so that the patches past the end are the ones at the start.
                let (min, _) = n.spline().domain();
                let periods = n.periods();
                let ranges = |axis: usize, lo: f64, hi: f64| match periods[axis] {
                    Some(period) => wrapped(lo, hi, min[axis], period),
                    None => vec![(lo, hi)],
                };
                let (us, vs) = (ranges(0, lo.u(), hi.u()), ranges(1, lo.v(), hi.v()));
                let meets = |(a, b): (f64, f64), (lo, hi): &(f64, f64)| b >= *lo && a <= *hi;
                let patches = n
                    .patch_bounds()
                    .iter()
                    .filter(|p| {
                        us.iter().any(|r| meets(p.u, r)) && vs.iter().any(|r| meets(p.v, r))
                    })
                    .collect::<Vec<_>>();
                match patches.is_empty() {
                    true => self.sampled(lo, hi),
                    false => {
                        let most = patches.iter().fold([0f64; 3], |m, p| {
                            [m[0].max(p.uu), m[1].max(p.uv), m[2].max(p.vv)]
                        });
                        Toleranced::exact(most)
                    }
                }
            }
            Surface::Loft(l) => match l.proven_second_bounds() {
                Some(bounds) => proven(bounds),
                None => self.sampled(lo, hi),
            },
            Surface::Extrusion(e) => match e.second_bound(lo.u(), hi.u()) {
                Some(uu) => proven([uu, 0., 0.]),
                None => self.sampled(lo, hi),
            },
            Surface::Sweep(s) => match s.derivative_bounds(lo, hi) {
                Some(bounds) => proven(bounds.second),
                None => self.sampled(lo, hi),
            },
            Surface::Helicoid(s) => match s.derivative_bounds(lo, hi) {
                Some(bounds) => proven(bounds.second),
                None => self.sampled(lo, hi),
            },
            Surface::Offset(s) => match s.derivative_bounds(lo, hi) {
                Some(bounds) => proven(bounds.second),
                None => self.sampled(lo, hi),
            },
            Surface::Revolution(r) => match r.derivative_bounds(lo.v(), hi.v()) {
                Some((second, _)) => proven(second),
                None => self.sampled(lo, hi),
            },
            // Flat triangles, passed through by the mesher.
            Surface::Mesh(_) => Toleranced::new([0.; 3], Error::ZERO),
        }
    }

    /// A proven bound on the absolute values of the principal curvatures over the box from `lo`
    /// to `hi`: how fast the unit normal turns per unit of length along the surface. `None` for
    /// kinds with no such bound, a cone's box across its apex, a spindle torus, and a NURBS whose
    /// `S_u × S_v` is not proven away from zero over the box.
    pub fn curvature_bound(&self, lo: UVmm, hi: UVmm) -> Option<f64> {
        match self {
            Surface::Plane(_) => Some(0.),
            Surface::Cylinder(c) => Some(1. / c.radius()),
            Surface::Sphere(s) => Some(1. / s.radius()),
            // The curvatures are `1 / r` and `cos θ / (R + r cos θ)`, largest at `θ = π`.
            Surface::Torus(t) => {
                let (big, small) = (t.major_radius(), t.minor_radius());
                (big > small).then(|| (1. / small).max(1. / (big - small)))
            }
            // The curvatures are zero and `cos(half angle) / radius`, the radius at `v`.
            Surface::Cone(c) => {
                let tan = c.slope();
                let [near, far] = [lo.v(), hi.v()].map(|v| c.radius() + v * tan);
                (near * far > 0.).then(|| 1. / (near.abs().min(far.abs()) * real::hypot(1., tan)))
            }
            Surface::Nurbs(n) => {
                let (min, _) = n.spline().domain();
                let periods = n.periods();
                let ranges = |axis: usize, lo: f64, hi: f64| match periods[axis] {
                    Some(period) => wrapped(lo, hi, min[axis], period),
                    None => vec![(lo, hi)],
                };
                let (us, vs) = (ranges(0, lo.u(), hi.u()), ranges(1, lo.v(), hi.v()));
                us.iter()
                    .flat_map(|u| vs.iter().map(move |v| (u, v)))
                    .map(|(u, v)| {
                        n.spline()
                            .curvature_bound(Point2::new(u.0, v.0), Point2::new(u.1, v.1))
                    })
                    .try_fold(0., |most: f64, bound| Some(most.max(bound?)))
            }
            _ => None,
        }
    }

    /// Second derivative bounds estimated from differences of the derivatives on a grid.
    fn sampled(&self, lo: UVmm, hi: UVmm) -> Toleranced<[f64; 3]> {
        let (du, dv) = (
            (hi.u() - lo.u()) / SAMPLES as f64,
            (hi.v() - lo.v()) / SAMPLES as f64,
        );
        let mut most = [0f64; 3];
        for i in 0..SAMPLES {
            for j in 0..SAMPLES {
                let at = UVmm::new(lo.u() + du * i as f64, lo.v() + dv * j as f64);
                let [su, sv] = self.derivatives(at);
                if du > 0. {
                    let [su_next, sv_next] = self.derivatives(UVmm::new(at.u() + du, at.v()));
                    most[0] = most[0].max(((su_next - su) / du).length());
                    most[1] = most[1].max(((sv_next - sv) / du).length());
                }
                if dv > 0. {
                    let [_, sv_next] = self.derivatives(UVmm::new(at.u(), at.v() + dv));
                    most[2] = most[2].max(((sv_next - sv) / dv).length());
                }
            }
        }
        Toleranced::new(most.map(|b| b * ESTIMATE_MARGIN), Error::estimated(0.))
    }

    /// The largest step in `u` and in `v` over the box that the tolerance allows, `INFINITY` for
    /// no limit. A flat triangle with corners on the surface strays at most `½·M·R²` from it, so
    /// each step keeps that within the chord tolerance.
    pub fn spacing(&self, lo: UVmm, hi: UVmm, tolerance: &MeshTolerance) -> Toleranced<[f64; 2]> {
        self.spacing_and_speed(lo, hi, tolerance).steps
    }

    /// [`Self::spacing`] and [`Self::speed_bound`], sampling the speeds at most once.
    pub(in crate::geometry) fn spacing_and_speed(
        &self,
        lo: UVmm,
        hi: UVmm,
        tolerance: &MeshTolerance,
    ) -> Spacing {
        let bounds = self.second_bounds(lo, hi);
        let [uu, uv, vv] = bounds.value;
        let by_speed = tolerance.angle > 0. || tolerance.max_length > 0.;
        let closed = self.closed_speed_bound(lo, hi);
        let sampled = (by_speed || closed.is_none()).then(|| self.speeds(lo, hi));
        // Only read where a step rests on the speeds.
        let (slowest, fastest, size) = sampled.unwrap_or(([0.; 2], [0.; 2], 0.));
        let fastest = closed.map_or(fastest, |bound| [bound; 2]);
        let spans = [hi.u() - lo.u(), hi.v() - lo.v()];
        // A side whose slowest speed moves it across the box by no more than the rounding of the
        // surface's points is singular, as a collapsed side is: its normal has no direction, and
        // no step keeps it within the angle.
        let moving = |axis: usize| slowest[axis] * spans[axis] > rounding::of(size);
        let step = |second: f64, axis: usize| {
            let mut step = f64::INFINITY;
            if second > 0. {
                if tolerance.chord > 0. {
                    step = step.min((8. * tolerance.chord / second).sqrt());
                }
                if tolerance.angle > 0. && moving(axis) {
                    step = step.min(tolerance.angle * slowest[axis] / second);
                }
            }
            if tolerance.max_length > 0. && fastest[axis] > 0. {
                step = step.min(tolerance.max_length / fastest[axis]);
            }
            step
        };
        let wanted = [step(uu + uv, 0), step(vv + uv, 1)];
        let by_chord = [uu + uv, vv + uv].map(|second| match second > 0. && tolerance.chord > 0. {
            true => (8. * tolerance.chord / second).sqrt(),
            false => f64::INFINITY,
        });
        // At most `MOST_STEPS` steps across the box; a longer step's chords stray further, as far
        // past the chord tolerance as `past` says.
        let steps =
            [0, 1].map(|axis| wanted[axis].max(spans[axis] / crate::geometry::MOST_STEPS as f64));
        let past = [uu + uv, vv + uv]
            .iter()
            .zip(steps.iter().zip(wanted))
            .filter(|(_, (step, wanted))| **step > *wanted)
            .map(|(second, (step, _))| second * step * step / 8. - tolerance.chord)
            .fold(0., f64::max);
        // Steps from the angle rest on the slowest speeds, which are sampled, and steps from the
        // longest side on the fastest, which are sampled except where they have closed forms. A
        // step past the angle's or the longest side's is not bounded by the chord's excess alone.
        let sampled_steps =
            (tolerance.angle > 0. && uu + uv + vv > 0.) || (by_speed && closed.is_none());
        let floored_past_speed =
            (0..2).any(|axis| steps[axis] > wanted[axis] && wanted[axis] < by_chord[axis]);
        let error = match sampled_steps || floored_past_speed {
            true => golf_spaces::Error::estimated(bounds.error.bound()),
            false => bounds.error,
        };
        let speed = match closed {
            Some(bound) => Toleranced::exact(bound),
            None => Toleranced::new(
                fastest[0].max(fastest[1]),
                golf_spaces::Error::estimated(0.),
            ),
        };
        let error = match past > 0. {
            true => error.max(golf_spaces::Error::new(past, error.is_proven())),
            false => error,
        };
        Spacing {
            steps: Toleranced::new(steps, error),
            speed,
            wanted,
        }
    }

    /// A bound on `|S_u|` and `|S_v|` over the box: proven for planes, cylinders, spheres, cones,
    /// tori and extrusions of lines, circles, ellipses, sinusoids and spirals, whose speeds have
    /// closed forms, and sampled for other surfaces.
    pub fn speed_bound(&self, lo: UVmm, hi: UVmm) -> Toleranced<f64> {
        match self.closed_speed_bound(lo, hi) {
            Some(bound) => Toleranced::exact(bound),
            None => {
                let (_, fastest, _) = self.speeds(lo, hi);
                Toleranced::new(
                    fastest[0].max(fastest[1]),
                    golf_spaces::Error::estimated(0.),
                )
            }
        }
    }

    /// [`Self::speed_bound`] where the surface's speeds have closed forms.
    fn closed_speed_bound(&self, lo: UVmm, hi: UVmm) -> Option<f64> {
        match self {
            // `u` and `v` are lengths on them, except a sphere's `u`, which is shorter away from
            // its equator.
            Surface::Plane(_) | Surface::Cylinder(_) | Surface::Sphere(_) => Some(1.),
            Surface::Cone(c) => {
                let tan = c.slope();
                let radius = (c.radius() + lo.v() * tan)
                    .abs()
                    .max((c.radius() + hi.v() * tan).abs());
                // `|S_u|` is the radius over `u`'s scale; `|S_v|` is the length along a ruling
                // per unit of height.
                Some((radius / c.u_scale()).max((1. + tan * tan).sqrt()))
            }
            Surface::Torus(t) => {
                Some(((t.major_radius() + t.minor_radius()) / t.major_radius()).max(1.))
            }
            Surface::Extrusion(e) => e.speed_bound(lo.u(), hi.u()),
            Surface::Revolution(r) => r
                .derivative_bounds(lo.v(), hi.v())
                .map(|(_, [u, v])| u.max(v)),
            Surface::Sweep(s) => s
                .derivative_bounds(lo, hi)
                .map(|bounds| bounds.first[0].max(bounds.first[1])),
            Surface::Helicoid(s) => s
                .derivative_bounds(lo, hi)
                .map(|bounds| bounds.first[0].max(bounds.first[1])),
            Surface::Offset(s) => s
                .derivative_bounds(lo, hi)
                .map(|bounds| bounds.first[0].max(bounds.first[1])),
            _ => None,
        }
    }

    /// The slowest and fastest speeds sampled each way over the box, and the size of the points
    /// sampled.
    fn speeds(&self, lo: UVmm, hi: UVmm) -> ([f64; 2], [f64; 2], f64) {
        let mut slowest = [f64::INFINITY; 2];
        let mut fastest = [0f64; 2];
        let mut size = 0f64;
        for i in 0..=SAMPLES {
            for j in 0..=SAMPLES {
                let at = UVmm::new(
                    lo.u() + (hi.u() - lo.u()) * i as f64 / SAMPLES as f64,
                    lo.v() + (hi.v() - lo.v()) * j as f64 / SAMPLES as f64,
                );
                size = size.max(rounding::size_of([self.point(at)]));
                let derivatives = self.derivatives(at);
                for (axis, d) in derivatives.iter().enumerate() {
                    slowest[axis] = slowest[axis].min(d.length());
                    fastest[axis] = fastest[axis].max(d.length());
                }
            }
        }
        (slowest, fastest, size)
    }
}

/// What [`Surface::spacing_and_speed`] finds over a box.
pub(in crate::geometry) struct Spacing {
    /// [`Surface::spacing`].
    pub steps: Toleranced<[f64; 2]>,
    /// [`Surface::speed_bound`].
    pub speed: Toleranced<f64>,
    /// The steps the tolerance asks for, before they are made at least the box's span over
    /// [`MOST_STEPS`](crate::geometry::MOST_STEPS).
    pub wanted: [f64; 2],
}

/// The range from `lo` to `hi` of a parameter of `period` whose base period starts at `start`, in
/// the base period: one range, or two where it crosses the end; the whole period where it is as
/// long.
fn wrapped(lo: f64, hi: f64, start: f64, period: f64) -> Vec<(f64, f64)> {
    if period.is_nan() || period <= 0. || hi - lo >= period {
        return vec![(start, start + period)];
    }
    let from = start + (lo - start).rem_euclid(period);
    let to = from + (hi - lo);
    match to > start + period {
        true => vec![(from, start + period), (start, to - period)],
        false => vec![(from, to)],
    }
}
