/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! CONTRACT.md, Threads: threads cut into a part's cylinders, checked against the standards'
//! profiles in the plane through the axis.

use golf_modelling_api::Axis;
use golf_modelling_api::Chain;
use golf_modelling_api::CurveKind;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Location;
use golf_modelling_api::ModellingEdge;
use golf_modelling_api::ModellingFace;
use golf_modelling_api::Part;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::ThreadEnd;
use golf_modelling_api::ThreadOptions;
use golf_modelling_api::ThreadSeries;
use golf_modelling_api::ThreadSide;
use golf_modelling_api::ThreadSpec;

/// How far a point found on a face may be from where the standard's profile puts it, in
/// millimetres: the projection onto a helicoid stops within this.
const ON_FACE: f64 = 1e-6;
/// How far a radius or position read from a part may be from the table's, in millimetres: their
/// rounding.
const RADIUS: f64 = 1e-9;

fn faces_of(part: &Part, kind: SurfaceKind) -> Vec<ModellingFace> {
    part.faces()
        .iter()
        .filter(|f| f.kind(part).expect("a face of the part") == kind)
        .copied()
        .collect()
}

/// The radii of the part's cylinder faces, each once, smallest first.
fn cylinder_radii(part: &Part) -> Vec<f64> {
    let mut radii = faces_of(part, SurfaceKind::Cylinder)
        .iter()
        .map(|f| {
            f.radius(part)
                .expect("a face")
                .expect("a cylinder's radius")
        })
        .collect::<Vec<_>>();
    radii.sort_by(f64::total_cmp);
    radii.dedup_by(|a, b| (*a - *b).abs() <= RADIUS);
    radii
}

/// The distance from `p` to the nearest face of the kind.
fn off_faces(part: &Part, kind: SurfaceKind, p: Point3) -> f64 {
    faces_of(part, kind)
        .iter()
        .map(|f| (f.closest_point(part, p).expect("a nearest point") - p).length())
        .fold(f64::INFINITY, f64::min)
}

fn assert_one_valid_solid(part: &Part, what: &str) {
    assert!(part.is_valid(), "{what}: {:?}", part.validate());
    assert_eq!(part.num_solids(), 1, "{what}");
}

/// Asserts that a ridge of a 60° thread of pitch `pitch`, whose middle crosses the xz plane at
/// `ridge` along z on the +x side, has its flanks where the basic profile puts them: half a pitch
/// wide at the pitch radius, its sides 30° from square to the axis.
fn assert_iso_flanks(part: &Part, pitch: f64, pitch_radius: f64, ridge: f64, what: &str) {
    let tan = 30_f64.to_radians().tan();
    for r in [
        pitch_radius - 0.2 * pitch,
        pitch_radius,
        pitch_radius + 0.2 * pitch,
    ] {
        let half = pitch / 4. - (r - pitch_radius) * tan;
        for z in [ridge - half, ridge + half] {
            let p = Point3::new(r, 0., z);
            let off = off_faces(part, SurfaceKind::Helicoid, p);
            assert!(off <= ON_FACE, "{what}: {p:?} is {off} from the flanks");
        }
    }
}

fn located(x: f64, y: f64, z: f64) -> Location {
    Location::translation(x, y, z).expect("a location")
}

/// The faces of a cylinder of `radius`.
fn cylinder_faces(part: &Part, radius: f64) -> Vec<ModellingFace> {
    faces_of(part, SurfaceKind::Cylinder)
        .into_iter()
        .filter(|f| {
            f.radius(part)
                .expect("a face")
                .is_some_and(|r| (r - radius).abs() <= RADIUS)
        })
        .collect()
}

