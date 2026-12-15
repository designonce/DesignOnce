/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which faces, edges and vertices of two parts share area, length or position.

mod faces;
mod pairs;
mod records;
#[cfg(test)]
mod tests;

use golf_core::geometry::meet::Ranged;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::PlacedPart;
use golf_core::part::VertexKey;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use golf_spaces::Tolerance;
use golf_spaces::rounding;

use crate::Alignment;
use crate::EdgeAlong;
use crate::MatchOptions;
use crate::MatchStatus;
use crate::MatchWork;
use crate::OpError;
use crate::PartMatcher;
use crate::VertexMatch;
use crate::boolean::Coincidence;
use crate::matching::CANDIDATE_SHARE;

/// Where the second part of [`compare_entities`] sits relative to the first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComparePose {
    /// Fit the second part onto the first using vertices and analytic curves and surfaces.
    Fit,
    /// Also use freeform curves and full geometric classification to fit the pose.
    FitFreeform,
    /// This transform maps points of the second part into the first part's frame.
    Given(Rigid<Isometry3>),
}

/// How [`compare_entities`] places and compares two parts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompareOptions {
    /// Where the second part sits relative to the first.
    pub pose: ComparePose,
    /// How far apart, in millimetres, two records may be and still coincide, beyond their own
    /// tolerances. [`Tolerance::Default`] is 1e-6 mm, or the rounding of the largest coordinate of
    /// both parts in the first part's frame where that is larger.
    pub tolerance: Tolerance,
}

/// Why [`compare_entities`] failed.
#[derive(Clone, Debug, thiserror::Error)]
pub enum CompareError {
    /// Fitting found no usable alignment of the second part onto the first.
    #[error("{0}")]
    Alignment(AlignmentFailure),
    /// A part's geometry is not finite, or a record cannot be read or compared.
    #[error(transparent)]
    Op(#[from] OpError),
}

/// Why fitting found no usable alignment.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct AlignmentFailure {
    /// What was missing, and how to give a known transform instead.
    pub reason: String,
    /// The fitting work done; [`MatchWork::exhausted`] says whether a limit ended the search.
    pub work: MatchWork,
}

/// The faces, edges and vertices two parts share at one placement, from [`compare_entities`].
///
/// Each pair and side array holds the first part's record first, then the second's. Keys are
/// records of the parts compared, read in their own frames.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityComparison {
    /// Maps points of the second part into the first part's frame.
    pub after_to_before: Rigid<Isometry3>,
    /// Whether the placement was given or fitted, and how well it was fixed.
    pub pose: PoseEvidence,
    /// The comparison distance in millimetres.
    pub tolerance: f64,
    /// Faces on one surface, facing the same way, that share positive area; sorted and distinct.
    pub faces: Vec<FacePair>,
    /// Edges on one curve that share positive length, in either direction; sorted and distinct.
    pub edges: Vec<EdgePair>,
    /// Vertices at one position; sorted and distinct.
    pub vertices: Vec<[VertexKey; 2]>,
    /// Pairs that may share area, length or position, where that could not be decided.
    pub uncertain: Vec<UncertainPair>,
    /// Records whose geometry could not be read. Each record of the other part it may correspond
    /// with is also in [`uncertain`](Self::uncertain); a record with none is not listed.
    pub unsearched: Vec<UnsearchedEntity>,
    /// Diagnostics about the comparison as a whole.
    pub issues: Vec<ComparisonIssue>,
}

/// How the placement of [`EntityComparison`] was chosen.
#[derive(Clone, Debug, PartialEq)]
pub enum PoseEvidence {
    /// The caller gave it.
    Given,
    /// Fitting chose the best ranked alignment.
    Fitted {
        /// [`MatchStatus::Ambiguous`] where another alignment scores the same or the alignment is
        /// free to move; otherwise [`MatchStatus::Supported`].
        status: MatchStatus,
        /// Whether the supporting edges leave the alignment free to move.
        underconstrained: bool,
        /// Whether another alignment scores the same.
        tied: bool,
        /// The largest distance, in millimetres, between matched points at the chosen alignment.
        residual: Option<f64>,
        /// The fitting work done.
        work: MatchWork,
    },
}

/// Two faces that share positive area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FacePair {
    /// The first part's face, then the second's.
    pub keys: [FaceKey; 2],
}

/// Two edges that share positive length.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgePair {
    /// The first part's edge, then the second's.
    pub keys: [EdgeKey; 2],
    /// Where the edges run along each other.
    pub spans: Vec<EdgeSpan>,
}

