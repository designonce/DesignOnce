/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Proven bounds on second derivatives over each knot span, for planning how finely to sample.
//!
//! The derivatives of a polynomial Bézier piece are Bézier pieces whose control points are the
//! scaled differences of its control points, so the largest of those bounds them. A rational piece
//! is `C = A / w` for polynomials `A` and `w`, whose derivatives are `C' = N / w²` with
//! `N = A'w - Aw'` and `C'' = M / w³` with `M = N'w - 2Nw'`, both polynomials. So the largest
//! coefficient of `M` over the least of `w` bounds `|C''|`. The bound of a rational span is the
//! least of those of the span and of its halves, quarters and so on, as the pieces get flatter.
//! These do not rise from one level to the next but for rounding, and the halving stops once a
//! level lowers none of them by [`LEAST_GAIN`] of it.

use golf_spaces::Coords;
use golf_spaces::Vector3;

use crate::nurbs::Homogeneous;
use crate::nurbs::Spline;
use crate::nurbs::SplineSurface;
use crate::nurbs::bernstein::Bernstein;
use crate::nurbs::bernstein::ProductWeights;

/// The most times a rational span is halved, or a rational patch quartered, to tighten its bound.
const MAX_HALVINGS: usize = 3;

/// The share of a rational bound that one level of halving must take off it, for any of the
/// bounds, for the next level to be tried.
const LEAST_GAIN: f64 = 0.1;

/// A bound on `|C''|` over one span of a curve's domain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanBound {
    /// The span's parameters, from start to end.
    pub domain: (f64, f64),
    /// The largest `|C''|` can be over the span, in the curve's units per parameter squared.
    pub bound: f64,
}

/// Bounds on `|S_uu|`, `|S_uv|` and `|S_vv|` over one patch of a surface's domain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PatchBounds {
    /// The patch's `u` parameters, from start to end.
    pub u: (f64, f64),
    /// The patch's `v` parameters, from start to end.
    pub v: (f64, f64),
    /// The largest `|S_uu|` can be over the patch.
    pub uu: f64,
    /// The largest `|S_uv|` can be over the patch.
    pub uv: f64,
    /// The largest `|S_vv|` can be over the patch.
    pub vv: f64,
}

impl<V: Coords> Spline<V> {
    /// A bound on `|C''|` over each span with any width, in order.
    pub fn second_bounds(&self) -> Vec<SpanBound> {
        let mut weights = ProductWeights::default();
        self.bezier_segments()
            .into_iter()
            .map(|segment| {
                let (a, b) = segment.domain;
                let shape = [segment.points.len(), 1];
                let bound = match self.is_rational() {
                    false => polynomial_second(&segment.points, b - a),
                    true => {
                        let halves = |piece: &Vec<_>| {
                            let (left, right) = crate::nurbs::chords::bezier_split(piece, 0.5);
                            vec![left, right]
                        };
                        finest(segment.points, [b - a, 1.], halves, |piece, widths| {
                            rational_second(piece, shape, widths, &mut weights)
                        })[0]
                    }
                };
                SpanBound {
                    domain: segment.domain,
                    bound,
                }
            })
            .collect()
    }
}

impl<V: Coords> crate::nurbs::BezierSegment<V> {
    /// Proven bounds on the size of the point and of its next derivatives over the span, for
    /// positive weights; `None` for an order past the limit, a span of no width, a weight that is
    /// not positive, and values that are not finite.
    pub fn derivative_bounds<const COUNT: usize>(&self) -> Option<[f64; COUNT]> {
        self.derivative_bounds_over(self.domain.0, self.domain.1)
    }

