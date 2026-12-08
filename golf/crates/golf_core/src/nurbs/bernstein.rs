/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Polynomials over `[0, 1]²` in tensor-product Bernstein form.

use std::ops::Add;
use std::ops::Mul;
use std::ops::Sub;

/// A polynomial whose u-major Bernstein coefficients are `coefficients`, `shape[0]` by
/// `shape[1]`: one more than its degree in u by one more than its degree in v.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::nurbs) struct Bernstein<T> {
    pub(in crate::nurbs) coefficients: Vec<T>,
    pub(in crate::nurbs) shape: [usize; 2],
}

impl<T> Bernstein<T>
where
    T: Copy + Default + Add<Output = T> + Sub<Output = T> + Mul<f64, Output = T>,
{
    fn at(&self, i: usize, j: usize) -> T {
        self.coefficients[i * self.shape[1] + j]
    }

    /// The derivative along `axis`, u for 0 and v for 1.
    pub(in crate::nurbs) fn derivative(&self, axis: usize) -> Self {
        let n = self.shape[axis] - 1;
        if n == 0 {
            return Self {
                coefficients: vec![T::default(); self.coefficients.len()],
                shape: self.shape,
            };
        }
        let mut shape = self.shape;
        shape[axis] = n;
        let coefficients = (0..shape[0])
            .flat_map(|i| (0..shape[1]).map(move |j| (i, j)))
            .map(|(i, j)| {
                let next = match axis {
                    0 => self.at(i + 1, j),
                    _ => self.at(i, j + 1),
                };
                (next - self.at(i, j)) * n as f64
            })
            .collect();
        Self {
            coefficients,
            shape,
        }
    }

    /// The product with the scalar polynomial `other`, taking the weights for its degrees from
    /// `weights` and adding them there if missing.
    pub(in crate::nurbs) fn times(
        &self,
        other: &Bernstein<f64>,
        weights: &mut ProductWeights,
    ) -> Self {
        let shape = [0, 1].map(|axis| self.shape[axis] + other.shape[axis] - 1);
        let [along_u, along_v] =
            weights.along([0, 1].map(|axis| [self.shape[axis] - 1, other.shape[axis] - 1]));
        let mut coefficients = vec![T::default(); shape[0] * shape[1]];
        let rows = other.coefficients.chunks(other.shape[1]);
        for (i, shares_u) in along_u.iter().enumerate() {
            for (j, shares_v) in along_v.iter().enumerate() {
                let x = self.at(i, j);
                for (k, (share_u, row)) in shares_u.iter().zip(rows.clone()).enumerate() {
                    let start = (i + k) * shape[1] + j;
                    let sums = &mut coefficients[start..start + row.len()];
                    for ((sum, share_v), &y) in sums.iter_mut().zip(shares_v).zip(row) {
                        *sum = *sum + x * (share_u * share_v * y);
                    }
                }
            }
        }
        Self {
            coefficients,
            shape,
        }
    }

    /// The difference from `other`, of the same shape.
    pub(in crate::nurbs) fn minus(&self, other: &Self) -> Self {
        Self {
            coefficients: self
                .coefficients
                .iter()
                .zip(&other.coefficients)
                .map(|(&a, &b)| a - b)
                .collect(),
            shape: self.shape,
        }
    }
}

/// `weights[i][k]` is `C(n, i) C(m, k) / C(n + m, i + k)`: the share of the product of the
/// Bernstein polynomials `i` of degree `n` and `k` of degree `m` that is on polynomial `i + k` of
/// degree `n + m`.
pub(in crate::nurbs) fn product_weights(n: usize, m: usize) -> Vec<Vec<f64>> {
    (0..=n)
        .map(|i| {
            (0..=m)
                .map(|k| binomial(n, i) * binomial(m, k) / binomial(n + m, i + k))
                .collect()
        })
        .collect()
}

/// The [`product_weights`] of each pair of degrees asked for, each worked out once.
#[derive(Debug, Default)]
pub(in crate::nurbs) struct ProductWeights(Vec<([usize; 2], Vec<Vec<f64>>)>);

impl ProductWeights {
    /// The weights for the pairs of degrees `[n, m]` along u and along v.
    fn along(&mut self, degrees: [[usize; 2]; 2]) -> [&[Vec<f64>]; 2] {
        let [u, v] = degrees.map(|key| {
            self.0
                .iter()
                .position(|(known, _)| *known == key)
                .unwrap_or_else(|| {
                    self.0.push((key, product_weights(key[0], key[1])));
                    self.0.len() - 1
                })
        });
        [&self.0[u].1, &self.0[v].1]
    }
}

pub(in crate::nurbs) fn binomial(n: usize, k: usize) -> f64 {
    (0..k.min(n - k)).fold(1., |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

/// The Bernstein polynomials of degree `n` at `t`.
pub(in crate::nurbs) fn basis(n: usize, t: f64) -> Vec<f64> {
    (0..n).fold(vec![1.], |lower, degree| {
        (0..=degree + 1)
            .map(|i| {
                let left = if i > 0 { lower[i - 1] * t } else { 0. };
                let right = if i <= degree { lower[i] * (1. - t) } else { 0. };
                left + right
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn products_and_derivatives_of_polynomials_in_t() {
        // t and 1 - t, of degree 1.
        let t = Bernstein {
            coefficients: vec![0., 1.],
            shape: [2, 1],
        };
        let rest = Bernstein {
            coefficients: vec![1., 0.],
            shape: [2, 1],
        };
        // t(1 - t) = ½ B₁², and its derivative 1 - 2t.
        let product = t.times(&rest, &mut ProductWeights::default());
        assert_eq!(product.coefficients, vec![0., 0.5, 0.]);
        assert_eq!(product.derivative(0).coefficients, vec![1., -1.]);
        assert_eq!(basis(2, 0.5), vec![0.25, 0.5, 0.25]);
        assert_eq!(product_weights(1, 1), vec![vec![1., 0.5], vec![0.5, 1.]]);
    }

    /// How far a product's value may be from the product of the values by rounding.
    const PRODUCT_ROUNDING: f64 = 1e-13;

    impl Bernstein<f64> {
        fn value(&self, s: f64, t: f64) -> f64 {
            let [along_u, along_v] =
                [(0, s), (1, t)].map(|(axis, x)| basis(self.shape[axis] - 1, x));
            along_u
                .iter()
                .enumerate()
                .flat_map(|(i, bu)| {
                    along_v
                        .iter()
                        .enumerate()
                        .map(move |(j, bv)| (i, j, bu * bv))
                })
                .map(|(i, j, b)| self.at(i, j) * b)
                .sum()
        }
    }

    #[test]
    fn a_product_of_patches_has_the_product_of_their_values() {
        // Degrees 2 by 1 and 1 by 2, so the product is of degrees 3 by 3.
        let a = Bernstein {
            coefficients: vec![1., -2., 0.5, 3., 2., -1.],
            shape: [3, 2],
        };
        let b = Bernstein {
            coefficients: vec![2., 1., -1., 0.5, 4., 1.5],
            shape: [2, 3],
        };
        let mut weights = ProductWeights::default();
        let product = a.times(&b, &mut weights);
        let again = a.times(&b, &mut weights);
        assert_eq!(product.shape, [4, 4]);
        assert_eq!(again, product);
        for (s, t) in [(0., 0.), (0.3, 0.8), (1., 0.25), (0.6, 1.)] {
            let gap = product.value(s, t) - a.value(s, t) * b.value(s, t);
            assert!(gap.abs() < PRODUCT_ROUNDING, "{gap} at ({s}, {t})");
        }
    }
}
