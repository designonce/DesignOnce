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
mod assembly_detail;
pub(crate) mod measurement;
mod part_comparison;
pub(crate) use assembly::OccurrenceRef;
mod reports;

pub fn incomplete(message: &str) -> PyResult<()> {
    Python::attach(|py| {
        reports::warn(
            py,
            message,
            py.get_type::<reports::IncompleteFeatureWarning>(),
        )
    })
}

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

const KINDS: [api::ErrorKind; 14] = [
    api::ErrorKind::InvalidArgument,
    api::ErrorKind::Unsupported,
    api::ErrorKind::Failed,
    api::ErrorKind::WrongPart,
    api::ErrorKind::NotFound,
    api::ErrorKind::Ambiguous,
    api::ErrorKind::Untracked,
    api::ErrorKind::FeatureUnavailable,
    api::ErrorKind::Io,
    api::ErrorKind::Opened,
    api::ErrorKind::WrongBase,
    api::ErrorKind::RefreshRequired,
    api::ErrorKind::Alignment,
    api::ErrorKind::IncompleteMatch,
];

fn class_name(kind: api::ErrorKind) -> &'static str {
    match kind {
        api::ErrorKind::InvalidArgument => "InvalidArgumentError",
        api::ErrorKind::Unsupported => "UnsupportedError",
        api::ErrorKind::Failed => "FailedError",
        api::ErrorKind::WrongPart => "WrongPartError",
        api::ErrorKind::NotFound => "NotFoundError",
        api::ErrorKind::Ambiguous => "AmbiguousError",
        api::ErrorKind::Untracked => "UntrackedError",
        api::ErrorKind::FeatureUnavailable => "FeatureUnavailableError",
        api::ErrorKind::WrongBase => "WrongBaseError",
        api::ErrorKind::RefreshRequired => "RefreshRequiredError",
        api::ErrorKind::Io => "IoError",
        api::ErrorKind::Opened => "OpenedError",
        api::ErrorKind::Alignment => "AlignmentError",
        api::ErrorKind::IncompleteMatch => "IncompleteMatchError",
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
                api::ErrorKind::InvalidArgument
                | api::ErrorKind::WrongPart
                | api::ErrorKind::WrongBase
                | api::ErrorKind::RefreshRequired => py.get_type::<PyValueError>(),
                api::ErrorKind::Unsupported => py.get_type::<PyNotImplementedError>(),
                api::ErrorKind::Failed
                | api::ErrorKind::FeatureUnavailable
                | api::ErrorKind::Alignment
                | api::ErrorKind::Opened => py.get_type::<PyRuntimeError>(),
                api::ErrorKind::NotFound
                | api::ErrorKind::Ambiguous
                | api::ErrorKind::Untracked
                | api::ErrorKind::IncompleteMatch => py.get_type::<PyLookupError>(),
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
        // Only a selection's function and a warning filter, through `warn`, leave an exception
        // set, for the operation it ended; other calls into Python, as `Callback`'s, report theirs
        // with `write_unraisable`. One left set anywhere else would be raised here in place of the
        // operation's error.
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
            .into_iter()
            .map(|h| h.map(ReturnedEntity))
            .collect::<Vec<_>>();
        let keys = e
            .debug_record_keys
            .into_iter()
            .map(crate::py::VolatileRecordKey::from)
            .collect::<Vec<_>>();
        let _ = value.setattr("debug_record_keys", keys);
        let _ = value.setattr("operand_indices", e.operand_indices.into_vec());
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

/// Sets the build this process makes parts in, given as 48 lowercase hex digits. The golf-live
/// worker calls it before it imports a project's code.
#[pyfunction]
fn _install_part_build(build: &str) -> PyResult<()> {
    let build = build
        .parse::<golf::part::BuildId>()
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    golf::part::install_build(build)
        .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))
}

/// The build this process makes parts in, as 48 lowercase hex digits.
#[pyfunction]
fn _part_build() -> PyResult<String> {
    golf::part::current_build()
        .map(|build| build.to_string())
        .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))
}

