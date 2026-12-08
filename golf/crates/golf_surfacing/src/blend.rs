/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Ellipse;
use golf_core::geometry::Isometry;
use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::Matrix3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::SurfacingError;

/// How far, as a share of the tolerance, an ellipse's radii may differ for it to be taken as a
/// circle.
const SIMPLER: f64 = 0.1;

/// The solution of `m x = rhs`, or `None` where rounding could move it by more than `tolerance`.
fn solve(m: Matrix3, rhs: Vector3, tolerance: f64) -> Option<Vector3> {
    let det = m.determinant();
    if !det.is_finite() || det == 0. {
        return None;
    }
    let inverse = m.inverse();
    let x = inverse * rhs;
    let size = |m: &Matrix3| {
        (m.x_axis.length_squared() + m.y_axis.length_squared() + m.z_axis.length_squared()).sqrt()
    };
    // Solving moves the result by about the machine epsilon times the matrix's condition number
    // times the result's size.
    let rounding = f64::EPSILON * size(&m) * size(&inverse) * x.length();
    (rounding <= tolerance).then_some(x)
}

/// The point where the axis of the rolling ball of `radius` between the planes through `p` with
/// outward normals `n_a` and `n_b` meets the plane across the edge through `p`: inside the part for
/// a convex edge, outside it for a concave one. Faces so near parallel that rounding could move the
/// axis by more than `tolerance` are refused.
pub fn fillet_axis(
    p: &Point3,
    along: &Vector3,
    n_a: &Vector3,
    n_b: &Vector3,
    radius: f64,
    convex: bool,
    tolerance: f64,
) -> Result<Point3, SurfacingError> {
    let s = if convex { -radius } else { radius };
    let m = Matrix3::from_cols(*n_a, *n_b, *along).transpose();
    let x = solve(m, Vector3::new(s, s, 0.), tolerance)
        .ok_or(SurfacingError::Invalid("an edge between parallel faces"))?;
    Ok(*p + x)
}

/// The centre of the ball of `radius` touching the three planes through `p` with outward normals
/// `normals`: inside the part for a convex corner, outside it for a concave one. Planes so near
/// meeting in a line that rounding could move the centre by more than `tolerance` are refused.
pub fn corner_centre(
    p: &Point3,
    normals: [&Vector3; 3],
    radius: f64,
    convex: bool,
    tolerance: f64,
) -> Result<Point3, SurfacingError> {
    let s = if convex { -radius } else { radius };
    let m = Matrix3::from_cols(*normals[0], *normals[1], *normals[2]).transpose();
    let x = solve(m, Vector3::splat(s), tolerance).ok_or(SurfacingError::Invalid(
        "a corner of faces that do not meet in a point",
    ))?;
    Ok(*p + x)
}

/// Of the two ways round from `from` to `to`, by `angle` anticlockwise, the one whose middle, a
/// point `middle` gives for a turn, is nearer `near`, as the turn: positive anticlockwise.
fn way(angle: f64, middle: impl Fn(f64) -> Point3, near: &Point3) -> f64 {
    let ccw = angle.rem_euclid(TAU);
    let cw = ccw - TAU;
    match (middle(ccw / 2.) - near).length() <= (middle(cw / 2.) - near).length() {
        true => ccw,
        false => cw,
    }
}

/// The arc of the circle about `centre` in the plane across `normal`, from `from` to `to`, the way
/// round that passes nearer `near`, and the isometry that places it. `from` must lie in that plane,
/// and `to` on the circle apart from `from`.
pub fn circle_arc(
    centre: &Point3,
    normal: &Vector3,
    from: &Point3,
    to: &Point3,
    near: &Point3,
) -> Result<(Curve<Vector3>, Isometry<3>), SurfacingError> {
    let radius = (from - centre).length();
    let x = (from - centre)
        .try_normalize_over(f64::MIN_POSITIVE)
        .ok_or(SurfacingError::Invalid("an arc of no radius"))?;
    let y = normal
        .try_normalize_over(f64::MIN_POSITIVE)
        .ok_or(SurfacingError::Invalid("an arc's normal of no length"))?
        .cross(x)
        .try_normalize_over(f64::MIN_POSITIVE)
        .ok_or(SurfacingError::Invalid("an arc's normal along its radius"))?;
    let d = to - centre;
    let angle = real::atan2(d.dot(y), d.dot(x));
    let turn = way(
        angle,
        |t| centre + (x * real::cos(t) + y * real::sin(t)) * radius,
        near,
    );
    let (circle, isometry) = Circle::from_centre(centre, from, &y, radius * turn)?;
    Ok((Curve::Circle(circle), isometry))
}

