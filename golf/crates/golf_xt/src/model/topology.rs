/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Topological entities and traversal between them.

use std::collections::BTreeSet;

use crate::model::AssemblyId;
use crate::model::BodyId;
use crate::model::CurveId;
use crate::model::EdgeId;
use crate::model::FaceId;
use crate::model::FinId;
use crate::model::InstanceId;
use crate::model::LoopId;
use crate::model::Model;
use crate::model::PointId;
use crate::model::RegionId;
use crate::model::Sense;
use crate::model::ShellId;
use crate::model::SurfaceId;
use crate::model::TransformId;
use crate::model::VertexId;
use crate::model::vec::Vec3;

/// The kind of body a BODY node's `body_type` code gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyType {
    /// Code 1: a solid, each of whose edges has two fins of opposite senses.
    Solid,
    /// Code 2: a wire body, whose edges have no fins, or a single point.
    Wire,
    /// Code 3: a sheet, each of whose edges has one fin, or two of opposite senses.
    Sheet,
    /// Code 6: a general body, whose edges may have any number of fins.
    General,
    /// Any other code, or 0 when the body has no `body_type`.
    Other(i64),
}

impl BodyType {
    pub(crate) fn from_code(code: i64) -> Self {
        match code {
            1 => Self::Solid,
            2 => Self::Wire,
            3 => Self::Sheet,
            6 => Self::General,
            other => Self::Other(other),
        }
    }
}

/// A part: a body or an assembly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// A BODY node.
    Body(BodyId),
    /// An ASSEMBLY node.
    Assembly(AssemblyId),
}

/// A BODY node: its fields, its region chain and the topology reached from its regions.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    /// The node's index.
    pub id: BodyId,
    /// `body_type`.
    pub body_type: BodyType,
    /// `highest_node_id`: the largest `node_id` in the body when written; `None` when unset.
    pub highest_node_id: Option<i64>,
    /// `res_linear`: the linear precision when written, in metres.
    pub res_linear: Option<f64>,
    /// `res_size`: the size box when written.
    pub res_size: Option<f64>,
    /// `state`, which the reference says to ignore.
    pub state: Option<i64>,
    /// The regions, starting with the exterior region the body's `region` field names.
    pub regions: Vec<RegionId>,
    /// The construction geometry chains: surfaces, curves and points owned by the body but not
    /// attached to its topology.
    pub construction_surfaces: Vec<SurfaceId>,
    /// The construction curves, from the body's `curve` chain.
    pub construction_curves: Vec<CurveId>,
    /// The construction points, from the body's `point` chain.
    pub construction_points: Vec<PointId>,
    /// The bodies this body's `child` field chains, in schemas that have it.
    pub children: Vec<BodyId>,
    /// The body's `owner`: the WORLD node in a partition, or a parent body.
    pub owner: Option<u32>,
    /// Every shell, face, edge and vertex reached from the regions, in the order found, each
    /// once.
    pub shells: Vec<ShellId>,
    /// Every face of [`shells`](Self::shells), each once.
    pub faces: Vec<FaceId>,
    /// Every edge of [`shells`](Self::shells), each once.
    pub edges: Vec<EdgeId>,
    /// Every vertex of [`shells`](Self::shells), each once.
    pub vertices: Vec<VertexId>,
}

impl Body {
    /// Whether the body is a single point: a wire body with one shell holding one vertex.
    pub fn is_acorn(&self, model: &Model<'_>) -> bool {
        self.body_type == BodyType::Wire
            && self.faces.is_empty()
            && self.edges.is_empty()
            && self.vertices.len() == 1
            && self.shells.len() == 1
            && self
                .shells
                .first()
                .and_then(|&s| model.shell(s))
                .is_some_and(|s| s.acorn_vertex.is_some())
    }

    /// The exterior region: the first of the chain.
    pub fn exterior(&self) -> Option<RegionId> {
        self.regions.first().copied()
    }
}

/// What a REGION node's `type` character says the region is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RegionKind {
    /// `S`: the region is inside the material.
    Solid,
    /// `V`: the region is empty space.
    Void,
    /// Any other byte, or 0 when the field is missing.
    Other(u8),
}

/// A REGION node: a volume of a body, bounded by its shells.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// The node's index.
    pub id: RegionId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// The body the region's `body` field names.
    pub body: Option<BodyId>,
    /// The region's `type`.
    pub kind: RegionKind,
    /// The shells of the region's `shell` chain, in order.
    pub shells: Vec<ShellId>,
    /// Whether this is its body's exterior region, the first of the body's region chain.
    pub exterior: bool,
}

/// Which side of a face a shell is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaceSide {
    /// The face normal points into the shell's region.
    Front,
    /// The face normal points out of the shell's region.
    Back,
}

