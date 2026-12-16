/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;

use golf::part::OccurrenceId;
use golf::spaces::Isometry3;
use golf::spaces::Rotation3;
use golf::spaces::Vector3;
use pyo3::exceptions::PyIndexError;
use pyo3::exceptions::PyTypeError;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::pyclass::PyTraverseError;
use pyo3::pyclass::PyVisit;
use pyo3::types::PyTuple;
use pyo3::types::PyWeakrefMethods;
use pyo3::types::PyWeakrefReference;

use super::ColourTuple;
use super::colour;
use super::colour_tuple;
use super::error;
use crate::api;
use crate::py;

#[pyclass(module = "golf_py", weakref)]
pub struct Assembly {
    occurrence_id: OccurrenceId,
    #[pyo3(get)]
    name: String,
    children: Vec<Py<Placement>>,
    /// A saved input an analysis reads: its name and placements do not change.
    read_only: bool,
}

#[pyclass(module = "golf_py", weakref)]
pub struct Placement {
    occurrence_id: OccurrenceId,
    target: Option<Py<PyAny>>,
    location: api::Location,
    #[pyo3(get)]
    name: Option<String>,
    colour: Option<api::Colour>,
    /// The bodies of the target part it places, or `None` for the part's product.
    bodies: Option<Vec<api::Body>>,
    /// A placement of a saved input an analysis reads: none of its fields change.
    read_only: bool,
}

/// Refuses to change a saved input an analysis reads.
fn writable(read_only: bool, what: &str) -> PyResult<()> {
    if read_only {
        return Err(PyValueError::new_err(format!(
            "this {what} is a saved input and is read-only: fork the assembly that holds it with \
             assembly.fork(), edit the copy's placements, and fork a target part with \
             part.fork() before changing its geometry"
        )));
    }
    Ok(())
}

#[pyclass(module = "golf_py", frozen, eq, hash)]
#[derive(Clone, Eq, Hash, PartialEq)]
pub(crate) struct OccurrenceRef(pub(crate) api::OccurrenceRef);

type OccurrenceArgs<'py> = (String, Bound<'py, PyTuple>);
type OccurrenceReduction<'py> = (Bound<'py, pyo3::types::PyType>, OccurrenceArgs<'py>);
type AssemblyReduction<'py> = (
    Bound<'py, pyo3::types::PyType>,
    (String,),
    OccurrenceArgs<'py>,
);

fn occurrence_id(text: &str) -> PyResult<OccurrenceId> {
    text.parse()
        .map_err(|_| PyValueError::new_err("invalid occurrence identity"))
}

#[pymethods]
impl OccurrenceRef {
    #[new]
    fn new(root: &str, path: Vec<String>) -> PyResult<Self> {
        if path.is_empty() || path.len() > AssemblyLayout::MAX_DEPTH {
            return Err(PyValueError::new_err("invalid occurrence path length"));
        }
        Ok(Self(api::OccurrenceRef {
            root: occurrence_id(root)?,
            path: path
                .iter()
                .map(|id| occurrence_id(id))
                .collect::<PyResult<_>>()?,
        }))
    }

    #[getter]
    fn root(&self) -> String {
        self.0.root.to_string()
    }

    #[getter]
    fn path<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.0.path.iter().map(ToString::to_string))
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<OccurrenceReduction<'py>> {
        Ok((py.get_type::<Self>(), (self.root(), self.path(py)?)))
    }
}

#[pyclass(module = "golf_py", frozen)]
struct PlacedThreadReport {
    #[pyo3(get)]
    occurrence_ref: OccurrenceRef,
    threads: Vec<api::PossibleThread>,
}

#[pymethods]
impl PlacedThreadReport {
    #[getter]
    fn threads(&self) -> Vec<py::PossibleThread> {
        self.threads.iter().cloned().map(Into::into).collect()
    }
}

#[pyclass(module = "golf_py", frozen)]
pub(super) struct PlacedPart {
    #[pyo3(get)]
    pub(super) part: Py<py::Part>,
    #[pyo3(get)]
    path: Py<PyTuple>,
    #[pyo3(get)]
    pub(super) occurrence_ref: OccurrenceRef,
    pub(super) location: api::Location,
    pub(super) bodies: Option<Vec<api::Body>>,
}

#[pymethods]
impl PlacedPart {
    #[getter]
    fn location(&self) -> py::Location {
        self.location.into()
    }

    #[getter]
    fn bodies(&self) -> Option<Vec<py::Body>> {
        self.bodies
            .as_deref()
            .map(|bodies| super::py_handles(bodies, py::Body))
    }

    /// The part as this occurrence places it, to measure: the part itself where it places the
    /// product, otherwise a read-only copy holding only the placed bodies.
    fn placed(&self, py: Python<'_>) -> PyResult<Py<py::Part>> {
        let Some(bodies) = &self.bodies else {
            return Ok(self.part.clone_ref(py));
        };
        let copy = self
            .part
            .bind(py)
            .try_borrow()?
            .0
            .with_only_bodies(bodies)
            .map_err(error)?;
        Py::new(py, py::Part(copy))
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        let restore = py.import("golf_py")?.getattr("_restore_placed_part")?;
        let args = (
            self.part.bind(py),
            self.path.bind(py),
            self.occurrence_ref.clone(),
            self.location.position().to_array(),
            self.location.pose().rotation().to_array(),
            self.bodies(),
        )
            .into_pyobject(py)?;
        Ok((restore, args))
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.part)?;
        visit.call(&self.path)
    }
}

pub(super) fn location_from_arrays(
    position: [f64; 3],
    rotation: [f64; 4],
) -> PyResult<api::Location> {
    api::Location::from_pose(Isometry3::from_parts(
        Vector3::from_array(position),
        Rotation3::from_array(rotation),
    ))
    .map_err(error)
}

#[pyfunction]
fn _restore_placed_part(
    py: Python<'_>,
    part: Py<py::Part>,
    path: Py<PyTuple>,
    occurrence_ref: PyRef<'_, OccurrenceRef>,
    position: [f64; 3],
    rotation: [f64; 4],
    bodies: Option<Vec<PyRef<'_, py::Body>>>,
) -> PyResult<PlacedPart> {
    // An occurrence explicitly owns its part, so detached IDs from ordinary pickle
    // can be resolved here, just as when iterating the original placement.
    let bodies = api_bodies(bodies)
        .map(|chosen| current_bodies(&chosen, &part.bind(py).try_borrow()?.0))
        .transpose()?;
    Ok(PlacedPart {
        part,
        path,
        occurrence_ref: (*occurrence_ref).clone(),
        location: location_from_arrays(position, rotation)?,
        bodies,
    })
}

/// The bodies of `part` that `chosen` became, each once, in the order the selections give them.
fn current_bodies(chosen: &[api::Body], part: &api::Part) -> PyResult<Vec<api::Body>> {
    let mut found = Vec::new();
    for body in chosen {
        for now in body.resolve(part).map_err(error)? {
            if !found.contains(&now) {
                found.push(now);
            }
        }
    }
    Ok(found)
}

/// The bodies `target` places: `None` for its product, otherwise `bodies`, which must each be a
/// body of the part `target` or of its history.
fn chosen_bodies(
    target: &Bound<'_, PyAny>,
    bodies: Option<Vec<api::Body>>,
) -> PyResult<Option<Vec<api::Body>>> {
    let Some(bodies) = bodies else {
        return Ok(None);
    };
    let part = target_part(target)?;
    let part = part.try_borrow()?;
    // Each selection is kept as given, so that a later target, or a load, resolves it again. Only
    // a selection given twice, with the same identity it was first given out as, is kept once.
    let mut chosen: Vec<api::Body> = Vec::new();
    for body in bodies {
        body.resolve(&part.0).map_err(error)?;
        if !chosen.iter().any(|kept| kept.chosen() == body.chosen()) {
            chosen.push(body);
        }
    }
    Ok(Some(chosen))
}

