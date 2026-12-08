/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::part::Assembly;
use golf_core::part::PlacedBody;
use golf_matching::AssemblyMatcher;
use golf_matching::Corrections;
use golf_matching::GeometryOptions;
use golf_matching::Manifest;
use golf_matching::NameOrigin;
use golf_matching::ReportOptions;
use golf_matching::Snapshot;
use golf_matching::SnapshotId;
use golf_spaces::Isometry3;

/// Separates the three dimensions of each distinct geometry group, in millimetres.
const DIMENSION_STEP: f64 = 3.;
/// Separates occurrences by this many times the fixture's largest dimension.
const PLACEMENT_SHARE: f64 = 10.;

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error(
        "expected positive GROUPS DEFINITIONS_PER_GROUP OCCURRENCES_PER_DEFINITION [shared|distinct]"
    )]
    Usage,
    #[error(transparent)]
    Assembly(#[from] golf_core::part::AssemblyError),
    #[error(transparent)]
    Operation(#[from] golf_core::part::OperationError),
    #[error(transparent)]
    Count(#[from] std::num::ParseIntError),
    #[error(transparent)]
    Geometry(#[from] golf_ops::OpError),
    #[error(transparent)]
    Snapshot(#[from] golf_matching::SnapshotError),
    #[error(transparent)]
    Compare(#[from] golf_matching::CompareError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

fn fixture(digest: u8, counts: [usize; 3], shared: bool) -> Result<Snapshot, Error> {
    let [groups, definitions, occurrences] = counts;
    let mut assembly = Assembly::new();
    let root = assembly.root_key();
    assembly.set_node_metadata(
        root,
        "Assembly".into(),
        golf_spaces::typed::Isometry::identity(),
        None,
    )?;
    let mut node_names = vec![(vec![], NameOrigin::Explicit)];
    let gap = PLACEMENT_SHARE * (DIMENSION_STEP * groups as f64 + 1.);
    for group in 0..groups {
        let size = DIMENSION_STEP * group as f64;
        let mut representative: Option<Arc<golf_core::part::Part>> = None;
        for definition in 0..definitions {
            let name = format!("group-{group}-part-{definition}");
            let part = match &representative {
                Some(part) if shared => Arc::clone(part),
                _ => golf_ops::cuboid(size + 2., size + 3., size + 4.)?.0.into(),
            };
            if representative.is_none() {
                representative = Some(part.clone());
            }
            let mut part = part.fork()?.0;
            part.edit(|op| {
                let mut batch = op.batch()?;
                batch.set_name(name.clone())?;
                batch.materialize()
            })?;
            let body = part.bodies().next().ok_or(Error::Usage)?.0;
            let key = assembly.store_part(part.into())?;
            for occurrence in 0..occurrences {
                let ordinal =
                    ((group * definitions + definition) * occurrences + occurrence) as f64;
                node_names.push((
                    vec![assembly.assembly_node(root)?.children().len()],
                    NameOrigin::Inherited,
                ));
                assembly.place_body(
                    root,
                    PlacedBody {
                        part: key,
                        owner: golf_core::part::Owner::Body(body),
                        name: name.clone(),
                        colour: None,
                        placement: golf_spaces::typed::Isometry::from_raw(Isometry3::translation(
                            ordinal * gap,
                            0.,
                            0.,
                        ))
                        .expect("finite fixture placement"),
                    },
                )?;
            }
        }
    }
    Ok(Snapshot::new(
        assembly,
        Manifest {
            id: SnapshotId {
                sha256: [digest; 32],
                reader_version: 1,
                tolerance_bits: None,
            },
            warnings: Vec::new(),
            incomplete: false,
            definition_names: vec![NameOrigin::Explicit; groups * definitions],
            node_names,
        },
    )?)
}

fn main() -> Result<(), Error> {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    if !(arguments.len() == 3 || arguments.len() == 4) {
        return Err(Error::Usage);
    }
    let counts = [
        arguments[0].parse::<usize>()?,
        arguments[1].parse()?,
        arguments[2].parse()?,
    ];
    if counts.contains(&0)
        || counts
            .into_iter()
            .try_fold(1usize, usize::checked_mul)
            .is_none()
    {
        return Err(Error::Usage);
    }
    let shared = match arguments.get(3).map(String::as_str) {
        None | Some("distinct") => false,
        Some("shared") => true,
        _ => return Err(Error::Usage),
    };
    let old = fixture(0, counts, shared)?;
    let new = fixture(1, counts, shared)?;
    let corrections = Corrections {
        version: golf_matching::CORRECTION_VERSION,
        old_snapshot: old.manifest().id.clone(),
        new_snapshot: new.manifest().id.clone(),
        corrections: Vec::new(),
    };
    let mut matcher = AssemblyMatcher::new(&old, &new, GeometryOptions::default())?;
    let report = matcher.report(
        &corrections,
        ReportOptions {
            max_candidate_details: 0,
            max_alternatives: 0,
            ..ReportOptions::default()
        },
    )?;
    let definition_identity = report.effective.definitions.iter().all(|row| {
        old.reference(golf_matching::EntityKind::Definition, row.new.ordinal)
            .is_some_and(|reference| row.old == [reference])
    });
    let occurrence_identity = report.effective.occurrences.iter().all(|row| {
        old.reference(golf_matching::EntityKind::Occurrence, row.new.ordinal)
            .is_some_and(|reference| row.old == [reference])
    });
    println!(
        "{}",
        serde_json::to_string(&serde_json::json!({
            "counts": counts,
            "shared": shared,
            "definition_identity": definition_identity,
            "occurrence_identity": occurrence_identity,
            "summary": report.effective.summary,
            "work": report.work,
        }))?
    );
    Ok(())
}
