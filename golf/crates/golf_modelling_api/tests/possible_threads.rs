/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! CONTRACT.md, Possible threads: plain cylinders that may be threads, guessed from their sizes,
//! the shapes at their ends and what a STEP file says about them.

use golf_modelling_api::Colour;
use golf_modelling_api::CurveKind;
use golf_modelling_api::FaceNoteKind;
use golf_modelling_api::Location;
use golf_modelling_api::Part;
use golf_modelling_api::PossibleThread;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::ThreadGuessStrength;
use golf_modelling_api::ThreadGuessStrength::Likely;
use golf_modelling_api::ThreadGuessStrength::Possible;
use golf_modelling_api::ThreadGuessStrength::Strong;
use golf_modelling_api::ThreadReasonKind;
use golf_modelling_api::ThreadSide;
use golf_modelling_api::export_step;
use golf_modelling_api::import_step;
use golf_modelling_api::possible_threads_placed;

fn located(x: f64, y: f64, z: f64) -> Location {
    Location::translation(x, y, z).expect("a location")
}

/// Each possible thread's side, diameter and guesses, by designation and strength.
type Summary = Vec<(ThreadSide, f64, Vec<(String, ThreadGuessStrength)>)>;

fn summary(threads: &[PossibleThread]) -> Summary {
    threads
        .iter()
        .map(|t| {
            (
                t.side(),
                t.diameter(),
                t.guesses()
                    .iter()
                    .map(|g| (g.spec().designation().expect("a designation"), g.strength()))
                    .collect(),
            )
        })
        .collect()
}

fn guesses(list: &[(&str, ThreadGuessStrength)]) -> Vec<(String, ThreadGuessStrength)> {
    list.iter().map(|&(d, s)| (d.to_owned(), s)).collect()
}

/// The kinds of the first guess's reasons.
fn first_reasons(thread: &PossibleThread) -> Vec<ThreadReasonKind> {
    thread.guesses()[0]
        .reasons()
        .iter()
        .map(|r| r.kind())
        .collect()
}

/// A 20 mm block with a hole of `diameter` down from its top, `depth` deep or through it.
fn block(diameter: f64, depth: Option<f64>) -> Part {
    let mut block = Part::cuboid(20., 20., 20., None).expect("a block");
    block
        .hole(&[located(0., 0., 10.)], diameter / 2., depth)
        .expect("a hole");
    block
}

/// A block with a Ø5 hole 12 deep ending in a 118° drill point.
fn drilled_block() -> Part {
    let mut block = block(5., Some(12.));
    let tip = 2.5 / 59_f64.to_radians().tan();
    let point =
        Part::cone(0., 2.5, tip, Some(&located(0., 0., -2. - tip / 2.))).expect("a drill point");
    block.cut(&point).expect("the point cut");
    block
}

/// A Ø8 rod 20 long, its top end chamfered 0.7 at 45°: about M8's thread depth, 0.677.
fn chamfered_rod() -> Part {
    let mut rod = Part::cylinder(4., 20., None).expect("a rod");
    let top = rod
        .edges()
        .iter()
        .copied()
        .filter(|e| e.kind(&rod).expect("an edge") == CurveKind::Circle)
        .filter(|e| e.ends(&rod).expect("ends")[0].z > 5.)
        .collect::<Vec<_>>();
    rod.chamfer(&top, 0.7).expect("a chamfer");
    rod
}

#[test]
fn a_tap_drill_hole_with_a_drill_point_is_likely_its_thread() {
    let threads = drilled_block()
        .possible_threads()
        .expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(ThreadSide::Internal, 5., guesses(&[("M6", Likely)]))]
    );
    assert_eq!(
        first_reasons(&threads[0]),
        [ThreadReasonKind::TapDrill, ThreadReasonKind::DrillPoint]
    );
    assert_eq!(
        threads[0].guesses()[0].reasons()[1].text(),
        "the hole is blind, with a 118° drill point"
    );
}

