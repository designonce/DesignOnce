/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

use golf_spaces::Coords;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::sinusoid::newton_step;
use crate::geometry::GeometryError;
use crate::geometry::ProjectError;
use crate::geometry::Umm;

/// The most Newton steps a projection takes.
const MAX_STEPS: usize = 64;

/// The curve `d·u + (a + a1·u)·cos(ωu) + (b + b1·u)·sin(ωu)` about the origin, for `u` from zero
/// to its span: a sinusoid whose amplitudes grow linearly, such as a conical helix or a flat
/// spiral.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spiral<V: Coords> {
    d: V,
    a: V,
    b: V,
    /// Not zero together with `b1`: that curve is a [`super::Sinusoid`].
    a1: V,
    b1: V,
    /// Radians per unit of `u`; positive.
    omega: f64,
    span: f64,
}

impl Spiral<Vector3> {
    /// A conical helix, or a flat spiral where `pitch` is zero, about z from
    /// `(start_radius, 0, 0)`, its radius changing evenly with the angle to `end_radius` after
    /// `turns` turns, anticlockwise about z where `turns` is positive, rising `pitch` each turn.
    /// Its speed is at most one.
    pub fn helix(
        start_radius: f64,
        end_radius: f64,
        pitch: f64,
        turns: f64,
    ) -> Result<Self, GeometryError> {
        for radius in [start_radius, end_radius] {
            if !(radius.is_finite() && radius >= 0.) {
                return Err(GeometryError::Radius(radius));
            }
        }
        if !pitch.is_finite() {
            return Err(GeometryError::Coefficient);
        }
        if !(turns.is_finite() && turns != 0.) {
            return Err(GeometryError::Arc(turns));
        }
        let angle = turns.abs() * TAU;
        let (grow, rise, sign) = (
            (end_radius - start_radius) / angle,
            pitch / TAU,
            turns.signum(),
        );
        let per_radian = (rise * rise + grow * grow + start_radius.max(end_radius).powi(2)).sqrt();
        Self::new(
            Vector3::new(0., 0., rise / per_radian),
            Vector3::new(start_radius, 0., 0.),
            Vector3::new(0., start_radius * sign, 0.),
            Vector3::new(grow / per_radian, 0., 0.),
            Vector3::new(0., grow * sign / per_radian, 0.),
            1. / per_radian,
            angle * per_radian,
        )
    }
}

impl Spiral<Vector2> {
    /// The curve in the plane z = 0 of space, with the same parameters.
    pub fn extended(&self) -> Spiral<Vector3> {
        let lift = |v: Vector2| Vector3::new(v.x, v.y, 0.);
        Spiral {
            d: lift(self.d),
            a: lift(self.a),
            b: lift(self.b),
            a1: lift(self.a1),
            b1: lift(self.b1),
            omega: self.omega,
            span: self.span,
        }
    }
}

impl<V: Coords> Spiral<V> {
    /// The curve `d·u + (a + a1·u)·cos(ωu) + (b + b1·u)·sin(ωu)` with `omega` as `ω`, in radians
    /// per unit of `u`, for `u` from zero to `span`.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::Length`]: `span` is not positive and finite.
    /// - [`GeometryError::Coefficient`]: a vector is not finite.
    /// - [`GeometryError::Frequency`]: `omega` is not positive and finite.
    /// - [`GeometryError::NoGrowth`]: `a1` and `b1` are both zero; that curve is a
    ///   [`Sinusoid`](crate::geometry::Sinusoid).
    pub fn new(
        d: V,
        a: V,
        b: V,
        a1: V,
        b1: V,
        omega: f64,
        span: f64,
    ) -> Result<Self, GeometryError> {
        if !(span.is_finite() && span > 0.) {
            return Err(GeometryError::Length(span));
        }
        if ![d, a, b, a1, b1].iter().all(|v| v.is_finite()) {
            return Err(GeometryError::Coefficient);
        }
        if !(omega.is_finite() && omega > 0.) {
            return Err(GeometryError::Frequency(omega));
        }
        if a1 == V::ZERO && b1 == V::ZERO {
            return Err(GeometryError::NoGrowth);
        }
        Ok(Self {
            d,
            a,
            b,
            a1,
            b1,
            omega,
            span,
        })
    }

