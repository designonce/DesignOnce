/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::Part as KernelPart;
use golf_features::Approaches;
use golf_features::FeatureError;
use golf_features::Groups;
use golf_features::Hints;
pub use golf_features::HoleKind;
use golf_features::Machined;
use golf_features::Skipped;
pub use golf_features::ThreadKind;
use golf_spaces::MeshTolerance;
use golf_visibility::MeshedBody;
use golf_visibility::VisibilityError;
use serde::Deserialize;
use serde::Serialize;

use crate::Axis;
use crate::EntityId;
use crate::ErrorKind;
use crate::Hand;
use crate::ModelError;
use crate::Part;
use crate::Point3;
use crate::Result;
use crate::ThreadSide;
use crate::Vector3;

mod roles;
pub use roles::FEATURE_FORMAT_VERSION;
pub use roles::FeatureHandles;
pub use roles::FeatureRow;
use roles::Map;
type Detected = FeatureDetails<EntityId, EntityId, EntityId, EntityId, EntityId>;

/// The machined features of a part, from [`Part::features`], with handles issued by
/// that part. Equality compares measurements and issuing identities across loads.
///
/// Coverage and diagnostics describe which checks could support the findings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeatureDetails<
    F = crate::ModellingFace,
    E = crate::ModellingEdge,
    V = crate::ModellingVertex,
    T = crate::ModellingThread,
    D = crate::EntityHandle,
> {
    /// Coverage of the requested checks as a whole.
    pub status: FeatureStatus,
    /// Coverage of the occluded region check.
    pub occlusion_status: FeatureStatus,
    /// Requested visibility mesh chord tolerance, in millimetres.
    pub chord: f64,
    /// Requested visibility mesh angle tolerance, in degrees.
    pub angle: f64,
    /// Pairs of faces with material between them, further apart than 0.01 mm and nearer than
    /// 2 mm, thinnest first.
    pub thin_walls: Vec<ThinWall<F>>,
    /// The holes, ordered by axis origin.
    pub holes: Vec<Hole<F, T>>,
    /// The threads, modelled and cosmetic, in detection order.
    pub threads: Vec<Thread<F, T>>,
    /// The regions sunk into the part from a flat floor, in the order of their regions.
    pub pockets: Vec<Pocket<F>>,
    /// Chains of fillet faces joined across smooth edges, in the order of their first faces.
    pub fillets: Vec<Fillet<F>>,
    /// Bands of chamfer faces, in the order of their first faces.
    pub chamfers: Vec<Chamfer<F>>,
    /// Connected groups of fillet chains, chamfers, and joining corner or chamfer patches, in the
    /// order of their first faces.
    pub blends: Vec<Blend<F>>,
    /// Groups of neighbouring faces that no direction of approach reaches, in the order of their
    /// first faces.
    pub occluded: Vec<FeatureFaces<F>>,
    /// The inside corners that no round tool reaches.
    pub sharp_corners: Vec<SharpCorner<F, E, V>>,
    /// The faces for which the feature search itself failed, in the order it met them.
    pub skipped: Vec<FeatureSkipped<D>>,
    /// The faces and edges that the stages before the search could not judge, stage by stage in
    /// the order of [`FeatureStage`], each stage in the order it met them.
    pub preparation_skipped: Vec<FeatureDiagnostic<D>>,
    /// Preparation failures that have no single entity.
    pub stage_failures: Vec<FeatureStageFailure>,
    /// The diagnostics as text, with preparation diagnostics before feature diagnostics.
    pub skipped_messages: Vec<String>,
}

/// Two faces with the part's material between them, nearer each other than 2 mm.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThinWall<F = crate::ModellingFace> {
    /// The two faces, in detection order. No two share a vertex or belong to one thread.
    pub faces: [F; 2],
    /// The distance between [`points`](Self::points), in millimetres. The search for the nearest
    /// points stops after 200 steps, so the true thickness can be less.
    pub thickness: f64,
    /// The nearest points found, on the faces in the order of [`faces`](Self::faces).
    pub points: [Point3; 2],
}

/// A drilled or bored hole: steps of a bore about one axis, from its entry to its far end.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hole<F = crate::ModellingFace, T = crate::ModellingThread> {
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
    pub sections: Vec<HoleSection<F>>,
    /// The faces of all its sections, each once, in detection order.
    pub faces: Vec<F>,
    /// Whether a ray out of the hole along its axis, from its middle, meets another face.
    /// `None` where the ray could not be checked.
    pub entry_occluded: Option<bool>,
    /// Whether a ray into the hole along its axis, from its middle, meets a face that is not the
    /// hole's.
    /// `None` where the ray could not be checked.
    pub exit_occluded: Option<bool>,
    /// The cosmetic thread on its faces, if any, as [`FeatureDetails::threads`] lists it.
    pub thread: Option<Thread<F, T>>,
    /// The possible thread on its faces, if any, as [`Part::possible_threads`] lists it: its
    /// guesses at the hole's thread. Saved feature details leave it out.
    #[serde(skip)]
    pub possible_thread: Option<crate::PossibleThread>,
}

