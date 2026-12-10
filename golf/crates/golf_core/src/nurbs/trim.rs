/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Cutting curves into pieces, and other changes that keep or reparameterise their shape.

use golf_spaces::Coords;

use crate::error::GeometryError;
use crate::nurbs::Homogeneous;
use crate::nurbs::KnotVector;
use crate::nurbs::Spline;
use crate::nurbs::insert;

/// One end of a curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveEnd {
    /// The end at the start of the domain.
    Start,
    /// The end at the end of the domain.
    End,
}

/// Where two curves joined by [`Spline::joined`] meet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Meeting {
    /// At the first curve's end, which is where the second starts.
    End,
    /// At the middle of the first curve's end and the second's start, with the first curve's end
    /// weight.
    Middle,
}

impl<V: Coords> Spline<V> {
    /// The curve carried on `before` past the start of its domain and `after` past its end, each
    /// zero or more, along the polynomials of its end spans: over its domain it is unchanged. Carried
    /// on by nothing, it is the same curve, its knots and period kept. An error where a weight
    /// carried on is not positive.
    pub fn extended(&self, before: f64, after: f64) -> Result<Self, GeometryError> {
        if before <= 0. && after <= 0. {
            return Ok(self.clone());
        }
        let mut curve = self.clamped()?;
        if after > 0. {
            curve = curve.extended_at_end(after)?;
        }
        if before > 0. {
            // Reversed twice, the curve's parameters are `before` more than before.
            let carried = curve.reversed().extended_at_end(before)?.reversed();
            let (min, max) = carried.domain();
            curve = carried.reparameterized(min - before, max - before)?;
        }
        Ok(curve)
    }

    /// The curve carried on `before` past the start of its domain and `after` past its end, each
    /// zero or more, along the polynomials of its end spans, each part carried on in `pieces`
    /// spans of equal length, at least one. Over its domain it is unchanged, with the same knots
    /// inside it. Unlike [`Self::extended`], it has a knot between each two of those spans, and
    /// short spans can have positive weights where one long span has not: an error where a
    /// weight is still not positive.
    pub fn extended_in_pieces(
        &self,
        before: f64,
        after: f64,
        pieces: usize,
    ) -> Result<Self, GeometryError> {
        if before <= 0. && after <= 0. {
            return Ok(self.clone());
        }
        let pieces = pieces.max(1);
        let mut curve = self.clamped()?;
        if after > 0. {
            curve = curve.extended_at_end_in_pieces(after, pieces)?;
        }
        if before > 0. {
            curve = curve.extended_at_start_in_pieces(before, pieces)?;
        }
        Ok(curve)
    }

    /// The clamped curve carried on `by` before the start of its domain in `pieces` spans, as
    /// [`Self::extended_at_end_in_pieces`] carries on its end.
    fn extended_at_start_in_pieces(&self, by: f64, pieces: usize) -> Result<Self, GeometryError> {
        let p = self.degree();
        let (start, _) = self.domain();
        let knots = self.knots().knots();
        let Some(end) = knots.iter().copied().find(|&k| k > start) else {
            return Ok(self.clone());
        };
        if p == 0 {
            return Ok(self.clone());
        }
        let times = p.saturating_sub(knots.iter().filter(|&&k| k == end).count());
        let bezier = match times {
            0 => self.clone(),
            _ => self.insert_knot(end, times)?,
        };
        let span = bezier.homogeneous()[..=p].to_vec();
        let first = knots.iter().position(|&k| k == end).unwrap_or(knots.len());
        let at = |k: usize| start - by + by * k as f64 / pieces as f64;
        let new_knots = std::iter::repeat_n(start - by, p + 1)
            .chain((1..pieces).map(at))
            .chain(std::iter::repeat_n(start, p - 1))
            .chain(knots[first..].iter().copied())
            .collect::<Vec<_>>();
        let count = new_knots.len() - p - 1;
        let kept = self.homogeneous().len() - 1;
        let local = |x: f64| (x - start) / (end - start);
        let points = (0..count - kept)
            .map(|i| blossom(&span, new_knots[i + 1..=i + p].iter().map(|&x| local(x))))
            .chain(self.homogeneous()[1..].iter().copied())
            .collect();
        Self::from_homogeneous(KnotVector::new(new_knots, p, false)?, points)
    }