/// The part a placement that chooses bodies places.
fn target_part<'a, 'py>(target: &'a Bound<'py, PyAny>) -> PyResult<&'a Bound<'py, py::Part>> {
    target
        .cast::<py::Part>()
        .map_err(|_| PyTypeError::new_err("only a placement of a Part can choose bodies"))
}

/// The API bodies of `bodies`.
fn api_bodies(bodies: Option<Vec<PyRef<'_, py::Body>>>) -> Option<Vec<api::Body>> {
    bodies.map(|bodies| bodies.iter().map(|body| body.0).collect())
}

impl Placement {
    fn target_ref(&self) -> PyResult<&Py<PyAny>> {
        self.target
            .as_ref()
            .ok_or_else(|| PyValueError::new_err("placement has been cleared"))
    }

    // Check object identity before borrowing a candidate. An ancestor can already
    // be mutably borrowed by the setter that requested this walk.
    fn validate(target: &Bound<'_, PyAny>, forbidden: usize) -> PyResult<()> {
        if target.is_instance_of::<py::Part>() {
            return Ok(());
        }
        let assembly = target
            .cast::<Assembly>()
            .map_err(|_| PyTypeError::new_err("expected Part or Assembly"))?;
        let mut stack = vec![assembly.clone()];
        let mut seen = HashSet::new();
        while let Some(node) = stack.pop() {
            let key = node.as_ptr() as usize;
            if key == forbidden {
                return Err(PyValueError::new_err(
                    "placement would form an assembly cycle",
                ));
            }
            if seen.insert(key) {
                for child in &node.try_borrow()?.children {
                    if child.as_ptr() as usize == forbidden {
                        return Err(PyValueError::new_err(
                            "placement would form an assembly cycle",
                        ));
                    }
                    let placement = child.bind(node.py()).try_borrow()?;
                    if let Ok(next) = placement.target_ref()?.bind(node.py()).cast::<Assembly>() {
                        stack.push(next.clone());
                    }
                }
            }
        }
        Ok(())
    }

    fn duplicate(&self, py: Python<'_>) -> PyResult<Self> {
        Ok(Self {
            occurrence_id: self.occurrence_id,
            target: Some(self.target_ref()?.clone_ref(py)),
            location: self.location,
            name: self.name.clone(),
            colour: self.colour,
            bodies: self.bodies.clone(),
            read_only: false,
        })
    }
}

#[pymethods]
impl Placement {
    /// Whether this places a saved input an analysis reads, whose fields do not change. A fork of
    /// the assembly that holds it gives an editable copy.
    #[getter]
    fn read_only(&self) -> bool {
        self.read_only
    }

    #[getter]
    fn target(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(self.target_ref()?.clone_ref(py))
    }

    #[setter]
    fn set_target(slf: &Bound<'_, Self>, target: Bound<'_, PyAny>) -> PyResult<()> {
        writable(slf.try_borrow()?.read_only, "placement")?;
        Self::validate(&target, slf.as_ptr() as usize)?;
        let bodies = slf.try_borrow()?.bodies.clone();
        let bodies = chosen_bodies(&target, bodies)?;
        let mut placement = slf.try_borrow_mut()?;
        placement.target = Some(target.unbind());
        placement.bodies = bodies;
        Ok(())
    }

    /// The bodies of the target part it places, or `None` for the part's product.
    #[getter]
    fn bodies(&self) -> Option<Vec<py::Body>> {
        self.bodies
            .as_deref()
            .map(|bodies| super::py_handles(bodies, py::Body))
    }

    #[setter]
    fn set_bodies(
        &mut self,
        py: Python<'_>,
        bodies: Option<Vec<PyRef<'_, py::Body>>>,
    ) -> PyResult<()> {
        writable(self.read_only, "placement")?;
        self.bodies = chosen_bodies(self.target_ref()?.bind(py), api_bodies(bodies))?;
        Ok(())
    }

    #[getter]
    fn location(&self) -> py::Location {
        self.location.into()
    }

    #[setter]
    fn set_location(&mut self, location: &py::Location) -> PyResult<()> {
        writable(self.read_only, "placement")?;
        self.location = location.0;
        Ok(())
    }

    #[setter]
    fn set_name(&mut self, name: Option<String>) -> PyResult<()> {
        writable(self.read_only, "placement")?;
        self.name = name;
        Ok(())
    }

    #[getter]
    fn colour(&self) -> Option<ColourTuple> {
        self.colour.map(colour_tuple)
    }

    #[setter]
    fn set_colour(&mut self, rgba: Option<Vec<Option<f64>>>) -> PyResult<()> {
        writable(self.read_only, "placement")?;
        self.colour = rgba
            .map(|values| colour("placement.colour", &values))
            .transpose()?;
        Ok(())
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        let restore = py.import("golf_py")?.getattr("_restore_placement")?;
        let args = (
            self.target_ref()?.bind(py),
            self.occurrence_id.to_string(),
            self.location.position().to_array(),
            self.location.pose().rotation().to_array(),
            self.name.as_deref(),
            self.colour(),
            // The selections as they were given, which loading keeps as they are.
            self.bodies
                .as_ref()
                .map(|bodies| {
                    bodies
                        .iter()
                        .map(|body| {
                            Ok(pyo3::types::PyBytes::new(py, &body.saved().map_err(error)?))
                        })
                        .collect::<PyResult<Vec<_>>>()
                })
                .transpose()?,
        )
            .into_pyobject(py)?;
        Ok((restore, args))
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.target)
    }

    fn __clear__(&mut self) {
        self.target = None;
    }
}

/// Makes `placement`, read with a saved input an analysis reads, refuse changes.
#[pyfunction]
fn _read_only_placement(placement: &Bound<'_, Placement>) -> PyResult<()> {
    placement.try_borrow_mut()?.read_only = true;
    Ok(())
}

#[pyfunction]
fn _restore_placement(
    target: Bound<'_, PyAny>,
    identity: &str,
    position: [f64; 3],
    rotation: [f64; 4],
    name: Option<String>,
    rgba: Option<Vec<Option<f64>>>,
    bodies: Option<Vec<Vec<u8>>>,
) -> PyResult<Placement> {
    Placement::validate(&target, 0)?;
    let bodies = bodies
        .map(|bodies| {
            let part = target_part(&target)?.try_borrow()?;
            bodies
                .iter()
                .map(|saved| api::Body::from_saved_selection_in(saved, &part.0).map_err(error))
                .collect::<PyResult<Vec<_>>>()
        })
        .transpose()?;
    Ok(Placement {
        occurrence_id: occurrence_id(identity)?,
        bodies: chosen_bodies(&target, bodies)?,
        target: Some(target.unbind()),
        location: location_from_arrays(position, rotation)?,
        name,
        colour: rgba
            .map(|values| colour("placement.colour", &values))
            .transpose()?,
        read_only: false,
    })
}

#[pymethods]
impl Assembly {
    #[new]
    #[pyo3(signature = (name=String::new()))]
    fn new(name: String) -> Self {
        Self {
            occurrence_id: OccurrenceId::new(),
            name,
            children: Vec::new(),
            read_only: false,
        }
    }

    #[setter]
    fn set_name(&mut self, name: String) -> PyResult<()> {
        writable(self.read_only, "assembly")?;
        self.name = name;
        Ok(())
    }

    /// Whether this is a saved input an analysis reads, whose placements do not change.
    /// `fork()` gives an editable copy.
    #[getter]
    fn read_only(&self) -> bool {
        self.read_only
    }

