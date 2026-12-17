/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Compares the parts of two in-memory assemblies: which definitions correspond, and which
//! placements moved, changed, appeared or disappeared.
//!
//! Coordinates: `L` maps after-local to before-local part coordinates; the frame `G` maps
//! after-world to before-world coordinates.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::part::OccurrenceRef;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use serde::Deserialize;
use serde::Serialize;

use crate::ComparedAssembly;
use crate::ComparisonDefinitions;
use crate::DefinitionKey;
use crate::InputError;
use crate::LocalFits;
use crate::definitions::Confidence;
use crate::definitions::DefinitionError;
use crate::definitions::DefinitionMatches;
use crate::definitions::DefinitionOptions;
use crate::definitions::GroupKind;
use crate::definitions::KnownDefinitions;
use crate::definitions::KnownGroup;
use crate::definitions::KnownPair;
use crate::definitions::PairReason;
use crate::definitions::PairSource;
use crate::definitions::SparseGeometry;
use crate::definitions::UnmatchedReason;
use crate::definitions::fit_definition_pair;
use crate::definitions::match_definitions;
use crate::placement_assignment::AssignmentLimits;
use crate::placement_assignment::ComparisonFrame;
use crate::placement_assignment::FittedPair;
use crate::placement_assignment::FrameChoice;
use crate::placement_assignment::Placement;
use crate::placement_assignment::PlacementError;
use crate::placement_assignment::PlacementPair;
use crate::placement_assignment::PlacementProblem;
use crate::placement_assignment::ReservedPair;
use crate::placement_assignment::Unassigned;
use crate::placement_assignment::assign_placements;

/// A relationship the caller knows before the comparison runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Assignment {
    Parts {
        before: DefinitionKey,
        after: DefinitionKey,
        /// After-local to before-local; when given, the pair is not fitted.
        local: Option<Rigid<Isometry3>>,
    },
    SplitParts {
        before: DefinitionKey,
        after: Vec<DefinitionKey>,
    },
    MergeParts {
        before: Vec<DefinitionKey>,
        after: DefinitionKey,
    },
    AddedPart(DefinitionKey),
    RemovedPart(DefinitionKey),
    Placements {
        before: OccurrenceRef,
        after: OccurrenceRef,
        local: Option<Rigid<Isometry3>>,
    },
    SplitPlacement {
        before: OccurrenceRef,
        after: Vec<OccurrenceRef>,
        /// After-world to before-world for this group's details, replacing the assembly frame.
        transform: Option<Rigid<Isometry3>>,
    },
    MergePlacements {
        before: Vec<OccurrenceRef>,
        after: OccurrenceRef,
        transform: Option<Rigid<Isometry3>>,
    },
    AddedPlacement(OccurrenceRef),
    RemovedPlacement(OccurrenceRef),
}

/// How the comparison frame is chosen.
#[derive(Clone, Debug, PartialEq)]
pub enum FrameRequest {
    /// The assembly frames coincide.
    Identity,
    /// After-world to before-world.
    Transform(Rigid<Isometry3>),
    /// Two placements, one on each side, that did not move.
    Anchor {
        before: OccurrenceRef,
        after: OccurrenceRef,
        /// The anchor's after-local to before-local fit; required when its part does not have
        /// one constrained fit.
        local: Option<Rigid<Isometry3>>,
    },
}

#[derive(Clone, Debug)]
pub struct CompareRequest {
    pub assignments: Vec<Assignment>,
    pub frame: FrameRequest,
    /// With `false`, only assigned relationships are compared.
    pub automatic: bool,
    /// `automatic` and `frame` here are replaced by the request's.
    pub options: DefinitionOptions,
}

/// A rigid transform: rotate, then translate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transform {
    pub translation: [f64; 3],
    /// Quaternion components in x, y, z, w order.
    pub rotation: [f64; 4],
}

impl From<Rigid<Isometry3>> for Transform {
    fn from(transform: Rigid<Isometry3>) -> Self {
        Self {
            translation: transform.raw().translation.to_array(),
            rotation: transform.raw().rotation.to_array(),
        }
    }
}

impl Transform {
    /// # Errors
    ///
    /// When the translation is not finite or the rotation is not of unit length.
    pub fn rigid(&self) -> Result<Rigid<Isometry3>, golf_spaces::PlacementError> {
        Rigid::new(Isometry3::from_parts(
            golf_spaces::Vector3::from_array(self.translation),
            golf_spaces::Rotation3::from_array(self.rotation),
        ))
    }
}

