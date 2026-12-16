/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use golf_core::part::ShellKind;
use golf_test_data::TestData;
use golf_threads::Side;
use golf_xt_io::ReadError;
use golf_xt_io::ReadOptions;
use golf_xt_io::read;
use golf_xt_step::BodySkip;
use golf_xt_step::ConvertError;
use golf_xt_step::Omission;

/// Relative volume rounding for planar parts.
const PLANAR_VOLUME: f64 = 1e-12;

/// Relative volume allowance for the integration of curved faces.
const CURVED_VOLUME: f64 = 1e-8;

fn solid_volume(file: TestData, face_count: usize, void_count: usize) -> f64 {
    let imported = read(&file.bytes(), &ReadOptions::default()).expect("the file reads");
    assert!(imported.is_complete(), "{}", imported.report);
    assert_eq!(imported.step.warnings, vec![], "{}", file.label);
    let parts: Vec<_> = imported
        .step
        .assembly
        .parts()
        .map(|(_, part)| part)
        .collect();
    assert_eq!(parts.len(), 1, "{}", file.label);
    assert_eq!(
        imported.step.assembly.body_instances().len(),
        1,
        "{}",
        file.label
    );
    let part = parts[0];
    assert_eq!(part.faces().count(), face_count, "{}", file.label);
    assert_eq!(part.validate(), vec![], "{}", file.label);
    let voids = part
        .shells()
        .filter(|&(key, _)| {
            part.shell_kind(key).expect("the shell exists") == Some(ShellKind::Void)
        })
        .count();
    assert_eq!(voids, void_count, "{}", file.label);
    part.mass_properties()
        .expect("every face has a domain")
        .volume
}

fn assert_volume(actual: f64, expected: f64, relative: f64) {
    assert!(
        (actual - expected).abs() <= relative * expected.abs(),
        "expected {expected} mm³, measured {actual} mm³"
    );
}

#[test]
fn the_text_nut_reads_as_a_solid_with_its_volume() {
    const VOLUME: f64 = PI * (25.4 * 25.4 - 12.7 * 12.7) * 25.4;
    assert_volume(
        solid_volume(golf_test_data::NUT_X_T, 4, 0),
        VOLUME,
        CURVED_VOLUME,
    );
}

#[test]
fn the_binary_block_reads_as_a_solid_with_its_volume() {
    const VOLUME: f64 = 100.0 * 20.0 * 60.0;
    assert_volume(
        solid_volume(golf_test_data::BLOCK_X_B, 6, 0),
        VOLUME,
        PLANAR_VOLUME,
    );
}

#[test]
fn the_binary_spine_reads_as_a_solid_with_a_void_and_its_volume() {
    // golf's volume, with each face closed to its edges' curves; the tolerant edges let them lie
    // up to 6e-4 from the faces' trims, so it has no closed form.
    const VOLUME: f64 = 0.151_642_477_434_598;
    // Relative allowance for the integrated volume on fitted edges.
    const FITTED_VOLUME: f64 = 1e-6;
    assert_volume(
        solid_volume(golf_test_data::SPINE_A_H_PLOS_X_B, 8, 1),
        VOLUME,
        FITTED_VOLUME,
    );
}

#[test]
fn the_solidworks_window_reads_as_a_solid_with_its_volume() {
    // The measured volume in cubic millimetres.
    const VOLUME: f64 = 17_034.373_068_320_66;
    let volume = solid_volume(golf_test_data::NIST_MTC_CRADA_POLYCARB_WINDOW_SLDPRT, 16, 0);
    assert_volume(volume, VOLUME, CURVED_VOLUME);
}

#[test]
fn bytes_that_are_no_cad_file_give_the_converter_error() {
    let result = read(b"not a CAD file", &ReadOptions::default());
    assert!(
        matches!(result, Err(ReadError::Convert(ConvertError::Extract(_)))),
        "{result:?}"
    );
}

#[test]
fn opens_names_xt_and_its_containers_by_extension() {
    let opened = [
        "a.x_t",
        "a.X_B",
        "a.xmt_txt",
        "a.xmt_bin",
        "a.SLDPRT",
        "a.sldasm",
        "a.par",
        "a.psm",
        "missing.prt",
        "a.CATPart",
        "a.step",
        "a",
    ]
    .map(|name| golf_xt_io::opens(std::path::Path::new(name)));
    assert_eq!(
        opened,
        [
            true, true, true, true, true, true, true, true, false, false, false, false
        ]
    );
}

/// golf_test_data's sheet annulus with a null surface pointer on its only face.
fn annulus_without_surface() -> String {
    let face = "14 4 4 13 ?0 0 5 3 10 +";
    let annulus = golf_test_data::sheet_annulus::nodes();
    assert!(annulus.contains(face), "the annulus has its face");
    annulus.replace(face, "14 4 4 13 ?0 0 5 3 0 +")
}

