/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

impl Operation {
    /// Removes, in one batch, each edge no face or shell uses, then each vertex, curve and surface
    /// no remaining record uses.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, and the errors of [`Batch::materialize`].
    pub fn remove_unused(&mut self) -> Result<BatchResult, OperationError> {
        self.step(|operation| {
            let part = operation.part()?;
            let indexes = &part.derived()?.indexes;
            let retained_edges = part
                .geometry
                .edges
                .iter()
                .filter(|(key, _)| {
                    !indexes.edge_faces.parents(*key).is_empty()
                        || !indexes.edge_shells.parents(*key).is_empty()
                })
                .collect::<Vec<_>>();
            let vertices = retained_edges
                .iter()
                .flat_map(|(_, edge)| edge.ends())
                .chain(indexes.vertex_shells.children())
                .collect::<BTreeSet<_>>();
            let curves = retained_edges
                .iter()
                .map(|(_, edge)| edge.curve.key)
                .collect::<BTreeSet<_>>();
            let supports = curves
                .iter()
                .map(|&key| part.curve(key).map(StoredCurve::supporting_surface))
                .collect::<Result<Vec<_>, _>>()?;
            let surfaces = part
                .geometry
                .faces
                .iter()
                .map(|(_, face)| face.surface.key)
                .chain(supports.into_iter().flatten())
                .collect::<BTreeSet<_>>();
            let unused_vertices = part
                .geometry
                .vertices
                .iter()
                .filter_map(|(key, _)| (!vertices.contains(&key)).then_some(key))
                .collect::<Vec<_>>();
            let unused_curves = part
                .geometry
                .curves
                .iter()
                .filter_map(|(key, _)| (!curves.contains(&key)).then_some(key))
                .collect::<Vec<_>>();
            let unused_surfaces = part
                .geometry
                .surfaces
                .iter()
                .filter_map(|(key, _)| (!surfaces.contains(&key)).then_some(key))
                .collect::<Vec<_>>();
            let unused_edges = part
                .geometry
                .edges
                .iter()
                .filter_map(|(key, _)| {
                    (indexes.edge_faces.parents(key).is_empty()
                        && indexes.edge_shells.parents(key).is_empty())
                    .then_some(key)
                })
                .collect::<Vec<_>>();

            let mut batch = operation.batch()?;
            unused_vertices.into_iter().try_for_each(|key| {
                let reference = batch.vertex(key)?;
                batch.remove_vertex(reference)
            })?;
            unused_curves.into_iter().try_for_each(|key| {
                let reference = batch.curve(key)?;
                batch.remove_curve(reference)
            })?;
            unused_surfaces.into_iter().try_for_each(|key| {
                let reference = batch.surface(key)?;
                batch.remove_surface(reference)
            })?;
            unused_edges.into_iter().try_for_each(|key| {
                let reference = batch.edge(key)?;
                batch.remove_edge(reference)
            })?;
            batch.materialize()
        })
    }
}
