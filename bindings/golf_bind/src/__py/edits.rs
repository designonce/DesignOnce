/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::PyTuple;

use super::entity;
use super::py_handles;
use crate::api;
use crate::py;

fn clones<T, U: Clone>(values: Vec<T>, from: impl FnMut(T) -> U) -> Vec<U> {
    values.into_iter().map(from).collect()
}

pickled_groups! {
    EntitySet, _reduce_entity_set, _restore_entity_set,
        |s| (
            py_handles(&s.bodies, py::Body),
            py_handles(&s.sheets, py::Sheet),
            py_handles(&s.wireframes, py::Wireframe),
            py::FaceList(s.faces.clone()),
            py::EdgeList(s.edges.clone()),
            py::VertexList(s.vertices.clone()),
            py_handles(&s.marks, py::Mark),
            py_handles(&s.sketches, py::Sketch),
            py_handles(&s.chains, py::Chain),
            py_handles(&s.threads, py::CosmeticThread)
        ),
        |bodies: Vec<py::Body>, sheets: Vec<py::Sheet>, wireframes: Vec<py::Wireframe>,
         faces: py::FaceList, edges: py::EdgeList, vertices: py::VertexList,
         marks: Vec<py::Mark>, sketches: Vec<py::Sketch>, chains: Vec<py::Chain>,
         threads: Vec<py::CosmeticThread>| api::EntitySet {
            bodies: clones(bodies, |v| v.0),
            sheets: clones(sheets, |v| v.0),
            wireframes: clones(wireframes, |v| v.0),
            faces: faces.0,
            edges: edges.0,
            vertices: vertices.0,
            marks: clones(marks, |v| v.0),
            sketches: clones(sketches, |v| v.0),
            chains: clones(chains, |v| v.0),
            threads: clones(threads, |v| v.0),
        };
    Changes, _reduce_changes, _restore_changes,
        |c| (
            py::EntitySet(c.created.clone()),
            py::EntitySet(c.modified.clone()),
            py::EntitySet(c.removed.clone()),
            py::EntitySet(c.unresolved.clone()),
            c.continuations.iter().cloned().map(py::Continuation).collect::<Vec<_>>(),
            c.dropped_threads.iter().copied().map(py::CosmeticThread).collect::<Vec<_>>()
        ),
        |created: py::EntitySet, modified: py::EntitySet, removed: py::EntitySet,
         unresolved: py::EntitySet, continuations: Vec<py::Continuation>,
         dropped_threads: Vec<py::CosmeticThread>| api::Changes {
            created: created.0,
            modified: modified.0,
            removed: removed.0,
            unresolved: unresolved.0,
            continuations: clones(continuations, |v| v.0),
            dropped_threads: clones(dropped_threads, |v| v.0),
        };
    Extrusion, _reduce_extrusion, _restore_extrusion,
        |e| (
            py::Changes(e.changes.clone()),
            e.regions.iter().cloned().map(py::Extruded).collect::<Vec<_>>()
        ),
        |changes: py::Changes, regions: Vec<py::Extruded>| api::Extrusion {
            changes: changes.0,
            regions: clones(regions, |r| r.0),
        };
    BooleanEdit, _reduce_boolean_edit, _restore_boolean_edit,
        |e| (
            py::Changes(e.changes.clone()),
            py::FaceList(e.tool_faces.clone()),
            py::EdgeList(e.intersection_edges.clone()),
            e.threads_made.iter().copied().map(py::CosmeticThread).collect::<Vec<_>>()
        ),
        |changes: py::Changes, faces: py::FaceList, edges: py::EdgeList,
         threads_made: Vec<py::CosmeticThread>| api::BooleanEdit {
            changes: changes.0,
            tool_faces: faces.0,
            intersection_edges: edges.0,
            threads_made: clones(threads_made, |v| v.0),
        };
    EdgeTreatment, _reduce_edge_treatment, _restore_edge_treatment,
        |e| (py::Changes(e.changes.clone()), py::FaceList(e.treatment_faces.clone())),
        |changes: py::Changes, faces: py::FaceList| api::EdgeTreatment {
            changes: changes.0,
            treatment_faces: faces.0,
        };
    ThreadEdit, _reduce_thread_edit, _restore_thread_edit,
        |e| (py::Changes(e.changes.clone()), e.groups.iter().cloned().map(py::ThreadGroup).collect::<Vec<_>>()),
        |changes: py::Changes, groups: Vec<py::ThreadGroup>| api::ThreadEdit {
            changes: changes.0,
            groups: clones(groups, |g| g.0),
        };
    ThreadGroup, _reduce_thread_group, _restore_thread_group,
        |e| (
            e.thread.map(py::CosmeticThread),
            py_handles(&e.major_faces, py::Face),
            py_handles(&e.minor_faces, py::Face),
            py_handles(&e.flanks, py::Face),
            py_handles(&e.run_out, py::Face),
            py_handles(&e.drill_faces, py::Face),
            py_handles(&e.chamfer_faces, py::Face),
            py_handles(&e.clearance_faces, py::Face)
        ),
        |thread: Option<py::CosmeticThread>, major_faces: Vec<py::Face>,
         minor_faces: Vec<py::Face>,
         flanks: Vec<py::Face>,
         run_out: Vec<py::Face>,
         drill_faces: Vec<py::Face>,
         chamfer_faces: Vec<py::Face>,
         clearance_faces: Vec<py::Face>| api::ThreadGroup {
            thread: thread.map(|t| t.0),
            major_faces: clones(major_faces, |f| f.0),
            minor_faces: clones(minor_faces, |f| f.0),
            flanks: clones(flanks, |f| f.0),
            run_out: clones(run_out, |f| f.0),
            drill_faces: clones(drill_faces, |f| f.0),
            chamfer_faces: clones(chamfer_faces, |f| f.0),
            clearance_faces: clones(clearance_faces, |f| f.0),
        };
    Drilled, _reduce_drilled, _restore_drilled,
        |e| (
            py::Changes(e.changes.clone()),
            e.holes.iter().map(|hole| (
                py::FaceList(hole.faces.clone()),
                py::FaceList(hole.bore_faces.clone()),
                hole.entry_rim.map(py::Edge),
            )).collect::<Vec<_>>()
        ),
        |changes: py::Changes, holes: Vec<(py::FaceList, py::FaceList, Option<py::Edge>)>| api::Drilled {
            changes: changes.0,
            holes: clones(holes, |(faces, walls, rim)| api::DrilledHole {
                faces: faces.0,
                bore_faces: walls.0,
                entry_rim: rim.map(|edge| edge.0),
            }),
        };
    Split, _reduce_split, _restore_split,
        |e| (
            py::Changes(e.changes.clone()),
            py_handles(&e.above, py::Body),
            py_handles(&e.below, py::Body)
        ),
        |changes: py::Changes, above: Vec<py::Body>, below: Vec<py::Body>| api::Split {
            changes: changes.0,
            above: clones(above, |v| v.0),
            below: clones(below, |v| v.0),
        };
    Made, _reduce_made, _restore_made,
        |e| (
            py::Changes(e.changes.clone()),
            py_handles(&e.bodies, py::Body),
            py_handles(&e.sheets, py::Sheet)
        ),
        |changes: py::Changes, bodies: Vec<py::Body>, sheets: Vec<py::Sheet>| api::Made {
            changes: changes.0,
            bodies: clones(bodies, |v| v.0),
            sheets: clones(sheets, |v| v.0),
        };
    SheetsEdit, _reduce_sheets_edit, _restore_sheets_edit,
        |e| (py::Changes(e.changes.clone()), py_handles(&e.sheets, py::Sheet)),
        |changes: py::Changes, sheets: Vec<py::Sheet>| api::SheetsEdit {
            changes: changes.0,
            sheets: clones(sheets, |v| v.0),
        };
    SolidEdit, _reduce_solid_edit, _restore_solid_edit,
        |e| (py::Changes(e.changes.clone()), py::Body(e.body)),
        |changes: py::Changes, body: py::Body| api::SolidEdit {
            changes: changes.0,
            body: body.0,
        };
    CookieCut, _reduce_cookie_cut, _restore_cookie_cut,
        |e| (py::Changes(e.changes.clone()), py_handles(&e.sheets, py::Sheet)),
        |changes: py::Changes, sheets: Vec<py::Sheet>| api::CookieCut {
            changes: changes.0,
            sheets: clones(sheets, |v| v.0),
        };
}

