/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use itertools::Itertools;

use super::EdgeQuery;
use crate::geometry::Dihedral;
use crate::geometry::EdgeFaces;
use crate::geometry::Face;
use crate::geometry::FaceKey;
use crate::geometry::NormalsAt;
use crate::geometry::RelationError;
use crate::geometry::Umm;

impl<'a> EdgeQuery<'a> {
    /// The two faces that use the edge, in key order.
    ///
    /// # Errors
    ///
    /// [`RelationError::NotTwoFaces`] when the edge does not have exactly two faces, and
    /// [`RelationError::Access`] when the part cannot be read.
    pub fn two_faces(&self) -> Result<[FaceKey; 2], RelationError> {
        self.incident_faces()?
            .iter()
            .copied()
            .collect_array()
            .ok_or(RelationError::NotTwoFaces)
    }

    /// The faces that use the edge: none, one or two.
    ///
    /// # Errors
    ///
    /// [`RelationError::MoreThanTwoFaces`] for more than two, and [`RelationError::Access`] when
    /// the part cannot be read.
    pub fn faces_around(&self) -> Result<EdgeFaces, RelationError> {
        let mut faces = self.incident_faces()?.iter().copied();
        match (faces.next(), faces.next(), faces.next()) {
            (None, _, _) => Ok(EdgeFaces::None),
            (Some(f), None, _) => Ok(EdgeFaces::One(f)),
            (Some(f), Some(g), None) => Ok(EdgeFaces::Two([f, g])),
            (Some(_), Some(_), Some(_)) => Err(RelationError::MoreThanTwoFaces),
        }
    }

    fn faces(&self) -> Result<[&'a Face; 2], RelationError> {
        let [f, g] = self.two_faces()?;
        Ok([self.part.face_record(f)?, self.part.face_record(g)?])
    }

    /// Whether the edge is convex between its planar faces; see
    /// [`convex_between_planes`](crate::geometry::convex_between_planes).
    pub fn convex_between_planes(&self) -> Result<bool, RelationError> {
        crate::geometry::convex_between_planes(&self.handle(), self.faces()?)
    }

    /// Smoothness at the middle of the edge's range; see [`NormalsAt::smooth`].
    pub fn smooth_at_middle(&self, parallel: f64) -> Result<bool, RelationError> {
        Ok(self.at_middle()?.smooth(parallel))
    }

    /// Convexity at the middle of the range, or `None` where [`NormalsAt::parallel`] holds
    /// either way.
    pub fn sharp_at_middle(&self, parallel: f64) -> Result<Option<bool>, RelationError> {
        let middle = self.at_middle()?;
        Ok((!middle.parallel(parallel)).then(|| middle.convex()))
    }

    /// Convexity at the middle by [`NormalsAt::convex`]; false where [`NormalsAt::smooth`] holds.
    pub fn convex_at_middle(&self, parallel: f64) -> Result<bool, RelationError> {
        let middle = self.at_middle()?;
        Ok(!middle.smooth(parallel) && middle.convex())
    }

    fn at_middle(&self) -> Result<NormalsAt, RelationError> {
        let (from, to) = self.range();
        NormalsAt::compute(&self.handle(), self.faces()?, Umm((from.0 + to.0) / 2.))
    }

    /// The outside angle at `t`; see [`NormalsAt::angle`].
    pub fn dihedral(&self, t: Umm) -> Result<f64, RelationError> {
        Ok(NormalsAt::compute(&self.handle(), self.faces()?, t)?.angle())
    }

    /// The estimated outside-angle range; see [`Dihedral::compute`].
    pub fn dihedral_range(&self, eps: f64) -> Result<Dihedral, RelationError> {
        Dihedral::compute(&self.handle(), self.faces()?, eps)
    }

    /// The range of summed normal curvatures across the edge; see
    /// [`bend_across`](crate::geometry::bend_across).
    pub fn bend_across(&self) -> Result<(f64, f64), RelationError> {
        crate::geometry::bend_across(&self.handle(), self.faces()?)
    }

    /// The curvature range and its absolute rounding error, in inverse millimetres.
    pub fn bend_across_with_error(&self) -> Result<((f64, f64), f64), RelationError> {
        crate::geometry::relation::bend_across_with_error(&self.handle(), self.faces()?)
    }
}
