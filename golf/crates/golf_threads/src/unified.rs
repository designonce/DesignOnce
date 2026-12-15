/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Unified inch threads, ASME B1.1-2003: the sizes of the UNC, UNF, UNEF and constant-pitch UN
//! series, the basic profile, and the allowances and tolerances of classes 1A to 3B.
//!
//! The standard works in inches and rounds each allowance, tolerance and basic diameter to six
//! decimals and then to four before it adds them; the limits here do the same.

use std::fmt;

use golf_spaces::real;

use crate::Bounds;
use crate::Diameters;
use crate::Limits;
use crate::Side;
use crate::inch::InchSize;
use crate::number::MM_PER_INCH;

/// The pitch diameter's depth below the major diameter, on the diameter, per unit of pitch.
const PITCH_DEPTH: f64 = 0.649_519_052_838_329;

/// The basic minor diameter's depth below the major diameter, on the diameter, per unit of pitch.
const MINOR_DEPTH: f64 = 1.082_531_754_730_548;

/// The length of engagement the standard's tolerances are computed for, in pitches.
const ENGAGEMENT_PITCHES: f64 = 5.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum UnifiedSeries {
    Coarse,
    Fine,
    ExtraFine,
    ConstantPitch,
}

impl UnifiedSeries {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "UNC" => Some(UnifiedSeries::Coarse),
            "UNF" => Some(UnifiedSeries::Fine),
            "UNEF" => Some(UnifiedSeries::ExtraFine),
            "UN" => Some(UnifiedSeries::ConstantPitch),
            _ => None,
        }
    }
}

