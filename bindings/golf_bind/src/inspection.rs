/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Point2;
use golf::modelling_api::Point3;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use crate::api;

/// A geometry target and optional input slot for one measurement.
#[class(wraps = api::MeasurementSelection)]
impl MeasurementSelection {
    fn part(occurrence: Option<usize>) -> api::MeasurementSelection {
        select(api::MeasurementTarget::Part, occurrence)
    }

    fn face(face: &api::Face, occurrence: Option<usize>) -> api::MeasurementSelection {
        select(api::MeasurementTarget::Face(*face), occurrence)
    }

    fn edge(edge: &api::Edge, occurrence: Option<usize>) -> api::MeasurementSelection {
        select(api::MeasurementTarget::Edge(*edge), occurrence)
    }

    fn vertex(vertex: &api::Vertex, occurrence: Option<usize>) -> api::MeasurementSelection {
        select(api::MeasurementTarget::Vertex(*vertex), occurrence)
    }

    /// A point at parameter `u` on the edge's curve.
    fn edge_point(
        edge: &api::Edge,
        u: f64,
        occurrence: Option<usize>,
    ) -> api::MeasurementSelection {
        select(api::MeasurementTarget::EdgePoint(*edge, u), occurrence)
    }

    /// A point at parameters `uv` on the face's surface.
    fn face_point(
        face: &api::Face,
        uv: Point2,
        occurrence: Option<usize>,
    ) -> api::MeasurementSelection {
        select(api::MeasurementTarget::FacePoint(*face, uv), occurrence)
    }

    fn point(point: Point3, occurrence: Option<usize>) -> api::MeasurementSelection {
        select(api::MeasurementTarget::Point(point), occurrence)
    }

    fn axis(axis: &api::Axis, occurrence: Option<usize>) -> api::MeasurementSelection {
        select(api::MeasurementTarget::Axis(*axis), occurrence)
    }

    fn plane(plane: &api::Plane, occurrence: Option<usize>) -> api::MeasurementSelection {
        select(api::MeasurementTarget::Plane(*plane), occurrence)
    }

    fn path(path: &api::Path, occurrence: Option<usize>) -> api::MeasurementSelection {
        select(api::MeasurementTarget::Path(path.clone()), occurrence)
    }
}

fn select(target: api::MeasurementTarget, occurrence: Option<usize>) -> api::MeasurementSelection {
    api::MeasurementSelection { target, occurrence }
}

/// Precision, search limits and requested quantities for a measurement.
#[class(wraps = api::MeasurementSettings)]
impl MeasurementSettings {
    #[allow(
        clippy::too_many_arguments,
        reason = "the constructor exposes each measurement setting as a keyword"
    )]
    #[bind(constructor)]
    fn new(
        significant_figures: Option<u32>,
        length_increment: Option<f64>,
        area_increment: Option<f64>,
        volume_increment: Option<f64>,
        relation_tolerance: Option<f64>,
        angular_tolerance: Option<f64>,
        search_limit: Option<usize>,
        integration_limit: Option<usize>,
        properties: Option<bool>,
        integrals: Option<bool>,
        maximum: Option<bool>,
    ) -> api::MeasurementSettings {
        let defaults = api::MeasurementSettings::default();
        api::MeasurementSettings {
            significant_figures: significant_figures.unwrap_or(defaults.significant_figures),
            length_increment: length_increment.unwrap_or(defaults.length_increment),
            area_increment: area_increment.unwrap_or(defaults.area_increment),
            volume_increment: volume_increment.unwrap_or(defaults.volume_increment),
            relation_tolerance: relation_tolerance.unwrap_or(defaults.relation_tolerance),
            angular_tolerance: angular_tolerance.unwrap_or(defaults.angular_tolerance),
            search_limit: search_limit.unwrap_or(defaults.search_limit),
            integration_limit: integration_limit.unwrap_or(defaults.integration_limit),
            properties: properties.unwrap_or(defaults.properties),
            integrals: integrals.unwrap_or(defaults.integrals),
            maximum: maximum.unwrap_or(defaults.maximum),
            ..defaults
        }
    }
}

