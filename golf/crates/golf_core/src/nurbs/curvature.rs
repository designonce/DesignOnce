/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Proven bounds on a NURBS surface's principal curvatures over a box of its parameters.
//!
//! On a rational patch `S = A / w`, with `A` translated so that it is small, the polynomials
//! `B_u = A_u w - A w_u = w² S_u`, `B_v`, `Ñ = w A_u × A_v + w_v A × A_u + w_u A_v × A = w³ S_u × S_v`
//! and `L̃ = Ñ·(w A_uu - w_uu A)`, `M̃ = Ñ·(w A_uv - w_uv A)`, `Ñ̃ = Ñ·(w A_vv - w_vv A)` give the
//! shape operator `W = I⁻¹ II` as `Q̃ / |Ñ|³`, where `Q̃ = adj(Ĩ) ĨĨ` is made from them and the
//! weights cancel. `κ₁² + κ₂² = tr(W²)`, so the largest coefficients of `Q̃` and the least of
//! `|Ñ|²` bound the principal curvatures, however skew the parameters are.

use golf_spaces::Point2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::nurbs::BezierPatch;
use crate::nurbs::SplineSurface;
use crate::nurbs::bernstein::Bernstein;
use crate::nurbs::bernstein::ProductWeights;
use crate::nurbs::stationary::clipped;
use crate::nurbs::stationary::valid_rectangle;

impl SplineSurface {
    /// A proven bound on the absolute values of the principal curvatures over the parameters from
    /// `lo` to `hi`; `None` where `lo` is not below `hi` both ways, the box is outside the domain,
    /// or `S_u × S_v` is not proven away from zero over it.
    pub fn curvature_bound(&self, lo: Point2, hi: Point2) -> Option<f64> {
        if !valid_rectangle(lo, hi) {
            return None;
        }
        let mut weights = ProductWeights::default();
        let mut most: Option<f64> = None;
        for patch in self.bezier_patches() {
            let Some(part) = clipped(patch, lo, hi) else {
                continue;
            };
            let bound = patch_curvature(&part, &mut weights)?;
            most = Some(most.map_or(bound, |m| m.max(bound)));
        }
        most
    }
}

/// A polynomial and a bound on the error of each of its coefficients (of its length, for vector
/// coefficients).
pub(in crate::nurbs) struct Tracked<T> {
    pub(in crate::nurbs) polynomial: Bernstein<T>,
    pub(in crate::nurbs) error: f64,
}

pub(in crate::nurbs) type Scalar = Tracked<f64>;
pub(in crate::nurbs) type Vector = Tracked<Vector3>;

/// A coefficient's size.
pub(in crate::nurbs) trait Magnitude {
    fn magnitude(&self) -> f64;
}

impl Magnitude for f64 {
    fn magnitude(&self) -> f64 {
        self.abs()
    }
}

impl Magnitude for Vector3 {
    fn magnitude(&self) -> f64 {
        self.length()
    }
}

impl<T> Tracked<T>
where
    T: Copy
        + Default
        + Magnitude
        + std::ops::Add<Output = T>
        + std::ops::Sub<Output = T>
        + std::ops::Mul<f64, Output = T>,
{
    /// The largest coefficient's size.
    pub(in crate::nurbs) fn most(&self) -> f64 {
        self.polynomial
            .coefficients
            .iter()
            .fold(0., |m: f64, c| m.max(c.magnitude()))
    }

    /// A coefficient of the derivative is `n` times the difference of two.
    pub(in crate::nurbs) fn derivative(&self, axis: usize) -> Self {
        let n = self.polynomial.shape[axis].saturating_sub(1) as f64;
        Self {
            polynomial: self.polynomial.derivative(axis),
            error: n * (2. * self.error + rounding::of(2. * self.most())),
        }
    }

    /// A coefficient of a product is a weighted mean of products of coefficients.
    pub(in crate::nurbs) fn times(&self, other: &Scalar, weights: &mut ProductWeights) -> Self {
        let (a, b) = (self.most(), other.most());
        Self {
            polynomial: self.polynomial.times(&other.polynomial, weights),
            error: a * other.error
                + b * self.error
                + self.error * other.error
                + rounding::of(a * b),
        }
    }

    /// `self + sign · other`, each raised to the larger degree each way.
    pub(in crate::nurbs) fn combined(
        &self,
        other: &Self,
        sign: f64,
        weights: &mut ProductWeights,
    ) -> Self {
        let shape =
            [0, 1].map(|axis| self.polynomial.shape[axis].max(other.polynomial.shape[axis]));
        let [a, b] = [&self.polynomial, &other.polynomial].map(|p| raised(p, shape, weights));
        Self {
            polynomial: Bernstein {
                coefficients: a
                    .coefficients
                    .iter()
                    .zip(&b.coefficients)
                    .map(|(&x, &y)| x + y * sign)
                    .collect(),
                shape,
            },
            error: self.error
                + sign.abs() * other.error
                + rounding::of(2. * (self.most() + sign.abs() * other.most())),
        }
    }
}

