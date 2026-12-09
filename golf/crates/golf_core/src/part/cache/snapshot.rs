/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Error;
use golf_spaces::RecordEventIndex;
use golf_spaces::RecordEventTable;
use golf_spaces::Toleranced;
use serde::Deserialize;
use serde::Serialize;

use super::*;
use crate::mesh::Tolerance;
use crate::part::OperationError;

/// A part's cached values (bounds, face domains and meshes) in a form that can be saved, from
/// [`Part::snapshot_caches`](crate::part::Part::snapshot_caches) and given back to
/// [`Part::restore_snapshot_caches`](crate::part::Part::restore_snapshot_caches).
#[derive(Debug, Serialize, Deserialize)]
pub struct PartCacheSnapshot {
    pub(in crate::part) domains: Option<Vec<([u32; 2], crate::geometry::DomainCacheSnapshot)>>,
    placed: HeldBounds,
    trees: Vec<(ShellMembers, Arc<Bvh<Vector3>>)>,
    edges: Vec<EdgeRow>,
    faces: Vec<FaceRow>,
    edge_plans: Vec<([u32; 2], [Option<SavedEdgePlan>; 2])>,
    face_meshes: Vec<([u32; 2], Kept<KeptFaceMesh>)>,
}

/// An edge plan, with its record's events saved as indexes into the snapshot's event table.
#[derive(Debug, Serialize, Deserialize)]
struct SavedEdgePlan {
    tolerance: Tolerance,
    range: (f64, f64),
    points: Vec<f64>,
    error: Error,
    events: Vec<usize>,
}

impl SavedEdgePlan {
    fn capture(plan: &EdgePlan, events: &mut RecordEventIndex) -> Self {
        Self {
            tolerance: plan.tolerance,
            range: plan.range,
            points: plan.params.value.clone(),
            error: plan.params.error,
            events: events.capture(&plan.params.record),
        }
    }

