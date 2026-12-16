/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Operations given splines in sketches, paths and edges, profiles that are not circles or convex
//! polygons, and faces that are not planes. Each test makes a solid or sheet that is valid.

use core::f64::consts::SQRT_2;

use golf_modelling_api::Axis;
use golf_modelling_api::Chain;
use golf_modelling_api::CurveKind;
use golf_modelling_api::EdgeTreatment;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Filter;
use golf_modelling_api::FrameMode;
use golf_modelling_api::Keep;
use golf_modelling_api::Location;
use golf_modelling_api::LoftMatching;
use golf_modelling_api::ModellingEdge;
use golf_modelling_api::ModellingFace;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::SortBy;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::Vector3;

/// How far a bounding box built from exact geometry may be from its closed form, in millimetres.
const BOX_ROUNDING: f64 = 1e-6;

/// A D shape: a line along x from -10 to 10, closed by a spline over the top through y = 7.
fn d_sketch() -> Sketch {
    let line = SketchCurve::Line {
        start: Point2::new(-10., 0.),
        end: Point2::new(10., 0.),
    };
    let spline = SketchCurve::spline(
        &[
            Point2::new(10., 0.),
            Point2::new(6., 7.),
            Point2::new(-6., 7.),
            Point2::new(-10., 0.),
        ],
        None,
    )
    .expect("the spline's points are distinct");
    Sketch::from_curves(&[line, spline]).expect("the line and spline close a loop")
}

/// A half disc of radius 10 above the x axis.
fn half_disc() -> Sketch {
    let line = SketchCurve::Line {
        start: Point2::new(-10., 0.),
        end: Point2::new(10., 0.),
    };
    let arc = SketchCurve::Arc {
        centre: Point2::ZERO,
        start: Point2::new(10., 0.),
        angle: 180.,
    };
    Sketch::from_curves(&[line, arc]).expect("the line and arc close a loop")
}

/// An L of two 10 by 4 bars, which is not convex.
fn l_sketch() -> Sketch {
    Sketch::polygon(&[
        Point2::new(-5., -5.),
        Point2::new(5., -5.),
        Point2::new(5., -1.),
        Point2::new(-1., -1.),
        Point2::new(-1., 5.),
        Point2::new(-5., 5.),
    ])
    .expect("the corners make a simple polygon")
}

/// One closed spline: the periodic cubic whose control points are the corners of a square
/// `2 * half` across. Halfway between its knots, where its normal is along x or y, it is
/// `11 / 12 * half` from its centre.
fn closed_spline(half: f64) -> Sketch {
    let corners = [(half, half), (-half, half), (-half, -half), (half, -half)];
    let knots = golf_core::nurbs::KnotVector::new((-3..=7).map(f64::from).collect(), 3, true)
        .expect("periodic cubic knots");
    let points = (0..7)
        .map(|i| {
            let (x, y) = corners[i % 4];
            Point2::new(x, y)
        })
        .collect();
    let spline = golf_core::nurbs::Spline::new(knots, points, None).expect("a periodic cubic");
    Sketch::from_curves(&[SketchCurve::Spline(spline)]).expect("a closed loop")
}

/// A spline path from the origin, leaving along +z and bending towards +x and +y.
fn spline_path() -> Path {
    Path::spline(
        &[
            Point3::ZERO,
            Point3::new(0., 5., 20.),
            Point3::new(15., 10., 40.),
        ],
        Some([Vector3::Z, Vector3::X]),
    )
    .expect("the path's points are distinct")
}

fn assert_valid(part: &Part, what: &str) {
    assert!(part.is_valid(), "{what}: {:?}", part.validate());
}

fn assert_one_solid(part: &Part, what: &str) {
    assert_valid(part, what);
    assert_eq!(part.num_solids(), 1, "{what}");
}

fn assert_z_range(part: &Part, z: [f64; 2], what: &str) {
    let found = part.bounding_box().expect("a bounding box");
    let found = [found.min.z, found.max.z];
    assert!(
        found
            .iter()
            .zip(z)
            .all(|(f, e)| (f - e).abs() <= BOX_ROUNDING),
        "{what}: z from {found:?}, expected {z:?}"
    );
}

fn top_face(part: &Part) -> ModellingFace {
    part.faces()
        .highest(part, &Axis::Z)
        .expect("the part has a top face")[0]
}

