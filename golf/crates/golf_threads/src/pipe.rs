/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Pipe threads.
//!
//! - Parallel pipe threads, `G`: ISO 228-1:2000, table 1. The Whitworth form, with the major
//!   diameter and the tolerances the table gives for each size.
//! - Pipe threads that seal on the thread, `R`, `Rc` and `Rp`: ISO 7-1:1994, table 1. The same
//!   form and diameters at the gauge plane, on a 1 in 16 taper, with the table's gauge lengths.
//! - American taper pipe threads, `NPT`: ASME B1.20.1-2013, table 2. The outside diameter of the
//!   pipe and the hand-tight engagement come from the table, the rest from its formulas.

use std::fmt;

use crate::Bounds;
use crate::Diameters;
use crate::Limits;
use crate::Side;
use crate::Taper;
use crate::inch::InchSize;
use crate::number::MM_PER_INCH;
use crate::number::round_to;

/// The Whitworth form's thread height, as a multiple of the pitch (ISO 228-1).
const WHITWORTH_DEPTH: f64 = 0.640327;

/// The NPT form's thread height, as a multiple of the pitch (ASME B1.20.1).
const NPT_DEPTH: f64 = 0.8;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ParallelPipe {
    pub(crate) size: InchSize,
    pub(crate) tpi: f64,
    /// The major diameter, in millimetres.
    major: f64,
    /// The tolerance on the external major diameter, in millimetres.
    major_tolerance: f64,
    /// The tolerance on the pitch diameter of external class A and of internal threads, in
    /// millimetres; external class B has twice it.
    pitch_tolerance: f64,
    /// The tolerance on the internal minor diameter, in millimetres.
    minor_tolerance: f64,
}

/// ISO 228-1's sizes, smallest first.
pub(crate) const PARALLEL: &[ParallelPipe] = &[
    ParallelPipe {
        size: InchSize::inches(0, 1, 16),
        tpi: 28.,
        major: 7.723,
        major_tolerance: 0.214,
        pitch_tolerance: 0.107,
        minor_tolerance: 0.282,
    },
    ParallelPipe {
        size: InchSize::inches(0, 1, 8),
        tpi: 28.,
        major: 9.728,
        major_tolerance: 0.214,
        pitch_tolerance: 0.107,
        minor_tolerance: 0.282,
    },
    ParallelPipe {
        size: InchSize::inches(0, 1, 4),
        tpi: 19.,
        major: 13.157,
        major_tolerance: 0.25,
        pitch_tolerance: 0.125,
        minor_tolerance: 0.445,
    },
    ParallelPipe {
        size: InchSize::inches(0, 3, 8),
        tpi: 19.,
        major: 16.662,
        major_tolerance: 0.25,
        pitch_tolerance: 0.125,
        minor_tolerance: 0.445,
    },
    ParallelPipe {
        size: InchSize::inches(0, 1, 2),
        tpi: 14.,
        major: 20.955,
        major_tolerance: 0.284,
        pitch_tolerance: 0.142,
        minor_tolerance: 0.541,
    },
    ParallelPipe {
        size: InchSize::inches(0, 5, 8),
        tpi: 14.,
        major: 22.911,
        major_tolerance: 0.284,
        pitch_tolerance: 0.142,
        minor_tolerance: 0.541,
    },
    ParallelPipe {
        size: InchSize::inches(0, 3, 4),
        tpi: 14.,
        major: 26.441,
        major_tolerance: 0.284,
        pitch_tolerance: 0.142,
        minor_tolerance: 0.541,
    },
    ParallelPipe {
        size: InchSize::inches(0, 7, 8),
        tpi: 14.,
        major: 30.201,
        major_tolerance: 0.284,
        pitch_tolerance: 0.142,
        minor_tolerance: 0.541,
    },
    ParallelPipe {
        size: InchSize::inches(1, 0, 1),
        tpi: 11.,
        major: 33.249,
        major_tolerance: 0.36,
        pitch_tolerance: 0.18,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(1, 1, 8),
        tpi: 11.,
        major: 37.897,
        major_tolerance: 0.36,
        pitch_tolerance: 0.18,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(1, 1, 4),
        tpi: 11.,
        major: 41.910,
        major_tolerance: 0.36,
        pitch_tolerance: 0.18,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(1, 1, 2),
        tpi: 11.,
        major: 47.803,
        major_tolerance: 0.36,
        pitch_tolerance: 0.18,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(1, 3, 4),
        tpi: 11.,
        major: 53.746,
        major_tolerance: 0.36,
        pitch_tolerance: 0.18,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(2, 0, 1),
        tpi: 11.,
        major: 59.614,
        major_tolerance: 0.36,
        pitch_tolerance: 0.18,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(2, 1, 4),
        tpi: 11.,
        major: 65.710,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(2, 1, 2),
        tpi: 11.,
        major: 75.184,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(2, 3, 4),
        tpi: 11.,
        major: 81.534,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(3, 0, 1),
        tpi: 11.,
        major: 87.884,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(3, 1, 2),
        tpi: 11.,
        major: 100.330,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(4, 0, 1),
        tpi: 11.,
        major: 113.030,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(4, 1, 2),
        tpi: 11.,
        major: 125.730,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(5, 0, 1),
        tpi: 11.,
        major: 138.430,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(5, 1, 2),
        tpi: 11.,
        major: 151.130,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
    ParallelPipe {
        size: InchSize::inches(6, 0, 1),
        tpi: 11.,
        major: 163.830,
        major_tolerance: 0.434,
        pitch_tolerance: 0.217,
        minor_tolerance: 0.64,
    },
];

/// An ISO 228-1 external class: A has half the pitch diameter tolerance of B. Neither moves the
/// profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PipeClass {
    A,
    B,
}

