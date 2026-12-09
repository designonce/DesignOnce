/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use crate::geometry::GeometryError;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::SpaceCurve;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;

/// A curve on a face that bounds nothing. It is in none of the face's loops, and its ends are
/// points of the face, not vertices.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// In the face's surface's parameters, with origin 0.
    pcurve: Arc<Pcurve>,
    /// Increasing, in the pcurve's `u`.
    range: (Umm, Umm),
    /// The mark's [tolerance](crate::part#terms), in millimetres.
    pub tolerance: f64,
}

impl Mark {
    /// The part of `pcurve` over `range`, rebased to origin 0.
    ///
    /// # Errors
    ///
    /// The error of [`check_parameter_range`](crate::geometry::check_parameter_range) where
    /// `range` does not increase inside the pcurve's domain, and [`GeometryError::Tolerance`]
    /// where `tolerance` is not finite or is below zero.
    pub fn new(pcurve: Pcurve, range: (Umm, Umm), tolerance: f64) -> Result<Self, GeometryError> {
        let origin = pcurve.origin();
        let range = (Umm(range.0.0 - origin), Umm(range.1.0 - origin));
        let pcurve = pcurve.rebased();
        crate::geometry::check_parameter_range(pcurve.span(), pcurve.curve().period(), range)?;
        if !(tolerance.is_finite() && tolerance >= 0.) {
            return Err(GeometryError::Tolerance(tolerance));
        }
        Ok(Self {
            pcurve: Arc::new(pcurve),
            range,
            tolerance,
        })
    }

    /// The pcurve in the face's surface's parameters, with its parameter starting at zero.
    pub fn pcurve(&self) -> &Arc<Pcurve> {
        &self.pcurve
    }

    /// The increasing range of the pcurve's parameter that the mark covers.
    pub fn range(&self) -> (Umm, Umm) {
        self.range
    }

    /// The mark's ends in the surface's parameters.
    pub fn ends_uv(&self) -> [UVmm; 2] {
        [
            self.pcurve.point(self.range.0),
            self.pcurve.point(self.range.1),
        ]
    }

    /// The mark on `surface`, its face's placed surface, sharing the pcurve's `u`.
    pub fn curve_on(&self, surface: Arc<Placed<Surface>>) -> Result<SpaceCurve, GeometryError> {
        SpaceCurve::on_surface(surface, (*self.pcurve).clone())
    }

    /// The same mark over `range` of its `u`, which must lie inside its own range.
    pub fn piece(&self, range: (Umm, Umm)) -> Result<Self, GeometryError> {
        Self::new((*self.pcurve).clone(), range, self.tolerance)
    }

    /// The mark with its pcurve replaced, as when its face's parameters are mapped; `range` is in
    /// the new pcurve's `u`.
    pub fn with_pcurve(&self, pcurve: Pcurve, range: (Umm, Umm)) -> Result<Self, GeometryError> {
        Self::new(pcurve, range, self.tolerance)
    }
}
