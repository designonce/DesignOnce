/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Openings, boundary cycles, seams, coincident neighbour groups, and corners.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;

use golf_bvh::Aabb;
use golf_core::geometry::Surface;
use golf_core::intersect;
use golf_core::part::Coedge;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::RemoveReason;
use super::surfaces::NeighbourSurfaces;
use super::surfaces::is_analytic;
use super::surfaces::search_box_from;
use crate::OpError;

/// A neighbour face's loops with any seam edges removed.
#[derive(Clone, Debug)]
pub(super) struct NeighbourLoops {
    pub loops: Vec<Vec<Coedge>>,
}

/// One boundary coedge of an opening, oriented as it sits in its neighbour face's unseamed loops.
#[derive(Clone, Debug)]
pub(super) struct BoundaryCoedge {
    pub edge: EdgeKey,
    pub reversed: bool,
    pub end: VertexKey,
    pub face: FaceKey,
    pub group: FaceKey,
    pub loop_index: usize,
}

/// A corner on a boundary cycle where the neighbour group changes from `prev_group` to `next_group`.
/// `kept_edge` is `Some` when the two groups share one kept edge at `vertex`, and `None` when no
/// kept edge separates them at `vertex`.
#[derive(Clone, Debug)]
pub(super) struct Corner {
    pub vertex: VertexKey,
    pub prev_group: FaceKey,
    pub next_group: FaceKey,
    pub kept_edge: Option<EdgeKey>,
}

/// One closed cycle of boundary coedges of an opening.
#[derive(Clone, Debug)]
pub(super) struct BoundaryCycle {
    pub coedges: Vec<BoundaryCoedge>,
    pub corners: Vec<Corner>,
}

/// One connected opening left by removing a connected component of faces.
#[derive(Clone, Debug)]
pub(super) struct Opening {
    pub boundary_edges: BTreeSet<EdgeKey>,
    pub groups: BTreeSet<FaceKey>,
    pub cycles: Vec<BoundaryCycle>,
    pub search_box: Aabb<Vector3>,
}

/// All openings, unseamed neighbour loops, coincident groups, and prepared surfaces for one body.
#[derive(Clone, Debug)]
pub(super) struct BodyOpenings {
    pub removed: BTreeSet<FaceKey>,
    pub openings: Vec<Opening>,
    pub neighbour_loops: BTreeMap<FaceKey, NeighbourLoops>,
    pub group_of: BTreeMap<FaceKey, FaceKey>,
    pub group_members: BTreeMap<FaceKey, Vec<FaceKey>>,
    pub surfaces: NeighbourSurfaces,
    pub group_internal_edges: BTreeSet<EdgeKey>,
}

/// Raw opening before coincident-group merging and corner extraction.
struct RawOpening {
    removed: BTreeSet<FaceKey>,
    boundary_edges: BTreeSet<EdgeKey>,
    neighbours: BTreeSet<FaceKey>,
    search_box: Aabb<Vector3>,
}

/// Raw boundary edge record used by cycle tracing.
#[derive(Clone, Copy, Debug)]
struct BoundaryEdgeRecord {
    edge: EdgeKey,
    reversed: bool,
    start: VertexKey,
    end: VertexKey,
    face: FaceKey,
    loop_index: usize,
}

/// Disjoint-set structure keyed by `FaceKey`, keeping the lowest key as each group's root.
struct DisjointFaces {
    parent: BTreeMap<FaceKey, FaceKey>,
}

impl DisjointFaces {
    fn new(faces: impl IntoIterator<Item = FaceKey>) -> Self {
        Self {
            parent: faces.into_iter().map(|f| (f, f)).collect(),
        }
    }

    fn find(&mut self, mut x: FaceKey) -> FaceKey {
        while let Some(&p) = self.parent.get(&x) {
            if p == x {
                return x;
            }
            let gp = self.parent.get(&p).copied().unwrap_or(p);
            self.parent.insert(x, gp);
            x = gp;
        }
        x
    }

    fn union(&mut self, a: FaceKey, b: FaceKey) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        if ra < rb {
            self.parent.insert(rb, ra);
        } else {
            self.parent.insert(ra, rb);
        }
    }
}

