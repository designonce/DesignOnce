/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The detail of placed parts in Python: entity matches of each member pair, and the material a
//! group of members removes, adds and keeps, with every handle on the parts the members place.

use std::sync::Arc;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::pyclass::PyTraverseError;
use pyo3::pyclass::PyVisit;
use pyo3::types::PyTuple;

use super::assembly::OccurrenceRef;
use super::error;
use crate::api;
use crate::py;

/// A part as one placement places it: its owners, at its pose in the frame of the comparison.
pub(crate) struct PyMember {
    pub part: Py<py::Part>,
    pub occurrence: Arc<api::OccurrenceRef>,
    /// The chosen owners, from `Part::selected_owners`; `None` for the part's product.
    pub owners: Option<Vec<api::Owner>>,
    /// From the part's coordinates to the comparison's frame.
    pub pose: api::Location,
}

/// The borrowed parts of `members`, to make API members of.
fn borrowed<'py>(py: Python<'py>, members: &[PyMember]) -> PyResult<Vec<PyRef<'py, py::Part>>> {
    members
        .iter()
        .map(|member| Ok(member.part.bind(py).try_borrow()?))
        .collect()
}

fn api_members<'a>(
    members: &'a [PyMember],
    parts: &'a [PyRef<'_, py::Part>],
) -> Vec<api::DetailMember<'a>> {
    members
        .iter()
        .zip(parts)
        .map(|(member, part)| api::DetailMember {
            part: &part.0,
            owners: member.owners.as_deref(),
            pose: member.pose,
        })
        .collect()
}

/// The entity matches of each before and after member, by the members' indices, from the
/// transforms their poses give. Nothing is fitted.
pub(crate) fn entity_details(
    py: Python<'_>,
    before: &[PyMember],
    after: &[PyMember],
    tolerance: Option<f64>,
) -> PyResult<Vec<(usize, usize, Py<py::EntityMatches>)>> {
    let tolerance = match tolerance {
        None => api::Tolerance::Default,
        Some(distance) => api::Tolerance::given(distance)
            .map_err(|e| PyValueError::new_err(format!("the tolerance is {distance}: {e}")))?,
    };
    let (before_parts, after_parts) = (borrowed(py, before)?, borrowed(py, after)?);
    let results = api::compare_member_entities(
        &api_members(before, &before_parts),
        &api_members(after, &after_parts),
        tolerance,
    )
    .map_err(error)?;
    results
        .into_iter()
        .map(|result| {
            let matches = Py::new(py, py::EntityMatches::from(result.matches))?;
            Ok((result.before, result.after, matches))
        })
        .collect()
}

/// The material diff of the members, with the diff options given or the defaults.
pub(crate) fn material_details(
    py: Python<'_>,
    before: &[PyMember],
    after: &[PyMember],
    options: api::DiffOptions,
) -> PyResult<MaterialDiff> {
    let (before_parts, after_parts) = (borrowed(py, before)?, borrowed(py, after)?);
    let delta = api::material_diff(
        &api_members(before, &before_parts),
        &api_members(after, &after_parts),
        &options,
    )
    .map_err(error)?;
    MaterialDiff::new(py, delta, before, after)
}

/// A face of a member's part that a face of a `MaterialDiff` lies on.
#[pyclass(module = "golf_py", frozen, from_py_object)]
#[derive(Clone)]
pub struct SourceFace {
    /// `"before"` or `"after"`.
    #[pyo3(get)]
    side: &'static str,
    /// The index of the member on that side.
    #[pyo3(get)]
    member: usize,
    occurrence: Arc<api::OccurrenceRef>,
    face: api::Face,
}

#[pymethods]
impl SourceFace {
    /// Resolve this occurrence on the source assembly to get the part that owns the face.
    #[getter]
    fn occurrence_ref(&self) -> OccurrenceRef {
        OccurrenceRef((*self.occurrence).clone())
    }

    /// The face of the member's part, as it was when compared.
    #[getter]
    fn face(&self) -> py::Face {
        py::Face(self.face)
    }

