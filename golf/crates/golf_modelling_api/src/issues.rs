/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What is wrong with a part's records, and with its mesh.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::body_mesh::BodyMesh;
use golf_core::body_mesh::BodyMeshError;
use golf_core::geometry::Umm;
use golf_core::mesh::MeshError;
use golf_core::mesh::Triangle;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::VertexKey;
use golf_spaces::Point3;

use crate::EntityId;

/// A disagreement between a part's records, and the entities it is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// What kind of disagreement it is.
    pub kind: IssueKind,
    /// What disagrees, naming the entities by id.
    pub message: String,
    /// The entities the issue is about.
    pub entities: Vec<EntityId>,
}

/// What kind of disagreement an [`Issue`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IssueKind {
    /// Shells touch, cross or have the wrong containment.
    ShellContainment,
    /// An edge names a vertex the part does not have.
    MissingVertex,
    /// A face's loop names an edge the part does not have.
    MissingEdge,
    /// A shell names a face the part does not have.
    MissingFace,
    /// An edge's range does not increase, or leaves its curve.
    EdgeRange,
    /// An edge's curve ends further from its vertex than their tolerances allow.
    VertexOff,
    /// A face's loop does not join up.
    OpenLoop,
    /// The faces recorded for an edge differ from the faces whose loops use it.
    EdgeIndex,
    /// An edge is used by other than two faces.
    EdgeUses,
    /// An edge is used twice the same way, so the faces either side face opposite ways.
    Flipped,
    /// An edge, face or curve names a curve or surface the part does not have.
    MissingGeometry,
    /// A curve on a surface is not on the surface the part records for it.
    CurveSupport,
    /// A record holds a copy of an edge, face or shell other than the one the part has under its
    /// key.
    StaleHandle,
    /// What the part records about which records use which differs from the records.
    CacheIndex,
    /// A sheet holds a shell that is not a face shell with at least one face.
    SheetShell,
    /// A sheet's faces do not all join through edges they share.
    DisconnectedSheet,
    /// A wireframe holds a shell that is not a wire or point shell.
    WireframeShell,
    /// A face's mark leaves the face, meets its loops or another of its marks other than at its
    /// ends, runs along one of its edges, or is held for a face the part does not have.
    Mark,
}

