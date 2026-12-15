/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;

use golf_core::part::PartView;
use golf_core::part::PlacedPart;
use golf_spaces::Point3;

use super::Alignment;
use super::Coverage;
use super::MatchCount;
use super::MatchIssue;
use super::MatchIssueKind;
use super::MatchOptions;
use super::MatchStatus;
use super::MatchSupport;
use super::PartComparison;
use super::index::EdgeIndex;
use super::prepare::Prepared;
use super::prepare::PreparedEdge;
use super::prepare::rounding;
use super::voting;
use super::voting::Cluster;
use crate::Mapping;
use crate::OpError;
use crate::VertexMatch;

fn residual(
    a: &PreparedEdge,
    b: &PreparedEdge,
    by: golf_spaces::Rigid<golf_spaces::Isometry3>,
    options: MatchOptions,
) -> f64 {
    if b.full(options) {
        let Some(c) = b.conic.as_ref() else {
            return f64::INFINITY;
        };
        let y = c.normal.cross(c.x);
        let centre = a
            .conic
            .as_ref()
            .map_or(0., |a| (by * a.centre).distance(c.centre));
        return a
            .points
            .iter()
            .map(|p| {
                let d = by * *p - c.centre;
                let local = golf_spaces::Vector2::new(d.dot(c.x), d.dot(y));
                let radius = (local / golf_spaces::Vector2::from_array(c.radii)).length();
                if radius == 0. || !radius.is_finite() {
                    return f64::INFINITY;
                }
                let foot = c.centre + c.x * (local.x / radius) + y * (local.y / radius);
                (by * *p).distance(foot)
            })
            .fold(centre, f64::max);
    }
    [false, true]
        .iter()
        .map(|&reverse| {
            a.points
                .iter()
                .enumerate()
                .map(|(i, p)| (by * *p).distance(b.points[if reverse { 2 - i } else { i }]))
                .fold(0., f64::max)
        })
        .fold(f64::INFINITY, f64::min)
}

fn coverage(mapping: &Mapping, part: PartView<'_>, side: usize) -> Coverage {
    let vertices = part
        .vertices()
        .fold(MatchCount::default(), |mut counts, (key, _)| {
            counts.total += 1;
            if matches!(mapping.vertex(side, key), Some(VertexMatch::Vertex(_))) {
                counts.matched += 1;
            }
            counts
        });
    let mut partial_edges = 0;
    let edges = part
        .edges()
        .fold(MatchCount::default(), |mut counts, (key, _)| {
            counts.total += 1;
            if let Some(found) = mapping.edge(side, key) {
                if found.has_whole() {
                    counts.matched += 1;
                } else if !found.along.is_empty() {
                    partial_edges += 1;
                }
            }
            counts
        });
    let faces = part
        .faces()
        .fold(MatchCount::default(), |mut counts, (key, _)| {
            counts.total += 1;
            if mapping.face(side, key).is_some_and(|m| !m.is_empty()) {
                counts.matched += 1;
            }
            counts
        });
    Coverage {
        vertices,
        edges,
        partial_edges,
        faces,
    }
}

fn score(alignment: &Alignment) -> [f64; 2] {
    let mut topology = 0.;
    let mut vertices = 0.;
    let share = |MatchCount { matched, total }| {
        if total == 0 {
            0.
        } else {
            matched as f64 / total as f64
        }
    };
    for c in alignment.coverage {
        topology += share(c.edges) + share(c.faces);
        vertices += share(c.vertices);
    }
    // A full circle can start anywhere. When the sums tie, prefer both circles to
    // one circle whose start vertex happens to match.
    [topology + vertices, topology]
}

impl Alignment {
    /// Whether both candidates have the same completeness and geometric score,
    /// before breaking ties by support and proximity to identity.
    pub fn tied_with(&self, other: &Self) -> bool {
        self.complete == other.complete && score(self) == score(other)
    }
}

fn order(a: &Alignment, b: &Alignment) -> std::cmp::Ordering {
    let [a_total, a_shape] = score(a);
    let [b_total, b_shape] = score(b);
    b.complete
        .cmp(&a.complete)
        .then_with(|| b_total.total_cmp(&a_total))
        .then(b_shape.total_cmp(&a_shape))
        .then(b.support.len().cmp(&a.support.len()))
        .then_with(|| voting::transform_order(a.source_to_target, b.source_to_target))
}

