/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract of `golf_threads`: every computed column agrees with a printed table from another
//! source, designations read back what they write, and the tables are in order.

use golf_threads::Designation;
use golf_threads::Form;
use golf_threads::Hand;
use golf_threads::Series;
use golf_threads::Side;
use golf_threads::Spec;
use golf_threads::Taper;
use golf_threads::ThreadError;

/// Millimetres in an inch.
const MM_PER_INCH: f64 = 25.4;

/// The round-off of computing a diameter below 1000 mm in f64, far below any printed digit.
const FLOAT_NOISE: f64 = 1e-9;

/// How far a printed value may be from the exact value: half its last digit.
fn half_digit(decimals: i32) -> f64 {
    0.5 * 10f64.powi(-decimals) + FLOAT_NOISE
}

/// The rows of a reference file: tab-separated fields, without the `# ` comment lines.
fn rows(text: &str) -> Vec<Vec<&str>> {
    text.lines()
        .filter(|line| !line.starts_with("# ") && !line.is_empty())
        .map(|line| line.split('\t').collect())
        .collect()
}

fn number(text: &str) -> f64 {
    text.parse()
        .expect("a reference file's numbers are plain decimals")
}

fn named(designation: &str) -> Spec {
    Spec::named(designation)
        .unwrap_or_else(|error| panic!("`{designation}` should name a listed thread: {error}"))
}

/// The rows of a reference file that disagree with the computed values.
#[derive(Default)]
struct Mismatches(Vec<String>);

impl Mismatches {
    /// Checks a computed value against a printed one to `decimals` places, with `extra` for a
    /// source's known difference in rounding.
    fn check(&mut self, what: &str, computed: f64, printed: &str, decimals: i32, extra: f64) {
        let value = number(printed);
        if (computed - value).abs() > half_digit(decimals) + extra {
            self.0
                .push(format!("{what}: computed {computed}, printed {printed}"));
        }
    }

    fn assert_none(self) {
        assert!(
            self.0.is_empty(),
            "{} rows disagree:\n{}",
            self.0.len(),
            self.0.join("\n")
        );
    }
}

#[test]
fn metric_basic_dimensions_match_iso_724() {
    let mut m = Mismatches::default();
    let table = rows(include_str!("reference/metric_basic.tsv"));
    assert_eq!(
        table.len(),
        metric_sizes().len(),
        "the file lists every ISO 261 size"
    );
    for row in table {
        let [designation, pitch, pitch_diameter, minor] = row[..] else {
            panic!("metric_basic.tsv has four columns")
        };
        let spec = named(designation);
        assert_eq!(spec.pitch(), number(pitch), "{designation} pitch");
        let internal = spec.diameters(Side::Internal);
        assert_eq!(
            spec.diameters(Side::External),
            internal,
            "{designation}: one basic profile"
        );
        m.check(designation, internal.pitch, pitch_diameter, 3, 0.);
        m.check(designation, internal.minor, minor, 3, 0.);
    }
    m.assert_none();
}

/// DIN 13-1 prints D1 to three decimals, and Wikipedia rounds that again to two: half the third
/// decimal more.
const THIRD_DECIMAL: f64 = 0.000_5;

#[test]
fn metric_coarse_pitches_match_din_13() {
    let mut m = Mismatches::default();
    for row in rows(include_str!("reference/metric_din13_wikipedia.tsv")) {
        let [designation, pitch, minor] = row[..] else {
            panic!("metric_din13_wikipedia.tsv has three columns")
        };
        let spec = named(designation);
        assert_eq!(spec.pitch(), number(pitch), "{designation} is coarse");
        m.check(
            designation,
            spec.diameters(Side::Internal).minor,
            minor,
            2,
            THIRD_DECIMAL,
        );
    }
    m.assert_none();
}

fn metric_sizes() -> Vec<Designation> {
    Designation::listed(Series::Metric)
}

/// The first grade a column group of `metric_tolerances.tsv` gives a value for.
fn first_grade(fields: &[&str], grades: &[u8]) -> u8 {
    grades
        .iter()
        .zip(fields)
        .find(|(_, field)| **field != "-")
        .map(|(grade, _)| *grade)
        .expect("ISO 965-1 gives every size at least one grade")
}

