/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The length of a curve and the integrals of its points and their products by arc length.

use std::num::NonZeroUsize;
use std::sync::OnceLock;

use golf_spaces::Matrix3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::quadrature::GaussLegendre;
use golf_spaces::real;

use crate::geometry::Curve;
use crate::geometry::SpaceCurveRef;
use crate::geometry::Umm;

/// The integrals along a curve, by arc length, of 1, of each coordinate of its points, and of each
/// product of two coordinates, in the part frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveMoments {
    /// The integral of 1: the curve's length, in millimetres.
    pub length: f64,
    /// The integral of the point.
    pub first: Vector3,
    /// The integrals of `x²`, `y²` and `z²`.
    pub squares: Vector3,
    /// The integrals of `yz`, `zx` and `xy`.
    pub products: Vector3,
    /// Whether every integral is a closed form, or the last two Gauss–Legendre rules of each
    /// smooth piece agreed within its share of the agreement asked for.
    pub converged: bool,
}

impl CurveMoments {
    fn of(length: f64, first: Vector3, second: Matrix3, converged: bool) -> Self {
        Self {
            length,
            first,
            squares: Vector3::new(second.x_axis.x, second.y_axis.y, second.z_axis.z),
            products: Vector3::new(second.y_axis.z, second.z_axis.x, second.x_axis.y),
            converged,
        }
    }
}

/// Gauss–Legendre rules of increasing degree, tried in turn until two agree.
fn rules() -> &'static [GaussLegendre] {
    static RULES: OnceLock<Vec<GaussLegendre>> = OnceLock::new();
    RULES.get_or_init(|| {
        [8, 16, 32, 64, 128, 256, 512, 1024]
            .into_iter()
            .filter_map(NonZeroUsize::new)
            .map(GaussLegendre::new)
            .collect()
    })
}

/// `a bᵀ + b aᵀ`.
fn symmetric(a: Vector3, b: Vector3) -> Matrix3 {
    Matrix3::from_cols(a * b.x + b * a.x, a * b.y + b * a.y, a * b.z + b * a.z)
}

/// `a aᵀ`.
fn square(a: Vector3) -> Matrix3 {
    Matrix3::from_cols(a * a.x, a * a.y, a * a.z)
}

impl SpaceCurveRef<'_> {
    /// The moments over `range`: closed forms for a line or an arc of a circle, and otherwise
    /// integrated between the curve's breaks to `agree` of each integral's size, as the `geometry`
    /// module's CONTRACT.md says.
    pub fn moments(&self, (from, to): (Umm, Umm), agree: f64) -> CurveMoments {
        let breaks = match self.as_free() {
            Some((geometry, isometry)) => match geometry.as_ref() {
                Curve::Line(_) => {
                    let [a, b] = [from, to].map(|u| isometry * geometry.point(u));
                    return line_moments(a, b, to.0 - from.0);
                }
                Curve::Circle(circle) => {
                    let rotation = isometry.rotation();
                    let local = arc_moments(circle.radius(), circle.arc().signum(), (from.0, to.0));
                    let t = isometry.translation();
                    let axes = Matrix3::from_cols(
                        rotation * Vector3::X,
                        rotation * Vector3::Y,
                        rotation * Vector3::Z,
                    );
                    let first = axes * local.first;
                    let second = axes * local.second * axes.transpose()
                        + symmetric(first, t)
                        + square(t) * local.length;
                    return CurveMoments::of(local.length, first + t * local.length, second, true);
                }
                geometry => geometry.derivative_breaks(),
            },
            None => match self {
                Self::OnSurface { pcurve, .. } => pcurve
                    .curve()
                    .derivative_breaks()
                    .into_iter()
                    .map(|(u, k)| (Umm(u.0 + pcurve.origin()), k))
                    .collect(),
                Self::Free(_) => Vec::new(),
            },
        };
        let ends = std::iter::once(from.0)
            .chain(
                breaks
                    .iter()
                    .map(|(u, _)| u.0)
                    .filter(|&u| from.0 < u && u < to.0),
            )
            .chain([to.0])
            .collect::<Vec<_>>();
        let pieces = ends.len() - 1;
        let length = self.length_between((from, to));
        let reach = self.point(from).length() + length;
        let scales = [
            length,
            length * reach,
            length * reach,
            length * reach,
            length * reach * reach,
            length * reach * reach,
            length * reach * reach,
            length * reach * reach,
            length * reach * reach,
            length * reach * reach,
        ];
        let share = agree / pieces as f64;
        let integrand = |u: f64| {
            let (p, speed) = (self.point(Umm(u)), self.tangent(Umm(u)).length());
            [
                speed,
                speed * p.x,
                speed * p.y,
                speed * p.z,
                speed * p.x * p.x,
                speed * p.y * p.y,
                speed * p.z * p.z,
                speed * p.y * p.z,
                speed * p.z * p.x,
                speed * p.x * p.y,
            ]
        };
        let (sums, converged) =
            ends.windows(2)
                .fold(([0.; 10], true), |(mut sums, converged), w| {
                    let (a, b) = (w[0], w[1]);
                    let mut estimates = rules()
                        .iter()
                        .map(|rule| rule.integrate_each(a, b, integrand));
                    let mut last = estimates.next().unwrap_or([0.; 10]);
                    let mut agreed = false;
                    for estimate in estimates {
                        agreed = estimate
                            .iter()
                            .zip(&last)
                            .zip(&scales)
                            .all(|((e, l), s)| (e - l).abs() <= share * s);
                        last = estimate;
                        if agreed {
                            break;
                        }
                    }
                    sums.iter_mut().zip(last).for_each(|(s, v)| *s += v);
                    (sums, converged && agreed)
                });
        CurveMoments {
            length: sums[0],
            first: Vector3::new(sums[1], sums[2], sums[3]),
            squares: Vector3::new(sums[4], sums[5], sums[6]),
            products: Vector3::new(sums[7], sums[8], sums[9]),
            converged,
        }
    }
}

