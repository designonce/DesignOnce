/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::geometry::FaceMeasure;
use golf_core::geometry::Location;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::inspection;
use golf_core::geometry::inspection::RetainedGeometry as Geometry;
use golf_core::geometry::inspection::SearchBudget;
use golf_core::part::FaceDomain;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_spaces::Isometry3;

use crate::Diagnostic;
use crate::DiagnosticKind;
use crate::Entity;
use crate::Field;
use crate::InspectError;
use crate::Measurement;
use crate::Occurrence;
use crate::Options;
use crate::Pair;
use crate::Parameter;
use crate::Report;
use crate::Selection;
use crate::Status;
use crate::Target;
use crate::Witness;
use crate::properties;
use crate::relations;

pub(crate) struct Context<'a> {
    pub options: &'a Options,
    pub budget: SearchBudget,
    pub diagnostics: Vec<Diagnostic>,
    pub integrations: usize,
    pub measures: HashMap<(usize, FaceKey), Option<FaceMeasure>>,
}

impl Context<'_> {
    pub fn issue(&mut self, selection: usize, kind: DiagnosticKind, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic {
            selection: Some(selection),
            kind,
            message: message.into(),
        });
    }

    /// Whether the selection names a missing occurrence or entity, a changed entity, or an invalid
    /// parameter.
    pub fn invalid(&self, selection: usize) -> bool {
        self.diagnostics.iter().any(|d| {
            d.selection == Some(selection)
                && matches!(
                    d.kind,
                    DiagnosticKind::MissingOccurrence
                        | DiagnosticKind::MissingEntity
                        | DiagnosticKind::InvalidParameter
                )
        })
    }

    pub fn domain(
        &mut self,
        part: &Part,
        face: FaceKey,
        selection: usize,
    ) -> Option<std::sync::Arc<FaceDomain>> {
        let view = match part.face(face) {
            Ok(v) => v,
            Err(e) => {
                self.issue(selection, DiagnosticKind::MissingEntity, e.to_string());
                return None;
            }
        };
        match view.domain() {
            Ok(d) => Some(d),
            Err(e) => {
                self.issue(selection, DiagnosticKind::Domain, e.to_string());
                None
            }
        }
    }

    pub fn measure(&mut self, part: &Part, face: FaceKey, selection: usize) -> Option<FaceMeasure> {
        let key = (part as *const Part as usize, face);
        if let Some(measure) = self.measures.get(&key) {
            return measure.clone();
        }
        self.domain(part, face, selection)?;
        if self.integrations == self.options.integration_limit {
            self.issue(
                selection,
                DiagnosticKind::IntegrationLimit,
                "face integration limit reached",
            );
            return None;
        }
        self.integrations += 1;
        let measure = match part.face(face).map(|v| v.measure_local()) {
            Ok(Ok(m)) => Some(m),
            Ok(Err(e)) => {
                self.issue(selection, DiagnosticKind::Domain, e.to_string());
                None
            }
            Err(e) => {
                self.issue(selection, DiagnosticKind::MissingEntity, e.to_string());
                None
            }
        };
        self.measures.insert(key, measure.clone());
        measure
    }
}

#[derive(Clone)]
pub(crate) struct Primitive<'a> {
    /// Coordinates are local to the selection's occurrence.
    pub geometry: Geometry<'a>,
    pub entity: Option<Entity>,
}

pub(crate) struct Resolved<'a> {
    pub selection: Selection,
    pub part: Option<&'a Part>,
    pub placement: golf_spaces::Rigid<Isometry3>,
    /// The selection's body placement in its part: from the body's coordinates to the part's.
    pub part_from_local: golf_spaces::Rigid<Isometry3>,
    pub trusted: bool,
    pub primitives: Vec<Primitive<'a>>,
    pub complete: bool,
}

