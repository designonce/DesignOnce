/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! STL and GLB files of meshes, and a GLB reader to check a written file holds a closed mesh.

use std::collections::HashMap;

use golf::facets::FacetBody;
use golf::facets::FacetError;
use golf::modelling_api::Colour;
use golf::modelling_api::Mesh;
use golf::modelling_api::Point3;
use serde_json::Value;
use serde_json::json;

use crate::run::DEFAULT_COLOUR;

/// Bytes in a binary STL file's header, its triangle count, and each of its triangles: a normal,
/// three corners and two bytes of attributes.
const STL_HEADER: usize = 80;
const STL_COUNT: usize = 4;
const STL_RECORD: usize = 50;

const GLB_MAGIC: u32 = 0x4654_6c67;
const GLB_VERSION: u32 = 2;
const JSON_CHUNK: u32 = 0x4e4f_534a;
const BIN_CHUNK: u32 = 0x004e_4942;
/// Bytes in a GLB file's header, and in each chunk's header.
const GLB_HEADER: usize = 12;
const CHUNK_HEADER: usize = 8;

// glTF's codes for what a buffer view holds and for the type of an accessor's components.
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;
const UNSIGNED_BYTE: u64 = 5121;
const UNSIGNED_SHORT: u64 = 5123;
const UNSIGNED_INT: u64 = 5125;
const FLOAT: u64 = 5126;
/// glTF's primitive mode for a list of triangles.
const TRIANGLES: usize = 4;

/// Why a GLB file could not be read back.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("the file ends inside its header")]
    ShortHeader,
    #[error("not a glTF 2 binary file")]
    NotGlb,
    #[error("the header's length is not the file's")]
    Length,
    #[error("a chunk runs past the end of the file")]
    ChunkPastEnd,
    #[error("the file has no JSON chunk")]
    NoJson,
    #[error("its JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("an accessor or buffer view is missing, or has no length or count")]
    Accessor,
    #[error("a view runs past the buffer")]
    ViewPastBuffer,
    #[error("a primitive is not a list of triangles")]
    NotTriangles,
    #[error("a primitive has no positions or no indices")]
    Primitive,
    #[error("positions are not 32-bit floats")]
    Positions,
    #[error("indices are not unsigned integers")]
    Indices,
    #[error("the indices are not whole triangles")]
    Triangles,
    #[error("an index is {index}, past the primitive's {positions} positions")]
    IndexPastPositions { index: u32, positions: usize },
    #[error(transparent)]
    Mesh(#[from] FacetError),
}

fn f32s(p: Point3) -> [f32; 3] {
    p.to_array().map(|x| x as f32)
}

/// A binary STL file of the meshes, one after another.
pub fn write_stl(meshes: &[&Mesh]) -> Vec<u8> {
    let count = meshes.iter().map(|m| m.triangles.len()).sum::<usize>();
    let mut out = Vec::with_capacity(STL_HEADER + STL_COUNT + STL_RECORD * count);
    let mut header = [0u8; STL_HEADER];
    let title = b"golf STL";
    header[..title.len()].copy_from_slice(title);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(count as u32).to_le_bytes());
    for mesh in meshes {
        for t in &mesh.triangles {
            let [a, b, c] = t.map(|i| mesh.points[i as usize]);
            let normal = (b - a).cross(c - a).normalize_or_zero();
            out.extend(
                [normal, a, b, c]
                    .into_iter()
                    .flat_map(f32s)
                    .flat_map(f32::to_le_bytes),
            );
            out.extend_from_slice(&0u16.to_le_bytes());
        }
    }
    out
}

/// A mesh to write into a GLB file, as one named node.
pub struct GlbPart<'a> {
    pub name: &'a str,
    pub mesh: &'a Mesh,
    pub colour: Option<Colour>,
    /// The group `show` put the part in, written as a node holding the group's parts.
    pub group: Option<&'a str>,
}

