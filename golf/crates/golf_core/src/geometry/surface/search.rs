/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Searching a surface through its hierarchy for the nearest point to a point: for a NURBS, until
//! no leaf or part of one could hold a point nearer by more than the tolerance; for a loft, sweep
//! or offset, from each leaf that could still hold a nearer point.

use std::collections::BinaryHeap;

use golf_spaces::Coords;
use golf_spaces::Matrix2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::rounding;

use super::NurbsSurface;
use super::Surface;
use super::SurfaceHierarchy;
use super::cells::CellSurface;
use crate::geometry::ProjectError;
use crate::geometry::UVmm;
use crate::geometry::coords::periodic_gap;
use crate::nurbs::Ending;
use crate::nurbs::LeafNet;
use crate::nurbs::ProjectionRequest;
use crate::nurbs::ProjectionStop;
use crate::nurbs::SplineSurface;
use crate::nurbs::SurfaceProjection;
use crate::nurbs::settles_within;

/// How far a point near `p` can be out from rounding alone, in multiples of [`f64::EPSILON`] times
/// its largest coordinate.
const ROUNDINGS: f64 = 8.;
/// The most bisections of a NURBS leaf in the search for the nearest point.
const MAX_DEPTH: usize = 60;
/// How close to a crease, as a fraction of the knot span beside it, a search may end and be tried
/// again along the crease.
const NEAR_A_CREASE: f64 = 1e-2;
/// Steps refining a projection onto a loft, sweep or offset.
const PROJECT_STEPS: usize = 60;
/// Halvings of a step that does not bring the point nearer.
const STEP_HALVINGS: usize = 30;
/// The step, as a share of the parameters' size, below which a projection has settled.
const SETTLED: f64 = 1e-15;
/// The step, as a share of the parameters' size, below which the change in distance it makes is
/// lost to rounding, so that a step that does not bring the point nearer is not halved.
const UNHALVED: f64 = 1e-12;
/// The share of the surface's size by which a leaf must be able to come nearer than the best point
/// found to be searched from.
const NEARER_SHARE: f64 = 1e-12;

/// The most parts of a NURBS surface, its leaves and the halves cut from them, that one search for
/// the nearest point examines by default before it fails with [`ProjectError::SearchLimit`].
///
/// A part takes a few microseconds, so a search fails in under a second. Searches on real parts
/// examine a few hundred parts at most; one that needs more is on a surface far larger than the
/// tolerance it is searched to, and could otherwise run for hours.
pub const SEARCH_LIMIT: usize = 100_000;

impl NurbsSurface {
    /// Whether the bounded search used by [`Surface::comes_within`] rules out every
    /// point within `distance` of `p`. A point in range, an inconclusive search or an
    /// invalid query all leave the surface eligible for projection.
    pub fn excludes_ball(&self, p: &Point3, distance: f64) -> bool {
        p.is_finite()
            && distance.is_finite()
            && distance >= 0.
            && nurbs_comes_within(self, p, distance) == Some(false)
    }
}

impl Surface {
    /// Whether some point of the surface is within `distance` of `p`: `true` where a point within
    /// it is found, and `false` where the leaves of a hierarchy with proven bounds show none could
    /// be or the projection search finds no point within it.
    pub fn comes_within(&self, p: &Point3, distance: f64) -> bool {
        if !p.is_finite() || distance.is_nan() || distance < 0. {
            return false;
        }
        let request = ProjectionRequest::Distance(distance);
        let from_leaves = match self {
            Surface::Nurbs(s) => nurbs_comes_within(s, p, distance),
            Surface::Loft(s) => from_leaves(s.hierarchy(), p, distance, |seed| {
                descend_with(s.as_ref(), p, UVmm(seed), Some(request)).map(|(d, _)| d)
            }),
            Surface::Sweep(s) => from_leaves(s.hierarchy(), p, distance, |seed| {
                descend_with(s.as_ref(), p, UVmm(seed), Some(request)).map(|(d, _)| d)
            }),
            Surface::Helicoid(s) => from_leaves(s.hierarchy(), p, distance, |seed| {
                descend_with(s.as_ref(), p, UVmm(seed), Some(request)).map(|(d, _)| d)
            }),
            Surface::Offset(s) => from_leaves(s.hierarchy(), p, distance, |seed| {
                descend_with(s.as_ref(), p, UVmm(seed), Some(request)).map(|(d, _)| d)
            }),
            _ => None,
        };
        from_leaves.unwrap_or_else(|| {
            // A coarse search may stop just outside the threshold. Resolve the distance
            // comparison at rounding before rejecting the query.
            let need = rounding::of(distance.max(p.abs().max_element()));
            self.project_for(p, None, ProjectionRequest::Distance(need))
                .is_ok_and(|uv| (self.point(uv) - p).length() <= distance)
        })
    }
}

fn patch_boxes_outside(surface: &SplineSurface, p: &Point3, distance: f64, size: f64) -> bool {
    /// Maximum control points examined by the optional box rejection.
    const BOX_POINTS: usize = 1024;
    let mut remaining = BOX_POINTS;
    let degree_work = surface.u_knots().degree() + surface.v_knots().degree() + 2;
    let source_points = surface.homogeneous().len();
    let mut pending = surface
        .bezier_patches()
        .into_iter()
        .map(|patch| (patch, 0, 0))
        .collect::<Vec<_>>();
    while let Some((patch, axis, depth)) = pending.pop() {
        let Some(left) = remaining.checked_sub(patch.net.len()) else {
            return false;
        };
        remaining = left;
        if patch
            .net
            .iter()
            .any(|h| !(h.weight.is_finite() && h.weight > 0. && h.point().is_finite()))
        {
            return false;
        }
        let bounds = golf_bvh::Aabb::around(patch.net.iter().map(|h| h.point()));
        let reach = distance + rounding::over(degree_work * (source_points + depth + 1), size);
        if bounds.distance_squared(p) > reach * reach {
            continue;
        }
        let columns = patch.degrees[1] + 1;
        let a = patch.net[0].point();
        let b = patch.net[patch.net.len() - 1].point();
        let separated = [columns - 1, patch.net.len() - columns]
            .into_iter()
            .any(|k| {
                let c = patch.net[k].point();
                let Some(normal) = (b - a)
                    .cross(c - a)
                    .try_normalize_over(rounding::of_triangle([a, b, c]))
                else {
                    return false;
                };
                let direction = if (a - p).dot(normal) < 0. {
                    -normal
                } else {
                    normal
                };
                patch.beyond(p, direction, reach)
            });
        if separated {
            continue;
        }
        let (lo, hi) = [patch.u, patch.v][axis];
        let Some(halves) = patch.split(axis, lo + (hi - lo) / 2.) else {
            return false;
        };
        pending.extend(halves.into_iter().map(|part| (part, 1 - axis, depth + 1)));
    }
    true
}

