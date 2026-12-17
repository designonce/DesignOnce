/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Faces, edges and selectors.

use core::f64::consts::PI;
use std::collections::BTreeSet;

use golf_modelling_api::Axis;
use golf_modelling_api::Curvature;
use golf_modelling_api::CurveKind;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Filter;
use golf_modelling_api::Location;
use golf_modelling_api::MeshIssue;
use golf_modelling_api::MeshIssueKind;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::SortBy;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::Vector3;

/// How far a computed point or direction may be from its closed form by rounding.
const ROUNDING: f64 = 1e-9;
/// How near, relative to it, an integrated volume must be to another.
const INTEGRATED: f64 = 1e-9;

fn plate_with_hole() -> Part {
    let mut plate = Part::cuboid(10., 20., 4., None).expect("a plate");
    plate
        .cut(&Part::cylinder(3., 4., None).expect("a pin"))
        .expect("a hole through the plate");
    plate
}

fn near(a: Point3, b: Point3) -> bool {
    (a - b).length() <= ROUNDING
}

#[test]
fn filters_choose_faces_and_edges_by_direction_and_kind() {
    let part = plate_with_hole();
    let faces = part.faces();
    let edges = part.edges();
    let count = |list: Result<usize, _>| list.expect("shapes to filter");
    assert_eq!(
        count(
            faces
                .filter_by(&part, &Filter::Parallel(Axis::Z))
                .map(|l| l.len())
        ),
        2
    );
    assert_eq!(
        count(
            faces
                .filter_out(&part, &Filter::Parallel(Axis::Z))
                .map(|l| l.len())
        ),
        5
    );
    assert_eq!(
        count(
            faces
                .filter_by(&part, &Filter::Surface(SurfaceKind::Cylinder))
                .map(|l| l.len())
        ),
        1
    );
    assert_eq!(
        count(
            edges
                .filter_by(&part, &Filter::Parallel(Axis::Z))
                .map(|l| l.len())
        ),
        4
    );
    // The plate's eight edges across z and the hole's two rims.
    assert_eq!(
        count(
            edges
                .filter_by(&part, &Filter::ParallelToPlane(Plane::XY))
                .map(|l| l.len())
        ),
        10
    );
    assert_eq!(
        count(
            edges
                .filter_by(&part, &Filter::Curve(CurveKind::Circle))
                .map(|l| l.len())
        ),
        2
    );
}

#[test]
fn between_keeps_only_shared_edges_in_selection_order() -> golf_modelling_api::Result<()> {
    let part = plate_with_hole();
    let caps = part.faces().filter_by(&part, &Filter::Parallel(Axis::Z))?;
    let walls = part
        .faces()
        .filter_by(&part, &Filter::Surface(SurfaceKind::Cylinder))?;
    let edges = part.edges().reversed();
    let rims = edges.filter_by(&part, &Filter::Curve(CurveKind::Circle))?;
    assert_eq!(edges.between(&part, &caps, &walls)?, rims);
    assert_eq!(edges.between(&part, &walls, &caps)?, rims);
    assert!(edges.between(&part, &walls, &walls)?.is_empty());
    assert!(edges.between(&part, &[], &caps)?.is_empty());
    let top = rims.highest(&part, &Axis::Z)?;
    assert_eq!(top.between(&part, &caps, &walls)?, top);
    let foreign = part.fork()?.faces()[0];
    let error = edges
        .between(&part, &caps, &[foreign])
        .expect_err("foreign face");
    assert_eq!(error.kind, ErrorKind::WrongPart);
    assert_eq!(error.entities, [Some(foreign.into())]);
    let mut part = part;
    part.cut(&Part::cylinder(4., 8., None)?)?;
    let error = part
        .edges()
        .between(&part, &caps, &walls)
        .expect_err("deleted bore");
    assert_eq!(error.kind, ErrorKind::NotFound);
    assert_eq!(error.entities, [Some(walls[0].into())]);
    Ok(())
}

