/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::nurbs::BezierPatch;
use crate::nurbs::Homogeneous;
use crate::nurbs::MAX_DEGREE;
use crate::nurbs::bezier::split_net;
use crate::nurbs::knots::BINOMIAL;

impl BezierPatch {
    /// Whether every point is further than `radius` from `p` along the unit `direction`.
    /// False when the control hull does not prove this or the patch is invalid.
    pub fn beyond(&self, p: &Point3, direction: Vector3, radius: f64) -> bool {
        self.valid() && crate::nurbs::outside::beyond(&self.net, p, direction, radius)
    }

    /// Proven bounds on the size of the point and of its mixed derivatives `[i][j]` over the
    /// patch, zero for `i + j >= COUNT`; `None` for an order past the limit, a patch of no width, a
    /// weight that is not positive, and values that are not finite.
    pub fn derivative_bounds<const COUNT: usize>(&self) -> Option<[[f64; COUNT]; COUNT]> {
        if COUNT > MAX_DEGREE + 1 || !self.valid() {
            return None;
        }
        let anchor = self.net.first()?.point();
        let max_weight = self.net.iter().map(|p| p.weight).fold(0., f64::max);
        let min_weight = self
            .net
            .iter()
            .map(|p| p.weight / max_weight)
            .fold(f64::INFINITY, f64::min);
        if min_weight <= 0. {
            return None;
        }
        // Translating before differentiating avoids bounds growing with the position in space.
        let mut rows = self
            .net
            .iter()
            .map(|p| Homogeneous {
                weighted: p.weighted / max_weight - anchor * (p.weight / max_weight),
                weight: p.weight / max_weight,
            })
            .collect::<Vec<_>>();
        let [p, q] = self.degrees;
        let widths = [self.u.1 - self.u.0, self.v.1 - self.v.0];
        let mut weighted = [[Interval::ZERO; COUNT]; COUNT];
        let mut weights = [[(0., 0.); COUNT]; COUNT];
        let mut net = Vec::with_capacity(rows.len());
        for i in 0..COUNT.min(p + 1) {
            net.clone_from(&rows);
            for j in 0..(COUNT - i).min(q + 1) {
                if net
                    .iter()
                    .any(|h| !h.weight.is_finite() || !h.weighted.is_finite())
                {
                    return None;
                }
                weighted[i][j] = Interval {
                    lo: net
                        .iter()
                        .map(|h| h.weighted)
                        .fold(Vector3::splat(f64::INFINITY), Vector3::min),
                    hi: net
                        .iter()
                        .map(|h| h.weighted)
                        .fold(Vector3::splat(f64::NEG_INFINITY), Vector3::max),
                };
                weights[i][j] = (
                    net.iter().map(|h| h.weight).fold(f64::INFINITY, f64::min),
                    net.iter()
                        .map(|h| h.weight)
                        .fold(f64::NEG_INFINITY, f64::max),
                );
                if j < q {
                    let scale = (q - j) as f64 / widths[1];
                    let stride = q - j + 1;
                    for row in 0..=p - i {
                        for col in 0..stride - 1 {
                            let a = net[row * stride + col];
                            let b = net[row * stride + col + 1];
                            net[row * (stride - 1) + col] = Homogeneous {
                                weighted: (b.weighted - a.weighted) * scale,
                                weight: (b.weight - a.weight) * scale,
                            };
                        }
                    }
                    net.truncate((p - i + 1) * (stride - 1));
                }
            }
            if i < p {
                let scale = (p - i) as f64 / widths[0];
                let count = rows.len() - (q + 1);
                for k in 0..count {
                    let (a, b) = (rows[k], rows[k + q + 1]);
                    rows[k] = Homogeneous {
                        weighted: (b.weighted - a.weighted) * scale,
                        weight: (b.weight - a.weight) * scale,
                    };
                }
                rows.truncate(count);
            }
        }
        let mut enclosures = [[Interval::ZERO; COUNT]; COUNT];
        // D^(i,j)(w S) gives a triangular recurrence, also above the polynomial degrees.
        // Signed intervals retain cancellations that magnitude sums lose for rational derivatives.
        for i in 0..COUNT {
            for j in 0..COUNT - i {
                let numerator = (0..=i)
                    .flat_map(|a| (0..=j).map(move |b| (a, b)))
                    .filter(|&(a, b)| a + b > 0)
                    .fold(weighted[i][j], |value, (a, b)| {
                        let scale = BINOMIAL[i][a] * BINOMIAL[j][b];
                        let term = enclosures[i - a][j - b]
                            .scaled(weights[a][b].0 * scale, weights[a][b].1 * scale);
                        Interval {
                            lo: value.lo - term.hi,
                            hi: value.hi - term.lo,
                        }
                    });
                enclosures[i][j] = numerator.scaled(1., 1. / min_weight);
                if !enclosures[i][j].lo.is_finite() || !enclosures[i][j].hi.is_finite() {
                    return None;
                }
            }
        }
        if COUNT > 0 {
            enclosures[0][0].lo += anchor;
            enclosures[0][0].hi += anchor;
        }
        let bounds = enclosures.map(|row| row.map(|b| b.lo.abs().max(b.hi.abs()).length()));
        bounds
            .iter()
            .flatten()
            .all(|b| b.is_finite())
            .then_some(bounds)
    }

