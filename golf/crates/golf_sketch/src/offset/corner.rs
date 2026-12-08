/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The curves that close the gap between two moved curves where the curves they were moved from
//! meet at a corner.

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_spaces::Point2;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::real;

use crate::SketchError;
use crate::smooth;

/// How an offset fills the corners its curves move apart at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Corners {
    /// An arc of the distance about the corner.
    #[default]
    Round,
    /// Two lines on along the moved curves' ends, to where they meet.
    Extend,
}

/// How near to a half turn, in radians, a corner that [`Corners::Extend`] fills with an arc
/// instead of lines turns. A design value, not rounding: the lines of a sharper corner meet more
/// than a million times the distance away.
const TURNS_BACK: f64 = 1e-6;

/// Where a wire runs along one curve and on along the next at an angle.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Corner {
    pub at: Point2,
    /// The unit heading of the wire into the corner.
    pub before: Vector2,
    /// The unit heading of the wire out of the corner.
    pub after: Vector2,
    /// The angle the wire turns by, anticlockwise positive, in `(-π, π]`.
    pub turn: f64,
}

/// The curves filling a corner.
pub(crate) enum Fill {
    /// An arc about the corner.
    Arc(Pcurve),
    /// The lines of [`Corners::Extend`], and the four-sided area they close with the corner: the
    /// corner, the end of the first moved curve, where the lines meet and the start of the second.
    Lines(Vec<Pcurve>, [Point2; 4]),
}

impl Corner {
    /// The corner between headings `before` and `after` at `at`; `None` where the wire runs on
    /// smoothly.
    pub(crate) fn new(at: Point2, before: Vector2, after: Vector2) -> Option<Self> {
        (!smooth(before, after)).then(|| Self {
            at,
            before,
            after,
            turn: real::atan2(before.perp_dot(after), before.dot(after)),
        })
    }

    /// Where the curves moved `distance` to the right of the way the wire runs end and start at
    /// the corner.
    pub(crate) fn ends(&self, distance: f64) -> [Point2; 2] {
        [self.before, self.after].map(|t| self.at + -t.perp() * distance)
    }

    /// Whether the curves moved `distance` to the right move apart here, leaving a gap to fill.
    pub(crate) fn opens(&self, distance: f64) -> bool {
        self.turn * distance > 0.
    }

    /// The curves filling the gap between the curves moved `distance`: lines for
    /// [`Corners::Extend`] where the curves move apart by less than [`TURNS_BACK`] short of a half
    /// turn, and an arc about the corner otherwise. `None` where the moved ends are within
    /// `tolerance` of each other.
    pub(crate) fn fill(
        &self,
        distance: f64,
        corners: Corners,
        tolerance: f64,
    ) -> Result<Option<Fill>, SketchError> {
        if distance.abs() * self.turn.abs() <= tolerance {
            return Ok(None);
        }
        let [start, end] = self.ends(distance);
        if corners == Corners::Extend
            && self.opens(distance)
            && self.turn.abs() < core::f64::consts::PI - TURNS_BACK
        {
            // Both lines are as long: the area they close is symmetric about the line from the
            // corner to where they meet.
            let reach = distance.abs() * real::tan(self.turn.abs() / 2.);
            let meet = start + self.before * reach;
            let lines = match reach > tolerance {
                true => vec![line(start, meet)?, line(meet, end)?],
                false => vec![line(start, end)?],
            };
            return Ok(Some(Fill::Lines(lines, [self.at, start, meet, end])));
        }
        let towards = (start - self.at).perp() * self.turn.signum();
        let (circle, isometry) =
            Circle::from_centre(&self.at, &start, &towards, distance.abs() * self.turn.abs())?;
        Ok(Some(Fill::Arc(Pcurve::new(
            Curve::Circle(circle),
            Rigid::new(isometry).map_err(GeometryError::from)?,
        ))))
    }
}

