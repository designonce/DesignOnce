/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The knot spans of a NURBS curve that are too short to matter, and the curve without them.

use golf_spaces::Coords;

use super::NurbsCurve;
use crate::geometry::GeometryError;
use crate::geometry::Umm;
use crate::nurbs::Homogeneous;
use crate::nurbs::KnotVector;
use crate::nurbs::NurbsError;

/// The share of a tolerance to which a span's length is found.
const LENGTH_SHARE: f64 = 1e-3;

impl<V: Coords> NurbsCurve<V> {
    /// Runs of consecutive knot spans whose lengths add up to at most `tolerance`, in order. A run
    /// takes each span after it while the sum stays within `tolerance`, and a span that would take
    /// it past starts the next run. Lengths are found to a thousandth of `tolerance`.
    pub fn degenerate_spans(&self, tolerance: f64) -> Result<Vec<(Umm, Umm)>, GeometryError> {
        let nurbs = self.nurbs();
        let knots = nurbs.knots().knots();
        let mut runs: Vec<(Umm, Umm)> = Vec::new();
        // The length of the run that the last span ended, or `None` where it ended none.
        let mut run: Option<f64> = None;
        for i in nurbs.knots().spans() {
            let (a, b) = (knots[i], knots[i + 1]);
            let short = (nurbs.point(a) - nurbs.point(b)).length() <= tolerance;
            let length = match short {
                true => {
                    nurbs
                        .segment(a, b)?
                        .arc_length(LENGTH_SHARE * tolerance)
                        .value
                }
                false => f64::INFINITY,
            };
            run = match (length <= tolerance, run) {
                (false, _) => None,
                (true, Some(sum)) if sum + length <= tolerance => {
                    if let Some(last) = runs.last_mut() {
                        last.1 = Umm(b);
                    }
                    Some(sum + length)
                }
                (true, _) => {
                    runs.push((Umm(a), Umm(b)));
                    Some(length)
                }
            };
        }
        Ok(runs)
    }

    /// The curve without its [`Self::degenerate_spans`], with how many runs were removed; `None`
    /// where they are the whole curve. The parts between the runs keep their parameters, moved
    /// back by the widths of the runs before them, and each two that a run parted are joined at
    /// the middle of their ends, with the knot there of multiplicity the degree.
    pub fn without_degenerate_spans(
        &self,
        tolerance: f64,
    ) -> Result<Option<(Self, usize)>, GeometryError> {
        let runs = self.degenerate_spans(tolerance)?;
        let nurbs = self.nurbs();
        let (min, max) = nurbs.domain();
        let cuts = std::iter::once(min)
            .chain(runs.iter().flat_map(|&(a, b)| [a.0, b.0]))
            .chain(std::iter::once(max))
            .collect::<Vec<_>>();
        let parts = cuts
            .chunks(2)
            .filter(|kept| kept[0] < kept[1])
            .map(|kept| nurbs.segment(kept[0], kept[1]))
            .collect::<Result<Vec<_>, _>>()?;
        let mut parts = parts.into_iter();
        let Some(first) = parts.next() else {
            return Ok(None);
        };
        let whole = parts.try_fold(first, |a, b| joined(&a, &b))?;
        Ok(Some((Self::new(whole)?, runs.len())))
    }
}

/// `a` followed by `b`, both clamped and of one degree, with `b`'s parameters moved on to start
/// where `a`'s end, and the point where they meet at the middle of `a`'s end and `b`'s start.
fn joined<V: Coords>(
    a: &crate::nurbs::NurbsCurve<V>,
    b: &crate::nurbs::NurbsCurve<V>,
) -> Result<crate::nurbs::NurbsCurve<V>, NurbsError> {
    let p = a.degree();
    let (ka, kb) = (a.knots().knots(), b.knots().knots());
    let shift = ka[ka.len() - 1] - kb[0];
    let knots = ka[..ka.len() - 1]
        .iter()
        .copied()
        .chain(kb[p + 1..].iter().map(|k| k + shift))
        .collect();
    let (ha, hb) = (a.homogeneous(), b.homogeneous());
    let (last, first) = (ha[ha.len() - 1], hb[0]);
    // A rational curve is the same with all its weights scaled, so `b`'s are scaled to meet `a`'s.
    let scale = last.weight / first.weight;
    let middle = Homogeneous::new(last.point().midpoint(first.point()), last.weight);
    let points = ha[..ha.len() - 1]
        .iter()
        .copied()
        .chain(std::iter::once(middle))
        .chain(hb[1..].iter().map(|h| *h * scale))
        .collect();
    crate::nurbs::NurbsCurve::from_homogeneous(KnotVector::new(knots, p, false)?, points)
}
