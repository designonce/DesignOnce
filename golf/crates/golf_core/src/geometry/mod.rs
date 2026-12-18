/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Curves, surfaces, pcurves and face domains, and the records of a part's vertices, edges,
//! faces and shells with the queries on them.
//!
//! - A [`Curve`] or a [`Surface`] is in a standard position about the origin. A curve runs from
//!   `u = 0` to its span. A [`Placed`] puts one in a part with an [`Isometry`]; a [`SpaceCurve`]
//!   is an edge's curve there, and a [`Pcurve`] a curve in a surface's parameters.
//! - A curve's parameter is an [`Umm`] and a surface's an [`UVmm`], scaled so that a unit is about
//!   a millimetre on the shape. The one exception is a [`Cone`] whose radius is zero at `v = 0`:
//!   its `u` is the angle in radians.
//! - The records a [`Part`](crate::part::Part) holds are [`Vertex`], [`StoredCurve`],
//!   [`Surface`], [`Edge`], [`Face`], [`Shell`], [`Body`], [`Sheet`] and [`Wireframe`], each named
//!   by a [`Key`] such as [`FaceKey`]. A face's loops hold [`Coedge`]s. The
//!   [`part`](crate::part#terms) module defines these terms.
//! - [`Query`], [`FaceQuery`] and [`EdgeQuery`] read a record with the part it came from, in the
//!   part's frame. A [`FaceDomain`] is a face's loops in its surface's parameters.
//! - [`BASE_TOLERANCE`] is the tolerance of a record built exactly. [`GeometryError`] and
//!   [`AccessError`] say why building or reading geometry failed.
//!
//! The public submodules hold work over several types: [`meet`] (where curves meet and how near
//! they come), [`inspection`] (distances on trimmed geometry), [`edge_graph`] (edges joined at
//! shared vertices), [`winding`] (the vector area of a loop) and [`typed`] (results in a named
//! coordinate space).

mod axis;
mod coords;
mod curve;
mod domain;
pub mod edge_graph;
mod entity_view;
mod error;
mod extremes;
mod flat;
mod frame;
mod handle;
pub mod inspection;
mod kept_hierarchy;
mod keys;
pub mod meet;
mod mirror;
mod pcurve;
mod placed;
mod rays;
mod records;
mod relation;
mod stationary;
mod surface;
pub mod typed;
pub mod winding;

/// The most iterations an SVD may take. Without a limit, one of a matrix holding NaN never ends.
pub(in crate::geometry) const MAX_SVD_STEPS: usize = 1000;
/// How small an SVD's off-diagonal must become, relative to the matrix, for it to have converged:
/// nalgebra's own. With `f64::EPSILON`, a decomposition can come back converged but wrong.
pub(in crate::geometry) const SVD_EPSILON: f64 = 5. * f64::EPSILON;
/// The tolerance of a record built exactly, in millimetres.
pub const BASE_TOLERANCE: f64 = 1e-7;

