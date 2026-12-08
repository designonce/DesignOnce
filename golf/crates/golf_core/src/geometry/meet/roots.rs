/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where a trigonometric polynomial of degree at most two, `c0 + Σ (ck cos kθ + sk sin kθ)`, is
//! zero: at the angles of the roots on the unit circle of the polynomial `z^n f`, `z = e^{iθ}`, of
//! degree at most four, found by the Aberth–Ehrlich iteration.

use core::f64::consts::TAU;
use core::ops::Add;
use core::ops::Div;
use core::ops::Mul;
use core::ops::Sub;

use golf_spaces::real;

/// The share of the largest coefficient below which a coefficient is taken as zero.
const ZERO_SHARE: f64 = 1e-14;
/// The share of the inputs' size below which every coefficient being smaller means the polynomial
/// is zero everywhere.
const NOTHING_SHARE: f64 = 1e-12;
/// The most rounds of the iteration.
const ROUNDS: usize = 200;
/// How far off the unit circle, as a factor, a root's angle is still given: a curve passing just
/// clear of another has its pair of roots just off the circle, and the caller judges how near.
const NEAR_CIRCLE: f64 = 1.5;
/// Newton steps polishing an angle on the polynomial itself.
const POLISH: usize = 8;
/// The longest Newton step, in radians, kept while polishing; a longer one leaves the angle where
/// it was, as at a near miss.
const LONGEST_POLISH: f64 = 0.5;
/// How far round, in radians, from an even spread the iteration's starting points are turned, so
/// that none starts on the real axis, where a polynomial with real roots holds them.
const START_TURN: f64 = 0.4;
/// The relative step below which every root has settled.
const SETTLED: f64 = 1e-15;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Complex {
    re: f64,
    im: f64,
}

impl Complex {
    const ZERO: Complex = Complex { re: 0., im: 0. };
    const ONE: Complex = Complex { re: 1., im: 0. };

    fn polar(r: f64, angle: f64) -> Self {
        let (sin, cos) = real::sin_cos(angle);
        Complex {
            re: r * cos,
            im: r * sin,
        }
    }

    fn abs(self) -> f64 {
        real::hypot(self.re, self.im)
    }

    fn arg(self) -> f64 {
        real::atan2(self.im, self.re)
    }
}

impl Add for Complex {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Complex {
            re: self.re + o.re,
            im: self.im + o.im,
        }
    }
}

impl Sub for Complex {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Complex {
            re: self.re - o.re,
            im: self.im - o.im,
        }
    }
}

impl Mul for Complex {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Complex {
            re: self.re * o.re - self.im * o.im,
            im: self.re * o.im + self.im * o.re,
        }
    }
}

impl Div for Complex {
    type Output = Self;
    fn div(self, o: Self) -> Self {
        let d = o.re * o.re + o.im * o.im;
        Complex {
            re: (self.re * o.re + self.im * o.im) / d,
            im: (self.im * o.re - self.re * o.im) / d,
        }
    }
}

/// A trigonometric polynomial: `c0` and, for `k` from one, the coefficients of `cos kθ` and
/// `sin kθ`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Trig<const N: usize> {
    pub c0: f64,
    pub terms: [(f64, f64); N],
}

impl<const N: usize> Trig<N> {
    /// The value and derivative at `theta`.
    pub fn at(&self, theta: f64) -> (f64, f64) {
        self.terms
            .iter()
            .enumerate()
            .fold((self.c0, 0.), |(value, slope), (k, &(c, s))| {
                let k = (k + 1) as f64;
                let (sin, cos) = real::sin_cos(k * theta);
                (value + c * cos + s * sin, slope + k * (s * cos - c * sin))
            })
    }