    /// The clamped curve carried on `by` past the end of its domain in `pieces` spans. Its end
    /// stays a knot `p - 1` times, so the spans before the last keep their points; each point from
    /// the last span's on is the blossom of the last span's polynomial at its knots.
    fn extended_at_end_in_pieces(&self, by: f64, pieces: usize) -> Result<Self, GeometryError> {
        let p = self.degree();
        let (_, end) = self.domain();
        let knots = self.knots().knots();
        let Some(start) = knots.iter().rev().copied().find(|&k| k < end) else {
            return Ok(self.clone());
        };
        if p == 0 {
            return Ok(self.clone());
        }
        // The last span's Bezier points, from a copy with its start a knot `p` times.
        let times = p.saturating_sub(knots.iter().filter(|&&k| k == start).count());
        let bezier = match times {
            0 => self.clone(),
            _ => self.insert_knot(start, times)?,
        };
        let span = bezier.homogeneous()[bezier.homogeneous().len() - p - 1..].to_vec();
        // The knots up to the last span's start, its end `p - 1` times, the knots between the
        // pieces, and the new end `p + 1` times.
        let last = knots.iter().rposition(|&k| k == start).unwrap_or(0);
        let at = |k: usize| end + by * k as f64 / pieces as f64;
        let new_knots = knots[..=last]
            .iter()
            .copied()
            .chain(std::iter::repeat_n(end, p - 1))
            .chain((1..pieces).map(at))
            .chain(std::iter::repeat_n(end + by, p + 1))
            .collect::<Vec<_>>();
        let count = new_knots.len() - p - 1;
        let kept = last;
        let local = |x: f64| (x - start) / (end - start);
        let points = self.homogeneous()[..kept]
            .iter()
            .copied()
            .chain(
                (kept..count)
                    .map(|i| blossom(&span, new_knots[i + 1..=i + p].iter().map(|&x| local(x)))),
            )
            .collect();
        Self::from_homogeneous(KnotVector::new(new_knots, p, false)?, points)
    }

    /// The clamped curve carried on `by` past the end of its domain.
    fn extended_at_end(&self, by: f64) -> Result<Self, GeometryError> {
        let p = self.degree();
        let (_, end) = self.domain();
        let knots = self.knots().knots();
        let Some(start) = knots.iter().rev().copied().find(|&k| k < end) else {
            return Ok(self.clone());
        };
        if p == 0 {
            return Ok(self.clone());
        }
        // With its start a knot `p` times, the last span's `p + 1` points are its Bezier points.
        let times = p.saturating_sub(knots.iter().filter(|&&k| k == start).count());
        let curve = match times {
            0 => self.clone(),
            _ => self.insert_knot(start, times)?,
        };
        let points = curve.homogeneous();
        let n = points.len();
        // De Casteljau's construction past the span's end gives the points of the same
        // polynomial over the longer span.
        let s = (end + by - start) / (end - start);
        let mut level = points[n - p - 1..].to_vec();
        let mut longer = vec![level[0]];
        for _ in 0..p {
            level = level
                .windows(2)
                .map(|w| w[0] * (1. - s) + w[1] * s)
                .collect();
            longer.push(level[0]);
        }
        let mut points = points.to_vec();
        points[n - p - 1..].copy_from_slice(&longer);
        let mut knots = curve.knots().knots().to_vec();
        let count = knots.len();
        knots[count - p - 1..].fill(end + by);
        Self::from_homogeneous(KnotVector::new(knots, p, false)?, points)
    }

