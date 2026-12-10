/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The Python extension `golf_py`: the classes and functions of `golf_bind`, compat, display and
//! system.

#![forbid(unsafe_code)]

use std::ffi::CStr;
use std::ffi::CString;

use pyo3::prelude::*;

const COMPAT: &str = include_str!("../compat.py");
const DISPLAY: &str = include_str!("../display.py");
const SYSTEM: &str = include_str!("../system.py");

/// Runs `source` as the module `name`, which the extension holds rather than a file.
///
/// `PyModule::from_code` gives the module a file spec, and Python makes its relative `file` an
/// absolute path in the working directory. Tools that track a project's imports, such as golf's
/// build worker, then take the module for a file in the project. The spec without a location says
/// the module has no file.
fn embedded<'py>(
    py: Python<'py>,
    source: &str,
    file: &CStr,
    name: &CStr,
) -> PyResult<Bound<'py, PyModule>> {
    let module = PyModule::from_code(py, &CString::new(source)?, file, name)?;
    let spec = py
        .import("importlib.machinery")?
        .getattr("ModuleSpec")?
        .call1((module.name()?, py.None()))?;
    module.setattr("__spec__", spec)?;
    Ok(module)
}

#[pymodule]
fn golf_py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    golf_bind::py::register(m)?;
    let py = m.py();
    // `compat.py` imports golf_py, which Python adds to `sys.modules` only once this returns.
    let modules = py.import("sys")?.getattr("modules")?;
    modules.set_item("golf_py", m)?;
    let compat = embedded(py, COMPAT, c"golf_py/compat.py", c"golf_py.compat");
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
    let display = embedded(py, DISPLAY, c"golf_py/display.py", c"golf_py.display");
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
    let system = embedded(py, SYSTEM, c"golf_py/system.py", c"golf_py.system");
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
