/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Moving a curve's ends and turning its end tangents.

use golf_spaces::Coords;

use crate::nurbs::CurveEnd;
use crate::nurbs::Homogeneous;
use crate::nurbs::NurbsCurve;
use crate::nurbs::NurbsError;

/// The fewest control points an edit of both ends needs: two at each end.
const EDITED_POINTS: usize = 4;

/// What [`NurbsCurve::with_ends`] does at one end of a curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndEdit<V> {
    /// Where the end goes; `None` leaves it where it is.
    pub point: Option<V>,
    /// What happens to the derivative at the end.
    pub tangent: EndTangent<V>,
}

/// What [`NurbsCurve::with_ends`] does to the derivative at one end of a curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndTangent<V> {
    /// The derivative is unchanged.
    Kept,
    /// The derivative keeps its length and points along the direction.
    Along(V),
    /// The derivative changes as moving only the end control point changes it.
    Free,
}

impl<V> EndEdit<V> {
    /// Nothing changes at the end.
    pub const KEPT: Self = Self {
        point: None,
        tangent: EndTangent::Kept,
    };
}

impl<V: Coords> NurbsCurve<V> {
    /// The curve with its ends moved and its end derivatives set as `start` and `end` ask. Only
    /// the two control points at each end change, after knots are inserted, which keeps the
    /// shape, until there are at least four control points.
    ///
    /// An end that is not clamped, a derivative of zero to turn along a direction, and a
    /// direction that is zero or not finite are errors.
    pub fn with_ends(&self, start: EndEdit<V>, end: EndEdit<V>) -> Result<Self, NurbsError> {
        for (at, high) in [(CurveEnd::Start, false), (CurveEnd::End, true)] {
            if !self.knots().clamped_at(high) {
                return Err(NurbsError::NotClamped { end: at });
            }
        }
        let mut curve = self.clone();
        while curve.homogeneous().len() < EDITED_POINTS {
            let knots = curve.knots().knots();
            let (lo, hi) = knots
                .windows(2)
                .map(|w| (w[0], w[1]))
                .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
                .ok_or(NurbsError::EmptyDomain)?;
            curve = curve.insert_knot(0.5 * (lo + hi), 1)?;
        }
        let mut points = curve.homogeneous().to_vec();
        let last = points.len() - 1;
        // The derivative at the start runs from the end control point to the next, and at the
        // end from the one before to the end control point.
        for (edit, at, end_index, next_index, inward) in [
            (start, CurveEnd::Start, 0, 1, 1.),
            (end, CurveEnd::End, last, last - 1, -1.),
        ] {
            let (from, next) = (points[end_index].point(), points[next_index].point());
            let to = edit.point.unwrap_or(from);
            let moved_next = match edit.tangent {
                EndTangent::Kept => next + (to - from),
                EndTangent::Free => next,
                EndTangent::Along(direction) => {
                    let length = direction.length();
                    if !(length.is_finite() && length > 0.) {
                        return Err(NurbsError::EndDirection { end: at });
                    }
                    let reach = (next - from).length();
                    if reach == 0. {
                        return Err(NurbsError::ZeroEndDerivative { end: at });
                    }
                    to + direction * (inward * reach / length)
                }
            };
            points[end_index] = Homogeneous::new(to, points[end_index].weight);
            points[next_index] = Homogeneous::new(moved_next, points[next_index].weight);
        }
        Self::from_homogeneous(curve.knots().clone(), points)
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Vector2;

    use super::*;
    use crate::nurbs::KnotVector;

    #[test]
    fn a_line_gains_control_points_to_edit_both_ends() {
        let line = NurbsCurve::new(
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid"),
            vec![Point2::new(0., 0.), Point2::new(3., 0.)],
            None,
        )
        .expect("valid");
        let edited = line
            .with_ends(
                EndEdit {
                    point: Some(Point2::new(0., 1.)),
                    tangent: EndTangent::Kept,
                },
                EndEdit::KEPT,
            )
            .expect("a line clamped at both ends");
        assert_eq!(edited.homogeneous().len(), EDITED_POINTS);
        assert_eq!(edited.point(0.), Point2::new(0., 1.));
        assert_eq!(edited.point(1.), Point2::new(3., 0.));
        assert_eq!(edited.derivatives::<2>(0.)[1], Vector2::new(3., 0.));
    }
}