/// Whether `surface` has any point within `distance` of `p`, pruning any leaf or bisected Bézier
/// sub-net whose lower bound exceeds `distance` (plus rounding) and stopping on the first witness.
/// Returns `None` only if the hierarchy is unproven, a sub-net hits `MAX_DEPTH` unresolved or the
/// search examines more than [`SEARCH_LIMIT`] parts.
fn nurbs_comes_within(surface: &NurbsSurface, p: &Point3, distance: f64) -> Option<bool> {
    if surface.built_hierarchy().is_none() {
        let bounds = surface.spline().control_box();
        let size = rounding::size_of([bounds.min, bounds.max, *p]);
        let slack = distance + ROUNDINGS * f64::EPSILON * size;
        if bounds.distance_squared(p) > slack * slack {
            return Some(false);
        }
        let (corner, _) = surface.spline().domain();
        if (surface.spline().point(corner) - p).length() <= distance {
            return Some(true);
        }
        if patch_boxes_outside(surface.spline(), p, distance, size) {
            return Some(false);
        }
    }
    let hierarchy = surface.hierarchy();
    if !hierarchy.proven() {
        return None;
    }
    let size = hierarchy.aabb();
    let largest = [
        p.abs().max_element(),
        size.min.abs().max_element(),
        size.max.abs().max_element(),
    ]
    .into_iter()
    .fold(0., f64::max);
    let slack = distance + ROUNDINGS * f64::EPSILON * largest;
    let within = hierarchy.within(p, slack);
    if within.is_empty() {
        return Some(false);
    }
    let rule = ProjectionStop::Requested(ProjectionRequest::Distance(distance));
    let mut queue = within
        .into_iter()
        .map(|(at, nearest_possible)| Candidate {
            nearest_possible,
            part: Unsplit::Leaf(at),
            depth: 0,
            searched: false,
        })
        .collect::<BinaryHeap<_>>();
    let mut best: Option<SurfaceProjection> = None;
    let mut unresolved = false;
    let mut examined = 0;
    while let Some(candidate) = queue.pop() {
        if candidate.nearest_possible > slack {
            break;
        }
        examined += 1;
        if examined > SEARCH_LIMIT {
            return None;
        }
        let part = match candidate.part {
            Unsplit::Leaf(at) => match hierarchy.net(at) {
                Some(net) => net,
                None => {
                    unresolved = true;
                    continue;
                }
            },
            Unsplit::Part(part) => part,
        };
        if let Some(b) = best {
            let way =
                (b.point - *p).try_normalize_over(rounding::of(rounding::size_of([b.point, *p])));
            if way.is_some_and(|w| part.beyond(p, w, slack)) || part.outside(p, slack, b.uv) {
                continue;
            }
        }
        if let Some(seed) = part.leaf.seed(p, |_| true) {
            if (surface.spline().point(seed) - p).length() <= distance {
                return Some(true);
            }
            let found = newton(surface, p, seed, rule);
            if found.distance <= distance {
                return Some(true);
            }
            best = Some(best.map_or(found, |b| b.nearer(found)));
            let way = (found.point - *p)
                .try_normalize_over(rounding::of(rounding::size_of([found.point, *p])));
            if way.is_some_and(|w| part.beyond(p, w, slack)) || part.outside(p, slack, found.uv) {
                continue;
            }
        }
        if candidate.depth == MAX_DEPTH {
            unresolved = true;
            continue;
        }
        queue.extend(part.bisected().into_iter().filter_map(|half| {
            let nearest_possible = half.leaf.nearest_possible(p);
            (nearest_possible <= slack).then_some(Candidate {
                nearest_possible,
                part: Unsplit::Part(half),
                depth: candidate.depth + 1,
                searched: false,
            })
        }));
    }
    (!unresolved).then_some(false)
}

/// Whether some point of a surface is within `distance` of `p`, from `hierarchy`, the surface's:
/// `false` where its bounds are proven and no leaf could hold one, allowing for rounding; `true`
/// where `reach` from the seed of the nearest candidate leaf is within `distance`; `None`
/// otherwise, letting [`Surface::comes_within`] run the complete branch-and-bound search.
fn from_leaves(
    hierarchy: &SurfaceHierarchy,
    p: &Point3,
    distance: f64,
    reach: impl Fn(Point2) -> Option<f64>,
) -> Option<bool> {
    let size = hierarchy.aabb();
    let largest = [
        p.abs().max_element(),
        size.min.abs().max_element(),
        size.max.abs().max_element(),
    ]
    .into_iter()
    .fold(0., f64::max);
    let slack = distance + ROUNDINGS * f64::EPSILON * largest;
    let within = hierarchy.within(p, slack);
    if within.is_empty() && hierarchy.proven() {
        return Some(false);
    }
    let &(k, _) = within
        .iter()
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))?;
    hierarchy
        .leaf(k)
        .seed(p, |_| true)
        .and_then(reach)
        .is_some_and(|d| d <= distance)
        .then_some(true)
}

/// The nearest point of `surface` to `p`, searched for from each leaf of its hierarchy that could
/// hold it, to the larger of `tolerance` and the surface's own.
///
/// Where that finishes on a degenerate edge short of `p`, searches again from seeds off the edge
/// and takes the nearer.
pub(super) fn nurbs_nearest(
    surface: &NurbsSurface,
    p: &Point3,
    tolerance: f64,
    limit: usize,
) -> Result<SurfaceProjection, ProjectError> {
    nearest_with_stop(
        surface,
        p,
        ProjectionStop::Stored(tolerance.max(surface.tolerance())),
        limit,
    )
}

/// Fails where a search examines more than `limit` parts of the surface.
pub(super) fn nearest_with_stop(
    surface: &NurbsSurface,
    p: &Point3,
    rule: ProjectionStop,
    limit: usize,
) -> Result<SurfaceProjection, ProjectError> {
    let mut best = nearest_found(surface, p, rule, limit)?;
    // A foot or a parameter is unresolved where another leaf holds a point as near within
    // rounding that answers differently.
    if one_answer(rule) && best.ending.settled() && rivalled(surface, p, &best, rule, false) {
        best.ending = Ending::Unsettled;
    }
    Ok(best)
}

/// The nearer of `hinted`, a projection of `p` from a hint, and the nearest point found from the
/// hierarchy. A foot or a parameter is unresolved where the two, or the nearer and a point of
/// another leaf, are as near within rounding and answer differently: the hint does not choose
/// between them.
pub(super) fn nearest_with_hinted(
    surface: &NurbsSurface,
    p: &Point3,
    hinted: SurfaceProjection,
    rule: ProjectionStop,
    limit: usize,
) -> Result<SurfaceProjection, ProjectError> {
    let found = nearest_found(surface, p, rule, limit)?;
    let mut best = hinted.nearer(found);
    if one_answer(rule)
        && best.ending.settled()
        && (competes(surface, p, rule, &hinted, &found) || rivalled(surface, p, &best, rule, false))
    {
        best.ending = Ending::Unsettled;
    }
    Ok(best)
}

/// The nearest point to `p` found from the hierarchy, before other leaves are checked for a rival.
fn nearest_found(
    surface: &NurbsSurface,
    p: &Point3,
    rule: ProjectionStop,
    limit: usize,
) -> Result<SurfaceProjection, ProjectError> {
    let edges = *surface.degenerate_edges();
    let tolerance = match rule {
        ProjectionStop::Stored(tol) => tol,
        _ => rule.search_slack(p.abs().max_element()),
    };
    let hierarchy = surface.hierarchy();
    let first = search(surface, hierarchy, p, |_| true, rule, None, limit)?.unwrap_or_else(|| {
        let (min, max) = surface.spline().domain();
        newton(surface, p, min.midpoint(max), rule)
    });
    let (min, max) = surface.spline().domain();
    let on_a_bound = (0..2).any(|k| first.uv[k] == min[k] || first.uv[k] == max[k]);
    let best = match !on_a_bound || first.distance < tolerance || !edges.contains(first.uv) {
        true => first,
        false => match search(
            surface,
            hierarchy,
            p,
            |uv| !edges.contains(uv),
            rule,
            Some(first),
            limit,
        )? {
            Some(second) => first.nearer(second),
            None => first,
        },
    };
    Ok(along_creases(surface, p, best, rule))
}

