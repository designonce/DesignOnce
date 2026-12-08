/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The Python extension `golf_py`: the classes and functions of `golf_bind`, compat, display and
//! system.

#![forbid(unsafe_code)]

use std::ffi::CString;

use pyo3::prelude::*;

const COMPAT: &str = include_str!("../compat.py");
const DISPLAY: &str = include_str!("../display.py");
const SYSTEM: &str = include_str!("../system.py");

#[pymodule]
fn golf_py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    golf_bind::py::register(m)?;
    let py = m.py();
    // `compat.py` imports golf_py, which Python adds to `sys.modules` only once this returns.
    let modules = py.import("sys")?.getattr("modules")?;
    modules.set_item("golf_py", m)?;
    let compat = CString::new(COMPAT)
        .map_err(PyErr::from)
        .and_then(|source| {
            PyModule::from_code(py, &source, c"golf_py/compat.py", c"golf_py.compat")
        });
    let compat = match compat {
        Ok(compat) => compat,
        Err(e) => {
            // Python would otherwise keep the half-made module for the next import.
            let _ = modules.del_item("golf_py");
            return Err(e);
        }
    };
    modules.set_item("golf_py.compat", &compat)?;
    m.add("compat", compat)?;
    let display = CString::new(DISPLAY)
        .map_err(PyErr::from)
        .and_then(|source| {
            PyModule::from_code(py, &source, c"golf_py/display.py", c"golf_py.display")
        });
    let display = match display {
        Ok(display) => display,
        Err(error) => {
            let _ = modules.del_item("golf_py.compat");
            let _ = modules.del_item("golf_py");
            return Err(error);
        }
    };
    modules.set_item("golf_py.display", &display)?;
    for name in [
        "render",
        "Image",
        "default_renderer",
        "set_default_renderer",
    ] {
        m.add(name, display.getattr(name)?)?;
    }
    let system = CString::new(SYSTEM)
        .map_err(PyErr::from)
        .and_then(|source| {
            PyModule::from_code(py, &source, c"golf_py/system.py", c"golf_py.system")
        });
    let system = match system {
        Ok(system) => system,
        Err(error) => {
            let _ = modules.del_item("golf_py.display");
            let _ = modules.del_item("golf_py.compat");
            let _ = modules.del_item("golf_py");
            return Err(error);
        }
    };
    modules.set_item("golf_py.system", &system)?;
    m.add("system", system)?;
    Ok(())
}
