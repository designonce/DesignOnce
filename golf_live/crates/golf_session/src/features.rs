/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::EntityId;
use golf::modelling_api::FeatureDetails;
use golf::modelling_api::HoleSection;
use golf::modelling_api::HoleSectionKind;
use golf::modelling_api::ModelError;
use golf::modelling_api::Part;
use golf::visibility::VisibilityError;
pub use golf_live_protocol::AxisInfo;
pub use golf_live_protocol::HoleInfo;
pub use golf_live_protocol::HoleStep;
pub use golf_live_protocol::WallInfo;
use serde::Serialize;

/// The chord used for feature visibility, in millimetres.
const FEATURE_CHORD: f64 = 0.01;
/// The angular mesh tolerance for feature visibility, in radians.
const FEATURE_ANGLE: f64 = 0.5;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FeatureAnalysis {
    pub part: String,
    pub version: u32,
    pub holes: Vec<HoleInfo>,
    pub thin_walls: Vec<WallInfo>,
    pub skipped: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub enum FeatureRef<'a> {
    Hole(&'a HoleInfo),
    Wall(&'a WallInfo),
    LocalHole(&'a golf::modelling_api::Hole),
    LocalWall(&'a golf::modelling_api::ThinWall),
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum FeatureLookupError {
    #[error("malformed feature id {0:?}; rerun features")]
    Malformed(String),
    #[error("feature id belongs to version {found}, not version {expected}; rerun features")]
    WrongVersion { found: u32, expected: u32 },
    #[error("no part named {0:?}; rerun features")]
    UnknownPart(String),
    #[error("no feature analysis for {0:?}; run features first")]
    Unavailable(String),
    #[error("no feature at {0:?}; rerun features")]
    NoSuchOrdinal(String),
    #[error("no loaded version; provide a version or run features first")]
    NoVersion,
    #[error("face {face} of {part:?} is not in the part's saved definition")]
    NotInDefinition { part: String, face: String },
    #[error(transparent)]
    Mesh(#[from] VisibilityError),
    #[error(transparent)]
    Model(#[from] ModelError),
}

fn face_id(key: impl Into<EntityId>) -> String {
    key.into().to_string()
}

fn hole_step_from_section(section: &HoleSection) -> HoleStep {
    let kind = match section.kind {
        HoleSectionKind::Cylinder => "Cylinder",
        HoleSectionKind::ConeTip => "ConeTip",
        HoleSectionKind::Countersink => "Countersink",
        HoleSectionKind::FlatBase => "FlatBase",
        HoleSectionKind::Undercut => "Undercut",
        HoleSectionKind::Counterbore => "Counterbore",
        HoleSectionKind::Other => "Other",
    };
    HoleStep {
        kind: kind.into(),
        faces: section.faces.iter().map(ToString::to_string).collect(),
        start_mm: section.start,
        length_mm: section.length,
        min_radius_mm: section.min_diameter.or(section.diameter).map(|d| d / 2.),
        max_radius_mm: section.max_diameter.or(section.diameter).map(|d| d / 2.),
        depth_mm: section.depth,
        half_angle_rad: section.half_angle_radians,
        tip_angle_rad: section.tip_angle_radians,
    }
}

impl FeatureAnalysis {
    pub fn build(part: &Part, name: &str, version: u32) -> Result<Self, FeatureLookupError> {
        Self::build_with_tolerance(part, name, version, FEATURE_CHORD, FEATURE_ANGLE)
    }

    pub fn build_with_tolerance(
        part: &Part,
        name: &str,
        version: u32,
        chord: f64,
        angle_radians: f64,
    ) -> Result<Self, FeatureLookupError> {
        let details = part.features(chord, angle_radians.to_degrees())?;
        Ok(Self::from_details(&details, name, version))
    }

    fn from_details(details: &FeatureDetails, name: &str, version: u32) -> Self {
        let mut holes: Vec<HoleInfo> = details
            .holes
            .iter()
            .enumerate()
            .map(|(index, hole)| HoleInfo {
                id: format!("Hole({}v{version})", index + 1),
                faces: hole.faces.iter().map(ToString::to_string).collect(),
                stable_faces: Vec::new(),
                entry: hole.axis.origin().to_array(),
                axis: AxisInfo {
                    origin: hole.axis.origin().to_array(),
                    direction: hole.axis.direction().to_array(),
                },
                depth_mm: hole.depth,
                diameter_mm: hole.diameter,
                kind: format!("{:?}", hole.kind),
                entry_occluded: hole.entry_occluded,
                exit_occluded: hole.exit_occluded,
                steps: hole.sections.iter().map(hole_step_from_section).collect(),
            })
            .collect();
        holes.sort_by(|a, b| {
            a.entry
                .iter()
                .zip(b.entry)
                .map(|(x, y)| x.total_cmp(&y))
                .find(|order| !order.is_eq())
                .unwrap_or_else(|| a.id.cmp(&b.id))
        });
        let mut thin_walls: Vec<WallInfo> = details
            .thin_walls
            .iter()
            .enumerate()
            .map(|(index, wall)| WallInfo {
                id: format!("Wall({}v{version})", index + 1),
                faces: wall.faces.map(face_id),
                stable_faces: Vec::new(),
                thickness_mm: wall.thickness,
                nearest_points: wall.points.map(|point| point.to_array()),
            })
            .collect();
        // IDs remain positions in the kernel order; only the reply order changes.
        thin_walls.sort_by(|a, b| {
            a.thickness_mm
                .total_cmp(&b.thickness_mm)
                .then_with(|| a.id.cmp(&b.id))
        });
        Self {
            part: name.into(),
            version,
            holes,
            thin_walls,
            skipped: details.skipped_messages.clone(),
        }
    }

    pub fn resolve(&self, id: &str) -> Result<FeatureRef<'_>, FeatureLookupError> {
        let (kind, _, version) = parse_feature_id(id)?;
        if version != self.version {
            return Err(FeatureLookupError::WrongVersion {
                found: version,
                expected: self.version,
            });
        }
        match kind {
            "Hole" => self
                .holes
                .iter()
                .find(|hole| hole.id == id)
                .map(FeatureRef::Hole),
            _ => self
                .thin_walls
                .iter()
                .find(|wall| wall.id == id)
                .map(FeatureRef::Wall),
        }
        .ok_or_else(|| FeatureLookupError::NoSuchOrdinal(id.into()))
    }
}

pub(crate) fn parse_feature_id(id: &str) -> Result<(&str, usize, u32), FeatureLookupError> {
    let (kind, rest) = id
        .split_once('(')
        .ok_or_else(|| FeatureLookupError::Malformed(id.into()))?;
    let rest = rest
        .strip_suffix(')')
        .ok_or_else(|| FeatureLookupError::Malformed(id.into()))?;
    let (ordinal, version) = rest
        .split_once('v')
        .ok_or_else(|| FeatureLookupError::Malformed(id.into()))?;
    if !matches!(kind, "Hole" | "Wall")
        || ordinal.starts_with('0')
        || version.starts_with('0')
        || !ordinal.bytes().all(|b| b.is_ascii_digit())
        || !version.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(FeatureLookupError::Malformed(id.into()));
    }
    let ordinal = ordinal
        .parse::<usize>()
        .map_err(|_| FeatureLookupError::Malformed(id.into()))?;
    let version = version
        .parse::<u32>()
        .map_err(|_| FeatureLookupError::Malformed(id.into()))?;
    Ok((kind, ordinal, version))
}
