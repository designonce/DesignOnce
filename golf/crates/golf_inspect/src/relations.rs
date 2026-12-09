/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::Axis;
use golf_core::geometry::Curve;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::Field;
use crate::Measurement;
use crate::Options;
use crate::Parameter;
use crate::Status;
use crate::Target;
use crate::Witness;
use crate::query::Resolved;

#[derive(Default)]
struct Features {
    /// A circle's axis is normal to its plane, as a cylinder's is.
    axis: Option<Axis>,
    plane: Option<(Point3, Vector3)>,
    centre: Option<Point3>,
    radius: Option<f64>,
    direction: Option<(Vector3, bool)>,
}

fn features(r: &Resolved<'_>, tf: golf_spaces::Rigid<Isometry3>) -> Features {
    let mut f = Features::default();
    match r.selection.target {
        Target::Axis(a) => f.axis = Some(a.moved(tf)),
        Target::Point(p) => f.centre = Some(tf * p),
        Target::Plane { origin, normal } => {
            f.plane = normal
                .try_normalize()
                .map(|n| (tf * origin, tf.rotation() * n))
        }
        Target::Face(k) => {
            if let Some(part) = r.part
                && let Ok(rec) = part.face(k)
            {
                let placed = rec.surface_local();
                let at = tf * placed.isometry.translation();
                match placed.as_geometry() {
                    Surface::Plane(_) => {
                        f.plane = Some((
                            at,
                            tf.transform_vector(placed.isometry.transform_vector(Vector3::Z)),
                        ))
                    }
                    Surface::Cylinder(c) => f.radius = Some(c.radius()),
                    Surface::Sphere(s) => {
                        f.radius = Some(s.radius());
                        f.centre = Some(at);
                    }
                    Surface::Torus(t) => f.radius = Some(t.major_radius()),
                    _ => {}
                }
                if let Some(Turned::Axis(axis)) = placed.turned_about() {
                    let mut axis = axis;
                    if let Ok(view) = part.face(k)
                        && let Ok(Some((lo, hi))) = view.extent_along_local(axis.direction())
                    {
                        let offset = (lo + hi) / 2. - axis.origin().dot(axis.direction());
                        if let Ok(mid) =
                            Axis::new(axis.origin() + axis.direction() * offset, axis.direction())
                        {
                            axis = mid;
                        }
                    }
                    f.axis = Some(axis.moved(tf));
                    if matches!(placed.as_geometry(), Surface::Torus(_)) {
                        f.centre = Some(at);
                    }
                }
            }
        }
        Target::FacePoint { face, uv } => {
            if let Some(part) = r.part
                && let Ok(rec) = part.face(face)
            {
                f.direction = rec.normal_local(uv).map(|n| (tf.rotation() * n, true));
                f.centre = Some(tf * rec.surface_local().point(uv));
            }
        }
        Target::EdgePoint { edge, u } => {
            if let Some(part) = r.part
                && let Ok(rec) = part.edge_record(edge)
            {
                f.direction = (tf.rotation() * rec.curve_local().tangent(u))
                    .try_normalize()
                    .map(|n| (n, false));
                f.centre = Some(tf * rec.curve_local().point(u));
            }
        }
        Target::Edge(k) => {
            if let Some(part) = r.part
                && let Ok(rec) = part.edge_record(k)
            {
                if let Some(axis) = rec.curve_local().turned_about() {
                    f.axis = Some(axis.moved(tf));
                    f.centre = Some(tf * axis.origin());
                }
                let free = rec.curve_local().as_free();
                if let Some((curve, _)) = &free
                    && let Curve::Circle(c) = curve.as_ref()
                {
                    f.radius = Some(c.radius());
                }
                if let Some((curve, _)) = &free
                    && let Curve::Line(_) = curve.as_ref()
                {
                    f.axis = Axis::new(
                        tf * rec.curve_local().point(rec.range().0),
                        tf.rotation() * rec.curve_local().tangent(rec.range().0),
                    )
                    .ok();
                }
            }
        }
        _ => {}
    }
    f
}

