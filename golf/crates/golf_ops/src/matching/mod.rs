/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

mod analytic;
mod candidates;
mod descriptors;
mod frames;
mod index;
mod part_index;
mod pose;
mod prepare;
mod refine;
mod reuse;
mod verify;
mod voting;

#[cfg(test)]
mod tests;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::PartKey;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
pub use part_index::CandidateParts;
pub use part_index::PartCandidateIndex;
pub use pose::FittedPose;
pub use pose::PoseCheck;
pub use pose::PoseFit;
pub use pose::PoseMatcher;
pub use pose::PoseOutcome;
pub use pose::SparseCoverage;
use prepare::Prepared;
pub use reuse::PartReuse;

use crate::FaceMatch;
use crate::Mapping;
use crate::OpError;

/// The default distance slack, in millimetres, above the kernel's baseline tolerance.
const LENGTH_SLACK: f64 = 1e-6;
/// The default angle slack, in radians.
const ANGLE_SLACK: f64 = 1e-6;
/// Extra candidate slack relative to witness acceptance.
pub(crate) const CANDIDATE_SHARE: f64 = 4.;
/// The smallest default frame baseline or altitude, in millimetres.
const FRAME_LENGTH: f64 = 1e-8;
/// The smallest sine between a frame's defining directions.
const FRAME_SINE: f64 = 1e-6;
/// The maximum candidate edge pairs inspected by default.
const PAIR_LIMIT: usize = 100_000;
/// The maximum transform proposals retained by default.
const PROPOSAL_LIMIT: usize = 50_000;
/// The maximum proposal-to-cluster comparisons by default.
const VOTE_LIMIT: usize = 1_000_000;
/// The maximum full part classifications by default, including identity.
const VERIFICATION_LIMIT: usize = 16;
/// The maximum diagnostic examples per reason, per operand.
const ISSUE_LIMIT: usize = 8;
/// The maximum witness pairs inspected for an unfitted identity check.
const IDENTITY_LIMIT: usize = 256;

/// The slacks and work limits of [`PartMatcher::compare`]. A slack is how far apart two records
/// may be and still match, added to their own tolerances. [`Default`] gives slacks of a few
/// millionths of a millimetre or radian.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchOptions {
    /// How far apart matched points may be, in millimetres, beyond the records' own tolerances.
    /// Finite and not negative.
    pub position_slack: f64,
    /// How much the chords of two edges may differ to propose an alignment, in millimetres; other
    /// sampled distances allow twice this slack. Finite and at least
    /// [`position_slack`](Self::position_slack).
    pub chord_slack: f64,
    /// How much the radii of two circles or ellipses may differ to propose an alignment, in
    /// millimetres. Finite and not negative.
    pub radius_slack: f64,
    /// How much the angles to neighbouring edges may differ to propose an alignment, in radians.
    /// From zero to pi/2.
    pub angle_slack: f64,
    /// Shortest usable frame baseline in millimetres.
    pub minimum_baseline: f64,
    /// Shortest usable frame altitude in millimetres.
    pub minimum_altitude: f64,
    /// Smallest sine between frame directions, strictly between zero and one.
    pub minimum_sine: f64,
    /// Cluster displacement slack at a shared source anchor, in millimetres.
    pub vote_distance: f64,
    /// Cluster rotation slack in radians.
    pub vote_angle: f64,
    /// Maximum candidate edge pairs inspected.
    pub max_pairs: usize,
    /// Maximum rigid alignments proposed from edge pairs.
    pub max_proposals: usize,
    /// Maximum additional neighbour-pair or circle-constraint checks.
    pub max_frame_checks: usize,
    /// Maximum unfitted identity witness pairs, independent of fitted transforms.
    pub max_identity_checks: usize,
    /// Maximum optional indexed counterpart checks; exhaustion falls back to full classification.
    pub max_screen_checks: usize,
    /// Maximum comparisons of a proposed alignment with a group of alignments near it.
    pub max_vote_checks: usize,
    /// Maximum fitted witness and projection checks.
    pub max_witness_checks: usize,
    /// Maximum alignments classified in full, including the identity.
    pub max_verifications: usize,
}