/// The kind of one step of a [`Hole`] along its axis, which sets the [`HoleSection`] fields that
/// are not `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HoleSection<F = crate::ModellingFace> {
    /// What the step is.
    pub kind: HoleSectionKind,
    /// The distance from the hole's entry along its axis to the step's start, in millimetres.
    pub start: f64,
    /// The step's extent along the axis, in millimetres, including the whole of a cone tip or
    /// countersink.
    pub length: f64,
    /// The step's faces. A flat base's include its fillet's faces; a counterbore's include its
    /// cylinder's, its fillet's and its base's.
    pub faces: Vec<F>,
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
    pub fillet: Option<Vec<F>>,
    /// The plane faces at the end of a counterbore.
    pub base: Option<Vec<F>>,
}

/// A thread of a part. A modelled one is helicoid faces about one axis, as golf models threads,
/// with the cylinders or cones about the axis that neighbour them; NURBS faces that are helicoids
/// with straight profiles within the tolerance of the face and its edges, as imported threads
/// often are, count as helicoid faces. Or it is two chains of cylinders about one axis, of
/// different radii, both meeting the same two other NURBS faces, its flanks. Nothing exact gives
/// the pitch of that kind, so it and what follows from it are `None`. A cosmetic one is a thread
/// the part records on a plain cylinder, read from its record.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Thread<F = crate::ModellingFace, T = crate::ModellingThread> {
    /// Modelled in the part's faces, or recorded on a plain cylinder.
    pub kind: ThreadKind,
    /// The thread's axis. For a thread of helicoid faces it starts at the end of the flanks where
    /// the diameters are least and points along the thread; for the other kind it is the larger
    /// chain's first cylinder's axis.
    pub axis: Axis,
    /// The diameter of the crests of an outside thread or the roots of an inside one, in
    /// millimetres, at the axis's origin.
    pub major_diameter: f64,
    /// The diameter of the roots of an outside thread or the crests of an inside one, in
    /// millimetres, at the axis's origin.
    pub minor_diameter: f64,
    /// The diameter at which the ridges are half a pitch long along the axis, in millimetres, at
    /// the axis's origin; `None` where the flanks are not straight in a plane through the axis.
    pub pitch_diameter: Option<f64>,
    /// The faces at the major diameter, in detection order.
    pub major_faces: Vec<F>,
    /// The faces at the minor diameter, in detection order.
    pub minor_faces: Vec<F>,
    /// The faces between the two diameters, in detection order: two for each start, more where a face
    /// is split.
    pub flanks: Vec<F>,
    /// The major faces, then the minor faces, then the flanks.
    pub faces: Vec<F>,
    /// Outside, on a shaft, or inside, in a hole: which way the faces' outward normals point from
    /// the axis.
    pub side: ThreadSide,
    /// Which way the thread turns as it advances.
    pub hand: Option<Hand>,
    /// The distance between neighbouring ridges along the axis, in millimetres.
    pub pitch: Option<f64>,
    /// The number of separate ridges that wind side by side.
    pub starts: Option<u32>,
    /// The angle between the two flanks of a ridge, in radians.
    pub flank_angle_radians: Option<f64>,
    /// How much the diameters grow for each millimetre along the axis: zero for a parallel
    /// thread.
    pub taper: f64,
    /// How far the flanks reach along the axis, in millimetres.
    pub length: f64,
    /// The standard thread it is, such as `"M6"` or `"1/2-14 NPT"`, with its starts and hand: for
    /// a modelled thread the listed thread whose form, pitch, taper and diameters agree with it,
    /// with no class; for a cosmetic one the thread it was recorded as, with its class.
    pub designation: Option<String>,
    /// The handle of a cosmetic thread, a [`ModellingThread`](crate::ModellingThread) of the
    /// part; `None` for a modelled thread.
    pub cosmetic: Option<T>,
}

/// A region sunk into the part from a flat floor.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pocket<F = crate::ModellingFace> {
    /// The index of its region among the part's regions of faces.
    pub region: usize,
    /// The region's flat faces that are floors: deepest first, then in detection order.
    pub floors: Vec<F>,
    /// The deepest floor's outward normal, out of the pocket.
    pub up: Vector3,
    /// Every face of the region.
    pub faces: Vec<F>,
}

/// A connected chain of fillet faces joined across smooth edges with the same bend.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fillet<F = crate::ModellingFace> {
    /// The faces in the chain, in detection order.
    pub faces: Vec<F>,
    /// The smallest radius among the chain's faces, in millimetres.
    pub min_radius: f64,
    /// The largest radius among the chain's faces, in millimetres.
    pub max_radius: f64,
    /// Whether the chain bends outwards (`true`) or inwards (`false`).
    pub convex: bool,
}

/// A band of chamfer faces of one slant width between two rims.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chamfer<F = crate::ModellingFace> {
    /// The faces in the band, in the order the rims were followed.
    pub faces: Vec<F>,
    /// The slant width across the band, in millimetres.
    pub width: f64,
}

