/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Each face's visible share on parts from golf_test_data against rays cast from points of
//! their faces, with the faces where the two differ by more than 0.05. `PARTS` names some of
//! the files, separated by commas.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use golf_core::geometry::FaceKey;
use golf_core::part::Part;
use golf_spaces::Coords;
use golf_spaces::MeshTolerance;
use golf_spaces::Vector3;
use golf_test_data::TestData;
use golf_visibility::MeshedBody;
use golf_visibility::View;

/// The chord parts are meshed for, in mm.
const CHORD: f64 = 0.05;

const DIRECTIONS: [Vector3; 4] = [Vector3::X, Vector3::Y, Vector3::Z, Vector3::new(1., 2., 3.)];

const PARTS: [&TestData; 6] = [
    &golf_test_data::CONE,
    &golf_test_data::CRYSTAL_BALL,
    &golf_test_data::TORUS_POCKET,
    &golf_test_data::TORUS_OUTER,
    &golf_test_data::TORUS_HOLES,
    &golf_test_data::S_12_24_UNC_2B,
];

fn read(data: &TestData) -> Arc<Part> {
    let read = golf_step_io::read(&data.bytes(), &Default::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    entry.clone()
}

fn tolerance() -> MeshTolerance {
    MeshTolerance::new(CHORD, 0.5)
}

/// Each owner of `part` meshed within `tolerance`, the meshes joined.
fn joined(
    part: &Part,
    tolerance: &MeshTolerance,
) -> Result<golf_core::mesh::PartMesh, golf_core::mesh::MeshError> {
    let owners = part.owners().map(|owner| {
        golf_core::mesh::mesh(part, owner, tolerance, golf_core::mesh::UvSource::Pcurve)
    });
    golf_core::mesh::join_owners(owners, tolerance)
}

/// How far off a face rays start, along its normal and toward the viewer: further than the
/// tolerances of the parts' edges, within which one face may reach past another.
const RAY_OFFSET: f64 = 1e-2;

/// Each face's share seen by rays toward the viewer from the points of the face nearest points of
/// its mesh's triangles, each moved off the face along its normal and toward the viewer by
/// [`RAY_OFFSET`]: by projected area over the triangles facing the viewer that project wider than
/// `margin`, or where there are none, by area over those that do not.
fn rays(part: &Part, view: &View, margin: f64) -> BTreeMap<FaceKey, f64> {
    let meshed = joined(part, &tolerance()).expect("the mesh");
    let faces = part
        .faces()
        .map(|(key, _)| (key, part.face(key).expect("a listed face")))
        .collect::<BTreeMap<_, _>>();
    let walls = golf_core::geometry::FaceWalls::from_prepared(
        faces
            .iter()
            .map(|(&key, face)| (key, face.ray_geometry_local())),
        1e-6,
    );
    let positions = &meshed.mesh.positions;
    // Per face: front area and seen, edge-on area and seen.
    let mut sums = BTreeMap::<FaceKey, [f64; 4]>::new();
    for t in &meshed.mesh.triangles {
        let [a, b, c] = t.vertices.map(|v| positions[v as usize]);
        let cross = (b - a).cross(c - a);
        let outward = t.normals[0] + t.normals[1] + t.normals[2];
        let normal = match cross.dot(outward) < 0. {
            true => -cross,
            false => cross,
        };
        let Some(normal) = normal.try_normalize_over(f64::MIN_POSITIVE) else {
            continue;
        };
        let [pa, pb, pc] = [a, b, c].map(|p| view.project(p));
        let twice = (pb - pa).perp_dot(pc - pa).abs();
        let longest = [pb - pa, pc - pb, pa - pc]
            .iter()
            .map(|s| s.length())
            .fold(0., f64::max);
        let narrow = longest == 0. || twice <= margin * longest;
        let edge_on = narrow && (outward / 3.).dot(view.direction).abs() <= 1e-4;
        if !edge_on && (twice == 0. || normal.dot(view.direction) <= 0.) {
            continue;
        }
        let weights = [[1., 1., 4.], [1., 4., 1.], [4., 1., 1.], [1., 1., 1.]];
        let seen = weights
            .iter()
            .filter(|w| {
                let p = (a * w[0] + b * w[1] + c * w[2]) / (w[0] + w[1] + w[2]);
                let face = &faces[&t.face];
                let Ok((_, p)) = face.nearest_local(p) else {
                    return false;
                };
                let Ok(normal) = face.surface_normal_at_local(p) else {
                    return false;
                };
                let start = p + normal * RAY_OFFSET + view.direction * RAY_OFFSET;
                walls
                    .crossed(&start, &view.direction)
                    .is_some_and(|c| c.is_empty())
            })
            .count() as f64
            / weights.len() as f64;
        let sum = sums.entry(t.face).or_default();
        match edge_on {
            false => {
                sum[0] += twice / 2.;
                sum[1] += seen * twice / 2.;
            }
            true => {
                sum[2] += cross.length() / 2.;
                sum[3] += seen * cross.length() / 2.;
            }
        }
    }
    sums.into_iter()
        .filter_map(
            |(key, [area, seen, edge, edge_seen])| match (area > 0., edge > 0.) {
                (true, _) => Some((key, seen / area)),
                (false, true) => Some((key, edge_seen / edge)),
                _ => None,
            },
        )
        .collect()
}

fn main() {
    let only = std::env::var("PARTS").unwrap_or_default();
    for data in PARTS {
        if !only.is_empty() && !only.split(',').any(|p| data.file.contains(p)) {
            continue;
        }
        let part = read(data);
        let start = Instant::now();
        let mesh = MeshedBody::new(&part, &tolerance()).expect("the mesh");
        eprintln!(
            "PART {} faces {} mesh {:.3}s deviation {:.3e} margin {:.3e}",
            data.file,
            part.faces().count(),
            start.elapsed().as_secs_f64(),
            mesh.deviation(),
            mesh.margin()
        );
        for direction in DIRECTIONS {
            let start = Instant::now();
            let found = mesh.visibility(direction).expect("the visibility");
            let seconds = start.elapsed().as_secs_f64();
            let truth = rays(&part, &found.view, mesh.margin());
            let mut worst = Vec::new();
            // Whether each face is seen whole, hidden whole or partly, by the mesh and by rays.
            let kind = |share: f64| match share {
                s if s >= 1. => "whole",
                s if s <= 0. => "hidden",
                _ => "partly",
            };
            let mut kinds = BTreeMap::<(&str, &str), usize>::new();
            for (key, face) in &found.faces {
                let (Some(share), Some(&ray)) = (face.visible_share(), truth.get(key)) else {
                    continue;
                };
                *kinds.entry((kind(share), kind(ray))).or_default() += 1;
                if kind(share) != kind(ray) {
                    eprintln!(
                        "  KIND {key:?} {:?} mesh {share:.4} rays {ray:.4} by {:?}",
                        face.facing, face.blocked_by
                    );
                }
                if (share - ray).abs() > 0.05 {
                    worst.push((*key, face.facing, share, ray, face.blocked_by.clone()));
                }
            }
            eprintln!("KINDS {} {direction} (mesh, rays): {kinds:?}", data.file);
            eprintln!(
                "VIEW {} {direction} {seconds:.3}s skipped {} faces off by over 0.05: {}",
                data.file,
                found.skipped.len(),
                worst.len()
            );
            for (key, facing, share, ray, by) in worst {
                eprintln!("  OFF {key:?} {facing:?} mesh {share:.3} rays {ray:.3} by {by:?}");
            }
        }
    }
}