fn same_bodies(parts: [&golf_core::part::Part; 2], mapping: &Mapping) -> Option<bool> {
    use golf_core::part::Entity;
    use golf_core::part::ShellContents;
    if parts[0].bodies().count() != parts[1].bodies().count() {
        return Some(false);
    }
    let mapped = |entity| {
        Some(match entity {
            Entity::Face(key) => match mapping.face(0, key)? {
                [one] => Entity::Face(one.face),
                _ => return None,
            },
            Entity::Edge(key) => {
                let mut whole = mapping.edge(0, key)?.along.iter().filter_map(|a| match a {
                    crate::EdgeAlong::Whole { edge, .. } => Some(*edge),
                    _ => None,
                });
                let key = whole.next()?;
                if whole.next().is_some() {
                    return None;
                }
                Entity::Edge(key)
            }
            Entity::Vertex(key) => match mapping.vertex(0, key)? {
                VertexMatch::Vertex(key) => Entity::Vertex(key),
                _ => return None,
            },
            _ => return None,
        })
    };
    let groups = |side: usize| {
        let shell = |key| {
            let shell = parts[side].shell_record(key).ok()?;
            let members = match shell.contents() {
                ShellContents::Faces(f) => {
                    f.iter().map(|f| Entity::Face(f.key)).collect::<Vec<_>>()
                }
                ShellContents::Wire(e) => e.iter().map(|e| Entity::Edge(e.key)).collect(),
                ShellContents::Point(v) => vec![Entity::Vertex(v.key)],
            };
            let mut group = members
                .into_iter()
                .map(|key| if side == 0 { mapped(key) } else { Some(key) })
                .collect::<Option<Vec<_>>>()?;
            group.sort_unstable();
            Some(group)
        };
        let mut groups = Vec::new();
        for (_, body) in parts[side].bodies() {
            let mut voids = body
                .voids
                .iter()
                .copied()
                .map(shell)
                .collect::<Option<Vec<_>>>()?;
            voids.sort_unstable();
            groups.push((shell(body.bounding)?, voids));
        }
        groups.sort_unstable();
        Some(groups)
    };
    Some(groups(0)? == groups(1)?)
}