impl Resolved<'_> {
    pub fn relative_to(
        &self,
        frame: &Resolved<'_>,
    ) -> Result<golf_spaces::Rigid<Isometry3>, InspectError> {
        if self.placement == frame.placement {
            return Ok(golf_spaces::Rigid::IDENTITY);
        }
        let into_frame = frame.placement.rotation().inverse();
        golf_spaces::Rigid::new(Isometry3::from_parts(
            into_frame * (self.placement.translation() - frame.placement.translation()),
            into_frame * self.placement.rotation(),
        ))
        .map_err(|_| InspectError::RelativePlacement(frame.selection.id, self.selection.id))
    }

    pub fn tolerance(&self) -> Option<f64> {
        self.selection.target.entity()?.tolerance(self.part?).ok()
    }
}

fn resolve<'a>(
    occurrences: &HashMap<usize, (&Occurrence<'a>, golf_spaces::Rigid<Isometry3>)>,
    selection: &'a Selection,
    context: &mut Context<'_>,
) -> Result<Resolved<'a>, InspectError> {
    let occurrence = selection
        .occurrence
        .and_then(|id| occurrences.get(&id).copied());
    let mut result = Resolved {
        selection: selection.clone(),
        part: occurrence.map(|(o, _)| o.part),
        placement: occurrence.map_or(golf_spaces::Rigid::IDENTITY, |(_, pose)| pose),
        part_from_local: golf_spaces::Rigid::IDENTITY,
        trusted: occurrence.is_some_and(|(o, _)| o.trusted_solid),
        primitives: Vec::new(),
        complete: true,
    };
    if selection.occurrence.is_some() && occurrence.is_none() {
        context.issue(
            selection.id,
            DiagnosticKind::MissingOccurrence,
            "selection occurrence is absent",
        );
        result.complete = false;
        return Ok(result);
    }
    let geometry = match &selection.target {
        &Target::Point(p) if p.is_finite() => Some(Geometry::Point(p)),
        &Target::Axis(a) if a.origin().is_finite() && a.direction().is_finite() => {
            Some(Geometry::Axis(a))
        }
        &Target::Plane { origin, normal }
            if origin.is_finite()
                && normal.is_finite()
                && normal.length_squared().is_finite()
                && normal.length_squared() > 0. =>
        {
            Some(Geometry::Plane {
                origin,
                normal: normal.normalize(),
            })
        }
        Target::Point(_) | Target::Axis(_) | Target::Plane { .. } => {
            context.issue(
                selection.id,
                DiagnosticKind::InvalidParameter,
                "datum is not finite or has a zero direction",
            );
            None
        }
        Target::Curve(free) => {
            let inside = |curve: &SpaceCurve, u: Umm| {
                u.0.is_finite() && (curve.period().is_some() || (0. ..=curve.span()).contains(&u.0))
            };
            let valid = !free.pieces.is_empty()
                && free.pieces.iter().all(|(curve, (from, to))| {
                    from.0 <= to.0 && inside(curve, *from) && inside(curve, *to)
                });
            if !valid {
                context.issue(
                    selection.id,
                    DiagnosticKind::InvalidParameter,
                    "a curve range is not inside the curve's span",
                );
                result.complete = false;
                return Ok(result);
            }
            result
                .primitives
                .extend(free.pieces.iter().map(|(curve, range)| Primitive {
                    geometry: Geometry::Curve {
                        curve: curve.into(),
                        range: *range,
                        placement: golf_spaces::Rigid::IDENTITY,
                    },
                    entity: None,
                }));
            return Ok(result);
        }
        target => {
            let Some((owner, _)) = occurrence else {
                context.issue(
                    selection.id,
                    DiagnosticKind::MissingOccurrence,
                    "topology needs an explicit occurrence",
                );
                result.complete = false;
                return Ok(result);
            };
            let part = owner.part;
            if let Some(entity) = target.entity() {
                let key = match entity {
                    Entity::Vertex(k) => golf_core::geometry::Entity::Vertex(k),
                    Entity::Edge(k) => golf_core::geometry::Entity::Edge(k),
                    Entity::Face(k) => golf_core::geometry::Entity::Face(k),
                };
                match part.body_placement(key) {
                    Ok(frame) => {
                        result.part_from_local = frame.rigid();
                        result.placement = result
                            .placement
                            .compose(frame.rigid())
                            .map_err(|_| InspectError::Placement(owner.id))?;
                    }
                    Err(error) => {
                        context.issue(
                            selection.id,
                            DiagnosticKind::MissingEntity,
                            error.to_string(),
                        );
                        result.complete = false;
                        return Ok(result);
                    }
                }
            }
            match *target {
                Target::Vertex(k) => part
                    .vertex(k)
                    .ok()
                    .map(|r| Geometry::Point(r.point_local())),
                Target::Edge(k) => part.edge_record(k).ok().map(|r| Geometry::Curve {
                    curve: r.curve_local(),
                    range: r.range(),
                    placement: golf_spaces::Rigid::IDENTITY,
                }),
                Target::EdgePoint { edge, u } => {
                    let rec = part.edge(edge).ok();
                    if let Some(r) = rec
                        .filter(|r| u.0.is_finite() && r.range().0.0 <= u.0 && u.0 <= r.range().1.0)
                    {
                        Some(Geometry::Point(r.curve_local().point(u)))
                    } else {
                        context.issue(
                            selection.id,
                            DiagnosticKind::InvalidParameter,
                            "edge parameter is outside its selected range",
                        );
                        None
                    }
                }
                Target::FacePoint { face, uv } => {
                    let domain = context.domain(part, face, selection.id);
                    match (domain.as_deref(), part.face(face)) {
                        (Some(FaceDomain::Parametric(d)), Ok(rec)) if uv.0.is_finite() => {
                            let surface = rec.surface_local();
                            let uv = d.domain.in_period_window(surface.geometry.periods(), uv);
                            if d.domain.locate(uv, 0.) != Location::Outside {
                                result.selection.target = Target::FacePoint { face, uv };
                                Some(Geometry::Point(
                                    surface.isometry * surface.geometry.point(uv),
                                ))
                            } else {
                                context.issue(
                                    selection.id,
                                    DiagnosticKind::InvalidParameter,
                                    "face parameter is outside its trim",
                                );
                                None
                            }
                        }
                        _ => {
                            context.issue(
                                selection.id,
                                DiagnosticKind::InvalidParameter,
                                "face parameter is outside its trim or unavailable",
                            );
                            None
                        }
                    }
                }
                Target::Face(k) => {
                    add_face(&mut result, k, context);
                    return Ok(result);
                }
                Target::Part => {
                    part.faces()
                        .for_each(|(k, _)| add_face(&mut result, k, context));
                    return Ok(result);
                }
                _ => None,
            }
        }
    };
    if let Some(geometry) = geometry {
        result.primitives.push(Primitive {
            geometry,
            entity: selection.target.entity(),
        });
    } else {
        result.complete = false;
    }
    Ok(result)
}

