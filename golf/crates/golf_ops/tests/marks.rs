/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Marks, curves on faces that bound nothing, as CONTRACT.md's "Marks" section sets out.

use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_ops::OpError;
use golf_ops::add_mark;
use golf_ops::face_cut;
use golf_ops::split_faces;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;

const TOLERANCE: f64 = 1e-6;

/// The box's side, which sizes the rounding of points on it.
const SIDE: f64 = 2.;

fn line(from: Point3, to: Point3) -> (SpaceCurve, (f64, f64)) {
    let (line, placement) = Line::between(&from, &to).expect("the ends differ");
    let span = line.length();
    let placement = Rigid::new(placement).expect("a finite placement");
    (SpaceCurve::free(Curve::Line(line), placement), (0., span))
}

/// The face of `part` whose vertices are all at height `z`.
fn face_at(part: &Part, z: f64) -> FaceKey {
    part.faces()
        .find(|(_, f)| {
            f.loops().iter().flatten().all(|c| {
                part.edge(c.edge_key()).is_ok_and(|e| {
                    e.ends()
                        .iter()
                        .all(|&v| part.vertex(v).is_ok_and(|v| v.point_local().z == z))
                })
            })
        })
        .map(|(k, _)| k)
        .expect("the part has the face")
}

/// The ends of each mark of `face`, in the part's coordinates.
fn mark_ends(part: &Part, face: FaceKey) -> Vec<[Point3; 2]> {
    let record = part.face_record(face).expect("the face");
    part.face_marks(face)
        .map(|(_, mark)| {
            let curve = mark
                .curve_on(record.owned_surface_local())
                .expect("a mark raises onto its face");
            let (from, to) = mark.range();
            [curve.point(from), curve.point(to)]
        })
        .collect()
}

/// Whether `found` holds `expected`, each pair in either order, within rounding of the box's size.
fn same_ends(found: &[[Point3; 2]], expected: &[[Point3; 2]]) -> bool {
    let near = golf_spaces::rounding::of(SIDE);
    let one = |a: &[Point3; 2], b: &[Point3; 2]| {
        let close = |p: Point3, q: Point3| (p - q).length() <= near;
        (close(a[0], b[0]) && close(a[1], b[1])) || (close(a[0], b[1]) && close(a[1], b[0]))
    };
    found.len() == expected.len() && expected.iter().all(|e| found.iter().any(|f| one(f, e)))
}

fn cube() -> Part {
    golf_ops::cuboid(SIDE, SIDE, SIDE).expect("a box").0
}

fn marked(
    part: &mut Part,
    face: FaceKey,
    from: Point3,
    to: Point3,
) -> Vec<golf_core::part::MarkKey> {
    let (curve, range) = line(from, to);
    add_mark(part, face, &curve, range, TOLERANCE)
        .expect("the curve marks the face")
        .marks
}

fn p(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

#[test]
fn a_mark_is_on_its_face_and_in_no_loop() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    let made = marked(&mut part, top, p(0., 2., 2.), p(1.2, 0.8, 2.));
    let top = face_at(&part, 2.);
    assert_eq!(made, part.face_mark_keys(top));
    assert!(same_ends(
        &mark_ends(&part, top),
        &[[p(0., 2., 2.), p(1.2, 0.8, 2.)]]
    ));
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.validate_marks(), vec![]);
    assert_eq!(
        [
            part.faces().count(),
            part.edges().count(),
            part.vertices().count()
        ],
        [6, 12, 8]
    );
}

#[test]
fn a_curve_is_marked_only_inside_its_face() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    marked(&mut part, top, p(-1., 1., 2.), p(1., 1., 2.));
    let top = face_at(&part, 2.);
    assert!(same_ends(
        &mark_ends(&part, top),
        &[[p(0., 1., 2.), p(1., 1., 2.)]]
    ));
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.validate_marks(), vec![]);
    // The edge x = 0 the mark ends inside is split there.
    assert_eq!(
        [
            part.faces().count(),
            part.edges().count(),
            part.vertices().count()
        ],
        [6, 13, 9]
    );
    assert!(
        part.vertices()
            .any(|(_, v)| v.point_local() == p(0., 1., 2.))
    );
}

