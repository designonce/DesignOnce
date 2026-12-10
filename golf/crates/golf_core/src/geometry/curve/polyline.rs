/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;

use crate::geometry::CurveHierarchy;
use crate::geometry::GeometryError;
use crate::geometry::Umm;
use crate::geometry::kept_hierarchy::KeptHierarchy;

/// Points joined by straight segments, with `u` the length along them.
#[derive(Clone, Debug, PartialEq)]
pub struct Polyline<V: Coords> {
    points: Vec<V>,
    /// The length from the first point to each point: the corners' `u`.
    corners: Vec<f64>,
    hierarchy: KeptHierarchy<CurveHierarchy<V>>,
}

impl<V: Coords> Polyline<V> {
    /// At least two points, no two in a row the same.
    pub fn new(points: Vec<V>) -> Result<Self, GeometryError> {
        let mut corners = vec![0.];
        for pair in points.windows(2) {
            let step = (pair[1] - pair[0]).length();
            if !(step > 0. && step.is_finite()) {
                return Err(GeometryError::Length(step));
            }
            corners.push(corners[corners.len() - 1] + step);
        }
        if points.len() < 2 {
            return Err(GeometryError::Length(0.));
        }
        Ok(Self {
            points,
            corners,
            hierarchy: KeptHierarchy::default(),
        })
    }

    /// The corners, in order: at least two.
    pub fn points(&self) -> &[V] {
        &self.points
    }

    /// The `u` of each point, from 0 to the span.
    pub fn corners(&self) -> &[f64] {
        &self.corners
    }

    /// The polyline's hierarchy, a leaf for each segment, built the first time it is asked for and
    /// shared by its clones.
    pub fn hierarchy(&self) -> &CurveHierarchy<V> {
        self.hierarchy.get_or_init(|| {
            CurveHierarchy::new(crate::geometry::curve::polyline_leaves(self), true)
        })
    }

    /// The span of `u`: the length of the polyline, in millimetres.
    pub fn span(&self) -> f64 {
        self.corners[self.corners.len() - 1]
    }

    /// The segment `u` is on, the last one at the end.
    fn segment(&self, u: f64) -> usize {
        self.corners
            .partition_point(|&c| c <= u)
            .saturating_sub(1)
            .min(self.points.len() - 2)
    }

    /// The point at `u`.
    pub fn point(&self, u: Umm) -> V {
        let i = self.segment(u.0);
        // At a corner, the corner itself, which interpolating to it would round.
        if u.0 == self.corners[i + 1] {
            return self.points[i + 1];
        }
        let t = (u.0 - self.corners[i]) / (self.corners[i + 1] - self.corners[i]);
        self.points[i] + (self.points[i + 1] - self.points[i]) * t
    }

    /// The unit direction of the segment `u` is on.
    pub fn tangent(&self, u: Umm) -> V {
        let i = self.segment(u.0);
        (self.points[i + 1] - self.points[i]) / (self.corners[i + 1] - self.corners[i])
    }

    /// The `u` of the nearest point to `p`, over every segment.
    pub fn project(&self, p: &V) -> Umm {
        let (mut best, mut best_distance) = (0., f64::INFINITY);
        for i in 0..self.points.len() - 1 {
            let (a, b) = (self.points[i], self.points[i + 1]);
            let along = b - a;
            let t = ((*p - a).dot(along) / along.length_squared()).clamp(0., 1.);
            let distance = (a + along * t - *p).length();
            if distance < best_distance {
                best_distance = distance;
                best = self.corners[i] + t * (self.corners[i + 1] - self.corners[i]);
            }
        }
        Umm(best)
    }
}
