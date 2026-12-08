/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Convex polygons on the view plane.

use golf_spaces::Vector2;

/// The part of the convex polygon where `f`, linear, is not negative.
pub(crate) fn clip(polygon: &[Vector2], f: impl Fn(Vector2) -> f64) -> Vec<Vector2> {
    let n = polygon.len();
    let mut out = Vec::with_capacity(n + 1);
    for k in 0..n {
        let (p, q) = (polygon[k], polygon[(k + 1) % n]);
        let (fp, fq) = (f(p), f(q));
        if fp >= 0. {
            out.push(p);
        }
        if (fp >= 0.) != (fq >= 0.) {
            out.push(p + (q - p) * (fp / (fp - fq)));
        }
    }
    out
}

/// What is left of the convex polygon `piece` outside the convex, anticlockwise polygon `by`, as
/// convex pieces, leaving out pieces narrower than `narrow`; `None` where they do not overlap.
pub(crate) fn subtract(
    piece: &[Vector2],
    by: &[Vector2],
    narrow: f64,
) -> Option<Vec<Vec<Vector2>>> {
    let mut out = Vec::new();
    let mut inside = piece.to_vec();
    for k in 0..by.len() {
        let (a, b) = (by[k], by[(k + 1) % by.len()]);
        if a == b {
            continue;
        }
        let side = |q: Vector2| (b - a).perp_dot(q - a);
        let outside = clip(&inside, |q| -side(q));
        if outside.len() >= 3 && width(&outside) >= narrow {
            out.push(outside);
        }
        inside = clip(&inside, side);
        if inside.len() < 3 || width(&inside) < narrow {
            return None;
        }
    }
    Some(out)
}

/// The polygon's area, positive where it runs anticlockwise.
pub(crate) fn area(polygon: &[Vector2]) -> f64 {
    let n = polygon.len();
    (0..n)
        .map(|k| polygon[k].perp_dot(polygon[(k + 1) % n]))
        .sum::<f64>()
        / 2.
}

/// Twice the polygon's area over its longest side; zero where it has no side.
fn width(polygon: &[Vector2]) -> f64 {
    let n = polygon.len();
    let longest = (0..n)
        .map(|k| (polygon[(k + 1) % n] - polygon[k]).length())
        .fold(0., f64::max);
    match longest > 0. {
        true => 2. * area(polygon).abs() / longest,
        false => 0.,
    }
}

/// Whether the anticlockwise triangle holds `q`.
pub(crate) fn holds([a, b, c]: &[Vector2; 3], q: Vector2) -> bool {
    (b - a).perp_dot(q - a) >= 0. && (c - b).perp_dot(q - b) >= 0. && (a - c).perp_dot(q - c) >= 0.
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, side: f64) -> Vec<Vector2> {
        [(0., 0.), (1., 0.), (1., 1.), (0., 1.)]
            .map(|(u, v)| Vector2::new(x + u * side, y + v * side))
            .to_vec()
    }

    #[test]
    fn a_square_less_one_over_its_corner_leaves_three_quarters() {
        let left = subtract(&square(0., 0., 2.), &square(1., 1., 2.), 1e-12).expect("they overlap");
        let total = left.iter().map(|p| area(p)).sum::<f64>();
        assert_eq!(total, 3.);
    }

    #[test]
    fn a_side_of_no_length_cuts_nothing() {
        let by =
            [(1., 1.), (3., 1.), (3., 1.), (3., 3.), (1., 3.)].map(|(x, y)| Vector2::new(x, y));
        let left = subtract(&square(0., 0., 2.), &by, 1e-12).expect("they overlap");
        let total = left.iter().map(|p| area(p)).sum::<f64>();
        assert_eq!(total, 3.);
    }

    #[test]
    fn squares_that_only_touch_do_not_overlap() {
        assert_eq!(
            subtract(&square(0., 0., 1.), &square(1., 0., 1.), 1e-12),
            None
        );
    }

    #[test]
    fn a_square_inside_another_leaves_nothing() {
        let left = subtract(&square(1., 1., 1.), &square(0., 0., 3.), 1e-12).expect("they overlap");
        assert_eq!(left, Vec::<Vec<Vector2>>::new());
    }
}
