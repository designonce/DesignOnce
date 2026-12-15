/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashSet;

use golf_core::geometry::Curve;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_core::part::FaceKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::DiagnosticKind;
use crate::Field;
use crate::Item;
use crate::Measurement;
use crate::ShapeKind;
use crate::Status;
use crate::Target;
use crate::query::Context;
use crate::query::Resolved;

fn curve_kind(curve: &Curve<Vector3>) -> ShapeKind {
    match curve {
        Curve::Line(_) => ShapeKind::Line,
        Curve::Circle(_) => ShapeKind::Circle,
        Curve::Ellipse(_) => ShapeKind::Ellipse,
        Curve::Nurbs(_) => ShapeKind::Nurbs,
        Curve::Sinusoid(_) | Curve::Spiral(_) => ShapeKind::Helix,
        Curve::Polyline(_) => ShapeKind::Polyline,
        _ => ShapeKind::Other,
    }
}

fn surface_kind(surface: &Surface) -> ShapeKind {
    match surface {
        Surface::Plane(_) => ShapeKind::Plane,
        Surface::Cylinder(_) => ShapeKind::Cylinder,
        Surface::Cone(_) => ShapeKind::Cone,
        Surface::Sphere(_) => ShapeKind::Sphere,
        Surface::Torus(_) => ShapeKind::Torus,
        Surface::Nurbs(_) => ShapeKind::Nurbs,
        Surface::Extrusion(_) => ShapeKind::Extrusion,
        Surface::Revolution(_) => ShapeKind::Revolution,
        Surface::Loft(_) => ShapeKind::Loft,
        Surface::Sweep(_) => ShapeKind::Sweep,
        Surface::Helicoid(_) => ShapeKind::Helicoid,
        Surface::Offset(_) => ShapeKind::Offset,
        Surface::Mesh(_) => ShapeKind::Mesh,
    }
}

