/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Matches the comparison definitions of two in-memory assemblies: cheap two-way retrieval and a
//! preliminary assignment first, then sparse pose fits only where they are needed, then a search
//! near unexplained geometry for split, merge and replacement candidates.
//!
//! Coordinates: `L` maps after-local to before-local part coordinates; the frame `G` maps
//! after-world to before-world coordinates.

mod known;
mod owners;
mod residual;
mod search;

#[cfg(test)]
mod tests;

use std::time::Duration;

use golf_core::part::Owner;
use golf_ops::MatchOptions;
use golf_ops::PoseFit;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;

use crate::ComparisonDefinitions;
use crate::LocalFits;
use crate::PoseTolerance;

/// Relationships the caller already knows, in comparison-definition indices. They are validated
/// before any geometric work, and reserve their definitions from automatic matching.
#[derive(Clone, Debug, Default)]
pub struct KnownDefinitions {
    pub pairs: Vec<KnownPair>,
    pub splits: Vec<KnownGroup>,
    pub merges: Vec<KnownGroup>,
    /// After definitions declared new.
    pub added: Vec<usize>,
    /// Before definitions declared removed.
    pub removed: Vec<usize>,
    /// Definition pairs of explicitly paired or grouped placements. They are fitted for those
    /// placements and never claim the definitions for other uses.
    pub placement_fits: Vec<KnownPair>,
    /// Fits computed earlier in the same comparison, reused without fitting again.
    pub prefitted: Vec<(usize, usize, LocalFits)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KnownPair {
    pub before: usize,
    pub after: usize,
    /// After-local to before-local; when given, no fit runs for the pair.
    pub local: Option<Rigid<Isometry3>>,
}

/// One split (one before, several after) or merge (several before, one after).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownGroup {
    pub before: Vec<usize>,
    pub after: Vec<usize>,
}

/// Thresholds and work limits of [`match_definitions`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DefinitionOptions {
    /// Slacks and limits of each sparse pose fit.
    pub pose: MatchOptions,
    /// Agreement of owner fits within one definition pair, and of equivalent fits.
    pub tolerance: PoseTolerance,
    /// With `false`, only known relationships are compared and the rest is left unexamined.
    pub automatic: bool,
    /// After-world to before-world, for the spatial search near unexplained geometry.
    pub frame: Rigid<Isometry3>,
    /// Share of distinct edge descriptions, on the better-supported side, below which a pair
    /// with no other lead is not fitted. From zero to one.
    pub support_floor: f64,
    /// A mutual best candidate leads when the next candidate's support is at most this share of
    /// its own, on both sides. From zero to one.
    pub lead: f64,
    /// Share of the vertices of each side a fit must match to be a strong fit. From zero to one.
    pub strong_share: f64,
    /// Most candidates retained per definition and direction after ranking.
    pub max_shortlist: usize,
    /// Most candidates fitted for one definition when no strong fit is found.
    pub max_alternatives: usize,
    /// Most descriptor-index visits per retrieval query.
    pub max_visits: usize,
    /// Most distinct owner-pair pose fits in the whole comparison.
    pub max_fits: usize,
    /// Most single-pose classifications in the whole comparison, for owner consistency and the
    /// spatial search.
    pub max_classifications: usize,
    /// Most unexplained clusters searched per definition pair.
    pub max_clusters: usize,
    /// Search near unexplained geometry for complementary pieces and replacements.
    pub residual_search: bool,
}

/// Full classifications per pose fit. Two gave the same assignments as sixteen on the Follower
/// Arm pair, in a third of the time.
const POSE_VERIFICATIONS: usize = 2;
const SUPPORT_FLOOR: f64 = 0.2;
const LEAD: f64 = 0.8;
const STRONG_SHARE: f64 = 0.5;
const SHORTLIST: usize = 8;
const ALTERNATIVES: usize = 4;
const VISITS: usize = 1_000_000;
const FITS: usize = 10_000;
const CLASSIFICATIONS: usize = 10_000;
const CLUSTERS: usize = 8;

