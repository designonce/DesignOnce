/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! Sewing in CONTRACT.md's "Sewing" section: `sew`, `sew_solid` and `into_solid`.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::NurbsSurface;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Surface;
use golf_core::part::FaceKey;
use golf_core::part::Issue;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::Reason;
use golf_ops::OpError;
use golf_ops::SewLimits;
use golf_ops::cuboid;
use golf_ops::face_on_domain;
use golf_ops::face_on_surface;
use golf_ops::into_solid;
use golf_ops::sew;
use golf_ops::sew_limited;
use golf_ops::sew_solid;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

const TOLERANCE: f64 = 1e-3;
/// How far each face of a box is moved, along each axis, before it is sewn.
const SHIFT: f64 = 2e-4;

/// The plane through `origin` whose normal `turn` takes the z axis to.
fn plane(turn: Rotation3, origin: Vector3) -> Placed<Surface> {
    Placed::new(
        Surface::Plane(Plane),
        Rigid::new(Isometry3::from_parts(origin, turn)).expect("a rigid placement"),
    )
}

/// The square of side 2 on `plane`'s placement about its origin, facing along its normal where
/// `same_sense`.
fn square(plane: Placed<Surface>, same_sense: bool) -> Part {
    face_on_domain(
        plane,
        same_sense,
        [-1., -1., 1., 1.],
        golf_core::part::BASE_TOLERANCE,
    )
    .expect("a square is a sheet")
    .0
}

/// The six faces of the box of side 2 about the origin, each in a part of its own, facing out
/// where `out`, each moved by `shift` times a different direction whose components are -1, 0 or
/// 1.
fn box_faces(out: bool, shift: f64) -> Vec<Part> {
    let sides = [
        (Rotation3::IDENTITY, Vector3::Z),
        (Rotation3::from_rotation_x(PI), -Vector3::Z),
        (Rotation3::from_rotation_y(FRAC_PI_2), Vector3::X),
        (Rotation3::from_rotation_y(-FRAC_PI_2), -Vector3::X),
        (Rotation3::from_rotation_x(-FRAC_PI_2), Vector3::Y),
        (Rotation3::from_rotation_x(FRAC_PI_2), -Vector3::Y),
    ];
    let moves = [
        Vector3::new(1., 0., 1.),
        Vector3::new(-1., 1., 0.),
        Vector3::new(0., -1., 1.),
        Vector3::new(1., 1., -1.),
        Vector3::new(-1., 0., -1.),
        Vector3::new(0., 1., 1.),
    ];
    sides
        .into_iter()
        .zip(moves)
        .map(|((turn, normal), by)| square(plane(turn, normal + by * shift), out))
        .collect()
}

fn faces_of(parts: &[Part]) -> Vec<(&Part, FaceKey)> {
    parts
        .iter()
        .flat_map(|part| part.faces().map(move |(face, _)| (part, face)))
        .collect()
}

/// Two unit squares on the plane z = 0, side by side along x with `gap` between them, the second
/// facing down where `flipped`.
fn two_patches(gap: f64, flipped: bool) -> Vec<Part> {
    let flat = |x: f64, same_sense: bool| {
        let surface = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
        face_on_domain(
            surface,
            same_sense,
            [x, 0., x + 1., 1.],
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("a square is a sheet")
        .0
    };
    vec![flat(0., true), flat(1. + gap, !flipped)]
}

/// The number of edges that two faces use.
fn inner_edges(part: &Part) -> usize {
    part.edges()
        .filter(|&(edge, _)| part.edge_faces(edge).is_ok_and(|faces| faces.len() == 2))
        .count()
}

fn counts(part: &Part) -> [usize; 5] {
    [
        part.bodies().count(),
        part.sheets().count(),
        part.faces().count(),
        part.edges().count(),
        part.vertices().count(),
    ]
}

#[test]
fn the_faces_of_a_box_moved_within_the_tolerance_sew_into_a_solid_of_its_volume() -> Result {
    let faces = box_faces(true, SHIFT);
    let (part, record) = sew_solid(&faces_of(&faces), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [1, 0, 6, 12, 8]);
    // Each face is at most `SHIFT * √3` from where the box's would be, so the volume is within
    // that times the box's area of the box's.
    let volume = part.mass_properties()?.volume;
    let bound = 24. * SHIFT * 3_f64.sqrt();
    assert!((volume - 8.).abs() <= bound, "{volume} is not 8");
    let merged = record
        .tolerances
        .iter()
        .filter(|event| event.reason == Some(Reason::Merge))
        .count();
    // Each edge and each vertex joins faces moved different ways, so each is raised once.
    assert_eq!(merged, 12 + 8);
    // An edge's tolerance is the largest gap it closed, which is at most the sewing tolerance.
    for (edge, record) in part.edges() {
        assert!(
            record.tolerance() <= TOLERANCE,
            "edge {edge:?} has tolerance {}",
            record.tolerance()
        );
    }
    Ok(())
}

#[test]
fn the_faces_of_a_box_sew_into_one_closed_sheet() -> Result {
    let faces = box_faces(true, 0.);
    let (part, _) = sew(&faces_of(&faces), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 6, 12, 8]);
    let (_, sheet) = part.sheets().next().expect("one sheet");
    assert!(part.shell_record(sheet.shell)?.closed_by_face_uses());
    assert_eq!(part.shell_faces_out(sheet.shell)?, Some(true));
    Ok(())
}

