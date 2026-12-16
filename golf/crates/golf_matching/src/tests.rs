/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::part::Assembly;
use golf_core::part::Part;
use golf_core::part::PlacedBody;

use crate::*;

fn store(assembly: &mut Assembly, mut part: Part, name: &str) -> golf_core::part::PartKey {
    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.set_name(name.into())?;
        batch.materialize()
    })
    .expect("name fixture");
    assembly
        .store_part(Arc::new(part))
        .expect("complete fixture")
}

fn place(
    assembly: &mut Assembly,
    parent: golf_core::part::NodeKey,
    key: golf_core::part::PartKey,
    name: &str,
    placement: golf_spaces::Isometry3,
) {
    let part = assembly.part(key).expect("stored part").clone();
    for (body, _) in part.bodies() {
        assembly
            .place_body(
                parent,
                PlacedBody {
                    part: key,
                    owner: golf_core::part::Owner::Body(body),
                    name: name.into(),
                    colour: None,
                    placement: golf_spaces::typed::Isometry::from_raw(placement)
                        .expect("finite fixture placement"),
                },
            )
            .expect("place fixture");
    }
}

fn point() -> Part {
    let mut op = golf_core::part::Operation::construction().expect("new operation");
    let mut batch = op.batch().expect("new batch");
    let v = batch
        .add_vertex(golf_spaces::Point3::ZERO, golf_core::part::BASE_TOLERANCE)
        .expect("vertex");
    let shell = batch
        .add_shell_contents(golf_core::part::ShellContents::Point(v))
        .expect("shell");
    batch.add_body(shell, vec![], None).expect("body");
    batch.materialize().expect("install point");
    op.commit().expect("publish point").0
}

fn snapshot(digest: u8, definitions: usize, copies: usize) -> Snapshot {
    let mut assembly = Assembly::new();
    (0..definitions).for_each(|i| {
        let key = store(&mut assembly, point(), &format!("part-{i}"));
        let root = assembly.root_key();
        for j in 0..copies {
            place(
                &mut assembly,
                root,
                key,
                &format!("copy-{j}"),
                golf_spaces::Isometry3::IDENTITY,
            );
        }
    });
    Snapshot::new(
        assembly,
        Manifest {
            id: SnapshotId {
                sha256: [digest; 32],
                reader_version: 1,
                tolerance_bits: None,
            },
            definition_names: vec![NameOrigin::Explicit; definitions],
            node_names: Vec::new(),
            warnings: Vec::new(),
            incomplete: false,
        },
    )
    .expect("valid synthetic assembly")
}

fn definition(snapshot: &Snapshot, ordinal: usize) -> EntityRef {
    snapshot
        .reference(EntityKind::Definition, ordinal)
        .expect("fixture definition exists")
}

fn occurrence(snapshot: &Snapshot, ordinal: usize) -> EntityRef {
    snapshot
        .reference(EntityKind::Occurrence, ordinal)
        .expect("fixture occurrence exists")
}

fn corrections(old: &Snapshot, new: &Snapshot, corrections: Vec<Correction>) -> Corrections {
    Corrections {
        version: CORRECTION_VERSION,
        old_snapshot: old.manifest().id.clone(),
        new_snapshot: new.manifest().id.clone(),
        corrections,
    }
}

#[test]
fn references_preserve_definition_identity_and_depth_first_occurrences() {
    let snapshot = snapshot(0, 2, 3);
    assert_eq!(snapshot.definitions().count(), 2);
    assert_eq!(snapshot.occurrences().len(), 6);
    assert_eq!(
        (0..6)
            .map(|i| snapshot.occurrence_definition(i))
            .collect::<Vec<_>>(),
        vec![Some(0), Some(0), Some(0), Some(1), Some(1), Some(1)]
    );
    assert_eq!(snapshot.occurrences()[4].path, vec![4]);
    assert_eq!(
        snapshot.definition(1).expect("second definition").name,
        "part-1"
    );
    assert_eq!(snapshot.reference(EntityKind::Definition, 2), None);
    let mut stale = definition(&snapshot, 0);
    stale.snapshot.reader_version += 1;
    assert!(!snapshot.contains(&stale));
    stale = definition(&snapshot, 0);
    stale.snapshot.tolerance_bits = Some(1_f64.to_bits());
    assert!(!snapshot.contains(&stale));
}

#[test]
fn rejects_invalid_snapshot_metadata() {
    let original = snapshot(0, 1, 1);
    let mut manifest = original.manifest().clone();
    manifest.definition_names.clear();
    assert!(matches!(
        Snapshot::new(original.assembly().clone(), manifest),
        Err(SnapshotError::NameCount {
            expected: 1,
            actual: 0
        })
    ));
    for value in [f64::NAN, f64::INFINITY, 0., -1.] {
        let mut manifest = original.manifest().clone();
        manifest.id.tolerance_bits = Some(value.to_bits());
        assert!(matches!(
            Snapshot::new(original.assembly().clone(), manifest),
            Err(SnapshotError::InvalidTolerance)
        ));
    }
}

#[test]
fn correction_order_and_duplicates_do_not_change_constraints() {
    let old = snapshot(0, 3, 1);
    let new = snapshot(1, 3, 1);
    let operations = vec![
        Correction::MatchDefinition {
            old: definition(&old, 0),
            new: definition(&new, 0),
        },
        Correction::MarkNew {
            new: definition(&new, 1),
        },
        Correction::MarkRemoved {
            old: definition(&old, 1),
        },
        Correction::RejectPair {
            old: definition(&old, 2),
            new: definition(&new, 2),
        },
    ];
    let expected = corrections(&old, &new, operations.clone())
        .validate(&old, &new)
        .expect("consistent constraints");
    let reversed = operations
        .iter()
        .rev()
        .chain(&operations)
        .cloned()
        .collect();
    let actual = corrections(&old, &new, reversed)
        .validate(&old, &new)
        .expect("declarative order");
    assert_eq!(actual, expected);
    assert_eq!(
        actual
            .definition_pairs()
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        vec![(0, 0)]
    );
    assert_eq!(actual.effective().len(), 4);
}

#[test]
fn branching_definitions_require_no_claim_of_physical_split() {
    let old = snapshot(0, 1, 1);
    let new = snapshot(1, 2, 1);
    let operations = (0..2)
        .map(|i| Correction::MatchDefinition {
            old: definition(&old, 0),
            new: definition(&new, i),
        })
        .collect();
    let constraints = corrections(&old, &new, operations)
        .validate(&old, &new)
        .expect("explicit branching ancestry");
    assert_eq!(constraints.definition_pairs().len(), 2);
    assert_eq!(constraints.splits(), &[]);
}

#[test]
fn merging_definitions_requires_a_merge_constraint() {
    let old = snapshot(0, 2, 1);
    let new = snapshot(1, 1, 1);
    let operations = (0..2)
        .map(|i| Correction::MatchDefinition {
            old: definition(&old, i),
            new: definition(&new, 0),
        })
        .collect();
    assert!(matches!(
        corrections(&old, &new, operations).validate(&old, &new),
        Err(ConstraintError::Conflict { .. })
    ));
    let explicit = Correction::Merge {
        old: vec![definition(&old, 1), definition(&old, 0)],
        new: definition(&new, 0),
    };
    let constraints = corrections(&old, &new, vec![explicit])
        .validate(&old, &new)
        .expect("declared merge");
    assert_eq!(constraints.definition_pairs().len(), 2);
    assert_eq!(constraints.merges().len(), 1);
}

#[test]
fn occurrence_ownership_requires_explicit_group_and_preserves_scope() {
    let old = snapshot(0, 1, 2);
    let new = snapshot(1, 2, 1);
    let ordinary = (0..2)
        .map(|i| Correction::MatchOccurrence {
            old: occurrence(&old, 0),
            new: occurrence(&new, i),
        })
        .collect();
    assert!(matches!(
        corrections(&old, &new, ordinary).validate(&old, &new),
        Err(ConstraintError::Conflict { .. })
    ));
    let split = Correction::Split {
        old: occurrence(&old, 0),
        new: vec![occurrence(&new, 1), occurrence(&new, 0)],
    };
    let constraints = corrections(&old, &new, vec![split])
        .validate(&old, &new)
        .expect("one occurrence splits");
    assert_eq!(
        constraints
            .occurrence_pairs()
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        vec![(0, 0), (0, 1)]
    );
    assert_eq!(constraints.splits()[0].old, vec![occurrence(&old, 0)]);
    assert_eq!(constraints.definition_pairs().len(), 2);
}

#[test]
fn occurrence_merge_can_join_distinct_definitions() {
    let old = snapshot(0, 2, 1);
    let new = snapshot(1, 1, 1);
    let merge = Correction::Merge {
        old: vec![occurrence(&old, 1), occurrence(&old, 0)],
        new: occurrence(&new, 0),
    };
    let constraints = corrections(&old, &new, vec![merge])
        .validate(&old, &new)
        .expect("occurrence merge implies definition evidence pairs");
    assert_eq!(constraints.definition_pairs().len(), 2);
    assert_eq!(constraints.occurrence_pairs().len(), 2);
}

#[test]
fn rejects_stale_unknown_and_wrong_scope_references() {
    let old = snapshot(0, 1, 1);
    let new = snapshot(1, 1, 1);
    for bad in [
        definition(&new, 0),
        EntityRef {
            ordinal: 1,
            ..definition(&old, 0)
        },
    ] {
        let operation = Correction::MatchDefinition {
            old: bad,
            new: definition(&new, 0),
        };
        assert!(matches!(
            corrections(&old, &new, vec![operation]).validate(&old, &new),
            Err(ConstraintError::Reference { .. })
        ));
    }
    let operation = Correction::MatchDefinition {
        old: occurrence(&old, 0),
        new: definition(&new, 0),
    };
    assert!(matches!(
        corrections(&old, &new, vec![operation]).validate(&old, &new),
        Err(ConstraintError::Kind { .. })
    ));
    let mut wrong = corrections(&old, &new, vec![]);
    wrong.new_snapshot.sha256[0] += 1;
    assert_eq!(wrong.validate(&old, &new), Err(ConstraintError::Snapshots));
}

#[test]
fn conflicting_absence_and_rejections_include_implied_definition_pairs() {
    let old = snapshot(0, 1, 1);
    let new = snapshot(1, 1, 1);
    let matched = Correction::MatchOccurrence {
        old: occurrence(&old, 0),
        new: occurrence(&new, 0),
    };
    for conflict in [
        Correction::MarkNew {
            new: definition(&new, 0),
        },
        Correction::MarkRemoved {
            old: definition(&old, 0),
        },
        Correction::MarkNew {
            new: occurrence(&new, 0),
        },
        Correction::MarkRemoved {
            old: occurrence(&old, 0),
        },
        Correction::RejectPair {
            old: definition(&old, 0),
            new: definition(&new, 0),
        },
    ] {
        assert!(matches!(
            corrections(&old, &new, vec![matched.clone(), conflict]).validate(&old, &new),
            Err(ConstraintError::Conflict { .. })
        ));
    }
}

#[test]
fn malformed_and_overlapping_groups_are_rejected() {
    let old = snapshot(0, 1, 1);
    let new = snapshot(1, 3, 1);
    for members in [
        vec![],
        vec![definition(&new, 0)],
        vec![definition(&new, 0), definition(&new, 0)],
        vec![definition(&new, 0), occurrence(&new, 1)],
    ] {
        let split = Correction::Split {
            old: definition(&old, 0),
            new: members,
        };
        assert_eq!(
            corrections(&old, &new, vec![split]).validate(&old, &new),
            Err(ConstraintError::Group)
        );
    }
    let groups = vec![
        Correction::Split {
            old: definition(&old, 0),
            new: vec![definition(&new, 0), definition(&new, 1)],
        },
        Correction::Split {
            old: definition(&old, 0),
            new: vec![definition(&new, 1), definition(&new, 2)],
        },
    ];
    assert!(matches!(
        corrections(&old, &new, groups).validate(&old, &new),
        Err(ConstraintError::Conflict { .. })
    ));
}

