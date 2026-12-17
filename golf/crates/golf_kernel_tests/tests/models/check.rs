/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What the scripts' runner checks of each part of a model.

use std::collections::BTreeSet;

use golf_modelling_api::Group;
use golf_modelling_api::Member;
use golf_modelling_api::Part;

/// The mesh's chord tolerance, in millimetres, and its angle, in degrees.
const CHORD: f64 = 0.05;
const ANGLE: f64 = 17.;

/// Every part of the group with the names of the groups above it and its own, joined by `/`,
/// depth first.
pub fn parts(group: &Group) -> Vec<(String, &Part)> {
    group
        .members
        .iter()
        .enumerate()
        .flat_map(|(i, member)| match member {
            Member::Part(part) => {
                let name = part
                    .name()
                    .map_or_else(|| format!("part{i}"), str::to_owned);
                vec![(format!("{}/{name}", group.name), part.as_ref())]
            }
            Member::Shown { part, name, .. } => {
                vec![(format!("{}/{name}", group.name), part.as_ref())]
            }
            Member::Group(inner) => parts(inner)
                .into_iter()
                .map(|(path, part)| (format!("{}/{path}", group.name), part))
                .collect(),
        })
        .collect()
}

/// Checks the part as the runner does: it is valid, its volume is positive, it is `solids`
/// solids, and its mesh is closed with triangles on every face. The runner meshes with a chord of
/// a thousandth of the part's diagonal; this meshes with a fixed chord and angle.
pub fn check_part(path: &str, part: &Part, solids: usize) {
    check_solid(path, part, solids);
    let mesh = part.mesh(CHORD, ANGLE).expect("the part meshes");
    assert_eq!(mesh.open_edges, Vec::<[u32; 2]>::new(), "{path}: open mesh");
    let meshed = mesh.triangle_record_keys().collect::<BTreeSet<_>>();
    let faces = part
        .faces()
        .debug_record_keys()
        .into_iter()
        .collect::<BTreeSet<_>>();
    assert_eq!(meshed, faces, "{path}: faces with no triangles");
}

/// Checks the part as [`check_part`] does, except for its mesh.
pub fn check_solid(path: &str, part: &Part, solids: usize) {
    assert!(part.is_valid(), "{path}: {:?}", part.validate());
    let volume = part.volume().expect("a closed part has a volume");
    assert!(volume > 0., "{path}: volume {volume}");
    assert_eq!(part.num_solids(), solids, "{path}: solids");
}
