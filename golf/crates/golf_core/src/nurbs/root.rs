/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where a function is zero between two parameters at which it has opposite signs.

use golf_spaces::rounding;

/// Steps of regula falsi along one bracket.
const SOLVE_STEPS: usize = 100;

/// Where `f` is zero between `a` and `b`, at which it has opposite signs, to the rounding of the
/// parameter: by the Illinois form of regula falsi, which halves the weight of an end kept twice
/// running.
pub(crate) fn bracketed_root(
    f: &impl Fn(f64) -> f64,
    (a, fa): (f64, f64),
    (b, fb): (f64, f64),
) -> f64 {
    let stop = settled(a, b);
    let (mut a, mut fa, mut b, mut fb) = (a, fa, b, fb);
    let mut kept = 0i8;
    for _ in 0..SOLVE_STEPS {
        let m = (a * fb - b * fa) / (fb - fa);
        if !(m > a && m < b) {
            break;
        }
        let fm = f(m);
        if fm == 0. {
            return m;
        }
        if (fm < 0.) == (fa < 0.) {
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

/// The width of an interval from `a` to `b` at which a search along it stops: a point is found to
/// the rounding of the parameter.
pub(crate) fn settled(a: f64, b: f64) -> f64 {
    let size = rounding::range_size(a, b);
    rounding::stop(rounding::of(size), size)
}