    /// [`derivative_bounds`](Self::derivative_bounds) over the part of the span from `from` to
    /// `to`, which lies within its domain; `None` also where the range is not inside the domain or
    /// not increasing. Each derivative's control points are cut to the range, so the bounds close
    /// on the derivatives' values as the range narrows.
    pub fn derivative_bounds_over<const COUNT: usize>(
        &self,
        from: f64,
        to: f64,
    ) -> Option<[f64; COUNT]> {
        if COUNT > crate::nurbs::MAX_DEGREE + 1 {
            return None;
        }
        let (start, end) = self.domain;
        let width = end - start;
        let anchor = self.points.first()?.point();
        let min_weight = self
            .points
            .iter()
            .map(|p| p.weight)
            .fold(f64::INFINITY, f64::min);
        if !(width.is_finite() && width > 0. && min_weight > 0.)
            || !(start <= from && from < to && to <= end)
            || self
                .points
                .iter()
                .any(|p| !p.weight.is_finite() || !p.weighted.is_finite())
        {
            return None;
        }
        // Cutting a net is a convex combination of its points, so it adds no more than rounding.
        let cut = |net: &[Homogeneous<V>]| {
            let mut piece = net.to_vec();
            if piece.is_empty() {
                return piece;
            }
            if to < end {
                piece = crate::nurbs::chords::bezier_split(&piece, (to - start) / width).0;
            }
            if start < from {
                piece = crate::nurbs::chords::bezier_split(&piece, (from - start) / (to - start)).1;
            }
            piece
        };
        let mut net = self
            .points
            .iter()
            .map(|p| crate::nurbs::Homogeneous {
                weighted: p.weighted - anchor * p.weight,
                weight: p.weight,
            })
            .collect::<Vec<_>>();
        let min_weight = cut(&net)
            .iter()
            .map(|p| p.weight)
            .fold(f64::INFINITY, f64::min);
        let mut weighted = [0.; COUNT];
        let mut weights = [0.; COUNT];
        for order in 0..COUNT {
            let piece = cut(&net);
            weighted[order] = piece.iter().map(|p| p.weighted.length()).fold(0., f64::max);
            weights[order] = piece.iter().map(|p| p.weight.abs()).fold(0., f64::max);
            let scale = net.len().saturating_sub(1) as f64 / width;
            net = net
                .windows(2)
                .map(|p| crate::nurbs::Homogeneous {
                    weighted: (p[1].weighted - p[0].weighted) * scale,
                    weight: (p[1].weight - p[0].weight) * scale,
                })
                .collect();
        }
        if min_weight.is_nan() || min_weight <= 0. {
            return None;
        }
        let mut bounds = [0.; COUNT];
        for order in 0..COUNT {
            let correction = (1..=order)
                .map(|i| crate::nurbs::knots::BINOMIAL[order][i] * weights[i] * bounds[order - i])
                .sum::<f64>();
            bounds[order] = (weighted[order] + correction) / min_weight;
        }
        if let Some(point) = bounds.first_mut() {
            *point += anchor.length();
        }
        bounds.iter().all(|b| b.is_finite()).then_some(bounds)
    }
}

/// The least, over `net` and the levels of up to [`MAX_HALVINGS`] splits of it by `split`, of the
/// largest `bound` of its pieces, each given the widths of a piece's domain. Each split halves
/// those widths.
fn finest<P>(
    net: P,
    widths: [f64; 2],
    split: impl Fn(&P) -> Vec<P>,
    mut bound: impl FnMut(&P, [f64; 2]) -> [f64; 3],
) -> [f64; 3] {
    let mut least = bound(&net, widths);
    let mut pieces = vec![net];
    for level in 1..=MAX_HALVINGS {
        pieces = pieces.iter().flat_map(&split).collect();
        let widths = widths.map(|width| width / (1 << level) as f64);
        let most = pieces
            .iter()
            .map(|piece| bound(piece, widths))
            .fold([0f64; 3], |most, bounds| {
                std::array::from_fn(|k| most[k].max(bounds[k]))
            });
        let lowered = (0..3).any(|k| most[k] < least[k] * (1. - LEAST_GAIN));
        least = std::array::from_fn(|k| least[k].min(most[k]));
        if !lowered {
            break;
        }
    }
    least
}

/// The largest second difference of a polynomial Bézier piece over a domain `width` wide, scaled
/// to `|C''|`.
fn polynomial_second<V: Coords>(points: &[Homogeneous<V>], width: f64) -> f64 {
    let p = points.len().saturating_sub(1);
    if p < 2 {
        return 0.;
    }
    let scale = (p * (p - 1)) as f64 / (width * width);
    points
        .windows(3)
        .map(|w| (w[2].weighted - w[1].weighted * 2. + w[0].weighted).length())
        .fold(0., f64::max)
        * scale
}

