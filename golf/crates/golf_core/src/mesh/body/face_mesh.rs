/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! One face meshed on its own (level 3b): from its loops and its edges' points, adding
//! extra points on its edges where it needs them.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use golf_spaces::Error;
use golf_spaces::Point2;
use golf_spaces::Point3;

use super::Corner;
use super::boundary::Chord;
use super::boundary::EdgeUses;
use super::boundary::Poles;
use super::boundary::face_boundary;
use super::curves::EdgePlans;
use super::curves::FaceCurves;
use super::face::ChordKey;
use super::face::FaceRule;
use super::face::Triangulation;
use super::face::chord_key;
use super::prepared::CoedgeUse;
use super::prepared::PreparedFace;
use super::scope::MeshScope;
use crate::geometry::AccessError;
use crate::geometry::BoundaryReplacements;
use crate::geometry::EdgeKey;
use crate::geometry::FaceKey;
use crate::geometry::UVmm;
use crate::geometry::VertexKey;
use crate::mesh::Axis;
use crate::mesh::Boundary;
use crate::mesh::Domain;
use crate::mesh::EdgeId as TriEdge;
use crate::mesh::MeshError;
use crate::mesh::Place;
use crate::mesh::Sag;
use crate::mesh::StartError;
use crate::mesh::Tolerance;
use crate::mesh::TriMesh;
use crate::mesh::TriangulationError;
use crate::mesh::UvSource;
use crate::mesh::refine::RefineRule;
use crate::mesh::refine::Refiner;
use crate::mesh::refine::Step;

/// How many rounds of sampling the edges more finely a face that could not be started gets before
/// it fails. Each round doubles their points.
const RETRY_ROUNDS: usize = 8;

/// After how many rounds in a row asking for the same edges the retries stop.
const RETRY_UNCHANGED: usize = 2;

/// How many times its plan's segments a retry may refine an edge to.
const RETRY_REFINED: usize = 256;

/// After how many rounds a face that still cannot be started has all its edges sampled more
/// finely, not only those [`Retry`] names.
const WHOLE_FACE_AFTER: usize = 3;

/// The most vertices one face may have.
const MAX_VERTICES: usize = 4_000_000;

/// The shortest chord of an edge, as a part of the edge's range, that may be split.
const SHORTEST_SPLIT: f64 = 1e-9;

/// How many rounds a face whose loops cross may take points on its edges at the feet of the other
/// loop's points, before it samples whole edges more finely instead.
const MATCH_ROUNDS: usize = 16;

/// How many halvings find the foot of a point on a chord's piece of its edge.
const FOOT_STEPS: usize = 64;

/// The step, as a part of a chord's range, over which a foot's search takes its edge's tangent.
const TANGENT_STEP: f64 = 1e-6;

/// How near a point and its foot on another edge's chord are, relative to the chord's length, when
/// they are one point: nearer, the triangles between them would have almost no area.
const TOUCH: f64 = 1e-9;

/// A face's mesh, made on its own (level 3b). Where it added points on its edges, a face meshed
/// alone can leave gaps against its neighbours, no wider than the chord tolerance;
/// [`super::stitch_partial`] closes them.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FaceMesh {
    pub(in crate::mesh) face: FaceKey,
    pub(super) data: Arc<FaceMeshData>,
    pub(in crate::mesh) same_sense: bool,
    /// Whether the face has no width between two vertices.
    pub(in crate::mesh) flat: bool,
    /// Sides left over the tolerance, which refinement could not split.
    pub(in crate::mesh) over_tolerance: usize,
    /// Whether every side and triangle was found within the tolerance by a proven bound.
    pub(in crate::mesh) proven: bool,
    /// How far its facets can be from its surface once the faces are joined.
    pub(in crate::mesh) error: Error,
}

/// A completed face mesh (level 3b) with what it was made for.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct KeptFaceMesh {
    /// The tolerance the mesh was made for.
    pub tolerance: Tolerance,
    /// Where the mesh took its edges' points in the face's parameters from.
    pub uv: UvSource,
    /// The face's own mesh.
    pub mesh: FaceMesh,
    /// The face's coedges when the mesh was made: each edge and its end vertices.
    pub(in crate::mesh) boundary: Arc<[(EdgeKey, [VertexKey; 2])]>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct FaceMeshData {
    pub(super) mesh: Triangulation,
    pub(super) uses: EdgeUses,
    /// The face's extra points: each on an edge, at a parameter.
    pub(super) extras: Vec<(EdgeKey, f64)>,
    /// Pairs of points of its edges, each an edge and a parameter, that are one point of the mesh.
    pub(super) touches: Vec<[(EdgeKey, f64); 2]>,
    /// Points at poles and apexes that are not vertices of the body.
    pub(super) poles: Vec<Point3>,
}

impl FaceMesh {
    /// The face this is the mesh of.
    pub fn face(&self) -> FaceKey {
        self.face
    }

    /// The points the face added on its edges, beyond the edges' own, as the edge and parameter.
    pub fn extras(&self) -> &[(EdgeKey, f64)] {
        &self.data.extras
    }