/// A mesh as a GLB file holds it: a copy of each point for each face that uses it.
struct FaceMesh {
    points: Vec<[f32; 3]>,
    /// Each copy's normal, smooth within its face and sharp between faces.
    normals: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    faces: Vec<Option<String>>,
}

/// The mesh with copies of its points by face. A triangle with a corner past the points is left
/// out.
fn points_by_face(mesh: &Mesh) -> FaceMesh {
    let mut copies = HashMap::new();
    let mut points = Vec::new();
    let mut sums = Vec::new();
    let mut triangles = Vec::new();
    let mut faces = Vec::new();
    for (t, corners) in mesh.triangles.iter().enumerate() {
        let Some(at) = corners
            .iter()
            .map(|&i| mesh.points.get(i as usize).copied())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        // Its length is twice the triangle's area, so larger triangles count for more.
        let normal = (at[1] - at[0]).cross(at[2] - at[0]);
        let face = mesh.face(t).map(|f| f.debug_record_key());
        let triangle = [0, 1, 2].map(|k| {
            let copy = *copies.entry((face, corners[k])).or_insert_with(|| {
                points.push(at[k]);
                sums.push(Point3::ZERO);
                (points.len() - 1) as u32
            });
            sums[copy as usize] += normal;
            copy
        });
        triangles.push(triangle);
        faces.push(face.map(|id| id.to_string()));
    }
    let normals = sums
        .into_iter()
        .map(|n| f32s(n.try_normalize().unwrap_or(Point3::Z)))
        .collect();
    FaceMesh {
        points: points.into_iter().map(f32s).collect(),
        normals,
        triangles,
        faces,
    }
}

/// A binary glTF file with one node, mesh and material per part, and a node for each group
/// holding its parts. Each node's `extras.name` is its name as given, which some glTF readers do
/// not keep in `name`.
pub fn write_glb(parts: &[GlbPart]) -> Vec<u8> {
    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut meshes = Vec::new();
    let mut materials = Vec::new();
    let mut nodes = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let FaceMesh {
            points,
            normals,
            triangles,
            faces,
        } = points_by_face(part.mesh);
        // glTF requires a box for positions; an empty mesh gets an empty box at the origin.
        let (min, max) = match points.first() {
            None => ([0.; 3], [0.; 3]),
            Some(&first) => points.iter().fold((first, first), |(lo, hi), p| {
                (
                    [0, 1, 2].map(|k| lo[k].min(p[k])),
                    [0, 1, 2].map(|k| hi[k].max(p[k])),
                )
            }),
        };
        let at = bin.len();
        bin.extend(points.iter().flatten().flat_map(|x| x.to_le_bytes()));
        views.push(
            json!({"buffer": 0, "byteOffset": at, "byteLength": bin.len() - at, "target": ARRAY_BUFFER}),
        );
        accessors.push(json!({
            "bufferView": views.len() - 1, "componentType": FLOAT, "count": points.len(),
            "type": "VEC3", "min": min, "max": max,
        }));
        let at = bin.len();
        bin.extend(normals.iter().flatten().flat_map(|x| x.to_le_bytes()));
        views.push(
            json!({"buffer": 0, "byteOffset": at, "byteLength": bin.len() - at, "target": ARRAY_BUFFER}),
        );
        accessors.push(json!({
            "bufferView": views.len() - 1, "componentType": FLOAT, "count": normals.len(),
            "type": "VEC3",
        }));
        let at = bin.len();
        bin.extend(triangles.iter().flatten().flat_map(|i| i.to_le_bytes()));
        views.push(
            json!({"buffer": 0, "byteOffset": at, "byteLength": bin.len() - at, "target": ELEMENT_ARRAY_BUFFER}),
        );
        accessors.push(json!({
            "bufferView": views.len() - 1, "componentType": UNSIGNED_INT,
            "count": triangles.len() * 3, "type": "SCALAR",
        }));
        let c = part.colour.unwrap_or(DEFAULT_COLOUR);
        let colour = [c.red, c.green, c.blue, c.alpha.unwrap_or(1.)];
        materials.push(json!({
            "name": part.name,
            "pbrMetallicRoughness": {"baseColorFactor": colour, "metallicFactor": 0.0, "roughnessFactor": 0.6},
            "doubleSided": false,
        }));
        meshes.push(json!({
            "name": part.name,
            "primitives": [{
                "attributes": {"POSITION": accessors.len() - 3, "NORMAL": accessors.len() - 2},
                "indices": accessors.len() - 1,
                "material": i,
                "extras": {"golf_faces": faces},
            }],
        }));
        let mut node = json!({"name": part.name, "mesh": i, "extras": {"name": part.name}});
        if let Some(group) = part.group {
            node["extras"]["group"] = json!(group);
        }
        nodes.push(node);
    }
    // Each group's name and its parts' nodes, in the order the groups first appear.
    let groups =
        parts
            .iter()
            .enumerate()
            .fold(Vec::<(&str, Vec<usize>)>::new(), |mut groups, (i, part)| {
                if let Some(name) = part.group {
                    match groups.iter_mut().find(|(g, _)| *g == name) {
                        Some((_, members)) => members.push(i),
                        None => groups.push((name, vec![i])),
                    }
                }
                groups
            });
    let roots = (0..parts.len())
        .filter(|&i| parts[i].group.is_none())
        .chain(parts.len()..parts.len() + groups.len())
        .collect::<Vec<_>>();
    nodes.extend(groups.into_iter().map(
        |(name, members)| json!({"name": name, "children": members, "extras": {"name": name}}),
    ));
    let document = json!({
        "asset": {"version": "2.0", "generator": "golf"},
        "scene": 0,
        "scenes": [{"nodes": roots}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": bin.len()}],
    });
    let mut text = document.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let total = GLB_HEADER + CHUNK_HEADER + text.len() + CHUNK_HEADER + bin.len();
    let mut out = Vec::with_capacity(total);
    for word in [
        GLB_MAGIC,
        GLB_VERSION,
        total as u32,
        text.len() as u32,
        JSON_CHUNK,
    ] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&text);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&BIN_CHUNK.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

