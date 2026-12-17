/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::ShapeList;
use golf_bind_macro::class;

use crate::api;

/// Tracked entities, grouped by kind.
#[class(wraps = api::EntitySet, identity_copy)]
impl EntitySet {
    fn bodies(&self) -> Vec<api::Body> {
        self.bodies.clone()
    }

    fn sheets(&self) -> Vec<api::Sheet> {
        self.sheets.clone()
    }

    fn wireframes(&self) -> Vec<api::Wireframe> {
        self.wireframes.clone()
    }

    fn faces(&self) -> ShapeList<api::Face> {
        self.faces.clone()
    }

    fn edges(&self) -> ShapeList<api::Edge> {
        self.edges.clone()
    }

    fn vertices(&self) -> ShapeList<api::Vertex> {
        self.vertices.clone()
    }

    fn marks(&self) -> Vec<api::Mark> {
        self.marks.clone()
    }

    fn sketches(&self) -> Vec<api::Sketch> {
        self.sketches.clone()
    }

    fn chains(&self) -> Vec<api::Chain> {
        self.chains.clone()
    }

    /// Threads the part records.
    fn threads(&self) -> Vec<api::CosmeticThread> {
        self.threads.clone()
    }
}

/// An entity of the input and the entities it became.
#[class(wraps = api::Continuation, identity_copy, list)]
impl Continuation {
    fn before(&self) -> api::EntityHandle {
        self.before
    }

    fn after(&self) -> api::EntitySet {
        self.after.clone()
    }
}

/// What an edit changed. Removed and unresolved handles refer to the input revision.
#[class(wraps = api::Changes, identity_copy)]
impl Changes {
    /// New entities with no predecessor of the same kind in the edited part.
    fn created(&self) -> api::EntitySet {
        self.created.clone()
    }

    /// Current entities that continue at least one affected input entity.
    fn modified(&self) -> api::EntitySet {
        self.modified.clone()
    }

    /// Input entities that resolve to nothing on the edited part.
    fn removed(&self) -> api::EntitySet {
        self.removed.clone()
    }

    /// Input entities whose successors the edit could not determine.
    fn unresolved(&self) -> api::EntitySet {
        self.unresolved.clone()
    }

    /// Affected input entities and their successors, including splits and merges.
    fn continuations(&self) -> Vec<api::Continuation> {
        self.continuations.clone()
    }

    /// The part's threads the edit left out, as none of their faces are left on their cylinders,
    /// in record order. They name the threads in the part before the edit.
    fn dropped_threads(&self) -> Vec<api::CosmeticThread> {
        self.dropped_threads.clone()
    }
}

/// A Boolean edit and its operand-derived faces and edges.
#[class(wraps = api::BooleanEdit, identity_copy)]
impl BooleanEdit {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    /// Faces in the result whose geometry came from a tool face.
    fn tool_faces(&self) -> ShapeList<api::Face> {
        self.tool_faces.clone()
    }

    /// New edges where faces of different operands meet.
    fn intersection_edges(&self) -> ShapeList<api::Edge> {
        self.intersection_edges.clone()
    }

    /// The threads the edit made to fit a tool's threads, as a cut does with a tool that records a
    /// thread, in the order it made them.
    fn threads_made(&self) -> Vec<api::CosmeticThread> {
        self.threads_made.clone()
    }
}

/// A fillet or chamfer edit.
#[class(wraps = api::EdgeTreatment, identity_copy)]
impl EdgeTreatment {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    /// Faces built from an edge or a vertex for the treatment.
    fn treatment_faces(&self) -> ShapeList<api::Face> {
        self.treatment_faces.clone()
    }
}

/// One threading commit, including any drilling and finishing.
#[class(wraps = api::ThreadEdit, identity_copy)]
impl ThreadEdit {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }
    /// One group per input in caller order. Repeated inputs share the same resulting handles.
    fn groups(&self) -> Vec<api::ThreadGroup> {
        self.groups.clone()
    }
}