    /// Whether the face has no width between two vertices, so that [`crate::mesh::mesh_scope`] may
    /// leave it without triangles.
    pub fn is_flat(&self) -> bool {
        self.flat
    }

    /// Whether every side and triangle was found within the tolerance by a proven bound, rather
    /// than by samples or an estimated bound.
    pub fn is_proven(&self) -> bool {
        self.proven
    }

    /// How many of the face's sides are left over the tolerance, as refinement could not split
    /// them.
    pub fn over_tolerance(&self) -> usize {
        self.over_tolerance
    }

    /// An estimated bound on how far the face's facets are from its surface once the faces are
    /// joined, infinite where no chord limit was asked for or sides were left over it.
    pub fn error(&self) -> Error {
        self.error
    }

    /// The same mesh named by the face `face` and the records `to` replaces its edges and vertices
    /// with. No number of the mesh changes. `Unbound` where `to` has no replacement for a record
    /// the mesh names.
    pub(in crate::mesh) fn rebound(
        &self,
        face: FaceKey,
        to: &BoundaryReplacements,
    ) -> Result<Self, AccessError> {
        let mut rebound = Self {
            face,
            ..self.clone()
        };
        let data = Arc::make_mut(&mut rebound.data);
        data.mesh.vertices.iter_mut().try_for_each(|point| {
            point.data = match point.data {
                Corner::Vertex(key) => Corner::Vertex(to.vertex(key)?),
                Corner::Edge(key, index) => Corner::Edge(to.edge(key)?, index),
                other => other,
            };
            Ok::<_, AccessError>(())
        })?;
        data.mesh.edges.iter_mut().try_for_each(|chord| {
            if let Chord::Edge { edge, .. } = &mut chord.data {
                *edge = to.edge(*edge)?;
            }
            Ok::<_, AccessError>(())
        })?;
        data.uses.rebound(to)?;
        data.extras
            .iter_mut()
            .chain(data.touches.iter_mut().flatten())
            .try_for_each(|(edge, _)| {
                *edge = to.edge(*edge)?;
                Ok::<_, AccessError>(())
            })?;
        Ok(rebound)
    }
}

/// Meshes one face of `scope` on its own, from the edges' points in `plans`. A vertex is the
/// point at a pole or an apex within its own tolerance, or `least` where that is larger.
pub fn mesh_face(
    scope: &MeshScope<'_>,
    face: FaceKey,
    plans: &EdgePlans<'_>,
    least: f64,
    tolerance: &Tolerance,
) -> Result<FaceMesh, MeshError> {
    first_mesh(scope, face, plans, least, tolerance).map_err(|failure| failure.error)
}

/// [`mesh_face`], with whether a face that fails has no width.
pub(in crate::mesh) fn first_mesh(
    scope: &MeshScope<'_>,
    face: FaceKey,
    plans: &EdgePlans<'_>,
    least: f64,
    tolerance: &Tolerance,
) -> Result<FaceMesh, Failure> {
    let options = FaceOptions {
        least,
        leave_flat: false,
        blocked: &HashSet::new(),
        given: &[],
    };
    match face_mesh(scope, face, plans, tolerance, &options)? {
        Outcome::Meshed(mesh) => Ok(*mesh),
        Outcome::Flat(_) => Err(Failure {
            error: MeshError::Triangulation {
                face,
                reason: TriangulationError::NoWidth,
            },
            flat: true,
        }),
    }
}

pub(in crate::mesh) struct FaceOptions<'b> {
    /// The least distance within which points are one; vertices and edges use their own where
    /// larger.
    pub least: f64,
    /// Whether a face of no width between two vertices is left without triangles.
    pub leave_flat: bool,
    /// Chords of edges the face may not split, as they bound a face left without triangles.
    pub blocked: &'b HashSet<ChordKey>,
    /// Points of its edges the face takes from the start, by parameter.
    pub given: &'b [(EdgeKey, f64)],
}

pub(in crate::mesh) enum Outcome {
    Meshed(Box<FaceMesh>),
    /// Bounded only by loops through at most two vertices, and left without triangles: the chords
    /// of edges in them, which no other face may then split.
    Flat(Vec<ChordKey>),
}

/// Why a face could not be meshed.
pub(in crate::mesh) struct Failure {
    pub error: MeshError,
    /// Whether the face has no width, and could be left without triangles.
    pub flat: bool,
}

