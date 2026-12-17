/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Colours, materials and texture maps in a part's visual properties.

use crate::classes::sw_class;

sw_class! {
    /// The appearance of a part or one of its components.
    pub struct VisualProperties = "moVisualProperties_c" {
        /// The colour in Windows COLORREF order (red in the low byte).
        colour: u32,
        /// Two additional colour values.
        colours: [u32; 2],
        /// The first material name.
        name: String,
        /// The material name or a library, name and id separated by vertical bars.
        material: String,
        /// Six coefficients of the appearance.
        coefficients: [f64; 6],
        /// Whether a texture map follows.
        has_texture: u32,
        /// The texture map.
        texture: Texture => when(has_texture == 1),
        /// Five words before the short material name.
        flags: [u32; 5],
        /// The short material name.
        label: String,
        /// Whether a render material follows.
        has_render_material: u32,
        /// The render material and its maps.
        render_material: RenderMaterial => when(has_render_material == 1),
        /// An additional string.
        first: String => since(3100),
        /// Two words between the strings.
        options: [u32; 2] => since(3100),
        /// The second string.
        second: String => since(3100),
        /// Two words after the strings.
        state: [u32; 2] => since(4100),
        /// An index, often -1.
        index: i32 => since(6000),
        /// A word after the index.
        extra: u32 => since(10000),
        /// An additional word.
        mode: u32 => since(11000),
        /// The final word.
        last: u32 => since(17000),
    }
}

sw_class! {
    /// An image and its texture coordinates.
    pub struct Texture {
        /// Two scale factors and eleven more values.
        mapping: [f64; 13],
        /// The image path.
        path: String,
        /// Options after the path.
        options: u32,
        /// A short after the options.
        kind: u16,
        /// Two more scale factors.
        scale: [f64; 2] => since(3400),
        /// An additional word.
        extra: u32 => since(15000),
    }
}

sw_class! {
    /// A render material, such as `defaultplastic`.
    pub struct RenderMaterial {
        /// Three words before the name.
        flags: [u32; 3],
        /// The material name.
        name: String,
        /// A byte before the colour.
        kind: u8,
        /// The material colour in COLORREF order.
        colour: u32,
        /// Nine single-precision values.
        matrix: [f32; 9],
        /// Two words after the matrix.
        options: [u32; 2],
        /// Additional material values.
        values: [f32; 7] => since(4400),
        /// A word before the path.
        before_path: u32 => since(4700),
        /// The render material file.
        path: String => since(4700),
        /// A colour after the path.
        secondary_colour: u32 => since(4700),
        /// Two coefficients.
        factors: [f32; 2] => since(4700),
        /// An additional texture file.
        image: String => since(4700),
        /// The image scale.
        scale: [f32; 2] => since(4700),
        /// Four words before the second matrix.
        mapping: [u32; 4] => since(4700),
        /// Nine single-precision values.
        image_matrix: [f32; 9] => since(4700),
        /// Three values after the matrix.
        image_values: [f32; 3] => since(4700),
        /// Another coefficient.
        factor: f32 => since(6000),
        /// An additional file name.
        file: String => since(6000),
        /// A word after the file name.
        file_options: u32 => since(6000),
        /// Three additional strings.
        names: [String; 3] => since(14000),
        /// The settings after those strings.
        settings: [u32; 23] => since(14000),
        /// A string after the settings.
        label: String => since(14000),
        /// A word after the settings.
        state: u32 => since(6000),
        /// An additional word.
        extra: u32 => since(15000),
    }
}
