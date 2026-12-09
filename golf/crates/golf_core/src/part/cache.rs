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
use crate::mesh::EdgePlan;
use crate::mesh::KeptFaceMesh;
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
    plans: MeshCell<EdgePlan>,
}

#[derive(Debug, Clone, Default)]
struct FaceEntry {
    values: FaceValues,
    meshes: MeshCell<KeptFaceMesh>,
}

/// The two completed results an entry keeps for one record generation: the one made at the
/// owner's base tolerance, and one made at any other tolerance, which a later one replaces.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Kept<T> {
    /// The result made at the owner's base tolerance.
    pub base: Option<Arc<T>>,
    /// The result made at another tolerance.
    pub refined: Option<Arc<T>>,
}

impl<T> Clone for Kept<T> {
    fn clone(&self) -> Self {
        Self {
            base: self.base.clone(),
            refined: self.refined.clone(),
        }
    }
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self {
            base: None,
            refined: None,
        }
    }
}

impl<T> Kept<T> {
    /// The result for which `fits` holds, in either place.
    pub fn find(&self, fits: impl Fn(&T) -> bool) -> Option<Arc<T>> {
        [&self.base, &self.refined]
            .into_iter()
            .flatten()
            .find(|kept| fits(kept))
            .cloned()
    }

    /// Whether neither result is kept.
    pub fn is_empty(&self) -> bool {
        self.base.is_none() && self.refined.is_none()
    }
}

/// Which of an entry's two results a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeptSlot {
    Base,
    Refined,
}

#[derive(Debug)]
struct MeshCell<T>(RwLock<Kept<T>>);

impl<T> Default for MeshCell<T> {
    fn default() -> Self {
        Self(RwLock::new(Kept::default()))
    }
}

impl<T> MeshCell<T> {
    fn read(&self) -> Result<Kept<T>, ContextError> {
        Ok(self.0.read().map_err(|_| ContextError::Poisoned)?.clone())
    }
}

impl<T> From<Kept<T>> for MeshCell<T> {
    fn from(kept: Kept<T>) -> Self {
        Self(RwLock::new(kept))
    }
}

impl<T> Clone for MeshCell<T> {
    fn clone(&self) -> Self {
        Self(RwLock::new(
            self.0
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        ))
    }
}

/// One edge's or face's kept results, read and written with the part's context checked.
#[derive(Debug)]
pub struct MeshEntry<'a, T> {
    cell: &'a MeshCell<T>,
    origin: &'a PartContext,
}