fn add_face<'a>(resolved: &mut Resolved<'a>, key: FaceKey, context: &mut Context<'_>) {
    let Some(part) = resolved.part else {
        return;
    };
    let Some(domain) = context.domain(part, key, resolved.selection.id) else {
        resolved.complete = false;
        return;
    };
    let Ok(rec) = part.face_record(key) else {
        resolved.complete = false;
        return;
    };
    let placement = if resolved.selection.target == Target::Part {
        match part.body_placement(golf_core::geometry::Entity::Face(key)) {
            Ok(frame) => frame.rigid(),
            Err(error) => {
                context.issue(
                    resolved.selection.id,
                    DiagnosticKind::MissingEntity,
                    error.to_string(),
                );
                resolved.complete = false;
                return;
            }
        }
    } else {
        golf_spaces::Rigid::IDENTITY
    };
    let geometry = match domain.as_ref() {
        FaceDomain::Parametric(d) => Geometry::Face {
            surface: rec.surface_local(),
            domain: d.domain.clone(),
            placement,
        },
        FaceDomain::Facets(_) if matches!(rec.surface_local().as_geometry(), Surface::Mesh(_)) => {
            if let Surface::Mesh(mesh) = rec.surface_local().as_geometry()
                && mesh.facets().triangles().is_empty()
            {
                return;
            }
            Geometry::Mesh {
                surface: rec.surface_local(),
                placement,
            }
        }
        _ => {
            resolved.complete = false;
            return;
        }
    };
    resolved.primitives.push(Primitive {
        geometry,
        entity: Some(Entity::Face(key)),
    });
}

