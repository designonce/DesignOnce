/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Whole parts built through the modelling API as an agent builds them: from sketches, primitives
//! and patterns, selecting faces and edges, looking entities up again by id, measuring, meshing
//! and writing STEP, against build123d's results on OCCT.

use golf_modelling_api::Axis;
use golf_modelling_api::Filter;
use golf_modelling_api::Location;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Result;
use golf_modelling_api::Sketch;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::Vector3;
use golf_modelling_api::export_step;
use golf_modelling_api::import_step;

/// How near, relative to build123d's, a volume or area must be.
const RELATIVE: f64 = 1e-9;
/// How far a centre may be from build123d's, in millimetres.
const CENTRE: f64 = 1e-8;
/// The mesh's chord tolerance, in millimetres, and its angle, in degrees.
const CHORD: f64 = 0.05;
const ANGLE: f64 = 17.;
/// How far past the chord a mesh's deviation may be: its boundary points lie off the faces by up
/// to the edges' tolerance, the kernel's base tolerance on these parts.
const OFF_FACES: f64 = golf_core::part::BASE_TOLERANCE;

fn near(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= RELATIVE * expected.abs()
}

/// A side profile drawn on the YZ plane and extruded 80 mm along x.
fn profile(points: &[(f64, f64)]) -> Result<Part> {
    let corners = points
        .iter()
        .map(|&(y, z)| Point2::new(y, z))
        .collect::<Vec<_>>();
    Sketch::polygon(&corners)?
        .placed_on(&Plane::YZ)
        .expect("finite plane placement")
        .extrude_along(Vector3::X, 80.)
}

fn phone_stand() -> Result<Part> {
    let mut base = profile(&[
        (0., 0.),
        (50., 0.),
        (50., 5.),
        (4., 5.),
        (4., 10.),
        (0., 10.),
    ])?;
    let backrest = profile(&[(14., 5.), (41.5, 52.6), (45.83, 50.1), (19.79, 5.)])?;
    let strut = profile(&[(44., 5.), (50., 5.), (36.1, 35.), (33.2, 30.)])?;
    base.fuse(&backrest)?;
    base.fuse(&strut)?;
    Ok(base)
}

#[test]
fn a_phone_stand_of_three_extruded_profiles_matches_build123d() {
    // build123d 0.13 on OCCT, from the same profiles.
    const VOLUME: f64 = 54889.984219940976;
    const AREA: f64 = 23176.803727127764;
    const CENTRE_OF_MASS: [f64; 3] = [40., 29.893004140569904, 16.012235320422477];
    let stand = phone_stand().expect("the stand builds");
    assert!(stand.is_valid(), "{:?}", stand.validate());
    let volume = stand.volume().expect("a volume");
    assert!(near(volume, VOLUME), "{volume} mm³, expected {VOLUME}");
    let area = stand.area().expect("an area");
    assert!(near(area, AREA), "{area} mm², expected {AREA}");
    let centre = stand.centre().expect("a centre");
    assert!(
        (centre - Point3::from(CENTRE_OF_MASS)).length() <= CENTRE,
        "{centre:?}"
    );
    assert_eq!(stand.faces().len(), 15);
    let mesh = stand.mesh(CHORD, ANGLE).expect("a mesh");
    assert!(
        mesh.deviation.is_some_and(|d| d <= CHORD + OFF_FACES),
        "{:?}",
        mesh.deviation
    );
}

/// A plate with its vertical edges rounded and four holes on a grid.
fn bracket() -> Result<Part> {
    let mut plate = Part::cuboid(60., 40., 8., None)?;
    let corners = plate
        .edges()
        .filter_by(&plate, &Filter::Parallel(Axis::Z))?;
    plate.fillet(&corners, 5.)?;
    let holes = Part::cylinder(3., 8., None)?
        .placed_at(&Location::grid(40., 20., 2, 2).expect("finite location"))?;
    plate.cut_all(&holes)?;
    Ok(plate)
}

