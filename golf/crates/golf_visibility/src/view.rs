/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// A direction to look from and the plane square to it that faces are projected onto.
///
/// `x`, `y` and `direction` are orthonormal and right-handed. A point's depth is how far it is
/// along `direction`, towards the viewer: of two points over one point of the plane, the one of
/// greater depth hides the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Unit, pointing from the part towards the viewer.
    pub direction: Vector3,
    /// Unit, the first axis of the projection plane.
    pub x: Vector3,
    /// Unit, the second axis of the projection plane: `direction` crossed with `x`.
    pub y: Vector3,
}

impl View {
    /// The view from `direction`, with `x` the world axis least along it moved into the plane.
    /// `None` where the direction is zero or not finite.
    pub fn new(direction: Vector3) -> Option<Self> {
        if !direction.is_finite() {
            return None;
        }
        let direction = direction.try_normalize_over(f64::MIN_POSITIVE)?;
        let axis = [Vector3::X, Vector3::Y, Vector3::Z]
            .into_iter()
            .min_by(|a, b| a.dot(direction).abs().total_cmp(&b.dot(direction).abs()))?;
        let x = (axis - direction * axis.dot(direction)).try_normalize_over(f64::MIN_POSITIVE)?;
        Some(Self {
            direction,
            x,
            y: direction.cross(x),
        })
    }

    /// The point of the projection plane that `p` projects to, as coordinates along
    /// [`x`](Self::x) and [`y`](Self::y).
    pub fn project(&self, p: Point3) -> Point2 {
        Point2::new(p.dot(self.x), p.dot(self.y))
    }

    pub(crate) fn project_vector(&self, v: Vector3) -> Vector2 {
        Vector2::new(v.dot(self.x), v.dot(self.y))
    }

    /// How far `p` is along [`direction`](Self::direction), towards the viewer.
    pub fn depth(&self, p: Point3) -> f64 {
        p.dot(self.direction)
    }
}