#[test]
fn two_patches_with_a_gap_within_the_tolerance_sew_into_one_sheet_with_one_inner_edge() -> Result {
    let patches = two_patches(TOLERANCE / 2., false);
    let (part, _) = sew(&faces_of(&patches), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
    assert_eq!(inner_edges(&part), 1);
    Ok(())
}

#[test]
fn faces_given_facing_opposite_ways_come_out_facing_one_way() -> Result {
    let patches = two_patches(0., true);
    let (part, _) = sew(&faces_of(&patches), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
    let senses = part
        .faces()
        .map(|(_, face)| face.same_sense())
        .collect::<Vec<_>>();
    // Both faces are on planes with the same normal, so they face one way where their senses
    // agree; the first face keeps its sense.
    assert_eq!(senses, [true, true]);
    Ok(())
}

#[test]
fn a_box_given_inside_out_comes_out_facing_out() -> Result {
    let faces = box_faces(false, 0.);
    let (part, _) = sew_solid(&faces_of(&faces), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [1, 0, 6, 12, 8]);
    let (_, body) = part.bodies().next().expect("one body");
    assert_eq!(part.shell_faces_out(body.bounding)?, Some(true));
    Ok(())
}

#[test]
fn a_gap_past_the_tolerance_leaves_two_sheets() -> Result {
    let patches = two_patches(2. * TOLERANCE, false);
    let (part, _) = sew(&faces_of(&patches), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 2, 2, 8, 8]);
    assert_eq!(inner_edges(&part), 0);
    Ok(())
}

#[test]
fn three_faces_on_one_edge_are_refused() {
    let mut parts = two_patches(0., false);
    // A square on the plane x = 1, from z = 0 to 1, along the patches' shared edge.
    parts.push(
        face_on_domain(
            plane(Rotation3::from_rotation_y(FRAC_PI_2), Vector3::X),
            true,
            [-1., 0., 0., 1.],
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("a square is a sheet")
        .0,
    );
    assert_eq!(
        sew(&faces_of(&parts), TOLERANCE).map(|_| ()),
        Err(OpError::Invalid(
            "more than two faces meet at an edge after sewing"
        ))
    );
}

#[test]
fn a_tolerance_that_is_not_positive_and_finite_is_refused() {
    let patches = two_patches(0., false);
    for tolerance in [0., -1., f64::NAN, f64::INFINITY] {
        assert!(matches!(
            sew(&faces_of(&patches), tolerance).map(|_| ()),
            Err(OpError::Tolerance(golf_spaces::ToleranceError(t))) if t.to_bits() == tolerance.to_bits()
        ));
    }
    let sewn = sew(&faces_of(&patches), golf_spaces::Tolerance::Default)
        .expect("golf picks a tolerance")
        .0;
    let given = sew(&faces_of(&patches), TOLERANCE)
        .expect("the patches sew")
        .0;
    assert_eq!(
        (sewn.faces().count(), sewn.edges().count()),
        (given.faces().count(), given.edges().count())
    );
}

#[test]
fn sewing_an_open_set_into_a_solid_gives_it_back_as_a_sheet() {
    let patches = two_patches(0., false);
    let Err(OpError::Opened(opened)) = sew_solid(&faces_of(&patches), TOLERANCE) else {
        panic!("an open set of faces does not make a solid");
    };
    assert_eq!(opened.sheets.len(), 1);
    assert_eq!(counts(&opened.part), [0, 1, 2, 7, 6]);
    assert_eq!(opened.part.validate(), Vec::<Issue>::new());
}

#[test]
fn a_closed_sheet_becomes_a_solid() -> Result {
    let faces = box_faces(true, 0.);
    let (mut part, _) = sew(&faces_of(&faces), TOLERANCE)?;
    let (sheet, _) = part.sheets().next().expect("one sheet");
    let before = part.faces().map(|(face, _)| face).collect::<Vec<_>>();
    let (body, _) = into_solid(&mut part, sheet, TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [1, 0, 6, 12, 8]);
    assert!(part.body(body).is_ok());
    // A sheet with no free edge keeps its faces.
    assert_eq!(
        part.faces().map(|(face, _)| face).collect::<Vec<_>>(),
        before
    );
    Ok(())
}

#[test]
fn an_open_sheet_comes_back_unchanged_in_the_error() -> Result {
    let patches = two_patches(0., false);
    let (mut part, _) = sew(&faces_of(&patches), TOLERANCE)?;
    let key = part.key();
    let (sheet, _) = part.sheets().next().expect("one sheet");
    let opened = match into_solid(&mut part, sheet, TOLERANCE) {
        Err(OpError::Opened(opened)) => opened,
        other => panic!("an open sheet does not make a solid: {other:?}"),
    };
    assert_eq!(part.key(), key);
    assert_eq!(opened.sheets, [sheet]);
    assert_eq!(counts(&opened.part), [0, 1, 2, 7, 6]);
    assert_eq!(
        opened
            .part
            .faces()
            .map(|(face, _)| face)
            .collect::<Vec<_>>(),
        part.faces().map(|(face, _)| face).collect::<Vec<_>>()
    );
    assert_eq!(
        (
            opened.record.made.len(),
            opened.record.changed.len(),
            opened.record.removed.len()
        ),
        (0, 0, 0)
    );
    Ok(())
}

#[test]
fn the_same_inputs_give_the_same_keys_and_record_on_every_run() -> Result {
    let run = || -> std::result::Result<(Part, OperationRecord), OpError> {
        let faces = box_faces(true, SHIFT);
        sew_solid(&faces_of(&faces), TOLERANCE)
    };
    let keys = |(part, record): &(Part, OperationRecord)| {
        (
            part.vertices().map(|(k, _)| k).collect::<Vec<_>>(),
            part.edges()
                .map(|(k, edge)| (k, edge.tolerance()))
                .collect::<Vec<_>>(),
            part.faces().map(|(k, _)| k).collect::<Vec<_>>(),
            part.bodies().map(|(k, _)| k).collect::<Vec<_>>(),
            record.made.clone(),
        )
    };
    assert_eq!(keys(&run()?), keys(&run()?));
    Ok(())
}

#[test]
fn a_sheet_whose_free_edges_sew_but_do_not_close_comes_back_unchanged() -> Result {
    // A cylinder's side, short of a whole turn by a gap of half the tolerance between its two
    // straight edges: they sew into one, and the tube left is open at both ends.
    let radius = 1.;
    let short = TOLERANCE / 2. / radius;
    let surface = Placed::new(
        Surface::Cylinder(Cylinder::new(radius).expect("a positive radius")),
        Rigid::IDENTITY,
    );
    let (mut part, _) = face_on_domain(
        surface,
        true,
        [0., 0., 2. * PI - short, 1.],
        golf_core::part::BASE_TOLERANCE,
    )?;
    let (sheet, _) = part.sheets().next().expect("one sheet");
    let faces = part.faces().map(|(face, _)| face).collect::<Vec<_>>();
    let opened = match into_solid(&mut part, sheet, TOLERANCE) {
        Err(OpError::Opened(opened)) => opened,
        other => panic!("an open tube does not make a solid: {other:?}"),
    };
    assert_eq!(opened.sheets, [sheet]);
    assert_eq!(counts(&opened.part), [0, 1, 1, 4, 4]);
    assert_eq!(
        opened
            .part
            .faces()
            .map(|(face, _)| face)
            .collect::<Vec<_>>(),
        faces
    );
    assert_eq!(counts(&part), [0, 1, 1, 4, 4]);
    Ok(())
}

/// The unit square from `x` to `x + 1` on the plane z = 0 as a bilinear NURBS, its face over the
/// whole of the surface's parameters.
fn nurbs_patch(x: f64) -> Part {
    let knots =
        || golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("a line");
    let points = [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
        .map(|(u, v)| Point3::new(x + u, v, 0.))
        .to_vec();
    let nurbs =
        golf_core::nurbs::SplineSurface::new(knots(), knots(), points, None).expect("a valid net");
    let surface = Placed::new(Surface::Nurbs(NurbsSurface::new(nurbs)), Rigid::IDENTITY);
    face_on_domain(
        surface,
        true,
        [0., 0., 1., 1.],
        golf_core::part::BASE_TOLERANCE,
    )
    .expect("a square is a sheet")
    .0
}

#[test]
fn two_nurbs_patches_whose_edges_are_on_their_surfaces_sew_along_their_shared_edge() -> Result {
    let patches = vec![nurbs_patch(0.), nurbs_patch(1.)];
    let (part, _) = sew(&faces_of(&patches), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
    assert_eq!(inner_edges(&part), 1);
    Ok(())
}

#[test]
fn a_tolerance_as_long_as_a_face_s_sides_keeps_each_face_s_corners_apart() -> Result {
    let faces = box_faces(true, 0.);
    let (part, _) = sew_solid(&faces_of(&faces), 2.)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [1, 0, 6, 12, 8]);
    Ok(())
}

/// A part of one face: the square `[u0, v0, u1, v1]` on the plane z = 0, its edges at `tolerance`.
fn flat(domain: [f64; 4], tolerance: f64) -> Part {
    let surface = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
    face_on_domain(surface, true, domain, tolerance)
        .expect("a square is a sheet")
        .0
}

#[test]
fn ends_that_join_one_by_one_stay_within_the_tolerance_of_their_vertex() -> Result {
    // Three faces with a corner each on the x axis, at 0, 0.9 and 1.8 times the tolerance: each
    // corner is within the tolerance of the next, but the first and last are not.
    let step = 0.9 * TOLERANCE;
    let parts = vec![
        flat([-1., -1., 0., 0.], golf_core::part::BASE_TOLERANCE),
        flat([step, 0., 1. + step, 1.], golf_core::part::BASE_TOLERANCE),
        // On the plane x = 1.8 t, from y = -1 to 0 and z = 0 to 1, with its corner on the x axis.
        face_on_domain(
            plane(
                Rotation3::from_rotation_y(FRAC_PI_2),
                Vector3::new(2. * step, 0., 0.),
            ),
            true,
            [-1., -1., 0., 0.],
            golf_core::part::BASE_TOLERANCE,
        )?
        .0,
    ];
    let (part, _) = sew(&faces_of(&parts), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // Two of the corners join; the third stays a vertex of its own, and its face a sheet.
    assert_eq!(counts(&part), [0, 2, 3, 12, 11]);
    for (vertex, record) in part.vertices() {
        assert!(
            record.tolerance() <= TOLERANCE,
            "vertex {vertex:?} has tolerance {}",
            record.tolerance()
        );
    }
    Ok(())
}

/// The cubic Bézier pcurve from `(1, 0)` to `(0, 0)` with control points `(2/3, -a)` and
/// `(1/3, a)`: it crosses the line between its ends at its middle, and is furthest from it,
/// `a / (2√3)`, between.
fn s_curve(a: f64) -> Arc<Pcurve> {
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false)
        .expect("a cubic span");
    let points = vec![
        Vector2::new(1., 0.),
        Vector2::new(2. / 3., -a),
        Vector2::new(1. / 3., a),
        Vector2::new(0., 0.),
    ];
    let nurbs = golf_core::nurbs::Spline::new(knots, points, None).expect("a valid net");
    Arc::new(Pcurve::new(
        Curve::Nurbs(NurbsCurve::new(nurbs).expect("knots from zero")),
        Rigid::IDENTITY,
    ))
}

/// The line pcurve from `from` to `to`.
fn segment(from: (f64, f64), to: (f64, f64)) -> Arc<Pcurve> {
    let (line, placement) = Line::between(&Point2::new(from.0, from.1), &Point2::new(to.0, to.1))
        .expect("distinct ends");
    Arc::new(Pcurve::new(
        Curve::Line(line),
        Rigid::new(placement).expect("a finite placement"),
    ))
}

/// The error that refuses a face of `part` narrower than the sewing tolerance.
fn narrower(part: &Part) -> OpError {
    OpError::Context {
        part: part.key(),
        source: Box::new(OpError::Invalid(
            "a face narrower than the sewing tolerance",
        )),
    }
}

/// A unit square, a strip 0.07 × [`TOLERANCE`] wide on its top side and a unit square on the
/// strip. The lower square's top side is bowed up by twice the strip's width: sewn at
/// [`TOLERANCE`], it merges with the strip's bottom side, and runs past the strip's top side.
fn narrow_strip() -> Vec<Part> {
    let width = 0.07 * TOLERANCE;
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
        .expect("a quadratic span");
    let points = vec![
        Vector2::new(1., 1.),
        Vector2::new(0.5, 1. + 4. * width),
        Vector2::new(0., 1.),
    ];
    let bowed = Arc::new(Pcurve::new(
        Curve::Nurbs(
            NurbsCurve::new(
                golf_core::nurbs::Spline::new(knots, points, None).expect("a valid net"),
            )
            .expect("knots from zero"),
        ),
        Rigid::IDENTITY,
    ));
    let sides = vec![
        segment((0., 0.), (1., 0.)),
        segment((1., 0.), (1., 1.)),
        bowed,
        segment((0., 1.), (0., 0.)),
    ];
    let surface = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
    vec![
        face_on_surface(surface, true, &[sides], golf_core::part::BASE_TOLERANCE)
            .expect("a bowed square is a sheet")
            .0,
        flat([0., 1., 1., 1. + width], golf_core::part::BASE_TOLERANCE),
        flat(
            [0., 1. + width, 1., 2. + width],
            golf_core::part::BASE_TOLERANCE,
        ),
    ]
}

#[test]
fn a_strip_narrower_than_the_tolerance_that_a_merged_edge_crosses_is_refused() {
    let parts = narrow_strip();
    assert_eq!(
        sew(&faces_of(&parts), TOLERANCE).map(|_| ()),
        Err(narrower(&parts[1]))
    );
}

#[test]
fn into_solid_refuses_a_sheet_whose_narrow_strip_its_sewing_folds() -> Result {
    // Sewn at a hundredth of the tolerance, the faces join only at the strip's corners and along
    // its top side, so the strip's bottom side and the bowed side stay free.
    let (mut part, _) = sew(&faces_of(&narrow_strip()), 0.01 * TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(part.sheets().count(), 1);
    let (sheet, _) = part.sheets().next().expect("one sheet");
    let key = part.key();
    assert_eq!(
        into_solid(&mut part, sheet, TOLERANCE).map(|_| ()),
        Err(narrower(&part))
    );
    assert_eq!(part.key(), key);
    Ok(())
}

#[test]
fn into_solid_leaves_out_a_free_side_shorter_than_the_tolerance_and_closes_the_box() -> Result {
    // The box of side 2 whose top has its corner at (1, 1) cut off by a side `short` long on each
    // axis, under half the tolerance. Sewn at a hundredth of the tolerance, the cut side and the
    // sides' edges at that corner stay free.
    let short = 0.4 * TOLERANCE;
    let corners = [
        (-1., -1.),
        (1., -1.),
        (1., 1. - short),
        (1. - short, 1.),
        (-1., 1.),
    ];
    let sides = (0..5)
        .map(|k| segment(corners[k], corners[(k + 1) % 5]))
        .collect();
    let mut faces = box_faces(true, 0.);
    faces[0] = face_on_surface(
        plane(Rotation3::IDENTITY, Vector3::Z),
        true,
        &[sides],
        golf_core::part::BASE_TOLERANCE,
    )?
    .0;
    let (mut part, _) = sew(&faces_of(&faces), 0.01 * TOLERANCE)?;
    assert_eq!(counts(&part), [0, 1, 6, 15, 10]);
    let (sheet, _) = part.sheets().next().expect("one sheet");
    let (body, _) = into_solid(&mut part, sheet, TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [1, 0, 6, 12, 8]);
    assert!(part.body(body).is_ok());
    // Every face keeps its own pcurves, and the gaps the left-out side leaves at the corner stay
    // open: the top lacks the cut-off corner, of area `short² / 2`, and the sides are whole. The
    // volume, measured over the faces about the box's centre, lacks a third of the top's missing
    // area times its height 1 above the centre.
    let mass = part.mass_properties()?;
    let expected = 8. - short * short / 6.;
    let bound = mass.volume_error + golf_spaces::rounding::of(8.);
    assert!(
        (mass.volume - expected).abs() <= bound,
        "{} is not {expected}",
        mass.volume
    );
    Ok(())
}

#[test]
fn into_solid_keeps_the_short_free_sides_of_a_strip_that_leaving_them_out_would_fold() -> Result {
    // A strip 1 long and under half the tolerance wide: leaving out its two short sides would join
    // its long sides' ends, and sewing would then merge its long sides across the strip.
    let mut part = flat(
        [0., 0., 1., 0.4 * TOLERANCE],
        golf_core::part::BASE_TOLERANCE,
    );
    let (sheet, _) = part.sheets().next().expect("one sheet");
    let opened = match into_solid(&mut part, sheet, TOLERANCE) {
        Err(OpError::Opened(opened)) => opened,
        other => panic!("the strip is an open sheet: {other:?}"),
    };
    assert_eq!(opened.part.validate(), Vec::<Issue>::new());
    // The strip keeps its four sides.
    assert_eq!(counts(&opened.part), [0, 1, 1, 4, 4]);
    Ok(())
}

#[test]
fn a_box_thinner_than_the_tolerance_whose_edges_meet_sews_into_a_solid() -> Result {
    // Four of its faces are 0.01 wide, a tenth of the tolerance, and their edges already meet.
    let (cuboid, _) = cuboid(0.01, 2., 3.)?;
    let faces = cuboid
        .faces()
        .map(|(face, _)| (&cuboid, face))
        .collect::<Vec<_>>();
    let (part, _) = sew_solid(&faces, 0.1)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [1, 0, 6, 12, 8]);
    Ok(())
}

#[test]
fn a_face_with_one_edge_shorter_than_the_tolerance_sews() -> Result {
    // The quadrilateral (0, 0), (1, 0), (1, s), (0, 1), with s half the tolerance, beside the unit
    // square to its left.
    let short = 0.5 * TOLERANCE;
    let corners = [(0., 0.), (1., 0.), (1., short), (0., 1.)];
    let sides = (0..4)
        .map(|k| segment(corners[k], corners[(k + 1) % 4]))
        .collect();
    let surface = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
    let parts = vec![
        flat([-1., 0., 0., 1.], golf_core::part::BASE_TOLERANCE),
        face_on_surface(surface, true, &[sides], golf_core::part::BASE_TOLERANCE)?.0,
    ];
    let (part, _) = sew(&faces_of(&parts), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // The faces share their edge on x = 0, and the short edge keeps its two ends.
    assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
    Ok(())
}

#[test]
fn an_edge_that_meets_another_at_its_ends_and_middle_but_strays_between_does_not_merge() -> Result {
    // Below the x axis, a unit square whose top side is an S-curve that strays ten times the
    // tolerance from the axis; above it, a unit square whose bottom side is the axis.
    let a = 20. * 3_f64.sqrt() * TOLERANCE;
    let plane = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
    let below = vec![
        segment((0., 0.), (0., -1.)),
        segment((0., -1.), (1., -1.)),
        segment((1., -1.), (1., 0.)),
        s_curve(a),
    ];
    let parts = vec![
        face_on_surface(plane, true, &[below], golf_core::part::BASE_TOLERANCE)?.0,
        flat([0., 0., 1., 1.], golf_core::part::BASE_TOLERANCE),
    ];
    let (part, _) = sew(&faces_of(&parts), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // The faces share their corners on the axis, and so one sheet, but not the edge between them.
    assert_eq!(counts(&part), [0, 1, 2, 8, 6]);
    assert_eq!(inner_edges(&part), 0);
    Ok(())
}

#[test]
fn edges_and_vertices_start_at_the_tolerance_of_the_edges_they_join() -> Result {
    // Two unit squares side by side, the first's edges at ten times the tolerance of the second's.
    const LOOSE: f64 = 10. * golf_core::part::BASE_TOLERANCE;
    let parts = vec![
        flat([0., 0., 1., 1.], LOOSE),
        flat([1., 0., 2., 1.], golf_core::part::BASE_TOLERANCE),
    ];
    let (part, record) = sew(&faces_of(&parts), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
    // The faces meet exactly, so no gap raises a tolerance.
    assert_eq!(record.tolerances.len(), 0, "{:?}", record.tolerances);
    let mut edges = part
        .edges()
        .map(|(_, edge)| {
            let [a, b] = edge.ends();
            let x = (part.vertex(a)?.point_local().x + part.vertex(b)?.point_local().x) / 2.;
            Ok((x, edge.tolerance()))
        })
        .collect::<std::result::Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    edges.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Each edge has the tolerance of its face's edges, and the shared edge the larger.
    let base = golf_core::part::BASE_TOLERANCE;
    let expected = [
        (0., LOOSE),
        (0.5, LOOSE),
        (0.5, LOOSE),
        (1., LOOSE),
        (1.5, base),
        (1.5, base),
        (2., base),
    ];
    assert_eq!(edges, expected);
    let mut vertices = part
        .vertices()
        .map(|(_, vertex)| (vertex.point_local().x, vertex.tolerance()))
        .collect::<Vec<_>>();
    vertices.sort_by(|a, b| a.0.total_cmp(&b.0));
    let expected = [
        (0., LOOSE),
        (0., LOOSE),
        (1., LOOSE),
        (1., LOOSE),
        (2., base),
        (2., base),
    ];
    assert_eq!(vertices, expected);
    Ok(())
}

/// A part of one face: the triangle with corners `p`, facing along `(p1 - p0) × (p2 - p0)`.
fn triangle(p: [Point3; 3]) -> Part {
    let x = (p[1] - p[0]).normalize();
    let z = x.cross(p[2] - p[0]).normalize();
    let y = z.cross(x);
    let turn = Rotation3::from_mat3(&golf_spaces::Matrix3::from_cols(x, y, z));
    let surface = Placed::new(
        Surface::Plane(Plane),
        Rigid::new(Isometry3::from_parts(p[0] - Point3::ZERO, turn)).expect("a rigid placement"),
    );
    let corners = p.map(|q| ((q - p[0]).dot(x), (q - p[0]).dot(y)));
    let sides = (0..3)
        .map(|k| segment(corners[k], corners[(k + 1) % 3]))
        .collect();
    face_on_surface(surface, true, &[sides], golf_core::part::BASE_TOLERANCE)
        .expect("a triangle is a sheet")
        .0
}

#[test]
fn a_moebius_band_is_refused() {
    // Five points round a circle, up and down in turn, and the triangle of each three in a row:
    // each triangle meets the next along one side, and the band they make has one side.
    let points = (0..5)
        .map(|k| {
            let angle = 2. * PI * f64::from(k) / 5.;
            let z = if k % 2 == 0 { 0.5 } else { -0.5 };
            Point3::new(angle.cos(), angle.sin(), z)
        })
        .collect::<Vec<_>>();
    let parts = (0..5)
        .map(|k| triangle([0, 1, 2].map(|j| points[(k + j) % 5])))
        .collect::<Vec<_>>();
    assert_eq!(
        sew(&faces_of(&parts), TOLERANCE).map(|_| ()),
        Err(OpError::Invalid("the faces cannot all face one way"))
    );
}

/// The surface z = x y over the unit square, as a bilinear NURBS.
fn saddle() -> Placed<Surface> {
    let knots =
        || golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("a line");
    let points = [(0., 0., 0.), (0., 1., 0.), (1., 0., 0.), (1., 1., 1.)]
        .map(|(x, y, z)| Point3::new(x, y, z))
        .to_vec();
    let nurbs =
        golf_core::nurbs::SplineSurface::new(knots(), knots(), points, None).expect("a valid net");
    Placed::new(Surface::Nurbs(NurbsSurface::new(nurbs)), Rigid::IDENTITY)
}

#[test]
fn a_face_along_a_curve_built_on_another_surface_gets_a_pcurve_fitted_to_it() -> Result {
    // The two halves of a saddle either side of its diagonal, each a face of its own. The diagonal
    // edge is built on the first face's surface, so the second face's pcurve along it is fitted.
    let below = vec![
        segment((0., 0.), (1., 0.)),
        segment((1., 0.), (1., 1.)),
        segment((1., 1.), (0., 0.)),
    ];
    let above = vec![
        segment((0., 0.), (1., 1.)),
        segment((1., 1.), (0., 1.)),
        segment((0., 1.), (0., 0.)),
    ];
    let parts = vec![
        face_on_surface(saddle(), true, &[below], golf_core::part::BASE_TOLERANCE)?.0,
        face_on_surface(saddle(), true, &[above], golf_core::part::BASE_TOLERANCE)?.0,
    ];
    let (part, _) = sew(&faces_of(&parts), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 5, 4]);
    assert_eq!(inner_edges(&part), 1);
    let pcurves = part
        .faces()
        .flat_map(|(face, _)| {
            part.face_record(face)
                .expect("a face of the part")
                .loops()
                .iter()
                .flatten()
                .map(|c| c.pcurve.is_some())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(pcurves, [true; 6]);
    Ok(())
}

#[test]
fn a_gap_just_within_the_tolerance_closes_and_one_just_past_it_does_not() -> Result {
    let within = two_patches(0.99 * TOLERANCE, false);
    let (part, _) = sew(&faces_of(&within), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
    let past = two_patches(1.01 * TOLERANCE, false);
    let (part, _) = sew(&faces_of(&past), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 2, 2, 8, 8]);
    Ok(())
}

#[test]
fn the_faces_of_a_box_far_from_the_origin_sew_into_a_solid() -> Result {
    const FAR: f64 = 1e6;
    let mut faces = box_faces(true, SHIFT);
    for part in &mut faces {
        let (sheet, _) = part.sheets().next().expect("one sheet");
        part.edit(|op| {
            op.move_owner_by(
                golf_core::part::Owner::Sheet(sheet),
                &Isometry3::translation(FAR, FAR, FAR),
            )
        })?;
    }
    let (part, _) = sew_solid(&faces_of(&faces), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [1, 0, 6, 12, 8]);
    Ok(())
}

#[test]
fn a_face_is_sewn_where_its_sheet_s_placement_puts_it() -> Result {
    // Two unit squares in one place, the second's sheet placed one along x: they sew side by side.
    let mut parts = vec![
        flat([0., 0., 1., 1.], golf_core::part::BASE_TOLERANCE),
        flat([0., 0., 1., 1.], golf_core::part::BASE_TOLERANCE),
    ];
    let (sheet, _) = parts[1].sheets().next().expect("one sheet");
    parts[1].edit(|op| {
        op.move_owner_by(
            golf_core::part::Owner::Sheet(sheet),
            &Isometry3::translation(1., 0., 0.),
        )
    })?;
    let (part, _) = sew(&faces_of(&parts), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
    assert_eq!(inner_edges(&part), 1);
    let mut xs = part
        .vertices()
        .map(|(_, vertex)| vertex.point_local().x)
        .collect::<Vec<_>>();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs, [0., 0., 1., 1., 2., 2.]);
    Ok(())
}
#[test]
fn vertices_in_a_saturated_grid_cell_sew() -> Result {
    for far in [-1e12, 1e12] {
        let mut faces = box_faces(true, 0.);
        for part in &mut faces {
            let (sheet, _) = part.sheets().next().expect("one sheet");
            part.edit(|op| {
                op.move_owner_by(
                    golf_core::part::Owner::Sheet(sheet),
                    &Isometry3::translation(far, far, far),
                )
            })?;
        }
        let (part, _) = sew_solid(&faces_of(&faces), golf_core::part::BASE_TOLERANCE)?;
        assert_eq!(part.validate(), Vec::<Issue>::new());
        assert_eq!(counts(&part), [1, 0, 6, 12, 8]);
    }
    Ok(())
}

#[test]
fn closing_free_edges_preserves_the_sheet_frame() -> Result {
    let mut faces = box_faces(true, 0.);
    faces[0] = face_on_domain(
        plane(Rotation3::IDENTITY, Vector3::Z),
        true,
        [-1., -1., 1., 0.9999],
        golf_core::part::BASE_TOLERANCE,
    )?
    .0;
    let (mut part, _) = sew(&faces_of(&faces), golf_core::part::BASE_TOLERANCE)?;
    part.edit(|op| {
        op.move_by(&Isometry3::from_parts(
            Vector3::new(10., 2., 3.),
            Rotation3::from_rotation_z(0.7),
        ))
    })?;
    let sheet = part.sheets().next().expect("sewn sheet").0;
    let before = part.owner_placement(golf_core::part::Owner::Sheet(sheet))?;
    let (body, _) = into_solid(&mut part, sheet, TOLERANCE)?;
    assert_eq!(
        part.owner_placement(golf_core::part::Owner::Body(body))?,
        before
    );
    Ok(())
}

#[test]
fn a_spline_lobe_between_samples_keeps_the_edges_separate() -> Result {
    // Below the x axis, a unit square whose top side is an S-curve that strays ten times the
    // tolerance from the axis; above it, a unit square whose bottom side is the axis.
    let a = 20. * 3_f64.sqrt() * 1e-5;
    let plane = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
    let below = vec![
        segment((0., 0.), (0., -1.)),
        segment((0., -1.), (1., -1.)),
        segment((1., -1.), (1., 0.)),
        s_curve(a),
    ];
    let parts = vec![
        face_on_surface(plane, true, &[below], golf_core::part::BASE_TOLERANCE)?.0,
        flat([0., 0., 1., 1.], golf_core::part::BASE_TOLERANCE),
    ];
    let (part, _) = sew(&faces_of(&parts), 1e-5)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // The faces share their corners on the axis, and so one sheet, but not the edge between them.
    assert_eq!(counts(&part), [0, 1, 2, 8, 6]);
    assert_eq!(inner_edges(&part), 0);
    Ok(())
}

fn nonuniform_straight_cubic() -> Arc<Pcurve> {
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false)
        .expect("a cubic span");
    let points = vec![
        Vector2::new(1., 0.),
        Vector2::new(0.9, 0.),
        Vector2::new(0.8, 0.),
        Vector2::new(0., 0.),
    ];
    let nurbs = golf_core::nurbs::Spline::new(knots, points, None).expect("a valid net");
    Arc::new(Pcurve::new(
        Curve::Nurbs(NurbsCurve::new(nurbs).expect("knots from zero")),
        Rigid::IDENTITY,
    ))
}
#[test]
fn a_straight_cubic_sews_to_a_line_with_different_parameter_speed() -> Result {
    let plane = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
    let below = vec![
        segment((0., 0.), (0., -1.)),
        segment((0., -1.), (1., -1.)),
        segment((1., -1.), (1., 0.)),
        nonuniform_straight_cubic(),
    ];
    let mut parts = vec![
        face_on_surface(plane, true, &[below], golf_core::part::BASE_TOLERANCE)?.0,
        flat([0., 0., 1., 1.], golf_core::part::BASE_TOLERANCE),
    ];
    for _ in 0..2 {
        let (part, _) = sew(&faces_of(&parts), TOLERANCE)?;
        assert_eq!(part.validate(), Vec::<Issue>::new());
        assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
        assert_eq!(inner_edges(&part), 1);
        parts.reverse();
    }
    Ok(())
}

#[test]
fn separate_curved_spline_records_sew_in_either_order() -> Result {
    let curved = |reversed| {
        let mut points = vec![
            Vector2::new(0., 0.),
            Vector2::new(0.2, 0.4),
            Vector2::new(0.8, 0.4),
            Vector2::new(1., 0.),
        ];
        if reversed {
            points.reverse();
        }
        let spline = golf_core::nurbs::Spline::bezier(points).expect("a cubic");
        Arc::new(Pcurve::new(
            Curve::Nurbs(NurbsCurve::new(spline).expect("unit parameter interval")),
            Rigid::IDENTITY,
        ))
    };
    let loops = [
        vec![
            curved(false),
            segment((1., 0.), (1., 1.)),
            segment((1., 1.), (0., 1.)),
            segment((0., 1.), (0., 0.)),
        ],
        vec![
            segment((0., 0.), (0., -1.)),
            segment((0., -1.), (1., -1.)),
            segment((1., -1.), (1., 0.)),
            curved(true),
        ],
    ];
    let mut parts = Vec::new();
    for boundary in loops {
        parts.push(
            face_on_surface(
                Placed::new(Surface::Plane(Plane), Rigid::IDENTITY),
                true,
                &[boundary],
                golf_core::part::BASE_TOLERANCE,
            )?
            .0,
        );
    }
    for _ in 0..2 {
        let (part, _) = sew(&faces_of(&parts), 1e-5)?;
        assert_eq!(inner_edges(&part), 1);
        assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
        parts.reverse();
    }
    Ok(())
}

#[test]
fn biquadratic_patches_sew_along_their_curved_boundary() -> Result {
    let mut parts = Vec::new();
    for shift in [0., 1.] {
        let knots = golf_core::nurbs::KnotVector::bezier(2).expect("quadratic knots");
        let points = [0., 0.5, 1.]
            .into_iter()
            .flat_map(|x| {
                [(0., 0.), (0.5, 0.5), (1., 0.)].map(|(y, z)| Point3::new(x + shift, y, z))
            })
            .collect();
        let net = golf_core::nurbs::SplineSurface::new(knots.clone(), knots, points, None)
            .expect("a regular patch");
        let surface = Placed::new(Surface::Nurbs(NurbsSurface::new(net)), Rigid::IDENTITY);
        parts.push(
            face_on_domain(
                surface,
                true,
                [0., 0., 1., 1.],
                golf_core::part::BASE_TOLERANCE,
            )?
            .0,
        );
    }
    let (part, _) = sew(&faces_of(&parts), 1e-5)?;
    assert_eq!(inner_edges(&part), 1);
    assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
    Ok(())
}

/// The vertex of `part` at `point`, with the part's key.
fn vertex_at(part: &Part, point: Point3) -> (golf_core::part::PartKey, golf_core::part::VertexKey) {
    let (key, _) = part
        .vertices()
        .find(|(_, v)| v.point_local() == point)
        .expect("each corner of a square is a vertex");
    (part.key(), key)
}

/// The edge of `part` between `a` and `b`, with the part's key.
fn edge_between(
    part: &Part,
    a: Point3,
    b: Point3,
) -> (golf_core::part::PartKey, golf_core::part::EdgeKey) {
    let ends = [vertex_at(part, a).1, vertex_at(part, b).1];
    let (key, _) = part
        .edges()
        .find(|(_, e)| e.ends() == ends || e.ends() == [ends[1], ends[0]])
        .expect("each side of a square is an edge");
    (part.key(), key)
}

#[test]
fn with_no_vertex_listed_nothing_joins() -> Result {
    let patches = two_patches(0., false);
    let limits = SewLimits {
        vertices: Some(Vec::new()),
        edges: None,
    };
    let (part, _) = sew_limited(&faces_of(&patches), TOLERANCE, &limits)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 2, 2, 8, 8]);
    Ok(())
}

#[test]
fn a_vertex_listed_on_one_side_joins_only_its_own_corner() -> Result {
    let patches = two_patches(0., false);
    let limits = SewLimits {
        vertices: Some(vec![vertex_at(&patches[1], Point3::new(1., 0., 0.))]),
        edges: None,
    };
    let (part, _) = sew_limited(&faces_of(&patches), TOLERANCE, &limits)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // The faces meet at one vertex: one sheet, no edge joined.
    assert_eq!(counts(&part), [0, 1, 2, 8, 7]);
    assert_eq!(inner_edges(&part), 0);
    Ok(())
}

#[test]
fn with_no_edge_listed_the_corners_join_and_the_edges_stay_apart() -> Result {
    let patches = two_patches(0., false);
    let limits = SewLimits {
        vertices: None,
        edges: Some(Vec::new()),
    };
    let (part, _) = sew_limited(&faces_of(&patches), TOLERANCE, &limits)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 8, 6]);
    assert_eq!(inner_edges(&part), 0);
    Ok(())
}

#[test]
fn an_edge_listed_on_one_side_joins_the_edge_along_it() -> Result {
    let patches = two_patches(0., false);
    let (a, b) = (Point3::new(1., 0., 0.), Point3::new(1., 1., 0.));
    let limits = SewLimits {
        vertices: Some(vec![vertex_at(&patches[0], a), vertex_at(&patches[0], b)]),
        edges: Some(vec![edge_between(&patches[0], a, b)]),
    };
    let (part, _) = sew_limited(&faces_of(&patches), TOLERANCE, &limits)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 7, 6]);
    assert_eq!(inner_edges(&part), 1);
    Ok(())
}

