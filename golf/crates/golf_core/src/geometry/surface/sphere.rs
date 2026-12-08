/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::ProjectError;
use crate::geometry::UVmm;
use crate::geometry::error::positive_radius;
use crate::geometry::isometry_from_axes;

/// A sphere about the origin, with poles on z. `u` is the longitude from x and `v` the latitude,
/// each times the radius.
#[derive(Clone, Copy, Debug)]
pub struct Sphere {
    radius: f64,
}

impl Sphere {
    /// The sphere of `radius`, in millimetres. A radius that is not positive and finite is
    /// [`GeometryError::Radius`].
    pub fn new(radius: f64) -> Result<Self, GeometryError> {
        Ok(Self {
            radius: positive_radius(radius)?,
        })
    }

    /// The sphere of `radius` about `centre`, with its poles along z, and the isometry that
    /// places it there.
    pub fn at(centre: Point3, radius: f64) -> Result<(Self, Isometry<3>), GeometryError> {
        Ok((
            Self::new(radius)?,
            Isometry3::translation(centre.x, centre.y, centre.z),
        ))
    }

    /// The sphere of `radius` about `centre`, with its poles along `axis` and `u` measured from the
    /// part of `x_axis` across it, and the isometry that places it there.
    pub fn about(
        centre: Point3,
        axis: Vector3,
        x_axis: Vector3,
        radius: f64,
    ) -> Result<(Self, Isometry<3>), GeometryError> {
        Ok((
            Self::new(radius)?,
            isometry_from_axes(centre, axis, x_axis)?,
        ))
    }

    /// The radius, in millimetres.
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// The length round the equator, in millimetres: `u` repeats after it.
    pub fn u_period(&self) -> f64 {
        TAU * self.radius
    }

    /// The point at `uv`.
    pub fn point(&self, uv: UVmm) -> Point3 {
        let r = self.radius;
        let (sin_u, cos_u) = real::sin_cos(uv.u() / r);
        let (sin_v, cos_v) = real::sin_cos(uv.v() / r);
        Point3::new(r * cos_v * cos_u, r * cos_v * sin_u, r * sin_v)
    }

    /// The derivatives of the point by `u` and by `v` at `uv`.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.point_and_derivatives(uv).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        let r = self.radius;
        let (sin_u, cos_u) = real::sin_cos(uv.u() / r);
        let (sin_v, cos_v) = real::sin_cos(uv.v() / r);
        (
            Point3::new(r * cos_v * cos_u, r * cos_v * sin_u, r * sin_v),
            [
                Vector3::new(-cos_v * sin_u, cos_v * cos_u, 0.),
                Vector3::new(-sin_v * cos_u, -sin_v * sin_u, cos_v),
            ],
        )
    }

    /// At the centre every point is equally near, so the hint is kept. On the axis through the
    /// poles every `u` is equally near, so the hint's `u` is kept.
    pub(super) fn project(&self, p: &Point3, hint: Option<UVmm>) -> Result<UVmm, ProjectError> {
        let distance = p.length();
        if distance == 0. {
            return hint.ok_or(ProjectError::Ambiguous);
        }
        let v = real::asin((p.z / distance).clamp(-1., 1.)) * self.radius;
        let u =
            match p.truncate().length() <= rounding::of(rounding::size_of([*p]).max(self.radius)) {
                true => hint.ok_or(ProjectError::Ambiguous)?.u(),
                false => real::atan2(p.y, p.x) * self.radius,
            };
        Ok(UVmm::new(u, v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Surface;

    #[test]
    fn projection_resolves_longitude_beyond_axis_rounding() {
        let surface = Surface::Sphere(Sphere::new(1.).expect("positive radius"));
        let bound = rounding::of(1.0);
        let project = |x| {
            surface
                .project(&Point3::new(x, 0., 0.25), None)
                .map(|uv| uv.u())
        };
        assert_eq!(project(bound * 0.5), Err(ProjectError::Ambiguous));
        assert_eq!(project(bound * 1.5), Ok(0.));
    }
}
