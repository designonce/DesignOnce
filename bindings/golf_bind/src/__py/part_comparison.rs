/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `Assembly.compare_parts`: which parts and placements of two assemblies correspond, and the
//! detail of a chosen match, computed on request from the assemblies the caller passes again.

use std::collections::HashMap;
use std::sync::Arc;

use golf::part::OccurrenceId;
use golf::part::PartKey;
use golf_matching as native;
use pyo3::exceptions::PyIndexError;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::pyclass::PyTraverseError;
use pyo3::pyclass::PyVisit;
use pyo3::types::PyDict;
use pyo3::types::PyFrozenSet;
use pyo3::types::PyString;
use pyo3::types::PyTuple;
use serde::Deserialize;
use serde::Serialize;

use super::assembly::Assembly;
use super::assembly::OccurrenceRef;
use super::error;
use crate::api;
use crate::py;

const OP: &str = "compare_parts";

fn invalid(operation: &'static str, message: impl Into<String>) -> PyErr {
    error(api::ModelError::new(
        api::ErrorKind::InvalidArgument,
        operation,
        message.into(),
    ))
}

fn stale(operation: &'static str, message: impl Into<String>) -> PyErr {
    error(api::ModelError::new(
        api::ErrorKind::RefreshRequired,
        operation,
        format!(
            "{}; run compare_parts again on the current assemblies",
            message.into()
        ),
    ))
}

/// A rigid transform as saved: translation, then the rotation quaternion in x, y, z, w order.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Pose {
    translation: [f64; 3],
    rotation: [f64; 4],
}

impl Pose {
    fn of(location: api::Location) -> Self {
        Self {
            translation: location.position().to_array(),
            rotation: location.pose().rotation().to_array(),
        }
    }

    fn location(self) -> PyResult<api::Location> {
        super::assembly::location_from_arrays(self.translation, self.rotation)
    }
}

impl From<native::Transform> for Pose {
    fn from(transform: native::Transform) -> Self {
        Self {
            translation: transform.translation,
            rotation: transform.rotation,
        }
    }
}

/// What a STEP or CAD import read and left out, passed to `compare_parts` beside each assembly.
#[pyclass(module = "golf_py", frozen, eq)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportEvidence {
    #[pyo3(get)]
    warnings: Vec<String>,
    #[pyo3(get)]
    repairs: usize,
    #[pyo3(get)]
    complete: bool,
    #[pyo3(get)]
    faces_skipped: usize,
}

#[pymethods]
impl ImportEvidence {
    #[new]
    #[pyo3(signature = (warnings = Vec::new(), complete = true, faces_skipped = 0, repairs = 0))]
    fn new(warnings: Vec<String>, complete: bool, faces_skipped: usize, repairs: usize) -> Self {
        Self {
            repairs,
            warnings,
            complete,
            faces_skipped,
        }
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, pyo3::types::PyType>, Bound<'py, PyTuple>)> {
        let args = (
            self.warnings.clone(),
            self.complete,
            self.faces_skipped,
            self.repairs,
        )
            .into_pyobject(py)?;
        Ok((py.get_type::<Self>(), args))
    }

    fn __repr__(&self) -> String {
        format!(
            "ImportEvidence(warnings={}, complete={}, faces_skipped={})",
            self.warnings.len(),
            if self.complete { "True" } else { "False" },
            self.faces_skipped
        )
    }
}

impl ImportEvidence {
    pub(super) fn of(
        warnings: &[String],
        complete: bool,
        faces_skipped: usize,
        repairs: usize,
    ) -> Self {
        Self {
            repairs,
            warnings: warnings.to_vec(),
            complete,
            faces_skipped,
        }
    }

    /// An `ImportEvidence`, or any value with `warnings`, `is_complete` and `faces_skipped`, each
    /// an attribute or a method without arguments, as `StepImport` and builder results have.
    fn extract(value: &Bound<'_, PyAny>) -> PyResult<Self> {
        if let Ok(evidence) = value.cast::<Self>() {
            return Ok(evidence.get().clone());
        }
        if let Ok(step) = value.cast::<super::assembly::StepImport>() {
            return Ok(step.try_borrow()?.evidence());
        }
        let read = |name: &str| -> PyResult<Bound<'_, PyAny>> {
            let attribute = value.getattr(name).map_err(|_| {
                PyTypeError::new_err(format!(
                    "import evidence needs `{name}`: pass an ImportEvidence or a StepImport"
                ))
            })?;
            match attribute.is_callable() {
                true => attribute.call0(),
                false => Ok(attribute),
            }
        };
        Ok(Self {
            repairs: 0,
            warnings: read("warnings")?.extract()?,
            complete: read("is_complete")?.extract()?,
            faces_skipped: read("faces_skipped")?.extract()?,
        })
    }
}

/// How hard `compare_parts` searches, and how close two poses count as the same.
#[pyclass(module = "golf_py", frozen)]
#[derive(Clone, Default)]
pub struct PartMatchOptions {
    /// The largest distance, in millimetres, between two positions that count as the same.
    #[pyo3(get)]
    position_tolerance: Option<f64>,
    /// The largest angle, in radians, between two orientations that count as the same.
    #[pyo3(get)]
    angle_tolerance: Option<f64>,
    /// The most part pairs fitted before the search stops and reports what it did not check.
    #[pyo3(get)]
    max_fits: Option<usize>,
}

#[pymethods]
impl PartMatchOptions {
    #[new]
    #[pyo3(signature = (*, position_tolerance = None, angle_tolerance = None, max_fits = None))]
    fn new(
        position_tolerance: Option<f64>,
        angle_tolerance: Option<f64>,
        max_fits: Option<usize>,
    ) -> PyResult<Self> {
        let usable = |value: Option<f64>| value.is_none_or(|v| v.is_finite() && v > 0.0);
        if !usable(position_tolerance) || !usable(angle_tolerance) {
            return Err(invalid(
                "PartMatchOptions",
                "tolerances must be finite and positive",
            ));
        }
        Ok(Self {
            position_tolerance,
            angle_tolerance,
            max_fits,
        })
    }
}

