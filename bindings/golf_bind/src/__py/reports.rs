/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Persist each definition separately. The worker can then bind even a failed search with
//! no topology, while the handles in its arguments follow the usual handle pickle path.

use std::collections::BTreeMap;
use std::sync::Arc;

use golf::part::PartKey;
use golf::part::PartStreamKey;
use pyo3::create_exception;
use pyo3::exceptions::PyTypeError;
use pyo3::exceptions::PyUserWarning;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use pyo3::types::PyTuple;
use pyo3::types::PyType;

use super::error;
use crate::api;
use crate::features::Finding;
use crate::features::Handles;
use crate::features::Source;
use crate::py;

create_exception!(golf_py, StaleFeatureWarning, PyUserWarning);
create_exception!(golf_py, IncompleteFeatureWarning, PyUserWarning);

pub(super) fn warn(py: Python<'_>, message: &str, category: Bound<'_, PyType>) -> PyResult<()> {
    py.import("warnings")?
        .call_method1("warn", (message, category, 1))?;
    Ok(())
}

fn report_error(kind: api::ErrorKind, message: &str) -> PyErr {
    error(api::ModelError::new(kind, "FeatureReport", message))
}

impl Source {
    fn matches(self, part: &api::Part) -> bool {
        (self.stream == part.part().key().stream()
            || (!self.bound && part.part().restored_from_stream(self.stream)))
            && self.includes_capture(part)
    }

    fn bind(&mut self, part: &api::Part) -> PyResult<()> {
        if !self.matches(part) {
            return Err(report_error(
                api::ErrorKind::WrongPart,
                "the search belongs to another definition",
            ));
        }
        self.stream = part.part().key().stream();
        self.bound = true;
        Ok(())
    }
}

#[pyclass(module = "golf_py")]
#[derive(Clone, Default)]
struct FeatureReport {
    entries: BTreeMap<PartStreamKey, api::Features>,
}

fn checked(py: Python<'_>, entry: api::Features, part: &api::Part) -> PyResult<py::Features> {
    if !entry.source.current(part) {
        warn(
            py,
            "The part was edited after feature capture. Measurements describe the earlier revision. Call part.features() for a fresh search.",
            py.get_type::<StaleFeatureWarning>(),
        )?;
    }
    Ok(py::Features(entry))
}

#[pymethods]
impl FeatureReport {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    // The collection is mutable, but each entry is immutable. Copies of the collection
    // get their own index and stay bound to the same definitions.
    fn __copy__(&self) -> Self {
        self.clone()
    }

    fn __deepcopy__(&self, _memo: &Bound<'_, PyAny>) -> Self {
        self.clone()
    }

    /// Store one search per definition, even if it found nothing.
    fn add(&mut self, features: &py::Features) -> PyResult<()> {
        let std::collections::btree_map::Entry::Vacant(slot) =
            self.entries.entry(features.0.source.stream)
        else {
            return Err(report_error(
                api::ErrorKind::InvalidArgument,
                "duplicate feature report entry for this definition",
            ));
        };
        slot.insert(features.0.clone());
        Ok(())
    }

    /// Read a matching definition's saved search. Warn if the part has changed.
    fn for_part(&self, py: Python<'_>, part: &py::Part) -> PyResult<py::Features> {
        let entry = self.entries.get(&part.0.part().key().stream())
            .filter(|entry| entry.source.bound && entry.source.includes_capture(&part.0))
            .ok_or_else(|| report_error(api::ErrorKind::NotFound, "no bound entry for this definition. After plain pickle use report.resolve(part)"))?;
        checked(py, entry.clone(), &part.0)
    }

