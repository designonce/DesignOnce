/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Dense LU factorization with partial pivoting, in place on row-major storage.

/// A pivot below this fraction of the equilibrated column scale, times the matrix size,
/// is within the rounding of the elimination.
const SINGULAR_PIVOT: f64 = 1e-13;

/// Factors the `n`×`n` matrix `a` in place. Returns the column whose pivot vanished when `a` is
/// singular.
pub(crate) fn factor(a: &mut [f64], n: usize, perm: &mut [usize]) -> Result<(), usize> {
    if n == 0 {
        return Ok(());
    }
    let mut row_scales = a
        .chunks_exact(n)
        .map(|row| row.iter().fold(0f64, |m, v| m.max(v.abs())))
        .collect::<Vec<_>>();
    if a.iter().any(|v| !v.is_finite()) {
        return Err(0);
    }
    let column_scales = (0..n)
        .map(|c| {
            (0..n)
                .filter(|&r| row_scales[r] > 0.)
                .map(|r| a[r * n + c].abs() / row_scales[r])
                .fold(0f64, f64::max)
        })
        .collect::<Vec<_>>();
    let threshold = SINGULAR_PIVOT * n as f64;
    perm.iter_mut().enumerate().for_each(|(i, p)| *p = i);
    for k in 0..n {
        let (pivot_row, pivot) = (k..n)
            .map(|r| {
                (
                    r,
                    if row_scales[r] == 0. {
                        0.
                    } else {
                        a[r * n + k].abs() / row_scales[r]
                    },
                )
            })
            .fold(
                (k, -1.),
                |best, cur| if cur.1 > best.1 { cur } else { best },
            );
        if !pivot.is_finite() || pivot <= threshold * column_scales[k] {
            return Err(k);
        }
        if pivot_row != k {
            (0..n).for_each(|c| a.swap(k * n + c, pivot_row * n + c));
            perm.swap(k, pivot_row);
            row_scales.swap(k, pivot_row);
        }
        let diag = a[k * n + k];
        for r in k + 1..n {
            let factor = a[r * n + k] / diag;
            a[r * n + k] = factor;
            for c in k + 1..n {
                a[r * n + c] -= factor * a[k * n + c];
            }
        }
    }
    Ok(())
}

/// Writes the solution of `a x = b` into `x`, with the factors from [`factor`].
pub(crate) fn solve(a: &[f64], n: usize, perm: &[usize], b: &[f64], x: &mut [f64]) {
    perm.iter().enumerate().for_each(|(i, &p)| x[i] = b[p]);
    for r in 0..n {
        let s = (0..r).fold(x[r], |s, c| s - a[r * n + c] * x[c]);
        x[r] = s;
    }
    for r in (0..n).rev() {
        let s = (r + 1..n).fold(x[r], |s, c| s - a[r * n + c] * x[c]);
        x[r] = s / a[r * n + r];
    }
}

/// The finite-difference step balances truncation against rounding of the Jacobian.
pub(crate) fn jacobian_step(x: f64) -> f64 {
    const RELATIVE_STEP: f64 = 1.490_116_119_384_765_6e-8; // sqrt(f64::EPSILON)
    RELATIVE_STEP * (1. + x.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equilibration_does_not_hide_a_dependent_equation() {
        let mut a = [1e10, 1e-10, 2e10, 2e-10];
        let mut perm = [0; 2];
        assert_eq!(factor(&mut a, 2, &mut perm), Err(1));
    }
}