impl Default for MatchOptions {
    fn default() -> Self {
        Self {
            position_slack: LENGTH_SLACK,
            chord_slack: CANDIDATE_SHARE * LENGTH_SLACK,
            radius_slack: CANDIDATE_SHARE * LENGTH_SLACK,
            angle_slack: ANGLE_SLACK,
            minimum_baseline: FRAME_LENGTH,
            minimum_altitude: FRAME_LENGTH,
            minimum_sine: FRAME_SINE,
            vote_distance: CANDIDATE_SHARE * LENGTH_SLACK,
            vote_angle: ANGLE_SLACK,
            max_pairs: PAIR_LIMIT,
            max_proposals: PROPOSAL_LIMIT,
            max_frame_checks: PAIR_LIMIT,
            max_identity_checks: IDENTITY_LIMIT,
            max_screen_checks: PAIR_LIMIT,
            max_vote_checks: VOTE_LIMIT,
            max_witness_checks: PAIR_LIMIT,
            max_verifications: VERIFICATION_LIMIT,
        }
    }
}

impl MatchOptions {
    fn validate(self) -> Result<(), OpError> {
        let lengths = [self.position_slack, self.chord_slack, self.radius_slack];
        if !lengths.iter().all(|x| x.is_finite() && *x >= 0.)
            || self.chord_slack < self.position_slack
        {
            return Err(OpError::Invalid(
                "matching needs finite nonnegative slacks, with chord slack >= position slack",
            ));
        }
        if ![
            self.minimum_baseline,
            self.minimum_altitude,
            self.vote_distance,
        ]
        .iter()
        .all(|x| x.is_finite() && *x > 0.)
            || !(self.minimum_sine.is_finite() && self.minimum_sine > 0. && self.minimum_sine < 1.)
        {
            return Err(OpError::Invalid(
                "frame lengths and vote distance must be positive; conditioning must be in (0, 1)",
            ));
        }
        if ![self.angle_slack, self.vote_angle]
            .iter()
            .all(|x| x.is_finite() && *x >= 0. && *x <= core::f64::consts::FRAC_PI_2)
        {
            return Err(OpError::Invalid(
                "matching angles must be finite and between zero and pi/2 radians",
            ));
        }
        Ok(())
    }
}

/// Why an edge or face could not be used, or not fully checked, in a comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchIssueKind {
    /// The edge's curve is not a line, circle, ellipse or NURBS curve on its own, so it
    /// proposes no alignment.
    UnsupportedCurve,
    /// The edge has a point or tangent that is not finite. [`PartMatcher::compare`] then
    /// fails with [`OpError::Invalid`].
    InvalidGeometry,
    /// An end vertex of the edge is further from the end of its curve than the edge's
    /// tolerance allows.
    EndpointGap,
    /// A failed endpoint tangent query.
    NoTangent,
    /// An eligible edge pair with no usable proposal.
    NoFrame,
    /// The floating-point error of the edge's sample points is larger than the slack, so the
    /// edge cannot be matched at that slack.
    NumericalResolution,
    /// A point of an edge could not be projected onto the edge it was matched with.
    Projection,
    /// The domain of the face could not be read.
    FaceDomain,
    /// The faces could not be matched once the edges were.
    FaceClassification,
}

/// An edge or face that could not be used or fully checked in a comparison, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchIssue {
    /// Why the record could not be used.
    pub kind: MatchIssueKind,
    /// The edge, when the issue is with one edge.
    pub edge: Option<EdgeKey>,
    /// The face, when the issue is with one face.
    pub face: Option<FaceKey>,
    /// The text of the error that caused the issue, when there is one.
    pub detail: Option<String>,
}