/// The edges of `kind` whose centres are highest along z.
fn top_edges(part: &Part, kind: CurveKind) -> Vec<ModellingEdge> {
    let edges = part
        .edges()
        .filter_by(part, &Filter::Curve(kind))
        .expect("edges of the kind");
    edges
        .highest(part, &Axis::Z)
        .expect("the part has edges of the kind")
        .iter()
        .copied()
        .collect()
}

/// The edges whose centres are at height `z`.
fn edges_at(part: &Part, z: f64) -> Vec<ModellingEdge> {
    part.edges()
        .filter_by_position(part, &Axis::Z, z - BOX_ROUNDING, z + BOX_ROUNDING)
        .expect("edges at the height")
        .iter()
        .copied()
        .collect()
}

// Sketch operations.

#[test]
fn a_sketch_with_a_spline_is_extruded_tapered() {
    let part = d_sketch()
        .extrude_tapered(5., 5.)
        .expect("a tapered extrusion of a spline");
    assert_one_solid(&part, "extrude_tapered");
    assert_z_range(&part, [0., 5.], "extrude_tapered");
}

#[test]
fn a_sketch_with_a_spline_is_extruded_tapered_out_with_sharp_corners() {
    let part = d_sketch()
        .extrude_tapered(5., -5.)
        .expect("a tapered extrusion of a spline whose corners open");
    assert_one_solid(&part, "extrude_tapered out");
    assert_z_range(&part, [0., 5.], "extrude_tapered out");
    // The line's side is a plane leaning out, to y = -5 tan 5° at the top.
    let lowest = part.bounding_box().expect("a bounding box").min.y;
    let expected = -5. * golf_spaces::real::tan(5f64.to_radians());
    assert!(
        (lowest - expected).abs() <= BOX_ROUNDING,
        "y from {lowest}, expected {expected}"
    );
}

#[test]
fn a_loop_of_one_closed_spline_is_extruded_tapered() {
    let part = closed_spline(10.)
        .extrude_tapered(5., 5.)
        .expect("a tapered extrusion of one closed spline");
    assert_one_solid(&part, "extrude_tapered of a closed spline");
    assert_z_range(&part, [0., 5.], "extrude_tapered of a closed spline");
    // Leaning in, the bottom is the widest section: the spline itself.
    let found = part.bounding_box().expect("a bounding box");
    let reach = 11. / 12. * 10.;
    assert!(
        [found.min.x, found.min.y]
            .iter()
            .all(|m| (m + reach).abs() <= BOX_ROUNDING)
            && [found.max.x, found.max.y]
                .iter()
                .all(|m| (m - reach).abs() <= BOX_ROUNDING),
        "the box is {found:?}, expected ±{reach} along x and y"
    );
}

#[test]
fn a_plate_with_a_closed_spline_hole_is_extruded_tapered_with_rounded_corners() {
    let plate = Sketch::rectangle(20., 20.)
        .and_then(|s| s.cut(&closed_spline(2.)))
        .expect("a plate with a hole");
    let part = plate
        .extrude_tapered_rounded(5., -5.)
        .expect("a rounded taper of a plate with a closed spline hole");
    assert_one_solid(&part, "extrude_tapered_rounded with a hole");
    // Leaning out, the top is the widest section: the square grown by 5 tan 5°.
    let found = part.bounding_box().expect("a bounding box");
    let reach = 10. + 5. * golf_spaces::real::tan(5f64.to_radians());
    assert!(
        [found.min.x, found.min.y]
            .iter()
            .all(|m| (m + reach).abs() <= BOX_ROUNDING)
            && [found.max.x, found.max.y]
                .iter()
                .all(|m| (m - reach).abs() <= BOX_ROUNDING)
            && (found.min.z.abs() <= BOX_ROUNDING && (found.max.z - 5.).abs() <= BOX_ROUNDING),
        "the box is {found:?}, expected ±{reach} along x and y"
    );
}

#[test]
fn a_sketch_with_a_spline_is_extruded_tapered_with_rounded_corners() {
    let part = d_sketch()
        .extrude_tapered_rounded(5., 5.)
        .expect("a rounded tapered extrusion of a spline");
    assert_one_solid(&part, "extrude_tapered_rounded");
    assert_z_range(&part, [0., 5.], "extrude_tapered_rounded");
}