fn box_snapshot(digest: u8, sizes: &[(f64, f64, f64)]) -> Snapshot {
    let mut assembly = Assembly::new();
    sizes.iter().enumerate().for_each(|(i, &(x, y, z))| {
        let name = format!("box-{i}");
        let key = store(
            &mut assembly,
            golf_ops::cuboid(x, y, z).expect("valid dimensions").0,
            &name,
        );
        let root = assembly.root_key();
        place(
            &mut assembly,
            root,
            key,
            &name,
            golf_spaces::Isometry3::IDENTITY,
        );
    });
    Snapshot::new(
        assembly,
        Manifest {
            id: SnapshotId {
                sha256: [digest; 32],
                reader_version: 1,
                tolerance_bits: None,
            },
            definition_names: vec![NameOrigin::Explicit; sizes.len()],
            node_names: Vec::new(),
            warnings: vec![],
            incomplete: false,
        },
    )
    .expect("valid box snapshot")
}

#[test]
fn warm_and_fresh_geometry_consume_identical_logical_budgets() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let constraints = corrections(&old, &new, vec![]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("valid options");
    let fresh = matcher.geometry(&constraints).expect("fresh geometry");
    let warm = matcher.geometry(&constraints).expect("cached geometry");
    assert_eq!(fresh.pairs.len(), 1);
    assert_eq!(warm.pairs.len(), 1);
    let fresh_pair = fresh.pairs[0].comparison.as_ref().expect("verified pair");
    let warm_pair = warm.pairs[0].comparison.as_ref().expect("cached pair");
    assert_eq!(fresh_pair.status, warm_pair.status);
    assert_eq!(fresh_pair.work, warm_pair.work);
    assert_eq!(
        fresh_pair
            .alignments
            .iter()
            .map(|a| (a.source_to_target, a.coverage))
            .collect::<Vec<_>>(),
        warm_pair
            .alignments
            .iter()
            .map(|a| (a.source_to_target, a.coverage))
            .collect::<Vec<_>>()
    );
    assert_eq!(fresh.work.cache_hits, 0);
    assert_eq!(warm.work.cache_hits, 1);
    assert_eq!(
        GeometryWork {
            cache_hits: 0,
            ..warm.work
        },
        fresh.work
    );
}

#[test]
fn nominated_pairs_bypass_retrieval_but_keep_budget_limits() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(11., 13., 17.)]);
    let nominated = corrections(
        &old,
        &new,
        vec![Correction::MatchDefinition {
            old: definition(&old, 0),
            new: definition(&new, 0),
        }],
    );
    let options = GeometryOptions {
        max_posting_visits: 0,
        max_classifications: 1,
        ..GeometryOptions::default()
    };
    let mut matcher = AssemblyMatcher::new(&old, &new, options).expect("valid limits");
    let report = matcher
        .geometry(&nominated)
        .expect("forced identity evaluated");
    assert_eq!(report.pairs.len(), 1);
    assert!(report.pairs[0].nominated);
    assert_eq!(report.work.part_pairs, 1);
    assert_eq!(report.work.posting_visits, 0);
    assert!(report.work.classifications <= options.max_classifications);
    assert!(
        report.pairs[0]
            .comparison
            .as_ref()
            .expect("no common edges is a valid comparison")
            .alignments
            .is_empty()
    );
    let mut zero = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_part_pairs: 0,
            ..options
        },
    )
    .expect("zero comparison budget valid");
    let deferred = zero.geometry(&nominated).expect("limited report");
    assert!(deferred.work.pairs_limited);
    assert_eq!(deferred.work.part_pairs, 0);
    assert_eq!(deferred.pairs.len(), 1);
    assert!(deferred.pairs[0].comparison.is_none());
}

#[test]
fn correction_rejection_recomputes_candidates_and_clearing_restores_them() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let automatic = corrections(&old, &new, vec![]);
    let rejected = corrections(
        &old,
        &new,
        vec![Correction::RejectPair {
            old: definition(&old, 0),
            new: definition(&new, 0),
        }],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("valid options");
    assert_eq!(
        matcher.geometry(&automatic).expect("automatic").pairs.len(),
        1
    );
    assert_eq!(
        matcher.geometry(&rejected).expect("rejected").pairs.len(),
        0
    );
    assert_eq!(
        matcher.geometry(&automatic).expect("cleared").pairs.len(),
        1
    );
}

