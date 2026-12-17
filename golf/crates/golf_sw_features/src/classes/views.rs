/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The environment folder, its lights and the part's standard views.

use crate::archive::Pointer;
use crate::classes::Feature;
use crate::classes::body::list_u32;
use crate::classes::sw_class;

sw_class! {
    /// An ambient light or the common fields of another light.
    pub struct Light = "moAmbientLight_c" : Feature as feature {
        /// A word before the intensities.
        kind: u32,
        /// Ambient, diffuse and specular intensities.
        intensity: [f64; 3],
        /// The light colour.
        colour: u32,
        /// Four light settings.
        settings: [u32; 4],
        /// The original light name.
        name: String,
        /// Three options.
        options: [u32; 3],
        /// A scale factor.
        scale: f64,
        /// A flag.
        flags: u32,
        /// A further coefficient.
        value: f64,
        /// A final word.
        state: u32,
    }
}

sw_class! {
    /// A directional light and its position.
    pub struct DirectionLight = "moDirectionLight_c" : Light as light {
        /// Position in model space.
        position: [f64; 3],
        /// A fourth value.
        extra: f64,
    }
}

sw_class! {
    /// The environment folder's lists and standard views.
    pub struct Views {
        /// A short before the list.
        flags: u16,
        /// A list of objects.
        objects: Pointer,
        /// A word before the standard views.
        state: u32 => since(8000),
        /// Normal To, Front, Back, Left, Right, Top, Bottom, Isometric, Trimetric and Dimetric.
        standard: [Pointer; 10],
        /// A byte after the views.
        mode: u8,
        /// Two settings, usually 50 and 108.
        settings: [u32; 2],
        /// Colours assigned to features.
        colours: Pointer,
        /// The sketch block manager.
        blocks: Pointer,
    }
}

sw_class! {
    /// A view in the part's coordinate system.
    pub struct View = "moView_c" {
        /// The localized view name.
        name: String,
        /// Whether the view has a rotation.
        rotated: u8,
        /// A row-major rotation matrix. Front omits the identity matrix.
        rotation: [[f64; 3]; 3] => when(rotated == 1),
        /// Translation and scale.
        transform: [f64; 4],
        /// A short between transforms.
        flags: u16,
        /// A second translation and scale.
        second: [f64; 4],
        /// Three bytes before the index.
        state: [u8; 3],
        /// An index, usually -1.
        index: i32,
        /// A value, usually -1.
        value: f64,
        /// View options.
        options: u32,
        /// The standard view number, 0 through 9.
        number: u32,
        /// Two additional words.
        extra: [u32; 2] => since(7000),
        /// Five additional words.
        settings: [u32; 5] => since(10000),
        /// An additional word.
        last: u32 => since(15000),
    }
}

sw_class! {
    /// The feature colour table.
    pub struct FeatureColours = "moFeatColorTab_c" {
        /// A word before the count.
        flags: u32,
        /// The number of colours.
        count: u16,
        /// Settings for the empty table.
        settings: [u32; 3] => when(count == 0),
    }
}

sw_class! {
    /// The sketch block manager and its annotation views.
    pub struct SketchBlockManager = "moSketchBlockMgr_c" : Feature as feature {
        /// The manager's GUID.
        guid: [u8; 16],
        /// A word before the pointer.
        state: u32,
        /// A reference back to this manager.
        manager: Pointer,
        /// The records before the annotation views.
        records: Vec<[u32; 6]> = list_u32,
        /// Settings after the table.
        options: u32,
        /// A list of annotation views.
        annotations: Pointer,
    }
}

#[cfg(test)]
mod tests {
    use super::View;
    use crate::archive::ClassTable;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn the_back_view_writes_its_rotation_before_the_transforms() {
        let mut bytes = vec![0xff, 0xfe, 0xff, 0, 1];
        for value in [-1_f64, 0., 0., 0., 1., 0., 0., 0., -1.] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 85]);
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend([0; 28]);
        let mut r = Reader::new(&bytes, 0, 10000, ClassTable::new(), describe);
        let view = View::read(&mut r).expect("back view");
        assert_eq!(view.number, 2);
        assert_eq!(view.rotation.expect("rotated")[2], [0., 0., -1.]);
        assert!(r.at_end());
    }
}