/// `p` in the Bernstein form of `shape`, at least its own each way: its product with one.
fn raised<T>(p: &Bernstein<T>, shape: [usize; 2], weights: &mut ProductWeights) -> Bernstein<T>
where
    T: Copy
        + Default
        + std::ops::Add<Output = T>
        + std::ops::Sub<Output = T>
        + std::ops::Mul<f64, Output = T>,
{
    if p.shape == shape {
        return p.clone();
    }
    let rise = [0, 1].map(|axis| shape[axis] + 1 - p.shape[axis]);
    p.times(
        &Bernstein {
            coefficients: vec![1.; rise[0] * rise[1]],
            shape: rise,
        },
        weights,
    )
}

impl Vector {
    /// Each coordinate of a cross product is a difference of two products of coordinates.
    pub(in crate::nurbs) fn cross(&self, other: &Self, weights: &mut ProductWeights) -> Self {
        let (a, b) = (self.most(), other.most());
        Self {
            polynomial: crate::nurbs::stationary::cross(
                &self.polynomial,
                &other.polynomial,
                weights,
            ),
            error: 2. * (a * other.error + b * self.error + self.error * other.error)
                + rounding::of(4. * a * b),
        }
    }

    pub(in crate::nurbs) fn dot(&self, other: &Self, weights: &mut ProductWeights) -> Scalar {
        let (a, b) = (self.most(), other.most());
        Scalar {
            polynomial: crate::nurbs::stationary::dot(&self.polynomial, &other.polynomial, weights),
            error: a * other.error
                + b * self.error
                + self.error * other.error
                + rounding::of(3. * a * b),
        }
    }
}

impl Scalar {
    /// The least and largest values over the patch, each moved out by the coefficients' error.
    pub(in crate::nurbs) fn range(&self) -> (f64, f64) {
        let coefficients = &self.polynomial.coefficients;
        (
            coefficients.iter().copied().fold(f64::INFINITY, f64::min) - self.error,
            coefficients
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max)
                + self.error,
        )
    }
}