#[test]
fn competing_definitions_try_next_predecessor_and_keep_original_preferences() {
    let old = box_snapshot(0, &[(2., 3., 4.), (11., 13., 17.)]);
    let new = box_snapshot(1, &[(2., 3., 4.), (2., 3., 4.)]);
    let automatic = corrections(&old, &new, vec![]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("valid options");
    let report = matcher
        .report(&automatic, ReportOptions::default())
        .expect("assignment report");
    let decisions = &report.effective.definitions;
    assert_eq!(decisions[0].old, vec![definition(&old, 0)]);
    assert_eq!(decisions[1].old, vec![definition(&old, 1)]);
    assert_eq!(decisions[1].original_preference, Some(definition(&old, 0)));
    assert!(
        decisions[1]
            .reasons
            .contains(&ReviewReason::CompetingDefinitionClaims)
    );
    assert!(
        decisions[1]
            .reasons
            .contains(&ReviewReason::NameGeometryConflict)
    );
    assert_eq!(report.effective.summary.continued, 2);
    assert_eq!(report.definitions[0][0].name, "box-0");
    assert_eq!(report.occurrences[1][1].path, vec![1]);
}

#[test]
fn corrected_report_preserves_automatic_assignment_and_missing_geometry() {
    let old = box_snapshot(0, &[(2., 3., 4.), (11., 13., 17.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let correction = corrections(
        &old,
        &new,
        vec![Correction::MatchDefinition {
            old: definition(&old, 1),
            new: definition(&new, 0),
        }],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("valid options");
    let report = matcher
        .report(&correction, ReportOptions::default())
        .expect("corrected assignment");
    assert_eq!(
        report.automatic.definitions[0].old,
        vec![definition(&old, 0)]
    );
    assert_eq!(
        report.effective.definitions[0].old,
        vec![definition(&old, 1)]
    );
    assert_eq!(
        report.effective.definitions[0].original_preference,
        Some(definition(&old, 0))
    );
    assert!(report.effective.definitions[0].clarified);
    let selected = report
        .effective
        .candidates
        .iter()
        .find(|c| c.old.ordinal == 1)
        .expect("forced evidence retained");
    assert_eq!(selected.geometry, GeometryChange::Unavailable);
    assert_eq!(selected.source_to_target, None);
    assert_eq!(selected.admission, Admission::Clarified);
}

#[test]
fn occurrence_constraints_do_not_force_definition_wide_identity() {
    let old = snapshot(0, 2, 1);
    let new = snapshot(1, 1, 2);
    let input = corrections(
        &old,
        &new,
        vec![
            Correction::MatchOccurrence {
                old: occurrence(&old, 0),
                new: occurrence(&new, 0),
            },
            Correction::MatchOccurrence {
                old: occurrence(&old, 1),
                new: occurrence(&new, 1),
            },
        ],
    );
    let constraints = input
        .validate(&old, &new)
        .expect("independent occurrence claims");
    assert_eq!(constraints.definition_pairs().len(), 2);
    assert_eq!(constraints.definition_claims().len(), 0);
    assert_eq!(constraints.occurrence_pairs().len(), 2);
}

#[test]
fn report_limits_omit_details_without_removing_decisions() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(&old, &new, vec![]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("valid options");
    let report = matcher
        .report(
            &input,
            ReportOptions {
                max_candidate_details: 0,
                max_alternatives: 0,
                ..ReportOptions::default()
            },
        )
        .expect("compact report");
    assert_eq!(
        report.effective.definitions[0].old,
        vec![definition(&old, 0)]
    );
    assert_eq!(report.effective.candidates.len(), 0);
    assert_eq!(report.effective.candidate_details_omitted, 1);
}

#[test]
fn automatic_and_corrected_reports_share_one_classification_allowance() {
    let old = box_snapshot(0, &[(2., 3., 4.), (11., 13., 17.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(
        &old,
        &new,
        vec![Correction::MatchDefinition {
            old: definition(&old, 1),
            new: definition(&new, 0),
        }],
    );
    let options = GeometryOptions {
        max_classifications: 1,
        ..GeometryOptions::default()
    };
    let mut matcher = AssemblyMatcher::new(&old, &new, options).expect("valid budget");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("single budget report");
    assert_eq!(report.work.classifications, 1);
    assert_eq!(report.work.part_pairs, 2);
    assert_eq!(
        report.effective.definitions[0].old,
        vec![definition(&old, 1)]
    );
}

#[test]
fn forced_identity_remains_not_compared_when_retention_budget_is_zero() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(
        &old,
        &new,
        vec![Correction::MatchDefinition {
            old: definition(&old, 0),
            new: definition(&new, 0),
        }],
    );
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_candidates: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("zero budget valid");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("deferred report");
    assert_eq!(
        report.effective.definitions[0].old,
        vec![definition(&old, 0)]
    );
    assert!(report.effective.definitions[0].provisional);
    assert!(
        report.effective.definitions[0]
            .reasons
            .contains(&ReviewReason::NotCompared)
    );
    assert_eq!(report.work.classifications, 0);
}

#[test]
fn unavailable_geometry_cannot_confidently_become_new_or_removed() {
    let make = |digest| {
        let original = snapshot(digest, 1, 1);
        let mut manifest = original.manifest().clone();
        manifest.definition_names = vec![NameOrigin::Generated];
        Snapshot::new(original.assembly().clone(), manifest).expect("empty part snapshot")
    };
    let old = make(0);
    let new = make(1);
    let input = corrections(&old, &new, vec![]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("valid options");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("incomplete report");
    assert_eq!(
        report.effective.definitions[0].status,
        DefinitionStatus::Unresolved
    );
    assert!(
        report.effective.definitions[0]
            .reasons
            .contains(&ReviewReason::GeometryUnavailable)
    );
    assert!(report.effective.removed[0].provisional);
    assert_eq!(report.work.unavailable_parts, [1, 1]);
}

impl Report {
    fn logical(&self) -> serde_json::Value {
        let mut value = serde_json::to_value(self).expect("report is serializable");
        value["work"]["cache_hits"] = serde_json::json!(0);
        value
    }
}

#[test]
fn complete_reports_are_order_independent_and_cleared_corrections_restore_them() {
    let old = box_snapshot(0, &[(2., 3., 4.), (11., 13., 17.)]);
    let new = box_snapshot(1, &[(2., 3., 4.), (11., 13., 17.)]);
    let automatic = corrections(&old, &new, vec![]);
    let input = corrections(
        &old,
        &new,
        vec![
            Correction::MatchDefinition {
                old: definition(&old, 1),
                new: definition(&new, 0),
            },
            Correction::RejectPair {
                old: definition(&old, 1),
                new: definition(&new, 1),
            },
        ],
    );
    let reversed = Corrections {
        corrections: input.corrections.iter().rev().cloned().collect(),
        ..input.clone()
    };
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("valid matcher");
    let baseline = matcher
        .report(&automatic, ReportOptions::default())
        .expect("baseline");
    let corrected = matcher
        .report(&input, ReportOptions::default())
        .expect("corrected");
    let permuted = matcher
        .report(&reversed, ReportOptions::default())
        .expect("permutation");
    assert_eq!(corrected.logical(), permuted.logical());
    let cleared = matcher
        .report(&automatic, ReportOptions::default())
        .expect("cleared");
    assert_eq!(cleared.logical(), baseline.logical());
}

fn placed_snapshot(
    digest: u8,
    definitions: &[(Arc<Part>, Vec<golf_spaces::Isometry3>)],
) -> Snapshot {
    let mut assembly = Assembly::new();
    let root = assembly.root_key();
    assembly
        .set_node_metadata(
            root,
            "Assembly".into(),
            golf_spaces::typed::Isometry::identity(),
            None,
        )
        .expect("root metadata");
    let mut node_names = vec![(Vec::new(), NameOrigin::Explicit)];
    definitions
        .iter()
        .enumerate()
        .for_each(|(i, (part, placements))| {
            let name = format!("box-{i}");
            let key = store(
                &mut assembly,
                part.fork().expect("fixture version").0,
                &name,
            );
            for &placement in placements {
                let first = assembly.assembly_node(root).expect("root").children().len();
                place(&mut assembly, root, key, &name, placement);
                let end = assembly.assembly_node(root).expect("root").children().len();
                node_names.extend((first..end).map(|i| (vec![i], NameOrigin::Inherited)));
            }
        });
    Snapshot::new(
        assembly,
        Manifest {
            id: SnapshotId {
                sha256: [digest; 32],
                reader_version: 1,
                tolerance_bits: None,
            },
            warnings: Vec::new(),
            incomplete: false,
            definition_names: vec![NameOrigin::Explicit; definitions.len()],
            node_names,
        },
    )
    .expect("placed synthetic assembly")
}

#[test]
fn occurrence_matching_reserves_unmoved_parts_before_nearest_moved_parts() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let old = placed_snapshot(
        0,
        &[(
            part.clone(),
            vec![Isometry3::IDENTITY, Isometry3::translation(10., 0., 0.)],
        )],
    );
    let new = placed_snapshot(
        1,
        &[(
            part,
            vec![Isometry3::translation(9., 0., 0.), Isometry3::IDENTITY],
        )],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("movement report");
    let rows = &report.effective.occurrences;
    assert_eq!(rows[0].old, vec![occurrence(&old, 1)]);
    assert_eq!(rows[1].old, vec![occurrence(&old, 0)]);
    assert_eq!(rows[0].mappings[0].movement, Movement::Moved);
    assert_eq!(rows[1].mappings[0].movement, Movement::CompatibleUnmoved);
    assert_eq!(
        rows[0].mappings[0]
            .world_movement
            .as_ref()
            .expect("movement")
            .translation,
        [-1., 0., 0.]
    );
}

#[test]
fn local_origin_rebasing_is_compatible_with_unmoved_world_geometry() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let rebase = Isometry3::translation(30., -4., 7.);
    let mut shifted = part.fork().expect("independent coordinates").0;
    shifted
        .edit(|op| {
            op.move_by(&rebase)?;
            op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
        })
        .expect("bake the change of local origin");
    let shifted = Arc::new(shifted);
    let old = placed_snapshot(0, &[(part, vec![Isometry3::IDENTITY])]);
    let new = placed_snapshot(1, &[(shifted, vec![rebase.inverse()])]);
    let options = GeometryOptions::default();
    let mut matcher = AssemblyMatcher::new(&old, &new, options).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("rebased report");
    let mapping = &report.effective.occurrences[0].mappings[0];
    assert_eq!(mapping.movement, Movement::CompatibleUnmoved);
    assert_eq!(mapping.geometry, GeometryChange::Unchanged);
    let delta = mapping.world_movement.as_ref().expect("world movement");
    assert!(
        delta
            .translation
            .iter()
            .all(|value| value.abs() <= options.pose.position)
    );
    assert_eq!(
        mapping
            .source_to_target
            .as_ref()
            .expect("local alignment")
            .translation,
        [30., -4., 7.]
    );
}

#[test]
fn turned_cylinders_check_the_unmoved_hypothesis_without_claiming_rotation_history() {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;
    let part = Arc::new(golf_ops::cylinder(2., 5.).expect("cylinder").0);
    let rotation =
        Isometry3::from_parts(Vector3::ZERO, Rotation3::from_axis_angle(Vector3::Z, 0.37));
    let old = placed_snapshot(0, &[(part.clone(), vec![Isometry3::IDENTITY])]);
    let new = placed_snapshot(1, &[(part, vec![rotation])]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("symmetry report");
    let mapping = &report.effective.occurrences[0].mappings[0];
    assert_eq!(mapping.movement, Movement::CompatibleUnmoved);
    assert!(mapping.rotation_ambiguous);
    assert_eq!(report.work.known_frame_checks, 1);
}

#[test]
fn edge_free_spheres_can_establish_geometry_and_check_unmoved_placements() {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;
    let part = Arc::new(golf_ops::sphere(2.).expect("sphere").0);
    let old = placed_snapshot(0, &[(part.clone(), vec![Isometry3::IDENTITY])]);
    let turned = Isometry3::from_parts(Vector3::ZERO, Rotation3::from_axis_angle(Vector3::Y, 0.37));
    let new = placed_snapshot(1, &[(part, vec![turned])]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("edge-free movement");
    assert_eq!(
        report.effective.candidates[0].geometry,
        GeometryChange::Unchanged
    );
    assert_eq!(
        report.effective.occurrences[0].mappings[0].movement,
        Movement::CompatibleUnmoved
    );
    assert_eq!(report.work.known_frame_checks, 1);
    assert_eq!(report.work.structural_classifications, 1);
}

#[test]
fn untested_symmetry_movement_remains_unresolved_at_the_classification_limit() {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;
    let part = Arc::new(golf_ops::cylinder(2., 5.).expect("cylinder").0);
    let old = placed_snapshot(0, &[(part.clone(), vec![Isometry3::IDENTITY])]);
    let new = placed_snapshot(
        1,
        &[(
            part,
            vec![Isometry3::from_parts(
                Vector3::ZERO,
                Rotation3::from_axis_angle(Vector3::Z, 0.37),
            )],
        )],
    );
    let options = GeometryOptions {
        max_classifications: 1,
        ..GeometryOptions::default()
    };
    let mut matcher = AssemblyMatcher::new(&old, &new, options).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("limited movement");
    assert_eq!(
        report.effective.occurrences[0].mappings[0].movement,
        Movement::Unresolved
    );
    assert_eq!(report.work.known_frame_checks, 0);
    assert!(report.work.classifications_limited);
}

#[test]
fn repeated_symmetric_bodies_charge_the_shared_classification_budget() {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;
    let mut pair = golf_ops::cylinder(2., 5.).expect("cylinder").0;
    let mut other = golf_ops::cylinder(2., 5.).expect("second cylinder").0;
    other
        .edit(|op| op.move_by(&Isometry3::translation(0., 0., 15.)))
        .expect("separate cylinders");
    golf_ops::boolean(&mut pair, &other, golf_ops::BooleanOp::Fuse).expect("two cylinders");
    let pair = Arc::new(pair);
    let turned = Isometry3::from_parts(Vector3::ZERO, Rotation3::from_axis_angle(Vector3::Z, 0.37));
    let old = placed_snapshot(0, &[(pair.clone(), vec![Isometry3::IDENTITY; 2])]);
    let new = placed_snapshot(1, &[(pair, vec![turned; 2])]);
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_classifications: 1,
            ..Default::default()
        },
    )
    .expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("limited match");
    assert!(report.work.classifications + report.work.error_classification_reservations <= 1);
    assert!(report.work.classifications_limited);
    assert!(
        report
            .effective
            .occurrences
            .iter()
            .flat_map(|row| &row.mappings)
            .any(|m| m.movement == Movement::Unresolved)
            || report.effective.summary.occurrences_unresolved > 0
    );
}

#[test]
fn explicit_occurrence_match_preserves_scope_instead_of_adding_a_second_parent() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let old = placed_snapshot(
        0,
        &[
            (part.clone(), vec![Isometry3::IDENTITY]),
            (part.clone(), vec![Isometry3::IDENTITY]),
        ],
    );
    let new = placed_snapshot(
        1,
        &[(
            part,
            vec![Isometry3::IDENTITY, Isometry3::translation(50., 0., 0.)],
        )],
    );
    let input = corrections(
        &old,
        &new,
        vec![Correction::MatchOccurrence {
            old: occurrence(&old, 1),
            new: occurrence(&new, 0),
        }],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("scoped report");
    assert_eq!(
        report.effective.definitions[0].old,
        vec![definition(&old, 0)]
    );
    assert_eq!(
        report.effective.occurrences[0].old,
        vec![occurrence(&old, 1)]
    );
    assert_eq!(
        report.effective.occurrences[1].old,
        vec![occurrence(&old, 0)]
    );
    assert_eq!(report.effective.occurrences[0].mappings.len(), 1);
}

#[test]
fn explicit_definition_split_pairs_each_branch_without_consuming_other_copies() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let placements = vec![Isometry3::IDENTITY, Isometry3::translation(20., 0., 0.)];
    let old = placed_snapshot(0, &[(part.clone(), placements.clone())]);
    let new = placed_snapshot(1, &[(part.clone(), placements.clone()), (part, placements)]);
    let input = corrections(
        &old,
        &new,
        vec![Correction::Split {
            old: definition(&old, 0),
            new: vec![definition(&new, 0), definition(&new, 1)],
        }],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("split scope report");
    assert_eq!(
        report
            .effective
            .occurrences
            .iter()
            .map(|row| row.old.clone())
            .collect::<Vec<_>>(),
        vec![
            vec![occurrence(&old, 0)],
            vec![occurrence(&old, 1)],
            vec![occurrence(&old, 0)],
            vec![occurrence(&old, 1)]
        ]
    );
    assert_eq!(report.effective.removed_occurrences.len(), 0);
}

#[test]
fn context_values_share_one_occurrence_pair_and_respect_zero_context_budget() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let old = placed_snapshot(
        0,
        &[(
            part.clone(),
            vec![Isometry3::IDENTITY, Isometry3::translation(10., 0., 0.)],
        )],
    );
    let new = placed_snapshot(1, &[(part, vec![Isometry3::translation(10., 0., 0.)])]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("context report");
    let context = report.effective.candidates[0]
        .context
        .as_ref()
        .expect("selected context");
    assert_eq!(context.old_occurrence, occurrence(&old, 1));
    assert_eq!(context.new_occurrence, occurrence(&new, 0));
    assert_eq!(
        context.evidence,
        [
            Evidence::Available(1.),
            Evidence::Available(0.5),
            Evidence::Available(0.5)
        ]
    );
    let mut zero = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_context_checks: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("zero context budget");
    let report = zero
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("limited context");
    assert_eq!(report.work.context_checks, 0);
    assert!(report.work.context_limited);
    assert!(report.effective.candidates[0].context.is_none());
    assert!(
        report.effective.definitions[0]
            .truncated_by
            .contains("configuration.max_context_checks (--max-context-checks)")
    );
}

#[test]
fn composed_nonfinite_placements_are_rejected_before_occurrence_indexing() {
    use golf_spaces::Isometry3;
    let original = snapshot(0, 1, 1);
    let mut assembly = original.assembly().clone();
    let large = golf_spaces::typed::Isometry::from_raw(Isometry3::translation(f64::MAX, 0., 0.))
        .expect("finite fixture placement");
    assembly
        .set_node_metadata(assembly.root_key(), "".into(), large, None)
        .expect("finite root placement");
    let before = assembly.body_instances()[0].clone();
    assert_eq!(before.placement, large);
    let error = assembly
        .set_leaf_placement(before.key, large)
        .expect_err("world path overflows");
    assert!(
        matches!(error, golf_core::part::AssemblyError::PlacementOverflow(path) if path == vec![0])
    );
    assert_eq!(assembly.body_instances()[0].placement, before.placement);
    assert_eq!(
        assembly
            .placed_body(before.key)
            .expect("retained leaf")
            .placement,
        golf_core::part::Placement::identity()
    );
    // The reverse order rejects the ancestor edit before changing its metadata or either leaf.
    assembly
        .set_node_metadata(
            assembly.root_key(),
            "original".into(),
            golf_core::part::Placement::identity(),
            None,
        )
        .expect("restore root");
    assembly
        .set_leaf_placement(before.key, large)
        .expect("one finite shift");
    let root = assembly.root_key();
    let error = assembly
        .set_node_metadata(root, "failed edit".into(), large, None)
        .expect_err("descendant overflows");
    assert!(
        matches!(error, golf_core::part::AssemblyError::PlacementOverflow(path) if path == vec![0])
    );
    assert_eq!(assembly.assembly_node(root).expect("root").name, "original");
    assert_eq!(assembly.body_instances()[0].placement, large);
}

#[test]
fn nested_placements_just_inside_rounding_compose_to_a_rigid_instance() {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    let original = snapshot(0, 1, 1);
    let mut assembly = original.assembly().clone();
    let off = || {
        golf_spaces::typed::Isometry::from_raw(Isometry3::from_parts(
            golf_spaces::Vector3::ZERO,
            Rotation3::from_xyzw(0., 0., 0., 1. + 0.8e-12),
        ))
        .expect("near-unit rotation")
    };
    assembly
        .set_node_metadata(assembly.root_key(), "".into(), off(), None)
        .expect("rigid root placement");
    assembly
        .set_leaf_placement(assembly.body_instances()[0].key, off())
        .expect("rigid leaf placement");
    let snapshot = Snapshot::new(assembly, original.manifest().clone())
        .expect("each placement is within rounding of unit length");
    assert!(
        snapshot
            .assembly()
            .body_instances()
            .iter()
            .all(|instance| golf_spaces::is_rigid(*instance.placement.raw()))
    );
}

#[test]
fn splitting_one_occurrence_does_not_split_its_sibling() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let old = placed_snapshot(
        0,
        &[(
            part.clone(),
            vec![Isometry3::IDENTITY, Isometry3::translation(20., 0., 0.)],
        )],
    );
    let new = placed_snapshot(
        1,
        &[
            (part.clone(), vec![Isometry3::IDENTITY]),
            (part.clone(), vec![Isometry3::IDENTITY]),
            (part, vec![Isometry3::translation(20., 0., 0.)]),
        ],
    );
    let input = corrections(
        &old,
        &new,
        vec![
            Correction::Split {
                old: occurrence(&old, 0),
                new: vec![occurrence(&new, 0), occurrence(&new, 1)],
            },
            Correction::MatchOccurrence {
                old: occurrence(&old, 1),
                new: occurrence(&new, 2),
            },
        ],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("one occurrence split");
    assert_eq!(
        report
            .effective
            .occurrences
            .iter()
            .map(|row| row.old.clone())
            .collect::<Vec<_>>(),
        vec![
            vec![occurrence(&old, 0)],
            vec![occurrence(&old, 0)],
            vec![occurrence(&old, 1)]
        ]
    );
    assert_eq!(report.effective.splits[0].old, vec![occurrence(&old, 0)]);
    assert_eq!(report.effective.removed_occurrences.len(), 0);
}

#[test]
fn explicit_definition_merge_pairs_all_parents_without_reusing_other_instances() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let placements = vec![Isometry3::IDENTITY, Isometry3::translation(20., 0., 0.)];
    let old = placed_snapshot(
        0,
        &[
            (part.clone(), placements.clone()),
            (part.clone(), placements.clone()),
        ],
    );
    let new = placed_snapshot(1, &[(part, placements)]);
    let input = corrections(
        &old,
        &new,
        vec![Correction::Merge {
            old: vec![definition(&old, 0), definition(&old, 1)],
            new: definition(&new, 0),
        }],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("merge report");
    assert_eq!(
        report.effective.occurrences[0].old,
        vec![occurrence(&old, 0), occurrence(&old, 2)]
    );
    assert_eq!(
        report.effective.occurrences[1].old,
        vec![occurrence(&old, 1), occurrence(&old, 3)]
    );
    assert_eq!(report.effective.removed_occurrences.len(), 0);
}

#[test]
fn zero_occurrence_budget_keeps_explicit_identity_with_unknown_movement() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let old = placed_snapshot(0, &[(part.clone(), vec![Isometry3::IDENTITY])]);
    let new = placed_snapshot(1, &[(part, vec![Isometry3::IDENTITY])]);
    let input = corrections(
        &old,
        &new,
        vec![Correction::MatchOccurrence {
            old: occurrence(&old, 0),
            new: occurrence(&new, 0),
        }],
    );
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_occurrence_checks: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("zero budget");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("deferred movement");
    assert_eq!(
        report.effective.occurrences[0].old,
        vec![occurrence(&old, 0)]
    );
    assert_eq!(
        report.effective.occurrences[0].mappings[0].movement,
        Movement::Unresolved
    );
    assert_eq!(report.work.occurrence_checks, 0);
    assert!(report.work.occurrences_limited);
    assert_eq!(
        report.effective.occurrences[0].truncated_by,
        ["configuration.max_occurrence_checks (--max-occurrence-checks)"].into()
    );

    let mut expanded = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_occurrence_checks: 10,
            ..GeometryOptions::default()
        },
    )
    .expect("expanded occurrence budget");
    let complete = expanded
        .report(&input, ReportOptions::default())
        .expect("completed movement");
    assert!(complete.effective.occurrences[0].truncated_by.is_empty());
}

#[test]
fn indexed_occurrence_choice_names_its_check_budget() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let old = placed_snapshot(
        0,
        &[(
            part.clone(),
            vec![Isometry3::translation(10., 0., 0.), Isometry3::IDENTITY],
        )],
    );
    let new = placed_snapshot(1, &[(part, vec![Isometry3::IDENTITY])]);
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_occurrence_checks: 1,
            ..GeometryOptions::default()
        },
    )
    .expect("indexed matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("indexed choice");
    assert!(
        report.effective.occurrences[0]
            .truncated_by
            .contains("configuration.max_occurrence_checks (--max-occurrence-checks)")
    );
}

#[test]
fn repeated_occurrences_finish_within_the_indexed_work_budget() {
    use golf_spaces::Isometry3;
    const COPIES: usize = 2048;
    const CHECK_LIMIT: usize = 100_000;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let placements = (0..COPIES)
        .map(|i| Isometry3::translation(i as f64 * 40., 0., 0.))
        .collect::<Vec<_>>();
    let old = placed_snapshot(0, &[(part.clone(), placements.clone())]);
    let new = placed_snapshot(1, &[(part, placements)]);
    let options = GeometryOptions {
        max_context_checks: CHECK_LIMIT,
        max_occurrence_checks: CHECK_LIMIT,
        ..GeometryOptions::default()
    };
    let mut matcher = AssemblyMatcher::new(&old, &new, options).expect("bounded matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("large repeated assembly");
    assert_eq!(report.effective.summary.occurrences_continued, COPIES);
    assert_eq!(report.effective.summary.occurrences_unresolved, 0);
    assert!(!report.work.context_limited);
    assert!(!report.work.occurrences_limited);
    assert_eq!(
        report
            .effective
            .occurrences
            .iter()
            .map(|row| row.old[0].ordinal)
            .collect::<Vec<_>>(),
        (0..COPIES).collect::<Vec<_>>()
    );
}

#[test]
fn cached_symmetry_checks_preserve_complete_logical_reports() {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;
    let part = Arc::new(golf_ops::sphere(2.).expect("sphere").0);
    let old = placed_snapshot(0, &[(part.clone(), vec![Isometry3::IDENTITY])]);
    let new = placed_snapshot(
        1,
        &[(
            part,
            vec![Isometry3::from_parts(
                Vector3::ZERO,
                Rotation3::from_axis_angle(Vector3::Y, 0.37),
            )],
        )],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let input = corrections(&old, &new, vec![]);
    let fresh = matcher
        .report(&input, ReportOptions::default())
        .expect("fresh symmetry report");
    let warm = matcher
        .report(&input, ReportOptions::default())
        .expect("cached symmetry report");
    assert_eq!(fresh.logical(), warm.logical());
    assert_eq!(fresh.work.cache_hits, 0);
    assert_eq!(warm.work.cache_hits, 2);
}

#[test]
fn independent_duplicate_definitions_reuse_geometry_without_merging_identity() {
    use golf_spaces::Isometry3;
    const DEFINITIONS: usize = 12;
    let make = |digest| {
        placed_snapshot(
            digest,
            &(0..DEFINITIONS)
                .map(|i| {
                    (
                        Arc::new(golf_ops::cuboid(2., 3., 4.).expect("independent box").0),
                        vec![Isometry3::translation(i as f64 * 10., 0., 0.)],
                    )
                })
                .collect::<Vec<_>>(),
        )
    };
    let old = make(0);
    let new = make(1);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("duplicate definitions");
    assert_eq!(report.geometry_groups.len(), 1);
    assert_eq!(report.geometry_groups[0].members.len(), DEFINITIONS * 2);
    assert_eq!(report.work.reuse_checks, DEFINITIONS * 2 - 1);
    assert_eq!(report.work.part_pairs, 1);
    assert_eq!(report.work.classifications, 1);
    assert_eq!(report.effective.summary.continued, DEFINITIONS);
    assert_eq!(
        report
            .effective
            .definitions
            .iter()
            .map(|row| row.old[0].ordinal)
            .collect::<Vec<_>>(),
        (0..DEFINITIONS).collect::<Vec<_>>()
    );
    assert!(
        report
            .effective
            .candidates
            .iter()
            .all(|candidate| candidate.exact_geometry)
    );
    assert_eq!(
        report.geometry_groups[0].members[DEFINITIONS].side,
        InputSide::New
    );
}

#[test]
fn reuse_limit_keeps_unconfirmed_parts_separate_and_visible() {
    use golf_spaces::Isometry3;
    let make = |digest| {
        placed_snapshot(
            digest,
            &(0..2)
                .map(|i| {
                    (
                        Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0),
                        vec![Isometry3::translation(i as f64 * 10., 0., 0.)],
                    )
                })
                .collect::<Vec<_>>(),
        )
    };
    let old = make(0);
    let new = make(1);
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_reuse_checks: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("zero reuse budget");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("unshared comparisons");
    assert_eq!(report.work.reuse_checks, 0);
    assert!(report.work.reuse_limited);
    assert_eq!(report.geometry_groups.len(), 4);
    assert_eq!(report.work.part_pairs, 4);
    assert_eq!(report.effective.summary.continued, 2);
}

#[test]
fn different_geometric_variants_keep_distinct_reuse_groups() {
    let old = box_snapshot(0, &[(2., 3., 4.), (2., 3., 5.)]);
    let new = box_snapshot(1, &[(2., 3., 4.), (2., 3., 5.)]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("variants");
    assert_eq!(report.geometry_groups.len(), 2);
    assert_ne!(
        report.definitions[0][0].geometry_group,
        report.definitions[0][1].geometry_group
    );
    assert_eq!(
        report.definitions[0][0].geometry_group,
        report.definitions[1][0].geometry_group
    );
    assert_eq!(
        report.effective.definitions[0].old,
        vec![definition(&old, 0)]
    );
    assert_eq!(
        report.effective.definitions[1].old,
        vec![definition(&old, 1)]
    );
}

#[test]
fn identity_clarification_clears_choice_ambiguity_but_preserves_geometry_failures() {
    let old = box_snapshot(0, &[(2., 3., 4.), (11., 13., 17.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(
        &old,
        &new,
        vec![Correction::MatchDefinition {
            old: definition(&old, 1),
            new: definition(&new, 0),
        }],
    );
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_geometry_groups: 0,
            max_group_members: 0,
            max_classifications: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("zero limits valid");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("clarified report");
    let row = &report.effective.definitions[0];
    assert_eq!(row.old, vec![definition(&old, 1)]);
    assert!(row.clarified);
    assert!(row.provisional);
    assert!(row.reasons.contains(&ReviewReason::NotCompared));
    assert!(
        !row.reasons
            .contains(&ReviewReason::CompetingDefinitionClaims)
    );
    assert!(!row.reasons.contains(&ReviewReason::CloseAlternative));
    assert_eq!(
        report.effective.occurrences[0].mappings[0].source_to_target,
        None
    );
}

#[test]
fn unrelated_global_limits_do_not_make_a_completed_definition_provisional() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(&old, &new, vec![]);
    let constraints = input.validate(&old, &new).expect("empty corrections");
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let mut geometry = matcher.geometry(&input).expect("complete geometry");
    geometry.work.retrieval_limited = true;
    geometry.work.pairs_limited = true;
    geometry.work.classifications_limited = true;
    let result = crate::report::outcome(
        &old,
        &new,
        &geometry,
        &constraints,
        ReportOptions::default(),
        false,
        &mut 1000,
    )
    .expect("outcome");
    assert!(!result.definitions[0].provisional);
}

#[test]
fn retrieval_names_the_geometry_group_limit_and_clears_when_raised() {
    let old = box_snapshot(0, &[(2., 3., 4.), (2., 3., 5.), (2., 3., 6.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(&old, &new, vec![]);
    let mut limited = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_geometry_groups: 1,
            ..GeometryOptions::default()
        },
    )
    .expect("limited matcher");
    let report = limited
        .report(&input, ReportOptions::default())
        .expect("limited report");
    assert!(
        report.retrieval[0]
            .truncated_by
            .contains("configuration.max_geometry_groups (--max-geometry-groups)")
    );

    let mut expanded = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_geometry_groups: 3,
            ..GeometryOptions::default()
        },
    )
    .expect("expanded matcher");
    let report = expanded
        .report(&input, ReportOptions::default())
        .expect("expanded report");
    assert!(
        !report.retrieval[0]
            .truncated_by
            .contains("configuration.max_geometry_groups (--max-geometry-groups)")
    );
}

#[test]
fn retrieval_limits_belong_to_the_row_that_exhausted_them() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let first = box_snapshot(1, &[(2., 3., 4.)]);
    let new = box_snapshot(2, &[(2., 3., 4.), (5., 6., 7.)]);
    let options = GeometryOptions {
        max_group_members: 0,
        ..GeometryOptions::default()
    };
    let mut baseline = AssemblyMatcher::new(&old, &first, options).expect("baseline matcher");
    let first_report = baseline
        .report(&corrections(&old, &first, vec![]), ReportOptions::default())
        .expect("first row retrieval");
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_posting_visits: first_report.work.posting_visits + 1,
            ..options
        },
    )
    .expect("two-row matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("two-row retrieval");
    assert_eq!(
        report.retrieval[0].truncated_by,
        ["configuration.max_group_members (--max-group-members)"].into()
    );
    assert_eq!(
        report.retrieval[1].truncated_by,
        ["configuration.max_posting_visits (--max-posting-visits)"].into()
    );
}

#[test]
fn group_limits_leave_compact_deferrals_and_nominations_bypass_shortlists() {
    let sizes = vec![(2., 3., 4.); 12];
    let old = box_snapshot(0, &sizes);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let options = GeometryOptions {
        max_geometry_groups: 0,
        max_group_members: 0,
        max_group_details: 0,
        ..GeometryOptions::default()
    };
    let mut matcher = AssemblyMatcher::new(&old, &new, options).expect("limits valid");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("limited report");
    assert_eq!(report.work.part_pairs, 0);
    assert_eq!(report.work.definition_pairs, 0);
    assert_eq!(report.deferred_candidates.len(), 0);
    assert_eq!(report.deferred_candidate_details_omitted, 1);
    assert!(
        report.effective.definitions[0]
            .truncated_by
            .contains("configuration.max_group_members (--max-group-members)")
    );
    assert_eq!(
        report.effective.definitions[0].status,
        DefinitionStatus::Unresolved
    );
    let nominated = corrections(
        &old,
        &new,
        vec![Correction::MatchDefinition {
            old: definition(&old, 11),
            new: definition(&new, 0),
        }],
    );
    let fresh = matcher
        .report(&nominated, ReportOptions::default())
        .expect("nominated outside shortlist");
    let warm = matcher
        .report(&nominated, ReportOptions::default())
        .expect("cached nomination");
    assert_eq!(fresh.logical(), warm.logical());
    assert_eq!(fresh.work.part_pairs, 1);
    assert_eq!(
        fresh.effective.definitions[0].old,
        vec![definition(&old, 11)]
    );
    assert!(!fresh.effective.definitions[0].provisional);
    assert!(
        !fresh.effective.definitions[0]
            .reasons
            .contains(&ReviewReason::TruncatedSearch)
    );
}

#[test]
fn split_diagnostics_preserve_partial_intervals_and_independent_fragment_frames() {
    use golf_ops::PartMatcher;
    use golf_spaces::Isometry3;
    let parent = Arc::new(golf_ops::cuboid(10., 4., 3.).expect("parent").0);
    let fragment = Arc::new(golf_ops::cuboid(5., 4., 3.).expect("fragment").0);
    let moved = Isometry3::translation(30., 7., -2.);
    let old = placed_snapshot(0, &[(parent, vec![Isometry3::IDENTITY])]);
    let new = placed_snapshot(
        1,
        &[
            (fragment.clone(), vec![Isometry3::IDENTITY]),
            (placed(&fragment, &moved), vec![Isometry3::IDENTITY]),
        ],
    );
    let input = corrections(
        &old,
        &new,
        vec![Correction::Split {
            old: definition(&old, 0),
            new: vec![definition(&new, 0), definition(&new, 1)],
        }],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let mut geometry = matcher.geometry(&input).expect("split candidates");
    let frames = [
        Isometry3::IDENTITY,
        moved * Isometry3::translation(-5., 0., 0.),
    ];
    for pair in &mut geometry.pairs {
        let alignment = PartMatcher::new(&old.definition(pair.old).expect("parent").part)
            .classify_at(
                &PartMatcher::new(&new.definition(pair.new).expect("fragment").part),
                frames[pair.new],
                GeometryOptions::default().pair.position_slack,
            )
            .expect("known fragment frame");
        pair.comparison.as_mut().expect("compared").alignments = vec![alignment];
        pair.context = None;
    }
    let mut remaining = 10000;
    let result = crate::report::outcome(
        &old,
        &new,
        &geometry,
        &geometry.constraints,
        ReportOptions::default(),
        false,
        &mut remaining,
    )
    .expect("split diagnostic");
    assert_eq!(result.groups.len(), 1);
    let group = &result.groups[0];
    assert!(group.clarified);
    assert_eq!(group.finding, GroupFinding::FragmentCandidates);
    assert_eq!(group.parent_totals, [8, 12, 6]);
    assert_eq!(group.union, [8, 8, 6]);
    assert_eq!(group.overlap, [0, 0, 4]);
    assert_eq!(group.edge_parameter_coverage, [1., 0.]);
    assert_eq!(group.fragments.len(), 2);
    assert_eq!(group.fragments[0].parent_entities.partial_edges.len(), 4);
    assert_eq!(group.fragments[1].parent_entities.partial_edges.len(), 4);
    assert_eq!(group.fragments[0].source_to_target, Some(frames[0].into()));
    assert_eq!(group.fragments[1].source_to_target, Some(frames[1].into()));
    assert!(!group.limited);
    assert!(remaining < 10000);
    assert!(
        !result.definitions[0]
            .reasons
            .contains(&ReviewReason::BranchingAncestry)
    );
}

#[test]
fn whole_parent_copies_are_not_reported_as_physical_partition_evidence() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let old = placed_snapshot(0, &[(part.clone(), vec![Isometry3::IDENTITY])]);
    let new = placed_snapshot(
        1,
        &[
            (part.clone(), vec![Isometry3::IDENTITY]),
            (part, vec![Isometry3::translation(10., 0., 0.)]),
        ],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let input = corrections(&old, &new, vec![]);
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("copy proposal");
    assert_eq!(report.effective.groups.len(), 1);
    let group = &report.effective.groups[0];
    assert!(!group.clarified);
    assert_eq!(group.finding, GroupFinding::OverlappingCopiesOrVariants);
    assert_eq!(group.union, [8, 12, 6]);
    assert_eq!(group.overlap, [8, 12, 6]);
    assert_eq!(group.edge_parameter_coverage, [1., 1.]);
    let forced = corrections(
        &old,
        &new,
        vec![Correction::Split {
            old: definition(&old, 0),
            new: vec![definition(&new, 0), definition(&new, 1)],
        }],
    );
    let corrected = matcher
        .report(&forced, ReportOptions::default())
        .expect("declared group still diagnosed");
    assert!(corrected.effective.groups[0].clarified);
    assert!(
        corrected
            .effective
            .definitions
            .iter()
            .all(|d| d.reasons.contains(&ReviewReason::GroupGeometryConflict))
    );
}

#[test]
fn group_work_and_nested_details_have_independent_limits() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.), (2., 3., 4.)]);
    let input = corrections(
        &old,
        &new,
        vec![Correction::Split {
            old: definition(&old, 0),
            new: vec![definition(&new, 0), definition(&new, 1)],
        }],
    );
    let mut zero = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_group_checks: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("zero group budget");
    let report = zero
        .report(&input, ReportOptions::default())
        .expect("deferred group");
    assert_eq!(report.work.group_checks, 0);
    assert!(report.work.groups_limited);
    assert!(report.effective.groups[0].limited);
    assert_eq!(
        report.effective.groups[0].finding,
        GroupFinding::Inconclusive
    );
    assert_eq!(report.effective.groups[0].fragments_omitted, 2);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(
            &input,
            ReportOptions {
                max_parent_entity_details: 0,
                ..ReportOptions::default()
            },
        )
        .expect("summary groups");
    assert_eq!(report.effective.groups[0].fragments.len(), 0);
    assert_eq!(report.effective.groups[0].fragments_omitted, 2);
    assert_eq!(
        report.effective.groups[0].finding,
        GroupFinding::OverlappingCopiesOrVariants
    );
    let report = matcher
        .report(
            &input,
            ReportOptions {
                max_group_diagnostics: 0,
                ..ReportOptions::default()
            },
        )
        .expect("no group details");
    assert_eq!(report.effective.groups.len(), 0);
    assert_eq!(report.effective.group_details_omitted, 1);
    assert!(report.work.groups_limited);
}

