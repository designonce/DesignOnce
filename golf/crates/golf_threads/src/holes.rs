/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The plain holes that go with a thread: the drill before tapping it, and the clearance hole a
//! bolt of its size passes through.
//!
//! - Metric tap drills: ISO 2306, the drills for tapping to class 6H.
//! - Unified tap drills: the common table of drills for about 75 % of the thread's depth, UNC and
//!   UNF from `#0` to 1 inch, as number, letter and fraction drills.
//! - Clearance holes: ISO 273, fine, medium and coarse, M1 to M64; JIS B 1001 class 4, mainly
//!   for cast-in holes, M4 to M39; and for unified bolts ASME B18.2.8, close, normal and loose,
//!   `#0` to 1 1/2 inch.

use crate::inch::InchSize;

/// The drills ISO 2306 gives that are not the major diameter less the pitch: there the standard
/// takes a drill of the series it uses. Diameter, pitch and drill, in millimetres.
const METRIC_ROUNDED_DRILLS: &[(f64, f64, f64)] = &[
    (4.5, 0.75, 3.7),
    (6., 0.75, 5.2),
    (7., 0.75, 6.2),
    (8., 1.25, 6.8),
    (8., 0.75, 7.2),
    (9., 1.25, 7.8),
    (9., 0.75, 8.2),
    (10., 1.25, 8.8),
    (10., 0.75, 9.2),
    (11., 0.75, 10.2),
    (12., 1.75, 10.2),
    (12., 1.25, 10.8),
    (14., 1.25, 12.8),
];

/// The unified tap drills: size, threads per inch and the drill's diameter in inches.
const UNIFIED_DRILLS: &[(InchSize, f64, f64)] = &[
    (InchSize::Number(0), 80., 0.0469),
    (InchSize::Number(1), 64., 0.0595),
    (InchSize::Number(1), 72., 0.0595),
    (InchSize::Number(2), 56., 0.0700),
    (InchSize::Number(2), 64., 0.0700),
    (InchSize::Number(3), 48., 0.0785),
    (InchSize::Number(3), 56., 0.0820),
    (InchSize::Number(4), 40., 0.0890),
    (InchSize::Number(4), 48., 0.0935),
    (InchSize::Number(5), 40., 0.1015),
    (InchSize::Number(5), 44., 0.1040),
    (InchSize::Number(6), 32., 0.1065),
    (InchSize::Number(6), 40., 0.1130),
    (InchSize::Number(8), 32., 0.1360),
    (InchSize::Number(8), 36., 0.1360),
    (InchSize::Number(10), 24., 0.1495),
    (InchSize::Number(10), 32., 0.1590),
    (InchSize::Number(12), 24., 0.1770),
    (InchSize::Number(12), 28., 0.1820),
    (InchSize::inches(0, 1, 4), 20., 0.2010),
    (InchSize::inches(0, 1, 4), 28., 0.2130),
    (InchSize::inches(0, 5, 16), 18., 0.2570),
    (InchSize::inches(0, 5, 16), 24., 0.2720),
    (InchSize::inches(0, 3, 8), 16., 0.3125),
    (InchSize::inches(0, 3, 8), 24., 0.3320),
    (InchSize::inches(0, 7, 16), 14., 0.3680),
    (InchSize::inches(0, 7, 16), 20., 0.390625),
    (InchSize::inches(0, 1, 2), 13., 0.421875),
    (InchSize::inches(0, 1, 2), 20., 0.453125),
    (InchSize::inches(0, 9, 16), 12., 0.484375),
    (InchSize::inches(0, 9, 16), 18., 0.515625),
    (InchSize::inches(0, 5, 8), 11., 0.53125),
    (InchSize::inches(0, 5, 8), 18., 0.578125),
    (InchSize::inches(0, 3, 4), 10., 0.65625),
    (InchSize::inches(0, 3, 4), 16., 0.6875),
    (InchSize::inches(0, 7, 8), 9., 0.765625),
    (InchSize::inches(0, 7, 8), 14., 0.8125),
    (InchSize::inches(1, 0, 1), 8., 0.875),
    (InchSize::inches(1, 0, 1), 12., 0.921875),
];