impl fmt::Display for UnifiedSeries {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UnifiedSeries::Coarse => "UNC",
            UnifiedSeries::Fine => "UNF",
            UnifiedSeries::ExtraFine => "UNEF",
            UnifiedSeries::ConstantPitch => "UN",
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct UnifiedSize {
    pub(crate) size: InchSize,
    /// The basic major diameter, in inches.
    pub(crate) diameter: f64,
    pub(crate) tpi: f64,
    pub(crate) series: UnifiedSeries,
}

/// ASME B1.1's sizes, by diameter and then from the coarsest pitch. A size and pitch that a
/// named series (UNC, UNF or UNEF) holds is listed once, in that series.
pub(crate) const SIZES: &[UnifiedSize] = &[
    UnifiedSize {
        size: InchSize::Number(0),
        diameter: 0.06,
        tpi: 80.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(1),
        diameter: 0.073,
        tpi: 64.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::Number(1),
        diameter: 0.073,
        tpi: 72.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(2),
        diameter: 0.086,
        tpi: 56.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::Number(2),
        diameter: 0.086,
        tpi: 64.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(3),
        diameter: 0.099,
        tpi: 48.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::Number(3),
        diameter: 0.099,
        tpi: 56.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(4),
        diameter: 0.112,
        tpi: 40.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::Number(4),
        diameter: 0.112,
        tpi: 48.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(5),
        diameter: 0.125,
        tpi: 40.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::Number(5),
        diameter: 0.125,
        tpi: 44.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(6),
        diameter: 0.138,
        tpi: 32.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::Number(6),
        diameter: 0.138,
        tpi: 40.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(8),
        diameter: 0.164,
        tpi: 32.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::Number(8),
        diameter: 0.164,
        tpi: 36.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(10),
        diameter: 0.19,
        tpi: 24.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::Number(10),
        diameter: 0.19,
        tpi: 32.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(12),
        diameter: 0.216,
        tpi: 24.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::Number(12),
        diameter: 0.216,
        tpi: 28.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::Number(12),
        diameter: 0.216,
        tpi: 32.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 1, 4),
        diameter: 0.25,
        tpi: 20.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(0, 1, 4),
        diameter: 0.25,
        tpi: 28.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 1, 4),
        diameter: 0.25,
        tpi: 32.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 16),
        diameter: 0.3125,
        tpi: 18.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 16),
        diameter: 0.3125,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 16),
        diameter: 0.3125,
        tpi: 24.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 16),
        diameter: 0.3125,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 16),
        diameter: 0.3125,
        tpi: 32.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 8),
        diameter: 0.375,
        tpi: 16.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 8),
        diameter: 0.375,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 8),
        diameter: 0.375,
        tpi: 24.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 8),
        diameter: 0.375,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 8),
        diameter: 0.375,
        tpi: 32.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 16),
        diameter: 0.4375,
        tpi: 14.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 16),
        diameter: 0.4375,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 16),
        diameter: 0.4375,
        tpi: 20.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 16),
        diameter: 0.4375,
        tpi: 28.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 16),
        diameter: 0.4375,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 1, 2),
        diameter: 0.5,
        tpi: 13.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(0, 1, 2),
        diameter: 0.5,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 1, 2),
        diameter: 0.5,
        tpi: 20.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 1, 2),
        diameter: 0.5,
        tpi: 28.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 1, 2),
        diameter: 0.5,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 9, 16),
        diameter: 0.5625,
        tpi: 12.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(0, 9, 16),
        diameter: 0.5625,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 9, 16),
        diameter: 0.5625,
        tpi: 18.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 9, 16),
        diameter: 0.5625,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 9, 16),
        diameter: 0.5625,
        tpi: 24.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 9, 16),
        diameter: 0.5625,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 9, 16),
        diameter: 0.5625,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 8),
        diameter: 0.625,
        tpi: 11.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 8),
        diameter: 0.625,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 8),
        diameter: 0.625,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 8),
        diameter: 0.625,
        tpi: 18.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 8),
        diameter: 0.625,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 8),
        diameter: 0.625,
        tpi: 24.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 8),
        diameter: 0.625,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 5, 8),
        diameter: 0.625,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 11, 16),
        diameter: 0.6875,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 11, 16),
        diameter: 0.6875,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 11, 16),
        diameter: 0.6875,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 11, 16),
        diameter: 0.6875,
        tpi: 24.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 11, 16),
        diameter: 0.6875,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 11, 16),
        diameter: 0.6875,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 4),
        diameter: 0.75,
        tpi: 10.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 4),
        diameter: 0.75,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 4),
        diameter: 0.75,
        tpi: 16.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 4),
        diameter: 0.75,
        tpi: 20.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 4),
        diameter: 0.75,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 3, 4),
        diameter: 0.75,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 13, 16),
        diameter: 0.8125,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 13, 16),
        diameter: 0.8125,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 13, 16),
        diameter: 0.8125,
        tpi: 20.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 13, 16),
        diameter: 0.8125,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 13, 16),
        diameter: 0.8125,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 8),
        diameter: 0.875,
        tpi: 9.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 8),
        diameter: 0.875,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 8),
        diameter: 0.875,
        tpi: 14.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 8),
        diameter: 0.875,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 8),
        diameter: 0.875,
        tpi: 20.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 8),
        diameter: 0.875,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 7, 8),
        diameter: 0.875,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 15, 16),
        diameter: 0.9375,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 15, 16),
        diameter: 0.9375,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 15, 16),
        diameter: 0.9375,
        tpi: 20.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(0, 15, 16),
        diameter: 0.9375,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(0, 15, 16),
        diameter: 0.9375,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 0, 1),
        diameter: 1.0,
        tpi: 8.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(1, 0, 1),
        diameter: 1.0,
        tpi: 12.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 0, 1),
        diameter: 1.0,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 0, 1),
        diameter: 1.0,
        tpi: 20.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 0, 1),
        diameter: 1.0,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 0, 1),
        diameter: 1.0,
        tpi: 32.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 16),
        diameter: 1.0625,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 16),
        diameter: 1.0625,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 16),
        diameter: 1.0625,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 16),
        diameter: 1.0625,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 16),
        diameter: 1.0625,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 16),
        diameter: 1.0625,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 8),
        diameter: 1.125,
        tpi: 7.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 8),
        diameter: 1.125,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 8),
        diameter: 1.125,
        tpi: 12.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 8),
        diameter: 1.125,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 8),
        diameter: 1.125,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 8),
        diameter: 1.125,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 8),
        diameter: 1.125,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 16),
        diameter: 1.1875,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 16),
        diameter: 1.1875,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 16),
        diameter: 1.1875,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 16),
        diameter: 1.1875,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 16),
        diameter: 1.1875,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 16),
        diameter: 1.1875,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 4),
        diameter: 1.25,
        tpi: 7.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 4),
        diameter: 1.25,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 4),
        diameter: 1.25,
        tpi: 12.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 4),
        diameter: 1.25,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 4),
        diameter: 1.25,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 4),
        diameter: 1.25,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 4),
        diameter: 1.25,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 16),
        diameter: 1.3125,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 16),
        diameter: 1.3125,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 16),
        diameter: 1.3125,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 16),
        diameter: 1.3125,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 16),
        diameter: 1.3125,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 16),
        diameter: 1.3125,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 8),
        diameter: 1.375,
        tpi: 6.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 8),
        diameter: 1.375,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 8),
        diameter: 1.375,
        tpi: 12.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 8),
        diameter: 1.375,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 8),
        diameter: 1.375,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 8),
        diameter: 1.375,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 8),
        diameter: 1.375,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 16),
        diameter: 1.4375,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 16),
        diameter: 1.4375,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 16),
        diameter: 1.4375,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 16),
        diameter: 1.4375,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 16),
        diameter: 1.4375,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 16),
        diameter: 1.4375,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 16),
        diameter: 1.4375,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 2),
        diameter: 1.5,
        tpi: 6.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 2),
        diameter: 1.5,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 2),
        diameter: 1.5,
        tpi: 12.,
        series: UnifiedSeries::Fine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 2),
        diameter: 1.5,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 2),
        diameter: 1.5,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 2),
        diameter: 1.5,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 1, 2),
        diameter: 1.5,
        tpi: 28.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 9, 16),
        diameter: 1.5625,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 9, 16),
        diameter: 1.5625,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 9, 16),
        diameter: 1.5625,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 9, 16),
        diameter: 1.5625,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 9, 16),
        diameter: 1.5625,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 9, 16),
        diameter: 1.5625,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 8),
        diameter: 1.625,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 8),
        diameter: 1.625,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 8),
        diameter: 1.625,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 8),
        diameter: 1.625,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 8),
        diameter: 1.625,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 5, 8),
        diameter: 1.625,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 11, 16),
        diameter: 1.6875,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 11, 16),
        diameter: 1.6875,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 11, 16),
        diameter: 1.6875,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 11, 16),
        diameter: 1.6875,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 11, 16),
        diameter: 1.6875,
        tpi: 18.,
        series: UnifiedSeries::ExtraFine,
    },
    UnifiedSize {
        size: InchSize::inches(1, 11, 16),
        diameter: 1.6875,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 4),
        diameter: 1.75,
        tpi: 5.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 4),
        diameter: 1.75,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 4),
        diameter: 1.75,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 4),
        diameter: 1.75,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 4),
        diameter: 1.75,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 3, 4),
        diameter: 1.75,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 13, 16),
        diameter: 1.8125,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 13, 16),
        diameter: 1.8125,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 13, 16),
        diameter: 1.8125,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 13, 16),
        diameter: 1.8125,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 13, 16),
        diameter: 1.8125,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 8),
        diameter: 1.875,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 8),
        diameter: 1.875,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 8),
        diameter: 1.875,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 8),
        diameter: 1.875,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 7, 8),
        diameter: 1.875,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 15, 16),
        diameter: 1.9375,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 15, 16),
        diameter: 1.9375,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 15, 16),
        diameter: 1.9375,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 15, 16),
        diameter: 1.9375,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(1, 15, 16),
        diameter: 1.9375,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 0, 1),
        diameter: 2.0,
        tpi: 4.5,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(2, 0, 1),
        diameter: 2.0,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 0, 1),
        diameter: 2.0,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 0, 1),
        diameter: 2.0,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 0, 1),
        diameter: 2.0,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 0, 1),
        diameter: 2.0,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 8),
        diameter: 2.125,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 8),
        diameter: 2.125,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 8),
        diameter: 2.125,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 8),
        diameter: 2.125,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 8),
        diameter: 2.125,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 4),
        diameter: 2.25,
        tpi: 4.5,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 4),
        diameter: 2.25,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 4),
        diameter: 2.25,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 4),
        diameter: 2.25,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 4),
        diameter: 2.25,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 4),
        diameter: 2.25,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 8),
        diameter: 2.375,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 8),
        diameter: 2.375,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 8),
        diameter: 2.375,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 8),
        diameter: 2.375,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 8),
        diameter: 2.375,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 2),
        diameter: 2.5,
        tpi: 4.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 2),
        diameter: 2.5,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 2),
        diameter: 2.5,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 2),
        diameter: 2.5,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 2),
        diameter: 2.5,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 1, 2),
        diameter: 2.5,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 5, 8),
        diameter: 2.625,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 5, 8),
        diameter: 2.625,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 5, 8),
        diameter: 2.625,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 5, 8),
        diameter: 2.625,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 5, 8),
        diameter: 2.625,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 5, 8),
        diameter: 2.625,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 4),
        diameter: 2.75,
        tpi: 4.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 4),
        diameter: 2.75,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 4),
        diameter: 2.75,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 4),
        diameter: 2.75,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 4),
        diameter: 2.75,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 3, 4),
        diameter: 2.75,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 7, 8),
        diameter: 2.875,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 7, 8),
        diameter: 2.875,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 7, 8),
        diameter: 2.875,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 7, 8),
        diameter: 2.875,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 7, 8),
        diameter: 2.875,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(2, 7, 8),
        diameter: 2.875,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 0, 1),
        diameter: 3.0,
        tpi: 4.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(3, 0, 1),
        diameter: 3.0,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 0, 1),
        diameter: 3.0,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 0, 1),
        diameter: 3.0,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 0, 1),
        diameter: 3.0,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 0, 1),
        diameter: 3.0,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 8),
        diameter: 3.125,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 8),
        diameter: 3.125,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 8),
        diameter: 3.125,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 8),
        diameter: 3.125,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 8),
        diameter: 3.125,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 4),
        diameter: 3.25,
        tpi: 4.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 4),
        diameter: 3.25,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 4),
        diameter: 3.25,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 4),
        diameter: 3.25,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 4),
        diameter: 3.25,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 8),
        diameter: 3.375,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 8),
        diameter: 3.375,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 8),
        diameter: 3.375,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 8),
        diameter: 3.375,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 8),
        diameter: 3.375,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 2),
        diameter: 3.5,
        tpi: 4.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 2),
        diameter: 3.5,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 2),
        diameter: 3.5,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 2),
        diameter: 3.5,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 1, 2),
        diameter: 3.5,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 5, 8),
        diameter: 3.625,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 5, 8),
        diameter: 3.625,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 5, 8),
        diameter: 3.625,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 5, 8),
        diameter: 3.625,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 5, 8),
        diameter: 3.625,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 4),
        diameter: 3.75,
        tpi: 4.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 4),
        diameter: 3.75,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 4),
        diameter: 3.75,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 4),
        diameter: 3.75,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 3, 4),
        diameter: 3.75,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 7, 8),
        diameter: 3.875,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 7, 8),
        diameter: 3.875,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 7, 8),
        diameter: 3.875,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 7, 8),
        diameter: 3.875,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(3, 7, 8),
        diameter: 3.875,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 0, 1),
        diameter: 4.0,
        tpi: 4.,
        series: UnifiedSeries::Coarse,
    },
    UnifiedSize {
        size: InchSize::inches(4, 0, 1),
        diameter: 4.0,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 0, 1),
        diameter: 4.0,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 0, 1),
        diameter: 4.0,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 0, 1),
        diameter: 4.0,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 8),
        diameter: 4.125,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 8),
        diameter: 4.125,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 8),
        diameter: 4.125,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 8),
        diameter: 4.125,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 8),
        diameter: 4.125,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 4),
        diameter: 4.25,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 4),
        diameter: 4.25,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 4),
        diameter: 4.25,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 4),
        diameter: 4.25,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 4),
        diameter: 4.25,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 8),
        diameter: 4.375,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 8),
        diameter: 4.375,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 8),
        diameter: 4.375,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 8),
        diameter: 4.375,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 8),
        diameter: 4.375,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 2),
        diameter: 4.5,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 2),
        diameter: 4.5,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 2),
        diameter: 4.5,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 2),
        diameter: 4.5,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 1, 2),
        diameter: 4.5,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 5, 8),
        diameter: 4.625,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 5, 8),
        diameter: 4.625,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 5, 8),
        diameter: 4.625,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 5, 8),
        diameter: 4.625,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 5, 8),
        diameter: 4.625,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 5, 8),
        diameter: 4.625,
        tpi: 20.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 4),
        diameter: 4.75,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 4),
        diameter: 4.75,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 4),
        diameter: 4.75,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 4),
        diameter: 4.75,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 3, 4),
        diameter: 4.75,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 7, 8),
        diameter: 4.875,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 7, 8),
        diameter: 4.875,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 7, 8),
        diameter: 4.875,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 7, 8),
        diameter: 4.875,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(4, 7, 8),
        diameter: 4.875,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 0, 1),
        diameter: 5.0,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 0, 1),
        diameter: 5.0,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 0, 1),
        diameter: 5.0,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 0, 1),
        diameter: 5.0,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 0, 1),
        diameter: 5.0,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 8),
        diameter: 5.125,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 8),
        diameter: 5.125,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 8),
        diameter: 5.125,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 8),
        diameter: 5.125,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 8),
        diameter: 5.125,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 4),
        diameter: 5.25,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 4),
        diameter: 5.25,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 4),
        diameter: 5.25,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 4),
        diameter: 5.25,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 4),
        diameter: 5.25,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 8),
        diameter: 5.375,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 8),
        diameter: 5.375,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 8),
        diameter: 5.375,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 8),
        diameter: 5.375,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 8),
        diameter: 5.375,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 2),
        diameter: 5.5,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 2),
        diameter: 5.5,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 2),
        diameter: 5.5,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 2),
        diameter: 5.5,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 1, 2),
        diameter: 5.5,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 5, 8),
        diameter: 5.625,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 5, 8),
        diameter: 5.625,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 5, 8),
        diameter: 5.625,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 5, 8),
        diameter: 5.625,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 5, 8),
        diameter: 5.625,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 4),
        diameter: 5.75,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 4),
        diameter: 5.75,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 4),
        diameter: 5.75,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 4),
        diameter: 5.75,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 3, 4),
        diameter: 5.75,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 7, 8),
        diameter: 5.875,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 7, 8),
        diameter: 5.875,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 7, 8),
        diameter: 5.875,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 7, 8),
        diameter: 5.875,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(5, 7, 8),
        diameter: 5.875,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(6, 0, 1),
        diameter: 6.0,
        tpi: 4.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(6, 0, 1),
        diameter: 6.0,
        tpi: 6.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(6, 0, 1),
        diameter: 6.0,
        tpi: 8.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(6, 0, 1),
        diameter: 6.0,
        tpi: 12.,
        series: UnifiedSeries::ConstantPitch,
    },
    UnifiedSize {
        size: InchSize::inches(6, 0, 1),
        diameter: 6.0,
        tpi: 16.,
        series: UnifiedSeries::ConstantPitch,
    },
];

