/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! One part imprinted on another, as CONTRACT.md's "Imprinting" section sets out.

mod common;

use core::f64::consts::PI;

use golf_core::geometry::Surface;
use golf_core::part::Part;
use golf_ops::OpError;
use golf_ops::SplitRecord;
use golf_ops::imprint;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;

/// How near a measured volume or area comes to its closed form, as a share of it: the
/// integration's error, which is not rounding.
const MEASURE_SHARE: f64 = 1e-9;

/// The side of the box most tests imprint on, which sizes the rounding of points on it.
const SIDE: f64 = 2.;

/// How far apart a sketch's curve ends may be and still join.
const JOIN: f64 = 1e-9;

/// A box of the given size with its lowest corner at `at`.
fn placed_box(x: f64, y: f64, z: f64, at: [f64; 3]) -> Part {
    let (part, _) = golf_ops::cuboid(x, y, z).expect("a box");
    common::placed(&part, &Isometry3::translation(at[0], at[1], at[2]))
}

/// The upright cylinder of `radius` from `base` up by `height`.
fn cylinder(radius: f64, height: f64, base: [f64; 3]) -> Part {
    let (part, _) = golf_ops::cylinder(radius, height).expect("a cylinder");
    common::placed(&part, &Isometry3::translation(base[0], base[1], base[2]))
}

fn fork(part: &Part) -> Part {
    part.fork().expect("the part forks").0
}

fn volume(part: &Part) -> f64 {
    part.mass_properties()
        .expect("every face has a domain")
        .volume
}

fn assert_near(found: f64, expected: f64) {
    assert!(
        (found - expected).abs() <= MEASURE_SHARE * expected,
        "{found}, not {expected}"
    );
}

/// Faces, edges and vertices.
fn counts(part: &Part) -> [usize; 3] {
    [
        part.faces().count(),
        part.edges().count(),
        part.vertices().count(),
    ]
}

/// The ends of each edge the record names, as points.
fn new_edge_ends(part: &Part, record: &SplitRecord) -> Vec<[Point3; 2]> {
    record
        .edges
        .iter()
        .map(|&e| {
            part.edge(e)
                .expect("the record names an edge of the part")
                .ends()
                .map(|v| part.vertex(v).expect("an end").point_local())
        })
        .collect()
}

#[test]
fn a_box_imprinted_by_an_overlapping_box_has_each_crossed_face_cut_in_two() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = placed_box(2., 2., 2., [1., 1., 1.]);
    let record = imprint(&mut target, &tool).expect("the boxes imprint");
    assert_eq!(target.validate(), vec![]);
    assert_eq!(target.bodies().count(), 1);
    // Three faces each cut in two by two lines, three edges split where they end, and three
    // corners where the lines on each face meet.
    assert_eq!(counts(&target), [9, 21, 14]);
    assert_near(volume(&target), 8.);
    assert_eq!(record.edges.len(), 6);
    for [a, b] in new_edge_ends(&target, &record) {
        // Each new edge runs from the middle of a face's edge to that face's corner of the tool.
        let length = (a - b).length();
        assert!((length - 1.).abs() <= MEASURE_SHARE, "length {length}");
        assert!(
            [a, b].iter().any(|p| [p.x, p.y, p.z].contains(&1.)),
            "{a:?} to {b:?} lies on a face of the tool"
        );
    }
    assert_eq!(record.faces.len(), 3);
    for (_, pieces) in &record.faces {
        let mut areas = pieces
            .iter()
            .map(|&f| target.face(f).expect("a piece").area().expect("a domain"))
            .collect::<Vec<_>>();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 2);
        assert_near(areas[0], 1.);
        assert_near(areas[1], 3.);
    }
}

#[test]
fn a_box_imprinted_by_a_cylinder_through_it_has_a_circle_on_its_top_and_bottom() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = cylinder(0.5, 4., [1., 1., -1.]);
    let record = imprint(&mut target, &tool).expect("the cylinder imprints");
    assert_eq!(target.validate(), vec![]);
    // A disc and a face with a hole at each end, each circle one edge with one vertex.
    assert_eq!(counts(&target), [8, 14, 10]);
    assert_near(volume(&target), 8.);
    assert_eq!(record.edges.len(), 2);
    assert_eq!(record.faces.len(), 2);
    for (_, pieces) in &record.faces {
        let mut loops = pieces
            .iter()
            .map(|&f| target.face(f).expect("a piece").loops().len())
            .collect::<Vec<_>>();
        loops.sort();
        assert_eq!(loops, vec![1, 2], "a disc and a face with a hole");
        let disc = pieces
            .iter()
            .find(|&&f| target.face(f).is_ok_and(|r| r.loops().len() == 1))
            .expect("a disc");
        assert_near(
            target
                .face(*disc)
                .expect("a disc")
                .area()
                .expect("a domain"),
            PI * 0.25,
        );
    }
}

