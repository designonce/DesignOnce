/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Vector3;

use super::Surface;
use crate::geometry::UVmm;

impl Surface {
    /// The point and its mixed derivatives by `u` and `v` up to order `COUNT - 1` together, those
    /// of higher order zero, with derivatives from the right at a knot. `None` for lofts and
    /// meshes, and for `COUNT` above what the kind gives.
    pub fn partial_derivatives<const COUNT: usize>(
        &self,
        uv: UVmm,
    ) -> Option<[[Vector3; COUNT]; COUNT]> {
        if COUNT > crate::nurbs::MAX_DEGREE + 1 {
            return None;
        }
        if COUNT == 0 {
            return Some([[Vector3::ZERO; COUNT]; COUNT]);
        }
        let linear = |value: f64| {
            std::array::from_fn(|j| match j {
                0 => value,
                1 => 1.,
                _ => 0.,
            })
        };
        let (scale, radial, axial): (f64, [f64; COUNT], [f64; COUNT]) = match self {
            Surface::Nurbs(n) => return Some(n.spline().derivatives(uv.0)),
            Surface::Extrusion(e) => return e.partial_derivatives(uv),
            Surface::Sweep(s) => return s.partial_derivatives(uv),
            Surface::Helicoid(s) => return s.partial_derivatives(uv),
            Surface::Offset(s) => return s.partial_derivatives(uv),
            Surface::Plane(_) => {
                return Some(std::array::from_fn(|i| {
                    std::array::from_fn(|j| {
                        if i + j >= COUNT {
                            return Vector3::ZERO;
                        }
                        match (i, j) {
                            (0, 0) => Vector3::new(uv.u(), uv.v(), 0.),
                            (1, 0) => Vector3::X,
                            (0, 1) => Vector3::Y,
                            _ => Vector3::ZERO,
                        }
                    })
                }));
            }
            Surface::Cylinder(c) => (
                c.radius(),
                std::array::from_fn(|j| if j == 0 { c.radius() } else { 0. }),
                linear(uv.v()),
            ),
            Surface::Cone(c) => (
                c.u_scale(),
                std::array::from_fn(|j| match j {
                    0 => c.radius() + uv.v() * golf_spaces::real::tan(c.half_angle()),
                    1 => golf_spaces::real::tan(c.half_angle()),
                    _ => 0.,
                }),
                linear(uv.v()),
            ),
            Surface::Sphere(s) => {
                let wave = sin_cos_derivatives::<COUNT>(uv.v() / s.radius(), 1. / s.radius());
                (
                    s.radius(),
                    wave.map(|[_, cos]| s.radius() * cos),
                    wave.map(|[sin, _]| s.radius() * sin),
                )
            }
            Surface::Torus(t) => {
                let wave =
                    sin_cos_derivatives::<COUNT>(uv.v() / t.minor_radius(), 1. / t.minor_radius());
                (
                    t.major_radius(),
                    std::array::from_fn(|j| {
                        t.minor_radius() * wave[j][1] + if j == 0 { t.major_radius() } else { 0. }
                    }),
                    wave.map(|[sin, _]| t.minor_radius() * sin),
                )
            }
            Surface::Revolution(r) => {
                let profile = r.section_derivatives::<COUNT>(uv.v())?;
                (r.u_scale(), profile.map(|d| d.x), profile.map(|d| d.y))
            }
            Surface::Loft(_) | Surface::Mesh(_) => return None,
        };
        let around = sin_cos_derivatives::<COUNT>(uv.u() / scale, 1. / scale);
        Some(std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                if i + j >= COUNT {
                    Vector3::ZERO
                } else {
                    Vector3::new(
                        radial[j] * around[i][1],
                        radial[j] * around[i][0],
                        if i == 0 { axial[j] } else { 0. },
                    )
                }
            })
        }))
    }
}

pub(in crate::geometry) fn sin_cos_derivatives<const COUNT: usize>(
    angle: f64,
    rate: f64,
) -> [[f64; 2]; COUNT] {
    let (mut sin, mut cos) = golf_spaces::real::sin_cos(angle);
    std::array::from_fn(|_| {
        let result = [sin, cos];
        (sin, cos) = (cos * rate, -sin * rate);
        result
    })
}