#[test]
fn a_clearance_hole_is_no_thread() {
    let threads = block(6.6, None)
        .possible_threads()
        .expect("possible threads");
    assert_eq!(summary(&threads), Summary::new());
}

#[test]
fn a_jis_class_4_clearance_hole_is_still_a_tap_drill() {
    // Ø7.8 is M6's JIS B 1001 class 4 hole and M9's tap drill: class 4 holes, which are cast,
    // count for nothing against a tapped hole.
    let threads = block(7.8, None)
        .possible_threads()
        .expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(ThreadSide::Internal, 7.8, guesses(&[("M9", Possible)]))]
    );
    assert_eq!(first_reasons(&threads[0]), [ThreadReasonKind::TapDrill]);
}

#[test]
fn an_inch_clearance_hole_is_only_possibly_a_tapped_hole() {
    // Ø4.98, printed to a hundredth, is 1/4-20's basic minor diameter, 4.9752, and #8's normal
    // hole, 0.196 inch or 4.9784: the clearance hole makes the likely guess possible.
    let threads = block(4.98, None)
        .possible_threads()
        .expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(
            ThreadSide::Internal,
            4.98,
            guesses(&[("1/4-20 UNC", Possible)])
        )]
    );
    assert_eq!(
        first_reasons(&threads[0]),
        [
            ThreadReasonKind::MinorDiameter,
            ThreadReasonKind::ClearanceSize
        ]
    );
    assert_eq!(
        threads[0].guesses()[0].reasons()[1].text(),
        "Ø4.98 is the ASME B18.2.8 normal clearance hole for #8-32 UNC"
    );
}

#[test]
fn an_inch_clearance_hole_that_is_a_tap_drill_stays_possible() {
    // #1's normal hole, a #43 drill, is #4-40's tap drill.
    let threads = block(0.089 * 25.4, None)
        .possible_threads()
        .expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(
            ThreadSide::Internal,
            0.089 * 25.4,
            guesses(&[("#4-40 UNC", Possible)])
        )]
    );
}

#[test]
fn a_shaft_at_the_major_diameter_with_a_chamfered_end_is_likely_its_thread() {
    let threads = chamfered_rod()
        .possible_threads()
        .expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(
            ThreadSide::External,
            8.,
            guesses(&[("M8", Likely), ("M8x1", Likely), ("M8x0.75", Likely)])
        )]
    );
    assert_eq!(
        first_reasons(&threads[0]),
        [
            ThreadReasonKind::MajorDiameter,
            ThreadReasonKind::ChamferedEnd
        ]
    );
    assert_eq!(threads[0].length(), 19.3);
}

#[test]
fn a_hole_at_the_basic_minor_diameter_is_likely_its_thread() {
    let threads = block(6.647, None)
        .possible_threads()
        .expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(ThreadSide::Internal, 6.647, guesses(&[("M8", Likely)]))]
    );
    assert_eq!(
        threads[0].guesses()[0].reasons()[0].text(),
        "Ø6.647 is M8's basic minor diameter (Inventor, Solid Edge and CATIA model tapped holes there)"
    );
}

#[test]
fn an_accepted_guess_is_recorded_and_no_longer_possible() {
    let mut block = drilled_block();
    let [thread] = &block.possible_threads().expect("possible threads")[..] else {
        panic!("one possible thread");
    };
    let spec = thread.guesses()[0].spec().clone();
    block
        .thread(thread.faces(), spec)
        .expect("the guess recorded");
    let recorded = block.threads();
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0]
            .spec(&block)
            .expect("a spec")
            .designation()
            .as_deref(),
        Some("M6")
    );
    assert_eq!(block.possible_threads().expect("possible threads"), []);
}

#[test]
fn a_hole_s_features_name_its_possible_thread() {
    let block = drilled_block();
    let features = block
        .features_with_occlusion(0.1, 10., false)
        .expect("features");
    let [hole] = &features.holes[..] else {
        panic!("one hole");
    };
    assert_eq!(
        hole.possible_thread.as_ref(),
        block.possible_threads().expect("possible threads").first()
    );
    assert_eq!(hole.thread, None);
}