#[test]
fn the_tool_does_not_change() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = placed_box(2., 2., 2., [1., 1., 1.]);
    let before = fork(&tool);
    imprint(&mut target, &tool).expect("the boxes imprint");
    assert_eq!(counts(&tool), counts(&before));
    assert_eq!(
        tool.faces().map(|(k, _)| k).collect::<Vec<_>>(),
        before.faces().map(|(k, _)| k).collect::<Vec<_>>()
    );
    assert_eq!(tool.validate(), vec![]);
    assert_near(volume(&tool), 8.);
}

#[test]
fn a_box_resting_on_a_face_imprints_its_outline() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = placed_box(1., 1., 1., [0.5, 0.5, 2.]);
    let record = imprint(&mut target, &tool).expect("the touching box imprints");
    assert_eq!(target.validate(), vec![]);
    // The top gets a square hole and a square face in it.
    assert_eq!(counts(&target), [7, 16, 12]);
    assert_near(volume(&target), 8.);
    assert_eq!(record.edges.len(), 4);
    assert_eq!(record.faces.len(), 1);
}

#[test]
fn a_tool_that_touches_only_at_a_corner_changes_nothing() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = placed_box(1., 1., 1., [2., 2., 2.]);
    let record = imprint(&mut target, &tool).expect("a touch imprints nothing");
    assert_eq!(counts(&target), [6, 12, 8]);
    assert!(record.edges.is_empty());
    assert!(record.faces.is_empty());
}

#[test]
fn a_tool_apart_changes_nothing() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = placed_box(1., 1., 1., [5., 0., 0.]);
    let record = imprint(&mut target, &tool).expect("a tool apart imprints nothing");
    assert_eq!(counts(&target), [6, 12, 8]);
    assert!(record.edges.is_empty());
}

#[test]
fn an_edge_lying_inside_a_face_becomes_a_mark() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    // A box on its edge, turned an eighth of a turn about x: its lowest edge lies on the target's
    // top from x = 0.5 to 1.5, ending inside the face.
    let (cube, _) = golf_ops::cuboid(1., 1., 1.).expect("a box");
    let turn = Isometry3::translation(0.5, 1., 2.)
        * Isometry3::rotation(golf_spaces::Vector3::X * (PI / 4.));
    let tool = common::placed(&cube, &turn);
    imprint(&mut target, &tool).expect("the edge marks the top");
    assert_eq!(counts(&target), [6, 12, 8]);
    assert!(common::same_ends(
        &common::mark_ends(&target),
        &[[Point3::new(0.5, 1., 2.), Point3::new(1.5, 1., 2.)]],
        SIDE,
    ));
    assert_eq!(target.validate_marks(), vec![]);
}

/// The rectangle sheet from `lo` to `hi` in the plane z = 0, moved by `at`.
fn rectangle_sheet(lo: [f64; 2], hi: [f64; 2], at: &Isometry3) -> Part {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(lo[0], lo[1]),
        Point2::new(hi[0], lo[1]),
        Point2::new(hi[0], hi[1]),
        Point2::new(lo[0], hi[1]),
    ]);
    let wires = golf_sketch::wires(&sketch, JOIN).expect("the curves join");
    let region = golf_sketch::regions(&wires).remove(0);
    golf_ops::face_from_region(&region, at).expect("a sheet").0
}

/// The square sheet from `(lo, lo)` to `(hi, hi)` in the plane z = `z`.
fn square_sheet(lo: f64, hi: f64, z: f64) -> Part {
    rectangle_sheet([lo, lo], [hi, hi], &Isometry3::translation(0., 0., z))
}

/// The side of the upright cylinder of `radius` from `base` up by `height`, as a sheet.
fn cylinder_sheet(radius: f64, height: f64, base: [f64; 3]) -> Part {
    let solid = cylinder(radius, height, base);
    let side = solid
        .faces()
        .filter_map(|(k, f)| {
            matches!(*f.surface_local().as_geometry(), Surface::Cylinder(_)).then_some(k)
        })
        .collect::<Vec<_>>();
    common::edit_fork(&solid, |part| {
        part.edit(|op| golf_ops::apply_sheets_from_faces(op, &side))
    })
    .expect("the side is a sheet")
    .0
}

