/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Features of a part found from its faces and edges: hints about single edges and faces, groups
//! of faces and edges, and what a machine would cut, a mould would form or a brake would fold.
//!
//! Each finder reads a [`Part`](golf_core::part::Part) and builds on the ones before it:
//!
//! - [`Hints`]: how faces meet at each edge ([`Join`]), fillet faces and offset pairs.
//! - [`Groups`], from the hints: coaxial faces, smooth components, edge chains, offset groups,
//!   [`Regions`], and wall and draft loops.
//! - [`Approaches`]: the directions the part can be seen from, on a
//!   [`MeshedBody`](golf_visibility::MeshedBody) of it.
//! - [`Machined`]: holes, threads, pockets, sharp inside corners, thin walls and faces no
//!   approach sees.
//! - [`Molded`]: mould pull directions and their drafts, and undercuts.
//! - [`Hull`]: which faces and edges lie on the part's convex hull.
//! - [`SheetMetal`]: the stock, bends and flanges of a folded sheet; [`FlatPattern`] lays it
//!   flat, and [`Folding`] finds an order to fold it in with given [`Tooling`].
//! - [`AssemblyFeatures`]: contacts, overlaps and coaxial holes between placed parts.
//!
//! Lengths are in millimetres and angles in radians. A face or edge that cannot be judged does
//! not fail a finder: it is listed with its [`FeatureError`] in a [`Skipped`], and left out of the
//! features that needed it. Features are found from the faces' geometry alone, not from how the
//! part was modelled.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use golf_core::geometry::AccessError;
use golf_core::geometry::DomainError;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceError;
use golf_core::geometry::RelationError;
use golf_core::geometry::SpaceCurveError;

mod approach;
mod assembly;
mod blends;
mod chains;
mod classes;
mod coaxial;
mod components;
mod corners;
mod fillets;
mod flat;
mod fold;
mod groups;
mod hints;
mod holes;
mod hull;
mod joins;
mod machined;
mod molded;
mod offsets;
mod pockets;
mod regions;
mod sheet;
mod smooth;
mod thin;
mod threads;
mod walls;

pub use approach::Approach;
pub use approach::Approaches;
pub use approach::DIRECTION_TOLERANCE;
pub use approach::SEEN_TOLERANCE;
pub use assembly::AssemblyFeatures;
pub use assembly::AssemblyOptions;
pub use assembly::AssemblyPart;
pub use assembly::CoaxialHoles;
pub use assembly::Contact;
pub use assembly::Instance;
pub use assembly::PartOverlap;
pub use assembly::PlacedHole;
pub use assembly::SkippedPair;
pub use blends::Blend;
pub use chains::EdgeChain;
pub use classes::Chamfer;
pub use classes::ChamferFace;
pub use classes::RegionClass;
pub use coaxial::AXIS_TOLERANCE;
pub use coaxial::CoaxialGroup;
pub use corners::SharpCorner;
pub use fillets::Fillet;
pub use flat::CURVE_PIECES;
pub use flat::FLAT_TOLERANCE;
pub use flat::FlatClash;
pub use flat::FlatPart;
pub use flat::FlatPattern;
pub use flat::FlatSkipped;
pub use flat::Fold;
pub use fold::BendClearance;
pub use fold::Blockage;
pub use fold::Die;
pub use fold::DieOpening;
pub use fold::FoldOrder;
pub use fold::FolderTooling;
pub use fold::Folding;
pub use fold::HEM_ANGLE;
pub use fold::Hand;
pub use fold::MAX_DIE_HALF_ANGLE;
pub use fold::Machine;
pub use fold::MadeBend;
pub use fold::PREBEND_ANGLE;
pub use fold::Piece;
pub use fold::Platens;
pub use fold::PressBrakeTooling;
pub use fold::Punch;
pub use fold::PunchProfile;
pub use fold::STROKE_STEP;
pub use fold::Setup;
pub use fold::Side;
pub use fold::Span;
pub use fold::StuckBend;
pub use fold::Tool;
pub use fold::ToolBox;
pub use fold::ToolWidth;
pub use fold::Tooling;
pub use golf_ops::blends::FilletChain;
pub use golf_ops::blends::FilletKind;
pub use golf_ops::blends::SMOOTH_ANGLE;
pub use groups::Groups;
pub use hints::Hints;
pub use holes::Hole;
pub use holes::HoleKind;
pub use holes::HoleSection;
pub use hull::Hull;
pub use hull::OnHull;
pub use joins::Join;
pub use machined::Machined;
pub use molded::Draft;
pub use molded::DraftedFace;
pub use molded::MIN_DRAFT_ANGLE;
pub use molded::MoldUndercut;
pub use molded::Molded;
pub use molded::PARTIAL_OCCLUSION;
pub use offsets::OFFSET_TOLERANCE;
pub use offsets::OffsetGroup;
pub use offsets::OffsetNormals;
pub use offsets::OffsetPair;
pub use offsets::SEPARATION_TOLERANCE;
pub use pockets::Pocket;
pub use regions::FLAT_BEND;
pub use regions::Region;
pub use regions::RegionLink;
pub use regions::Regions;
pub use sheet::Bend;
pub use sheet::BendSegment;
pub use sheet::Flange;
pub use sheet::SAME_FOLD;
pub use sheet::SheetMetal;
pub use sheet::SheetOptions;
pub use sheet::Stock;
pub use sheet::StockConfidence;
pub use smooth::SmoothComponent;
pub use thin::THIN_WALL;
pub use thin::ThinWall;
pub use threads::Thread;
pub use threads::ThreadKind;
pub use threads::modelled_threads;
pub use walls::DRAFT_TOLERANCE;
pub use walls::WALL_TOLERANCE;
pub use walls::WallEdge;
pub use walls::WallFace;
pub use walls::WallLoop;

