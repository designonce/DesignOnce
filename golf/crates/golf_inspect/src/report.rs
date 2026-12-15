/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::Curvature;
use golf_core::geometry::inspection::Parameter;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::VertexKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;

/// How a [`Measurement`] was found, and how far its value can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Computed by a formula from the geometry's own dimensions, such as a circle's radius or a
    /// count of faces.
    ClosedForm,
    /// A numerical estimate, with no proof of its accuracy. Its
    /// [`estimated_error`](Measurement::estimated_error) may be `None`.
    Estimated,
    /// A numerical estimate whose [`estimated_error`](Measurement::estimated_error) is within the
    /// target that [`Options::target`](crate::Options::target) gives for its value.
    EstimatedTargetMet,
    /// The request's search limit ([`Options::search_limit`](crate::Options::search_limit)) was
    /// reached, so the value is the best found before it, or `None` when none was found or it was
    /// not finite.
    WorkLimit,
    /// No value was found, or the value found was not finite, with no search or integration limit
    /// reached and no geometry missing.
    Unavailable,
    /// A maximum distance to a selection that has no end, such as an axis or a plane.
    Unbounded,
    /// A [`SignedVolume`](Field::SignedVolume) of a part that the caller did not state is a solid
    /// ([`Occurrence::trusted_solid`](crate::Occurrence::trusted_solid)).
    Unchecked,
    /// Part of the geometry is missing from the value: a selection failed, a face could not be
    /// measured, a face integration limit was reached, or a search for a farthest point may have
    /// missed a greater distance.
    Incomplete,
}

/// What a [`Measurement`] measures. [`Measurement::unit`] gives its unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// The length of an edge, in millimetres; in [`Report::totals`], of all selected edges.
    Length,
    /// The area of a face or of all a part's faces, in square millimetres; in [`Report::totals`],
    /// of all selected faces.
    Area,
    /// The volume of a part the caller states is a solid, in cubic millimetres; in
    /// [`Report::totals`], of all selected parts.
    Volume,
    /// The integral of a part's boundary, in cubic millimetres, for a part not stated to be a
    /// solid. It equals the volume only when the part is closed, faces outward and has its shells
    /// correctly nested; inspection does not check this.
    SignedVolume,
    /// The x coordinate of the centroid of a face's area, or of a solid's volume, in millimetres.
    CentreX,
    /// The y coordinate of the centroid of a face's area, or of a solid's volume, in millimetres.
    CentreY,
    /// The z coordinate of the centroid of a face's area, or of a solid's volume, in millimetres.
    CentreZ,
    /// The radius of a circle, cylinder or sphere, in millimetres.
    Radius,
    /// The diameter of a circle, cylinder or sphere, in millimetres.
    Diameter,
    /// The larger radius of an ellipse, or the distance from a torus's axis to the centre of its
    /// tube, in millimetres.
    MajorRadius,
    /// The smaller radius of an ellipse, or the radius of a torus's tube, in millimetres.
    MinorRadius,
    /// The angle between opposite sides of a cone, twice its half angle, in degrees.
    IncludedAngle,
    /// The smallest distance from a cone's axis to the face, in millimetres.
    MinimumRadius,
    /// The largest distance from a cone's axis to the face, in millimetres.
    MaximumRadius,
    /// The size of a face along its surface's x axis, or of a part along the part's x axis, in
    /// millimetres.
    ExtentX,
    /// The size of a face along its surface's y axis, or of a part along the part's y axis, in
    /// millimetres.
    ExtentY,
    /// The size of a face along its surface's z axis, or of a part along the part's z axis, in
    /// millimetres. A plane face has none.
    ExtentZ,
    /// The size of a cylinder or cone face along its axis, in millimetres.
    AxialSpan,
    /// The angle a circular edge or a face covers about its axis, in degrees.
    AngularCoverage,
    /// Whether a cylinder face points towards its axis, as a hole does: 1 when it does, 0 when it
    /// points away.
    Inward,
    /// The smallest distance between two selections' boundaries, in millimetres.
    MinimumDistance,
    /// The largest distance between two selections, in millimetres. Found only when
    /// [`Options::maximum`](crate::Options::maximum) is set.
    MaximumDistance,
    /// The distance between two planes within the angular tolerance of parallel, in millimetres.
    /// The midpoint of the planes' origins is projected onto each plane, and this is the distance
    /// between the two projections.
    PlaneSeparation,
    /// The distance between two axes, in millimetres: their perpendicular distance when they are
    /// parallel, otherwise the distance between their nearest points.
    AxisSeparation,
    /// The distance between two centres, such as points, sphere centres or the centres of circles,
    /// in millimetres.
    CentreDistance,
    /// The distance along the first axis between two axes that are the same line within the
    /// tolerances, in millimetres.
    AxialOffset,
    /// The first selection's radius minus the second's, for two that share an axis, in millimetres.
    RadiusDifference,
    /// The angle between two selections' directions, from 0 to 90 degrees. A plane's direction is
    /// its normal, and an axis's or a circle's is along the axis.
    Angle,
    /// The x component of the vector from the first point of the minimum distance to the second, in
    /// millimetres, in the first selection's frame.
    DeltaX,
    /// The y component of the vector from the first point of the minimum distance to the second, in
    /// millimetres, in the first selection's frame.
    DeltaY,
    /// The z component of the vector from the first point of the minimum distance to the second, in
    /// millimetres, in the first selection's frame.
    DeltaZ,
    /// The number of vertices in a part.
    VertexCount,
    /// The number of edges in a part.
    EdgeCount,
    /// The number of faces in a part.
    FaceCount,
    /// The number of shells in a part.
    ShellCount,
}