impl PartMatchOptions {
    fn native(&self) -> native::DefinitionOptions {
        let mut options = native::DefinitionOptions::default();
        if let Some(position) = self.position_tolerance {
            options.tolerance.position = position;
        }
        if let Some(angle) = self.angle_tolerance {
            options.tolerance.angle = angle;
        }
        if let Some(max_fits) = self.max_fits {
            options.max_fits = max_fits;
        }
        options
    }
}

/// A part as an assignment names it, with the bodies a placement of it chose where that is
/// needed to tell its uses apart.
struct PartChoice {
    part: Py<py::Part>,
    bodies: Option<Vec<api::Body>>,
}

impl PartChoice {
    fn new(part: Py<py::Part>, bodies: Option<Vec<PyRef<'_, py::Body>>>) -> Self {
        Self {
            part,
            bodies: bodies.map(|bodies| bodies.iter().map(|body| body.0).collect()),
        }
    }
}

enum Entry {
    Parts {
        before: PartChoice,
        after: PartChoice,
        local: Option<api::Location>,
    },
    SplitParts {
        before: PartChoice,
        after: Vec<PartChoice>,
    },
    MergeParts {
        before: Vec<PartChoice>,
        after: PartChoice,
    },
    AddedPart(PartChoice),
    RemovedPart(PartChoice),
    Placements {
        before: api::OccurrenceRef,
        after: api::OccurrenceRef,
        local: Option<api::Location>,
    },
    SplitPlacement {
        before: api::OccurrenceRef,
        after: Vec<api::OccurrenceRef>,
        transform: Option<api::Location>,
    },
    MergePlacements {
        before: Vec<api::OccurrenceRef>,
        after: api::OccurrenceRef,
        transform: Option<api::Location>,
    },
    AddedPlacement(api::OccurrenceRef),
    RemovedPlacement(api::OccurrenceRef),
}

impl Entry {
    fn parts(&self) -> impl Iterator<Item = &PartChoice> {
        let (one, many): (Option<&PartChoice>, &[PartChoice]) = match self {
            Self::Parts { before, .. } => (Some(before), &[]),
            Self::SplitParts { before, after } => (Some(before), after),
            Self::MergeParts { before, after } => (Some(after), before),
            Self::AddedPart(part) | Self::RemovedPart(part) => (Some(part), &[]),
            _ => (None, &[]),
        };
        let second = match self {
            Self::Parts { after, .. } => Some(after),
            _ => None,
        };
        one.into_iter().chain(second).chain(many)
    }
}

/// The relationships a script already knows, declared before `compare_parts` runs. It holds the
/// parts it names until the comparison reads them.
#[pyclass(module = "golf_py")]
#[derive(Default)]
pub struct PartAssignments {
    entries: Vec<Entry>,
}

fn refs(values: Vec<PyRef<'_, OccurrenceRef>>) -> Vec<api::OccurrenceRef> {
    values.iter().map(|value| value.0.clone()).collect()
}

#[pymethods]
impl PartAssignments {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    /// Declares that `before` became `after`, at every use of each; `local` maps `after`'s
    /// coordinates into `before`'s and skips fitting the pair.
    #[pyo3(signature = (before, after, *, before_bodies = None, after_bodies = None, local = None))]
    fn match_parts(
        &mut self,
        before: Py<py::Part>,
        after: Py<py::Part>,
        before_bodies: Option<Vec<PyRef<'_, py::Body>>>,
        after_bodies: Option<Vec<PyRef<'_, py::Body>>>,
        local: Option<&py::Location>,
    ) {
        self.entries.push(Entry::Parts {
            before: PartChoice::new(before, before_bodies),
            after: PartChoice::new(after, after_bodies),
            local: local.map(|location| location.0),
        });
    }

    fn split_parts(&mut self, before: Py<py::Part>, after: Vec<Py<py::Part>>) {
        self.entries.push(Entry::SplitParts {
            before: PartChoice::new(before, None),
            after: after
                .into_iter()
                .map(|part| PartChoice::new(part, None))
                .collect(),
        });
    }

    fn merge_parts(&mut self, before: Vec<Py<py::Part>>, after: Py<py::Part>) {
        self.entries.push(Entry::MergeParts {
            before: before
                .into_iter()
                .map(|part| PartChoice::new(part, None))
                .collect(),
            after: PartChoice::new(after, None),
        });
    }

    fn added_part(&mut self, part: Py<py::Part>) {
        self.entries
            .push(Entry::AddedPart(PartChoice::new(part, None)));
    }

    fn removed_part(&mut self, part: Py<py::Part>) {
        self.entries
            .push(Entry::RemovedPart(PartChoice::new(part, None)));
    }

    /// Declares that the `before` placement became the `after` placement, and nothing about other
    /// uses of their parts.
    #[pyo3(signature = (before, after, *, local = None))]
    fn match_placements(
        &mut self,
        before: PyRef<'_, OccurrenceRef>,
        after: PyRef<'_, OccurrenceRef>,
        local: Option<&py::Location>,
    ) {
        self.entries.push(Entry::Placements {
            before: before.0.clone(),
            after: after.0.clone(),
            local: local.map(|location| location.0),
        });
    }

    /// Declares that one placement became several, and confirms the group for `diff`. `transform`
    /// maps the after assembly's coordinates into the before assembly's for this group alone.
    #[pyo3(signature = (before, after, *, transform = None))]
    fn split_placement(
        &mut self,
        before: PyRef<'_, OccurrenceRef>,
        after: Vec<PyRef<'_, OccurrenceRef>>,
        transform: Option<&py::Location>,
    ) {
        self.entries.push(Entry::SplitPlacement {
            before: before.0.clone(),
            after: refs(after),
            transform: transform.map(|location| location.0),
        });
    }

    #[pyo3(signature = (before, after, *, transform = None))]
    fn merge_placements(
        &mut self,
        before: Vec<PyRef<'_, OccurrenceRef>>,
        after: PyRef<'_, OccurrenceRef>,
        transform: Option<&py::Location>,
    ) {
        self.entries.push(Entry::MergePlacements {
            before: refs(before),
            after: after.0.clone(),
            transform: transform.map(|location| location.0),
        });
    }

    fn added_placement(&mut self, reference: PyRef<'_, OccurrenceRef>) {
        self.entries
            .push(Entry::AddedPlacement(reference.0.clone()));
    }

    fn removed_placement(&mut self, reference: PyRef<'_, OccurrenceRef>) {
        self.entries
            .push(Entry::RemovedPlacement(reference.0.clone()));
    }

