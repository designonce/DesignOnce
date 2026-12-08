/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

use golf_core::geometry::Axis;
use golf_core::geometry::Curvature;
use golf_core::geometry::CurveKind;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::part::Part;
use itertools::Itertools;

use crate::EDGE_ANGLE;
use crate::EDGE_RADIUS;
use crate::FeatureError;
use crate::Skipped;

/// How far short of a whole turn, in radians, a cylinder or torus face must stop to be a fillet.
pub(crate) const WHOLE_TURN: f64 = 1e-5;

/// How far an edge's circle may be from a fillet's radius, in mm, for the edge to be one of the
/// fillet's ends rather than a side.
const END_RADIUS: f64 = 1e-3;

/// The surface a fillet is part of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilletKind {
    /// Part of a cylinder.
    Cylindrical {
        /// The cylinder's radius, in mm.
        radius: f64,
    },
    /// Part of a torus.
    Toroidal {
        /// The distance from the torus's axis to the centre of its tube, in mm.
        major_radius: f64,
        /// The tube's radius, in mm: the fillet's radius.
        minor_radius: f64,
        /// How far round its tube the face turns, in radians.
        tube_sweep: f64,
    },
    /// Part of a sphere.
    Spherical {
        /// The sphere's radius, in mm.
        radius: f64,
    },
}

impl FilletKind {
    /// The radius of the round, in mm: the cylinder's or sphere's, or the torus's tube.
    pub fn radius(&self) -> f64 {
        match *self {
            Self::Cylindrical { radius } | Self::Spherical { radius } => radius,
            Self::Toroidal { minor_radius, .. } => minor_radius,
        }
    }
}

/// A face that rounds a corner: part of a cylinder or torus that stops short of a whole turn round
/// its axis, or of a sphere, that bends one way only.
#[derive(Clone, Debug, PartialEq)]
pub struct Fillet {
    /// The face.
    pub face: FaceKey,
    /// The surface the face is part of, with its radii.
    pub kind: FilletKind,
    /// The cylinder's or torus's axis; `None` for a sphere.
    pub axis: Option<Axis>,
    /// How far round its axis the face turns, in radians; `None` for a sphere.
    pub sweep: Option<f64>,
    /// The two faces the fillet joins, in key order: its neighbours across edges that are not
    /// circles of its radius, where there are exactly two.
    pub sides: Option<[FaceKey; 2]>,
}

/// The concave and the convex fillets of `part`, in face key order.
pub(crate) fn fillets(part: &Part, skipped: &mut Vec<Skipped>) -> (Vec<Fillet>, Vec<Fillet>) {
    let (mut concave, mut convex) = (Vec::new(), Vec::new());
    for (key, _) in part.faces() {
        match fillet(part, key) {
            Ok(Some((Curvature::Concave, fillet))) => concave.push(fillet),
            Ok(Some((_, fillet))) => convex.push(fillet),
            Ok(None) => {}
            Err(error) => skipped.push(Skipped {
                entity: Entity::Face(key),
                error,
            }),
        }
    }
    (concave, convex)
}

/// The face as a fillet, with which way it bends; `None` for a face that is not one.
fn fillet(part: &Part, key: FaceKey) -> Result<Option<(Curvature, Fillet)>, FeatureError> {
    let query = part.face(key)?;
    let Some((kind, sweep)) = fillet_shape(&query)? else {
        return Ok(None);
    };
    let bend = match query.curvature()? {
        Some(bend @ (Curvature::Convex | Curvature::Concave)) => bend,
        _ => return Ok(None),
    };
    let axis = match sweep {
        Some(_) => query
            .axis()
            .map(|axis| axis.map(golf_core::geometry::typed::Axis::raw))?,
        None => None,
    };
    let across = query
        .neighbors_by_edge()?
        .into_iter()
        .map(|(edge, other)| {
            let end = matches!(
                part.edge_record(edge)?.shape(EDGE_ANGLE, EDGE_RADIUS),
                (CurveKind::Circle, Some(r)) if (r - kind.radius()).abs() <= END_RADIUS
            );
            Ok((!end).then_some(other))
        })
        .collect::<Result<Vec<_>, FeatureError>>()?;
    let sides = across
        .into_iter()
        .flatten()
        .sorted()
        .dedup()
        .collect_tuple()
        .map(|(a, b)| [a, b]);
    Ok(Some((
        bend,
        Fillet {
            face: key,
            kind,
            axis,
            sweep,
            sides,
        },
    )))
}

/// The face as a fillet, with how far round its axis it turns. `None` for a face that is not part
/// of a sphere, or of a cylinder or torus that stops short of a whole turn.
pub(crate) fn fillet_shape(
    face: &golf_core::geometry::FaceQuery<'_>,
) -> Result<Option<(FilletKind, Option<f64>)>, FeatureError> {
    let short_of_turn = || -> Result<Option<f64>, FeatureError> {
        Ok(face
            .angular_range()?
            .filter(|&sweep| sweep + WHOLE_TURN <= TAU))
    };
    let (kind, sweep) = match face.record().surface_local().geometry.as_ref() {
        Surface::Cylinder(c) => match short_of_turn()? {
            Some(sweep) => (FilletKind::Cylindrical { radius: c.radius() }, Some(sweep)),
            None => return Ok(None),
        },
        Surface::Torus(t) => match (short_of_turn()?, face.parameter_box()?) {
            (Some(sweep), Some((lo, hi))) => (
                FilletKind::Toroidal {
                    major_radius: t.major_radius(),
                    minor_radius: t.minor_radius(),
                    tube_sweep: (hi.y - lo.y) / t.minor_radius(),
                },
                Some(sweep),
            ),
            _ => return Ok(None),
        },
        Surface::Sphere(s) => (FilletKind::Spherical { radius: s.radius() }, None),
        _ => return Ok(None),
    };
    Ok(Some((kind, sweep)))
}