/// `best`, or the nearest point along a crease beside it where that is nearer.
///
/// A knot of multiplicity equal to the degree is a crease, where the derivative across it jumps. A
/// search that ends against one keeps stepping across it and back, short of a nearest point that
/// lies on it.
fn along_creases(
    surface: &NurbsSurface,
    p: &Point3,
    best: SurfaceProjection,
    rule: ProjectionStop,
) -> SurfaceProjection {
    if matches!(rule, ProjectionStop::Stored(tol) if best.distance < settles_within(p, tol)) {
        return best;
    }
    let (min, max) = surface.spline().domain();
    [surface.spline().u_knots(), surface.spline().v_knots()]
        .into_iter()
        .enumerate()
        .flat_map(|(axis, knots)| {
            knots
                .creases_beside(best.uv[axis])
                .map(move |(crease, width)| (axis, crease, width))
        })
        .filter(|&(axis, crease, width)| {
            // The start of a closed domain is also its end.
            let gap = match crease == min[axis] {
                true => (best.uv[axis] - min[axis]).min(max[axis] - best.uv[axis]),
                false => (best.uv[axis] - crease).abs(),
            };
            gap <= NEAR_A_CREASE * width
        })
        .fold(best, |best, (axis, crease, width)| {
            let mut on = best.uv;
            on[axis] = crease;
            let mut pinned = [false; 2];
            pinned[axis] = true;
            // Along the crease, and from just either side of it.
            let either_side = [-1., 1.].map(|side| {
                let mut seed = on;
                seed[axis] += side * NEAR_A_CREASE * width;
                newton(surface, p, surface.spline().constrain(seed), rule)
            });
            std::iter::once(surface.spline().newton_with(
                p,
                on,
                pinned,
                surface.degenerate_edges(),
                rule,
            ))
            .chain(either_side)
            .fold(best, SurfaceProjection::nearer)
        })
}

/// The nearest point to `p` that Newton steps from `hint` reach, to the larger of `tolerance` and
/// the surface's own: `Ok` where no leaf of the surface's hierarchy could hold a point nearer by
/// more than the tolerance, `Err` where another could.
pub(super) fn nurbs_near(
    surface: &NurbsSurface,
    p: &Point3,
    hint: Point2,
    tolerance: f64,
) -> Result<SurfaceProjection, SurfaceProjection> {
    let tolerance = tolerance.max(surface.tolerance());
    near_with_stop(surface, p, hint, ProjectionStop::Stored(tolerance))
}

pub(super) fn near_with_stop(
    surface: &NurbsSurface,
    p: &Point3,
    hint: Point2,
    rule: ProjectionStop,
) -> Result<SurfaceProjection, SurfaceProjection> {
    let tolerance = match rule {
        ProjectionStop::Stored(tol) => tol,
        _ => rule.search_slack(p.abs().max_element()),
    };
    let hinted = newton(surface, p, surface.spline().constrain(hint), rule);
    let alone = match one_answer(rule) {
        false => {
            (matches!(rule, ProjectionStop::Stored(_)) && hinted.distance < tolerance)
                || (hinted.ending == Ending::Minimum
                    && !surface.hierarchy().could_be_nearer(
                        p,
                        hinted.distance - tolerance,
                        hinted.uv,
                    ))
        }
        true => {
            (hinted.ending == Ending::Minimum || certified_leaf_minimum(surface, p, &hinted))
                && !rivalled(surface, p, &hinted, rule, true)
        }
    };
    match alone {
        true => Ok(hinted),
        false => stored_boundary_minimum(surface, p, hinted, rule).ok_or(hinted),
    }
}

fn stored_boundary_minimum(
    surface: &NurbsSurface,
    p: &Point3,
    found: SurfaceProjection,
    rule: ProjectionStop,
) -> Option<SurfaceProjection> {
    let ProjectionStop::Stored(tolerance) = rule else {
        return None;
    };
    if found.ending != Ending::Held {
        return None;
    }
    // The stored normal-angle stop does not bound the remaining foot correction.
    let refined = newton(
        surface,
        p,
        found.uv,
        ProjectionStop::Requested(ProjectionRequest::Foot(tolerance)),
    );
    (certified_leaf_minimum(surface, p, &refined)
        && !surface
            .hierarchy()
            .could_be_nearer(p, refined.distance - tolerance, refined.uv))
    .then_some(refined)
}

fn certified_leaf_minimum(surface: &NurbsSurface, p: &Point3, found: &SurfaceProjection) -> bool {
    if !found.ending.settled()
        || surface.spline().u_knots().is_closed()
        || surface.spline().v_knots().is_closed()
    {
        return false;
    }
    let (min, max) = surface.spline().domain();
    if found.ending == Ending::Held
        && !(0..2).any(|axis| found.uv[axis] == min[axis] || found.uv[axis] == max[axis])
    {
        return false;
    }
    if [surface.spline().u_knots(), surface.spline().v_knots()]
        .into_iter()
        .enumerate()
        .any(|(axis, knots)| knots.creases().contains(&found.uv[axis]))
    {
        return false;
    }
    let hierarchy = surface.hierarchy();
    let holds = |leaf: &crate::nurbs::QuadLeaf| {
        (0..2).all(|axis| leaf.lo[axis] <= found.uv[axis] && found.uv[axis] <= leaf.hi[axis])
    };
    let mut held = false;
    (0..hierarchy.len())
        .filter(|&k| holds(&hierarchy.leaf(k)))
        .all(|k| {
            held = true;
            hierarchy
                .net(k)
                .is_some_and(|net| net.distance_strictly_convex(p, found.distance))
        })
        && held
}

/// Whether `rule` asks for one point: a foot or a parameter. A distance is answered by any point
/// as near as the nearest, and a stored tolerance by any within it.
fn one_answer(rule: ProjectionStop) -> bool {
    matches!(
        rule,
        ProjectionStop::Requested(ProjectionRequest::Foot(_) | ProjectionRequest::Parameter(_))
    )
}

fn cmp_index_dist(a: &(usize, f64), b: &(usize, f64)) -> std::cmp::Ordering {
    a.1.total_cmp(&b.1).then(a.0.cmp(&b.0))
}

/// Whether a leaf not holding `best` holds a point nearer `p` by more than rounding, or one as
/// near within rounding that answers the request differently. Each leaf that could hold a point
/// as near is searched from its seed; one whose search does not settle counts where `unsettled`
/// says so. Two such points within one leaf are not told apart.
fn rivalled(
    surface: &NurbsSurface,
    p: &Point3,
    best: &SurfaceProjection,
    rule: ProjectionStop,
    unsettled: bool,
) -> bool {
    let slack = allowance(surface, p, rule);
    let hierarchy = surface.hierarchy();
    let mut leaves = hierarchy.within(p, best.distance + slack);
    leaves.sort_by(cmp_index_dist);
    leaves.into_iter().any(|(k, _)| {
        let leaf = hierarchy.leaf(k);
        let holds = (0..2).all(|i| leaf.lo[i] <= best.uv[i] && best.uv[i] <= leaf.hi[i]);
        if holds {
            return false;
        }
        let Some(seed) = leaf.seed(p, |_| true) else {
            return unsettled;
        };
        let found = newton(surface, p, seed, rule);
        match found.ending.settled() {
            false => unsettled,
            true => {
                found.distance < best.distance - slack || competes(surface, p, rule, best, &found)
            }
        }
    })
}