/// The M6's basic diameters, which both sides share: major, pitch and minor.
fn m6() -> [f64; 3] {
    let spec = ThreadSpec::named("M6").expect("M6");
    let [major, pitch, minor] = [
        spec.major_diameter(ThreadSide::External),
        spec.pitch_diameter(ThreadSide::External),
        spec.minor_diameter(ThreadSide::External),
    ]
    .map(|d| d.expect("a standard thread's diameter"));
    // ISO 724's table, to its micrometre.
    for (d, table) in [(major, 6.), (pitch, 5.350), (minor, 4.917)] {
        assert!((d - table).abs() <= 0.5e-3, "{d} for {table}");
    }
    [major, pitch, minor]
}

/// The edges of `faces` that are circles at `z`.
fn circles_at(part: &Part, faces: &[ModellingFace], z: f64) -> Vec<ModellingEdge> {
    faces
        .iter()
        .flat_map(|f| {
            f.edges(part)
                .expect("edges")
                .iter()
                .copied()
                .collect::<Vec<_>>()
        })
        .filter(|e| e.kind(part).expect("an edge") == CurveKind::Circle)
        .filter(|e| (e.ends(part).expect("ends")[0].z - z).abs() <= RADIUS)
        .collect()
}

/// How far short of a run-out's end its groove leaves the face. The groove's root reaches the face
/// at the end, and its flank, `half_angle` degrees from square to the axis, the depth times the
/// flank's slope sooner.
fn run_out_short(spec: &ThreadSpec, side: ThreadSide, half_angle: f64) -> f64 {
    let [major, minor] = [spec.major_diameter(side), spec.minor_diameter(side)]
        .map(|d| d.expect("a standard thread's diameter"));
    (major - minor) / 2. * half_angle.to_radians().tan()
}

/// How far the part's helicoid faces reach along z, lowest and highest.
fn helicoid_extent(part: &Part) -> (f64, f64) {
    faces_of(part, SurfaceKind::Helicoid)
        .iter()
        .map(|f| f.extent_along(part, &Axis::Z).expect("an extent"))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| {
            (lo.min(a), hi.max(b))
        })
}

#[test]
fn a_threaded_rod_has_the_basic_profile() {
    let [major, pitch_diameter, minor] = m6();
    let rod = Part::threaded_rod("M6x1", 20., None).expect("an M6 rod");
    assert_one_valid_solid(&rod, "M6 rod");
    let radii = cylinder_radii(&rod);
    // The roots at the basic minor diameter, the crests at the major.
    assert_eq!(radii.len(), 2, "{radii:?}");
    assert!((radii[0] - minor / 2.).abs() <= RADIUS, "{radii:?}");
    assert!((radii[1] - major / 2.).abs() <= RADIUS, "{radii:?}");
    // The middle of a ridge crosses the location's xy plane along +x.
    let pitch_radius = pitch_diameter / 2.;
    for ridge in [0., 3., -4.] {
        assert_iso_flanks(&rod, 1., pitch_radius, ridge, "M6 rod");
    }
    let b = rod.bounding_box().expect("a box");
    assert!(
        (b.min.z + 10.).abs() <= RADIUS && (b.max.z - 10.).abs() <= RADIUS,
        "{b:?}"
    );
}

#[test]
fn a_tapped_hole_takes_the_rod_of_its_spec() {
    let at = located(0., 0., 5.);
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    plate
        .tapped_hole(&[at], "M6", None, None)
        .expect("an M6 tapped hole");
    assert_one_valid_solid(&plate, "tapped plate");
    // The crests at the basic minor diameter, the roots at the major.
    let [major, pitch_diameter, minor] = m6();
    let radii = cylinder_radii(&plate);
    assert_eq!(radii.len(), 2, "{radii:?}");
    assert!((radii[0] - minor / 2.).abs() <= RADIUS, "{radii:?}");
    assert!((radii[1] - major / 2.).abs() <= RADIUS, "{radii:?}");
    // The hole's flanks are where a rod made at the same location has its own: the two fit.
    let rod = Part::threaded_rod("M6", 10., Some(&at)).expect("an M6 rod");
    let pitch_radius = pitch_diameter / 2.;
    for ridge in [4., 2., 1.] {
        assert_iso_flanks(&plate, 1., pitch_radius, ridge, "tapped plate");
        assert_iso_flanks(&rod, 1., pitch_radius, ridge, "rod in it");
    }
}

