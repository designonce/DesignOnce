/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Hole as ModelHole;
use golf::modelling_api::HoleSection as ModelSection;
use golf::modelling_api::ThinWall as ModelWall;
use golf_bind_macro::class;

use crate::api;

#[derive(Clone)]
pub struct FeaturesData {
    read_at: golf::part::PartKey,
    holes: Vec<HoleData>,
    walls: Vec<ThinWallData>,
    details: api::FeatureDetails,
}

#[derive(Clone)]
pub struct HoleData {
    pub(crate) read_at: golf::part::PartKey,
    faces: Vec<api::Face>,
    pub(crate) info: ModelHole,
    steps: Vec<HoleStepData>,
}

#[derive(Clone)]
pub struct ThinWallData {
    pub(crate) read_at: golf::part::PartKey,
    faces: Vec<api::Face>,
    pub(crate) info: ModelWall,
}

#[derive(Clone)]
pub struct HoleStepData {
    read_at: golf::part::PartKey,
    faces: Vec<api::Face>,
    info: ModelSection,
}

fn has_faces<'a>(
    part: &api::Part,
    read_at: golf::part::PartKey,
    faces: impl Iterator<Item = &'a api::Face>,
) -> bool {
    read_at.stream() == part.part().key().stream()
        && faces.map(api::Face::id).all(|id| part.face(&id).is_ok())
}

fn resolve_faces(part: &api::Part, ids: &[api::EntityId]) -> api::Result<Vec<api::Face>> {
    ids.iter().map(|id| part.face(id)).collect()
}

impl FeaturesData {
    pub fn build(part: &api::Part, chord: f64, angle: f64) -> api::Result<Self> {
        let mut details = part.features(chord, angle)?;
        let read_at = part.part().key();
        let mut holes = std::mem::take(&mut details.holes);
        holes.sort_by(|a, b| {
            a.axis
                .origin()
                .to_array()
                .iter()
                .zip(b.axis.origin().to_array())
                .map(|(x, y)| x.total_cmp(&y))
                .find(|order| !order.is_eq())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let holes = holes
            .into_iter()
            .map(|info| {
                let steps = info
                    .sections
                    .iter()
                    .map(|section| {
                        Ok(HoleStepData {
                            read_at,
                            faces: resolve_faces(part, &section.faces)?,
                            info: section.clone(),
                        })
                    })
                    .collect::<api::Result<_>>()?;
                Ok(HoleData {
                    read_at,
                    faces: resolve_faces(part, &info.faces)?,
                    info,
                    steps,
                })
            })
            .collect::<api::Result<_>>()?;
        let mut walls = std::mem::take(&mut details.thin_walls);
        walls.sort_by(|a, b| a.thickness.total_cmp(&b.thickness));
        let walls = walls
            .into_iter()
            .map(|info| {
                Ok(ThinWallData {
                    read_at,
                    faces: resolve_faces(part, &info.faces)?,
                    info,
                })
            })
            .collect::<api::Result<_>>()?;
        Ok(Self {
            read_at,
            holes,
            walls,
            details,
        })
    }
}

/// Holes and thin walls found in one part.
#[class(wraps = api::Features)]
impl Features {
    fn holes(&self) -> Vec<api::Hole> {
        self.holes.clone()
    }

    fn thin_walls(&self) -> Vec<api::ThinWall> {
        self.walls.clone()
    }

    fn belongs_to(&self, part: &api::Part) -> bool {
        let faces = self
            .holes
            .iter()
            .flat_map(|hole| &hole.faces)
            .chain(self.walls.iter().flat_map(|wall| &wall.faces));
        has_faces(part, self.read_at, faces)
            && self
                .details
                .threads
                .iter()
                .flat_map(|t| &t.faces)
                .chain(self.details.pockets.iter().flat_map(|p| &p.faces))
                .chain(self.details.sharp_corners.iter().flat_map(|c| &c.faces))
                .chain(self.details.occluded.iter().flat_map(|o| &o.faces))
                .all(|id| part.face(id).is_ok())
    }

    fn skipped(&self) -> Vec<String> {
        self.details.skipped_messages.clone()
    }

    fn threads(&self) -> Vec<api::Thread> {
        self.details.threads.clone()
    }

    fn pockets(&self) -> Vec<api::Pocket> {
        self.details.pockets.clone()
    }

    fn sharp_corners(&self) -> Vec<api::SharpCorner> {
        self.details.sharp_corners.clone()
    }

    fn occluded(&self) -> Vec<api::FeatureFaces> {
        self.details.occluded.clone()
    }

    fn preparation_skipped(&self) -> Vec<api::FeatureDiagnostic> {
        self.details.preparation_skipped.clone()
    }
}

/// A hole found in a part.
#[class(wraps = api::Hole, list)]
impl Hole {
    fn belongs_to(&self, part: &api::Part) -> bool {
        has_faces(part, self.read_at, self.faces.iter())
    }

    fn faces(&self) -> Vec<api::Face> {
        self.faces.clone()
    }

    fn axis(&self) -> api::Result<api::Axis> {
        Ok(self.info.axis)
    }

    fn entry(&self) -> api::Point3 {
        self.info.axis.origin()
    }

    fn depth(&self) -> f64 {
        self.info.depth
    }

    fn diameter(&self) -> f64 {
        self.info.diameter
    }

    fn kind(&self) -> String {
        format!("{:?}", self.info.kind)
    }

    fn entry_occluded(&self) -> bool {
        self.info.entry_occluded
    }

    fn exit_occluded(&self) -> bool {
        self.info.exit_occluded
    }

    fn steps(&self) -> Vec<api::HoleStep> {
        self.steps.clone()
    }
}

/// One section of a hole, in order from its entry.
#[class(wraps = api::HoleStep)]
impl HoleStep {
    fn belongs_to(&self, part: &api::Part) -> bool {
        has_faces(part, self.read_at, self.faces.iter())
    }

    fn faces(&self) -> Vec<api::Face> {
        self.faces.clone()
    }

    fn kind(&self) -> String {
        format!("{:?}", self.info.kind)
    }

    fn min_radius(&self) -> Option<f64> {
        self.info
            .min_diameter
            .or(self.info.diameter)
            .map(|d| d / 2.)
    }

    fn max_radius(&self) -> Option<f64> {
        self.info
            .max_diameter
            .or(self.info.diameter)
            .map(|d| d / 2.)
    }

    fn depth(&self) -> Option<f64> {
        self.info.depth
    }

    fn start(&self) -> f64 {
        self.info.start
    }

    fn length(&self) -> f64 {
        self.info.length
    }

    fn half_angle(&self) -> Option<f64> {
        self.info.half_angle_radians
    }

    fn tip_angle(&self) -> Option<f64> {
        self.info.tip_angle_radians
    }
}

/// Two faces separated by a thin region of material.
#[class(wraps = api::ThinWall, list)]
impl ThinWall {
    fn belongs_to(&self, part: &api::Part) -> bool {
        has_faces(part, self.read_at, self.faces.iter())
    }

    fn faces(&self) -> Vec<api::Face> {
        self.faces.clone()
    }

    fn thickness(&self) -> f64 {
        self.info.thickness
    }

    fn nearest_points(&self) -> Vec<api::Point3> {
        self.info.points.to_vec()
    }
}
