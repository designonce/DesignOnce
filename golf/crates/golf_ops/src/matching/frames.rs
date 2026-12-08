/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::isometry_from_axes;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::MatchOptions;
use super::MatchWork;
use super::ProposalMethod;
use super::candidates;
use super::prepare::Prepared;
use super::prepare::PreparedEdge;
use super::prepare::rounding;

#[derive(Clone)]
pub(super) struct Proposal {
    pub transform: Rigid<Isometry3>,
    pub pair: [usize; 2],
    pub method: ProposalMethod,
    pub reversed: bool,
    pub endpoints: Option<[usize; 2]>,
    pub companions: Option<[usize; 2]>,
    pub conditioning: f64,
    pub residual: f64,
    pub underconstrained: bool,
}

fn frame(points: [Point3; 3], options: MatchOptions) -> Option<(Rigid<Isometry3>, f64)> {
    let x = points[1] - points[0];
    let towards = points[2] - points[0];
    let lengths = [x.length(), towards.length()];
    if !lengths
        .iter()
        .all(|l| l.is_finite() && *l >= options.minimum_baseline)
    {
        return None;
    }
    let unit = x / lengths[0];
    let z = unit.cross(towards);
    let altitude = z.length();
    let sine = altitude / lengths[1];
    if altitude < options.minimum_altitude || sine < options.minimum_sine {
        return None;
    }
    match isometry_from_axes(points[0], z, x) {
        Ok(f) => Some((Rigid::new(f).ok()?, sine)),
        // The length and angle checks above leave only numerically unusable frames.
        Err(_) => None,
    }
}

fn from_triples(
    points: [[Point3; 3]; 2],
    edges: [&PreparedEdge; 2],
    options: MatchOptions,
) -> Option<(Rigid<Isometry3>, f64, f64)> {
    let [Some((a, ca)), Some((b, cb))] = points.map(|p| frame(p, options)) else {
        return None;
    };
    let transform = b.compose(a.inverse().ok()?).ok()?;
    let residual = points[0]
        .iter()
        .zip(points[1])
        .map(|(&p, q)| (transform * p).distance(q))
        .fold(0., f64::max);
    let slack = options.tolerance + edges[0].uncertainty + edges[1].uncertainty;
    let round = rounding(&points.concat());
    if residual > slack + round {
        return None;
    }
    Some((transform, ca.min(cb), residual))
}

