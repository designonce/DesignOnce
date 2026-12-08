/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Projecting a point onto a NURBS curve from its hierarchy: Newton steps from a hint first, then
//! from where the point is nearest the chord of the leaf whose chord comes nearest it, then from
//! the other leaves that could still hold a nearer point, nearest first.

use golf_spaces::Coords;
use golf_spaces::along_segment;
use golf_spaces::rounding;
use golf_spaces::segment_distance;

use super::ChordLeaf;
use super::CurveHierarchy;
use crate::nurbs::CurveProjection;
use crate::nurbs::Ending;
use crate::nurbs::IndexedCurve;
use crate::nurbs::ProjectionRequest;
use crate::nurbs::ProjectionStop;
use crate::nurbs::settles_within;

/// The point of `curve` nearest `p`, to the larger of `tolerance` and the curve's own. With a hint
/// from which Newton steps reach `p`, the curve's hierarchy is not built.
pub fn project_nurbs<V: Coords>(
    curve: &IndexedCurve<V>,
    p: &V,
    hint: Option<f64>,
    tolerance: f64,
) -> CurveProjection<V> {
    project_with_stop(
        curve,
        p,
        hint,
        ProjectionStop::Stored(tolerance.max(curve.tolerance())),
    )
}

/// The nearest NURBS projection reached at the requested accuracy.
pub fn project_nurbs_for<V: Coords>(
    curve: &IndexedCurve<V>,
    p: &V,
    hint: Option<f64>,
    request: crate::geometry::ProjectionRequest,
) -> Result<CurveProjection<V>, crate::geometry::ProjectError> {
    let found = project_with_stop(curve, p, hint, ProjectionStop::Requested(request));
    match found.ending {
        Ending::Minimum | Ending::Held => Ok(found),
        _ => Err(crate::geometry::ProjectError::Unsettled),
    }
}

/// [`project_nurbs_for`], or where the request cannot be met, [`project_nurbs`] to `tolerance`,
/// the ordinary projection.
pub fn project_nurbs_for_or<V: Coords>(
    curve: &IndexedCurve<V>,
    p: &V,
    hint: Option<f64>,
    request: crate::geometry::ProjectionRequest,
    tolerance: f64,
) -> CurveProjection<V> {
    project_nurbs_for(curve, p, hint, request)
        .unwrap_or_else(|_| project_nurbs(curve, p, hint, tolerance))
}

fn project_with_stop<V: Coords>(
    curve: &IndexedCurve<V>,
    p: &V,
    hint: Option<f64>,
    rule: ProjectionStop,
) -> CurveProjection<V> {
    let Some(hint) = hint else {
        return searched(curve, p, rule, None);
    };
    let hinted = curve.refine_with(p, hint, rule);
    // A distance is answered by any point as near as the nearest, so other leaves are searched
    // only where they could be nearer by more than rounding. A foot or a parameter is answered by
    // one point only, so they are searched where they could be as near within rounding.
    let alone = match rule {
        ProjectionStop::Stored(tolerance) => {
            hinted.distance < tolerance
                || (hinted.ending == Ending::Minimum
                    && !could_be_nearer(
                        curve.hierarchy(),
                        p,
                        hinted.distance - tolerance,
                        hinted.t,
                    ))
        }
        ProjectionStop::Requested(ProjectionRequest::Distance(_)) => {
            let tolerance = rule.search_slack(rounding::size_of([*p]));
            hinted.ending == Ending::Minimum
                && !could_be_nearer(curve.hierarchy(), p, hinted.distance - tolerance, hinted.t)
        }
        ProjectionStop::Requested(_) => {
            hinted.ending == Ending::Minimum
                && !could_be_nearer(
                    curve.hierarchy(),
                    p,
                    hinted.distance + allowance(curve, p, rule),
                    hinted.t,
                )
        }
    };
    match alone {
        true => hinted,
        false => searched(curve, p, rule, Some(hinted)),
    }
}

/// How far apart the distances of two points of `curve` from `p` can be from rounding alone, for
/// a requested rule; zero for a stored one.
fn allowance<V: Coords>(curve: &IndexedCurve<V>, p: &V, rule: ProjectionStop) -> f64 {
    let bounds = curve.control_box();
    rule.rounding_allowance([*p, bounds.min, bounds.max])
}

