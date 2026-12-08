/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The joined mesh (level 3c): the face meshes joined, with every extra edge point
//! shared.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::Corner;
use super::DroppedTriangle;
use super::Meshed;
use super::NotJoined;
use super::PartialStitching;
use super::Plans;
use super::PointOrigin;
use super::Provenance;
use super::ProvenanceStitching;
use super::SourceError;
use super::Stitched;
use super::boundary::Chord;
use super::face::FaceRule;
use super::face::Triangulation;
use crate::mesh::CurveMap;
use crate::mesh::EdgeId as TriEdge;
use crate::mesh::EdgeSource;
use crate::mesh::EditError;
use crate::mesh::FaceSource;
use crate::mesh::Mesh;
use crate::mesh::MeshError;
use crate::mesh::MeshSource;
use crate::mesh::Sag;
use crate::mesh::SourceCoedge;
use crate::mesh::SurfaceMap;
use crate::mesh::Tolerance;
use crate::mesh::Triangle;
use crate::mesh::TriangulationError;
use crate::mesh::VertexId;
use crate::mesh::distance_to_segment;
use crate::mesh::refine::flip_until_stable;
use crate::mesh::unfold;

/// How many flips the stitching may make in a face for each point it inserts.
const FLIPS_PER_POINT: usize = 64;

/// How many times the flips after the stitching flip one edge.
const FLIPS_PER_EDGE: u32 = 4;

/// Joins the face meshes of `source` into one mesh in which faces meeting along an edge share every
/// point along it. Each edge's extra points from all its faces are merged when they are within the
/// edge's own tolerance, or `least` where that is larger, of each other in space; faces' points at
/// a pole that is no vertex merge within `least`. Each face then takes the merged points its
/// neighbours added: it splits the chords they lie on, or triangulates again the triangles beside a
/// chord where a split would fold one, and flips inside itself only. Only a face that takes a point
/// is copied. Triangulated faces are passed through, their triangles split at the edge points along
/// their sides. A face that cannot take a point is an error naming the face, the edge and why.
pub fn stitch<S: MeshSource>(
    source: &S,
    plans: &Plans<S>,
    faces: Vec<Cow<'_, Meshed<S>>>,
    least: f64,
    tolerance: &Tolerance,
) -> Result<Mesh<S::Face>, SourceError<S>> {
    joined::<S>(stitch_partial(
        source, plans, faces, least, tolerance, false,
    )?)
    .map(|(mesh, _)| mesh)
}

/// [`stitch`], with where each point of the mesh and each triangle's corners came from.
pub fn stitch_with_provenance<S: MeshSource>(
    source: &S,
    plans: &Plans<S>,
    faces: Vec<Cow<'_, Meshed<S>>>,
    least: f64,
    tolerance: &Tolerance,
) -> ProvenanceStitching<S> {
    joined::<S>(stitch_partial(
        source, plans, faces, least, tolerance, true,
    )?)
}

fn joined<S: MeshSource>((mesh, provenance, not_joined): Stitched<S>) -> ProvenanceStitching<S> {
    match not_joined.into_iter().next() {
        Some(n) => Err(n.error()),
        None => Ok((mesh, provenance)),
    }
}