/// ISO 273's clearance holes: the bolt's diameter, then the fine, medium and coarse holes, in
/// millimetres.
const CLEARANCE_HOLES: &[(f64, [f64; 3])] = &[
    (1., [1.1, 1.2, 1.3]),
    (1.2, [1.3, 1.4, 1.5]),
    (1.4, [1.5, 1.6, 1.8]),
    (1.6, [1.7, 1.8, 2.]),
    (1.8, [2., 2.1, 2.2]),
    (2., [2.2, 2.4, 2.6]),
    (2.5, [2.7, 2.9, 3.1]),
    (3., [3.2, 3.4, 3.6]),
    (3.5, [3.7, 3.9, 4.2]),
    (4., [4.3, 4.5, 4.8]),
    (4.5, [4.8, 5., 5.3]),
    (5., [5.3, 5.5, 5.8]),
    (6., [6.4, 6.6, 7.]),
    (7., [7.4, 7.6, 8.]),
    (8., [8.4, 9., 10.]),
    (10., [10.5, 11., 12.]),
    (12., [13., 13.5, 14.5]),
    (14., [15., 15.5, 16.5]),
    (16., [17., 17.5, 18.5]),
    (18., [19., 20., 21.]),
    (20., [21., 22., 24.]),
    (22., [23., 24., 26.]),
    (24., [25., 26., 28.]),
    (27., [28., 30., 32.]),
    (30., [31., 33., 35.]),
    (33., [34., 36., 38.]),
    (36., [37., 39., 42.]),
    (39., [40., 42., 45.]),
    (42., [43., 45., 48.]),
    (45., [46., 48., 52.]),
    (48., [50., 52., 56.]),
    (52., [54., 56., 62.]),
    (56., [58., 62., 66.]),
    (60., [62., 66., 70.]),
    (64., [66., 70., 74.]),
];

/// JIS B 1001:1985's class 4 clearance holes, which it applies mainly to cast-in holes: the bolt's
/// diameter, then the hole, in millimetres. Its classes 1, 2 and 3 are ISO 273's fine, medium and
/// coarse; it gives no class 4 hole for M7 or for bolts smaller than M4 or larger than M39.
const JIS_CLASS_4_HOLES: &[(f64, f64)] = &[
    (4., 5.5),
    (4.5, 6.),
    (5., 6.5),
    (6., 7.8),
    (8., 10.),
    (10., 13.),
    (12., 15.),
    (14., 17.),
    (16., 20.),
    (18., 22.),
    (20., 25.),
    (22., 27.),
    (24., 29.),
    (27., 33.),
    (30., 36.),
    (33., 40.),
    (36., 43.),
    (39., 46.),
];

/// ASME B18.2.8-1999 table 2: the bolt's size, then the close, normal and loose holes' minimum
/// diameters, in inches as printed. A size holds for every pitch.
const UNIFIED_CLEARANCE_HOLES: &[(InchSize, [f64; 3])] = &[
    (InchSize::Number(0), [0.067, 0.076, 0.094]),
    (InchSize::Number(1), [0.081, 0.089, 0.104]),
    (InchSize::Number(2), [0.094, 0.102, 0.116]),
    (InchSize::Number(3), [0.106, 0.116, 0.128]),
    (InchSize::Number(4), [0.120, 0.128, 0.144]),
    (InchSize::Number(5), [0.141, 0.156, 0.172]),
    (InchSize::Number(6), [0.154, 0.170, 0.185]),
    (InchSize::Number(8), [0.180, 0.196, 0.213]),
    (InchSize::Number(10), [0.206, 0.221, 0.238]),
    (InchSize::inches(0, 1, 4), [0.266, 0.281, 0.297]),
    (InchSize::inches(0, 5, 16), [0.328, 0.344, 0.359]),
    (InchSize::inches(0, 3, 8), [0.391, 0.406, 0.422]),
    (InchSize::inches(0, 7, 16), [0.453, 0.469, 0.484]),
    (InchSize::inches(0, 1, 2), [0.531, 0.562, 0.609]),
    (InchSize::inches(0, 5, 8), [0.656, 0.688, 0.734]),
    (InchSize::inches(0, 3, 4), [0.781, 0.812, 0.906]),
    (InchSize::inches(0, 7, 8), [0.906, 0.938, 1.031]),
    (InchSize::inches(1, 0, 1), [1.031, 1.094, 1.156]),
    (InchSize::inches(1, 1, 8), [1.156, 1.219, 1.312]),
    (InchSize::inches(1, 1, 4), [1.281, 1.344, 1.438]),
    (InchSize::inches(1, 3, 8), [1.438, 1.500, 1.609]),
    (InchSize::inches(1, 1, 2), [1.562, 1.625, 1.734]),
];

