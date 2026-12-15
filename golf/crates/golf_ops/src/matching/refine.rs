/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fit a verified alignment to its unambiguous vertex pairs.

use golf_core::part::Part;
use golf_core::part::PartView;
use golf_core::part::PlacedPart;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::rounding;

use super::Alignment;
use crate::OpError;

/// Maximum steps for a fixed set of vertex pairs.
const REFINE_STEPS: usize = 8;
/// The largest condition number of the witnesses' spread that a refinement step solves
/// with: above it the witnesses do not fix every turn. A design value, not a rounding bound.
const REFINE_CONDITION: f64 = 1e8;

/// The largest error among the vertex pairs used in the fit.
fn worst(pairs: &[(Point3, Point3)]) -> f64 {
    pairs.iter().map(|&(x, p)| x.distance(p)).fold(0., f64::max)
}

/// Keep only mutual matches with no second vertex in reach at either end. A nearest
/// neighbour in both directions alone does not exclude the far end of a short edge.
fn fit_pairs(
    before: PartView<'_>,
    after: PartView<'_>,
    fitted: &Alignment,
    tolerance: f64,
) -> Vec<(Point3, Point3)> {
    use golf_bvh::Aabb;
    use golf_bvh::Bvh;

    use crate::boolean::Own;
    use crate::boolean::Tolerances;

    let distances = Tolerances::new(tolerance);
    let targets = before
        .vertices()
        .map(|(key, v)| (key, v.point_local(), distances.reach(Own::vertex(v))))
        .collect::<Vec<_>>();
    let tree = Bvh::new(
        &targets
            .iter()
            .map(|&(_, p, r)| Aabb { min: p, max: p }.grown(r))
            .collect::<Vec<_>>(),
    );
    let mut contested = std::collections::BTreeSet::new();
    let mut pairs = Vec::new();
    for (key, v) in after.vertices() {
        let q = v.point_local();
        let moved = fitted.source_to_target * q;
        let reach = distances.reach(Own::vertex(v));
        // A stored pair remains evidence even if the trial pose moved the point
        // outside the search radius. Look only for competing partners here.
        let partner = fitted.mapping.reciprocal_vertex(0, key);
        let mut alternative = false;
        tree.overlapping(
            &Aabb {
                min: moved,
                max: moved,
            }
            .grown(reach),
            |i| {
                let (other, p, r) = targets[i];
                if partner != Some(other) && moved.distance(p) <= reach.max(r) {
                    alternative = true;
                    contested.insert(other);
                }
            },
        );
        if let Some(other) = partner.filter(|_| !alternative) {
            pairs.push((q, other));
        }
    }
    pairs
        .into_iter()
        .filter(|(_, key)| !contested.contains(key))
        .filter_map(|(q, key)| Some((q, before.vertex(key).ok()?.point_local())))
        .collect()
}

/// Reject isolated large errors once, before solving. Require a clear majority so a
/// change across a whole end of a part cannot be discarded as a few noisy points.
fn prune(pairs: &mut Vec<(Point3, Point3)>, start: Rigid<Isometry3>, tolerance: f64) {
    /// At least twice the three points needed to fix a rigid transform.
    const MIN_PAIRS: usize = 6;
    /// A fit policy, measured relative to the upper median point error.
    const OUTLIER_FACTOR: f64 = 4.;
    /// Remove at most one pair in four.
    const MAX_REMOVED_DIVISOR: usize = 4;
    if pairs.len() < MIN_PAIRS {
        return;
    }
    let distance = |&(q, p): &(Point3, Point3)| (start * q).distance(p);
    let mut errors = pairs.iter().map(distance).collect::<Vec<_>>();
    let middle = errors.len() / 2;
    let median = *errors.select_nth_unstable_by(middle, f64::total_cmp).1;
    let limit = tolerance.max(OUTLIER_FACTOR * median);
    let rejected = errors.iter().filter(|&&e| e > limit).count();
    if rejected <= pairs.len() / MAX_REMOVED_DIVISOR {
        pairs.retain(|pair| distance(pair) <= limit);
    }
}