/// Angles are in degrees.
pub(crate) fn measure(
    a: &Resolved<'_>,
    b: &Resolved<'_>,
    a_from_b: golf_spaces::Rigid<Isometry3>,
    options: &Options,
) -> Vec<Measurement> {
    if !a.complete || !b.complete {
        return Vec::new();
    }
    let parallel = real::sin(options.angular_tolerance.to_radians());
    let (fa, fb) = (
        features(a, golf_spaces::Rigid::IDENTITY),
        features(b, a_from_b),
    );
    let sources = vec![a.selection.id, b.selection.id];
    let mut fields = Vec::new();
    if let (Some(ca), Some(cb)) = (fa.centre, fb.centre) {
        fields.push((Field::CentreDistance, ca.distance(cb), Status::ClosedForm));
    }
    // Each selection has at most one of a picked direction, a plane and an axis.
    let local_a = fa
        .direction
        .or_else(|| fa.plane.map(|(_, n)| (n, true)))
        .or_else(|| fa.axis.map(|a| (a.direction(), false)));
    let local_b = fb
        .direction
        .or_else(|| fb.plane.map(|(_, n)| (n, true)))
        .or_else(|| fb.axis.map(|a| (a.direction(), false)));
    let directions = local_a
        .zip(local_b)
        .map(|((u, normal_a), (v, normal_b))| (u, v, normal_a != normal_b));
    if let Some((u, v, complement)) = directions {
        let angle = real::atan2(u.cross(v).length(), u.dot(v).abs()).to_degrees();
        fields.push((
            Field::Angle,
            if complement { 90. - angle } else { angle },
            Status::ClosedForm,
        ));
    }
    let plane_gap = match (fa.plane, fb.plane) {
        (Some((pa, na)), Some((pb, nb))) if na.cross(nb).length() <= parallel => {
            let reference = pa / 2. + pb / 2.;
            Some([
                reference - na * (reference - pa).dot(na),
                reference - nb * (reference - pb).dot(nb),
            ])
        }
        _ => None,
    };
    if let Some([pa, pb]) = plane_gap {
        fields.push((Field::PlaneSeparation, pa.distance(pb), Status::ClosedForm));
    }
    let axis_gap = fa
        .axis
        .zip(fb.axis)
        .map(|(a, b)| a.nearest_points(&b, parallel));
    if let (Some(aa), Some(ab)) = (fa.axis, fb.axis) {
        let u = aa.direction();
        let w = ab.origin() - aa.origin();
        if let Some([pa, pb]) = axis_gap {
            fields.push((Field::AxisSeparation, pa.distance(pb), Status::ClosedForm));
        }
        if u.cross(ab.direction()).length() <= parallel
            && (w - u * w.dot(u)).length() <= options.relation_tolerance
        {
            fields.push((Field::AxialOffset, w.dot(u).abs(), Status::Estimated));
            if let (Some(ra), Some(rb)) = (fa.radius, fb.radius) {
                fields.push((Field::RadiusDifference, ra - rb, Status::ClosedForm));
            }
        }
    }
    fields
        .into_iter()
        .filter(|(_, v, _)| v.is_finite())
        .map(|(f, v, s)| {
            let mut m = Measurement::new(f, v, s, sources.clone());
            let points = match f {
                Field::CentreDistance => fa.centre.zip(fb.centre).map(|(a, b)| [a, b]),
                Field::PlaneSeparation => plane_gap,
                Field::AxialOffset => fa.axis.zip(fb.axis).map(|(a, b)| {
                    [
                        a.origin(),
                        a.origin() + a.direction() * (b.origin() - a.origin()).dot(a.direction()),
                    ]
                }),
                Field::AxisSeparation => axis_gap,
                _ => None,
            };
            if let Some(points) = points {
                m.witnesses = [a, b]
                    .into_iter()
                    .zip(points)
                    .zip([golf_spaces::Rigid::IDENTITY, a_from_b])
                    .map(|((r, point), work_from_local)| Witness {
                        selection: r.selection.id,
                        occurrence: r.selection.occurrence,
                        entity: r.selection.target.entity(),
                        local: r.part_from_local * work_from_local.inverse_transform_point(point),
                        point: a.placement * point,
                        parameter: Parameter::Datum,
                        tolerance: r.tolerance(),
                        derived: true,
                    })
                    .collect();
            }
            m
        })
        .collect()
}