/// What [`PartMatcher::new`] read from one part, and the records it could not use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreparationReport {
    /// The number of vertices of the part.
    pub vertices: usize,
    /// The number of edges of the part.
    pub edges: usize,
    /// The number of faces of the part.
    pub faces: usize,
    /// The number of edges whose curve can propose an alignment.
    pub prepared: usize,
    /// The issues found, at most eight of each [`MatchIssueKind`].
    pub issues: Vec<MatchIssue>,
    /// Counts records, failed endpoint tangent queries, or failed eligible edge pairs, by reason.
    pub issue_counts: Vec<(MatchIssueKind, usize)>,
}

impl PreparationReport {
    fn issue(&mut self, issue: MatchIssue) {
        let count = match self.issue_counts.iter_mut().find(|(k, _)| *k == issue.kind) {
            Some((_, n)) => {
                *n = n.saturating_add(1);
                *n
            }
            None => {
                self.issue_counts.push((issue.kind, 1));
                1
            }
        };
        if count <= ISSUE_LIMIT {
            self.issues.push(issue);
        }
    }
}

/// The work a comparison did, counted against the limits of [`MatchOptions`], and which limits
/// it reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MatchWork {
    /// Candidate edge pairs inspected, up to [`MatchOptions::max_pairs`].
    pub pairs: usize,
    /// Alignments proposed, up to [`MatchOptions::max_proposals`].
    pub proposals: usize,
    /// Comparisons of proposals with groups, up to [`MatchOptions::max_vote_checks`].
    pub vote_checks: usize,
    /// Sample points checked at an alignment, up to [`MatchOptions::max_witness_checks`].
    pub witness_checks: usize,
    /// Edge pairs checked at the identity, up to [`MatchOptions::max_identity_checks`].
    pub identity_checks: usize,
    /// Indexed counterpart checks, up to [`MatchOptions::max_screen_checks`].
    pub screen_checks: usize,
    /// Neighbour-pair or circle-constraint checks, up to [`MatchOptions::max_frame_checks`].
    pub frame_checks: usize,
    /// Alignments classified in full, up to [`MatchOptions::max_verifications`].
    pub verified: usize,
    /// Whether [`pairs`](Self::pairs) reached its limit.
    pub pairs_limited: bool,
    /// Whether [`proposals`](Self::proposals) reached its limit.
    pub proposals_limited: bool,
    /// Whether [`vote_checks`](Self::vote_checks) reached its limit.
    pub votes_limited: bool,
    /// Whether [`witness_checks`](Self::witness_checks) reached its limit.
    pub witnesses_limited: bool,
    /// Whether [`identity_checks`](Self::identity_checks) reached its limit.
    pub identity_limited: bool,
    /// Optional rejection work ended; classification continues.
    /// This alone does not make search incomplete.
    pub screen_limited: bool,
    /// Whether [`frame_checks`](Self::frame_checks) reached its limit.
    pub frames_limited: bool,
    /// Whether [`verified`](Self::verified) reached its limit.
    pub verification_limited: bool,
}

impl MatchWork {
    fn frame_check(&mut self, options: MatchOptions) -> bool {
        if self.frame_checks == options.max_frame_checks {
            self.frames_limited = true;
            false
        } else {
            self.frame_checks += 1;
            true
        }
    }

    /// Whether a limit other than [`screen_limited`](Self::screen_limited) was reached, so the
    /// search may have missed an alignment.
    pub fn exhausted(&self) -> bool {
        self.pairs_limited
            || self.proposals_limited
            || self.votes_limited
            || self.identity_limited
            || self.frames_limited
            || self.witnesses_limited
            || self.verification_limited
    }
}

/// What a comparison found about the alignments of two parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchStatus {
    /// No alignment was found.
    InsufficientEvidence,
    /// The best alignment is fixed by its edges and scores higher than every other.
    Supported,
    /// The best alignment is not fixed by its edges, or another scores the same.
    Ambiguous,
}