#[test]
fn sorting_and_grouping_follow_the_measure_lowest_first() {
    let part = Part::cuboid(10., 20., 30., None).expect("a box");
    let by_z = part
        .faces()
        .sort_by(&part, &SortBy::Axis(Axis::Z))
        .expect("faces to sort");
    let middle = |face: Option<&golf_modelling_api::ModellingFace>| {
        face.expect("a face")
            .bounding_box(&part)
            .expect("a box")
            .centre()
    };
    let (first, last) = (middle(by_z.first()), middle(by_z.last()));
    assert!(near(first, Point3::new(0., 0., -15.)), "{first:?}");
    assert!(near(last, Point3::new(0., 0., 15.)), "{last:?}");
    let groups = part
        .edges()
        .group_by(&part, &SortBy::Axis(Axis::Z))
        .expect("edges to group");
    assert_eq!(
        groups.iter().map(|g| g.len()).collect::<Vec<_>>(),
        [4, 4, 4]
    );
    let lengths = part
        .edges()
        .group_by(&part, &SortBy::Length)
        .expect("edges to group");
    let first_length = lengths[0][0].length(&part).expect("a length");
    assert_eq!(lengths.len(), 3);
    assert!((first_length - 10.).abs() <= ROUNDING, "{first_length}");
    let top = part
        .faces()
        .highest(&part, &Axis::Z)
        .expect("faces to group");
    assert_eq!(top.len(), 1);
    assert_eq!(top[0], *by_z.last().expect("a face"));
    let middle = part
        .faces()
        .filter_by_position(&part, &Axis::Z, -1., 1.)
        .expect("faces to filter");
    assert_eq!(middle.len(), 4);
    let error = part
        .faces()
        .sort_by(&part, &SortBy::Length)
        .expect_err("faces have no length");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn a_union_keeps_the_first_selections_order_and_each_shape_once() {
    let part = Part::cuboid(10., 20., 30., None).expect("a box");
    let edges = part.edges();
    let top = edges.highest(&part, &Axis::Z).expect("the top edges");
    let vertical = edges
        .filter_by(&part, &Filter::Parallel(Axis::Z))
        .expect("the vertical edges");
    let both = top.union(&vertical);
    assert_eq!(both.debug_record_keys()[..4], top.debug_record_keys()[..]);
    assert_eq!(
        both.debug_record_keys()[4..],
        vertical.debug_record_keys()[..]
    );
    assert_eq!(top.union(&top).debug_record_keys(), top.debug_record_keys());
}

#[test]
fn a_difference_keeps_the_first_selections_shapes_not_in_the_second_in_order() {
    let part = Part::cuboid(10., 20., 30., None).expect("a box");
    let edges = part.edges();
    let vertical = edges
        .filter_by(&part, &Filter::Parallel(Axis::Z))
        .expect("the vertical edges");
    let across = edges
        .filter_out(&part, &Filter::Parallel(Axis::Z))
        .expect("the edges across z");
    assert_eq!(
        edges.difference(&vertical).debug_record_keys(),
        across.debug_record_keys()
    );
    assert_eq!(edges.difference(&edges).debug_record_keys(), vec![]);
    assert_eq!(
        vertical.difference(&across).debug_record_keys(),
        vertical.debug_record_keys()
    );
}

#[test]
fn a_function_filters_shapes_in_order_and_its_first_error_is_returned() {
    let part = Part::cuboid(10., 20., 30., None).expect("a box");
    let edges = part.edges();
    let long = edges
        .filter_with(&part, |e| Ok(e.length(&part)? > 15.))
        .expect("edges to filter");
    // The edges along y, 20 long, and along z, 30 long, in the order the part gives its edges.
    let across_x = edges
        .filter_out(&part, &Filter::Parallel(Axis::X))
        .expect("edges to filter");
    assert_eq!(long.debug_record_keys(), across_x.debug_record_keys());
    let mut asked = 0;
    let error = edges
        .filter_with(&part, |_| {
            asked += 1;
            Err(golf_modelling_api::ModelError::new(
                ErrorKind::Failed,
                "keep",
                "no answer",
            ))
        })
        .expect_err("a function that fails");
    assert_eq!((error.operation, asked), ("keep", 1));
}

#[test]
fn sorting_by_radius_leaves_out_shapes_with_none() {
    let part = plate_with_hole();
    let round = part
        .faces()
        .sort_by(&part, &SortBy::Radius)
        .expect("faces to sort");
    assert_eq!(round.len(), 1);
    assert_eq!(round[0].radius(&part).expect("a surface"), Some(3.));
}

#[test]
fn faces_give_their_normals_planes_and_edges() {
    let part = plate_with_hole();
    let top = part
        .faces()
        .highest(&part, &Axis::Z)
        .expect("faces to group");
    let top = &top[0];
    assert!(near(top.normal(&part).expect("a normal"), Vector3::Z));
    let plane = top.plane(&part).expect("a flat face");
    assert!(near(plane.z_dir(), Vector3::Z));
    assert!(near(
        plane.origin(),
        top.bounding_box(&part).expect("a box").centre()
    ));
    assert_eq!(top.edges(&part).expect("edges").len(), 5);
    let wall = part
        .faces()
        .filter_by(&part, &Filter::Surface(SurfaceKind::Cylinder))
        .expect("faces to filter");
    // The hole's wall faces into the hole, away from the plate.
    let normal = wall[0]
        .normal_at(&part, Point3::new(3., 0., 1.))
        .expect("a normal");
    assert!(near(normal, Vector3::NEG_X), "{normal:?}");
    let error = wall[0].plane(&part).expect_err("a round face");
    assert_eq!(error.debug_record_keys, vec![wall[0].debug_record_key()]);
}

#[test]
fn a_faces_normal_at_a_point_is_at_the_nearest_point_of_the_face_not_of_its_surface() {
    // A cylinder of radius 2 cut to the quarter where x and y are positive: its round face runs
    // from +x to +y. From (-3, 1, 0) its surface is nearest at (-1.90, 0.63, 0), off the face; the
    // face is nearest on its edge along +y, where the normal is +y.
    let mut quarter = Part::cuboid(4., 4., 6., None).expect("a box");
    quarter
        .move_by(&Location::translation(2., 2., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    let mut part = Part::cylinder(2., 4., None).expect("a cylinder");
    part.intersect(&quarter).expect("a quarter cylinder");
    let round = part
        .faces()
        .filter_by(&part, &Filter::Surface(SurfaceKind::Cylinder))
        .expect("faces to filter");
    assert_eq!(round.len(), 1);
    let normal = round[0]
        .normal_at(&part, Point3::new(-3., 1., 0.))
        .expect("a normal");
    assert!(near(normal, Vector3::Y), "{normal:?}");
    let inside = round[0]
        .normal_at(&part, Point3::new(3., 3., 1.))
        .expect("a normal");
    assert!(
        near(inside, Vector3::new(1., 1., 0.).normalize()),
        "{inside:?}"
    );
}

#[test]
fn edges_give_their_lengths_radii_ends_and_faces() {
    let part = plate_with_hole();
    let rims = part
        .edges()
        .filter_by(&part, &Filter::Curve(CurveKind::Circle))
        .expect("edges to filter");
    let length = rims[0].length(&part).expect("a length");
    assert!((length - 6. * PI).abs() <= ROUNDING, "{length}");
    assert_eq!(rims[0].radius(&part).expect("a curve"), Some(3.));
    assert_eq!(rims[0].faces(&part).map(|f| f.len()), Ok(2));
    let vertical = part
        .edges()
        .filter_by(&part, &Filter::Parallel(Axis::Z))
        .expect("edges to filter");
    let [a, b] = vertical[0].ends(&part).expect("ends");
    assert!(((b - a).length() - 4.).abs() <= ROUNDING);
    assert_eq!(vertical[0].vertices(&part).expect("vertices").len(), 2);
    assert_eq!(vertical[0].radius(&part).expect("a curve"), None);
}

#[test]
fn edges_give_their_moments_in_closed_form() {
    let part = plate_with_hole();
    let rims = part
        .edges()
        .filter_by(&part, &Filter::Curve(CurveKind::Circle))
        .expect("edges to filter");
    let c = rims[0]
        .axis(&part)
        .expect("a curve")
        .expect("a circle")
        .origin();
    let m = rims[0].moments(&part).expect("moments");
    // A whole circle of radius 3 across z about c: each point is c plus 3 (cos θ, sin θ, 0).
    let length = 6. * PI;
    let size = length * (c.length() + 3.).powi(2);
    let near = |found: f64, expected: f64| (found - expected).abs() <= ROUNDING * size;
    assert!(m.converged);
    assert!(near(m.length, length), "{m:?}");
    assert!((m.first - c * length).length() <= ROUNDING * size, "{m:?}");
    let squares = Vector3::new(c.x * c.x + 4.5, c.y * c.y + 4.5, c.z * c.z) * length;
    assert!((m.squares - squares).length() <= ROUNDING * size, "{m:?}");
    let products = Vector3::new(c.y * c.z, c.z * c.x, c.x * c.y) * length;
    assert!((m.products - products).length() <= ROUNDING * size, "{m:?}");
    let vertical = part
        .edges()
        .filter_by(&part, &Filter::Parallel(Axis::Z))
        .expect("edges to filter");
    let [a, b] = vertical[0].ends(&part).expect("ends");
    let m = vertical[0].moments(&part).expect("moments");
    assert!(near(m.length, 4.), "{m:?}");
    assert!(
        (m.first - (a + b) * 2.).length() <= ROUNDING * size,
        "{m:?}"
    );
}

#[test]
fn a_rounded_corner_gives_the_axis_of_its_face_and_of_its_arcs() {
    let block = Part::cuboid(10., 10., 4., None).expect("a block");
    let corner = block
        .edges()
        .filter_by(&block, &Filter::Parallel(Axis::Z))
        .expect("edges to filter")
        .iter()
        .find(|e| {
            let [a, _] = e.ends(&block).expect("ends");
            a.x > 0. && a.y > 0.
        })
        .cloned()
        .expect("the corner at +x and +y");
    let mut rounded = block;
    rounded.fillet(&[corner], 2.).expect("a rounded corner");
    let face = &rounded
        .faces()
        .filter_by(&rounded, &Filter::Surface(SurfaceKind::Cylinder))
        .expect("faces to filter")[0];
    let axis = face
        .axis(&rounded)
        .expect("a surface")
        .expect("a cylinder's axis");
    assert!(near(axis.origin(), Point3::new(3., 3., 0.)), "{axis:?}");
    assert!(
        axis.direction().cross(Vector3::Z).length() <= ROUNDING,
        "{axis:?}"
    );
    let arcs = rounded
        .edges()
        .filter_by(&rounded, &Filter::Curve(CurveKind::Circle))
        .expect("edges to filter");
    assert_eq!(arcs.len(), 2);
    for arc in arcs.iter() {
        let axis = arc
            .axis(&rounded)
            .expect("a curve")
            .expect("a circle's axis");
        let [start, _] = arc.ends(&rounded).expect("ends");
        assert!(
            near(axis.origin(), Point3::new(3., 3., start.z)),
            "{axis:?}"
        );
        let turning =
            (start - axis.origin()).cross(arc.tangent_at(&rounded, 0.).expect("a tangent"));
        assert!(near(turning.normalize(), axis.direction()), "{axis:?}");
    }
    let flat = &rounded
        .faces()
        .filter_by(&rounded, &Filter::Surface(SurfaceKind::Plane))
        .expect("faces to filter")[0];
    assert_eq!(flat.axis(&rounded).expect("a surface"), None);
    let straight = &rounded
        .edges()
        .filter_by(&rounded, &Filter::Curve(CurveKind::Line))
        .expect("edges to filter")[0];
    assert_eq!(straight.axis(&rounded).expect("a curve"), None);
}

#[test]
fn a_short_arc_gives_its_axis() {
    // A square with its right side starting with an arc of radius 1 about the origin, 1e-4 long.
    let turn = 1e-4_f64;
    let end = Point2::new(golf_spaces::real::cos(turn), golf_spaces::real::sin(turn));
    let corners = [
        end,
        Point2::new(-1., 1.),
        Point2::new(-1., -1.),
        Point2::new(1., -1.),
    ];
    let arc = SketchCurve::Arc {
        centre: Point2::ZERO,
        start: Point2::new(1., 0.),
        angle: turn.to_degrees(),
    };
    let lines = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&start, &end)| SketchCurve::Line { start, end });
    let mut curves = vec![arc];
    curves.extend(lines.take(3));
    curves.push(SketchCurve::Line {
        start: corners[3],
        end: Point2::new(1., 0.),
    });
    let part = Sketch::from_curves(&curves)
        .and_then(|s| s.extrude(1.))
        .expect("a block with a short arc");
    let arcs = part
        .edges()
        .filter_by(&part, &Filter::Curve(CurveKind::Circle))
        .expect("edges to filter");
    assert_eq!(arcs.len(), 2);
    for arc in arcs.iter() {
        let axis = arc.axis(&part).expect("a curve").expect("a circle's axis");
        let [start, _] = arc.ends(&part).expect("ends");
        assert!(
            near(axis.origin(), Point3::new(0., 0., start.z)),
            "{axis:?}"
        );
        assert!(
            axis.direction().cross(Vector3::Z).length() <= ROUNDING,
            "{axis:?}"
        );
    }
}

#[test]
fn the_closest_point_of_a_bore_to_a_point_on_its_axis_is_the_one_nearest_a_point_inside() {
    // Every point of the bore's circle at the height of a point on its axis is 3 from it; the
    // point inside the bore that the face gives is on its side towards +x.
    let part = plate_with_hole();
    let bore = part
        .faces()
        .filter_by(&part, &Filter::Surface(SurfaceKind::Cylinder))
        .expect("faces to filter");
    assert_eq!(bore.len(), 1);
    let closest = bore[0]
        .closest_point(&part, Point3::new(0., 0., 1.))
        .expect("a closest point");
    assert!(near(closest, Point3::new(3., 0., 1.)), "{closest:?}");
}

#[test]
fn a_cylinders_axis_is_where_it_was_moved_to() {
    let mut rod = Part::cylinder(3., 10., None).expect("a rod");
    rod.move_by(&Location::translation(5., 6., 7.).expect("finite location"))
        .expect("the fixture operation accepts");
    let side = &rod
        .faces()
        .filter_by(&rod, &Filter::Surface(SurfaceKind::Cylinder))
        .expect("faces to filter")[0];
    let axis = side
        .axis(&rod)
        .expect("a surface")
        .expect("a cylinder's axis");
    assert!(near(axis.origin(), Point3::new(5., 6., 7.)), "{axis:?}");
    assert!(
        axis.direction().cross(Vector3::Z).length() <= ROUNDING,
        "{axis:?}"
    );
}

#[test]
fn faces_sort_by_distance_and_flat_faces_filter_by_plane() {
    let part = Part::cuboid(2., 4., 6., None).expect("a box");
    let far = part
        .faces()
        .sort_by(&part, &SortBy::Distance)
        .expect("faces to sort")
        .reversed();
    let farthest = far[0].centre(&part).expect("a centre");
    assert!((farthest.z.abs() - 3.).abs() <= ROUNDING, "{farthest:?}");
    let level = part
        .faces()
        .filter_by(&part, &Filter::ParallelToPlane(Plane::XY))
        .expect("faces to filter");
    assert_eq!(level.len(), 2);
}

#[test]
fn vertices_and_edges_reach_each_other() {
    let part = Part::cuboid(2., 4., 6., None).expect("a box");
    let corner = &part.vertices()[0];
    let edges = corner.edges(&part).expect("the corner's edges");
    assert_eq!(edges.len(), 3);
    let p = corner.point(&part).expect("a point");
    for edge in edges.iter() {
        let [a, b] = edge.ends(&part).expect("ends");
        assert!(near(a, p) || near(b, p), "{a:?} {b:?} {p:?}");
        let along = (b - a).normalize();
        assert!(near(edge.tangent_at(&part, 0.5).expect("a tangent"), along));
        assert!(near(
            edge.point_at(&part, 0.5).expect("a point"),
            (a + b) / 2.
        ));
    }
}

#[test]
fn a_circle_is_parallel_to_the_plane_it_lies_in_however_that_is_turned() {
    let turn = Location::rotation(30., 20., 0.).expect("finite location");
    let mut tilted = Part::cylinder(2., 5., None).expect("a cylinder");
    tilted
        .move_by(&turn)
        .expect("the fixture operation accepts");
    let rims = tilted
        .edges()
        .filter_by(&tilted, &Filter::Curve(CurveKind::Circle))
        .expect("edges to filter");
    assert_eq!(rims.len(), 2);
    let parallel = |plane: &Plane| {
        rims.filter_by(&tilted, &Filter::ParallelToPlane(*plane))
            .expect("edges to filter")
            .len()
    };
    assert_eq!(
        parallel(&Plane::XY.moved(&turn).expect("finite plane placement")),
        2
    );
    assert_eq!(parallel(&Plane::XY), 0);
}

/// A spring of round wire, swept along a helix by the kernel: the API makes no helix yet.
fn spring() -> Part {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.circle(golf_spaces::Point2::ZERO, 0.2);
    let wires =
        golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("a circle's wire");
    let region = golf_sketch::regions(&wires).pop().expect("one region");
    let path = Sinusoid::helix(3., 2., 2.).expect("a helix");
    let length = path.span();
    let frame = SweepFrame::analytic(
        Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
        -Vector3::X,
        FrameMode::Frenet,
    )
    .expect("a Frenet frame");
    let (part, _) = golf_ops::sweep_framed(
        &region,
        std::sync::Arc::new(frame),
        [Umm(0.), Umm(length)],
        &Default::default(),
    )
    .expect("a spring whose turns are apart");
    Part::from_part(part).expect("committed part")
}

#[test]
fn a_sweep_is_mirrored_with_its_volume() {
    let spring = spring();
    let a = spring.volume().expect("a volume");
    let mut mirrored = spring;
    mirrored
        .mirror_by(&Plane::XZ)
        .expect("a sweep is reflected");
    assert!(mirrored.is_valid(), "{:?}", mirrored.validate());
    let b = mirrored.volume().expect("a volume");
    assert!((a - b).abs() <= INTEGRATED * a, "{a} against {b}");
}

#[test]
fn a_face_of_a_sweep_gives_the_sweeps_kind() {
    let part = spring();
    let kinds = part
        .faces()
        .iter()
        .map(|f| f.kind(&part).expect("a surface"))
        .collect::<Vec<_>>();
    // The side, then the caps at the start and end.
    assert_eq!(
        kinds,
        [SurfaceKind::Sweep, SurfaceKind::Plane, SurfaceKind::Plane]
    );
}

#[test]
fn an_edge_round_the_axis_of_a_cone_torus_or_sphere_is_a_circle_with_its_radius() {
    // Above z = 0.6, clear of the torus's period cut at z = 0.
    let upper = |mut part: Part| {
        let mut half = Part::cuboid(20., 20., 10., None).expect("a box");
        half.move_by(&Location::translation(0., 0., 5.6).expect("finite location"))
            .expect("the fixture operation accepts");
        part.intersect(&half).expect("the upper part");
        part
    };
    for (part, radii) in [
        (Part::cone(2., 1., 3., None).expect("a cone"), vec![1., 2.]),
        (
            upper(Part::torus(3., 1., None).expect("a torus")),
            vec![2.2, 3.8],
        ),
        (
            upper(Part::sphere(2., None).expect("a sphere")),
            vec![3.64_f64.sqrt()],
        ),
    ] {
        let edges = part.edges();
        let kinds = edges
            .iter()
            .map(|e| e.kind(&part).expect("a kind"))
            .collect::<Vec<_>>();
        assert!(kinds.iter().all(|k| *k == CurveKind::Circle), "{kinds:?}");
        let mut found = edges
            .iter()
            .map(|e| {
                e.radius(&part)
                    .expect("a radius")
                    .expect("a circle's radius")
            })
            .collect::<Vec<_>>();
        found.sort_by(f64::total_cmp);
        assert_eq!(found.len(), radii.len());
        for (f, r) in found.iter().zip(&radii) {
            assert!((f - r).abs() <= ROUNDING, "{found:?} against {radii:?}");
        }
    }
}

#[test]
fn a_face_is_placed_at_the_centre_of_its_bounding_box() {
    // A right triangle's area is centred at a third of each side, its box at a half.
    let prism = golf_modelling_api::Sketch::polygon(&[
        golf_modelling_api::Point2::new(0., 0.),
        golf_modelling_api::Point2::new(3., 0.),
        golf_modelling_api::Point2::new(0., 3.),
    ])
    .and_then(|s| s.extrude(2.))
    .expect("a prism");
    let top = prism
        .faces()
        .highest(&prism, &Axis::Z)
        .expect("faces to group");
    assert_eq!(top.len(), 1);
    let plane = top[0].plane(&prism).expect("a flat face");
    assert!(
        near(plane.origin(), Point3::new(1.5, 1.5, 2.)),
        "{:?}",
        plane.origin()
    );
    assert!(near(top[0].normal(&prism).expect("a normal"), Vector3::Z));
    // Along x the two triangles, the side on y = 0 and the long side are at 1.5, the side on
    // x = 0 at 0; by their centres of area the triangles would be at 1.
    let groups = prism
        .faces()
        .group_by(&prism, &SortBy::Axis(Axis::X))
        .expect("faces to group")
        .iter()
        .map(|g| g.len())
        .collect::<Vec<_>>();
    assert_eq!(groups, [1, 4]);
}

#[test]
fn a_whole_cylinders_normal_is_taken_on_the_face_not_on_its_axis() {
    let cylinder = Part::cylinder(2., 5., None).expect("a cylinder");
    let side = cylinder
        .faces()
        .filter_by(&cylinder, &Filter::Surface(SurfaceKind::Cylinder))
        .expect("faces to filter");
    let normal = side[0].normal(&cylinder).expect("a normal");
    assert!(normal.z.abs() <= ROUNDING, "{normal:?}");
    assert!((normal.length() - 1.).abs() <= ROUNDING, "{normal:?}");
}

/// A tetrahedron without its bottom face, as a text STL file.
fn open_tetrahedron() -> Part {
    let corners = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    let facet = |t: [usize; 3]| {
        let vertices = t
            .map(|i| {
                format!(
                    "vertex {} {} {}\n",
                    corners[i][0], corners[i][1], corners[i][2]
                )
            })
            .concat();
        format!("facet normal 0 0 0\nouter loop\n{vertices}endloop\nendfacet\n")
    };
    let text = format!(
        "solid open\n{}endsolid open\n",
        [[0, 1, 3], [0, 3, 2], [1, 2, 3]].map(facet).concat()
    );
    golf_modelling_api::import_stl(text.as_bytes(), 10.).expect("an open mesh reads")
}

#[test]
fn a_closed_part_has_no_issues_and_each_edge_is_used_twice() {
    let part = Part::cuboid(10., 20., 30., None).expect("a box of positive sizes");
    assert_eq!(part.validate(), Vec::new());
    let mesh = part.mesh(0.1, 15.).expect("a box meshes");
    assert_eq!(mesh.issues, Vec::new());
    assert_eq!(
        part.edges()
            .iter()
            .map(|e| e.uses(&part))
            .collect::<Result<Vec<_>, _>>(),
        Ok(vec![2; 12])
    );
}

#[test]
fn an_open_sheet_is_valid_and_its_mesh_has_no_issues_at_its_free_edges() {
    let part = open_tetrahedron();
    assert_eq!(part.num_sheets(), 1);
    let open = part
        .edges()
        .iter()
        .filter(|e| e.uses(&part) == Ok(1))
        .map(|e| e.debug_record_key())
        .collect::<Vec<_>>();
    assert_eq!(open.len(), 3);
    assert!(part.validate().is_empty());
    let mesh = part.mesh(0.01, 15.).expect("an open part meshes");
    // One side of the mesh along each free edge, in the one face there.
    assert_eq!((mesh.issues, mesh.open_edges.len()), (vec![], 3));
    let refused = part
        .closed_mesh(0.01, 15.)
        .expect_err("a sheet with free edges is not closed");
    assert_eq!(
        (refused.kind, refused.debug_record_keys),
        (ErrorKind::Failed, vec![part.sheets()[0].debug_record_key()])
    );
}

#[test]
fn the_sides_along_a_curved_sheet_s_free_edges_are_not_mesh_issues() {
    let cylinder = Part::cylinder(5., 10., None).expect("a cylinder");
    let side = cylinder
        .faces()
        .filter_by(&cylinder, &Filter::Surface(SurfaceKind::Cylinder))
        .expect("the cylinder's faces");
    let sheet = golf_modelling_api::ModellingSheet::from_faces(&cylinder, &side)
        .expect("the side as a sheet");
    let mesh = sheet.mesh(0.01, 15.).expect("the side meshes");
    assert_eq!(mesh.issues, vec![]);
    // Both circles of radius 5, each in the 50 sides that keep within a chord of 0.01.
    assert_eq!(mesh.open_edges.len(), 100);
    // The hole a face that cannot be meshed leaves is not at a free edge, so it is still an issue.
    let (mut holed, _) = box_with_a_face_that_cannot_be_meshed();
    let body = holed.bodies()[0];
    body.into_sheet(&mut holed).expect("the box as a sheet");
    let kinds = holed
        .mesh(0.1, 15.)
        .expect("the other faces mesh")
        .issues
        .iter()
        .map(|i| i.kind)
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [MeshIssueKind::FaceNotMeshed]
            .into_iter()
            .chain([MeshIssueKind::Side; 4])
            .collect::<Vec<_>>()
    );
}