pub(super) fn classify(
    parts: [PartView<'_>; 2],
    transform: golf_spaces::Rigid<golf_spaces::Isometry3>,
    tolerance: f64,
    mut complete: bool,
    mut issues: [Vec<MatchIssue>; 2],
    allow_face_only: bool,
) -> Alignment {
    let mut mapping = Mapping::new();
    if let Err(error) = mapping.fill_views(parts, tolerance) {
        complete = false;
        issues[0].push(MatchIssue {
            kind: MatchIssueKind::FaceClassification,
            face: None,
            edge: None,
            detail: Some(error.to_string()),
        });
    }
    let coverage = [
        coverage(&mapping, parts[0], 0),
        coverage(&mapping, parts[1], 1),
    ];
    let faces = if !allow_face_only
        && coverage
            .iter()
            .any(|c| c.edges.matched == 0 && c.partial_edges == 0)
    {
        Vec::new()
    } else {
        match mapping.match_faces(parts) {
            Ok(faces) => faces,
            Err(error) => {
                complete = false;
                issues[0].push(MatchIssue {
                    kind: MatchIssueKind::FaceClassification,
                    face: None,
                    edge: None,
                    detail: Some(error.to_string()),
                });
                Vec::new()
            }
        }
    };
    Alignment {
        same_bodies: same_bodies(parts.map(PartView::part), &mapping),
        source_to_target: transform,
        refined: None,
        mapping,
        faces,
        coverage,
        support: Vec::new(),
        residual: None,
        underconstrained: true,
        complete,
        issues,
    }
}

pub(super) fn alignments(
    prepared: [&Prepared<'_>; 2],
    clusters: Vec<Cluster>,
    options: MatchOptions,
    result: &mut PartComparison,
) -> Result<(), OpError> {
    let preparation_complete = result.preparation.iter().all(|r| {
        r.issue_counts
            .iter()
            .all(|(kind, _)| matches!(kind, MatchIssueKind::NoFrame))
    });
    let index = EdgeIndex::new(prepared[1], options);
    for cluster in clusters {
        let pairs: Box<dyn Iterator<Item = [usize; 2]> + '_> = if cluster.proposals.is_empty() {
            Box::new(index.identity_pairs(prepared[0], options))
        } else {
            Box::new(cluster.proposals.iter().map(|p| p.pair))
        };
        let identity_scan = cluster.proposals.is_empty();
        let mut cheap = None;
        for [i, j] in pairs {
            if identity_scan {
                if result.work.identity_checks == options.max_identity_checks {
                    result.work.identity_limited = true;
                    break;
                }
                result.work.identity_checks += 1;
            } else {
                if result.work.witness_checks == options.max_witness_checks {
                    result.work.witnesses_limited = true;
                    break;
                }
                result.work.witness_checks += 1;
            }
            let a = &prepared[0].edges[i];
            let b = &prepared[1].edges[j];
            if identity_scan && !super::candidates::eligible(a, b, options) {
                continue;
            }
            let slack = options.position_slack
                + a.uncertainty
                + b.uncertainty
                + rounding(&a.points)
                + rounding(&b.points);
            if residual(a, b, cluster.transform, options) <= slack {
                cheap = Some([i, j]);
                break;
            }
        }
        if result.work.witnesses_limited {
            break;
        }
        let Some(pair) = cheap else {
            continue;
        };
        if result.alignments.iter().any(|a| a.full_coverage())
            && index.cannot_match_all(prepared[0], cluster.transform, options, &mut result.work)
        {
            continue;
        }
        if result.work.witnesses_limited {
            break;
        }
        if result.work.verified == options.max_verifications {
            result.work.verification_limited = true;
            break;
        }
        let moved = PlacedPart::in_frame(prepared[0].part, cluster.transform)?;
        let target = PlacedPart::in_frame(prepared[1].part, golf_spaces::Rigid::IDENTITY)?;
        let views = [moved.view(), target.view()];
        debug_assert_eq!(prepared[0].analytic, prepared[1].analytic);
        let classified = if prepared[0].analytic {
            super::analytic::classify(
                prepared,
                views,
                cluster.transform,
                options,
                preparation_complete,
            )?
        } else {
            let mut complete = preparation_complete;
            let mut issues: [Vec<MatchIssue>; 2] = Default::default();
            for side in [0, 1] {
                let from = &prepared[side].edges[pair[side]];
                let onto = &prepared[1 - side].edges[pair[1 - side]];
                let by = if side == 0 {
                    cluster.transform
                } else {
                    cluster.transform.inverse()?
                };
                let edge = (prepared[1 - side].part).edge(onto.key)?;
                let curve = edge.curve()?;
                for point in from.points {
                    if result.work.witness_checks == options.max_witness_checks {
                        result.work.witnesses_limited = true;
                        break;
                    }
                    result.work.witness_checks += 1;
                    if let Err(error) = curve.project(&(by * point), None) {
                        complete = false;
                        issues[1 - side].push(MatchIssue {
                            kind: MatchIssueKind::Projection,
                            edge: Some(onto.key),
                            face: None,
                            detail: Some(error.to_string()),
                        });
                    }
                }
            }
            if result.work.witnesses_limited {
                break;
            }
            classify(
                views,
                cluster.transform,
                options.position_slack,
                complete,
                issues,
                false,
            )
        };
        result.work.verified += 1;
        let Alignment {
            same_bodies,
            mapping,
            coverage,
            faces,
            complete,
            issues,
            ..
        } = classified;
        if coverage
            .iter()
            .any(|c| c.edges.matched == 0 && c.partial_edges == 0)
        {
            continue;
        }
        let mut used = [BTreeSet::new(), BTreeSet::new()];
        let support = cluster
            .proposals
            .iter()
            .filter_map(|p| {
                let keys = [
                    prepared[0].edges[p.pair[0]].key,
                    prepared[1].edges[p.pair[1]].key,
                ];
                if used[0].contains(&keys[0]) || used[1].contains(&keys[1]) {
                    return None;
                }
                let verified = mapping
                    .edge(0, keys[0])
                    .is_some_and(|m| m.whole_to(keys[1]));
                if !verified {
                    return None;
                }
                used[0].insert(keys[0]);
                used[1].insert(keys[1]);
                let evidence = [0, 1].map(|side| {
                    let Some(ends) = p.endpoints else {
                        return (Vec::new(), [0, 0]);
                    };
                    let edge = &prepared[side].edges[p.pair[side]];
                    let Some(n) = prepared[side].neighborhoods.get(&edge.ends[ends[side]]) else {
                        return (Vec::new(), [0, 0]);
                    };
                    let neighbors = n
                        .incidences
                        .iter()
                        .filter(|inc| inc.edge != p.pair[side])
                        .filter(|inc| p.companions.is_none_or(|c| c[side] == inc.edge))
                        .map(|inc| prepared[side].edges[inc.edge].key)
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    let total = edge
                        .ends
                        .iter()
                        .filter(|v| **v == edge.ends[ends[side]])
                        .count();
                    let usable = edge
                        .ends
                        .iter()
                        .enumerate()
                        .filter(|(i, v)| {
                            **v == edge.ends[ends[side]] && edge.tangents[*i].is_some()
                        })
                        .count();
                    (
                        neighbors,
                        [
                            n.topological.saturating_sub(total),
                            n.incidences.len().saturating_sub(usable),
                        ],
                    )
                });
                let [(an, ac), (bn, bc)] = evidence;
                Some(MatchSupport {
                    edges: keys,
                    neighbors: [an, bn],
                    neighbor_counts: [ac, bc],
                    companions: p
                        .companions
                        .map(|c| [0, 1].map(|side| prepared[side].edges[c[side]].key)),
                    method: p.method,
                    underconstrained: p.underconstrained,
                    reversed: p.reversed,
                    endpoints: p.endpoints,
                    conditioning: p.conditioning,
                    fit_residual: p.residual,
                    residual: residual(
                        &prepared[0].edges[p.pair[0]],
                        &prepared[1].edges[p.pair[1]],
                        cluster.transform,
                        options,
                    ),
                })
            })
            .collect::<Vec<_>>();
        let (points, directions) = prepared[0]
            .edges
            .iter()
            .filter(|e| mapping.edge(0, e.key).is_some_and(|m| m.has_whole()))
            .fold(
                (Vec::new(), Vec::new()),
                |(mut points, mut directions), e| {
                    if e.full(options) {
                        if let Some(c) = &e.conic {
                            points.push(c.centre);
                            directions.push(c.normal);
                            if c.radii[0] != c.radii[1] {
                                directions.push(c.x);
                            }
                        }
                    } else {
                        points.extend(e.points);
                    }
                    (points, directions)
                },
            );
        let origin = points.first().copied().unwrap_or(Point3::ZERO);
        let axis = points
            .iter()
            .map(|p| *p - origin)
            .find(|v| v.length() >= options.minimum_baseline)
            .and_then(|v| v.try_normalize());
        let determined_by_points = axis.is_some_and(|axis| {
            points
                .iter()
                .any(|p| axis.cross(*p - origin).length() >= options.minimum_altitude)
        });
        let determined_by_directions = directions.first().is_some_and(|axis| {
            directions
                .iter()
                .any(|d| axis.cross(*d).length() >= options.minimum_sine)
        });
        let determined_together = directions.iter().any(|axis| {
            points.iter().any(|p| {
                let offset = *p - origin;
                offset.length() >= options.minimum_baseline
                    && axis.cross(offset).length() >= options.minimum_altitude
                    && offset
                        .try_normalize()
                        .is_some_and(|d| axis.cross(d).length() >= options.minimum_sine)
            })
        });
        let underconstrained =
            !(determined_by_points || determined_by_directions || determined_together);
        let residual = support.iter().map(|s| s.residual).reduce(f64::max);
        let origin = prepared[0]
            .edges
            .first()
            .map_or(Point3::ZERO, |e| e.points[0]);
        let alignment = Alignment {
            same_bodies,
            source_to_target: cluster.transform,
            refined: None,
            mapping,
            faces,
            coverage,
            support,
            residual,
            underconstrained,
            complete,
            issues,
        };
        if let Some(existing) = result.alignments.iter_mut().find(|a| {
            voting::near(
                a.source_to_target,
                alignment.source_to_target,
                origin,
                options,
            )
        }) {
            if order(&alignment, existing).is_lt() {
                *existing = alignment;
            }
        } else {
            result.alignments.push(alignment);
        }
    }
    result.alignments.sort_by(order);
    if let Some(first) = result.alignments.first() {
        result.status = if first.underconstrained || result.tied() {
            MatchStatus::Ambiguous
        } else {
            MatchStatus::Supported
        };
    }
    Ok(())
}
