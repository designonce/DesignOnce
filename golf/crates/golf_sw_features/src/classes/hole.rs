/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The data block of a Hole Wizard feature.

use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::classes::body::list_u32;
use crate::classes::sw_class;

sw_class! {
    /// The block a Hole Wizard feature (`moHoleWzd_c`) writes after its sketches and cosmetic
    /// threads: the hole's standard, type, size and thread. It follows the selected bodies,
    /// marked faces, end condition and depth.
    pub struct HoleWizardData {
        /// 1 in every file seen.
        one: u32 = one,
        /// The names of the hole sketch's diameter and depth dimensions.
        dimension_names: [String; 2] = names,
        /// The hole type: 243 for a blind tapped hole, 254 for one through the part.
        hole_type: u32,
        /// The hole family: 0 plain, 1 counterbored, 2 countersunk, 3 tapped, 5 a simple hole.
        family: u32,
        /// 3 for the inch standards, 0 for the metric ones, in the files seen.
        standard_index: u32,
        /// The standard, such as `ANSI Metric`.
        standard: String,
        /// The fastener or hole type within the standard, such as `Tapped hole`.
        fastener: String,
        /// The size, such as `M4x0.7`.
        size: String,
        /// Five f64: for a tapped hole, the tap drill diameter at 1, the cosmetic thread option
        /// at 2 and the thread depth in metres at 3.
        values: [f64; 5] = finite,
        /// A string.
        unknown: String,
        /// u32 1 and u32 0 or 1.
        flags: [u32; 2],
        /// The description SolidWorks names the feature by, such as `M4x0.7 Tapped Hole`.
        description: String,
        /// The thread, such as `M4x0.7`.
        thread: String,
    }
}

/// The u32 1 before the block.
fn one(r: &mut Reader<'_>) -> Result<u32, ReadError> {
    let offset = r.pos();
    match r.u32()? {
        1 => Ok(1),
        _ => Err(ReadError::Value {
            offset,
            field: "one",
        }),
    }
}

/// Two non-empty strings.
fn names(r: &mut Reader<'_>) -> Result<[String; 2], ReadError> {
    let offset = r.pos();
    let names = [r.text()?, r.text()?];
    match names.iter().all(|n| !n.is_empty()) {
        true => Ok(names),
        false => Err(ReadError::Value {
            offset,
            field: "dimension_names",
        }),
    }
}

/// Five finite f64.
fn finite(r: &mut Reader<'_>) -> Result<[f64; 5], ReadError> {
    let offset = r.pos();
    let values = [r.f64()?, r.f64()?, r.f64()?, r.f64()?, r.f64()?];
    match values.iter().all(|v| v.is_finite()) {
        true => Ok(values),
        false => Err(ReadError::Value {
            offset,
            field: "values",
        }),
    }
}

sw_class! {
    /// The selection header just before the list of solid bodies.
    pub struct HoleScope {
        /// Three for a grouped selection.
        kind: u32,
        /// One when a list follows.
        selected: u32,
        /// The number of solid bodies.
        count: u16,
    }
}

sw_class! {
    /// The body identifiers after each solid body reference.
    pub struct BodyIds {
        /// One or more body ids.
        ids: Vec<u32> = list_u32,
        /// A feature id.
        feature: i32,
        /// Two more indices.
        indices: [i32; 2] => since(4700),
    }
}

sw_class! {
    /// The end condition that points to a single face.
    pub struct SingleFace = "moSingleFaceRef_w" {
        /// The component face.
        face: Pointer,
        /// The selection data.
        selection: FaceSelection,
    }
}

sw_class! {
    /// The selection data following a component face.
    pub struct FaceSelection {
        /// Five shorts after the face.
        flags: [u16; 5],
        /// The first id, 101 in the holes checked.
        id: i32,
        /// Three indices.
        indices: [i32; 3],
        /// Two more indices, -12345 when unset.
        unset: [i32; 2],
        /// A third index.
        extra: i32 => since(13000),
        /// One word before the version.
        state: u32,
        /// The document version of the reference.
        version: u32,
        /// Two additional words.
        options: [u32; 2] => since(9000),
        /// A third word.
        option: u32 => since(12000),
        /// Another index.
        index: i32 => since(17000),
        /// Bounds in the two parameters of the surface.
        bounds: [[f64; 2]; 2],
        /// Three words after the bounds.
        after: [u32; 3],
    }
}

sw_class! {
    /// The plane selection in an up-to-surface hole.
    pub struct PlaneSelection {
        /// A short after the component reference.
        flags: u16,
        /// Three words before the id.
        state: [u32; 3],
        /// An id.
        id: i32,
        /// Three indices.
        indices: [i32; 3],
        /// Two indices, -12345 when unset.
        unset: [i32; 2],
        /// A word before the version.
        options: u32,
        /// The document version of the reference.
        version: u32,
        /// Two words before the bounds.
        extra: [u32; 2],
        /// Bounds in the two parameters of the plane.
        bounds: [[f64; 2]; 2],
        /// Six doubles before the frame.
        values: [f64; 6],
        /// Whether the frame is rotated.
        rotated: u8,
        /// Frame axes.
        axes: [[f64; 3]; 3] => when(rotated == 1),
        /// Frame translation.
        translation: [f64; 3],
        /// Frame scale.
        scale: f64,
        /// A byte after the scale.
        mark: u8,
        /// Three doubles after the mark.
        point: [f64; 3],
    }
}