    #[getter]
    fn placements<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.children.iter().map(|item| item.bind(py)))
    }

    #[pyo3(signature = (target, name=None, location=None, colour=None, bodies=None))]
    fn place(
        slf: &Bound<'_, Self>,
        target: Bound<'_, PyAny>,
        name: Option<String>,
        location: Option<&py::Location>,
        colour: Option<Vec<Option<f64>>>,
        bodies: Option<Vec<PyRef<'_, py::Body>>>,
    ) -> PyResult<Py<Placement>> {
        writable(slf.try_borrow()?.read_only, "assembly")?;
        Placement::validate(&target, slf.as_ptr() as usize)?;
        let child = Py::new(
            slf.py(),
            Placement {
                occurrence_id: OccurrenceId::new(),
                bodies: chosen_bodies(&target, api_bodies(bodies))?,
                target: Some(target.unbind()),
                location: location.map_or(api::Location::IDENTITY, |loc| loc.0),
                name,
                colour: colour
                    .map(|values| super::colour("place", &values))
                    .transpose()?,
                read_only: false,
            },
        )?;
        slf.try_borrow_mut()?
            .children
            .push(child.clone_ref(slf.py()));
        Ok(child)
    }

    fn remove(&mut self, index: usize) -> PyResult<Py<Placement>> {
        writable(self.read_only, "assembly")?;
        if index >= self.children.len() {
            return Err(PyIndexError::new_err("placement index out of range"));
        }
        Ok(self.children.remove(index))
    }

    fn reorder(&mut self, index: usize, new_index: usize) -> PyResult<()> {
        writable(self.read_only, "assembly")?;
        if index >= self.children.len() || new_index >= self.children.len() {
            return Err(PyIndexError::new_err("placement index out of range"));
        }
        let child = self.children.remove(index);
        self.children.insert(new_index, child);
        Ok(())
    }

    fn fork(&self, py: Python<'_>) -> PyResult<Self> {
        Ok(Self {
            occurrence_id: self.occurrence_id,
            name: self.name.clone(),
            children: self
                .children
                .iter()
                .map(|child| Py::new(py, child.bind(py).try_borrow()?.duplicate(py)?))
                .collect::<PyResult<_>>()?,
            read_only: false,
        })
    }

    fn __copy__(&self, py: Python<'_>) -> PyResult<Self> {
        self.fork(py)
    }

    fn iter_unique_parts(slf: &Bound<'_, Self>) -> PartIterator {
        PartIterator::new(slf, true)
    }

    fn iter_placed_parts(slf: &Bound<'_, Self>) -> PartIterator {
        PartIterator::new(slf, false)
    }

    /// One report per placement in `iter_placed_parts` order. Use `report.occurrence_ref` to
    /// locate the part for `report.threads`. Only placed bodies contribute candidates or mating
    /// evidence. Face handles refer to the definition.
    fn possible_threads(slf: &Bound<'_, Self>) -> PyResult<Vec<PlacedThreadReport>> {
        let py = slf.py();
        let mut iterator = PartIterator::new(slf, false);
        let mut placed = Vec::new();
        while let Some(item) = iterator.__next__(py)? {
            let item = item.bind(py).cast::<PlacedPart>()?.borrow();
            placed.push((
                item.part.clone_ref(py),
                item.location,
                item.bodies.clone(),
                item.occurrence_ref.clone(),
            ));
        }
        let parts = placed
            .iter()
            .map(|(part, ..)| {
                part.bind(py)
                    .try_borrow()
                    .map_err(|_| super::part_in_use("possible_threads"))
            })
            .collect::<PyResult<Vec<_>>>()?;
        let input = parts
            .iter()
            .zip(&placed)
            .map(|(part, (_, location, bodies, _))| (&part.0, *location, bodies.as_deref()))
            .collect::<Vec<_>>();
        Ok(api::possible_threads_placed(&input)
            .map_err(error)?
            .into_iter()
            .zip(&placed)
            .map(|(threads, (_, _, _, reference))| PlacedThreadReport {
                threads,
                occurrence_ref: reference.clone(),
            })
            .collect())
    }

    /// Measures selections in the explicitly supplied part occurrences.
    #[pyo3(signature = (selections, occurrences, settings = None, pairs = None))]
    fn measure(
        &self,
        py: Python<'_>,
        selections: Vec<super::measurement::SelectionArg>,
        occurrences: Vec<PyRef<'_, OccurrenceRef>>,
        settings: Option<&py::MeasurementSettings>,
        pairs: Option<crate::inspection::MeasurementPairs>,
    ) -> PyResult<py::MeasurementReport> {
        super::measurement::measure_assembly(self, py, selections, occurrences, settings, pairs)
    }

    /// The placement and entity `selection` names in this assembly: a `golf.selection.v1`
    /// selection as `golf pick` or `golf inspect` gives it, as JSON text or a dict.
    ///
    /// The selection's `assembly_occurrence`, or else its `occurrence`, must start at this
    /// assembly. The placed part must be the selection's saved definition, a later version of
    /// it, or a load of either; an unrelated part is refused even where the placement ids
    /// match. The entity must be one the placement draws. Use `part.face_by_id` for a part that
    /// is not placed.
    fn resolve_selection(
        &self,
        py: Python<'_>,
        selection: Bound<'_, PyAny>,
    ) -> PyResult<(PlacedPart, Py<PyAny>)> {
        const OP: &str = "resolve_selection";
        let failure = |kind, message: String| error(api::ModelError::new(kind, OP, message));
        let text = match selection.extract::<String>() {
            Ok(text) => text,
            Err(_) => py
                .import("json")?
                .call_method1("dumps", (selection,))?
                .extract::<String>()?,
        };
        let selection: golf_live_protocol::EntitySelection =
            serde_json::from_str(&text).map_err(|e| {
                failure(
                    api::ErrorKind::InvalidArgument,
                    format!("not a selection: {e}"),
                )
            })?;
        let definition: golf::part::PartKey = selection.definition.parse().map_err(|_| {
            failure(
                api::ErrorKind::InvalidArgument,
                format!("{:?} is not a revision id", selection.definition),
            )
        })?;
        let id: api::StableEntityId =
            selection
                .id
                .parse()
                .map_err(|e: api::ParseStableEntityIdError| {
                    failure(api::ErrorKind::InvalidArgument, e.to_string())
                })?;
        if id.history != definition.stream() {
            return Err(failure(
                api::ErrorKind::InvalidArgument,
                format!("{id} was not given out by the history of {definition}"),
            ));
        }
        // The display root places the returned assembly, so its path ends with the returned
        // assembly's own path to the same placement.
        if let (Some(returned), Some(displayed)) =
            (&selection.assembly_occurrence, &selection.occurrence)
            && (displayed.path.len() <= returned.path.len()
                || !displayed.path.ends_with(&returned.path))
        {
            return Err(failure(
                api::ErrorKind::InvalidArgument,
                "the selection's two placement paths name different placements".to_owned(),
            ));
        }
        let root = self.occurrence_id.to_string();
        let reference = [&selection.assembly_occurrence, &selection.occurrence]
            .into_iter()
            .flatten()
            .find(|reference| reference.root == root)
            .ok_or_else(|| {
                failure(
                    api::ErrorKind::WrongPart,
                    match (&selection.assembly_occurrence, &selection.occurrence) {
                        (None, None) => "the selection names no placement; use \
                                         part.face_by_id on the part it names"
                            .to_owned(),
                        _ => {
                            "the selection's placement belongs to another assembly root".to_owned()
                        }
                    },
                )
            })?;
        let reference = OccurrenceRef(api::OccurrenceRef {
            root: occurrence_id(&reference.root)?,
            path: reference
                .path
                .iter()
                .map(|id| occurrence_id(id))
                .collect::<PyResult<_>>()?,
        });
        let placed = self.resolve_occurrence(py, &reference)?;
        let part = placed.part.bind(py).try_borrow()?;
        let key = part.0.part().key();
        if key != definition
            && key.stream() != definition.stream()
            && !part.0.part().restored_from_stream(definition.stream())
        {
            return Err(failure(
                api::ErrorKind::WrongPart,
                format!(
                    "the placement now places part {key}, which is not {definition} or a load \
                     or later version of it"
                ),
            ));
        }
        let entity = part.0.entity_by_stable_id(&id).map_err(error)?;
        if !part
            .0
            .places_entity(entity, placed.bodies.as_deref())
            .map_err(error)?
        {
            return Err(failure(
                api::ErrorKind::NotFound,
                format!("{id} is not in the bodies the placement places"),
            ));
        }
        drop(part);
        let entity = super::entity(py, entity)?;
        Ok((placed, entity))
    }

    /// Resolves a saved part occurrence against this assembly.
    pub(super) fn resolve_occurrence(
        &self,
        py: Python<'_>,
        reference: &OccurrenceRef,
    ) -> PyResult<PlacedPart> {
        const OP: &str = "resolve_occurrence";
        let missing = |message| error(api::ModelError::new(api::ErrorKind::NotFound, OP, message));
        if reference.0.root != self.occurrence_id {
            return Err(error(api::ModelError::new(
                api::ErrorKind::WrongPart,
                OP,
                "occurrence belongs to a different assembly root",
            )));
        }
        let mut path = Vec::new();
        let mut location = api::Location::IDENTITY;
        let mut target: Option<Py<PyAny>> = None;
        for &id in &reference.0.path {
            let nested = target
                .as_ref()
                .map(|target| target.bind(py).cast::<Self>())
                .transpose()
                .map_err(|_| missing("occurrence path continues past a part"))?;
            let nested = nested.map(Bound::try_borrow).transpose()?;
            let assembly = nested.as_deref().unwrap_or(self);
            let mut found = None;
            for (index, child) in assembly.children.iter().enumerate() {
                let child = child.bind(py).try_borrow()?;
                if child.occurrence_id == id {
                    found = Some((index, child));
                    break;
                }
            }
            let (index, child) = found.ok_or_else(|| missing("missing occurrence placement"))?;
            path.push(index);
            location = (location * child.location).map_err(error)?;
            let next = child.target_ref()?.clone_ref(py);
            if path.len() == reference.0.path.len() {
                let part = next
                    .bind(py)
                    .cast::<py::Part>()
                    .map_err(|_| missing("occurrence path ends at an assembly"))?;
                let bodies = child
                    .bodies
                    .as_deref()
                    .map(|chosen| current_bodies(chosen, &part.try_borrow()?.0))
                    .transpose()?;
                return Ok(PlacedPart {
                    part: part.clone().unbind(),
                    path: PyTuple::new(py, path)?.unbind(),
                    occurrence_ref: reference.clone(),
                    location,
                    bodies,
                });
            }
            drop(child);
            drop(nested);
            target = Some(next);
        }
        Err(error(api::ModelError::new(
            api::ErrorKind::InvalidArgument,
            OP,
            "invalid occurrence path length",
        )))
    }

    /// Matches the parts and placements of this assembly, the earlier revision, with `after`.
    #[pyo3(signature = (
        after,
        assignments = None,
        *,
        automatic = true,
        frame = None,
        anchor = None,
        anchor_local = None,
        before_import = None,
        after_import = None,
        options = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn compare_parts(
        slf: &Bound<'_, Self>,
        after: &Bound<'_, Self>,
        assignments: Option<&Bound<'_, super::part_comparison::PartAssignments>>,
        automatic: bool,
        frame: Option<&py::Location>,
        anchor: Option<(PyRef<'_, OccurrenceRef>, PyRef<'_, OccurrenceRef>)>,
        anchor_local: Option<&py::Location>,
        before_import: Option<&Bound<'_, PyAny>>,
        after_import: Option<&Bound<'_, PyAny>>,
        options: Option<&super::part_comparison::PartMatchOptions>,
    ) -> PyResult<super::part_comparison::PartMatches> {
        super::part_comparison::compare_parts(
            slf,
            after,
            super::part_comparison::Request {
                assignments,
                automatic,
                frame: frame.map(|location| location.0),
                anchor: anchor.map(|(before, after)| (before.0.clone(), after.0.clone())),
                anchor_local: anchor_local.map(|location| location.0),
                before_import,
                after_import,
                options,
            },
        )
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<AssemblyReduction<'py>> {
        Ok((
            py.get_type::<Self>(),
            (self.name.clone(),),
            (self.occurrence_id.to_string(), self.placements(py)?),
        ))
    }

    fn __setstate__(slf: &Bound<'_, Self>, state: (String, Vec<Py<Placement>>)) -> PyResult<()> {
        let (identity, children) = state;
        writable(slf.try_borrow()?.read_only, "assembly")?;
        let identity = occurrence_id(&identity)?;
        let mut seen = HashSet::new();
        for child in &children {
            if !seen.insert(child.bind(slf.py()).try_borrow()?.occurrence_id) {
                return Err(PyValueError::new_err("repeated placement identity"));
            }
            Placement::validate(
                child
                    .bind(slf.py())
                    .try_borrow()?
                    .target_ref()?
                    .bind(slf.py()),
                slf.as_ptr() as usize,
            )?;
        }
        let mut assembly = slf.try_borrow_mut()?;
        assembly.occurrence_id = identity;
        assembly.children = children;
        Ok(())
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        self.children.iter().try_for_each(|child| visit.call(child))
    }

    fn __clear__(&mut self) {
        self.children.clear();
    }
}

