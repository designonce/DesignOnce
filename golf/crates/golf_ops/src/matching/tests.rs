/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Ellipse;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Umm;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;

use super::MatchCount;
use super::MatchOptions;
use super::MatchStatus;
use super::PartMatcher;
use super::ProposalMethod;
use super::candidates;
use super::frames;
use super::placed;
use super::prepare::Prepared;
use super::voting;

/// Rounding allowed when a computed transform acts on the synthetic fixtures' points.
const POINT_ROUNDING: f64 = 1e-9;
/// Rounding allowed when a computed rotation is compared with the fixture's rotation.
const ANGLE_ROUNDING: f64 = 1e-10;
/// The fixtures' input curve/vertex tolerance, in millimetres.
const INPUT_TOLERANCE: f64 = 1e-7;

fn count(matched: usize, total: usize) -> MatchCount {
    MatchCount { matched, total }
}

fn rigid(pose: Isometry3) -> golf_spaces::Rigid<Isometry3> {
    golf_spaces::Rigid::new(pose).expect("finite test placement")
}

fn motion() -> Isometry3 {
    Isometry3::from_parts(
        Vector3::new(21., -7., 9.),
        Rotation3::from_axis_angle(Vector3::new(1., 2., 3.).normalize(), 0.73),
    )
}

/// Completes disconnected wire and point fixtures before publication.
fn own_wires(op: &mut Operation) -> Result<(), golf_core::part::OperationError> {
    use std::collections::BTreeMap;
    let part = op.part()?;
    let points = part.vertices().map(|(key, _)| key).collect::<Vec<_>>();
    let indices: BTreeMap<_, _> = points
        .iter()
        .enumerate()
        .map(|(i, &key)| (key, i))
        .collect();
    let mut parent: Vec<_> = (0..points.len()).collect();
    for (_, edge) in part.edges() {
        let [a, b] = edge.ends();
        crate::assemble::join(&mut parent, indices[&a], indices[&b]);
    }
    let mut groups: BTreeMap<usize, Vec<_>> = BTreeMap::new();
    for (key, edge) in part.edges() {
        groups
            .entry(crate::assemble::root(&mut parent, indices[&edge.ends()[0]]))
            .or_default()
            .push(key);
    }
    let mut batch = op.batch()?;
    for (i, &point) in points.iter().enumerate() {
        if i != crate::assemble::root(&mut parent, i) {
            continue;
        }
        let contents = match groups.remove(&i) {
            Some(edges) => golf_core::part::ShellContents::Wire(
                edges
                    .iter()
                    .map(|&key| batch.edge(key))
                    .collect::<Result<_, _>>()?,
            ),
            None => golf_core::part::ShellContents::Point(batch.vertex(point)?),
        };
        let shell = batch.add_shell_contents(contents)?;
        batch.add_body(shell, vec![], None)?;
    }
    batch.materialize()?;
    Ok(())
}

fn wire(points: &[Point3], segments: &[[usize; 2]]) -> Arc<Part> {
    let mut operation =
        Operation::new(Part::new().expect("new fixture stream")).expect("idle fixture stream");
    let mut part = operation.batch().expect("fixture batch");
    let vertices = points
        .iter()
        .map(|&p| {
            part.add_vertex(p, INPUT_TOLERANCE)
                .expect("finite wire vertices")
        })
        .collect::<Vec<_>>();
    for &[from, to] in segments {
        let (line, placement) =
            Line::between(&points[from], &points[to]).expect("distinct endpoints");
        let length = line.length();
        part.add_placed_edge(
            &SpaceCurve::free(
                Curve::Line(line),
                golf_spaces::Rigid::new(placement).expect("finite placement"),
            ),
            (Umm(0.), Umm(length)),
            [vertices[from], vertices[to]],
            INPUT_TOLERANCE,
        )
        .expect("a line between the registered vertices");
    }
    part.materialize().expect("complete fixture geometry");
    own_wires(&mut operation).expect("wire and point owners");
    operation.commit().expect("accept fixture").0.into()
}

fn asymmetric_wire() -> Arc<Part> {
    wire(
        &[
            Point3::ZERO,
            Point3::new(4., 0., 0.),
            Point3::new(0., 3., 0.),
            Point3::new(0., 0., 2.),
        ],
        &[[0, 1], [0, 2], [0, 3]],
    )
}

fn single_curve(curve: Curve, range: (f64, f64), placement: Isometry3) -> Arc<Part> {
    let mut operation =
        Operation::new(Part::new().expect("new fixture stream")).expect("idle fixture stream");
    let mut part = operation.batch().expect("fixture batch");
    let curve = SpaceCurve::free(
        curve,
        golf_spaces::Rigid::new(placement).expect("finite placement"),
    );
    let ends = [range.0, range.1].map(|t| {
        part.add_vertex(curve.point(Umm(t)), INPUT_TOLERANCE)
            .expect("finite curve endpoints")
    });
    part.add_placed_edge(&curve, (Umm(range.0), Umm(range.1)), ends, INPUT_TOLERANCE)
        .expect("a curve over its recorded range");
    part.materialize().expect("complete fixture geometry");
    own_wires(&mut operation).expect("wire and point owners");
    operation.commit().expect("accept fixture").0.into()
}

fn has_transform(result: &super::PartComparison, expected: Isometry3) -> bool {
    result.alignments.iter().any(|a| {
        voting::angle(a.source_to_target, rigid(expected)) <= ANGLE_ROUNDING
            && [Point3::ZERO, Vector3::X, Vector3::Y, Vector3::Z]
                .iter()
                .all(|&p| (a.source_to_target * p).distance(expected * p) <= POINT_ROUNDING)
    })
}

#[test]
fn asymmetric_straight_edges_recover_the_source_to_target_motion_and_its_inverse() {
    let source = asymmetric_wire();
    let target = placed(&source, &motion());
    let a = PartMatcher::new(&source);
    let b = PartMatcher::new(&target);
    let forward = a
        .compare(&b, MatchOptions::default())
        .expect("valid matching options");
    assert_eq!(forward.status, MatchStatus::Supported);
    assert!(has_transform(&forward, motion()));
    assert_eq!(forward.alignments[0].coverage[0].edges, count(3, 3));
    assert_eq!(forward.alignments[0].coverage[1].edges, count(3, 3));
    assert_eq!(forward.alignments[0].support.len(), 3);
    assert!(
        forward.alignments[0]
            .support
            .iter()
            .all(|s| s.neighbor_counts == [[2, 2]; 2])
    );
    assert_eq!(forward.parts, [source.key(), target.key()]);
    let backward = b
        .compare(&a, MatchOptions::default())
        .expect("valid inverse comparison");
    assert!(has_transform(&backward, motion().inverse()));
}

#[test]
fn independently_built_and_edited_geometry_retains_the_unchanged_alignment() {
    let source = asymmetric_wire();
    let target = placed(
        &wire(
            &[
                Point3::ZERO,
                Point3::new(4., 0., 0.),
                Point3::new(0., 3., 0.),
                Point3::new(0., 0., 2.),
                Point3::new(5., 1., 2.),
            ],
            &[[0, 1], [0, 2], [0, 3], [1, 4]],
        ),
        &motion(),
    );
    assert_ne!(source.key(), target.key());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("the independent parts compare");
    assert!(has_transform(&result, motion()));
    assert_eq!(result.alignments[0].coverage[0].edges, count(3, 3));
    assert_eq!(result.alignments[0].coverage[1].edges, count(3, 4));
}

#[test]
fn curved_edges_use_their_trimmed_range_and_both_traversal_directions() {
    let circle = Circle::full(4.).expect("positive radius");
    let source = single_curve(circle.into(), (2., 7.), Isometry3::IDENTITY);
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("valid trimmed arc comparison");
    assert!(has_transform(&result, motion()));
    assert!(
        result
            .alignments
            .iter()
            .any(|a| a.support.iter().any(|s| s.reversed))
    );
    assert_eq!(result.alignments[0].coverage[0].edges, count(1, 1));
}

#[test]
fn full_circles_support_cylinders_without_seams_and_report_axial_freedom() {
    let source = crate::cylinder(2., 5.)
        .expect("positive cylinder dimensions")
        .0;
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("the cylinder compares");
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert_eq!(result.alignments[0].coverage[0].edges, count(2, 2));
    assert_eq!(result.alignments[0].coverage[0].faces, count(3, 3));
    assert!(result.alignments[0].underconstrained);
    assert_eq!(result.alignments[0].faces.len(), 3);
}

#[test]
fn analytic_scoring_distinguishes_complementary_arcs_and_accepts_reversal() {
    let circle = Circle::full(4.).expect("circle");
    let half = circle.period() / 2.;
    let first = single_curve(circle.into(), (0., half), Isometry3::IDENTITY);
    let other = single_curve(circle.into(), (half, 2. * half), Isometry3::IDENTITY);
    let score = |by| {
        let moved = golf_core::part::PlacedPart::in_frame(&first, by).expect("arc");
        super::analytic::classify(
            [
                &Prepared::prepare(&first, true),
                &Prepared::prepare(&other, true),
            ],
            [moved.view(), other.view()],
            by,
            MatchOptions::default(),
            true,
        )
        .expect("analytic evidence")
        .coverage[0]
    };
    let apart = score(golf_spaces::Rigid::IDENTITY);
    assert_eq!(apart.vertices, count(2, 2));
    assert_eq!(apart.edges, count(0, 1));
    let flip = Isometry3::from_rotation(Rotation3::from_axis_angle(
        Vector3::X,
        core::f64::consts::PI,
    ));
    assert_eq!(score(rigid(flip)).edges, count(1, 1));
}

#[test]
fn signed_sweeps_distinguish_a_reversed_arc_from_its_complement() {
    use core::f64::consts::PI;

    let half = Ellipse::full(4., 2.).expect("ellipse").period() / 2.;
    let arc = |start, span| {
        let curve = Ellipse::new(4., 2., start, span).expect("half ellipse");
        single_curve(curve.into(), (0., half), Isometry3::IDENTITY)
    };
    let first = arc(0., half);
    let reversed = arc(PI, -half);
    let complementary = arc(0., -half);
    let fit = |other: &Part| {
        PartMatcher::for_pose(&first, false)
            .compare(
                &PartMatcher::for_pose(other, false),
                MatchOptions::default(),
            )
            .expect("fit signed arcs")
    };
    assert!(has_transform(&fit(&reversed), Isometry3::IDENTITY));
    assert!(!has_transform(&fit(&complementary), Isometry3::IDENTITY));
}

