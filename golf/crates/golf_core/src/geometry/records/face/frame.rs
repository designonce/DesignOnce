/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Part;
use golf_spaces::typed::Point;
use golf_spaces::typed::Vector;

use crate::geometry::AccessError;
use crate::geometry::DomainError;
use crate::geometry::FaceError;
use crate::geometry::FaceQuery;
use crate::geometry::UVmm;
use crate::geometry::typed;

impl<'a> FaceQuery<'a> {
    /// The face's surface, placed in the part's frame.
    ///
    /// # Errors
    ///
    /// The errors of [`body_placement`](Self::body_placement), and
    /// [`AccessError::InvalidPlacement`] when the placements do not compose into a finite one.
    pub fn surface(
        &self,
    ) -> Result<crate::geometry::PlacedOwnerRef<'a, crate::geometry::Surface>, AccessError> {
        self.surface_local()
            .moved(self.body_placement()?.rigid())
            .map_err(|_| AccessError::InvalidPlacement)
    }

    /// The face's surface, placed in the part's frame, in a shared pointer that does not borrow
    /// the part.
    ///
    /// # Errors
    ///
    /// As [`surface`](Self::surface).
    pub fn owned_surface(
        &self,
    ) -> Result<Arc<crate::geometry::Placed<crate::geometry::Surface>>, AccessError> {
        let at = self.surface()?.isometry;
        Ok(Arc::new(crate::geometry::Placed::from_storage(
            self.record().surface.pointer.clone(),
            at,
        )))
    }

    /// The face's centre of area, in the part's frame.
    ///
    /// # Errors
    ///
    /// A [`DomainError`] when the part cannot be read, the placement is missing, or the face's
    /// loops do not make a domain, and [`DomainError::NoArea`] when the face's area is zero.
    pub fn centre(&self) -> Result<Point<Part, 3>, DomainError> {
        Ok(self.body_placement()? * Point::from_raw(self.centre_local()?))
    }

    /// The [`try_point_inside_local`](Self::try_point_inside_local), with the point in the part's
    /// frame.
    ///
    /// # Errors
    ///
    /// A [`DomainError`] when the part cannot be read, the placement is missing, or the face's
    /// loops do not make a domain.
    pub fn point_inside(&self) -> Result<Option<(UVmm, Point<Part, 3>)>, DomainError> {
        let at = self.body_placement()?;
        Ok(self
            .try_point_inside_local()?
            .map(|(uv, p)| (uv, at * Point::from_raw(p))))
    }

    /// The face's outward unit normal at the surface parameters `uv`, in the part's frame; `None`
    /// where the surface has no normal.
    ///
    /// # Errors
    ///
    /// As [`surface`](Self::surface).
    pub fn normal(&self, uv: UVmm) -> Result<Option<Vector<Part, 3>>, AccessError> {
        Ok(self
            .surface()?
            .outward_normal(uv, self.same_sense())
            .map(Vector::from_raw))
    }

    /// The outward unit normal at the point of the surface nearest `point`, in the part's frame,
    /// whether or not that point is on the face.
    ///
    /// # Errors
    ///
    /// A [`FaceError`] when the placement is missing, the nearest point cannot be found, or the
    /// surface has no normal there.
    pub fn surface_normal_at(&self, point: Point<Part, 3>) -> Result<Vector<Part, 3>, FaceError> {
        Ok(Vector::from_raw(
            self.surface()?
                .outward_normal_at(point.raw(), self.same_sense())?,
        ))
    }

    /// The face's [`bounds_local`](Self::bounds_local), moved into the part's frame. The box is
    /// the one round the moved corners, so it may be larger than the face needs.
    ///
    /// # Errors
    ///
    /// A [`DomainError`] when the part cannot be read, the placement is missing, or the face's
    /// loops do not make a domain.
    pub fn bounds(&self) -> Result<typed::Bounds<Part>, DomainError> {
        let at = self.body_placement()?.rigid();
        Ok(typed::Bounds::from_raw(typed::placed_bounds(
            self.bounds_local()?,
            at,
        )))
    }

    /// A box in the part's frame that holds the face, grown by the rounding error of the
    /// placement. `None` when the placement is missing or the box is not finite.
    pub fn enclosing_bounds(&self) -> Option<typed::Bounds<Part>> {
        let bounds = self.enclosing_bounds_local()?;
        let at = self.body_placement().ok()?.rigid();
        typed::placed_enclosure(bounds, at).map(typed::Bounds::from_raw)
    }

    /// The box round the face in the part's frame, through its extreme points along each axis,
    /// for reports.
    ///
    /// # Errors
    ///
    /// A [`DomainError`] when the part cannot be read, the placement is missing, or the face's
    /// loops do not make a domain.
    /// [`DomainError::FacetsOffMesh`] when the face has facets but its surface is not a mesh.
    pub fn tight_bounds(&self) -> Result<typed::Bounds<Part>, DomainError> {
        let at = self.body_placement()?.rigid();
        if at.rotation() == golf_spaces::Rotation3::IDENTITY {
            return self
                .tight_bounds_local()
                .map(|b| typed::Bounds::from_raw(typed::placed_bounds(b, at)));
        }
        let bounds = self.placed_bounds_cache().get_or_try_init(at, || {
            let surface = self.surface()?;
            let domain = self.domain()?;
            let bounds = match (domain.as_ref(), surface.geometry.as_ref()) {
                (crate::geometry::FaceDomain::Parametric(d), g) => {
                    crate::geometry::tight_face_bounds(g, &surface.isometry, &d.domain, &|id| {
                        self.edge_curve_local(id)?.moved(at).ok()
                    })
                }
                (crate::geometry::FaceDomain::Facets(_), crate::geometry::Surface::Mesh(patch)) => {
                    patch.bounds(&surface.isometry)
                }
                _ => return Err(DomainError::FacetsOffMesh),
            };
            Ok(bounds)
        })?;
        Ok(typed::Bounds::from_raw(bounds))
    }

    /// The least and greatest of `p · direction` over the points `p` of the face in the part's
    /// frame, or `None` for a face with no loops.
    ///
    /// # Errors
    ///
    /// A [`DomainError`] when the part cannot be read, the placement is missing, or the face's
    /// loops do not make a domain.
    pub fn extent_along(
        &self,
        direction: Vector<Part, 3>,
    ) -> Result<Option<(f64, f64)>, DomainError> {
        let frame = self.body_placement()?.rigid();
        let shift = direction.raw().dot(frame.translation());
        Ok(self
            .extent_along_local(frame.inverse_transform_vector(direction.raw()))?
            .map(|(lo, hi)| (lo + shift, hi + shift)))
    }

    /// The least and greatest of `n · direction` over the face's outward unit normals `n` in the
    /// part's frame, or `None` for a mesh face or a face with no loops.
    ///
    /// # Errors
    ///
    /// A [`DomainError`] when the part cannot be read, the placement is missing, or the face's
    /// loops do not make a domain.
    pub fn normal_extent_along(
        &self,
        direction: Vector<Part, 3>,
    ) -> Result<Option<(f64, f64)>, DomainError> {
        let frame = self.body_placement()?.rigid();
        self.normal_extent_along_local(frame.inverse_transform_vector(direction.raw()))
    }

    /// The surface parameters of the point of the surface nearest `point`, in the part's frame,
    /// and whether that point is on the face, within the face's tolerance.
    ///
    /// # Errors
    ///
    /// A [`FaceError`] when the part cannot be read, the placement is missing, the face's loops do
    /// not make a domain, or the nearest point on the surface cannot be found.
    pub fn surface_uv(&self, point: Point<Part, 3>) -> Result<(UVmm, bool), FaceError> {
        let at = self.body_placement()?.rigid();
        self.surface_uv_local(at.inverse_transform_point(point.raw()))
    }

    /// The nearest point of the face to `point`, in the part's frame, with its surface
    /// parameters. When the nearest point of the surface is off the face, it is the nearest point
    /// of the face's edges.
    ///
    /// # Errors
    ///
    /// A [`FaceError`] when the part cannot be read, the placement is missing, the face's loops do
    /// not make a domain, or the nearest point on the surface cannot be found.
    pub fn nearest(&self, point: Point<Part, 3>) -> Result<(UVmm, Point<Part, 3>), FaceError> {
        let at = self.body_placement()?.rigid();
        let (uv, local) = self.nearest_local(at.inverse_transform_point(point.raw()))?;
        Ok((uv, Point::from_raw(at * local)))
    }

    /// The nearest point of the surface to `point`, in the part's frame, or `None` when it is off
    /// the face or when more than one surface point is equally near.
    ///
    /// # Errors
    ///
    /// A [`FaceError`] when the part cannot be read, the placement is missing, the face's loops do
    /// not make a domain, or the nearest point on the surface cannot be found.
    pub fn foot(&self, point: Point<Part, 3>) -> Result<Option<Point<Part, 3>>, FaceError> {
        let at = self.body_placement()?.rigid();
        Ok(self
            .foot_local(at.inverse_transform_point(point.raw()))?
            .map(|p| Point::from_raw(at * p)))
    }

    /// Whether the nearest point of the surface to `point`, in the part's frame, is inside the
    /// face and not on its boundary, within the face's tolerance.
    ///
    /// # Errors
    ///
    /// A [`FaceError`] when the part cannot be read, the placement is missing, the face's loops do
    /// not make a domain, or the nearest point on the surface cannot be found.
    pub fn strictly_holds(&self, point: Point<Part, 3>) -> Result<bool, FaceError> {
        self.strictly_holds_local(
            self.body_placement()?
                .rigid()
                .inverse_transform_point(point.raw()),
        )
    }

    /// The [`plane_frame_local`](Self::plane_frame_local) in the part's frame.
    ///
    /// # Errors
    ///
    /// A [`FaceError`] when the placement is missing or the face's box cannot be found.
    pub fn plane_frame(&self) -> Result<Option<typed::PlaneFrame<Part>>, FaceError> {
        Ok(
            Self::plane_from_bounds(self.surface()?, self.same_sense(), || {
                self.tight_bounds().map(typed::Bounds::raw)
            })?
            .map(typed::PlaneFrame::from_raw),
        )
    }

    /// The [`axis_local`](Self::axis_local) in the part's frame.
    ///
    /// # Errors
    ///
    /// A [`FaceError`] when the placement is missing or the face's box cannot be found.
    pub fn axis(&self) -> Result<Option<typed::Axis<Part>>, FaceError> {
        Ok(Self::axis_from_bounds(self.surface()?, || {
            self.tight_bounds().map(typed::Bounds::raw)
        })?
        .map(typed::Axis::from_raw))
    }

    /// The least and greatest distance along `axis`, in the part's frame, from its origin over the
    /// face, or `None` for a face with no loops.
    ///
    /// # Errors
    ///
    /// A [`FaceError`] when the part cannot be read, the placement is missing, or the face's loops
    /// do not make a domain.
    pub fn extent_along_axis(
        &self,
        axis: &typed::Axis<Part>,
    ) -> Result<Option<(f64, f64)>, FaceError> {
        let shift = axis.origin().raw().dot(axis.direction().raw());
        Ok(self
            .extent_along(axis.direction())?
            .map(|(lo, hi)| (lo - shift, hi - shift)))
    }

    /// Whether both faces turn about one axis or centre in the part's frame, within the larger of
    /// their tolerances. `false` when either surface does not turn about an axis or centre.
    ///
    /// # Errors
    ///
    /// A [`FaceError`] when either placement is missing or a face's box cannot be found.
    pub fn is_coaxial(&self, other: &Self) -> Result<bool, FaceError> {
        let (Some(a), Some(b)) = (
            self.surface()?.turned_about(),
            other.surface()?.turned_about(),
        ) else {
            return Ok(false);
        };
        Self::coaxial(a, b, self.tolerance().max(other.tolerance()), || {
            Ok(self.bounds()?.raw().union(&other.bounds()?.raw()))
        })
    }

    /// The [`parametric_geometry_local`](Self::parametric_geometry_local) in the part's frame.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read or the placement is missing.
    pub fn parametric_geometry(
        &self,
    ) -> Result<Option<crate::geometry::FaceGeometry<'a>>, AccessError> {
        let Some(mut geometry) = self.try_parametric_geometry_local()? else {
            return Ok(None);
        };
        let at = self.body_placement()?.rigid();
        geometry.surface = self.surface()?;
        geometry.bounds = geometry.bounds.map(|b| typed::placed_bounds(b, at));
        Ok(Some(geometry))
    }

    /// The [`ray_geometry_local`](Self::ray_geometry_local) in the part's frame.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read or the placement is missing.
    pub fn ray_geometry(&self) -> Result<Option<crate::geometry::FaceGeometry<'a>>, AccessError> {
        let at = self.body_placement()?.rigid();
        let Some(mut geometry) = self.try_ray_geometry_local()? else {
            return Ok(None);
        };
        geometry.surface = self.surface()?;
        geometry.bounds = geometry.bounds.map(|b| typed::placed_bounds(b, at));
        Ok(Some(geometry))
    }
}