pub use axis::Axis;
pub use axis::Turned;
pub use coords::UVmm;
pub use coords::Umm;
pub use curve::Angle;
pub use curve::Approximation;
pub use curve::CIRCLE_LIMITS;
pub use curve::ChordBounds;
pub use curve::ChordLeaf;
pub use curve::Circle;
pub use curve::Continuity;
pub use curve::ContinuityTolerance;
pub use curve::Coordinates;
pub use curve::Curve;
pub use curve::CurveHierarchy;
pub use curve::CurveKind;
pub use curve::ESTIMATED_LIMITS;
pub use curve::Ellipse;
pub use curve::HELIX_LIMITS;
pub use curve::LeafLimits;
pub use curve::Line;
pub use curve::MOST_STEPS;
pub use curve::Map;
pub use curve::Mapped;
pub use curve::NURBS_LIMITS;
pub use curve::NurbsCurve;
pub use curve::OffsetCurve;
pub use curve::Piece;
pub use curve::Polyline;
pub use curve::Sinusoid;
pub use curve::Spiral;
pub use curve::Turning;
pub use curve::WAVE_LIMITS;
pub use domain::BoundDomain;
pub use domain::BoundaryReplacements;
pub use domain::CoedgeKind;
pub use domain::Curvature;
pub use domain::Domain;
pub use domain::DomainBindings;
pub use domain::DomainCacheSnapshot;
pub use domain::DomainCoedge;
pub use domain::DomainCovertex;
pub use domain::DomainEdge;
pub use domain::DomainError;
pub use domain::DomainLoop;
pub use domain::DomainOptions;
pub use domain::DomainReport;
pub use domain::EdgeId;
pub use domain::EnclosedMeasure;
pub use domain::FaceLeafParts;
pub use domain::FaceLeaves;
pub use domain::FaceMeasure;
pub use domain::Interior;
pub use domain::Limit;
pub use domain::Location;
pub use domain::LoopCrossing;
pub use domain::LoopKind;
pub use domain::MEASURE_AGREEMENT;
pub use domain::Open;
pub use domain::ParameterEnd;
pub use domain::Placement;
pub use domain::VertexId;
pub use domain::angular_range;
pub use domain::area;
pub use domain::available_geometry;
pub use domain::centre;
pub use domain::close;
pub use domain::curvature;
pub use domain::edge_id;
pub use domain::edge_key;
pub use domain::extent_along;
pub use domain::face_bounds;
pub use domain::face_domain;
pub use domain::face_leaves;
pub(crate) use domain::facet_rim_params;
pub use domain::measure;
pub use domain::tight_face_bounds;
pub use domain::vertex_id;
pub use domain::vertex_key;