#[test]
fn bounded_reference_retrieval_checks_pairs_without_feature_overlap() {
    let old = box_snapshot(0, &[(2., 3., 4.), (11., 13., 17.)]);
    let new = box_snapshot(1, &[(19., 23., 29.)]);
    let error = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            exhaustive_pair_limit: 1,
            ..GeometryOptions::default()
        },
    )
    .err()
    .expect("low exhaustive limit fails");
    assert!(matches!(
        error,
        CompareError::ReferenceLimit { pairs: 2, limit: 1 }
    ));
    assert_eq!(
        error.to_string(),
        "exhaustive pair limit 1 is too low: requires 2 pairs; raise --exhaustive-pair-limit to at least 2"
    );
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            exhaustive_pair_limit: 2,
            ..GeometryOptions::default()
        },
    )
    .expect("bounded reference matcher");
    let report = matcher
        .geometry(&corrections(&old, &new, vec![]))
        .expect("reference geometry");
    assert_eq!(
        report
            .pairs
            .iter()
            .map(|p| (p.old, p.new))
            .collect::<Vec<_>>(),
        vec![(0, 0), (1, 0)]
    );
    assert!(
        report
            .pairs
            .iter()
            .all(|p| p.routes.contains(&CandidateRoute::Exhaustive))
    );
    assert_eq!(report.work.part_pairs, 2);
    assert!(!report.work.retrieval_limited);
}

