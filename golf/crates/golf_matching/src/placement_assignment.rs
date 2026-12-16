/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Placement assignment for matched part definitions.
//!
//! Conventions: `A` is a before placement's world pose of its part frame, `B` an after one, `L`
//! a local fit mapping after-local to before-local coordinates and `G` the comparison frame
//! mapping after-world to before-world coordinates. A placement pair is unmoved when `A` equals
//! `G * B * inverse(L)` within the pose tolerance.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_spaces::Isometry3;
use golf_spaces::Rigid;

use crate::PoseTolerance;

/// Most cost matrix cells one connected group of placements may use before its remaining
/// placements are left unassigned and reported as limited.
const DEFAULT_MAX_CELLS: usize = 250_000;

/// The equivalent local fits of one definition pair, each mapping after-local to before-local.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalFits {
    /// Non-empty for a usable pair; every entry is an equally valid fit.
    pub fits: Vec<Rigid<Isometry3>>,
    /// The fits leave rotation undetermined, so placements compare translation only.
    pub underconstrained: bool,
    /// The caller supplied the fit; no search produced it.
    pub supplied: bool,
}

impl LocalFits {
    /// One fit the caller supplied, used as it is.
    pub fn supplied(fit: Rigid<Isometry3>) -> Self {
        Self {
            fits: vec![fit],
            underconstrained: false,
            supplied: true,
        }
    }
}

/// One placement of a comparison definition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The occurrence ordinal on its side; unique per side.
    pub occurrence: usize,
    /// The comparison definition this occurrence places.
    pub definition: usize,
    /// World pose of the part frame, composed through the occurrence path.
    pub world: Rigid<Isometry3>,
}

/// A matched definition pair whose placements may be paired.
#[derive(Clone, Debug, PartialEq)]
pub struct FittedPair {
    pub before: usize,
    pub after: usize,
    pub fits: LocalFits,
}

/// An occurrence pair the caller assigned explicitly.
#[derive(Clone, Debug, PartialEq)]
pub struct ReservedPair {
    pub before: usize,
    pub after: usize,
    /// `None` uses the fits of the pair of the two occurrences' definitions.
    pub fits: Option<LocalFits>,
}

/// How the caller chose the comparison frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FrameChoice {
    Identity,
    /// An explicit after-world to before-world transform.
    Transform(Rigid<Isometry3>),
    /// Two occurrences, before and after, that did not move.
    Anchor {
        before: usize,
        after: usize,
        /// The anchor's local fit; required when its definition pair has no unique constrained
        /// fit.
        local: Option<Rigid<Isometry3>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameOrigin {
    Identity,
    Explicit,
    Anchor { before: usize, after: usize },
}

/// The frame placements are compared in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComparisonFrame {
    pub after_to_before: Rigid<Isometry3>,
    pub source: FrameOrigin,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PlacementError {
    #[error("{side} occurrence {occurrence} is not among the compared placements")]
    UnknownOccurrence {
        side: PlacementSide,
        occurrence: usize,
    },
    #[error("{side} occurrence {occurrence} is listed more than once")]
    DuplicateOccurrence {
        side: PlacementSide,
        occurrence: usize,
    },
    #[error("{side} occurrence {occurrence} is claimed by more than one assignment")]
    DuplicateReservation {
        side: PlacementSide,
        occurrence: usize,
    },
    #[error(
        "before occurrence {before} and after occurrence {after} have no fitted definition pair; supply a local transform"
    )]
    NoFit { before: usize, after: usize },
    #[error("definition pair ({before}, {after}) has no fits")]
    EmptyFits { before: usize, after: usize },
    #[error("definition pair ({before}, {after}) is listed more than once")]
    DuplicatePair { before: usize, after: usize },
    #[error(
        "the anchor's part has {fits} equivalent local fits; supply the anchor's local transform"
    )]
    AmbiguousAnchor { fits: usize },
    #[error(
        "the anchor's part does not constrain rotation; supply the anchor's local transform or choose another anchor"
    )]
    UnderconstrainedAnchor,
    #[error("{0}")]
    Placement(#[from] golf_spaces::PlacementError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlacementSide {
    Before,
    After,
}

impl std::fmt::Display for PlacementSide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PlacementSide::Before => "before",
            PlacementSide::After => "after",
        })
    }
}

/// Everything [`assign_placements`] reads.
#[derive(Clone, Copy, Debug)]
pub struct PlacementProblem<'a> {
    pub before: &'a [Placement],
    pub after: &'a [Placement],
    pub pairs: &'a [FittedPair],
    pub reserved: &'a [ReservedPair],
    /// Occurrences that automatic assignment must not use, such as members of explicit placement
    /// groups and declared additions or removals.
    pub excluded: [&'a [usize]; 2],
    pub frame: &'a ComparisonFrame,
    pub tolerance: PoseTolerance,
    pub limits: AssignmentLimits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssignmentLimits {
    /// Most cost matrix cells for one connected group of unassigned placements.
    pub max_cells: usize,
}

impl Default for AssignmentLimits {
    fn default() -> Self {
        Self {
            max_cells: DEFAULT_MAX_CELLS,
        }
    }
}

/// One before placement paired with one after placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacementPair {
    pub before: usize,
    pub after: usize,
    /// Index into the problem's pairs; `None` for a reservation with its own fit.
    pub fitted_pair: Option<usize>,
    /// The chosen local fit, after-local to before-local.
    pub fit: Rigid<Isometry3>,
    /// The part's motion in before-world coordinates: `G * B * inverse(L) * inverse(A)`.
    pub world_movement: Rigid<Isometry3>,
    /// Distance between the origins of `A` and `G * B * inverse(L)`, independent of where the
    /// world origin is.
    pub translation: f64,
    /// Rotation angle between `A` and `G * B * inverse(L)`, in radians.
    pub angle: f64,
    pub moved: bool,
    /// `PoseTolerance::distance` between `A` and `G * B * inverse(L)`, or the translation
    /// distance over the position tolerance when rotation is undetermined.
    pub cost: f64,
    /// The fit leaves rotation undetermined, so `moved` reflects translation only.
    pub rotation_uncertain: bool,
    pub reserved: bool,
}

