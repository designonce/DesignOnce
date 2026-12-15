/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::Curve;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::ProjectError;
use crate::geometry::ProjectionRequest;
use crate::geometry::UVmm;
use crate::geometry::Umm;

/// A profile turned about z. The profile, placed by its isometry, is in the plane of distance from
/// the axis and height along it. `u` is the angle about z from x times [`Self::u_scale`], and `v`
/// the profile's `u`. A profile point past the axis (at a negative distance) turns on the far side
/// of it, so where the profile crosses the axis the surface passes through itself there.
#[derive(Clone, Debug)]
pub struct Revolution {
    profile: Curve<Vector2>,
    placed: golf_spaces::Rigid<Isometry<2>>,
    /// `u` per radian: the furthest a sample of the profile is from the axis on its positive
    /// side, at [`REACH_STEPS`] equal steps along it.
    u_scale: f64,
    /// Whether some point of the profile is past the axis by more than rounding.
    past_axis: bool,
    extent_scale: bool,
    /// Each span's bounds, made the first time they are asked for; `None` for a profile that is
    /// not a NURBS curve, or one with a span whose bounds are not proven.
    spans: std::sync::OnceLock<Option<Vec<SpanBounds>>>,
}

/// Proven bounds over one span of a NURBS profile.
#[derive(Clone, Copy, Debug)]
struct SpanBounds {
    domain: (f64, f64),
    /// The largest distance of the placed span from the axis.
    reach: f64,
    speed: f64,
    second: f64,
}

/// How many equal steps along a profile its distance from the axis is sampled at, for `u_scale`.
const REACH_STEPS: usize = 64;

impl Revolution {
    /// `profile`, placed by `placed`, turned about z. Some point of it must be on the positive side
    /// of the axis.
    pub fn new(profile: Curve<Vector2>, placed: Isometry<2>) -> Result<Self, GeometryError> {
        Self::from_placed(profile, golf_spaces::Rigid::new(placed)?)
    }

    /// `profile`, placed in the plane by `placed`, turned about z, with the profile's x as the
    /// distance from the axis.\n\n# Errors\n\n- [`GeometryError::Depth`]: the profile is nested
    /// deeper than [`MAX_DEPTH`](crate::geometry::MAX_DEPTH).\n- [`GeometryError::Radius`]: no
    /// point of the profile is on the positive side of the axis by more than rounding, or its
    /// distance from the axis is not finite.
    pub fn from_placed(
        profile: Curve<Vector2>,
        placed: golf_spaces::Rigid<Isometry<2>>,
    ) -> Result<Self, GeometryError> {
        let depth = crate::geometry::Depth::depth(&profile).saturating_add(1);
        if depth > crate::geometry::MAX_DEPTH {
            return Err(GeometryError::Depth(depth));
        }
        let span = profile.span();
        let (mut reach, mut lowest, mut size) = (0_f64, f64::INFINITY, 0_f64);
        for i in 0..=REACH_STEPS {
            let p = placed * profile.point(Umm(span * i as f64 / REACH_STEPS as f64));
            reach = reach.max(p.x);
            lowest = lowest.min(p.x);
            size = size.max(rounding::size_of([p]));
        }
        let round = rounding::of(size);
        let past = |x| rounding::sign(x, round) == rounding::Sign::Negative;
        let extent_scale = reach == 0.;
        let past_axis = if extent_scale {
            let [least, most] = radial_extent(&profile, placed, size);
            if rounding::sign(most, round) != rounding::Sign::Positive {
                return Err(GeometryError::Radius(reach));
            }
            reach = most;
            past(least)
        } else if past(lowest) {
            true
        } else {
            // A positive-weight spline stays inside its placed control polygon.
            let clear = match &profile {
                Curve::Nurbs(n) => n.spline().control_points().all(|p| {
                    let bound = rounding::of(rounding::size_of([p, placed.translation()]));
                    (placed * p).x > bound
                }),
                Curve::Circle(circle) => {
                    let centre = placed.translation().x;
                    centre - circle.radius() > rounding::of(centre.abs().max(circle.radius()))
                }
                _ => false,
            };
            !clear && past(radial_extent(&profile, placed, size)[0])
        };
        if !reach.is_finite() {
            return Err(GeometryError::Radius(reach));
        }
        Ok(Self {
            profile,
            placed,
            u_scale: reach,
            past_axis,
            extent_scale,
            spans: std::sync::OnceLock::new(),
        })
    }

