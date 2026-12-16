/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! ISO general purpose metric threads.
//!
//! - The sizes: ISO 261:1998, table 1, the first and second choices with their coarse and fine
//!   pitches, 1 mm to 300 mm.
//! - The basic profile: ISO 68-1:1998, from which ISO 724 computes the pitch and minor diameters.
//! - The classes: ISO 965-1:2013, table 3 (fundamental deviations) and tables 4 to 7 (tolerance
//!   grades of the major, minor and pitch diameters).

use std::fmt;

use crate::Bounds;
use crate::Diameters;
use crate::Limits;
use crate::Side;

/// The pitch diameter's depth below the major diameter, on the diameter, per unit of pitch:
/// 3√3/8 (ISO 68-1).
const PITCH_DEPTH: f64 = 0.649_519_052_838_329;

/// The minor diameter's depth below the major diameter, on the diameter, per unit of pitch:
/// 5√3/8 (ISO 68-1).
const MINOR_DEPTH: f64 = 1.082_531_754_730_548;

/// Micrometres in a millimetre: ISO 965-1 gives deviations and tolerances in micrometres.
const UM_PER_MM: f64 = 1000.;

#[derive(Clone, Copy, Debug)]
pub(crate) struct MetricSize {
    pub(crate) diameter: f64,
    pub(crate) pitch: f64,
    /// Whether the pitch is the diameter's coarse pitch, which a designation may leave out.
    pub(crate) coarse: bool,
}

