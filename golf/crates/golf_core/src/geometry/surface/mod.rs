/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Surfaces in a standard position about the origin, with local z as their axis where they have
//! one.

mod bounds;
pub(in crate::geometry) use bounds::Spacing;
mod cells;
mod closure;
mod collapse;
mod cone;
mod cylinder;
mod derivatives;
pub(in crate::geometry) use derivatives::sin_cos_derivatives;
mod extrusion;
mod helicoid;
mod hierarchy;
mod iso_circles;
mod kind;
mod limit_normal;
mod loft;
mod mesh;
mod nurbs;
mod offset;
pub(in crate::geometry) mod offset_bounds;
pub(in crate::geometry) use offset::trig_ranges;
mod offset_construct;
mod plane;
mod profile;
mod recognise;
mod revolution;
mod search;
mod sphere;
mod stationary;
mod sweep;
mod torus;

use core::f64::consts::FRAC_PI_2;

pub use closure::SeamContinuity;
pub use cone::Cone;
pub use cylinder::Cylinder;
pub use extrusion::Extrusion;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
pub use helicoid::Helicoid;
pub use hierarchy::CONE_LIMITS;
pub use hierarchy::CYLINDER_LIMITS;
pub use hierarchy::EXTRUSION_LIMITS;
pub use hierarchy::NURBS_SURFACE_LIMITS;
pub use hierarchy::OFFSET_LIMITS;
pub use hierarchy::QuadBounds;
pub use hierarchy::QuadLeaf;
pub use hierarchy::QuadLimits;
pub use hierarchy::REVOLUTION_LIMITS;
pub use hierarchy::SPHERE_LIMITS;
pub use hierarchy::SurfaceHierarchy;
pub use hierarchy::TORUS_LIMITS;
pub use kind::SurfaceKind;
pub use limit_normal::limit_normal;
pub use loft::Loft;
pub use loft::LoftSection;
pub use loft::LoftSpline;
pub use mesh::MeshPatch;
pub use nurbs::CanalPiece;
pub use nurbs::CanalRecord;
pub use nurbs::NurbsSurface;
pub use offset::Offset;
pub use offset::OffsetBases;
pub use offset::OffsetOptions;
pub use offset::TurnedOver;
pub use offset_construct::OffsetParameters;
pub use offset_construct::OffsetSurface;
pub use offset_construct::offset_extrusion;
pub use offset_construct::offset_surface;
pub use plane::Plane;
pub use recognise::Recognised;
pub use revolution::Revolution;
pub use search::SEARCH_LIMIT;
pub use sphere::Sphere;
pub use sweep::Sweep;
pub use torus::Torus;

use crate::geometry::GeometryError;
use crate::geometry::ProjectError;
use crate::geometry::UVmm;
pub use crate::nurbs::SurfaceBounds;

/// A surface along `u` at one `v`, from [`Surface::row`], for evaluating many points at that `v`.
pub struct SurfaceRow<'s>(Row<'s>);