impl<T> MeshEntry<'_, T> {
    /// Both results. `Aborted` for an ended edit, `Poisoned` for a poisoned lock.
    pub fn kept(&self) -> Result<Kept<T>, ContextError> {
        if !self.origin.is_valid() {
            return Err(ContextError::Aborted);
        }
        self.cell.read()
    }

    /// The result kept for which `fits` holds, in either place. `Aborted` for an ended edit,
    /// `Poisoned` for a poisoned lock.
    pub fn find(&self, fits: impl Fn(&T) -> bool) -> Result<Option<Arc<T>>, ContextError> {
        Ok(self.kept()?.find(fits))
    }

    /// Replaces the result in `slot` and leaves the other. The context is checked before the lock
    /// is taken and again under it; the displaced result is dropped after the lock is released.
    pub(crate) fn keep(&self, slot: KeptSlot, made: Arc<T>) -> Result<(), ContextError> {
        if !self.origin.is_valid() {
            return Err(ContextError::Aborted);
        }
        let mut kept = self.cell.0.write().map_err(|_| ContextError::Poisoned)?;
        if !self.origin.is_valid() {
            return Err(ContextError::Aborted);
        }
        let place = match slot {
            KeptSlot::Base => &mut kept.base,
            KeptSlot::Refined => &mut kept.refined,
        };
        let displaced = place.replace(made);
        drop(kept);
        drop(displaced);
        Ok(())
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
                        entry.plans = MeshCell::default();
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
                    meshes: match affected.rigid_motion {
                        true => MeshCell::default(),
                        false => entry.meshes,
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

    pub(in crate::part) fn release_face_meshes(&mut self, key: FaceKey) {
        if let Some(entry) = self.faces.get_mut(key) {
            entry.meshes = MeshCell::default();
        }
    }

    pub(in crate::part) fn release_edge_plans(&mut self, key: EdgeKey) {
        if let Some(entry) = self.edges.get_mut(key) {
            entry.plans = MeshCell::default();
        }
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
            .ok_or(ContextError::Inconsistent)
    }
    pub(in crate::part) fn shell_tree(
        &self,
        origin: &PartContext,
        key: ShellKey,
    ) -> Result<&OnceLock<Arc<Bvh<Vector3>>>, ContextError> {
        self.validate(origin)?;
        self.shells.get(key).ok_or(ContextError::Inconsistent)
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
            .ok_or(ContextError::Inconsistent)
    }
    pub(in crate::part) fn face_meshes<'a>(
        &'a self,
        origin: &'a PartContext,
        key: FaceKey,
    ) -> Result<MeshEntry<'a, KeptFaceMesh>, ContextError> {
        self.validate(origin)?;
        let cell = &self
            .faces
            .get(key)
            .ok_or(ContextError::Inconsistent)?
            .meshes;
        Ok(MeshEntry { cell, origin })
    }
    pub(in crate::part) fn edge_plans<'a>(
        &'a self,
        origin: &'a PartContext,
        key: EdgeKey,
    ) -> Result<MeshEntry<'a, EdgePlan>, ContextError> {
        self.validate(origin)?;
        let cell = &self.edges.get(key).ok_or(ContextError::Inconsistent)?.plans;
        Ok(MeshEntry { cell, origin })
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
    use crate::part::checked::tests::edge_plan;
    use crate::part::checked::tests::triangle_mesh;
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
        let mesh = triangle_mesh();
        let plan = edge_plan(1.);
        let mut copy = cache.clone();
        let meshes = |cache: &CacheOwner| {
            cache
                .face_meshes(&context, face)
                .expect("live face")
                .kept()
                .expect("valid reader")
        };
        let plans = |cache: &CacheOwner| {
            cache
                .edge_plans(&context, edge)
                .expect("live edge")
                .kept()
                .expect("valid reader")
        };
        cache
            .face_meshes(&context, face)
            .expect("live face")
            .keep(KeptSlot::Base, mesh.clone())
            .expect("valid writer");
        cache
            .edge_plans(&context, edge)
            .expect("live edge")
            .keep(KeptSlot::Base, plan.clone())
            .expect("valid writer");
        let shared_mesh = meshes(&copy).base.expect("shared mesh");
        assert!(Arc::ptr_eq(&mesh, &shared_mesh));
        let shared_plan = plans(&copy).base.expect("shared plan");
        assert!(Arc::ptr_eq(&plan, &shared_plan));
        assert!(matches!(
            cache.face_meshes(&context, newer_face),
            Err(ContextError::Inconsistent)
        ));
        assert!(matches!(
            cache.edge_plans(&context, newer_edge),
            Err(ContextError::Inconsistent)
        ));
        let face_values = cache.face_values(&context, face).expect("live face");
        face_values.tight_bounds.set(BOX).expect("cold bounds");
        assert!(matches!(
            cache.face_values(&context, newer_face),
            Err(ContextError::Inconsistent)
        ));
        let bounds = cache.edge_bounds(&context, edge).expect("live edge");
        bounds.set(None).expect("cold bounds");
        assert!(matches!(
            cache.edge_bounds(&context, newer_edge),
            Err(ContextError::Inconsistent)
        ));
        let tree = Arc::new(Bvh::new(&[BOX]));
        cache
            .shell_tree(&context, shell)
            .expect("live shell")
            .set(tree.clone())
            .expect("cold tree");
        assert!(matches!(
            cache.shell_tree(&context, newer_shell),
            Err(ContextError::Inconsistent)
        ));
        let copy = Arc::make_mut(&mut copy);
        copy.face_meshes(&context, face)
            .expect("copied face")
            .keep(KeptSlot::Refined, mesh.clone())
            .expect("valid writer");
        copy.edge_plans(&context, edge)
            .expect("copied edge")
            .keep(KeptSlot::Refined, edge_plan(2.))
            .expect("valid writer");
        assert!(meshes(&cache).refined.is_none());
        assert!(plans(&cache).refined.is_none());
        copy.release_face_meshes(face);
        copy.release_edge_plans(edge);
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
        let source_mesh = meshes(&cache).base.expect("source mesh");
        assert!(Arc::ptr_eq(&mesh, &source_mesh));
        let source_plan = plans(&cache).base.expect("source plan");
        assert!(Arc::ptr_eq(&plan, &source_plan));
        assert!(meshes(copy).is_empty());
        assert!(plans(copy).is_empty());
    }

    #[test]
    fn replacing_mesh_values_runs_destructors_outside_the_slot_lock() {
        struct ObservedDrop {
            cell: Weak<MeshCell<ObservedDrop>>,
            unlocked: Arc<AtomicBool>,
        }
        impl Drop for ObservedDrop {
            fn drop(&mut self) {
                // The cell itself is gone when the last result is dropped with it.
                if let Some(cell) = self.cell.upgrade() {
                    self.unlocked
                        .store(cell.0.try_read().is_ok(), Ordering::Relaxed);
                }
            }
        }
        let context = PartStream::new().expect("stream").initial_context();
        let cell = Arc::new(MeshCell::<ObservedDrop>::default());
        let entry = MeshEntry {
            cell: &cell,
            origin: &context,
        };
        let observed = || {
            let unlocked = Arc::new(AtomicBool::new(false));
            let payload = Arc::new(ObservedDrop {
                cell: Arc::downgrade(&cell),
                unlocked: unlocked.clone(),
            });
            (payload, unlocked)
        };
        for slot in [KeptSlot::Base, KeptSlot::Refined] {
            let (first, unlocked) = observed();
            entry.keep(slot, first).expect("valid writer");
            entry.keep(slot, observed().0).expect("valid writer");
            assert!(unlocked.load(Ordering::Relaxed));
        }
    }

    #[test]
    fn keeping_one_result_leaves_the_other_from_two_threads_at_once() {
        let context = PartStream::new().expect("stream").initial_context();
        let cell = MeshCell::<EdgePlan>::default();
        let entry = MeshEntry {
            cell: &cell,
            origin: &context,
        };
        let (base, refined) = (edge_plan(1.), edge_plan(2.));
        let gate = Barrier::new(2);
        std::thread::scope(|scope| {
            for (slot, plan) in [(KeptSlot::Base, &base), (KeptSlot::Refined, &refined)] {
                let (entry, gate) = (&entry, &gate);
                scope.spawn(move || {
                    gate.wait();
                    entry.keep(slot, plan.clone()).expect("valid writer");
                });
            }
        });
        let kept = entry.kept().expect("valid reader");
        assert!(Arc::ptr_eq(&base, &kept.base.expect("the base result")));
        assert!(Arc::ptr_eq(
            &refined,
            &kept.refined.expect("the refined result")
        ));
        let replacement = edge_plan(3.);
        entry
            .keep(KeptSlot::Refined, replacement.clone())
            .expect("valid writer");
        let kept = entry.kept().expect("valid reader");
        assert!(Arc::ptr_eq(&base, &kept.base.expect("the base result")));
        assert!(Arc::ptr_eq(
            &replacement,
            &kept.refined.expect("the new refined result")
        ));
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