#[test]
fn metric_deviations_and_tolerances_match_iso_965_1() {
    const MAJOR: [u8; 3] = [4, 6, 8];
    const EXTERNAL_PITCH: [u8; 7] = [3, 4, 5, 6, 7, 8, 9];
    const INTERNAL: [u8; 5] = [4, 5, 6, 7, 8];
    let micrometres = |millimetres: f64| millimetres * 1000.;
    for row in rows(include_str!("reference/metric_tolerances.tsv")) {
        let (designation, fields) = row.split_first().expect("each row has a designation");
        assert_eq!(
            fields.len(),
            23,
            "{designation}: 23 columns after the designation"
        );
        let [es_e, es_f, es_g] = [fields[0], fields[1], fields[2]];
        let major = &fields[3..6];
        let external_pitch = &fields[6..13];
        let internal_minor = &fields[13..18];
        let internal_pitch = &fields[18..23];
        let spec = named(designation);
        let basic = spec.diameters(Side::External);
        let major_grade = first_grade(major, &MAJOR);
        let pitch_grade = first_grade(external_pitch, &EXTERNAL_PITCH);
        let minor_grade = first_grade(internal_minor, &INTERNAL);
        let internal_pitch_grade = first_grade(internal_pitch, &INTERNAL);
        let with = |class: String| spec.with_class(&class);
        let compare =
            |what: String, class: String, printed: &str, value: &dyn Fn(Spec) -> f64| match (
                printed,
                with(class.clone()),
            ) {
                ("-", Err(ThreadError::Class { .. })) => {}
                ("-", other) => panic!("{what}: ISO 965-1 has no {class}, but got {other:?}"),
                (printed, Ok(classed)) => {
                    let computed = micrometres(value(classed));
                    assert!(
                        (computed - number(printed)).abs() <= micrometres(FLOAT_NOISE),
                        "{what}: computed {computed} µm, printed {printed}"
                    );
                }
                (_, Err(error)) => panic!("{what}: {class} should be a class: {error}"),
            };
        for (letter, printed) in [('e', es_e), ('f', es_f), ('g', es_g)] {
            compare(
                format!("{designation} es of {letter}"),
                format!("{pitch_grade}{letter}{major_grade}{letter}"),
                printed,
                &|classed| basic.major - classed.diameters(Side::External).major,
            );
        }
        let width = |side: Side, pick: fn(golf_threads::Limits) -> golf_threads::Bounds| {
            move |classed: Spec| {
                let bounds = pick(classed.limits(side).expect("a class has limits"));
                bounds.max.expect("a maximum") - bounds.min.expect("a minimum")
            }
        };
        for (grade, printed) in MAJOR.iter().zip(major.iter()) {
            compare(
                format!("{designation} Td grade {grade}"),
                format!("{pitch_grade}h{grade}h"),
                printed,
                &width(Side::External, |limits| limits.major),
            );
        }
        for (grade, printed) in EXTERNAL_PITCH.iter().zip(external_pitch) {
            compare(
                format!("{designation} Td2 grade {grade}"),
                format!("{grade}h{major_grade}h"),
                printed,
                &width(Side::External, |limits| limits.pitch),
            );
        }
        for (grade, printed) in INTERNAL.iter().zip(internal_minor) {
            compare(
                format!("{designation} TD1 grade {grade}"),
                format!("{internal_pitch_grade}H{grade}H"),
                printed,
                &width(Side::Internal, |limits| limits.minor),
            );
        }
        for (grade, printed) in INTERNAL.iter().zip(internal_pitch) {
            compare(
                format!("{designation} TD2 grade {grade}"),
                format!("{grade}H{minor_grade}H"),
                printed,
                &width(Side::Internal, |limits| limits.pitch),
            );
        }
    }
}