fn area(part: &Part) -> f64 {
    part.faces()
        .map(|(k, _)| part.face(k).expect("a face").area().expect("a domain"))
        .sum()
}

#[test]
fn a_box_imprinted_by_a_plane_sheet_through_its_middle_has_its_sides_cut_in_two() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let sheet = square_sheet(-1., 3., 1.);
    let record = imprint(&mut target, &sheet).expect("the sheet imprints");
    assert_eq!(target.validate(), vec![]);
    assert_eq!(target.bodies().count(), 1);
    assert_eq!(target.sheets().count(), 0);
    // Each side cut in two, and each upright edge split at its middle.
    assert_eq!(counts(&target), [10, 20, 12]);
    assert_near(volume(&target), 8.);
    assert_eq!(record.edges.len(), 4);
    assert_eq!(record.faces.len(), 4);
    for [a, b] in new_edge_ends(&target, &record) {
        assert_eq!([a.z, b.z], [1., 1.], "{a:?} to {b:?} lies on the sheet");
    }
    assert_eq!(counts(&sheet), [1, 4, 4], "the sheet does not change");
}

#[test]
fn a_box_imprinted_by_a_cylinder_sheet_has_a_circle_on_its_top_and_bottom() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let sheet = cylinder_sheet(0.5, 4., [1., 1., -1.]);
    assert_eq!(sheet.sheets().count(), 1);
    let record = imprint(&mut target, &sheet).expect("the cylinder sheet imprints");
    assert_eq!(target.validate(), vec![]);
    // As the solid cylinder imprints: a disc and a face with a hole at each end.
    assert_eq!(counts(&target), [8, 14, 10]);
    assert_near(volume(&target), 8.);
    assert_eq!(record.edges.len(), 2);
    assert_eq!(record.faces.len(), 2);
}

#[test]
fn a_cylinder_sheet_whose_rim_lies_on_the_bottom_imprints_it_and_its_crossing_of_the_top() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let sheet = cylinder_sheet(0.5, 3., [1., 1., 0.]);
    let record = imprint(&mut target, &sheet).expect("the cylinder sheet imprints");
    assert_eq!(target.validate(), vec![]);
    assert_eq!(counts(&target), [8, 14, 10]);
    assert_near(volume(&target), 8.);
    assert_eq!(record.edges.len(), 2);
}

#[test]
fn a_sheet_imprinted_by_a_box_through_it_has_the_box_s_outline() {
    let mut target = square_sheet(-1., 3., 1.);
    let tool = placed_box(2., 2., 2., [0., 0., 0.]);
    let record = imprint(&mut target, &tool).expect("the box imprints on the sheet");
    assert_eq!(target.validate(), vec![]);
    assert_eq!(target.sheets().count(), 1);
    assert_eq!(target.bodies().count(), 0);
    // A square face inside a face with a square hole.
    assert_eq!(counts(&target), [2, 8, 8]);
    assert_near(area(&target), 16.);
    assert_eq!(record.edges.len(), 4);
    assert_eq!(record.faces.len(), 1);
    let (_, pieces) = &record.faces[0];
    let mut areas = pieces
        .iter()
        .map(|&f| target.face(f).expect("a piece").area().expect("a domain"))
        .collect::<Vec<_>>();
    areas.sort_by(f64::total_cmp);
    assert_near(areas[0], 4.);
    assert_near(areas[1], 12.);
}

#[test]
fn a_sheet_imprinted_by_a_box_over_its_corner_is_cut_from_edge_to_edge() {
    let mut target = square_sheet(0., 2., 1.);
    let tool = placed_box(2., 2., 2., [1., 1., 0.]);
    let record = imprint(&mut target, &tool).expect("the box imprints on the sheet");
    assert_eq!(target.validate(), vec![]);
    // Two pieces: two of the sheet's edges each split once, and a corner where the cuts meet.
    assert_eq!(counts(&target), [2, 8, 7]);
    assert_near(area(&target), 4.);
    assert_eq!(record.edges.len(), 2);
}

#[test]
fn a_sheet_resting_on_a_face_imprints_its_outline() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let sheet = square_sheet(0.5, 1.5, 2.);
    let record = imprint(&mut target, &sheet).expect("the touching sheet imprints");
    assert_eq!(target.validate(), vec![]);
    // As a box resting there: the top gets a square hole and a square face in it.
    assert_eq!(counts(&target), [7, 16, 12]);
    assert_near(volume(&target), 8.);
    assert_eq!(record.edges.len(), 4);
}