    /// The parts the assignments name, in the order given.
    fn parts(&self, py: Python<'_>) -> Vec<Py<py::Part>> {
        self.entries
            .iter()
            .flat_map(Entry::parts)
            .map(|choice| choice.part.clone_ref(py))
            .collect()
    }

    fn __len__(&self) -> usize {
        self.entries.len()
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        self.entries
            .iter()
            .flat_map(Entry::parts)
            .try_for_each(|choice| visit.call(&choice.part))
    }

    fn __clear__(&mut self) {
        self.entries.clear();
    }
}

/// One placed part as compared, kept to check later that an input still holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct UseRecord {
    reference: api::OccurrenceRef,
    /// The part version compared, followed back through saves that changed nothing.
    revision: PartKey,
    /// The bodies the placement chose, by the identity each was first given out as.
    selection: Option<Vec<(PartKey, u64)>>,
    world: Pose,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SideRecord {
    root: OccurrenceId,
    uses: Vec<UseRecord>,
}

/// The version `part` holds, followed back through saves that changed nothing: a part restored
/// by a load and not edited since names the version that was saved.
fn compared_revision(part: &golf::part::Part) -> PartKey {
    let mut key = part.key();
    if part.unedited_origin().is_none() {
        return key;
    }
    for link in part.ancestry().iter().rev() {
        if !(link.restored && link.whole) {
            return key;
        }
        key = link.source;
        if !link.source_unedited {
            return key;
        }
    }
    key
}

fn selection(bodies: &Option<Vec<api::Body>>) -> Option<Vec<(PartKey, u64)>> {
    bodies.as_ref().map(|bodies| {
        let mut chosen: Vec<_> = bodies
            .iter()
            .map(|body| {
                let chosen = body.chosen();
                (chosen.origin.0, chosen.origin_tracked)
            })
            .collect();
        chosen.sort_unstable();
        chosen.dedup();
        chosen
    })
}

/// An assembly read for comparison: its placed parts, each part once, and the native input.
struct Captured<'py> {
    leaves: Vec<super::assembly::Leaf<'py>>,
    parts: Vec<Bound<'py, py::Part>>,
    /// For each leaf, its index in `parts`.
    part_of: Vec<usize>,
}

impl<'py> Captured<'py> {
    fn read(assembly: &Bound<'py, Assembly>) -> PyResult<Self> {
        let leaves = Assembly::leaves(assembly)?;
        let mut index = HashMap::new();
        let mut parts = Vec::new();
        let part_of = leaves
            .iter()
            .map(|leaf| {
                let part = leaf.part.cast::<py::Part>()?;
                Ok(*index.entry(part.as_ptr() as usize).or_insert_with(|| {
                    parts.push(part.clone());
                    parts.len() - 1
                }))
            })
            .collect::<PyResult<Vec<_>>>()?;
        Ok(Self {
            leaves,
            parts,
            part_of,
        })
    }

    fn records(&self) -> PyResult<Vec<UseRecord>> {
        self.leaves
            .iter()
            .zip(&self.part_of)
            .map(|(leaf, &part)| {
                let part = self.parts[part].try_borrow()?;
                Ok(UseRecord {
                    reference: leaf.reference.clone(),
                    revision: compared_revision(part.0.part()),
                    selection: selection(&leaf.bodies),
                    world: Pose::of(leaf.world),
                })
            })
            .collect()
    }

    fn owners(&self, leaf: usize) -> PyResult<Option<Vec<golf::part::Owner>>> {
        let leaf_row = &self.leaves[leaf];
        let Some(bodies) = &leaf_row.bodies else {
            return Ok(None);
        };
        let part = self.parts[self.part_of[leaf]].try_borrow()?;
        part.0
            .selected_owners(Some(bodies))
            .map(Some)
            .map_err(error)
    }

    fn native(
        &self,
        root: OccurrenceId,
        import: Option<&ImportEvidence>,
    ) -> PyResult<native::ComparedAssembly> {
        let parts = self
            .parts
            .iter()
            .map(|part| {
                let part = part.try_borrow()?;
                let snapshot = part.0.part().snapshot().map_err(|e| {
                    error(api::ModelError::new(
                        api::ErrorKind::Failed,
                        OP,
                        e.to_string(),
                    ))
                })?;
                Ok(Arc::new(snapshot))
            })
            .collect::<PyResult<Vec<_>>>()?;
        let occurrences = self
            .leaves
            .iter()
            .enumerate()
            .map(|(index, leaf)| {
                Ok(native::InputOccurrence {
                    reference: leaf.reference.clone(),
                    part: self.part_of[index],
                    owners: self.owners(index)?,
                    world: leaf.world.pose(),
                    name: leaf.name.clone().unwrap_or_default(),
                    path_names: leaf.path_names.clone(),
                })
            })
            .collect::<PyResult<Vec<_>>>()?;
        Ok(native::ComparedAssembly {
            root,
            parts,
            occurrences,
            import: import.map(|import| native::ImportEvidence {
                warnings: import.warnings.clone(),
                repairs: import.repairs,
                complete: import.complete,
                faces_skipped: import.faces_skipped,
            }),
        })
    }

    /// The comparison definition key of `choice`, a part placed in this assembly.
    fn key(
        &self,
        py: Python<'_>,
        choice: &PartChoice,
        side: &str,
    ) -> PyResult<native::DefinitionKey> {
        let wanted = choice.part.bind(py);
        let part = self
            .parts
            .iter()
            .position(|part| part.is(wanted))
            .ok_or_else(|| invalid(OP, format!("the part is not placed in the {side} assembly")))?;
        let owners = choice
            .bodies
            .as_deref()
            .map(|bodies| {
                self.parts[part]
                    .try_borrow()?
                    .0
                    .selected_owners(Some(bodies))
                    .map_err(error)
            })
            .transpose()?;
        Ok(native::DefinitionKey { part, owners })
    }

    fn index(&self) -> HashMap<&api::OccurrenceRef, usize> {
        self.leaves
            .iter()
            .enumerate()
            .map(|(index, leaf)| (&leaf.reference, index))
            .collect()
    }
}