/// Issues a `UserWarning` at the Python code that called into golf. Where a warning filter turns
/// it into an exception, the exception is left set and the error ends `operation`, so
/// [`error`] raises the exception.
pub fn warn(operation: &'static str, message: &str) -> api::Result<()> {
    Python::attach(|py| {
        let warned = py.import("warnings").and_then(|warnings| {
            warnings.call_method1(
                "warn",
                (message, py.get_type::<pyo3::exceptions::PyUserWarning>(), 1),
            )
        });
        warned.map(drop).map_err(|raised| {
            raised.restore(py);
            api::ModelError::new(
                api::ErrorKind::Failed,
                operation,
                "a warning filter raised an exception",
            )
        })
    })
}

/// The error for a part that a call takes twice where one of them edits it, such as the same
/// part as source and destination: an `InvalidArgument` error.
pub fn part_in_use(operation: &'static str) -> PyErr {
    error(api::ModelError::new(
        api::ErrorKind::InvalidArgument,
        operation,
        "the same part is given twice where one of them is edited; pass it once",
    ))
}

/// Save only the handle identity. A model reader can supply the matching explicitly
/// returned part on restore. Ordinary pickle loads a detached handle for resolve(part).
macro_rules! pickled_handles {
    ($($class:ident, $reduce:ident, $restore:ident;)*) => {
        $(
            #[pyfunction]
            #[pyo3(signature = (saved, part=None))]
            fn $restore(
                saved: &[u8],
                part: Option<Bound<'_, crate::py::Part>>,
            ) -> PyResult<crate::py::$class> {
                match part {
                    Some(part) => {
                        let handle = api::$class::from_saved_in(saved, &part.try_borrow()?.0)
                            .map_err(error)?;
                        Ok(crate::py::$class(handle))
                    }
                    None => api::$class::from_saved(saved)
                        .map(crate::py::$class::from)
                        .map_err(error),
                }
            }

            #[pyfunction]
            fn $reduce<'py>(
                py: Python<'py>,
                handle: &crate::py::$class,
            ) -> PyResult<Bound<'py, PyTuple>> {
                let restore = py.import("golf_py")?.getattr(stringify!($restore))?;
                let saved = pyo3::types::PyBytes::new(py, &handle.0.saved().map_err(error)?);
                let args = PyTuple::new(py, [saved])?;
                PyTuple::new(py, [restore, args.into_any()])
            }
        )*

        #[pyfunction]
        fn _handle_stream(handle: &Bound<'_, PyAny>) -> PyResult<String> {
            $(
                if let Ok(value) = handle.cast::<crate::py::$class>() {
                    // A detached handle can rejoin its last definition on a later
                    // save. Never search ancestors or choose among forks.
                    let handle = &value.try_borrow()?.0;
                    return Ok(handle.saved_history().to_string());
                }
            )*
            reports::stream(handle)
        }

        fn register_handles(m: &Bound<'_, PyModule>) -> PyResult<()> {
            m.add_function(pyo3::wrap_pyfunction!(_handle_stream, m)?)?;
            let register = m.py().import("copyreg")?.getattr("pickle")?;
            $(
                m.add_function(pyo3::wrap_pyfunction!($restore, m)?)?;
                register.call1((
                    m.getattr(stringify!($class))?,
                    pyo3::wrap_pyfunction!($reduce, m)?,
                ))?;
            )*
            Ok(())
        }
    };
}

pickled_handles! {
    Face, _reduce_face, _restore_face;
    Edge, _reduce_edge, _restore_edge;
    Vertex, _reduce_vertex, _restore_vertex;
    Body, _reduce_body, _restore_body;
    Sheet, _reduce_sheet, _restore_sheet;
    Wireframe, _reduce_wireframe, _restore_wireframe;
    Mark, _reduce_mark, _restore_mark;
    Sketch, _reduce_sketch, _restore_sketch;
    Chain, _reduce_chain, _restore_chain;
    CosmeticThread, _reduce_cosmetic_thread, _restore_cosmetic_thread;
}

