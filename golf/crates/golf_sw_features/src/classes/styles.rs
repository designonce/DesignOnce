/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The drawing standard embedded in a part. The dimension styles write a length format
//! inline. Its secondary format is a real archive pointer and takes a map entry.

use crate::archive::ArchiveRead;
use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::archive::list_u16;
use crate::classes::AngleUnits;
use crate::classes::LengthUnits;
use crate::classes::annotations::Annotations;
use crate::classes::body::list_u32;
use crate::classes::sw_class;
use crate::classes::tolerances::Tolerances;

sw_class! {
    /// The part's equations.
    pub struct RelationManager = "moRelMgr_c" {
        /// Relations in document order.
        relations: Vec<Pointer> = list_u16,
        /// The short after the relations.
        flags: u16,
    }
}

pub(super) fn styles(
    r: &mut Reader<'_>,
    relations: &Pointer,
) -> Result<Option<Box<DrawingStandard>>, ReadError> {
    if !matches!(relations, Pointer::New { class, .. } if r.map().class_name(*class) == Some(RelationManager::CLASS))
        || r.version() >= 15000
    {
        return Ok(None);
    }
    DrawingStandard::read(r).map(Box::new).map(Some)
}

sw_class! {
    /// The drawing standard and its dimension formats.
    pub struct DrawingStandard {
        /// The first name, usually empty.
        name: String,
        /// The settings before the standard's name.
        flags: [u32; 5],
        /// The format of the last setting changed twice.
        old: u32 => before(5000),
        /// A short in the intermediate format.
        short: u16 => versions(5000, 10000),
        /// A word in later documents.
        option: u32 => since(10000),
        /// Two additional words.
        extra: [u32; 2] => since(14000),
        /// The standard's name, such as ISO-MODIFIED.
        standard: String,
        /// A length in metres.
        length: f64,
        /// Two shorts and a byte.
        mode: [u16; 2],
        /// The byte between the mode and the index.
        kind: u8,
        /// An index.
        index: u32,
        /// A second length.
        size: f64,
        /// Two switches.
        switches: [u16; 2],
        /// A byte before the two sets of sizes.
        state: u8,
        /// A word before the first index.
        before_sizes: u32,
        /// Two sets of three choices and corresponding sizes.
        sizes: [StandardSizes; 2],
        /// The first word after the sizes.
        setting: u32,
        /// Two extra values.
        values: [f64; 2] => since(10000),
        /// Five words and another byte.
        display: [u32; 5],
        /// Four additional options.
        options: [u32; 4] => since(5000),
        /// A byte before the final four settings.
        mark: u8,
        /// The final four settings.
        settings: [u32; 4],
        /// The short after the four settings.
        last: u16,
        /// Three more words.
        details: [u32; 3] => since(6000),
        /// A length.
        spacing: f64 => since(6000),
        /// A word after the length.
        end: u32 => since(6000),
        /// The names and symbols of units.
        symbols: UnitSymbols => since(7000),
        /// Default font.
        font: StyleFont,
        /// The word before the dimension values.
        option_word: u32,
        /// Lengths and an angle.
        dimensions: [f64; 11],
        /// Options for the dimensions.
        dimension_options: [u32; 11],
        /// Three additional values.
        factors: [f64; 3],
        /// Words before the first style.
        style_flags: [u32; 4],
        /// Another word before the first style.
        style_extra: u32 => since(6000),
        /// The last word before the first style.
        style_setting: u32 => since(8000),
        /// The dimension styles in their saved order.
        styles: Vec<DimensionStyle> = dimension_styles,
        /// Annotation and table styles.
        annotations: Annotations,
        /// Default tolerances and line widths.
        tolerances: Tolerances,
    }
}

sw_class! {
    /// A group of sizes in the standard.
    pub struct StandardSizes {
        /// The three indices.
        indices: [u32; 3],
        /// The corresponding sizes.
        sizes: [f64; 3],
    }
}

sw_class! {
    /// Unit symbols and their options.
    pub struct UnitSymbols {
        /// Text before the unit symbols.
        name: String,
        /// A word between the strings.
        flags: u32,
        /// The second name.
        second: String,
        /// Options before the count.
        options: [u32; 2],
        /// Seven additional options.
        extra: [u32; 7] => since(8000),
        /// Three additional options.
        settings: [u32; 3] => since(10000),
        /// A final word.
        mode: u32 => since(12000),
        /// The unit symbols, for example m, mm and cm.
        labels: Vec<String> = list_u32,
        /// Settings after the symbols.
        state: [u32; 28] => since(9000),
    }
}

sw_class! {
    /// A saved font face and its format.
    pub struct StyleFont {
        /// The font face.
        face: String,
        /// The height in metres, or -1.
        height: f64,
        /// Four formatting options.
        options: [u32; 4],
        /// Five size, scale and spacing values.
        values: [f64; 5],
    }
}

sw_class! {
    /// The fields shared by each dimension style.
    pub struct DimensionStyle {
        /// Sixteen words of style settings.
        settings: [u32; 16],
        /// The strings on either side of the value.
        affixes: [String; 2],
        /// Twelve settings and a short.
        options: [u32; 12],
        /// The short after the options.
        flags: u16,
        /// Three words before the formats.
        state: [u32; 3],
        /// The inline format and its secondary units.
        length: LengthUnits,
        /// Angle format.
        angle: AngleUnits,
        /// Dimension text.
        font: StyleFont,
        /// The line style, such as Visible.
        line: String,
        /// Two additional words.
        line_options: [u32; 2] => since(7000),
        /// Second line style.
        second: String => since(7000),
    }
}

/// The individual style types add different options before the common settings.
fn dimension_styles(r: &mut Reader<'_>) -> Result<Vec<DimensionStyle>, ReadError> {
    let version = r.version();
    let common = usize::from(version >= 7000) + 2 * usize::from(version >= 8000);
    let mut styles = Vec::new();
    let mut style = |extra: usize| {
        for _ in 0..extra {
            u32::read(r)?;
        }
        styles.push(DimensionStyle::read(r)?);
        Ok::<(), ReadError>(())
    };
    style(0)?;
    style(common + 1 + usize::from(version >= 9000))?;
    style(common + usize::from(version >= 11000))?;
    style(common)?;
    style(common + 1 + usize::from(version >= 6000))?;
    style(common + 1)?;
    style(common + 2 + 2 * usize::from(version >= 10000))?;
    style(common + 10)?;
    style(common + 2)?;
    if version >= 6000 {
        style(common + 5)?;
    }
    Ok(styles)
}