/// The ISO 2306 tap drill of a metric size, in millimetres.
pub(crate) fn metric_tap_drill(diameter: f64, pitch: f64) -> f64 {
    METRIC_ROUNDED_DRILLS
        .iter()
        .find(|&&(d, p, _)| d == diameter && p == pitch)
        .map_or(diameter - pitch, |&(_, _, drill)| drill)
}

/// The tap drill of a unified size, in inches; `None` for a size the table leaves out.
pub(crate) fn unified_tap_drill(size: InchSize, tpi: f64) -> Option<f64> {
    UNIFIED_DRILLS
        .iter()
        .find(|&&(s, t, _)| s == size && t == tpi)
        .map(|&(_, _, drill)| drill)
}

/// The ISO 273 clearance holes for a bolt of `diameter`, fine, medium and coarse, in
/// millimetres; `None` for a diameter ISO 273 does not list.
pub(crate) fn clearance_holes(diameter: f64) -> Option<[f64; 3]> {
    CLEARANCE_HOLES
        .iter()
        .find(|&&(d, _)| d == diameter)
        .map(|&(_, holes)| holes)
}

/// The bolt diameters ISO 273 lists nearest `diameter`, below and above it, as text such as
/// "it lists M2 and M2.5".
pub(crate) fn nearest_clearance_bolts(diameter: f64) -> String {
    nearest_metric(CLEARANCE_HOLES.iter().map(|&(d, _)| d), diameter)
}

/// The JIS B 1001 class 4 clearance hole for a bolt of `diameter`, in millimetres; `None` for a
/// diameter it gives no class 4 hole for.
pub(crate) fn jis_class_4_hole(diameter: f64) -> Option<f64> {
    JIS_CLASS_4_HOLES
        .iter()
        .find(|&&(d, _)| d == diameter)
        .map(|&(_, hole)| hole)
}

/// The bolt diameters JIS B 1001 gives class 4 holes for nearest `diameter`, as
/// [`nearest_clearance_bolts`].
pub(crate) fn nearest_jis_class_4_bolts(diameter: f64) -> String {
    nearest_metric(JIS_CLASS_4_HOLES.iter().map(|&(d, _)| d), diameter)
}

/// The text naming the metric bolts of `listed`, in increasing order, either side of `diameter`.
fn nearest_metric(listed: impl DoubleEndedIterator<Item = f64> + Clone, diameter: f64) -> String {
    let below = listed.clone().rev().find(|&d| d < diameter);
    let above = listed.clone().find(|&d| d > diameter);
    nearest(
        below.map(|d| format!("M{d}")),
        above.map(|d| format!("M{d}")),
    )
}

/// The ASME B18.2.8 clearance holes for a unified bolt of `size`, close, normal and loose, in
/// inches; `None` for a size the standard does not list.
pub(crate) fn unified_clearance_holes(size: InchSize) -> Option<[f64; 3]> {
    UNIFIED_CLEARANCE_HOLES
        .iter()
        .find(|&&(s, _)| s == size)
        .map(|&(_, holes)| holes)
}

/// The unified sizes ASME B18.2.8 lists nearest a bolt of `diameter` inches, below and above it,
/// as text such as "it lists #10 and 1/4".
pub(crate) fn nearest_unified_clearance_bolts(diameter: f64) -> String {
    let sizes = UNIFIED_CLEARANCE_HOLES.iter().map(|&(size, _)| size);
    let below = sizes
        .clone()
        .rev()
        .find(|&s| unified_diameter(s) < diameter);
    let above = sizes.clone().find(|&s| unified_diameter(s) > diameter);
    nearest(below.map(|s| s.to_string()), above.map(|s| s.to_string()))
}

/// A listed size's basic major diameter, in inches.
fn unified_diameter(size: InchSize) -> f64 {
    crate::unified::SIZES
        .iter()
        .find(|s| s.size == size)
        .map_or(f64::NAN, |s| s.diameter)
}

/// The text naming the listed sizes either side of one that is not listed.
fn nearest(below: Option<String>, above: Option<String>) -> String {
    match (below, above) {
        (Some(b), Some(a)) => format!("it lists {b} and {a}"),
        (Some(only), None) | (None, Some(only)) => format!("the nearest it lists is {only}"),
        (None, None) => "it lists none".to_owned(),
    }
}