/// ISO 261's sizes, by diameter and then from the coarsest pitch.
pub(crate) const SIZES: &[MetricSize] = &[
    MetricSize {
        diameter: 1.0,
        pitch: 0.25,
        coarse: true,
    },
    MetricSize {
        diameter: 1.0,
        pitch: 0.2,
        coarse: false,
    },
    MetricSize {
        diameter: 1.1,
        pitch: 0.25,
        coarse: true,
    },
    MetricSize {
        diameter: 1.1,
        pitch: 0.2,
        coarse: false,
    },
    MetricSize {
        diameter: 1.2,
        pitch: 0.25,
        coarse: true,
    },
    MetricSize {
        diameter: 1.2,
        pitch: 0.2,
        coarse: false,
    },
    MetricSize {
        diameter: 1.4,
        pitch: 0.3,
        coarse: true,
    },
    MetricSize {
        diameter: 1.4,
        pitch: 0.2,
        coarse: false,
    },
    MetricSize {
        diameter: 1.6,
        pitch: 0.35,
        coarse: true,
    },
    MetricSize {
        diameter: 1.6,
        pitch: 0.2,
        coarse: false,
    },
    MetricSize {
        diameter: 1.8,
        pitch: 0.35,
        coarse: true,
    },
    MetricSize {
        diameter: 1.8,
        pitch: 0.2,
        coarse: false,
    },
    MetricSize {
        diameter: 2.0,
        pitch: 0.4,
        coarse: true,
    },
    MetricSize {
        diameter: 2.0,
        pitch: 0.25,
        coarse: false,
    },
    MetricSize {
        diameter: 2.2,
        pitch: 0.45,
        coarse: true,
    },
    MetricSize {
        diameter: 2.2,
        pitch: 0.25,
        coarse: false,
    },
    MetricSize {
        diameter: 2.5,
        pitch: 0.45,
        coarse: true,
    },
    MetricSize {
        diameter: 2.5,
        pitch: 0.35,
        coarse: false,
    },
    MetricSize {
        diameter: 3.0,
        pitch: 0.5,
        coarse: true,
    },
    MetricSize {
        diameter: 3.0,
        pitch: 0.35,
        coarse: false,
    },
    MetricSize {
        diameter: 3.5,
        pitch: 0.6,
        coarse: true,
    },
    MetricSize {
        diameter: 3.5,
        pitch: 0.35,
        coarse: false,
    },
    MetricSize {
        diameter: 4.0,
        pitch: 0.7,
        coarse: true,
    },
    MetricSize {
        diameter: 4.0,
        pitch: 0.5,
        coarse: false,
    },
    MetricSize {
        diameter: 4.5,
        pitch: 0.75,
        coarse: true,
    },
    MetricSize {
        diameter: 4.5,
        pitch: 0.5,
        coarse: false,
    },
    MetricSize {
        diameter: 5.0,
        pitch: 0.8,
        coarse: true,
    },
    MetricSize {
        diameter: 5.0,
        pitch: 0.5,
        coarse: false,
    },
    MetricSize {
        diameter: 6.0,
        pitch: 1.0,
        coarse: true,
    },
    MetricSize {
        diameter: 6.0,
        pitch: 0.75,
        coarse: false,
    },
    MetricSize {
        diameter: 7.0,
        pitch: 1.0,
        coarse: true,
    },
    MetricSize {
        diameter: 7.0,
        pitch: 0.75,
        coarse: false,
    },
    MetricSize {
        diameter: 8.0,
        pitch: 1.25,
        coarse: true,
    },
    MetricSize {
        diameter: 8.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 8.0,
        pitch: 0.75,
        coarse: false,
    },
    MetricSize {
        diameter: 9.0,
        pitch: 1.25,
        coarse: true,
    },
    MetricSize {
        diameter: 9.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 9.0,
        pitch: 0.75,
        coarse: false,
    },
    MetricSize {
        diameter: 10.0,
        pitch: 1.5,
        coarse: true,
    },
    MetricSize {
        diameter: 10.0,
        pitch: 1.25,
        coarse: false,
    },
    MetricSize {
        diameter: 10.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 10.0,
        pitch: 0.75,
        coarse: false,
    },
    MetricSize {
        diameter: 11.0,
        pitch: 1.5,
        coarse: true,
    },
    MetricSize {
        diameter: 11.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 11.0,
        pitch: 0.75,
        coarse: false,
    },
    MetricSize {
        diameter: 12.0,
        pitch: 1.75,
        coarse: true,
    },
    MetricSize {
        diameter: 12.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 12.0,
        pitch: 1.25,
        coarse: false,
    },
    MetricSize {
        diameter: 12.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 14.0,
        pitch: 2.0,
        coarse: true,
    },
    MetricSize {
        diameter: 14.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 14.0,
        pitch: 1.25,
        coarse: false,
    },
    MetricSize {
        diameter: 14.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 16.0,
        pitch: 2.0,
        coarse: true,
    },
    MetricSize {
        diameter: 16.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 16.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 18.0,
        pitch: 2.5,
        coarse: true,
    },
    MetricSize {
        diameter: 18.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 18.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 18.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 20.0,
        pitch: 2.5,
        coarse: true,
    },
    MetricSize {
        diameter: 20.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 20.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 20.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 22.0,
        pitch: 2.5,
        coarse: true,
    },
    MetricSize {
        diameter: 22.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 22.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 22.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 24.0,
        pitch: 3.0,
        coarse: true,
    },
    MetricSize {
        diameter: 24.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 24.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 24.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 27.0,
        pitch: 3.0,
        coarse: true,
    },
    MetricSize {
        diameter: 27.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 27.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 27.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 30.0,
        pitch: 3.5,
        coarse: true,
    },
    MetricSize {
        diameter: 30.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 30.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 30.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 30.0,
        pitch: 1.0,
        coarse: false,
    },
    MetricSize {
        diameter: 33.0,
        pitch: 3.5,
        coarse: true,
    },
    MetricSize {
        diameter: 33.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 33.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 33.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 36.0,
        pitch: 4.0,
        coarse: true,
    },
    MetricSize {
        diameter: 36.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 36.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 36.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 39.0,
        pitch: 4.0,
        coarse: true,
    },
    MetricSize {
        diameter: 39.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 39.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 39.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 42.0,
        pitch: 4.5,
        coarse: true,
    },
    MetricSize {
        diameter: 42.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 42.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 42.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 42.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 45.0,
        pitch: 4.5,
        coarse: true,
    },
    MetricSize {
        diameter: 45.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 45.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 45.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 45.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 48.0,
        pitch: 5.0,
        coarse: true,
    },
    MetricSize {
        diameter: 48.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 48.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 48.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 48.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 52.0,
        pitch: 5.0,
        coarse: true,
    },
    MetricSize {
        diameter: 52.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 52.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 52.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 52.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 56.0,
        pitch: 5.5,
        coarse: true,
    },
    MetricSize {
        diameter: 56.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 56.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 56.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 56.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 60.0,
        pitch: 5.5,
        coarse: true,
    },
    MetricSize {
        diameter: 60.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 60.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 60.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 60.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 64.0,
        pitch: 6.0,
        coarse: true,
    },
    MetricSize {
        diameter: 64.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 64.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 64.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 64.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 68.0,
        pitch: 6.0,
        coarse: true,
    },
    MetricSize {
        diameter: 68.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 68.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 68.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 68.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 70.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 70.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 70.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 70.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 70.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 72.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 72.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 72.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 72.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 72.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 75.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 75.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 75.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 75.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 75.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 76.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 76.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 76.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 76.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 76.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 80.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 80.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 80.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 80.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 80.0,
        pitch: 1.5,
        coarse: false,
    },
    MetricSize {
        diameter: 85.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 85.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 85.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 85.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 90.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 90.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 90.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 90.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 95.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 95.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 95.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 95.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 100.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 100.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 100.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 100.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 105.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 105.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 105.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 105.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 110.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 110.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 110.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 110.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 115.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 115.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 115.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 115.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 120.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 120.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 120.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 120.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 125.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 125.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 125.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 125.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 125.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 130.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 130.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 130.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 130.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 130.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 135.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 135.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 135.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 135.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 140.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 140.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 140.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 140.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 140.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 145.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 145.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 145.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 145.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 150.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 150.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 150.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 150.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 150.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 155.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 155.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 155.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 155.0,
        pitch: 2.0,
        coarse: false,
    },
    MetricSize {
        diameter: 160.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 160.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 160.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 160.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 165.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 165.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 165.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 170.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 170.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 170.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 170.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 175.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 175.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 175.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 180.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 180.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 180.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 180.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 185.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 185.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 185.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 190.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 190.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 190.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 190.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 195.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 195.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 195.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 200.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 200.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 200.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 200.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 205.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 205.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 205.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 210.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 210.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 210.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 210.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 220.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 220.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 220.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 220.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 230.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 230.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 230.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 230.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 240.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 240.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 240.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 240.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 250.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 250.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 250.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 250.0,
        pitch: 3.0,
        coarse: false,
    },
    MetricSize {
        diameter: 260.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 260.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 260.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 270.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 270.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 270.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 280.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 280.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 280.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 290.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 290.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 290.0,
        pitch: 4.0,
        coarse: false,
    },
    MetricSize {
        diameter: 300.0,
        pitch: 8.0,
        coarse: false,
    },
    MetricSize {
        diameter: 300.0,
        pitch: 6.0,
        coarse: false,
    },
    MetricSize {
        diameter: 300.0,
        pitch: 4.0,
        coarse: false,
    },
];

