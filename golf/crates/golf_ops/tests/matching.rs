/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The part comparison section of the contract in CONTRACT.md.

mod common;

use golf_ops as ops;
use golf_ops::MatchCount;
use golf_ops::MatchOptions;
use golf_ops::PartMatcher;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;

/// Rounding when known rigid transforms act on the fixture's points, in millimetres.
const POINT_ROUNDING: f64 = 1e-9;

fn motion() -> Isometry3 {
    Isometry3::from_parts(
        Vector3::new(21., -7., 9.),
        Rotation3::from_axis_angle(Vector3::new(1., 2., 3.).normalize(), 0.73),
    )
}

#[test]
fn a_moved_box_with_a_hole_has_four_identical_two_reshaped_and_one_added_face() {
    let source = ops::cuboid(20., 12., 8.).expect("positive dimensions").0;
    let mut changed = ops::cuboid(20., 12., 8.).expect("independent box").0;
    let tool = common::placed(
        &ops::cylinder(2., 10.).expect("a cutting cylinder").0,
        &Isometry3::translation(5., 4., -1.),
    );
    ops::boolean(&mut changed, &tool, ops::BooleanOp::Cut).expect("a through hole");
    let target = common::placed(&changed, &motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("moved and modified solids compare");
    let alignment = result
        .alignments
        .iter()
        .find(|a| {
            [Point3::ZERO, Vector3::X, Vector3::Y, Vector3::Z]
                .iter()
                .all(|&p| (a.source_to_target * p).distance(motion() * p) <= POINT_ROUNDING)
        })
        .expect("the original pose is among the verified alignments");
    let mut changes = alignment.faces.iter().map(|f| f.change).collect::<Vec<_>>();
    changes.sort();
    let mut expected = vec![ops::FaceChange::Identical; 4];
    expected.extend([ops::FaceChange::Reshaped; 2]);
    expected.push(ops::FaceChange::Added);
    expected.sort();
    assert_eq!(changes, expected);
    assert_eq!(
        alignment.coverage[0].faces,
        MatchCount {
            matched: 6,
            total: 6
        }
    );
    assert_eq!(
        alignment.coverage[1].faces,
        MatchCount {
            matched: 6,
            total: 7
        }
    );
}

#[test]
fn moved_slots_preserve_split_and_merged_face_groups() {
    let source = ops::cuboid(20., 20., 10.).expect("a box").0;
    let mut slotted = ops::cuboid(20., 20., 10.).expect("another box").0;
    let slot = common::placed(
        &ops::cuboid(4., 30., 4.).expect("a slot tool").0,
        &Isometry3::translation(8., -5., 8.),
    );
    ops::boolean(&mut slotted, &slot, ops::BooleanOp::Cut).expect("a slot across the top");
    let target = common::placed(&slotted, &motion());
    let a = PartMatcher::new(&source);
    let b = PartMatcher::new(&target);
    let result = a
        .compare(&b, MatchOptions::default())
        .expect("slotted comparison");
    assert!(result.alignments.iter().any(|a| {
        a.faces.iter().any(|f| {
            f.change == ops::FaceChange::Split && f.faces[0].len() == 1 && f.faces[1].len() == 2
        })
    }));
    let back = b
        .compare(&a, MatchOptions::default())
        .expect("inverse slotted comparison");
    assert!(back.alignments.iter().any(|a| {
        a.faces.iter().any(|f| {
            f.change == ops::FaceChange::Merged && f.faces[0].len() == 2 && f.faces[1].len() == 1
        })
    }));
}

#[test]
fn joint_curve_descriptors_filter_pairs_before_the_work_limit() {
    use golf_core::geometry::Ellipse;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Umm;

    const EDGES: usize = 64;
    /// Recorded uncertainty of the synthetic analytic edges, in millimetres.
    const INPUT_TOLERANCE: f64 = 1e-7;
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut source = operation.batch().expect("the operation is editable");
    for i in 0..EDGES {
        let frame = source
            .reserve_body(golf_spaces::typed::Isometry::identity())
            .expect("wire frame");
        source.stage_in_frame(frame).expect("wire scope");
        let ellipse = Ellipse::full(32., 1. + i as f64 * 0.1).expect("distinct minor radii");
        let period = ellipse.period();
        let curve = SpaceCurve::free(ellipse.into(), golf_spaces::Rigid::IDENTITY);
        let vertex = source
            .add_vertex(curve.point(Umm(0.)), INPUT_TOLERANCE)
            .expect("finite endpoint");
        let edge = source
            .add_placed_edge(&curve, (Umm(0.), Umm(period)), [vertex; 2], INPUT_TOLERANCE)
            .expect("a full ellipse");
        let wire = source
            .add_shell_contents(golf_core::part::ShellContents::Wire(vec![edge]))
            .expect("a wire shell");
        source
            .finish_body(frame, wire, Vec::new(), None)
            .expect("owned ellipse");
    }
    source
        .materialize()
        .expect("the circles have valid structure");
    let source = operation.commit().expect("the circles accept").0;
    let target = common::placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(
            &PartMatcher::new(&target),
            MatchOptions {
                max_pairs: EDGES,
                max_verifications: 0,
                ..MatchOptions::default()
            },
        )
        .expect("candidate retrieval precedes the pair work limit");
    assert_eq!(result.work.pairs, EDGES);
    assert!(!result.work.pairs_limited);
    assert_eq!(result.work.proposals, EDGES * 4);
}

#[test]
fn a_pose_fit_places_a_moved_box_and_matches_every_vertex_and_edge() {
    let source = ops::cuboid(20., 12., 8.).expect("positive dimensions").0;
    let target = common::placed(&source, &motion());
    let fit = ops::PoseMatcher::new(&source, false)
        .fit(
            &ops::PoseMatcher::new(&target, false),
            MatchOptions::default(),
        )
        .expect("boxes fit");
    let ops::PoseOutcome::Fitted(pose) = fit.outcome else {
        panic!("a moved box has a pose, found {:?}", fit.outcome);
    };
    assert!(pose.covers_both());
    assert!(!pose.underconstrained);
    assert!(
        pose.coverage
            .iter()
            .all(|c| c.unmatched_vertices.is_empty())
    );
    let corner = Point3::new(20., 12., 8.);
    assert!((pose.source_to_target * corner).distance(motion() * corner) <= POINT_ROUNDING);
}

#[test]
fn a_pose_fit_lists_the_vertices_a_change_adds() {
    let source = ops::cuboid(20., 12., 8.).expect("positive dimensions").0;
    let tool = common::placed(
        &ops::cylinder(2., 10.).expect("a cutting cylinder").0,
        &Isometry3::translation(5., 4., -1.),
    );
    let (changed, _) = common::edit_fork(&source, |part| {
        ops::boolean(part, &tool, ops::BooleanOp::Cut)
    })
    .expect("a through hole");
    let fit = ops::PoseMatcher::new(&changed, false)
        .fit(
            &ops::PoseMatcher::new(&source, false),
            MatchOptions::default(),
        )
        .expect("boxes fit");
    let ops::PoseOutcome::Fitted(pose) = fit.outcome else {
        panic!("the boxes share their corners, found {:?}", fit.outcome);
    };
    let added = changed.vertices().count() - 8;
    assert_eq!(pose.coverage[0].unmatched_vertices.len(), added);
    assert_eq!(
        pose.coverage[0].vertices,
        MatchCount {
            matched: 8,
            total: 8 + added
        }
    );
    assert!(pose.coverage[1].unmatched_vertices.is_empty());
    assert!(!pose.covers_both());
}

#[test]
fn a_cylinder_pose_leaves_its_turn_free_and_an_edgeless_sphere_has_no_fit() {
    let cylinder = ops::cylinder(3., 10.).expect("positive cylinder").0;
    let moved = common::placed(&cylinder, &Isometry3::translation(4., 5., 6.));
    let fit = ops::PoseMatcher::new(&cylinder, false)
        .fit(
            &ops::PoseMatcher::new(&moved, false),
            MatchOptions::default(),
        )
        .expect("cylinders fit");
    let ops::PoseOutcome::Fitted(pose) = fit.outcome else {
        panic!("cylinders share their circles, found {:?}", fit.outcome);
    };
    assert!(pose.underconstrained);
    let sphere = ops::sphere(3.).expect("positive sphere").0;
    let fit = ops::PoseMatcher::new(&sphere, false)
        .fit(
            &ops::PoseMatcher::new(&cylinder, false),
            MatchOptions::default(),
        )
        .expect("no edge to fit is not an error");
    assert_eq!(fit.outcome, ops::PoseOutcome::NoFit);
    assert!(!fit.work.exhausted());
}

#[test]
fn a_pose_search_stopped_by_a_limit_is_incomplete_not_absent() {
    let source = ops::cuboid(20., 12., 8.).expect("positive dimensions").0;
    let target = common::placed(&source, &motion());
    let options = MatchOptions {
        max_pairs: 0,
        max_identity_checks: 0,
        ..MatchOptions::default()
    };
    let fit = ops::PoseMatcher::new(&source, false)
        .fit(&ops::PoseMatcher::new(&target, false), options)
        .expect("valid options");
    assert_eq!(fit.outcome, ops::PoseOutcome::Incomplete);
    assert!(fit.work.exhausted());
}

#[test]
fn indexed_pose_matchers_count_shared_descriptions_on_each_side() {
    let plain = ops::cuboid(20., 12., 8.).expect("positive dimensions").0;
    let other = ops::cuboid(20., 3., 5.).expect("positive dimensions").0;
    let matchers = [&plain, &other].map(|p| ops::PoseMatcher::new(p, false));
    let index = ops::PartCandidateIndex::for_poses(&matchers, MatchOptions::default())
        .expect("valid options");
    let hits = index.pose_candidates(&matchers[0], usize::MAX, usize::MAX);
    assert_eq!(hits.parts, vec![0, 1]);
    // A description keeps the rounding of its samples, so one length can give two descriptions.
    assert_eq!(hits.queried, 6);
    assert_eq!(hits.shared, vec![6, 1]);
}
