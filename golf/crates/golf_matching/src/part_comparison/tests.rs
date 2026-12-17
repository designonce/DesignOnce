/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::part::OccurrenceId;
use golf_core::part::OccurrenceRef;
use golf_core::part::Part;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;

use super::*;
use crate::ImportEvidence;
use crate::InputOccurrence;

fn pose(translation: [f64; 3], angle: f64) -> Rigid<Isometry3> {
    Rigid::new(Isometry3::from_parts(
        Vector3::from_array(translation),
        Rotation3::from_axis_angle(Vector3::Z, angle),
    ))
    .expect("test poses are rigid")
}

fn at(x: f64) -> Rigid<Isometry3> {
    pose([x, 0., 0.], 0.)
}

fn motor() -> Arc<Part> {
    Arc::new(golf_ops::cuboid(2., 3., 4.).expect("box").0)
}

fn plate() -> Arc<Part> {
    Arc::new(golf_ops::cuboid(20., 1., 7.).expect("plate").0)
}

/// An assembly of `parts`, with one occurrence per (part index, world pose).
fn assembly(parts: Vec<Arc<Part>>, uses: &[(usize, Rigid<Isometry3>)]) -> ComparedAssembly {
    let root = OccurrenceId::new();
    ComparedAssembly {
        root,
        parts,
        occurrences: uses
            .iter()
            .enumerate()
            .map(|(i, &(part, world))| InputOccurrence {
                reference: OccurrenceRef {
                    root,
                    path: vec![OccurrenceId::new()],
                },
                part,
                owners: None,
                world,
                name: format!("use {i}"),
                path_names: Vec::new(),
            })
            .collect(),
        import: None,
    }
}

fn request(automatic: bool) -> CompareRequest {
    CompareRequest {
        assignments: Vec::new(),
        frame: FrameRequest::Identity,
        automatic,
        options: DefinitionOptions::default(),
    }
}

fn reference(assembly: &ComparedAssembly, occurrence: usize) -> OccurrenceRef {
    assembly.occurrences[occurrence].reference.clone()
}

/// A placement record as (before occurrences, after occurrences, statuses, assigned), with
/// occurrences as ordinals.
type Row = (Vec<usize>, Vec<usize>, Vec<PlacementStatus>, bool);

fn rows(before: &ComparedAssembly, after: &ComparedAssembly, result: &PartMatches) -> Vec<Row> {
    let ordinal = |assembly: &ComparedAssembly, r: &OccurrenceRef| {
        assembly
            .occurrences
            .iter()
            .position(|o| &o.reference == r)
            .expect("records refer to compared occurrences")
    };
    let mut rows = result
        .placements
        .iter()
        .map(|p| {
            (
                p.before.iter().map(|r| ordinal(before, r)).collect(),
                p.after.iter().map(|r| ordinal(after, r)).collect(),
                p.statuses.clone(),
                p.assigned,
            )
        })
        .collect::<Vec<_>>();
    rows.sort_by(|a: &Row, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    rows
}

use PlacementStatus::Added;
use PlacementStatus::Modified;
use PlacementStatus::Moved;
use PlacementStatus::Removed;
use PlacementStatus::Uncertain;
use PlacementStatus::Unchanged;

fn six_motors() -> [(usize, Rigid<Isometry3>); 6] {
    [0., 10., 20., 30., 40., 50.].map(|x| (0, at(x)))
}

#[test]
fn repeated_motors_reordered_with_one_moved() {
    let before = assembly(vec![motor()], &six_motors());
    let mut uses = six_motors();
    uses.reverse();
    uses[0].1 = pose([50., 4., 0.], 0.3);
    let after = assembly(vec![motor()], &uses);
    let result = compare_parts(&before, &after, &request(true)).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        vec![
            (vec![0], vec![5], vec![Unchanged], false),
            (vec![1], vec![4], vec![Unchanged], false),
            (vec![2], vec![3], vec![Unchanged], false),
            (vec![3], vec![2], vec![Unchanged], false),
            (vec![4], vec![1], vec![Unchanged], false),
            (vec![5], vec![0], vec![Moved], false),
        ]
    );
    assert_eq!(result.parts.len(), 1);
    assert_eq!(result.work.get("fits"), Some(1));
    assert!(result.complete);
    assert_eq!(result.frame.source, FrameSource::Identity);
}

