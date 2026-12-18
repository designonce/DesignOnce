/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! CONTRACT.md, Threads: threads recorded on a part's cylinders, followed through later edits, and
//! modelled, checked against the standards' profiles in the plane through the axis and against
//! the same threads modelled before the edits.

use std::sync::Arc;

use golf_modelling_api::Axis;
use golf_modelling_api::Chain;
use golf_modelling_api::ClearanceFit;
use golf_modelling_api::ClearanceSize;
use golf_modelling_api::CurveKind;
use golf_modelling_api::DiffMethod;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Group;
use golf_modelling_api::Hand;
use golf_modelling_api::Keep;
use golf_modelling_api::Location;
use golf_modelling_api::Member;
use golf_modelling_api::ModellingEdge;
use golf_modelling_api::ModellingFace;
use golf_modelling_api::ModellingThread;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::StepOptions;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::Thread;
use golf_modelling_api::ThreadEnd;
use golf_modelling_api::ThreadKind;
use golf_modelling_api::ThreadOptions;
use golf_modelling_api::ThreadOutput;
use golf_modelling_api::ThreadSeries;
use golf_modelling_api::ThreadSide;
use golf_modelling_api::ThreadSpec;
use golf_modelling_api::Vector3;
use golf_modelling_api::export_group;
use golf_modelling_api::export_step;
use golf_modelling_api::export_step_with;
use golf_modelling_api::import_step;

/// How far a point found on a face may be from where the standard's profile puts it, in
/// millimetres: the projection onto a helicoid stops within this.
const ON_FACE: f64 = 1e-6;
/// How far a radius or position read from a part may be from the table's, in millimetres: their
/// rounding.
const RADIUS: f64 = 1e-9;
/// How far apart, as a share of the volume, the volumes of one solid made by two orders of edits
/// may be: the rounding of integrating over faces split in different places.
const SAME_VOLUME: f64 = 1e-9;

/// A copy of the part with its threads modelled.
fn modelled(part: &Part) -> Part {
    let mut part = part.fork().expect("a copy of the part");
    part.model_threads(&[]).expect("the threads modelled");
    part
}

/// The part's one thread.
fn the_thread(part: &Part) -> ModellingThread {
    let threads = part.threads();
    let [thread] = threads.as_slice() else {
        panic!("one thread: {threads:?}");
    };
    *thread
}

/// The threads [`Part::features`] finds in the part.
fn found_threads(part: &Part) -> Vec<Thread> {
    part.features_with_occlusion(0.1, 15., false)
        .expect("the part's features")
        .threads
}

/// Asserts that two parts are one solid made by two orders of edits: the same solids, plane and
/// cylinder faces, and volumes within [`SAME_VOLUME`]. A groove's flanks may be split into a
/// different number of helicoid faces where it was swept in pieces.
fn assert_same_solid(a: &Part, b: &Part, what: &str) {
    let [va, vb] = [a, b].map(|p| p.volume().expect("a volume"));
    assert!((va - vb).abs() <= SAME_VOLUME * va, "{what}: {va} and {vb}");
    assert_eq!(a.num_solids(), b.num_solids(), "{what}");
    let [ka, kb] = [a, b].map(|p| {
        let [planes, cylinders, ..] = face_kinds(p);
        [planes, cylinders]
    });
    assert_eq!(ka, kb, "{what}");
}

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
    assert_iso_flanks_at(part, &Location::IDENTITY, pitch, pitch_radius, ridge, what);
}

