/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Planes, the lines and points where they meet, and runs of straight curve, for operations on
//! parts made of planes.

use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_surfacing::Through;

use crate::OpError;
use crate::assemble::Run;

/// A face's plane: a point on it and its outward normal.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Flat {
    pub point: Point3,
    pub normal: Vector3,
}

impl Flat {
    pub fn through(&self) -> Through {
        Through {
            point: self.point,
            direction: self.normal,
        }
    }
}

pub(crate) fn flat(part: &Part, f: FaceKey) -> Option<Flat> {
    let rec = part.face_record(f).ok()?;
    let s = rec.surface_local();
    if !matches!(*s.as_geometry(), Surface::Plane(_)) {
        return None;
    }
    let n = s.isometry.rotation() * Vector3::Z;
    Some(Flat {
        point: s.isometry * Point3::ZERO,
        normal: if rec.same_sense() { n } else { -n },
    })
}

pub(crate) fn is_line(part: &Part, e: EdgeKey) -> bool {
    part.edge_record(e)
        .ok()
        .and_then(|rec| rec.curve_local().as_free())
        .is_some_and(|(c, _)| matches!(c.as_ref(), Curve::Line(_)))
}

/// The point where two lines in one plane meet.
pub(crate) fn meet(
    (p, d): (Point3, Vector3),
    (q, e): (Point3, Vector3),
) -> Result<Point3, OpError> {
    let across = d.cross(e);
    if across.length_squared() <= 1e-24 {
        return Err(OpError::Unsupported(
            "a corner between edges along one line",
        ));
    }
    let s = (q - p).cross(e).dot(across) / across.length_squared();
    Ok(p + d * s)
}

/// Where the line through `p` along `d` meets the plane.
pub(crate) fn pierce((p, d): (Point3, Vector3), plane: &Flat) -> Result<Point3, OpError> {
    let along = d.dot(plane.normal);
    if along.abs() <= 1e-12 {
        return Err(OpError::Unsupported(
            "a blend running along a face it ends on",
        ));
    }
    Ok(p + d * ((plane.point - p).dot(plane.normal) / along))
}

/// Refuses a straight edge that ran along `before` and whose moved ends `from` and `to` make it run
/// the other way, or no more than `tolerance` along it: faces moved past an edge between them, or
/// onto it.
pub(crate) fn check_ahead(
    before: Vector3,
    from: Point3,
    to: Point3,
    tolerance: f64,
) -> Result<(), OpError> {
    match (to - from).dot(before) > tolerance * before.length() {
        true => Ok(()),
        false => Err(OpError::Invalid("faces moved past an edge between them")),
    }
}

pub(crate) fn segment(a: Point3, b: Point3) -> Result<Run, OpError> {
    let (line, isometry) = Line::between(&a, &b)?;
    run(Curve::Line(line), isometry)
}

pub(crate) fn run(curve: Curve<Vector3>, isometry: Isometry<3>) -> Result<Run, OpError> {
    let span = curve.span();
    Ok(Run {
        curve: Arc::new(SpaceCurve::free(curve, golf_spaces::Rigid::new(isometry)?)),
        from: 0.,
        to: span,
        pcurve: None,
        source: None,
    })
}

#[cfg(test)]
mod tests {
    use golf_core::part::BASE_TOLERANCE;

    use super::*;

    #[test]
    fn an_edge_moved_to_no_more_than_the_tolerance_along_it_is_refused() {
        let before = Vector3::new(2., 0., 0.);
        let from = Point3::new(1e6, 5., 0.);
        let to = |length: f64| from + Vector3::new(length, 1., 0.);
        let refused = Err(OpError::Invalid("faces moved past an edge between them"));
        let check = |length: f64| check_ahead(before, from, to(length), BASE_TOLERANCE);
        assert_eq!(check(-1.), refused);
        assert_eq!(check(BASE_TOLERANCE / 2.), refused);
        assert_eq!(check(2. * BASE_TOLERANCE), Ok(()));
    }
}