/// A box with one face's surface turned against its loop, so the face bounds nothing and cannot be
/// meshed, and that face's id.
fn box_with_a_face_that_cannot_be_meshed() -> (Part, golf_modelling_api::EntityId) {
    let cube = Part::cuboid(10., 20., 30., None).expect("a box of positive sizes");
    let mut part = cube
        .into_edit()
        .expect("start kernel edit")
        .commit()
        .expect("accepted version")
        .0;
    let face = part
        .faces()
        .map(|(f, _)| f)
        .next()
        .expect("a box has faces");
    let rec = part.face(face).expect("the face is in the part");
    let same_sense = rec.same_sense();
    let surface_key = rec.surface.key;
    let placement = rec.placement_local;
    let (key, _) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(face)?;
            let surface = batch.surface(surface_key)?;
            batch.set_face_surface(face, surface, placement, !same_sense)?;
            batch.materialize()?.face(face)
        })
        .expect("the reversed surface has valid structure");
    (Part::from_part(part).expect("committed part"), key.into())
}

#[test]
fn a_face_that_cannot_be_meshed_has_no_triangles_and_is_named_first_in_the_issues() {
    let (part, face) = box_with_a_face_that_cannot_be_meshed();
    let mesh = part.mesh(0.1, 15.).expect("the other faces mesh");
    assert_eq!(
        mesh.issues[0],
        MeshIssue {
            kind: MeshIssueKind::FaceNotMeshed,
            message: format!(
                "{face} could not be meshed, so it has no triangles: it could not be \
                 triangulated: no boundary encloses the region"
            ),
            position: None,
            faces: vec![part.debug_entity_by_record_key(face)],
            debug_face_keys: vec![face],
            debug_edge_keys: vec![],
            edges: Vec::new(),
        }
    );
    // The four sides of the mesh round the hole it leaves.
    assert_eq!(
        mesh.issues[1..].iter().map(|i| i.kind).collect::<Vec<_>>(),
        vec![MeshIssueKind::Side; 4]
    );
    let meshed = mesh.triangle_record_keys().collect::<BTreeSet<_>>();
    let others = part
        .faces()
        .iter()
        .map(|f| f.debug_record_key())
        .filter(|&f| f != face)
        .collect::<BTreeSet<_>>();
    assert_eq!(meshed, others);
}