/// One placed part of an assembly, as a comparison reads it.
pub(super) struct Leaf<'py> {
    pub(super) reference: api::OccurrenceRef,
    pub(super) part: Bound<'py, PyAny>,
    /// The part's frame in the root's frame, composed through every placement on the path.
    pub(super) world: api::Location,
    /// The bodies as the placement chose them, or `None` for the part's product.
    pub(super) bodies: Option<Vec<api::Body>>,
    /// The placement's name, or the part's where it has none.
    pub(super) name: Option<String>,
    /// The name of each placement on the path.
    pub(super) path_names: Vec<String>,
}

impl Assembly {
    /// The root identity a comparison records.
    pub(super) fn occurrence_id(&self) -> OccurrenceId {
        self.occurrence_id
    }

    /// How many placements expanding this assembly gives, nested ones included, counting each
    /// shared assembly once in `counted`.
    fn placement_count(
        slf: &Bound<'_, Self>,
        depth: usize,
        counted: &mut HashMap<usize, usize>,
    ) -> PyResult<usize> {
        if depth > AssemblyLayout::MAX_DEPTH {
            return Err(PyValueError::new_err("assembly nesting limit exceeded"));
        }
        let key = slf.as_ptr() as usize;
        if let Some(&count) = counted.get(&key) {
            return Ok(count);
        }
        let py = slf.py();
        let mut count = 0usize;
        for child in &slf.try_borrow()?.children {
            let target = child.bind(py).try_borrow()?.target_ref()?.clone_ref(py);
            let nested = match target.bind(py).cast::<Self>() {
                Ok(nested) => Self::placement_count(nested, depth + 1, counted)?,
                Err(_) => 0,
            };
            count = count.saturating_add(1).saturating_add(nested);
        }
        counted.insert(key, count);
        Ok(count)
    }