/// The arguments of `Assembly.compare_parts` after the two assemblies.
pub(super) struct Request<'a, 'py> {
    pub(super) assignments: Option<&'a Bound<'py, PartAssignments>>,
    pub(super) automatic: bool,
    pub(super) frame: Option<api::Location>,
    pub(super) anchor: Option<(api::OccurrenceRef, api::OccurrenceRef)>,
    pub(super) anchor_local: Option<api::Location>,
    pub(super) before_import: Option<&'a Bound<'py, PyAny>>,
    pub(super) after_import: Option<&'a Bound<'py, PyAny>>,
    pub(super) options: Option<&'a PartMatchOptions>,
}

fn on_side(reference: &api::OccurrenceRef, root: OccurrenceId, side: &str) -> PyResult<()> {
    match reference.root == root {
        true => Ok(()),
        false => Err(error(api::ModelError::new(
            api::ErrorKind::WrongPart,
            OP,
            format!(
                "an occurrence reference given for the {side} side belongs to another assembly"
            ),
        ))),
    }
}

fn assignment(
    py: Python<'_>,
    entry: &Entry,
    sides: [(&Captured<'_>, OccurrenceId); 2],
) -> PyResult<native::Assignment> {
    let [(before, before_root), (after, after_root)] = sides;
    let before_key = |choice: &PartChoice| before.key(py, choice, "before");
    let after_key = |choice: &PartChoice| after.key(py, choice, "after");
    let before_ref = |reference: &api::OccurrenceRef| {
        on_side(reference, before_root, "before").map(|()| reference.clone())
    };
    let after_ref = |reference: &api::OccurrenceRef| {
        on_side(reference, after_root, "after").map(|()| reference.clone())
    };
    let rigid = |location: &Option<api::Location>| location.map(api::Location::pose);
    Ok(match entry {
        Entry::Parts {
            before,
            after,
            local,
        } => native::Assignment::Parts {
            before: before_key(before)?,
            after: after_key(after)?,
            local: rigid(local),
        },
        Entry::SplitParts { before, after } => native::Assignment::SplitParts {
            before: before_key(before)?,
            after: after.iter().map(after_key).collect::<PyResult<_>>()?,
        },
        Entry::MergeParts { before, after } => native::Assignment::MergeParts {
            before: before.iter().map(before_key).collect::<PyResult<_>>()?,
            after: after_key(after)?,
        },
        Entry::AddedPart(part) => native::Assignment::AddedPart(after_key(part)?),
        Entry::RemovedPart(part) => native::Assignment::RemovedPart(before_key(part)?),
        Entry::Placements {
            before,
            after,
            local,
        } => native::Assignment::Placements {
            before: before_ref(before)?,
            after: after_ref(after)?,
            local: rigid(local),
        },
        Entry::SplitPlacement {
            before,
            after,
            transform,
        } => native::Assignment::SplitPlacement {
            before: before_ref(before)?,
            after: after.iter().map(after_ref).collect::<PyResult<_>>()?,
            transform: rigid(transform),
        },
        Entry::MergePlacements {
            before,
            after,
            transform,
        } => native::Assignment::MergePlacements {
            before: before.iter().map(before_ref).collect::<PyResult<_>>()?,
            after: after_ref(after)?,
            transform: rigid(transform),
        },
        Entry::AddedPlacement(reference) => {
            native::Assignment::AddedPlacement(after_ref(reference)?)
        }
        Entry::RemovedPlacement(reference) => {
            native::Assignment::RemovedPlacement(before_ref(reference)?)
        }
    })
}

fn compare_error(error: native::PartCompareError) -> PyErr {
    let kind = match error {
        native::PartCompareError::Invalid(_) => api::ErrorKind::InvalidArgument,
        native::PartCompareError::Failed(_) => api::ErrorKind::Failed,
    };
    super::error(api::ModelError::new(kind, OP, error.to_string()))
}

pub(super) fn compare_parts(
    before: &Bound<'_, Assembly>,
    after: &Bound<'_, Assembly>,
    request: Request<'_, '_>,
) -> PyResult<PartMatches> {
    let py = before.py();
    if before.is(after) {
        return Err(invalid(OP, "compare two different assemblies"));
    }
    let roots = [
        before.try_borrow()?.occurrence_id(),
        after.try_borrow()?.occurrence_id(),
    ];
    // Reading import evidence can run Python code, so it comes before the assemblies are read.
    let imports = [request.before_import, request.after_import]
        .map(|value| value.map(ImportEvidence::extract).transpose());
    let [before_import, after_import] = imports;
    let imports = [before_import?, after_import?];
    let captured = [Captured::read(before)?, Captured::read(after)?];
    let sides = [(&captured[0], roots[0]), (&captured[1], roots[1])];
    let assignments = match request.assignments {
        Some(assignments) => assignments
            .try_borrow()?
            .entries
            .iter()
            .map(|entry| assignment(py, entry, sides))
            .collect::<PyResult<Vec<_>>>()?,
        None => Vec::new(),
    };
    let frame = match (request.frame, request.anchor, request.anchor_local) {
        (Some(_), Some(_), _) => {
            return Err(invalid(OP, "give either frame or anchor, not both"));
        }
        (_, None, Some(_)) => return Err(invalid(OP, "anchor_local needs an anchor")),
        (Some(frame), None, None) => native::FrameRequest::Transform(frame.pose()),
        (None, Some((before_anchor, after_anchor)), local) => {
            on_side(&before_anchor, roots[0], "before")?;
            on_side(&after_anchor, roots[1], "after")?;
            native::FrameRequest::Anchor {
                before: before_anchor,
                after: after_anchor,
                local: local.map(api::Location::pose),
            }
        }
        (None, None, None) => native::FrameRequest::Identity,
    };
    // Read what is compared and what a later check needs together, while this thread holds the
    // interpreter: once matching releases it, another thread may edit the inputs.
    let inputs = [
        captured[0].native(roots[0], imports[0].as_ref())?,
        captured[1].native(roots[1], imports[1].as_ref())?,
    ];
    let records = [captured[0].records()?, captured[1].records()?];
    let native_request = native::CompareRequest {
        assignments,
        frame,
        automatic: request.automatic,
        options: request
            .options
            .map(PartMatchOptions::native)
            .unwrap_or_default(),
    };
    let result = py
        .detach(|| native::compare_parts(&inputs[0], &inputs[1], &native_request))
        .map_err(compare_error)?;
    let [before_records, after_records] = records;
    let side = |index: usize, uses: Vec<UseRecord>| SideRecord {
        root: roots[index],
        uses,
    };
    let [before_import, after_import] = imports;
    Ok(PartMatches {
        saved: Arc::new(Saved {
            id: OccurrenceId::new(),
            result,
            sides: [side(0, before_records), side(1, after_records)],
            imports: [before_import, after_import],
        }),
    })
}

/// A comparison and what was compared, as it is saved.
#[derive(Serialize, Deserialize)]
struct Saved {
    /// Tells this comparison's rows from another's.
    id: OccurrenceId,
    result: native::PartMatches,
    sides: [SideRecord; 2],
    imports: [Option<ImportEvidence>; 2],
}

const SIDES: [&str; 2] = ["before", "after"];

impl Saved {
    /// Reads both assemblies again and checks they still hold what was compared.
    fn check<'py>(
        &self,
        operation: &'static str,
        before: &Bound<'py, Assembly>,
        after: &Bound<'py, Assembly>,
    ) -> PyResult<[Captured<'py>; 2]> {
        let captured = [Captured::read(before)?, Captured::read(after)?];
        for (index, assembly) in [before, after].into_iter().enumerate() {
            let side = &self.sides[index];
            if assembly.try_borrow()?.occurrence_id() != side.root {
                return Err(error(api::ModelError::new(
                    api::ErrorKind::WrongPart,
                    operation,
                    format!("the {} assembly is not the one compared", SIDES[index]),
                )));
            }
            let mut current = captured[index].records()?;
            let mut compared = side.uses.clone();
            if current.len() != compared.len() {
                return Err(stale(
                    operation,
                    format!("the {} assembly adds or removes placed parts", SIDES[index]),
                ));
            }
            // Placement order does not matter: compare by occurrence.
            let order = |a: &UseRecord, b: &UseRecord| {
                (&a.reference.root, &a.reference.path).cmp(&(&b.reference.root, &b.reference.path))
            };
            current.sort_by(order);
            compared.sort_by(order);
            for (now, then) in current.iter().zip(&compared) {
                let what = if now.reference != then.reference {
                    "adds or removes placed parts"
                } else if now.revision != then.revision {
                    "holds an edited part"
                } else if now.selection != then.selection {
                    "chooses other bodies"
                } else if now.world != then.world {
                    "moves a placed part"
                } else {
                    continue;
                };
                return Err(stale(
                    operation,
                    format!("the {} assembly {what}", SIDES[index]),
                ));
            }
        }
        Ok(captured)
    }

    fn world(&self, side: usize, reference: &api::OccurrenceRef) -> PyResult<api::Location> {
        self.sides[side]
            .uses
            .iter()
            .find(|record| &record.reference == reference)
            .ok_or_else(|| {
                invalid(
                    OP,
                    "a comparison row names an occurrence it did not compare",
                )
            })?
            .world
            .location()
    }
}

fn location(pose: Option<native::Transform>) -> PyResult<Option<py::Location>> {
    pose.map(|pose| Pose::from(pose).location().map(py::Location::from))
        .transpose()
}

fn refs_tuple<'py>(py: Python<'py>, refs: &[api::OccurrenceRef]) -> PyResult<Bound<'py, PyTuple>> {
    PyTuple::new(py, refs.iter().cloned().map(OccurrenceRef))
}

