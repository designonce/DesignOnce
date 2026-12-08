/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use serde::Deserialize;
use serde::Serialize;

use super::*;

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
    crate::geometry::Key::from_parts(i, v).ok_or(ContextError::Failed)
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
        mut mesh: impl FnMut(
            crate::geometry::Entity,
            crate::part::MeshValue,
        ) -> Result<(), crate::part::OperationError>,
    ) -> Result<Self, crate::part::OperationError> {
        if let Some(cache) = cache {
            let edges = cache
                .edges
                .iter()
                .map(|(key, row)| (crate::geometry::Entity::Edge(key), &row.parameters));
            let faces = cache
                .faces
                .iter()
                .map(|(key, row)| (crate::geometry::Entity::Face(key), &row.mesh));
            for (entity, cell) in edges.chain(faces) {
                let value = cell.0.read().map_err(|_| ContextError::Poisoned)?.clone();
                if let Some(value) = value {
                    mesh(entity, value)?;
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
        })
    }

    pub(in crate::part) fn restore(
        self,
        cache: &mut CacheOwner,
        part: &crate::part::Part,
    ) -> Result<PartBounds, ContextError> {
        for EdgeRow { key: k, bounds } in self.edges {
            let e = cache
                .edges
                .get_mut(read_key(k)?)
                .ok_or(ContextError::Failed)?;
            e.bounds
                .set(bounds.map(|(b, proven)| EdgeBounds {
                    aabb: decode(b),
                    proven,
                }))
                .map_err(|_| ContextError::Failed)?;
        }
        for row in self.faces {
            let f = &mut cache
                .faces
                .get_mut(read_key(row.key)?)
                .ok_or(ContextError::Failed)?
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
                    .ok_or(ContextError::Failed)?;
                *cache.shells.get_mut(shell).ok_or(ContextError::Failed)? = OnceLock::from(tree);
            }
        }
        Ok(PartBounds(match self.placed {
            HeldBounds::Cold => Default::default(),
            HeldBounds::Empty => once_cell::sync::OnceCell::with_value(None),
            HeldBounds::Bounds(b) => once_cell::sync::OnceCell::with_value(Some(decode(b))),
        }))
    }
}
