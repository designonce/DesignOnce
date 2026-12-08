/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Loose offset pieces cut against each other, and kept where they are the distance from every
//! curve they were moved from.

use core::f64::consts::TAU;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::GeometryError;
use golf_core::geometry::OffsetCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Ranged;
use golf_core::geometry::meet::Track;
use golf_core::geometry::meet::at_distance;
use golf_core::geometry::meet::near;
use golf_core::geometry::meet::nearest;
use golf_spaces::Isometry2;
use golf_spaces::Point2;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::corner::line;
use crate::SketchError;

/// A curve of an offset.
#[derive(Clone, Debug, PartialEq)]
pub enum OffsetPath {
    /// A curve moved by a distance, over its range.
    Moved(OffsetCurve<Vector2>),
    /// Any other curve, over its domain: an arc or a line filling a corner, for one.
    Curve(Pcurve),
}

/// A curve of an offset, and the original curve it was moved from.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetPiece {
    /// The curve.
    pub path: OffsetPath,
    /// The index, among the original curves, of the curve this one runs beside the same way;
    /// `None` where it runs beside none, as a curve filling a corner does.
    pub source: Option<usize>,
}

impl OffsetPath {
    /// The parameters the curve is used over.
    pub fn range(&self) -> (f64, f64) {
        match self {
            OffsetPath::Moved(c) => c.range(),
            OffsetPath::Curve(c) => {
                let (lo, hi) = c.domain();
                (lo.0, hi.0)
            }
        }
    }

    pub(super) fn stays_within(&self, range: (f64, f64), tolerance: f64) -> bool {
        if range.0 == range.1 {
            return true;
        }
        let from = self.at(range.0);
        let proven = match self {
            Self::Moved(c) => c.farthest_bound(range, from).is_some(),
            Self::Curve(c) => c.curve().hierarchy().proven(),
        };
        if !proven {
            return false;
        }
        // A finite proof budget: an unresolved range stays in the result.
        const HALVINGS: usize = 16;
        fn within(
            path: &OffsetPath,
            range: (f64, f64),
            from: Vector2,
            tolerance: f64,
            depth: usize,
        ) -> bool {
            if path.bound_from(range, from, tolerance) {
                return true;
            }
            let middle = (range.0 + range.1) / 2.;
            depth > 0
                && middle > range.0
                && middle < range.1
                && [range.0, middle, range.1]
                    .into_iter()
                    .all(|u| path.at(u).distance(from) <= tolerance)
                && within(path, (range.0, middle), from, tolerance, depth - 1)
                && within(path, (middle, range.1), from, tolerance, depth - 1)
        }
        within(self, range, self.at(range.0), tolerance, HALVINGS)
    }

    fn bound_from(&self, range: (f64, f64), from: Vector2, tolerance: f64) -> bool {
        match self {
            Self::Moved(c) => c
                .farthest_bound(range, from)
                .is_some_and(|bound| bound <= tolerance),
            Self::Curve(c) => {
                if !c.curve().hierarchy().proven() {
                    return false;
                }
                let origin = c.origin();
                let leaves = c.curve().chord_leaves(
                    (range.0 - origin, range.1 - origin),
                    &c.curve().leaf_limits(),
                );
                let covered = leaves
                    .first()
                    .is_some_and(|leaf| leaf.domain.0 <= range.0 - origin)
                    && leaves
                        .last()
                        .is_some_and(|leaf| leaf.domain.1 >= range.1 - origin);
                covered
                    && leaves.iter().all(|leaf| {
                        let ends = leaf.ends.map(|p| c.isometry().raw().transform_point(p));
                        let gap =
                            ends[0].distance(from).max(ends[1].distance(from)) + leaf.bounds.sag;
                        rounding::with_gap(
                            gap,
                            rounding::size_of(ends).max(rounding::size_of([from])),
                        ) <= tolerance
                    })
            }
        }
    }

    /// The part over `(lo, hi)`, at the same parameters.
    fn part(&self, (lo, hi): (f64, f64)) -> Result<Self, SketchError> {
        Ok(match self {
            OffsetPath::Moved(c) => OffsetPath::Moved(c.trimmed(lo, hi)?),
            OffsetPath::Curve(c) => OffsetPath::Curve(c.piece(lo, hi)?),
        })
    }

