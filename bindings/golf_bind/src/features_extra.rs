/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::EntityId;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use crate::api;

/// A modelled thread, not a cosmetic thread designation.
#[class(wraps = api::Thread)]
impl Thread {
    fn axis(&self) -> api::Axis {
        self.axis
    }
    fn major_diameter(&self) -> f64 {
        self.major_diameter
    }
    fn minor_diameter(&self) -> f64 {
        self.minor_diameter
    }
    fn major_faces(&self) -> Vec<EntityId> {
        self.major_faces.clone()
    }
    fn minor_faces(&self) -> Vec<EntityId> {
        self.minor_faces.clone()
    }
    fn flanks(&self) -> Vec<EntityId> {
        self.flanks.clone()
    }
    fn faces(&self) -> Vec<EntityId> {
        self.faces.clone()
    }
}

#[class(wraps = api::Pocket)]
impl Pocket {
    fn region(&self) -> usize {
        self.region
    }
    fn floors(&self) -> Vec<EntityId> {
        self.floors.clone()
    }
    fn up(&self) -> Vector3 {
        self.up
    }
    fn faces(&self) -> Vec<EntityId> {
        self.faces.clone()
    }
}

#[class(wraps = api::SharpCorner)]
impl SharpCorner {
    fn vertices(&self) -> Vec<EntityId> {
        self.vertices.clone()
    }
    fn faces(&self) -> Vec<EntityId> {
        self.faces.clone()
    }
    fn edges(&self) -> Vec<EntityId> {
        self.edges.clone()
    }
}

#[class(wraps = api::FeatureFaces)]
impl FeatureFaces {
    fn faces(&self) -> Vec<EntityId> {
        self.faces.clone()
    }
}

#[class(wraps = api::FeatureDiagnostic)]
impl FeatureDiagnostic {
    fn stage(&self) -> api::FeatureStage {
        self.stage
    }
    fn entity(&self) -> EntityId {
        self.entity
    }
    fn message(&self) -> String {
        self.message.clone()
    }
}

#[enumeration(wraps = api::FeatureStage)]
pub enum FeatureStage {
    Hints,
    Groups,
    Approaches,
}