/// The point of `curve` nearest `p`, searched for from each leaf of its hierarchy that could hold
/// it, with the requested stopping rule, or `hinted` where that is nearer.
///
/// A requested foot or parameter is `Unsettled` where two settled points, whose distances cannot
/// be told apart within the allowance for rounding, differ by more than twice the need: each is
/// then within the need of its own nearest point, and which is the nearest is not known.
fn searched<V: Coords>(
    curve: &IndexedCurve<V>,
    p: &V,
    rule: ProjectionStop,
    hinted: Option<CurveProjection<V>>,
) -> CurveProjection<V> {
    let with_hint = |found: CurveProjection<V>| hinted.map_or(found, |h| h.nearer(found));
    let hierarchy = curve.hierarchy();
    let settles = match rule {
        ProjectionStop::Stored(tol) => settles_within(p, tol),
        _ => 0.,
    };
    let Some((first, seed)) = first(hierarchy, p) else {
        let (min, max) = curve.domain();
        return with_hint(curve.refine_with(p, (min + max) / 2., rule));
    };
    let found = curve.refine_with(p, seed, rule);
    if found.distance < settles {
        return with_hint(found);
    }
    let allowance = allowance(curve, p, rule);
    let reach = |best: CurveProjection<V>| match rule {
        ProjectionStop::Requested(_) if !settled(&best) => f64::INFINITY,
        _ => best.distance + allowance,
    };
    let mut tried = hinted.into_iter().chain([found]).collect::<Vec<_>>();
    let mut best = found;
    for (at, nearest_possible) in others(hierarchy, p, reach(found), first) {
        if best.distance < settles || reach(best) <= nearest_possible {
            break;
        }
        let next = curve.refine_with(p, at, rule);
        best = best.nearer(next);
        tried.push(next);
    }
    let mut best = with_hint(best);
    let ProjectionStop::Requested(request) = rule else {
        return best;
    };
    let (lo, hi) = curve.domain();
    let period = curve.knots().is_closed().then_some(hi - lo);
    if settled(&best)
        && tried.iter().any(|other| {
            settled(other)
                && (other.distance - best.distance).abs() <= allowance
                && request.answered_apart(
                    (other.point - best.point).length(),
                    apart(other.t, best.t, period),
                )
        })
    {
        best.ending = Ending::Unsettled;
    }
    best
}

/// Whether a projection settled at a nearest point, or against an end or a crease.
fn settled<V: Coords>(found: &CurveProjection<V>) -> bool {
    matches!(found.ending, Ending::Minimum | Ending::Held)
}

/// How far apart two parameters are, the shorter way round where the curve has a `period`.
fn apart(a: f64, b: f64, period: Option<f64>) -> f64 {
    let gap = (a - b).abs();
    period.map_or(gap, |period| {
        let gap = gap.rem_euclid(period);
        gap.min(period - gap)
    })
}

/// The leaf of `hierarchy` whose chord comes nearest `p`, and its seed for `p`.
fn first<V: Coords>(hierarchy: &CurveHierarchy<V>, p: &V) -> Option<(usize, f64)> {
    let leaves = hierarchy.leaves();
    let k = hierarchy
        .bvh()
        .nearest_by(p, |k| segment_distance(&leaves[k].ends, *p).powi(2))?;
    Some((k, seed(&leaves[k], p)))
}

/// The seeds, with how near to `p` their leaves could come, of the leaves of `hierarchy` that could
/// hold a point nearer `p` than `reach`, ordered by smallest possible distance first; `tried`,
/// already searched from its seed, offers its middle instead.
fn others<V: Coords>(
    hierarchy: &CurveHierarchy<V>,
    p: &V,
    reach: f64,
    tried: usize,
) -> Vec<(f64, f64)> {
    let leaves = hierarchy.leaves();
    let mut candidates = Vec::new();
    hierarchy.bvh().visit(
        |aabb| aabb.distance_squared(p) <= reach * reach,
        |k| {
            let leaf = &leaves[k];
            let near = segment_distance(&leaf.ends, *p);
            let nearest_possible = (near - leaf.bounds.sag).max(0.);
            if nearest_possible <= reach {
                let at = match k == tried {
                    true => (leaf.domain.0 + leaf.domain.1) / 2.,
                    false => seed(leaf, p),
                };
                candidates.push((nearest_possible, near, at));
            }
        },
    );
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    candidates
        .into_iter()
        .map(|(nearest_possible, _, at)| (at, nearest_possible))
        .collect()
}

/// Whether a leaf of `hierarchy` not holding `at` could hold a point of the curve nearer `p` than
/// `reach`.
fn could_be_nearer<V: Coords>(hierarchy: &CurveHierarchy<V>, p: &V, reach: f64, at: f64) -> bool {
    if reach <= 0. {
        return false;
    }
    let leaves = hierarchy.leaves();
    hierarchy
        .bvh()
        .find(
            |aabb| aabb.distance_squared(p) < reach * reach,
            |k| {
                let leaf = &leaves[k];
                let holds = leaf.domain.0 <= at && at <= leaf.domain.1;
                !holds && segment_distance(&leaf.ends, *p) - leaf.bounds.sag < reach
            },
        )
        .is_some()
}