/// Which parts and placements of two assemblies correspond. It holds no part or geometry: pass
/// both assemblies again to compute the detail of a match.
#[pyclass(module = "golf_py", frozen)]
pub struct PartMatches {
    saved: Arc<Saved>,
}

#[pymethods]
impl PartMatches {
    /// Whether parts the assignments do not name were matched automatically.
    #[getter]
    fn automatic(&self) -> bool {
        self.saved.result.automatic
    }

    /// Whether every check finished: `False` where a work limit, an incomplete import or an
    /// unfinished search leaves part of the answer unknown.
    #[getter]
    fn complete(&self) -> bool {
        self.saved.result.complete
    }

    #[getter]
    fn issues(&self) -> Vec<String> {
        self.saved.result.issues.clone()
    }

    #[getter]
    fn before_import(&self) -> Option<ImportEvidence> {
        self.saved.imports[0].clone()
    }

    #[getter]
    fn after_import(&self) -> Option<ImportEvidence> {
        self.saved.imports[1].clone()
    }

    #[getter]
    fn frame(&self) -> ComparisonFrame {
        ComparisonFrame {
            saved: self.saved.clone(),
        }
    }

    /// How much work each stage did, by name.
    #[getter]
    fn work<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let work = PyDict::new(py);
        for (name, count) in self.saved.result.work.counters() {
            work.set_item(name, count)?;
        }
        Ok(work)
    }

    fn parts(&self) -> Vec<PartMatch> {
        (0..self.saved.result.parts.len())
            .map(|row| PartMatch {
                saved: self.saved.clone(),
                row,
            })
            .collect()
    }

    fn placements(&self) -> Vec<PlacementMatch> {
        (0..self.saved.result.placements.len())
            .map(|row| PlacementMatch {
                saved: self.saved.clone(),
                row,
            })
            .collect()
    }

    fn placement(&self, row: usize) -> PyResult<PlacementMatch> {
        if row >= self.saved.result.placements.len() {
            return Err(PyIndexError::new_err("placement row out of range"));
        }
        Ok(PlacementMatch {
            saved: self.saved.clone(),
            row,
        })
    }

    fn hypotheses(&self) -> Vec<GroupHypothesis> {
        (0..self.saved.result.hypotheses.len())
            .map(|row| GroupHypothesis {
                saved: self.saved.clone(),
                row,
            })
            .collect()
    }

    fn unmatched(&self) -> Vec<Unmatched> {
        (0..self.saved.result.unmatched.len())
            .map(|row| Unmatched {
                saved: self.saved.clone(),
                row,
            })
            .collect()
    }

    /// Raises `RefreshRequiredError` where `before` or `after` no longer holds what was compared,
    /// and `WrongPartError` where either is another assembly.
    fn validate(&self, before: &Bound<'_, Assembly>, after: &Bound<'_, Assembly>) -> PyResult<()> {
        self.saved.check("validate", before, after).map(|_| ())
    }

    /// The report of this comparison. `details="changed"` selects changed fitted
    /// one-to-one placements.
    #[pyo3(signature = (before, after, details = None, *, inputs = (String::from("before"), String::from("after")), chord=None, angle=15.0, method=None))]
    #[allow(clippy::too_many_arguments)]
    fn report<'py>(
        slf: &Bound<'py, Self>,
        before: &Bound<'py, Assembly>,
        after: &Bound<'py, Assembly>,
        details: Option<&Bound<'py, PyAny>>,
        inputs: (String, String),
        chord: Option<f64>,
        angle: f64,
        method: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let this = slf.get();
        crate::results::diff_options(chord, angle, method.clone()).map_err(error)?;
        this.saved.check("report", before, after)?;
        let details = match details {
            Some(value) if value.is_instance_of::<PyString>() => {
                if value.extract::<&str>()? != "changed" {
                    return Err(invalid(
                        "report",
                        "details must be placement matches or 'changed'",
                    ));
                }
                value.clone()
            }
            value => {
                let rows: Vec<Bound<'py, PlacementMatch>> = match value {
                    Some(value) => value.extract()?,
                    None => Vec::new(),
                };
                rows.iter()
                    .try_for_each(|detail| this.own_row("report", detail.get()))?;
                rows.into_pyobject(py)?.into_any()
            }
        };
        py.import("golf_live_worker.assembly_comparison")?
            .getattr("assembly_report")?
            .call1((slf, before, after, details, inputs, chord, angle, method))
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        let bytes = bitcode::serialize(&*self.saved).map_err(|e| invalid("save", e.to_string()))?;
        let frame = super::compressed_snapshot(py, Ok(bytes))?;
        let restore = py.import("golf_py")?.getattr("_restore_part_matches")?;
        Ok((restore, PyTuple::new(py, [frame])?))
    }

    fn __repr__(&self) -> String {
        let result = &self.saved.result;
        format!(
            "PartMatches(parts={}, placements={}, unmatched={}, complete={})",
            result.parts.len(),
            result.placements.len(),
            result.unmatched.len(),
            if result.complete { "True" } else { "False" }
        )
    }
}