#[test]
fn unified_basic_pitch_diameters_match_asme_b1_1() {
    let mut m = Mismatches::default();
    for row in rows(include_str!("reference/unified_basic.tsv")) {
        let [designation, pitch_diameter] = row[..] else {
            panic!("unified_basic.tsv has two columns")
        };
        let spec = named(designation);
        assert_eq!(designation_text(&spec), designation);
        m.check(
            designation,
            spec.diameters(Side::Internal).pitch / MM_PER_INCH,
            pitch_diameter,
            4,
            0.,
        );
    }
    m.assert_none();
}

#[test]
fn unified_series_match_the_thread_table() {
    let listed: Vec<String> = Designation::listed(Series::Unified)
        .iter()
        .map(ToString::to_string)
        .collect();
    for row in rows(include_str!("reference/unified_sizes_wikipedia.tsv")) {
        let (size, columns) = row.split_first().expect("each row has a size");
        for (series, tpi) in ["UNC", "UNF", "UNEF"].iter().zip(columns) {
            match *tpi {
                "?" => {}
                "-" => assert!(
                    !listed.iter().any(|d| d.starts_with(&format!("{size}-"))
                        && d.ends_with(&format!(" {series}"))),
                    "{size} has no {series}"
                ),
                tpi => {
                    named(&format!("{size}-{tpi} {series}"));
                }
            }
        }
    }
}

#[test]
fn unified_limits_match_asme_b1_1() {
    let mut m = Mismatches::default();
    for row in rows(include_str!("reference/unified_limits.tsv")) {
        let [designation, class, columns @ ..] = &row[..] else {
            panic!("unified_limits.tsv has a designation and a class")
        };
        let spec = named(&format!("{designation}-{class}"));
        let side = if class.ends_with('A') {
            Side::External
        } else {
            Side::Internal
        };
        let limits = spec.limits(side).expect("unified threads have limits");
        let computed = [
            limits.major.min,
            limits.major.max,
            limits.pitch.min,
            limits.pitch.max,
            limits.minor.min,
            limits.minor.max,
        ];
        for (computed, printed) in computed.iter().zip(columns) {
            if *printed != "-" {
                let computed = computed.expect("a limit the standard prints") / MM_PER_INCH;
                m.check(&format!("{designation}-{class}"), computed, printed, 4, 0.);
            }
        }
        // The allowance moves the maximum-material profile: the external maximum, the internal
        // minimum.
        let diameters = spec.diameters(side);
        let maximum_material = match side {
            Side::External => limits.major.max,
            Side::Internal => limits.major.min,
        };
        assert_eq!(
            Some(diameters.major),
            maximum_material,
            "{designation}-{class}"
        );
    }
    m.assert_none();
}

/// Machining Doctor computes ISO 228-1's pitch and minor diameters from the unrounded thread
/// height, which ISO 228-1 takes to three decimals: the pitch diameter differs by up to half that
/// digit, and the minor diameter, two heights down, by up to one digit.
const UNROUNDED_HEIGHT: f64 = 0.000_5;

#[test]
fn parallel_pipe_dimensions_match_iso_228_1() {
    let mut m = Mismatches::default();
    let table = rows(include_str!("reference/pipe_g.tsv"));
    assert_eq!(
        table.len(),
        Designation::listed(Series::ParallelPipe).len(),
        "every size"
    );
    for row in table {
        let [size, tpi, major, pitch, minor] = row[..] else {
            panic!("pipe_g.tsv has five columns")
        };
        let spec = named(&format!("G{size}"));
        assert_eq!(spec.form(), Form::Whitworth);
        m.check(size, MM_PER_INCH / spec.pitch(), tpi, 9, 0.);
        let diameters = spec.diameters(Side::External);
        m.check(size, diameters.major, major, 3, 0.);
        m.check(size, diameters.pitch, pitch, 3, UNROUNDED_HEIGHT);
        m.check(size, diameters.minor, minor, 3, 2. * UNROUNDED_HEIGHT);
    }
    for row in rows(include_str!("reference/pipe_g_wikipedia.tsv")) {
        let [size, tpi, major, minor] = row[..] else {
            panic!("pipe_g_wikipedia.tsv has four columns")
        };
        let spec = named(&format!("G{size}"));
        m.check(size, MM_PER_INCH / spec.pitch(), tpi, 9, 0.);
        let diameters = spec.diameters(Side::Internal);
        m.check(size, diameters.major, major, 3, 0.);
        m.check(size, diameters.minor, minor, 3, 0.);
    }
    m.assert_none();
}