/// The bound of [`SplineSurface::curvature_bound`] over one Bézier patch.
fn patch_curvature(patch: &BezierPatch, weights: &mut ProductWeights) -> Option<f64> {
    let shape = [patch.degrees[0] + 1, patch.degrees[1] + 1];
    let first = patch.net.first()?.weight;
    let rational = patch.net.iter().any(|h| h.weight != first);
    let anchor = patch.net[patch.net.len() / 2].point();
    let most_weight = patch.net.iter().map(|h| h.weight).fold(0., f64::max);
    if most_weight.is_nan() || most_weight <= 0. {
        return None;
    }
    let frame = rounding::size_of(patch.net.iter().map(|h| h.point()));
    // Moved to the anchor, the points' coordinates are within the rounding of the frame.
    let translated = |h: &crate::nurbs::Homogeneous<Vector3>| match rational {
        true => (h.weighted - anchor * h.weight) / most_weight,
        false => h.point() - anchor,
    };
    // Each coordinate within the rounding of the frame, so the length within twice that.
    let a = Vector {
        polynomial: Bernstein {
            coefficients: patch.net.iter().map(translated).collect(),
            shape,
        },
        error: 2. * rounding::of(frame),
    };
    let (au, av) = (a.derivative(0), a.derivative(1));
    let (normal, [uu, uv, vv], [bu, bv]) = match rational {
        false => (
            au.cross(&av, weights),
            [au.derivative(0), au.derivative(1), av.derivative(1)],
            [au, av],
        ),
        true => {
            let w = Scalar {
                polynomial: Bernstein {
                    coefficients: patch.net.iter().map(|h| h.weight / most_weight).collect(),
                    shape,
                },
                error: rounding::of(1.),
            };
            let (wu, wv) = (w.derivative(0), w.derivative(1));
            let normal = au
                .cross(&av, weights)
                .times(&w, weights)
                .combined(&a.cross(&au, weights).times(&wv, weights), 1., weights)
                .combined(&av.cross(&a, weights).times(&wu, weights), 1., weights);
            let mut second = |d: Vector, wd: Scalar| {
                d.times(&w, weights)
                    .combined(&a.times(&wd, weights), -1., weights)
            };
            let seconds = [
                second(au.derivative(0), wu.derivative(0)),
                second(au.derivative(1), wu.derivative(1)),
                second(av.derivative(1), wv.derivative(1)),
            ];
            let mut tangent = |d: &Vector, wd: &Scalar| {
                d.times(&w, weights)
                    .combined(&a.times(wd, weights), -1., weights)
            };
            let tangents = [tangent(&au, &wu), tangent(&av, &wv)];
            (normal, seconds, tangents)
        }
    };
    let (least_square, _) = normal.dot(&normal, weights).range();
    if least_square.is_nan() || least_square <= 0. {
        return None;
    }
    let [l, m, n] = [uu, uv, vv].map(|second| normal.dot(&second, weights));
    let e = bu.dot(&bu, weights);
    let f = bu.dot(&bv, weights);
    let g = bv.dot(&bv, weights);
    // `Q̃ = [[G, -F], [-F, E]] [[L, M], [M, N]]`.
    let mut entry = |x: &Scalar, y: &Scalar, z: &Scalar, t: &Scalar| {
        x.times(y, weights)
            .combined(&z.times(t, weights), -1., weights)
            .range()
    };
    let largest = |(least, most): (f64, f64)| least.abs().max(most.abs());
    let q11 = largest(entry(&g, &l, &f, &m));
    let q12 = largest(entry(&g, &m, &f, &n));
    let q21 = largest(entry(&e, &m, &f, &l));
    let q22 = largest(entry(&e, &n, &f, &m));
    let trace = q11 * q11 + 2. * q12 * q21 + q22 * q22;
    let bound = trace.sqrt() / (least_square * least_square.sqrt());
    // The square roots and products above round by a few units of the last place each.
    let bound = bound + rounding::of(bound);
    bound.is_finite().then_some(bound)
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point3;

    use super::*;
    use crate::nurbs::KnotVector;

    /// The biquadratic Bézier patch over `[0, 1]²` of `(x, y, x y)`, `x` and `y` affine in the
    /// parameters, from the blossom of `x y`.
    fn patch(x: impl Fn(f64, f64) -> f64, y: impl Fn(f64, f64) -> f64) -> SplineSurface {
        let knots = KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("Bézier knots");
        let args = [(0., 0.), (0., 1.), (1., 1.)];
        let net = (0..3)
            .flat_map(|i| (0..3).map(move |j| (args[i], args[j])))
            .map(|((s1, s2), (t1, t2))| {
                let xy = [
                    (s1, t1, s2, t2),
                    (s1, t2, s2, t1),
                    (s2, t1, s1, t2),
                    (s2, t2, s1, t1),
                ]
                .iter()
                .map(|&(a, b, c, d)| x(a, b) * y(c, d))
                .sum::<f64>()
                    / 4.;
                let half = |f: &dyn Fn(f64, f64) -> f64| (f(s1, t1) + f(s2, t2)) / 2.;
                Point3::new(half(&x), half(&y), xy)
            })
            .collect();
        SplineSurface::new(knots.clone(), knots, net, None).expect("a valid patch")
    }

    /// `x` and `y` of a parametrisation whose sides are nearly parallel: `|S_u × S_v|` is about
    /// a two-hundredth of `|S_u| |S_v|`.
    fn skew() -> (impl Fn(f64, f64) -> f64, impl Fn(f64, f64) -> f64) {
        (
            |s: f64, t: f64| (2. * s - 1.) + 10. * (2. * t - 1.),
            |s: f64, t: f64| (2. * s - 1.) + 10.1 * (2. * t - 1.),
        )
    }

    #[test]
    fn a_skewly_parametrised_plane_has_no_curvature() {
        let (x, y) = skew();
        let plane = SplineSurface::new(
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("Bézier knots"),
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("Bézier knots"),
            [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
                .map(|(s, t)| Point3::new(x(s, t), y(s, t), 3.))
                .to_vec(),
            None,
        )
        .expect("a valid patch");
        let bound = plane
            .curvature_bound(Point2::new(0., 0.), Point2::new(1., 1.))
            .expect("the plane's normal has a direction");
        // Only rounding is left: the points' rounding over the frame's size, made larger by the
        // skew `|S_u| |S_v| / |S_u × S_v|` once for each factor of `|Ñ|` the bound divides by.
        let (frame, [su, sv]) = (
            20.1,
            [Vector3::new(2., 2., 0.), Vector3::new(20., 20.2, 0.)],
        );
        let skew = su.length() * sv.length() / su.cross(sv).length();
        assert!(bound <= rounding::of(skew.powi(3)) / frame, "{bound}");
    }

    /// How many times the largest principal curvature the bound may be over a small box: `√2`
    /// from bounding both curvatures together, and room for the Bernstein form's spread.
    const SMALL_BOX_ROOM: f64 = 2.;

    #[test]
    fn a_skewly_parametrised_saddle_is_bounded_by_its_curvature_at_the_middle() {
        let (x, y) = skew();
        let saddle = patch(&x, &y);
        let middle = saddle.point(Point2::new(0.5, 0.5));
        assert!(middle.length() <= rounding::of(1.), "{middle}");
        // `z = x y` has principal curvatures ±1 at the origin, and less away from it.
        let half = 0.005;
        let bound = saddle
            .curvature_bound(
                Point2::new(0.5 - half, 0.5 - half),
                Point2::new(0.5 + half, 0.5 + half),
            )
            .expect("the saddle's normal has a direction");
        assert!((1. ..=SMALL_BOX_ROOM).contains(&bound), "{bound}");
    }
}