#[test]
fn a_blind_tapped_hole_runs_out_above_its_floor() {
    let spec = ThreadSpec::named("M8x1").expect("M8x1");
    let minor = spec
        .minor_diameter(ThreadSide::Internal)
        .expect("a minor diameter");
    let short = run_out_short(&spec, ThreadSide::Internal, 30.);
    // Threaded 9 of the hole's 12, and all 12 to its floor.
    for thread_depth in [9., 12.] {
        let mut block = Part::cuboid(20., 20., 20., None).expect("a block");
        let at = located(0., 0., 10.);
        block
            .tapped_hole(&[at], "M8x1", Some(12.), Some(thread_depth))
            .expect("a blind M8 fine tapped hole");
        assert_one_valid_solid(&block, "blind tapped hole");
        // The block's six sides and the hole's floor; its wall and the groove's root; the
        // groove's flanks, and the run-out's flanks and root.
        assert_eq!(face_kinds(&block), [7, 2, 5, 14], "{thread_depth}");
        // From z = 10 down, the groove rises out of the wall at the thread's depth.
        let (low, high) = helicoid_extent(&block);
        assert!(
            (low - (10. - thread_depth + short)).abs() <= ON_FACE,
            "{low}"
        );
        assert!((high - 10.).abs() <= ON_FACE, "{high}");
    }
    // Below a thread 9 deep, the hole's wall is the plain crest cylinder.
    let mut block = Part::cuboid(20., 20., 20., None).expect("a block");
    block
        .tapped_hole(&[located(0., 0., 10.)], "M8x1", Some(12.), Some(9.))
        .expect("a blind M8 fine tapped hole");
    let wall = Point3::new(minor / 2., 0., -1.);
    assert!(off_faces(&block, SurfaceKind::Cylinder, wall) <= ON_FACE);
    let mut block = Part::cuboid(20., 20., 20., None).expect("a block");
    let error = block
        .tapped_hole(&[located(0., 0., 10.)], "M8x1", Some(5.), Some(6.))
        .expect_err("a thread deeper than its hole");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    // A thread too short for its run-out is refused, and the block is left without its hole.
    let error = block
        .tapped_hole(&[located(0., 0., 10.)], "M8x1", Some(5.), Some(0.2))
        .expect_err("a thread shorter than its run-out");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert_eq!(block.faces().len(), 6, "{error}");
    // Through stops the thread square at both ends inside the hole: from its floor at z = -2.
    block
        .hole(&[located(0., 0., 10.)], minor / 2., Some(12.))
        .expect("a blind hole");
    let bore = cylinder_faces(&block, minor / 2.);
    block
        .thread_with(
            &bore,
            "M8x1",
            &ThreadOptions {
                length: Some(9.),
                ends: [Some(ThreadEnd::Through); 2],
                ..ThreadOptions::default()
            },
        )
        .expect("a thread stopped square");
    assert_one_valid_solid(&block, "square-ended tapped hole");
    let (low, high) = helicoid_extent(&block);
    assert!(
        (low + 2.).abs() <= ON_FACE && (high - 7.).abs() <= ON_FACE,
        "{low} to {high}"
    );
}

#[test]
fn a_class_with_an_allowance_cuts_the_crest_to_its_profile() {
    // A 6 mm shaft threaded M6-6g: g moves the external thread in by 26 micrometres on the
    // diameter, so the crest is turned to 5.974.
    let mut shaft = Part::cylinder(3., 12., None).expect("a shaft");
    let faces = faces_of(&shaft, SurfaceKind::Cylinder);
    shaft.thread(&faces, "M6-6g").expect("an M6-6g thread");
    assert_one_valid_solid(&shaft, "M6-6g shaft");
    let radii = cylinder_radii(&shaft);
    assert!(
        (radii[radii.len() - 1] - 5.974 / 2.).abs() <= RADIUS,
        "{radii:?}"
    );
}

