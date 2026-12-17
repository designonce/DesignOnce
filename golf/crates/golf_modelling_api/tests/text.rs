/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Sketches. Text uses the font's curves, metrics and spacing.

use std::path::PathBuf;

use golf_modelling_api::Align;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Font;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_spaces::rounding;

// Abel has a capital height of 1434 font units. Each unit here is 0.01 mm.
const HEIGHT: f64 = 14.34;

fn abel() -> Font {
    let dir = std::env::var_os("GOLF_TEST_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../golf_test_data/fonts"));
    Font::File(dir.join("Abel-Regular.ttf"))
}

#[test]
fn letters_with_holes_extrude_as_two_closed_solids() {
    // Integrate (x dy - y dx)/2 on each line and quadratic in Abel, subtracting the holes.
    // A quadratic with controls a,b,c contributes (2 a×b + a×c + 2 b×c)/6.
    const AREA_IN_FONT_UNITS: f64 = 453_869. + 387_928.5;
    const DEPTH: f64 = 2.;
    const EXPECTED_VOLUME: f64 = AREA_IN_FONT_UNITS * 0.01 * 0.01 * DEPTH;
    // Each of the 53 boundary segments contributes at most the 21 × 15 mm box times depth.
    let integrated_volume = rounding::over(53, 21. * 15. * DEPTH);
    let letters = Sketch::text("OA", abel(), HEIGHT).expect("two letters in Abel");
    let curves = letters.curves().expect("the letter outlines");
    assert_eq!(curves.len(), 53);
    assert_eq!(
        curves
            .iter()
            .filter(|c| matches!(c, SketchCurve::Spline(s) if s.degree() == 2))
            .count(),
        32
    );

    let mut part = Part::empty().expect("an empty part");
    let sketch = part.add_sketch(&letters).expect("add the letters");
    let (_, profile) = part.part().profiles().next().expect("the text profile");
    assert_eq!(profile.wires.len(), 4);
    assert!(profile.wires.iter().all(|wire| wire.closed));
    let made = sketch
        .extrude(&mut part, DEPTH)
        .expect("extrude both letters");
    assert_eq!(made.regions.len(), 2);
    assert_eq!(part.num_solids(), 2);
    let issues = part.validate();
    assert!(issues.is_empty(), "{issues:?}");
    let volume = part.volume().expect("the volume of the letters");
    assert!(
        (volume - EXPECTED_VOLUME).abs() <= integrated_volume,
        "{volume} against {EXPECTED_VOLUME}"
    );
}

#[test]
fn advances_include_spaces_and_horizontal_pair_kerning() {
    // A advances 950 units, V ends at 930. The AV pair removes 41 units. A space adds 471.
    const KERNED: f64 = (950. - 41. + 930.) * 0.01;
    const SPACED: f64 = (950. + 471. + 930.) * 0.01;
    for (text, right) in [("AV", KERNED), ("A V", SPACED)] {
        let letters = Sketch::text(text, abel(), HEIGHT).expect("a pair of capitals");
        let (_, [x, y]) = letters.bounds().expect("the visible bounds");
        assert!(
            (x - right).abs() <= rounding::of(SPACED),
            "{text}: {x} against {right}"
        );
        assert!(
            (y - HEIGHT).abs() <= rounding::of(HEIGHT),
            "{text}: {y} against {HEIGHT}"
        );
    }
}

#[test]
fn text_requires_one_visible_line_and_a_positive_finite_height() {
    for (text, height) in [
        ("", HEIGHT),
        (" ", HEIGHT),
        ("O\nA", HEIGHT),
        ("A", 0.),
        ("A", -1.),
        ("A", f64::NAN),
        ("A", f64::INFINITY),
    ] {
        let error = Sketch::text(text, abel(), height).expect_err("invalid line or height");
        assert_eq!(error.kind, ErrorKind::InvalidArgument);
    }
}

#[test]
fn overlapping_underscores_make_one_region() {
    // Each bar is 1126 units wide and 117 high. The second starts 1122 units after the first.
    const UNION_AREA: f64 = (1126. + 1122.) * 117. * 0.01 * 0.01;
    let bars = Sketch::text("__", abel(), HEIGHT).expect("two overlapping bars");
    let solid = bars.extrude(1.).expect("one continuous bar");
    assert_eq!(solid.num_solids(), 1);
    let area = bars.area();
    assert!(
        (area - UNION_AREA).abs() <= rounding::of(UNION_AREA),
        "{area} against {UNION_AREA}"
    );
}

#[test]
fn a_centred_label_can_be_raised_or_engraved_on_a_plate() {
    let top = Plane::XY.offset(3.).expect("the top plane");
    let label = Sketch::text("OA", abel(), HEIGHT)
        .and_then(|s| s.aligned([Some(Align::Centre); 2]))
        .and_then(|s| s.placed_on(&top))
        .expect("the label on the top plane");
    for depth in [-1., 1.] {
        let mut plate = Part::cuboid(30., 20., 6., None).expect("the blank");
        let body = plate.bodies()[0];
        let sketch = plate.add_sketch(&label).expect("add the label");
        let edit = if depth < 0. {
            sketch.extrude_cut(&mut plate, &body, depth)
        } else {
            sketch.extrude_add(&mut plate, &body, depth)
        }
        .expect("edit the plate");
        assert_eq!(edit.regions.len(), 1);
        assert_eq!(edit.regions[0].end_faces.len(), 2);
        assert_eq!(plate.num_solids(), 1);
        assert!(plate.is_valid(), "{:?}", plate.validate());
        const BLANK_VOLUME: f64 = 30. * 20. * 6.;
        let expected = BLANK_VOLUME + depth * label.area();
        let volume = plate.volume().expect("the labelled plate's volume");
        let integrated_volume = rounding::over(plate.num_faces(), BLANK_VOLUME);
        assert!(
            (volume - expected).abs() <= integrated_volume,
            "{volume} against {expected}"
        );
    }
}
