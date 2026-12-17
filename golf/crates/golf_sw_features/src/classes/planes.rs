/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reference planes and the coordinate frames of the three default planes.

use crate::archive::Pointer;
use crate::classes::Feature;
use crate::classes::sw_class;

sw_class! {
    /// A reference plane feature.
    pub struct RefPlane = "moRefPlane_c" : Feature as feature {
        /// The first fields after the feature.
        state: [u32; 9],
        /// A short before the two groups of options.
        flags: u16,
        /// Two groups of five words.
        options: [[u32; 5]; 2],
        /// A short after the options.
        mark: u16,
        /// Eight words before the position.
        values: [u32; 8],
        /// An additional word.
        extra: u32 => since(7000),
        /// A position in metres.
        position: [f64; 3],
        /// Display flags.
        display: u32,
        /// A word after the flags.
        mode: u32,
        /// An additional short.
        setting: u16 => since(6000),
        /// The last word before the plane data.
        last: u32 => since(13000),
        /// The plane definition.
        data: Pointer,
    }
}

sw_class! {
    /// The definition of a default reference plane.
    pub struct DefaultRefPlnData = "moDefaultRefPlnData_c" {
        /// A point on the plane in metres.
        point: [f64; 3],
        /// The plane's unit normal in part coordinates.
        normal: [f64; 3],
        /// Whether the frame differs from the identity.
        rotated: u8,
        /// The axes of the frame when the plane is rotated.
        axes: [[f64; 3]; 3] => when(rotated == 1),
        /// Frame translation in metres.
        translation: [f64; 3],
        /// Frame scale.
        scale: f64,
        /// A byte before the extents.
        flags: u8,
        /// The two limits on each axis in the plane, in metres.
        extents: [[f64; 2]; 2],
        /// Three shorts before the two indices.
        options: [u16; 3],
        /// Two indices.
        indices: [i32; 2],
        /// A byte before the centre.
        mark: u8,
        /// The centre of the plane rectangle in metres.
        centre: [f64; 3],
        /// Two words after the centre.
        state: [u32; 2],
        /// An additional short.
        mode: u16 => since(7000),
        /// A short and a word in recent files.
        extra: u16 => since(12000),
        /// The last word in recent files.
        last: u32 => since(12000),
    }
}

#[cfg(test)]
mod tests {
    use super::DefaultRefPlnData;
    use crate::archive::ClassTable;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn rotation_adds_three_axes_before_the_translation() {
        let mut bytes = Vec::new();
        let x = [1.0_f64, 0., 0.];
        let y = [0., 1., 0.];
        let z = [0., 0., 1.];
        for (normal, axes) in [(z, None), (x, Some([y, z, x]))] {
            bytes.extend([0; 24]);
            bytes.extend(normal.into_iter().flat_map(f64::to_le_bytes));
            bytes.push(u8::from(axes.is_some()));
            if let Some(axes) = axes {
                bytes.extend(axes.into_iter().flatten().flat_map(f64::to_le_bytes));
            }
            bytes.extend([0; 24]);
            bytes.extend(1.0_f64.to_le_bytes());
            bytes.extend([0; 88]);
        }
        let mut r = Reader::new(&bytes, 0, 12000, ClassTable::new(), describe);
        let front = DefaultRefPlnData::read(&mut r).expect("front plane");
        let right = DefaultRefPlnData::read(&mut r).expect("right plane");
        assert_eq!((front.normal, front.axes), (z, None));
        assert_eq!((right.normal, right.axes), (x, Some([y, z, x])));
        assert_eq!(right.scale, 1.);
        assert!(r.at_end());
    }
}