fn witness(
    resolved: &Resolved<'_>,
    primitive: &Primitive<'_>,
    site: inspection::Site,
    work_from_local: golf_spaces::Rigid<Isometry3>,
) -> Witness {
    let local = match (primitive.geometry.borrowed(), site.parameter) {
        (inspection::Geometry::Point(p), _) => p,
        (
            inspection::Geometry::Curve {
                curve, placement, ..
            },
            Parameter::Curve(u),
        ) => placement * curve.point(u),
        (
            inspection::Geometry::Face {
                surface, placement, ..
            },
            Parameter::Surface(uv) | Parameter::Boundary { uv, .. },
        ) => placement * surface.point(uv),
        _ => work_from_local.inverse_transform_point(site.point),
    };
    let point = resolved.placement * local;
    let parameter = match resolved.selection.target {
        Target::EdgePoint { u, .. } => Parameter::Curve(u),
        Target::FacePoint { uv, .. } => Parameter::Surface(uv),
        _ => site.parameter,
    };
    Witness {
        selection: resolved.selection.id,
        occurrence: resolved.selection.occurrence,
        entity: primitive.entity,
        local: resolved.part_from_local * local,
        point,
        parameter,
        tolerance: match (resolved.part, primitive.entity) {
            (Some(part), Some(entity)) => entity.tolerance(part).ok(),
            _ => resolved.tolerance(),
        },
        derived: false,
    }
}

fn pair(
    a: &Resolved<'_>,
    b: &Resolved<'_>,
    context: &mut Context<'_>,
) -> Result<Pair, InspectError> {
    let ids = [a.selection.id, b.selection.id];
    let mut result = Pair {
        selections: ids,
        measurements: Vec::new(),
    };
    let a_from_b = b.relative_to(a)?;
    for maximum in [false, true] {
        if maximum && !context.options.maximum {
            continue;
        }
        let field = if maximum {
            Field::MaximumDistance
        } else {
            Field::MinimumDistance
        };
        if maximum
            && (!a.primitives.is_empty() && !b.primitives.is_empty())
            && a.primitives
                .iter()
                .chain(&b.primitives)
                .any(|p| p.geometry.unbounded())
        {
            result.measurements.push(Measurement::unavailable(
                field,
                Status::Unbounded,
                ids.to_vec(),
            ));
            continue;
        }
        let mut best: Option<(inspection::Distance, &Primitive<'_>, &Primitive<'_>)> = None;
        // Whether a search for a farthest point was crowded, so a greater distance may be missing.
        let mut crowded = false;
        for pa in &a.primitives {
            for pb in &b.primitives {
                if !context.budget.take() {
                    break;
                }
                // A minimum is at most the best so far, so only a maximum may aim at its size.
                let agreement = context.options.target(
                    best.as_ref()
                        .filter(|_| maximum)
                        .map_or(0., |r| r.0.distance),
                    context.options.length_increment,
                );
                let found = inspection::distance(
                    pa.geometry.borrowed(),
                    pb.geometry
                        .borrowed()
                        .moved(a_from_b)
                        .map_err(|_| InspectError::RelativePlacement(ids[0], ids[1]))?,
                    maximum,
                    agreement,
                    &mut context.budget,
                );
                crowded |= found.as_ref().is_some_and(|d| d.crowded);
                if let Some(d) = found
                    && best.as_ref().is_none_or(|old| {
                        if maximum {
                            d.distance > old.0.distance
                        } else {
                            d.distance < old.0.distance
                        }
                    })
                {
                    best = Some((d, pa, pb));
                }
            }
        }
        let complete = a.complete && b.complete && !context.budget.exhausted && !crowded;
        if let Some((d, pa, pb)) = best {
            let mut m = Measurement::new(
                field,
                d.distance,
                if complete {
                    Status::Estimated
                } else if context.budget.exhausted {
                    Status::WorkLimit
                } else {
                    Status::Incomplete
                },
                ids.to_vec(),
            );
            m.witnesses = vec![
                witness(a, pa, d.sites[0], golf_spaces::Rigid::IDENTITY),
                witness(b, pb, d.sites[1], a_from_b),
            ];
            if !maximum {
                let delta = a.placement.rotation() * (d.sites[1].point - d.sites[0].point);
                result.measurements.extend(
                    [Field::DeltaX, Field::DeltaY, Field::DeltaZ]
                        .into_iter()
                        .zip(delta.to_array())
                        .map(|(f, v)| Measurement::new(f, v, m.status, ids.to_vec())),
                );
            }
            result.measurements.push(m);
        } else {
            result.measurements.push(Measurement::unavailable(
                field,
                if context.budget.exhausted {
                    Status::WorkLimit
                } else {
                    Status::Unavailable
                },
                ids.to_vec(),
            ));
        }
    }
    result
        .measurements
        .extend(relations::measure(a, b, a_from_b, context.options));
    Ok(result)
}

