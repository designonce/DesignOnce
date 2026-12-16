/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::part::OccurrenceId;
use golf_core::part::OccurrenceRef;
use golf_core::part::Owner;
use golf_core::part::Part;
use golf_ops::BooleanOp;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;

use super::residual::MAX_FRAME_USES_FOR_TESTS;
use super::*;
use crate::ComparedAssembly;
use crate::DefinitionKey;
use crate::ImportEvidence;
use crate::InputError;
use crate::InputOccurrence;

fn cuboid(x: f64, y: f64, z: f64) -> Part {
    golf_ops::cuboid(x, y, z).expect("positive box").0
}

fn moved(part: &Part, by: Isometry3) -> Part {
    let (mut part, _) = part.fork().expect("fork fixture");
    part.edit(|op| op.move_by(&by)).expect("rigid fixture move");
    part
}

fn cut(target: &Part, tool: &Part) -> Part {
    let (mut part, _) = target.fork().expect("fork fixture");
    golf_ops::boolean(&mut part, tool, BooleanOp::Cut).expect("fixture cut");
    part
}

fn fuse(target: &Part, tool: &Part) -> Part {
    let (mut part, _) = target.fork().expect("fork fixture");
    golf_ops::boolean(&mut part, tool, BooleanOp::Fuse).expect("fixture fuse");
    part
}

/// A 20 x 12 x 8 box with a vertical through hole, so it has vertices beyond its corners.
fn housing() -> Part {
    let hole = moved(
        &golf_ops::cylinder(2., 10.).expect("positive cylinder").0,
        Isometry3::translation(5., 6., -1.),
    );
    cut(&cuboid(20., 12., 8.), &hole)
}

/// The housing with a 4 mm cube boss on its top face.
fn bossed() -> Part {
    fuse(
        &housing(),
        &moved(&cuboid(4., 4., 4.), Isometry3::translation(14., 4., 8.)),
    )
}

fn at(x: f64, y: f64, z: f64) -> Rigid<Isometry3> {
    Isometry3::translation(x, y, z)
        .try_into()
        .expect("translation is rigid")
}

struct Use {
    part: usize,
    owners: Option<Vec<Owner>>,
    world: Rigid<Isometry3>,
}

fn whole(part: usize, world: Rigid<Isometry3>) -> Use {
    Use {
        part,
        owners: None,
        world,
    }
}

fn assembly(parts: Vec<Part>, uses: Vec<Use>, import: Option<ImportEvidence>) -> ComparedAssembly {
    let root = OccurrenceId::new();
    ComparedAssembly {
        root,
        parts: parts.into_iter().map(Arc::new).collect(),
        occurrences: uses
            .into_iter()
            .enumerate()
            .map(|(i, u)| InputOccurrence {
                reference: OccurrenceRef {
                    root,
                    path: vec![OccurrenceId::new()],
                },
                part: u.part,
                owners: u.owners,
                world: u.world,
                name: format!("use-{i}"),
                path_names: vec![format!("use-{i}")],
            })
            .collect(),
        import,
    }
}

fn definitions(assembly: &ComparedAssembly) -> ComparisonDefinitions {
    ComparisonDefinitions::new(assembly).expect("valid fixture assembly")
}

fn compare(
    before: &ComparedAssembly,
    after: &ComparedAssembly,
    known: &KnownDefinitions,
    options: &DefinitionOptions,
) -> DefinitionMatches {
    match_definitions(&definitions(before), &definitions(after), known, options)
        .expect("fixture comparison")
}

fn pairs(matches: &DefinitionMatches) -> Vec<(usize, usize)> {
    let mut pairs = matches
        .pairs
        .iter()
        .map(|p| (p.before, p.after))
        .collect::<Vec<_>>();
    pairs.sort();
    pairs
}

/// Three unrelated parts: no edge description is shared between them.
fn three() -> Vec<Part> {
    vec![
        cuboid(20., 12., 8.),
        golf_ops::cylinder(3., 10.).expect("positive cylinder").0,
        cuboid(5., 7., 11.),
    ]
}

