/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Meshes the faces of a [`MeshScope`] in three levels:
//!
//! - 3a, [`EdgePlans`]: each edge's points, planned once by its own curve or kept on the part.
//! - 3b, [`mesh_face`]: each face meshed on its own from its loops and its edges' points, adding
//!   extra points on its edges where it needs them.
//! - 3c, [`stitch_partial`]: the face meshes joined, each edge's extra points merged and shared by
//!   every face using the edge.
//!
//! [`mesh_scope`] runs the last two.

mod boundary;
mod curves;
mod face;
mod face_mesh;
mod prepared;
mod scope;
mod sides;
mod stitch;

use std::borrow::Cow;
use std::collections::HashSet;

use golf_spaces::Error;
use golf_spaces::Event;
use golf_spaces::EventKind;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Record;
use golf_spaces::Rigid;

pub use self::curves::EdgePlan;
pub use self::curves::EdgePlans;
pub use self::curves::Planned;
pub use self::face_mesh::FaceMesh;
use self::face_mesh::FaceOptions;
pub use self::face_mesh::KeptFaceMesh;
use self::face_mesh::Outcome;
use self::face_mesh::face_mesh;
pub(in crate::mesh) use self::face_mesh::first_mesh;
pub use self::face_mesh::mesh_face;
use self::prepared::CoedgeUse;
pub(in crate::mesh) use self::prepared::PreparedFace;
pub use self::scope::MeshScope;
pub use self::scope::UvSource;
pub use self::sides::SideRule;
pub use self::stitch::stitch_partial;
use crate::geometry::EdgeKey;
use crate::geometry::FaceKey;
use crate::geometry::VertexKey;
use crate::mesh::Mesh;
use crate::mesh::MeshError;
use crate::mesh::MeshIssue;
use crate::mesh::Tolerance;
use crate::part::Owner;

/// Which point of the body's mesh a vertex of a face's triangulation is.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub(in crate::mesh) enum Corner {
    /// Inside the face: its own point, placed when the faces are joined.
    #[default]
    Own,
    Vertex(VertexKey),
    /// Point `k` of the edge's plan.
    Edge(EdgeKey, u32),
    /// The face's extra point `k`.
    Extra(u32),
    /// The face's point `k` at a pole or apex.
    Pole(u32),
}

/// Where a point of a mesh with a [`Provenance`] came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointOrigin {
    /// A body vertex.
    Vertex(VertexKey),
    /// A point on an edge's curve at parameter `t`: one of the edge's planned points, or an extra
    /// point that one or more faces added. Every face using the edge reports the same `edge` and
    /// `t` for it.
    Edge {
        /// The edge.
        edge: EdgeKey,
        /// The parameter of the edge's curve at the point.
        t: f64,
    },
    /// A point at a pole or an apex that is no body vertex, shared by the faces meeting there.
    Pole,
    /// A point inside `face`, or on a triangulated face's own points that are no vertex.
    Interior {
        /// The face.
        face: FaceKey,
    },
}

/// What [`stitch_partial`] and [`mesh_scope`] record beyond [`Mesh`] where they are asked to.
#[derive(Clone, Debug, PartialEq)]
pub struct Provenance {
    /// The origin of each point of [`Mesh::positions`], in the same order.
    pub origins: Vec<PointOrigin>,
    /// For each of [`Mesh::triangles`], in the same order, the parameters in its face's surface of
    /// its three corners, in the order of [`Triangle::vertices`](crate::mesh::Triangle::vertices).
    /// `None` for a triangle of a triangulated face, which has no surface parameters. A point on a
    /// period seam has different parameters in the triangles on either side of the seam.
    pub corner_uvs: Vec<Option<[Point2; 3]>>,
    /// The triangles of surface faces left out of [`Mesh::triangles`] because two or three of their
    /// corners are one point of the mesh, as along an apex or a pole, in the order they were left
    /// out.
    pub dropped: Vec<DroppedTriangle>,
}