    /// The same curve with `t`, which must be inside the domain, inserted into its knots `times`
    /// more times.
    pub fn insert_knot(&self, t: f64, times: usize) -> Result<Self, GeometryError> {
        let (min, max) = self.domain();
        if !(min < t && t < max) {
            return Err(GeometryError::ParameterOutsideDomain { t });
        }
        let p = self.degree();
        let knots = self.knots().knots();
        let s = insert::span_and_multiplicity(knots, t).map_or(0, |(_, s)| s);
        if s + times > p {
            return Err(GeometryError::KnotMultiplicity {
                t,
                multiplicity: s + times,
                degree: p,
            });
        }
        let (knots, points) = insert::insert(knots, p, self.homogeneous(), 1, t, times);
        Ok(Self::from_valid(
            KnotVector::in_order(knots, p, self.knots().is_closed())?,
            points,
        ))
    }

    /// The parts of the curve before and after `t`, which must be inside the domain.
    pub fn split(&self, t: f64) -> Result<(Self, Self), GeometryError> {
        let (min, max) = self.domain();
        if !(min < t && t < max) {
            return Err(GeometryError::ParameterOutsideDomain { t });
        }
        Ok((self.clamped_segment(min, t)?, self.clamped_segment(t, max)?))
    }

    /// The part of the curve from `from` to `to`, over the same parameters, as an open curve with
    /// clamped ends.
    ///
    /// On a closed curve `to` may come before `from`. The segment then runs past the end of the
    /// domain and on from its start, so its domain ends at `to` plus the width of the curve's
    /// domain. `from == to` gives the whole loop starting at `from`, which stays closed.
    pub fn segment(&self, from: f64, to: f64) -> Result<Self, GeometryError> {
        let (min, max) = self.domain();
        if let Some(t) = [from, to].into_iter().find(|t| !(min..=max).contains(t)) {
            return Err(GeometryError::ParameterOutsideDomain { t });
        }
        if from < to && !(self.knots().is_closed() && from == min && to == max) {
            return self.clamped_segment(from, to);
        }
        if !self.knots().is_closed() {
            return Err(GeometryError::EmptySegment { from, to });
        }

        let from = if from == max { min } else { from };
        let whole_loop = from == to || (from == min && to == max);
        if from == min {
            return match whole_loop {
                true => self.clamped_segment(min, max)?.joined(None, true),
                false => self.clamped_segment(min, to),
            };
        }
        let second = match to > min || whole_loop {
            true => Some(self.clamped_segment(min, if whole_loop { from } else { to })?),
            false => None,
        };
        self.clamped_segment(from, max)?
            .joined(second.map(|s| (s, Meeting::End)), whole_loop)
    }

    /// The curve over its domain with clamped ends, as an open curve.
    pub fn clamped(&self) -> Result<Self, GeometryError> {
        let (min, max) = self.domain();
        self.clamped_segment(min, max)
    }

    /// The same curve run the other way, over the same domain up to rounding.
    pub fn reversed(&self) -> Self {
        Self::from_valid(
            self.knots().reversed(),
            self.homogeneous().iter().rev().copied().collect(),
        )
    }

    /// The curve with the control point at `end` moved to `point`, keeping its weight. The curve
    /// must be clamped there, so that control point is where the curve ends.
    pub fn with_end_point(&self, end: CurveEnd, point: V) -> Result<Self, GeometryError> {
        let (high, at) = match end {
            CurveEnd::Start => (false, 0),
            CurveEnd::End => (true, self.homogeneous().len() - 1),
        };
        if !self.knots().clamped_at(high) {
            return Err(GeometryError::NotClamped { end });
        }
        let mut points = self.homogeneous().to_vec();
        points[at] = Homogeneous::new(point, points[at].weight);
        Self::from_homogeneous(self.knots().clone(), points)
    }

    /// The same curve with its knots mapped linearly so the domain runs from `min` to `max`.
    pub fn reparameterized(&self, min: f64, max: f64) -> Result<Self, GeometryError> {
        Ok(Self::from_valid(
            self.knots().reparameterized(min, max)?,
            self.homogeneous().to_vec(),
        ))
    }