#[test]
fn fewer_uses_report_a_removal_not_a_new_part() {
    let before = assembly(vec![motor()], &[(0, at(0.)), (0, at(10.)), (0, at(20.))]);
    let after = assembly(vec![motor()], &[(0, at(20.)), (0, at(0.))]);
    let result = compare_parts(&before, &after, &request(true)).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        vec![
            (vec![0], vec![1], vec![Unchanged], false),
            (vec![1], vec![], vec![Removed], false),
            (vec![2], vec![0], vec![Unchanged], false),
        ]
    );
    assert!(result.unmatched.is_empty());
}

#[test]
fn incomplete_import_makes_removals_uncertain() {
    let before = assembly(vec![motor()], &[(0, at(0.)), (0, at(10.))]);
    let mut after = assembly(vec![motor()], &[(0, at(0.))]);
    after.import = Some(ImportEvidence {
        repairs: 0,
        warnings: vec!["a product could not be read".to_owned()],
        complete: false,
        faces_skipped: 0,
    });
    let result = compare_parts(&before, &after, &request(true)).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        vec![
            (vec![0], vec![0], vec![Unchanged], false),
            (vec![1], vec![], vec![Removed, Uncertain], false),
        ]
    );
    assert!(!result.complete);
    assert_eq!(
        result.issues,
        vec![
            "after import: a product could not be read".to_owned(),
            "after import is incomplete".to_owned()
        ]
    );
}

#[test]
fn anchor_removes_a_rigid_displacement() {
    let offset = pose([100., 5., 0.], 0.4);
    let uses = [(0, at(0.)), (1, pose([30., 0., 0.], 0.2))];
    let before = assembly(vec![plate(), motor()], &uses);
    let displaced = uses.map(|(part, world)| (part, offset.compose(world).expect("finite")));
    let after = assembly(vec![plate(), motor()], &displaced);
    let by_default = compare_parts(&before, &after, &request(true)).expect("comparison");
    assert_eq!(
        rows(&before, &after, &by_default),
        vec![
            (vec![0], vec![0], vec![Moved], false),
            (vec![1], vec![1], vec![Moved], false),
        ]
    );
    assert_eq!(
        by_default.issues,
        vec![
            "every matched placement moved; the assembly origins or the poses of moving parts may \
             differ. For a different origin, supply a frame transform or an anchor pair; a \
             different pose needs no frame"
                .to_owned()
        ]
    );
    assert!(by_default.complete);
    let anchored = CompareRequest {
        frame: FrameRequest::Anchor {
            before: reference(&before, 0),
            after: reference(&after, 0),
            local: None,
        },
        ..request(true)
    };
    let result = compare_parts(&before, &after, &anchored).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        vec![
            (vec![0], vec![0], vec![Unchanged], true),
            (vec![1], vec![1], vec![Unchanged], false),
        ]
    );
    assert!(result.issues.is_empty());
    assert_eq!(
        result.frame.source.anchor(),
        Some((&reference(&before, 0), &reference(&after, 0)))
    );
    let explicit = CompareRequest {
        frame: FrameRequest::Transform(offset.inverse().expect("rigid")),
        ..request(true)
    };
    let result = compare_parts(&before, &after, &explicit).expect("comparison");
    assert_eq!(result.frame.source, FrameSource::Explicit);
    assert!(
        result
            .placements
            .iter()
            .all(|p| p.statuses == vec![Unchanged])
    );
}

#[test]
fn one_placement_override_leaves_five_ordinary_assignments() {
    let before = assembly(vec![motor()], &six_motors());
    let after = assembly(vec![motor()], &six_motors());
    let assigned = CompareRequest {
        assignments: vec![Assignment::Placements {
            before: reference(&before, 2),
            after: reference(&after, 4),
            local: None,
        }],
        ..request(true)
    };
    let result = compare_parts(&before, &after, &assigned).expect("comparison");
    let rows = rows(&before, &after, &result);
    assert_eq!(rows.iter().filter(|r| r.3).count(), 1);
    assert_eq!(rows.iter().filter(|r| !r.3).count(), 5);
    assert!(rows.contains(&(vec![2], vec![4], vec![Moved], true)));
}

#[test]
fn focused_comparison_leaves_other_uses_unexamined() {
    let before = assembly(
        vec![motor(), plate()],
        &[(0, at(0.)), (0, at(10.)), (1, at(50.))],
    );
    let after = assembly(
        vec![motor(), plate()],
        &[(0, at(0.)), (0, at(10.)), (1, at(50.))],
    );
    let focused = CompareRequest {
        assignments: vec![Assignment::Placements {
            before: reference(&before, 1),
            after: reference(&after, 1),
            local: None,
        }],
        ..request(false)
    };
    let result = compare_parts(&before, &after, &focused).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        vec![(vec![1], vec![1], vec![Unchanged], true)]
    );
    assert!(!result.automatic);
}

