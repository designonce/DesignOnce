/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The cone a fillet makes along a line where its radius changes linearly from one end to the
//! other, and the arc where a plane cuts a cone.

use golf_core::geometry::Cone;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::OpError;
use crate::assemble::Run;
use crate::planar::Flat;
use crate::planar::run;

/// The envelope of the balls whose centres run along a line while their radius changes linearly
/// along it: a right circular cone.
#[derive(Clone, Copy, Debug)]
pub(super) struct FilletCone {
    /// The point of the axis where the first ball touches the cone.
    origin: Point3,
    /// The axis's unit direction, from the first ball's centre to the last's.
    axis: Vector3,
    /// The radius at `origin`.
    radius: f64,
    /// Positive where the cone widens along `axis`.
    half_angle: f64,
}

impl FilletCone {
    /// The cone touching the balls of `radii` about `centres` and every ball between them.
    pub fn new(centres: [Point3; 2], radii: [f64; 2]) -> Result<Self, OpError> {
        let span = centres[1] - centres[0];
        let length = span.length();
        let axis = span
            .try_normalize_over(rounding::of(rounding::size_of(centres)))
            .ok_or(OpError::Invalid(
                "a varying fillet whose balls share a centre",
            ))?;
        // The sine of the half angle: the change of radius per length of axis.
        let k = (radii[1] - radii[0]) / length;
        if k.abs() >= 1. {
            return Err(OpError::Invalid(
                "a varying fillet whose radius changes faster than its balls move",
            ));
        }
        // The ball touches the cone on the circle where `(x - c) · axis = -r k`.
        Ok(Self {
            origin: centres[0] - axis * (radii[0] * k),
            axis,
            radius: radii[0] * (1. - k * k).sqrt(),
            half_angle: real::asin(k),
        })
    }

    /// The cone's surface, with `u` measured from the part of `x_axis` across the axis.
    pub fn surface(&self, x_axis: Vector3) -> Result<Placed<Surface>, OpError> {
        let (cone, isometry) =
            Cone::about(self.origin, self.axis, x_axis, self.radius, self.half_angle)?;
        Ok(Placed::new(
            Surface::Cone(cone),
            golf_spaces::Rigid::new(isometry)?,
        ))
    }

