/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::Depth;
use crate::geometry::FrameBounds;
use crate::geometry::FrameDerivatives;
use crate::geometry::GeometryError;
use crate::geometry::Pcurve;
use crate::geometry::SweepFrame;
use crate::geometry::Umm;
use crate::geometry::frame::sweep::BINOMIAL;
use crate::geometry::frame::sweep::THIRD_ORDERS;
use crate::geometry::surface::offset_bounds::curve_bounds;

/// A frame whose axes are another frame's and whose origin is that frame's moved by an offset
/// along its x and y.
#[derive(Clone, Debug)]
pub(in crate::geometry) struct ShiftedFrame {
    base: SweepFrame,
    /// At the base path's parameters; its x and y are along the base's x and y.
    offset: Pcurve,
    /// Bounds over each interval between the base's breaks and the offset's, in order.
    intervals: Vec<([Umm; 2], FrameBounds)>,
}

impl ShiftedFrame {
    pub fn new(base: SweepFrame, offset: Pcurve) -> Result<Self, GeometryError> {
        if base.shift().is_some() {
            return Err(GeometryError::UndefinedFrame);
        }
        if offset.origin() != 0. {
            return Err(GeometryError::Start(offset.origin()));
        }
        let span = base.path().geometry.span();
        if !rounding::params_equal(offset.span(), span, span) {
            return Err(GeometryError::ParameterRange {
                from: 0.,
                to: offset.span(),
                span,
            });
        }
        let offset_breaks = offset.curve().derivative_breaks();
        if offset_breaks.iter().any(|&(_, continuity)| continuity < 2) {
            return Err(GeometryError::FrameSamples);
        }
        let mut breaks = std::iter::once(0.)
            .chain(base.derivative_breaks().into_iter().map(|u| u.0))
            .chain(
                offset_breaks
                    .into_iter()
                    .map(|(u, _)| u.0)
                    .filter(|&u| 0. < u && u < span),
            )
            .chain(std::iter::once(span))
            .collect::<Vec<_>>();
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        let intervals = breaks
            .windows(2)
            .map(|pair| {
                let (from, to) = (pair[0], pair[1]);
                let invalid = GeometryError::FrameInterval { from, to };
                let frame = base
                    .bounds(Umm(from), Umm(to))
                    .ok_or_else(|| invalid.clone())?;
                let curve = curve_bounds(offset.curve(), (from, to.min(offset.span())))
                    .ok_or_else(|| invalid.clone())?;
                let half = (to - from) / 2.;
                let [middle] = offset
                    .derivatives::<1>(Umm(from + half))
                    .ok_or_else(|| invalid.clone())?;
                let reach = middle.length() + curve.derivatives[1] * half;
                let offset = [
                    reach,
                    curve.derivatives[1],
                    curve.derivatives[2],
                    curve.derivatives[3],
                ];
                // `|a X⁽ᵐ⁾ + b Y⁽ᵐ⁾| <= |(a, b)| |(|X⁽ᵐ⁾|, |Y⁽ᵐ⁾|)|`, and X and Y are square unit
                // vectors.
                let across = |m: usize| match m {
                    0 => 1.,
                    _ => real::hypot(frame.axes[0][m - 1], frame.axes[1][m - 1]),
                };
                let origin = std::array::from_fn(|k| {
                    let order = k + 1;
                    frame.origin[k]
                        + (0..=order)
                            .map(|j| BINOMIAL[order][j] * offset[j] * across(order - j))
                            .sum::<f64>()
                });
                // Along the tangent `Z`, the offset's own change is square to it, and
                // `Z · (a X' + b Y') = -Z' · (a X + b Y)`.
                let bounds = FrameBounds {
                    minimum_speed: frame.minimum_speed - reach * frame.axes[2][0],
                    origin,
                    axes: frame.axes,
                };
                match bounds.origin.iter().all(|b| b.is_finite())
                    && bounds.minimum_speed.is_finite()
                {
                    true => Ok(([Umm(from), Umm(to)], bounds)),
                    false => Err(invalid),
                }
            })
            .collect::<Result<Vec<_>, GeometryError>>()?;
        let frame = Self {
            base,
            offset,
            intervals,
        };
        match frame.depth() {
            depth if depth > crate::geometry::MAX_DEPTH => Err(GeometryError::Depth(depth)),
            _ => Ok(frame),
        }
    }

    pub fn base(&self) -> &SweepFrame {
        &self.base
    }

    pub fn offset(&self) -> &Pcurve {
        &self.offset
    }

    pub fn derivative_breaks(&self) -> Vec<Umm> {
        self.intervals
            .iter()
            .skip(1)
            .map(|(range, _)| range[0])
            .collect()
    }

    /// Proven bounds over the closed interval from `from` to `to`, inside the path.
    pub fn bounds(&self, from: Umm, to: Umm) -> Option<FrameBounds> {
        let first = self
            .intervals
            .partition_point(|(range, _)| range[1].0 < from.0);
        self.intervals[first..]
            .iter()
            .take_while(|(range, _)| range[0].0 <= to.0)
            .map(|(_, bounds)| *bounds)
            .reduce(FrameBounds::union)
    }

    pub fn derivatives<const COUNT: usize>(&self, u: Umm) -> Option<FrameDerivatives<COUNT>> {
        if COUNT > THIRD_ORDERS {
            return None;
        }
        let base = self.base.derivatives_to_third::<COUNT>(u)?;
        let offset = self
            .offset
            .derivatives::<THIRD_ORDERS>(Umm(u.0.min(self.offset.span())))?;
        let [x, y, _] = &base.axes;
        let origin = std::array::from_fn(|k| {
            base.origin[k]
                + (0..=k)
                    .map(|j| (x[k - j] * offset[j].x + y[k - j] * offset[j].y) * BINOMIAL[k][j])
                    .sum::<Vector3>()
        });
        Some(FrameDerivatives {
            origin,
            axes: base.axes,
        })
    }
}

impl Depth for ShiftedFrame {
    fn depth(&self) -> u8 {
        self.base
            .depth()
            .max(self.offset.curve().depth().saturating_add(1))
            .saturating_add(1)
    }
}