    fn __repr__(&self) -> String {
        format!("SourceFace(side={:?}, member={})", self.side, self.member)
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        let restore = py.import("golf_py")?.getattr("_restore_source_face")?;
        let args =
            (self.side, self.member, self.occurrence_ref(), self.face()).into_pyobject(py)?;
        PyTuple::new(py, [restore, args.into_any()])
    }
}

/// A face of `MaterialDiff.part` and the members' faces it lies on.
#[pyclass(module = "golf_py", frozen, from_py_object)]
#[derive(Clone)]
pub struct MaterialFace {
    face: api::Face,
    sources: Vec<SourceFace>,
}

#[pymethods]
impl MaterialFace {
    /// The face of `MaterialDiff.part`.
    #[getter]
    fn face(&self) -> py::Face {
        py::Face(self.face)
    }

    /// The members' faces it lies on, before members first; empty where none is known.
    #[getter]
    fn sources(&self) -> Vec<SourceFace> {
        self.sources.clone()
    }

    fn __repr__(&self) -> String {
        format!("MaterialFace(sources={})", self.sources.len())
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        let restore = py.import("golf_py")?.getattr("_restore_material_face")?;
        let args = (self.face(), self.sources()).into_pyobject(py)?;
        PyTuple::new(py, [restore, args.into_any()])
    }
}

/// One region of a `MaterialDiff`: removed, added or common.
#[pyclass(module = "golf_py", frozen, from_py_object)]
#[derive(Clone)]
pub struct MaterialRegion {
    /// `"removed"`, `"added"` or `"common"`.
    #[pyo3(get)]
    role: &'static str,
    /// Its index among the diff's regions of that role.
    #[pyo3(get)]
    index: usize,
    body: Option<api::Body>,
    faces: Vec<MaterialFace>,
    /// How many faces of the body lie on no known face of a member.
    #[pyo3(get)]
    unattributed: usize,
    /// Why some faces' sources could not be found, where the search for them failed.
    #[pyo3(get)]
    unattributed_reasons: Vec<String>,
    /// Why the region could not be added to `MaterialDiff.part`, where it could not.
    #[pyo3(get)]
    error: Option<String>,
}

#[pymethods]
impl MaterialRegion {
    /// The region's body in `MaterialDiff.part`, or `None` where it could not be made.
    #[getter]
    fn body(&self) -> Option<py::Body> {
        self.body.map(py::Body)
    }

    /// Each face of the body, with the members' faces it lies on.
    #[getter]
    fn faces(&self) -> Vec<MaterialFace> {
        self.faces.clone()
    }

    fn __repr__(&self) -> String {
        format!(
            "MaterialRegion(role={:?}, index={}, made={})",
            self.role,
            self.index,
            self.body.is_some()
        )
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        let restore = py.import("golf_py")?.getattr("_restore_material_region")?;
        let args = (
            self.role,
            self.index,
            self.body(),
            self.faces(),
            self.unattributed,
            self.unattributed_reasons.clone(),
            self.error.clone(),
        )
            .into_pyobject(py)?;
        PyTuple::new(py, [restore, args.into_any()])
    }
}

/// The numbers of a `MaterialDiff`, as it saves them.
type Numbers = (
    [f64; 4],
    [f64; 2],
    [f64; 2],
    [f64; 2],
    String,
    Option<String>,
    f64,
    Option<f64>,
    usize,
);

/// Where the placed solids of two groups of members differ: each side's solids united, then the
/// removed, added and common regions, in the frame of the members' poses. Volumes are in cubic
/// millimetres, lengths in millimetres.
#[pyclass(module = "golf_py", frozen)]
pub struct MaterialDiff {
    part: Py<py::Part>,
    regions: Vec<MaterialRegion>,
    totals: api::DiffTotals,
    /// Each side's united volume, before then after.
    #[pyo3(get)]
    volumes: (f64, f64),
    /// Each side's volume shared by more than one of its solids, counted once in `volumes`.
    #[pyo3(get)]
    overlap: (f64, f64),
    /// The removed and common volume less the before volume, then the added and common volume
    /// less the after volume: zero within the method's accuracy.
    #[pyo3(get)]
    balance: (f64, f64),
    /// `"exact"` or `"mesh"`.
    #[pyo3(get)]
    method: String,
    /// Why the exact Booleans were not used, where the method fell back to the meshes.
    #[pyo3(get)]
    fallback: Option<String>,
    /// The chord the regions were meshed at.
    #[pyo3(get)]
    chord: f64,
    /// For the mesh Booleans, how far either side's mesh may be from its faces.
    #[pyo3(get)]
    deviation: Option<f64>,
    /// How many regions of the mesh Booleans were left out as too thin or not in either side.
    #[pyo3(get)]
    ignored: usize,
}