#[test]
fn a_box_resting_on_and_covering_a_face_changes_nothing() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = placed_box(4., 4., 1., [-1., -1., 2.]);
    let record = imprint(&mut target, &tool).expect("a touch imprints nothing");
    assert_eq!(counts(&target), [6, 12, 8]);
    assert!(record.edges.is_empty());
}

#[test]
fn a_sheet_that_covers_a_face_or_touches_a_corner_changes_nothing() {
    for sheet in [square_sheet(-1., 3., 2.), square_sheet(2., 3., 2.)] {
        let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
        let record = imprint(&mut target, &sheet).expect("a touch imprints nothing");
        assert_eq!(counts(&target), [6, 12, 8]);
        assert!(record.edges.is_empty());
    }
}

#[test]
fn a_sheet_whose_edge_crosses_a_face_marks_it() {
    // The sheet's edge at x = 1 ends its cuts inside the box's front and back faces, which keep
    // them as marks; the left face is cut through.
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let sheet = rectangle_sheet([-1., -1.], [1., 3.], &Isometry3::translation(0., 0., 1.));
    imprint(&mut target, &sheet).expect("the sheet imprints");
    assert_eq!(counts(&target), [7, 15, 10]);
    assert!(common::same_ends(
        &common::mark_ends(&target),
        &[
            [Point3::new(0., 0., 1.), Point3::new(1., 0., 1.)],
            [Point3::new(0., 2., 1.), Point3::new(1., 2., 1.)],
        ],
        SIDE,
    ));
    assert_eq!(target.validate(), vec![]);
    assert_eq!(target.validate_marks(), vec![]);
}

#[test]
fn a_sheet_standing_on_a_face_with_its_edge_ending_inside_it_marks_it() {
    // Upright in the plane x = 1, from y = 0.5 to 1.5 and z = 2 to 3: its bottom edge lies on the
    // box's top and ends inside it at both ends.
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let upright = golf_core::geometry::isometry_from_axes(
        Point3::new(1., 0.5, 2.),
        golf_spaces::Vector3::X,
        golf_spaces::Vector3::Y,
    )
    .expect("the axes are apart");
    let sheet = rectangle_sheet([0., 0.], [1., 1.], &upright);
    imprint(&mut target, &sheet).expect("the sheet marks the top");
    assert_eq!(counts(&target), [6, 12, 8]);
    assert!(common::same_ends(
        &common::mark_ends(&target),
        &[[Point3::new(1., 0.5, 2.), Point3::new(1., 1.5, 2.)]],
        SIDE,
    ));
    assert_eq!(target.validate_marks(), vec![]);
}

/// A part whose only owner is a wire along a line through the box's middle.
fn wire() -> Part {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Umm;
    let mut operation = golf_core::part::Operation::construction().expect("an operation");
    let mut batch = operation.batch().expect("a batch");
    let ends = [Point3::new(-1., 1., 1.), Point3::new(3., 1., 1.)].map(|p| {
        batch
            .add_vertex(p, golf_core::part::BASE_TOLERANCE)
            .expect("a vertex")
    });
    let curve = batch
        .add_free_curve(std::sync::Arc::new(Curve::Line(
            Line::new(4.).expect("a line"),
        )))
        .expect("a curve");
    let edge = batch
        .add_edge(
            curve,
            Isometry3::translation(-1., 1., 1.),
            (Umm(0.), Umm(4.)),
            ends,
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("an edge");
    let wire = batch
        .add_shell_contents(golf_core::part::ShellInput::Wire(vec![edge]))
        .expect("a wire");
    batch.add_wireframe(wire, None).expect("a wireframe");
    batch.materialize().expect("the wire");
    operation.commit().expect("the wire part").0
}

#[test]
fn a_wire_is_refused() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    let wire = wire();
    assert_eq!(
        imprint(&mut fork(&target), &wire).map(|_| ()),
        Err(OpError::Unsupported("imprinting with a wire"))
    );
    assert_eq!(
        imprint(&mut fork(&wire), &target).map(|_| ()),
        Err(OpError::Unsupported("imprinting onto a wire"))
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
    assert!(
        mesh.faces()
            .all(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Mesh(_)))
    );
    let tool = placed_box(1., 1., 1., [0.25, 0.25, 0.25]);
    assert_eq!(
        imprint(&mut fork(&mesh), &tool).map(|_| ()),
        Err(OpError::Unsupported("imprinting with mesh faces"))
    );
}

