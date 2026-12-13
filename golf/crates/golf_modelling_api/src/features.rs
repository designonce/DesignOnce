/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_features::Approaches;
use golf_features::Groups;
use golf_features::Hints;
pub use golf_features::HoleKind;
use golf_spaces::MeshTolerance;
use golf_visibility::MeshedBody;

use crate::Axis;
use crate::EntityId;
use crate::ErrorKind;
use crate::ModelError;
use crate::Part;
use crate::Point3;
use crate::Result;
use crate::Vector3;

/// The machined features of a part, from [`Part::features`], with faces, edges and vertices named
/// by their ids in that part.
///
/// Empty lists do not mean the part is safe to make: they mean only that no feature of that kind
/// was found.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureDetails {
    /// Pairs of faces with material between them, further apart than 0.01 mm and nearer than
    /// 2 mm, in the key order of their faces.
    pub thin_walls: Vec<ThinWall>,
    /// The holes, in the order of their axes, then along each axis.
    pub holes: Vec<Hole>,
    /// The modelled threads.
    pub threads: Vec<Thread>,
    /// The regions sunk into the part from a flat floor, in the order of their regions.
    pub pockets: Vec<Pocket>,
    /// Groups of neighbouring faces that no direction of approach reaches, in the order of their
    /// first faces.
    pub occluded: Vec<FeatureFaces>,
    /// The inside corners that no round tool reaches.
    pub sharp_corners: Vec<SharpCorner>,
    /// The faces for which the feature search itself failed, in the order it met them.
    pub skipped: Vec<FeatureSkipped>,
    /// The faces and edges that the stages before the search could not judge, stage by stage in
    /// the order of [`FeatureStage`], each stage in the order it met them.
    pub preparation_skipped: Vec<FeatureDiagnostic>,
    /// Every entry of [`preparation_skipped`](Self::preparation_skipped), then of
    /// [`skipped`](Self::skipped), as text naming the entity and the error.
    pub skipped_messages: Vec<String>,
}

/// Two faces with the part's material between them, nearer each other than 2 mm.
#[derive(Clone, Debug, PartialEq)]
pub struct ThinWall {
    /// The two faces, the lower key first. No two share a vertex or belong to one thread.
    pub faces: [EntityId; 2],
    /// The distance between [`points`](Self::points), in millimetres. The search for the nearest
    /// points stops after 200 steps, so the true thickness can be less.
    pub thickness: f64,
    /// The nearest points found, on the faces in the order of [`faces`](Self::faces).
    pub points: [Point3; 2],
}

/// A drilled or bored hole: steps of a bore about one axis, from its entry to its far end.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    /// The hole's axis, through its entry and pointing into it.
    pub axis: Axis,
    /// Whether it goes through, ends at a flat floor or a cone tip, or is none of these.
    pub kind: HoleKind,
    /// Twice the radius of its narrowest cylinder, in millimetres.
    pub diameter: f64,
    /// How deep it is along its axis, in millimetres, to where a cone tip meets the bore rather
    /// than to the tip.
    pub depth: f64,
    /// Its steps along the axis, from the entry, counterbores and countersinks included.
    pub sections: Vec<HoleSection>,
    /// The faces of all its sections, each once, in key order.
    pub faces: Vec<EntityId>,
    /// Whether a ray out of the hole along its axis, from its middle, meets another face.
    pub entry_occluded: bool,
    /// Whether a ray into the hole along its axis, from its middle, meets a face that is not the
    /// hole's.
    pub exit_occluded: bool,
}

/// The kind of one step of a [`Hole`] along its axis, which sets the [`HoleSection`] fields that
/// are not `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoleSectionKind {
    /// Concave cylinder faces of one radius. Has a [`diameter`](HoleSection::diameter).
    Cylinder,
    /// A concave cone that closes the hole. Has a
    /// [`tip_angle_radians`](HoleSection::tip_angle_radians).
    ConeTip,
    /// A concave cone from one diameter to another. Has a
    /// [`half_angle_radians`](HoleSection::half_angle_radians), a
    /// [`min_diameter`](HoleSection::min_diameter) and a
    /// [`max_diameter`](HoleSection::max_diameter).
    Countersink,
    /// A plane square to the axis across the hole's end. Has a
    /// [`diameter`](HoleSection::diameter), and a [`fillet`](HoleSection::fillet) where a round
    /// joins it to the cylinder before it.
    FlatBase,
    /// A wider cylinder between two narrower ones, with the planes either side of it. Has a
    /// [`min_diameter`](HoleSection::min_diameter), a [`max_diameter`](HoleSection::max_diameter)
    /// and a [`depth`](HoleSection::depth).
    Undercut,
    /// A wider cylinder at the entry, ending at a plane before the hole goes on narrower. Has a
    /// [`diameter`](HoleSection::diameter), a [`base`](HoleSection::base), and a
    /// [`fillet`](HoleSection::fillet) where a round joins them.
    Counterbore,
    /// Any other step. Has no fields beyond those every section has.
    Other,
}