#[test]
fn a_bolt_in_a_hole_of_its_tap_drill_is_strongly_its_thread_in_both() {
    let plate = block(5., None);
    let bolt = Part::cylinder(3., 30., None).expect("a bolt");
    let placed = possible_threads_placed(&[
        (&plate, Location::IDENTITY, None),
        (&bolt, located(0., 0., 5.), None),
    ])
    .expect("possible threads");
    let separate = possible_threads_placed(&[
        (&plate, Location::IDENTITY, None),
        (&bolt, located(0., 0., 5.), Some(&[])),
    ])
    .expect("empty placement");
    assert_eq!(
        summary(&separate[0]),
        summary(&plate.possible_threads().expect("plate alone"))
    );
    assert!(separate[1].is_empty());
    assert_eq!(
        summary(&placed[0]),
        [(ThreadSide::Internal, 5., guesses(&[("M6", Strong)]))]
    );
    assert_eq!(
        first_reasons(&placed[0][0]),
        [ThreadReasonKind::TapDrill, ThreadReasonKind::MatingPart]
    );
    assert_eq!(
        summary(&placed[1]),
        [(
            ThreadSide::External,
            6.,
            guesses(&[("M6", Strong), ("M6x0.75", Possible)])
        )]
    );
    assert_eq!(
        placed[1][0].guesses()[0].reasons()[1].text(),
        "a coaxial Ø5 hole of another part goes over it"
    );
    // Apart, the bolt's size alone is possible.
    assert_eq!(
        summary(&bolt.possible_threads().expect("possible threads")),
        [(
            ThreadSide::External,
            6.,
            guesses(&[("M6", Possible), ("M6x0.75", Possible)])
        )]
    );
}

/// A STEP file's text with `entities` added to its data, each `#{n}` in them renumbered past the
/// file's own, and `{face}`, `{brep}`, `{context}` and `{shape}` the ids of the block's hole face,
/// its solid's representation, that representation's context and its shape.
fn with_entities(text: &str, entities: &str) -> String {
    let all = text
        .lines()
        .filter_map(|line| {
            let (id, rest) = line.strip_prefix('#')?.split_once('=')?;
            Some((id.parse::<u32>().ok()?, rest.to_owned()))
        })
        .collect::<Vec<_>>();
    let find = |starts: &str| {
        all.iter()
            .find(|(_, rest)| rest.starts_with(starts))
            .unwrap_or_else(|| panic!("{starts} in {text}"))
    };
    let (brep, rest) = find("ADVANCED_BREP_SHAPE_REPRESENTATION(");
    let context = rest
        .rsplit_once(",#")
        .and_then(|(_, c)| c.strip_suffix(");"))
        .expect("a context");
    let shape = find("PRODUCT_DEFINITION_SHAPE(").0;
    let after = all.iter().map(|(id, _)| id).max().expect("entities") + 1;
    let mut added = entities.to_owned();
    for n in (1..100).rev() {
        for end in ["=", ",", ")"] {
            added = added.replace(&format!("#{n}{end}"), &format!("#{}{end}", after + n));
        }
    }
    let added = added
        .replace("{face}", &format!("#{}", hole_face(text)))
        .replace("{brep}", &format!("#{brep}"))
        .replace("{context}", &format!("#{context}"))
        .replace("{shape}", &format!("#{shape}"));
    let end = text.rfind("ENDSEC;").expect("a data section");
    format!("{}{added}\n{}", &text[..end], &text[end..])
}

/// The id of the block's hole face in a STEP file's text: its one face on a cylinder.
fn hole_face(text: &str) -> u32 {
    let all = text
        .lines()
        .filter_map(|line| {
            let (id, rest) = line.strip_prefix('#')?.split_once('=')?;
            Some((id.parse::<u32>().ok()?, rest))
        })
        .collect::<Vec<_>>();
    all.iter()
        .filter(|(_, rest)| rest.starts_with("ADVANCED_FACE("))
        .find(|(_, rest)| {
            let surface = rest.rsplit(",#").next().and_then(|r| r.split(',').next());
            all.iter().any(|(id, s)| {
                Some(id.to_string().as_str()) == surface && s.starts_with("CYLINDRICAL_SURFACE(")
            })
        })
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("a hole face in {text}"))
}