#[test]
fn a_sketch_is_extruded_along_a_slanted_direction() {
    let part = Sketch::rectangle(10., 10.)
        .expect("a rectangle")
        .extrude_along(Vector3::new(1., 0., 1.), 10.)
        .expect("an extrusion not along the sketch's normal");
    assert_one_solid(&part, "extrude_along");
    let shift = 10. / SQRT_2;
    let size = part.bounding_box().expect("a bounding box").size();
    let expected = Vector3::new(10. + shift, 10., shift);
    assert!(
        (size - expected).length() <= BOX_ROUNDING,
        "the box is {size:?}, expected {expected:?}"
    );
}

#[test]
fn corners_beside_a_spline_are_rounded() {
    let rounded = d_sketch()
        .fillet_corners(1.)
        .expect("corners between a line and a spline round");
    let arcs = rounded
        .curves()
        .expect("the rounded sketch's curves")
        .iter()
        .filter(|c| matches!(c, SketchCurve::Arc { .. }))
        .count();
    assert_eq!(arcs, 2, "one arc at each corner of the D");
}

#[test]
fn sketches_with_holes_are_lofted() {
    let section = Sketch::rectangle(20., 20.)
        .and_then(|s| s.cut(&Sketch::circle(4.)?))
        .expect("a square with a round hole");
    let top = section
        .placed_on(&Plane::XY.offset(10.).expect("a plane"))
        .expect("the top section");
    let part = Part::loft(&[section, top], LoftMatching::Length).expect("a loft with a hole");
    assert_one_solid(&part, "loft with a hole");
    assert_z_range(&part, [0., 10.], "loft with a hole");
}

// Sweeps along splines and helices.

#[test]
fn a_rounded_rectangle_is_swept_along_a_spline() {
    let part = Sketch::rounded_rectangle(4., 2., 0.5)
        .expect("a rounded rectangle")
        .sweep_with(&spline_path(), FrameMode::RotationMinimizing)
        .expect("a profile of lines and arcs along a spline");
    assert_one_solid(&part, "rounded rectangle along a spline");
}

#[test]
fn a_sketch_with_a_spline_is_swept_along_a_spline() {
    let part = d_sketch()
        .sweep_with(&spline_path(), FrameMode::RotationMinimizing)
        .expect("a spline profile along a spline");
    assert_one_solid(&part, "D along a spline");
}

#[test]
fn a_concave_polygon_is_swept_along_a_spline() {
    let part = l_sketch()
        .sweep_with(&spline_path(), FrameMode::RotationMinimizing)
        .expect("a concave profile along a spline");
    assert_one_solid(&part, "L along a spline");
}

#[test]
fn a_profile_with_a_hole_is_swept_along_a_spline() {
    let tube = Sketch::circle(3.)
        .and_then(|s| s.cut(&Sketch::circle(2.)?))
        .expect("a ring");
    let part = tube
        .sweep_with(&spline_path(), FrameMode::RotationMinimizing)
        .expect("a profile with a hole along a spline");
    assert_one_solid(&part, "ring along a spline");
}

#[test]
fn a_concave_polygon_is_swept_along_a_helix() {
    let helix = Path::helix(30., 40., 20., Point3::ZERO, Vector3::Z).expect("a helix");
    // At the helix's start: about its axis it would reach past the path's centre of curvature.
    let start = helix.start().expect("the helix starts");
    let part = l_sketch()
        .moved(&Location::translation(start.x, start.y, start.z).expect("a translation"))
        .expect("the L moved to the helix's start")
        .sweep(&helix)
        .expect("a concave profile along a helix");
    assert_one_solid(&part, "L along a helix");
}