#[test]
fn a_changed_circle_phase_does_not_destroy_loop_correspondence() {
    let c = Circle::full(3.).expect("positive radius");
    let period = c.period();
    let source = single_curve(c.into(), (0., period), Isometry3::IDENTITY);
    let target = single_curve(c.into(), (1., period + 1.), motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("wrapped circle ranges compare");
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert_eq!(result.alignments[0].coverage[0].edges, count(1, 1));
    assert_eq!(
        result.alignments[0].support[0].method,
        ProposalMethod::Circle
    );
}

#[test]
fn full_ellipses_keep_four_discrete_axis_sign_choices() {
    let ellipse = Ellipse::full(4., 2.).expect("positive ellipse dimensions");
    let period = ellipse.period();
    let source = single_curve(ellipse.into(), (0., period), Isometry3::IDENTITY);
    let swapped = Ellipse::full(2., 4.).expect("swapped positive axes");
    let target = single_curve(
        swapped.into(),
        (0., period),
        motion()
            * Isometry3::from_rotation(Rotation3::from_axis_angle(
                Vector3::Z,
                core::f64::consts::FRAC_PI_2,
            )),
    );
    let a = Prepared::new(&source);
    let b = Prepared::new(&target);
    let proposals = frames::proposals(
        [&a, &b],
        [0, 0],
        MatchOptions::default(),
        &mut super::MatchWork::default(),
    );
    assert_eq!(proposals.len(), 4);
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("the ellipse compares");
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert!(has_transform(&result, motion()));
    let analytic = PartMatcher::for_pose(&source, false)
        .compare(
            &PartMatcher::for_pose(&target, false),
            MatchOptions::default(),
        )
        .expect("analytic fit of the ellipse");
    assert_eq!(analytic.status, result.status);
    assert_eq!(analytic.alignments.len(), result.alignments.len());
    assert!(has_transform(&analytic, motion()));
}

#[test]
fn nurbs_samples_recover_motion_without_requiring_matching_knot_hints() {
    let curve = golf_core::nurbs::Spline::bezier(vec![
        Point3::ZERO,
        Point3::new(2., 4., 1.),
        Point3::new(5., 1., 0.),
    ])
    .expect("quadratic Bezier");
    let source = single_curve(
        Curve::Nurbs(NurbsCurve::new(curve).expect("valid NURBS")),
        (0., 1.),
        Isometry3::IDENTITY,
    );
    let elevated = golf_core::nurbs::Spline::bezier(vec![
        Point3::ZERO,
        Point3::new(4., 8., 2.) / 3.,
        Point3::new(9., 9., 2.) / 3.,
        Point3::new(5., 1., 0.),
    ])
    .expect("degree-elevated quadratic");
    let target = single_curve(
        Curve::Nurbs(NurbsCurve::new(elevated).expect("valid elevated NURBS")),
        (0., 1.),
        motion(),
    );
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("the NURBS compares");
    assert!(has_transform(&result, motion()));

    let compare = |pose| {
        crate::compare_entities(
            &target,
            &source,
            crate::CompareOptions {
                pose,
                tolerance: golf_spaces::Tolerance::Default,
            },
        )
    };
    let Err(crate::CompareError::Alignment(error)) = compare(crate::ComparePose::Fit) else {
        panic!("a spline alone has no analytic edge frame");
    };
    assert!(error.reason.contains("include_freeform"));
    let full = compare(crate::ComparePose::FitFreeform).expect("the spline supplies a frame");
    assert_eq!(full.edges.len(), 1);
    assert_eq!(full.vertices.len(), 2);
}

#[test]
fn optimized_candidate_lookup_agrees_with_brute_force_under_unequal_tolerances() {
    let source = wire(
        &[Point3::ZERO, Vector3::X, Vector3::Y * 2.],
        &[[0, 1], [0, 2]],
    );
    let target = wire(
        &[Point3::ZERO, Vector3::X * 1.001, Vector3::Y * 5.],
        &[[0, 1], [0, 2]],
    );
    let a = Prepared::new(&source);
    let mut b = Prepared::new(&target);
    b.edges[0].uncertainty = 0.001;
    let options = MatchOptions::default();
    let expected = a
        .edges
        .iter()
        .enumerate()
        .flat_map(|(i, x)| {
            b.edges
                .iter()
                .enumerate()
                .filter_map(move |(j, y)| candidates::eligible(x, y, options).then_some([i, j]))
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(expected, BTreeSet::from([[0, 0]]));
    let actual = candidates::pairs([&a, &b], options)
        .filter(|&[i, j]| candidates::eligible(&a.edges[i], &b.edges[j], options))
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected);
}

#[test]
fn zero_limits_are_explicit_and_empty_inputs_do_not_invent_identity() {
    let empty = Arc::new(Part::new().expect("empty stream"));
    let result = PartMatcher::new(&empty)
        .compare(&PartMatcher::new(&empty), MatchOptions::default())
        .expect("empty comparison is valid");
    assert_eq!(result.status, MatchStatus::InsufficientEvidence);
    assert_eq!(result.alignments.len(), 0);
    assert!(!result.work.exhausted());
    let source = asymmetric_wire();
    let result = PartMatcher::new(&source)
        .compare(
            &PartMatcher::new(&source),
            MatchOptions {
                max_pairs: 0,
                ..MatchOptions::default()
            },
        )
        .expect("zero is a work limit");
    assert!(result.work.pairs_limited);
    assert_eq!(result.work.pairs, 0);
}

#[test]
fn isolated_lines_and_unrelated_curves_do_not_gain_a_fallback_identity() {
    let line = wire(&[Point3::ZERO, Vector3::X], &[[0, 1]]);
    let moved = placed(&line, &motion());
    let result = PartMatcher::new(&line)
        .compare(&PartMatcher::new(&moved), MatchOptions::default())
        .expect("unsupported line alignment still reports");
    assert_eq!(result.status, MatchStatus::InsufficientEvidence);
    let different = wire(&[Point3::ZERO, Vector3::X * 3.], &[[0, 1]]);
    let result = PartMatcher::new(&line)
        .compare(&PartMatcher::new(&different), MatchOptions::default())
        .expect("unrelated lines compare");
    assert_eq!(result.alignments.len(), 0);
}

#[test]
fn small_real_translation_is_preserved_and_same_frame_identity_is_supported() {
    let source = asymmetric_wire();
    let movement = Isometry3::translation(0.0001, 0., 0.);
    let target = placed(&source, &movement);
    let a = PartMatcher::new(&source);
    let result = a
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("small motion");
    assert!(has_transform(&result, movement));
    assert_ne!(
        result.alignments[0].source_to_target,
        golf_spaces::Rigid::IDENTITY
    );
    let identity = a
        .compare(&a, MatchOptions::default())
        .expect("same frame comparison");
    assert_eq!(
        identity.alignments[0].source_to_target,
        golf_spaces::Rigid::IDENTITY
    );
}

#[test]
fn prepared_reuse_and_fresh_preparation_agree_and_keep_face_domains() {
    let source = asymmetric_wire();
    let target = placed(&source, &motion());
    let a = PartMatcher::new(&source);
    let b = PartMatcher::new(&target);
    let once = a
        .compare(&b, MatchOptions::default())
        .expect("first comparison");
    let again = a
        .compare(&b, MatchOptions::default())
        .expect("reused comparison");
    let fresh = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("fresh comparison");
    let summary = |r: &super::PartComparison| {
        (
            r.work,
            r.alignments
                .iter()
                .map(|a| (a.source_to_target, a.coverage, a.support.clone()))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(summary(&once), summary(&again));
    assert_eq!(summary(&once), summary(&fresh));
    let box_part = crate::cuboid(2., 3., 4.)
        .expect("positive box dimensions")
        .0;
    let domains = || {
        box_part
            .faces()
            .map(|(key, _)| {
                box_part
                    .face(key)
                    .expect("the face exists")
                    .domain()
                    .expect("the box face has a domain")
            })
            .collect::<Vec<_>>()
    };
    let before = domains();
    let matcher = PartMatcher::new(&box_part);
    assert_eq!(matcher.preparation().prepared, 12);
    assert!(
        domains()
            .iter()
            .zip(&before)
            .all(|(after, before)| Arc::ptr_eq(after, before))
    );
}

#[test]
fn invalid_options_are_errors_even_for_empty_parts() {
    let part = Arc::new(Part::new().expect("empty stream"));
    for position_slack in [f64::NAN, f64::INFINITY, -1.] {
        assert!(
            PartMatcher::new(&part)
                .compare(
                    &PartMatcher::new(&part),
                    MatchOptions {
                        position_slack,
                        ..MatchOptions::default()
                    }
                )
                .is_err()
        );
    }
}

#[test]
fn modified_edge_lengths_keep_partial_correspondence() {
    let source = asymmetric_wire();
    let target = placed(
        &wire(
            &[
                Point3::ZERO,
                Vector3::X * 4.,
                Vector3::Y * 3.,
                Vector3::Z * 5.,
            ],
            &[[0, 1], [0, 2], [0, 3]],
        ),
        &motion(),
    );
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("an extended edge compares");
    assert!(has_transform(&result, motion()));
    assert_eq!(result.alignments[0].coverage[0].edges, count(2, 3));
    assert_eq!(result.alignments[0].coverage[0].partial_edges, 1);
    let extended = source.edges().last().expect("the z edge").0;
    assert!(
        result.alignments[0]
            .mapping
            .edge(0, extended)
            .expect("the edge was classified")
            .along
            .iter()
            .any(|a| matches!(a, crate::EdgeAlong::Part { .. }))
    );
}

#[test]
fn reversing_incident_edge_parameterizations_keeps_outward_neighbor_frames() {
    let source = asymmetric_wire();
    let target = placed(
        &wire(
            &[
                Point3::ZERO,
                Vector3::X * 4.,
                Vector3::Y * 3.,
                Vector3::Z * 2.,
            ],
            &[[1, 0], [2, 0], [3, 0]],
        ),
        &motion(),
    );
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("reversed parameterizations compare");
    assert!(has_transform(&result, motion()));
    assert_eq!(result.alignments[0].coverage[0].edges, count(3, 3));
}

#[test]
fn canceled_aggregate_directions_use_individual_neighbors_and_keep_both_symmetries() {
    let source = wire(
        &[Point3::ZERO, Vector3::X * 4., Vector3::Y, -Vector3::Y],
        &[[0, 1], [0, 2], [0, 3]],
    );
    let target = placed(&source, &motion());
    let a = Prepared::new(&source);
    let b = Prepared::new(&target);
    let proposals = frames::proposals(
        [&a, &b],
        [0, 0],
        MatchOptions::default(),
        &mut super::MatchWork::default(),
    );
    assert_eq!(proposals.len(), 4);
    assert!(
        proposals
            .iter()
            .all(|p| p.method == ProposalMethod::NeighborPair)
    );
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("individual neighbors recover the two symmetric poses");
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert_eq!(result.alignments.len(), 2);
    assert!(has_transform(&result, motion()));
    assert!(
        result
            .alignments
            .iter()
            .all(|a| a.coverage[0].edges == count(3, 3))
    );
}

#[test]
fn a_straight_nurbs_keeps_the_sampled_neighbor_fallback() {
    let curve = Curve::Nurbs(
        NurbsCurve::new(
            golf_core::nurbs::Spline::bezier(vec![Point3::ZERO, Vector3::X * 2., Vector3::X * 4.])
                .expect("a straight quadratic"),
        )
        .expect("valid NURBS"),
    );
    let mut operation =
        Operation::new(Part::new().expect("new fixture stream")).expect("idle fixture stream");
    let mut independent = operation.batch().expect("fixture batch");
    let points = [
        Point3::ZERO,
        Vector3::X * 4.,
        Vector3::Y * 3.,
        Vector3::Z * 2.,
    ];
    let vertices = points.map(|p| {
        independent
            .add_vertex(p, INPUT_TOLERANCE)
            .expect("finite vertices")
    });
    independent
        .add_placed_edge(
            &SpaceCurve::free(curve, golf_spaces::Rigid::IDENTITY),
            (Umm(0.), Umm(1.)),
            [vertices[0], vertices[1]],
            INPUT_TOLERANCE,
        )
        .expect("straight NURBS edge");
    for to in [2, 3] {
        let (line, placement) = Line::between(&points[0], &points[to]).expect("nonzero line");
        independent
            .add_placed_edge(
                &SpaceCurve::free(
                    line.into(),
                    golf_spaces::Rigid::new(placement).expect("finite placement"),
                ),
                (Umm(0.), Umm(line.length())),
                [vertices[0], vertices[to]],
                INPUT_TOLERANCE,
            )
            .expect("the other branch");
    }
    independent.materialize().expect("complete fixture");
    own_wires(&mut operation).expect("wire and point owners");
    let independent = operation.commit().expect("accept fixture").0;
    let target = placed(&independent, &motion());
    let a = Prepared::new(&independent);
    let b = Prepared::new(&target);
    let proposals = frames::proposals(
        [&a, &b],
        [0, 0],
        MatchOptions::default(),
        &mut super::MatchWork::default(),
    );
    assert!(
        proposals
            .iter()
            .any(|p| p.method == ProposalMethod::SampledNeighbors)
    );
}

#[test]
fn clustering_uses_a_fixed_representative_and_canonicalizes_quaternion_sign() {
    let source = asymmetric_wire();
    let a = Prepared::new(&source);
    let options = MatchOptions::default();
    let template = frames::proposals([&a, &a], [0, 0], options, &mut super::MatchWork::default())
        .into_iter()
        .next()
        .expect("a line frame");
    let proposals = [0., 0.75, 1.5]
        .map(|share| super::frames::Proposal {
            transform: rigid(Isometry3::translation(
                options.vote_distance * share,
                0.,
                0.,
            )),
            ..template.clone()
        })
        .to_vec();
    let mut work = super::MatchWork::default();
    let clusters = voting::cluster(proposals, [&a, &a], options, &mut work);
    assert_eq!(clusters.len(), 2);
    assert_eq!(clusters[0].proposals.len(), 2);
    assert_eq!(clusters[0].votes(), 1);
    let positive = motion();
    let negative = Isometry3::from_parts(
        positive.translation,
        Rotation3::from_array(positive.rotation.to_array().map(|x| -x)),
    );
    assert_eq!(
        voting::canonical(rigid(positive)),
        voting::canonical(rigid(negative))
    );
}

#[test]
fn diagnostic_examples_are_bounded_while_rejection_counts_remain_exact() {
    let mut points = Vec::new();
    let mut segments = Vec::new();
    for y in 0..10 {
        let i = points.len();
        points.extend([Vector3::Y * y as f64, Vector3::Y * y as f64 + Vector3::X]);
        segments.push([i, i + 1]);
    }
    let source = wire(&points, &segments);
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("many unsupported line frames still report");
    assert_eq!(
        result.preparation[0].issue_counts,
        vec![(super::MatchIssueKind::NoFrame, 100)]
    );
    assert_eq!(result.preparation[0].issues.len(), super::ISSUE_LIMIT);
}

#[test]
fn all_work_limits_report_incompleteness_without_changing_prepared_evidence() {
    let source = asymmetric_wire();
    let target = placed(&source, &motion());
    let a = PartMatcher::new(&source);
    let b = PartMatcher::new(&target);
    let proposals = a
        .compare(
            &b,
            MatchOptions {
                max_proposals: 0,
                ..MatchOptions::default()
            },
        )
        .expect("zero proposal budget");
    assert_eq!(proposals.work.proposals, 0);
    assert!(proposals.work.proposals_limited);
    let verification = a
        .compare(
            &b,
            MatchOptions {
                max_verifications: 0,
                ..MatchOptions::default()
            },
        )
        .expect("zero verification budget");
    assert_eq!(verification.work.verified, 0);
    assert!(verification.work.verification_limited);
    let witnesses = a
        .compare(
            &b,
            MatchOptions {
                max_witness_checks: 0,
                ..MatchOptions::default()
            },
        )
        .expect("zero witness budget");
    assert_eq!(witnesses.work.witness_checks, 0);
    assert!(witnesses.work.witnesses_limited);
    let votes = a
        .compare(
            &b,
            MatchOptions {
                max_vote_checks: 0,
                ..MatchOptions::default()
            },
        )
        .expect("zero voting budget");
    assert_eq!(votes.work.vote_checks, 0);
    assert!(votes.work.votes_limited);
    assert_eq!(a.preparation().issues.len(), 0);
}

#[test]
fn distinctive_edges_are_tried_before_repeated_features_exhaust_the_pair_budget() {
    let mut points = vec![
        Point3::ZERO,
        Vector3::X * 4.,
        Vector3::Y * 3.,
        Vector3::Z * 2.,
    ];
    let mut segments = vec![[0, 1], [0, 2], [0, 3]];
    for y in 20..40 {
        let start = points.len();
        points.extend([Vector3::Y * y as f64, Vector3::Y * y as f64 + Vector3::X]);
        segments.push([start, start + 1]);
    }
    let source = wire(&points, &segments);
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(
            &PartMatcher::new(&target),
            MatchOptions {
                max_pairs: 3,
                ..MatchOptions::default()
            },
        )
        .expect("a bounded repeated-feature comparison");
    assert_eq!(result.work.pairs, 3);
    assert!(result.work.pairs_limited);
    assert!(has_transform(&result, motion()));
    assert_eq!(result.alignments[0].coverage[0].edges, count(23, 23));
}

#[test]
fn versions_in_one_stream_are_prepared_as_distinct_snapshots() {
    let source = asymmetric_wire();
    let live = Arc::try_unwrap(source).expect("one fixture owner");
    let source = live.snapshot().expect("complete part snapshot");
    let a = PartMatcher::new(&source);
    let mut operation = Operation::new(live).expect("start the edit");
    let mut changed = operation.batch().expect("append batch");
    let ends = [Vector3::splat(10.), Vector3::splat(11.)].map(|p| {
        changed
            .add_vertex(p, INPUT_TOLERANCE)
            .expect("new vertices")
    });
    let (line, placement) =
        Line::between(&Vector3::splat(10.), &Vector3::splat(11.)).expect("distinct points");
    let edge = changed
        .add_placed_edge(
            &SpaceCurve::free(
                line.into(),
                golf_spaces::Rigid::new(placement).expect("finite placement"),
            ),
            (Umm(0.), Umm(line.length())),
            ends,
            INPUT_TOLERANCE,
        )
        .expect("new independent edge");
    let wire = changed
        .add_shell_contents(golf_core::part::ShellContents::Wire(vec![edge]))
        .expect("test wire");
    changed.add_body(wire, vec![], None).expect("wire owner");
    changed.materialize().expect("append complete edge");
    let changed = operation.commit().expect("accept version").0;
    assert_eq!(source.key().stream(), changed.key().stream());
    assert_ne!(source.key(), changed.key());
    let b = PartMatcher::new(&changed);
    assert_eq!(a.preparation().edges, 3);
    assert_eq!(b.preparation().edges, 4);
    let result = a
        .compare(&b, MatchOptions::default())
        .expect("distinct borrowed snapshots");
    assert_eq!(result.alignments[0].coverage[0].edges, count(3, 3));
    assert_eq!(result.alignments[0].coverage[1].edges, count(3, 4));
}

#[test]
fn nonempty_parts_without_edges_and_unsupported_curves_have_visible_preparation_limits() {
    let sphere = crate::sphere(2.).expect("positive sphere radius").0;
    let sphere_result = PartMatcher::new(&sphere)
        .compare(&PartMatcher::new(&sphere), MatchOptions::default())
        .expect("edge-free part comparison");
    assert_eq!(sphere_result.status, MatchStatus::InsufficientEvidence);
    assert_eq!(sphere_result.preparation[0].edges, 0);
    assert_eq!(sphere_result.preparation[0].faces, 1);
    let curve = Curve::Polyline(
        golf_core::geometry::Polyline::new(vec![Point3::ZERO, Vector3::X, Vector3::X + Vector3::Y])
            .expect("a polyline"),
    );
    let span = curve.span();
    let part = single_curve(curve, (0., span), Isometry3::IDENTITY);
    let matcher = PartMatcher::new(&part);
    assert_eq!(
        matcher.preparation().issue_counts,
        vec![(super::MatchIssueKind::UnsupportedCurve, 1)]
    );
    assert_eq!(
        matcher
            .compare(&matcher, MatchOptions::default())
            .expect("unsupported geometry reports")
            .status,
        MatchStatus::InsufficientEvidence
    );
}

#[test]
fn identical_isolated_lines_keep_their_unresolved_rotation() {
    let part = wire(&[Point3::ZERO, Vector3::X], &[[0, 1]]);
    let result = PartMatcher::new(&part)
        .compare(&PartMatcher::new(&part), MatchOptions::default())
        .expect("same-frame line comparison");
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert!(result.alignments[0].underconstrained);
    assert_eq!(
        result.alignments[0].source_to_target,
        golf_spaces::Rigid::IDENTITY
    );
}

#[test]
fn a_missing_face_domain_keeps_the_alignment_but_marks_classification_incomplete() {
    let source = crate::cuboid(2., 3., 4.).expect("a box").0;
    let live_source = source;
    let source = live_source.snapshot().expect("complete part snapshot");
    let face = source.faces().next().expect("first face").0;
    let mut operation = Operation::new(live_source).expect("start the edit");
    let mut batch = operation.batch().expect("boundary batch");
    let reference = batch.face(face).expect("existing face");
    batch
        .set_face_loops(reference, Vec::new())
        .expect("empty boundary");
    let result = batch.materialize().expect("all referenced records exist");
    let face = result.face(reference).expect("replacement face");
    let target = operation.commit().expect("accept open model").0;
    assert!(
        target
            .face(face)
            .expect("the face remains")
            .domain()
            .is_err()
    );
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("malformed face geometry is reported");
    assert_eq!(
        result.preparation[1].issue_counts,
        vec![(super::MatchIssueKind::FaceDomain, 1)]
    );
    assert!(result.alignments.iter().all(|a| !a.complete));
    assert!(!result.alignments.is_empty());
}

#[test]
fn frame_recovery_uses_local_witnesses_under_a_large_shared_coordinate_offset() {
    /// Rounding of point evaluation and frame construction near coordinates of ten million mm.
    const LARGE_ROUNDING: f64 = 1e-7;
    let source = placed(&asymmetric_wire(), &Isometry3::translation(1e7, -1e7, 1e7));
    let mut target = source.fork().expect("independent fixture placement").0;
    target
        .edit(|op| op.move_by(&motion()))
        .expect("rigid fixture placement");
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("a large common offset");
    assert_eq!(result.status, MatchStatus::Supported);
    let best = result.alignments.first().expect("a verified alignment");
    for (key, _) in source.vertices() {
        let p = source
            .vertex_query(key)
            .expect("wire vertex")
            .point()
            .expect("placed vertex")
            .raw();
        assert!((best.source_to_target * p).distance(motion() * p) <= LARGE_ROUNDING);
    }
    assert_eq!(best.coverage[0].edges, count(3, 3));
}

#[test]
fn reordered_records_and_a_half_turn_preserve_the_geometric_alignment() {
    let source = asymmetric_wire();
    let movement = Isometry3::from_parts(
        Vector3::new(7., 3., -2.),
        Rotation3::from_axis_angle(Vector3::Z, core::f64::consts::PI),
    );
    let target = placed(
        &wire(
            &[
                Vector3::Z * 2.,
                Point3::ZERO,
                Vector3::X * 4.,
                Vector3::Y * 3.,
            ],
            &[[0, 1], [3, 1], [1, 2]],
        ),
        &movement,
    );
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("reordered half-turn geometry compares");
    assert!(has_transform(&result, movement));
    assert_eq!(result.alignments[0].coverage[0].edges, count(3, 3));
    assert_eq!(result.status, MatchStatus::Supported);
}

#[test]
fn reflections_and_scale_changes_do_not_gain_full_rigid_correspondence() {
    let source = asymmetric_wire();
    let targets = [
        wire(
            &[
                Point3::ZERO,
                -Vector3::X * 4.,
                Vector3::Y * 3.,
                Vector3::Z * 2.,
            ],
            &[[0, 1], [0, 2], [0, 3]],
        ),
        wire(
            &[
                Point3::ZERO,
                Vector3::X * 8.,
                Vector3::Y * 6.,
                Vector3::Z * 4.,
            ],
            &[[0, 1], [0, 2], [0, 3]],
        ),
    ];
    for target in targets {
        let result = PartMatcher::new(&source)
            .compare(&PartMatcher::new(&target), MatchOptions::default())
            .expect("rigid comparison of noncongruent geometry");
        assert!(
            !result
                .alignments
                .iter()
                .any(|a| a.coverage[0].edges == count(3, 3) && a.coverage[1].edges == count(3, 3))
        );
    }
}

#[test]
fn numerical_resolution_below_the_requested_slack_is_reported_as_incomplete() {
    let source = placed(
        &asymmetric_wire(),
        &Isometry3::translation(1e12, -1e12, 1e12),
    );
    let mut target = source.fork().expect("independent fixture placement").0;
    target
        .edit(|op| op.move_by(&motion()))
        .expect("rigid fixture placement");
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("insufficient numerical precision is a report, not a request error");
    assert!(
        result.preparation[0]
            .issue_counts
            .iter()
            .any(|(kind, _)| *kind == super::MatchIssueKind::NumericalResolution)
    );
    assert!(result.alignments.iter().all(|a| !a.complete));
}

#[test]
fn a_nominated_start_that_fails_its_witness_check_falls_through_to_the_other_end() {
    let source = wire(
        &[
            Point3::ZERO,
            Vector3::X * 4.,
            Vector3::Y,
            Vector3::X * 4. + Vector3::Y,
            Vector3::X * 4. + Vector3::Z,
        ],
        &[[0, 1], [0, 2], [1, 3], [1, 4]],
    );
    let target = placed(
        &wire(
            &[
                Point3::ZERO,
                Vector3::X * 4.,
                Vector3::new(0.0001, 1., 0.),
                Vector3::X * 4. + Vector3::Y,
                Vector3::X * 4. + Vector3::Z,
            ],
            &[[0, 1], [0, 2], [1, 3], [1, 4]],
        ),
        &motion(),
    );
    let a = Prepared::new(&source);
    let b = Prepared::new(&target);
    let options = MatchOptions {
        angle_slack: 0.001,
        ..MatchOptions::default()
    };
    let proposals = frames::proposals([&a, &b], [0, 0], options, &mut super::MatchWork::default());
    let aggregate = proposals
        .iter()
        .filter(|p| p.method == ProposalMethod::Neighbors)
        .collect::<Vec<_>>();
    assert_eq!(aggregate.len(), 1);
    assert_eq!(aggregate[0].endpoints, Some([1, 1]));
    assert!(voting::angle(proposals[0].transform, rigid(motion())) <= ANGLE_ROUNDING);
}

#[test]
fn surface_defined_arcs_use_their_free_geometry_without_applying_placement_twice() {
    let mut operation =
        Operation::new(Part::new().expect("new fixture stream")).expect("idle fixture stream");
    let mut source = operation.batch().expect("fixture batch");
    let surface = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
        golf_spaces::Rigid::new(Isometry3::translation(2., 3., 4.)).expect("finite placement"),
    ));
    let curve = SpaceCurve::on_surface(
        surface,
        golf_core::geometry::Pcurve::new(
            Curve::Circle(Circle::full(3.).expect("positive radius")),
            golf_spaces::Rigid::new(golf_spaces::Isometry2::translation(5., 6.))
                .expect("finite pcurve placement"),
        ),
    )
    .expect("an arc on a plane");
    let range = (Umm(1.), Umm(5.));
    let ends = [range.0, range.1].map(|t| {
        source
            .add_vertex(curve.point(t), INPUT_TOLERANCE)
            .expect("finite raised curve endpoints")
    });
    source
        .add_placed_edge(&curve, range, ends, INPUT_TOLERANCE)
        .expect("surface-defined edge");
    source.materialize().expect("complete supported edge");
    own_wires(&mut operation).expect("wire and point owners");
    let source = operation.commit().expect("accept fixture").0;
    assert!(
        source
            .edges()
            .next()
            .expect("an edge")
            .1
            .curve_data()
            .supporting_surface()
            .is_some()
    );
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("a surface-defined arc compares");
    assert!(has_transform(&result, motion()));
    assert_eq!(result.alignments[0].coverage[0].edges, count(1, 1));
}

#[test]
fn incompatible_nurbs_parameter_shares_report_no_evidence_instead_of_an_unrelated_part() {
    let source_curve = golf_core::nurbs::Spline::bezier(vec![
        Point3::ZERO,
        Point3::new(2., 4., 1.),
        Point3::new(5., 1., 0.),
    ])
    .expect("a quadratic curve");
    let target_curve = golf_core::nurbs::Spline::bezier(vec![
        Point3::ZERO,
        Point3::ZERO,
        Point3::new(2., 4., 1.) / 3.,
        Point3::new(2., 4., 1.),
        Point3::new(5., 1., 0.),
    ])
    .expect("the same quadratic locus parameterized by the square of the share");
    let source = single_curve(
        Curve::Nurbs(NurbsCurve::new(source_curve).expect("source NURBS")),
        (0., 1.),
        Isometry3::IDENTITY,
    );
    let target = single_curve(
        Curve::Nurbs(NurbsCurve::new(target_curve).expect("target NURBS")),
        (0., 1.),
        motion(),
    );
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("a representation limit is not a request error");
    assert_eq!(result.status, MatchStatus::InsufficientEvidence);
    assert_eq!(result.alignments.len(), 0);
    assert_eq!(result.work.pairs, 0);
    assert_eq!(result.preparation[0].issue_counts, Vec::new());
    assert!(
        result.preparation[1]
            .issue_counts
            .iter()
            .any(|(kind, _)| *kind == super::MatchIssueKind::NoTangent)
    );
}

#[test]
fn repeated_edges_do_not_let_identity_starve_a_supported_motion() {
    let mut points = vec![
        Point3::ZERO,
        Vector3::X * 4.,
        Vector3::Y * 3.,
        Vector3::Z * 2.,
    ];
    let mut segments = vec![[0, 1], [0, 2], [0, 3]];
    for y in 20..340 {
        let start = points.len();
        points.extend([Vector3::Y * y as f64, Vector3::Y * y as f64 + Vector3::X]);
        segments.push([start, start + 1]);
    }
    let source = wire(&points, &segments);
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("repeated edges compare within bounded work");
    assert!(has_transform(&result, motion()));
    assert_eq!(result.alignments[0].coverage[0].edges, count(323, 323));
}

fn circles(centres: &[Point3], phases: &[f64], movement: Isometry3) -> Arc<Part> {
    let placements = centres
        .iter()
        .zip(phases)
        .map(|(&centre, &phase)| {
            movement * Isometry3::from_parts(centre, Rotation3::from_axis_angle(Vector3::Z, phase))
        })
        .collect::<Vec<_>>();
    placed_circles(&placements)
}

fn placed_circles(placements: &[Isometry3]) -> Arc<Part> {
    let mut operation =
        Operation::new(Part::new().expect("new fixture stream")).expect("idle fixture stream");
    let mut part = operation.batch().expect("fixture batch");
    for (i, &placement) in placements.iter().enumerate() {
        let circle = Circle::full((i + 1) as f64).expect("positive circle radius");
        let period = circle.period();
        let curve = SpaceCurve::free(
            circle.into(),
            golf_spaces::Rigid::new(placement).expect("finite placement"),
        );
        let vertex = part
            .add_vertex(curve.point(Umm(0.)), INPUT_TOLERANCE)
            .expect("finite circle endpoint");
        part.add_placed_edge(&curve, (Umm(0.), Umm(period)), [vertex; 2], INPUT_TOLERANCE)
            .expect("a full circular edge");
    }
    part.materialize().expect("complete fixture geometry");
    own_wires(&mut operation).expect("wire and point owners");
    operation.commit().expect("accept fixture").0.into()
}

#[test]
fn circle_centres_recover_motion_despite_independent_parameter_origins() {
    let centres = [Point3::ZERO, Vector3::X * 8., Vector3::Y * 5.];
    let source = circles(&centres, &[0.; 3], Isometry3::IDENTITY);
    let target = circles(&centres, &[0.3, 0.6, 0.9], motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("circles with independently chosen parameter origins compare");
    assert!(has_transform(&result, motion()));
    assert_eq!(result.alignments[0].coverage[0].edges, count(3, 3));
    assert!(!result.alignments[0].underconstrained);
}

#[test]
fn circle_normals_and_oblique_centre_displacement_determine_the_motion() {
    let centres = [Point3::ZERO, Vector3::new(8., 0., 2.)];
    let source = circles(&centres, &[0.; 2], Isometry3::IDENTITY);
    let target = circles(&centres, &[0.3, 0.6], motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("independent normal and displacement constrain rotation");
    assert!(has_transform(&result, motion()));
    assert_eq!(result.alignments[0].coverage[0].edges, count(2, 2));
    assert!(!result.alignments[0].underconstrained);
    assert_eq!(result.status, MatchStatus::Supported);
}

#[test]
fn adding_and_removing_a_shared_vertex_branch_preserves_unchanged_edges() {
    let source = asymmetric_wire();
    let target = placed(
        &wire(
            &[
                Point3::ZERO,
                Vector3::X * 4.,
                Vector3::Y * 3.,
                Vector3::Z * 2.,
                Vector3::new(5., 1., 2.),
            ],
            &[[0, 1], [0, 2], [0, 3], [0, 4]],
        ),
        &motion(),
    );
    let a = PartMatcher::new(&source);
    let b = PartMatcher::new(&target);
    let forward = a
        .compare(&b, MatchOptions::default())
        .expect("an added incident edge");
    assert!(has_transform(&forward, motion()));
    assert_eq!(forward.alignments[0].coverage[0].edges, count(3, 3));
    assert_eq!(forward.alignments[0].coverage[1].edges, count(3, 4));
    let backward = b
        .compare(&a, MatchOptions::default())
        .expect("a removed incident edge");
    assert!(has_transform(&backward, motion().inverse()));
    assert_eq!(backward.alignments[0].coverage[0].edges, count(3, 4));
}

#[test]
fn a_cuboid_keeps_all_four_full_symmetries_without_exhausting_verification() {
    let source = crate::cuboid(2., 3., 4.)
        .expect("distinct box dimensions")
        .0;
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("a moved cuboid compares");
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert_eq!(result.alignments.len(), 4);
    assert_eq!(result.work.verified, 4);
    assert!(!result.work.exhausted());
    assert!(
        result
            .alignments
            .iter()
            .all(|a| a.coverage[0].edges == count(12, 12))
    );
}

#[test]
fn circle_and_neighbor_constraint_searches_respect_their_frame_limit() {
    let source = asymmetric_wire();
    let target = placed(
        &wire(
            &[
                Point3::ZERO,
                Vector3::X * 4.,
                Vector3::Y * 3.,
                Vector3::Z * 2.,
                Vector3::new(5., 1., 2.),
            ],
            &[[0, 1], [0, 2], [0, 3], [0, 4]],
        ),
        &motion(),
    );
    let circle_centres = [Point3::ZERO, Vector3::X * 8., Vector3::Y * 5.];
    let circle_source = circles(&circle_centres, &[0.; 3], Isometry3::IDENTITY);
    let circle_target = circles(&circle_centres, &[0.3, 0.6, 0.9], motion());
    for (a, b) in [(&source, &target), (&circle_source, &circle_target)] {
        for limit in [0, 1] {
            let result = PartMatcher::new(a)
                .compare(
                    &PartMatcher::new(b),
                    MatchOptions {
                        max_frame_checks: limit,
                        ..MatchOptions::default()
                    },
                )
                .expect("bounded additional frame search");
            assert_eq!(result.work.frame_checks, limit);
            assert!(result.work.frames_limited);
            assert!(result.work.exhausted());
        }
    }
}

#[test]
fn limiting_identity_checks_does_not_change_the_fitted_motion() {
    let source = asymmetric_wire();
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(
            &PartMatcher::new(&target),
            MatchOptions {
                max_identity_checks: 0,
                ..MatchOptions::default()
            },
        )
        .expect("identity has its own work limit");
    assert_eq!(result.work.identity_checks, 0);
    assert!(!result.work.identity_limited);
    assert!(!result.work.witnesses_limited);
    assert!(has_transform(&result, motion()));
}

#[test]
fn perpendicular_circle_normals_fix_rotation_at_a_common_centre() {
    let source = placed_circles(&[
        Isometry3::IDENTITY,
        Isometry3::from_rotation(Rotation3::from_axis_angle(
            Vector3::Y,
            core::f64::consts::FRAC_PI_2,
        )),
    ]);
    let placements = [
        Isometry3::IDENTITY,
        Isometry3::from_rotation(Rotation3::from_axis_angle(
            Vector3::Y,
            core::f64::consts::FRAC_PI_2,
        )),
    ];
    let target = placed_circles(&[0, 1].map(|i| {
        motion()
            * placements[i]
            * Isometry3::from_rotation(Rotation3::from_axis_angle(Vector3::Z, 0.3 * (i + 1) as f64))
    }));
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("perpendicular circular loci constrain rotation");
    assert!(has_transform(&result, motion()));
    assert!(!result.alignments[0].underconstrained);
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert_eq!(
        result
            .alignments
            .iter()
            .filter(|a| a.coverage[0].edges == count(2, 2))
            .count(),
        4
    );
}

#[test]
fn projection_failures_belong_to_the_alignment_and_count_failed_queries() {
    let source = single_curve(
        Circle::full(1.).expect("positive radius").into(),
        (0., core::f64::consts::PI),
        Isometry3::IDENTITY,
    );
    let prepared = Prepared::new(&source);
    let options = MatchOptions {
        position_slack: 2.,
        chord_slack: 2.,
        ..MatchOptions::default()
    };
    let mut result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&source), options)
        .expect("broad positional tolerance is valid");
    result.alignments.clear();
    result.work = super::MatchWork::default();
    let transform = rigid(Isometry3::translation(-1., 0., 0.));
    let mut proposals = frames::proposals(
        [&prepared, &prepared],
        [0, 0],
        options,
        &mut super::MatchWork::default(),
    );
    let mut proposal = proposals.pop().expect("the semicircle supplies a frame");
    proposal.transform = transform;
    super::verify::alignments(
        [&prepared, &prepared],
        vec![voting::Cluster {
            transform,
            proposals: vec![proposal],
        }],
        options,
        &mut result,
    )
    .expect("ambiguous projection is reported");
    let alignment = result
        .alignments
        .first()
        .expect("the broad tolerance retains this alignment");
    assert!(!alignment.complete);
    for side in [0, 1] {
        assert_eq!(alignment.issues[side].len(), 1);
        assert_eq!(
            alignment.issues[side][0].kind,
            super::MatchIssueKind::Projection
        );
        assert_eq!(result.preparation[side].issue_counts, Vec::new());
    }
}

#[test]
fn changed_neighbor_direction_keeps_the_motion_of_the_unchanged_edges() {
    let source = asymmetric_wire();
    let target = placed(
        &wire(
            &[
                Point3::ZERO,
                Vector3::X * 4.,
                Vector3::Y * 3.,
                -Vector3::Z * 2.,
            ],
            &[[0, 1], [0, 2], [0, 3]],
        ),
        &motion(),
    );
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("unchanged neighbors remain usable despite an aggregate frame");
    assert!(has_transform(&result, motion()));
    assert_eq!(result.alignments[0].coverage[0].edges, count(2, 3));
}

fn polygon_wire(sides: usize) -> Arc<Part> {
    let points = [0., 3.]
        .into_iter()
        .flat_map(|z| {
            (0..sides).map(move |i| {
                let angle = core::f64::consts::TAU * i as f64 / sides as f64;
                {
                    let (sin, cos) = golf_spaces::real::sin_cos(angle);
                    Point3::new(10. * cos, 10. * sin, z)
                }
            })
        })
        .collect::<Vec<_>>();
    let segments = (0..sides)
        .flat_map(|i| {
            [
                [i, (i + 1) % sides],
                [i + sides, (i + 1) % sides + sides],
                [i, i + sides],
            ]
        })
        .collect::<Vec<_>>();
    wire(&points, &segments)
}

#[test]
fn moved_octagonal_edges_finish_the_identity_and_symmetry_search() {
    let source = polygon_wire(8);
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("octagonal symmetry compares");
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert_eq!(
        result
            .alignments
            .iter()
            .filter(|a| a.coverage[0].edges == count(24, 24))
            .count(),
        16
    );
    assert!(!result.work.exhausted(), "{:?}", result.work);
}

#[test]
fn screening_symmetric_prisms_does_not_consume_the_witness_budget() {
    let source = polygon_wire(60);
    let target = placed(&source, &motion());
    let options = MatchOptions {
        max_verifications: 2,
        ..MatchOptions::default()
    };
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), options)
        .expect("a bounded symmetry report");
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert_eq!(result.alignments.len(), 2);
    assert_eq!(result.work.verified, 2);
    assert!(!result.work.witnesses_limited);
    assert!(
        result
            .alignments
            .iter()
            .all(|a| a.coverage[0].edges == count(180, 180))
    );
}

