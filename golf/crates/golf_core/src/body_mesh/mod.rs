/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Triangle meshes of a [`Part`]'s bodies, sheets and wireframes, made with the
//! [`mesh`](crate::mesh) module.
//!
//! - [`mesh`] gives one mesh of every owner of a part, with its faces joined at their edges;
//!   [`mesh_partial`] gives what it can where a face cannot be meshed.
//!   [`body_mesh_with_provenance`] and [`mesh_body_partial_local`] mesh one owner.
//! - [`mesh_faces`] meshes faces on their own, and [`edge_lines`] gives each edge's points.
//! - [`BodySource`] reads a part as a [`MeshSource`], for the functions of the
//!   [`mesh`](crate::mesh) module.
//!
//! The part keeps what these functions make in its [`MeshCache`](crate::part::MeshCache)s: each
//! edge's points, as parameters along its curve, and each face's own mesh. A later request at the
//! same tolerance reuses them, and so does a later version of the part where the record did not
//! change. [`MeshCacheSnapshot`] saves them.

mod snapshot;

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Mutex;

use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::Event;
use golf_spaces::EventKind;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Record;
use golf_spaces::Toleranced;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use itertools::Itertools;
use rayon::prelude::*;
pub use snapshot::MeshCacheSnapshot;

use crate::geometry::CoedgeKind;
use crate::geometry::DomainError;
use crate::geometry::Limit;
use crate::geometry::SpaceCurveRef;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::mesh::CurveMap;
use crate::mesh::EdgePlans;
use crate::mesh::EdgeSource;
use crate::mesh::FaceMesh;
use crate::mesh::FaceSource;
use crate::mesh::Mesh;
use crate::mesh::MeshError;
use crate::mesh::MeshSource;
use crate::mesh::NotJoined;
use crate::mesh::Provenance;
use crate::mesh::SourceCoedge;
use crate::mesh::SourceKind;
use crate::mesh::SurfaceMap;
use crate::mesh::Tolerance;
use crate::part::EdgeKey;
use crate::part::Face;
use crate::part::FaceDomain;
use crate::part::FaceKey;
use crate::part::FacetDomain;
use crate::part::Owner;
use crate::part::Part;
use crate::part::PartError;
use crate::part::VertexKey;

/// Where an edge's points come from in a face's parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UvSource {
    /// The coedge's pcurve.
    Pcurve,
    /// The edge's point projected onto the surface.
    Lower,
}

/// Why meshing a part, or some of its faces, failed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum BodyMeshError {
    /// The joined mesh has more points than a `u32` index can name.
    #[error("the part mesh exceeds the point index limit")]
    PointLimit,
    /// A record of the part could not be read: an [`OperationError`](crate::part::OperationError),
    /// such as a missing record or a part from an aborted operation.
    #[error(transparent)]
    Operation(#[from] crate::part::OperationError),
    /// A record of the part is not valid, as the [`PartError`] says.
    #[error(transparent)]
    Part(#[from] PartError),
    /// A face's domain, the area its loops bound in its surface's parameters, could not be made.
    #[error("face {face:?} has no domain: {error}")]
    Domain {
        /// The face.
        face: FaceKey,
        /// Why its domain could not be made.
        error: DomainError,
    },
    /// The faces could not be meshed or joined, as the [`MeshError`] says.
    #[error(transparent)]
    Mesh(#[from] MeshError<FaceKey, EdgeKey>),
}

impl From<crate::geometry::AccessError> for BodyMeshError {
    fn from(error: crate::geometry::AccessError) -> Self {
        Self::Operation(error.into())
    }
}

/// Which of the two results a record keeps a request is for: the coarse base, at
/// [`base_tolerance`], or one refined result at any other tolerance, which a later one replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Base,
    Refined,
}

impl Slot {
    fn for_tolerance(requested: Tolerance, base: Tolerance) -> Self {
        if requested == base {
            Self::Base
        } else {
            Self::Refined
        }
    }
}

/// The two completed results retained for one generation, each made for one tolerance.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Kept<T> {
    base: Option<Arc<T>>,
    refined: Option<Arc<T>>,
}

impl<T> Kept<T> {
    /// The result kept for which `fits` holds, in either slot.
    fn find(&self, fits: impl Fn(&T) -> bool) -> Option<Arc<T>> {
        [&self.base, &self.refined]
            .into_iter()
            .flatten()
            .find(|k| fits(k))
            .cloned()
    }

    /// These results, with `slot`'s replaced by `made`.
    fn with(held: Option<&Self>, slot: Slot, made: Arc<T>) -> Self {
        let (base, refined) = held.map_or((None, None), |h| (h.base.clone(), h.refined.clone()));
        match slot {
            Slot::Base => Kept {
                base: Some(made),
                refined,
            },
            Slot::Refined => Kept {
                base,
                refined: Some(made),
            },
        }
    }
}

/// The base chord as a share of a body's [`size`].
const BASE_CHORD: f64 = 1e-2;
/// The base angle, in radians.
const BASE_ANGLE: f64 = 0.5;
/// The least size a body is taken as, so that a body of no size still gets a chord.
const LEAST_SIZE: f64 = 1e-3;

/// The diagonal of the box round a body's faces ([`Part::bounds`]), or a millimetre where none
/// has a box, and at least a micrometre.
pub fn size(body: &Part) -> f64 {
    match body.bounds() {
        Ok(Some(bounds)) => (bounds.max - bounds.min).length(),
        Ok(None) | Err(_) => 1.,
    }
    .max(LEAST_SIZE)
}