#[test]
fn a_second_imprint_keeps_the_first_imprint_s_edges() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let first = imprint(&mut target, &placed_box(2., 2., 2., [1., 1., 1.])).expect("imprints");
    let lines = new_edge_ends(&target, &first);
    let second =
        imprint(&mut target, &placed_box(2., 2., 2., [0.5, 0.5, 1.5])).expect("imprints again");
    assert_eq!(target.validate(), vec![]);
    assert_near(volume(&target), 8.);
    // Each of the first imprint's lines, which run along an axis, still has an edge along it over
    // the point a third of the way along, where the second imprint's lines do not cross it.
    let bound = golf_spaces::rounding::of(2.);
    let near = |x: f64, y: f64| (x - y).abs() <= bound;
    let coordinates = |p: Point3| [p.x, p.y, p.z];
    for [a, b] in lines {
        let (a, b) = (coordinates(a), coordinates(b));
        let axis = (0..3)
            .find(|&i| !near(a[i], b[i]))
            .expect("the line has length");
        let middle = a[axis] + (b[axis] - a[axis]) / 3.;
        let kept = target.edges().any(|(_, e)| {
            let [p, q] = e
                .ends()
                .map(|v| coordinates(target.vertex(v).expect("an end").point_local()));
            (0..3).all(|i| i == axis || (near(p[i], a[i]) && near(q[i], a[i])))
                && p[axis].min(q[axis]) < middle
                && middle < p[axis].max(q[axis])
        });
        assert!(kept, "the line from {a:?} to {b:?} is gone");
    }
    // The top's larger piece is cut in two; on the sides at x = 2 and y = 2 both pieces are: the
    // first square across, and the rest where the second tool's corner is.
    assert_eq!(counts(&target)[0], 14);
    assert_eq!(second.faces.len(), 5);
    assert!(second.faces.iter().all(|(_, pieces)| pieces.len() == 2));
}

#[test]
fn a_part_of_two_placed_bodies_stays_in_place_and_records_the_faces_the_imprint_cuts() {
    // Two disjoint boxes, each placed where it is: one part of two bodies.
    let mut target = placed_box(2., 2., 2., [10., 0., 0.]);
    golf_ops::boolean(
        &mut target,
        &placed_box(2., 2., 2., [5., 0., 0.]),
        golf_ops::BooleanOp::Fuse,
    )
    .expect("the fuse");
    assert_eq!(target.bodies().count(), 2);
    let bounds = |part: &Part| {
        let found = part.bounds().expect("bounds").expect("the part has faces");
        [found.min, found.max]
    };
    let before = bounds(&target);
    let apart = imprint(&mut target, &placed_box(1., 1., 1., [20., 20., 20.])).expect("imprints");
    assert!(apart.edges.is_empty());
    let bound = golf_spaces::rounding::of(12.);
    for (found, expected) in bounds(&target).into_iter().zip(before) {
        assert!(
            (found - expected).length() <= bound,
            "{found:?}, not {expected:?}"
        );
    }
    let sibling = target
        .bodies()
        .find(|(_, b)| {
            b.shells().any(|shell| {
                target
                    .shell_record(shell)
                    .expect("shell")
                    .face_keys()
                    .any(|f| {
                        target
                            .face(f)
                            .expect("face")
                            .point_inside()
                            .expect("domain")
                            .is_some_and(|(_, p)| p.raw().x >= 10.)
                    })
            })
        })
        .map(|(b, _)| b)
        .expect("untouched box");
    let owner = golf_core::part::Owner::Body(sibling);
    let frame = target.owner_placement(owner).expect("sibling frame");
    let sibling_faces = target
        .body(sibling)
        .expect("body")
        .shells()
        .flat_map(|s| target.shell_record(s).expect("shell").face_keys())
        .collect::<Vec<_>>();
    let record = imprint(&mut target, &placed_box(2., 2., 2., [6., 1., 1.])).expect("imprints");
    assert_eq!(target.owner_placement(owner).expect("same owner"), frame);
    assert!(sibling_faces.iter().all(|f| target.face(*f).is_ok()));
    assert_eq!(target.validate(), vec![]);
    assert_eq!(target.bodies().count(), 2);
    assert_eq!(counts(&target)[0], 15);
    assert_eq!(record.faces.len(), 3);
    for (_, pieces) in &record.faces {
        let mut areas = pieces
            .iter()
            .map(|&f| target.face(f).expect("a piece").area().expect("a domain"))
            .collect::<Vec<_>>();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 2);
        assert_near(areas[0], 1.);
        assert_near(areas[1], 3.);
    }
}

