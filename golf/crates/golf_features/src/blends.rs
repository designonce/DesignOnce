/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::CurveKind;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::part::Part;
use golf_ops::blends::FilletChain;
use golf_ops::blends::FilletKind;
use golf_ops::blends::SMOOTH_ANGLE;
use golf_ops::blends::WHOLE_TURN;
use golf_ops::blends::is_fillet_end;

use crate::Chamfer;
use crate::EDGE_ANGLE;
use crate::EDGE_RADIUS;
use crate::FeatureError;
use crate::Hints;
use crate::Skipped;

/// Minimum angular sweep, in radians, for a cylindrical fillet face to count as a half cylinder.
/// Half-cylinder chains stay standalone groups and never join another group. Design value, not
/// rounding.
const HALF_CYLINDER_SWEEP: f64 = PI - SMOOTH_ANGLE;

/// A connected group of blend faces: fillet chains, chamfers, and joining corner or chamfer
/// patches.
#[derive(Clone, Debug, PartialEq)]
pub struct Blend {
    /// Indices into [`Machined::fillets`](crate::Machined::fillets), in ascending order.
    pub fillets: Vec<usize>,
    /// Indices into [`Machined::chamfers`](crate::Machined::chamfers), in ascending order.
    pub chamfers: Vec<usize>,
    /// Joining corner patches and fillet-end faces that are neither a fillet nor a chamfer, in
    /// key order.
    pub others: Vec<FaceKey>,
    /// Every face of the group, in key order.
    pub faces: Vec<FaceKey>,
}

struct SkippedLog<'a> {
    skipped: &'a mut Vec<Skipped>,
    seen: BTreeMap<Entity, Vec<FeatureError>>,
}

impl<'a> SkippedLog<'a> {
    fn new(skipped: &'a mut Vec<Skipped>) -> Self {
        let mut seen: BTreeMap<Entity, Vec<FeatureError>> = BTreeMap::new();
        for item in skipped.iter() {
            seen.entry(item.entity)
                .or_default()
                .push(item.error.clone());
        }
        Self { skipped, seen }
    }

    fn push(&mut self, entity: Entity, error: FeatureError) {
        let errors = self.seen.entry(entity).or_default();
        if !errors.contains(&error) {
            errors.push(error.clone());
            self.skipped.push(Skipped { entity, error });
        }
    }
}

fn is_whole_turn(part: &Part, face: FaceKey, skipped: &mut SkippedLog<'_>) -> Option<bool> {
    let query = match part.face(face) {
        Ok(q) => q,
        Err(error) => {
            skipped.push(Entity::Face(face), error.into());
            return None;
        }
    };
    match query.record().surface_local().geometry.as_ref() {
        Surface::Cone(_) | Surface::Torus(_) => match query.angular_range() {
            Ok(Some(sweep)) => Some(sweep + WHOLE_TURN > TAU),
            Ok(None) => Some(false),
            Err(error) => {
                skipped.push(Entity::Face(face), error.into());
                None
            }
        },
        Surface::Sphere(_) => Some(query.record().loops().is_empty()),
        Surface::Nurbs(_) => Some(false),
        _ => None,
    }
}

fn edge_is_fillet_end(
    part: &Part,
    fillet_face: FaceKey,
    kind: FilletKind,
    edge: EdgeKey,
    cache: &mut BTreeMap<(FaceKey, EdgeKey), bool>,
    skipped: &mut SkippedLog<'_>,
) -> bool {
    if let Some(&yes) = cache.get(&(fillet_face, edge)) {
        return yes;
    }
    let yes = match is_fillet_end(part, fillet_face, kind, edge) {
        Ok(yes) => yes,
        Err(error) => {
            skipped.push(Entity::Edge(edge), error.into());
            false
        }
    };
    cache.insert((fillet_face, edge), yes);
    yes
}

fn edge_is_line(part: &Part, edge: EdgeKey, skipped: &mut SkippedLog<'_>) -> bool {
    match part.edge_record(edge) {
        Ok(record) => record.shape(EDGE_ANGLE, EDGE_RADIUS).0 == CurveKind::Line,
        Err(error) => {
            skipped.push(Entity::Edge(edge), error.into());
            false
        }
    }
}

fn is_nurbs(part: &Part, face: FaceKey) -> bool {
    part.face_record(face)
        .is_ok_and(|record| matches!(record.surface_local().geometry.as_ref(), Surface::Nurbs(_)))
}

fn is_cone_or_nurbs(part: &Part, face: FaceKey) -> bool {
    part.face_record(face).is_ok_and(|record| {
        matches!(
            record.surface_local().geometry.as_ref(),
            Surface::Cone(_) | Surface::Nurbs(_)
        )
    })
}

fn is_patch_surface(part: &Part, face: FaceKey) -> bool {
    part.face_record(face).is_ok_and(|record| {
        matches!(
            record.surface_local().geometry.as_ref(),
            Surface::Cone(_) | Surface::Nurbs(_) | Surface::Sphere(_) | Surface::Torus(_)
        )
    })
}