    /// The two patches either side of `parameter` along `axis`, each over its part of the
    /// parameters; `None` for a parameter not inside the patch and an axis other than 0 or 1.
    pub fn split(&self, axis: usize, parameter: f64) -> Option<[Self; 2]> {
        if axis > 1 || !self.valid() {
            return None;
        }
        let (from, to) = [self.u, self.v][axis];
        if !(from < parameter && parameter < to) {
            return None;
        }
        let t = (parameter - from) / (to - from);
        if !(0. < t && t < 1.) {
            return None;
        }
        let shape = [self.degrees[0] + 1, self.degrees[1] + 1];
        let (low, high) = split_net(&self.net, shape, axis, t);
        let mut left = Self {
            net: low,
            ..self.clone()
        };
        let mut right = Self {
            net: high,
            ..self.clone()
        };
        match axis {
            0 => {
                left.u.1 = parameter;
                right.u.0 = parameter;
            }
            _ => {
                left.v.1 = parameter;
                right.v.0 = parameter;
            }
        }
        (left.valid() && right.valid()).then_some([left, right])
    }

    fn valid(&self) -> bool {
        self.degrees.iter().all(|&p| p <= MAX_DEGREE)
            && self.net.len() == (self.degrees[0] + 1) * (self.degrees[1] + 1)
            && [self.u, self.v]
                .into_iter()
                .all(|(a, b)| a.is_finite() && b.is_finite() && a < b && (b - a).is_finite())
            && self.net.iter().all(|h| {
                h.weight > 0.
                    && h.weight.is_finite()
                    && h.weighted.is_finite()
                    && h.point().is_finite()
            })
    }
}

#[derive(Clone, Copy)]
struct Interval {
    lo: Vector3,
    hi: Vector3,
}

impl Interval {
    const ZERO: Self = Self {
        lo: Vector3::ZERO,
        hi: Vector3::ZERO,
    };

    fn scaled(self, lo: f64, hi: f64) -> Self {
        let corners = [self.lo * lo, self.lo * hi, self.hi * lo, self.hi * hi];
        if corners.iter().any(|p| !p.is_finite()) {
            return Self {
                lo: Vector3::splat(f64::NEG_INFINITY),
                hi: Vector3::splat(f64::INFINITY),
            };
        }
        Self {
            lo: corners
                .into_iter()
                .fold(Vector3::splat(f64::INFINITY), Vector3::min),
            hi: corners
                .into_iter()
                .fold(Vector3::splat(f64::NEG_INFINITY), Vector3::max),
        }
    }
}
