/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;

use super::Alignment;
use super::MatchCount;
use super::MatchOptions;
use super::MatchStatus;
use super::MatchWork;
use super::PartMatcher;
use super::PreparationReport;
use crate::OpError;
use crate::VertexMatch;

/// Sparse edge evidence of one part, for fitting a rigid pose to another part. A fit says where
/// the part sits; it never gives a full entity correspondence.
pub struct PoseMatcher<'a> {
    pub(super) matcher: PartMatcher<'a>,
}

/// The result of [`PoseMatcher::fit`].
#[derive(Clone, Debug, PartialEq)]
pub struct PoseFit {
    /// The pose found, or why there is none.
    pub outcome: PoseOutcome,
    /// Whether one pose scores above the others, as [`PartComparison::status`](super::PartComparison::status).
    pub status: MatchStatus,
    /// The work done, and the limits reached. A reached limit can hide a better pose.
    pub work: MatchWork,
}

/// The pose a [`PoseFit`] found.
#[derive(Clone, Debug, PartialEq)]
pub enum PoseOutcome {
    /// A checked pose that matches at least one edge of each part.
    Fitted(Box<FittedPose>),
    /// The search finished without finding a pose.
    NoFit,
    /// A work limit or a record that could not be checked stopped the search before a checked
    /// pose was found.
    Incomplete,
}

/// A rigid pose of the source part on the target part, with its sparse evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct FittedPose {
    /// Maps the source part into the target part, including a vertex fit of the best pose.
    pub source_to_target: Rigid<Isometry3>,
    /// Other poses that score the same as the first, such as the turns of a symmetric part.
    pub equivalent: Vec<Rigid<Isometry3>>,
    /// Whether the matched edges leave the pose free to turn, as one circle leaves a turn about
    /// its axis.
    pub underconstrained: bool,
    /// Largest discrepancy of the edges that fixed the pose, in millimetres; absent when no
    /// edge pair fixed it.
    pub residual: Option<f64>,
    /// Vertices and edges matched at the pose, by operand: source first.
    pub coverage: [SparseCoverage; 2],
}

impl FittedPose {
    /// Whether every vertex and edge of both parts matched at the pose.
    pub fn covers_both(&self) -> bool {
        self.coverage
            .iter()
            .all(|c| c.vertices.all() && c.edges.all())
    }
}

/// The vertices and edges of one operand that a sparse fit matched. Faces are not classified,
/// so a match here does not show that faces coincide.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SparseCoverage {
    /// Vertices matched to a vertex of the other part.
    pub vertices: MatchCount,
    /// Edges matched along their whole length to an edge of the other part.
    pub edges: MatchCount,
    /// The vertices with no matched vertex, in key order.
    pub unmatched_vertices: Vec<VertexKey>,
}

impl<'a> PoseMatcher<'a> {
    /// Reads the edges of `part`. Without `include_freeform` only lines, circles and ellipses
    /// propose and score a pose, which is faster and ignores freeform curves.
    pub fn new(part: &'a Part, include_freeform: bool) -> Self {
        Self {
            matcher: PartMatcher::for_pose(part, include_freeform),
        }
    }

    /// What was read from the part, and the records that could not be used.
    pub fn preparation(&self) -> &PreparationReport {
        self.matcher.preparation()
    }

    /// Fits a rigid pose placing this part on `target`, best first among the poses its edges
    /// propose.
    ///
    /// # Errors
    ///
    /// As [`PartMatcher::compare`].
    pub fn fit(&self, target: &PoseMatcher<'_>, options: MatchOptions) -> Result<PoseFit, OpError> {
        let found = self.matcher.compare(&target.matcher, options)?;
        let outcome = match found.alignments.split_first() {
            Some((first, rest)) if first.complete => PoseOutcome::Fitted(Box::new(FittedPose {
                source_to_target: first.fitted_transform(),
                equivalent: rest
                    .iter()
                    .filter(|other| first.tied_with(other))
                    .map(Alignment::fitted_transform)
                    .collect(),
                underconstrained: first.underconstrained,
                residual: first.residual,
                coverage: [0, 1].map(|side| {
                    sparse_coverage(first, side, [self, target][side].matcher.prepared.part)
                }),
            })),
            Some(_) => PoseOutcome::Incomplete,
            None if found.work.exhausted() => PoseOutcome::Incomplete,
            None => PoseOutcome::NoFit,
        };
        Ok(PoseFit {
            outcome,
            status: found.status,
            work: found.work,
        })
    }

    /// Matches vertices and whole analytic edges of both parts at one supplied pose, with no
    /// search. Faces are not classified.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] when `options` is invalid or either part has geometry that is not
    /// finite. Other errors when a part's records cannot be read.
    pub fn check_at(
        &self,
        target: &PoseMatcher<'_>,
        source_to_target: Rigid<Isometry3>,
        options: MatchOptions,
    ) -> Result<PoseCheck, OpError> {
        let found = self
            .matcher
            .classify_sparse_at(&target.matcher, source_to_target, options)?;
        Ok(PoseCheck {
            complete: found.complete,
            coverage: [0, 1].map(|side| {
                sparse_coverage(&found, side, [self, target][side].matcher.prepared.part)
            }),
        })
    }
}

/// The result of [`PoseMatcher::check_at`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoseCheck {
    /// Vertices and edges matched at the pose, by operand: source first.
    pub coverage: [SparseCoverage; 2],
    /// Whether every record of both parts could be read and checked.
    pub complete: bool,
}

impl PoseCheck {
    /// Whether every vertex and edge of both parts matched at the pose.
    pub fn covers_both(&self) -> bool {
        self.coverage
            .iter()
            .all(|c| c.vertices.all() && c.edges.all())
    }
}

fn sparse_coverage(alignment: &Alignment, side: usize, part: &Part) -> SparseCoverage {
    let unmatched_vertices = part
        .vertices()
        .filter(|(key, _)| {
            !matches!(
                alignment.mapping.vertex(side, *key),
                Some(VertexMatch::Vertex(_))
            )
        })
        .map(|(key, _)| key)
        .collect();
    SparseCoverage {
        vertices: alignment.coverage[side].vertices,
        edges: alignment.coverage[side].edges,
        unmatched_vertices,
    }
}
