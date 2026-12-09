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
use golf_spaces::segment_distance;

use super::Corner;
use super::DroppedTriangle;
use super::FaceMesh;
use super::NotJoined;
use super::PointOrigin;
use super::Provenance;
use super::SideRule;
use super::Stitched;
use super::boundary::Chord;
use super::curves::EdgePlans;
use super::face::FaceRule;
use super::face::Triangulation;
use super::prepared::Matched;
use super::prepared::PreparedFace;
use super::scope::MeshScope;
use crate::geometry::EdgeKey;
use crate::geometry::FaceKey;
use crate::geometry::VertexKey;
use crate::mesh::EdgeId as TriEdge;
use crate::mesh::EditError;
use crate::mesh::Mesh;
use crate::mesh::Sag;
use crate::mesh::Tolerance;
use crate::mesh::Triangle;
use crate::mesh::VertexId;
use crate::mesh::refine::flip_until_stable;
use crate::mesh::surface::point;
use crate::mesh::surface::unit_normal;
use crate::mesh::unfold;

/// How many flips the stitching may make in a face for each point it inserts.
const FLIPS_PER_POINT: usize = 64;

/// How many times the flips after the stitching flip one edge.
const FLIPS_PER_EDGE: u32 = 4;

/// Joins the face meshes of `scope` into one mesh in which faces meeting along an edge share every
/// point along it. Each edge's extra points from all its faces are merged when they are within the
/// edge's own tolerance, or `least` where that is larger, of each other in space; faces' points at
/// a pole that is no vertex merge within `least`. Each face then takes the merged points its
/// neighbours added: it splits the chords they lie on, or triangulates again the triangles beside a
/// chord where a split would fold one, and flips inside itself only. Only a face that takes a point
/// is copied. Triangulated faces are passed through, their triangles split at the edge points along
/// their sides. A point a face cannot take is left out of that face, which keeps the chord across
/// it, and listed with the face, the edge and why. The [`Provenance`] is worked out only where
/// `track` is true. The [`SideRule`] allows each side between two points next to each other along
/// one of the scope's free edges to be used once.
pub fn stitch_partial(
    scope: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
    mut faces: Vec<Cow<'_, FaceMesh>>,
    least: f64,
    tolerance: &Tolerance,
    track: bool,
) -> Stitched {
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
                match end {
                    Some(&id) => Some(id),
                    None => Some(points.push(plans.point(edge, t)?, PointOrigin::Edge { edge, t })),
                }
            })
            .collect::<Option<_>>();
        if let Some(along) = along {
            ids.edges.insert(edge, along);
        }
    }

    // Each edge's extra points from every face, merged.
    let mut by_edge: BTreeMap<EdgeKey, Vec<(f64, usize, u32)>> = BTreeMap::new();
    for (f, face) in faces.iter().enumerate() {
        for (k, &(edge, t)) in face.data.extras.iter().enumerate() {
            by_edge.entry(edge).or_default().push((t, f, k as u32));
        }
    }
    let mut shared: BTreeMap<EdgeKey, Vec<Shared>> = BTreeMap::new();
    for (edge, mut extra) in by_edge {
        extra.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let Some(located) = extra
            .iter()
            .map(|&(t, ..)| Some((t, plans.point(edge, t)?)))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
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

    join_touches(plans, &faces, &mut ids, &mut shared);

    let not_joined = faces
        .iter_mut()
        .enumerate()
        .flat_map(|(f, face)| insert_shared(scope, f, face, &shared, &mut ids, tolerance))
        .collect::<Vec<_>>();
    separate_shared_sides(&mut faces, &ids);
    unfold_faces(scope, &mut faces, &ids, &points.positions);
    let rule = free_sides(scope, plans, &ids, &shared);
    let (mesh, provenance) = assemble(scope, plans, &faces, &ids, &shared, points, track);
    Stitched {
        mesh,
        provenance,
        not_joined,
        rule,
    }
}