#[test]
fn every_corner_that_joins_a_listed_one_joins_the_others_too() -> Result {
    // Four unit squares about the origin, with only one corner at the origin listed.
    let quarter = |x: f64, y: f64| {
        face_on_domain(
            Placed::new(Surface::Plane(Plane), Rigid::IDENTITY),
            true,
            [x, y, x + 1., y + 1.],
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("a square is a sheet")
        .0
    };
    let quarters = [
        quarter(-1., -1.),
        quarter(0., -1.),
        quarter(0., 0.),
        quarter(-1., 0.),
    ];
    let limits = SewLimits {
        vertices: Some(vec![vertex_at(&quarters[0], Point3::new(0., 0., 0.))]),
        edges: Some(Vec::new()),
    };
    let (part, _) = sew_limited(&faces_of(&quarters), TOLERANCE, &limits)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // One vertex at the origin; the other corners and every edge apart.
    assert_eq!(counts(&part), [0, 1, 4, 16, 13]);
    Ok(())
}

#[test]
fn sewing_limited_to_every_vertex_and_edge_is_sewing() -> Result {
    let patches = box_faces(true, SHIFT);
    let faces = faces_of(&patches);
    let every = SewLimits {
        vertices: Some(
            patches
                .iter()
                .flat_map(|p| p.vertices().map(move |(v, _)| (p.key(), v)))
                .collect(),
        ),
        edges: Some(
            patches
                .iter()
                .flat_map(|p| p.edges().map(move |(e, _)| (p.key(), e)))
                .collect(),
        ),
    };
    let keys = |part: &Part| {
        (
            part.vertices().map(|(k, _)| k).collect::<Vec<_>>(),
            part.edges().map(|(k, _)| k).collect::<Vec<_>>(),
            part.faces().map(|(k, _)| k).collect::<Vec<_>>(),
        )
    };
    let (limited, _) = sew_limited(&faces, TOLERANCE, &every)?;
    let (sewn, _) = sew(&faces, TOLERANCE)?;
    assert_eq!(counts(&limited), counts(&sewn));
    assert_eq!(keys(&limited), keys(&sewn));
    Ok(())
}

#[test]
fn faces_that_already_share_vertices_and_edges_keep_them_with_nothing_listed() -> Result {
    let (cuboid, _) = cuboid(1., 2., 3.)?;
    let faces = cuboid
        .faces()
        .map(|(face, _)| (&cuboid, face))
        .collect::<Vec<_>>();
    let none = SewLimits {
        vertices: Some(Vec::new()),
        edges: Some(Vec::new()),
    };
    let (part, _) = sew_limited(&faces, TOLERANCE, &none)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 6, 12, 8]);
    Ok(())
}

