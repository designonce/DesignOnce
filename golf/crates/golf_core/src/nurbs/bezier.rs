/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Bézier decomposition by knot insertion.

use std::ops::Add;
use std::ops::Mul;

use golf_spaces::Vector3;

use crate::nurbs::Homogeneous;

/// Calls `emit` with the knot range and control points of each Bézier piece of a B-spline of
/// degree `p` on the knots `u`.
///
/// `points` holds one row of `width` values per control point along `u`, so a curve has rows of
/// one and a surface has rows that run across the other parameter direction. Each piece is
/// `degree + 1` rows.
///
/// Knot vectors that are not clamped are decomposed too.
pub(in crate::nurbs) fn decompose<T>(
    u: &[f64],
    p: usize,
    points: &[T],
    width: usize,
    mut emit: impl FnMut((f64, f64), &[T]),
) where
    T: Copy + Add<Output = T> + Mul<f64, Output = T>,
{
    let rows = points.len() / width;
    let n = rows - 1;
    let m = n + p + 1;

    let mut piece = points[..(p + 1) * width].to_vec();
    let mut next = vec![points[0]; (p - 1) * width];
    let mut alphas = vec![0.; p];
    let (mut a, mut b) = (0, 1);
    while a + p < m {
        let i = b;
        while b < m && u[b + 1] == u[b] {
            b += 1;
        }
        let mult = b - i + 1;
        if mult < p {
            let numer = u[b] - u[a];
            let r = p - mult;
            for j in (mult + 1..=p).rev() {
                alphas[j - mult - 1] = numer / (u[a + j] - u[a]);
            }
            for j in 1..=r {
                let save = r - j;
                let s = mult + j;
                for k in (s..=p).rev() {
                    let alpha = alphas[k - s];
                    for c in 0..width {
                        piece[k * width + c] = piece[k * width + c] * alpha
                            + piece[(k - 1) * width + c] * (1. - alpha);
                    }
                }
                if b < m {
                    next[save * width..(save + 1) * width]
                        .copy_from_slice(&piece[p * width..(p + 1) * width]);
                }
            }
        }
        if a >= p {
            emit((u[a], u[b]), &piece);
        }
        if a + p + 1 >= m {
            return;
        }
        if b > n {
            log::debug!("Bézier decomposition stopped at knot {b}, past the last control point");
            return;
        }
        let r = p.saturating_sub(mult);
        piece[..r * width].copy_from_slice(&next[..r * width]);
        for row in r..=p {
            let from = b + row - p;
            piece[row * width..(row + 1) * width]
                .copy_from_slice(&points[from * width..(from + 1) * width]);
        }
        a = b;
        b += 1;
    }
}

/// The Bézier nets of the quarters of the u-major `net` of `shape`: low u and low v, low u and high
/// v, high u and low v, then high u and high v.
pub(in crate::nurbs) fn quarters(
    net: &[Homogeneous<Vector3>],
    shape: [usize; 2],
) -> [Vec<Homogeneous<Vector3>>; 4] {
    let (low_u, high_u) = split_net(net, shape, 0, 0.5);
    let (low_low, low_high) = split_net(&low_u, shape, 1, 0.5);
    let (high_low, high_high) = split_net(&high_u, shape, 1, 0.5);
    [low_low, low_high, high_low, high_high]
}

/// The Bézier nets of `[0, t]` and `[t, 1]` along `axis` of the u-major `net`, by de Casteljau.
pub(in crate::nurbs) fn split_net<T>(
    net: &[T],
    shape: [usize; 2],
    axis: usize,
    t: f64,
) -> (Vec<T>, Vec<T>)
where
    T: Copy + Add<Output = T> + Mul<f64, Output = T>,
{
    let (along, across) = (shape[axis], shape[1 - axis]);
    let at = |a: usize, c: usize| match axis {
        0 => a * shape[1] + c,
        _ => c * shape[1] + a,
    };
    let mut left = net.to_vec();
    let mut right = net.to_vec();
    let mut b = Vec::with_capacity(along);
    for c in 0..across {
        b.clear();
        b.extend((0..along).map(|a| net[at(a, c)]));
        for k in 1..along {
            for i in 0..along - k {
                b[i] = b[i] * (1. - t) + b[i + 1] * t;
            }
            left[at(k, c)] = b[0];
            right[at(along - 1 - k, c)] = b[along - 1 - k];
        }
    }
    (left, right)
}
