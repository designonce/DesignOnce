/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

impl Part {
    /// The records of the approximations and repairs behind the part's derived values, by entity,
    /// in key order, leaving out entities with none.
    pub fn records(&self) -> Vec<(Entity, golf_spaces::Record)> {
        if !self.context().is_valid() {
            return Vec::new();
        }
        let Ok(derived) = self.derived() else {
            return Vec::new();
        };
        self.faces()
            .filter_map(|(f, _)| {
                let record = derived.faces.get(f)?.report();
                (!record.is_empty()).then_some((Entity::Face(f), record))
            })
            .collect()
    }

    /// Drops the part's kept bounding volume hierarchies of its shells. Copies of the part keep
    /// theirs.
    pub fn release_shell_trees(&mut self) {
        if let Some(cache) = Arc::make_mut(&mut self.cache).get_mut() {
            cache.clear_shell_trees();
        }
    }

    /// Drops the values of the kind `kept` that a mesher keeps for `faces`: their meshes, or the
    /// mesh points of the edges they use.
    ///
    /// # Errors
    ///
    /// [`OperationError::Context`] where the part comes from an aborted operation.
    pub fn release(
        &mut self,
        level: crate::part::Level,
        faces: &[FaceKey],
    ) -> Result<(), OperationError> {
        if !self.context().is_valid() {
            return Err(ContextError::Aborted.into());
        }
        let Some(cache) = Arc::make_mut(&mut self.cache).get_mut() else {
            return Ok(());
        };
        cache.validate(self.stream.context())?;
        match level {
            crate::part::Level::FaceMesh => {
                faces.iter().for_each(|&key| cache.release_face_meshes(key))
            }
            crate::part::Level::EdgePoints => {
                let indexes = &Derived::get(&self.derived, &self.geometry)
                    .map_err(|_| ContextError::Inconsistent)?
                    .indexes;
                let edges = faces
                    .iter()
                    .flat_map(|&face| indexes.edge_faces.children_of(face))
                    .collect::<BTreeSet<_>>();
                edges
                    .into_iter()
                    .for_each(|key| cache.release_edge_plans(key));
            }
        }
        Ok(())
    }

    /// Whether the part holds the values of `level` for the face: its mesh, or the mesh points of
    /// each edge it uses. `false` where the part has no such face or comes from an aborted
    /// operation.
    pub fn holds(&self, level: crate::part::Level, face: FaceKey) -> bool {
        if !self.context().is_valid() {
            return false;
        }
        let key = face;
        let Some(face) = self.geometry.faces.get(face) else {
            return false;
        };
        if self.cache.get().is_none() {
            return level == crate::part::Level::EdgePoints && face.loops.iter().all(Vec::is_empty);
        }
        match level {
            crate::part::Level::FaceMesh => self
                .face_meshes(key)
                .is_ok_and(|entry| entry.kept().is_ok_and(|kept| !kept.is_empty())),
            crate::part::Level::EdgePoints => face.loops.iter().flatten().all(|coedge| {
                self.edge_plans(coedge.edge.key)
                    .is_ok_and(|entry| entry.kept().is_ok_and(|kept| !kept.is_empty()))
            }),
        }
    }
}