enum Row<'s> {
    Nurbs(crate::nurbs::SurfaceRow<'s>),
    /// The profile's point and tangent at the row's `v`.
    Revolution(&'s Revolution, (Point2, Vector2)),
    /// Each point evaluated alone, at this `v`.
    Point(&'s Surface, f64),
}

impl SurfaceRow<'_> {
    /// Moves the row to `v`.
    pub fn move_to(&mut self, v: f64) {
        match &mut self.0 {
            Row::Nurbs(row) => row.move_to(v),
            Row::Revolution(surface, at) => *at = surface.section_and_tangent(v),
            Row::Point(_, at) => *at = v,
        }
    }

    /// [`Surface::point_and_derivatives`] at `u` and the row's `v`, to rounding.
    pub fn point_and_derivatives(&self, u: f64) -> (Point3, [Vector3; 2]) {
        match &self.0 {
            Row::Nurbs(row) => row.point_and_derivatives(u),
            Row::Revolution(surface, at) => {
                surface.point_and_derivatives_turned(*at, surface.turn(u))
            }
            Row::Point(surface, v) => surface.point_and_derivatives(UVmm::new(u, *v)),
        }
    }

    /// [`Self::point_and_derivatives`] at `u`, prepared by [`Surface::row_u`] on the row's
    /// surface.
    pub fn point_and_derivatives_with(&self, u: &RowU) -> (Point3, [Vector3; 2]) {
        match (&self.0, &u.basis, u.turn) {
            (Row::Nurbs(row), Some(basis), _) => row.point_and_derivatives_with(basis),
            (Row::Revolution(surface, at), _, Some(turn)) => {
                surface.point_and_derivatives_turned(*at, turn)
            }
            _ => self.point_and_derivatives(u.u),
        }
    }
}

/// A `u` prepared once for evaluating rows there, from [`Surface::row_u`].
#[derive(Clone, Copy, Debug)]
pub struct RowU {
    u: f64,
    /// A NURBS's basis functions at `u`.
    basis: Option<crate::nurbs::RowBasis>,
    /// A surface of revolution's sine and cosine of the angle at `u`.
    turn: Option<(f64, f64)>,
}

/// A surface in its standard position about the origin, with local z as its axis where it has
/// one, evaluated at a [`UVmm`].
///
/// A [`Placed`](crate::geometry::Placed) surface puts one in a part. A face of a part is an area
/// of one placed surface.
#[derive(Clone, Debug)]
pub enum Surface {
    /// The xy plane.
    Plane(Plane),
    /// A cylinder about z.
    Cylinder(Cylinder),
    /// A cone about z.
    Cone(Cone),
    /// A sphere about the origin, with poles on z.
    Sphere(Sphere),
    /// A ring torus about z.
    Torus(Torus),
    /// A profile curve turned about z.
    Revolution(Box<Revolution>),
    /// A curve in the plane z = 0, moved along z.
    Extrusion(Box<Extrusion>),
    /// A surface through a sequence of section curves.
    Loft(Box<Loft>),
    /// A profile carried along a path.
    Sweep(Box<Sweep>),
    /// A profile turned about z while it rises along it.
    Helicoid(Box<Helicoid>),
    /// Another surface moved a distance along its normal.
    Offset(Box<Offset>),
    /// A mesh face's triangles.
    Mesh(std::sync::Arc<MeshPatch>),
    /// A NURBS surface.
    Nurbs(NurbsSurface),
}

impl Surface {
    /// The surface carried on `margin` past each side of its parameters that does not close on
    /// itself, the same surface where it was, and how far its `u` and `v` moved: a point at `uv`
    /// before is at `uv` plus that. `None` for a kind that is not carried on, a NURBS surface or an
    /// extrusion of a NURBS section, or where a weight carried on would not be positive.
    pub fn extended(&self, margin: f64) -> Option<(Surface, [f64; 2])> {
        match self {
            Surface::Nurbs(s) => {
                let nurbs = s.spline();
                let open = |closed: bool| if closed { (0., 0.) } else { (margin, margin) };
                let longer = nurbs
                    .extended(
                        open(nurbs.u_knots().is_closed()),
                        open(nurbs.v_knots().is_closed()),
                    )
                    .ok()?;
                Some((Surface::Nurbs(NurbsSurface::new(longer)), [0., 0.]))
            }
            Surface::Extrusion(s) => {
                let crate::geometry::Curve::Nurbs(section) = s.section() else {
                    return None;
                };
                let nurbs = section.spline();
                let before = if nurbs.knots().is_closed() {
                    0.
                } else {
                    margin
                };
                let longer = nurbs.extended(before, before).ok()?;
                let section =
                    crate::geometry::Curve::Nurbs(crate::geometry::NurbsCurve::new(longer).ok()?);
                let extrusion = Extrusion::from_placed(section, s.placed()).ok()?;
                Some((Surface::Extrusion(Box::new(extrusion)), [before, 0.]))
            }
            _ => None,
        }
    }

    /// The point at `uv`, in the surface's standard position.
    pub fn point(&self, uv: UVmm) -> Point3 {
        match self {
            Surface::Plane(_) => Point3::new(uv.u(), uv.v(), 0.),
            Surface::Cylinder(s) => s.point(uv),
            Surface::Cone(s) => s.point(uv),
            Surface::Sphere(s) => s.point(uv),
            Surface::Torus(s) => s.point(uv),
            Surface::Revolution(s) => s.point(uv),
            Surface::Extrusion(s) => s.point(uv),
            Surface::Loft(s) => s.point(uv),
            Surface::Sweep(s) => s.point(uv),
            Surface::Helicoid(s) => s.point(uv),
            Surface::Offset(s) => s.point(uv),
            Surface::Mesh(s) => s.point(uv),
            Surface::Nurbs(s) => s.point(uv),
        }
    }

    /// The derivatives of [`Self::point`] by `u` and by `v`.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        match self {
            Surface::Plane(_) => [Vector3::X, Vector3::Y],
            Surface::Cylinder(s) => s.derivatives(uv),
            Surface::Cone(s) => s.derivatives(uv),
            Surface::Sphere(s) => s.derivatives(uv),
            Surface::Torus(s) => s.derivatives(uv),
            Surface::Revolution(s) => s.derivatives(uv),
            Surface::Extrusion(s) => s.derivatives(uv),
            Surface::Loft(s) => s.derivatives(uv),
            Surface::Sweep(s) => s.derivatives(uv),
            Surface::Helicoid(s) => s.derivatives(uv),
            Surface::Offset(s) => s.derivatives(uv),
            Surface::Mesh(s) => s.derivatives(uv),
            Surface::Nurbs(s) => s.derivatives(uv),
        }
    }

    /// [`Self::point`] and [`Self::derivatives`] together, sharing what they both evaluate.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        match self {
            Surface::Cylinder(s) => s.point_and_derivatives(uv),
            Surface::Cone(s) => s.point_and_derivatives(uv),
            Surface::Sphere(s) => s.point_and_derivatives(uv),
            Surface::Torus(s) => s.point_and_derivatives(uv),
            Surface::Revolution(s) => s.point_and_derivatives(uv),
            Surface::Nurbs(s) => s.point_and_derivatives(uv),
            Surface::Sweep(s) => s.point_and_derivatives(uv),
            Surface::Helicoid(s) => s.point_and_derivatives(uv),
            Surface::Offset(s) => s.point_and_derivatives(uv),
            Surface::Loft(s) => s.point_and_derivatives(uv),
            _ => (self.point(uv), self.derivatives(uv)),
        }
    }

    /// The surface along `u` at `v`. A NURBS works out its `v` basis once for the row, and a
    /// surface of revolution its profile; other surfaces evaluate each point alone.
    pub fn row(&self, v: f64) -> SurfaceRow<'_> {
        SurfaceRow(match self {
            Surface::Nurbs(s) => Row::Nurbs(s.spline().row(v)),
            Surface::Revolution(s) => Row::Revolution(s, s.section_and_tangent(v)),
            _ => Row::Point(self, v),
        })
    }

    /// `u` prepared for evaluating rows there again: a NURBS works out its `u` basis once, and a
    /// surface of revolution its angle's sine and cosine.
    pub fn row_u(&self, u: f64) -> RowU {
        RowU {
            u,
            basis: match self {
                Surface::Nurbs(s) => Some(s.spline().row_basis(u)),
                _ => None,
            },
            turn: match self {
                Surface::Revolution(s) => Some(s.turn(u)),
                _ => None,
            },
        }
    }

    /// Whether [`Self::second_bounds`] evaluates the surface many times over the box, rather than
    /// in a few steps.
    pub fn costly_bounds(&self) -> bool {
        match self {
            Surface::Revolution(_)
            | Surface::Loft(_)
            | Surface::Sweep(_)
            | Surface::Helicoid(_)
            | Surface::Offset(_) => true,
            Surface::Extrusion(s) => s.second_bound(0., 0.).is_none(),
            Surface::Plane(_)
            | Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Sphere(_)
            | Surface::Torus(_)
            | Surface::Mesh(_)
            | Surface::Nurbs(_) => false,
        }
    }

    /// The rectangle of parameters a projection onto the surface stays inside, a NURBS's, a loft's,
    /// a sweep's, an offset's or an extrusion's of an open NURBS section, so that past it no point
    /// of the surface is found; `None` for surfaces whose projections run on past their parameters.
    pub fn clamped_rectangle(&self) -> Option<[UVmm; 2]> {
        match self {
            Surface::Extrusion(s) => s.clamped_rectangle(),
            Surface::Loft(s) => Some(s.rectangle()),
            Surface::Sweep(s) => Some(s.rectangle()),
            Surface::Helicoid(s) => Some(s.rectangle()),
            Surface::Offset(o) => Some(o.rectangle()),
            Surface::Nurbs(n) => {
                let (lo, hi) = n.spline().domain();
                Some([UVmm(lo), UVmm(hi)])
            }
            _ => None,
        }
    }

    /// The period of `u` and of `v`, where they have one.
    pub fn periods(&self) -> [Option<f64>; 2] {
        match self {
            Surface::Plane(_) => [None, None],
            Surface::Cylinder(s) => [Some(s.u_period()), None],
            Surface::Cone(s) => [Some(s.u_period()), None],
            Surface::Sphere(s) => [Some(s.u_period()), None],
            Surface::Torus(s) => s.periods(),
            Surface::Revolution(s) => s.periods(),
            Surface::Extrusion(s) => s.periods(),
            Surface::Loft(s) => s.periods(),
            Surface::Sweep(s) => s.periods(),
            Surface::Helicoid(s) => s.periods(),
            Surface::Offset(s) => s.periods(),
            Surface::Mesh(_) => [None, None],
            Surface::Nurbs(s) => s.periods(),
        }
    }

    /// The values of `u` and of `v` where a NURBS surface, or the NURBS section of an extrusion or
    /// profile of a surface of revolution, has a crease, inside its domain or at the start of a
    /// closed one. Other surfaces have none.
    pub fn crease_lines(&self) -> [Vec<f64>; 2] {
        let of_curve = |curve: &crate::geometry::Curve<Vector2>| match curve {
            crate::geometry::Curve::Nurbs(c) => c.spline().knots().creases().to_vec(),
            _ => Vec::new(),
        };
        match self {
            Surface::Nurbs(n) => {
                [n.spline().u_knots(), n.spline().v_knots()].map(|knots| knots.creases().to_vec())
            }
            Surface::Extrusion(e) => [of_curve(e.section()), Vec::new()],
            Surface::Revolution(r) => [Vec::new(), of_curve(r.profile())],
            Surface::Helicoid(h) => [Vec::new(), of_curve(h.profile().curve())],
            _ => [Vec::new(), Vec::new()],
        }
    }

    /// The value of `u` and of `v` at each of its low and high sides where the surface collapses
    /// to a point within `tolerance`, as at a pole or an apex.
    pub fn singularities(&self, tolerance: f64) -> [[Option<f64>; 2]; 2] {
        match self {
            Surface::Sphere(s) => [
                [None, None],
                [Some(-FRAC_PI_2 * s.radius()), Some(FRAC_PI_2 * s.radius())],
            ],
            Surface::Cone(c) => match c.apex() {
                Some(apex) if c.half_angle() > 0. => [[None, None], [Some(apex), None]],
                Some(apex) => [[None, None], [None, Some(apex)]],
                None => [[None; 2]; 2],
            },
            Surface::Nurbs(n) => {
                let degenerate = n.spline().degenerate_edges_within(tolerance);
                [degenerate.u, degenerate.v]
            }
            Surface::Revolution(s) => [[None, None], s.poles(tolerance)],
            Surface::Plane(_)
            | Surface::Cylinder(_)
            | Surface::Torus(_)
            | Surface::Extrusion(_)
            | Surface::Loft(_)
            | Surface::Sweep(_)
            | Surface::Helicoid(_)
            | Surface::Offset(_)
            | Surface::Mesh(_) => [[None; 2]; 2],
        }
    }

    /// The point each side in [`Self::singularities`] collapses to.
    pub fn singular_points(&self, tolerance: f64) -> Vec<Point3> {
        // Any value of the other parameter in the surface's domain gives the point.
        let inside = match self {
            Surface::Nurbs(n) => n.spline().domain().0,
            _ => golf_spaces::Point2::ZERO,
        };
        let singular = self.singularities(tolerance);
        [0, 1]
            .into_iter()
            .flat_map(|axis| {
                singular[axis]
                    .into_iter()
                    .flatten()
                    .map(move |at| (axis, at))
            })
            .map(|(axis, at)| {
                let mut uv = inside;
                uv[axis] = at;
                self.point(UVmm(uv))
            })
            .collect()
    }

    /// The surface with its lengths times `by` about its origin, each parameter running `by` times
    /// as far: a plane, cylinder, cone with a radius at `v = 0`, sphere, torus or NURBS surface of
    /// the same kind; [`GeometryError::UnsupportedSurface`] for other kinds.
    pub fn sized(&self, by: f64) -> Result<Surface, GeometryError> {
        Ok(match self {
            Surface::Plane(p) => Surface::Plane(*p),
            Surface::Cylinder(c) => Surface::Cylinder(Cylinder::new(c.radius() * by)?),
            Surface::Cone(c) if c.radius() != 0. => {
                Surface::Cone(Cone::new(c.radius() * by, c.half_angle())?)
            }
            Surface::Sphere(s) => Surface::Sphere(Sphere::new(s.radius() * by)?),
            Surface::Torus(t) => {
                Surface::Torus(Torus::new(t.major_radius() * by, t.minor_radius() * by)?)
            }
            Surface::Nurbs(n) => {
                let scaled = n.spline().scaled(by)?;
                let (min, max) = scaled.domain();
                Surface::Nurbs(NurbsSurface::new(
                    scaled.reparameterized((min.x * by, max.x * by), (min.y * by, max.y * by))?,
                ))
            }
            _ => return Err(GeometryError::UnsupportedSurface),
        })
    }

    /// The parameters of the point on the surface nearest `p`. With a `hint`, each periodic
    /// parameter is the one in the period nearest the hint.
    pub fn project(&self, p: &Point3, hint: Option<UVmm>) -> Result<UVmm, ProjectError> {
        self.project_within(p, hint, 0.)
    }

    /// As [`Self::project_within`] from `hint`, for a point known to be nearest near it: a NURBS,
    /// loft, sweep or offset is only refined from the hint, a loft, sweep or offset searched over
    /// only where Newton steps from the hint do not settle.
    pub fn refine_from(
        &self,
        p: &Point3,
        hint: UVmm,
        tolerance: f64,
    ) -> Result<UVmm, ProjectError> {
        let uv = match self {
            Surface::Nurbs(s) => s.refine_from(p, hint, tolerance),
            Surface::Loft(s) => s.refine_from(p, hint)?,
            Surface::Sweep(s) => s.refine_from(p, hint)?,
            Surface::Helicoid(s) => s.refine_from(p, hint)?,
            Surface::Offset(s) => s.refine_from(p, hint)?,
            _ => return self.project_within(p, Some(hint), tolerance),
        };
        Ok(uv.nearest_period(hint, self.periods()))
    }

    /// A NURBS surface or profile, loft, sweep or offset projection works to the requested
    /// accuracy.
    pub fn project_for(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        request: crate::geometry::ProjectionRequest,
    ) -> Result<UVmm, ProjectError> {
        self.project_for_limited(p, hint, request, SEARCH_LIMIT)
    }

    /// [`Self::project_for`], where a search over a NURBS surface fails with
    /// [`ProjectError::SearchLimit`] once it examines more than `limit` parts of it.
    pub fn project_for_limited(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        request: crate::geometry::ProjectionRequest,
        limit: usize,
    ) -> Result<UVmm, ProjectError> {
        let with_period = |uv: UVmm| hint.map_or(uv, |h| uv.nearest_period(h, self.periods()));
        let nurbs = match self {
            Self::Extrusion(s) => return s.project(p, hint, Some(request)).map(with_period),
            Self::Revolution(s) => return s.project(p, hint, Some(request)).map(with_period),
            Self::Loft(s) => {
                return search::project_cells_with(
                    s.as_ref(),
                    s.hierarchy(),
                    p,
                    hint,
                    Some(request),
                )
                .map(with_period);
            }
            Self::Sweep(s) => {
                return search::project_cells_with(
                    s.as_ref(),
                    s.hierarchy(),
                    p,
                    hint,
                    Some(request),
                )
                .map(with_period);
            }
            Self::Helicoid(s) => {
                return search::project_cells_with(
                    s.as_ref(),
                    s.hierarchy(),
                    p,
                    hint,
                    Some(request),
                )
                .map(with_period);
            }
            Self::Offset(s) => {
                return search::project_cells_with(
                    s.as_ref(),
                    s.hierarchy(),
                    p,
                    hint,
                    Some(request),
                )
                .map(with_period);
            }
            Self::Nurbs(s) => s,
            _ => return self.project(p, hint),
        };
        let rule = crate::nurbs::ProjectionStop::Requested(request);
        let found = match hint {
            None => search::nearest_with_stop(nurbs, p, rule, limit)?,
            Some(h) => match search::near_with_stop(nurbs, p, h.0, rule) {
                Ok(found) => found,
                Err(local) => search::nearest_with_hinted(nurbs, p, local, rule, limit)?,
            },
        };
        if !found.ending.settled() {
            return Err(ProjectError::Unsettled);
        }
        let uv = UVmm(found.uv);
        Ok(with_period(uv))
    }

    /// [`Self::project_for`], or where the request cannot be met, [`Self::project_within`] to
    /// `tolerance`, the ordinary projection.
    pub fn project_for_or_within(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        request: crate::geometry::ProjectionRequest,
        tolerance: f64,
    ) -> Result<UVmm, ProjectError> {
        match self.project_for(p, hint, request) {
            Err(ProjectError::Unsettled) => self.project_within(p, hint, tolerance),
            found => found,
        }
    }

    /// As [`Self::project`], where the point is known only to within `tolerance`: a surface found
    /// by searching works to the larger of that and its own, and closed forms are exact anyway.
    pub fn project_within(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        tolerance: f64,
    ) -> Result<UVmm, ProjectError> {
        self.project_within_limited(p, hint, tolerance, SEARCH_LIMIT)
    }

    /// [`Self::project_within`], where a search over a NURBS surface fails with
    /// [`ProjectError::SearchLimit`] once it examines more than `limit` parts of it.
    pub fn project_within_limited(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        tolerance: f64,
        limit: usize,
    ) -> Result<UVmm, ProjectError> {
        let uv = match self {
            Surface::Plane(_) => UVmm::new(p.x, p.y),
            Surface::Cylinder(s) => s.project(p, hint)?,
            Surface::Cone(s) => s.project(p, hint)?,
            Surface::Sphere(s) => s.project(p, hint)?,
            Surface::Torus(s) => s.project(p, hint)?,
            Surface::Revolution(s) => s.project(p, hint, None)?,
            Surface::Extrusion(s) => s.project(p, hint, None)?,
            Surface::Loft(s) => s.project(p, hint)?,
            Surface::Sweep(s) => s.project(p, hint)?,
            Surface::Helicoid(s) => s.project(p, hint)?,
            Surface::Offset(s) => s.project(p, hint)?,
            Surface::Mesh(s) => s.project(p),
            Surface::Nurbs(s) => s.project(p, hint, tolerance, limit)?,
        };
        Ok(match hint {
            Some(hint) => uv.nearest_period(hint, self.periods()),
            None => uv,
        })
    }
}

