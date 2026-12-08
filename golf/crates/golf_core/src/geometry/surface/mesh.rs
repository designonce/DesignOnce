/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_bvh::Aabb;
use golf_facets::FacetBody;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Matrix3;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::geometry::Isometry;
use crate::geometry::UVmm;

/// The triangles of a mesh face, each anticlockwise about the face's outward side.
/// A mesh has no parameters of its own. For generic code, `point`, `derivatives` and `project` use
/// each triangle's own plane coordinates, laid side by side along `u` far enough apart not to
/// overlap: so they agree with each other, and the normal at a point is its nearest triangle's.
/// Measurements are exact over the triangles.
#[derive(Clone, Debug)]
pub struct MeshPatch {
    facets: FacetBody,
    /// The centre of the patch's area.
    centre: Point3,
    /// How far apart along `u` the triangles' plane coordinates start.
    stride: f64,
}

impl MeshPatch {
    /// The patch of the triangles of `facets`.
    pub fn new(facets: FacetBody) -> Self {
        let (mut centre, mut area) = (Vector3::ZERO, 0.);
        for t in 0..facets.triangles().len() {
            let [a, b, c] = facets.triangle(t);
            let size = (b - a).cross(c - a).length() / 2.;
            centre += (a + b + c) / 3. * size;
            area += size;
        }
        let centre = match area > 0. {
            true => centre / area,
            false => Vector3::ZERO,
        };
        let size = facets.bounds();
        let stride = 2. * (size.max - size.min).length().max(0.) + 1.;
        Self {
            facets,
            centre,
            stride: if stride.is_finite() { stride } else { 1. },
        }
    }

    /// The triangles.
    pub fn facets(&self) -> &FacetBody {
        &self.facets
    }

    /// Triangle `t`'s plane: from its first corner, along its first side, and across it so that
    /// its normal is the triangle's.
    fn frame(&self, t: usize) -> Isometry<3> {
        let [a, b, c] = self.facets.triangle(t);
        let corner = rounding::size_of([a, b, c]);
        let (ab, ac) = (b - a, c - a);
        let x = ab
            .try_normalize_over(rounding::of(corner))
            .unwrap_or(Vector3::X);
        let n = ab
            .cross(ac)
            .try_normalize_over(rounding::of_triangle([a, b, c]))
            .unwrap_or_else(|| {
                x.cross(Vector3::Y)
                    .try_normalize_over(rounding::of(1.))
                    .unwrap_or(Vector3::Z)
            });
        let rotation = Rotation3::from_mat3(&Matrix3::from_cols(x, n.cross(x), n));
        Isometry3::from_parts(a, rotation)
    }

    /// The triangle `uv` lies in the plane coordinates of, and those coordinates.
    fn triangle(&self, uv: UVmm) -> (usize, f64, f64) {
        let last = self.facets.triangles().len().saturating_sub(1);
        let t = ((uv.u() / self.stride).floor().max(0.) as usize).min(last);
        (t, uv.u() - t as f64 * self.stride, uv.v())
    }

    /// The point at `uv` in its triangle's plane.
    pub fn point(&self, uv: UVmm) -> Point3 {
        if self.facets.triangles().is_empty() {
            return self.centre;
        }
        let (t, x, y) = self.triangle(uv);
        self.frame(t) * Point3::new(x, y, 0.)
    }

    /// The axes of the plane of the triangle `uv` is in.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        if self.facets.triangles().is_empty() {
            return [Vector3::X, Vector3::Y];
        }
        let (t, ..) = self.triangle(uv);
        let frame = self.frame(t);
        [Vector3::X, Vector3::Y].map(|v| frame.rotation * v)
    }

    /// The parameters of the patch's point nearest `p`, in its triangle's plane.
    pub fn project(&self, p: &Point3) -> UVmm {
        let Some(near) = self.facets.closest(p) else {
            return UVmm::new(0., 0.);
        };
        let local = self
            .frame(near.triangle)
            .inverse_transform_point(near.point);
        UVmm::new(near.triangle as f64 * self.stride + local.x, local.y)
    }

    /// The total area of the triangles, in square millimetres.
    pub fn area(&self) -> f64 {
        self.facets.area()
    }

    /// The centre of the patch's area, placed by `isometry`.
    pub fn centre(&self, isometry: &golf_spaces::Rigid<Isometry<3>>) -> Point3 {
        isometry * self.centre
    }

    /// The box round the patch placed by `isometry`.
    pub fn bounds(&self, isometry: &golf_spaces::Rigid<Isometry<3>>) -> Aabb<Vector3> {
        Aabb::around(self.facets.points().iter().map(|p| *isometry * *p))
    }

    /// Triangle fluxes about the patch’s placed area centre.
    pub(in crate::geometry) fn flux(
        &self,
        isometry: &golf_spaces::Rigid<Isometry<3>>,
        same_sense: bool,
    ) -> crate::geometry::domain::FaceFlux {
        let sign = if same_sense { 1. } else { -1. };
        let mut flux = crate::geometry::domain::FaceFlux {
            origin: isometry * self.centre,
            origin_rounding: golf_spaces::rounding::of(
                self.centre
                    .abs()
                    .max(isometry.translation().abs())
                    .max_element(),
            ),
            ..Default::default()
        };
        for t in 0..self.facets.triangles().len() {
            let [a, b, c] = self
                .facets
                .triangle(t)
                .map(|p| isometry.rotation() * (p - self.centre));
            let cross = (b - a).cross(c - a) * sign;
            flux.normal += cross / 2.;
            flux.linear += (a + b + c) * cross / 6.;
            // The integral of x² over the triangle is its area over six times the sum of the
            // squares and products of its corners' x; the normal times the area is half the cross.
            let square = |i: usize| {
                (a[i] * a[i] + b[i] * b[i] + c[i] * c[i] + a[i] * b[i] + b[i] * c[i] + c[i] * a[i])
                    / 12.
            };
            flux.moment += Vector3::from_fn(|i| square(i) * cross[i] / 2.);
        }
        flux
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thin_triangle_uses_its_plane_only_above_corner_rounding() {
        let a = Point3::new(1e9, 0., 0.);
        let b = a + Vector3::X;
        let along_v = |height| {
            let c = a + Vector3::X + height * Vector3::Z;
            let facets = FacetBody::new(vec![a, b, c], vec![[0, 1, 2]]).expect("valid corners");
            MeshPatch::new(facets).derivatives(UVmm::new(0., 0.))[1]
        };
        assert_eq!(along_v(0.001), Vector3::Y);
        assert!((along_v(0.003) - Vector3::Z).length() <= rounding::of(1.));
    }
}