macro_rules! names {
    ($ty:ident { $($variant:ident => $name:literal),+ $(,)? }) => {
        impl $ty {
            pub fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MatchSide {
    Before,
    After,
}
names!(MatchSide { Before => "before", After => "after" });

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameSource {
    Identity,
    Explicit,
    Anchor {
        before: OccurrenceRef,
        after: OccurrenceRef,
    },
}

impl FrameSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::Explicit => "explicit",
            Self::Anchor { .. } => "anchor",
        }
    }

    pub fn anchor(&self) -> Option<(&OccurrenceRef, &OccurrenceRef)> {
        match self {
            Self::Anchor { before, after } => Some((before, after)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolvedFrame {
    /// After-world to before-world.
    pub transform: Transform,
    pub source: FrameSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartShape {
    OneToOne,
    Split,
    Merge,
}
names!(PartShape { OneToOne => "one_to_one", Split => "split", Merge => "merge" });

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartStatus {
    Assigned,
    Accepted,
    Uncertain,
}
names!(PartStatus { Assigned => "assigned", Accepted => "accepted", Uncertain => "uncertain" });

/// What the fit shows about the shapes of a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GeometryVerdict {
    /// Every vertex and whole edge matched at the fit. Faces are not compared, so this does not
    /// prove the shapes are equal.
    Unchanged,
    Changed,
    Unknown,
}
names!(GeometryVerdict { Unchanged => "unchanged", Changed => "changed", Unknown => "unknown" });

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PlacementStatus {
    Unchanged,
    Moved,
    Modified,
    Added,
    Removed,
    Uncertain,
}
names!(PlacementStatus {
    Unchanged => "unchanged",
    Moved => "moved",
    Modified => "modified",
    Added => "added",
    Removed => "removed",
    Uncertain => "uncertain",
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HypothesisKind {
    Split,
    Merge,
    Replacement,
}
names!(HypothesisKind { Split => "split", Merge => "merge", Replacement => "replacement" });

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnmatchedPartKind {
    /// Declared, or every candidate was checked by a finished search.
    ConfirmedAbsence,
    /// Not checked in full.
    Unverified,
    /// Would be absent, but the other side's import may have omitted it.
    Provisional,
    /// Outside a focused comparison.
    Unexamined,
}
names!(UnmatchedPartKind {
    ConfirmedAbsence => "confirmed_absence",
    Unverified => "unverified",
    Provisional => "provisional",
    Unexamined => "unexamined",
});

/// A relationship between comparison definitions, by index on each side.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartMatch {
    pub before: Vec<usize>,
    pub after: Vec<usize>,
    /// The uses this row covers on each side: every unreserved use of its definitions for
    /// a definition match, and only the named uses for a placement-only match.
    pub before_occurrences: Vec<OccurrenceRef>,
    pub after_occurrences: Vec<OccurrenceRef>,
    pub shape: PartShape,
    pub status: PartStatus,
    pub geometry: GeometryVerdict,
    /// After-local to before-local, for a one-to-one match with a fit.
    pub local: Option<Transform>,
    pub underconstrained: bool,
    /// An explicit split or merge, which permits grouped material comparisons.
    pub confirmed_group: bool,
    /// Fitted only for explicitly paired placements; not a match of the definitions' other uses.
    pub placement_only: bool,
    pub reasons: Vec<String>,
}

/// A split, merge or replacement the search suggests; never confirmed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hypothesis {
    pub before: Vec<usize>,
    pub after: Vec<usize>,
    /// The placements that support the hypothesis, on each side.
    pub before_occurrences: Vec<OccurrenceRef>,
    pub after_occurrences: Vec<OccurrenceRef>,
    pub kind: HypothesisKind,
    pub reasons: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacementMovement {
    /// The part's motion in before-world coordinates.
    pub transform: Transform,
    pub translation: f64,
    /// In radians.
    pub angle: f64,
}

/// The placements on each side that correspond; one side is empty for an addition or removal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacementMatch {
    pub before: Vec<OccurrenceRef>,
    pub after: Vec<OccurrenceRef>,
    /// Index into [`PartMatches::parts`].
    pub part: Option<usize>,
    /// Sorted, without duplicates; several may hold at once.
    pub statuses: Vec<PlacementStatus>,
    /// The chosen after-local to before-local fit for this placement pair.
    pub local: Option<Transform>,
    pub movement: Option<PlacementMovement>,
    /// The part's rotation is undetermined, so movement compares translation only.
    pub orientation_uncertain: bool,
    /// Placed by an explicit placement assignment.
    pub assigned: bool,
    /// After-world to before-world for this group's details, replacing the assembly frame.
    pub group_transform: Option<Transform>,
    /// An explicit placement group, or a complete unambiguous use of an explicit definition
    /// group, which permits a grouped material comparison.
    pub confirmed_group: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnmatchedPart {
    pub side: MatchSide,
    pub definition: usize,
    pub occurrences: Vec<OccurrenceRef>,
    pub kind: UnmatchedPartKind,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartMatchWork {
    counters: Vec<(String, u64)>,
}

impl PartMatchWork {
    pub fn counters(&self) -> Vec<(String, u64)> {
        self.counters.clone()
    }

    pub fn get(&self, name: &str) -> Option<u64> {
        self.counters
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| *v)
    }
}

/// The result of [`compare_parts`]. Refers to occurrences by reference and to parts by
/// comparison-definition index on each side; holds no geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartMatches {
    pub automatic: bool,
    /// No import omission, search limit or unverified absence affects the result.
    pub complete: bool,
    pub issues: Vec<String>,
    pub frame: ResolvedFrame,
    pub parts: Vec<PartMatch>,
    pub hypotheses: Vec<Hypothesis>,
    pub placements: Vec<PlacementMatch>,
    pub unmatched: Vec<UnmatchedPart>,
    pub work: PartMatchWork,
}

#[derive(Debug, thiserror::Error)]
pub enum PartCompareError {
    #[error("invalid comparison request: {0}")]
    Invalid(#[from] InvalidRequest),
    #[error("comparison failed: {0}")]
    Failed(#[from] ComparisonFailure),
}

#[derive(Debug, thiserror::Error)]
pub enum InvalidRequest {
    #[error("{side} assembly: {source}")]
    Input {
        side: &'static str,
        source: InputError,
    },
    #[error(transparent)]
    Definitions(DefinitionError),
    #[error(transparent)]
    Placements(PlacementError),
    #[error("{side} occurrence {reference:?} is not in the {side} assembly")]
    UnknownOccurrence {
        side: &'static str,
        reference: OccurrenceRef,
    },
    #[error("{side} occurrence {reference:?} selects no geometry")]
    EmptySelection {
        side: &'static str,
        reference: OccurrenceRef,
    },
    #[error("{side} occurrence {reference:?} is in more than one placement assignment")]
    PlacementConflict {
        side: &'static str,
        reference: OccurrenceRef,
    },
    #[error(
        "a placement split needs one before and at least two after occurrences; a merge the reverse"
    )]
    GroupShape,
    #[error("the anchor's parts have no fit; supply the anchor's local transform: {0}")]
    AnchorFit(DefinitionError),
    #[error(
        "the anchor's local transforms disagree: anchor, placement pair and part pair must give the same one"
    )]
    AnchorLocalConflict,
    #[error("the anchor's parts are declared added, removed, grouped or paired with other parts")]
    AnchorDefinitionConflict,
}

#[derive(Debug, thiserror::Error)]
pub enum ComparisonFailure {
    #[error(transparent)]
    Definitions(DefinitionError),
    #[error(transparent)]
    Placement(PlacementError),
}

impl From<DefinitionError> for PartCompareError {
    fn from(error: DefinitionError) -> Self {
        match error {
            DefinitionError::Geometry(_) | DefinitionError::Placement(_) => {
                Self::Failed(ComparisonFailure::Definitions(error))
            }
            _ => Self::Invalid(InvalidRequest::Definitions(error)),
        }
    }
}

impl From<PlacementError> for PartCompareError {
    fn from(error: PlacementError) -> Self {
        match error {
            PlacementError::Placement(_) => Self::Failed(ComparisonFailure::Placement(error)),
            _ => Self::Invalid(InvalidRequest::Placements(error)),
        }
    }
}

impl From<golf_spaces::PlacementError> for PartCompareError {
    fn from(error: golf_spaces::PlacementError) -> Self {
        Self::Failed(ComparisonFailure::Placement(error.into()))
    }
}

const SIDES: [&str; 2] = ["before", "after"];

/// Compares the parts of `before` and `after`.
///
/// # Errors
///
/// [`PartCompareError::Invalid`] for malformed input, unknown or conflicting assignments and
/// unusable anchors, all found before any fit; [`PartCompareError::Failed`] when geometry cannot
/// be read or a transform leaves the finite range.
pub fn compare_parts(
    before: &ComparedAssembly,
    after: &ComparedAssembly,
    request: &CompareRequest,
) -> Result<PartMatches, PartCompareError> {
    let sides = [
        ComparisonDefinitions::new(before).map_err(|source| InvalidRequest::Input {
            side: SIDES[0],
            source,
        })?,
        ComparisonDefinitions::new(after).map_err(|source| InvalidRequest::Input {
            side: SIDES[1],
            source,
        })?,
    ];
    let mut plan = Plan::new(&sides, &request.assignments)?;
    let frame = plan.frame(&sides, &request.frame, &request.options)?;
    let options = DefinitionOptions {
        automatic: request.automatic,
        frame: frame.after_to_before,
        max_fits: request
            .options
            .max_fits
            .saturating_sub(plan.anchor_work.as_ref().map_or(0, |w| w.fits)),
        max_classifications: request
            .options
            .max_classifications
            .saturating_sub(plan.anchor_work.as_ref().map_or(0, |w| w.classifications)),
        ..request.options
    };
    let matches = match_definitions(&sides[0], &sides[1], &plan.known, &options)?;
    Builder {
        sides: &sides,
        assemblies: [before, after],
        imports: [before.import.as_ref(), after.import.as_ref()],
        plan: &plan,
        matches: &matches,
        frame,
        anchor: plan.anchor.clone(),
        automatic: request.automatic,
        options: &options,
    }
    .build()
}

/// An explicit placement split or merge, by occurrence ordinal.
struct PlacementGroup {
    before: Vec<usize>,
    after: Vec<usize>,
    transform: Option<Rigid<Isometry3>>,
}

/// The request translated to definition indices and occurrence ordinals.
struct Plan {
    known: KnownDefinitions,
    /// Explicit placement pairs and the anchor.
    reserved: Vec<Reserved>,
    groups: Vec<PlacementGroup>,
    added: Vec<usize>,
    removed: Vec<usize>,
    /// Occurrences claimed by placement assignments, before then after.
    claimed: [BTreeSet<usize>; 2],
    anchor: Option<(OccurrenceRef, OccurrenceRef)>,
    /// The anchor pair's fit work, done before the definition search.
    anchor_work: Option<crate::DefinitionWork>,
}

/// An explicit placement pair, by occurrence ordinal.
struct Reserved {
    before: usize,
    after: usize,
    /// Index into [`KnownDefinitions::placement_fits`].
    fit: usize,
}

impl Plan {
    fn new(
        sides: &[ComparisonDefinitions; 2],
        assignments: &[Assignment],
    ) -> Result<Self, PartCompareError> {
        let mut plan = Self {
            known: KnownDefinitions::default(),
            reserved: Vec::new(),
            groups: Vec::new(),
            added: Vec::new(),
            removed: Vec::new(),
            claimed: [BTreeSet::new(), BTreeSet::new()],
            anchor: None,
            anchor_work: None,
        };
        let definition = |side: usize, key: &DefinitionKey| {
            sides[side]
                .resolve(key)
                .map_err(|source| InvalidRequest::Input {
                    side: SIDES[side],
                    source,
                })
        };
        for assignment in assignments {
            match assignment {
                Assignment::Parts {
                    before,
                    after,
                    local,
                } => plan.known.pairs.push(KnownPair {
                    before: definition(0, before)?,
                    after: definition(1, after)?,
                    local: *local,
                }),
                Assignment::SplitParts { before, after } => plan.known.splits.push(KnownGroup {
                    before: vec![definition(0, before)?],
                    after: after
                        .iter()
                        .map(|key| definition(1, key))
                        .collect::<Result<_, _>>()?,
                }),
                Assignment::MergeParts { before, after } => plan.known.merges.push(KnownGroup {
                    before: before
                        .iter()
                        .map(|key| definition(0, key))
                        .collect::<Result<_, _>>()?,
                    after: vec![definition(1, after)?],
                }),
                Assignment::AddedPart(key) => plan.known.added.push(definition(1, key)?),
                Assignment::RemovedPart(key) => plan.known.removed.push(definition(0, key)?),
                Assignment::Placements {
                    before,
                    after,
                    local,
                } => {
                    let b = plan.claim(sides, 0, before)?;
                    let a = plan.claim(sides, 1, after)?;
                    plan.known.placement_fits.push(KnownPair {
                        before: Self::selected(sides, 0, b, before)?,
                        after: Self::selected(sides, 1, a, after)?,
                        local: *local,
                    });
                    plan.reserved.push(Reserved {
                        before: b,
                        after: a,
                        fit: plan.known.placement_fits.len() - 1,
                    });
                }
                Assignment::SplitPlacement {
                    before,
                    after,
                    transform,
                } => {
                    if after.len() < 2 {
                        return Err(InvalidRequest::GroupShape.into());
                    }
                    let group = PlacementGroup {
                        before: vec![plan.claim_selected(sides, 0, before)?],
                        after: after
                            .iter()
                            .map(|r| plan.claim_selected(sides, 1, r))
                            .collect::<Result<_, _>>()?,
                        transform: *transform,
                    };
                    plan.groups.push(group);
                }
                Assignment::MergePlacements {
                    before,
                    after,
                    transform,
                } => {
                    if before.len() < 2 {
                        return Err(InvalidRequest::GroupShape.into());
                    }
                    let group = PlacementGroup {
                        before: before
                            .iter()
                            .map(|r| plan.claim_selected(sides, 0, r))
                            .collect::<Result<_, _>>()?,
                        after: vec![plan.claim_selected(sides, 1, after)?],
                        transform: *transform,
                    };
                    plan.groups.push(group);
                }
                Assignment::AddedPlacement(reference) => {
                    let a = plan.claim(sides, 1, reference)?;
                    plan.added.push(a);
                }
                Assignment::RemovedPlacement(reference) => {
                    let b = plan.claim(sides, 0, reference)?;
                    plan.removed.push(b);
                }
            }
        }
        Ok(plan)
    }

    fn occurrence(
        sides: &[ComparisonDefinitions; 2],
        side: usize,
        reference: &OccurrenceRef,
    ) -> Result<usize, InvalidRequest> {
        sides[side]
            .occurrence(reference)
            .ok_or_else(|| InvalidRequest::UnknownOccurrence {
                side: SIDES[side],
                reference: reference.clone(),
            })
    }

    fn selected(
        sides: &[ComparisonDefinitions; 2],
        side: usize,
        occurrence: usize,
        reference: &OccurrenceRef,
    ) -> Result<usize, InvalidRequest> {
        sides[side]
            .occurrence_definition(occurrence)
            .ok_or_else(|| InvalidRequest::EmptySelection {
                side: SIDES[side],
                reference: reference.clone(),
            })
    }

    fn claim(
        &mut self,
        sides: &[ComparisonDefinitions; 2],
        side: usize,
        reference: &OccurrenceRef,
    ) -> Result<usize, InvalidRequest> {
        let occurrence = Self::occurrence(sides, side, reference)?;
        if !self.claimed[side].insert(occurrence) {
            return Err(InvalidRequest::PlacementConflict {
                side: SIDES[side],
                reference: reference.clone(),
            });
        }
        Ok(occurrence)
    }

    fn claim_selected(
        &mut self,
        sides: &[ComparisonDefinitions; 2],
        side: usize,
        reference: &OccurrenceRef,
    ) -> Result<usize, InvalidRequest> {
        let occurrence = self.claim(sides, side, reference)?;
        Self::selected(sides, side, occurrence, reference)?;
        Ok(occurrence)
    }

    /// Resolves the frame. An anchor is checked against the placement assignments before any
    /// fit; its pair is then fitted once, and that fit serves the frame, the definition search
    /// and the anchor's own placement pair.
    fn frame(
        &mut self,
        sides: &[ComparisonDefinitions; 2],
        request: &FrameRequest,
        options: &DefinitionOptions,
    ) -> Result<ComparisonFrame, PartCompareError> {
        let (before, after, anchor_local) = match request {
            FrameRequest::Identity => return Ok(ComparisonFrame::IDENTITY),
            FrameRequest::Transform(transform) => {
                return Ok(ComparisonFrame::resolve(
                    FrameChoice::Transform(*transform),
                    &[],
                    &[],
                    &[],
                )?);
            }
            FrameRequest::Anchor {
                before,
                after,
                local,
            } => (before, after, *local),
        };
        let b = Self::occurrence(sides, 0, before)?;
        let a = Self::occurrence(sides, 1, after)?;
        let bd = Self::selected(sides, 0, b, before)?;
        let ad = Self::selected(sides, 1, a, after)?;
        // The anchor's definitions must not be declared removed, added, grouped or paired with
        // other definitions; a part pair on them lends its local transform.
        let known = &self.known;
        let conflict = known.removed.contains(&bd)
            || known.added.contains(&ad)
            || known
                .splits
                .iter()
                .chain(&known.merges)
                .any(|g| g.before.contains(&bd) || g.after.contains(&ad))
            || known
                .pairs
                .iter()
                .any(|p| (p.before == bd) != (p.after == ad));
        if conflict {
            return Err(InvalidRequest::AnchorDefinitionConflict.into());
        }
        let part_local = known
            .pairs
            .iter()
            .find(|p| p.before == bd && p.after == ad)
            .and_then(|p| p.local);
        let explicit = self
            .reserved
            .iter()
            .find(|r| r.before == b && r.after == a)
            .map(|r| r.fit);
        let placement_local = match explicit {
            Some(fit) => self.known.placement_fits[fit].local,
            None => {
                // Anything else that claims an anchor occurrence contradicts it being unmoved.
                for (side, occurrence, reference) in [(0, b, before), (1, a, after)] {
                    if self.claimed[side].contains(&occurrence) {
                        return Err(InvalidRequest::PlacementConflict {
                            side: SIDES[side],
                            reference: reference.clone(),
                        }
                        .into());
                    }
                }
                None
            }
        };
        let supplied = [placement_local, anchor_local, part_local]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        for pair in supplied.windows(2) {
            if !options
                .tolerance
                .same_delta(pair[0].inverse()?.compose(pair[1])?)
            {
                return Err(InvalidRequest::AnchorLocalConflict.into());
            }
        }
        let local = supplied.first().copied();
        let fits = match local {
            Some(local) => LocalFits::supplied(local),
            None => {
                let (fits, work) = fit_definition_pair(
                    &sides[0],
                    &sides[1],
                    &KnownPair {
                        before: bd,
                        after: ad,
                        local: None,
                    },
                    &DefinitionOptions {
                        frame: Rigid::IDENTITY,
                        ..*options
                    },
                )
                .map_err(|error| match error {
                    DefinitionError::NoFit(_) => {
                        PartCompareError::Invalid(InvalidRequest::AnchorFit(error))
                    }
                    error => error.into(),
                })?;
                self.anchor_work = Some(work);
                self.known.prefitted.push((bd, ad, fits.clone()));
                fits
            }
        };
        let world = |side: usize, occurrence: usize| {
            sides[side]
                .occurrence_world(occurrence)
                .ok_or(PlacementError::UnknownOccurrence {
                    side: if side == 0 {
                        crate::placement_assignment::PlacementSide::Before
                    } else {
                        crate::placement_assignment::PlacementSide::After
                    },
                    occurrence,
                })
        };
        let frame = ComparisonFrame::resolve(
            FrameChoice::Anchor {
                before: b,
                after: a,
                local,
            },
            &[Placement {
                occurrence: b,
                definition: bd,
                world: world(0, b)?,
            }],
            &[Placement {
                occurrence: a,
                definition: ad,
                world: world(1, a)?,
            }],
            &[FittedPair {
                before: bd,
                after: ad,
                fits,
            }],
        )?;
        match explicit {
            Some(fit) => self.known.placement_fits[fit].local = local,
            None => {
                self.claimed[0].insert(b);
                self.claimed[1].insert(a);
                self.known.placement_fits.push(KnownPair {
                    before: bd,
                    after: ad,
                    local,
                });
                self.reserved.push(Reserved {
                    before: b,
                    after: a,
                    fit: self.known.placement_fits.len() - 1,
                });
            }
        }
        self.anchor = Some((before.clone(), after.clone()));
        Ok(frame)
    }
}

struct Builder<'a> {
    sides: &'a [ComparisonDefinitions; 2],
    assemblies: [&'a ComparedAssembly; 2],
    imports: [Option<&'a crate::ImportEvidence>; 2],
    plan: &'a Plan,
    matches: &'a DefinitionMatches,
    frame: ComparisonFrame,
    anchor: Option<(OccurrenceRef, OccurrenceRef)>,
    automatic: bool,
    options: &'a DefinitionOptions,
}

impl Builder<'_> {
    fn reference(&self, side: usize, occurrence: usize) -> OccurrenceRef {
        self.assemblies[side].occurrences[occurrence]
            .reference
            .clone()
    }

    fn may_omit(&self, side: usize) -> bool {
        self.imports[side].is_some_and(crate::ImportEvidence::may_omit)
    }

    fn build(self) -> Result<PartMatches, PartCompareError> {
        let matches = self.matches;
        let records = &matches.pairs;
        let assigned_groups = matches
            .groups
            .iter()
            .filter(|g| g.assigned)
            .collect::<Vec<_>>();
        // Uses of each explicit definition group's members that no placement assignment names.
        let group_members = assigned_groups
            .iter()
            .map(|group| [&group.before, &group.after].map(|definitions| definitions.as_slice()))
            .map(|members| {
                [0, 1].map(|side| {
                    members[side]
                        .iter()
                        .map(|&d| self.unclaimed_uses(side, d))
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();
        let mut definition_group_occurrences = [BTreeSet::new(), BTreeSet::new()];
        group_members.iter().for_each(|members| {
            (0..2).for_each(|side| {
                definition_group_occurrences[side].extend(members[side].iter().flatten().copied())
            })
        });

        // A focused comparison covers explicit placements and every use of explicitly assigned
        // definitions; a placement assignment never brings in its definitions' other uses.
        let known = &self.plan.known;
        let assigned_definitions = [
            known
                .pairs
                .iter()
                .map(|p| p.before)
                .chain(known.removed.iter().copied())
                .collect::<BTreeSet<_>>(),
            known
                .pairs
                .iter()
                .map(|p| p.after)
                .chain(known.added.iter().copied())
                .collect::<BTreeSet<_>>(),
        ];
        let in_scope = |side: usize, occurrence: usize, definition: usize| {
            self.automatic
                || self.plan.claimed[side].contains(&occurrence)
                || definition_group_occurrences[side].contains(&occurrence)
                || assigned_definitions[side].contains(&definition)
        };
        let placements = [0, 1].map(|side| {
            (0..self.sides[side].occurrence_count())
                .filter_map(|occurrence| {
                    let definition = self.sides[side].occurrence_definition(occurrence)?;
                    let world = self.sides[side].occurrence_world(occurrence)?;
                    in_scope(side, occurrence, definition).then_some(Placement {
                        occurrence,
                        definition,
                        world,
                    })
                })
                .collect::<Vec<_>>()
        });

        // Definition-level records pair the unreserved uses; each placement-only record serves
        // only the explicit placement pair it was fitted for.
        let fitted_records = (0..records.len())
            .filter(|&i| records[i].placement_fit.is_none() && records[i].fits.is_some())
            .collect::<Vec<_>>();
        let fitted = fitted_records
            .iter()
            .filter_map(|&i| {
                Some(FittedPair {
                    before: records[i].before,
                    after: records[i].after,
                    fits: records[i].fits.clone()?,
                })
            })
            .collect::<Vec<_>>();
        let mut reserved = Vec::new();
        let mut reserved_records = Vec::new();
        let mut unfitted = Vec::new();
        for r in &self.plan.reserved {
            let record = records.iter().position(|p| p.placement_fit == Some(r.fit));
            match record.and_then(|i| Some((i, records[i].fits.clone()?))) {
                Some((i, fits)) => {
                    reserved.push(ReservedPair {
                        before: r.before,
                        after: r.after,
                        fits: Some(fits),
                    });
                    reserved_records.push(i);
                }
                None => unfitted.push((r.before, r.after, record)),
            }
        }
        let excluded = [0, 1].map(|side| {
            let mut set = definition_group_occurrences[side].clone();
            self.plan.groups.iter().for_each(|g| {
                set.extend(if side == 0 { &g.before } else { &g.after });
            });
            set.extend(if side == 0 {
                &self.plan.removed
            } else {
                &self.plan.added
            });
            unfitted.iter().for_each(|&(b, a, _)| {
                set.insert(if side == 0 { b } else { a });
            });
            // Only occurrences that are placements can be excluded.
            set.retain(|o| placements[side].iter().any(|p| p.occurrence == *o));
            set.into_iter().collect::<Vec<_>>()
        });
        let assignment = assign_placements(&PlacementProblem {
            before: &placements[0],
            after: &placements[1],
            pairs: &fitted,
            reserved: &reserved,
            excluded: [&excluded[0], &excluded[1]],
            frame: &self.frame,
            tolerance: self.options.tolerance,
            limits: AssignmentLimits::default(),
        })?;
        let pair_records = assignment
            .pairs
            .iter()
            .map(|pair| match pair.fitted_pair {
                Some(i) => fitted_records[i],
                None => {
                    let i = reserved
                        .iter()
                        .position(|r| r.before == pair.before && r.after == pair.after)
                        .expect("a pair without a fitted pair is a reservation");
                    reserved_records[i]
                }
            })
            .collect::<Vec<_>>();

        // A record of interchangeable definitions is reported only where a placement uses it.
        let used = pair_records
            .iter()
            .copied()
            .chain(unfitted.iter().filter_map(|&(_, _, record)| record))
            .collect::<BTreeSet<_>>();
        let interchangeable = |i: usize| records[i].reasons.contains(&PairReason::Interchangeable);
        let why_unassigned =
            [&assignment.unassigned_before, &assignment.unassigned_after].map(|list| {
                list.iter()
                    .copied()
                    .collect::<BTreeMap<usize, Unassigned>>()
            });
        // A definition whose placements the assignment did not finish, so its interchangeable
        // records stay candidates.
        let limited = |side: usize, definition: usize| {
            self.sides[side].definitions()[definition]
                .occurrences
                .iter()
                .any(|o| why_unassigned[side].get(o) == Some(&Unassigned::Limited))
        };
        let tie_limited = |i: usize| {
            interchangeable(i) && (limited(0, records[i].before) || limited(1, records[i].after))
        };
        let mut parts = Vec::new();
        let mut rows = BTreeMap::new();
        for (i, pair) in records.iter().enumerate() {
            if interchangeable(i) && !used.contains(&i) && !tie_limited(i) {
                continue;
            }
            let covered = |side: usize| -> Vec<usize> {
                let paired = || {
                    assignment
                        .pairs
                        .iter()
                        .zip(&pair_records)
                        .filter(|&(_, &r)| r == i)
                        .map(|(p, _)| if side == 0 { p.before } else { p.after })
                };
                if pair.placement_fit.is_some() {
                    paired()
                        .chain(
                            unfitted
                                .iter()
                                .filter(|u| u.2 == Some(i))
                                .map(|u| if side == 0 { u.0 } else { u.1 }),
                        )
                        .collect()
                } else if interchangeable(i) {
                    paired().collect()
                } else {
                    self.unclaimed_uses(side, if side == 0 { pair.before } else { pair.after })
                        .into_iter()
                        .filter(|&o| {
                            placements[side].iter().any(|p| p.occurrence == o)
                                && !definition_group_occurrences[side].contains(&o)
                        })
                        .collect()
                }
            };
            let [before_uses, after_uses] = [covered(0), covered(1)];
            rows.insert(i, parts.len());
            parts.push(PartMatch {
                before: vec![pair.before],
                after: vec![pair.after],
                before_occurrences: before_uses.iter().map(|&o| self.reference(0, o)).collect(),
                after_occurrences: after_uses.iter().map(|&o| self.reference(1, o)).collect(),
                shape: PartShape::OneToOne,
                status: match (pair.source, pair.confidence) {
                    (PairSource::Assigned | PairSource::PlacementOnly, _) => PartStatus::Assigned,
                    (PairSource::Automatic, _) if tie_limited(i) => PartStatus::Uncertain,
                    (PairSource::Automatic, Confidence::Confirmed) => PartStatus::Accepted,
                    (PairSource::Automatic, Confidence::Uncertain) => PartStatus::Uncertain,
                },
                geometry: verdict(pair.geometry),
                local: pair
                    .fits
                    .as_ref()
                    .and_then(|fits| fits.fits.first())
                    .map(|&fit| fit.into()),
                underconstrained: pair.fits.as_ref().is_some_and(|fits| fits.underconstrained),
                confirmed_group: false,
                placement_only: pair.source == PairSource::PlacementOnly,
                reasons: pair
                    .reasons
                    .iter()
                    .map(|&r| pair_reason(r).to_owned())
                    .chain(tie_limited(i).then(|| "assignment_limited".to_owned()))
                    .collect(),
            });
        }
        let mut hypotheses = Vec::new();
        let mut group_rows = Vec::new();
        for group in &matches.groups {
            if group.assigned {
                let members = &group_members[group_rows.len()];
                group_rows.push(parts.len());
                parts.push(PartMatch {
                    before: group.before.clone(),
                    after: group.after.clone(),
                    before_occurrences: members[0]
                        .iter()
                        .flatten()
                        .map(|&o| self.reference(0, o))
                        .collect(),
                    after_occurrences: members[1]
                        .iter()
                        .flatten()
                        .map(|&o| self.reference(1, o))
                        .collect(),
                    shape: match group.kind {
                        GroupKind::Split => PartShape::Split,
                        GroupKind::Merge | GroupKind::Replacement => PartShape::Merge,
                    },
                    status: PartStatus::Assigned,
                    geometry: GeometryVerdict::Unknown,
                    local: None,
                    underconstrained: false,
                    confirmed_group: true,
                    placement_only: false,
                    reasons: Vec::new(),
                });
            } else {
                hypotheses.push(Hypothesis {
                    before: group.before.clone(),
                    after: group.after.clone(),
                    before_occurrences: group.placements[0]
                        .iter()
                        .map(|&o| self.reference(0, o))
                        .collect(),
                    after_occurrences: group.placements[1]
                        .iter()
                        .map(|&o| self.reference(1, o))
                        .collect(),
                    kind: match group.kind {
                        GroupKind::Split => HypothesisKind::Split,
                        GroupKind::Merge => HypothesisKind::Merge,
                        GroupKind::Replacement => HypothesisKind::Replacement,
                    },
                    reasons: std::iter::once(
                        match group.kind {
                            GroupKind::Split => {
                                "one before part may correspond to several after parts"
                            }
                            GroupKind::Merge => {
                                "several before parts may correspond to one after part"
                            }
                            GroupKind::Replacement => {
                                "the parts occupy the same space without matching geometry"
                            }
                        }
                        .to_owned(),
                    )
                    .chain(group.members.iter().map(|m| {
                        format!(
                            "after definition {} matches {} unexplained vertices of before \
                             definition {} (before occurrence {}, after occurrence {})",
                            m.after, m.explained, m.before, m.occurrences[0], m.occurrences[1]
                        )
                    }))
                    .chain(std::iter::once(
                        "not confirmed: assign the group to compare it".to_owned(),
                    ))
                    .collect(),
                });
            }
        }

        let unmatched_kind = [0, 1].map(|side| {
            matches.unmatched[side]
                .iter()
                .map(|u| (u.definition, u))
                .collect::<BTreeMap<_, _>>()
        });
        let mut placements_out = Vec::new();
        for (&part, members) in group_rows.iter().zip(&group_members) {
            let complete = members
                .iter()
                .all(|side| side.iter().all(|uses| uses.len() == 1));
            if complete {
                placements_out.push(PlacementMatch {
                    before: members[0]
                        .iter()
                        .flatten()
                        .map(|&o| self.reference(0, o))
                        .collect(),
                    after: members[1]
                        .iter()
                        .flatten()
                        .map(|&o| self.reference(1, o))
                        .collect(),
                    part: Some(part),
                    statuses: vec![PlacementStatus::Modified],
                    local: None,
                    movement: None,
                    orientation_uncertain: false,
                    assigned: false,
                    group_transform: None,
                    confirmed_group: true,
                });
            } else {
                for (side, lists) in members.iter().enumerate() {
                    for &o in lists.iter().flatten() {
                        let mut record =
                            self.single(side, o, vec![PlacementStatus::Uncertain], false);
                        record.part = Some(part);
                        placements_out.push(record);
                    }
                }
            }
        }
        for (pair, &record) in assignment.pairs.iter().zip(&pair_records) {
            placements_out.push(self.pair_record(
                pair,
                &records[record],
                rows.get(&record).copied(),
            ));
        }
        for &(b, a, record) in &unfitted {
            placements_out.push(PlacementMatch {
                before: vec![self.reference(0, b)],
                after: vec![self.reference(1, a)],
                part: record.and_then(|r| rows.get(&r).copied()),
                statuses: vec![PlacementStatus::Uncertain],
                local: None,
                movement: None,
                orientation_uncertain: false,
                assigned: true,
                group_transform: None,
                confirmed_group: false,
            });
        }
        for group in &self.plan.groups {
            placements_out.push(PlacementMatch {
                before: group.before.iter().map(|&o| self.reference(0, o)).collect(),
                after: group.after.iter().map(|&o| self.reference(1, o)).collect(),
                part: None,
                statuses: vec![PlacementStatus::Modified],
                local: None,
                movement: None,
                orientation_uncertain: false,
                assigned: true,
                group_transform: group.transform.map(Transform::from),
                confirmed_group: true,
            });
        }
        for (side, list, status) in [
            (0, &self.plan.removed, PlacementStatus::Removed),
            (1, &self.plan.added, PlacementStatus::Added),
        ] {
            for &o in list {
                placements_out.push(self.single(side, o, vec![status], true));
            }
        }
        // Every relationship of the definition is confirmed and no budget skipped a candidate, so
        // a use the assignment leaves over is a real change in count.
        let settled = |side: usize, definition: usize| {
            records
                .iter()
                .filter(|p| p.placement_fit.is_none())
                .filter(|p| (if side == 0 { p.before } else { p.after }) == definition)
                .all(|p| {
                    p.confidence == Confidence::Confirmed
                        && !p.reasons.contains(&PairReason::Budget)
                })
        };
        // The row a definition's unpaired uses belong to: its definition-level, not
        // interchangeable, record.
        let definition_row = |side: usize, definition: usize| {
            records
                .iter()
                .enumerate()
                .filter(|(i, p)| p.placement_fit.is_none() && !interchangeable(*i))
                .find(|(_, p)| (if side == 0 { p.before } else { p.after }) == definition)
                .and_then(|(i, _)| rows.get(&i).copied())
        };
        for (side, list) in [
            (0, &assignment.unassigned_before),
            (1, &assignment.unassigned_after),
        ] {
            let (absent, other) = if side == 0 {
                (PlacementStatus::Removed, 1)
            } else {
                (PlacementStatus::Added, 0)
            };
            for &(o, why) in list {
                let statuses = match why {
                    Unassigned::Excluded => continue,
                    Unassigned::Limited => vec![PlacementStatus::Uncertain],
                    Unassigned::Surplus
                        if !self.sides[side]
                            .occurrence_definition(o)
                            .is_some_and(|d| settled(side, d)) =>
                    {
                        vec![PlacementStatus::Uncertain]
                    }
                    Unassigned::Surplus => {
                        let mut statuses = vec![absent];
                        if self.may_omit(other) {
                            statuses.push(PlacementStatus::Uncertain);
                        }
                        statuses
                    }
                    Unassigned::NoCounterpart => {
                        let definition = self.sides[side].occurrence_definition(o);
                        match definition
                            .and_then(|d| unmatched_kind[side].get(&d))
                            .map(|u| u.kind)
                        {
                            Some(crate::definitions::UnmatchedKind::Unexamined) => continue,
                            Some(
                                crate::definitions::UnmatchedKind::Declared
                                | crate::definitions::UnmatchedKind::TestedAbsent,
                            ) if !self.may_omit(other) => vec![absent],
                            Some(
                                crate::definitions::UnmatchedKind::Declared
                                | crate::definitions::UnmatchedKind::TestedAbsent
                                | crate::definitions::UnmatchedKind::Provisional,
                            ) => vec![absent, PlacementStatus::Uncertain],
                            Some(crate::definitions::UnmatchedKind::Unverified) | None => {
                                vec![PlacementStatus::Uncertain]
                            }
                        }
                    }
                };
                let mut record = self.single(side, o, statuses, false);
                record.part = self.sides[side]
                    .occurrence_definition(o)
                    .and_then(|d| definition_row(side, d));
                placements_out.push(record);
            }
        }

        // Interchangeable definitions whose every placement a finished assignment left as surplus
        // are absent.
        let tied_unused = [0, 1].map(|side| {
            let definition = |p: &crate::DefinitionPair| if side == 0 { p.before } else { p.after };
            records
                .iter()
                .enumerate()
                .filter(|&(i, _)| interchangeable(i))
                .map(|(_, p)| definition(p))
                .filter(|&d| {
                    !records
                        .iter()
                        .enumerate()
                        .any(|(i, p)| definition(p) == d && rows.contains_key(&i))
                        && !unmatched_kind[side].contains_key(&d)
                        && self.sides[side].definitions()[d]
                            .occurrences
                            .iter()
                            .filter(|o| placements[side].iter().any(|p| p.occurrence == **o))
                            .all(|o| why_unassigned[side].get(o) == Some(&Unassigned::Surplus))
                })
                .collect::<BTreeSet<_>>()
        });
        let unmatched = [0, 1]
            .into_iter()
            .flat_map(|side| matches.unmatched[side].iter().map(move |u| (side, u)))
            .map(|(side, u)| UnmatchedPart {
                side: if side == 0 {
                    MatchSide::Before
                } else {
                    MatchSide::After
                },
                definition: u.definition,
                occurrences: self.sides[side].definitions()[u.definition]
                    .occurrences
                    .iter()
                    .map(|&o| self.reference(side, o))
                    .collect(),
                kind: match u.kind {
                    crate::definitions::UnmatchedKind::Declared
                    | crate::definitions::UnmatchedKind::TestedAbsent => {
                        if self.may_omit(1 - side) {
                            UnmatchedPartKind::Provisional
                        } else {
                            UnmatchedPartKind::ConfirmedAbsence
                        }
                    }
                    crate::definitions::UnmatchedKind::Unverified => UnmatchedPartKind::Unverified,
                    crate::definitions::UnmatchedKind::Provisional => {
                        UnmatchedPartKind::Provisional
                    }
                    crate::definitions::UnmatchedKind::Unexamined => UnmatchedPartKind::Unexamined,
                },
                reason: unmatched_reason(u.reason).to_owned(),
            })
            .chain([0, 1].into_iter().flat_map(|side| {
                let this = &self;
                tied_unused[side]
                    .iter()
                    .map(move |&definition| UnmatchedPart {
                        side: if side == 0 {
                            MatchSide::Before
                        } else {
                            MatchSide::After
                        },
                        definition,
                        occurrences: this.sides[side].definitions()[definition]
                            .occurrences
                            .iter()
                            .map(|&o| this.reference(side, o))
                            .collect(),
                        kind: if !settled(side, definition) {
                            UnmatchedPartKind::Unverified
                        } else if this.may_omit(1 - side) {
                            UnmatchedPartKind::Provisional
                        } else {
                            UnmatchedPartKind::ConfirmedAbsence
                        },
                        reason: if settled(side, definition) {
                            "interchangeable_counterparts_used"
                        } else {
                            "interchangeable_unverified"
                        }
                        .to_owned(),
                    })
            }))
            .collect::<Vec<_>>();

        let mut issues = Vec::new();
        for (side, import) in SIDES.iter().zip(self.imports) {
            if let Some(import) = import {
                issues.extend(
                    import
                        .warnings
                        .iter()
                        .map(|w| format!("{} import: {w}", side)),
                );
                if !import.complete {
                    issues.push(format!("{} import is incomplete", side));
                }
                if import.faces_skipped > 0 {
                    issues.push(format!(
                        "{} import skipped {} faces",
                        side, import.faces_skipped
                    ));
                }
            }
        }
        // The anchor's fit shares the comparison's budget, so its work counts in the totals.
        let anchor = self.plan.anchor_work.clone().unwrap_or_default();
        let mut total = matches.work.clone();
        total.fits += anchor.fits;
        total.fit_reuse += anchor.fit_reuse;
        total.fits_rejected += anchor.fits_rejected;
        total.fitted_verifications += anchor.fitted_verifications;
        total.rejected_verifications += anchor.rejected_verifications;
        total.classifications += anchor.classifications;
        total.check_reuse += anchor.check_reuse;
        total.escalated_fits += anchor.escalated_fits;
        total.fit_budget_reached |= anchor.fit_budget_reached;
        total.classification_budget_reached |= anchor.classification_budget_reached;
        total.time.fitting += anchor.time.fitting;
        total.time.rejected_fitting += anchor.time.rejected_fitting;
        total.time.checking += anchor.time.checking;
        let work = &total;
        if work.retrieval_limited {
            issues.push("candidate retrieval reached its visit limit".to_owned());
        }
        if work.fit_budget_reached {
            issues.push("the fit budget was reached".to_owned());
        }
        if work.classification_budget_reached {
            issues.push("the classification budget was reached".to_owned());
        }
        if work.shortlist_clipped > 0 {
            issues.push(format!(
                "{} candidate shortlists were clipped, so a counterpart may have been missed",
                work.shortlist_clipped
            ));
        }
        if work.residual_clusters_dropped > 0 {
            issues.push(format!(
                "{} unexplained regions were not searched for split, merge or replacement pieces",
                work.residual_clusters_dropped
            ));
        }
        if assignment.work.limited_groups > 0 {
            issues.push(format!(
                "{} placement groups were too large to assign",
                assignment.work.limited_groups
            ));
        }
        let limited_pairs = matches
            .pairs
            .iter()
            .filter(|p| p.reasons.contains(&PairReason::FitLimited))
            .count();
        if limited_pairs > 0 {
            issues.push(format!(
                "{limited_pairs} part matches stopped at a fit search limit; a better fit may exist"
            ));
        }
        let uncertain_pairs = matches
            .pairs
            .iter()
            .filter(|p| p.confidence == Confidence::Uncertain)
            .count();
        if uncertain_pairs > 0 {
            issues.push(format!("{uncertain_pairs} part matches are uncertain"));
        }
        let unverified = [0, 1].map(|side| {
            unmatched
                .iter()
                .filter(|u| {
                    u.side.as_str() == SIDES[side]
                        && matches!(
                            u.kind,
                            UnmatchedPartKind::Unverified | UnmatchedPartKind::Provisional
                        )
                })
                .count()
        });
        for (side, count) in unverified.into_iter().enumerate() {
            if count > 0 {
                issues.push(format!(
                    "{count} {} parts are unmatched without a finished search; they are not confirmed {}",
                    SIDES[side],
                    if side == 0 { "removed" } else { "added" }
                ));
            }
        }
        if !hypotheses.is_empty() {
            issues.push(format!(
                "{} possible splits, merges or replacements need confirmation",
                hypotheses.len()
            ));
        }
        let matched = placements_out
            .iter()
            .filter(|p| p.movement.is_some() && !p.assigned)
            .collect::<Vec<_>>();
        if self.anchor.is_none()
            && self.frame.source == crate::placement_assignment::FrameOrigin::Identity
            && matched.len() > 1
            && matched
                .iter()
                .all(|p| p.statuses.contains(&PlacementStatus::Moved))
        {
            issues.push(
                "every matched placement moved; the assembly origins or the poses of moving parts may \
                 differ. For a different origin, supply a frame transform or an anchor pair; a \
                 different pose needs no frame"
                    .to_owned(),
            );
        }
        let complete = !self.may_omit(0)
            && !self.may_omit(1)
            && !work.retrieval_limited
            && !work.fit_budget_reached
            && !work.classification_budget_reached
            && work.shortlist_clipped == 0
            && work.residual_clusters_dropped == 0
            && assignment.work.limited_groups == 0
            && limited_pairs == 0
            && unverified == [0, 0];

        let micros = |d: std::time::Duration| u64::try_from(d.as_micros()).unwrap_or(u64::MAX);
        let count = |n: usize| n as u64;
        let counters = vec![
            ("owners_before", count(work.owners[0])),
            ("owners_after", count(work.owners[1])),
            ("descriptor_visits", count(work.descriptor_visits)),
            ("retrieved_forward", count(work.retrieved[0])),
            ("retrieved_reverse", count(work.retrieved[1])),
            ("candidate_pairs", count(work.candidate_pairs)),
            ("proposals", count(work.proposals)),
            ("skipped_low_support", count(work.skipped_low_support)),
            ("fits", count(work.fits)),
            ("anchor_fits", count(anchor.fits)),
            ("anchor_classifications", count(anchor.classifications)),
            ("fit_reuse", count(work.fit_reuse)),
            ("fits_rejected", count(work.fits_rejected)),
            ("fitted_verifications", count(work.fitted_verifications)),
            ("rejected_verifications", count(work.rejected_verifications)),
            ("classifications", count(work.classifications)),
            ("check_reuse", count(work.check_reuse)),
            ("tie_sets", count(work.tie_sets)),
            ("shortlist_clipped", count(work.shortlist_clipped)),
            ("widened", count(work.widened)),
            ("residual_clusters", count(work.residual_clusters)),
            (
                "residual_clusters_dropped",
                count(work.residual_clusters_dropped),
            ),
            ("residual_candidates", count(work.residual_candidates)),
            ("group_hypotheses", count(work.group_hypotheses)),
            ("index_us", micros(work.time.index)),
            ("retrieval_us", micros(work.time.retrieval)),
            ("fitting_us", micros(work.time.fitting)),
            ("rejected_fitting_us", micros(work.time.rejected_fitting)),
            ("residual_us", micros(work.time.residual)),
            ("escalated_fits", count(work.escalated_fits)),
            ("known_us", micros(work.time.known)),
            ("checking_us", micros(work.time.checking)),
            ("placement_groups", count(assignment.work.groups)),
            (
                "placement_cost_evaluations",
                count(assignment.work.cost_evaluations),
            ),
            (
                "placement_matrix_cells",
                count(assignment.work.matrix_cells),
            ),
            (
                "placement_unmoved_pairs",
                count(assignment.work.unmoved_pairs),
            ),
            (
                "placement_limited_groups",
                count(assignment.work.limited_groups),
            ),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();

        Ok(PartMatches {
            automatic: self.automatic,
            complete,
            issues,
            frame: ResolvedFrame {
                transform: self.frame.after_to_before.into(),
                source: match self.anchor {
                    Some((before, after)) => FrameSource::Anchor { before, after },
                    None if self.frame.source
                        == crate::placement_assignment::FrameOrigin::Explicit =>
                    {
                        FrameSource::Explicit
                    }
                    None => FrameSource::Identity,
                },
            },
            parts,
            hypotheses,
            placements: placements_out,
            unmatched,
            work: PartMatchWork { counters },
        })
    }

    /// Occurrences of `definition` not claimed by placement assignments.
    fn unclaimed_uses(&self, side: usize, definition: usize) -> Vec<usize> {
        self.sides[side].definitions()[definition]
            .occurrences
            .iter()
            .copied()
            .filter(|o| !self.plan.claimed[side].contains(o))
            .collect()
    }

    fn single(
        &self,
        side: usize,
        occurrence: usize,
        statuses: Vec<PlacementStatus>,
        assigned: bool,
    ) -> PlacementMatch {
        let reference = vec![self.reference(side, occurrence)];
        PlacementMatch {
            before: if side == 0 {
                reference.clone()
            } else {
                Vec::new()
            },
            after: if side == 1 { reference } else { Vec::new() },
            part: None,
            statuses,
            local: None,
            movement: None,
            orientation_uncertain: false,
            assigned,
            group_transform: None,
            confirmed_group: false,
        }
    }

    /// The record of one placement pair, with statuses from the definition record that paired
    /// it.
    fn pair_record(
        &self,
        pair: &PlacementPair,
        record: &crate::definitions::DefinitionPair,
        part: Option<usize>,
    ) -> PlacementMatch {
        let mut statuses = BTreeSet::new();
        if pair.moved {
            statuses.insert(PlacementStatus::Moved);
        }
        match record.geometry {
            SparseGeometry::Changed => _ = statuses.insert(PlacementStatus::Modified),
            SparseGeometry::Unknown => _ = statuses.insert(PlacementStatus::Uncertain),
            SparseGeometry::AllMatched => {}
        }
        if record.confidence == Confidence::Uncertain {
            statuses.insert(PlacementStatus::Uncertain);
        }
        if statuses.is_empty() {
            statuses.insert(PlacementStatus::Unchanged);
        }
        PlacementMatch {
            before: vec![self.reference(0, pair.before)],
            after: vec![self.reference(1, pair.after)],
            part,
            statuses: statuses.into_iter().collect(),
            local: Some(pair.fit.into()),
            movement: Some(PlacementMovement {
                transform: pair.world_movement.into(),
                translation: pair.translation,
                angle: pair.angle,
            }),
            orientation_uncertain: pair.rotation_uncertain,
            assigned: pair.reserved,
            group_transform: None,
            confirmed_group: false,
        }
    }
}

fn verdict(geometry: SparseGeometry) -> GeometryVerdict {
    match geometry {
        SparseGeometry::AllMatched => GeometryVerdict::Unchanged,
        SparseGeometry::Changed => GeometryVerdict::Changed,
        SparseGeometry::Unknown => GeometryVerdict::Unknown,
    }
}

fn pair_reason(reason: PairReason) -> &'static str {
    match reason {
        PairReason::MutualBest => "mutual_best",
        PairReason::Widened => "widened",
        PairReason::Spatial => "spatial",
        PairReason::WeakFit => "weak_fit",
        PairReason::Competing => "competing",
        PairReason::InconsistentOwners => "inconsistent_owners",
        PairReason::UnpairedOwners => "unpaired_owners",
        PairReason::FitLimited => "fit_limited",
        PairReason::NoFit => "no_fit",
        PairReason::Underconstrained => "underconstrained",
        PairReason::Interchangeable => "interchangeable",
        PairReason::Budget => "budget",
    }
}

fn unmatched_reason(reason: UnmatchedReason) -> &'static str {
    match reason {
        UnmatchedReason::Declared => "declared",
        UnmatchedReason::NoCandidate => "no_candidate",
        UnmatchedReason::CandidatesRejected => "candidates_rejected",
        UnmatchedReason::LowSupport => "low_support",
        UnmatchedReason::NoDescriptors => "no_descriptors",
        UnmatchedReason::RetrievalLimited => "retrieval_limited",
        UnmatchedReason::FitLimited => "fit_limited",
        UnmatchedReason::FitBudget => "fit_budget",
        UnmatchedReason::GroupMember => "group_member",
        UnmatchedReason::OutOfScope => "out_of_scope",
        UnmatchedReason::CandidateUncertain => "candidate_uncertain",
        UnmatchedReason::AlternativesLimit => "alternatives_limit",
        UnmatchedReason::ShortlistLimit => "shortlist_limit",
    }
}

#[cfg(test)]
mod tests;
