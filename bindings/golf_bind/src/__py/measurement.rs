/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use pyo3::prelude::*;

use super::OccurrenceRef;
use crate::api;
use crate::inspection::MeasurementPairs;
use crate::inspection::measurement_settings;
use crate::inspection::measurement_slot_required;
use crate::py;

#[derive(FromPyObject)]
pub(crate) enum SelectionArg {
    Explicit(py::MeasurementSelection),
    Face(py::Face),
    Edge(py::Edge),
    Vertex(py::Vertex),
}

impl SelectionArg {
    pub(crate) fn selection(self) -> api::MeasurementSelection {
        let target = match self {
            Self::Explicit(s) => return s.0,
            Self::Face(face) => api::MeasurementTarget::Face(face.0),
            Self::Edge(edge) => api::MeasurementTarget::Edge(edge.0),
            Self::Vertex(vertex) => api::MeasurementTarget::Vertex(vertex.0),
        };
        api::MeasurementSelection {
            target,
            occurrence: Some(0),
        }
    }
}

fn selections_with_inputs(
    selections: Vec<SelectionArg>,
    input_count: usize,
) -> PyResult<Vec<api::MeasurementSelection>> {
    if input_count > 1
        && selections
            .iter()
            .any(|selection| !matches!(selection, SelectionArg::Explicit(_)))
    {
        return Err(super::error(measurement_slot_required()));
    }
    Ok(selections
        .into_iter()
        .map(SelectionArg::selection)
        .collect())
}

#[pyclass(module = "golf_py", frozen)]
struct MeasurementInput {
    #[pyo3(get)]
    part: Py<py::Part>,
    #[pyo3(get)]
    location: py::Location,
    occurrence_ref: Option<api::OccurrenceRef>,
    bodies: Option<Vec<api::Body>>,
    #[pyo3(get)]
    trusted_solid: bool,
}

#[pymethods]
impl MeasurementInput {
    #[new]
    #[pyo3(signature = (part, location = None, occurrence_ref = None, bodies = None, trusted_solid = false))]
    fn new(
        part: Py<py::Part>,
        location: Option<py::Location>,
        occurrence_ref: Option<&OccurrenceRef>,
        bodies: Option<Vec<py::Body>>,
        trusted_solid: bool,
    ) -> Self {
        Self {
            part,
            location: location.unwrap_or_else(|| api::Location::IDENTITY.into()),
            occurrence_ref: occurrence_ref.map(|r| r.0.clone()),
            bodies: bodies.map(|bodies| bodies.into_iter().map(|b| b.0).collect()),
            trusted_solid,
        }
    }

    #[getter]
    fn occurrence_ref(&self) -> Option<OccurrenceRef> {
        self.occurrence_ref.clone().map(OccurrenceRef)
    }

    #[getter]
    fn bodies(&self) -> Option<Vec<py::Body>> {
        self.bodies
            .as_deref()
            .map(|bodies| super::py_handles(bodies, py::Body))
    }
}

#[pyclass(module = "golf_py", frozen)]
struct MeasurementOptions {
    inputs: Vec<Py<MeasurementInput>>,
    settings: api::MeasurementSettings,
}

#[pymethods]
impl MeasurementOptions {
    #[new]
    #[pyo3(signature = (inputs = Vec::new(), settings = None, pairs = None))]
    fn new(
        inputs: Vec<Py<MeasurementInput>>,
        settings: Option<&py::MeasurementSettings>,
        pairs: Option<MeasurementPairs>,
    ) -> Self {
        Self {
            inputs,
            settings: measurement_settings(settings.map(|s| &s.0), pairs),
        }
    }

    #[getter]
    fn inputs(&self, py: Python<'_>) -> Vec<Py<MeasurementInput>> {
        self.inputs
            .iter()
            .map(|input| input.clone_ref(py))
            .collect()
    }

    #[getter]
    fn pairs(&self) -> Option<MeasurementPairs> {
        self.settings.pairs.clone()
    }

    #[getter]
    fn settings(&self) -> py::MeasurementSettings {
        self.settings.clone().into()
    }
}

#[pyfunction]
#[pyo3(signature = (selections, options = None))]
fn measure(
    py: Python<'_>,
    selections: Vec<SelectionArg>,
    options: Option<&MeasurementOptions>,
) -> PyResult<py::MeasurementReport> {
    let input_count = options.map_or(0, |options| options.inputs.len());
    let selections = selections_with_inputs(selections, input_count)?;
    let Some(options) = options else {
        return api::measure(&selections, None)
            .map(Into::into)
            .map_err(super::error);
    };
    let inputs: Vec<_> = options.inputs.iter().map(|input| input.get()).collect();
    let parts = inputs
        .iter()
        .map(|input| {
            input
                .part
                .bind(py)
                .try_borrow()
                .map_err(|_| super::part_in_use("measure"))
        })
        .collect::<PyResult<Vec<_>>>()?;
    let inputs = inputs
        .into_iter()
        .zip(&parts)
        .map(|(input, part)| api::MeasurementInput {
            part: &part.0,
            location: input.location.0,
            occurrence_ref: input.occurrence_ref.as_ref(),
            bodies: input.bodies.as_deref(),
            trusted_solid: input.trusted_solid,
        })
        .collect();
    api::measure(
        &selections,
        Some(&api::MeasurementOptions {
            inputs,
            settings: options.settings.clone(),
        }),
    )
    .map(Into::into)
    .map_err(super::error)
}

pub(crate) fn measure_assembly(
    assembly: &super::assembly::Assembly,
    py: Python<'_>,
    selections: Vec<SelectionArg>,
    occurrences: Vec<PyRef<'_, OccurrenceRef>>,
    settings: Option<&py::MeasurementSettings>,
    pairs: Option<MeasurementPairs>,
) -> PyResult<py::MeasurementReport> {
    let selections = selections_with_inputs(selections, occurrences.len())?;
    let placed = occurrences
        .iter()
        .map(|reference| assembly.resolve_occurrence(py, reference))
        .collect::<PyResult<Vec<_>>>()?;
    let parts = placed
        .iter()
        .map(|occurrence| {
            occurrence
                .part
                .bind(py)
                .try_borrow()
                .map_err(|_| super::part_in_use("measure"))
        })
        .collect::<PyResult<Vec<_>>>()?;
    let inputs = placed
        .iter()
        .zip(&parts)
        .map(|(occurrence, part)| api::MeasurementInput {
            part: &part.0,
            location: occurrence.location,
            occurrence_ref: Some(&occurrence.occurrence_ref.0),
            bodies: occurrence.bodies.as_deref(),
            trusted_solid: false,
        })
        .collect();
    api::measure(
        &selections,
        Some(&api::MeasurementOptions {
            inputs,
            settings: measurement_settings(settings.map(|s| &s.0), pairs),
        }),
    )
    .map(Into::into)
    .map_err(super::error)
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<MeasurementInput>()?;
    m.add_class::<MeasurementOptions>()?;
    m.add_function(pyo3::wrap_pyfunction!(measure, m)?)
}