/// A SHELL node: a connected set of faces, wireframe edges or one vertex that bounds a region.
#[derive(Clone, Debug, PartialEq)]
pub struct Shell {
    /// The node's index.
    pub id: ShellId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// The region the shell bounds.
    pub region: Option<RegionId>,
    /// The obsolete `body` field: set for shells of wire and sheet bodies and for shells
    /// bounding solid regions.
    pub body: Option<BodyId>,
    /// Faces whose normal points out of the shell's region.
    pub back_faces: Vec<FaceId>,
    /// Faces whose normal points into the shell's region.
    pub front_faces: Vec<FaceId>,
    /// Edges that bound no face.
    pub wireframe_edges: Vec<EdgeId>,
    /// The vertex of an acorn shell, which has no faces or edges.
    pub acorn_vertex: Option<VertexId>,
}

impl Shell {
    /// Each face with the side of it this shell's region lies on; a face the shell uses on both
    /// sides appears twice.
    pub fn faces(&self) -> impl Iterator<Item = (FaceId, FaceSide)> + '_ {
        let back = self.back_faces.iter().map(|&f| (f, FaceSide::Back));
        let front = self.front_faces.iter().map(|&f| (f, FaceSide::Front));
        back.chain(front)
    }
}

/// A FACE node: a bounded piece of a surface.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// The node's index.
    pub id: FaceId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// `None` for a face without a surface.
    pub surface: Option<SurfaceId>,
    /// Whether the face normal agrees with the surface's natural normal times its sense. A missing
    /// or bad `sense` field reads as [`Sense::Positive`], with a
    /// [`BadValue`](super::IssueKind::BadValue) issue.
    pub sense: Sense,
    /// The loops of the face's `loop` chain, in order; empty for a face with no boundary.
    pub loops: Vec<LoopId>,
    /// The shell for which this is a back face: the face normal points out of its region.
    pub back_shell: Option<ShellId>,
    /// The shell for which this is a front face: the face normal points into its region.
    pub front_shell: Option<ShellId>,
    /// `tolerance`, in metres; `None` when unset.
    pub tolerance: Option<f64>,
}

/// What a loop is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoopKind {
    /// A ring of fins; a ring edge without vertices makes a ring of one fin.
    Fins,
    /// An isolated loop: one vertex, reached through a fin with no edge.
    Vertex(VertexId),
}

/// A LOOP node: one boundary of a face.
#[derive(Clone, Debug, PartialEq)]
pub struct Loop {
    /// The node's index.
    pub id: LoopId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// The face the loop bounds.
    pub face: Option<FaceId>,
    /// Whether the loop is a ring of fins or an isolated vertex.
    pub kind: LoopKind,
    /// The fins in loop order, following `forward`; the face is on their left seen from the side
    /// its normal points to. Empty for an isolated loop.
    pub fins: Vec<FinId>,
}

/// A FIN node: one use of an edge by a loop, with the direction the loop runs along it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fin {
    /// The node's index.
    pub id: FinId,
    /// `None` for a dummy fin, which only gives an edge its vertices.
    pub loop_: Option<LoopId>,
    /// The edge the fin uses; `None` for the fin of an isolated loop.
    pub edge: Option<EdgeId>,
    /// Whether the fin runs the same way as its edge. A missing or bad `sense` field reads as
    /// [`Sense::Positive`], with a [`BadValue`](super::IssueKind::BadValue) issue.
    pub sense: Sense,
    /// The vertex at the fin's end, in the fin's direction.
    pub vertex: Option<VertexId>,
    /// The next fin in the loop.
    pub forward: Option<FinId>,
    /// The previous fin in the loop.
    pub backward: Option<FinId>,
    /// The next fin around the edge, clockwise looking along the edge.
    pub other: Option<FinId>,
    /// For a fin of a tolerant edge, its own curve: a trimmed SP-curve in the face's surface.
    pub curve: Option<CurveId>,
    /// `next_at_vx`: the next fin in the file's chain of fins at [`vertex`](Self::vertex).
    pub next_at_vertex: Option<FinId>,
}

impl Fin {
    /// Whether this is a dummy fin, one with no loop.
    pub fn is_dummy(&self) -> bool {
        self.loop_.is_none()
    }
}

/// What owns an edge or a vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdgeOwner {
    /// The body that owns the edge or vertex.
    Body(BodyId),
    /// A wireframe edge's shell.
    Shell(ShellId),
}