/// Pickling for a class that holds only handles: it saves them as a tuple of lists of handles,
/// each pickled as a handle is, and loads them back into the class.
macro_rules! pickled_groups {
    ($($class:ident, $reduce:ident, $restore:ident,
        |$value:ident| ($($field:expr),* $(,)?), |$($arg:ident: $ty:ty),*| $build:expr;)*) => {
        $(
            #[pyfunction]
            #[allow(clippy::too_many_arguments, reason = "one argument per saved field in the pickle tuple")]
            fn $restore($($arg: $ty),*) -> crate::py::$class {
                crate::py::$class::from($build)
            }

            #[pyfunction]
            fn $reduce<'py>(
                py: Python<'py>,
                $value: &crate::py::$class,
            ) -> PyResult<Bound<'py, PyTuple>> {
                let restore = py.import("golf_py")?.getattr(stringify!($restore))?;
                let $value = &$value.0;
                let args = PyTuple::new(py, [$($field.into_pyobject(py)?.into_any()),*])?;
                PyTuple::new(py, [restore, args.into_any()])
            }
        )*

        fn register_groups(m: &Bound<'_, PyModule>) -> PyResult<()> {
            let register = m.py().import("copyreg")?.getattr("pickle")?;
            $(
                m.add_function(pyo3::wrap_pyfunction!($restore, m)?)?;
                register.call1((
                    m.getattr(stringify!($class))?,
                    pyo3::wrap_pyfunction!($reduce, m)?,
                ))?;
            )*
            Ok(())
        }
    };
}

mod edits;

fn py_handles<A: Copy, P>(handles: &[A], class: fn(A) -> P) -> Vec<P> {
    handles.iter().copied().map(class).collect()
}

pickled_groups! {
    Extruded, _reduce_extruded, _restore_extruded,
        |e| (
            crate::py::Body(e.body),
            py_handles(&e.start_faces, crate::py::Face),
            py_handles(&e.end_faces, crate::py::Face),
            py_handles(&e.walls, crate::py::Face)
        ),
        |body: crate::py::Body,
         start: Vec<PyRef<'_, crate::py::Face>>,
         end: Vec<PyRef<'_, crate::py::Face>>,
         walls: Vec<PyRef<'_, crate::py::Face>>| api::Extruded {
            body: body.0,
            start_faces: start.iter().map(|f| f.0).collect(),
            end_faces: end.iter().map(|f| f.0).collect(),
            walls: walls.iter().map(|f| f.0).collect(),
        };
    ChainOffset, _reduce_chain_offset, _restore_chain_offset,
        |o| (
            crate::py::Changes(o.changes.clone()),
            py_handles(&o.chains, crate::py::Chain),
            py_handles(&o.loops, crate::py::Sketch)
        ),
        |changes: crate::py::Changes, chains: Vec<PyRef<'_, crate::py::Chain>>,
         loops: Vec<PyRef<'_, crate::py::Sketch>>| api::ChainOffset {
                changes: changes.0,
                chains: chains.iter().map(|c| c.0).collect(),
                loops: loops.iter().map(|s| s.0).collect(),
            };
    Imprinted, _reduce_imprinted, _restore_imprinted,
        |i| (
            crate::py::Changes(i.changes.clone()),
            py_handles(&i.edges, crate::py::Edge),
            py_handles(&i.faces, crate::py::Face),
            py_handles(&i.marks, crate::py::Mark)
        ),
        |changes: crate::py::Changes,
         edges: Vec<PyRef<'_, crate::py::Edge>>,
         faces: Vec<PyRef<'_, crate::py::Face>>,
         marks: Vec<PyRef<'_, crate::py::Mark>>| api::Imprinted {
            changes: changes.0,
            edges: edges.iter().map(|e| e.0).collect::<Vec<_>>().into(),
            faces: faces.iter().map(|f| f.0).collect::<Vec<_>>().into(),
            marks: marks.iter().map(|m| m.0).collect(),
        };
    FaceList, _reduce_face_list, _restore_face_list,
        |l| (py_handles(l, crate::py::Face),),
        |faces: Vec<PyRef<'_, crate::py::Face>>|
            golf::modelling_api::ShapeList::from(faces.iter().map(|f| f.0).collect::<Vec<_>>());
    EdgeList, _reduce_edge_list, _restore_edge_list,
        |l| (py_handles(l, crate::py::Edge),),
        |edges: Vec<PyRef<'_, crate::py::Edge>>|
            golf::modelling_api::ShapeList::from(edges.iter().map(|e| e.0).collect::<Vec<_>>());
    UnmatchedEntities, _reduce_unmatched_entities, _restore_unmatched_entities,
        |u| (
            py_handles(&u.faces, crate::py::Face),
            py_handles(&u.edges, crate::py::Edge),
            py_handles(&u.vertices, crate::py::Vertex)
        ),
        |faces: Vec<PyRef<'_, crate::py::Face>>,
         edges: Vec<PyRef<'_, crate::py::Edge>>,
         vertices: Vec<PyRef<'_, crate::py::Vertex>>| api::UnmatchedEntities {
            faces: faces.iter().map(|f| f.0).collect::<Vec<_>>().into(),
            edges: edges.iter().map(|e| e.0).collect::<Vec<_>>().into(),
            vertices: vertices.iter().map(|v| v.0).collect::<Vec<_>>().into(),
        };
    VertexList, _reduce_vertex_list, _restore_vertex_list,
        |l| (py_handles(l, crate::py::Vertex),),
        |vertices: Vec<PyRef<'_, crate::py::Vertex>>|
            golf::modelling_api::ShapeList::from(vertices.iter().map(|v| v.0).collect::<Vec<_>>());
}