    /// Every placed part, depth first in placement order, each with its occurrence reference.
    pub(super) fn leaves<'py>(slf: &Bound<'py, Self>) -> PyResult<Vec<Leaf<'py>>> {
        let py = slf.py();
        let root = slf.try_borrow()?.occurrence_id;
        let mut leaves = Vec::new();
        let mut stack = vec![(slf.clone(), Vec::new(), Vec::new(), api::Location::IDENTITY)];
        if Self::placement_count(slf, 0, &mut HashMap::new())? > AssemblyLayout::MAX_OCCURRENCES {
            return Err(PyValueError::new_err("assembly occurrence limit exceeded"));
        }
        while let Some((assembly, path, names, location)) = stack.pop() {
            let assembly = assembly.try_borrow()?;
            let mut nested = Vec::new();
            for child in &assembly.children {
                let child = child.bind(py).try_borrow()?;
                let mut child_path: Vec<OccurrenceId> = path.clone();
                child_path.push(child.occurrence_id);
                if child_path.len() > AssemblyLayout::MAX_DEPTH {
                    return Err(PyValueError::new_err("assembly nesting limit exceeded"));
                }
                let mut child_names: Vec<String> = names.clone();
                child_names.push(child.name.clone().unwrap_or_default());
                let world = (location * child.location).map_err(error)?;
                let target = child.target_ref()?.bind(py).clone();
                match target.cast_into::<Self>() {
                    Ok(nested_assembly) => {
                        nested.push((nested_assembly, child_path, child_names, world));
                    }
                    Err(target) => {
                        let part = target.into_inner();
                        part.cast::<py::Part>()?;
                        leaves.push(Leaf {
                            reference: api::OccurrenceRef {
                                root,
                                path: child_path,
                            },
                            part,
                            world,
                            bodies: child.bodies.clone(),
                            name: child.name.clone(),
                            path_names: child_names,
                        });
                    }
                }
            }
            // Keep placement order: the stack visits the first nested assembly next.
            stack.extend(nested.into_iter().rev());
        }
        Ok(leaves)
    }
}

/// Read each placement when reached. Queuing targets here would keep replaced parts alive.
enum Frame {
    Root(Py<Assembly>),
    Nested(Py<PyWeakrefReference>),
}

impl Frame {
    fn assembly<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Assembly>> {
        match self {
            Self::Root(root) => Ok(root.bind(py).clone()),
            Self::Nested(weak) => Ok(weak
                .bind(py)
                .upgrade()
                .ok_or_else(|| PyValueError::new_err("assembly removed during traversal"))?
                .cast_into::<Assembly>()?),
        }
    }
}

struct Pending {
    assembly: Frame,
    last: Option<Py<PyWeakrefReference>>,
    next: usize,
    end: usize,
    location: api::Location,
    occurrence_id: Option<OccurrenceId>,
}

#[pyclass(module = "golf_py")]
struct PartIterator {
    scheduled: usize,
    pending: Vec<Pending>,
    // A removed target can die and its address can be reused during traversal.
    visited: Option<std::collections::HashMap<usize, Py<PyWeakrefReference>>>,
}

impl PartIterator {
    fn new(root: &Bound<'_, Assembly>, unique: bool) -> Self {
        Self {
            scheduled: 1,
            pending: vec![Pending {
                assembly: Frame::Root(root.clone().unbind()),
                last: None,
                next: 0,
                end: usize::MAX,
                location: api::Location::IDENTITY,
                occurrence_id: None,
            }],
            visited: unique.then(Default::default),
        }
    }

    // A placement can be removed, moved or retargeted between calls. Only resume
    // a nested frame if the same definition is still reachable at that path.
    fn resume(&mut self, py: Python<'_>) -> PyResult<()> {
        for depth in 0..self.pending.len() {
            let (parents, descendants) = self.pending.split_at_mut(depth + 1);
            let parent = &mut parents[depth];
            let Some(last) = &parent.last else { continue };
            let assembly = parent.assembly.assembly(py)?;
            let assembly = assembly.try_borrow()?;
            let index = parent.next - 1;
            let previous = last.bind(py).upgrade();
            let current = previous.as_ref().and_then(|old| {
                let same = |p: &Py<Placement>| old.is(p.bind(py));
                if assembly.children.get(index).is_some_and(same) {
                    Some(index)
                } else {
                    assembly.children.iter().position(same)
                }
            });
            if let Some(position) = current {
                if position > index {
                    // Reordering moved this placement beyond the current cursor.
                    self.pending.truncate(depth + 1);
                    break;
                }
                // Removing an earlier sibling shifts this path, but its module
                // still has children to visit.
                parent.end -= index - position;
                parent.next = position + 1;
                let placement = &assembly.children[position];
                let Some(child) = descendants.first_mut() else {
                    break;
                };
                let Frame::Nested(weak) = &child.assembly else {
                    unreachable!("only the first iterator frame can be the root")
                };
                let placement = placement.bind(py).try_borrow()?;
                let target = placement.target_ref()?.bind(py);
                if weak.bind(py).upgrade().is_some_and(|old| old.is(target)) {
                    if self.visited.is_none() {
                        child.location = (parent.location * placement.location).map_err(error)?;
                    }
                    continue;
                }
            } else {
                // A simultaneous append can hide a removal. Only finish the
                // original siblings, even when they share the removed target.
                parent.end = (parent.end - 1).min(assembly.children.len());
                parent.next = index;
                parent.last = None;
            }
            self.pending.truncate(depth + 1);
            break;
        }
        Ok(())
    }

    fn finish_leaf(&mut self) {
        if self.pending.iter().all(|node| node.next == node.end) {
            self.pending.clear();
            self.visited = None;
        }
    }
}

