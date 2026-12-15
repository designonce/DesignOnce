/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_threads::Bounds;
use golf_threads::Designation;
use golf_threads::Hand;
use golf_threads::Series;
use golf_threads::Side;
use golf_threads::Spec;
use golf_threads::Taper;

/// What a thread of helicoid faces measures, in mm and radians. The diameters are at the end of
/// the thread where they are least.
pub(super) struct Measured {
    pub side: Side,
    pub hand: Hand,
    pub starts: u32,
    pub pitch: f64,
    pub flank_angle: f64,
    /// How far the flank angle may be from a form's and be that form.
    pub angle_tolerance: f64,
    /// How much the diameters grow for each mm along the axis.
    pub taper: f64,
    pub length: f64,
    pub major: f64,
    pub minor: f64,
    pub pitch_diameter: Option<f64>,
    /// The largest of the thread's faces' tolerances.
    pub tolerance: f64,
}

impl Measured {
    /// The listed thread that agrees with this one, with its starts and hand; of several, the one
    /// whose crest diameter is nearest, then the first in the order of [`Series::ALL`].
    pub fn designation(&self) -> Option<Designation> {
        let (_, found) = Series::ALL
            .into_iter()
            .flat_map(Designation::listed)
            .filter_map(|listed| Some((self.miss(listed)?, listed)))
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let spec = Spec::from(found).with_starts(self.starts).ok()?;
        match self.hand {
            Hand::Right => spec,
            Hand::Left => spec.left_handed(),
        }
        .designation()
    }

    /// How far the crest diameter is from the listed thread's, where the thread agrees with it:
    /// its side, form and pitch, its taper, and its crest and pitch diameters.
    ///
    /// A parallel thread's diameters agree within the basic size and the limits of the default
    /// class (6h and 6H, 2A and 2B, or B), or with the basic size where golf has no limits for it.
    /// A taper thread's agree at its gauge plane within one turn's change of diameter, as ISO 7-1
    /// and ASME B1.20.1 allow the gauge plane to move about a turn either way.
    fn miss(&self, listed: Designation) -> Option<f64> {
        if listed.side().is_some_and(|side| side != self.side) {
            return None;
        }
        let spec = Spec::from(listed);
        let tolerance = self.tolerance;
        // Over its length, a helix of another pitch moves along the axis by the difference for
        // each turn, and a cone of another taper moves out by it for each mm.
        let length = self.length.max(self.pitch);
        let turns = length / self.pitch;
        if (spec.pitch() - self.pitch).abs() * turns > tolerance
            || (spec.form().flank_angle().to_radians() - self.flank_angle).abs()
                > self.angle_tolerance
        {
            return None;
        }
        let basic = spec.diameters(self.side);
        let (crest, basic_crest) = match self.side {
            Side::External => (self.major, basic.major),
            Side::Internal => (self.minor, basic.minor),
        };
        let pitch_diameter = self.pitch_diameter;
        match spec.taper() {
            None => {
                if self.taper * length > tolerance {
                    return None;
                }
                let fits = match spec.limits(self.side) {
                    Some(limits) => {
                        let crest_limits = match self.side {
                            Side::External => limits.major,
                            Side::Internal => limits.minor,
                        };
                        within(crest_limits, basic_crest, crest, tolerance)
                            && pitch_diameter
                                .is_none_or(|d| within(limits.pitch, basic.pitch, d, tolerance))
                    }
                    None => {
                        (crest - basic_crest).abs() <= tolerance
                            && pitch_diameter.is_none_or(|d| (d - basic.pitch).abs() <= tolerance)
                    }
                };
                fits.then(|| (crest - basic_crest).abs())
            }
            Some(taper) => {
                if (self.taper - Taper::RATE).abs() * length > tolerance {
                    return None;
                }
                // An external thread's gauge plane is the gauge length from its small end, an
                // internal thread's at its open end, its large end.
                let gauge = match self.side {
                    Side::External => taper.gauge_length,
                    Side::Internal => self.length,
                };
                let grown = self.taper * gauge;
                let allowance = Taper::RATE * spec.pitch() + tolerance;
                let miss = (crest + grown - basic_crest).abs();
                (miss <= allowance
                    && pitch_diameter.is_none_or(|d| (d + grown - basic.pitch).abs() <= allowance))
                .then_some(miss)
            }
        }
    }
}

/// Whether `diameter` is between the basic size and the class's limits, or within them, give or
/// take `tolerance`.
fn within(limits: Bounds, basic: f64, diameter: f64, tolerance: f64) -> bool {
    let low = limits.min.map_or(basic, |min| min.min(basic));
    let high = limits.max.map_or(basic, |max| max.max(basic));
    low - tolerance <= diameter && diameter <= high + tolerance
}