    /// Angles in `[0, 2π)` where the polynomial is zero, or nearly: those of its roots on or near
    /// the unit circle, polished by Newton on the polynomial. A near miss, where the polynomial
    /// comes close to zero without reaching it, gives the angle of its least size there. `None`
    /// where every coefficient is all but nothing against `size`, the size of the terms the
    /// coefficients were made from, as where the polynomial is zero everywhere.
    pub fn roots(&self, size: f64) -> Option<Vec<f64>> {
        let n = N;
        // z^n f(z): the coefficient of z^(n + k) is (ck - i sk) / 2, of z^(n - k) its conjugate.
        let mut p = vec![Complex::ZERO; 2 * n + 1];
        p[n] = Complex {
            re: self.c0,
            im: 0.,
        };
        for (k, &(c, s)) in self.terms.iter().enumerate() {
            let k = k + 1;
            p[n + k] = Complex {
                re: c / 2.,
                im: -s / 2.,
            };
            p[n - k] = Complex {
                re: c / 2.,
                im: s / 2.,
            };
        }
        let largest = p.iter().map(|c| c.abs()).fold(0., f64::max);
        if largest <= NOTHING_SHARE * size || largest == 0. {
            return None;
        }
        // The roots at zero and infinity are off the circle: trim both ends.
        let small = |c: &Complex| c.abs() <= ZERO_SHARE * largest;
        while p.last().is_some_and(small) {
            p.pop();
        }
        let first = p.iter().position(|c| !small(c)).unwrap_or(p.len());
        p.drain(..first);
        let degree = p.len().saturating_sub(1);
        if degree == 0 {
            return Some(Vec::new());
        }
        let roots = aberth(&p);
        let mut angles = roots
            .into_iter()
            .filter(|z| {
                let r = z.abs();
                (1. / NEAR_CIRCLE..=NEAR_CIRCLE).contains(&r)
            })
            .map(|z| self.polish(z.arg().rem_euclid(TAU)))
            .collect::<Vec<_>>();
        angles.sort_by(f64::total_cmp);
        Some(angles)
    }

    /// `theta` moved by Newton steps on the polynomial, and, where those do not hold, left at the
    /// nearest point of least size, as a near miss has.
    fn polish(&self, mut theta: f64) -> f64 {
        for _ in 0..POLISH {
            let (f, df) = self.at(theta);
            if df == 0. {
                break;
            }
            let step = f / df;
            if !step.is_finite() || step.abs() > LONGEST_POLISH {
                break;
            }
            theta -= step;
        }
        theta.rem_euclid(TAU)
    }
}

/// The roots of the polynomial with coefficients `p`, lowest first, whose highest coefficient is
/// not zero.
fn aberth(p: &[Complex]) -> Vec<Complex> {
    let degree = p.len() - 1;
    let lead = p[degree];
    let monic = p.iter().map(|&c| c / lead).collect::<Vec<_>>();
    let value = |z: Complex| {
        let (mut v, mut d) = (Complex::ZERO, Complex::ZERO);
        for &c in monic.iter().rev() {
            d = d * z + v;
            v = v * z + c;
        }
        (v, d)
    };
    let mut z = (0..degree)
        .map(|k| Complex::polar(1., TAU * k as f64 / degree as f64 + START_TURN))
        .collect::<Vec<_>>();
    for _ in 0..ROUNDS {
        let mut moved = 0f64;
        for k in 0..degree {
            let (v, d) = value(z[k]);
            if v.abs() == 0. {
                continue;
            }
            let ratio = v / d;
            let mut sum = Complex::ZERO;
            for (j, &other) in z.iter().enumerate() {
                if j != k {
                    sum = sum + Complex::ONE / (z[k] - other);
                }
            }
            let step = ratio / (Complex::ONE - ratio * sum);
            if !(step.re.is_finite() && step.im.is_finite()) {
                continue;
            }
            z[k] = z[k] - step;
            moved = moved.max(step.abs() / (1. + z[k].abs()));
        }
        if moved <= SETTLED {
            break;
        }
    }
    z
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a root may be from its closed form, by rounding.
    const ROUNDING: f64 = 1e-12;
    /// How far from where it comes nearest zero a near miss's angle may be: its two roots are off
    /// the circle by about the square root of the miss.
    const NEAR_MISS: f64 = 1e-4;

    #[test]
    fn a_polynomial_of_degree_two_gives_its_four_roots() {
        // cos 2θ is zero at θ = π/4 + kπ/2.
        let f = Trig {
            c0: 0.,
            terms: [(0., 0.), (1., 0.)],
        };
        let roots = f.roots(1.).expect("not zero everywhere");
        let expected = [1., 3., 5., 7.].map(|k| k * core::f64::consts::FRAC_PI_4);
        assert_eq!(roots.len(), 4);
        for (r, e) in roots.iter().zip(expected) {
            assert!((r - e).abs() <= ROUNDING, "{roots:?}");
        }
    }

    #[test]
    fn a_polynomial_zero_everywhere_has_no_roots_to_give() {
        let f = Trig {
            c0: 1e-20,
            terms: [(0., 1e-20)],
        };
        assert_eq!(f.roots(1.), None);
    }

    #[test]
    fn a_near_miss_gives_the_angle_of_its_least_size() {
        // 1 + 1e-9 + cos θ comes within 1e-9 of zero at θ = π without reaching it.
        let f = Trig {
            c0: 1. + 1e-9,
            terms: [(1., 0.)],
        };
        let roots = f.roots(1.).expect("not zero everywhere");
        assert_eq!(roots.len(), 2, "{roots:?}");
        for r in roots {
            assert!((r - core::f64::consts::PI).abs() <= NEAR_MISS, "{r}");
        }
    }
}