/// [`stitch`] that leaves each point a face cannot take out of that face, so the face keeps the
/// chord across it, and lists them instead of failing. Its mesh is [`stitch`]'s wherever that
/// succeeds. It works out the [`Provenance`] only when `track` is true.
pub fn stitch_partial<S: MeshSource>(
    source: &S,
    plans: &Plans<S>,
    mut faces: Vec<Cow<'_, Meshed<S>>>,
    least: f64,
    tolerance: &Tolerance,
    track: bool,
) -> PartialStitching<S> {
    let mut points = Points::new(track);
    let mut ids = Ids {
        vertices: plans
            .vertices()
            .iter()
            .map(|&(v, p, _)| (v, points.push(p, PointOrigin::Vertex(v))))
            .collect(),
        edges: HashMap::new(),
        extras: HashMap::new(),
        poles: HashMap::new(),
    };
    for (edge, params, ends) in plans.edges() {
        let Some(EdgeSource { curve, .. }) = source.edge(edge) else {
            continue;
        };
        let last = params.len().saturating_sub(1);
        let along = params
            .iter()
            .enumerate()
            .map(|(k, &t)| {
                let end = match k {
                    0 => ids.vertices.get(&ends[0]),
                    k if k == last => ids.vertices.get(&ends[1]),
                    _ => None,
                };
                end.copied()
                    .unwrap_or_else(|| points.push(curve.point(t), PointOrigin::Edge { edge, t }))
            })
            .collect();
        ids.edges.insert(edge, along);
    }

    // Each edge's extra points from every face, merged.
    let mut by_edge: BTreeMap<S::Edge, Vec<(f64, usize, u32)>> = BTreeMap::new();
    for (f, face) in faces.iter().enumerate() {
        for (k, &(edge, t)) in face.data.extras.iter().enumerate() {
            by_edge.entry(edge).or_default().push((t, f, k as u32));
        }
    }
    let mut shared: BTreeMap<S::Edge, Vec<Shared>> = BTreeMap::new();
    for (edge, mut extra) in by_edge {
        extra.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let Some(EdgeSource { curve, .. }) = source.edge(edge) else {
            continue;
        };
        let located = extra
            .iter()
            .map(|&(t, ..)| (t, curve.point(t)))
            .collect::<Vec<_>>();
        let within = least.max(plans.tolerance(edge));
        let groups = merge(&located, plans.params(edge), within);
        let list = shared.entry(edge).or_default();
        for (i, &(t, f, k)) in extra.iter().enumerate() {
            if groups[i] == i {
                list.push(Shared {
                    t,
                    id: points.push(located[i].1, PointOrigin::Edge { edge, t }),
                    faces: Vec::new(),
                });
            }
            if let Some(group) = list.last_mut() {
                group.faces.push(f);
                ids.extras.insert((f, k), group.id);
            }
        }
    }

    // Points at poles that are not vertices, shared by faces meeting there.
    let mut poles: Vec<(Point3, u32)> = Vec::new();
    for (f, face) in faces.iter().enumerate() {
        for (k, &p) in face.data.poles.iter().enumerate() {
            let id = match poles.iter().find(|(q, _)| (q - p).length() <= least) {
                Some(&(_, id)) => id,
                None => {
                    let id = points.push(p, PointOrigin::Pole);
                    poles.push((p, id));
                    id
                }
            };
            ids.poles.insert((f, k as u32), id);
        }
    }

    join_touches::<S>(plans, &faces, &mut ids, &mut shared);

    let not_joined = faces
        .iter_mut()
        .enumerate()
        .flat_map(|(f, face)| insert_shared(source, f, face, &shared, &mut ids, tolerance))
        .collect::<Vec<_>>();
    separate_shared_sides::<S>(&mut faces, &ids);
    unfold_faces(source, &mut faces, &ids, &points.positions);
    // A point not joined is named before an error assembling the faces.
    let (mesh, provenance) = assemble(source, plans, &faces, &ids, &shared, points, track)
        .map_err(|error| match not_joined.first() {
            Some(&n) => n.error(),
            None => error,
        })?;
    Ok((mesh, provenance, not_joined))
}