#[class(wraps = api::MeasurementReport)]
impl MeasurementReport {
    /// Minimum distance in millimetres, for a report with exactly one measured pair.
    #[bind(getter)]
    fn minimum_distance(&self) -> api::Result<f64> {
        self.minimum_distance()
    }
    /// Two closest points in report coordinates, in pair order.
    #[bind(getter)]
    fn minimum_distance_points(&self) -> api::Result<(Point3, Point3)> {
        self.minimum_distance_points().map(|[a, b]| (a, b))
    }
    /// Angle in degrees, for a report with exactly one pair that supports an angle.
    #[bind(getter)]
    fn angle(&self) -> api::Result<f64> {
        self.angle()
    }
    fn items(&self) -> Vec<api::MeasurementItem> {
        self.items.clone()
    }
    fn totals(&self) -> Vec<api::Measurement> {
        self.totals.clone()
    }
    fn pairs(&self) -> Vec<api::MeasurementPair> {
        self.pairs.clone()
    }
    fn diagnostics(&self) -> Vec<api::MeasurementDiagnostic> {
        self.diagnostics.clone()
    }
    fn search_used(&self) -> usize {
        self.search_used
    }
    fn integrations(&self) -> usize {
        self.integrations
    }
}

#[class(wraps = api::MeasurementItem)]
impl MeasurementItem {
    fn selection(&self) -> usize {
        self.selection
    }
    fn kind(&self) -> Option<api::MeasurementShapeKind> {
        self.kind
    }
    fn measurements(&self) -> Vec<api::Measurement> {
        self.measurements.clone()
    }
    fn position(&self) -> Option<Point3> {
        self.position
    }
    fn endpoints(&self) -> Vec<Point3> {
        self.endpoints.clone()
    }
    fn direction(&self) -> Option<Vector3> {
        self.direction
    }
    fn curvature(&self) -> Option<api::Curvature> {
        self.curvature
    }
    fn tolerance(&self) -> Option<f64> {
        self.tolerance
    }
}

#[class(wraps = api::MeasurementPair)]
impl MeasurementPair {
    fn selections(&self) -> Vec<usize> {
        self.selections.to_vec()
    }
    fn measurements(&self) -> Vec<api::Measurement> {
        self.measurements.clone()
    }
}

#[class(wraps = api::Measurement)]
impl Measurement {
    fn field(&self) -> api::MeasurementField {
        self.field
    }
    fn unit(&self) -> String {
        self.unit().to_owned()
    }
    fn value(&self) -> Option<f64> {
        self.value
    }
    fn estimated_error(&self) -> Option<f64> {
        self.estimated_error
    }
    fn status(&self) -> api::MeasurementStatus {
        self.status
    }
    fn sources(&self) -> Vec<usize> {
        self.sources.clone()
    }
    fn witnesses(&self) -> Vec<api::MeasurementWitness> {
        self.witnesses.clone()
    }
}

#[class(wraps = api::MeasurementWitness)]
impl MeasurementWitness {
    fn selection(&self) -> usize {
        self.selection
    }
    fn occurrence(&self) -> Option<usize> {
        self.occurrence
    }
    fn occurrence_ref(&self) -> Option<api::OccurrenceRef> {
        self.occurrence_ref.clone()
    }
    fn entity(&self) -> Option<api::EntityHandle> {
        self.entity
    }
    fn point(&self) -> Point3 {
        self.point
    }
    fn local(&self) -> Point3 {
        self.local
    }
    fn tolerance(&self) -> Option<f64> {
        self.tolerance
    }
    fn boundary_by_construction(&self) -> bool {
        matches!(self.parameter, golf::inspect::Parameter::Boundary { .. })
    }
    fn loop_index(&self) -> Option<usize> {
        match self.parameter {
            golf::inspect::Parameter::Boundary { loop_index, .. } => Some(loop_index),
            _ => None,
        }
    }
    fn coedge(&self) -> Option<usize> {
        match self.parameter {
            golf::inspect::Parameter::Boundary { coedge, .. } => Some(coedge),
            _ => None,
        }
    }
    fn derived(&self) -> bool {
        self.derived
    }
    fn u(&self) -> Option<f64> {
        match self.parameter {
            golf::inspect::Parameter::Curve(u) | golf::inspect::Parameter::Boundary { u, .. } => {
                Some(u.0)
            }
            _ => None,
        }
    }
    fn uv(&self) -> Option<Point2> {
        match self.parameter {
            golf::inspect::Parameter::Surface(uv)
            | golf::inspect::Parameter::Boundary { uv, .. } => Some(uv.0),
            _ => None,
        }
    }
    fn triangle(&self) -> Option<usize> {
        match self.parameter {
            golf::inspect::Parameter::Triangle(i) => Some(i),
            _ => None,
        }
    }
}