fn perforated_plate(side: usize) -> Arc<Part> {
    let mut source = crate::cuboid(40., 40., 2.).expect("a plate").0;
    for x in 0..side {
        for y in 0..side {
            let tool = placed(
                &crate::cylinder(0.8, 4.).expect("a hole tool").0,
                &Isometry3::translation(4. + x as f64 * 4., 4. + y as f64 * 4., -1.),
            );
            crate::boolean(&mut source, &tool, crate::BooleanOp::Cut)
                .expect("an independent through hole");
        }
    }
    source.into()
}

#[test]
fn ordinary_perforated_plates_complete_without_exhausting_search_limits() {
    for side in [2, 4, 6] {
        let source = perforated_plate(side);
        let target = placed(&source, &motion());
        let result = PartMatcher::new(&source)
            .compare(&PartMatcher::new(&target), MatchOptions::default())
            .expect("a moved perforated plate");
        assert!(has_transform(&result, motion()));
        let edges = source.edges().count();
        assert_eq!(result.alignments[0].coverage[0].edges, count(edges, edges));
        assert!(!result.work.exhausted(), "{side}: {:?}", result.work);
    }
}

#[test]
fn indexed_identity_handles_independent_reversed_edge_records() {
    let source = wire(&[Point3::ZERO, Vector3::X * 4.], &[[0, 1]]);
    let target = wire(&[Vector3::X * 4., Point3::ZERO], &[[0, 1]]);
    assert_ne!(source.key(), target.key());
    let result = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("identity does not require shared keys or parameter direction");
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert_eq!(
        result.alignments[0].source_to_target,
        golf_spaces::Rigid::IDENTITY
    );
    assert_eq!(result.alignments[0].coverage[0].edges, count(1, 1));
    assert!(!result.work.exhausted());
    let limited = PartMatcher::new(&source)
        .compare(
            &PartMatcher::new(&target),
            MatchOptions {
                max_identity_checks: 0,
                ..MatchOptions::default()
            },
        )
        .expect("zero indexed identity budget is explicit");
    assert!(limited.work.identity_limited);
    assert_eq!(limited.status, MatchStatus::InsufficientEvidence);
}