#[test]
fn taper_pipe_dimensions_match_iso_7_1() {
    let mut m = Mismatches::default();
    let table = rows(include_str!("reference/pipe_r.tsv"));
    assert_eq!(
        3 * table.len(),
        Designation::listed(Series::TaperPipe).len(),
        "every size"
    );
    for row in table {
        let [size, tpi, gauge_length, major, pitch, minor] = row[..] else {
            panic!("pipe_r.tsv has six columns")
        };
        for (prefix, side, tapered) in [
            ("R", Side::External, true),
            ("Rc", Side::Internal, true),
            ("Rp", Side::Internal, false),
        ] {
            let spec = named(&format!("{prefix}{size}"));
            assert_eq!(spec.side(), Some(side), "{prefix}{size}");
            m.check(size, MM_PER_INCH / spec.pitch(), tpi, 9, 0.);
            match spec.taper() {
                Some(taper) => {
                    assert!(tapered, "{prefix}{size} is parallel");
                    m.check(size, taper.gauge_length, gauge_length, 1, 0.);
                }
                None => assert!(!tapered, "{prefix}{size} is taper"),
            }
            let diameters = spec.diameters(side);
            m.check(size, diameters.major, major, 2, 0.);
            m.check(size, diameters.pitch, pitch, 2, UNROUNDED_HEIGHT);
            m.check(size, diameters.minor, minor, 2, 2. * UNROUNDED_HEIGHT);
        }
    }
    m.assert_none();
}

/// ASME B1.20.1 rounds E0 to five decimals before it adds the taper to it: the pitch diameters
/// at other planes carry up to half that digit more.
const NPT_E0_ROUNDING: f64 = 0.000_005;

#[test]
fn npt_dimensions_match_asme_b1_20_1() {
    let mut m = Mismatches::default();
    let inches = |millimetres: f64| millimetres / MM_PER_INCH;
    let table = rows(include_str!("reference/npt_wikipedia.tsv"));
    assert_eq!(
        table.len(),
        Designation::listed(Series::Npt).len(),
        "every size"
    );
    for row in table {
        let [size, tpi, _outside, hand_tight, e1, effective, e2] = row[..] else {
            panic!("npt_wikipedia.tsv has seven columns")
        };
        let decimals = |text: &str| {
            i32::try_from(text.split_once('.').map_or(0, |(_, d)| d.len())).expect("short")
        };
        let spec = named(&format!("{size} NPT"));
        assert_eq!(designation_text(&spec), format!("{size}-{tpi} NPT"));
        let taper = spec.taper().expect("NPT is taper");
        let l1 = inches(taper.gauge_length);
        let l2 = inches(
            spec.effective_length()
                .expect("NPT has an effective length"),
        );
        let gauge = inches(spec.diameters(Side::External).pitch);
        m.check(size, l1, hand_tight, decimals(hand_tight), 0.);
        m.check(size, gauge, e1, decimals(e1), NPT_E0_ROUNDING);
        m.check(size, l2, effective, decimals(effective), 0.);
        m.check(
            size,
            gauge + Taper::RATE * (l2 - l1),
            e2,
            decimals(e2),
            NPT_E0_ROUNDING,
        );
    }
    for row in rows(include_str!("reference/npt_machiningdoctor.tsv")) {
        let [size, _tpi, _outside, hand_tight, e0, k0] = row[..] else {
            panic!("npt_machiningdoctor.tsv has six columns")
        };
        let spec = named(&format!("{size} NPT"));
        let l1 = inches(spec.taper().expect("NPT is taper").gauge_length);
        let gauge = spec.diameters(Side::External);
        m.check(size, l1, hand_tight, 5, 0.);
        m.check(size, inches(gauge.pitch) - Taper::RATE * l1, e0, 5, 0.);
        if k0 != "-" {
            m.check(size, inches(gauge.minor) - Taper::RATE * l1, k0, 4, 0.);
        }
    }
    m.assert_none();
}