/// The basic profile shared by the external and internal thread.
pub(crate) fn basic(diameter: f64, pitch: f64) -> Diameters {
    Diameters {
        major: diameter,
        pitch: diameter - PITCH_DEPTH * pitch,
        minor: diameter - MINOR_DEPTH * pitch,
    }
}

/// A tolerance position: how far the class moves the profile from the basic profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Position {
    E,
    F,
    G,
    H,
}

/// An ISO 965-1 tolerance class, such as `6g` or `5H6H`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MetricClass {
    pub(crate) side: Side,
    pub(crate) position: Position,
    /// The tolerance grade of the pitch diameter.
    pub(crate) pitch_grade: u8,
    /// The tolerance grade of the major diameter of an external thread, or the minor diameter of
    /// an internal one.
    pub(crate) crest_grade: u8,
}

impl MetricClass {
    /// The class of the basic profile with grade 6 tolerances, `6h` or `6H`: what a thread with no
    /// class is checked against.
    pub(crate) fn basic(side: Side) -> Self {
        MetricClass {
            side,
            position: Position::H,
            pitch_grade: 6,
            crest_grade: 6,
        }
    }

    /// Reads `6g`, `5g6g`, `6H` or `5H6H`. Both halves of a four-character class must have the
    /// same tolerance position.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let part = |grade: char, letter: char| -> Result<(u8, Side, Position), String> {
            let grade = grade
                .to_digit(10)
                .and_then(|grade| u8::try_from(grade).ok())
                .ok_or_else(|| format!("`{grade}` is not a tolerance grade"))?;
            let (side, position) = match letter {
                'e' => (Side::External, Position::E),
                'f' => (Side::External, Position::F),
                'g' => (Side::External, Position::G),
                'h' => (Side::External, Position::H),
                'G' => (Side::Internal, Position::G),
                'H' => (Side::Internal, Position::H),
                _ => {
                    return Err(format!(
                        "`{letter}` is not an ISO 965-1 tolerance position: external threads take e, \
                         f, g or h, internal threads G or H"
                    ));
                }
            };
            Ok((grade, side, position))
        };
        let chars: Vec<char> = text.chars().collect();
        let (pitch, crest) = match chars.as_slice() {
            [grade, letter] => {
                let one = part(*grade, *letter)?;
                (one, one)
            }
            [pitch_grade, pitch_letter, crest_grade, crest_letter] => (
                part(*pitch_grade, *pitch_letter)?,
                part(*crest_grade, *crest_letter)?,
            ),
            _ => {
                return Err(
                    "metric classes are a grade and a position, such as 6g or 6H, or two of them, \
                     such as 5g6g"
                        .to_owned(),
                );
            }
        };
        if pitch.1 != crest.1 || pitch.2 != crest.2 {
            return Err(
                "golf takes one tolerance position for both diameters, such as 5g6g".to_owned(),
            );
        }
        Ok(MetricClass {
            side: pitch.1,
            position: pitch.2,
            pitch_grade: pitch.0,
            crest_grade: crest.0,
        })
    }

    /// The class of the other side that this one pairs with, by the quality of its pitch grade:
    /// 6g and 6H, 5g6g and 5H, 8g and 8H. An internal class is in position H, with the pitch
    /// grade, 4 to 8, on both diameters. An external class is in position g, with the pitch grade
    /// and the major diameter's grade nearest it: 4, 6 for 5 to 7, or 8. `None` where ISO 965-1
    /// gives no tolerance of that class for the size.
    pub(crate) fn mating(&self, diameter: f64, pitch: f64) -> Option<Self> {
        let class = match self.side {
            Side::External => {
                let grade = self.pitch_grade.clamp(4, 8);
                MetricClass {
                    side: Side::Internal,
                    position: Position::H,
                    pitch_grade: grade,
                    crest_grade: grade,
                }
            }
            Side::Internal => MetricClass {
                side: Side::External,
                position: Position::G,
                pitch_grade: self.pitch_grade,
                crest_grade: match self.pitch_grade {
                    ..=4 => 4,
                    5..=7 => 6,
                    8.. => 8,
                },
            },
        };
        class.check(diameter, pitch).ok().map(|()| class)
    }

    /// Checks that ISO 965-1 gives this class's deviation and tolerances for the size.
    pub(crate) fn check(&self, diameter: f64, pitch: f64) -> Result<(), String> {
        let tolerances = PitchTolerances::of(pitch)
            .ok_or_else(|| format!("ISO 965-1 gives no tolerances for pitch {pitch}"))?;
        if tolerances.deviation(self.position).is_none() {
            return Err(format!(
                "ISO 965-1 gives no deviation {self} for pitch {pitch}"
            ));
        }
        let crest = match self.side {
            Side::External => tolerances.major_grade(self.crest_grade),
            Side::Internal => tolerances.minor_grade(self.crest_grade),
        };
        if crest.is_none() {
            return Err(format!(
                "ISO 965-1 gives no grade {} tolerance of the {} diameter for pitch {pitch}",
                self.crest_grade,
                match self.side {
                    Side::External => "major",
                    Side::Internal => "minor",
                }
            ));
        }
        if PitchDiameterTolerances::grade(diameter, pitch, self.side, self.pitch_grade).is_none() {
            return Err(format!(
                "ISO 965-1 gives no grade {} tolerance of the pitch diameter for M{diameter}x{pitch}",
                self.pitch_grade
            ));
        }
        Ok(())
    }

    /// How far the class moves the profile away from the mating thread, on the diameter, in
    /// millimetres.
    pub(crate) fn deviation(&self, pitch: f64) -> Option<f64> {
        PitchTolerances::of(pitch)?.deviation(self.position)
    }

    /// The limits of size of the class's grades at a size, around the basic profile: the caller
    /// moves them by the deviation. `None` where ISO 965-1 gives no tolerance for the size.
    pub(crate) fn tolerance_limits(&self, diameter: f64, pitch: f64) -> Option<Limits> {
        let tolerances = PitchTolerances::of(pitch)?;
        let pitch_tolerance =
            PitchDiameterTolerances::grade(diameter, pitch, self.side, self.pitch_grade)?;
        let basic = basic(diameter, pitch);
        Some(match self.side {
            Side::External => Limits {
                major: Bounds {
                    min: Some(basic.major - tolerances.major_grade(self.crest_grade)?),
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
            },
            Side::Internal => Limits {
                major: Bounds {
                    min: Some(basic.major),
                    max: None,
                },
                pitch: Bounds {
                    min: Some(basic.pitch),
                    max: Some(basic.pitch + pitch_tolerance),
                },
                minor: Bounds {
                    min: Some(basic.minor),
                    max: Some(basic.minor + tolerances.minor_grade(self.crest_grade)?),
                },
            },
        })
    }
}

