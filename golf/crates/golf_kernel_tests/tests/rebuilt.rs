/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Parts of the corpus built again through the modelling API, as an agent would model them, and
//! compared with the file.

use std::collections::BTreeMap;

use golf_modelling_api::Axis;
use golf_modelling_api::Location;
use golf_modelling_api::ModelError;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Result;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::Vector3;

/// The crystal ball's block, as its lowest and highest corners, in millimetres.
const BALL_BLOCK_MIN: [f64; 3] = [-17.2718389570713, -17.0474707037211, 0.];
const BALL_BLOCK_MAX: [f64; 3] = [14.0712032616138, 13.9417737334967, 25.];
/// The ball's centre, on the block's top face, and its radius.
const BALL_CENTRE: [f64; 3] = [-3.9429272074908, 0., 25.];
const BALL_RADIUS: f64 = 9.25354335389803;

/// The torus pocket's block, as its lowest and highest corners, in millimetres.
const BLOCK_MIN: [f64; 3] = [-323.124409730338, -561.878908612528, -575.];
const BLOCK_MAX: [f64; 3] = [833.610663443779, 160.074910536714, 0.];
/// The pocket's straight walls: their least x and y, and their greatest.
const WALLS_MIN: [f64; 2] = [-123.151051232156, -375.440798175742];
const WALLS_MAX: [f64; 2] = [493.916566770823, -46.9292775217076];
/// The radius of the pocket's corners, seen from above.
const CORNER_RADIUS: f64 = 113.468037431536;
const DEPTH: f64 = 83.;
/// The radius the pocket's top edge is rounded to.
const TOP_ROUND: f64 = 24.142135623731;
/// The radius the pocket's floor is rounded to where it meets the walls.
const FLOOR_ROUND: f64 = 50.698484809835;
/// How far above the top face the pocket's tool reaches, so that the two share no face.
const ABOVE: f64 = 10.;

/// How near, relative to the file's, the rebuilt part's volume and area must be: the file's
/// geometry is the same, so only the integration's rounding.
const RELATIVE: f64 = 1e-9;
/// How far the rebuilt part's centre and box may be from the file's, in millimetres.
const PLACED: f64 = 1e-6;

/// The pocket's cross-section on a plane through a corner's axis: `u` out from the axis across a
/// wall, `v` up. It runs from the axis across the floor, up the floor's rounding and the wall,
/// over the top edge's rounding, and up to above the top face.
fn pocket_section() -> Result<Sketch> {
    let (r, top, floor) = (CORNER_RADIUS, TOP_ROUND, FLOOR_ROUND);
    let p = Point2::new;
    let line = |start, end| SketchCurve::Line { start, end };
    Sketch::from_curves(&[
        line(p(0., -DEPTH), p(r - floor, -DEPTH)),
        SketchCurve::Arc {
            centre: p(r - floor, floor - DEPTH),
            start: p(r - floor, -DEPTH),
            angle: 90.,
        },
        line(p(r, floor - DEPTH), p(r, -top)),
        SketchCurve::Arc {
            centre: p(r + top, -top),
            start: p(r, -top),
            angle: -90.,
        },
        line(p(r + top, 0.), p(r + top, ABOVE)),
        line(p(r + top, ABOVE), p(0., ABOVE)),
        line(p(0., ABOVE), p(0., -DEPTH)),
    ])
}

/// What the pocket removes: a box between the corners' axes, the section extruded along each
/// straight side, and the section turned a quarter turn about each corner's axis.
fn pocket_tool() -> Result<Part> {
    let section = pocket_section()?;
    let [x0, y0] = WALLS_MIN.map(|w| w + CORNER_RADIUS);
    let [x1, y1] = WALLS_MAX.map(|w| w - CORNER_RADIUS);
    let at = |x, y| Point3::new(x, y, 0.);
    // The section on the upright plane through `origin` facing `outward`.
    let on = |origin: Point3, outward: Vector3| -> Result<Sketch> {
        let plane = Plane::new(origin, outward, outward.cross(Vector3::Z))?;
        Ok(section.placed_on(&plane).expect("finite plane placement"))
    };
    let mut middle = Part::cuboid(
        x1 - x0,
        y1 - y0,
        DEPTH + ABOVE,
        Some(
            &Location::translation((x0 + x1) / 2., (y0 + y1) / 2., (ABOVE - DEPTH) / 2.)
                .expect("finite location"),
        ),
    )?;
    // Each side: where it starts, which way it faces, and which way and how far it runs.
    let sides = [
        (at(x1, y0), Vector3::X, Vector3::Y, y1 - y0),
        (at(x0, y1), Vector3::NEG_X, Vector3::NEG_Y, y1 - y0),
        (at(x1, y1), Vector3::Y, Vector3::NEG_X, x1 - x0),
        (at(x0, y0), Vector3::NEG_Y, Vector3::X, x1 - x0),
    ]
    .into_iter()
    .map(|(origin, outward, along, length)| on(origin, outward)?.extrude_along(along, length));
    // Each corner's axis, and the way the side it turns from faces.
    let corners = [
        (at(x1, y1), Vector3::X),
        (at(x0, y1), Vector3::Y),
        (at(x0, y0), Vector3::NEG_X),
        (at(x1, y0), Vector3::NEG_Y),
    ]
    .into_iter()
    .map(|(centre, outward)| {
        let axis = Axis::new(centre, Vector3::Z).map_err(ModelError::geometry)?;
        on(centre, outward)?.revolve(&axis, 90.)
    });
    let pieces = sides.chain(corners).collect::<Result<Vec<_>>>()?;
    middle.fuse_all(&pieces)?;
    Ok(middle)
}

