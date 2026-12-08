/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;

use crate::geometry::GeometryError;
use crate::geometry::frame::placed_towards;

/// A line from the origin along the first axis. `u` is the distance from the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    length: f64,
}

impl Line {
    /// The line of `length`, in millimetres. A length that is not positive and finite is
    /// [`GeometryError::Length`].
    pub fn new(length: f64) -> Result<Self, GeometryError> {
        match length.is_finite() && length > 0. {
            true => Ok(Self { length }),
            false => Err(GeometryError::Length(length)),
        }
    }

    /// The line from `a` to `b`, and the isometry that places it there.
    pub fn between<V: Coords>(a: &V, b: &V) -> Result<(Self, V::Isometry), GeometryError> {
        Self::along(a, &(*b - *a), (*b - *a).length())
    }

    /// The line from `origin` along `direction` for `length`, and the isometry that places it
    /// there.
    pub fn along<V: Coords>(
        origin: &V,
        direction: &V,
        length: f64,
    ) -> Result<(Self, V::Isometry), GeometryError> {
        let line = Self::new(length)?;
        let (isometry, _) = placed_towards(origin, direction, None)?;
        Ok((line, isometry))
    }

    /// The length, in millimetres.
    pub fn length(&self) -> f64 {
        self.length
    }
}
