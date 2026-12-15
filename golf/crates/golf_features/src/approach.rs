/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_core::part::Part;
use golf_spaces::Vector3;
use golf_visibility::MeshedBody;
use golf_visibility::Visibility;
use golf_visibility::VisibilityError;

use crate::FeatureError;
use crate::Skipped;

/// How far apart two unit directions may be, as the distance between them, to count as one.
pub const DIRECTION_TOLERANCE: f64 = 1e-6;

/// The largest share of a face that may be hidden from a direction for the face to be seen from
/// it: the mesh hides slivers, narrower than its margin, along the edges a small face shares with
/// faces beside it.
pub const SEEN_TOLERANCE: f64 = 0.05;

/// A direction a tool or a mould half could come from, with what can be seen from it.
#[derive(Clone, Debug)]
pub struct Approach {
    /// Unit, pointing from the part towards where it is seen from.
    pub direction: Vector3,
    /// How much of each face and edge can be seen from the direction.
    pub visibility: Visibility,
}

impl Approach {
    /// The share of `face` hidden from the direction: all of it where the face faces away or was
    /// not judged.
    pub fn hidden_share(&self, face: FaceKey) -> f64 {
        self.visibility
            .faces
            .get(&face)
            .and_then(|f| f.visible_share())
            .map_or(1., |share| (1. - share).clamp(0., 1.))
    }

    /// Whether `face` is seen: at most [`SEEN_TOLERANCE`] of it is hidden.
    pub fn sees(&self, face: FaceKey) -> bool {
        self.hidden_share(face) <= SEEN_TOLERANCE
    }
}

/// The directions a part is approached from: each plane face's outward normal and both ways
/// along each cylinder face's axis.
#[derive(Clone, Debug)]
pub struct Approaches {
    /// In order of their directions' `x`, then `y`, then `z`.
    pub approaches: Vec<Approach>,
    /// The faces whose direction or visibility could not be found, in key order.
    pub skipped: Vec<Skipped>,
    /// Directions whose visibility could not be found, in direction order.
    pub failed_directions: Vec<(Vector3, VisibilityError)>,
}

impl Approaches {
    /// The approaches of `part`, seen on `mesh`, a mesh of it.
    pub fn build(part: &Part, mesh: &MeshedBody) -> Self {
        Self::find(part, mesh, |direction| mesh.visibility(direction))
    }

    fn find(
        part: &Part,
        mesh: &MeshedBody,
        mut visibility: impl FnMut(Vector3) -> Result<Visibility, VisibilityError>,
    ) -> Self {
        let mut skipped = BTreeMap::new();
        let mut directions = Vec::new();
        for (key, _) in part.faces() {
            let surface = match part.face(key).and_then(|q| q.surface()) {
                Ok(surface) => surface,
                Err(error) => {
                    skipped.insert(key, FeatureError::from(error));
                    continue;
                }
            };
            match surface.as_geometry() {
                Surface::Plane(_) => match part
                    .face(key)
                    .map_err(golf_core::geometry::FaceError::from)
                    .and_then(|query| {
                        query
                            .plane_frame()
                            .map(|frame| frame.map(golf_core::geometry::typed::PlaneFrame::raw))
                    }) {
                    Ok(Some(frame)) => directions.push(frame.z_dir),
                    Ok(None) => {
                        skipped.insert(key, GeometryError::UndefinedFrame.into());
                    }
                    Err(error) => {
                        skipped.insert(key, FeatureError::from(error));
                    }
                },
                Surface::Cylinder(_) => {
                    if let Some(Turned::Axis(axis)) = surface.turned_about() {
                        directions.extend([axis.direction(), -axis.direction()]);
                    } else {
                        skipped.insert(key, GeometryError::UndefinedFrame.into());
                    }
                }
                _ => {}
            }
        }
        let mut approaches = Vec::new();
        let mut failed_directions = Vec::new();
        for direction in distinct(directions) {
            match visibility(direction) {
                Ok(visibility) => {
                    for s in &visibility.skipped {
                        skipped
                            .entry(s.face)
                            .or_insert_with(|| FeatureError::Visibility(s.error.clone()));
                    }
                    approaches.push(Approach {
                        direction: visibility.view.direction,
                        visibility,
                    });
                }
                Err(error) => failed_directions.push((direction, error)),
            }
        }
        for &(face, ref error) in mesh.failed() {
            skipped
                .entry(face)
                .or_insert_with(|| FeatureError::Visibility(VisibilityError::Mesh(error.clone())));
        }
        let meshed = mesh
            .triangles()
            .map(|(face, _)| face)
            .collect::<BTreeSet<_>>();
        for (face, _) in part.faces() {
            if !meshed.contains(&face) {
                skipped
                    .entry(face)
                    .or_insert(FeatureError::NoVisibilityTriangles);
            }
        }
        Self {
            approaches,
            failed_directions,
            skipped: skipped
                .into_iter()
                .map(|(face, error)| Skipped {
                    entity: Entity::Face(face),
                    error,
                })
                .collect(),
        }
    }