/// How many of one kind of record of a part an alignment matches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MatchCount {
    /// The number of records matched.
    pub matched: usize,
    /// The number of records of the part, matched or not.
    pub total: usize,
}

impl MatchCount {
    /// Whether every record is matched.
    pub fn all(self) -> bool {
        self.matched == self.total
    }
}

/// How much of one part an alignment matches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    /// Vertices matched to a vertex on the other part, including coincident records.
    pub vertices: MatchCount,
    /// The edges matched along their whole length. Edges matched only in part are counted in
    /// [`partial_edges`](Self::partial_edges), not here.
    pub edges: MatchCount,
    /// The number of edges matched only in part, along some of their length.
    pub partial_edges: usize,
    /// The faces matched.
    pub faces: MatchCount,
}

/// A verified alignment, with entity keys in the original source and target parts.
#[derive(Clone, Debug)]
pub struct Alignment {
    /// Whether both operands group mapped topology into the same bodies and voids.
    pub same_bodies: Option<bool>,
    /// The source-to-target transform at which the evidence below was classified.
    /// For placement use [`Self::fitted_transform`].
    pub source_to_target: Rigid<Isometry3>,
    refined: Option<Rigid<Isometry3>>,
    /// The vertices and edges of each part matched with those of the other at this alignment.
    pub mapping: Mapping,
    /// The faces matched at this alignment.
    pub faces: Vec<FaceMatch>,
    /// Matched and total counts, separately for each operand.
    pub coverage: [Coverage; 2],
    /// The edge pairs that proposed this alignment.
    pub support: Vec<MatchSupport>,
    /// Largest defining sample discrepancy, absent when there are no frame supporters.
    pub residual: Option<f64>,
    /// Whether the supporting edges leave the alignment free to move, as a circle leaves a
    /// turn about its axis.
    pub underconstrained: bool,
    /// Whether the alignment was checked in full: no record was skipped and no check failed.
    pub complete: bool,
    /// Verification failures by operand; projection entries count failed sample queries.
    pub issues: [Vec<MatchIssue>; 2],
}

impl Alignment {
    /// Maps the source into the target, including any vertex fit of the winning
    /// automatic alignment. Explicit placements and alternative poses are unchanged.
    pub fn fitted_transform(&self) -> Rigid<Isometry3> {
        self.refined.unwrap_or(self.source_to_target)
    }

    /// Whether the alignment is [`complete`](Self::complete) and matches at least one edge or
    /// face of each part.
    pub fn has_verified_overlap(&self) -> bool {
        self.complete
            && self.coverage.iter().all(|coverage| {
                coverage.edges.matched > 0
                    || coverage.faces.matched > 0
                    || coverage.partial_edges > 0
            })
    }

    fn full_coverage(&self) -> bool {
        self.complete
            && self
                .coverage
                .iter()
                .all(|c| c.vertices.all() && c.edges.all() && c.faces.all())
    }
}

/// How an edge pair proposed an alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProposalMethod {
    /// From three points along each edge.
    Curve,
    /// From the directions of the edges that meet each line at its end.
    Neighbors,
    /// From the directions of the edges that meet each curve at its end.
    SampledNeighbors,
    /// From the centre and axis of two circles; this leaves a turn about the axis free.
    Circle,
    /// From the centre, axes and normal of two ellipses.
    Ellipse,
    /// From the edges and one more edge at an end of each.
    NeighborPair,
    /// From two circles and another pair of edges that fixes the turn about their axis.
    CircleConstraints,
}