/// The rectangle `[0, 2] × [0, 1]`, and the unit square on its top edge's middle, `gap` above it.
fn t_junction(gap: f64) -> Vec<Part> {
    vec![
        flat([0., 0., 2., 1.], golf_core::part::BASE_TOLERANCE),
        flat(
            [0.5, 1. + gap, 1.5, 2. + gap],
            golf_core::part::BASE_TOLERANCE,
        ),
    ]
}

#[test]
fn a_face_whose_side_lies_inside_another_s_edge_sews_into_one_sheet_along_it() -> Result {
    for gap in [0., TOLERANCE / 2.] {
        let faces = t_junction(gap);
        let (part, _) = sew(&faces_of(&faces), TOLERANCE)?;
        assert_eq!(part.validate(), Vec::<Issue>::new());
        // The rectangle's top edge is split at the square's two corners.
        assert_eq!(counts(&part), [0, 1, 2, 9, 8]);
        assert_eq!(inner_edges(&part), 1);
        // Each face's boundary moves by at most the tolerance; the two boundaries are 10 long.
        let area = part.mass_properties()?.area;
        assert!((area - 3.).abs() <= 10. * TOLERANCE, "{area} is not 3");
    }
    Ok(())
}

#[test]
fn an_edge_is_split_at_a_vertex_only_where_it_may_join() -> Result {
    let faces = t_junction(0.);
    let [rectangle, square] = [&faces[0], &faces[1]];
    let top = edge_between(rectangle, Point3::new(0., 1., 0.), Point3::new(2., 1., 0.));
    let bottom = edge_between(square, Point3::new(0.5, 1., 0.), Point3::new(1.5, 1., 0.));
    let limited = |edges: Vec<_>| SewLimits {
        vertices: None,
        edges: Some(edges),
    };
    let (part, _) = sew_limited(&faces_of(&faces), TOLERANCE, &limited(vec![bottom]))?;
    assert_eq!(counts(&part), [0, 2, 2, 8, 8]);
    let (part, _) = sew_limited(&faces_of(&faces), TOLERANCE, &limited(vec![top]))?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&part), [0, 1, 2, 9, 8]);
    assert_eq!(inner_edges(&part), 1);
    Ok(())
}

