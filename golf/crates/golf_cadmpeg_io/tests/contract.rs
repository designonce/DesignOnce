/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md: the threads a file's features give.
//!
//! Gear_Plate2 is a 5 mm plate with four Ø5 holes through it, at x = -45, -30, 20 and 50 on
//! y = 0, from SolidWorks' M6x1.0 tapped hole feature, and four cosmetic threads named only as a
//! face of that feature, with a diameter and no pitch. The tests give the threads the faces,
//! designations and pitches other formats give.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::features::CosmeticThreadExtent;
use cadmpeg_ir::features::FeatureDefinition;
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::holes::HolePlacement;
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::scalar::PositiveLength;
use golf_core::geometry::Surface;
use golf_core::part::Part;
use golf_core::part::ThreadBound;
use golf_modelling_api::ThreadGuessStrength;
use golf_spaces::Point3;
use golf_spaces::rounding;
use golf_threads::Side;

/// The tapped hole feature the cosmetic threads are on.
const HOLE: &str = "M6x1.0 Tapped Hole1";

/// The x of each hole's axis, in millimetres.
const HOLES: [f64; 4] = [-45., -30., 20., 50.];

/// The plate's thickness, the length of each hole, in millimetres.
const THICKNESS: f64 = 5.;

/// The plate as SolidWorks gives it, with only its first cosmetic thread.
fn gear_plate() -> CadIr {
    let mut ir = golf_cadmpeg_io::decode(&golf_test_data::GEAR_PLATE2_SLDPRT.path())
        .expect("Gear_Plate2 decodes")
        .0;
    ir.model.features.retain(|f| {
        !matches!(
            f.name.as_deref(),
            Some("Hole Thread2" | "Hole Thread3" | "Hole Thread4")
        )
    });
    ir
}

/// Changes the feature `name` of `ir` with `edit`.
fn edit(ir: &mut CadIr, name: &str, edit: impl FnOnce(&mut FeatureOperation)) {
    let feature = ir
        .model
        .features
        .iter_mut()
        .find(|f| f.name.as_deref() == Some(name))
        .expect("the file has the feature");
    feature.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(operation) = definition else {
            panic!("{name} is an operation");
        };
        edit(operation);
    });
}

/// The fields of a cosmetic thread a test changes.
struct ThreadFields<'a> {
    designation: &'a mut Option<NonBlankString>,
    diameter: &'a mut Option<PositiveLength>,
    pitch: &'a mut Option<PositiveLength>,
    extent: &'a mut Option<CosmeticThreadExtent>,
    modeled: &'a mut Option<bool>,
}