#[test]
fn unchanged_reordered_and_moved_parts_need_one_fit_per_pair() {
    let before = assembly(
        three(),
        vec![
            whole(0, at(0., 0., 0.)),
            whole(1, at(50., 0., 0.)),
            whole(2, at(100., 0., 0.)),
        ],
        None,
    );
    let mut parts = three();
    parts.reverse();
    let turn = Isometry3::from_parts(
        Vector3::new(3., -2., 1.),
        golf_spaces::Rotation3::from_axis_angle(Vector3::new(0., 0., 1.), 0.4),
    );
    parts[0] = moved(&parts[0], turn);
    let after = assembly(
        parts,
        vec![
            whole(0, at(0., 30., 0.)),
            whole(1, at(50., 30., 0.)),
            whole(2, at(100., 30., 0.)),
        ],
        None,
    );
    let found = compare(
        &before,
        &after,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&found), vec![(0, 2), (1, 1), (2, 0)]);
    assert!(
        found
            .pairs
            .iter()
            .all(|p| p.confidence == Confidence::Confirmed
                && p.geometry == SparseGeometry::AllMatched
                && p.source == PairSource::Automatic
                && p.reasons.contains(&PairReason::MutualBest))
    );
    assert_eq!(found.work.proposals, 3);
    assert!(
        found
            .pairs
            .iter()
            .all(|p| !p.reasons.contains(&PairReason::FitLimited)),
        "a limit that left alternatives unchecked does not matter once every record matches"
    );
    assert_eq!(found.work.fits, 3);
    assert_eq!(found.work.widened, 0);
    assert_eq!(found.unmatched, [vec![], vec![]]);
    let box_pair = found
        .pairs
        .iter()
        .find(|p| p.before == 2)
        .expect("the turned box is paired");
    let fit = box_pair.fits.as_ref().expect("a fit").fits[0];
    let expected: Rigid<Isometry3> = turn.inverse().try_into().expect("rigid inverse");
    assert!(
        DefinitionOptions::default()
            .tolerance
            .distance(fit, expected)
            <= 1.,
        "the fit maps after-local to before-local"
    );
}

#[test]
fn repeated_uses_share_the_fits_of_their_definitions() {
    let uses = |copies: usize| {
        (0..3)
            .flat_map(|part| {
                (0..copies).map(move |k| whole(part, at(40. * k as f64, 40. * part as f64, 0.)))
            })
            .collect::<Vec<_>>()
    };
    let once = compare(
        &assembly(three(), uses(1), None),
        &assembly(three(), uses(1), None),
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    let six = compare(
        &assembly(three(), uses(6), None),
        &assembly(three(), uses(6), None),
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&six), pairs(&once));
    assert_eq!(six.work.fits, 3);
    assert_eq!(once.work.fits, 3);
}

#[test]
fn a_changed_shape_keeps_its_pair_and_reports_changed_geometry() {
    let before = assembly(
        vec![cuboid(20., 12., 8.)],
        vec![whole(0, at(0., 0., 0.))],
        None,
    );
    let after = assembly(vec![housing()], vec![whole(0, at(0., 0., 0.))], None);
    let found = compare(
        &before,
        &after,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&found), vec![(0, 0)]);
    let pair = &found.pairs[0];
    assert_eq!(pair.confidence, Confidence::Confirmed);
    assert_eq!(pair.geometry, SparseGeometry::Changed);
    assert!(pair.vertices[0].all());
    assert!(!pair.vertices[1].all());
}