#[pymethods]
impl PartIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&mut self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        self.resume(py)?;
        while let Some(mut node) = self.pending.pop() {
            let child = {
                let current = node.assembly.assembly(py)?;
                let assembly = current.try_borrow()?;
                let fresh = node.end == usize::MAX;
                if fresh {
                    // Appends during traversal belong to the next iteration.
                    node.end = assembly.children.len();
                }
                if fresh && self.visited.is_none() {
                    self.scheduled = self.scheduled.saturating_add(assembly.children.len());
                    let message = if self.pending.len() >= AssemblyLayout::MAX_DEPTH {
                        Some("assembly nesting limit exceeded")
                    } else if self.scheduled > AssemblyLayout::MAX_OCCURRENCES {
                        Some("assembly occurrence limit exceeded")
                    } else {
                        None
                    };
                    if let Some(message) = message {
                        self.pending.clear();
                        return Err(PyValueError::new_err(message));
                    }
                }
                if node.next >= node.end {
                    // An interrupted module may still have unseen parts at another placement.
                    if let (Some(visited), Frame::Nested(weak)) = (&mut self.visited, node.assembly)
                    {
                        visited.insert(current.as_ptr() as usize, weak);
                    }
                    continue;
                }
                let Some(child) = assembly.children.get(node.next) else {
                    continue;
                };
                child.clone_ref(py)
            };
            node.last = Some(PyWeakrefReference::new(child.bind(py))?.unbind());
            node.next += 1;
            let parent_location = node.location;
            self.pending.push(node);
            let placement = child.bind(py).try_borrow()?;
            let target = placement.target_ref()?.bind(py);
            let location = if let Some(visited) = &mut self.visited {
                let address = target.as_ptr() as usize;
                if visited
                    .get(&address)
                    .is_some_and(|seen| seen.bind(py).upgrade().is_some())
                {
                    continue;
                }
                if target.is_instance_of::<py::Part>() {
                    visited.insert(address, PyWeakrefReference::new(target)?.unbind());
                }
                api::Location::IDENTITY
            } else {
                (parent_location * placement.location).map_err(error)?
            };
            if let Ok(assembly) = target.cast::<Assembly>() {
                self.pending.push(Pending {
                    assembly: Frame::Nested(PyWeakrefReference::new(assembly)?.unbind()),
                    last: None,
                    next: 0,
                    end: usize::MAX,
                    location,
                    occurrence_id: Some(placement.occurrence_id),
                });
                continue;
            }
            if self.visited.is_some() {
                self.finish_leaf();
                return Ok(Some(target.clone().unbind()));
            }
            let part = target.cast::<py::Part>()?;
            let bodies = placement
                .bodies
                .as_deref()
                .map(|chosen| current_bodies(chosen, &part.try_borrow()?.0))
                .transpose()?;
            let root = self.pending[0]
                .assembly
                .assembly(py)?
                .try_borrow()?
                .occurrence_id;
            let occurrence_ref = OccurrenceRef(api::OccurrenceRef {
                root,
                path: self
                    .pending
                    .iter()
                    .filter_map(|node| node.occurrence_id)
                    .chain(std::iter::once(placement.occurrence_id))
                    .collect(),
            });
            let placed = PlacedPart {
                occurrence_ref,
                part: part.clone().unbind(),
                path: PyTuple::new(py, self.pending.iter().map(|node| node.next - 1))?.unbind(),
                location,
                bodies,
            };
            self.finish_leaf();
            return Ok(Some(Py::new(py, placed)?.into_any()));
        }
        self.visited = None;
        Ok(None)
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        for node in &self.pending {
            if let Some(last) = &node.last {
                visit.call(last)?;
            }
            match &node.assembly {
                Frame::Root(root) => visit.call(root)?,
                Frame::Nested(weak) => visit.call(weak)?,
            }
        }
        if let Some(visited) = &self.visited {
            visited.values().try_for_each(|target| visit.call(target))?;
        }
        Ok(())
    }

    fn __clear__(&mut self) {
        self.pending.clear();
        self.visited = None;
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(pyo3::wrap_pyfunction!(_session_from_snapshot, m)?)?;
    m.add_class::<StepImport>()?;
    m.add_class::<TransferImport>()?;
    m.add_function(pyo3::wrap_pyfunction!(import_transfer, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(import_cadir, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(import_cadir_file, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(import_cad_file, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(import_step, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(import_step_file, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(export_step, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(export_step_file, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(export_transfer, m)?)?;
    m.add_class::<Assembly>()?;
    m.add_class::<Placement>()?;
    m.add_class::<PlacedPart>()?;
    m.add_class::<PlacedThreadReport>()?;
    m.add_class::<OccurrenceRef>()?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_placed_part, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_pickle_assembly, m)?)?;
    m.add_class::<AssemblySnapshot>()?;
    m.add_function(pyo3::wrap_pyfunction!(_decode_assembly, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_assembly, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_read_only_placement, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_placement, m)?)
}

use golf::transfer::AssemblyDefinition;
use golf::transfer::AssemblyLayout;
use golf::transfer::Definition;
use golf::transfer::PlacementRecord;
use golf::transfer::geometry::Transform;

#[derive(Default)]
struct Definitions {
    indices: std::collections::HashMap<usize, Definition>,
    parts: Vec<std::sync::Arc<api::Part>>,
    assemblies: Vec<Py<Assembly>>,
}

impl Definitions {
    fn index(&mut self, object: &Bound<'_, PyAny>) -> PyResult<Definition> {
        let key = object.as_ptr() as usize;
        if let Some(&target) = self.indices.get(&key) {
            return Ok(target);
        }
        let target = if let Ok(part) = object.cast::<py::Part>() {
            let index = self.parts.len();
            self.parts
                .push(std::sync::Arc::new(part.try_borrow()?.0.snapshot()));
            Definition::Part(index)
        } else {
            let index = self.assemblies.len();
            self.assemblies
                .push(object.cast::<Assembly>()?.clone().unbind());
            Definition::Assembly(index)
        };
        self.indices.insert(key, target);
        Ok(target)
    }

    fn capture(
        py: Python<'_>,
        candidates: Vec<(Py<PyAny>, Option<String>)>,
        retained: Vec<Py<PyAny>>,
    ) -> PyResult<api::AssemblyModel> {
        let mut definitions = Self::default();
        let mut roots = candidates
            .iter()
            .map(|(obj, name)| {
                Ok(PlacementRecord {
                    occurrence_id: OccurrenceId::new(),
                    target: definitions.index(obj.bind(py))?,
                    name: name.clone(),
                    location: Transform::default(),
                    colour: None,
                    bodies: None,
                })
            })
            .collect::<PyResult<Vec<_>>>()?;
        retained
            .iter()
            .try_for_each(|obj| definitions.index(obj.bind(py)).map(|_| ()))?;
        let mut assemblies = Vec::new();
        while let Some(next) = definitions.assemblies.get(assemblies.len()) {
            let next = next.clone_ref(py);
            let assembly = next.bind(py).try_borrow()?;
            let children = assembly
                .children
                .iter()
                .map(|child| {
                    let child = child.bind(py).try_borrow()?;
                    let target = definitions.index(child.target_ref()?.bind(py))?;
                    let bodies = match (target, &child.bodies) {
                        (Definition::Part(index), Some(bodies)) => {
                            // The selections as given, for a load to resolve again.
                            let part = &definitions.parts[index];
                            bodies
                                .iter()
                                .try_for_each(|body| body.resolve(part).map(|_| ()))
                                .map_err(error)?;
                            Some(bodies.iter().map(api::Body::chosen).collect())
                        }
                        _ => None,
                    };
                    Ok(PlacementRecord {
                        occurrence_id: child.occurrence_id,
                        target,
                        location: Transform::from_kernel(child.location.pose()),
                        name: child.name.clone(),
                        colour: child.colour.map(Into::into),
                        bodies,
                    })
                })
                .collect::<PyResult<_>>()?;
            assemblies.push(AssemblyDefinition {
                occurrence_id: assembly.occurrence_id,
                name: assembly.name.clone(),
                children,
            });
        }
        // A metadata-only assembly does not hide directly returned display roots.
        let children = |target| match target {
            Definition::Assembly(index) => assemblies[index].children.as_slice(),
            Definition::Part(_) => &[],
        };
        let mut pending: Vec<_> = roots
            .iter()
            .flat_map(|root| children(root.target))
            .collect();
        let mut nested = HashSet::new();
        while let Some(child) = pending.pop() {
            if nested.insert(child.target) {
                pending.extend(children(child.target));
            }
        }
        // Repeated aliases retain the first candidate name and one display placement.
        roots.retain(|row| nested.insert(row.target));
        let layout = AssemblyLayout {
            assemblies,
            roots,
            name: "model".into(),
            ..Default::default()
        };
        layout
            .validate(definitions.parts.len())
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(api::AssemblyModel {
            parts: definitions.parts,
            layout,
        })
    }
}

#[pyfunction]
fn _pickle_assembly<'py>(
    py: Python<'py>,
    candidates: Vec<(Py<PyAny>, Option<String>)>,
    retained: Vec<Py<PyAny>>,
) -> PyResult<Bound<'py, pyo3::types::PyBytes>> {
    let model = Definitions::capture(py, candidates, retained)?;
    super::compressed_snapshot(py, model.pickle_bytes())
}

type Restored = (Vec<Py<py::Part>>, Vec<Py<Assembly>>, Py<Assembly>);

/// The snapshot's parts are the saved versions, read-only. An editable load forks each, so that
/// two loads give independent parts; a read-only load gives the saved versions and placements
/// that refuse changes.
fn restore(py: Python<'_>, model: &api::AssemblyModel, read_only: bool) -> PyResult<Restored> {
    let parts = model
        .parts
        .iter()
        .map(|part| {
            let part = match read_only {
                true => part.snapshot(),
                false => part.fork_loaded().map_err(error)?,
            };
            Py::new(py, py::Part(part))
        })
        .collect::<PyResult<Vec<_>>>()?;
    let assemblies = model
        .layout
        .assemblies
        .iter()
        .map(|row| {
            Py::new(
                py,
                Assembly {
                    occurrence_id: row.occurrence_id,
                    name: row.name.clone(),
                    children: Vec::new(),
                    read_only,
                },
            )
        })
        .collect::<PyResult<Vec<_>>>()?;
    let children = |rows: &[PlacementRecord]| {
        rows.iter()
            .map(|row| {
                let target = match row.target {
                    Definition::Part(index) => parts[index].clone_ref(py).into_any(),
                    Definition::Assembly(index) => assemblies[index].clone_ref(py).into_any(),
                };
                let bodies = match (row.target, &row.bodies) {
                    (_, None) => None,
                    (Definition::Part(index), Some(bodies)) => {
                        let part = parts[index].bind(py).try_borrow()?;
                        Some(
                            bodies
                                .iter()
                                .map(|&body| {
                                    api::Body::from_chosen_in(body, &part.0).map_err(error)
                                })
                                .collect::<PyResult<Vec<_>>>()?,
                        )
                    }
                    (Definition::Assembly(_), Some(_)) => {
                        return Err(PyValueError::new_err(
                            "a saved placement of an assembly chooses bodies",
                        ));
                    }
                };
                Py::new(
                    py,
                    Placement {
                        occurrence_id: row.occurrence_id,
                        target: Some(target),
                        location: api::Location::from_pose(
                            *row.location
                                .to_kernel()
                                .map_err(|e| PyValueError::new_err(e.to_string()))?
                                .raw(),
                        )
                        .map_err(error)?,
                        name: row.name.clone(),
                        colour: row
                            .colour
                            .map(|c| c.to_kernel())
                            .transpose()
                            .map_err(|e| PyValueError::new_err(e.to_string()))?,
                        bodies,
                        read_only,
                    },
                )
            })
            .collect::<PyResult<Vec<_>>>()
    };
    for (obj, row) in assemblies.iter().zip(&model.layout.assemblies) {
        obj.bind(py).try_borrow_mut()?.children = children(&row.children)?;
    }
    let root = Py::new(
        py,
        Assembly {
            occurrence_id: model.layout.occurrence_id,
            name: model.layout.name.clone(),
            children: children(&model.layout.roots)?,
            read_only,
        },
    )?;
    Ok((parts, assemblies, root))
}

#[pyclass(name = "_AssemblySnapshot", module = "golf_py")]
struct AssemblySnapshot(api::AssemblyModel);

#[pymethods]
impl AssemblySnapshot {
    #[pyo3(signature = (read_only=false))]
    fn restore(&self, py: Python<'_>, read_only: bool) -> PyResult<Restored> {
        restore(py, &self.0, read_only)
    }
}

#[pyfunction]
fn _decode_assembly(py: Python<'_>, frame: &[u8]) -> PyResult<AssemblySnapshot> {
    let data = golf_pickle::decompress(frame, super::pickle_build(py)?)?;
    Ok(AssemblySnapshot(
        api::AssemblyModel::from_pickle_bytes(&data).map_err(error)?,
    ))
}

#[pyfunction]
fn _restore_assembly(py: Python<'_>, frame: &[u8]) -> PyResult<Restored> {
    _decode_assembly(py, frame)?.restore(py, false)
}

#[pyfunction]
fn _session_from_snapshot(
    py: Python<'_>,
    frame: &[u8],
    feature_version: u32,
) -> PyResult<py::Session> {
    let model = _decode_assembly(py, frame)?;
    let mut run = golf_session::Run::from_saved_model(&model.0)
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let mut session = golf_session::Session::new();
    session
        .commit(&mut run)
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    session.set_feature_version(feature_version);
    Ok(session.into())
}

#[pyclass(module = "golf_py")]
pub(super) struct StepImport {
    #[pyo3(get)]
    assembly: Py<Assembly>,
    warnings: Vec<String>,
    complete: bool,
    report: api::ReadReport,
}

#[pymethods]
impl StepImport {
    /// What the import read and left out, to pass to `Assembly.compare_parts`.
    pub(super) fn evidence(&self) -> super::part_comparison::ImportEvidence {
        super::part_comparison::ImportEvidence::of(
            &self.warnings,
            self.complete,
            self.report.faces_skipped,
            self.report.voids_reversed,
        )
    }

    fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }
    fn is_complete(&self) -> bool {
        self.complete
    }
    fn num_faces(&self) -> usize {
        self.report.faces
    }

    fn faces_skipped(&self) -> usize {
        self.report.faces_skipped
    }

    fn num_edges(&self) -> usize {
        self.report.edges
    }

    fn recognised(&self) -> usize {
        self.report.recognised
    }

    fn surfaces_recognised(&self) -> usize {
        self.report.surfaces_recognised
    }

    fn tolerances_raised(&self) -> usize {
        self.report.tolerances_raised
    }

    fn largest_gap(&self) -> f64 {
        self.report.largest_gap
    }

    fn tolerances_raised_to_faces(&self) -> usize {
        self.report.tolerances_raised_to_faces
    }

    fn largest_face_gap(&self) -> f64 {
        self.report.largest_face_gap
    }

    fn largest_recognised(&self) -> f64 {
        self.report.largest_recognised
    }

    fn tolerances_capped(&self) -> usize {
        self.report.tolerances_capped
    }

    fn largest_stated_tolerance(&self) -> f64 {
        self.report.largest_stated_tolerance
    }

    fn edges_lowered(&self) -> usize {
        self.report.edges_lowered
    }

    fn slivers_collapsed(&self) -> usize {
        self.report.slivers_collapsed
    }

    fn widest_sliver(&self) -> f64 {
        self.report.widest_sliver
    }

    fn slivers_kept(&self) -> usize {
        self.report.slivers_kept
    }
}

#[pyfunction]
#[pyo3(signature = (data, max_length=None, search_limit=None))]
fn import_step(
    py: Python<'_>,
    data: &[u8],
    max_length: Option<f64>,
    search_limit: Option<usize>,
) -> PyResult<StepImport> {
    let options =
        crate::files::step_options("import_step", max_length, search_limit).map_err(error)?;
    step_result(
        py,
        api::AssemblyImport::from_step(data, &options).map_err(error)?,
    )
}

fn imported_root(py: Python<'_>, model: api::AssemblyModel) -> PyResult<Py<Assembly>> {
    let top = sole_assembly(&model.layout);
    let (_, assemblies, root) = restore(py, &model, false)?;
    Ok(top.map_or(root, |i| assemblies[i].clone_ref(py)))
}

fn step_result(py: Python<'_>, imported: api::AssemblyImport) -> PyResult<StepImport> {
    Ok(StepImport {
        assembly: imported_root(py, imported.model)?,
        warnings: imported.warnings,
        report: imported.report,
        complete: imported.complete,
    })
}

#[pyfunction]
#[pyo3(signature = (path, max_length=None, search_limit=None))]
fn import_step_file(
    py: Python<'_>,
    path: std::path::PathBuf,
    max_length: Option<f64>,
    search_limit: Option<usize>,
) -> PyResult<StepImport> {
    const OP: &str = "import_step_file";
    let options = crate::files::step_options(OP, max_length, search_limit).map_err(error)?;
    let data = std::fs::read(&path).map_err(|e| file_error(OP, &path, e))?;
    let imported = api::AssemblyImport::from_step(&data, &options)
        .map_err(|e| error(api::ModelError { operation: OP, ..e }))?;
    step_result(py, imported)
}

fn step_model(value: Bound<'_, PyAny>) -> PyResult<api::AssemblyModel> {
    let py = value.py();
    let candidates = if value.is_instance_of::<Assembly>() || value.is_instance_of::<py::Part>() {
        vec![(value.unbind(), None)]
    } else {
        let root = Py::new(py, Assembly::new(String::new()))?;
        for part in value.extract::<Vec<Py<py::Part>>>()? {
            Assembly::place(
                root.bind(py),
                part.into_bound(py).into_any(),
                None,
                None,
                None,
                None,
            )?;
        }
        vec![(root.into_any(), None)]
    };
    Definitions::capture(py, candidates, Vec::new())
}

#[pyfunction]
#[pyo3(signature = (value, threads=py::ThreadOutput::Cosmetic))]
fn export_step<'py>(
    value: Bound<'py, PyAny>,
    threads: py::ThreadOutput,
) -> PyResult<Bound<'py, pyo3::types::PyBytes>> {
    let py = value.py();
    let options = api::StepOptions {
        threads: threads.into(),
    };
    let text = step_model(value)?
        .export_step_with(&options)
        .map_err(error)?;
    Ok(pyo3::types::PyBytes::new(py, text.as_bytes()))
}

#[pyfunction]
#[pyo3(signature = (value, path, threads=py::ThreadOutput::Cosmetic))]
fn export_step_file(
    value: Bound<'_, PyAny>,
    path: std::path::PathBuf,
    threads: py::ThreadOutput,
) -> PyResult<()> {
    const OP: &str = "export_step_file";
    let options = api::StepOptions {
        threads: threads.into(),
    };
    let text = step_model(value)?
        .export_step_with(&options)
        .map_err(|e| error(api::ModelError { operation: OP, ..e }))?;
    std::fs::write(&path, text).map_err(|e| file_error(OP, &path, e))
}

fn file_error(operation: &'static str, path: &std::path::Path, e: std::io::Error) -> PyErr {
    error(api::ModelError::new(
        api::ErrorKind::Io,
        operation,
        format!("{}: {e}", path.display()),
    ))
}

#[pyfunction]
#[pyo3(signature = (assembly, chord=0.1, angle=15., preserve_ids=false))]
fn export_transfer<'py>(
    assembly: Bound<'py, Assembly>,
    chord: f64,
    angle: f64,
    preserve_ids: bool,
) -> PyResult<Bound<'py, pyo3::types::PyBytes>> {
    let py = assembly.py();
    let mut model =
        Definitions::capture(py, vec![(assembly.into_any().unbind(), None)], Vec::new())?;
    let root = &model.layout.assemblies[0];
    model.layout.occurrence_id = root.occurrence_id;
    model.layout.name = root.name.clone();
    model.layout.roots = root.children.clone();
    let data = model
        .export_transfer(chord, angle, preserve_ids)
        .map_err(error)?;
    Ok(pyo3::types::PyBytes::new(py, &data))
}