#[test]
fn trapezoidal_dimensions_match_iso_2904() {
    let mut m = Mismatches::default();
    for row in rows(include_str!("reference/trapezoidal_gewinde_normen.tsv")) {
        let [designation, external_minor, internal_minor] = row[..] else {
            panic!("trapezoidal_gewinde_normen.tsv has three columns")
        };
        let spec = named(designation);
        m.check(
            designation,
            spec.diameters(Side::External).minor,
            external_minor,
            3,
            0.,
        );
        m.check(
            designation,
            spec.diameters(Side::Internal).minor,
            internal_minor,
            3,
            0.,
        );
    }
    for row in rows(include_str!("reference/trapezoidal_wikipedia.tsv")) {
        let [
            designation,
            pitch,
            external_minor,
            internal_minor,
            internal_major,
        ] = row[..]
        else {
            panic!("trapezoidal_wikipedia.tsv has five columns")
        };
        let spec = named(designation);
        let external = spec.diameters(Side::External);
        let internal = spec.diameters(Side::Internal);
        assert_eq!(
            external.pitch, internal.pitch,
            "{designation}: one pitch diameter"
        );
        m.check(designation, external.pitch, pitch, 1, 0.);
        m.check(designation, external.minor, external_minor, 1, 0.);
        m.check(designation, internal.minor, internal_minor, 1, 0.);
        m.check(designation, internal.major, internal_major, 1, 0.);
    }
    m.assert_none();
}

/// The designation a spec writes, empty for one with none.
fn designation_text(spec: &Spec) -> String {
    spec.designation()
        .map(|designation| designation.to_string())
        .unwrap_or_default()
}

#[test]
fn tables_are_in_size_order_with_no_repeats() {
    for series in Series::ALL {
        let listed = Designation::listed(series);
        let keys: Vec<(f64, f64)> = listed
            .iter()
            .filter(|designation| designation.side() != Some(Side::Internal))
            .map(|designation| {
                let spec = Spec::from(*designation);
                (spec.diameters(Side::External).major, spec.pitch())
            })
            .collect();
        assert!(!keys.is_empty(), "{series:?} lists sizes");
        for pair in keys.windows(2) {
            let ((major, pitch), (next_major, next_pitch)) = (pair[0], pair[1]);
            assert!(
                major < next_major || (major == next_major && pitch > next_pitch),
                "{series:?}: {pair:?} out of order"
            );
        }
        let mut names: Vec<String> = listed.iter().map(ToString::to_string).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), listed.len(), "{series:?} has no repeats");
    }
}

#[test]
fn a_metric_designation_without_a_pitch_names_the_largest_pitch() {
    let sizes = metric_sizes();
    let specs: Vec<(String, Spec)> = sizes
        .iter()
        .map(|designation| (designation.to_string(), Spec::from(*designation)))
        .collect();
    let mut diameters: Vec<f64> = specs
        .iter()
        .map(|(_, spec)| spec.diameters(Side::External).major)
        .collect();
    diameters.dedup();
    for diameter in diameters {
        let same: Vec<&(String, Spec)> = specs
            .iter()
            .filter(|(_, spec)| spec.diameters(Side::External).major == diameter)
            .collect();
        let coarse: Vec<&&(String, Spec)> = same
            .iter()
            .filter(|(name, _)| !name.contains('x'))
            .collect();
        let largest = same.iter().map(|(_, spec)| spec.pitch()).fold(0., f64::max);
        match coarse[..] {
            [] => assert!(
                Spec::metric_coarse(diameter).is_err(),
                "M{diameter} has no coarse pitch"
            ),
            [(_, spec)] => {
                assert_eq!(
                    spec.pitch(),
                    largest,
                    "M{diameter}'s coarse pitch is its largest"
                );
                assert_eq!(Spec::metric_coarse(diameter).as_ref(), Ok(spec));
            }
            _ => panic!("M{diameter} has more than one coarse pitch"),
        }
    }
}

