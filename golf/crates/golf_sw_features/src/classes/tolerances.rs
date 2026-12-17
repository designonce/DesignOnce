/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Drawing tolerances and line widths. The offsets and limits here are display defaults,
//! separate from the tolerances of the part's individual dimensions.

use crate::archive::Pointer;
use crate::archive::list_u16;
use crate::classes::StyleFont;
use crate::classes::sw_class;

sw_class! {
    /// A nominal value and its display precision.
    pub struct Tolerance {
        /// The nominal value.
        value: f64,
        /// The precision.
        decimals: u32,
    }
}

sw_class! {
    /// Two bounds and their display options.
    pub struct Limits {
        /// The upper and lower bounds.
        bounds: [f64; 2],
        /// The options for the bounds.
        options: [u32; 3],
    }
}

sw_class! {
    /// The settings after the last annotation font.
    pub struct Tolerances {
        /// The first switches and options.
        flags: [u32; 4],
        /// Two more switches.
        switches: [u8; 2],
        /// The remaining settings.
        options: [u32; 4],
        /// A default value and precision.
        default: Tolerance,
        /// Another precision.
        precision: u32,
        /// Six values and their precisions.
        values: [Tolerance; 6],
        /// The precision of the next pair.
        decimals: u32,
        /// Two additional values.
        pair: [Tolerance; 2],
        /// Two settings before the bounds.
        choices: [u32; 2],
        /// Four sets of upper and lower bounds.
        limits: [Limits; 4],
        /// Settings before the next pairs of values.
        settings: [u32; 4],
        /// Two limits.
        first: [f64; 2],
        /// Two settings.
        modes: [u32; 2],
        /// Another pair of limits.
        second: [f64; 2],
        /// More settings.
        details: [u32; 4],
        /// The third pair of limits.
        third: [f64; 2],
        /// The precision and mode settings.
        state: [u32; 19],
        /// Five default values.
        defaults: [f64; 5],
        /// Two options before the next four pairs of bounds.
        before: [u32; 2],
        /// Four sets of bounds and their settings.
        other: [BoundSettings; 4],
        /// Fifteen display options.
        display: [u32; 15],
        /// Two pairs of angular limits.
        angles: [f64; 4],
        /// Ten display options.
        angle_options: [u32; 10],
        /// Two more pairs of angular limits.
        more_angles: [f64; 4],
        /// The settings before the line widths.
        line_options: [u32; 15],
        /// Eight line widths, in metres.
        line_widths: [f32; 8],
        /// An additional value.
        value: f64 => since(7000),
        /// Five words and a short.
        extra: [u32; 5] => since(8000),
        /// The short after the five words.
        kind: u16 => since(8000),
        /// Two further words.
        mode: [u32; 2] => since(9000),
        /// Seven further values.
        sizes: [f64; 7] => since(9000),
        /// Eight settings before the fonts.
        text: [u32; 8] => since(9000),
        /// Two further fonts.
        fonts: [StyleFont; 2] => since(9000),
        /// Three additional words.
        names: [u32; 3] => since(10000),
        /// Plate and sheet naming rules.
        sheet: SheetNames => since(11000),
        /// Two more words.
        sheet_options: [u32; 2] => since(12000),
        /// A word before the three additional names.
        option: u32 => since(14000),
        /// Three additional names.
        labels: [String; 3] => since(14000),
        /// Length parameters before the environment folder.
        parameters: Vec<Pointer> = list_u16,
    }
}

sw_class! {
    /// Upper and lower bounds with an extra option.
    pub struct BoundSettings : Limits as limits {
        /// A fourth option.
        mode: u32,
    }
}

sw_class! {
    /// The parts of a plate or sheet name.
    pub struct SheetNames {
        /// A word before the name.
        mode: u32,
        /// Plate prefix, suffix and two separators.
        parts: [String; 4],
        /// The name options.
        options: [u32; 4],
        /// The sheet label.
        sheet: String,
        /// Sheet options.
        flags: u32,
    }
}