/// The arc of the ellipse about `centre` with radii `radii` along `major` and `minor`, from `from`
/// to `to`, the way round that passes nearer `near`, and the isometry that places it. `from` and
/// `to` must be apart on the ellipse.
pub fn ellipse_arc(
    centre: &Point3,
    (major, minor): (&Vector3, &Vector3),
    radii: (f64, f64),
    from: &Point3,
    to: &Point3,
    near: &Point3,
) -> Result<(Curve<Vector3>, Isometry<3>), SurfacingError> {
    let angle = |p: &Point3| {
        let d = p - centre;
        real::atan2(d.dot(*minor) / radii.1, d.dot(*major) / radii.0)
    };
    let (start, end) = (angle(from), angle(to));
    let at = |t: f64| centre + major * (radii.0 * real::cos(t)) + minor * (radii.1 * real::sin(t));
    let turn = way(end - start, |t| at(start + t), near);
    let scale = (radii.0 + radii.1) / 2.;
    let (ellipse, isometry) =
        Ellipse::from_centre(centre, major, minor, radii, start, turn * scale)?;
    Ok((Curve::Ellipse(ellipse), isometry))
}

/// A line through `point` along `direction`, or a plane through `point` across it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Through {
    /// A point on the line or plane.
    pub point: Point3,
    /// The line's direction, or the plane's normal.
    pub direction: Vector3,
}

/// Where `plane` cuts the cylinder of `radius` about `axis`: the arc from `from` to `to`, both on
/// both, the way round that passes nearer `near`, with how far it is from the cut. A circle where
/// the ellipse's radii differ by no more than a tenth of `tolerance`, an ellipse otherwise.
pub fn cylinder_plane_arc(
    axis: &Through,
    radius: f64,
    plane: &Through,
    [from, to]: [&Point3; 2],
    near: &Point3,
    tolerance: f64,
) -> Result<(Curve<Vector3>, Isometry<3>, Error), SurfacingError> {
    let (c, q) = (&axis.point, &plane.point);
    let a = axis
        .direction
        .try_normalize_over(f64::MIN_POSITIVE)
        .ok_or(SurfacingError::Invalid("a cylinder's axis of no length"))?;
    let n = plane
        .direction
        .try_normalize_over(f64::MIN_POSITIVE)
        .ok_or(SurfacingError::Invalid("a plane's normal of no length"))?;
    let along = a.dot(n);
    if along.abs() <= f64::MIN_POSITIVE {
        return Err(SurfacingError::Invalid("a plane along a cylinder's axis"));
    }
    let centre = c + a * ((q - c).dot(n) / along);
    // Both the ellipse and a circle about its centre through `from` lie between its radii. Square
    // to the axis, `along` can round to just over 1.
    let apart = (radius / along.abs() - radius).max(0.);
    if apart <= SIMPLER * tolerance {
        let (circle, isometry) = circle_arc(&centre, &n, from, to, near)?;
        return Ok((circle, isometry, Error::proven(apart)));
    }
    let minor = a.cross(n).normalize();
    let major = n.cross(minor).normalize();
    let (ellipse, isometry) = ellipse_arc(
        &centre,
        (&major, &minor),
        (radius / along.abs(), radius),
        from,
        to,
        near,
    )?;
    Ok((ellipse, isometry, Error::ZERO))
}