fn is_plane(part: &Part, face: FaceKey) -> bool {
    part.face_record(face)
        .is_ok_and(|record| matches!(record.surface_local().geometry.as_ref(), Surface::Plane(_)))
}

/// Groups fillet chains, chamfers, and joining corner or chamfer patches into connected blend
/// groups, ordered by each group's first face key.
pub(crate) fn blends(
    part: &Part,
    hints: &Hints,
    fillets: &[FilletChain],
    chamfers: &[Chamfer],
    skipped: &mut Vec<Skipped>,
) -> Vec<Blend> {
    let mut skipped_log = SkippedLog::new(skipped);
    let mut fillet_end_cache: BTreeMap<(FaceKey, EdgeKey), bool> = BTreeMap::new();

    let fillet_info: BTreeMap<FaceKey, (FilletKind, Option<f64>)> = hints
        .concave_fillets
        .iter()
        .chain(&hints.convex_fillets)
        .map(|f| (f.face, (f.kind, f.sweep)))
        .collect();

    let mut standalone: Vec<Blend> = Vec::new();
    let mut active_fillet_face: BTreeMap<FaceKey, usize> = BTreeMap::new();
    let mut active_fillet_chains: Vec<usize> = Vec::new();
    let mut all_fillet_faces: BTreeSet<FaceKey> = BTreeSet::new();

    for (chain_idx, chain) in fillets.iter().enumerate() {
        all_fillet_faces.extend(chain.faces.iter().copied());
        let has_half_cylinder = chain.faces.iter().any(|face| {
            fillet_info.get(face).is_some_and(|&(kind, sweep)| {
                matches!(kind, FilletKind::Cylindrical { .. })
                    && sweep.is_some_and(|s| s >= HALF_CYLINDER_SWEEP)
            })
        });
        if has_half_cylinder {
            standalone.push(Blend {
                fillets: vec![chain_idx],
                chamfers: Vec::new(),
                others: Vec::new(),
                faces: chain.faces.clone(),
            });
        } else {
            active_fillet_chains.push(chain_idx);
            for &face in &chain.faces {
                active_fillet_face.insert(face, chain_idx);
            }
        }
    }

    let mut chamfer_face: BTreeMap<FaceKey, usize> = BTreeMap::new();
    for (chamfer_idx, chamfer) in chamfers.iter().enumerate() {
        for cf in &chamfer.faces {
            chamfer_face.insert(cf.face, chamfer_idx);
        }
    }

    // Active seeds enter the union-find pool. Every reported fillet face (including standalone
    // half-cylinder chains) and every chamfer face is excluded from fillet-end and patch
    // candidates so reported blend groups stay pairwise disjoint.
    let mut seeds: BTreeSet<FaceKey> = BTreeSet::new();
    seeds.extend(active_fillet_face.keys().copied());
    seeds.extend(chamfer_face.keys().copied());

    let mut non_patch_faces: BTreeSet<FaceKey> = BTreeSet::new();
    non_patch_faces.extend(&all_fillet_faces);
    non_patch_faces.extend(chamfer_face.keys().copied());

    // Build face adjacency solely from `hints.joins` (missing edges count as unknown and join
    // nothing).
    let mut adj: BTreeMap<FaceKey, Vec<(EdgeKey, FaceKey, bool)>> = BTreeMap::new();
    for (&edge, join) in &hints.joins {
        let [a, b] = join.faces;
        let smooth = join.dihedral.is_smooth();
        adj.entry(a).or_default().push((edge, b, smooth));
        adj.entry(b).or_default().push((edge, a, smooth));
    }

    // Fillet ends: admitted before patches so patches may grow from them.
    let mut fillet_ends: BTreeSet<FaceKey> = BTreeSet::new();
    for (face, _) in part.faces() {
        if non_patch_faces.contains(&face) || !is_cone_or_nurbs(part, face) {
            continue;
        }
        let Some(links) = adj.get(&face) else {
            continue;
        };
        let meets_fillet_end_sharp = links.iter().any(|&(edge, other, smooth)| {
            !smooth
                && active_fillet_face.contains_key(&other)
                && fillet_info.get(&other).is_some_and(|&(kind, _)| {
                    edge_is_fillet_end(
                        part,
                        other,
                        kind,
                        edge,
                        &mut fillet_end_cache,
                        &mut skipped_log,
                    )
                })
        });
        if !meets_fillet_end_sharp {
            continue;
        }
        let continues_smooth = links.iter().any(|&(edge, other, smooth)| {
            smooth
                && (chamfer_face.contains_key(&other)
                    || is_cone_or_nurbs(part, other)
                    || (is_plane(part, other) && edge_is_line(part, edge, &mut skipped_log)))
        });
        if !continues_smooth {
            continue;
        }
        if is_whole_turn(part, face, &mut skipped_log) == Some(false) {
            fillet_ends.insert(face);
        }
    }

    // Patches: fixed-point expansion across smooth edges.
    let mut patches: BTreeSet<FaceKey> = BTreeSet::new();
    let candidate_patches: Vec<FaceKey> = part
        .faces()
        .map(|(face, _)| face)
        .filter(|&face| {
            !non_patch_faces.contains(&face)
                && !fillet_ends.contains(&face)
                && is_patch_surface(part, face)
                && adj.contains_key(&face)
        })
        .collect();
    let mut whole_turn_cache: BTreeMap<FaceKey, Option<bool>> = BTreeMap::new();

    // A non-seed NURBS face meeting two or more distinct non-half-cylinder fillet chains across
    // smooth edges (side or end) joins as a patch, and further patches grow from it below.
    for &face in &candidate_patches {
        if !is_nurbs(part, face) {
            continue;
        }
        let mut smooth_fillet_chains = BTreeSet::new();
        for &(_, other, smooth) in &adj[&face] {
            if smooth && let Some(&chain_idx) = active_fillet_face.get(&other) {
                smooth_fillet_chains.insert(chain_idx);
            }
        }
        if smooth_fillet_chains.len() >= 2 {
            let whole = *whole_turn_cache
                .entry(face)
                .or_insert_with(|| is_whole_turn(part, face, &mut skipped_log));
            if whole == Some(false) {
                patches.insert(face);
            }
        }
    }

    loop {
        let mut added = false;
        for &face in &candidate_patches {
            if patches.contains(&face) {
                continue;
            }
            let links = &adj[&face];
            let joins_smooth = links.iter().any(|&(edge, other, smooth)| {
                if !smooth {
                    return false;
                }
                if chamfer_face.contains_key(&other)
                    || fillet_ends.contains(&other)
                    || patches.contains(&other)
                {
                    return true;
                }
                active_fillet_face.contains_key(&other)
                    && fillet_info.get(&other).is_some_and(|&(kind, _)| {
                        edge_is_fillet_end(
                            part,
                            other,
                            kind,
                            edge,
                            &mut fillet_end_cache,
                            &mut skipped_log,
                        )
                    })
            });
            if !joins_smooth {
                continue;
            }
            let whole = *whole_turn_cache
                .entry(face)
                .or_insert_with(|| is_whole_turn(part, face, &mut skipped_log));
            if whole == Some(false) {
                patches.insert(face);
                added = true;
            }
        }
        if !added {
            break;
        }
    }

    // Connected components over active fillet chains, chamfers, fillet ends, and patches.
    let mut pool: BTreeSet<FaceKey> = BTreeSet::new();
    pool.extend(&seeds);
    pool.extend(&fillet_ends);
    pool.extend(&patches);

    // Map every pool face to a deterministic index for union-find.
    let pool_faces: Vec<FaceKey> = pool.iter().copied().collect();
    let face_to_idx: BTreeMap<FaceKey, usize> = pool_faces
        .iter()
        .enumerate()
        .map(|(i, &f)| (f, i))
        .collect();
    let mut parent: Vec<usize> = (0..pool_faces.len()).collect();

    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    fn union(parent: &mut [usize], a: usize, b: usize) {
        let ra = find(parent, a);
        let rb = find(parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    }

    // Unit rule: all faces of one active fillet chain or one chamfer stay together.
    for &chain_idx in &active_fillet_chains {
        let faces = &fillets[chain_idx].faces;
        if let Some(&first) = faces.first() {
            let root = face_to_idx[&first];
            for &face in &faces[1..] {
                union(&mut parent, root, face_to_idx[&face]);
            }
        }
    }
    for chamfer in chamfers {
        if let Some(first) = chamfer.faces.first() {
            let root = face_to_idx[&first.face];
            for cf in &chamfer.faces[1..] {
                union(&mut parent, root, face_to_idx[&cf.face]);
            }
        }
    }

    // Edge join rule: smooth edges, or any edge where one side is an active fillet face.
    for (idx_a, &a) in pool_faces.iter().enumerate() {
        let Some(links) = adj.get(&a) else {
            continue;
        };
        let a_is_fillet = active_fillet_face.contains_key(&a);
        for &(_, b, smooth) in links {
            if b <= a {
                continue;
            }
            let Some(&idx_b) = face_to_idx.get(&b) else {
                continue;
            };
            if smooth || a_is_fillet || active_fillet_face.contains_key(&b) {
                union(&mut parent, idx_a, idx_b);
            }
        }
    }

    let mut components: BTreeMap<usize, Vec<FaceKey>> = BTreeMap::new();
    for (idx, &face) in pool_faces.iter().enumerate() {
        let root = find(&mut parent, idx);
        components.entry(root).or_default().push(face);
    }

    let mut groups = standalone;
    for faces in components.into_values() {
        let chain_indices: Vec<usize> = faces
            .iter()
            .filter_map(|f| active_fillet_face.get(f).copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let chamfer_indices: Vec<usize> = faces
            .iter()
            .filter_map(|f| chamfer_face.get(f).copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if chain_indices.is_empty() && chamfer_indices.is_empty() {
            continue;
        }
        let others: Vec<FaceKey> = faces
            .iter()
            .copied()
            .filter(|f| !seeds.contains(f))
            .collect();
        groups.push(Blend {
            fillets: chain_indices,
            chamfers: chamfer_indices,
            others,
            faces,
        });
    }

    groups.sort_by_key(|b| b.faces.first().copied());
    groups
}