/// Analyses the openings created by removing `faces` from `part`.
pub(super) fn analyse(
    part: &Part,
    faces: &[FaceKey],
    tolerance: f64,
) -> Result<BodyOpenings, OpError> {
    if faces.is_empty() {
        return Err(OpError::Invalid("no faces to remove"));
    }
    let removed = faces.iter().copied().collect::<BTreeSet<_>>();
    let components = connected_components(part, &removed)?;

    let mut raw_openings = Vec::with_capacity(components.len());
    let mut neighbour_reaches = BTreeMap::<FaceKey, f64>::new();
    for comp in components {
        let raw = build_raw_opening(part, comp)?;
        let diagonal = (raw.search_box.max - raw.search_box.min).length();
        for &n in &raw.neighbours {
            neighbour_reaches
                .entry(n)
                .and_modify(|d| *d = d.max(diagonal))
                .or_insert(diagonal);
        }
        raw_openings.push(raw);
    }

    // Refuse partial removal of a smooth fillet chain before preparing surfaces or tracing cycles.
    check_partial_fillet_chain(part, &removed, &raw_openings)?;

    // Read unseamed loops for every neighbour face before touching any surfaces.
    let mut neighbour_loops = BTreeMap::new();
    for &face_key in neighbour_reaches.keys() {
        let loops = read_unseamed_loops(part, face_key)?;
        neighbour_loops.insert(face_key, loops);
    }

    // Load un-extended neighbour surfaces; bounded non-analytic surfaces extend lazily if needed.
    let neighbour_keys: Vec<FaceKey> = neighbour_reaches.keys().copied().collect();
    let surfaces = NeighbourSurfaces::new(part, neighbour_reaches)?;

    // Group coincident neighbours within each opening and unify across openings.
    let mut dsu = DisjointFaces::new(neighbour_keys.iter().copied());
    for raw in &raw_openings {
        group_coincident_neighbours(part, raw, &surfaces, tolerance, &mut dsu)?;
    }

    let mut group_of = BTreeMap::new();
    let mut group_members = BTreeMap::<FaceKey, Vec<FaceKey>>::new();
    for &face_key in &neighbour_keys {
        let root = dsu.find(face_key);
        group_of.insert(face_key, root);
        group_members.entry(root).or_default().push(face_key);
    }

    // Internal edges shared between two faces in the same coincident group.
    let group_internal_edges = find_group_internal_edges(part, &group_of, &removed)?;

    // Build boundary cycles and corners for each opening.
    let mut openings = Vec::with_capacity(raw_openings.len());
    for raw in raw_openings {
        let opening = finish_opening(
            part,
            raw,
            &removed,
            &neighbour_loops,
            &group_of,
            &group_internal_edges,
        )?;
        openings.push(opening);
    }

    Ok(BodyOpenings {
        removed,
        openings,
        neighbour_loops,
        group_of,
        group_members,
        surfaces,
        group_internal_edges,
    })
}

/// Refuses with [`RemoveReason::Tangent`] when any removed fillet face meets a kept fillet face
/// across a smooth chain edge where the fillet chain carries on into kept faces, naming those kept
/// faces in key order.
fn check_partial_fillet_chain(
    part: &Part,
    removed: &BTreeSet<FaceKey>,
    raw_openings: &[RawOpening],
) -> Result<(), OpError> {
    let mut kept_chain_faces = BTreeSet::new();
    for raw in raw_openings {
        for &edge in &raw.boundary_edges {
            let beside = part.edge_faces(edge)?;
            if beside.len() != 2 {
                continue;
            }
            let mut iter = beside.iter().copied();
            let (Some(a), Some(b)) = (iter.next(), iter.next()) else {
                continue;
            };
            let (removed_face, kept_face) = match (removed.contains(&a), removed.contains(&b)) {
                (true, false) => (a, b),
                (false, true) => (b, a),
                _ => continue,
            };
            if crate::blends::continues_fillet_chain(part, edge, removed_face, kept_face)?
                && !allows_kept_fillet_at_corner_patch(part, raw, edge, removed_face, kept_face)?
            {
                kept_chain_faces.insert(kept_face);
            }
        }
    }
    if !kept_chain_faces.is_empty() {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::Tangent,
            faces: kept_chain_faces.into_iter().collect(),
        });
    }
    Ok(())
}

