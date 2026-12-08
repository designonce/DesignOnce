/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api as api;
use golf::modelling_api::EntityId;
use golf::modelling_api::Point2;
use golf::modelling_api::Point3;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;

#[class(wraps = api::Inspection, mutable)]
impl Inspection {
    #[bind(constructor)]
    fn new() -> api::Inspection {
        api::Inspection::new()
    }
    fn add_part(&mut self, part: &api::Part, placement: &api::Location) -> usize {
        self.add_part(part, *placement)
    }
    fn trust_solid(&mut self, occurrence: usize) -> api::Result<()> {
        self.trust_solid(occurrence)
    }
    fn part(&mut self, occurrence: usize) -> api::Result<usize> {
        self.part(occurrence)
    }
    fn entity(&mut self, occurrence: usize, entity: EntityId) -> api::Result<usize> {
        self.entity(occurrence, entity)
    }
    fn edge_point(&mut self, occurrence: usize, entity: EntityId, u: f64) -> api::Result<usize> {
        self.edge_point(occurrence, entity, u)
    }
    fn face_point(
        &mut self,
        occurrence: usize,
        entity: EntityId,
        uv: Point2,
    ) -> api::Result<usize> {
        self.face_point(occurrence, entity, uv)
    }
    fn point(&mut self, point: Point3, occurrence: Option<usize>) -> usize {
        self.point(point, occurrence)
    }
    fn axis(&mut self, axis: &api::Axis, occurrence: Option<usize>) -> usize {
        self.axis(axis, occurrence)
    }
    fn plane(&mut self, plane: &api::Plane, occurrence: Option<usize>) -> usize {
        self.plane(plane, occurrence)
    }
    fn path(&mut self, path: &api::Path, occurrence: Option<usize>) -> api::Result<usize> {
        self.path(path, occurrence)
    }
    /// Increments left out keep their current values.
    fn precision(
        &mut self,
        significant_figures: u32,
        length_increment: Option<f64>,
        area_increment: Option<f64>,
        volume_increment: Option<f64>,
        angle_increment: Option<f64>,
    ) {
        let options = &mut self.options;
        options.significant_figures = significant_figures;
        [
            (&mut options.length_increment, length_increment),
            (&mut options.area_increment, area_increment),
            (&mut options.volume_increment, volume_increment),
            (&mut options.angle_increment, angle_increment),
        ]
        .into_iter()
        .for_each(|(slot, value)| {
            if let Some(value) = value {
                *slot = value;
            }
        });
    }
    fn limits(&mut self, search: usize, integration: usize) {
        self.options.search_limit = search;
        self.options.integration_limit = integration;
    }
    fn properties(&mut self, enabled: bool, #[bind(default = true)] integrals: bool) {
        self.options.properties = enabled;
        self.options.integrals = integrals;
    }
    fn relations(&mut self, distance_tolerance: f64, angular_tolerance: f64) {
        self.options.relation_tolerance = distance_tolerance;
        self.options.angular_tolerance = angular_tolerance;
    }
    fn maximum(&mut self, enabled: bool) {
        self.options.maximum = enabled;
    }
    fn pair(&mut self, first: usize, second: usize) {
        self.options
            .pairs
            .get_or_insert_with(Vec::new)
            .push([first, second]);
    }
    fn clear_pairs(&mut self) {
        self.options.pairs = Some(Vec::new());
    }
    fn run(&self) -> api::Result<api::InspectionReport> {
        self.run()
    }
}

#[class(wraps = api::InspectionReport)]
impl InspectionReport {
    fn items(&self) -> Vec<api::InspectionItem> {
        self.items.clone()
    }
    fn totals(&self) -> Vec<api::InspectionMeasurement> {
        self.totals.clone()
    }
    fn pairs(&self) -> Vec<api::InspectionPair> {
        self.pairs.clone()
    }
    fn diagnostics(&self) -> Vec<api::InspectionDiagnostic> {
        self.diagnostics.clone()
    }
    fn search_used(&self) -> usize {
        self.search_used
    }
    fn integrations(&self) -> usize {
        self.integrations
    }
}

#[class(wraps = api::InspectionItem)]
impl InspectionItem {
    fn selection(&self) -> usize {
        self.selection
    }
    fn kind(&self) -> Option<api::InspectionShapeKind> {
        self.kind
    }
    fn measurements(&self) -> Vec<api::InspectionMeasurement> {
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

#[class(wraps = api::InspectionPair)]
impl InspectionPair {
    fn selections(&self) -> Vec<usize> {
        self.selections.to_vec()
    }
    fn measurements(&self) -> Vec<api::InspectionMeasurement> {
        self.measurements.clone()
    }
}

#[class(wraps = api::InspectionMeasurement)]
impl InspectionMeasurement {
    fn field(&self) -> api::InspectionField {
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
    fn status(&self) -> api::InspectionStatus {
        self.status
    }
    fn sources(&self) -> Vec<usize> {
        self.sources.clone()
    }
    fn witnesses(&self) -> Vec<api::InspectionWitness> {
        self.witnesses.clone()
    }
}

#[class(wraps = api::InspectionWitness)]
impl InspectionWitness {
    fn selection(&self) -> usize {
        self.selection
    }
    fn occurrence(&self) -> Option<usize> {
        self.occurrence
    }
    fn entity(&self) -> Option<EntityId> {
        self.entity.map(|e| match e {
            golf::inspect::Entity::Vertex(k) => k.into(),
            golf::inspect::Entity::Edge(k) => k.into(),
            golf::inspect::Entity::Face(k) => k.into(),
        })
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

#[class(wraps = api::InspectionDiagnostic)]
impl InspectionDiagnostic {
    fn selection(&self) -> Option<usize> {
        self.selection
    }
    fn kind(&self) -> api::InspectionDiagnosticKind {
        self.kind
    }
    fn message(&self) -> String {
        self.message.clone()
    }
}

#[enumeration(wraps = api::InspectionStatus)]
pub enum InspectionStatus {
    ClosedForm,
    Estimated,
    EstimatedTargetMet,
    WorkLimit,
    Unavailable,
    Unbounded,
    Unchecked,
    Incomplete,
}

#[enumeration(wraps = api::InspectionField)]
pub enum InspectionField {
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

#[enumeration(wraps = api::InspectionShapeKind)]
pub enum InspectionShapeKind {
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
    Offset,
    Mesh,
    Other,
}

#[enumeration(wraps = api::InspectionDiagnosticKind)]
pub enum InspectionDiagnosticKind {
    MissingOccurrence,
    MissingEntity,
    InvalidParameter,
    Domain,
    IntegrationLimit,
    SearchLimit,
    Empty,
    UncheckedSolid,
}