/// An edge pair that supports an alignment, and how it proposed it.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchSupport {
    /// The source edge and the target edge.
    pub edges: [EdgeKey; 2],
    /// The edges that meet each of the two edges at its ends, by operand.
    pub neighbors: [Vec<EdgeKey>; 2],
    /// Topological and usable neighbor incidences, by operand.
    pub neighbor_counts: [[usize; 2]; 2],
    /// How the pair proposed the alignment.
    pub method: ProposalMethod,
    /// Whether this pair alone leaves the alignment free to move.
    pub underconstrained: bool,
    /// Whether the target edge runs the opposite way to the source edge at the alignment.
    pub reversed: bool,
    /// Selected source and target endpoint indices, absent for curve-only proposals.
    pub endpoints: Option<[usize; 2]>,
    /// Selected companion edges for an individual neighbour or circle constraint.
    pub companions: Option<[EdgeKey; 2]>,
    /// Sine between the frame directions.
    pub conditioning: f64,
    /// Largest defining-point discrepancy of the fitted proposal, in millimetres.
    pub fit_residual: f64,
    /// Largest primary-edge sample discrepancy at the retained transform, in millimetres.
    pub residual: f64,
}

/// The result of [`PartMatcher::compare`]: the rigid alignments that place the source part on
/// the target part, best first.
#[derive(Clone, Debug)]
pub struct PartComparison {
    /// The source part and the target part.
    pub parts: [PartKey; 2],
    /// Whether one alignment is supported over the others.
    pub status: MatchStatus,
    /// Best first; equal geometric evidence retains alternatives rather than establishing identity.
    pub alignments: Vec<Alignment>,
    /// What was read from each part, and the issues found.
    pub preparation: [PreparationReport; 2],
    /// The work done, and the limits reached.
    pub work: MatchWork,
}

impl PartComparison {
    /// Whether another alignment is as complete as the first and scores the same.
    pub fn tied(&self) -> bool {
        self.alignments
            .split_first()
            .is_some_and(|(first, rest)| rest.iter().any(|other| first.tied_with(other)))
    }
}

/// Prepared edge evidence borrowing the precise immutable part that supplied it.
pub struct PartMatcher<'a> {
    prepared: Prepared<'a>,
}

impl<'a> PartMatcher<'a> {
    /// Reads the edges of `part`; records it cannot use are in its
    /// [`preparation`](Self::preparation) report.
    pub fn new(part: &'a Part) -> Self {
        Self {
            prepared: Prepared::new(part),
        }
    }

    /// Only for fitting a pose. Its sparse evidence must never be returned as a
    /// detailed part comparison.
    pub(crate) fn for_pose(part: &'a Part, include_freeform: bool) -> Self {
        Self {
            prepared: Prepared::prepare(part, !include_freeform),
        }
    }

    /// What was read from the part, and the records that could not be used.
    pub fn preparation(&self) -> &PreparationReport {
        &self.prepared.report
    }

    fn validate_geometry(&self, target: &PartMatcher<'_>) -> Result<(), OpError> {
        let invalid = [&self.prepared, &target.prepared].iter().any(|p| {
            p.report
                .issue_counts
                .iter()
                .any(|(kind, _)| *kind == MatchIssueKind::InvalidGeometry)
                || p.part.vertices().any(|(_, v)| !v.point_local().is_finite())
        });
        if invalid {
            return Err(OpError::Invalid(
                "matching needs finite geometry with rigid placements",
            ));
        }
        Ok(())
    }