impl Issue {
    pub(crate) fn of(issue: &golf_core::part::Issue) -> Self {
        use golf_core::part::Issue as I;
        let id = |e: EntityId| e.to_string();
        let (kind, message) = match *issue {
            I::ShellContainment {
                body,
                first,
                second,
            } => (
                IssueKind::ShellContainment,
                format!(
                    "{} and {} have invalid containment in {}",
                    id(first.into()),
                    id(second.into()),
                    id(body.into())
                ),
            ),
            I::ShellOrientation { body, shell } => (
                IssueKind::Flipped,
                format!(
                    "{} has the wrong orientation for {}",
                    id(shell.into()),
                    id(body.into())
                ),
            ),
            I::OpenBody { body, shell } => (
                IssueKind::EdgeUses,
                format!(
                    "{} requires a closed face shell at {}",
                    id(body.into()),
                    id(shell.into())
                ),
            ),
            I::Adjacency { child, parent } => (
                IssueKind::CacheIndex,
                format!(
                    "adjacency between {} and {} is recorded in only one direction",
                    id(child.into()),
                    id(parent.into())
                ),
            ),
            I::CurveSupport { .. } => (
                IssueKind::CurveSupport,
                "a curve is not on the surface recorded for it".to_owned(),
            ),
            I::FaceCacheReferences { face } => (
                IssueKind::CacheIndex,
                format!("cache for {} names obsolete dependencies", id(face.into())),
            ),
            I::PreparedRow { face } => (
                IssueKind::CacheIndex,
                format!(
                    "derived values for {} are missing or name no live face",
                    id(face.into())
                ),
            ),
            I::StaleEdgeHandle { edge } => (
                IssueKind::StaleHandle,
                format!(
                    "{} has a loaded handle that does not match its key",
                    id(edge.into())
                ),
            ),
            I::ShellIndex { face } => (
                IssueKind::CacheIndex,
                format!(
                    "the shells recorded for {} differ from the shells containing it",
                    id(face.into())
                ),
            ),
            I::StaleShellHandle { shell } => (
                IssueKind::StaleHandle,
                format!(
                    "{} has a loaded handle that does not match its key",
                    id(shell.into())
                ),
            ),
            I::StaleFaceHandle { face } => (
                IssueKind::StaleHandle,
                format!(
                    "{} has a loaded handle that does not match its key",
                    id(face.into())
                ),
            ),
            I::NoCurve { edge, .. } => (
                IssueKind::MissingGeometry,
                format!("{} names a curve the part does not have", id(edge.into())),
            ),
            I::NoSurface { face, .. } => (
                IssueKind::MissingGeometry,
                format!("{} names a surface the part does not have", id(face.into())),
            ),
            I::NoSupportingSurface { .. } => (
                IssueKind::MissingGeometry,
                "a curve names a surface the part does not have".to_owned(),
            ),
            I::DeadEdgeIndex { edge } => (
                IssueKind::CacheIndex,
                format!("index names missing {}", id(edge.into())),
            ),
            I::VertexIndex { vertex } => (
                IssueKind::CacheIndex,
                format!(
                    "index for {} disagrees with edge endpoints",
                    id(vertex.into())
                ),
            ),
            I::NoVertex { edge, vertex } => (
                IssueKind::MissingVertex,
                format!(
                    "{} names {}, which the part does not have",
                    id(edge.into()),
                    id(vertex.into())
                ),
            ),
            I::NoEdge { face, edge } => (
                IssueKind::MissingEdge,
                format!(
                    "a loop of {} names {}, which the part does not have",
                    id(face.into()),
                    id(edge.into())
                ),
            ),
            I::NoFace { shell, face } => (
                IssueKind::MissingFace,
                format!(
                    "{} names {}, which the part does not have",
                    id(shell.into()),
                    id(face.into())
                ),
            ),
            I::SheetShell { sheet, shell } => (
                IssueKind::SheetShell,
                format!(
                    "{} holds {}, which is not a face shell",
                    id(sheet.into()),
                    id(shell.into())
                ),
            ),
            I::DisconnectedSheet { sheet, shell } => (
                IssueKind::DisconnectedSheet,
                format!(
                    "the faces of {} in {} do not all join through shared edges",
                    id(shell.into()),
                    id(sheet.into())
                ),
            ),
            I::MarkFace { face } => (
                IssueKind::Mark,
                format!(
                    "marks are held for {}, which the part does not have",
                    id(face.into())
                ),
            ),
            I::MarkOutside { face, mark } => (
                IssueKind::Mark,
                format!(
                    "mark {mark} of {} leaves the face or meets its loops inside the mark",
                    id(face.into())
                ),
            ),
            I::MarkUnchecked {
                face,
                mark,
                ref error,
            } => (
                IssueKind::Mark,
                format!(
                    "mark {mark} of {} could not be checked: {error}",
                    id(face.into())
                ),
            ),
            I::MarkAlong { face, mark, edge } => (
                IssueKind::Mark,
                format!(
                    "mark {mark} of {} runs along {}",
                    id(face.into()),
                    id(edge.into())
                ),
            ),
            I::MarksCross {
                face,
                first,
                second,
            } => (
                IssueKind::Mark,
                format!(
                    "marks {first} and {second} of {} meet other than at their ends",
                    id(face.into())
                ),
            ),
            I::WireframeShell { wireframe, shell } => (
                IssueKind::WireframeShell,
                format!(
                    "{} holds {}, which is not a wire or point shell",
                    id(wireframe.into()),
                    id(shell.into())
                ),
            ),
            I::Range { edge } => (
                IssueKind::EdgeRange,
                format!(
                    "the range of {} does not increase, or leaves its curve",
                    id(edge.into())
                ),
            ),
            I::VertexOff {
                edge,
                end,
                distance,
                allowed,
            } => (
                IssueKind::VertexOff,
                format!(
                    "the curve of {} ends {distance:.3e} mm from its {} vertex, where {allowed:.3e} mm \
                     is allowed",
                    id(edge.into()),
                    match end {
                        0 => "start",
                        _ => "end",
                    }
                ),
            ),
            I::Unjoined {
                face,
                r#loop,
                after,
            } => (
                IssueKind::OpenLoop,
                format!(
                    "loop {loop} of {} does not join up after its coedge {after}",
                    id(face.into()),
                    loop = r#loop
                ),
            ),
            I::Index { edge } => (
                IssueKind::EdgeIndex,
                format!(
                    "the faces recorded for {} differ from the faces whose loops use it",
                    id(edge.into())
                ),
            ),
            I::Unpaired { edge, uses } => (
                IssueKind::EdgeUses,
                format!("{} is used by {uses} faces, not 2", id(edge.into())),
            ),
            I::SameWay { edge } => (
                IssueKind::Flipped,
                format!(
                    "{} is used twice the same way, so the faces either side of it face opposite \
                     ways",
                    id(edge.into())
                ),
            ),
        };
        Self {
            kind,
            message,
            entities: crate::error::issue_entities(issue),
        }
    }
}