    fn restore(self, events: &RecordEventTable) -> Result<EdgePlan, OperationError> {
        Ok(EdgePlan {
            tolerance: self.tolerance,
            range: self.range,
            params: Toleranced {
                value: self.points,
                error: self.error,
                record: events.restore(&self.events)?,
            },
        })
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum ShellMembers {
    Faces(Vec<[u32; 2]>),
    Wire(Vec<[u32; 2]>),
    Point([u32; 2]),
}

impl ShellMembers {
    fn of(shell: &Shell) -> Self {
        match shell.contents() {
            crate::geometry::ShellContents::Faces(faces) => {
                Self::Faces(faces.iter().map(|v| key(v.key)).collect())
            }
            crate::geometry::ShellContents::Wire(edges) => {
                Self::Wire(edges.iter().map(|v| key(v.key)).collect())
            }
            crate::geometry::ShellContents::Point(vertex) => Self::Point(key(vertex.key)),
        }
    }
}

type BoxValues = [[f64; 3]; 2];

#[derive(Debug, Serialize, Deserialize)]
enum HeldBounds {
    Cold,
    Empty,
    Bounds(BoxValues),
}

#[derive(Debug, Serialize, Deserialize)]
struct EdgeRow {
    key: [u32; 2],
    bounds: Option<(BoxValues, bool)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct FaceRow {
    key: [u32; 2],
    bounds: Option<BoxValues>,
    tight_bounds: Option<BoxValues>,
    measure: Option<crate::geometry::FaceMeasure>,
    leaves: Option<Arc<crate::geometry::FaceLeaves>>,
    edges: Option<Vec<[u32; 2]>>,
}

fn key<T>(k: crate::geometry::Key<T>) -> [u32; 2] {
    [k.index(), k.version()]
}

fn read_key<T>([i, v]: [u32; 2]) -> Result<crate::geometry::Key<T>, ContextError> {
    crate::geometry::Key::from_parts(i, v).ok_or(ContextError::Inconsistent)
}

fn encode(b: Aabb<Vector3>) -> BoxValues {
    [b.min.to_array(), b.max.to_array()]
}

fn decode([min, max]: BoxValues) -> Aabb<Vector3> {
    Aabb {
        min: Vector3::from_array(min),
        max: Vector3::from_array(max),
    }
}

impl PartCacheSnapshot {
    pub(in crate::part) fn capture(
        cache: Option<&CacheOwner>,
        bounds: &PartBounds,
        part: &crate::part::Part,
        events: &mut RecordEventIndex,
    ) -> Result<Self, OperationError> {
        let mut edge_plans = Vec::new();
        let mut face_meshes = Vec::new();
        if let Some(cache) = cache {
            for (k, row) in cache.edges.iter() {
                let plans = row.plans.read()?;
                if !plans.is_empty() {
                    let saved = [&plans.base, &plans.refined]
                        .map(|plan| plan.as_deref().map(|p| SavedEdgePlan::capture(p, events)));
                    edge_plans.push((key(k), saved));
                }
            }
            for (k, row) in cache.faces.iter() {
                let meshes = row.meshes.read()?;
                if !meshes.is_empty() {
                    face_meshes.push((key(k), meshes));
                }
            }
        }
        let placed = match bounds.0.get() {
            None => HeldBounds::Cold,
            Some(None) => HeldBounds::Empty,
            Some(Some(b)) => HeldBounds::Bounds(encode(*b)),
        };
        let edges = cache
            .into_iter()
            .flat_map(|c| c.edges.iter())
            .filter_map(|(k, e)| {
                e.bounds.get().map(|v| EdgeRow {
                    key: key(k),
                    bounds: v.map(|b| (encode(b.aabb), b.proven)),
                })
            })
            .collect();
        let faces = cache
            .into_iter()
            .flat_map(|c| c.faces.iter())
            .filter_map(|(k, f)| {
                let v = &f.values;
                let bounds = v.bounds.get().copied().map(encode);
                let tight_bounds = v.tight_bounds.get().copied().map(encode);
                let edges = v.edges.get().map(|e| e.iter().copied().map(key).collect());
                let measure = v.measure();
                let leaves = v.leaves.get().cloned();
                (bounds.is_some()
                    || tight_bounds.is_some()
                    || edges.is_some()
                    || measure.is_some()
                    || leaves.is_some())
                .then_some(FaceRow {
                    key: key(k),
                    bounds,
                    tight_bounds,
                    edges,
                    measure,
                    leaves,
                })
            })
            .collect();
        let trees = part
            .shells()
            .filter_map(|(k, s)| {
                let tree = cache?.shells.get(k)?.get()?;
                Some((ShellMembers::of(s), tree.clone()))
            })
            .collect();
        Ok(Self {
            domains: None,
            placed,
            edges,
            faces,
            trees,
            edge_plans,
            face_meshes,
        })
    }

    pub(in crate::part) fn restore(
        self,
        cache: &mut CacheOwner,
        part: &crate::part::Part,
        events: &RecordEventTable,
    ) -> Result<PartBounds, OperationError> {
        for EdgeRow { key: k, bounds } in self.edges {
            let e = cache
                .edges
                .get_mut(read_key(k)?)
                .ok_or(ContextError::Inconsistent)?;
            e.bounds
                .set(bounds.map(|(b, proven)| EdgeBounds {
                    aabb: decode(b),
                    proven,
                }))
                .map_err(|_| ContextError::Inconsistent)?;
        }
        for row in self.faces {
            let f = &mut cache
                .faces
                .get_mut(read_key(row.key)?)
                .ok_or(ContextError::Inconsistent)?
                .values;
            if let Some(m) = row.measure {
                f.restore_measure(m);
            }
            if let Some(l) = row.leaves {
                f.leaves = OnceLock::from(l);
            }
            if let Some(b) = row.bounds {
                f.bounds = OnceLock::from(decode(b));
            }
            if let Some(b) = row.tight_bounds {
                f.tight_bounds = OnceLock::from(decode(b));
            }
            if let Some(keys) = row.edges {
                f.edges = OnceLock::from(Arc::new(
                    keys.into_iter()
                        .map(read_key)
                        .collect::<Result<Vec<_>, _>>()?,
                ));
            }
        }
        for (k, saved) in self.edge_plans {
            let [base, refined] =
                saved.map(|plan| plan.map(|p| p.restore(events).map(Arc::new)).transpose());
            let row = cache
                .edges
                .get_mut(read_key(k)?)
                .ok_or(ContextError::Inconsistent)?;
            row.plans = MeshCell::from(Kept {
                base: base?,
                refined: refined?,
            });
        }
        for (k, meshes) in self.face_meshes {
            let row = cache
                .faces
                .get_mut(read_key(k)?)
                .ok_or(ContextError::Inconsistent)?;
            row.meshes = MeshCell::from(meshes);
        }
        if !self.trees.is_empty() {
            // A restored shell can have a new key. BVH items index its ordered faces.
            let mut shells = std::collections::BTreeMap::<_, Vec<_>>::new();
            for (k, shell) in part.shells() {
                shells.entry(ShellMembers::of(shell)).or_default().push(k);
            }
            for (faces, tree) in self.trees {
                let shell = shells
                    .get_mut(&faces)
                    .and_then(Vec::pop)
                    .ok_or(ContextError::Inconsistent)?;
                *cache
                    .shells
                    .get_mut(shell)
                    .ok_or(ContextError::Inconsistent)? = OnceLock::from(tree);
            }
        }
        Ok(PartBounds(match self.placed {
            HeldBounds::Cold => Default::default(),
            HeldBounds::Empty => once_cell::sync::OnceCell::with_value(None),
            HeldBounds::Bounds(b) => once_cell::sync::OnceCell::with_value(Some(decode(b))),
        }))
    }
}