impl fmt::Display for MetricClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let letter = match (self.side, self.position) {
            (Side::External, Position::E) => 'e',
            (Side::External, Position::F) => 'f',
            (Side::External, Position::G) => 'g',
            (Side::External, Position::H) => 'h',
            (Side::Internal, Position::E) => 'E',
            (Side::Internal, Position::F) => 'F',
            (Side::Internal, Position::G) => 'G',
            (Side::Internal, Position::H) => 'H',
        };
        if self.pitch_grade == self.crest_grade {
            write!(f, "{}{letter}", self.pitch_grade)
        } else {
            write!(
                f,
                "{}{letter}{}{letter}",
                self.pitch_grade, self.crest_grade
            )
        }
    }
}

/// ISO 965-1's deviations and its tolerances that depend on the pitch alone, in micrometres.
#[derive(Clone, Copy, Debug)]
struct PitchTolerances {
    pitch: f64,
    /// The fundamental deviation of position e, where the standard gives one.
    e: Option<u16>,
    /// The fundamental deviation of position f, where the standard gives one.
    f: Option<u16>,
    /// The fundamental deviation of positions g and G.
    g: u16,
    /// The major diameter tolerance Td of grades 4, 6 and 8.
    major: [Option<u16>; 3],
    /// The minor diameter tolerance TD1 of grades 4 to 8.
    minor: [Option<u16>; 5],
}

impl PitchTolerances {
    fn of(pitch: f64) -> Option<&'static Self> {
        PITCH_TOLERANCES.iter().find(|row| row.pitch == pitch)
    }

    /// The deviation in millimetres; positions h and H have none.
    fn deviation(&self, position: Position) -> Option<f64> {
        let micrometres = match position {
            Position::E => self.e?,
            Position::F => self.f?,
            Position::G => self.g,
            Position::H => 0,
        };
        Some(f64::from(micrometres) / UM_PER_MM)
    }

    /// The major diameter tolerance of a grade, in millimetres.
    fn major_grade(&self, grade: u8) -> Option<f64> {
        let index = match grade {
            4 => 0,
            6 => 1,
            8 => 2,
            _ => return None,
        };
        self.major[index].map(|um| f64::from(um) / UM_PER_MM)
    }

    /// The minor diameter tolerance of a grade, in millimetres.
    fn minor_grade(&self, grade: u8) -> Option<f64> {
        let index = usize::from(grade.checked_sub(4)?);
        self.minor
            .get(index)
            .copied()
            .flatten()
            .map(|um| f64::from(um) / UM_PER_MM)
    }
}