#[test]
fn absences_are_tested_or_provisional_when_the_other_import_is_incomplete() {
    let mut parts = three();
    parts.push(cuboid(3., 3., 30.));
    let uses = (0..4)
        .map(|p| whole(p, at(50. * p as f64, 0., 0.)))
        .collect();
    let before = assembly(parts, uses, None);
    let after_uses = || {
        (0..3)
            .map(|p| whole(p, at(50. * p as f64, 0., 0.)))
            .collect()
    };
    let complete = assembly(three(), after_uses(), None);
    let found = compare(
        &before,
        &complete,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(
        found.unmatched[0],
        vec![UnmatchedDefinition {
            definition: 3,
            kind: UnmatchedKind::TestedAbsent,
            reason: UnmatchedReason::NoCandidate,
        }]
    );
    let partial = assembly(
        three(),
        after_uses(),
        Some(ImportEvidence {
            repairs: 0,
            warnings: vec![],
            complete: false,
            faces_skipped: 0,
        }),
    );
    let found = compare(
        &before,
        &partial,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(found.unmatched[0][0].kind, UnmatchedKind::Provisional);
    let skipped_nothing = assembly(
        three(),
        after_uses(),
        Some(ImportEvidence {
            repairs: 0,
            warnings: vec![],
            complete: true,
            faces_skipped: 0,
        }),
    );
    let found = compare(
        &before,
        &skipped_nothing,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(found.unmatched[0][0].kind, UnmatchedKind::TestedAbsent);
}

fn two_bodies() -> Part {
    fuse(
        &cuboid(10., 10., 10.),
        &moved(
            &golf_ops::cylinder(1., 30.).expect("positive cylinder").0,
            Isometry3::translation(40., 0., 0.),
        ),
    )
}

#[test]
fn definitions_are_parts_with_their_effective_owner_sets() {
    let part = two_bodies();
    let owners = part.owners().collect::<Vec<_>>();
    assert_eq!(owners.len(), 2, "disjoint fused solids stay two bodies");
    let (housing, shaft) = (owners[0], owners[1]);
    let compared = assembly(
        vec![part],
        vec![
            Use {
                part: 0,
                owners: Some(vec![housing]),
                world: at(0., 0., 0.),
            },
            Use {
                part: 0,
                owners: Some(vec![shaft]),
                world: at(0., 50., 0.),
            },
            Use {
                part: 0,
                owners: Some(vec![housing, housing]),
                world: at(0., 100., 0.),
            },
            Use {
                part: 0,
                owners: Some(vec![]),
                world: at(0., 150., 0.),
            },
            Use {
                part: 0,
                owners: Some(vec![shaft, housing]),
                world: at(0., 200., 0.),
            },
            Use {
                part: 0,
                owners: None,
                world: at(0., 250., 0.),
            },
        ],
        None,
    );
    let defs = definitions(&compared);
    let summary = defs
        .definitions()
        .iter()
        .map(|d| (d.key.clone(), d.occurrences.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        vec![
            (
                DefinitionKey {
                    part: 0,
                    owners: Some(vec![housing])
                },
                vec![0, 2]
            ),
            (
                DefinitionKey {
                    part: 0,
                    owners: Some(vec![shaft])
                },
                vec![1]
            ),
            (
                DefinitionKey {
                    part: 0,
                    owners: None
                },
                vec![4, 5]
            ),
        ]
    );
    assert_eq!(defs.occurrence_definition(3), None);
    assert!(matches!(
        defs.resolve(&DefinitionKey { part: 0, owners: None }),
        Err(InputError::Ambiguous { choices, .. }) if choices.len() == 3
    ));
    assert_eq!(
        defs.resolve(&DefinitionKey {
            part: 0,
            owners: Some(vec![shaft, housing])
        })
        .expect("the product is placed"),
        2
    );
    assert_eq!(
        defs.resolve(&DefinitionKey {
            part: 0,
            owners: Some(vec![shaft])
        })
        .expect("the shaft is placed"),
        1
    );
}

#[test]
fn a_selection_never_placed_is_refused_with_the_placed_choices() {
    let part = two_bodies();
    let housing = part.owners().next().expect("a body");
    let compared = assembly(
        vec![part],
        vec![Use {
            part: 0,
            owners: Some(vec![housing]),
            world: at(0., 0., 0.),
        }],
        None,
    );
    let defs = definitions(&compared);
    assert_eq!(
        defs.resolve(&DefinitionKey {
            part: 0,
            owners: None
        })
        .expect("one selection"),
        0
    );
    assert!(matches!(
        defs.resolve(&DefinitionKey { part: 0, owners: Some(vec![]) }),
        Err(InputError::NotSelected { choices, .. }) if choices == vec![vec![housing]]
    ));
}

#[test]
fn a_supplied_local_fit_and_reserved_definitions_skip_every_search() {
    let before = assembly(
        three(),
        (0..3)
            .map(|p| whole(p, at(0., 50. * p as f64, 0.)))
            .collect(),
        None,
    );
    let after = assembly(
        three(),
        (0..3)
            .map(|p| whole(p, at(0., 50. * p as f64, 0.)))
            .collect(),
        None,
    );
    let known = KnownDefinitions {
        pairs: (0..3)
            .map(|i| KnownPair {
                before: i,
                after: i,
                local: Some(Rigid::IDENTITY),
            })
            .collect(),
        ..KnownDefinitions::default()
    };
    let found = compare(&before, &after, &known, &DefinitionOptions::default());
    assert_eq!(pairs(&found), vec![(0, 0), (1, 1), (2, 2)]);
    assert_eq!(found.work.fits, 0);
    assert_eq!(found.work.candidate_pairs, 0);
    assert!(found.pairs.iter().all(|p| p.source == PairSource::Assigned
        && p.geometry == SparseGeometry::AllMatched
        && p.fits.as_ref().is_some_and(|f| f.supplied)));
}

#[test]
fn a_focused_comparison_fits_only_the_assigned_pair() {
    let before = assembly(
        three(),
        (0..3)
            .map(|p| whole(p, at(0., 50. * p as f64, 0.)))
            .collect(),
        None,
    );
    let after = assembly(
        three(),
        (0..3)
            .map(|p| whole(p, at(0., 50. * p as f64, 0.)))
            .collect(),
        None,
    );
    let known = KnownDefinitions {
        pairs: vec![KnownPair {
            before: 1,
            after: 1,
            local: None,
        }],
        ..KnownDefinitions::default()
    };
    let options = DefinitionOptions {
        automatic: false,
        ..DefinitionOptions::default()
    };
    let found = compare(&before, &after, &known, &options);
    assert_eq!(pairs(&found), vec![(1, 1)]);
    assert_eq!(found.work.fits, 1);
    assert_eq!(found.work.candidate_pairs, 0);
    assert_eq!(
        found.work.owners,
        [1, 1],
        "only the named definitions are prepared"
    );
    let unexamined = |d| UnmatchedDefinition {
        definition: d,
        kind: UnmatchedKind::Unexamined,
        reason: UnmatchedReason::OutOfScope,
    };
    assert_eq!(
        found.unmatched,
        [
            vec![unexamined(0), unexamined(2)],
            vec![unexamined(0), unexamined(2)]
        ]
    );
}

#[test]
fn conflicting_claims_are_refused_before_any_fit() {
    let before = definitions(&assembly(
        three(),
        (0..3).map(|p| whole(p, at(0., 0., 0.))).collect(),
        None,
    ));
    let after = definitions(&assembly(
        three(),
        (0..3).map(|p| whole(p, at(0., 0., 0.))).collect(),
        None,
    ));
    let twice = KnownDefinitions {
        pairs: vec![
            KnownPair {
                before: 0,
                after: 0,
                local: None,
            },
            KnownPair {
                before: 0,
                after: 1,
                local: None,
            },
        ],
        ..KnownDefinitions::default()
    };
    assert!(matches!(
        match_definitions(&before, &after, &twice, &DefinitionOptions::default()),
        Err(DefinitionError::Conflict {
            side: Side::Before,
            index: 0,
            ..
        })
    ));
    let malformed = KnownDefinitions {
        splits: vec![KnownGroup {
            before: vec![0],
            after: vec![1],
        }],
        ..KnownDefinitions::default()
    };
    assert!(matches!(
        match_definitions(&before, &after, &malformed, &DefinitionOptions::default()),
        Err(DefinitionError::GroupShape)
    ));
    let unknown = KnownDefinitions {
        added: vec![7],
        ..KnownDefinitions::default()
    };
    assert!(matches!(
        match_definitions(&before, &after, &unknown, &DefinitionOptions::default()),
        Err(DefinitionError::UnknownDefinition {
            side: Side::After,
            index: 7
        })
    ));
}

#[test]
fn a_spent_fit_budget_leaves_the_rest_unverified() {
    let before = assembly(
        three(),
        (0..3)
            .map(|p| whole(p, at(0., 50. * p as f64, 0.)))
            .collect(),
        None,
    );
    let after = assembly(
        three(),
        (0..3)
            .map(|p| whole(p, at(0., 50. * p as f64, 0.)))
            .collect(),
        None,
    );
    let options = DefinitionOptions {
        max_fits: 1,
        residual_search: false,
        ..DefinitionOptions::default()
    };
    let found = compare(&before, &after, &KnownDefinitions::default(), &options);
    assert_eq!(found.pairs.len(), 1);
    assert_eq!(found.work.fits, 1);
    assert!(found.work.fit_budget_reached);
    assert!(
        found
            .unmatched
            .iter()
            .flatten()
            .all(|u| u.kind == UnmatchedKind::Unverified && u.reason == UnmatchedReason::FitBudget)
    );
    assert_eq!(found.unmatched.iter().map(Vec::len).sum::<usize>(), 4);
}

fn equal_cuboids(xs: &[f64]) -> ComparedAssembly {
    assembly(
        xs.iter().map(|_| cuboid(20., 12., 8.)).collect(),
        xs.iter()
            .enumerate()
            .map(|(p, &x)| whole(p, at(x, 0., 0.)))
            .collect(),
        None,
    )
}

fn interchangeable(found: &DefinitionMatches) -> bool {
    found.pairs.iter().all(|p| {
        p.confidence == Confidence::Confirmed
            && p.geometry == SparseGeometry::AllMatched
            && p.reasons.contains(&PairReason::Interchangeable)
    })
}

#[test]
fn equal_definitions_are_all_paired_so_placements_choose_by_pose() {
    let found = compare(
        &equal_cuboids(&[0., 50.]),
        &equal_cuboids(&[50.]),
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&found), vec![(0, 0), (1, 0)]);
    assert!(interchangeable(&found));
    assert_eq!(found.work.tie_sets, 1);
    assert_eq!(found.unmatched, [vec![], vec![]]);
}

#[test]
fn equal_definitions_listed_in_another_order_pair_every_way() {
    let found = compare(
        &equal_cuboids(&[0., 50.]),
        &equal_cuboids(&[50., 0.]),
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&found), vec![(0, 0), (0, 1), (1, 0), (1, 1)]);
    assert!(interchangeable(&found));
    assert_eq!(found.work.tie_sets, 1);
}

#[test]
fn every_equal_definition_joins_one_tie_set() {
    let xs = [0., 50., 100., 150., 200.];
    let mut reversed = xs;
    reversed.reverse();
    let found = compare(
        &equal_cuboids(&xs),
        &equal_cuboids(&reversed),
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    let every = (0..5)
        .flat_map(|b| (0..5).map(move |a| (b, a)))
        .collect::<Vec<_>>();
    assert_eq!(pairs(&found), every);
    assert!(interchangeable(&found));
    assert_eq!(found.work.tie_sets, 1);
}

#[test]
fn a_tie_set_the_fit_budget_cut_is_uncertain() {
    let fitted = [
        vec![(0, 0)],
        vec![(0, 0), (0, 1)],
        vec![(0, 0), (0, 1), (1, 0)],
    ];
    for (max_fits, expected) in (1..).zip(fitted) {
        let options = DefinitionOptions {
            max_fits,
            residual_search: false,
            ..DefinitionOptions::default()
        };
        let found = compare(
            &equal_cuboids(&[0., 50.]),
            &equal_cuboids(&[50., 0.]),
            &KnownDefinitions::default(),
            &options,
        );
        assert_eq!(pairs(&found), expected, "max_fits {max_fits}");
        assert!(found.work.fit_budget_reached);
        assert!(found.pairs.iter().all(|p| {
            p.confidence == Confidence::Uncertain
                && p.reasons.contains(&PairReason::Interchangeable)
                && p.reasons.contains(&PairReason::Budget)
        }));
    }
}

#[test]
fn an_equal_second_candidate_never_leads() {
    let options = DefinitionOptions {
        lead: 1.,
        ..DefinitionOptions::default()
    };
    let found = compare(
        &equal_cuboids(&[0., 50.]),
        &equal_cuboids(&[50., 0.]),
        &KnownDefinitions::default(),
        &options,
    );
    assert_eq!(found.work.proposals, 0);
    assert_eq!(pairs(&found), vec![(0, 0), (0, 1), (1, 0), (1, 1)]);
    assert!(interchangeable(&found));
}

#[test]
fn supplied_fits_a_fraction_of_the_tolerance_apart_get_their_own_checks() {
    let local = |x| KnownPair {
        before: 0,
        after: 0,
        local: Some(at(x, 0., 0.)),
    };
    let options = DefinitionOptions {
        automatic: false,
        ..DefinitionOptions::default()
    };
    for order in [[0., 0.0004], [0.0004, 0.]] {
        let known = KnownDefinitions {
            placement_fits: order.iter().map(|&x| local(x)).collect(),
            ..KnownDefinitions::default()
        };
        let found = compare(
            &equal_cuboids(&[0.]),
            &equal_cuboids(&[0.]),
            &known,
            &options,
        );
        let geometry = |x: f64| {
            let index = order.iter().position(|&o| o == x).expect("listed fit");
            found
                .pairs
                .iter()
                .find(|p| p.placement_fit == Some(index))
                .expect("a record per supplied fit")
                .geometry
        };
        assert_eq!(geometry(0.), SparseGeometry::AllMatched, "order {order:?}");
        assert_eq!(geometry(0.0004), SparseGeometry::Changed, "order {order:?}");
        assert_eq!(found.work.classifications, 2);
    }
}

#[test]
fn a_candidate_taken_by_an_uncertain_pair_leaves_its_rival_unverified() {
    let before = assembly(
        vec![cuboid(20., 12., 9.), cuboid(20., 12., 10.)],
        vec![whole(0, at(0., 0., 0.)), whole(1, at(0., 50., 0.))],
        None,
    );
    let after = assembly(
        vec![cuboid(20., 12., 8.)],
        vec![whole(0, at(0., 0., 0.))],
        None,
    );
    for max_alternatives in [1, 4] {
        let options = DefinitionOptions {
            strong_share: 0.9,
            max_alternatives,
            residual_search: false,
            ..DefinitionOptions::default()
        };
        let found = compare(&before, &after, &KnownDefinitions::default(), &options);
        assert_eq!(found.pairs.len(), 1);
        assert_eq!(found.pairs[0].confidence, Confidence::Uncertain);
        let other = 1 - found.pairs[0].before;
        assert_eq!(
            found.unmatched[0],
            vec![UnmatchedDefinition {
                definition: other,
                kind: UnmatchedKind::Unverified,
                reason: UnmatchedReason::CandidateUncertain,
            }],
            "max_alternatives {max_alternatives}"
        );
    }
}

#[test]
fn identical_two_body_definitions_pair_every_body() {
    let part = || {
        fuse(
            &cuboid(10., 10., 10.),
            &moved(&cuboid(10., 10., 10.), Isometry3::translation(40., 0., 0.)),
        )
    };
    let before = assembly(vec![part()], vec![whole(0, at(0., 0., 0.))], None);
    let after = assembly(vec![part()], vec![whole(0, at(0., 0., 0.))], None);
    let found = compare(
        &before,
        &after,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&found), vec![(0, 0)]);
    let pair = &found.pairs[0];
    assert_eq!(pair.owners.len(), 2);
    assert_eq!(pair.geometry, SparseGeometry::AllMatched);
    assert_eq!(pair.vertices.map(|c| (c.matched, c.total)), [(16, 16); 2]);
}

/// The split fixture twice: the bossed housing at two places, and its pieces at both.
fn repeated_split_fixture() -> (ComparedAssembly, ComparedAssembly) {
    let before = assembly(
        vec![bossed()],
        vec![whole(0, at(100., 0., 0.)), whole(0, at(400., 0., 0.))],
        None,
    );
    let after = assembly(
        vec![housing(), cuboid(4., 4., 4.)],
        vec![
            whole(0, at(100., 0., 0.)),
            whole(1, at(114., 4., 8.)),
            whole(0, at(400., 0., 0.)),
            whole(1, at(414., 4., 8.)),
        ],
        None,
    );
    (before, after)
}

#[test]
fn each_use_of_a_split_part_is_its_own_hypothesis() {
    let (before, after) = repeated_split_fixture();
    let found = compare(
        &before,
        &after,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&found), vec![(0, 0)]);
    let placements = found
        .groups
        .iter()
        .map(|g| (g.kind, g.placements.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        placements,
        vec![
            (GroupKind::Split, [vec![0], vec![0, 1]]),
            (GroupKind::Split, [vec![1], vec![2, 3]]),
        ]
    );
    assert!(found.groups.iter().all(|g| g.members.len() == 1));
}

/// `fixture` with every after placement moved by `dx`.
fn shifted(fixture: ComparedAssembly, dx: f64) -> ComparedAssembly {
    let mut fixture = fixture;
    for occurrence in &mut fixture.occurrences {
        occurrence.world = at(dx, 0., 0.)
            .compose(occurrence.world)
            .expect("rigid shift");
    }
    fixture
}

#[test]
fn each_use_of_a_moved_split_part_finds_its_own_pieces() {
    // 300 mm is the spacing of the repeats, so the comparison frame also meets a wrong piece.
    for dx in [200., 300.] {
        let (before, after) = repeated_split_fixture();
        let found = compare(
            &before,
            &shifted(after, dx),
            &KnownDefinitions::default(),
            &DefinitionOptions::default(),
        );
        let placements = found
            .groups
            .iter()
            .map(|g| (g.kind, g.placements.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            placements,
            vec![
                (GroupKind::Split, [vec![0], vec![0, 1]]),
                (GroupKind::Split, [vec![1], vec![2, 3]]),
            ],
            "shift {dx}"
        );
        let (split_before, split_after) = repeated_split_fixture();
        let found = compare(
            &shifted(split_after, dx),
            &split_before,
            &KnownDefinitions::default(),
            &DefinitionOptions::default(),
        );
        let placements = found
            .groups
            .iter()
            .map(|g| (g.kind, g.placements.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            placements,
            vec![
                (GroupKind::Merge, [vec![0, 1], vec![0]]),
                (GroupKind::Merge, [vec![2, 3], vec![1]]),
            ],
            "shift {dx}"
        );
    }
}

/// The split fixture `n` times, 300 mm apart.
fn many_splits(n: usize) -> (ComparedAssembly, ComparedAssembly) {
    let x = |i: usize| 100. + 300. * i as f64;
    let before = assembly(
        vec![bossed()],
        (0..n).map(|i| whole(0, at(x(i), 0., 0.))).collect(),
        None,
    );
    let after = assembly(
        vec![housing(), cuboid(4., 4., 4.)],
        (0..n)
            .flat_map(|i| [whole(0, at(x(i), 0., 0.)), whole(1, at(x(i) + 14., 4., 8.))])
            .collect(),
        None,
    );
    (before, after)
}

#[test]
fn uses_beyond_the_frame_sample_find_their_own_pieces() {
    let n = MAX_FRAME_USES_FOR_TESTS + 1;
    let (before, after) = many_splits(n);
    let found = compare(
        &before,
        &shifted(after, 300.),
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    let placements = found
        .groups
        .iter()
        .map(|g| g.placements.clone())
        .collect::<Vec<_>>();
    let expected = (0..n)
        .map(|i| [vec![i], vec![2 * i, 2 * i + 1]])
        .collect::<Vec<_>>();
    assert_eq!(placements, expected);
    let (split_before, split_after) = many_splits(n);
    let found = compare(
        &shifted(split_after, 300.),
        &split_before,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    let placements = found
        .groups
        .iter()
        .map(|g| g.placements.clone())
        .collect::<Vec<_>>();
    let expected = (0..n)
        .map(|i| [vec![2 * i, 2 * i + 1], vec![i]])
        .collect::<Vec<_>>();
    assert_eq!(placements, expected);
}

#[test]
fn each_use_of_a_merged_part_is_its_own_hypothesis() {
    let (split_before, split_after) = repeated_split_fixture();
    let found = compare(
        &split_after,
        &split_before,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    let placements = found
        .groups
        .iter()
        .map(|g| (g.kind, g.placements.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        placements,
        vec![
            (GroupKind::Merge, [vec![0, 1], vec![0]]),
            (GroupKind::Merge, [vec![2, 3], vec![1]]),
        ]
    );
}

/// A round shaft on the z axis and the asymmetric housing beside it, as one part; `tilt` turns
/// the shaft about x before they are joined.
fn shaft_and_housing(tilt: f64) -> Part {
    let shaft = golf_ops::cylinder(2., 30.).expect("positive cylinder").0;
    let shaft = moved(
        &shaft,
        Isometry3::from_parts(
            Vector3::new(0., 0., 0.),
            golf_spaces::Rotation3::from_axis_angle(Vector3::new(1., 0., 0.), tilt),
        ),
    );
    fuse(
        &shaft,
        &moved(&housing(), Isometry3::translation(20., 0., 0.)),
    )
}

fn turned(part: &Part, angle: f64) -> Part {
    moved(
        part,
        Isometry3::from_parts(
            Vector3::new(0., 0., 0.),
            golf_spaces::Rotation3::from_axis_angle(Vector3::new(0., 0., 1.), angle),
        ),
    )
}

#[test]
fn a_housing_fixes_the_turn_a_round_shaft_leaves_free() {
    let before = assembly(
        vec![shaft_and_housing(0.)],
        vec![whole(0, at(0., 0., 0.))],
        None,
    );
    let after = assembly(
        vec![turned(&shaft_and_housing(0.), 0.4)],
        vec![whole(0, at(0., 0., 0.))],
        None,
    );
    let found = compare(
        &before,
        &after,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&found), vec![(0, 0)]);
    let pair = &found.pairs[0];
    assert_eq!(pair.owners.len(), 2);
    assert_eq!(pair.geometry, SparseGeometry::AllMatched);
    assert_eq!(pair.confidence, Confidence::Confirmed);
    assert!(!pair.reasons.contains(&PairReason::InconsistentOwners));
    let fits = pair.fits.as_ref().expect("a common fit");
    assert!(!fits.underconstrained);
    let expected: Rigid<Isometry3> = Isometry3::from_parts(
        Vector3::new(0., 0., 0.),
        golf_spaces::Rotation3::from_axis_angle(Vector3::new(0., 0., 1.), -0.4),
    )
    .try_into()
    .expect("rotation is rigid");
    assert!(
        fits.fits.iter().any(|f| DefinitionOptions::default()
            .tolerance
            .distance(*f, expected)
            <= 1.),
        "{:?}",
        fits.fits
    );
}

#[test]
fn a_shaft_on_another_axis_is_inconsistent_with_its_housing() {
    let before = assembly(
        vec![shaft_and_housing(0.)],
        vec![whole(0, at(0., 0., 0.))],
        None,
    );
    let after = assembly(
        vec![shaft_and_housing(std::f64::consts::FRAC_PI_2)],
        vec![whole(0, at(0., 0., 0.))],
        None,
    );
    let found = compare(
        &before,
        &after,
        &KnownDefinitions::default(),
        &DefinitionOptions {
            residual_search: false,
            ..DefinitionOptions::default()
        },
    );
    assert_eq!(pairs(&found), vec![(0, 0)]);
    let pair = &found.pairs[0];
    assert_eq!(pair.geometry, SparseGeometry::Changed);
    assert_eq!(pair.confidence, Confidence::Uncertain);
    assert!(pair.reasons.contains(&PairReason::InconsistentOwners));
}

fn split_fixture() -> (ComparedAssembly, ComparedAssembly) {
    let before = assembly(vec![bossed()], vec![whole(0, at(100., 0., 0.))], None);
    let after = assembly(
        vec![housing(), cuboid(4., 4., 4.), cuboid(30., 2., 2.)],
        vec![
            whole(0, at(100., 0., 0.)),
            whole(1, at(114., 4., 8.)),
            whole(2, at(100., -20., 0.)),
        ],
        None,
    );
    (before, after)
}

#[test]
fn a_boss_moved_to_a_separate_bracket_is_a_split_candidate() {
    let (before, after) = split_fixture();
    let found = compare(
        &before,
        &after,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&found), vec![(0, 0)]);
    assert_eq!(found.pairs[0].geometry, SparseGeometry::Changed);
    assert_eq!(found.groups.len(), 1);
    let group = &found.groups[0];
    assert_eq!(group.kind, GroupKind::Split);
    assert_eq!(
        (group.before.clone(), group.after.clone()),
        (vec![0], vec![0, 1])
    );
    assert!(!group.assigned);
    assert_eq!(
        group.placements,
        [vec![0], vec![0, 1]],
        "the housing use stays in the group"
    );
    assert_eq!(group.members.len(), 1);
    assert_eq!(group.members[0].after, 1);
    assert_eq!(
        group.members[0].member_vertices.matched,
        group.members[0].member_vertices.total
    );
    assert_eq!(
        found.unmatched[1],
        vec![
            UnmatchedDefinition {
                definition: 1,
                kind: UnmatchedKind::Unverified,
                reason: UnmatchedReason::GroupMember,
            },
            UnmatchedDefinition {
                definition: 2,
                kind: UnmatchedKind::TestedAbsent,
                reason: UnmatchedReason::NoCandidate,
            },
        ]
    );
}

#[test]
fn a_bracket_joined_to_a_housing_is_a_merge_candidate() {
    let (split_before, split_after) = split_fixture();
    let found = compare(
        &split_after,
        &split_before,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert_eq!(pairs(&found), vec![(0, 0)]);
    assert_eq!(found.groups.len(), 1);
    let group = &found.groups[0];
    assert_eq!(group.kind, GroupKind::Merge);
    assert_eq!(
        (group.before.clone(), group.after.clone()),
        (vec![0, 1], vec![0])
    );
    assert_eq!(group.placements, [vec![0, 1], vec![0]]);
}

#[test]
fn a_definition_declared_added_is_never_a_group_member() {
    let (before, after) = split_fixture();
    let known = KnownDefinitions {
        added: vec![1],
        ..KnownDefinitions::default()
    };
    let found = compare(&before, &after, &known, &DefinitionOptions::default());
    assert_eq!(pairs(&found), vec![(0, 0)]);
    assert!(found.groups.is_empty());
}

#[test]
fn clusters_beyond_the_limit_are_counted() {
    let (before, after) = split_fixture();
    let options = DefinitionOptions {
        max_clusters: 0,
        ..DefinitionOptions::default()
    };
    let found = compare(&before, &after, &KnownDefinitions::default(), &options);
    assert!(found.groups.is_empty());
    assert_eq!(found.work.residual_clusters, 0);
    assert_eq!(found.work.residual_clusters_dropped, 1);
}

#[test]
fn without_the_residual_search_no_group_is_proposed() {
    let (before, after) = split_fixture();
    let options = DefinitionOptions {
        residual_search: false,
        ..DefinitionOptions::default()
    };
    let found = compare(&before, &after, &KnownDefinitions::default(), &options);
    assert!(found.groups.is_empty());
    assert_eq!(found.work.classifications, 0);
}

#[test]
fn a_different_part_in_the_same_place_is_a_replacement_candidate() {
    let before = assembly(
        vec![cuboid(6., 6., 6.)],
        vec![whole(0, at(0., 0., 0.))],
        None,
    );
    let after = assembly(
        vec![golf_ops::cylinder(2.5, 7.).expect("positive cylinder").0],
        vec![whole(0, at(3., 3., 0.))],
        None,
    );
    let found = compare(
        &before,
        &after,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert!(found.pairs.is_empty());
    assert_eq!(found.groups.len(), 1);
    assert_eq!(found.groups[0].kind, GroupKind::Replacement);
    assert_eq!(found.unmatched[0][0].reason, UnmatchedReason::GroupMember);
    assert_eq!(found.unmatched[1][0].reason, UnmatchedReason::GroupMember);
}

#[test]
fn a_check_the_budget_skipped_is_not_evidence_of_a_pair() {
    let before = assembly(
        vec![cuboid(6., 6., 6.)],
        vec![whole(0, at(0., 0., 0.))],
        None,
    );
    let after = assembly(
        vec![golf_ops::cylinder(2.5, 7.).expect("positive cylinder").0],
        vec![whole(0, at(3., 3., 0.))],
        None,
    );
    let options = DefinitionOptions {
        max_classifications: 0,
        ..DefinitionOptions::default()
    };
    let found = compare(&before, &after, &KnownDefinitions::default(), &options);
    assert!(found.pairs.is_empty());
    assert!(found.work.classification_budget_reached);
    assert_eq!(found.groups.len(), 1);
    assert_eq!(found.groups[0].kind, GroupKind::Replacement);
}

#[test]
fn a_prefitted_pair_is_reused_without_fitting() {
    let before = assembly(
        three(),
        (0..3)
            .map(|p| whole(p, at(0., 50. * p as f64, 0.)))
            .collect(),
        None,
    );
    let after = assembly(
        three(),
        (0..3)
            .map(|p| whole(p, at(0., 50. * p as f64, 0.)))
            .collect(),
        None,
    );
    let (b, a) = (definitions(&before), definitions(&after));
    let fits = fit_definition_pair(
        &b,
        &a,
        &KnownPair {
            before: 0,
            after: 0,
            local: None,
        },
        &DefinitionOptions::default(),
    )
    .expect("equal boxes fit")
    .0;
    let known = KnownDefinitions {
        placement_fits: vec![KnownPair {
            before: 0,
            after: 0,
            local: None,
        }],
        prefitted: vec![(0, 0, fits)],
        ..KnownDefinitions::default()
    };
    let options = DefinitionOptions {
        automatic: false,
        ..DefinitionOptions::default()
    };
    let found = match_definitions(&b, &a, &known, &options).expect("focused comparison");
    assert_eq!(found.work.fits, 0);
    assert_eq!(found.work.fit_reuse, 1);
    assert_eq!(found.pairs[0].source, PairSource::PlacementOnly);
}

#[test]
fn replacement_pieces_with_spare_placements_join_a_second_hypothesis() {
    let pieces = || {
        vec![
            golf_ops::cylinder(2.8, 3.).expect("positive cylinder").0,
            golf_ops::cylinder(2., 3.).expect("positive cylinder").0,
        ]
    };
    // Two uses of one servo and one use of another, each remodelled as the same two pieces.
    let before = assembly(
        vec![cuboid(6., 6., 6.), cuboid(6., 6., 6.2)],
        vec![
            whole(0, at(0., 0., 0.)),
            whole(0, at(50., 0., 0.)),
            whole(1, at(100., 0., 0.)),
        ],
        None,
    );
    let after = assembly(
        pieces(),
        [0., 50., 100.]
            .into_iter()
            .flat_map(|x| [whole(0, at(x + 3., 3., 0.)), whole(1, at(x + 3., 3., 3.))])
            .collect(),
        None,
    );
    let found = compare(
        &before,
        &after,
        &KnownDefinitions::default(),
        &DefinitionOptions::default(),
    );
    assert!(found.pairs.is_empty());
    let groups = found
        .groups
        .iter()
        .map(|g| {
            (
                g.kind,
                g.before.clone(),
                g.after.clone(),
                g.placements.clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        groups,
        vec![
            (
                GroupKind::Replacement,
                vec![0],
                vec![0, 1],
                [vec![0, 1], vec![0, 1, 2, 3]]
            ),
            (
                GroupKind::Replacement,
                vec![1],
                vec![0, 1],
                [vec![2], vec![4, 5]]
            ),
        ]
    );
}