pub(crate) fn describe(r: &Resolved<'_>, context: &mut Context<'_>) -> Item {
    let mut item = Item {
        selection: r.selection.id,
        kind: None,
        measurements: Vec::new(),
        position: None,
        endpoints: Vec::new(),
        direction: None,
        curvature: None,
        tolerance: None,
    };
    if !context.options.properties || context.invalid(r.selection.id) {
        return item;
    }
    let source = vec![r.selection.id];
    let mut values = Vec::new();
    match &r.selection.target {
        &Target::Point(p) => {
            item.kind = Some(ShapeKind::Point);
            item.position = p.is_finite().then_some(r.placement * p);
        }
        &Target::Axis(a) => {
            item.kind = Some(ShapeKind::Axis);
            item.position = Some(r.placement * a.origin());
            item.direction = Some(r.placement.rotation() * a.direction());
        }
        &Target::Plane { origin, normal } => {
            item.kind = Some(ShapeKind::Plane);
            item.position = Some(r.placement * origin);
            item.direction = normal.try_normalize().map(|n| r.placement.rotation() * n);
        }
        Target::Curve(free) => {
            item.kind = Some(match &free.pieces[..] {
                [(curve, _)] => curve
                    .as_free()
                    .map_or(ShapeKind::Other, |(curve, _)| curve_kind(&curve)),
                _ => ShapeKind::Other,
            });
            if let (Some((first, (from, _))), Some((last, (_, to)))) =
                (free.pieces.first(), free.pieces.last())
            {
                item.endpoints = vec![
                    r.placement * first.point(*from),
                    r.placement * last.point(*to),
                ];
            }
        }
        target => {
            let Some(part) = r.part else {
                return item;
            };
            match *target {
                Target::Vertex(k) => {
                    if let Ok(rec) = part.vertex(k) {
                        item.kind = Some(ShapeKind::Point);
                        item.position = Some(r.placement * rec.point_local());
                        item.tolerance = Some(rec.tolerance());
                    }
                }
                Target::EdgePoint { edge, u } => {
                    if let Ok(rec) = part.edge_record(edge)
                        && r.complete
                    {
                        item.kind = Some(ShapeKind::Point);
                        item.position = Some(r.placement * rec.curve_local().point(u));
                        item.direction =
                            (r.placement.rotation() * rec.curve_local().tangent(u)).try_normalize();
                        item.tolerance = Some(rec.tolerance());
                    }
                }
                Target::FacePoint { face, uv } => {
                    if let Ok(rec) = part.face(face)
                        && r.complete
                    {
                        let surface = rec.surface_local();
                        item.kind = Some(ShapeKind::Point);
                        item.position = Some(r.placement * surface.point(uv));
                        item.direction = rec.normal_local(uv).map(|n| r.placement.rotation() * n);
                        item.tolerance = Some(rec.tolerance());
                    }
                }
                Target::Edge(k) => {
                    if let Ok(rec) = part.edge_record(k) {
                        let range = rec.range();
                        item.endpoints = [range.0, range.1]
                            .into_iter()
                            .map(|u| r.placement * rec.curve_local().point(u))
                            .collect();
                        item.tolerance = Some(rec.tolerance());
                        if let Some((curve, placed)) = rec.curve_local().as_free() {
                            item.kind = Some(curve_kind(&curve));
                            match curve.as_ref() {
                                Curve::Circle(c) => {
                                    values.extend([
                                        (Field::Radius, c.radius(), Status::ClosedForm),
                                        (Field::Diameter, 2. * c.radius(), Status::ClosedForm),
                                        (
                                            Field::AngularCoverage,
                                            ((range.1.0 - range.0.0) / c.radius()).to_degrees(),
                                            Status::ClosedForm,
                                        ),
                                    ]);
                                    item.position = Some(r.placement * placed.translation());
                                    item.direction = Some(
                                        r.placement.rotation() * placed.rotation() * Vector3::Z,
                                    );
                                }
                                Curve::Ellipse(e) => {
                                    values.extend([
                                        (
                                            Field::MajorRadius,
                                            e.x_radius().max(e.y_radius()),
                                            Status::ClosedForm,
                                        ),
                                        (
                                            Field::MinorRadius,
                                            e.x_radius().min(e.y_radius()),
                                            Status::ClosedForm,
                                        ),
                                    ]);
                                }
                                _ => {}
                            }
                        } else {
                            item.kind = Some(ShapeKind::Other);
                        }
                        let length = if rec.curve_local().as_free().is_some_and(|(curve, _)| {
                            matches!(curve.as_ref(), Curve::Line(_) | Curve::Circle(_))
                        }) {
                            (range.1.0 - range.0.0, Status::ClosedForm)
                        } else {
                            (rec.length(), Status::Estimated)
                        };
                        values.push((Field::Length, length.0, length.1));
                    }
                }
                Target::Face(k) => {
                    if let Ok(rec) = part.face(k) {
                        let surface = rec.surface_local();
                        item.kind = Some(surface_kind(surface.geometry));
                        item.tolerance = Some(rec.tolerance());
                        match surface.as_geometry() {
                            Surface::Cylinder(c) => {
                                values.extend([
                                    (Field::Radius, c.radius(), Status::ClosedForm),
                                    (Field::Diameter, 2. * c.radius(), Status::ClosedForm),
                                    (
                                        Field::Inward,
                                        if rec.same_sense() { 0. } else { 1. },
                                        Status::ClosedForm,
                                    ),
                                ]);
                            }
                            Surface::Sphere(s) => {
                                values.extend([
                                    (Field::Radius, s.radius(), Status::ClosedForm),
                                    (Field::Diameter, 2. * s.radius(), Status::ClosedForm),
                                ]);
                                item.position = Some(r.placement * surface.isometry.translation());
                            }
                            Surface::Torus(t) => values.extend([
                                (Field::MajorRadius, t.major_radius(), Status::ClosedForm),
                                (Field::MinorRadius, t.minor_radius(), Status::ClosedForm),
                            ]),
                            Surface::Cone(c) => values.push((
                                Field::IncludedAngle,
                                (2. * c.half_angle().abs()).to_degrees(),
                                Status::ClosedForm,
                            )),
                            Surface::Plane(_) => {
                                item.position = Some(r.placement * surface.isometry.translation());
                                item.direction = Some(
                                    r.placement.rotation()
                                        * surface.isometry.rotation()
                                        * Vector3::Z
                                        * if rec.same_sense() { 1. } else { -1. },
                                );
                            }
                            _ => {}
                        }
                        if let Some(Turned::Axis(axis)) = surface.turned_about() {
                            item.position = Some(r.placement * axis.origin());
                            item.direction = Some(r.placement.rotation() * axis.direction());
                        }
                        if context.domain(part, k, r.selection.id).is_some()
                            && let Ok(view) = part.face(k)
                        {
                            item.curvature = view.curvature().ok().flatten();
                            if let Ok(Some(angle)) = view.angular_range() {
                                values.push((
                                    Field::AngularCoverage,
                                    angle.to_degrees(),
                                    Status::Estimated,
                                ));
                            }
                            for (i, direction) in
                                [Vector3::X, Vector3::Y, Vector3::Z].into_iter().enumerate()
                            {
                                if i == 2 && matches!(surface.as_geometry(), Surface::Plane(_)) {
                                    continue;
                                }
                                if let Ok(Some((lo, hi))) =
                                    view.extent_along_local(surface.isometry.rotation() * direction)
                                {
                                    values.push((
                                        [Field::ExtentX, Field::ExtentY, Field::ExtentZ][i],
                                        hi - lo,
                                        Status::Estimated,
                                    ));
                                }
                            }
                            if matches!(
                                surface.as_geometry(),
                                Surface::Cylinder(_) | Surface::Cone(_)
                            ) && let Ok(Some((lo, hi))) =
                                view.extent_along_local(surface.isometry.rotation() * Vector3::Z)
                            {
                                values.push((Field::AxialSpan, hi - lo, Status::Estimated));
                                if let Surface::Cone(c) = surface.as_geometry() {
                                    let z0 = surface
                                        .isometry
                                        .translation()
                                        .dot(surface.isometry.rotation() * Vector3::Z);
                                    let slope = real::tan(c.half_angle());
                                    let radii = [
                                        c.radius() + (lo - z0) * slope,
                                        c.radius() + (hi - z0) * slope,
                                    ];
                                    values.extend([
                                        (
                                            Field::MinimumRadius,
                                            radii[0].abs().min(radii[1].abs()),
                                            Status::Estimated,
                                        ),
                                        (
                                            Field::MaximumRadius,
                                            radii[0].abs().max(radii[1].abs()),
                                            Status::Estimated,
                                        ),
                                    ]);
                                }
                            }
                        }
                        if context.options.integrals {
                            add_integrals(&mut item, r, &[k], context);
                        }
                    }
                }
                Target::Part => {
                    item.kind = Some(ShapeKind::Part);
                    values.extend([
                        (
                            Field::VertexCount,
                            part.vertices().count() as f64,
                            Status::ClosedForm,
                        ),
                        (
                            Field::EdgeCount,
                            part.edges().count() as f64,
                            Status::ClosedForm,
                        ),
                        (
                            Field::FaceCount,
                            part.faces().count() as f64,
                            Status::ClosedForm,
                        ),
                        (
                            Field::ShellCount,
                            part.shells().count() as f64,
                            Status::ClosedForm,
                        ),
                    ]);
                    for (field, axis) in [Field::ExtentX, Field::ExtentY, Field::ExtentZ]
                        .into_iter()
                        .zip([Vector3::X, Vector3::Y, Vector3::Z])
                    {
                        let mut extent: Option<(f64, f64)> = None;
                        let mut complete = true;
                        for (face, _) in part.faces() {
                            if context.domain(part, face, r.selection.id).is_none() {
                                complete = false;
                                continue;
                            }
                            match part
                                .face(face)
                                .map(|v| v.extent_along(golf_spaces::typed::Vector::from_raw(axis)))
                            {
                                Ok(Ok(Some((lo, hi)))) => {
                                    extent = Some(
                                        extent.map_or((lo, hi), |(a, b)| (a.min(lo), b.max(hi))),
                                    )
                                }
                                _ => complete = false,
                            }
                        }
                        if let Some((lo, hi)) = extent {
                            values.push((
                                field,
                                hi - lo,
                                if complete {
                                    Status::Estimated
                                } else {
                                    Status::Incomplete
                                },
                            ));
                        }
                    }
                    if context.options.integrals {
                        add_integrals(
                            &mut item,
                            r,
                            &part.faces().map(|(k, _)| k).collect::<Vec<_>>(),
                            context,
                        );
                    }
                }
                _ => {}
            }
        }
    }
    item.measurements.extend(
        values
            .into_iter()
            .filter(|(_, v, _)| v.is_finite())
            .map(|(field, value, status)| Measurement::new(field, value, status, source.clone())),
    );
    item
}