pub(super) fn refine(
    before: &Part,
    after: &Part,
    fitted: &Alignment,
    tolerance: f64,
) -> Result<Rigid<Isometry3>, OpError> {
    let start = fitted.source_to_target;
    if start == Rigid::IDENTITY || fitted.underconstrained || !fitted.complete {
        return Ok(start);
    }
    let target = PlacedPart::in_frame(before, Rigid::IDENTITY)?;
    let source = PlacedPart::in_frame(after, Rigid::IDENTITY)?;
    let mut vertices = fit_pairs(target.view(), source.view(), fitted, tolerance);
    prune(&mut vertices, start, tolerance);
    solve(&vertices, start, tolerance)
}

fn solve(
    vertices: &[(Point3, Point3)],
    start: Rigid<Isometry3>,
    tolerance: f64,
) -> Result<Rigid<Isometry3>, OpError> {
    let measure = |t: Rigid<Isometry3>| {
        vertices
            .iter()
            .map(|&(q, p)| (t * q, p))
            .collect::<Vec<_>>()
    };
    let mut pairs = measure(start);
    let mut error = worst(&pairs);
    if pairs.len() < 3 || error <= tolerance {
        return Ok(start);
    }
    let mut best = start;

    for _ in 0..REFINE_STEPS {
        let n = pairs.len() as f64;
        let centre = pairs.iter().map(|(x, _)| *x).sum::<Point3>() / n;
        let shift = pairs
            .iter()
            .map(|(x, p)| *p - *x)
            .sum::<golf_spaces::Vector3>()
            / n;
        // The small turn about the centre that best carries each witness onto its counterpart.
        let (spread, pull) = pairs.iter().fold(
            (golf_spaces::Matrix3::ZERO, golf_spaces::Vector3::ZERO),
            |(spread, pull), &(x, p)| {
                let r = x - centre;
                let off = p - x - shift;
                (
                    spread
                        + golf_spaces::Matrix3::from_diagonal(golf_spaces::Vector3::splat(
                            r.dot(r),
                        ))
                        - golf_spaces::Matrix3::from_cols(r * r.x, r * r.y, r * r.z),
                    pull + r.cross(off),
                )
            },
        );
        if rounding::condition3(spread) > REFINE_CONDITION {
            break;
        }
        let turn = spread.inverse() * pull;
        let angle = turn.length();
        let rotation = match turn.try_normalize() {
            Some(axis) => golf_spaces::Rotation3::from_axis_angle(axis, angle),
            None => golf_spaces::Rotation3::IDENTITY,
        };
        let step = Isometry3::from_parts(centre + shift - rotation * centre, rotation);
        let at = Rigid::try_from(step)
            .and_then(|step| step.compose(best))
            .map_err(|_| OpError::Invalid("refining an alignment needs a rigid transform"))?;
        pairs = measure(at);
        let trial = worst(&pairs);
        if trial >= error {
            break;
        }
        best = at;
        error = trial;
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;

    use super::*;
    use crate::MatchOptions;
    use crate::PartMatcher;
    use crate::entity_comparison::pose_residual;

    /// A metre-long plate with two holes of different sizes near its ends.
    fn holed_plate() -> Part {
        let mut plate = crate::cuboid(1000., 50., 10.).expect("a plate").0;
        for (x, y, r) in [(30., 20., 6.), (970., 30., 4.)] {
            let mut tool = crate::cylinder(r, 20.).expect("a hole tool").0;
            tool.edit(|op| op.move_by(&Isometry3::translation(x, y, -5.)))
                .expect("a rigid movement");
            crate::boolean(&mut plate, &tool, crate::BooleanOp::Cut).expect("a through hole");
        }
        plate
    }

    #[test]
    fn a_nonidentity_alignment_within_tolerance_stays_exactly_as_chosen() {
        let before = holed_plate();
        let after = holed_plate();
        let options = MatchOptions::default();
        let tolerance = options.position_slack;
        let found = PartMatcher::new(&after)
            .compare(&PartMatcher::new(&before), options)
            .expect("the plates compare");
        let mut alignment = found.alignments.first().expect("an alignment").clone();
        let shift = tolerance / 2.;
        alignment.source_to_target =
            Rigid::try_from(Isometry3::translation(shift, 0., 0.)).expect("a rigid shift");
        let kept = refine(&before, &after, &alignment, tolerance).expect("a fit");
        assert_eq!(kept, alignment.source_to_target);
        let residual = pose_residual(&before, &after, &alignment).expect("residual");
        let error = residual.expect("matched vertices");
        assert!((error - shift).abs() <= golf_spaces::rounding::of(1000.));
    }

    #[test]
    fn refining_a_turned_alignment_brings_it_back() {
        let before = holed_plate();
        let after = holed_plate();
        let tolerance = 1e-6;
        let found = PartMatcher::new(&after)
            .compare(
                &PartMatcher::new(&before),
                MatchOptions {
                    position_slack: tolerance,
                    ..MatchOptions::default()
                },
            )
            .expect("the plates compare");
        let mut alignment = found.alignments.first().expect("an alignment").clone();
        // Turned about the near corner so that the far end is twenty tolerances off.
        let turn = Rigid::try_from(Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_rotation_z(20. * tolerance / 1000.),
        ))
        .expect("a rigid turn");
        let exact = alignment.source_to_target;
        alignment.source_to_target = turn.compose(exact).expect("a rigid transform");
        let refined = refine(&before, &after, &alignment, tolerance).expect("a refinement");
        alignment.source_to_target = refined;
        let residual = pose_residual(&before, &after, &alignment).expect("residual");
        let residual = residual.expect("witnesses");
        // The far corner is back within rounding of a metre-long part's coordinates.
        let corner = golf_spaces::Point3::new(1000., 50., 10.);
        let rounding = golf_spaces::rounding::of(1000.);
        assert!((refined * corner - exact * corner).length() <= 100. * rounding);
        assert!(residual <= 100. * rounding, "residual {residual}");
    }

    #[test]
    fn short_edges_do_not_give_two_reliable_pairs_just_because_each_end_is_nearest() {
        let tolerance = 1e-3;
        let thin = crate::cuboid(5., 4., tolerance * 2.).expect("thin plate").0;
        let found = PartMatcher::new(&thin)
            .classify_at(&PartMatcher::new(&thin), Rigid::IDENTITY, tolerance)
            .expect("the plate matches itself");
        assert_eq!(found.coverage[0].vertices.matched, 8);
        let placed = PlacedPart::in_frame(&thin, Rigid::IDENTITY).expect("placed");
        let pairs = |slack| super::fit_pairs(placed.view(), placed.view(), &found, slack);
        assert!(pairs(tolerance).is_empty());
        assert_eq!(pairs(tolerance / 100.).len(), 8);
    }

    #[test]
    fn isolated_vertex_error_does_not_pull_a_fit_but_broad_changes_still_count() {
        let tolerance = 1e-3;
        let part = crate::cuboid(20., 10., 5.).expect("box").0;
        let shift = Vector3::X * (2. * tolerance);
        let noisy = Vector3::Y * (9. * tolerance);
        let start = Rigid::try_from(Isometry3::translation(shift.x, 0., 0.)).expect("translation");
        let mut pairs = part
            .vertices()
            .map(|(_, v)| {
                let p = v.point_local();
                (p, p)
            })
            .collect::<Vec<_>>();
        pairs[0].1 += noisy;
        let all = pairs.clone();
        super::prune(&mut pairs, start, tolerance);
        assert_eq!(pairs.len(), 7);
        let fit = super::solve(&pairs, start, tolerance).expect("a fit");
        let error = |t: Rigid<Isometry3>| {
            pairs
                .iter()
                .map(|&(q, p)| (t * q).distance(p))
                .fold(0., f64::max)
        };
        assert!(error(fit) <= golf_spaces::rounding::of(20.));
        assert!(error(super::solve(&all, start, tolerance).expect("unpruned fit")) > tolerance);
        let mut several = all;
        for pair in &mut several[1..3] {
            pair.1 += noisy;
        }
        super::prune(&mut several, start, tolerance);
        assert_eq!(several.len(), 8);
    }
}
