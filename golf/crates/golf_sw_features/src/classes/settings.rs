/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The part's display settings, saved bounds and material.

use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::archive::list_u16;
use crate::classes::sw_class;

sw_class! {
    /// Settings after the part's unit component.
    pub struct PartSettings {
        /// The number of additional appearances.
        appearances: u32,
        /// Display settings when the table is empty.
        display: DisplaySettings => when(appearances == 0),
    }
}

sw_class! {
    /// The fields after the appearance table.
    pub struct DisplaySettings {
        /// A word after the appearances.
        flags: u32,
        /// A byte before the curvature pointer.
        option: u8,
        /// The curvature scale, or null.
        curvature: Pointer,
        /// The reference plane display settings.
        plane: Pointer,
        /// Whether the document includes its bounds.
        has_bounds: u8,
        /// Centre, upper corner, lower corner and radius, in metres.
        bounds: [f64; 10] => when(has_bounds == 1),
        /// The first display setting.
        display: u32,
        /// The number of additional appearance records.
        appearances: u32,
        /// Settings for a part without those records.
        material: MaterialSettings => when(appearances == 0),
    }
}

sw_class! {
    /// Material, hatch and model data.
    pub struct MaterialSettings {
        /// Four words before the scale.
        options: [u32; 4],
        /// The scale, usually 1000.
        scale: f64,
        /// A tolerance in metres.
        tolerance: f64,
        /// The reference table version.
        version: u32 => since(5000),
        /// The number of named references.
        references: u16 => since(5000),
        /// The rest of a part without named references.
        defaults: MaterialDefaults => when(references.unwrap_or_default() == 0),
    }
}

sw_class! {
    /// Settings for the empty reference table.
    pub struct MaterialDefaults {
        /// The empty table's two sentinels.
        markers: [u32; 2] = markers => since(5000),
        /// Two display settings.
        display: [u32; 2],
        /// A third display setting.
        extra: u32 => since(7000),
        /// Additional words before the list of notes.
        option: u32 => since(10000),
        /// Two more settings.
        settings: [u32; 2] => since(11000),
        /// Display flag notes.
        notes: Vec<Pointer> = list_u16 => since(9000),
        /// The words after the notes.
        state: [u32; 14] => since(9000),
        /// An additional word.
        mode: u32 => since(13000),
        /// An id, often 101.
        id: u32 => since(12000),
        /// A short before the hatch.
        end: u16 => since(12000),
        /// The crosshatch.
        hatch: Pointer,
        /// The material and its density.
        material: Pointer,
        /// Model data.
        model: Pointer,
    }
}

fn markers(r: &mut Reader<'_>) -> Result<[u32; 2], ReadError> {
    let offset = r.pos();
    match [r.u32()?, r.u32()?] {
        pair @ [0xaaaa_aaaa, 0xbbbb_bbbb] => Ok(pair),
        _ => Err(ReadError::Value {
            offset,
            field: "reference table",
        }),
    }
}

sw_class! {
    /// The colour scale for curvature display.
    pub struct Curvature = "gcCurvatureObject_c" {
        /// Five levels of curvature.
        levels: [f64; 5],
        /// A Windows FILETIME.
        time: u64,
    }
}

sw_class! {
    /// Reference plane display settings.
    pub struct TransRefPlane = "moTransRefPlaneData_c" {
        /// Two switches.
        flags: [u32; 2],
        /// Two colours in COLORREF order.
        colours: [u32; 2],
        /// The transparency percentage.
        transparency: u32,
        /// A final setting.
        mode: u32,
    }
}

sw_class! {
    /// A crosshatch pattern, for example ANSI31.
    pub struct Hatch = "gcXhatch_c" {
        /// The pattern name.
        name: String,
        /// The rotation angle.
        angle: f64,
        /// The scale.
        scale: f64,
        /// A third value.
        offset: f64,
        /// Hatch flags.
        flags: u32,
        /// Three additional settings.
        extra: [u32; 3] => since(11000),
    }
}

sw_class! {
    /// The part material.
    pub struct Material = "moMaterial_c" {
        /// The density parameter.
        density: Pointer,
    }
}

sw_class! {
    /// The part's material density.
    pub struct DensityParameter = "moDensityParameter_c" {
        /// The parameter name.
        name: Pointer,
        /// The seven bytes before the flags.
        pad: [u8; 7],
        /// Parameter flags.
        flags: u8,
        /// The parameter id.
        id: i32,
        /// A word after the id.
        state: u32 => since(6000),
        /// A second name.
        label: String => since(10000),
        /// A short before the density.
        mode: u16,
        /// Density in kilograms per cubic metre.
        density: f64,
        /// A final byte.
        last: u8,
    }
}

sw_class! {
    /// The part's model data, up to any additional appearances.
    pub struct ModelData = "uoModelData_c" {
        /// A short and a word.
        flags: u16,
        /// The word before the count.
        state: u32,
        /// The number of additional appearances.
        appearances: u32,
        /// Settings when the table is empty.
        defaults: ModelDefaults => when(appearances == 0),
    }
}

sw_class! {
    /// The settings after an empty appearance table.
    pub struct ModelDefaults {
        /// Two words.
        options: [u32; 2],
        /// A third word.
        extra: u32 => since(4400),
        /// Two additional words.
        settings: [u32; 2] => since(4700),
        /// The last word.
        last: u32 => since(11000),
    }
}

#[cfg(test)]
mod tests {
    use super::MaterialSettings;
    use crate::archive::ClassTable;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn named_references_stop_before_the_first_name() {
        let mut bytes = vec![0; 36];
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend([0xff, 0xfe, 0xff, 0]);
        let mut r = Reader::new(&bytes, 0, 9000, ClassTable::new(), describe);
        let settings = MaterialSettings::read(&mut r).expect("settings");
        assert_eq!(settings.references, Some(1));
        assert!(settings.defaults.is_none());
        assert_eq!(r.text().expect("first name"), "");
    }
}
