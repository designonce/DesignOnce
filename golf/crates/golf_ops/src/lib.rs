/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Modelling operations on parts and geometric comparisons between parts.
//!
//! Each operation works on a [`Part`](golf_core::part::Part) of the kernel. Most come in two
//! forms: one that edits a part and returns the
//! [`OperationRecord`](golf_core::part::OperationRecord) of where its records went, such as
//! [`fillet`](fillet()), and an `apply_` form, such as [`apply_fillet`], that makes the same
//! change in an [`Operation`](golf_core::part::Operation) the caller holds. An operation checks
//! its result and fails with an [`OpError`] when the result is not a valid part; a part it edits
//! is then unchanged.
//!
//! - Solids from sketch regions: [`extrude`](extrude()), [`revolve`](revolve()),
//!   [`sweep`](sweep()), [`sweep_helical`](sweep_helical()), [`loft`](loft()), and the primitives [`cuboid`], [`cylinder`], [`cone`],
//!   [`sphere`] and [`torus`].
//! - Booleans: [`boolean`] with a [`BooleanOp`], [`boolean_all`], [`pieces`] and
//!   [`slice`](slice()).
//! - Edge and face changes: [`fillet`](fillet()), [`chamfer`], [`offset`](offset()), [`shell`],
//!   [`draft`], [`remove_faces`] and [`split_faces`].
//! - Sheets: [`sew`], [`thicken`], [`into_solid`] and [`trim_sheet`].
//! - Comparisons: [`Mapping`] says what two parts' records are in each other,
//!   [`PartMatcher`] finds the rigid alignments that place one part on another, and
//!   [`compare_entities`] lists the faces, edges and vertices two parts share.
//!
//! Lengths are in millimetres and angles in radians.
//!
//! Construction builds every face with the pcurves of its edges where they are lines or circles in
//! its parameters, so no pcurve is fitted for them.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod assemble;
pub mod blends;
mod boolean;
mod cap;
mod check;
mod curves;
mod entity_comparison;
mod entity_sweep;
mod extrude;
mod face_matching;
mod face_notes;
mod fillet;
mod heal;
mod loft;
mod marks;
mod matching;
mod offset;
mod orient;
mod planar;
mod primitives;
mod project;
mod remove;
mod replane;
mod resurface;
mod revolve;
mod scale;
mod seams;
mod sheets;
mod slice;
mod solids;
mod split;
mod surfaces;
mod sweep;
mod sweep_framed;
mod sweep_helical;
mod sweep_translated;
mod threads;

