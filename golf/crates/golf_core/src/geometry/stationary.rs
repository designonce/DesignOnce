/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What searches for every stationary point of a function over a curve or a surface return.

use golf_spaces::Point3;
use golf_spaces::Vector3;

/// The function a search over a curve or a surface finds the stationary points of, at a point `x`
/// of the curve or surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Objective<V> {
    /// `|x - p|`.
    DistanceTo(V),
    /// `x · d`, for a unit direction `d`: how far along `d` the point is.
    Along(V),
    /// `|x - p| - r`: zero where the point is `r` from `p`.
    DistanceFrom(V, f64),
}

/// The function a search over a surface finds the stationary points of, at a point of the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurfaceObjective {
    /// A function of the point alone.
    Point(Objective<Point3>),
    /// `n · d`, for a unit direction `d` and the unit normal `n` along `S_u × S_v`: how far along
    /// `d` the normal points.
    NormalAlong(Vector3),
    /// The angle about the unit `axis` from `from` to the point, both seen along the axis, in
    /// `(-π, π]`; `from` is not along the axis. Not defined where the point is on the axis.
    AngleAround {
        /// The unit axis the angle is measured about.
        axis: Vector3,
        /// The direction the angle is measured from.
        from: Vector3,
    },
    /// `along · S` over the points `S` where `across · S` is zero, for unit directions `along`
    /// and `across` square to each other.
    Directed {
        /// The unit direction the objective measures along.
        along: Vector3,
        /// The unit direction square to `along` in which the points have zero coordinate.
        across: Vector3,
    },
}

impl From<Objective<Point3>> for SurfaceObjective {
    fn from(objective: Objective<Point3>) -> Self {
        Self::Point(objective)
    }
}

/// What kind of point of the objective a search found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StationaryKind {
    /// Least nearby, inside the domain.
    Minimum,
    /// Greatest nearby, inside the domain.
    Maximum,
    /// Stationary inside the domain, but neither least nor greatest nearby.
    Saddle,
    /// On the domain's boundary, where the objective is least or greatest along it.
    Boundary,
    /// Where [`Objective::DistanceFrom`] is zero, or where the angle of
    /// [`SurfaceObjective::AngleAround`] or of
    /// [`tangents_through`](crate::geometry::meet::tangents_through) is not defined.
    Root,
}

/// One point a search found: where, the objective's value there, and its kind. `P` is
/// [`Umm`](crate::geometry::Umm) on a curve and [`UVmm`](crate::geometry::UVmm) on a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stationary<P> {
    /// The parameter of the point.
    pub at: P,
    /// The objective's value at the point.
    pub value: f64,
    /// What kind of point it is.
    pub kind: StationaryKind,
}

/// What a search for stationary points over a surface found, and whether it may have missed some.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Searched<T> {
    /// What the search found.
    pub found: T,
    /// Whether the parts of a NURBS patch were crowded, as
    /// [`StationaryBoxes::crowded`](crate::nurbs::StationaryBoxes::crowded) says: isolated points
    /// there may be missing.
    pub crowded: bool,
}

impl<T> Searched<T> {
    /// `f` of what was found, with the same `crowded`.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Searched<U> {
        Searched {
            found: f(self.found),
            crowded: self.crowded,
        }
    }
}
