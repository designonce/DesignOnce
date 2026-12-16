/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Standard screw threads: the sizes, pitches and classes the standards list, read from their
//! designations, and the dimensions the standards' formulas give. The crate holds numbers only, no
//! geometry.
//!
//! [`Designation::parse`] reads a designation such as `"M6"`, `"1/4-20 UNC-2A"`, `"G1/2"`,
//! `"Rc1/2"`, `"1/2-14 NPT"` or `"Tr20x8P4-LH"`, and refuses a size its standard does not list.
//! A [`Spec`] is a listed thread, or the ISO metric form at any size ([`Spec::iso_form`]). It gives
//! the thread's [`Form`], pitch, lead and hand, the [`Diameters`] of each [`Side`], the
//! [`Limits`] its class allows, and the [`Taper`] of a taper pipe thread. It also gives the plain
//! holes that go with a thread: its [tap drill](Spec::tap_drill) and the
//! [clearance hole](Spec::clearance_hole) of a metric or unified bolt of its size.
//!
//! The series, each by its own spelling:
//!
//! | [`Series`]      | Standards                                          | Examples                          |
//! | --------------- | -------------------------------------------------- | --------------------------------- |
//! | `Metric`        | ISO 68-1 form, ISO 261 sizes, ISO 965-1 classes    | `M6`, `M8x1-6g`, `M16xPh3P1.5`    |
//! | `Unified`       | ASME B1.1: UNC, UNF, UNEF and the constant-pitch UN | `1/4-20 UNC`, `#10-32 UNF-2B`     |
//! | `ParallelPipe`  | ISO 228-1                                          | `G1/2`, `G1/2A`                   |
//! | `TaperPipe`     | ISO 7-1                                            | `R1/2`, `Rc1/2`, `Rp1/2`          |
//! | `Npt`           | ASME B1.20.1                                       | `1/2-14 NPT`                      |
//! | `Trapezoidal`   | ISO 2902 to ISO 2904                               | `Tr20x4`, `Tr20x8P4-LH`           |
//!
//! Lengths are in millimetres, inch threads included: their inch values are converted at 25.4 mm
//! to the inch. Angles are in degrees.
//!
//! # Examples
//!
//! ```
//! use golf_threads::{Side, Spec};
//!
//! let m6 = Spec::named("M6")?;
//! assert_eq!(m6.pitch(), 1.);
//! assert_eq!(m6.diameters(Side::External).major, 6.);
//! assert_eq!(m6.designation().map(|name| name.to_string()), Some("M6".to_owned()));
//!
//! // The class moves the external thread in by its fundamental deviation, 26 micrometres for g.
//! let m6g = Spec::named("M6-6g")?;
//! assert_eq!(m6g.diameters(Side::External).major, 6. - 0.026);
//! # Ok::<(), golf_threads::ThreadError>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod designation;
mod error;
mod holes;
mod inch;
mod metric;
mod number;
mod pipe;
mod spec;
mod trapezoidal;
mod unified;

pub use designation::Designation;
pub use error::ThreadError;
pub use spec::Spec;
pub use spec::SpecRecord;
pub use spec::ThreadRecord;

/// The family of standard threads a designation belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Series {
    /// ISO general purpose metric threads: the ISO 68-1 form at the ISO 261 sizes, coarse and fine.
    Metric,
    /// Unified inch threads of ASME B1.1: the UNC, UNF and UNEF series and the constant-pitch UN
    /// series.
    Unified,
    /// Parallel pipe threads of ISO 228-1, `G`, which do not seal on the thread.
    ParallelPipe,
    /// Pipe threads of ISO 7-1 that seal on the thread: `R` outside and `Rc` inside, both taper,
    /// and `Rp` inside, parallel.
    TaperPipe,
    /// American taper pipe threads of ASME B1.20.1, `NPT`.
    Npt,
    /// ISO metric trapezoidal threads of ISO 2902 to ISO 2904, `Tr`.
    Trapezoidal,
}

impl Series {
    /// Every series, in the order of [`Series`]' variants.
    pub const ALL: [Series; 6] = [
        Series::Metric,
        Series::Unified,
        Series::ParallelPipe,
        Series::TaperPipe,
        Series::Npt,
        Series::Trapezoidal,
    ];
}

/// Which of the two mating threads: the one on a shaft or the one in a hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Side {
    /// The thread on the outside of a shaft or pipe: a bolt's or a screw's.
    External,
    /// The thread inside a hole: a nut's or a tapped hole's.
    Internal,
}

impl Side {
    /// The side a thread that mates with one on this side is on.
    pub fn other(self) -> Self {
        match self {
            Side::External => Side::Internal,
            Side::Internal => Side::External,
        }
    }
}

/// How closely a clearance hole fits its bolt. The thread gives the standard: ISO 273's fine,
/// medium and coarse holes for a metric bolt, ASME B18.2.8's close, normal and loose holes for a
/// unified bolt. JIS B 1001's classes 1, 2 and 3 are ISO 273's fine, medium and coarse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum ClearanceFit {
    Fine,
    #[default]
    Medium,
    Coarse,
    /// JIS B 1001's class 4, which it applies mainly to cast-in holes, for metric bolts from M4
    /// to M39. ISO 273 and ASME B18.2.8 have no such hole.
    ExtraCoarse,
}