/// Whether `point` is inside the convex polygon `corners` by more than `tolerance`.
pub(crate) fn inside_convex(corners: &[Point2], point: Point2, tolerance: f64) -> bool {
    let n = corners.len();
    let edges = (0..n).map(|i| (corners[i], corners[(i + 1) % n]));
    let turns = edges
        .clone()
        .map(|(a, b)| (b - a).perp_dot(point - a) / (b - a).length())
        .collect::<Vec<_>>();
    let area = edges.map(|(a, b)| a.perp_dot(b)).sum::<f64>();
    let side = area.signum();
    area != 0. && turns.iter().all(|t| t * side > tolerance)
}

pub(crate) fn line(a: Point2, b: Point2) -> Result<Pcurve, SketchError> {
    let (line, isometry) = Line::between(&a, &b)?;
    Ok(Pcurve::new(
        Curve::Line(line),
        Rigid::new(isometry).map_err(GeometryError::from)?,
    ))
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Umm;
    use golf_spaces::rounding;

    use super::*;

    const TOLERANCE: f64 = 1e-9;

    /// The corner at the origin where a wire heading along +x turns anticlockwise by `turn`.
    fn turning(turn: f64) -> Corner {
        let after = Vector2::new(real::cos(turn), real::sin(turn));
        Corner::new(Point2::ZERO, Vector2::X, after).expect("the wire turns")
    }

    fn ends_of(c: &Pcurve) -> [Point2; 2] {
        [0., c.span()].map(|u| c.point(Umm(u)).0)
    }

    fn near(a: Point2, b: Point2) {
        assert!(
            (a - b).length() <= rounding::of(1.),
            "{a:?} is not at {b:?}"
        );
    }

    #[test]
    fn an_extended_corner_within_turns_back_of_a_half_turn_gets_the_arc() {
        let d = 1.;
        let corner = turning(core::f64::consts::PI - TURNS_BACK / 2.);
        let Ok(Some(Fill::Arc(arc))) = corner.fill(d, Corners::Extend, TOLERANCE) else {
            panic!("the corner is filled with an arc");
        };
        // The arc of radius `d` about the corner from one moved end to the other.
        let [start, end] = corner.ends(d);
        let [a, b] = ends_of(&arc);
        near(a, start);
        near(b, end);
        assert!((arc.span() - d * corner.turn).abs() <= rounding::of(4.));
        let middle = arc.point(Umm(arc.span() / 2.)).0;
        assert!(((middle - corner.at).length() - d).abs() <= rounding::of(1.));
        // A corner further from a half turn gets the lines.
        let corner = turning(core::f64::consts::PI - 2. * TURNS_BACK);
        assert!(matches!(
            corner.fill(d, Corners::Extend, TOLERANCE),
            Ok(Some(Fill::Lines(lines, _))) if lines.len() == 2
        ));
    }

    #[test]
    fn an_extended_corner_whose_lines_are_no_longer_than_the_tolerance_gets_one_line() {
        // Turned by 1.5e-9, the moved ends are 1.5e-9 apart and each line would be 7.5e-10 long.
        let d = 1.;
        let corner = turning(1.5 * TOLERANCE);
        let Ok(Some(Fill::Lines(lines, _))) = corner.fill(d, Corners::Extend, TOLERANCE) else {
            panic!("the corner is filled with lines");
        };
        let [start, end] = corner.ends(d);
        let [line] = lines.as_slice() else {
            panic!("one line joins the moved ends, not {}", lines.len());
        };
        let [a, b] = ends_of(line);
        near(a, start);
        near(b, end);
        // Turned by 3e-9, each line is 1.5e-9 long: two lines.
        let corner = turning(3. * TOLERANCE);
        assert!(matches!(
            corner.fill(d, Corners::Extend, TOLERANCE),
            Ok(Some(Fill::Lines(lines, _))) if lines.len() == 2
        ));
    }
}