/// Each listed designation with each modifier its series takes.
fn variants(designation: Designation) -> Vec<Spec> {
    let spec = Spec::from(designation);
    let classes: &[&str] = match designation.series() {
        Series::Metric => &["6g", "6h", "4h6h", "6H", "5H", "7G"],
        Series::Unified => &["1A", "2A", "3A", "1B", "2B", "3B"],
        Series::ParallelPipe => &["A", "B"],
        Series::Trapezoidal => &["7H", "8H"],
        Series::TaperPipe | Series::Npt => &[],
    };
    let mut specs = vec![spec, spec.left_handed()];
    specs.extend(
        classes
            .iter()
            .filter_map(|class| spec.with_class(class).ok()),
    );
    if !matches!(
        designation.series(),
        Series::ParallelPipe | Series::TaperPipe | Series::Npt
    ) {
        let three = spec
            .with_starts(3)
            .expect("a thread that is not a pipe thread takes starts");
        specs.extend([three, three.left_handed()]);
        specs.extend(
            classes
                .iter()
                .filter_map(|class| three.with_class(class).ok()),
        );
    }
    specs
}

#[test]
fn every_designation_reads_back_what_it_writes() {
    for series in Series::ALL {
        for designation in Designation::listed(series) {
            for spec in variants(designation) {
                let written = spec
                    .designation()
                    .expect("a listed thread has a designation");
                let text = written.to_string();
                let read = Designation::parse(&text)
                    .unwrap_or_else(|error| panic!("`{text}` should read back: {error}"));
                assert_eq!(read, written, "`{text}`");
                assert_eq!(Spec::from(read), spec, "`{text}`");
            }
        }
    }
}

#[test]
fn every_spelling_reads_as_its_canonical_form() {
    let spellings = [
        ("M6", "M6"),
        ("M6x1", "M6"),
        ("m6", "M6"),
        ("M 6 X 1", "M6"),
        ("M6×1", "M6"),
        ("M8 x 1", "M8x1"),
        ("M6x1-6g", "M6-6g"),
        ("M6x1-5g6g", "M6-5g6g"),
        ("M6 - 6H", "M6-6H"),
        ("M10x1.25-LH", "M10x1.25-LH"),
        ("M10x1.25 LH", "M10x1.25-LH"),
        ("M16xPh3P1.5", "M16xPh3P1.5"),
        ("m16xph3p1.5", "M16xPh3P1.5"),
        ("1/4-20 UNC", "1/4-20 UNC"),
        ("1/4-20", "1/4-20 UNC"),
        ("1/4-20UNC", "1/4-20 UNC"),
        ("1/4 - 20 unc", "1/4-20 UNC"),
        ("#8-32 UNC", "#8-32 UNC"),
        ("# 8-32", "#8-32 UNC"),
        ("1/4-28 UNF-2A", "1/4-28 UNF-2A"),
        ("1/4-28 unf-2a", "1/4-28 UNF-2A"),
        ("2/8-20 UNC", "1/4-20 UNC"),
        ("1 1/4-7 UNC", "1 1/4-7 UNC"),
        (
            "1/4-0.05P-0.1L (2 STARTS) UNC",
            "1/4-0.0500P-0.1000L (2 STARTS) UNC",
        ),
        ("G1/2", "G1/2"),
        ("G1/2A", "G1/2A"),
        ("g1/2a", "G1/2A"),
        ("G 1/2 A", "G1/2A"),
        ("G1 1/4B-LH", "G1 1/4B-LH"),
        ("R1/2", "R1/2"),
        ("r 1/2", "R1/2"),
        ("Rc1/2", "Rc1/2"),
        ("RC 1/2", "Rc1/2"),
        ("Rp1/2", "Rp1/2"),
        ("rp1/2", "Rp1/2"),
        ("1/2-14 NPT", "1/2-14 NPT"),
        ("1/2 NPT", "1/2-14 NPT"),
        ("1/2-14NPT", "1/2-14 NPT"),
        ("1 1/4-11.5 npt", "1 1/4-11.5 NPT"),
        ("1/2-14 NPT-LH", "1/2-14 NPT-LH"),
        ("Tr20x4", "Tr20x4"),
        ("TR 20 x 4", "Tr20x4"),
        ("Tr20x8P4", "Tr20x8P4"),
        ("Tr20x8(P4)", "Tr20x8P4"),
        ("Tr20x8(P4)LH", "Tr20x8P4-LH"),
        ("Tr20x4-7H", "Tr20x4-7H"),
    ];
    for (spelling, canonical) in spellings {
        let read = Designation::parse(spelling)
            .unwrap_or_else(|error| panic!("`{spelling}` should read: {error}"));
        assert_eq!(read.to_string(), canonical, "`{spelling}`");
        assert_eq!(Ok(read), canonical.parse(), "`{spelling}`");
    }
}

