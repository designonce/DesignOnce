/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Certificates for discarding face pairs in a clearance query.
//!
//! Clearance and enclosure require rigid placements within the unit-rotation rounding allowance.
//! Positive-weight NURBS lie in their control hull. Mesh points enclose their facets.
//! A sphere and a full torus have closed-form support extents. For planes, cones,
//! cylinders and tori, interval arithmetic encloses the entire trim parameter rectangle.
//! Lines, conics, polylines and positive-weight splines use endpoints, arc extrema or
//! control points. Sinusoids use a second-derivative chord bound. Coordinate and mapped
//! curves require bounded scalar maps: a NURBS control hull or the full arctangent range
//! of each angle piece. Turning maps and other surfaces give no certificate.
//! Boxes expand and separation lower bounds decrease by 256 machine epsilons times the
//! coordinate magnitude (at least one millimetre) for rounding in evaluation and placement.

use golf_bvh::Aabb;
use golf_spaces::Vector3;

use super::FaceQuery;
use crate::geometry::FaceDomain;

/// How far, in millimetres, a box round geometry with coordinates up to `magnitude` grows for
/// rounding in evaluation and placement: 256 machine epsilons times `magnitude`, or times one
/// millimetre when `magnitude` is smaller.
pub fn enclosure_rounding(magnitude: f64) -> f64 {
    const RELATIVE_ROUNDING: f64 = 256. * f64::EPSILON;
    RELATIVE_ROUNDING * magnitude.max(1.)
}

impl FaceQuery<'_> {
    /// A finite box containing the face, when its support and trim admit an enclosure.
    pub fn enclosing_bounds_local(&self) -> Option<Aabb<Vector3>> {
        use crate::geometry::Surface;
        self.validate().ok()?;
        let surface = self.surface_local();
        let bounds = match surface.geometry.as_ref() {
            Surface::Nurbs(n) => Some(Aabb::around(
                n.spline()
                    .homogeneous()
                    .iter()
                    .map(|h| surface.isometry * h.point()),
            )),
            Surface::Mesh(mesh) => Some(mesh.bounds(&surface.isometry)),
            Surface::Sphere(s) => Some(
                Aabb::around(std::iter::once(surface.isometry.translation())).grown(s.radius()),
            ),
            Surface::Torus(t) if self.loops().is_empty() => {
                // A full torus is the major circle swept by a ball of the minor radius.
                let x = surface.isometry.transform_vector(Vector3::X);
                let y = surface.isometry.transform_vector(Vector3::Y);
                let extent = Vector3::from_array(std::array::from_fn(|i| {
                    t.major_radius() * golf_spaces::real::hypot(x[i], y[i]) + t.minor_radius()
                }));
                Some(Aabb {
                    min: surface.isometry.translation() - extent,
                    max: surface.isometry.translation() + extent,
                })
            }
            Surface::Plane(_) | Surface::Cylinder(_) | Surface::Torus(_) | Surface::Cone(_) => {
                let (lo, hi) = self.enclosing_parameter_box()?;
                let (low, high) = support_box(surface.geometry.as_ref(), lo, hi)?;
                let bounds = Aabb::around((0..8).map(|i| {
                    surface.isometry
                        * Vector3::from_array(std::array::from_fn(|k| {
                            if i & (1 << k) == 0 { low[k] } else { high[k] }
                        }))
                }));
                (bounds.min.is_finite() && bounds.max.is_finite()).then_some(bounds)
            }
            _ => None,
        }?;
        let magnitude = bounds
            .min
            .abs()
            .max(bounds.max.abs())
            .max(surface.isometry.translation().abs())
            .max_element();
        let bounds = bounds.grown(enclosure_rounding(magnitude));
        (bounds.min.is_finite() && bounds.max.is_finite()).then_some(bounds)
    }

    /// Bounds from the domain's actual pcurves.
    pub fn enclosing_parameter_box(&self) -> Option<(golf_spaces::Point2, golf_spaces::Point2)> {
        let domain = self.domain().ok()?;
        let FaceDomain::Parametric(d) = domain.as_ref() else {
            return None;
        };
        d.domain.enclosing_parameter_box()
    }

    /// Only `Some(true)` certifies that the faces are farther apart than the tolerance.
    pub fn radially_separated_from_local(
        &self,
        other: &FaceQuery<'_>,
        tolerance: f64,
    ) -> Option<bool> {
        use golf_spaces::real;

        use crate::geometry::Surface;
        let a = self.surface_local();
        let b = other.surface_local();
        if !matches!(
            b.geometry.as_ref(),
            Surface::Cylinder(_) | Surface::Torus(_)
        ) {
            return None;
        }
        let axis = b.isometry.transform_vector(Vector3::Z);
        if axis
            .cross(a.isometry.transform_vector(Vector3::Z))
            .length_squared()
            != 0.
        {
            return None;
        }
        let origin = b.isometry.inverse_transform_point(a.isometry.translation());
        let offset = real::hypot(origin.x, origin.y);
        let (low, high, bottom, top) = match a.geometry.as_ref() {
            Surface::Cylinder(c) => {
                let (lo, hi) = self.enclosing_parameter_box()?;
                let sign = axis.dot(a.isometry.transform_vector(Vector3::Z));
                let ends = [lo.y, hi.y].map(|v| origin.z + sign * v);
                (
                    (c.radius() - offset).abs(),
                    c.radius() + offset,
                    ends[0].min(ends[1]),
                    ends[0].max(ends[1]),
                )
            }
            Surface::Plane(_) => {
                let domain = self.domain().ok()?;
                let FaceDomain::Parametric(d) = domain.as_ref() else {
                    return None;
                };
                let centre = b.isometry * Vector3::new(0., 0., origin.z);
                let uv = a.isometry.inverse_transform_point(centre).truncate();
                let (low, high) = d
                    .domain
                    .planar_radii(uv, d.domain.enclosing_parameter_box()?);
                (low, high, origin.z, origin.z)
            }
            _ => return None,
        };
        let gap = |v: f64, lo: f64, hi: f64| (lo - v).max(v - hi).max(0.);
        let magnitude = a
            .isometry
            .translation()
            .abs()
            .max(b.isometry.translation().abs())
            .max_element()
            .max(high)
            .max(bottom.abs())
            .max(top.abs());
        match b.geometry.as_ref() {
            Surface::Cylinder(c) => Some(
                gap(c.radius(), low, high)
                    > tolerance + enclosure_rounding(magnitude.max(c.radius())),
            ),
            Surface::Torus(t) => {
                // A meridian has unit speed in v. Each interval lies in a disk about its midpoint.
                // Divide the trimmed meridian parameter range into this many equal intervals.
                const INTERVALS: usize = 16;
                let (lo, hi) = other.enclosing_parameter_box()?;
                let width = (hi.y - lo.y) / INTERVALS as f64;
                let rounding = enclosure_rounding(
                    magnitude
                        .max(t.major_radius() + t.minor_radius())
                        .max(lo.y.abs())
                        .max(hi.y.abs()),
                );
                Some((0..INTERVALS).all(|i| {
                    let v = lo.y + (i as f64 + 0.5) * width;
                    let (sin, cos) = real::sin_cos(v / t.minor_radius());
                    real::hypot(
                        gap(t.major_radius() + t.minor_radius() * cos, low, high),
                        gap(t.minor_radius() * sin, bottom, top),
                    ) > tolerance + rounding + width / 2.
                }))
            }
            _ => None,
        }
    }
}

