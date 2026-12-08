/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::Axis;
use golf_core::geometry::FaceKey;
use golf_core::geometry::FaceQuery;
use golf_core::geometry::SurfaceKind;
use golf_core::geometry::UVmm;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::ClearanceError;

/// A face, with each query's error naming the query.
pub(crate) struct Face<'a> {
    key: FaceKey,
    view: FaceQuery<'a>,
    placement: golf_spaces::Rigid<Isometry3>,
}

impl<'a> Face<'a> {
    /// The face of `view`, placed by `placement`.
    pub(crate) fn in_frame(
        view: FaceQuery<'a>,
        placement: golf_spaces::Rigid<Isometry3>,
    ) -> Result<Self, golf_core::geometry::AccessError> {
        let placement = placement
            .compose(view.body_placement()?.rigid())
            .map_err(|_| golf_core::geometry::AccessError::InvalidPlacement)?;
        Ok(Self {
            key: view.key()?,
            view,
            placement,
        })
    }

    pub(crate) fn key(&self) -> FaceKey {
        self.key
    }

    pub(crate) fn tolerance(&self) -> f64 {
        self.view.tolerance()
    }

    pub(crate) fn kind(&self) -> SurfaceKind {
        self.view.surface_local().geometry.kind()
    }

    /// The outward unit normal at the point of the face nearest `p`: on its boundary where the
    /// nearest point of its surface is outside it.
    pub(crate) fn normal_at(&self, p: Point3) -> Result<Vector3, ClearanceError> {
        self.view
            .nearest_local(self.placement.inverse_transform_point(p))
            .and_then(|(uv, _)| {
                self.view
                    .normal_local(uv)
                    .ok_or(golf_core::geometry::FaceError::NoNormal)
            })
            .map(|normal| self.placement.transform_vector(normal))
            .map_err(|e| ClearanceError::face("normal_at", e))
    }

    /// The point of the face nearest `p`: on its boundary where the nearest point of its surface
    /// is outside it.
    pub(crate) fn closest_point(&self, p: Point3) -> Result<Point3, ClearanceError> {
        self.view
            .nearest_local(self.placement.inverse_transform_point(p))
            .map(|(_, point)| self.placement * point)
            .map_err(|e| ClearanceError::face("closest_point", e))
    }

    /// The point of the face's surface nearest `p`, where it is inside the face; `None` also where
    /// more than one point of the surface is nearest, as for a point on a cylinder's axis.
    pub(crate) fn foot(&self, p: Point3) -> Result<Option<Point3>, ClearanceError> {
        self.view
            .foot_local(self.placement.inverse_transform_point(p))
            .map(|point| point.map(|point| self.placement * point))
            .map_err(|e| ClearanceError::face("foot", e))
    }

    /// The parameters of the point of the face's surface nearest `p`, and whether it is inside the
    /// face.
    pub(crate) fn surface_uv(&self, p: Point3) -> Result<(UVmm, bool), ClearanceError> {
        self.view
            .surface_uv_local(self.placement.inverse_transform_point(p))
            .map_err(|e| ClearanceError::face("surface_uv", e))
    }

    /// Whether the point of the face's surface at `uv` is inside the face or on its boundary.
    pub(crate) fn holds(&self, uv: UVmm) -> Result<bool, ClearanceError> {
        self.view
            .holds(uv)
            .map_err(|e| ClearanceError::face("holds", e))
    }

    /// Whether the point of the face's surface nearest `p` is inside the face and further than its
    /// tolerance from its boundary.
    pub(crate) fn strictly_holds(&self, p: Point3) -> Result<bool, ClearanceError> {
        self.view
            .strictly_holds_local(self.placement.inverse_transform_point(p))
            .map_err(|e| ClearanceError::face("strictly_holds", e))
    }

    /// The point of the face's surface at `uv` and the surface's derivatives there, along `u` then
    /// `v`.
    pub(crate) fn surface_at(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        let (point, derivatives) = self.view.surface_local().point_and_derivatives(uv);
        (
            self.placement * point,
            derivatives.map(|vector| self.placement.transform_vector(vector)),
        )
    }

    pub(crate) fn point_inside(&self) -> Result<Point3, ClearanceError> {
        self.view
            .point_inside_local()
            .map(|(_, p)| self.placement * p)
            .ok_or_else(|| {
                ClearanceError::failed("point_inside", "the face has no point inside it")
            })
    }

    /// The outward unit normal at a point inside the face.
    pub(crate) fn normal(&self) -> Result<Vector3, ClearanceError> {
        let (_, p) = self
            .view
            .point_inside_local()
            .ok_or_else(|| ClearanceError::failed("normal", "the face has no point inside it"))?;
        self.normal_at(self.placement * p)
    }

    pub(crate) fn radius(&self) -> Option<f64> {
        self.view.surface_local().geometry.radius()
    }

    pub(crate) fn axis(&self) -> Result<Option<Axis>, ClearanceError> {
        self.view
            .axis_local()
            .map(|axis| axis.map(|axis| axis.moved(self.placement)))
            .map_err(|e| ClearanceError::face("axis", e))
    }
}