pub use boolean::BooleanOp;
pub use boolean::Copied;
pub use boolean::EdgeAlong;
pub use boolean::EdgeMatch;
pub use boolean::Mapping;
pub use boolean::Piece;
pub use boolean::Pieces;
pub use boolean::QuerySources;
pub use boolean::ReverseCutReport;
pub use boolean::SharedFace;
pub use boolean::SharedFaces;
pub use boolean::VertexMatch;
pub use boolean::apply_booleans;
pub use boolean::apply_cookie_cut;
pub use boolean::apply_exclusive_or;
pub use boolean::apply_gather;
pub use boolean::boolean;
pub use boolean::boolean_all;
pub use boolean::boolean_in_frames;
pub use boolean::boolean_with;
pub use boolean::combined_in_frames;
pub use boolean::cookie_cut;
pub use boolean::exclusive_or;
pub use boolean::named_boolean_in_frames;
pub use boolean::pieces;
pub use boolean::query_boolean;
pub use boolean::reverse_cut;
pub use cap::EndFaces;
pub use entity_comparison::AlignmentFailure;
pub use entity_comparison::CompareError;
pub use entity_comparison::CompareOptions;
pub use entity_comparison::ComparePose;
pub use entity_comparison::ComparisonIssue;
pub use entity_comparison::ComparisonIssueCode;
pub use entity_comparison::EdgePair;
pub use entity_comparison::EdgeSpan;
pub use entity_comparison::EntityComparison;
pub use entity_comparison::EntityKey;
pub use entity_comparison::EntityPairKeys;
pub use entity_comparison::FacePair;
pub use entity_comparison::PoseEvidence;
pub use entity_comparison::UncertainPair;
pub use entity_comparison::UncertainReason;
pub use entity_comparison::UnsearchedEntity;
pub use entity_comparison::compare_entities;
pub use entity_sweep::Entities;
pub use entity_sweep::Motion;
pub use entity_sweep::sweep_entities;
pub use extrude::extrude;
pub use extrude::extrude_as_drawn;
pub use extrude::extrude_ends;
pub use extrude::extrude_open;
pub use extrude::rounded::extrude_tapered_rounded;
pub use extrude::rounded::taper_opens_corners;
pub use face_matching::FaceChange;
pub use face_matching::FaceMatch;
pub use fillet::FilletBetween;
pub use fillet::RadiusLaw;
pub use fillet::Section as FilletSection;
pub use fillet::SectionArc as FilletArc;
pub use fillet::Side as FilletSide;
pub use fillet::apply_chamfer;
pub use fillet::apply_chamfer_law;
pub use fillet::apply_chamfer_offsets;
pub use fillet::apply_chamfer_two_distances;
pub use fillet::apply_fillet;
pub use fillet::apply_fillet_cut;
pub use fillet::apply_fillet_law;
pub use fillet::apply_fillet_linear;
pub use fillet::chamfer;
pub use fillet::chamfer_law;
pub use fillet::chamfer_offsets;
pub use fillet::chamfer_two_distances;
pub use fillet::fillet;
pub use fillet::fillet_between;
pub use fillet::fillet_cut;
pub use fillet::fillet_law;
pub use fillet::fillet_linear;
pub use golf_core::intersect::Projection;
pub use golf_surfacing::LoftMatching;
pub use heal::apply_heal;
pub use heal::heal;
pub use loft::loft;
pub use loft::loft_open;
pub use loft::loft_with;
pub use loft::skin;
pub use marks::MarkRecord;
pub use marks::add_mark;
pub use marks::apply_add_mark;
pub use marks::new_marks;
pub use matching::Alignment;
pub use matching::CandidateParts;
pub use matching::Coverage;
pub use matching::FittedPose;
pub use matching::MatchCount;
pub use matching::MatchIssue;
pub use matching::MatchIssueKind;
pub use matching::MatchOptions;
pub use matching::MatchStatus;
pub use matching::MatchSupport;
pub use matching::MatchWork;
pub use matching::PartCandidateIndex;
pub use matching::PartComparison;
pub use matching::PartMatcher;
pub use matching::PartReuse;
pub use matching::PoseCheck;
pub use matching::PoseFit;
pub use matching::PoseMatcher;
pub use matching::PoseOutcome;
pub use matching::PreparationReport;
pub use matching::ProposalMethod;
pub use matching::SparseCoverage;
pub use offset::ShellSide;
pub use offset::apply_draft;
pub use offset::apply_offset;
pub use offset::apply_offset_sharp;
pub use offset::build_shell;
pub use offset::build_shell_outward_sharp;
pub use offset::draft;
pub use offset::offset;
pub use offset::offset_sharp;
pub use offset::shell;
pub use offset::shell_outward;
pub use offset::shell_outward_sharp;
pub use primitives::cone;
pub use primitives::cuboid;
pub use primitives::cylinder;
pub use primitives::sphere;
pub use primitives::torus;
pub use project::TrimKeep;
pub use project::apply_trim_sheet;
pub use project::project_onto_faces;
pub use project::trim_sheet;
pub use remove::RemoveReason;
pub use remove::apply_remove_faces;
pub use remove::remove_faces;
pub use revolve::Axis;
pub use revolve::revolve;
pub use revolve::revolve_open;
pub use scale::scaled;
pub use sheets::Opened;
pub use sheets::SewLimits;
pub use sheets::apply_combine_sheets;
pub use sheets::apply_into_sheet;
pub use sheets::apply_into_solid;
pub use sheets::apply_sheets_from_faces;
pub use sheets::apply_thicken;
pub use sheets::combine_sheets;
pub use sheets::face_from_region;
pub use sheets::face_on_domain;
pub use sheets::face_on_surface;
pub use sheets::into_sheet;
pub use sheets::into_solid;
pub use sheets::region_of_face;
pub use sheets::sew;
pub use sheets::sew_limited;
pub use sheets::sew_solid;
pub use sheets::thicken;
pub use slice::Sides;
pub use slice::apply_slice;
pub use slice::apply_slice_by_surface;
pub use slice::apply_slice_unsided;
pub use slice::section;
pub use slice::slice;
pub use slice::slice_by_surface;
pub use solids::fork_body;
pub use solids::keep_shells;
pub use solids::retain_shells;
pub use solids::solids;
pub use split::FaceCut;
pub use split::SplitRecord;
pub use split::Splits;
pub use split::apply_imprint;
pub use split::apply_split_faces;
pub use split::face_cut;
pub use split::imprint;
pub use split::split_faces;
pub use sweep::SweepPiece;
pub use sweep::sweep;
pub use sweep::sweep_open;
pub use sweep_framed::sweep_framed;
pub use sweep_framed::sweep_framed_open;
pub use sweep_helical::Helical;
pub use sweep_helical::sweep_helical;
pub use sweep_helical::sweep_helical_open;
pub use sweep_translated::sweep_translated;
pub use sweep_translated::sweep_translated_open;
pub use threads::settle;