#[test]
fn placement_split_is_a_confirmed_group_without_fits() {
    let before = assembly(vec![plate()], &[(0, at(0.))]);
    let after = assembly(vec![motor()], &[(0, at(-5.)), (0, at(5.))]);
    let group_transform = at(-1.);
    let split = CompareRequest {
        assignments: vec![Assignment::SplitPlacement {
            before: reference(&before, 0),
            after: vec![reference(&after, 0), reference(&after, 1)],
            transform: Some(group_transform),
        }],
        ..request(false)
    };
    let result = compare_parts(&before, &after, &split).expect("comparison");
    assert_eq!(result.placements.len(), 1);
    let group = &result.placements[0];
    assert!(group.confirmed_group && group.assigned);
    assert_eq!(group.group_transform, Some(group_transform.into()));
    assert_eq!(result.work.get("fits"), Some(0));
}

#[test]
fn declared_additions_and_removals_of_placements() {
    let before = assembly(vec![motor()], &[(0, at(0.)), (0, at(10.))]);
    let after = assembly(vec![motor()], &[(0, at(0.)), (0, at(10.))]);
    let declared = CompareRequest {
        assignments: vec![
            Assignment::RemovedPlacement(reference(&before, 1)),
            Assignment::AddedPlacement(reference(&after, 0)),
        ],
        ..request(true)
    };
    let result = compare_parts(&before, &after, &declared).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        vec![
            (vec![], vec![0], vec![Added], true),
            (vec![0], vec![1], vec![Moved], false),
            (vec![1], vec![], vec![Removed], true),
        ]
    );
}

#[test]
fn conflicting_and_unknown_placements_are_invalid_before_fitting() {
    let before = assembly(vec![motor()], &[(0, at(0.)), (0, at(10.))]);
    let after = assembly(vec![motor()], &[(0, at(0.)), (0, at(10.))]);
    let conflict = CompareRequest {
        assignments: vec![
            Assignment::Placements {
                before: reference(&before, 0),
                after: reference(&after, 0),
                local: None,
            },
            Assignment::RemovedPlacement(reference(&before, 0)),
        ],
        ..request(true)
    };
    assert!(matches!(
        compare_parts(&before, &after, &conflict),
        Err(PartCompareError::Invalid(
            InvalidRequest::PlacementConflict { side: "before", .. }
        ))
    ));
    let unknown = CompareRequest {
        assignments: vec![Assignment::AddedPlacement(reference(&before, 0))],
        ..request(true)
    };
    assert!(matches!(
        compare_parts(&before, &after, &unknown),
        Err(PartCompareError::Invalid(
            InvalidRequest::UnknownOccurrence { side: "after", .. }
        ))
    ));
    let short_split = CompareRequest {
        assignments: vec![Assignment::SplitPlacement {
            before: reference(&before, 0),
            after: vec![reference(&after, 0)],
            transform: None,
        }],
        ..request(true)
    };
    assert!(matches!(
        compare_parts(&before, &after, &short_split),
        Err(PartCompareError::Invalid(InvalidRequest::GroupShape))
    ));
}

#[test]
fn result_round_trips_through_serde() {
    let before = assembly(vec![motor()], &[(0, at(0.)), (0, at(10.))]);
    let after = assembly(vec![motor()], &[(0, at(10.)), (0, at(3.))]);
    let result = compare_parts(&before, &after, &request(true)).expect("comparison");
    let text = serde_json::to_string(&result).expect("serialise");
    let back: PartMatches = serde_json::from_str(&text).expect("deserialise");
    assert_eq!(back, result);
}

fn ordinals(assembly: &ComparedAssembly, references: &[OccurrenceRef]) -> Vec<usize> {
    references
        .iter()
        .map(|r| {
            assembly
                .occurrences
                .iter()
                .position(|o| &o.reference == r)
                .expect("rows refer to compared occurrences")
        })
        .collect()
}

