/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::EntityId;
use golf::modelling_api::FeatureDetails;
use golf::modelling_api::HoleSection;
use golf::modelling_api::HoleSectionKind;
use golf::modelling_api::ModelError;
use golf::modelling_api::ModellingFace;
use golf::modelling_api::Part;
use golf::visibility::VisibilityError;
pub use golf_live_protocol::AxisInfo;
pub use golf_live_protocol::HoleInfo;
pub use golf_live_protocol::HoleStep;
use golf_live_protocol::SelectionContext;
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
    /// With a face's stable id, the selection of that face; for a part of a saved model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_context: Option<SelectionContext>,
    pub holes: Vec<HoleInfo>,
    pub thin_walls: Vec<WallInfo>,
    pub skipped: Vec<String>,
    /// The faces of each hole and wall, in their order, as records of the analysed part: what
    /// images draw, never part of a reply.
    #[serde(skip)]
    records: FeatureRecords,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct FeatureRecords {
    holes: Vec<Vec<EntityId>>,
    walls: Vec<[EntityId; 2]>,
}

#[derive(Clone, Copy, Debug)]
pub enum FeatureRef<'a> {
    /// A hole of a reply, with its faces' records in the analysed part.
    Hole {
        info: &'a HoleInfo,
        faces: &'a [EntityId],
    },
    /// A wall of a reply, with its faces' records in the analysed part.
    Wall {
        info: &'a WallInfo,
        faces: &'a [EntityId; 2],
    },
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
    #[error("face {face} of {part:?} is not in the part that owns its records")]
    NotInDefinition { part: String, face: String },
    #[error(transparent)]
    Mesh(#[from] VisibilityError),
    #[error(transparent)]
    Model(#[from] ModelError),
}

/// The stable ids of `faces`, records of the analysed part, in the part that owns its records.
struct FaceNames<'a> {
    owner: &'a Part,
    part: &'a str,
}

impl FaceNames<'_> {
    fn of(&self, face: EntityId) -> Result<String, FeatureLookupError> {
        self.owner
            .debug_entity_by_record_key(face)
            .map(|handle| handle.stable_entity_id().to_string())
            .ok_or_else(|| FeatureLookupError::NotInDefinition {
                part: self.part.into(),
                face: face.to_string(),
            })
    }

    fn list(&self, faces: &[ModellingFace]) -> Result<Vec<String>, FeatureLookupError> {
        faces
            .iter()
            .map(|face| self.of(face.debug_record_key()))
            .collect()
    }
}

fn hole_step_from_section(
    section: &HoleSection,
    names: &FaceNames,
) -> Result<HoleStep, FeatureLookupError> {
    let kind = match section.kind {
        HoleSectionKind::Cylinder => "Cylinder",
        HoleSectionKind::ConeTip => "ConeTip",
        HoleSectionKind::Countersink => "Countersink",
        HoleSectionKind::FlatBase => "FlatBase",
        HoleSectionKind::Undercut => "Undercut",
        HoleSectionKind::Counterbore => "Counterbore",
        HoleSectionKind::Other => "Other",
    };
    Ok(HoleStep {
        kind: kind.into(),
        faces: names.list(&section.faces)?,
        start_mm: section.start,
        length_mm: section.length,
        min_radius_mm: section.min_diameter.or(section.diameter).map(|d| d / 2.),
        max_radius_mm: section.max_diameter.or(section.diameter).map(|d| d / 2.),
        depth_mm: section.depth,
        half_angle_rad: section.half_angle_radians,
        tip_angle_rad: section.tip_angle_radians,
    })
}

impl FeatureAnalysis {
    /// The features of `part`, its faces named by their stable ids in `owner`, the part that owns
    /// its records: its saved definition, or `part` itself.
    pub fn build(
        part: &Part,
        owner: &Part,
        name: &str,
        version: u32,
    ) -> Result<Self, FeatureLookupError> {
        let details = part.features(FEATURE_CHORD, FEATURE_ANGLE.to_degrees())?;
        Self::from_details(&details, &FaceNames { owner, part: name }, version)
    }

    fn from_details(
        details: &FeatureDetails,
        names: &FaceNames,
        version: u32,
    ) -> Result<Self, FeatureLookupError> {
        let holes = details
            .holes
            .iter()
            .enumerate()
            .map(|(index, hole)| {
                let info = HoleInfo {
                    id: format!("Hole({}v{version})", index + 1),
                    faces: names.list(&hole.faces)?,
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
                    steps: hole
                        .sections
                        .iter()
                        .map(|section| hole_step_from_section(section, names))
                        .collect::<Result<_, _>>()?,
                };
                Ok((
                    info,
                    hole.faces
                        .iter()
                        .map(ModellingFace::debug_record_key)
                        .collect(),
                ))
            })
            .collect::<Result<Vec<_>, FeatureLookupError>>()?;
        let walls = details
            .thin_walls
            .iter()
            .enumerate()
            .map(|(index, wall)| {
                let [a, b] = &wall.faces;
                let info = WallInfo {
                    id: format!("Wall({}v{version})", index + 1),
                    faces: [
                        names.of(a.debug_record_key())?,
                        names.of(b.debug_record_key())?,
                    ],
                    thickness_mm: wall.thickness,
                    nearest_points: wall.points.map(|point| point.to_array()),
                };
                Ok((info, [a.debug_record_key(), b.debug_record_key()]))
            })
            .collect::<Result<Vec<_>, FeatureLookupError>>()?;
        let (holes, hole_records) = holes.into_iter().unzip();
        let (thin_walls, wall_records) = walls.into_iter().unzip();
        Ok(Self {
            part: names.part.into(),
            version,
            selection_context: None,
            holes,
            thin_walls,
            skipped: details.skipped_messages.clone(),
            records: FeatureRecords {
                holes: hole_records,
                walls: wall_records,
            },
        })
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
                .zip(&self.records.holes)
                .find(|(hole, _)| hole.id == id)
                .map(|(info, faces)| FeatureRef::Hole { info, faces }),
            _ => self
                .thin_walls
                .iter()
                .zip(&self.records.walls)
                .find(|(wall, _)| wall.id == id)
                .map(|(info, faces)| FeatureRef::Wall { info, faces }),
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