#[test]
fn crossing_marks_are_split_where_they_cross() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    marked(&mut part, top, p(0.5, 1., 2.), p(1.5, 1., 2.));
    let top = face_at(&part, 2.);
    let made = marked(&mut part, top, p(1., 0.5, 2.), p(1., 1.5, 2.));
    let top = face_at(&part, 2.);
    assert_eq!(made, part.face_mark_keys(top)[2..]);
    let middle = p(1., 1., 2.);
    assert!(same_ends(
        &mark_ends(&part, top),
        &[
            [p(0.5, 1., 2.), middle],
            [middle, p(1.5, 1., 2.)],
            [p(1., 0.5, 2.), middle],
            [middle, p(1., 1.5, 2.)],
        ]
    ));
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn a_curve_outside_its_face_is_refused() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    let (curve, range) = line(p(3., 1., 2.), p(4., 1., 2.));
    assert_eq!(
        add_mark(&mut part, top, &curve, range, TOLERANCE).map(|_| ()),
        Err(OpError::Invalid("no part of the curve is inside its face"))
    );
}

#[test]
fn a_cut_that_ends_inside_its_face_becomes_a_mark() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    let (curve, range) = line(p(1., -1., 2.), p(1., 1., 2.));
    let cut = face_cut(&part, top, &curve, range, TOLERANCE).expect("on the face");
    let record = split_faces(&mut part, &[cut], TOLERANCE).expect("the cut is a mark");
    assert!(record.edges.is_empty());
    let top = face_at(&part, 2.);
    assert!(same_ends(
        &mark_ends(&part, top),
        &[[p(1., 0., 2.), p(1., 1., 2.)]]
    ));
    // The edge the mark ends on is split there.
    assert_eq!(
        [
            part.faces().count(),
            part.edges().count(),
            part.vertices().count()
        ],
        [6, 13, 9]
    );
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn a_mark_that_closes_a_region_with_a_cut_becomes_an_edge() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    // The mark from the left side to x = 1, then a cut along x = 1 across the face: the mark
    // splits the left half in two.
    marked(&mut part, top, p(0., 1., 2.), p(1., 1., 2.));
    let top = face_at(&part, 2.);
    let (curve, range) = line(p(1., -1., 2.), p(1., 3., 2.));
    let cut = face_cut(&part, top, &curve, range, TOLERANCE).expect("on the face");
    let record = split_faces(&mut part, &[cut], TOLERANCE).expect("the face splits");
    let pieces = &record.faces[0].1;
    assert_eq!(pieces.len(), 3);
    assert!(part.marks().next().is_none());
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.faces().count(), 8);
}

#[test]
fn an_edge_made_from_a_mark_records_the_mark_as_its_source() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    let made_mark = marked(&mut part, top, p(0., 1., 2.), p(1., 1., 2.))[0];
    let top = face_at(&part, 2.);
    let input = part.key();
    let (curve, range) = line(p(1., -1., 2.), p(1., 3., 2.));
    let cut = face_cut(&part, top, &curve, range, TOLERANCE).expect("on the face");
    let record = split_faces(&mut part, &[cut], TOLERANCE).expect("the face splits");
    let ends = |e: &golf_core::geometry::Edge| {
        e.ends().map(|v| {
            part.vertex(v)
                .expect("an edge's end is a vertex")
                .point_local()
        })
    };
    let made = part
        .edges()
        .filter(|(_, e)| same_ends(&[ends(e)], &[[p(0., 1., 2.), p(1., 1., 2.)]]))
        .map(|(k, _)| k)
        .collect::<Vec<_>>();
    assert_eq!(made.len(), 1);
    let mark = golf_core::part::EntityIdentity {
        part: input,
        key: Entity::Mark(made_mark),
    };
    assert!(
        record
            .record
            .sources
            .contains(&(Entity::Edge(made[0]), mark))
    );
}

/// The box sliced by the plane through `point` with normal `normal`, keeping both sides.
fn sliced(part: &mut Part, point: Point3, normal: Vector3, across: Vector3) {
    let isometry =
        golf_core::geometry::isometry_from_axes(point, normal, across).expect("a unit normal");
    let plane = Placed::new(Surface::Plane(Plane), Rigid::new(isometry).expect("finite"));
    golf_ops::slice_by_surface(part, plane, true).expect("the plane cuts the box");
}

