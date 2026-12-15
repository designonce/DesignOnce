/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use crate::api;

/// A modelled thread, not a cosmetic thread designation.
#[class(wraps = api::Thread, identity_copy)]
impl Thread {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }
    fn axis(&self) -> api::Axis {
        self.info.axis
    }
    fn major_diameter(&self) -> f64 {
        self.info.major_diameter
    }
    fn minor_diameter(&self) -> f64 {
        self.info.minor_diameter
    }
    fn major_faces(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.major_faces)
    }
    fn minor_faces(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.minor_faces)
    }
    fn flanks(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.flanks)
    }
    fn faces(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.faces)
    }
}

#[class(wraps = api::Pocket, identity_copy)]
impl Pocket {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }
    fn region(&self) -> usize {
        self.info.region
    }
    fn floors(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.floors)
    }
    fn up(&self) -> Vector3 {
        self.info.up
    }
    fn faces(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.faces)
    }
}

#[class(wraps = api::SharpCorner, identity_copy)]
impl SharpCorner {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }
    fn vertices(&self) -> Vec<api::Vertex> {
        self.info
            .vertices
            .iter()
            .map(|id| self.handles.vertices[id])
            .collect()
    }
    fn faces(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.faces)
    }
    fn edges(&self) -> Vec<api::Edge> {
        self.info
            .edges
            .iter()
            .map(|id| self.handles.edges[id])
            .collect()
    }
}

#[class(wraps = api::FeatureFaces, identity_copy)]
impl FeatureFaces {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }
    fn faces(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.faces)
    }
}

fn diagnostic_entity(
    handles: &crate::features::Handles,
    tracked: bool,
    k: &api::EntityId,
) -> Option<api::EntityHandle> {
    if !tracked {
        return None;
    }
    handles
        .faces
        .get(k)
        .copied()
        .map(api::EntityHandle::Face)
        .or_else(|| handles.edges.get(k).copied().map(api::EntityHandle::Edge))
        .or_else(|| {
            handles
                .vertices
                .get(k)
                .copied()
                .map(api::EntityHandle::Vertex)
        })
}

#[class(wraps = api::FeatureSkipped, identity_copy)]
impl FeatureSkipped {
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.info.debug_record_key
    }
    fn entity(&self) -> Option<api::EntityHandle> {
        diagnostic_entity(
            &self.handles,
            self.info.tracked,
            &self.info.debug_record_key,
        )
    }
    fn message(&self) -> String {
        self.info.message.clone()
    }
}

#[class(wraps = api::FeatureDiagnostic, identity_copy)]
impl FeatureDiagnostic {
    fn stage(&self) -> api::FeatureStage {
        self.info.stage
    }
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.info.debug_record_key
    }
    fn entity(&self) -> Option<api::EntityHandle> {
        diagnostic_entity(
            &self.handles,
            self.info.tracked,
            &self.info.debug_record_key,
        )
    }
    fn message(&self) -> String {
        self.info.message.clone()
    }
}

#[enumeration(wraps = api::FeatureStage)]
pub enum FeatureStage {
    Product,
    Hints,
    Groups,
    VisibilityMesh,
    Approaches,
}

#[class(wraps = api::FeatureStageFailure)]
impl FeatureStageFailure {
    fn stage(&self) -> api::FeatureStage {
        self.stage
    }
    fn message(&self) -> String {
        self.message.clone()
    }
}

#[enumeration(wraps = api::FeatureStatus)]
pub enum FeatureStatus {
    Complete,
    Partial,
    Disabled,
    Failed,
}
