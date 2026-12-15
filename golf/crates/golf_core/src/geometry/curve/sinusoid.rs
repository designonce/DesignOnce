/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

use golf_spaces::Coords;
use golf_spaces::Pose;
use golf_spaces::Vector3;
use golf_spaces::real;
use nalgebra::DMatrix;

use super::Circle;
use super::Curve;
use super::Ellipse;
use super::Line;
use super::wrap;
use crate::geometry::GeometryError;
use crate::geometry::Umm;

/// The most Newton steps a projection takes.
const MAX_STEPS: usize = 32;
/// A least-squares fit drops singular values smaller than this fraction of the largest.
const RELATIVE_CUT: f64 = 1e-12;

/// The curve `d·u + a·cos(ωu) + b·sin(ωu)` about the origin, for `u` from zero to its span.
///
/// A straight curve has `a` and `b` zero, and an ellipse has `d` zero. A helix, and a plane
/// section of a cylinder in the cylinder's parameters, use every term.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sinusoid<V: Coords> {
    d: V,
    a: V,
    b: V,
    /// Radians per unit of `u`. Zero only where `a` and `b` are.
    omega: f64,
    span: f64,
}

impl Sinusoid<Vector3> {
    /// A helix about z of `radius`, rising `pitch` each turn, over `turns` turns, starting at
    /// `(radius, 0, 0)` and turning anticlockwise about z where `turns` is positive. `u` is the
    /// length along it.
    pub fn helix(radius: f64, pitch: f64, turns: f64) -> Result<Self, GeometryError> {
        crate::geometry::error::positive_radius(radius)?;
        if !pitch.is_finite() {
            return Err(GeometryError::Coefficient);
        }
        if !(turns.is_finite() && turns != 0.) {
            return Err(GeometryError::Arc(turns));
        }
        let rise = pitch / TAU;
        let per_radian = real::hypot(radius, rise);
        Self::new(
            Vector3::new(0., 0., rise / per_radian),
            Vector3::new(radius, 0., 0.),
            Vector3::new(0., radius * turns.signum(), 0.),
            1. / per_radian,
            turns.abs() * TAU * per_radian,
        )
    }
}

impl<V: Coords> Sinusoid<V> {
    /// The curve `d·u + a·cos(ωu) + b·sin(ωu)` with `omega` as `ω`, in radians per unit of `u`, for
    /// `u` from zero to `span`.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::Length`]: `span` is not positive and finite.
    /// - [`GeometryError::Coefficient`]: a vector is not finite.
    /// - [`GeometryError::Frequency`]: `omega` is not finite, is negative, or is zero while `a` or
    ///   `b` is not.
    /// - [`GeometryError::ZeroAxis`]: every vector is zero.
    pub fn new(d: V, a: V, b: V, omega: f64, span: f64) -> Result<Self, GeometryError> {
        if !(span.is_finite() && span > 0.) {
            return Err(GeometryError::Length(span));
        }
        let finite = |v: &V| v.is_finite();
        if !(finite(&d) && finite(&a) && finite(&b)) {
            return Err(GeometryError::Coefficient);
        }
        let waves = !is_zero(&a) || !is_zero(&b);
        if !(omega.is_finite() && (omega > 0. || (omega == 0. && !waves))) {
            return Err(GeometryError::Frequency(omega));
        }
        if !waves && is_zero(&d) {
            return Err(GeometryError::ZeroAxis);
        }
        Ok(Self {
            d,
            a,
            b,
            omega,
            span,
        })
    }

    /// [`Self::fit`], and where it is within `tolerance` of every point as one, a [`Line`], a
    /// [`Circle`] or an [`Ellipse`] with `u` unchanged.
    pub fn fit_and_standardised(
        omega: f64,
        points: &[(f64, V)],
        tolerance: f64,
    ) -> Result<(Curve<V>, V::Isometry), GeometryError> {
        let (sinusoid, isometry) = Self::fit(omega, points, tolerance)?;
        Ok(sinusoid
            .simplified(&golf_spaces::Rigid::new(isometry)?, points, tolerance)
            .unwrap_or((Curve::Sinusoid(sinusoid), isometry)))
    }