impl UnifiedSize {
    fn pitch(&self) -> f64 {
        1. / self.tpi
    }

    /// The basic profile, in millimetres.
    pub(crate) fn basic(&self) -> Diameters {
        Diameters {
            major: self.diameter * MM_PER_INCH,
            pitch: (self.diameter - PITCH_DEPTH * self.pitch()) * MM_PER_INCH,
            minor: (self.diameter - MINOR_DEPTH * self.pitch()) * MM_PER_INCH,
        }
    }

    /// The pitch diameter tolerance of class 2A, from which the others follow, in inches.
    fn base_tolerance(&self) -> f64 {
        let pitch = self.pitch();
        let tolerance = 0.0015 * real::cbrt(self.diameter)
            + 0.0015 * (ENGAGEMENT_PITCHES * pitch).sqrt()
            + 0.015 * real::powf(pitch, 2. / 3.);
        (tolerance * 1e6).round() / 1e6
    }

    /// The allowance of classes 1A and 2A, in millimetres.
    pub(crate) fn allowance(&self) -> f64 {
        round(0.3 * self.base_tolerance()) * MM_PER_INCH
    }

    /// The limits of size of a class's tolerances around the basic profile, in millimetres: the
    /// caller moves them by the allowance.
    pub(crate) fn tolerance_limits(&self, class: UnifiedClass) -> Limits {
        let pitch = self.pitch();
        let major = self.diameter;
        let pitch_diameter = round(self.diameter - PITCH_DEPTH * pitch);
        let minor = round(self.diameter - MINOR_DEPTH * pitch);
        let base = self.base_tolerance();
        let inches = match class.side {
            Side::External => {
                let major_tolerance =
                    round(if class.fit == 1 { 0.090 } else { 0.060 } * real::powf(pitch, 2. / 3.));
                let pitch_tolerance = round(
                    match class.fit {
                        1 => 1.5,
                        2 => 1.,
                        _ => 0.75,
                    } * base,
                );
                Limits {
                    major: Bounds {
                        min: Some(major - major_tolerance),
                        max: Some(major),
                    },
                    pitch: Bounds {
                        min: Some(pitch_diameter - pitch_tolerance),
                        max: Some(pitch_diameter),
                    },
                    minor: Bounds {
                        min: None,
                        max: Some(minor),
                    },
                }
            }
            Side::Internal => {
                let pitch_tolerance = round(
                    match class.fit {
                        1 => 1.95,
                        2 => 1.3,
                        _ => 0.975,
                    } * base,
                );
                Limits {
                    major: Bounds {
                        min: Some(major),
                        max: None,
                    },
                    pitch: Bounds {
                        min: Some(pitch_diameter),
                        max: Some(pitch_diameter + pitch_tolerance),
                    },
                    minor: self.minor_bounds(class.fit, minor),
                }
            }
        };
        let to_mm = |bounds: Bounds| Bounds {
            min: bounds.min.map(|value| value * MM_PER_INCH),
            max: bounds.max.map(|value| value * MM_PER_INCH),
        };
        Limits {
            major: to_mm(inches.major),
            pitch: to_mm(inches.pitch),
            minor: to_mm(inches.minor),
        }
    }

