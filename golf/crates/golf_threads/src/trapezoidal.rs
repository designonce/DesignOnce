/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! ISO metric trapezoidal threads: the profile of ISO 2901, the sizes of ISO 2902 (DIN 103-2), and
//! the design dimensions of ISO 2904 (DIN 103-4).

use crate::Diameters;
use crate::Side;

#[derive(Clone, Copy, Debug)]
pub(crate) struct TrapezoidalSize {
    pub(crate) diameter: f64,
    pub(crate) pitch: f64,
}

/// The sizes, by diameter and then from the coarsest pitch.
pub(crate) const SIZES: &[TrapezoidalSize] = &[
    TrapezoidalSize {
        diameter: 8.0,
        pitch: 1.5,
    },
    TrapezoidalSize {
        diameter: 9.0,
        pitch: 2.0,
    },
    TrapezoidalSize {
        diameter: 9.0,
        pitch: 1.5,
    },
    TrapezoidalSize {
        diameter: 10.0,
        pitch: 2.0,
    },
    TrapezoidalSize {
        diameter: 10.0,
        pitch: 1.5,
    },
    TrapezoidalSize {
        diameter: 11.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 11.0,
        pitch: 2.0,
    },
    TrapezoidalSize {
        diameter: 12.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 12.0,
        pitch: 2.0,
    },
    TrapezoidalSize {
        diameter: 14.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 14.0,
        pitch: 2.0,
    },
    TrapezoidalSize {
        diameter: 16.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 16.0,
        pitch: 2.0,
    },
    TrapezoidalSize {
        diameter: 18.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 18.0,
        pitch: 2.0,
    },
    TrapezoidalSize {
        diameter: 20.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 20.0,
        pitch: 2.0,
    },
    TrapezoidalSize {
        diameter: 22.0,
        pitch: 5.0,
    },
    TrapezoidalSize {
        diameter: 22.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 24.0,
        pitch: 5.0,
    },
    TrapezoidalSize {
        diameter: 24.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 26.0,
        pitch: 5.0,
    },
    TrapezoidalSize {
        diameter: 26.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 28.0,
        pitch: 5.0,
    },
    TrapezoidalSize {
        diameter: 28.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 30.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 30.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 32.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 32.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 34.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 34.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 36.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 36.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 38.0,
        pitch: 7.0,
    },
    TrapezoidalSize {
        diameter: 38.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 40.0,
        pitch: 7.0,
    },
    TrapezoidalSize {
        diameter: 40.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 42.0,
        pitch: 7.0,
    },
    TrapezoidalSize {
        diameter: 42.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 44.0,
        pitch: 7.0,
    },
    TrapezoidalSize {
        diameter: 44.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 46.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 46.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 48.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 48.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 50.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 50.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 52.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 52.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 55.0,
        pitch: 9.0,
    },
    TrapezoidalSize {
        diameter: 55.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 60.0,
        pitch: 9.0,
    },
    TrapezoidalSize {
        diameter: 60.0,
        pitch: 3.0,
    },
    TrapezoidalSize {
        diameter: 65.0,
        pitch: 10.0,
    },
    TrapezoidalSize {
        diameter: 65.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 70.0,
        pitch: 10.0,
    },
    TrapezoidalSize {
        diameter: 70.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 75.0,
        pitch: 10.0,
    },
    TrapezoidalSize {
        diameter: 75.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 80.0,
        pitch: 10.0,
    },
    TrapezoidalSize {
        diameter: 80.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 85.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 85.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 90.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 90.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 95.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 95.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 100.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 100.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 105.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 105.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 110.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 110.0,
        pitch: 4.0,
    },
    TrapezoidalSize {
        diameter: 115.0,
        pitch: 14.0,
    },
    TrapezoidalSize {
        diameter: 115.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 120.0,
        pitch: 14.0,
    },
    TrapezoidalSize {
        diameter: 120.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 125.0,
        pitch: 14.0,
    },
    TrapezoidalSize {
        diameter: 125.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 130.0,
        pitch: 14.0,
    },
    TrapezoidalSize {
        diameter: 130.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 135.0,
        pitch: 14.0,
    },
    TrapezoidalSize {
        diameter: 135.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 140.0,
        pitch: 14.0,
    },
    TrapezoidalSize {
        diameter: 140.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 145.0,
        pitch: 14.0,
    },
    TrapezoidalSize {
        diameter: 145.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 150.0,
        pitch: 16.0,
    },
    TrapezoidalSize {
        diameter: 150.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 155.0,
        pitch: 16.0,
    },
    TrapezoidalSize {
        diameter: 155.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 160.0,
        pitch: 16.0,
    },
    TrapezoidalSize {
        diameter: 160.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 165.0,
        pitch: 16.0,
    },
    TrapezoidalSize {
        diameter: 165.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 170.0,
        pitch: 16.0,
    },
    TrapezoidalSize {
        diameter: 170.0,
        pitch: 6.0,
    },
    TrapezoidalSize {
        diameter: 175.0,
        pitch: 16.0,
    },
    TrapezoidalSize {
        diameter: 175.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 180.0,
        pitch: 18.0,
    },
    TrapezoidalSize {
        diameter: 180.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 185.0,
        pitch: 18.0,
    },
    TrapezoidalSize {
        diameter: 185.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 190.0,
        pitch: 18.0,
    },
    TrapezoidalSize {
        diameter: 190.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 195.0,
        pitch: 18.0,
    },
    TrapezoidalSize {
        diameter: 195.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 200.0,
        pitch: 18.0,
    },
    TrapezoidalSize {
        diameter: 200.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 210.0,
        pitch: 20.0,
    },
    TrapezoidalSize {
        diameter: 210.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 220.0,
        pitch: 20.0,
    },
    TrapezoidalSize {
        diameter: 220.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 230.0,
        pitch: 20.0,
    },
    TrapezoidalSize {
        diameter: 230.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 240.0,
        pitch: 22.0,
    },
    TrapezoidalSize {
        diameter: 240.0,
        pitch: 8.0,
    },
    TrapezoidalSize {
        diameter: 250.0,
        pitch: 22.0,
    },
    TrapezoidalSize {
        diameter: 250.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 260.0,
        pitch: 22.0,
    },
    TrapezoidalSize {
        diameter: 260.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 270.0,
        pitch: 24.0,
    },
    TrapezoidalSize {
        diameter: 270.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 280.0,
        pitch: 24.0,
    },
    TrapezoidalSize {
        diameter: 280.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 290.0,
        pitch: 24.0,
    },
    TrapezoidalSize {
        diameter: 290.0,
        pitch: 12.0,
    },
    TrapezoidalSize {
        diameter: 300.0,
        pitch: 24.0,
    },
    TrapezoidalSize {
        diameter: 300.0,
        pitch: 12.0,
    },
];

impl TrapezoidalSize {
    /// The clearance at the crest, ac, in millimetres (ISO 2904).
    fn clearance(&self) -> f64 {
        match self.pitch {
            pitch if pitch <= 1.5 => 0.15,
            pitch if pitch <= 5. => 0.25,
            pitch if pitch <= 12. => 0.5,
            _ => 1.,
        }
    }

    /// The design profile of one side, in millimetres: each side's root clears the other's crest
    /// by the crest clearance.
    pub(crate) fn diameters(&self, side: Side) -> Diameters {
        let pitch_diameter = self.diameter - 0.5 * self.pitch;
        match side {
            Side::External => Diameters {
                major: self.diameter,
                pitch: pitch_diameter,
                minor: self.diameter - self.pitch - 2. * self.clearance(),
            },
            Side::Internal => Diameters {
                major: self.diameter + 2. * self.clearance(),
                pitch: pitch_diameter,
                minor: self.diameter - self.pitch,
            },
        }
    }
}
