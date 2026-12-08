/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Whether a surface over a rectangle of parameters meets itself across one parameter, and how
//! smoothly.

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Vector3;

use super::Surface;
use super::limit_normal::binomial;
use crate::geometry::GeometryError;
use crate::geometry::UVmm;
use crate::nurbs::Homogeneous;

/// The orders of continuity across a seam where a surface meets itself, each from 0 to 2:
/// `geometric` of the iso curves' unit tangents and curvatures (G), and `parametric` of their
/// derivatives (C). `parametric` is never above `geometric`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeamContinuity {
    /// The order of geometric continuity (G0 to G2).
    pub geometric: u8,
    /// The order of parametric continuity (C0 to C2).
    pub parametric: u8,
}

/// A difference of derivatives no longer than this fraction of their size is rounding.
const ROUNDING: f64 = 1e-9;

/// The most Bézier pieces of the gap between the boundary curves that are cut in half before each
/// remaining piece is judged by the gap at its ends and middle.
const MOST_PIECES: usize = 4096;

/// How many equal steps each knot span of a seam is sampled at for its continuity.
const STEPS_PER_SPAN: usize = 4;

impl Surface {
    /// Whether the surface over `rectangle` meets itself across parameter `across` (0 for `u`, 1
    /// for `v`): its boundary curves at the low and high ends of `across` are within `tolerance`
    /// of each other at each value of the other parameter. Where they are, the continuity across
    /// the seam, the lowest found at each knot of the seam and at 3 points in each span, apart
    /// from points where both iso curves across stop. The iso curves' tangents are G1 within
    /// `angle` radians; their derivatives, curvatures and second derivatives agree where they
    /// differ by at most `angle` of their length.
    ///
    /// NURBS surfaces and planes only, others are
    /// [`UnsupportedSurface`](GeometryError::UnsupportedSurface); a NURBS's rectangle outside its
    /// domain, not finite or not ordered is [`SurfaceDomain`](GeometryError::SurfaceDomain). Where
    /// the boundary curves are furthest apart within rounding of `tolerance`, either answer may be
    /// given.
    pub fn closure(
        &self,
        rectangle: [UVmm; 2],
        across: usize,
        tolerance: f64,
        angle: f64,
    ) -> Result<Option<SeamContinuity>, GeometryError> {
        let [low, high] = rectangle;
        let along = 1 - across.min(1);
        let across = 1 - along;
        let ordered =
            (0..2).all(|i| low.0[i].is_finite() && high.0[i].is_finite() && low.0[i] <= high.0[i]);
        if !ordered {
            return Err(GeometryError::SurfaceDomain);
        }
        match self {
            Surface::Plane(_) => Ok((high.0[across] - low.0[across] <= tolerance).then_some(
                SeamContinuity {
                    geometric: 2,
                    parametric: 2,
                },
            )),
            Surface::Nurbs(n) => {
                let nurbs = n.nurbs();
                let (min, max) = nurbs.domain();
                let inside = (0..2).all(|i| min[i] <= low.0[i] && high.0[i] <= max[i]);
                if !inside {
                    return Err(GeometryError::SurfaceDomain);
                }
                let boundary = |at: f64| {
                    let curve = match across {
                        0 => nurbs.isocurve_u(at),
                        _ => nurbs.isocurve_v(at),
                    };
                    let (from, to) = (low.0[along], high.0[along]);
                    match from == min[along] && to == max[along] || from == to {
                        true => Ok(curve),
                        false => curve.segment(from, to),
                    }
                };
                let (first, last) = (boundary(low.0[across])?, boundary(high.0[across])?);
                if !within(&first, &last, tolerance) {
                    return Ok(None);
                }
                Ok(Some(seam_continuity(
                    nurbs, &first, rectangle, across, angle,
                )))
            }
            _ => Err(GeometryError::UnsupportedSurface),
        }
    }
}

/// Whether two curves on the same knots are within `tolerance` of each other at each parameter.
fn within(
    first: &crate::nurbs::NurbsCurve<Vector3>,
    last: &crate::nurbs::NurbsCurve<Vector3>,
    tolerance: f64,
) -> bool {
    let mut pieces = first
        .bezier_segments()
        .into_iter()
        .zip(last.bezier_segments())
        .map(|(a, b)| (a.points, b.points))
        .collect::<Vec<_>>();
    let mut cut = 0;
    while let Some((a, b)) = pieces.pop() {
        let ends_apart = [0., 0.5, 1.]
            .into_iter()
            .any(|t| (at(&a, t).point() - at(&b, t).point()).length() > tolerance);
        if ends_apart {
            return false;
        }
        if gap_bound(&a, &b) <= tolerance || cut >= MOST_PIECES {
            continue;
        }
        cut += 1;
        let ((a0, a1), (b0, b1)) = (halves(&a), halves(&b));
        pieces.push((a0, b0));
        pieces.push((a1, b1));
    }
    true
}

