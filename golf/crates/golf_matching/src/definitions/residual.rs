/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Searches near the vertices a fit leaves unmatched for pieces of other definitions that
//! explain them, and near unmatched definitions for definitions occupying the same space.
//!
//! Each search tries the comparison frame and the frame implied by a nearby matched pair, so
//! it still works when the two assemblies were exported in different coordinates.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::part::VertexKey;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;

use super::Confidence;
use super::DefinitionError;
use super::DefinitionGroup;
use super::DefinitionPair;
use super::GroupKind;
use super::MemberEvidence;
use super::PairReason;
use super::PairSource;
use super::ResidualCluster;
use super::Side;
use super::owners::around;
use super::owners::corners;
use super::search::Accepted;
use super::search::Engine;
use crate::LocalFits;

/// A replacing piece must have at least this share of its bounds inside the replaced
/// definition's bounds.
const CONTAIN: f64 = 0.5;
/// A replacing piece's bounds may be at most this many times the replaced bounds' volume.
const GROW: f64 = 2.;
/// The replacing pieces together must cover at least this share of the replaced bounds.
const COVER: f64 = 0.5;

type Bounds = [Point3; 2];

/// A replacing piece near one use: (definition, share of the use's bounds it covers, its
/// after-local to before-local pose, its occurrence).
type Piece = (usize, f64, Rigid<Isometry3>, usize);

fn transformed(by: Rigid<Isometry3>, b: Bounds) -> Bounds {
    around(corners(b).into_iter().map(|p| by * p))
}

fn volume(b: Bounds, floor: f64) -> f64 {
    (0..3).map(|k| (b[1][k] - b[0][k]).max(floor)).product()
}

fn overlap(a: Bounds, b: Bounds, floor: f64) -> f64 {
    let lo = a[0].max(b[0]);
    let hi = a[1].min(b[1]);
    if (0..3).any(|k| lo[k] > hi[k]) {
        return 0.;
    }
    volume([lo, hi], floor)
}

/// The world bounds of every occurrence of one side, sorted by their lowest x.
struct Placed {
    /// (lowest x, occurrence, definition, world bounds)
    boxes: Vec<(f64, usize, usize, Bounds)>,
    widest: f64,
}

impl Placed {
    fn new(engine: &Engine<'_>, side: usize) -> Self {
        let defs = engine.defs[side];
        let mut boxes = Vec::new();
        for (definition, entry) in defs.definitions().iter().enumerate() {
            let Some(local) = definition_bounds(engine, side, definition) else {
                continue;
            };
            for &occurrence in &entry.occurrences {
                if let Some(world) = defs.occurrence_world(occurrence) {
                    let b = transformed(world, local);
                    boxes.push((b[0].x, occurrence, definition, b));
                }
            }
        }
        boxes.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let widest = boxes.iter().map(|b| b.3[1].x - b.3[0].x).fold(0., f64::max);
        Self { boxes, widest }
    }

    /// Occurrences whose bounds meet `query`, with their bounds.
    fn meeting(&self, query: Bounds) -> impl Iterator<Item = (usize, usize, Bounds)> + '_ {
        let start = self
            .boxes
            .partition_point(|b| b.0 < query[0].x - self.widest);
        self.boxes[start..]
            .iter()
            .take_while(move |b| b.0 <= query[1].x)
            .filter(move |b| (0..3).all(|k| b.3[0][k] <= query[1][k] && query[0][k] <= b.3[1][k]))
            .map(|b| (b.1, b.2, b.3))
    }
}

fn definition_bounds(engine: &Engine<'_>, side: usize, definition: usize) -> Option<Bounds> {
    let b = around(
        engine.owners[side].definition_owners[definition]
            .iter()
            .filter_map(|&o| engine.owners[side].owners[o].bounds)
            .flat_map(corners),
    );
    b[0].is_finite().then_some(b)
}

/// Relative frames of fitted pairs, ranked once per pair and side, and the frames chosen for
/// each use.
#[derive(Default)]
struct Frames {
    /// (support, frame), the best-supported first.
    ranked: BTreeMap<FrameKey, Vec<(usize, Rigid<Isometry3>)>>,
    chosen: BTreeMap<(FrameKey, usize), Vec<Rigid<Isometry3>>>,
}

/// A pair's definitions and fit, and the side whose uses are placed.
type FrameKey = (usize, usize, [u64; 7], Side);

