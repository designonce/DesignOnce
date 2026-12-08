/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::RwLock;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Vector3;

use crate::geometry::AccessError;
use crate::geometry::ContextError;
use crate::geometry::Edge;
use crate::geometry::EdgeBounds;
use crate::geometry::EdgeHandle;
use crate::geometry::EdgeKey;
use crate::geometry::Face;
use crate::geometry::FaceKey;
use crate::geometry::FacePrepared;
use crate::geometry::FaceValues;
use crate::geometry::SecondaryMap;
use crate::geometry::Shell;
use crate::geometry::ShellKey;
use crate::geometry::VertexHandle;
use crate::geometry::VertexKey;
use crate::part::checked::EdgeAffected;
use crate::part::checked::FaceAffected;
use crate::part::checked::ShellAffected;
use crate::part::context::PartContext;

#[derive(Clone, Debug, Default)]
pub(in crate::part) struct CacheOwner {
    edges: SecondaryMap<Edge, EdgeValues>,
    faces: SecondaryMap<Face, FaceEntry>,
    shells: SecondaryMap<Shell, OnceLock<Arc<Bvh<Vector3>>>>,
}

#[derive(Debug, Default, Clone)]
struct EdgeValues {
    bounds: OnceLock<Option<EdgeBounds>>,
    parameters: MeshCell,
}

#[derive(Debug, Clone, Default)]
struct FaceEntry {
    values: FaceValues,
    mesh: MeshCell,
}

#[derive(Debug, Default)]
struct MeshCell(RwLock<Option<MeshValue>>);

impl Clone for MeshCell {
    fn clone(&self) -> Self {
        Self(RwLock::new(
            self.0
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        ))
    }
}

#[derive(Debug, Default)]
pub(in crate::part) struct PartBounds(once_cell::sync::OnceCell<Option<Aabb<Vector3>>>);

impl PartBounds {
    pub(in crate::part) fn get(
        &self,
        origin: &PartContext,
        make: impl FnOnce() -> Result<Option<Aabb<Vector3>>, AccessError>,
    ) -> Result<Option<Aabb<Vector3>>, AccessError> {
        if !origin.is_valid() {
            return Err(ContextError::Aborted.into());
        }
        let value = *self.0.get_or_try_init(make)?;
        if !origin.is_valid() {
            return Err(ContextError::Aborted.into());
        }
        Ok(value)
    }

    pub(in crate::part) fn holds(&self, origin: &PartContext) -> bool {
        origin.is_valid() && self.0.get().is_some()
    }
}

impl CacheOwner {
    pub(in crate::part) fn prepared(
        edges: impl Iterator<Item = EdgeKey>,
        faces: impl Iterator<Item = FaceKey>,
        shells: impl Iterator<Item = ShellKey>,
    ) -> Self {
        Self {
            edges: edges.map(|key| (key, EdgeValues::default())).collect(),
            faces: faces.map(|key| (key, FaceEntry::default())).collect(),
            shells: shells.map(|key| (key, OnceLock::new())).collect(),
        }
    }

    pub(in crate::part) fn clear_shell_trees(&mut self) {
        self.shells.iter_mut().for_each(|(_, cell)| {
            cell.take();
        });
    }

    pub(in crate::part) fn install_edge(
        &mut self,
        old: Option<(EdgeKey, &Edge)>,
        new: Option<(EdgeKey, &Edge)>,
        affected: EdgeAffected,
    ) {
        let old = old.and_then(|(key, record)| self.edges.remove(key).map(|entry| (record, entry)));
        if let Some((key, record)) = new {
            let entry = old
                .map(|(source, mut entry)| {
                    if (affected.curve || affected.placement || affected.range)
                        && !source.same_bounds_inputs(record)
                    {
                        entry.bounds.take();
                    }
                    if (affected.curve || affected.range || affected.tolerance)
                        && !source.same_parameter_inputs(record)
                    {
                        entry.parameters = MeshCell::default();
                    }
                    entry
                })
                .unwrap_or_default();
            self.edges.insert(key, entry);
        }
    }