#[test]
fn a_placement_local_does_not_leak_to_other_copies() {
    let before = assembly(vec![motor()], &six_motors());
    let after = assembly(vec![motor()], &six_motors());
    for automatic in [true, false] {
        let assigned = CompareRequest {
            assignments: vec![Assignment::Placements {
                before: reference(&before, 2),
                after: reference(&after, 2),
                local: Some(at(1.)),
            }],
            ..request(automatic)
        };
        let result = compare_parts(&before, &after, &assigned).expect("comparison");
        let mut expected = vec![(vec![2], vec![2], vec![Moved, Modified], true)];
        if automatic {
            expected.extend([0, 1, 3, 4, 5].map(|i| (vec![i], vec![i], vec![Unchanged], false)));
            expected.sort_by(|a, b| a.0.cmp(&b.0));
        }
        assert_eq!(
            rows(&before, &after, &result),
            expected,
            "automatic {automatic}"
        );
        let placement_only = result
            .parts
            .iter()
            .find(|p| p.placement_only)
            .expect("a row for the explicit pair");
        assert_eq!(
            ordinals(&before, &placement_only.before_occurrences),
            vec![2]
        );
        assert_eq!(ordinals(&after, &placement_only.after_occurrences), vec![2]);
        let definition_rows = result
            .parts
            .iter()
            .filter(|p| !p.placement_only)
            .collect::<Vec<_>>();
        if automatic {
            assert_eq!(definition_rows.len(), 1);
            assert_eq!(
                ordinals(&before, &definition_rows[0].before_occurrences),
                vec![0, 1, 3, 4, 5]
            );
        } else {
            assert!(definition_rows.is_empty());
        }
        let explicit = result
            .placements
            .iter()
            .find(|p| p.assigned)
            .expect("the explicit pair");
        assert_eq!(
            result
                .parts
                .get(explicit.part.expect("linked"))
                .map(|p| p.placement_only),
            Some(true)
        );
    }
}

#[test]
fn a_second_explicit_pair_without_local_is_fitted_itself() {
    let before = assembly(vec![motor()], &six_motors());
    let after = assembly(vec![motor()], &six_motors());
    let assigned = CompareRequest {
        assignments: vec![
            Assignment::Placements {
                before: reference(&before, 0),
                after: reference(&after, 0),
                local: Some(at(1.)),
            },
            Assignment::Placements {
                before: reference(&before, 1),
                after: reference(&after, 1),
                local: None,
            },
        ],
        ..request(false)
    };
    let result = compare_parts(&before, &after, &assigned).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        vec![
            (vec![0], vec![0], vec![Moved, Modified], true),
            (vec![1], vec![1], vec![Unchanged], true),
        ]
    );
}

#[test]
fn a_focused_anchor_has_its_fit_and_movement() {
    let uses = [(0, at(0.)), (1, pose([30., 0., 0.], 0.2))];
    let before = assembly(vec![plate(), motor()], &uses);
    let offset = pose([100., 5., 0.], 0.4);
    let after = assembly(
        vec![plate(), motor()],
        &uses.map(|(part, world)| (part, offset.compose(world).expect("finite"))),
    );
    let anchored = CompareRequest {
        frame: FrameRequest::Anchor {
            before: reference(&before, 0),
            after: reference(&after, 0),
            local: None,
        },
        ..request(false)
    };
    let result = compare_parts(&before, &after, &anchored).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        vec![(vec![0], vec![0], vec![Unchanged], true)]
    );
    let anchor = &result.placements[0];
    assert!(anchor.local.is_some());
    assert_eq!(anchor.movement.map(|m| m.translation <= 1e-9), Some(true));
    assert_eq!(result.work.get("anchor_fits"), Some(1));
    assert_eq!(result.work.get("fits"), Some(1));
}

#[test]
fn an_automatic_anchor_is_fitted_once() {
    let uses = [(0, at(0.)), (1, pose([30., 0., 0.], 0.2))];
    let before = assembly(vec![plate(), motor()], &uses);
    let after = assembly(vec![plate(), motor()], &uses);
    let anchored = CompareRequest {
        frame: FrameRequest::Anchor {
            before: reference(&before, 0),
            after: reference(&after, 0),
            local: None,
        },
        ..request(true)
    };
    let result = compare_parts(&before, &after, &anchored).expect("comparison");
    assert_eq!(result.work.get("anchor_fits"), Some(1));
    assert_eq!(result.work.get("fits"), Some(2));
}

