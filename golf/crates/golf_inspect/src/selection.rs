/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::geometry::AccessError;
use golf_core::geometry::Axis;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::Entity;

/// Significant figures used for default numerical targets.
const DEFAULT_SIGNIFICANT_FIGURES: u32 = 3;
/// Most significant figures accepted for numerical targets.
const MAX_SIGNIFICANT_FIGURES: u32 = 15;
/// Minimum default display increment, in each quantity's own units.
const DEFAULT_INCREMENT: f64 = 0.001;
/// Default separation tolerance for geometric relations, in millimetres.
const DEFAULT_RELATION_TOLERANCE: f64 = 1e-6;
/// Default angular tolerance for geometric relations, in degrees.
const DEFAULT_ANGULAR_TOLERANCE: f64 = 1e-4;
/// Largest angular tolerance, in degrees: any two directions are within a right angle.
const MAX_ANGULAR_TOLERANCE: f64 = 90.;
/// Default request-wide limit on controlled search operations.
const DEFAULT_SEARCH_LIMIT: usize = 100_000;
/// Default limit on distinct face integrations per request.
const DEFAULT_INTEGRATION_LIMIT: usize = 256;
/// Numerical target intervals per display increment.
const TARGET_INCREMENT_DIVISOR: f64 = 10.;

/// One placed copy of a part in an inspection request. Several occurrences can share one part.
#[derive(Clone, Copy)]
pub struct Occurrence<'a> {
    /// The identifier selections use to name this occurrence. It must differ from every other
    /// occurrence's.
    pub id: usize,
    /// The part this is a copy of.
    pub part: &'a Part,
    /// The rigid transform from the part's coordinates to the report's frame, in millimetres. It
    /// must be finite and rigid.
    pub placement: Isometry3,
    /// Caller assertion for this exact snapshot: closed, outward and correctly nested.
    pub trusted_solid: bool,
}

/// Curves that are not edges of a part, each over a range of its `u`, in order along a path.
#[derive(Clone, Debug)]
pub struct FreeCurve {
    /// Each curve with the range of its parameter that the path uses, from start to end.
    pub pieces: Arc<[(SpaceCurve, (Umm, Umm))]>,
}

/// Two free curves are equal where they hold one allocation of pieces.
impl PartialEq for FreeCurve {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.pieces, &other.pieces)
    }
}

/// What a [`Selection`] picks. A part, vertex, edge or face, or a point on an edge or face, needs
/// an occurrence; a datum or free curve is in its occurrence's frame, or the report's without one.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// The whole part of the occurrence.
    Part,
    /// One vertex.
    Vertex(VertexKey),
    /// One edge, over its range.
    Edge(EdgeKey),
    /// One face, over its trimmed surface.
    Face(FaceKey),
    /// A point on an edge.
    EdgePoint {
        /// The edge.
        edge: EdgeKey,
        /// The point's parameter on the edge's curve, in the edge's range.
        u: Umm,
    },
    /// A point on a face.
    FacePoint {
        /// The face.
        face: FaceKey,
        /// The point's parameter on the face's surface, inside the face's trim.
        uv: UVmm,
    },
    /// A point, in millimetres.
    Point(Point3),
    /// An infinite line.
    Axis(Axis),
    /// An infinite plane.
    Plane {
        /// A point on the plane, in millimetres.
        origin: Point3,
        /// The plane's normal. It need not be a unit vector, but must not be zero.
        normal: Vector3,
    },
    /// In the selection's occurrence's frame, or the report's.
    Curve(FreeCurve),
}

impl Target {
    /// The vertex, edge or face the target is or lies on.
    pub fn entity(&self) -> Option<Entity> {
        match *self {
            Target::Vertex(k) => Some(Entity::Vertex(k)),
            Target::Edge(k) | Target::EdgePoint { edge: k, .. } => Some(Entity::Edge(k)),
            Target::Face(k) | Target::FacePoint { face: k, .. } => Some(Entity::Face(k)),
            _ => None,
        }
    }
}

impl Entity {
    /// Checks that the entity's key resolves in `part`.
    ///
    /// # Errors
    ///
    /// The [`AccessError`] from looking up the key, when it does not resolve.
    pub fn validate(&self, part: &Part) -> Result<(), AccessError> {
        match *self {
            Entity::Vertex(k) => part.vertex(k).map(|_| ()),
            Entity::Edge(k) => part.edge_record(k).map(|_| ()),
            Entity::Face(k) => part.face_record(k).map(|_| ()),
        }
    }

    pub(crate) fn tolerance(&self, part: &Part) -> Result<f64, AccessError> {
        match *self {
            Entity::Vertex(k) => part.vertex(k).map(|r| r.tolerance()),
            Entity::Edge(k) => part.edge_record(k).map(|r| r.tolerance()),
            Entity::Face(k) => part.face_record(k).map(|r| r.tolerance()),
        }
    }
}

/// One thing to inspect: a target, and the occurrence it is in.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    /// The identifier that [`Item`](crate::Item)s, [`Pair`](crate::Pair)s and
    /// [`Options::pairs`] use for this selection. It must differ from every other selection's.
    pub id: usize,
    /// `None` means the report frame, and is only valid for explicit datums.
    pub occurrence: Option<usize>,
    /// What is picked.
    pub target: Target,
}