impl PartMatches {
    /// Checks that `row` is one of this comparison's placement rows.
    fn own_row(&self, operation: &'static str, row: &PlacementMatch) -> PyResult<()> {
        match row.saved.id == self.saved.id && row.row < self.saved.result.placements.len() {
            true => Ok(()),
            false => Err(invalid(
                operation,
                "a detail is a placement match of another comparison",
            )),
        }
    }
}

#[pyfunction]
fn _restore_part_matches(py: Python<'_>, frame: &[u8]) -> PyResult<PartMatches> {
    let bytes = golf_pickle::decompress(frame, super::pickle_build(py)?)?;
    let saved: Saved = bitcode::deserialize(&bytes).map_err(|e| invalid("load", e.to_string()))?;
    Ok(PartMatches {
        saved: Arc::new(saved),
    })
}

/// One row of a comparison, pickled with its comparison.
macro_rules! comparison_row {
    ($class:ident, $kind:literal, $rows:ident, $record:ty, { $($body:tt)* }) => {
        #[pymethods]
        impl $class {
            $($body)*

            #[getter]
            fn row(&self) -> usize {
                self.row
            }

            fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
                other.cast::<Self>().is_ok_and(|other| {
                    let other = other.get();
                    other.saved.id == self.saved.id && other.row == self.row
                })
            }

            fn __hash__(&self) -> u64 {
                use std::hash::Hash;
                use std::hash::Hasher;
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                (self.saved.id, $kind, self.row).hash(&mut hasher);
                hasher.finish()
            }

            fn __reduce__<'py>(
                &self,
                py: Python<'py>,
            ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
                let restore = py.import("golf_py")?.getattr("_restore_comparison_row")?;
                let matches = PartMatches {
                    saved: self.saved.clone(),
                };
                Ok((restore, (matches, $kind, self.row).into_pyobject(py)?))
            }
        }

        impl $class {
            fn record(&self) -> &$record {
                &self.saved.result.$rows[self.row]
            }
        }
    };
}

#[pyfunction]
fn _restore_comparison_row(
    py: Python<'_>,
    matches: &PartMatches,
    kind: &str,
    row: usize,
) -> PyResult<Py<PyAny>> {
    let saved = matches.saved.clone();
    let result = &saved.result;
    let in_range = match kind {
        "part" => row < result.parts.len(),
        "placement" => row < result.placements.len(),
        "hypothesis" => row < result.hypotheses.len(),
        "unmatched" => row < result.unmatched.len(),
        _ => false,
    };
    if !in_range {
        return Err(invalid(
            "load",
            "a saved comparison row is not in its comparison",
        ));
    }
    Ok(match kind {
        "part" => Py::new(py, PartMatch { saved, row })?.into_any(),
        "placement" => Py::new(py, PlacementMatch { saved, row })?.into_any(),
        "hypothesis" => Py::new(py, GroupHypothesis { saved, row })?.into_any(),
        _ => Py::new(py, Unmatched { saved, row })?.into_any(),
    })
}

/// How the after assembly's coordinates map into the before assembly's for this comparison.
#[pyclass(module = "golf_py", frozen)]
pub struct ComparisonFrame {
    saved: Arc<Saved>,
}

#[pymethods]
impl ComparisonFrame {
    /// The transform from after-world to before-world coordinates.
    #[getter]
    fn transform(&self) -> PyResult<py::Location> {
        Ok(Pose::from(self.saved.result.frame.transform)
            .location()?
            .into())
    }

    /// `"identity"`, `"explicit"` or `"anchor"`.
    #[getter]
    fn source(&self) -> &'static str {
        self.saved.result.frame.source.as_str()
    }

    #[getter]
    fn anchor(&self) -> Option<(OccurrenceRef, OccurrenceRef)> {
        self.saved
            .result
            .frame
            .source
            .anchor()
            .map(|(before, after)| (OccurrenceRef(before.clone()), OccurrenceRef(after.clone())))
    }
}

/// Parts of the before assembly matched with parts of the after assembly: one to one, or a split
/// or merge.
#[pyclass(module = "golf_py", frozen)]
pub struct PartMatch {
    saved: Arc<Saved>,
    row: usize,
}