#[test]
fn a_slice_across_a_mark_leaves_a_mark_on_each_side() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    marked(&mut part, top, p(0.2, 1.8, 2.), p(1.2, 0.8, 2.));
    sliced(&mut part, p(0., 1.5, 0.), Vector3::Y, Vector3::X);
    assert_eq!(part.bodies().count(), 2);
    let ends = part
        .marks()
        .flat_map(|(f, _)| mark_ends(&part, f))
        .collect::<Vec<_>>();
    let crossing = p(0.5, 1.5, 2.);
    assert!(same_ends(
        &ends,
        &[[p(0.2, 1.8, 2.), crossing], [crossing, p(1.2, 0.8, 2.)]]
    ));
    assert_eq!(part.faces().count(), 12);
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn a_mark_that_closes_a_region_with_a_slice_becomes_an_edge() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    // From the corner (0, 2) to (1.2, 0.8): above y = 1.5 it cuts a triangle off the top.
    marked(&mut part, top, p(0., 2., 2.), p(1.2, 0.8, 2.));
    sliced(&mut part, p(0., 1.5, 0.), Vector3::Y, Vector3::X);
    let ends = part
        .marks()
        .flat_map(|(f, _)| mark_ends(&part, f))
        .collect::<Vec<_>>();
    let crossing = p(0.5, 1.5, 2.);
    assert!(same_ends(&ends, &[[crossing, p(1.2, 0.8, 2.)]]));
    // The top above the plane is two faces.
    assert_eq!(part.faces().count(), 13);
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn a_slice_along_a_mark_takes_it_into_the_new_edge() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    // Along the diagonal x + y = 2, from the corner (0, 2) to (1.2, 0.8).
    marked(&mut part, top, p(0., 2., 2.), p(1.2, 0.8, 2.));
    let normal = Vector3::new(1., 1., 0.).normalize();
    sliced(&mut part, p(1., 1., 0.), normal, Vector3::Z);
    assert!(part.marks().next().is_none());
    // The cut across the top is split at the mark's end: two edges on each side.
    let on_plane = |e: golf_core::part::EdgeKey| {
        let edge = part.edge_record(e).expect("an edge");
        edge.end_points_local()
            .iter()
            .all(|q| (q.x + q.y - SIDE).abs() <= golf_spaces::rounding::of(SIDE))
    };
    let top_cuts = part
        .edges()
        .filter(|&(e, edge)| on_plane(e) && edge.end_points_local().iter().all(|q| q.z == 2.))
        .count();
    assert_eq!(top_cuts, 4);
    assert_eq!(part.validate(), vec![]);
}

#[test]
fn a_cookie_cut_across_a_mark_keeps_the_part_on_the_faces_it_keeps() {
    // A slab past y = 1.5 that covers the box's whole width and height.
    let (mut tool, _) = golf_ops::cuboid(4., 2., 4.).expect("a box");
    tool.edit(|op| op.move_by(&Isometry3::translation(-1., 1.5, -1.)))
        .expect("the move is rigid");
    let crossing = p(0.5, 1.5, 2.);
    for (op, expected) in [
        (golf_ops::BooleanOp::Cut, [crossing, p(1.2, 0.8, 2.)]),
        (golf_ops::BooleanOp::Common, [p(0.2, 1.8, 2.), crossing]),
    ] {
        let mut part = marked_cube();
        golf_ops::cookie_cut(&mut part, &tool, op).expect("the slab cuts the box");
        assert!(same_ends(&all_ends(&part), &[expected]));
        assert_eq!(part.validate(), vec![]);
        assert_eq!(part.validate_marks(), vec![]);
    }
}

/// The ends of every mark of `part`, in the part's coordinates.
fn all_ends(part: &Part) -> Vec<[Point3; 2]> {
    part.marks()
        .flat_map(|(face, _)| {
            let placement = part
                .body_placement(golf_core::part::Entity::Face(face))
                .expect("the face is placed")
                .rigid();
            mark_ends(part, face)
                .into_iter()
                .map(move |ends| ends.map(|q| placement * q))
        })
        .collect()
}