impl SplineSurface {
    /// Bounds on the second derivatives over each patch with any area, in order.
    pub fn second_bounds(&self) -> Vec<PatchBounds> {
        let mut weights = ProductWeights::default();
        self.bezier_patches()
            .into_iter()
            .map(|patch| {
                let shape = [patch.degrees[0] + 1, patch.degrees[1] + 1];
                let widths = [patch.u.1 - patch.u.0, patch.v.1 - patch.v.0];
                let [uu, uv, vv] = match self.is_rational() {
                    false => polynomial_patch(&patch.net, shape, widths),
                    true => finest(
                        patch.net,
                        widths,
                        |piece| crate::nurbs::bezier::quarters(piece, shape).to_vec(),
                        |piece, widths| rational_second(piece, shape, widths, &mut weights),
                    ),
                };
                PatchBounds {
                    u: patch.u,
                    v: patch.v,
                    uu,
                    uv,
                    vv,
                }
            })
            .collect()
    }
}

/// The bounds of a polynomial Bézier patch, whose u-major net of `shape` is `net`, over a domain
/// `widths` wide each way, from the second differences of its net.
fn polynomial_patch(
    net: &[Homogeneous<Vector3>],
    [rows, cols]: [usize; 2],
    [du, dv]: [f64; 2],
) -> [f64; 3] {
    let (p, q) = (rows - 1, cols - 1);
    let at = |i: usize, j: usize| net[i * cols + j].weighted;
    let largest = |values: &mut dyn Iterator<Item = f64>| values.fold(0., f64::max);
    let uu = match p >= 2 {
        true => {
            largest(&mut (0..=p - 2).flat_map(|i| {
                (0..=q).map(move |j| (at(i + 2, j) - at(i + 1, j) * 2. + at(i, j)).length())
            })) * (p * (p - 1)) as f64
                / (du * du)
        }
        false => 0.,
    };
    let vv = match q >= 2 {
        true => {
            largest(&mut (0..=p).flat_map(|i| {
                (0..=q - 2).map(move |j| (at(i, j + 2) - at(i, j + 1) * 2. + at(i, j)).length())
            })) * (q * (q - 1)) as f64
                / (dv * dv)
        }
        false => 0.,
    };
    let uv = largest(&mut (0..p).flat_map(|i| {
        (0..q).map(move |j| (at(i + 1, j + 1) - at(i + 1, j) - at(i, j + 1) + at(i, j)).length())
    })) * (p * q) as f64
        / (du * dv);
    [uu, uv, vv]
}

/// Bounds on `|S_uu|`, `|S_uv|` and `|S_vv|` over the rational Bézier patch whose u-major net of
/// `shape` is `net`, over a domain `widths` wide each way. A curve is a patch one point across.
fn rational_second<V: Coords>(
    net: &[Homogeneous<V>],
    shape: [usize; 2],
    [du, dv]: [f64; 2],
    weights: &mut ProductWeights,
) -> [f64; 3] {
    let a = Bernstein {
        coefficients: net.iter().map(|h| h.weighted).collect(),
        shape,
    };
    let w = Bernstein {
        coefficients: net.iter().map(|h| h.weight).collect(),
        shape,
    };
    let lightest = w.coefficients.iter().copied().fold(f64::INFINITY, f64::min);
    let w_along = [w.derivative(0), w.derivative(1)];
    let mut first = |axis: usize| {
        a.derivative(axis)
            .times(&w, weights)
            .minus(&a.times(&w_along[axis], weights))
    };
    let along = [first(0), first(1)];
    let mut largest = |n: &Bernstein<V>, axis: usize| {
        let along_w = n.derivative(axis).times(&w, weights);
        let along_n = n.times(&w_along[axis], weights);
        along_w
            .coefficients
            .iter()
            .zip(&along_n.coefficients)
            .map(|(&a, &b)| (a - b * 2.).length())
            .fold(0., f64::max)
            / lightest.powi(3)
    };
    [
        largest(&along[0], 0) / (du * du),
        largest(&along[0], 1) / (du * dv),
        largest(&along[1], 1) / (dv * dv),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The number of pieces `bound` sees, and the bound found, where each level of halving
    /// multiplies the bound by `factor`.
    fn halvings(factor: f64) -> (usize, [f64; 3]) {
        let mut seen = 0;
        let least = finest(
            0usize,
            [1., 1.],
            |&level| vec![level + 1; 2],
            |&level, _| {
                seen += 1;
                [factor.powi(level as i32), 0., 0.]
            },
        );
        (seen, least)
    }

    #[test]
    fn halving_stops_once_a_level_lowers_no_bound_enough() {
        assert_eq!(halvings(0.5), (1 + 2 + 4 + 8, [0.125, 0., 0.]));
        assert_eq!(halvings(0.95), (1 + 2, [0.95, 0., 0.]));
        assert_eq!(halvings(1.5), (1 + 2, [1., 0., 0.]));
    }
}
