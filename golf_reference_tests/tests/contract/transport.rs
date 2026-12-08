/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

#[path = "transport_schema.rs"]
mod schema;
use schema::*;

impl From<&Vertex> for VertexData {
    fn from(v: &Vertex) -> Self {
        Self {
            point: v.point_local,
            tolerance: v.tolerance,
            maximum: v.maximum,
        }
    }
}
impl From<VertexData> for Vertex {
    fn from(v: VertexData) -> Self {
        Self {
            point_local: v.point,
            tolerance: v.tolerance,
            maximum: v.maximum,
        }
    }
}
impl From<&Edge> for EdgeData {
    fn from(e: &Edge) -> Self {
        Self {
            curve: e.curve.key,
            placement: e.placement_local,
            ends: e.ends(),
            range: e.range,
            tolerance: e.tolerance,
            maximum: e.maximum,
        }
    }
}

impl FaceData {
    fn of(f: &Face, colour: Option<golf::geometry::Colour>) -> Self {
        Self {
            surface: f.surface.key,
            placement: f.placement_local,
            same_sense: f.same_sense,
            loops: f
                .loops
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|c| CoedgeData {
                            edge: c.edge.key,
                            reversed: c.reversed,
                            pcurve: c.pcurve.as_deref().cloned(),
                        })
                        .collect()
                })
                .collect(),
            tolerance: f.tolerance,
            maximum: f.maximum,
            colour,
        }
    }
}

/// Why records could not be copied out of a part or into one.
#[derive(Debug)]
enum TransportError {
    Access(AccessError),
    Operation(golf::part::OperationError),
    /// A record refers to one the graph does not have.
    Missing(Entity),
    /// The shell has no owner, so it has no kind.
    Unowned(golf::geometry::ShellKey),
    /// The records are not all in one frame.
    Frames,
    /// No shell is an outer shell.
    NoOuterShell,
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Access(error) => write!(f, "{error}"),
            Self::Operation(error) => write!(f, "{error}"),
            Self::Missing(entity) => write!(f, "the graph has no record {entity:?}"),
            Self::Unowned(shell) => write!(f, "shell {shell:?} has no owner"),
            Self::Frames => write!(f, "the records are in more than one frame"),
            Self::NoOuterShell => write!(f, "no shell is an outer shell"),
        }
    }
}

impl From<AccessError> for TransportError {
    fn from(error: AccessError) -> Self {
        Self::Access(error)
    }
}

impl From<golf::part::OperationError> for TransportError {
    fn from(error: golf::part::OperationError) -> Self {
        Self::Operation(error)
    }
}

/// The keys a part made by [`Graph::import`] gives the exported records.
struct Imported {
    faces: BTreeMap<FaceKey, FaceKey>,
    curves: BTreeMap<CurveKey, CurveKey>,
}

impl Graph {
    fn export(part: &Part) -> Result<Self, TransportError> {
        let curves = part
            .curves()
            .map(|(key, curve)| {
                let data = match curve {
                    StoredCurve::Free(curve) => CurveData::Free((**curve).clone()),
                    StoredCurve::OnSurface {
                        surface,
                        pcurve,
                        depth,
                        ..
                    } => CurveData::OnSurface {
                        surface: surface.key,
                        pcurve: (**pcurve).clone(),
                        depth: *depth,
                    },
                };
                (key, data)
            })
            .collect();
        let entities = part
            .vertices()
            .map(|(key, _)| Entity::Vertex(key))
            .chain(part.edges().map(|(key, _)| Entity::Edge(key)))
            .chain(part.faces().map(|(key, _)| Entity::Face(key)))
            .chain(part.shells().map(|(key, _)| Entity::Shell(key)));
        Ok(Self {
            colour: part.colour(),
            placements: entities
                .map(|entity| Ok((entity, part.body_placement(entity)?)))
                .collect::<Result<_, AccessError>>()?,
            shells: part
                .shells()
                .map(|(key, shell)| {
                    let kind = part.shell_kind(key)?.ok_or(TransportError::Unowned(key))?;
                    Ok((key, (shell.face_keys().collect(), kind)))
                })
                .collect::<Result<_, TransportError>>()?,
            vertices: part
                .vertices()
                .map(|(key, vertex)| (key, VertexData::from(vertex)))
                .collect(),
            edges: part
                .edges()
                .map(|(key, edge)| (key, EdgeData::from(edge)))
                .collect(),
            faces: part
                .faces()
                .map(|(key, face)| (key, FaceData::of(face, part.own_face_colour(key))))
                .collect(),
            curves,
            surfaces: part
                .surfaces()
                .map(|(key, surface)| (key, surface.clone()))
                .collect(),
        })
    }