/// One step of a [`Hole`] along its axis. Fields that its [`kind`](Self::kind) does not have are
/// `None`.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleSection {
    /// What the step is.
    pub kind: HoleSectionKind,
    /// The distance from the hole's entry along its axis to the step's start, in millimetres.
    pub start: f64,
    /// The step's extent along the axis, in millimetres, including the whole of a cone tip or
    /// countersink.
    pub length: f64,
    /// The step's faces. A flat base's include its fillet's faces; a counterbore's include its
    /// cylinder's, its fillet's and its base's.
    pub faces: Vec<EntityId>,
    /// The diameter of a cylinder, flat base or counterbore, in millimetres.
    pub diameter: Option<f64>,
    /// The smaller diameter of a countersink or undercut, in millimetres.
    pub min_diameter: Option<f64>,
    /// The larger diameter of a countersink or undercut, in millimetres.
    pub max_diameter: Option<f64>,
    /// An undercut's length along the axis, in millimetres; equal to its
    /// [`length`](Self::length).
    pub depth: Option<f64>,
    /// The angle across a cone tip, in radians.
    pub tip_angle_radians: Option<f64>,
    /// The angle between a countersink's cone and its axis, in radians.
    pub half_angle_radians: Option<f64>,
    /// The faces of the round between a flat base or counterbore base and the cylinder before it.
    pub fillet: Option<Vec<EntityId>>,
    /// The plane faces at the end of a counterbore.
    pub base: Option<Vec<EntityId>>,
}

/// A modelled thread: two chains of cylinders about one axis, of different radii, both meeting the
/// same two faces, the thread's flanks. It is geometry in the part, not a thread note.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    /// The axis of the larger chain's first cylinder.
    pub axis: Axis,
    /// The larger chain's diameter, in millimetres.
    pub major_diameter: f64,
    /// The smaller chain's diameter, in millimetres.
    pub minor_diameter: f64,
    /// The larger chain's cylinders, in key order.
    pub major_faces: Vec<EntityId>,
    /// The smaller chain's cylinders, in key order.
    pub minor_faces: Vec<EntityId>,
    /// The two flank faces, in key order.
    pub flanks: Vec<EntityId>,
    /// The major cylinders, then the minor cylinders, then the flanks.
    pub faces: Vec<EntityId>,
}

/// A region sunk into the part from a flat floor.
#[derive(Clone, Debug, PartialEq)]
pub struct Pocket {
    /// The index of its region among the part's regions of faces.
    pub region: usize,
    /// The region's flat faces that are floors: deepest first, then in key order.
    pub floors: Vec<EntityId>,
    /// The deepest floor's outward normal, out of the pocket.
    pub up: Vector3,
    /// Every face of the region.
    pub faces: Vec<EntityId>,
}

/// Inside corners no round tool reaches: vertices where three concave edges between three faces
/// meet, those that share a face taken together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharpCorner {
    /// The corner vertices, in key order.
    pub vertices: Vec<EntityId>,
    /// The faces that meet at them, in key order.
    pub faces: Vec<EntityId>,
    /// The concave edges at the vertices, in key order.
    pub edges: Vec<EntityId>,
}

/// A set of faces named together, such as faces next to each other that no approach reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureFaces {
    /// The faces, in key order.
    pub faces: Vec<EntityId>,
}

/// A face or edge for which the feature search could not decide, and why. It is in no feature
/// that needed the decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureSkipped {
    /// The face, edge, vertex, shell or body.
    pub entity: EntityId,
    /// The error, as text.
    pub message: String,
}

/// A stage of preparation before the feature search, in the order they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureStage {
    /// Reading single faces and edges: how the faces at each edge meet, fillets and offset faces.
    Hints,
    /// Grouping faces and edges: faces about one axis, chains of edges, and regions of faces.
    Groups,
    /// Finding which faces each direction of approach reaches, on a mesh of the part.
    Approaches,
}

