/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! Faces split along curves on them, as CONTRACT.md's "Splitting faces" section sets out.

use core::f64::consts::PI;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_ops::FaceCut;
use golf_ops::OpError;
use golf_ops::SplitRecord;
use golf_ops::face_cut;
use golf_ops::split_faces;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;

const TOLERANCE: f64 = 1e-6;

/// How near a face's integrated area comes to its closed form, as a share of the area: the
/// integration's error, which is not rounding.
const AREA_SHARE: f64 = 1e-9;

fn line(from: Point3, to: Point3) -> (SpaceCurve, (f64, f64)) {
    let (line, placement) = Line::between(&from, &to).expect("the ends differ");
    let span = line.length();
    let placement = Rigid::new(placement).expect("a finite placement");
    (SpaceCurve::free(Curve::Line(line), placement), (0., span))
}

/// The horizontal circle of `radius` about `centre`.
fn circle(centre: Point3, radius: f64) -> (SpaceCurve, (f64, f64)) {
    let placement = Rigid::new(Isometry3::from_translation(centre)).expect("finite");
    let circle = Circle::full(radius).expect("a positive radius");
    (
        SpaceCurve::free(Curve::Circle(circle), placement),
        (0., 2. * PI * radius),
    )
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

fn fork(part: &Part) -> Part {
    part.fork().expect("the part forks").0
}

fn side_of(part: &Part) -> FaceKey {
    part.faces()
        .find(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Cylinder(_)))
        .map(|(k, _)| k)
        .expect("the cylinder has a side")
}

fn split(part: &mut Part, face: FaceKey, curves: &[(SpaceCurve, (f64, f64))]) -> SplitRecord {
    let cuts = curves
        .iter()
        .map(|(curve, range)| face_cut(part, face, curve, *range, TOLERANCE))
        .collect::<Result<Vec<_>, _>>()
        .expect("the curves lie on the face");
    split_faces(part, &cuts, TOLERANCE).expect("the face splits")
}

fn try_split(
    part: &Part,
    face: FaceKey,
    curve: &(SpaceCurve, (f64, f64)),
) -> Result<SplitRecord, OpError> {
    let cut = face_cut(part, face, &curve.0, curve.1, TOLERANCE)?;
    split_faces(&mut fork(part), &[cut], TOLERANCE)
}

fn pieces(record: &SplitRecord) -> &[FaceKey] {
    match record.faces.as_slice() {
        [(_, pieces)] => pieces,
        other => panic!("one face was cut, not {}", other.len()),
    }
}

fn area(part: &Part, face: FaceKey) -> f64 {
    part.face(face)
        .expect("the piece exists")
        .area()
        .expect("a domain")
}

fn assert_area(found: f64, expected: f64) {
    assert!(
        (found - expected).abs() <= AREA_SHARE * expected,
        "area {found}, not {expected}"
    );
}

#[test]
fn a_box_top_split_along_its_diagonal_is_two_triangles_whose_areas_add_up() {
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let record = split(
        &mut part,
        top,
        &[line(Point3::new(0., 0., 2.), Point3::new(2., 2., 2.))],
    );
    assert_eq!(part.validate_solid(), vec![]);
    assert_eq!(part.bodies().count(), 1);
    assert_eq!(part.faces().count(), 7);
    let triangles = pieces(&record);
    assert_eq!(triangles.len(), 2);
    for &t in triangles {
        assert_eq!(part.face(t).expect("the piece exists").loops()[0].len(), 3);
        assert_area(area(&part, t), 2.);
    }
    assert_eq!(record.edges.len(), 1);
    let edge = part
        .edge(record.edges[0])
        .expect("the record names an edge of the part");
    let ends = edge
        .ends()
        .map(|v| part.vertex(v).expect("an end").point_local());
    assert_eq!(
        ends.map(|p| (p.x, p.y)),
        [(0., 0.), (2., 2.)],
        "the new edge runs along the diagonal"
    );
}

#[test]
fn two_diagonals_that_cross_split_a_box_top_into_four_triangles() {
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let record = split(
        &mut part,
        top,
        &[
            line(Point3::new(0., 0., 2.), Point3::new(2., 2., 2.)),
            line(Point3::new(2., 0., 2.), Point3::new(0., 2., 2.)),
        ],
    );
    assert_eq!(part.validate_solid(), vec![]);
    let triangles = pieces(&record);
    assert_eq!(triangles.len(), 4);
    for &t in triangles {
        assert_area(area(&part, t), 1.);
    }
    assert_eq!(record.edges.len(), 4, "each diagonal in two at the centre");
}