#[test]
fn analytic_screening_keeps_whole_matches_accepted_by_mapping() {
    let circle = Circle::full(3.).expect("positive circle radius");
    let ellipse = Ellipse::full(4., 2.).expect("positive ellipse axes");
    let sources = [
        asymmetric_wire(),
        perforated_plate(2),
        single_curve(circle.into(), (0., circle.period()), Isometry3::IDENTITY),
        single_curve(ellipse.into(), (0., ellipse.period()), Isometry3::IDENTITY),
    ];
    let options = MatchOptions::default();
    for source in sources {
        let prepared = Prepared::new(&source);
        let index = super::index::EdgeIndex::new(&prepared, options);
        for movement in [
            Isometry3::IDENTITY,
            Isometry3::translation(0.000005, 0., 0.),
        ] {
            let moved = placed(&source, &movement);
            let mut mapping = crate::Mapping::new();
            mapping
                .fill_within(&moved, &source, options.position_slack)
                .expect("valid mapping inputs");
            assert!(
                moved
                    .edges()
                    .all(|(key, _)| mapping.edge(0, key).is_some_and(|m| m.has_whole()))
            );
            assert!(!index.cannot_match_all(
                &prepared,
                rigid(movement),
                options,
                &mut super::MatchWork::default()
            ));
        }
        assert!(index.cannot_match_all(
            &prepared,
            rigid(Isometry3::translation(100., 0., 0.)),
            options,
            &mut super::MatchWork::default()
        ));
    }
}