/// Triangulates the face from its boundary and refines it. Where it cannot be started, as when its
/// loops cross, the edges named by [`Retry`] are sampled more finely in this face's view, and it is
/// started again.
pub(in crate::mesh) fn face_mesh(
    scope: &MeshScope<'_>,
    face: FaceKey,
    plans: &EdgePlans<'_>,
    tolerance: &Tolerance,
    options: &FaceOptions<'_>,
) -> Result<Outcome, Failure> {
    let Some(prepared) = scope.surface_face(face) else {
        return Err(Failure {
            error: MeshError::Triangulation {
                face,
                reason: TriangulationError::NoSurface,
            },
            flat: false,
        });
    };
    let edges = prepared
        .loops()
        .flatten()
        .filter_map(|c| match c.kind {
            CoedgeUse::Edge { edge, .. } => Some(edge),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let mut curves = FaceCurves::new(plans);
    for &(edge, t) in options.given {
        curves.include(edge, t);
    }
    let mut failures = 0;
    let mut last: Option<Vec<EdgeKey>> = None;
    let mut unchanged = 0;
    let mut round = 0;
    let mut matched = 0;
    // Whether any try found the face of no width: a later one, with points of its edges in its
    // loops, cannot.
    let mut found_flat = false;
    loop {
        curves.clear_extras();
        let started = start_face(prepared, tolerance, &mut curves, options)?;
        let (asked, error, flat) = match started {
            Ok(Started::Face(state)) => {
                return refine(state, curves, options.least)
                    .map(|mesh| Outcome::Meshed(Box::new(mesh)));
            }
            Ok(Started::Flat(chords)) => return Ok(Outcome::Flat(chords)),
            Err(Retry {
                edges,
                feet,
                touches,
                error,
                flat,
            }) => {
                // Taking points only where the loops cross keeps the face's other chords as they
                // are.
                let added = feet
                    .into_iter()
                    .filter(|&(edge, t)| curves.include(edge, t))
                    .count()
                    + touches
                        .into_iter()
                        .filter(|&pair| curves.touch(pair))
                        .count();
                if added > 0 && matched < MATCH_ROUNDS {
                    matched += 1;
                    found_flat |= flat;
                    continue;
                }
                (edges, error, flat)
            }
        };
        found_flat |= flat;
        failures += 1;
        // A face that keeps failing has all its edges sampled more finely.
        let finer = match failures >= WHOLE_FACE_AFTER || asked.is_empty() {
            true => edges.iter().copied().collect::<Vec<_>>(),
            false => asked
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
        };
        unchanged = match last.as_ref() == Some(&finer) {
            true => unchanged + 1,
            false => 0,
        };
        // Where no edge can be sampled more finely, sampling cannot help the face.
        let refined = finer
            .iter()
            .filter(|&&edge| curves.refine(edge, RETRY_REFINED))
            .count();
        last = Some(finer);
        if round == RETRY_ROUNDS || refined == 0 || unchanged >= RETRY_UNCHANGED {
            return Err(Failure {
                error,
                flat: found_flat,
            });
        }
        round += 1;
    }
}

/// A face that could not be started, but might be once some of its edges are sampled more finely.
struct Retry {
    /// The edges to sample more finely; all of the face's when empty.
    edges: Vec<EdgeKey>,
    /// Points of edges to take before sampling whole edges more finely, by parameter.
    feet: Vec<(EdgeKey, f64)>,
    /// Pairs of points of edges to place at one point, as [`FaceCurves::touches`].
    touches: Vec<[(EdgeKey, f64); 2]>,
    /// The error to report if sampling more finely does not help.
    error: MeshError,
    flat: bool,
}

/// One face triangulated and ready to refine.
struct State<'a> {
    face: FaceKey,
    mesh: Triangulation,
    rule: FaceRule<'a>,
    refiner: Refiner,
    /// The constraint edges along each chord of an edge.
    chords: HashMap<ChordKey, Vec<TriEdge>>,
    /// Constraint edges the mesh refused to split at the edge's middle.
    refused: Vec<TriEdge>,
    poles: Vec<Point3>,
    same_sense: bool,
    flat: bool,
}

enum Started<'a> {
    Face(Box<State<'a>>),
    Flat(Vec<ChordKey>),
}

/// The face triangulated and ready to refine, or why it could not be.
fn start_face<'a>(
    prepared: &'a PreparedFace<'a>,
    tolerance: &Tolerance,
    curves: &mut FaceCurves<'_>,
    options: &FaceOptions<'_>,
) -> Result<Result<Started<'a>, Retry>, Failure> {
    let face = prepared.key;
    let periods = prepared.periods();
    // A pole run turns no further between points than the angle allows, and at most a third of a
    // period.
    let pole_step = match tolerance.angle > 0. {
        true => (tolerance.angle / core::f64::consts::TAU).min(1. / 3.),
        false => 1. / 3.,
    };
    let mut poles = Poles::new(options.least.max(f64::MIN_POSITIVE));
    let mut built =
        face_boundary(prepared, curves, &mut poles, pole_step).map_err(|reason| Failure {
            error: MeshError::Triangulation { face, reason },
            flat: false,
        })?;
    for &[from, to] in &curves.touches {
        let at = place_of(&built.boundaries, from).map(|(b, i)| built.boundaries[b].points[i].0);
        if let (Some(at), Some((b, i))) = (at, place_of(&built.boundaries, to)) {
            let point = &mut built.boundaries[b].points[i].0;
            *point = UVmm(at).nearest_period(UVmm(*point), periods).0;
        }
    }
    let segments = built
        .boundaries
        .iter()
        .map(|b| b.segments.clone())
        .collect::<Vec<_>>();
    let points = built
        .boundaries
        .iter()
        .map(|b| b.points.iter().map(|&(p, _)| p).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let chord_at = |place: Place| match segments.get(place.boundary)?.get(place.index)? {
        Chord::Edge { edge, from, to } => Some((*edge, *from, *to)),
        _ => None,
    };
    let domain = Domain::new(periods.map(|p| match p {
        Some(period) => Axis::Periodic { period },
        None => Axis::Open,
    }));
    // How many vertices each boundary passes, a run at one point (a pole's) counted once.
    let passes = built
        .boundaries
        .iter()
        .map(|b| {
            let ids = b.points.iter().map(|&(_, v)| v).collect::<Vec<_>>();
            let changes = (0..ids.len())
                .filter(|&i| ids[i] != ids[(i + 1) % ids.len()])
                .count();
            ids.iter()
                .all(|v| matches!(v, Corner::Vertex(_)))
                .then_some(changes.max(1))
        })
        .collect::<Vec<_>>();
    // The edges' middles, which in a face of no width are within the chord tolerance of each other.
    let narrow = || {
        let middles = segments
            .iter()
            .flatten()
            .filter_map(|c| match *c {
                Chord::Edge { edge, from, to } => curves.plans().point(edge, (from + to) / 2.),
                _ => None,
            })
            .collect::<Vec<_>>();
        middles
            .iter()
            .all(|a| middles.iter().all(|b| (a - b).length() <= tolerance.chord))
    };
    let flat =
        passes.iter().all(|&p| p.is_some_and(|p| p <= 2)) && passes.contains(&Some(2)) && narrow();
    if flat && options.leave_flat {
        return Ok(Ok(Started::Flat(
            segments
                .iter()
                .flatten()
                .filter_map(|c| match *c {
                    Chord::Edge { edge, from, to } => Some(chord_key(edge, from, to)),
                    _ => None,
                })
                .collect(),
        )));
    }
    let retry = |edges, feet, touches, error| {
        Ok(Err(Retry {
            edges,
            feet,
            touches,
            error,
            flat,
        }))
    };
    match TriMesh::from_boundaries(domain, built.boundaries) {
        Ok(mut mesh) => {
            let mut rule = FaceRule {
                face: prepared,
                sag: Sag::new(prepared.surface, *tolerance),
                uses: built.uses,
                periods,
                blocked: options.blocked.clone(),
            };
            let refiner = Refiner::new(&mut mesh, &mut rule, MAX_VERTICES);
            let chords = chord_index(&mesh);
            Ok(Ok(Started::Face(Box::new(State {
                face,
                mesh,
                rule,
                refiner,
                chords,
                refused: Vec::new(),
                poles: poles.made,
                same_sense: prepared.same_sense,
                flat,
            }))))
        }
        Err(StartError::Crossings(pairs)) => {
            // Each crossing chord takes the feet on its edge of the other boundary's points from
            // the other chord outwards, while they have one: between two points with their feet on
            // the other curve, the chords of two curves nearer each other than their chords stray
            // do not cross. A foot all but at its point, where the curves touch, is one point with
            // it.
            let plans = curves.plans();
            let point = |(edge, t): (EdgeKey, f64)| plans.point(edge, t);
            // Point `j` of boundary `b`, and the edge and parameter it is, where a chord of an
            // edge starts or ends there.
            let at = |b: usize, j: usize| {
                let (row, chords) = (points.get(b)?, segments.get(b)?);
                let n = chords.len();
                let id = match (chords.get(j)?, chords.get((j + n - 1) % n)?) {
                    (&Chord::Edge { edge, from, .. }, _) => Some((edge, from)),
                    (_, &Chord::Edge { edge, to, .. }) => Some((edge, to)),
                    _ => None,
                };
                Some((id, *row.get(j)?))
            };
            let mut found = Vec::new();
            for (on, of) in pairs.iter().flat_map(|&(a, b)| [(a, b), (b, a)]) {
                let (Some((edge, from, to)), Some(n)) =
                    (chord_at(on), points.get(of.boundary).map(Vec::len))
                else {
                    continue;
                };
                let length = point((edge, to))
                    .zip(point((edge, from)))
                    .map_or(0., |(a, b)| (a - b).length());
                let merges = options.least.max(plans.tolerance(edge));
                // Backwards from the other chord's start, and forwards from its end.
                for (first, step) in [(of.index, n - 1), ((of.index + 1) % n, 1)] {
                    let mut j = first;
                    for _ in 0..n {
                        let Some((id, q)) = at(of.boundary, j) else {
                            break;
                        };
                        let within = id.map_or(0., |id| {
                            (TOUCH * length).min(merges.max(plans.tolerance(id.0)))
                        });
                        let Some(t) = foot(prepared, &built.uses, edge, (from, to), q) else {
                            // A point at an end of the chord, which has no foot strictly inside
                            // it, is one point with that end.
                            let end = [from, to].into_iter().find(|&end| {
                                id.and_then(|id| Some((point((edge, end))? - point(id)?).length()))
                                    .is_some_and(|gap| gap <= within)
                            });
                            if let (Some(end), Some(id)) = (end, id) {
                                found.push(((edge, end), Some(id)));
                            }
                            break;
                        };
                        // A foot all but at an end of the chord is that end, the point already
                        // there, as where two loops touch at a point both are sampled at.
                        let apart = |a: f64, b: f64| {
                            point((edge, a))
                                .zip(point((edge, b)))
                                .map_or(f64::INFINITY, |(p, q)| (p - q).length())
                        };
                        let t = [from, to]
                            .into_iter()
                            .find(|&end| apart(end, t) <= within)
                            .unwrap_or(t);
                        let gap = id
                            .and_then(|id| Some((point((edge, t))? - point(id)?).length()))
                            .unwrap_or(f64::INFINITY);
                        found.push(((edge, t), id.filter(|_| gap <= within)));
                        j = (j + step) % n;
                    }
                }
            }
            let touches = found
                .iter()
                .filter_map(|&(foot, at)| Some([foot, at?]))
                .collect();
            let feet = found.into_iter().map(|(foot, _)| foot).collect();
            let (a, b) = pairs[0];
            // Only the edge of the longer chord: sampling both more finely keeps their chords in
            // proportion, which leaves two edges meeting tangent at a vertex crossing.
            let length = |&(edge, from, to): &(EdgeKey, f64, f64)| {
                point((edge, to))
                    .zip(point((edge, from)))
                    .map_or(0., |(a, b)| (a - b).length())
            };
            let longer = [a, b]
                .into_iter()
                .filter_map(chord_at)
                .max_by(|x, y| length(x).total_cmp(&length(y)));
            retry(
                longer.map(|(edge, ..)| edge).into_iter().collect(),
                feet,
                touches,
                MeshError::SelfIntersectingBoundary { face },
            )
        }
        Err(StartError::TooFewPoints(boundary)) => retry(
            (0..segments[boundary].len())
                .filter_map(|index| chord_at(Place { boundary, index }))
                .map(|(edge, ..)| edge)
                .collect(),
            Vec::new(),
            Vec::new(),
            MeshError::SelfIntersectingBoundary { face },
        ),
        // A chord far from its edge in parameters can leave the boundary too coarse to start
        // from.
        Err(
            error @ (StartError::Ear(_)
            | StartError::NoBridge
            | StartError::NoOuter
            | StartError::Unplaced(_)
            | StartError::Overlap { .. }),
        ) => retry(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            MeshError::Triangulation {
                face,
                reason: TriangulationError::Start(error),
            },
        ),
        Err(error) => Err(Failure {
            error: MeshError::Triangulation {
                face,
                reason: TriangulationError::Start(error),
            },
            flat,
        }),
    }
}