    /// The curve as a pcurve with `u` from zero: a moved line as a line and a moved arc as an arc,
    /// and any other moved curve as a cubic within `tolerance` of it
    /// ([`OffsetCurve::approximate`]).
    pub fn pcurve(&self, tolerance: f64) -> Result<Pcurve, SketchError> {
        let moved = match self {
            OffsetPath::Curve(c) => return Ok(c.clone().rebased()),
            OffsetPath::Moved(c) => c,
        };
        let (lo, hi) = moved.range();
        let at = |u: f64| self.at(u);
        // A reversed curve has no exact form, though the curve run the other way has.
        match moved.exact().or_else(|| moved.reversed().exact()) {
            Some((Curve::Line(_), _)) => line(at(lo), at(hi)),
            Some((Curve::Sinusoid(_), _)) => {
                let (start, end) = (at(lo), at(hi));
                let (circle, isometry) = match (end - start).length() <= tolerance {
                    false => Circle::through(&start, &at((lo + hi) / 2.), &end)?,
                    true => {
                        // The whole circle, about the centre of the arc through three of its
                        // points.
                        let third = (hi - lo) / 3.;
                        let (arc, placed) =
                            Circle::through(&start, &at(lo + third), &at(lo + 2. * third))?;
                        let centre = placed * Point2::ZERO;
                        let tangent = self.along(lo);
                        Circle::from_centre(&centre, &start, &tangent, TAU * arc.radius())?
                    }
                };
                placed(Curve::Circle(circle), isometry)
            }
            _ => {
                let fit = moved.approximate(tolerance)?;
                placed(Curve::Nurbs(fit.curve), fit.isometry)
            }
        }
    }
}

fn placed(curve: Curve<Vector2>, isometry: Isometry2) -> Result<Pcurve, SketchError> {
    Ok(Pcurve::new(
        curve,
        Rigid::new(isometry).map_err(GeometryError::from)?,
    ))
}

impl Track<Vector2> for OffsetPath {
    fn at(&self, u: f64) -> Vector2 {
        match self {
            OffsetPath::Moved(c) => c.at(u),
            OffsetPath::Curve(c) => c.at(u),
        }
    }

    fn along(&self, u: f64) -> Vector2 {
        match self {
            OffsetPath::Moved(c) => c.along(u),
            OffsetPath::Curve(c) => c.along(u),
        }
    }

    fn sinusoid(&self) -> Option<(Sinusoid<Vector2>, Rigid<Isometry2>)> {
        match self {
            OffsetPath::Moved(c) => c.sinusoid(),
            OffsetPath::Curve(c) => c.sinusoid(),
        }
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        match self {
            OffsetPath::Moved(c) => c.breaks(lo, hi),
            OffsetPath::Curve(c) => c.breaks(lo, hi),
        }
    }

    fn origin(&self) -> f64 {
        match self {
            OffsetPath::Moved(c) => Track::origin(c),
            OffsetPath::Curve(c) => Track::origin(c),
        }
    }

    fn curve(&self) -> Option<(&Curve<Vector2>, Rigid<Isometry2>)> {
        match self {
            OffsetPath::Moved(c) => Track::curve(c),
            OffsetPath::Curve(c) => Track::curve(c),
        }
    }

    fn straight_between_breaks(&self) -> bool {
        match self {
            OffsetPath::Moved(c) => c.straight_between_breaks(),
            OffsetPath::Curve(c) => c.straight_between_breaks(),
        }
    }
}