/// Something that keeps a part's mesh from being a closed surface, where it is, the faces whose
/// triangles it is in, and the edge it is on where it is on one.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshIssue {
    /// What kind of defect it is.
    pub kind: MeshIssueKind,
    /// What the defect is, in words.
    pub message: String,
    /// Where it is, where that is known.
    pub position: Option<Point3>,
    /// The faces whose triangles the defect is in.
    pub faces: Vec<EntityId>,
    /// The edge the defect is on, where it is on one.
    pub edges: Vec<EntityId>,
}

/// What kind of defect a [`MeshIssue`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MeshIssueKind {
    /// A triangle names a point the mesh does not have, or one point twice.
    BadTriangle,
    /// A point has a coordinate that is not a finite number.
    NotFinite,
    /// A triangle's corners lie on one line.
    Collapsed,
    /// A side of a triangle is not used once each way.
    Side,
    /// The triangles round a point form more than one fan.
    Fans,
    /// A face could not be meshed, so it has no triangles.
    FaceNotMeshed,
    /// A face could not take a point the faces beside it put on their edge, so the mesh has a gap
    /// between them there.
    PointNotJoined,
    /// Two points of the mesh are one point in single precision (`f32`), as STL and GLB files hold
    /// them, so the mesh is not closed in such a file.
    SamePointInF32,
}

/// The faces of a part's mesh left without triangles and the points left out of faces, in that
/// order.
pub(crate) fn meshing_issues(part: &golf_core::part::Part, meshed: &BodyMesh) -> Vec<MeshIssue> {
    let failed = meshed.failed.iter().map(|(face, error)| {
        let face = EntityId::from(*face);
        MeshIssue {
            kind: MeshIssueKind::FaceNotMeshed,
            message: format!(
                "{face} could not be meshed, so it has no triangles: {}",
                why(error)
            ),
            position: None,
            faces: vec![face],
            edges: Vec::new(),
        }
    });
    let not_joined = meshed.not_joined.iter().map(|n| {
        let (face, edge) = (EntityId::from(n.face), EntityId::from(n.edge));
        MeshIssue {
            kind: MeshIssueKind::PointNotJoined,
            message: format!(
                "{face} could not take a point the faces beside it put on {edge}, so the mesh \
                 has a gap there: {}",
                n.reason
            ),
            position: part
                .edge(n.edge)
                .ok()
                .and_then(|e| e.curve().ok().map(|curve| curve.point(Umm(n.t)))),
            faces: vec![face],
            edges: vec![edge],
        }
    });
    failed.chain(not_joined).collect()
}

/// Why a face could not be meshed, naming no key the message's face already names.
fn why(error: &BodyMeshError) -> String {
    match error {
        BodyMeshError::Domain { error, .. } => format!("its loops give it no domain: {error}"),
        BodyMeshError::Mesh(error) => match error {
            MeshError::Triangulation { reason, .. } => {
                format!("it could not be triangulated: {reason}")
            }
            MeshError::SelfIntersectingBoundary { .. } => {
                "its boundary crosses itself however finely its edges are sampled".to_owned()
            }
            MeshError::Edge { edge } => format!("{} could not be read", EntityId::from(*edge)),
            MeshError::VertexLimit { limit, .. } => {
                format!("it reached the limit of {limit} vertices")
            }
            MeshError::Stalled { .. } => {
                "refining it stalled: far more splits were refused than made".to_owned()
            }
            MeshError::Omitted { .. } => "the mesher gave it no triangles".to_owned(),
            other => other.to_string(),
        },
        BodyMeshError::Part(error) => error.to_string(),
        BodyMeshError::Operation(error) => error.to_string(),
        BodyMeshError::PointLimit => error.to_string(),
    }
}