impl fmt::Display for PipeClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PipeClass::A => "A",
            PipeClass::B => "B",
        })
    }
}

impl ParallelPipe {
    pub(crate) fn pitch(&self) -> f64 {
        MM_PER_INCH / self.tpi
    }

    /// The basic profile, which both sides share, in millimetres. The thread height is taken to
    /// three decimals, as ISO 228-1 tabulates it and computes the pitch and minor diameters from.
    pub(crate) fn basic(&self) -> Diameters {
        let depth = round_to(WHITWORTH_DEPTH * self.pitch(), 3);
        Diameters {
            major: self.major,
            pitch: self.major - depth,
            minor: self.major - 2. * depth,
        }
    }

    /// The limits of size, in millimetres. An external thread with no class is checked against
    /// class B.
    pub(crate) fn limits(&self, side: Side, class: Option<PipeClass>) -> Limits {
        let basic = self.basic();
        match side {
            Side::External => {
                let pitch_tolerance = match class {
                    Some(PipeClass::A) => self.pitch_tolerance,
                    Some(PipeClass::B) | None => 2. * self.pitch_tolerance,
                };
                Limits {
                    major: Bounds {
                        min: Some(basic.major - self.major_tolerance),
                        max: Some(basic.major),
                    },
                    pitch: Bounds {
                        min: Some(basic.pitch - pitch_tolerance),
                        max: Some(basic.pitch),
                    },
                    minor: Bounds {
                        min: None,
                        max: Some(basic.minor),
                    },
                }
            }
            Side::Internal => Limits {
                major: Bounds {
                    min: Some(basic.major),
                    max: None,
                },
                pitch: Bounds {
                    min: Some(basic.pitch),
                    max: Some(basic.pitch + self.pitch_tolerance),
                },
                minor: Bounds {
                    min: Some(basic.minor),
                    max: Some(basic.minor + self.minor_tolerance),
                },
            },
        }
    }
}

/// Which of ISO 7-1's three threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TaperKind {
    /// `R`: external, taper.
    External,
    /// `Rc`: internal, taper.
    Internal,
    /// `Rp`: internal, parallel, made to the diameters at the gauge plane.
    Parallel,
}

impl TaperKind {
    pub(crate) const ALL: [TaperKind; 3] = [
        TaperKind::External,
        TaperKind::Internal,
        TaperKind::Parallel,
    ];

