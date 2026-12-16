/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::time::Instant;

use golf_core::part::VertexKey;
use golf_ops::MatchCount;
use golf_ops::PartCandidateIndex;
use golf_ops::PoseCheck;
use golf_ops::PoseFit;
use golf_ops::PoseOutcome;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;

use super::Confidence;
use super::DefinitionError;
use super::DefinitionGroup;
use super::DefinitionMatches;
use super::DefinitionOptions;
use super::DefinitionPair;
use super::DefinitionWork;
use super::GroupKind;
use super::KnownDefinitions;
use super::KnownPair;
use super::OwnerFit;
use super::PairReason;
use super::PairSource;
use super::Side;
use super::SparseGeometry;
use super::UnmatchedDefinition;
use super::UnmatchedKind;
use super::UnmatchedReason;
use super::owners::Matchers;
use super::owners::SideOwners;
use super::residual;
use crate::ComparisonDefinitions;
use crate::LocalFits;

/// The geometric evidence for one definition pair.
#[derive(Clone)]
pub(super) struct Evaluation {
    pub fits: Option<LocalFits>,
    pub consistent: bool,
    pub owners: Vec<OwnerFit>,
    pub vertices: [MatchCount; 2],
    pub geometry: SparseGeometry,
    /// Unmatched vertices by side and owner index on that side.
    pub unmatched: Vec<(Side, usize, Vec<VertexKey>)>,
    pub reasons: Vec<PairReason>,
    /// A limit stopped a fit, or the fit budget was spent.
    pub limited: bool,
    pub verification_limited: bool,
    pub budget: bool,
}

impl Evaluation {
    pub fn share(&self) -> f64 {
        self.vertices
            .iter()
            .map(|c| {
                if c.total == 0 {
                    0.
                } else {
                    c.matched as f64 / c.total as f64
                }
            })
            .fold(1., f64::min)
    }

    pub fn strong(&self, options: &DefinitionOptions) -> bool {
        self.fits.is_some()
            && self.consistent
            && !self.budget
            && self.share() >= options.strong_share
    }

    fn matched(&self) -> usize {
        self.vertices.iter().map(|c| c.matched).sum()
    }
}

/// Retrieval evidence for one definition pair.
#[derive(Clone, Copy, Debug, Default)]
struct Support {
    /// Shares of the after side's and the before side's distinct descriptions.
    forward: f64,
    reverse: f64,
    name: bool,
}

impl Support {
    fn score(self) -> f64 {
        self.forward.min(self.reverse)
    }
}