    /// Resolve a detached search through restores only. Leaves the report unchanged.
    fn resolve(&self, py: Python<'_>, part: &py::Part) -> PyResult<py::Features> {
        let mut matches = self
            .entries
            .values()
            .filter(|entry| entry.source.matches(&part.0));
        let mut entry = matches
            .next()
            .ok_or_else(|| {
                report_error(
                    api::ErrorKind::WrongPart,
                    "no saved search matches this definition",
                )
            })?
            .clone();
        if matches.next().is_some() {
            return Err(report_error(
                api::ErrorKind::Ambiguous,
                "multiple saved searches match this definition",
            ));
        }
        if !entry.source.bound {
            entry.source.bind(&part.0)?;
            let mut rebound = Handles::default();
            for (&id, face) in &entry.handles.faces {
                rebound.faces.insert(
                    id,
                    api::Face::from_saved_in(&face.saved().map_err(error)?, &part.0)
                        .map_err(error)?,
                );
            }
            for (&id, edge) in &entry.handles.edges {
                rebound.edges.insert(
                    id,
                    api::Edge::from_saved_in(&edge.saved().map_err(error)?, &part.0)
                        .map_err(error)?,
                );
            }
            for (&id, vertex) in &entry.handles.vertices {
                rebound.vertices.insert(
                    id,
                    api::Vertex::from_saved_in(&vertex.saved().map_err(error)?, &part.0)
                        .map_err(error)?,
                );
            }
            for (&id, thread) in &entry.handles.threads {
                rebound.threads.insert(
                    id,
                    api::CosmeticThread::from_saved_in(&thread.saved().map_err(error)?, &part.0)
                        .map_err(error)?,
                );
            }
            entry.handles = Arc::new(rebound);
        }
        checked(py, entry, &part.0)
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        let restore = py.import("golf_py")?.getattr("_restore_report")?;
        let entries = self
            .entries
            .values()
            .cloned()
            .map(py::Features)
            .collect::<Vec<_>>();
        Ok((restore, (entries,).into_pyobject(py)?))
    }
}

#[pyfunction]
fn _restore_report(entries: Vec<py::Features>) -> PyResult<FeatureReport> {
    let mut report = FeatureReport::new();
    for entry in entries {
        report.add(&entry)?;
    }
    Ok(report)
}

/// The saved feature format version. Raised whenever a saved feature payload changes.
const SAVED_FEATURE_VERSION: u32 = 2;

fn invalid(e: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(format!("invalid saved feature: {e}"))
}

// Preserve the role order in the measurements. Save each handle once per result, in
// original record order, even when a later edit merged two of those records.
type Identity<'py> = (
    Bound<'py, PyBytes>,
    Vec<py::Face>,
    Vec<py::Edge>,
    Vec<py::Vertex>,
    Vec<py::CosmeticThread>,
);

fn identity<'py, T: serde::Serialize + crate::features::Roles>(
    py: Python<'py>,
    value: &Finding<T>,
) -> PyResult<Identity<'py>> {
    let Source {
        capture,
        origin,
        stream,
        ..
    } = value.source;
    let payload = bitcode::serialize(&(capture, origin, stream, &value.info)).map_err(invalid)?;
    let mut bytes = Vec::with_capacity(4 + payload.len());
    bytes.extend_from_slice(&SAVED_FEATURE_VERSION.to_le_bytes());
    bytes.extend_from_slice(&payload);
    let ids = value.info.roles();
    Ok((
        PyBytes::new(py, &bytes),
        ids.faces
            .iter()
            .map(|id| py::Face(value.handles.faces[id]))
            .collect(),
        ids.edges
            .iter()
            .map(|id| py::Edge(value.handles.edges[id]))
            .collect(),
        ids.vertices
            .iter()
            .map(|id| py::Vertex(value.handles.vertices[id]))
            .collect(),
        ids.threads
            .iter()
            .map(|id| py::CosmeticThread(value.handles.threads[id]))
            .collect(),
    ))
}

fn restore<T: serde::de::DeserializeOwned + crate::features::Roles>(
    (bytes, faces, edges, vertices, threads): Identity<'_>,
    part: Option<&py::Part>,
) -> PyResult<Finding<T>> {
    let raw = bytes.as_bytes();
    let Some((header, payload)) = raw.split_at_checked(4) else {
        return Err(invalid("truncated saved feature header"));
    };
    let version = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    if version != SAVED_FEATURE_VERSION {
        return Err(invalid(format!(
            "unsupported saved feature version {version}; expected {SAVED_FEATURE_VERSION}"
        )));
    }
    let (capture, origin, stream, info): (PartKey, PartKey, PartStreamKey, T) =
        bitcode::deserialize(payload).map_err(invalid)?;
    let mut source = Source {
        capture,
        origin,
        stream,
        bound: false,
    };
    if let Some(part) = part {
        source.bind(&part.0)?;
    }
    let ids = info.roles();
    if (
        ids.faces.len(),
        ids.edges.len(),
        ids.vertices.len(),
        ids.threads.len(),
    ) != (faces.len(), edges.len(), vertices.len(), threads.len())
    {
        return Err(invalid("inconsistent number of feature handles"));
    }
    let handles = Handles {
        faces: ids
            .faces
            .into_iter()
            .zip(faces.into_iter().map(|f| f.0))
            .collect(),
        edges: ids
            .edges
            .into_iter()
            .zip(edges.into_iter().map(|e| e.0))
            .collect(),
        vertices: ids
            .vertices
            .into_iter()
            .zip(vertices.into_iter().map(|v| v.0))
            .collect(),
        threads: ids
            .threads
            .into_iter()
            .zip(threads.into_iter().map(|t| t.0))
            .collect(),
    };
    Ok(Finding {
        source,
        info,
        handles: Arc::new(handles),
    })
}