    /// The torus with these radii as a whole circle turned about z, for any positive radii: a
    /// spindle torus where `minor` is above `major`, and a horn torus where they are equal. `u` is
    /// the angle about z times `major + minor`, and `v` the angle round the circle from its
    /// furthest point from the axis times `minor`.
    pub fn torus(major: f64, minor: f64) -> Result<Self, GeometryError> {
        let major = crate::geometry::error::positive_radius(major)?;
        let circle = crate::geometry::Circle::full(minor)?;
        Self::new(
            Curve::Circle(circle),
            golf_spaces::Isometry2::translation(major, 0.),
        )
    }

    /// The profile, before it is placed.
    pub fn profile(&self) -> &Curve<Vector2> {
        &self.profile
    }

    /// The rigid motion that places the profile in the plane, with x the distance from the axis and
    /// y the height.
    pub fn placed(&self) -> golf_spaces::Rigid<Isometry<2>> {
        self.placed
    }

    /// Whether the positive radial extent supplies the scale because every sample missed it.
    pub fn uses_extent_scale(&self) -> bool {
        self.extent_scale
    }

    /// `u` per radian about z, in millimetres: the largest distance from the axis of samples along
    /// the profile, or of the whole profile where every sample is on the axis.
    pub fn u_scale(&self) -> f64 {
        self.u_scale
    }

    /// Whether some point of the profile is past the axis by more than rounding of the profile's
    /// size.
    pub fn past_axis(&self) -> bool {
        self.past_axis
    }

    /// Proven bounds on `|S_uu|`, `|S_uv|` and `|S_vv|`, and on `|S_u|` and `|S_v|`, over the `v`
    /// from `lo` to `hi`; `None` for a profile other than a NURBS curve, and for a range past the
    /// ends of an open profile.
    pub(super) fn derivative_bounds(&self, lo: f64, hi: f64) -> Option<([f64; 3], [f64; 2])> {
        let spans = self.spans.get_or_init(|| self.span_bounds()).as_ref()?;
        let inside = 0. <= lo && hi <= self.profile.span();
        if !inside && self.profile.period().is_none() {
            return None;
        }
        let [reach, speed, second] = spans
            .iter()
            .filter(|s| !inside || (s.domain.1 >= lo && s.domain.0 <= hi))
            .fold([0f64; 3], |[r, v, a], s| {
                [r.max(s.reach), v.max(s.speed), a.max(s.second)]
            });
        let scale = self.u_scale;
        Some((
            [reach / (scale * scale), speed / scale, second],
            [reach / scale, speed],
        ))
    }

    fn span_bounds(&self) -> Option<Vec<SpanBounds>> {
        let Curve::Nurbs(n) = &self.profile else {
            return None;
        };
        n.spline()
            .bezier_segments()
            .iter()
            .map(|segment| {
                let [_, speed, second] = segment.derivative_bounds::<3>()?;
                // With positive weights, which the bounds above need, a span stays inside its
                // control polygon.
                let reach = segment
                    .points
                    .iter()
                    .map(|p| (self.placed * p.point()).x.abs())
                    .fold(0., f64::max);
                Some(SpanBounds {
                    domain: segment.domain,
                    reach,
                    speed,
                    second,
                })
            })
            .collect()
    }

    /// The span of `u` once round the axis, and the profile's period along `v` where it is closed.
    pub fn periods(&self) -> [Option<f64>; 2] {
        [Some(TAU * self.u_scale), self.profile.period()]
    }

    /// The `v` of each end of the profile that is on the axis, where the surface comes to a point.
    /// A profile that crosses the axis between its ends also comes to a point there, which this
    /// does not give.
    pub fn poles(&self, tolerance: f64) -> [Option<f64>; 2] {
        if self.profile.period().is_some() {
            return [None; 2];
        }
        [0., self.profile.span()].map(|v| {
            let reach = (self.placed * self.profile.point(Umm(v))).x;
            (reach.abs() <= tolerance).then_some(v)
        })
    }

    /// The distance from the axis and the height at `v`.
    fn section(&self, v: f64) -> Point2 {
        self.placed * self.profile.point(Umm(v))
    }

    /// The placed profile's point and next derivatives at `v`.
    pub(super) fn section_derivatives<const COUNT: usize>(
        &self,
        v: f64,
    ) -> Option<[Vector2; COUNT]> {
        let derivatives = self.profile.derivatives::<COUNT>(Umm(v))?;
        Some(std::array::from_fn(|order| match order {
            0 => self.placed * derivatives[order],
            _ => self.placed.rotation() * derivatives[order],
        }))
    }