#[test]
fn a_square_is_swept_along_a_spline_by_a_frenet_frame() {
    // Through a turn of a helix of radius 10 about x = -10, rising 40 a turn: it keeps bending.
    let coil = Path::spline(
        &[
            Point3::ZERO,
            Point3::new(-10., 10., 10.),
            Point3::new(-20., 0., 20.),
            Point3::new(-10., -10., 30.),
            Point3::new(0., 0., 40.),
        ],
        None,
    )
    .expect("the coil's points are distinct");
    let square = Sketch::rectangle(2., 2.).expect("a square");
    let part = square
        .sweep_with(&coil, FrameMode::Frenet)
        .expect("a square along a coiled spline by a Frenet frame");
    assert_one_solid(&part, "Frenet square");
    // The spline nearly straightens near u = 15.94, where its Frenet frame turns half a turn.
    let error = square
        .sweep_with(&spline_path(), FrameMode::Frenet)
        .expect_err("a Frenet frame where the path nearly straightens");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert_eq!(
        error.to_string(),
        "sweep: between u = 15.7838 and u = 16.1059, near (0.0005, 3.4168, 16.1801), the path's \
         Frenet frame may turn the profile round the path faster than along it, as it does where a \
         path nearly straightens; the default frame, which turns as little as it can, carries the \
         profile along it"
    );
}

#[test]
fn an_open_spline_is_swept_along_a_spline() {
    let chain = Chain::from_curves(&[SketchCurve::spline(
        &[
            Point2::new(-3., 0.),
            Point2::new(0., 2.),
            Point2::new(3., 0.),
        ],
        None,
    )
    .expect("a spline")])
    .expect("an open chain");
    let part = chain
        .sweep_open(&spline_path())
        .expect("an open spline along a spline");
    assert_valid(&part, "open spline along a spline");
    assert_eq!(part.num_sheets(), 1);
}

#[test]
fn a_spline_path_is_joined_to_a_line() {
    let spline = spline_path();
    let end = spline.end().expect("the spline ends");
    let path = spline
        .then(&Path::line(end, end + Vector3::new(20., 0., 0.)).expect("a line"))
        .expect("a spline then a line");
    let part = Sketch::circle(1.)
        .expect("a circle")
        .sweep(&path)
        .expect("a circle along a spline and a line");
    assert_one_solid(&part, "circle along a spline then a line");
}

#[test]
fn a_left_handed_helix_is_made_and_swept() {
    let path = Path::helix(-4., 12., 5., Point3::ZERO, Vector3::Z).expect("a left-handed helix");
    let start = path.start().expect("the helix starts");
    let part = Sketch::circle(1.)
        .and_then(|c| c.moved(&Location::translation(start.x, start.y, start.z)?))
        .expect("a circle at the helix's start")
        .sweep(&path)
        .expect("a circle along a left-handed helix");
    assert_one_solid(&part, "left-handed coil");
}

#[test]
fn a_circle_is_swept_without_turning_along_a_helix() {
    let path = Path::helix(4., 12., 5., Point3::ZERO, Vector3::Z).expect("a helix");
    let part = Sketch::circle(1.)
        .expect("a circle")
        .sweep_translated(&path)
        .expect("a translational sweep along a helix");
    assert_one_solid(&part, "translated coil");
}

// Faces and edges of parts.

#[test]
fn a_spline_edge_is_extruded() {
    let part = d_sketch().extrude(5.).expect("a D prism");
    let spline = top_edges(&part, CurveKind::Nurbs);
    let pieces = part
        .extrude_entities(&[], &spline, &[], Vector3::Z, 3.)
        .expect("a spline edge extrudes");
    assert_valid(&pieces.part, "extruded edge");
    assert_eq!(pieces.part.num_sheets(), 1);
    assert_eq!(pieces.sheets, pieces.part.sheets());
}

#[test]
fn a_face_with_a_spline_edge_is_revolved() {
    let part = d_sketch().extrude(5.).expect("a D prism");
    let top = top_face(&part);
    let axis = Axis::new(Point3::new(0., -20., 0.), Vector3::X).expect("an axis below the D");
    let pieces = part
        .revolve_entities(&[top], &[], &[], &axis, 90.)
        .expect("a face bounded by a spline revolves");
    assert_valid(&pieces.part, "revolved face");
}

fn assert_treatment(part: &Part, edges: &[ModellingEdge], edit: &EdgeTreatment) {
    assert!(!edit.treatment_faces.is_empty());
    assert_eq!(edit.treatment_faces, edit.changes.created.faces);
    assert_eq!(edit.changes.removed.edges.len(), edges.len());
    for edge in edges {
        assert!(edit.changes.removed.edges.contains(edge));
        assert_eq!(edge.resolve(part).expect("treated edge"), []);
    }
    for face in edit.treatment_faces.iter() {
        assert_eq!(face.resolve(part).expect("treatment face"), [*face]);
    }
}

