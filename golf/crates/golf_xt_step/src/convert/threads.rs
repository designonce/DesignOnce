/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The threads of SolidWorks tapped holes and cosmetic threads, written on the cylinders of each
//! body as golf's thread attribute, with the thread's callout text beside it. golf's STEP reader
//! turns the attribute into a thread on each cylinder, and keeps the text on the faces of a
//! thread it cannot read.

use golf_spaces::Vector3;
use golf_step::Id;
use golf_step::Value;
use golf_sw_features::HoleThread;
use golf_sw_features::PartThreads;
use golf_sw_features::StandaloneThread;
use golf_sw_features::ThreadLength;
use golf_xt::model::FaceId;
use golf_xt::model::Model;
use golf_xt::model::Sense;
use golf_xt::model::SurfaceKind;

use crate::report::Report;
use crate::writer::MM_PER_M;
use crate::writer::Writer;
use crate::writer::logical;
use crate::writer::r;
use crate::writer::real;
use crate::writer::refs;
use crate::writer::s;

/// The name golf's STEP reader reads a thread attribute by, and the attribute's designation item.
const THREAD: &str = "thread";

/// How far a tap drill diameter the Hole Wizard writes may be from the bore's, in metres: half
/// the last digit of an inch diameter, which it writes to four decimals (27/64 in as 0.4219).
const TAP_DRILL_ROUNDING: f64 = 0.5e-4 * 0.0254;

/// The SolidWorks threads of a part, with whether a cylinder of a body written was found for
/// each.
#[derive(Debug, Default)]
pub(crate) struct Threads {
    holes: Vec<HoleThread>,
    standalone: Vec<StandaloneThread>,
    holes_placed: Vec<bool>,
    standalone_placed: Vec<bool>,
    /// The first body's product shape and representation, which an attribute that finds no face
    /// is written on.
    first: Option<Body>,
}

/// Where a body's attributes are written.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Body {
    /// The product's `PRODUCT_DEFINITION_SHAPE`.
    pub(crate) shape: Id,
    /// The body's shape representation.
    pub(crate) representation: Id,
    /// The representation's context.
    pub(crate) context: Id,
}

/// What one thread's attribute says.
struct Attribute<'a> {
    name: &'a str,
    designation: &'a str,
    callout: &'a str,
    length: ThreadLength,
}

impl<'a> From<&'a HoleThread> for Attribute<'a> {
    fn from(hole: &'a HoleThread) -> Self {
        Self {
            name: &hole.name,
            designation: &hole.designation,
            callout: &hole.callout,
            length: hole.length,
        }
    }
}

impl<'a> Attribute<'a> {
    /// A standalone thread's attribute; `None` for a blind thread of length 0. A thread golf has
    /// no designation for is given its callout, which golf's reader keeps on the faces.
    fn standalone(thread: &'a StandaloneThread) -> Option<Self> {
        Some(Self {
            name: &thread.name,
            designation: thread.designation.as_deref().unwrap_or(&thread.callout),
            callout: &thread.callout,
            length: thread.length?,
        })
    }
}

impl Threads {
    /// The threads of `part`, less its standalone threads of length 0.
    pub(crate) fn new(part: &PartThreads) -> Self {
        let standalone = part
            .standalone
            .iter()
            .filter(|t| t.length.is_some())
            .cloned()
            .collect::<Vec<_>>();
        Self {
            holes_placed: vec![false; part.holes.len()],
            standalone_placed: vec![false; standalone.len()],
            holes: part.holes.clone(),
            standalone,
            first: None,
        }
    }