    /// The point at `uv`.
    pub fn point(&self, uv: UVmm) -> Point3 {
        let section = self.section(uv.v());
        let (sin, cos) = real::sin_cos(uv.u() / self.u_scale);
        Point3::new(section.x * cos, section.x * sin, section.y)
    }

    /// The derivatives of the point by `u` and by `v` at `uv`.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.point_and_derivatives(uv).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        self.point_and_derivatives_turned(self.section_and_tangent(uv.v()), self.turn(uv.u()))
    }

    /// The placed profile's point and tangent at `v`.
    pub(super) fn section_and_tangent(&self, v: f64) -> (Point2, Vector2) {
        (
            self.section(v),
            self.placed.rotation() * self.profile.tangent(Umm(v)),
        )
    }

    /// The sine and cosine of the angle at `u`.
    pub(super) fn turn(&self, u: f64) -> (f64, f64) {
        real::sin_cos(u / self.u_scale)
    }

    /// [`Self::point_and_derivatives`] at the `v` whose [`Self::section_and_tangent`] is
    /// `(section, along)` and the `u` whose [`Self::turn`] is `(sin, cos)`.
    pub(super) fn point_and_derivatives_turned(
        &self,
        (section, along): (Point2, Vector2),
        (sin, cos): (f64, f64),
    ) -> (Point3, [Vector3; 2]) {
        (
            Point3::new(section.x * cos, section.x * sin, section.y),
            [
                Vector3::new(-sin, cos, 0.) * (section.x / self.u_scale),
                Vector3::new(along.x * cos, along.x * sin, along.y),
            ],
        )
    }

    /// The nearest point is in the plane through `p` and the axis, so it is the profile's nearest
    /// point to `p` there, or where the profile goes past the axis, to `p` turned half a turn, if
    /// that is nearer, or as near to rounding and nearer the hint in `u`. On the axis every `u` is
    /// equally near, so the hint's is kept.
    pub(super) fn project(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        request: Option<ProjectionRequest>,
    ) -> Result<UVmm, ProjectError> {
        let reach = p.truncate().length();
        let round = rounding::of(rounding::size_of([*p]).max(self.u_scale));
        let on_axis = reach <= round;
        let u = match on_axis {
            true => hint.ok_or(ProjectError::Ambiguous)?.u(),
            false => real::atan2(p.y, p.x) * self.u_scale,
        };
        let hint_u = hint.map(|h| h.u());
        let hint = hint.map(|h| Umm(h.v()));
        let nearest = |radius: f64| {
            let local = self
                .placed
                .inverse_transform_point(Point2::new(radius, p.z));
            match request {
                Some(request) => self.profile.project_for(&local, hint, request),
                None => self.profile.project(&local, hint),
            }
        };
        if !self.past_axis || on_axis {
            return Ok(UVmm::new(u, nearest(reach)?.0));
        }
        let far_u = real::atan2(-p.y, -p.x) * self.u_scale;
        let residual = |v: Umm, radius| self.section(v.0).distance(Point2::new(radius, p.z));
        let choose_unique = |v: Umm, radius, longitude| {
            // At its centre all feet on a circular profile have its radius as distance.
            let circle = match &self.profile {
                Curve::Circle(c) => Some(c.radius()),
                Curve::Ellipse(e) if e.x_radius() == e.y_radius() => Some(e.x_radius()),
                _ => None,
            };
            let distance = residual(v, radius);
            if circle.map_or(distance == 0., |r| distance + round < r) {
                Ok(UVmm::new(longitude, v.0))
            } else {
                Err(ProjectError::Ambiguous)
            }
        };
        match (nearest(reach), nearest(-reach)) {
            (Err(ProjectError::Ambiguous), Ok(v)) => choose_unique(v, -reach, far_u),
            (Ok(v), Err(ProjectError::Ambiguous)) => choose_unique(v, reach, u),
            (Ok(v), Ok(beyond)) => {
                let period = TAU * self.u_scale;
                let apart =
                    |a: f64, b: f64| (a - b).rem_euclid(period).min((b - a).rem_euclid(period));
                let far = match rounding::sign(residual(beyond, -reach) - residual(v, reach), round)
                {
                    rounding::Sign::Negative => true,
                    rounding::Sign::Zero => hint_u.is_some_and(|h| apart(far_u, h) < apart(u, h)),
                    _ => false,
                };
                Ok(if far {
                    UVmm::new(far_u, beyond.0)
                } else {
                    UVmm::new(u, v.0)
                })
            }
            (Err(ProjectError::Ambiguous), Err(error)) | (Err(error), _) | (_, Err(error)) => {
                Err(error)
            }
        }
    }
}