    /// The [`Line`], [`Circle`] or [`Ellipse`] that this sinusoid, placed by `isometry`, is to
    /// within `tolerance` of every point of `points` at the same `u`, where there is one.
    pub fn simplified(
        &self,
        isometry: &golf_spaces::Rigid<V::Isometry>,
        points: &[(f64, V)],
        tolerance: f64,
    ) -> Option<(Curve<V>, V::Isometry)> {
        let centre = isometry.translation();
        let wave = Self {
            d: isometry.transform_vector(self.d),
            a: isometry.transform_vector(self.a),
            b: isometry.transform_vector(self.b),
            ..*self
        };
        let near = |(curve, placed): &(Curve<V>, V::Isometry)| {
            points
                .iter()
                .all(|(u, p)| (*placed * curve.point(Umm(*u)) - *p).length() <= tolerance)
        };
        [wave.line(&centre)]
            .into_iter()
            .chain(wave.conics(&centre, tolerance))
            .flatten()
            .find(near)
    }

    /// The sinusoid nearest `points` in least squares, each a `u` and a point, and the
    /// translation that places it. A zero `omega` fits a straight curve. Where `d` moves the curve
    /// by no more than `tolerance` over its span, it is taken as zero, which closes the curve.
    ///
    /// The `u` of `points` start at zero and increase.
    pub fn fit(
        omega: f64,
        points: &[(f64, V)],
        tolerance: f64,
    ) -> Result<(Self, V::Isometry), GeometryError> {
        let (Some(&(start, first)), Some(&(span, _))) = (points.first(), points.last()) else {
            return Err(GeometryError::NoPoints);
        };
        if start != 0. {
            return Err(GeometryError::Start(start));
        }
        // Checked before the decomposition, which does not stop on NaN.
        if !(span.is_finite() && span > 0.) {
            return Err(GeometryError::Length(span));
        }
        if !(omega.is_finite() && omega >= 0.) {
            return Err(GeometryError::Frequency(omega));
        }
        let terms = match omega {
            0. => 2,
            _ => 4,
        };
        // In terms of `u / span`, and from the first point, so the columns and the answer are
        // of a size.
        let design = DMatrix::from_fn(points.len(), terms, |i, j| {
            let u = points[i].0;
            [1., u / span, real::cos(omega * u), real::sin(omega * u)][j]
        });
        let targets = DMatrix::from_fn(points.len(), V::DIM, |i, j| points[i].1[j] - first[j]);
        // Over a short arc the wave terms are nearly a line, and the design nearly singular. A cut
        // relative to the largest singular value keeps rounding from being magnified into large
        // terms that cancel.
        let svd = design
            .try_svd(
                true,
                true,
                crate::geometry::SVD_EPSILON,
                crate::geometry::MAX_SVD_STEPS,
            )
            .ok_or(GeometryError::Coefficient)?;
        let cut = RELATIVE_CUT * svd.singular_values.max();
        let solved = svd
            .solve(&targets, cut)
            .map_err(|_| GeometryError::Coefficient)?;
        let row = |k: usize| V::from_fn(|j| solved[(k, j)]);
        let centre = first + row(0);
        let (a, b) = match terms {
            4 => (row(2), row(3)),
            _ => (V::ZERO, V::ZERO),
        };
        let d = match row(1).length() <= tolerance && terms == 4 {
            true => V::ZERO,
            false => row(1) / span,
        };
        Ok((
            Self::new(d, a, b, omega, span)?,
            V::Isometry::from_translation(centre),
        ))
    }

    /// The line along `d` from `centre`, which is this curve where it is straight at one unit of
    /// length per unit of `u`.
    fn line(&self, centre: &V) -> Option<(Curve<V>, V::Isometry)> {
        let (line, isometry) = Line::along(centre, &self.d, self.span).ok()?;
        Some((Curve::Line(line), isometry))
    }