comparison_row!(PartMatch, "part", parts, native::PartMatch, {
    /// The before placements this match covers: those an assignment names for a placement
    /// match, otherwise every use of its parts that no placement assignment names.
    #[getter]
    fn before<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        refs_tuple(py, &self.record().before_occurrences)
    }

    /// The after placements this match covers.
    #[getter]
    fn after<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        refs_tuple(py, &self.record().after_occurrences)
    }

    /// `"one_to_one"`, `"split"` or `"merge"`.
    #[getter]
    fn shape(&self) -> &'static str {
        self.record().shape.as_str()
    }

    /// `"assigned"`, `"accepted"` or `"uncertain"`.
    #[getter]
    fn status(&self) -> &'static str {
        self.record().status.as_str()
    }

    /// `"unchanged"`, `"changed"` or `"unknown"`.
    #[getter]
    fn geometry(&self) -> &'static str {
        self.record().geometry.as_str()
    }

    /// The transform from the after part's coordinates to the before part's, where one was fitted
    /// or supplied.
    #[getter]
    fn local(&self) -> PyResult<Option<py::Location>> {
        location(self.record().local)
    }

    /// Whether the fit leaves a rotation free, as for a round shaft.
    #[getter]
    fn underconstrained(&self) -> bool {
        self.record().underconstrained
    }

    /// Whether an explicit split or merge confirmed this group for a material comparison.
    #[getter]
    fn confirmed(&self) -> bool {
        self.record().confirmed_group
    }

    #[getter]
    fn reasons(&self) -> Vec<String> {
        self.record().reasons.clone()
    }
});

/// Placements of the before assembly matched with placements of the after assembly, or a
/// placement found on one side only.
#[pyclass(module = "golf_py", frozen)]
pub struct PlacementMatch {
    saved: Arc<Saved>,
    row: usize,
}

comparison_row!(
    PlacementMatch,
    "placement",
    placements,
    native::PlacementMatch,
    {
        #[getter]
        fn before<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
            refs_tuple(py, &self.record().before)
        }

        #[getter]
        fn after<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
            refs_tuple(py, &self.record().after)
        }

        /// The part match this placement match uses, if any.
        #[getter]
        fn part(&self) -> Option<PartMatch> {
            self.record().part.map(|row| PartMatch {
                saved: self.saved.clone(),
                row,
            })
        }

        /// Any of `"unchanged"`, `"moved"`, `"modified"`, `"added"`, `"removed"` and `"uncertain"`.
        #[getter]
        fn statuses<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyFrozenSet>> {
            PyFrozenSet::new(
                py,
                self.record().statuses.iter().map(|status| status.as_str()),
            )
        }

        /// The transform from the after part's coordinates to the before part's chosen for this
        /// placement.
        #[getter]
        fn local(&self) -> PyResult<Option<py::Location>> {
            location(self.record().local)
        }

        /// A Location in before-world coordinates after removing the common frame.
        /// `translation` (mm) and `angle` (radians) are its scalar magnitudes.
        #[getter]
        fn movement(&self) -> PyResult<Option<py::Location>> {
            location(
                self.record()
                    .movement
                    .as_ref()
                    .map(|movement| movement.transform),
            )
        }

        /// The distance moved in millimetres.
        #[getter]
        fn translation(&self) -> Option<f64> {
            self.record()
                .movement
                .as_ref()
                .map(|movement| movement.translation)
        }

        /// The angle turned in radians.
        #[getter]
        fn angle(&self) -> Option<f64> {
            self.record()
                .movement
                .as_ref()
                .map(|movement| movement.angle)
        }

        /// Whether symmetry leaves the turn of this placement unknown.
        #[getter]
        fn orientation_uncertain(&self) -> bool {
            self.record().orientation_uncertain
        }

        /// Whether the assignments named these placements.
        #[getter]
        fn assigned(&self) -> bool {
            self.record().assigned
        }

        /// Whether this group of placements is confirmed for `diff`.
        #[getter]
        fn confirmed(&self) -> bool {
            self.record().confirmed_group
        }

        /// The group's own transform from after-world to before-world coordinates, which replaces the
        /// comparison frame for its detail.
        #[getter]
        fn group_transform(&self) -> PyResult<Option<py::Location>> {
            location(self.record().group_transform)
        }

        /// For each before and after member, the transform from the after member's coordinates to the
        /// before member's.
        fn member_fits(&self) -> PyResult<Vec<(OccurrenceRef, OccurrenceRef, py::Location)>> {
            self.pairs()?
                .into_iter()
                .map(|(before, after, local)| {
                    Ok((OccurrenceRef(before), OccurrenceRef(after), local.into()))
                })
                .collect()
        }

        /// Which faces, edges and vertices of each before and after member correspond, from the fit
        /// this comparison chose. `before` and `after` must still hold what was compared.
        #[pyo3(signature = (before, after, *, tolerance = None))]
        fn compare_entities(
            &self,
            py: Python<'_>,
            before: &Bound<'_, Assembly>,
            after: &Bound<'_, Assembly>,
            tolerance: Option<f64>,
        ) -> PyResult<Vec<(OccurrenceRef, OccurrenceRef, Py<py::EntityMatches>)>> {
            let captured = self.saved.check("compare_entities", before, after)?;
            let [before_members, after_members] = self.members(py, &captured)?;
            let record = self.record();
            super::assembly_detail::entity_details(py, &before_members, &after_members, tolerance)?
                .into_iter()
                .map(|(b, a, matches)| {
                    Ok((
                        OccurrenceRef(record.before[b].clone()),
                        OccurrenceRef(record.after[a].clone()),
                        matches,
                    ))
                })
                .collect()
        }

        /// The material removed, added and kept between the before and after members, placed by the
        /// fit this comparison chose. A group needs an explicit split or merge assignment.
        #[pyo3(signature = (before, after, *, chord=None, angle=15.0, method=None))]
        fn diff(
            &self,
            py: Python<'_>,
            before: &Bound<'_, Assembly>,
            after: &Bound<'_, Assembly>,
            chord: Option<f64>,
            angle: f64,
            method: Option<String>,
        ) -> PyResult<super::assembly_detail::MaterialDiff> {
            let options = crate::results::diff_options(chord, angle, method).map_err(error)?;
            let record = self.record();
            if (record.before.len() > 1 || record.after.len() > 1) && !record.confirmed_group {
                return Err(invalid(
                    "diff",
                    "a group's material comparison needs an explicit split_placement, \
                 merge_placements, split_parts or merge_parts assignment",
                ));
            }
            let captured = self.saved.check("diff", before, after)?;
            let [before_members, after_members] = self.members(py, &captured)?;
            super::assembly_detail::material_details(py, &before_members, &after_members, options)
        }

        fn __repr__(&self) -> String {
            let record = self.record();
            let statuses: Vec<_> = record.statuses.iter().map(|s| s.as_str()).collect();
            format!(
                "PlacementMatch(row={}, before={}, after={}, statuses={statuses:?})",
                self.row,
                record.before.len(),
                record.after.len()
            )
        }
    }
);

