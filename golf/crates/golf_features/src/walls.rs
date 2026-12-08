/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::Curvature;
use golf_core::geometry::CurveKind;
use golf_core::geometry::Dihedral;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::part::Part;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::EDGE_ANGLE;
use crate::EDGE_RADIUS;
use crate::FeatureError;
use crate::Join;
use crate::Judged;
use crate::Skipped;
use crate::SmoothComponent;

/// How far, in radians, the normals of a wall loop's faces may be from square to its direction.
pub const WALL_TOLERANCE: f64 = 1e-3;

/// How far, in radians, the normals of a draft loop's faces may be from square to its direction:
/// ten degrees.
pub const DRAFT_TOLERANCE: f64 = PI / 18.;

/// Faces round a direction, joined smoothly or at straight edges along it, with normals square to
/// it within a tolerance. It is the side of a boss, a pocket or a slot.
#[derive(Clone, Debug, PartialEq)]
pub struct WallLoop {
    /// The axis of the cylinder the loop was grown from.
    pub direction: Vector3,
    /// In the order they were reached from that cylinder.
    pub faces: Vec<WallFace>,
    /// The edges crossed from face to face, in the order they were crossed, apart from edges both
    /// convex and concave.
    pub edges: Vec<WallEdge>,
    /// The concave edges between two of its faces, in key order.
    pub concave_edges: Vec<EdgeKey>,
    /// The convex edges between two of its faces, in key order.
    pub convex_edges: Vec<EdgeKey>,
    /// The sum of the faces' and the edges' turns, in radians. It is a whole turn for faces that go
    /// once round a boss, and less a whole turn once round a pocket.
    pub turn: f64,
}

/// A face of a wall loop, and how far it turns round the loop's direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallFace {
    /// The face.
    pub face: FaceKey,
    /// How far round its axis, in radians, a cylinder or cone face turns, positive where it is
    /// convex and negative where concave; zero for other faces.
    pub turn: f64,
}

/// An edge crossed in a wall loop, and how far the loop turns there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallEdge {
    /// The edge.
    pub edge: EdgeKey,
    /// The angle, in radians, between its faces' normals at the middle of its dihedral range,
    /// positive where it is convex and negative where concave; zero where smooth.
    pub turn: f64,
}

/// Whether a face's lowest and highest `n · d` are within `sin` of zero: its normals are all within
/// the angle of square to the direction.
pub(crate) fn square_to((lo, hi): (f64, f64), sin: f64) -> bool {
    lo >= -sin && hi <= sin
}

pub(crate) fn wall_loops(
    part: &Part,
    components: &[SmoothComponent],
    joins: &BTreeMap<EdgeKey, Join>,
    tolerance: f64,
    skipped: &mut Vec<Skipped>,
) -> Vec<WallLoop> {
    let mut consumed = BTreeSet::new();
    let mut loops = Vec::new();
    for &seed in components.iter().flat_map(|c| &c.faces) {
        if consumed.contains(&seed) {
            continue;
        }
        match grow(part, seed, joins, tolerance, &consumed) {
            Ok(Some((found, cylinders))) => {
                consumed.extend(cylinders);
                loops.push(found);
            }
            Ok(None) => {}
            Err((face, error)) => skipped.push(Skipped {
                entity: Entity::Face(face),
                error,
            }),
        }
    }
    loops
}