#[test]
fn a_missing_surface_makes_the_conversion_incomplete() {
    let imported = read(
        annulus_without_surface().as_bytes(),
        &ReadOptions::default(),
    )
    .expect("the annulus converts with an omission");
    assert!(!imported.is_complete());
    assert_eq!(
        imported.report.faces_left_out,
        BTreeMap::from([(Omission::NoSurface, 1)])
    );
    assert_eq!(
        imported.report.bodies_skipped,
        BTreeMap::from([(BodySkip::NoFace, 1)])
    );
    assert_eq!(imported.step.assembly.parts().count(), 0);
}

/// How far a thread's length may be from the hole's, in millimetres: the bore's extent is
/// measured from its geometry.
const THREAD_LENGTH: f64 = 1e-9;

/// A thread as its callout, side, length in millimetres and face count.
type Thread = (String, Side, f64, usize);

/// Each thread of the file's parts, sorted by callout then length; with the read's warnings and
/// the parts' face notes.
fn threads(file: TestData) -> (Vec<Thread>, Vec<String>, Vec<String>) {
    let imported = read(&file.bytes(), &ReadOptions::default()).expect("the file reads");
    let parts = imported
        .step
        .assembly
        .parts()
        .map(|(_, part)| part)
        .collect::<Vec<_>>();
    let mut found = parts
        .iter()
        .flat_map(|part| part.threads())
        .map(|(_, thread)| {
            (
                thread.spec.callout(),
                thread.side,
                thread.band[1].at() - thread.band[0].at(),
                thread.faces.len(),
            )
        })
        .collect::<Vec<_>>();
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.total_cmp(&b.2)));
    let warnings = imported
        .step
        .warnings
        .iter()
        .map(ToString::to_string)
        .collect();
    let notes = parts
        .iter()
        .flat_map(|part| part.face_notes())
        .map(|(_, note)| note.text.clone())
        .collect();
    (found, warnings, notes)
}

/// Asserts that `found` is `count` threads of each callout, internal, `length` long and on one
/// face, in the order given.
fn assert_threads(found: &[Thread], expected: &[(&str, usize, f64)]) {
    let expected = expected
        .iter()
        .flat_map(|&(callout, count, length)| std::iter::repeat_n((callout, length), count))
        .collect::<Vec<_>>();
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for ((callout, side, length, faces), (want, want_length)) in found.iter().zip(expected) {
        assert_eq!((callout.as_str(), *side, *faces), (want, Side::Internal, 1));
        assert!(
            (length - want_length).abs() <= THREAD_LENGTH,
            "{callout}: {length} mm, expected {want_length} mm"
        );
    }
}

#[test]
fn a_solidworks_tapped_hole_through_the_plate_threads_each_bore_through() {
    let (found, warnings, notes) = threads(golf_test_data::GEAR_PLATE2_SLDPRT);
    // M6x1.0 through a 5 mm plate, four times.
    assert_threads(&found, &[("M6", 4, 5.0)]);
    assert_eq!(warnings, Vec::<String>::new());
    // A callout read as a thread leaves no note.
    assert_eq!(notes, Vec::<String>::new());
}

#[test]
fn solidworks_blind_tapped_holes_thread_each_bore_as_deep_as_the_hole_wizard_says() {
    let (found, warnings, notes) = threads(golf_test_data::NIST_CTC_05_ASME1_RD_SW1802_SLDPRT);
    // 1/2-13 UNC 0.75 in deep three times, 3/8-16 UNC 1 in deep four times.
    assert_threads(&found, &[("1/2-13 UNC", 3, 19.05), ("3/8-16 UNC", 4, 25.4)]);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(notes, Vec::<String>::new());
}

#[test]
fn a_solidworks_screws_thread_that_does_not_fit_its_shank_is_a_warning_and_a_face_note() {
    // The active configuration, `Vis CHC M3x10`: a 3 mm shank 10 mm long with a 0.25 mm chamfer at
    // the tip. Its cosmetic thread says `M1.6` in every configuration of the file: the design table
    // changes the shank, not the thread. An M1.6 thread does not fit a 3 mm shank, so golf records
    // none and keeps the callout on the shank's face.
    let (found, warnings, notes) = threads(golf_test_data::CHC_SLDPRT);
    assert_eq!(found, []);
    // Each warning names the converted file's instance first.
    let problems = warnings
        .iter()
        .map(|w| {
            w.split_once(": ")
                .map_or(w.as_str(), |(_, problem)| problem)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        problems,
        [
            "M1.6 thread on a Ø3 face does not fit: on a shaft it needs Ø1.496 to 1.6, so it is left out"
        ]
    );
    assert_eq!(notes, ["M1.6 Filetages mécaniques (ISO)"]);
}