/// The (before world, after world) of a use of `side` and a use of the other side.
fn world_pair(
    engine: &Engine<'_>,
    side: Side,
    here: usize,
    there: usize,
) -> Option<(Rigid<Isometry3>, Rigid<Isometry3>)> {
    let s = side as usize;
    let (h, t) = (
        engine.defs[s].occurrence_world(here)?,
        engine.defs[1 - s].occurrence_world(there)?,
    );
    Some(match side {
        Side::Before => (h, t),
        Side::After => (t, h),
    })
}

/// The uses of each side of a pair, at most [`MAX_FRAME_USES`] each.
fn pair_uses<'e>(engine: &'e Engine<'_>, pair: &DefinitionPair, side: Side) -> [&'e [usize]; 2] {
    let s = side as usize;
    let of = |side: usize, definition: usize| {
        let uses = &engine.defs[side].definitions()[definition].occurrences;
        &uses[..uses.len().min(MAX_FRAME_USES)]
    };
    let own = if s == 0 { pair.before } else { pair.after };
    let other = if s == 0 { pair.after } else { pair.before };
    [of(s, own), of(1 - s, other)]
}

/// Whether `relative` places use `use_` of `side` on some use of the other side.
fn places(
    engine: &Engine<'_>,
    side: Side,
    use_: usize,
    others: &[usize],
    relative: Rigid<Isometry3>,
    local: Rigid<Isometry3>,
) -> Result<bool, DefinitionError> {
    for &other in others {
        let Some((a, b)) = world_pair(engine, side, use_, other) else {
            continue;
        };
        let placed = relative.compose(b)?.compose(local.inverse()?)?;
        if engine.options.tolerance.distance(placed, a) <= 1. {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Frames {
    /// The comparison frame and the relative frames from the first use of `side` to each use of
    /// the other side, ranked by how many uses each places; the comparison frame wins ties.
    fn ranked(
        &mut self,
        engine: &Engine<'_>,
        pair: &DefinitionPair,
        side: Side,
        local: Rigid<Isometry3>,
    ) -> Result<&[(usize, Rigid<Isometry3>)], DefinitionError> {
        let key = (
            pair.before,
            pair.after,
            crate::geometry::pose_key(local),
            side,
        );
        if let std::collections::btree_map::Entry::Vacant(entry) = self.ranked.entry(key) {
            let [own, others] = pair_uses(engine, pair, side);
            let mut candidates = vec![engine.options.frame];
            if let Some(&first) = own.first() {
                for &other in others {
                    let Some((a, b)) = world_pair(engine, side, first, other) else {
                        continue;
                    };
                    let relative = a.compose(local)?.compose(b.inverse()?)?;
                    if candidates
                        .iter()
                        .all(|c| engine.options.tolerance.distance(*c, relative) > 1.)
                    {
                        candidates.push(relative);
                    }
                }
            }
            let mut ranked = Vec::new();
            for relative in candidates {
                let mut support = 0;
                for &use_ in own {
                    support += usize::from(places(engine, side, use_, others, relative, local)?);
                }
                ranked.push((support, relative));
            }
            // Stable, so the comparison frame stays first among equals.
            ranked.sort_by_key(|r| std::cmp::Reverse(r.0));
            entry.insert(ranked);
        }
        Ok(&self.ranked[&key])
    }

    /// After-world to before-world maps to try near use `use_` of one side of a fitted pair, at
    /// most [`NEAREST`]: the best-supported ranked frame that places this use, the comparison
    /// frame, and the frame that places the counterpart use nearest it on this use.
    fn for_use(
        &mut self,
        engine: &Engine<'_>,
        pair: &DefinitionPair,
        side: Side,
        use_: usize,
    ) -> Result<Vec<Rigid<Isometry3>>, DefinitionError> {
        let frame = engine.options.frame;
        let Some(local) = pair.fits.as_ref().and_then(|f| f.fits.first().copied()) else {
            return Ok(vec![frame]);
        };
        let key = (
            (
                pair.before,
                pair.after,
                crate::geometry::pose_key(local),
                side,
            ),
            use_,
        );
        if let Some(found) = self.chosen.get(&key) {
            return Ok(found.clone());
        }
        let [own, others] = pair_uses(engine, pair, side);
        let sampled = own.len();
        let mut found = Vec::new();
        let ranked = self.ranked(engine, pair, side, local)?.to_vec();
        let unique_full = ranked.first().filter(|first| {
            first.0 == sampled && ranked.get(1).is_none_or(|second| second.0 < first.0)
        });
        // A frame that alone places every sampled use comes first for every use, including
        // uses beyond the sample, without checking it again.
        if let Some(&(_, relative)) = unique_full {
            found.push(relative);
        } else {
            for (support, relative) in ranked {
                if support > 0 && places(engine, side, use_, others, relative, local)? {
                    found.push(relative);
                    break;
                }
            }
        }
        let mut nearest: Option<(f64, Rigid<Isometry3>)> = None;
        for &other in others {
            let Some((a, b)) = world_pair(engine, side, use_, other) else {
                continue;
            };
            let expected = frame.compose(b)?.compose(local.inverse()?)?;
            let distance = expected.translation().distance(a.translation());
            if nearest.is_none_or(|x| distance < x.0) {
                nearest = Some((distance, a.compose(local)?.compose(b.inverse()?)?));
            }
        }
        for candidate in std::iter::once(frame).chain(nearest.map(|n| n.1)) {
            if found
                .iter()
                .all(|f| engine.options.tolerance.distance(*f, candidate) > 1.)
            {
                found.push(candidate);
            }
        }
        found.truncate(NEAREST);
        self.chosen.insert(key, found.clone());
        Ok(found)
    }
}

/// Splits unmatched vertices into groups joined by edges whose ends are both unmatched.
fn clusters(edges: &[[VertexKey; 2]], vertices: &[VertexKey]) -> Vec<Vec<VertexKey>> {
    let index = vertices
        .iter()
        .enumerate()
        .map(|(i, &v)| (v, i))
        .collect::<BTreeMap<_, _>>();
    let mut parent = (0..vertices.len()).collect::<Vec<_>>();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for [u, v] in edges {
        if let (Some(&i), Some(&j)) = (index.get(u), index.get(v)) {
            let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
            parent[ri.max(rj)] = ri.min(rj);
        }
    }
    let mut groups = BTreeMap::<usize, Vec<VertexKey>>::new();
    for (i, &v) in vertices.iter().enumerate() {
        groups.entry(root(&mut parent, i)).or_default().push(v);
    }
    let mut groups = groups.into_values().collect::<Vec<_>>();
    groups.iter_mut().for_each(|g| g.sort());
    groups.sort_by(|x, y| y.len().cmp(&x.len()).then(x.cmp(y)));
    groups
}

pub(super) fn search(
    engine: &mut Engine<'_>,
    pairs: &mut Vec<DefinitionPair>,
    accepted: &[Accepted],
    [claimed, reserved]: [&[BTreeSet<usize>; 2]; 2],
    groups: &mut Vec<DefinitionGroup>,
) -> Result<(), DefinitionError> {
    let placed = [Placed::new(engine, 0), Placed::new(engine, 1)];
    let mut state = ClusterState::default();
    for entry in accepted {
        let pair = pairs[entry.pair].clone();
        let mut owner_clusters = entry
            .unmatched
            .iter()
            .flat_map(|(side, owner, vertices)| {
                let edges = &engine.owners[*side as usize].owners[*owner].edges;
                clusters(edges, vertices)
                    .into_iter()
                    .map(move |c| (*side, *owner, c))
            })
            .collect::<Vec<_>>();
        // The largest clusters first, from either side.
        owner_clusters.sort_by(|x, y| {
            y.2.len()
                .cmp(&x.2.len())
                .then((x.0 as usize, x.1).cmp(&(y.0 as usize, y.1)))
        });
        engine.work.residual_clusters_dropped += owner_clusters
            .len()
            .saturating_sub(engine.options.max_clusters);
        owner_clusters.truncate(engine.options.max_clusters);
        let mut residuals = Vec::new();
        for (side, owner, cluster) in owner_clusters {
            engine.work.residual_clusters += 1;
            let record = cluster_search(
                engine,
                &pair,
                (side, owner, &cluster),
                &placed,
                reserved,
                &mut state,
            )?;
            residuals.push(record);
        }
        pairs[entry.pair].residuals = residuals;
    }
    groups.extend(std::mem::take(&mut state.found_groups).into_values());
    replacements(engine, pairs, claimed, groups, &placed, &mut state.frames)
}

/// What the cluster searches of all pairs share.
#[derive(Default)]
struct ClusterState {
    /// (side, use, other occurrence, owner, pose) already checked.
    checked: BTreeSet<(Side, usize, usize, usize, [u64; 7])>,
    found_groups: BTreeMap<(Side, usize, usize), DefinitionGroup>,
    frames: Frames,
}

fn cluster_search(
    engine: &mut Engine<'_>,
    pair: &DefinitionPair,
    (side, owner, cluster): (Side, usize, &[VertexKey]),
    placed: &[Placed; 2],
    reserved: &[BTreeSet<usize>; 2],
    state: &mut ClusterState,
) -> Result<ResidualCluster, DefinitionError> {
    let ClusterState {
        checked,
        found_groups,
        frames,
    } = state;
    let s = side as usize;
    let (parent, counterpart) = match side {
        Side::Before => (pair.before, pair.after),
        Side::After => (pair.after, pair.before),
    };
    let part = &engine.owners[s].owners[owner];
    let reach = engine.options.tolerance.position;
    let local = around(
        part.vertices
            .iter()
            .filter(|(key, _)| cluster.binary_search(key).is_ok())
            .map(|(_, p)| part.frame * *p),
    );
    let local = [
        local[0] - Point3::splat(reach),
        local[1] + Point3::splat(reach),
    ];
    let mut record = ResidualCluster {
        side,
        owner: part.owner,
        vertices: cluster.len(),
        explained: 0,
        nearby: 0,
    };
    // Each use of the parent is explained, and grouped, on its own.
    let uses = engine.defs[s].definitions()[parent].occurrences.clone();
    for use_ in uses {
        let mut explained = BTreeSet::new();
        let Some(world) = engine.defs[s].occurrence_world(use_) else {
            continue;
        };
        for frame in frames.for_use(engine, pair, side, use_)? {
            // The cluster in the other side's world.
            let query = match side {
                Side::Before => transformed(frame.inverse()?.compose(world)?, local),
                Side::After => transformed(frame.compose(world)?, local),
            };
            let nearby = placed[1 - s].meeting(query).collect::<Vec<_>>();
            for (other, definition, _) in nearby {
                // Definitions a known relationship reserved are not nominated.
                if definition == counterpart || reserved[1 - s].contains(&definition) {
                    continue;
                }
                record.nearby += 1;
                let Some(other_world) = engine.defs[1 - s].occurrence_world(other) else {
                    continue;
                };
                // After-local to before-local between the two parts.
                let after_to_before = match side {
                    Side::Before => world.inverse()?.compose(frame)?.compose(other_world)?,
                    Side::After => other_world.inverse()?.compose(frame)?.compose(world)?,
                };
                if !checked.insert((
                    side,
                    use_,
                    other,
                    owner,
                    crate::geometry::pose_key(after_to_before),
                )) {
                    continue;
                }
                engine.work.residual_candidates += 1;
                let mut member_vertices = golf_ops::MatchCount::default();
                let mut newly = BTreeSet::new();
                let mut skipped = false;
                let others = engine.owners[1 - s].definition_owners[definition].clone();
                for other_owner in others {
                    let (ob, oa) = match side {
                        Side::Before => (owner, other_owner),
                        Side::After => (other_owner, owner),
                    };
                    let pose = engine.owner_pose(ob, oa, after_to_before)?;
                    let Some(check) = engine.check(ob, oa, pose)? else {
                        skipped = true;
                        break;
                    };
                    let (own, theirs) = match side {
                        Side::Before => (1, 0),
                        Side::After => (0, 1),
                    };
                    let counts = check.coverage[theirs].vertices;
                    member_vertices.matched += counts.matched;
                    member_vertices.total += counts.total;
                    let missing = &check.coverage[own].unmatched_vertices;
                    newly.extend(
                        cluster
                            .iter()
                            .filter(|key| {
                                missing.binary_search(key).is_err() && !explained.contains(*key)
                            })
                            .copied(),
                    );
                }
                let share = if member_vertices.total == 0 {
                    0.
                } else {
                    member_vertices.matched as f64 / member_vertices.total as f64
                };
                // A neighbour that only touches the cluster matches little of itself.
                // A member the budget checked only in part is not evidence.
                if skipped || newly.is_empty() || share < engine.options.strong_share {
                    continue;
                }
                explained.extend(newly.iter().copied());
                let (before, after, occurrences) = match side {
                    Side::Before => (parent, definition, [use_, other]),
                    Side::After => (definition, parent, [other, use_]),
                };
                let group =
                    found_groups
                        .entry((side, parent, use_))
                        .or_insert_with(|| DefinitionGroup {
                            kind: match side {
                                Side::Before => GroupKind::Split,
                                Side::After => GroupKind::Merge,
                            },
                            before: vec![pair.before],
                            after: vec![pair.after],
                            assigned: false,
                            members: Vec::new(),
                            placements: Default::default(),
                        });
                let primary = counterpart_use(engine, pair, side, use_, frame)?;
                for (s, o) in [(0, occurrences[0]), (1, occurrences[1])]
                    .into_iter()
                    .chain(primary.map(|o| (1 - s, o)))
                {
                    if let Err(at) = group.placements[s].binary_search(&o) {
                        group.placements[s].insert(at, o);
                    }
                }
                let list = match side {
                    Side::Before => &mut group.after,
                    Side::After => &mut group.before,
                };
                if !list.contains(&definition) {
                    list.push(definition);
                }
                group.members.push(MemberEvidence {
                    before,
                    after,
                    occurrences,
                    explained: newly.len(),
                    member_vertices,
                });
            }
        }
        record.explained = record.explained.max(explained.len());
    }
    Ok(record)
}

/// The use of the pair's other definition that `frame` and the pair's fit place nearest use
/// `use_` of `side`.
fn counterpart_use(
    engine: &Engine<'_>,
    pair: &DefinitionPair,
    side: Side,
    use_: usize,
    frame: Rigid<Isometry3>,
) -> Result<Option<usize>, DefinitionError> {
    let s = side as usize;
    let (Some(local), Some(here)) = (
        pair.fits.as_ref().and_then(|f| f.fits.first().copied()),
        engine.defs[s].occurrence_world(use_),
    ) else {
        return Ok(None);
    };
    let counterpart = if s == 0 { pair.after } else { pair.before };
    // A = G B inverse(L), so the other side's expected pose follows from this one.
    let expected = match side {
        Side::Before => frame.inverse()?.compose(here)?.compose(local)?,
        Side::After => frame.compose(here)?.compose(local.inverse()?)?,
    };
    let mut best: Option<(f64, usize)> = None;
    for &other in &engine.defs[1 - s].definitions()[counterpart].occurrences {
        let Some(there) = engine.defs[1 - s].occurrence_world(other) else {
            continue;
        };
        let distance = engine.options.tolerance.distance(there, expected);
        if best.is_none_or(|b| distance < b.0) {
            best = Some((distance, other));
        }
    }
    Ok(best.map(|b| b.1))
}

/// The most uses of each side that rank a relative frame by how many uses it places.
const MAX_FRAME_USES: usize = 32;
#[cfg(test)]
pub(super) const MAX_FRAME_USES_FOR_TESTS: usize = MAX_FRAME_USES;

/// The most matched placements whose frames are tried near one unmatched placement.
const NEAREST: usize = 3;

/// Distance between two boxes, zero when they meet.
fn gap(a: Bounds, b: Bounds) -> f64 {
    (0..3)
        .map(|k| (a[0][k] - b[1][k]).max(b[0][k] - a[1][k]).max(0.))
        .map(|d| d * d)
        .sum::<f64>()
        .sqrt()
}

/// After-world to before-world maps to try near an occurrence of an unmatched definition: the
/// comparison frame, and the frames of the matched placements whose bounds are nearest it,
/// each frame once.
fn nearest_frames(
    engine: &Engine<'_>,
    cache: &mut Frames,
    pairs: &[DefinitionPair],
    placed: &Placed,
    side: Side,
    use_: usize,
    bounds: Bounds,
) -> Result<Vec<Rigid<Isometry3>>, DefinitionError> {
    let s = side as usize;
    let mut found = vec![engine.options.frame];
    let Some(here) = engine.defs[s].occurrence_world(use_) else {
        return Ok(found);
    };
    let here = transformed(here, bounds);
    let matched = pairs
        .iter()
        .filter(|p| p.fits.is_some() && p.source != PairSource::PlacementOnly)
        .map(|p| (if s == 0 { p.before } else { p.after }, p))
        .collect::<BTreeMap<_, _>>();
    // An articulated arm can have many links whose boxes intersect a servo's
    // box. Prefer the nearer centres before using input order to break a tie.
    let centre = |b: Bounds| b[0] + (b[1] - b[0]) * 0.5;
    let origin = centre(here);
    let mut nearest = placed
        .boxes
        .iter()
        .filter_map(|(_, occurrence, definition, b)| {
            let pair = matched.get(definition)?;
            Some((
                gap(here, *b),
                origin.distance(centre(*b)),
                *occurrence,
                *pair,
            ))
        })
        .collect::<Vec<_>>();
    nearest.sort_by(|x, y| {
        x.0.total_cmp(&y.0)
            .then_with(|| x.1.total_cmp(&y.1))
            .then_with(|| x.2.cmp(&y.2))
    });
    for (_, _, occurrence, pair) in nearest.into_iter().take(NEAREST) {
        for frame in cache.for_use(engine, pair, side, occurrence)? {
            if found
                .iter()
                .all(|f| engine.options.tolerance.distance(*f, frame) > 1.)
            {
                found.push(frame);
            }
        }
    }
    Ok(found)
}

/// Unmatched definitions occupying the same space as unmatched definitions on the other side:
/// a good check at the placements' relative pose becomes an uncertain pair, and pieces mostly
/// inside the other definition's bounds that together fill them a replacement candidate.
fn replacements(
    engine: &mut Engine<'_>,
    pairs: &mut Vec<DefinitionPair>,
    claimed: &[BTreeSet<usize>; 2],
    groups: &mut Vec<DefinitionGroup>,
    placed: &[Placed; 2],
    frames: &mut Frames,
) -> Result<(), DefinitionError> {
    let mut taken = groups
        .iter()
        .flat_map(|g| {
            g.before
                .iter()
                .map(|&d| (0, d))
                .chain(g.after.iter().map(|&d| (1, d)))
        })
        .collect::<BTreeSet<_>>();
    for p in pairs
        .iter()
        .filter(|p| p.source != PairSource::PlacementOnly)
    {
        taken.insert((0, p.before));
        taken.insert((1, p.after));
    }
    // Placements already in a replacement hypothesis. A definition with spare placements can
    // join further hypotheses.
    let mut used = BTreeSet::<(usize, usize)>::new();
    let open = |taken: &BTreeSet<(usize, usize)>, side: usize, d: usize| {
        !claimed[side].contains(&d) && !taken.contains(&(side, d))
    };
    let floor = engine.options.tolerance.position;
    for side in [Side::Before, Side::After] {
        let s = side as usize;
        for single in 0..engine.defs[s].definitions().len() {
            if !open(&taken, s, single) {
                continue;
            }
            let Some(local) = definition_bounds(engine, s, single) else {
                continue;
            };
            // Members on the other side: best cover, its relative pose, and their placements.
            let mut members = BTreeMap::<usize, (f64, Rigid<Isometry3>, BTreeSet<usize>)>::new();
            let mut single_uses = BTreeSet::new();
            let mut uses = engine.defs[s].definitions()[single].occurrences.clone();
            // A moving neighbour can put a repeated module on top of a different
            // copy. Give uses with only one plausible location first choice. Revisit
            // ambiguous uses without those pieces, retaining only their indices
            // between passes so coincident copies do not require a quadratic table.
            let mut reserved = BTreeSet::new();
            for defer in [true, false] {
                let mut pending = Vec::new();
                for use_ in uses {
                    if used.contains(&(s, use_)) {
                        continue;
                    }
                    let Some(world) = engine.defs[s].occurrence_world(use_) else {
                        continue;
                    };
                    // Each frame proposes its own pieces; the frame covering most is kept for this use.
                    let mut best_frame: Option<(f64, Vec<Piece>)> = None;
                    let mut unique = None;
                    let mut ambiguous = false;
                    for frame in
                        nearest_frames(engine, frames, pairs, &placed[s], side, use_, local)?
                    {
                        let query = match side {
                            Side::Before => transformed(frame.inverse()?.compose(world)?, local),
                            Side::After => transformed(frame.compose(world)?, local),
                        };
                        let size = volume(query, floor);
                        let mut pieces = Vec::new();
                        for (other, definition, bounds) in placed[1 - s].meeting(query) {
                            if reserved.contains(&other)
                                || !open(&taken, 1 - s, definition)
                                || used.contains(&(1 - s, other))
                            {
                                continue;
                            }
                            let piece = volume(bounds, floor);
                            let inside = overlap(query, bounds, floor);
                            if inside < CONTAIN * piece || piece > GROW * size {
                                continue;
                            }
                            let Some(other_world) = engine.defs[1 - s].occurrence_world(other)
                            else {
                                continue;
                            };
                            let after_to_before = match side {
                                Side::Before => {
                                    world.inverse()?.compose(frame)?.compose(other_world)?
                                }
                                Side::After => {
                                    other_world.inverse()?.compose(frame)?.compose(world)?
                                }
                            };
                            pieces.push((
                                definition,
                                (inside / size).min(1.),
                                after_to_before,
                                other,
                            ));
                        }
                        let cover = pieces.iter().map(|p| p.1).sum::<f64>().min(1.);
                        if defer && cover >= COVER {
                            // Compare the dominant piece. Small accessories may be
                            // missing in one frame even at the same location.
                            let dominant = pieces
                                .iter()
                                .max_by(|a, b| a.1.total_cmp(&b.1))
                                .map(|p| p.3);
                            if unique.is_some() && unique != dominant {
                                ambiguous = true;
                                break;
                            }
                            unique = dominant;
                        }
                        if !pieces.is_empty() && best_frame.as_ref().is_none_or(|b| cover > b.0) {
                            best_frame = Some((cover, pieces));
                        }
                    }
                    if ambiguous {
                        pending.push(use_);
                        continue;
                    }
                    let Some((_, pieces)) = best_frame else {
                        continue;
                    };
                    for (definition, cover, after_to_before, other) in pieces {
                        let entry = members.entry(definition).or_insert((
                            cover,
                            after_to_before,
                            BTreeSet::new(),
                        ));
                        if cover > entry.0 {
                            entry.0 = cover;
                            entry.1 = after_to_before;
                        }
                        reserved.insert(other);
                        entry.2.insert(other);
                        single_uses.insert(use_);
                    }
                }
                uses = pending;
                if uses.is_empty() {
                    break;
                }
            }
            if members.is_empty() {
                continue;
            }
            engine.work.residual_candidates += members.len();
            // A member whose geometry matches at its relative pose is an uncertain pair.
            let mut best: Option<(usize, LocalFits, f64)> = None;
            for (&member, (_, local_fit, _)) in &members {
                if taken.contains(&(1 - s, member)) {
                    continue;
                }
                let (b, a) = match side {
                    Side::Before => (single, member),
                    Side::After => (member, single),
                };
                let fits = LocalFits {
                    fits: vec![*local_fit],
                    underconstrained: false,
                    supplied: false,
                };
                let found = engine.evaluate(b, a, Some(&fits))?;
                let share = found.share();
                if !found.budget
                    && share >= engine.options.strong_share
                    && best.as_ref().is_none_or(|x| share > x.2)
                {
                    best = Some((member, fits, share));
                }
            }
            if let Some((member, fits, _)) = best {
                let (b, a) = match side {
                    Side::Before => (single, member),
                    Side::After => (member, single),
                };
                let found = engine.evaluate(b, a, Some(&fits))?;
                let mut reasons = vec![PairReason::Spatial];
                reasons.extend(found.reasons.iter().copied());
                reasons.sort();
                reasons.dedup();
                taken.insert((0, b));
                taken.insert((1, a));
                pairs.push(DefinitionPair {
                    before: b,
                    after: a,
                    source: PairSource::Automatic,
                    confidence: Confidence::Uncertain,
                    geometry: found.geometry,
                    fits: Some(fits),
                    owners: found.owners,
                    vertices: found.vertices,
                    reasons,
                    residuals: Vec::new(),
                    placement_fit: None,
                });
                continue;
            }
            let cover = members.values().map(|m| m.0).sum::<f64>();
            if cover < COVER {
                continue;
            }
            used.extend(single_uses.iter().map(|&u| (s, u)));
            let mut placements: [Vec<usize>; 2] = Default::default();
            placements[s] = single_uses.into_iter().collect();
            placements[1 - s] = members
                .values()
                .flat_map(|m| m.2.iter().copied())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            used.extend(placements[1 - s].iter().map(|&o| (1 - s, o)));
            let others = members.into_keys().collect::<Vec<_>>();
            let (before, after) = match side {
                Side::Before => (vec![single], others),
                Side::After => (others, vec![single]),
            };
            groups.push(DefinitionGroup {
                kind: GroupKind::Replacement,
                before,
                after,
                assigned: false,
                members: Vec::new(),
                placements,
            });
        }
    }
    Ok(())
}