/// What tells the sides of a mesh of a part that run along its sheets' free edges.
pub(crate) struct SheetBoundary {
    /// The edges the sheets' faces use once.
    edges: HashSet<EdgeKey>,
    at_vertex: HashMap<VertexKey, Vec<EdgeKey>>,
    /// Where each point of the mesh came from.
    origins: Vec<golf_core::mesh::PointOrigin<VertexKey, EdgeKey, FaceKey>>,
}

impl SheetBoundary {
    pub(crate) fn of(
        part: &golf_core::part::Part,
        provenance: golf_core::body_mesh::BodyProvenance,
    ) -> Result<Self, golf_core::part::OperationError> {
        let uses =
            part.sheets()
                .try_fold(HashMap::<EdgeKey, usize>::new(), |mut uses, (_, sheet)| {
                    part.shell_record(sheet.shell)?
                        .edge_keys()
                        .for_each(|edge| *uses.entry(edge).or_default() += 1);
                    Ok::<_, golf_core::part::OperationError>(uses)
                })?;
        let edges = uses
            .into_iter()
            .filter(|&(_, n)| n == 1)
            .map(|(edge, _)| edge)
            .collect::<HashSet<_>>();
        let at_vertex = edges.iter().try_fold(
            HashMap::<VertexKey, Vec<EdgeKey>>::new(),
            |mut at_vertex, &edge| {
                part.edge_record(edge)?
                    .vertex_keys()
                    .for_each(|vertex| at_vertex.entry(vertex).or_default().push(edge));
                Ok::<_, golf_core::part::OperationError>(at_vertex)
            },
        )?;
        Ok(Self {
            edges,
            at_vertex,
            origins: provenance.origins,
        })
    }

    /// Whether the side between mesh points `a` and `b` runs along one free edge.
    fn holds(&self, [a, b]: [u32; 2]) -> bool {
        let along = |point: u32| -> &[EdgeKey] {
            match self.origins.get(point as usize) {
                Some(golf_core::mesh::PointOrigin::Edge { edge, .. }) => {
                    self.edges.get(edge).map_or(&[], std::slice::from_ref)
                }
                Some(golf_core::mesh::PointOrigin::Vertex(vertex)) => {
                    self.at_vertex.get(vertex).map_or(&[], Vec::as_slice)
                }
                _ => &[],
            }
        };
        let (first, second) = (along(a), along(b));
        first.iter().any(|edge| second.contains(edge))
    }

    fn leaves_out(boundary: Option<&Self>, issue: &golf_core::mesh::MeshIssue) -> bool {
        match (boundary, issue) {
            (
                Some(boundary),
                golf_core::mesh::MeshIssue::Side {
                    side,
                    forward,
                    backward,
                },
            ) => forward + backward == 1 && boundary.holds(*side),
            _ => false,
        }
    }
}

