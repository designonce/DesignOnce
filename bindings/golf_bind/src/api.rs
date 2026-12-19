/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! golf's modelling API under the names the bindings give its classes.

/// The curves and plane of a chain, which a [`Chain`] handle names in a part.
pub use golf::modelling_api::Chain as ChainGeometry;
pub use golf::modelling_api::Hand as ThreadHand;
pub use golf::modelling_api::ModellingBody as Body;
pub use golf::modelling_api::ModellingChain as Chain;
pub use golf::modelling_api::ModellingEdge as Edge;
pub use golf::modelling_api::ModellingFace as Face;
pub use golf::modelling_api::ModellingMark as Mark;
pub use golf::modelling_api::ModellingSheet as Sheet;
pub use golf::modelling_api::ModellingSketch as Sketch;
pub use golf::modelling_api::ModellingThread as CosmeticThread;
pub use golf::modelling_api::ModellingVertex as Vertex;
pub use golf::modelling_api::ModellingWireframe as Wireframe;
pub use golf::modelling_api::OffsetChains as ChainOffset;
/// The curves and plane of a sketch, which a [`Sketch`] handle names in a part.
pub use golf::modelling_api::Sketch as SketchGeometry;
pub use golf::modelling_api::*;
pub type VolatileRecordKey = EntityId;

pub type FeatureSkipped = crate::features::Finding<golf::modelling_api::FeatureSkipped>;
pub type FeatureDiagnostic = crate::features::Finding<golf::modelling_api::FeatureDiagnostic>;
pub type Features = crate::features::Finding<golf::modelling_api::FeatureDetails>;
pub type Hole = crate::features::Finding<golf::modelling_api::Hole>;
pub type HoleStep = crate::features::Finding<golf::modelling_api::HoleSection>;
pub type ThinWall = crate::features::Finding<golf::modelling_api::ThinWall>;
pub type Thread = crate::features::Finding<golf::modelling_api::Thread>;
pub type Pocket = crate::features::Finding<golf::modelling_api::Pocket>;
pub type Fillet = crate::features::Finding<golf::modelling_api::Fillet>;
pub type Chamfer = crate::features::Finding<golf::modelling_api::Chamfer>;
pub type Blend = crate::features::Finding<golf::modelling_api::Blend>;
pub type SharpCorner = crate::features::Finding<golf::modelling_api::SharpCorner>;
pub type FeatureFaces = crate::features::Finding<golf::modelling_api::FeatureFaces>;

#[derive(Clone)]
pub struct MaterializedRegion(pub std::sync::Arc<Part>, pub Vec<RegionFace>);
