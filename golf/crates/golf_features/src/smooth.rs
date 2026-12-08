/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::EdgeKey;
use golf_core::geometry::FaceKey;

use crate::Join;
use crate::components::components;

/// Faces joined to each other across smooth edges.
#[derive(Clone, Debug, PartialEq)]
pub struct SmoothComponent {
    /// At least two, in key order.
    pub faces: Vec<FaceKey>,
    /// The smooth edges between them, in key order.
    pub edges: Vec<EdgeKey>,
}

/// The groups of at least two faces that smooth joins connect, in the order of their first faces.
pub(crate) fn smooth_components(joins: &BTreeMap<EdgeKey, Join>) -> Vec<SmoothComponent> {
    let smooth = joins
        .iter()
        .filter(|(_, join)| join.dihedral.is_smooth())
        .collect::<Vec<_>>();
    let faces = smooth.iter().flat_map(|(_, join)| join.faces);
    let links = smooth
        .iter()
        .map(|(_, join)| (join.faces[0], join.faces[1]));
    components(faces, links)
        .into_iter()
        .filter(|faces| faces.len() > 1)
        .map(|faces| {
            let members = faces.iter().copied().collect::<BTreeSet<_>>();
            SmoothComponent {
                edges: smooth
                    .iter()
                    .filter(|(_, join)| join.within(&members))
                    .map(|&(&edge, _)| edge)
                    .collect(),
                faces,
            }
        })
        .collect()
}