const PITCH_TOLERANCES: &[PitchTolerances] = &[
    PitchTolerances {
        pitch: 0.2,
        e: None,
        f: None,
        g: 17,
        major: [Some(36), Some(56), None],
        minor: [Some(38), None, None, None, None],
    },
    PitchTolerances {
        pitch: 0.25,
        e: None,
        f: None,
        g: 18,
        major: [Some(42), Some(67), None],
        minor: [Some(45), Some(56), None, None, None],
    },
    PitchTolerances {
        pitch: 0.3,
        e: None,
        f: None,
        g: 18,
        major: [Some(48), Some(75), None],
        minor: [Some(53), Some(67), Some(85), None, None],
    },
    PitchTolerances {
        pitch: 0.35,
        e: None,
        f: Some(34),
        g: 19,
        major: [Some(53), Some(85), None],
        minor: [Some(63), Some(80), Some(100), None, None],
    },
    PitchTolerances {
        pitch: 0.4,
        e: None,
        f: Some(34),
        g: 19,
        major: [Some(60), Some(95), None],
        minor: [Some(71), Some(90), Some(112), None, None],
    },
    PitchTolerances {
        pitch: 0.45,
        e: None,
        f: Some(35),
        g: 20,
        major: [Some(63), Some(100), None],
        minor: [Some(80), Some(100), Some(125), None, None],
    },
    PitchTolerances {
        pitch: 0.5,
        e: Some(50),
        f: Some(36),
        g: 20,
        major: [Some(67), Some(106), None],
        minor: [Some(90), Some(112), Some(140), Some(180), None],
    },
    PitchTolerances {
        pitch: 0.6,
        e: Some(53),
        f: Some(36),
        g: 21,
        major: [Some(80), Some(125), None],
        minor: [Some(100), Some(125), Some(160), Some(200), None],
    },
    PitchTolerances {
        pitch: 0.7,
        e: Some(56),
        f: Some(38),
        g: 22,
        major: [Some(90), Some(140), None],
        minor: [Some(112), Some(140), Some(180), Some(224), None],
    },
    PitchTolerances {
        pitch: 0.75,
        e: Some(56),
        f: Some(38),
        g: 22,
        major: [Some(90), Some(140), None],
        minor: [Some(118), Some(150), Some(190), Some(236), None],
    },
    PitchTolerances {
        pitch: 0.8,
        e: Some(60),
        f: Some(38),
        g: 24,
        major: [Some(95), Some(150), Some(236)],
        minor: [Some(125), Some(160), Some(200), Some(250), Some(315)],
    },
    PitchTolerances {
        pitch: 1.0,
        e: Some(60),
        f: Some(40),
        g: 26,
        major: [Some(112), Some(180), Some(280)],
        minor: [Some(150), Some(190), Some(236), Some(300), Some(375)],
    },
    PitchTolerances {
        pitch: 1.25,
        e: Some(63),
        f: Some(42),
        g: 28,
        major: [Some(132), Some(212), Some(335)],
        minor: [Some(170), Some(212), Some(265), Some(335), Some(425)],
    },
    PitchTolerances {
        pitch: 1.5,
        e: Some(67),
        f: Some(45),
        g: 32,
        major: [Some(150), Some(236), Some(375)],
        minor: [Some(190), Some(236), Some(300), Some(375), Some(475)],
    },
    PitchTolerances {
        pitch: 1.75,
        e: Some(71),
        f: Some(48),
        g: 34,
        major: [Some(170), Some(265), Some(425)],
        minor: [Some(212), Some(265), Some(335), Some(425), Some(530)],
    },
    PitchTolerances {
        pitch: 2.0,
        e: Some(71),
        f: Some(52),
        g: 38,
        major: [Some(180), Some(280), Some(450)],
        minor: [Some(236), Some(300), Some(375), Some(475), Some(600)],
    },
    PitchTolerances {
        pitch: 2.5,
        e: Some(80),
        f: Some(58),
        g: 42,
        major: [Some(212), Some(335), Some(530)],
        minor: [Some(280), Some(355), Some(450), Some(560), Some(710)],
    },
    PitchTolerances {
        pitch: 3.0,
        e: Some(85),
        f: Some(63),
        g: 48,
        major: [Some(236), Some(375), Some(600)],
        minor: [Some(315), Some(400), Some(500), Some(630), Some(800)],
    },
    PitchTolerances {
        pitch: 3.5,
        e: Some(90),
        f: Some(70),
        g: 53,
        major: [Some(265), Some(425), Some(670)],
        minor: [Some(355), Some(450), Some(560), Some(710), Some(900)],
    },
    PitchTolerances {
        pitch: 4.0,
        e: Some(95),
        f: Some(75),
        g: 60,
        major: [Some(300), Some(475), Some(750)],
        minor: [Some(375), Some(475), Some(600), Some(750), Some(950)],
    },
    PitchTolerances {
        pitch: 4.5,
        e: Some(100),
        f: Some(80),
        g: 63,
        major: [Some(315), Some(500), Some(800)],
        minor: [Some(425), Some(530), Some(670), Some(850), Some(1060)],
    },
    PitchTolerances {
        pitch: 5.0,
        e: Some(106),
        f: Some(85),
        g: 71,
        major: [Some(335), Some(530), Some(850)],
        minor: [Some(450), Some(560), Some(710), Some(900), Some(1120)],
    },
    PitchTolerances {
        pitch: 5.5,
        e: Some(112),
        f: Some(90),
        g: 75,
        major: [Some(355), Some(560), Some(900)],
        minor: [Some(475), Some(600), Some(750), Some(950), Some(1180)],
    },
    PitchTolerances {
        pitch: 6.0,
        e: Some(118),
        f: Some(95),
        g: 80,
        major: [Some(375), Some(600), Some(950)],
        minor: [Some(500), Some(630), Some(800), Some(1000), Some(1250)],
    },
    PitchTolerances {
        pitch: 8.0,
        e: Some(140),
        f: Some(118),
        g: 100,
        major: [Some(450), Some(710), Some(1180)],
        minor: [Some(630), Some(800), Some(1000), Some(1250), Some(1600)],
    },
];