#[test]
fn anchor_locals_must_agree_with_assignments() {
    let uses = [(0, at(0.)), (1, at(30.))];
    let before = assembly(vec![plate(), motor()], &uses);
    let after = assembly(vec![plate(), motor()], &uses);
    let anchor = |local| FrameRequest::Anchor {
        before: reference(&before, 0),
        after: reference(&after, 0),
        local,
    };
    let placement_conflict = CompareRequest {
        assignments: vec![Assignment::Placements {
            before: reference(&before, 0),
            after: reference(&after, 0),
            local: Some(at(2.)),
        }],
        frame: anchor(Some(Rigid::IDENTITY)),
        ..request(true)
    };
    assert!(matches!(
        compare_parts(&before, &after, &placement_conflict),
        Err(PartCompareError::Invalid(
            InvalidRequest::AnchorLocalConflict
        ))
    ));
    let key = |part| DefinitionKey { part, owners: None };
    let removed = CompareRequest {
        assignments: vec![Assignment::RemovedPart(key(0))],
        frame: anchor(None),
        ..request(true)
    };
    assert!(matches!(
        compare_parts(&before, &after, &removed),
        Err(PartCompareError::Invalid(
            InvalidRequest::AnchorDefinitionConflict
        ))
    ));
    let other_pair = CompareRequest {
        assignments: vec![Assignment::Parts {
            before: key(0),
            after: key(1),
            local: None,
        }],
        frame: anchor(None),
        ..request(true)
    };
    assert!(matches!(
        compare_parts(&before, &after, &other_pair),
        Err(PartCompareError::Invalid(
            InvalidRequest::AnchorDefinitionConflict
        ))
    ));
}

#[test]
fn an_anchor_uses_its_part_pair_local_without_fitting() {
    // The after plate's local origin is 1 mm along x from the before plate's, and the part pair
    // says so; the assembly frames coincide.
    let local = at(1.);
    let before = assembly(vec![plate(), motor()], &[(0, at(0.)), (1, at(30.))]);
    let after = assembly(
        vec![plate(), motor()],
        &[(0, at(0.).compose(local).expect("finite")), (1, at(30.))],
    );
    let anchored = CompareRequest {
        assignments: vec![Assignment::Parts {
            before: DefinitionKey {
                part: 0,
                owners: None,
            },
            after: DefinitionKey {
                part: 0,
                owners: None,
            },
            local: Some(local),
        }],
        frame: FrameRequest::Anchor {
            before: reference(&before, 0),
            after: reference(&after, 0),
            local: None,
        },
        ..request(true)
    };
    let result = compare_parts(&before, &after, &anchored).expect("comparison");
    assert_eq!(result.work.get("anchor_fits"), Some(0));
    let frame = result.frame.transform.rigid().expect("rigid");
    assert!(frame.translation().length() <= 1e-12, "{frame:?}");
    assert!(
        rows(&before, &after, &result)
            .iter()
            .any(|r| r.0 == vec![1] && r.2 == vec![Unchanged])
    );
}

#[test]
fn an_unfinished_tie_assignment_confirms_no_absence() {
    // Two equal definitions on each side, 251 and 250 uses, unchanged: too many cells to assign.
    let uses = (0..501)
        .map(|i| (usize::from(i >= 251), at(f64::from(i) * 10.)))
        .collect::<Vec<_>>();
    let before = assembly(vec![motor(), motor()], &uses);
    let after = assembly(vec![motor(), motor()], &uses);
    let result = compare_parts(&before, &after, &request(true)).expect("comparison");
    assert_eq!(result.work.get("placement_limited_groups"), Some(1));
    assert!(
        result
            .unmatched
            .iter()
            .all(|u| u.kind != UnmatchedPartKind::ConfirmedAbsence),
        "{:?}",
        result.unmatched
    );
    assert!(
        result
            .placements
            .iter()
            .all(|p| p.statuses == vec![Uncertain])
    );
    assert!(!result.parts.is_empty());
    assert!(
        result
            .parts
            .iter()
            .all(|p| p.status == PartStatus::Uncertain)
    );
    assert!(!result.complete);
}

#[test]
fn a_finished_tie_assignment_confirms_surplus_definitions() {
    // Two equal definitions before, one after: the after uses pair with the nearer before uses.
    let before = assembly(vec![motor(), motor()], &[(0, at(0.)), (1, at(50.))]);
    let after = assembly(vec![motor()], &[(0, at(0.))]);
    let result = compare_parts(&before, &after, &request(true)).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        vec![
            (vec![0], vec![0], vec![Unchanged], false),
            (vec![1], vec![], vec![Removed], false),
        ]
    );
}