/// A graphic callout on the hole's face, with `TEXT` its text for validation, as AP242 files give
/// one that is no dimension: a shape aspect of the face, a callout in a draughting model, and its
/// text as a validation property.
const GRAPHIC_CALLOUT: &str = "
#1=SHAPE_ASPECT('','',{shape},.F.);
#2=GEOMETRIC_ITEM_SPECIFIC_USAGE('','PMI',#1,{brep},{face});
#3=DRAUGHTING_CALLOUT('',());
#4=DRAUGHTING_MODEL('',(#3),{context});
#5=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#1,#4,#3);
#6=CHARACTERIZED_ITEM_WITHIN_REPRESENTATION('','',#3,#4);
#7=PROPERTY_DEFINITION('pmi validation property','',#6);
#8=PROPERTY_DEFINITION_REPRESENTATION(#7,#9);
#9=REPRESENTATION('',(#10),{context});
#10=DESCRIPTIVE_REPRESENTATION_ITEM('equivalent unicode string','TEXT');
";

/// The block with a Ø6.8 hole 12 deep, written to a STEP file and read back with `callout` on its
/// hole's face.
fn read_with_callout(callout: &str) -> std::sync::Arc<Part> {
    read_hole_with_callout(6.8, callout)
}

/// The block with a hole of `diameter` 12 deep, written to a STEP file and read back with
/// `callout` on its hole's face.
fn read_hole_with_callout(diameter: f64, callout: &str) -> std::sync::Arc<Part> {
    let text = export_step(&[&block(diameter, Some(12.))]).expect("the block written");
    let text = with_entities(&text, &GRAPHIC_CALLOUT.replace("TEXT", callout));
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
    assert_eq!(read.warnings, Vec::<String>::new());
    let part = read.parts[0].clone();
    assert_eq!(part.threads(), []);
    part
}

#[test]
fn a_graphic_callout_that_fits_is_its_thread_with_its_depth() {
    let part = read_with_callout("M8x1.25-6H \u{21a7}9");
    let threads = part.possible_threads().expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(ThreadSide::Internal, 6.8, guesses(&[("M8-6H", Strong)]))]
    );
    let guess = &threads[0].guesses()[0];
    assert_eq!(guess.length(), Some(9.));
    assert_eq!(
        guess.reasons().iter().map(|r| r.text()).collect::<Vec<_>>(),
        [
            "Ø6.8 is the tap drill for M8 (SolidWorks, FreeCAD and Creo model tapped holes there)",
            "callout 'M8x1.25-6H \u{21a7}9' on this face",
        ]
    );
    let notes = threads[0].faces()[0].notes(&part).expect("notes");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind(), FaceNoteKind::Callout);
    assert_eq!(notes[0].text(), "M8x1.25-6H \u{21a7}9");
    // The notes are kept in a pickle.
    let restored =
        Part::from_pickle_bytes(&part.pickle_bytes().expect("pickled")).expect("restored");
    assert_eq!(
        summary(&restored.possible_threads().expect("possible threads")),
        summary(&threads)
    );
}

#[test]
fn a_callout_that_does_not_fit_is_possible_beside_the_size_s_guess() {
    let part = read_with_callout("M6-6H");
    let threads = part.possible_threads().expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(
            ThreadSide::Internal,
            6.8,
            guesses(&[("M8", Possible), ("M6-6H", Possible)])
        )]
    );
    assert_eq!(
        threads[0].guesses()[1].reasons()[0].text(),
        "callout 'M6-6H' names M6-6H, but Ø6.8 does not fit it"
    );
}