    /// The limits of an internal thread's minor diameter, in inches. ASME B1.1 gives those of
    /// classes 1B and 2B from 1/4 inch up to three decimals.
    fn minor_bounds(&self, fit: u8, minor: f64) -> Bounds {
        let max = minor + round(self.minor_tolerance(fit));
        if fit < 3 && self.diameter >= 0.25 {
            Bounds {
                min: Some(round_three(minor)),
                max: Some(round_three(max)),
            }
        } else {
            Bounds {
                min: Some(minor),
                max: Some(max),
            }
        }
    }

    /// The minor diameter tolerance of an internal thread, in inches. Classes 1B and 2B below
    /// 1/4 inch take the class 3B tolerance.
    fn minor_tolerance(&self, fit: u8) -> f64 {
        let pitch = self.pitch();
        if fit < 3 && self.diameter >= 0.25 {
            return 0.25 * pitch - 0.4 * pitch * pitch;
        }
        let tolerance = 0.05 * real::powf(pitch, 2. / 3.) + 0.03 * pitch / self.diameter - 0.002;
        let least = if self.tpi >= 13. {
            0.23 * pitch - 1.5 * pitch * pitch
        } else {
            0.120 * pitch
        };
        tolerance.max(least).min(0.394 * pitch)
    }
}