/// A triangle of a surface face that is not in the mesh because two or three of its corners are one
/// point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DroppedTriangle {
    /// The face the triangle is in.
    pub face: FaceKey,
    /// Its three corners as indices of [`Mesh::positions`], in the order a kept triangle would
    /// have.
    pub vertices: [u32; 3],
    /// The parameters of its corners in the face's surface, in the order of `vertices`.
    pub uvs: [Point2; 3],
}

/// A point that faces put on `edge` at parameter `t` which `face` could not take, so the mesh has a
/// gap between `face` and its neighbours along the edge there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotJoined {
    /// The face that could not take the point.
    pub face: FaceKey,
    /// The edge the point is on.
    pub edge: EdgeKey,
    /// The parameter of the edge's curve at the point.
    pub t: f64,
    /// Why the face could not take it, as text for a person.
    pub reason: &'static str,
}

impl NotJoined {
    /// The error [`BodyMesh::whole`] gives for the point.
    pub fn error(self) -> MeshError {
        MeshError::Stitch {
            face: self.face,
            edge: self.edge,
            reason: self.reason,
        }
    }
}

/// The face meshes joined into one mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct Stitched {
    /// The joined mesh.
    pub mesh: Mesh,
    /// Empty unless it was asked for.
    pub provenance: Provenance,
    /// The points faces could not take, in the order of the faces.
    pub not_joined: Vec<NotJoined>,
    /// The sides of `mesh` that may be used once: for a sheet, those along its free edges.
    pub rule: SideRule,
}

/// The mesh of one body, sheet or wireframe, or of some of its faces, and what is known of its
/// quality.
#[derive(Clone, Debug)]
pub struct BodyMesh {
    /// The body, sheet or wireframe meshed.
    pub owner: Owner,
    /// The mesh, its triangles named by the face each comes from.
    pub mesh: Mesh,
    /// The largest of the edge plans' error, each face mesh's [`FaceMesh::error`], and for each
    /// mesh face how far its points can move in being joined. `None`, unknown, where no chord was
    /// asked for, a face is in `over_tolerance` or `failed`, a point is in `not_joined`, or no
    /// bound was found.
    pub deviation: Option<Error>,
    /// The faces left with sides over the tolerance, as refinement could not split them, and how
    /// many.
    pub over_tolerance: Vec<(FaceKey, usize)>,
    /// The mesh's approximation of the faces, against the chord tolerance asked for, if one was.
    pub record: Record,
    /// How many faces were meshed for this request rather than taken as kept.
    pub made: usize,
    /// The faces left without triangles, and why: those that could not be read first, then those
    /// that could not be meshed, each in key order, then any others as
    /// [`Omitted`](MeshError::Omitted). A face of no width left without triangles is not listed.
    pub failed: Vec<(FaceKey, MeshError)>,
    /// The points faces put on an edge that a face beside them could not take, each leaving a gap
    /// between them there.
    pub not_joined: Vec<NotJoined>,
    /// What keeps the mesh from being the surface its owner's kind expects, as `rule` lists them:
    /// for a body, a closed surface; for a sheet, one whose only sides used once run along its
    /// free edges.
    pub issues: Vec<MeshIssue>,
    /// The rule `issues` was listed by, to check a copy of the mesh by.
    pub rule: SideRule,
}

impl BodyMesh {
    /// `Ok` where every face has triangles, but a face of no width, every point was joined and no
    /// issue is listed: for a body, where its mesh is a closed surface. Otherwise, in this order:
    /// the first entry of `failed` that is not `Omitted`; the first point not joined; the first
    /// `Omitted` face; `Invalid` with the issues.
    pub fn whole(&self) -> Result<(), MeshError> {
        let failure = self
            .failed
            .iter()
            .find(|(_, error)| !matches!(error, MeshError::Omitted { .. }));
        if let Some((_, error)) = failure {
            return Err(error.clone());
        }
        if let Some(&n) = self.not_joined.first() {
            return Err(n.error());
        }
        if let Some((_, omitted)) = self.failed.first() {
            return Err(omitted.clone());
        }
        match self.issues.is_empty() {
            true => Ok(()),
            false => Err(MeshError::Invalid(self.issues.clone())),
        }
    }
}

