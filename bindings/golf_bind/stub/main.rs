/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Prints `golf_py.pyi`, the stub of the Python module, made from the descriptions.

fn main() {
    print!("{}", golf_bind::py_stub());
    print!("{}", include_str!("../python/golf_py/display.pyi"));
}
