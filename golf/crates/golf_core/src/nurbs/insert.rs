/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Knot insertion.

use std::ops::Add;
use std::ops::Mul;

/// The index of the last knot at or below `t`, and how many knots equal to `t` end there. `None`
/// below the first knot.
pub(in crate::nurbs) fn span_and_multiplicity(knots: &[f64], t: f64) -> Option<(usize, usize)> {
    let k = knots.partition_point(|&knot| knot <= t).checked_sub(1)?;
    let s = knots[..=k]
        .iter()
        .rev()
        .take_while(|&&knot| knot == t)
        .count();
    Some((k, s))
}

/// `knots` with `t` inserted `times` more times, and the control points that keep the shape.
///
/// `points` holds one row of `width` values per control point along `knots`. `t` must be at or
/// after `knots[degree]`, and its multiplicity after insertion must not exceed `degree`.
pub(in crate::nurbs) fn insert<T>(
    knots: &[f64],
    degree: usize,
    points: &[T],
    width: usize,
    t: f64,
    times: usize,
) -> (Vec<f64>, Vec<T>)
where
    T: Copy + Add<Output = T> + Mul<f64, Output = T>,
{
    let Some((k, s)) = span_and_multiplicity(knots, t) else {
        return (knots.to_vec(), points.to_vec());
    };
    if times == 0 || k + 1 == knots.len() {
        return (knots.to_vec(), points.to_vec());
    }
    let (p, r) = (degree, times);
    let rows = |from: usize, to: usize| from * width..to * width;

    let new_knots = knots[..=k]
        .iter()
        .copied()
        .chain(std::iter::repeat_n(t, r))
        .chain(knots[k + 1..].iter().copied())
        .collect();

    let mut new_points = vec![points[0]; points.len() + r * width];
    new_points[rows(0, k - p + 1)].copy_from_slice(&points[rows(0, k - p + 1)]);
    new_points[(k - s + r) * width..].copy_from_slice(&points[(k - s) * width..]);

    let mut affected = points[rows(k - p, k - s + 1)].to_vec();
    let mut l = k - p;
    for j in 1..=r {
        l = k - p + j;
        for i in 0..=p - j - s {
            let alpha = (t - knots[l + i]) / (knots[i + k + 1] - knots[l + i]);
            for c in 0..width {
                affected[i * width + c] =
                    affected[(i + 1) * width + c] * alpha + affected[i * width + c] * (1. - alpha);
            }
        }
        new_points[rows(l, l + 1)].copy_from_slice(&affected[rows(0, 1)]);
        let last = p - j - s;
        new_points[rows(k + r - j - s, k + r - j - s + 1)]
            .copy_from_slice(&affected[rows(last, last + 1)]);
    }
    for i in l + 1..k - s {
        new_points[rows(i, i + 1)].copy_from_slice(&affected[rows(i - l, i - l + 1)]);
    }
    (new_knots, new_points)
}

/// `knots` of `degree` and the rows of `width` points on them cut to the part from `from` to `to`,
/// with `from < to` both inside the domain, and clamped there.
pub(in crate::nurbs) fn clamped<T>(
    knots: &[f64],
    degree: usize,
    points: &[T],
    width: usize,
    (from, to): (f64, f64),
) -> (Vec<f64>, Vec<T>)
where
    T: Copy + Add<Output = T> + Mul<f64, Output = T>,
{
    let p = degree;
    let full_multiplicity =
        |(knots, points): (Vec<f64>, Vec<T>), t: f64| match span_and_multiplicity(&knots, t) {
            Some((_, s)) if s < p => insert(&knots, p, &points, width, t, p - s),
            _ => (knots, points),
        };
    let (knots, points) = full_multiplicity(
        full_multiplicity((knots.to_vec(), points.to_vec()), from),
        to,
    );
    // `from` and `to` now each appear at least `p` times. The part starts after the last `p`
    // copies of `from` and ends before the first `p` copies of `to`.
    let last_from = knots
        .partition_point(|&knot| knot <= from)
        .saturating_sub(1);
    let first_to = knots.partition_point(|&knot| knot < to);
    let start = last_from + 1 - p;
    let cut = std::iter::once(from)
        .chain(knots[start..first_to + p].iter().copied())
        .chain(std::iter::once(to))
        .collect();
    (cut, points[(start - 1) * width..first_to * width].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_and_multiplicities() {
        let knots = [0., 0., 0., 1., 1., 2., 2., 2.];
        assert_eq!(span_and_multiplicity(&knots, 0.5), Some((2, 0)));
        assert_eq!(span_and_multiplicity(&knots, 1.), Some((4, 2)));
        assert_eq!(span_and_multiplicity(&knots, 2.), Some((7, 3)));
        assert_eq!(span_and_multiplicity(&knots, -1.), None);
    }

    #[test]
    fn inserting_into_a_quadratic() {
        let knots = [0., 0., 0., 1., 2., 2., 2.];
        let points = [0., 2., 4., 6.];
        assert_eq!(
            insert(&knots, 2, &points, 1, 1., 1),
            (
                vec![0., 0., 0., 1., 1., 2., 2., 2.],
                vec![0., 2., 3., 4., 6.]
            )
        );
        assert_eq!(
            insert(&knots, 2, &points, 1, 0.5, 2),
            (
                vec![0., 0., 0., 0.5, 0.5, 1., 2., 2., 2.],
                vec![0., 1., 1.75, 2.5, 4., 6.]
            )
        );
    }

    #[test]
    fn rows_are_inserted_into_together() {
        let knots = [0., 0., 1., 1.];
        let points = [0., 10., 2., 30.];
        assert_eq!(
            insert(&knots, 1, &points, 2, 0.25, 1),
            (vec![0., 0., 0.25, 1., 1.], vec![0., 10., 0.5, 15., 2., 30.])
        );
    }
}