/// The kind of geometry an [`Item`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    /// A point: a vertex, a picked point on an edge or face, or a free point.
    Point,
    /// An infinite line given as a datum.
    Axis,
    /// A plane, given as a datum or as a face's surface.
    Plane,
    /// A whole part.
    Part,
    /// A straight line.
    Line,
    /// A circle or circular arc.
    Circle,
    /// An ellipse or elliptical arc.
    Ellipse,
    /// A helix or spiral.
    Helix,
    /// A chain of straight segments.
    Polyline,
    /// A NURBS curve or surface.
    Nurbs,
    /// A cylinder.
    Cylinder,
    /// A cone.
    Cone,
    /// A sphere.
    Sphere,
    /// A torus.
    Torus,
    /// A surface made by moving a curve along a straight line.
    Extrusion,
    /// A surface made by turning a curve about an axis.
    Revolution,
    /// A surface through a series of section curves.
    Loft,
    /// A surface made by moving a curve along a path.
    Sweep,
    /// A surface made by turning a curve about an axis while it moves along the axis.
    Helicoid,
    /// A surface at a constant distance from another surface.
    Offset,
    /// A surface given as triangles.
    Mesh,
    /// Any other curve, a curve placed on a surface, or a free curve of more than one piece.
    Other,
}

/// A vertex, edge or face of a part, by its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entity {
    /// A vertex.
    Vertex(VertexKey),
    /// An edge.
    Edge(EdgeKey),
    /// A face.
    Face(FaceKey),
}

/// One of the two points a distance or relation is measured between.
#[derive(Clone, Debug, PartialEq)]
pub struct Witness {
    /// The [`Selection::id`](crate::Selection::id) of the selection the point belongs to.
    pub selection: usize,
    /// The [`Occurrence::id`](crate::Occurrence::id) of the selection, or `None` for a datum or
    /// free curve in the report's frame.
    pub occurrence: Option<usize>,
    /// The vertex, edge or face the point is on, or `None` for a datum or free curve.
    pub entity: Option<Entity>,
    /// The point in its occurrence's part coordinates, in millimetres.
    pub local: Point3,
    /// The point in the report's frame, in millimetres.
    pub point: Point3,
    /// Where the point is on its geometry: an edge or face parameter, a mesh triangle, or
    /// [`Parameter::Datum`] for a point made from a datum.
    pub parameter: Parameter,
    /// Whether the point is made from the selections' centres, axes or planes for a relation,
    /// rather than found on the geometry.
    pub derived: bool,
    /// The [tolerance](golf_core::part#terms) of the vertex, edge or face, in millimetres, or
    /// `None` where there is no entity.
    pub tolerance: Option<f64>,
}

/// One measured value, with how it was found and where.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    /// What is measured.
    pub field: Field,
    /// The value, in [`unit`](Self::unit), or `None` when none was found or it was not finite.
    pub value: Option<f64>,
    /// In this field's units, an estimate rather than a proof.
    pub estimated_error: Option<f64>,
    /// How the value was found.
    pub status: Status,
    /// The [`Selection::id`](crate::Selection::id)s the value is measured from.
    pub sources: Vec<usize>,
    /// The points a distance or relation is measured between, one per selection, or empty.
    pub witnesses: Vec<Witness>,
}

impl Measurement {
    /// The unit of [`value`](Self::value): `"mm"`, `"mm²"`, `"mm³"`, `"°"`, `"count"` or
    /// `"unitless"`.
    pub fn unit(&self) -> &'static str {
        match self.field {
            Field::Area => "mm²",
            Field::Volume | Field::SignedVolume => "mm³",
            Field::Angle | Field::IncludedAngle | Field::AngularCoverage => "°",
            Field::Inward => "unitless",
            Field::VertexCount | Field::EdgeCount | Field::FaceCount | Field::ShellCount => "count",
            Field::Length
            | Field::CentreX
            | Field::CentreY
            | Field::CentreZ
            | Field::Radius
            | Field::Diameter
            | Field::MajorRadius
            | Field::MinorRadius
            | Field::MinimumRadius
            | Field::MaximumRadius
            | Field::ExtentX
            | Field::ExtentY
            | Field::ExtentZ
            | Field::AxialSpan
            | Field::MinimumDistance
            | Field::MaximumDistance
            | Field::PlaneSeparation
            | Field::AxisSeparation
            | Field::CentreDistance
            | Field::AxialOffset
            | Field::RadiusDifference
            | Field::DeltaX
            | Field::DeltaY
            | Field::DeltaZ => "mm",
        }
    }

    /// A non-finite `value` gives no value and [`Status::Unavailable`], unless `status` is
    /// [`Status::WorkLimit`] or [`Status::Incomplete`], which say why it is missing.
    pub(crate) fn new(field: Field, value: f64, status: Status, sources: Vec<usize>) -> Self {
        Self {
            field,
            value: value.is_finite().then_some(value),
            estimated_error: None,
            status: if value.is_finite() || matches!(status, Status::WorkLimit | Status::Incomplete)
            {
                status
            } else {
                Status::Unavailable
            },
            sources,
            witnesses: Vec::new(),
        }
    }
    pub(crate) fn unavailable(field: Field, status: Status, sources: Vec<usize>) -> Self {
        Self {
            field,
            value: None,
            estimated_error: None,
            status,
            sources,
            witnesses: Vec::new(),
        }
    }
}

