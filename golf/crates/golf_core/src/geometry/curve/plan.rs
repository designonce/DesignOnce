/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where to put a curve's mesh points so its chords meet a tolerance, worked out from each kind's
//! own geometry: closed forms for lines and circles, corners for polylines, and a
//! spacing per piece from a bound on the second derivative for the rest.

use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::MeshTolerance;
use golf_spaces::Toleranced;
use golf_spaces::real;
use golf_spaces::rounding;

use super::Curve;
use crate::geometry::Umm;

/// Pieces a curve with no bound of its own is cut into, each estimated from samples.
const PIECES: usize = 16;
/// Samples across each such piece.
const PIECE_SAMPLES: usize = 8;
/// Room added to a bound estimated from samples, for the peaks between them.
const ESTIMATE_MARGIN: f64 = 1.25;

/// The largest step of length along a curve with curvature at most `curvature` that keeps a chord
/// within the tolerance and turning less than its angle. Infinite where nothing limits it.
fn arc_step(curvature: f64, tolerance: &MeshTolerance) -> f64 {
    let mut step = f64::INFINITY;
    if curvature > 0. {
        if tolerance.chord > 0. {
            // The sag of a chord of an arc spanning `θ` is `r(1 - cos(θ/2))`.
            let radius = 1. / curvature;
            let half = real::acos((1. - tolerance.chord / radius).clamp(-1., 1.));
            step = step.min(2. * half * radius);
        }
        if tolerance.angle > 0. {
            step = step.min(tolerance.angle / curvature);
        }
    }
    if tolerance.max_length > 0. {
        step = step.min(tolerance.max_length);
    }
    step
}

/// The most steps a plan takes over one piece of a curve. Past it the steps are longer than the
/// tolerance asks, and the plan's error bounds the longer chords.
pub const MOST_STEPS: usize = 1 << 22;

/// `count` equal steps over `from..to`, at least one and at most [`MOST_STEPS`].
fn even(from: f64, to: f64, count: usize) -> Vec<f64> {
    let count = count.clamp(1, MOST_STEPS);
    (0..=count)
        .map(|i| from + (to - from) * i as f64 / count as f64)
        .collect()
}

/// Steps of at most `step` over `from..to`.
fn stepped(from: f64, to: f64, step: f64) -> Vec<f64> {
    let count = match step.is_finite() && step > 0. {
        true => ((to - from).abs() / step).ceil() as usize,
        false => 1,
    };
    even(from, to, count)
}

/// A piece of the range with a bound on `|C''|` and on the speed `|C'|` over it.
struct PlanPiece {
    from: f64,
    to: f64,
    second: f64,
    slowest: f64,
    fastest: f64,
    proven: bool,
}

impl PlanPiece {
    /// The largest step of `u` over the piece that the tolerance allows.
    fn step(&self, tolerance: &MeshTolerance) -> f64 {
        let mut step = f64::INFINITY;
        if self.second > 0. {
            if tolerance.chord > 0. {
                // A chord over `h` of `u` sags at most `|C''|·h²/8`.
                step = step.min((8. * tolerance.chord / self.second).sqrt());
            }
            if tolerance.angle > 0. && self.slowest > 0. {
                // The tangent turns at most `|C''|/|C'|` per unit of `u`.
                step = step.min(tolerance.angle * self.slowest / self.second);
            }
        }
        if tolerance.max_length > 0. && self.fastest > 0. {
            step = step.min(tolerance.max_length / self.fastest);
        }
        step
    }
}

