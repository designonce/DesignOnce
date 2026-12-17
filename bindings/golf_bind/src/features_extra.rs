/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use crate::api;

/// A thread found in a part: modelled in its faces, or a cosmetic thread the part records on a
/// plain cylinder, read from its record.
#[class(wraps = api::Thread, identity_copy)]
impl Thread {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }
    fn kind(&self) -> api::ThreadKind {
        self.info.kind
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
    /// The diameter at which the ridges are half a pitch long along the axis, at the axis's
    /// origin; None where the flanks are not straight.
    fn pitch_diameter(&self) -> Option<f64> {
        self.info.pitch_diameter
    }
    /// Outside a shaft or inside a hole.
    fn side(&self) -> api::ThreadSide {
        self.info.side
    }
    /// Which way it turns; None for a thread of NURBS flanks that are not helicoids.
    fn hand(&self) -> Option<api::ThreadHand> {
        self.info.hand
    }
    fn pitch(&self) -> Option<f64> {
        self.info.pitch
    }
    fn starts(&self) -> Option<u32> {
        self.info.starts
    }
    /// The angle between the two flanks of a ridge, in radians.
    fn flank_angle(&self) -> Option<f64> {
        self.info.flank_angle_radians
    }
    /// How much the diameters grow for each millimetre along the axis.
    fn taper(&self) -> f64 {
        self.info.taper
    }
    /// How far the flanks reach along the axis.
    fn length(&self) -> f64 {
        self.info.length
    }
    /// The standard thread it is, such as "M6" or "1/2-14 NPT": for a modelled thread the listed
    /// thread that agrees with it, with no class, or None; for a cosmetic thread the one it
    /// records, with its class.
    fn designation(&self) -> Option<String> {
        self.info.designation.clone()
    }
    /// The part's record of a cosmetic thread, which `model_threads` and `bore_clearance` take;
    /// None for a modelled thread.
    fn cosmetic(&self) -> Option<api::CosmeticThread> {
        self.info
            .cosmetic
            .and_then(|id| self.handles.threads.get(&id).copied())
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

/// A connected chain of fillet faces joined across smooth edges with the same bend.
#[class(wraps = api::Fillet, identity_copy)]
impl Fillet {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }
    fn faces(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.faces)
    }
    /// The smallest radius among the chain's faces, in millimetres.
    fn min_radius(&self) -> f64 {
        self.info.min_radius
    }
    /// The largest radius among the chain's faces, in millimetres.
    fn max_radius(&self) -> f64 {
        self.info.max_radius
    }
    /// Whether the fillet bends outwards.
    fn is_convex(&self) -> bool {
        self.info.convex
    }
    /// Whether the fillet bends inwards.
    fn is_concave(&self) -> bool {
        !self.info.convex
    }
}

/// A band of chamfer faces of one slant width between two rims.
#[class(wraps = api::Chamfer, identity_copy)]
impl Chamfer {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }
    fn faces(&self) -> Vec<api::Face> {
        self.face_handles(&self.info.faces)
    }
    /// The slant width across the band, in millimetres.
    fn width(&self) -> f64 {
        self.info.width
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