    /// Classifies one supplied rigid alignment. It does not establish that the alignment is unique.
    ///
    /// `slack` is how far apart, in millimetres, records may be beyond their own tolerances and
    /// still match, as [`MatchOptions::position_slack`] is.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] when `source_to_target` is not a rigid transform, `slack` is negative
    /// or not finite, or either part has geometry that is not finite. Other errors when a part's
    /// records cannot be read.
    pub fn classify_at(
        &self,
        target: &PartMatcher<'_>,
        source_to_target: impl TryInto<Rigid<Isometry3>>,
        slack: f64,
    ) -> Result<Alignment, OpError> {
        let source_to_target = source_to_target
            .try_into()
            .map_err(|_| OpError::Invalid("classifying an alignment needs a rigid transform"))?;
        if !slack.is_finite() || slack < 0. {
            return Err(OpError::Invalid(
                "classifying an alignment needs a finite nonnegative slack",
            ));
        }
        self.validate_geometry(target)?;
        let moved = golf_core::part::PlacedPart::in_frame(self.prepared.part, source_to_target)?;
        let target_frame = golf_core::part::PlacedPart::in_frame(
            target.prepared.part,
            golf_spaces::Rigid::IDENTITY,
        )?;
        let parts = [moved.view(), target_frame.view()];
        let mut complete = [&self.prepared, &target.prepared].iter().all(|p| {
            p.report
                .issue_counts
                .iter()
                .all(|(kind, _)| matches!(kind, MatchIssueKind::NoFrame))
        });
        let mut issues: [Vec<MatchIssue>; 2] = Default::default();
        for (side, prepared) in [&self.prepared, &target.prepared].iter().enumerate() {
            for edge in &prepared.edges {
                if prepare::rounding(&edge.points) > slack + edge.uncertainty {
                    complete = false;
                    if issues[side].len() < ISSUE_LIMIT {
                        issues[side].push(MatchIssue {
                            kind: MatchIssueKind::NumericalResolution,
                            edge: Some(edge.key),
                            face: None,
                            detail: None,
                        });
                    }
                }
            }
        }
        for (side, part) in parts.iter().enumerate() {
            for (key, _) in part.faces() {
                if let Err(error) = part
                    .face(key)
                    .map_err(golf_core::geometry::DomainError::from)
                    .and_then(|query| query.domain())
                {
                    complete = false;
                    if issues[side].len() < ISSUE_LIMIT {
                        issues[side].push(MatchIssue {
                            kind: MatchIssueKind::FaceDomain,
                            face: Some(key),
                            edge: None,
                            detail: Some(error.to_string()),
                        });
                    }
                }
            }
        }
        Ok(verify::classify(
            parts,
            source_to_target,
            slack,
            complete,
            issues,
            true,
        ))
    }

    /// Sparse evidence at one supplied pose: vertex pairs and whole analytic edges, without
    /// classifying faces or projecting onto freeform curves.
    pub(crate) fn classify_sparse_at(
        &self,
        target: &PartMatcher<'_>,
        source_to_target: Rigid<Isometry3>,
        options: MatchOptions,
    ) -> Result<Alignment, OpError> {
        options.validate()?;
        self.validate_geometry(target)?;
        let moved = golf_core::part::PlacedPart::in_frame(self.prepared.part, source_to_target)?;
        let target_frame =
            golf_core::part::PlacedPart::in_frame(target.prepared.part, Rigid::IDENTITY)?;
        let complete = [&self.prepared, &target.prepared].iter().all(|p| {
            p.report
                .issue_counts
                .iter()
                .all(|(kind, _)| matches!(kind, MatchIssueKind::NoFrame))
        });
        analytic::classify(
            [&self.prepared, &target.prepared],
            [moved.view(), target_frame.view()],
            source_to_target,
            options,
            complete,
        )
    }

    /// Classifies parts at rigid alignments proposed from their supported edge geometry.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] when either part has geometry that is not finite, or `options` breaks
    /// one of these conditions:
    /// - each length and angle slack is finite and not negative, and
    ///   [`chord_slack`](MatchOptions::chord_slack) is at least
    ///   [`position_slack`](MatchOptions::position_slack);
    /// - [`minimum_baseline`](MatchOptions::minimum_baseline),
    ///   [`minimum_altitude`](MatchOptions::minimum_altitude) and
    ///   [`vote_distance`](MatchOptions::vote_distance) are finite and positive;
    /// - [`minimum_sine`](MatchOptions::minimum_sine) is between zero and one, not equal to either;
    /// - [`angle_slack`](MatchOptions::angle_slack) and [`vote_angle`](MatchOptions::vote_angle)
    ///   are no more than pi/2 radians.
    ///
    /// Other errors when a part's records cannot be read.
    pub fn compare(
        &self,
        target: &PartMatcher<'_>,
        options: MatchOptions,
    ) -> Result<PartComparison, OpError> {
        let mut result = self.search(target, options)?;
        if let Some(best) = result.alignments.first_mut() {
            let fit = refine::refine(
                target.prepared.part,
                self.prepared.part,
                best,
                options.position_slack,
            )?;
            best.refined = (fit != best.source_to_target).then_some(fit);
        }
        Ok(result)
    }

