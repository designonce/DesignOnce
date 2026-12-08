/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::isometry_from_axes;

/// The xy plane: `u` along x and `v` along y.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plane;

impl Plane {
    /// The plane through `origin` with normal `normal` and `u` along the part of `x_axis` in the
    /// plane, and the isometry that places it there.
    pub fn about(
        origin: Point3,
        normal: Vector3,
        x_axis: Vector3,
    ) -> Result<(Self, Isometry<3>), GeometryError> {
        Ok((Self, isometry_from_axes(origin, normal, x_axis)?))
    }

    /// The plane through `a`, `b` and `c`, with `u` from `a` towards `b` and the normal on the
    /// side the three points turn anticlockwise around, and the isometry that places it there.
    pub fn through(a: Point3, b: Point3, c: Point3) -> Result<(Self, Isometry<3>), GeometryError> {
        let normal = (b - a).cross(c - a);
        if normal == Vector3::ZERO {
            return Err(GeometryError::Collinear);
        }
        Self::about(a, normal, b - a)
    }
}