/// A connected group of blend faces: fillet chains, chamfers, and joining corner or chamfer
/// patches.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Blend<F = crate::ModellingFace> {
    /// The fillet chains in the group, in key order of their first faces.
    pub fillets: Vec<Fillet<F>>,
    /// The chamfer bands in the group, in key order of their first faces.
    pub chamfers: Vec<Chamfer<F>>,
    /// Joining corner patches and fillet-end faces that are neither a fillet nor a chamfer, in
    /// key order.
    pub others: Vec<F>,
    /// Every face of the group, in key order.
    pub faces: Vec<F>,
}

/// Inside corners no round tool reaches: vertices where three concave edges between three faces
/// meet, those that share a face taken together.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SharpCorner<
    F = crate::ModellingFace,
    E = crate::ModellingEdge,
    V = crate::ModellingVertex,
> {
    /// The corner vertices, in detection order.
    pub vertices: Vec<V>,
    /// The faces that meet at them, in detection order.
    pub faces: Vec<F>,
    /// The concave edges at the vertices, in detection order.
    pub edges: Vec<E>,
}

/// A set of faces named together, such as faces next to each other that no approach reaches.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeatureFaces<F = crate::ModellingFace> {
    /// The faces, in detection order.
    pub faces: Vec<F>,
}

/// A source record that the feature search could not judge, and why.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeatureSkipped<D = crate::EntityHandle> {
    /// The source record the diagnostic names.
    pub debug_record_key: EntityId,
    /// A selection on the original definition, when the record exists.
    pub entity: Option<D>,
    /// The error, as text.
    pub message: String,
}

/// A stage that prepares a feature check, in diagnostic order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeatureStage {
    /// Selecting the product to search.
    Product,
    /// Reading single faces and edges: how the faces at each edge meet, fillets and offset faces.
    Hints,
    /// Grouping faces and edges: faces about one axis, chains of edges, and regions of faces.
    Groups,
    /// Meshing the product for visibility.
    VisibilityMesh,
    /// Finding which faces each direction of approach reaches, on a mesh of the part.
    Approaches,
}

/// A source record that a preparation stage could not judge, and why.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeatureDiagnostic<D = crate::EntityHandle> {
    /// The stage that could not judge it.
    pub stage: FeatureStage,
    /// The source record the diagnostic names.
    pub debug_record_key: EntityId,
    /// A selection on the original definition, when the record exists.
    pub entity: Option<D>,
    /// The error, as text.
    pub message: String,
}

/// How much of a feature search ran successfully.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeatureStatus {
    /// The search completed without diagnostics.
    Complete,
    /// The search completed with incomplete coverage and retains the supported findings.
    Partial,
    /// The caller turned off this check.
    Disabled,
    /// The search could not run.
    Failed,
}

/// A preparation failure that has no single entity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureStageFailure {
    /// The stage that failed.
    pub stage: FeatureStage,
    /// The reason, as text.
    pub message: String,
}

impl Part {
    /// Finds machined features of this part's product, including mesh-based occluded regions.
    ///
    /// See [`Part::features_with_occlusion`] for the mesh settings and coverage.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Part::features_with_occlusion`].
    pub fn features(&self, chord: f64, angle: f64) -> Result<FeatureDetails> {
        self.features_with_occlusion(chord, angle, true)
    }

    /// Finds machined features of this part's product.
    ///
    /// The visibility mesh uses `chord` in millimetres and `angle` in degrees.
    /// Turn off `occlusion` to skip this mesh and the occluded region check.
    /// The hole entry and exit rays still run.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where `chord` or `angle` is not positive
    ///   and finite.
    /// - [`Failed`](ErrorKind::Failed) where analysis names a record outside the source part,
    ///   or the source part cannot be read.
    pub fn features_with_occlusion(
        &self,
        chord: f64,
        angle: f64,
        occlusion: bool,
    ) -> Result<FeatureDetails> {
        self.features_with_mesh(chord, angle, occlusion, MeshedBody::new)
    }