fn read_snapshot(
    operation: &mut golf_core::part::Operation,
) -> Result<std::sync::Arc<golf_core::part::Part>, golf_core::part::OperationError> {
    let snapshot = operation.snapshot()?;
    #[cfg(test)]
    let snapshot = snapshot_tests::read_snapshot(snapshot);
    Ok(snapshot)
}

/// Stages one batch with `stage` and installs it. `stage` reads the part as it was when the batch
/// opened. It must release any snapshot or fork of that view before it returns.
fn stage<T>(
    operation: &mut golf_core::part::Operation,
    stage: impl FnOnce(&mut golf_core::part::Batch<'_>, &golf_core::part::Part) -> Result<T, OpError>,
) -> Result<(T, golf_core::part::BatchResult), OpError> {
    #[cfg(test)]
    if snapshot_tests::compare_caches() {
        let source = read_snapshot(operation)?;
        let mut batch = operation.batch()?;
        let output = stage(&mut batch, &source)?;
        drop(source);
        return Ok((output, batch.materialize()?));
    }
    operation.stage(stage)
}

#[cfg(test)]
mod snapshot_tests;

/// How near parallel, as the sine of the angle between them, two unit directions must be to be
/// taken as parallel: two faces' normals where the faces are tangent, or a normal and an axis.
pub(crate) const PARALLEL: f64 = 1e-9;

/// Every record of `part`: its vertices, edges, faces and shells, each in key order.
pub(crate) fn entities(part: &golf_core::part::Part) -> Vec<golf_core::part::Entity> {
    use golf_core::part::Entity;
    part.vertices()
        .map(|(k, _)| Entity::Vertex(k))
        .chain(part.edges().map(|(k, _)| Entity::Edge(k)))
        .chain(part.faces().map(|(k, _)| Entity::Face(k)))
        .chain(part.shells().map(|(k, _)| Entity::Shell(k)))
        .chain(part.owners().map(Entity::from))
        .collect()
}

/// Why an operation of this crate failed. A function that edits a part leaves it unchanged when
/// it fails.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum OpError {
    /// An error found in one part, given with that part's key. The part is an input or the
    /// result, so the key says which one the error is in. It holds an
    /// [`InvalidResult`](Self::InvalidResult), [`FaceNotMoved`](Self::FaceNotMoved),
    /// [`CrossingLoops`](Self::CrossingLoops), [`OpenRegion`](Self::OpenRegion),
    /// [`InsideOut`](Self::InsideOut) or [`Part`](Self::Part).
    #[error("part {part}: {source}")]
    Context {
        /// The version of the part the error is in.
        part: golf_core::part::PartKey,
        /// The error in that part.
        source: Box<OpError>,
    },
    /// The [`Operation`](golf_core::part::Operation) the change is made in failed: an
    /// [`OperationError`](golf_core::part::OperationError), such as an invalid record given to a
    /// command or a read-only snapshot.
    #[error(transparent)]
    Operation(#[from] golf_core::part::OperationError),
    /// Geometry could not be built or evaluated: a
    /// [`GeometryError`](golf_core::geometry::GeometryError).
    #[error(transparent)]
    Geometry(#[from] golf_core::geometry::GeometryError),
    /// A record of the part could not be read or written: a
    /// [`PartError`](golf_core::part::PartError). When checking the result finds it, it comes in a
    /// [`Context`](Self::Context).
    #[error(transparent)]
    Part(#[from] golf_core::part::PartError),
    /// A profile or region could not be made into faces: a
    /// [`SketchError`](golf_sketch::SketchError).
    #[error(transparent)]
    Sketch(#[from] golf_sketch::SketchError),
    /// A loft, sweep or blend surface could not be fitted: a
    /// [`SurfacingError`](golf_surfacing::SurfacingError).
    #[error(transparent)]
    Surfacing(#[from] golf_surfacing::SurfacingError),
    /// The input is valid, but this case is not implemented yet; the text names the case.
    #[error("{0} is not supported yet")]
    Unsupported(&'static str),
    /// The arguments are wrong for the operation, such as a negative radius or a key that is
    /// not of the kind the operation needs; the text says what is wrong.
    #[error("invalid input: {0}")]
    Invalid(&'static str),
    /// A tolerance or precision could not be made: a
    /// [`ToleranceError`](golf_spaces::ToleranceError).
    #[error(transparent)]
    Tolerance(#[from] golf_spaces::ToleranceError),
    /// A face's or edge's domain could not be made or read: a
    /// [`DomainError`](golf_core::geometry::DomainError).
    #[error(transparent)]
    Domain(#[from] golf_core::geometry::DomainError),
    /// A point could not be projected onto a curve or surface: a
    /// [`ProjectError`](golf_core::geometry::ProjectError).
    #[error(transparent)]
    Project(#[from] golf_core::geometry::ProjectError),
    /// An identity could not be read or resolved, such as a chosen product owner an edit could
    /// not follow: a [`TrackingError`](golf_core::part::TrackingError).
    #[error(transparent)]
    Tracking(#[from] golf_core::part::TrackingError),
    /// The result has no faces, and the operation does not allow an empty result.
    #[error("the result is empty")]
    EmptyResult,
    /// The result fails [`Part::validate`](golf_core::part::Part::validate), with
    /// the issues it found. It always comes in a [`Context`](Self::Context).
    #[error("the result's records disagree: {0:?}")]
    InvalidResult(Vec<golf_core::part::Issue>),
    /// The surface of the face could not be moved to its offset, with the error that stopped it.
    /// It always comes in a [`Context`](Self::Context).
    #[error("the surface of face {0:?} could not be moved: {1}")]
    FaceNotMoved(golf_core::part::FaceKey, golf_core::geometry::GeometryError),
    /// A loop of a face the operation made or changed crosses itself or another loop, where the
    /// face it came from had no such crossing. It always comes in a [`Context`](Self::Context).
    #[error("a loop of face {0:?} of the result crosses itself or another loop")]
    CrossingLoops(golf_core::part::FaceKey),
    /// A Boolean could not close the regions of a face: the operand's index, from 0, and the
    /// face of that operand. It always comes in a [`Context`](Self::Context).
    #[error("the edges and sections of face {1:?} of operand {0} do not close round its regions")]
    OpenRegion(usize, golf_core::part::FaceKey),
    /// A Boolean traced where face `faces[0]` of the target and face `faces[1]` of the tool meet
    /// to point `at`, in the target's frame, inside both faces and on neither one's boundary: it
    /// could not find the rest of that section.
    #[error(
        "the section of face {:?} of the target and face {:?} of the tool stops at {at:?}, inside both",
        .faces[0],
        .faces[1]
    )]
    UntracedSection {
        /// The face of the target, then the face of the tool.
        faces: [golf_core::part::FaceKey; 2],
        /// Where the section stops.
        at: golf_spaces::Point3,
    },
    /// The result's volume, in cubic millimetres, is zero, negative or NaN.
    #[error("the result's volume is {0}, not positive")]
    NotPositive(f64),
    /// The only issue with the result is that this shell's faces point into the solid. It always
    /// comes in a [`Context`](Self::Context).
    #[error("shell {0:?} of the result faces into the solid")]
    InsideOut(golf_core::part::ShellKey),
    /// The result would leave a body open. The result is returned with each such body turned
    /// into [`Opened::sheets`]; the target is unchanged.
    #[error("the result would leave a body open: it is given back with {} sheets", .0.sheets.len())]
    Opened(Box<Opened>),
    /// [`remove_faces`] could not close an opening over the removed faces, with the reason and the
    /// removed or kept faces the refusal is about.
    #[error("cannot remove faces: {reason}{}", format_remove_faces(faces))]
    RemoveFailed {
        /// Why the opening could not be closed.
        reason: RemoveReason,
        /// The removed or kept faces the refusal is about.
        faces: Vec<golf_core::part::FaceKey>,
    },
}

fn format_remove_faces(faces: &[golf_core::part::FaceKey]) -> String {
    if faces.is_empty() {
        return String::new();
    }
    const MAX_LISTED: usize = 6;
    let shown = faces
        .iter()
        .take(MAX_LISTED)
        .map(|f| format!("Face({f})"))
        .collect::<Vec<_>>()
        .join(", ");
    if faces.len() > MAX_LISTED {
        format!(" ({shown}, and {} more)", faces.len() - MAX_LISTED)
    } else {
        format!(" ({shown})")
    }
}

impl OpError {
    pub(crate) fn in_part(self, part: golf_core::part::PartKey) -> Self {
        match self {
            Self::InvalidResult(_)
            | Self::FaceNotMoved(..)
            | Self::CrossingLoops(_)
            | Self::OpenRegion(..)
            | Self::InsideOut(_)
            | Self::Part(_) => Self::Context {
                part,
                source: Box::new(self),
            },
            other => other,
        }
    }
}

impl From<golf_spaces::PlacementError> for OpError {
    fn from(error: golf_spaces::PlacementError) -> Self {
        Self::Geometry(error.into())
    }
}

impl From<golf_core::geometry::RelationError> for OpError {
    fn from(error: golf_core::geometry::RelationError) -> Self {
        match error {
            golf_core::geometry::RelationError::Access(error) => error.into(),
            golf_core::geometry::RelationError::Project(error) => error.into(),
            golf_core::geometry::RelationError::NotTwoFaces => {
                Self::Invalid("an edge needs two faces")
            }
            golf_core::geometry::RelationError::MoreThanTwoFaces => {
                Self::Invalid("an edge used by more than two faces")
            }
            golf_core::geometry::RelationError::NotPlane => {
                Self::Unsupported("an edge next to a face that is not a plane")
            }
            golf_core::geometry::RelationError::NoNormal => {
                Self::Unsupported("a face with no normal at a point")
            }
            golf_core::geometry::RelationError::NoCurvature => {
                Self::Unsupported("a face whose curvature cannot be resolved")
            }
        }
    }
}

impl From<golf_core::geometry::ShellError> for OpError {
    fn from(error: golf_core::geometry::ShellError) -> Self {
        match error {
            golf_core::geometry::ShellError::Access(error) => error.into(),
            golf_core::geometry::ShellError::NoInteriorPoint => {
                Self::Unsupported("a shell with no point inside any face")
            }
            golf_core::geometry::ShellError::UndecidableRay => Self::Unsupported(
                "a point every ray from which touches a face or meets its boundary",
            ),
            golf_core::geometry::ShellError::AmbiguousContainment => {
                Self::Invalid("a shell has no unique enclosing shell")
            }
            golf_core::geometry::ShellError::VoidOutside => {
                Self::Invalid("a void inside no shell that faces out")
            }
        }
    }
}

impl From<golf_core::geometry::AccessError> for OpError {
    fn from(error: golf_core::geometry::AccessError) -> Self {
        Self::Operation(error.into())
    }
}

impl From<golf_core::geometry::FaceError> for OpError {
    fn from(error: golf_core::geometry::FaceError) -> Self {
        match error {
            golf_core::geometry::FaceError::Access(error) => error.into(),
            golf_core::geometry::FaceError::Domain(error)
            | golf_core::geometry::FaceError::BoundingBox(error) => error.into(),
            golf_core::geometry::FaceError::Project(error) => error.into(),
            golf_core::geometry::FaceError::Geometry(error) => error.into(),
            golf_core::geometry::FaceError::NoNormal => {
                Self::Unsupported("a face with no normal at a point")
            }
        }
    }
}

impl From<blends::BlendError> for OpError {
    fn from(error: blends::BlendError) -> Self {
        match error {
            blends::BlendError::Access(error) => error.into(),
            blends::BlendError::Domain(error) => error.into(),
            blends::BlendError::SpaceCurve(error) => match error {
                golf_core::geometry::SpaceCurveError::Access(error) => error.into(),
                golf_core::geometry::SpaceCurveError::Geometry(error) => error.into(),
                golf_core::geometry::SpaceCurveError::NoTangent => {
                    Self::Unsupported("a curve with no tangent at a point")
                }
                golf_core::geometry::SpaceCurveError::NotTurning => {
                    Self::Unsupported("a circular arc whose tangents do not turn")
                }
            },
            blends::BlendError::Face(error) => error.into(),
            blends::BlendError::Relation(error) => error.into(),
            blends::BlendError::Tolerance(error) => error.into(),
        }
    }
}