/// Why a [`Diagnostic`] was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticKind {
    /// The selection names an occurrence that is not in the request, or names an entity with no
    /// occurrence.
    MissingOccurrence,
    /// The selection's vertex, edge or face key does not resolve in its part.
    MissingEntity,
    /// A point or curve range is outside its edge's range, face's trim or curve's span, or a datum
    /// is not finite or has a zero direction.
    InvalidParameter,
    /// A face's trimmed domain or its integrals could not be computed.
    Domain,
    /// The face integration limit,
    /// [`Options::integration_limit`](crate::Options::integration_limit), was reached.
    IntegrationLimit,
    /// The request's search limit ([`Options::search_limit`](crate::Options::search_limit)) was
    /// reached. This diagnostic names no selection.
    SearchLimit,
    /// The selection resolved but holds no geometry to measure.
    Empty,
    /// A part's volume is a [`SignedVolume`](Field::SignedVolume), because the caller did not state
    /// the part is a solid.
    UncheckedSolid,
}

/// A problem with one selection, or with the whole request, that did not stop the report.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    /// `None` for a diagnostic of the whole request.
    pub selection: Option<usize>,
    /// The kind of problem.
    pub kind: DiagnosticKind,
    /// A description for a person to read.
    pub message: String,
}

/// The properties of one selection. Points and directions are in the report's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The [`Selection::id`](crate::Selection::id) this item describes.
    pub selection: usize,
    /// The kind of geometry, or `None` when the selection is not valid or
    /// [`Options::properties`](crate::Options::properties) is off.
    pub kind: Option<ShapeKind>,
    /// The values that apply to this kind of geometry, such as a length, radius or area.
    pub measurements: Vec<Measurement>,
    /// A point that places the geometry, in millimetres: a point's position, a datum's or plane
    /// face's origin, a sphere's or circle's centre, or a point on a face's or edge's axis.
    pub position: Option<Point3>,
    /// The start and end points of an edge or free curve, in millimetres, or empty.
    pub endpoints: Vec<Point3>,
    /// A direction: a datum's or a face's axis, a plane face's outward normal, a circle's axis, or
    /// the unit normal or tangent at a picked point. `None` where none applies.
    pub direction: Option<Vector3>,
    /// Which way a face bends, or `None` for other geometry or where it is not known.
    pub curvature: Option<Curvature>,
    /// Input record tolerance in millimetres, separate from numerical error.
    pub tolerance: Option<f64>,
}

/// The distances and relations between two selections.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    /// The [`Selection::id`](crate::Selection::id)s of the two selections, in the order measured.
    pub selections: [usize; 2],
    /// The distances, their coordinate deltas and the relations that apply, such as
    /// [`Angle`](Field::Angle) or [`AxisSeparation`](Field::AxisSeparation).
    pub measurements: Vec<Measurement>,
}

/// The result of [`inspect`](crate::inspect): properties, totals, pair measurements and
/// diagnostics.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// One item per selection, in selection order.
    pub items: Vec<Item>,
    /// The total [`Length`](Field::Length), [`Area`](Field::Area) and [`Volume`](Field::Volume)
    /// of the selections, each edge or face of an occurrence counted once.
    pub totals: Vec<Measurement>,
    /// One entry per pair of selections measured.
    pub pairs: Vec<Pair>,
    /// The problems found, for single selections or the whole request.
    pub diagnostics: Vec<Diagnostic>,
    /// The search steps used, of [`Options::search_limit`](crate::Options::search_limit).
    pub search_used: usize,
    /// The face integrations made, of
    /// [`Options::integration_limit`](crate::Options::integration_limit).
    pub integrations: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_finite_value_keeps_the_reason_it_is_missing() {
        for status in [Status::WorkLimit, Status::Incomplete] {
            let m = Measurement::new(Field::Area, f64::NAN, status, vec![0]);
            assert_eq!((m.value, m.status), (None, status));
        }
        let m = Measurement::new(Field::Area, f64::INFINITY, Status::Estimated, vec![0]);
        assert_eq!((m.value, m.status), (None, Status::Unavailable));
    }
}
