/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;

use golf_core::geometry as g;
use golf_core::part as b;
use golf_spaces::Point3;

use crate::Coedge;
use crate::Colour;
use crate::CurveEntry;
use crate::Edge;
use crate::EdgeLine;
use crate::Error;
use crate::Face;
use crate::FaceMark;
use crate::FaceMarks;
use crate::FaceMesh;
use crate::Id;
use crate::Model;
use crate::Part;
use crate::RecordError;
use crate::Reference;
use crate::SurfaceEntry;
use crate::Table;
use crate::Thread;
use crate::Vertex;
use crate::geometry::CurveRecord;
use crate::geometry::PcurveRecord;
use crate::geometry::PlacedCurveRecord;
use crate::geometry::StoredCurveRecord;
use crate::geometry::SurfaceRecord;
use crate::geometry::Transform;

/// How [`Model::from_assembly`] and [`Part::from_part`] write parts. The default writes no meshes.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Writes each face's mesh and each edge's line at this tolerance.
    pub meshes: Option<golf_core::mesh::Tolerance>,
}

impl<T> From<golf_core::geometry::Key<T>> for Id {
    fn from(key: golf_core::geometry::Key<T>) -> Self {
        Self {
            index: key.index(),
            version: key.version(),
        }
    }
}

impl Id {
    /// The text scripts and `inspect` name a record by, such as `Face(3v1)`.
    pub fn text(self, kind: &str) -> String {
        format!("{kind}({}v{})", self.index, self.version)
    }
}

impl Model {
    /// The model of `assembly`: every part it holds, each once, and its tree of nodes and
    /// leaves. A face that does not mesh has no mesh, and [`warnings`](Self::warnings) names it.
    ///
    /// # Errors
    ///
    /// The errors of [`Part::from_part`], and [`Error::Assembly`] or [`Error::Tree`] when
    /// the tree can't be written.
    pub fn from_assembly(assembly: &b::Assembly, options: &Options) -> Result<Self, Error> {
        Self::assembly_parts(assembly, options, false)
    }

    /// The model of `assembly`, as [`from_assembly`](Self::from_assembly) writes it, with only the
    /// parts its leaves use.
    ///
    /// # Errors
    ///
    /// Those of [`from_assembly`](Self::from_assembly).
    pub fn from_visible_assembly(assembly: &b::Assembly, options: &Options) -> Result<Self, Error> {
        Self::assembly_parts(assembly, options, true)
    }

    fn assembly_parts(
        assembly: &b::Assembly,
        options: &Options,
        visible_only: bool,
    ) -> Result<Self, Error> {
        let tree = crate::Assembly::from_kernel(assembly)?;
        let visible: std::collections::HashSet<_> =
            tree.leaves.iter().map(|leaf| leaf.part).collect();
        let mut parts = Vec::new();
        for (key, part) in assembly.parts() {
            if visible_only && !visible.contains(&key.into()) {
                continue;
            }
            let (row, _) = Part::from_part(part, options)?;
            parts.push(row);
        }
        let mut model = Self {
            parts,
            assembly: tree,
            ..Default::default()
        };
        model.warnings = model.mesh_warnings();
        Ok(model)
    }

    pub(crate) fn mesh_warnings(&self) -> Vec<String> {
        let tree = &self.assembly;
        let mut names = HashMap::new();
        for leaf in &tree.leaves {
            names.entry(leaf.part).or_insert(leaf.name.as_str());
        }
        self.parts
            .iter()
            .flat_map(|part| {
                let name = part
                    .name
                    .as_deref()
                    .or_else(|| names.get(&part.ownership.part).copied())
                    .unwrap_or("part");
                part.faces.iter().filter_map(move |face| {
                    face.mesh_warning
                        .as_ref()
                        .map(|warning| format!("{name}: {warning}"))
                })
            })
            .collect()
    }
}

impl From<g::Colour> for Colour {
    fn from(c: g::Colour) -> Self {
        Self {
            rgb: [c.red, c.green, c.blue],
            alpha: c.alpha,
        }
    }
}

impl Colour {
    pub(crate) fn from_kernel(c: g::Colour) -> Result<Self, Error> {
        Self::from(c).checked()
    }
}

impl Vertex {
    pub(crate) fn check_point(&self) -> Result<(), Error> {
        crate::geometry::finite(self.point).map(|_| ())
    }
}

/// Each key's index in its table in the file, in the order the keys are given.
fn indices<K: Copy + Eq + std::hash::Hash>(
    keys: impl Iterator<Item = K>,
) -> Result<HashMap<K, u32>, Error> {
    keys.enumerate()
        .map(|(i, key)| Ok((key, u32::try_from(i)?)))
        .collect()
}

