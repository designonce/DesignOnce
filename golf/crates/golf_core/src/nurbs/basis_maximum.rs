/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The greatest value of one basis function over its support.

use golf_spaces::rounding;

use crate::nurbs::KnotVector;

/// Samples of a span's slope for each degree.
const SAMPLES: usize = 4;
/// Steps of regula falsi placing where a basis function's slope is zero on one span.
const SOLVE_STEPS: usize = 100;

impl KnotVector {
    /// The greatest value of basis function `index`, which is not zero from knot `index` to knot
    /// `index + degree + 1`, and where it is, as `(u, value)`: the first such point along the
    /// knots, to rounding. `None` where the knots have no function `index`.
    pub fn basis_maximum(&self, index: usize) -> Option<(f64, f64)> {
        let p = self.degree();
        let local = self.knots().get(index..=index + p + 1)?;
        let mut best: Option<(f64, f64)> = None;
        let mut keep = |u: f64, value: f64| {
            if best.is_none_or(|(_, b)| value > b) {
                best = Some((u, value));
            }
        };
        for k in (0..=p).filter(|&k| local[k] < local[k + 1]) {
            let piece = |u: f64| piece(local, k, u);
            let (lo, hi) = (local[k], local[k + 1]);
            // The slope's sign changes at most once over the support, so a change inside the span
            // is between two of these samples, or at one.
            let samples = (0..=SAMPLES * p)
                .map(|j| lo + (hi - lo) * j as f64 / (SAMPLES * p) as f64)
                .map(|u| (u, piece(u)))
                .collect::<Vec<_>>();
            samples.iter().for_each(|&(u, (value, _))| keep(u, value));
            for w in samples.windows(2) {
                let ((a, (_, rise)), (b, (_, fall))) = (w[0], w[1]);
                if rise > 0. && fall < 0. {
                    let u = turning(&piece, (a, rise), (b, fall));
                    keep(u, piece(u).0);
                }
            }
        }
        best
    }
}

/// The value and slope at `u` of the polynomial of the basis function on `knots`, its `degree + 2`
/// knots, over their span `span`, by the recurrence from degree zero, where the function of
/// degree zero is one on that span alone.
fn piece(knots: &[f64], span: usize, u: f64) -> (f64, f64) {
    let p = knots.len() - 2;
    let share = |num: f64, den: f64| if den == 0. { 0. } else { num / den };
    let mut n = (0..=p)
        .map(|j| if j == span { 1. } else { 0. })
        .collect::<Vec<_>>();
    let mut slope = 0.;
    for d in 1..=p {
        if d == p {
            slope = d as f64
                * (share(n[0], knots[d] - knots[0]) - share(n[1], knots[d + 1] - knots[1]));
        }
        n = (0..=p - d)
            .map(|j| {
                share(u - knots[j], knots[j + d] - knots[j]) * n[j]
                    + share(knots[j + d + 1] - u, knots[j + d + 1] - knots[j + 1]) * n[j + 1]
            })
            .collect();
    }
    (n[0], slope)
}

/// Where the slope `f` gives is zero between `a` and `b`, at which it rises and falls: by the
/// Illinois form of regula falsi, which halves the weight of an end kept twice running.
fn turning(f: &impl Fn(f64) -> (f64, f64), (a, fa): (f64, f64), (b, fb): (f64, f64)) -> f64 {
    // The point is found to the rounding of the parameter.
    let size = rounding::range_size(a, b);
    let stop = rounding::stop(rounding::of(size), size);
    let (mut a, mut fa, mut b, mut fb) = (a, fa, b, fb);
    let mut kept = 0i8;
    for _ in 0..SOLVE_STEPS {
        let m = (a * fb - b * fa) / (fb - fa);
        if !(m > a && m < b) {
            break;
        }
        let fm = f(m).1;
        if fm == 0. {
            return m;
        }
        if fm > 0. {
            (a, fa) = (m, fm);
            if kept == -1 {
                fb /= 2.;
            }
            kept = -1;
        } else {
            (b, fb) = (m, fm);
            if kept == 1 {
                fa /= 2.;
            }
            kept = 1;
        }
        if b - a <= stop {
            break;
        }
    }
    match fa.abs() < fb.abs() {
        true => a,
        false => b,
    }
}