/// The boundary and index of the point at parameter `t` of `edge`, where a chord of the edge
/// starts or ends there.
fn place_of<V>(
    boundaries: &[Boundary<V, Chord>],
    (edge, t): (EdgeKey, f64),
) -> Option<(usize, usize)> {
    boundaries.iter().enumerate().find_map(|(b, boundary)| {
        let n = boundary.segments.len();
        let ends_at = |i: usize, end: usize| match boundary.segments[i] {
            Chord::Edge { edge: e, from, to } => e == edge && [from, to][end] == t,
            _ => false,
        };
        (0..n)
            .find(|&i| ends_at(i, 0) || ends_at((i + n - 1) % n, 1))
            .map(|i| (b, i))
    })
}

/// The parameter strictly inside `from..to` of `edge` where the edge, in the face's parameters, is
/// nearest `q` along its normal, if there is one.
fn foot(
    face: &PreparedFace<'_>,
    uses: &EdgeUses,
    edge: EdgeKey,
    (from, to): (f64, f64),
    q: Point2,
) -> Option<f64> {
    let (lo, hi) = (from.min(to), from.max(to));
    let at = |t: f64| uses.uv(face, edge, t, q);
    let step = (hi - lo) * TANGENT_STEP;
    // Below zero before the foot and above it after.
    let along = |t: f64| {
        let tangent = at((t + step).min(hi))? - at((t - step).max(lo))?;
        Some((at(t)? - q).dot(tangent))
    };
    if !(along(lo)? < 0. && along(hi)? > 0.) {
        return None;
    }
    let (mut a, mut b) = (lo, hi);
    for _ in 0..FOOT_STEPS {
        let m = (a + b) / 2.;
        if m <= a || m >= b {
            break;
        }
        match along(m)? < 0. {
            true => a = m,
            false => b = m,
        }
    }
    let t = (a + b) / 2.;
    let near = SHORTEST_SPLIT * (hi - lo);
    (t - lo > near && hi - t > near).then_some(t)
}