/// A comparison saved without its parts, by this build of golf_py. A model reader supplies each
/// side's part where the model holds it independently; a side without one stays detached until a
/// later save binds it.
#[pyfunction]
#[pyo3(signature = (frame, before=None, after=None))]
fn _restore_entity_matches(
    py: Python<'_>,
    frame: &[u8],
    before: Option<Bound<'_, crate::py::Part>>,
    after: Option<Bound<'_, crate::py::Part>>,
) -> PyResult<crate::py::EntityMatches> {
    let before = before.as_ref().map(Bound::try_borrow).transpose()?;
    let after = after.as_ref().map(Bound::try_borrow).transpose()?;
    api::EntityMatches::from_saved_in(
        &golf_pickle::decompress(frame, pickle_build(py)?)?,
        before.as_deref().map(|part| &part.0),
        after.as_deref().map(|part| &part.0),
    )
    .map(crate::py::EntityMatches::from)
    .map_err(error)
}

#[pyfunction]
fn _reduce_entity_matches<'py>(
    py: Python<'py>,
    matches: &crate::py::EntityMatches,
) -> PyResult<Bound<'py, PyTuple>> {
    let restore = py.import("golf_py")?.getattr("_restore_entity_matches")?;
    let args = PyTuple::new(py, [compressed_snapshot(py, matches.0.saved())?])?;
    PyTuple::new(py, [restore, args.into_any()])
}

/// The histories a comparison's `before` and `after` sides were last bound to, which a model
/// reader matches to the parts it restores.
#[pyfunction]
fn _entity_matches_streams(matches: &crate::py::EntityMatches) -> (String, String) {
    let [before, after] = matches.0.saved_history_tokens();
    (before, after)
}

fn register_comparisons(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(pyo3::wrap_pyfunction!(_restore_entity_matches, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_entity_matches_streams, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_match_issue, m)?)?;
    let register = m.py().import("copyreg")?.getattr("pickle")?;
    register.call1((
        m.getattr("EntityMatches")?,
        pyo3::wrap_pyfunction!(_reduce_entity_matches, m)?,
    ))?;
    register.call1((
        m.getattr("MatchIssue")?,
        pyo3::wrap_pyfunction!(_reduce_match_issue, m)?,
    ))?;
    Ok(())
}