/// The angular tolerance, in radians, an edge's shape and axis are recognised with.
const EDGE_ANGLE: f64 = 1e-9;

/// The least radius, in mm, of a circle an edge's shape and axis are recognised as.
const EDGE_RADIUS: f64 = 1e-6;

/// Why a face, edge or other piece of a part could not be judged while its features were found.
///
/// Most finders do not fail as a whole: they record the piece with this error in a
/// [`Skipped`] or [`FlatSkipped`] and go on.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum FeatureError {
    /// A face, edge or vertex could not be read from the part: see [`AccessError`].
    #[error(transparent)]
    Access(#[from] AccessError),
    /// A face's domain could not be found or queried: see [`DomainError`].
    #[error(transparent)]
    Domain(#[from] DomainError),
    /// An edge's curve could not be evaluated: see [`SpaceCurveError`].
    #[error(transparent)]
    SpaceCurve(#[from] SpaceCurveError),
    /// A face's surface could not be evaluated: see [`FaceError`].
    #[error(transparent)]
    Face(#[from] FaceError),
    /// How two faces or an edge and a face meet could not be found: see [`RelationError`].
    #[error(transparent)]
    Relation(#[from] RelationError),
    /// Finding which directions can reach a face failed: see
    /// [`VisibilityError`](golf_visibility::VisibilityError).
    #[error(transparent)]
    Visibility(#[from] golf_visibility::VisibilityError),
    /// A face has no geometry suitable for the hole entry and exit rays.
    #[error("the face cannot be checked for crossings by hole rays")]
    NoHoleRayGeometry,
    /// No ray from the bore along this direction could be counted.
    #[error("the hole ray along {0:?} remained indeterminate at every offset")]
    IndeterminateHoleRay(golf_spaces::Vector3),
    /// A face has no triangles for a visibility check.
    #[error("the visibility mesh has no triangles for this face")]
    NoVisibilityTriangles,
    /// The part could not be meshed: see [`MeshError`](golf_core::mesh::MeshError).
    #[error(transparent)]
    Mesh(#[from] golf_core::mesh::MeshError),
    /// A face's facets could not be made: see [`FacetError`](golf_facets::FacetError).
    #[error(transparent)]
    Facet(#[from] golf_facets::FacetError),
    /// A clearance query between meshes failed: see
    /// [`ClearanceError`](golf_clearance::ClearanceError).
    #[error(transparent)]
    Clearance(#[from] golf_clearance::ClearanceError),
    /// A geometry query failed: see [`GeometryError`](golf_core::geometry::GeometryError).
    #[error(transparent)]
    Geometry(#[from] golf_core::geometry::GeometryError),
    /// A tolerance is not finite and positive: see
    /// [`ToleranceError`](golf_spaces::ToleranceError).
    #[error(transparent)]
    Tolerance(#[from] golf_spaces::ToleranceError),
    /// A flat region could not be built or combined: see
    /// [`SketchError`](golf_sketch::SketchError).
    #[error(transparent)]
    Sketch(#[from] golf_sketch::SketchError),
    /// An [`Instance`] names a part index that the assembly's parts do not have.
    #[error("instance {instance} is of part {part}, which there is not")]
    NoPart {
        /// The index of the instance.
        instance: usize,
        /// The part index it names.
        part: usize,
    },
    /// A face on a side of the sheet is in no [`Flange`] or [`Bend`].
    #[error("the face is on a side of the sheet but in no flange or bend")]
    Unplaced,
    /// A sharp fold has no edge or round face across the sheet's thickness from it, so it gives
    /// no [`Bend`].
    #[error("no edge or round lies across the sheet from the sharp fold")]
    NoOuterFold,
    /// The sheet has no stock, so its thickness is unknown and a [`FlatPattern`] cannot be built.
    #[error("the sheet has no stock")]
    NoStock,
    /// No flange's first face is a plane with a bounding box on each of its sides, so a
    /// [`FlatPattern`] has no flange to lay the others onto.
    #[error("no flange is flat")]
    NoFlatFlange,
    /// A bend meets a number of flanges other than two, so a [`FlatPattern`] cannot unfold it.
    #[error("the bend runs into {count} flanges, not two")]
    NotTwoFlanges {
        /// How many flanges the bend meets.
        count: usize,
    },
    /// A bend joins two flanges that other bends of the [`FlatPattern`] already join, so the
    /// flanges form a loop and the bend is not unfolded.
    #[error("the bend joins two flanges the fold tree already joins")]
    ClosesLoop,
    /// A flange a bend joins is not on a plane, so the bend cannot be unfolded.
    #[error("a flange the bend joins has no plane frame")]
    NoFlangeFrame,
    /// No chain of unfolded bends reaches a flange from the [`FlatPattern`]'s root flange, so the
    /// flange has no place in the pattern.
    #[error("no fold of the tree reaches the flange")]
    Unreached,
    /// A face has no point inside its boundary, so which side of an edge it lies on is unknown.
    #[error("the face has no point inside it")]
    NoPointInside,
    /// Turning one flange by the bend's angle does not give the other flange's direction, so the
    /// bend cannot be unfolded.
    #[error("the bend's angle does not turn one flange onto the other")]
    FoldMismatch,
    /// A face's neighbours and the faces across the sheet from it put it on both sides of the
    /// sheet.
    #[error("the face's neighbours and partners across the sheet put it on both sides")]
    BothSides,
}

impl From<golf_ops::blends::BlendError> for FeatureError {
    fn from(error: golf_ops::blends::BlendError) -> Self {
        match error {
            golf_ops::blends::BlendError::Access(error) => Self::Access(error),
            golf_ops::blends::BlendError::Domain(error) => Self::Domain(error),
            golf_ops::blends::BlendError::SpaceCurve(error) => Self::SpaceCurve(error),
            golf_ops::blends::BlendError::Face(error) => Self::Face(error),
            golf_ops::blends::BlendError::Relation(error) => Self::Relation(error),
            golf_ops::blends::BlendError::Tolerance(error) => Self::Tolerance(error),
        }
    }
}

/// What a face was judged to be, if anything, or why it could not be judged, with the face.
type Judged<T> = Result<Option<T>, (golf_core::geometry::FaceKey, FeatureError)>;

/// Each face's neighbours across its edges, once a face; a face whose neighbours cannot be had is
/// in `skipped` instead.
fn neighbors_of(
    part: &golf_core::part::Part,
    faces: impl IntoIterator<Item = golf_core::geometry::FaceKey>,
    skipped: &mut Vec<Skipped>,
) -> std::collections::BTreeMap<golf_core::geometry::FaceKey, Vec<golf_core::geometry::FaceKey>> {
    let mut found = std::collections::BTreeMap::new();
    for face in faces {
        if found.contains_key(&face) {
            continue;
        }
        match part.face(face).and_then(|view| view.neighbors()) {
            Ok(next) => {
                found.insert(face, next);
            }
            Err(error) => {
                let entity = Entity::Face(face);
                if !skipped.iter().any(|s| s.entity == entity) {
                    skipped.push(Skipped {
                        entity,
                        error: error.into(),
                    });
                }
            }
        }
    }
    found
}

/// The faces grouped where they neighbour one another, each group in key order, the groups in the
/// order of their first faces; a face whose neighbours cannot be had is in `skipped` too.
fn neighbor_components(
    part: &golf_core::part::Part,
    faces: impl IntoIterator<Item = golf_core::geometry::FaceKey>,
    skipped: &mut Vec<Skipped>,
) -> Vec<Vec<golf_core::geometry::FaceKey>> {
    let faces = faces.into_iter().collect::<Vec<_>>();
    let neighbors = neighbors_of(part, faces.iter().copied(), skipped);
    let links = neighbors
        .iter()
        .flat_map(|(&a, next)| next.iter().map(move |&b| (a, b)))
        .collect::<Vec<_>>();
    components::components(faces, links)
}

/// A face or edge that could not be judged, and why. It is in no hint or group that needed the
/// judgement.
#[derive(Clone, Debug, PartialEq)]
pub struct Skipped {
    /// The face or edge.
    pub entity: Entity,
    /// Why it could not be judged.
    pub error: FeatureError,
}

impl From<(golf_core::geometry::FaceKey, FeatureError)> for Skipped {
    fn from((key, error): (golf_core::geometry::FaceKey, FeatureError)) -> Self {
        Self {
            entity: Entity::Face(key),
            error,
        }
    }
}
