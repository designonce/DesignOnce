/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashSet;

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

use super::ColourTuple;
use super::colour;
use super::colour_tuple;
use super::error;
use crate::api;
use crate::py;

#[pyclass(module = "golf_py")]
pub struct Assembly {
    #[pyo3(get, set)]
    name: String,
    children: Vec<Py<Placement>>,
}

#[pyclass(module = "golf_py")]
pub struct Placement {
    target: Option<Py<PyAny>>,
    location: api::Location,
    #[pyo3(get, set)]
    name: Option<String>,
    colour: Option<api::Colour>,
    /// The bodies of the target part it places, or `None` for the part's product.
    bodies: Option<Vec<api::Body>>,
}

#[pyclass(module = "golf_py", frozen)]
struct PlacedPart {
    #[pyo3(get)]
    part: Py<py::Part>,
    #[pyo3(get)]
    path: Py<PyTuple>,
    location: api::Location,
    bodies: Option<Vec<api::Body>>,
}

#[pymethods]
impl PlacedPart {
    #[getter]
    fn location(&self) -> py::Location {
        self.location.into()
    }

    #[getter]
    fn bodies(&self, py: Python<'_>) -> Option<Vec<py::Body>> {
        handles(self.bodies.as_deref(), self.part.bind(py).as_any())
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
            self.location.position().to_array(),
            self.location.pose().rotation().to_array(),
            self.bodies(py),
        )
            .into_pyobject(py)?;
        Ok((restore, args))
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.part)?;
        visit.call(&self.path)
    }
}

fn location_from_arrays(position: [f64; 3], rotation: [f64; 4]) -> PyResult<api::Location> {
    api::Location::from_pose(Isometry3::from_parts(
        Vector3::from_array(position),
        Rotation3::from_array(rotation),
    ))
    .map_err(error)
}

#[pyfunction]
fn _restore_placed_part(
    part: Py<py::Part>,
    path: Py<PyTuple>,
    position: [f64; 3],
    rotation: [f64; 4],
    bodies: Option<Vec<PyRef<'_, py::Body>>>,
) -> PyResult<PlacedPart> {
    Ok(PlacedPart {
        part,
        path,
        location: location_from_arrays(position, rotation)?,
        bodies: bodies.map(|bodies| bodies.iter().map(|body| body.0).collect()),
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

/// `bodies` as Python bodies: those of the history of `target`, the part that places them, held
/// by it, and others by the part they came from.
fn handles(bodies: Option<&[api::Body]>, target: &Bound<'_, PyAny>) -> Option<Vec<py::Body>> {
    let owner = target
        .cast::<py::Part>()
        .map_or_else(|_| super::Owner::default(), super::Owner::of);
    bodies.map(|bodies| {
        bodies
            .iter()
            .map(|&body| {
                let found = owner.only(body.history());
                match found.is_empty() {
                    true => py::Body::from(body),
                    false => py::Body(body, found),
                }
            })
            .collect()
    })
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
            target: Some(self.target_ref()?.clone_ref(py)),
            location: self.location,
            name: self.name.clone(),
            colour: self.colour,
            bodies: self.bodies.clone(),
        })
    }
}

#[pymethods]
impl Placement {
    #[getter]
    fn target(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(self.target_ref()?.clone_ref(py))
    }