#[test]
fn optional_screening_limits_do_not_limit_correspondence_search() {
    let source = crate::cuboid(2., 3., 4.)
        .expect("distinct box dimensions")
        .0;
    let target = placed(&source, &motion());
    let result = PartMatcher::new(&source)
        .compare(
            &PartMatcher::new(&target),
            MatchOptions {
                max_screen_checks: 0,
                ..MatchOptions::default()
            },
        )
        .expect("classification continues without optional rejection checks");
    assert_eq!(result.work.screen_checks, 0);
    assert!(result.work.screen_limited);
    assert!(!result.work.witnesses_limited);
    assert_eq!(result.status, MatchStatus::Ambiguous);
    assert_eq!(
        result
            .alignments
            .iter()
            .filter(|a| a.coverage[0].edges == count(12, 12))
            .count(),
        4
    );
}

#[test]
fn indexed_voting_agrees_with_linear_fixed_representatives() {
    let source = asymmetric_wire();
    let prepared = Prepared::new(&source);
    let options = MatchOptions::default();
    let template = frames::proposals(
        [&prepared, &prepared],
        [0, 0],
        options,
        &mut super::MatchWork::default(),
    )
    .remove(0);
    let transforms = [
        Isometry3::IDENTITY,
        Isometry3::translation(-0., 0., 0.),
        Isometry3::translation(-2. * options.vote_distance, 0., 0.),
        Isometry3::translation(-1.5 * options.vote_distance, 0., 0.),
        Isometry3::translation(0.75 * options.vote_distance, 0., 0.),
        Isometry3::translation(1.5 * options.vote_distance, 0., 0.),
        Isometry3::translation(1e12, -1e12, 1e12),
        Isometry3::from_rotation(Rotation3::from_axis_angle(
            Vector3::Z,
            core::f64::consts::PI,
        )),
    ];
    let proposals = transforms
        .into_iter()
        .map(|transform| frames::Proposal {
            transform: rigid(transform),
            ..template.clone()
        })
        .collect::<Vec<_>>();
    let mut reference = Vec::<voting::Cluster>::new();
    for proposal in proposals.clone() {
        if let Some(c) = reference
            .iter_mut()
            .find(|c| voting::near(c.transform, proposal.transform, Point3::ZERO, options))
        {
            c.proposals.push(proposal);
        } else {
            reference.push(voting::Cluster {
                transform: proposal.transform,
                proposals: vec![proposal],
            });
        }
    }
    reference.sort_by(|a, b| {
        b.votes()
            .cmp(&a.votes())
            .then_with(|| voting::transform_order(a.transform, b.transform))
    });
    let indexed = voting::cluster(
        proposals,
        [&prepared, &prepared],
        options,
        &mut super::MatchWork::default(),
    );
    let summary = |clusters: Vec<voting::Cluster>| {
        clusters
            .into_iter()
            .map(|c| (voting::canonical(c.transform), c.proposals.len()))
            .collect::<Vec<_>>()
    };
    assert_eq!(summary(indexed), summary(reference));
}

