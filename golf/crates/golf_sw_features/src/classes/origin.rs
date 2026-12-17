/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The single-point sketch that defines the part origin.

use crate::archive::ArchiveRead;
use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::classes::Feature;
use crate::classes::sw_class;

sw_class! {
    /// A sketch feature. The origin and ordinary profiles share these fields.
    pub struct OriginProfile = "moOriginProfileFeature_c" : Feature as feature {
        /// The profile's first three words.
        state: [u32; 3],
        /// A short before the sketch.
        flags: u16,
        /// The sketch. Only the origin variant has a complete description.
        sketch: Pointer = new_sketch,
    }
}

sw_class! {
    /// The point at the origin of the sketch, in the same format as other sketch points.
    pub struct OriginPoint {
        /// The entity id.
        id: i32,
        /// Two shorts and a byte before the indices.
        attributes: [u16; 2],
        /// The entity flags.
        flags: u8,
        /// Two indices.
        indices: [i32; 2],
        /// A float, usually -1.
        weight: f32,
        /// The entity type.
        kind: u32,
        /// Three shorts before the profile state.
        settings: [u16; 3],
        /// The profile state.
        state: u16,
        /// A short after the state.
        extra: u16,
        /// Another float.
        value: f32,
        /// Projection to external geometry, or null.
        source: Pointer,
        /// The entity selector.
        selector: u16,
        /// Two words and a byte after the selector.
        options: [u32; 2],
        /// One byte before the scale.
        mark: u8,
        /// Entity scale.
        scale: f64,
        /// Two additional words.
        extension: [u32; 2] => since(11000),
        /// Flags of the point.
        point_flags: u16,
        /// Coordinates in the sketch plane, in metres.
        position: [f64; 2],
    }
}

sw_class! {
    /// A sketch point handle.
    pub struct PointHandle = "sgPointHandle" {
        /// The point's slot.
        slot: u16,
        /// An index, usually -1.
        index: i32,
        /// A word after the index.
        state: u32 => since(7000),
    }
}

sw_class! {
    /// The origin variant of a sketch. Other sketches can have curves and constraints.
    pub struct OriginSketch {
        /// The number of points, one for the origin.
        count: u32 = origin_count,
        /// Three shorts before the first point.
        state: [u16; 3],
        /// The only point.
        point: OriginPoint,
        /// The next id.
        next: u32,
        /// Three shorts.
        flags: [u16; 3],
        /// An index, usually -2.
        index: i32,
        /// Empty entity lists and their options.
        empty: [u32; 23] = empty_lists,
        /// A short before two words.
        mode: u16,
        /// Two words before the index.
        options: [u32; 2],
        /// An index, usually -1.
        reference: i32,
        /// Seven shorts after the index.
        settings: [u16; 7],
        /// An additional short.
        setting: u16 => since(11000),
        /// A byte in recent sketches.
        extra: u8 => since(18000),
        /// Two words before the handle.
        identifiers: [u32; 2],
        /// A short in early sketches.
        old: u16 => before(11000),
        /// Three shorts before the handle.
        handle_flags: [i16; 3],
        /// The handle for point zero.
        handle: Pointer,
        /// Five shorts after the handle.
        after_handle: [u16; 5],
        /// An additional word before the list.
        extension: u32,
        /// An object list.
        objects: Pointer,
        /// Two words after the list.
        after_list: [u32; 2],
        /// An additional word.
        list_state: u32 => since(9000),
        /// Two shorts before the counters.
        counter_flags: [u16; 2],
        /// The counters for the sketch's entities.
        counters: [u32; 13],
        /// An additional counter.
        counter: u32 => since(6000),
        /// Two words after the counters.
        values: [u32; 2],
        /// Three shorts before the name.
        name_flags: [u16; 3],
        /// An additional short.
        name_option: u16 => since(7000),
        /// A name, usually empty.
        name: String,
        /// A short after the name.
        mark: i16,
        /// A float, usually -1.
        weight: f32,
        /// Three indices.
        indices: [i32; 3],
        /// Three coordinates.
        position: [f64; 3],
        /// A word before the limits.
        display: u32,
        /// Four doubles.
        limits: [f64; 4],
        /// A second object list.
        more: Pointer => since(10000),
        /// Five words.
        data: [u32; 5],
        /// Four additional words.
        newer: [u32; 4] => since(8000),
        /// An additional short.
        option: u16 => since(13000),
        /// Two words before the plane reference.
        plane_state: [u32; 2],
        /// Seven bytes.
        plane_flags: [u8; 7],
        /// Two words before the plane.
        plane_options: [u32; 2],
        /// The component reference to the front plane.
        plane: Pointer,
        /// A short after the reference.
        plane_mode: u16,
        /// A word before the frame.
        frame: u32,
        /// The rotation flag, zero at the origin.
        rotated: u8,
        /// Frame translation in metres.
        translation: [f64; 3],
        /// Frame scale.
        scale: f64,
        /// Three bytes.
        after_frame: [u8; 3],
        /// Six words after the frame.
        tail: [i32; 6],
        /// An additional word.
        last: u32 => since(12000),
    }
}

// A reused sketch has a different tail after the back-reference.
fn new_sketch(r: &mut Reader<'_>) -> Result<Pointer, ReadError> {
    let offset = r.pos();
    match r.object()? {
        ptr @ Pointer::New { class, .. }
            if r.map().class_name(class) == Some(crate::classes::Sketch::CLASS) =>
        {
            Ok(ptr)
        }
        _ => Err(ReadError::Value {
            offset,
            field: "profile sketch",
        }),
    }
}

fn origin_count(r: &mut Reader<'_>) -> Result<u32, ReadError> {
    let offset = r.pos();
    let parent = r
        .open()
        .iter()
        .rev()
        .nth(1)
        .and_then(|o| r.map().class_name(o.class));
    if parent == Some(OriginProfile::CLASS) && r.u32()? == 1 {
        Ok(1)
    } else {
        Err(ReadError::Value {
            offset,
            field: "origin sketch",
        })
    }
}

fn empty_lists(r: &mut Reader<'_>) -> Result<[u32; 23], ReadError> {
    let offset = r.pos();
    let words = <[u32; 23]>::read(r)?;
    if words == [0; 23] {
        Ok(words)
    } else {
        Err(ReadError::Value {
            offset,
            field: "origin entities",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::OriginPoint;
    use super::OriginSketch;
    use crate::archive::ClassTable;
    use crate::archive::ReadError;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn point_extension_precedes_the_flags_and_coordinates() {
        for version in [10000, 11000] {
            let mut bytes = 1_i32.to_le_bytes().to_vec();
            bytes.extend([0; 48]);
            bytes.extend(1_f64.to_le_bytes());
            if version >= 11000 {
                bytes.extend([0; 8]);
            }
            bytes.extend(31_u16.to_le_bytes());
            bytes.extend([0; 16]);
            let mut r = Reader::new(&bytes, 0, version, ClassTable::new(), describe);
            let point = OriginPoint::read(&mut r).expect("origin");
            assert_eq!(point.scale, 1.);
            assert_eq!(point.point_flags, 31);
            assert_eq!(point.position, [0., 0.]);
            assert!(r.at_end());
        }
    }

    #[test]
    fn other_sketches_do_not_take_the_origin_layout() {
        let mut r = Reader::new(&[1, 0, 0, 0], 0, 11000, ClassTable::new(), describe);
        assert!(matches!(
            OriginSketch::read(&mut r),
            Err(ReadError::Value { offset: 0, .. })
        ));
    }
}