impl From<Plane> for Surface {
    fn from(s: Plane) -> Self {
        Surface::Plane(s)
    }
}

impl From<Cylinder> for Surface {
    fn from(s: Cylinder) -> Self {
        Surface::Cylinder(s)
    }
}

impl From<Cone> for Surface {
    fn from(s: Cone) -> Self {
        Surface::Cone(s)
    }
}

impl From<Sphere> for Surface {
    fn from(s: Sphere) -> Self {
        Surface::Sphere(s)
    }
}

impl From<Torus> for Surface {
    fn from(s: Torus) -> Self {
        Surface::Torus(s)
    }
}

impl From<Revolution> for Surface {
    fn from(s: Revolution) -> Self {
        Surface::Revolution(Box::new(s))
    }
}

impl From<Loft> for Surface {
    fn from(s: Loft) -> Self {
        Surface::Loft(Box::new(s))
    }
}

impl From<Sweep> for Surface {
    fn from(s: Sweep) -> Self {
        Surface::Sweep(Box::new(s))
    }
}

impl From<Helicoid> for Surface {
    fn from(s: Helicoid) -> Self {
        Surface::Helicoid(Box::new(s))
    }
}

impl From<Offset> for Surface {
    fn from(s: Offset) -> Self {
        Surface::Offset(Box::new(s))
    }
}

