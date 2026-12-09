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
