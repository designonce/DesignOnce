/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The part's unit table and the formats for individual quantities.

use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::archive::list_u16;
use crate::classes::sw_class;

sw_class! {
    /// The display units of a document.
    pub struct UnitsTable = "moUnitsTable_c" {
        /// A format for each quantity.
        units: Vec<Pointer> = list_u16,
    }
}

sw_class! {
    /// Formatting options common to the unit classes.
    pub struct UserUnits = "moNumberUserUnits_c" {
        /// The precision setting.
        decimals: u32 = decimals,
        /// The display mode.
        mode: u32,
        /// The increment.
        increment: f64,
        /// Two formatting options.
        options: [u32; 2],
        /// Angle in radians.
        angle: f64,
        /// The denominator for fractions.
        denominator: u32,
        /// Two flags.
        flags: [u32; 2],
        /// A third flag.
        extra: u32 => since(4400),
        /// A value for alternate units.
        alternate: f64 => since(8000),
        /// Options for alternate units.
        alternate_options: u32 => since(8000),
        /// The final short in the common format.
        setting: u16 => since(8000),
    }
}

sw_class! {
    /// Units with a selector after the common fields.
    pub struct AngleUnits = "moAngleUserUnits_c" : UserUnits as format {
        /// The unit selector.
        unit: u16,
    }
}

sw_class! {
    /// A length format can specify a second format.
    pub struct LengthUnits = "moLengthUserUnits_c" : UserUnits as format {
        /// The length unit selector.
        unit: u16,
        /// The second format, or null.
        secondary: Pointer,
    }
}

sw_class! {
    /// The format of a mass per unit volume.
    pub struct DensityUnits = "moDensityUnits_c" : UserUnits as format {
        /// Two unit selectors.
        units: [u16; 2],
        /// Whether a length format follows.
        has_length: u8,
        /// The length units for the volume.
        length: Pointer => when(has_length == 1),
        /// An extra selector and a word.
        selector: u16 => since(9000),
        /// The word after the selector.
        options: u32 => since(9000),
    }
}

sw_class! {
    /// The percentage format.
    pub struct PercentUnits = "moPercentUserUnits_c" : UserUnits as format {
        /// A word after the common format.
        options: u32,
    }
}

/// The largest precision in the part's unit table, in decimal places.
const MAX_DECIMALS: u32 = 8;

// A false old-class tag in a floating-point value must not consume the next feature.
fn decimals(r: &mut Reader<'_>) -> Result<u32, ReadError> {
    let offset = r.pos();
    match r.u32()? {
        n @ 0..=MAX_DECIMALS => Ok(n),
        _ => Err(ReadError::Value {
            offset,
            field: "decimal places",
        }),
    }
}

#[cfg(test)]
mod tests {
    use crate::archive::ClassTable;
    use crate::archive::Reader;
    use crate::classes::UnitsTable;
    use crate::classes::describe;

    #[test]
    fn secondary_length_units_take_an_index_before_the_next_quantity() {
        let mut map = ClassTable::new();
        map.set_class(1, "moLengthUserUnits_c");
        map.set_class(2, "moAngleUserUnits_c");
        let mut data = 2u16.to_le_bytes().to_vec();
        data.extend(0x8001u16.to_le_bytes());
        data.extend([0; 64]);
        data.extend(0x8001u16.to_le_bytes());
        data.extend([0; 66]);
        data.extend(0x8002u16.to_le_bytes());
        data.extend([0; 64]);
        let mut reader = Reader::new(&data, 0, 9000, map, describe);
        let table =
            UnitsTable::read(&mut reader).expect("two quantities with one secondary format");
        assert_eq!(table.units.len(), 2);
        assert_eq!(reader.map().count(), 5);
        assert!(reader.at_end());
    }
}
