/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Boxes of two curves' parameters that hold every pair of points where the first curve, turned
//! about an axis, touches the second, and every pair where the second's point is the first's turned
//! half a turn. Each pair of Bézier pieces gives its equations as sums of products of polynomials
//! in one parameter, which [`crate::nurbs::stationary`]'s parts test.

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::nurbs::NurbsCurve;
use crate::nurbs::StationaryBoxes;
use crate::nurbs::bernstein::Bernstein;
use crate::nurbs::bernstein::ProductWeights;
use crate::nurbs::bernstein::binomial;
use crate::nurbs::stationary::Polynomials;
use crate::nurbs::stationary::boxes;
use crate::nurbs::stationary::clip;
use crate::nurbs::stationary::valid_rectangle;

/// The equations [`pivot_boxes`] finds the solutions of, for a point of the first curve and one of
/// the second, seen along the axis from where it meets their plane as the vectors `z1` and `z2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PivotEquations {
    /// Inside, `|z1|² = |z2|²` and `(z1 × z1')(z2 · z2') = (z2 × z2')(z1 · z1')`, for the
    /// derivatives `z'` along each curve: where the angle from `z1` to `z2` about the axis is
    /// stationary over the pairs equally far from it. Along a side, `|z1|² = |z2|²`. For a curve
    /// against itself, both hold wherever the parameters are the same, and inside they are
    /// divided by the difference of the parameters.
    Touch,
    /// Inside, `z1 + z2 = 0`, where the second point is the first turned half a turn about the
    /// axis; along a side, its first coordinate.
    Opposite,
}

/// Rectangles and side intervals of the parameters from `lo` to `hi`, `first`'s along `u` and
/// `second`'s along `v`, that together hold every solution there of `equations` about the line
/// through `pivot` along `axis`. Empty where `lo` is not below `hi` both ways, or the pivot or axis
/// is not finite or the axis is zero.
pub fn pivot_boxes(
    first: &NurbsCurve<Vector3>,
    second: &NurbsCurve<Vector3>,
    (pivot, axis): (Point3, Vector3),
    equations: PivotEquations,
    lo: Point2,
    hi: Point2,
) -> StationaryBoxes {
    let Some(axis) = axis.try_normalize() else {
        return StationaryBoxes::default();
    };
    if !valid_rectangle(lo, hi) || !pivot.is_finite() {
        return StationaryBoxes::default();
    }
    // `x × y` is the axis, so a turn from `x` to `y` is positive about it.
    let x = axis.any_orthonormal_pair().0;
    let frame = (pivot, [x, axis.cross(x)]);
    let same = first == second;
    let mut weights = ProductWeights::default();
    let spans = |curve: &NurbsCurve<Vector3>, weights: &mut ProductWeights| {
        curve
            .bezier_segments()
            .iter()
            .map(|segment| Span::new(&segment.points, segment.domain, frame, weights))
            .collect::<Vec<_>>()
    };
    let (spans1, spans2) = (spans(first, &mut weights), spans(second, &mut weights));
    let mut parts = Vec::new();
    for (i, a) in spans1.iter().enumerate() {
        for (j, b) in spans2.iter().enumerate() {
            let ranges = [a.domain, b.domain];
            let clipped = [0, 1].map(|k| (ranges[k].0.max(lo[k]), ranges[k].1.min(hi[k])));
            if clipped.iter().any(|(from, to)| from >= to) {
                continue;
            }
            let (inside, along) = equations_of(a, b, equations, same && i == j, &mut weights);
            let clip_all =
                |pair: [Tracked; 2]| pair.map(|t| (clip(t.polynomial, ranges, lo, hi), t.error));
            parts.push((
                clipped[0],
                clipped[1],
                Polynomials::from_products(clip_all(inside), clip_all(along)),
            ));
        }
    }
    boxes(lo, hi, parts.into_iter())
}

/// The equations of `equations` over `a` along `u` and `b` along `v`, inside and along the sides
/// `u = 0` and `u = 1`, then `v = 0` and `v = 1`. Inside, they are divided by `u - v` where `a` and
/// `b` are the same piece of one curve (`diagonal`).
fn equations_of(
    a: &Span,
    b: &Span,
    equations: PivotEquations,
    diagonal: bool,
    weights: &mut ProductWeights,
) -> ([Tracked; 2], [Tracked; 2]) {
    match equations {
        PivotEquations::Touch => {
            let level = a
                .radius
                .times(&b.weight.across(), weights)
                .minus(&a.weight.times(&b.radius.across(), weights));
            let inside = match diagonal {
                true => [
                    divided(&a.weight, &a.radius, weights),
                    divided(&a.out, &a.turn, weights),
                ],
                false => [
                    level.clone(),
                    a.turn
                        .times(&b.out.across(), weights)
                        .minus(&a.out.times(&b.turn.across(), weights)),
                ],
            };
            (inside, [level.clone(), level])
        }
        PivotEquations::Opposite => {
            let [x, y] = [0, 1].map(|k| {
                a.point[k]
                    .times(&b.ones.across(), weights)
                    .plus(&a.ones.times(&b.point[k].across(), weights))
            });
            ([x.clone(), y], [x.clone(), x])
        }
    }
}