    fn search(
        &self,
        target: &PartMatcher<'_>,
        options: MatchOptions,
    ) -> Result<PartComparison, OpError> {
        options.validate()?;
        let prepared = [&self.prepared, &target.prepared];
        self.validate_geometry(target)?;
        let mut result = PartComparison {
            parts: prepared.map(|p| p.part.key()),
            status: MatchStatus::InsufficientEvidence,
            alignments: Vec::new(),
            preparation: prepared.map(|p| p.report.clone()),
            work: MatchWork::default(),
        };
        for (side, part) in prepared.iter().enumerate() {
            for edge in &part.edges {
                if prepare::rounding(&edge.points) > options.position_slack + edge.uncertainty {
                    result.preparation[side].issue(MatchIssue {
                        kind: MatchIssueKind::NumericalResolution,
                        edge: Some(edge.key),
                        face: None,
                        detail: None,
                    });
                }
            }
        }
        for (side, part) in prepared.iter().enumerate() {
            if part.analytic {
                continue;
            }
            for (face, _) in part.part.faces() {
                if let Err(error) = part
                    .part
                    .face(face)
                    .map_err(golf_core::geometry::DomainError::from)
                    .and_then(|query| query.domain())
                {
                    result.preparation[side].issue(MatchIssue {
                        kind: MatchIssueKind::FaceDomain,
                        face: Some(face),
                        edge: None,
                        detail: Some(error.to_string()),
                    });
                }
            }
        }
        let (mut proposals, pairs) = candidates::propose(prepared, options, &mut result);
        let circles = self
            .prepared
            .edges
            .iter()
            .any(|e| e.family == Some(prepare::Family::Circle) && e.full(options));
        // A full match from a geometric frame supplies the same frame at every full symmetry.
        // Circle parameter axes alone do not have that property.
        if circles && proposals.iter().any(|p| !p.underconstrained) {
            let mut clusters =
                voting::cluster(proposals.clone(), prepared, options, &mut result.work);
            if let Some(index) = clusters
                .iter()
                .position(|c| c.proposals.iter().any(|p| !p.underconstrained))
            {
                let first = clusters.remove(index);
                verify::alignments(prepared, vec![first], options, &mut result)?;
                if result.alignments.iter().any(|a| a.full_coverage()) {
                    verify::alignments(prepared, clusters, options, &mut result)?;
                    return Ok(result);
                }
                if result.work.verified == options.max_verifications {
                    result.work.verification_limited = true;
                    return Ok(result);
                }
            }
        }
        if circles {
            proposals.extend(candidates::circle_proposals(
                prepared,
                &pairs,
                options,
                &mut result,
            ));
        }
        let clusters = voting::cluster(proposals, prepared, options, &mut result.work);
        verify::alignments(prepared, clusters, options, &mut result)?;
        Ok(result)
    }
}

#[cfg(test)]
fn placed(
    source: &golf_core::part::Part,
    at: &golf_spaces::Isometry3,
) -> std::sync::Arc<golf_core::part::Part> {
    let mut part = source.fork().expect("fork fixture").0;
    part.edit(|op| op.move_by(at)).expect("rigid placement");
    std::sync::Arc::new(part)
}