/// The smallest base tolerance of a body, sheet or wireframe, or the default coarse tolerance for
/// an empty part.
pub fn base_tolerance(body: &Part) -> Tolerance {
    body.owners()
        .filter_map(|owner| body_base_tolerance(body, owner).ok())
        .min_by(|a, b| a.chord.total_cmp(&b.chord))
        .unwrap_or_else(|| Tolerance::new(BASE_CHORD, BASE_ANGLE))
}

/// The base tolerance from the local bounds of a body, sheet or wireframe, independent of its
/// placement.
pub fn body_base_tolerance(
    part: &Part,
    owner: impl Into<Owner>,
) -> Result<Tolerance, BodyMeshError> {
    let mut bounds = None;
    for shell in part.owner_shells(owner.into())? {
        let record = part.shell_record(shell)?;
        let boxes = match record.contents() {
            crate::part::ShellContents::Faces(_) => record
                .face_keys()
                .map(|key| {
                    Ok(crate::geometry::available_geometry(
                        part.face(key)?.bounds_local(),
                    )?)
                })
                .collect::<Result<Vec<_>, BodyMeshError>>()?,
            _ => vec![
                crate::geometry::available_geometry(part.shell(shell)?.bounds_local())?.flatten(),
            ],
        };
        for b in boxes.into_iter().flatten() {
            bounds = Some(bounds.map_or(b, |previous| b.union(&previous)));
        }
    }
    let size = bounds
        .map_or(1., |b| (b.max - b.min).length())
        .max(LEAST_SIZE);
    Ok(Tolerance::new(BASE_CHORD * size, BASE_ANGLE))
}

/// A body's mesh, and how far it can stray from the body.
#[derive(Clone, Debug)]
pub struct BodyMesh {
    /// The mesh, its triangles named by the face each comes from.
    pub mesh: Mesh<FaceKey>,
    /// The largest of the edge plans' error, each face mesh's [`FaceMesh::error`], and for each
    /// mesh face how far its points can move in being joined; `None`, unknown, where no chord
    /// was asked for, a face was left with sides over the tolerance, or no bound was found.
    pub deviation: Option<Error>,
    /// The faces left with sides over the tolerance, as refinement could not split them, and how
    /// many.
    pub over_tolerance: Vec<(FaceKey, usize)>,
    /// The mesh's approximation of the body, against the chord tolerance asked for, if one was.
    pub record: Record,
    /// How many faces were meshed for this request rather than taken as kept.
    pub made: usize,
    /// The faces left without triangles, and why: those with no domain first, then those that could
    /// not be meshed, each in key order, then any others as [`Omitted`](MeshError::Omitted). Empty
    /// in a mesh from [`mesh`].
    pub failed: Vec<(FaceKey, BodyMeshError)>,
    /// The points faces put on an edge that a face beside them could not take, each leaving a gap
    /// between them there. Empty in a mesh from [`mesh`].
    pub not_joined: Vec<NotJoined<FaceKey, EdgeKey>>,
}

/// A body read through [`MeshSource`]. Every face's domain must have been computed without error:
/// a face whose domain failed is given as a mesh face with no triangles.
#[derive(Clone, Copy)]
pub struct BodySource<'b> {
    body: &'b Part,
    uv: UvSource,
    /// Where the edge points planned through the source are put to be kept, if they are.
    planned: Option<&'b Planned>,
    members: Option<&'b Members>,
}

#[derive(Default)]
struct Members {
    vertices: BTreeSet<VertexKey>,
    edges: BTreeSet<EdgeKey>,
    faces: BTreeSet<FaceKey>,
}

impl Members {
    fn of(part: &Part, owner: Owner) -> Result<Self, BodyMeshError> {
        let mut members = Self::default();
        for key in part.owner_shells(owner)? {
            let shell = part.shell_record(key)?;
            members.faces.extend(shell.face_keys());
            members.edges.extend(shell.edge_keys());
            members.vertices.extend(shell.vertex_keys());
        }
        Ok(members)
    }
}

/// Edge points planned for a request, retained in the owner once it succeeds.
type Planned = Mutex<Vec<(EdgeKey, Arc<EdgePoints>)>>;

impl<'b> BodySource<'b> {
    /// The body, reusing the edge points kept on it and keeping none it plans.
    pub fn new(body: &'b Part, uv: UvSource) -> Self {
        Self {
            body,
            uv,
            planned: None,
            members: None,
        }
    }

    /// The body, putting the edge points it plans in `planned`.
    fn planning(body: &'b Part, uv: UvSource, planned: &'b Planned) -> Self {
        Self {
            body,
            uv,
            planned: Some(planned),
            members: None,
        }
    }

    /// A mesh face's triangles, its points placed in the body's frame, each point its domain
    /// matched to a coedge's start marked as that coedge's vertex.
    fn triangulated(
        &self,
        view: &'b Face,
        domain: &FacetDomain,
        bindings: &crate::geometry::DomainBindings,
    ) -> FaceSource<FaceSurface<'b>, EdgeKey, VertexKey> {
        let Some(patch) = view.patch() else {
            return FaceSource::Triangulated {
                points: Vec::new(),
                triangles: Vec::new(),
            };
        };
        let isometry = view.surface_local().isometry;
        let mut points = patch
            .facets()
            .points()
            .iter()
            .map(|p| (isometry * *p, None))
            .collect::<Vec<_>>();
        for &(vertex, index) in &domain.vertices {
            if let Some((_, at)) = points.get_mut(index as usize)
                && let Some(vertex) = bindings.vertices.get(&vertex)
            {
                at.get_or_insert(vertex.key);
            }
        }
        // A face running against its triangles turns them over.
        let same = view.same_sense();
        let triangles = patch
            .facets()
            .triangles()
            .iter()
            .map(|&[a, b, c]| if same { [a, b, c] } else { [a, c, b] })
            .collect();
        FaceSource::Triangulated { points, triangles }
    }
}