/// `(a(u) b(v) - b(u) a(v)) / (u - v)`, of two polynomials in `u` of one degree, whose numerator
/// is zero where `u = v`: `b(u) Δa - a(u) Δb` for the divided differences `Δ`.
fn divided(b: &Tracked, a: &Tracked, weights: &mut ProductWeights) -> Tracked {
    b.times(&difference(a), weights)
        .minus(&a.times(&difference(b), weights))
}

/// The divided difference `(f(v) - f(u)) / (v - u)` of the polynomial `f` in `u`, of one degree
/// less each way. With the derivative's coefficients `d` and `n` the degree, it is the sum over `k`
/// of `d(u, .., u, v, .., v) / n`, with `k` of `u` and `n - 1 - k` of `v`, of the derivative's
/// blossom, raised to degree `n - 1` each way.
fn difference(f: &Tracked) -> Tracked {
    let c = &f.polynomial.coefficients;
    let n = c.len() - 1;
    if n == 0 {
        return Tracked {
            polynomial: Bernstein {
                coefficients: vec![0.],
                shape: [1, 1],
            },
            error: 0.,
        };
    }
    let d = (0..n)
        .map(|m| n as f64 * (c[m + 1] - c[m]))
        .collect::<Vec<_>>();
    let m = n - 1;
    let mut coefficients = vec![0.; n * n];
    for k in 0..=m {
        for i in 0..=k {
            for j in 0..=m - k {
                let share = d[i + j] / n as f64;
                for a in i..=i + m - k {
                    let along_u = binomial(k, i) * binomial(m - k, a - i) / binomial(m, a);
                    for b in j..=j + k {
                        let along_v = binomial(m - k, j) * binomial(k, b - j) / binomial(m, b);
                        coefficients[a * n + b] += share * along_u * along_v;
                    }
                }
            }
        }
    }
    // Each coefficient sums, over `k`, a weighted mean of `d / n`, so is at most the largest `d`,
    // whose coefficients have `2 n` times `f`'s error.
    let largest = d.iter().fold(0., |l: f64, x| l.max(x.abs()));
    Tracked {
        polynomial: Bernstein {
            coefficients,
            shape: [n, n],
        },
        error: 2. * n as f64 * f.error + rounding::over(2 * n * n, largest),
    }
}

/// A polynomial and how far each of its coefficients may be from its exact value.
#[derive(Clone, Debug)]
struct Tracked {
    polynomial: Bernstein<f64>,
    error: f64,
}

impl Tracked {
    /// The polynomial 1 of degree `n` in `u`.
    fn one(n: usize) -> Self {
        Self {
            polynomial: Bernstein {
                coefficients: vec![1.; n + 1],
                shape: [n + 1, 1],
            },
            error: 0.,
        }
    }

    fn largest(&self) -> f64 {
        self.polynomial
            .coefficients
            .iter()
            .fold(0., |l: f64, c| l.max(c.abs()))
    }

    /// The product, whose coefficients are weighted means of products of `self`'s and `other`'s.
    fn times(&self, other: &Self, weights: &mut ProductWeights) -> Self {
        let (a, b) = (self.largest(), other.largest());
        Self {
            polynomial: self.polynomial.times(&other.polynomial, weights),
            error: self.error * b
                + other.error * a
                + self.error * other.error
                + rounding::over(2, a * b),
        }
    }

    /// The difference from `other`, of the same shape.
    fn minus(&self, other: &Self) -> Self {
        Self {
            polynomial: self.polynomial.minus(&other.polynomial),
            error: self.error + other.error + rounding::of(self.largest() + other.largest()),
        }
    }

    /// The sum with `other`, of the same shape.
    fn plus(&self, other: &Self) -> Self {
        let negative = Self {
            polynomial: Bernstein {
                coefficients: other.polynomial.coefficients.iter().map(|c| -c).collect(),
                shape: other.polynomial.shape,
            },
            error: other.error,
        };
        self.minus(&negative)
    }

    /// The derivative of a polynomial in `u`: its coefficients are `n` times differences of two.
    fn derivative(&self) -> Self {
        let n = (self.polynomial.shape[0] - 1) as f64;
        Self {
            polynomial: self.polynomial.derivative(0),
            error: 2. * n * self.error + rounding::of(2. * n * self.largest()),
        }
    }

    /// A polynomial in `u` as the same polynomial in `v`.
    fn across(&self) -> Self {
        let [rows, columns] = self.polynomial.shape;
        Self {
            polynomial: Bernstein {
                coefficients: self.polynomial.coefficients.clone(),
                shape: [columns, rows],
            },
            error: self.error,
        }
    }
}