/// The parts of `pieces` that bound the offset by `distance` of `originals`, either way.
///
/// Each piece is cut where it may not be smooth, where it meets itself or another piece, and where
/// it is the distance from an original: where it meets an original moved by the distance either
/// way, or the circle of that radius about an end of an original or a point inside one where it
/// may not be smooth (a knot, for a NURBS). A part between cuts is kept where its middle is at
/// least the distance from every original, to the rounding of its coordinates and the widest gap,
/// up to `tolerance`, between two ends of originals taken to meet that are both within the
/// distance and that gap of the middle; and its tangent there runs the way its source's does at
/// the source's point nearest it. Of parts that are the same, either way round, the first is
/// kept. Kept parts that follow one another along a piece are one: across a point where it may
/// not be smooth but is, to the tolerance, and across parts left out between them along which the
/// curve stays within the tolerance of their start. Kept parts either side of a closed piece's
/// seam stay two. Of the parts so joined, those along which the curve stays within the tolerance
/// of its start are left out. The parts keep their pieces' parameters, and come in the pieces'
/// order, each piece's in order along it.
///
/// # Errors
///
/// [`Distance`](crate::SketchError::Distance) where the distance is not finite, and
/// [`Source`](crate::SketchError::Source) where a piece's source is not an original.
pub fn trim_offsets(
    pieces: &[OffsetPiece],
    originals: &[Pcurve],
    distance: f64,
    tolerance: f64,
) -> Result<Vec<OffsetPiece>, SketchError> {
    if !distance.is_finite() {
        return Err(SketchError::Distance(distance));
    }
    if let Some(source) = pieces
        .iter()
        .filter_map(|p| p.source)
        .find(|&s| s >= originals.len())
    {
        return Err(SketchError::Source(source));
    }
    let distance = distance.abs();
    // Each piece in its smooth stretches: a curve moved from one with a corner jumps there, the
    // stretches either side can cross, and no part kept runs across the jump.
    let mut stretches: Vec<(usize, OffsetPath)> = Vec::new();
    for (owner, piece) in pieces.iter().enumerate() {
        for range in smooth_ranges(&piece.path) {
            stretches.push((owner, piece.path.part(range)?));
        }
    }
    let ranged = stretches
        .iter()
        .map(|(_, path)| Ranged::new(path, path.range()))
        .collect::<Vec<_>>();
    let boxes = ranged
        .iter()
        .map(|r| r.aabb().map(|b| b.grown(tolerance)))
        .collect::<Vec<_>>();
    let mut cuts = vec![Vec::new(); stretches.len()];
    for (i, x) in ranged.iter().enumerate() {
        for meeting in x.self_intersections(tolerance) {
            cuts[i].extend(meeting.on_a().chain(meeting.on_b()));
        }
        for (j, y) in ranged.iter().enumerate().skip(i + 1) {
            let (Some(a), Some(b)) = (&boxes[i], &boxes[j]) else {
                continue;
            };
            if !a.overlaps(b) {
                continue;
            }
            for meeting in x.intersections(y, tolerance) {
                cuts[i].extend(meeting.on_a());
                cuts[j].extend(meeting.on_b());
            }
        }
    }
    let moved = moved_originals(originals, distance)?;
    let moved_ranged = moved
        .iter()
        .map(|m| Ranged::new(m, m.range()))
        .collect::<Vec<_>>();
    let moved_boxes = moved_ranged
        .iter()
        .map(|r| r.aabb().map(|b| b.grown(tolerance)))
        .collect::<Vec<_>>();
    for (i, x) in ranged.iter().enumerate() {
        for ((m, y), b) in moved.iter().zip(&moved_ranged).zip(&moved_boxes) {
            let (Some(a), Some(b)) = (&boxes[i], b) else {
                continue;
            };
            // A stretch that is an original moved meets it everywhere, and is the distance from it
            // all along.
            if *m == stretches[i].1 || !a.overlaps(b) {
                continue;
            }
            for meeting in x.intersections(y, tolerance) {
                cuts[i].extend(meeting.on_a());
            }
        }
    }
    let corners = corners(originals);
    for ((_, path), at) in stretches.iter().zip(&mut cuts) {
        let range = path.range();
        for &corner in &corners {
            if near(path, range, corner, distance + tolerance) {
                at.extend(
                    at_distance(path, range, corner, distance, tolerance)
                        .into_iter()
                        .map(|s| s.at.0),
                );
            }
        }
    }
    let joins = joins(originals, tolerance);
    // Each stretch's ranges between its cuts, and whether each is kept.
    let mut seen: Vec<[Vector2; 3]> = Vec::new();
    let mut ranges = Vec::with_capacity(stretches.len());
    for ((owner, path), at) in stretches.iter().zip(&mut cuts) {
        let (lo, hi) = path.range();
        at.retain(|&u| u > lo && u < hi);
        at.sort_by(f64::total_cmp);
        at.dedup();
        let ends = core::iter::once(lo)
            .chain(at.iter().copied())
            .chain([hi])
            .collect::<Vec<_>>();
        let source = pieces[*owner].source;
        ranges.push(
            ends.windows(2)
                .map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let marks = [a, (a + b) / 2., b].map(|u| path.at(u));
                    let keep = keeps(path, (a + b) / 2., source, originals, distance, &joins)
                        && !seen.iter().any(|s| same(s, &marks, tolerance));
                    if keep {
                        seen.push(marks);
                    }
                    (a, b, keep)
                })
                .collect::<Vec<_>>(),
        );
    }
    let mut kept = Vec::new();
    for (owner, piece) in pieces.iter().enumerate() {
        for run in runs(
            &piece.path,
            stretches
                .iter()
                .zip(&ranges)
                .filter(|((o, _), _)| *o == owner)
                .map(|((_, path), r)| (path.range(), r.as_slice())),
            tolerance,
        ) {
            kept.push(OffsetPiece {
                path: piece.path.part(run)?,
                source: piece.source,
            });
        }
    }
    Ok(kept)
}