/// Whether a triangle round a corner of the triangle beside boundary side `e` has a side along a
/// pole.
fn beside_a_pole(mesh: &Triangulation, e: TriEdge) -> bool {
    let (t, _) = mesh.edge_triangles(e);
    mesh.triangle(t).into_iter().any(|v| {
        mesh.triangles_around(v)
            .into_iter()
            .flat_map(|t| mesh.triangle_edges(t))
            .any(|s| matches!(mesh.edge(s), Chord::Pole))
    })
}

pub(in crate::mesh) fn chord_index(mesh: &Triangulation) -> HashMap<ChordKey, Vec<TriEdge>> {
    mesh.edge_ids()
        .filter_map(|e| match *mesh.edge(e) {
            Chord::Edge { edge, from, to } => Some((chord_key(edge, from, to), e)),
            _ => None,
        })
        .fold(HashMap::new(), |mut map, (key, e)| {
            map.entry(key).or_insert_with(Vec::new).push(e);
            map
        })
}

/// Refines the face until it needs no more, splitting a chord of an edge it asks for at the
/// chord's middle, as an extra point.
fn refine(
    mut state: Box<State<'_>>,
    mut curves: FaceCurves<'_>,
    least: f64,
) -> Result<FaceMesh, Failure> {
    // Chords tried by triangulating again, once each.
    let mut refanned = HashSet::new();
    loop {
        let State {
            mesh,
            rule,
            refiner,
            ..
        } = &mut *state;
        match refiner.run(mesh, rule) {
            Step::Done => {
                // Last, each blocked chord whose facets still stray over the tolerance takes its
                // point by triangulating the triangles beside it again, where it can. A chord only
                // leaving its triangle is left: in a thin face, the triangles found again can reach
                // the face's other side.
                let side =
                    |state: &State<'_>, key: ChordKey| state.chords.get(&key)?.first().copied();
                let blocked = state
                    .rule
                    .blocked
                    .iter()
                    .filter(|key| !refanned.contains(*key))
                    .copied()
                    .collect::<Vec<_>>();
                let over = blocked
                    .into_iter()
                    .filter(|key| {
                        side(&state, *key)
                            .is_some_and(|te| state.rule.sag.priority(&state.mesh, te).is_some())
                    })
                    .collect::<Vec<_>>();
                if over.is_empty() {
                    break;
                }
                for key in over {
                    refanned.insert(key);
                    state.rule.blocked.remove(&key);
                    if let Some(te) = side(&state, key) {
                        split_chord(&mut state, te, &mut curves, true);
                    }
                }
            }
            Step::Limit => {
                return Err(Failure {
                    error: MeshError::VertexLimit {
                        face: state.face,
                        limit: MAX_VERTICES,
                    },
                    flat: state.flat,
                });
            }
            Step::Stalled => {
                return Err(Failure {
                    error: MeshError::Stalled { face: state.face },
                    flat: state.flat,
                });
            }
            Step::SplitConstraint(e) => split_chord(&mut state, e, &mut curves, false),
        }
    }
    let State {
        face,
        mesh,
        mut rule,
        refiner,
        chords,
        refused,
        poles,
        same_sense,
        flat,
    } = *state;
    // Sides the refinement could not split, as their splits were refused or their chords blocked:
    // every other side's split was asked for and made, or it is within the tolerance.
    let mut unsplit = refiner
        .refused
        .into_iter()
        .chain(refused)
        .chain(
            rule.blocked
                .iter()
                .filter_map(|key| chords.get(key))
                .flatten()
                .copied(),
        )
        .collect::<Vec<_>>();
    unsplit.sort();
    unsplit.dedup();
    let over_tolerance = unsplit
        .into_iter()
        .filter(|&e| !matches!(mesh.edge(e), Chord::Pole) && rule.sag.priority(&mesh, e).is_some())
        .count();
    let proven = rule.sag.proven.get();
    // A chord limit of zero, or none, is not applied, so it bounds nothing.
    let limit = rule.sag.tolerance.chord;
    let chord = match over_tolerance == 0 && limit > 0. {
        true => Error::new(limit, proven),
        false => Error::estimated(f64::INFINITY),
    };
    let gap = boundary_gap(&mut rule, &mesh, &curves, &poles);
    // Merged extra points are within the larger of the edge's tolerance and `least` of the first
    // in their group, points that touch within the larger of their edges' tolerances and `least`,
    // and merged pole points within `least` of the first.
    let merged = curves
        .extras
        .iter()
        .chain(curves.touches.iter().flatten())
        .map(|&(edge, _)| curves.plans().tolerance(edge).max(least))
        .chain((!poles.is_empty()).then_some(least))
        .fold(0., f64::max);
    Ok(FaceMesh {
        face,
        data: Arc::new(FaceMeshData {
            mesh,
            uses: rule.uses,
            extras: curves.extras,
            touches: curves.touches,
            poles,
        }),
        same_sense,
        flat,
        over_tolerance,
        proven,
        error: chord + Error::estimated(gap) + Error::proven(merged),
    })
}