/// A stretch along which two edges run together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeSpan {
    /// The stretch as increasing parameters on each edge's own curve, first part first.
    pub params: [(f64, f64); 2],
    /// Whether the edges run the same way there, where known.
    pub same_direction: Option<bool>,
}

/// A record of one part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityKey {
    /// A face.
    Face(FaceKey),
    /// An edge.
    Edge(EdgeKey),
    /// A vertex.
    Vertex(VertexKey),
}

/// Records of the same kind, the first part's then the second's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityPairKeys {
    /// Two faces.
    Face([FaceKey; 2]),
    /// Two edges.
    Edge([EdgeKey; 2]),
    /// Two vertices.
    Vertex([VertexKey; 2]),
}

/// A pair whose correspondence could not be decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UncertainPair {
    /// The two records.
    pub keys: EntityPairKeys,
    /// Why it could not be decided.
    pub reason: UncertainReason,
}

/// A record whose counterparts could not be searched for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnsearchedEntity {
    /// 0 for the first part, 1 for the second.
    pub side: usize,
    /// The record.
    pub key: EntityKey,
    /// Why it could not be searched.
    pub reason: UncertainReason,
}

/// Why a correspondence could not be decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UncertainReason {
    /// The shared area or length is too small to tell from rounding and the tolerance.
    Sliver,
    /// The supporting surfaces or curves could not be shown to be one or distinct.
    UnprovenSupport,
    /// A record's geometry, bounds or trim could not be read or tested.
    Unreadable,
    /// The error of the fitted alignment could change the result.
    PoseResidual,
}

impl UncertainReason {
    /// The reason in snake case.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sliver => "sliver",
            Self::UnprovenSupport => "unproven_support",
            Self::Unreadable => "unreadable",
            Self::PoseResidual => "pose_residual",
        }
    }
}

/// A diagnostic about a comparison as a whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComparisonIssue {
    /// What kind of diagnostic it is.
    pub code: ComparisonIssueCode,
    /// The diagnostic as a sentence.
    pub message: String,
}

/// What kind of diagnostic a [`ComparisonIssue`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ComparisonIssueCode {
    /// Several alignments score the same, or the best is free to move; the first ranked was used.
    AmbiguousAlignment,
    /// The fitted alignment leaves matched points further apart than the tolerance.
    AlignmentResidual,
    /// Fitting reached a work limit, so a better alignment may exist.
    SearchLimit,
}

impl ComparisonIssueCode {
    /// The code in snake case.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AmbiguousAlignment => "ambiguous_alignment",
            Self::AlignmentResidual => "alignment_residual",
            Self::SearchLimit => "search_limit",
        }
    }
}

/// Every face, edge and vertex of `before` that shares area, length or position with one of
/// `after`, with `after` placed as `options` says.
///
/// Faces correspond where they lie on one surface, face the same way and share positive area;
/// edges where they lie on one curve and share positive length, in either direction; vertices
/// where they are within the tolerance of each other. Contact along a boundary alone is no match.
///
/// # Errors
///
/// - [`CompareError::Alignment`] where automatic fitting finds no usable alignment, including
///   where either part is empty.
/// - [`CompareError::Op`] with [`OpError::Invalid`] where either part's geometry is not finite,
///   and other errors where a record cannot be read.
pub fn compare_entities(
    before: &Part,
    after: &Part,
    options: CompareOptions,
) -> Result<EntityComparison, CompareError> {
    let own_size = size(before, Rigid::IDENTITY)?.max(size(after, Rigid::IDENTITY)?);
    let (after_to_before, pose) = match options.pose {
        ComparePose::Given(transform) => (transform, PoseEvidence::Given),
        ComparePose::Fit | ComparePose::FitFreeform => {
            let tolerance = options.tolerance.resolve(DEFAULT_TOLERANCE, own_size);
            fit(
                before,
                after,
                tolerance,
                options.pose == ComparePose::FitFreeform,
            )?
        }
    };
    let size = own_size.max(size(after, after_to_before)?);
    let tolerance = options.tolerance.resolve(DEFAULT_TOLERANCE, size);
    let placed = [
        PlacedPart::in_frame(before, Rigid::IDENTITY).map_err(OpError::from)?,
        PlacedPart::in_frame(after, after_to_before).map_err(OpError::from)?,
    ];
    let views = [placed[0].view(), placed[1].view()];
    let residual = match &pose {
        PoseEvidence::Fitted {
            residual: Some(r), ..
        } => *r,
        _ => 0.,
    };
    let mut comparison = EntityComparison {
        after_to_before,
        pose,
        tolerance,
        faces: Vec::new(),
        edges: Vec::new(),
        vertices: Vec::new(),
        uncertain: Vec::new(),
        unsearched: Vec::new(),
        issues: Vec::new(),
    };
    let coincidence = Coincidence::new(views, tolerance)?;
    // Where the fitted alignment's error could move records into or out of coincidence, records
    // that coincide only within the comparison distance grown by that error are uncertain.
    let loose = (residual > rounding::of(size))
        .then(|| Coincidence::new(views, tolerance + residual))
        .transpose()?;
    pairs::faces(
        views,
        &coincidence,
        loose.as_ref(),
        tolerance,
        residual,
        &mut comparison,
    )?;
    pairs::edges(
        views,
        &coincidence,
        loose.as_ref(),
        tolerance,
        residual,
        &mut comparison,
    );
    pairs::vertices(views, &coincidence, tolerance, residual, &mut comparison);
    comparison.faces.sort();
    comparison.faces.dedup();
    comparison.edges.sort_by_key(|pair| pair.keys);
    comparison.vertices.sort();
    comparison.vertices.dedup();
    comparison.uncertain.sort_by_key(|u| u.keys);
    comparison.uncertain.dedup_by_key(|u| u.keys);
    comparison.unsearched.sort_by_key(|u| (u.side, u.key));
    pose_issues(&mut comparison);
    Ok(comparison)
}