/// Changes the cosmetic thread: its face to the hole at `x`, and its fields with `change`.
fn edit_thread(ir: &mut CadIr, x: f64, change: impl FnOnce(ThreadFields<'_>)) {
    let faces = hole_faces(ir, x);
    edit(ir, "Hole Thread1", |operation| {
        let FeatureOperation::CosmeticThread {
            face,
            designation,
            diameter,
            pitch,
            extent,
            modeled,
            ..
        } = operation
        else {
            panic!("Hole Thread1 is a cosmetic thread");
        };
        *face = FaceSelection::Faces(faces);
        change(ThreadFields {
            designation,
            diameter,
            pitch,
            extent,
            modeled,
        });
    });
}

/// The file's faces of the hole at `x`.
fn hole_faces(ir: &CadIr, x: f64) -> Vec<FaceId> {
    let built = golf_cadmpeg_io::Records::new(ir).body(&ir.geometry.bodies[0]);
    let part = built.part.as_ref().expect("the plate is built");
    let mut faces = built
        .faces
        .iter()
        .filter(|&(&key, _)| hole_x(part, key) == Some(x))
        .map(|(_, face)| face.id.clone())
        .collect::<Vec<_>>();
    faces.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    faces
}

/// The x of the axis of face `key`, to a hundredth of a millimetre, where it is a cylinder.
fn hole_x(part: &Part, key: golf_core::part::FaceKey) -> Option<f64> {
    let surface = part.face(key).ok()?.surface().ok()?;
    let Surface::Cylinder(_) = surface.as_geometry() else {
        return None;
    };
    let origin = surface.isometry * Point3::ZERO;
    Some((origin.x * 100.).round() / 100.)
}

/// The sole part read from `ir`, with the warnings.
fn read(ir: &CadIr) -> (Part, Vec<String>) {
    let read = golf_cadmpeg_io::assembly(ir).expect("the assembly is valid");
    let instances = read.step.assembly.body_instances();
    let leaf = read
        .step
        .assembly
        .placed_body(instances[0].key)
        .expect("the instance is placed");
    let part = read
        .step
        .assembly
        .part(leaf.part)
        .expect("the leaf's part is stored")
        .clone();
    let warnings = read.warnings;
    drop(read.step);
    let part =
        std::sync::Arc::try_unwrap(part).expect("the assembly read is the part's only owner");
    (part, warnings)
}

/// A thread note as a test compares it: its designation, side, number of faces, the x of its hole
/// and its band.
type Thread = (String, Side, usize, Option<f64>, [ThreadBound; 2]);

fn threads(part: &Part) -> Vec<Thread> {
    part.threads()
        .map(|(_, thread)| {
            (
                thread
                    .spec
                    .designation()
                    .expect("a listed thread")
                    .to_string(),
                thread.side,
                thread.faces.len(),
                hole_x(part, thread.faces[0]),
                thread.band,
            )
        })
        .collect()
}

/// Each face note of `part`: its text and the x of each of its holes.
fn notes(part: &Part) -> Vec<(String, Vec<Option<f64>>)> {
    part.face_notes()
        .map(|(_, note)| {
            let mut holes = note
                .faces
                .iter()
                .map(|&key| hole_x(part, key))
                .collect::<Vec<_>>();
            holes.sort_by(|a, b| a.partial_cmp(b).expect("the axes are finite"));
            holes.dedup();
            (note.text.clone(), holes)
        })
        .collect()
}

#[test]
fn a_cosmetic_thread_that_names_its_designation_is_a_thread_note() {
    let mut ir = gear_plate();
    let faces = hole_faces(&ir, HOLES[0]).len();
    edit_thread(&mut ir, HOLES[0], |thread| {
        *thread.designation = NonBlankString::new("M6x1");
    });
    let (part, warnings) = read(&ir);
    assert_eq!(warnings, Vec::<String>::new());
    let [(designation, side, count, x, [start, ThreadBound::End(stop)])] = &threads(&part)[..]
    else {
        panic!("one thread, to the hole's end");
    };
    assert_eq!(
        (designation.as_str(), *side, *count, *x, *start),
        (
            "M6",
            Side::Internal,
            faces,
            Some(HOLES[0]),
            ThreadBound::End(0.)
        )
    );
    // The hole's ends are computed from the plate's coordinates, at most 50 mm from the origin.
    assert!((stop - THICKNESS).abs() <= rounding::of(50.), "{stop}");
    assert_eq!(notes(&part), []);
}

#[test]
fn a_major_diameter_and_pitch_name_the_listed_thread() {
    // M5x0.5 in the 5 mm hole, which is its major diameter.
    let mut ir = gear_plate();
    edit_thread(&mut ir, HOLES[1], |thread| {
        *thread.diameter = PositiveLength::new(5.);
        *thread.pitch = PositiveLength::new(0.5);
        *thread.extent = Some(CosmeticThreadExtent::Blind {
            length: PositiveLength::new(3.).expect("3 is positive"),
        });
    });
    let (part, warnings) = read(&ir);
    assert_eq!(warnings, Vec::<String>::new());
    let [(designation, side, _, x, band)] = &threads(&part)[..] else {
        panic!("one thread");
    };
    assert_eq!(
        (designation.as_str(), *side, *x, band[1]),
        (
            "M5x0.5",
            Side::Internal,
            Some(HOLES[1]),
            ThreadBound::At(3.)
        )
    );
}

#[test]
fn a_thread_that_does_not_fit_its_hole_is_a_warning_and_a_face_note() {
    // M6x0.75's minor diameter is 5.188 mm: the 5 mm hole, M6's tap drill, is too small for it.
    let mut ir = gear_plate();
    edit_thread(&mut ir, HOLES[1], |thread| {
        *thread.pitch = PositiveLength::new(0.75);
    });
    let (part, warnings) = read(&ir);
    assert_eq!(
        warnings,
        [
            "Hole Thread1: M6x0.75 thread on a Ø5 face does not fit: on a hole it needs Ø5.1881 to \
             6, so it is left out; a face note keeps what the file says"
        ]
    );
    assert_eq!(threads(&part), []);
    assert_eq!(
        notes(&part),
        [(
            "cosmetic thread Ø6 pitch 0.75, through".to_owned(),
            vec![Some(HOLES[1])]
        )]
    );
}

#[test]
fn a_diameter_without_a_pitch_is_a_face_note_and_a_possible_thread() {
    let mut ir = gear_plate();
    edit_thread(&mut ir, HOLES[2], |thread| {
        assert_eq!(*thread.diameter, PositiveLength::new(6.));
    });
    let (part, warnings) = read(&ir);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(threads(&part), []);
    assert_eq!(
        notes(&part),
        [(
            "cosmetic thread Ø6, through".to_owned(),
            vec![Some(HOLES[2])]
        )]
    );
    let part = golf_modelling_api::Part::from_part(part).expect("the plate is valid");
    let possible = part.possible_threads().expect("the plate's faces read");
    let guesses = possible
        .iter()
        .map(|p| {
            p.guesses()
                .iter()
                .map(|g| g.spec().designation().expect("a listed thread"))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(guesses, vec![vec!["M6".to_owned()]; HOLES.len()]);
}

#[test]
fn a_thread_on_a_hole_features_face_lies_in_its_holes() {
    let mut ir = gear_plate();
    edit(&mut ir, HOLE, |operation| {
        let FeatureOperation::Hole { placements, .. } = operation else {
            panic!("{HOLE} is a hole");
        };
        *placements = Some(
            HOLES
                .iter()
                .map(|&x| HolePlacement::Directed {
                    position: FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, 0., THICKNESS))
                        .expect("finite"),
                    direction: FeatureDirection3::new(cadmpeg_ir::math::Vector3::new(0., 0., -1.))
                        .expect("a direction"),
                })
                .collect(),
        );
    });
    let (part, warnings) = read(&ir);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(
        notes(&part),
        [(
            format!("cosmetic thread Ø6, through, in {HOLE}"),
            HOLES.map(Some).to_vec()
        )]
    );
    // The note names the hole feature, whose name names the thread.
    let part = golf_modelling_api::Part::from_part(part).expect("the plate is valid");
    let strongest = part
        .possible_threads()
        .expect("the plate's faces read")
        .iter()
        .map(|p| {
            let guess = &p.guesses()[0];
            (
                guess.spec().designation().expect("a listed thread"),
                guess.strength(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        strongest,
        vec![("M6".to_owned(), ThreadGuessStrength::Strong); HOLES.len()]
    );
}

#[test]
fn a_thread_that_cannot_be_recorded_is_a_warning_and_a_face_note() {
    let mut ir = gear_plate();
    edit_thread(&mut ir, HOLES[3], |thread| {
        *thread.designation = NonBlankString::new("M6x1-6g");
    });
    let (part, warnings) = read(&ir);
    assert_eq!(
        warnings,
        [
            "Hole Thread1: the thread's class is for the other side from its faces, so it is left \
             out; a face note keeps what the file says"
        ]
    );
    assert_eq!(threads(&part), []);
    assert_eq!(
        notes(&part),
        [(
            "cosmetic thread M6x1-6g Ø6, through".to_owned(),
            vec![Some(HOLES[3])]
        )]
    );
}

#[test]
fn a_thread_on_no_face_is_a_warning() {
    let mut ir = gear_plate();
    edit(&mut ir, "Hole Thread1", |operation| {
        let FeatureOperation::CosmeticThread { face, .. } = operation else {
            panic!("Hole Thread1 is a cosmetic thread");
        };
        *face = FaceSelection::Unresolved;
    });
    let (part, warnings) = read(&ir);
    assert_eq!(
        warnings,
        ["Hole Thread1: the file does not say which face it is on, so the thread is left out"]
    );
    assert_eq!((threads(&part), notes(&part)), (vec![], vec![]));
}

#[test]
fn a_modelled_thread_is_not_recorded() {
    let mut ir = gear_plate();
    edit_thread(&mut ir, HOLES[0], |thread| {
        *thread.designation = NonBlankString::new("M6x1");
        *thread.modeled = Some(true);
    });
    let (part, warnings) = read(&ir);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!((threads(&part), notes(&part)), (vec![], vec![]));
}
