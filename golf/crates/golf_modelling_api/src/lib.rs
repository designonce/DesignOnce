/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The modelling API of the golf CAD kernel: parts built from primitives and sketches, the
//! operations that change them, and their faces, edges and vertices, with handles scoped to a part
//! history.
//!
//! The Python and JavaScript bindings of golf wrap this crate, with the same names.
//!
//! # Main types
//!
//! - [`Part`]: solids, sheets and wireframes being modelled. Primitives such as [`Part::cuboid`]
//!   and [`Part::cylinder`]; Booleans such as [`Part::fuse`] and [`Part::cut`]; edits such as
//!   [`Part::fillet`], [`Part::chamfer`] and [`Part::shell`]; reads such as [`Part::volume`],
//!   [`Part::mesh`] and [`Part::validate`]. [`Part::thread`], [`Part::tapped_hole`] and
//!   [`Part::threaded_rod`] record standard threads a [`ThreadSpec`] names, and
//!   [`Part::model_threads`] cuts their grooves.
//! - [`Sketch`]: closed loops of curves on a [`Plane`], which [`Sketch::extrude`] and the other
//!   builders turn into parts. [`Chain`] is an open run of curves, and [`Path`] a curve in space to
//!   sweep along.
//! - [`ModellingFace`], [`ModellingEdge`] and [`ModellingVertex`]: handles to a part's entities,
//!   each with a [`StableEntityId`]. A [`ShapeList`] of them is filtered with [`Filter`] and sorted with
//!   [`SortBy`].
//! - [`Location`], [`Plane`] and [`Axis`]: where things are placed.
//! - [`ModelError`]: why an operation failed, with an [`ErrorKind`] and the entities it is about.
//!
//! # Files
//!
//! - STEP (ISO 10303-21): [`import_step`], [`export_step`] and [`export_group`];
//!   [`AssemblyImport`] keeps an assembly's structure.
//! - Parasolid, SolidWorks, Solid Edge and NX: [`import_parasolid_file`].
//! - STL: [`import_stl`], and [`Part::closed_mesh`] for the triangles to write.
//! - golf's transfer format: [`export_transfer`], [`import_transfer`] and [`transfer_change`].
//!
//! # Measuring and comparing
//!
//! [`distance`], [`contacts`] and [`Part::overlap`] find how parts meet; [`Part::diff`] and
//! [`Part::match_faces`] how two versions differ; [`measure`] measures selections; and
//! [`Part::features`] finds machined features.
//!
//! # Units
//!
//! Lengths are in millimetres and angles in degrees, except the fields of [`HoleSection`] named in
//! radians.
//!
//! # Examples
//!
//! ```
//! use golf_modelling_api::Location;
//! use golf_modelling_api::Part;
//! use golf_modelling_api::Sketch;
//! use golf_modelling_api::export_step;
//!
//! let plate = Sketch::rounded_rectangle(40., 20., 3.)?.extrude(5.)?;
//! let mut part = plate;
//! let hole = Part::cylinder(4., 20., Some(&Location::translation(10., 0., 0.)?))?;
//! part.cut(&hole)?;
//! assert!(part.is_valid());
//! let step = export_step(&[&part])?;
//! assert!(step.starts_with("ISO-10303-21;"));
//! # Ok::<(), golf_modelling_api::ModelError>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod assembly_detail;
mod assembly_import;
mod clearance;
mod diff;
mod edits;
mod entity;
mod entity_matches;
mod error;
pub use entity::EntityHandle;
mod features;
mod holes;
mod inspect;
mod io;
mod issues;
mod marks;
mod matching;
mod ops;
mod owner;
mod part;
mod pickle;
mod placement;
mod possible_threads;
mod product;
mod profile;
mod sheets;
mod sketch;
mod spline;
mod threads;
mod topology;