    /// The circle and the ellipse about `centre` traced by `a` and `b`, each at the rate its size
    /// fixes. This curve is one of them where `d` is zero and that rate is `ω`. Neither, where `a`
    /// and `b` keep the wave within `tolerance` of `centre`.
    fn conics(&self, centre: &V, tolerance: f64) -> [Option<(Curve<V>, V::Isometry)>; 2] {
        if self.omega == 0. {
            return [None, None];
        }
        // With `[a b] = U Σ Vᵀ`, `a cos τ + b sin τ` is `σ₀ cos(τ - φ) u₀ + σ₁ sin(τ - φ) u₁`,
        // where `V` turns by `φ` and the columns are signed so that it does not reflect.
        let columns = [self.a, self.b];
        let Some(svd) = DMatrix::from_fn(V::DIM, 2, |j, k| columns[k][j]).try_svd(
            true,
            true,
            crate::geometry::SVD_EPSILON,
            crate::geometry::MAX_SVD_STEPS,
        ) else {
            return [None, None];
        };
        let (Some(u), Some(v_t)) = (svd.u, svd.v_t) else {
            return [None, None];
        };
        let flip = match v_t.determinant() < 0. {
            true => -1.,
            false => 1.,
        };
        let axis = |k: usize, sign: f64| V::from_fn(|j| u[(j, k)] * sign);
        let (first, second) = (axis(0, 1.), axis(1, flip));
        let phi = real::atan2(v_t[(0, 1)], v_t[(0, 0)]);
        let (radii, start) = ((svd.singular_values[0], svd.singular_values[1]), -phi);
        // Such a wave is a point: a circle that small over the same span would turn many times.
        if radii.0.max(radii.1) <= tolerance {
            return [None, None];
        }
        let radius = (radii.0 + radii.1) / 2.;
        let (sin, cos) = real::sin_cos(start);
        let on = *centre + (first * cos + second * sin) * radius;
        [
            Circle::from_centre(centre, &on, &(second * cos - first * sin), self.span)
                .ok()
                .map(|(circle, isometry)| (Curve::Circle(circle), isometry)),
            Ellipse::from_centre(centre, &first, &second, radii, start, self.span)
                .ok()
                .map(|(ellipse, isometry)| (Curve::Ellipse(ellipse), isometry)),
        ]
    }

    /// The curve `u ↦ self(start + rate·u)` for `u` from zero to `span`, and the vector it is
    /// moved by: this curve's point at `start + rate·u` is that vector plus the new curve's point
    /// at `u`. A negative `rate` runs back along this curve.
    ///
    /// # Errors
    ///
    /// [`GeometryError::Coefficient`] where `start` or `rate` is not finite or `rate` is zero;
    /// otherwise as [`Self::new`].
    pub fn along(&self, start: f64, rate: f64, span: f64) -> Result<(Self, V), GeometryError> {
        if !(start.is_finite() && rate.is_finite() && rate != 0.) {
            return Err(GeometryError::Coefficient);
        }
        let (sin, cos) = real::sin_cos(self.omega * start);
        Ok((
            Self::new(
                self.d * rate,
                self.a * cos + self.b * sin,
                (self.b * cos - self.a * sin) * rate.signum(),
                self.omega * rate.abs(),
                span,
            )?,
            self.d * start,
        ))
    }

    /// The vector `d`: the steady change of the point per unit of `u`.
    pub fn d(&self) -> V {
        self.d
    }

    /// The curve scaled by `by` about its origin, at the same `u`.
    pub(in crate::geometry) fn scaled(&self, by: f64) -> Result<Self, GeometryError> {
        Self::new(self.d * by, self.a * by, self.b * by, self.omega, self.span)
    }

    /// The vector `a` that multiplies `cos(ωu)`: the point at `u = 0`.
    pub fn a(&self) -> V {
        self.a
    }

    /// The vector `b` that multiplies `sin(ωu)`.
    pub fn b(&self) -> V {
        self.b
    }

    /// `ω`, in radians per unit of `u`; zero where `a` and `b` are zero.
    pub fn omega(&self) -> f64 {
        self.omega
    }

    /// The span of `u`: the curve runs from zero to it.
    pub fn span(&self) -> f64 {
        self.span
    }

    /// The period, where `d` is zero and `a` and `b` are across each other, so the curve is a
    /// closed loop.
    pub fn period(&self) -> Option<f64> {
        let across = self.a.length_squared() * self.b.length_squared() - self.a.dot(self.b).powi(2);
        (is_zero(&self.d) && self.omega > 0. && across > 0.).then(|| TAU / self.omega)
    }

    /// The point at `u`.
    pub fn point(&self, u: Umm) -> V {
        let (sin, cos) = real::sin_cos(self.omega * u.0);
        self.d * u.0 + self.a * cos + self.b * sin
    }

    /// The derivative of the point by `u`, at `u`.
    pub fn tangent(&self, u: Umm) -> V {
        let (sin, cos) = real::sin_cos(self.omega * u.0);
        self.d + (self.b * cos - self.a * sin) * self.omega
    }

    /// The point at `u` as a vector, and its next `COUNT - 1` derivatives by `u`.
    pub fn derivatives<const COUNT: usize>(&self, u: Umm) -> [V; COUNT] {
        let (sin, cos) = real::sin_cos(self.omega * u.0);
        let (mut a, mut b) = (self.a, self.b);
        std::array::from_fn(|order| {
            let wave = a * cos + b * sin;
            (a, b) = (b * self.omega, -a * self.omega);
            match order {
                0 => self.d * u.0 + wave,
                1 => self.d + wave,
                _ => wave,
            }
        })
    }

