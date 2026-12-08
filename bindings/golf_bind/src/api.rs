/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! golf's modelling API under the names the bindings give its classes.

pub use golf::modelling_api::ModellingBody as Body;
pub use golf::modelling_api::ModellingEdge as Edge;
pub use golf::modelling_api::ModellingFace as Face;
pub use golf::modelling_api::ModellingMark as Mark;
pub use golf::modelling_api::ModellingSheet as Sheet;
pub use golf::modelling_api::ModellingVertex as Vertex;
pub use golf::modelling_api::ModellingWireframe as Wireframe;
pub use golf::modelling_api::*;

pub use crate::features::FeaturesData as Features;
pub use crate::features::HoleData as Hole;
pub use crate::features::HoleStepData as HoleStep;
pub use crate::features::ThinWallData as ThinWall;