/// The support over the entire rectangle in its own frame.
fn support_box(
    surface: &crate::geometry::Surface,
    lo: golf_spaces::Point2,
    hi: golf_spaces::Point2,
) -> Option<(Vector3, Vector3)> {
    use crate::geometry::Surface;
    let (scale, radii, z) = match surface {
        Surface::Plane(_) => return Some((lo.extend(0.), hi.extend(0.))),
        Surface::Cylinder(c) => (c.radius(), [c.radius(); 2], [lo.y, hi.y]),
        Surface::Cone(c) => (
            c.u_scale(),
            [lo.y, hi.y].map(|v| c.radius() + v * c.slope()),
            [lo.y, hi.y],
        ),
        Surface::Torus(t) => {
            let (cos, sin) = crate::geometry::surface::trig_ranges(
                lo.y / t.minor_radius(),
                hi.y / t.minor_radius(),
            )?;
            (
                t.major_radius(),
                cos.map(|v| t.major_radius() + v * t.minor_radius()),
                sin.map(|v| v * t.minor_radius()),
            )
        }
        _ => return None,
    };
    let (cos, sin) = crate::geometry::surface::trig_ranges(lo.x / scale, hi.x / scale)?;
    let extent = |f: [f64; 2]| {
        let values = [
            radii[0] * f[0],
            radii[0] * f[1],
            radii[1] * f[0],
            radii[1] * f[1],
        ];
        (
            values.into_iter().fold(f64::INFINITY, f64::min),
            values.into_iter().fold(f64::NEG_INFINITY, f64::max),
        )
    };
    let (x0, x1) = extent(cos);
    let (y0, y1) = extent(sin);
    Some((Vector3::new(x0, y0, z[0]), Vector3::new(x1, y1, z[1])))
}
