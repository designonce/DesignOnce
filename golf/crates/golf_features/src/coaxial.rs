/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_bvh::Aabb;
use golf_core::geometry::Axis;
use golf_core::geometry::CurveKind;
use golf_core::geometry::Entity;
use golf_core::geometry::Face;
use golf_core::geometry::FaceKey;
use golf_core::geometry::SpaceCurveError;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::EDGE_ANGLE;
use crate::EDGE_RADIUS;
use crate::FeatureError;
use crate::Skipped;

/// How far apart, in mm, two axes may be wherever they cross the faces' box to count as one.
pub const AXIS_TOLERANCE: f64 = 1e-3;

/// Faces about one axis.
#[derive(Clone, Debug, PartialEq)]
pub struct CoaxialGroup {
    /// The first face's axis.
    pub axis: Axis,
    /// In key order.
    pub faces: Vec<FaceKey>,
}

enum About {
    Axis(Axis),
    Centre(Point3),
}

/// The groups of faces of `part` about one axis, in the order of their first faces.
pub(crate) fn coaxial_groups(part: &Part, skipped: &mut Vec<Skipped>) -> Vec<CoaxialGroup> {
    // Each group with the box of its faces and whether its first face is a cylinder's.
    let mut groups: Vec<(CoaxialGroup, Aabb<Vector3>, bool)> = Vec::new();
    let mut centres = Vec::new();
    for (key, face) in part.faces() {
        let found = about(part, key, face).and_then(|about| match about {
            Some(About::Axis(axis)) => Ok(Some((
                axis,
                part.face(key)?
                    .bounds()
                    .map(golf_core::geometry::typed::Bounds::raw)?,
            ))),
            Some(About::Centre(centre)) => {
                centres.push((key, centre));
                Ok(None)
            }
            None => Ok(None),
        });
        match found {
            Ok(Some((axis, bounds))) => {
                match groups.iter_mut().find(|(group, held, _)| {
                    group
                        .axis
                        .coaxial(&axis, &held.union(&bounds), AXIS_TOLERANCE)
                }) {
                    Some((group, held, _)) => {
                        group.faces.push(key);
                        *held = held.union(&bounds);
                    }
                    None => groups.push((
                        CoaxialGroup {
                            axis,
                            faces: vec![key],
                        },
                        bounds,
                        matches!(face.surface_local().geometry.as_ref(), Surface::Cylinder(_)),
                    )),
                }
            }
            Ok(None) => {}
            Err(error) => skipped.push(Skipped {
                entity: Entity::Face(key),
                error,
            }),
        }
    }
    groups
        .into_iter()
        .filter_map(|(mut group, _, cylinder)| {
            group.faces.extend(
                centres
                    .iter()
                    .filter(|(_, centre)| group.axis.distance_to(*centre) <= AXIS_TOLERANCE)
                    .map(|&(key, _)| key),
            );
            group.faces.sort();
            (group.faces.len() > 1 || cylinder).then_some(group)
        })
        .collect()
}

/// The axis a face turns about, or the centre of a sphere. A face of another surface is about the
/// axis of a loop of circles where that is its only loop, or another of its loops is circles about
/// the same axis.
fn about(part: &Part, key: FaceKey, face: &Face) -> Result<Option<About>, FeatureError> {
    match part.face(key)?.surface()?.turned_about() {
        Some(Turned::Axis(axis)) => return Ok(Some(About::Axis(axis))),
        Some(Turned::Centre(centre)) => return Ok(Some(About::Centre(centre))),
        None => {}
    }
    let bounds = part
        .face(key)?
        .bounds()
        .map(golf_core::geometry::typed::Bounds::raw)?;
    let circles = face
        .loops()
        .iter()
        .map(|row| {
            let axes = row
                .iter()
                .map(|coedge| {
                    let edge = &*coedge.edge;
                    Ok(match edge.shape(EDGE_ANGLE, EDGE_RADIUS).0 {
                        CurveKind::Circle => part
                            .edge(coedge.edge.key)?
                            .axis(EDGE_ANGLE, EDGE_RADIUS)?
                            .map(golf_core::geometry::typed::Axis::raw),
                        _ => None,
                    })
                })
                .collect::<Result<Option<Vec<Axis>>, SpaceCurveError>>()?;
            Ok(axes.and_then(|axes| {
                let first = *axes.first()?;
                axes.iter()
                    .all(|axis| first.coaxial(axis, &bounds, AXIS_TOLERANCE))
                    .then_some(first)
            }))
        })
        .collect::<Result<Vec<Option<Axis>>, FeatureError>>()?;
    Ok(circles.iter().enumerate().find_map(|(k, axis)| {
        let axis = (*axis)?;
        let shared = circles.len() == 1
            || circles.iter().enumerate().any(|(j, other)| {
                j != k && other.is_some_and(|o| axis.coaxial(&o, &bounds, AXIS_TOLERANCE))
            });
        shared.then_some(About::Axis(axis))
    }))
}
