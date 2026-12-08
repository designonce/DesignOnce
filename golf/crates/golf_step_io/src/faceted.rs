/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Faceted solids, `FACETED_BREP` with faces bounded by `POLY_LOOP`s, read into parts made of mesh
//! faces: each polygon is split into triangles, and the triangles grouped into faces where they
//! meet at less than [`FEATURE`].

use std::collections::HashMap;

use golf_core::geometry::Surface;
use golf_core::part::Colour;
use golf_core::part::Part;
use golf_facets::FacetBody;
use golf_spaces::Point3;
use golf_step::Id;
use itertools::Itertools;

use crate::error::At;
use crate::error::InstanceKind;
use crate::error::Problem;
use crate::error::Read;
use crate::error::problem;
use crate::error::unsupported;
use crate::geometry::Geometry;
use crate::shape::shell_faces;

/// The angle, in radians, two polygons may turn by across an edge and still be one face.
pub(crate) const FEATURE: f64 = 0.5;

/// Whether every face of the shell is bounded by `POLY_LOOP`s, so that it reads into mesh faces;
/// a faceted solid bounded by `EDGE_LOOP`s reads as planes instead.
pub(crate) fn poly_loops(geometry: &Geometry, shell: Id) -> Read<bool> {
    let data = geometry.data;
    for face in shell_faces(data.entity(shell).at(shell)?)? {
        let entity = data.entity(face).at(face)?;
        let Some(record) = entity
            .records
            .iter()
            .find(|r| matches!(r.name.as_str(), "FACE_SURFACE" | "ADVANCED_FACE" | "FACE"))
        else {
            return Ok(false);
        };
        for bound in record.references(1).at(face)? {
            let b = data.entity(bound).at(bound)?;
            let Some(r) = b.records.iter().find(|r| r.name.contains("BOUND")) else {
                return Ok(false);
            };
            let polygon = r.reference(1).at(bound)?;
            if data.record(polygon, "POLY_LOOP").is_err() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The part made from a faceted solid's shell. Where every face has a name, the faces of one name
/// are one face, as the writer names them; otherwise the triangles are grouped by [`FEATURE`]. A
/// mesh face takes the colour `colors` gives every one of its triangles' faces, where they share
/// one.
pub(crate) fn faceted_body(
    geometry: &Geometry,
    shell: Id,
    colors: &HashMap<Id, Colour>,
) -> Read<Part> {
    let data = geometry.data;
    let faces = shell_faces(data.entity(shell).at(shell)?)?;
    let mut index: HashMap<[u64; 3], u32> = HashMap::new();
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    // Each triangle's face name, and the names in the order they are met.
    let mut named: Vec<Option<u32>> = Vec::new();
    // Each triangle's face's colour.
    let mut coloured: Vec<Option<Colour>> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for face in faces {
        let entity = data.entity(face).at(face)?;
        let record = entity
            .records
            .iter()
            .find(|r| matches!(r.name.as_str(), "FACE_SURFACE" | "ADVANCED_FACE" | "FACE"))
            .ok_or_else(|| unsupported(face, InstanceKind::Face, entity.name()))?;
        let name = record.string(0).ok().filter(|n| !n.is_empty()).map(|n| {
            match names.iter().position(|m| m == n) {
                Some(i) => i as u32,
                None => {
                    names.push(n.to_string());
                    (names.len() - 1) as u32
                }
            }
        });
        let bounds = record.references(1).at(face)?;
        let [bound] = bounds.as_slice() else {
            return Err(problem(face, Problem::FacetedHoles));
        };
        let b = data.entity(*bound).at(*bound)?;
        let r = b
            .records
            .iter()
            .find(|r| r.name.contains("BOUND"))
            .ok_or_else(|| unsupported(*bound, InstanceKind::Bound, b.name()))?;
        let polygon_id = r.reference(1).at(*bound)?;
        let forward = r.boolean(2).at(*bound)?;
        let corners = data
            .record(polygon_id, "POLY_LOOP")
            .at(polygon_id)?
            .references(1)
            .at(polygon_id)?;
        let mut polygon = corners
            .iter()
            .map(|&c| geometry.point3(c))
            .collect::<Read<Vec<_>>>()?;
        if !forward {
            polygon.reverse();
        }
        let ids = polygon
            .iter()
            .map(|p| {
                // -0 read as 0, so that it joins.
                let p = p.map(|v| v + 0.);
                *index
                    .entry(p.to_array().map(f64::to_bits))
                    .or_insert_with(|| {
                        points.push(p);
                        (points.len() - 1) as u32
                    })
            })
            .collect::<Vec<_>>();
        for [a, b, c] in
            golf_facets::ear_clip(&polygon).ok_or_else(|| problem(polygon_id, Problem::Polygon))?
        {
            triangles.push([ids[a], ids[b], ids[c]]);
            named.push(name);
            coloured.push(colors.get(&face).copied());
        }
    }
    // A mesh face's triangles are on the same points, so each is found by its points.
    let corners = |points: &[Point3], triangle: &[u32; 3]| {
        let mut corners = triangle.map(|i| points[i as usize].to_array().map(f64::to_bits));
        corners.sort();
        corners
    };
    let colour_of = triangles
        .iter()
        .zip(coloured)
        .filter_map(|(triangle, colour)| Some((corners(&points, triangle), colour?)))
        .collect::<HashMap<_, _>>();
    let groups = named.iter().copied().collect::<Option<Vec<_>>>();
    // A shell turned inside out encloses a negative volume.
    let facets = FacetBody::new(points, triangles)
        .and_then(|f| match groups {
            Some(groups) => f.with_groups(groups),
            None => Ok(f),
        })
        .and_then(FacetBody::outward)
        .at(shell)?;
    let part = golf_core::part::from_facets(&facets, FEATURE).at(shell)?;
    if colour_of.is_empty() {
        return Ok(part);
    }
    let face_colours = part
        .faces()
        .filter_map(|(f, face)| {
            let Surface::Mesh(patch) = face.surface_local().geometry.as_ref() else {
                return None;
            };
            let points = patch.facets().points();
            let colour = patch
                .facets()
                .triangles()
                .iter()
                .map(|t| colour_of.get(&corners(points, t)).copied())
                .all_equal_value()
                .ok()??;
            Some((f, colour))
        })
        .collect::<Vec<_>>();
    let mut operation = golf_core::part::Operation::new(part).at(shell)?;
    let mut edit = operation.batch().at(shell)?;
    for (f, colour) in face_colours {
        let face = edit.face(f).at(shell)?;
        edit.set_face_colour(face, Some(colour)).at(shell)?;
    }
    edit.materialize().at(shell)?;
    Ok(operation.commit().at(shell)?.0)
}
