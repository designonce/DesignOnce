/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What is wrong with a part's records, and with its mesh.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::geometry::Umm;
use golf_core::mesh::MeshError;
use golf_core::mesh::PartMesh;
use golf_core::mesh::SideRule;
use golf_core::mesh::Triangle;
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
    pub entities: Vec<Option<crate::EntityHandle>>,
    /// Exact keys, including internal and missing records.
    pub debug_record_keys: Vec<EntityId>,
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
                    "{} of {} leaves the face or meets its loops inside the mark",
                    id(mark.into()),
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
                    "{} of {} could not be checked: {error}",
                    id(mark.into()),
                    id(face.into())
                ),
            ),
            I::MarkAlong { face, mark, edge } => (
                IssueKind::Mark,
                format!(
                    "{} of {} runs along {}",
                    id(mark.into()),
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
                    "{} and {} of {} meet other than at their ends",
                    id(first.into()),
                    id(second.into()),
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
            entities: Vec::new(),
            debug_record_keys: crate::error::issue_entities(issue),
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
    pub faces: Vec<Option<crate::EntityHandle>>,
    /// Exact face keys corresponding to the diagnostic entries.
    pub debug_face_keys: Vec<EntityId>,
    /// The edge the defect is on, where it is on one.
    pub edges: Vec<Option<crate::EntityHandle>>,
    /// Exact edge keys corresponding to the diagnostic entries.
    pub debug_edge_keys: Vec<EntityId>,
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
pub(crate) fn meshing_issues(part: &golf_core::part::Part, meshed: &PartMesh) -> Vec<MeshIssue> {
    let failed = meshed.failed.iter().map(|(face, error)| {
        let face = EntityId::from(*face);
        MeshIssue {
            kind: MeshIssueKind::FaceNotMeshed,
            message: format!(
                "{face} could not be meshed, so it has no triangles: {}",
                why(error)
            ),
            position: None,
            faces: Vec::new(),
            debug_face_keys: vec![face],
            edges: Vec::new(),
            debug_edge_keys: Vec::new(),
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
            faces: Vec::new(),
            debug_face_keys: vec![face],
            edges: Vec::new(),
            debug_edge_keys: vec![edge],
        }
    });
    failed.chain(not_joined).collect()
}

/// Why a face could not be meshed, naming no key the message's face already names.
fn why(error: &MeshError) -> String {
    match error {
        MeshError::Domain { error, .. } => format!("its loops give it no domain: {error}"),
        MeshError::Triangulation { reason, .. } => {
            format!("it could not be triangulated: {reason}")
        }
        MeshError::SelfIntersectingBoundary { .. } => {
            "its boundary crosses itself however finely its edges are sampled".to_owned()
        }
        MeshError::VertexLimit { limit, .. } => {
            format!("it reached the limit of {limit} vertices")
        }
        MeshError::Stalled { .. } => {
            "refining it stalled: far more splits were refused than made".to_owned()
        }
        MeshError::Omitted { .. } => "the mesher gave it no triangles".to_owned(),
        other => other.to_string(),
    }
}

/// `issues`, which the mesher lists for `mesh`, with positions and faces.
pub(crate) fn mesh_issues(
    mesh: &golf_core::mesh::Mesh,
    issues: Vec<golf_core::mesh::MeshIssue>,
) -> Vec<MeshIssue> {
    use golf_core::mesh::MeshIssue as I;
    let point = |i: u32| mesh.positions.get(i as usize).copied();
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
                faces: Vec::new(),
                debug_face_keys: triangle(t).map(|t| vec![t.face.into()]).unwrap_or_default(),
                edges: Vec::new(),
                debug_edge_keys: Vec::new(),
            },
            I::NotFinite { point: p } => MeshIssue {
                kind: MeshIssueKind::NotFinite,
                message: format!("point {p} has a coordinate that is not a finite number"),
                position: None,
                faces: Vec::new(),
                debug_face_keys: faces_of(p, &|_| true),
                edges: Vec::new(),
                debug_edge_keys: Vec::new(),
            },
            I::Collapsed { triangle: t } => MeshIssue {
                kind: MeshIssueKind::Collapsed,
                message: format!("the corners of triangle {t} lie on one line"),
                position: centre(t),
                faces: Vec::new(),
                debug_face_keys: triangle(t).map(|t| vec![t.face.into()]).unwrap_or_default(),
                edges: Vec::new(),
                debug_edge_keys: Vec::new(),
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
                faces: Vec::new(),
                debug_face_keys: faces_of(a, &|v| v.contains(&b)),
                edges: Vec::new(),
                debug_edge_keys: Vec::new(),
            },
            I::Fans { point: p, fans } => MeshIssue {
                kind: MeshIssueKind::Fans,
                message: format!("the triangles round a point form {fans} fans, not one"),
                position: point(p),
                faces: Vec::new(),
                debug_face_keys: faces_of(p, &|_| true),
                edges: Vec::new(),
                debug_edge_keys: Vec::new(),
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
/// where the mesh with them joined has issues by `rule`, moved to the joined points; none where it
/// has none.
pub(crate) fn single_precision_issues(
    mesh: &golf_core::mesh::Mesh,
    rule: &SideRule,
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
    let at = rule
        .with_points_joined(&one)
        .issues(&single)
        .into_iter()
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
            faces: Vec::new(),
            debug_face_keys: faces_of(p).union(&faces_of(q)).copied().collect(),
            edges: Vec::new(),
            debug_edge_keys: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use golf_core::mesh::Mesh;
    use golf_core::part::EdgeKey;
    use golf_core::part::FaceKey;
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
        let reason = golf_core::mesh::StitchReason::Blocked;
        let meshed = PartMesh {
            mesh: Mesh::default(),
            deviation: None,
            failed: Vec::new(),
            not_joined: vec![golf_core::mesh::NotJoined {
                face,
                edge,
                t: t.0,
                reason,
            }],
            issues: Vec::new(),
            rule: SideRule::default(),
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
                faces: Vec::new(),
                debug_face_keys: vec![face],
                edges: Vec::new(),
                debug_edge_keys: vec![edge_id],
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
        let sides = mesh_issues(&mesh, mesh.issues())
            .into_iter()
            .filter(|i| i.kind == MeshIssueKind::Side)
            .map(|i| (i.position, i.debug_face_keys))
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
    fn of_one_face(corners: &[[f64; 3]], triangles: &[[u32; 3]]) -> Mesh {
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
        assert_eq!(mesh_issues(&apart, apart.issues()), vec![]);
        let joined = single_precision_issues(&apart, &SideRule::default())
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
        assert_eq!(mesh_issues(&split, split.issues()), vec![]);
        assert_eq!(
            single_precision_issues(&split, &SideRule::default()),
            vec![]
        );
        let written = crate::Mesh {
            points: split.positions.clone(),
            triangles: split.triangles.iter().map(|t| t.vertices).collect(),
            unique_faces: vec![crate::Part::cuboid(1., 1., 1., None).expect("box").faces()[0]],
            triangle_face_indices: vec![0; split.triangles.len()],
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
        assert_eq!(mesh_issues(&shells, shells.issues()), vec![]);
        let joined = single_precision_issues(&shells, &SideRule::default())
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
        assert_eq!(mesh_issues(&folded, folded.issues()), vec![]);
        let one = one_in_f32(&folded.positions);
        let single = Mesh {
            positions: folded.positions.clone(),
            triangles: joined(&one, folded.triangles.iter().map(|t| (t.vertices, *t)))
                .map(|(vertices, t)| Triangle { vertices, ..t })
                .collect(),
        };
        let sides = single
            .issues()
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
        let reported = single_precision_issues(&folded, &SideRule::default())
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

    #[test]
    fn a_sheet_s_free_edges_are_not_issues_and_the_sides_of_a_hole_away_from_them_are() {
        // A closed cube, and beside it a box of five faces, whose free edges are one loop.
        let cube = crate::Part::cuboid(2., 2., 2., None).expect("a box of positive sizes");
        let far = crate::Location::translation(5., 0., 0.).expect("finite translation");
        let box_ = crate::Part::cuboid(2., 2., 2., Some(&far)).expect("a box of positive sizes");
        let open = crate::ModellingSheet::from_faces(&box_, &box_.faces()[..5])
            .expect("the faces make a sheet");
        let part = crate::Part::gathered_made("gather", vec![cube, open])
            .expect("the parts gather into one");
        let tolerance = golf_core::mesh::Tolerance {
            max_length: 0.3,
            ..golf_core::mesh::Tolerance::new(0.01, 0.)
        };
        let owners = part.part().owners().map(|owner| {
            golf_core::mesh::mesh(
                part.part(),
                owner,
                &tolerance,
                golf_core::mesh::UvSource::Pcurve,
            )
        });
        let meshed = golf_core::mesh::join_owners(owners, &tolerance).expect("the part meshes");
        assert_eq!(mesh_issues(&meshed.mesh, meshed.issues.clone()), vec![]);
        // The cube is closed, so the mesh's open sides are the sheet's free edges.
        let free = meshed.mesh.open_edges();
        assert!(!free.is_empty());
        let on_free = |v: u32| free.iter().any(|side| side.contains(&v));
        // A triangle of the sheet with no corner on a free edge is taken out.
        let sheet = part
            .part()
            .sheets()
            .map(|(_, sheet)| sheet.shell)
            .collect::<Vec<_>>();
        let [shell] = sheet.as_slice() else {
            panic!("the part has one sheet");
        };
        let faces = part
            .part()
            .shell_record(*shell)
            .expect("the sheet's shell")
            .face_keys()
            .collect::<HashSet<_>>();
        let mut holed = meshed.mesh.clone();
        let taken = holed
            .triangles
            .iter()
            .position(|t| faces.contains(&t.face) && !t.vertices.iter().any(|&v| on_free(v)))
            .expect("the sheet has a triangle away from its free edges");
        let [a, b, c] = holed.triangles.remove(taken).vertices;
        let middle = |p: u32, q: u32| {
            (meshed.mesh.positions[p as usize] + meshed.mesh.positions[q as usize]) / 2.
        };
        let key = |p: &Point3| p.to_array().map(f64::to_bits);
        let mut expected = [middle(a, b), middle(b, c), middle(c, a)];
        expected.sort_by_key(key);
        let issues = mesh_issues(&holed, meshed.rule.issues(&holed));
        assert!(issues.iter().all(|i| i.kind == MeshIssueKind::Side));
        let mut found = issues
            .iter()
            .map(|i| i.position.expect("a side has a position"))
            .collect::<Vec<_>>();
        found.sort_by_key(key);
        assert_eq!(found, expected);
    }

    #[test]
    fn a_sheet_s_own_mesh_lists_no_free_edge_and_a_side_across_it_with_both_ends_on_one() {
        // A box of five faces as a sheet: its own mesh is open along its free edges, and those are
        // no issue.
        let box_ = crate::Part::cuboid(2., 2., 2., None).expect("a box of positive sizes");
        let open = crate::ModellingSheet::from_faces(&box_, &box_.faces()[..5])
            .expect("the faces make a sheet");
        let shown = open.sheets()[0]
            .mesh(&open, 0.01, 15.)
            .expect("the sheet meshes");
        assert!(!shown.open_edges.is_empty());
        assert_eq!(shown.issues, vec![]);
        // A square of one mesh face, whose rim is one closed edge, with one of its two triangles
        // taken out: the diagonal has both ends on that edge, and is an issue.
        let facets = golf_facets::FacetBody::new(
            vec![
                Point3::new(0., 0., 0.),
                Point3::new(1., 0., 0.),
                Point3::new(1., 1., 0.),
                Point3::new(0., 1., 0.),
            ],
            vec![[0, 1, 2], [0, 2, 3]],
        )
        .expect("the indices are in range");
        let square = golf_core::part::from_facets(&facets, core::f64::consts::PI)
            .expect("the square converts");
        let (sheet, _) = square.sheets().next().expect("the square is a sheet");
        let meshed = golf_core::mesh::mesh(
            &square,
            sheet,
            &golf_core::mesh::Tolerance::new(0.01, 0.5),
            golf_core::mesh::UvSource::Pcurve,
        )
        .expect("the square meshes");
        assert_eq!(meshed.issues, vec![]);
        let mut halved = meshed.mesh.clone();
        let [a, b, c] = halved.triangles.remove(0).vertices;
        let diagonal = [[a, b], [b, c], [c, a]]
            .into_iter()
            .find(|side| !meshed.mesh.open_edges().contains(side))
            .expect("one side of the triangle is inside the square");
        let described = mesh_issues(&halved, meshed.rule.issues(&halved));
        let middle =
            (halved.positions[diagonal[0] as usize] + halved.positions[diagonal[1] as usize]) / 2.;
        assert_eq!(
            described
                .iter()
                .map(|i| (i.kind, i.position))
                .collect::<Vec<_>>(),
            vec![(MeshIssueKind::Side, Some(middle))]
        );
    }

    #[test]
    fn a_joined_owner_s_collapsed_triangle_is_described_at_its_place_in_the_joined_mesh() {
        // The first owner has five points and two triangles; the second's only triangle has its
        // corners on one line.
        let first = golf_core::mesh::BodyMesh {
            mesh: of_one_face(
                &[
                    [0., 0., 0.],
                    [1., 0., 0.],
                    [0., 1., 0.],
                    [1., 1., 0.],
                    [5., 5., 5.],
                ],
                &[[0, 1, 2], [1, 3, 2]],
            ),
            ..empty_result()
        };
        let second_face: FaceKey = key(7);
        let mut line = of_one_face(&[[0., 0., 2.], [1., 0., 2.], [2., 0., 2.]], &[[0, 1, 2]]);
        line.triangles[0].face = second_face;
        let collapsed = golf_core::mesh::MeshIssue::Collapsed { triangle: 0 };
        let second = golf_core::mesh::BodyMesh {
            mesh: line,
            issues: vec![collapsed],
            ..empty_result()
        };
        let tolerance = golf_core::mesh::Tolerance::new(0.1, 0.5);
        let joined = golf_core::mesh::join_owners([Ok(first), Ok(second)], &tolerance)
            .expect("the owners join");
        let described = mesh_issues(&joined.mesh, joined.issues);
        assert_eq!(
            described,
            vec![MeshIssue {
                kind: MeshIssueKind::Collapsed,
                message: "the corners of triangle 2 lie on one line".to_owned(),
                position: Some(Point3::new(1., 0., 2.)),
                faces: Vec::new(),
                debug_face_keys: vec![EntityId::from(second_face)],
                edges: Vec::new(),
                debug_edge_keys: Vec::new(),
            }]
        );
    }

    /// A result with no mesh, nothing failed and no issue.
    fn empty_result() -> golf_core::mesh::BodyMesh {
        golf_core::mesh::BodyMesh {
            owner: golf_core::part::Owner::Body(key(1)),
            mesh: Mesh::default(),
            deviation: None,
            over_tolerance: Vec::new(),
            record: golf_spaces::Record::default(),
            made: 0,
            failed: Vec::new(),
            not_joined: Vec::new(),
            issues: Vec::new(),
            rule: SideRule::default(),
        }
    }
}
