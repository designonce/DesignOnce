/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The vector area of a closed polygon or of a loop of curves: its direction is the normal about
//! which the loop runs anticlockwise, and its length the area the loop encloses where it is flat.

use golf_spaces::Isometry;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::geometry::Curve;
use crate::geometry::Umm;

/// The vector area of the closed polygon through `points` in order, by Newell's method.
pub fn polygon_area(points: &[Point3]) -> Vector3 {
    let Some(&first) = points.first() else {
        return Vector3::ZERO;
    };
    // About the first point, so that the products do not grow with the distance from the origin.
    let at = |i: usize| points[i % points.len()] - first;
    (0..points.len())
        .map(|i| at(i).cross(at(i + 1)))
        .fold(Vector3::ZERO, |sum, v| sum + v)
        / 2.
}

/// The vector area of the loop of `curves` in order, each placed by its isometry and run
/// backwards where its flag is true, with a straight segment from each curve's end to the next
/// one's start, and from the last curve's end to the first one's start. Each curve's part is its
/// [`Curve::swept_area`].
pub fn loop_area<'a>(
    curves: impl IntoIterator<Item = (&'a Curve<Vector3>, &'a Isometry<3>, bool)>,
) -> Vector3 {
    let mut area = Vector3::ZERO;
    // The first curve's start and the last one's end, in the body.
    let mut ends: Option<(Point3, Point3)> = None;
    for (curve, isometry, reversed) in curves {
        let (start, end) = (curve.point(Umm(0.)), curve.point(Umm(curve.span())));
        let origin = *isometry * Point3::ZERO;
        // About the body's origin, the curve also sweeps the triangle of that origin and its
        // ends' offsets by the translation.
        let swept = isometry.rotation * curve.swept_area()
            + origin.cross(isometry.rotation * (end - start)) / 2.;
        let (start, end) = (*isometry * start, *isometry * end);
        let (swept, start, end) = match reversed {
            true => (-swept, end, start),
            false => (swept, start, end),
        };
        area += swept;
        ends = match ends {
            None => Some((start, end)),
            Some((first, last)) => {
                area += last.cross(start) / 2.;
                Some((first, end))
            }
        };
    }
    if let Some((first, last)) = ends {
        area += last.cross(first) / 2.;
    }
    area
}