/// Placements left without a counterpart, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unassigned {
    /// No fitted definition pair reaches this placement.
    NoCounterpart,
    /// Every compatible counterpart was assigned elsewhere.
    Surplus,
    /// The assignment limit stopped before this placement's group was solved.
    Limited,
    /// The caller excluded the occurrence.
    Excluded,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssignmentWork {
    pub groups: usize,
    pub cost_evaluations: usize,
    pub matrix_cells: usize,
    /// Pairs taken within tolerance before the optimal assignment.
    pub unmoved_pairs: usize,
    pub limited_groups: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacementAssignment {
    /// Sorted by after occurrence.
    pub pairs: Vec<PlacementPair>,
    /// Sorted by occurrence.
    pub unassigned_before: Vec<(usize, Unassigned)>,
    pub unassigned_after: Vec<(usize, Unassigned)>,
    pub work: AssignmentWork,
}

impl ComparisonFrame {
    pub const IDENTITY: Self = Self {
        after_to_before: Rigid::IDENTITY,
        source: FrameOrigin::Identity,
    };

    /// Resolves `request`; an anchor gives `G = A * L * inverse(B)`.
    ///
    /// # Errors
    ///
    /// For an anchor occurrence that is not placed, has no fitted pair, or whose fit is ambiguous
    /// or leaves rotation free while no local transform is supplied.
    pub fn resolve(
        request: FrameChoice,
        before: &[Placement],
        after: &[Placement],
        pairs: &[FittedPair],
    ) -> Result<Self, PlacementError> {
        match request {
            FrameChoice::Identity => Ok(Self::IDENTITY),
            FrameChoice::Transform(after_to_before) => Ok(Self {
                after_to_before,
                source: FrameOrigin::Explicit,
            }),
            FrameChoice::Anchor {
                before: a,
                after: b,
                local,
            } => {
                fn find(
                    placements: &[Placement],
                    side: PlacementSide,
                    occurrence: usize,
                ) -> Result<&Placement, PlacementError> {
                    placements
                        .iter()
                        .find(|p| p.occurrence == occurrence)
                        .ok_or(PlacementError::UnknownOccurrence { side, occurrence })
                }
                let old = find(before, PlacementSide::Before, a)?;
                let new = find(after, PlacementSide::After, b)?;
                let fit = match local {
                    Some(fit) => fit,
                    None => {
                        let pair = pairs
                            .iter()
                            .find(|p| p.before == old.definition && p.after == new.definition)
                            .ok_or(PlacementError::NoFit {
                                before: a,
                                after: b,
                            })?;
                        if pair.fits.underconstrained {
                            return Err(PlacementError::UnderconstrainedAnchor);
                        }
                        match pair.fits.fits.as_slice() {
                            [fit] => *fit,
                            fits => {
                                return Err(PlacementError::AmbiguousAnchor { fits: fits.len() });
                            }
                        }
                    }
                };
                Ok(Self {
                    after_to_before: old.world.compose(fit)?.compose(new.world.inverse()?)?,
                    source: FrameOrigin::Anchor {
                        before: a,
                        after: b,
                    },
                })
            }
        }
    }

    /// `G * B`: an after world pose in before-world coordinates.
    pub fn to_before(
        &self,
        after_world: Rigid<Isometry3>,
    ) -> Result<Rigid<Isometry3>, PlacementError> {
        Ok(self.after_to_before.compose(after_world)?)
    }

    /// `inverse(G) * A`: a before world pose in after-world coordinates, for showing removed
    /// originals in the after assembly.
    pub fn to_after(
        &self,
        before_world: Rigid<Isometry3>,
    ) -> Result<Rigid<Isometry3>, PlacementError> {
        Ok(self.after_to_before.inverse()?.compose(before_world)?)
    }
}

/// The after-world to before-world transform for one placement group: the group's own transform
/// when given, which replaces the assembly frame rather than composing with it.
pub fn group_frame(
    assembly: &ComparisonFrame,
    group: Option<Rigid<Isometry3>>,
) -> Rigid<Isometry3> {
    group.unwrap_or(assembly.after_to_before)
}

/// `inverse(A) * G * B`: the after-local to before-local transform of one member pair in a group
/// aligned by `group` (after-world to before-world).
pub fn member_local_fit(
    before_world: Rigid<Isometry3>,
    after_world: Rigid<Isometry3>,
    group: Rigid<Isometry3>,
) -> Result<Rigid<Isometry3>, PlacementError> {
    Ok(before_world
        .inverse()?
        .compose(group)?
        .compose(after_world)?)
}

/// `B * inverse(L)`: the after-world pose for geometry in before-local coordinates, to show
/// a before-local result at the after placement.
pub fn before_local_in_after(
    after_world: Rigid<Isometry3>,
    fit: Rigid<Isometry3>,
) -> Result<Rigid<Isometry3>, PlacementError> {
    Ok(after_world.compose(fit.inverse()?)?)
}

/// Pairs placements of matched definitions: explicit reservations first, then, within each
/// connected group of definitions, the most pairs with the least summed cost, with ties broken
/// by occurrence order. Runs no geometric fit.
///
/// # Errors
///
/// For unknown or repeated occurrences, repeated definition pairs, empty fits, reservations that
/// claim an occurrence twice or have no fit, and transforms that leave the finite range.
pub fn assign_placements(
    problem: &PlacementProblem,
) -> Result<PlacementAssignment, PlacementError> {
    Assigner::new(problem)?.run()
}

struct Prepared {
    pair: usize,
    inverse: Vec<Rigid<Isometry3>>,
}

struct Assigner<'a> {
    problem: &'a PlacementProblem<'a>,
    before: BTreeMap<usize, &'a Placement>,
    after: BTreeMap<usize, &'a Placement>,
    /// Keyed by (before definition, after definition).
    pairs: BTreeMap<(usize, usize), Prepared>,
    work: AssignmentWork,
}

/// The cheapest fit for one placement pair.
struct Scored {
    fit: usize,
    cost: f64,
}