pub use crate::error::GeometryError;
pub use crate::error::MAX_DEPTH;
pub use crate::error::MOST_APPROXIMATION_SPANS;
/// Maps body-local coordinates into the owning part.
pub type BodyPlacement = golf_spaces::typed::Isometry<golf_spaces::Body, golf_spaces::Part, 3>;
pub use entity_view::EdgeQuery;
pub use entity_view::Query;
pub use entity_view::ShellError;
pub use entity_view::ShellQuery;
pub use entity_view::VertexQuery;
pub use entity_view::Viewed;
pub use entity_view::grouped_shells;
pub use entity_view::grouped_solids;
pub use entity_view::grouped_with_roles;
pub use entity_view::nested_shell_kinds;
pub use entity_view::nesting_of_faces;
pub use entity_view::shell_contains;
pub use error::AccessError;
pub use error::ContextError;
pub use error::NormalError;
pub use error::ProjectError;
pub use extremes::Greatest;
pub use extremes::PairObjective;
pub use extremes::greatest_distance;
pub use extremes::meeting_of_three;
pub use extremes::meeting_on_plane;
pub use extremes::stationary_pair;
pub use flat::Fit;
pub use flat::Flat;
pub use frame::FrameBounds;
pub use frame::FrameDerivatives;
pub use frame::FrameIntervalBounds;
pub use frame::FrameMode;
pub use frame::HermiteFrame;
pub use frame::Isometry;
pub use frame::SweepFrame;
pub use frame::isometry_from_axes;
pub use golf_slotmap::SecondaryMap;
pub use golf_slotmap::SlotMap;
pub use handle::CurveHandle;
pub use handle::EdgeHandle;
pub use handle::FaceHandle;
pub use handle::Handle;
pub use handle::ShellHandle;
pub use handle::SurfaceHandle;
pub use handle::VertexHandle;
pub use keys::BodyKey;
pub use keys::CurveKey;
pub use keys::EdgeKey;
pub use keys::Entity;
pub use keys::FaceKey;
pub use keys::FaceNoteKey;
pub use keys::Identity;
pub use keys::Key;
pub use keys::Keyed;
pub use keys::MarkKey;
pub use keys::Owner;
pub use keys::ProfileKey;
pub use keys::SheetKey;
pub use keys::ShellKey;
pub use keys::SurfaceKey;
pub use keys::ThreadKey;
pub use keys::VertexKey;
pub use keys::WireframeKey;
pub use mirror::Mirror;
pub use mirror::UvMap;
pub use pcurve::FitError;
pub use pcurve::FitMethod;
pub use pcurve::FitOptions;
pub use pcurve::FitSampling;
pub use pcurve::Fitted;
pub use pcurve::exact_pcurve;
pub use pcurve::exact_pcurve_range;
pub use pcurve::fit_pcurve;
pub use pcurve::fit_pcurve_range;
pub use pcurve::fit_pcurves;
pub use placed::CompositeCurve;
pub use placed::CompositeError;
pub use placed::CompositePiece;
pub use placed::CurveMoments;
pub use placed::Depth;
pub use placed::Pcurve;
pub use placed::Placed;
pub use placed::PlacedOwnerRef;
pub use placed::PlacedRef;
pub use placed::SpaceCurve;
pub use placed::SpaceCurveError;
pub use placed::SpaceCurveRef;
pub use placed::Stored;
pub use placed::check_parameter_range;
pub use rays::FaceWalls;
pub use rays::PreparedShell;
pub use rays::RAY_DIRECTIONS;
pub use rays::RayQuadric;
pub use rays::Walls;
pub use records::Body;
pub use records::Coedge;
pub use records::Colour;
pub use records::DomainRef;
pub use records::Edge;
pub use records::EdgeBounds;
pub use records::EdgeIdentity;
pub use records::Face;
pub use records::FaceDomain;
pub use records::FaceError;
pub use records::FaceGeometry;
pub use records::FaceNote;
pub use records::FaceNoteKind;
pub use records::FacePrepared;
pub use records::FaceQuery;
pub(crate) use records::FaceRow;
pub(crate) use records::FaceValues;
pub use records::FacetDomain;
pub use records::Mark;
pub use records::ParametricDomain;
pub use records::PlaneFrame;
pub use records::PreparedGeometry;
pub use records::Profile;
pub use records::ProfileCurve;
pub use records::ProfileKind;
pub use records::ProfileWire;
pub use records::Sheet;
pub use records::Shell;
pub use records::ShellContents;
pub use records::ShellKind;
pub use records::ShellRecords;
pub use records::StoredCurve;
pub use records::ThreadBound;
pub use records::ThreadEnd;
pub use records::ThreadNote;
pub use records::TrimPrecision;
pub use records::Vertex;
pub use records::Wireframe;
pub use records::closed_by_face_uses;
pub use records::coedge_uses;
pub use records::enclosure_rounding;
pub use records::precision;
pub use relation::Dihedral;
pub use relation::EdgeFaces;
pub use relation::NormalsAt;
pub use relation::RelationError;
pub use relation::bend_across;
pub use relation::convex;
pub use relation::convex_between_planes;
pub use stationary::Objective;
pub use stationary::Searched;
pub use stationary::Stationary;
pub use stationary::StationaryKind;
pub use stationary::SurfaceObjective;
pub use surface::CONE_LIMITS;
pub use surface::CYLINDER_LIMITS;
pub use surface::CanalPiece;
pub use surface::CanalRecord;
pub use surface::Cone;
pub use surface::Cylinder;
pub use surface::EXTRUSION_LIMITS;
pub use surface::Extrusion;
pub use surface::Helicoid;
pub use surface::Loft;
pub use surface::LoftSection;
pub use surface::LoftSpline;
pub use surface::MeshPatch;
pub use surface::NURBS_SURFACE_LIMITS;
pub use surface::NurbsSurface;
pub use surface::OFFSET_LIMITS;
pub use surface::Offset;
pub use surface::OffsetBases;
pub use surface::OffsetOptions;
pub use surface::OffsetParameters;
pub use surface::OffsetSurface;
pub use surface::Plane;
pub use surface::QuadBounds;
pub use surface::QuadLeaf;
pub use surface::QuadLimits;
pub use surface::REVOLUTION_LIMITS;
pub use surface::Recognised;
pub use surface::Revolution;
pub use surface::RowU;
pub use surface::SEARCH_LIMIT;
pub use surface::SPHERE_LIMITS;
pub use surface::SeamContinuity;
pub use surface::Sphere;
pub use surface::Surface;
pub use surface::SurfaceBounds;
pub use surface::SurfaceHierarchy;
pub use surface::SurfaceKind;
pub use surface::SurfaceRow;
pub use surface::Sweep;
pub use surface::TORUS_LIMITS;
pub use surface::Torus;
pub use surface::TurnedOver;
pub use surface::limit_normal;
pub use surface::offset_extrusion;
pub use surface::offset_surface;

pub use crate::nurbs::ProjectionRequest;
pub use crate::part::PartKey;