#[pyfunction]
fn import_cad_file(py: Python<'_>, path: std::path::PathBuf) -> PyResult<StepImport> {
    step_result(py, read_cad(&path).map_err(error)?)
}

fn read_cad(path: &std::path::Path) -> api::Result<api::AssemblyImport> {
    const OPERATION: &str = "import_cad_file";
    if path
        .as_os_str()
        .as_encoded_bytes()
        .last_chunk::<11>()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b".cadir.json"))
    {
        return cadir(golf_cadir_io::read_path(path), OPERATION);
    }
    if golf::xt_io::opens(path) {
        return api::AssemblyImport::from_parasolid_file(path).map_err(|e| api::ModelError {
            operation: OPERATION,
            ..e
        });
    }
    Err(api::ModelError::new(
        api::ErrorKind::Unsupported,
        OPERATION,
        "unsupported format; supported formats: .cadir.json, .x_t, .x_b, .xmt_txt, .xmt_bin, .sldprt, .par, .psm, NX .prt, .sldasm",
    ))
}

fn cadir(
    result: Result<golf_cadir_io::CadRead, golf_cadir_io::ReadError>,
    operation: &'static str,
) -> api::Result<api::AssemblyImport> {
    let read =
        result.map_err(|e| api::ModelError::new(api::ErrorKind::Io, operation, e.to_string()))?;
    let mut imported = api::AssemblyImport::from_read(read.step)
        .map_err(|e| api::ModelError { operation, ..e })?;
    imported.complete &= !read.incomplete;
    imported.warnings.extend(read.warnings);
    Ok(imported)
}