impl<V: Coords> Curve<V> {
    /// The parameters of the mesh points over `range` that the tolerance needs, in order from
    /// `range.0` to `range.1` and including both, at most [`MOST_STEPS`] steps to a piece. The
    /// error is a bound on how far a chord between neighbouring points strays from the curve.
    pub fn plan(&self, range: (Umm, Umm), tolerance: &MeshTolerance) -> Toleranced<Vec<f64>> {
        let (from, to) = (range.0.0, range.1.0);
        match self {
            Curve::Line(_) => {
                let step = arc_step(0., tolerance);
                Toleranced::exact(stepped(from, to, step))
            }
            Curve::Circle(c) => {
                // `u` is length along the circle, so the closed form spaces the points evenly.
                let step = arc_step(1. / c.radius(), tolerance);
                let params = stepped(from, to, step);
                let sag = sag_of_arc(c.radius(), length_of_step(&params));
                Toleranced::new(params, Error::proven(sag))
            }
            Curve::Ellipse(c) => {
                let mut plan = ellipse_plan(c, from.min(to), from.max(to), tolerance);
                if to < from {
                    plan.value.reverse();
                }
                plan
            }
            Curve::Polyline(p) => {
                // The corners are the points; nothing lies between them to sample.
                let mut params = vec![from];
                for &corner in p.corners() {
                    if corner > from.min(to) && corner < from.max(to) {
                        params.push(corner);
                    }
                }
                if to < from {
                    params[1..].reverse();
                }
                params.push(to);
                let params = match tolerance.max_length > 0. {
                    true => params
                        .windows(2)
                        .flat_map(|w| {
                            let mut piece = stepped(w[0], w[1], tolerance.max_length);
                            piece.pop();
                            piece
                        })
                        .chain([to])
                        .collect(),
                    false => params,
                };
                Toleranced::exact(params)
            }
            Curve::Sinusoid(s) => {
                // `|C''| = ω²|a cos ωu + b sin ωu| ≤ ω²(|a| + |b|)`; the speed is sampled.
                let w2 = s.omega() * s.omega();
                let second = w2 * (s.a().length() + s.b().length());
                let (slowest, fastest) = speeds(self, from, to);
                let piece = PlanPiece {
                    from,
                    to,
                    second,
                    slowest,
                    fastest,
                    proven: true,
                };
                planned(&[piece], tolerance)
            }
            Curve::Spiral(s) => {
                // One piece per eighth of a turn, each with the bound of its own turn, so that the
                // narrow turns of a widening spiral are not stepped as finely as its widest.
                let eighth = TAU / s.omega() / 8.;
                let (lo, hi) = (from.min(to), from.max(to));
                let margin = rounding::of(lo.abs().max(hi.abs()));
                let mut cuts = vec![lo];
                let mut k = (lo / eighth).floor() + 1.;
                while k * eighth < hi - margin {
                    if k * eighth > lo + margin {
                        cuts.push(k * eighth);
                    }
                    k += 1.;
                }
                cuts.push(hi);
                if from > to {
                    cuts.reverse();
                }
                let pieces = cuts
                    .windows(2)
                    .map(|w| {
                        let (slowest, fastest) = speeds(self, w[0], w[1]);
                        PlanPiece {
                            from: w[0],
                            to: w[1],
                            second: s.second_most((w[0].min(w[1]), w[0].max(w[1]))),
                            slowest,
                            fastest,
                            proven: true,
                        }
                    })
                    .collect::<Vec<_>>();
                planned(&pieces, tolerance)
            }
            Curve::Nurbs(n) => {
                let pieces = n
                    .span_bounds()
                    .iter()
                    .filter(|span| span.domain.1 > from.min(to) && span.domain.0 < from.max(to))
                    .map(|span| {
                        let (a, b) = (
                            span.domain.0.max(from.min(to)),
                            span.domain.1.min(from.max(to)),
                        );
                        let (slowest, fastest) = speeds(self, a, b);
                        PlanPiece {
                            from: a,
                            to: b,
                            second: span.bound,
                            slowest,
                            fastest,
                            proven: true,
                        }
                    })
                    .collect::<Vec<_>>();
                let mut plan = planned(&pieces, tolerance);
                if to < from {
                    plan.value.reverse();
                }
                plan
            }
            Curve::Mapped(_) | Curve::Coordinates(_) => {
                let (lo, hi) = (from.min(to), from.max(to));
                let pieces = (0..PIECES)
                    .map(|i| {
                        let a = lo + (hi - lo) * i as f64 / PIECES as f64;
                        let b = lo + (hi - lo) * (i + 1) as f64 / PIECES as f64;
                        let second = sampled_second(self, a, b) * ESTIMATE_MARGIN;
                        let (slowest, fastest) = speeds(self, a, b);
                        PlanPiece {
                            from: a,
                            to: b,
                            second,
                            slowest,
                            fastest,
                            proven: false,
                        }
                    })
                    .collect::<Vec<_>>();
                let mut plan = planned(&pieces, tolerance);
                if to < from {
                    plan.value.reverse();
                }
                plan
            }
        }
    }
}

/// The share of the step its bounds allow that a shortened step leaves out, so that rounding keeps
/// its sag within the tolerance.
const SHORTENED: f64 = 1e-9;