#[test]
fn a_box_whose_top_is_two_halves_sews_into_a_solid_of_its_volume() -> Result {
    let mut faces = box_faces(true, 0.);
    let top = |domain| {
        face_on_domain(
            plane(Rotation3::IDENTITY, Vector3::Z),
            true,
            domain,
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("half the top is a sheet")
        .0
    };
    faces[0] = top([-1., -1., 0., 1.]);
    faces.push(top([0., -1., 1., 1.]));
    let (part, _) = sew_solid(&faces_of(&faces), TOLERANCE)?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // Two of the top's edges are split where the halves meet.
    assert_eq!(counts(&part), [1, 0, 7, 15, 10]);
    let mass = part.mass_properties()?;
    let bound = mass.volume_error + golf_spaces::rounding::of(8.);
    assert!(
        (mass.volume - 8.).abs() <= bound,
        "{} is not 8",
        mass.volume
    );
    Ok(())
}

/// Seven bilinear patches, each pulled up to a millimetre-scale gap from its neighbours, that make
/// a sheet with T-junctions along x = 1 and x = 2: on x = 1, faces 0 and 1 meet at y = 0.25 on the
/// left and faces 2 and 3 at y = 0.6 on the right.
fn t_junction_patches() -> Vec<Part> {
    let nets = [
        [
            [
                -0.0006582690435902024,
                -0.0007500407698075117,
                -0.2601657579849373,
            ],
            [
                -0.00038525589888602853,
                0.25053577635354707,
                -0.291872278693237,
            ],
            [
                0.9995760492580767,
                -0.0008242990714057954,
                -0.15690017092229758,
            ],
            [0.9996573481483599, 0.2496751215526657, -0.18980011720881304],
        ],
        [
            [
                -0.00042292352596412904,
                0.25074981067208235,
                -0.2931324666875919,
            ],
            [
                -0.00047736403441042306,
                1.000013946874089,
                -0.3889260536894881,
            ],
            [
                1.0004811963827602,
                0.24912361869128044,
                -0.18893876192869816,
            ],
            [1.0005235435087643, 1.0005373381874556, -0.28676082802245567],
        ],
        [
            [
                2.00087542324998,
                -0.00010399200340498348,
                0.05682447241490215,
            ],
            [2.0003416126337186, 0.6007593460995012, -0.02194618411759757],
            [
                0.9995088203047363,
                5.946944350613611e-05,
                -0.15565591608370571,
            ],
            [1.0008804330351662, 0.599628236176843, -0.23456408925422517],
        ],
        [
            [0.999967615100185, 0.5991788707770669, -0.23483958343954026],
            [0.9999115029146223, 0.9990953616209918, -0.2865165302752291],
            [1.9995897002642147, 0.599166586933372, -0.021022145410750637],
            [2.00005406697235, 0.9992049260023301, -0.07382636114724256],
        ],
        [
            [
                3.0008343824479895,
                -0.0005356541138875664,
                -0.29759549019645304,
            ],
            [2.9998137186728755, 0.250708864778409, -0.32943878863534],
            [
                1.9997642993130318,
                0.0003913997372383269,
                0.055462911347699186,
            ],
            [2.000654760834882, 0.2493680832601812, 0.024373452058767814],
        ],
        [
            [1.9995089798411376, 0.250818172893023, 0.024257912696039517],
            [
                2.0002022511622726,
                0.5005210950286069,
                -0.009264103471288785,
            ],
            [2.9996267381409742, 0.2508256615892196, -0.3305421249317707],
            [2.999620617490403, 0.5008048497190284, -0.3629691479421253],
        ],
        [
            [1.9993777916439404, 0.5006984627546042, -0.00808135180431593],
            [1.999238358633056, 0.9997660757778513, -0.07261796057941863],
            [
                2.9993599636771098,
                0.49933426213453624,
                -0.36212916758184155,
            ],
            [2.9997309167463255, 1.0008829840014473, -0.4269154922637216],
        ],
    ];
    let knots =
        || golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("a line");
    nets.into_iter()
        .map(|net| {
            let points = net.map(|[x, y, z]| Point3::new(x, y, z)).to_vec();
            let nurbs = golf_core::nurbs::SplineSurface::new(knots(), knots(), points, None)
                .expect("a valid net");
            let surface = Placed::new(Surface::Nurbs(NurbsSurface::new(nurbs)), Rigid::IDENTITY);
            face_on_domain(
                surface,
                true,
                [0., 0., 1., 1.],
                golf_core::part::BASE_TOLERANCE,
            )
            .expect("a bilinear patch is a sheet")
            .0
        })
        .collect()
}

#[test]
fn patches_with_t_junctions_sewn_far_past_their_gaps_leave_unsplit_an_edge_whose_split_folds_a_face()
-> Result {
    // 2^13 millionths: about 400 times the gaps. Splitting the left patch's side at the lower
    // right patch's corner lets that side, which runs past the upper right patch's corner, join
    // the upper right patch's side; its pcurve then runs back along that patch's top side.
    let tolerance = 1e-6 * 8192.;
    let faces = t_junction_patches();
    let opened = match sew_solid(&faces_of(&faces), tolerance) {
        Err(OpError::Opened(opened)) => opened,
        other => panic!("the patches are an open sheet: {:?}", other.map(|_| ())),
    };
    assert_eq!(opened.part.validate(), Vec::<Issue>::new());
    assert_eq!(counts(&opened.part), [0, 1, 7, 24, 16]);
    assert_eq!(inner_edges(&opened.part), 7);
    // The patches joined only at their corners make one sheet, which `into_solid` sews as
    // `sew_solid` does.
    let corners_only = SewLimits {
        vertices: None,
        edges: Some(Vec::new()),
    };
    let (mut part, _) = sew_limited(&faces_of(&faces), tolerance, &corners_only)?;
    assert_eq!(counts(&part), [0, 1, 7, 28, 16]);
    let (sheet, _) = part.sheets().next().expect("one sheet");
    match into_solid(&mut part, sheet, tolerance) {
        Err(OpError::Opened(_)) => {}
        other => panic!("the sheet is open: {:?}", other.map(|_| ())),
    }
    Ok(())
}
