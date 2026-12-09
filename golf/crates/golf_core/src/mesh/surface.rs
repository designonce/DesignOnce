/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A face's surface as the mesher reads it, placed in its owner's frame.

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::geometry::PlacedOwnerRef;
use crate::geometry::Surface;
use crate::geometry::UVmm;

/// The point at `uv`, in the owner's frame.
pub(in crate::mesh) fn point(surface: PlacedOwnerRef<'_, Surface>, uv: Point2) -> Point3 {
    surface.isometry * surface.geometry.point(UVmm(uv))
}

/// The unit normal at `uv`, in the owner's frame; `None` where the derivatives' cross product has
/// no length, as at a pole.
pub(in crate::mesh) fn unit_normal(
    surface: PlacedOwnerRef<'_, Surface>,
    uv: Point2,
) -> Option<Vector3> {
    let [su, sv] = surface.geometry.derivatives(UVmm(uv));
    let n = su.cross(sv).try_normalize_over(f64::MIN_POSITIVE)?;
    Some(surface.isometry.rotation() * n)
}