impl PlacementMatch {
    /// The frame a group's detail is placed in: its own transform, or the comparison's.
    fn group_frame(&self) -> PyResult<api::Location> {
        let transform = self
            .record()
            .group_transform
            .unwrap_or(self.saved.result.frame.transform);
        Pose::from(transform).location()
    }

    fn is_group(&self) -> bool {
        let record = self.record();
        record.before.len() > 1 || record.after.len() > 1
    }

    /// Each before and after member with the transform from the after member's part coordinates
    /// to the before member's.
    fn pairs(&self) -> PyResult<Vec<(api::OccurrenceRef, api::OccurrenceRef, api::Location)>> {
        let record = self.record();
        if !self.is_group() {
            let (Some(before), Some(after)) = (record.before.first(), record.after.first()) else {
                return Ok(Vec::new());
            };
            let local = location(record.local)?.ok_or_else(|| {
                error(api::ModelError::new(
                    api::ErrorKind::Alignment,
                    OP,
                    "this placement match has no fit",
                ))
            })?;
            return Ok(vec![(before.clone(), after.clone(), local.0)]);
        }
        let frame = self.group_frame()?;
        record
            .before
            .iter()
            .flat_map(|before| record.after.iter().map(move |after| (before, after)))
            .map(|(before, after)| {
                let a = self.saved.world(0, before)?;
                let b = self.saved.world(1, after)?;
                let local =
                    ((a.inverse().map_err(error)? * frame).map_err(error)? * b).map_err(error)?;
                Ok((before.clone(), after.clone(), local))
            })
            .collect()
    }

    /// The detail members of each side: a pair in the before part's coordinates, a group in the
    /// before assembly's.
    fn members(
        &self,
        py: Python<'_>,
        captured: &[Captured<'_>; 2],
    ) -> PyResult<[Vec<super::assembly_detail::PyMember>; 2]> {
        let record = self.record();
        if record.before.is_empty() || record.after.is_empty() {
            return Err(invalid(
                OP,
                "an added or removed placement has nothing to compare with",
            ));
        }
        let group = self.is_group();
        let frame = self.group_frame()?;
        let pair_local = match group {
            true => None,
            false => Some(self.pairs()?[0].2),
        };
        let side = |index: usize, refs: &[api::OccurrenceRef]| {
            let lookup = captured[index].index();
            refs.iter()
                .map(|reference| {
                    let leaf = *lookup.get(reference).ok_or_else(|| {
                        stale(OP, "a compared placement is no longer in the assembly")
                    })?;
                    let row = &captured[index].leaves[leaf];
                    let pose = match (group, index) {
                        (false, 0) => api::Location::IDENTITY,
                        (false, _) => pair_local.unwrap_or(api::Location::IDENTITY),
                        (true, 0) => row.world,
                        (true, _) => (frame * row.world).map_err(error)?,
                    };
                    Ok(super::assembly_detail::PyMember {
                        occurrence: Arc::new(reference.clone()),
                        part: captured[index].parts[captured[index].part_of[leaf]]
                            .clone()
                            .unbind(),
                        owners: captured[index].owners(leaf)?,
                        pose,
                    })
                })
                .collect::<PyResult<Vec<_>>>()
        };
        let _ = py;
        Ok([side(0, &record.before)?, side(1, &record.after)?])
    }
}

/// A split or merge the geometry suggests. It is never confirmed: assign it to compare material.
#[pyclass(module = "golf_py", frozen)]
pub struct GroupHypothesis {
    saved: Arc<Saved>,
    row: usize,
}

comparison_row!(
    GroupHypothesis,
    "hypothesis",
    hypotheses,
    native::Hypothesis,
    {
        /// The before placements that support the hypothesis.
        #[getter]
        fn before<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
            refs_tuple(py, &self.record().before_occurrences)
        }

        /// The after placements that support the hypothesis.
        #[getter]
        fn after<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
            refs_tuple(py, &self.record().after_occurrences)
        }

        /// `"split"`, `"merge"` or `"replacement"`.
        #[getter]
        fn kind(&self) -> &'static str {
            self.record().kind.as_str()
        }

        #[getter]
        fn reasons(&self) -> Vec<String> {
            self.record().reasons.clone()
        }
    }
);

/// Placements of one part found on one side only, with how sure the comparison is that the part
/// has no counterpart.
#[pyclass(module = "golf_py", frozen)]
pub struct Unmatched {
    saved: Arc<Saved>,
    row: usize,
}

comparison_row!(Unmatched, "unmatched", unmatched, native::UnmatchedPart, {
    /// `"before"` or `"after"`.
    #[getter]
    fn side(&self) -> &'static str {
        self.record().side.as_str()
    }

    #[getter]
    fn occurrences<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        refs_tuple(py, &self.record().occurrences)
    }

    /// `"confirmed_absence"`, `"unverified"`, `"provisional"` or `"unexamined"`.
    #[getter]
    fn kind(&self) -> &'static str {
        self.record().kind.as_str()
    }

    #[getter]
    fn reason(&self) -> String {
        self.record().reason.clone()
    }
});

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<ImportEvidence>()?;
    m.add_class::<PartMatchOptions>()?;
    m.add_class::<PartAssignments>()?;
    m.add_class::<PartMatches>()?;
    m.add_class::<ComparisonFrame>()?;
    m.add_class::<PartMatch>()?;
    m.add_class::<PlacementMatch>()?;
    m.add_class::<GroupHypothesis>()?;
    m.add_class::<Unmatched>()?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_part_matches, m)?)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_comparison_row, m)?)
}
