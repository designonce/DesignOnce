/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Isometries that place shapes, and building them from axes.

use golf_spaces::Coords;
pub use golf_spaces::Isometry;
use golf_spaces::Isometry3;
use golf_spaces::Matrix3;
use golf_spaces::Point3;
use golf_spaces::Pose;
use golf_spaces::Rotate;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use nalgebra::DMatrix;

use crate::geometry::GeometryError;

/// The isometry that takes z to `z_axis`, x to the part of `x_axis` perpendicular to it, and the
/// origin to `origin`.
pub fn isometry_from_axes(
    origin: Point3,
    z_axis: Vector3,
    x_axis: Vector3,
) -> Result<Isometry<3>, GeometryError> {
    let z = z_axis
        .try_normalize_over(f64::MIN_POSITIVE)
        .ok_or(GeometryError::ZeroAxis)?;
    if x_axis == Vector3::ZERO {
        return Err(GeometryError::ZeroAxis);
    }
    let x = (x_axis - z * z.dot(x_axis))
        .try_normalize_over(rounding::of(x_axis.length()))
        .ok_or(GeometryError::ParallelAxes)?;
    let rotation = Rotation3::from_mat3(&Matrix3::from_cols(x, z.cross(x), z));
    Ok(Isometry3::from_parts(origin, rotation))
}

/// An isometry that takes the origin to `origin`, the first axis to `x`, and, with `towards`,
/// the second axis to the part of `towards` perpendicular to `x`. The other axes go wherever
/// completes the rotation.
///
/// In 2D no rotation can take the second axis to a direction clockwise of the first, so there it
/// goes the opposite way and the second value is `-1`. Otherwise it is `1`.
pub(in crate::geometry) fn placed_towards<V: Coords>(
    origin: &V,
    x: &V,
    towards: Option<&V>,
) -> Result<(V::Isometry, f64), GeometryError> {
    let first = x
        .try_normalize_over(f64::MIN_POSITIVE)
        .ok_or(GeometryError::ZeroAxis)?;
    let mut axes = vec![first];
    if let Some(towards) = towards {
        let second = (*towards - first * first.dot(*towards))
            .try_normalize_over(rounding::of(towards.length()))
            .ok_or(GeometryError::ParallelAxes)?;
        axes.push(second);
    }
    let given = axes.len();
    // Complete the axes from whichever coordinate axis is furthest from those so far.
    while axes.len() < V::DIM {
        let rest = |i: usize| {
            axes.iter()
                .fold(V::from_fn(|j| f64::from(u8::from(i == j))), |v, a| {
                    v - *a * a.dot(v)
                })
        };
        let next = (0..V::DIM)
            .map(rest)
            .max_by(|a, b| a.length().total_cmp(&b.length()))
            .ok_or(GeometryError::ZeroAxis)?;
        axes.push(next.normalize());
    }
    let mut turn = 1.;
    if DMatrix::from_fn(V::DIM, V::DIM, |i, j| axes[j][i]).determinant() < 0. {
        match (V::DIM > given, given) {
            (true, _) => axes[V::DIM - 1] = -axes[V::DIM - 1],
            (false, 2) => {
                axes[1] = -axes[1];
                turn = -1.;
            }
            (false, _) => return Err(GeometryError::Reversed),
        }
    }
    Ok((
        V::Isometry::from_parts(*origin, V::Rotation::from_columns(&axes)),
        turn,
    ))
}

mod hermite;
mod shifted;
pub(in crate::geometry) mod sweep;

pub use hermite::FrameIntervalBounds;
pub use hermite::HermiteFrame;
pub use sweep::FrameBounds;
pub use sweep::FrameDerivatives;
pub use sweep::FrameMode;
pub use sweep::SweepFrame;