    /// A bound on the length of the second derivative: `ω²` times the sum of the lengths of `a`
    /// and `b`.
    pub fn second_most_by_sum(&self) -> f64 {
        self.omega * self.omega * (self.a.length() + self.b.length())
    }

    /// The most the length of the second derivative can be: `ω²` times the longest
    /// `a cos θ + b sin θ` can be, the root of the larger eigenvalue of the products of `a` and
    /// `b`.
    pub fn second_most(&self) -> f64 {
        let (aa, ab, bb) = (self.a.dot(self.a), self.a.dot(self.b), self.b.dot(self.b));
        let largest = (aa + bb) / 2. + real::hypot((aa - bb) / 2., ab);
        self.omega * self.omega * largest.sqrt()
    }

    /// The speed where it is the same all along, as for a circle or a circular helix.
    pub fn constant_speed(&self) -> Option<f64> {
        (self.a.dot(self.b) == 0.
            && self.d.dot(self.a) == 0.
            && self.d.dot(self.b) == 0.
            && self.a.length_squared() == self.b.length_squared())
        .then(|| real::hypot(self.d.length(), self.omega * self.a.length()))
    }
}

impl Sinusoid<golf_spaces::Vector2> {
    /// Parameters in `[s_lo, s_hi]` where the placed sinusoid attains coordinate extrema along the
    /// selected `axes`, always including `s_lo` and `s_hi`.
    pub(in crate::geometry) fn coordinate_extrema(
        &self,
        iso: &golf_spaces::Isometry2,
        s_lo: f64,
        s_hi: f64,
        axes: [bool; 2],
    ) -> Vec<f64> {
        let (omega, b) = if self.omega < 0. {
            (-self.omega, -self.b)
        } else {
            (self.omega, self.b)
        };
        let d_w = iso.transform_vector(self.d);
        let a_w = iso.transform_vector(self.a);
        let b_w = iso.transform_vector(b);
        let mut candidates = Vec::with_capacity(10);
        candidates.push(s_lo);
        candidates.push(s_hi);
        if omega > 0. {
            for axis in 0..2 {
                if !axes[axis] {
                    continue;
                }
                let r = real::hypot(a_w[axis], b_w[axis]);
                let d_i = d_w[axis];
                if r <= 0. || d_i.abs() > omega * r {
                    continue;
                }
                let phi = real::atan2(b_w[axis], a_w[axis]);
                let alpha = real::asin((d_i / (omega * r)).clamp(-1., 1.));
                for base in [phi + alpha, phi + core::f64::consts::PI - alpha] {
                    let k_first = ((omega * s_lo - base) / TAU).floor() + 1.;
                    let k_last = ((omega * s_hi - base) / TAU).ceil() - 1.;
                    if k_first.is_finite() && k_last.is_finite() && k_first <= k_last {
                        for k in [k_first, k_last] {
                            let s = (base + k * TAU) / omega;
                            if s_lo < s && s < s_hi {
                                candidates.push(s);
                            }
                        }
                    }
                }
            }
        }
        candidates
    }
}

impl<V: Coords> Sinusoid<V> {
    /// A parameter where the curve is nearer `p` than anywhere close to it, by Newton iteration
    /// from `u`. It is not always the nearest.
    pub(super) fn nearby(&self, p: &V, mut u: Umm) -> Umm {
        for _ in 0..MAX_STEPS {
            let [point, t, second] = self.derivatives::<3>(u);
            let step = newton_step(point - *p, t, second);
            if !step.is_finite() {
                break;
            }
            u = u - step;
            if step.abs() <= 1e-15 * (1. + u.0.abs()) {
                break;
            }
        }
        u
    }

    /// The range of `u` holding the nearest point to `p`: a whole period of a closed curve, the
    /// span of a curve with no `d`, and otherwise the turns within reach of where `p` is along `d`,
    /// which the waves move by at most the size of their part along `d`.
    pub(super) fn search_range(&self, p: &V) -> (f64, f64) {
        match (self.period(), is_zero(&self.d)) {
            (Some(period), _) => (0., period),
            (None, true) => (0., self.span),
            (None, false) => {
                let along = p.dot(self.d) / self.d.length_squared();
                let reach = real::hypot(self.a.dot(self.d), self.b.dot(self.d))
                    / self.d.length_squared()
                    + match self.omega {
                        0. => 0.,
                        omega => TAU / omega,
                    };
                (along - reach, along + reach)
            }
        }
    }