/// The ends of ISO 965-1's diameter ranges, in millimetres: range `i` holds the diameters over
/// `RANGES[i]` up to and including `RANGES[i + 1]`.
const RANGES: [f64; 10] = [0.99, 1.4, 2.8, 5.6, 11.2, 22.4, 45., 90., 180., 355.];

/// ISO 965-1's pitch diameter tolerances for one diameter range and pitch, in micrometres.
#[derive(Clone, Copy, Debug)]
struct PitchDiameterTolerances {
    /// The index of the diameter range in [`RANGES`].
    range: usize,
    pitch: f64,
    /// Td2 of grades 3 to 9.
    external: [Option<u16>; 7],
    /// TD2 of grades 4 to 8.
    internal: [Option<u16>; 5],
}

impl PitchDiameterTolerances {
    /// The pitch diameter tolerance of a grade at a size, in millimetres.
    fn grade(diameter: f64, pitch: f64, side: Side, grade: u8) -> Option<f64> {
        let range = RANGES
            .windows(2)
            .position(|ends| ends[0] < diameter && diameter <= ends[1])?;
        let row = PITCH_DIAMETER_TOLERANCES
            .iter()
            .find(|row| row.range == range && row.pitch == pitch)?;
        let micrometres = match side {
            Side::External => row.external.get(usize::from(grade.checked_sub(3)?)),
            Side::Internal => row.internal.get(usize::from(grade.checked_sub(4)?)),
        };
        micrometres
            .copied()
            .flatten()
            .map(|um| f64::from(um) / UM_PER_MM)
    }
}