/// Whether `kept_face` may stay across smooth chain edge `edge` from `removed_face` when removing
/// a corner patch alongside another fillet: `kept_face` is a cylinder meeting `removed_face`
/// (a torus or sphere corner patch) at `kept_face`'s own end section, and another removed face of
/// the same opening is a fillet outside `kept_face`'s own `fillet_chains` run.
fn allows_kept_fillet_at_corner_patch(
    part: &Part,
    raw: &RawOpening,
    edge: EdgeKey,
    removed_face: FaceKey,
    kept_face: FaceKey,
) -> Result<bool, OpError> {
    let Some(kept_fillet) = crate::blends::fillet_face(part, kept_face)? else {
        return Ok(false);
    };
    if !matches!(
        kept_fillet.kind,
        crate::blends::FilletKind::Cylindrical { .. }
    ) {
        return Ok(false);
    }
    if !crate::blends::is_fillet_end(part, kept_face, kept_fillet.kind, edge)? {
        return Ok(false);
    }
    let Some(removed_fillet) = crate::blends::fillet_face(part, removed_face)? else {
        return Ok(false);
    };
    if !matches!(
        removed_fillet.kind,
        crate::blends::FilletKind::Toroidal { .. } | crate::blends::FilletKind::Spherical { .. }
    ) {
        return Ok(false);
    }
    let other_removed_fillets = raw
        .removed
        .iter()
        .copied()
        .filter(|&other| other != removed_face)
        .filter_map(|other| {
            crate::blends::fillet_face(part, other)
                .map(|opt| opt.map(|_| other))
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()?;
    if other_removed_fillets.is_empty() {
        return Ok(false);
    }
    let Some(own_run) = kept_fillet_own_run(part, kept_face)? else {
        return Ok(false);
    };
    Ok(other_removed_fillets.iter().any(|f| !own_run.contains(f)))
}

/// Collects the edge-connected fillet component around `kept_face` and returns the face set of
/// `kept_face`'s chain from [`crate::blends::fillet_chains`], or `None` if `kept_face` is not in
/// any recognized chain.
fn kept_fillet_own_run(
    part: &Part,
    kept_face: FaceKey,
) -> Result<Option<BTreeSet<FaceKey>>, OpError> {
    let mut seen = BTreeSet::from([kept_face]);
    let mut queue = VecDeque::from([kept_face]);
    let mut local_fillets = Vec::new();
    while let Some(face_key) = queue.pop_front() {
        let Some(ff) = crate::blends::fillet_face(part, face_key)? else {
            continue;
        };
        local_fillets.push(ff);
        for (_, other) in part.face(face_key)?.neighbors_by_edge()? {
            if seen.insert(other) {
                queue.push_back(other);
            }
        }
    }
    let (chains, _) = crate::blends::fillet_chains(part, &local_fillets);
    Ok(chains
        .into_iter()
        .find(|chain| chain.faces.contains(&kept_face))
        .map(|chain| chain.faces.into_iter().collect()))
}

/// Groups `removed` faces into edge-connected components, ordered by each component's lowest key.
fn connected_components(
    part: &Part,
    removed: &BTreeSet<FaceKey>,
) -> Result<Vec<BTreeSet<FaceKey>>, OpError> {
    let mut adj: BTreeMap<FaceKey, BTreeSet<FaceKey>> =
        removed.iter().map(|&f| (f, BTreeSet::new())).collect();
    for &f in removed {
        for c in part.face_record(f)?.loops().iter().flatten() {
            let beside = part.edge_faces(c.edge_key())?;
            if beside.len() > 2 {
                return Err(OpError::Invalid("an edge used by more than two faces"));
            }
            for &other in beside {
                if other != f && removed.contains(&other) {
                    adj.entry(f).or_default().insert(other);
                    adj.entry(other).or_default().insert(f);
                }
            }
        }
    }

    let mut visited = BTreeSet::new();
    let mut components = Vec::new();
    for &start in removed {
        if !visited.insert(start) {
            continue;
        }
        let mut comp = BTreeSet::new();
        let mut queue = VecDeque::from([start]);
        while let Some(curr) = queue.pop_front() {
            comp.insert(curr);
            if let Some(nexts) = adj.get(&curr) {
                for &next in nexts {
                    if visited.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
        }
        components.push(comp);
    }
    Ok(components)
}

fn build_raw_opening(part: &Part, removed: BTreeSet<FaceKey>) -> Result<RawOpening, OpError> {
    let mut boundary_edges = BTreeSet::new();
    let mut neighbours = BTreeSet::new();
    let mut raw_box: Option<Aabb<Vector3>> = None;

    for &f in &removed {
        let bounds = part.face(f)?.bounds_local()?;
        raw_box = Some(match raw_box {
            Some(acc) => acc.union(&bounds),
            None => bounds,
        });
        for c in part.face_record(f)?.loops().iter().flatten() {
            let e = c.edge_key();
            let beside = part.edge_faces(e)?;
            if beside.len() > 2 {
                return Err(OpError::Invalid("an edge used by more than two faces"));
            }
            for &other in beside {
                if !removed.contains(&other) {
                    boundary_edges.insert(e);
                    neighbours.insert(other);
                }
            }
        }
    }

    for &e in &boundary_edges {
        for v in part.edge_record(e)?.ends() {
            let p = part.vertex(v)?.point_local();
            let pt_box = Aabb { min: p, max: p };
            raw_box = Some(match raw_box {
                Some(acc) => acc.union(&pt_box),
                None => pt_box,
            });
        }
    }

    let raw_box = raw_box.unwrap_or(Aabb {
        min: Point3::ZERO,
        max: Point3::ZERO,
    });
    let search_box = search_box_from(&raw_box);
    Ok(RawOpening {
        removed,
        boundary_edges,
        neighbours,
        search_box,
    })
}

fn read_unseamed_loops(part: &Part, face_key: FaceKey) -> Result<NeighbourLoops, OpError> {
    if crate::seams::has_seams(part, face_key)? {
        let loops =
            crate::seams::unseamed(part, face_key)?.ok_or_else(|| OpError::RemoveFailed {
                reason: RemoveReason::Seam,
                faces: vec![face_key],
            })?;
        return Ok(NeighbourLoops { loops });
    }
    let loops = part
        .face_record(face_key)?
        .loops()
        .iter()
        .map(|l| l.iter().map(|c| c.without_handle()).collect())
        .collect();
    Ok(NeighbourLoops { loops })
}

fn group_coincident_neighbours(
    part: &Part,
    raw: &RawOpening,
    surfaces: &NeighbourSurfaces,
    tolerance: f64,
    dsu: &mut DisjointFaces,
) -> Result<(), OpError> {
    let neighbours: Vec<FaceKey> = raw.neighbours.iter().copied().collect();
    for (i, &a) in neighbours.iter().enumerate() {
        for &b in &neighbours[i + 1..] {
            if dsu.find(a) == dsu.find(b) {
                continue;
            }
            let Some(sa) = surfaces.base(a) else {
                continue;
            };
            let Some(sb) = surfaces.base(b) else {
                continue;
            };
            let pair_tol = tolerance.max(sa.tolerance).max(sb.tolerance);
            let sample = boundary_sample_point(part, a, &raw.boundary_edges)?;
            let Some(same_direction) = surfaces_coincident(
                [a, b],
                [sa, sb],
                surfaces,
                sample,
                &raw.search_box,
                pair_tol,
            )?
            else {
                continue;
            };
            if !same_direction {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::OppositeSense,
                    faces: vec![a, b],
                });
            }
            if part.face(a)?.colour_or_part()? == part.face(b)?.colour_or_part()? {
                dsu.union(a, b);
            }
        }
    }
    Ok(())
}

/// Checks whether two neighbour surfaces are coincident over `search_box`, returning
/// `Some(same_direction)` when coincident (with outward normals compared at `sample`) or `None`
/// when not coincident.
fn surfaces_coincident(
    [a, b]: [FaceKey; 2],
    [sa, sb]: [&super::surfaces::PreparedSurface; 2],
    surfaces: &NeighbourSurfaces,
    sample: Point3,
    search_box: &Aabb<Vector3>,
    tolerance: f64,
) -> Result<Option<bool>, OpError> {
    if sa.surface.as_ref().same_geometry(&sb.surface.as_ref()) {
        return Ok(Some(outward_normals_agree(
            sample,
            sa.same_sense,
            &sa.surface,
            sb.same_sense,
            &sb.surface,
        )?));
    }
    let both_analytic =
        is_analytic(sa.surface.as_geometry()) && is_analytic(sb.surface.as_geometry());
    let mut ext_a = None;
    let mut ext_b = None;
    if !both_analytic {
        let on_base_b = sb
            .surface
            .project(&sample, None)
            .is_ok_and(|uv| (sb.surface.point(uv) - sample).length() <= tolerance);
        if !on_base_b {
            // Bounded non-analytic patches split across the removed face may not overlap on their
            // original domains; probe extended copies without marking either face as replaced.
            let Some(eb) = surfaces.try_extended_surface(b) else {
                return Ok(None);
            };
            let on_ext_b = eb
                .project(&sample, None)
                .is_ok_and(|uv| (eb.point(uv) - sample).length() <= tolerance);
            if !on_ext_b {
                return Ok(None);
            }
            ext_b = Some(eb);
            ext_a = surfaces.try_extended_surface(a);
        }
    }
    let probe_a = ext_a.as_ref().unwrap_or(&sa.surface);
    let probe_b = ext_b.as_ref().unwrap_or(&sb.surface);
    let hit = intersect::surfaces(probe_a, probe_b, search_box, tolerance).map_err(|_| {
        OpError::RemoveFailed {
            reason: RemoveReason::TraceFailed,
            faces: vec![a, b],
        }
    })?;
    if !hit.coincident {
        return Ok(None);
    }
    Ok(Some(outward_normals_agree(
        sample,
        sa.same_sense,
        probe_a,
        sb.same_sense,
        probe_b,
    )?))
}

fn boundary_sample_point(
    part: &Part,
    face: FaceKey,
    boundary_edges: &BTreeSet<EdgeKey>,
) -> Result<Point3, OpError> {
    let mut fallback = None;
    for c in part.face_record(face)?.loops().iter().flatten() {
        let edge_key = c.edge_key();
        if boundary_edges.contains(&edge_key) {
            let edge = part.edge_record(edge_key)?;
            let (u0, u1) = edge.range();
            return Ok(edge
                .curve_local()
                .point(golf_core::geometry::Umm(0.5 * (u0.0 + u1.0))));
        }
        if fallback.is_none() {
            fallback = Some(edge_key);
        }
    }
    let edge_key = fallback.ok_or(OpError::Invalid("a face with no edges"))?;
    let edge = part.edge_record(edge_key)?;
    let (u0, u1) = edge.range();
    Ok(edge
        .curve_local()
        .point(golf_core::geometry::Umm(0.5 * (u0.0 + u1.0))))
}

fn outward_normals_agree(
    sample: Point3,
    sense_a: bool,
    sa: &golf_core::geometry::Placed<Surface>,
    sense_b: bool,
    sb: &golf_core::geometry::Placed<Surface>,
) -> Result<bool, OpError> {
    let na = sa
        .outward_normal_at(sample, sense_a)
        .map_err(|_| OpError::Unsupported("a face with no normal at a point"))?;
    let nb = sb
        .outward_normal_at(sample, sense_b)
        .map_err(|_| OpError::Unsupported("a face with no normal at a point"))?;
    Ok(na.dot(nb) > 0.)
}

fn find_group_internal_edges(
    part: &Part,
    group_of: &BTreeMap<FaceKey, FaceKey>,
    removed: &BTreeSet<FaceKey>,
) -> Result<BTreeSet<EdgeKey>, OpError> {
    let mut internal = BTreeSet::new();
    for (&face_key, &group) in group_of {
        for c in part.face_record(face_key)?.loops().iter().flatten() {
            let e = c.edge_key();
            let beside = part.edge_faces(e)?;
            if beside.len() == 2
                && beside.iter().all(|f| !removed.contains(f))
                && beside.iter().all(|f| group_of.get(f) == Some(&group))
            {
                internal.insert(e);
            }
        }
    }
    Ok(internal)
}

fn finish_opening(
    part: &Part,
    raw: RawOpening,
    all_removed: &BTreeSet<FaceKey>,
    neighbour_loops: &BTreeMap<FaceKey, NeighbourLoops>,
    group_of: &BTreeMap<FaceKey, FaceKey>,
    group_internal_edges: &BTreeSet<EdgeKey>,
) -> Result<Opening, OpError> {
    // Collect boundary coedges from the neighbours' unseamed loops.
    let mut records = Vec::new();
    for &face_key in &raw.neighbours {
        let Some(nloops) = neighbour_loops.get(&face_key) else {
            continue;
        };
        for (loop_index, l) in nloops.loops.iter().enumerate() {
            for c in l {
                if !raw.boundary_edges.contains(&c.edge) {
                    continue;
                }
                let [v0, v1] = part.edge_record(c.edge)?.ends();
                let (start, end) = match c.reversed {
                    false => (v0, v1),
                    true => (v1, v0),
                };
                records.push(BoundaryEdgeRecord {
                    edge: c.edge,
                    reversed: c.reversed,
                    start,
                    end,
                    face: face_key,
                    loop_index,
                });
            }
        }
    }

    // Build topology-guided successor lookup on the removed side for pinch vertices.
    let next_map = build_boundary_successor_map(part, &raw.removed, &raw.boundary_edges)?;
    let cycle_indices = trace_cycles(&records, |edge, vertex| {
        next_map.get(&(edge, vertex)).copied()
    })?;

    // Order cycles deterministically by their lowest edge key.
    let mut cycles = Vec::with_capacity(cycle_indices.len());
    for idxs in cycle_indices {
        let coedges: Vec<BoundaryCoedge> = idxs
            .into_iter()
            .map(|idx| {
                let r = records[idx];
                let group = group_of.get(&r.face).copied().unwrap_or(r.face);
                BoundaryCoedge {
                    edge: r.edge,
                    reversed: r.reversed,
                    end: r.end,
                    face: r.face,
                    group,
                    loop_index: r.loop_index,
                }
            })
            .collect();
        let corners = find_corners(&coedges, |vertex, g_prev, g_next| {
            kept_edges_between(
                part,
                vertex,
                g_prev,
                g_next,
                all_removed,
                group_of,
                group_internal_edges,
            )
        })?;
        cycles.push(BoundaryCycle { coedges, corners });
    }
    cycles.sort_by_key(|c| c.coedges.iter().map(|bc| bc.edge).min());

    let groups = raw
        .neighbours
        .iter()
        .map(|f| group_of.get(f).copied().unwrap_or(*f))
        .collect();

    Ok(Opening {
        boundary_edges: raw.boundary_edges,
        groups,
        cycles,
        search_box: raw.search_box,
    })
}

/// For each boundary edge `e` ending at `v` on the neighbour side, walks around `v` across
/// internal edges of `removed` to find the unique boundary edge starting at `v` on the neighbour
/// side.
fn build_boundary_successor_map(
    part: &Part,
    removed: &BTreeSet<FaceKey>,
    boundary_edges: &BTreeSet<EdgeKey>,
) -> Result<BTreeMap<(EdgeKey, VertexKey), EdgeKey>, OpError> {
    // Map (removed_face, edge, starts_at_vertex) -> preceding coedge in that removed face's loop.
    let mut prev_in_face: BTreeMap<(FaceKey, EdgeKey, VertexKey), (EdgeKey, VertexKey)> =
        BTreeMap::new();
    let mut removed_face_of_boundary: BTreeMap<EdgeKey, FaceKey> = BTreeMap::new();

    for &f in removed {
        for l in part.face_record(f)?.loops() {
            let n = l.len();
            if n == 0 {
                continue;
            }
            for i in 0..n {
                let curr = &l[i];
                let prev = &l[(i + n - 1) % n];
                let [v0, v1] = part.edge_record(curr.edge_key())?.ends();
                let curr_start = if curr.reversed { v1 } else { v0 };
                let [pv0, pv1] = part.edge_record(prev.edge_key())?.ends();
                let prev_end = if prev.reversed { pv0 } else { pv1 };
                prev_in_face.insert(
                    (f, curr.edge_key(), curr_start),
                    (prev.edge_key(), prev_end),
                );
                if boundary_edges.contains(&curr.edge_key()) {
                    removed_face_of_boundary.insert(curr.edge_key(), f);
                }
            }
        }
    }

    let mut result = BTreeMap::new();
    for (&edge, &start_face) in &removed_face_of_boundary {
        let ends = part.edge_record(edge)?.ends();
        for vertex in ends {
            let Some(&(mut prev_edge, _)) = prev_in_face.get(&(start_face, edge, vertex)) else {
                continue;
            };
            let mut curr_face = start_face;
            let mut steps = 0usize;
            let limit = prev_in_face.len().max(1);
            while !boundary_edges.contains(&prev_edge) && steps <= limit {
                steps += 1;
                let beside = part.edge_faces(prev_edge)?;
                let Some(&next_face) = beside
                    .iter()
                    .find(|&&f| f != curr_face && removed.contains(&f))
                else {
                    break;
                };
                curr_face = next_face;
                let Some(&(next_prev, _)) = prev_in_face.get(&(curr_face, prev_edge, vertex))
                else {
                    break;
                };
                prev_edge = next_prev;
            }
            if boundary_edges.contains(&prev_edge) {
                result.insert((edge, vertex), prev_edge);
            }
        }
    }
    Ok(result)
}

/// Orders boundary edge records into closed cycles.
///
/// Uses `preferred_next(edge, vertex)` when multiple outgoing boundary edges leave `vertex`
/// (pinch vertices), falling back to the unique outgoing edge when unambiguous.
fn trace_cycles(
    records: &[BoundaryEdgeRecord],
    preferred_next: impl Fn(EdgeKey, VertexKey) -> Option<EdgeKey>,
) -> Result<Vec<Vec<usize>>, OpError> {
    let mut by_start: BTreeMap<VertexKey, Vec<usize>> = BTreeMap::new();
    for (i, r) in records.iter().enumerate() {
        by_start.entry(r.start).or_default().push(i);
    }

    // Order unused starts deterministically by edge key.
    let mut order: Vec<usize> = (0..records.len()).collect();
    order.sort_by_key(|&i| records[i].edge);

    let mut used = vec![false; records.len()];
    let mut cycles = Vec::new();
    for start_idx in order {
        if used[start_idx] {
            continue;
        }
        let mut cycle = Vec::new();
        let mut curr = start_idx;
        let cycle_start = records[start_idx].start;
        loop {
            used[curr] = true;
            cycle.push(curr);
            let at = records[curr].end;
            let candidates: Vec<usize> = by_start
                .get(&at)
                .into_iter()
                .flatten()
                .copied()
                .filter(|&i| !used[i])
                .collect();
            if candidates.is_empty() {
                if at != cycle_start {
                    return Err(OpError::RemoveFailed {
                        reason: RemoveReason::DoesNotClose,
                        faces: vec![records[curr].face],
                    });
                }
                break;
            }
            let next = if candidates.len() == 1 {
                if at == cycle_start
                    && preferred_next(records[curr].edge, at) == Some(records[start_idx].edge)
                {
                    break;
                }
                candidates[0]
            } else if let Some(pref) = preferred_next(records[curr].edge, at) {
                if at == cycle_start && pref == records[start_idx].edge {
                    break;
                }
                candidates
                    .iter()
                    .copied()
                    .find(|&i| records[i].edge == pref)
                    .ok_or_else(|| OpError::RemoveFailed {
                        reason: RemoveReason::Ambiguous,
                        faces: vec![records[curr].face],
                    })?
            } else {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::Ambiguous,
                    faces: vec![records[curr].face],
                });
            };
            curr = next;
        }
        cycles.push(cycle);
    }
    Ok(cycles)
}

