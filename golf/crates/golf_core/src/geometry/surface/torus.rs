/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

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

/// A ring torus about z. `u` is the angle about z from x times the major radius, and `v` the
/// angle around the tube from its outermost point times the minor radius.
#[derive(Clone, Copy, Debug)]
pub struct Torus {
    major_radius: f64,
    minor_radius: f64,
}

impl Torus {
    /// The minor radius must be less than the major radius.
    pub fn new(major_radius: f64, minor_radius: f64) -> Result<Self, GeometryError> {
        let (major, minor) = (
            positive_radius(major_radius)?,
            positive_radius(minor_radius)?,
        );
        match major > minor {
            true => Ok(Self {
                major_radius,
                minor_radius,
            }),
            false => Err(GeometryError::TorusRadii { major, minor }),
        }
    }

    /// The torus about the axis through `centre` along `axis`, with `u` measured from the part of
    /// `x_axis` across the axis, and the isometry that places it there.
    pub fn about(
        centre: Point3,
        axis: Vector3,
        x_axis: Vector3,
        major_radius: f64,
        minor_radius: f64,
    ) -> Result<(Self, Isometry<3>), GeometryError> {
        Ok((
            Self::new(major_radius, minor_radius)?,
            isometry_from_axes(centre, axis, x_axis)?,
        ))
    }

    /// The distance from z to the middle of the tube, in millimetres.
    pub fn major_radius(&self) -> f64 {
        self.major_radius
    }

    /// The radius of the tube, in millimetres.
    pub fn minor_radius(&self) -> f64 {
        self.minor_radius
    }

    /// The lengths after which `u` and `v` repeat, in millimetres: round the middle of the tube,
    /// and round the tube.
    pub fn periods(&self) -> [Option<f64>; 2] {
        [Some(TAU * self.major_radius), Some(TAU * self.minor_radius)]
    }

    /// The point at `uv`.
    pub fn point(&self, uv: UVmm) -> Point3 {
        let (big, small) = (self.major_radius, self.minor_radius);
        let (sin_u, cos_u) = real::sin_cos(uv.u() / big);
        let (sin_v, cos_v) = real::sin_cos(uv.v() / small);
        let rho = big + small * cos_v;
        Point3::new(rho * cos_u, rho * sin_u, small * sin_v)
    }

    /// The derivatives of the point by `u` and by `v` at `uv`.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.point_and_derivatives(uv).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        let (big, small) = (self.major_radius, self.minor_radius);
        let (sin_u, cos_u) = real::sin_cos(uv.u() / big);
        let (sin_v, cos_v) = real::sin_cos(uv.v() / small);
        let rho = big + small * cos_v;
        (
            Point3::new(rho * cos_u, rho * sin_u, small * sin_v),
            [
                Vector3::new(-rho * sin_u / big, rho * cos_u / big, 0.),
                Vector3::new(-sin_v * cos_u, -sin_v * sin_u, cos_v),
            ],
        )
    }

    /// On the axis every `u` is equally near, so the hint's `u` is kept. On the circle through the
    /// middle of the tube every `v` is, so the hint's `v` is kept.
    pub(super) fn project(&self, p: &Point3, hint: Option<UVmm>) -> Result<UVmm, ProjectError> {
        let rho = p.truncate().length();
        let tolerance = rounding::of(rounding::size_of([*p]).max(self.major_radius));
        let u = match rho <= tolerance {
            true => hint.ok_or(ProjectError::Ambiguous)?.u(),
            false => real::atan2(p.y, p.x) * self.major_radius,
        };
        let (across, up) = (rho - self.major_radius, p.z);
        let v = match real::hypot(across, up) <= tolerance {
            true => hint.ok_or(ProjectError::Ambiguous)?.v(),
            false => real::atan2(up, across) * self.minor_radius,
        };
        Ok(UVmm::new(u, v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Surface;

    #[test]
    fn projection_resolves_latitude_beyond_tube_centre_rounding() {
        let torus = Surface::Torus(Torus::new(2., 1.).expect("ring torus"));
        let bound = rounding::of(2.);
        let project = |z| {
            torus
                .project(&Point3::new(2., 0., z), None)
                .map(|uv| uv.v())
        };
        assert_eq!(project(bound * 0.5), Err(ProjectError::Ambiguous));
        assert_eq!(project(bound * 1.5), Ok(core::f64::consts::FRAC_PI_2));
    }

    #[test]
    fn projection_resolves_longitude_beyond_axis_rounding() {
        let surface = Surface::Torus(Torus::new(2., 1.).expect("ring torus"));
        let bound = rounding::of(2.0);
        let project = |x| {
            surface
                .project(&Point3::new(x, 0., 2.0), None)
                .map(|uv| uv.u())
        };
        assert_eq!(project(bound * 0.5), Err(ProjectError::Ambiguous));
        assert_eq!(project(bound * 1.5), Ok(0.));
    }
}