/// Handles for one cylinder, location or thread. Unused face roles are empty.
#[class(wraps = api::ThreadGroup, identity_copy)]
impl ThreadGroup {
    /// The new annotation when recording or tapping. None for physical cuts.
    fn thread(&self) -> Option<api::CosmeticThread> {
        self.thread
    }
    fn major_faces(&self) -> ShapeList<api::Face> {
        self.major_faces.clone().into()
    }
    fn minor_faces(&self) -> ShapeList<api::Face> {
        self.minor_faces.clone().into()
    }
    fn flanks(&self) -> ShapeList<api::Face> {
        self.flanks.clone().into()
    }
    fn run_out(&self) -> ShapeList<api::Face> {
        self.run_out.clone().into()
    }
    fn drill_faces(&self) -> ShapeList<api::Face> {
        self.drill_faces.clone().into()
    }
    fn chamfer_faces(&self) -> ShapeList<api::Face> {
        self.chamfer_faces.clone().into()
    }
    fn clearance_faces(&self) -> ShapeList<api::Face> {
        self.clearance_faces.clone().into()
    }
}

fn drilled_hole<'a>(
    edit: &'a api::Drilled,
    operation: &'static str,
    index: usize,
) -> api::Result<&'a api::DrilledHole> {
    edit.holes.get(index).ok_or_else(|| {
        crate::__convert::invalid(operation, format!("no drilling location {index}"))
    })
}

/// A drilling edit.
#[class(wraps = api::Drilled, identity_copy)]
impl Drilled {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    /// The number of locations supplied to the edit.
    fn num_holes(&self) -> usize {
        self.holes.len()
    }

    /// Faces of the hole at the given location index, including any surviving caps.
    fn faces(&self, location_index: usize) -> api::Result<ShapeList<api::Face>> {
        Ok(drilled_hole(self, "faces", location_index)?.faces.clone())
    }

    /// Cylinder faces at the drill radius, excluding the drill point and any wider recess.
    fn bore_faces(&self, location_index: usize) -> api::Result<ShapeList<api::Face>> {
        Ok(drilled_hole(self, "bore_faces", location_index)?
            .bore_faces
            .clone())
    }

    /// A circular edge at the entry end of the bore, or None if none survives.
    fn entry_rim(&self, location_index: usize) -> api::Result<Option<api::Edge>> {
        Ok(drilled_hole(self, "entry_rim", location_index)?.entry_rim)
    }
}

/// A solid split and the bodies on each known side.
#[class(wraps = api::Split, identity_copy)]
impl Split {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    /// Bodies above the tool. Empty for an unsided split.
    fn above(&self) -> Vec<api::Body> {
        self.above.clone()
    }

    /// Bodies below the tool. Empty for an unsided split.
    fn below(&self) -> Vec<api::Body> {
        self.below.clone()
    }
}

/// A cookie cut and the sheets it kept.
#[class(wraps = api::CookieCut, identity_copy)]
impl CookieCut {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    fn sheets(&self) -> Vec<api::Sheet> {
        self.sheets.clone()
    }
}

/// The bodies and sheets added by a sketch or chain operation.
#[class(wraps = api::Made, identity_copy)]
impl Made {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    fn bodies(&self) -> Vec<api::Body> {
        self.bodies.clone()
    }

    fn sheets(&self) -> Vec<api::Sheet> {
        self.sheets.clone()
    }
}

/// The resulting sheets of a trim or a solid converted to sheets.
#[class(wraps = api::SheetsEdit, identity_copy)]
impl SheetsEdit {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    fn sheets(&self) -> Vec<api::Sheet> {
        self.sheets.clone()
    }
}

/// The resulting body of a sheet converted to a solid.
#[class(wraps = api::SolidEdit, identity_copy)]
impl SolidEdit {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    fn body(&self) -> api::Body {
        self.body
    }
}