    /// The vector `d`: the steady change of the point per unit of `u`.
    pub fn d(&self) -> V {
        self.d
    }

    /// The vector `a` that multiplies `cos(ωu)`: the point at `u = 0`.
    pub fn a(&self) -> V {
        self.a
    }

    /// The vector `b` that multiplies `sin(ωu)`.
    pub fn b(&self) -> V {
        self.b
    }

    /// The vector `a1`: the growth of `a` per unit of `u`.
    pub fn a1(&self) -> V {
        self.a1
    }

    /// The vector `b1`: the growth of `b` per unit of `u`.
    pub fn b1(&self) -> V {
        self.b1
    }

    /// `ω`, in radians per unit of `u`; always positive.
    pub fn omega(&self) -> f64 {
        self.omega
    }

    /// The span of `u`: the curve runs from zero to it.
    pub fn span(&self) -> f64 {
        self.span
    }

    /// The curve with `map`, a linear map, applied to each of its vectors, at the same `u`.
    pub fn mapped<W: Coords>(&self, map: impl Fn(V) -> W) -> Result<Spiral<W>, GeometryError> {
        Spiral::new(
            map(self.d),
            map(self.a),
            map(self.b),
            map(self.a1),
            map(self.b1),
            self.omega,
            self.span,
        )
    }

    /// The curve scaled by `by` about its origin, at the same `u`.
    pub fn scaled(&self, by: f64) -> Result<Self, GeometryError> {
        self.mapped(|v| v * by)
    }

    /// The curve with its lengths times `by` about its origin, its `u` running `by` times as far.
    pub fn sized(&self, by: f64) -> Result<Self, GeometryError> {
        Self::new(
            self.d,
            self.a * by,
            self.b * by,
            self.a1,
            self.b1,
            self.omega / by,
            self.span * by,
        )
    }

    /// The point at `u`.
    pub fn point(&self, u: Umm) -> V {
        let [point] = self.derivatives(u);
        point
    }

    /// The derivative of the point by `u`, at `u`.
    pub fn tangent(&self, u: Umm) -> V {
        let [_, tangent] = self.derivatives(u);
        tangent
    }

    /// The point at `u` as a vector, and its next `COUNT - 1` derivatives by `u`.
    pub fn derivatives<const COUNT: usize>(&self, u: Umm) -> [V; COUNT] {
        let (sin, cos) = real::sin_cos(self.omega * u.0);
        // The `n`th derivative of `X cos ωu + Y sin ωu` is the same form with `(X, Y)` turned `n`
        // times to `(Y ω, -X ω)`; Leibniz's rule adds `n` times the `(n - 1)`th of the growth.
        let turned = |(x, y): (V, V)| (y * self.omega, -x * self.omega);
        let mut wave = (self.a + self.a1 * u.0, self.b + self.b1 * u.0);
        let mut growth = (self.a1, self.b1);
        std::array::from_fn(|order| {
            let main = wave.0 * cos + wave.1 * sin;
            wave = turned(wave);
            if order == 0 {
                return self.d * u.0 + main;
            }
            let grown = (growth.0 * cos + growth.1 * sin) * order as f64;
            growth = turned(growth);
            match order {
                1 => self.d + main + grown,
                _ => main + grown,
            }
        })
    }

