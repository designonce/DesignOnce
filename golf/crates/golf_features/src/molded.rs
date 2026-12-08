/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::part::Part;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::Approaches;
use crate::DRAFT_TOLERANCE;
use crate::Groups;
use crate::Skipped;
use crate::neighbor_components;
use crate::walls::square_to;

/// The least draft, in radians, for a wall to come out of a mould cleanly: a little under three
/// degrees, so that walls drawn at three degrees are not cut either side of it by rounding.
pub const MIN_DRAFT_ANGLE: f64 = 2.5 * PI / 180.;

/// The largest share of a face that may be hidden from a direction for a mould half drawn along it
/// to form the face.
pub const PARTIAL_OCCLUSION: f64 = 0.3;

/// How far, in radians, a direction may be from a world axis to be reported as the axis.
const AXIS_SNAP: f64 = 1e-3;

/// How far apart two areas may be, as a share of the larger, to count as equal.
const GAIN_TOLERANCE: f64 = 1e-3;

/// How far, in radians, a direction may be from the opposite of another to be its other half.
const FLIP_TOLERANCE: f64 = 1e-3;

/// How much, in radians, a face's least draft must improve for a later pull to take it from an
/// earlier one as well drafted.
const STEAL_ANGLE_MARGIN: f64 = 1e-3;

/// A direction a mould half is drawn along, with what it forms.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// Unit; a world axis where an approach of the same coverage is within 1e-3 radians of one.
    pub direction: Vector3,
    /// Its approach's place in the approaches.
    pub approach: usize,
    /// Whether it is one of the opposed pair of main mould halves.
    pub main_mold: bool,
    /// The places in the groups' draft loops of those whose faces are all walls along it.
    pub wall_loops: Vec<usize>,
    /// Faces it cannot form: more than [`PARTIAL_OCCLUSION`] of each is hidden from it, and it
    /// does not take them back as walls drafted the wrong way. In key order.
    pub occluded: Vec<FaceKey>,
    /// Walls along it, with their draft. In key order.
    pub drafted: Vec<DraftedFace>,
    /// The other faces it forms, which need no draft. In key order.
    pub flat: Vec<FaceKey>,
    /// The faces it is given to make, each by one draft only. In key order.
    pub assigned: Vec<FaceKey>,
}

/// A wall and its draft against a pull direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DraftedFace {
    /// The face.
    pub face: FaceKey,
    /// The least and greatest angle, in radians, between the face and the direction: positive
    /// where the direction forms the face, negative where it is a wall drafted the wrong way that
    /// a main pull takes back.
    pub min_angle: f64,
    /// The greatest angle, in radians, as for `min_angle`.
    pub max_angle: f64,
}

/// Faces neighbouring one another that no draft forms.
#[derive(Clone, Debug, PartialEq)]
pub struct MoldUndercut {
    /// In key order.
    pub faces: Vec<FaceKey>,
    /// For each draft, in their order, the faces in front of any of them along it, in key order.
    pub blocked_by: Vec<Vec<FaceKey>>,
}

/// How a part would be moulded.
#[derive(Clone, Debug, PartialEq)]
pub struct Molded {
    /// The main mould pair first, the larger by what it makes first, then the others in the order
    /// they were picked.
    pub drafts: Vec<Draft>,
    /// The faces no draft forms, in key order.
    pub unmoldable: Vec<FaceKey>,
    /// In the order of their first faces.
    pub undercuts: Vec<MoldUndercut>,
    /// The faces whose area or draft could not be found, in key order.
    pub skipped: Vec<Skipped>,
}

/// One direction, standing for the approaches that cover the same faces.
struct Candidate {
    direction: Vector3,
    approach: usize,
    /// The directions of every approach it stands for.
    members: Vec<Vector3>,
    coverage: BTreeSet<FaceKey>,
    /// What it is to each face.
    facings: BTreeMap<FaceKey, Facing>,
    /// Walls it does not cover that an approach near it sees: drafted the wrong way for it.
    rescued: BTreeSet<FaceKey>,
    snapped: bool,
}

/// What a face is to a direction, from its outward normals.
#[derive(Clone, Copy)]
struct Facing {
    /// The least and greatest `n · d` over the face.
    range: (f64, f64),
}

impl Facing {
    /// Whether the face's normals are all within [`DRAFT_TOLERANCE`] of square to the direction.
    fn wall(&self) -> bool {
        square_to(self.range, real::sin(DRAFT_TOLERANCE))
    }

    /// The least and greatest angle between the face and the direction.
    fn angles(&self) -> (f64, f64) {
        let (lo, hi) = self.range;
        let least = match lo <= 0. && hi >= 0. {
            true => 0.,
            false => lo.abs().min(hi.abs()),
        };
        let most = lo.abs().max(hi.abs());
        (real::asin(least.min(1.)), real::asin(most.min(1.)))
    }
}

