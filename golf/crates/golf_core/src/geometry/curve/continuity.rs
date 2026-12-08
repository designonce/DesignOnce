/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! How smoothly a curve runs on through a parameter, or one curve on into another.

use golf_spaces::Coords;
use golf_spaces::real;

use super::Curve;
use crate::geometry::Umm;

/// How smoothly one curve runs on into another, from least to most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Continuity {
    /// The ends are further apart than the distance tolerance.
    Broken,
    /// The ends meet.
    G0,
    /// The ends meet and the unit tangents agree.
    G1,
    /// The ends meet and the unit tangents and the curvature vectors agree.
    G2,
}

/// The tolerances to which [`Continuity`] compares two ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContinuityTolerance {
    /// The most the points may be apart.
    pub distance: f64,
    /// The largest angle between the tangents, in radians.
    pub angle: f64,
    /// The most the curvature vectors may differ by.
    pub curvature: f64,
}

impl Continuity {
    /// How smoothly a curve whose point and first two derivatives are `before` runs on into one
    /// whose are `after`. A tangent of zero length, or one that is not finite, has no direction,
    /// so the ends are at most `G0`.
    pub fn between<V: Coords>(
        before: [V; 3],
        after: [V; 3],
        tolerance: &ContinuityTolerance,
    ) -> Self {
        let [p, dp, ddp] = before;
        let [q, dq, ddq] = after;
        // A distance that is not a number is past any tolerance.
        let apart = (p - q).length();
        if apart.is_nan() || apart > tolerance.distance {
            return Continuity::Broken;
        }
        let (Some(s), Some(t)) = (unit(dp), unit(dq)) else {
            return Continuity::G0;
        };
        // The angle from the chord and the sum, which keeps its accuracy near zero and a half turn.
        let angle = 2. * real::atan2((s - t).length(), (s + t).length());
        if angle.is_nan() || angle > tolerance.angle {
            return Continuity::G0;
        }
        match (curvature(dp, ddp) - curvature(dq, ddq)).length() <= tolerance.curvature {
            true => Continuity::G2,
            false => Continuity::G1,
        }
    }
}

fn unit<V: Coords>(v: V) -> Option<V> {
    let length = v.length();
    (length > 0. && length.is_finite()).then(|| v / length)
}

/// The curvature vector of a curve with first derivative `d1`, which is not zero, and second
/// derivative `d2`: the part of `d2` across `d1`, over the square of `d1`'s length.
fn curvature<V: Coords>(d1: V, d2: V) -> V {
    let square = d1.length_squared();
    (d2 - d1 * (d2.dot(d1) / square)) / square
}

impl<V: Coords> Curve<V> {
    /// How smoothly the curve runs on through `u`, from its derivatives before `u` into those after
    /// it; for lines, conics, sinusoids, spirals and NURBS, and `None` for other kinds. A curve
    /// whose derivatives do not jump at `u` is `G2` there unless its tangent is zero.
    pub fn continuity(&self, u: Umm, tolerance: &ContinuityTolerance) -> Option<Continuity> {
        let after = self.derivatives::<3>(u)?;
        let before = match self {
            Curve::Nurbs(n) => {
                let nurbs = n.nurbs();
                let (min, _) = nurbs.domain();
                match min < u.0 && nurbs.knots().knots().contains(&u.0) {
                    // The span before the knot, which ends at it.
                    true => nurbs.segment(min, u.0).ok()?.derivatives::<3>(u.0),
                    false => after,
                }
            }
            _ => after,
        };
        Some(Continuity::between(before, after, tolerance))
    }

    /// [`Self::continuity`] at each of [`Self::derivative_breaks`].
    pub fn continuities(&self, tolerance: &ContinuityTolerance) -> Option<Vec<(Umm, Continuity)>> {
        self.derivative_breaks()
            .into_iter()
            .map(|(u, _)| Some((u, self.continuity(u, tolerance)?)))
            .collect()
    }
}