/// Which way a thread turns as it advances.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Hand {
    /// Advances when turned clockwise, seen from the end it advances away from.
    #[default]
    Right,
    /// Advances when turned anticlockwise, seen from the end it advances away from.
    Left,
}

/// The shape of a thread's profile in a plane through its axis.
///
/// Every form is symmetric: both flanks make half the [`flank_angle`](Self::flank_angle) with a
/// line square to the axis. Where the profile is flat, the [`Diameters`] give the crests and
/// roots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
    /// The ISO 68-1 and ASME B1.1 basic profile: 60°, a flat P/8 wide at the major diameter and a
    /// flat P/4 wide at the minor diameter, where P is the pitch.
    Iso,
    /// The Whitworth form of ISO 228-1 and ISO 7-1: 55°, with crests and roots rounded to a radius
    /// of [`WHITWORTH_RADIUS`] times the pitch, tangent to the flanks.
    Whitworth,
    /// The ASME B1.20.1 form: 60°, with flat crests and roots 0.4 P from the pitch line, where P
    /// is the pitch.
    Npt,
    /// The ISO 2901 form: 30°, flat crests and roots. The external and internal threads each clear
    /// the other's crest, so their [`Diameters`] differ at the roots.
    Trapezoidal,
}

/// The radius of the Whitworth form's rounded crests and roots, as a multiple of the pitch
/// (ISO 228-1).
pub const WHITWORTH_RADIUS: f64 = 0.137329;

impl Form {
    /// The angle between the two flanks of one ridge, in degrees.
    pub fn flank_angle(self) -> f64 {
        match self {
            Form::Iso | Form::Npt => 60.,
            Form::Whitworth => 55.,
            Form::Trapezoidal => 30.,
        }
    }
}

/// The three diameters of one side's thread, in millimetres.
///
/// They are the diameters of the side's maximum-material profile: the largest an external thread
/// may be and the smallest an internal one may be. A thread with no class has the basic profile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Diameters {
    /// The diameter of the external thread's crests or the internal thread's roots, in
    /// millimetres.
    pub major: f64,
    /// The diameter at which the ridge and the groove are equally wide, in millimetres.
    pub pitch: f64,
    /// The diameter of the external thread's roots or the internal thread's crests, in
    /// millimetres.
    pub minor: f64,
}

/// The smallest and largest a diameter may be, in millimetres. `None` where the standard sets no
/// limit on that end.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    /// The smallest the diameter may be, in millimetres.
    pub min: Option<f64>,
    /// The largest the diameter may be, in millimetres.
    pub max: Option<f64>,
}

impl Bounds {
    /// Whether `diameter`, in millimetres, is within both limits; a missing limit passes.
    pub fn contains(&self, diameter: f64) -> bool {
        self.min.is_none_or(|min| diameter >= min) && self.max.is_none_or(|max| diameter <= max)
    }
}

/// The fewest decimals of a millimetre CAD programs print a diameter to: a hundredth.
const PRINTED_DECIMALS: usize = 2;

/// How far a cylinder's diameter, in millimetres, may be outside a thread's limits and still take
/// it: `tolerance`, the largest tolerance of its faces or the precision its file states, and half
/// the last digit of the diameter as a file printed it. The printed text is the shortest that reads
/// back as the diameter, with at least two decimals: a hole of 4.917 for M6, whose basic minor
/// diameter is 4.917468, is within 0.0005; one of 4.92 would have 0.005.
pub fn diameter_allowance(diameter: f64, tolerance: f64) -> f64 {
    let text = diameter.abs().to_string();
    let decimals = text
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len())
        .max(PRINTED_DECIMALS);
    let printed = 0.5 * 10_f64.powi(-i32::try_from(decimals).unwrap_or(i32::MAX));
    tolerance + printed.max(golf_spaces::rounding::of(diameter.abs()))
}

/// The limits of size a thread's class allows on one side, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The limits of the major diameter.
    pub major: Bounds,
    /// The limits of the pitch diameter.
    pub pitch: Bounds,
    /// The limits of the minor diameter.
    pub minor: Bounds,
}

/// How a taper thread lies on its cone.
///
/// The diameter changes by [`Taper::RATE`] of the length along the axis, growing away from the
/// small end of the external thread. The [`Diameters`] of a taper thread are those at the gauge
/// plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taper {
    /// The distance along the axis from the small end of the external thread to the gauge plane,
    /// in millimetres. An internal thread's gauge plane is at its open end.
    pub gauge_length: f64,
}

impl Taper {
    /// The change of diameter per unit of length along the axis: 1 in 16 for every taper pipe
    /// thread.
    pub const RATE: f64 = 1. / 16.;

    /// The angle between the cone and the axis, in degrees.
    pub fn half_angle() -> f64 {
        golf_spaces::real::atan(Self::RATE / 2.).to_degrees()
    }
}