    fn features_with_mesh(
        &self,
        chord: f64,
        angle: f64,
        occlusion: bool,
        make_mesh: impl FnOnce(&KernelPart, &MeshTolerance) -> Result<MeshedBody, VisibilityError>,
    ) -> Result<FeatureDetails> {
        if !chord.is_finite() || chord <= 0. || !angle.is_finite() || angle <= 0. {
            return Err(ModelError::invalid(
                "features",
                "chord and angle must be positive and finite",
            ));
        }
        let mut result = Detected::new(chord, angle, occlusion);
        let original = self.part();
        original
            .validate_read()
            .map_err(|error| crate::topology::failed("features", error))?;
        let product = match self.product_part_for("features") {
            Ok(product) => product.part(),
            Err(error) if matches!(error.kind, ErrorKind::Untracked | ErrorKind::Failed) => {
                result.status = FeatureStatus::Failed;
                if occlusion {
                    result.occlusion_status = FeatureStatus::Failed;
                }
                result.add_stage_failure(FeatureStage::Product, error.message);
                return self.details(&result);
            }
            Err(error) => return Err(error),
        };
        if product.faces().next().is_none() {
            return self.details(&result);
        }
        if !std::ptr::eq(original, product) {
            validate_retained_keys(original, product)?;
        }
        let hints = Hints::build(product);
        let groups = Groups::build(product, &hints);
        let mut machined = Machined::build_without_occlusion(product, &hints, &groups);
        result.add_preparation(FeatureStage::Hints, &hints.skipped);
        result.add_preparation(FeatureStage::Groups, &groups.skipped);
        if occlusion {
            let tolerance = MeshTolerance::new(chord, angle.to_radians());
            match make_mesh(product, &tolerance) {
                Ok(mesh) => result.recognize_occlusion(product, &mesh, &mut machined),
                Err(error) => {
                    result.occlusion_status = FeatureStatus::Failed;
                    result.add_stage_failure(FeatureStage::VisibilityMesh, error.to_string());
                }
            }
        }
        self.details(&result.project(&machined, &groups))
    }