#[test]
fn a_fillet_law_follows_lines_and_arcs() {
    let mut part = Sketch::rounded_rectangle(40., 20., 5.)
        .and_then(|s| s.extrude(10.))
        .expect("a rounded block");
    let rim = edges_at(&part, 10.);
    assert_eq!(rim.len(), 8, "four lines and four arcs round the top");
    let edit = part
        .fillet_law(&rim, &[0., 0., 0., 1., 1., 1.], &[1., 2., 1.])
        .expect("a law fillet round lines and arcs");
    assert_treatment(&part, &rim, &edit);
    assert_one_solid(&part, "fillet_law");
}

#[test]
fn a_chamfer_law_follows_lines_and_arcs() {
    let mut part = Sketch::rounded_rectangle(40., 20., 5.)
        .and_then(|s| s.extrude(10.))
        .expect("a rounded block");
    let rim = edges_at(&part, 10.);
    let edit = part
        .chamfer_law(&rim, &[0., 0., 0., 1., 1., 1.], &[1., 1.5, 1.])
        .expect("a law chamfer round lines and arcs");
    assert_treatment(&part, &rim, &edit);
    assert_one_solid(&part, "chamfer_law");
}

#[test]
fn a_varying_fillet_rounds_an_arc() {
    let mut part = half_disc().extrude(5.).expect("a half cylinder");
    let arc = top_edges(&part, CurveKind::Circle);
    let edit = part
        .fillet_varying(&arc, 1., 2.)
        .expect("a varying fillet on an arc");
    assert_treatment(&part, &arc, &edit);
    assert_one_solid(&part, "fillet_varying");
}

#[test]
fn a_fillet_law_rounds_an_arc() {
    let mut part = half_disc().extrude(5.).expect("a half cylinder");
    let arc = top_edges(&part, CurveKind::Circle);
    let edit = part
        .fillet_law(&arc, &[0., 0., 1., 1.], &[1., 2.])
        .expect("a law fillet on an arc");
    assert_treatment(&part, &arc, &edit);
    assert_one_solid(&part, "fillet_law on an arc");
}

#[test]
fn an_edge_beside_a_face_swept_from_a_spline_is_chamfered_by_two_distances() {
    let mut part = d_sketch().extrude(5.).expect("a D prism");
    let spline = top_edges(&part, CurveKind::Nurbs);
    let top = top_face(&part);
    let edit = part
        .chamfer_two_distances(&spline, 1., 2., Some(&top))
        .expect("a chamfer by two distances beside a face swept from a spline");
    assert_treatment(&part, &spline, &edit);
    assert_one_solid(&part, "chamfer_two_distances");
}

#[test]
fn a_spline_edge_is_rounded_by_cutting() {
    let mut part = d_sketch().extrude(5.).expect("a D prism");
    let spline = top_edges(&part, CurveKind::Nurbs);
    let edit = part
        .fillet_cut(&spline, 1.)
        .expect("a spline edge rounded by cutting");
    assert!(!edit.treatment_faces.is_empty());
    assert_eq!(edit.treatment_faces, edit.changes.created.faces);
    // The cutter attributes its new edges to the spline without proving a continuation.
    assert!(edit.changes.unresolved.edges.contains(&spline[0]));
    assert!(!edit.changes.removed.edges.contains(&spline[0]));
    assert_eq!(
        spline[0].resolve(&part).map_err(|e| e.kind),
        Err(ErrorKind::Untracked)
    );
    assert_one_solid(&part, "fillet_cut");
}

#[test]
fn a_spline_edge_is_filleted() {
    let mut part = d_sketch().extrude(5.).expect("a D prism");
    let spline = top_edges(&part, CurveKind::Nurbs);
    let edit = part.fillet(&spline, 1.).expect("a spline edge filleted");
    assert_treatment(&part, &spline, &edit);
    assert_one_solid(&part, "fillet");
    assert_z_range(&part, [0., 5.], "fillet");
}

#[test]
fn a_face_swept_from_a_spline_is_drafted() {
    let mut part = d_sketch().extrude(5.).expect("a D prism");
    let sides = part
        .faces()
        .filter_out(&part, &Filter::Parallel(Axis::Z))
        .expect("the D's sides")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    part.draft(&sides, &Plane::XY, 5.)
        .expect("a face swept from a spline drafts");
    assert_one_solid(&part, "draft");
    assert_z_range(&part, [0., 5.], "draft");
}