/// A match issue saved as its code, message and side, and its entities as handles, each pickled
/// as a handle is.
#[pyfunction]
fn _restore_match_issue(
    code: &str,
    message: String,
    side: &str,
    faces: Vec<PyRef<'_, crate::py::Face>>,
    edges: Vec<PyRef<'_, crate::py::Edge>>,
    vertices: Vec<PyRef<'_, crate::py::Vertex>>,
) -> PyResult<crate::py::MatchIssue> {
    Ok(crate::py::MatchIssue::from(api::MatchIssue {
        code: saved_text(code)?,
        message,
        side: saved_text(side)?,
        faces: faces.iter().map(|f| f.0).collect::<Vec<_>>().into(),
        edges: edges.iter().map(|e| e.0).collect::<Vec<_>>().into(),
        vertices: vertices.iter().map(|v| v.0).collect::<Vec<_>>().into(),
    }))
}

#[pyfunction]
fn _reduce_match_issue<'py>(
    py: Python<'py>,
    issue: &crate::py::MatchIssue,
) -> PyResult<Bound<'py, PyTuple>> {
    let restore = py.import("golf_py")?.getattr("_restore_match_issue")?;
    let issue = &issue.0;
    let args = (
        issue.code.as_str(),
        issue.message.as_str(),
        issue.side.as_str(),
        py_handles(&issue.faces, crate::py::Face),
        py_handles(&issue.edges, crate::py::Edge),
        py_handles(&issue.vertices, crate::py::Vertex),
    )
        .into_pyobject(py)?;
    PyTuple::new(py, [restore, args.into_any()])
}

/// The text a `MatchIssue` field was saved as, read back.
fn saved_text<T: std::str::FromStr>(text: &str) -> PyResult<T> {
    text.parse().map_err(|_| {
        error(api::ModelError::new(
            api::ErrorKind::Io,
            "load",
            format!("{text:?} is not a saved match issue field"),
        ))
    })
}

pub fn register_pickle(m: &Bound<'_, PyModule>) -> PyResult<()> {
    assembly::register(m)?;
    assembly_detail::register(m)?;
    part_comparison::register(m)?;
    measurement::register(m)?;
    reports::register(m)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_part, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_install_part_build, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_part_build, m)?)?;
    let register = m.py().import("copyreg")?.getattr("pickle")?;
    register.call1((m.getattr("Part")?, pyo3::wrap_pyfunction!(_reduce_part, m)?))?;
    register_handles(m)?;
    edits::register(m)?;
    register_groups(m)?;
    register_comparisons(m)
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

/// What an argument that takes a thread takes: a `ThreadSpec`, or a designation such as `"M6"`.
#[derive(FromPyObject)]
pub enum ThreadSpecArg {
    Spec(crate::py::ThreadSpec),
    Designation(String),
    /// Any other value, which [`ThreadSpecArg::spec`] refuses as an invalid argument, as golf_js
    /// does.
    Other(Py<PyAny>),
}

impl ThreadSpecArg {
    /// The spec; refuses a designation the thread standards do not list.
    pub fn spec(self, operation: &'static str) -> api::Result<api::ThreadSpec> {
        match self {
            Self::Spec(spec) => Ok(spec.0),
            Self::Designation(designation) => api::ThreadSpec::named(&designation),
            Self::Other(_) => Err(crate::__convert::invalid(
                operation,
                "a thread is a ThreadSpec or a designation such as \"M6\"",
            )),
        }
    }
}

/// What an argument that takes the faces to thread takes: faces, or a found `Hole`, whose
/// narrowest cylinder step gives them.
#[derive(FromPyObject)]
pub enum ThreadFacesArg<'py> {
    Hole(Bound<'py, crate::py::Hole>),
    Faces(<crate::py::Face as HasMany>::Many),
    /// Any other value, which [`ThreadFacesArg::faces`] refuses as an invalid argument, as golf_js
    /// does.
    Other(Py<PyAny>),
}