    /// Writes each hole's attribute on the bores among the body's `faces`: the cylinders of the
    /// hole's feature whose diameter is its tap drill's, within the body's `precision` and
    /// [`TAP_DRILL_ROUNDING`], in metres. Then writes each standalone thread's attribute on the
    /// other cylinders on its side whose radius and axis are its own within `precision`.
    pub(crate) fn body(
        &mut self,
        model: &Model,
        writer: &mut Writer,
        body: Body,
        faces: &[(FaceId, Id)],
        precision: f64,
    ) {
        self.first.get_or_insert(body);
        let mut threaded = Vec::new();
        for (k, hole) in self.holes.iter().enumerate() {
            let bores = faces
                .iter()
                .filter(|&&(face, _)| {
                    feature_id(model, face) == Some(hole.feature_id)
                        && cylinder(model, face).is_some_and(|(_, _, r, _)| {
                            (2.0 * r - hole.tap_drill).abs() <= precision + TAP_DRILL_ROUNDING
                        })
                })
                .map(|&(face, id)| (face, id))
                .collect::<Vec<_>>();
            if bores.is_empty() {
                continue;
            }
            self.holes_placed[k] = true;
            threaded.extend(bores.iter().map(|&(face, _)| face));
            let ids = bores.iter().map(|&(_, id)| id).collect::<Vec<_>>();
            write(writer, &hole.into(), body, &ids);
        }
        for (k, standalone) in self.standalone.iter().enumerate() {
            let Some(attribute) = Attribute::standalone(standalone) else {
                continue;
            };
            let thread = &standalone.thread;
            let start = Vector3::from(thread.start);
            let along = start + Vector3::from(thread.direction) * thread.radius;
            let cylinders = faces
                .iter()
                .filter(|&&(face, _)| {
                    !threaded.contains(&face)
                        && cylinder(model, face).is_some_and(|(origin, axis, r, sense)| {
                            let off_axis = |p: Vector3| (p - origin).cross(axis).length();
                            (sense == Sense::Negative) == thread.internal
                                && (r - thread.radius).abs() <= precision
                                && off_axis(start) <= precision
                                && off_axis(along) <= precision
                        })
                })
                .map(|&(_, id)| id)
                .collect::<Vec<_>>();
            if cylinders.is_empty() {
                continue;
            }
            self.standalone_placed[k] = true;
            write(writer, &attribute, body, &cylinders);
        }
    }

    /// Writes the attribute of each thread no body has a cylinder of, with no faces, so that the
    /// reader warns that it is left out, and counts the threads in `report`.
    pub(crate) fn finish(self, writer: &mut Writer, report: &mut Report) {
        let count = |placed: &[bool]| placed.iter().filter(|p| **p).count();
        report.hole_threads += count(&self.holes_placed);
        report.hole_threads_unplaced += self.holes.len() - count(&self.holes_placed);
        report.cosmetic_threads += count(&self.standalone_placed);
        report.cosmetic_threads_unplaced += self.standalone.len() - count(&self.standalone_placed);
        let Some(body) = self.first else {
            return;
        };
        let holes = self
            .holes
            .iter()
            .zip(&self.holes_placed)
            .filter(|(_, p)| !**p)
            .map(|(hole, _)| Attribute::from(hole));
        let standalone = self
            .standalone
            .iter()
            .zip(&self.standalone_placed)
            .filter(|(_, p)| !**p)
            .filter_map(|(thread, _)| Attribute::standalone(thread));
        for attribute in holes.chain(standalone) {
            write(writer, &attribute, body, &[]);
        }
    }
}

/// The feature id of the face's `FACE_ID_2001`: its second integer.
fn feature_id(model: &Model, face: FaceId) -> Option<i32> {
    model
        .attributes_named(face, "FACE_ID_2001")
        .iter()
        .find_map(|a| match a.ints()? {
            &[_, feature, ..] => i32::try_from(feature).ok(),
            _ => None,
        })
}

/// The origin, axis (a unit vector in XT) and radius of the face's cylinder, in metres, and
/// whether the face's normal points away from the axis ([`Sense::Positive`]) or towards it;
/// `None` for a face on another surface.
fn cylinder(model: &Model, face: FaceId) -> Option<(Vector3, Vector3, f64, Sense)> {
    let face = model.face(face)?;
    let surface = model.surface(face.surface?)?;
    match &surface.kind {
        SurfaceKind::Cylinder(c) => Some((
            Vector3::from(c.origin),
            Vector3::from(c.axis),
            c.radius,
            face.sense.times(surface.sense),
        )),
        _ => None,
    }
}

/// A `SHAPE_ASPECT` named after the thread's feature on `faces` of `body`, golf's thread attribute
/// of it (the designation, and the length of a blind thread), and its callout as the aspect's
/// validation text.
fn write(writer: &mut Writer, hole: &Attribute, body: Body, faces: &[Id]) {
    let aspect = writer.add(
        "SHAPE_ASPECT",
        vec![
            s(&format!("{THREAD} {}", hole.name)),
            s(""),
            r(body.shape),
            logical(false),
        ],
    );
    for &face in faces {
        writer.add(
            "GEOMETRIC_ITEM_SPECIFIC_USAGE",
            vec![s(""), s(""), r(aspect), r(body.representation), r(face)],
        );
    }
    let mut items = vec![writer.add(
        "DESCRIPTIVE_REPRESENTATION_ITEM",
        vec![s(THREAD), s(hole.designation)],
    )];
    if let ThreadLength::Blind(length) = hole.length {
        let mm = writer.millimetre();
        items.push(writer.add(
            "MEASURE_REPRESENTATION_ITEM",
            vec![
                s("thread length"),
                Value::Typed(
                    "LENGTH_MEASURE".to_owned(),
                    Box::new(real(length * MM_PER_M)),
                ),
                r(mm),
            ],
        ));
    }
    property(writer, THREAD, aspect, &items, body.context);
    let text = writer.add(
        "DESCRIPTIVE_REPRESENTATION_ITEM",
        vec![s("equivalent unicode string"), s(hole.callout)],
    );
    property(
        writer,
        "pmi validation property",
        aspect,
        &[text],
        body.context,
    );
}