pub(super) struct Engine<'a> {
    pub defs: [&'a ComparisonDefinitions; 2],
    pub owners: [&'a SideOwners; 2],
    pub matchers: [&'a Matchers<'a>; 2],
    pub options: &'a DefinitionOptions,
    fits: BTreeMap<(usize, usize, bool), Option<PoseFit>>,
    pairings: BTreeMap<(usize, usize), Vec<(usize, usize)>>,
    evaluations: BTreeMap<(usize, usize, bool), Evaluation>,
    prefitted: BTreeMap<(usize, usize), LocalFits>,
    checks: BTreeMap<(usize, usize, [u64; 7]), PoseCheck>,
    pub work: DefinitionWork,
}

impl<'a> Engine<'a> {
    fn new(
        defs: [&'a ComparisonDefinitions; 2],
        owners: [&'a SideOwners; 2],
        matchers: [&'a Matchers<'a>; 2],
        options: &'a DefinitionOptions,
    ) -> Self {
        Self {
            defs,
            owners,
            matchers,
            options,
            fits: BTreeMap::new(),
            pairings: BTreeMap::new(),
            evaluations: BTreeMap::new(),
            prefitted: BTreeMap::new(),
            checks: BTreeMap::new(),
            work: DefinitionWork {
                owners: owners.map(|o| o.owners.len()),
                ..DefinitionWork::default()
            },
        }
    }

    /// The pose of after owner `a` on before owner `b`, fitted once per budget. `full` uses the
    /// verification limit of [`golf_ops::MatchOptions::default`].
    fn fit(&mut self, b: usize, a: usize, full: bool) -> Result<Option<PoseFit>, DefinitionError> {
        if let Some(found) = self.fits.get(&(b, a, full)) {
            self.work.fit_reuse += 1;
            return Ok(found.clone());
        }
        if self.work.fits == self.options.max_fits {
            self.work.fit_budget_reached = true;
            return Ok(None);
        }
        self.work.fits += 1;
        if full {
            self.work.escalated_fits += 1;
        }
        let options = if full {
            golf_ops::MatchOptions {
                max_verifications: golf_ops::MatchOptions::default()
                    .max_verifications
                    .max(self.options.pose.max_verifications),
                ..self.options.pose
            }
        } else {
            self.options.pose
        };
        let started = Instant::now();
        let [before, after] = self.matchers;
        let found = if before.needs_freeform(b) || after.needs_freeform(a) {
            after.freeform(a).fit(before.freeform(b), options)?
        } else {
            after.analytic[a].fit(&before.analytic[b], options)?
        };
        let elapsed = started.elapsed();
        self.work.time.fitting += elapsed;
        if matches!(found.outcome, PoseOutcome::Fitted(_)) {
            self.work.fitted_verifications += found.work.verified;
        } else {
            self.work.fits_rejected += 1;
            self.work.rejected_verifications += found.work.verified;
            self.work.time.rejected_fitting += elapsed;
        }
        self.fits.insert((b, a, full), Some(found.clone()));
        Ok(Some(found))
    }

    /// Checks after owner `a` on before owner `b` at an owner pose, without searching; `None`
    /// once the budget is spent.
    pub fn check(
        &mut self,
        b: usize,
        a: usize,
        after_to_before: Rigid<Isometry3>,
    ) -> Result<Option<PoseCheck>, DefinitionError> {
        // Keyed by the exact pose: a check's slack is far finer than the pose tolerance.
        let key = (b, a, crate::geometry::pose_key(after_to_before));
        if let Some(found) = self.checks.get(&key) {
            self.work.check_reuse += 1;
            return Ok(Some(found.clone()));
        }
        if self.work.classifications == self.options.max_classifications {
            self.work.classification_budget_reached = true;
            return Ok(None);
        }
        self.work.classifications += 1;
        let started = Instant::now();
        let [before, after] = self.matchers;
        let found =
            after.analytic[a].check_at(&before.analytic[b], after_to_before, self.options.pose)?;
        self.work.time.checking += started.elapsed();
        self.checks.insert(key, found.clone());
        Ok(Some(found))
    }

    /// Pairs the owners of two definitions by shared edge descriptions, best first.
    fn pairing(&mut self, b: usize, a: usize) -> Result<Vec<(usize, usize)>, DefinitionError> {
        if let Some(found) = self.pairings.get(&(b, a)) {
            return Ok(found.clone());
        }
        let ob = &self.owners[0].definition_owners[b];
        let oa = &self.owners[1].definition_owners[a];
        let pairs = if let ([one_b], [one_a]) = (ob.as_slice(), oa.as_slice()) {
            vec![(*one_b, *one_a)]
        } else {
            let index = PartCandidateIndex::for_poses(
                ob.iter().map(|&o| self.matchers[0].indexed(o)),
                self.options.pose,
            )?;
            let mut scored = Vec::new();
            for &owner in oa {
                let hits = index.pose_candidates(
                    self.matchers[1].indexed(owner),
                    self.options.max_visits,
                    usize::MAX,
                );
                self.work.descriptor_visits += hits.visits;
                scored.extend(
                    hits.parts
                        .iter()
                        .zip(&hits.shared)
                        .map(|(&i, &shared)| (shared, ob[i], owner)),
                );
            }
            scored.sort_by(|x, y| y.0.cmp(&x.0).then((x.1, x.2).cmp(&(y.1, y.2))));
            let mut used = [BTreeSet::new(), BTreeSet::new()];
            scored
                .into_iter()
                .filter(|&(_, ob, oa)| {
                    let free = !used[0].contains(&ob) && !used[1].contains(&oa);
                    if free {
                        used[0].insert(ob);
                        used[1].insert(oa);
                    }
                    free
                })
                .map(|(_, ob, oa)| (ob, oa))
                .collect()
        };
        self.pairings.insert((b, a), pairs.clone());
        Ok(pairs)
    }

    /// Fits or checks a definition pair, reusing earlier owner fits.
    pub fn evaluate(
        &mut self,
        b: usize,
        a: usize,
        given: Option<&LocalFits>,
    ) -> Result<Evaluation, DefinitionError> {
        if let Some(given) = given {
            let pairs = self.pairing(b, a)?;
            return self.check_given(b, a, &pairs, given);
        }
        if let Some(fits) = self.prefitted.get(&(b, a)).cloned() {
            self.work.fit_reuse += 1;
            let pairs = self.pairing(b, a)?;
            return self.check_given(b, a, &pairs, &fits);
        }
        let found = self.evaluate_fitted(b, a, false)?;
        // A weak fit whose search stopped at the verification limit is fitted again with the
        // default limit before it is judged.
        if !found.strong(self.options) && found.verification_limited {
            return self.evaluate_fitted(b, a, true);
        }
        Ok(found)
    }

    fn evaluate_fitted(
        &mut self,
        b: usize,
        a: usize,
        full: bool,
    ) -> Result<Evaluation, DefinitionError> {
        if let Some(found) = self.evaluations.get(&(b, a, full)) {
            return Ok(found.clone());
        }
        let pairs = self.pairing(b, a)?;
        let found = self.fit_pairs(b, a, &pairs, full)?;
        self.evaluations.insert((b, a, full), found.clone());
        Ok(found)
    }

    fn unpaired(&self, b: usize, a: usize, pairs: &[(usize, usize)], found: &mut Evaluation) {
        for (side, definition) in [(Side::Before, b), (Side::After, a)] {
            let s = side as usize;
            for &owner in &self.owners[s].definition_owners[definition] {
                let paired = pairs
                    .iter()
                    .any(|p| if s == 0 { p.0 == owner } else { p.1 == owner });
                if !paired {
                    let part = &self.owners[s].owners[owner];
                    found.vertices[s].total += part.vertices.len();
                    found.unmatched.push((
                        side,
                        owner,
                        part.vertices.iter().map(|v| v.0).collect(),
                    ));
                    if !found.reasons.contains(&PairReason::UnpairedOwners) {
                        found.reasons.push(PairReason::UnpairedOwners);
                    }
                }
            }
        }
    }

    fn check_given(
        &mut self,
        b: usize,
        a: usize,
        pairs: &[(usize, usize)],
        fits: &LocalFits,
    ) -> Result<Evaluation, DefinitionError> {
        let mut found = Evaluation {
            fits: Some(fits.clone()),
            consistent: true,
            owners: Vec::new(),
            vertices: Default::default(),
            geometry: SparseGeometry::AllMatched,
            unmatched: Vec::new(),
            reasons: Vec::new(),
            limited: false,
            verification_limited: false,
            budget: false,
        };
        let local = fits.fits[0];
        let mut covered = true;
        for &(ob, oa) in pairs {
            let pose = self.owner_pose(ob, oa, local)?;
            found.owners.push(OwnerFit {
                before: self.owners[0].owners[ob].owner,
                after: self.owners[1].owners[oa].owner,
                fit: None,
            });
            match self.check(ob, oa, pose)? {
                Some(check) => {
                    self.record(&mut found, ob, oa, &check);
                    covered &= check.covers_both();
                    if !check.complete {
                        found.geometry = SparseGeometry::Unknown;
                    }
                }
                None => {
                    self.skipped(&mut found, ob, oa);
                }
            }
        }
        self.unpaired(b, a, pairs, &mut found);
        if found.budget {
            found.geometry = SparseGeometry::Unknown;
        } else if found.geometry == SparseGeometry::AllMatched
            && (!covered || found.reasons.contains(&PairReason::UnpairedOwners))
        {
            found.geometry = SparseGeometry::Changed;
        }
        Ok(found)
    }

    /// Counts an owner pair a budget skipped: its vertices are unmatched, and the evidence is
    /// incomplete.
    fn skipped(&self, found: &mut Evaluation, ob: usize, oa: usize) {
        found.budget = true;
        if !found.reasons.contains(&PairReason::Budget) {
            found.reasons.push(PairReason::Budget);
        }
        let parts = [&self.owners[0].owners[ob], &self.owners[1].owners[oa]];
        for (s, (side, owner)) in [(Side::Before, ob), (Side::After, oa)]
            .into_iter()
            .enumerate()
        {
            found.vertices[s].total += parts[s].vertices.len();
            found
                .unmatched
                .push((side, owner, parts[s].vertices.iter().map(|v| v.0).collect()));
        }
    }

    fn record(&self, found: &mut Evaluation, ob: usize, oa: usize, check: &PoseCheck) {
        for (side, owner, operand) in [(Side::Before, ob, 1), (Side::After, oa, 0)] {
            let s = side as usize;
            let coverage = &check.coverage[operand];
            found.vertices[s].matched += coverage.vertices.matched;
            found.vertices[s].total += coverage.vertices.total;
            if !coverage.unmatched_vertices.is_empty() {
                found
                    .unmatched
                    .push((side, owner, coverage.unmatched_vertices.clone()));
            }
        }
    }

    /// After-owner to before-owner pose implied by the part fit `local`.
    pub fn owner_pose(
        &self,
        ob: usize,
        oa: usize,
        local: Rigid<Isometry3>,
    ) -> Result<Rigid<Isometry3>, DefinitionError> {
        Ok(self.owners[0].owners[ob]
            .frame
            .inverse()?
            .compose(local)?
            .compose(self.owners[1].owners[oa].frame)?)
    }

    /// Part fit implied by an owner pose.
    fn part_fit(
        &self,
        ob: usize,
        oa: usize,
        pose: Rigid<Isometry3>,
    ) -> Result<Rigid<Isometry3>, DefinitionError> {
        Ok(self.owners[0].owners[ob]
            .frame
            .compose(pose)?
            .compose(self.owners[1].owners[oa].frame.inverse()?)?)
    }

    fn fit_pairs(
        &mut self,
        b: usize,
        a: usize,
        pairs: &[(usize, usize)],
        full: bool,
    ) -> Result<Evaluation, DefinitionError> {
        let mut found = Evaluation {
            fits: None,
            consistent: false,
            owners: Vec::new(),
            vertices: Default::default(),
            geometry: SparseGeometry::Unknown,
            unmatched: Vec::new(),
            reasons: Vec::new(),
            limited: false,
            verification_limited: false,
            budget: false,
        };
        let mut fitted = Vec::new();
        for &(ob, oa) in pairs {
            let fit = self.fit(ob, oa, full)?;
            found.owners.push(OwnerFit {
                before: self.owners[0].owners[ob].owner,
                after: self.owners[1].owners[oa].owner,
                fit: fit.clone(),
            });
            match fit {
                None => self.skipped(&mut found, ob, oa),
                Some(fit) => {
                    found.limited |= fit.work.exhausted();
                    found.verification_limited |= fit.work.verification_limited;
                    if let PoseOutcome::Fitted(pose) = fit.outcome {
                        fitted.push((ob, oa, *pose));
                    } else {
                        found.limited |= fit.outcome == PoseOutcome::Incomplete;
                        let parts = [&self.owners[0].owners[ob], &self.owners[1].owners[oa]];
                        for (s, part) in parts.iter().enumerate() {
                            found.vertices[s].total += part.vertices.len();
                        }
                        found.unmatched.push((
                            Side::Before,
                            ob,
                            parts[0].vertices.iter().map(|v| v.0).collect(),
                        ));
                        found.unmatched.push((
                            Side::After,
                            oa,
                            parts[1].vertices.iter().map(|v| v.0).collect(),
                        ));
                    }
                }
            }
        }
        self.unpaired(b, a, pairs, &mut found);
        let Some(primary) = (0..fitted.len()).max_by(|&i, &j| {
            let key = |k: usize| {
                let pose = &fitted[k].2;
                (
                    !pose.underconstrained,
                    pose.coverage
                        .iter()
                        .map(|c| c.vertices.matched)
                        .sum::<usize>(),
                    std::cmp::Reverse(k),
                )
            };
            key(i).cmp(&key(j))
        }) else {
            found.reasons.push(PairReason::NoFit);
            if found.limited {
                found.reasons.push(PairReason::FitLimited);
            }
            return Ok(found);
        };
        let (pb, pa, pose) = &fitted[primary];
        let candidates = std::iter::once(pose.source_to_target)
            .chain(pose.equivalent.iter().copied())
            .map(|t| self.part_fit(*pb, *pa, t))
            .collect::<Result<Vec<_>, _>>()?;
        let mut kept = Vec::new();
        let mut unknown = false;
        for local in candidates {
            let mut agrees = Some(true);
            for (k, (ob, oa, other)) in fitted.iter().enumerate() {
                if k == primary {
                    continue;
                }
                match self.agrees(*ob, *oa, other, local)? {
                    Some(true) => {}
                    Some(false) => {
                        agrees = Some(false);
                        break;
                    }
                    None => {
                        agrees = None;
                        break;
                    }
                }
            }
            match agrees {
                Some(true) => kept.push(local),
                Some(false) => {}
                None => unknown = true,
            }
        }
        found.consistent = !kept.is_empty();
        if unknown {
            found.budget = true;
            found.reasons.push(PairReason::Budget);
        }
        if !found.consistent {
            if !unknown {
                found.reasons.push(PairReason::InconsistentOwners);
            }
            kept.push(self.part_fit(*pb, *pa, pose.source_to_target)?);
        }
        let underconstrained = fitted.iter().all(|f| f.2.underconstrained);
        if underconstrained {
            found.reasons.push(PairReason::Underconstrained);
        }
        for (ob, oa, pose) in &fitted {
            for (side, owner, operand) in [(Side::Before, *ob, 1), (Side::After, *oa, 0)] {
                let s = side as usize;
                let coverage = &pose.coverage[operand];
                found.vertices[s].matched += coverage.vertices.matched;
                found.vertices[s].total += coverage.vertices.total;
                if !coverage.unmatched_vertices.is_empty() {
                    found
                        .unmatched
                        .push((side, owner, coverage.unmatched_vertices.clone()));
                }
            }
        }
        let every_owner_fitted =
            fitted.len() == pairs.len() && !found.reasons.contains(&PairReason::UnpairedOwners);
        found.geometry = if found.budget {
            SparseGeometry::Unknown
        } else if found.consistent && every_owner_fitted && fitted.iter().all(|f| f.2.covers_both())
        {
            SparseGeometry::AllMatched
        } else {
            SparseGeometry::Changed
        };
        if found.limited && found.geometry != SparseGeometry::AllMatched {
            found.reasons.push(PairReason::FitLimited);
        }
        found.fits = Some(LocalFits {
            fits: kept,
            underconstrained,
            supplied: false,
        });
        Ok(found)
    }

    /// Whether one owner pair accepts the part fit `local`: one of its own equivalent poses is
    /// within tolerance, or a check there matches as many vertices as its own fit. `None` when
    /// the check budget is spent.
    fn agrees(
        &mut self,
        ob: usize,
        oa: usize,
        own: &golf_ops::FittedPose,
        local: Rigid<Isometry3>,
    ) -> Result<Option<bool>, DefinitionError> {
        let implied = self.owner_pose(ob, oa, local)?;
        let close = std::iter::once(own.source_to_target)
            .chain(own.equivalent.iter().copied())
            .any(|pose| self.options.tolerance.distance(pose, implied) <= 1.);
        if close {
            return Ok(Some(true));
        }
        let Some(check) = self.check(ob, oa, implied)? else {
            return Ok(None);
        };
        Ok(Some(
            check.complete
                && (0..2).all(|operand| {
                    check.coverage[operand].vertices.matched
                        >= own.coverage[operand].vertices.matched
                }),
        ))
    }
}

fn pair_from(
    b: usize,
    a: usize,
    source: PairSource,
    confidence: Confidence,
    found: Evaluation,
    extra: &[PairReason],
) -> DefinitionPair {
    let mut reasons = extra.to_vec();
    reasons.extend(found.reasons);
    reasons.sort();
    reasons.dedup();
    DefinitionPair {
        before: b,
        after: a,
        source,
        confidence,
        geometry: found.geometry,
        fits: found.fits,
        owners: found.owners,
        vertices: found.vertices,
        reasons,
        residuals: Vec::new(),
        placement_fit: None,
    }
}

/// Per-pair evidence the residual search needs.
pub(super) struct Accepted {
    pub pair: usize,
    pub unmatched: Vec<(Side, usize, Vec<VertexKey>)>,
}

pub(super) fn fit_one(
    before: &ComparisonDefinitions,
    after: &ComparisonDefinitions,
    pair: &KnownPair,
    options: &DefinitionOptions,
) -> Result<(LocalFits, DefinitionWork), DefinitionError> {
    if let Some(local) = pair.local {
        return Ok((LocalFits::supplied(local), DefinitionWork::default()));
    }
    let owners = [
        SideOwners::new(before, Some(&BTreeSet::from([pair.before])))?,
        SideOwners::new(after, Some(&BTreeSet::from([pair.after])))?,
    ];
    let matchers = [Matchers::new(&owners[0]), Matchers::new(&owners[1])];
    let mut engine = Engine::new(
        [before, after],
        [&owners[0], &owners[1]],
        [&matchers[0], &matchers[1]],
        options,
    );
    let found = engine.evaluate(pair.before, pair.after, None)?;
    match found.fits {
        Some(fits) if found.consistent && !found.budget => Ok((fits, engine.work)),
        _ => Err(DefinitionError::NoFit(found.reasons)),
    }
}

pub(super) fn run(
    before: &ComparisonDefinitions,
    after: &ComparisonDefinitions,
    known: &KnownDefinitions,
    options: &DefinitionOptions,
) -> Result<DefinitionMatches, DefinitionError> {
    let started = Instant::now();
    // A focused comparison prepares only the definitions it names.
    let wanted = (!options.automatic).then(|| {
        let mut wanted = [BTreeSet::new(), BTreeSet::new()];
        for pair in known.pairs.iter().chain(&known.placement_fits) {
            wanted[0].insert(pair.before);
            wanted[1].insert(pair.after);
        }
        for (b, a, _) in &known.prefitted {
            wanted[0].insert(*b);
            wanted[1].insert(*a);
        }
        wanted
    });
    let owners = [
        SideOwners::new(before, wanted.as_ref().map(|w| &w[0]))?,
        SideOwners::new(after, wanted.as_ref().map(|w| &w[1]))?,
    ];
    let matchers = [Matchers::new(&owners[0]), Matchers::new(&owners[1])];
    let mut engine = Engine::new(
        [before, after],
        [&owners[0], &owners[1]],
        [&matchers[0], &matchers[1]],
        options,
    );
    engine.work.time.index = started.elapsed();
    engine.prefitted = known
        .prefitted
        .iter()
        .map(|(b, a, fits)| ((*b, *a), fits.clone()))
        .collect();
    let counts = [before.definitions().len(), after.definitions().len()];
    let mut claimed = [BTreeSet::new(), BTreeSet::new()];
    let mut pairs = Vec::new();
    let mut accepted = Vec::new();
    let mut groups = Vec::new();
    let mut unmatched: [Vec<UnmatchedDefinition>; 2] = Default::default();
    let known_pair = |engine: &mut Engine<'_>,
                      pair: &KnownPair,
                      source: PairSource|
     -> Result<(DefinitionPair, Evaluation), DefinitionError> {
        let given = pair.local.map(LocalFits::supplied);
        let found = engine.evaluate(pair.before, pair.after, given.as_ref())?;
        let confidence = match found.fits {
            Some(_) if found.consistent => Confidence::Confirmed,
            _ => Confidence::Uncertain,
        };
        Ok((
            pair_from(
                pair.before,
                pair.after,
                source,
                confidence,
                found.clone(),
                &[],
            ),
            found,
        ))
    };
    let known_started = Instant::now();
    for pair in &known.pairs {
        let (record, found) = known_pair(&mut engine, pair, PairSource::Assigned)?;
        claimed[0].insert(pair.before);
        claimed[1].insert(pair.after);
        accepted.push(Accepted {
            pair: pairs.len(),
            unmatched: found.unmatched,
        });
        pairs.push(record);
    }
    for (list, kind) in [
        (&known.splits, GroupKind::Split),
        (&known.merges, GroupKind::Merge),
    ] {
        for group in list {
            claimed[0].extend(group.before.iter().copied());
            claimed[1].extend(group.after.iter().copied());
            groups.push(DefinitionGroup {
                kind,
                before: group.before.clone(),
                after: group.after.clone(),
                assigned: true,
                members: Vec::new(),
                placements: Default::default(),
            });
        }
    }
    for (side, list) in [(Side::Before, &known.removed), (Side::After, &known.added)] {
        for &definition in list {
            claimed[side as usize].insert(definition);
            unmatched[side as usize].push(UnmatchedDefinition {
                definition,
                kind: UnmatchedKind::Declared,
                reason: UnmatchedReason::Declared,
            });
        }
    }
    for (index, pair) in known.placement_fits.iter().enumerate() {
        let (mut record, _) = known_pair(&mut engine, pair, PairSource::PlacementOnly)?;
        record.placement_fit = Some(index);
        pairs.push(record);
    }
    engine.work.time.known = known_started.elapsed();
    if !options.automatic {
        let placed = |side: usize, d: usize| {
            pairs
                .iter()
                .any(|p: &DefinitionPair| (if side == 0 { p.before } else { p.after }) == d)
        };
        for side in 0..2 {
            for definition in 0..counts[side] {
                if !claimed[side].contains(&definition) && !placed(side, definition) {
                    unmatched[side].push(UnmatchedDefinition {
                        definition,
                        kind: UnmatchedKind::Unexamined,
                        reason: UnmatchedReason::OutOfScope,
                    });
                }
            }
        }
        return Ok(DefinitionMatches {
            pairs,
            groups,
            unmatched,
            work: engine.work,
        });
    }
    let reserved = claimed.clone();
    let retrieval_started = Instant::now();
    let mut retrieved = Retrieval::new(&mut engine, &claimed)?;
    engine.work.time.retrieval = retrieval_started.elapsed();
    automatic(
        &mut engine,
        &mut retrieved,
        &mut claimed,
        &mut pairs,
        &mut accepted,
    )?;
    let residual_started = Instant::now();
    if options.residual_search {
        residual::search(
            &mut engine,
            &mut pairs,
            &accepted,
            [&claimed, &reserved],
            &mut groups,
        )?;
    }
    engine.work.time.residual = residual_started.elapsed();
    let grouped = groups
        .iter()
        .filter(|g| !g.assigned)
        .flat_map(|g| {
            g.before
                .iter()
                .map(|&d| (0, d))
                .chain(g.after.iter().map(|&d| (1, d)))
        })
        .collect::<BTreeSet<_>>();
    let imports = [before.import(), after.import()];
    let paired = |side: usize, d: usize| {
        pairs.iter().any(|p| {
            p.source != PairSource::PlacementOnly
                && (if side == 0 { p.before } else { p.after }) == d
        })
    };
    let confirmed = [0, 1].map(|side| {
        pairs
            .iter()
            .filter(|p| {
                p.confidence == Confidence::Confirmed && p.source != PairSource::PlacementOnly
            })
            .map(|p| if side == 0 { p.before } else { p.after })
            .collect::<BTreeSet<_>>()
    });
    for side in 0..2 {
        for definition in 0..counts[side] {
            if claimed[side].contains(&definition) || paired(side, definition) {
                continue;
            }
            let (kind, reason) = if grouped.contains(&(side, definition)) {
                (UnmatchedKind::Unverified, UnmatchedReason::GroupMember)
            } else {
                retrieved.unmatched(
                    side,
                    definition,
                    &confirmed,
                    &claimed,
                    options.support_floor,
                )
            };
            let kind = match kind {
                UnmatchedKind::TestedAbsent | UnmatchedKind::Unverified
                    if imports[1 - side].is_some_and(|i| i.may_omit()) =>
                {
                    UnmatchedKind::Provisional
                }
                other => other,
            };
            unmatched[side].push(UnmatchedDefinition {
                definition,
                kind,
                reason,
            });
        }
        unmatched[side].sort_by_key(|u| u.definition);
    }
    engine.work.group_hypotheses = groups.iter().filter(|g| !g.assigned).count();
    Ok(DefinitionMatches {
        pairs,
        groups,
        unmatched,
        work: engine.work,
    })
}

/// Two-way retrieval over the definitions no known relationship reserved.
struct Retrieval {
    /// Candidates of each definition on each side, best first: (other definition, support).
    candidates: [BTreeMap<usize, Vec<(usize, Support)>>; 2],
    /// Definitions with no indexed description.
    undescribed: [BTreeSet<usize>; 2],
    /// Definitions an index search stopped early for.
    limited: [BTreeSet<usize>; 2],
    /// Definitions with an owner whose candidates were cut to the shortlist.
    clipped: [BTreeSet<usize>; 2],
    /// Pairs fitted by a finished search and not accepted.
    rejected: BTreeSet<(usize, usize)>,
    /// Pairs whose fit a limit stopped, or a budget skipped.
    limited_pairs: BTreeSet<(usize, usize)>,
    budget_pairs: BTreeSet<(usize, usize)>,
}

impl Retrieval {
    fn new(
        engine: &mut Engine<'_>,
        claimed: &[BTreeSet<usize>; 2],
    ) -> Result<Self, DefinitionError> {
        let open = |side: usize| -> Vec<usize> {
            (0..engine.defs[side].definitions().len())
                .filter(|d| !claimed[side].contains(d))
                .collect()
        };
        let open = [open(0), open(1)];
        // Owners of open definitions, each once, and the open definitions selecting each.
        let mut owner_definitions: [BTreeMap<usize, Vec<usize>>; 2] = Default::default();
        for side in 0..2 {
            for &d in &open[side] {
                for &owner in &engine.owners[side].definition_owners[d] {
                    owner_definitions[side].entry(owner).or_default().push(d);
                }
            }
        }
        let listed = owner_definitions
            .each_ref()
            .map(|m| m.keys().copied().collect::<Vec<_>>());
        let mut queried: [BTreeMap<usize, usize>; 2] = Default::default();
        // Shared descriptions of every hit, and the shortlisted hits, by direction:
        // (querying owner, indexed owner).
        let mut shared: [BTreeMap<(usize, usize), usize>; 2] = Default::default();
        let mut shortlist: [BTreeSet<(usize, usize)>; 2] = Default::default();
        let mut limited: [BTreeSet<usize>; 2] = Default::default();
        let mut clipped: [BTreeSet<usize>; 2] = Default::default();
        for (direction, (indexed, querying)) in [(0, 1), (1, 0)].into_iter().enumerate() {
            let index = PartCandidateIndex::for_poses(
                listed[indexed]
                    .iter()
                    .map(|&o| engine.matchers[indexed].indexed(o)),
                engine.options.pose,
            )?;
            for &owner in &listed[querying] {
                let hits = index.pose_candidates(
                    engine.matchers[querying].indexed(owner),
                    engine.options.max_visits,
                    usize::MAX,
                );
                engine.work.descriptor_visits += hits.visits;
                engine.work.retrieved[direction] += hits.parts.len();
                if hits.limited {
                    engine.work.retrieval_limited = true;
                    limited[querying].extend(owner_definitions[querying][&owner].iter().copied());
                }
                if hits.ranked.len() > engine.options.max_shortlist {
                    engine.work.shortlist_clipped += 1;
                    clipped[querying].extend(owner_definitions[querying][&owner].iter().copied());
                }
                queried[querying].insert(owner, hits.queried);
                for (&i, &count) in hits.parts.iter().zip(&hits.shared) {
                    shared[direction].insert((owner, listed[indexed][i]), count);
                }
                for &i in hits.ranked.iter().take(engine.options.max_shortlist) {
                    shortlist[direction].insert((owner, listed[indexed][i]));
                }
            }
        }
        // Definition pairs with a shortlisted owner pair in either direction.
        let mut keys = BTreeSet::new();
        for (direction, (indexed, querying)) in [(0, 1), (1, 0)].into_iter().enumerate() {
            for &(q, i) in &shortlist[direction] {
                for &dq in &owner_definitions[querying][&q] {
                    for &di in &owner_definitions[indexed][&i] {
                        keys.insert(if querying == 0 { (dq, di) } else { (di, dq) });
                    }
                }
            }
        }
        engine.work.candidate_pairs = keys.len();
        let share = |engine: &Engine<'_>, querying: usize, dq: usize, di: usize| {
            let direction = if querying == 1 { 0 } else { 1 };
            let indexed = 1 - querying;
            let mut total = 0;
            let mut found = 0;
            for &q in &engine.owners[querying].definition_owners[dq] {
                total += queried[querying].get(&q).copied().unwrap_or_default();
                found += engine.owners[indexed].definition_owners[di]
                    .iter()
                    .filter_map(|&i| shared[direction].get(&(q, i)).copied())
                    .max()
                    .unwrap_or_default();
            }
            if total == 0 {
                0.
            } else {
                found as f64 / total as f64
            }
        };
        let name = |engine: &Engine<'_>, b: usize, a: usize| {
            let names = [(0, b), (1, a)].map(|(s, d)| {
                engine.defs[s].definitions()[d]
                    .part
                    .name()
                    .unwrap_or_default()
                    .to_owned()
            });
            !names[0].is_empty() && names[0] == names[1]
        };
        let mut candidates: [BTreeMap<usize, Vec<(usize, Support)>>; 2] = Default::default();
        for &(b, a) in &keys {
            let support = Support {
                forward: share(engine, 1, a, b),
                reverse: share(engine, 0, b, a),
                name: name(engine, b, a),
            };
            candidates[0].entry(b).or_default().push((a, support));
            candidates[1].entry(a).or_default().push((b, support));
        }
        for list in candidates.iter_mut().flat_map(|c| c.values_mut()) {
            list.sort_by(|x, y| {
                y.1.score()
                    .total_cmp(&x.1.score())
                    .then(y.1.name.cmp(&x.1.name))
                    .then(x.0.cmp(&y.0))
            });
        }
        let undescribed = [0, 1].map(|side| {
            open[side]
                .iter()
                .copied()
                .filter(|&d| {
                    engine.owners[side].definition_owners[d]
                        .iter()
                        .all(|o| queried[side].get(o).copied().unwrap_or_default() == 0)
                })
                .collect()
        });
        Ok(Self {
            candidates,
            undescribed,
            limited,
            clipped,
            rejected: BTreeSet::new(),
            limited_pairs: BTreeSet::new(),
            budget_pairs: BTreeSet::new(),
        })
    }

    fn list(&self, side: usize, definition: usize) -> &[(usize, Support)] {
        self.candidates[side]
            .get(&definition)
            .map_or(&[], Vec::as_slice)
    }

    fn note(&mut self, found: &Evaluation, b: usize, a: usize) {
        let set = if found.budget {
            &mut self.budget_pairs
        } else if found.limited {
            &mut self.limited_pairs
        } else {
            &mut self.rejected
        };
        set.insert((b, a));
    }

    /// Why an unmatched definition has no pair. It is a tested absence only when every
    /// candidate was rejected by a finished fit or taken by a confirmed pair, and no candidate
    /// was cut from the shortlist.
    fn unmatched(
        &self,
        side: usize,
        definition: usize,
        confirmed: &[BTreeSet<usize>; 2],
        claimed: &[BTreeSet<usize>; 2],
        floor: f64,
    ) -> (UnmatchedKind, UnmatchedReason) {
        let unverified = |reason| (UnmatchedKind::Unverified, reason);
        if self.limited[side].contains(&definition) {
            return unverified(UnmatchedReason::RetrievalLimited);
        }
        if self.undescribed[side].contains(&definition) {
            return unverified(UnmatchedReason::NoDescriptors);
        }
        let key = |other: usize| {
            if side == 0 {
                (definition, other)
            } else {
                (other, definition)
            }
        };
        let mut reason = None;
        for &(other, support) in self.list(side, definition) {
            let pair = key(other);
            let settled = self.rejected.contains(&pair) || confirmed[1 - side].contains(&other);
            if settled {
                continue;
            }
            let this = if self.budget_pairs.contains(&pair) {
                UnmatchedReason::FitBudget
            } else if self.limited_pairs.contains(&pair) {
                UnmatchedReason::FitLimited
            } else if claimed[1 - side].contains(&other) {
                UnmatchedReason::CandidateUncertain
            } else if support.forward.max(support.reverse) < floor && !support.name {
                UnmatchedReason::LowSupport
            } else {
                UnmatchedReason::AlternativesLimit
            };
            reason = Some(reason.map_or(this, |r: UnmatchedReason| r.min(this)));
        }
        if let Some(reason) = reason {
            return unverified(reason);
        }
        if self.clipped[side].contains(&definition) {
            return unverified(UnmatchedReason::ShortlistLimit);
        }
        if self.list(side, definition).is_empty() {
            (UnmatchedKind::TestedAbsent, UnmatchedReason::NoCandidate)
        } else {
            (
                UnmatchedKind::TestedAbsent,
                UnmatchedReason::CandidatesRejected,
            )
        }
    }
}

fn automatic(
    engine: &mut Engine<'_>,
    retrieved: &mut Retrieval,
    claimed: &mut [BTreeSet<usize>; 2],
    pairs: &mut Vec<DefinitionPair>,
    accepted: &mut Vec<Accepted>,
) -> Result<(), DefinitionError> {
    let options = *engine.options;
    // Preliminary proposals: mutual best with a clear lead on both sides.
    let open_best =
        |retrieved: &Retrieval, side: usize, d: usize, claimed: &[BTreeSet<usize>; 2]| {
            retrieved
                .list(side, d)
                .iter()
                .filter(|(o, _)| !claimed[1 - side].contains(o))
                .take(2)
                .copied()
                .collect::<Vec<_>>()
        };
    let mut proposals = Vec::new();
    for &a in retrieved.candidates[1].keys() {
        if claimed[1].contains(&a) {
            continue;
        }
        let best_a = open_best(retrieved, 1, a, claimed);
        let Some(&(b, support)) = best_a.first() else {
            continue;
        };
        let best_b = open_best(retrieved, 0, b, claimed);
        let leads = |list: &[(usize, Support)]| {
            list.get(1).is_none_or(|second| {
                // An equal second never leads, whatever the lead option.
                second.1.score() < support.score()
                    && second.1.score() <= options.lead * support.score()
            })
        };
        if best_b.first().is_some_and(|x| x.0 == a)
            && support.score() >= options.support_floor
            && leads(&best_a)
            && leads(&best_b)
        {
            proposals.push((b, a, support));
        }
    }
    engine.work.proposals = proposals.len();
    proposals.sort_by(|x, y| {
        y.2.score()
            .total_cmp(&x.2.score())
            .then((x.0, x.1).cmp(&(y.0, y.1)))
    });
    for (b, a, _) in proposals {
        if claimed[0].contains(&b) || claimed[1].contains(&a) {
            continue;
        }
        let found = engine.evaluate(b, a, None)?;
        if found.strong(&options) {
            claimed[0].insert(b);
            claimed[1].insert(a);
            accepted.push(Accepted {
                pair: pairs.len(),
                unmatched: found.unmatched.clone(),
            });
            pairs.push(pair_from(
                b,
                a,
                PairSource::Automatic,
                Confidence::Confirmed,
                found,
                &[PairReason::MutualBest],
            ));
        } else {
            retrieved.note(&found, b, a);
        }
    }
    // Widen for the rest, the best-supported first.
    let mut queue = retrieved.candidates[1]
        .iter()
        .filter(|(a, _)| !claimed[1].contains(a))
        .map(|(&a, list)| (list.first().map_or(0., |c| c.1.score()), a))
        .collect::<Vec<_>>();
    queue.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
    for (_, a) in queue {
        if claimed[1].contains(&a) {
            continue;
        }
        let options_list = retrieved
            .list(1, a)
            .iter()
            .filter(|(b, _)| !claimed[0].contains(b))
            .copied()
            .collect::<Vec<_>>();
        let eligible = options_list
            .iter()
            .filter(|(_, s)| s.forward.max(s.reverse) >= options.support_floor || s.name)
            .take(options.max_alternatives)
            .copied()
            .collect::<Vec<_>>();
        engine.work.skipped_low_support += options_list
            .iter()
            .filter(|(_, s)| s.forward.max(s.reverse) < options.support_floor && !s.name)
            .count();
        if eligible.is_empty() {
            continue;
        }
        engine.work.widened += 1;
        let mut tried = Vec::new();
        for &(b, support) in &eligible {
            let found = engine.evaluate(b, a, None)?;
            let strong = found.strong(&options);
            tried.push((b, support, found));
            if strong {
                break;
            }
        }
        if let Some((b, support, found)) = tried.last()
            && found.strong(&options)
            && found.geometry == SparseGeometry::AllMatched
            && tie_set(engine, retrieved, claimed, pairs, (*b, a), *support)?
        {
            continue;
        }
        let best = tried
            .iter()
            .enumerate()
            .filter(|(_, (_, _, f))| f.fits.is_some())
            .max_by(|(i, (_, _, x)), (j, (_, _, y))| {
                (x.strong(&options), x.consistent)
                    .cmp(&(y.strong(&options), y.consistent))
                    .then(x.share().total_cmp(&y.share()))
                    .then(x.matched().cmp(&y.matched()))
                    .then(j.cmp(i))
            })
            .map(|(i, _)| i);
        let Some(best) = best else {
            for (b, _, found) in &tried {
                retrieved.note(found, *b, a);
            }
            continue;
        };
        let competing = tried
            .iter()
            .enumerate()
            .any(|(i, (_, _, f))| i != best && f.fits.is_some());
        let (b, _, found) = tried.swap_remove(best);
        // A losing candidate that also fits competes with the pair; it is not rejected.
        for (other, _, f) in tried.iter().filter(|(_, _, f)| f.fits.is_none()) {
            retrieved.note(f, *other, a);
        }
        let strong = found.strong(&options);
        let mut extra = vec![PairReason::Widened];
        if !strong {
            extra.push(PairReason::WeakFit);
        }
        if competing {
            extra.push(PairReason::Competing);
        }
        let confidence = if strong && !competing {
            Confidence::Confirmed
        } else {
            Confidence::Uncertain
        };
        claimed[0].insert(b);
        claimed[1].insert(a);
        accepted.push(Accepted {
            pair: pairs.len(),
            unmatched: found.unmatched.clone(),
        });
        pairs.push(pair_from(
            b,
            a,
            PairSource::Automatic,
            confidence,
            found,
            &extra,
        ));
    }
    Ok(())
}

/// After a full fit of `(b, a)`, finds every open definition whose retrieval evidence ties with
/// it on either side and pairs each that also fits in full, so placements choose among them by
/// pose. The pairs are uncertain when a budget skipped part of the set. Returns whether a tie set
/// of more than one pair was recorded.
fn tie_set(
    engine: &mut Engine<'_>,
    retrieved: &mut Retrieval,
    claimed: &mut [BTreeSet<usize>; 2],
    pairs: &mut Vec<DefinitionPair>,
    (b, a): (usize, usize),
    support: Support,
) -> Result<bool, DefinitionError> {
    let ties = |list: &[(usize, Support)], taken: &BTreeSet<usize>| {
        list.iter()
            .filter(|(d, s)| {
                !taken.contains(d) && s.score() == support.score() && s.name == support.name
            })
            .map(|(d, _)| *d)
            .collect::<Vec<_>>()
    };
    let befores = ties(retrieved.list(1, a), &claimed[0]);
    let afters = ties(retrieved.list(0, b), &claimed[1]);
    if befores.len() < 2 && afters.len() < 2 {
        return Ok(false);
    }
    let mut found = Vec::new();
    let mut skipped = false;
    for &tb in &befores {
        for &ta in &afters {
            let evaluation = engine.evaluate(tb, ta, None)?;
            skipped |= evaluation.budget;
            if evaluation.strong(engine.options)
                && evaluation.geometry == SparseGeometry::AllMatched
            {
                found.push((tb, ta, evaluation));
            } else {
                retrieved.note(&evaluation, tb, ta);
            }
        }
    }
    // A set the budget cut stays a tie set, however few of its pairs were fitted.
    if (found.len() < 2 && !skipped) || !found.iter().any(|f| (f.0, f.1) == (b, a)) {
        return Ok(false);
    }
    engine.work.tie_sets += 1;
    let (confidence, extra) = if skipped {
        (
            Confidence::Uncertain,
            &[
                PairReason::Widened,
                PairReason::Interchangeable,
                PairReason::Budget,
            ][..],
        )
    } else {
        (
            Confidence::Confirmed,
            &[PairReason::Widened, PairReason::Interchangeable][..],
        )
    };
    for (tb, ta, evaluation) in found {
        claimed[0].insert(tb);
        claimed[1].insert(ta);
        pairs.push(pair_from(
            tb,
            ta,
            PairSource::Automatic,
            confidence,
            evaluation,
            extra,
        ));
    }
    Ok(true)
}