#[test]
fn a_line_across_a_box_top_splits_two_of_its_edges() {
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let record = split(
        &mut part,
        top,
        &[line(Point3::new(0.5, -1., 2.), Point3::new(0.5, 3., 2.))],
    );
    assert_eq!(part.validate_solid(), vec![]);
    assert_eq!(part.edges().count(), 12 + 2 + 1);
    let areas = pieces(&record)
        .iter()
        .map(|&f| area(&part, f))
        .collect::<Vec<_>>();
    assert_eq!(areas.len(), 2);
    let mut areas = areas;
    areas.sort_by(f64::total_cmp);
    assert_area(areas[0], 1.);
    assert_area(areas[1], 3.);
}

#[test]
fn a_circle_inside_a_face_gives_a_disc_and_a_face_with_a_hole() {
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let record = split(&mut part, top, &[circle(Point3::new(1., 1., 2.), 0.5)]);
    assert_eq!(part.validate_solid(), vec![]);
    let mut loops = pieces(&record)
        .iter()
        .map(|&f| part.face(f).expect("a piece").loops().len())
        .collect::<Vec<_>>();
    loops.sort();
    assert_eq!(loops, vec![1, 2], "a disc and a face with a hole");
    let disc = *pieces(&record)
        .iter()
        .find(|&&f| part.face(f).is_ok_and(|f| f.loops().len() == 1))
        .expect("a disc");
    assert_area(area(&part, disc), PI * 0.25);
    assert_eq!(record.edges.len(), 1);
}

#[test]
fn a_cylinder_side_splits_along_a_circle_across_its_seam() {
    let (mut part, _) = golf_ops::cylinder(1., 2.).expect("a cylinder");
    let side = side_of(&part);
    let record = split(&mut part, side, &[circle(Point3::new(0., 0., 1.), 1.)]);
    assert_eq!(part.validate_solid(), vec![]);
    assert_eq!(part.bodies().count(), 1);
    let bands = pieces(&record);
    assert_eq!(bands.len(), 2);
    for &band in bands {
        assert_area(area(&part, band), 2. * PI);
    }
    assert_eq!(record.edges.len(), 1);
}

#[test]
fn a_sheet_splits_into_two_faces_and_stays_one_sheet() {
    let square = [(0., 0.), (2., 0.), (2., 2.), (0., 2.)];
    let sides = square
        .iter()
        .zip(square.iter().cycle().skip(1))
        .map(|(&a, &b)| {
            let (line, placement) =
                Line::between(&Point2::new(a.0, a.1), &Point2::new(b.0, b.1)).expect("a side");
            Arc::new(Pcurve::new(
                Curve::Line(line),
                Rigid::new(placement).expect("finite"),
            ))
        })
        .collect::<Vec<_>>();
    let plane = Placed::new(
        Surface::Plane(Plane),
        Rigid::new(Isometry3::IDENTITY).expect("finite"),
    );
    let (mut part, _) =
        golf_ops::face_on_surface(plane, true, &[sides], TOLERANCE).expect("a square sheet");
    let face = part.faces().next().expect("the sheet's face").0;
    let record = split(
        &mut part,
        face,
        &[line(Point3::new(1., -1., 0.), Point3::new(1., 3., 0.))],
    );
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.sheets().count(), 1);
    assert_eq!(part.bodies().count(), 0);
    assert_eq!(part.faces().count(), 2);
    for &f in pieces(&record) {
        assert_area(area(&part, f), 2.);
    }
}

#[test]
fn a_curve_that_ends_inside_its_face_becomes_a_mark() {
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let strut = line(Point3::new(1., -1., 2.), Point3::new(1., 1., 2.));
    let record = split(&mut part, top, &[strut]);
    assert!(record.edges.is_empty());
    let marks = part.marks().map(|(_, marks)| marks.len()).sum::<usize>();
    assert_eq!(marks, 1);
    assert_eq!(part.validate_marks(), vec![]);
}

