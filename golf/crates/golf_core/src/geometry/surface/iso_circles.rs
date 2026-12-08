/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Whether a NURBS surface's iso curves along one parameter are circles about one axis.

use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::NurbsSurface;
use crate::geometry::Axis;
use crate::geometry::Curve;

/// How many equal steps each knot span is sampled at for its iso curves.
const STEPS_PER_SPAN: usize = 4;

impl NurbsSurface {
    /// The axis that the iso curves at fixed values of parameter `fixed` (0 for `u`, 1 for `v`)
    /// are circles or circular arcs about, within `tolerance`: centred on it and in planes square
    /// to it. The iso curves are those at each knot and at 3 points in each knot span, each
    /// recognised by [`Curve::recognised`] with `tolerance`; one whose control points are all
    /// within `tolerance` of its first is a point and is passed over. The axis passes through the
    /// centre of the first circle. `None` where an iso curve is not such a circle, or all are
    /// points.
    pub fn iso_circle_axis(&self, fixed: usize, tolerance: f64) -> Option<Axis> {
        let nurbs = self.nurbs();
        let knots = match fixed {
            0 => nurbs.u_knots(),
            _ => nurbs.v_knots(),
        };
        let breaks = knots.breakpoints().collect::<Vec<_>>();
        let values = breaks
            .windows(2)
            .flat_map(|w| {
                (0..STEPS_PER_SPAN)
                    .map(move |i| w[0] + (w[1] - w[0]) * i as f64 / STEPS_PER_SPAN as f64)
            })
            .chain(breaks.last().copied());
        let circles = values.filter_map(|at| {
            let iso = match fixed {
                0 => nurbs.isocurve_u(at),
                _ => nurbs.isocurve_v(at),
            };
            let first = iso.control_points().next()?;
            let point = iso
                .control_points()
                .all(|p| (p - first).length() <= tolerance);
            (!point).then(|| circle(iso, tolerance))
        });
        let mut axis = None;
        for found in circles {
            let (centre, normal, radius) = found?;
            match axis {
                None => axis = Some(Axis::new(centre, normal).ok()?),
                Some(axis) => {
                    let tilt = axis.direction().cross(normal.normalize()).length();
                    if axis.distance_to(centre) > tolerance || radius * tilt > tolerance {
                        return None;
                    }
                }
            }
        }
        axis
    }
}

/// The centre, the normal of the plane and the radius of the circle `iso` is within `tolerance`;
/// `None` where it is not one.
fn circle(
    iso: crate::nurbs::NurbsCurve<Vector3>,
    tolerance: f64,
) -> Option<(Point3, Vector3, f64)> {
    match Curve::<Vector3>::recognised(iso, tolerance).ok()? {
        (Curve::Circle(c), isometry, _) => Some((
            isometry.transform_point(Point3::ZERO),
            isometry.transform_vector(Vector3::Z),
            c.radius(),
        )),
        _ => None,
    }
}
