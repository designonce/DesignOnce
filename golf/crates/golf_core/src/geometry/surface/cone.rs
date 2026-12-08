/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::TAU;

use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::ProjectError;
use crate::geometry::UVmm;
use crate::geometry::isometry_from_axes;

/// A cone about z, with radius `radius + v tan(half_angle)` at height `v` along z. `u` is the
/// angle from x times [`Self::u_scale`]: length round the circle at `v = 0`, or the angle in
/// radians where that circle is a point. The surface stops at the apex.
#[derive(Clone, Copy, Debug)]
pub struct Cone {
    /// The radius at `v = 0`, which is negative where `v = 0` is past the apex.
    radius: f64,
    half_angle: f64,
    /// `tan(half_angle)`, the change of radius per unit of height.
    slope: f64,
}

impl Cone {
    /// The cone with `radius`, in millimetres, at `v = 0` and `half_angle`, in radians, between z
    /// and the surface; a negative half angle narrows along z.\n\n# Errors\n\n-
    /// [`GeometryError::Radius`]: `radius` is not finite.\n- [`GeometryError::HalfAngle`]:
    /// `half_angle` is not finite, or not less than a right angle either way.\n-
    /// [`GeometryError::FlatCone`]: `half_angle` is zero and `radius` is not positive.
    pub fn new(radius: f64, half_angle: f64) -> Result<Self, GeometryError> {
        if !radius.is_finite() {
            return Err(GeometryError::Radius(radius));
        }
        if !half_angle.is_finite() || half_angle.abs() >= FRAC_PI_2 {
            return Err(GeometryError::HalfAngle(half_angle));
        }
        if half_angle == 0. && radius <= 0. {
            return Err(GeometryError::FlatCone(radius));
        }
        Ok(Self {
            radius,
            half_angle,
            slope: real::tan(half_angle),
        })
    }

    /// The cone about the axis through `origin` along `axis`, with radius `radius` at `origin`
    /// and `u` measured from the part of `x_axis` across the axis, and the isometry that places it
    /// there.
    pub fn about(
        origin: Point3,
        axis: Vector3,
        x_axis: Vector3,
        radius: f64,
        half_angle: f64,
    ) -> Result<(Self, Isometry<3>), GeometryError> {
        Ok((
            Self::new(radius, half_angle)?,
            isometry_from_axes(origin, axis, x_axis)?,
        ))
    }

    /// The cone with its apex at `apex`, widening along `axis`, with `u` measured from the part of
    /// `x_axis` across the axis, and the isometry that places it there.
    pub fn from_apex(
        apex: Point3,
        axis: Vector3,
        x_axis: Vector3,
        half_angle: f64,
    ) -> Result<(Self, Isometry<3>), GeometryError> {
        Self::about(apex, axis, x_axis, 0., half_angle.abs())
    }

    /// The radius at `v = 0`, in millimetres: negative where `v = 0` is past the apex.
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// The angle between z and the surface, in radians: negative where the cone narrows along z.
    pub fn half_angle(&self) -> f64 {
        self.half_angle
    }

    /// `u` per radian: the radius at `v = 0`, or 1 where that radius is zero.
    pub fn u_scale(&self) -> f64 {
        match self.radius == 0. {
            true => 1.,
            false => self.radius.abs(),
        }
    }

    /// The span of `u` once round the axis: `u` repeats after it.
    pub fn u_period(&self) -> f64 {
        TAU * self.u_scale()
    }

    /// The height of the apex, or `None` for a zero half angle.
    pub fn apex(&self) -> Option<f64> {
        (self.slope != 0.).then(|| -self.radius / self.slope)
    }

    /// `tan(half_angle)`, the change of radius per unit of height.
    pub(in crate::geometry) fn slope(&self) -> f64 {
        self.slope
    }

    fn radius_at_v(&self, v: f64) -> f64 {
        self.radius + v * self.slope
    }

    /// The point at `uv`.
    pub fn point(&self, uv: UVmm) -> Point3 {
        let rho = self.radius_at_v(uv.v());
        let (sin, cos) = real::sin_cos(uv.u() / self.u_scale());
        Point3::new(rho * cos, rho * sin, uv.v())
    }

    /// The derivatives of the point by `u` and by `v` at `uv`.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.point_and_derivatives(uv).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        let (rho, slope, scale) = (self.radius_at_v(uv.v()), self.slope, self.u_scale());
        let (sin, cos) = real::sin_cos(uv.u() / scale);
        (
            Point3::new(rho * cos, rho * sin, uv.v()),
            [
                Vector3::new(-rho * sin / scale, rho * cos / scale, 0.),
                Vector3::new(slope * cos, slope * sin, 1.),
            ],
        )
    }

    /// A point beyond the apex projects to the apex. On the axis, and at the apex, every `u` is
    /// equally near, so the hint's `u` is kept.
    pub(super) fn project(&self, p: &Point3, hint: Option<UVmm>) -> Result<UVmm, ProjectError> {
        let (rho, slope) = (p.truncate().length(), self.slope);
        let along = ((rho - self.radius) * slope + p.z) / (1. + slope * slope);
        let v = match self.apex() {
            Some(apex) if self.half_angle > 0. => along.max(apex),
            Some(apex) => along.min(apex),
            None => along,
        };
        let size = rounding::size_of([*p]).max(self.radius.abs());
        let at_apex = self.apex().filter(|apex| {
            apex.is_finite() && (v - apex).abs() <= rounding::of(size.max(apex.abs()))
        });
        let u = match rho <= rounding::of(size) || at_apex.is_some() {
            true => hint.ok_or(ProjectError::Ambiguous)?.u(),
            false => real::atan2(p.y, p.x) * self.u_scale(),
        };
        Ok(UVmm::new(u, at_apex.unwrap_or(v)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Surface;

    #[test]
    fn projection_snaps_height_only_within_rounding_of_the_apex() {
        let cone = Cone::new(0., core::f64::consts::FRAC_PI_4).expect("cone at the origin");
        let slope = cone.slope();
        let surface = Surface::Cone(cone);
        let radius = 0.001;
        let bound = rounding::of(radius);
        let project = |height| {
            let z = height * (1. + slope * slope) - radius * slope;
            surface.project(&Point3::new(radius, 0., z), Some(UVmm::new(1., 0.)))
        };
        assert_eq!(project(0.5 * bound), Ok(UVmm::new(1., 0.)));
        assert_eq!(project(1.5 * bound).map(|uv| uv.u()), Ok(0.));
    }

    #[test]
    fn projection_resolves_longitude_beyond_axis_rounding() {
        let surface = Surface::Cone(Cone::new(0., 0.5).expect("cone with its apex at the origin"));
        let bound = rounding::of(0.001);
        let project = |x| {
            surface
                .project(&Point3::new(x, 0., 0.001), None)
                .map(|uv| uv.u())
        };
        assert_eq!(project(bound * 0.5), Err(ProjectError::Ambiguous));
        assert_eq!(project(bound * 1.5), Ok(0.));
    }
}