    fn details(&self, detected: &Detected) -> Result<FeatureDetails> {
        let mut details = roles::Detect(self).details(detected)?;
        if details.holes.is_empty() && details.thin_walls.is_empty() {
            return Ok(details);
        }
        details.holes.sort_by(|a, b| {
            a.axis
                .origin()
                .to_array()
                .into_iter()
                .zip(b.axis.origin().to_array())
                .map(|(x, y)| x.total_cmp(&y))
                .find(|order| !order.is_eq())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        details
            .thin_walls
            .sort_by(|a, b| a.thickness.total_cmp(&b.thickness));
        let possible = self.possible_threads()?;
        for hole in &mut details.holes {
            hole.possible_thread = possible
                .iter()
                .find(|thread| thread.faces().iter().any(|face| hole.faces.contains(face)))
                .cloned();
        }
        Ok(details)
    }
}

fn validate_retained_keys(source: &KernelPart, product: &KernelPart) -> Result<()> {
    product
        .faces()
        .map(|(key, _)| source.face(key).map(drop))
        .chain(product.edges().map(|(key, _)| source.edge(key).map(drop)))
        .chain(
            product
                .vertices()
                .map(|(key, _)| source.vertex(key).map(drop)),
        )
        .chain(product.shells().map(|(key, _)| source.shell(key).map(drop)))
        .chain(product.bodies().map(|(key, _)| source.body(key).map(drop)))
        .chain(product.sheets().map(|(key, _)| source.sheet(key).map(drop)))
        .collect::<std::result::Result<(), _>>()
        .map_err(|error| crate::topology::failed("features", error))
}

impl Detected {
    fn new(chord: f64, angle: f64, occlusion: bool) -> Self {
        Self {
            status: FeatureStatus::Complete,
            occlusion_status: if occlusion {
                FeatureStatus::Complete
            } else {
                FeatureStatus::Disabled
            },
            chord,
            angle,
            thin_walls: Vec::new(),
            holes: Vec::new(),
            threads: Vec::new(),
            pockets: Vec::new(),
            fillets: Vec::new(),
            chamfers: Vec::new(),
            blends: Vec::new(),
            occluded: Vec::new(),
            sharp_corners: Vec::new(),
            skipped: Vec::new(),
            preparation_skipped: Vec::new(),
            stage_failures: Vec::new(),
            skipped_messages: Vec::new(),
        }
    }

    fn add_stage_failure(&mut self, stage: FeatureStage, message: String) {
        self.skipped_messages.push(format!("{stage:?}: {message}"));
        self.stage_failures
            .push(FeatureStageFailure { stage, message });
    }

    fn add_preparation<'a>(
        &mut self,
        stage: FeatureStage,
        skipped: impl IntoIterator<Item = &'a Skipped>,
    ) {
        for record in skipped {
            let skipped = FeatureSkipped::from(record);
            self.skipped_messages
                .push(format!("{:?}: {}", record.entity, record.error));
            self.preparation_skipped.push(FeatureDiagnostic {
                stage,
                debug_record_key: skipped.debug_record_key,
                entity: None,
                message: skipped.message,
            });
        }
    }

    fn recognize_occlusion(
        &mut self,
        product: &KernelPart,
        mesh: &MeshedBody,
        machined: &mut Machined,
    ) {
        for (face, error) in mesh.failed() {
            let entity = EntityId::from(*face);
            let message = error.to_string();
            self.skipped_messages.push(format!(
                "{:?}: {message}",
                golf_core::geometry::Entity::Face(*face)
            ));
            self.preparation_skipped.push(FeatureDiagnostic {
                stage: FeatureStage::VisibilityMesh,
                debug_record_key: entity,
                entity: None,
                message,
            });
        }
        if mesh.triangles().next().is_none() {
            self.occlusion_status = FeatureStatus::Failed;
            self.add_stage_failure(
                FeatureStage::VisibilityMesh,
                "the visibility mesh has no triangles".to_owned(),
            );
            return;
        }
        let approaches = Approaches::build(product, mesh);
        self.search_occlusion(product, &approaches, machined)
    }

    fn search_occlusion(
        &mut self,
        product: &KernelPart,
        approaches: &Approaches,
        machined: &mut Machined,
    ) {
        let skipped = approaches.skipped.iter().filter(|skipped| {
            !matches!(
                skipped.error,
                FeatureError::Visibility(VisibilityError::Mesh(_))
            )
        });
        self.add_preparation(FeatureStage::Approaches, skipped);
        for (direction, error) in &approaches.failed_directions {
            self.add_stage_failure(
                FeatureStage::Approaches,
                format!("could not check visibility from {direction:?}: {error}"),
            );
        }
        if approaches.approaches.is_empty() || !approaches.directions_complete() {
            self.occlusion_status = FeatureStatus::Failed;
            if approaches.approaches.is_empty() && approaches.failed_directions.is_empty() {
                self.add_stage_failure(
                    FeatureStage::Approaches,
                    "the product has no readable plane or cylinder approach directions".to_owned(),
                );
            }
            return;
        }
        let every_face_grouped = machined.find_occluded(product, approaches);
        if !approaches.skipped.is_empty() || !every_face_grouped {
            self.occlusion_status = FeatureStatus::Partial;
        }
    }

    fn project(mut self, source: &Machined, groups: &Groups) -> Self {
        self.skipped = source.skipped.iter().map(FeatureSkipped::from).collect();
        self.skipped_messages.extend(
            source
                .skipped
                .iter()
                .map(|skipped| format!("{:?}: {}", skipped.entity, skipped.error)),
        );
        if !self.skipped_messages.is_empty() {
            self.status = FeatureStatus::Partial;
        }
        let threads: Vec<Thread<EntityId, EntityId>> = source
            .threads
            .iter()
            .map(|thread| Thread {
                kind: thread.kind,
                axis: thread.axis,
                major_diameter: thread.major_diameter,
                minor_diameter: thread.minor_diameter,
                pitch_diameter: thread.pitch_diameter,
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
                flanks: thread.flanks.iter().copied().map(EntityId::from).collect(),
                faces: thread.faces().map(EntityId::from).collect(),
                side: thread.side,
                hand: thread.hand,
                pitch: thread.pitch,
                starts: thread.starts,
                flank_angle_radians: thread.flank_angle,
                taper: thread.taper,
                length: thread.length,
                designation: thread.designation.map(|d| d.to_string()),
                cosmetic: thread
                    .record
                    .map(|key| EntityId::from(golf_core::part::Entity::Thread(key))),
            })
            .collect();
        let fillets: Vec<Fillet<EntityId>> = source
            .fillets
            .iter()
            .map(|fillet| Fillet {
                faces: fillet.faces.iter().copied().map(EntityId::from).collect(),
                min_radius: fillet.min_radius,
                max_radius: fillet.max_radius,
                convex: fillet.bend == crate::Curvature::Convex,
            })
            .collect();
        let chamfers: Vec<Chamfer<EntityId>> = source
            .chamfers
            .iter()
            .map(|chamfer| Chamfer {
                faces: chamfer
                    .faces
                    .iter()
                    .map(|face| EntityId::from(face.face))
                    .collect(),
                width: chamfer.width,
            })
            .collect();
        let blends: Vec<Blend<EntityId>> = source
            .blends
            .iter()
            .map(|blend| Blend {
                fillets: blend.fillets.iter().map(|&i| fillets[i].clone()).collect(),
                chamfers: blend
                    .chamfers
                    .iter()
                    .map(|&i| chamfers[i].clone())
                    .collect(),
                others: blend.others.iter().copied().map(EntityId::from).collect(),
                faces: blend.faces.iter().copied().map(EntityId::from).collect(),
            })
            .collect();
        Self {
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
                    thread: hole.thread.and_then(|i| threads.get(i).cloned()),
                    possible_thread: None,
                })
                .collect(),
            threads,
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
            fillets,
            chamfers,
            blends,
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
            ..self
        }
    }
}

impl From<&golf_features::Skipped> for FeatureSkipped<EntityId> {
    fn from(skipped: &golf_features::Skipped) -> Self {
        Self {
            debug_record_key: skipped.entity.into(),
            entity: None,
            message: skipped.error.to_string(),
        }
    }
}

impl From<&golf_features::HoleSection> for HoleSection<EntityId> {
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
    use core::f64::consts::PI;

    use golf_core::geometry::Entity;
    use golf_features as source;

    use super::*;