pub use assembly_detail::DetailMember;
pub use assembly_detail::DiffRole;
pub use assembly_detail::MaterialDiff;
pub use assembly_detail::MaterialFace;
pub use assembly_detail::MaterialRegion;
pub use assembly_detail::MemberEntityMatches;
pub use assembly_detail::SourceFace;
pub use assembly_detail::compare_member_entities;
pub use assembly_detail::material_diff;
pub use assembly_import::AssemblyImport;
pub use assembly_import::AssemblyTransferImport;
pub use clearance::Clash;
pub use clearance::Contacts;
pub use clearance::Distance;
pub use clearance::Estimate;
pub use clearance::FaceContact;
pub use clearance::How;
pub use clearance::MeshedFaces;
pub use clearance::Overlap;
pub use clearance::State;
pub use clearance::ThreadFit;
pub use clearance::ThreadInSeveralParts;
pub use clearance::contacts;
pub use clearance::contacts_within;
pub use clearance::distance;
pub use clearance::threads_fitting_several_parts;
pub use diff::Diff;
pub use diff::DiffMethod;
pub use diff::DiffOptions;
pub use diff::DiffRegion;
pub use diff::DiffTotals;
pub use diff::RegionFace;
pub use edits::BooleanEdit;
pub use edits::Changes;
pub use edits::Continuation;
pub use edits::CookieCut;
pub use edits::Drilled;
pub use edits::DrilledHole;
pub use edits::EdgeTreatment;
pub use edits::EntitySet;
pub use edits::SheetsEdit;
pub use edits::SolidEdit;
pub use edits::Split;
pub use entity_matches::CompareOptions;
pub use entity_matches::EntityMatches;
pub use entity_matches::MatchIssue;
pub use entity_matches::MatchIssueCode;
pub use entity_matches::MatchSide;
pub use entity_matches::UnmatchedEntities;
pub use error::EntityId;
pub use error::EntityKind;
pub use error::ErrorKind;
pub use error::ModelError;
pub use error::ParseEntityIdError;
pub use error::ParseStableEntityIdError;
pub use error::Result;
pub use error::StableEntityId;
pub use features::Blend;
pub use features::Chamfer;
pub use features::FEATURE_FORMAT_VERSION;
pub use features::FeatureDetails;
pub use features::FeatureDiagnostic;
pub use features::FeatureFaces;
pub use features::FeatureHandles;
pub use features::FeatureRow;
pub use features::FeatureSkipped;
pub use features::FeatureStage;
pub use features::FeatureStageFailure;
pub use features::FeatureStatus;
pub use features::Fillet;
pub use features::Hole;
pub use features::HoleKind;
pub use features::HoleSection;
pub use features::HoleSectionKind;
pub use features::Pocket;
pub use features::SharpCorner;
pub use features::ThinWall;
pub use features::Thread;
pub use features::ThreadKind;
pub use golf_core::geometry::Axis;
pub use golf_core::geometry::Curvature;
pub use golf_core::geometry::CurveMoments;
pub use golf_core::geometry::FrameMode;
pub use golf_core::part::Colour;
pub use golf_core::part::Owner;
pub use golf_ops::FilletArc;
pub use golf_ops::FilletSection;
pub use golf_ops::FilletSide;
pub use golf_sketch::Corners;
pub use golf_spaces::IntoTolerance;
pub use golf_spaces::Point2;
pub use golf_spaces::Point3;
pub use golf_spaces::Tolerance;
pub use golf_spaces::ToleranceError;
pub use golf_spaces::Vector2;
pub use golf_spaces::Vector3;
pub use golf_step_io::ReadOptions;
pub use golf_step_io::ReadReport;
pub use golf_surfacing::LoftMatching;
pub use golf_surfacing::LoftPath;
pub use golf_surfacing::PathSegment;
/// The durable identity and path of a placed part.
pub use golf_transfer::OccurrenceRef;
pub use holes::HoleOptions;
pub use inspect::Measurement;
pub use inspect::MeasurementDiagnostic;
pub use inspect::MeasurementDiagnosticKind;
pub use inspect::MeasurementField;
pub use inspect::MeasurementInput;
pub use inspect::MeasurementItem;
pub use inspect::MeasurementOptions;
pub use inspect::MeasurementPair;
pub use inspect::MeasurementReport;
pub use inspect::MeasurementSelection;
pub use inspect::MeasurementSettings;
pub use inspect::MeasurementShapeKind;
pub use inspect::MeasurementStatus;
pub use inspect::MeasurementTarget;
pub use inspect::MeasurementWitness;
pub use inspect::measure;
pub use io::Group;
pub use io::GroupTransferOccurrences;
pub use io::Member;
pub use io::SplitTransfer;
pub use io::StepImport;
pub use io::StepOptions;
pub use io::ThreadOutput;
pub use io::TransferDisplay;
pub use io::TransferEntity;
pub use io::TransferImport;
pub use io::apply_transfer_change;
pub use io::export_group;
pub use io::export_group_with;
pub use io::export_step;
pub use io::export_step_with;
pub use io::export_transfer;
pub use io::export_transfer_snapshot;
pub use io::export_transfer_with_display;
pub use io::import_group_transfer;
pub use io::import_parasolid_file;
pub use io::import_read;
pub use io::import_step;
pub use io::import_stl;
pub use io::import_transfer;
pub use io::import_view;
pub use io::transfer_change;
pub use issues::Issue;
pub use issues::IssueKind;
pub use issues::MeshIssue;
pub use issues::MeshIssueKind;
pub use matching::FaceChange;
pub use matching::FaceMatch;
pub use ops::Path;
pub use ops::PathLoop;
pub use part::BoundingBox;
pub use part::Combine;
pub use part::Imprinted;
pub use part::Keep;
pub use part::Mesh;
pub use part::Part;
pub use part::Piece;
pub use part::Pieces;
pub use part::Record;
pub use part::RecordSource;
pub use part::SharedFaces;
pub use pickle::AssemblyModel;
pub use pickle::RestoredGroup;
pub use placement::Align;
pub use placement::Location;
pub use placement::Plane;
pub use possible_threads::FaceNote;
pub use possible_threads::FaceNoteKind;
pub use possible_threads::PartSource;
pub use possible_threads::PossibleThread;
pub use possible_threads::ThreadGuess;
pub use possible_threads::ThreadGuessStrength;
pub use possible_threads::ThreadReason;
pub use possible_threads::ThreadReasonKind;
pub use possible_threads::possible_threads_placed;
pub use profile::Extruded;
pub use profile::Extrusion;
pub use profile::Made;
pub use profile::OffsetChains;
pub use sheets::ModellingSheet;
pub use sheets::ModellingWireframe;
pub use sheets::Opened;
pub use sketch::Chain;
pub use sketch::ChainOffset;
pub use sketch::Font;
pub use sketch::OutlineSide;
pub use sketch::Sketch;
pub use sketch::SketchCurve;
pub use sketch::trim_offsets;
pub use spline::EndCondition;
pub use spline::Knots;
pub use spline::Spacing;
pub use spline::SplineBuilder;
pub use threads::ClearanceFit;
pub use threads::ClearanceSize;
pub use threads::Hand;
pub use threads::IntoThreadSpec;
pub use threads::ThreadEdit;
pub use threads::ThreadEnd;
pub use threads::ThreadFaces;
pub use threads::ThreadGroup;
pub use threads::ThreadOptions;
pub use threads::ThreadSeries;
pub use threads::ThreadSide;
pub use threads::ThreadSpec;
pub use topology::CurveKind;
pub use topology::Filter;
pub use topology::ModellingBody;
pub use topology::ModellingChain;
pub use topology::ModellingEdge;
pub use topology::ModellingFace;
pub use topology::ModellingMark;
pub use topology::ModellingSketch;
pub use topology::ModellingThread;
pub use topology::ModellingVertex;
pub use topology::Shape;
pub use topology::ShapeList;
pub use topology::SortBy;
pub use topology::SurfaceKind;