#[test]
fn a_refused_lookup_names_what_is_listed() {
    assert_eq!(
        Spec::named("M6x1.25"),
        Err(ThreadError::NotListed {
            thread: "M6x1.25".to_owned(),
            standard: "ISO 261",
            listed: "M6 is listed with pitch 1 (coarse) and 0.75; `iso_form(6, 1.25)` makes the \
                     unlisted size"
                .to_owned(),
        })
    );
    assert_eq!(
        Spec::named("1/4-20 UNF"),
        Err(ThreadError::NotListed {
            thread: "1/4-20 UNF".to_owned(),
            standard: "ASME B1.1",
            listed: "1/4-20 is UNC; 1/4 UNF is 1/4-28".to_owned(),
        })
    );
    assert!(
        matches!(
            Spec::named("M6x1-2A"),
            Err(ThreadError::Class { ref class, ref reason, .. })
                if class == "2A" && reason.starts_with("it is a unified class")
        ),
        "a unified class on a metric thread"
    );
    assert_eq!(
        named("G1/2").with_starts(2),
        Err(ThreadError::Starts {
            thread: "G1/2".to_owned(),
            reason: "a pipe thread has one start".to_owned(),
        })
    );
    assert!(matches!(
        Spec::named("M6.3"),
        Err(ThreadError::NotListed { .. })
    ));
    assert!(matches!(
        Spec::named("G5/16"),
        Err(ThreadError::NotListed { .. })
    ));
    assert!(matches!(
        Spec::named("M16xPh2.5P1.5"),
        Err(ThreadError::Starts { .. })
    ));
    assert!(matches!(
        Spec::named("thread"),
        Err(ThreadError::Syntax { .. })
    ));
}

/// Half the last digit of a value the proposal and ISO 965-2 print to three decimals.
const THREE_PLACES: f64 = 0.000_5;

