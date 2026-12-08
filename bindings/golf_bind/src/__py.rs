/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What the generated Python wrappers call: errors, colours, and lists of classes.

use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::exceptions::PyLookupError;
use pyo3::exceptions::PyNotImplementedError;
use pyo3::exceptions::PyOSError;
use pyo3::exceptions::PyRuntimeError;
use pyo3::exceptions::PyTypeError;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::PyDict;
use pyo3::types::PyTuple;
use pyo3::types::PyType;

use crate::api;

mod assembly;

/// Red, green and blue in sRGB and the opacity, each from 0 to 1, the opacity `None` where none
/// was given.
pub type ColourTuple = (f32, f32, f32, Option<f32>);

/// A class that a list argument can take one of, a list of, or a selection of.
pub trait HasMany {
    type Many;
}

/// A Boolean tool that aliases the receiver uses its original part.
pub enum PartOperand<'py> {
    Borrowed(PyRef<'py, crate::py::Part>),
    Snapshot(Box<api::Part>),
}

impl<'py> PartOperand<'py> {
    pub fn read(
        tool: Bound<'py, crate::py::Part>,
        receiver: Option<&Bound<'_, crate::py::Part>>,
    ) -> PyResult<Self> {
        let aliases_receiver = receiver.is_some_and(|r| r.is(&tool));
        let part = tool.try_borrow()?;
        Ok(if aliases_receiver {
            Self::Snapshot(Box::new(part.0.snapshot()))
        } else {
            Self::Borrowed(part)
        })
    }

    pub fn part(&self) -> &api::Part {
        match self {
            Self::Borrowed(tool) => &tool.0,
            Self::Snapshot(part) => part,
        }
    }
}

#[derive(FromPyObject)]
pub enum PartTools<'py> {
    One(Bound<'py, crate::py::Part>),
    Many(Vec<Bound<'py, crate::py::Part>>),
}

impl<'py> PartTools<'py> {
    pub fn operands(
        self,
        receiver: Option<&Bound<'_, crate::py::Part>>,
    ) -> PyResult<Vec<PartOperand<'py>>> {
        match self {
            Self::One(tool) => Ok(vec![PartOperand::read(tool, receiver)?]),
            Self::Many(tools) => tools
                .into_iter()
                .map(|tool| PartOperand::read(tool, receiver))
                .collect(),
        }
    }
}

create_exception!(golf_py, GolfError, PyException);

const KINDS: [api::ErrorKind; 7] = [
    api::ErrorKind::InvalidArgument,
    api::ErrorKind::Unsupported,
    api::ErrorKind::Failed,
    api::ErrorKind::WrongPart,
    api::ErrorKind::NotFound,
    api::ErrorKind::Io,
    api::ErrorKind::Opened,
];

fn class_name(kind: api::ErrorKind) -> &'static str {
    match kind {
        api::ErrorKind::InvalidArgument => "InvalidArgumentError",
        api::ErrorKind::Unsupported => "UnsupportedError",
        api::ErrorKind::Failed => "FailedError",
        api::ErrorKind::WrongPart => "WrongPartError",
        api::ErrorKind::NotFound => "NotFoundError",
        api::ErrorKind::Io => "IoError",
        api::ErrorKind::Opened => "OpenedError",
    }
}

/// Each error kind's class, in the order of `KINDS`: a `GolfError` that is also the built-in
/// exception Python code expects for it, and `OpenedError` a `FailedError`.
static ERRORS: PyOnceLock<Vec<Py<PyType>>> = PyOnceLock::new();

fn error_types(py: Python<'_>) -> PyResult<&Vec<Py<PyType>>> {
    ERRORS.get_or_try_init(py, || {
        let class = |name: &str, bases: Bound<'_, PyTuple>| -> PyResult<Py<PyType>> {
            let namespace = PyDict::new(py);
            namespace.set_item("__module__", "golf_py")?;
            Ok(py
                .get_type::<PyType>()
                .call1((name, bases, namespace))?
                .cast_into::<PyType>()?
                .unbind())
        };
        let golf_and_builtin = |kind| {
            let builtin = match kind {
                api::ErrorKind::InvalidArgument | api::ErrorKind::WrongPart => {
                    py.get_type::<PyValueError>()
                }
                api::ErrorKind::Unsupported => py.get_type::<PyNotImplementedError>(),
                api::ErrorKind::Failed | api::ErrorKind::Opened => py.get_type::<PyRuntimeError>(),
                api::ErrorKind::NotFound => py.get_type::<PyLookupError>(),
                api::ErrorKind::Io => py.get_type::<PyOSError>(),
            };
            PyTuple::new(py, [py.get_type::<GolfError>(), builtin])
        };
        let failed = class(
            class_name(api::ErrorKind::Failed),
            golf_and_builtin(api::ErrorKind::Failed)?,
        )?;
        KINDS
            .iter()
            .map(|&kind| match kind {
                api::ErrorKind::Failed => Ok(failed.clone_ref(py)),
                api::ErrorKind::Opened => class(
                    class_name(kind),
                    PyTuple::new(py, [failed.bind(py).clone()])?,
                ),
                _ => class(class_name(kind), golf_and_builtin(kind)?),
            })
            .collect()
    })
}