/// The ranges of `path` between its breaks. A curve is evaluated at a break as the stretch after
/// it, so each range but the last ends just short of the break after it.
fn smooth_ranges(path: &OffsetPath) -> Vec<(f64, f64)> {
    let (lo, hi) = path.range();
    let ends = core::iter::once(lo)
        .chain(path.breaks(lo, hi))
        .chain([hi])
        .collect::<Vec<_>>();
    ends.windows(2)
        .map(|w| (w[0], if w[1] < hi { w[1].next_down() } else { w[1] }))
        .filter(|&(a, b)| a < b)
        .collect()
}

/// `originals` moved by `distance` either way, in their smooth stretches; none for a distance of
/// zero.
fn moved_originals(originals: &[Pcurve], distance: f64) -> Result<Vec<OffsetPath>, SketchError> {
    if distance == 0. {
        return Ok(Vec::new());
    }
    let mut moved = Vec::new();
    for c in originals {
        for side in [distance, -distance] {
            // Over the curve's own parameters, from zero, whatever the pcurve's origin.
            let path = OffsetPath::Moved(OffsetCurve::new(
                c.curve().clone(),
                *c.isometry().raw(),
                Vector3::Z,
                side,
            )?);
            for range in smooth_ranges(&path) {
                moved.push(path.part(range)?);
            }
        }
    }
    Ok(moved)
}