/// How far apart the distances of two points of `surface` from `p` can be from rounding alone,
/// for a requested rule; zero for a stored one.
fn allowance(surface: &NurbsSurface, p: &Point3, rule: ProjectionStop) -> f64 {
    let bounds = surface.hierarchy().aabb();
    rule.rounding_allowance([*p, bounds.min, bounds.max])
}

/// Whether `a` and `b`, settled projections of `p` whose distances cannot be told apart from
/// rounding, answer a requested foot or parameter differently, as
/// [`ProjectionRequest::answered_apart`] decides.
fn competes(
    surface: &NurbsSurface,
    p: &Point3,
    rule: ProjectionStop,
    a: &SurfaceProjection,
    b: &SurfaceProjection,
) -> bool {
    let ProjectionStop::Requested(request) = rule else {
        return false;
    };
    if !a.ending.settled()
        || !b.ending.settled()
        || (a.distance - b.distance).abs() > allowance(surface, p, rule)
    {
        return false;
    }
    let (min, max) = surface.spline().domain();
    let closed =
        [surface.spline().u_knots(), surface.spline().v_knots()].map(|knots| knots.is_closed());
    let step = [0, 1].map(|i| {
        let period = closed[i].then(|| max[i] - min[i]);
        periodic_gap(a.uv[i], b.uv[i], period)
    });
    request.answered_apart(
        (a.point - b.point).length(),
        Point2::from_array(step).length(),
    )
}

pub(super) fn newton(
    surface: &NurbsSurface,
    p: &Point3,
    seed: Point2,
    rule: ProjectionStop,
) -> SurfaceProjection {
    surface
        .spline()
        .newton_with(p, seed, [false; 2], surface.degenerate_edges(), rule)
}

/// A leaf or a part of one that could hold a point nearer than the best found so far.
struct Candidate {
    nearest_possible: f64,
    part: Unsplit,
    /// How many times the leaf was bisected to give the part.
    depth: usize,
    /// Whether a search from the part's seed has been made.
    searched: bool,
}

/// A leaf, whose Bézier net is only copied where it is cut, or a part of one.
enum Unsplit {
    Leaf(usize),
    Part(LeafNet),
}

/// Candidates come out of the queue nearest first.
impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.nearest_possible.total_cmp(&self.nearest_possible)
    }
}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Candidate {}

/// The nearest of `incumbent` and points found from seeds `keep` allows, to `rule`'s stop. Fails
/// where that examines more than `limit` parts of the surface.
fn search(
    surface: &NurbsSurface,
    hierarchy: &SurfaceHierarchy,
    p: &Point3,
    keep: impl Fn(Point2) -> bool,
    rule: ProjectionStop,
    incumbent: Option<SurfaceProjection>,
    limit: usize,
) -> Result<Option<SurfaceProjection>, ProjectError> {
    if !p.is_finite() {
        return Ok(None);
    }
    // Newton's point from `seed`, or the seed itself where Newton moved away from `p`: a point of
    // the surface at a known distance bounds the search however Newton ended.
    let from_seed = |seed: Point2| {
        let found = newton(surface, p, seed, rule);
        let point = surface.spline().point(seed);
        let at_seed = SurfaceProjection {
            uv: seed,
            point,
            distance: (point - p).length(),
            ending: Ending::Unsettled,
        };
        found.nearer(at_seed)
    };
    let first = hierarchy.first(p, &keep);
    let mut best = first.map(|(_, seed)| from_seed(seed));
    if let Some(incumbent) = incumbent {
        best = Some(best.map_or(incumbent, |best| best.nearer(incumbent)));
    }
    if best.is_some_and(|found| {
        matches!(rule, ProjectionStop::Stored(tol) if found.distance < settles_within(p, tol))
    }) {
        return Ok(best);
    }
    if one_answer(rule)
        && best.is_some_and(|found| {
            certified_leaf_minimum(surface, p, &found) && !rivalled(surface, p, &found, rule, true)
        })
    {
        return Ok(best);
    }
    if let Some(found) = best.and_then(|found| stored_boundary_minimum(surface, p, found, rule)) {
        return Ok(Some(found));
    }
    let slack = rule.search_slack(p.abs().max_element());
    let reach =
        |best: Option<SurfaceProjection>| best.map_or(f64::INFINITY, |b| b.distance - slack);
    let mut queue = hierarchy
        .within(p, reach(best))
        .into_iter()
        .map(|(at, nearest_possible)| Candidate {
            nearest_possible,
            part: Unsplit::Leaf(at),
            depth: 0,
            searched: first.is_some_and(|(leaf, _)| leaf == at),
        })
        .collect::<BinaryHeap<_>>();
    let mut examined = 0;
    while let Some(candidate) = queue.pop() {
        if candidate.nearest_possible >= reach(best) || reach(best) <= 0. {
            break;
        }
        examined += 1;
        if examined > limit {
            return Err(ProjectError::SearchLimit(limit));
        }
        let part = match candidate.part {
            Unsplit::Leaf(at) => match hierarchy.net(at) {
                Some(net) => net,
                None => continue,
            },
            Unsplit::Part(part) => part,
        };
        // Beyond the plane through the best point square to the way to it, or, where the part
        // curves away from `p`, beyond its tangent plane near the best point.
        let toward_best = best.and_then(|best| {
            let way = best.point - *p;
            way.try_normalize_over(rounding::of(rounding::size_of([best.point, *p])))
        });
        if let Some(best) = best
            && (toward_best.is_some_and(|way| part.beyond(p, way, reach(Some(best))))
                || part.outside(p, reach(Some(best)), best.uv))
        {
            continue;
        }
        // A Newton search only from a seed nearer than the best so far: a nearer point elsewhere
        // in the part is found by cutting it finer.
        if let Some(seed) = part.leaf.seed(p, &keep).filter(|_| !candidate.searched)
            && best.is_none_or(|best| (surface.spline().point(seed) - p).length() < best.distance)
        {
            let found = from_seed(seed);
            best = Some(best.map_or(found, |best| best.nearer(found)));
        }
        if candidate.depth == MAX_DEPTH {
            continue;
        }
        queue.extend(part.bisected().into_iter().filter_map(|half| {
            let nearest_possible = half.leaf.nearest_possible(p);
            (nearest_possible < reach(best)).then_some(Candidate {
                nearest_possible,
                part: Unsplit::Part(half),
                depth: candidate.depth + 1,
                searched: false,
            })
        }));
    }
    Ok(best)
}

/// The nearest point to `p` inside the surface's rectangle, its `u` taken into the rectangle where
/// it goes round; [`Unsettled`](ProjectError::Unsettled) where Newton steps settle from no start.
/// Each leaf of `hierarchy`, the surface's, that could hold a nearer point is searched from one
/// start, so a second, nearer minimum inside a leaf may be missed.
pub(super) fn project_cells(
    surface: &impl CellSurface,
    hierarchy: &SurfaceHierarchy,
    p: &Point3,
    hint: Option<UVmm>,
) -> Result<UVmm, ProjectError> {
    project_cells_with(surface, hierarchy, p, hint, None)
}