#[test]
fn several_starts_and_the_left_hand_turn_the_ridges() {
    let spec = ThreadSpec::named("Tr20x8P4-LH").expect("a spec");
    assert_eq!((spec.lead(), spec.starts()), (8., 2));
    let screw = Part::threaded_rod(&spec, 40., None).expect("a lead screw");
    assert_one_valid_solid(&screw, "lead screw");
    // Two starts, each 8 a turn, left-handed: a quarter turn on, a ridge is 2 lower. Ridges are a
    // pitch, 4, apart, and half a pitch wide at the pitch diameter.
    let pitch_radius = spec
        .pitch_diameter(ThreadSide::External)
        .expect("a diameter")
        / 2.;
    for (angle, ridge) in [(0_f64, 0.), (90., -2.), (0., 4.), (180., -4.)] {
        let (s, c) = angle.to_radians().sin_cos();
        for z in [ridge - 1., ridge + 1.] {
            let p = Point3::new(pitch_radius * c, pitch_radius * s, z);
            let off = off_faces(&screw, SurfaceKind::Helicoid, p);
            assert!(off <= ON_FACE, "{p:?} is {off} from the flanks");
        }
    }
}

/// A shank of radius 3 from z = 0 to 20 under a head of radius 5 from 20 to 24.
fn bolt() -> (Part, Vec<ModellingFace>) {
    let mut bolt = Part::cylinder(3., 20., Some(&located(0., 0., 10.))).expect("a shank");
    bolt.fuse(&Part::cylinder(5., 4., Some(&located(0., 0., 22.))).expect("a head"))
        .expect("the head on the shank");
    let shank = cylinder_faces(&bolt, 3.);
    (bolt, shank)
}

fn tip_edge(part: &Part, faces: &[ModellingFace]) -> ModellingEdge {
    faces[0]
        .edges(part)
        .expect("edges")
        .iter()
        .copied()
        .find(|e| e.ends(part).expect("ends")[0].z.abs() <= RADIUS)
        .expect("the tip's edge")
}

#[test]
fn a_shank_threaded_part_way_stops_square_or_runs_out() {
    // Square, the far end gets a plane and the groove's flanks end on it; run out, the groove's
    // flanks and root go on as the run-out's, which rise out of the face before 12.
    for (end, kinds, top) in [
        (Some(ThreadEnd::Through), [4, 3, 2, 9], 12.),
        (None, [3, 3, 5, 11], 11.6875),
        (Some(ThreadEnd::RunOut), [3, 3, 5, 11], 11.6875),
    ] {
        let (mut bolt, shank) = bolt();
        let tip = tip_edge(&bolt, &shank);
        bolt.thread_with(
            &shank,
            "M6",
            &ThreadOptions {
                start: Some(tip),
                length: Some(12.),
                ends: [None, end],
                ..ThreadOptions::default()
            },
        )
        .expect("a thread from the tip, 12 long");
        assert_one_valid_solid(&bolt, "bolt");
        assert_eq!(face_kinds(&bolt), kinds, "{end:?}");
        let (_, high) = helicoid_extent(&bolt);
        assert!((high - top).abs() <= ON_FACE, "{end:?}: {high}");
        // Past 12 the shank is whole.
        assert!(off_faces(&bolt, SurfaceKind::Cylinder, Point3::new(0., 3., 15.)) <= ON_FACE);
        assert!(off_faces(&bolt, SurfaceKind::Cylinder, Point3::new(-3., 0., 12.5)) <= ON_FACE);
    }
}

