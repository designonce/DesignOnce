/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Proven bounds on a NURBS space curve's torsion, the rate its Frenet frame turns about the
//! tangent.
//!
//! On a rational piece `C = A / w`, the polynomials `N = A'w - Aw' = w² C'` and
//! `M = N'w - 2Nw' = w³ C''` give the binormal as the direction of `P = N × M`. It turns
//! `|P × P'| / |P|²` for each unit of the parameter while the curve moves `|N| / w²`, so the size of
//! the torsion is `|P × P'| w² / (|P|² |N|)`. The largest coefficients of `P × P'` and `w`, over the
//! least of `|P|²` and `|N|²`, bound it. On a polynomial piece `N = C'` and `M = C''`.

use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::nurbs::BezierSegment;
use crate::nurbs::Spline;
use crate::nurbs::bernstein::Bernstein;
use crate::nurbs::bernstein::ProductWeights;
use crate::nurbs::curvature::Scalar;
use crate::nurbs::curvature::Vector;

/// The most times a stretch of a span is halved before [`Spline::torsion_within`] gives up on
/// it: enough to halve a span down to near the rounding of its parameters.
const MAX_HALVINGS: usize = 40;

/// A stretch of a curve where [`Spline::torsion_within`] could not prove its bound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Twist {
    /// The stretch's parameters, from start to end.
    pub domain: (f64, f64),
    /// Whether the curvature is zero, to rounding, at the stretch's middle, or could not be
    /// proven above zero over a stretch halved the most times. Otherwise the torsion at its
    /// middle is past the bound, or could not be proven within it.
    pub straightens: bool,
}

impl Spline<Vector3> {
    /// Proves, from the Bernstein coefficients of each span's derivatives over halves of it, that
    /// the curvature is nowhere zero and the size of the torsion is at most `most` for each unit
    /// of length. Gives the first stretch where the curvature at its middle is zero to rounding,
    /// the torsion there is past `most`, or no proof was found after halving it
    /// 40 times.
    pub fn torsion_within(&self, most: f64) -> Result<(), Twist> {
        let mut weights = ProductWeights::default();
        self.bezier_segments().iter().try_for_each(|segment| {
            let mut stretches = vec![(segment.domain, 0)];
            while let Some(((from, to), halvings)) = stretches.pop() {
                let bound = torsion_bound(segment, from, to, self.is_rational(), &mut weights);
                if bound.is_some_and(|b| b <= most) {
                    continue;
                }
                let middle = from + (to - from) / 2.;
                let [_, first, second, third] = self.derivatives::<4>(middle);
                let bend = first.cross(second);
                let straight = bend.length() <= rounding::of(first.length() * second.length());
                let torsion = bend.dot(third).abs() / bend.length_squared();
                let last = halvings == MAX_HALVINGS || !(from < middle && middle < to);
                if straight || torsion > most || last {
                    return Err(Twist {
                        domain: (from, to),
                        straightens: straight || (last && bound.is_none()),
                    });
                }
                stretches.push(((middle, to), halvings + 1));
                stretches.push(((from, middle), halvings + 1));
            }
            Ok(())
        })
    }
}

/// A proven bound on the size of the torsion of `segment` from `from` to `to`, within its domain;
/// `None` where the curvature is not proven above zero or a weight not above zero.
fn torsion_bound(
    segment: &BezierSegment<Vector3>,
    from: f64,
    to: f64,
    rational: bool,
    weights: &mut ProductWeights,
) -> Option<f64> {
    let (start, end) = segment.domain;
    let mut net = segment.points.clone();
    if to < end {
        net = crate::nurbs::bezier_split(&net, (to - start) / (end - start)).0;
    }
    if start < from {
        net = crate::nurbs::bezier_split(&net, (from - start) / (to - start)).1;
    }
    let shape = [net.len(), 1];
    let most_weight = net.iter().map(|h| h.weight).fold(0., f64::max);
    let least_weight = net.iter().map(|h| h.weight).fold(f64::INFINITY, f64::min);
    if least_weight.is_nan() || least_weight <= 0. {
        return None;
    }
    let anchor = net[net.len() / 2].point();
    let frame = rounding::size_of(net.iter().map(|h| h.point()));
    // Moved to the anchor, the points' coordinates are within the rounding of the frame, so their
    // lengths within twice that.
    let a = Vector {
        polynomial: Bernstein {
            coefficients: net
                .iter()
                .map(|h| match rational {
                    true => (h.weighted - anchor * h.weight) / most_weight,
                    false => h.point() - anchor,
                })
                .collect(),
            shape,
        },
        error: 2. * rounding::of(frame),
    };
    let (n, m) = match rational {
        false => {
            let n = a.derivative(0);
            let m = n.derivative(0);
            (n, m)
        }
        true => {
            let w = Scalar {
                polynomial: Bernstein {
                    coefficients: net.iter().map(|h| h.weight / most_weight).collect(),
                    shape,
                },
                error: rounding::of(1.),
            };
            let wd = w.derivative(0);
            let n =
                a.derivative(0)
                    .times(&w, weights)
                    .combined(&a.times(&wd, weights), -1., weights);
            let m =
                n.derivative(0)
                    .times(&w, weights)
                    .combined(&n.times(&wd, weights), -2., weights);
            (n, m)
        }
    };
    let p = n.cross(&m, weights);
    let turn = p.cross(&p.derivative(0), weights);
    let (least_p, _) = p.dot(&p, weights).range();
    let (least_n, _) = n.dot(&n, weights).range();
    if !(least_p > 0. && least_n > 0.) {
        return None;
    }
    // The weights, divided by the largest, are at most one.
    let bound = (turn.most() + turn.error) / (least_p * least_n.sqrt());
    // The square root and quotients above round by a few units of the last place each.
    let bound = bound + rounding::of(bound);
    bound.is_finite().then_some(bound)
}
