/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::geometry::Axis;
use crate::geometry::Placed;
use crate::geometry::ProjectError;
use crate::geometry::ProjectionRequest;
use crate::geometry::Stored;
use crate::geometry::Surface;
use crate::geometry::Turned;
use crate::geometry::UVmm;

impl<S: Stored<Surface>> Placed<Surface, S> {
    /// The point at `uv`, in the part frame.
    pub fn point(&self, uv: UVmm) -> Point3 {
        self.isometry * self.as_geometry().point(uv)
    }

    /// The point at `uv` and the surface's first derivatives by `u` and `v` there, in the part
    /// frame.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        let (point, derivatives) = self.as_geometry().point_and_derivatives(uv);
        (
            self.isometry * point,
            derivatives.map(|derivative| self.isometry.rotation() * derivative),
        )
    }

    /// The parameters of the nearest point to `point`, as [`Surface::project`] finds them.
    ///
    /// # Errors
    ///
    /// The [`ProjectError`] of [`Surface::project`].
    pub fn project(&self, point: &Point3, hint: Option<UVmm>) -> Result<UVmm, ProjectError> {
        self.as_geometry()
            .project(&self.isometry.inverse_transform_point(*point), hint)
    }

    /// The parameters of the nearest point to `p`, found to the accuracy `request` asks for, as
    /// [`Surface::project_for`] finds them.
    ///
    /// # Errors
    ///
    /// The [`ProjectError`] of [`Surface::project_for`].
    pub fn project_for(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        request: ProjectionRequest,
    ) -> Result<UVmm, ProjectError> {
        self.as_geometry()
            .project_for(&self.isometry.inverse_transform_point(*p), hint, request)
    }

    /// [`Self::project_for`], or where the request cannot be met, [`Self::project`], the ordinary
    /// projection.
    pub fn project_for_or(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        request: ProjectionRequest,
    ) -> Result<UVmm, ProjectError> {
        self.as_geometry().project_for_or_within(
            &self.isometry.inverse_transform_point(*p),
            hint,
            request,
            0.,
        )
    }

    /// The unnormalised surface normal, before face orientation.
    pub fn normal(&self, uv: UVmm) -> Vector3 {
        let [u, v] = self.as_geometry().derivatives(uv);
        self.isometry.rotation() * u.cross(v)
    }

    /// The unit normal at `uv`, reversed where `same_sense` is false; `None` where the surface has
    /// no normal there.
    pub fn outward_normal(&self, uv: UVmm, same_sense: bool) -> Option<Vector3> {
        let surface = self.as_geometry();
        let [u, v] = surface.derivatives(uv);
        let bound = match surface {
            Surface::Plane(_)
            | Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Sphere(_)
            | Surface::Torus(_)
            | Surface::Revolution(_) => f64::MIN_POSITIVE,
            _ => rounding::of(u.length_squared().max(v.length_squared())),
        };
        let n = (self.isometry.rotation() * u.cross(v)).try_normalize_over(bound)?;
        Some(if same_sense { n } else { -n })
    }

    /// The unit normal at the nearest point to `point`, reversed where `same_sense` is false.
    ///
    /// # Errors
    ///
    /// - [`NormalError::Project`](crate::geometry::NormalError::Project) when the projection
    ///   fails.
    /// - [`NormalError::NoNormal`](crate::geometry::NormalError::NoNormal) when the surface has
    ///   no normal there.
    pub fn outward_normal_at(
        &self,
        point: Point3,
        same_sense: bool,
    ) -> Result<Vector3, crate::geometry::NormalError> {
        self.outward_normal(self.project(&point, None)?, same_sense)
            .ok_or(crate::geometry::NormalError::NoNormal)
    }

    /// The unnormalised normal, before face orientation, at the nearest point to `point`.
    ///
    /// # Errors
    ///
    /// The [`ProjectError`] of [`Self::project`].
    pub fn normal_at(&self, point: Point3) -> Result<Vector3, ProjectError> {
        Ok(self.normal(self.project(&point, None)?))
    }

    /// The axis a cylinder, cone, torus or surface of revolution is turned about, or a sphere's
    /// centre; `None` for other surfaces.
    pub fn turned_about(&self) -> Option<Turned> {
        let origin = self.isometry.transform_point(Point3::ZERO);
        match self.as_geometry() {
            Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Torus(_)
            | Surface::Revolution(_) => Some(Turned::Axis(Axis::Z.moved(self.isometry))),
            Surface::Sphere(_) => Some(Turned::Centre(origin)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::NurbsSurface;

    #[test]
    fn a_patch_needs_separate_tangent_directions_for_a_normal() {
        let normal = |rise| {
            let knots = crate::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
                .expect("linear knots");
            let v = Vector3::new(1., rise, 0.);
            let patch = crate::nurbs::NurbsSurface::new(
                knots.clone(),
                knots,
                vec![Point3::ZERO, v, Point3::X, Point3::X + v],
                None,
            )
            .expect("four control points");
            let surface = Surface::Nurbs(Box::new(NurbsSurface::new(patch)));
            Placed::new(surface, golf_spaces::Rigid::IDENTITY)
                .outward_normal(UVmm::new(0., 0.), true)
        };
        assert_eq!(normal(0.5e-12), None);
        assert_eq!(normal(2e-12), Some(Vector3::Z));
    }
}
