/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

use golf_spaces::Coords;
use golf_spaces::Pose;
use golf_spaces::real;
use golf_spaces::rounding;

use super::planar;
use super::wrap;
use super::xy;
use crate::geometry::GeometryError;
use crate::geometry::ProjectError;
use crate::geometry::Umm;
use crate::geometry::error::positive_radius;
use crate::geometry::frame::placed_towards;

/// An arc of a circle about the origin, starting on the first axis. `u` is the length along the
/// arc.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    radius: f64,
    /// The length of the arc: positive where it turns from the first axis towards the second, and
    /// negative where it turns away from it.
    arc: f64,
}

impl Circle {
    /// The arc of `radius`, in millimetres, for `arc` along it; a negative `arc` turns away from
    /// the second axis. A radius that is not positive and finite is [`GeometryError::Radius`], and
    /// an `arc` that is zero or not finite is [`GeometryError::Arc`].
    pub fn new(radius: f64, arc: f64) -> Result<Self, GeometryError> {
        if !arc.is_finite() || arc == 0. {
            return Err(GeometryError::Arc(arc));
        }
        Ok(Self {
            radius: positive_radius(radius)?,
            arc,
        })
    }

    /// The whole circle, turning from the first axis towards the second.
    pub fn full(radius: f64) -> Result<Self, GeometryError> {
        Self::new(radius, TAU * radius)
    }

    /// The arc from `start` through `middle` to `end`, and the isometry that places it there.
    /// Points in a line, `end` at `start` among them, are [`GeometryError::Collinear`].
    pub fn through<V: Coords>(
        start: &V,
        middle: &V,
        end: &V,
    ) -> Result<(Self, V::Isometry), GeometryError> {
        let (to_middle, to_end) = (*middle - *start, *end - *start);
        // A point within the rounding of the coordinates of the line through the other two leaves
        // the centre undetermined.
        let bound = rounding::of(rounding::size_of([*start, *middle, *end]));
        let mm = to_middle.dot(to_middle);
        if rounding::sign(mm, rounding::squared(bound)) != rounding::Sign::Positive {
            return Err(GeometryError::Collinear);
        }
        // `end`'s offset from the line through `start` and `middle`, measured directly: the
        // difference `mm ee - me²` loses the small sine between the chords to rounding.
        let perp = to_end - to_middle * (to_middle.dot(to_end) / mm);
        if rounding::sign(perp.length(), bound) != rounding::Sign::Positive {
            return Err(GeometryError::Collinear);
        }
        let det = mm * perp.length_squared();
        // The centre is `start + α to_middle + β to_end`, as far from `middle` and `end` as from
        // `start`. `mm - me` and `ee - me` are formed as single dot products for the same reason.
        let alpha = to_end.length_squared() * to_middle.dot(to_middle - to_end) / (2. * det);
        let beta = mm * to_end.dot(to_end - to_middle) / (2. * det);
        let centre = *start + to_middle * alpha + to_end * beta;
        let radius = (*start - centre).length();
        let first = *start - centre;
        // `middle` can be opposite `start`, but then `end` is not.
        let (isometry, _) = placed_towards(&centre, &first, Some(&(*middle - centre)))
            .or_else(|_| placed_towards(&centre, &first, Some(&(*end - centre))))?;
        let angle = |p: &V| {
            let (x, y) = xy(&isometry.inverse_transform_point(*p));
            real::atan2(y, x).rem_euclid(TAU)
        };
        let (at_middle, at_end) = match (angle(middle), angle(end)) {
            (m, 0.) => (m, TAU),
            angles => angles,
        };
        // Turning towards the second axis passes `middle` before `end`; turning away passes
        // `end` first.
        let arc = match at_middle < at_end {
            true => at_end,
            false => at_end - TAU,
        };
        Ok((Self::new(radius, arc * radius)?, isometry))
    }

    /// The arc about `centre` from `start`, turning towards `towards` for `length` along it, and
    /// the isometry that places it there. A negative length turns away from `towards`.
    pub fn from_centre<V: Coords>(
        centre: &V,
        start: &V,
        towards: &V,
        length: f64,
    ) -> Result<(Self, V::Isometry), GeometryError> {
        let (isometry, turn) = placed_towards(centre, &(*start - *centre), Some(towards))?;
        Ok((
            Self::new((*start - *centre).length(), turn * length)?,
            isometry,
        ))
    }

    /// The arc of `radius` from `start` along `tangent`, curving towards `inside`, for `length`
    /// along it, and the isometry that places it there.
    pub fn from_tangent<V: Coords>(
        start: &V,
        tangent: &V,
        inside: &V,
        radius: f64,
        length: f64,
    ) -> Result<(Self, V::Isometry), GeometryError> {
        let along = tangent
            .try_normalize_over(f64::MIN_POSITIVE)
            .ok_or(GeometryError::ZeroAxis)?;
        let inward = (*inside - along * along.dot(*inside))
            .try_normalize_over(rounding::of(inside.length()))
            .ok_or(GeometryError::ParallelAxes)?;
        let centre = *start + inward * positive_radius(radius)?;
        Self::from_centre(&centre, start, tangent, length)
    }

    /// The radius, in millimetres.
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// The length of the arc, in millimetres: negative where it turns away from the second axis.
    pub fn arc(&self) -> f64 {
        self.arc
    }

    /// The length of the arc, in millimetres, always positive: the range of `u` is `[0, span]`.
    pub fn span(&self) -> f64 {
        self.arc.abs()
    }

