/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Meshes a whole [`MeshSource`] in three levels:
//!
//! - 3a, [`EdgePlans`]: each edge's points, planned once by its own curve.
//! - 3b, [`mesh_face`]: each face meshed on its own from its loops and its edges' points, adding
//!   extra points on its edges where it needs them.
//! - 3c, [`stitch`]: the face meshes joined, each edge's extra points merged and shared by every
//!   face using the edge.

mod boundary;
mod curves;
mod face;
mod face_mesh;
mod stitch;

use core::fmt::Debug;
use core::hash::Hash;
use std::borrow::Cow;
use std::collections::HashSet;

use golf_spaces::Error;
use golf_spaces::Point2;

pub use self::curves::EdgePlans;
pub use self::face_mesh::FaceMesh;
use self::face_mesh::FaceOptions;
use self::face_mesh::Outcome;
use self::face_mesh::face_mesh;
pub use self::face_mesh::mesh_face;
pub use self::stitch::stitch;
pub use self::stitch::stitch_partial;
pub use self::stitch::stitch_with_provenance;
use crate::mesh::FaceSource;
use crate::mesh::Mesh;
use crate::mesh::MeshError;
use crate::mesh::MeshSource;
use crate::mesh::SourceKind;
use crate::mesh::Tolerance;

/// Which point of the body's mesh a vertex of a face's triangulation is.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub(in crate::mesh) enum Corner<V, E> {
    /// Inside the face: its own point, placed when the faces are joined.
    #[default]
    Own,
    Vertex(V),
    /// Point `k` of the edge's plan.
    Edge(E, u32),
    /// The face's extra point `k`.
    Extra(u32),
    /// The face's point `k` at a pole or apex.
    Pole(u32),
}

/// Where a point of a mesh from [`stitch_with_provenance`] or [`mesh_with_provenance`] came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointOrigin<V, E, F> {
    /// A body vertex.
    Vertex(V),
    /// A point on an edge's curve at parameter `t`: one of the edge's planned points, or an extra
    /// point that one or more faces added. Every face using the edge reports the same `edge` and
    /// `t` for it.
    Edge {
        /// The edge.
        edge: E,
        /// The parameter of the edge's curve at the point.
        t: f64,
    },
    /// A point at a pole or an apex that is no body vertex, shared by the faces meeting there.
    Pole,
    /// A point inside `face`, or on a triangulated face's own points that are no vertex.
    Interior {
        /// The face.
        face: F,
    },
}

/// What a mesh from [`stitch_with_provenance`] or [`mesh_with_provenance`] records beyond
/// [`Mesh`]; the mesh itself is the same as [`stitch`]'s or [`mesh`]'s.
#[derive(Clone, Debug, PartialEq)]
pub struct Provenance<V, E, F> {
    /// The origin of each point of [`Mesh::positions`], in the same order.
    pub origins: Vec<PointOrigin<V, E, F>>,
    /// For each of [`Mesh::triangles`], in the same order, the parameters in its face's surface of
    /// its three corners, in the order of [`Triangle::vertices`](crate::mesh::Triangle::vertices).
    /// `None` for a triangle of a triangulated face, which has no surface parameters. A point on a
    /// period seam has different parameters in the triangles on either side of the seam.
    pub corner_uvs: Vec<Option<[Point2; 3]>>,
    /// The triangles of surface faces left out of [`Mesh::triangles`] because two or three of their
    /// corners are one point of the mesh, as along an apex or a pole, in the order they were left
    /// out.
    pub dropped: Vec<DroppedTriangle<F>>,
}

/// A triangle of a surface face that is not in the mesh because two or three of its corners are one
/// point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DroppedTriangle<F> {
    /// The face the triangle is in.
    pub face: F,
    /// Its three corners as indices of [`Mesh::positions`], in the order a kept triangle would
    /// have.
    pub vertices: [u32; 3],
    /// The parameters of its corners in the face's surface, in the order of `vertices`.
    pub uvs: [Point2; 3],
}