impl Molded {
    /// How `part` would be moulded, from its groups and the approaches it can be seen from.
    pub fn build(part: &Part, groups: &Groups, approaches: &Approaches) -> Self {
        // The faces whose visibility could not be found are left out of every draft.
        let mut skipped = approaches
            .skipped
            .iter()
            .filter_map(|s| match s.entity {
                Entity::Face(face) => Some((face, s.error.clone())),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        let unjudged = skipped.keys().copied().collect::<BTreeSet<_>>();
        let mut areas = BTreeMap::new();
        for (key, _) in part.faces() {
            match part
                .face(key)
                .map_err(golf_core::geometry::DomainError::from)
                .and_then(|query| query.area())
            {
                Ok(area) => {
                    areas.insert(key, area);
                }
                Err(error) => {
                    skipped.insert(key, error.into());
                }
            }
        }
        let area_of = |faces: &BTreeSet<FaceKey>| -> f64 {
            faces
                .iter()
                .map(|f| areas.get(f).copied().unwrap_or(0.))
                .sum()
        };
        let facing = |direction: Vector3, skipped: &mut BTreeMap<FaceKey, crate::FeatureError>| {
            part.faces()
                .filter_map(|(key, _)| {
                    match part
                        .face(key)
                        .map_err(golf_core::geometry::DomainError::from)
                        .and_then(|query| {
                            query.normal_extent_along(golf_spaces::typed::Vector::from_raw(
                                direction,
                            ))
                        }) {
                        Ok(Some(range)) => Some((key, Facing { range })),
                        Ok(None) => None,
                        Err(error) => {
                            skipped.entry(key).or_insert(error.into());
                            None
                        }
                    }
                })
                .collect::<BTreeMap<_, _>>()
        };

        let mut candidates = candidates(approaches);
        for candidate in &mut candidates {
            candidate.facings = facing(candidate.direction, &mut skipped);
            let near = approaches
                .approaches
                .iter()
                .filter(|a| a.direction.dot(candidate.direction) >= real::cos(DRAFT_TOLERANCE))
                .collect::<Vec<_>>();
            candidate.rescued = candidate
                .facings
                .iter()
                .filter(|(key, f)| {
                    !candidate.coverage.contains(key)
                        && f.wall()
                        && near.iter().any(|a| a.sees(**key))
                })
                .map(|(key, _)| *key)
                .collect();
        }

        let mut covered = BTreeSet::new();
        let mut picked = Vec::new();
        // The main pair: a candidate and its opposite, by the area they make together, then by
        // the area they cover without taking walls back.
        let mut best: Option<(usize, Option<usize>, f64, f64)> = None;
        for i in 0..candidates.len() {
            let partner = flipped(&candidates, i);
            let mut makes = &candidates[i].coverage | &candidates[i].rescued;
            let mut raw = candidates[i].coverage.clone();
            if let Some(j) = partner {
                makes.extend(candidates[j].coverage.iter().copied());
                makes.extend(candidates[j].rescued.iter().copied());
                raw.extend(candidates[j].coverage.iter().copied());
            }
            let (gain, raw_gain) = (area_of(&makes), area_of(&raw));
            let beats = best.is_none_or(|(_, _, best_gain, best_raw)| {
                let margin = GAIN_TOLERANCE * gain.max(best_gain);
                gain - best_gain > margin
                    || ((gain - best_gain).abs() <= margin
                        && raw_gain - best_raw > GAIN_TOLERANCE * raw_gain.max(best_raw))
            });
            if beats && !makes.is_empty() {
                best = Some((i, partner, gain, raw_gain));
            }
        }
        let mut taken = BTreeSet::new();
        if let Some((first, partner, _, _)) = best {
            let mut pair = vec![first];
            pair.extend(partner);
            pair.sort_unstable();
            let makes = |i: usize| area_of(&(&candidates[i].coverage | &candidates[i].rescued));
            if let [a, b] = pair[..]
                && makes(b) - makes(a) > GAIN_TOLERANCE * makes(a).max(makes(b))
            {
                pair.swap(0, 1);
            }
            for i in pair {
                covered.extend(candidates[i].coverage.iter().copied());
                covered.extend(candidates[i].rescued.iter().copied());
                picked.push((i, true));
                taken.insert(i);
            }
        }
        // Then single directions by the area they newly cover.
        loop {
            let mut next: Option<(usize, f64, usize)> = None;
            for (i, candidate) in candidates.iter().enumerate() {
                if taken.contains(&i) {
                    continue;
                }
                let fresh = candidate
                    .coverage
                    .difference(&covered)
                    .copied()
                    .collect::<BTreeSet<_>>();
                let (gain, count) = (area_of(&fresh), fresh.len());
                let beats = next.is_none_or(|(_, best_gain, best_count)| {
                    let margin = GAIN_TOLERANCE * gain.max(best_gain);
                    gain - best_gain > margin
                        || ((gain - best_gain).abs() <= margin && count > best_count)
                });
                if beats {
                    next = Some((i, gain, count));
                }
            }
            let Some((i, _, count)) = next else { break };
            if count == 0 {
                break;
            }
            covered.extend(candidates[i].coverage.iter().copied());
            picked.push((i, false));
            taken.insert(i);
        }

        let mut drafts = picked
            .into_iter()
            .map(|(i, main_mold)| draft(part, groups, &candidates[i], main_mold, &unjudged))
            .collect::<Vec<_>>();
        let unmoldable = assign(&mut drafts, part, &unjudged);
        let undercuts = undercuts(part, approaches, &drafts, &unmoldable, &mut skipped);
        Self {
            drafts,
            unmoldable,
            undercuts,
            skipped: skipped
                .into_iter()
                .map(|(face, error)| Skipped {
                    entity: Entity::Face(face),
                    error,
                })
                .collect(),
        }
    }
}

/// The approaches, one for each set of faces they cover: the one nearest a world axis, then the
/// least by `x`, `y`, `z`, made the axis within [`AXIS_SNAP`]. Snapped ones first, then by
/// direction, then by coverage.
fn candidates(approaches: &Approaches) -> Vec<Candidate> {
    let mut by_coverage = BTreeMap::<BTreeSet<FaceKey>, (usize, Vec<Vector3>)>::new();
    for (i, approach) in approaches.approaches.iter().enumerate() {
        let coverage = approach
            .visibility
            .faces
            .keys()
            .filter(|&&f| approach.hidden_share(f) <= PARTIAL_OCCLUSION)
            .copied()
            .collect::<BTreeSet<_>>();
        let d = approach.direction;
        by_coverage
            .entry(coverage)
            .and_modify(|(kept, members)| {
                members.push(d);
                let k = approaches.approaches[*kept].direction;
                if axis_nearness(k)
                    .total_cmp(&axis_nearness(d))
                    .then_with(|| order(d, k))
                    .is_lt()
                {
                    *kept = i;
                }
            })
            .or_insert((i, vec![d]));
    }
    let mut found = by_coverage
        .into_iter()
        .map(|(coverage, (approach, members))| {
            let direction = approaches.approaches[approach].direction;
            let snapped = axis_nearness(direction) >= real::cos(AXIS_SNAP);
            Candidate {
                direction: match snapped {
                    true => nearest_axis(direction),
                    false => direction,
                },
                approach,
                members,
                coverage,
                facings: BTreeMap::new(),
                rescued: BTreeSet::new(),
                snapped,
            }
        })
        .collect::<Vec<_>>();
    found.sort_by(|a, b| {
        b.snapped
            .cmp(&a.snapped)
            .then_with(|| order(a.direction, b.direction))
            .then_with(|| a.coverage.cmp(&b.coverage))
    });
    found
}

fn order(a: Vector3, b: Vector3) -> core::cmp::Ordering {
    a.x.total_cmp(&b.x)
        .then(a.y.total_cmp(&b.y))
        .then(a.z.total_cmp(&b.z))
}

fn nearest_axis(d: Vector3) -> Vector3 {
    let a = d.abs();
    match (a.x >= a.y && a.x >= a.z, a.y >= a.z) {
        (true, _) => Vector3::X * d.x.signum(),
        (false, true) => Vector3::Y * d.y.signum(),
        (false, false) => Vector3::Z * d.z.signum(),
    }
}

/// The cosine of the angle between unit `d` and the world axis nearest it.
fn axis_nearness(d: Vector3) -> f64 {
    d.abs().max_element()
}

/// The first candidate, but `of`, one of whose directions is within [`FLIP_TOLERANCE`] of the
/// opposite of one of `of`'s.
fn flipped(candidates: &[Candidate], of: usize) -> Option<usize> {
    let members = &candidates[of].members;
    candidates.iter().enumerate().find_map(|(j, other)| {
        let opposes = j != of
            && other.members.iter().any(|b| {
                members
                    .iter()
                    .any(|a| b.dot(-*a) >= real::cos(FLIP_TOLERANCE))
            });
        opposes.then_some(j)
    })
}

/// What the candidate's direction forms of each face.
fn draft(
    part: &Part,
    groups: &Groups,
    candidate: &Candidate,
    main_mold: bool,
    unjudged: &BTreeSet<FaceKey>,
) -> Draft {
    let facings = &candidate.facings;
    let mut occluded = Vec::new();
    let mut drafted = Vec::new();
    let mut flat = Vec::new();
    for (key, _) in part.faces().filter(|(k, _)| !unjudged.contains(k)) {
        let covers = candidate.coverage.contains(&key);
        let rescued = main_mold && candidate.rescued.contains(&key);
        if !covers && !rescued {
            occluded.push(key);
            continue;
        }
        match facings.get(&key).filter(|f| f.wall()) {
            Some(f) => {
                let (least, most) = f.angles();
                let (min_angle, max_angle) = match covers {
                    true => (least, most),
                    false => (-most, -least),
                };
                drafted.push(DraftedFace {
                    face: key,
                    min_angle,
                    max_angle,
                });
            }
            None => flat.push(key),
        }
    }
    let wall_loops = groups
        .draft_loops
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            l.faces
                .iter()
                .all(|f| facings.get(&f.face).is_some_and(Facing::wall))
        })
        .map(|(i, _)| i)
        .collect();
    Draft {
        direction: candidate.direction,
        approach: candidate.approach,
        main_mold,
        wall_loops,
        occluded,
        drafted,
        flat,
        assigned: Vec::new(),
    }
}

