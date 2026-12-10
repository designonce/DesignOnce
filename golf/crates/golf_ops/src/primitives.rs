/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Boxes, cylinders, cones, spheres and tori, made by extruding and revolving sketches. Each is
//! placed in its own frame: a box from the origin along the positive axes, a cylinder and a cone
//! about the z axis from z = 0, a sphere and a torus about the origin.

use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_core::geometry::Isometry;
use golf_core::geometry::isometry_from_axes;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

use crate::Axis;
use crate::OpError;
use crate::extrude;
use crate::revolve;

/// How far apart, in sketch units, curve ends can be and still join.
const JOIN: f64 = 1e-9;

fn region(sketch: &Sketch) -> Result<Region, OpError> {
    regions(&wires(sketch, JOIN)?)
        .into_iter()
        .next()
        .ok_or(OpError::Invalid("the profile bounds no region"))
}

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn positive(values: &[f64]) -> Result<(), OpError> {
    match values.iter().all(|v| v.is_finite() && *v > 0.) {
        true => Ok(()),
        false => Err(OpError::Invalid("sizes must be positive")),
    }
}

/// The plane through the z axis whose sketch x is the world's x and sketch y the world's z.
fn upright() -> Result<Isometry<3>, OpError> {
    Ok(isometry_from_axes(Point3::ZERO, -Vector3::Y, Vector3::X)?)
}

/// About the sketch's y axis, which [`upright`] puts on the world's z axis.
const UP: Axis = Axis {
    origin: Point2::new(0., 0.),
    direction: Vector2::new(0., 1.),
};

/// A sketch on the plane of its own coordinates, which the operation places.
fn sketch() -> Sketch {
    Sketch::new(SketchSurface::XY)
}

fn polygon(points: &[Point2]) -> Sketch {
    let mut s = sketch();
    s.polygon(points);
    s
}

/// A new box from the origin to `(x, y, z)`, in millimetres, and the record of the operation
/// that made it.
///
/// # Errors
///
/// [`OpError::Invalid`] when a size is not positive and finite.
pub fn cuboid(x: f64, y: f64, z: f64) -> Result<(Part, OperationRecord), OpError> {
    positive(&[x, y, z])?;
    let rectangle = region(&polygon(&[p(0., 0.), p(x, 0.), p(x, y), p(0., y)]))?;
    extrude(&rectangle, &Isometry3::IDENTITY, z)
}

/// A new cylinder of `radius` about the z axis, from z = 0 to `height`, in millimetres, and the
/// record of the operation that made it.
///
/// # Errors
///
/// [`OpError::Invalid`] when a size is not positive and finite.
pub fn cylinder(radius: f64, height: f64) -> Result<(Part, OperationRecord), OpError> {
    positive(&[radius, height])?;
    let mut disc = sketch();
    disc.circle(p(0., 0.), radius);
    let disc = region(&disc)?;
    extrude(&disc, &Isometry3::IDENTITY, height)
}

/// A cone or truncated cone of radius `bottom` at z = 0 and `top` at `height`. One end may be a
/// point: a radius within 1e-9 mm of zero.
///
/// # Errors
///
/// [`OpError::Invalid`] when `height` is not positive and finite, a radius is negative or not
/// finite, or neither radius is more than 1e-9 mm.
pub fn cone(bottom: f64, top: f64, height: f64) -> Result<(Part, OperationRecord), OpError> {
    positive(&[height])?;
    let radii = [bottom, top];
    if !(radii.iter().all(|r| (0. ..f64::INFINITY).contains(r)) && bottom.max(top) > JOIN) {
        return Err(OpError::Invalid(
            "a cone's radii must be finite, not negative and not both zero",
        ));
    }
    let rims = [p(bottom, 0.), p(top, height)]
        .into_iter()
        .filter(|c| c.x > JOIN);
    let corners: Vec<_> = [p(0., 0.)]
        .into_iter()
        .chain(rims)
        .chain([p(0., height)])
        .collect();
    revolve(&region(&polygon(&corners))?, &upright()?, UP, TAU)
}

/// A sphere about the origin.
///
/// # Errors
///
/// [`OpError::Invalid`] when `radius` is not positive and finite.
pub fn sphere(radius: f64) -> Result<(Part, OperationRecord), OpError> {
    positive(&[radius])?;
    let mut half = sketch();
    half.arc(p(0., 0.), p(0., -radius), PI)?;
    half.segment(p(0., radius), p(0., -radius));
    let half = region(&half)?;
    revolve(&half, &upright()?, UP, TAU)
}

/// A ring torus about the z axis through the origin.
///
/// # Errors
///
/// [`OpError::Invalid`] when a radius is not positive and finite, or `minor` is not less than
/// `major`.
pub fn torus(major: f64, minor: f64) -> Result<(Part, OperationRecord), OpError> {
    positive(&[major, minor])?;
    if minor >= major {
        return Err(OpError::Invalid("a torus's tube must not reach its axis"));
    }
    let mut tube = sketch();
    tube.circle(p(major, 0.), minor);
    let tube = region(&tube)?;
    revolve(&tube, &upright()?, UP, TAU)
}