fn add_integrals(item: &mut Item, r: &Resolved<'_>, faces: &[FaceKey], context: &mut Context<'_>) {
    let Some(part) = r.part else {
        return;
    };
    let measures = faces
        .iter()
        .map(|&k| {
            let m = context.measure(part, k, r.selection.id)?;
            Some((m, k))
        })
        .collect::<Vec<_>>();
    let complete = measures.iter().all(Option::is_some);
    let found = measures.iter().flatten();
    let area: f64 = found.clone().map(|(m, _)| m.area).sum();
    let area_error: f64 = found.clone().map(|(m, _)| m.area_error).sum();
    let status = |v: f64, e: f64, increment: f64| {
        if !complete {
            Status::Incomplete
        } else if e.is_finite() && e <= context.options.target(v, increment) {
            Status::EstimatedTargetMet
        } else {
            Status::Estimated
        }
    };
    let mut m = Measurement::new(
        Field::Area,
        area,
        status(area, area_error, context.options.area_increment),
        vec![r.selection.id],
    );
    m.estimated_error = area_error.is_finite().then_some(area_error);
    item.measurements.push(m);
    if r.selection.target == Target::Part {
        let supplied = found.clone().map(|(m, key)| (*key, m));
        let enclosed = match part.enclosed_faces(supplied, true) {
            Ok(result) => result,
            Err(e) => {
                context.issue(r.selection.id, DiagnosticKind::Domain, e.to_string());
                return;
            }
        };
        let (volume, centre, volume_error) =
            (enclosed.volume, enclosed.centre(), enclosed.volume_error);
        let field = if r.trusted {
            Field::Volume
        } else {
            Field::SignedVolume
        };
        let mut m = Measurement::new(
            field,
            volume,
            if !complete {
                Status::Incomplete
            } else if r.trusted {
                status(volume, volume_error, context.options.volume_increment)
            } else {
                Status::Unchecked
            },
            vec![r.selection.id],
        );
        m.estimated_error = volume_error.is_finite().then_some(volume_error);
        item.measurements.push(m);
        if !r.trusted {
            context.issue(
                r.selection.id,
                DiagnosticKind::UncheckedSolid,
                "signed boundary integral; solid orientation and nesting are not verified",
            );
        }
        if let Some(centre) = centre
            && r.trusted
            && complete
        {
            add_centre(item, r.placement * centre);
        }
    } else if area != 0. && complete {
        let centre: Vector3 = found.map(|(m, _)| m.area_moment / area).sum();
        add_centre(item, r.placement * centre);
    }
}

