/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Whether a Bézier patch lies outside a ball.
//!
//! A patch with homogeneous points `(A, w)` is outside the ball of radius `r` about `c` where
//! `χ = |A - w c|² - r² w²` is positive. `χ` is a polynomial of twice the patch's degrees, so the
//! least of its Bernstein coefficients bounds it below. Where its second derivatives show it is
//! convex, its tangent plane at any point bounds it below too, which holds near a point of the
//! patch nearest the centre, where the coefficients do not.

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::nurbs::Homogeneous;
use crate::nurbs::bernstein::basis;
use crate::nurbs::bernstein::product_weights;

/// Roundings in the offsets, products and weights before the coefficients are summed.
const PRODUCT_ROUNDINGS: f64 = 64.;

pub(in crate::nurbs) fn beyond(
    net: &[Homogeneous<Vector3>],
    p: &Point3,
    direction: Vector3,
    radius: f64,
) -> bool {
    net.iter().all(|h| {
        let point = h.point();
        // The point's division by its weight, the difference and the dot's three terms.
        let error = rounding::over(5, rounding::size_of([point, *p]));
        (point - *p).dot(direction) - error > radius
    })
}

/// Whether every point of the patch whose u-major net of `shape` is `net` is further than `radius`
/// from `centre`. `near`, from 0 to 1 across the patch each way, is where to take its tangent
/// plane, best where the patch comes nearest `centre`. `false` where that cannot be shown.
pub(in crate::nurbs) fn outside(
    net: &[Homogeneous<Vector3>],
    shape: [usize; 2],
    centre: &Point3,
    radius: f64,
    near: Point2,
) -> bool {
    let [rows, cols] = shape;
    let degrees = [2 * (rows - 1), 2 * (cols - 1)];
    let (chi, rounding) = clearance(net, shape, centre, radius);
    if chi.iter().all(|&c| c > rounding) {
        return true;
    }
    if !strictly_convex(&chi, degrees, rounding) {
        return false;
    }
    let [nu, nv] = degrees.map(|n| n as f64);
    let near = near.map(|x| x.clamp(0., 1.));
    let (value, gradient) = value_and_gradient(&chi, degrees, near);
    let lowest = (0..2)
        .map(|axis| (gradient[axis] * -near[axis]).min(gradient[axis] * (1. - near[axis])))
        .sum::<f64>();
    // The value is a weighted mean of coefficients, and each derivative a multiple of the degree
    // of differences of two.
    value + lowest > (1. + 2. * (nu + nv)) * rounding
}

pub(in crate::nurbs) fn distance_strictly_convex(
    net: &[Homogeneous<Vector3>],
    shape: [usize; 2],
    centre: &Point3,
    radius: f64,
) -> bool {
    if shape.iter().any(|&n| n < 2) {
        return false;
    }
    let (chi, rounding) = clearance(net, shape, centre, radius);
    strictly_convex(&chi, shape.map(|n| 2 * (n - 1)), rounding)
}

fn strictly_convex(chi: &[f64], degrees: [usize; 2], rounding: f64) -> bool {
    let width = degrees[1] + 1;
    let at = |a: usize, b: usize| chi[a * width + b];
    let [nu, nv] = degrees.map(|n| n as f64);
    let least = |values: &mut dyn Iterator<Item = f64>| values.fold(f64::INFINITY, f64::min);
    let uu = least(&mut (0..degrees[0] - 1).flat_map(|a| {
        (0..=degrees[1])
            .map(move |b| nu * (nu - 1.) * (at(a + 2, b) - 2. * at(a + 1, b) + at(a, b)))
    }));
    let vv = least(&mut (0..=degrees[0]).flat_map(|a| {
        (0..degrees[1] - 1)
            .map(move |b| nv * (nv - 1.) * (at(a, b + 2) - 2. * at(a, b + 1) + at(a, b)))
    }));
    let uv = (0..degrees[0])
        .flat_map(|a| {
            (0..degrees[1]).map(move |b| {
                (nu * nv * (at(a + 1, b + 1) - at(a + 1, b) - at(a, b + 1) + at(a, b))).abs()
            })
        })
        .fold(0., f64::max);
    // Second differences of values each out by `rounding`.
    let [uu, vv] = [(uu, nu), (vv, nv)].map(|(least, n)| least - 4. * n * n * rounding);
    let uv = uv + 4. * nu * nv * rounding;
    uu > 0. && vv > 0. && uu * vv > uv * uv
}