#[test]
fn a_hole_drilled_at_an_inch_clearance_fraction_is_its_clearance_hole() {
    // A 9/32 drill, 0.28125 inch, is ASME B18.2.8's normal hole for 1/4, printed as 0.281.
    let part = read_hole_with_callout(9. / 32. * 25.4, "1/4-20 UNC");
    let threads = part.possible_threads().expect("possible threads");
    assert_eq!(
        threads[0].guesses()[0]
            .reasons()
            .iter()
            .map(|r| (r.kind(), r.text()))
            .collect::<Vec<_>>(),
        [
            (
                ThreadReasonKind::Callout,
                "callout '1/4-20 UNC' names 1/4-20 UNC, but Ø7.1437 does not fit it"
            ),
            (
                ThreadReasonKind::ClearanceSize,
                "Ø7.1437 is the ASME B18.2.8 normal clearance hole for 1/4-20 UNC"
            ),
        ]
    );
}

#[test]
fn a_file_from_a_tap_drill_program_makes_a_tap_drill_hole_likely() {
    let text = export_step(&[&block(6.8, None)]).expect("the block written");
    let text = text.replace("'golf_step_io','golf'", "'golf_step_io','SolidWorks 2024'");
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
    let part = &read.parts[0];
    assert_eq!(part.source().program(), Some("SolidWorks 2024"));
    let threads = part.possible_threads().expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(ThreadSide::Internal, 6.8, guesses(&[("M8", Likely)]))]
    );
    assert_eq!(
        threads[0].guesses()[0].reasons()[0].text(),
        "Ø6.8 is the tap drill for M8 (SolidWorks, FreeCAD and Creo model tapped holes there); the file is from SolidWorks 2024"
    );
}

#[test]
fn a_solid_named_for_its_thread_is_that_thread() {
    let mut rod = Part::cylinder(3., 20., None).expect("a rod");
    rod.set_name("M6 x 1mm Thread").expect("named");
    let text = export_step(&[&rod]).expect("the rod written");
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
    let part = &read.parts[0];
    assert_eq!(part.source().name(), Some("M6 x 1mm Thread"));
    let threads = part.possible_threads().expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(
            ThreadSide::External,
            6.,
            guesses(&[("M6", Strong), ("M6x0.75", Possible)])
        )]
    );
    assert_eq!(
        threads[0].guesses()[0].reasons()[1].text(),
        "the part is named 'M6 x 1mm Thread'"
    );
}

#[test]
fn a_face_in_solid_edge_s_thread_colour_is_likely_a_thread() {
    let mut rod = Part::cylinder(3., 20., None).expect("a rod");
    let side = rod
        .faces()
        .iter()
        .copied()
        .find(|f| f.kind(&rod).expect("a face") == SurfaceKind::Cylinder)
        .expect("the rod's side");
    let colour = Colour {
        red: 0.1875,
        green: 0.75,
        blue: 0.581_249_9,
        alpha: None,
    };
    rod.set_face_colour(&side, Some(colour)).expect("coloured");
    let text = export_step(&[&rod]).expect("the rod written");
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
    let threads = read.parts[0].possible_threads().expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(
            ThreadSide::External,
            6.,
            guesses(&[("M6", Likely), ("M6x0.75", Likely)])
        )]
    );
    assert_eq!(
        first_reasons(&threads[0]),
        [
            ThreadReasonKind::MajorDiameter,
            ThreadReasonKind::ThreadColour
        ]
    );
}

#[test]
fn a_face_s_name_is_kept_as_a_note() {
    let text = export_step(&[&block(6.8, None)]).expect("the block written");
    let face = hole_face(&text);
    let text = text.replace(
        &format!("#{face}=ADVANCED_FACE(''"),
        &format!("#{face}=ADVANCED_FACE('M8 tapped'"),
    );
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file read");
    let part = &read.parts[0];
    let threads = part.possible_threads().expect("possible threads");
    assert_eq!(
        summary(&threads),
        [(ThreadSide::Internal, 6.8, guesses(&[("M8", Strong)]))]
    );
    let notes = threads[0].faces()[0].notes(part).expect("notes");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind(), FaceNoteKind::Name);
    assert_eq!(notes[0].text(), "M8 tapped");
}