/// A face or edge that a preparation stage could not judge, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureDiagnostic {
    /// The stage that could not judge it.
    pub stage: FeatureStage,
    /// The face, edge, vertex, shell or body.
    pub entity: EntityId,
    /// The error, as text.
    pub message: String,
}

impl Part {
    /// The machined features of this part: holes, threads, pockets, thin walls, faces no tool
    /// reaches and sharp inside corners.
    ///
    /// `chord`, in millimetres, and `angle`, in degrees, set the mesh used to find which
    /// directions reach each face; they are not thresholds of the features. The part does not
    /// change.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where `chord` or `angle` is not positive
    ///   and finite.
    /// - [`Failed`](ErrorKind::Failed) where the part cannot be meshed, or a stage names a curve
    ///   or surface rather than a face, edge, vertex, shell or body.
    pub fn features(&self, chord: f64, angle: f64) -> Result<FeatureDetails> {
        if !chord.is_finite() || chord <= 0. || !angle.is_finite() || angle <= 0. {
            return Err(ModelError::invalid(
                "features",
                "chord and angle must be positive and finite",
            ));
        }
        let part = self.part();
        let hints = Hints::build(part);
        let groups = Groups::build(part, &hints);
        let mesh = MeshedBody::new(part, &MeshTolerance::new(chord, angle.to_radians()))
            .map_err(|error| ModelError::new(ErrorKind::Failed, "features", error.to_string()))?;
        let approaches = Approaches::build(part, &mesh);
        let machined = golf_features::Machined::build(part, &hints, &groups, &approaches);
        FeatureDetails::project(&machined, &hints, &groups, &approaches)
    }
}

impl FeatureDetails {
    fn project(
        source: &golf_features::Machined,
        hints: &Hints,
        groups: &Groups,
        approaches: &Approaches,
    ) -> Result<Self> {
        Ok(Self {
            thin_walls: source
                .thin_walls
                .iter()
                .map(|wall| ThinWall {
                    faces: wall.faces.map(EntityId::from),
                    thickness: wall.thickness,
                    points: wall.points,
                })
                .collect(),
            holes: source
                .holes
                .iter()
                .map(|hole| Hole {
                    axis: hole.axis,
                    kind: hole.kind,
                    diameter: hole.diameter,
                    depth: hole.depth,
                    sections: hole.sections.iter().map(HoleSection::from).collect(),
                    faces: hole.faces().into_iter().map(EntityId::from).collect(),
                    entry_occluded: hole.entry_occluded,
                    exit_occluded: hole.exit_occluded,
                })
                .collect(),
            threads: source
                .threads
                .iter()
                .map(|thread| Thread {
                    axis: thread.axis,
                    major_diameter: thread.major_diameter,
                    minor_diameter: thread.minor_diameter,
                    major_faces: thread
                        .major_faces
                        .iter()
                        .copied()
                        .map(EntityId::from)
                        .collect(),
                    minor_faces: thread
                        .minor_faces
                        .iter()
                        .copied()
                        .map(EntityId::from)
                        .collect(),
                    flanks: thread.flanks.into_iter().map(EntityId::from).collect(),
                    faces: thread.faces().map(EntityId::from).collect(),
                })
                .collect(),
            pockets: source
                .pockets
                .iter()
                .map(|pocket| Pocket {
                    region: pocket.region,
                    floors: pocket.floors.iter().copied().map(EntityId::from).collect(),
                    up: pocket.up,
                    faces: groups.regions.regions[pocket.region]
                        .faces
                        .iter()
                        .copied()
                        .map(EntityId::from)
                        .collect(),
                })
                .collect(),
            occluded: source
                .occluded
                .iter()
                .map(|faces| FeatureFaces {
                    faces: faces.iter().copied().map(EntityId::from).collect(),
                })
                .collect(),
            sharp_corners: source
                .sharp_corners
                .iter()
                .map(|corner| SharpCorner {
                    vertices: corner
                        .vertices
                        .iter()
                        .copied()
                        .map(EntityId::from)
                        .collect(),
                    faces: corner.faces.iter().copied().map(EntityId::from).collect(),
                    edges: corner.edges.iter().copied().map(EntityId::from).collect(),
                })
                .collect(),
            skipped: source
                .skipped
                .iter()
                .map(FeatureSkipped::try_from)
                .collect::<Result<_>>()?,
            skipped_messages: hints
                .skipped
                .iter()
                .chain(&groups.skipped)
                .chain(&approaches.skipped)
                .chain(&source.skipped)
                .map(|skipped| format!("{:?}: {}", skipped.entity, skipped.error))
                .collect(),
            preparation_skipped: [
                (FeatureStage::Hints, &hints.skipped),
                (FeatureStage::Groups, &groups.skipped),
                (FeatureStage::Approaches, &approaches.skipped),
            ]
            .into_iter()
            .flat_map(|(stage, skipped)| {
                skipped.iter().map(move |skipped| {
                    let skipped = FeatureSkipped::try_from(skipped)?;
                    Ok(FeatureDiagnostic {
                        stage,
                        entity: skipped.entity,
                        message: skipped.message,
                    })
                })
            })
            .collect::<Result<_>>()?,
        })
    }
}