/// The error as the `GolfError` class of its kind, with `kind`, `operation` and `entities`, and for
/// an `OpenedError` also `part` and `sheets`; or, where a function the script gave raised an
/// exception that ended the operation, that exception.
pub fn error(e: api::ModelError) -> PyErr {
    Python::attach(|py| {
        // Only a selection's function leaves an exception set, for the operation it ended; other
        // calls into Python, as `Callback`'s, report theirs with `write_unraisable`. One left set
        // anywhere else would be raised here in place of the operation's error.
        if let Some(raised) = PyErr::take(py) {
            return raised;
        }
        let message = e.to_string();
        let class = KINDS
            .iter()
            .position(|kind| *kind == e.kind)
            .zip(error_types(py).ok())
            .and_then(|(i, types)| types.get(i));
        let err = match class {
            Some(class) => PyErr::from_type(class.bind(py).clone(), message),
            None => GolfError::new_err(message),
        };
        let value = err.value(py);
        let entities = e
            .entities
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        // Setting attributes on a new exception instance does not fail.
        let _ = value.setattr("kind", format!("{:?}", e.kind));
        let _ = value.setattr("operation", e.operation);
        let _ = value.setattr("entities", entities);
        if let Some(opened) = e.opened {
            let (part, sheets) = api::Opened::take(opened);
            // A new wrapper of a value this module holds is made without error.
            if let Ok(part) = Py::new(py, crate::py::Part::from(part)) {
                let _ = value.setattr("part", part);
            }
            let sheets = sheets
                .into_iter()
                .map(|sheet| Py::new(py, crate::py::Sheet::from(sheet)))
                .collect::<PyResult<Vec<_>>>();
            if let Ok(sheets) = sheets {
                let _ = value.setattr("sheets", sheets);
            }
        }
        err
    })
}

fn pickle_build(py: Python<'_>) -> PyResult<&'static str> {
    static BUILD: PyOnceLock<String> = PyOnceLock::new();
    BUILD
        .get_or_try_init(py, || {
            let path = py
                .import("golf_py")?
                .getattr("__file__")?
                .extract::<std::path::PathBuf>()?;
            Ok::<_, PyErr>(golf_pickle::extension_id(&path)?)
        })
        .map(String::as_str)
}

fn compressed_snapshot<'py>(
    py: Python<'py>,
    bytes: api::Result<Vec<u8>>,
) -> PyResult<Bound<'py, pyo3::types::PyBytes>> {
    let frame = golf_pickle::compress(&bytes.map_err(error)?, pickle_build(py)?)?;
    Ok(pyo3::types::PyBytes::new(py, &frame))
}

#[pyfunction]
fn _restore_part(py: Python<'_>, frame: &[u8]) -> PyResult<crate::py::Part> {
    api::Part::from_pickle_bytes(&golf_pickle::decompress(frame, pickle_build(py)?)?)
        .map(crate::py::Part)
        .map_err(error)
}

#[pyfunction]
fn _reduce_part<'py>(py: Python<'py>, part: &crate::py::Part) -> PyResult<Bound<'py, PyTuple>> {
    let restore = py.import("golf_py")?.getattr("_restore_part")?;
    let args = PyTuple::new(py, [compressed_snapshot(py, part.0.pickle_bytes())?])?;
    PyTuple::new(py, [restore, args.into_any()])
}

pub fn register_pickle(m: &Bound<'_, PyModule>) -> PyResult<()> {
    assembly::register(m)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_part, m)?)?;
    let register = m.py().import("copyreg")?.getattr("pickle")?;
    register.call1((m.getattr("Part")?, pyo3::wrap_pyfunction!(_reduce_part, m)?))?;
    Ok(())
}