/// A `PROPERTY_DEFINITION` named `name` of `aspect`, represented by `items` in `context`.
fn property(writer: &mut Writer, name: &str, aspect: Id, items: &[Id], context: Id) {
    let definition = writer.add("PROPERTY_DEFINITION", vec![s(name), Value::Null, r(aspect)]);
    let representation = writer.add("REPRESENTATION", vec![s(name), refs(items), r(context)]);
    writer.add(
        "PROPERTY_DEFINITION_REPRESENTATION",
        vec![r(definition), r(representation)],
    );
}

#[cfg(test)]
mod tests {
    use golf_step_io::Problem;
    use golf_step_io::StepRead;

    use super::*;

    /// The part of `data` read through golf's STEP reader, with `edit` applied to its threads,
    /// and what the conversion reported.
    fn convert(
        data: &golf_test_data::TestData,
        edit: impl FnOnce(&mut PartThreads),
    ) -> (StepRead, Report) {
        let bytes = data.bytes();
        let extracted = golf_xt_extract::extract(&bytes).expect("the file extracts");
        let mut part = golf_sw_features::threads(&extracted);
        edit(&mut part);
        let mut threads = Threads::new(&part);
        let mut writer = Writer::new(data.label);
        let mut report = Report::default();
        for (index, stream) in extracted.main_streams().enumerate() {
            let (file, _) = crate::parse_stream(stream).expect("the stream parses");
            crate::convert::stream(
                &file,
                index,
                crate::Options::default().fit_tolerance,
                &[],
                &mut threads,
                &mut writer,
                &mut report,
            );
        }
        threads.finish(&mut writer, &mut report);
        let read = golf_step_io::read_data(&writer.finish(), &Default::default())
            .expect("the STEP data reads");
        (read, report)
    }

    /// Gear_Plate2's part, with `edit` applied to the threads of its tapped holes.
    fn gear_plate(edit: impl FnOnce(&mut Vec<HoleThread>)) -> (StepRead, Report) {
        convert(&golf_test_data::GEAR_PLATE2_SLDPRT, |part| {
            edit(&mut part.holes)
        })
    }

    #[test]
    fn a_hole_with_no_bore_is_written_without_faces_and_the_reader_warns() {
        let (read, report) = gear_plate(|holes| holes[0].feature_id = -2);
        assert_eq!((report.hole_threads, report.hole_threads_unplaced), (0, 1));
        let problems = read.warnings.iter().map(|w| &w.problem).collect::<Vec<_>>();
        assert!(
            matches!(problems[..], [Problem::ThreadNotPlaced]),
            "{problems:?}"
        );
        let (_, part) = read.assembly.parts().next().expect("the plate is read");
        assert_eq!(part.threads().count(), 0);
        assert_eq!(part.face_notes().count(), 0);
    }

    #[test]
    fn a_thread_golf_cannot_name_is_left_as_its_callout_on_the_bores() {
        let (read, report) = gear_plate(|holes| holes[0].designation = "X6".to_owned());
        assert_eq!((report.hole_threads, report.hole_threads_unplaced), (1, 0));
        let problems = read.warnings.iter().map(|w| &w.problem).collect::<Vec<_>>();
        assert!(matches!(problems[..], [Problem::Thread(_)]), "{problems:?}");
        let (_, part) = read.assembly.parts().next().expect("the plate is read");
        assert_eq!(part.threads().count(), 0);
        let notes = part
            .face_notes()
            .map(|(_, note)| (note.text.as_str(), note.faces.len()))
            .collect::<Vec<_>>();
        assert_eq!(notes, [("M6x1.0 Tapped Hole (ANSI Metric, M6x1.0)", 4)]);
    }