/// An EDGE node: a bounded piece of a curve, or of each fin's curve when the edge is tolerant.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    /// The node's index.
    pub id: EdgeId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// `None` for a tolerant edge, whose fins carry curves, and for an edge without geometry.
    pub curve: Option<CurveId>,
    /// The tolerance, in metres; `None` for an accurate edge.
    pub tolerance: Option<f64>,
    /// The vertex the edge starts at: that of its fins of negative sense. `None` with
    /// [`end`](Self::end) for a ring edge.
    pub start: Option<VertexId>,
    /// The vertex the edge ends at: that of its fins of positive sense. `None` with
    /// [`start`](Self::start) for a ring edge.
    pub end: Option<VertexId>,
    /// Every fin around the edge in order, dummy fins included.
    pub fins: Vec<FinId>,
    /// The edge's `owner`, when it is a body or a shell.
    pub owner: Option<EdgeOwner>,
}

/// A VERTEX node: a point where edges meet, or the point of an isolated loop or acorn shell.
#[derive(Clone, Debug, PartialEq)]
pub struct Vertex {
    /// The node's index.
    pub id: VertexId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// The position of [`point_id`](Self::point_id), in metres; `None` when the vertex has no
    /// usable POINT.
    pub point: Option<Vec3>,
    /// The POINT node the vertex's `point` field names.
    pub point_id: Option<PointId>,
    /// The tolerance, in metres; `None` for an accurate vertex.
    pub tolerance: Option<f64>,
    /// The vertex's `owner`, when it is a body or a shell.
    pub owner: Option<EdgeOwner>,
    /// Every fin that starts or ends at the vertex, and the fin of an isolated loop at it.
    pub fins: Vec<FinId>,
}

/// An ASSEMBLY node: a part made of instances of other parts.
#[derive(Clone, Debug, PartialEq)]
pub struct Assembly {
    /// The node's index.
    pub id: AssemblyId,
    /// `highest_node_id`: the largest `node_id` in the assembly when written; `None` when unset.
    pub highest_node_id: Option<i64>,
    /// `res_linear`: the linear precision when written, in metres.
    pub res_linear: Option<f64>,
    /// `res_size`: the size box when written.
    pub res_size: Option<f64>,
    /// `type`: 1 collective, 2 conjunctive, 3 disjunctive.
    pub assembly_type: Option<i64>,
    /// The instances in this assembly.
    pub instances: Vec<InstanceId>,
    /// The instances that place this assembly in others.
    pub references: Vec<InstanceId>,
    /// The construction surfaces, from the assembly's `surface` chain.
    pub construction_surfaces: Vec<SurfaceId>,
    /// The construction curves, from the assembly's `curve` chain.
    pub construction_curves: Vec<CurveId>,
    /// The construction points, from the assembly's `point` chain.
    pub construction_points: Vec<PointId>,
}

/// An INSTANCE node: one placement of a part in an assembly.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    /// The node's index.
    pub id: InstanceId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// `type`: 1 positive, 2 negative.
    pub instance_type: Option<i64>,
    /// The body or assembly placed.
    pub part: Option<Part>,
    /// The placement; `None` for the identity.
    pub transform: Option<TransformId>,
    /// The assembly the instance is in.
    pub assembly: Option<AssemblyId>,
}

/// The WORLD node of a partition file and what it chains.
#[derive(Clone, Debug, PartialEq)]
pub struct Partition {
    /// The WORLD node's index.
    pub world: u32,
    /// `alive`: true unless the partition is at its initial mark.
    pub alive: Option<bool>,
    /// `highest_id`; `None` when unset.
    pub highest_id: Option<i64>,
    /// `current_id`; `None` when unset.
    pub current_id: Option<i64>,
    /// The bodies chained from the WORLD, in order: every body the partition holds at its
    /// current state.
    pub bodies: Vec<BodyId>,
    /// The assemblies chained from the WORLD, in order.
    pub assemblies: Vec<AssemblyId>,
    /// The transforms chained from the WORLD, in order.
    pub transforms: Vec<TransformId>,
    /// The surfaces of the WORLD's `surface` chain, in order.
    pub surfaces: Vec<SurfaceId>,
    /// The curves of the WORLD's `curve` chain, in order.
    pub curves: Vec<CurveId>,
    /// The points of the WORLD's `point` chain, in order.
    pub points: Vec<PointId>,
    /// The ATTRIB_DEF chain.
    pub attribute_definitions: Vec<u32>,
}