#[test]
fn a_class_moves_only_its_side_by_its_allowance() {
    let m6 = named("M6");
    assert_eq!(m6.diameters(Side::External).major, 6.);
    assert_eq!(m6.diameters(Side::External), m6.diameters(Side::Internal));
    for class in ["6h", "4h", "6H", "5H"] {
        let classed = m6.with_class(class).expect("a class of M6");
        assert_eq!(
            classed.diameters(Side::External),
            m6.diameters(Side::External),
            "{class}"
        );
        assert_eq!(
            classed.diameters(Side::Internal),
            m6.diameters(Side::Internal),
            "{class}"
        );
    }

    let g = named("M6x1-6g");
    let external = g.diameters(Side::External);
    assert!(
        (external.major - 5.974).abs() <= THREE_PLACES,
        "{external:?}"
    );
    assert!(
        (external.pitch - 5.324).abs() <= THREE_PLACES,
        "{external:?}"
    );
    assert_eq!(
        g.diameters(Side::Internal),
        m6.diameters(Side::Internal),
        "6g moves only outside"
    );
    assert_eq!(g.side(), Some(Side::External));

    let outside = m6.limits(Side::External).expect("M6 has grade 6 limits");
    assert!((outside.major.min.expect("a minimum") - 5.820).abs() <= THREE_PLACES);
    assert_eq!(outside.major.max, Some(6.));
    let inside = m6.limits(Side::Internal).expect("M6 has grade 6 limits");
    assert!((inside.minor.min.expect("a minimum") - 4.917).abs() <= THREE_PLACES);
    assert!((inside.minor.max.expect("a maximum") - 5.153).abs() <= THREE_PLACES);

    let unified = named("1/4-20 UNC");
    let two_a = unified.with_class("2A").expect("a unified class");
    let allowance = unified.diameters(Side::External).major - two_a.diameters(Side::External).major;
    assert!(
        (allowance / MM_PER_INCH - 0.0011).abs() <= half_digit(4),
        "{allowance}"
    );
    for class in ["3A", "1B", "2B", "3B"] {
        let classed = unified.with_class(class).expect("a unified class");
        assert_eq!(
            classed.diameters(Side::External),
            unified.diameters(Side::External),
            "{class}"
        );
        assert_eq!(
            classed.diameters(Side::Internal),
            unified.diameters(Side::Internal),
            "{class}"
        );
    }

    let printed = m6.with_allowance(0.2).expect("a positive allowance");
    let basic = m6.diameters(Side::External);
    assert_eq!(printed.diameters(Side::External).major, basic.major - 0.2);
    assert_eq!(printed.diameters(Side::Internal).minor, basic.minor + 0.2);
    let moved = printed.limits(Side::External).expect("limits");
    assert_eq!(moved.major.max, Some(basic.major - 0.2));
}

#[test]
fn the_iso_form_takes_any_size() {
    let camera = Spec::iso_form(6.35, 0.7).expect("a positive size");
    assert_eq!(camera.designation(), None);
    assert_eq!(camera.form(), Form::Iso);
    assert_eq!(camera.pitch(), 0.7);
    let listed = named("M6");
    assert_eq!(
        Spec::iso_form(6., 1.)
            .expect("a size")
            .diameters(Side::Internal),
        listed.diameters(Side::Internal)
    );
    assert!(
        Spec::iso_form(6., 1.)
            .expect("a size")
            .with_class("6g")
            .is_ok()
    );
    assert!(matches!(
        Spec::iso_form(-1., 1.),
        Err(ThreadError::Value { .. })
    ));
    assert!(matches!(
        Spec::iso_form(1., 1.),
        Err(ThreadError::Value { .. })
    ));
}

#[test]
fn hand_starts_and_lead() {
    let spec = named("M16xPh3P1.5-LH");
    assert_eq!(spec.hand(), Hand::Left);
    assert_eq!(spec.starts(), 2);
    assert_eq!(spec.pitch(), 1.5);
    assert_eq!(spec.lead(), 3.);
    let trapezoidal = Spec::trapezoidal(20., 4.)
        .expect("Tr20x4")
        .with_starts(2)
        .expect("two starts");
    assert_eq!(designation_text(&trapezoidal), "Tr20x8P4");
    assert_eq!(
        Spec::unified(0.25, 20.).expect("1/4-20"),
        named("1/4-20 UNC")
    );
    assert_eq!(Spec::metric(8., 1.).expect("M8x1"), named("M8x1"));
}

#[test]
fn forms_and_tapers() {
    let cases = [
        ("M6", Form::Iso, 60.),
        ("1/4-20 UNC", Form::Iso, 60.),
        ("G1/2", Form::Whitworth, 55.),
        ("Rc1/2", Form::Whitworth, 55.),
        ("1/2 NPT", Form::Npt, 60.),
        ("Tr20x4", Form::Trapezoidal, 30.),
    ];
    for (designation, form, angle) in cases {
        let spec = named(designation);
        assert_eq!(spec.form(), form, "{designation}");
        assert_eq!(form.flank_angle(), angle, "{designation}");
    }
    assert!(named("Rp1/2").taper().is_none());
    assert!(named("G1/2").taper().is_none());
    assert!(named("R1/2").taper().is_some());
    assert!(named("1/2 NPT").taper().is_some());
    assert_eq!(Taper::RATE, 1. / 16.);
}