/// A face's mesh for one request.
pub(in crate::mesh) enum FirstMesh<'k> {
    /// `made` is whether the request meshed it; a mesh found kept, or kept and rebound, is not
    /// made. The mesh is borrowed wherever the caller holds it elsewhere.
    Meshed {
        mesh: Cow<'k, FaceMesh>,
        made: bool,
    },
    Failed {
        error: MeshError,
        flat: bool,
    },
}

/// [`mesh_scope`]'s result from first meshes that were made or found already.
pub(in crate::mesh) struct Joined {
    pub mesh: BodyMesh,
    pub provenance: Provenance,
    /// Whether every face was meshed on its own and none had no width: what may be kept.
    pub all_alone: bool,
}

/// [`stitch_partial`], then each face that could not take its neighbours' points meshed again with
/// them. Keeps the second stitching where it leaves fewer points out, and returns the faces joined.
pub fn join_partial<'a>(
    scope: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
    faces: Vec<Cow<'a, FaceMesh>>,
    least: f64,
    tolerance: &Tolerance,
    track: bool,
) -> (Stitched, Vec<Cow<'a, FaceMesh>>) {
    let options = FaceOptions {
        least,
        leave_flat: false,
        blocked: &HashSet::new(),
        given: &[],
    };
    join_with(scope, plans, faces, tolerance, track, &options)
}

/// [`join_partial`], meshing faces again with `options`.
fn join_with<'a>(
    scope: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
    faces: Vec<Cow<'a, FaceMesh>>,
    tolerance: &Tolerance,
    track: bool,
    options: &FaceOptions<'_>,
) -> (Stitched, Vec<Cow<'a, FaceMesh>>) {
    let stitched = |faces: Vec<&FaceMesh>| {
        let borrowed = faces.into_iter().map(Cow::Borrowed).collect();
        stitch_partial(scope, plans, borrowed, options.least, tolerance, track)
    };
    let first = stitched(faces.iter().map(|m| &**m).collect());
    if first.not_joined.is_empty() {
        return (first, faces);
    }
    let again = faces
        .iter()
        .map(|m| {
            let given = first
                .not_joined
                .iter()
                .filter(|n| n.face == m.face)
                .map(|n| (n.edge, n.t))
                .collect::<Vec<_>>();
            if given.is_empty() {
                return None;
            }
            let with = FaceOptions {
                given: &given,
                ..*options
            };
            match face_mesh(scope, m.face, plans, tolerance, &with) {
                Ok(Outcome::Meshed(mesh)) => Some(*mesh),
                _ => None,
            }
        })
        .collect::<Vec<_>>();
    let second = stitched(
        faces
            .iter()
            .zip(&again)
            .map(|(m, again)| again.as_ref().unwrap_or(m))
            .collect(),
    );
    if second.not_joined.len() >= first.not_joined.len() {
        return (first, faces);
    }
    let faces = faces
        .into_iter()
        .zip(again)
        .map(|(m, again)| again.map_or(m, Cow::Owned))
        .collect();
    (second, faces)
}

/// The faces of `scope` read, in key order, with no triangles in `mesh` and not in `known`.
pub(in crate::mesh) fn omitted(
    scope: &MeshScope<'_>,
    mesh: &Mesh,
    known: &HashSet<FaceKey>,
) -> Vec<FaceKey> {
    let meshed = mesh
        .triangles
        .iter()
        .map(|t| t.face)
        .collect::<HashSet<_>>();
    scope
        .faces()
        .map(|face| face.key)
        .filter(|f| !meshed.contains(f) && !known.contains(f))
        .collect()
}

