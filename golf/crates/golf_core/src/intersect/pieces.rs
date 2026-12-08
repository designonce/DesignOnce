/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where neighbouring pieces of one loft or one sweep meet: along the sides where one ends in `u`
//! and the other starts.

use std::ops::Range;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::geometry::Loft;
use crate::geometry::Surface;
use crate::geometry::Sweep;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::intersect::Branch;
use crate::intersect::SurfaceIntersection;
use crate::intersect::branch::Stop;
use crate::intersect::march::MOST_POINTS;
use crate::intersect::march::STEPS_ACROSS;

/// Samples along a shared side between which it is looked for near the box.
const COARSE_SAMPLES: usize = 1024;
/// How many times the length of the chord between two coarse samples the side may stray from it.
const COARSE_STRAYING: f64 = 1.;
/// How many times its length a stretch of side is sampled for, in steps, so that samples are at
/// most a step apart where its parameter runs slower than on average.
const LENGTH_MARGIN: f64 = 2.;
/// The sine of the angle between the pieces' normals below which they touch along their side.
const TOUCHING: f64 = 1e-6;

/// Where `a` and `b` meet near `bounds`, when they are neighbouring pieces of one loft or one sweep
/// that does not cross itself: along each side where one ends in `u` and the other starts that is
/// one curve within `tolerance`, and nowhere else, touching where their normals are parallel at
/// every point given. `None` for any other pair, and for pieces that share no side.
pub(in crate::intersect) fn neighbours(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
) -> Option<SurfaceIntersection> {
    if a.isometry != b.isometry {
        return None;
    }
    let Sides { u: sides, v: range } = match (a.as_geometry(), b.as_geometry()) {
        (Surface::Loft(x), Surface::Loft(y)) => loft_sides(x, y, tolerance)?,
        (Surface::Sweep(x), Surface::Sweep(y)) => sweep_sides(x, y, tolerance)?,
        _ => return None,
    };
    if sides.is_empty() {
        return None;
    }
    let normal = |s: crate::geometry::PlacedOwnerRef<'_, Surface>, uv: UVmm| {
        crate::intersect::march::unit_normal(s.geometry, s.geometry.derivatives(uv))
            .map(|n| s.isometry.rotation() * n)
    };
    let parallel =
        |ua: f64, ub: f64, v: f64| match (normal(a, UVmm::new(ua, v)), normal(b, UVmm::new(ub, v)))
        {
            (Some(na), Some(nb)) => na.cross(nb).length() <= TOUCHING,
            _ => false,
        };
    let mut branches = Vec::new();
    let mut touching = true;
    for (ua, ub) in sides {
        let side = |v: f64| a.isometry * a.geometry.point(UVmm::new(ua, v));
        for stretch in sampled(side, range, bounds, tolerance) {
            touching &= stretch.points.iter().all(|&(v, _)| parallel(ua, ub, v));
            let points = stretch.points.into_iter().map(|(_, p)| p).collect();
            branches.push(Branch::points(points, false, stretch.stopped));
        }
    }
    Some(SurfaceIntersection::new(branches, touching))
}

/// For two pieces of one loft ([`Loft::same_loft`]), open in `u`: the `u` on each of each side
/// where one's sections end and the other's start within `tolerance`, and the range in `v`.
fn loft_sides(x: &Loft, y: &Loft, tolerance: f64) -> Option<Sides> {
    if !x.same_loft(y) || x.periods()[0].is_some() {
        return None;
    }
    // A loft's point at a `u` is its sections' points there weighted by functions of `v` that its
    // pieces share, so sides whose sections meet are one curve.
    let meets = |ux: f64, uy: f64| {
        x.v().iter().all(|&v| {
            x.point(UVmm::new(ux, v))
                .distance(y.point(UVmm::new(uy, v)))
                <= tolerance
        })
    };
    Some(sides(x.rectangle(), y.rectangle(), meets))
}