pub(super) fn project_cells_with(
    surface: &impl CellSurface,
    hierarchy: &SurfaceHierarchy,
    p: &Point3,
    hint: Option<UVmm>,
    request: Option<ProjectionRequest>,
) -> Result<UVmm, ProjectError> {
    let nearer = |best: Option<(f64, UVmm)>, found: Option<(f64, UVmm)>| match (best, found) {
        (Some(b), Some(f)) if f.0 < b.0 => Some(f),
        (None, found) => found,
        (best, _) => best,
    };
    let from = |uv| descend_with(surface, p, uv, request);
    let mut best = hint.and_then(from);
    let first = match best {
        Some(_) => None,
        None => hierarchy.first(p, |_| true),
    };
    best = nearer(best, first.and_then(|(_, start)| from(UVmm(start))));
    let reach = best.map_or(f64::INFINITY, |(d, _)| d);
    let mut within = hierarchy.within(p, reach);
    within.sort_by(cmp_index_dist);
    let size = hierarchy.aabb();
    let slack = request.map_or_else(
        || NEARER_SHARE * (size.max - size.min).length(),
        |req| {
            ProjectionStop::Requested(req).search_slack(rounding::size_of([*p, size.min, size.max]))
        },
    );
    for (k, below) in within
        .into_iter()
        .filter(|&(k, _)| first.is_none_or(|(f, _)| f != k))
    {
        if best.is_some_and(|(d, _)| below >= d - slack) {
            break;
        }
        let start = hierarchy.leaf(k).seed(p, |_| true);
        best = nearer(best, start.and_then(|s| from(UVmm(s))));
    }
    best.map(|(_, uv)| wrapped(surface, uv))
        .ok_or(ProjectError::Unsettled)
}

/// The point Newton steps from `hint` settle on, as [`project_cells`] gives it but without looking
/// at other leaves, so that it need not be the nearest of all; [`project_cells`] where they do not
/// settle.
pub(super) fn refine_cells(
    surface: &impl CellSurface,
    hierarchy: &SurfaceHierarchy,
    p: &Point3,
    hint: UVmm,
) -> Result<UVmm, ProjectError> {
    match descend(surface, p, hint) {
        Some((_, uv)) => Ok(wrapped(surface, uv)),
        None => project_cells(surface, hierarchy, p, Some(hint)),
    }
}

/// `uv` with its `u` taken into the surface's rectangle where it goes round.
fn wrapped(surface: &impl CellSurface, uv: UVmm) -> UVmm {
    let [lo, hi] = surface.rectangle();
    match surface.closed_u() {
        true => UVmm::new(
            lo.u() + (uv.u() - lo.u()).rem_euclid(hi.u() - lo.u()),
            uv.v(),
        ),
        false => uv,
    }
}

/// The point Newton steps from `start` settle on, inside the surface's rectangle, but round `u`
/// where it is closed, and its distance from `p`; `None` where they do not settle.
fn descend(surface: &impl CellSurface, p: &Point3, start: UVmm) -> Option<(f64, UVmm)> {
    descend_with(surface, p, start, None)
}