fn index<K: Eq + std::hash::Hash>(
    table: &HashMap<K, u32>,
    key: &K,
    kind: Table,
) -> Result<Reference, Error> {
    table
        .get(key)
        .map(|&i| Reference::Index(i))
        .ok_or(Error::Records(RecordError::Missing(kind)))
}

fn f32s(p: Point3) -> [f32; 3] {
    p.to_array().map(|v| v as f32)
}

impl Part {
    /// The part, and what could not be written, such as a face that did not mesh.
    pub fn from_part(part: &b::Part, options: &Options) -> Result<(Self, Vec<String>), Error> {
        part.check_committed_source()?;
        let edges = part.edges().collect::<Vec<_>>();
        let faces = part.faces().collect::<Vec<_>>();
        let surfaces = part.surfaces().collect::<Vec<_>>();
        let curves = part.curves().collect::<Vec<_>>();
        let surface_index = indices(surfaces.iter().map(|(k, _)| *k))?;
        let curve_index = indices(curves.iter().map(|(k, _)| *k))?;
        let vertex_index = indices(part.vertices().map(|(k, _)| k))?;
        let edge_index = indices(edges.iter().map(|(k, _)| *k))?;
        let face_index = indices(faces.iter().map(|(k, _)| *k))?;

        let mut failures = std::collections::BTreeMap::new();
        let (mut meshes, mut lines) = (HashMap::new(), HashMap::new());
        // Each owner's mesh and edge lines, in its own frame, by face and by edge.
        if let Some(tolerance) = &options.meshes {
            for owner in part.owners() {
                let meshed = golf_core::mesh::mesh_local(
                    part,
                    owner,
                    tolerance,
                    golf_core::mesh::UvSource::Pcurve,
                )?;
                meshes.extend(split_by_face(&meshed.mesh));
                failures.extend(meshed.failed.iter().map(|(face, error)| {
                    (
                        *face,
                        format!("{} was not meshed: {error}", Id::from(*face).text("Face")),
                    )
                }));
                lines.extend(golf_core::mesh::edge_lines_local(part, owner, tolerance)?);
            }
        }

        Ok((
            Self {
                curves: curves
                    .iter()
                    .map(|(key, curve)| {
                        Ok(CurveEntry {
                            id: Id::from(*key),
                            curve: stored_curve(curve, &surface_index)?,
                        })
                    })
                    .collect::<Result<_, Error>>()?,
                surfaces: surfaces
                    .iter()
                    .map(|(key, surface)| {
                        Ok(SurfaceEntry {
                            id: Id::from(*key),
                            surface: SurfaceRecord::from_kernel(surface)?,
                        })
                    })
                    .collect::<Result<_, Error>>()?,
                vertices: part
                    .vertices()
                    .map(|(key, v)| {
                        let vertex = Vertex {
                            id: Id::from(key),
                            point: v.point_local().to_array(),
                            tolerance: v.tolerance(),
                            maximum: v.tolerance_is_maximum(),
                        };
                        vertex.check_point()?;
                        Ok(vertex)
                    })
                    .collect::<Result<_, Error>>()?,
                edges: edges
                    .iter()
                    .map(|(key, e)| {
                        let [start, end] = e.ends();
                        Ok(Edge {
                            id: Id::from(*key),
                            curve: index(&curve_index, &e.curve.key, Table::Curves)?,
                            placement: Transform::from_kernel(e.placement_local),
                            range: [e.range.0.0, e.range.1.0],
                            ends: [
                                index(&vertex_index, &start, Table::Vertices)?,
                                index(&vertex_index, &end, Table::Vertices)?,
                            ],
                            tolerance: e.tolerance,
                            maximum: e.maximum,
                            line: lines.remove(key).map(|points: Vec<Point3>| EdgeLine {
                                points: points.into_iter().map(f32s).collect(),
                            }),
                        })
                    })
                    .collect::<Result<_, Error>>()?,
                faces: faces
                    .iter()
                    .map(|(key, f)| {
                        Ok(Face {
                            id: Id::from(*key),
                            surface: index(&surface_index, &f.surface.key, Table::Surfaces)?,
                            placement: Transform::from_kernel(f.placement_local),
                            same_sense: f.same_sense,
                            loops: f
                                .loops
                                .iter()
                                .map(|l| {
                                    l.iter()
                                        .map(|c| {
                                            Ok(Coedge {
                                                edge: index(
                                                    &edge_index,
                                                    &c.edge.key,
                                                    Table::Edges,
                                                )?,
                                                reversed: c.reversed,
                                                pcurve: c
                                                    .pcurve
                                                    .as_deref()
                                                    .map(PcurveRecord::from_kernel)
                                                    .transpose()?,
                                            })
                                        })
                                        .collect::<Result<_, Error>>()
                                })
                                .collect::<Result<_, Error>>()?,
                            tolerance: f.tolerance,
                            maximum: f.maximum,
                            colour: part
                                .own_face_colour(*key)
                                .map(Colour::from_kernel)
                                .transpose()?,
                            mesh: meshes.remove(key),
                            mesh_warning: failures.get(key).cloned(),
                        })
                    })
                    .collect::<Result<_, Error>>()?,
                colour: part.colour().map(Colour::from_kernel).transpose()?,
                name: part.name().map(str::to_owned),
                ownership: crate::Ownership::from_kernel(part)?,
                marks: part
                    .marks()
                    .map(|(face, _)| {
                        let surface = part.face_record(face)?.owned_surface_local();
                        Ok(FaceMarks {
                            face: index(&face_index, &face, Table::Faces)?,
                            marks: part
                                .face_marks(face)
                                .map(|(key, mark)| face_mark(key, mark, &surface, options))
                                .collect::<Result<_, Error>>()?,
                        })
                    })
                    .collect::<Result<_, Error>>()?,
                threads: part
                    .threads()
                    .map(|(key, _)| {
                        Thread::from_kernel(part, key, |face| {
                            index(&face_index, &face, Table::Faces)
                        })
                    })
                    .collect::<Result<_, Error>>()?,
                face_notes: part
                    .face_notes()
                    .map(|(key, note)| crate::FaceNote::from_kernel(key, note, &face_index))
                    .collect::<Result<_, Error>>()?,
                program: part.program().map(str::to_owned),
            },
            failures.into_values().collect(),
        ))
    }
}