    #[test]
    fn disabled_occlusion_skips_meshing_and_retains_hole_rays() -> Result<()> {
        let mut block = Part::cuboid(10., 10., 10., None)?;
        let top = crate::Location::translation(0., 0., 5.)?;
        block.counter_bore_hole(&[top], 1., 2., 1., None)?;

        let full = block.features(0.1, 15.)?;
        assert_eq!(full.holes.len(), 1);
        let disabled = block.features_with_mesh(0.1, 15., false, |_, _| {
            panic!("disabled occlusion must skip meshing")
        })?;
        assert_eq!(disabled.status, FeatureStatus::Complete);
        assert_eq!(disabled.occlusion_status, FeatureStatus::Disabled);
        assert_eq!(disabled.holes, full.holes);
        assert!(disabled.occluded.is_empty());
        assert!(disabled.skipped_messages.is_empty());
        assert_eq!((disabled.chord, disabled.angle), (0.1, 15.));
        Ok(())
    }

    #[test]
    fn mesh_failure_retains_independent_findings() -> Result<()> {
        use golf_core::mesh::MeshError;

        let mut block = Part::cuboid(10., 10., 10., None)?;
        let top = crate::Location::translation(0., 0., 5.)?;
        block.counter_bore_hole(&[top], 1., 2., 1., None)?;
        let geometry = block.features_with_occlusion(0.1, 15., false)?;
        let found = block.features_with_mesh(0.1, 15., true, |_, _| {
            Err(VisibilityError::Mesh(MeshError::PointLimit))
        })?;
        assert_eq!(found.status, FeatureStatus::Partial);
        assert_eq!(found.occlusion_status, FeatureStatus::Failed);
        assert_eq!(found.holes, geometry.holes);
        assert_eq!(found.holes.len(), 1);
        assert!(found.occluded.is_empty());
        assert_eq!(
            found.stage_failures,
            [FeatureStageFailure {
                stage: FeatureStage::VisibilityMesh,
                message: MeshError::PointLimit.to_string(),
            }]
        );
        for face in &found.holes[0].faces {
            assert_eq!(face.resolve(&block)?.len(), 1);
        }
        let (encoded, handles) = found.pack()?;
        let restored = FeatureDetails::unpack(&encoded, &handles)?;
        // Saved details leave out the holes' possible threads.
        let mut saved = found.clone();
        for hole in &mut saved.holes {
            hole.possible_thread = None;
        }
        assert_eq!(restored, saved);

        let healthy = Part::cuboid(10., 10., 10., None)?.features(0.1, 15.)?;
        assert_eq!(healthy.status, FeatureStatus::Complete);
        assert_eq!(healthy.occlusion_status, FeatureStatus::Complete);
        assert!(healthy.holes.is_empty());
        Ok(())
    }

    #[test]
    fn a_missing_mesh_face_preserves_a_separate_occluded_region() -> Result<()> {
        use golf_core::mesh::MeshError;
        use golf_core::mesh::UvSource;

        let mut block = Part::cuboid(10., 10., 10., None)?;
        block.cut(&Part::cuboid(4., 4., 4., None)?)?;
        let at = crate::Location::translation(20., 0., 0.)?;
        let bystander = Part::cuboid(4., 4., 4., Some(&at))?;
        let combined = Part::union(&[&block, &bystander])?;
        let part = combined.part();
        let [block, bystander]: [_; 2] = part
            .bodies()
            .map(|(_, body)| body)
            .collect::<Vec<_>>()
            .try_into()
            .expect("two bodies");
        let [void] = block.voids[..] else {
            panic!("the block has a sealed cavity");
        };
        let mut cavity = part
            .shell(void)
            .expect("the cavity shell")
            .face_keys()
            .map(EntityId::from)
            .collect::<Vec<_>>();
        cavity.sort();
        let missing = part
            .shell(bystander.bounding)
            .expect("the separate box shell")
            .face_keys()
            .next()
            .expect("the box has faces");
        let missing_error = MeshError::Omitted { face: missing };
        for reported_by_mesher in [false, true] {
            let found = combined.features_with_mesh(0.1, 15., true, |part, tolerance| {
                let owners = part
                    .owners()
                    .map(|owner| golf_core::mesh::mesh(part, owner, tolerance, UvSource::Pcurve));
                let mut mesh = golf_core::mesh::join_owners(owners, tolerance)?;
                mesh.mesh
                    .triangles
                    .retain(|triangle| triangle.face != missing);
                if reported_by_mesher {
                    mesh.failed.push((missing, missing_error.clone()));
                }
                MeshedBody::from_mesh(part, mesh, tolerance)
            })?;
            assert_eq!(found.status, FeatureStatus::Partial);
            assert_eq!(found.occlusion_status, FeatureStatus::Partial);
            let (stage, message) = if reported_by_mesher {
                (FeatureStage::VisibilityMesh, missing_error.to_string())
            } else {
                (
                    FeatureStage::Approaches,
                    FeatureError::NoVisibilityTriangles.to_string(),
                )
            };
            assert_eq!(
                found.preparation_skipped,
                [FeatureDiagnostic {
                    stage,
                    debug_record_key: missing.into(),
                    entity: combined.debug_entity_by_record_key(missing.into()),

                    message
                }]
            );
            assert_eq!(
                found.occluded,
                [FeatureFaces {
                    faces: cavity
                        .iter()
                        .map(|id| combined.debug_face_by_record_key(id))
                        .collect::<Result<_>>()?
                }]
            );
        }
        Ok(())
    }