#[test]
fn merge_diagnostics_use_new_parent_edge_parameters_and_all_old_fragments() {
    use golf_ops::PartMatcher;
    use golf_spaces::Isometry3;
    let fragment = Arc::new(golf_ops::cuboid(5., 4., 3.).expect("fragment").0);
    let old = placed_snapshot(
        0,
        &[
            (fragment.clone(), vec![Isometry3::IDENTITY]),
            (
                placed(&fragment, &Isometry3::translation(5., 0., 0.)),
                vec![Isometry3::IDENTITY],
            ),
        ],
    );
    let new = placed_snapshot(
        1,
        &[(
            Arc::new(golf_ops::cuboid(10., 4., 3.).expect("merged parent").0),
            vec![Isometry3::IDENTITY],
        )],
    );
    let input = corrections(
        &old,
        &new,
        vec![Correction::Merge {
            old: vec![definition(&old, 0), definition(&old, 1)],
            new: definition(&new, 0),
        }],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let mut geometry = matcher.geometry(&input).expect("merge geometry");
    for pair in &mut geometry.pairs {
        let alignment = PartMatcher::new(&old.definition(pair.old).expect("fragment").part)
            .classify_at(
                &PartMatcher::new(&new.definition(pair.new).expect("parent").part),
                Isometry3::IDENTITY,
                GeometryOptions::default().pair.position_slack,
            )
            .expect("known fragment location");
        pair.comparison.as_mut().expect("comparison").alignments = vec![alignment];
        pair.context = None;
    }
    let result = crate::report::outcome(
        &old,
        &new,
        &geometry,
        &geometry.constraints,
        ReportOptions::default(),
        false,
        &mut 10000,
    )
    .expect("merge diagnostics");
    assert_eq!(result.groups.len(), 1);
    let group = &result.groups[0];
    assert_eq!(group.finding, GroupFinding::FragmentCandidates);
    assert_eq!(
        group.relationship.old,
        vec![definition(&old, 0), definition(&old, 1)]
    );
    assert_eq!(group.union, [8, 8, 6]);
    assert_eq!(group.edge_parameter_coverage, [1., 0.]);
    assert_eq!(
        group.fragments[0].coverage.expect("coverage")[0].whole_edges,
        [4, 12]
    );
    assert!(
        !result.definitions[0]
            .reasons
            .contains(&ReviewReason::MergeIntent)
    );
}

#[test]
fn report_details_keep_selected_evidence_before_runners_up() {
    let old = box_snapshot(0, &[(2., 3., 4.), (11., 13., 17.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(
        &old,
        &new,
        vec![Correction::MatchDefinition {
            old: definition(&old, 1),
            new: definition(&new, 0),
        }],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(
            &input,
            ReportOptions {
                max_candidate_details: 1,
                ..ReportOptions::default()
            },
        )
        .expect("one detail slot");
    assert_eq!(report.effective.candidates.len(), 1);
    assert_eq!(report.effective.candidates[0].old, definition(&old, 1));
    assert_eq!(
        report.effective.candidates[0].admission,
        Admission::Clarified
    );
    assert_eq!(report.effective.definitions[0].alternatives.len(), 0);
    assert_eq!(report.effective.definitions[0].alternatives_omitted, 1);
    assert_eq!(report.effective.candidate_details_omitted, 1);
}

#[test]
fn turned_symmetric_copies_keep_nearby_predecessors_before_rotation_is_verified() {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;
    let part = Arc::new(golf_ops::cylinder(0.2, 2.).expect("fastener").0);
    let pose = |x, angle| {
        Isometry3::from_parts(
            Vector3::new(x, 0., 0.),
            Rotation3::from_axis_angle(Vector3::Z, angle),
        )
    };
    let old = placed_snapshot(
        0,
        &[
            (part.clone(), vec![pose(0., 0.)]),
            (part.clone(), vec![pose(1., core::f64::consts::PI)]),
        ],
    );
    let new = placed_snapshot(
        1,
        &[
            (part.clone(), vec![pose(0., core::f64::consts::PI)]),
            (part, vec![pose(1., 0.)]),
        ],
    );
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_group_members: 1,
            ..GeometryOptions::default()
        },
    )
    .expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("turned copies");
    assert_eq!(
        report.effective.definitions[0].old,
        vec![definition(&old, 0)]
    );
    assert_eq!(
        report.effective.definitions[1].old,
        vec![definition(&old, 1)]
    );
    assert!(
        report
            .effective
            .candidates
            .iter()
            .filter(|c| c.old.ordinal == c.new.ordinal)
            .all(|c| c.context.as_ref().expect("context").evidence[0] == Evidence::Available(1.))
    );
    assert!(report.effective.occurrences.iter().all(|row| {
        row.old == [occurrence(&old, row.new.ordinal)]
            && row.mappings[0].movement == Movement::CompatibleUnmoved
    }));
}

#[test]
fn independently_turned_instances_reserve_each_compatible_unmoved_occurrence() {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;
    let part = Arc::new(golf_ops::sphere(0.2).expect("sphere").0);
    let old = placed_snapshot(
        0,
        &[(
            part.clone(),
            vec![
                Isometry3::IDENTITY,
                Isometry3::translation(1., 0., 0.),
                Isometry3::translation(2., 0., 0.),
            ],
        )],
    );
    let new = placed_snapshot(
        1,
        &[(
            part,
            vec![0.3, 0.7, 1.1]
                .into_iter()
                .enumerate()
                .map(|(i, angle)| {
                    Isometry3::from_parts(
                        Vector3::new((2 - i) as f64, 0., 0.),
                        Rotation3::from_axis_angle(Vector3::Z, angle),
                    )
                })
                .collect(),
        )],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("turned instances");
    assert!(report.effective.occurrences.iter().all(|row| {
        row.old == [occurrence(&old, 2 - row.new.ordinal)]
            && row.mappings[0].movement == Movement::CompatibleUnmoved
    }));
}

#[test]
fn rejected_candidate_with_unfinished_search_cannot_establish_a_new_part() {
    let old = box_snapshot(0, &[(11., 13., 17.), (2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(
        &old,
        &new,
        vec![Correction::RejectPair {
            old: definition(&old, 0),
            new: definition(&new, 0),
        }],
    );
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let mut geometry = matcher.geometry(&input).expect("candidate geometry");
    let pair = geometry
        .pairs
        .iter_mut()
        .find(|p| p.old == 1)
        .expect("unnamed geometric candidate");
    let comparison = pair.comparison.as_mut().expect("compared");
    comparison.alignments.clear();
    comparison.work.verification_limited = true;
    let result = crate::report::outcome(
        &old,
        &new,
        &geometry,
        &geometry.constraints,
        ReportOptions::default(),
        false,
        &mut 1000,
    )
    .expect("unfinished candidate report");
    assert_eq!(result.definitions[0].status, DefinitionStatus::Unresolved);
    assert!(
        result.definitions[0]
            .reasons
            .contains(&ReviewReason::TruncatedSearch)
    );
    assert!(result.definitions[0].provisional);
    let pair = geometry
        .pairs
        .iter_mut()
        .find(|p| p.old == 1)
        .expect("candidate");
    pair.comparison = None;
    pair.error = Some("classification failed".into());
    let result = crate::report::outcome(
        &old,
        &new,
        &geometry,
        &geometry.constraints,
        ReportOptions::default(),
        false,
        &mut 1000,
    )
    .expect("failed candidate report");
    assert_eq!(result.definitions[0].status, DefinitionStatus::Unresolved);
    assert!(
        result.definitions[0]
            .reasons
            .contains(&ReviewReason::GeometryUnavailable)
    );
}

#[test]
fn common_names_across_distinct_variants_do_not_expand_a_pair_matrix() {
    use golf_spaces::Isometry3;
    const VARIANTS: usize = 24;
    let make = |digest| {
        let mut assembly = Assembly::new();
        for i in 0..VARIANTS {
            let key = store(
                &mut assembly,
                golf_ops::cuboid(2., 3., 4. + i as f64 * 3.)
                    .expect("variant")
                    .0,
                "Fastener",
            );
            let root = assembly.root_key();
            place(
                &mut assembly,
                root,
                key,
                "Fastener",
                Isometry3::translation(i as f64 * 100., 0., 0.),
            );
        }
        Snapshot::new(
            assembly,
            Manifest {
                id: SnapshotId {
                    sha256: [digest; 32],
                    reader_version: 1,
                    tolerance_bits: None,
                },
                definition_names: vec![NameOrigin::Explicit; VARIANTS],
                node_names: vec![],
                warnings: vec![],
                incomplete: false,
            },
        )
        .expect("common-name variants")
    };
    let old = make(0);
    let new = make(1);
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_geometry_groups: 2,
            ..GeometryOptions::default()
        },
    )
    .expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("bounded common names");
    assert_eq!(report.effective.summary.continued, VARIANTS);
    assert!(
        report
            .effective
            .definitions
            .iter()
            .all(|row| row.old == [definition(&old, row.new.ordinal)])
    );
    assert!(report.work.part_pairs <= VARIANTS * 4);
    assert!(
        report
            .retrieval
            .iter()
            .all(|row| row.name_group_counts == [VARIANTS * 2, (VARIANTS - 2) * 2])
    );
    assert!(report.work.retrieval_limited);
    assert!(!report.work.classifications_limited);
}

#[test]
fn complete_reference_retrieval_clears_recovered_group_deferrals() {
    let old = box_snapshot(0, &[(2., 3., 4.); 12]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            exhaustive_pair_limit: 12,
            max_group_members: 2,
            ..GeometryOptions::default()
        },
    )
    .expect("small reference fixture");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("complete reference");
    assert_eq!(report.work.definition_pairs, 12);
    assert!(!report.work.retrieval_limited);
    assert!(report.deferred_candidates.is_empty());
    assert_eq!(report.deferred_candidate_details_omitted, 0);
}

#[test]
fn pair_truncation_names_the_pair_option_and_clears_when_raised() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(&old, &new, vec![]);
    let constraints = input.validate(&old, &new).expect("empty corrections");
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let mut geometry = matcher.geometry(&input).expect("geometry");
    let comparison = geometry.pairs[0]
        .comparison
        .as_mut()
        .expect("pair compared");
    comparison.work.pairs_limited = true;
    let limited = crate::report::outcome(
        &old,
        &new,
        &geometry,
        &constraints,
        ReportOptions::default(),
        false,
        &mut 1000,
    )
    .expect("limited outcome");
    assert!(
        limited.definitions[0]
            .truncated_by
            .contains("configuration.pair.max_pairs (--pair-options)")
    );
    assert!(!geometry.work.context_limited);

    geometry.pairs[0]
        .comparison
        .as_mut()
        .expect("pair compared")
        .work
        .pairs_limited = false;
    let complete = crate::report::outcome(
        &old,
        &new,
        &geometry,
        &constraints,
        ReportOptions::default(),
        false,
        &mut 1000,
    )
    .expect("complete outcome");
    assert!(
        !complete.definitions[0]
            .truncated_by
            .contains("configuration.pair.max_pairs (--pair-options)")
    );
}

#[test]
fn missing_comparison_names_classification_budget_without_retrieval_truncation() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let input = corrections(&old, &new, vec![]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let mut geometry = matcher.geometry(&input).expect("geometry");
    assert!(!geometry.retrieval[0].limited);
    geometry.pairs[0].comparison = None;
    geometry.work.classifications_limited = true;
    let limited = crate::report::outcome(
        &old,
        &new,
        &geometry,
        &geometry.constraints,
        ReportOptions::default(),
        false,
        &mut 1000,
    )
    .expect("limited outcome");
    assert!(
        limited.definitions[0]
            .reasons
            .contains(&ReviewReason::TruncatedSearch)
    );
    assert_eq!(
        limited.definitions[0].truncated_by,
        ["configuration.max_classifications (--max-classifications)"].into()
    );

    geometry.work.classifications_limited = false;
    let complete = crate::report::outcome(
        &old,
        &new,
        &geometry,
        &geometry.constraints,
        ReportOptions::default(),
        false,
        &mut 1000,
    )
    .expect("unlimited outcome");
    assert!(complete.definitions[0].truncated_by.is_empty());
}

#[test]
fn indexed_context_does_not_exhaust_the_budget_when_it_skips_distant_occurrences() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("part").0);
    let old = placed_snapshot(
        0,
        &[(
            part.clone(),
            vec![Isometry3::translation(10., 0., 0.), Isometry3::IDENTITY],
        )],
    );
    let new = placed_snapshot(1, &[(part, vec![Isometry3::IDENTITY])]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .geometry(&corrections(&old, &new, vec![]))
        .expect("indexed context");
    let context = report.pairs[0].context.as_ref().expect("selected context");
    assert_eq!(context.occurrences, [1, 0]);
    assert_eq!(context.evidence[0], Evidence::Available(1.));
    assert!(!context.limited);
    assert!(report.work.context_checks < GeometryOptions::default().max_context_checks);
    assert!(!report.work.context_limited);
}

#[test]
fn changed_node_depth_preserves_matching_and_unrelated_corrections_stay_local() {
    use golf_spaces::Isometry3;
    let parts = [(2., 3., 4.), (11., 13., 17.)]
        .map(|(x, y, z)| Arc::new(golf_ops::cuboid(x, y, z).expect("part").0));
    let old = placed_snapshot(
        0,
        &parts
            .iter()
            .map(|part| (part.clone(), vec![Isometry3::IDENTITY]))
            .collect::<Vec<_>>(),
    );
    let mut assembly = Assembly::new();
    let root = assembly.root_key();
    assembly
        .set_node_metadata(
            root,
            "Assembly".into(),
            golf_spaces::typed::Isometry::identity(),
            None,
        )
        .expect("root metadata");
    let wrapper = assembly
        .add_node(
            root,
            "Inserted subassembly".into(),
            golf_spaces::typed::Isometry::identity(),
            None,
        )
        .expect("new group");
    for (_, part) in old.assembly().parts() {
        let key = assembly.store_part(part.clone()).expect("stored part");
        place(
            &mut assembly,
            wrapper,
            key,
            part.name().expect("named part"),
            Isometry3::IDENTITY,
        );
    }
    let mut manifest = old.manifest().clone();
    manifest.id.sha256 = [1; 32];
    manifest.node_names = vec![
        (vec![], NameOrigin::Explicit),
        (vec![0], NameOrigin::Explicit),
        (vec![0, 0], NameOrigin::Inherited),
        (vec![0, 1], NameOrigin::Inherited),
    ];
    let new = Snapshot::new(assembly, manifest).expect("nested revision");
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let baseline = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("nested automatic report");
    assert_eq!(baseline.effective.summary.continued, 2);
    assert_eq!(baseline.occurrences[0][0].path, vec![0]);
    assert_eq!(baseline.occurrences[1][0].path, vec![0, 0]);
    assert!(
        baseline
            .effective
            .occurrences
            .iter()
            .all(|row| row.old == [occurrence(&old, row.new.ordinal)])
    );
    let corrected = matcher
        .report(
            &corrections(
                &old,
                &new,
                vec![Correction::MatchOccurrence {
                    old: occurrence(&old, 0),
                    new: occurrence(&new, 0),
                }],
            ),
            ReportOptions::default(),
        )
        .expect("one component corrected");
    assert!(corrected.effective.occurrences[0].clarified);
    assert_eq!(
        serde_json::to_value(&baseline.effective.definitions[1]).expect("definition json"),
        serde_json::to_value(&corrected.effective.definitions[1]).expect("corrected json")
    );
    assert_eq!(
        serde_json::to_value(&baseline.effective.occurrences[1]).expect("occurrence json"),
        serde_json::to_value(&corrected.effective.occurrences[1]).expect("corrected json")
    );
}

#[test]
fn rejected_pair_does_not_keep_deferred_identity_uncertainty() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_part_pairs: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("zero comparison limit");
    let report = matcher
        .report(
            &corrections(
                &old,
                &new,
                vec![Correction::RejectPair {
                    old: definition(&old, 0),
                    new: definition(&new, 0),
                }],
            ),
            ReportOptions::default(),
        )
        .expect("pair rejection");
    assert_eq!(
        report.automatic.definitions[0].status,
        DefinitionStatus::Continued
    );
    assert!(report.automatic.definitions[0].provisional);
    assert_eq!(
        report.effective.definitions[0].status,
        DefinitionStatus::New
    );
    assert!(!report.effective.definitions[0].provisional);
    assert!(
        !report.effective.definitions[0]
            .reasons
            .contains(&ReviewReason::TruncatedSearch)
    );
    assert!(!report.effective.removed[0].provisional);
}

#[test]
fn occurrence_merge_does_not_authorize_definition_merge_claims() {
    let old = snapshot(0, 2, 2);
    let new = snapshot(1, 1, 2);
    let input = corrections(
        &old,
        &new,
        vec![
            Correction::MatchDefinition {
                old: definition(&old, 0),
                new: definition(&new, 0),
            },
            Correction::MatchDefinition {
                old: definition(&old, 1),
                new: definition(&new, 0),
            },
            Correction::Merge {
                old: vec![occurrence(&old, 0), occurrence(&old, 2)],
                new: occurrence(&new, 0),
            },
        ],
    );
    assert!(matches!(
        input.validate(&old, &new),
        Err(ConstraintError::Conflict { .. })
    ));
}

#[test]
fn occurrence_nomination_does_not_bypass_definition_admission() {
    let old = snapshot(0, 2, 2);
    let new = snapshot(1, 1, 2);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(
            &corrections(
                &old,
                &new,
                vec![
                    Correction::RejectPair {
                        old: definition(&old, 0),
                        new: definition(&new, 0),
                    },
                    Correction::MatchOccurrence {
                        old: occurrence(&old, 2),
                        new: occurrence(&new, 0),
                    },
                ],
            ),
            ReportOptions::default(),
        )
        .expect("local occurrence clarification");
    assert_eq!(
        report.effective.definitions[0].status,
        DefinitionStatus::Unresolved
    );
    assert!(report.effective.definitions[0].old.is_empty());
    assert!(!report.effective.definitions[0].clarified);
    assert_eq!(
        report.effective.occurrences[0].old,
        vec![occurrence(&old, 2)]
    );
    assert!(report.effective.occurrences[0].clarified);
    assert!(report.effective.occurrences[1].old.is_empty());
}

#[test]
fn occurrence_group_check_limit_is_named_on_member_decisions() {
    let old = snapshot(0, 1, 1);
    let new = snapshot(1, 1, 2);
    let input = corrections(
        &old,
        &new,
        vec![Correction::Split {
            old: occurrence(&old, 0),
            new: vec![occurrence(&new, 0), occurrence(&new, 1)],
        }],
    );
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_group_checks: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("group limit matcher");
    let report = matcher
        .report(&input, ReportOptions::default())
        .expect("limited occurrence group");
    assert_eq!(
        report.effective.occurrences[0].truncated_by,
        ["configuration.max_group_checks (--max-group-checks)"].into()
    );
    assert_eq!(
        report.effective.occurrences[1].truncated_by,
        ["configuration.max_group_checks (--max-group-checks)"].into()
    );
}

#[test]
fn occurrence_split_geometry_conflicts_are_in_the_review_queue() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let old = placed_snapshot(0, &[(part.clone(), vec![Isometry3::IDENTITY])]);
    let new = placed_snapshot(1, &[(part, vec![Isometry3::IDENTITY, Isometry3::IDENTITY])]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(
            &corrections(
                &old,
                &new,
                vec![Correction::Split {
                    old: occurrence(&old, 0),
                    new: vec![occurrence(&new, 0), occurrence(&new, 1)],
                }],
            ),
            ReportOptions::default(),
        )
        .expect("declared occurrence split");
    let group = report
        .effective
        .groups
        .iter()
        .find(|group| group.clarified)
        .expect("declared group");
    assert_eq!(group.finding, GroupFinding::OverlappingCopiesOrVariants);
    assert!(
        report
            .effective
            .occurrences
            .iter()
            .all(|row| row.reasons.contains(&ReviewReason::GroupGeometryConflict))
    );
    for ordinal in 0..2 {
        assert!(
            report
                .effective
                .review
                .iter()
                .any(|item| item.entity == occurrence(&new, ordinal)
                    && item.reasons.contains(&ReviewReason::GroupGeometryConflict))
        );
    }
}

#[test]
fn removed_unsupported_definition_does_not_hide_a_new_part() {
    use golf_spaces::Isometry3;
    let old = placed_snapshot(
        0,
        &[
            (Arc::new(point()), vec![Isometry3::IDENTITY]),
            (
                Arc::new(golf_ops::cuboid(11., 13., 17.).expect("old box").0),
                vec![Isometry3::IDENTITY],
            ),
        ],
    );
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(
            &corrections(
                &old,
                &new,
                vec![Correction::MarkRemoved {
                    old: definition(&old, 0),
                }],
            ),
            ReportOptions::default(),
        )
        .expect("unsupported old definition removed");
    assert_eq!(
        report.effective.definitions[0].status,
        DefinitionStatus::New
    );
    assert!(!report.effective.definitions[0].provisional);
    assert!(report.effective.removed.iter().all(|row| !row.provisional));
}

#[test]
fn clarified_new_geometry_does_not_make_other_removals_provisional() {
    let old = box_snapshot(0, &[(2., 3., 4.)]);
    let new = snapshot(1, 1, 1);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(
            &corrections(
                &old,
                &new,
                vec![Correction::MarkNew {
                    new: definition(&new, 0),
                }],
            ),
            ReportOptions::default(),
        )
        .expect("new part clarified");
    assert_eq!(
        report.effective.definitions[0].status,
        DefinitionStatus::New
    );
    assert!(
        report.effective.definitions[0]
            .reasons
            .contains(&ReviewReason::GeometryUnavailable)
    );
    assert!(!report.effective.removed[0].provisional);
}

#[test]
fn definition_choice_uncertainty_reaches_automatic_occurrences() {
    let part = Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0);
    let make = |digest, count| {
        let mut assembly = Assembly::new();
        (0..count).for_each(|_| {
            let key = store(
                &mut assembly,
                part.fork().expect("fixture version").0,
                "Fastener",
            );
            let root = assembly.root_key();
            place(
                &mut assembly,
                root,
                key,
                "copy",
                golf_spaces::Isometry3::IDENTITY,
            );
        });
        Snapshot::new(
            assembly,
            Manifest {
                id: SnapshotId {
                    sha256: [digest; 32],
                    reader_version: 1,
                    tolerance_bits: None,
                },
                definition_names: vec![NameOrigin::Explicit; count],
                node_names: vec![],
                warnings: vec![],
                incomplete: false,
            },
        )
        .expect("ambiguous named copies")
    };
    let old = make(0, 2);
    let new = make(1, 1);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("ambiguous identity report");
    assert!(
        report.effective.definitions[0]
            .reasons
            .contains(&ReviewReason::CloseAlternative)
    );
    assert!(
        report.effective.occurrences[0]
            .reasons
            .contains(&ReviewReason::CloseAlternative)
    );
    assert!(report.effective.occurrences[0].provisional);
}