impl From<NurbsSurface> for Surface {
    fn from(s: NurbsSurface) -> Self {
        Surface::Nurbs(s)
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_1_SQRT_2;
    use core::f64::consts::PI;

    use golf_spaces::Isometry2;
    use golf_spaces::Point2;
    use golf_spaces::Vector2;

    use super::*;
    use crate::geometry::Curve;
    use crate::geometry::ProjectionRequest;

    #[test]
    fn plane_through_the_axes_is_not_moved() {
        let (_, isometry) = Plane::through(
            Point3::ZERO,
            Point3::new(1., 0., 0.),
            Point3::new(0., 1., 0.),
        )
        .expect("the points are not on one line");
        assert_eq!(isometry, golf_spaces::Isometry3::IDENTITY);
    }

    #[test]
    fn sphere_projection_needs_a_hint_at_a_pole() {
        const RADIUS: f64 = 2.;
        const EXPECTED: UVmm = UVmm(golf_spaces::Point2::new(1.5, PI));
        const EXPECTED_WITHOUT_HINT: Result<UVmm, ProjectError> = Err(ProjectError::Ambiguous);
        let sphere = Surface::Sphere(Sphere::new(RADIUS).expect("radius is positive"));
        let pole = Point3::new(0., 0., RADIUS);
        assert_eq!(
            sphere.project(&pole, Some(UVmm::new(1.5, 0.))),
            Ok(EXPECTED)
        );
        assert_eq!(sphere.project(&pole, None), EXPECTED_WITHOUT_HINT);
    }

    #[test]
    fn a_surface_of_a_nurbs_profile_projects_to_the_requested_foot() {
        const NEED: f64 = 1e-3;
        const NEAR_CENTRE: f64 = 1e-10;
        const FINE_FOOT: f64 = 1e-12;
        let arc = crate::nurbs::Spline::new(
            crate::nurbs::KnotVector::bezier(2).expect("quadratic knots"),
            vec![Point2::X, Point2::ONE, Point2::Y],
            Some(vec![1., FRAC_1_SQRT_2, 1.]),
        )
        .expect("a quarter circle");
        let curve =
            Curve::Nurbs(crate::geometry::NurbsCurve::new(arc).expect("a unit parameter span"));
        let extrusion: Surface = Extrusion::new(curve.clone(), Isometry2::IDENTITY)
            .expect("a quarter cylinder")
            .into();
        let revolution: Surface = Revolution::new(curve, Isometry2::translation(2., 0.))
            .expect("a quarter torus")
            .into();
        let radial = Vector2::new(3f64.sqrt() / 2., 0.5);
        for radius in [NEAR_CENTRE, 0.5, 1.] {
            let p = radius * radial;
            for (surface, query, foot) in [
                (&extrusion, p.extend(3.), radial.extend(3.)),
                (
                    &revolution,
                    Point3::new(2. + p.x, 0., p.y),
                    Point3::new(2. + radial.x, 0., radial.y),
                ),
            ] {
                if radius == NEAR_CENTRE {
                    assert_eq!(
                        surface.project_for(&query, None, ProjectionRequest::Foot(FINE_FOOT)),
                        Err(ProjectError::Unsettled)
                    );
                    let uv = surface
                        .project_for(&query, None, ProjectionRequest::Distance(NEED))
                        .expect("the distance is resolved near the centre");
                    assert!(((surface.point(uv) - query).length() - (1. - radius)).abs() <= NEED);
                    continue;
                }
                let uv = surface
                    .project_for(&query, None, ProjectionRequest::Foot(NEED))
                    .expect("the foot is resolved to the requested accuracy");
                assert!((surface.point(uv) - foot).length() <= NEED);
            }
        }
    }

    /// A profile 28 of its lengths from the axis, where a profile parameter cannot be resolved to
    /// the rounding of its span, still projects.
    #[test]
    fn a_point_on_a_short_revolved_profile_far_from_the_axis_projects() {
        let raw = crate::nurbs::Spline::new(
            crate::nurbs::KnotVector::bezier(2).expect("quadratic knots"),
            vec![
                Point2::new(200., 0.),
                Point2::new(200.5, 1.5),
                Point2::new(200., 3.),
            ],
            None,
        )
        .expect("a quadratic")
        .parameterized_by_length()
        .expect("the profile has length")
        .0;
        let profile = Curve::Nurbs(crate::geometry::NurbsCurve::new(raw).expect("starts at zero"));
        let span = profile.span();
        let surface: Surface = Revolution::new(profile, Isometry2::IDENTITY)
            .expect("off the axis")
            .into();
        let on = surface.point(UVmm::new(0.3, span / 3.));
        assert!(surface.project(&on, None).is_ok());
        assert!(surface.project_within(&on, None, 1e-8).is_ok());
    }

    /// The ordinary projections of an extrusion, a revolution and a mapped curve on the NURBS
    /// quarter circle give a point near its centre, where a fine foot cannot be resolved.
    #[test]
    fn ordinary_projections_on_a_nurbs_profile_near_its_centre_give_a_point() {
        let arc = crate::nurbs::Spline::new(
            crate::nurbs::KnotVector::bezier(2).expect("quadratic knots"),
            vec![Point2::X, Point2::ONE, Point2::Y],
            Some(vec![1., FRAC_1_SQRT_2, 1.]),
        )
        .expect("a quarter circle");
        let curve =
            Curve::Nurbs(crate::geometry::NurbsCurve::new(arc).expect("a unit parameter span"));
        let identity = crate::nurbs::Spline::new(
            crate::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots"),
            vec![
                golf_spaces::Vector1::new(0.),
                golf_spaces::Vector1::new(curve.span()),
            ],
            None,
        )
        .expect("a linear map");
        let mapped =
            Curve::Mapped(crate::geometry::Mapped::new(curve.clone(), identity).expect("one map"));
        let extrusion: Surface = Extrusion::new(curve.clone(), Isometry2::IDENTITY)
            .expect("a quarter cylinder")
            .into();
        let revolution: Surface = Revolution::new(curve, Isometry2::translation(2., 0.))
            .expect("a quarter torus")
            .into();
        let p = 1e-10 * Vector2::new(3f64.sqrt() / 2., 0.5);
        for (surface, query) in [
            (&extrusion, p.extend(3.)),
            (&revolution, Point3::new(2. + p.x, 0., p.y)),
        ] {
            assert!(surface.project(&query, None).is_ok());
            assert!(surface.project_within(&query, None, 1e-12).is_ok());
        }
        assert!(mapped.project(&p, None).is_ok());
    }
}