    /// Whether visibility was found for every approach direction of the part.
    pub fn directions_complete(&self) -> bool {
        self.failed_directions.is_empty()
            && self.skipped.iter().all(|s| {
                matches!(
                    s.error,
                    FeatureError::Visibility(_) | FeatureError::NoVisibilityTriangles
                )
            })
    }

    /// The faces judged from every approach and seen from none, in key order.
    ///
    /// Returns no faces when a direction could not be found or checked.
    pub fn seen_from_none<'a>(&'a self, part: &'a Part) -> impl Iterator<Item = FaceKey> + 'a {
        let searched = !self.approaches.is_empty() && self.directions_complete();
        let skipped = self
            .skipped
            .iter()
            .map(|s| s.entity)
            .collect::<BTreeSet<_>>();
        part.faces().map(|(key, _)| key).filter(move |&face| {
            searched
                && !skipped.contains(&Entity::Face(face))
                && self.approaches.iter().all(|a| !a.sees(face))
        })
    }
}

/// The unit directions, each once: sorted by `x`, then `y`, then `z`, and each left out where it
/// is within [`DIRECTION_TOLERANCE`] of one kept before it.
fn distinct(directions: Vec<Vector3>) -> Vec<Vector3> {
    let mut sorted = directions
        .into_iter()
        .filter_map(|d| d.try_normalize())
        // Adding zero turns a component of -0 into 0, which sorts with it.
        .map(|d| d + Vector3::ZERO)
        .collect::<Vec<_>>();
    sorted.sort_by(|a, b| {
        a.x.total_cmp(&b.x)
            .then(a.y.total_cmp(&b.y))
            .then(a.z.total_cmp(&b.z))
    });
    let mut kept: Vec<Vector3> = Vec::new();
    for d in sorted {
        if kept.iter().all(|k| (*k - d).length() > DIRECTION_TOLERANCE) {
            kept.push(d);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use golf_spaces::MeshTolerance;

    use super::*;

    #[test]
    fn a_failed_visibility_direction_is_retained_with_its_reason() {
        let part = golf_ops::cuboid(4., 3., 2.).expect("a block").0;
        let mesh = MeshedBody::new(&part, &MeshTolerance::new(0.01, 0.5))
            .expect("the block can be meshed");
        let missing = -Vector3::X;
        let found = Approaches::find(&part, &mesh, |direction| {
            if direction == missing {
                return Err(VisibilityError::Direction(direction));
            }
            mesh.visibility(direction)
        });
        assert_eq!(found.approaches.len(), 5);
        assert_eq!(
            found.failed_directions,
            [(missing, VisibilityError::Direction(missing))]
        );
        assert!(found.skipped.is_empty());
        assert!(!found.directions_complete());
    }
}