#[test]
fn clarified_occurrence_geometry_does_not_taint_other_removals() {
    let old = snapshot(0, 2, 1);
    let new = snapshot(1, 1, 1);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(
            &corrections(
                &old,
                &new,
                vec![Correction::MatchOccurrence {
                    old: occurrence(&old, 0),
                    new: occurrence(&new, 0),
                }],
            ),
            ReportOptions::default(),
        )
        .expect("physical identity clarified");
    assert!(report.effective.occurrences[0].clarified);
    assert!(
        report.effective.occurrences[0]
            .reasons
            .contains(&ReviewReason::GeometryIncomplete)
    );
    assert_eq!(report.effective.removed_occurrences.len(), 1);
    assert_eq!(
        report.effective.removed_occurrences[0].old,
        occurrence(&old, 1)
    );
    assert!(!report.effective.removed_occurrences[0].provisional);
}

#[test]
fn reused_local_frames_cannot_overflow_world_placement() {
    use golf_spaces::Isometry3;
    let part = Arc::new(golf_ops::sphere(2.).expect("edge-free sphere").0);
    let shift = Isometry3::translation(f64::MAX, 0., 0.);
    let part = placed(&part, &shift);
    let body = part.bodies().next().expect("sphere").0;
    let mut assembly = Assembly::new();
    let key = assembly.store_part(part).expect("finite definition");
    let error = assembly
        .place_body(
            assembly.root_key(),
            PlacedBody {
                part: key,
                owner: golf_core::part::Owner::Body(body),
                placement: golf_core::part::Placement::from_raw(shift).expect("finite leaf"),
                name: String::new(),
                colour: None,
            },
        )
        .expect_err("the two translations overflow");
    assert!(
        matches!(error, golf_core::part::AssemblyError::PlacementOverflow(path) if path == vec![0])
    );
    assert!(assembly.body_instances().is_empty());
}