impl<'a> Assigner<'a> {
    fn new(problem: &'a PlacementProblem<'a>) -> Result<Self, PlacementError> {
        let index = |placements: &'a [Placement], side| {
            placements.iter().try_fold(BTreeMap::new(), |mut map, p| {
                if map.insert(p.occurrence, p).is_some() {
                    return Err(PlacementError::DuplicateOccurrence {
                        side,
                        occurrence: p.occurrence,
                    });
                }
                Ok(map)
            })
        };
        let before = index(problem.before, PlacementSide::Before)?;
        let after = index(problem.after, PlacementSide::After)?;
        let pairs =
            problem
                .pairs
                .iter()
                .enumerate()
                .try_fold(BTreeMap::new(), |mut map, (i, pair)| {
                    if pair.fits.fits.is_empty() {
                        return Err(PlacementError::EmptyFits {
                            before: pair.before,
                            after: pair.after,
                        });
                    }
                    let inverse = pair
                        .fits
                        .fits
                        .iter()
                        .map(|fit| fit.inverse())
                        .collect::<Result<_, _>>()?;
                    if map
                        .insert((pair.before, pair.after), Prepared { pair: i, inverse })
                        .is_some()
                    {
                        return Err(PlacementError::DuplicatePair {
                            before: pair.before,
                            after: pair.after,
                        });
                    }
                    Ok(map)
                })?;
        Ok(Self {
            problem,
            before,
            after,
            pairs,
            work: AssignmentWork::default(),
        })
    }

    fn run(mut self) -> Result<PlacementAssignment, PlacementError> {
        let frame = self.problem.frame.after_to_before;
        let mut claimed = [BTreeSet::new(), BTreeSet::new()];
        let mut pairs = Vec::new();
        for reserved in self.problem.reserved {
            let old = self.placement(PlacementSide::Before, reserved.before)?;
            let new = self.placement(PlacementSide::After, reserved.after)?;
            [
                (PlacementSide::Before, reserved.before),
                (PlacementSide::After, reserved.after),
            ]
            .into_iter()
            .zip(claimed.iter_mut())
            .try_for_each(|((side, occurrence), claimed)| {
                claimed
                    .insert(occurrence)
                    .then_some(())
                    .ok_or(PlacementError::DuplicateReservation { side, occurrence })
            })?;
            let in_frame = frame.compose(new.world)?;
            let pair = match &reserved.fits {
                Some(fits) => {
                    let inverse = fits
                        .fits
                        .iter()
                        .map(|fit| fit.inverse())
                        .collect::<Result<Vec<_>, _>>()?;
                    if inverse.is_empty() {
                        return Err(PlacementError::NoFit {
                            before: reserved.before,
                            after: reserved.after,
                        });
                    }
                    let scored = score(
                        self.problem.tolerance,
                        &mut self.work.cost_evaluations,
                        old,
                        in_frame,
                        &inverse,
                        fits.underconstrained,
                    )?;
                    self.pair(old, new, in_frame, None, fits, &inverse, scored, true)?
                }
                None => {
                    let prepared = self.pairs.get(&(old.definition, new.definition)).ok_or(
                        PlacementError::NoFit {
                            before: reserved.before,
                            after: reserved.after,
                        },
                    )?;
                    let fits = &self.problem.pairs[prepared.pair].fits;
                    let scored = score(
                        self.problem.tolerance,
                        &mut self.work.cost_evaluations,
                        old,
                        in_frame,
                        &prepared.inverse,
                        fits.underconstrained,
                    )?;
                    self.pair(
                        old,
                        new,
                        in_frame,
                        Some(prepared.pair),
                        fits,
                        &prepared.inverse,
                        scored,
                        true,
                    )?
                }
            };
            pairs.push(pair);
        }
        let mut unassigned = [BTreeMap::new(), BTreeMap::new()];
        [(PlacementSide::Before, 0), (PlacementSide::After, 1)]
            .into_iter()
            .try_for_each(|(side, i)| {
                self.problem.excluded[i].iter().try_for_each(|&occurrence| {
                    self.placement(side, occurrence)?;
                    if claimed[i].contains(&occurrence) {
                        return Err(PlacementError::DuplicateReservation { side, occurrence });
                    }
                    unassigned[i].insert(occurrence, Unassigned::Excluded);
                    Ok(())
                })
            })?;
        let open = |placements: &BTreeMap<usize, &'a Placement>, i: usize| {
            placements
                .values()
                .copied()
                .filter(|p| {
                    !claimed[i].contains(&p.occurrence)
                        && !unassigned[i].contains_key(&p.occurrence)
                })
                .collect::<Vec<_>>()
        };
        let open_before = open(&self.before, 0);
        let open_after = open(&self.after, 1);
        for (old, new) in self.groups(&open_before, &open_after) {
            self.solve(&old, &new, &mut pairs, &mut unassigned)?;
        }
        pairs.sort_by_key(|pair| pair.after);
        let [before, after] = unassigned.map(|map| map.into_iter().collect());
        Ok(PlacementAssignment {
            pairs,
            unassigned_before: before,
            unassigned_after: after,
            work: self.work,
        })
    }

    fn placement(
        &self,
        side: PlacementSide,
        occurrence: usize,
    ) -> Result<&'a Placement, PlacementError> {
        match side {
            PlacementSide::Before => &self.before,
            PlacementSide::After => &self.after,
        }
        .get(&occurrence)
        .copied()
        .ok_or(PlacementError::UnknownOccurrence { side, occurrence })
    }

    /// Splits the open placements into groups whose definitions are connected by fitted pairs.
    /// Placements whose definition has no pair form groups with an empty other side.
    fn groups(
        &mut self,
        before: &[&'a Placement],
        after: &[&'a Placement],
    ) -> Vec<(Vec<&'a Placement>, Vec<&'a Placement>)> {
        // Definitions as nodes: before definition d is node (0, d), after (1, d).
        let mut parent = BTreeMap::<(u8, usize), (u8, usize)>::new();
        fn root(parent: &mut BTreeMap<(u8, usize), (u8, usize)>, node: (u8, usize)) -> (u8, usize) {
            let mut current = node;
            while let Some(&next) = parent.get(&current) {
                if next == current {
                    break;
                }
                current = next;
            }
            parent.insert(node, current);
            current
        }
        before.iter().for_each(|p| {
            parent.entry((0, p.definition)).or_insert((0, p.definition));
        });
        after.iter().for_each(|p| {
            parent.entry((1, p.definition)).or_insert((1, p.definition));
        });
        self.pairs.keys().for_each(|&(b, a)| {
            if parent.contains_key(&(0, b)) && parent.contains_key(&(1, a)) {
                let x = root(&mut parent, (0, b));
                let y = root(&mut parent, (1, a));
                if x != y {
                    parent.insert(x.max(y), x.min(y));
                }
            }
        });
        let mut groups = BTreeMap::<(u8, usize), (Vec<_>, Vec<_>)>::new();
        before.iter().for_each(|&p| {
            let key = root(&mut parent, (0, p.definition));
            groups.entry(key).or_default().0.push(p);
        });
        after.iter().for_each(|&p| {
            let key = root(&mut parent, (1, p.definition));
            groups.entry(key).or_default().1.push(p);
        });
        self.work.groups += groups.len();
        groups.into_values().collect()
    }

    fn solve(
        &mut self,
        old: &[&'a Placement],
        new: &[&'a Placement],
        pairs: &mut Vec<PlacementPair>,
        unassigned: &mut [BTreeMap<usize, Unassigned>; 2],
    ) -> Result<(), PlacementError> {
        if old.is_empty() || new.is_empty() {
            old.iter()
                .for_each(|p| _ = unassigned[0].insert(p.occurrence, Unassigned::NoCounterpart));
            new.iter()
                .for_each(|p| _ = unassigned[1].insert(p.occurrence, Unassigned::NoCounterpart));
            return Ok(());
        }
        let frame = self.problem.frame.after_to_before;
        let in_frame = new
            .iter()
            .map(|p| frame.compose(p.world))
            .collect::<Result<Vec<_>, _>>()?;
        let mut taken = [vec![false; old.len()], vec![false; new.len()]];
        let definitions = [
            old.iter().map(|p| p.definition).collect::<BTreeSet<_>>(),
            new.iter().map(|p| p.definition).collect::<BTreeSet<_>>(),
        ];
        if let ([b], [a]) = (
            definitions[0].iter().collect::<Vec<_>>().as_slice(),
            definitions[1].iter().collect::<Vec<_>>().as_slice(),
        ) && let Some(prepared) = self.pairs.get(&(**b, **a))
            && prepared.inverse.len() == 1
        {
            self.take_coincident(old, new, &in_frame, prepared.pair, &mut taken, pairs)?;
        }
        let rows = (0..old.len()).filter(|&i| !taken[0][i]).collect::<Vec<_>>();
        let columns = (0..new.len()).filter(|&j| !taken[1][j]).collect::<Vec<_>>();
        if rows.is_empty() || columns.is_empty() {
            rows.iter()
                .for_each(|&i| _ = unassigned[0].insert(old[i].occurrence, Unassigned::Surplus));
            columns
                .iter()
                .for_each(|&j| _ = unassigned[1].insert(new[j].occurrence, Unassigned::Surplus));
            return Ok(());
        }
        let cells = rows.len().saturating_mul(columns.len());
        if cells > self.problem.limits.max_cells {
            self.work.limited_groups += 1;
            rows.iter()
                .for_each(|&i| _ = unassigned[0].insert(old[i].occurrence, Unassigned::Limited));
            columns
                .iter()
                .for_each(|&j| _ = unassigned[1].insert(new[j].occurrence, Unassigned::Limited));
            return Ok(());
        }
        self.work.matrix_cells += cells;
        let mut scored = Vec::with_capacity(cells);
        for &i in &rows {
            for &j in &columns {
                scored.push(
                    match self.pairs.get(&(old[i].definition, new[j].definition)) {
                        Some(prepared) => {
                            let underconstrained =
                                self.problem.pairs[prepared.pair].fits.underconstrained;
                            Some(score(
                                self.problem.tolerance,
                                &mut self.work.cost_evaluations,
                                old[i],
                                in_frame[j],
                                &prepared.inverse,
                                underconstrained,
                            )?)
                        }
                        None => None,
                    },
                );
            }
        }
        // A missing edge costs more than any set of real edges, so the optimum uses the most
        // real edges first and the least summed cost among those.
        let penalty = 1.
            + rows
                .iter()
                .enumerate()
                .map(|(r, _)| {
                    scored[r * columns.len()..(r + 1) * columns.len()]
                        .iter()
                        .flatten()
                        .map(|s| s.cost)
                        .fold(0., f64::max)
                })
                .sum::<f64>();
        let costs = scored
            .iter()
            .map(|s| s.as_ref().map_or(penalty, |s| s.cost))
            .collect::<Vec<_>>();
        let assignment = minimum_assignment(rows.len(), columns.len(), &costs);
        let mut used = vec![false; columns.len()];
        for (r, &i) in rows.iter().enumerate() {
            let chosen =
                assignment[r].and_then(|c| Some((c, scored[r * columns.len() + c].as_ref()?)));
            match chosen {
                Some((c, s)) => {
                    used[c] = true;
                    let j = columns[c];
                    let prepared = &self.pairs[&(old[i].definition, new[j].definition)];
                    let fits = &self.problem.pairs[prepared.pair].fits;
                    pairs.push(self.pair(
                        old[i],
                        new[j],
                        in_frame[j],
                        Some(prepared.pair),
                        fits,
                        &prepared.inverse,
                        Scored {
                            fit: s.fit,
                            cost: s.cost,
                        },
                        false,
                    )?);
                }
                None => _ = unassigned[0].insert(old[i].occurrence, Unassigned::Surplus),
            }
        }
        columns
            .iter()
            .zip(used)
            .filter(|(_, used)| !used)
            .for_each(|(&j, _)| _ = unassigned[1].insert(new[j].occurrence, Unassigned::Surplus));
        Ok(())
    }

    /// Pairs placements whose poses coincide within rounding, in occurrence order, before the
    /// optimal assignment, so a reordered set of unchanged placements never reaches the cost
    /// matrix. Only for a group with one definition pair and one fit: there the cost is a metric
    /// and the placements complete a bipartite graph, so exchanging a coincident pair into any
    /// assignment never raises its total beyond rounding.
    fn take_coincident(
        &mut self,
        old: &[&'a Placement],
        new: &[&'a Placement],
        in_frame: &[Rigid<Isometry3>],
        pair: usize,
        taken: &mut [Vec<bool>; 2],
        pairs: &mut Vec<PlacementPair>,
    ) -> Result<(), PlacementError> {
        let fitted = &self.problem.pairs[pair];
        let prepared = &self.pairs[&(fitted.before, fitted.after)];
        let inverse = prepared.inverse[0];
        let cell = self.problem.tolerance.position;
        let key = |p: golf_spaces::Vector3| {
            let q = |x: f64| (x / cell).floor() as i64;
            [q(p.x), q(p.y), q(p.z)]
        };
        let grid = old.iter().enumerate().fold(
            BTreeMap::<[i64; 3], Vec<usize>>::new(),
            |mut grid, (i, p)| {
                grid.entry(key(p.world.translation())).or_default().push(i);
                grid
            },
        );
        for (j, new_placement) in new.iter().enumerate() {
            let expected = in_frame[j].compose(inverse)?;
            let position = expected.translation();
            let [x, y, z] = key(position);
            let mut found = None;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let Some(cell) = grid.get(&[x + dx, y + dy, z + dz]) else {
                            continue;
                        };
                        for &i in cell {
                            if taken[0][i] || found.is_some_and(|f: usize| f < i) {
                                continue;
                            }
                            self.work.cost_evaluations += 1;
                            if coincide(old[i].world, expected, fitted.fits.underconstrained) {
                                found = Some(i);
                            }
                        }
                    }
                }
            }
            if let Some(i) = found {
                taken[0][i] = true;
                taken[1][j] = true;
                self.work.unmoved_pairs += 1;
                let scored = score(
                    self.problem.tolerance,
                    &mut self.work.cost_evaluations,
                    old[i],
                    in_frame[j],
                    &prepared.inverse,
                    fitted.fits.underconstrained,
                )?;
                pairs.push(self.pair(
                    old[i],
                    new_placement,
                    in_frame[j],
                    Some(pair),
                    &fitted.fits,
                    &prepared.inverse,
                    scored,
                    false,
                )?);
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn pair(
        &self,
        old: &Placement,
        new: &Placement,
        in_frame: Rigid<Isometry3>,
        fitted_pair: Option<usize>,
        fits: &LocalFits,
        inverse: &[Rigid<Isometry3>],
        scored: Scored,
        reserved: bool,
    ) -> Result<PlacementPair, PlacementError> {
        let expected = in_frame.compose(inverse[scored.fit])?;
        let world_movement = expected.compose(old.world.inverse()?)?;
        Ok(PlacementPair {
            before: old.occurrence,
            after: new.occurrence,
            fitted_pair,
            fit: fits.fits[scored.fit],
            world_movement,
            translation: old.world.translation().distance(expected.translation()),
            angle: golf_spaces::rotation_distance(old.world.rotation(), expected.rotation()),
            moved: scored.cost > 1.,
            cost: scored.cost,
            rotation_uncertain: fits.underconstrained,
            reserved,
        })
    }
}

/// Most transforms composed into one compared pose, which bounds the rounding two equal poses
/// reached along different paths can differ by.
const COMPOSED_TERMS: usize = 16;

/// `a` and `b` are equal within the rounding of composing them; rotation is ignored when it is
/// undetermined.
fn coincide(a: Rigid<Isometry3>, b: Rigid<Isometry3>, underconstrained: bool) -> bool {
    let size = a
        .translation()
        .abs()
        .max_element()
        .max(b.translation().abs().max_element());
    a.translation().distance(b.translation()) <= golf_spaces::rounding::over(COMPOSED_TERMS, size)
        && (underconstrained
            || golf_spaces::rotation_distance(a.rotation(), b.rotation())
                <= golf_spaces::rounding::over(COMPOSED_TERMS, 1.))
}

fn score(
    tolerance: PoseTolerance,
    evaluations: &mut usize,
    old: &Placement,
    in_frame: Rigid<Isometry3>,
    inverse: &[Rigid<Isometry3>],
    underconstrained: bool,
) -> Result<Scored, PlacementError> {
    let mut best: Option<Scored> = None;
    for (fit, inverse) in inverse.iter().enumerate() {
        *evaluations += 1;
        let expected = in_frame.compose(*inverse)?;
        let cost = if underconstrained {
            old.world.translation().distance(expected.translation()) / tolerance.position
        } else {
            tolerance.distance(old.world, expected)
        };
        if best.as_ref().is_none_or(|b| cost < b.cost) {
            best = Some(Scored { fit, cost });
        }
    }
    best.ok_or(PlacementError::EmptyFits {
        before: old.definition,
        after: usize::MAX,
    })
}

/// The assignment of rows to columns minimising the summed cost of a complete `rows` by
/// `columns` matrix in row-major order, with every row or every column assigned. Returns each
/// row's column.
fn minimum_assignment(rows: usize, columns: usize, costs: &[f64]) -> Vec<Option<usize>> {
    if rows > columns {
        let transposed = (0..columns)
            .flat_map(|c| (0..rows).map(move |r| costs[r * columns + c]))
            .collect::<Vec<_>>();
        let by_column = minimum_assignment(columns, rows, &transposed);
        let mut by_row = vec![None; rows];
        by_column.iter().enumerate().for_each(|(c, r)| {
            if let Some(r) = r {
                by_row[*r] = Some(c);
            }
        });
        return by_row;
    }
    // Hungarian algorithm with potentials, rows <= columns, 1-based with column 0 as a sentinel.
    let n = rows;
    let m = columns;
    let mut u = vec![0.; n + 1];
    let mut v = vec![0.; m + 1];
    let mut matched = vec![0usize; m + 1];
    let mut way = vec![0usize; m + 1];
    for i in 1..=n {
        matched[0] = i;
        let mut j0 = 0;
        let mut minimum = vec![f64::INFINITY; m + 1];
        let mut used = vec![false; m + 1];
        loop {
            used[j0] = true;
            let i0 = matched[j0];
            let mut delta = f64::INFINITY;
            let mut j1 = 0;
            for j in 1..=m {
                if used[j] {
                    continue;
                }
                let current = costs[(i0 - 1) * m + (j - 1)] - u[i0] - v[j];
                if current < minimum[j] {
                    minimum[j] = current;
                    way[j] = j0;
                }
                if minimum[j] < delta {
                    delta = minimum[j];
                    j1 = j;
                }
            }
            for j in 0..=m {
                if used[j] {
                    u[matched[j]] += delta;
                    v[j] -= delta;
                } else {
                    minimum[j] -= delta;
                }
            }
            j0 = j1;
            if matched[j0] == 0 {
                break;
            }
        }
        loop {
            let j1 = way[j0];
            matched[j0] = matched[j1];
            j0 = j1;
            if j0 == 0 {
                break;
            }
        }
    }
    let mut by_row = vec![None; n];
    (1..=m).for_each(|j| {
        if matched[j] != 0 {
            by_row[matched[j] - 1] = Some(j - 1);
        }
    });
    by_row
}

#[cfg(test)]
mod tests {
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;

    use super::*;

    fn pose(translation: [f64; 3], axis: Vector3, angle: f64) -> Rigid<Isometry3> {
        Rigid::new(Isometry3::from_parts(
            Vector3::from_array(translation),
            Rotation3::from_axis_angle(axis, angle),
        ))
        .expect("test poses are rigid")
    }

    fn at(x: f64) -> Rigid<Isometry3> {
        pose([x, 0., 0.], Vector3::Z, 0.)
    }

    fn placements(definition: usize, poses: &[Rigid<Isometry3>], first: usize) -> Vec<Placement> {
        poses
            .iter()
            .enumerate()
            .map(|(i, &world)| Placement {
                occurrence: first + i,
                definition,
                world,
            })
            .collect()
    }

    fn identity_pair(before: usize, after: usize) -> FittedPair {
        FittedPair {
            before,
            after,
            fits: LocalFits {
                fits: vec![Rigid::IDENTITY],
                underconstrained: false,
                supplied: false,
            },
        }
    }

    fn solve(
        before: &[Placement],
        after: &[Placement],
        pairs: &[FittedPair],
        frame: &ComparisonFrame,
    ) -> PlacementAssignment {
        assign_placements(&PlacementProblem {
            before,
            after,
            pairs,
            reserved: &[],
            excluded: [&[], &[]],
            frame,
            tolerance: PoseTolerance::default(),
            limits: AssignmentLimits::default(),
        })
        .expect("the problem is valid")
    }

    fn matched(assignment: &PlacementAssignment) -> Vec<(usize, usize, bool)> {
        assignment
            .pairs
            .iter()
            .map(|p| (p.before, p.after, p.moved))
            .collect()
    }

    #[test]
    fn permuted_unchanged_set_has_no_moves() {
        let poses = [at(0.), at(10.), at(20.), at(30.)];
        let before = placements(0, &poses, 0);
        let after = placements(0, &[poses[2], poses[0], poses[3], poses[1]], 10);
        let result = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        assert_eq!(
            matched(&result),
            vec![
                (2, 10, false),
                (0, 11, false),
                (3, 12, false),
                (1, 13, false)
            ]
        );
        assert_eq!(result.work.unmoved_pairs, 4);
        assert_eq!(result.work.matrix_cells, 0);
    }

    #[test]
    fn greedy_counterexample_minimises_total_translation() {
        let before = placements(0, &[at(0.), at(10.)], 0);
        let after = placements(0, &[at(6.), at(11.)], 10);
        let result = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        assert_eq!(matched(&result), vec![(0, 10, true), (1, 11, true)]);
        let translation = result
            .pairs
            .iter()
            .map(|p| p.world_movement.translation().length())
            .sum::<f64>();
        assert!(
            (translation - 7.).abs() <= 1e-12,
            "total translation {translation}"
        );
    }

    #[test]
    fn one_moved_instance_among_copies() {
        let before = placements(0, &[at(0.), at(10.), at(20.)], 0);
        let after = placements(0, &[at(20.), at(0.), at(15.)], 10);
        let result = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        assert_eq!(
            matched(&result),
            vec![(2, 10, false), (0, 11, false), (1, 12, true)]
        );
    }

    #[test]
    fn unequal_counts_report_surplus() {
        let before = placements(0, &[at(0.), at(10.), at(20.)], 0);
        let after = placements(0, &[at(10.), at(21.)], 10);
        let result = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        assert_eq!(matched(&result), vec![(1, 10, false), (2, 11, true)]);
        assert_eq!(result.unassigned_before, vec![(0, Unassigned::Surplus)]);
        assert!(result.unassigned_after.is_empty());
    }

    #[test]
    fn equal_optima_choose_by_occurrence_order() {
        let before = placements(0, &[at(-5.), at(5.)], 0);
        let after = placements(0, &[at(0.), at(0.)], 10);
        let first = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        let second = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        assert_eq!(matched(&first), matched(&second));
        assert_eq!(matched(&first), vec![(0, 10, true), (1, 11, true)]);
    }

    #[test]
    fn unmatched_definitions_have_no_counterpart() {
        let mut before = placements(0, &[at(0.)], 0);
        before.extend(placements(1, &[at(5.)], 1));
        let after = placements(0, &[at(0.)], 10);
        let result = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        assert_eq!(matched(&result), vec![(0, 10, false)]);
        assert_eq!(
            result.unassigned_before,
            vec![(1, Unassigned::NoCounterpart)]
        );
    }

    #[test]
    fn local_fit_and_rotated_parent_compose_in_order() {
        // The after part's local origin moved: L maps after-local to before-local by +3 in x.
        let local = pose([3., 0., 0.], Vector3::Y, 0.4);
        let parent = pose([1., 2., 3.], Vector3::Z, 1.1);
        let before_world = parent
            .compose(pose([5., 0., 0.], Vector3::X, 0.2))
            .expect("finite");
        // Unmoved means A = B * inverse(L), so B = A * L.
        let after_world = before_world.compose(local).expect("finite");
        let pairs = [FittedPair {
            before: 0,
            after: 0,
            fits: LocalFits {
                fits: vec![local],
                underconstrained: false,
                supplied: false,
            },
        }];
        let before = placements(0, &[before_world], 0);
        let after = placements(0, &[after_world], 10);
        let result = solve(&before, &after, &pairs, &ComparisonFrame::IDENTITY);
        assert_eq!(matched(&result), vec![(0, 10, false)]);
        // Applying L on the wrong side reports motion.
        let wrong = placements(0, &[local.compose(before_world).expect("finite")], 10);
        let result = solve(&before, &wrong, &pairs, &ComparisonFrame::IDENTITY);
        assert_eq!(matched(&result), vec![(0, 10, true)]);
    }

    #[test]
    fn displaced_assembly_moves_unless_frame_is_given() {
        let offset = pose([100., 0., 0.], Vector3::Z, 0.3);
        let poses = [
            pose([0., 0., 0.], Vector3::X, 0.),
            pose([10., 5., 0.], Vector3::Y, 0.7),
        ];
        let mut before = placements(0, &poses[..1], 0);
        before.extend(placements(1, &poses[1..], 1));
        let displaced = poses.map(|p| offset.compose(p).expect("finite"));
        let mut after = placements(0, &displaced[..1], 10);
        after.extend(placements(1, &displaced[1..], 11));
        let pairs = [identity_pair(0, 0), identity_pair(1, 1)];
        let by_default = solve(&before, &after, &pairs, &ComparisonFrame::IDENTITY);
        assert_eq!(matched(&by_default), vec![(0, 10, true), (1, 11, true)]);
        let explicit = ComparisonFrame::resolve(
            FrameChoice::Transform(offset.inverse().expect("rigid")),
            &before,
            &after,
            &pairs,
        )
        .expect("explicit frame");
        assert_eq!(
            matched(&solve(&before, &after, &pairs, &explicit)),
            vec![(0, 10, false), (1, 11, false)]
        );
        let anchored = ComparisonFrame::resolve(
            FrameChoice::Anchor {
                before: 0,
                after: 10,
                local: None,
            },
            &before,
            &after,
            &pairs,
        )
        .expect("anchor frame");
        assert_eq!(
            anchored.source,
            FrameOrigin::Anchor {
                before: 0,
                after: 10
            }
        );
        assert_eq!(
            matched(&solve(&before, &after, &pairs, &anchored)),
            vec![(0, 10, false), (1, 11, false)]
        );
    }

    #[test]
    fn anchor_with_noncommuting_local_fit() {
        let local = pose([0., 4., 0.], Vector3::X, 0.9);
        let offset = pose([7., 0., -2.], Vector3::Z, 0.5);
        let base = pose([1., 1., 1.], Vector3::Y, 0.25);
        let link = pose([20., 0., 0.], Vector3::X, 0.);
        let before = vec![
            Placement {
                occurrence: 0,
                definition: 0,
                world: base,
            },
            Placement {
                occurrence: 1,
                definition: 1,
                world: link,
            },
        ];
        // After is the before assembly displaced by `offset`, with the base's local origin moved.
        let after = vec![
            Placement {
                occurrence: 0,
                definition: 0,
                world: offset
                    .compose(base)
                    .and_then(|p| p.compose(local))
                    .expect("finite"),
            },
            Placement {
                occurrence: 1,
                definition: 1,
                world: offset
                    .compose(pose([20., 3., 0.], Vector3::X, 0.))
                    .expect("finite"),
            },
        ];
        let pairs = [
            FittedPair {
                before: 0,
                after: 0,
                fits: LocalFits {
                    fits: vec![local],
                    underconstrained: false,
                    supplied: false,
                },
            },
            identity_pair(1, 1),
        ];
        let frame = ComparisonFrame::resolve(
            FrameChoice::Anchor {
                before: 0,
                after: 0,
                local: None,
            },
            &before,
            &after,
            &pairs,
        )
        .expect("anchor frame");
        let result = solve(&before, &after, &pairs, &frame);
        assert_eq!(matched(&result), vec![(0, 0, false), (1, 1, true)]);
        let movement = result.pairs[1].world_movement.translation();
        assert!(
            movement.distance(Vector3::new(0., 3., 0.)) <= 1e-9,
            "the link moved by {movement:?}"
        );
    }

    #[test]
    fn ambiguous_and_underconstrained_anchors_need_a_local_transform() {
        let before = placements(0, &[at(0.)], 0);
        let after = placements(0, &[at(0.)], 0);
        let request = FrameChoice::Anchor {
            before: 0,
            after: 0,
            local: None,
        };
        let symmetric = [FittedPair {
            before: 0,
            after: 0,
            fits: LocalFits {
                fits: vec![
                    Rigid::IDENTITY,
                    pose([0., 0., 0.], Vector3::Z, core::f64::consts::PI),
                ],
                underconstrained: false,
                supplied: false,
            },
        }];
        assert_eq!(
            ComparisonFrame::resolve(request, &before, &after, &symmetric),
            Err(PlacementError::AmbiguousAnchor { fits: 2 })
        );
        let free = [FittedPair {
            before: 0,
            after: 0,
            fits: LocalFits {
                fits: vec![Rigid::IDENTITY],
                underconstrained: true,
                supplied: false,
            },
        }];
        assert_eq!(
            ComparisonFrame::resolve(request, &before, &after, &free),
            Err(PlacementError::UnderconstrainedAnchor)
        );
        let supplied = FrameChoice::Anchor {
            before: 0,
            after: 0,
            local: Some(Rigid::IDENTITY),
        };
        assert_eq!(
            ComparisonFrame::resolve(supplied, &before, &after, &symmetric)
                .expect("a supplied local transform resolves the anchor")
                .after_to_before,
            Rigid::IDENTITY
        );
        assert_eq!(
            ComparisonFrame::resolve(
                FrameChoice::Anchor {
                    before: 0,
                    after: 5,
                    local: None
                },
                &before,
                &after,
                &symmetric
            ),
            Err(PlacementError::UnknownOccurrence {
                side: PlacementSide::After,
                occurrence: 5
            })
        );
    }

    #[test]
    fn symmetric_fits_choose_the_cheapest() {
        let half_turn = pose([0., 0., 0.], Vector3::Z, core::f64::consts::PI);
        let pairs = [FittedPair {
            before: 0,
            after: 0,
            fits: LocalFits {
                fits: vec![Rigid::IDENTITY, half_turn],
                underconstrained: false,
                supplied: false,
            },
        }];
        let before = placements(0, &[at(0.)], 0);
        let after = placements(
            0,
            &[pose([0., 0., 0.], Vector3::Z, core::f64::consts::PI)],
            10,
        );
        let result = solve(&before, &after, &pairs, &ComparisonFrame::IDENTITY);
        assert_eq!(matched(&result), vec![(0, 10, false)]);
        assert_eq!(result.pairs[0].fit, half_turn);
    }

    #[test]
    fn free_rotation_compares_translation_only() {
        let pairs = [FittedPair {
            before: 0,
            after: 0,
            fits: LocalFits {
                fits: vec![Rigid::IDENTITY],
                underconstrained: true,
                supplied: false,
            },
        }];
        let before = placements(0, &[at(0.)], 0);
        let after = placements(0, &[pose([0., 0., 0.], Vector3::Z, 0.8)], 10);
        let result = solve(&before, &after, &pairs, &ComparisonFrame::IDENTITY);
        assert_eq!(matched(&result), vec![(0, 10, false)]);
        assert!(result.pairs[0].rotation_uncertain);
    }

    #[test]
    fn reservations_and_exclusions_come_first() {
        let before = placements(0, &[at(0.), at(10.), at(20.)], 0);
        let after = placements(0, &[at(0.), at(10.), at(20.)], 10);
        let pairs = [identity_pair(0, 0)];
        let result = assign_placements(&PlacementProblem {
            before: &before,
            after: &after,
            pairs: &pairs,
            reserved: &[ReservedPair {
                before: 0,
                after: 12,
                fits: None,
            }],
            excluded: [&[2], &[]],
            frame: &ComparisonFrame::IDENTITY,
            tolerance: PoseTolerance::default(),
            limits: AssignmentLimits::default(),
        })
        .expect("valid reservations");
        assert_eq!(
            result
                .pairs
                .iter()
                .map(|p| (p.before, p.after, p.moved, p.reserved))
                .collect::<Vec<_>>(),
            vec![(1, 11, false, false), (0, 12, true, true)]
        );
        assert_eq!(result.unassigned_before, vec![(2, Unassigned::Excluded)]);
        assert_eq!(result.unassigned_after, vec![(10, Unassigned::Surplus)]);
        let duplicate = assign_placements(&PlacementProblem {
            before: &before,
            after: &after,
            pairs: &pairs,
            reserved: &[
                ReservedPair {
                    before: 0,
                    after: 12,
                    fits: None,
                },
                ReservedPair {
                    before: 1,
                    after: 12,
                    fits: None,
                },
            ],
            excluded: [&[], &[]],
            frame: &ComparisonFrame::IDENTITY,
            tolerance: PoseTolerance::default(),
            limits: AssignmentLimits::default(),
        });
        assert_eq!(
            duplicate,
            Err(PlacementError::DuplicateReservation {
                side: PlacementSide::After,
                occurrence: 12
            })
        );
    }

    #[test]
    fn reservation_with_supplied_fit_needs_no_pair() {
        let local = pose([2., 0., 0.], Vector3::Z, 0.);
        let before = placements(0, &[at(0.)], 0);
        let after = placements(1, &[at(2.)], 10);
        let result = assign_placements(&PlacementProblem {
            before: &before,
            after: &after,
            pairs: &[],
            reserved: &[ReservedPair {
                before: 0,
                after: 10,
                fits: Some(LocalFits::supplied(local)),
            }],
            excluded: [&[], &[]],
            frame: &ComparisonFrame::IDENTITY,
            tolerance: PoseTolerance::default(),
            limits: AssignmentLimits::default(),
        })
        .expect("supplied fit");
        assert_eq!(
            result
                .pairs
                .iter()
                .map(|p| (p.fitted_pair, p.fit, p.moved))
                .collect::<Vec<_>>(),
            vec![(None, local, false)]
        );
        let missing = assign_placements(&PlacementProblem {
            before: &before,
            after: &after,
            pairs: &[],
            reserved: &[ReservedPair {
                before: 0,
                after: 10,
                fits: None,
            }],
            excluded: [&[], &[]],
            frame: &ComparisonFrame::IDENTITY,
            tolerance: PoseTolerance::default(),
            limits: AssignmentLimits::default(),
        });
        assert_eq!(
            missing,
            Err(PlacementError::NoFit {
                before: 0,
                after: 10
            })
        );
    }

    #[test]
    fn oversized_group_is_limited_not_guessed() {
        let before = placements(0, &(0..30).map(|i| at(i as f64)).collect::<Vec<_>>(), 0);
        let after = placements(
            0,
            &(0..30).map(|i| at(i as f64 + 0.5)).collect::<Vec<_>>(),
            100,
        );
        let result = assign_placements(&PlacementProblem {
            before: &before,
            after: &after,
            pairs: &[identity_pair(0, 0)],
            reserved: &[],
            excluded: [&[], &[]],
            frame: &ComparisonFrame::IDENTITY,
            tolerance: PoseTolerance::default(),
            limits: AssignmentLimits { max_cells: 899 },
        })
        .expect("valid problem");
        assert!(result.pairs.is_empty());
        assert_eq!(result.work.limited_groups, 1);
        assert_eq!(result.unassigned_before.len(), 30);
        assert!(
            result
                .unassigned_before
                .iter()
                .all(|(_, why)| *why == Unassigned::Limited)
        );
    }

    fn solve_with(
        before: &[Placement],
        after: &[Placement],
        tolerance: PoseTolerance,
    ) -> PlacementAssignment {
        assign_placements(&PlacementProblem {
            before,
            after,
            pairs: &[identity_pair(0, 0)],
            reserved: &[],
            excluded: [&[], &[]],
            frame: &ComparisonFrame::IDENTITY,
            tolerance,
            limits: AssignmentLimits::default(),
        })
        .expect("the problem is valid")
    }

    #[test]
    fn placements_within_tolerance_still_minimise_total_travel() {
        let tolerance = PoseTolerance {
            position: 1.,
            ..PoseTolerance::default()
        };
        let before = placements(0, &[at(0.), at(10.)], 0);
        for order in [[9.5, 11.], [11., 9.5]] {
            let after = placements(0, &order.map(at), 10);
            let result = solve_with(&before, &after, tolerance);
            let travel = result.pairs.iter().map(|p| p.translation).sum::<f64>();
            assert!(
                (travel - 10.5).abs() <= 1e-12,
                "order {order:?}: travel {travel}"
            );
            let nine_and_a_half = 10 + order.iter().position(|&x| x == 9.5).expect("present");
            assert!(
                result
                    .pairs
                    .iter()
                    .any(|p| p.before == 0 && p.after == nine_and_a_half),
                "order {order:?}: {:?}",
                matched(&result)
            );
        }
    }

    #[test]
    fn reported_distance_is_between_part_origins() {
        let before = placements(0, &[at(100.)], 0);
        let after = placements(
            0,
            &[pose(
                [100., 0., 0.],
                Vector3::Z,
                core::f64::consts::FRAC_PI_2,
            )],
            10,
        );
        let result = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        let pair = result.pairs[0];
        assert!(pair.translation <= 1e-12, "{pair:?}");
        assert!(
            (pair.angle - core::f64::consts::FRAC_PI_2).abs() <= 1e-12,
            "{pair:?}"
        );
        assert!(pair.moved);
    }

    #[test]
    fn large_permutation_takes_the_coincident_path() {
        let n = 5000;
        let poses = (0..n).map(|i| at(i as f64 * 3.)).collect::<Vec<_>>();
        let before = placements(0, &poses, 0);
        let after = placements(0, &poses.iter().rev().copied().collect::<Vec<_>>(), n);
        let result = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        assert_eq!(result.pairs.len(), n);
        assert!(
            result
                .pairs
                .iter()
                .all(|p| !p.moved && p.before == 2 * n - 1 - p.after)
        );
        assert_eq!(result.work.unmoved_pairs, n);
        assert_eq!(result.work.matrix_cells, 0);
    }

    #[test]
    fn large_shifted_group_is_solved_optimally() {
        let n = 300;
        let before = placements(0, &(0..n).map(|i| at(i as f64 * 2.)).collect::<Vec<_>>(), 0);
        let after = placements(
            0,
            &(0..n)
                .rev()
                .map(|i| at(i as f64 * 2. + 0.5))
                .collect::<Vec<_>>(),
            n,
        );
        let result = solve(
            &before,
            &after,
            &[identity_pair(0, 0)],
            &ComparisonFrame::IDENTITY,
        );
        assert_eq!(result.pairs.len(), n);
        assert!(result.pairs.iter().all(|p| p.before == 2 * n - 1 - p.after));
        assert_eq!(result.work.matrix_cells, n * n);
    }

    #[test]
    fn group_transform_replaces_the_assembly_frame() {
        // Assembly offset +100 in x, the group a further +20.
        let assembly = ComparisonFrame::resolve(FrameChoice::Transform(at(-100.)), &[], &[], &[])
            .expect("explicit frame");
        let group = group_frame(&assembly, Some(at(-120.)));
        let before_member = at(5.);
        let after_member = at(125.);
        let local = member_local_fit(before_member, after_member, group).expect("finite");
        assert!(local.translation().length() <= 1e-12, "{local:?}");
        let composed = assembly.after_to_before.compose(at(-120.)).expect("finite");
        let wrong = member_local_fit(before_member, after_member, composed).expect("finite");
        assert!((wrong.translation().x + 100.).abs() <= 1e-12, "{wrong:?}");
        assert_eq!(group_frame(&assembly, None), at(-100.));
        assert_eq!(
            group_frame(&assembly, Some(Rigid::IDENTITY)),
            Rigid::IDENTITY
        );
        let shown = assembly.to_after(before_member).expect("finite");
        assert!((shown.translation().x - 105.).abs() <= 1e-12, "{shown:?}");
    }
}