/// Finds the kept edges incident to `vertex` whose two faces belong to groups `g_prev` and
/// `g_next`.
fn kept_edges_between(
    part: &Part,
    vertex: VertexKey,
    g_prev: FaceKey,
    g_next: FaceKey,
    all_removed: &BTreeSet<FaceKey>,
    group_of: &BTreeMap<FaceKey, FaceKey>,
    group_internal_edges: &BTreeSet<EdgeKey>,
) -> Result<Vec<EdgeKey>, OpError> {
    let mut found = Vec::new();
    for &e in part.vertex_edges(vertex)? {
        if group_internal_edges.contains(&e) {
            continue;
        }
        let beside = part.edge_faces(e)?;
        if beside.len() != 2 || beside.iter().any(|f| all_removed.contains(f)) {
            continue;
        }
        let mut it = beside.iter().copied();
        let (Some(fa), Some(fb)) = (it.next(), it.next()) else {
            continue;
        };
        let ga = group_of.get(&fa).copied().unwrap_or(fa);
        let gb = group_of.get(&fb).copied().unwrap_or(fb);
        if (ga == g_prev && gb == g_next) || (ga == g_next && gb == g_prev) {
            found.push(e);
        }
    }
    Ok(found)
}

/// Extracts corners on a cycle where the neighbour group changes. Allows either one kept edge
/// between the two groups (3-face corner) or zero kept edges (4-face corner where the two groups'
/// surfaces meet at `vertex`); more than one kept edge is refused as ambiguous.
fn find_corners(
    coedges: &[BoundaryCoedge],
    kept_between: impl Fn(VertexKey, FaceKey, FaceKey) -> Result<Vec<EdgeKey>, OpError>,
) -> Result<Vec<Corner>, OpError> {
    let n = coedges.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    let mut corners = Vec::new();
    for prev_index in 0..n {
        let next_index = (prev_index + 1) % n;
        let prev = &coedges[prev_index];
        let next = &coedges[next_index];
        if prev.group == next.group {
            continue;
        }
        let vertex = prev.end;
        let kept = kept_between(vertex, prev.group, next.group)?;
        let kept_edge = match kept.len() {
            0 => None,
            1 => Some(kept[0]),
            _ => {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::Ambiguous,
                    faces: vec![prev.face, next.face],
                });
            }
        };
        corners.push(Corner {
            vertex,
            prev_group: prev.group,
            next_group: next.group,
            kept_edge,
        });
    }
    Ok(corners)
}