    /// Where `plane` cuts the cone: the arc from `from` to `to`, both on both, the way round that
    /// passes nearer `near`. Refuses a plane that cuts a parabola or a hyperbola, or meets the
    /// axis past the apex.
    pub fn plane_arc(
        &self,
        plane: &Flat,
        from: Point3,
        to: Point3,
        near: Point3,
    ) -> Result<Run, OpError> {
        let n = plane.normal.normalize();
        let slope = real::tan(self.half_angle);
        // The parts of the axis along and across the plane's normal.
        let along = self.axis.dot(n);
        let in_plane = self.axis - n * along;
        let (nu, mu) = (along.abs(), in_plane.length());
        if rounding::sign(nu - slope.abs() * mu, rounding::of(1.)) != rounding::Sign::Positive {
            return Err(OpError::Unsupported(
                "a varying fillet whose end face cuts its cone in a parabola or hyperbola",
            ));
        }
        let size = rounding::size_of([self.origin, plane.point, from, to]);
        let height = (plane.point - self.origin).dot(n) / along;
        let centre = self.origin + self.axis * height;
        let radius = self.radius + slope * height;
        if rounding::sign(radius, rounding::of(size)) != rounding::Sign::Positive {
            return Err(OpError::Unsupported(
                "a varying fillet whose end face meets its cone past the apex",
            ));
        }
        let Some(major) = in_plane.try_normalize_over(rounding::of(1.)) else {
            let (circle, isometry) = golf_surfacing::circle_arc(&centre, &n, &from, &to, &near)?;
            return run(circle, isometry);
        };
        let minor = n.cross(major);
        // Along `major` the plane meets the cone at `s` where `s nu = ±(radius + slope s mu)`.
        let denominator = nu * nu - slope * slope * mu * mu;
        let middle = radius * slope * mu / denominator;
        let radii = (
            radius * nu / denominator,
            ((radius + slope * middle * mu).powi(2) - (middle * nu).powi(2)).sqrt(),
        );
        let (ellipse, isometry) = golf_surfacing::ellipse_arc(
            &(centre + major * middle),
            (&major, &minor),
            radii,
            &from,
            &to,
            &near,
        )?;
        run(ellipse, isometry)
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_PI_2;

    use golf_core::geometry::Umm;

    use super::*;

    fn cone() -> FilletCone {
        FilletCone::new([Point3::ZERO, Point3::new(0., 0., 10.)], [1., 3.])
            .expect("the radius changes slower than the centres move")
    }

    fn apex(cone: &FilletCone) -> Point3 {
        cone.origin - cone.axis * (cone.radius / real::tan(cone.half_angle))
    }

    /// The point where the cone's generator at angle `phi` round the axis from x meets `plane`.
    fn on_generator(cone: &FilletCone, phi: f64, plane: &Flat) -> Point3 {
        let (sin, cos) = real::sin_cos(cone.half_angle);
        let g = cone.axis * cos + Vector3::new(real::cos(phi), real::sin(phi), 0.) * sin;
        let apex = apex(cone);
        apex + g * ((plane.point - apex).dot(plane.normal) / g.dot(plane.normal))
    }

    #[test]
    fn a_slanted_plane_cuts_the_cone_in_an_ellipse_on_both() {
        let cone = cone();
        let plane = Flat {
            point: Point3::new(0., 0., 5.),
            normal: Vector3::new(1., 0., 3.).normalize(),
        };
        let [from, to, near] =
            [FRAC_PI_2, -FRAC_PI_2, 0.].map(|phi| on_generator(&cone, phi, &plane));
        let cut = cone
            .plane_arc(&plane, from, to, near)
            .expect("the plane cuts an ellipse");
        let apex = apex(&cone);
        let bound = rounding::of(rounding::size_of([apex, from, to, near]));
        for i in 0..=16 {
            let u = cut.from + (cut.to - cut.from) * f64::from(i) / 16.;
            let p = cut.curve.point(Umm(u));
            let height = (p - apex).dot(cone.axis);
            let off_axis = (p - apex - cone.axis * height).length();
            assert!(
                (off_axis - height * real::tan(cone.half_angle)).abs() <= bound,
                "{p:?} is off the cone"
            );
            assert!(
                (p - plane.point).dot(plane.normal).abs() <= bound,
                "{p:?} is off the plane"
            );
            assert!(p.x >= -bound, "the cut goes round the far side at {p:?}");
        }
    }

    #[test]
    fn a_radius_changing_as_fast_as_the_centres_move_has_no_cone() {
        assert_eq!(
            FilletCone::new([Point3::ZERO, Point3::new(0., 0., 2.)], [1., 3.]).map(|_| ()),
            Err(OpError::Invalid(
                "a varying fillet whose radius changes faster than its balls move"
            ))
        );
    }

    #[test]
    fn planes_that_cut_a_parabola_or_meet_the_axis_past_the_apex_are_refused() {
        let cone = cone();
        let (sin, cos) = real::sin_cos(cone.half_angle);
        let along_generator = Flat {
            point: Point3::new(5., 0., 5.),
            normal: Vector3::new(cos, 0., -sin),
        };
        let p = Point3::new(1., 0., 0.);
        assert_eq!(
            cone.plane_arc(&along_generator, p, p, p).map(|_| ()),
            Err(OpError::Unsupported(
                "a varying fillet whose end face cuts its cone in a parabola or hyperbola"
            ))
        );
        let past_apex = Flat {
            point: Point3::new(0., 0., -10.),
            normal: Vector3::Z,
        };
        assert_eq!(
            cone.plane_arc(&past_apex, p, p, p).map(|_| ()),
            Err(OpError::Unsupported(
                "a varying fillet whose end face meets its cone past the apex"
            ))
        );
    }
}