/// The issues of a mesh of a part, with positions and faces, but for the sides along a sheet's free
/// edges that `boundary` holds.
pub(crate) fn mesh_issues(
    mesh: &golf_core::mesh::Mesh<FaceKey>,
    boundary: Option<&SheetBoundary>,
) -> Vec<MeshIssue> {
    use golf_core::mesh::MeshIssue as I;
    let point = |i: u32| mesh.positions.get(i as usize).copied();
    let mut issues = mesh.issues(true);
    issues.retain(|issue| !SheetBoundary::leaves_out(boundary, issue));
    // The triangles at each point, made only for a mesh with issues.
    let around = match issues.is_empty() {
        true => HashMap::new(),
        false => mesh.triangles.iter().enumerate().fold(
            HashMap::<u32, Vec<usize>>::new(),
            |mut around, (t, triangle)| {
                for v in triangle.vertices {
                    around.entry(v).or_default().push(t);
                }
                around
            },
        ),
    };
    // The faces of the triangles at point `p` that `keep` keeps.
    let faces_of = |p: u32, keep: &dyn Fn(&[u32; 3]) -> bool| {
        around
            .get(&p)
            .into_iter()
            .flatten()
            .map(|&t| &mesh.triangles[t])
            .filter(|t| keep(&t.vertices))
            .map(|t| EntityId::from(t.face))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    };
    let triangle = |t: usize| mesh.triangles.get(t);
    let centre = |t: usize| {
        let corners = triangle(t)?.vertices.map(point);
        match corners {
            [Some(a), Some(b), Some(c)] => Some((a + b + c) / 3.),
            _ => None,
        }
    };
    issues
        .into_iter()
        .map(|issue| match issue {
            I::Index { triangle: t } => MeshIssue {
                kind: MeshIssueKind::BadTriangle,
                message: format!("triangle {t} names a point twice or one the mesh does not have"),
                position: None,
                faces: triangle(t).map(|t| vec![t.face.into()]).unwrap_or_default(),
                edges: Vec::new(),
            },
            I::NotFinite { point: p } => MeshIssue {
                kind: MeshIssueKind::NotFinite,
                message: format!("point {p} has a coordinate that is not a finite number"),
                position: None,
                faces: faces_of(p, &|_| true),
                edges: Vec::new(),
            },
            I::Collapsed { triangle: t } => MeshIssue {
                kind: MeshIssueKind::Collapsed,
                message: format!("the corners of triangle {t} lie on one line"),
                position: centre(t),
                faces: triangle(t).map(|t| vec![t.face.into()]).unwrap_or_default(),
                edges: Vec::new(),
            },
            I::Side {
                side: [a, b],
                forward,
                backward,
            } => MeshIssue {
                kind: MeshIssueKind::Side,
                message: format!(
                    "a side is used {forward} times one way and {backward} times the other, not \
                     once each way"
                ),
                position: point(a).zip(point(b)).map(|(a, b)| (a + b) / 2.),
                faces: faces_of(a, &|v| v.contains(&b)),
                edges: Vec::new(),
            },
            I::Fans { point: p, fans } => MeshIssue {
                kind: MeshIssueKind::Fans,
                message: format!("the triangles round a point form {fans} fans, not one"),
                position: point(p),
                faces: faces_of(p, &|_| true),
                edges: Vec::new(),
            },
        })
        .collect()
}

/// For each point, the first point that is the same point in single precision (`f32`), itself
/// where there is none before it. Zero and minus zero are one value, as a reader comparing values
/// takes them.
pub(crate) fn one_in_f32(points: &[Point3]) -> Vec<u32> {
    let mut first = HashMap::<[u32; 3], u32>::new();
    points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // Adding zero turns minus zero into zero and leaves every other value as it is.
            let key = p.to_array().map(|x| (x as f32 + 0.).to_bits());
            *first.entry(key).or_insert(i as u32)
        })
        .collect()
}

/// `triangles` with each corner moved to the point `one` gives it, as [`one_in_f32`] gives them,
/// less the triangles that become lines.
pub(crate) fn joined<T>(
    one: &[u32],
    triangles: impl IntoIterator<Item = ([u32; 3], T)>,
) -> impl Iterator<Item = ([u32; 3], T)> {
    triangles
        .into_iter()
        .map(|(t, item)| (t.map(|v| one[v as usize]), item))
        .filter(|([a, b, c], _)| a != b && b != c && c != a)
}