#[test]
fn verification_limits_report_deferred_circle_work() {
    let source = perforated_plate(2);
    let mut edited = source.fork().expect("independent edit").0;
    let tool = placed(
        &crate::cylinder(0.8, 4.).expect("an extra hole tool").0,
        &Isometry3::translation(20., 20., -1.),
    );
    crate::boolean(&mut edited, &tool, crate::BooleanOp::Cut).expect("an extra through hole");
    let target = placed(&edited, &motion());
    let result = PartMatcher::new(&source)
        .compare(
            &PartMatcher::new(&target),
            MatchOptions {
                max_verifications: 1,
                ..MatchOptions::default()
            },
        )
        .expect("the partial result keeps its unfinished-work flag");
    assert_eq!(result.work.verified, 1);
    assert!(result.work.verification_limited);
    assert_eq!(result.alignments[0].coverage[0].edges, count(20, 20));
    assert_eq!(result.alignments[0].coverage[1].edges, count(20, 22));
}

#[test]
fn candidate_retrieval_uses_both_ellipse_axes_before_the_pair_limit() {
    const EDGES: usize = 1000;
    let mut operation =
        Operation::new(Part::new().expect("new fixture stream")).expect("idle fixture stream");
    let mut source = operation.batch().expect("fixture batch");
    for i in 0..EDGES {
        let ellipse = Ellipse::full(100., 1. + i as f64 * 0.01).expect("distinct minor radii");
        let period = ellipse.period();
        let curve = SpaceCurve::free(ellipse.into(), golf_spaces::Rigid::IDENTITY);
        let vertex = source
            .add_vertex(curve.point(Umm(0.)), INPUT_TOLERANCE)
            .expect("finite endpoint");
        source
            .add_placed_edge(&curve, (Umm(0.), Umm(period)), [vertex; 2], INPUT_TOLERANCE)
            .expect("a full ellipse");
    }
    source.materialize().expect("complete fixture");
    own_wires(&mut operation).expect("wire and point owners");
    let source = operation.commit().expect("accept fixture").0;
    let target = placed(&source, &motion());
    let a = Prepared::new(&source);
    let b = Prepared::new(&target);
    let actual = candidates::pairs([&a, &b], MatchOptions::default()).collect::<Vec<_>>();
    assert_eq!(actual.len(), EDGES);
    assert_eq!(actual, (0..EDGES).map(|i| [i, i]).collect::<Vec<_>>());
}