/// The box with these lowest and highest corners.
fn block(min: [f64; 3], max: [f64; 3]) -> Result<Part> {
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    Part::cuboid(
        x1 - x0,
        y1 - y0,
        z1 - z0,
        Some(
            &Location::translation((x0 + x1) / 2., (y0 + y1) / 2., (z0 + z1) / 2.)
                .expect("finite location"),
        ),
    )
}

/// `crystal_ball.step`: a block with a ball sunk to its middle in the top face.
fn crystal_ball() -> Result<Part> {
    let [x, y, z] = BALL_CENTRE;
    let ball = Part::sphere(
        BALL_RADIUS,
        Some(&Location::translation(x, y, z).expect("finite location")),
    )?;
    let mut part = block(BALL_BLOCK_MIN, BALL_BLOCK_MAX)?;
    part.fuse(&ball)?;
    Ok(part)
}

/// `torus_pocket.step`: a block with a rounded pocket in its top face, the pocket's top edge and
/// floor rounded.
fn torus_pocket() -> Result<Part> {
    let mut part = block(BLOCK_MIN, BLOCK_MAX)?;
    part.cut(&pocket_tool()?)?;
    Ok(part)
}

/// The numbers of faces and of edges of each kind.
fn kinds(part: &Part) -> (BTreeMap<String, usize>, BTreeMap<String, usize>) {
    let count = |names: Vec<String>| {
        names.into_iter().fold(BTreeMap::new(), |mut m, n| {
            *m.entry(n).or_insert(0) += 1;
            m
        })
    };
    let faces = part
        .faces()
        .iter()
        .map(|f| f.kind(part).map(|k| format!("{k:?}")))
        .collect::<Result<_>>()
        .expect("every face has a kind");
    let edges = part
        .edges()
        .iter()
        .map(|e| e.kind(part).map(|k| format!("{k:?}")))
        .collect::<Result<_>>()
        .expect("every edge has a kind");
    (count(faces), count(edges))
}

/// Asserts that the part built matches the one part of the file: the same faces of each kind,
/// and the same volume, area, centre and box.
fn assert_matches_file(built: &Part, file: &golf_test_data::TestData) {
    let read = golf_modelling_api::import_step(&file.bytes(), &Default::default())
        .expect("the file reads");
    assert_eq!(read.parts.len(), 1);
    let theirs = &read.parts[0];
    assert!(built.is_valid(), "{:?}", built.validate());
    assert_eq!(kinds(built).0, kinds(theirs).0, "faces by kind");
    for (what, ours, theirs) in [
        ("volume", built.volume(), theirs.volume()),
        ("area", built.area(), theirs.area()),
    ] {
        let (ours, theirs) = (ours.expect(what), theirs.expect(what));
        assert!(
            (ours - theirs).abs() <= RELATIVE * theirs,
            "{what}: {ours} against the file's {theirs}"
        );
    }
    let (ours, file_box) = (built.bounding_box(), theirs.bounding_box());
    let (ours, file_box) = (ours.expect("a box"), file_box.expect("a box"));
    for (a, b) in [(ours.min, file_box.min), (ours.max, file_box.max)] {
        assert!((a - b).length() <= PLACED, "{a:?} against the file's {b:?}");
    }
    let (ours, theirs) = (built.centre(), theirs.centre());
    let (ours, theirs) = (ours.expect("a centre"), theirs.expect("a centre"));
    assert!(
        (ours - theirs).length() <= PLACED,
        "{ours:?} against the file's {theirs:?}"
    );
}

#[test]
fn the_crystal_ball_built_through_the_api_matches_its_file() {
    let built = crystal_ball().expect("the ball builds");
    assert_matches_file(&built, &golf_test_data::CRYSTAL_BALL);
}

#[test]
#[ignore = "the kernel cannot yet fuse pieces whose curved faces meet tangentially along an edge, \
            as the pocket's rounded sides and corners do, nor round curved edges"]
fn the_torus_pocket_built_through_the_api_matches_its_file() {
    let built = torus_pocket().expect("the pocket builds");
    assert_matches_file(&built, &golf_test_data::TORUS_POCKET);
    assert_eq!(
        kinds(&built).1,
        BTreeMap::from([("Circle".into(), 32), ("Line".into(), 36)])
    );
}