/// `inches` rounded as ASME B1.1 rounds: to six decimals, then to four, half up.
fn round(inches: f64) -> f64 {
    // Whole millionths, so the second rounding sees the first one's digits exactly.
    let millionths = (inches * 1e6).round();
    ((millionths + 50.) / 100.).floor() / 1e4
}

/// A four-decimal value of [`round`] rounded to three decimals, half up.
fn round_three(inches: f64) -> f64 {
    let ten_thousandths = (inches * 1e4).round();
    ((ten_thousandths + 5.) / 10.).floor() / 1e3
}

/// An ASME B1.1 class: 1A, 2A or 3A outside, 1B, 2B or 3B inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct UnifiedClass {
    /// 1, 2 or 3: the higher, the closer the fit.
    pub(crate) fit: u8,
    pub(crate) side: Side,
}

impl UnifiedClass {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut chars = text.chars();
        let fit = match chars.next()? {
            '1' => 1,
            '2' => 2,
            '3' => 3,
            _ => return None,
        };
        let side = match chars.next()? {
            'A' | 'a' => Side::External,
            'B' | 'b' => Side::Internal,
            _ => return None,
        };
        chars.next().is_none().then_some(UnifiedClass { fit, side })
    }

    /// Whether the class moves the profile from the basic profile: 1A and 2A do.
    pub(crate) fn has_allowance(&self) -> bool {
        self.side == Side::External && self.fit < 3
    }
}

impl fmt::Display for UnifiedClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let letter = match self.side {
            Side::External => 'A',
            Side::Internal => 'B',
        };
        write!(f, "{}{letter}", self.fit)
    }
}