    pub(crate) fn side(self) -> Side {
        match self {
            TaperKind::External => Side::External,
            TaperKind::Internal | TaperKind::Parallel => Side::Internal,
        }
    }

    pub(crate) fn prefix(self) -> &'static str {
        match self {
            TaperKind::External => "R",
            TaperKind::Internal => "Rc",
            TaperKind::Parallel => "Rp",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TaperPipe {
    /// The ISO 228-1 size with the same name, whose pitch, and whose diameters at the gauge
    /// plane, this size has.
    pub(crate) parallel: &'static ParallelPipe,
    /// The gauge length, in millimetres.
    gauge_length: f64,
}

/// ISO 7-1's sizes, smallest first.
pub(crate) const TAPER: &[TaperPipe] = &[
    TaperPipe {
        parallel: &PARALLEL[0],
        gauge_length: 4.0,
    },
    TaperPipe {
        parallel: &PARALLEL[1],
        gauge_length: 4.0,
    },
    TaperPipe {
        parallel: &PARALLEL[2],
        gauge_length: 6.0,
    },
    TaperPipe {
        parallel: &PARALLEL[3],
        gauge_length: 6.4,
    },
    TaperPipe {
        parallel: &PARALLEL[4],
        gauge_length: 8.2,
    },
    TaperPipe {
        parallel: &PARALLEL[6],
        gauge_length: 9.5,
    },
    TaperPipe {
        parallel: &PARALLEL[8],
        gauge_length: 10.4,
    },
    TaperPipe {
        parallel: &PARALLEL[10],
        gauge_length: 12.7,
    },
    TaperPipe {
        parallel: &PARALLEL[11],
        gauge_length: 12.7,
    },
    TaperPipe {
        parallel: &PARALLEL[13],
        gauge_length: 15.9,
    },
    TaperPipe {
        parallel: &PARALLEL[15],
        gauge_length: 17.5,
    },
    TaperPipe {
        parallel: &PARALLEL[17],
        gauge_length: 20.6,
    },
    TaperPipe {
        parallel: &PARALLEL[19],
        gauge_length: 25.4,
    },
    TaperPipe {
        parallel: &PARALLEL[21],
        gauge_length: 28.6,
    },
    TaperPipe {
        parallel: &PARALLEL[23],
        gauge_length: 28.6,
    },
];

impl TaperPipe {
    pub(crate) fn taper(&self, kind: TaperKind) -> Option<Taper> {
        (kind != TaperKind::Parallel).then_some(Taper {
            gauge_length: self.gauge_length,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Npt {
    pub(crate) size: InchSize,
    /// The outside diameter of the pipe, in inches.
    outside: f64,
    pub(crate) tpi: f64,
    /// The length of hand-tight engagement L1, in inches.
    hand_tight: f64,
}

/// ASME B1.20.1's sizes, smallest first.
pub(crate) const NPT: &[Npt] = &[
    Npt {
        size: InchSize::inches(0, 1, 16),
        outside: 0.3125,
        tpi: 27.,
        hand_tight: 0.16000,
    },
    Npt {
        size: InchSize::inches(0, 1, 8),
        outside: 0.4050,
        tpi: 27.,
        hand_tight: 0.16150,
    },
    Npt {
        size: InchSize::inches(0, 1, 4),
        outside: 0.5400,
        tpi: 18.,
        hand_tight: 0.22780,
    },
    Npt {
        size: InchSize::inches(0, 3, 8),
        outside: 0.6750,
        tpi: 18.,
        hand_tight: 0.24000,
    },
    Npt {
        size: InchSize::inches(0, 1, 2),
        outside: 0.8400,
        tpi: 14.,
        hand_tight: 0.32000,
    },
    Npt {
        size: InchSize::inches(0, 3, 4),
        outside: 1.0500,
        tpi: 14.,
        hand_tight: 0.33900,
    },
    Npt {
        size: InchSize::inches(1, 0, 1),
        outside: 1.3150,
        tpi: 11.5,
        hand_tight: 0.40000,
    },
    Npt {
        size: InchSize::inches(1, 1, 4),
        outside: 1.6600,
        tpi: 11.5,
        hand_tight: 0.42000,
    },
    Npt {
        size: InchSize::inches(1, 1, 2),
        outside: 1.9000,
        tpi: 11.5,
        hand_tight: 0.42000,
    },
    Npt {
        size: InchSize::inches(2, 0, 1),
        outside: 2.3750,
        tpi: 11.5,
        hand_tight: 0.43600,
    },
    Npt {
        size: InchSize::inches(2, 1, 2),
        outside: 2.8750,
        tpi: 8.,
        hand_tight: 0.68200,
    },
    Npt {
        size: InchSize::inches(3, 0, 1),
        outside: 3.5000,
        tpi: 8.,
        hand_tight: 0.76600,
    },
    Npt {
        size: InchSize::inches(3, 1, 2),
        outside: 4.0000,
        tpi: 8.,
        hand_tight: 0.82100,
    },
    Npt {
        size: InchSize::inches(4, 0, 1),
        outside: 4.5000,
        tpi: 8.,
        hand_tight: 0.84400,
    },
    Npt {
        size: InchSize::inches(5, 0, 1),
        outside: 5.5630,
        tpi: 8.,
        hand_tight: 0.93700,
    },
    Npt {
        size: InchSize::inches(6, 0, 1),
        outside: 6.6250,
        tpi: 8.,
        hand_tight: 0.95800,
    },
    Npt {
        size: InchSize::inches(8, 0, 1),
        outside: 8.6250,
        tpi: 8.,
        hand_tight: 1.06300,
    },
    Npt {
        size: InchSize::inches(10, 0, 1),
        outside: 10.7500,
        tpi: 8.,
        hand_tight: 1.21000,
    },
    Npt {
        size: InchSize::inches(12, 0, 1),
        outside: 12.7500,
        tpi: 8.,
        hand_tight: 1.36000,
    },
    Npt {
        size: InchSize::inches(14, 0, 1),
        outside: 14.0000,
        tpi: 8.,
        hand_tight: 1.56200,
    },
    Npt {
        size: InchSize::inches(16, 0, 1),
        outside: 16.0000,
        tpi: 8.,
        hand_tight: 1.81200,
    },
    Npt {
        size: InchSize::inches(18, 0, 1),
        outside: 18.0000,
        tpi: 8.,
        hand_tight: 2.00000,
    },
    Npt {
        size: InchSize::inches(20, 0, 1),
        outside: 20.0000,
        tpi: 8.,
        hand_tight: 2.12500,
    },
    Npt {
        size: InchSize::inches(24, 0, 1),
        outside: 24.0000,
        tpi: 8.,
        hand_tight: 2.37500,
    },
];

impl Npt {
    pub(crate) fn pitch(&self) -> f64 {
        MM_PER_INCH / self.tpi
    }

    /// The pitch diameter at the small end of the external thread, E0, in inches.
    fn small_end_pitch_diameter(&self) -> f64 {
        self.outside - (0.050 * self.outside + 1.1) / self.tpi
    }

    /// The diameters at the plane of hand-tight engagement, the gauge plane, in millimetres.
    pub(crate) fn gauge_diameters(&self) -> Diameters {
        let pitch = self.small_end_pitch_diameter() + Taper::RATE * self.hand_tight;
        let depth = NPT_DEPTH / self.tpi;
        Diameters {
            major: (pitch + depth) * MM_PER_INCH,
            pitch: pitch * MM_PER_INCH,
            minor: (pitch - depth) * MM_PER_INCH,
        }
    }

    pub(crate) fn taper(&self) -> Taper {
        Taper {
            gauge_length: self.hand_tight * MM_PER_INCH,
        }
    }

    /// The effective thread length of the external thread, L2, in millimetres.
    pub(crate) fn effective_length(&self) -> f64 {
        (0.80 * self.outside + 6.8) / self.tpi * MM_PER_INCH
    }
}
