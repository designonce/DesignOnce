/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::ops::Add;
use std::ops::Mul;

use golf_spaces::Coords;

/// A control point in homogeneous form.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Homogeneous<V: Coords> {
    /// The point multiplied by its weight.
    pub weighted: V,
    /// The weight. A valid curve or surface has finite weights above zero.
    pub weight: f64,
}

impl<V: Coords> Homogeneous<V> {
    /// `point` with `weight`, stored multiplied by it.
    pub fn new(point: V, weight: f64) -> Self {
        Self {
            weighted: point * weight,
            weight,
        }
    }

    /// The point, divided by its weight. Not finite when the weight is zero.
    pub fn point(&self) -> V {
        self.weighted / self.weight
    }

    pub(in crate::nurbs) fn zero() -> Self {
        Self {
            weighted: V::ZERO,
            weight: 0.,
        }
    }
}

impl<V: Coords> Add for Homogeneous<V> {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            weighted: self.weighted + other.weighted,
            weight: self.weight + other.weight,
        }
    }
}

impl<V: Coords> Mul<f64> for Homogeneous<V> {
    type Output = Self;

    fn mul(self, scale: f64) -> Self {
        Self {
            weighted: self.weighted * scale,
            weight: self.weight * scale,
        }
    }
}