impl MaterialDiff {
    fn new(
        py: Python<'_>,
        delta: api::MaterialDiff,
        before: &[PyMember],
        after: &[PyMember],
    ) -> PyResult<Self> {
        let regions = delta
            .regions
            .iter()
            .map(|region| MaterialRegion {
                role: region.role.as_str(),
                index: region.index,
                body: region.body,
                faces: region
                    .faces
                    .iter()
                    .map(|face| MaterialFace {
                        face: face.face,
                        sources: face
                            .sources
                            .iter()
                            .map(|source| SourceFace {
                                side: source.side.as_str(),
                                member: source.member,
                                occurrence: match source.side {
                                    api::MatchSide::Before => &before[source.member],
                                    api::MatchSide::After => &after[source.member],
                                    api::MatchSide::Both => {
                                        unreachable!("a source belongs to one member")
                                    }
                                }
                                .occurrence
                                .clone(),
                                face: source.face,
                            })
                            .collect(),
                    })
                    .collect(),
                unattributed: region.unattributed,
                unattributed_reasons: region.unattributed_reasons.clone(),
                error: region.error.clone(),
            })
            .collect();
        let [v0, v1] = delta.volumes;
        let [o0, o1] = delta.overlap;
        let [b0, b1] = delta.balance;
        Ok(Self {
            totals: delta.diff.totals(),
            method: delta.diff.method.name().to_owned(),
            fallback: delta.diff.fallback.clone(),
            chord: delta.diff.chord,
            deviation: delta.diff.deviation,
            ignored: delta.diff.ignored,
            part: Py::new(py, py::Part(delta.part))?,
            regions,
            volumes: (v0, v1),
            overlap: (o0, o1),
            balance: (b0, b1),
        })
    }

    fn bodies(&self, role: &str) -> Vec<py::Body> {
        self.regions
            .iter()
            .filter(|region| region.role == role)
            .filter_map(|region| region.body.map(py::Body))
            .collect()
    }
}

#[pymethods]
impl MaterialDiff {
    /// One part holding a body for each region that could be made.
    #[getter]
    fn part(&self, py: Python<'_>) -> Py<py::Part> {
        self.part.clone_ref(py)
    }

    /// The bodies of the removed regions, largest first.
    #[getter]
    fn removed(&self) -> Vec<py::Body> {
        self.bodies("removed")
    }

    /// The bodies of the added regions, largest first.
    #[getter]
    fn added(&self) -> Vec<py::Body> {
        self.bodies("added")
    }

    /// The bodies of the common regions, largest first.
    #[getter]
    fn common(&self) -> Vec<py::Body> {
        self.bodies("common")
    }

    /// Every region, removed then added then common, made or not.
    #[getter]
    fn regions(&self) -> Vec<MaterialRegion> {
        self.regions.clone()
    }

    /// The volume of each kind of region, regions that could not be made included.
    #[getter]
    fn totals(&self) -> py::DiffTotals {
        py::DiffTotals::from(self.totals)
    }

    /// How many regions could not be added to `part`.
    #[getter]
    fn unmaterialised(&self) -> usize {
        self.regions
            .iter()
            .filter(|region| region.body.is_none())
            .count()
    }