/// The edge's points of the mesh in order along it: its planned points and the extra points faces
/// added, merged.
fn along_edge(
    plans: &EdgePlans<'_>,
    edge: EdgeKey,
    ids: &Ids,
    shared: &BTreeMap<EdgeKey, Vec<Shared>>,
) -> Option<Vec<(f64, u32)>> {
    let points = ids.edges.get(&edge)?;
    let mut along = plans
        .params(edge)
        .iter()
        .copied()
        .zip(points.iter().copied())
        .chain(shared.get(&edge).into_iter().flatten().map(|s| (s.t, s.id)))
        .collect::<Vec<_>>();
    along.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    Some(along)
}

/// The rule that allows each side between two points next to each other along one of the scope's
/// free edges to be used once.
fn free_sides(
    scope: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
    ids: &Ids,
    shared: &BTreeMap<EdgeKey, Vec<Shared>>,
) -> SideRule {
    let sides = scope
        .free_edges()
        .iter()
        .filter_map(|&edge| along_edge(plans, edge, ids, shared))
        .flat_map(|along| {
            along
                .windows(2)
                .map(|w| [w[0].1, w[1].1])
                .collect::<Vec<_>>()
        });
    SideRule::new(sides)
}

/// Makes each pair of points a face found touching one point of the mesh, the first of the pair.
fn join_touches(
    plans: &EdgePlans<'_>,
    faces: &[Cow<'_, FaceMesh>],
    ids: &mut Ids,
    shared: &mut BTreeMap<EdgeKey, Vec<Shared>>,
) {
    let mut to: HashMap<u32, u32> = HashMap::new();
    let root = |to: &HashMap<u32, u32>, mut id: u32| {
        while let Some(&next) = to.get(&id) {
            id = next;
        }
        id
    };
    for (f, face) in faces.iter().enumerate() {
        let id_of = |(edge, t): (EdgeKey, f64)| match plans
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

struct Points {
    positions: Vec<Point3>,
    origins: Vec<PointOrigin>,
    track: bool,
}

impl Points {
    fn new(track: bool) -> Self {
        Self {
            positions: Vec::new(),
            origins: Vec::new(),
            track,
        }
    }

    fn push(&mut self, p: Point3, origin: PointOrigin) -> u32 {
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
struct Ids {
    vertices: HashMap<VertexKey, u32>,
    edges: HashMap<EdgeKey, Vec<u32>>,
    /// By face and extra point.
    extras: HashMap<(usize, u32), u32>,
    /// By face and pole point.
    poles: HashMap<(usize, u32), u32>,
}

impl Ids {
    /// The point of the mesh at a vertex, or at a planned point of an edge.
    fn matched(&self, plans: &EdgePlans<'_>, matched: Matched) -> Option<u32> {
        match matched {
            Matched::Vertex { key, .. } => self.vertices.get(&key).copied(),
            Matched::Corner { edge, t, .. } => {
                let k = plans
                    .params(edge)
                    .binary_search_by(|s| s.total_cmp(&t))
                    .ok()?;
                self.edges.get(&edge)?.get(k).copied()
            }
        }
    }

    /// The point of the mesh that face `f`'s point `corner` is; `None` for the face's own points.
    fn of(&self, f: usize, corner: Corner) -> Option<u32> {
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
fn insert_shared(
    scope: &MeshScope<'_>,
    f: usize,
    face: &mut Cow<'_, FaceMesh>,
    shared: &BTreeMap<EdgeKey, Vec<Shared>>,
    ids: &mut Ids,
    tolerance: &Tolerance,
) -> Vec<NotJoined> {
    let Some(prepared) = scope.surface_face(face.face) else {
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
    let periods = prepared.periods();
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
                .uv(prepared, edge, s.t, middle)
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
        face: prepared,
        sag: Sag::new(prepared.surface, *tolerance),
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
fn unfold_faces(
    scope: &MeshScope<'_>,
    faces: &mut [Cow<'_, FaceMesh>],
    ids: &Ids,
    positions: &[Point3],
) {
    for (f, face) in faces.iter_mut().enumerate() {
        let Some(surface) = scope
            .surface_face(face.face)
            .map(|prepared| prepared.surface)
        else {
            continue;
        };
        let place = |mesh: &Triangulation, v: VertexId| match ids.of(f, *mesh.vertex(v)) {
            Some(id) => positions[id as usize],
            None => point(surface, mesh.position(v)),
        };
        let normal = |mesh: &Triangulation, v: VertexId| unit_normal(surface, mesh.position(v));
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
fn separate_shared_sides(faces: &mut [Cow<'_, FaceMesh>], ids: &Ids) {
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
/// sides that its neighbours use. A point of a triangulated face that its domain matched to a
/// vertex or to a planned point of an edge, or that is exactly another point of the mesh, is that
/// point.
fn assemble(
    scope: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
    faces: &[Cow<'_, FaceMesh>],
    ids: &Ids,
    shared: &BTreeMap<EdgeKey, Vec<Shared>>,
    mut pts: Points,
    track: bool,
) -> (Mesh, Provenance) {
    let mut triangles = Vec::new();
    let mut corner_uvs = Vec::new();
    let mut dropped = Vec::new();
    for (f, face) in faces.iter().enumerate() {
        let Some(prepared) = scope.surface_face(face.face) else {
            continue;
        };
        let (surface, periods) = (prepared.surface, prepared.periods());
        let window = if track {
            window_start(prepared)
        } else {
            [0.; 2]
        };
        let corners_of = face
            .data
            .mesh
            .vertex_ids()
            .map(|v| match ids.of(f, *face.data.mesh.vertex(v)) {
                Some(id) => id,
                None => pts.push(
                    point(surface, face.data.mesh.position(v)),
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
                false => unit_normal(surface, middle).map_or(facet, |n| n * sense),
            };
            let normals = uv.map(|q| unit_normal(surface, q).map_or(fallback, |n| n * sense));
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
    for prepared in scope.facet_faces() {
        let face = prepared.key;
        let corners_of = prepared
            .facet_points()
            .into_iter()
            .map(
                |(p, matched)| match matched.and_then(|m| ids.matched(plans, m)) {
                    Some(id) => id,
                    None => *at_point
                        .entry(p.to_array().map(f64::to_bits))
                        .or_insert_with(|| pts.push(p, PointOrigin::Interior { face })),
                },
            )
            .collect::<Vec<_>>();
        // A patch's triangles name only its own points (`FacetBody::new`).
        let tris = prepared
            .facet_triangles()
            .map(|t| t.map(|c| corners_of[c as usize]))
            .collect::<Vec<_>>();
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
        let Some(along) = along_edge(plans, edge, ids, shared) else {
            continue;
        };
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
                        .map(|&p| segment_distance(&[pa, pb], pts.positions[p as usize]))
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
    (mesh, provenance)
}

/// Where a face's window of one period starts along each axis: the least parameter its loops
/// start at, or zero where it has no loops.
fn window_start(face: &PreparedFace<'_>) -> [f64; 2] {
    let least = |axis: usize| {
        face.loops()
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
fn split_at_side_points(
    corners: [u32; 3],
    sides: [Vec<u32>; 3],
    face: FaceKey,
    pts: &mut Points,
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
    use core::f64::consts::PI;

    use golf_spaces::Isometry2;
    use golf_spaces::Rigid;

    use super::*;
    use crate::geometry::CoedgeKind;
    use crate::geometry::Curve;
    use crate::geometry::Pcurve;
    use crate::geometry::Sinusoid;
    use crate::mesh::mesh_face;
    use crate::mesh::test_parts;
    use crate::mesh::test_parts::LEAST;
    use crate::mesh::test_parts::capped_cylinder;
    use crate::mesh::test_parts::domain_loops;
    use crate::mesh::test_parts::face_meshes;
    use crate::mesh::test_parts::lost;
    use crate::mesh::test_parts::set_domain;
    use crate::mesh::test_parts::square;
    use crate::mesh::test_parts::tube;

    const TOLERANCE: f64 = 1e-3;

    fn owned(faces: Vec<FaceMesh>) -> Vec<Cow<'static, FaceMesh>> {
        faces.into_iter().map(Cow::Owned).collect()
    }

    const STITCH: &Tolerance = &test_parts::TOLERANCE;

    /// The face, edge and reason of the first point `stitched` could not join.
    fn first_left(stitched: &Stitched) -> Option<(FaceKey, EdgeKey, &'static str)> {
        let n = stitched.not_joined.first()?;
        Some((n.face, n.edge, n.reason))
    }

    #[test]
    fn a_point_a_face_cannot_take_from_its_neighbour_is_listed_naming_them() {
        let body = capped_cylinder(2., 3.);
        let plans = body.plans(Some(3), STITCH);
        let faces = face_meshes(&body.scope(), &plans, STITCH);
        let stitched = stitch_partial(&lost(&body, 1), &plans, owned(faces), LEAST, STITCH, false);
        assert_eq!(
            first_left(&stitched),
            Some((
                body.faces[1],
                body.edges[0],
                "the point has no place in the face's parameters"
            ))
        );
    }

    #[test]
    fn stitching_partially_leaves_out_each_point_a_face_cannot_take_and_lists_it() {
        let body = capped_cylinder(2., 3.);
        let plans = body.plans(Some(3), STITCH);
        let faces = face_meshes(&body.scope(), &plans, STITCH);
        let (side, bottom) = (body.faces[0], body.faces[1]);
        let bottom_circle = body.edges[0];
        // The bottom adds no points of its own, so it lacks every point the side added on their
        // edge.
        assert_eq!(faces[1].extras(), &[]);
        let mut added = faces[0]
            .extras()
            .iter()
            .filter(|&&(edge, _)| edge == bottom_circle)
            .map(|&(_, t)| t)
            .collect::<Vec<_>>();
        added.sort_by(f64::total_cmp);
        let lost = lost(&body, 1);
        let Stitched {
            mesh, not_joined, ..
        } = stitch_partial(&lost, &plans, owned(faces), LEAST, STITCH, false);
        let left = not_joined
            .iter()
            .map(|n| (n.face, n.edge, n.reason))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            left,
            BTreeSet::from([(
                bottom,
                bottom_circle,
                "the point has no place in the face's parameters"
            )])
        );
        let mut ts = not_joined.iter().map(|n| n.t).collect::<Vec<_>>();
        ts.sort_by(f64::total_cmp);
        assert_eq!(ts, added);
        let faces_meshed = mesh
            .triangles
            .iter()
            .map(|t| t.face)
            .collect::<HashSet<_>>();
        assert_eq!(faces_meshed, HashSet::from([side, bottom, body.faces[2]]));
    }

    #[test]
    fn a_point_that_cannot_be_joined_to_its_chord_s_ends_inside_the_face_is_listed() {
        let body = tube(2., 3., 1.);
        let plans = body.plans(Some(3), STITCH);
        let faces = face_meshes(&body.scope(), &plans, STITCH);
        // Stitched with the pcurves of its hole twice as far out, the bottom puts the points the
        // inner wall added on the hole's circle at radius 4, outside its outer circle.
        let (bottom, hole) = (body.faces[2], body.edges[2]);
        let mut strayed = body.scope();
        let face = strayed.face_mut(bottom).expect("the bottom is read");
        let mut loops = domain_loops(face);
        for coedge in loops.iter_mut().flat_map(|l| &mut l.coedges) {
            let CoedgeKind::Edge { edge, .. } = coedge.kind else {
                continue;
            };
            if face.bindings.edges.get(&edge).map(|e| e.key) != Some(hole) {
                continue;
            }
            let placement = coedge.pcurve.isometry();
            let doubled = Rigid::new(Isometry2::from_parts(
                placement.translation() * 2.,
                placement.rotation(),
            ))
            .expect("the placement is rigid");
            let curve = coedge
                .pcurve
                .curve()
                .scaled(2.)
                .expect("a circle can be scaled");
            coedge.pcurve = Pcurve::at_origin(curve, doubled, coedge.pcurve.origin())
                .expect("the origin is in the curve's domain");
        }
        set_domain(face, loops);
        let stitched = stitch_partial(&strayed, &plans, owned(faces), LEAST, STITCH, false);
        assert_eq!(
            first_left(&stitched),
            Some((
                bottom,
                hole,
                "the point cannot be joined to the chord's ends inside the face"
            ))
        );
    }

    /// How far the square's bottom edge's points are moved out of the square in its parameters,
    /// at most.
    const OUT: f64 = 0.1;

    /// The triangles of `face` that face against its surface with their corners at their places:
    /// the plans' points, and the surface's at their parameters for the face's own points.
    fn folded(scope: &MeshScope<'_>, plans: &EdgePlans<'_>, face: &FaceMesh) -> usize {
        let surface = scope
            .surface_face(face.face)
            .expect("the face is a surface face")
            .surface;
        let mesh = &face.data.mesh;
        let place = |mesh: &Triangulation, v: VertexId| {
            let at = |edge: EdgeKey, t: f64| plans.point(edge, t).expect("the edge is planned");
            match *mesh.vertex(v) {
                Corner::Own => point(surface, mesh.position(v)),
                Corner::Vertex(key) => {
                    plans
                        .vertices()
                        .iter()
                        .find(|&&(k, ..)| k == key)
                        .expect("the vertex is planned")
                        .1
                }
                Corner::Edge(edge, k) => at(edge, plans.params(edge)[k as usize]),
                Corner::Extra(k) => {
                    let (edge, t) = face.data.extras[k as usize];
                    at(edge, t)
                }
                Corner::Pole(k) => face.data.poles[k as usize],
            }
        };
        let normal = |mesh: &Triangulation, v: VertexId| unit_normal(surface, mesh.position(v));
        mesh.triangle_ids()
            .filter(|&t| unfold::faces_against(mesh, t, &place, &normal))
            .count()
    }

    #[test]
    fn a_triangle_its_edge_points_turn_over_is_turned_back_in_stitching() {
        // The square's bottom edge has its points outside the square in the face's parameters but
        // on the edge in space, so an inside point near the edge is past it in space. The face is
        // meshed with them so.
        let body = square();
        let tolerance = Tolerance {
            chord: 0.01,
            angle: 0.,
            max_length: 0.2,
        };
        let plans = body.plans(Some(8), &tolerance);
        let (face, bottom) = (body.faces[0], body.edges[0]);
        let mut scope = body.scope();
        let prepared = scope.face_mut(face).expect("the square is read");
        let mut loops = domain_loops(prepared);
        for coedge in loops.iter_mut().flat_map(|l| &mut l.coedges) {
            let CoedgeKind::Edge { edge, .. } = coedge.kind else {
                continue;
            };
            if prepared.bindings.edges.get(&edge).map(|e| e.key) != Some(bottom) {
                continue;
            }
            assert_eq!(
                [0., 1.].map(|t| coedge.pcurve.point(crate::geometry::Umm(t)).0),
                [Point2::ZERO, Point2::X],
                "the bottom runs along the first parameter from the origin"
            );
            // `(t, -OUT sin(π t))`.
            let displaced = Sinusoid::new(Point2::X, Point2::ZERO, -OUT * Point2::Y, PI, 1.)
                .expect("the wave has a length");
            coedge.pcurve = Pcurve::new(Curve::Sinusoid(displaced), Rigid::IDENTITY);
        }
        set_domain(prepared, loops);
        let meshed = mesh_face(&scope, face, &plans, LEAST, &tolerance).expect("the face meshes");
        assert_eq!(folded(&scope, &plans, &meshed), 4);
        let Stitched { mesh, .. } = stitch_partial(
            &scope,
            &plans,
            owned(vec![meshed]),
            LEAST,
            &tolerance,
            false,
        );
        let folded = mesh
            .triangles
            .iter()
            .filter(|t| {
                let [a, b, c] = t.vertices.map(|v| mesh.positions[v as usize]);
                let facet = (b - a).cross(c - a);
                t.normals.iter().any(|n| facet.dot(*n) < 0.)
            })
            .count();
        assert_eq!((mesh.triangles.len(), folded), (129, 0));
    }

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
