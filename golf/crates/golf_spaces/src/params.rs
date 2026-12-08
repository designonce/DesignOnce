/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::ops::Add;
use core::ops::Sub;

/// A curve parameter, scaled so that a step of one moves about one millimetre along the curve.
///
/// A line's and a circle's parameter is the length along them. Other curves are scaled so that
/// the distance moved for each unit of parameter stays near one, so a parameter step can be
/// compared with a length in millimetres. The value is the `f64` inside.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
#[repr(transparent)]
pub struct Umm(pub f64);

/// A curve parameter normalised over the curve's span: 0 at its start and 1 at its end, with no
/// unit. Convert it to an [`Umm`] before evaluating a curve.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
#[repr(transparent)]
pub struct U01(pub f64);

impl Umm {
    /// This parameter moved by whole periods to be as near as it can to `near`.
    pub fn nearest_period(self, near: Umm, period: f64) -> Umm {
        Umm(self.0 + ((near.0 - self.0) / period).round() * period)
    }
}

impl Add<f64> for Umm {
    type Output = Self;

    fn add(self, d: f64) -> Self {
        Self(self.0 + d)
    }
}

impl Sub<f64> for Umm {
    type Output = Self;

    fn sub(self, d: f64) -> Self {
        Self(self.0 - d)
    }
}

impl Sub for Umm {
    type Output = f64;

    fn sub(self, other: Self) -> f64 {
        self.0 - other.0
    }
}