fn marked_cube() -> Part {
    let mut part = cube();
    let top = face_at(&part, 2.);
    marked(&mut part, top, p(0.2, 1.8, 2.), p(1.2, 0.8, 2.));
    part
}

#[test]
fn marks_move_with_their_face() {
    let mut part = marked_cube();
    part.edit(|op| op.move_by(&Isometry3::translation(1., 2., 3.)))
        .expect("the part moves");
    assert!(same_ends(
        &all_ends(&part),
        &[[p(1.2, 3.8, 5.), p(2.2, 2.8, 5.)]]
    ));
}

#[test]
fn marks_are_mirrored_with_their_face() {
    let mut part = marked_cube();
    let mirror = golf_core::geometry::Mirror::new(Point3::ZERO, Vector3::X).expect("a plane");
    part.edit(|op| op.mirror_by(&mirror))
        .expect("the part mirrors");
    assert!(same_ends(
        &all_ends(&part),
        &[[p(-0.2, 1.8, 2.), p(-1.2, 0.8, 2.)]]
    ));
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn a_face_revised_on_its_surface_keeps_its_marks_and_one_moved_off_it_drops_them() {
    let mut part = marked_cube();
    let top = face_at(&part, 2.);
    part.edit(|op| {
        let mut batch = op.batch()?;
        let face = batch.face(top)?;
        batch.set_face_tolerance(face, 1e-5, false)?;
        batch.materialize().map(|_| ())
    })
    .expect("the tolerance is raised");
    assert_eq!(all_ends(&part).len(), 1);
    let top = face_at(&part, 2.);
    let record = part.face_record(top).expect("the top").clone();
    part.edit(|op| {
        let mut batch = op.batch()?;
        let face = batch.face(top)?;
        let surface = batch.surface(record.surface.key)?;
        let turned = Isometry3::rotation(Vector3::Z * 0.5) * *record.placement_local.raw();
        batch.set_face_surface(face, surface, turned, record.same_sense)?;
        batch.materialize().map(|_| ())
    })
    .expect("the surface is turned in its plane");
    assert!(part.marks().next().is_none());
}

#[test]
fn marks_that_leave_their_face_or_cross_are_found() {
    let part = cube();
    let top = face_at(&part, 2.);
    let pcurve = |from: Point3, to: Point3| {
        let record = part.face_record(top).expect("the top");
        let (curve, range) = line(from, to);
        golf_ops::face_cut(&part, top, &curve, range, TOLERANCE)
            .map(|cut| {
                golf_core::geometry::Mark::new(
                    (*cut.curve).clone(),
                    (Umm(cut.range.0), Umm(cut.range.1)),
                    0.,
                )
                .expect("a mark")
            })
            .map(|mark| (mark, record.tolerance()))
            .expect("on the top")
            .0
    };
    let with = |marks: Vec<golf_core::geometry::Mark>| {
        let mut part = part.fork().expect("a fork").0;
        part.edit(|op| {
            let mut batch = op.batch()?;
            let face = batch.face(top)?;
            let marks = marks
                .into_iter()
                .map(|mark| golf_core::part::MarkInput::Made(mark, Vec::new()))
                .collect();
            batch.set_face_marks(face, marks)?;
            batch.materialize().map(|_| ())
        })
        .expect("marks are set");
        let top = face_at(&part, 2.);
        (
            part.validate_marks(),
            top,
            part.face_mark_keys(top).to_vec(),
        )
    };
    let (issues, top, keys) = with(vec![pcurve(p(-1., 1., 2.), p(1., 1., 2.))]);
    assert_eq!(
        issues,
        vec![golf_core::part::Issue::MarkOutside {
            face: top,
            mark: keys[0]
        }]
    );
    let (issues, top, keys) = with(vec![
        pcurve(p(0.5, 1., 2.), p(1.5, 1., 2.)),
        pcurve(p(1., 0.5, 2.), p(1., 1.5, 2.)),
    ]);
    assert_eq!(
        issues,
        vec![
            golf_core::part::Issue::MarksCross {
                face: top,
                first: keys[0],
                second: keys[1]
            },
            golf_core::part::Issue::MarksCross {
                face: top,
                first: keys[1],
                second: keys[0]
            },
        ]
    );
    let (issues, top, keys) = with(vec![pcurve(p(0.5, 0., 2.), p(1.5, 0., 2.))]);
    assert!(
        matches!(issues.as_slice(), [golf_core::part::Issue::MarkAlong { face, mark, .. }] if *face == top && *mark == keys[0])
    );
}

fn cut_along(part: &mut Part, face: FaceKey, from: Point3, to: Point3) -> golf_ops::SplitRecord {
    let (curve, range) = line(from, to);
    let cut = face_cut(part, face, &curve, range, TOLERANCE).expect("on the face");
    split_faces(part, &[cut], TOLERANCE).expect("the face splits")
}

/// The face of `part` at height `z` whose loops reach `x`.
fn piece_at(part: &Part, z: f64, x: f64) -> FaceKey {
    part.faces()
        .find(|(_, f)| {
            let edges = f.loops().iter().flatten().collect::<Vec<_>>();
            let at = |q: Point3| q.z == z;
            edges.iter().all(|c| {
                part.edge(c.edge_key())
                    .is_ok_and(|e| e.end_points_local().iter().all(|&q| at(q)))
            }) && edges.iter().any(|c| {
                part.edge(c.edge_key())
                    .is_ok_and(|e| e.end_points_local().iter().any(|q| q.x == x))
            })
        })
        .map(|(k, _)| k)
        .expect("the piece")
}

#[test]
fn splitting_one_face_keeps_the_marks_of_another_on_its_surface() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    // The top in two halves on one surface, x < 1 and x > 1, each marked.
    cut_along(&mut part, top, p(1., -1., 2.), p(1., 3., 2.));
    let left = piece_at(&part, 2., 0.);
    marked(&mut part, left, p(0.2, 0.5, 2.), p(0.8, 0.5, 2.));
    let right = piece_at(&part, 2., 2.);
    marked(&mut part, right, p(1.2, 1.5, 2.), p(1.8, 1.5, 2.));
    // Cutting the left half across its mark leaves the right half's mark as it was.
    let left = piece_at(&part, 2., 0.);
    cut_along(&mut part, left, p(0.5, -1., 2.), p(0.5, 3., 2.));
    let ends = all_ends(&part);
    let crossing = p(0.5, 0.5, 2.);
    assert!(same_ends(
        &ends,
        &[
            [p(0.2, 0.5, 2.), crossing],
            [crossing, p(0.8, 0.5, 2.)],
            [p(1.2, 1.5, 2.), p(1.8, 1.5, 2.)],
        ]
    ));
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn a_cut_that_stops_just_short_of_an_edge_is_refused() {
    let part = cube();
    let top = face_at(&part, 2.);
    // From the side y = 0 to 3e-5 short of the side y = 2: further than the cut's reach of the
    // edge, so not found to meet it, but within twice that reach.
    let (curve, range) = line(p(1., -1., 2.), p(1., 2. - 3e-5, 2.));
    let cut = face_cut(&part, top, &curve, range, TOLERANCE).expect("on the face");
    let mut copy = part.fork().expect("a fork").0;
    assert_eq!(
        split_faces(&mut copy, &[cut], TOLERANCE).map(|_| ()),
        Err(OpError::Unsupported(
            "a cut that ends near its face's boundary without meeting it"
        ))
    );
}

#[test]
fn an_open_cut_wholly_inside_a_face_keeps_both_ends() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    let ends = [p(0.5, 1., 2.), p(1., 1., 2.)];
    let (curve, range) = line(ends[0], ends[1]);
    let cut = face_cut(&part, top, &curve, range, TOLERANCE).expect("on the face");
    let record = split_faces(&mut part, &[cut], TOLERANCE).expect("the cut is a mark");
    assert!(record.edges.is_empty());
    assert!(same_ends(&mark_ends(&part, face_at(&part, 2.)), &[ends]));
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn cuts_that_end_just_apart_are_refused() {
    let part = cube();
    let top = face_at(&part, 2.);
    let cuts = [
        line(p(0.5, 1., 2.), p(1., 1., 2.)),
        line(p(1. + 3e-5, 1., 2.), p(1.5, 1., 2.)),
    ]
    .iter()
    .map(|(curve, range)| face_cut(&part, top, curve, *range, TOLERANCE).expect("on the face"))
    .collect::<Vec<_>>();
    let mut copy = part.fork().expect("a fork").0;
    assert_eq!(
        split_faces(&mut copy, &cuts, TOLERANCE).map(|_| ()),
        Err(OpError::Unsupported(
            "cuts that end near each other without meeting"
        ))
    );
}

#[test]
fn a_split_reports_the_marks_it_made() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    let record = cut_along(&mut part, top, p(1., -1., 2.), p(1., 1., 2.));
    assert!(record.faces.iter().all(|(_, pieces)| pieces.len() == 1));
    assert_eq!(record.marks.len(), 1);
}