/// The most a point of the face's boundary is from its surface at the point's parameters, as the
/// point of the mesh it becomes: the body's vertex, a point on the edge's curve, or a pole point.
fn boundary_gap(
    rule: &mut FaceRule<'_>,
    mesh: &Triangulation,
    curves: &FaceCurves<'_>,
    poles: &[Point3],
) -> f64 {
    let plans = curves.plans();
    let on_edge = |edge: EdgeKey, t: f64| plans.point(edge, t);
    mesh.vertex_ids()
        .filter_map(|v| {
            let at = match *mesh.vertex(v) {
                Corner::Own => return None,
                Corner::Vertex(key) => plans
                    .vertices()
                    .iter()
                    .find(|&&(k, ..)| k == key)
                    .map(|&(_, p, _)| p),
                Corner::Edge(edge, k) => plans
                    .params(edge)
                    .get(k as usize)
                    .and_then(|&t| on_edge(edge, t)),
                Corner::Extra(k) => curves
                    .extras
                    .get(k as usize)
                    .and_then(|&(edge, t)| on_edge(edge, t)),
                Corner::Pole(k) => poles.get(k as usize).copied(),
            };
            Some((v, at))
        })
        .map(|(v, at)| at.map_or(f64::INFINITY, |p| (rule.sag.point(mesh, v) - p).length()))
        .fold(0., f64::max)
}

