/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_bvh::Aabb;
use golf_core::geometry::Axis;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_core::part::Part;
use golf_spaces::Vector3;
use itertools::Itertools;

use crate::AXIS_TOLERANCE;
use crate::Skipped;
use crate::components::components;
use crate::neighbors_of;

/// How far apart, in mm, the radii of the cylinders of one chain may be.
const RADIUS_TOLERANCE: f64 = 1e-5;

/// A modelled thread: two chains of cylinders about one axis, of different radii, both meeting the
/// same two NURBS faces, the thread's flanks.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    /// The axis of the larger chain's first cylinder.
    pub axis: Axis,
    /// Twice the larger chain's radius, in mm.
    pub major_diameter: f64,
    /// Twice the smaller chain's radius, in mm.
    pub minor_diameter: f64,
    /// The larger chain's cylinders, in key order.
    pub major_faces: Vec<FaceKey>,
    /// The smaller chain's cylinders, in key order.
    pub minor_faces: Vec<FaceKey>,
    /// In key order.
    pub flanks: [FaceKey; 2],
}

impl Thread {
    /// Its cylinders and flanks.
    pub fn faces(&self) -> impl Iterator<Item = FaceKey> + '_ {
        self.major_faces
            .iter()
            .chain(&self.minor_faces)
            .chain(&self.flanks)
            .copied()
    }
}

/// A chain of neighbouring cylinders of one radius about one axis.
struct Chain {
    faces: Vec<FaceKey>,
    axis: Axis,
    radius: f64,
    bounds: Aabb<Vector3>,
    /// The NURBS faces next to any of its cylinders.
    nurbs: BTreeSet<FaceKey>,
}

/// The threads of `part`, in the order of their larger chains' first cylinders.
pub(crate) fn threads(part: &Part, skipped: &mut Vec<Skipped>) -> Vec<Thread> {
    let mut cylinders = BTreeMap::new();
    let mut nurbs = BTreeSet::new();
    for (key, _) in part.faces() {
        let surface = match part.face(key).and_then(|q| q.surface()) {
            Ok(surface) => surface,
            Err(error) => {
                skipped.push(Skipped {
                    entity: Entity::Face(key),
                    error: error.into(),
                });
                continue;
            }
        };
        match (surface.as_geometry(), surface.turned_about()) {
            (Surface::Cylinder(c), Some(Turned::Axis(axis))) => {
                match part
                    .face(key)
                    .map_err(golf_core::geometry::DomainError::from)
                    .and_then(|query| query.bounds().map(golf_core::geometry::typed::Bounds::raw))
                {
                    Ok(bounds) => {
                        cylinders.insert(key, (axis, c.radius(), bounds));
                    }
                    Err(error) => skipped.push(Skipped {
                        entity: Entity::Face(key),
                        error: error.into(),
                    }),
                }
            }
            (Surface::Nurbs(_), _) => {
                nurbs.insert(key);
            }
            _ => {}
        }
    }
    let neighbors = neighbors_of(part, cylinders.keys().copied(), skipped);
    let same = |a: &FaceKey, b: &FaceKey| match (cylinders.get(a), cylinders.get(b)) {
        (Some((xa, ra, ba)), Some((xb, rb, bb))) => {
            (ra - rb).abs() <= RADIUS_TOLERANCE && xa.coaxial(xb, &ba.union(bb), AXIS_TOLERANCE)
        }
        _ => false,
    };
    let links = neighbors.iter().flat_map(|(a, found)| {
        found
            .iter()
            .filter(|b| same(a, b))
            .map(|&b| (*a, b))
            .collect::<Vec<_>>()
    });
    let chains = components(neighbors.keys().copied(), links)
        .into_iter()
        .filter_map(|faces| {
            let (axis, radius, _) = *cylinders.get(&faces[0])?;
            let bounds = faces
                .iter()
                .filter_map(|f| cylinders.get(f).map(|(_, _, b)| *b))
                .reduce(|a, b| a.union(&b))?;
            let next = faces
                .iter()
                .flat_map(|f| neighbors.get(f).into_iter().flatten())
                .filter(|f| nurbs.contains(f))
                .copied()
                .collect();
            Some(Chain {
                faces,
                axis,
                radius,
                bounds,
                nurbs: next,
            })
        })
        .collect::<Vec<_>>();
    let mut found = Vec::new();
    for [a, b] in chains.iter().array_combinations() {
        {
            if (a.radius - b.radius).abs() <= RADIUS_TOLERANCE
                || !a
                    .axis
                    .coaxial(&b.axis, &a.bounds.union(&b.bounds), AXIS_TOLERANCE)
            {
                continue;
            }
            let shared = a.nurbs.intersection(&b.nurbs).copied().collect::<Vec<_>>();
            let &[first, second] = shared.as_slice() else {
                continue;
            };
            let (major, minor) = if a.radius > b.radius { (a, b) } else { (b, a) };
            found.push(Thread {
                axis: major.axis,
                major_diameter: 2. * major.radius,
                minor_diameter: 2. * minor.radius,
                major_faces: major.faces.clone(),
                minor_faces: minor.faces.clone(),
                flanks: [first, second],
            });
        }
    }
    found.sort_by_key(|thread| thread.major_faces[0]);
    found
}