/// For two pieces of one sweep, open in `u`, along one frame over one range: the `u` on each of
/// each side where one's profile ends and the other's starts within `tolerance`, and the range in
/// `v`.
fn sweep_sides(x: &Sweep, y: &Sweep, tolerance: f64) -> Option<Sides> {
    let open = |s: &Sweep| s.periods()[0].is_none();
    if !open(x) || !open(y) || !Arc::ptr_eq(x.frame(), y.frame()) || x.range() != y.range() {
        return None;
    }
    // A sweep carries its profile's points by its frame, so sides whose profiles meet are one
    // curve.
    let meets = |ux: f64, uy: f64| {
        let (p, q) = (x.profile().point(Umm(ux)), y.profile().point(Umm(uy)));
        (p.0 - q.0).length() <= tolerance
    };
    Some(sides(x.rectangle(), y.rectangle(), meets))
}

/// The sides two pieces share: the `u` on each of each side, and the range in `v`.
struct Sides {
    u: Vec<(f64, f64)>,
    v: (f64, f64),
}

/// Of the side where `x` ends in `u` and `y` starts, and the side where `y` ends and `x` starts,
/// those `meets` holds for, given the `u` on `x` and on `y`.
fn sides([xl, xh]: [UVmm; 2], [yl, yh]: [UVmm; 2], meets: impl Fn(f64, f64) -> bool) -> Sides {
    let u = [(xh.u(), yl.u()), (xl.u(), yh.u())]
        .into_iter()
        .filter(|&(ux, uy)| meets(ux, uy))
        .collect();
    Sides {
        u,
        v: (xl.v(), xh.v()),
    }
}

/// A stretch of a side, as its points and the parameter of each, and why it stops.
struct Stretch {
    points: Vec<(f64, Point3)>,
    stopped: Vec<Stop>,
}

/// The stretches of `side` over `(v0, v1)` inside `bounds` grown by a step, as points at most the
/// step [`crate::intersect::march`] takes for the box apart, each with a point just outside where
/// it leaves the box. A stretch that reaches an end of the range inside the box stops there for the
/// surface's end.
fn sampled(
    side: impl Fn(f64) -> Point3,
    (v0, v1): (f64, f64),
    bounds: &Aabb<Vector3>,
    tolerance: f64,
) -> Vec<Stretch> {
    let size = (bounds.max - bounds.min).length().max(tolerance);
    let step = size / STEPS_ACROSS;
    let reach = bounds.grown(step);
    let at = |lo: f64, hi: f64, k: usize, n: usize| {
        if k == n {
            hi
        } else {
            lo + (hi - lo) * k as f64 / n as f64
        }
    };
    let coarse = (0..=COARSE_SAMPLES)
        .map(|k| side(at(v0, v1, k, COARSE_SAMPLES)))
        .collect::<Vec<_>>();
    // The coarse spans that may come near the box.
    let near = coarse
        .windows(2)
        .map(|w| {
            let chord = w[0].distance(w[1]);
            Aabb::around(w.iter().copied())
                .grown(COARSE_STRAYING * chord)
                .overlaps(&reach)
        })
        .collect::<Vec<_>>();
    runs(&near)
        .into_iter()
        .flat_map(|spans| {
            let (lo, hi) = (
                at(v0, v1, spans.start, COARSE_SAMPLES),
                at(v0, v1, spans.end, COARSE_SAMPLES),
            );
            let length = coarse[spans.start..=spans.end]
                .windows(2)
                .map(|w| w[0].distance(w[1]))
                .sum::<f64>();
            let n = ((LENGTH_MARGIN * length / step).ceil() as usize).clamp(1, MOST_POINTS);
            let points = (0..=n)
                .map(|j| {
                    let v = at(lo, hi, j, n);
                    (v, side(v))
                })
                .collect::<Vec<_>>();
            stretches(&points, &reach, (v0, v1))
        })
        .collect()
}