    /// The length of the whole circle, in millimetres: `u` repeats after it.
    pub fn period(&self) -> f64 {
        TAU * self.radius
    }

    /// The angle from the first axis at `u`.
    fn angle(&self, u: Umm) -> f64 {
        self.arc.signum() * u.0 / self.radius
    }

    /// The point at `u`.
    pub fn point<V: Coords>(&self, u: Umm) -> V {
        let (sin, cos) = real::sin_cos(self.angle(u));
        planar::<V>(self.radius * cos, self.radius * sin)
    }

    /// The unit tangent at `u`, in the direction `u` increases.
    pub fn tangent<V: Coords>(&self, u: Umm) -> V {
        let (sin, cos) = real::sin_cos(self.angle(u));
        planar::<V>(-sin, cos) * self.arc.signum()
    }

    /// In `[0, period)`. On the axis every parameter is equally near, so the hint is kept.
    pub(super) fn project<V: Coords>(&self, p: &V, hint: Option<Umm>) -> Result<Umm, ProjectError> {
        let (x, y) = xy(p);
        match real::hypot(x, y) <= rounding::of(rounding::size_of([*p]).max(self.radius)) {
            true => hint.ok_or(ProjectError::Ambiguous),
            false => Ok(Umm(wrap(
                self.arc.signum() * real::atan2(y, x) * self.radius,
                self.period(),
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Point3;

    use super::*;

    #[test]
    fn through_rejects_a_centre_lost_to_rounding() {
        let middle = Point2::new(0.2, 0.1);
        assert!(matches!(
            Circle::through(&Point2::ZERO, &middle, &(3. * middle)),
            Err(GeometryError::Collinear)
        ));
        let (arc, pose) = Circle::through(&Point2::ZERO, &Point2::new(1., 1.), &(2. * Point2::X))
            .expect("the centre is determined");
        assert_eq!(pose.translation, Point2::X);
        assert_eq!(arc.radius(), 1.);
    }

    #[test]
    fn through_builds_a_short_arc_of_a_large_circle() {
        // About 13 m in radius over a 10 mm chord, which turns through about 7.7e-4 rad.
        let (arc, _) = Circle::through(
            &Point2::ZERO,
            &Point2::new(5., 9.65e-4),
            &Point2::new(10., 0.),
        )
        .expect("the centre is determined");
        let radius = 25. / (2. * 9.65e-4) + 9.65e-4 / 2.;
        assert!(
            (arc.radius() - radius).abs() <= 1e-6 * radius,
            "{}",
            arc.radius()
        );
    }

    #[test]
    fn through_builds_an_arc_whose_middle_is_4e_6_off_a_10_mm_chord() {
        for offset in [Point2::ZERO, Point2::splat(1e6)] {
            let middle = offset + Point2::new(5., 4e-6);
            let (arc, _) = Circle::through(&offset, &middle, &(offset + Point2::new(10., 0.)))
                .expect("the centre is determined");
            // The differences of the points are exact, so the radius is that of the stored sag.
            let sag = middle.y - offset.y;
            let radius = (25. + sag * sag) / (2. * sag);
            assert!(
                (arc.radius() - radius).abs() <= 1e-8 * radius,
                "{offset:?}: {} against {radius}",
                arc.radius()
            );
        }
    }

    #[test]
    fn through_refuses_an_end_within_rounding_of_the_line() {
        let bound = rounding::of(10.);
        for (sag, built) in [(bound, false), (2. * bound, true)] {
            let result =
                Circle::through(&Point2::ZERO, &Point2::new(5., 0.), &Point2::new(10., sag));
            assert_eq!(result.is_ok(), built, "{sag}");
        }
    }

    #[test]
    fn an_arc_through_three_points_passes_them_to_their_rounding() {
        // A 10 mm chord turned off the axes, its middle `sag` off it, at the origin and moved by
        // 1e6. Below a sag of about `EPSILON * chord² / (8 rounding)` the centre, stored at the
        // size of the radius, cannot place the arc within rounding of its points.
        let turn = golf_spaces::Rotation2::from_angle(0.3);
        for offset in [Point2::ZERO, Point2::splat(1e6)] {
            for sag in [5., 1., 1e-3] {
                let [start, middle, end] = [(0., 0.), (5., sag), (10., 0.)]
                    .map(|(x, y)| offset + turn * Point2::new(x, y));
                let (arc, pose) =
                    Circle::through(&start, &middle, &end).expect("the centre is determined");
                let bound = rounding::of(rounding::size_of([start, middle, end]));
                let at_middle = arc
                    .project(&pose.inverse_transform_point(middle), None)
                    .expect("the middle is off the centre");
                for (point, on) in [
                    (start, Umm(0.)),
                    (middle, at_middle),
                    (end, Umm(arc.span())),
                ] {
                    let miss = (pose * arc.point::<Point2>(on) - point).length();
                    assert!(
                        miss <= bound,
                        "{offset:?}, sag {sag}: {miss} from {point:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn projection_resolves_longitude_beyond_axis_rounding() {
        let circle = Circle::full(1.).expect("positive radius");
        let bound = rounding::of(1.);
        assert_eq!(
            circle.project(&Point3::new(bound, 0., 1.), None),
            Err(ProjectError::Ambiguous)
        );
        assert_eq!(
            circle.project(&Point3::new(1.5 * bound, 0., 1.), None),
            Ok(Umm(0.))
        );
    }
}