    /// The part from `from` to `to`, with `from < to` both inside the domain.
    fn clamped_segment(&self, from: f64, to: f64) -> Result<Self, GeometryError> {
        let p = self.degree();
        let (knots, points) =
            insert::clamped(self.knots().knots(), p, self.homogeneous(), 1, (from, to));
        Ok(Self::from_valid(KnotVector::new(knots, p, false)?, points))
    }

    /// This clamped curve followed by `next`, clamped and of the same degree, its parameters
    /// shifted on to follow this curve's and its weights scaled to this curve's end weight; the
    /// [`Meeting`] says where the two meet. Without `next`, this curve with its knots made `closed`
    /// or open.
    pub(crate) fn joined(
        self,
        next: Option<(Self, Meeting)>,
        closed: bool,
    ) -> Result<Self, GeometryError> {
        let p = self.degree();
        let mut points = self.homogeneous().to_vec();
        let mut knots = self.knots().knots().to_vec();
        let mut middle = false;
        if let Some((next, meeting)) = next {
            let at = points.len() - 1;
            let last = points[at];
            let next_points = next.homogeneous();
            // Scaling every homogeneous point of a curve by one factor leaves its shape alone, and
            // this one makes the shared end point carry the same weight in both.
            let scale = last.weight / next_points[0].weight;
            if meeting == Meeting::Middle {
                points[at] =
                    Homogeneous::new(last.point().midpoint(next_points[0].point()), last.weight);
                middle = true;
            }
            points.extend(next_points[1..].iter().map(|h| *h * scale));
            let shift = self.domain().1 - next.domain().0;
            knots.pop();
            knots.extend(
                next.knots().knots()[p + 1..]
                    .iter()
                    .map(|knot| knot + shift),
            );
        }
        let knots = KnotVector::new(knots, p, closed)?;
        match middle {
            true => Self::from_homogeneous(knots, points),
            false => Ok(Self::from_valid(knots, points)),
        }
    }
}