/// A bound on the distance between two rational Bézier curves of one degree at each parameter:
/// the Bernstein coefficients of `A W' - A' W` over those of `W W'`.
fn gap_bound(a: &[Homogeneous<Vector3>], b: &[Homogeneous<Vector3>]) -> f64 {
    let n = a.len() - 1;
    let (numerator, denominator) = (0..=2 * n).fold((0_f64, f64::INFINITY), |(most, least), k| {
        let (top, bottom) =
            (k.saturating_sub(n)..=k.min(n)).fold((Vector3::ZERO, 0.), |(top, bottom), i| {
                let (j, c) = (
                    k - i,
                    binomial(n, i) * binomial(n, k - i) / binomial(2 * n, k),
                );
                (
                    top + (a[i].weighted * b[j].weight - b[i].weighted * a[j].weight) * c,
                    bottom + a[i].weight * b[j].weight * c,
                )
            });
        (most.max(top.length()), least.min(bottom))
    });
    numerator / denominator
}

/// The point of a Bézier curve at `t` in `[0, 1]`, by de Casteljau's steps.
fn at(points: &[Homogeneous<Vector3>], t: f64) -> Homogeneous<Vector3> {
    let mut row = points.to_vec();
    for len in (1..row.len()).rev() {
        for i in 0..len {
            row[i] = row[i] * (1. - t) + row[i + 1] * t;
        }
    }
    row[0]
}

/// A Bézier curve cut in two at its middle.
fn halves(
    points: &[Homogeneous<Vector3>],
) -> (Vec<Homogeneous<Vector3>>, Vec<Homogeneous<Vector3>>) {
    let mut row = points.to_vec();
    let (mut left, mut right) = (vec![row[0]], vec![row[row.len() - 1]]);
    for len in (1..row.len()).rev() {
        for i in 0..len {
            row[i] = (row[i] + row[i + 1]) * 0.5;
        }
        left.push(row[0]);
        right.push(row[len - 1]);
    }
    right.reverse();
    (left, right)
}

/// The lowest continuity across the seam at each knot of `seam` and at points between.
fn seam_continuity(
    nurbs: &crate::nurbs::NurbsSurface,
    seam: &crate::nurbs::NurbsCurve<Vector3>,
    [low, high]: [UVmm; 2],
    across: usize,
    angle: f64,
) -> SeamContinuity {
    let width = high.0[across] - low.0[across];
    let breaks = seam.knots().breakpoints().collect::<Vec<_>>();
    let samples = breaks.windows(2).flat_map(|w| {
        (0..STEPS_PER_SPAN).map(move |i| w[0] + (w[1] - w[0]) * i as f64 / STEPS_PER_SPAN as f64)
    });
    let derivatives = |at: f64, end: UVmm, left: bool| {
        let mut uv = end.0;
        uv[1 - across] = at;
        let mut sides = [false; 2];
        sides[across] = left;
        let d = nurbs.derivatives_from_left::<3>(Point2::new(uv[0], uv[1]), sides);
        match across {
            0 => [d[1][0], d[2][0]],
            _ => [d[0][1], d[0][2]],
        }
    };
    samples
        .chain(breaks.last().copied())
        .filter_map(|at| {
            continuity_at(
                derivatives(at, low, false),
                derivatives(at, high, true),
                angle,
                width,
            )
        })
        .fold(
            SeamContinuity {
                geometric: 2,
                parametric: 2,
            },
            |lowest, found| SeamContinuity {
                geometric: lowest.geometric.min(found.geometric),
                parametric: lowest.parametric.min(found.parametric),
            },
        )
}

/// The continuity of two iso curves that meet, from their first and second derivatives `a` and
/// `b`; `None` where both first derivatives are zero.
fn continuity_at(
    [a1, a2]: [Vector3; 2],
    [b1, b2]: [Vector3; 2],
    angle: f64,
    width: f64,
) -> Option<SeamContinuity> {
    let longest = a1.length().max(b1.length());
    let zero = |v: Vector3| v.length() <= ROUNDING * longest;
    if longest == 0. || zero(a1) && zero(b1) {
        return None;
    }
    let none = SeamContinuity {
        geometric: 0,
        parametric: 0,
    };
    if zero(a1) || zero(b1) || a1.angle(b1) > angle {
        return Some(none);
    }
    let agree = |x: Vector3, y: Vector3, floor: f64| {
        (x - y).length() <= angle * x.length().max(y.length()) + floor
    };
    let c1 = agree(a1, b1, 0.);
    let curvature = |d1: Vector3, d2: Vector3| (d2 - d1 * (d1.dot(d2) / d1.dot(d1))) / d1.dot(d1);
    let curvature_rounding = ROUNDING * (a2.length() / a1.dot(a1) + b2.length() / b1.dot(b1));
    let g2 = agree(curvature(a1, a2), curvature(b1, b2), curvature_rounding);
    let c2 = c1 && g2 && agree(a2, b2, ROUNDING * longest / width.max(f64::MIN_POSITIVE));
    Some(SeamContinuity {
        geometric: 1 + u8::from(g2),
        parametric: u8::from(c1) + u8::from(c2),
    })
}
