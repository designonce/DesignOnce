/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Assembly revision matching and declarative identity corrections.

mod candidates;
mod context;
mod corrections;
mod evidence;
mod geometry;
mod groups;
mod occurrences;
mod point_index;
mod report;
mod reuse;
mod scoring;
mod snapshot;

pub use candidates::DeferredCandidates;
pub use context::PairContext;
pub use context::PoseTolerance;
pub use corrections::CORRECTION_VERSION;
pub use corrections::ConstraintError;
pub use corrections::Constraints;
pub use corrections::Correction;
pub use corrections::Corrections;
pub use corrections::Relationship;
pub use geometry::AssemblyMatcher;
pub use geometry::CandidateRoute;
pub use geometry::CompareError;
pub use geometry::GeometryOptions;
pub use geometry::GeometryReport;
pub use geometry::GeometryWork;
pub use geometry::PairGeometry;
pub use geometry::Retrieval;
pub use groups::FragmentEvidence;
pub use groups::GroupDiagnostic;
pub use groups::GroupFinding;
pub use groups::ParentEntities;
pub use groups::ParentFaceGroup;
pub use groups::ParentInterval;
pub use occurrences::Movement;
pub use occurrences::OccurrenceDecision;
pub use occurrences::OccurrenceMapping;
pub use report::Absence;
pub use report::Admission;
pub use report::Alternative;
pub use report::CandidateEvidence;
pub use report::ContextRecord;
pub use report::Counts;
pub use report::DefinitionDecision;
pub use report::DefinitionRecord;
pub use report::DefinitionStatus;
pub use report::GeometryChange;
pub use report::OccurrenceRecord;
pub use report::Outcome;
pub use report::REPORT_VERSION;
pub use report::Report;
pub use report::ReportOptions;
pub use report::ReviewItem;
pub use report::ReviewReason;
pub use report::RigidTransform;
pub use report::Summary;
pub use reuse::GeometryGroup;
pub use reuse::GeometryMember;
pub use reuse::InputSide;
pub use scoring::Component;
pub use scoring::Evidence;
pub use scoring::MissingEvidence;
pub use scoring::NameMatch;
pub use scoring::SCORE_VERSION;
pub use scoring::Score;
pub use scoring::ScoreError;
pub use scoring::Signal;
pub use snapshot::Definition;
pub use snapshot::EntityKind;
pub use snapshot::EntityRef;
pub use snapshot::Manifest;
pub use snapshot::NameOrigin;
pub use snapshot::Snapshot;
pub use snapshot::SnapshotError;
pub use snapshot::SnapshotId;

#[cfg(test)]
mod tests;

/// Compatibility version of matching policy, indexing and geometric evidence reuse.
pub const MATCHING_VERSION: u32 = 1;
