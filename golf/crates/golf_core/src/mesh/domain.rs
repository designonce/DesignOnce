/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Vector2;

/// How many steps a period is stored in. A periodic coordinate is a whole number of steps, so
/// moving it by whole periods is exact.
pub(in crate::mesh) const STEPS: f64 = 1_099_511_627_776.;

/// Whether one axis of a mesh's parameters wraps around.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Axis {
    /// The axis does not wrap.
    Open,
    /// Values `period` apart are one place.
    Periodic {
        /// The length of one period, in the axis's parameter units.
        period: f64,
    },
}

/// The parameter space a mesh lies in: the plane, a cylinder (one axis periodic) or a torus (both).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Domain {
    /// The `u` and `v` axes.
    pub axes: [Axis; 2],
}

/// Whole periods along each axis. Always zero on an open axis.
pub type Offset = [i64; 2];

impl Domain {
    /// The domain with `u` and `v` axes `axes`.
    pub fn new(axes: [Axis; 2]) -> Self {
        Self { axes }
    }

    /// The plane: neither axis wraps.
    pub fn plane() -> Self {
        Self::new([Axis::Open; 2])
    }

    /// The period of `axis`, 0 for `u` and 1 for `v`, or `None` where it does not wrap.
    ///
    /// # Panics
    ///
    /// Where `axis` is above 1.
    pub fn period(&self, axis: usize) -> Option<f64> {
        match self.axes[axis] {
            Axis::Open => None,
            Axis::Periodic { period } => Some(period),
        }
    }

    /// Whether either axis wraps.
    pub fn is_periodic(&self) -> bool {
        self.axes.iter().any(|a| matches!(a, Axis::Periodic { .. }))
    }

    /// A parameter point in the mesh's own coordinates, where a periodic axis counts steps:
    /// unwrapped, so it may lie outside the first period.
    pub(in crate::mesh) fn steps_of(&self, p: Point2) -> Point2 {
        Vector2::from_fn(|i| match self.axes[i] {
            Axis::Open => p[i],
            Axis::Periodic { period } => (p[i] / period * STEPS).round(),
        })
    }

    /// The inverse of [`Self::steps_of`].
    pub(in crate::mesh) fn params_of(&self, q: Point2) -> Point2 {
        Vector2::from_fn(|i| match self.axes[i] {
            Axis::Open => q[i],
            Axis::Periodic { period } => q[i] * (period / STEPS),
        })
    }

    /// The parameter length of one unit of the mesh's own coordinates, along each axis.
    pub(in crate::mesh) fn step_scale(&self) -> Vector2 {
        Vector2::from_fn(|i| match self.axes[i] {
            Axis::Open => 1.,
            Axis::Periodic { period } => period / STEPS,
        })
    }

    /// Unwrapped steps split into the first period and the periods past it.
    pub(in crate::mesh) fn wrap(&self, q: Point2) -> (Point2, Offset) {
        let mut k = [0; 2];
        let mut cell = q;
        for (i, axis) in self.axes.iter().enumerate() {
            if let Axis::Periodic { .. } = axis {
                let whole = q[i].div_euclid(STEPS);
                k[i] = whole as i64;
                cell[i] = q[i] - whole * STEPS;
            }
        }
        (cell, k)
    }

    /// The step vector of `k` whole periods.
    pub(in crate::mesh) fn shift(&self, k: Offset) -> Vector2 {
        Vector2::new(k[0] as f64 * STEPS, k[1] as f64 * STEPS)
    }

    /// The whole periods nearest the step vector `d`.
    pub(in crate::mesh) fn nearest_offset(&self, d: Vector2) -> Offset {
        let mut k = [0; 2];
        for (i, axis) in self.axes.iter().enumerate() {
            if let Axis::Periodic { .. } = axis {
                k[i] = (d[i] / STEPS).round() as i64;
            }
        }
        k
    }
}

pub(in crate::mesh) fn add(a: Offset, b: Offset) -> Offset {
    [a[0] + b[0], a[1] + b[1]]
}

pub(in crate::mesh) fn sub(a: Offset, b: Offset) -> Offset {
    [a[0] - b[0], a[1] - b[1]]
}

pub(in crate::mesh) fn neg(a: Offset) -> Offset {
    [-a[0], -a[1]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_wrap_exactly_into_the_first_period() {
        let domain = Domain::new([Axis::Periodic { period: 2.5 }, Axis::Open]);
        let q = domain.steps_of(Point2::new(-3.75, 7.0));
        let (cell, k) = domain.wrap(q);
        assert_eq!(k, [-2, 0]);
        assert_eq!(cell, Point2::new(STEPS / 2., 7.0));
        assert_eq!(cell + domain.shift(k), q);
        assert_eq!(domain.params_of(cell), Point2::new(1.25, 7.0));
    }
}