#[test]
fn a_face_the_mesher_gives_no_triangles_is_named_and_the_mesh_is_not_closed() {
    use std::sync::Arc;

    let cube = Part::cuboid(10., 20., 30., None).expect("a box of positive sizes");
    let empty = golf_facets::FacetBody::new(Vec::new(), Vec::new()).expect("no triangles");
    let surface = golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(empty))),
        golf_spaces::Rigid::IDENTITY,
    );
    let mut edited = cube
        .into_edit()
        .expect("start kernel edit")
        .commit()
        .expect("accepted version")
        .0;
    let (face, _) = edited
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.add_placed_face(
                &surface,
                true,
                Vec::new(),
                golf_core::part::BASE_TOLERANCE,
            )?;
            let shell = batch.add_shell(vec![face])?;
            batch.add_body(shell, Vec::new(), None)?;
            batch.materialize()?.face(face)
        })
        .expect("an empty native face has valid structure");
    let part = Part::from_part(edited).expect("committed part");
    let face = golf_modelling_api::EntityId::from(face);
    let mesh = part.mesh(0.1, 15.).expect("the box meshes");
    assert_eq!(
        mesh.issues,
        vec![MeshIssue {
            kind: MeshIssueKind::FaceNotMeshed,
            message: format!(
                "{face} could not be meshed, so it has no triangles: the mesher gave it no \
                 triangles"
            ),
            position: None,
            faces: vec![part.debug_entity_by_record_key(face)],
            debug_face_keys: vec![face],
            debug_edge_keys: vec![],
            edges: Vec::new(),
        }]
    );
    let error = part
        .closed_mesh(0.1, 15.)
        .expect_err("a face has no triangles");
    assert_eq!(error.debug_record_keys, vec![face]);
}

