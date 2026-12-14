/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use golf_core::part::ShellKind;
use golf_test_data::TestData;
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
