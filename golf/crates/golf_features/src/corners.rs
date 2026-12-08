/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::EdgeKey;
use golf_core::geometry::FaceKey;
use golf_core::geometry::VertexKey;
use golf_core::part::Part;
use itertools::Itertools;

use crate::Hints;
use crate::components::components;

/// Inside corners no round tool reaches: vertices where three concave edges between three faces
/// meet, those that share a face taken together.
#[derive(Clone, Debug, PartialEq)]
pub struct SharpCorner {
    /// In key order.
    pub vertices: Vec<VertexKey>,
    /// In key order.
    pub faces: Vec<FaceKey>,
    /// The concave edges at the vertices, in key order.
    pub edges: Vec<EdgeKey>,
}

/// The sharp corners of `part`, in the order of their first faces.
pub(crate) fn sharp_corners(part: &Part, hints: &Hints) -> Vec<SharpCorner> {
    let corners = part
        .vertices()
        .filter_map(|(vertex, _)| {
            let edges = part.vertex_edges(vertex).ok()?;
            let edges = edges.iter().copied().collect_array::<3>()?;
            let faces = edges
                .iter()
                .map(|edge| {
                    let join = hints.joins.get(edge)?;
                    join.dihedral.any_concave().then_some(join.faces)
                })
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect::<BTreeSet<_>>();
            (faces.len() == 3).then(|| (vertex, faces, edges.to_vec()))
        })
        .collect::<Vec<_>>();
    // Corners that share a face, by their places in `corners`.
    let mut at = BTreeMap::<FaceKey, Vec<usize>>::new();
    for (i, (_, faces, _)) in corners.iter().enumerate() {
        for &face in faces {
            at.entry(face).or_default().push(i);
        }
    }
    let links = at
        .values()
        .flat_map(|places| places.windows(2).map(|w| (w[0], w[1])))
        .collect::<Vec<_>>();
    let mut found = components(0..corners.len(), links)
        .into_iter()
        .map(|places| {
            let mut vertices = BTreeSet::new();
            let mut faces = BTreeSet::new();
            let mut edges = BTreeSet::new();
            for i in places {
                let (vertex, f, e) = &corners[i];
                vertices.insert(*vertex);
                faces.extend(f.iter().copied());
                edges.extend(e.iter().copied());
            }
            SharpCorner {
                vertices: vertices.into_iter().collect(),
                faces: faces.into_iter().collect(),
                edges: edges.into_iter().collect(),
            }
        })
        .collect::<Vec<_>>();
    found.sort_by_key(|c| c.faces.first().copied());
    found
}