    #[test]
    fn an_indeterminate_hole_ray_reports_partial_with_or_without_region_occlusion() -> Result<()> {
        let mut block = Part::cuboid(10., 10., 10., None)?;
        let top = crate::Location::translation(0., 0., 5.)?;
        block.counter_bore_hole(&[top], 1., 2., 1., None)?;
        let baseline = block.features_with_occlusion(0.1, 15., false)?;
        let [baseline] = baseline.holes.as_slice() else {
            panic!("one counterbore");
        };
        // Each cover has an edge at x=0 where all three parallel bore rays meet it.
        let cover = |z| {
            let at = crate::Location::translation(5., 0., z)?;
            Part::cuboid(10., 10., 1., Some(&at))
        };
        let block = Part::union(&[&block, &cover(10.)?, &cover(-10.)?])?;
        for occlusion in [false, true] {
            let found = block.features_with_occlusion(0.1, 15., occlusion)?;
            assert_eq!(found.status, FeatureStatus::Partial);
            assert_eq!(
                found.occlusion_status,
                if occlusion {
                    FeatureStatus::Complete
                } else {
                    FeatureStatus::Disabled
                }
            );
            let [bore] = found.holes.as_slice() else {
                panic!("one counterbore must survive");
            };
            assert_eq!(bore.axis, baseline.axis);
            assert_eq!(bore.kind, baseline.kind);
            assert_eq!(bore.diameter, baseline.diameter);
            assert_eq!(bore.depth, baseline.depth);
            assert_eq!((bore.entry_occluded, bore.exit_occluded), (None, None));
            assert_eq!(found.skipped.len(), 2);
            for skip in &found.skipped {
                assert!(
                    bore.faces
                        .iter()
                        .any(|face| face.debug_record_key() == skip.debug_record_key)
                );
                assert!(
                    skip.message
                        .contains("remained indeterminate at every offset")
                );
            }
        }
        Ok(())
    }

    #[test]
    fn a_diagnostic_preserves_source_record_kinds_beyond_feature_topology() -> Result<()> {
        let part = Part::cuboid(10., 10., 10., None)?;
        let inner = part.part();
        let hints = Hints::build(inner);
        let groups = Groups::build(inner, &hints);
        let mut machined = Machined::build_without_occlusion(inner, &hints, &groups);
        let key = inner.surfaces().next().expect("the box has surfaces").0;
        let diagnostic = Skipped {
            entity: Entity::Surface(key),
            error: FeatureError::NoHoleRayGeometry,
        };
        machined.skipped.push(diagnostic.clone());
        let mut found = Detected::new(0.1, 15., false);
        found.add_preparation(FeatureStage::Hints, [&diagnostic]);
        let found = found.project(&machined, &groups);
        assert_eq!(found.status, FeatureStatus::Partial);
        assert_eq!(
            found.preparation_skipped[0].debug_record_key,
            diagnostic.entity.into()
        );
        assert_eq!(found.skipped[0].debug_record_key, diagnostic.entity.into());
        Ok(())
    }

    #[test]
    fn a_missing_approach_withholds_occlusion_claims() -> Result<()> {
        let mut block = Part::cuboid(10., 10., 10., None)?;
        block.cut(&Part::cuboid(4., 4., 4., None)?)?;
        let part = block.part();
        let hints = Hints::build(part);
        let groups = Groups::build(part, &hints);
        let mut machined = Machined::build_without_occlusion(part, &hints, &groups);
        let mesh = MeshedBody::new(part, &MeshTolerance::new(0.1, 15_f64.to_radians()))
            .expect("the block meshes");
        let mut approaches = Approaches::build(part, &mesh);
        let full = Machined::build(part, &hints, &groups, &approaches);
        assert_eq!(full.occluded.len(), 1);
        assert_eq!(full.occluded[0].len(), 6);

        let missing = approaches.approaches.remove(0).direction;
        approaches
            .failed_directions
            .push((missing, VisibilityError::Direction(missing)));
        let mut found = Detected::new(0.1, 15., true);
        found.search_occlusion(part, &approaches, &mut machined);
        let found = found.project(&machined, &groups);
        assert_eq!(found.status, FeatureStatus::Partial);
        assert_eq!(found.occlusion_status, FeatureStatus::Failed);
        assert_eq!(found.stage_failures.len(), 1);
        assert_eq!(found.stage_failures[0].stage, FeatureStage::Approaches);
        assert!(found.occluded.is_empty());

        approaches.approaches.clear();
        let mut found = Detected::new(0.1, 15., true);
        found.search_occlusion(part, &approaches, &mut machined);
        let found = found.project(&machined, &groups);
        assert_eq!(found.status, FeatureStatus::Partial);
        assert_eq!(found.occlusion_status, FeatureStatus::Failed);
        assert!(found.occluded.is_empty());
        Ok(())
    }