/// [`assert_iso_flanks`] for a thread moved by `at`.
fn assert_iso_flanks_at(
    part: &Part,
    at: &Location,
    pitch: f64,
    pitch_radius: f64,
    ridge: f64,
    what: &str,
) {
    let tan = 30_f64.to_radians().tan();
    for r in [
        pitch_radius - 0.2 * pitch,
        pitch_radius,
        pitch_radius + 0.2 * pitch,
    ] {
        let half = pitch / 4. - (r - pitch_radius) * tan;
        for z in [ridge - half, ridge + half] {
            let p = at.point(Point3::new(r, 0., z));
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
    let rod = modelled(&Part::threaded_rod("M6x1", 20., None, None).expect("an M6 rod"));
    assert_one_valid_solid(&rod, "M6 rod");
    assert_eq!(rod.threads(), vec![]);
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
        .tapped_hole(&[at], "M6", None, None, None)
        .expect("an M6 tapped hole");
    // The plate's six sides and the hole's wall, open at both ends.
    assert_eq!(face_kinds(&plate), [6, 1, 0, 7]);
    let plate = modelled(&plate);
    assert_one_valid_solid(&plate, "tapped plate");
    // The groove's flanks run out of both sides of the plate.
    assert_eq!(face_kinds(&plate), [6, 2, 2, 10]);
    // The crests at the basic minor diameter, the roots at the major.
    let [major, pitch_diameter, minor] = m6();
    let radii = cylinder_radii(&plate);
    assert_eq!(radii.len(), 2, "{radii:?}");
    assert!((radii[0] - minor / 2.).abs() <= RADIUS, "{radii:?}");
    assert!((radii[1] - major / 2.).abs() <= RADIUS, "{radii:?}");
    // The hole's flanks are where a rod made at the same location has its own: the two fit.
    let rod = modelled(&Part::threaded_rod("M6", 10., Some(&at), None).expect("an M6 rod"));
    let pitch_radius = pitch_diameter / 2.;
    for ridge in [4., 2., 1.] {
        assert_iso_flanks(&plate, 1., pitch_radius, ridge, "tapped plate");
        assert_iso_flanks(&rod, 1., pitch_radius, ridge, "rod in it");
    }
}

#[test]
fn opposite_blind_taps_have_separate_walls() {
    let mut block = Part::cuboid(20., 20., 30., None).expect("a block");
    let top = located(0., 0., 15.);
    let bottom = (located(0., 0., -15.) * Location::rotation(180., 0., 0.).expect("half turn"))
        .expect("a drill pointing up");
    for at in [top, bottom] {
        block
            .tapped_hole(&[at], "M6", Some(10.), Some(8.), None)
            .expect("a blind tap clear of the opposite tap");
    }
    let walls = block
        .threads()
        .iter()
        .map(|t| {
            let faces = t.faces(&block).expect("thread walls");
            assert_eq!(faces.len(), 1);
            faces[0]
        })
        .collect::<Vec<_>>();
    assert_eq!(walls.len(), 2);
    assert_ne!(walls[0], walls[1]);
}

#[test]
fn opposite_drills_on_one_axis_keep_separate_threads() -> golf_modelling_api::Result<()> {
    let mut part = Part::cuboid(20., 20., 30., None)?;
    let top = located(0., 0., 15.);
    let bottom = (located(0., 0., -15.) * Location::rotation(180., 0., 0.)?)?;
    let options = golf_modelling_api::HoleOptions {
        depth: Some(10.),
        tip_angle: Some(118.),
    };
    let before = part.part().key();
    let error = part
        .tapped_hole(&[bottom], "M6", options, Some(11.), None)
        .expect_err("the point cannot take part of the thread");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!(part.part().key(), before);
    let drill = part.hole(&[top], m6()[2] / 2., options)?;
    let hole = &drill.holes[0];
    let tap = part.tapped_hole(&[bottom], "M6", options, Some(8.), None)?;
    let lower = tap.groups[0].thread.expect("lower tap");
    assert_eq!(tap.groups[0].drill_faces.len(), 2);
    let upper = part
        .thread_with(
            &hole.bore_faces,
            "M6",
            &ThreadOptions {
                start: Some(hole.entry_rim.expect("upper rim")),
                length: Some(7.),
                ..ThreadOptions::default()
            },
        )?
        .groups[0]
        .thread
        .expect("upper tap");
    assert_eq!(part.threads().len(), 2);
    assert_eq!(upper.faces(&part)?.as_slice(), &*hole.bore_faces);
    let lower_faces = lower.faces(&part)?;
    assert_eq!(lower_faces.len(), 1);
    assert!(tap.groups[0].drill_faces.contains(&lower_faces[0]));
    assert_ne!(lower_faces.as_slice(), &*hole.bore_faces);
    for (thread, at, length) in [(upper, top, 7.), (lower, bottom, 8.)] {
        let axis = thread.axis(&part)?;
        assert!((axis.origin() - at.position()).length() <= RADIUS);
        assert!((axis.direction() + at.vector(Vector3::Z)).length() <= RADIUS);
        assert!((thread.length(&part)? - length).abs() <= RADIUS);
    }
    Ok(())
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
            .tapped_hole(&[at], "M8x1", Some(12.), Some(thread_depth), None)
            .expect("a blind M8 fine tapped hole");
        let block = modelled(&block);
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
        .tapped_hole(&[located(0., 0., 10.)], "M8x1", Some(12.), Some(9.), None)
        .expect("a blind M8 fine tapped hole");
    let block = modelled(&block);
    let wall = Point3::new(minor / 2., 0., -1.);
    assert!(off_faces(&block, SurfaceKind::Cylinder, wall) <= ON_FACE);
    let mut block = Part::cuboid(20., 20., 20., None).expect("a block");
    let error = block
        .tapped_hole(&[located(0., 0., 10.)], "M8x1", Some(5.), Some(6.), None)
        .expect_err("a thread deeper than its hole");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    // A thread too short for its run-out is refused, and the block is left without its hole.
    let error = block
        .tapped_hole(&[located(0., 0., 10.)], "M8x1", Some(5.), Some(0.2), None)
        .expect_err("a thread shorter than its run-out");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert_eq!(error.debug_record_keys.len(), 1);
    assert_eq!(error.entities, [None]);
    assert_eq!(&*error.operand_indices, &[None]);
    assert_eq!(block.faces().len(), 6, "{error}");
    assert_eq!(block.threads(), vec![], "{error}");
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
    let block = modelled(&block);
    assert_one_valid_solid(&block, "square-ended tapped hole");
    let (low, high) = helicoid_extent(&block);
    assert!(
        (low + 2.).abs() <= ON_FACE && (high - 7.).abs() <= ON_FACE,
        "{low} to {high}"
    );
}

#[test]
fn an_unturned_shaft_keeps_its_crest_faces_within_the_join_tolerance() {
    let mut shaft = Part::cylinder(4.00000001, 12., None).expect("a shaft");
    let faces = faces_of(&shaft, SurfaceKind::Cylinder);
    shaft.thread(&faces, "M8").expect("an M8 thread");
    let edit = shaft.model_threads(&[]).expect("cut the groove");
    assert!(!edit.groups[0].major_faces.is_empty());
}

#[test]
fn a_class_with_an_allowance_cuts_the_crest_to_its_profile() {
    // A 6 mm shaft threaded M6-6g: g moves the external thread in by 26 micrometres on the
    // diameter, so the crest is turned to 5.974.
    let mut shaft = Part::cylinder(3., 12., None).expect("a shaft");
    let faces = faces_of(&shaft, SurfaceKind::Cylinder);
    shaft.thread(&faces, "M6-6g").expect("an M6-6g thread");
    let shaft = modelled(&shaft);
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
    let screw = Part::threaded_rod(&spec, 40., None, None).expect("a lead screw");
    // The record keeps the starts and the hand.
    let recorded = the_thread(&screw).spec(&screw).expect("the thread's spec");
    assert_eq!(recorded, spec);
    let screw = modelled(&screw);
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
            let off = [SurfaceKind::Helicoid, SurfaceKind::Cylinder]
                .map(|kind| off_faces(&screw, kind, p))
                .into_iter()
                .fold(f64::INFINITY, f64::min);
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
        let bolt = modelled(&bolt);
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
        let bolt = modelled(&bolt);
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
    let bolt = modelled(&bolt);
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
    // The chamfer is cut as the thread is recorded.
    assert_eq!(faces_of(&rod, SurfaceKind::Cone).len(), 1);
    let rod = modelled(&rod);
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
        let mut rod = Part::threaded_rod(outside, length, None, None)
            .unwrap_or_else(|e| panic!("{outside}: {e}"));
        let edit = rod.model_threads(&[]).expect("cut the groove");
        let group = &edit.groups[0];
        assert!(!group.flanks.is_empty(), "{outside}");
        assert!(!group.major_faces.is_empty(), "{outside}");
        assert!(!group.minor_faces.is_empty(), "{outside}");
        assert!(group.run_out.is_empty(), "{outside}");
        assert_one_valid_solid(&rod, outside);
        let mut block = Part::cuboid(30., 30., 10., None).expect("a block");
        block
            .tapped_hole(&[located(0., 0., 5.)], inside, None, None, None)
            .unwrap_or_else(|e| panic!("{inside}: {e}"));
        let block = modelled(&block);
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
    // A custom groove has no designation to record: thread refuses it, and cut_thread cuts it.
    let error = shaft.thread(&faces, &spec).expect_err("a custom groove");
    assert_eq!(
        (error.kind, error.operation, error.message.as_str()),
        (
            ErrorKind::InvalidArgument,
            "thread",
            "a custom groove has no designation to record: cut it with cut_thread"
        )
    );
    let mut finished = Part::cylinder(10., 40., None).expect("shaft");
    let sides = faces_of(&finished, SurfaceKind::Cylinder);
    let end = finished
        .cut_thread(
            &sides,
            &spec,
            &ThreadOptions {
                ends: [Some(ThreadEnd::Chamfer), None],
                ..Default::default()
            },
        )
        .expect("chamfered custom groove");
    assert_eq!(
        end.groups[0].chamfer_faces,
        faces_of(&finished, SurfaceKind::Cone)
    );
    assert!(!end.groups[0].chamfer_faces.is_empty());
    let changes = shaft
        .cut_thread(&faces, &spec, &ThreadOptions::default())
        .expect("the groove cut");
    assert_eq!(changes.changes.dropped_threads, vec![]);
    assert_eq!(changes.groups.len(), 1);
    assert_eq!(changes.groups[0].flanks.len(), 4);
    assert_eq!(changes.groups[0].thread, None);
    assert_eq!(shaft.threads(), vec![]);
    assert_one_valid_solid(&shaft, "square-threaded shaft");
    let radii = cylinder_radii(&shaft);
    assert!((radii[0] - 8.).abs() <= RADIUS, "{radii:?}");
    let error = shaft
        .cut_thread(
            &faces_of(&shaft, SurfaceKind::Cylinder)[..1],
            "M6",
            &ThreadOptions::default(),
        )
        .expect_err("a standard thread");
    assert_eq!(
        (error.operation, error.message.as_str()),
        (
            "cut_thread",
            "M6 is a standard thread: record it with thread, then cut it with model_threads"
        )
    );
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
fn threading_validates_each_successor_of_a_split_face_once() {
    let mut rod = Part::cylinder(3., 10., None).expect("M6 blank");
    let side = faces_of(&rod, SurfaceKind::Cylinder)[0];
    rod.split(&Plane::XY, Keep::Both)
        .expect("two separate halves");
    let halves = side.resolve(&rod).expect("the two cylinder walls");
    assert_eq!(halves.len(), 2);
    let error = rod
        .thread(&[side, halves[0]], "M6")
        .expect_err("disconnected cylinders");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!(
        error.entities,
        [Some(halves[0].into()), Some(halves[1].into())]
    );
    assert_eq!(side.resolve(&rod).expect("the unchanged halves"), halves);
}

#[test]
fn threading_names_the_removed_selection() {
    let mut rod = Part::cylinder(3., 10., None).expect("M6 blank");
    let side = faces_of(&rod, SurfaceKind::Cylinder)[0];
    let cap = faces_of(&rod, SurfaceKind::Plane)[0];
    rod.bodies()[0].remove(&mut rod).expect("remove the body");
    let error = rod
        .thread(&[side, cap], "M6")
        .expect_err("deleted cylinder");
    assert_eq!(error.kind, ErrorKind::NotFound);
    assert_eq!(error.entities, [Some(side.into()), Some(cap.into())]);
    assert_eq!(&*error.operand_indices, &[Some(0), Some(0)]);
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
    let other = Part::cylinder(4., 10., None).expect("other rod");
    let edge = other.edges()[0];
    let wrong = rod
        .thread_with(
            &faces,
            "M8",
            &ThreadOptions {
                start: Some(edge),
                ..Default::default()
            },
        )
        .expect_err("another rod");
    assert_eq!(
        (wrong.kind, wrong.operation),
        (ErrorKind::WrongPart, "thread")
    );
    assert_eq!(wrong.entities, [Some(edge.into())]);
    let error = rod.thread(&planes[..1], "M8").expect_err("a plane");
    assert_eq!(
        (error.kind, error.operation, error.message.clone()),
        (
            ErrorKind::InvalidArgument,
            "thread",
            format!(
                "the faces to thread must make one cylinder, or one cone for a taper thread: {} \
                 is a plane",
                planes[0].debug_record_key()
            )
        )
    );
    assert_eq!(error.debug_record_keys, vec![planes[0].debug_record_key()]);
    assert_eq!(error.entities, [Some(planes[0].into())]);
    // thread_with's errors name the operation Python and JavaScript call it by.
    let error = rod
        .thread_with(&planes[..1], "M8", &ThreadOptions::default())
        .expect_err("a plane");
    assert_eq!(error.operation, "thread");
    let error = rod.thread(&faces, "R1/4").expect_err("a taper thread");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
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
        .cut_thread(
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

/// An M6 rod from z = -10 to 10, chamfered 0.6 at both ends, below the thread's root.
fn chamfer_rod_ends(rod: &mut Part) {
    let side = cylinder_faces(rod, 3.);
    let ends = [circles_at(rod, &side, -10.), circles_at(rod, &side, 10.)].concat();
    assert_eq!(ends.len(), 2);
    rod.chamfer(&ends, 0.6).expect("chamfered ends");
}

#[test]
fn a_chamfered_rod_is_threaded_through_its_chamfers() {
    // Chamfered, then threaded; and threaded, then chamfered: either way the groove runs out
    // through the chamfers' cones.
    let mut before = Part::cylinder(3., 20., None).expect("a rod");
    chamfer_rod_ends(&mut before);
    // Both with a ridge through (3, 0, 0), as the chamfer moves the end the thread starts from.
    let options = ThreadOptions {
        through: Some(Point3::new(3., 0., 0.)),
        ..ThreadOptions::default()
    };
    let side = cylinder_faces(&before, 3.);
    before
        .thread_with(&side, "M6", &options)
        .expect("an M6 thread through the chamfers");
    let mut after = Part::cylinder(3., 20., None).expect("a rod");
    let side = cylinder_faces(&after, 3.);
    after
        .thread_with(&side, "M6", &options)
        .expect("an M6 thread");
    chamfer_rod_ends(&mut after);
    assert_eq!(the_thread(&after).faces(&after).expect("faces").len(), 1);
    for rod in [&before, &after] {
        let rod = modelled(rod);
        assert_one_valid_solid(&rod, "chamfered M6 rod");
        assert_eq!(faces_of(&rod, SurfaceKind::Cone).len(), 2);
        // The cones run from radius 3 at z = ±9.4 to 2.4 at ±10; the groove's flanks go on into
        // them to its root.
        let reach = 12.4 - m6()[2] / 2.;
        let (low, high) = helicoid_extent(&rod);
        assert!(
            (low + reach).abs() <= ON_FACE && (high - reach).abs() <= ON_FACE,
            "{low} to {high}"
        );
    }
    assert_same_solid(
        &modelled(&before),
        &modelled(&after),
        "chamfered first or last",
    );
}

/// Countersinks the mouths of the plate's bore of `radius` at `z`, 0.8 deep.
fn countersink(plate: &mut Part, radius: f64, z: &[f64]) {
    let bore = cylinder_faces(plate, radius);
    let mouths = z
        .iter()
        .flat_map(|&z| circles_at(plate, &bore, z))
        .collect::<Vec<_>>();
    assert_eq!(mouths.len(), z.len());
    plate.chamfer(&mouths, 0.8).expect("countersunk mouths");
}

#[test]
fn a_countersunk_hole_is_threaded_through_its_countersink() {
    let minor = m6()[2] / 2.;
    // Countersunk, then threaded.
    let mut before = Part::cuboid(20., 20., 10., None).expect("a plate");
    before
        .hole(&[located(0., 0., 5.)], minor, None)
        .expect("a hole");
    countersink(&mut before, minor, &[5.]);
    let bore = cylinder_faces(&before, minor);
    before
        .thread(&bore, "M6")
        .expect("an M6 thread through the countersink");
    // Tapped, then countersunk: the thread's end follows the cylinder's into the countersink.
    let mut after = Part::cuboid(20., 20., 10., None).expect("a plate");
    after
        .tapped_hole(&[located(0., 0., 5.)], "M6", None, None, None)
        .expect("an M6 tapped hole");
    countersink(&mut after, minor, &[5.]);
    for plate in [&before, &after] {
        let plate = modelled(plate);
        assert_one_valid_solid(&plate, "countersunk tapped plate");
        assert_eq!(faces_of(&plate, SurfaceKind::Cone).len(), 1);
        // The cone runs from the bore at z = 4.2 out at 45°; the groove's flanks go on into it to
        // its root, at the major radius 3.
        let (_, high) = helicoid_extent(&plate);
        assert!((high - (4.2 + 3. - minor)).abs() <= ON_FACE, "{high}");
    }
    assert_same_solid(
        &modelled(&before),
        &modelled(&after),
        "countersunk first or last",
    );
}

#[test]
fn a_short_bore_chamfered_at_both_ends_is_threaded_into_both_chamfers() {
    // A plate 4 thick, its M6 hole countersunk 0.8 at both mouths: 2.4 of cylinder is left, and
    // the thread runs past it into both cones, whether they are cut before the thread or after.
    let minor = m6()[2] / 2.;
    let mut before = Part::cuboid(20., 20., 4., None).expect("a plate");
    before
        .hole(&[located(0., 0., 2.)], minor, None)
        .expect("a hole");
    countersink(&mut before, minor, &[2., -2.]);
    let bore = cylinder_faces(&before, minor);
    before.thread(&bore, "M6").expect("an M6 thread");
    let mut after = Part::cuboid(20., 20., 4., None).expect("a plate");
    after
        .tapped_hole(&[located(0., 0., 2.)], "M6", None, None, None)
        .expect("an M6 tapped hole");
    countersink(&mut after, minor, &[2., -2.]);
    let thread = the_thread(&after);
    let [from, to] = thread.band(&after).expect("the band");
    assert!(((to - from) - 2.4).abs() <= RADIUS, "{from} to {to}");
    for plate in [&before, &after] {
        let plate = modelled(plate);
        assert_one_valid_solid(&plate, "short tapped bore");
        assert_eq!(faces_of(&plate, SurfaceKind::Cone).len(), 2);
        // Each cone starts at the bore 1.2 from the middle; the flanks reach the major radius 3
        // in it.
        let reach = 1.2 + 3. - minor;
        let (low, high) = helicoid_extent(&plate);
        assert!(
            (low + reach).abs() <= ON_FACE && (high - reach).abs() <= ON_FACE,
            "{low} to {high}"
        );
    }
    assert_same_solid(
        &modelled(&before),
        &modelled(&after),
        "chamfered first or last",
    );
}

#[test]
fn tapping_after_clearance_keeps_location_order() {
    let mut plate = Part::cuboid(40., 20., 10., None).expect("plate");
    let tap = |plate: &mut Part, y| {
        plate
            .tapped_hole(
                &[located(8., y, 5.), located(-8., y, 5.)],
                "M4",
                None,
                None,
                Some(ThreadEnd::Chamfer),
            )
            .expect("two taps")
    };
    tap(&mut plate, -5.);
    let old = plate.threads();
    plate
        .bore_clearance(&plate.threads(), ClearanceFit::Medium)
        .expect("free both slots");
    for error in [
        plate.model_threads(&old).expect_err("removed threads"),
        plate
            .bore_clearance(&old, ClearanceFit::Medium)
            .expect_err("removed threads"),
    ] {
        assert_eq!(error.kind, ErrorKind::NotFound);
        assert_eq!(error.entities, [Some(old[0].into()), Some(old[1].into())]);
    }
    let edit = tap(&mut plate, 5.);
    assert_eq!(edit.groups.len(), 2);
    for (group, x) in edit.groups.iter().zip([8., -8.]) {
        assert_eq!(
            group
                .thread
                .expect("tap")
                .axis(&plate)
                .expect("axis")
                .origin()
                .x,
            x
        );
        assert_eq!(group.drill_faces.len(), 1);
        assert_eq!(group.chamfer_faces.len(), 1);
        for face in [group.drill_faces[0], group.chamfer_faces[0]] {
            let axis = face.axis(&plate).expect("face").expect("cylinder or cone");
            assert!((axis.origin().x - x).abs() <= ON_FACE);
        }
    }
}

#[test]
fn a_threaded_rod_follows_its_location() {
    // A rod along x, threaded about its own axis.
    let at = Location::about(&Axis::Y, 90.).expect("a location");
    let rod = modelled(&Part::threaded_rod("M5", 10., Some(&at), None).expect("a rod along x"));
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
        let shaft = modelled(&shaft);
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
        let block = modelled(&block);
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

/// A rod of radius 3 from z = -10 to 10 with an M6 thread recorded over all of it, from its
/// lower end.
fn threaded_m6_rod() -> Part {
    let mut rod = Part::cylinder(3., 20., None).expect("a rod");
    let side = cylinder_faces(&rod, 3.);
    let tip = circles_at(&rod, &side, -10.)[0];
    rod.thread_with(
        &side,
        "M6",
        &ThreadOptions {
            start: Some(tip),
            ..ThreadOptions::default()
        },
    )
    .expect("an M6 thread");
    rod
}

/// `rod`, modelled, then edited by `edit`.
fn cut_first(rod: &Part, edit: impl FnOnce(&mut Part)) -> Part {
    let mut part = modelled(rod);
    edit(&mut part);
    part
}

/// `rod` edited by `edit`, then modelled.
fn cut_last(rod: &Part, edit: impl FnOnce(&mut Part)) -> Part {
    let mut part = rod.fork().expect("a copy");
    edit(&mut part);
    modelled(&part)
}

#[test]
fn a_threaded_rod_records_its_thread_on_a_plain_cylinder() {
    let rod = Part::threaded_rod("M6x1", 20., None, None).expect("an M6 rod");
    assert_one_valid_solid(&rod, "M6 rod");
    assert_eq!(face_kinds(&rod), [2, 1, 0, 3]);
    let volume = rod.volume().expect("a volume");
    let plain = std::f64::consts::PI * 9. * 20.;
    assert!((volume - plain).abs() <= SAME_VOLUME * plain, "{volume}");
    let thread = the_thread(&rod);
    assert_eq!(
        thread.spec(&rod).expect("a spec").designation().as_deref(),
        Some("M6")
    );
    assert_eq!(thread.side(&rod).expect("a side"), ThreadSide::External);
    assert_eq!(thread.faces(&rod).expect("faces"), cylinder_faces(&rod, 3.));
    let length = thread.length(&rod).expect("a length");
    assert!((length - 20.).abs() <= RADIUS, "{length}");
}

#[test]
fn a_part_keeps_its_threads_modelled_apart() {
    let rod = Part::threaded_rod("M6", 20., None, None).expect("an M6 rod");
    let first = rod.with_threads_modelled().expect("the rod modelled");
    let again = rod.with_threads_modelled().expect("the rod modelled again");
    assert_eq!(face_kinds(&first), face_kinds(&again));
    assert_eq!(first.volume().ok(), again.volume().ok());
    assert_eq!(first.volume().ok(), modelled(&rod).volume().ok());
    assert_eq!(first.threads(), vec![]);
    // The rod itself keeps its plain cylinder and its record.
    assert_eq!(face_kinds(&rod), [2, 1, 0, 3]);
    assert_eq!(rod.threads().len(), 1);
}

#[test]
fn a_chamfer_at_an_end_that_is_not_open_is_refused_at_once() {
    let (mut bolt, shank) = bolt();
    let faces = bolt.faces().len();
    let error = bolt
        .thread_with(
            &shank,
            "M6",
            &ThreadOptions {
                ends: [None, Some(ThreadEnd::Chamfer)],
                ..ThreadOptions::default()
            },
        )
        .expect_err("a chamfer against the head");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert_eq!(bolt.threads(), vec![]);
    assert_eq!(bolt.faces().len(), faces);
}

#[test]
fn a_cross_hole_through_a_thread_leaves_it_and_cuts_as_before() {
    let rod = threaded_m6_rod();
    let cross_hole = |part: &mut Part| {
        let hole = Part::cylinder(
            1.,
            10.,
            Some(&Location::about(&Axis::X, 90.).expect("a turn")),
        )
        .expect("a pin");
        part.cut(&hole).expect("a cross-hole");
    };
    let mut drilled = rod.fork().expect("a copy");
    cross_hole(&mut drilled);
    assert_eq!(drilled.threads().len(), 1);
    assert_same_solid(
        &cut_first(&rod, cross_hole),
        &cut_last(&rod, cross_hole),
        "cross-hole",
    );
}

#[test]
fn a_collar_over_a_thread_splits_it_and_stops_its_grooves_square() {
    let rod = threaded_m6_rod();
    let collar = |part: &mut Part| {
        part.fuse(&Part::cylinder(5., 4., None).expect("a collar"))
            .expect("the collar on the rod");
    };
    let mut collared = rod.fork().expect("a copy");
    collar(&mut collared);
    let [thread] = &found_threads(&collared)[..] else {
        panic!("one thread");
    };
    assert_eq!(
        (thread.kind, thread.major_faces.len()),
        (ThreadKind::Cosmetic, 2)
    );
    let last = cut_last(&rod, collar);
    assert_one_valid_solid(&last, "collared rod");
    // No groove under the collar, from z = -2 to 2.
    faces_of(&last, SurfaceKind::Helicoid).iter().for_each(|f| {
        let (a, b) = f.extent_along(&last, &Axis::Z).expect("an extent");
        assert!(b <= -2. + ON_FACE || a >= 2. - ON_FACE, "{a} to {b}");
    });
    assert_same_solid(&cut_first(&rod, collar), &last, "collar");
}

#[test]
fn a_rod_lengthened_on_its_axis_keeps_its_thread_short() {
    // The M6 thread from z = -10 to 10, then the rod fused with one of its radius up to z = 20.
    let mut rod = threaded_m6_rod();
    rod.fuse(&Part::cylinder(3., 10., Some(&located(0., 0., 15.))).expect("a rod"))
        .expect("a longer rod");
    let thread = the_thread(&rod);
    let length = thread.length(&rod).expect("a length");
    assert!((length - 20.).abs() <= RADIUS, "{length}");
    // Modelled, the thread now ends inside the cylinder, so it runs out before z = 10.
    let rod = modelled(&rod);
    assert_one_valid_solid(&rod, "lengthened rod");
    let short = run_out_short(
        &ThreadSpec::named("M6").expect("M6"),
        ThreadSide::External,
        30.,
    );
    let (_, high) = helicoid_extent(&rod);
    assert!((high - (10. - short)).abs() <= ON_FACE, "{high}");
}

#[test]
fn a_thread_to_its_cylinder_s_ends_has_one_band_in_every_reader() {
    // The M6 thread runs to both ends of the rod, z = -10 and 10. The rod is then made longer
    // past z = 10 and cut off at z = -6: the thread keeps its upper end and follows the cut.
    let mut rod = threaded_m6_rod();
    rod.fuse(&Part::cylinder(3., 10., Some(&located(0., 0., 15.))).expect("a rod"))
        .expect("a longer rod");
    let plane = Plane::new(Point3::new(0., 0., -6.), Vector3::X, Vector3::Z).expect("a plane");
    rod.split(&plane, Keep::Above).expect("the rod cut short");
    let thread = the_thread(&rod);
    let band = thread.band(&rod).expect("a band");
    let axis = thread.axis(&rod).expect("an axis");
    let z = band.map(|at| axis.origin().z + at * axis.direction().z);
    assert!(
        (z[0] + 6.).abs() <= RADIUS && (z[1] - 10.).abs() <= RADIUS,
        "{z:?}"
    );

    let group = Group {
        name: String::new(),
        members: vec![Member::Part(Arc::new(rod.fork().expect("a copy")))],
    };
    let bytes = golf_modelling_api::export_transfer(&group, 0.1, 15.).expect("a transfer file");
    let golf_transfer::File::Model { model } =
        golf_transfer::File::from_bytes(&bytes).expect("the file read")
    else {
        panic!("a model");
    };
    let [row] = &model.parts[0].threads[..] else {
        panic!("one thread row");
    };
    assert_eq!(row.extent, band);

    let [found] = &found_threads(&rod)[..] else {
        panic!("one thread found");
    };
    assert_eq!(found.length, band[1] - band[0]);

    let text = export_step(&[&rod]).expect("the rod written");
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read back");
    assert_same_threads(&thread_facts(&read.parts[0]), &thread_facts(&rod), "STEP");
}

#[test]
fn a_thread_split_across_its_axis_is_open_at_the_cut() {
    let rod = threaded_m6_rod();
    let split = |part: &mut Part| {
        part.split(&Plane::XY, Keep::Both)
            .expect("the rod split in two");
    };
    let mut halves = rod.fork().expect("a copy");
    split(&mut halves);
    assert_eq!(the_thread(&halves).faces(&halves).expect("faces").len(), 2);
    let last = cut_last(&rod, split);
    assert_eq!(last.num_solids(), 2);
    assert_same_solid(&cut_first(&rod, split), &last, "split across");
}

#[test]
fn a_thread_split_along_its_axis_is_cut_on_the_half_left() {
    let rod = threaded_m6_rod();
    let split = |part: &mut Part| {
        let plane = Plane::new(Point3::ZERO, Vector3::Y, Vector3::X).expect("a plane");
        part.split(&plane, Keep::Above).expect("half the rod");
    };
    let last = cut_last(&rod, split);
    assert_one_valid_solid(&last, "half rod");
    assert_same_solid(&cut_first(&rod, split), &last, "split along");
}

#[test]
fn a_mirrored_thread_keeps_its_hand() {
    let rod = threaded_m6_rod();
    let mirror = |part: &mut Part| {
        part.mirror_by(&Plane::new(Point3::ZERO, Vector3::Y, Vector3::X).expect("a plane"))
            .expect("the rod mirrored");
    };
    let mut mirrored = rod.fork().expect("a copy");
    mirror(&mut mirrored);
    let spec = the_thread(&mirrored).spec(&mirrored).expect("a spec");
    assert_eq!(spec.hand(), Hand::Right);
    let hands = |part: &Part| {
        found_threads(part)
            .iter()
            .map(|t| (t.kind, t.hand))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        hands(&cut_last(&rod, mirror)),
        [(ThreadKind::Modelled, Some(Hand::Right))]
    );
    // A thread modelled first is mirrored with its part.
    assert_eq!(
        hands(&cut_first(&rod, mirror)),
        [(ThreadKind::Modelled, Some(Hand::Left))]
    );
}

#[test]
fn a_pattern_of_threaded_studs_fused_to_a_plate_keeps_each_thread_in_place() {
    // M6 studs from z = -5 to 5 at three places, on a plate whose top is at z = -5.
    let stud = Part::threaded_rod("M6", 10., None, None).expect("a stud");
    let places = [(-10., 0.), (10., 0.), (0., 10.)];
    let studs = stud
        .placed_at(&places.map(|(x, y)| located(x, y, 0.)))
        .expect("the studs placed");
    let mut plate = Part::cuboid(30., 30., 4., Some(&located(0., 0., -7.))).expect("a plate");
    plate.fuse_all(&studs).expect("the studs on the plate");
    let threads = plate.threads();
    assert_eq!(threads.len(), 3);
    for (thread, (x, y)) in threads.iter().zip(places) {
        let axis = thread.axis(&plate).expect("an axis");
        assert!(
            (axis.origin() - Point3::new(x, y, 0.)).length() <= RADIUS,
            "{axis:?}"
        );
    }
    let plate = modelled(&plate);
    assert_one_valid_solid(&plate, "plate with studs");
    assert_eq!(plate.threads(), vec![]);
    // Each stud's ridge crosses its own xy plane on its +x, as a stud made there would.
    let pitch_radius = m6()[1] / 2.;
    for (x, y) in places {
        for ridge in [0., 3.] {
            assert_iso_flanks_at(&plate, &located(x, y, 0.), 1., pitch_radius, ridge, "stud");
        }
    }
}

#[test]
fn a_moved_thread_moves_its_ridges() {
    // The thread's ridge passes through (3, 0, 0.3); the rod is turned a quarter about z and
    // moved.
    let mut rod = Part::cylinder(3., 20., None).expect("a rod");
    let side = cylinder_faces(&rod, 3.);
    rod.thread_with(
        &side,
        "M6",
        &ThreadOptions {
            through: Some(Point3::new(3., 0., 0.3)),
            ..ThreadOptions::default()
        },
    )
    .expect("an M6 thread");
    let moved = (located(5., 3., 2.) * Location::about(&Axis::Z, 90.).expect("a quarter turn"))
        .expect("a location");
    rod.move_by(&moved).expect("the rod moved");
    let rod = modelled(&rod);
    let pitch_radius = m6()[1] / 2.;
    for ridge in [0.3, 2.3, -3.7] {
        assert_iso_flanks_at(&rod, &moved, 1., pitch_radius, ridge, "moved rod");
    }
}

#[test]
fn a_thread_whose_cylinder_is_removed_is_dropped() {
    // The rod turned down below the thread: no face is left on its cylinder.
    let mut rod = threaded_m6_rod();
    let thread = the_thread(&rod);
    let mut tube = Part::cylinder(5., 30., None).expect("a tool");
    tube.hole(&[located(0., 0., 15.)], 2.5, None)
        .expect("its bore");
    rod.cut(&tube).expect("the rod turned down");
    assert_eq!(rod.threads(), vec![]);
    let record = rod.debug_record().expect("a record");
    assert_eq!(
        record
            .dropped_threads
            .iter()
            .map(|d| d.from)
            .collect::<Vec<_>>(),
        [thread.debug_record_key()]
    );
    assert_eq!(thread.resolve(&rod).expect("resolved"), vec![]);
    let error = rod.model_threads(&[thread]).expect_err("a dropped thread");
    assert_eq!(error.kind, ErrorKind::NotFound, "{error}");
    // A tapped hole whose bore is filled.
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    plate
        .tapped_hole(&[located(0., 0., 5.)], "M6", None, None, None)
        .expect("a tapped hole");
    let bore = faces_of(&plate, SurfaceKind::Cylinder);
    plate.remove_faces(&bore).expect("the hole filled");
    assert_eq!(plate.threads(), vec![]);
    assert_eq!(
        plate
            .debug_record()
            .expect("a record")
            .dropped_threads
            .len(),
        1
    );
}

#[test]
fn a_thread_moved_off_its_cylinder_or_scaled_is_dropped() {
    let rod = threaded_m6_rod();
    let mut grown = rod.fork().expect("a copy");
    grown.offset(0.5).expect("the rod grown");
    assert_eq!(grown.threads(), vec![]);
    let scaled = rod.scaled(2.).expect("the rod scaled");
    assert_eq!(scaled.threads(), vec![]);
}

/// A shaft of radius 3 from z = -15 to 15 with an M6 thread 10 long from its lower end and an
/// M6x0.75 thread 10 long from its upper end, each stopped square at its inner end.
fn two_threaded_shaft() -> Part {
    let mut shaft = Part::cylinder(3., 30., None).expect("a shaft");
    for (spec, z) in [("M6", -15.), ("M6x0.75", 15.)] {
        let side = cylinder_faces(&shaft, 3.);
        let start = circles_at(&shaft, &side, z)[0];
        shaft
            .thread_with(
                &side,
                spec,
                &ThreadOptions {
                    start: Some(start),
                    length: Some(10.),
                    ends: [None, Some(ThreadEnd::Through)],
                    ..ThreadOptions::default()
                },
            )
            .expect("a thread");
    }
    shaft
}

fn designations(threads: &[Thread]) -> Vec<(ThreadKind, Option<String>)> {
    threads
        .iter()
        .map(|t| (t.kind, t.designation.clone()))
        .collect()
}

#[test]
fn two_threads_on_one_shaft_are_kept_and_modelled_apart() {
    let shaft = two_threaded_shaft();
    assert_eq!(shaft.threads().len(), 2);
    let both = modelled(&shaft);
    assert_one_valid_solid(&both, "two threads");
    let mut found = designations(&found_threads(&both));
    found.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(
        found,
        [
            (ThreadKind::Modelled, Some("M6".to_owned())),
            (ThreadKind::Modelled, Some("M6x0.75".to_owned()))
        ]
    );
}

#[test]
fn modelling_one_thread_leaves_the_other_recorded() {
    let mut shaft = two_threaded_shaft();
    let first = shaft.threads()[0];
    let spec = first.spec(&shaft).expect("a spec");
    shaft.model_threads(&[first]).expect("one thread modelled");
    let left = the_thread(&shaft);
    assert_ne!(left.spec(&shaft).expect("a spec"), spec);
    let mut found = designations(&found_threads(&shaft));
    found.sort_by(|a, b| a.1.cmp(&b.1));
    let names = ["M6", "M6x0.75"].map(|n| ThreadSpec::named(n).expect("a spec"));
    let [cut, recorded] = match names[0] == spec {
        true => names,
        false => [names[1].clone(), names[0].clone()],
    };
    let mut expected = vec![
        (ThreadKind::Modelled, cut.designation()),
        (ThreadKind::Cosmetic, recorded.designation()),
    ];
    expected.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(found, expected);
}

#[test]
fn a_thread_whose_cylinder_is_cut_short_ends_open_at_the_cut() {
    // 10 of thread from z = -10, running out at 0; the shaft then cut off at z = -3.
    let mut shaft = Part::cylinder(3., 20., None).expect("a shaft");
    let side = cylinder_faces(&shaft, 3.);
    let tip = circles_at(&shaft, &side, -10.)[0];
    shaft
        .thread_with(
            &side,
            "M6",
            &ThreadOptions {
                start: Some(tip),
                length: Some(10.),
                ..ThreadOptions::default()
            },
        )
        .expect("a thread");
    let cut_off = |part: &mut Part| {
        let plane = Plane::new(Point3::new(0., 0., -3.), Vector3::X, Vector3::Z).expect("a plane");
        part.split(&plane, Keep::Below)
            .expect("the shaft cut short");
    };
    let last = cut_last(&shaft, cut_off);
    assert_one_valid_solid(&last, "short shaft");
    let (_, high) = helicoid_extent(&last);
    assert!((high + 3.).abs() <= ON_FACE, "{high}");
    assert_same_solid(&cut_first(&shaft, cut_off), &last, "cut short");
}

#[test]
fn a_thread_through_a_thin_wall_is_recorded_and_refused_when_modelled() {
    // A tube 0.4 thick under a two-start M6 thread 0.54 deep: its grooves would cut the tube into
    // two strips.
    let mut tube = Part::cylinder(3., 10., None).expect("a tube");
    tube.hole(&[located(0., 0., 5.)], 2.6, None)
        .expect("a bore");
    let outside = cylinder_faces(&tube, 3.);
    // Its ends do not cover the groove's root, so the thread stops square at them.
    tube.thread_with(
        &outside,
        "M6xPh2P1",
        &ThreadOptions {
            ends: [Some(ThreadEnd::Through); 2],
            ..ThreadOptions::default()
        },
    )
    .expect("the thread recorded");
    let thread = the_thread(&tube);
    let (faces, volume) = (tube.faces().len(), tube.volume().expect("a volume"));
    let error = tube
        .model_threads(&[])
        .expect_err("a groove through the wall");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(error.message.contains("cuts through a wall"), "{error}");
    assert!(
        error.debug_record_keys.contains(&thread.debug_record_key()),
        "{error:?}"
    );
    assert_eq!(tube.threads(), vec![thread]);
    assert_eq!(tube.faces().len(), faces);
    assert_eq!(tube.volume().ok(), Some(volume));
}

#[test]
fn a_thread_s_handle_names_it_and_models_it_alone() {
    let mut shaft = Part::cylinder(3., 20., None).expect("a shaft");
    let side = cylinder_faces(&shaft, 3.);
    let [low, high] = [-10., 10.].map(|z| circles_at(&shaft, &side, z)[0]);
    let mut thread_from = |start: ModellingEdge| {
        let options = ThreadOptions {
            start: Some(start),
            length: Some(6.),
            ..ThreadOptions::default()
        };
        shaft
            .thread_with(&side, "M6", &options)
            .expect("an M6 thread")
            .groups[0]
            .thread
            .expect("recorded thread")
    };
    let first = thread_from(low);
    let second = thread_from(high);
    assert_eq!(shaft.threads(), vec![first, second]);
    assert_eq!(first.resolve(&shaft).expect("resolved"), vec![first]);
    shaft.model_threads(&[first]).expect("the first modelled");
    assert_eq!(shaft.threads(), vec![second]);
    assert_eq!(first.resolve(&shaft).expect("resolved"), vec![]);
    // Only the lower thread, from z = -10 to -4, is cut: it runs out at -4.
    let short = run_out_short(
        &ThreadSpec::named("M6").expect("M6"),
        ThreadSide::External,
        30.,
    );
    let (_, high) = helicoid_extent(&shaft);
    assert!((high - (-4. - short)).abs() <= ON_FACE, "{high}");

    let mut plate = Part::cuboid(30., 20., 10., None).expect("a plate");
    let holes = plate
        .tapped_hole(
            &[located(8., 0., 5.), located(-8., 0., 5.)],
            "M6",
            None,
            None,
            None,
        )
        .expect("two tapped holes");
    assert_eq!(holes.groups.len(), 2);
    let x = holes
        .groups
        .iter()
        .map(|group| group.thread.expect("recorded thread"))
        .map(|t| t.axis(&plate).expect("an axis").origin().x)
        .collect::<Vec<_>>();
    assert_eq!(x, [8., -8.]);
    let [a, b] = holes.groups.as_slice() else {
        panic!("two groups")
    };
    let a = a.thread.expect("first");
    let b = b.thread.expect("second");
    let cut = plate
        .model_threads(&[b, a, b])
        .expect("two physical grooves");
    assert_eq!(cut.groups.len(), 3);
    assert_eq!(cut.groups[0], cut.groups[2]);
    assert_eq!(cut.changes.removed.threads.len(), 2);
    for (group, x) in cut.groups.iter().zip([-8., 8., -8.]) {
        assert_eq!(group.flanks.len(), 2);
        assert_eq!(group.major_faces.len(), 1);
        assert_eq!(group.minor_faces.len(), 1);
        let axis = group.major_faces[0]
            .axis(&plate)
            .expect("live face")
            .expect("cylinder");
        assert!((axis.origin().x - x).abs() <= RADIUS);
    }
    let empty = plate.model_threads(&[]).expect("all already modelled");
    assert_eq!(empty, golf_modelling_api::ThreadEdit::default());
}

#[test]
fn features_report_cosmetic_threads_and_the_holes_they_tap() {
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    plate
        .tapped_hole(&[located(0., 0., 5.)], "M6-6H", None, None, None)
        .expect("a tapped hole");
    let found = plate
        .features_with_occlusion(0.1, 15., false)
        .expect("the plate's features");
    let [thread] = &found.threads[..] else {
        panic!("one thread: {:?}", found.threads);
    };
    let spec = ThreadSpec::named("M6-6H").expect("M6-6H");
    let bore = cylinder_faces(
        &plate,
        plate.threads()[0].faces(&plate).expect("faces")[0]
            .radius(&plate)
            .expect("a face")
            .expect("a radius"),
    );
    assert_eq!(thread.kind, ThreadKind::Cosmetic);
    assert_eq!(thread.designation, spec.designation());
    assert_eq!(
        (thread.side, thread.hand, thread.pitch, thread.starts),
        (ThreadSide::Internal, Some(Hand::Right), Some(1.), Some(1))
    );
    assert_eq!(
        (&thread.major_faces, &thread.minor_faces, &thread.flanks),
        (&vec![], &bore, &vec![])
    );
    assert!((thread.length - 10.).abs() <= RADIUS, "{}", thread.length);
    let [hole] = &found.holes[..] else {
        panic!("one hole: {:?}", found.holes);
    };
    assert_eq!(hole.thread.as_ref(), Some(thread));
    assert_eq!(
        thread.cosmetic,
        Some(plate.threads()[0]),
        "the record the thread was read from"
    );
    // Modelled, it is found from its faces, without its class.
    assert_eq!(
        designations(&found_threads(&modelled(&plate))),
        [(ThreadKind::Modelled, Some("M6".to_owned()))]
    );
}

/// A plate from z = -5 to 5 with a tapped hole of `spec` through it about the z axis, and the
/// radius of the hole's plain cylinder.
fn tapped_plate(spec: &str) -> (Part, f64) {
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    plate
        .tapped_hole(&[located(0., 0., 5.)], spec, None, None, None)
        .expect("a tapped hole");
    let radius = thread_radius(&plate);
    (plate, radius)
}

/// The radius of the cylinder of the part's one thread.
fn thread_radius(part: &Part) -> f64 {
    let faces = the_thread(part).faces(part).expect("the thread's faces");
    faces[0]
        .radius(part)
        .expect("a face")
        .expect("a cylinder's radius")
}

/// The volume between two coaxial cylinders over `length`.
fn annulus(outer: f64, inner: f64, length: f64) -> f64 {
    std::f64::consts::PI * (outer * outer - inner * inner) * length
}

#[test]
fn a_rod_in_a_tapped_hole_of_its_size_and_pitch_is_a_thread_fit_not_a_clash() {
    let (plate, hole) = tapped_plate("M6-6H");
    // The rod runs 10 past each side of the plate.
    let rod = Part::threaded_rod("M6-6g", 30., None, None).expect("an M6 rod");
    let fit = annulus(thread_radius(&rod), hole, 10.);
    for (a, b) in [(&plate, &rod), (&rod, &plate)] {
        let clash = a.overlap(b, None).expect("an overlap");
        assert_eq!(
            (
                clash.method,
                clash.regions.len(),
                clash.volume,
                clash.thread_fits.len()
            ),
            (DiffMethod::Exact, 0, 0., 1)
        );
        let found = &clash.thread_fits[0];
        assert_eq!(
            found.threads.map(|t| t.debug_record_key()),
            [
                the_thread(a).debug_record_key(),
                the_thread(b).debug_record_key()
            ]
        );
        assert_eq!(found.regions.len(), 1);
        assert!(
            (found.volume - fit).abs() <= SAME_VOLUME * fit,
            "{} for {fit}",
            found.volume
        );
    }
}

#[test]
fn a_rod_in_a_tapped_hole_of_another_size_pitch_hand_or_starts_clashes() {
    let (plate, hole) = tapped_plate("M6");
    let m6 = ThreadSpec::named("M6").expect("M6");
    for spec in [
        ThreadSpec::named("M8").expect("M8"),
        ThreadSpec::named("M6x0.75").expect("M6x0.75"),
        m6.clone().left_handed(),
        m6.clone().with_starts(2).expect("a two-start M6"),
    ] {
        let rod = Part::threaded_rod(&spec, 30., None, None).expect("a rod");
        let clash = plate.overlap(&rod, None).expect("an overlap");
        assert_eq!(
            (clash.regions.len(), clash.thread_fits.len()),
            (1, 0),
            "{spec:?}"
        );
        let all = annulus(thread_radius(&rod), hole, 10.);
        assert!(
            (clash.volume - all).abs() <= SAME_VOLUME * all,
            "{spec:?}: {} for {all}",
            clash.volume
        );
    }
}

#[test]
fn a_rod_off_a_tapped_hole_s_axis_by_more_than_the_tolerance_clashes() {
    let (plate, hole) = tapped_plate("M6");
    let fit = annulus(3., hole, 10.);
    // Within the kernel's tolerance of the axis the threads fit; a micrometre off it, or turned
    // a hundredth of a degree, they do not.
    for (at, fits) in [
        (located(1e-9, 0., 0.), true),
        (located(1e-3, 0., 0.), false),
        (Location::rotation(0.01, 0., 0.).expect("a turn"), false),
    ] {
        let rod = Part::threaded_rod("M6", 30., Some(&at), None).expect("a rod");
        let clash = plate.overlap(&rod, None).expect("an overlap");
        let counts = (clash.regions.len(), clash.thread_fits.len());
        let volume = match fits {
            true => clash.thread_fits[0].volume,
            false => clash.volume,
        };
        assert_eq!(counts, if fits { (0, 1) } else { (1, 0) }, "{at:?}");
        // Off the axis, the clash is what the plain rod there encloses with the plate.
        let plain = match fits {
            true => fit,
            false => {
                plate
                    .overlap(
                        &Part::cylinder(3., 30., Some(&at)).expect("a plain rod"),
                        None,
                    )
                    .expect("an overlap")
                    .volume
            }
        };
        assert!(
            (volume - plain).abs() <= SAME_VOLUME * plain,
            "{at:?}: {volume} for {plain}"
        );
    }
}

#[test]
fn a_rod_threaded_part_way_into_a_tapped_hole_clashes_past_its_thread() {
    let (plate, hole) = tapped_plate("M6");
    // A plain M6 rod from z = -15 to 15, threaded from its lower end to z = 0, halfway through
    // the plate.
    let mut rod = Part::cylinder(3., 30., None).expect("a rod");
    let faces = cylinder_faces(&rod, 3.);
    rod.thread_with(
        &faces,
        "M6",
        &ThreadOptions {
            length: Some(15.),
            ..ThreadOptions::default()
        },
    )
    .expect("an M6 thread");
    let half = annulus(3., hole, 5.);
    let clash = plate.overlap(&rod, None).expect("an overlap");
    assert_eq!((clash.regions.len(), clash.thread_fits.len()), (1, 1));
    let found = &clash.thread_fits[0];
    assert_eq!(found.regions.len(), 1);
    // The thread fits in the lower half of the plate; the plain rod above it clashes.
    for (region, volume, [low, high]) in [
        (&found.regions[0], found.volume, [-5., 0.]),
        (&clash.regions[0], clash.volume, [0., 5.]),
    ] {
        assert!(
            (volume - half).abs() <= SAME_VOLUME * half,
            "{volume} for {half}"
        );
        let b = region.bounding_box;
        assert!(
            (b.min.z - low).abs() <= RADIUS && (b.max.z - high).abs() <= RADIUS,
            "{b:?}"
        );
    }
}

/// Asserts that `part`'s one thread is `designation` on `side`, on a cylinder of `radius`, and
/// that the last edit made it to mate with `from`'s one thread.
fn assert_mates(part: &Part, from: &Part, designation: &str, side: ThreadSide, radius: f64) {
    let thread = the_thread(part);
    assert_eq!(
        (
            thread.spec(part).expect("a spec").designation().as_deref(),
            thread.side(part).expect("a side"),
            thread_radius(part),
        ),
        (Some(designation), side, radius)
    );
    let made = part.debug_record().expect("a record").made_threads;
    assert_eq!(
        made.iter()
            .map(|m| (m.entity, m.part, m.from))
            .collect::<Vec<_>>(),
        [(
            thread.debug_record_key(),
            from.part().key(),
            the_thread(from).debug_record_key()
        )]
    );
}

#[test]
fn a_rod_cut_from_a_block_leaves_the_tapped_hole_it_fits() {
    let (tapped, hole) = tapped_plate("M8-6H");
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    let rod = Part::threaded_rod("M8-6g", 30., None, None).expect("an M8 rod");
    plate.cut(&rod).expect("the rod cut from the plate");
    assert_one_valid_solid(&plate, "the cut plate");
    assert_mates(&plate, &rod, "M8-6H", ThreadSide::Internal, hole);
    assert_eq!(cylinder_radii(&plate), [hole]);
    // The rod placed back fits its thread.
    let clash = plate.overlap(&rod, None).expect("an overlap");
    assert_eq!(
        (clash.regions.len(), clash.volume, clash.thread_fits.len()),
        (0, 0., 1)
    );
    // Modelled, the hole is the tapped hole modelled.
    let [cut, tapped] = [&plate, &tapped].map(modelled);
    assert_same_solid(&cut, &tapped, "the rod's hole and the tapped hole");
    assert_eq!(face_kinds(&cut), face_kinds(&tapped));
}

#[test]
fn a_tapped_plate_cut_from_a_rod_leaves_the_threaded_boss_it_fits() {
    let (plate, _) = tapped_plate("M8-6H");
    let rod = Part::threaded_rod("M8-6g", 30., None, None).expect("an M8 rod");
    let major = thread_radius(&rod);
    // A plain rod wider than the hole, cut by the plate: its ends past the plate, and a boss
    // where the hole was.
    let mut boss = Part::cylinder(6., 30., None).expect("a rod");
    boss.cut(&plate).expect("the plate cut from the rod");
    assert_one_valid_solid(&boss, "the cut rod");
    assert_mates(&boss, &plate, "M8-6g", ThreadSide::External, major);
    assert_eq!(cylinder_radii(&boss), [major, 6.]);
    let volume = boss.volume().expect("a volume");
    let expected = annulus(6., 0., 20.) + annulus(major, 0., 10.);
    assert!(
        (volume - expected).abs() <= SAME_VOLUME * expected,
        "{volume} for {expected}"
    );
    let clash = boss.overlap(&plate, None).expect("an overlap");
    assert_eq!(
        (clash.regions.len(), clash.volume, clash.thread_fits.len()),
        (0, 0., 1)
    );
}

/// What a thread is, to compare one read from a file with the one written: its designation,
/// side, hand, starts and pitch, how many faces it lies on, its axis's origin and direction, and
/// its band.
type ThreadFacts = (
    Option<String>,
    ThreadSide,
    Hand,
    u32,
    f64,
    usize,
    [f64; 3],
    [f64; 3],
    [f64; 2],
);

fn thread_facts(part: &Part) -> Vec<ThreadFacts> {
    part.threads()
        .iter()
        .map(|thread| {
            let spec = thread.spec(part).expect("a spec");
            let axis = thread.axis(part).expect("an axis");
            let [o, d] = [axis.origin(), axis.direction()].map(|v| [v.x, v.y, v.z]);
            (
                spec.designation(),
                thread.side(part).expect("a side"),
                spec.hand(),
                spec.starts(),
                spec.pitch(),
                thread.faces(part).expect("faces").len(),
                o,
                d,
                thread.band(part).expect("a band"),
            )
        })
        .collect()
}

/// Asserts that two lists of threads are the same, their numbers within [`ON_FACE`].
fn assert_same_threads(read: &[ThreadFacts], written: &[ThreadFacts], what: &str) {
    assert_eq!(read.len(), written.len(), "{what}: {read:?}");
    for (r, w) in read.iter().zip(written) {
        assert_eq!(
            (&r.0, r.1, r.2, r.3, r.5),
            (&w.0, w.1, w.2, w.3, w.5),
            "{what}"
        );
        let numbers = |t: &ThreadFacts| [[t.4, 0., 0.], t.6, t.7, [t.8[0], t.8[1], 0.]];
        for (a, b) in numbers(r).iter().flatten().zip(numbers(w).iter().flatten()) {
            assert!((a - b).abs() <= ON_FACE, "{what}: {r:?} for {w:?}");
        }
    }
}

/// A block 20 on a side about the origin with a hole of radius 3.4 cut 12 deep down from the
/// middle of its top.
fn block_with_a_hole() -> Part {
    let mut block = Part::cuboid(20., 20., 20., None).expect("a block");
    block
        .hole(&[located(0., 0., 10.)], 3.4, Some(12.))
        .expect("a blind hole");
    block
}

#[test]
fn a_step_file_keeps_each_thread_as_a_note() {
    let mut block = Part::cuboid(20., 20., 20., None).expect("a block");
    block
        .tapped_hole(
            &[located(0., 0., 10.)],
            "M8x1-6H",
            Some(12.),
            Some(9.),
            None,
        )
        .expect("a blind tapped hole");
    let spec = ThreadSpec::iso_form(20., 4.)
        .expect("M20x4")
        .left_handed()
        .with_starts(2)
        .expect("two starts");
    let rod = Part::threaded_rod(spec, 30., Some(&located(40., 0., 0.)), None).expect("a rod");
    let shaft = Part::threaded_rod("1/4-20 UNC", 25., Some(&located(-40., 0., 0.)), None)
        .expect("a unified rod");
    let text = export_step(&[&block, &rod, &shaft]).expect("the parts written");
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read back");
    assert_eq!(read.warnings, Vec::<String>::new());
    let [b, r, s] = &read.parts[..] else {
        panic!("three parts: {}", read.parts.len());
    };
    for (read, written, what) in [(b, &block, "block"), (r, &rod, "rod"), (s, &shaft, "shaft")] {
        assert_same_threads(&thread_facts(read), &thread_facts(written), what);
        assert!(read.threads().len() == 1, "{what}");
    }
    let spec = the_thread(b).spec(b).expect("a spec");
    assert_eq!(spec.designation().as_deref(), Some("M8x1-6H"));
    let band = the_thread(b).band(b).expect("a band");
    assert!(
        band[0].abs() <= ON_FACE && (band[1] - 9.).abs() <= ON_FACE,
        "{band:?}"
    );
    // Other programs see circles at the minor diameter at the ends of the rod's band.
    assert!(text.contains("GEOMETRIC_CURVE_SET('thread'"), "{text}");
}

#[test]
fn a_step_file_with_threads_modelled_has_their_grooves() {
    let options = StepOptions {
        threads: ThreadOutput::Modelled,
    };
    // Right-hand and left-hand, and two starts of a trapezoidal thread.
    for (name, designation) in [("M8", "M8"), ("M8-LH", "M8-LH"), ("Tr20x8P4", "Tr20x8P4")] {
        let rod = Part::threaded_rod(name, 30., None, None).expect("a rod");
        let text = export_step_with(&[&rod], &options).expect("the rod written");
        assert!(!text.contains("SHAPE_ASPECT("), "{name}");
        let read = import_step(text.as_bytes(), &Default::default()).expect("the file read back");
        let [part] = &read.parts[..] else {
            panic!("{name}: one part: {}", read.parts.len());
        };
        assert_eq!(part.threads(), vec![], "{name}");
        let modelled = rod.with_threads_modelled().expect("the rod modelled");
        assert_eq!(part.faces().len(), modelled.faces().len(), "{name}");
        // The flanks are written as B-spline surfaces, and read as helicoids within their
        // tolerance: the thread has the pitch, starts and hand that name it.
        let [read] = &found_threads(part)[..] else {
            panic!("{name}: one thread: {:?}", found_threads(part));
        };
        let [written] = &found_threads(&modelled)[..] else {
            panic!("{name}: one thread");
        };
        assert_eq!(written.designation.as_deref(), Some(designation), "{name}");
        assert_eq!(
            (
                read.kind,
                read.side,
                read.hand,
                read.starts,
                read.designation.as_deref()
            ),
            (
                ThreadKind::Modelled,
                ThreadSide::External,
                written.hand,
                written.starts,
                Some(designation)
            ),
            "{name}"
        );
        for (r, w) in [
            (read.major_diameter, written.major_diameter),
            (read.minor_diameter, written.minor_diameter),
        ] {
            assert!((r - w).abs() <= ON_FACE, "{name}: {r} for {w}");
        }
    }
}

#[test]
fn a_part_used_twice_has_its_threads_written_once() {
    let rod = Arc::new(Part::threaded_rod("M6", 20., None, None).expect("an M6 rod"));
    let group = Group {
        name: "pair".to_owned(),
        members: vec![Member::Part(rod.clone()), Member::Part(rod)],
    };
    let text = export_group(&group).expect("the group written");
    assert_eq!(text.matches("SHAPE_ASPECT('thread 1'").count(), 1, "{text}");
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read back");
    assert_eq!(read.parts.len(), 2);
    for part in &read.parts {
        assert_eq!(part.threads().len(), 1);
    }
}

/// A STEP file's text with `entities` added to its data, each `#{n}` in them renumbered past the
/// file's own, and `{face}`, `{brep}`, `{context}`, `{shape}` and `{mm}` the ids of the block's
/// hole face, its solid's representation, that representation's context, its shape, and the
/// millimetre.
fn with_entities(text: &str, entities: &str) -> String {
    let lines = text.lines().collect::<Vec<_>>();
    let id_of = |line: &str| -> Option<(u32, String)> {
        let (id, rest) = line.strip_prefix('#')?.split_once('=')?;
        Some((id.parse().ok()?, rest.to_owned()))
    };
    let all = lines
        .iter()
        .filter_map(|line| id_of(line))
        .collect::<Vec<_>>();
    let find = |starts: &str| {
        all.iter()
            .find(|(_, rest)| rest.starts_with(starts))
            .unwrap_or_else(|| panic!("{starts} in {text}"))
    };
    let face = all
        .iter()
        .filter(|(_, rest)| rest.starts_with("ADVANCED_FACE("))
        .find(|(_, rest)| {
            let surface = rest.rsplit(",#").next().and_then(|r| r.split(',').next());
            all.iter().any(|(id, s)| {
                Some(id.to_string().as_str()) == surface && s.starts_with("CYLINDRICAL_SURFACE(")
            })
        })
        .unwrap_or_else(|| panic!("a hole face in {text}"));
    let (brep, rest) = find("ADVANCED_BREP_SHAPE_REPRESENTATION(");
    let context = rest
        .rsplit_once(",#")
        .and_then(|(_, c)| c.strip_suffix(");"))
        .expect("a context");
    let shape = find("PRODUCT_DEFINITION_SHAPE(").0;
    let mm = find("( LENGTH_UNIT()").0;
    let after = all.iter().map(|(id, _)| id).max().expect("entities") + 1;
    let mut added = entities.to_owned();
    for n in (1..100).rev() {
        for end in ["=", ",", ")"] {
            added = added.replace(&format!("#{n}{end}"), &format!("#{}{end}", after + n));
        }
    }
    let added = added
        .replace("{face}", &format!("#{}", face.0))
        .replace("{brep}", &format!("#{brep}"))
        .replace("{context}", &format!("#{context}"))
        .replace("{shape}", &format!("#{shape}"))
        .replace("{mm}", &format!("#{mm}"));
    let end = text.rfind("ENDSEC;").expect("a data section");
    format!("{}{added}\n{}", &text[..end], &text[end..])
}

/// Where the hole of [`block_with_a_hole`] meets the block's top in a STEP file's text, in the
/// coordinates of the block's solid: on the hole's axis, at the greatest z of any point.
fn hole_top(text: &str) -> [f64; 3] {
    let entities = text
        .lines()
        .filter_map(|line| line.strip_prefix('#')?.split_once('='))
        .collect::<std::collections::HashMap<_, _>>();
    let point = |id: &str| -> Option<[f64; 3]> {
        let coordinates = entities.get(id)?.strip_prefix("CARTESIAN_POINT('',(")?;
        let xyz = coordinates
            .trim_end_matches(");")
            .trim_end_matches(')')
            .split(',')
            .map(|c| c.parse::<f64>().ok())
            .collect::<Option<Vec<_>>>()?;
        <[f64; 3]>::try_from(xyz).ok()
    };
    let reference = |rest: &str, index: usize| -> Option<String> {
        rest.split('#')
            .nth(index)?
            .split([',', ')'])
            .next()
            .map(str::to_owned)
    };
    let axis = entities
        .values()
        .find_map(|rest| reference(rest.strip_prefix("CYLINDRICAL_SURFACE(")?, 1))
        .expect("a cylinder");
    let [x, y, _] = point(&reference(entities[axis.as_str()], 1).expect("its origin"))
        .expect("the cylinder's origin");
    let top = entities
        .keys()
        .filter_map(|id| point(id))
        .map(|[_, _, z]| z)
        .fold(f64::NEG_INFINITY, f64::max);
    [x, y, top]
}

/// Copies the structure NX gives a tapped hole's callout: a diameter on the hole's faces, its depth
/// as a thickness, and the callout's text for validation.
const NX_CALLOUT: &str = "
#1=COMPOSITE_GROUP_SHAPE_ASPECT('Hole 1','',{shape},.F.);
#2=SHAPE_ASPECT('','',{shape},.F.);
#3=SHAPE_ASPECT_RELATIONSHIP('','',#1,#2);
#4=GEOMETRIC_ITEM_SPECIFIC_USAGE('','PMI',#2,{brep},{face});
#5=DIMENSIONAL_SIZE(#1,'diameter');
#6=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#5,#7);
#7=SHAPE_DIMENSION_REPRESENTATION('',(#8),{context});
#8=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(8.),{mm}) REPRESENTATION_ITEM('nominal value'));
#9=DIMENSIONAL_SIZE(#1,'thickness');
#10=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#9,#11);
#11=SHAPE_DIMENSION_REPRESENTATION('',(#12),{context});
#12=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(9.),{mm}) REPRESENTATION_ITEM('nominal value'));
#13=DRAUGHTING_CALLOUT('',());
#14=DRAUGHTING_MODEL('',(#13),{context});
#15=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#5,#14,#13);
#16=CHARACTERIZED_ITEM_WITHIN_REPRESENTATION('','',#13,#14);
#17=PROPERTY_DEFINITION('pmi validation property','',#16);
#18=PROPERTY_DEFINITION_REPRESENTATION(#17,#19);
#19=REPRESENTATION('',(#20),{context});
#20=DESCRIPTIVE_REPRESENTATION_ITEM('equivalent unicode string','DIM\\w2X M8 x 1.25-6H \\w9');
";

/// Copies CATIA's thread cylinder: a circle at the thread's start with its nominal radius and a
/// line along its axis as long as the thread, in supplemental geometry beside the solid. The
/// first starts at `[x, y, z]` down into the hole; the second lies on no hole.
fn catia_cylinders([x, y, z]: [f64; 3]) -> String {
    let [x4, x5, y5, x9] = [x + 4., x + 5., y + 5., x + 9.];
    format!(
        "
#1=CARTESIAN_POINT('',({x:?},{y:?},{z:?}));
#2=DIRECTION('',(0.,0.,-1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CIRCLE('',#4,4.);
#6=CARTESIAN_POINT('',({x4:?},{y:?},{z:?}));
#7=VECTOR('',#2,1.);
#8=LINE('',#6,#7);
#9=TRIMMED_CURVE('',#8,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(9.)),.T.,.PARAMETER.);
#10=GEOMETRIC_CURVE_SET('Thread Cylinder.1',(#5,#9));
#11=CARTESIAN_POINT('',({x5:?},{y5:?},{z:?}));
#12=AXIS2_PLACEMENT_3D('',#11,#2,#3);
#13=CIRCLE('',#12,4.);
#14=CARTESIAN_POINT('',({x9:?},{y5:?},{z:?}));
#15=LINE('',#14,#7);
#16=TRIMMED_CURVE('',#15,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(9.)),.T.,.PARAMETER.);
#17=GEOMETRIC_CURVE_SET('Thread Cylinder.1',(#13,#16));
#18=CONSTRUCTIVE_GEOMETRY_REPRESENTATION('supplemental geometry',(#10,#17),{{context}});
#19=CONSTRUCTIVE_GEOMETRY_REPRESENTATION_RELATIONSHIP('supplemental geometry','',{{brep}},#18);
"
    )
}

/// Asserts that `part`, a block read with [`block_with_a_hole`]'s faces, has an internal M8 thread
/// in the hole from its top down 9.
fn assert_m8_in_the_hole(part: &Part, designation: &str) {
    let thread = the_thread(part);
    let spec = thread.spec(part).expect("a spec");
    assert_eq!(spec.designation().as_deref(), Some(designation));
    assert_eq!(thread.side(part).expect("a side"), ThreadSide::Internal);
    assert_eq!(
        thread.faces(part).expect("faces"),
        cylinder_faces(part, 3.4)
    );
    let axis = thread.axis(part).expect("an axis");
    let [o, d] = [axis.origin(), axis.direction()];
    assert!(
        (o - Point3::new(0., 0., 10.)).length() <= ON_FACE && (d + Vector3::Z).length() <= ON_FACE,
        "{o:?} {d:?}"
    );
    let band = thread.band(part).expect("a band");
    assert!(
        band[0].abs() <= ON_FACE && (band[1] - 9.).abs() <= ON_FACE,
        "{band:?}"
    );
}

#[test]
fn an_ap242_hole_callout_is_read_as_a_thread() {
    let block = block_with_a_hole();
    let text = export_step(&[&block]).expect("the block written");
    let text = with_entities(&text, NX_CALLOUT);
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
    assert_eq!(read.warnings, Vec::<String>::new());
    assert_m8_in_the_hole(&read.parts[0], "M8-6H");
    // A diameter without a designation in its text is no thread.
    let plain = with_entities(
        &export_step(&[&block]).expect("the block written"),
        &NX_CALLOUT.replace("M8 x 1.25-6H", "8"),
    );
    let read = import_step(plain.as_bytes(), &Default::default()).expect("the file read");
    assert_eq!(read.parts[0].threads(), vec![]);
}

#[test]
fn an_ap242_hole_callout_that_does_not_fit_its_hole_is_a_warning_and_a_face_note() {
    // M8x1's minor diameter is 6.9175: the 6.8 hole, M8's tap drill, is too small for it.
    let block = block_with_a_hole();
    let text = with_entities(
        &export_step(&[&block]).expect("the block written"),
        &NX_CALLOUT.replace("M8 x 1.25-6H", "M8 x 1-6H"),
    );
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
    let [warning] = &read.warnings[..] else {
        panic!("one warning: {:?}", read.warnings);
    };
    assert!(
        warning.ends_with(
            "M8x1-6H thread on a Ø6.8 face does not fit: on a hole it needs Ø6.9175 to 8, so it \
             is left out"
        ),
        "{warning}"
    );
    let part = &read.parts[0];
    assert_eq!(part.threads(), vec![]);
    let faces = cylinder_faces(part, 3.4);
    let notes = faces[0].notes(part).expect("the hole's notes");
    assert_eq!(
        notes.iter().map(|n| n.text()).collect::<Vec<_>>(),
        ["DIM\\w2X M8 x 1-6H \\w9"]
    );
}

#[test]
fn a_catia_thread_cylinder_is_read_as_a_thread_on_its_hole() {
    let block = block_with_a_hole();
    let text = export_step(&[&block]).expect("the block written");
    let text = with_entities(&text, &catia_cylinders(hole_top(&text)));
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
    // The cylinder on no hole is left out with a warning.
    let [warning] = &read.warnings[..] else {
        panic!("one warning: {:?}", read.warnings);
    };
    assert!(
        warning.contains("no face read lies under the thread"),
        "{warning}"
    );
    assert_m8_in_the_hole(&read.parts[0], "M8");
}

/// A CATIA thread cylinder a million millimetres from the origin, its line 1e-9 long: less than
/// the rounding of its points.
const FAR_SHORT_CYLINDER: &str = "
#1=CARTESIAN_POINT('',(1000000.,0.,0.));
#2=DIRECTION('',(0.,0.,-1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CIRCLE('',#4,4.);
#6=CARTESIAN_POINT('',(1000004.,0.,0.));
#7=VECTOR('',#2,1.);
#8=LINE('',#6,#7);
#9=TRIMMED_CURVE('',#8,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.E-9)),.T.,.PARAMETER.);
#10=GEOMETRIC_CURVE_SET('Thread Cylinder.1',(#5,#9));
#11=CONSTRUCTIVE_GEOMETRY_REPRESENTATION('supplemental geometry',(#10),{context});
#12=CONSTRUCTIVE_GEOMETRY_REPRESENTATION_RELATIONSHIP('supplemental geometry','',{brep},#11);
";

#[test]
fn a_catia_thread_cylinder_whose_line_is_within_its_rounding_has_no_direction() {
    let block = block_with_a_hole();
    let text = export_step(&[&block]).expect("the block written");
    let text = with_entities(&text, FAR_SHORT_CYLINDER);
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
    let [warning] = &read.warnings[..] else {
        panic!("one warning: {:?}", read.warnings);
    };
    assert!(warning.contains("a line with no direction"), "{warning}");
    assert_eq!(read.parts[0].threads(), vec![]);
}

#[test]
fn a_hole_out_of_a_side_face_is_threaded_from_its_mouth_however_it_is_turned() {
    // The side face lies along the hole's axis, so its normal is across it to within rounding,
    // which a turn makes either sign.
    for (turn, far) in [
        ((7., 3., 11.), 0.),
        ((34.4, 61.6, 21.2), 0.),
        ((75.5, 149.5, 36.5), 0.),
        ((20.7, 32.3, 16.1), 0.),
        ((7., 3., 11.), 1e6),
    ] {
        let (a, b, c) = turn;
        let turn = Location::rotation(a, b, c).expect("a turn");
        let at = |x: f64, y: f64, z: f64| {
            Plane::new(
                turn.point(Point3::new(x + far, y, z)),
                turn.vector(Vector3::X),
                turn.vector(Vector3::Z),
            )
            .expect("a plane")
            .location()
            .expect("a location")
        };
        let mut block = Part::cuboid(20., 20., 20., Some(&at(0., 0., 0.))).expect("a block");
        block
            .hole(&[at(8., 0., 10.)], 3.4, Some(6.))
            .expect("a blind hole out of the side");
        let text = export_step(&[&block]).expect("the block written");
        let text = with_entities(&text, NX_CALLOUT);
        let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
        let part = &read.parts[0];
        // The thread runs down from the mouth, not up from the floor.
        let axis = the_thread(part).axis(part).expect("an axis");
        let down = turn.vector(-Vector3::Z);
        assert!(
            (axis.direction() - down).length() <= ON_FACE,
            "{turn:?} {far}: {:?}",
            axis.direction()
        );
    }
}

/// How far along the axis a thread's [`ThreadEnd::Chamfer`] reaches from the end on `side`: its
/// thread's depth below the blank, and a tenth of the pitch.
fn chamfer_size(spec: &str, side: ThreadSide) -> f64 {
    let spec = ThreadSpec::named(spec).expect("a listed thread");
    let major = spec.major_diameter(side).expect("a major diameter");
    let minor = spec.minor_diameter(side).expect("a minor diameter");
    (major - minor) / 2. + 0.1 * spec.pitch()
}

/// The volume a 45° chamfer `size` long cuts from the edge of a cylinder of `radius`, outside a
/// shaft: a right triangle turned about the axis, by Pappus.
fn shaft_chamfer_volume(radius: f64, size: f64) -> f64 {
    std::f64::consts::TAU * (radius - size / 3.) * size * size / 2.
}

#[test]
fn a_chamfered_end_is_cut_when_the_thread_is_recorded() {
    let size = chamfer_size("M6", ThreadSide::External);
    let mut rod = Part::cylinder(3., 20., None).expect("a rod");
    let side = cylinder_faces(&rod, 3.);
    let options = ThreadOptions {
        ends: [Some(ThreadEnd::Chamfer); 2],
        ..ThreadOptions::default()
    };
    let thread = rod
        .thread_with(&side, "M6", &options)
        .expect("an M6 thread with chamfered ends");
    assert_eq!(thread.groups[0].chamfer_faces.len(), 2);
    let thread = thread.groups[0].thread.expect("recorded thread");
    // The chamfers are cut now; the cylinder stays plain, with the thread recorded on it.
    assert_eq!(faces_of(&rod, SurfaceKind::Cone).len(), 2);
    assert_eq!(rod.threads(), vec![thread]);
    let volume = std::f64::consts::PI * 9. * 20. - 2. * shaft_chamfer_volume(3., size);
    let found = rod.volume().expect("a volume");
    assert!(
        (found - volume).abs() <= SAME_VOLUME * volume,
        "{found} and {volume}"
    );
    let length = thread.length(&rod).expect("a length");
    assert!((length - (20. - 2. * size)).abs() <= RADIUS, "{length}");
    // Modelled, the groove runs out through both chamfers.
    let rod = modelled(&rod);
    assert_one_valid_solid(&rod, "chamfered at record");
    assert_eq!(faces_of(&rod, SurfaceKind::Cone).len(), 2);
}

#[test]
fn a_rod_s_ends_and_a_tapped_hole_s_entry_are_the_thread_s_ends() {
    let size = chamfer_size("M6", ThreadSide::External);
    let rod = Part::threaded_rod("M6", 20., None, Some(ThreadEnd::Chamfer)).expect("an M6 rod");
    assert_eq!(faces_of(&rod, SurfaceKind::Cone).len(), 2);
    let length = the_thread(&rod).length(&rod).expect("a length");
    assert!((length - (20. - 2. * size)).abs() <= RADIUS, "{length}");
    // Run out at both ends, as thread_with with both ends run out.
    let run_out = Part::threaded_rod("M6", 20., None, Some(ThreadEnd::RunOut)).expect("an M6 rod");
    let mut rod = Part::cylinder(3., 20., None).expect("a rod");
    let side = cylinder_faces(&rod, 3.);
    let options = ThreadOptions {
        ends: [Some(ThreadEnd::RunOut); 2],
        ..ThreadOptions::default()
    };
    rod.thread_with(&side, "M6", &options)
        .expect("an M6 thread");
    let edit = rod.model_threads(&[]).expect("cut the groove");
    assert!(!edit.groups[0].run_out.is_empty());
    assert_same_solid(&modelled(&run_out), &rod, "run out at both ends");

    // A chamfered entry: one cone at the hole's mouth, the thread short of the plate's top by it.
    let size = chamfer_size("M6", ThreadSide::Internal);
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    let threads = plate
        .tapped_hole(
            &[located(0., 0., 5.)],
            "M6",
            None,
            None,
            Some(ThreadEnd::Chamfer),
        )
        .expect("a tapped hole with a chamfered entry");
    assert_eq!(faces_of(&plate, SurfaceKind::Cone).len(), 1);
    assert_eq!(threads.groups[0].chamfer_faces.len(), 1);
    let length = threads.groups[0]
        .thread
        .expect("thread")
        .length(&plate)
        .expect("a length");
    assert!((length - (10. - size)).abs() <= RADIUS, "{length}");
    assert_one_valid_solid(&modelled(&plate), "tapped with a chamfered entry");
}

#[test]
fn thread_takes_a_hole_and_threads_its_narrowest_cylinder() {
    let minor = 2.5;
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    plate
        .counter_bore_hole(&[located(0., 0., 5.)], minor, 5., 3., None)
        .expect("a counterbored hole");
    let found = plate
        .features_with_occlusion(0.1, 15., false)
        .expect("the plate's features");
    let [hole] = &found.holes[..] else {
        panic!("one hole: {:?}", found.holes);
    };
    use golf_modelling_api::FeatureRow;
    use golf_modelling_api::Hole;
    let mut row = hole.clone();
    let mut saved_part = plate.pickle_bytes().unwrap();
    for _ in 0..2 {
        let bytes = row.saved().unwrap();
        let detached = Hole::from_saved(&bytes, None).unwrap();
        assert_eq!(hole, &detached);
        assert!(detached.faces.iter().all(|face| face.history().is_none()));
        let mut loaded = Part::from_pickle_bytes(&saved_part).unwrap();
        row = Hole::from_saved(&bytes, Some(&loaded)).unwrap();
        assert_eq!(hole, &row);
        saved_part = loaded.pickle_bytes().unwrap();
        loaded
            .thread(&row, "M6")
            .expect("thread the saved narrow bore");
    }
    let (data, mut roles) = hole.pack().unwrap();
    assert!(Hole::unpack(&data[1..], &roles).is_err());
    roles.faces.pop();
    assert!(Hole::unpack(&data, &roles).is_err());
    let mut other = Part::cuboid(20., 20., 10., None).expect("another plate");
    other
        .counter_bore_hole(&[located(0., 0., 5.)], minor, 5., 3., None)
        .expect("a matching bore");
    let error = other.thread(hole, "M6").expect_err("another history");
    assert_eq!(error.kind, ErrorKind::WrongPart);
    assert!(other.threads().is_empty());
    let thread = plate
        .thread(hole, "M6")
        .expect("the hole threaded M6")
        .groups[0]
        .thread
        .expect("recorded thread");
    assert_eq!(
        thread.faces(&plate).expect("its faces"),
        cylinder_faces(&plate, minor)
    );
    // Read from a STEP file, the hole is found and threaded the same way.
    let mut plain = Part::cuboid(20., 20., 10., None).expect("a plate");
    plain
        .counter_bore_hole(&[located(0., 0., 5.)], minor, 5., 3., None)
        .expect("a counterbored hole");
    let text = export_step(&[&plain]).expect("the plate written");
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read back");
    let mut imported = read.parts[0].fork().expect("a copy of the part read");
    let found = imported
        .features_with_occlusion(0.1, 15., false)
        .expect("the imported plate's features");
    let [hole] = &found.holes[..] else {
        panic!("one hole: {:?}", found.holes);
    };
    let thread = imported
        .thread(hole, "M6")
        .expect("the imported hole threaded")
        .groups[0]
        .thread
        .expect("recorded thread");
    assert_eq!(
        thread.faces(&imported).expect("its faces"),
        cylinder_faces(&imported, minor)
    );
    assert_same_solid(
        &modelled(&imported),
        &modelled(&plate),
        "imported and threaded",
    );
}

#[test]
fn a_hole_printed_to_the_micrometre_below_the_minor_diameter_is_threaded() {
    // M6's basic minor diameter is 4.917468: a hole printed as 4.917 is that diameter rounded,
    // and 4.916 is a smaller hole.
    let nut = |diameter: f64| {
        let mut nut = Part::cuboid(12., 12., 6., None).expect("a nut");
        nut.hole(&[located(0., 0., 3.)], diameter / 2., None)
            .expect("a hole");
        let bore = cylinder_faces(&nut, diameter / 2.);
        nut.thread(&bore, "M6").map(|_| ())
    };
    assert_eq!(nut(4.917), Ok(()));
    let error = nut(4.916).expect_err("a hole below M6's minor diameter");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn a_thread_spec_gives_its_clearance_hole_and_tap_drill() {
    let m6 = ThreadSpec::named("M6-6H").expect("M6-6H");
    let fits = [
        ClearanceFit::Fine,
        ClearanceFit::Medium,
        ClearanceFit::Coarse,
    ];
    assert_eq!(
        fits.map(|fit| m6.clearance_diameter(fit)),
        [Ok(6.4), Ok(6.6), Ok(7.)]
    );
    assert_eq!(m6.tap_drill_diameter(), Ok(5.));
    // ASME B18.2.8's close, normal and loose holes, 0.266, 0.281 and 0.297 inch.
    let unc = ThreadSpec::named("1/4-20 UNC").expect("1/4-20 UNC");
    assert_eq!(
        fits.map(|fit| unc.clearance_diameter(fit)),
        [Ok(0.266 * 25.4), Ok(0.281 * 25.4), Ok(0.297 * 25.4)]
    );
    let error = ThreadSpec::named("9/16-12 UNC")
        .and_then(|spec| spec.clearance_diameter(ClearanceFit::Medium))
        .expect_err("a size ASME B18.2.8 does not list");
    assert_eq!(
        (error.operation, error.message.as_str()),
        (
            "clearance_diameter",
            "ASME B18.2.8 does not list 9/16-12 UNC: it lists 1/2 and 5/8"
        )
    );
    // JIS B 1001's class 4 hole, for metric threads only.
    assert_eq!(m6.clearance_diameter(ClearanceFit::ExtraCoarse), Ok(7.8));
    let error = unc
        .clearance_diameter(ClearanceFit::ExtraCoarse)
        .expect_err("no unified class 4 hole");
    assert_eq!(
        error.message,
        "JIS B 1001 class 4 does not list 1/4-20 UNC: it lists metric bolts only, and ASME \
         B18.2.8, which lists unified bolts, has no hole larger than its loose one"
    );
    let error = ThreadSpec::named("M7")
        .and_then(|spec| spec.clearance_diameter(ClearanceFit::ExtraCoarse))
        .expect_err("a size JIS B 1001 gives no class 4 hole");
    assert_eq!(
        error.message,
        "JIS B 1001 class 4 does not list M7: it lists M6 and M8"
    );
    let error = ThreadSpec::named("M6xPh2P1")
        .and_then(|spec| spec.tap_drill_diameter())
        .expect_err("a thread of two starts");
    assert_eq!(
        error.message,
        "golf lists no tap drill for M6xPh2P1: it lists ISO 2306's for metric threads and drills \
         for UNC and UNF threads to 1 inch, of one start"
    );
}

/// A plate from z = 0 to 10 with an M6 and an M8 hole tapped through it, at x = -8 and 8.
fn plate_tapped_m6_and_m8() -> (Part, [ModellingThread; 2]) {
    let mut plate = Part::cuboid(30., 20., 10., Some(&located(0., 0., 5.))).expect("a plate");
    let m6 = plate
        .tapped_hole(&[located(-8., 0., 10.)], "M6", None, None, None)
        .expect("an M6 tapped hole");
    let m8 = plate
        .tapped_hole(&[located(8., 0., 10.)], "M8", None, None, None)
        .expect("an M8 tapped hole");
    (
        plate,
        [
            m6.groups[0].thread.expect("M6"),
            m8.groups[0].thread.expect("M8"),
        ],
    )
}

/// Asserts that the part's cylinders have the radii `expected`, ascending.
fn assert_radii(part: &Part, expected: &[f64]) {
    let radii = cylinder_radii(part);
    assert_eq!(radii.len(), expected.len(), "{radii:?}");
    for (r, e) in radii.iter().zip(expected) {
        assert!((r - e).abs() <= RADIUS, "{radii:?} for {expected:?}");
    }
}

#[test]
fn bore_clearance_opens_tapped_holes_to_their_clearance_holes() {
    let (mut plate, threads) = plate_tapped_m6_and_m8();
    let changes = plate
        .bore_clearance(&threads, ClearanceFit::Medium)
        .expect("both holes opened");
    // The records are dropped and reported, as the revision before the edit names them.
    assert_eq!(changes.changes.dropped_threads, threads.to_vec());
    assert_eq!(plate.threads(), vec![]);
    assert_radii(&plate, &[3.3, 4.5]);
    let volume = 30. * 20. * 10. - std::f64::consts::PI * (3.3_f64.powi(2) + 4.5_f64.powi(2)) * 10.;
    let found = plate.volume().expect("a volume");
    assert!(
        (found - volume).abs() <= SAME_VOLUME * volume,
        "{found} and {volume}"
    );
    assert_one_valid_solid(&plate, "plate with clearance holes");

    // A diameter for one size.
    let (mut plate, [m6, _]) = plate_tapped_m6_and_m8();
    let changes = plate
        .bore_clearance(&[m6], ClearanceSize::Diameter(6.5))
        .expect("the M6 hole opened");
    assert_eq!(changes.changes.dropped_threads, vec![m6]);
    assert_eq!(plate.threads().len(), 1);
    let m8 = ThreadSpec::named("M8").expect("M8");
    let tap = m8
        .minor_diameter(ThreadSide::Internal)
        .expect("a minor diameter")
        / 2.;
    assert_radii(&plate, &[3.25, tap]);
}

#[test]
fn bore_clearance_opens_a_unified_tapped_hole_to_asme_b18_2_8s_hole() {
    let mut plate = Part::cuboid(30., 20., 10., Some(&located(0., 0., 5.))).expect("a plate");
    let tapped = plate
        .tapped_hole(&[located(0., 0., 10.)], "1/4-20 UNC", None, None, None)
        .expect("a 1/4-20 tapped hole")
        .groups[0]
        .thread
        .expect("recorded thread");
    let changes = plate
        .bore_clearance(&[tapped], ClearanceFit::Coarse)
        .expect("the hole opened");
    assert_eq!(changes.changes.dropped_threads, [tapped]);
    assert_eq!(changes.groups[0].clearance_faces.len(), 1);
    // The loose hole, 0.297 inch.
    assert_radii(&plate, &[0.297 * 25.4 / 2.]);
    assert_one_valid_solid(&plate, "plate with a 1/4 inch clearance hole");
}

#[test]
fn bore_clearance_opens_a_tapped_hole_to_jis_b_1001s_class_4_hole() {
    let (mut plate, [m6, m8]) = plate_tapped_m6_and_m8();
    let changes = plate
        .bore_clearance(&[m6, m8], ClearanceFit::ExtraCoarse)
        .expect("both holes opened");
    assert_eq!(changes.changes.dropped_threads, vec![m6, m8]);
    // Class 4: 7.8 for M6, 10 for M8.
    assert_radii(&plate, &[3.9, 5.]);
    assert_one_valid_solid(&plate, "plate with class 4 clearance holes");
}

#[test]
fn bore_clearance_refuses_what_it_cannot_open() {
    let (mut plate, threads) = plate_tapped_m6_and_m8();
    let faces = plate.faces().len();
    let error = plate
        .bore_clearance(&threads, ClearanceSize::Diameter(9.))
        .expect_err("one diameter for two sizes");
    assert_eq!(
        (error.operation, error.message.as_str()),
        (
            "bore_clearance",
            "the threads are M6 and M8: give a diameter for one size at a time"
        )
    );
    let error = plate
        .bore_clearance(&threads[..1], ClearanceSize::Diameter(6.))
        .expect_err("a hole no larger than the bolt");
    assert_eq!(
        error.message,
        "a clearance hole of diameter 6 is not larger than M6's major diameter, 6"
    );
    assert_eq!(error.debug_record_keys, vec![threads[0].debug_record_key()]);
    assert_eq!((plate.faces().len(), plate.threads().len()), (faces, 2));

    let mut rod = Part::threaded_rod("M6", 10., None, None).expect("an M6 rod");
    let thread = the_thread(&rod);
    let error = rod
        .bore_clearance(&[thread], ClearanceFit::Medium)
        .expect_err("an external thread");
    assert_eq!(
        error.message,
        format!(
            "{} is an external thread; bore_clearance opens internal threads, the holes a bolt \
             passes through",
            thread.debug_record_key()
        )
    );
}

#[test]
fn bore_clearance_opens_the_whole_stepped_hole_of_a_part_threaded_bolt() {
    // Tapped 6 deep from the top of a plate 10 thick, with the tap drill through: a bolt
    // threaded only near its end passes through the whole hole, so all of it is opened.
    let mut plate = Part::cuboid(20., 20., 10., Some(&located(0., 0., 5.))).expect("a plate");
    let threads = plate
        .tapped_hole(&[located(0., 0., 10.)], "M6", None, Some(6.), None)
        .expect("an M6 hole tapped 6 deep")
        .groups[0]
        .thread
        .expect("recorded thread");
    plate
        .bore_clearance(&[threads], ClearanceFit::Fine)
        .expect("the hole opened");
    assert_radii(&plate, &[3.2]);
    let volume = 20. * 20. * 10. - std::f64::consts::PI * 3.2_f64.powi(2) * 10.;
    let found = plate.volume().expect("a volume");
    assert!(
        (found - volume).abs() <= SAME_VOLUME * volume,
        "{found} and {volume}"
    );
}

#[test]
fn an_edit_lists_the_threads_it_made_and_dropped() {
    // A cut with a threaded rod makes the mating thread in the plate.
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    let rod = Part::threaded_rod("M6", 30., None, None).expect("an M6 rod");
    let edit = plate.cut(&rod).expect("the rod cut from the plate");
    assert_eq!(edit.threads_made, plate.threads());
    assert_eq!(
        edit.threads_made[0].side(&plate).expect("a side"),
        ThreadSide::Internal
    );
    assert_eq!(edit.changes.dropped_threads, vec![]);
    // A cut that takes away the whole hole drops its thread.
    let thread = the_thread(&plate);
    let edit = plate
        .cut(&Part::cuboid(10., 10., 20., None).expect("a block over the hole"))
        .expect("the hole cut away");
    assert_eq!(edit.changes.dropped_threads, vec![thread]);
    assert_eq!((edit.threads_made, plate.threads()), (vec![], vec![]));
}

/// How far a point of ISO 7-1's flanks may be from where the 55° profile through the table's pitch
/// diameter puts it, in millimetres. Its round crest and root are drawn from the table's major and
/// minor diameters, rounded to a micrometre, and the flanks join them: G1/2's, with no taper, are
/// 2.5e-5 off.
const WHITWORTH_FLANK: f64 = 5e-5;

/// How much a taper pipe thread's radius grows for each millimetre along its axis: 1 in 16 on the
/// diameter.
const TAPER_SLOPE: f64 = 1. / 32.;

/// Asserts that the grooves of a thread on a cone, each `half_angle` degrees a side from square to
/// the axis, whose middles cross the xz plane at `grooves` along z on the +x side, have their
/// flanks where the profile, moved out from the axis as the cone widens, puts them: half a pitch
/// wide at the pitch radius `pitch_radius(z)` of their middle, within `within` millimetres.
#[allow(clippy::too_many_arguments, reason = "one assertion's measurements")]
fn assert_taper_flanks(
    part: &Part,
    side: ThreadSide,
    pitch: f64,
    half_angle: f64,
    within: f64,
    pitch_radius: impl Fn(f64) -> f64,
    grooves: &[f64],
    what: &str,
) {
    let tan = half_angle.to_radians().tan();
    // An external groove widens out from the axis, an internal one narrows.
    let sense = match side {
        ThreadSide::External => 1.,
        ThreadSide::Internal => -1.,
    };
    for &groove in grooves {
        let at = pitch_radius(groove);
        for r in [at - 0.1 * pitch, at, at + 0.1 * pitch] {
            let half = pitch / 4. + sense * (r - at) * tan;
            for z in [groove - half, groove + half] {
                let p = Point3::new(r, 0., z);
                let off = off_faces(part, SurfaceKind::Helicoid, p);
                assert!(off <= within, "{what}: {p:?} is {off} from the flanks");
            }
        }
    }
}

/// The distance from `p` to the nearest cone face.
fn off_cones(part: &Part, p: Point3) -> f64 {
    off_faces(part, SurfaceKind::Cone, p)
}

#[test]
fn a_taper_threaded_rod_has_its_standard_s_profile_along_its_taper() {
    // ISO 7-1's R1/2 and ASME B1.20.1's 1/2 NPT: the gauge length, pitch and the diameters at the
    // gauge plane from their tables (NPT's E1 = 0.77843 in, its depth 0.8 of a pitch).
    for (designation, gauge_length, pitch, major, pitch_diameter, half_angle, within) in [
        (
            "R1/2",
            8.2,
            25.4 / 14.,
            20.955,
            19.793,
            27.5,
            WHITWORTH_FLANK,
        ),
        (
            "1/2-14 NPT",
            8.128,
            25.4 / 14.,
            21.2235,
            19.7721,
            30.,
            ON_FACE,
        ),
    ] {
        let spec = ThreadSpec::named(designation).expect("a taper thread");
        let at_gauge = [
            spec.major_diameter(ThreadSide::External),
            spec.pitch_diameter(ThreadSide::External),
        ]
        .map(|d| d.expect("a standard thread's diameter"));
        assert!(
            (at_gauge[0] - major).abs() <= 0.5e-3 && (at_gauge[1] - pitch_diameter).abs() <= 0.5e-3,
            "{designation}: {at_gauge:?}"
        );
        let length = 16.;
        let rod = Part::threaded_rod(designation, length, None, None)
            .unwrap_or_else(|e| panic!("{designation}: {e}"));
        // A cone, its small end at the bottom: the gauge plane is the gauge length up.
        let gauge = -length / 2. + gauge_length;
        let thread = the_thread(&rod);
        let axis = thread.axis(&rod).expect("an axis");
        assert!(
            (axis.direction() - Vector3::Z).length() <= RADIUS,
            "{designation}: {axis:?}"
        );
        // The crest at the major diameter at the gauge plane, or for ISO 7-1's round crest where
        // it is cut, below it.
        let crest = crest_radius(&rod, length / 2.);
        let major_at_0 = at_gauge[0] / 2. - TAPER_SLOPE * gauge;
        assert!(
            crest <= major_at_0 + RADIUS && crest >= major_at_0 - 0.1 * pitch,
            "{designation}: {crest} for {major_at_0}"
        );
        if designation.contains("NPT") {
            assert!((crest - major_at_0).abs() <= RADIUS, "{designation}");
        }
        let rod = modelled(&rod);
        assert_one_valid_solid(&rod, designation);
        assert_eq!(rod.threads(), vec![]);
        // The crests are left on the rod's cone.
        let pitch_radius = |z: f64| at_gauge[1] / 2. + TAPER_SLOPE * (z - gauge);
        let ridges = [-6., 0., 6.].map(|z: f64| (z / pitch).round() * pitch);
        for ridge in ridges {
            let r = crest + TAPER_SLOPE * ridge;
            let off = off_cones(&rod, Point3::new(r, 0., ridge));
            assert!(
                off <= ON_FACE,
                "{designation}: the crest at {ridge} is {off} off"
            );
        }
        assert_taper_flanks(
            &rod,
            ThreadSide::External,
            pitch,
            half_angle,
            within,
            pitch_radius,
            &ridges.map(|z| z + pitch / 2.),
            designation,
        );
    }
}

/// The radius at z = 0 of the rod's one cone face, which runs from z = -`half` to `half`: the
/// mean of its end circles' radii.
fn crest_radius(rod: &Part, half: f64) -> f64 {
    let faces = faces_of(rod, SurfaceKind::Cone);
    assert_eq!(faces.len(), 1);
    let [bottom, top] = [-half, half].map(|z| {
        let [circle] = circles_at(rod, &faces, z)[..] else {
            panic!("one circle at {z}");
        };
        circle.radius(rod).expect("an edge").expect("a radius")
    });
    (bottom + top) / 2.
}

/// A plate 10 thick with a hole through it of the internal taper thread's minor diameter at the
/// gauge plane at its top face, at z = 5, narrowing downwards on a 1 in 16 taper.
fn taper_hole(designation: &str) -> (Part, f64) {
    let spec = ThreadSpec::named(designation).expect("a taper thread");
    let minor = spec
        .minor_diameter(ThreadSide::Internal)
        .expect("a diameter");
    let radius = |z: f64| minor / 2. + TAPER_SLOPE * (z - 5.);
    let mut plate = Part::cuboid(40., 40., 10., None).expect("a plate");
    plate
        .cut(&Part::cone(radius(-6.), radius(6.), 12., None).expect("a cone"))
        .expect("the hole cut");
    (plate, minor)
}

#[test]
fn a_conical_hole_takes_an_internal_taper_thread_with_its_gauge_plane_at_its_mouth() {
    for (designation, half_angle, within) in [
        ("Rc1/2", 27.5, WHITWORTH_FLANK),
        ("1/2-14 NPT", 30., ON_FACE),
    ] {
        let spec = ThreadSpec::named(designation).expect("a taper thread");
        let (mut plate, minor) = taper_hole(designation);
        let cone = faces_of(&plate, SurfaceKind::Cone);
        // Threaded from the mouth, its ridge's middle through the +x side of the mouth's plane.
        let mouth = circles_at(&plate, &cone, 5.);
        plate
            .thread_with(
                &cone,
                designation,
                &ThreadOptions {
                    start: Some(mouth[0]),
                    through: Some(Point3::new(minor / 2., 0., 0.)),
                    ..ThreadOptions::default()
                },
            )
            .unwrap_or_else(|e| panic!("{designation}: {e}"));
        // The record's axis points to the cone's wide end, the mouth.
        let thread = the_thread(&plate);
        let axis = thread.axis(&plate).expect("an axis");
        assert!(
            (axis.direction() - Vector3::Z).length() <= RADIUS,
            "{designation}: {axis:?}"
        );
        let band = thread.band(&plate).expect("a band");
        let ends = band.map(|t| axis.origin().z + t);
        assert!(
            (ends[0] + 5.).abs() <= RADIUS && (ends[1] - 5.).abs() <= RADIUS,
            "{designation}: {ends:?}"
        );
        let edit = plate.model_threads(&[]).expect("the grooves cut");
        let group = &edit.groups[0];
        assert!(
            !group.flanks.is_empty() && !group.minor_faces.is_empty(),
            "{designation}: {group:?}"
        );
        assert!(group.run_out.is_empty(), "{designation}: {group:?}");
        assert_one_valid_solid(&plate, designation);
        let pitch = spec.pitch();
        let pitch_diameter = spec
            .pitch_diameter(ThreadSide::Internal)
            .expect("a diameter");
        let pitch_radius = |z: f64| pitch_diameter / 2. + TAPER_SLOPE * (z - 5.);
        // The crests along the cone: NPT's flat at the minor diameter at the gauge plane, ISO
        // 7-1's round crest bored out a little past it, where it is cut flat.
        for ridge in [-3., 0., 3.].map(|z: f64| (z / pitch).round() * pitch) {
            let r = minor / 2. + TAPER_SLOPE * (ridge - 5.);
            let p = Point3::new(r, 0., ridge);
            let crest = faces_of(&plate, SurfaceKind::Cone)
                .iter()
                .map(|f| f.closest_point(&plate, p).expect("a nearest point"))
                .min_by(|a, b| (*a - p).length().total_cmp(&(*b - p).length()))
                .expect("a cone face");
            let bored = (crest - p).length();
            match designation.contains("NPT") {
                true => assert!(
                    bored <= ON_FACE,
                    "{designation}: the crest at {ridge} is {bored} off"
                ),
                false => assert!(
                    bored > ON_FACE && bored <= 0.1 * pitch,
                    "{designation}: the crest at {ridge} is {bored} off"
                ),
            }
        }
        assert_taper_flanks(
            &plate,
            ThreadSide::Internal,
            pitch,
            half_angle,
            within,
            pitch_radius,
            &[-4., -1., 2.].map(|z: f64| (z / pitch).round() * pitch + pitch / 2.),
            designation,
        );
    }
}

#[test]
fn a_cone_threaded_from_its_wide_end_records_its_axis_to_the_wide_end() {
    // The R1/2 rod's cone, turned over: its small end at the top.
    let length = 16.;
    let rod = Part::threaded_rod("R1/2", length, None, None).expect("an R1/2 rod");
    let r = crest_radius(&rod, length / 2.);
    let small = r - TAPER_SLOPE * length / 2.;
    let mut cone = Part::cone(small + TAPER_SLOPE * length, small, length, None).expect("a cone");
    let faces = faces_of(&cone, SurfaceKind::Cone);
    let bottom = circles_at(&cone, &faces, -length / 2.);
    cone.thread_with(
        &faces,
        "R1/2",
        &ThreadOptions {
            start: Some(bottom[0]),
            ..ThreadOptions::default()
        },
    )
    .expect("an R1/2 thread from the wide end");
    let thread = the_thread(&cone);
    let axis = thread.axis(&cone).expect("an axis");
    assert!(
        (axis.direction() + Vector3::Z).length() <= RADIUS,
        "{axis:?}"
    );
    let cone = modelled(&cone);
    assert_one_valid_solid(&cone, "R1/2 from its wide end");
}

#[test]
fn a_taper_thread_needs_a_cone_of_its_taper_with_its_gauge_plane_in_place() {
    // A taper thread on a cylinder, and a parallel one on a cone.
    let mut rod = Part::cylinder(10.5, 16., None).expect("a rod");
    let faces = faces_of(&rod, SurfaceKind::Cylinder);
    let error = rod.thread(&faces, "R1/2").expect_err("R1/2 on a cylinder");
    assert_eq!(
        (error.kind, error.message.as_str()),
        (
            ErrorKind::InvalidArgument,
            "R1/2 is a taper thread: it needs a cone 1.7899 degrees from its axis; these faces \
             make a cylinder"
        )
    );
    let mut cone = Part::cone(3., 3.5, 16., None).expect("a cone");
    let faces = faces_of(&cone, SurfaceKind::Cone);
    let error = cone.thread(&faces, "M6").expect_err("M6 on a cone");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(
        error
            .message
            .starts_with("M6 is a parallel thread: it needs a cylinder"),
        "{error}"
    );
    // The R1/2 rod's cone moved four pitches along its axis: at its gauge plane it is four turns'
    // growth too wide.
    let rod = Part::threaded_rod("R1/2", 16., None, None).expect("an R1/2 rod");
    let r = crest_radius(&rod, 8.) + 4. * 25.4 / 14. * TAPER_SLOPE;
    let mut moved =
        Part::cone(r - 8. * TAPER_SLOPE, r + 8. * TAPER_SLOPE, 16., None).expect("a cone");
    let faces = faces_of(&moved, SurfaceKind::Cone);
    let error = moved
        .thread(&faces, "R1/2")
        .expect_err("a gauge plane out of place");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(
        error
            .message
            .contains("at its gauge plane, 8.2 from its small end"),
        "{error}"
    );
    // tapped_hole drills cylinders.
    let mut plate = Part::cuboid(40., 40., 10., None).expect("a plate");
    let error = plate
        .tapped_hole(&[located(0., 0., 5.)], "Rc1/2", None, None, None)
        .expect_err("a taper tapped hole");
    assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
}

#[test]
fn a_tapered_custom_groove_is_cut_into_a_cone() {
    // A square groove 1 wide and 1 deep, pitch 2, on a cone 5 degrees from its axis narrowing
    // from the bottom, where the thread starts.
    let groove = Chain::polyline(&[
        Point2::new(0., -0.5),
        Point2::new(1., -0.5),
        Point2::new(1., 0.5),
        Point2::new(0., 0.5),
    ])
    .expect("a groove");
    let spec = ThreadSpec::custom(&groove, 2.)
        .and_then(|s| s.with_taper(5.))
        .expect("a tapered groove");
    let tan = 5_f64.to_radians().tan();
    let mut cone = Part::cone(8. + 10. * tan, 8. - 10. * tan, 20., None).expect("a cone");
    let faces = faces_of(&cone, SurfaceKind::Cone);
    let edit = cone
        .cut_thread(&faces, &spec, &ThreadOptions::default())
        .expect("the groove cut");
    assert_eq!(edit.groups[0].flanks.len(), 2, "{:?}", edit.groups[0]);
    assert_one_valid_solid(&cone, "tapered groove");
    // The groove's root: the cone 1 below the face, square to it. The thread starts at the
    // bottom, z = -10, with the middle of a ridge on the +x side: the grooves' middles are half
    // a pitch on, at odd z.
    let root = 1. / 5_f64.to_radians().cos();
    for groove in [-5., 1., 7.] {
        let p = Point3::new(8. - groove * tan - root, 0., groove);
        let off = off_cones(&cone, p);
        assert!(off <= ON_FACE, "the root at {groove} is {off} off");
    }
    // A taper that narrows the other way is refused.
    let mut other = Part::cone(8. - 10. * tan, 8. + 10. * tan, 20., None).expect("a cone");
    let faces = faces_of(&other, SurfaceKind::Cone);
    let error = other
        .cut_thread(&faces, &spec, &ThreadOptions::default())
        .expect_err("a cone that widens");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(error.message.contains("use a taper of -5"), "{error}");
}

/// A shank of radius 5 from z = -10 to 10 with a point 10 long past one end: past z = 10 when
/// `at_top`, else below z = -10.
fn pointed_shank(at_top: bool) -> Part {
    let mut shank = Part::cylinder(5., 20., None).expect("a shank");
    let (radii, z) = match at_top {
        true => ((5., 0.), 15.),
        false => ((0., 5.), -15.),
    };
    let at = Location::translation(0., 0., z).expect("a place");
    let tip = Part::cone(radii.0, radii.1, 10., Some(&at)).expect("a point");
    shank.fuse(&tip).expect("the point on the shank");
    shank
}

/// A groove 0.9 deep with 60 degree flanks and a flat root 0.26 wide, pitch 1.5.
fn wood_screw_groove() -> ThreadSpec {
    let half = 0.13 + 0.9 * 30_f64.to_radians().tan();
    let groove = Chain::polyline(&[
        Point2::new(0., -half),
        Point2::new(0.9, -0.13),
        Point2::new(0.9, 0.13),
        Point2::new(0., half),
    ])
    .expect("a groove");
    ThreadSpec::custom(&groove, 1.5).expect("a groove")
}

#[test]
fn a_thread_runs_from_a_shank_onto_its_point_with_its_depth_falling_to_nothing() {
    let spec = wood_screw_groove();
    for at_top in [true, false] {
        let mut screw = pointed_shank(at_top);
        let shank = cylinder_faces(&screw, 5.);
        screw
            .cut_thread(&shank, &spec, &ThreadOptions::default())
            .expect("the thread cut");
        let what = format!("a pointed screw, point at the top: {at_top}");
        assert_one_valid_solid(&screw, &what);
        // On the shank the root is 0.9 in. On the point it lies on the cone from there to the
        // point, so that the groove's depth falls in step with the point's radius, until the root
        // is half a pitch from the axis. The thread starts at z = -10 with the middle of a ridge
        // at +x, so the middles of the grooves are at +x at z = -9.25 + 1.5 k.
        let (middles, end) = match at_top {
            true => ([-4.75, 11.75, 14.75, 17.75], 10.),
            false => ([-4.75, -10.75, -13.75, -16.75], -10_f64),
        };
        for z in middles {
            let into_point = match at_top {
                true => z - end,
                false => end - z,
            }
            .max(0.);
            let p = Point3::new(4.1 * (1. - into_point / 10.), 0., z);
            let off = [SurfaceKind::Helicoid, SurfaceKind::Cylinder]
                .map(|kind| off_faces(&screw, kind, p))
                .into_iter()
                .fold(f64::INFINITY, f64::min);
            assert!(off <= ON_FACE, "{what}: the root at {z} is {off} off");
        }
    }
}

#[test]
fn a_standard_thread_runs_onto_a_point_by_default() {
    let mut screw = pointed_shank(true);
    let shank = cylinder_faces(&screw, 5.);
    screw.thread(&shank, "M10").expect("the thread recorded");
    let modelled = modelled(&screw);
    assert_one_valid_solid(&modelled, "an M10 screw with a point");
    // The groove reaches past the shank, onto the point.
    let beyond = faces_of(&modelled, SurfaceKind::Helicoid)
        .iter()
        .flat_map(|f| f.edges(&modelled).expect("edges"))
        .map(|e| e.point_at(&modelled, 0.5).expect("a point").z)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(beyond > 12., "the groove stops at {beyond}");
    // A thread of two starts cannot run onto the point.
    let mut screw = pointed_shank(true);
    let shank = cylinder_faces(&screw, 5.);
    let spec = wood_screw_groove().with_starts(2).expect("two starts");
    let error = screw
        .cut_thread(&shank, &spec, &ThreadOptions::default())
        .expect_err("two starts onto a point");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(
        error.message.contains("onto a point has one start"),
        "{error}"
    );
}