#[pyfunction]
fn _restore_continuation(
    before: &Bound<'_, PyAny>,
    after: py::EntitySet,
) -> PyResult<py::Continuation> {
    macro_rules! linked {
        ($($class:ident),*) => {
            $(if let Ok(value) = before.cast::<py::$class>() {
                return Ok(py::Continuation(api::Continuation {
                    before: api::EntityHandle::$class(value.try_borrow()?.0),
                    after: after.0,
                }));
            })*
        }
    }
    linked!(
        Body, Sheet, Wireframe, Face, Edge, Vertex, Mark, Sketch, Chain
    );
    if let Ok(value) = before.cast::<py::CosmeticThread>() {
        return Ok(py::Continuation(api::Continuation {
            before: api::EntityHandle::Thread(value.try_borrow()?.0),
            after: after.0,
        }));
    }
    Err(PyTypeError::new_err("expected a Golf handle"))
}

#[pyfunction]
fn _reduce_continuation<'py>(
    py: Python<'py>,
    value: &py::Continuation,
) -> PyResult<Bound<'py, PyTuple>> {
    let restore = py.import("golf_py")?.getattr("_restore_continuation")?;
    let args = (
        entity(py, value.0.before)?,
        py::EntitySet(value.0.after.clone()),
    )
        .into_pyobject(py)?;
    PyTuple::new(py, [restore, args.into_any()])
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    register_groups(m)?;
    m.add_function(pyo3::wrap_pyfunction!(_restore_continuation, m)?)?;
    m.py().import("copyreg")?.getattr("pickle")?.call1((
        m.getattr("Continuation")?,
        pyo3::wrap_pyfunction!(_reduce_continuation, m)?,
    ))?;
    Ok(())
}