#[test]
fn full_coverage_with_regrouped_faces_is_not_a_definite_edit() {
    use golf_spaces::Isometry3;
    let mut part = golf_ops::cuboid(2., 3., 4.).expect("box").0;
    let faces = part
        .faces()
        .map(|(_, face)| face.clone())
        .collect::<Vec<_>>();
    part.edit(|operation| -> Result<_, golf_core::part::OperationError> {
        let mut batch = operation.batch()?;
        let mut vertices = std::collections::BTreeMap::new();
        let mut edges = std::collections::BTreeMap::new();
        let mut copies = Vec::new();
        for face in faces {
            let mut loops = Vec::new();
            for wire in face.loops() {
                let mut copy = Vec::new();
                for coedge in wire {
                    let edge = &coedge.edge;
                    let new_edge = match edges.entry(edge.key) {
                        std::collections::btree_map::Entry::Occupied(slot) => *slot.get(),
                        std::collections::btree_map::Entry::Vacant(slot) => {
                            let mut end =
                                |index: usize| -> Result<_, golf_core::part::OperationError> {
                                    let vertex = &edge.ends[index];
                                    Ok(match vertices.entry(vertex.key) {
                                        std::collections::btree_map::Entry::Occupied(slot) => {
                                            *slot.get()
                                        }
                                        std::collections::btree_map::Entry::Vacant(slot) => *slot
                                            .insert(batch.add_vertex(
                                                vertex.point_local,
                                                vertex.tolerance,
                                            )?),
                                    })
                                };
                            let ends = [end(0)?, end(1)?];
                            let curve = batch.curve(edge.curve.key)?;
                            *slot.insert(batch.add_edge(
                                curve,
                                edge.placement_local,
                                edge.range,
                                ends,
                                edge.tolerance,
                            )?)
                        }
                    };
                    copy.push(coedge.clone().with_edge(new_edge));
                }
                loops.push(copy);
            }
            copies.push(batch.add_placed_face(
                &face.owned_surface_local(),
                face.same_sense(),
                loops,
                face.tolerance(),
            )?);
        }
        let shell = batch.add_shell(copies)?;
        batch.add_body(shell, Vec::new(), None)?;
        batch.materialize()?;
        Ok(())
    })
    .expect("coincident surface-model face");
    let part = std::sync::Arc::new(part);
    let old = placed_snapshot(0, &[(part.clone(), vec![Isometry3::IDENTITY])]);
    let new = placed_snapshot(
        1,
        &[(
            part.fork().expect("independent revision snapshot").0.into(),
            vec![Isometry3::IDENTITY],
        )],
    );
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_reuse_checks: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("independent geometry classification");
    let report = matcher
        .report(&corrections(&old, &new, vec![]), ReportOptions::default())
        .expect("regrouped face report");
    let candidate = &report.effective.candidates[0];
    let coverage = candidate.coverage.expect("verified coverage");
    assert_eq!(
        coverage,
        [Counts {
            vertices: [16, 16],
            whole_edges: [24, 24],
            partial_edges: 0,
            faces: [12, 12]
        }; 2]
    );
    assert!(!candidate.exact_geometry);
    assert_eq!(candidate.geometry, GeometryChange::Ambiguous);
    assert!(candidate.reasons.contains(&ReviewReason::GeometryAmbiguous));
    // Each occurrence contains just one box. Its body matches completely.
    for occurrence in &report.effective.occurrences {
        assert_eq!(occurrence.mappings[0].geometry, GeometryChange::Unchanged);
    }
    assert!(report.effective.definitions[0].provisional);
    assert!(
        report
            .effective
            .review
            .iter()
            .any(|item| item.entity == definition(&new, 0))
    );
}