    /// A part of one body, in one frame, whose first outer shell bounds it and whose void shells
    /// are its voids.
    fn import(self) -> Result<(Part, Imported), TransportError> {
        use TransportError::Missing;
        let mut placements = self.placements.iter().map(|&(_, at)| at);
        let placement = placements.next().ok_or(TransportError::NoOuterShell)?;
        if placements.any(|at| at != placement) {
            return Err(TransportError::Frames);
        }
        let mut operation = golf::part::Operation::construction()?;
        let mut batch = operation.batch()?;
        let frame = batch.reserve_body(placement)?;
        batch.set_colour(self.colour)?;
        let vertices = self
            .vertices
            .into_iter()
            .map(|(key, v)| {
                let vertex = batch.add_vertex(v.point, v.tolerance)?;
                if v.maximum {
                    batch.set_vertex_tolerance(vertex, v.tolerance, true)?;
                }
                Ok((key, vertex))
            })
            .collect::<Result<BTreeMap<_, _>, TransportError>>()?;
        let surfaces = self
            .surfaces
            .into_iter()
            .map(|(key, surface)| Ok((key, batch.add_surface(Arc::new(surface))?)))
            .collect::<Result<BTreeMap<_, _>, TransportError>>()?;
        let curves = self
            .curves
            .into_iter()
            .map(|(key, data)| {
                let curve = match data {
                    CurveData::Free(curve) => batch.add_free_curve(Arc::new(curve))?,
                    CurveData::OnSurface {
                        surface,
                        pcurve,
                        depth,
                    } => batch.add_surface_curve_at_depth(
                        *surfaces
                            .get(&surface)
                            .ok_or(Missing(Entity::Surface(surface)))?,
                        Arc::new(pcurve),
                        depth,
                    )?,
                };
                Ok((key, curve))
            })
            .collect::<Result<BTreeMap<_, _>, TransportError>>()?;
        let edges = self
            .edges
            .into_iter()
            .map(|(key, e)| {
                let vertex = |key| {
                    vertices
                        .get(&key)
                        .copied()
                        .ok_or(Missing(Entity::Vertex(key)))
                };
                let edge = batch.add_edge(
                    *curves
                        .get(&e.curve)
                        .ok_or(Missing(Entity::Curve(e.curve)))?,
                    e.placement,
                    e.range,
                    [vertex(e.ends[0])?, vertex(e.ends[1])?],
                    e.tolerance,
                )?;
                if e.maximum {
                    batch.set_edge_tolerance(edge, e.tolerance, true)?;
                }
                Ok((key, edge))
            })
            .collect::<Result<BTreeMap<_, _>, TransportError>>()?;
        let faces = self
            .faces
            .into_iter()
            .map(|(key, f)| {
                let loops = f
                    .loops
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|c| {
                                let edge =
                                    *edges.get(&c.edge).ok_or(Missing(Entity::Edge(c.edge)))?;
                                Ok(golf::part::Coedge::new(edge, c.reversed)
                                    .with_pcurve(c.pcurve.map(Arc::new)))
                            })
                            .collect::<Result<Vec<_>, TransportError>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let face = batch.add_face(
                    *surfaces
                        .get(&f.surface)
                        .ok_or(Missing(Entity::Surface(f.surface)))?,
                    f.placement,
                    f.same_sense,
                    loops,
                    f.tolerance,
                )?;
                if f.maximum {
                    batch.set_face_tolerance(face, f.tolerance, true)?;
                }
                if let Some(colour) = f.colour {
                    batch.set_face_colour(face, Some(colour))?;
                }
                Ok((key, face))
            })
            .collect::<Result<BTreeMap<_, _>, TransportError>>()?;
        let mut bounding = None;
        let mut voids = Vec::new();
        for (_, (members, kind)) in self.shells {
            let members = members
                .into_iter()
                .map(|face| faces.get(&face).copied().ok_or(Missing(Entity::Face(face))))
                .collect::<Result<Vec<_>, _>>()?;
            let shell = batch.add_shell(members)?;
            match (kind, bounding) {
                (golf::part::ShellKind::Outer, None) => bounding = Some(shell),
                _ => voids.push(shell),
            }
        }
        let bounding = bounding.ok_or(TransportError::NoOuterShell)?;
        batch.finish_body(frame, bounding, voids, None)?;
        let result = batch.materialize()?;
        let imported = Imported {
            faces: faces
                .into_iter()
                .map(|(key, face)| Ok((key, result.face(face)?)))
                .collect::<Result<_, golf::part::OperationError>>()?,
            curves: curves
                .into_iter()
                .map(|(key, curve)| Ok((key, result.curve(curve)?)))
                .collect::<Result<_, golf::part::OperationError>>()?,
        };
        Ok((operation.commit()?.0, imported))
    }
}