    /// The most `|a1 cos θ + b1 sin θ|` is for any `θ`, and the most `|A cos θ + B sin θ|` is
    /// over `range`, with `A = a + a1·u` and `B = b + b1·u`.
    fn sizes(&self, (lo, hi): (f64, f64)) -> (f64, f64) {
        // The most is the larger singular value of the matrix with columns `A` and `B`. It is a
        // convex function of `u`, as `A` and `B` are linear in `u`, so it is largest at an end.
        let widest = |x: V, y: V| {
            let (xx, yy, xy) = (x.dot(x), y.dot(y), x.dot(y));
            let most = ((xx + yy) / 2. + real::hypot((xx - yy) / 2., xy)).sqrt();
            most + rounding::of(most)
        };
        let at = |u: f64| widest(self.a + self.a1 * u, self.b + self.b1 * u);
        (widest(self.a1, self.b1), at(lo).max(at(hi)))
    }

    /// A bound on the speed over `range`.
    pub fn speed_most(&self, range: (f64, f64)) -> f64 {
        let (growth, amplitude) = self.sizes(range);
        self.d.length() + growth + self.omega * amplitude
    }

    /// A bound on the length of the second derivative over `range`.
    pub fn second_most(&self, range: (f64, f64)) -> f64 {
        let (growth, amplitude) = self.sizes(range);
        self.omega * (2. * growth + self.omega * amplitude)
    }

    /// A bound on the length of the third derivative over `range`.
    pub fn third_most(&self, range: (f64, f64)) -> f64 {
        let (growth, amplitude) = self.sizes(range);
        self.omega * self.omega * (3. * growth + self.omega * amplitude)
    }

    /// A bound on the length of the fourth derivative over `range`.
    pub fn fourth_most(&self, range: (f64, f64)) -> f64 {
        let (growth, amplitude) = self.sizes(range);
        self.omega.powi(3) * (4. * growth + self.omega * amplitude)
    }

    /// A parameter in the span where the curve is nearer `p` than anywhere close to it, by Newton
    /// iteration from `u`, held to the span. It is not always the nearest. `None` where the steps
    /// do not settle to rounding of the span within [`MAX_STEPS`].
    fn nearby(&self, p: &V, mut u: Umm) -> Option<Umm> {
        u.0 = u.0.clamp(0., self.span);
        let stop = rounding::floor(self.span);
        for _ in 0..MAX_STEPS {
            let [point, t, second] = self.derivatives::<3>(u);
            let step = newton_step(point - *p, t, second);
            if !step.is_finite() {
                return None;
            }
            let next = (u.0 - step).clamp(0., self.span);
            let moved = (next - u.0).abs();
            u = Umm(next);
            if moved <= stop {
                return Some(u);
            }
        }
        None
    }