fn add_centre(item: &mut Item, centre: Point3) {
    item.measurements.extend(
        [Field::CentreX, Field::CentreY, Field::CentreZ]
            .into_iter()
            .zip(centre.to_array())
            .map(|(field, value)| {
                Measurement::new(field, value, Status::Estimated, vec![item.selection])
            }),
    );
}

pub(crate) fn totals(
    resolved: &[Resolved<'_>],
    items: &[Item],
    context: &mut Context<'_>,
) -> Vec<Measurement> {
    if !context.options.properties {
        return Vec::new();
    }
    let mut totals = Vec::new();
    for field in [Field::Length, Field::Area, Field::Volume] {
        if field != Field::Length && !context.options.integrals {
            continue;
        }
        let mut sources = Vec::new();
        let mut value = 0.;
        let mut error = Some(0.);
        let mut complete = true;
        let mut edges = HashSet::new();
        let mut faces = HashSet::new();
        let mut parts = HashSet::new();
        for (r, item) in resolved.iter().zip(items) {
            let mut contributes = false;
            if context.invalid(r.selection.id)
                && matches!(
                    (field, &r.selection.target),
                    (Field::Length, Target::Edge(_))
                        | (Field::Area, Target::Face(_) | Target::Part)
                        | (Field::Volume, Target::Part)
                )
            {
                sources.push(r.selection.id);
                complete = false;
                continue;
            }
            match (field, &r.selection.target) {
                (Field::Length, &Target::Edge(k)) if edges.insert((r.selection.occurrence, k)) => {
                    contributes = true;
                    if let Some(m) = item.measurements.iter().find(|m| m.field == field) {
                        value += m.value.unwrap_or(0.);
                        error = None;
                    } else {
                        complete = false;
                    }
                }
                (Field::Area, Target::Face(_) | Target::Part) => {
                    contributes = true;
                    if let Some(part) = r.part {
                        let keys = match r.selection.target {
                            Target::Face(k) => vec![k],
                            _ => part.faces().map(|(k, _)| k).collect(),
                        };
                        for k in keys {
                            if !faces.insert((r.selection.occurrence, k)) {
                                continue;
                            }
                            if let Some(m) = context.measure(part, k, r.selection.id) {
                                value += m.area;
                                if let Some(e) = &mut error {
                                    *e += m.area_error;
                                }
                            } else {
                                complete = false;
                            }
                        }
                    } else {
                        complete = false;
                    }
                }
                (Field::Volume, Target::Part) if parts.insert(r.selection.occurrence) => {
                    contributes = true;
                    if let Some(m) = item.measurements.iter().find(|m| m.field == field) {
                        value += m.value.unwrap_or(0.);
                        if let Some(e) = &mut error {
                            *e += m.estimated_error.unwrap_or(f64::INFINITY);
                        }
                        if m.status == Status::Incomplete {
                            complete = false;
                        }
                    } else {
                        complete = false;
                    }
                }
                _ => {}
            }
            if contributes {
                sources.push(r.selection.id);
            }
        }
        if !sources.is_empty() {
            let increment = match field {
                Field::Area => context.options.area_increment,
                Field::Volume => context.options.volume_increment,
                _ => context.options.length_increment,
            };
            let mut m = Measurement::new(
                field,
                value,
                if !complete {
                    Status::Incomplete
                } else if error.is_some_and(|e| e <= context.options.target(value, increment)) {
                    Status::EstimatedTargetMet
                } else {
                    Status::Estimated
                },
                sources,
            );
            m.estimated_error = error.filter(|e| e.is_finite());
            totals.push(m);
        }
    }
    totals
}