#[test]
fn a_part_with_spline_edges_is_offset() {
    let mut part = d_sketch().extrude(5.).expect("a D prism");
    part.offset(1.).expect("a part with spline edges offsets");
    assert_one_solid(&part, "offset");
    assert_z_range(&part, [-1., 6.], "offset");
}

#[test]
fn a_part_with_spline_edges_is_offset_sharp() {
    let mut part = d_sketch().extrude(5.).expect("a D prism");
    part.offset_sharp(1.)
        .expect("a part with spline edges offsets with sharp edges");
    assert_one_solid(&part, "offset_sharp");
    assert_z_range(&part, [-1., 6.], "offset_sharp");
}

#[test]
fn a_part_with_spline_edges_is_shelled() {
    let mut part = d_sketch().extrude(5.).expect("a D prism");
    let top = top_face(&part);
    part.shell(1., &[top])
        .expect("a part with spline edges shells");
    assert_one_solid(&part, "shell");
    assert_z_range(&part, [0., 5.], "shell");
}

// Inputs still refused after the first round of fixes.

/// How near, relative to its closed form, an integrated volume must be.
const INTEGRATED: f64 = 1e-9;

/// A 20 square with holes of radius 1 at x = -5 and radius 2 at x = 5, cut in the order given.
fn square_with_two_holes(small_first: bool) -> Sketch {
    let small = Sketch::circle(1.).and_then(|c| c.translated(-5., 0.));
    let large = Sketch::circle(2.).and_then(|c| c.translated(5., 0.));
    let (first, second) = match small_first {
        true => (small, large),
        false => (large, small),
    };
    Sketch::rectangle(20., 20.)
        .and_then(|s| s.cut(&first?))
        .and_then(|s| s.cut(&second?))
        .expect("a square with two round holes")
}

#[test]
fn holes_listed_in_different_orders_are_lofted_to_the_holes_above_them() {
    let top = square_with_two_holes(false)
        .placed_on(&Plane::XY.offset(10.).expect("a plane"))
        .expect("the top section");
    let part = Part::loft(&[square_with_two_holes(true), top], LoftMatching::Length)
        .expect("a loft of two holes");
    assert_one_solid(&part, "loft of two holes");
    let expected = (400. - core::f64::consts::PI * (1. + 4.)) * 10.;
    let found = part.volume().expect("a closed part");
    assert!(
        (found - expected).abs() <= INTEGRATED * expected,
        "each hole runs straight up: {found} mm³, expected {expected}"
    );
}

#[test]
fn law_fillets_whose_sizes_differ_where_they_meet_are_joined() {
    let mut part = Sketch::rounded_rectangle(40., 20., 5.)
        .and_then(|s| s.extrude(10.))
        .expect("a rounded block");
    let rim = edges_at(&part, 10.);
    // Each edge's radius rises from 1 to 2, so at every corner a radius of 2 meets one of 1.
    let edit = part
        .fillet_law(&rim, &[0., 0., 1., 1.], &[1., 2.])
        .expect("law fillets whose radii differ where they meet");
    assert_treatment(&part, &rim, &edit);
    assert_one_solid(&part, "fillet_law with differing radii at the corners");
}

#[test]
fn a_circle_is_swept_without_turning_along_a_helix_about_a_leaning_axis() {
    // It keeps rising along z: pitch / 2π · cos θ is above radius · sin θ.
    let path = Path::helix(20., 60., 2., Point3::ZERO, Vector3::new(0., 0.2, 1.))
        .expect("a helix about a leaning axis");
    let part = Sketch::circle(0.5)
        .expect("a circle")
        .sweep_translated(&path)
        .expect("a translational sweep along a helix about a leaning axis");
    assert_one_solid(&part, "translated coil about a leaning axis");
}

/// A square bar swept along a helix of radius 10 about z, carried by `mode`: by a Frenet frame its
/// long edges are helices about z; by a rotation-minimising frame, which turns the square about
/// the helix's tangent, they are not.
fn helical_bar(mode: FrameMode) -> Part {
    let helix = Path::helix(30., 30., 10., Point3::ZERO, Vector3::Z).expect("a helix");
    let start = helix.start().expect("the helix starts");
    Sketch::rectangle(2., 2.)
        .and_then(|s| s.moved(&Location::translation(start.x, start.y, start.z)?))
        .and_then(|s| s.sweep_with(&helix, mode))
        .expect("a square bar along a helix")
}