fn moved_part(part: &Part, by: Isometry3) -> Part {
    let (mut part, _) = part.fork().expect("fork fixture");
    part.edit(|op| op.move_by(&by)).expect("rigid fixture move");
    part
}

/// A round shaft fused with a box housing with a hole, turned about the shaft axis by `angle`.
/// The shaft's own fit leaves the turn free, so a fit of the part checks the shaft at the pose
/// the housing gives it.
fn shaft_and_housing(angle: f64) -> Arc<Part> {
    let hole = moved_part(
        &golf_ops::cylinder(2., 10.).expect("hole").0,
        Isometry3::translation(5., 6., -1.),
    );
    let mut housing = golf_ops::cuboid(20., 12., 8.).expect("housing").0;
    golf_ops::boolean(&mut housing, &hole, golf_ops::BooleanOp::Cut).expect("hole cut");
    let mut part = golf_ops::cylinder(2., 30.).expect("shaft").0;
    golf_ops::boolean(
        &mut part,
        &moved_part(&housing, Isometry3::translation(20., 0., 0.)),
        golf_ops::BooleanOp::Fuse,
    )
    .expect("shaft and housing");
    Arc::new(moved_part(
        &part,
        Isometry3::from_parts(Vector3::ZERO, Rotation3::from_axis_angle(Vector3::Z, angle)),
    ))
}

#[test]
fn the_anchor_shares_the_classification_budget() {
    let uses = [(0, at(0.)), (1, pose([30., 0., 0.], 0.2))];
    let before = assembly(vec![shaft_and_housing(0.), motor()], &uses);
    let after = assembly(vec![shaft_and_housing(0.4), motor()], &uses);
    let anchored = |max_classifications| CompareRequest {
        frame: FrameRequest::Anchor {
            before: reference(&before, 0),
            after: reference(&after, 0),
            local: None,
        },
        options: DefinitionOptions {
            max_classifications,
            ..DefinitionOptions::default()
        },
        ..request(true)
    };
    let unlimited = compare_parts(
        &before,
        &after,
        &anchored(DefinitionOptions::default().max_classifications),
    )
    .expect("comparison");
    let anchor = unlimited
        .work
        .get("anchor_classifications")
        .expect("counted");
    assert_eq!(anchor, 1);
    let capped = compare_parts(&before, &after, &anchored(1)).expect("comparison");
    assert_eq!(capped.work.get("classifications"), Some(1));
}

/// One equal cuboid definition per position.
fn equal_motors(xs: &[f64]) -> ComparedAssembly {
    let uses = xs
        .iter()
        .enumerate()
        .map(|(i, &x)| (i, at(x)))
        .collect::<Vec<_>>();
    assembly(xs.iter().map(|_| motor()).collect(), &uses)
}

#[test]
fn five_equal_definitions_in_reverse_order_are_unchanged() {
    let xs = [0., 50., 100., 150., 200.];
    let before = equal_motors(&xs);
    let mut reversed = xs;
    reversed.reverse();
    let after = equal_motors(&reversed);
    let result = compare_parts(&before, &after, &request(true)).expect("comparison");
    assert_eq!(
        rows(&before, &after, &result),
        (0..5)
            .map(|i| (vec![i], vec![4 - i], vec![Unchanged], false))
            .collect::<Vec<_>>()
    );
    assert!(result.complete, "{:?}", result.issues);
    assert!(result.unmatched.is_empty());
}

#[test]
fn a_spent_fit_budget_claims_no_change_on_a_reorder() {
    let before = equal_motors(&[0., 50.]);
    let after = equal_motors(&[50., 0.]);
    for max_fits in [1, 2] {
        let limited = CompareRequest {
            options: DefinitionOptions {
                max_fits,
                residual_search: false,
                ..DefinitionOptions::default()
            },
            ..request(true)
        };
        let result = compare_parts(&before, &after, &limited).expect("comparison");
        assert!(!result.complete, "max_fits {max_fits}");
        assert!(
            result.placements.iter().all(|p| {
                p.statuses.contains(&Uncertain)
                    && !p.statuses.contains(&Added)
                    && !p.statuses.contains(&Removed)
            }),
            "max_fits {max_fits}: {:?}",
            rows(&before, &after, &result)
        );
        assert!(
            result
                .unmatched
                .iter()
                .all(|u| u.kind != UnmatchedPartKind::ConfirmedAbsence),
            "max_fits {max_fits}: {:?}",
            result.unmatched
        );
    }
}