/// The polynomials in one parameter of one Bézier piece of a curve that the equations are made
/// from, its point seen along the axis being `z = H / w` for the polynomials `H` and `w`.
struct Span {
    domain: (f64, f64),
    /// The coordinates of `H`.
    point: [Tracked; 2],
    /// `w`, or 1 where the weights are all the same.
    ones: Tracked,
    /// `|H|²`.
    radius: Tracked,
    /// `w²`, or 1 of the degree of `|H|²` where the weights are all the same.
    weight: Tracked,
    /// `w (H × H')`, or `H × H'`, which is `w³ (z × z')` or `z × z'`.
    turn: Tracked,
    /// `w (H · H') - |H|² w'`, or `H · H'`, which is `w³ (z · z')` or `z · z'`.
    out: Tracked,
}

impl Span {
    /// The piece with homogeneous control points `net` over `domain`, seen from `pivot` along the
    /// axes `x` and `y`.
    fn new(
        net: &[crate::nurbs::Homogeneous<Vector3>],
        domain: (f64, f64),
        (pivot, [x, y]): (Point3, [Vector3; 2]),
        weights: &mut ProductWeights,
    ) -> Self {
        let n = net.len() - 1;
        let first = net.first().map_or(1., |h| h.weight);
        let rational = net.iter().any(|h| h.weight != first);
        // `H = A - pivot w`, or the point less the pivot; each coordinate has the rounding of a
        // dot product of three terms of the sizes of `A` and `pivot w`.
        let relative = |axis: Vector3| {
            let coefficients = net
                .iter()
                .map(|h| match rational {
                    true => (h.weighted - pivot * h.weight).dot(axis),
                    false => (h.point() - pivot).dot(axis),
                })
                .collect::<Vec<_>>();
            let size = net
                .iter()
                .map(|h| match rational {
                    true => h.weighted.length() + pivot.length() * h.weight.abs(),
                    false => h.point().length() + pivot.length(),
                })
                .fold(0., f64::max);
            Tracked {
                polynomial: Bernstein {
                    coefficients,
                    shape: [n + 1, 1],
                },
                error: rounding::over(6, size),
            }
        };
        let [hx, hy] = [x, y].map(relative);
        let (dx, dy) = (hx.derivative(), hy.derivative());
        let radius = hx.times(&hx, weights).plus(&hy.times(&hy, weights));
        let turn = hx.times(&dy, weights).minus(&hy.times(&dx, weights));
        let out = hx.times(&dx, weights).plus(&hy.times(&dy, weights));
        let (ones, weight, turn, out) = match rational {
            true => {
                let w = Tracked {
                    polynomial: Bernstein {
                        coefficients: net.iter().map(|h| h.weight).collect(),
                        shape: [n + 1, 1],
                    },
                    error: 0.,
                };
                let weight = w.times(&w, weights);
                let out = w
                    .times(&out, weights)
                    .minus(&radius.times(&w.derivative(), weights));
                let turn = w.times(&turn, weights);
                (w, weight, turn, out)
            }
            false => (Tracked::one(n), Tracked::one(2 * n), turn, out),
        };
        Self {
            domain,
            point: [hx, hy],
            ones,
            radius,
            weight,
            turn,
            out,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::bernstein::basis;

    /// How far a value of a polynomial built by products may be from the same value worked out
    /// from its factors' values, by rounding.
    const PRODUCT_ROUNDING: f64 = 1e-12;

    /// The value at `(s, t)` of a polynomial over `[0, 1]²`.
    fn value(p: &Bernstein<f64>, s: f64, t: f64) -> f64 {
        let [rows, columns] = p.shape;
        let (bu, bv) = (basis(rows - 1, s), basis(columns - 1, t));
        (0..rows)
            .flat_map(|i| (0..columns).map(move |j| (i, j)))
            .map(|(i, j)| bu[i] * bv[j] * p.coefficients[i * columns + j])
            .sum()
    }

    #[test]
    fn a_divided_difference_times_the_step_is_the_change() {
        // `f(u) = 2 - u + 3u² - u³` in Bernstein form of degree 3.
        let f = Tracked {
            polynomial: Bernstein {
                coefficients: vec![2., 5. / 3., 7. / 3., 3.],
                shape: [4, 1],
            },
            error: 0.,
        };
        let at = |u: f64| value(&f.polynomial, u, 0.);
        assert!((at(0.5) - (2. - 0.5 + 0.75 - 0.125)).abs() <= PRODUCT_ROUNDING);
        let delta = difference(&f);
        assert_eq!(delta.polynomial.shape, [3, 3]);
        for (s, t) in [(0.1, 0.7), (0.9, 0.2), (0.4, 0.4), (0., 1.)] {
            let change = match s == t {
                // The derivative, `-1 + 6u - 3u²`, where the step is zero.
                true => -1. + 6. * s - 3. * s * s,
                false => (at(t) - at(s)) / (t - s),
            };
            let gap = value(&delta.polynomial, s, t) - change;
            assert!(gap.abs() <= PRODUCT_ROUNDING, "{gap} at ({s}, {t})");
        }
    }
}