fn radial_extent(
    profile: &Curve<Vector2>,
    placed: golf_spaces::Rigid<Isometry<2>>,
    size: f64,
) -> [f64; 2] {
    let track = crate::geometry::meet::PlacedCurve {
        curve: profile,
        isometry: placed,
    };
    let stop = rounding::stop(rounding::of(size), size);
    crate::geometry::meet::extent(&track, (0., profile.span()), Vector2::X, stop).map(|e| e.value)
}

#[cfg(test)]
mod tests {
    use core::f64::consts::PI;

    use golf_spaces::Isometry2;

    use super::*;
    use crate::geometry::Circle;
    use crate::geometry::Line;
    use crate::geometry::Surface;

    /// A quarter circle of radius 1 about `(3, 0)`, from its outermost point up, turned about z: a
    /// quarter of the top of a torus.
    fn tube() -> Surface {
        let arc = Circle::new(1., core::f64::consts::FRAC_PI_2).expect("the arc is not zero");
        let about = Isometry2::translation(3., 0.);
        Revolution::new(Curve::Circle(arc), about)
            .expect("the profile is off the axis")
            .into()
    }

    #[test]
    fn projection_resolves_longitude_beyond_axis_rounding() {
        let surface = tube();
        let bound = rounding::of(4.0);
        let project = |x| {
            surface
                .project(&Point3::new(x, 0., 4.0), None)
                .map(|uv| uv.u())
        };
        assert_eq!(project(bound * 0.5), Err(ProjectError::Ambiguous));
        assert_eq!(project(bound * 1.5), Ok(0.));
    }

    #[test]
    fn a_turned_arc_is_where_a_torus_is() {
        // An eighth of a turn round, and an eighth of the way round the tube from its outside.
        const EXPECTED: Point3 =
            Point3::new(2.621320343559643, 2.6213203435596424, 0.7071067811865475);
        let tube = tube();
        let uv = UVmm::new(
            4. * core::f64::consts::FRAC_PI_4,
            core::f64::consts::FRAC_PI_4,
        );
        assert_eq!(tube.point(uv), EXPECTED);
    }

    #[test]
    fn a_point_projects_back_to_where_it_was() {
        const EXPECTED: UVmm = UVmm(Point2::new(1.3, 0.6000000000000001));
        let tube = tube();
        let uv = UVmm::new(1.3, 0.6);
        assert_eq!(tube.project(&tube.point(uv), None), Ok(EXPECTED));
    }

    /// The spindle torus of major radius 1 and minor radius 2: past the axis where `cos v < -½`.
    #[test]
    fn a_circle_past_the_axis_only_between_samples_is_past_it() {
        // Turned so that its innermost point falls between two of the samples `u_scale` takes.
        let placed = Isometry2::from_parts(Vector2::new(1., 0.), real::rotation2(0.05));
        let past = |radius: f64| {
            let circle = Circle::full(radius).expect("the radius is positive");
            Revolution::new(Curve::Circle(circle), placed)
                .expect("the circle reaches the positive side")
                .past_axis()
        };
        assert_eq!([past(1.0001), past(0.9999)], [true, false]);
    }

    #[test]
    fn a_spline_past_the_axis_only_between_samples_is_past_it() {
        // A quadratic whose least distance from the axis, 1e-4 past it or short of it, is half way
        // between two samples.
        let revolution = |a: f64| {
            let points = [(1., -1.), (a, 0.), (1.3677, 1.)]
                .map(|(x, y)| Vector2::new(x, y))
                .to_vec();
            let knots = crate::nurbs::KnotVector::bezier(2).expect("degree 2 is valid");
            let nurbs = crate::nurbs::Spline::new(knots, points, None).expect("a quadratic");
            let profile = Curve::Nurbs(crate::geometry::NurbsCurve::new(nurbs).expect("from zero"));
            Revolution::new(profile, Isometry2::IDENTITY).expect("the spline reaches the axis")
        };
        let [past, short] = [-1.1697, -1.1693].map(revolution);
        let sampled = past.profile().span() / REACH_STEPS as f64;
        let nearest_sample = (0..=REACH_STEPS)
            .map(|i| past.section(sampled * i as f64).x)
            .fold(f64::INFINITY, f64::min);
        assert!(
            nearest_sample > 0.,
            "a sample is past the axis: {nearest_sample}"
        );
        assert_eq!([past.past_axis(), short.past_axis()], [true, false]);
    }