fn helical_edge(part: &Part) -> ModellingEdge {
    part.edges()
        .filter_out(part, &Filter::Curve(CurveKind::Line))
        .expect("the bar's edges")
        .sort_by(part, &SortBy::Length)
        .expect("the edges sorted by length")
        .iter()
        .last()
        .copied()
        .expect("the bar has a long edge")
}

/// How many of the part's faces are extrusions, cylinders and NURBS surfaces.
fn swept_kinds(part: &Part) -> [usize; 3] {
    [
        SurfaceKind::Extrusion,
        SurfaceKind::Cylinder,
        SurfaceKind::Nurbs,
    ]
    .map(|kind| {
        part.faces()
            .iter()
            .filter(|f| f.kind(part).ok() == Some(kind))
            .count()
    })
}

#[test]
fn a_helical_edge_is_extruded() {
    let part = helical_bar(FrameMode::Frenet);
    let edge = helical_edge(&part);
    let pieces = part
        .extrude_entities(&[], &[edge], &[], Vector3::X, 3.)
        .expect("a helical edge extrudes");
    assert_valid(&pieces.part, "extruded helical edge");
    assert_eq!(pieces.part.num_sheets(), 1);
    assert_eq!(pieces.sheets, pieces.part.sheets());
    // The extrusion of the helix's projection across x, a sine wave.
    assert_eq!(swept_kinds(&pieces.part), [1, 0, 0]);
}

#[test]
fn a_helical_edge_is_extruded_along_its_axis() {
    let part = helical_bar(FrameMode::Frenet);
    let edge = helical_edge(&part);
    let pieces = part
        .extrude_entities(&[], &[edge], &[], Vector3::Z, 3.)
        .expect("a helical edge extrudes");
    assert_valid(&pieces.part, "helical edge extruded along its axis");
    assert_eq!(pieces.part.num_sheets(), 1);
    assert_eq!(pieces.sheets, pieces.part.sheets());
    assert_eq!(swept_kinds(&pieces.part), [0, 1, 0]);
}

#[test]
fn a_helical_edge_is_revolved_about_its_axis() {
    let part = helical_bar(FrameMode::Frenet);
    let edge = helical_edge(&part);
    let pieces = part
        .revolve_entities(&[], &[edge], &[], &Axis::Z, 30.)
        .expect("a helical edge revolves");
    assert_valid(&pieces.part, "helical edge revolved about its axis");
    assert_eq!(pieces.part.num_sheets(), 1);
    assert_eq!(pieces.sheets, pieces.part.sheets());
    assert_eq!(swept_kinds(&pieces.part), [0, 1, 0]);
}

#[test]
fn a_helical_edge_is_revolved() {
    let part = helical_bar(FrameMode::Frenet);
    let edge = helical_edge(&part);
    let axis = Axis::new(Point3::new(0., 0., -50.), Vector3::X).expect("an axis below the bar");
    let pieces = part
        .revolve_entities(&[], &[edge], &[], &axis, 30.)
        .expect("a helical edge revolves");
    assert_valid(&pieces.part, "revolved helical edge");
    assert_eq!(pieces.part.num_sheets(), 1);
    assert_eq!(pieces.sheets, pieces.part.sheets());
    // About an axis across the helix's, its meridian has no exact curve kind: a fitted spline
    // sweeps a NURBS surface.
    assert_eq!(swept_kinds(&pieces.part), [0, 0, 1]);
}

#[test]
fn an_edge_of_a_bar_swept_without_turning_is_extruded_by_a_fit() {
    let part = helical_bar(FrameMode::RotationMinimizing);
    let edge = helical_edge(&part);
    let pieces = part
        .extrude_entities(&[], &[edge], &[], Vector3::X, 3.)
        .expect("the bar's long edge extrudes");
    assert_valid(&pieces.part, "extruded edge of a bar swept without turning");
    assert_eq!(pieces.part.num_sheets(), 1);
    assert_eq!(pieces.sheets, pieces.part.sheets());
    assert_eq!(swept_kinds(&pieces.part), [0, 0, 1]);
}

