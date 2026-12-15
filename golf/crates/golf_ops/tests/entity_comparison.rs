/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The entity comparison section of the contract in CONTRACT.md.

mod common;

use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_ops as ops;
use golf_ops::CompareError;
use golf_ops::CompareOptions;
use golf_ops::ComparePose;
use golf_ops::EntityComparison;
use golf_ops::EntityPairKeys;
use golf_ops::FacePair;
use golf_ops::MatchStatus;
use golf_ops::PoseEvidence;
use golf_ops::UncertainReason;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Tolerance;
use golf_spaces::Vector3;

/// Rounding when known rigid transforms act on the fixtures' points, in millimetres.
const POINT_ROUNDING: f64 = 1e-9;

fn given(transform: Isometry3) -> CompareOptions {
    CompareOptions {
        pose: ComparePose::Given(Rigid::try_from(transform).expect("a rigid fixture transform")),
        tolerance: Tolerance::Default,
    }
}

fn in_place() -> CompareOptions {
    given(Isometry3::IDENTITY)
}

fn fitted() -> CompareOptions {
    CompareOptions {
        pose: ComparePose::Fit,
        tolerance: Tolerance::Default,
    }
}

fn compare(before: &Part, after: &Part, options: CompareOptions) -> EntityComparison {
    ops::compare_entities(before, after, options).expect("the fixtures compare")
}

fn cuboid(x: f64, y: f64, z: f64) -> Part {
    ops::cuboid(x, y, z).expect("positive dimensions").0
}

fn cuboid_at(x: f64, y: f64, z: f64, at: Vector3) -> Part {
    common::placed(&cuboid(x, y, z), &Isometry3::translation(at.x, at.y, at.z))
}

/// The faces of `part` whose point inside is within rounding of the plane through `point` with
/// outward `normal`, in key order.
fn faces_on(part: &Part, point: Point3, normal: Vector3) -> Vec<FaceKey> {
    part.faces()
        .filter(|&(f, _)| {
            let face = part.face(f).expect("a face of the part");
            let Some((uv, p)) = face.point_inside_local() else {
                return false;
            };
            let n = face.normal_local(uv).expect("a fixture face has a normal");
            (p - point).dot(normal).abs() <= POINT_ROUNDING && n.distance(normal) <= POINT_ROUNDING
        })
        .map(|(f, _)| f)
        .collect()
}

fn only_face(part: &Part, point: Point3, normal: Vector3) -> FaceKey {
    let found = faces_on(part, point, normal);
    assert_eq!(found.len(), 1, "one face on the plane");
    found[0]
}

fn forward(comparison: &EntityComparison, face: FaceKey) -> Vec<FaceKey> {
    comparison
        .faces
        .iter()
        .filter(|p| p.keys[0] == face)
        .map(|p| p.keys[1])
        .collect()
}

fn reverse(comparison: &EntityComparison, face: FaceKey) -> Vec<FaceKey> {
    comparison
        .faces
        .iter()
        .filter(|p| p.keys[1] == face)
        .map(|p| p.keys[0])
        .collect()
}

fn same_keys<K: Copy>(part: &Part, keys: impl Fn(&Part) -> Vec<K>) -> Vec<[K; 2]> {
    keys(part).into_iter().map(|k| [k, k]).collect()
}

fn face_keys(part: &Part) -> Vec<FaceKey> {
    part.faces().map(|(f, _)| f).collect()
}

fn edge_keys(part: &Part) -> Vec<EdgeKey> {
    part.edges().map(|(e, _)| e).collect()
}

fn vertex_keys(part: &Part) -> Vec<VertexKey> {
    part.vertices().map(|(v, _)| v).collect()
}

#[test]
fn two_boxes_built_alike_pair_every_record_with_its_counterpart() {
    let before = cuboid(20., 12., 8.);
    let after = cuboid(20., 12., 8.);
    let found = compare(&before, &after, in_place());
    assert_eq!(found.pose, PoseEvidence::Given);
    assert_eq!(found.after_to_before, Rigid::IDENTITY);
    assert_eq!(
        found.faces,
        same_keys(&before, face_keys)
            .into_iter()
            .map(|keys| FacePair { keys })
            .collect::<Vec<_>>()
    );
    assert_eq!(
        found.edges.iter().map(|p| p.keys).collect::<Vec<_>>(),
        same_keys(&before, edge_keys)
    );
    assert!(
        found
            .edges
            .iter()
            .all(|p| p.spans.len() == 1 && p.spans[0].same_direction == Some(true))
    );
    assert_eq!(found.vertices, same_keys(&before, vertex_keys));
    assert_eq!(found.uncertain, Vec::new());
    assert_eq!(found.unsearched, Vec::new());
    assert_eq!(found.issues, Vec::new());
}