#[pyfunction]
fn import_cadir(py: Python<'_>, data: &[u8]) -> PyResult<StepImport> {
    step_result(
        py,
        cadir(golf_cadir_io::read(data), "import_cadir").map_err(error)?,
    )
}

#[pyfunction]
fn import_cadir_file(py: Python<'_>, path: std::path::PathBuf) -> PyResult<StepImport> {
    step_result(
        py,
        cadir(golf_cadir_io::read_path(&path), "import_cadir_file").map_err(error)?,
    )
}

fn sole_assembly(layout: &AssemblyLayout) -> Option<usize> {
    let [row] = layout.roots.as_slice() else {
        return None;
    };
    let Definition::Assembly(index) = row.target else {
        return None;
    };
    let own_name = &layout.assemblies[index].name;
    (row.name.as_ref().is_none_or(|name| name == own_name)
        && row.colour.is_none()
        && row.location == Transform::default())
    .then_some(index)
}

type ImportedPartIds = Vec<api::TransferEntity>;

#[pyclass(module = "golf_py")]
struct TransferImport {
    #[pyo3(get)]
    assembly: Py<Assembly>,
    // Edits preserve a stream. A fork or replacement has its own file identity.
    imported_parts: std::collections::HashMap<golf::part::PartStreamKey, ImportedPartIds>,
    warnings: Vec<String>,
    display: Option<String>,
}

impl TransferImport {
    fn ids_at(&self, py: Python<'_>, path: &[usize]) -> PyResult<&[api::TransferEntity]> {
        let mut target = self.assembly.clone_ref(py).into_any();
        for &index in path {
            let node = target
                .bind(py)
                .cast::<Assembly>()
                .map_err(|_| PyIndexError::new_err("path continues past a part"))?;
            let assembly = node.try_borrow()?;
            let Some(child) = assembly.children.get(index) else {
                return Err(PyIndexError::new_err("placement index out of range"));
            };
            let next = child.bind(py).try_borrow()?.target_ref()?.clone_ref(py);
            drop(assembly);
            target = next;
        }
        if let Ok(part) = target.bind(py).cast::<py::Part>() {
            let stream = part.try_borrow()?.0.part().key().stream();
            if let Some(ids) = self.imported_parts.get(&stream) {
                return Ok(ids);
            }
        }
        Err(PyIndexError::new_err(
            "path does not select an imported part occurrence",
        ))
    }
}

#[pymethods]
impl TransferImport {
    /// Returns every file ID and its imported handle at this index path.
    fn entity_rows(&self, py: Python<'_>, path: Vec<usize>) -> PyResult<Vec<(String, Py<PyAny>)>> {
        self.ids_at(py, &path)?
            .iter()
            .map(|row| Ok((row.file_id.clone(), super::entity(py, row.entity)?)))
            .collect()
    }
    fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }
    fn display(&self) -> Option<&str> {
        self.display.as_deref()
    }
}

#[pyfunction]
fn import_transfer(py: Python<'_>, data: &[u8]) -> PyResult<TransferImport> {
    let result = api::AssemblyTransferImport::read(data).map_err(error)?;
    let display = result
        .display
        .map(|d| serde_json::to_string(&d))
        .transpose()
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let (parts, _, root) = restore(py, &result.model, false)?;
    let imported_parts = parts
        .into_iter()
        .zip(result.entities)
        .map(|(part, ids)| {
            let stream = part.bind(py).try_borrow()?.0.part().key().stream();
            Ok((stream, ids))
        })
        .collect::<PyResult<_>>()?;
    Ok(TransferImport {
        assembly: root,
        imported_parts,
        warnings: result.warnings,
        display,
    })
}

impl From<api::OccurrenceRef> for OccurrenceRef {
    fn from(reference: api::OccurrenceRef) -> Self {
        Self(reference)
    }
}