/// Adds `GolfError` and the class of each error kind to the module.
pub fn register_errors(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("GolfError", py.get_type::<GolfError>())?;
    KINDS
        .iter()
        .zip(error_types(py)?)
        .try_for_each(|(&kind, class)| m.add(class_name(kind), class.bind(py)))
}

/// A colour from red, green and blue, and an opacity or `None`, as `colour_tuple` gives it.
pub fn colour(operation: &'static str, rgba: &[Option<f64>]) -> PyResult<api::Colour> {
    let numbers = match rgba {
        [rgb @ .., None] if rgb.len() == 3 => rgb,
        all => all,
    };
    let numbers = numbers.iter().copied().collect::<Option<Vec<f64>>>();
    let numbers = numbers.ok_or_else(|| {
        error(api::ModelError::new(
            api::ErrorKind::InvalidArgument,
            operation,
            "only a colour's opacity may be None",
        ))
    })?;
    crate::__convert::colour(operation, &numbers).map_err(error)
}

pub fn colour_tuple(c: api::Colour) -> ColourTuple {
    (c.red, c.green, c.blue, c.alpha)
}

/// What an argument that takes a tolerance takes: a `Tolerance`, or a number of millimetres.
#[derive(FromPyObject)]
pub enum ToleranceArg {
    Tolerance(crate::py::Tolerance),
    Millimetres(f64),
    /// Any other value, which [`ToleranceArg::tolerance`] refuses as an invalid argument, as
    /// golf_js does.
    Other(Py<PyAny>),
}

impl From<api::Tolerance> for ToleranceArg {
    fn from(tolerance: api::Tolerance) -> Self {
        Self::Tolerance(tolerance.into())
    }
}

impl ToleranceArg {
    /// The tolerance; refuses a number that is not finite and above zero.
    pub fn tolerance(self, operation: &'static str) -> api::Result<api::Tolerance> {
        match self {
            Self::Tolerance(tolerance) => Ok(tolerance.0),
            Self::Millimetres(mm) => crate::__convert::tolerance(operation, mm),
            Self::Other(_) => Err(crate::__convert::invalid(
                operation,
                "a tolerance is a number of millimetres or a Tolerance",
            )),
        }
    }
}

/// What a selection's `filter_by` and `filter_out` take: a `Filter`, or a callable given each
/// shape.
#[derive(FromPyObject)]
pub enum FilterOrFunction {
    Filter(crate::py::Filter),
    Function(Callable),
}

/// A Python object that can be called.
pub struct Callable(Py<PyAny>);

impl<'a, 'py> FromPyObject<'a, 'py> for Callable {
    type Error = PyErr;

    fn extract(obj: Borrowed<'a, 'py, PyAny>) -> PyResult<Self> {
        match obj.is_callable() {
            true => Ok(Callable(obj.to_owned().unbind())),
            false => Err(PyTypeError::new_err("expected a function of one shape")),
        }
    }
}

impl FilterOrFunction {
    /// The selector of shapes `T`. A function is given each shape as its class `P` and matches
    /// where it returns a true value. An exception it raises ends `operation` and is left set, for
    /// `error` to raise.
    pub fn selector<T, P>(self, operation: &'static str) -> crate::Selector<T>
    where
        T: Clone + 'static,
        P: From<T> + for<'py> IntoPyObject<'py>,
    {
        let Callable(f) = match self {
            FilterOrFunction::Filter(filter) => return crate::Selector::Filter(filter.0),
            FilterOrFunction::Function(f) => f,
        };
        crate::Selector::Function(Box::new(move |shape: &T| {
            Python::attach(|py| {
                f.call1(py, (P::from(shape.clone()),))
                    .and_then(|kept| kept.is_truthy(py))
                    .map_err(|raised| {
                        raised.restore(py);
                        api::ModelError::new(
                            api::ErrorKind::Failed,
                            operation,
                            "the function raised an exception",
                        )
                    })
            })
        }))
    }
}

/// A Python callable given each phase's name as it starts, or nothing.
pub struct Callback(pub Option<Py<PyAny>>);

impl golf_session::Events for Callback {
    fn progress(&mut self, phase: golf_live_protocol::Phase) {
        if let Some(f) = &self.0 {
            Python::attach(|py| {
                // An exception in the callable is reported by Python and does not stop the work.
                if let Err(e) = f.call1(py, (phase.name(),)) {
                    e.write_unraisable(py, Some(f.bind(py)));
                }
            });
        }
    }
}