#[test]
fn a_closed_mesh_is_the_mesh_where_it_is_closed_and_otherwise_counts_its_issues() {
    let cube = Part::cuboid(10., 20., 30., None).expect("a box of positive sizes");
    assert_eq!(cube.closed_mesh(0.1, 15.), cube.mesh(0.1, 15.));
    let (part, _) = box_with_a_face_that_cannot_be_meshed();
    let mesh = part.mesh(0.1, 15.).expect("the other faces mesh");
    let error = part
        .closed_mesh(0.1, 15.)
        .expect_err("a face has no triangles");
    assert_eq!(error.kind, ErrorKind::Failed);
    assert_eq!(
        error.message,
        "the mesh is not a closed surface: 1 FaceNotMeshed, 4 Side"
    );
    let named = mesh
        .issues
        .iter()
        .flat_map(|i| i.debug_face_keys.clone())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        error.debug_record_keys,
        named.into_iter().collect::<Vec<_>>()
    );
}

/// How far apart along each axis the corners of [`cubes_one_in_single_precision_at_a_corner`] are.
const APART: f64 = 2e-6;

/// Two 10 mm cubes corner to corner, [`APART`] apart along each axis at (100, 100, 100), where
/// single precision's step is about 8e-6: one point in an STL or GLB file, where two fans of
/// triangles meet.
fn cubes_one_in_single_precision_at_a_corner() -> Part {
    let cube = |at: f64| {
        let mut part = Part::cuboid(10., 10., 10., None).expect("a cube");
        part.move_by(&Location::translation(at, at, at).expect("finite location"))
            .expect("the fixture operation accepts");
        part
    };
    let mut part = cube(95.);
    part.fuse(&cube(105. + APART)).expect("two cubes apart");
    part
}