    /// A parameter where the curve is nearest `p`: by Newton iteration from `seed`, a point of
    /// [`Self::search_range`], and from the hint, keeping the hinted one unless the other is
    /// nearer. On a closed curve it is in `[0, period)` without a hint.
    pub(super) fn project(&self, p: &V, hint: Option<Umm>, seed: Umm) -> Umm {
        let distance = |u: Umm| (self.point(u) - *p).length();
        let newton = |u: Umm| self.nearby(p, u);
        let unhinted = newton(seed);
        let u = match hint.map(newton) {
            Some(hinted) if distance(hinted) <= distance(unhinted) => hinted,
            _ => unhinted,
        };
        match (self.period(), hint) {
            (Some(period), None) => Umm(wrap(u.0, period)),
            _ => u,
        }
    }
}

/// The Newton step towards the nearest point from `r`, the curve's point less the query, and the
/// curve's first and second derivatives there. Where the curvature term is not positive the full
/// step heads for a farthest point, so the step without it is taken instead.
pub(super) fn newton_step<V: Coords>(r: V, t: V, second: V) -> f64 {
    let df = t.dot(t) + r.dot(second);
    r.dot(t)
        / match df > 0. {
            true => df,
            false => t.dot(t),
        }
}

fn is_zero<V: Coords>(v: &V) -> bool {
    *v == V::ZERO
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Vector2;
    use golf_spaces::Vector3;

    use super::*;

    const TOLERANCE: f64 = 1e-9;

    /// The fit through 33 points of `curve`, and where it is placed.
    fn fitted(omega: f64, curve: impl Fn(f64) -> Point2, span: f64) -> (Curve<Vector2>, Vector2) {
        let points = (0..=32)
            .map(|i| span * i as f64 / 32.)
            .map(|u| (u, curve(u)))
            .collect::<Vec<_>>();
        let (fitted, isometry) =
            Sinusoid::fit_and_standardised(omega, &points, TOLERANCE).expect("the points fit");
        (fitted, isometry.translation)
    }

    #[test]
    fn a_piece_run_either_way_has_the_points_of_the_curve() {
        /// Rounding in points of size about 10.
        const POINT_ROUNDING: f64 = 1e-12 * 16.;
        let helix = Sinusoid::helix(5., 4., 1.5).expect("a helix");
        for (start, rate) in [(3., 1.), (20., -1.), (2., 0.5)] {
            let (piece, offset) = helix.along(start, rate, 10.).expect("a piece");
            for i in 0..=8 {
                let u = 10. * f64::from(i) / 8.;
                let found = offset + piece.point(Umm(u));
                let expected = helix.point(Umm(start + rate * u));
                assert!(
                    (found - expected).length() <= POINT_ROUNDING,
                    "from {start} at {rate}: {found:?} against {expected:?}"
                );
            }
            assert!(piece.constant_speed().is_some(), "{piece:?}");
        }
    }

    /// The pcurve of a plane section of a cylinder of radius 2: straight round the cylinder and
    /// a wave up it.
    #[test]
    fn a_line_and_a_wave_together_stay_a_sinusoid() {
        // `d = (0.8, 0)`, and `a` and `b` give the wave its height of 0.5 and phase of 0.3.
        const EXPECTED_PLACE: Vector2 = Vector2::new(1.0000000000000067, 2.9999999999999996);
        let expected = Sinusoid::new(
            Vector2::new(0.799999999999999, 2.7755575615628914e-17),
            Vector2::new(-2.4424906541753444e-15, 0.47766824456280305),
            Vector2::new(-5.551115123125783e-16, -0.1477601033306697),
            0.4,
            10.,
        )
        .expect("the coefficients are valid");
        let omega = 0.4;
        let found = fitted(
            omega,
            |u| Point2::new(1. + 2. * omega * u, 3. + 0.5 * real::cos(omega * u + 0.3)),
            10.,
        );
        assert_eq!(found, (Curve::Sinusoid(expected), EXPECTED_PLACE));
    }

    /// Points that stay within the tolerance of one place, as a pcurve of an edge far from its
    /// surface can.
    #[test]
    fn a_wave_smaller_than_the_tolerance_is_no_circle() {
        let omega = 20.;
        let (found, _) = fitted(
            omega,
            |u| {
                Point2::new(3., 1.)
                    + Vector2::new(real::cos(omega * u), real::sin(omega * u)) * 1e-12
            },
            0.3,
        );
        let Curve::Sinusoid(sinusoid) = found else {
            panic!("{found:?} is not the sinusoid");
        };
        assert_eq!(sinusoid.omega(), omega);
    }

    #[test]
    fn a_straight_fit_at_unit_rate_is_a_line() {
        const EXPECTED_PLACE: Vector2 = Vector2::new(5., -1.);
        let expected = Line::new(7.).expect("the length is positive");
        let direction = Vector2::new(0.6, 0.8);
        let found = fitted(0., |u| Point2::new(5., -1.) + direction * u, 7.);
        assert_eq!(found, (Curve::Line(expected), EXPECTED_PLACE));
    }

    #[test]
    fn a_straight_fit_at_another_rate_stays_a_sinusoid() {
        const EXPECTED_PLACE: Vector2 = Vector2::new(5.000000000000001, -1.);
        let expected = Sinusoid::new(
            Vector2::new(1.1999999999999993, 0.),
            Vector2::ZERO,
            Vector2::ZERO,
            0.,
            7.,
        )
        .expect("the coefficients are valid");
        let found = fitted(0., |u| Point2::new(5., -1.) + Vector2::new(1.2, 0.) * u, 7.);
        assert_eq!(found, (Curve::Sinusoid(expected), EXPECTED_PLACE));
    }

    /// A circle of radius 3 about `(4, -2)` at its own rate, starting 1.5 radians round and
    /// turning the other way.
    #[test]
    fn a_wave_at_the_rate_of_its_size_is_a_circle() {
        const EXPECTED_PLACE: Vector2 = Vector2::new(3.9999999999999907, -2.0000000000000226);
        let expected = Circle::new(3.0000000000000093, -5.).expect("the arc is not zero");
        let found = fitted(
            1. / 3.,
            |u| {
                let angle = 1.5 - u / 3.;
                Point2::new(4. + 3. * real::cos(angle), -2. + 3. * real::sin(angle))
            },
            5.,
        );
        assert_eq!(found, (Curve::Circle(expected), EXPECTED_PLACE));
    }

    /// An ellipse about `(1, 1)` with radii 3 and 1, turned, at the rate of its mean radius.
    #[test]
    fn a_wave_at_the_rate_of_its_mean_radius_is_an_ellipse() {
        const EXPECTED_PLACE: Vector2 = Vector2::new(0.9999999999999898, 0.9999999999999907);
        let expected = Ellipse::new(
            3.0000000000000107,
            0.9999999999999998,
            2.48375031409412e-15,
            4.,
        )
        .expect("the arc is valid");
        let turn = 0.7_f64;
        let (x, y) = (
            Vector2::new(real::cos(turn), real::sin(turn)),
            Vector2::new(-real::sin(turn), real::cos(turn)),
        );
        let found = fitted(
            0.5,
            |u| Point2::new(1., 1.) + x * 3. * real::cos(0.5 * u) + y * real::sin(0.5 * u),
            4.,
        );
        assert_eq!(found, (Curve::Ellipse(expected), EXPECTED_PLACE));
    }

    #[test]
    fn projection_finds_the_nearest_point_on_a_helix() {
        const EXPECTED: Umm = Umm(10.);
        let helix = Sinusoid::<Vector3>::new(
            Vector3::new(0., 0., 0.1),
            Vector3::new(2., 0., 0.),
            Vector3::new(0., 2., 0.),
            0.5,
            30.,
        )
        .expect("the coefficients are valid");
        let on = helix.point(EXPECTED);
        assert_eq!(Curve::Sinusoid(helix).project(&on, None), Ok(EXPECTED));
    }

    /// With a thousand turns, the nearest seed by distance alone can be turns away.
    #[test]
    fn projection_finds_the_right_turn_of_a_long_helix() {
        const EXPECTED: Umm = Umm(9000.25);
        let omega = 0.5;
        let helix = Sinusoid::<Vector3>::new(
            Vector3::new(0., 0., 0.1 * omega / TAU),
            Vector3::new(2., 0., 0.),
            Vector3::new(0., 2., 0.),
            omega,
            1000. * TAU / omega,
        )
        .expect("the coefficients are valid");
        let on = helix.point(EXPECTED);
        assert_eq!(Curve::Sinusoid(helix).project(&on, None), Ok(EXPECTED));
    }
}