/// Each pair of points that are one in single precision (`f32`), as STL and GLB files hold them,
/// where the mesh with them joined is not a closed surface, but for the sides `boundary` holds;
/// none where it is one.
pub(crate) fn single_precision_issues(
    mesh: &golf_core::mesh::Mesh<FaceKey>,
    boundary: Option<&SheetBoundary>,
) -> Vec<MeshIssue> {
    use golf_core::mesh::MeshIssue as I;
    let one = one_in_f32(&mesh.positions);
    let pairs = one
        .iter()
        .enumerate()
        .filter(|&(i, &kept)| kept as usize != i)
        .map(|(i, &kept)| [kept, i as u32])
        .collect::<Vec<_>>();
    if pairs.is_empty() {
        return Vec::new();
    }
    let single = golf_core::mesh::Mesh {
        positions: mesh.positions.clone(),
        triangles: joined(&one, mesh.triangles.iter().map(|t| (t.vertices, t)))
            .map(|(vertices, t)| Triangle { vertices, ..*t })
            .collect(),
    };
    let corners = |t: usize| {
        single
            .triangles
            .get(t)
            .map_or(Vec::new(), |t| t.vertices.to_vec())
    };
    // The points of the joined mesh that its issues are at.
    let at = single
        .issues(true)
        .into_iter()
        .filter(|issue| !SheetBoundary::leaves_out(boundary, issue))
        .flat_map(|issue| match issue {
            I::Index { triangle } | I::Collapsed { triangle } => corners(triangle),
            I::NotFinite { point } | I::Fans { point, .. } => vec![point],
            I::Side { side, .. } => side.to_vec(),
        })
        .collect::<HashSet<_>>();
    if at.is_empty() {
        return Vec::new();
    }
    let faces_at = mesh.triangles.iter().fold(
        HashMap::<u32, BTreeSet<EntityId>>::new(),
        |mut faces_at, t| {
            for v in t.vertices {
                faces_at.entry(v).or_default().insert(t.face.into());
            }
            faces_at
        },
    );
    let faces_of = |p: u32| faces_at.get(&p).cloned().unwrap_or_default();
    pairs
        .into_iter()
        .filter(|[kept, _]| at.contains(kept))
        .map(|[p, q]| MeshIssue {
            kind: MeshIssueKind::SamePointInF32,
            message: format!(
                "points {p} and {q} are one point in single precision, as an STL or GLB file holds \
                 them, and the mesh is not closed there"
            ),
            position: mesh.positions.get(p as usize).copied(),
            faces: faces_of(p).union(&faces_of(q)).copied().collect(),
            edges: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use golf_core::mesh::Mesh;
    use golf_core::part::EdgeKey;
    use golf_core::part::Issue as PartIssue;
    use golf_core::part::VertexKey;
    use golf_spaces::Vector3;

    use super::*;

    fn key<T>(index: u32) -> golf_core::geometry::Key<T> {
        golf_core::geometry::Key::from_parts(index, 1).expect("version 1 is not zero")
    }

    #[test]
    fn a_point_not_joined_names_its_face_and_edge_at_the_point() {
        let mut part = crate::Part::cuboid(1., 2., 3., None).expect("a box of positive sizes");
        let (edge, rec) = part.part().edges().next().expect("a box has edges");
        let t = rec.range().0;
        let original = part
            .part()
            .edge(edge)
            .expect("box edge")
            .curve()
            .expect("box has a line")
            .point(t);
        let at = crate::Location::translation(12., 3., -4.).expect("finite translation");
        part.move_by(&at).expect("valid move");
        let inner = part.part();
        let face = inner
            .faces()
            .map(|(f, _)| f)
            .next()
            .expect("a box has faces");
        let reason = "the point cannot be joined to the chord's ends inside the face";
        let meshed = BodyMesh {
            mesh: Mesh::default(),
            deviation: None,
            over_tolerance: Vec::new(),
            record: golf_spaces::Record::default(),
            made: 0,
            failed: Vec::new(),
            not_joined: vec![golf_core::mesh::NotJoined {
                face,
                edge,
                t: t.0,
                reason,
            }],
        };
        let (face, edge_id) = (EntityId::from(face), EntityId::from(edge));
        assert_eq!(
            meshing_issues(inner, &meshed),
            vec![MeshIssue {
                kind: MeshIssueKind::PointNotJoined,
                message: format!(
                    "{face} could not take a point the faces beside it put on {edge_id}, so the \
                     mesh has a gap there: {reason}"
                ),
                position: Some(at.pose() * original),
                faces: vec![face],
                edges: vec![edge_id],
            }]
        );
    }

    #[test]
    fn each_part_issue_has_a_kind_and_names_its_entities() {
        let edge: EdgeKey = key(3);
        let face: FaceKey = key(4);
        let vertex: VertexKey = key(5);
        let cases = [
            (
                PartIssue::NoVertex { edge, vertex },
                IssueKind::MissingVertex,
                "Edge(3v1) names Vertex(5v1), which the part does not have",
            ),
            (
                PartIssue::Unpaired { edge, uses: 1 },
                IssueKind::EdgeUses,
                "Edge(3v1) is used by 1 faces, not 2",
            ),
            (
                PartIssue::Unjoined {
                    face,
                    r#loop: 0,
                    after: 2,
                },
                IssueKind::OpenLoop,
                "loop 0 of Face(4v1) does not join up after its coedge 2",
            ),
        ];
        for (part, kind, message) in cases {
            let issue = Issue::of(&part);
            assert_eq!((issue.kind, issue.message.as_str()), (kind, message));
        }
    }

    #[test]
    fn a_side_used_four_times_is_found_with_its_position_and_faces() {
        // Two tetrahedra on one face, the second's copy of it turned, so the shared face's sides
        // are each used twice each way.
        let corners = [
            [0., 0., 0.],
            [1., 0., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [1., 1., -1.],
        ];
        let triangles = [
            [0, 2, 1],
            [0, 1, 3],
            [0, 3, 2],
            [1, 2, 3],
            [0, 1, 2],
            [0, 4, 1],
            [1, 4, 2],
            [2, 4, 0],
        ];
        let a: FaceKey = key(1);
        let b: FaceKey = key(2);
        let mesh = Mesh {
            positions: corners.iter().map(|&p| Point3::from(p)).collect(),
            triangles: triangles
                .iter()
                .enumerate()
                .map(|(i, &vertices)| Triangle {
                    vertices,
                    face: if i < 4 { a } else { b },
                    normals: [Vector3::Z; 3],
                })
                .collect(),
        };
        let sides = mesh_issues(&mesh, None)
            .into_iter()
            .filter(|i| i.kind == MeshIssueKind::Side)
            .map(|i| (i.position, i.faces))
            .collect::<Vec<_>>();
        let both = vec![EntityId::from(a), EntityId::from(b)];
        assert_eq!(
            sides,
            vec![
                (Some(Point3::new(0.5, 0., 0.)), both.clone()),
                (Some(Point3::new(0., 0.5, 0.)), both.clone()),
                (Some(Point3::new(0.5, 0.5, 0.)), both),
            ]
        );
    }

    /// The mesh of `corners` and `triangles`, every triangle of one face.
    fn of_one_face(corners: &[[f64; 3]], triangles: &[[u32; 3]]) -> Mesh<FaceKey> {
        Mesh {
            positions: corners.iter().map(|&p| Point3::from(p)).collect(),
            triangles: triangles
                .iter()
                .map(|&vertices| Triangle {
                    vertices,
                    face: key(1),
                    normals: [Vector3::Z; 3],
                })
                .collect(),
        }
    }

    #[test]
    fn points_one_in_single_precision_are_issues_only_where_joining_them_opens_the_mesh() {
        // At x = 100, where single precision's step is about 8e-6.
        const NEAR: f64 = 1e-7;
        // Two tetrahedra, the second on its own copy of the first's face 0 1 2, each copied point
        // NEAR from the first's: closed by their indices, but in single precision each side of
        // that face is used twice each way.
        let corners = [
            [100., 0., 0.],
            [101., 0., 0.],
            [100., 1., 0.],
            [100., 0., 1.],
            [101., 1., -1.],
            [100. + NEAR, 0., 0.],
            [101. + NEAR, 0., 0.],
            [100. + NEAR, 1., 0.],
        ];
        let apart = of_one_face(
            &corners,
            &[
                [0, 2, 1],
                [0, 1, 3],
                [0, 3, 2],
                [1, 2, 3],
                [5, 6, 7],
                [5, 4, 6],
                [6, 4, 7],
                [7, 4, 5],
            ],
        );
        assert_eq!(mesh_issues(&apart, None), vec![]);
        let joined = single_precision_issues(&apart, None)
            .into_iter()
            .map(|i| (i.kind, i.message.split(" are ").next().map(str::to_owned)))
            .collect::<Vec<_>>();
        let pair = |p: u32, q: u32| {
            (
                MeshIssueKind::SamePointInF32,
                Some(format!("points {p} and {q}")),
            )
        };
        assert_eq!(joined, vec![pair(0, 5), pair(1, 6), pair(2, 7)]);
        // A tetrahedron with its side 0 1 split NEAR from 0: joining the split point to 0 leaves
        // out two triangles that become lines, and the rest is the closed tetrahedron.
        let split = of_one_face(
            &[
                [100., 0., 0.],
                [101., 0., 0.],
                [100., 1., 0.],
                [100., 0., 1.],
                [100. + NEAR, 0., 0.],
            ],
            &[
                [0, 2, 4],
                [4, 2, 1],
                [0, 4, 3],
                [4, 1, 3],
                [0, 3, 2],
                [1, 2, 3],
            ],
        );
        assert_eq!(mesh_issues(&split, None), vec![]);
        assert_eq!(single_precision_issues(&split, None), vec![]);
        let written = crate::Mesh {
            points: split.positions.clone(),
            triangles: split.triangles.iter().map(|t| t.vertices).collect(),
            faces: vec![EntityId::from(key::<golf_core::geometry::Face>(1)); split.triangles.len()],
            deviation: None,
            open_edges: Vec::new(),
            issues: Vec::new(),
        }
        .single_precision();
        assert_eq!(
            written.triangles,
            vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]
        );
    }

    #[test]
    fn closed_shells_that_meet_at_a_point_in_single_precision_are_an_issue() {
        // At x = 100, where single precision's step is about 8e-6.
        const NEAR: f64 = 1e-7;
        // Two tetrahedra apart by NEAR at 0 and 4: once they are one point, every side is still
        // used once each way, but the triangles round it form two fans.
        let shells = of_one_face(
            &[
                [100., 0., 0.],
                [99., 0., 0.],
                [100., 1., 0.],
                [100., 0., 1.],
                [100. + NEAR, 0., 0.],
                [101., 0., 0.],
                [100., -1., 0.],
                [100., 0., -1.],
            ],
            &[
                [0, 1, 2],
                [0, 3, 1],
                [0, 2, 3],
                [1, 3, 2],
                [4, 5, 6],
                [4, 7, 5],
                [4, 6, 7],
                [5, 7, 6],
            ],
        );
        assert_eq!(mesh_issues(&shells, None), vec![]);
        let joined = single_precision_issues(&shells, None)
            .into_iter()
            .map(|i| (i.kind, i.message, i.position))
            .collect::<Vec<_>>();
        assert_eq!(
            joined,
            vec![(
                MeshIssueKind::SamePointInF32,
                "points 0 and 4 are one point in single precision, as an STL or GLB file holds \
                 them, and the mesh is not closed there"
                    .to_owned(),
                Some(Point3::new(100., 0., 0.)),
            )]
        );
    }

    #[test]
    fn points_one_in_single_precision_that_fold_the_surface_at_other_points_are_an_issue() {
        // At x = 100, where single precision's step is about 8e-6.
        const NEAR: f64 = 1e-7;
        // An octahedron with poles 0 and 1 whose equator 2 3 4 5 passes 3 and 5 NEAR apart, not
        // beside each other: once they are one point, the sides from 3 to the poles and to 2 and
        // 4 are each used twice each way, and 3 is the only point of the pair at an issue.
        let folded = of_one_face(
            &[
                [100., 0., 1.],
                [100., 0., -1.],
                [101., 1., 0.],
                [100., 0., 0.],
                [101., -1., 0.],
                [100. + NEAR, 0., 0.],
            ],
            &[
                [0, 2, 3],
                [0, 3, 4],
                [0, 4, 5],
                [0, 5, 2],
                [1, 3, 2],
                [1, 4, 3],
                [1, 5, 4],
                [1, 2, 5],
            ],
        );
        assert_eq!(mesh_issues(&folded, None), vec![]);
        let one = one_in_f32(&folded.positions);
        let single = Mesh {
            positions: folded.positions.clone(),
            triangles: joined(&one, folded.triangles.iter().map(|t| (t.vertices, *t)))
                .map(|(vertices, t)| Triangle { vertices, ..t })
                .collect(),
        };
        let sides = single
            .issues(true)
            .into_iter()
            .map(|i| match i {
                golf_core::mesh::MeshIssue::Side { side, .. } => Some(side),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            sides,
            vec![Some([0, 3]), Some([1, 3]), Some([2, 3]), Some([3, 4])]
        );
        let reported = single_precision_issues(&folded, None)
            .into_iter()
            .map(|i| (i.kind, i.message, i.position))
            .collect::<Vec<_>>();
        assert_eq!(
            reported,
            vec![(
                MeshIssueKind::SamePointInF32,
                "points 3 and 5 are one point in single precision, as an STL or GLB file holds \
                 them, and the mesh is not closed there"
                    .to_owned(),
                Some(Point3::new(100., 0., 0.)),
            )]
        );
    }

    #[test]
    fn zero_and_minus_zero_are_one_point_in_single_precision() {
        let points = [
            Point3::new(0., 0., 1.),
            Point3::new(-0., -0., 1.),
            Point3::new(1e-50, -1e-50, 1.),
        ];
        assert_eq!(one_in_f32(&points), vec![0, 0, 0]);
    }
}