#[test]
fn closed_shells_that_meet_at_a_corner_in_single_precision_are_an_issue_of_the_mesh() {
    let corner = Point3::splat(100.);
    let part = cubes_one_in_single_precision_at_a_corner();
    assert_eq!(part.num_solids(), 2);
    // The three faces of each cube at the corner.
    let mut at_corner = part
        .faces()
        .iter()
        .filter(|f| {
            f.closest_point(&part, corner)
                .is_ok_and(|p| (p - corner).length() <= 2. * APART)
        })
        .map(|f| f.debug_record_key())
        .collect::<Vec<_>>();
    at_corner.sort();
    assert_eq!(at_corner.len(), 6);
    let mesh = part.mesh(0.1, 15.).expect("the cubes mesh");
    let issues = mesh
        .issues
        .iter()
        .map(|i| (i.kind, i.position, i.debug_face_keys.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        issues,
        vec![(
            MeshIssueKind::SamePointInF32,
            Some(corner),
            at_corner.clone()
        )]
    );
    let error = part
        .closed_mesh(0.1, 15.)
        .expect_err("the mesh is not closed in single precision");
    assert_eq!(
        (error.kind, error.message.as_str(), error.debug_record_keys),
        (
            ErrorKind::Failed,
            "the mesh is not a closed surface: 1 SamePointInF32",
            at_corner
        )
    );
}

#[test]
fn a_closed_mesh_is_given_only_where_its_single_precision_form_is_closed() {
    // What `golf_core::mesh` finds wrong with `mesh` as a closed surface.
    let issues = |mesh: &golf_modelling_api::Mesh| {
        let face =
            golf_core::part::FaceKey::from_parts(1, 1).expect("a version of one is not zero");
        golf_core::mesh::Mesh {
            positions: mesh.points.clone(),
            triangles: mesh
                .triangles
                .iter()
                .map(|&vertices| golf_core::mesh::Triangle {
                    vertices,
                    face,
                    normals: [Vector3::Z; 3],
                })
                .collect(),
        }
        .issues()
    };
    let parts = [
        ("a box", Part::cuboid(10., 20., 30., None).expect("a box")),
        (
            "a box with a face that cannot be meshed",
            box_with_a_face_that_cannot_be_meshed().0,
        ),
        (
            "two cubes one in single precision at a corner",
            cubes_one_in_single_precision_at_a_corner(),
        ),
    ];
    let closed = parts
        .iter()
        .map(|(name, part)| {
            let mesh = part.mesh(0.1, 15.).expect("the part meshes");
            let single = issues(&mesh.single_precision()).is_empty();
            match part.closed_mesh(0.1, 15.) {
                Ok(closed) => assert_eq!(issues(&closed), vec![], "{name}"),
                Err(error) => assert!(!single, "{name}: {}", error.message),
            }
            // A mesh with no issue counted is closed in single precision, as the STL writers
            // that check `counted_issues` rely on.
            (*name, single, mesh.counted_issues().is_some())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        closed,
        vec![
            ("a box", true, false),
            ("a box with a face that cannot be meshed", false, true),
            ("two cubes one in single precision at a corner", false, true),
        ]
    );
}

#[test]
fn each_of_two_cubes_one_in_single_precision_at_a_corner_closes_alone()
-> golf_modelling_api::Result<()> {
    let part = cubes_one_in_single_precision_at_a_corner();
    let bodies: [_; 2] = part.bodies().try_into().expect("two cubes");
    let [first, second] = bodies.map(|body| body.mesh(&part, 0.1, 15.));
    let meshes = [first?, second?];
    for mesh in &meshes {
        assert_eq!(mesh.issues, []);
    }
    // The product's mesh is the first cube's, then the second's, though its points are one.
    let product = part.mesh(0.1, 15.)?;
    let [m0, m1] = &meshes;
    assert_eq!(
        product.points,
        [m0.points.clone(), m1.points.clone()].concat()
    );
    let shift = m0.points.len() as u32;
    let triangles = m0
        .triangles
        .iter()
        .copied()
        .chain(m1.triangles.iter().map(|t| t.map(|v| v + shift)))
        .collect::<Vec<_>>();
    assert_eq!(product.triangles, triangles);
    for (body, mesh) in bodies.iter().zip(&meshes) {
        assert_eq!(body.closed_mesh(&part, 0.1, 15.)?, mesh.single_precision());
    }
    let error = part
        .closed_mesh(0.1, 15.)
        .expect_err("the product is not closed in single precision");
    assert_eq!(
        error.message,
        "the mesh is not a closed surface: 1 SamePointInF32"
    );
    Ok(())
}

#[test]
fn a_body_whose_own_points_are_one_in_single_precision_does_not_close()
-> golf_modelling_api::Result<()> {
    // A 10 mm square plate 0.002 thick about (1e5, 1e5, 1e5), where single precision's step is
    // 2^-7: each corner of its top is one point with the corner below it.
    const FAR: f64 = 1e5;
    const THICKNESS: f64 = 0.002;
    let part = Part::cuboid(
        10.,
        10.,
        THICKNESS,
        Some(&Location::translation(FAR, FAR, FAR)?),
    )?;
    let [plate]: [_; 1] = part.bodies().try_into().expect("one body");
    // The ids of the plate's faces whose outward normals are `normals`, in id order.
    let facing = |normals: &[Vector3]| {
        let mut ids = part
            .faces()
            .iter()
            .map(|face| Ok((face.debug_record_key(), face.normal(&part)?)))
            .collect::<golf_modelling_api::Result<Vec<_>>>()?
            .into_iter()
            .filter(|(_, normal)| normals.contains(normal))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        ids.sort();
        golf_modelling_api::Result::Ok(ids)
    };
    let bottom = FAR - THICKNESS / 2.;
    // The two corners where the joined mesh is not closed, each with the faces round the pair of
    // points that are one there: two sides, the bottom and the top.
    let expected = vec![
        (
            MeshIssueKind::SamePointInF32,
            Some(Point3::new(FAR + 5., FAR - 5., bottom)),
            facing(&[-Vector3::Y, Vector3::X, -Vector3::Z, Vector3::Z])?,
        ),
        (
            MeshIssueKind::SamePointInF32,
            Some(Point3::new(FAR - 5., FAR + 5., bottom)),
            facing(&[Vector3::Y, -Vector3::X, -Vector3::Z, Vector3::Z])?,
        ),
    ];
    let mesh = plate.mesh(&part, 0.1, 15.)?;
    let issues = mesh
        .issues
        .iter()
        .map(|i| (i.kind, i.position, i.debug_face_keys.clone()))
        .collect::<Vec<_>>();
    assert_eq!(issues, expected);
    let error = plate
        .closed_mesh(&part, 0.1, 15.)
        .expect_err("the plate is not closed in single precision");
    assert_eq!(
        (error.kind, error.operation, error.message.as_str()),
        (
            ErrorKind::Failed,
            "closed_mesh",
            "the mesh is not a closed surface: 2 SamePointInF32"
        )
    );
    assert_eq!(error.debug_record_keys, part.faces().debug_record_keys());
    Ok(())
}

/// A 2 x 3 x 4 bracket about the origin, and a unit cube tool about (12, 0, 0), in one part.
fn bracket_and_tool() -> golf_modelling_api::Result<Part> {
    Part::union(&[
        &Part::cuboid(2., 3., 4., None)?,
        &Part::cuboid(1., 1., 1., Some(&Location::translation(12., 0., 0.)?))?,
    ])
}

#[test]
fn an_owner_s_mesh_refuses_a_split_or_removed_owner_and_another_part_s_handle()
-> golf_modelling_api::Result<()> {
    let refused = |error: golf_modelling_api::ModelError| {
        (error.kind, error.operation, error.debug_record_keys)
    };
    let mut part = bracket_and_tool()?;
    let [bracket, tool]: [_; 2] = part.bodies().try_into().expect("two bodies");
    // A slab through the bracket cuts it in two.
    part.cut(&Part::cuboid(0.2, 10., 10., None)?)?;
    assert_eq!(
        refused(
            bracket
                .mesh(&part, 0.1, 15.)
                .expect_err("the bracket is split")
        ),
        (
            ErrorKind::Ambiguous,
            "mesh",
            vec![bracket.debug_record_key()]
        )
    );
    assert_eq!(
        refused(
            bracket
                .closed_mesh(&part, 0.1, 15.)
                .expect_err("the bracket is split")
        ),
        (
            ErrorKind::Ambiguous,
            "closed_mesh",
            vec![bracket.debug_record_key()]
        )
    );
    let pieces = bracket.resolve(&part)?;
    assert_eq!(pieces.len(), 2);
    for piece in pieces {
        assert_eq!(piece.mesh(&part, 0.1, 15.)?.issues, []);
        piece.closed_mesh(&part, 0.1, 15.)?;
    }

    tool.remove(&mut part)?;
    assert_eq!(
        refused(tool.mesh(&part, 0.1, 15.).expect_err("the tool is removed")),
        (ErrorKind::NotFound, "mesh", vec![tool.debug_record_key()])
    );
    assert_eq!(
        refused(
            tool.closed_mesh(&part, 0.1, 15.)
                .expect_err("the tool is removed")
        ),
        (
            ErrorKind::NotFound,
            "closed_mesh",
            vec![tool.debug_record_key()]
        )
    );

    let other = Part::cuboid(1., 1., 1., None)?;
    let [that]: [_; 1] = other.bodies().try_into().expect("one body");
    assert_eq!(
        refused(that.mesh(&part, 0.1, 15.).expect_err("another part's body")),
        (ErrorKind::WrongPart, "mesh", vec![that.debug_record_key()])
    );
    assert_eq!(
        refused(
            that.closed_mesh(&part, 0.1, 15.)
                .expect_err("another part's body")
        ),
        (
            ErrorKind::WrongPart,
            "closed_mesh",
            vec![that.debug_record_key()]
        )
    );
    let open = golf_modelling_api::ModellingSheet::from_faces(&other, &other.faces())?;
    let [sheet]: [_; 1] = open.sheets().try_into().expect("one sheet");
    assert_eq!(
        refused(
            sheet
                .mesh(&part, 0.1, 15.)
                .expect_err("another part's sheet")
        ),
        (ErrorKind::WrongPart, "mesh", vec![sheet.debug_record_key()])
    );
    assert_eq!(
        refused(
            sheet
                .closed_mesh(&part, 0.1, 15.)
                .expect_err("another part's sheet")
        ),
        (
            ErrorKind::WrongPart,
            "closed_mesh",
            vec![sheet.debug_record_key()]
        )
    );
    Ok(())
}

#[test]
fn an_isolated_owner_is_the_product_of_its_part() -> golf_modelling_api::Result<()> {
    use golf_modelling_api::ModellingBody;

    /// The one handle `body` resolves to in `isolated`, with the same id.
    fn only(body: ModellingBody, isolated: &Part) -> golf_modelling_api::Result<ModellingBody> {
        let [there]: [_; 1] = body
            .resolve(isolated)?
            .try_into()
            .expect("the body resolves to one body of its isolated part");
        assert_eq!(there.debug_record_key(), body.debug_record_key());
        Ok(there)
    }

    // (a) A body outside an explicit product: one edit makes its isolated part's product it.
    let mut chosen = bracket_and_tool()?;
    let [a, b]: [_; 2] = chosen.bodies().try_into().expect("two bodies");
    chosen.set_product(&[a], &[], &[])?;
    assert_eq!(chosen.product_bodies()?, [a]);
    let isolated = b.isolated(&chosen)?;
    let there = only(b, &isolated)?;
    assert!(!isolated.product_is_automatic());
    assert_eq!(isolated.product_bodies()?, [there]);
    assert_eq!(isolated.product_sheets()?, []);
    assert_eq!(isolated.product_wireframes()?, []);
    assert_eq!(isolated.bodies(), [there]);
    assert!(
        isolated.debug_record().is_some(),
        "the product is chosen by an edit"
    );
    // Forking keeps the records' keys and the product edit keeps every id, so the meshes are one.
    let mut expected = b.mesh(&chosen, 0.1, 15.)?;
    for face in &mut expected.unique_faces {
        let resolved = face.resolve(&isolated)?;
        assert_eq!(resolved.len(), 1);
        *face = resolved[0];
    }
    assert_eq!(isolated.mesh(0.1, 15.)?, expected);

    // (b) A body of an explicit product: its isolated part's product is it, with no edit.
    let isolated = a.isolated(&chosen)?;
    let there = only(a, &isolated)?;
    assert!(!isolated.product_is_automatic());
    assert_eq!(isolated.product_bodies()?, [there]);
    assert!(isolated.debug_record().is_none(), "no edit was made");

    // (c) The automatic product: the isolated part's is too, and is the body.
    let automatic = bracket_and_tool()?;
    assert!(automatic.product_is_automatic());
    let [_, b]: [_; 2] = automatic.bodies().try_into().expect("two bodies");
    let isolated = b.isolated(&automatic)?;
    let there = only(b, &isolated)?;
    assert!(isolated.product_is_automatic());
    assert_eq!(isolated.product_bodies()?, [there]);
    assert!(isolated.debug_record().is_none(), "no edit was made");

    // A body of another part is refused.
    let error = automatic
        .bodies()
        .remove(0)
        .isolated(&chosen)
        .expect_err("a body of another part");
    assert_eq!(
        (error.kind, error.operation),
        (ErrorKind::WrongPart, "isolated")
    );

    // (d) A wireframe outside an explicit product of a body: a straight line up from a corner.
    let cube = Part::cuboid(2., 2., 2., None)?;
    let vertex = cube.vertices().into_vec()[0];
    let start = vertex.point(&cube)?;
    let mut part = cube
        .extrude_entities(&[], &[], &[vertex], Vector3::Z, 5.)?
        .part;
    let ([body], [wire]) = (&part.bodies()[..], &part.wireframes()[..]) else {
        panic!("the cube and the line");
    };
    let (body, wire) = (*body, *wire);
    part.set_product(&[body], &[], &[])?;
    assert_eq!(part.product_wireframes()?, []);
    let isolated = wire.isolated(&part)?;
    let [there]: [_; 1] = wire
        .resolve(&isolated)?
        .try_into()
        .expect("the line resolves to one wireframe of its isolated part");
    assert_eq!(there.debug_record_key(), wire.debug_record_key());
    assert!(!isolated.product_is_automatic());
    assert_eq!(isolated.product_wireframes()?, [there]);
    assert_eq!(isolated.product_bodies()?, []);
    // The mesh of a straight line is its two ends, with no triangles.
    let ends = there
        .vertices(&isolated)?
        .iter()
        .map(|vertex| vertex.point(&isolated))
        .collect::<golf_modelling_api::Result<Vec<_>>>()?;
    let [first, last]: [_; 2] = ends.clone().try_into().expect("a line has two ends");
    assert_eq!(first, start);
    // The extrusion rounds the far end, which is 5 mm from the near one.
    let end = start + Vector3::Z * 5.;
    assert!(
        (last - end).length() <= golf_spaces::rounding::of(5.),
        "{last:?} is not {end:?}"
    );
    let mesh = isolated.mesh(0.1, 15.)?;
    assert_eq!(
        (mesh.points, mesh.triangles, mesh.triangle_face_indices),
        (ends, vec![], vec![])
    );

    // (e) A sheet outside an explicit product of a body: one edit makes it its isolated part's.
    let mut part = bracket_and_tool()?;
    let [bracket, tool]: [_; 2] = part.bodies().try_into().expect("two bodies");
    let [sheet]: [_; 1] = tool
        .into_sheet(&mut part)?
        .sheets
        .try_into()
        .expect("the tool is one sheet");
    let bracket = only(bracket, &part)?;
    part.set_product(&[bracket], &[], &[])?;
    assert_eq!(part.product_sheets()?, []);
    let isolated = sheet.isolated(&part)?;
    let [there]: [_; 1] = sheet
        .resolve(&isolated)?
        .try_into()
        .expect("the sheet resolves to one sheet of its isolated part");
    assert_eq!(there.debug_record_key(), sheet.debug_record_key());
    assert!(!isolated.product_is_automatic());
    assert_eq!(isolated.product_sheets()?, [there]);
    assert_eq!(isolated.product_bodies()?, []);
    assert_eq!(isolated.sheets(), [there]);
    assert!(
        isolated.debug_record().is_some(),
        "the product is chosen by an edit"
    );
    let mut expected = sheet.mesh(&part, 0.1, 15.)?;
    for face in &mut expected.unique_faces {
        let resolved = face.resolve(&isolated)?;
        assert_eq!(resolved.len(), 1);
        *face = resolved[0];
    }
    assert_eq!(isolated.mesh(0.1, 15.)?, expected);
    Ok(())
}

#[test]
fn a_moved_body_meshes_in_the_part_s_frame() -> golf_modelling_api::Result<()> {
    let mut part = Part::cuboid(2., 3., 4., None)?;
    let [body]: [_; 1] = part.bodies().try_into().expect("one body");
    let body = body.move_by(&mut part, &Location::translation(4., 0., 0.)?)?;
    let mesh = body.mesh(&part, 0.1, 15.)?;
    let (min, max) = mesh.points.iter().fold(
        (Point3::INFINITY, Point3::NEG_INFINITY),
        |(min, max), &p| (min.min(p), max.max(p)),
    );
    assert_eq!(
        (min, max),
        (Point3::new(3., -1.5, -2.), Point3::new(5., 1.5, 2.))
    );
    Ok(())
}

#[test]
fn a_handle_mesh_is_the_old_display_mesh_on_identity_placements() -> golf_modelling_api::Result<()>
{
    use golf_modelling_api::ModellingSheet;

    let tolerance = golf_core::mesh::Tolerance::new(0.1, 15_f64.to_radians());
    // The mesh of the owner `owner` of `part` in its own frame, as the viewer drew it.
    let local = |part: &Part, owner: golf_core::part::Owner| {
        let mesh = golf_core::mesh::mesh_local(
            part.part(),
            owner,
            &tolerance,
            golf_core::mesh::UvSource::Pcurve,
        );
        let joined = golf_core::mesh::join_owners([mesh], &tolerance).expect("the owner meshes");
        (
            joined.mesh.positions,
            joined
                .mesh
                .triangles
                .iter()
                .map(|t| t.vertices)
                .collect::<Vec<_>>(),
            joined
                .mesh
                .triangles
                .iter()
                .map(|t| golf_modelling_api::EntityId::from(t.face))
                .collect::<Vec<_>>(),
        )
    };
    let identity = |part: &Part, owner: golf_core::part::Owner| {
        let placement = part
            .part()
            .owner_placement(owner)
            .expect("the owner is the part's");
        assert_eq!(placement.rigid(), golf_spaces::Rigid::IDENTITY);
    };
    // The pose cancels the cuboid's centring, so the box is made where it is, unplaced.
    let (l, w, h) = (2., 3., 4.);
    let part = Part::cuboid(
        l,
        w,
        h,
        Some(&Location::translation(l / 2., w / 2., h / 2.)?),
    )?;
    let [body]: [_; 1] = part.bodies().try_into().expect("one body");
    let (key, _) = part.part().bodies().next().expect("the part has a body");
    identity(&part, key.into());
    let mesh = body.mesh(&part, 0.1, 15.)?;
    assert_eq!(
        (
            mesh.points.clone(),
            mesh.triangles.clone(),
            mesh.triangle_record_keys().collect::<Vec<_>>()
        ),
        local(&part, key.into())
    );

    let open = ModellingSheet::from_faces(&part, &part.faces())?;
    let [sheet]: [_; 1] = open.sheets().try_into().expect("one sheet");
    let (key, _) = open.part().sheets().next().expect("the part has a sheet");
    identity(&open, key.into());
    let mesh = sheet.mesh(&open, 0.1, 15.)?;
    assert_eq!(
        (
            mesh.points.clone(),
            mesh.triangles.clone(),
            mesh.triangle_record_keys().collect::<Vec<_>>()
        ),
        local(&open, key.into())
    );
    Ok(())
}

/// The faces of `part` on surfaces of `kind`.
fn faces_of(part: &Part, kind: SurfaceKind) -> Vec<golf_modelling_api::ModellingFace> {
    part.faces()
        .filter_by(part, &Filter::Surface(kind))
        .expect("faces to filter")
        .to_vec()
}

#[test]
fn a_face_gives_its_extent_along_an_axis_how_far_it_turns_and_which_way_it_bends() {
    // A rod of radius 3 and height 10 about z through the origin; the plate's hole is the same.
    let rod = Part::cylinder(3., 10., None).expect("a rod");
    let side = &faces_of(&rod, SurfaceKind::Cylinder)[0];
    let down = Axis::new(Point3::new(0., 0., 2.), -Vector3::Z).expect("a direction");
    for (axis, expected) in [(Axis::Z, (-5., 5.)), (down, (-3., 7.))] {
        let (lo, hi) = side.extent_along(&rod, &axis).expect("the face has loops");
        assert!(
            (lo - expected.0).abs() <= ROUNDING && (hi - expected.1).abs() <= ROUNDING,
            "({lo}, {hi}), expected {expected:?}"
        );
    }
    let plate = plate_with_hole();
    let bore = &faces_of(&plate, SurfaceKind::Cylinder)[0];
    for (face, part, bends) in [
        (side, &rod, Curvature::Convex),
        (bore, &plate, Curvature::Concave),
    ] {
        let turn = face
            .angular_range(part)
            .expect("a surface")
            .expect("a cylinder");
        assert!((turn - 360.).abs() <= ROUNDING, "{turn}");
        assert_eq!(face.curvature(part).expect("a domain"), Some(bends));
    }
    let top = &faces_of(&rod, SurfaceKind::Plane)[0];
    assert_eq!(top.angular_range(&rod).expect("a surface"), None);
    assert_eq!(
        top.curvature(&rod).expect("a domain"),
        Some(Curvature::Flat)
    );
}

#[test]
fn faces_and_circles_about_one_axis_are_coaxial_within_their_tolerances() {
    let rod = Part::cylinder(3., 10., None).expect("a rod");
    let side = &faces_of(&rod, SurfaceKind::Cylinder)[0];
    let plate = plate_with_hole();
    let bore = &faces_of(&plate, SurfaceKind::Cylinder)[0];
    assert!(side.is_coaxial(&rod, bore, Some(&plate)).expect("faces"));
    // The faces' tolerance is 1e-7: a rod moved a thousandth of that is coaxial, and one moved a
    // thousandth of a millimetre is not.
    for (shift, coaxial) in [(1e-10, true), (1e-3, false)] {
        let mut moved = rod
            .fork()
            .expect("each comparison moves an independent stream");
        moved
            .move_by(&Location::translation(shift, 0., 0.).expect("finite location"))
            .expect("the fixture operation accepts");
        let moved_side = &faces_of(&moved, SurfaceKind::Cylinder)[0];
        assert_eq!(
            moved_side
                .is_coaxial(&moved, bore, Some(&plate))
                .expect("faces"),
            coaxial
        );
        let rims = |part: &Part| {
            part.edges()
                .filter_by(part, &Filter::Curve(CurveKind::Circle))
                .expect("edges to filter")
                .to_vec()
        };
        let (here, there) = (rims(&rod), rims(&moved));
        assert!(here[0].is_coaxial(&rod, &here[1], None).expect("edges"));
        assert_eq!(
            here[0]
                .is_coaxial(&rod, &there[1], Some(&moved))
                .expect("edges"),
            coaxial
        );
    }
    // A ball turns about every axis through its centre.
    for (centre, coaxial) in [(8., true), (0.5, false)] {
        let at = match coaxial {
            true => Location::translation(0., 0., centre).expect("finite location"),
            false => Location::translation(centre, 0., 0.).expect("finite location"),
        };
        let mut ball = Part::sphere(2., None).expect("a ball");
        ball.move_by(&at).expect("the fixture operation accepts");
        let round = &faces_of(&ball, SurfaceKind::Sphere)[0];
        assert_eq!(
            round.is_coaxial(&ball, side, Some(&rod)).expect("faces"),
            coaxial
        );
        // Two balls about one centre, and about centres apart.
        let mut other_ball = Part::sphere(3., None).expect("a ball");
        other_ball
            .move_by(&at)
            .expect("the fixture operation accepts");
        let other = &faces_of(&other_ball, SurfaceKind::Sphere)[0];
        assert!(
            round
                .is_coaxial(&ball, other, Some(&other_ball))
                .expect("faces")
        );
        let mut apart = Part::sphere(3., None).expect("a ball");
        apart
            .move_by(&Location::translation(0., 1., 0.).expect("finite location"))
            .expect("the fixture operation accepts");
        let apart_face = &faces_of(&apart, SurfaceKind::Sphere)[0];
        assert!(
            !round
                .is_coaxial(&ball, apart_face, Some(&apart))
                .expect("faces")
        );
    }
    let top = &faces_of(&rod, SurfaceKind::Plane)[0];
    assert!(!top.is_coaxial(&rod, side, None).expect("faces"));
    // A straight edge turns about nothing.
    let plate = plate_with_hole();
    let rim = &plate
        .edges()
        .filter_by(&plate, &Filter::Curve(CurveKind::Circle))
        .expect("edges to filter")[0];
    let straight = &plate
        .edges()
        .filter_by(&plate, &Filter::Curve(CurveKind::Line))
        .expect("edges to filter")[0];
    assert!(!rim.is_coaxial(&plate, straight, None).expect("edges"));
    assert!(!straight.is_coaxial(&plate, rim, None).expect("edges"));
}

#[test]
fn a_mesh_face_spans_its_triangles_corners_and_neither_turns_nor_bends() {
    // Each of the open tetrahedron's three faces runs from its base at z = 0 to its apex at z = 1.
    let part = open_tetrahedron();
    for face in part.faces().iter() {
        assert_eq!(
            face.extent_along(&part, &Axis::Z).expect("a mesh face"),
            (0., 1.)
        );
        assert_eq!(face.angular_range(&part).expect("a mesh face"), None);
        assert_eq!(face.curvature(&part).expect("a mesh face"), None);
    }
}

#[test]
fn handles_keep_their_ids_without_keeping_the_part_alive() {
    let part = Part::cuboid(1., 1., 1., None).expect("the unit cube is valid");
    let part = std::sync::Arc::new(part);
    let weak = std::sync::Arc::downgrade(&part);
    let faces = part.faces();
    let edges = part.edges();
    let vertices = part.vertices();
    assert_eq!(faces.len(), 6);
    assert_eq!(edges.len(), 12);
    assert_eq!(vertices.len(), 8);
    assert_eq!(
        faces.debug_record_keys(),
        part.part()
            .faces()
            .map(|(key, _)| key.into())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        edges.debug_record_keys(),
        part.part()
            .edges()
            .map(|(key, _)| key.into())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        vertices.debug_record_keys(),
        part.part()
            .vertices()
            .map(|(key, _)| key.into())
            .collect::<Vec<_>>()
    );
    let face = faces[0];
    let edge = edges[0];
    let vertex = vertices[0];
    let point = vertex.point(&part).expect("the vertex exists");
    let ends = edge.ends(&part).expect("the endpoints exist");
    assert_eq!(
        part.debug_face_by_record_key(&face.debug_record_key())
            .expect("lookup resolves")
            .debug_record_key(),
        face.debug_record_key()
    );
    assert_eq!(
        part.debug_edge_by_record_key(&edge.debug_record_key())
            .expect("lookup resolves")
            .debug_record_key(),
        edge.debug_record_key()
    );
    assert_eq!(
        part.debug_vertex_by_record_key(&vertex.debug_record_key())
            .expect("lookup resolves")
            .debug_record_key(),
        vertex.debug_record_key()
    );
    drop(faces);
    drop(edges);
    drop(vertices);
    assert!((face.area(&part).expect("the cold face domain closes") - 1.).abs() <= ROUNDING);
    assert_eq!(face.edges(&part).expect("the boundary remains").len(), 4);
    assert_eq!(face.vertices(&part).expect("the corners remain").len(), 4);
    assert_eq!(edge.faces(&part).map(|f| f.len()), Ok(2));
    assert_eq!(edge.uses(&part).expect("the coedge uses remain"), 2);
    assert_eq!(edge.ends(&part).expect("the endpoints remain"), ends);
    assert_eq!(vertex.edges(&part).map(|e| e.len()), Ok(3));
    assert_eq!(vertex.point(&part).expect("the vertex remains"), point);
    drop(part);
    assert_ne!(face.debug_record_key(), edge.debug_record_key());
    assert_ne!(edge.debug_record_key(), vertex.debug_record_key());
    assert!(weak.upgrade().is_none());
}

/// A band round a cylinder of radius 2 from z = 0 to 3, whose edges' pcurves are on the cylinder
/// placed apart from the face's, so that its domain cannot be made.
fn band_with_no_domain() -> Part {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Cylinder;
    use golf_core::geometry::Line;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Surface;
    use golf_core::geometry::Umm;
    use golf_spaces::Isometry2;
    use golf_spaces::Isometry3;
    let (r, h) = (2., 3.);
    let mut operation =
        golf_core::part::Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let surface = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(r).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let round = Line::new(core::f64::consts::TAU * r).expect("the length is positive");
    let ends = [0., h].map(|z| {
        batch
            .add_vertex(Point3::new(r, 0., z), golf_core::part::BASE_TOLERANCE)
            .expect("the tolerance is a length")
    });
    let surface_key = batch
        .add_surface(surface.geometry.clone())
        .expect("the cylinder is supported");
    let edges = [0, 1].map(|i| {
        let pcurve = Pcurve::new(
            Curve::Line(round),
            golf_spaces::Rigid::new(Isometry2::translation(0., [0., h][i]))
                .expect("finite pcurve placement"),
        );
        let circle = SpaceCurve::on_surface(surface.clone(), pcurve).expect("the depth is small");
        let (curve, placement) = batch
            .add_placed_curve_with_surface(&circle, surface_key)
            .expect("the curve is on the cylinder");
        batch
            .add_edge(
                curve,
                placement,
                (Umm(0.), Umm(core::f64::consts::TAU * r)),
                [ends[i]; 2],
                golf_core::part::BASE_TOLERANCE,
            )
            .expect("the vertices exist")
    });
    let coedge = |i: usize, reversed| golf_core::part::Coedge::new(edges[i], reversed);
    let turned = Isometry3::from_parts(Vector3::ZERO, golf_spaces::Rotation3::from_rotation_z(0.5));
    let face = batch
        .add_face(
            surface_key,
            turned,
            true,
            vec![vec![coedge(0, false)], vec![coedge(1, true)]],
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("each loop joins up");
    let shell = batch.add_shell(vec![face]).expect("band shell");
    batch.add_body(shell, Vec::new(), None).expect("band body");
    batch.materialize().expect("the band has valid structure");
    let (part, _) = operation
        .commit()
        .expect("structural acceptance permits a missing domain");
    Part::from_part(part).expect("committed part")
}

#[test]
fn a_face_whose_domain_cannot_be_made_is_queried_as_all_of_its_surface() {
    let part = band_with_no_domain();
    let face = part.faces().into_vec().remove(0);
    assert!(face.area(&part).is_err());
    let p = Point3::new(5., 0., 1.);
    let nearest = face
        .closest_point(&part, p)
        .expect("the cylinder's nearest point");
    assert!(
        (nearest - Point3::new(2., 0., 1.)).length() <= ROUNDING,
        "{nearest:?}"
    );
    let normal = face.normal_at(&part, p).expect("the cylinder's normal");
    assert!((normal - Vector3::X).length() <= ROUNDING, "{normal:?}");
}
