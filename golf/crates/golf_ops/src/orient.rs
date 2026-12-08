/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which way round a face and its loops run, found from the solid's outward direction.

use std::sync::Arc;

use golf_core::geometry::Isometry;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::ProjectError;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::Coedge;
use golf_sketch::WireCurve;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

pub(crate) fn plane(isometry: golf_spaces::Rigid<Isometry<3>>) -> Arc<Placed<Surface>> {
    Arc::new(Placed::new(Surface::Plane(Plane), isometry))
}

/// Whether the surface's normal near `at` points along `out`, or the error where `at` cannot be
/// placed on the surface.
pub(crate) fn same_sense(
    surface: &Placed<Surface>,
    at: Point3,
    out: Vector3,
) -> Result<bool, ProjectError> {
    Ok(surface.normal_at(at)?.dot(out) > 0.)
}

/// The most a unit vector's x may be for it to be crossed with the x axis in [`any_square`]; past
/// it, the y axis is used.
const NEAR_X: f64 = 0.9;

/// A unit vector square to unit `v`, the same for the same `v`.
pub(crate) fn any_square(v: Vector3) -> Vector3 {
    let other = match v.x.abs() < NEAR_X {
        true => Vector3::X,
        false => Vector3::Y,
    };
    v.cross(other).normalize()
}

/// The point halfway along a profile curve, in its plane's coordinates, and the direction out of
/// the solid there, which is to the curve's left about the plane's normal.
pub(crate) fn out_of_profile(
    plane: golf_spaces::Rigid<Isometry<3>>,
    c: &WireCurve,
) -> (Point2, Vector3) {
    let span = c.pcurve.span();
    let middle = c.pcurve.point(Umm(span / 2.)).0;
    let tangent = c.pcurve.tangent(Umm(span / 2.)) * if c.reversed { -1. } else { 1. };
    let normal = plane.rotation() * Vector3::Z;
    let out = (plane.rotation() * Vector3::new(tangent.x, tangent.y, 0.)).cross(normal);
    (middle, out)
}

/// The loop run the other way.
pub(crate) fn reversed<L>(l: Vec<Coedge<L>>) -> Vec<Coedge<L>> {
    l.into_iter().rev().map(Coedge::flipped).collect()
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Cylinder;

    use super::*;

    #[test]
    fn a_point_that_cannot_be_placed_on_the_surface_gives_no_sense() {
        let cylinder = Placed::new(
            Surface::Cylinder(Cylinder::new(1.).expect("a radius of 1 is valid")),
            golf_spaces::Rigid::IDENTITY,
        );
        assert_eq!(
            same_sense(&cylinder, Point3::new(1., 0., 0.), Vector3::X),
            Ok(true)
        );
        // Every point of the circle round it is equally near a point on the axis.
        assert_eq!(
            same_sense(&cylinder, Point3::ZERO, Vector3::X),
            Err(ProjectError::Ambiguous)
        );
    }
}
