/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Points, lines and planes, and the ones that points spread along or across.

use golf_spaces::Coords;
use itertools::Itertools;
use nalgebra::DMatrix;

/// A point, a line or a plane, in any number of dimensions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Flat<V> {
    /// A single point.
    Point(V),
    /// The line through `point` along the unit vector `direction`.
    Line {
        /// A point on the line.
        point: V,
        /// The line's unit direction.
        direction: V,
    },
    /// The points whose offset from `point` is across the unit vector `normal`: in two
    /// dimensions, a line.
    Plane {
        /// A point on the plane.
        point: V,
        /// The plane's unit normal.
        normal: V,
    },
}

/// What a curve was fitted to, and an upper bound on how far the curve is from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit<V> {
    /// The point, line or plane the curve was fitted to.
    pub flat: Flat<V>,
    /// An upper bound on the distance from the curve to [`flat`](Self::flat), in the units of
    /// `V`: millimetres in space.
    pub deviation: f64,
}

impl<V: Coords> Flat<V> {
    /// The distance from `p` to the nearest point of this flat.
    pub fn distance(&self, p: V) -> f64 {
        match *self {
            Flat::Point(o) => (p - o).length(),
            Flat::Line { point, direction } => {
                let d = p - point;
                (d - direction * d.dot(direction)).length()
            }
            Flat::Plane { point, normal } => normal.dot(p - point).abs(),
        }
    }

    /// The line through the middle of `points` along the direction they spread most along;
    /// `None` for no points or points that are not finite.
    pub fn line_through(points: &[V]) -> Option<Self> {
        let (middle, axes) = spread(points)?;
        let direction = axes.last()?;
        Some(Flat::Line {
            point: middle,
            direction: *direction,
        })
    }

    /// The plane through the middle of `points` across the direction they spread least along;
    /// `None` for no points or points that are not finite.
    pub fn plane_through(points: &[V]) -> Option<Self> {
        let (middle, axes) = spread(points)?;
        let normal = axes.first()?;
        Some(Flat::Plane {
            point: middle,
            normal: *normal,
        })
    }
}

/// The middle of `points` and the unit directions along which they spread, from least to most.
fn spread<V: Coords>(points: &[V]) -> Option<(V, Vec<V>)> {
    if points.is_empty() || points.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let middle = points.iter().fold(V::ZERO, |sum, p| sum + *p) / points.len() as f64;
    let m = points.iter().fold(DMatrix::zeros(V::DIM, V::DIM), |m, p| {
        let d = nalgebra::DVector::from_iterator(V::DIM, (*p - middle).to_array());
        m + &d * d.transpose()
    });
    let eigen = m.symmetric_eigen();
    let axes = (0..V::DIM)
        .sorted_by(|&i, &j| eigen.eigenvalues[i].total_cmp(&eigen.eigenvalues[j]))
        .map(|k| V::from_fn(|i| eigen.eigenvectors[(i, k)]))
        .collect();
    Some((middle, axes))
}