impl ThreadFacesArg<'_> {
    /// The faces: a hole's narrowest cylinder step.
    pub fn faces(self, operation: &'static str) -> api::Result<Vec<api::Face>> {
        match self {
            Self::Hole(hole) => {
                let hole = hole.borrow();
                let step = hole.0.info.thread_step(operation)?;
                Ok(hole.0.face_handles(&step))
            }
            Self::Faces(faces) => Ok(faces.into_api()),
            Self::Other(_) => Err(crate::__convert::invalid(
                operation,
                "the faces to thread are faces or a Hole",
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

pub fn entity(py: Python<'_>, value: api::EntityHandle) -> PyResult<Py<PyAny>> {
    match value {
        api::EntityHandle::Face(v) => Py::new(py, crate::py::Face(v)).map(Py::into_any),
        api::EntityHandle::Edge(v) => Py::new(py, crate::py::Edge(v)).map(Py::into_any),
        api::EntityHandle::Vertex(v) => Py::new(py, crate::py::Vertex(v)).map(Py::into_any),
        api::EntityHandle::Body(v) => Py::new(py, crate::py::Body(v)).map(Py::into_any),
        api::EntityHandle::Sheet(v) => Py::new(py, crate::py::Sheet(v)).map(Py::into_any),
        api::EntityHandle::Wireframe(v) => Py::new(py, crate::py::Wireframe(v)).map(Py::into_any),
        api::EntityHandle::Sketch(v) => Py::new(py, crate::py::Sketch(v)).map(Py::into_any),
        api::EntityHandle::Chain(v) => Py::new(py, crate::py::Chain(v)).map(Py::into_any),
        api::EntityHandle::Mark(v) => Py::new(py, crate::py::Mark(v)).map(Py::into_any),
        api::EntityHandle::Thread(v) => Py::new(py, crate::py::CosmeticThread(v)).map(Py::into_any),
    }
}

pub struct ReturnedEntity(pub api::EntityHandle);

impl<'py> IntoPyObject<'py> for ReturnedEntity {
    type Target = PyAny;
    type Output = Bound<'py, PyAny>;
    type Error = PyErr;
    fn into_pyobject(self, py: Python<'py>) -> PyResult<Self::Output> {
        Ok(entity(py, self.0)?.into_bound(py))
    }
}

impl<'a, 'py> FromPyObject<'a, 'py> for ReturnedEntity {
    type Error = PyErr;
    fn extract(obj: Borrowed<'a, 'py, PyAny>) -> PyResult<Self> {
        if let Ok(item) = obj.cast::<crate::py::Face>() {
            return Ok(Self(api::EntityHandle::Face(item.try_borrow()?.0)));
        }
        if let Ok(item) = obj.cast::<crate::py::Edge>() {
            return Ok(Self(api::EntityHandle::Edge(item.try_borrow()?.0)));
        }
        if let Ok(item) = obj.cast::<crate::py::Vertex>() {
            return Ok(Self(api::EntityHandle::Vertex(item.try_borrow()?.0)));
        }
        if let Ok(item) = obj.cast::<crate::py::Body>() {
            return Ok(Self(api::EntityHandle::Body(item.try_borrow()?.0)));
        }
        if let Ok(item) = obj.cast::<crate::py::Sheet>() {
            return Ok(Self(api::EntityHandle::Sheet(item.try_borrow()?.0)));
        }
        if let Ok(item) = obj.cast::<crate::py::Wireframe>() {
            return Ok(Self(api::EntityHandle::Wireframe(item.try_borrow()?.0)));
        }
        if let Ok(item) = obj.cast::<crate::py::Sketch>() {
            return Ok(Self(api::EntityHandle::Sketch(item.try_borrow()?.0)));
        }
        if let Ok(item) = obj.cast::<crate::py::Chain>() {
            return Ok(Self(api::EntityHandle::Chain(item.try_borrow()?.0)));
        }
        if let Ok(item) = obj.cast::<crate::py::Mark>() {
            return Ok(Self(api::EntityHandle::Mark(item.try_borrow()?.0)));
        }
        if let Ok(item) = obj.cast::<crate::py::CosmeticThread>() {
            return Ok(Self(api::EntityHandle::Thread(item.try_borrow()?.0)));
        }

        Err(PyTypeError::new_err("expected a Golf handle"))
    }
}
