/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
pub use golf_inspect::Diagnostic as MeasurementDiagnostic;
pub use golf_inspect::DiagnosticKind as MeasurementDiagnosticKind;
pub use golf_inspect::Field as MeasurementField;
use golf_inspect::FreeCurve;
use golf_inspect::Occurrence;
pub use golf_inspect::Options as MeasurementSettings;
use golf_inspect::Selection;
pub use golf_inspect::ShapeKind as MeasurementShapeKind;
pub use golf_inspect::Status as MeasurementStatus;
use golf_inspect::Target;

use crate::Axis;
use crate::EntityHandle;
use crate::ErrorKind;
use crate::Location;
use crate::ModelError;
use crate::ModellingBody;
use crate::ModellingEdge;
use crate::ModellingFace;
use crate::ModellingVertex;
use crate::OccurrenceRef;
use crate::Part;
use crate::Path;
use crate::Plane;
use crate::Point2;
use crate::Point3;
use crate::Result;
use crate::Vector3;

const OP: &str = "measure";

/// One placed definition borrowed for a measurement.
#[derive(Clone, Copy, Debug)]
pub struct MeasurementInput<'a> {
    /// The geometry in definition coordinates.
    pub part: &'a Part,
    /// The transform from definition coordinates to report coordinates.
    pub location: Location,
    /// The occurrence identity to carry on witnesses from this input.
    pub occurrence_ref: Option<&'a OccurrenceRef>,
    /// The selected bodies. `None` uses the part's product.
    pub bodies: Option<&'a [ModellingBody]>,
    /// Whether the selected geometry is closed, outward and correctly nested.
    pub trusted_solid: bool,
}

impl<'a> MeasurementInput<'a> {
    /// Borrows a part in its own coordinates and measures its product.
    pub fn new(part: &'a Part) -> Self {
        Self {
            part,
            location: Location::IDENTITY,
            occurrence_ref: None,
            bodies: None,
            trusted_solid: false,
        }
    }
}

/// The input definitions and settings for one measurement.
#[derive(Clone, Debug, Default)]
pub struct MeasurementOptions<'a> {
    /// Parts and placements indexed by the selections for this call.
    pub inputs: Vec<MeasurementInput<'a>>,
    /// Pair order, precision, tolerances and work limits.
    pub settings: MeasurementSettings,
}

/// Geometry to measure in an input or in the report's coordinate frame.
#[derive(Clone, Debug)]
pub enum MeasurementTarget {
    /// The geometry selected by the input's product or body subset.
    Part,
    /// A tracked vertex.
    Vertex(ModellingVertex),
    /// A tracked edge.
    Edge(ModellingEdge),
    /// A tracked face.
    Face(ModellingFace),
    /// A point on an edge, at the curve's own parameter.
    EdgePoint(ModellingEdge, f64),
    /// A point on a face, at the surface's own parameters.
    FacePoint(ModellingFace, Point2),
    /// An explicit point in millimetres.
    Point(Point3),
    /// An infinite axis.
    Axis(Axis),
    /// An infinite plane.
    Plane(Plane),
    /// The curves of a standalone path.
    Path(Path),
}

impl MeasurementTarget {
    fn resolve(&self, input: Option<&MeasurementInput<'_>>) -> Result<Target> {
        let part = || {
            input
                .map(|input| input.part)
                .ok_or_else(|| ModelError::invalid(OP, "the target needs a part input"))
        };
        Ok(match self {
            Self::Part => {
                part()?;
                Target::Part
            }
            Self::Vertex(v) => Target::Vertex(v.key_at(part()?, OP)?),
            Self::Edge(e) => Target::Edge(e.key_at(part()?, OP)?),
            Self::Face(f) => Target::Face(f.key_at(part()?, OP)?),
            Self::EdgePoint(edge, u) => Target::EdgePoint {
                edge: edge.key_at(part()?, OP)?,
                u: Umm(*u),
            },
            Self::FacePoint(face, uv) => Target::FacePoint {
                face: face.key_at(part()?, OP)?,
                uv: UVmm(*uv),
            },
            Self::Point(point) => Target::Point(*point),
            Self::Axis(axis) => Target::Axis(*axis),
            Self::Plane(plane) => Target::Plane {
                origin: plane.origin(),
                normal: plane.z_dir(),
            },
            Self::Path(path) => Target::Curve(FreeCurve {
                pieces: path.space_curves().map_err(|e| e.during(OP))?.into(),
            }),
        })
    }
}