#[cfg(test)]
mod tests {
    use golf_core::part::Part;

    use super::*;

    fn synthetic_keys(count: usize) -> (Vec<FaceKey>, Vec<EdgeKey>, Vec<VertexKey>) {
        // Build a small valid cuboid and harvest distinct keys, or build enough faces/edges/verts.
        let (part, _) = crate::cuboid(10., 10., 10.).expect("cuboid builds");
        let faces: Vec<FaceKey> = part.faces().map(|(k, _)| k).take(count).collect();
        let edges: Vec<EdgeKey> = part.edges().map(|(k, _)| k).take(count).collect();
        let verts: Vec<VertexKey> = part.vertices().map(|(k, _)| k).take(count).collect();
        (faces, edges, verts)
    }

    #[test]
    fn trace_cycles_orders_simple_and_pinched_cycles() {
        let (faces, edges, verts) = synthetic_keys(6);
        // Figure-8 pinch at verts[0]: cycle A = e0 (v0->v1), e1 (v1->v0);
        // cycle B = e2 (v0->v2), e3 (v2->v0).
        let records = vec![
            BoundaryEdgeRecord {
                edge: edges[0],
                reversed: false,
                start: verts[0],
                end: verts[1],
                face: faces[0],
                loop_index: 0,
            },
            BoundaryEdgeRecord {
                edge: edges[1],
                reversed: false,
                start: verts[1],
                end: verts[0],
                face: faces[1],
                loop_index: 0,
            },
            BoundaryEdgeRecord {
                edge: edges[2],
                reversed: false,
                start: verts[0],
                end: verts[2],
                face: faces[2],
                loop_index: 0,
            },
            BoundaryEdgeRecord {
                edge: edges[3],
                reversed: false,
                start: verts[2],
                end: verts[0],
                face: faces[3],
                loop_index: 0,
            },
        ];
        let pref = |edge: EdgeKey, v: VertexKey| -> Option<EdgeKey> {
            if v == verts[0] {
                if edge == edges[1] {
                    return Some(edges[0]);
                }
                if edge == edges[3] {
                    return Some(edges[2]);
                }
            }
            None
        };
        let cycles = trace_cycles(&records, pref).expect("pinched cycles trace cleanly");
        assert_eq!(cycles.len(), 2);
        assert_eq!(cycles[0], vec![0, 1]);
        assert_eq!(cycles[1], vec![2, 3]);
    }