#[test]
fn a_shank_threaded_to_its_head_runs_out_or_stops_square_against_it() {
    for (end, kinds, top) in [
        (None, [3, 3, 5, 11], 19.6875),
        (Some(ThreadEnd::Through), [3, 3, 2, 8], 20.),
    ] {
        let (mut bolt, shank) = bolt();
        bolt.thread_with(
            &shank,
            "M6",
            &ThreadOptions {
                ends: [None, end],
                ..ThreadOptions::default()
            },
        )
        .expect("a thread to the head");
        assert_one_valid_solid(&bolt, "bolt threaded to its head");
        assert_eq!(face_kinds(&bolt), kinds, "{end:?}");
        let (_, high) = helicoid_extent(&bolt);
        assert!((high - top).abs() <= ON_FACE, "{end:?}: {high}");
        // The head is whole.
        assert!(off_faces(&bolt, SurfaceKind::Plane, Point3::new(3.5, 0., 20.)) <= ON_FACE);
    }
}

#[test]
fn a_shank_threaded_from_its_head_runs_in_and_out() {
    // From the head down for 12: both ends are inside the shank's length or against the head, so
    // the groove comes in out of the face below the head and runs out again at 8.
    let (mut bolt, shank) = bolt();
    let under_head = shank[0]
        .edges(&bolt)
        .expect("edges")
        .iter()
        .copied()
        .find(|e| (e.ends(&bolt).expect("ends")[0].z - 20.).abs() <= RADIUS)
        .expect("the edge under the head");
    bolt.thread_with(
        &shank,
        "M6",
        &ThreadOptions {
            start: Some(under_head),
            length: Some(12.),
            ..ThreadOptions::default()
        },
    )
    .expect("a thread from the head, 12 long");
    assert_one_valid_solid(&bolt, "bolt threaded from its head");
    // The entry's and the exit's flanks and roots, and the main groove's flanks.
    assert_eq!(face_kinds(&bolt), [3, 3, 8, 14]);
    // The exit's flank leaves the face 5/16 above 8. The entry reaches full depth at the first
    // groove middle past a pitch and a half width, 1.4375, below the head: 1.5. Its flank leaves
    // the face a pitch before that and half the root's width, 0.125, nearer the head.
    let (low, high) = helicoid_extent(&bolt);
    assert!(
        (low - 8.3125).abs() <= ON_FACE && (high - 19.625).abs() <= ON_FACE,
        "{low} to {high}"
    );
    assert!(off_faces(&bolt, SurfaceKind::Plane, Point3::new(3.5, 0., 20.)) <= ON_FACE);
    assert!(off_faces(&bolt, SurfaceKind::Cylinder, Point3::new(0., 3., 7.)) <= ON_FACE);
}

#[test]
fn a_chamfered_end_is_threaded_through() {
    let mut rod = Part::cylinder(4., 16., None).expect("a rod");
    let faces = faces_of(&rod, SurfaceKind::Cylinder);
    rod.thread_with(
        &faces,
        "M8",
        &ThreadOptions {
            ends: [Some(ThreadEnd::Chamfer), None],
            ..ThreadOptions::default()
        },
    )
    .expect("an M8 thread with a chamfered start");
    assert_one_valid_solid(&rod, "chamfered rod");
    assert_eq!(faces_of(&rod, SurfaceKind::Cone).len(), 1);
}

#[test]
fn the_other_series_cut_their_forms() {
    for (outside, inside, length) in [
        ("1/4-20 UNC", "1/4-20 UNC", 12.),
        ("G1/8", "Rp1/8", 8.),
        ("Tr16x4", "Tr16x4", 16.),
    ] {
        let rod =
            Part::threaded_rod(outside, length, None).unwrap_or_else(|e| panic!("{outside}: {e}"));
        assert_one_valid_solid(&rod, outside);
        let mut block = Part::cuboid(30., 30., 10., None).expect("a block");
        block
            .tapped_hole(&[located(0., 0., 5.)], inside, None, None)
            .unwrap_or_else(|e| panic!("{inside}: {e}"));
        assert_one_valid_solid(&block, inside);
    }
}

