/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The data of a cosmetic thread: the cylinder it is on, how far it runs, and its standard.

use crate::archive::ReadError;
use crate::archive::Reader;
use crate::classes::sw_class;

sw_class! {
    /// The geometry of a cosmetic thread, which `moCThreadData_c` writes first.
    pub struct ThreadHead {
        /// u32 1, u32 0 or 1, u32 0.
        header: [u32; 3] = header,
        /// How far the thread runs: 0 blind, 1 through, 2 up to the next face.
        end: u8,
        /// The thread's depth across the axis, in metres.
        depth: f64,
        /// The length of a blind thread, in metres.
        length: f64,
        /// An f64.
        unknown: f64,
        /// 1 for a thread inside a hole, 0 for one on a shaft.
        internal: u8,
        /// Three bytes.
        pad: [u8; 3],
        /// The length of the face the thread is on, in metres.
        face_length: f64,
        /// Two points on the face, in metres.
        face_points: [[f64; 3]; 2],
        /// The point on the axis where the thread starts, twice, in metres.
        start: [[f64; 3]; 2],
        /// The unit direction in which the thread runs.
        direction: [f64; 3],
        /// The radius of the cylinder, in metres.
        radius: f64,
        /// Twelve bytes.
        gap: [u8; 12],
        /// Four bytes: `01 09 03 00` or `01 08 00 00` in the files seen.
        type_code: [u8; 4],
        /// Five f64.
        values: [f64; 5],
        /// 0, or 1 for the data of a thread with instances, whose layout is not described.
        instances: u32,
    }
}

sw_class! {
    /// The standard, type, size and description of a cosmetic thread, after its geometry.
    pub struct ThreadText {
        /// 0, or 1 when two more f64 follow the next.
        extra: u32,
        /// An f64.
        value: f64,
        /// Two f64, when `extra` is 1.
        extra_values: [f64; 2] => when(extra == 1),
        /// 1 when four f64 follow, else one f64 follows.
        flag: u8,
        /// Four f64, when `flag` is 1.
        flagged: [f64; 4] => when(flag == 1),
        /// One f64, when `flag` is not 1.
        single: f64 => when(flag != 1),
        /// The standard, such as `ISO`; empty for a thread with no standard.
        standard: String,
        /// An i32 after the standard.
        standard_id: i32,
        /// The thread type within the standard, such as `Machine Threads`.
        kind: String,
        /// An i32 after the type.
        kind_id: i32,
        /// The size, such as `M10`.
        size: String,
        /// An i32 after the size.
        size_id: i32,
        /// An empty string, from document version 12000.
        since_12000: String => since(12000),
        /// Thirty-two zero bytes, from document version 14000.
        since_14000: [u8; 32] => since(14000),
        /// A u32, from document version 15000.
        since_15000: u32 => since(15000),
        /// What SolidWorks says of the thread, such as `M10 Machine Threads`.
        description: String,
    }
}

sw_class! {
    /// A cosmetic thread's data, inside its `moCosmeticThread_c` or a Hole Wizard feature.
    pub struct ThreadData = "moCThreadData_c" : ThreadHead as head {
        /// The standard and size, when the thread has no instances.
        text: ThreadText => when(head.instances == 0),
        /// The data of a thread with instances: not described, so reading it fails.
        instance_data: () = instance_data => when(head.instances != 0),
    }
}

/// The three u32 that start the data: 1, 0 or 1, 0.
fn header(r: &mut Reader<'_>) -> Result<[u32; 3], ReadError> {
    let offset = r.pos();
    let header = [r.u32()?, r.u32()?, r.u32()?];
    match header {
        [1, 0 | 1, 0] => Ok(header),
        _ => Err(ReadError::Value {
            offset,
            field: "header",
        }),
    }
}

/// Fails: the fields of a thread with instances are not described.
fn instance_data(r: &mut Reader<'_>) -> Result<(), ReadError> {
    Err(ReadError::Value {
        offset: r.pos(),
        field: "instance_data",
    })
}