macro_rules! findings {
    ($($class:ident, $reduce:ident, $restore:ident;)*) => {
        $(
            #[pyfunction]
            #[pyo3(signature = (saved, part=None))]
            fn $restore(saved: Identity<'_>, part: Option<&py::Part>) -> PyResult<py::$class> {
                restore(saved, part).map(py::$class)
            }

            #[pyfunction]
            fn $reduce<'py>(py: Python<'py>, value: &py::$class) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
                let restore = py.import("golf_py")?.getattr(stringify!($restore))?;
                Ok((restore, (identity(py, &value.0)?,).into_pyobject(py)?))
            }
        )*

        pub(super) fn stream(value: &Bound<'_, PyAny>) -> PyResult<String> {
            $(
                if let Ok(entry) = value.cast::<py::$class>() {
                    return Ok(entry.try_borrow()?.0.source.stream.to_string());
                }
            )*
            Err(PyTypeError::new_err("expected a Golf handle or feature"))
        }

        pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
            m.add_class::<FeatureReport>()?;
            m.add("StaleFeatureWarning", m.py().get_type::<StaleFeatureWarning>())?;
            m.add("IncompleteFeatureWarning", m.py().get_type::<IncompleteFeatureWarning>())?;
            m.add_function(pyo3::wrap_pyfunction!(_restore_report, m)?)?;
            let register = m.py().import("copyreg")?.getattr("pickle")?;
            $(
                m.add_function(pyo3::wrap_pyfunction!($restore, m)?)?;
                register.call1((m.getattr(stringify!($class))?, pyo3::wrap_pyfunction!($reduce, m)?))?;
            )*
            diagnostics(m, &register)
        }
    };
}

findings! {
    FeatureSkipped, _reduce_skipped, _restore_skipped;
    FeatureDiagnostic, _reduce_diagnostic, _restore_diagnostic;
    Features, _reduce_features, _restore_features;
    Hole, _reduce_hole, _restore_hole;
    HoleStep, _reduce_step, _restore_step;
    ThinWall, _reduce_wall, _restore_wall;
    Thread, _reduce_thread, _restore_thread;
    Pocket, _reduce_pocket, _restore_pocket;
    Fillet, _reduce_fillet, _restore_fillet;
    Chamfer, _reduce_chamfer, _restore_chamfer;
    SharpCorner, _reduce_corner, _restore_corner;
    FeatureFaces, _reduce_region, _restore_region;
}

macro_rules! diagnostic_values {
    ($($class:ident, $reduce:ident, $restore:ident;)*) => {
        $(
            #[pyfunction]
            fn $restore(bytes: &[u8]) -> PyResult<py::$class> {
                bitcode::deserialize(bytes).map(py::$class).map_err(invalid)
            }
            #[pyfunction]
            fn $reduce<'py>(py: Python<'py>, value: &py::$class) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
                let restore = py.import("golf_py")?.getattr(stringify!($restore))?;
                let bytes = bitcode::serialize(&value.0).map_err(invalid)?;
                Ok((restore, (PyBytes::new(py, &bytes),).into_pyobject(py)?))
            }
        )*
        fn diagnostics(m: &Bound<'_, PyModule>, register: &Bound<'_, PyAny>) -> PyResult<()> {
            $(
                m.add_function(pyo3::wrap_pyfunction!($restore, m)?)?;
                register.call1((m.getattr(stringify!($class))?, pyo3::wrap_pyfunction!($reduce, m)?))?;
            )*
            Ok(())
        }
    }
}
diagnostic_values! {
    FeatureStageFailure, _reduce_stage_failure, _restore_stage_failure;
}