/// How far a mesh face's triangles can move in being joined, estimated: the largest tolerance of
/// its edges and their vertices, or how far a point matched to a vertex or to an edge's corner is
/// from it where that is more.
fn joined_mesh_face_error(face: &PreparedFace<'_>) -> Error {
    let tolerances = face
        .record
        .loops()
        .iter()
        .flatten()
        .flat_map(|coedge| {
            let edge = &coedge.edge;
            [
                edge.tolerance(),
                edge.ends[0].tolerance(),
                edge.ends[1].tolerance(),
            ]
        })
        .fold(0., f64::max);
    let moved = face.record.patch().map_or(0., |patch| {
        let points = patch.facets().points();
        face.facet_matches()
            .iter()
            .filter_map(|(&index, matched)| {
                let p = points.get(index as usize)?;
                Some((matched.at() - face.surface.isometry * *p).length())
            })
            .fold(0., f64::max)
    });
    Error::estimated(tolerances.max(moved))
}

/// Meshes every face of `scope` on its own from `plans` and joins them into one mesh, in which
/// faces meeting along an edge share every point along it, with the [`Provenance`] where `track`
/// is true. A vertex is the point at a pole or an apex, and two faces' extra points on an edge are
/// one, within the vertex's or the edge's own tolerance, or `least` where that is larger.
///
/// A face that cannot be meshed is left without triangles and listed; a point a face cannot take
/// is left out of it and listed. A face of no width between two vertices is left without
/// triangles where triangulating it would fail or leave the mesh open; then only the faces of no
/// width, those beside them and those that failed are meshed again.
pub fn mesh_scope(
    scope: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
    least: f64,
    tolerance: &Tolerance,
    track: bool,
) -> (BodyMesh, Provenance) {
    let first = scope
        .surface_faces()
        .map(|face| {
            let first = match first_mesh(scope, face.key, plans, least, tolerance) {
                Ok(mesh) => FirstMesh::Meshed {
                    mesh: Cow::Owned(mesh),
                    made: true,
                },
                Err(failure) => FirstMesh::Failed {
                    error: failure.error,
                    flat: failure.flat,
                },
            };
            (face.key, first)
        })
        .collect();
    let joined = join_first(
        scope,
        plans,
        first,
        least,
        tolerance,
        track,
        Rigid::IDENTITY,
    );
    (joined.mesh, joined.provenance)
}