    /// Installs the cache row of `new`, which replaces `old`, and returns the prepared values
    /// `held` for `old` carried to `new`. Where none are carried, `new` starts with an empty row.
    pub(in crate::part) fn install_face(
        &mut self,
        old: Option<(FaceKey, &Face)>,
        new: Option<(FaceKey, &Face)>,
        held: Option<FacePrepared>,
        affected: FaceAffected,
        edge: impl Fn(EdgeKey) -> Option<EdgeHandle>,
        vertex: impl Fn(VertexKey) -> Option<VertexHandle>,
    ) -> Option<FacePrepared> {
        let entry = old.and_then(|(key, _)| self.faces.remove(key));
        let (key, record) = new?;
        // Values whose domain failed are made again. Unaffected values are kept; after a rigid
        // motion or a change that keeps the bounds they are rebound to the new records; otherwise
        // they are carried only where `record` has the same domain inputs.
        let prepared =
            old.zip(held.filter(|held| held.geometry.is_ok()))
                .and_then(|((_, source), held)| match affected.is_empty() {
                    true => Some(held),
                    false => match affected.rigid_motion || !affected.bounds_changed() {
                        true => held.rebind(edge, vertex),
                        false => held.for_replacement(source, record),
                    },
                });
        let entry = entry
            .filter(|_| prepared.is_some())
            .map(|entry| match affected.is_empty() {
                true => entry,
                false => FaceEntry {
                    values: entry.values.for_replacement(affected.rigid_motion),
                    mesh: match affected.rigid_motion {
                        true => MeshCell::default(),
                        false => entry.mesh,
                    },
                },
            })
            .unwrap_or_default();
        self.faces.insert(key, entry);
        prepared
    }

    pub(in crate::part) fn install_shell(
        &mut self,
        old: Option<ShellKey>,
        new: Option<ShellKey>,
        affected: ShellAffected,
    ) {
        let old = old.and_then(|key| self.shells.remove(key));
        if let Some(key) = new {
            let value = old
                .filter(|_| !affected.tree_inputs_changed())
                .unwrap_or_default();
            self.shells.insert(key, value);
        }
    }

    pub(in crate::part) fn release_face_mesh(&mut self, key: FaceKey) {
        if let Some(entry) = self.faces.get_mut(key) {
            entry.mesh = MeshCell::default();
        }
    }

    pub(in crate::part) fn release_edge_parameters(&mut self, key: EdgeKey) {
        if let Some(entry) = self.edges.get_mut(key) {
            entry.parameters = MeshCell::default();
        }
    }

    fn mesh_cell(&self, origin: &PartContext, slot: MeshSlot) -> Result<&MeshCell, ContextError> {
        self.validate(origin)?;
        match slot {
            MeshSlot::Face(key) => self.faces.get(key).map(|entry| &entry.mesh),
            MeshSlot::Edge(key) => self.edges.get(key).map(|entry| &entry.parameters),
        }
        .ok_or(ContextError::Failed)
    }
}

/// Each method rejects an invalid context before it looks up or fills anything.
impl CacheOwner {
    pub(in crate::part) fn validate(&self, origin: &PartContext) -> Result<(), ContextError> {
        if !origin.is_valid() {
            return Err(ContextError::Aborted);
        }
        Ok(())
    }
    pub(in crate::part) fn face_values(
        &self,
        origin: &PartContext,
        key: FaceKey,
    ) -> Result<&FaceValues, ContextError> {
        self.validate(origin)?;
        self.faces
            .get(key)
            .map(|entry| &entry.values)
            .ok_or(ContextError::Failed)
    }
    pub(in crate::part) fn shell_tree(
        &self,
        origin: &PartContext,
        key: ShellKey,
    ) -> Result<&OnceLock<Arc<Bvh<Vector3>>>, ContextError> {
        self.validate(origin)?;
        self.shells.get(key).ok_or(ContextError::Failed)
    }
    /// The entry can hold a computed absence for an unbounded edge.
    pub(in crate::part) fn edge_bounds(
        &self,
        origin: &PartContext,
        key: EdgeKey,
    ) -> Result<&OnceLock<Option<EdgeBounds>>, ContextError> {
        self.validate(origin)?;
        self.edges
            .get(key)
            .map(|entry| &entry.bounds)
            .ok_or(ContextError::Failed)
    }
    pub(in crate::part) fn mesh_cache<'a>(
        &'a self,
        origin: &'a PartContext,
        slot: MeshSlot,
    ) -> MeshCache<'a> {
        MeshCache {
            owner: self,
            origin,
            slot,
        }
    }

    fn mesh_value(
        &self,
        origin: &PartContext,
        slot: MeshSlot,
    ) -> Result<Option<MeshValue>, ContextError> {
        let value = self
            .mesh_cell(origin, slot)?
            .0
            .read()
            .map_err(|_| ContextError::Poisoned)?;
        Ok(value.clone())
    }
    fn compare_mesh_value(
        &self,
        origin: &PartContext,
        slot: MeshSlot,
        expected: Option<MeshValue>,
        made: MeshValue,
    ) -> Result<Option<MeshValue>, ContextError> {
        let mut value = self
            .mesh_cell(origin, slot)?
            .0
            .write()
            .map_err(|_| ContextError::Poisoned)?;
        self.validate(origin)?;
        let matches = match (&*value, &expected) {
            (Some(held), Some(expected)) => Arc::ptr_eq(held, expected),
            (None, None) => true,
            _ => false,
        };
        if !matches {
            return Ok(value.clone());
        }
        let displaced = value.replace(made.clone());
        drop(value);
        drop(displaced);
        Ok(Some(made))
    }
}

