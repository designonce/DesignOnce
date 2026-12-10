/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Wrappers that keep parameter scales apart. Each one is a single field, so it costs nothing at
//! run time.

use core::ops::Add;
use core::ops::Sub;

use golf_spaces::Point2;
pub use golf_spaces::Umm;
use golf_spaces::Vector2;

/// Surface parameters scaled so that a unit of each is about a millimetre on the surface.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[repr(transparent)]
pub struct UVmm(pub Point2);

impl UVmm {
    /// The surface parameters `u` and `v`.
    pub fn new(u: f64, v: f64) -> Self {
        Self(Point2::new(u, v))
    }

    /// The first parameter.
    pub fn u(&self) -> f64 {
        self.0.x
    }

    /// The second parameter.
    pub fn v(&self) -> f64 {
        self.0.y
    }

    /// These parameters moved by whole periods, along each direction that has one, to be as near
    /// as they can to `near`.
    pub fn nearest_period(self, near: UVmm, periods: [Option<f64>; 2]) -> UVmm {
        self + self.period_offset(near, periods)
    }

    /// These parameters moved by whole periods into the half-open window one period wide that
    /// starts at `low`. A parameter with no period is left as it is.
    pub fn into_window(self, low: UVmm, periods: [Option<f64>; 2]) -> UVmm {
        let along = |i: usize| match periods[i] {
            Some(period) => self.0[i] - period * ((self.0[i] - low.0[i]) / period).floor(),
            None => self.0[i],
        };
        UVmm(Vector2::new(along(0), along(1)))
    }

    /// The whole periods that move these parameters as near as they can to `near`.
    pub fn period_offset(self, near: UVmm, periods: [Option<f64>; 2]) -> Vector2 {
        let along = |i: usize| match periods[i] {
            Some(period) => ((near.0[i] - self.0[i]) / period).round() * period,
            None => 0.,
        };
        Vector2::new(along(0), along(1))
    }
}

/// How far apart `a` and `b` are, the shorter way round where there is a `period`.
pub(in crate::geometry) fn periodic_gap(a: f64, b: f64, period: Option<f64>) -> f64 {
    let gap = (a - b).abs();
    period.map_or(gap, |period| {
        let gap = gap.rem_euclid(period);
        gap.min(period - gap)
    })
}

impl Sub for UVmm {
    type Output = Vector2;

    fn sub(self, other: Self) -> Vector2 {
        self.0 - other.0
    }
}

impl Add<Vector2> for UVmm {
    type Output = Self;

    fn add(self, d: Vector2) -> Self {
        Self(self.0 + d)
    }
}