/// A point that faces put on `edge` at parameter `t` which `face` could not take, so the mesh has a
/// gap between `face` and its neighbours along the edge there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotJoined<F, E> {
    /// The face that could not take the point.
    pub face: F,
    /// The edge the point is on.
    pub edge: E,
    /// The parameter of the edge's curve at the point.
    pub t: f64,
    /// Why the face could not take it, as text for a person.
    pub reason: &'static str,
}

impl<F: Debug, E: Debug> NotJoined<F, E> {
    /// The error [`stitch`] gives for the point.
    pub fn error(self) -> MeshError<F, E> {
        MeshError::Stitch {
            face: self.face,
            edge: self.edge,
            reason: self.reason,
        }
    }
}

/// A body's mesh with each face that could not be meshed left without triangles and each point a
/// face could not take left out of it, and what was left out.
#[derive(Clone, Debug)]
pub struct PartialMesh<V, E: Debug, F: Debug> {
    /// The mesh of the faces that could be meshed, joined.
    pub mesh: Mesh<F>,
    /// Empty unless it was asked for.
    pub provenance: Provenance<V, E, F>,
    /// Each face left with sides longer than the tolerance allows, and how many.
    pub over_tolerance: OverTolerance<F>,
    /// The largest [`FaceMesh::error`] of the faces meshed.
    pub error: Error,
    /// The faces of no width left without triangles, which [`accept`] allows.
    pub left_out: HashSet<F>,
    /// The faces that could not be meshed, and why, in the order of [`MeshSource::faces`], then
    /// those left with no triangles otherwise, as [`Omitted`](MeshError::Omitted).
    pub failed: Vec<(F, MeshError<F, E>)>,
    /// The points faces could not take, in the order of the faces.
    pub not_joined: Vec<NotJoined<F, E>>,
}

impl<V, E: Copy + Debug, F: Copy + Eq + Hash + Debug> PartialMesh<V, E, F> {
    /// `Ok` where the mesh is whole: every face meshed, every point joined and [`accept`] passed.
    /// Otherwise the first face that failed, else the first point not joined, else what `accept`
    /// found.
    pub fn whole<S>(&self, source: &S) -> Result<(), MeshError<F, E>>
    where
        S: MeshSource<Vertex = V, Edge = E, Face = F>,
    {
        // `accept` names an omitted face, after the points not joined.
        let failure = self
            .failed
            .iter()
            .find(|(_, e)| !matches!(e, MeshError::Omitted { .. }));
        if let Some((_, error)) = failure {
            return Err(error.clone());
        }
        if let Some(&n) = self.not_joined.first() {
            return Err(n.error());
        }
        accept(source, &self.mesh, &self.left_out)
    }
}

/// A body's [`PartialMesh`], or why no mesh could be made.
pub type PartialMeshing<S> = Result<
    PartialMesh<<S as MeshSource>::Vertex, <S as MeshSource>::Edge, <S as MeshSource>::Face>,
    SourceError<S>,
>;

/// The joined mesh with its [`Provenance`] and the points faces could not take.
pub(in crate::mesh) type Stitched<S> = (
    Mesh<<S as MeshSource>::Face>,
    Provenance<<S as MeshSource>::Vertex, <S as MeshSource>::Edge, <S as MeshSource>::Face>,
    Vec<NotJoined<<S as MeshSource>::Face, <S as MeshSource>::Edge>>,
);

/// The joined mesh with its [`Provenance`] and the points faces could not take, or why the faces
/// could not be joined.
pub type PartialStitching<S> = Result<Stitched<S>, SourceError<S>>;

/// [`PartialStitching`]'s stitching with the faces it joined, or why the faces could not be joined.
pub type Joining<'a, S> = Result<(Stitched<S>, Vec<Cow<'a, Meshed<S>>>), SourceError<S>>;