/// The mark, with a line through points at the mesh tolerance in the face's frame, as edges have.
fn face_mark(
    key: g::MarkKey,
    mark: &g::Mark,
    surface: &std::sync::Arc<g::Placed<g::Surface>>,
    options: &Options,
) -> Result<FaceMark, Error> {
    let (from, to) = mark.range();
    let line = options
        .meshes
        .as_ref()
        .map(|tolerance| {
            let curve = mark.curve_on(surface.clone())?;
            Ok::<_, Error>(EdgeLine {
                points: curve
                    .plan((from, to), tolerance)
                    .value
                    .into_iter()
                    .map(|t| f32s(curve.point(g::Umm(t))))
                    .collect(),
            })
        })
        .transpose()?;
    Ok(FaceMark {
        id: Id::from(key),
        pcurve: PcurveRecord::from_kernel(mark.pcurve())?,
        range: [from.0, to.0],
        tolerance: mark.tolerance,
        line,
    })
}

fn stored_curve(
    curve: &g::StoredCurve,
    surfaces: &HashMap<g::SurfaceKey, u32>,
) -> Result<StoredCurveRecord, Error> {
    Ok(match curve {
        g::StoredCurve::Free(curve) => StoredCurveRecord::Free {
            curve: CurveRecord::from_kernel(curve)?,
        },
        g::StoredCurve::OnSurface {
            surface,
            pcurve,
            depth,
            free,
            ..
        } => StoredCurveRecord::OnSurface {
            surface: index(surfaces, &surface.key, Table::Surfaces)?,
            pcurve: PcurveRecord::from_kernel(pcurve)?,
            depth: *depth,
            free: free
                .as_deref()
                .map(|placed| {
                    Ok::<_, Error>(Box::new(PlacedCurveRecord {
                        curve: CurveRecord::from_kernel(&placed.geometry)?,
                        placement: Transform::from_kernel(placed.isometry),
                    }))
                })
                .transpose()?,
        },
    })
}

/// Each face's triangles with their own copies of their points, so normals are the face's own.
fn split_by_face(mesh: &golf_core::mesh::Mesh) -> HashMap<g::FaceKey, FaceMesh> {
    let mut copies = HashMap::<(g::FaceKey, u32), u32>::new();
    let mut faces = HashMap::<g::FaceKey, FaceMesh>::new();
    for triangle in &mesh.triangles {
        let face = faces.entry(triangle.face).or_default();
        let corners = [0, 1, 2].map(|k| {
            let point = triangle.vertices[k];
            *copies.entry((triangle.face, point)).or_insert_with(|| {
                face.positions.push(f32s(mesh.positions[point as usize]));
                face.normals
                    .push(triangle.normals[k].to_array().map(|v| v as f32));
                (face.positions.len() - 1) as u32
            })
        });
        face.triangles.push(corners);
    }
    // A flat face's points share one normal, written once.
    for face in faces.values_mut() {
        if face.normals.windows(2).all(|pair| pair[0] == pair[1]) {
            face.normals.truncate(1);
        }
    }
    faces
}