#[test]
fn records_copied_out_and_back_give_the_same_geometry_and_colours_and_keep_no_derived_values() {
    let green = golf::geometry::Colour {
        red: 0.,
        green: 1.,
        blue: 0.,
        alpha: None,
    };
    let own = golf::geometry::Colour {
        red: 1.,
        green: 0.,
        blue: 0.5,
        alpha: Some(0.5),
    };
    let cube = cube();
    let face = cube.faces().next().expect("the cube has faces").0;
    let mut part = cube.fork().expect("an editable copy").0;
    let (_, changes) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            batch.set_colour(Some(green))?;
            let face = batch.face(face)?;
            batch.set_face_colour(face, Some(own))?;
            batch.materialize()?;
            Ok::<_, golf::part::OperationError>(())
        })
        .expect("the colours accept");
    let face = changes
        .face(face)
        .expect("the map is of the cube")
        .expect("the face remains");
    for (key, _) in part.faces() {
        part.face(key)
            .expect("the face exists")
            .domain()
            .expect("the exported face closes");
    }
    let (imported, keys) = Graph::export(&part)
        .expect("the part's records export")
        .import()
        .expect("the transport graph is complete");
    for (key, _) in part.faces() {
        let (before, after) = (
            part.face(key).expect("the face exists"),
            imported
                .face(keys.faces[&key])
                .expect("the imported face exists"),
        );
        assert_eq!(after.area(), before.area());
        assert_eq!(after.colour_or_part(), before.colour_or_part());
    }
    assert_eq!(
        imported
            .face(keys.faces[&face])
            .expect("the imported face exists")
            .colour_or_part(),
        Ok(Some(own))
    );
    assert_eq!(imported.colour(), Some(green));
    for (key, curve) in part.curves() {
        assert_eq!(
            imported
                .curve(keys.curves[&key])
                .expect("the imported curve exists")
                .borrowed(golf::spaces::Rigid::IDENTITY)
                .point(golf::geometry::Umm(0.)),
            curve
                .borrowed(golf::spaces::Rigid::IDENTITY)
                .point(golf::geometry::Umm(0.))
        );
    }
}
