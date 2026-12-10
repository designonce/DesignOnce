/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Surfaces for the unit tests of `nurbs` and of the geometry built on it.

use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::nurbs::KnotVector;
use crate::nurbs::SplineSurface;

/// A quarter of a cone with its apex at the origin, the `u = 0` edge, and the middle point of its
/// apex moved by `offset`.
pub(crate) fn nearly_a_cone(offset: Vector3) -> SplineSurface {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let points = [
        Point3::ZERO,
        Point3::ZERO + offset,
        Point3::ZERO,
        Point3::new(1., 0., 1.),
        Point3::new(1., 1., 1.),
        Point3::new(0., 1., 1.),
    ];
    SplineSurface::new(
        KnotVector::bezier(1).expect("valid"),
        KnotVector::bezier(2).expect("valid"),
        points.to_vec(),
        Some(vec![1., w, 1., 1., w, 1.]),
    )
    .expect("valid")
}

/// `z = (x - ½)² + (y - ½)²` over `[0, 1]²`, at `(u, v) = (x, y)`.
pub(crate) fn bowl() -> SplineSurface {
    let knots = || KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("clamped knots");
    // The Bernstein coefficients of `(t - ½)²` are ¼, -¼ and ¼.
    let height = [0.25, -0.25, 0.25];
    let points = (0..3)
        .flat_map(|i| (0..3).map(move |j| (i, j)))
        .map(|(i, j)| Point3::new(i as f64 / 2., j as f64 / 2., height[i] + height[j]))
        .collect();
    SplineSurface::new(knots(), knots(), points, None).expect("nine points for the knots")
}

/// A tube of four rational quadratic quarters round z, from `z = 0` to `z = 1`, its knots
/// clamped both ways.
pub(crate) fn tube() -> SplineSurface {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let rim = [
        (1., 0.),
        (1., 1.),
        (0., 1.),
        (-1., 1.),
        (-1., 0.),
        (-1., -1.),
        (0., -1.),
        (1., -1.),
        (1., 0.),
    ];
    SplineSurface::new(
        KnotVector::new(
            vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
            2,
            false,
        )
        .expect("valid"),
        KnotVector::bezier(1).expect("valid"),
        rim.iter()
            .flat_map(|&(x, y)| [Point3::new(x, y, 0.), Point3::new(x, y, 1.)])
            .collect(),
        Some(
            [1., w, 1., w, 1., w, 1., w, 1.]
                .into_iter()
                .flat_map(|w| [w; 2])
                .collect(),
        ),
    )
    .expect("valid")
}