/// The points with copies at the same position made one, and the triangles over them.
fn joined(points: Vec<Point3>, triangles: Vec<[u32; 3]>) -> (Vec<Point3>, Vec<[u32; 3]>) {
    let mut first = HashMap::new();
    let mut kept = Vec::new();
    let index = points
        .iter()
        .map(|p| {
            *first
                .entry(p.to_array().map(f64::to_bits))
                .or_insert_with(|| {
                    kept.push(*p);
                    (kept.len() - 1) as u32
                })
        })
        .collect::<Vec<_>>();
    let triangles = triangles
        .into_iter()
        .map(|t| t.map(|i| index[i as usize]))
        .collect();
    (kept, triangles)
}

/// Each node's name and mesh in a GLB file: the positions and triangle indices of its
/// primitives, which must be triangle lists of 32-bit floats and 8, 16 or 32-bit indices. Points
/// at the same position are one point, so a mesh written with a copy of a point for each face
/// reads back closed.
pub fn read_glb(bytes: &[u8]) -> Result<Vec<(String, FacetBody)>, ReadError> {
    let word = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or(ReadError::ShortHeader)
    };
    if word(0)? != GLB_MAGIC || word(4)? != GLB_VERSION {
        return Err(ReadError::NotGlb);
    }
    if word(8)? as usize != bytes.len() {
        return Err(ReadError::Length);
    }
    let mut chunks = HashMap::new();
    let mut at = GLB_HEADER;
    while at < bytes.len() {
        let length = word(at)? as usize;
        let kind = word(at + 4)?;
        let body = bytes
            .get(at + CHUNK_HEADER..at + CHUNK_HEADER + length)
            .ok_or(ReadError::ChunkPastEnd)?;
        chunks.entry(kind).or_insert(body);
        at += CHUNK_HEADER + length;
    }
    let text = chunks.get(&JSON_CHUNK).ok_or(ReadError::NoJson)?;
    let bin = chunks.get(&BIN_CHUNK).copied().unwrap_or(&[]);
    let doc: Value = serde_json::from_slice(text)?;
    let list = |key: &str| doc[key].as_array().cloned().unwrap_or_default();
    let (views, accessors, meshes) = (list("bufferViews"), list("accessors"), list("meshes"));
    let number = |v: &Value, key: &str| v[key].as_u64().map(|n| n as usize);
    // The bytes of an accessor, its component type and count.
    let data = |index: usize| -> Result<(&[u8], u64, usize), ReadError> {
        let accessor = accessors.get(index).ok_or(ReadError::Accessor)?;
        let view = number(accessor, "bufferView")
            .and_then(|v| views.get(v))
            .ok_or(ReadError::Accessor)?;
        let start =
            number(view, "byteOffset").unwrap_or(0) + number(accessor, "byteOffset").unwrap_or(0);
        let length = number(view, "byteLength").ok_or(ReadError::Accessor)?;
        let end = number(view, "byteOffset").unwrap_or(0) + length;
        let slice = bin.get(start..end).ok_or(ReadError::ViewPastBuffer)?;
        let kind = accessor["componentType"].as_u64().unwrap_or(0);
        let count = number(accessor, "count").ok_or(ReadError::Accessor)?;
        Ok((slice, kind, count))
    };
    list("nodes")
        .iter()
        .filter_map(|node| Some((node, number(node, "mesh").and_then(|m| meshes.get(m))?)))
        .map(|(node, mesh)| {
            let name = node["name"].as_str().unwrap_or("").to_owned();
            let mut points = Vec::new();
            let mut triangles = Vec::new();
            for primitive in mesh["primitives"].as_array().cloned().unwrap_or_default() {
                if number(&primitive, "mode").unwrap_or(TRIANGLES) != TRIANGLES {
                    return Err(ReadError::NotTriangles);
                }
                let (positions, kind, count) = number(&primitive["attributes"], "POSITION")
                    .ok_or(ReadError::Primitive)
                    .and_then(data)?;
                if kind != FLOAT || positions.len() < 12 * count {
                    return Err(ReadError::Positions);
                }
                let base = points.len() as u32;
                let positions_count = count;
                points.extend(positions.chunks_exact(12).take(count).map(|p| {
                    let [x, y, z] = [0, 1, 2].map(|k| {
                        f64::from(f32::from_le_bytes([
                            p[4 * k],
                            p[4 * k + 1],
                            p[4 * k + 2],
                            p[4 * k + 3],
                        ]))
                    });
                    Point3::new(x, y, z)
                }));
                let (indices, kind, count) = number(&primitive, "indices")
                    .ok_or(ReadError::Primitive)
                    .and_then(data)?;
                let size = match kind {
                    UNSIGNED_BYTE => 1,
                    UNSIGNED_SHORT => 2,
                    UNSIGNED_INT => 4,
                    _ => return Err(ReadError::Indices),
                };
                let indices = indices
                    .chunks_exact(size)
                    .take(count)
                    .map(|b| match size {
                        1 => u32::from(b[0]),
                        2 => u32::from(u16::from_le_bytes([b[0], b[1]])),
                        _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    })
                    .collect::<Vec<_>>();
                if indices.len() != count || count % 3 != 0 {
                    return Err(ReadError::Triangles);
                }
                if let Some(&index) = indices.iter().find(|&&i| i as usize >= positions_count) {
                    return Err(ReadError::IndexPastPositions {
                        index,
                        positions: positions_count,
                    });
                }
                triangles.extend(
                    indices
                        .chunks_exact(3)
                        .map(|t| [t[0] + base, t[1] + base, t[2] + base]),
                );
            }
            let (points, triangles) = joined(points, triangles);
            Ok((name, FacetBody::new(points, triangles)?))
        })
        .collect()
}