/// [`stitch_partial`], then each face that could not take its neighbours' points meshed again with
/// them. Keeps the second stitching where it leaves fewer points out, and returns the faces joined.
pub fn join_partial<'a, S: MeshSource>(
    source: &S,
    plans: &Plans<S>,
    faces: Vec<Cow<'a, Meshed<S>>>,
    least: f64,
    tolerance: &Tolerance,
    track: bool,
) -> Joining<'a, S> {
    let options = FaceOptions {
        least,
        leave_flat: false,
        blocked: &HashSet::new(),
        given: &[],
    };
    join_with(source, plans, faces, tolerance, track, &options)
}

/// [`join_partial`], meshing faces again with `options`.
fn join_with<'a, S: MeshSource>(
    source: &S,
    plans: &Plans<S>,
    faces: Vec<Cow<'a, Meshed<S>>>,
    tolerance: &Tolerance,
    track: bool,
    options: &FaceOptions<'_, S::Edge>,
) -> Joining<'a, S> {
    let stitched = |faces: Vec<&Meshed<S>>| {
        let borrowed = faces.into_iter().map(Cow::Borrowed).collect();
        stitch_partial(source, plans, borrowed, options.least, tolerance, track)
    };
    let first = stitched(faces.iter().map(|m| &**m).collect())?;
    if first.2.is_empty() {
        return Ok((first, faces));
    }
    let again = faces
        .iter()
        .map(|m| {
            let given = first
                .2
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
            match face_mesh(source, m.face, plans, tolerance, &with) {
                Ok(Outcome::Meshed(mesh)) => Some(*mesh),
                _ => None,
            }
        })
        .collect::<Vec<_>>();
    let second = faces
        .iter()
        .zip(&again)
        .map(|(m, again)| again.as_ref().unwrap_or(m))
        .collect();
    match stitched(second) {
        Ok(second) if second.2.len() < first.2.len() => {
            let faces = faces
                .into_iter()
                .zip(again)
                .map(|(m, again)| again.map_or(m, Cow::Owned))
                .collect();
            Ok((second, faces))
        }
        _ => Ok((first, faces)),
    }
}

pub(in crate::mesh) type Plans<S> = EdgePlans<<S as MeshSource>::Vertex, <S as MeshSource>::Edge>;
pub(in crate::mesh) type Curves<'p, S> =
    curves::FaceCurves<'p, <S as MeshSource>::Vertex, <S as MeshSource>::Edge>;
pub(in crate::mesh) type Meshed<S> =
    FaceMesh<<S as MeshSource>::Vertex, <S as MeshSource>::Edge, <S as MeshSource>::Face>;

pub(in crate::mesh) type SourceError<S> =
    MeshError<<S as MeshSource>::Face, <S as MeshSource>::Edge>;

/// Each face left with sides over the tolerance, as refinement could not split them, and how many.
pub type OverTolerance<F> = Vec<(F, usize)>;

/// A body's mesh, the faces it left over the tolerance and the largest of its face meshes'
/// [`FaceMesh::error`]s, or why it could not be meshed.
pub type Meshing<S> = Result<
    (
        Mesh<<S as MeshSource>::Face>,
        OverTolerance<<S as MeshSource>::Face>,
        Error,
    ),
    SourceError<S>,
>;

/// The joined mesh with its [`Provenance`], or why the faces could not be joined.
pub type ProvenanceStitching<S> = Result<
    (
        Mesh<<S as MeshSource>::Face>,
        Provenance<<S as MeshSource>::Vertex, <S as MeshSource>::Edge, <S as MeshSource>::Face>,
    ),
    SourceError<S>,
>;

/// A body's mesh with its [`Provenance`], the faces it left over the tolerance and the largest of
/// its face meshes' [`FaceMesh::error`]s, or why it could not be meshed.
pub type ProvenanceMeshing<S> = Result<
    (
        Mesh<<S as MeshSource>::Face>,
        Provenance<<S as MeshSource>::Vertex, <S as MeshSource>::Edge, <S as MeshSource>::Face>,
        OverTolerance<<S as MeshSource>::Face>,
        Error,
    ),
    SourceError<S>,
>;