#[test]
fn a_custom_groove_is_cut_into_a_shaft() {
    // A square thread 2 wide and 2 deep, pitch 4, two starts, left-handed.
    let groove = Chain::polyline(&[
        Point2::new(0., 0.),
        Point2::new(2., 0.),
        Point2::new(2., 2.),
        Point2::new(0., 2.),
    ])
    .expect("a groove");
    let spec = ThreadSpec::custom(&groove, 4.)
        .and_then(|s| s.with_starts(2))
        .map(ThreadSpec::left_handed)
        .expect("a custom spec");
    assert_eq!(spec.designation(), None);
    let mut shaft = Part::cylinder(10., 40., None).expect("a shaft");
    let faces = faces_of(&shaft, SurfaceKind::Cylinder);
    shaft.thread(&faces, &spec).expect("the groove cut");
    assert_one_valid_solid(&shaft, "square-threaded shaft");
    let radii = cylinder_radii(&shaft);
    assert!((radii[0] - 8.).abs() <= RADIUS, "{radii:?}");
}

#[test]
fn thread_specs_refuse_what_the_standards_do_not_list() {
    for (designation, says) in [
        ("M6x1.25", "0.75"),
        ("1/4-20 UNF", "UNC"),
        ("M6x1-2A", "2A"),
        ("Q12", "designation"),
    ] {
        let error = ThreadSpec::named(designation).expect_err("an unlisted thread");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
        assert!(error.message.contains(says), "{designation}: {error}");
    }
    let error = ThreadSpec::named("G1/2")
        .and_then(|s| s.with_starts(2))
        .expect_err("a pipe thread of two starts");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(ThreadSpec::listed(ThreadSeries::Metric).contains(&"M6".to_owned()));
    let groove = |points: &[(f64, f64)]| {
        Chain::polyline(
            &points
                .iter()
                .map(|&(x, y)| Point2::new(x, y))
                .collect::<Vec<_>>(),
        )
        .expect("a chain")
    };
    // Not ending on the face, going above it, and as wide as the pitch.
    for (points, pitch) in [
        (vec![(0., 0.), (1., 0.5), (0.5, 1.)], 2.),
        (vec![(0., 0.), (-0.5, 0.5), (1., 1.), (0., 1.5)], 2.),
        (vec![(0., 0.), (1., 0.), (1., 2.), (0., 2.)], 2.),
    ] {
        let error = ThreadSpec::custom(&groove(&points), pitch).expect_err("a refused groove");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

#[test]
fn thread_refuses_faces_that_do_not_take_the_thread() {
    let mut rod = Part::cylinder(4., 10., None).expect("an 8 mm rod");
    let faces = faces_of(&rod, SurfaceKind::Cylinder);
    let error = rod
        .thread(&faces, "M6")
        .expect_err("an 8 mm rod threaded M6");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(
        error.message.contains("5.82 to 6") && error.message.contains("these faces' is 8"),
        "{error}"
    );
    let planes = faces_of(&rod, SurfaceKind::Plane);
    let error = rod.thread(&planes[..1], "M8").expect_err("a plane");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    let error = rod.thread(&faces, "R1/4").expect_err("a taper thread");
    assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
    let other = Part::cylinder(4., 10., None).expect("another rod");
    let error = rod
        .thread(&faces_of(&other, SurfaceKind::Cylinder), "M8")
        .expect_err("another part's faces");
    assert_eq!(error.kind, ErrorKind::WrongPart, "{error}");
    let error = rod
        .thread_with(
            &faces,
            "M8",
            &ThreadOptions {
                length: Some(12.),
                ..ThreadOptions::default()
            },
        )
        .expect_err("a thread longer than its cylinder");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    // An internal class on a shaft, an external one in a hole.
    let error = rod.thread(&faces, "M8-6H").expect_err("6H on a shaft");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    let mut nut = Part::cuboid(12., 12., 6., None).expect("a nut");
    nut.hole(&[located(0., 0., 3.)], m6()[2] / 2., None)
        .expect("a hole");
    let bore = faces_of(&nut, SurfaceKind::Cylinder);
    let error = nut.thread(&bore, "M6-6g").expect_err("6g in a hole");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(error.message.contains("external"), "{error}");
}

#[test]
fn a_groove_that_cuts_through_a_wall_is_refused_and_the_part_is_unchanged() {
    // A tube 1 thick, with a square groove of two starts 2 deep cut square through to both ends:
    // the two starts' groove cuts the tube into two strips.
    let mut tube = Part::cylinder(10., 20., None).expect("a tube");
    tube.hole(&[located(0., 0., 10.)], 9., None)
        .expect("a bore");
    let faces = tube.faces().len();
    let groove = Chain::polyline(&[
        Point2::new(0., 0.),
        Point2::new(2., 0.),
        Point2::new(2., 2.),
        Point2::new(0., 2.),
    ])
    .expect("a groove");
    let spec = ThreadSpec::custom(&groove, 4.)
        .and_then(|s| s.with_starts(2))
        .expect("a custom spec");
    let outside = cylinder_faces(&tube, 10.);
    let error = tube
        .thread_with(
            &outside,
            &spec,
            &ThreadOptions {
                ends: [Some(ThreadEnd::Through); 2],
                ..ThreadOptions::default()
            },
        )
        .expect_err("a thread through the wall");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(error.message.contains("cuts through a wall"), "{error}");
    assert_eq!(tube.faces().len(), faces);
    assert_one_valid_solid(&tube, "the tube left as it was");
}

#[test]
fn a_chamfered_rod_is_threaded_through_its_chamfers() {
    // An M6 rod chamfered at both ends to below the thread's root, then threaded: the groove runs
    // out through the chamfers' cones.
    let mut rod = Part::cylinder(3., 20., None).expect("a rod");
    let side = cylinder_faces(&rod, 3.);
    let ends = [circles_at(&rod, &side, -10.), circles_at(&rod, &side, 10.)].concat();
    assert_eq!(ends.len(), 2);
    rod.chamfer(&ends, 0.6).expect("chamfered ends");
    let side = cylinder_faces(&rod, 3.);
    rod.thread(&side, "M6")
        .expect("an M6 thread through the chamfers");
    assert_one_valid_solid(&rod, "chamfered M6 rod");
    assert_eq!(faces_of(&rod, SurfaceKind::Cone).len(), 2);
    // The cones run from radius 3 at z = ±9.4 to 2.4 at ±10; the groove's flanks go on into them
    // to its root.
    let reach = 12.4 - m6()[2] / 2.;
    let (low, high) = helicoid_extent(&rod);
    assert!(
        (low + reach).abs() <= ON_FACE && (high - reach).abs() <= ON_FACE,
        "{low} to {high}"
    );
}

#[test]
fn a_countersunk_hole_is_threaded_through_its_countersink() {
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    let minor = m6()[2] / 2.;
    plate
        .hole(&[located(0., 0., 5.)], minor, None)
        .expect("a hole");
    let bore = cylinder_faces(&plate, minor);
    let mouth = circles_at(&plate, &bore, 5.);
    assert_eq!(mouth.len(), 1);
    plate.chamfer(&mouth, 0.8).expect("a countersunk mouth");
    let bore = cylinder_faces(&plate, minor);
    plate
        .thread(&bore, "M6")
        .expect("an M6 thread through the countersink");
    assert_one_valid_solid(&plate, "countersunk tapped plate");
    assert_eq!(faces_of(&plate, SurfaceKind::Cone).len(), 1);
    // The cone runs from the bore at z = 4.2 out at 45°; the groove's flanks go on into it to its
    // root, at the major radius 3.
    let (_, high) = helicoid_extent(&plate);
    assert!((high - (4.2 + 3. - minor)).abs() <= ON_FACE, "{high}");
}

#[test]
fn a_threaded_rod_follows_its_location() {
    // A rod along x, threaded about its own axis.
    let at = Location::about(&Axis::Y, 90.).expect("a location");
    let rod = Part::threaded_rod("M5", 10., Some(&at)).expect("a rod along x");
    assert_one_valid_solid(&rod, "rod along x");
    let b = rod.bounding_box().expect("a box");
    assert!(
        (b.max.x - 5.).abs() <= RADIUS && (b.max.z - 2.5).abs() <= ON_FACE,
        "{b:?}"
    );
}

/// How many of the part's faces are planes, cylinders and helicoids, and how many in all.
fn face_kinds(part: &Part) -> [usize; 4] {
    let count = |kind| faces_of(part, kind).len();
    [
        count(SurfaceKind::Plane),
        count(SurfaceKind::Cylinder),
        count(SurfaceKind::Helicoid),
        part.faces().len(),
    ]
}

#[test]
fn a_shaft_threaded_part_way_runs_out() {
    // A 20 long shaft of each thread's major diameter, from z = -10 to 10, threaded from its
    // open lower end for 10: the thread ends in the middle of the shaft, where it runs out by
    // default.
    for (name, half_angle) in [
        ("M4", 30.),
        ("M5", 30.),
        ("M8", 30.),
        ("1/4-20 UNC", 30.),
        ("Tr12x3", 15.),
    ] {
        let spec = ThreadSpec::named(name).expect("a spec");
        let major = spec
            .major_diameter(ThreadSide::External)
            .expect("a diameter");
        let mut shaft = Part::cylinder(major / 2., 20., None).expect("a shaft");
        let faces = faces_of(&shaft, SurfaceKind::Cylinder);
        shaft
            .thread_with(
                &faces,
                name,
                &ThreadOptions {
                    length: Some(10.),
                    ..ThreadOptions::default()
                },
            )
            .expect("a thread 10 long");
        assert_one_valid_solid(&shaft, name);
        // The ends; the shaft's face and the groove's root; the groove's flanks, and the
        // run-out's flanks and root.
        assert_eq!(face_kinds(&shaft), [2, 2, 5, 9], "{name}");
        // The run-out takes the thread's last pitch, ending at z = 0, past which the shaft is
        // whole.
        let short = run_out_short(&spec, ThreadSide::External, half_angle);
        let (_, high) = helicoid_extent(&shaft);
        assert!((high + short).abs() <= ON_FACE, "{name}: {high}");
        let past = Point3::new(0., major / 2., 0.5);
        assert!(
            off_faces(&shaft, SurfaceKind::Cylinder, past) <= ON_FACE,
            "{name}"
        );
    }
}

#[test]
fn a_hole_threaded_part_way_runs_out() {
    // A hole through a 20 thick block, from z = -10 to 10, threaded from its lower end for 10.
    for name in ["M4", "M8x1"] {
        let spec = ThreadSpec::named(name).expect("a spec");
        let minor = spec
            .minor_diameter(ThreadSide::Internal)
            .expect("a diameter");
        let mut block = Part::cuboid(20., 20., 20., None).expect("a block");
        block
            .hole(&[located(0., 0., 10.)], minor / 2., None)
            .expect("a hole");
        let bore = cylinder_faces(&block, minor / 2.);
        block
            .thread_with(
                &bore,
                name,
                &ThreadOptions {
                    length: Some(10.),
                    ..ThreadOptions::default()
                },
            )
            .expect("a thread 10 long");
        assert_one_valid_solid(&block, name);
        assert_eq!(face_kinds(&block), [6, 2, 5, 13], "{name}");
        let short = run_out_short(&spec, ThreadSide::Internal, 30.);
        let (_, high) = helicoid_extent(&block);
        assert!((high + short).abs() <= ON_FACE, "{name}: {high}");
        let past = Point3::new(0., minor / 2., 0.5);
        assert!(
            off_faces(&block, SurfaceKind::Cylinder, past) <= ON_FACE,
            "{name}"
        );
    }
}