#[test]
fn a_mark_that_becomes_an_edge_is_reported_dropped() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    marked(&mut part, top, p(0., 1., 2.), p(1., 1., 2.));
    let top = face_at(&part, 2.);
    let input = part.key();
    let record = cut_along(&mut part, top, p(1., -1., 2.), p(1., 3., 2.)).record;
    assert_eq!(record.dropped_marks.len(), 1);
    assert_eq!(record.dropped_marks[0].count, 1);
    assert_eq!(record.dropped_marks[0].face.part, input);
}

#[test]
fn faces_merged_in_a_fuse_keep_the_marks_of_both() {
    // Two boxes side by side, both tops marked: the fuse merges the tops into one face.
    let mut part = marked_cube();
    let mut tool = cube();
    let top = face_at(&tool, 2.);
    marked(&mut tool, top, p(0.4, 0.2, 2.), p(1.4, 1.2, 2.));
    tool.edit(|op| op.move_by(&Isometry3::translation(SIDE, 0., 0.)))
        .expect("the tool moves");
    part.edit_with_report(|op| golf_ops::apply_booleans(op, &[&tool], golf_ops::BooleanOp::Fuse))
        .expect("the boxes join");
    assert_eq!(part.faces().count(), 6);
    assert!(same_ends(
        &all_ends(&part),
        &[
            [p(0.2, 1.8, 2.), p(1.2, 0.8, 2.)],
            [p(2.4, 0.2, 2.), p(3.4, 1.2, 2.)],
        ]
    ));
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn healing_two_marked_halves_of_a_face_keeps_both_marks() {
    let mut part = cube();
    let top = face_at(&part, 2.);
    cut_along(&mut part, top, p(1., -1., 2.), p(1., 3., 2.));
    let left = piece_at(&part, 2., 0.);
    marked(&mut part, left, p(0.2, 0.5, 2.), p(0.8, 0.5, 2.));
    let right = piece_at(&part, 2., 2.);
    marked(&mut part, right, p(1.2, 1.5, 2.), p(1.8, 1.5, 2.));
    golf_ops::heal(&mut part).expect("the halves join");
    assert_eq!(part.faces().count(), 6);
    assert!(same_ends(
        &all_ends(&part),
        &[
            [p(0.2, 0.5, 2.), p(0.8, 0.5, 2.)],
            [p(1.2, 1.5, 2.), p(1.8, 1.5, 2.)],
        ]
    ));
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn pieces_pass_on_inner_booleans_dropped_marks() {
    let mut target = cube();
    let top = face_at(&target, 2.);
    marked(&mut target, top, p(0.2, 1.8, 2.), p(1.2, 0.8, 2.));
    let input = target.key();
    let result = golf_ops::pieces(&target, &cube()).expect("coincident boxes split");
    assert_eq!(result.record.dropped_marks.len(), 1);
    assert_eq!(result.record.dropped_marks[0].count, 1);
    assert_eq!(result.record.dropped_marks[0].face.part, input);
}

#[test]
fn entity_sweeps_pass_on_inner_booleans_dropped_marks() {
    let target = marked_cube();
    let top = face_at(&target, 2.);
    let input = target.key();
    let result = golf_ops::sweep_entities(
        &target,
        &golf_ops::Entities {
            faces: vec![top],
            ..golf_ops::Entities::default()
        },
        golf_ops::Motion::Translate(-Vector3::Z),
    )
    .expect("the face sweeps into the box");
    assert_eq!(result.record.dropped_marks.len(), 1);
    assert_eq!(result.record.dropped_marks[0].count, 1);
    assert_eq!(result.record.dropped_marks[0].face.part, input);
}
