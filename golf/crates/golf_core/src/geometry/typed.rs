/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Geometric results in a named coordinate space.

use golf_bvh::Aabb;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use golf_spaces::Space;
use golf_spaces::Vector3;
use golf_spaces::typed::Point;
use golf_spaces::typed::Vector;

/// An [`Axis`](crate::geometry::Axis) whose point and direction are in the space `S`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis<S: Space<3>> {
    origin: Point<S, 3>,
    direction: Vector<S, 3>,
}

impl<S: Space<3>> Axis<S> {
    /// `axis`, taken to be in `S`.
    pub fn from_raw(axis: crate::geometry::Axis) -> Self {
        Self {
            origin: Point::from_raw(axis.origin()),
            direction: Vector::from_raw(axis.direction()),
        }
    }

    /// This axis without its space.
    pub fn raw(self) -> crate::geometry::Axis {
        crate::geometry::Axis {
            origin: self.origin.raw(),
            direction: self.direction.raw(),
        }
    }

    /// A point on the axis.
    pub fn origin(self) -> Point<S, 3> {
        self.origin
    }
    /// The axis's unit direction.
    pub fn direction(self) -> Vector<S, 3> {
        self.direction
    }
}

/// A [`PlaneFrame`](crate::geometry::PlaneFrame) in the space `S`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaneFrame<S: Space<3>> {
    /// The frame's origin, on the plane.
    pub origin: Point<S, 3>,
    /// The frame's first axis, a unit vector in the plane.
    pub x_dir: Vector<S, 3>,
    /// The face's outward unit normal.
    pub z_dir: Vector<S, 3>,
}

impl<S: Space<3>> PlaneFrame<S> {
    /// `frame`, taken to be in `S`.
    pub fn from_raw(frame: crate::geometry::PlaneFrame) -> Self {
        Self {
            origin: Point::from_raw(frame.origin),
            x_dir: Vector::from_raw(frame.x_dir),
            z_dir: Vector::from_raw(frame.z_dir),
        }
    }

    /// This frame without its space.
    pub fn raw(self) -> crate::geometry::PlaneFrame {
        crate::geometry::PlaneFrame {
            origin: self.origin.raw(),
            x_dir: self.x_dir.raw(),
            z_dir: self.z_dir.raw(),
        }
    }
}

/// An axis-aligned box in the space `S`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds<S: Space<3>> {
    /// The corner with the smallest coordinates.
    pub min: Point<S, 3>,
    /// The corner with the largest coordinates.
    pub max: Point<S, 3>,
}

impl<S: Space<3>> Bounds<S> {
    /// `bounds`, taken to be in `S`.
    pub fn from_raw(bounds: Aabb<Vector3>) -> Self {
        Self {
            min: Point::from_raw(bounds.min),
            max: Point::from_raw(bounds.max),
        }
    }

    /// This box without its space.
    pub fn raw(self) -> Aabb<Vector3> {
        Aabb {
            min: self.min.raw(),
            max: self.max.raw(),
        }
    }
}

/// An [`EdgeBounds`](crate::geometry::EdgeBounds) in the space `S`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeBounds<S: Space<3>> {
    /// The box round the edge.
    pub aabb: Bounds<S>,
    /// Whether the box is proven to hold the edge, rather than estimated from samples.
    pub proven: bool,
}

impl<S: Space<3>> EdgeBounds<S> {
    /// `bounds`, taken to be in `S`.
    pub fn from_raw(bounds: crate::geometry::EdgeBounds) -> Self {
        Self {
            aabb: Bounds::from_raw(bounds.aabb),
            proven: bounds.proven,
        }
    }

    /// These bounds without their space.
    pub fn raw(self) -> crate::geometry::EdgeBounds {
        crate::geometry::EdgeBounds {
            aabb: self.aabb.raw(),
            proven: self.proven,
        }
    }
}

pub(in crate::geometry) fn placed_bounds(
    bounds: Aabb<Vector3>,
    at: Rigid<Isometry3>,
) -> Aabb<Vector3> {
    if at == Rigid::IDENTITY || bounds.min.cmpgt(bounds.max).any() {
        return bounds;
    }
    Aabb::around((0..8).map(|bits| {
        at * Vector3::from_array(std::array::from_fn(|i| {
            if bits & (1 << i) == 0 {
                bounds.min[i]
            } else {
                bounds.max[i]
            }
        }))
    }))
}

pub(in crate::geometry) fn placed_enclosure(
    bounds: Aabb<Vector3>,
    at: Rigid<Isometry3>,
) -> Option<Aabb<Vector3>> {
    let placed = placed_bounds(bounds, at);
    let magnitude = bounds
        .min
        .abs()
        .max(bounds.max.abs())
        .max(placed.min.abs())
        .max(placed.max.abs())
        .max(at.translation().abs())
        .max_element();
    let enclosure = placed.grown(crate::geometry::enclosure_rounding(magnitude));
    (enclosure.min.is_finite() && enclosure.max.is_finite()).then_some(enclosure)
}
