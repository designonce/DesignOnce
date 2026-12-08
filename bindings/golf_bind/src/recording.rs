/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Recording the operations that make parts and sketches, for a list of what a script did.

use golf_bind_macro::function;

#[cfg(feature = "python")]
use crate::api;

/// Records calls on this thread that make a part or sketch or edit a part. Clears previous records.
#[function(python_only)]
fn record_operations() {
    crate::__operations::start()
}

/// The calls recorded since `record_operations`, as a JSON list of objects with `owner` (the class,
/// or "" for a function), `name`, `args` (pairs of name and value), `file` and `line` of the
/// Python code that called it, `millis`, `made` or `error`, and the parts it took (`inputs`) and
/// made (`output`) as indexes into `recorded_parts`. Stops recording.
#[function(python_only)]
fn take_operations() -> String {
    crate::__operations::take()
}

/// The parts that the operations `take_operations` gave last took and made, which their `inputs`
/// and `output` index.
#[function(python_only)]
fn recorded_parts() -> api::Result<Vec<api::Part>> {
    crate::__operations::parts()
}