pub(super) fn proposals(
    prepared: [&Prepared<'_>; 2],
    pair: [usize; 2],
    options: MatchOptions,
    work: &mut MatchWork,
) -> Vec<Proposal> {
    let edges = [&prepared[0].edges[pair[0]], &prepared[1].edges[pair[1]]];
    if edges.iter().all(|e| e.full(options)) {
        let [Some(a), Some(b)] = edges.map(|e| e.conic.as_ref()) else {
            return Vec::new();
        };
        let circle = a.radii[0] == a.radii[1] && b.radii[0] == b.radii[1];
        return [1., -1.]
            .into_iter()
            .flat_map(|normal_sign| {
                [1., -1.].into_iter().filter_map(move |x_sign| {
                    if circle && x_sign < 0. {
                        return None;
                    }
                    let fa = isometry_from_axes(a.centre, a.normal, a.x).ok()?;
                    let fb =
                        isometry_from_axes(b.centre, b.normal * normal_sign, b.x * x_sign).ok()?;
                    let transform = Rigid::new(fb)
                        .ok()?
                        .compose(Rigid::new(fa).ok()?.inverse().ok()?)
                        .ok()?;
                    Some(Proposal {
                        transform,
                        pair,
                        method: if circle {
                            ProposalMethod::Circle
                        } else {
                            ProposalMethod::Ellipse
                        },
                        reversed: normal_sign < 0.,
                        endpoints: None,
                        companions: None,
                        conditioning: 1.,
                        residual: 0.,
                        underconstrained: circle,
                    })
                })
            })
            .collect::<Vec<_>>();
    }
    let mut proposals = [false, true]
        .into_iter()
        .filter_map(|reversed| {
            let mut target = edges[1].points;
            if reversed {
                target.reverse();
            }
            let (transform, conditioning, residual) =
                from_triples([edges[0].points, target], edges, options)?;
            Some(Proposal {
                transform,
                pair,
                method: ProposalMethod::Curve,
                reversed,
                endpoints: None,
                companions: None,
                conditioning,
                residual,
                underconstrained: false,
            })
        })
        .collect::<Vec<_>>();
    if !proposals.is_empty() {
        return proposals;
    }
    let method = if edges
        .iter()
        .all(|e| e.family == Some(super::prepare::Family::Line))
    {
        ProposalMethod::Neighbors
    } else {
        ProposalMethod::SampledNeighbors
    };
    for own_end in [0, 1] {
        let Some(a) = neighbor(prepared[0], pair[0], own_end, options) else {
            continue;
        };
        for target_end in [0, 1] {
            let Some(b) = neighbor(prepared[1], pair[1], target_end, options) else {
                continue;
            };
            if a.count != b.count || (a.angle - b.angle).abs() > options.angular_tolerance {
                continue;
            }
            let Some((transform, conditioning, residual)) =
                from_triples([a.points, b.points], edges, options)
            else {
                continue;
            };
            proposals.push(Proposal {
                transform,
                pair,
                method,
                reversed: own_end != target_end,
                endpoints: Some([own_end, target_end]),
                companions: None,
                conditioning,
                residual,
                underconstrained: false,
            });
        }
        if !proposals.is_empty() {
            break;
        }
    }
    individual_neighbors(prepared, pair, options, work, &mut proposals);
    proposals
}

struct Neighbor {
    points: [Point3; 3],
    count: usize,
    angle: f64,
}

fn neighbor(
    prepared: &Prepared<'_>,
    index: usize,
    side: usize,
    options: MatchOptions,
) -> Option<Neighbor> {
    let edge = &prepared.edges[index];
    let neighborhood = prepared.neighborhoods.get(&edge.ends[side])?;
    let excluded = edge
        .ends
        .iter()
        .enumerate()
        .filter(|(_, v)| **v == edge.ends[side])
        .filter_map(|(end, _)| edge.tangents[end].map(|t| if end == 0 { t } else { -t }))
        .collect::<Vec<_>>();
    let count = neighborhood.incidences.len().checked_sub(excluded.len())?;
    let sum = neighborhood.sum - excluded.into_iter().sum::<Vector3>();
    let direction = sum.try_normalize_over(rounding::over(count, 1.))?;
    let origin = edge.points[side * 2];
    let far = edge.points[(1 - side) * 2];
    let along = (far - origin).try_normalize()?;
    let sine = along.cross(direction).length();
    if count == 0 || !direction.is_finite() || sine < options.minimum_sine {
        return None;
    }
    // Unit offsets encode direction only; the far endpoint remains the measured baseline.
    Some(Neighbor {
        points: [origin, far, origin + direction],
        count,
        angle: real::atan2(sine, along.dot(direction)),
    })
}

fn individual_neighbors(
    prepared: [&Prepared<'_>; 2],
    pair: [usize; 2],
    options: MatchOptions,
    work: &mut MatchWork,
    proposals: &mut Vec<Proposal>,
) {
    let edges = [&prepared[0].edges[pair[0]], &prepared[1].edges[pair[1]]];
    for own_end in [0, 1] {
        for target_end in [0, 1] {
            let ends = [own_end, target_end];
            let neighborhoods = [0, 1].map(|side| {
                prepared[side]
                    .neighborhoods
                    .get(&edges[side].ends[ends[side]])
            });
            let [Some(a), Some(b)] = neighborhoods else {
                continue;
            };
            for x in &a.incidences {
                if x.edge == pair[0] {
                    continue;
                }
                for y in &b.incidences {
                    if y.edge == pair[1] {
                        continue;
                    }
                    if !work.frame_check(options) {
                        return;
                    }
                    if proposals.len() >= options.max_proposals.saturating_sub(work.proposals) {
                        work.proposals_limited = true;
                        return;
                    }
                    let companions = [x.edge, y.edge];
                    let other = [0, 1].map(|side| &prepared[side].edges[companions[side]]);
                    if !candidates::eligible(other[0], other[1], options) {
                        continue;
                    }
                    let points = [0, 1].map(|side| {
                        let origin = edges[side].points[ends[side] * 2];
                        let far = edges[side].points[(1 - ends[side]) * 2];
                        // Use a geometric landmark independent of tangent sums.
                        let other_end =
                            usize::from(other[side].ends[0] == edges[side].ends[ends[side]]);
                        [origin, far, other[side].points[other_end * 2]]
                    });
                    let Some((transform, conditioning, residual)) =
                        from_triples(points, edges, options)
                    else {
                        continue;
                    };
                    proposals.push(Proposal {
                        transform,
                        pair,
                        method: ProposalMethod::NeighborPair,
                        reversed: own_end != target_end,
                        endpoints: Some(ends),
                        companions: Some(companions),
                        conditioning,
                        residual,
                        underconstrained: false,
                    });
                }
            }
        }
    }
}

pub(super) fn circle_constraints(
    prepared: [&Prepared<'_>; 2],
    pair: [usize; 2],
    options: MatchOptions,
    work: &mut MatchWork,
    proposals: &mut Vec<Proposal>,
    companion_pairs: &[[usize; 2]],
) {
    let edges = [&prepared[0].edges[pair[0]], &prepared[1].edges[pair[1]]];
    let [Some(a), Some(b)] = edges.map(|e| e.conic.as_ref()) else {
        return;
    };
    let initial = proposals.len();
    let mut source_companion = None;
    for &companions in companion_pairs {
        if source_companion != Some(companions[0]) {
            if proposals.len() > initial {
                break;
            }
            source_companion = Some(companions[0]);
        }
        if !work.frame_check(options) {
            return;
        }
        if companions[0] == pair[0] || companions[1] == pair[1] {
            continue;
        }
        let other = [0, 1].map(|side| &prepared[side].edges[companions[side]]);
        if !candidates::eligible(other[0], other[1], options) {
            continue;
        }
        let landmarks = match [0, 1].map(|side| {
            other[side]
                .conic
                .as_ref()
                .filter(|_| other[side].full(options))
        }) {
            [Some(c), Some(d)] => {
                let mut landmarks = vec![
                    [c.centre, d.centre],
                    [a.centre + c.normal, b.centre + d.normal],
                    [a.centre + c.normal, b.centre - d.normal],
                ];
                if c.radii[0] != c.radii[1] && d.radii[0] != d.radii[1] {
                    landmarks.extend([
                        [a.centre + c.x, b.centre + d.x],
                        [a.centre + c.x, b.centre - d.x],
                    ]);
                }
                landmarks
            }
            _ => other[0]
                .points
                .iter()
                .flat_map(|&p| other[1].points.iter().map(move |&q| [p, q]))
                .collect(),
        };
        for sign in [1., -1.] {
            for &[own, target] in &landmarks {
                if !work.frame_check(options) {
                    return;
                }
                if proposals.len() >= options.max_proposals.saturating_sub(work.proposals) {
                    work.proposals_limited = true;
                    return;
                }
                let triples = [
                    [a.centre, a.centre + a.normal, own],
                    [b.centre, b.centre + b.normal * sign, target],
                ];
                let Some((transform, conditioning, residual)) =
                    from_triples(triples, edges, options)
                else {
                    continue;
                };
                proposals.push(Proposal {
                    transform,
                    pair,
                    method: ProposalMethod::CircleConstraints,
                    reversed: sign < 0.,
                    endpoints: None,
                    companions: Some(companions),
                    conditioning,
                    residual,
                    underconstrained: false,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Umm;
    use golf_core::part::Operation;
    use golf_core::part::Part;

    use super::*;

    #[test]
    fn opposing_neighbors_supply_a_frame_only_when_their_sum_resolves() {
        for (tilt, resolved) in [(1e-12, false), (4e-12, true)] {
            let mut op = Operation::new(Part::new().expect("empty part")).expect("new operation");
            let mut batch = op.batch().expect("wire edit");
            let origin = batch.add_vertex(Point3::ZERO, 0.).expect("common endpoint");
            let edges = [Vector3::X, Vector3::Y, Vector3::new(0., -1., tilt)].map(|p| {
                let v = batch.add_vertex(p, 0.).expect("finite endpoint");
                let (line, pose) = Line::between(&Point3::ZERO, &p).expect("distinct endpoints");
                let length = line.length();
                batch
                    .add_placed_edge(
                        &SpaceCurve::free(
                            Curve::Line(line),
                            golf_spaces::Rigid::new(pose).expect("valid test placement"),
                        ),
                        (Umm(0.), Umm(length)),
                        [origin, v],
                        0.,
                    )
                    .expect("valid line edge")
            });
            let wire = batch
                .add_shell_contents(golf_core::part::ShellContents::Wire(edges.to_vec()))
                .expect("a wire shell");
            batch.add_body(wire, Vec::new(), None).expect("owned wire");
            batch.materialize().expect("valid wire");
            let (part, _) = op.commit().expect("wire part");
            let prepared = Prepared::new(&part);
            let proposals = proposals(
                [&prepared, &prepared],
                [0, 0],
                MatchOptions::default(),
                &mut MatchWork::default(),
            );
            assert_eq!(
                proposals
                    .iter()
                    .any(|p| p.method == ProposalMethod::Neighbors),
                resolved
            );
        }
    }
}