    #[setter]
    fn set_target(slf: &Bound<'_, Self>, target: Bound<'_, PyAny>) -> PyResult<()> {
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
    fn bodies<'py>(&self, py: Python<'py>) -> PyResult<Option<Vec<PyRef<'py, py::Body>>>> {
        handles(self.bodies.as_deref(), self.target_ref()?.bind(py))
            .map(|bodies| {
                bodies
                    .into_iter()
                    .map(|body| Ok(Bound::new(py, body)?.borrow()))
                    .collect()
            })
            .transpose()
    }

    #[setter]
    fn set_bodies(
        &mut self,
        py: Python<'_>,
        bodies: Option<Vec<PyRef<'_, py::Body>>>,
    ) -> PyResult<()> {
        self.bodies = chosen_bodies(self.target_ref()?.bind(py), api_bodies(bodies))?;
        Ok(())
    }

    #[getter]
    fn location(&self) -> py::Location {
        self.location.into()
    }

    #[setter]
    fn set_location(&mut self, location: &py::Location) {
        self.location = location.0;
    }

    #[getter]
    fn colour(&self) -> Option<ColourTuple> {
        self.colour.map(colour_tuple)
    }

    #[setter]
    fn set_colour(&mut self, rgba: Option<Vec<Option<f64>>>) -> PyResult<()> {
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

#[pyfunction]
fn _restore_placement(
    target: Bound<'_, PyAny>,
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
        bodies: chosen_bodies(&target, bodies)?,
        target: Some(target.unbind()),
        location: location_from_arrays(position, rotation)?,
        name,
        colour: rgba
            .map(|values| colour("placement.colour", &values))
            .transpose()?,
    })
}

#[pymethods]
impl Assembly {
    #[new]
    #[pyo3(signature = (name=String::new()))]
    fn new(name: String) -> Self {
        Self {
            name,
            children: Vec::new(),
        }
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
        Placement::validate(&target, slf.as_ptr() as usize)?;
        let child = Py::new(
            slf.py(),
            Placement {
                bodies: chosen_bodies(&target, api_bodies(bodies))?,
                target: Some(target.unbind()),
                location: location.map_or(api::Location::IDENTITY, |loc| loc.0),
                name,
                colour: colour
                    .map(|values| super::colour("place", &values))
                    .transpose()?,
            },
        )?;
        slf.try_borrow_mut()?
            .children
            .push(child.clone_ref(slf.py()));
        Ok(child)
    }

    fn remove(&mut self, index: usize) -> PyResult<Py<Placement>> {
        if index >= self.children.len() {
            return Err(PyIndexError::new_err("placement index out of range"));
        }
        Ok(self.children.remove(index))
    }

    fn reorder(&mut self, index: usize, new_index: usize) -> PyResult<()> {
        if index >= self.children.len() || new_index >= self.children.len() {
            return Err(PyIndexError::new_err("placement index out of range"));
        }
        let child = self.children.remove(index);
        self.children.insert(new_index, child);
        Ok(())
    }

