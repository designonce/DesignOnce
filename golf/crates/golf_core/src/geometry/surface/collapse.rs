/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::Cylinder;
use super::Surface;

/// The share of a tolerance a collapse to a simpler kind may use.
const SHARE: f64 = 0.1;

impl Surface {
    /// A simpler kind of surface within a tenth of `tolerance` of this one over the heights
    /// `v_range`: a cone so steep it is a cylinder. With how far apart the two are.
    /// Its `v` is height rather than length along the cone, so pcurves must be made again.
    pub fn collapsed(&self, tolerance: f64, v_range: (f64, f64)) -> Option<(Surface, f64)> {
        match self {
            Surface::Cone(c) => {
                // The radius changes by `v·tan(half angle)`, measured from `v = 0`.
                let tan = c.slope();
                let furthest = v_range.0.abs().max(v_range.1.abs());
                let apart = (furthest * tan).abs();
                (apart <= SHARE * tolerance && c.radius() > 0.).then(|| {
                    Cylinder::new(c.radius())
                        .ok()
                        .map(|cyl| (Surface::Cylinder(cyl), apart))
                })?
            }
            _ => None,
        }
    }
}
