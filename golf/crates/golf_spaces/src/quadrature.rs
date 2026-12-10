/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Gauss–Legendre quadrature. The nodes and weights come from Bogaert's method, with the sine and
//! cosine from [`crate::real`] so that a native build and a wasm32 build give the same rule.

mod bogaert;

use core::num::NonZeroUsize;
use std::sync::OnceLock;

use bogaert::NodeWeightPair;

/// How many rules [`doubling_rule`] gives.
const DOUBLINGS: usize = 8;

/// The rule of degree `8 << k` for `k` below 8, so of 8 to 1024 nodes, built the first time it is
/// asked for and shared after; `None` from `k = 8`.
pub fn doubling_rule(k: usize) -> Option<&'static GaussLegendre> {
    static RULES: [OnceLock<GaussLegendre>; DOUBLINGS] = [const { OnceLock::new() }; DOUBLINGS];
    let rule = RULES.get(k)?;
    let degree = NonZeroUsize::new(8 << k)?;
    Some(rule.get_or_init(|| GaussLegendre::new(degree)))
}

/// The rule of a given degree: it integrates polynomials of degree `2 * degree - 1` exactly.
#[derive(Clone, Debug, PartialEq)]
pub struct GaussLegendre {
    /// Nodes in `[-1, 1]` in increasing order, each with its weight.
    pairs: Box<[(f64, f64)]>,
}

impl GaussLegendre {
    /// The rule with `degree` nodes.
    pub fn new(degree: NonZeroUsize) -> Self {
        let n = degree.get();
        let pairs = (1..=n)
            .rev()
            .map(|k| NodeWeightPair::new(n, k).into_tuple())
            .collect();
        Self { pairs }
    }

    /// The integral of `integrand` over `[a, b]`.
    pub fn integrate(&self, a: f64, b: f64, mut integrand: impl FnMut(f64) -> f64) -> f64 {
        let result: f64 = self
            .pairs
            .iter()
            .map(|&(x, w)| integrand(0.5 * ((b - a) * x + (b + a))) * w)
            .sum();
        0.5 * (b - a) * result
    }

    /// The integral of each of the `N` values `integrand` gives, over `[a, b]`, from one evaluation
    /// at each node.
    pub fn integrate_each<const N: usize>(
        &self,
        a: f64,
        b: f64,
        mut integrand: impl FnMut(f64) -> [f64; N],
    ) -> [f64; N] {
        let sums = self.pairs.iter().fold([0.; N], |mut sums, &(x, w)| {
            let values = integrand(0.5 * ((b - a) * x + (b + a)));
            sums.iter_mut().zip(values).for_each(|(s, v)| *s += v * w);
            sums
        });
        sums.map(|s| 0.5 * (b - a) * s)
    }
}