    /// The totals, the method and any regions left out, in a few lines.
    fn summary(&self) -> String {
        let t = self.totals;
        let mut text = format!(
            "removed {:.6} mm³, added {:.6} mm³, common {:.6} mm³ ({})",
            t.removed, t.added, t.common, self.method
        );
        if let Some(why) = &self.fallback {
            text.push_str(&format!("\nthe exact Booleans were not used: {why}"));
        }
        if self.overlap.0 > 0. || self.overlap.1 > 0. {
            text.push_str(&format!(
                "\nshared volume counted once: before {:.6} mm³, after {:.6} mm³",
                self.overlap.0, self.overlap.1
            ));
        }
        let unmade = self.unmaterialised();
        if unmade > 0 {
            text.push_str(&format!("\n{unmade} regions could not be drawn"));
        }
        text
    }

    fn __repr__(&self) -> String {
        let t = self.totals;
        format!(
            "MaterialDiff(removed={:.6}, added={:.6}, common={:.6}, method={:?})",
            t.removed, t.added, t.common, self.method
        )
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        let restore = py.import("golf_py")?.getattr("_restore_material_diff")?;
        let t = self.totals;
        let numbers: Numbers = (
            [t.added, t.removed, t.common, t.net],
            [self.volumes.0, self.volumes.1],
            [self.overlap.0, self.overlap.1],
            [self.balance.0, self.balance.1],
            self.method.clone(),
            self.fallback.clone(),
            self.chord,
            self.deviation,
            self.ignored,
        );
        let args = (self.part.bind(py), self.regions(), numbers).into_pyobject(py)?;
        PyTuple::new(py, [restore, args.into_any()])
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.part)
    }
}

/// The side a `SourceFace` was saved with, read back.
fn saved_side(side: &str) -> PyResult<&'static str> {
    ["before", "after"]
        .into_iter()
        .find(|known| *known == side)
        .ok_or_else(|| PyValueError::new_err(format!("{side:?} is not a saved side")))
}

/// The role a `MaterialRegion` was saved with, read back.
fn saved_role(role: &str) -> PyResult<&'static str> {
    ["removed", "added", "common"]
        .into_iter()
        .find(|known| *known == role)
        .ok_or_else(|| PyValueError::new_err(format!("{role:?} is not a saved region role")))
}

#[pyfunction]
fn _restore_source_face(
    side: &str,
    member: usize,
    occurrence: PyRef<'_, OccurrenceRef>,
    face: PyRef<'_, py::Face>,
) -> PyResult<SourceFace> {
    Ok(SourceFace {
        side: saved_side(side)?,
        member,
        occurrence: Arc::new(occurrence.0.clone()),
        face: face.0,
    })
}

#[pyfunction]
fn _restore_material_face(face: PyRef<'_, py::Face>, sources: Vec<SourceFace>) -> MaterialFace {
    MaterialFace {
        face: face.0,
        sources,
    }
}

#[pyfunction]
#[pyo3(signature = (role, index, body, faces, unattributed, unattributed_reasons, error))]
fn _restore_material_region(
    role: &str,
    index: usize,
    body: Option<PyRef<'_, py::Body>>,
    faces: Vec<MaterialFace>,
    unattributed: usize,
    unattributed_reasons: Vec<String>,
    error: Option<String>,
) -> PyResult<MaterialRegion> {
    Ok(MaterialRegion {
        role: saved_role(role)?,
        index,
        body: body.map(|body| body.0),
        faces,
        unattributed,
        unattributed_reasons,
        error,
    })
}

#[pyfunction]
fn _restore_material_diff(
    part: Py<py::Part>,
    regions: Vec<MaterialRegion>,
    numbers: Numbers,
) -> MaterialDiff {
    let (totals, volumes, overlap, balance, method, fallback, chord, deviation, ignored) = numbers;
    let [added, removed, common, net] = totals;
    MaterialDiff {
        part,
        regions,
        totals: api::DiffTotals {
            added,
            removed,
            common,
            net,
        },
        volumes: (volumes[0], volumes[1]),
        overlap: (overlap[0], overlap[1]),
        balance: (balance[0], balance[1]),
        method,
        fallback,
        chord,
        deviation,
        ignored,
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<MaterialDiff>()?;
    m.add_class::<MaterialRegion>()?;
    m.add_class::<MaterialFace>()?;
    m.add_class::<SourceFace>()?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_material_diff, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_material_region, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_material_face, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_source_face, m)?)?;
    Ok(())
}
