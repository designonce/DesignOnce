/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reconstruct only the occurrences that were drawn, in the recorded order.

use std::collections::BTreeMap;
use std::ops::Range;

use anyhow::Context;
use golf::modelling_api::EntityId;
use golf::spaces::Point3;
use golf_render::Body;
use golf_render::Scene;
use golf_session::Shown;

use crate::model_artifacts::TRANSFER_ANGLE;
use crate::model_artifacts::TRANSFER_CHORD;
use crate::render::pick_meta as meta;

pub(super) struct Replay {
    pub scene: Scene,
    /// Per placement, the triangle ranges of the owners Cinema caps individually.
    pub caps: Vec<Vec<Range<usize>>>,
}

pub(super) fn scene(
    session: &golf_session::Session,
    image: &meta::PickMetadata,
    vertices: bool,
) -> anyhow::Result<Replay> {
    let mut shown = session
        .replay_parts()
        .iter()
        .map(|s| (s.drawn_key(), s))
        .collect::<BTreeMap<_, _>>();
    let mut bodies = Vec::new();
    let mut caps = Vec::new();
    for row in &image.parts {
        let part = shown
            .remove(&row.id)
            .context("Unknown or duplicate placement in PNG")?;
        let mut body = match image.renderer.mesh {
            meta::Mesh::Session => part.replay_body()?,
            meta::Mesh::Transfer => {
                let mut ranges = Vec::new();
                let body = cinema(part, &mut ranges, !image.request.section.is_empty())?;
                caps.push(ranges);
                body
            }
        };
        body.style = if row.style == meta::Style::Hidden {
            golf_render::Style::Hidden
        } else if row.style == meta::Style::Faint {
            golf_render::Style::Faint
        } else {
            golf_render::Style::Normal
        };
        let highlights = row
            .highlight
            .iter()
            .collect::<std::collections::BTreeSet<_>>();
        body.highlighted_faces = (0..)
            .zip(&body.face_names)
            .filter_map(|(i, name)| highlights.contains(name).then_some(i))
            .collect();
        body.highlighted_edges = (0..)
            .zip(&body.edges)
            .filter_map(|(i, edge)| highlights.contains(&edge.name).then_some(i))
            .collect();
        if vertices {
            // An edge sample can end at a seam. Conversely, several edges often share a
            // single vertex. Use each saved vertex once so both the mask and the colour
            // table have exactly one entry per occurrence and vertex.
            body.edges.clear();
            body.highlighted_edges.clear();
            body.markers.clear();
            for vertex in part.part.vertices().iter() {
                let point = vertex.point(&part.part)?;
                body.markers.push(golf_render::PointMarker {
                    name: vertex.debug_record_key().to_string(),
                    position: part.location.point(point),
                });
            }
        }
        bodies.push(body);
    }
    let scene = Scene {
        bodies,
        frame: None,
        show_hidden_edges: image.request.show_hidden_edges,
        section_ghost: image.request.section_ghost,
        section: image
            .request
            .section
            .iter()
            .map(|&[x, y, z, distance]| golf_render::SectionPlane {
                normal: Point3::new(x, y, z),
                distance,
            })
            .collect(),
    };
    Ok(Replay { scene, caps })
}

// Match golf_transfer::Part::from_part. Cinema receives f32 points in each owner's
// frame. Rounding after placement changes which side of a silhouette a pixel hits.
fn cinema(shown: &Shown, caps: &mut Vec<Range<usize>>, section: bool) -> anyhow::Result<Body> {
    let part = shown.part.part();
    let tolerance = golf::mesh::Tolerance::new(TRANSFER_CHORD, TRANSFER_ANGLE.to_radians());
    let colour = shown.colour().unwrap_or(golf_session::DEFAULT_COLOUR);
    let mut body = Body {
        name: shown.name.clone(),
        positions: vec![],
        triangles: vec![],
        triangle_faces: vec![],
        face_names: vec![],
        edges: vec![],
        markers: vec![],
        colour: [colour.red, colour.green, colour.blue],
        face_colours: vec![],
        style: golf_render::Style::Normal,
        highlighted_edges: vec![],
        highlighted_faces: vec![],
        threads: vec![],
    };
    for owner in part.owners() {
        let placement = part.owner_placement(owner)?.rigid();
        let world = |point: Point3| {
            shown
                .location
                .point(placement.transform_point(point.as_vec3().as_dvec3()))
        };
        let mesh =
            golf::mesh::mesh_local(part, owner, &tolerance, golf::mesh::UvSource::Pcurve)?.mesh;
        let base = u32::try_from(body.positions.len())?;
        body.positions.extend(mesh.positions.into_iter().map(world));
        let first = body.triangles.len();
        let mut faces = BTreeMap::new();
        for triangle in mesh.triangles {
            let index = faces.entry(triangle.face).or_insert_with(|| {
                let index = body.face_names.len() as u32;
                body.face_names
                    .push(EntityId::from(triangle.face).to_string());
                index
            });
            body.triangle_faces.push(*index);
            body.triangles.push(triangle.vertices.map(|v| base + v));
        }
        // Cinema checks the bounding shell and requires a mesh for every face.
        // One owner includes its voids. An enclosed sheet is still a sheet.
        if section
            && matches!(owner, golf::part::Owner::Body(_))
            && let Some(&outer) = part.owner_shells(owner)?.first()
            && part.shell_record(outer)?.closed_by_face_uses()
            && faces.len() == part.owner_members(owner)?.faces.len()
            && first < body.triangles.len()
        {
            caps.push(first..body.triangles.len());
        }
        for (key, points) in golf::mesh::edge_lines_local(part, owner, &tolerance)? {
            body.edges.push(golf_render::Edge {
                name: EntityId::from(key).to_string(),
                points: points.into_iter().map(world).collect(),
                cosmetic: false,
            });
        }
    }
    Ok(body)
}