/// The ellipse's plan over `lo..hi` of `u`: from each point, the longest step the closed-form
/// bounds over that step allow.
fn ellipse_plan(
    c: &super::Ellipse,
    lo: f64,
    hi: f64,
    tolerance: &MeshTolerance,
) -> Toleranced<Vec<f64>> {
    let mut params = vec![lo];
    let mut sag = 0f64;
    let mut at = lo;
    while at < hi {
        // The rest where its bounds allow it, else the step they allow: the bounds over a shorter
        // step are no wider, so they allow it too.
        let allowed = ellipse_piece(c, at, hi).step(tolerance);
        // At most `MOST_STEPS` steps over the range, the longer chords' sag kept in the error.
        let least = (hi - lo) / MOST_STEPS as f64;
        // The next of the `MOST_STEPS` even steps' ends past `at`.
        let grid = |k: f64| lo + (hi - lo) * (k / MOST_STEPS as f64);
        let mut k = ((at - lo) / least).floor() + 1.;
        while grid(k) <= at {
            k += 1.;
        }
        let next = match allowed >= hi - at || allowed <= 0. || k >= MOST_STEPS as f64 {
            true => hi,
            false if allowed < least => grid(k),
            false => at + allowed * (1. - SHORTENED),
        };
        sag = sag.max(ellipse_piece(c, at, next).second * (next - at).powi(2) / 8.);
        params.push(next);
        at = next;
    }
    Toleranced::new(params, Error::proven(sag))
}

/// The ellipse over `from..to` of `u`, with its closed-form bounds: per unit of `u`, `|C'|` is
/// `√(rx² sin²θ + ry² cos²θ) / scale` and `|C''|` is `√(rx² cos²θ + ry² sin²θ) / scale²`.
fn ellipse_piece(c: &super::Ellipse, from: f64, to: f64) -> PlanPiece {
    let scale = c.scale();
    let theta = |u: f64| c.angle(Umm(u));
    let (ta, tb) = (theta(from).min(theta(to)), theta(from).max(theta(to)));
    let half_turn = PI;
    // `cos²θ` is 1 at whole half turns, 0 half way between, and monotonic in between.
    let crosses =
        |offset: f64| ((tb - offset) / half_turn).floor() >= ((ta - offset) / half_turn).ceil();
    let ends = [ta, tb].map(|t| real::cos(t).powi(2));
    let high = match crosses(0.) {
        true => 1.,
        false => ends[0].max(ends[1]),
    };
    let low = match crosses(half_turn / 2.) {
        true => 0.,
        false => ends[0].min(ends[1]),
    };
    let (rx, ry) = (c.x_radius(), c.y_radius());
    let speed = |cos2: f64| (rx * rx * (1. - cos2) + ry * ry * cos2).sqrt() / scale;
    let second = |cos2: f64| (rx * rx * cos2 + ry * ry * (1. - cos2)).sqrt() / (scale * scale);
    PlanPiece {
        from,
        to,
        second: second(low).max(second(high)),
        slowest: speed(low).min(speed(high)),
        fastest: speed(low).max(speed(high)),
        proven: true,
    }
}

/// The sag of a chord spanning `length` of an arc of `radius`.
fn sag_of_arc(radius: f64, length: f64) -> f64 {
    radius * (1. - real::cos(length / (2. * radius)))
}

/// The longest step between neighbouring parameters.
fn length_of_step(params: &[f64]) -> f64 {
    params
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0., f64::max)
}

/// The slowest and fastest speed `|C'|` sampled over `from..to`.
fn speeds<V: Coords>(curve: &Curve<V>, from: f64, to: f64) -> (f64, f64) {
    (0..=PIECE_SAMPLES)
        .map(|i| from + (to - from) * i as f64 / PIECE_SAMPLES as f64)
        .map(|u| curve.tangent(Umm(u)).length())
        .fold((f64::INFINITY, 0f64), |(lo, hi), v| (lo.min(v), hi.max(v)))
}

/// The largest `|C''|` sampled over `from..to`, by differences of the tangent.
fn sampled_second<V: Coords>(curve: &Curve<V>, from: f64, to: f64) -> f64 {
    let h = (to - from) / PIECE_SAMPLES as f64;
    if h <= 0. {
        return 0.;
    }
    (0..PIECE_SAMPLES)
        .map(|i| from + h * i as f64)
        .map(|u| ((curve.tangent(Umm(u + h)) - curve.tangent(Umm(u))) / h).length())
        .fold(0., f64::max)
}

/// The plan over consecutive pieces, each stepped by its own allowance, joined without repeats.
fn planned(pieces: &[PlanPiece], tolerance: &MeshTolerance) -> Toleranced<Vec<f64>> {
    let mut params: Vec<f64> = Vec::new();
    let mut sag = 0f64;
    let mut proven = true;
    for piece in pieces {
        let step = piece.step(tolerance);
        let points = stepped(piece.from, piece.to, step);
        let h = length_of_step(&points);
        sag = sag.max(piece.second * h * h / 8.);
        proven &= piece.proven;
        let skip = usize::from(!params.is_empty());
        params.extend(points.into_iter().skip(skip));
    }
    let error = Error::new(sag, proven);
    Toleranced::new(params, error)
}