/// How well a draft makes a face, worst first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Quality {
    /// A wall drafted less than [`MIN_DRAFT_ANGLE`] somewhere, or the wrong way.
    UnderDrafted,
    Flat,
    /// A wall drafted at least [`MIN_DRAFT_ANGLE`] everywhere.
    GoodDraft,
}

/// Gives each face to the draft that makes it best, and returns those no draft forms. A later
/// draft takes a face from an earlier one where it makes it better, or as well drafted with a
/// least angle better by [`STEAL_ANGLE_MARGIN`]; it takes one from a main pull only where it
/// drafts it well.
fn assign(drafts: &mut [Draft], part: &Part, unjudged: &BTreeSet<FaceKey>) -> Vec<FaceKey> {
    let qualities = drafts
        .iter()
        .map(|d| {
            d.drafted
                .iter()
                .map(|f| {
                    let quality = match f.min_angle >= MIN_DRAFT_ANGLE {
                        true => Quality::GoodDraft,
                        false => Quality::UnderDrafted,
                    };
                    (f.face, (quality, f.min_angle))
                })
                .chain(
                    d.flat
                        .iter()
                        .map(|&f| (f, (Quality::Flat, f64::NEG_INFINITY))),
                )
                .collect::<BTreeMap<_, _>>()
        })
        .collect::<Vec<_>>();
    let mut unmoldable = Vec::new();
    for (key, _) in part.faces().filter(|(k, _)| !unjudged.contains(k)) {
        let mut best: Option<(usize, Quality, f64)> = None;
        for (i, made) in qualities.iter().enumerate() {
            let Some(&(quality, angle)) = made.get(&key) else {
                continue;
            };
            let takes = best.is_none_or(|(at, best_quality, best_angle)| {
                let off_main =
                    drafts[i].main_mold || !drafts[at].main_mold || quality == Quality::GoodDraft;
                let better = quality > best_quality
                    || (quality == best_quality
                        && quality != Quality::Flat
                        && angle - best_angle > STEAL_ANGLE_MARGIN);
                better && off_main
            });
            if takes {
                best = Some((i, quality, angle));
            }
        }
        match best {
            Some((i, _, _)) => drafts[i].assigned.push(key),
            None => unmoldable.push(key),
        }
    }
    unmoldable
}