    /// A parameter in the span where the curve is nearest `p`: by Newton iteration from `seed` and
    /// from the hint, keeping the hinted one unless the other is nearer.
    /// [`Unsettled`](ProjectError::Unsettled) where neither settles.
    pub(super) fn project(&self, p: &V, hint: Option<Umm>, seed: Umm) -> Result<Umm, ProjectError> {
        let distance = |u: Umm| (self.point(u) - *p).length();
        let unhinted = self.nearby(p, seed);
        match (hint.and_then(|h| self.nearby(p, h)), unhinted) {
            (Some(hinted), Some(other)) if distance(other) < distance(hinted) => Ok(other),
            (Some(hinted), _) => Ok(hinted),
            (None, Some(other)) => Ok(other),
            (None, None) => Err(ProjectError::Unsettled),
        }
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point3;

    use super::*;
    use crate::geometry::Curve;

    const START_RADIUS: f64 = 2.;
    const END_RADIUS: f64 = 5.;
    const PITCH: f64 = 1.5;
    const TURNS: f64 = 3.;
    /// Samples along the span in each test.
    const SAMPLES: usize = 1000;

    fn conical() -> Spiral<Vector3> {
        Spiral::helix(START_RADIUS, END_RADIUS, PITCH, TURNS).expect("the radii differ")
    }

    fn shares(span: f64) -> impl Iterator<Item = Umm> {
        (0..=SAMPLES).map(move |i| Umm(span * i as f64 / SAMPLES as f64))
    }

    /// The conical helix at angle `t`, from its definition.
    fn closed_form(t: f64, sign: f64) -> Point3 {
        let grow = (END_RADIUS - START_RADIUS) / (TURNS.abs() * TAU);
        let radius = START_RADIUS + grow * t;
        Point3::new(
            radius * real::cos(t),
            sign * radius * real::sin(t),
            PITCH / TAU * t,
        )
    }

    #[test]
    fn a_helix_follows_its_closed_form_at_every_angle() {
        let check = |turns: f64| {
            let spiral =
                Spiral::helix(START_RADIUS, END_RADIUS, PITCH, turns).expect("the radii differ");
            let size = END_RADIUS.max(PITCH * TURNS);
            shares(spiral.span()).for_each(|u| {
                let t = u.0 * spiral.omega();
                let expected = closed_form(t, turns.signum());
                let error = (spiral.point(u) - expected).length();
                // The angle `ωu` is rounded at the size of the turns, and the radius scales that.
                let bound = rounding::over(4, size) + END_RADIUS * rounding::of(t);
                assert!(error <= bound, "at {u:?}: {error} > {bound}");
            });
        };
        check(TURNS);
        check(-TURNS);
    }

    /// On a spiral from radius 1 to 20, each eighth of a turn is stepped by its own bound: the
    /// first turn takes under two thirds of the points of the last, and every chord is within the
    /// tolerance.
    #[test]
    fn a_widening_spiral_is_planned_turn_by_turn() {
        let spiral = Spiral::<Vector3>::helix(1., 20., 0., 4.).expect("the radii differ");
        let curve = Curve::Spiral(spiral);
        let tolerance = golf_spaces::MeshTolerance {
            chord: 0.01,
            angle: 0.,
            max_length: 0.,
        };
        let plan = curve.plan((Umm(0.), Umm(spiral.span())), &tolerance);
        let params = &plan.value;
        let turn = spiral.span() / 4.;
        let within = |from: f64, to: f64| params.iter().filter(|u| (from..to).contains(*u)).count();
        // One bound for the whole spiral would step every turn alike.
        let (first, last) = (within(0., turn), within(3. * turn, 4. * turn));
        assert!(
            first * 3 < last * 2,
            "{first} points in the first turn, {last} in the last"
        );
        for pair in params.windows(2) {
            let (a, b) = (curve.point(Umm(pair[0])), curve.point(Umm(pair[1])));
            for i in 1..8 {
                let u = pair[0] + (pair[1] - pair[0]) * f64::from(i) / 8.;
                let p = curve.point(Umm(u));
                let along = (p - a).dot(b - a) / (b - a).length_squared();
                let sag = (p - (a + (b - a) * along)).length();
                assert!(sag <= tolerance.chord, "{sag} at {u}");
            }
        }
    }

    #[test]
    fn a_helix_ends_at_its_two_radii() {
        let spiral = conical();
        let height = PITCH * TURNS;
        let end = Point3::new(END_RADIUS, 0., height);
        let start_error = (spiral.point(Umm(0.)) - Point3::new(START_RADIUS, 0., 0.)).length();
        let end_error = (spiral.point(Umm(spiral.span())) - end).length();
        assert_eq!(start_error, 0.);
        assert!(end_error <= rounding::over(4, END_RADIUS.max(height) * TAU * TURNS));
    }

    #[test]
    fn a_helix_lies_on_its_cone() {
        let spiral = conical();
        let height = PITCH * TURNS;
        shares(spiral.span()).for_each(|u| {
            let p = spiral.point(u);
            let radius = real::hypot(p.x, p.y);
            let expected = START_RADIUS + (END_RADIUS - START_RADIUS) * p.z / height;
            let bound = rounding::over(4, END_RADIUS.max(height) * TAU * TURNS);
            assert!((radius - expected).abs() <= bound, "at {u:?}");
        });
    }

    #[test]
    fn a_helix_runs_no_faster_than_one() {
        let spiral = conical();
        let speed = shares(spiral.span())
            .map(|u| spiral.tangent(u).length())
            .fold(0., f64::max);
        assert!(speed <= 1. + rounding::over(4, 1.), "{speed}");
    }

    #[test]
    fn equal_radii_are_refused() {
        assert_eq!(
            Spiral::helix(START_RADIUS, START_RADIUS, PITCH, TURNS),
            Err(GeometryError::NoGrowth)
        );
    }

    /// Central differences of the order below agree with each derivative to within their
    /// truncation, `h² / 6` times the bound on the order above, and the rounding of the points.
    #[test]
    fn derivatives_match_differences_of_the_order_below() {
        const STEP: f64 = 1e-4;
        let spiral = conical();
        let range = (0., spiral.span());
        let size = spiral.speed_most(range) * spiral.span();
        let (growth, amplitude) = spiral.sizes(range);
        let fourth_most = spiral.omega().powi(3) * (4. * growth + spiral.omega() * amplitude);
        let bounds = [
            spiral.second_most(range),
            spiral.third_most(range),
            fourth_most,
        ];
        shares(spiral.span())
            .skip(1)
            .take(SAMPLES - 1)
            .for_each(|u| {
                let [before, after] = [-STEP, STEP].map(|h| spiral.derivatives::<4>(Umm(u.0 + h)));
                let here = spiral.derivatives::<4>(u);
                (1..4).for_each(|order| {
                    let difference = (after[order - 1] - before[order - 1]) / (2. * STEP);
                    let error = (difference - here[order]).length();
                    let bound =
                        bounds[order - 1] * STEP * STEP / 6. + rounding::of(size * 4.) / STEP;
                    assert!(error <= bound, "order {order} at {u:?}: {error} > {bound}");
                });
            });
    }

    #[test]
    fn bounds_hold_at_samples() {
        let spiral = conical();
        let range = (0., spiral.span());
        let most = [
            spiral.speed_most(range),
            spiral.second_most(range),
            spiral.third_most(range),
        ];
        shares(spiral.span()).for_each(|u| {
            let [_, first, second, third] = spiral.derivatives::<4>(u);
            [first, second, third]
                .iter()
                .zip(most)
                .for_each(|(v, bound)| assert!(v.length() <= bound, "at {u:?}"));
        });
    }

    #[test]
    fn projection_of_a_point_on_the_curve_returns_that_point() {
        let spiral = conical();
        let curve = Curve::Spiral(spiral);
        let size = END_RADIUS.max(PITCH * TURNS);
        shares(spiral.span()).step_by(97).for_each(|u| {
            let on = spiral.point(u);
            let found = curve.project(&on, None).expect("the curve projects");
            let apart = (spiral.point(found) - on).length();
            assert!(apart <= rounding::of(size), "{u:?} gave {found:?}");
        });
    }

    /// A point just off a 100-turn spiral, beside one turn, projects to its foot on that turn,
    /// not to the neighbouring turns about 0.19 away.
    #[test]
    fn projection_finds_the_right_turn_of_a_long_spiral() {
        const OFFSET: f64 = 0.01;
        let spiral = Spiral::helix(1., 20., 0.05, 100.).expect("the radii differ");
        let u = Umm(spiral.span() * 0.613);
        let [point, tangent] = spiral.derivatives::<2>(u);
        let outward = Vector3::new(point.x, point.y, 0.);
        let across = outward - tangent * tangent.dot(outward) / tangent.length_squared();
        let normal = across.normalize();
        let off = point + normal * OFFSET;
        let found = Curve::Spiral(spiral)
            .project(&off, None)
            .expect("the curve projects");
        let apart = (spiral.point(found) - off).length();
        assert!(apart <= OFFSET + rounding::of(20.), "{u:?} gave {found:?}");
    }
}