#[test]
fn boxes_touching_along_a_face_share_its_edges_and_vertices_but_no_face() {
    let before = cuboid(10., 10., 10.);
    let after = cuboid_at(10., 10., 10., Vector3::new(10., 0., 0.));
    let found = compare(&before, &after, in_place());
    // The touching faces face opposite ways, and the coplanar sides meet only along an edge.
    assert_eq!(found.faces, Vec::new());
    assert_eq!(found.edges.len(), 4);
    assert_eq!(found.vertices.len(), 4);
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn boxes_overlapping_by_half_share_their_coplanar_sides() {
    let before = cuboid(10., 10., 10.);
    let after = cuboid_at(10., 10., 10., Vector3::new(5., 0., 0.));
    let found = compare(&before, &after, in_place());
    let top = |part: &Part| only_face(part, Point3::new(0., 0., 10.), Vector3::Z);
    assert_eq!(forward(&found, top(&before)), vec![top(&after)]);
    // Top, bottom, front and back overlap by half; the end faces are apart or face away.
    assert_eq!(found.faces.len(), 4);
    // The four edges along x overlap by 5 mm, in the same direction.
    let along_x = found
        .edges
        .iter()
        .filter(|p| p.spans.iter().all(|s| s.params[0].1 - s.params[0].0 < 10.))
        .collect::<Vec<_>>();
    assert_eq!(along_x.len(), 4);
    assert!(along_x.iter().all(|p| p.spans.len() == 1
        && p.spans[0].same_direction == Some(true)
        && (p.spans[0].params[0].1 - p.spans[0].params[0].0 - 5.).abs() <= POINT_ROUNDING));
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn a_box_inside_another_shares_the_faces_it_lies_on() {
    let before = cuboid(20., 20., 10.);
    let after = cuboid_at(4., 4., 10., Vector3::new(5., 5., 0.));
    let found = compare(&before, &after, in_place());
    let top = |part: &Part| only_face(part, Point3::new(0., 0., 10.), Vector3::Z);
    let bottom = |part: &Part| only_face(part, Point3::ZERO, -Vector3::Z);
    let mut expected = vec![
        FacePair {
            keys: [top(&before), top(&after)],
        },
        FacePair {
            keys: [bottom(&before), bottom(&after)],
        },
    ];
    expected.sort();
    assert_eq!(found.faces, expected);
    assert_eq!(found.edges, Vec::new());
    assert_eq!(found.vertices, Vec::<[VertexKey; 2]>::new());
}

#[test]
fn a_disc_in_a_plate_hole_shares_no_face_though_their_boxes_overlap() {
    let mut before = cuboid_at(20., 20., 2., Vector3::new(-10., -10., 0.));
    let hole = common::placed(
        &ops::cylinder(6., 4.).expect("a hole tool").0,
        &Isometry3::translation(0., 0., -1.),
    );
    ops::boolean(&mut before, &hole, ops::BooleanOp::Cut).expect("a through hole");
    let after = ops::cylinder(4., 2.).expect("a disc").0;
    let found = compare(&before, &after, in_place());
    assert_eq!(found.faces, Vec::new());
    assert_eq!(found.edges, Vec::new());
    assert_eq!(found.vertices, Vec::<[VertexKey; 2]>::new());
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn a_slot_splits_the_top_into_two_faces_matched_both_ways() {
    let before = cuboid(20., 20., 10.);
    let mut after = cuboid(20., 20., 10.);
    let slot = cuboid_at(4., 30., 4., Vector3::new(8., -5., 8.));
    ops::boolean(&mut after, &slot, ops::BooleanOp::Cut).expect("a slot across the top");
    let found = compare(&before, &after, in_place());
    let top = only_face(&before, Point3::new(0., 0., 10.), Vector3::Z);
    let pieces = faces_on(&after, Point3::new(0., 0., 10.), Vector3::Z);
    assert_eq!(pieces.len(), 2);
    assert_eq!(forward(&found, top), pieces);
    for piece in pieces {
        assert_eq!(reverse(&found, piece), vec![top]);
    }
    let floor = only_face(&after, Point3::new(0., 0., 8.), Vector3::Z);
    assert_eq!(reverse(&found, floor), Vec::<FaceKey>::new());
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn faces_on_one_plane_facing_opposite_ways_never_match() {
    let before = cuboid(10., 10., 10.);
    let after = common::placed(
        &cuboid(10., 10., 10.),
        &Isometry3::from_parts(
            Vector3::new(0., 10., 20.),
            Rotation3::from_axis_angle(Vector3::X, core::f64::consts::PI),
        ),
    );
    // The turned box sits on top: its bottom, now facing up, is in the plane z = 10 facing up,
    // and its old top faces down onto the first box's top.
    let found = compare(&before, &after, in_place());
    assert_eq!(found.faces, Vec::new());
    assert_eq!(found.edges.len(), 4);
}

#[test]
fn a_sub_tolerance_overlap_is_uncertain_and_exact_contact_is_not() {
    let before = cuboid(10., 10., 10.);
    let tolerance = 1e-3;
    let options = |at: Vector3| CompareOptions {
        tolerance: Tolerance::given(tolerance).expect("a positive tolerance"),
        ..given(Isometry3::translation(at.x, at.y, at.z))
    };
    let after = cuboid(10., 10., 10.);
    let contact = compare(&before, &after, options(Vector3::new(10., 0., 0.)));
    assert_eq!(contact.faces, Vec::new());
    assert_eq!(contact.uncertain, Vec::new());
    let sliver = compare(
        &before,
        &after,
        options(Vector3::new(10. - 0.5 * tolerance, 0., 0.)),
    );
    assert_eq!(sliver.faces, Vec::new());
    let top = |part: &Part| only_face(part, Point3::new(0., 0., 10.), Vector3::Z);
    assert!(sliver.uncertain.contains(&ops::UncertainPair {
        keys: EntityPairKeys::Face([top(&before), top(&after)]),
        reason: UncertainReason::Sliver,
    }));
}

#[test]
fn a_cylinder_turned_about_its_axis_or_flipped_end_for_end_shares_its_wall() {
    let before = ops::cylinder(5., 10.).expect("a cylinder").0;
    let after = ops::cylinder(5., 10.).expect("another cylinder").0;
    let wall = |part: &Part| {
        part.faces()
            .map(|(f, _)| f)
            .find(|&f| {
                !matches!(
                    part.face(f)
                        .expect("a face")
                        .surface_local()
                        .geometry
                        .as_ref(),
                    golf_core::geometry::Surface::Plane(_)
                )
            })
            .expect("a curved wall")
    };
    let turned = compare(
        &before,
        &after,
        given(Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_rotation_z(1.),
        )),
    );
    assert!(turned.faces.contains(&FacePair {
        keys: [wall(&before), wall(&after)]
    }));
    let flipped = compare(
        &before,
        &after,
        given(Isometry3::from_parts(
            Vector3::new(0., 0., 10.),
            Rotation3::from_axis_angle(Vector3::X, core::f64::consts::PI),
        )),
    );
    assert_eq!(flipped.faces.len(), 3);
    assert_eq!(flipped.uncertain, Vec::new());
    let wider = ops::cylinder(5.01, 10.).expect("a wider cylinder").0;
    let changed = compare(&before, &wider, in_place());
    assert!(!changed.faces.iter().any(|p| p.keys[0] == wall(&before)));
}

#[test]
fn spheres_and_tori_turned_off_their_seams_share_their_surfaces() {
    let tilted = Rotation3::from_axis_angle(Vector3::new(1., 2., 3.).normalize(), 0.7);
    for (before, after, turn) in [
        (
            ops::sphere(5.).expect("a sphere").0,
            ops::sphere(5.).expect("another sphere").0,
            tilted,
        ),
        (
            ops::torus(8., 2.).expect("a torus").0,
            ops::torus(8., 2.).expect("another torus").0,
            Rotation3::from_rotation_z(0.7),
        ),
    ] {
        let found = compare(
            &before,
            &after,
            given(Isometry3::from_parts(Vector3::ZERO, turn)),
        );
        let mut covered = found.faces.iter().map(|p| p.keys[0]).collect::<Vec<_>>();
        covered.dedup();
        assert_eq!(covered, face_keys(&before));
        assert_eq!(found.uncertain, Vec::new());
    }
    // A torus tilted off its axis lies on another surface.
    let before = ops::torus(8., 2.).expect("a torus").0;
    let after = ops::torus(8., 2.).expect("another torus").0;
    let found = compare(
        &before,
        &after,
        given(Isometry3::from_parts(Vector3::ZERO, tilted)),
    );
    assert_eq!(found.faces, Vec::new());
}

#[test]
fn a_moved_asymmetric_part_is_fitted_back_onto_the_original() {
    let mut before = cuboid(20., 12., 8.);
    let hole = common::placed(
        &ops::cylinder(2., 10.).expect("a hole tool").0,
        &Isometry3::translation(5., 4., -1.),
    );
    ops::boolean(&mut before, &hole, ops::BooleanOp::Cut).expect("a through hole");
    let motion = Isometry3::from_parts(
        Vector3::new(21., -7., 9.),
        Rotation3::from_axis_angle(Vector3::new(1., 2., 3.).normalize(), 0.73),
    );
    let after = common::placed(&before, &motion);
    let found = compare(&before, &after, fitted());
    let PoseEvidence::Fitted { status, .. } = found.pose else {
        panic!("a fitted pose")
    };
    assert_eq!(status, MatchStatus::Supported);
    for p in [Point3::ZERO, Vector3::X, Vector3::Y, Vector3::Z] {
        assert!((found.after_to_before * (motion * p)).distance(p) <= POINT_ROUNDING);
    }
    assert_eq!(found.faces.len(), face_keys(&before).len());
    assert_eq!(found.vertices.len(), vertex_keys(&before).len());
    assert_eq!(found.uncertain, Vec::new());
    assert_eq!(found.issues, Vec::new());
}

#[test]
fn fitting_onto_an_empty_part_fails_and_an_explicit_identity_completes() {
    let before = cuboid(10., 10., 10.);
    let empty = Part::new().expect("an empty part");
    assert!(matches!(
        ops::compare_entities(&before, &empty, fitted()),
        Err(CompareError::Alignment(_))
    ));
    let found = compare(&before, &empty, in_place());
    assert_eq!(found.faces, Vec::new());
    assert_eq!(found.edges, Vec::new());
    assert_eq!(found.vertices, Vec::<[VertexKey; 2]>::new());
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn swapping_the_parts_with_the_inverse_transform_swaps_every_pair() {
    let before = cuboid(10., 10., 10.);
    let mut after = cuboid(10., 10., 10.);
    let slot = cuboid_at(4., 30., 4., Vector3::new(3., -5., 8.));
    ops::boolean(&mut after, &slot, ops::BooleanOp::Cut).expect("a slot");
    let motion = Isometry3::translation(4., 0., 0.);
    let forward = compare(&before, &after, given(motion));
    let backward = compare(&after, &before, given(motion.inverse()));
    let swap = |keys: [FaceKey; 2]| [keys[1], keys[0]];
    let mut swapped = backward
        .faces
        .iter()
        .map(|p| FacePair { keys: swap(p.keys) })
        .collect::<Vec<_>>();
    swapped.sort();
    assert_eq!(forward.faces, swapped);
    let mut edges = backward
        .edges
        .iter()
        .map(|p| [p.keys[1], p.keys[0]])
        .collect::<Vec<_>>();
    edges.sort();
    assert_eq!(
        forward.edges.iter().map(|p| p.keys).collect::<Vec<_>>(),
        edges
    );
    let mut vertices = backward
        .vertices
        .iter()
        .map(|k| [k[1], k[0]])
        .collect::<Vec<_>>();
    vertices.sort();
    assert_eq!(forward.vertices, vertices);
}

fn plate_with_holes(holes: &[(f64, f64, f64)]) -> Part {
    let mut plate = cuboid(1000., 50., 10.);
    for &(x, y, r) in holes {
        let tool = common::placed(
            &ops::cylinder(r, 20.).expect("a hole tool").0,
            &Isometry3::translation(x, y, -5.),
        );
        ops::boolean(&mut plate, &tool, ops::BooleanOp::Cut).expect("a through hole");
    }
    plate
}

fn issue_codes(found: &EntityComparison) -> Vec<ops::ComparisonIssueCode> {
    found.issues.iter().map(|i| i.code).collect()
}

#[test]
fn a_metre_long_plate_fitted_far_away_matches_its_distant_holes_within_the_tolerance() {
    let holes = [(30., 20., 6.), (970., 30., 4.)];
    let before = plate_with_holes(&holes);
    let motion = Isometry3::from_parts(
        Vector3::new(1500., -800., 300.),
        Rotation3::from_axis_angle(Vector3::new(0.3, -1., 0.6).normalize(), 2.1),
    );
    let after = common::placed(&plate_with_holes(&holes), &motion);
    let found = compare(&before, &after, fitted());
    let PoseEvidence::Fitted { residual, .. } = found.pose else {
        panic!("a fitted pose")
    };
    assert!(residual.expect("matched vertices") <= found.tolerance);
    assert_eq!(found.faces.len(), face_keys(&before).len());
    assert_eq!(found.vertices.len(), vertex_keys(&before).len());
    assert_eq!(found.uncertain, Vec::new());
    assert_eq!(found.issues, Vec::new());
}

#[test]
fn a_hole_moved_further_than_the_tolerance_loses_its_wall_without_uncertainty() {
    let before = plate_with_holes(&[(30., 20., 6.), (970., 30., 4.)]);
    let after = plate_with_holes(&[(30., 20., 6.), (970.01, 30., 4.)]);
    let found = compare(&before, &after, in_place());
    let walls = |part: &Part| {
        part.faces()
            .map(|(f, _)| f)
            .filter(|&f| {
                matches!(
                    part.face(f)
                        .expect("a face")
                        .surface_local()
                        .geometry
                        .as_ref(),
                    golf_core::geometry::Surface::Cylinder(_)
                )
            })
            .collect::<Vec<_>>()
    };
    let paired = walls(&before)
        .into_iter()
        .filter(|&w| !forward(&found, w).is_empty())
        .count();
    assert_eq!(paired, 1);
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn a_symmetric_box_fits_ambiguously_and_still_pairs_every_face() {
    let before = cuboid(20., 10., 5.);
    let after = common::placed(&cuboid(20., 10., 5.), &Isometry3::translation(3., 4., 5.));
    let found = compare(&before, &after, fitted());
    let PoseEvidence::Fitted { status, tied, .. } = found.pose else {
        panic!("a fitted pose")
    };
    assert_eq!((status, tied), (MatchStatus::Ambiguous, true));
    assert_eq!(
        issue_codes(&found),
        vec![ops::ComparisonIssueCode::AmbiguousAlignment]
    );
    assert_eq!(found.faces.len(), 6);
    assert_eq!(found.uncertain, Vec::new());
    // The same pose given explicitly raises no alignment issue.
    let again = compare(&before, &after, given(*found.after_to_before.raw()));
    assert_eq!(again.issues, Vec::new());
    assert_eq!(again.faces, found.faces);
}

#[test]
fn a_cylinder_fits_with_a_free_turn_and_pairs_its_faces() {
    let before = ops::cylinder(5., 10.).expect("a cylinder").0;
    let after = common::placed(
        &ops::cylinder(5., 10.).expect("another cylinder").0,
        &Isometry3::translation(7., 0., 0.),
    );
    let found = compare(&before, &after, fitted());
    let PoseEvidence::Fitted {
        status,
        underconstrained,
        ..
    } = found.pose
    else {
        panic!("a fitted pose")
    };
    assert_eq!((status, underconstrained), (MatchStatus::Ambiguous, true));
    assert_eq!(found.faces.len(), 3);
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn fitting_parts_with_nothing_in_common_fails_and_the_identity_finds_nothing() {
    let before = cuboid(10., 10., 10.);
    let after = ops::sphere(3.).expect("a sphere").0;
    let Err(CompareError::Alignment(failure)) = ops::compare_entities(&before, &after, fitted())
    else {
        panic!("fitting a sphere onto a box fails")
    };
    assert!(failure.reason.contains("identity"));
    let found = compare(&before, &after, in_place());
    assert_eq!(found.faces, Vec::new());
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn a_cone_turned_about_its_axis_shares_its_wall_up_to_the_apex() {
    let before = ops::cone(5., 0., 10.).expect("a cone").0;
    let after = ops::cone(5., 0., 10.).expect("another cone").0;
    let found = compare(
        &before,
        &after,
        given(Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_rotation_z(2.),
        )),
    );
    assert_eq!(found.faces.len(), face_keys(&before).len());
    assert_eq!(found.uncertain, Vec::new());
    let steeper = ops::cone(4., 0., 10.).expect("a steeper cone").0;
    let changed = compare(&before, &steeper, in_place());
    assert_eq!(changed.faces.len(), 1);
}

/// A sphere of radius 5 cut to what lies above `z` (or below, where `above` is false).
fn sphere_cap(z: f64, above: bool) -> Part {
    let mut part = ops::sphere(5.).expect("a sphere").0;
    let keep_out = match above {
        true => cuboid_at(20., 20., 20., Vector3::new(-10., -10., z - 20.)),
        false => cuboid_at(20., 20., 20., Vector3::new(-10., -10., z)),
    };
    ops::boolean(&mut part, &keep_out, ops::BooleanOp::Cut).expect("a cap");
    part
}

fn spherical(part: &Part) -> FaceKey {
    part.faces()
        .map(|(f, _)| f)
        .find(|&f| {
            matches!(
                part.face(f)
                    .expect("a face")
                    .surface_local()
                    .geometry
                    .as_ref(),
                golf_core::geometry::Surface::Sphere(_)
            )
        })
        .expect("a spherical face")
}

#[test]
fn caps_round_a_sphere_pole_share_area_and_caps_on_opposite_sides_do_not() {
    let top = sphere_cap(3., true);
    let higher = sphere_cap(4., true);
    let bottom = sphere_cap(-3., false);
    let turn = given(Isometry3::from_parts(
        Vector3::ZERO,
        Rotation3::from_rotation_z(1.3),
    ));
    let found = compare(&top, &higher, turn);
    assert_eq!(forward(&found, spherical(&top)), vec![spherical(&higher)]);
    let apart = compare(&top, &bottom, in_place());
    assert_eq!(forward(&apart, spherical(&top)), Vec::<FaceKey>::new());
    assert_eq!(apart.uncertain, Vec::new());
}

#[test]
fn a_quarter_of_a_torus_shares_area_with_a_whole_torus_turned_across_both_seams() {
    let whole = ops::torus(8., 2.).expect("a torus").0;
    let mut quarter = ops::torus(8., 2.).expect("another torus").0;
    let keep = cuboid_at(20., 20., 10., Vector3::new(-20., -20., -5.));
    ops::boolean(&mut quarter, &keep, ops::BooleanOp::Common).expect("a quarter");
    let found = compare(
        &whole,
        &quarter,
        given(Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_rotation_z(0.3),
        )),
    );
    let tube = |part: &Part| {
        part.faces()
            .map(|(f, _)| f)
            .find(|&f| {
                matches!(
                    part.face(f)
                        .expect("a face")
                        .surface_local()
                        .geometry
                        .as_ref(),
                    golf_core::geometry::Surface::Torus(_)
                )
            })
            .expect("a toroidal face")
    };
    assert_eq!(forward(&found, tube(&whole)), vec![tube(&quarter)]);
    assert_eq!(reverse(&found, tube(&quarter)), vec![tube(&whole)]);
    assert_eq!(found.uncertain, Vec::new());
}

/// Whether each pair's edges, `after`'s placed by `at`, run the way its spans say: by their
/// tangents where the middle of each span on the first edge lies on the second.
fn directions_agree(found: &EntityComparison, before: &Part, after: &Part, at: Isometry3) -> bool {
    found.edges.iter().all(|p| {
        let ca = before
            .edge_record(p.keys[0])
            .expect("an edge")
            .curve_local();
        let cb = after.edge_record(p.keys[1]).expect("an edge").curve_local();
        p.spans.iter().all(|s| {
            let middle = golf_core::geometry::Umm(0.5 * (s.params[0].0 + s.params[0].1));
            let on_b = cb
                .project(&at.inverse_transform_point(ca.point(middle)), None)
                .expect("the stretch lies on the second edge");
            let same = ca
                .tangent(middle)
                .dot(at.transform_vector(cb.tangent(on_b)))
                > 0.;
            s.same_direction == Some(same)
        })
    })
}

#[test]
fn edges_running_either_way_match_whole_and_in_part() {
    let before = cuboid(10., 10., 10.);
    let after = cuboid(10., 10., 10.);
    let half_turn = Rotation3::from_rotation_x(core::f64::consts::PI);
    let turn = Isometry3::from_parts(Vector3::new(0., 10., 10.), half_turn);
    let turned = compare(&before, &after, given(turn));
    assert_eq!(turned.edges.len(), 12);
    assert!(
        turned
            .edges
            .iter()
            .any(|p| p.spans[0].same_direction == Some(false))
    );
    assert!(directions_agree(&turned, &before, &after, turn));
    let shift = Isometry3::from_parts(Vector3::new(5., 10., 10.), half_turn);
    let shifted = compare(&before, &after, given(shift));
    assert_eq!(shifted.edges.len(), 4);
    assert!(directions_agree(&shifted, &before, &after, shift));
    let backward = compare(&after, &before, given(shift.inverse()));
    assert_eq!(backward.edges.len(), shifted.edges.len());
    assert!(directions_agree(
        &backward,
        &after,
        &before,
        shift.inverse()
    ));
}

#[test]
fn circular_rims_turned_across_their_seams_match_both_ways() {
    let before = ops::cylinder(5., 10.).expect("a cylinder").0;
    let after = ops::cylinder(5., 10.).expect("another cylinder").0;
    let turn = Isometry3::from_parts(Vector3::ZERO, Rotation3::from_rotation_z(2.5));
    let found = compare(&before, &after, given(turn));
    let rims = |part: &Part| {
        part.edges()
            .filter(|(_, e)| e.curve_local().period().is_some())
            .count()
    };
    let circles = found
        .edges
        .iter()
        .filter(|p| {
            before
                .edge_record(p.keys[0])
                .expect("an edge")
                .curve_local()
                .period()
                .is_some()
        })
        .count();
    assert_eq!(circles, rims(&before));
    let back = compare(&after, &before, given(turn.inverse()));
    assert_eq!(back.edges.len(), found.edges.len());
}

/// A lofted barrel: circles of radius 4, `waist` and 4 at heights 0, 5 and 10.
fn barrel(waist: f64) -> Part {
    let circle = |radius: f64| {
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.circle(golf_spaces::Point2::ZERO, radius);
        golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("the curves are valid"))
            .pop()
            .expect("the curves bound a region")
    };
    let (wide, narrow) = (circle(4.), circle(waist));
    let height = |z: f64| Isometry3::translation(0., 0., z);
    ops::loft(
        &[
            (&wide, height(0.)),
            (&narrow, height(5.)),
            (&wide, height(10.)),
        ],
        ops::LoftMatching::Length,
    )
    .expect("the sections loft")
    .0
}

fn lofted(part: &Part) -> Vec<FaceKey> {
    part.faces()
        .map(|(f, _)| f)
        .filter(|&f| {
            !matches!(
                part.face(f)
                    .expect("a face")
                    .surface_local()
                    .geometry
                    .as_ref(),
                golf_core::geometry::Surface::Plane(_)
            )
        })
        .collect()
}

#[test]
fn analytic_rims_align_a_barrel_and_the_final_comparison_keeps_the_loft() {
    let before = barrel(3.);
    let after = common::placed(&barrel(3.), &Isometry3::translation(20., 30., 40.));
    let found = compare(&before, &after, fitted());
    let walls = lofted(&before);
    assert!(!walls.is_empty());
    for wall in walls {
        assert_eq!(forward(&found, wall).len(), 1);
    }
    let explicit = compare(&before, &after, given(*found.after_to_before.raw()));
    assert_eq!(found.faces, explicit.faces);
}

#[test]
fn a_freeform_wall_turned_about_its_axis_is_matched() {
    let before = barrel(3.);
    let after = barrel(3.);
    let found = compare(
        &before,
        &after,
        given(Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_rotation_z(1.),
        )),
    );
    for wall in lofted(&before) {
        assert_eq!(forward(&found, wall).len(), 1, "a lofted wall is matched");
    }
    assert_eq!(found.uncertain, Vec::new());
    // A barrel with a different waist meets the first only along its rims.
    let wider = barrel(3.5);
    let changed = compare(&before, &wider, in_place());
    for wall in lofted(&before) {
        assert_eq!(forward(&changed, wall), Vec::<FaceKey>::new());
    }
    assert_eq!(changed.uncertain, Vec::new());
}

/// A cylinder of radius 5 from z = 0 to 20, cut to what lies below the plane z = 10 + x / 2.
fn slanted_cylinder() -> Part {
    let mut part = ops::cylinder(5., 20.).expect("a cylinder").0;
    let above = common::placed(
        &cuboid_at(40., 40., 40., Vector3::new(-20., -20., 0.)),
        &Isometry3::from_parts(
            Vector3::new(0., 0., 10.),
            Rotation3::from_rotation_y(-golf_spaces::real::atan(0.5)),
        ),
    );
    ops::boolean(&mut part, &above, ops::BooleanOp::Cut).expect("a slanted cut");
    part
}

fn elliptical(part: &Part, e: EdgeKey) -> bool {
    match part.edge_record(e).expect("an edge").curve_local() {
        golf_core::geometry::SpaceCurveRef::Free(c) => {
            c.geometry.kind() == golf_core::geometry::CurveKind::Ellipse
        }
        _ => false,
    }
}

#[test]
fn an_ellipse_matches_itself_and_its_half_turned_copy_running_the_other_way() {
    let before = slanted_cylinder();
    let after = slanted_cylinder();
    let ellipses = before
        .edges()
        .filter(|&(e, _)| elliptical(&before, e))
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    assert_eq!(ellipses.len(), 1, "the cut makes one elliptical edge");
    let same = compare(&before, &after, in_place());
    assert!(same.edges.iter().any(|p| p.keys[0] == ellipses[0]));
    // A half turn about the line along y through (0, 0, 10) keeps the cut plane and the axis,
    // carrying the lower piece onto the upper: they share the ellipse and no face.
    let turn = Isometry3::from_parts(
        Vector3::new(0., 0., 20.),
        Rotation3::from_rotation_y(core::f64::consts::PI),
    );
    let turned = compare(&before, &after, given(turn));
    let pairs = turned
        .edges
        .iter()
        .filter(|p| elliptical(&before, p.keys[0]) && elliptical(&after, p.keys[1]))
        .collect::<Vec<_>>();
    assert_eq!(pairs.len(), 1);
    assert!(directions_agree(&turned, &before, &after, turn));
    assert_eq!(turned.faces, Vec::new());
    assert_eq!(turned.uncertain, Vec::new());
}

#[test]
fn faces_facing_the_same_way_match_whatever_way_their_surfaces_are_parameterised() {
    let before = cuboid(10., 10., 10.);
    // Turned over onto the first box: its old top, a plane parameterised facing up, now faces
    // down in the plane z = 0, as the first box's bottom does.
    let turn = Isometry3::from_parts(
        Vector3::new(0., 10., 10.),
        Rotation3::from_rotation_x(core::f64::consts::PI),
    );
    let after = cuboid(10., 10., 10.);
    let found = compare(&before, &after, given(turn));
    let bottom = only_face(&before, Point3::ZERO, -Vector3::Z);
    let old_top = only_face(&after, Point3::new(0., 0., 10.), Vector3::Z);
    assert_eq!(forward(&found, bottom), vec![old_top]);
    assert_eq!(found.faces.len(), 6);
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn a_rod_in_a_hole_of_its_own_radius_shares_rims_but_not_its_wall() {
    let before = plate_with_holes(&[(30., 20., 4.)]);
    let rod = common::placed(
        &ops::cylinder(4., 10.).expect("a rod").0,
        &Isometry3::translation(30., 20., 0.),
    );
    let found = compare(&before, &rod, in_place());
    // The hole's wall faces the axis and the rod's faces away; the top and bottom discs lie in
    // the hole, outside the plate's faces.
    assert_eq!(found.faces, Vec::new());
    let rims = found
        .edges
        .iter()
        .filter(|p| {
            before
                .edge_record(p.keys[0])
                .expect("an edge")
                .curve_local()
                .period()
                .is_some()
        })
        .count();
    assert_eq!(rims, 2);
    assert_eq!(found.uncertain, Vec::new());
}

/// A 5 mm slab whose profile is a 40 by 10 rectangle with its top side an arc rising `bulge` at
/// its middle.
fn arched(bulge: f64) -> Part {
    let p = golf_spaces::Point2::new;
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.segment(p(0., 0.), p(40., 0.));
    sketch.segment(p(40., 0.), p(40., 10.));
    sketch
        .arc_through(p(40., 10.), p(20., 10. + bulge), p(0., 10.))
        .expect("an arc through three points");
    sketch.segment(p(0., 10.), p(0., 0.));
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid curves"))
        .pop()
        .expect("the profile bounds a region");
    ops::extrude(&region, &Isometry3::IDENTITY, 5.)
        .expect("the profile extrudes")
        .0
}

#[test]
fn the_fitted_residual_measures_an_arc_whose_ends_coincide() {
    let tolerance = 1e-3;
    let shift = 2e-4;
    let before = arched(3.);
    let after = common::placed(&arched(3. + shift), &Isometry3::translation(50., 20., 0.));
    let found = compare(
        &before,
        &after,
        CompareOptions {
            tolerance: Tolerance::given(tolerance).expect("a positive tolerance"),
            ..fitted()
        },
    );
    let PoseEvidence::Fitted { residual, .. } = found.pose else {
        panic!("a fitted pose")
    };
    // The vertices coincide, but the arcs are up to `shift` apart; a best fit can share that
    // error between the arc and the straight sides, but cannot remove half of it.
    let residual = residual.expect("matched witnesses");
    assert!(
        residual >= 0.5 * shift && residual <= tolerance,
        "residual {residual}"
    );
}

/// The parts of `solid` inside and outside `cutter`.
fn split(solid: Part, cutter: &Part) -> (Part, Part) {
    let mut inside = common::placed(&solid, &Isometry3::IDENTITY);
    let mut outside = solid;
    ops::boolean(&mut inside, cutter, ops::BooleanOp::Common).expect("a piece inside");
    ops::boolean(&mut outside, cutter, ops::BooleanOp::Cut).expect("a piece outside");
    (inside, outside)
}

#[test]
fn curved_pieces_meeting_only_along_their_boundaries_share_no_face() {
    let half = cuboid_at(30., 30., 30., Vector3::new(-15., 0., -10.));
    let pieces = [
        // Two halves of a cylinder wall meeting along their straight edges.
        split(ops::cylinder(5., 10.).expect("a cylinder").0, &half),
        // A cap of a sphere and the band below it, meeting along one circle.
        split(
            ops::sphere(5.).expect("a sphere").0,
            &cuboid_at(20., 20., 20., Vector3::new(-10., -10., 2.)),
        ),
        // A quarter of a torus and the rest of it, meeting along two circles.
        split(
            ops::torus(8., 2.).expect("a torus").0,
            &cuboid_at(20., 20., 10., Vector3::new(0., 0., -5.)),
        ),
        // A cone and its top, meeting along one circle.
        split(
            ops::cone(5., 0., 10.).expect("a cone").0,
            &cuboid_at(20., 20., 10., Vector3::new(-10., -10., 6.)),
        ),
    ];
    for (i, (inside, outside)) in pieces.iter().enumerate() {
        for (a, b) in [(inside, outside), (outside, inside)] {
            let found = compare(a, b, in_place());
            assert_eq!(found.faces, Vec::new(), "fixture {i}");
            assert_eq!(found.uncertain, Vec::new(), "fixture {i}");
        }
    }
}

fn tetrahedron(size: f64, at: Vector3) -> Part {
    let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z) * size + at;
    let points = vec![p(0., 0., 0.), p(1., 0., 0.), p(0., 1., 0.), p(0., 0., 1.)];
    let facets =
        golf_facets::FacetBody::new(points, vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]])
            .expect("the triangles name their points");
    golf_core::part::from_facets(&facets, 0.5).expect("the triangles group into faces")
}

#[test]
fn a_mesh_face_is_uncertain_with_the_faces_it_may_overlap_and_decided_alone() {
    let mesh = tetrahedron(4., Vector3::ZERO);
    let mesh_faces = face_keys(&mesh);
    let near = cuboid(10., 10., 10.);
    let far = cuboid_at(10., 10., 10., Vector3::new(100., 0., 0.));
    let empty = Part::new().expect("an empty part");
    for (side, before, after) in [(0, &mesh, &near), (1, &near, &mesh)] {
        let found = compare(before, after, in_place());
        assert_eq!(
            found
                .unsearched
                .iter()
                .map(|u| (u.side, u.key, u.reason))
                .collect::<Vec<_>>(),
            mesh_faces
                .iter()
                .map(|&f| (side, ops::EntityKey::Face(f), UncertainReason::Unreadable))
                .collect::<Vec<_>>()
        );
        // Each mesh face is uncertain with the box faces it lies on or crosses.
        for &f in &mesh_faces {
            let partners = found
                .uncertain
                .iter()
                .filter_map(|u| match u.keys {
                    EntityPairKeys::Face(keys) if keys[side] == f => {
                        assert_eq!(u.reason, UncertainReason::Unreadable);
                        Some(keys[1 - side])
                    }
                    _ => None,
                })
                .count();
            assert!(partners > 0, "a mesh face has possible partners");
        }
        assert_eq!(found.faces, Vec::new());
    }
    for (before, after) in [
        (&mesh, &far),
        (&far, &mesh),
        (&mesh, &empty),
        (&empty, &mesh),
    ] {
        let found = compare(before, after, in_place());
        assert_eq!(found.unsearched, Vec::new());
        assert_eq!(found.uncertain, Vec::new());
        assert_eq!(found.faces, Vec::new());
    }
}

#[test]
fn a_face_narrower_than_the_tolerance_inside_another_is_shared() {
    let tolerance = 1e-2;
    let before = cuboid(10., 10., 10.);
    let strip = cuboid(0.008, 5., 10.);
    let found = compare(
        &before,
        &strip,
        CompareOptions {
            tolerance: Tolerance::given(tolerance).expect("a positive tolerance"),
            ..given(Isometry3::translation(5., 2.5, 0.))
        },
    );
    let top = |part: &Part| only_face(part, Point3::new(0., 0., 10.), Vector3::Z);
    let bottom = |part: &Part| only_face(part, Point3::ZERO, -Vector3::Z);
    assert_eq!(forward(&found, top(&before)), vec![top(&strip)]);
    assert_eq!(forward(&found, bottom(&before)), vec![bottom(&strip)]);
    assert_eq!(found.uncertain, Vec::new());
}

/// A barrel standing on the middle of a 20 by 20 by 5 block's top, unioned with it.
fn block_with_barrel() -> Part {
    let mut block = cuboid(20., 20., 5.);
    let boss = common::placed(&barrel(3.), &Isometry3::translation(10., 10., 5.));
    ops::boolean(&mut block, &boss, ops::BooleanOp::Fuse).expect("a boss");
    block
}

#[test]
fn a_freeform_boss_standing_on_a_face_leaves_it_decided() {
    let before = cuboid(20., 20., 5.);
    let after = block_with_barrel();
    for (a, b) in [(&before, &after), (&after, &before)] {
        let found = compare(a, b, in_place());
        assert_eq!(found.uncertain, Vec::new());
    }
    let found = compare(&before, &after, in_place());
    let top = |part: &Part| only_face(part, Point3::new(0., 0., 5.), Vector3::Z);
    assert_eq!(forward(&found, top(&before)), vec![top(&after)]);
}

#[test]
fn a_cylinder_standing_on_a_freeform_face_leaves_it_decided() {
    let before = barrel(3.);
    let mut after = barrel(3.);
    // A rod along x through the waist, standing out of the wall on both sides.
    let rod = common::placed(
        &ops::cylinder(1., 20.).expect("a rod").0,
        &Isometry3::from_parts(
            Vector3::new(-10., 0., 5.),
            Rotation3::from_rotation_y(core::f64::consts::FRAC_PI_2),
        ),
    );
    ops::boolean(&mut after, &rod, ops::BooleanOp::Fuse).expect("a rod through the barrel");
    for (a, b) in [(&before, &after), (&after, &before)] {
        let found = compare(a, b, in_place());
        assert_eq!(found.uncertain, Vec::new());
    }
    let found = compare(&before, &after, in_place());
    for wall in lofted(&before) {
        assert_eq!(forward(&found, wall).len(), 1, "the wall keeps its piece");
    }
}

#[test]
fn a_narrow_piece_of_a_freeform_wall_is_matched_or_uncertain_in_either_order() {
    let before = barrel(3.);
    let turn = Isometry3::from_parts(Vector3::ZERO, Rotation3::from_rotation_z(1.));
    // A narrow strip of the turned wall, near its bottom rim and off any grid of the first wall.
    let mut piece = common::placed(&barrel(3.), &turn);
    let strip = cuboid_at(0.37, 10., 0.29, Vector3::new(3.51, -5., 0.13));
    ops::boolean(&mut piece, &strip, ops::BooleanOp::Common).expect("a narrow piece");
    let narrow = lofted(&piece);
    assert_eq!(narrow.len(), 1, "one piece of the wall");
    for (a, b, side) in [(&before, &piece, 1), (&piece, &before, 0)] {
        let found = compare(a, b, in_place());
        let decided = found.faces.iter().any(|p| p.keys[side] == narrow[0])
            || found
                .uncertain
                .iter()
                .any(|u| matches!(u.keys, EntityPairKeys::Face(keys) if keys[side] == narrow[0]));
        assert!(decided, "the narrow piece is matched or uncertain");
    }
    // A piece of a wider barrel is apart from the first wall everywhere but where it crosses it.
    let mut apart = barrel(3.5);
    ops::boolean(&mut apart, &strip, ops::BooleanOp::Common).expect("a piece apart");
    let found = compare(&before, &apart, in_place());
    assert_eq!(found.faces, Vec::new());
    assert_eq!(found.uncertain, Vec::new());
}

/// An edge of `part` whose middle is `at`.
fn edge_at(part: &Part, at: Point3) -> EdgeKey {
    part.edges()
        .find(|(_, rec)| {
            let (from, to) = rec.range();
            let middle = golf_core::geometry::Umm(0.5 * (from.0 + to.0));
            (rec.curve_local().point(middle) - at).length() <= POINT_ROUNDING
        })
        .expect("an edge through the point")
        .0
}

#[test]
fn collinear_edges_overlapping_end_to_end_are_apart_slivers_or_shared_by_length() {
    let tolerance = 1e-3;
    let before = cuboid(10., 10., 10.);
    let after = cuboid(10., 10., 10.);
    let along = edge_at(&before, Point3::new(5., 0., 0.));
    let shared = |overlap: f64| {
        let found = compare(
            &before,
            &after,
            CompareOptions {
                tolerance: Tolerance::given(tolerance).expect("a positive tolerance"),
                ..given(Isometry3::translation(10. - overlap, 0., 0.))
            },
        );
        let theirs = edge_at(
            &after,
            Point3::new(5. + 10. - overlap, 0., 0.) - Vector3::new(10. - overlap, 0., 0.),
        );
        let keys = [along, theirs];
        let paired = found.edges.iter().any(|p| p.keys == keys);
        let reason = found
            .uncertain
            .iter()
            .find(|u| u.keys == EntityPairKeys::Edge(keys))
            .map(|u| u.reason);
        (paired, reason)
    };
    assert_eq!(shared(0.), (false, None));
    assert_eq!(
        shared(1.5 * tolerance),
        (false, Some(UncertainReason::Sliver))
    );
    assert_eq!(shared(3. * tolerance), (true, None));
}

#[test]
fn neighbours_within_their_records_tolerance_only_touch() {
    // Two boxes side by side whose shared side is 1e-6 mm apart: well inside the 1e-3 mm the
    // records claim, so their coplanar tops touch along a line.
    let gap = 1e-6;
    let loose = 1e-3;
    let loosen = |part: Part| {
        let (faces, edges, vertices) = (face_keys(&part), edge_keys(&part), vertex_keys(&part));
        let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        for f in faces {
            let reference = edit.face(f).expect("a face of the part");
            edit.set_face_tolerance(reference, loose, false)
                .expect("a valid tolerance");
        }
        for e in edges {
            let reference = edit.edge(e).expect("an edge of the part");
            edit.set_edge_tolerance(reference, loose, false)
                .expect("a valid tolerance");
        }
        for v in vertices {
            let reference = edit.vertex(v).expect("a vertex of the part");
            edit.set_vertex_tolerance(reference, loose, false)
                .expect("a valid tolerance");
        }
        edit.materialize()
            .expect("the batch preserves part structure");
        operation.commit().expect("the edit accepts").0
    };
    let before = loosen(cuboid(10., 10., 10.));
    let after = loosen(cuboid(10., 10., 10.));
    let found = compare(
        &before,
        &after,
        given(Isometry3::translation(10. - gap, 0., 0.)),
    );
    assert_eq!(found.faces, Vec::new());
    assert_eq!(found.uncertain, Vec::new());
}

#[test]
fn contact_slivers_and_overlap_are_told_apart_a_kilometre_from_the_origin() {
    let far = Vector3::new(1e6, -1e6, 1e6);
    let before = cuboid_at(10., 10., 10., far);
    let after = cuboid_at(10., 10., 10., far);
    let top = |part: &Part| only_face(part, Point3::new(0., 0., 10.), Vector3::Z);
    let at = |x: f64| compare(&before, &after, given(Isometry3::translation(x, 0., 0.)));
    let tolerance = at(0.).tolerance;
    let contact = at(10.);
    assert_eq!(contact.faces, Vec::new());
    assert_eq!(contact.uncertain, Vec::new());
    let sliver = at(10. - 0.5 * tolerance);
    assert_eq!(sliver.faces, Vec::new());
    assert!(sliver.uncertain.contains(&ops::UncertainPair {
        keys: EntityPairKeys::Face([top(&before), top(&after)]),
        reason: UncertainReason::Sliver,
    }));
    let half = at(5.);
    assert_eq!(forward(&half, top(&before)), vec![top(&after)]);
    assert_eq!(half.uncertain, Vec::new());
}

#[test]
fn swapping_the_parts_swaps_uncertain_pairs_too() {
    let tolerance = 1e-3;
    let options = |x: f64| CompareOptions {
        tolerance: Tolerance::given(tolerance).expect("a positive tolerance"),
        ..given(Isometry3::translation(x, 0., 0.))
    };
    let swapped = |found: &EntityComparison| {
        let mut keys = found
            .uncertain
            .iter()
            .map(|u| {
                let keys = match u.keys {
                    EntityPairKeys::Face([a, b]) => EntityPairKeys::Face([b, a]),
                    EntityPairKeys::Edge([a, b]) => EntityPairKeys::Edge([b, a]),
                    EntityPairKeys::Vertex([a, b]) => EntityPairKeys::Vertex([b, a]),
                };
                (keys, u.reason)
            })
            .collect::<Vec<_>>();
        keys.sort_by_key(|k| k.0);
        keys
    };
    let pairs = |found: &EntityComparison| {
        found
            .uncertain
            .iter()
            .map(|u| (u.keys, u.reason))
            .collect::<Vec<_>>()
    };
    // A sliver between boxes.
    let (a, b) = (cuboid(10., 10., 10.), cuboid(10., 10., 10.));
    let shift = 10. - 0.5 * tolerance;
    let there = compare(&a, &b, options(shift));
    let back = compare(&b, &a, options(-shift));
    assert!(!there.uncertain.is_empty());
    assert_eq!(pairs(&there), swapped(&back));
    // A freeform wall turned about its axis.
    let turn = Isometry3::from_parts(Vector3::ZERO, Rotation3::from_rotation_z(1.));
    let (c, d) = (barrel(3.), barrel(3.));
    let there = compare(&c, &d, given(turn));
    let back = compare(&d, &c, given(turn.inverse()));
    assert_eq!(pairs(&there), swapped(&back));
    let mut faces = back
        .faces
        .iter()
        .map(|p| FacePair {
            keys: [p.keys[1], p.keys[0]],
        })
        .collect::<Vec<_>>();
    faces.sort();
    assert_eq!(there.faces, faces);
}

#[test]
fn a_small_length_change_does_not_move_an_identity_alignment() {
    let tolerance = 1e-3;
    let extra = 0.5 * tolerance;
    let before = cuboid(100., 50., 5.);
    let after = cuboid(100. + extra, 50., 5.);
    let found = compare(
        &before,
        &after,
        CompareOptions {
            tolerance: Tolerance::given(tolerance).expect("a positive tolerance"),
            ..fitted()
        },
    );
    // The unchanged end stays at the origin. Sharing the extra length between both ends
    // would reduce the largest mismatch but move every unchanged vertex.
    assert_eq!(found.after_to_before, Rigid::IDENTITY);
    let PoseEvidence::Fitted {
        residual: Some(error),
        ..
    } = found.pose
    else {
        panic!("expected a fitted pose with a measured residual")
    };
    assert!((error - extra).abs() < POINT_ROUNDING);
}

#[test]
fn a_fitted_plate_a_few_tolerances_longer_is_uncertain_at_both_ends() {
    let tolerance = 1e-3;
    let before = cuboid(100., 50., 5.);
    let mut after = cuboid(100. + 3. * tolerance, 50., 5.);
    // A hole moved 1 mm, far outside the alignment's error.
    let hole = |part: &mut Part, x: f64| {
        let tool = common::placed(
            &ops::cylinder(3., 20.).expect("a hole tool").0,
            &Isometry3::translation(x, 25., -5.),
        );
        ops::boolean(part, &tool, ops::BooleanOp::Cut).expect("a hole");
    };
    let mut before = before;
    hole(&mut before, 30.);
    hole(&mut after, 31.);
    let motion = Isometry3::from_parts(
        Vector3::new(200., 40., -30.),
        Rotation3::from_axis_angle(Vector3::new(1., 2., 3.).normalize(), 0.7),
    );
    let after = common::placed(&after, &motion);
    let found = compare(
        &before,
        &after,
        CompareOptions {
            tolerance: Tolerance::given(tolerance).expect("a positive tolerance"),
            ..fitted()
        },
    );
    let matcher = ops::PartMatcher::new(&after);
    let target = ops::PartMatcher::new(&before);
    let options = ops::MatchOptions {
        position_slack: tolerance,
        chord_slack: 4. * tolerance,
        radius_slack: 4. * tolerance,
        vote_distance: 4. * tolerance,
        ..Default::default()
    };
    let shared = matcher
        .compare(&target, options)
        .expect("automatic alignment");
    assert!(shared.work.verified <= options.max_verifications);
    let best = &shared.alignments[0];
    assert_ne!(best.fitted_transform(), best.source_to_target);
    assert_eq!(best.fitted_transform(), found.after_to_before);
    let direct = matcher
        .classify_at(&target, best.source_to_target, tolerance)
        .expect("fixed pose");
    assert_eq!(direct.coverage, best.coverage);
    assert_eq!(direct.fitted_transform(), best.source_to_target);
    let PoseEvidence::Fitted { residual, .. } = found.pose else {
        panic!("a fitted pose")
    };
    // The best fit shares the extra length between the ends, so neither end is within the
    // tolerance; the error is reported and decides which pairs are uncertain.
    assert!(residual.expect("matched witnesses") > tolerance);
    assert!(issue_codes(&found).contains(&ops::ComparisonIssueCode::AlignmentResidual));
    let end =
        |part: &Part, x: f64| only_face(part, Point3::new(x, 0., 0.), Vector3::X * x.signum());
    let start = |part: &Part| only_face(part, Point3::ZERO, -Vector3::X);
    let uncertain_faces = found
        .uncertain
        .iter()
        .filter_map(|u| match u.keys {
            EntityPairKeys::Face(keys) => {
                assert_eq!(u.reason, UncertainReason::PoseResidual);
                Some(keys)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let longer = common::placed(&after, &motion.inverse());
    let mut expected = vec![
        [start(&before), start(&longer)],
        [end(&before, 100.), end(&longer, 100. + 3. * tolerance)],
    ];
    expected.sort();
    assert_eq!(uncertain_faces, expected);
    // The edges and vertices of both ends are uncertain too.
    let count = |kind: fn(&EntityPairKeys) -> bool| {
        found.uncertain.iter().filter(|u| kind(&u.keys)).count()
    };
    assert_eq!(count(|k| matches!(k, EntityPairKeys::Edge(_))), 8);
    assert_eq!(count(|k| matches!(k, EntityPairKeys::Vertex(_))), 8);
    // The top, bottom and long sides match; the moved hole's wall is decided unmatched.
    assert_eq!(found.faces.len(), 4);
    assert!(
        found
            .uncertain
            .iter()
            .all(|u| matches!(u.reason, UncertainReason::PoseResidual))
    );
}
