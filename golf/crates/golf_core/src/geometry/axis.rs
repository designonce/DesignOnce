/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_bvh::Aabb;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::GeometryError;

/// The shortest direction accepted, in millimetres, before it is scaled to unit length.
const SHORTEST_DIRECTION: f64 = 1e-12;

/// A line through a point, along a unit direction.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Axis {
    pub(in crate::geometry) origin: Point3,
    pub(in crate::geometry) direction: Vector3,
}

impl<'de> serde::Deserialize<'de> for Axis {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Record {
            origin: Point3,
            direction: Vector3,
        }

        let Record { origin, direction } = Record::deserialize(deserializer)?;
        if !origin.is_finite()
            || !direction.is_finite()
            || (direction.length() - 1.).abs() > rounding::floor(1.)
        {
            return Err(serde::de::Error::custom(
                "an axis requires a finite origin and a unit direction",
            ));
        }
        Ok(Self { origin, direction })
    }
}

impl Axis {
    /// The x axis, through the origin.
    pub const X: Axis = Axis::through_origin(Vector3::X);
    /// The y axis, through the origin.
    pub const Y: Axis = Axis::through_origin(Vector3::Y);
    /// The z axis, through the origin.
    pub const Z: Axis = Axis::through_origin(Vector3::Z);

    const fn through_origin(direction: Vector3) -> Self {
        Axis {
            origin: Point3::ZERO,
            direction,
        }
    }

    /// The line through `origin` along `direction`, which is scaled to unit length.
    ///
    /// # Errors
    ///
    /// [`GeometryError::ZeroAxis`] where `direction` is shorter than 1e-12 mm.
    pub fn new(origin: Point3, direction: Vector3) -> Result<Self, GeometryError> {
        Ok(Self {
            origin,
            direction: direction
                .try_normalize_over(SHORTEST_DIRECTION)
                .ok_or(GeometryError::ZeroAxis)?,
        })
    }

    /// The point the axis was made through, in millimetres.
    pub fn origin(&self) -> Point3 {
        self.origin
    }

    /// The unit direction of the axis.
    pub fn direction(&self) -> Vector3 {
        self.direction
    }

    /// This axis moved by `isometry`.
    pub fn moved(&self, isometry: golf_spaces::Rigid<Isometry3>) -> Self {
        Self {
            origin: isometry.transform_point(self.origin),
            direction: isometry.transform_vector(self.direction),
        }
    }

    /// The axis through the same origin, pointing the other way.
    pub fn reversed(&self) -> Self {
        Self {
            origin: self.origin,
            direction: -self.direction,
        }
    }

    /// How far `p` is along the axis from its origin.
    pub fn position_of(&self, p: Point3) -> f64 {
        (p - self.origin).dot(self.direction)
    }

    /// The point of the axis nearest `p`.
    pub fn closest_point(&self, p: Point3) -> Point3 {
        self.origin + self.direction * self.position_of(p)
    }

    /// The angle between the two axes' lines in radians, from 0 (parallel either way) to π/2.
    pub fn angle_to(&self, other: &Axis) -> f64 {
        let (u, v) = (self.direction, other.direction);
        real::atan2(u.cross(v).length(), u.dot(v).abs())
    }

    /// The distance from `p` to the axis, in millimetres.
    pub fn distance_to(&self, p: Point3) -> f64 {
        let off = p - self.origin;
        (off - self.direction * off.dot(self.direction)).length()
    }

    /// A nearest point on each axis. Axes whose directions' cross product is no longer than
    /// `parallel` count as parallel, and the second point is then the other axis's origin.
    pub fn nearest_points(&self, other: &Axis, parallel: f64) -> [Point3; 2] {
        let (u, v, w) = (self.direction, other.direction, other.origin - self.origin);
        let cross = u.cross(v);
        if cross.length() <= parallel {
            return [self.origin + u * w.dot(u), other.origin];
        }
        let s = w.cross(v).dot(cross) / cross.length_squared();
        let t = w.cross(u).dot(cross) / cross.length_squared();
        [self.origin + u * s, other.origin + v * t]
    }

    /// The lowest and highest positions along the axis of the box's corners.
    pub fn span_over(&self, bounds: &Aabb<Vector3>) -> (f64, f64) {
        (0..8)
            .map(|i| {
                let pick = |k: usize, lo: f64, hi: f64| if i >> k & 1 == 0 { lo } else { hi };
                self.position_of(Point3::new(
                    pick(0, bounds.min.x, bounds.max.x),
                    pick(1, bounds.min.y, bounds.max.y),
                    pick(2, bounds.min.z, bounds.max.z),
                ))
            })
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                (lo.min(t), hi.max(t))
            })
    }

    /// The furthest the points of this axis from position `from` to `to` are from `other`.
    pub fn furthest_from(&self, other: &Axis, (from, to): (f64, f64)) -> f64 {
        // The distance from a point moving along one line to another line changes convexly, so it
        // is greatest at an end.
        [from, to]
            .map(|t| other.distance_to(self.origin + self.direction * t))
            .into_iter()
            .fold(0., f64::max)
    }

    /// Whether the two axes are within `tolerance` of each other wherever either crosses the box;
    /// `false` for an empty box.
    pub fn coaxial(&self, other: &Axis, bounds: &Aabb<Vector3>, tolerance: f64) -> bool {
        (0..3).all(|k| bounds.min[k] <= bounds.max[k])
            && self
                .furthest_from(other, self.span_over(bounds))
                .max(other.furthest_from(self, other.span_over(bounds)))
                <= tolerance
    }

    /// Whether a stretch `reach` long along unit `direction`, from a point of the axis, stays
    /// within `tolerance` of the axis.
    pub fn parallel(&self, direction: Vector3, reach: f64, tolerance: f64) -> bool {
        self.direction.cross(direction).length() * reach <= tolerance
    }

    /// Whether a stretch `reach` long along unit `direction`, from a point of the axis, stays
    /// within `tolerance` of the plane across the axis through that point.
    pub fn perpendicular(&self, direction: Vector3, reach: f64, tolerance: f64) -> bool {
        self.direction.dot(direction).abs() * reach <= tolerance
    }
}

/// What a surface is turned about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turned {
    /// A surface of revolution, such as a cylinder, cone or torus: it is turned about this axis.
    Axis(Axis),
    /// A sphere's centre: it is turned about every axis through it.
    Centre(Point3),
}