    #[test]
    fn find_corners_skips_same_group_allows_four_face_and_refuses_duplicate_kept_edge() {
        let (faces, edges, verts) = synthetic_keys(6);
        let coedges = vec![
            BoundaryCoedge {
                edge: edges[0],
                reversed: false,
                end: verts[1],
                face: faces[0],
                group: faces[0],
                loop_index: 0,
            },
            BoundaryCoedge {
                edge: edges[1],
                reversed: false,
                end: verts[2],
                face: faces[1],
                group: faces[0], // same coincident group as faces[0]
                loop_index: 0,
            },
            BoundaryCoedge {
                edge: edges[2],
                reversed: false,
                end: verts[0],
                face: faces[2],
                group: faces[2],
                loop_index: 0,
            },
        ];

        // Unique kept edge at both group transitions (verts[2] and verts[0]); verts[1] skipped.
        let corners = find_corners(&coedges, |v, _, _| {
            if v == verts[2] {
                Ok(vec![edges[4]])
            } else {
                Ok(vec![edges[5]])
            }
        })
        .expect("two corners found");
        assert_eq!(corners.len(), 2);
        assert_eq!(corners[0].vertex, verts[2]);
        assert_eq!(corners[0].kept_edge, Some(edges[4]));
        assert_eq!(corners[1].vertex, verts[0]);
        assert_eq!(corners[1].kept_edge, Some(edges[5]));

        // Zero kept edges at a 4-face corner yields `kept_edge: None`.
        let four_face = find_corners(&coedges, |_, _, _| Ok(Vec::new()))
            .expect("4-face corners without a kept edge are allowed");
        assert_eq!(four_face.len(), 2);
        assert!(four_face.iter().all(|c| c.kept_edge.is_none()));

        // Two kept edges at verts[2] refuses as Ambiguous.
        let dup = find_corners(&coedges, |_, _, _| Ok(vec![edges[4], edges[5]]));
        assert_eq!(
            dup.expect_err("duplicate kept edges refuse"),
            OpError::RemoveFailed {
                reason: RemoveReason::Ambiguous,
                faces: vec![faces[1], faces[2]],
            }
        );
    }

    #[test]
    fn analyse_cuboid_one_face_produces_one_opening_with_four_corners() {
        let (part, _) = crate::cuboid(10., 10., 10.).expect("cuboid builds");
        let face = part.faces().next().expect("cuboid has faces").0;
        let body = analyse(&part, &[face], golf_core::part::BASE_TOLERANCE)
            .expect("single cuboid face analyses");
        assert_eq!(body.openings.len(), 1);
        assert_eq!(body.openings[0].cycles.len(), 1);
        assert_eq!(body.openings[0].cycles[0].coedges.len(), 4);
        assert_eq!(body.openings[0].cycles[0].corners.len(), 4);
        assert_eq!(body.openings[0].groups.len(), 4);
    }

    #[test]
    fn analyse_empty_selection_refuses_invalid() {
        let part = Part::new().expect("empty part creates");
        assert_eq!(
            analyse(&part, &[], golf_core::part::BASE_TOLERANCE).err(),
            Some(OpError::Invalid("no faces to remove"))
        );
    }
}