/// The runs of `points` inside `reach`, each with the point either side of it; one whose end is at
/// an end of `range` stops there for the surface's end.
fn stretches(points: &[(f64, Point3)], reach: &Aabb<Vector3>, range: (f64, f64)) -> Vec<Stretch> {
    let inside = points
        .iter()
        .map(|(_, p)| reach.distance_squared(p) == 0.)
        .collect::<Vec<_>>();
    runs(&inside)
        .into_iter()
        .filter_map(|run| {
            let with_ends = &points[run.start.saturating_sub(1)..(run.end + 1).min(points.len())];
            let stopped = [
                run.start == 0 && points[0].0 == range.0,
                run.end == points.len() && points[run.end - 1].0 == range.1,
            ]
            .into_iter()
            .filter(|&at_end| at_end)
            .map(|_| Stop::SurfaceEnd)
            .collect();
            (with_ends.len() >= 2).then(|| Stretch {
                points: with_ends.to_vec(),
                stopped,
            })
        })
        .collect()
}

/// The indices of each run of `true` in `flags`.
fn runs(flags: &[bool]) -> Vec<Range<usize>> {
    let mut start = 0;
    flags
        .chunk_by(|a, b| a == b)
        .filter_map(|run| {
            let indices = start..start + run.len();
            start = indices.end;
            run[0].then_some(indices)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;

    use super::*;
    use crate::geometry::Circle;
    use crate::geometry::Curve;
    use crate::geometry::Line;
    use crate::geometry::LoftSection;
    use crate::geometry::Pcurve;
    use crate::geometry::Placed;
    use crate::geometry::Polyline;
    use crate::geometry::SweepFrame;

    /// How far a point blended or carried from exact section or profile points may be from where
    /// they put it.
    const ROUNDING: f64 = 1e-12;

    /// The section along the line from `a` to `b`.
    fn line(a: [f64; 3], b: [f64; 3]) -> LoftSection {
        let (line, isometry) =
            Line::between(&Point3::from(a), &Point3::from(b)).expect("the ends are apart");
        let length = line.length();
        LoftSection {
            curve: Curve::Line(line),
            isometry: golf_spaces::Rigid::new(isometry).expect("finite section placement"),
            range: (0., length),
        }
    }

    /// The section along the arc from `a` through `m` to `b`.
    fn arc(a: [f64; 3], m: [f64; 3], b: [f64; 3]) -> LoftSection {
        let (circle, isometry) =
            Circle::through(&Point3::from(a), &Point3::from(m), &Point3::from(b))
                .expect("the points are not in a line");
        let curve = Curve::Circle(circle);
        let span = curve.span();
        LoftSection {
            curve,
            isometry: golf_spaces::Rigid::new(isometry).expect("finite section placement"),
            range: (0., span),
        }
    }

    /// The pieces of one loft from height 0 to 2, each through its pair of sections.
    fn lofted(pieces: Vec<[LoftSection; 2]>) -> Vec<Placed<Surface>> {
        let length = |s: &LoftSection| s.range.1 - s.range.0;
        let mut lofts: Vec<Loft> = Vec::new();
        for sections in pieces {
            let along = length(&sections[0]);
            let loft = match lofts.first() {
                None => Loft::new(sections.to_vec(), vec![0., 2.], along, false, None),
                Some(first) => first.piece(sections.to_vec(), along),
            };
            lofts.push(loft.expect("the sections are apart"));
        }
        lofts
            .into_iter()
            .map(|l| Placed::new(Surface::Loft(Box::new(l)), golf_spaces::Rigid::IDENTITY))
            .collect()
    }

    /// The pieces of one loft between the polylines through `corners` at heights 0 and 2.
    fn strips(corners: &[[f64; 2]]) -> Vec<Placed<Surface>> {
        let at = |c: [f64; 2], z: f64| [c[0], c[1], z];
        lofted(
            corners
                .windows(2)
                .map(|w| [0., 2.].map(|z| line(at(w[0], z), at(w[1], z))))
                .collect(),
        )
    }

    /// The flat or bent strip lofted alone between the lines from `a` to `b` at heights 0 and 2.
    fn strip(a: [f64; 2], b: [f64; 2]) -> Placed<Surface> {
        let mut pieces = strips(&[a, b]);
        pieces.remove(0)
    }

    fn around(min: [f64; 3], max: [f64; 3]) -> Aabb<Vector3> {
        Aabb {
            min: Point3::from(min),
            max: Point3::from(max),
        }
    }

    /// The one branch `found` has, as its points, checked to stop at the surfaces' ends.
    fn points(found: &SurfaceIntersection) -> &[Point3] {
        let [
            Branch::Points {
                points, stopped, ..
            },
        ] = found.branches.as_slice()
        else {
            panic!("one branch of points: {:?}", found.branches);
        };
        assert_eq!(stopped, &vec![Stop::SurfaceEnd; 2]);
        points
    }

    /// Whether every point of `branch` is on the vertical line through `(x, y)`.
    fn on_vertical(branch: &Branch, (x, y): (f64, f64)) -> bool {
        let Branch::Points { points, .. } = branch else {
            return false;
        };
        points
            .iter()
            .all(|p| (p.x - x).abs() <= ROUNDING && (p.y - y).abs() <= ROUNDING)
    }

    #[test]
    fn sampling_keeps_both_surface_ends_when_the_range_crosses_zero() {
        let range = (-1., 0.1);
        let bounds = around([-2.; 3], [2.; 3]);
        let found = sampled(|v| Point3::X * v, range, &bounds, 0.);
        let [stretch] = found.as_slice() else {
            panic!("one stretch")
        };
        assert_eq!(stretch.stopped, [Stop::SurfaceEnd, Stop::SurfaceEnd]);
        assert_eq!(stretch.points.last(), Some(&(range.1, Point3::X * range.1)));
    }

    #[test]
    fn pieces_of_a_loft_meeting_at_a_corner_meet_along_their_side_without_touching() {
        let [a, b] =
            <[_; 2]>::try_from(strips(&[[0., 0.], [1., 0.], [1., 1.]])).expect("two pieces");
        let bounds = around([-1., -1., -1.], [2., 2., 3.]);
        for (x, y) in [(&a, &b), (&b, &a)] {
            let found = neighbours(x.borrowed(), y.borrowed(), &bounds, 1e-7)
                .expect("the pieces are neighbours");
            assert!(!found.touching);
            assert!(on_vertical(&found.branches[0], (1., 0.)));
            let points = points(&found);
            assert_eq!([points[0].z, points[points.len() - 1].z], [0., 2.]);
        }
    }

    #[test]
    fn pieces_of_a_flat_loft_touch_along_their_side() {
        let [a, b] =
            <[_; 2]>::try_from(strips(&[[0., 0.], [1., 0.], [3., 0.]])).expect("two pieces");
        let bounds = around([-1., -1., -1.], [4., 1., 3.]);
        let found = neighbours(a.borrowed(), b.borrowed(), &bounds, 1e-7)
            .expect("the pieces are neighbours");
        assert!(found.touching);
        points(&found);
        assert!(on_vertical(&found.branches[0], (1., 0.)));
    }

    #[test]
    fn pieces_whose_normals_are_parallel_only_halfway_up_their_side_do_not_touch() {
        // The second piece turns from heading up in y at height 0 to down at height 2, so it is
        // flat with the first only at height 1.
        let [a, b] = <[_; 2]>::try_from(lofted(vec![
            [
                line([0., 0., 0.], [1., 0., 0.]),
                line([0., 0., 2.], [1., 0., 2.]),
            ],
            [
                line([1., 0., 0.], [2., 1., 0.]),
                line([1., 0., 2.], [2., -1., 2.]),
            ],
        ]))
        .expect("two pieces");
        let bounds = around([-1., -2., -1.], [3., 2., 3.]);
        let found = neighbours(a.borrowed(), b.borrowed(), &bounds, 1e-7)
            .expect("the pieces are neighbours");
        assert!(!found.touching);
        points(&found);
    }

    #[test]
    fn pieces_that_share_both_sides_meet_along_both() {
        // A section of a line and the arch over it back to its start.
        let piece = |z: f64| {
            [
                line([0., 0., z], [1., 0., z]),
                arc([1., 0., z], [0.5, 0.5, z], [0., 0., z]),
            ]
        };
        let [first, second] = [0., 2.].map(piece);
        let [a, b] = <[_; 2]>::try_from(lofted(vec![
            [first[0].clone(), second[0].clone()],
            [first[1].clone(), second[1].clone()],
        ]))
        .expect("two pieces");
        let bounds = around([-1., -1., -1.], [2., 2., 3.]);
        let found = neighbours(a.borrowed(), b.borrowed(), &bounds, 1e-7)
            .expect("the pieces are neighbours");
        assert_eq!(found.branches.len(), 2, "{:?}", found.branches);
        for x in [0., 1.] {
            assert!(
                found.branches.iter().any(|b| on_vertical(b, (x, 0.))),
                "no side at x = {x}: {:?}",
                found.branches
            );
        }
    }

    #[test]
    fn pieces_of_a_loft_whose_sides_do_not_meet_are_not_neighbours() {
        let pieces = strips(&[[0., 0.], [1., 0.], [1.5, 0.], [3., 0.]]);
        let bounds = around([-1., -1., -1.], [4., 1., 3.]);
        assert!(neighbours(pieces[0].borrowed(), pieces[2].borrowed(), &bounds, 1e-7).is_none());
    }

    #[test]
    fn lofts_made_apart_that_share_a_side_are_marched_to_where_else_they_cross() {
        // The arc round (5/6, 1/6) from the strip's end at (1, 0) crosses it again at (2/3, 0).
        let r = (2_f64).sqrt() / 6.;
        let piece = |z: f64| {
            arc(
                [1., 0., z],
                [5. / 6., 1. / 6. - r, z],
                [5. / 6. - r, 1. / 6., z],
            )
        };
        let curved = lofted(vec![[piece(0.), piece(2.)]]).remove(0);
        let flat = strip([0., 0.], [1., 0.]);
        let bounds = around([-1., -1., -1.], [2., 2., 3.]);
        assert!(neighbours(flat.borrowed(), curved.borrowed(), &bounds, 1e-7).is_none());
        let found = crate::intersect::surfaces(&flat, &curved, &bounds, 1e-7)
            .expect("a positive tolerance");
        let crossing = |b: &Branch| {
            let Branch::Points { points, .. } = b else {
                return false;
            };
            points
                .iter()
                .any(|p| (p.x - 2. / 3.).abs() <= 1e-6 && p.y.abs() <= 1e-6)
        };
        assert!(found.branches.iter().any(crossing), "{found:?}");
    }

    #[test]
    fn a_loft_whose_section_closes_met_with_itself_is_one_surface() {
        // The open piece round a square, its ends together.
        let square = |z: f64| {
            let corners = [[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0., 0.]];
            let points = corners.map(|[x, y]| Vector3::new(x, y, z)).to_vec();
            let curve = Curve::Polyline(Polyline::new(points).expect("a polyline"));
            let span = curve.span();
            LoftSection {
                curve,
                isometry: golf_spaces::Rigid::IDENTITY,
                range: (0., span),
            }
        };
        let loft = lofted(vec![[square(0.), square(2.)]]).remove(0);
        let bounds = around([-1., -1., -1.], [2., 2., 3.]);
        assert!(
            crate::intersect::surfaces(&loft, &loft, &bounds, 1e-7)
                .expect("a positive tolerance")
                .coincident
        );
    }

    #[test]
    fn a_shared_side_is_given_only_near_the_box() {
        let [a, b] =
            <[_; 2]>::try_from(strips(&[[0., 0.], [1., 0.], [1., 1.]])).expect("two pieces");
        // Round the side from z = 0.5 to 1.
        let bounds = around([0.5, -0.5, 0.5], [1.5, 0.5, 1.]);
        let found = neighbours(a.borrowed(), b.borrowed(), &bounds, 1e-7)
            .expect("the pieces are neighbours");
        let [
            Branch::Points {
                points, stopped, ..
            },
        ] = found.branches.as_slice()
        else {
            panic!("one branch of points: {:?}", found.branches);
        };
        assert!(stopped.is_empty());
        // Inside the box grown by a step, but for a point past it at each end.
        let reach = bounds.grown((bounds.max - bounds.min).length() / STEPS_ACROSS);
        let inside = points
            .iter()
            .map(|p| reach.distance_squared(p) == 0.)
            .collect::<Vec<_>>();
        let mut expected = vec![true; points.len()];
        let last = expected.len() - 1;
        (expected[0], expected[last]) = (false, false);
        assert_eq!(inside, expected);
    }

    /// The pieces of a sweep of `profiles` in turn, carried along the y axis from 0 to 10 by
    /// `frames`.
    fn swept<const N: usize>(
        profiles: [Pcurve; N],
        frames: [Arc<SweepFrame>; N],
    ) -> [Placed<Surface>; N] {
        let mut frames = frames.into_iter();
        profiles.map(|profile| {
            let frame = frames.next().expect("a frame for each profile");
            let span = frame.path().geometry.span();
            let sweep = Sweep::new(profile, frame, [Umm(0.), Umm(span)]).expect("a sweep");
            Placed::new(
                Surface::Sweep(Box::new(sweep)),
                golf_spaces::Rigid::IDENTITY,
            )
        })
    }

    /// The lines from (-1, 0) to (at, 0) and on to (1, 0).
    fn split_line(at: f64) -> [Pcurve; 2] {
        [(-1., at), (at, 1.)].map(|(from, to)| {
            let (line, isometry) = Line::between(&Point2::new(from, 0.), &Point2::new(to, 0.))
                .expect("the ends are apart");
            Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
            )
        })
    }

    /// A frame along the y axis from 0 to 10, with x across it.
    fn frame() -> Arc<SweepFrame> {
        let (line, isometry) =
            Line::between(&Point3::ZERO, &Point3::new(0., 10., 0.)).expect("the ends are apart");
        let path = Placed::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
        );
        let samples = [0., 10.].map(|u| (Umm(u), Vector3::Z));
        Arc::new(SweepFrame::interpolated(
            crate::geometry::HermiteFrame::new(path, &samples).expect("a frame along the path"),
        ))
    }

    #[test]
    fn pieces_of_a_flat_sweep_touch_along_their_side() {
        let shared = frame();
        let [a, b] = swept(split_line(0.25), [shared.clone(), shared]);
        let bounds = around([-2., -1., -2.], [2., 11., 2.]);
        let found = neighbours(a.borrowed(), b.borrowed(), &bounds, 1e-7)
            .expect("the pieces are neighbours");
        assert!(found.touching);
        let points = points(&found);
        // The profile's point a quarter from the path, carried along the y axis.
        for p in points {
            let from_path = Vector3::new(p.x, 0., p.z).length();
            assert!((from_path - 0.25).abs() <= ROUNDING, "{p}");
        }
        assert_eq!([points[0].y, points[points.len() - 1].y], [0., 10.]);
    }

    #[test]
    fn sweeps_along_frames_built_apart_are_not_neighbours() {
        let [a, b] = swept(split_line(0.25), [frame(), frame()]);
        let bounds = around([-2., -1., -2.], [2., 11., 2.]);
        assert!(neighbours(a.borrowed(), b.borrowed(), &bounds, 1e-7).is_none());
    }

    #[test]
    fn a_sweep_whose_profile_closes_met_with_itself_is_one_surface() {
        // A cubic loop out from the origin and back to it.
        let points = [(0., 0.), (4., 4.), (-4., 4.), (0., 0.)]
            .map(|(x, y)| Point2::new(x, y))
            .to_vec();
        let nurbs = crate::nurbs::NurbsCurve::new(
            crate::nurbs::KnotVector::bezier(3).expect("degree 3 is valid"),
            points,
            None,
        )
        .expect("four points make a cubic");
        let (curve, isometry) =
            crate::geometry::NurbsCurve::standardised(nurbs).expect("the loop has length");
        let looped = Pcurve::new(
            Curve::Nurbs(curve),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        );
        let [sweep] = swept([looped], [frame()]);
        let bounds = around([-3., -1., -2.], [3., 11., 4.]);
        let found = crate::intersect::surfaces(&sweep, &sweep, &bounds, 1e-7)
            .expect("a positive tolerance");
        assert!(found.coincident, "{found:?}");
    }
}