/// Checks a body's mesh before it is returned: every face of `source` has triangles, but those in
/// `left_out`, and the mesh is a valid surface, closed where the source is.
pub fn accept<S: MeshSource>(
    source: &S,
    mesh: &Mesh<S::Face>,
    left_out: &HashSet<S::Face>,
) -> Result<(), SourceError<S>> {
    if let Some(&face) = omitted(source, mesh, left_out).first() {
        return Err(MeshError::Omitted { face });
    }
    let issues = mesh.issues(source.closed());
    match issues.is_empty() {
        true => Ok(()),
        false => Err(MeshError::Invalid(issues)),
    }
}

/// The faces of `source`, in its order, with no triangles in `mesh` and not in `known`.
pub fn omitted<S: MeshSource>(
    source: &S,
    mesh: &Mesh<S::Face>,
    known: &HashSet<S::Face>,
) -> Vec<S::Face> {
    let meshed = mesh
        .triangles
        .iter()
        .map(|t| t.face)
        .collect::<HashSet<_>>();
    source
        .faces()
        .into_iter()
        .filter(|f| !meshed.contains(f) && !known.contains(f))
        .collect()
}

/// The faces of `meshes` left with sides over the tolerance.
pub(in crate::mesh) fn over_tolerance<S: MeshSource>(
    meshes: &[Cow<'_, Meshed<S>>],
) -> OverTolerance<S::Face> {
    meshes
        .iter()
        .filter(|m| m.over_tolerance > 0)
        .map(|m| (m.face, m.over_tolerance))
        .collect()
}

/// The largest of the errors of `meshes`, or zero where there are none.
fn largest_error<S: MeshSource>(meshes: &[Cow<'_, Meshed<S>>]) -> Error {
    meshes.iter().map(|m| m.error).fold(Error::ZERO, Error::max)
}

/// Tessellates every face of `source` to `tolerance` and joins them into one mesh, in which faces
/// meeting along an edge share every point along it, with the faces left over the tolerance and
/// the largest error of the faces it meshed. A vertex is the point at a pole or an apex, and two
/// faces' extra points on an edge are one, within the vertex's or the edge's own tolerance, or
/// `least` where that is larger.
///
/// If any face fails, the body fails, naming the first such face. A face of no width between two
/// vertices is left without triangles where triangulating it would fail or leave the mesh open;
/// then only the faces of no width, those beside them and those that failed are meshed again.
/// Every mesh returned passes [`accept`]. `plans` are every edge's points for the tolerance.
pub fn mesh<S: MeshSource>(
    source: &S,
    plans: &Plans<S>,
    least: f64,
    tolerance: &Tolerance,
) -> Meshing<S> {
    let partial = mesh_partial(source, plans, least, tolerance, false)?;
    partial.whole(source)?;
    Ok((partial.mesh, partial.over_tolerance, partial.error))
}

/// [`mesh`], with the [`Provenance`] of the mesh it returns: the same mesh, faces left over the
/// tolerance and error.
pub fn mesh_with_provenance<S: MeshSource>(
    source: &S,
    plans: &Plans<S>,
    least: f64,
    tolerance: &Tolerance,
) -> ProvenanceMeshing<S> {
    let partial = mesh_partial(source, plans, least, tolerance, true)?;
    partial.whole(source)?;
    Ok((
        partial.mesh,
        partial.provenance,
        partial.over_tolerance,
        partial.error,
    ))
}

/// [`mesh`] that leaves each face that fails without triangles and each point a face cannot take
/// out of it, and lists them, instead of failing. Its mesh is [`mesh`]'s wherever that succeeds.
/// It works out the [`Provenance`] only when `track` is true.
pub fn mesh_partial<S: MeshSource>(
    source: &S,
    plans: &Plans<S>,
    least: f64,
    tolerance: &Tolerance,
    track: bool,
) -> PartialMeshing<S> {
    let join = |meshes: Vec<Cow<'_, Meshed<S>>>,
                left_out: HashSet<S::Face>,
                mut failed: Vec<(S::Face, SourceError<S>)>,
                options: &FaceOptions<'_, S::Edge>| {
        // A face that failed is named before an error joining the rest.
        let ((mesh, provenance, not_joined), meshes) =
            join_with(source, plans, meshes, tolerance, track, options).map_err(|error| {
                match failed.first() {
                    Some((_, failure)) => failure.clone(),
                    None => error,
                }
            })?;
        let over_tolerance = over_tolerance::<S>(&meshes);
        let error = largest_error::<S>(&meshes);
        let known = left_out
            .iter()
            .chain(failed.iter().map(|(f, _)| f))
            .copied()
            .collect();
        failed.extend(
            omitted(source, &mesh, &known)
                .into_iter()
                .map(|face| (face, MeshError::Omitted { face })),
        );
        Ok(PartialMesh {
            mesh,
            provenance,
            over_tolerance,
            error,
            left_out,
            failed,
            not_joined,
        })
    };
    let faces = source
        .faces()
        .into_iter()
        .filter(|&f| matches!(source.face(f), FaceSource::Surface { .. }))
        .collect::<Vec<_>>();
    let none = HashSet::new();
    let options = FaceOptions {
        least,
        leave_flat: false,
        blocked: &none,
        given: &[],
    };
    let first = faces
        .iter()
        .map(|&face| face_mesh(source, face, plans, tolerance, &options))
        .collect::<Vec<_>>();
    let flat_at = first
        .iter()
        .map(|r| match r {
            Ok(Outcome::Meshed(mesh)) => mesh.flat,
            Ok(Outcome::Flat(_)) => true,
            Err(failure) => failure.flat,
        })
        .collect::<Vec<_>>();
    let flat = flat_at.iter().any(|&f| f);
    let meshed = first
        .iter()
        .filter_map(|r| match r {
            Ok(Outcome::Meshed(mesh)) => Some(Cow::Borrowed(&**mesh)),
            _ => None,
        })
        .collect::<Vec<_>>();
    if !flat {
        let failed = faces
            .iter()
            .zip(&first)
            .filter_map(|(&face, r)| Some((face, r.as_ref().err()?.error.clone())))
            .collect();
        return join(meshed, HashSet::new(), failed, &options);
    }
    if first.iter().all(Result::is_ok) {
        match join(meshed, HashSet::new(), Vec::new(), &options) {
            Ok(partial)
                if partial.not_joined.is_empty()
                    && accept(source, &partial.mesh, &HashSet::new()).is_ok() =>
            {
                return Ok(partial);
            }
            _ => {}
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
    for (&face, _) in faces.iter().zip(&flat_at).filter(|(_, flat)| **flat) {
        if let Ok(Outcome::Flat(chords)) = face_mesh(source, face, plans, tolerance, &leave) {
            blocked.extend(chords);
            left_out.insert(face);
        }
    }
    let blocked_edges = blocked.iter().map(|&(e, ..)| e).collect::<HashSet<_>>();
    let leave = FaceOptions {
        blocked: &blocked,
        ..leave
    };
    let mut meshes = Vec::with_capacity(faces.len());
    let mut failed = Vec::new();
    for ((&face, result), &was_flat) in faces.iter().zip(&first).zip(&flat_at) {
        if left_out.contains(&face) {
            continue;
        }
        // A face with none of the blocked chords, of width and meshed, is as it was.
        let beside = match source.face(face) {
            FaceSource::Surface { loops, .. } => loops.iter().flatten().any(|c| {
                matches!(c.kind, SourceKind::Edge { edge, .. } if blocked_edges.contains(&edge))
            }),
            FaceSource::Triangulated { .. } => false,
        };
        match result {
            Ok(Outcome::Meshed(mesh)) if !was_flat && !beside => {
                meshes.push(Cow::Borrowed(&**mesh))
            }
            _ => match face_mesh(source, face, plans, tolerance, &leave) {
                Ok(Outcome::Meshed(mesh)) => meshes.push(Cow::Owned(*mesh)),
                Ok(Outcome::Flat(_)) => {
                    left_out.insert(face);
                }
                Err(failure) => failed.push((face, failure.error)),
            },
        }
    }
    join(meshes, left_out, failed, &leave)
}
