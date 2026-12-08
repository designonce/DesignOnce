/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The normal at a point where the first derivatives are parallel or zero, as at a pole or along a
//! collapsed edge.

use golf_spaces::Vector2;
use golf_spaces::Vector3;

use super::Surface;
use crate::geometry::UVmm;

/// A derivative of `Su x Sv` no longer than this fraction of its size is zero: rounding leaves a
/// few units in the last place of the derivatives where they are parallel.
const PARALLEL: f64 = 1e-12;

/// The highest order of derivative [`Surface::limit_normal`] reads.
const ORDERS: usize = 5;

impl Surface {
    /// The unit normal at `uv` approached from `uv + t toward` as `t` falls to zero, as
    /// [`limit_normal`] gives it from the surface's partial derivatives. `None` where it does, and
    /// for surfaces without [`Surface::partial_derivatives`].
    pub fn limit_normal(&self, uv: UVmm, toward: Vector2) -> Option<Vector3> {
        limit_normal(&self.partial_derivatives::<ORDERS>(uv)?, toward)
    }
}

/// The unit normal approached from `toward` in the parameters, from the partial derivatives
/// `d[i][j]` by `u` `i` times and `v` `j` times at a point. It is the direction of the first of the
/// derivatives of `Su x Sv` along `toward`, of order 0 up to `COUNT - 2`, that is longer than
/// 1e-12 of the sum of the products of the lengths it is made of; at a regular point, the unit
/// `Su x Sv`. `None` where all of them are within that, or `toward` is zero.
pub fn limit_normal<const COUNT: usize>(
    d: &[[Vector3; COUNT]; COUNT],
    toward: Vector2,
) -> Option<Vector3> {
    if toward == Vector2::ZERO || COUNT < 2 {
        return None;
    }
    let (a, b) = (toward.x, toward.y);
    // `along[i]`: the `i`th derivative of `Su` and of `Sv` along `toward`.
    let along = |i: usize, first: [usize; 2]| {
        (0..=i).fold(Vector3::ZERO, |sum, j| {
            let (du, dv) = (first[0] + j, first[1] + i - j);
            match du + dv < COUNT {
                true => {
                    sum + d[du][dv] * (binomial(i, j) * a.powi(j as i32) * b.powi((i - j) as i32))
                }
                false => sum,
            }
        })
    };
    let su = (0..COUNT - 1).map(|i| along(i, [1, 0])).collect::<Vec<_>>();
    let sv = (0..COUNT - 1).map(|i| along(i, [0, 1])).collect::<Vec<_>>();
    (0..COUNT - 1).find_map(|k| {
        let (n, size) = (0..=k).fold((Vector3::ZERO, 0.), |(n, size), i| {
            let c = binomial(k, i);
            let longest = |i: usize| su[i].length().max(sv[i].length());
            (
                n + su[i].cross(sv[k - i]) * c,
                size + c * longest(i) * longest(k - i),
            )
        });
        let length = n.length();
        (length > PARALLEL * size).then(|| n / length)
    })
}

/// The binomial coefficient `n` choose `k`.
pub(super) fn binomial(n: usize, k: usize) -> f64 {
    (0..k).fold(1., |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_PI_2;

    use super::*;
    use crate::geometry::Cone;
    use crate::geometry::Sphere;

    /// Rounding of a unit normal computed from derivatives of size about 1.
    const ROUNDING: f64 = 1e-12;

    #[test]
    fn a_sphere_has_its_axis_as_the_normal_at_each_pole() {
        let sphere = Surface::Sphere(Sphere::new(2.).expect("the radius is positive"));
        let top = FRAC_PI_2 * 2.;
        for u in [0., 1., 4.] {
            let north = sphere
                .limit_normal(UVmm::new(u, top), Vector2::new(0., -1.))
                .expect("the pole has a limit normal");
            let south = sphere
                .limit_normal(UVmm::new(u, -top), Vector2::new(0.3, 1.))
                .expect("the pole has a limit normal");
            assert!((north - Vector3::Z).length() <= ROUNDING, "{u}: {north:?}");
            assert!((south + Vector3::Z).length() <= ROUNDING, "{u}: {south:?}");
        }
    }

    #[test]
    fn a_cone_has_the_normal_of_its_generator_at_the_apex() {
        let cone = Cone::new(1., 0.5).expect("the cone is valid");
        let apex = cone.apex().expect("the cone narrows to an apex");
        let surface = Surface::Cone(cone);
        let u = 0.7;
        let regular = surface.derivatives(UVmm::new(u, apex + 1.));
        let expected = regular[0].cross(regular[1]).normalize();
        let found = surface
            .limit_normal(UVmm::new(u, apex), Vector2::new(0., 1.))
            .expect("the apex has a limit normal along a generator");
        assert!((found - expected).length() <= ROUNDING, "{found:?}");
    }

    #[test]
    fn a_regular_point_has_its_own_normal() {
        let sphere = Surface::Sphere(Sphere::new(1.).expect("the radius is positive"));
        let uv = UVmm::new(0.4, 0.3);
        let [su, sv] = sphere.derivatives(uv);
        let found = sphere
            .limit_normal(uv, Vector2::new(1., 0.))
            .expect("a regular point has a normal");
        assert!((found - su.cross(sv).normalize()).length() <= ROUNDING);
    }

    #[test]
    fn a_point_has_no_normal() {
        let d = [[Vector3::ZERO; 3]; 3];
        assert_eq!(limit_normal(&d, Vector2::new(1., 0.)), None);
    }
}