/// One target and its coordinate frame.
#[derive(Clone, Debug)]
pub struct MeasurementSelection {
    /// The target to measure.
    pub target: MeasurementTarget,
    /// The input slot, or `None` for a world-space datum.
    pub occurrence: Option<usize>,
}

/// Measures selections in order using the parts borrowed for this call.
///
/// # Errors
///
/// Invalid input slots or settings, or entity resolution errors such as
/// [`WrongPart`](ErrorKind::WrongPart), [`NotFound`](ErrorKind::NotFound) and
/// [`Ambiguous`](ErrorKind::Ambiguous).
pub fn measure(
    selections: &[MeasurementSelection],
    options: Option<&MeasurementOptions<'_>>,
) -> Result<MeasurementReport> {
    let defaults = MeasurementOptions::default();
    let options = options.unwrap_or(&defaults);
    let scopes = options
        .inputs
        .iter()
        .map(|input| {
            input
                .bodies
                .map(|bodies| input.part.with_only_bodies(bodies))
                .transpose()
                .map_err(|e| e.during(OP))
        })
        .collect::<Result<Vec<_>>>()?;
    let occurrences = options
        .inputs
        .iter()
        .zip(&scopes)
        .enumerate()
        .map(|(id, (input, scope))| {
            Ok(Occurrence {
                id,
                part: match scope {
                    Some(part) => part,
                    None => input.part.product_part_for(OP)?,
                }
                .part(),
                placement: *input.location.pose().raw(),
                trusted_solid: input.trusted_solid,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let selections = selections
        .iter()
        .enumerate()
        .map(|(id, selection)| {
            let input = selection
                .occurrence
                .map(|slot| {
                    options.inputs.get(slot).ok_or_else(|| {
                        ModelError::invalid(OP, format!("unknown input slot {slot}"))
                    })
                })
                .transpose()?;
            let target = selection.target.resolve(input)?;
            if let (Some(slot), Some(entity)) = (selection.occurrence, target.entity()) {
                entity.validate(occurrences[slot].part).map_err(|_| {
                    ModelError::new(
                        ErrorKind::NotFound,
                        OP,
                        "entity is outside the selected product",
                    )
                })?;
            }
            Ok(Selection {
                id,
                occurrence: selection.occurrence,
                target,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let report = golf_inspect::inspect(&occurrences, &selections, &options.settings)
        .map_err(|e| ModelError::invalid(OP, e.to_string()))?;
    Ok(MeasurementReport::from_inspection(report, &options.inputs))
}

impl Part {
    /// Measures targets in the part's own coordinates, using its product.
    ///
    /// # Errors
    ///
    /// The errors of [`measure`].
    pub fn measure(
        &self,
        targets: &[MeasurementTarget],
        settings: Option<&MeasurementSettings>,
    ) -> Result<MeasurementReport> {
        let selections = targets
            .iter()
            .cloned()
            .map(|target| MeasurementSelection {
                target,
                occurrence: Some(0),
            })
            .collect::<Vec<_>>();
        measure(
            &selections,
            Some(&MeasurementOptions {
                inputs: vec![MeasurementInput::new(self)],
                settings: settings.cloned().unwrap_or_default(),
            }),
        )
    }
}

/// A point used by a measurement, with its historical coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasurementWitness {
    /// The index of the selection that produced the point.
    pub selection: usize,
    /// The input slot for the point's coordinate frame.
    pub occurrence: Option<usize>,
    /// The occurrence identity supplied for that input.
    pub occurrence_ref: Option<OccurrenceRef>,
    /// The tracked face, edge or vertex where available.
    pub entity: Option<EntityHandle>,
    /// The coordinates in the input part, in millimetres.
    pub local: Point3,
    /// The coordinates in the report's frame, in millimetres.
    pub point: Point3,
    /// The parameter on an entity, or how the datum was obtained.
    pub parameter: golf_core::geometry::inspection::Parameter,
    /// Whether the point is derived from a centre, axis or plane.
    pub derived: bool,
    /// The record's tolerance in millimetres where available.
    pub tolerance: Option<f64>,
}

/// A measured value and its quality and provenance.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    /// The quantity measured.
    pub field: MeasurementField,
    /// The value when available, in [`unit`](Self::unit).
    pub value: Option<f64>,
    /// The estimated numerical error, in the value's unit.
    pub estimated_error: Option<f64>,
    /// How the result was obtained.
    pub status: MeasurementStatus,
    /// Indices of the selections measured.
    pub sources: Vec<usize>,
    /// Points where the value was measured.
    pub witnesses: Vec<MeasurementWitness>,
    unit: &'static str,
}

impl Measurement {
    /// The unit of the value.
    pub fn unit(&self) -> &'static str {
        self.unit
    }

    fn from_inspection(value: golf_inspect::Measurement, inputs: &[MeasurementInput<'_>]) -> Self {
        let unit = value.unit();
        let witnesses = value
            .witnesses
            .into_iter()
            .map(|w| {
                let input = w.occurrence.and_then(|slot| inputs.get(slot));
                let entity = input.zip(w.entity).and_then(|(input, entity)| {
                    let id = match entity {
                        golf_inspect::Entity::Face(k) => k.into(),
                        golf_inspect::Entity::Edge(k) => k.into(),
                        golf_inspect::Entity::Vertex(k) => k.into(),
                    };
                    input.part.debug_entity_by_record_key(id)
                });
                MeasurementWitness {
                    selection: w.selection,
                    occurrence: w.occurrence,
                    occurrence_ref: input.and_then(|input| input.occurrence_ref.cloned()),
                    entity,
                    local: w.local,
                    point: w.point,
                    parameter: w.parameter,
                    derived: w.derived,
                    tolerance: w.tolerance,
                }
            })
            .collect();
        Self {
            field: value.field,
            value: value.value,
            estimated_error: value.estimated_error,
            status: value.status,
            sources: value.sources,
            witnesses,
            unit,
        }
    }
}

/// The measured properties of one selection.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasurementItem {
    /// The selection's position in the request.
    pub selection: usize,
    /// The kind of resolved geometry, when available.
    pub kind: Option<MeasurementShapeKind>,
    /// The measurements for this selection.
    pub measurements: Vec<Measurement>,
    /// A point locating the geometry in report coordinates, in millimetres.
    pub position: Option<Point3>,
    /// An edge or path's endpoints in report coordinates, in millimetres.
    pub endpoints: Vec<Point3>,
    /// The direction of the geometry in report coordinates, when applicable.
    pub direction: Option<Vector3>,
    /// Which way a face bends, when known.
    pub curvature: Option<crate::Curvature>,
    /// The record's tolerance in millimetres, when available.
    pub tolerance: Option<f64>,
}

/// The distances and relations between two selections.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasurementPair {
    /// The two selection indices in the order measured.
    pub selections: [usize; 2],
    /// The measurements made for this pair.
    pub measurements: Vec<Measurement>,
}

/// The historical results of [`measure`].
#[derive(Clone, Debug, PartialEq)]
pub struct MeasurementReport {
    /// The properties of each selection, in request order.
    pub items: Vec<MeasurementItem>,
    /// The combined length, area and volume when available.
    pub totals: Vec<Measurement>,
    /// The pair measurements, in request order.
    pub pairs: Vec<MeasurementPair>,
    /// Problems encountered during measurement.
    pub diagnostics: Vec<MeasurementDiagnostic>,
    /// The number of search steps used.
    pub search_used: usize,
    /// The number of face integrations made.
    pub integrations: usize,
}

impl MeasurementReport {
    fn from_inspection(report: golf_inspect::Report, inputs: &[MeasurementInput<'_>]) -> Self {
        let convert = |values: Vec<_>| {
            values
                .into_iter()
                .map(|value| Measurement::from_inspection(value, inputs))
                .collect()
        };
        Self {
            items: report
                .items
                .into_iter()
                .map(|item| MeasurementItem {
                    selection: item.selection,
                    kind: item.kind,
                    measurements: convert(item.measurements),
                    position: item.position,
                    endpoints: item.endpoints,
                    direction: item.direction,
                    curvature: item.curvature,
                    tolerance: item.tolerance,
                })
                .collect(),
            totals: convert(report.totals),
            pairs: report
                .pairs
                .into_iter()
                .map(|pair| MeasurementPair {
                    selections: pair.selections,
                    measurements: convert(pair.measurements),
                })
                .collect(),
            diagnostics: report.diagnostics,
            search_used: report.search_used,
            integrations: report.integrations,
        }
    }

    fn pair_field(&self, field: MeasurementField) -> Result<&Measurement> {
        let pair = match self.pairs.as_slice() {
            [pair] => pair,
            [] => {
                return Err(ModelError::new(
                    ErrorKind::NotFound,
                    OP,
                    "the report has no pair",
                ));
            }
            _ => {
                return Err(ModelError::new(
                    ErrorKind::Ambiguous,
                    OP,
                    "the report has several pairs",
                ));
            }
        };
        let mut fields = pair.measurements.iter().filter(|m| m.field == field);
        let value = fields.next().ok_or_else(|| missing_value(field))?;
        if fields.next().is_some() {
            return Err(ModelError::new(
                ErrorKind::Ambiguous,
                OP,
                format!("several {field:?} measurements"),
            ));
        }
        if value.value.is_none() {
            return Err(missing_value(field));
        }
        Ok(value)
    }

    /// The minimum distance in millimetres, for a report with one pair.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) for a missing value or pair, or
    /// [`Ambiguous`](ErrorKind::Ambiguous) for several pairs or matching fields.
    pub fn minimum_distance(&self) -> Result<f64> {
        self.pair_field(MeasurementField::MinimumDistance)?
            .value
            .ok_or_else(|| missing_value(MeasurementField::MinimumDistance))
    }

    /// The two closest points in report coordinates, in pair order, for a report with one pair.
    ///
    /// # Errors
    ///
    /// The errors of [`minimum_distance`](Self::minimum_distance), or
    /// [`NotFound`](ErrorKind::NotFound) when the witness points are absent.
    pub fn minimum_distance_points(&self) -> Result<[Point3; 2]> {
        let measurement = self.pair_field(MeasurementField::MinimumDistance)?;
        match measurement.witnesses.as_slice() {
            [first, second] => Ok([first.point, second.point]),
            _ => Err(ModelError::new(
                ErrorKind::NotFound,
                OP,
                "the minimum distance has no witness pair",
            )),
        }
    }

    /// The angle in degrees, for a report with one pair supporting an angle.
    ///
    /// # Errors
    ///
    /// The errors of [`minimum_distance`](Self::minimum_distance).
    pub fn angle(&self) -> Result<f64> {
        self.pair_field(MeasurementField::Angle)?
            .value
            .ok_or_else(|| missing_value(MeasurementField::Angle))
    }
}

fn missing_value(field: MeasurementField) -> ModelError {
    ModelError::new(
        ErrorKind::NotFound,
        OP,
        format!("the pair has no {field:?} value"),
    )
}

impl crate::AssemblyModel {
    /// Measures selections in the assembly's frame. Each input slot names a part occurrence.
    ///
    /// # Errors
    ///
    /// The errors of [`measure`] and [`AssemblyModel::resolve_occurrence`](crate::AssemblyModel::resolve_occurrence).
    pub fn measure(
        &self,
        selections: &[MeasurementSelection],
        occurrences: &[OccurrenceRef],
        settings: Option<&MeasurementSettings>,
    ) -> Result<MeasurementReport> {
        let placed = occurrences
            .iter()
            .map(|reference| {
                let (definition, location, bodies) = self.resolve_occurrence(reference)?;
                let part = &*self.parts[definition];
                let bodies = bodies
                    .map(|bodies| {
                        bodies
                            .iter()
                            .map(|body| ModellingBody::from_chosen_in(*body, part))
                            .collect::<Result<Vec<_>>>()
                    })
                    .transpose()?;
                Ok((part, location, bodies))
            })
            .collect::<Result<Vec<_>>>()?;
        let inputs = placed
            .iter()
            .zip(occurrences)
            .map(|((part, location, bodies), reference)| MeasurementInput {
                part,
                location: *location,
                occurrence_ref: Some(reference),
                bodies: bodies.as_deref(),
                trusted_solid: false,
            })
            .collect();
        measure(
            selections,
            Some(&MeasurementOptions {
                inputs,
                settings: settings.cloned().unwrap_or_default(),
            }),
        )
    }
}