impl TryFrom<&golf_features::Skipped> for FeatureSkipped {
    type Error = ModelError;

    fn try_from(skipped: &golf_features::Skipped) -> Result<Self> {
        use golf_core::geometry::Entity;
        let entity = match skipped.entity {
            Entity::Vertex(key) => key.into(),
            Entity::Edge(key) => key.into(),
            Entity::Face(key) => key.into(),
            Entity::Body(key) => key.into(),
            Entity::Shell(key) => key.into(),
            Entity::Sheet(_)
            | Entity::Wireframe(_)
            | Entity::Curve(_)
            | Entity::Surface(_)
            | Entity::Mark(..)
            | Entity::Profile(_) => {
                return Err(ModelError::new(
                    ErrorKind::Failed,
                    "features",
                    format!(
                        "feature diagnostic names geometry rather than topology: {:?}: {}",
                        skipped.entity, skipped.error
                    ),
                ));
            }
        };
        Ok(Self {
            entity,
            message: skipped.error.to_string(),
        })
    }
}

impl From<&golf_features::HoleSection> for HoleSection {
    fn from(source: &golf_features::HoleSection) -> Self {
        use golf_features::HoleSection as S;
        let mut section = Self {
            kind: match source {
                S::Cylinder { .. } => HoleSectionKind::Cylinder,
                S::ConeTip { .. } => HoleSectionKind::ConeTip,
                S::Countersink { .. } => HoleSectionKind::Countersink,
                S::FlatBase { .. } => HoleSectionKind::FlatBase,
                S::Undercut { .. } => HoleSectionKind::Undercut,
                S::Counterbore { .. } => HoleSectionKind::Counterbore,
                S::Other { .. } => HoleSectionKind::Other,
            },
            start: source.start(),
            length: source.length(),
            faces: source.faces().into_iter().map(EntityId::from).collect(),
            diameter: None,
            min_diameter: None,
            max_diameter: None,
            depth: None,
            tip_angle_radians: None,
            half_angle_radians: None,
            fillet: None,
            base: None,
        };
        match source {
            S::Cylinder { diameter, .. } => section.diameter = Some(*diameter),
            S::ConeTip { tip_angle, .. } => section.tip_angle_radians = Some(*tip_angle),
            S::Countersink {
                half_angle,
                min_diameter,
                max_diameter,
                ..
            } => {
                section.half_angle_radians = Some(*half_angle);
                section.min_diameter = Some(*min_diameter);
                section.max_diameter = Some(*max_diameter);
            }
            S::FlatBase {
                diameter, fillet, ..
            } => {
                section.diameter = Some(*diameter);
                section.fillet = fillet
                    .as_ref()
                    .map(|faces| faces.iter().copied().map(EntityId::from).collect());
            }
            S::Undercut {
                length,
                min_diameter,
                max_diameter,
                ..
            } => {
                section.min_diameter = Some(*min_diameter);
                section.max_diameter = Some(*max_diameter);
                section.depth = Some(*length);
            }
            S::Counterbore {
                diameter,
                fillet,
                base,
                ..
            } => {
                section.diameter = Some(*diameter);
                section.fillet = fillet
                    .as_ref()
                    .map(|faces| faces.iter().copied().map(EntityId::from).collect());
                section.base = Some(base.iter().copied().map(EntityId::from).collect());
            }
            S::Other { .. } => {}
        }
        section
    }
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Entity;
    use golf_features as source;

    use super::*;