#[test]
fn a_bracket_with_rounded_corners_and_a_hole_pattern_matches_build123d() {
    // build123d 0.13 on OCCT, from the same steps.
    const VOLUME: f64 = 18123.539846484095;
    const AREA: f64 = 6665.398163397452;
    let part = bracket().expect("the bracket builds");
    assert!(part.is_valid(), "{:?}", part.validate());
    let volume = part.volume().expect("a volume");
    assert!(near(volume, VOLUME), "{volume} mm³, expected {VOLUME}");
    let area = part.area().expect("an area");
    assert!(near(area, AREA), "{area} mm², expected {AREA}");
    assert_eq!(part.faces().len(), 14);
    let holes = part
        .faces()
        .filter_by(&part, &Filter::Surface(SurfaceKind::Cylinder))
        .expect("faces to filter")
        .into_iter()
        .filter(|f| f.radius(&part).expect("a surface") == Some(3.))
        .count();
    assert_eq!(holes, 4);
}

#[test]
fn repeatable_record_keys_do_not_make_two_brackets_the_same_history() {
    // These builds repeat the same kernel operations. Only the diagnostic keys repeat.
    let first = bracket().expect("the bracket builds");
    let top = first
        .faces()
        .highest(&first, &Axis::Z)
        .expect("faces to group")
        .debug_record_keys();
    let second = bracket().expect("the bracket builds again");
    for id in &top {
        let face = second.debug_face_by_record_key(id).expect("the same face");
        assert!(face.resolve(&first).is_err());
        assert_eq!(
            face.bounding_box(&second).expect("a box"),
            first
                .debug_face_by_record_key(id)
                .expect("the face")
                .bounding_box(&first)
                .expect("a box")
        );
    }
    // The rounded corners are not touched by the holes, so their ids from before the cut find
    // them after it.
    let plate = Part::cuboid(60., 40., 8., None).expect("a plate");
    let corners = plate
        .edges()
        .filter_by(&plate, &Filter::Parallel(Axis::Z))
        .expect("edges to filter");
    let mut rounded = plate;
    rounded.fillet(&corners, 5.).expect("rounded corners");
    let walls = rounded
        .faces()
        .filter_by(&rounded, &Filter::Surface(SurfaceKind::Cylinder))
        .expect("faces to filter")
        .debug_record_keys();
    assert_eq!(walls.len(), 4);
    let cut = bracket().expect("the bracket builds");
    for id in &walls {
        assert_eq!(
            cut.debug_face_by_record_key(id)
                .expect("a corner")
                .radius(&cut)
                .expect("a surface"),
            Some(5.)
        );
    }
}

#[test]
fn a_part_written_to_step_reads_back_the_same() {
    let mut stand = phone_stand().expect("the stand builds");
    stand.set_name("stand").expect("the part can be named");
    let text = export_step(&[&stand]).expect("a STEP file");
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file reads back");
    assert_eq!(read.warnings, Vec::<String>::new());
    assert_eq!(read.parts.len(), 1);
    let back = &read.parts[0];
    assert_eq!(back.name(), Some("stand"));
    assert_eq!(back.faces().len(), stand.faces().len());
    let (a, b) = (
        stand.volume().expect("a volume"),
        back.volume().expect("a volume"),
    );
    assert!(near(b, a), "{b} against {a}");
}

#[test]
fn a_sphere_cut_near_its_pole_meshes_with_no_side_over_the_chord() {
    // The cut's rim passes near the pole, where the sphere's parameters stretch, so a chord of the
    // rim can bend past the triangle beside it.
    const CHORD: f64 = 0.02;
    let mut block = Part::cuboid(40., 40., 40., None).expect("a box");
    block
        .move_by(&Location::translation(0., 0., 29.).expect("finite location"))
        .expect("the translation accepts");
    block
        .move_by(&Location::rotation(30., 0., 0.).expect("finite location"))
        .expect("the rotation accepts");
    let mut cut = Part::sphere(10., None).expect("a sphere");
    cut.cut(&block).expect("the box cuts the sphere");
    let mesh = cut.mesh(CHORD, 0.).expect("the cut meshes");
    assert!(mesh.issues.is_empty(), "{:?}", mesh.issues);
    // A bound is found only where no side is left over the chord.
    assert!(mesh.deviation.is_some());
}