    fn fork(&self, py: Python<'_>) -> PyResult<Self> {
        Ok(Self {
            name: self.name.clone(),
            children: self
                .children
                .iter()
                .map(|child| Py::new(py, child.bind(py).try_borrow()?.duplicate(py)?))
                .collect::<PyResult<_>>()?,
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

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(
        Bound<'py, pyo3::types::PyType>,
        (String,),
        Bound<'py, PyTuple>,
    )> {
        Ok((
            py.get_type::<Self>(),
            (self.name.clone(),),
            self.placements(py)?,
        ))
    }

    fn __setstate__(slf: &Bound<'_, Self>, children: Vec<Py<Placement>>) -> PyResult<()> {
        for child in &children {
            Placement::validate(
                child
                    .bind(slf.py())
                    .try_borrow()?
                    .target_ref()?
                    .bind(slf.py()),
                slf.as_ptr() as usize,
            )?;
        }
        slf.try_borrow_mut()?.children = children;
        Ok(())
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        self.children.iter().try_for_each(|child| visit.call(child))
    }

    fn __clear__(&mut self) {
        self.children.clear();
    }
}

struct Pending {
    target: Py<PyAny>,
    path: Vec<usize>,
    location: api::Location,
    bodies: Option<Vec<api::Body>>,
}

#[pyclass(module = "golf_py")]
struct PartIterator {
    scheduled: usize,
    pending: Vec<Pending>,
    // Hold each visited object alive even if a caller removes it during iteration.
    visited: Option<std::collections::HashMap<usize, Py<PyAny>>>,
}

impl PartIterator {
    fn new(root: &Bound<'_, Assembly>, unique: bool) -> Self {
        Self {
            scheduled: 1,
            pending: vec![Pending {
                target: root.clone().into_any().unbind(),
                path: Vec::new(),
                location: api::Location::IDENTITY,
                bodies: None,
            }],
            visited: unique.then(Default::default),
        }
    }
}

#[pymethods]
impl PartIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&mut self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        while let Some(node) = self.pending.pop() {
            if let Some(visited) = &mut self.visited {
                match visited.entry(node.target.as_ptr() as usize) {
                    std::collections::hash_map::Entry::Occupied(_) => continue,
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert(node.target.clone_ref(py));
                    }
                }
            }
            if let Ok(part) = node.target.bind(py).cast::<py::Part>() {
                return Ok(Some(if self.visited.is_some() {
                    node.target
                } else {
                    let bodies = node
                        .bodies
                        .map(|chosen| current_bodies(&chosen, &part.try_borrow()?.0))
                        .transpose()?;
                    Py::new(
                        py,
                        PlacedPart {
                            part: part.clone().unbind(),
                            path: PyTuple::new(py, node.path)?.unbind(),
                            location: node.location,
                            bodies,
                        },
                    )?
                    .into_any()
                }));
            }
            let assembly = node.target.bind(py).cast::<Assembly>()?.try_borrow()?;
            if self.visited.is_none() {
                self.scheduled = self.scheduled.saturating_add(assembly.children.len());
                let message = if node.path.len() >= AssemblyLayout::MAX_DEPTH {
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
            for (index, child) in assembly.children.iter().enumerate().rev() {
                let child = child.bind(py).try_borrow()?;
                let (path, location) = if self.visited.is_some() {
                    (Vec::new(), api::Location::IDENTITY)
                } else {
                    let mut path = node.path.clone();
                    path.push(index);
                    (path, (node.location * child.location).map_err(error)?)
                };
                self.pending.push(Pending {
                    target: child.target_ref()?.clone_ref(py),
                    path,
                    location,
                    bodies: child.bodies.clone(),
                });
            }
        }
        Ok(None)
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        self.pending
            .iter()
            .try_for_each(|node| visit.call(&node.target))?;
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
    m.add_function(pyo3::wrap_pyfunction!(import_cad_file, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(import_step, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(import_step_file, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(export_step, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(export_step_file, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(export_transfer, m)?)?;
    m.add_class::<Assembly>()?;
    m.add_class::<Placement>()?;
    m.add_class::<PlacedPart>()?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_placed_part, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_pickle_assembly, m)?)?;
    m.add_class::<AssemblySnapshot>()?;
    m.add_function(pyo3::wrap_pyfunction!(_decode_assembly, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_assembly, m)?)?;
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
                        target,
                        location: Transform::from_kernel(child.location.pose()),
                        name: child.name.clone(),
                        colour: child.colour.map(Into::into),
                        bodies,
                    })
                })
                .collect::<PyResult<_>>()?;
            assemblies.push(AssemblyDefinition {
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
        let layout = AssemblyLayout { assemblies, roots };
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

fn restore(py: Python<'_>, model: &api::AssemblyModel) -> PyResult<Restored> {
    // The snapshot's parts were restored with their own histories; each load forks them again, so
    // that two loads of one snapshot give independent parts. Each load adds a fork link.
    let parts = model
        .parts
        .iter()
        .map(|part| Py::new(py, py::Part(part.fork_loaded().map_err(error)?)))
        .collect::<PyResult<Vec<_>>>()?;
    let assemblies = model
        .layout
        .assemblies
        .iter()
        .map(|row| Py::new(py, Assembly::new(row.name.clone())))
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
            name: "model".into(),
            children: children(&model.layout.roots)?,
        },
    )?;
    Ok((parts, assemblies, root))
}

#[pyclass(name = "_AssemblySnapshot", module = "golf_py")]
struct AssemblySnapshot(api::AssemblyModel);

#[pymethods]
impl AssemblySnapshot {
    fn restore(&self, py: Python<'_>) -> PyResult<Restored> {
        restore(py, &self.0)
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
    _decode_assembly(py, frame)?.restore(py)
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
struct StepImport {
    #[pyo3(get)]
    assembly: Py<Assembly>,
    warnings: Vec<String>,
    complete: bool,
    report: api::ReadReport,
}

#[pymethods]
impl StepImport {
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
    let (_, assemblies, root) = restore(py, &model)?;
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
fn export_step<'py>(value: Bound<'py, PyAny>) -> PyResult<Bound<'py, pyo3::types::PyBytes>> {
    let py = value.py();
    let text = step_model(value)?.export_step().map_err(error)?;
    Ok(pyo3::types::PyBytes::new(py, text.as_bytes()))
}

#[pyfunction]
fn export_step_file(value: Bound<'_, PyAny>, path: std::path::PathBuf) -> PyResult<()> {
    const OP: &str = "export_step_file";
    let text = step_model(value)?
        .export_step()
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
    let model = Definitions::capture(py, vec![(assembly.into_any().unbind(), None)], Vec::new())?;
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
    if golf::xt_io::opens(path) {
        return api::AssemblyImport::from_parasolid_file(path).map_err(|e| api::ModelError {
            operation: OPERATION,
            ..e
        });
    }
    #[cfg(feature = "cadmpeg")]
    {
        let read = golf_cadmpeg_io::read_path(path)
            .map_err(|e| api::ModelError::new(api::ErrorKind::Io, OPERATION, e.to_string()))?;
        let mut imported =
            api::AssemblyImport::from_read(read.step).map_err(|e| api::ModelError {
                operation: OPERATION,
                ..e
            })?;
        imported.complete &= read.left_out.is_empty();
        imported.warnings.extend(read.warnings);
        imported
            .warnings
            .extend(read.left_out.iter().map(|left| format!("left out {left}")));
        Ok(imported)
    }
    #[cfg(not(feature = "cadmpeg"))]
    {
        Err(api::ModelError::new(
            api::ErrorKind::Unsupported,
            OPERATION,
            "unsupported format; supported formats: .x_t, .x_b, .xmt_txt, .xmt_bin, .sldprt, .par, .psm, NX .prt, .sldasm",
        ))
    }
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

type ImportedPartIds = (Py<py::Part>, Vec<(String, api::EntityId)>);

#[pyclass(module = "golf_py")]
struct TransferImport {
    #[pyo3(get)]
    assembly: Py<Assembly>,
    // Keep imported wrappers alive so their addresses cannot be reused after removal.
    imported_parts: std::collections::HashMap<usize, ImportedPartIds>,
    warnings: Vec<String>,
    display: Option<String>,
}

impl TransferImport {
    fn ids_at(&self, py: Python<'_>, path: &[usize]) -> PyResult<&[(String, api::EntityId)]> {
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
        if let Some((_, ids)) = self.imported_parts.get(&(target.as_ptr() as usize)) {
            return Ok(ids);
        }
        Err(PyIndexError::new_err(
            "path does not select an imported part occurrence",
        ))
    }
}

#[pymethods]
impl TransferImport {
    fn file_ids(&self, py: Python<'_>, path: Vec<usize>) -> PyResult<Vec<String>> {
        Ok(self
            .ids_at(py, &path)?
            .iter()
            .map(|(file, _)| file.clone())
            .collect())
    }
    fn entity_ids(&self, py: Python<'_>, path: Vec<usize>) -> PyResult<Vec<String>> {
        Ok(self
            .ids_at(py, &path)?
            .iter()
            .map(|(_, entity)| entity.to_string())
            .collect())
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
    let top = sole_assembly(&result.model.layout);
    let display = result
        .display
        .map(|d| serde_json::to_string(&d))
        .transpose()
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let (parts, assemblies, root) = restore(py, &result.model)?;
    let imported_parts = parts
        .into_iter()
        .zip(result.ids)
        .map(|(part, ids)| (part.as_ptr() as usize, (part, ids)))
        .collect();
    Ok(TransferImport {
        assembly: top.map_or(root, |i| assemblies[i].clone_ref(py)),
        imported_parts,
        warnings: result.warnings,
        display,
    })
}