/// The blossom of the Bezier polynomial with points `points` over 0 to 1 at `ts`, one parameter
/// per degree, by de Casteljau's construction with a parameter of its own at each level.
fn blossom<V: Coords>(points: &[Homogeneous<V>], ts: impl Iterator<Item = f64>) -> Homogeneous<V> {
    let level = ts.fold(points.to_vec(), |level, t| {
        level
            .windows(2)
            .map(|w| w[0] * (1. - t) + w[1] * t)
            .collect()
    });
    level[0]
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Point3;
    use golf_spaces::Vector2;

    use super::*;

    /// A quadratic with an interior knot at 1, over 0..2.
    fn quadratic() -> Spline<Vector2> {
        Spline::new(
            KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("valid"),
            vec![
                Point2::new(0., 0.),
                Point2::new(1., 1.),
                Point2::new(2., 1.),
                Point2::new(3., 0.),
            ],
            None,
        )
        .expect("valid")
    }

    #[test]
    fn unclamped_knots_are_clamped_over_the_domain() {
        const EXPECTED_KNOTS: [f64; 7] = [2., 2., 2., 3., 4., 4., 4.];
        let unclamped = Spline::new(
            KnotVector::unclamped(vec![0., 1., 2., 3., 4., 5., 6.], 2).expect("in order"),
            vec![
                Point2::new(0., 0.),
                Point2::new(1., 1.),
                Point2::new(2., 1.),
                Point2::new(3., 0.),
            ],
            None,
        )
        .expect("one point for each control point");
        let clamped = unclamped.clamped().expect("the domain has width");
        assert_eq!(clamped.knots().knots(), EXPECTED_KNOTS);
        assert!(!clamped.knots().is_closed());
        assert_eq!(clamped.point(3.), unclamped.point(3.));
        assert_eq!(clamped.point(2.), Point2::new(0.5, 0.5));
        assert_eq!(clamped.point(4.), Point2::new(2.5, 0.5));
        // Open, so parameters before the domain are clamped to its start.
        assert_eq!(unclamped.point(1.), unclamped.point(2.));
    }

    /// A closed cubic: eight control points round a square, the first repeated as the last.
    fn closed_square() -> Spline {
        let corners = [
            (1., 0.),
            (1., 1.),
            (0., 1.),
            (-1., 1.),
            (-1., 0.),
            (-1., -1.),
            (0., -1.),
            (1., -1.),
            (1., 0.),
        ];
        let knots = [0., 0., 0., 0., 1., 2., 3., 4., 5., 6., 6., 6., 6.].map(|k| k / 6.);
        Spline::new(
            KnotVector::new(knots.to_vec(), 3, true).expect("valid"),
            corners.map(|(x, y)| Point3::new(x, y, 0.)).to_vec(),
            None,
        )
        .expect("valid")
    }

    /// How far a point of a piece cut from a curve, about a unit across, may be from the curve's
    /// by rounding.
    const CUT_ROUNDING: f64 = 1e-15;

    fn summary<V: Coords>(curve: &Spline<V>) -> (Vec<f64>, Vec<V>) {
        (
            curve.knots().knots().to_vec(),
            curve.control_points().collect(),
        )
    }

    #[test]
    fn rational_curves_joined_at_the_middle_keep_the_first_end_weight_and_scale_the_second() {
        let quadratic = |points: [(f64, f64); 3], weights: [f64; 3]| {
            Spline::new(
                KnotVector::bezier(2).expect("degree 2 is valid"),
                points.map(|(x, y)| Point2::new(x, y)).to_vec(),
                Some(weights.to_vec()),
            )
            .expect("one weight for each control point")
        };
        let first = quadratic([(0., 0.), (1., 1.), (2., 0.)], [1., 2., 4.]);
        let second = quadratic([(2.5, 0.), (3., 1.), (4., 0.)], [0.5, 1., 2.]);
        let joined = first
            .joined(Some((second, Meeting::Middle)), false)
            .expect("both clamped and of one degree");
        assert_eq!(joined.knots().knots(), [0., 0., 0., 1., 1., 2., 2., 2.]);
        // The second curve's weights are scaled by 4 / 0.5 to meet the first's end weight.
        assert_eq!(
            joined.homogeneous(),
            [
                Homogeneous::new(Point2::new(0., 0.), 1.),
                Homogeneous::new(Point2::new(1., 1.), 2.),
                Homogeneous::new(Point2::new(2.25, 0.), 4.),
                Homogeneous::new(Point2::new(3., 1.), 8.),
                Homogeneous::new(Point2::new(4., 0.), 16.),
            ]
        );
    }

    #[test]
    fn inserting_a_knot() {
        let curve = quadratic();
        assert_eq!(
            summary(
                &curve
                    .insert_knot(1., 1)
                    .expect("multiplicity 2 is the degree")
            ),
            (
                vec![0., 0., 0., 1., 1., 2., 2., 2.],
                vec![
                    Point2::new(0., 0.),
                    Point2::new(1., 1.),
                    Point2::new(1.5, 1.),
                    Point2::new(2., 1.),
                    Point2::new(3., 0.)
                ]
            )
        );
        assert_eq!(
            curve.insert_knot(1., 2),
            Err(GeometryError::KnotMultiplicity {
                t: 1.,
                multiplicity: 3,
                degree: 2
            })
        );
        assert_eq!(
            curve.insert_knot(2., 1),
            Err(GeometryError::ParameterOutsideDomain { t: 2. })
        );
    }

    #[test]
    fn splitting_at_a_knot() {
        let (left, right) = quadratic().split(1.).expect("1 is inside the domain");
        assert_eq!(
            summary(&left),
            (
                vec![0., 0., 0., 1., 1., 1.],
                vec![
                    Point2::new(0., 0.),
                    Point2::new(1., 1.),
                    Point2::new(1.5, 1.)
                ]
            )
        );
        assert_eq!(
            summary(&right),
            (
                vec![1., 1., 1., 2., 2., 2.],
                vec![
                    Point2::new(1.5, 1.),
                    Point2::new(2., 1.),
                    Point2::new(3., 0.)
                ]
            )
        );
    }

    #[test]
    fn a_segment_keeps_its_parameters() {
        let curve = quadratic();
        let segment = curve.segment(0.5, 1.5).expect("inside the domain");
        assert_eq!(segment.domain(), (0.5, 1.5));
        assert_eq!(segment.point(0.5), curve.point(0.5));
        assert_eq!(segment.point(1.25), curve.point(1.25));
        assert_eq!(segment.point(1.5), curve.point(1.5));
        assert_eq!(
            curve.segment(1.5, 0.5),
            Err(GeometryError::EmptySegment { from: 1.5, to: 0.5 })
        );
    }

    #[test]
    fn a_closed_curve_segment_wraps_past_its_end() {
        let curve = closed_square();
        let wrapped = curve.segment(0.7, 0.2).expect("a closed curve wraps");
        assert_eq!(wrapped.domain(), (0.7, 1.2));
        assert!(!wrapped.knots().is_closed());
        let apart =
            [(0.7, 0.7), (0.9, 0.9), (1.1, 0.1), (1.2, 0.2)].map(|(on_wrapped, on_curve)| {
                (wrapped.point(on_wrapped) - curve.point(on_curve)).length()
            });
        assert!(
            apart.iter().all(|&apart| apart <= CUT_ROUNDING),
            "the wrapped segment is {apart:?} from the curve"
        );

        // The two arcs make up the loop, each length within the tolerance.
        const TOLERANCE: f64 = 1e-9;
        let forward = curve.segment(0.2, 0.7).expect("inside the domain");
        let [forward, wrapped, whole] =
            [&forward, &wrapped, &curve].map(|curve| curve.arc_length(TOLERANCE));
        let lengths = [&forward, &wrapped, &whole];
        assert!(
            lengths.iter().all(|l| l.error.bound() <= TOLERANCE),
            "{lengths:?}"
        );
        let apart = (forward.value + wrapped.value - whole.value).abs();
        assert!(
            apart <= 3. * TOLERANCE,
            "the arcs and the loop are {apart} apart"
        );
    }

    #[test]
    fn a_closed_curve_starts_again_where_it_is_cut() {
        let curve = closed_square();
        let loop_ = curve.segment(0.5, 0.5).expect("the whole loop from 0.5");
        assert!(loop_.knots().is_closed());
        assert_eq!(loop_.domain(), (0.5, 1.5));
        let apart = [(0.5, 0.5), (1.5, 0.5), (1.25, 0.25), (0.9, 0.9)]
            .map(|(on_loop, on_curve)| (loop_.point(on_loop) - curve.point(on_curve)).length());
        assert!(
            apart.iter().all(|&apart| apart <= CUT_ROUNDING),
            "the loop is {apart:?} from the curve"
        );
    }

    #[test]
    fn reversing_and_moving_an_end() {
        let curve = quadratic();
        let reversed = curve.reversed();
        assert_eq!(reversed.domain(), (0., 2.));
        assert_eq!(reversed.point(0.5), curve.point(1.5));

        let moved = curve
            .with_end_point(CurveEnd::End, Point2::new(3., 0.5))
            .expect("the curve is clamped");
        assert_eq!(moved.point(2.), Point2::new(3., 0.5));
        assert_eq!(moved.point(0.5), curve.point(0.5));
    }

    #[test]
    fn reparameterizing_and_scaling() {
        let curve = quadratic();
        let reparameterized = curve.reparameterized(10., 14.).expect("a valid domain");
        assert_eq!(reparameterized.domain(), (10., 14.));
        assert_eq!(reparameterized.point(11.), curve.point(0.5));

        let scaled = curve.scaled(2.).expect("a finite factor");
        assert_eq!(scaled.point(1.), Point2::new(3., 2.));
    }
}