/// What an inspection measures and how hard its estimates work.
///
/// The accuracy targets set how far an estimate is refined; they do not round values or prove
/// their accuracy. See [`target`](Self::target).
#[derive(Clone, Debug)]
pub struct Options {
    /// The significant figures an estimate aims for, from 1 to 15. The default is 3.
    pub significant_figures: u32,
    /// The smallest target step for lengths near zero, in millimetres. It must be finite and
    /// positive; the default is 0.001.
    pub length_increment: f64,
    /// The smallest target step for areas near zero, in square millimetres. It must be finite and
    /// positive; the default is 0.001.
    pub area_increment: f64,
    /// The smallest target step for volumes near zero, in cubic millimetres. It must be finite and
    /// positive; the default is 0.001.
    pub volume_increment: f64,
    /// The smallest target step for angles near zero, in degrees. It must be finite and positive;
    /// the default is 0.001. No measurement uses it yet.
    pub angle_increment: f64,
    /// How far apart, in millimetres, two parallel axes may be and still count as one line for
    /// [`AxialOffset`](crate::Field::AxialOffset). It must be finite and positive; the default is
    /// 1e-6.
    pub relation_tolerance: f64,
    /// The largest angle, in degrees, between two directions that count as parallel. It must be
    /// positive and at most 90; the default is 1e-4.
    pub angular_tolerance: f64,
    /// The most search steps the whole request may take for distances. The default is 100,000.
    pub search_limit: usize,
    /// The most face integrations the whole request may make for areas, volumes and centres. The
    /// default is 256.
    pub integration_limit: usize,
    /// Whether to report each selection's properties in [`Report::items`](crate::Report::items)
    /// and the [`Report::totals`](crate::Report::totals). The default is `true`.
    pub properties: bool,
    /// Whether to compute areas, volumes and centres. The default is `true`.
    pub integrals: bool,
    /// Whether to find the [`MaximumDistance`](crate::Field::MaximumDistance) of each pair as
    /// well as the minimum. The default is `false`.
    pub maximum: bool,
    /// `None` requests the default pair only when the original request has exactly two selections.
    pub pairs: Option<Vec<[usize; 2]>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            significant_figures: DEFAULT_SIGNIFICANT_FIGURES,
            length_increment: DEFAULT_INCREMENT,
            area_increment: DEFAULT_INCREMENT,
            volume_increment: DEFAULT_INCREMENT,
            angle_increment: DEFAULT_INCREMENT,
            relation_tolerance: DEFAULT_RELATION_TOLERANCE,
            angular_tolerance: DEFAULT_ANGULAR_TOLERANCE,
            search_limit: DEFAULT_SEARCH_LIMIT,
            integration_limit: DEFAULT_INTEGRATION_LIMIT,
            properties: true,
            integrals: true,
            maximum: false,
            pairs: None,
        }
    }
}

impl Options {
    /// The accuracy an estimate of `value` aims for, in the quantity's units: one tenth of the
    /// larger of `minimum_increment` and the place value of the last of
    /// [`significant_figures`](Self::significant_figures) in `value`.
    ///
    /// With 3 significant figures, the target for 123 is 0.1, and for 0 it is one tenth of
    /// `minimum_increment`.
    pub fn target(&self, value: f64, minimum_increment: f64) -> f64 {
        let decade = if value == 0. {
            minimum_increment
        } else {
            10f64.powi(real::log10(value.abs()).floor() as i32)
        };
        let increment = decade / 10f64.powi(self.significant_figures as i32 - 1);
        increment.max(minimum_increment) / TARGET_INCREMENT_DIVISOR
    }

    pub(crate) fn validate(&self) -> Result<(), InspectError> {
        if !(1..=MAX_SIGNIFICANT_FIGURES).contains(&self.significant_figures)
            || [
                self.length_increment,
                self.area_increment,
                self.volume_increment,
                self.angle_increment,
                self.relation_tolerance,
                self.angular_tolerance,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.)
            || self.angular_tolerance > MAX_ANGULAR_TOLERANCE
        {
            return Err(InspectError::Options);
        }
        Ok(())
    }
}

/// The error from [`inspect`](crate::inspect) when the whole request is not valid. Problems with
/// one selection are [`Diagnostic`](crate::Diagnostic)s in the report instead.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum InspectError {
    #[error(
        "inspection increments and relation tolerances must be finite and positive, with an \
         angular tolerance of at most {MAX_ANGULAR_TOLERANCE} degrees and 1 to \
         {MAX_SIGNIFICANT_FIGURES} significant figures"
    )]
    /// An increment or tolerance in [`Options`] is not finite and positive, the angular tolerance
    /// is above 90 degrees, or the significant figures are not from 1 to 15.
    Options,
    /// Two occurrences, or two selections, have this identifier.
    #[error("duplicate occurrence or selection identifier {0}")]
    Duplicate(usize),
    /// The placement of the occurrence with this identifier is not a finite rigid transform, or
    /// is not one when combined with a body's placement in the part.
    #[error("placement of occurrence {0} is not a finite rigid transform")]
    Placement(usize),
    /// The transform between these two selections' frames is not a finite rigid transform.
    #[error("the relative placement of selections {0} and {1} exceeds the coordinate range")]
    RelativePlacement(usize, usize),
    /// [`Options::pairs`] names this identifier, which no selection has.
    #[error("explicit pair names unknown selection {0}")]
    Pair(usize),
}