/// An edge's curve, reusing completed parameter plans for a tolerance, and putting those it
/// plans in its request's list to keep.
pub struct EdgeCurve<'b> {
    edge: EdgeKey,
    curve: SpaceCurveRef<'b>,
    points: Option<Arc<Kept<EdgePoints>>>,
    planned: Option<&'b Planned>,
}

/// Completed parameter plans for an edge.
#[derive(Clone)]
struct EdgePoints {
    tolerance: Tolerance,
    range: (f64, f64),
    plan: Toleranced<Vec<f64>>,
}

impl CurveMap for EdgeCurve<'_> {
    fn point(&self, t: f64) -> Point3 {
        self.curve.point(Umm(t))
    }

    fn plan(&self, from: f64, to: f64, tolerance: &Tolerance) -> Toleranced<Vec<f64>> {
        let fits = |k: &EdgePoints| k.tolerance == *tolerance && k.range == (from, to);
        let kept = self.points.clone();
        if let Some(kept) = kept.and_then(|k| k.find(fits)) {
            return kept.plan.clone();
        }
        let plan = self.curve.plan((Umm(from), Umm(to)), tolerance);
        if let Some(Ok(mut planned)) = self.planned.map(Mutex::lock) {
            let made = EdgePoints {
                tolerance: *tolerance,
                range: (from, to),
                plan: plan.clone(),
            };
            planned.push((self.edge, Arc::new(made)));
        }
        plan
    }
}

/// A face's surface, placed in the body's frame.
#[derive(Clone, Copy)]
pub struct FaceSurface<'b>(crate::geometry::PlacedOwnerRef<'b, Surface>);

impl SurfaceMap for FaceSurface<'_> {
    fn point(&self, uv: Point2) -> Point3 {
        self.0.isometry * self.0.geometry.point(UVmm(uv))
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        let [su, sv] = self.0.geometry.derivatives(UVmm(uv));
        let n = su.cross(sv).try_normalize_over(f64::MIN_POSITIVE)?;
        Some(self.0.isometry.rotation() * n)
    }

    fn periods(&self) -> [Option<f64>; 2] {
        self.0.geometry.periods()
    }

    fn second_bounds(&self, lo: Point2, hi: Point2) -> Option<Toleranced<[f64; 3]>> {
        Some(self.0.geometry.second_bounds(UVmm(lo), UVmm(hi)))
    }

    fn costly_bounds(&self) -> bool {
        self.0.geometry.costly_bounds()
    }
}

/// The copy of `p`, by whole periods, nearest `near`.
fn nearest(p: Point2, near: Point2, periods: [Option<f64>; 2]) -> Point2 {
    Vector2::from_fn(|i| match periods[i] {
        Some(period) => p[i] + period * ((near[i] - p[i]) / period).round(),
        None => p[i],
    })
}

impl<'b> MeshSource for BodySource<'b> {
    type Vertex = VertexKey;
    type Edge = EdgeKey;
    type Face = FaceKey;
    type Curve<'a>
        = EdgeCurve<'a>
    where
        Self: 'a;
    type Surface<'a>
        = FaceSurface<'a>
    where
        Self: 'a;

    fn vertices(&self) -> Vec<(VertexKey, Point3)> {
        if let Some(members) = self.members {
            return members
                .vertices
                .iter()
                .filter_map(|&key| Some((key, self.body.vertex(key).ok()?.point_local())))
                .collect();
        }
        self.body
            .vertices()
            .map(|(v, r)| (v, r.point_local()))
            .collect()
    }

    fn edges(&self) -> Vec<EdgeKey> {
        if let Some(members) = self.members {
            return members.edges.iter().copied().collect();
        }
        self.body.edges().map(|(e, _)| e).collect()
    }

    fn vertex_tolerance(&self, vertex: VertexKey) -> f64 {
        self.body.vertex(vertex).map_or(0., |v| v.tolerance())
    }

    fn edge_tolerance(&self, edge: EdgeKey) -> f64 {
        self.body.edge_record(edge).map_or(0., |e| e.tolerance())
    }

