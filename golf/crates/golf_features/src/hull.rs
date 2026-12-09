/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::part::Part;
use golf_facets::FacetBody;
use golf_spaces::Point3;
use golf_visibility::MeshedBody;
use rayon::prelude::*;

use crate::FeatureError;
use crate::Regions;
use crate::Skipped;

/// How much of a face or an edge lies on a part's convex hull.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnHull {
    /// All of it lies on the hull.
    Fully,
    /// Some of it lies on the hull.
    Partly,
    /// None of it lies on the hull.
    Not,
}

impl OnHull {
    /// All, some or none of `on`.
    fn of(mut on: impl Iterator<Item = bool>) -> Self {
        let Some(first) = on.next() else {
            return Self::Not;
        };
        match (first, on.all(|o| o == first)) {
            (true, true) => Self::Fully,
            (false, true) => Self::Not,
            _ => Self::Partly,
        }
    }
}

/// Which faces and edges of a part lie on its convex hull.
#[derive(Clone, Debug, PartialEq)]
pub struct Hull {
    /// Each face judged, in key order.
    pub faces: BTreeMap<FaceKey, OnHull>,
    /// Each edge, in key order.
    pub edges: BTreeMap<EdgeKey, OnHull>,
    /// The faces the mesh has no triangles of, in key order.
    pub skipped: Vec<Skipped>,
}

impl Hull {
    /// The hull of `part`'s points on `mesh`, a mesh of it, and on its edges at the mesh's
    /// tolerance.
    pub fn build(part: &Part, mesh: &MeshedBody) -> Result<Self, FeatureError> {
        let mut lines = Vec::new();
        for owner in part.owners() {
            lines.extend(golf_core::mesh::edge_lines(part, owner, mesh.tolerance())?);
        }
        // Each triangle's middle too: a face swept along straight lines has all its corners on
        // its edges.
        let mut on_faces = mesh.triangles().fold(
            BTreeMap::<FaceKey, Vec<Point3>>::new(),
            |mut faces, (face, [a, b, c])| {
                faces
                    .entry(face)
                    .or_default()
                    .extend([a, b, c, (a + b + c) / 3.]);
                faces
            },
        );
        for points in on_faces.values_mut() {
            points.sort_by(|a, b| {
                a.x.total_cmp(&b.x)
                    .then(a.y.total_cmp(&b.y))
                    .then(a.z.total_cmp(&b.z))
            });
            points.dedup();
        }
        let points = lines
            .iter()
            .flat_map(|(_, points)| points.iter().copied())
            .chain(mesh.triangles().flat_map(|(_, corners)| corners))
            .collect::<Vec<_>>();
        let hull = golf_facets::convex_hull(&points)?;
        let band = mesh.margin();
        let on = |points: &[Point3]| on_hull(&hull, points, band);
        let edges = lines
            .par_iter()
            .map(|(edge, points)| (*edge, on(points)))
            .collect::<BTreeMap<_, _>>();
        let mut failed = mesh.failed().to_vec();
        failed.sort_by_key(|(face, _)| *face);
        let faces = part
            .faces()
            .collect::<Vec<_>>()
            .into_par_iter()
            .filter(|(key, _)| !failed.iter().any(|(face, _)| face == key))
            .map(|(key, _)| {
                let inside = on_faces.get(&key).map_or(&[][..], Vec::as_slice);
                let boundary = part.face(key)?.edges()?;
                let around = boundary
                    .iter()
                    .filter_map(|edge| edges.get(edge))
                    .flatten()
                    .copied();
                Ok((key, OnHull::of(on(inside).into_iter().chain(around))))
            })
            .collect::<Result<BTreeMap<_, _>, FeatureError>>()?;
        let edges = edges
            .into_iter()
            .map(|(edge, on)| (edge, OnHull::of(on.into_iter())))
            .collect();
        Ok(Self {
            faces,
            edges,
            skipped: failed
                .into_iter()
                .map(|(face, error)| Skipped {
                    entity: Entity::Face(face),
                    error: error.into(),
                })
                .collect(),
        })
    }

    /// The places in `regions` of the regions whose faces are all fully on the hull.
    pub fn regions(&self, regions: &Regions) -> Vec<usize> {
        regions
            .regions
            .iter()
            .enumerate()
            .filter(|(_, region)| {
                region
                    .faces
                    .iter()
                    .all(|face| self.faces.get(face) == Some(&OnHull::Fully))
            })
            .map(|(place, _)| place)
            .collect()
    }
}

/// Whether each point is within `band` of the hull's surface.
fn on_hull(hull: &FacetBody, points: &[Point3], band: f64) -> Vec<bool> {
    points
        .iter()
        .map(|p| hull.closest(p).is_some_and(|c| c.distance <= band))
        .collect()
}