fn descend_with(
    surface: &impl CellSurface,
    p: &Point3,
    start: UVmm,
    request: Option<ProjectionRequest>,
) -> Option<(f64, UVmm)> {
    let [lo, hi] = surface.rectangle();
    let closed = surface.closed_u();
    let size = (hi.u() - lo.u()) + (hi.v() - lo.v());
    let inside = |u: f64, v: f64| {
        let u = match closed {
            true => u,
            false => u.clamp(lo.u(), hi.u()),
        };
        (u, v.clamp(lo.v(), hi.v()))
    };
    let distance = |u: f64, v: f64| (surface.point(UVmm::new(u, v)) - p).length_squared();
    let (mut u, mut v) = inside(start.u(), start.v());
    let mut here = distance(u, v);
    if !here.is_finite() {
        return None;
    }
    for _ in 0..PROJECT_STEPS {
        let (at, [su, sv], [suu, suv, svv]) = surface.second_derivatives(UVmm::new(u, v));
        let r = at - p;
        let (gu, gv) = (su.dot(r), sv.dot(r));
        // Newton on half the squared distance where its second derivatives make a minimum;
        // otherwise Gauss-Newton, which always descends.
        let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let newton = (a + r.dot(suu), b + r.dot(suv), c + r.dot(svv));
        let solve = |(a, b, c): (f64, f64, f64)| {
            if request.is_none() {
                let det = a * c - b * b;
                return (a > 0. && det > f64::MIN_POSITIVE)
                    .then(|| ((-c * gu + b * gv) / det, (b * gu - a * gv) / det));
            };
            let matrix = Matrix2::from_cols_array(&[a, b, b, c]);
            let det = matrix.determinant();
            if !(a > 0. && det > 0.) {
                return None;
            }
            let (du, dv) = ((-c * gu + b * gv) / det, (b * gu - a * gv) / det);
            let length = du.abs() + dv.abs();
            // With `a` and the determinant positive, so is `c`. Scaled to a unit diagonal, `u` and
            // `v` of different scales are not taken for a poorly conditioned system.
            let off = b / (a * c).sqrt();
            let unit = Matrix2::from_cols_array(&[1., off, off, 1.]);
            let error = rounding::solution_error(rounding::condition2(unit), length);
            // Each intermediate step of a request must have a useful direction. Its last
            // correction must resolve the parameter change used to stop the iteration.
            (error.is_finite() && error <= rounding::stop(length, size)).then_some((du, dv))
        };
        let full_step = solve(newton);
        // Without a request no step is taken where neither system can be solved, so the point
        // reached is returned.
        let (mut du, mut dv) = match (full_step.or_else(|| solve((a, b, c))), request) {
            (Some(step), _) => step,
            (None, None) => (0., 0.),
            (None, Some(_)) => return None,
        };
        // The gradient is known only to within the rounding of the points it is measured
        // between, as the request's ending takes them. Within that of zero, it leaves no edge.
        let size_here = rounding::size_of([at, *p]);
        let point_rounding = rounding::floor(size_here);
        let (eu, ev) = (su.length() * point_rounding, sv.length() * point_rounding);
        let leaves_u = (u <= lo.u() && gu < -eu) || (u >= hi.u() && gu > eu);
        let leaves_v = (v <= lo.v() && gv < -ev) || (v >= hi.v() && gv > ev);
        // Along an edge the step is in the other parameter alone. At a corner, it is along an
        // edge the gradient points into the rectangle from.
        let mut at_v_edge = (v <= lo.v() && dv < 0.) || (v >= hi.v() && dv > 0.);
        let mut at_u_edge = !closed && ((u <= lo.u() && du < 0.) || (u >= hi.u() && du > 0.));
        if at_u_edge && at_v_edge {
            if leaves_u {
                at_u_edge = false;
            } else if leaves_v {
                at_v_edge = false;
            }
        }
        let along = |g: f64, newton: f64, gauss: f64| match (newton > 0., gauss > 0.) {
            (true, _) => -g / newton,
            (false, true) => -g / gauss,
            (false, false) => 0.,
        };
        if at_v_edge {
            (du, dv) = (along(gu, newton.0, a), 0.);
        }
        if at_u_edge {
            (du, dv) = (
                0.,
                if at_v_edge {
                    0.
                } else {
                    along(gv, newton.2, c)
                },
            );
        }
        if let Some(request) = request
            && full_step.is_some()
            && !(at_u_edge && leaves_u)
            && !(at_v_edge && leaves_v)
        {
            let (a, b, c) = newton;
            let rest = request.surface_ending(
                Point2::new(du, dv),
                Matrix2::from_cols_array(&[a, b, b, c]),
                [su, sv],
                [at_u_edge, at_v_edge],
                r,
                [size_here, rounding::size_of([lo.0, hi.0])],
            );
            if let Some(ending) = rest {
                return ending.settled().then(|| (here.sqrt(), UVmm::new(u, v)));
            }
        }
        let halvings = match du.abs() + dv.abs() <= UNHALVED * size {
            true => 1,
            false => STEP_HALVINGS,
        };
        let mut moved = None;
        for _ in 0..halvings {
            let (nu, nv) = inside(u + du, v + dv);
            let there = distance(nu, nv);
            if there <= here {
                moved = Some((nu, nv, there));
                break;
            }
            (du, dv) = (du / 2., dv / 2.);
        }
        let Some((nu, nv, there)) = moved else {
            return request.is_none().then_some((here.sqrt(), UVmm::new(u, v)));
        };
        let step = (nu - u).abs() + (nv - v).abs();
        (u, v, here) = (nu, nv, there);
        if request.is_none() && step <= SETTLED * size {
            return Some((here.sqrt(), UVmm::new(u, v)));
        }
        if step == 0. {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Curve;
    use crate::geometry::Line;
    use crate::geometry::Loft;
    use crate::geometry::LoftSection;

    #[test]
    fn a_held_boundary_projection_uses_a_convexity_certificate() {
        const NEED: f64 = 1e-8;
        for shift in [Point3::ZERO, Point3::splat(1e6)] {
            let surface = NurbsSurface::new(
                crate::nurbs::SplineSurface::new(
                    crate::nurbs::KnotVector::bezier(1).expect("linear u knots"),
                    crate::nurbs::KnotVector::bezier(1).expect("linear v knots"),
                    [Point3::ZERO, Point3::Y, Point3::X, Point3::new(1., 1., 0.2)]
                        .map(|p| p + shift)
                        .to_vec(),
                    None,
                )
                .expect("a regular bilinear patch"),
            );
            for (expected, outward) in [
                (Point2::new(0., 0.4), -Point3::X),
                (Point2::new(1., 0.4), Point3::X),
                (Point2::new(0.4, 0.), -Point3::Y),
                (Point2::new(0.4, 1.), Point3::Y),
                (Point2::ZERO, -Point3::X - Point3::Y),
                (Point2::ONE, Point3::X + Point3::Y),
            ] {
                let point = surface.spline().point(expected);
                let query = point + 1e-3 * outward;
                let need = NEED.max(rounding::of(rounding::size_of([point, query])));
                for request in [
                    ProjectionRequest::Foot(need),
                    ProjectionRequest::Parameter(need),
                ] {
                    let rule = ProjectionStop::Requested(request);
                    let hinted = near_with_stop(&surface, &query, expected, rule)
                        .expect("a convex constrained minimum is certified");
                    assert_eq!(hinted.ending, Ending::Held);
                    let global = nearest_with_stop(&surface, &query, rule, SEARCH_LIMIT)
                        .expect("the search ends within its limit");
                    assert!((hinted.point - point).length() <= need);
                    assert!((hinted.point - global.point).length() <= need);
                    assert!((hinted.uv - global.uv).length() <= need);
                }
                let found =
                    near_with_stop(&surface, &query, expected, ProjectionStop::Stored(need))
                        .expect("a stored boundary projection is refined and certified");
                assert!((found.point - point).length() <= need);
            }
        }
    }

    #[test]
    fn a_stored_boundary_certificate_keeps_the_other_leaf_guard() {
        const NEED: f64 = 1e-8;
        let surface = NurbsSurface::new(
            crate::nurbs::SplineSurface::new(
                crate::nurbs::KnotVector::new(vec![0., 0., 1., 2., 2.], 1, false)
                    .expect("two linear spans"),
                crate::nurbs::KnotVector::bezier(1).expect("linear v"),
                [(-1., 0.), (0., -1.), (1., 1.)]
                    .into_iter()
                    .flat_map(|(x, z)| [0., 1.].map(|y| Point3::new(x, y, z)))
                    .collect(),
                None,
            )
            .expect("a folded sheet"),
        );
        let query = Point3::new(0., -0.01, 3.);
        let rule = ProjectionStop::Stored(NEED);
        let local = near_with_stop(&surface, &query, Point2::ZERO, rule)
            .expect_err("a different leaf can be nearer than the convex local boundary");
        assert_eq!(local.ending, Ending::Held);
        assert!(certified_leaf_minimum(&surface, &query, &local));
        let global = nearest_with_stop(&surface, &query, rule, SEARCH_LIMIT)
            .expect("the search ends within its limit");
        assert!((global.point - Point3::new(1., 0., 1.)).length() <= NEED);
    }

    #[test]
    fn equally_near_held_boundaries_leave_a_foot_or_parameter_unresolved() {
        const NEED: f64 = 1e-8;
        let points = [(-1., 1.), (0., -1.), (1., 1.)]
            .into_iter()
            .flat_map(|(x, z)| [0., 1.].map(|y| Point3::new(x, y, z)))
            .collect();
        let surface = NurbsSurface::new(
            crate::nurbs::SplineSurface::new(
                crate::nurbs::KnotVector::bezier(2).expect("quadratic u knots"),
                crate::nurbs::KnotVector::bezier(1).expect("linear v knots"),
                points,
                None,
            )
            .expect("a parabolic sheet"),
        );
        let query = Point3::new(0., -0.01, 2.);
        for request in [
            ProjectionRequest::Foot(NEED),
            ProjectionRequest::Parameter(NEED),
        ] {
            let rule = ProjectionStop::Requested(request);
            let local = near_with_stop(&surface, &query, Point2::ZERO, rule)
                .expect_err("the opposite boundary supplies a different nearest point");
            assert_eq!(local.ending, Ending::Held);
            assert_eq!(
                nearest_with_hinted(&surface, &query, local, rule, SEARCH_LIMIT)
                    .expect("the search ends within its limit")
                    .ending,
                Ending::Unsettled
            );
        }
    }

    #[test]
    fn a_positive_rational_patch_certifies_a_held_boundary_projection() {
        const NEED: f64 = 1e-8;
        let surface = NurbsSurface::new(
            crate::nurbs::SplineSurface::new(
                crate::nurbs::KnotVector::bezier(1).expect("linear u knots"),
                crate::nurbs::KnotVector::bezier(1).expect("linear v knots"),
                vec![Point3::ZERO, Point3::Y, Point3::X, Point3::X + Point3::Y],
                Some(vec![1., 1., 1.25, 1.25]),
            )
            .expect("a positive rational square"),
        );
        let expected = Point2::new(0., 0.4);
        let point = Point3::new(0., 0.4, 0.);
        let query = point - 1e-3 * Point3::X;
        for request in [
            ProjectionRequest::Foot(NEED),
            ProjectionRequest::Parameter(NEED),
        ] {
            let rule = ProjectionStop::Requested(request);
            let found = near_with_stop(&surface, &query, expected, rule)
                .expect("the rational clearance polynomial is strictly convex");
            assert_eq!(found.ending, Ending::Held);
            assert!((found.point - point).length() <= NEED);
            assert!((found.uv - expected).length() <= NEED);
            let global = nearest_with_stop(&surface, &query, rule, SEARCH_LIMIT)
                .expect("the search ends within its limit");
            assert!((found.point - global.point).length() <= NEED);
            assert!((found.uv - global.uv).length() <= NEED);
        }
    }

    #[test]
    fn an_interior_minimum_is_certified_against_its_whole_leaf() {
        const NEED: f64 = 1e-8;
        let surface = NurbsSurface::new(
            crate::nurbs::SplineSurface::new(
                crate::nurbs::KnotVector::bezier(1).expect("linear u knots"),
                crate::nurbs::KnotVector::bezier(1).expect("linear v knots"),
                vec![Point3::ZERO, Point3::Y, Point3::X, Point3::new(1., 1., 0.2)],
                None,
            )
            .expect("a bilinear patch"),
        );
        let expected = Point2::new(0.3, 0.4);
        let point = surface.spline().point(expected);
        let normal = Point3::new(-0.2 * expected.y, -0.2 * expected.x, 1.).normalize();
        let query = point + 1e-3 * normal;
        for request in [
            ProjectionRequest::Foot(NEED),
            ProjectionRequest::Parameter(NEED),
        ] {
            let rule = ProjectionStop::Requested(request);
            let local = newton(&surface, &query, expected, rule);
            assert_eq!(local.ending, Ending::Minimum);
            assert!(certified_leaf_minimum(&surface, &query, &local));
            let found = nearest_with_stop(&surface, &query, rule, SEARCH_LIMIT)
                .expect("the search ends within its limit");
            assert!((found.point - point).length() <= NEED);
            assert!((found.uv - expected).length() <= NEED);
        }
    }

    /// The loft between the unit line along x from `at` and the same line moved by `shift`, over
    /// `v`.
    fn ruled(at: Point3, shift: Point3, v: [f64; 2]) -> Loft {
        let section = |shift: Point3| {
            let (line, isometry) = Line::between(&shift, &(shift + Point3::X)).expect("unit line");
            LoftSection {
                curve: Curve::Line(line),
                isometry: golf_spaces::Rigid::new(isometry).expect("valid test placement"),
                range: (0., 1.),
            }
        };
        Loft::new(
            vec![section(at), section(at + shift)],
            v.to_vec(),
            1.,
            false,
            None,
        )
        .expect("distinct ruled sections")
    }

    #[test]
    fn a_flat_loft_resolves_only_well_conditioned_parameter_corrections() {
        // A thousandth of the need: the foot of a well conditioned correction is found far within it.
        const FOOT_ERROR: f64 = 1e-9;
        let project = |width: f64, request: Option<ProjectionRequest>| {
            let loft = ruled(Point3::ZERO, Point3::new(1., width, 0.), [0., 1.]);
            let foot = UVmm::new(0.25, 0.5);
            let query = loft.point(foot) + Point3::Z;
            descend_with(&loft, &query, UVmm::new(0.5, 0.25), request)
                .map(|(_, uv)| (loft.point(uv) - loft.point(foot)).length())
        };
        let foot = Some(ProjectionRequest::Foot(1e-6));
        assert!(project(1e-3, foot).is_some_and(|error| error <= FOOT_ERROR));
        assert_eq!(project(3e-8, foot), None);
        // The ordinary search, with no request, still gives the point it reaches.
        assert!(project(3e-8, None).is_some());
    }

    #[test]
    fn a_corner_newton_steps_out_of_is_left_along_an_edge_the_gradient_points_into() {
        const NEED: f64 = 1e-6;
        // `v` runs from `V`, where a step of rounding size is lost.
        const V: f64 = 1e6;
        // The side `u = 0` leans back from `at` over a query beyond it, so that from the corner
        // Newton steps out of both sides. The nearest point is `beyond` along the side `u = 0`:
        // within the rounding of the gradient, the corner is as near.
        let lean = Point3::new(-1., 1., 0.);
        for at in [Point3::ZERO, Point3::splat(1e6)] {
            let loft = ruled(at, lean, [V, V + 1.]);
            let corner = loft.rectangle()[0];
            for beyond in [f64::EPSILON, 1e-3] {
                let foot = at + beyond * lean;
                let query = foot - Point3::new(1., 1., 0.);
                for request in [
                    None,
                    Some(ProjectionRequest::Foot(NEED)),
                    Some(ProjectionRequest::Parameter(NEED)),
                ] {
                    let (_, uv) =
                        descend_with(&loft, &query, corner, request).expect("the search settles");
                    let error = (loft.point(uv) - foot).length();
                    assert!(error <= NEED, "{at} {beyond} {request:?}: {error}");
                }
            }
        }
    }

    /// A unit square whose `v` runs a hundred million across it: the correction is well
    /// conditioned once `u` and `v` are scaled alike.
    #[test]
    fn a_loft_whose_parameters_differ_in_scale_resolves_a_distance() {
        const HEIGHT: f64 = 1e8;
        const NEED: f64 = 1e-6;
        let loft = ruled(Point3::ZERO, Point3::Y, [0., HEIGHT]);
        let query = loft.point(UVmm::new(0.25, HEIGHT / 2.)) + Point3::Z;
        let (distance, _) = descend_with(
            &loft,
            &query,
            UVmm::new(0.5, HEIGHT / 4.),
            Some(ProjectionRequest::Distance(NEED)),
        )
        .expect("the distance is resolved");
        assert!((distance - 1.).abs() <= NEED, "{distance}");
    }

    #[test]
    fn coiled_loft_with_more_than_eight_equidistant_leaves_finds_global_minimum() {
        // 16-span C1-smooth closed quadratic B-spline lofted along Z: outer spans stay at control
        // radius 10.0 while span 12 is flanked by 10.9 control points (so its cell corners sit
        // farther from the axis than >8 outer cells) and pulls inward to 9.2 to hold the unique
        // global minimum.
        const SEGMENTS: usize = 16;
        const TARGET_SEG: usize = 12;
        const OUTER_RADIUS: f64 = 10.0;
        const FLANK_RADIUS: f64 = 10.9;
        const DIP_RADIUS: f64 = 9.2;
        const DIST_ROUNDING: f64 = 1e-5;

        let ring = |z: f64| {
            let mut pts: Vec<Point3> = (0..SEGMENTS)
                .map(|i| {
                    let a = core::f64::consts::TAU * i as f64 / SEGMENTS as f64;
                    let (s, c) = golf_spaces::real::sin_cos(a);
                    let r = if i == TARGET_SEG {
                        DIP_RADIUS
                    } else if i == TARGET_SEG - 1 || i == TARGET_SEG + 1 {
                        FLANK_RADIUS
                    } else {
                        OUTER_RADIUS
                    };
                    Point3::new(r * c, r * s, z)
                })
                .collect();
            pts.push(pts[0]);
            pts.push(pts[1]);
            let knots: Vec<f64> = (-2..=(SEGMENTS as isize + 2)).map(|k| k as f64).collect();
            let nurbs = crate::geometry::NurbsCurve::new(
                crate::nurbs::Spline::new(
                    crate::nurbs::KnotVector::new(knots, 2, true).expect("valid closed knots"),
                    pts,
                    None,
                )
                .expect("valid coiled ring nurbs"),
            )
            .expect("valid nurbs");
            let span = nurbs.span();
            LoftSection {
                curve: Curve::Nurbs(nurbs),
                isometry: golf_spaces::Rigid::IDENTITY,
                range: (0., span),
            }
        };
        let loft = Loft::new(vec![ring(0.), ring(2.)], vec![0., 2.], 1., true, None)
            .expect("valid coiled loft");
        let query = Point3::new(0., 0., 1.);
        let expected_dist = (0..256)
            .map(|k| (loft.point(UVmm::new(k as f64 / 256., 1.)) - query).length())
            .fold(f64::INFINITY, f64::min);
        let uv = project_cells(&loft, loft.hierarchy(), &query, None).expect("projected");
        let dist = (loft.point(uv) - query).length();
        assert!(
            (dist - expected_dist).abs() <= DIST_ROUNDING,
            "expected minimum distance {expected_dist}, got {dist} at {uv:?}"
        );
        let surf = Surface::Loft(Box::new(loft));
        assert!(surf.comes_within(&query, expected_dist + 0.05));
    }

    #[test]
    fn patch_boxes_exclude_the_axis_of_a_cylinder_without_a_hierarchy() {
        for offset in [Point3::ZERO, Point3::splat(1e6)] {
            let ring = [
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
            let surface = NurbsSurface::new(
                crate::nurbs::SplineSurface::new(
                    crate::nurbs::KnotVector::new(
                        vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.],
                        2,
                        false,
                    )
                    .expect("circle knots"),
                    crate::nurbs::KnotVector::bezier(1).expect("linear height"),
                    ring.into_iter()
                        .flat_map(|(x, y)| [0., 1.].map(move |z| offset + Point3::new(x, y, z)))
                        .collect(),
                    Some(
                        (0..9)
                            .flat_map(|k| {
                                [if k % 2 == 1 {
                                    core::f64::consts::FRAC_1_SQRT_2
                                } else {
                                    1.
                                }; 2]
                            })
                            .collect(),
                    ),
                )
                .expect("a unit cylinder"),
            );
            let point = offset + Point3::new(0., 0., 0.5);
            assert_eq!(nurbs_comes_within(&surface, &point, 0.5), Some(false));
            assert!(surface.built_hierarchy().is_none());
            assert_eq!(nurbs_comes_within(&surface, &point, 1.5), Some(true));
            assert!(surface.built_hierarchy().is_none());
            surface.hierarchy();
            assert_eq!(nurbs_comes_within(&surface, &point, 0.5), Some(false));
            assert_eq!(nurbs_comes_within(&surface, &point, 1.5), Some(true));
        }
    }

    #[test]
    fn rational_patch_boxes_keep_a_near_threshold_witness_after_decomposition() {
        const DEGREE: usize = crate::nurbs::MAX_DEGREE;
        for scale in [1., 100.] {
            for offset in [Point3::ZERO, Point3::splat(1e6)] {
                let surface = NurbsSurface::new(
                    crate::nurbs::SplineSurface::new(
                        crate::nurbs::KnotVector::new(
                            std::iter::repeat_n(0., DEGREE + 1)
                                .chain([0.25])
                                .chain(std::iter::repeat_n(1., DEGREE + 1))
                                .collect(),
                            DEGREE,
                            false,
                        )
                        .expect("a clamped high-degree basis with an interior knot"),
                        crate::nurbs::KnotVector::bezier(3).expect("a cubic basis"),
                        (0..DEGREE + 2)
                            .flat_map(|i| {
                                (0..4).map(move |j| {
                                    offset
                                        + Point3::new(
                                            i as f64 / (DEGREE + 1) as f64,
                                            j as f64 / 3.,
                                            0.,
                                        ) * scale
                                })
                            })
                            .collect(),
                        Some(
                            (0..(DEGREE + 2) * 4)
                                .map(|k| 1. + (k % 5) as f64 / 3.)
                                .collect(),
                        ),
                    )
                    .expect("a positive rational planar surface"),
                );
                let foot = surface.spline().point(Point2::new(0.375, 0.625));
                let point = foot + Point3::Z * scale;
                let distance = (point - foot).length();
                let bounds = surface.spline().control_box();
                let size = rounding::size_of([bounds.min, bounds.max, point]);
                assert!(!patch_boxes_outside(
                    surface.spline(),
                    &point,
                    distance,
                    size
                ));
                assert!(patch_boxes_outside(
                    surface.spline(),
                    &point,
                    distance / 2.,
                    size
                ));
            }
        }
    }

    #[test]
    fn a_control_box_rejects_a_distant_point_without_building_a_hierarchy() {
        for offset in [Point3::ZERO, Point3::splat(1e6)] {
            for weights in [None, Some(vec![1., 2., 3., 4.])] {
                let surface = NurbsSurface::new(
                    crate::nurbs::SplineSurface::new(
                        crate::nurbs::KnotVector::bezier(1).expect("linear u"),
                        crate::nurbs::KnotVector::bezier(1).expect("linear v"),
                        [Point3::ZERO, Point3::Y, Point3::X, Point3::X + Point3::Y]
                            .map(|p| p + offset)
                            .to_vec(),
                        weights,
                    )
                    .expect("a planar positive-weight patch"),
                );
                let point = offset + Point3::new(0.5, 0.5, 2.);
                assert_eq!(nurbs_comes_within(&surface, &point, 1.), Some(false));
                assert!(surface.excludes_ball(&point, 1.));
                assert!(!surface.excludes_ball(&point, -1.));
                assert!(!surface.excludes_ball(&point, f64::NAN));
                assert!(!surface.excludes_ball(&Point3::NAN, 1.));
                assert!(surface.built_hierarchy().is_none());
                assert_eq!(nurbs_comes_within(&surface, &point, 3.), Some(true));
                assert!(!surface.excludes_ball(&point, 2.));
                assert!(!surface.excludes_ball(&point, 3.));
            }
        }
    }

    #[test]
    fn nurbs_comes_within_matches_exact_projection_across_threshold() {
        let knots = || crate::nurbs::KnotVector::bezier(2).expect("quadratic");
        let mut pts = Vec::with_capacity(9);
        for i in 0..3 {
            let u = f64::from(i) * 0.5;
            for j in 0..3 {
                let v = f64::from(j) * 0.5;
                let z = if i == 1 && j == 1 { 0.8 } else { 0.0 };
                pts.push(Point3::new(u, v, z));
            }
        }
        let nurbs = crate::nurbs::SplineSurface::new(knots(), knots(), pts, None).expect("patch");
        let surf = Surface::Nurbs(crate::geometry::NurbsSurface::new(nurbs));
        let probes = [
            Point3::new(0.5, 0.5, 0.2),
            Point3::new(0.5, 0.5, 0.25),
            Point3::new(0.5, 0.5, 0.5),
            Point3::new(0.0, 0.0, 0.02),
            Point3::new(1.5, 0.5, 0.2),
            Point3::new(0.25, 0.75, -0.1),
        ];
        for p in probes {
            let uv = surf.project(&p, None).expect("projected");
            let d = (surf.point(uv) - p).length();
            assert!(surf.comes_within(&p, d + 1e-5), "p={p:?} d={d}");
            if d > 2e-5 {
                assert!(!surf.comes_within(&p, d - 1e-5), "p={p:?} d={d}");
            }
        }
    }
}