/// The share of a pair's comparison distance below which a boundary or a stretch that reaches into
/// the other record only touches it. A design value: deeper overlaps, up to the comparison
/// distance, are slivers.
const CONTACT_SHARE: f64 = 0.1;

/// The default comparison distance in millimetres, before rounding of the parts' coordinates.
const DEFAULT_TOLERANCE: f64 = 1e-6;

/// The largest coordinate of `part`'s faces and vertices placed by `placement`.
fn size(part: &Part, placement: Rigid<Isometry3>) -> Result<f64, OpError> {
    let corners = part
        .bounds()
        .map_err(OpError::from)?
        .map(|b| {
            (0..8).map(move |i| {
                let pick = |axis: usize, lo: f64, hi: f64| if i >> axis & 1 == 0 { lo } else { hi };
                golf_spaces::Point3::new(
                    pick(0, b.min.x, b.max.x),
                    pick(1, b.min.y, b.max.y),
                    pick(2, b.min.z, b.max.z),
                )
            })
        })
        .into_iter()
        .flatten();
    let vertices = part.vertices().map(|(_, v)| v.point_local());
    Ok(rounding::size_of(
        corners.chain(vertices).map(|p| placement * p),
    ))
}

/// The best ranked rigid alignment of `after` onto `before`, and how well it is fixed.
fn fit(
    before: &Part,
    after: &Part,
    tolerance: f64,
    include_freeform: bool,
) -> Result<(Rigid<Isometry3>, PoseEvidence), CompareError> {
    let options = MatchOptions {
        position_slack: tolerance,
        chord_slack: CANDIDATE_SHARE * tolerance,
        radius_slack: CANDIDATE_SHARE * tolerance,
        vote_distance: CANDIDATE_SHARE * tolerance,
        ..MatchOptions::default()
    };
    let source = PartMatcher::for_pose(after, include_freeform);
    let target = PartMatcher::for_pose(before, include_freeform);
    let mut found = source.compare(&target, options)?;
    let tied = found.tied();
    let Some(first) = found.alignments.first_mut() else {
        let limit = match found.work.exhausted() {
            true => " before a search limit was reached",
            false => "",
        };
        let hint = if include_freeform
            || before.edges().next().is_none()
            || after.edges().next().is_none()
        {
            ""
        } else {
            "try FitFreeform (include_freeform), or "
        };
        return Err(CompareError::Alignment(AlignmentFailure {
            reason: format!(
                "automatic alignment found no rigid transform placing the second part on the \
                 first{limit}; {hint}give the transform from the second part to the first, or the \
                 identity where both parts are already in one frame"
            ),
            work: found.work,
        }));
    };
    if !first.complete {
        return Err(CompareError::Alignment(AlignmentFailure {
            reason: "automatic alignment found a rigid transform placing the second part on the \
                     first, but could not check it in full; give the transform from the second \
                     part to the first, or the identity where both parts are already in one frame"
                .to_owned(),
            work: found.work,
        }));
    }
    // The fast score omits freeform curves. They still contribute to uncertainty
    // at the winning pose, including witnesses rejected by vertex refinement.
    let witnesses = |pose| {
        let source = PlacedPart::in_frame(after, pose).map_err(OpError::from)?;
        let target = PlacedPart::in_frame(before, Rigid::IDENTITY).map_err(OpError::from)?;
        Coincidence::new([source.view(), target.view()], tolerance)?.source_witnesses()
    };
    if !include_freeform {
        first.mapping = witnesses(first.source_to_target)?;
    }
    let transform = first.fitted_transform();
    let mut residual = pose_residual(before, after, first)?;
    if transform != first.source_to_target {
        // Refinement can bring new witnesses into reach. Keep the old witnesses
        // too, so a fit cannot hide its worst errors by moving them out of reach.
        first.mapping = witnesses(transform)?;
        residual = residual
            .into_iter()
            .chain(pose_residual(before, after, first)?)
            .reduce(f64::max);
    }
    Ok((
        transform,
        PoseEvidence::Fitted {
            status: found.status,
            underconstrained: first.underconstrained,
            tied,
            residual,
            work: found.work,
        },
    ))
}