impl Model<'_> {
    /// The fins of a face's loops, loop by loop.
    pub fn face_fins(&self, face: FaceId) -> impl Iterator<Item = FinId> + '_ {
        self.face(face)
            .into_iter()
            .flat_map(|f| &f.loops)
            .filter_map(|&l| self.loop_(l))
            .flat_map(|l| l.fins.iter().copied())
    }

    /// The edges around a face, each once, in loop order.
    pub fn face_edges(&self, face: FaceId) -> Vec<EdgeId> {
        unique(
            self.face_fins(face)
                .filter_map(|f| self.fin(f).and_then(|f| f.edge)),
        )
    }

    /// The vertices of a face, each once: those of its edges and of its isolated loops.
    pub fn face_vertices(&self, face: FaceId) -> Vec<VertexId> {
        let from_fins = self
            .face_fins(face)
            .filter_map(|f| self.fin(f))
            .flat_map(|f| [self.fin_start(f.id), f.vertex])
            .flatten();
        let isolated = self
            .face(face)
            .into_iter()
            .flat_map(|f| &f.loops)
            .filter_map(|&l| match self.loop_(l)?.kind {
                LoopKind::Vertex(v) => Some(v),
                LoopKind::Fins => None,
            });
        unique(from_fins.chain(isolated))
    }

    /// The fins of an edge that belong to loops, in order around the edge.
    pub fn edge_fins(&self, edge: EdgeId) -> impl Iterator<Item = &super::Fin> + '_ {
        self.edge(edge)
            .into_iter()
            .flat_map(|e| &e.fins)
            .filter_map(|&f| self.fin(f))
            .filter(|f| !f.is_dummy())
    }

    /// The faces an edge bounds, in order around the edge; a face appears twice when two of its
    /// fins use the edge.
    pub fn edge_faces(&self, edge: EdgeId) -> Vec<FaceId> {
        self.edge_fins(edge)
            .filter_map(|f| self.loop_(f.loop_?)?.face)
            .collect()
    }

    /// The face a fin's loop belongs to.
    pub fn fin_face(&self, fin: FinId) -> Option<FaceId> {
        self.loop_(self.fin(fin)?.loop_?)?.face
    }

    /// The vertex at a fin's start, in the fin's direction.
    pub fn fin_start(&self, fin: FinId) -> Option<VertexId> {
        let fin = self.fin(fin)?;
        let edge = self.edge(fin.edge?)?;
        match fin.sense {
            Sense::Positive => edge.start,
            Sense::Negative => edge.end,
        }
    }

    /// Every face of a shell, each once, back faces first.
    pub fn shell_faces(&self, shell: ShellId) -> Vec<FaceId> {
        unique(
            self.shell(shell)
                .into_iter()
                .flat_map(|s| s.faces().map(|(f, _)| f)),
        )
    }

    /// Every edge of a shell, each once: the edges of its faces, then its wireframe edges.
    pub fn shell_edges(&self, shell: ShellId) -> Vec<EdgeId> {
        let from_faces = self
            .shell_faces(shell)
            .into_iter()
            .flat_map(|f| self.face_edges(f));
        let wireframe = self
            .shell(shell)
            .into_iter()
            .flat_map(|s| s.wireframe_edges.iter().copied());
        unique(from_faces.chain(wireframe))
    }

    /// Every vertex of a shell, each once: those of its faces and edges, and its acorn vertex.
    pub fn shell_vertices(&self, shell: ShellId) -> Vec<VertexId> {
        let from_faces = self
            .shell_faces(shell)
            .into_iter()
            .flat_map(|f| self.face_vertices(f));
        let from_edges = self
            .shell(shell)
            .into_iter()
            .flat_map(|s| &s.wireframe_edges)
            .filter_map(|&e| self.edge(e))
            .flat_map(|e| [e.start, e.end])
            .flatten();
        let acorn = self.shell(shell).and_then(|s| s.acorn_vertex);
        unique(from_faces.chain(from_edges).chain(acorn))
    }

    /// The faces around a vertex, each once, from the fins chained at it.
    pub fn vertex_faces(&self, vertex: VertexId) -> Vec<FaceId> {
        unique(
            self.vertex_fins(vertex)
                .into_iter()
                .filter_map(|f| self.fin_face(f)),
        )
    }

    /// The edges at a vertex, each once.
    pub fn vertex_edges(&self, vertex: VertexId) -> Vec<EdgeId> {
        unique(
            self.vertex_fins(vertex)
                .into_iter()
                .filter_map(|f| self.fin(f)?.edge),
        )
    }

    /// Every fin that starts or ends at a vertex.
    pub fn vertex_fins(&self, vertex: VertexId) -> Vec<FinId> {
        self.vertex(vertex)
            .map(|v| v.fins.clone())
            .unwrap_or_default()
    }

    /// The transform of an instance, `None` for the identity or a missing transform.
    pub fn instance_transform(&self, instance: InstanceId) -> Option<&super::Transform> {
        self.transform(self.instance(instance)?.transform?)
    }
}

/// The items in first-seen order, each once.
pub(crate) fn unique<T: Copy + Ord>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut seen = BTreeSet::new();
    items.into_iter().filter(|&i| seen.insert(i)).collect()
}