    #[test]
    fn a_point_as_near_both_sheets_of_a_spindle_goes_to_the_one_nearer_the_hint() {
        // 1 from the outermost point of the near sheet and from where the far sheet crosses the
        // plane z = 0 at x = 1.
        let spindle = spindle();
        let p = Point3::new(2., 0., 0.);
        let bound = rounding::of(3. * PI);
        let far = UVmm::new(3. * PI, 2. * PI);
        for (hint, expected) in [
            (None, UVmm::new(0., 0.)),
            (Some(UVmm::new(0.1, 0.1)), UVmm::new(0., 0.)),
            (Some(UVmm::new(far.u() - 0.1, far.v() - 0.1)), far),
        ] {
            let found = spindle
                .project(&p, hint)
                .expect("the point is off the axis");
            assert!(
                (found.0 - expected.0).length() <= bound,
                "{found:?} for {hint:?}"
            );
        }
    }

    fn spindle() -> Surface {
        Revolution::torus(1., 2.)
            .expect("the radii are positive")
            .into()
    }

    /// The torus formula's point and derivatives by golf's `u` and `v` at the angles `(u, v)`.
    fn torus_formula(big: f64, small: f64, (u, v): (f64, f64)) -> (Point3, [Vector3; 2]) {
        let ((sin_u, cos_u), (sin_v, cos_v)) = (real::sin_cos(u), real::sin_cos(v));
        let rho = big + small * cos_v;
        (
            Point3::new(rho * cos_u, rho * sin_u, small * sin_v),
            [
                Vector3::new(-sin_u, cos_u, 0.) * (rho / (big + small)),
                Vector3::new(-sin_v * cos_u, -sin_v * sin_u, cos_v),
            ],
        )
    }

    #[test]
    fn a_spindle_torus_is_where_the_torus_formula_puts_it() {
        let spindle = spindle();
        let bound = rounding::of(3.);
        // Outside the axis, and past it at v = 2.5 and 3.6.
        for angles in [(0.3, 0.4), (2.1, 2.5), (-1.2, 3.6), (4., 5.9)] {
            let (point, [du, dv]) =
                spindle.point_and_derivatives(UVmm::new(angles.0 * 3., angles.1 * 2.));
            let (exact, [exact_du, exact_dv]) = torus_formula(1., 2., angles);
            assert!(point.distance(exact) <= bound, "{point:?} at {angles:?}");
            assert!((du - exact_du).length() <= bound, "{du:?} at {angles:?}");
            assert!((dv - exact_dv).length() <= bound, "{dv:?} at {angles:?}");
        }
    }

    #[test]
    fn a_horn_torus_has_no_u_derivative_where_it_meets_the_axis() {
        let horn = Surface::from(Revolution::torus(1., 1.).expect("the radii are positive"));
        let [du, _] = horn.derivatives(UVmm::new(0.4, core::f64::consts::PI));
        assert_eq!(du, Vector3::ZERO);
    }

    #[test]
    fn a_point_of_a_spindle_past_the_axis_projects_to_that_sheet() {
        let spindle = spindle();
        let bound = rounding::of(3.);
        // The angle of a point past the axis is half a turn from its `u`, and atan2 gives `u`
        // in (-π, π].
        for uv in [UVmm::new(0.7 * 3., 2.5 * 2.), UVmm::new(0.7 * 3., 0.4 * 2.)] {
            let found = spindle
                .project(&spindle.point(uv), None)
                .expect("the point is off the axis");
            assert!((found.0 - uv.0).length() <= bound, "{found:?} for {uv:?}");
        }
    }

    #[test]
    fn a_line_to_the_axis_comes_to_a_point_there() {
        // At its far end, √5 along it.
        const EXPECTED: [Option<f64>; 2] = [None, Some(2.23606797749979)];
        let (line, placed) =
            Line::between(&Point2::new(2., 0.), &Point2::new(0., 1.)).expect("the points differ");
        let cone = Revolution::new(Curve::Line(line), placed).expect("the profile is off the axis");
        assert_eq!(cone.poles(1e-9), EXPECTED);
    }

    /// A line that starts on the axis to rounding, a little past it, is not past it.
    #[test]
    fn a_line_from_the_axis_within_rounding_is_not_past_it() {
        let (line, placed) = Line::between(&Point2::new(-1e-15, -1.), &Point2::new(1., 1.))
            .expect("the points differ");
        let cone = Revolution::new(Curve::Line(line), placed).expect("the profile is off the axis");
        assert!(!cone.past_axis());
    }
}