/// The Bernstein coefficients of `χ`, u-major, of twice the degrees of `net`, and how far each
/// can be out by rounding.
fn clearance(
    net: &[Homogeneous<Vector3>],
    [rows, cols]: [usize; 2],
    centre: &Point3,
    radius: f64,
) -> (Vec<f64>, f64) {
    // Each offset with the size of what it is the difference of, which bounds its rounding.
    let offsets = net
        .iter()
        .map(|h| {
            let offset = h.weighted - *centre * h.weight;
            let size = h.weighted.length() + centre.length() * h.weight;
            (offset, offset.length(), size, h.weight)
        })
        .collect::<Vec<_>>();
    let [along_u, along_v] = [rows, cols].map(|count| product_weights(count - 1, count - 1));
    let width = 2 * cols - 1;
    let mut chi = vec![0.; (2 * rows - 1) * width];
    let mut largest = 0f64;
    let squared = radius * radius;
    for (first, &(a, a_length, a_size, wa)) in offsets.iter().enumerate() {
        let (i, j) = (first / cols, first % cols);
        for (second, &(b, b_length, b_size, wb)) in offsets.iter().enumerate() {
            let (k, l) = (second / cols, second % cols);
            let (near, far) = (a.dot(b), squared * wa * wb);
            largest = largest.max(near.abs() + far + a_length * b_size + b_length * a_size);
            chi[(i + k) * width + j + l] += along_u[i][k] * along_v[j][l] * (near - far);
        }
    }
    // A coefficient sums at most rows * cols products. Evaluating the doubled degrees
    // sums up to (2 * rows - 1) * (2 * cols - 1) weighted coefficients.
    let roundings = PRODUCT_ROUNDINGS + net.len() as f64 + chi.len() as f64;
    (chi, roundings * f64::EPSILON * largest)
}

/// The value and the gradient at `st` of the polynomial with u-major Bernstein coefficients
/// `coefficients` of `degrees`.
fn value_and_gradient(coefficients: &[f64], degrees: [usize; 2], st: Point2) -> (f64, [f64; 2]) {
    let width = degrees[1] + 1;
    let at = |a: usize, b: usize| coefficients[a * width + b];
    let [u, v] = [(degrees[0], st.x), (degrees[1], st.y)].map(|(n, t)| basis(n, t));
    let [du, dv] = [(degrees[0], st.x), (degrees[1], st.y)].map(|(n, t)| basis(n - 1, t));
    let sum = |terms: &mut dyn Iterator<Item = f64>| terms.sum::<f64>();
    let value = sum(&mut (0..=degrees[0])
        .flat_map(|a| (0..=degrees[1]).map(move |b| (a, b)))
        .map(|(a, b)| at(a, b) * u[a] * v[b]));
    let along_u = sum(&mut (0..degrees[0])
        .flat_map(|a| (0..=degrees[1]).map(move |b| (a, b)))
        .map(|(a, b)| (at(a + 1, b) - at(a, b)) * du[a] * v[b]));
    let along_v = sum(&mut (0..=degrees[0])
        .flat_map(|a| (0..degrees[1]).map(move |b| (a, b)))
        .map(|(a, b)| (at(a, b + 1) - at(a, b)) * u[a] * dv[b]));
    (
        value,
        [degrees[0] as f64 * along_u, degrees[1] as f64 * along_v],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The flat square `[0, 1]²` at `z = 0`, of degree 2 by 1.
    fn square() -> Vec<Homogeneous<Vector3>> {
        (0..3)
            .flat_map(|i| (0..2).map(move |j| Point3::new(i as f64 / 2., j as f64, 0.)))
            .map(|point| Homogeneous::new(point, 1.))
            .collect()
    }

    #[test]
    fn squared_distance_convexity_distinguishes_a_plane_from_a_parabolic_saddle() {
        let flat = square();
        assert!(distance_strictly_convex(
            &flat,
            [3, 2],
            &Point3::new(0., -1., 1.),
            1.
        ));
        let curved = [(-1., 1.), (0., -1.), (1., 1.)]
            .into_iter()
            .flat_map(|(x, z)| [0., 1.].map(move |y| Homogeneous::new(Point3::new(x, y, z), 1.)))
            .collect::<Vec<_>>();
        assert!(!distance_strictly_convex(
            &curved,
            [3, 2],
            &Point3::new(0., -1., 2.),
            1.
        ));
    }

    #[test]
    fn high_degree_clearance_must_exceed_the_coefficient_error() {
        let net = vec![Homogeneous::new(Point3::Z, 1.); 16 * 16];
        let beyond = |radius| outside(&net, [16, 16], &Point3::ZERO, radius, Point2::ZERO);
        assert!(!beyond(1.));
        assert!(!beyond(1. - 1e-13));
        assert!(beyond(1. - 1e-10));
    }

    #[test]
    fn a_square_is_outside_a_ball_only_where_it_is_further_than_the_radius() {
        let net = square();
        let above = Point3::new(0.5, 0.5, 1.);
        let foot = Point2::new(0.5, 0.5);
        assert!(outside(&net, [3, 2], &above, 0.999, foot));
        assert!(!outside(&net, [3, 2], &above, 1.001, foot));
        // From the side, where the coefficients alone show it.
        let beside = Point3::new(3., 0.5, 0.);
        assert!(outside(&net, [3, 2], &beside, 1.999, Point2::new(1., 0.5)));
        assert!(!outside(&net, [3, 2], &beside, 2.001, Point2::new(1., 0.5)));
    }
}