    #[test]
    fn feature_projection_preserves_sections_threads_and_skips() {
        let part = Part::cuboid(10., 10., 10., None).expect("fixture cube");
        let inner = part.part();
        let faces = inner.faces().map(|(key, _)| key).collect::<Vec<_>>();
        let edges = inner.edges().map(|(key, _)| key).collect::<Vec<_>>();
        let vertices = inner.vertices().map(|(key, _)| key).collect::<Vec<_>>();
        let f = vec![faces[3], faces[0]];
        let fillet = vec![faces[2]];
        let base = vec![faces[1]];
        let sections = vec![
            source::HoleSection::Cylinder {
                start: 0.,
                length: 1.,
                diameter: 3.25,
                faces: f.clone(),
            },
            source::HoleSection::ConeTip {
                start: 1.,
                length: 0.5,
                tip_angle: 1.23,
                faces: f.clone(),
            },
            source::HoleSection::Countersink {
                start: 1.5,
                length: 0.5,
                half_angle: 0.41,
                min_diameter: 3.25,
                max_diameter: 7.5,
                faces: f.clone(),
            },
            source::HoleSection::FlatBase {
                start: 2.,
                length: 0.,
                diameter: 3.25,
                faces: f.clone(),
                fillet: Some(fillet.clone()),
            },
            source::HoleSection::Undercut {
                start: 2.,
                length: 0.75,
                min_diameter: 3.25,
                max_diameter: 7.5,
                faces: f.clone(),
            },
            source::HoleSection::Counterbore {
                start: 2.75,
                length: 1.,
                diameter: 7.5,
                faces: f.clone(),
                fillet: Some(fillet.clone()),
                base: base.clone(),
            },
            source::HoleSection::Other {
                start: 3.75,
                length: 0.25,
                faces: f.clone(),
            },
        ];
        let mut hints = source::Hints::build(inner);
        let mut groups = source::Groups::build(inner, &hints);
        let skipped = vec![
            source::Skipped {
                entity: Entity::Face(faces[3]),
                error: source::FeatureError::NoPointInside,
            },
            source::Skipped {
                entity: Entity::Edge(edges[1]),
                error: source::FeatureError::NoOuterFold,
            },
            source::Skipped {
                entity: Entity::Face(faces[3]),
                error: source::FeatureError::Unplaced,
            },
        ];
        hints.skipped = skipped.clone();
        groups.skipped = skipped.iter().rev().cloned().collect();
        let approaches = source::Approaches {
            approaches: vec![],
            skipped: skipped.clone(),
        };
        let thread = source::Thread {
            axis: Axis::Z,
            major_diameter: 8.25,
            minor_diameter: 6.75,
            major_faces: f.clone(),
            minor_faces: base.clone(),
            flanks: [faces[5], faces[4]],
        };
        let corner = source::SharpCorner {
            vertices: vec![vertices[2], vertices[0]],
            faces: f.clone(),
            edges: vec![edges[2], edges[0]],
        };
        let raw = source::Machined {
            thin_walls: vec![],
            holes: vec![source::Hole {
                axis: Axis::Z,
                kind: source::HoleKind::Complex,
                diameter: 3.25,
                depth: 9.5,
                sections: sections.clone(),
                entry_occluded: true,
                exit_occluded: false,
            }],
            threads: vec![thread.clone()],
            pockets: vec![],
            occluded: vec![f.clone(), base.clone()],
            sharp_corners: vec![corner.clone()],
            skipped: skipped.clone(),
        };
        let projected = FeatureDetails::project(&raw, &hints, &groups, &approaches)
            .expect("topology diagnostics must convert");
        let converted = &projected.holes[0];
        assert_eq!(converted.axis, Axis::Z);
        assert_eq!(converted.kind, HoleKind::Complex);
        assert_eq!(converted.diameter, 3.25);
        assert_eq!(converted.depth, 9.5);
        assert!(converted.entry_occluded);
        assert!(!converted.exit_occluded);
        assert_eq!(
            converted.faces,
            raw.holes[0]
                .faces()
                .into_iter()
                .map(EntityId::from)
                .collect::<Vec<_>>()
        );
        let ids = |keys: &[golf_core::geometry::FaceKey]| {
            keys.iter().copied().map(EntityId::from).collect::<Vec<_>>()
        };
        let optional = [
            (
                HoleSectionKind::Cylinder,
                Some(3.25),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            (
                HoleSectionKind::ConeTip,
                None,
                None,
                None,
                None,
                Some(1.23),
                None,
                None,
                None,
            ),
            (
                HoleSectionKind::Countersink,
                None,
                Some(3.25),
                Some(7.5),
                None,
                None,
                Some(0.41),
                None,
                None,
            ),
            (
                HoleSectionKind::FlatBase,
                Some(3.25),
                None,
                None,
                None,
                None,
                None,
                Some(ids(&fillet)),
                None,
            ),
            (
                HoleSectionKind::Undercut,
                None,
                Some(3.25),
                Some(7.5),
                Some(0.75),
                None,
                None,
                None,
                None,
            ),
            (
                HoleSectionKind::Counterbore,
                Some(7.5),
                None,
                None,
                None,
                None,
                None,
                Some(ids(&fillet)),
                Some(ids(&base)),
            ),
            (
                HoleSectionKind::Other,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
        ];
        assert_eq!(converted.sections.len(), 7);
        converted
            .sections
            .iter()
            .zip(&sections)
            .zip(optional)
            .for_each(|((a, s), expected)| {
                assert_eq!(a.faces, ids(&s.faces()));
                assert_eq!((a.start, a.length), (s.start(), s.length()));
                assert_eq!(
                    (
                        a.kind,
                        a.diameter,
                        a.min_diameter,
                        a.max_diameter,
                        a.depth,
                        a.tip_angle_radians,
                        a.half_angle_radians,
                        a.fillet.clone(),
                        a.base.clone()
                    ),
                    expected
                );
            });
        [
            source::HoleSection::FlatBase {
                start: 0.,
                length: 0.,
                diameter: 3.25,
                faces: f.clone(),
                fillet: None,
            },
            source::HoleSection::Counterbore {
                start: 0.,
                length: 1.,
                diameter: 7.5,
                faces: f.clone(),
                fillet: None,
                base: vec![],
            },
        ]
        .iter()
        .for_each(|section| {
            let converted = HoleSection::from(section);
            assert_eq!(converted.fillet, None);
            assert_eq!(converted.faces, ids(&f));
        });
        assert_eq!(projected.threads.len(), 1);
        let t = &projected.threads[0];
        assert_eq!(t.axis, thread.axis);
        assert_eq!(t.major_diameter, thread.major_diameter);
        assert_eq!(t.minor_diameter, thread.minor_diameter);
        assert_eq!(t.major_faces, ids(&thread.major_faces));
        assert_eq!(t.minor_faces, ids(&thread.minor_faces));
        assert_eq!(t.flanks, ids(&thread.flanks));
        assert_eq!(
            t.faces,
            thread.faces().map(EntityId::from).collect::<Vec<_>>()
        );
        assert_eq!(projected.sharp_corners.len(), 1);
        assert_eq!(
            projected.sharp_corners[0].vertices,
            corner
                .vertices
                .iter()
                .copied()
                .map(EntityId::from)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            projected.sharp_corners[0].edges,
            corner
                .edges
                .iter()
                .copied()
                .map(EntityId::from)
                .collect::<Vec<_>>()
        );
        assert_eq!(projected.sharp_corners[0].faces, ids(&f));
        assert_eq!(
            projected
                .occluded
                .iter()
                .map(|o| o.faces.clone())
                .collect::<Vec<_>>(),
            vec![ids(&f), ids(&base)]
        );
        assert_eq!(
            projected
                .skipped
                .iter()
                .map(|s| (s.entity, s.message.clone()))
                .collect::<Vec<_>>(),
            vec![
                (faces[3].into(), skipped[0].error.to_string()),
                (edges[1].into(), skipped[1].error.to_string()),
                (faces[3].into(), skipped[2].error.to_string())
            ]
        );
        let expected_records = [
            (faces[3].into(), skipped[0].error.to_string()),
            (edges[1].into(), skipped[1].error.to_string()),
            (faces[3].into(), skipped[2].error.to_string()),
        ];
        let expected = [
            (FeatureStage::Hints, vec![0, 1, 2]),
            (FeatureStage::Groups, vec![2, 1, 0]),
            (FeatureStage::Approaches, vec![0, 1, 2]),
        ]
        .into_iter()
        .flat_map(|(stage, order)| {
            let records = &expected_records;
            order
                .into_iter()
                .map(move |i| (stage, records[i].0, records[i].1.clone()))
        })
        .collect::<Vec<_>>();
        assert_eq!(
            projected
                .preparation_skipped
                .iter()
                .map(|s| (s.stage, s.entity, s.message.clone()))
                .collect::<Vec<_>>(),
            expected
        );
    }
}