    fn edge(&self, edge: EdgeKey) -> Option<EdgeSource<EdgeCurve<'_>, VertexKey>> {
        let rec = self.body.edge(edge).ok()?.record();
        Some(EdgeSource {
            curve: EdgeCurve {
                edge,
                curve: rec.curve_local(),
                points: self.body.edge_parameters(edge).ok()?.get().ok()?,
                planned: self.planned,
            },
            range: (rec.range().0.0, rec.range().1.0),
            ends: rec.ends(),
        })
    }

    fn faces(&self) -> Vec<FaceKey> {
        if let Some(members) = self.members {
            return members.faces.iter().copied().collect();
        }
        self.body.faces().map(|(f, _)| f).collect()
    }

    /// Whether the body has faces, every edge is used by two coedges, mesh faces' among them, and
    /// every face without loops is closed on its own.
    fn closed(&self) -> bool {
        let mut uses = self
            .edges()
            .into_iter()
            .map(|e| (e, 0usize))
            .collect::<HashMap<_, _>>();
        let faces = self.faces();
        if faces.is_empty() {
            return false;
        }
        for key in faces {
            let Ok(f) = self.body.face_record(key) else {
                return false;
            };
            if f.loops().is_empty()
                && matches!(f.surface_local().as_geometry(), Surface::Mesh(patch) if !patch.facets().is_closed())
            {
                return false;
            }
            for coedge in f.loops().iter().flatten() {
                *uses.entry(coedge.edge_key()).or_default() += 1;
            }
        }
        uses.values().all(|&n| n == 2)
    }

    fn face(&self, face: FaceKey) -> FaceSource<FaceSurface<'_>, EdgeKey, VertexKey> {
        let empty = || FaceSource::Triangulated {
            points: Vec::new(),
            triangles: Vec::new(),
        };
        let Ok(query) = self.body.face(face) else {
            return empty();
        };
        let view = query.record();
        let Ok(bound) = query.bound_domain() else {
            return empty();
        };
        let domain = match bound.domain.as_ref() {
            FaceDomain::Parametric(d) => d,
            FaceDomain::Facets(facets) => return self.triangulated(view, facets, &bound.bindings),
        };
        let loops = domain
            .domain
            .loops()
            .iter()
            .map(|l| {
                l.coedges
                    .iter()
                    .map(|c| {
                        let kind = match c.kind {
                            CoedgeKind::Edge { edge, .. } => {
                                let (from, to) = c.ends();
                                SourceKind::Edge {
                                    edge: bound.bindings.edges.get(&edge)?.key,
                                    from: from.0,
                                    to: to.0,
                                }
                            }
                            CoedgeKind::Limit(Limit::Period { axis, .. }) => {
                                SourceKind::Period { axis }
                            }
                            CoedgeKind::Limit(Limit::Singularity { axis, .. }) => {
                                SourceKind::Pole { axis }
                            }
                        };
                        Some(SourceCoedge {
                            kind,
                            start: c.start.uv,
                            start_vertex: match c.start.vertex {
                                Some(vertex) => Some(bound.bindings.vertices.get(&vertex)?.key),
                                None => None,
                            },
                        })
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>();
        let Some(loops) = loops else {
            return empty();
        };
        FaceSource::Surface {
            surface: FaceSurface(view.surface_local()),
            same_sense: view.same_sense(),
            loops,
        }
    }

    /// Tests whole-period copies of `uv` against the domain, edges included within rounding.
    /// A face without a parametric domain holds every point.
    fn inside(&self, face: FaceKey, uv: Point2) -> bool {
        let Ok(query) = self.body.face(face) else {
            return true;
        };
        let Ok(held) = query.domain() else {
            return true;
        };
        let Some(domain) = held.parametric() else {
            return true;
        };
        let domain = &domain.domain;
        let Some((lo, hi)) = domain.ends_box() else {
            return true;
        };
        let periods = query.surface_local().geometry.periods();
        let size = [lo, hi]
            .map(|p| p.abs().max_element())
            .into_iter()
            .chain(periods.into_iter().flatten())
            .fold(1_f64, f64::max);
        let tolerance = PARAMETER_ROUNDING * size;
        let Some(window) = domain.period_window(periods) else {
            return true;
        };
        let middle = Vector2::from_fn(|i| window[i] + periods[i].map_or(0., |p| p / 2.));
        let uv = nearest(uv, middle, periods);
        // A point on an edge of the window, as on the seam of a face that wraps a whole period,
        // has a copy on the other edge too.
        let copies = |i: usize| {
            let other = match periods[i] {
                Some(p) if uv[i] - window[i] <= tolerance => Some(uv[i] + p),
                Some(p) if window[i] + p - uv[i] <= tolerance => Some(uv[i] - p),
                _ => None,
            };
            [Some(uv[i]), other].into_iter().flatten()
        };
        copies(0).any(|u| {
            copies(1).any(|v| {
                domain.locate(UVmm(Point2::new(u, v)), tolerance)
                    != crate::geometry::Location::Outside
            })
        })
    }

    fn coedge_uv(
        &self,
        face: FaceKey,
        loop_index: usize,
        coedge_index: usize,
        t: f64,
        near: Point2,
    ) -> Option<Point2> {
        let query = self.body.face(face).ok()?;
        let view = query.record();
        let bound = query.bound_domain().ok()?;
        let domain = bound.domain.parametric()?;
        let coedge = domain
            .domain
            .loops()
            .get(loop_index)?
            .coedges
            .get(coedge_index)?;
        let surface = view.surface_local();
        let periods = surface.geometry.periods();
        let uv = match (self.uv, coedge.kind) {
            (UvSource::Lower, CoedgeKind::Edge { edge, .. }) => {
                let rec = bound.bindings.edges.get(&edge)?;
                let local = surface
                    .isometry
                    .inverse_transform_point(rec.curve_local().point(Umm(t)));
                // The edge's point is known only to within the edge's tolerance.
                surface
                    .geometry
                    .project_within(&local, Some(UVmm(near)), rec.tolerance())
                    .ok()?
                    .0
            }
            _ => coedge.pcurve.point(Umm(t)).0,
        };
        Some(nearest(uv, near, periods))
    }
}

/// A completed face mesh, with what it was made for.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct FaceMeshes {
    tolerance: Tolerance,
    uv: UvSource,
    mesh: FaceMesh<VertexKey, EdgeKey, FaceKey>,
    boundary: Arc<[(EdgeKey, [VertexKey; 2])]>,
}

/// How far a point of a face's parameters may be from its boundary by rounding, as a share of the
/// size of the parameters, which is at least 1.
const PARAMETER_ROUNDING: f64 = 64. * f64::EPSILON;

/// The least distance points merge within; each vertex and edge merges within its own tolerance
/// where that is larger.
const LEAST: f64 = crate::part::BASE_TOLERANCE;

/// The first face of `faces`, in key order, whose domain could not be made, if any.
fn domains(body: &Part, faces: &[FaceKey]) -> Result<(), BodyMeshError> {
    match body.domain_failures(faces).into_iter().next() {
        Some((face, error)) => Err(BodyMeshError::Domain { face, error }),
        None => Ok(()),
    }
}

/// How far a mesh face's triangles can move in being joined, estimated: the largest tolerance of
/// its edges and their vertices, or how far a point matched to a vertex is from it where that is
/// more.
fn joined_mesh_face_error(body: &Part, face: FaceKey) -> Error {
    let Ok(query) = body.face(face) else {
        return Error::estimated(0.);
    };
    let keys = query.edges().ok();
    let edges = keys
        .iter()
        .flat_map(|keys| keys.iter())
        .filter_map(|&e| body.edge_record(e).ok());
    let tolerances = edges
        .flat_map(|e| {
            let ends = e
                .ends()
                .map(|v| body.vertex(v).map_or(0., |v| v.tolerance()));
            [e.tolerance(), ends[0], ends[1]]
        })
        .fold(0., f64::max);
    let moved = query.bound_domain().ok().and_then(|bound| {
        let view = query.record();
        let FaceDomain::Facets(domain) = bound.domain.as_ref() else {
            return None;
        };
        let (isometry, points) = (
            view.surface_local().isometry,
            view.patch()?.facets().points(),
        );
        let moved = domain.vertices.iter().filter_map(|&(v, i)| {
            let p = isometry * *points.get(i as usize)?;
            Some((bound.vertex(v).ok()?.point_local() - p).length())
        });
        Some(moved.fold(0., f64::max))
    });
    Error::estimated(tolerances.max(moved.unwrap_or(0.)))
}

/// Whether the face's domain is triangles, which a mesh face needs no meshing for.
fn is_mesh_face(body: &Part, face: FaceKey) -> bool {
    body.face(face).is_ok_and(|query| {
        query
            .domain()
            .is_ok_and(|domain| matches!(domain.as_ref(), FaceDomain::Facets(_)))
    })
}

/// Meshes each of `faces` on its own, in parallel, or reuses the mesh kept for it, and keeps what
/// it made with its edges' points, unless a face fails. Returns how many faces it meshed.
pub fn mesh_faces(
    body: &Part,
    faces: &[FaceKey],
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<usize, BodyMeshError> {
    domains(body, faces)?;
    let mut groups = std::collections::BTreeMap::<Option<Owner>, Vec<FaceKey>>::new();
    for &face in faces {
        let shell = body.face_shells(face)?.iter().copied().collect_array::<1>();
        let owner = shell.map(|[s]| body.shell_owner(s)).transpose()?.flatten();
        groups.entry(owner).or_default().push(face);
    }
    let mut pending = Vec::new();
    let mut made = 0;
    for (key, faces) in groups {
        let base = match key {
            Some(key) => body_base_tolerance(body, key)?,
            None => base_tolerance(body),
        };
        let slot = Slot::for_tolerance(*tolerance, base);
        let planned = Planned::default();
        let source = BodySource::planning(body, uv, &planned);
        let mut edges = BTreeSet::new();
        for &face in &faces {
            let keys = body
                .face(face)?
                .edges()
                .map_err(|error| BodyMeshError::Domain {
                    face,
                    error: error.into(),
                })?;
            edges.extend(keys.iter().copied());
        }
        let plans = EdgePlans::for_edges(&source, edges, tolerance)?;
        let found = face_meshes(&source, &faces, &plans, tolerance)?;
        made += found
            .iter()
            .filter(|(.., origin)| *origin == MeshOrigin::Made)
            .count();
        pending.push((found, planned, slot));
    }
    keep_all(body, pending)?;
    Ok(made)
}

/// Each edge's points in the part frame, at the parameters meshing at `tolerance` plans for it
/// before a face refines them.
pub fn edge_lines(
    body: &Part,
    tolerance: &Tolerance,
) -> Result<Vec<(EdgeKey, Vec<Point3>)>, BodyMeshError> {
    sample_lines(body, tolerance, MeshFrame::Part)
}

/// Samples each edge in its owner's local frame, for display with a separate placement.
pub fn edge_lines_local(
    body: &Part,
    tolerance: &Tolerance,
) -> Result<Vec<(EdgeKey, Vec<Point3>)>, BodyMeshError> {
    sample_lines(body, tolerance, MeshFrame::Body)
}

#[derive(Clone, Copy, PartialEq)]
enum MeshFrame {
    Part,
    Body,
}

fn sample_lines(
    body: &Part,
    tolerance: &Tolerance,
    frame: MeshFrame,
) -> Result<Vec<(EdgeKey, Vec<Point3>)>, BodyMeshError> {
    let source = BodySource::new(body, UvSource::Pcurve);
    let plans = EdgePlans::new(&source, tolerance)?;
    body.edges()
        .map(|(key, _)| {
            let edge = body.edge(key)?;
            let curve = match frame {
                MeshFrame::Part => edge.curve()?,
                MeshFrame::Body => edge.curve_local(),
            };
            let points = plans
                .params(key)
                .iter()
                .map(|&t| curve.point(Umm(t)))
                .collect();
            Ok((key, points))
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MeshOrigin {
    Held,
    Rebound,
    Made,
}

type Found = Vec<(FaceKey, Arc<FaceMeshes>, MeshOrigin)>;

/// Each of `faces`' meshes: the one kept for the tolerance, or one made, which is not yet kept.
fn face_meshes(
    source: &BodySource<'_>,
    faces: &[FaceKey],
    plans: &EdgePlans<VertexKey, EdgeKey>,
    tolerance: &Tolerance,
) -> Result<Found, BodyMeshError> {
    let (body, uv) = (source.body, source.uv);
    let faces = faces
        .iter()
        .copied()
        .filter(|&f| !is_mesh_face(body, f))
        .collect::<Vec<_>>();
    let mesh_face = |&face: &FaceKey| {
        let slot = body.face_mesh(face)?;
        let fits = |k: &FaceMeshes| k.tolerance == *tolerance && k.uv == uv;
        let kept = slot
            .get::<Kept<FaceMeshes>>()
            .map_err(crate::part::OperationError::from)?;
        if let Some(kept) = kept.and_then(|k| k.find(fits)) {
            if kept.mesh.face() == face {
                return Ok((face, kept, MeshOrigin::Held));
            }
            let boundary: Arc<[_]> = body
                .face(face)?
                .loops()
                .iter()
                .flatten()
                .map(|coedge| (coedge.edge.key, coedge.edge.ends()))
                .collect();
            let edges = kept
                .boundary
                .iter()
                .zip(boundary.iter())
                .map(|((old, _), (new, _))| (*old, *new))
                .collect::<HashMap<_, _>>();
            let vertices = kept
                .boundary
                .iter()
                .zip(boundary.iter())
                .flat_map(|((_, old), (_, new))| old.iter().copied().zip(new.iter().copied()))
                .collect::<HashMap<_, _>>();
            let mesh = kept.mesh.try_rebind(
                face,
                |key| {
                    vertices
                        .get(&key)
                        .copied()
                        .ok_or(crate::geometry::AccessError::Unbound(
                            crate::geometry::Entity::Vertex(key),
                        ))
                },
                |key| {
                    edges
                        .get(&key)
                        .copied()
                        .ok_or(crate::geometry::AccessError::Unbound(
                            crate::geometry::Entity::Edge(key),
                        ))
                },
            )?;
            return Ok((
                face,
                Arc::new(FaceMeshes {
                    tolerance: kept.tolerance,
                    uv: kept.uv,
                    mesh,
                    boundary,
                }),
                MeshOrigin::Rebound,
            ));
        }
        let mesh = crate::mesh::mesh_face(source, face, plans, LEAST, tolerance)?;
        let made = FaceMeshes {
            tolerance: *tolerance,
            uv,
            mesh,
            boundary: body
                .face(face)?
                .loops()
                .iter()
                .flatten()
                .map(|coedge| (coedge.edge.key, coedge.edge.ends()))
                .collect(),
        };
        Ok((face, Arc::new(made), MeshOrigin::Made))
    };
    const PARALLEL_FACES: usize = 16;
    if faces.len() < PARALLEL_FACES {
        faces.iter().map(mesh_face).collect()
    } else {
        faces.par_iter().map(mesh_face).collect()
    }
}

/// Keeps completed meshes and plans, preserving the other tolerance slot during concurrent updates.
fn keep(body: &Part, found: &Found, planned: Planned, slot: Slot) -> Result<(), BodyMeshError> {
    for (face, mesh, _) in found
        .iter()
        .filter(|(.., origin)| *origin != MeshOrigin::Held)
    {
        body.face_mesh(*face)?
            .update(|held: Option<&Kept<FaceMeshes>>| Kept::with(held, slot, mesh.clone()))
            .map_err(crate::part::OperationError::from)?;
    }
    // A lock poisoned by a panic while planning leaves the points unkept.
    for (edge, points) in planned.into_inner().unwrap_or_default() {
        body.edge_parameters(edge)?
            .update(|held: Option<&Kept<EdgePoints>>| Kept::with(held, slot, points.clone()))
            .map_err(crate::part::OperationError::from)?;
    }
    Ok(())
}

/// The body's watertight mesh: its faces meshed on their own, or taken as kept, then joined. What
/// it made is kept only once the joined mesh passes its checks. Where a face has no width or
/// cannot be meshed on its own, the whole body is meshed by
/// [`mesh::mesh_partial`](crate::mesh::mesh_partial) and nothing is kept.
pub fn mesh(body: &Part, tolerance: &Tolerance, uv: UvSource) -> Result<BodyMesh, BodyMeshError> {
    let (mesh, _, whole) = mesh_tracking(body, Some(tolerance), uv, false, MeshFrame::Part)?;
    whole.map(|()| mesh)
}

/// Meshes each body at its own base tolerance and returns the mesh in the part frame.
pub fn base_mesh(part: &Part, uv: UvSource) -> Result<BodyMesh, BodyMeshError> {
    let (mesh, _, whole) = mesh_tracking(part, None, uv, false, MeshFrame::Part)?;
    whole.map(|()| mesh)
}

/// [`mesh`] that leaves each face that cannot be meshed without triangles and each point a face
/// cannot take out of it, and lists them in [`BodyMesh::failed`] and [`BodyMesh::not_joined`],
/// instead of failing. Where `mesh` succeeds it gives the same mesh.
pub fn mesh_partial(
    body: &Part,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<BodyMesh, BodyMeshError> {
    mesh_tracking(body, Some(tolerance), uv, false, MeshFrame::Part).map(|(mesh, ..)| mesh)
}

/// A partial mesh for display with separate body placements. Triangle face keys identify the owner.
pub fn mesh_partial_local(
    part: &Part,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<BodyMesh, BodyMeshError> {
    mesh_tracking(part, Some(tolerance), uv, false, MeshFrame::Body).map(|(mesh, ..)| mesh)
}

/// What a mesh records of where its points and triangle corners came from.
pub type BodyProvenance = Provenance<VertexKey, EdgeKey, FaceKey>;

/// [`mesh`], with the [`BodyProvenance`] of the mesh it returns: the same [`BodyMesh`], and for
/// each of its points and triangles where it came from.
pub fn mesh_with_provenance(
    body: &Part,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<(BodyMesh, BodyProvenance), BodyMeshError> {
    let (mesh, provenance, whole) =
        mesh_tracking(body, Some(tolerance), uv, true, MeshFrame::Part)?;
    whole.map(|()| (mesh, provenance))
}

/// [`mesh_partial`], with the [`BodyProvenance`] of the mesh it returns: for each of its points
/// and triangles where it came from.
pub fn mesh_partial_with_provenance(
    body: &Part,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<(BodyMesh, BodyProvenance), BodyMeshError> {
    mesh_tracking(body, Some(tolerance), uv, true, MeshFrame::Part)
        .map(|(mesh, provenance, _)| (mesh, provenance))
}

/// Meshes one body, sheet or wireframe in local coordinates, using the supplied tolerance and
/// keeping point sources.
pub fn body_mesh_with_provenance(
    part: &Part,
    key: impl Into<Owner>,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<(BodyMesh, BodyProvenance), BodyMeshError> {
    let (mesh, provenance, whole) = mesh_one_local(part, key.into(), tolerance, uv, true)?;
    whole.map(|()| (mesh, provenance))
}

/// Display mesh of one body, sheet or wireframe, with failed faces and unjoined points retained as
/// diagnostics.
pub fn mesh_body_partial_local(
    part: &Part,
    key: impl Into<Owner>,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<BodyMesh, BodyMeshError> {
    mesh_one_local(part, key.into(), tolerance, uv, false).map(|(mesh, ..)| mesh)
}

fn mesh_one_local(
    part: &Part,
    key: Owner,
    tolerance: &Tolerance,
    uv: UvSource,
    track: bool,
) -> Result<Tracked, BodyMeshError> {
    let members = Members::of(part, key)?;
    let slot = Slot::for_tolerance(*tolerance, body_base_tolerance(part, key)?);
    let mut pending = Vec::new();
    let result = mesh_members(
        part,
        Some(&members),
        tolerance,
        uv,
        track,
        slot,
        &mut pending,
    )?;
    if result.2.is_ok() {
        keep_all(part, pending)?;
    }
    Ok(result)
}

fn keep_all(part: &Part, pending: Vec<(Found, Planned, Slot)>) -> Result<(), BodyMeshError> {
    for (found, planned, slot) in pending {
        keep(part, &found, planned, slot)?;
    }
    Ok(())
}

/// The partial mesh, its provenance, and `Ok` where it is whole, else the error [`mesh`] gives.
type Tracked = (BodyMesh, BodyProvenance, Result<(), BodyMeshError>);

/// [`mesh_partial`], with the provenance where `track` is true (else it is empty and none of it is
/// worked out), and whether the mesh is whole.
fn mesh_tracking(
    part: &Part,
    requested: Option<&Tolerance>,
    uv: UvSource,
    track: bool,
    frame: MeshFrame,
) -> Result<Tracked, BodyMeshError> {
    let mut combined: Option<Tracked> = None;
    let mut pending = Vec::new();
    for key in part.owners() {
        let base = body_base_tolerance(part, key)?;
        let tolerance = requested.unwrap_or(&base);
        let slot = Slot::for_tolerance(*tolerance, base);
        let members = Members::of(part, key)?;
        let (mut mesh, provenance, whole) = mesh_members(
            part,
            Some(&members),
            tolerance,
            uv,
            track,
            slot,
            &mut pending,
        )?;
        let at = part.owner_placement(key)?.rigid();
        if frame == MeshFrame::Part && at != golf_spaces::Rigid::IDENTITY {
            for p in &mut mesh.mesh.positions {
                *p = at * *p;
            }
            for triangle in &mut mesh.mesh.triangles {
                triangle.normals = triangle.normals.map(|n| at.transform_vector(n));
            }
        }
        match &mut combined {
            None => combined = Some((mesh, provenance, whole)),
            Some((all, sources, status)) => {
                let count = all.mesh.positions.len();
                if count.saturating_add(mesh.mesh.positions.len()) > u32::MAX as usize {
                    return Err(BodyMeshError::PointLimit);
                }
                let offset = count as u32;
                all.mesh.positions.extend(mesh.mesh.positions);
                all.mesh
                    .triangles
                    .extend(mesh.mesh.triangles.into_iter().map(|mut t| {
                        t.vertices = t.vertices.map(|v| v + offset);
                        t
                    }));
                sources.origins.extend(provenance.origins);
                sources.corner_uvs.extend(provenance.corner_uvs);
                sources
                    .dropped
                    .extend(provenance.dropped.into_iter().map(|mut t| {
                        t.vertices = t.vertices.map(|v| v + offset);
                        t
                    }));
                all.made += mesh.made;
                all.failed.extend(mesh.failed);
                all.not_joined.extend(mesh.not_joined);
                all.over_tolerance.extend(mesh.over_tolerance);
                all.record = all.record.and(&mesh.record);
                all.deviation = all.deviation.zip(mesh.deviation).map(|(a, b)| a.max(b));
                if status.is_ok() {
                    *status = whole;
                }
            }
        }
    }
    let result = match combined {
        Some(result) => result,
        None => mesh_members(
            part,
            None,
            requested.unwrap_or(&Tolerance::new(BASE_CHORD, BASE_ANGLE)),
            uv,
            track,
            Slot::Base,
            &mut pending,
        )?,
    };
    if result.2.is_ok() {
        keep_all(part, pending)?;
    }
    Ok(result)
}

fn mesh_members(
    body: &Part,
    members: Option<&Members>,
    tolerance: &Tolerance,
    uv: UvSource,
    track: bool,
    slot: Slot,
    pending: &mut Vec<(Found, Planned, Slot)>,
) -> Result<Tracked, BodyMeshError> {
    let planned = Planned::default();
    let mut source = BodySource::planning(body, uv, &planned);
    source.members = members;
    let faces = source.faces();
    let no_domain = body
        .domain_failures(&faces)
        .into_iter()
        .map(|(face, error)| (face, BodyMeshError::Domain { face, error }))
        .collect::<Vec<_>>();
    let faces = faces
        .into_iter()
        .filter(|f| no_domain.iter().all(|(g, _)| g != f))
        .collect::<Vec<_>>();
    // A face with no domain is named before any other error, as `mesh` names it.
    let domain_first = |error: BodyMeshError| match no_domain.first() {
        Some((_, domain)) => domain.clone(),
        None => error,
    };
    let plans = EdgePlans::new(&source, tolerance).map_err(|e| domain_first(e.into()))?;
    let mesh_faces = faces
        .iter()
        .filter(|&&f| is_mesh_face(body, f))
        .map(|&f| joined_mesh_face_error(body, f))
        .fold(Error::ZERO, Error::max);
    let result = |mesh: Mesh<FaceKey>,
                  over_tolerance: Vec<(FaceKey, usize)>,
                  face_error: Error,
                  made,
                  failed: Vec<(FaceKey, BodyMeshError)>,
                  not_joined: Vec<NotJoined<FaceKey, EdgeKey>>| {
        // A chord limit of zero, or none, is not applied, so it bounds nothing.
        let bounded = tolerance.chord > 0. && tolerance.chord.is_finite();
        let whole = failed.is_empty() && not_joined.is_empty();
        let deviation = (bounded && over_tolerance.is_empty() && whole)
            .then(|| plans.error().max(face_error).max(mesh_faces))
            .filter(|d| d.bound().is_finite());
        let record = Record::of(Event {
            kind: EventKind::Approximation,
            what: "body meshed".into(),
            requested: bounded.then_some(tolerance.chord),
            achieved: deviation.unwrap_or(Error::estimated(f64::INFINITY)),
        });
        BodyMesh {
            mesh,
            deviation,
            over_tolerance,
            record,
            made,
            failed,
            not_joined,
        }
    };
    match face_meshes(&source, &faces, &plans, tolerance) {
        Ok(found) if found.iter().all(|(_, f, _)| !f.mesh.is_flat()) => {
            let made = found
                .iter()
                .filter(|(.., origin)| *origin == MeshOrigin::Made)
                .count();
            let meshes = found
                .iter()
                .map(|(_, f, _)| Cow::Borrowed(&f.mesh))
                .collect();
            let ((mesh, provenance, not_joined), joined) =
                crate::mesh::join_partial(&source, &plans, meshes, LEAST, tolerance, track)
                    .map_err(|e| domain_first(e.into()))?;
            let over = joined
                .iter()
                .filter(|f| f.over_tolerance() > 0)
                .map(|f| (f.face(), f.over_tolerance()))
                .collect();
            let error = joined
                .iter()
                .map(|f| f.error())
                .fold(Error::ZERO, Error::max);
            let whole = match (no_domain.first(), not_joined.first()) {
                (Some((_, error)), _) => Err(error.clone()),
                (None, Some(&n)) => Err(n.error().into()),
                (None, None) => {
                    crate::mesh::accept(&source, &mesh, &HashSet::new()).map_err(Into::into)
                }
            };
            let known = no_domain.iter().map(|(f, _)| *f).collect();
            let omitted = crate::mesh::omitted(&source, &mesh, &known)
                .into_iter()
                .map(|face| (face, MeshError::Omitted { face }.into()))
                .collect::<Vec<_>>();
            if whole.is_ok() {
                pending.push((found, planned, slot));
            }
            let failed = no_domain.into_iter().chain(omitted).collect();
            let meshed = result(mesh, over, error, made, failed, not_joined);
            Ok((meshed, provenance, whole))
        }
        Err(error @ BodyMeshError::Part(_)) => Err(domain_first(error)),
        _ => {
            let partial = crate::mesh::mesh_partial(&source, &plans, LEAST, tolerance, track)
                .map_err(|e| domain_first(e.into()))?;
            let whole = match no_domain.first() {
                Some((_, error)) => Err(error.clone()),
                None => partial.whole(&source).map_err(Into::into),
            };
            let made = faces.iter().filter(|&&f| !is_mesh_face(body, f)).count();
            // A face with no domain has no triangles, so the mesher lists it as omitted too.
            let mesher_failed = partial
                .failed
                .into_iter()
                .filter(|(f, _)| no_domain.iter().all(|(g, _)| g != f))
                .map(|(f, e)| (f, e.into()))
                .collect::<Vec<_>>();
            let failed = no_domain.into_iter().chain(mesher_failed).collect();
            let meshed = result(
                partial.mesh,
                partial.over_tolerance,
                partial.error,
                made,
                failed,
                partial.not_joined,
            );
            Ok((meshed, partial.provenance, whole))
        }
    }
}