/// The ends of `originals` and the points inside them where they may not be smooth.
fn corners(originals: &[Pcurve]) -> Vec<Point2> {
    originals
        .iter()
        .flat_map(|c| {
            let (lo, hi) = c.domain();
            core::iter::once(lo.0)
                .chain(c.breaks(lo.0, hi.0))
                .chain([hi.0])
                .map(|u| c.point(Umm(u)).0)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The pairs of ends of `originals` taken to meet, each with the gap between them: an end of one
/// and an end of another, or the two ends of one, apart by more than zero and up to `tolerance`.
fn joins(originals: &[Pcurve], tolerance: f64) -> Vec<(Point2, Point2, f64)> {
    let ends = originals
        .iter()
        .map(|c| {
            let (lo, hi) = c.domain();
            [c.point(lo).0, c.point(hi).0]
        })
        .collect::<Vec<_>>();
    let mut joins = Vec::new();
    for (i, a) in ends.iter().enumerate() {
        let pairs = core::iter::once((a[0], a[1])).chain(
            ends[i + 1..]
                .iter()
                .flat_map(|b| a.iter().flat_map(move |&p| b.iter().map(move |&q| (p, q)))),
        );
        for (p, q) in pairs {
            let gap = (p - q).length();
            if gap > 0. && gap <= tolerance {
                joins.push((p, q, gap));
            }
        }
    }
    joins
}

fn short(path: &OffsetPath, a: f64, b: f64, tolerance: f64) -> bool {
    path.stays_within((a, b), tolerance)
}

/// Whether `path` runs on smoothly from `end` to `start`, a break of it: its points there within
/// `tolerance` of each other, and its tangents one way.
fn continues(path: &OffsetPath, end: f64, start: f64, tolerance: f64) -> bool {
    (path.at(end) - path.at(start)).length() <= tolerance
        && crate::smooth(
            path.along(end).normalize_or_zero(),
            path.along(start).normalize_or_zero(),
        )
}

/// The ranges of `path` to keep, from its stretches' ranges in order along it, each with whether
/// it is kept: kept ranges that follow one another joined, across a break where the curve runs on
/// smoothly and across ranges left out along which the curve stays within `tolerance` of their
/// start, and runs along which it stays within the tolerance of their start left out.
fn runs<'a>(
    path: &OffsetPath,
    stretches: impl Iterator<Item = ((f64, f64), &'a [(f64, f64, bool)])>,
    tolerance: f64,
) -> Vec<(f64, f64)> {
    let mut runs = Vec::new();
    let mut run: Option<(f64, f64)> = None;
    // Where the ranges left out since the run's end start.
    let mut gap: Option<f64> = None;
    let mut last_end: Option<f64> = None;
    for ((lo, hi), ranges) in stretches {
        if last_end.is_some_and(|end| !continues(path, end, lo, tolerance)) {
            runs.extend(run.take());
            gap = None;
        }
        last_end = Some(hi);
        for &(a, b, keep) in ranges {
            if !keep {
                gap.get_or_insert(a);
                continue;
            }
            match (&mut run, gap.take()) {
                (Some(r), None) => r.1 = b,
                (Some(r), Some(g)) if short(path, g, a, tolerance) => r.1 = b,
                (Some(_), Some(_)) | (None, _) => {
                    runs.extend(run.replace((a, b)));
                }
            }
        }
    }
    runs.extend(run);
    runs.retain(|&(a, b)| !short(path, a, b, tolerance));
    runs
}

/// Whether `path` at `u` is at least `distance` from every original, to the rounding of its
/// coordinates and the widest gap of the `joins` whose two ends are both within the distance and
/// the gap of it, and runs there the way its `source` does.
fn keeps(
    path: &OffsetPath,
    u: f64,
    source: Option<usize>,
    originals: &[Pcurve],
    distance: f64,
    joins: &[(Point2, Point2, f64)],
) -> bool {
    let middle = path.at(u);
    // The middle is the distance from its source's point beside it, as computed, to the rounding of
    // the coordinates the two points are made from; and beside a corner whose originals' ends are
    // a gap apart, a curve filling it is the distance from one original's end, and may be nearer
    // the other by the gap. Such a curve is within the distance and the gap of both ends.
    let gap = joins
        .iter()
        .filter(|&&(p, q, gap)| {
            (middle - p).length() <= distance + gap && (middle - q).length() <= distance + gap
        })
        .fold(0_f64, |widest, &(_, _, gap)| widest.max(gap));
    let reach = distance - rounding::with_gap(gap, rounding::size_of([middle]) + distance);
    let closer = originals.iter().any(|c| {
        let (lo, hi) = c.domain();
        near(c, (lo.0, hi.0), middle, reach) && nearest(c, (lo.0, hi.0), middle).distance < reach
    });
    if closer {
        return false;
    }
    source.is_none_or(|s| {
        let c = &originals[s];
        let (lo, hi) = c.domain();
        let foot = nearest(c, (lo.0, hi.0), middle).u;
        path.along(u).dot(c.tangent(Umm(foot))) >= 0.
    })
}

/// Whether the curves through the points `a` and `b`, each its start, middle and end, are the same
/// curve, either way round: their middles, and their ends one way or the other, within
/// `tolerance`.
fn same([a0, am, a1]: &[Vector2; 3], [b0, bm, b1]: &[Vector2; 3], tolerance: f64) -> bool {
    let near = |p: &Vector2, q: &Vector2| (*p - *q).length() <= tolerance;
    near(am, bm) && ((near(a0, b0) && near(a1, b1)) || (near(a0, b1) && near(a1, b0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_range_with_a_lobe_between_its_samples_is_kept() {
        // y = 100 t(t-¼)(t-½)(t-¾)(t-1), zero at the ends and quarters.
        let y = [0., 3. / 160., -13. / 320., 13. / 320., -3. / 160., 0.];
        let points = y
            .into_iter()
            .enumerate()
            .map(|(i, y)| Vector2::new(i as f64 * 0.001 / 5., 100. * y))
            .collect();
        let net = golf_core::nurbs::NurbsCurve::bezier(points).expect("a quintic");
        let curve = Curve::Nurbs(golf_core::geometry::NurbsCurve::new(net).expect("finite curve"));
        let plain = OffsetPath::Curve(Pcurve::new(curve.clone(), Rigid::IDENTITY));
        assert!(!short(&plain, 0., 1., 0.01));
        let path = OffsetPath::Moved(
            OffsetCurve::new(curve, Isometry2::IDENTITY, Vector3::Z, 0.).expect("zero offset"),
        );
        assert!(!short(&path, 0., 1., 0.01));
        let small = OffsetPath::Moved(
            OffsetCurve::new(
                Curve::Line(golf_core::geometry::Line::new(0.001).expect("positive length")),
                Isometry2::IDENTITY,
                Vector3::Z,
                0.,
            )
            .expect("zero offset"),
        );
        assert!(short(&small, 0., 0.001, 0.01));
    }
}
