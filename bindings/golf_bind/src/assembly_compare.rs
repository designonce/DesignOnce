/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_bind_macro::function;

#[cfg(feature = "python")]
use crate::api;

/// The complete assembly comparison report as JSON, from the original STEP bytes.
#[function(python_only)]
fn compare_assemblies_json(
    old: Vec<u8>,
    new: Vec<u8>,
    corrections: Option<String>,
    options: Option<String>,
) -> api::Result<String> {
    use golf_live_protocol::AssemblyCompareOptions;
    use golf_matching::AssemblyMatcher;
    use golf_matching::Corrections;
    use golf_matching::GeometryOptions;
    use golf_matching::ReportOptions;

    let invalid = |error: serde_json::Error| {
        api::ModelError::new(
            api::ErrorKind::InvalidArgument,
            "compare_assemblies",
            error.to_string(),
        )
    };
    let args: AssemblyCompareOptions = options
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(invalid)?
        .unwrap_or_default();
    let defaults = GeometryOptions::default();
    let geometry = GeometryOptions {
        pair: args
            .pair_options
            .map(serde_json::from_value::<golf::ops::MatchOptions>)
            .transpose()
            .map_err(invalid)?
            .unwrap_or(defaults.pair),
        exhaustive_pair_limit: args
            .exhaustive_pair_limit
            .unwrap_or(defaults.exhaustive_pair_limit),
        max_posting_visits: args
            .max_posting_visits
            .unwrap_or(defaults.max_posting_visits),
        max_candidates: args.max_candidates.unwrap_or(defaults.max_candidates),
        max_part_pairs: args.max_part_pairs.unwrap_or(defaults.max_part_pairs),
        max_reuse_checks: args.max_reuse_checks.unwrap_or(defaults.max_reuse_checks),
        max_geometry_groups: args
            .max_geometry_groups
            .unwrap_or(defaults.max_geometry_groups),
        max_group_members: args.max_group_members.unwrap_or(defaults.max_group_members),
        max_group_details: args.max_group_details.unwrap_or(defaults.max_group_details),
        max_group_checks: args.max_group_checks.unwrap_or(defaults.max_group_checks),
        max_classifications: args
            .max_classifications
            .unwrap_or(defaults.max_classifications),
        max_context_checks: args
            .max_context_checks
            .unwrap_or(defaults.max_context_checks),
        max_occurrence_checks: args
            .max_occurrence_checks
            .unwrap_or(defaults.max_occurrence_checks),
        pose: golf_matching::PoseTolerance {
            position: args.position_tolerance.unwrap_or(defaults.pose.position),
            angle: args.angle_tolerance.unwrap_or(defaults.pose.angle),
        },
    };
    let defaults = ReportOptions::default();
    let report_options = ReportOptions {
        max_candidate_details: args
            .max_candidate_details
            .unwrap_or(defaults.max_candidate_details),
        max_alternatives: args.max_alternatives.unwrap_or(defaults.max_alternatives),
        max_group_diagnostics: args
            .max_group_diagnostics
            .unwrap_or(defaults.max_group_diagnostics),
        max_parent_entity_details: args
            .max_parent_entity_details
            .unwrap_or(defaults.max_parent_entity_details),
    };
    let read_options = golf::step_io::ReadOptions {
        default_tolerance: args.default_tolerance,
        ..Default::default()
    };
    let import_error = |error: golf_matching_step::ImportError| {
        let kind = match error {
            golf_matching_step::ImportError::Snapshot(
                golf_matching::SnapshotError::InvalidTolerance,
            ) => api::ErrorKind::InvalidArgument,
            _ => api::ErrorKind::Failed,
        };
        api::ModelError::new(kind, "compare_assemblies", error.to_string())
    };
    let old = golf_matching_step::import(&old, read_options).map_err(import_error)?;
    let new = golf_matching_step::import(&new, read_options).map_err(import_error)?;
    let corrections = corrections
        .as_deref()
        .map(serde_json::from_str::<Corrections>)
        .transpose()
        .map_err(invalid)?
        .unwrap_or_else(|| Corrections {
            version: golf_matching::CORRECTION_VERSION,
            old_snapshot: old.manifest().id.clone(),
            new_snapshot: new.manifest().id.clone(),
            corrections: Vec::new(),
        });
    corrections.validate(&old, &new).map_err(|error| {
        api::ModelError::new(
            api::ErrorKind::InvalidArgument,
            "compare_assemblies",
            error.to_string(),
        )
    })?;
    let mut matcher = AssemblyMatcher::new(&old, &new, geometry).map_err(compare_error)?;
    let report = matcher
        .report(&corrections, report_options)
        .map_err(compare_error)?;
    serde_json::to_string(&report).map_err(|error| {
        api::ModelError::new(
            api::ErrorKind::Failed,
            "compare_assemblies",
            error.to_string(),
        )
    })
}

#[cfg(feature = "python")]
fn compare_error(error: golf_matching::CompareError) -> api::ModelError {
    let kind = match error {
        golf_matching::CompareError::Constraints(_)
        | golf_matching::CompareError::ReferenceLimit { .. }
        | golf_matching::CompareError::Geometry(golf::ops::OpError::Invalid(_)) => {
            api::ErrorKind::InvalidArgument
        }
        _ => api::ErrorKind::Failed,
    };
    api::ModelError::new(kind, "compare_assemblies", error.to_string())
}