/// Splits the chord of an edge along the face's edge `e` at its middle, as one of the face's extra
/// points, in each place the face runs along the chord; with `refan`, by triangulating again where
/// a split would fold a triangle. Where it cannot, the face does not ask about the chord again.
fn split_chord(state: &mut State<'_>, e: TriEdge, curves: &mut FaceCurves<'_>, refan: bool) {
    let Chord::Edge { edge, from, to } = *state.mesh.edge(e) else {
        return;
    };
    let key = chord_key(edge, from, to);
    let t = (from + to) / 2.;
    let span = curves.params(edge).last().copied().unwrap_or(t)
        - curves.params(edge).first().copied().unwrap_or(t);
    let targets = state
        .chords
        .get(&key)
        .into_iter()
        .flatten()
        .map(|&te| {
            let [pa, pb] = state.mesh.edge_points(te);
            let middle = (pa + pb) / 2.;
            let uv = state.rule.uses.uv(state.rule.face, edge, t, middle)?;
            // With `refan`, a chord on the face's boundary can take a point beyond its triangle, by
            // triangulating the triangles beside it again, away from a pole, whose points are one
            // in space.
            let refans = refan && state.mesh.is_boundary(te) && !beside_a_pole(&state.mesh, te);
            (state.mesh.can_split_edge(te, uv).is_ok() || refans).then_some((te, uv))
        })
        .collect::<Option<Vec<_>>>();
    let short = (to - from).abs() <= SHORTEST_SPLIT * span.abs();
    let Some(targets) = targets.filter(|t| !t.is_empty() && !short) else {
        state.rule.blocked.insert(key);
        return;
    };
    let extras = curves.extras.len();
    let corner = curves.corner_at(edge, t);
    let mut taken = false;
    for (te, uv) in targets {
        let Chord::Edge { from: a, to: b, .. } = *state.mesh.edge(te) else {
            continue;
        };
        let inserted = match refan {
            true => state.mesh.insert_on_boundary(te, uv, corner),
            false => state.mesh.split_edge(te, uv, corner),
        };
        let Ok(split) = inserted else {
            state.refused.push(te);
            continue;
        };
        taken = true;
        let [first, second] = split.halves;
        *state.mesh.edge_mut(first) = Chord::Edge {
            edge,
            from: a,
            to: t,
        };
        *state.mesh.edge_mut(second) = Chord::Edge {
            edge,
            from: t,
            to: b,
        };
        if let Some(list) = state.chords.get_mut(&key) {
            list.retain(|&x| x != te);
        }
        state
            .chords
            .entry(chord_key(edge, a, t))
            .or_default()
            .push(first);
        state
            .chords
            .entry(chord_key(edge, t, b))
            .or_default()
            .push(second);
        state
            .refiner
            .after_split(&mut state.mesh, &mut state.rule, &split);
    }
    // A point no chord took is no point of the face: were it kept as one, stitching would give it
    // to the faces beside it and not to this one, which leaves a gap along the edge.
    if !taken {
        curves.forget_extras_from(extras);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Entity;
    use crate::mesh::test_parts::LEAST;
    use crate::mesh::test_parts::TOLERANCE;
    use crate::mesh::test_parts::capped_cylinder;

    #[test]
    fn sides_whose_chords_cannot_be_split_are_left_over_the_tolerance() {
        // The side may not split the circles' three chords.
        let body = capped_cylinder(2., 3.);
        let plans = body.plans(Some(3), &TOLERANCE);
        let scope = body.scope();
        let side = scope.face(body.faces[0]).expect("the side is read");
        let built = face_boundary(
            side,
            &mut FaceCurves::new(&plans),
            &mut Poles::new(LEAST),
            1. / 3.,
        )
        .expect("the side's boundary is made");
        let blocked = built
            .boundaries
            .iter()
            .flat_map(|b| &b.segments)
            .filter_map(|c| match *c {
                Chord::Edge { edge, from, to } => Some(chord_key(edge, from, to)),
                _ => None,
            })
            .collect::<HashSet<_>>();
        assert_eq!(blocked.len(), 6);
        let options = FaceOptions {
            least: LEAST,
            leave_flat: false,
            blocked: &blocked,
            given: &[],
        };
        let Ok(Outcome::Meshed(meshed)) =
            face_mesh(&scope, body.faces[0], &plans, &TOLERANCE, &options)
        else {
            panic!("the side meshes");
        };
        // The circles' chords stray half the radius from the side, and splits of the sides beside
        // them are refused, as they would fold a triangle or put a point on a corner: a count of
        // every side of the mesh over the tolerance, the chords among them, gives this.
        const OVER: usize = 79;
        assert_eq!(
            (meshed.over_tolerance(), meshed.error()),
            (OVER, Error::estimated(f64::INFINITY))
        );
    }

    /// Every record `mesh` names, in the order of its corners, chords, edge uses, extra points and
    /// touching points.
    fn records(mesh: &FaceMesh) -> [Vec<Entity>; 5] {
        let data = &mesh.data;
        [
            data.mesh
                .vertices
                .iter()
                .filter_map(|point| match point.data {
                    Corner::Vertex(key) => Some(Entity::Vertex(key)),
                    Corner::Edge(key, _) => Some(Entity::Edge(key)),
                    _ => None,
                })
                .collect(),
            data.mesh
                .edges
                .iter()
                .filter_map(|chord| match chord.data {
                    Chord::Edge { edge, .. } => Some(Entity::Edge(edge)),
                    _ => None,
                })
                .collect(),
            data.uses.edges().map(Entity::Edge).collect(),
            data.extras.iter().map(|&(e, _)| Entity::Edge(e)).collect(),
            data.touches
                .iter()
                .flatten()
                .map(|&(e, _)| Entity::Edge(e))
                .collect(),
        ]
    }

    #[test]
    fn a_rebound_mesh_names_the_replacement_records_and_keeps_every_number() {
        let body = capped_cylinder(2., 3.);
        let plans = body.plans(None, &TOLERANCE);
        let scope = body.scope();
        let side = body.faces[0];
        let mut mesh = mesh_face(&scope, side, &plans, LEAST, &TOLERANCE).expect("the side meshes");
        let [bottom, top] = [body.edges[0], body.edges[1]];
        let data = Arc::make_mut(&mut mesh.data);
        data.extras = vec![(bottom, 0.5)];
        data.touches = vec![[(bottom, 1.5), (top, 2.5)]];
        let old = body
            .part
            .face(side)
            .expect("the part has the side")
            .loops()
            .iter()
            .flatten()
            .map(|coedge| (coedge.edge.key, coedge.edge.ends()))
            .collect::<Vec<_>>();
        // Each record replaced by one the part does not have.
        let new = old
            .iter()
            .enumerate()
            .map(|(i, &(_, ends))| {
                let slot = 100 + i as u32;
                (
                    EdgeKey::from_parts(slot, 1).expect("a nonzero edge key"),
                    ends.map(|_| VertexKey::from_parts(slot, 1).expect("a nonzero vertex key")),
                )
            })
            .collect::<Vec<_>>();
        let to = BoundaryReplacements::between(&old, &new).expect("the boundaries pair");
        let renamed = FaceKey::from_parts(100, 1).expect("a nonzero face key");

        let rebound = mesh
            .rebound(renamed, &to)
            .expect("the mesh names only its boundary");
        let before = records(&mesh);
        assert!(before.iter().all(|records| !records.is_empty()));
        let replaced = before.map(|records| {
            records
                .into_iter()
                .map(|record| match record {
                    Entity::Edge(e) => to.edge(e).map(Entity::Edge),
                    Entity::Vertex(v) => to.vertex(v).map(Entity::Vertex),
                    other => Ok(other),
                })
                .collect::<Result<Vec<_>, _>>()
                .expect("every record has a replacement")
        });
        assert_eq!((rebound.face(), records(&rebound)), (renamed, replaced));
        let back = BoundaryReplacements::between(&new, &old).expect("the boundaries pair");
        let restored = rebound
            .rebound(side, &back)
            .expect("the mesh names only the new boundary");
        assert_eq!(format!("{restored:?}"), format!("{mesh:?}"));
    }

    #[test]
    fn a_mesh_holding_a_vertex_outside_its_boundary_is_not_rebound() {
        let body = capped_cylinder(2., 3.);
        let plans = body.plans(None, &TOLERANCE);
        let scope = body.scope();
        let side = body.faces[0];
        let mut mesh = mesh_face(&scope, side, &plans, LEAST, &TOLERANCE).expect("the side meshes");
        let boundary = body
            .part
            .face(side)
            .expect("the part has the side")
            .loops()
            .iter()
            .flatten()
            .map(|coedge| (coedge.edge.key, coedge.edge.ends()))
            .collect::<Vec<_>>();
        let to = BoundaryReplacements::between(&boundary, &boundary).expect("the boundaries pair");
        // A point that took a vertex of another face, as a pole or an apex can.
        let outside = VertexKey::from_parts(100, 1).expect("a nonzero vertex key");
        let data = Arc::make_mut(&mut mesh.data);
        data.mesh
            .vertices
            .first_mut()
            .expect("the side has points")
            .data = Corner::Vertex(outside);
        assert_eq!(
            mesh.rebound(side, &to).map(|_| ()),
            Err(AccessError::Unbound(Entity::Vertex(outside)))
        );
    }
}