/// A value of any type that a [`MeshCache`] holds, such as a mesh of a face.
pub type MeshValue = Arc<dyn std::any::Any + Send + Sync>;

#[derive(Clone, Copy, Debug)]
pub(in crate::part) enum MeshSlot {
    Face(FaceKey),
    Edge(EdgeKey),
}

/// The cell where a part keeps one value of a mesher for a face or an edge, from
/// [`Part::face_mesh`](crate::part::Part::face_mesh) or
/// [`Part::edge_parameters`](crate::part::Part::edge_parameters).
///
/// The value carries over to later versions while the record does not change. Each method fails
/// with [`ContextError::Aborted`] where the part comes from an aborted operation, and with
/// [`ContextError::Poisoned`] where a panic on another thread poisoned the cell's lock.
#[derive(Clone, Debug)]
pub struct MeshCache<'a> {
    owner: &'a CacheOwner,
    origin: &'a PartContext,
    slot: MeshSlot,
}

impl MeshCache<'_> {
    /// The value held, or `None` if none is.
    pub fn value(&self) -> Result<Option<MeshValue>, ContextError> {
        self.owner.mesh_value(self.origin, self.slot)
    }

    /// The value held, if there is one of type `T`.
    pub fn get<T: std::any::Any + Send + Sync>(&self) -> Result<Option<Arc<T>>, ContextError> {
        Ok(self
            .owner
            .mesh_value(self.origin, self.slot)?
            .and_then(|value| value.downcast().ok()))
    }

    /// Replaces the value with what `make` gives from the value held (`None` where there is
    /// none), and gives the new value. Where another thread changes the value meanwhile, `make` is
    /// called again with the newer one. Gives `None`, changing nothing, where the value held is
    /// not of type `T`.
    pub fn update<T: std::any::Any + Send + Sync + serde::Serialize>(
        &self,
        make: impl Fn(Option<&T>) -> T,
    ) -> Result<Option<Arc<T>>, ContextError> {
        loop {
            let expected = self.owner.mesh_value(self.origin, self.slot)?;
            let held = match expected.clone().map(Arc::downcast::<T>) {
                Some(Err(_)) => return Ok(None),
                Some(Ok(value)) => Some(value),
                None => None,
            };
            let made = Arc::new(make(held.as_deref()));
            let erased: MeshValue = made.clone();
            let actual =
                self.owner
                    .compare_mesh_value(self.origin, self.slot, expected, erased.clone())?;
            if actual.is_some_and(|actual| Arc::ptr_eq(&erased, &actual)) {
                return Ok(Some(made));
            }
        }
    }

    /// The value held, or else the value `make` gives, which is then held. Where another thread
    /// sets a value first, that one is given. `None` where the value is not of type `T`.
    pub fn get_or_init<T: std::any::Any + Send + Sync + serde::Serialize>(
        &self,
        make: impl FnOnce() -> T,
    ) -> Result<Option<Arc<T>>, ContextError> {
        if let Some(held) = self.owner.mesh_value(self.origin, self.slot)? {
            return Ok(held.downcast().ok());
        }
        let made: MeshValue = Arc::new(make());
        loop {
            if let Some(actual) =
                self.owner
                    .compare_mesh_value(self.origin, self.slot, None, made.clone())?
            {
                return Ok(actual.downcast().ok());
            }
        }
    }

    /// Whether a value is held.
    pub fn is_set(&self) -> Result<bool, ContextError> {
        Ok(self.owner.mesh_value(self.origin, self.slot)?.is_some())
    }
}