/// The unmoldable faces, as the groups of them neighbouring one another, each with what hides it
/// from each draft.
fn undercuts(
    part: &Part,
    approaches: &Approaches,
    drafts: &[Draft],
    unmoldable: &[FaceKey],
    skipped: &mut BTreeMap<FaceKey, crate::FeatureError>,
) -> Vec<MoldUndercut> {
    let mut missing = Vec::new();
    let groups = neighbor_components(part, unmoldable.iter().copied(), &mut missing);
    for s in missing {
        if let Entity::Face(face) = s.entity {
            skipped.entry(face).or_insert(s.error);
        }
    }
    groups
        .into_iter()
        .map(|faces| {
            let blocked_by = drafts
                .iter()
                .map(|d| {
                    let seen = &approaches.approaches[d.approach].visibility;
                    faces
                        .iter()
                        .filter_map(|f| seen.faces.get(f))
                        .flat_map(|f| f.blocked_by.iter().copied())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect()
                })
                .collect();
            MoldUndercut { faces, blocked_by }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(direction: Vector3) -> Candidate {
        Candidate {
            direction,
            approach: 0,
            members: vec![direction],
            coverage: BTreeSet::new(),
            facings: BTreeMap::new(),
            rescued: BTreeSet::new(),
            snapped: true,
        }
    }

    #[test]
    fn a_direction_s_partner_is_the_first_other_one_opposite_it() {
        let found = [Vector3::Z, Vector3::X, -Vector3::Z].map(candidate);
        assert_eq!(flipped(&found, 0), Some(2));
        assert_eq!(flipped(&found, 2), Some(0));
        assert_eq!(flipped(&found, 1), None);
    }
}