/// The moments of the segment from `a` to `b`, of length `length`: with `d = b - a`, the integral
/// of `p pᵀ` is `length (a aᵀ + (a dᵀ + d aᵀ) / 2 + d dᵀ / 3)`.
fn line_moments(a: Point3, b: Point3, length: f64) -> CurveMoments {
    let d = b - a;
    let second = (square(a) + symmetric(a, d) * 0.5 + square(d) / 3.) * length;
    CurveMoments::of(length, (a + b) * (length / 2.), second, true)
}

/// The moments of a circle's arc in its own frame.
struct Local {
    length: f64,
    first: Vector3,
    second: Matrix3,
}

/// The moments of the arc of radius `r` about the origin in the plane z = 0, from `u = from` to
/// `u = to` of its length, turning at angle `way * u / r`. The differences of sines and cosines
/// are taken as products, which keep their accuracy on a short arc.
fn arc_moments(r: f64, way: f64, (from, to): (f64, f64)) -> Local {
    let length = to - from;
    let (start, end) = (way * from / r, way * to / r);
    let (middle, half) = ((start + end) / 2., (end - start) / 2.);
    let (sin_half, _) = real::sin_cos(half);
    let (sin_middle, cos_middle) = real::sin_cos(middle);
    let (sin_twice_middle, cos_twice_middle) = real::sin_cos(2. * middle);
    let (sin_whole, _) = real::sin_cos(2. * half);
    // ∫ cos θ du and ∫ sin θ du, with du = r dθ / way.
    let x = way * r * r * 2. * cos_middle * sin_half;
    let y = way * r * r * 2. * sin_middle * sin_half;
    // sin 2θ₁ - sin 2θ₀ = 2 cos(θ₀ + θ₁) sin(θ₁ - θ₀), and sin²θ₁ - sin²θ₀ = sin(θ₀ + θ₁) sin(θ₁ - θ₀).
    let wave = way * r * r * r * cos_twice_middle * sin_whole / 2.;
    let xx = r * r * length / 2. + wave;
    let yy = r * r * length / 2. - wave;
    let xy = way * r * r * r * sin_twice_middle * sin_whole / 2.;
    Local {
        length,
        first: Vector3::new(x, y, 0.),
        second: Matrix3::from_cols(
            Vector3::new(xx, xy, 0.),
            Vector3::new(xy, yy, 0.),
            Vector3::ZERO,
        ),
    }
}