mod snapshot;
pub use snapshot::PartCacheSnapshot;

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::sync::Weak;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::AtomicU32;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::sync_channel;

    use super::*;
    use crate::part::context::PartStream;

    const BOX: Aabb<Vector3> = Aabb {
        min: Vector3::ZERO,
        max: Vector3::ONE,
    };

    #[test]
    fn prepared_entries_reject_reused_face_edge_and_shell_slots() {
        let context = PartStream::new().expect("stream").initial_context();
        let face = FaceKey::from_parts(1, 1).expect("face");
        let edge = EdgeKey::from_parts(1, 1).expect("edge");
        let shell = ShellKey::from_parts(1, 1).expect("shell");
        let cache = Arc::new(CacheOwner::prepared(
            [edge].into_iter(),
            [face].into_iter(),
            [shell].into_iter(),
        ));
        let newer_face = FaceKey::from_parts(1, 3).expect("new face generation");
        let newer_edge = EdgeKey::from_parts(1, 3).expect("new edge generation");
        let newer_shell = ShellKey::from_parts(1, 3).expect("new shell generation");
        let payload: MeshValue = Arc::new(5_u32);
        let mut copy = cache.clone();
        for slot in [MeshSlot::Face(face), MeshSlot::Edge(edge)] {
            cache
                .compare_mesh_value(&context, slot, None, payload.clone())
                .expect("valid slot");
            assert!(Arc::ptr_eq(
                &payload,
                &copy
                    .mesh_value(&context, slot)
                    .expect("valid reader")
                    .expect("shared value")
            ));
        }
        for slot in [MeshSlot::Face(newer_face), MeshSlot::Edge(newer_edge)] {
            assert!(matches!(
                cache.compare_mesh_value(&context, slot, None, payload.clone()),
                Err(ContextError::Failed)
            ));
        }
        let face_values = cache.face_values(&context, face).expect("live face");
        face_values.tight_bounds.set(BOX).expect("cold bounds");
        assert!(matches!(
            cache.face_values(&context, newer_face),
            Err(ContextError::Failed)
        ));
        let bounds = cache.edge_bounds(&context, edge).expect("live edge");
        bounds.set(None).expect("cold bounds");
        assert!(matches!(
            cache.edge_bounds(&context, newer_edge),
            Err(ContextError::Failed)
        ));
        let tree = Arc::new(Bvh::new(&[BOX]));
        cache
            .shell_tree(&context, shell)
            .expect("live shell")
            .set(tree.clone())
            .expect("cold tree");
        assert!(matches!(
            cache.shell_tree(&context, newer_shell),
            Err(ContextError::Failed)
        ));
        let copy = Arc::make_mut(&mut copy);
        for slot in [MeshSlot::Face(face), MeshSlot::Edge(edge)] {
            let actual = copy
                .compare_mesh_value(&context, slot, None, Arc::new(7_u32))
                .expect("valid slot")
                .expect("occupied");
            assert!(Arc::ptr_eq(&payload, &actual));
        }
        copy.release_face_mesh(face);
        copy.release_edge_parameters(edge);
        copy.clear_shell_trees();
        assert_eq!(
            copy.face_values(&context, face)
                .expect("copied face")
                .tight_bounds
                .get(),
            Some(&BOX)
        );
        assert_eq!(
            copy.edge_bounds(&context, edge).expect("copied edge").get(),
            Some(&None)
        );
        assert!(
            copy.shell_tree(&context, shell)
                .expect("copied shell")
                .get()
                .is_none()
        );
        assert!(Arc::ptr_eq(
            &tree,
            cache
                .shell_tree(&context, shell)
                .expect("live shell")
                .get()
                .expect("source tree")
        ));
        for slot in [MeshSlot::Face(face), MeshSlot::Edge(edge)] {
            assert!(Arc::ptr_eq(
                &payload,
                &cache
                    .mesh_value(&context, slot)
                    .expect("valid source")
                    .expect("source mesh")
            ));
            assert!(
                copy.mesh_value(&context, slot)
                    .expect("released copy")
                    .is_none()
            );
        }
    }

    #[test]
    fn replacing_mesh_values_runs_destructors_outside_the_slot_lock() {
        struct ObservedDrop {
            cache: Weak<CacheOwner>,
            origin: PartContext,
            slot: MeshSlot,
            unlocked: Arc<AtomicBool>,
        }
        impl Drop for ObservedDrop {
            fn drop(&mut self) {
                let cache = self.cache.upgrade().expect("owner remains alive");
                let cell = cache.mesh_cell(&self.origin, self.slot).expect("live slot");
                self.unlocked
                    .store(cell.0.try_read().is_ok(), Ordering::Relaxed);
            }
        }
        let context = PartStream::new().expect("stream").initial_context();
        let face = FaceKey::from_parts(1, 1).expect("face");
        let edge = EdgeKey::from_parts(1, 1).expect("edge");
        let cache = Arc::new(CacheOwner::prepared(
            [edge].into_iter(),
            [face].into_iter(),
            std::iter::empty(),
        ));
        for slot in [MeshSlot::Face(face), MeshSlot::Edge(edge)] {
            let unlocked = Arc::new(AtomicBool::new(false));
            let payload = Arc::new(ObservedDrop {
                cache: Arc::downgrade(&cache),
                origin: context.clone(),
                slot,
                unlocked: unlocked.clone(),
            });
            let held = cache
                .compare_mesh_value(&context, slot, None, payload)
                .expect("valid slot");
            cache
                .compare_mesh_value(&context, slot, held, Arc::new(7_u32))
                .expect("replace held value");
            assert!(unlocked.load(Ordering::Relaxed));
        }
    }

    #[test]
    fn concurrent_leaf_readers_retry_after_a_panic_and_keep_independent_fields() {
        let context = PartStream::new().expect("stream").initial_context();
        let face = FaceKey::from_parts(1, 1).expect("face");
        let cache =
            CacheOwner::prepared(std::iter::empty(), [face].into_iter(), std::iter::empty());
        let entry = cache.face_values(&context, face).expect("live face");
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            entry.leaves.get_or_init(|| panic!("leaf maker unwound"));
        }));
        assert!(failed.is_err());
        assert!(entry.leaves.get().is_none());
        let made = Arc::new(crate::geometry::FaceLeaves::default());
        let calls = AtomicU32::new(0);
        let gate = Barrier::new(3);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    gate.wait();
                    let result = cache
                        .face_values(&context, face)
                        .expect("live face")
                        .leaves
                        .get_or_init(|| {
                            calls.fetch_add(1, Ordering::SeqCst);
                            made.clone()
                        });
                    assert!(Arc::ptr_eq(result, &made));
                });
            }
            gate.wait();
            entry.tight_bounds.set(BOX).expect("independent cold field");
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(entry.tight_bounds.get(), Some(&BOX));
    }

    #[test]
    fn a_completed_absence_is_cached_until_the_bounds_change() {
        let context = PartStream::new().expect("stream").initial_context();
        let mut cache = PartBounds::default();
        assert_eq!(
            cache.get(&context, || Err(ContextError::Failed.into())),
            Err(ContextError::Failed.into())
        );
        assert!(!cache.holds(&context));
        assert_eq!(cache.get(&context, || Ok(None)), Ok(None));
        assert_eq!(cache.get(&context, || panic!("already computed")), Ok(None));
        cache = PartBounds::default();
        assert_eq!(cache.get(&context, || Ok(Some(BOX))), Ok(Some(BOX)));
    }

    #[test]
    fn revocation_during_computation_rejects_the_result() {
        let stream = PartStream::new().expect("stream");
        let (mut edit, pending) = stream.begin_edit().expect("pending edit");
        let candidate = edit.advance().expect("new version");
        let cache = PartBounds::default();
        let (started, wait_started) = sync_channel(0);
        let (resume, wait_resume) = sync_channel(0);
        std::thread::scope(|scope| {
            let worker = scope.spawn({
                let candidate = &candidate;
                let cache = &cache;
                move || {
                    cache.get(candidate, || {
                        started.send(()).expect("coordinator listening");
                        wait_resume.recv().expect("coordinator resumes worker");
                        Ok(Some(BOX))
                    })
                }
            });
            wait_started.recv().expect("calculation started");
            drop(pending);
            resume.send(()).expect("worker waiting");
            assert_eq!(
                worker.join().expect("worker returns"),
                Err(ContextError::Aborted.into())
            );
        });
        assert!(!cache.holds(&candidate));
    }
}