    /// A cosmetic thread of `designation` through a cylinder of `radius` whose axis runs along x
    /// through `origin`.
    fn on_the_boss(
        designation: &str,
        internal: bool,
        radius: f64,
        origin: [f64; 2],
    ) -> StandaloneThread {
        StandaloneThread {
            feature_id: 1000,
            name: "Cosmetic Thread1".to_owned(),
            designation: Some(designation.to_owned()),
            callout: format!("{designation} (test)"),
            thread: golf_sw_features::CosmeticThread {
                record: 0,
                offset: 0,
                end: golf_sw_features::ThreadEnd::Through,
                thread_depth: 0.003,
                internal,
                radius,
                start: [0., origin[0], origin[1]],
                direction: [1., 0., 0.],
                standard: "ISO".to_owned(),
                kind: String::new(),
                size: designation.to_owned(),
                description: String::new(),
            },
            length: Some(ThreadLength::Through),
        }
    }

    /// The radius of the 16 in boss of the NIST CTC 05 part (feature 73), and where its axis,
    /// along x, crosses the yz plane, in metres.
    fn boss() -> (f64, [f64; 2]) {
        let bytes = golf_test_data::NIST_CTC_05_ASME1_RD_SW1802_SLDPRT.bytes();
        let extracted = golf_xt_extract::extract(&bytes).expect("the file extracts");
        let stream = extracted
            .main_streams()
            .next()
            .expect("the part has a body");
        let (file, _) = crate::parse_stream(stream).expect("the stream parses");
        let model = Model::build(&file);
        model
            .faces()
            .find_map(|face| {
                let (origin, _, r, sense) = cylinder(&model, face.id)?;
                (feature_id(&model, face.id) == Some(73) && sense == Sense::Positive)
                    .then_some((r, [origin.y, origin.z]))
            })
            .expect("feature 73 makes the boss's cylinder")
    }

    #[test]
    fn a_thread_on_a_shaft_is_written_on_its_cylinder_and_read_as_external() {
        // The screw's thread says M1.6 on its 3 mm shank; given M3, golf records it.
        let (read, report) = convert(&golf_test_data::CHC_SLDPRT, |part| {
            part.standalone[0].designation = Some("M3".to_owned());
        });
        assert_eq!(
            (report.cosmetic_threads, report.cosmetic_threads_unplaced),
            (1, 0)
        );
        assert_eq!(read.warnings, []);
        let (_, part) = read.assembly.parts().next().expect("the screw is read");
        let threads = part
            .threads()
            .map(|(_, t)| (t.spec.callout(), t.side, t.faces.len()))
            .collect::<Vec<_>>();
        assert_eq!(
            threads,
            [("M3".to_owned(), golf_threads::Side::External, 1)]
        );
        assert_eq!(part.face_notes().count(), 0);
    }

    #[test]
    fn a_thread_that_does_not_fit_its_shaft_is_a_warning_and_its_callout_a_face_note() {
        let (radius, axis) = boss();
        let (read, report) = convert(
            &golf_test_data::NIST_CTC_05_ASME1_RD_SW1802_SLDPRT,
            |part| part.standalone = vec![on_the_boss("M6x1", false, radius, axis)],
        );
        assert_eq!(
            (report.cosmetic_threads, report.cosmetic_threads_unplaced),
            (1, 0)
        );
        let problems = read.warnings.iter().map(|w| &w.problem).collect::<Vec<_>>();
        let [
            Problem::ThreadMisfit {
                designation, side, ..
            },
        ] = problems[..]
        else {
            panic!("{problems:?}");
        };
        assert_eq!(
            (designation.as_str(), *side),
            ("M6", golf_threads::Side::External)
        );
        let (_, part) = read.assembly.parts().next().expect("the part is read");
        // The tapped holes' seven threads only.
        assert_eq!(part.threads().count(), 7);
        let notes = part
            .face_notes()
            .map(|(_, note)| (note.text.as_str(), note.faces.len()))
            .collect::<Vec<_>>();
        assert_eq!(notes, [("M6x1 (test)", 4)]);
    }

    #[test]
    fn a_thread_is_not_placed_on_a_cylinder_of_the_other_side_or_another_axis() {
        let (radius, axis) = boss();
        for thread in [
            on_the_boss("M6x1", true, radius, axis),
            on_the_boss("M6x1", false, radius, [axis[0] + 0.001, axis[1]]),
            on_the_boss("M6x1", false, radius + 0.001, axis),
        ] {
            let (read, report) = convert(
                &golf_test_data::NIST_CTC_05_ASME1_RD_SW1802_SLDPRT,
                |part| part.standalone = vec![thread],
            );
            assert_eq!(
                (report.cosmetic_threads, report.cosmetic_threads_unplaced),
                (0, 1)
            );
            let problems = read.warnings.iter().map(|w| &w.problem).collect::<Vec<_>>();
            assert!(
                matches!(problems[..], [Problem::ThreadNotPlaced]),
                "{problems:?}"
            );
        }
    }
}