/// [`mesh_scope`] from `first`, each surface face's mesh in key order, made or found already, with
/// the mesh placed by `at` and its issues listed on the placed points. Stitching copies a borrowed
/// mesh only where it changes it.
pub(in crate::mesh) fn join_first(
    scope: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
    first: Vec<(FaceKey, FirstMesh<'_>)>,
    least: f64,
    tolerance: &Tolerance,
    track: bool,
    at: Rigid<Isometry3>,
) -> Joined {
    let mesh_faces = scope
        .facet_faces()
        .map(joined_mesh_face_error)
        .fold(Error::ZERO, Error::max);
    let join = |meshes: Vec<Cow<'_, FaceMesh>>,
                left_out: &HashSet<FaceKey>,
                failed: Vec<(FaceKey, MeshError)>,
                options: &FaceOptions<'_>,
                made: usize,
                check: bool| {
        let (stitched, meshes) = join_with(scope, plans, meshes, tolerance, track, options);
        let Stitched {
            mut mesh,
            provenance,
            not_joined,
            rule,
        } = stitched;
        let over_tolerance = meshes
            .iter()
            .filter(|m| m.over_tolerance > 0)
            .map(|m| (m.face, m.over_tolerance))
            .collect::<Vec<_>>();
        let face_error = meshes.iter().map(|m| m.error).fold(Error::ZERO, Error::max);
        let unread = scope.unread();
        let known = left_out
            .iter()
            .copied()
            .chain(unread.iter().chain(&failed).map(|(f, _)| *f))
            .collect();
        let omitted = omitted(scope, &mesh, &known)
            .into_iter()
            .map(|face| (face, MeshError::Omitted { face }));
        let failed = unread
            .iter()
            .cloned()
            .chain(failed)
            .chain(omitted)
            .collect::<Vec<_>>();
        // A chord limit of zero, or none, is not applied, so it bounds nothing.
        let bounded = tolerance.chord > 0. && tolerance.chord.is_finite();
        let deviation =
            (bounded && over_tolerance.is_empty() && failed.is_empty() && not_joined.is_empty())
                .then(|| plans.error().max(face_error).max(mesh_faces))
                .filter(|d| d.bound().is_finite());
        let record = Record::of(Event {
            kind: EventKind::Approximation,
            what: "body meshed".into(),
            requested: bounded.then_some(tolerance.chord),
            achieved: deviation.unwrap_or(Error::estimated(f64::INFINITY)),
        });
        // Where `check` is set, whether the mesh has no issue before it is placed.
        let placed = at != Rigid::IDENTITY;
        let local = (check || !placed).then(|| rule.issues(&mesh));
        let clean = local.as_ref().is_none_or(Vec::is_empty);
        let issues = match local {
            Some(issues) if !placed => issues,
            _ => {
                for p in &mut mesh.positions {
                    *p = at * *p;
                }
                for triangle in &mut mesh.triangles {
                    triangle.normals = triangle.normals.map(|n| at.transform_vector(n));
                }
                rule.issues(&mesh)
            }
        };
        let mesh = BodyMesh {
            owner: scope.owner(),
            mesh,
            deviation,
            over_tolerance,
            record,
            made,
            failed,
            not_joined,
            issues,
            rule,
        };
        (mesh, provenance, clean)
    };
    let (unblocked, none) = (HashSet::new(), HashSet::new());
    let options = FaceOptions {
        least,
        leave_flat: false,
        blocked: &unblocked,
        given: &[],
    };
    let flat_at = first
        .iter()
        .map(|(_, first)| match first {
            FirstMesh::Meshed { mesh, .. } => mesh.flat,
            FirstMesh::Failed { flat, .. } => *flat,
        })
        .collect::<Vec<_>>();
    let flat = flat_at.iter().any(|&f| f);
    let meshed = || {
        first
            .iter()
            .filter_map(|(_, first)| match first {
                FirstMesh::Meshed { mesh, .. } => Some(Cow::Borrowed(&**mesh)),
                FirstMesh::Failed { .. } => None,
            })
            .collect::<Vec<_>>()
    };
    let first_failed = first
        .iter()
        .filter_map(|(face, first)| match first {
            FirstMesh::Failed { error, .. } => Some((*face, error.clone())),
            FirstMesh::Meshed { .. } => None,
        })
        .collect::<Vec<_>>();
    // Each face meshed for this request, counted once however many times it is meshed.
    let mut made = first
        .iter()
        .filter(|(_, first)| !matches!(first, FirstMesh::Meshed { made: false, .. }))
        .map(|&(face, _)| face)
        .collect::<HashSet<_>>();
    if !flat {
        let all_alone = first_failed.is_empty();
        let (mesh, provenance, _) =
            join(meshed(), &none, first_failed, &options, made.len(), false);
        return Joined {
            mesh,
            provenance,
            all_alone,
        };
    }
    if first_failed.is_empty() {
        let (mesh, provenance, clean) =
            join(meshed(), &none, Vec::new(), &options, made.len(), true);
        let omitted = mesh
            .failed
            .iter()
            .any(|(_, error)| matches!(error, MeshError::Omitted { .. }));
        if mesh.not_joined.is_empty() && !omitted && clean {
            return Joined {
                mesh,
                provenance,
                all_alone: false,
            };
        }
    }
    // Again, with the faces of no width left without triangles, and their edges' chords not split
    // by the faces beside them.
    let leave = FaceOptions {
        leave_flat: true,
        ..options
    };
    let mut blocked = HashSet::new();
    let mut left_out = HashSet::new();
    for (&(face, _), _) in first.iter().zip(&flat_at).filter(|(_, flat)| **flat) {
        made.insert(face);
        if let Ok(Outcome::Flat(chords)) = face_mesh(scope, face, plans, tolerance, &leave) {
            blocked.extend(chords);
            left_out.insert(face);
        }
    }
    let blocked_edges = blocked.iter().map(|&(e, ..)| e).collect::<HashSet<_>>();
    let leave = FaceOptions {
        blocked: &blocked,
        ..leave
    };
    let mut meshes = Vec::with_capacity(first.len());
    let mut failed = Vec::new();
    for ((face, first), &was_flat) in first.iter().zip(&flat_at) {
        if left_out.contains(face) {
            continue;
        }
        // A face with none of the blocked chords, of width and meshed, is as it was.
        let beside = scope.face(*face).is_some_and(|prepared| {
            prepared.loops().flatten().any(
                |c| matches!(c.kind, CoedgeUse::Edge { edge, .. } if blocked_edges.contains(&edge)),
            )
        });
        match first {
            FirstMesh::Meshed { mesh, .. } if !was_flat && !beside => {
                meshes.push(Cow::Borrowed(&**mesh))
            }
            _ => {
                made.insert(*face);
                match face_mesh(scope, *face, plans, tolerance, &leave) {
                    Ok(Outcome::Meshed(mesh)) => meshes.push(Cow::Owned(*mesh)),
                    Ok(Outcome::Flat(_)) => {
                        left_out.insert(*face);
                    }
                    Err(failure) => failed.push((*face, failure.error)),
                }
            }
        }
    }
    let (mesh, provenance, _) = join(meshes, &left_out, failed, &leave, made.len(), false);
    Joined {
        mesh,
        provenance,
        all_alone: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::test_parts::LEAST;
    use crate::mesh::test_parts::TOLERANCE;
    use crate::mesh::test_parts::capped_cylinder;
    use crate::mesh::test_parts::face_meshes;
    use crate::mesh::test_parts::lost;

    #[test]
    fn joining_keeps_the_first_stitching_and_faces_where_a_face_cannot_be_meshed_again() {
        // The bottom has no place for its edges' points, so it cannot be meshed again with them.
        let body = capped_cylinder(2., 3.);
        let plans = body.plans(Some(3), &TOLERANCE);
        let faces = face_meshes(&body.scope(), &plans, &TOLERANCE);
        let owned = || faces.iter().cloned().map(Cow::Owned).collect::<Vec<_>>();
        let lost = lost(&body, 1);
        let stitched = stitch_partial(&lost, &plans, owned(), LEAST, &TOLERANCE, true);
        let (joined, kept) = join_partial(&lost, &plans, owned(), LEAST, &TOLERANCE, true);
        let extras = |faces: Vec<&FaceMesh>| {
            faces
                .iter()
                .map(|f| f.extras().to_vec())
                .collect::<Vec<_>>()
        };
        assert_eq!(joined, stitched);
        assert_eq!(
            extras(kept.iter().map(|f| &**f).collect()),
            extras(faces.iter().collect())
        );
    }

    #[test]
    fn a_mesh_is_whole_but_for_a_failed_face_then_a_point_not_joined_then_an_omitted_face() {
        let body = capped_cylinder(2., 3.);
        let plans = body.plans(Some(3), &TOLERANCE);
        let (whole, _) = mesh_scope(&body.scope(), &plans, LEAST, &TOLERANCE, false);
        assert_eq!(whole.whole(), Ok(()));
        let [side, bottom, top] = [0, 1, 2].map(|k| body.faces[k]);
        let point = NotJoined {
            face: side,
            edge: body.edges[0],
            t: 1.,
            reason: "the point has no place in the face's parameters",
        };
        let failure = MeshError::Stalled { face: bottom };
        let issue = MeshIssue::Collapsed { triangle: 0 };
        let with = |failed: Vec<(FaceKey, MeshError)>, not_joined: Vec<NotJoined>| BodyMesh {
            failed,
            not_joined,
            issues: vec![issue.clone()],
            ..whole.clone()
        };
        let omitted = (top, MeshError::Omitted { face: top });
        assert_eq!(
            with(vec![omitted.clone()], vec![point]).whole(),
            Err(point.error())
        );
        assert_eq!(
            with(
                vec![(bottom, failure.clone()), omitted.clone()],
                vec![point]
            )
            .whole(),
            Err(failure)
        );
        assert_eq!(
            with(vec![omitted.clone()], Vec::new()).whole(),
            Err(omitted.1)
        );
        assert_eq!(
            with(Vec::new(), Vec::new()).whole(),
            Err(MeshError::Invalid(vec![issue]))
        );
    }
}