/// The loop grown from `seed`, with its cylinder faces. `None` where `seed` is not a cylinder or
/// no face can be reached from it.
fn grow(
    part: &Part,
    seed: FaceKey,
    joins: &BTreeMap<EdgeKey, Join>,
    tolerance: f64,
    consumed: &BTreeSet<FaceKey>,
) -> Judged<(WallLoop, Vec<FaceKey>)> {
    let face = part.face_record(seed).map_err(|e| (seed, e.into()))?;
    if !matches!(face.surface_local().geometry.as_ref(), Surface::Cylinder(_)) {
        return Ok(None);
    }
    let query = part.face(seed).map_err(|e| (seed, e.into()))?;
    let Some(axis) = query
        .axis()
        .map(|axis| axis.map(golf_core::geometry::typed::Axis::raw))
        .map_err(|e| (seed, e.into()))?
    else {
        return Ok(None);
    };
    let direction = axis.direction();
    let (sin, cos) = real::sin_cos(tolerance);
    let mut eligible = BTreeMap::new();
    let mut reached = vec![seed];
    let mut members = BTreeSet::from([seed]);
    let mut crossed = Vec::new();
    let mut seen = BTreeSet::new();
    let mut at = 0;
    while let Some(&current) = reached.get(at) {
        at += 1;
        let view = part.face(current).map_err(|e| (current, e.into()))?;
        for (edge, neighbor) in view.neighbors_by_edge().map_err(|e| (current, e.into()))? {
            let Some(join) = joins.get(&edge) else {
                continue;
            };
            if !join.dihedral.is_smooth()
                && !along(part, edge, direction, cos).map_err(|e| (current, e))?
            {
                continue;
            }
            if consumed.contains(&neighbor) {
                continue;
            }
            let square = match eligible.get(&neighbor) {
                Some(&square) => square,
                None => {
                    let square = part
                        .face(neighbor)
                        .map_err(|e| (neighbor, e.into()))?
                        .normal_extent_along(golf_spaces::typed::Vector::from_raw(direction))
                        .map_err(|e| (neighbor, e.into()))?
                        .is_some_and(|range| square_to(range, sin));
                    eligible.insert(neighbor, square);
                    square
                }
            };
            if !square {
                continue;
            }
            if seen.insert(edge) {
                crossed.push(edge);
            }
            if members.insert(neighbor) {
                reached.push(neighbor);
            }
        }
    }
    if reached.len() < 2 {
        return Ok(None);
    }
    let mut cylinders = Vec::new();
    let mut inside = BTreeMap::new();
    let faces = reached
        .iter()
        .map(|&key| {
            let face = part.face(key).map_err(|e| (key, e.into()))?;
            inside.extend(
                face.edges()
                    .map_err(|e| (key, e.into()))?
                    .iter()
                    .filter_map(|&edge| {
                        let join = joins.get(&edge)?;
                        join.within(&members).then_some((edge, join))
                    }),
            );
            if matches!(face.surface_local().geometry.as_ref(), Surface::Cylinder(_)) {
                cylinders.push(key);
            }
            let sweep = match face.surface_local().geometry.as_ref() {
                Surface::Cylinder(_) | Surface::Cone(_) => face
                    .angular_range()
                    .map_err(|e| (key, e.into()))?
                    .unwrap_or(0.),
                _ => 0.,
            };
            let turn = match face.curvature().map_err(|e| (key, e.into()))? {
                Some(Curvature::Convex) => sweep,
                Some(Curvature::Concave) => -sweep,
                _ => 0.,
            };
            Ok(WallFace { face: key, turn })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let edges = crossed
        .iter()
        .filter_map(|edge| {
            let join = joins.get(edge)?;
            let (min, max) = join.dihedral.range();
            let off = ((min + max) / 2. - PI).abs();
            let turn = match join.dihedral {
                Dihedral::Convex { .. } => off,
                Dihedral::Concave { .. } => -off,
                Dihedral::Smooth => 0.,
                Dihedral::Variable { .. } => return None,
            };
            Some(WallEdge { edge: *edge, turn })
        })
        .collect::<Vec<_>>();
    let between = |keep: fn(&Dihedral) -> bool| {
        inside
            .iter()
            .filter(|(_, join)| keep(&join.dihedral))
            .map(|(&edge, _)| edge)
            .collect::<Vec<_>>()
    };
    let turn =
        faces.iter().map(|f| f.turn).sum::<f64>() + edges.iter().map(|e| e.turn).sum::<f64>();
    Ok(Some((
        WallLoop {
            direction,
            concave_edges: between(Dihedral::any_concave),
            convex_edges: between(Dihedral::any_convex),
            faces,
            edges,
            turn,
        },
        cylinders,
    )))
}

fn along(part: &Part, edge: EdgeKey, direction: Vector3, cos: f64) -> Result<bool, FeatureError> {
    let record = part.edge(edge)?;
    if record.shape(EDGE_ANGLE, EDGE_RADIUS).0 != CurveKind::Line {
        return Ok(false);
    }
    Ok(record.tangent_at_share(0.)?.raw().dot(direction).abs() >= cos)
}