impl Default for DefinitionOptions {
    fn default() -> Self {
        Self {
            pose: MatchOptions {
                max_verifications: POSE_VERIFICATIONS,
                ..MatchOptions::default()
            },
            tolerance: PoseTolerance::default(),
            automatic: true,
            frame: Rigid::IDENTITY,
            support_floor: SUPPORT_FLOOR,
            lead: LEAD,
            strong_share: STRONG_SHARE,
            max_shortlist: SHORTLIST,
            max_alternatives: ALTERNATIVES,
            max_visits: VISITS,
            max_fits: FITS,
            max_classifications: CLASSIFICATIONS,
            max_clusters: CLUSTERS,
            residual_search: true,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DefinitionError {
    #[error("the {side} assembly has no comparison definition {index}")]
    UnknownDefinition { side: Side, index: usize },
    #[error("the {side} definition {index} is in two relationships: {reason}")]
    Conflict {
        side: Side,
        index: usize,
        reason: &'static str,
    },
    #[error("a split needs one before and at least two after definitions; a merge the reverse")]
    GroupShape,
    #[error("definition options are invalid: {0}")]
    Options(&'static str),
    #[error(transparent)]
    Geometry(#[from] golf_ops::OpError),
    #[error(transparent)]
    Placement(#[from] golf_spaces::PlacementError),
    #[error("the pair has no fit: {0:?}")]
    NoFit(Vec<PairReason>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    Before,
    After,
}

impl std::fmt::Display for Side {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Before => "before",
            Self::After => "after",
        })
    }
}

/// The result of [`match_definitions`]. Indices are comparison-definition indices.
#[derive(Clone, Debug)]
pub struct DefinitionMatches {
    pub pairs: Vec<DefinitionPair>,
    pub groups: Vec<DefinitionGroup>,
    /// Before then after.
    pub unmatched: [Vec<UnmatchedDefinition>; 2],
    pub work: DefinitionWork,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairSource {
    Assigned,
    Automatic,
    /// Fitted only for explicitly paired placements; not a claim on the definitions.
    PlacementOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    Confirmed,
    Uncertain,
}

/// What the sparse fit shows about the geometry of a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SparseGeometry {
    /// Every vertex and whole edge of both selections matched at the fit. Faces are not
    /// classified, so this does not prove that the shapes are equal.
    AllMatched,
    /// The fit holds, and some vertices or edges of either side are unmatched.
    Changed,
    /// No complete fit was checked.
    Unknown,
}

/// Why a pair has its confidence, or why it was fitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PairReason {
    /// Each was the other's best candidate, with a clear lead.
    MutualBest,
    /// Chosen after fitting several candidates.
    Widened,
    /// The fit came from where the placements sit, after retrieval found nothing.
    Spatial,
    /// The fit matches less than [`DefinitionOptions::strong_share`] of a side.
    WeakFit,
    /// Another candidate fitted as well.
    Competing,
    /// The owners of the selections do not agree on one fit.
    InconsistentOwners,
    /// An owner of either selection has no counterpart.
    UnpairedOwners,
    /// A search limit stopped a fit, so a better fit may exist.
    FitLimited,
    /// No fit could be found.
    NoFit,
    /// The fit leaves a turn free.
    Underconstrained,
    /// The fit fully matches, and so do other pairs among definitions with the same evidence;
    /// placements choose among them by pose.
    Interchangeable,
    /// A fit or check budget skipped part of the evidence.
    Budget,
}

/// One relationship between a before and an after definition.
#[derive(Clone, Debug)]
pub struct DefinitionPair {
    pub before: usize,
    pub after: usize,
    pub source: PairSource,
    pub confidence: Confidence,
    pub geometry: SparseGeometry,
    /// `None` when no fit was found.
    pub fits: Option<LocalFits>,
    pub owners: Vec<OwnerFit>,
    /// Matched and total vertices of each side, before first, summed over owners.
    pub vertices: [golf_ops::MatchCount; 2],
    pub reasons: Vec<PairReason>,
    /// Unexplained vertex clusters searched near this pair, and what explained them.
    pub residuals: Vec<ResidualCluster>,
    /// The index in [`KnownDefinitions::placement_fits`] this record answers, for
    /// [`PairSource::PlacementOnly`].
    pub placement_fit: Option<usize>,
}

/// The fit of one before owner and one after owner of a pair.
#[derive(Clone, Debug)]
pub struct OwnerFit {
    pub before: Owner,
    pub after: Owner,
    /// `None` for a supplied fit.
    pub fit: Option<PoseFit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    /// One before definition corresponds to several after definitions.
    Split,
    /// Several before definitions correspond to one after definition.
    Merge,
    /// Definitions occupy the same space without matching geometry.
    Replacement,
}

/// A split, merge or replacement.
#[derive(Clone, Debug)]
pub struct DefinitionGroup {
    pub kind: GroupKind,
    pub before: Vec<usize>,
    pub after: Vec<usize>,
    /// Assigned by the caller, which confirms the group; automatic groups are hypotheses.
    pub assigned: bool,
    pub members: Vec<MemberEvidence>,
    /// The before and after occurrences whose placements support an automatic group, ascending;
    /// empty for an assigned group, which covers every placement.
    pub placements: [Vec<usize>; 2],
}

/// Evidence that one definition of a group explains geometry of the definition on the other
/// side.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberEvidence {
    pub before: usize,
    pub after: usize,
    /// The before and after occurrences whose placements gave the pose.
    pub occurrences: [usize; 2],
    /// Previously unexplained vertices of the single side that this member matches.
    pub explained: usize,
    /// Matched and total vertices of the member's own selection.
    pub member_vertices: golf_ops::MatchCount,
}

/// Unmatched vertices of one owner of a pair that are joined by edges, and the result of the
/// search near them.
#[derive(Clone, Debug, PartialEq)]
pub struct ResidualCluster {
    pub side: Side,
    pub owner: Owner,
    pub vertices: usize,
    /// The most vertices nearby definitions explain at any one use of the pair.
    pub explained: usize,
    /// Opposing occurrences whose bounds met the cluster's.
    pub nearby: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnmatchedKind {
    /// Declared added or removed.
    Declared,
    /// Every candidate was checked by a finished search, and none matched.
    TestedAbsent,
    /// Not checked in full; see the reason.
    Unverified,
    /// Would be absent, but the other side's import may have omitted it.
    Provisional,
    /// Outside a focused comparison.
    Unexamined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnmatchedReason {
    Declared,
    NoCandidate,
    CandidatesRejected,
    /// The definition has no edge that retrieval can describe.
    NoDescriptors,
    RetrievalLimited,
    FitBudget,
    FitLimited,
    /// A candidate was taken by an uncertain pair.
    CandidateUncertain,
    /// A candidate was not fitted because [`DefinitionOptions::max_alternatives`] was reached.
    AlternativesLimit,
    /// Support was below the floor, so a candidate was not fitted.
    LowSupport,
    /// Candidates were cut to [`DefinitionOptions::max_shortlist`].
    ShortlistLimit,
    /// The definition may belong to a split, merge or replacement.
    GroupMember,
    OutOfScope,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnmatchedDefinition {
    pub definition: usize,
    pub kind: UnmatchedKind,
    pub reason: UnmatchedReason,
}

/// Counts of the work [`match_definitions`] did, and how long each stage took.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DefinitionWork {
    /// Distinct owners indexed, before then after.
    pub owners: [usize; 2],
    pub descriptor_visits: usize,
    /// Owner candidates retrieved, forward (after queries before) then reverse.
    pub retrieved: [usize; 2],
    pub retrieval_limited: bool,
    /// Definition pairs with retrieval evidence.
    pub candidate_pairs: usize,
    /// Mutual best proposals made before any fit.
    pub proposals: usize,
    /// Candidate pairs skipped below the support floor.
    pub skipped_low_support: usize,
    /// Distinct owner-pair fits run.
    pub fits: usize,
    /// Owner-pair fits answered from earlier work.
    pub fit_reuse: usize,
    /// Owner checks answered from an earlier check at the same relative pose.
    pub check_reuse: usize,
    /// Owner shortlists cut to [`DefinitionOptions::max_shortlist`].
    pub shortlist_clipped: usize,
    /// Sets of interchangeable definition pairs.
    pub tie_sets: usize,
    pub fits_rejected: usize,
    /// Full pose verifications for searches with and without a fitted pose, respectively.
    pub fitted_verifications: usize,
    pub rejected_verifications: usize,
    /// Fits run again with the default verification limit after a weak, limited fit.
    pub escalated_fits: usize,
    pub fit_budget_reached: bool,
    pub classifications: usize,
    pub classification_budget_reached: bool,
    /// Definitions whose candidates were widened past the preliminary proposal.
    pub widened: usize,
    pub residual_clusters: usize,
    /// Clusters not searched because of [`DefinitionOptions::max_clusters`].
    pub residual_clusters_dropped: usize,
    pub residual_candidates: usize,
    pub group_hypotheses: usize,
    pub time: StageTimes,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StageTimes {
    pub index: Duration,
    /// Checking and fitting the known pairs, included in `checking` and `fitting` too.
    pub known: Duration,
    /// Every single-pose check.
    pub checking: Duration,
    pub retrieval: Duration,
    pub fitting: Duration,
    /// Portion of fitting spent on searches that returned no pose.
    pub rejected_fitting: Duration,
    pub residual: Duration,
}

/// Matches the comparison definitions of two assemblies.
///
/// # Errors
///
/// [`DefinitionError`] when `known` names an absent definition, claims one definition twice, or
/// has a malformed group, when `options` is invalid, or when a part's records cannot be read.
pub fn match_definitions(
    before: &ComparisonDefinitions,
    after: &ComparisonDefinitions,
    known: &KnownDefinitions,
    options: &DefinitionOptions,
) -> Result<DefinitionMatches, DefinitionError> {
    known::validate(before, after, known)?;
    validate_options(options)?;
    search::run(before, after, known, options)
}

/// Fits one definition pair, or takes `local` as its fit, as [`match_definitions`] would, with
/// the work it did.
///
/// # Errors
///
/// [`DefinitionError::NoFit`] when no consistent fit is found, and as [`match_definitions`].
pub fn fit_definition_pair(
    before: &ComparisonDefinitions,
    after: &ComparisonDefinitions,
    pair: &KnownPair,
    options: &DefinitionOptions,
) -> Result<(LocalFits, DefinitionWork), DefinitionError> {
    known::validate(
        before,
        after,
        &KnownDefinitions {
            placement_fits: vec![pair.clone()],
            ..KnownDefinitions::default()
        },
    )?;
    validate_options(options)?;
    search::fit_one(before, after, pair, options)
}

fn validate_options(options: &DefinitionOptions) -> Result<(), DefinitionError> {
    let share = |x: f64| (0. ..=1.).contains(&x);
    if !share(options.support_floor) || !share(options.lead) || !share(options.strong_share) {
        return Err(DefinitionError::Options(
            "support floor, lead and strong share must be from zero to one",
        ));
    }
    options
        .tolerance
        .validate()
        .map_err(|_| DefinitionError::Options("pose tolerances must be finite and positive"))
}
