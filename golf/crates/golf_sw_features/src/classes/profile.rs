/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The point list of a sketch. Each point can introduce new line and arc handles
//! before any of the lines or arcs themselves have been written.

use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::classes::CompFeature;
use crate::classes::OriginPoint;
use crate::classes::OriginProfile;
use crate::classes::OriginSketch;
use crate::classes::body::list_u32;
use crate::classes::sw_class;

sw_class! {
    /// A sketch at the origin or in a profile.
    pub struct Sketch = "sgSketch" {
        /// Whether this is the sketch of the origin feature.
        origin: bool = is_origin,
        /// The single-point origin sketch.
        origin_data: OriginSketch => when(origin),
        /// Points in a profile.
        points: Vec<ProfilePoint> = list_u32 => when(!origin),
        /// The first entity group that still needs a description.
        curves: () = curves => when(!origin),
    }
}

fn is_origin(r: &mut Reader<'_>) -> Result<bool, ReadError> {
    let parent = r
        .open()
        .iter()
        .rev()
        .nth(1)
        .and_then(|o| r.map().class_name(o.class));
    match parent {
        Some(OriginProfile::CLASS) => Ok(true),
        Some("moProfileFeature_c") => Ok(false),
        _ => Err(ReadError::Value {
            offset: r.pos(),
            field: "sketch owner",
        }),
    }
}

fn curves(r: &mut Reader<'_>) -> Result<(), ReadError> {
    Err(ReadError::Incomplete {
        offset: r.pos(),
        field: "profile curves",
    })
}

sw_class! {
    /// A point in a profile and its references to other sketch entities.
    pub struct ProfilePoint {
        /// The three shorts before the entity id.
        state: [u16; 3],
        /// Common point data, including the coordinates.
        point: OriginPoint,
        /// Two shorts before the handles.
        options: [u16; 2],
        /// Handles of the two adjoining entities, or null.
        handles: [Pointer; 2],
        /// A short after the handles.
        flags: u16,
        /// An index, often -2.
        index: i32,
        /// The point's remaining options.
        settings: [u32; 9],
    }
}

sw_class! {
    /// A handle to a line or arc in the same sketch.
    pub struct LineHandle = "sgLineHandle" {
        /// The slot in the entity list.
        slot: u16,
        /// An index, usually -1.
        index: i32,
        /// A word added in later documents.
        state: u32 => since(7000),
    }
}

sw_class! {
    /// An external sketch entity.
    pub struct ExternalEntity = "sgExtEnt_c" {
        /// The reference wrapper.
        reference: Pointer,
        /// The external name, such as Point1@Origin.
        name: String,
    }
}

sw_class! {
    /// A sketch reference to geometry in a component.
    pub struct SketchReference = "moSketchExtRef_w" {
        /// The selected entity.
        entity: Pointer,
        /// Three words before the selection id.
        state: [u32; 3],
        /// The selection id.
        id: u32,
        /// Three indices.
        indices: [i32; 3],
        /// The unset indices, usually -12345.
        unset: [i32; 2],
        /// One more index.
        extra: i32 => since(13000),
        /// Settings before the reference version.
        flags: u32,
        /// Document version of the reference.
        version: u32,
        /// Two additional words.
        settings: [u32; 2] => since(9000),
        /// An additional setting.
        option: u32 => since(12000),
        /// Another index.
        index: i32 => since(16000),
        /// A saved point, or null.
        backup: Pointer,
        /// Two trailing words.
        last: [u32; 2],
    }
}

sw_class! {
    /// A feature in a component and a handle to one of its sketch entities.
    pub struct SketchEntityHandle = "moCompSketchEntHandle_c" : CompFeature as feature {
        /// A point, line or arc handle.
        handle: Pointer,
    }
}

sw_class! {
    /// The saved model coordinates of a referenced sketch point.
    pub struct PointBackup = "moPointBackedUpData_c" {
        /// The point, in metres.
        position: [f64; 3],
    }
}

#[cfg(test)]
mod tests {
    use super::ProfilePoint;
    use crate::archive::ClassTable;
    use crate::archive::Pointer;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn two_line_handles_take_indices_before_the_next_point() {
        for version in [6000, 7000] {
            let mut bytes = vec![0; 6 + 78 + 4];
            for slot in [3_u16, 4] {
                bytes.extend(0x8001_u16.to_le_bytes());
                bytes.extend(slot.to_le_bytes());
                bytes.extend((-1_i32).to_le_bytes());
                if version >= 7000 {
                    bytes.extend([0; 4]);
                }
            }
            bytes.extend([0; 42]);
            let mut map = ClassTable::new();
            map.set_class(1, "sgLineHandle");
            let mut r = Reader::new(&bytes, 0, version, map, describe);
            let point = ProfilePoint::read(&mut r).expect("point between lines");
            assert_eq!(point.handles[1], Pointer::New { index: 3, class: 1 });
            assert!(r.at_end());
        }
    }
}