#[class(wraps = api::MeasurementDiagnostic)]
impl MeasurementDiagnostic {
    fn selection(&self) -> Option<usize> {
        self.selection
    }
    fn kind(&self) -> api::MeasurementDiagnosticKind {
        self.kind
    }
    fn message(&self) -> String {
        self.message.clone()
    }
}

#[enumeration(wraps = api::MeasurementStatus)]
pub enum MeasurementStatus {
    ClosedForm,
    Estimated,
    EstimatedTargetMet,
    WorkLimit,
    Unavailable,
    Unbounded,
    Unchecked,
    Incomplete,
}

#[enumeration(wraps = api::MeasurementField)]
pub enum MeasurementField {
    Length,
    Area,
    Volume,
    SignedVolume,
    CentreX,
    CentreY,
    CentreZ,
    Radius,
    Diameter,
    MajorRadius,
    MinorRadius,
    IncludedAngle,
    MinimumRadius,
    MaximumRadius,
    ExtentX,
    ExtentY,
    ExtentZ,
    AxialSpan,
    AngularCoverage,
    Inward,
    MinimumDistance,
    MaximumDistance,
    PlaneSeparation,
    AxisSeparation,
    CentreDistance,
    AxialOffset,
    RadiusDifference,
    Angle,
    DeltaX,
    DeltaY,
    DeltaZ,
    VertexCount,
    EdgeCount,
    FaceCount,
    ShellCount,
}

#[enumeration(wraps = api::MeasurementShapeKind)]
pub enum MeasurementShapeKind {
    Point,
    Axis,
    Plane,
    Part,
    Line,
    Circle,
    Ellipse,
    Helix,
    Polyline,
    Nurbs,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    Extrusion,
    Revolution,
    Loft,
    Sweep,
    Helicoid,
    Offset,
    Mesh,
    Other,
}

#[enumeration(wraps = api::MeasurementDiagnosticKind)]
pub enum MeasurementDiagnosticKind {
    MissingOccurrence,
    MissingEntity,
    InvalidParameter,
    Domain,
    IntegrationLimit,
    SearchLimit,
    Empty,
    UncheckedSolid,
}

#[cfg(any(feature = "python", feature = "js"))]
pub(crate) fn measurement_slot_required() -> api::ModelError {
    api::ModelError::new(
        api::ErrorKind::InvalidArgument,
        "measure",
        "use MeasurementSelection with an explicit input slot when measuring multiple inputs",
    )
}

pub(crate) type MeasurementPairs = Vec<[usize; 2]>;

pub(crate) fn measurement_settings(
    settings: Option<&api::MeasurementSettings>,
    pairs: Option<MeasurementPairs>,
) -> api::MeasurementSettings {
    let mut settings = settings.cloned().unwrap_or_default();
    if pairs.is_some() {
        settings.pairs = pairs;
    }
    settings
}

#[cfg(feature = "js")]
pub(crate) fn js_pairs(pairs: &js_sys::Array) -> Result<MeasurementPairs, wasm_bindgen::JsValue> {
    let invalid = || {
        crate::__js::error(api::ModelError::new(
            api::ErrorKind::InvalidArgument,
            "measure",
            "a pair needs two selection indices",
        ))
    };
    pairs
        .iter()
        .map(|pair| {
            use wasm_bindgen::JsCast as _;
            let pair = pair.dyn_into::<js_sys::Array>().map_err(|_| invalid())?;
            if pair.length() != 2 {
                return Err(invalid());
            }
            let index = |i| {
                crate::__convert::count("measure", pair.get(i).as_f64().ok_or_else(invalid)?)
                    .map_err(crate::__js::error)
            };
            Ok([index(0)?, index(1)?])
        })
        .collect()
}
