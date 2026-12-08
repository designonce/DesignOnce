/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! STEP snapshot import for assembly revision comparison.

use golf_matching::Manifest;
use golf_matching::NameOrigin;
use golf_matching::Snapshot;
use golf_matching::SnapshotId;
use golf_step_io::NameSource;
use golf_step_io::ReadOptions;
use sha2::Digest;
use sha2::Sha256;

/// Compatibility version for STEP interpretation and external reference ordering.
pub const READER_VERSION: u32 = 2;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Read(#[from] golf_step_io::ReadError),
    #[error(transparent)]
    Snapshot(#[from] golf_matching::SnapshotError),
}

pub fn import(bytes: &[u8], options: ReadOptions) -> Result<Snapshot, ImportError> {
    if options
        .default_tolerance
        .is_some_and(|value| !value.is_finite() || value <= 0.)
    {
        return Err(golf_matching::SnapshotError::InvalidTolerance.into());
    }
    let id = SnapshotId {
        sha256: Sha256::digest(bytes).into(),
        reader_version: READER_VERSION,
        tolerance_bits: options.default_tolerance.map(f64::to_bits),
    };
    let read = golf_step_io::read(bytes, &options)?;
    let origin = |source| match source {
        NameSource::Explicit => NameOrigin::Explicit,
        NameSource::Inherited => NameOrigin::Inherited,
        NameSource::Generated => NameOrigin::Generated,
    };
    let manifest = Manifest {
        id,
        warnings: read.warnings.iter().map(ToString::to_string).collect(),
        incomplete: !read.warnings.is_empty() || read.report.faces_skipped != 0,
        definition_names: read
            .names
            .definitions
            .iter()
            .map(|(_, source)| origin(*source))
            .collect(),
        node_names: read
            .names
            .nodes
            .into_iter()
            .map(|(path, source)| (path, origin(source)))
            .collect(),
    };
    Ok(Snapshot::new(read.assembly, manifest)?)
}

#[cfg(test)]
mod tests {

    use golf_core::part::Assembly;
    use golf_matching::AssemblyMatcher;
    use golf_matching::Correction;
    use golf_matching::Corrections;
    use golf_matching::EntityKind;
    use golf_matching::GeometryOptions;
    use golf_matching::ReportOptions;

    use super::*;

    fn step(name: &str) -> Vec<u8> {
        let mut assembly = Assembly::new();
        let mut part = golf_ops::cuboid(2., 3., 4.).expect("valid box").0;
        part.edit(|op| {
            let mut batch = op.batch()?;
            batch.set_name(name.into())?;
            batch.materialize()
        })
        .expect("name box");
        let body = part.bodies().next().expect("box body").0;
        let key = assembly.store_part(part.into()).expect("stored box");
        assembly
            .place_body(
                assembly.root_key(),
                golf_core::part::PlacedBody {
                    part: key,
                    owner: golf_core::part::Owner::Body(body),
                    name: name.into(),
                    colour: None,
                    placement: golf_core::part::Placement::identity(),
                },
            )
            .expect("placed box");
        golf_step_io::write(&assembly, &golf_step_io::WriteOptions::default())
            .expect("synthetic STEP writes")
            .into_bytes()
    }

    #[test]
    fn reimports_have_identical_manifests_references_and_preserved_name_origins() {
        let bytes = step("body");
        let first = import(&bytes, ReadOptions::default()).expect("generated STEP reads");
        let second = import(&bytes, ReadOptions::default()).expect("re-import reads");
        assert_eq!(first.manifest(), second.manifest());
        assert_eq!(
            first.reference(EntityKind::Definition, 0),
            second.reference(EntityKind::Definition, 0)
        );
        assert_eq!(
            first.reference(EntityKind::Occurrence, 0),
            second.reference(EntityKind::Occurrence, 0)
        );
        let definition = first.definition(0).expect("box definition");
        assert_eq!(definition.name, "body");
        assert_eq!(definition.part.name(), Some("body"));
        assert_eq!(
            first.manifest().definition_names,
            vec![NameOrigin::Inherited]
        );
        assert!(!first.manifest().incomplete);
        let changed_options = import(
            &bytes,
            ReadOptions {
                default_tolerance: Some(1e-7),
                ..Default::default()
            },
        )
        .expect("valid read tolerance");
        assert_ne!(first.manifest().id, changed_options.manifest().id);
        let mut changed_bytes = bytes;
        changed_bytes.push(b'\n');
        let changed =
            import(&changed_bytes, ReadOptions::default()).expect("trailing whitespace is valid");
        assert_ne!(first.manifest().id, changed.manifest().id);
    }

    #[test]
    fn step_report_can_be_corrected_reimported_and_cleared() {
        let old = import(&step("plate-v1"), ReadOptions::default()).expect("old STEP");
        let new = import(&step("plate-v2"), ReadOptions::default()).expect("new STEP");
        let automatic = Corrections {
            version: golf_matching::CORRECTION_VERSION,
            old_snapshot: old.manifest().id.clone(),
            new_snapshot: new.manifest().id.clone(),
            corrections: vec![],
        };
        let mut matcher =
            AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
        let report = matcher
            .report(&automatic, ReportOptions::default())
            .expect("automatic report");
        assert_eq!(report.effective.summary.continued, 1);
        let reference = report.definitions[1][0].reference.clone();
        let corrected = Corrections {
            corrections: vec![Correction::MarkNew { new: reference }],
            ..automatic.clone()
        };
        let report = matcher
            .report(&corrected, ReportOptions::default())
            .expect("corrected report");
        assert_eq!(report.effective.summary.new, 1);
        assert_eq!(report.automatic.summary.continued, 1);
        let cleared = matcher
            .report(&automatic, ReportOptions::default())
            .expect("cleared report");
        assert_eq!(cleared.effective.summary.continued, 1);
    }
}
