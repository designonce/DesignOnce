/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_core::part::Part;
use golf_spaces::Vector3;
use golf_visibility::MeshedBody;
use golf_visibility::Visibility;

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
}

impl Approaches {
    /// The approaches of `part`, seen on `mesh`, a mesh of it.
    pub fn build(part: &Part, mesh: &MeshedBody) -> Self {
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
                    Ok(None) => {}
                    Err(error) => {
                        skipped.insert(key, FeatureError::from(error));
                    }
                },
                Surface::Cylinder(_) => {
                    if let Some(Turned::Axis(axis)) = surface.turned_about() {
                        directions.extend([axis.direction(), -axis.direction()]);
                    }
                }
                _ => {}
            }
        }
        let approaches = distinct(directions)
            .into_iter()
            .filter_map(|direction| {
                let visibility = mesh.visibility(direction).ok()?;
                Some(Approach {
                    direction: visibility.view.direction,
                    visibility,
                })
            })
            .collect::<Vec<_>>();
        for approach in &approaches {
            for s in &approach.visibility.skipped {
                skipped
                    .entry(s.face)
                    .or_insert_with(|| FeatureError::Visibility(s.error.clone()));
            }
        }
        Self {
            approaches,
            skipped: skipped
                .into_iter()
                .map(|(face, error)| Skipped {
                    entity: Entity::Face(face),
                    error,
                })
                .collect(),
        }
    }

    /// The faces judged from every approach and seen from none, in key order; none where there
    /// are no approaches.
    pub fn seen_from_none<'a>(&'a self, part: &'a Part) -> impl Iterator<Item = FaceKey> + 'a {
        let judged = |face: FaceKey| !self.skipped.iter().any(|s| s.entity == Entity::Face(face));
        part.faces().map(|(key, _)| key).filter(move |&face| {
            !self.approaches.is_empty()
                && judged(face)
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