#[test]
fn clarified_definition_geometry_does_not_taint_other_occurrence_removals() {
    let old = snapshot(0, 2, 1);
    let new = snapshot(1, 1, 1);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let report = matcher
        .report(
            &corrections(
                &old,
                &new,
                vec![Correction::MatchDefinition {
                    old: definition(&old, 0),
                    new: definition(&new, 0),
                }],
            ),
            ReportOptions::default(),
        )
        .expect("definition identity clarified");
    assert!(
        report.effective.occurrences[0]
            .reasons
            .contains(&ReviewReason::GeometryIncomplete)
    );
    assert_eq!(report.effective.removed_occurrences.len(), 1);
    assert_eq!(
        report.effective.removed_occurrences[0].old,
        occurrence(&old, 1)
    );
    assert!(!report.effective.removed_occurrences[0].provisional);
}

#[test]
fn assembly_reports_of_a_snapshot_agree_after_its_source_is_edited() {
    let mut part = golf_ops::cuboid(2., 3., 4.).expect("fixture box").0;
    let old = placed_snapshot(
        0,
        &[(
            Arc::new(part.snapshot().expect("complete part snapshot")),
            vec![golf_spaces::Isometry3::IDENTITY],
        )],
    );
    let new = box_snapshot(1, &[(2., 3., 4.)]);
    let mut matcher = AssemblyMatcher::new(
        &old,
        &new,
        GeometryOptions {
            max_reuse_checks: 0,
            ..GeometryOptions::default()
        },
    )
    .expect("independent revisions compare");
    let constraints = corrections(&old, &new, vec![]);
    let before = matcher
        .report(&constraints, ReportOptions::default())
        .expect("the idle report completes");
    part.edit(|op| op.move_by(&golf_spaces::Isometry3::translation(9., 0., 0.)))
        .expect("the source moves after the first report");
    let after = matcher
        .report(&constraints, ReportOptions::default())
        .expect("read the source snapshot after the edit");
    assert_eq!(before.logical(), after.logical());
}

fn placed(
    source: &golf_core::part::Part,
    at: &golf_spaces::Isometry3,
) -> std::sync::Arc<golf_core::part::Part> {
    let mut part = source.fork().expect("fork fixture").0;
    part.edit(|op| op.move_by(at)).expect("rigid placement");
    std::sync::Arc::new(part)
}

/// A snapshot that places each owner of `part` once, in key order or in reverse.
fn owners_placed(part: &Arc<golf_core::part::Part>, reverse: bool) -> Snapshot {
    let mut assembly = Assembly::new();
    let stored = assembly.store_part(part.clone()).expect("complete part");
    let mut owners = part.owners().collect::<Vec<_>>();
    if reverse {
        owners.reverse();
    }
    for owner in owners {
        assembly
            .place_body(
                assembly.root_key(),
                golf_core::part::PlacedBody {
                    part: stored,
                    owner,
                    name: "box".into(),
                    colour: None,
                    placement: golf_spaces::typed::Isometry::identity(),
                },
            )
            .expect("placed body, sheet or wireframe");
    }
    Snapshot::new(
        assembly,
        Manifest {
            id: SnapshotId {
                sha256: [u8::from(reverse); 32],
                reader_version: 2,
                tolerance_bits: None,
            },
            warnings: Vec::new(),
            incomplete: false,
            definition_names: vec![NameOrigin::Explicit],
            node_names: Vec::new(),
        },
    )
    .expect("a snapshot of the part's owners")
}

/// An occurrence's old occurrences, geometry change and face coverage.
type Matched = (Vec<EntityRef>, GeometryChange, Option<[usize; 2]>);

/// The snapshot placing `part`'s owners in key order, and how each occurrence of one placing them
/// in reverse is matched.
fn matched_in_reverse(part: golf_core::part::Part) -> (Snapshot, Vec<Matched>) {
    let part = Arc::new(part);
    let old = owners_placed(&part, false);
    let new = owners_placed(&part, true);
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let matches = corrections(
        &old,
        &new,
        vec![Correction::MatchDefinition {
            old: definition(&old, 0),
            new: definition(&new, 0),
        }],
    );
    let report = matcher
        .report(&matches, ReportOptions::default())
        .expect("report");
    let matched = report
        .effective
        .occurrences
        .iter()
        .map(|decision| {
            let mapping = &decision.mappings[0];
            (
                decision.old.clone(),
                mapping.geometry,
                mapping.coverage.map(|coverage| coverage[0].faces),
            )
        })
        .collect();
    (old, matched)
}

/// Two boxes fused into one part's two bodies.
fn two_boxes() -> golf_core::part::Part {
    let mut compound = golf_ops::cuboid(2., 3., 4.).expect("box").0;
    let mut other = golf_ops::cuboid(4., 5., 6.).expect("larger box").0;
    other
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(12., 0., 0.)))
        .expect("move");
    golf_ops::boolean(&mut compound, &other, golf_ops::BooleanOp::Fuse).expect("two bodies");
    compound
}

#[test]
fn a_placed_sheet_is_matched_by_its_own_faces_beside_a_body() {
    let mut compound = two_boxes();
    let larger = compound
        .bodies()
        .map(|(key, _)| key)
        .nth(1)
        .expect("the second box");
    golf_ops::into_sheet(&mut compound, larger).expect("the larger box as a sheet");
    let (old, matched) = matched_in_reverse(compound);
    assert_eq!(
        matched,
        [1, 0].map(|i| (
            vec![occurrence(&old, i)],
            GeometryChange::Unchanged,
            Some([6, 6])
        ))
    );
}

#[test]
fn a_placed_open_sheet_and_wireframe_are_matched_by_their_own_records() {
    use golf_core::part::Owner;
    let mut compound = two_boxes();
    let faces = compound
        .bodies()
        .map(|(key, _)| {
            let shells = compound.owner_shells(Owner::Body(key)).expect("its shells");
            compound
                .shell(shells[0])
                .expect("its bounding shell")
                .face_keys()
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    // All of the first box's faces and five of the second's: a closed sheet and an open one.
    let chosen = [&faces[0][..], &faces[1][..5]].concat();
    compound
        .edit(|op| golf_ops::apply_sheets_from_faces(op, &chosen))
        .expect("a closed and an open sheet");
    compound
        .edit(|op| -> Result<(), golf_core::part::OperationError> {
            let mut batch = op.batch()?;
            let point = batch.add_vertex(
                golf_spaces::Point3::new(30., 0., 0.),
                golf_core::part::BASE_TOLERANCE,
            )?;
            let shell = batch.add_shell_contents(golf_core::part::ShellContents::Point(point))?;
            batch.add_wireframe(shell, None)?;
            batch.materialize()?;
            Ok(())
        })
        .expect("a point wireframe");
    assert_eq!(
        compound
            .owners()
            .map(|owner| owner.body().is_some())
            .collect::<Vec<_>>(),
        [false; 3]
    );
    let (old, matched) = matched_in_reverse(compound);
    assert_eq!(
        matched,
        [(2, [0, 0]), (1, [5, 5]), (0, [6, 6])].map(|(i, faces)| (
            vec![occurrence(&old, i)],
            GeometryChange::Unchanged,
            Some(faces)
        ))
    );
}

#[test]
fn matching_uses_the_placed_body_and_keeps_unplaced_definitions() {
    let mut compound = golf_ops::cuboid(2., 3., 4.).expect("box").0;
    let mut other = golf_ops::cuboid(4., 5., 6.).expect("larger box").0;
    other
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(12., 0., 0.)))
        .expect("move");
    golf_ops::boolean(&mut compound, &other, golf_ops::BooleanOp::Fuse).expect("two bodies");
    let compound = Arc::new(compound);
    let hidden = Arc::new(golf_ops::sphere(1.).expect("hidden sphere").0);
    let version = |reverse| {
        let mut assembly = Assembly::new();
        let part = assembly
            .store_part(compound.clone())
            .expect("complete part");
        assembly
            .store_part(hidden.clone())
            .expect("unplaced definition");
        let mut bodies = compound.bodies().map(|(key, _)| key).collect::<Vec<_>>();
        assert_eq!(bodies.len(), 2);
        if reverse {
            bodies.reverse();
        }
        for body in bodies {
            assembly
                .place_body(
                    assembly.root_key(),
                    golf_core::part::PlacedBody {
                        part,
                        owner: golf_core::part::Owner::Body(body),
                        name: "box".into(),
                        colour: None,
                        placement: golf_spaces::typed::Isometry::identity(),
                    },
                )
                .expect("placed body");
        }
        Snapshot::new(
            assembly,
            Manifest {
                id: SnapshotId {
                    sha256: [u8::from(reverse); 32],
                    reader_version: 2,
                    tolerance_bits: None,
                },
                warnings: Vec::new(),
                incomplete: false,
                definition_names: vec![NameOrigin::Explicit; 2],
                node_names: Vec::new(),
            },
        )
        .expect("snapshot")
    };
    let old = version(false);
    let new = version(true);
    assert_eq!(old.definitions().count(), 2);
    assert_eq!(old.occurrences().len(), 2);
    assert!(old.definition_occurrences(1).is_empty());
    let mut matcher =
        AssemblyMatcher::new(&old, &new, GeometryOptions::default()).expect("matcher");
    let matches = corrections(
        &old,
        &new,
        vec![Correction::MatchDefinition {
            old: definition(&old, 0),
            new: definition(&new, 0),
        }],
    );
    let report = matcher
        .report(&matches, ReportOptions::default())
        .expect("report");
    for (index, decision) in report.effective.occurrences.iter().enumerate() {
        assert_eq!(decision.old, vec![occurrence(&old, 1 - index)]);
        assert_eq!(decision.mappings[0].geometry, GeometryChange::Unchanged);
        assert_eq!(
            decision.mappings[0].coverage.expect("one box")[0].faces,
            [6, 6]
        );
    }
}

#[test]
fn a_weaker_vertex_match_is_not_an_alternative_assembly_frame() {
    let part = golf_ops::cuboid(2., 3., 4.).expect("box").0;
    let matcher = golf_ops::PartMatcher::new(&part);
    let mut comparison = matcher
        .compare(&matcher, Default::default())
        .expect("box matches itself");
    let mut weaker = comparison.alignments[0].clone();
    weaker.coverage[0].vertices.matched -= 1;
    comparison.alignments.truncate(1);
    let mut baseline = comparison.alignments[0].clone();
    assert!(!crate::occurrences::consistent(&weaker, &baseline));
    baseline.underconstrained = true;
    assert!(crate::occurrences::consistent(&weaker, &baseline));
    comparison.alignments.push(weaker);
    assert!(!comparison.tied());
    assert_eq!(crate::geometry::tied_alignments(&comparison).count(), 1);
}