/// Measures the selected geometry of placed parts: each selection's properties, their totals, and
/// the distances and relations of each pair.
///
/// Pairs are those in [`Options::pairs`], or with `None` there, the two selections when there are
/// exactly two. A selection that cannot be measured gives a [`Diagnostic`] in the report, and the
/// rest of the report goes on.
///
/// # Errors
///
/// - [`InspectError::Options`] when an option is out of range.
/// - [`InspectError::Duplicate`] when two occurrences or two selections share an identifier.
/// - [`InspectError::Placement`] when an occurrence's placement is not a finite rigid transform.
/// - [`InspectError::RelativePlacement`] when the transform between two selections is not one.
/// - [`InspectError::Pair`] when [`Options::pairs`] names an unknown selection.
pub fn inspect(
    occurrences: &[Occurrence<'_>],
    selections: &[Selection],
    options: &Options,
) -> Result<Report, InspectError> {
    options.validate()?;
    let mut placed = HashMap::with_capacity(occurrences.len());
    for occurrence in occurrences {
        let pose = golf_spaces::Rigid::new(occurrence.placement)
            .map_err(|_| InspectError::Placement(occurrence.id))?;
        if placed.insert(occurrence.id, (occurrence, pose)).is_some() {
            return Err(InspectError::Duplicate(occurrence.id));
        }
    }
    let mut ids = HashSet::new();
    if let Some(s) = selections.iter().find(|s| !ids.insert(s.id)) {
        return Err(InspectError::Duplicate(s.id));
    }
    let pairs = options.pairs.clone().unwrap_or_else(|| {
        if selections.len() == 2 {
            vec![[selections[0].id, selections[1].id]]
        } else {
            Vec::new()
        }
    });
    if let Some(&id) = pairs.iter().flatten().find(|id| !ids.contains(id)) {
        return Err(InspectError::Pair(id));
    }
    let mut context = Context {
        options,
        budget: SearchBudget::new(options.search_limit),
        diagnostics: Vec::new(),
        integrations: 0,
        measures: HashMap::new(),
    };
    let resolved = selections
        .iter()
        .map(|s| resolve(&placed, s, &mut context))
        .collect::<Result<Vec<_>, _>>()?;
    for r in &resolved {
        if r.complete && r.primitives.is_empty() {
            context.issue(
                r.selection.id,
                DiagnosticKind::Empty,
                "selection contains no boundary geometry",
            );
        }
    }
    let items = resolved
        .iter()
        .map(|r| properties::describe(r, &mut context))
        .collect::<Vec<_>>();
    let totals = properties::totals(&resolved, &items, &mut context);
    let pairs = pairs
        .iter()
        .filter_map(|ids| {
            let a = resolved.iter().find(|r| r.selection.id == ids[0])?;
            let b = resolved.iter().find(|r| r.selection.id == ids[1])?;
            Some(pair(a, b, &mut context))
        })
        .collect::<Result<_, _>>()?;
    if context.budget.exhausted {
        context.diagnostics.push(Diagnostic {
            selection: None,
            kind: DiagnosticKind::SearchLimit,
            message: "request-wide geometry search limit reached".into(),
        });
    }
    Ok(Report {
        items,
        totals,
        pairs,
        diagnostics: context.diagnostics,
        search_used: context.budget.used,
        integrations: context.integrations,
    })
}