    #[test]
    fn a_failed_product_selection_is_recorded_without_searching_the_full_part() -> Result<()> {
        let cube = Part::cuboid(2., 2., 2., None)?;
        let ends = cube
            .faces()
            .filter_by(&cube, &crate::Filter::Parallel(Axis::Z))?;
        let mut part = crate::ModellingSheet::from_faces(&cube, &ends)?;
        let lost = part.part().sheets().next().expect("each end is a sheet").0;
        part.set_product(&[], &part.sheets(), &[])?;
        part.edit_session("forget", &[], |operation| {
            operation.record_unresolved(Entity::Sheet(lost))?;
            let mut batch = operation.batch()?;
            batch.set_colour(None)?;
            batch.materialize()?;
            Ok(())
        })?;
        let product_error = part
            .product_part()
            .expect_err("a selected sheet has unknown successors");
        let result = part.features_with_mesh(0.1, 15., true, |_, _| {
            panic!("product preparation failed before visibility")
        })?;
        assert_eq!(result.status, FeatureStatus::Failed);
        assert_eq!(result.occlusion_status, FeatureStatus::Failed);
        assert_eq!(
            result.stage_failures,
            [FeatureStageFailure {
                stage: FeatureStage::Product,
                message: product_error.message,
            }]
        );
        assert!(result.holes.is_empty());
        assert!(result.thin_walls.is_empty());
        assert_eq!(part.num_faces(), 2);
        Ok(())
    }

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
            failed_directions: vec![],
        };
        let thread = source::Thread {
            kind: ThreadKind::Modelled,
            axis: Axis::new(Point3::new(1., 2., 3.), Vector3::new(2., 3., 4.))
                .expect("the thread direction is nonzero"),
            major_diameter: 8.25,
            minor_diameter: 6.75,
            pitch_diameter: Some(7.5),
            major_faces: f.clone(),
            minor_faces: base.clone(),
            flanks: vec![faces[5], faces[4]],
            side: ThreadSide::External,
            hand: Some(Hand::Left),
            pitch: Some(1.5),
            starts: Some(2),
            flank_angle: Some(PI / 3.),
            taper: 0.,
            length: 12.,
            designation: Some(
                golf_threads::Designation::parse("M16xPh3P1.5-LH").expect("a listed thread"),
            ),
            record: None,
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
                entry_occluded: Some(true),
                exit_occluded: Some(false),
                thread: Some(0),
            }],
            threads: vec![thread.clone()],
            pockets: vec![],
            fillets: vec![],
            chamfers: vec![],
            blends: vec![],
            occluded: vec![f.clone(), base.clone()],
            sharp_corners: vec![corner.clone()],
            skipped: skipped.clone(),
        };
        let mut result = Detected::new(0.1, 15., true);
        result.add_preparation(FeatureStage::Hints, &hints.skipped);
        result.add_preparation(FeatureStage::Groups, &groups.skipped);
        result.add_preparation(FeatureStage::Approaches, &approaches.skipped);
        let projected = result.project(&raw, &groups);
        assert_eq!(projected.status, FeatureStatus::Partial);
        let encoded = bitcode::serialize(&projected).expect("feature details can be saved");
        let restored: Detected =
            bitcode::deserialize(&encoded).expect("feature details can be restored");
        assert_eq!(
            bitcode::serialize(&restored).expect("feature bytes"),
            encoded
        );
        let converted = &projected.holes[0];
        assert_eq!(converted.axis, Axis::Z);
        assert_eq!(converted.kind, HoleKind::Complex);
        assert_eq!(converted.diameter, 3.25);
        assert_eq!(
            bitcode::serialize(&converted.thread).expect("feature bytes"),
            bitcode::serialize(&projected.threads.first()).expect("feature bytes")
        );
        assert_eq!(converted.depth, 9.5);
        assert_eq!(converted.entry_occluded, Some(true));
        assert_eq!(converted.exit_occluded, Some(false));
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
        assert_eq!(t.kind, thread.kind);
        assert_eq!(t.axis, thread.axis);
        assert_eq!(t.major_diameter, thread.major_diameter);
        assert_eq!(t.minor_diameter, thread.minor_diameter);
        assert_eq!(t.major_faces, ids(&thread.major_faces));
        assert_eq!(t.minor_faces, ids(&thread.minor_faces));
        assert_eq!(t.flanks, ids(&thread.flanks));
        assert_eq!(
            (
                t.pitch_diameter,
                t.side,
                t.hand,
                t.pitch,
                t.starts,
                t.flank_angle_radians,
                t.taper,
                t.length,
                t.designation.as_deref()
            ),
            (
                Some(7.5),
                ThreadSide::External,
                Some(Hand::Left),
                Some(1.5),
                Some(2),
                Some(PI / 3.),
                0.,
                12.,
                Some("M16xPh3P1.5-LH")
            )
        );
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
                .map(|s| (s.debug_record_key, s.message.clone()))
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
                .map(|s| (s.stage, s.debug_record_key, s.message.clone()))
                .collect::<Vec<_>>(),
            expected
        );
    }
}