/// The parameter at the point of the leaf's chord nearest `p`, in proportion along the leaf, kept
/// just short of its end, as a knot is evaluated in the span after it, which past a crease turns
/// another way.
fn seed<V: Coords>(leaf: &ChordLeaf<V>, p: &V) -> f64 {
    let (lo, hi) = leaf.domain;
    let t = lo + (hi - lo) * along_segment(&leaf.ends, *p);
    t.min(hi.next_down())
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;

    use super::*;

    #[test]
    fn coiled_nurbs_with_more_than_eight_equidistant_leaves_finds_global_minimum() {
        // 16 piecewise-quadratic spans around the origin: 15 straight outer spans sit on radius
        // 10.0 (chord distance 10 * cos(pi/16) ~ 9.808), while span 12 has endpoints at radius
        // 10.005 (chord distance ~ 9.813, ranking behind >8 outer leaves) and curves gently inward
        // within NURBS_LIMITS so it stays a single leaf holding the unique global minimum.
        const SEGMENTS: usize = 16;
        const TARGET_SEG: usize = 12;
        const OUTER_RADIUS: f64 = 10.0;
        const DIP_END_RADIUS: f64 = 10.005;
        const DIP_CTRL_RADIUS: f64 = 9.75;
        const DIST_ROUNDING: f64 = 1e-6;
        const PARAM_ROUNDING: f64 = 1e-6;

        let mut pts = Vec::with_capacity(2 * SEGMENTS + 1);
        let mut knots = vec![0., 0., 0.];
        for i in 0..SEGMENTS {
            let a0 = core::f64::consts::TAU * i as f64 / SEGMENTS as f64;
            let a1 = core::f64::consts::TAU * (i as f64 + 1.) / SEGMENTS as f64;
            let am = core::f64::consts::TAU * (i as f64 + 0.5) / SEGMENTS as f64;
            let (s0, c0) = golf_spaces::real::sin_cos(a0);
            let (s1, c1) = golf_spaces::real::sin_cos(a1);
            let (sm, cm) = golf_spaces::real::sin_cos(am);
            let r0 = if i == TARGET_SEG || i == TARGET_SEG + 1 {
                DIP_END_RADIUS
            } else {
                OUTER_RADIUS
            };
            let r1 = if i + 1 == TARGET_SEG || i + 1 == TARGET_SEG + 1 {
                DIP_END_RADIUS
            } else {
                OUTER_RADIUS
            };
            let p0 = Point2::new(r0 * c0, r0 * s0);
            let p1 = Point2::new(r1 * c1, r1 * s1);
            let p_mid = if i == TARGET_SEG {
                Point2::new(DIP_CTRL_RADIUS * cm, DIP_CTRL_RADIUS * sm)
            } else {
                p0.midpoint(p1)
            };
            pts.push(p0);
            pts.push(p_mid);
            if i > 0 {
                knots.push(i as f64);
                knots.push(i as f64);
            }
        }
        pts.push(pts[0]);
        knots.extend([SEGMENTS as f64; 3]);
        let raw = crate::nurbs::NurbsCurve::new(
            crate::nurbs::KnotVector::new(knots, 2, false).expect("valid quadratic knots"),
            pts,
            None,
        )
        .expect("valid coiled quadratic nurbs");
        let indexed = IndexedCurve::new(raw);
        let expected_t = TARGET_SEG as f64 + 0.5;
        let expected_dist = indexed.curve().point(expected_t).length();
        // Verify the target span's chord ranks behind >8 outer leaves.
        let leaves = indexed.hierarchy().leaves();
        let target_chord = leaves
            .iter()
            .filter(|l| l.domain.0 >= TARGET_SEG as f64 && l.domain.1 <= (TARGET_SEG + 1) as f64)
            .map(|l| golf_spaces::segment_distance(&l.ends, Point2::ZERO))
            .fold(f64::INFINITY, f64::min);
        let closer_chords = leaves
            .iter()
            .filter(|l| golf_spaces::segment_distance(&l.ends, Point2::ZERO) < target_chord)
            .count();
        assert!(
            closer_chords > 8,
            "expected >8 closer chords, got {closer_chords}"
        );

        let found = project_nurbs(&indexed, &Point2::ZERO, None, 1e-7);
        assert!(
            (found.distance - expected_dist).abs() <= DIST_ROUNDING,
            "expected global minimum {expected_dist}, got {found:?}"
        );
        assert!(
            (found.t - expected_t).abs() <= PARAM_ROUNDING,
            "expected t {expected_t}, got {found:?}"
        );
    }
}