const PITCH_DIAMETER_TOLERANCES: &[PitchDiameterTolerances] = &[
    PitchDiameterTolerances {
        range: 0,
        pitch: 0.2,
        external: [Some(24), Some(30), Some(38), Some(48), None, None, None],
        internal: [Some(40), None, None, None, None],
    },
    PitchDiameterTolerances {
        range: 0,
        pitch: 0.25,
        external: [Some(26), Some(34), Some(42), Some(53), None, None, None],
        internal: [Some(45), Some(56), None, None, None],
    },
    PitchDiameterTolerances {
        range: 0,
        pitch: 0.3,
        external: [Some(28), Some(36), Some(45), Some(56), None, None, None],
        internal: [Some(48), Some(60), Some(75), None, None],
    },
    PitchDiameterTolerances {
        range: 1,
        pitch: 0.2,
        external: [Some(25), Some(32), Some(40), Some(50), None, None, None],
        internal: [Some(42), None, None, None, None],
    },
    PitchDiameterTolerances {
        range: 1,
        pitch: 0.25,
        external: [Some(28), Some(36), Some(45), Some(56), None, None, None],
        internal: [Some(48), Some(60), None, None, None],
    },
    PitchDiameterTolerances {
        range: 1,
        pitch: 0.35,
        external: [Some(32), Some(40), Some(50), Some(63), Some(80), None, None],
        internal: [Some(53), Some(67), Some(85), None, None],
    },
    PitchDiameterTolerances {
        range: 1,
        pitch: 0.4,
        external: [Some(34), Some(42), Some(53), Some(67), Some(85), None, None],
        internal: [Some(56), Some(71), Some(90), None, None],
    },
    PitchDiameterTolerances {
        range: 1,
        pitch: 0.45,
        external: [Some(36), Some(45), Some(56), Some(71), Some(90), None, None],
        internal: [Some(60), Some(75), Some(95), None, None],
    },
    PitchDiameterTolerances {
        range: 2,
        pitch: 0.35,
        external: [Some(34), Some(42), Some(53), Some(67), Some(85), None, None],
        internal: [Some(56), Some(71), Some(90), None, None],
    },
    PitchDiameterTolerances {
        range: 2,
        pitch: 0.5,
        external: [Some(38), Some(48), Some(60), Some(75), Some(95), None, None],
        internal: [Some(63), Some(80), Some(100), Some(125), None],
    },
    PitchDiameterTolerances {
        range: 2,
        pitch: 0.6,
        external: [
            Some(42),
            Some(53),
            Some(67),
            Some(85),
            Some(106),
            None,
            None,
        ],
        internal: [Some(71), Some(90), Some(112), Some(140), None],
    },
    PitchDiameterTolerances {
        range: 2,
        pitch: 0.7,
        external: [
            Some(45),
            Some(56),
            Some(71),
            Some(90),
            Some(112),
            None,
            None,
        ],
        internal: [Some(75), Some(95), Some(118), Some(150), None],
    },
    PitchDiameterTolerances {
        range: 2,
        pitch: 0.75,
        external: [
            Some(45),
            Some(56),
            Some(71),
            Some(90),
            Some(112),
            None,
            None,
        ],
        internal: [Some(75), Some(95), Some(118), Some(150), None],
    },
    PitchDiameterTolerances {
        range: 2,
        pitch: 0.8,
        external: [
            Some(48),
            Some(60),
            Some(75),
            Some(95),
            Some(118),
            Some(150),
            Some(190),
        ],
        internal: [Some(80), Some(100), Some(125), Some(160), Some(200)],
    },
    PitchDiameterTolerances {
        range: 3,
        pitch: 0.75,
        external: [
            Some(50),
            Some(63),
            Some(80),
            Some(100),
            Some(125),
            None,
            None,
        ],
        internal: [Some(85), Some(106), Some(132), Some(170), None],
    },
    PitchDiameterTolerances {
        range: 3,
        pitch: 1.0,
        external: [
            Some(56),
            Some(71),
            Some(90),
            Some(112),
            Some(140),
            Some(180),
            Some(224),
        ],
        internal: [Some(95), Some(118), Some(150), Some(190), Some(236)],
    },
    PitchDiameterTolerances {
        range: 3,
        pitch: 1.25,
        external: [
            Some(60),
            Some(75),
            Some(95),
            Some(118),
            Some(150),
            Some(190),
            Some(236),
        ],
        internal: [Some(100), Some(125), Some(160), Some(200), Some(250)],
    },
    PitchDiameterTolerances {
        range: 3,
        pitch: 1.5,
        external: [
            Some(67),
            Some(85),
            Some(106),
            Some(132),
            Some(170),
            Some(212),
            Some(265),
        ],
        internal: [Some(112), Some(140), Some(180), Some(224), Some(280)],
    },
    PitchDiameterTolerances {
        range: 4,
        pitch: 1.0,
        external: [
            Some(60),
            Some(75),
            Some(95),
            Some(118),
            Some(150),
            Some(190),
            Some(236),
        ],
        internal: [Some(100), Some(125), Some(160), Some(200), Some(250)],
    },
    PitchDiameterTolerances {
        range: 4,
        pitch: 1.25,
        external: [
            Some(67),
            Some(85),
            Some(106),
            Some(132),
            Some(170),
            Some(212),
            Some(265),
        ],
        internal: [Some(112), Some(140), Some(180), Some(224), Some(280)],
    },
    PitchDiameterTolerances {
        range: 4,
        pitch: 1.5,
        external: [
            Some(71),
            Some(90),
            Some(112),
            Some(140),
            Some(180),
            Some(224),
            Some(280),
        ],
        internal: [Some(118), Some(150), Some(190), Some(236), Some(300)],
    },
    PitchDiameterTolerances {
        range: 4,
        pitch: 1.75,
        external: [
            Some(75),
            Some(95),
            Some(118),
            Some(150),
            Some(190),
            Some(236),
            Some(300),
        ],
        internal: [Some(125), Some(160), Some(200), Some(250), Some(315)],
    },
    PitchDiameterTolerances {
        range: 4,
        pitch: 2.0,
        external: [
            Some(80),
            Some(100),
            Some(125),
            Some(160),
            Some(200),
            Some(250),
            Some(315),
        ],
        internal: [Some(132), Some(170), Some(212), Some(265), Some(335)],
    },
    PitchDiameterTolerances {
        range: 4,
        pitch: 2.5,
        external: [
            Some(85),
            Some(106),
            Some(132),
            Some(170),
            Some(212),
            Some(265),
            Some(335),
        ],
        internal: [Some(140), Some(180), Some(224), Some(280), Some(355)],
    },
    PitchDiameterTolerances {
        range: 5,
        pitch: 1.0,
        external: [
            Some(63),
            Some(80),
            Some(100),
            Some(125),
            Some(160),
            Some(200),
            Some(250),
        ],
        internal: [Some(106), Some(132), Some(170), Some(212), None],
    },
    PitchDiameterTolerances {
        range: 5,
        pitch: 1.5,
        external: [
            Some(75),
            Some(95),
            Some(118),
            Some(150),
            Some(190),
            Some(236),
            Some(300),
        ],
        internal: [Some(125), Some(160), Some(200), Some(250), Some(315)],
    },
    PitchDiameterTolerances {
        range: 5,
        pitch: 2.0,
        external: [
            Some(85),
            Some(106),
            Some(132),
            Some(170),
            Some(212),
            Some(265),
            Some(335),
        ],
        internal: [Some(140), Some(180), Some(224), Some(280), Some(355)],
    },
    PitchDiameterTolerances {
        range: 5,
        pitch: 3.0,
        external: [
            Some(100),
            Some(125),
            Some(160),
            Some(200),
            Some(250),
            Some(315),
            Some(400),
        ],
        internal: [Some(170), Some(212), Some(265), Some(335), Some(425)],
    },
    PitchDiameterTolerances {
        range: 5,
        pitch: 3.5,
        external: [
            Some(106),
            Some(132),
            Some(170),
            Some(212),
            Some(265),
            Some(335),
            Some(425),
        ],
        internal: [Some(180), Some(224), Some(280), Some(355), Some(450)],
    },
    PitchDiameterTolerances {
        range: 5,
        pitch: 4.0,
        external: [
            Some(112),
            Some(140),
            Some(180),
            Some(224),
            Some(280),
            Some(355),
            Some(450),
        ],
        internal: [Some(190), Some(236), Some(300), Some(375), Some(475)],
    },
    PitchDiameterTolerances {
        range: 5,
        pitch: 4.5,
        external: [
            Some(118),
            Some(150),
            Some(190),
            Some(236),
            Some(300),
            Some(375),
            Some(475),
        ],
        internal: [Some(200), Some(250), Some(315), Some(400), Some(500)],
    },
    PitchDiameterTolerances {
        range: 6,
        pitch: 1.5,
        external: [
            Some(80),
            Some(100),
            Some(125),
            Some(160),
            Some(200),
            Some(250),
            Some(315),
        ],
        internal: [Some(132), Some(170), Some(212), Some(265), Some(335)],
    },
    PitchDiameterTolerances {
        range: 6,
        pitch: 2.0,
        external: [
            Some(90),
            Some(112),
            Some(140),
            Some(180),
            Some(224),
            Some(280),
            Some(355),
        ],
        internal: [Some(150), Some(190), Some(236), Some(300), Some(375)],
    },
    PitchDiameterTolerances {
        range: 6,
        pitch: 3.0,
        external: [
            Some(106),
            Some(132),
            Some(170),
            Some(212),
            Some(265),
            Some(335),
            Some(425),
        ],
        internal: [Some(180), Some(224), Some(280), Some(355), Some(450)],
    },
    PitchDiameterTolerances {
        range: 6,
        pitch: 4.0,
        external: [
            Some(118),
            Some(150),
            Some(190),
            Some(236),
            Some(300),
            Some(375),
            Some(475),
        ],
        internal: [Some(200), Some(250), Some(315), Some(400), Some(500)],
    },
    PitchDiameterTolerances {
        range: 6,
        pitch: 5.0,
        external: [
            Some(125),
            Some(160),
            Some(200),
            Some(250),
            Some(315),
            Some(400),
            Some(500),
        ],
        internal: [Some(212), Some(265), Some(335), Some(425), Some(530)],
    },
    PitchDiameterTolerances {
        range: 6,
        pitch: 5.5,
        external: [
            Some(132),
            Some(170),
            Some(212),
            Some(265),
            Some(335),
            Some(425),
            Some(530),
        ],
        internal: [Some(224), Some(280), Some(355), Some(450), Some(560)],
    },
    PitchDiameterTolerances {
        range: 6,
        pitch: 6.0,
        external: [
            Some(140),
            Some(180),
            Some(224),
            Some(280),
            Some(355),
            Some(450),
            Some(560),
        ],
        internal: [Some(236), Some(300), Some(375), Some(475), Some(600)],
    },
    PitchDiameterTolerances {
        range: 7,
        pitch: 2.0,
        external: [
            Some(95),
            Some(118),
            Some(150),
            Some(190),
            Some(236),
            Some(300),
            Some(375),
        ],
        internal: [Some(160), Some(200), Some(250), Some(315), Some(400)],
    },
    PitchDiameterTolerances {
        range: 7,
        pitch: 3.0,
        external: [
            Some(112),
            Some(140),
            Some(180),
            Some(224),
            Some(280),
            Some(355),
            Some(450),
        ],
        internal: [Some(190), Some(236), Some(300), Some(375), Some(475)],
    },
    PitchDiameterTolerances {
        range: 7,
        pitch: 4.0,
        external: [
            Some(125),
            Some(160),
            Some(200),
            Some(250),
            Some(315),
            Some(400),
            Some(500),
        ],
        internal: [Some(212), Some(265), Some(335), Some(425), Some(530)],
    },
    PitchDiameterTolerances {
        range: 7,
        pitch: 6.0,
        external: [
            Some(150),
            Some(190),
            Some(236),
            Some(300),
            Some(375),
            Some(475),
            Some(600),
        ],
        internal: [Some(250), Some(315), Some(400), Some(500), Some(630)],
    },
    PitchDiameterTolerances {
        range: 7,
        pitch: 8.0,
        external: [
            Some(170),
            Some(212),
            Some(265),
            Some(335),
            Some(425),
            Some(530),
            Some(670),
        ],
        internal: [Some(280), Some(355), Some(450), Some(560), Some(710)],
    },
    PitchDiameterTolerances {
        range: 8,
        pitch: 3.0,
        external: [
            Some(125),
            Some(160),
            Some(200),
            Some(250),
            Some(315),
            Some(400),
            Some(500),
        ],
        internal: [Some(212), Some(265), Some(335), Some(425), Some(530)],
    },
    PitchDiameterTolerances {
        range: 8,
        pitch: 4.0,
        external: [
            Some(140),
            Some(180),
            Some(224),
            Some(280),
            Some(355),
            Some(450),
            Some(560),
        ],
        internal: [Some(236), Some(300), Some(375), Some(475), Some(600)],
    },
    PitchDiameterTolerances {
        range: 8,
        pitch: 6.0,
        external: [
            Some(160),
            Some(200),
            Some(250),
            Some(315),
            Some(400),
            Some(500),
            Some(630),
        ],
        internal: [Some(265), Some(335), Some(425), Some(530), Some(670)],
    },
    PitchDiameterTolerances {
        range: 8,
        pitch: 8.0,
        external: [
            Some(180),
            Some(224),
            Some(280),
            Some(355),
            Some(450),
            Some(560),
            Some(710),
        ],
        internal: [Some(300), Some(375), Some(475), Some(600), Some(750)],
    },
];
