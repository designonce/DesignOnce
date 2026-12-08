/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::io::Write;
use std::path::PathBuf;

use clap::Parser;
use golf_matching::AssemblyMatcher;
use golf_matching::Corrections;
use golf_matching::GeometryOptions;
use golf_matching::ReportOptions;
use golf_step_io::ReadOptions;

#[derive(Parser)]
#[command(
    name = "golf-compare",
    about = "Compare two STEP assembly revisions and report uncertain identities as JSON"
)]
struct Args {
    old: PathBuf,
    new: PathBuf,
    #[arg(long)]
    corrections: Option<PathBuf>,
    /// Read the complete per-pair matching options object from JSON.
    #[arg(long)]
    pair_options: Option<PathBuf>,
    /// Write JSON to this file instead of standard output.
    #[arg(long)]
    output: Option<PathBuf>,
    #[arg(long)]
    default_tolerance: Option<f64>,
    #[arg(long)]
    exhaustive_pair_limit: Option<usize>,
    #[arg(long)]
    max_posting_visits: Option<usize>,
    #[arg(long)]
    max_candidates: Option<usize>,
    #[arg(long)]
    max_part_pairs: Option<usize>,
    #[arg(long)]
    max_reuse_checks: Option<usize>,
    #[arg(long)]
    max_geometry_groups: Option<usize>,
    #[arg(long)]
    max_group_members: Option<usize>,
    #[arg(long)]
    max_group_details: Option<usize>,
    #[arg(long)]
    max_group_checks: Option<usize>,
    #[arg(long)]
    max_classifications: Option<usize>,
    #[arg(long)]
    max_context_checks: Option<usize>,
    #[arg(long)]
    max_occurrence_checks: Option<usize>,
    #[arg(long)]
    /// World movement distance tolerance in millimetres.
    position_tolerance: Option<f64>,
    #[arg(long)]
    /// World movement rotation tolerance in radians.
    angle_tolerance: Option<f64>,
    #[arg(long)]
    max_candidate_details: Option<usize>,
    #[arg(long)]
    max_alternatives: Option<usize>,
    #[arg(long)]
    max_group_diagnostics: Option<usize>,
    #[arg(long)]
    max_parent_entity_details: Option<usize>,
}

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("file operation failed for {path}: {source}")]
    File {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Import(#[from] golf_matching_step::ImportError),
    #[error(transparent)]
    Compare(#[from] golf_matching::CompareError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("output must not overwrite an input or corrections file")]
    Overwrite,
    #[error("cannot write report to standard output: {0}")]
    Stdout(std::io::Error),
}

fn main() -> Result<(), Error> {
    let args = Args::parse();
    if let Some(output) = &args.output {
        let resolved = std::fs::canonicalize(output).ok();
        for input in [&args.old, &args.new]
            .into_iter()
            .chain(args.corrections.as_ref())
            .chain(args.pair_options.as_ref())
        {
            if input == output
                || (resolved.is_some() && std::fs::canonicalize(input).ok() == resolved)
            {
                return Err(Error::Overwrite);
            }
        }
    }
    let read = |path: &PathBuf| {
        std::fs::read(path).map_err(|source| Error::File {
            path: path.clone(),
            source,
        })
    };
    let read_options = ReadOptions {
        default_tolerance: args.default_tolerance,
        ..Default::default()
    };
    let old = golf_matching_step::import(&read(&args.old)?, read_options)?;
    let new = golf_matching_step::import(&read(&args.new)?, read_options)?;
    let corrections = match &args.corrections {
        Some(path) => serde_json::from_slice(&read(path)?)?,
        None => Corrections {
            version: golf_matching::CORRECTION_VERSION,
            old_snapshot: old.manifest().id.clone(),
            new_snapshot: new.manifest().id.clone(),
            corrections: Vec::new(),
        },
    };
    let defaults = GeometryOptions::default();
    let options = GeometryOptions {
        pair: match &args.pair_options {
            Some(path) => serde_json::from_slice(&read(path)?)?,
            None => defaults.pair,
        },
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
    corrections
        .validate(&old, &new)
        .map_err(golf_matching::CompareError::from)?;
    let mut matcher = AssemblyMatcher::new(&old, &new, options)?;
    let report = matcher.report(&corrections, report_options)?;
    let mut json = serde_json::to_vec_pretty(&report)?;
    json.push(b'\n');
    match args.output {
        Some(path) => {
            let failed = |source| Error::File {
                path: path.clone(),
                source,
            };
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(failed)?;
            temporary.write_all(&json).map_err(failed)?;
            temporary
                .persist(&path)
                .map_err(|error| failed(error.error))?;
        }
        None => std::io::stdout()
            .lock()
            .write_all(&json)
            .map_err(Error::Stdout)?,
    }
    Ok(())
}