/// Points along a matched edge, at these shares of it, that witness a fitted alignment.
const WITNESS_SHARES: [f64; 3] = [0.25, 0.5, 0.75];

pub(crate) fn pose_residual(
    before: &Part,
    after: &Part,
    fitted: &Alignment,
) -> Result<Option<f64>, OpError> {
    let placed = [
        PlacedPart::in_frame(before, Rigid::IDENTITY)?,
        PlacedPart::in_frame(after, Rigid::IDENTITY)?,
    ];
    let views = [placed[0].view(), placed[1].view()];
    let best = fitted.fitted_transform();
    let vertices = views[1].vertices().filter_map(|(key, v)| {
        let VertexMatch::Vertex(w) = fitted.mapping.vertex(0, key)? else {
            return None;
        };
        Some((best * v.point_local()).distance(views[0].vertex(w).ok()?.point_local()))
    });
    let mut edge_pairs = views[1]
        .edges()
        .flat_map(|(e, _)| {
            fitted
                .mapping
                .edge(0, e)
                .into_iter()
                .flat_map(|m| &m.along)
                .filter_map(move |along| match *along {
                    EdgeAlong::Whole { edge, .. } => Some([e, edge]),
                    EdgeAlong::Part { .. } => None,
                })
        })
        .chain(fitted.support.iter().map(|s| s.edges))
        .collect::<Vec<_>>();
    edge_pairs.sort();
    edge_pairs.dedup();
    let edges = edge_pairs.into_iter().filter_map(|[source, target]| {
        let rs = views[1].edge_record(source).ok()?;
        let rt = views[0].edge_record(target).ok()?;
        let (from, to) = rs.range();
        let curve = rs.curve_local();
        let (a, b) = rt.range();
        let other = rt.curve_local();
        let ranged = Ranged::new(&other, (a.0.min(b.0), a.0.max(b.0)));
        WITNESS_SHARES
            .into_iter()
            .map(|share| {
                let moved =
                    best * curve.point(golf_core::geometry::Umm(from.0 + share * (to.0 - from.0)));
                moved.distance(ranged.nearest(moved).point)
            })
            .reduce(f64::max)
    });
    Ok(vertices.chain(edges).reduce(f64::max).or(fitted.residual))
}

/// The diagnostics a fitted placement gives the whole comparison.
fn pose_issues(comparison: &mut EntityComparison) {
    let PoseEvidence::Fitted {
        status,
        underconstrained,
        tied,
        residual,
        work,
    } = &comparison.pose
    else {
        return;
    };
    let mut issues = Vec::new();
    if *status == MatchStatus::Ambiguous {
        let why = match (tied, underconstrained) {
            (true, true) => "other alignments fit as well, and the chosen one is free to move",
            (true, false) => "other alignments fit as well",
            (false, _) => "the chosen alignment is free to move",
        };
        issues.push(ComparisonIssue {
            code: ComparisonIssueCode::AmbiguousAlignment,
            message: format!(
                "the automatic alignment is ambiguous: {why}; the first ranked was used, so give \
                 a transform to choose another"
            ),
        });
    }
    if let Some(residual) = residual
        && *residual > comparison.tolerance
    {
        issues.push(ComparisonIssue {
            code: ComparisonIssueCode::AlignmentResidual,
            message: format!(
                "the automatic alignment leaves matched points up to {residual:e} mm apart, more \
                 than the comparison distance of {:e} mm",
                comparison.tolerance
            ),
        });
    }
    if work.exhausted() {
        issues.push(ComparisonIssue {
            code: ComparisonIssueCode::SearchLimit,
            message: "the automatic alignment reached a search limit, so a better alignment may \
                      exist"
                .to_owned(),
        });
    }
    comparison.issues.extend(issues);
}