#[test]
fn candidate_retrieval_distinguishes_nurbs_with_the_same_endpoints() {
    const EDGES: usize = 40;
    let mut operation =
        Operation::new(Part::new().expect("new fixture stream")).expect("idle fixture stream");
    let mut source = operation.batch().expect("fixture batch");
    for i in 0..EDGES {
        let curve = golf_core::nurbs::Spline::bezier(vec![
            Point3::ZERO,
            Point3::new(1., 1. + i as f64 * 0.1, 0.),
            Vector3::X * 2.,
        ])
        .expect("a Bezier arc");
        let curve = SpaceCurve::free(
            Curve::Nurbs(NurbsCurve::new(curve).expect("valid curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let ends = [0., 1.].map(|t| {
            source
                .add_vertex(curve.point(Umm(t)), INPUT_TOLERANCE)
                .expect("finite endpoint")
        });
        source
            .add_placed_edge(&curve, (Umm(0.), Umm(1.)), ends, INPUT_TOLERANCE)
            .expect("a curve edge");
    }
    source.materialize().expect("complete fixture");
    own_wires(&mut operation).expect("wire and point owners");
    let source = operation.commit().expect("accept fixture").0;
    let target = placed(&source, &motion());
    let a = Prepared::new(&source);
    let b = Prepared::new(&target);
    assert_eq!(
        candidates::pairs([&a, &b], MatchOptions::default()).collect::<Vec<_>>(),
        (0..EDGES).map(|i| [i, i]).collect::<Vec<_>>()
    );
}

#[test]
fn straight_nurbs_keep_candidates_despite_changed_midpoint_and_quarter_samples() {
    let source_curve =
        golf_core::nurbs::Spline::bezier(vec![Point3::ZERO, Vector3::X, Vector3::X * 2.])
            .expect("a straight quadratic");
    let target_curve = golf_core::nurbs::Spline::bezier(vec![
        Point3::ZERO,
        Vector3::X * 0.1,
        Vector3::X * 1.5,
        Vector3::X * 2.,
    ])
    .expect("a nonuniform cubic parameterization");
    let source = single_curve(
        Curve::Nurbs(NurbsCurve::new(source_curve).expect("source curve")),
        (0., 1.),
        Isometry3::IDENTITY,
    );
    let target = single_curve(
        Curve::Nurbs(NurbsCurve::new(target_curve).expect("target curve")),
        (0., 1.),
        motion(),
    );
    let a = Prepared::new(&source);
    let b = Prepared::new(&target);
    assert_ne!(a.edges[0].signature[3], b.edges[0].signature[3]);
    let mut mapping = crate::Mapping::new();
    let mut placed = source.fork().expect("independent fixture placement").0;
    let (_, changes) = placed
        .edit(|op| op.move_by(&motion()))
        .expect("rigid fixture placement");
    mapping
        .fill_within(&placed, &target, MatchOptions::default().position_slack)
        .expect("valid mapping inputs");
    assert!(
        mapping
            .edge(
                0,
                changes
                    .edge(a.edges[0].key)
                    .expect("valid placement map")
                    .expect("retained edge")
            )
            .is_some_and(|m| m.has_whole())
    );
    assert_eq!(
        candidates::pairs([&a, &b], MatchOptions::default()).collect::<Vec<_>>(),
        vec![[0, 0]]
    );
}

#[test]
fn nurbs_quarter_samples_rank_closer_shapes_without_excluding_alternatives() {
    let control_points = |bend: f64| {
        vec![
            Point3::ZERO,
            Point3::new(1., 2. + bend, 0.),
            Point3::new(3., 1. - bend, 0.),
            Vector3::X * 4.,
        ]
    };
    let curve = |bend| {
        Curve::Nurbs(
            NurbsCurve::new(
                golf_core::nurbs::Spline::bezier(control_points(bend))
                    .expect("a cubic Bezier curve"),
            )
            .expect("valid NURBS"),
        )
    };
    let source = single_curve(curve(0.), (0., 1.), Isometry3::IDENTITY);
    let mut operation =
        Operation::new(Part::new().expect("new fixture stream")).expect("idle fixture stream");
    let mut target = operation.batch().expect("fixture batch");
    for bend in [1., 0.] {
        let curve = SpaceCurve::free(
            curve(bend),
            golf_spaces::Rigid::new(motion()).expect("finite placement"),
        );
        let ends = [0., 1.].map(|t| {
            target
                .add_vertex(curve.point(Umm(t)), INPUT_TOLERANCE)
                .expect("finite curve endpoints")
        });
        target
            .add_placed_edge(&curve, (Umm(0.), Umm(1.)), ends, INPUT_TOLERANCE)
            .expect("a curve with the same endpoints and midpoint");
    }
    target.materialize().expect("complete fixture");
    own_wires(&mut operation).expect("wire owners");
    let target = operation.commit().expect("accept fixture").0;
    let a = Prepared::new(&source);
    let b = Prepared::new(&target);
    assert_eq!(
        candidates::pairs([&a, &b], MatchOptions::default()).collect::<Vec<_>>(),
        vec![[0, 1], [0, 0]]
    );
}

#[test]
fn a_supplied_alignment_that_is_not_rigid_is_invalid() {
    let source = crate::cuboid(2., 3., 4.).expect("positive box").0;
    let a = PartMatcher::new(&source);
    let nowhere = Isometry3::from_translation(Vector3::new(f64::NAN, 0., 0.));
    assert_eq!(
        a.classify_at(&a, nowhere, INPUT_TOLERANCE).map(|_| ()),
        Err(crate::OpError::Invalid(
            "classifying an alignment needs a rigid transform"
        ))
    );
}

#[test]
fn supplied_alignment_classifies_one_frame_without_searching() {
    let source = crate::cuboid(2., 3., 4.).expect("positive box").0;
    let transform = motion();
    let target = placed(&source, &transform);
    let a = PartMatcher::new(&source);
    let b = PartMatcher::new(&target);
    let matched = a
        .classify_at(&b, transform, INPUT_TOLERANCE)
        .expect("known rigid alignment");
    assert!(matched.complete);
    assert_eq!(matched.coverage[0].edges, count(12, 12));
    assert_eq!(matched.coverage[1].faces, count(6, 6));
    let wrong = a
        .classify_at(&b, Isometry3::IDENTITY, INPUT_TOLERANCE)
        .expect("different frame classifies");
    assert_eq!(wrong.coverage[0].edges, count(0, 12));
    assert_eq!(wrong.coverage[1].faces, count(0, 6));
}

#[test]
fn matching_frames_reuse_only_values_in_the_selected_frame() {
    use golf_core::geometry::AccessError;
    use golf_core::part::PlacedPart;

    let part = crate::cuboid(2., 3., 4.).expect("positive box").0;
    let mut operation = Operation::new(part).expect("start the edit");
    operation.move_by(&motion()).expect("candidate moves");
    let candidate = operation.snapshot().expect("retain candidate");
    let face = candidate.faces().next().expect("box face").0;
    let edge = candidate.edges().next().expect("box edge").0;
    let original = candidate.view();
    let shift = Isometry3::translation(8., 0., 0.);
    let placed_part = PlacedPart::new(&candidate, shift).expect("transformed records");
    let moved = placed_part.view();
    assert_eq!(original.key(), Some(candidate.key()));
    assert_eq!(moved.key(), None);
    let identity = original
        .face(face)
        .expect("the source face")
        .identity()
        .expect("the part's own view has its identity");
    assert_eq!(identity.part, candidate.key());
    assert_eq!(
        moved.face(face).expect("the moved face").identity().err(),
        Some(AccessError::Detached)
    );
    assert_eq!(
        golf_core::geometry::FaceQuery::bind(identity, moved).err(),
        Some(AccessError::Detached)
    );
    assert!(std::ptr::eq(
        original.face_record(face).expect("original face"),
        candidate.face_record(face).expect("source face")
    ));

    let source = original.face(face).expect("source query");
    let placed = moved.face(face).expect("placed query");
    let domain = source.domain().expect("source domain");
    assert!(Arc::ptr_eq(
        &domain,
        &candidate
            .face(face)
            .expect("part query")
            .domain()
            .expect("part domain")
    ));
    let shifted = placed.domain().expect("placed domain");
    assert!(Arc::ptr_eq(&domain, &shifted));
    assert!(Arc::ptr_eq(
        &shifted,
        &moved
            .face(face)
            .expect("second query")
            .domain()
            .expect("kept domain")
    ));
    let source_bounds = source.bounds().expect("source bounds");
    let placed_bounds = placed.bounds().expect("placed bounds");
    assert!((shift * source_bounds.min.raw()).distance(placed_bounds.min.raw()) <= POINT_ROUNDING);
    assert!((shift * source_bounds.max.raw()).distance(placed_bounds.max.raw()) <= POINT_ROUNDING);
    let bound = placed.bound_domain().expect("placed bindings");
    assert!(!bound.bindings.edges.is_empty());
    assert!(bound.bindings.edges.values().all(|handle| {
        std::ptr::eq(
            Arc::as_ptr(&handle.pointer),
            moved
                .edge_record(handle.key)
                .expect("the placed edge record"),
        )
    }));
    assert!(bound.bindings.edges.values().all(|handle| {
        !std::ptr::eq(
            Arc::as_ptr(&handle.pointer),
            original
                .edge_record(handle.key)
                .expect("the source edge record"),
        )
    }));

    let in_part =
        PlacedPart::in_frame(&candidate, golf_spaces::Rigid::IDENTITY).expect("part coordinates");
    let before = in_part
        .view()
        .edge(edge)
        .and_then(|edge| edge.bounds_local())
        .expect("original edge")
        .expect("finite edge");
    let after = moved
        .edge(edge)
        .and_then(|edge| edge.bounds_local())
        .expect("moved edge")
        .expect("finite edge");
    assert!((shift * before.aabb.min).distance(after.aabb.min) <= POINT_ROUNDING);
    assert!((shift * before.aabb.max).distance(after.aabb.max) <= POINT_ROUNDING);
    drop(operation);
    let aborted = AccessError::Context(golf_core::geometry::ContextError::Aborted);
    assert_eq!(
        placed.domain().err(),
        Some(golf_core::geometry::DomainError::Access(aborted))
    );
    assert_eq!(
        moved.edge(edge).and_then(|edge| edge.bounds_local()),
        Err(aborted)
    );
    assert_eq!(candidate.face(face).err(), Some(aborted));
}

#[test]
fn filling_a_mapping_reads_each_part_with_its_body_placement() {
    let mut moved = crate::cuboid(2., 3., 4.).expect("positive box").0;
    moved
        .edit(|op| op.move_by(&motion()))
        .expect("the body moves");
    let mut baked = moved.fork().expect("an independent copy").0;
    let (_, changes) = baked
        .edit(|op| op.express_in_frame(golf_core::geometry::BodyPlacement::identity()))
        .expect("the records take the body placement");
    let mut mapping = crate::Mapping::new();
    mapping
        .fill_within(&moved, &baked, MatchOptions::default().position_slack)
        .expect("valid mapping inputs");
    let same = |face| {
        [crate::SharedFace {
            face,
            same_direction: true,
        }]
    };
    for (face, _) in moved.faces() {
        let copy = changes
            .face(face)
            .expect("the map is valid")
            .expect("the face remains");
        assert_eq!(mapping.face(0, face), Some(&same(copy)[..]));
        assert_eq!(mapping.face(1, copy), Some(&same(face)[..]));
    }
}

#[test]
fn supplied_alignment_checks_edge_free_geometry_without_fabricating_a_frame() {
    let sphere = crate::sphere(2.).expect("sphere").0;
    let matcher = PartMatcher::new(&sphere);
    let aligned = matcher
        .classify_at(&matcher, Isometry3::IDENTITY, INPUT_TOLERANCE)
        .expect("known frame");
    assert!(aligned.complete);
    assert!(aligned.underconstrained);
    assert_eq!(aligned.coverage[0].edges, count(0, 0));
    assert_eq!(aligned.coverage[0].faces, count(1, 1));
    assert_eq!(aligned.faces[0].change, crate::FaceChange::Identical);
}

#[test]
fn exact_reuse_remaps_independent_part_keys_and_local_origins() {
    let source = crate::cuboid(2., 3., 4.).expect("source box").0;
    let target = crate::cuboid(2., 3., 4.).expect("target box").0;
    let left = placed(
        &crate::cuboid(2., 3., 4.)
            .expect("independent left member")
            .0,
        &Isometry3::translation(10., 0., 0.),
    );
    let right = placed(
        &crate::cuboid(2., 3., 4.)
            .expect("independent right member")
            .0,
        &Isometry3::translation(30., 0., 0.),
    );
    let a = PartMatcher::new(&source);
    let b = PartMatcher::new(&target);
    let options = MatchOptions::default();
    let left_reuse = a
        .exact_reuse(&PartMatcher::new(&left), options)
        .expect("valid options")
        .expect("exact translated inputs");
    let right_reuse = b
        .exact_reuse(&PartMatcher::new(&right), options)
        .expect("valid options")
        .expect("exact translated inputs");
    let mut original = a.compare(&b, options).expect("representatives compare");
    // Give the placement a known correction independent of the classified pose.
    original.alignments[0].refined = Some(
        Isometry3::translation(0.125, 0., 0.)
            .try_into()
            .expect("rigid"),
    );
    let mapped = left_reuse
        .comparison(&right_reuse, &original)
        .expect("keys remap");
    assert_eq!(mapped.parts, [left.key(), right.key()]);
    let first = &mapped.alignments[0];
    assert_eq!(
        first.fitted_transform().translation(),
        Vector3::new(20.125, 0., 0.)
    );
    assert_eq!(
        first.source_to_target.translation(),
        Vector3::new(20., 0., 0.)
    );
    assert_eq!(first.coverage[0].edges, count(12, 12));
    assert!(
        left.edges().all(
            |(key, _)| first.mapping.edge(0, key).is_some_and(|found| found
                .along
                .iter()
                .all(|along| right.edge(along.edge()).is_ok()))
        )
    );
    assert!(first.faces.iter().all(
        |face| face.faces[0].iter().all(|&key| left.face(key).is_ok())
            && face.faces[1].iter().all(|&key| right.face(key).is_ok())
    ));
    assert!(
        first
            .support
            .iter()
            .all(|support| left.edge(support.edges[0]).is_ok()
                && right.edge(support.edges[1]).is_ok())
    );
}

#[test]
fn reuse_nomination_is_not_equality_and_tolerance_maxima_are_checked() {
    let square = wire(
        &[
            Point3::ZERO,
            Point3::new(5., 0., 0.),
            Point3::new(5., 5., 0.),
            Point3::new(0., 5., 0.),
        ],
        &[[0, 1], [1, 2], [2, 3], [3, 0]],
    );
    let rhombus = wire(
        &[
            Point3::ZERO,
            Point3::new(5., 0., 0.),
            Point3::new(8., 4., 0.),
            Point3::new(3., 4., 0.),
        ],
        &[[0, 1], [1, 2], [2, 3], [3, 0]],
    );
    let live = Arc::try_unwrap(square).expect("one fixture owner");
    let square = live.snapshot().expect("complete part snapshot");
    let a = PartMatcher::new(&square);
    let b = PartMatcher::new(&rhombus);
    let options = MatchOptions::default();
    assert_eq!(
        a.reuse_signature(options).expect("signature"),
        b.reuse_signature(options).expect("signature")
    );
    assert!(a.exact_reuse(&b, options).expect("check").is_none());
    let (key, record) = square.vertices().next().expect("vertex");
    let mut operation = Operation::new(live).expect("idle square");
    let mut batch = operation.batch().expect("metadata batch");
    let vertex = batch.vertex(key).expect("existing vertex");
    batch
        .set_vertex_tolerance(vertex, record.tolerance(), true)
        .expect("maximum flag");
    batch.materialize().expect("replacement metadata");
    let capped = operation.commit().expect("accept metadata").0;
    assert!(
        a.exact_reuse(&PartMatcher::new(&capped), options)
            .expect("check")
            .is_none()
    );
}

#[test]
fn reused_partial_edges_keep_intervals_and_member_entity_references() {
    let source = crate::cuboid(10., 10., 10.).expect("parent").0;
    let target = crate::cuboid(5., 10., 10.).expect("fragment").0;
    let member_source = crate::cuboid(10., 10., 10.).expect("independent parent").0;
    let member_target = crate::cuboid(5., 10., 10.).expect("independent fragment").0;
    let a = PartMatcher::new(&source);
    let b = PartMatcher::new(&target);
    let options = MatchOptions::default();
    let left = a
        .exact_reuse(&PartMatcher::new(&member_source), options)
        .expect("check")
        .expect("parent reuse");
    let right = b
        .exact_reuse(&PartMatcher::new(&member_target), options)
        .expect("check")
        .expect("fragment reuse");
    let original = a
        .classify_at(&b, Isometry3::IDENTITY, INPUT_TOLERANCE)
        .expect("known frame");
    let mapped = left
        .alignment(&right, &original)
        .expect("partial correspondence remaps");
    assert_eq!(mapped.coverage, original.coverage);
    assert_eq!(mapped.coverage[0].partial_edges, 4);
    assert_eq!(mapped.coverage[1].partial_edges, 4);
    assert!(
        member_source.edges().all(
            |(key, _)| mapped.mapping.edge(0, key).is_none_or(|found| found
                .along
                .iter()
                .all(|along| member_target.edge(along.edge()).is_ok()))
        )
    );
    let intervals = |part: &Part, alignment: &super::Alignment| {
        part.edges()
            .filter_map(|(key, _)| alignment.mapping.edge(0, key))
            .flat_map(|found| found.along.iter())
            .filter_map(|along| match along {
                crate::EdgeAlong::Part { own, other, .. } => Some((*own, *other)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        intervals(&source, &original),
        intervals(&member_source, &mapped)
    );
}

#[test]
fn classification_in_another_frame_reads_a_snapshot_of_a_source_edited_since() {
    let mut live_source = crate::cuboid(2., 3., 4.).expect("source box").0;
    let source = live_source.snapshot().expect("complete part snapshot");
    let mut target = crate::cuboid(2., 3., 4.).expect("target box").0;
    target
        .edit(|op| op.move_by(&motion()))
        .expect("target placement");
    live_source
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(9., 0., 0.)))
        .expect("the source moves after its snapshot");
    let alignment = PartMatcher::new(&source)
        .classify_at(&PartMatcher::new(&target), motion(), INPUT_TOLERANCE)
        .expect("analysis reads the source snapshot");
    assert!(alignment.complete);
    assert_eq!(alignment.coverage[0].edges, count(12, 12));
    assert_eq!(alignment.coverage[1].edges, count(12, 12));
    assert_eq!(alignment.faces.len(), 6);
    assert_ne!(live_source.key(), source.key());
}

#[test]
fn a_vertex_on_one_side_breaks_an_edge_coverage_tie() {
    // The fifth point lies on an edge under every symmetry, but only one symmetry
    // maps it onto the other part's fifth point.
    let p = Point3::new;
    let square = |x| {
        wire(
            &[
                p(0., 0., 0.),
                p(10., 0., 0.),
                p(10., 10., 0.),
                p(0., 10., 0.),
                p(x, 0., 0.),
            ],
            &[[0, 1], [1, 2], [2, 3], [3, 0]],
        )
    };
    let source = square(3.);
    let target = square(7.);
    let found = PartMatcher::new(&source)
        .compare(&PartMatcher::new(&target), MatchOptions::default())
        .expect("the square wires compare");
    assert_eq!(found.status, MatchStatus::Supported);
    let best = &found.alignments[0];
    assert!((best.source_to_target * p(3., 0., 0.) - p(7., 0., 0.)).length() < POINT_ROUNDING);
    assert!(best.coverage.iter().all(|c| c.vertices == count(5, 5)));
    assert!(found.alignments.iter().any(|a| {
        a.coverage
            .iter()
            .all(|c| c.edges == count(4, 4) && c.vertices == count(4, 5))
    }));
}

#[test]
fn a_noisy_point_cannot_move_the_other_vertices_or_hide_its_error() {
    use crate::CompareOptions;
    use crate::ComparePose;
    use crate::PoseEvidence;
    use crate::compare_entities;
    let tolerance = 1e-3;
    let offset = 6. * tolerance;
    let fixture = |error| {
        let p = Point3::new;
        wire(
            &[
                p(0., 0., 0.),
                p(10., 0., 0.),
                p(10., 4., 0.),
                p(10., 4., 3.),
                p(8., 4., 3.),
                p(8., 9., 3.),
                p(3., 6. + error, 2.),
            ],
            &[[0, 1], [1, 2], [2, 3], [3, 4], [4, 5]],
        )
    };
    let before = fixture(0.);
    let after = placed(&fixture(offset), &motion());
    let comparison = compare_entities(
        &before,
        &after,
        CompareOptions {
            pose: ComparePose::Fit,
            tolerance: golf_spaces::Tolerance::given(tolerance).expect("positive tolerance"),
        },
    )
    .expect("the unchanged wire fits");
    let PoseEvidence::Fitted {
        residual: Some(error),
        ..
    } = comparison.pose
    else {
        panic!("a fitted pose with a residual")
    };
    assert!((error - offset).abs() < POINT_ROUNDING);
    assert_eq!(comparison.vertices.len(), 6);
    assert!(
        comparison
            .uncertain
            .iter()
            .any(|pair| matches!(pair.keys, crate::EntityPairKeys::Vertex(_)))
    );
    assert!(
        comparison
            .after_to_before
            .translation()
            .distance(motion().inverse().translation)
            < POINT_ROUNDING
    );
}

#[test]
fn an_omitted_spline_still_contributes_to_pose_uncertainty() {
    let fixture = |shift| {
        let mut op = Operation::new(Arc::try_unwrap(asymmetric_wire()).expect("unique wire"))
            .expect("start fixture");
        let mut batch = op.batch().expect("add spline");
        let curve = golf_core::nurbs::Spline::bezier(vec![
            Point3::new(10., 0., 0.),
            Point3::new(12., 2., shift),
            Point3::new(14., 0., 0.),
        ])
        .expect("Bezier arc");
        let curve = SpaceCurve::free(
            Curve::Nurbs(NurbsCurve::new(curve).expect("valid curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let ends = [0., 1.].map(|t| {
            batch
                .add_vertex(curve.point(Umm(t)), INPUT_TOLERANCE)
                .expect("endpoint")
        });
        let edge = batch
            .add_placed_edge(&curve, (Umm(0.), Umm(1.)), ends, INPUT_TOLERANCE)
            .expect("spline edge");
        let wire = batch
            .add_shell_contents(golf_core::part::ShellContents::Wire(vec![edge]))
            .expect("spline wire");
        batch.add_body(wire, vec![], None).expect("wire owner");
        batch.materialize().expect("valid wire");
        op.commit().expect("fixture").0
    };
    let tolerance = 1e-3;
    let before = fixture(0.);
    let after = fixture(tolerance);
    for pose in [crate::ComparePose::Fit, crate::ComparePose::FitFreeform] {
        let result = crate::compare_entities(
            &before,
            &after,
            crate::CompareOptions {
                pose,
                tolerance: golf_spaces::Tolerance::given(tolerance).expect("positive distance"),
            },
        )
        .expect("unchanged straight edges fix the pose");
        assert_eq!(result.after_to_before, golf_spaces::Rigid::IDENTITY);
        let crate::PoseEvidence::Fitted {
            residual: Some(error),
            ..
        } = result.pose
        else {
            panic!("fitted pose with a residual")
        };
        // At the midpoint the quadratic's middle control point has weight 1/2.
        assert!((error - tolerance * 0.5).abs() < POINT_ROUNDING, "{error}");
    }
}