/// Makes each pair of points a face found touching one point of the mesh, the first of the pair.
fn join_touches<S: MeshSource>(
    plans: &Plans<S>,
    faces: &[Cow<'_, Meshed<S>>],
    ids: &mut Ids<S::Vertex, S::Edge>,
    shared: &mut BTreeMap<S::Edge, Vec<Shared>>,
) {
    let mut to: HashMap<u32, u32> = HashMap::new();
    let root = |to: &HashMap<u32, u32>, mut id: u32| {
        while let Some(&next) = to.get(&id) {
            id = next;
        }
        id
    };
    for (f, face) in faces.iter().enumerate() {
        let id_of = |(edge, t): (S::Edge, f64)| match plans
            .params(edge)
            .binary_search_by(|s| s.total_cmp(&t))
        {
            Ok(k) => ids.edges.get(&edge)?.get(k).copied(),
            Err(_) => {
                let k = face.data.extras.iter().position(|&x| x == (edge, t))?;
                ids.extras.get(&(f, k as u32)).copied()
            }
        };
        for &[a, b] in &face.data.touches {
            if let (Some(a), Some(b)) = (id_of(a), id_of(b)) {
                let (a, b) = (root(&to, a), root(&to, b));
                if a != b {
                    to.insert(b, a);
                }
            }
        }
    }
    if to.is_empty() {
        return;
    }
    let ids_in = ids
        .vertices
        .values_mut()
        .chain(ids.edges.values_mut().flatten())
        .chain(ids.extras.values_mut())
        .chain(ids.poles.values_mut())
        .chain(shared.values_mut().flatten().map(|s| &mut s.id));
    for id in ids_in {
        *id = root(&to, *id);
    }
}

struct Points<V, E, F> {
    positions: Vec<Point3>,
    origins: Vec<PointOrigin<V, E, F>>,
    track: bool,
}

impl<V, E, F> Points<V, E, F> {
    fn new(track: bool) -> Self {
        Self {
            positions: Vec::new(),
            origins: Vec::new(),
            track,
        }
    }

    fn push(&mut self, p: Point3, origin: PointOrigin<V, E, F>) -> u32 {
        self.positions.push(p);
        if self.track {
            self.origins.push(origin);
        }
        self.positions.len() as u32 - 1
    }
}

/// An edge's extra point after merging: its parameter, its point of the mesh, and the faces that
/// added it.
struct Shared {
    t: f64,
    id: u32,
    faces: Vec<usize>,
}

/// The point of the mesh each face's points are.
struct Ids<V, E> {
    vertices: HashMap<V, u32>,
    edges: HashMap<E, Vec<u32>>,
    /// By face and extra point.
    extras: HashMap<(usize, u32), u32>,
    /// By face and pole point.
    poles: HashMap<(usize, u32), u32>,
}

impl<V: Copy + Eq + core::hash::Hash, E: Copy + Eq + core::hash::Hash> Ids<V, E> {
    /// The point of the mesh that face `f`'s point `corner` is; `None` for the face's own points.
    fn of(&self, f: usize, corner: Corner<V, E>) -> Option<u32> {
        match corner {
            Corner::Own => None,
            Corner::Vertex(v) => self.vertices.get(&v).copied(),
            Corner::Edge(e, k) => self.edges.get(&e)?.get(k as usize).copied(),
            Corner::Extra(k) => self.extras.get(&(f, k)).copied(),
            Corner::Pole(k) => self.poles.get(&(f, k)).copied(),
        }
    }
}

/// Groups an edge's extra points, sorted by parameter: a point joins the group before it where it
/// is within `tolerance` in space of the group's first point and no planned point lies between
/// them. Returns, for each point, the index of its group's first point.
pub(in crate::mesh) fn merge(
    points: &[(f64, Point3)],
    planned: &[f64],
    tolerance: f64,
) -> Vec<usize> {
    let mut groups = Vec::with_capacity(points.len());
    for (i, &(t, p)) in points.iter().enumerate() {
        let joins = groups.last().copied().filter(|&first: &usize| {
            let (t0, p0) = points[first];
            let next = planned.partition_point(|&s| s <= t0);
            let between = planned.get(next).is_some_and(|&s| s < t);
            (p - p0).length() <= tolerance && !between
        });
        groups.push(joins.unwrap_or(i));
    }
    groups
}

/// Inserts into face `f` the merged extra points on its edges that other faces added, each on the
/// chord it lies on by [`crate::mesh::TriMesh::insert_on_boundary`], then flips edges inside the
/// face until its rule keeps them. Returns the points it could not insert, which it leaves out.
fn insert_shared<S: MeshSource>(
    source: &S,
    f: usize,
    face: &mut Cow<'_, Meshed<S>>,
    shared: &BTreeMap<S::Edge, Vec<Shared>>,
    ids: &mut Ids<S::Vertex, S::Edge>,
    tolerance: &Tolerance,
) -> Vec<NotJoined<S::Face, S::Edge>> {
    let FaceSource::Surface { surface, .. } = source.face(face.face) else {
        return Vec::new();
    };
    let takes = face
        .data
        .mesh
        .edge_ids()
        .any(|e| match *face.data.mesh.edge(e) {
            Chord::Edge { edge, from, to } => shared.get(&edge).is_some_and(|list| {
                let (lo, hi) = (from.min(to), from.max(to));
                list.iter()
                    .any(|s| s.t > lo && s.t < hi && !s.faces.contains(&f))
            }),
            _ => false,
        });
    if !takes {
        return Vec::new();
    }
    let key = face.face;
    let data = Arc::make_mut(&mut face.to_mut().data);
    let periods = surface.periods();
    let chords = data
        .mesh
        .edge_ids()
        .filter_map(|e| match *data.mesh.edge(e) {
            Chord::Edge { edge, from, to } => Some((e, edge, from, to)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut seeds = Vec::new();
    let mut not_joined = Vec::new();
    for (te, edge, from, to) in chords {
        let Some(list) = shared.get(&edge) else {
            continue;
        };
        let (lo, hi) = (from.min(to), from.max(to));
        let mut missing = list
            .iter()
            .filter(|s| s.t > lo && s.t < hi && !s.faces.contains(&f))
            .collect::<Vec<_>>();
        if to < from {
            missing.reverse();
        }
        let (mut current, mut start) = (te, from);
        for s in missing {
            let [pa, pb] = data.mesh.edge_points(current);
            let middle = (pa + pb) / 2.;
            let k = data.extras.len() as u32;
            let inserted = data
                .uses
                .uv(source, key, edge, s.t, middle, periods)
                .ok_or("the point has no place in the face's parameters")
                .and_then(|uv| {
                    data.mesh
                        .insert_on_boundary(current, uv, Corner::Extra(k))
                        .map_err(|error| match error {
                            EditError::Blocked(_) => {
                                "the point cannot be joined to the chord's ends inside the face"
                            }
                            _ => "splitting the chord there would fold a triangle",
                        })
                });
            // The face keeps the chord across a point it cannot take.
            let split = match inserted {
                Ok(split) => split,
                Err(reason) => {
                    not_joined.push(NotJoined {
                        face: key,
                        edge,
                        t: s.t,
                        reason,
                    });
                    continue;
                }
            };
            data.extras.push((edge, s.t));
            ids.extras.insert((f, k), s.id);
            let [first, second] = split.halves;
            *data.mesh.edge_mut(first) = Chord::Edge {
                edge,
                from: start,
                to: s.t,
            };
            *data.mesh.edge_mut(second) = Chord::Edge {
                edge,
                from: s.t,
                to,
            };
            seeds.extend(split.spokes);
            (current, start) = (second, s.t);
        }
    }
    if seeds.is_empty() {
        return not_joined;
    }
    let limit = FLIPS_PER_POINT * seeds.len();
    let mut rule = FaceRule {
        source,
        face: key,
        sag: Sag::new(surface, *tolerance),
        uses: core::mem::take(&mut data.uses),
        periods,
        blocked: HashSet::new(),
    };
    flip_until_stable(&mut data.mesh, &mut rule, seeds, limit, FLIPS_PER_EDGE);
    data.uses = rule.uses;
    not_joined
}

/// Turns back each face's triangles that face against its surface, with their corners at their
/// places in the mesh. Only the face's own points move.
fn unfold_faces<S: MeshSource>(
    source: &S,
    faces: &mut [Cow<'_, Meshed<S>>],
    ids: &Ids<S::Vertex, S::Edge>,
    positions: &[Point3],
) {
    for (f, face) in faces.iter_mut().enumerate() {
        let FaceSource::Surface { surface, .. } = source.face(face.face) else {
            continue;
        };
        let place = |mesh: &Triangulation<S::Vertex, S::Edge>, v: VertexId| match ids
            .of(f, *mesh.vertex(v))
        {
            Some(id) => positions[id as usize],
            None => surface.point(mesh.position(v)),
        };
        let normal = |mesh: &Triangulation<S::Vertex, S::Edge>, v: VertexId| {
            surface.normal(mesh.position(v))
        };
        // Each vertex's place and normal, found once for the triangles round it.
        let (places, normals): (Vec<_>, Vec<_>) = face
            .data
            .mesh
            .vertex_ids()
            .map(|v| (place(&face.data.mesh, v), normal(&face.data.mesh, v)))
            .unzip();
        let folded = face
            .data
            .mesh
            .triangle_ids()
            .filter(|&t| {
                unfold::faces_against(&face.data.mesh, t, &|_, v| places[v.index()], &|_, v| {
                    normals[v.index()]
                })
            })
            .collect::<Vec<_>>();
        if folded.is_empty() {
            continue;
        }
        unfold::unfold(
            &mut Arc::make_mut(&mut face.to_mut().data).mesh,
            &folded,
            &place,
            &normal,
            &|mesh, v| matches!(mesh.vertex(v), Corner::Own),
            &|mesh, v| ids.of(f, *mesh.vertex(v)).is_some(),
        );
    }
}

/// Where two faces both have a side between the same two points of the mesh, and in one of them the
/// side is not along an edge, splits it there, so that no side has more than two triangles. A side
/// along an edge in neither face is kept in the first.
fn separate_shared_sides<S: MeshSource>(
    faces: &mut [Cow<'_, Meshed<S>>],
    ids: &Ids<S::Vertex, S::Edge>,
) {
    const ROUNDS: usize = 4;
    for _ in 0..ROUNDS {
        // Each face's side between each pair of points, and whether it is along an edge.
        type Uses = Vec<(usize, bool, TriEdge, [VertexId; 2])>;
        let mut sides: HashMap<[u32; 2], Uses> = HashMap::new();
        for (f, face) in faces.iter().enumerate() {
            for e in face.data.mesh.edge_ids() {
                let ends = face.data.mesh.edge_ends(e);
                let [Some(a), Some(b)] = ends.map(|v| ids.of(f, *face.data.mesh.vertex(v))) else {
                    continue;
                };
                sides.entry([a.min(b), a.max(b)]).or_default().push((
                    f,
                    face.data.mesh.is_constraint(e),
                    e,
                    ends,
                ));
            }
        }
        // Sides of one face between the same points, as from two places of an apex in its
        // parameters to one point, are not shared: the face's triangles there have no area.
        let mut targets = sides
            .values()
            .filter(|uses| uses.windows(2).any(|w| w[0].0 != w[1].0))
            .flat_map(|uses| {
                let along = uses.iter().any(|&(_, constraint, ..)| constraint);
                uses.iter()
                    .filter(|&&(_, constraint, ..)| !constraint)
                    .skip(usize::from(!along))
                    .map(|&(f, _, e, ends)| (f, e, ends))
            })
            .collect::<Vec<_>>();
        if targets.is_empty() {
            return;
        }
        targets.sort();
        // An earlier split or flip in the same face may have moved the side's ends.
        for (f, side, ends) in targets {
            if faces[f].data.mesh.edge_ends(side) != ends {
                continue;
            }
            let mesh = &mut Arc::make_mut(&mut faces[f].to_mut().data).mesh;
            let [a, b] = mesh.edge_points(side);
            let middle = (a + b) / 2.;
            if mesh.split_edge(side, middle, Corner::Own).is_err() && mesh.can_flip(side).is_ok() {
                mesh.flip_checked(side);
            }
        }
    }
}

/// Gathers every face's triangles into one mesh, giving the faces' own points their places, and
/// passes triangulated faces through, each triangle split at the points of the mesh along its
/// sides that its neighbours use. A point of a triangulated face that is a body
/// vertex, or is exactly another point of the mesh, is that point.
fn assemble<S: MeshSource>(
    source: &S,
    plans: &Plans<S>,
    faces: &[Cow<'_, Meshed<S>>],
    ids: &Ids<S::Vertex, S::Edge>,
    shared: &BTreeMap<S::Edge, Vec<Shared>>,
    mut pts: Points<S::Vertex, S::Edge, S::Face>,
    track: bool,
) -> ProvenanceStitching<S> {
    let mut triangles = Vec::new();
    let mut corner_uvs = Vec::new();
    let mut dropped = Vec::new();
    for (f, face) in faces.iter().enumerate() {
        let FaceSource::Surface { surface, loops, .. } = source.face(face.face) else {
            continue;
        };
        let periods = surface.periods();
        let window = if track { window_start(&loops) } else { [0.; 2] };
        let corners_of = face
            .data
            .mesh
            .vertex_ids()
            .map(|v| match ids.of(f, *face.data.mesh.vertex(v)) {
                Some(id) => id,
                None => pts.push(
                    surface.point(face.data.mesh.position(v)),
                    PointOrigin::Interior { face: face.face },
                ),
            })
            .collect::<Vec<_>>();
        for t in face.data.mesh.triangle_ids() {
            let mut corners = face.data.mesh.triangle(t).map(|v| corners_of[v.index()]);
            let mut uv = face.data.mesh.triangle_points(t);
            if !face.same_sense {
                corners.swap(1, 2);
                uv.swap(1, 2);
            }
            if corners[0] == corners[1] || corners[1] == corners[2] || corners[2] == corners[0] {
                if track {
                    dropped.push(DroppedTriangle {
                        face: face.face,
                        vertices: corners,
                        uvs: in_window(uv, periods, window),
                    });
                }
                continue;
            }
            let facet = facet_normal(corners.map(|c| pts.positions[c as usize]));
            let sense = if face.same_sense { 1. } else { -1. };
            // A corner with no normal, as at a pole, takes the facet's, or the surface's at the
            // triangle's middle where the facet has no area.
            let middle = (uv[0] + uv[1] + uv[2]) / 3.;
            let fallback = match facet.length() > 0. {
                true => facet,
                false => surface.normal(middle).map_or(facet, |n| n * sense),
            };
            let normals = uv.map(|q| surface.normal(q).map_or(fallback, |n| n * sense));
            triangles.push(Triangle {
                vertices: corners,
                face: face.face,
                normals,
            });
            if track {
                corner_uvs.push(Some(in_window(uv, periods, window)));
            }
        }
    }
    let mut at_point = pts
        .positions
        .iter()
        .enumerate()
        .map(|(i, p)| (p.to_array().map(f64::to_bits), i as u32))
        .collect::<HashMap<[u64; 3], u32>>();
    // Each triangulated face's triangles on the points of the mesh.
    let mut triangulated = Vec::new();
    for face in source.faces() {
        let FaceSource::Triangulated {
            points,
            triangles: tris,
        } = source.face(face)
        else {
            continue;
        };
        let corners_of = points
            .iter()
            .map(|&(p, v)| match v.and_then(|v| ids.vertices.get(&v)) {
                Some(&id) => id,
                None => *at_point
                    .entry(p.to_array().map(f64::to_bits))
                    .or_insert_with(|| pts.push(p, PointOrigin::Interior { face })),
            })
            .collect::<Vec<_>>();
        let tris = tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|c| corners_of.get(c as usize).copied());
                Some([a?, b?, c?])
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(MeshError::Triangulation {
                face,
                reason: TriangulationError::Corner,
            })?;
        triangulated.push((face, tris));
    }
    // The points of each edge between two points that are corners of triangulated faces, which lie
    // on the side the two make: by the two, lower first, from the lower, one run for each edge
    // between them, in the edges' order.
    let corners = triangulated
        .iter()
        .flat_map(|(_, tris)| tris.iter().flatten().copied())
        .collect::<BTreeSet<u32>>();
    let mut between: HashMap<[u32; 2], Vec<Vec<u32>>> = HashMap::new();
    for (edge, ..) in plans.edges() {
        let Some(points) = ids.edges.get(&edge) else {
            continue;
        };
        let mut along = plans
            .params(edge)
            .iter()
            .copied()
            .zip(points.iter().copied())
            .chain(shared.get(&edge).into_iter().flatten().map(|s| (s.t, s.id)))
            .collect::<Vec<_>>();
        along.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut last: Option<usize> = None;
        for (k, &(_, id)) in along.iter().enumerate() {
            if !corners.contains(&id) {
                continue;
            }
            if let Some(j) = last
                && k > j + 1
            {
                let (a, b) = (along[j].1, id);
                let mut inside = along[j + 1..k].iter().map(|&(_, i)| i).collect::<Vec<_>>();
                if a > b {
                    inside.reverse();
                }
                between
                    .entry([a.min(b), a.max(b)])
                    .or_default()
                    .push(inside);
            }
            last = Some(k);
        }
    }
    for (face, tris) in triangulated {
        for corners in tris {
            let facet = facet_normal(corners.map(|c| pts.positions[c as usize]));
            let sides = [0, 1, 2].map(|k| {
                let (a, b) = (corners[k], corners[(k + 1) % 3]);
                // Of the edges between the side's ends, the one whose points stray least from it.
                let (pa, pb) = (pts.positions[a as usize], pts.positions[b as usize]);
                let strays = |run: &&Vec<u32>| {
                    run.iter()
                        .map(|&p| distance_to_segment(pts.positions[p as usize], pa, pb))
                        .fold(0., f64::max)
                };
                let mut inside = between
                    .get(&[a.min(b), a.max(b)])
                    .and_then(|runs| runs.iter().min_by(|x, y| strays(x).total_cmp(&strays(y))))
                    .cloned()
                    .unwrap_or_default();
                if a > b {
                    inside.reverse();
                }
                inside
            });
            for vertices in split_at_side_points(corners, sides, face, &mut pts) {
                triangles.push(Triangle {
                    vertices,
                    face,
                    normals: [facet; 3],
                });
                if track {
                    corner_uvs.push(None);
                }
            }
        }
    }
    let provenance = Provenance {
        origins: pts.origins,
        corner_uvs,
        dropped,
    };
    let mesh = Mesh {
        positions: pts.positions,
        triangles,
    };
    Ok((mesh, provenance))
}

/// Where a face's window of one period starts along each axis: the least parameter its loops
/// start at, or zero where it has no loops.
fn window_start<V, E>(loops: &[Vec<SourceCoedge<V, E>>]) -> [f64; 2] {
    let least = |axis: usize| {
        loops
            .iter()
            .flatten()
            .map(|c| c.start[axis])
            .reduce(f64::min)
            .unwrap_or(0.)
    };
    [least(0), least(1)]
}

/// A triangle's corners moved together by whole periods so that its middle is in the window of one
/// period from `start`, on each periodic axis.
fn in_window(uv: [Point2; 3], periods: [Option<f64>; 2], start: [f64; 2]) -> [Point2; 3] {
    let middle = (uv[0] + uv[1] + uv[2]) / 3.;
    let shift = Vector2::from_fn(|i| match periods[i] {
        Some(period) => -period * ((middle[i] - start[i]) / period).floor(),
        None => 0.,
    });
    uv.map(|q| q + shift)
}

/// The triangle split at the points inside its sides, each side's from its start: as a fan from
/// the opposite corner where only one side has any, and otherwise as a fan from a new point at the
/// triangle's centre, which no side passes through. Each piece keeps the triangle's turn.
fn split_at_side_points<V, E, F>(
    corners: [u32; 3],
    sides: [Vec<u32>; 3],
    face: F,
    pts: &mut Points<V, E, F>,
) -> Vec<[u32; 3]> {
    match sides.iter().filter(|s| !s.is_empty()).count() {
        0 => vec![corners],
        1 => {
            let k = sides.iter().position(|s| !s.is_empty()).unwrap_or(0);
            let apex = corners[(k + 2) % 3];
            let mut run = vec![corners[k]];
            run.extend(&sides[k]);
            run.push(corners[(k + 1) % 3]);
            run.windows(2).map(|w| [w[0], w[1], apex]).collect()
        }
        _ => {
            let ring = (0..3)
                .flat_map(|k| std::iter::once(corners[k]).chain(sides[k].iter().copied()))
                .collect::<Vec<_>>();
            let centre = corners
                .iter()
                .map(|&c| pts.positions[c as usize])
                .sum::<Vector3>()
                / 3.;
            let middle = pts.push(centre, PointOrigin::Interior { face });
            let n = ring.len();
            (0..n)
                .map(|i| [ring[i], ring[(i + 1) % n], middle])
                .collect()
        }
    }
}

fn facet_normal(p: [Point3; 3]) -> Vector3 {
    let (a, b) = (p[1] - p[0], p[2] - p[0]);
    a.cross(b)
        .try_normalize_over(rounding::of_triangle(p))
        .unwrap_or(Vector3::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f64 = 1e-3;

    fn on_x(ts: &[f64]) -> Vec<(f64, Point3)> {
        ts.iter().map(|&t| (t, Point3::new(t, 0., 0.))).collect()
    }

    #[test]
    fn points_within_the_tolerance_of_a_group_s_first_point_join_it() {
        let points = on_x(&[0.1, 0.1004, 0.1009, 0.1011, 0.5]);
        assert_eq!(merge(&points, &[0., 1.], TOLERANCE), vec![0, 0, 0, 3, 4]);
    }

    #[test]
    fn points_with_a_planned_point_between_them_stay_apart() {
        let points = on_x(&[0.4999, 0.5001]);
        assert_eq!(merge(&points, &[0., 0.5, 1.], TOLERANCE), vec![0, 1]);
    }
}