#[test]
fn a_curve_off_its_face_is_refused() {
    let (part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let above = line(Point3::new(1., -1., 2.5), Point3::new(1., 3., 2.5));
    assert_eq!(
        try_split(&part, top, &above).map(|_| ()),
        Err(OpError::Invalid(
            "a curve is further from its face than the tolerance"
        ))
    );
}

#[test]
fn a_curve_that_crosses_itself_is_refused() {
    let (part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let (curve, (from, to)) = circle(Point3::new(1., 1., 2.), 0.5);
    let once = face_cut(&part, top, &curve, (from, to), TOLERANCE).expect("on the face");
    // A turn and a half of a circle runs along itself.
    let pcurve = Pcurve::clone(&once.curve);
    let cut = FaceCut {
        face: top,
        curve: Arc::new(pcurve),
        range: (from, from + 1.5 * (to - from)),
    };
    assert_eq!(
        split_faces(&mut fork(&part), &[cut], TOLERANCE).map(|_| ()),
        Err(OpError::Invalid("a curve that cuts a face crosses itself"))
    );
}

#[test]
fn a_curve_that_misses_its_face_is_refused() {
    let (part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let outside = line(Point3::new(3., -1., 2.), Point3::new(3., 3., 2.));
    assert_eq!(
        try_split(&part, top, &outside).map(|_| ()),
        Err(OpError::Invalid("no curve has a part inside its face"))
    );
}

#[test]
fn a_mesh_face_is_refused() {
    let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
    let points = vec![p(0., 0., 0.), p(1., 0., 0.), p(0., 1., 0.), p(0., 0., 1.)];
    let tetrahedron =
        golf_facets::FacetBody::new(points, vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]])
            .expect("the triangles name their points");
    let mesh = golf_core::part::from_facets(&tetrahedron, 0.5).expect("the faces group");
    let face = mesh.faces().next().expect("a face").0;
    let cut = FaceCut {
        face,
        curve: Arc::new(Pcurve::new(
            Curve::Line(Line::between(&Point2::ZERO, &Point2::X).expect("a line").0),
            Rigid::new(Isometry2::IDENTITY).expect("finite"),
        )),
        range: (0., 1.),
    };
    assert_eq!(
        split_faces(&mut fork(&mesh), &[cut], TOLERANCE).map(|_| ()),
        Err(OpError::Unsupported("splitting mesh faces"))
    );
}

/// The face of `part` at height `z` whose vertices all have `x` at most `most`, to rounding.
fn top_piece_left_of(part: &Part, z: f64, most: f64) -> FaceKey {
    let bound = golf_spaces::rounding::of(z.abs().max(most.abs()));
    let points = |f: &golf_core::part::Face| {
        f.loops()
            .iter()
            .flatten()
            .flat_map(|c| part.edge(c.edge_key()).expect("an edge").ends())
            .map(|v| part.vertex(v).expect("a vertex").point_local())
            .collect::<Vec<_>>()
    };
    part.faces()
        .find(|(_, f)| {
            points(f)
                .iter()
                .all(|p| (p.z - z).abs() <= bound && p.x <= most + bound)
        })
        .map(|(k, _)| k)
        .expect("the part has the piece")
}

/// Whether an edge of `part` runs between the two points, to rounding.
fn has_edge(part: &Part, a: Point3, b: Point3) -> bool {
    let bound = golf_spaces::rounding::of(golf_spaces::rounding::size_of([a, b]));
    let near = |p: Point3, q: Point3| (p - q).length() <= bound;
    part.edges().any(|(_, e)| {
        let [p, q] = e
            .ends()
            .map(|v| part.vertex(v).expect("an end").point_local());
        (near(p, a) && near(q, b)) || (near(p, b) && near(q, a))
    })
}

#[test]
fn a_face_no_cut_reaches_is_named_with_itself() {
    // A box with a hollow from (0.5, 0.5, 0.5) to (1.5, 1.5, 1.5): one body of two shells.
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let (mut hollow, _) = golf_ops::cuboid(1., 1., 1.).expect("a box");
    hollow
        .edit(|op| op.move_by(&Isometry3::translation(0.5, 0.5, 0.5)))
        .expect("a translation");
    golf_ops::boolean(&mut part, &hollow, golf_ops::BooleanOp::Cut).expect("the hollow");
    assert_eq!(part.faces().count(), 12);
    let top = face_at(&part, 2.);
    let ceiling = face_at(&part, 1.5);
    let across = line(Point3::new(1., -1., 2.), Point3::new(1., 3., 2.));
    let outside = line(Point3::new(3., -1., 1.5), Point3::new(3., 3., 1.5));
    let cuts = [(top, across), (ceiling, outside)]
        .iter()
        .map(|(face, (curve, range))| face_cut(&part, *face, curve, *range, TOLERANCE))
        .collect::<Result<Vec<_>, _>>()
        .expect("the curves lie on the faces' surfaces");
    let record = split_faces(&mut part, &cuts, TOLERANCE).expect("the top splits");
    assert_eq!(part.validate_solid(), vec![]);
    assert_eq!(part.faces().count(), 13);
    let named = |face: FaceKey| {
        record
            .faces
            .iter()
            .find(|(f, _)| *f == face)
            .map(|(_, pieces)| pieces.clone())
            .expect("the record names the face")
    };
    let pieces = named(top);
    assert_eq!(pieces.len(), 2);
    // The face no cut reaches is one piece, the face it was, under its key now.
    let [same] = named(ceiling)[..] else {
        panic!("one piece of the ceiling");
    };
    assert!(!pieces.contains(&same));
    let face = part.face(same).expect("the piece is a face of the part");
    let (_, p) = face
        .point_inside()
        .expect("a domain")
        .expect("a point inside");
    assert!(
        (p.raw().z - 1.5).abs() <= golf_spaces::rounding::of(2.),
        "{p:?}"
    );
    assert_area(area(&part, same), 1.);
}

#[test]
fn a_piece_split_again_keeps_the_first_cut() {
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    split(
        &mut part,
        top,
        &[line(Point3::new(1., -1., 2.), Point3::new(1., 3., 2.))],
    );
    assert_eq!(part.faces().count(), 7);
    let left = top_piece_left_of(&part, 2., 1.);
    let record = split(
        &mut part,
        left,
        &[line(Point3::new(0.5, -1., 2.), Point3::new(0.5, 3., 2.))],
    );
    assert_eq!(part.validate_solid(), vec![]);
    assert_eq!(part.faces().count(), 8);
    assert!(has_edge(
        &part,
        Point3::new(1., 0., 2.),
        Point3::new(1., 2., 2.)
    ));
    let pieces = pieces(&record);
    assert_eq!(pieces.len(), 2);
    for &f in pieces {
        assert_area(area(&part, f), 1.);
    }
}

#[test]
fn a_cut_that_ends_on_an_earlier_cut_keeps_both() {
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    split(
        &mut part,
        top,
        &[line(Point3::new(1., -1., 2.), Point3::new(1., 3., 2.))],
    );
    let left = top_piece_left_of(&part, 2., 1.);
    let record = split(
        &mut part,
        left,
        &[line(Point3::new(-1., 1., 2.), Point3::new(1., 1., 2.))],
    );
    assert_eq!(part.validate_solid(), vec![]);
    assert_eq!(part.faces().count(), 8);
    // The first cut is split where the second ends on it.
    assert!(has_edge(
        &part,
        Point3::new(1., 0., 2.),
        Point3::new(1., 1., 2.)
    ));
    assert!(has_edge(
        &part,
        Point3::new(1., 1., 2.),
        Point3::new(1., 2., 2.)
    ));
    let pieces = pieces(&record);
    assert_eq!(pieces.len(), 2);
    for &f in pieces {
        assert_area(area(&part, f), 1.);
    }
}

/// A point inside `face` of `part`, in the part's coordinates.
fn inside(part: &Part, face: FaceKey) -> Point3 {
    let (_, p) = part
        .face(face)
        .expect("a face of the part")
        .point_inside()
        .expect("a domain")
        .expect("a point inside");
    p.raw()
}

#[test]
fn a_face_of_either_of_two_placed_bodies_splits_in_the_part_coordinates() {
    // Two disjoint boxes, the second placed at (5, 0, 0): one part of two bodies.
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let (mut beside, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    beside
        .edit(|op| op.move_by(&Isometry3::translation(5., 0., 0.)))
        .expect("a translation");
    golf_ops::boolean(&mut part, &beside, golf_ops::BooleanOp::Fuse).expect("the fuse");
    assert_eq!(part.bodies().count(), 2);
    let bound = golf_spaces::rounding::of(7.);
    // Each box's top, split across its middle at x = 1 and then x = 6.
    for (faces, x) in [(13, 1.), (14, 6.)] {
        let on_top = |p: Point3| (p.z - 2.).abs() <= bound && (p.x - x).abs() < 1. + bound;
        let top = part
            .faces()
            .map(|(k, _)| k)
            .find(|&k| on_top(inside(&part, k)))
            .expect("the box has a top");
        let record = split(
            &mut part,
            top,
            &[line(Point3::new(x, -1., 2.), Point3::new(x, 3., 2.))],
        );
        assert_eq!(part.validate_solid(), vec![]);
        assert_eq!(part.bodies().count(), 2);
        assert_eq!(part.faces().count(), faces);
        let pieces = pieces(&record);
        assert_eq!(pieces.len(), 2);
        for &f in pieces {
            assert_area(area(&part, f), 2.);
            let p = inside(&part, f);
            assert!(on_top(p), "{p:?}");
        }
    }
}

#[test]
fn splitting_a_placed_second_owner_keeps_its_face_selection() {
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("box");
    let (mut beside, _) = golf_ops::cuboid(2., 2., 2.).expect("box");
    beside
        .edit(|op| op.move_by(&Isometry3::translation(5., 0., 0.)))
        .expect("placement");
    golf_ops::boolean(&mut part, &beside, golf_ops::BooleanOp::Fuse).expect("two boxes");
    let owner = part.owners().last().expect("owner");
    part.edit(|op| op.move_owner_by(owner, &Isometry3::translation(0., 10., 0.)))
        .expect("distinct frame");
    let sibling = part.owners().find(|k| *k != owner).expect("sibling");
    let placement = part.owner_placement(sibling).expect("sibling placement");
    let sibling_faces: Vec<_> = part
        .faces()
        .filter_map(|(f, _)| (inside(&part, f).y < 5.).then_some(f))
        .collect();
    let top = part
        .faces()
        .map(|(f, _)| f)
        .find(|&f| {
            let p = inside(&part, f);
            (p.z - 2.).abs() < 1e-8 && p.y > 9.
        })
        .expect("moved top");
    let x = inside(&part, top).x;
    let result = split(
        &mut part,
        top,
        &[line(Point3::new(x, 9., 2.), Point3::new(x, 13., 2.))],
    );
    assert_eq!(
        part.owner_placement(sibling).expect("sibling survives"),
        placement
    );
    assert!(sibling_faces.iter().all(|f| part.face(*f).is_ok()));
    assert_eq!(pieces(&result).len(), 2);
}

/// Tolerances that are not finite and above zero.
const BAD_TOLERANCES: [f64; 4] = [0., -TOLERANCE, f64::NAN, f64::INFINITY];

fn refused_tolerance<T: std::fmt::Debug>(result: &Result<T, OpError>, tolerance: f64) -> bool {
    matches!(result, Err(OpError::Tolerance(golf_spaces::ToleranceError(t))) if t.to_bits() == tolerance.to_bits())
}

#[test]
fn a_tolerance_that_is_not_positive_and_finite_is_refused() {
    let (part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let (curve, range) = line(Point3::new(0., 0., 2.), Point3::new(2., 2., 2.));
    let cut = face_cut(&part, top, &curve, range, TOLERANCE).expect("on the face");
    for tolerance in BAD_TOLERANCES {
        let result = face_cut(&part, top, &curve, range, tolerance);
        assert!(refused_tolerance(&result, tolerance), "{result:?}");
        let result = split_faces(&mut fork(&part), std::slice::from_ref(&cut), tolerance);
        assert!(refused_tolerance(&result, tolerance), "{result:?}");
    }
}

#[test]
fn the_default_tolerance_splits_as_the_base_tolerance_does_on_a_small_part() {
    let (part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let top = face_at(&part, 2.);
    let (curve, range) = line(Point3::new(0., 0., 2.), Point3::new(2., 2., 2.));
    let cut =
        face_cut(&part, top, &curve, range, golf_spaces::Tolerance::Default).expect("on the face");
    let mut split = fork(&part);
    let record =
        split_faces(&mut split, &[cut], golf_spaces::Tolerance::Default).expect("the face splits");
    assert_eq!(split.validate_solid(), vec![]);
    let pieces = pieces(&record);
    assert_eq!(pieces.len(), 2);
    for &piece in pieces {
        assert_area(area(&split, piece), 2.);
    }
    // The default on a part this small is the base tolerance: a curve the base tolerance refuses
    // is refused.
    let off = golf_core::part::BASE_TOLERANCE * 10.;
    let (above, range) = line(Point3::new(0., 0., 2. + off), Point3::new(2., 2., 2. + off));
    let result = face_cut(&part, top, &above, range, golf_spaces::Tolerance::Default);
    assert_eq!(
        result.map(|_| ()),
        face_cut(&part, top, &above, range, golf_core::part::BASE_TOLERANCE).map(|_| ())
    );
}