/// A sphere whose pole is on a face of the tool is turned before it is cut; the record still names
/// the faces of the part the caller held as the sources of the pieces.
#[test]
fn an_imprint_that_turns_a_sphere_records_the_input_part_s_faces_as_sources() {
    let mut target = golf_ops::sphere(2.).expect("the sphere is valid").0;
    let faces = target.faces().map(|(f, _)| f).collect::<Vec<_>>();
    // The face x = 0 of the box passes through the pole (0, 0, 2).
    let record = imprint(&mut target, &placed_box(2., 2., 2., [0., -1., 1.])).expect("imprints");
    assert_eq!(target.validate(), vec![]);
    assert!(!record.edges.is_empty());
    assert!(!record.faces.is_empty(), "no faces recorded as cut");
    for (from, pieces) in &record.faces {
        assert!(faces.contains(from), "{from:?} is not a face of the input");
        assert!(pieces.len() > 1);
    }
}

#[test]
fn an_imprint_miss_preserves_distinct_frames() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    golf_ops::boolean(
        &mut target,
        &placed_box(2., 2., 2., [5., 0., 0.]),
        golf_ops::BooleanOp::Fuse,
    )
    .expect("two boxes");
    let owner = target.owners().last().expect("second owner");
    target
        .edit(|op| op.move_owner_by(owner, &Isometry3::translation(1., 0., 0.)))
        .expect("move");
    let frames = |p: &Part| {
        p.owners()
            .map(|o| p.owner_placement(o).expect("placement"))
            .collect::<Vec<_>>()
    };
    let before = frames(&target);
    assert_ne!(before[0], before[1]);
    let result = imprint(&mut target, &placed_box(1., 1., 1., [20., 20., 20.])).expect("miss");
    assert!(result.edges.is_empty());
    assert_eq!(frames(&target), before);
}
#[test]
fn imprint_edges_name_the_original_tool_faces() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = placed_box(2., 2., 2., [1., 1., 1.]);
    check_edge_sources(&mut target, &tool);
}

fn check_edge_sources(target: &mut Part, tool: &Part) {
    let input = target.key();
    let faces: Vec<_> = target.faces().map(|(f, _)| f).collect();
    let result = imprint(target, tool).expect("two intersecting parts");
    assert!(!result.edges.is_empty());
    for edge in result.edges {
        let mut sources = result
            .record
            .sources
            .iter()
            .filter_map(|(made, s)| match s.key {
                golf_core::part::Entity::Face(f)
                    if *made == golf_core::part::Entity::Edge(edge) =>
                {
                    Some((s.part, f))
                }
                _ => None,
            });
        assert!(
            sources
                .clone()
                .any(|(p, f)| p == input && faces.contains(&f))
        );
        assert!(sources.any(|(p, f)| p == tool.key() && tool.face(f).is_ok()));
    }
}

#[test]
fn an_imprinted_edge_names_the_original_face_of_a_turned_sphere_tool() {
    let mut target = placed_box(2., 2., 2., [0., -1., 1.]);
    let tool = golf_ops::sphere(2.).expect("a sphere").0;
    check_edge_sources(&mut target, &tool);
}

#[test]
fn a_distant_box_preserves_the_sphere_face() {
    let mut ball = golf_ops::sphere(1.).expect("unit sphere").0;
    ball.edit(|op| op.move_by(&Isometry3::translation(0., 0., 1.)))
        .expect("sphere placed on the ground plane");
    let before: Vec<_> = ball.faces().map(|(f, _)| f).collect();
    let result = imprint(&mut ball, &placed_box(1., 1., 1., [20., 20., 0.]))
        .expect("distant imprint succeeds");
    assert!(result.edges.is_empty());
    assert_eq!(ball.faces().map(|(f, _)| f).collect::<Vec<_>>(), before);
}

#[test]
fn a_point_on_the_interior_of_a_target_edge_leaves_no_split() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    // A ball touching (1,2,2), off the vertices on either side.
    let ball = golf_ops::sphere(5.).expect("positive radius").0;
    let tool = common::placed(&ball, &Isometry3::translation(1., 5., 6.));
    let record = imprint(&mut target, &tool).expect("an isolated contact");
    assert_eq!(counts(&target), [6, 12, 8]);
    assert!(record.edges.is_empty());
    assert!(record.faces.is_empty());
}