#[test]
fn the_long_edges_of_a_frenet_bar_cut_by_a_cylinder_and_a_plane_are_helices() {
    let mut part = helical_bar(FrameMode::Frenet);
    let middle = Location::translation(0., 0., 15.).expect("a translation");
    part.cut(&Part::cylinder(10., 40., Some(&middle)).expect("a cylinder about the helix's axis"))
        .expect("the bar's inner half cut away");
    part.split(
        &Plane::new(Point3::new(0., 0., 20.), Vector3::X, Vector3::Z).expect("a plane"),
        Keep::Below,
    )
    .expect("the bar cut flat across its axis");
    assert_one_solid(&part, "Frenet bar cut by a cylinder and a plane");
    // The bar's two outer long edges, trimmed by the plane.
    let helices = part
        .edges()
        .iter()
        .filter(|e| e.kind(&part).ok() == Some(CurveKind::Helix))
        .count();
    assert_eq!(helices, 2);
}

// Threads.

/// The thread's pitch, and its radii: the roots of an external thread, the crests of an internal
/// one, and the crests of an external one. The thread's form reaches in past the minor radius.
const PITCH: f64 = 1.;
const MINOR_RADIUS: f64 = 2.4;
const MAJOR_RADIUS: f64 = 3.;

/// An M6-like thread from z = 0 to 8: a 60° form with a flat crest an eighth of the pitch across
/// at the major radius, from 0.1 inside the minor radius, swept along a helix about z.
fn thread() -> Part {
    let inner = MINOR_RADIUS - 0.1;
    let crest = PITCH / 16.;
    let root = crest + (MAJOR_RADIUS - inner) / 3_f64.sqrt();
    let form = Sketch::polygon(&[
        Point2::new(inner, -root),
        Point2::new(MAJOR_RADIUS, -crest),
        Point2::new(MAJOR_RADIUS, crest),
        Point2::new(inner, root),
    ])
    .and_then(|s| s.placed_on(&Plane::new(Point3::ZERO, Vector3::X, Vector3::Y)?))
    .expect("the thread's form across the helix's start");
    let helix = Path::helix(
        PITCH,
        8.,
        (inner + MAJOR_RADIUS) / 2.,
        Point3::ZERO,
        Vector3::Z,
    )
    .expect("a helix");
    form.sweep_with(&helix, FrameMode::Frenet)
        .expect("the thread's form along a helix")
}

#[test]
fn a_threaded_rod_is_modelled() {
    let middle = Location::translation(0., 0., 4.).expect("a translation");
    let rod = Part::threaded_rod("M6", 6., Some(&middle), None)
        .and_then(|rod| rod.with_threads_modelled())
        .expect("an M6 rod");
    assert_one_solid(&rod, "threaded rod");
    assert_z_range(&rod, [1., 7.], "threaded rod");
}

/// A thread's form swept along a helix by a Frenet frame, fused to its core.
#[test]
fn a_thread_form_swept_along_a_helix_is_modelled() {
    let mut rod = Part::cylinder(
        MINOR_RADIUS,
        9.,
        Some(&Location::translation(0., 0., 4.).expect("a translation")),
    )
    .expect("the rod's core");
    rod.fuse(&thread()).expect("the thread fused to its core");
    rod.split(
        &Plane::new(Point3::new(0., 0., 1.), Vector3::X, Vector3::Z).expect("a plane"),
        Keep::Above,
    )
    .expect("the rod cut flat at its bottom");
    rod.split(
        &Plane::new(Point3::new(0., 0., 7.), Vector3::X, Vector3::Z).expect("a plane"),
        Keep::Below,
    )
    .expect("the rod cut flat at its top");
    assert_one_solid(&rod, "threaded rod");
    assert_z_range(&rod, [1., 7.], "threaded rod");
}

#[test]
fn a_tapped_hole_is_modelled() {
    let middle = Location::translation(0., 0., 4.).expect("a translation");
    let mut block = Part::cuboid(10., 10., 6., Some(&middle)).expect("a block");
    let top = Location::translation(0., 0., 7.).expect("a translation");
    block
        .tapped_hole(&[top], "M6", None, None, None)
        .expect("an M6 tapped hole through the block");
    let block = block.with_threads_modelled().expect("the thread modelled");
    assert_one_solid(&block, "tapped block");
    assert_z_range(&block, [1., 7.], "tapped block");
}
