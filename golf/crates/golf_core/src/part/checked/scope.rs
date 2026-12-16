/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

/// Records that belong to the selected owners, including their immutable supports.
fn members(part: &Part, owners: &[Owner]) -> Result<BTreeSet<Entity>, OperationError> {
    owners
        .iter()
        .try_fold(BTreeSet::new(), |mut records, &owner| {
            let members = part.owner_members(owner)?;
            let supports = part.supports(&members)?;
            records.insert(owner.into());
            records.extend(members.shells.into_iter().map(Entity::Shell));
            records.extend(members.vertices.into_iter().map(Entity::Vertex));
            records.extend(members.edges.into_iter().map(Entity::Edge));
            records.extend(
                members
                    .faces
                    .iter()
                    .flat_map(|&face| part.face_mark_keys(face))
                    .map(|&mark| Entity::Mark(mark)),
            );
            records.extend(
                part.threads()
                    .filter(|(_, thread)| thread.faces.iter().any(|f| members.faces.contains(f)))
                    .map(|(key, _)| Entity::Thread(key)),
            );
            records.extend(
                part.face_notes()
                    .filter(|(_, note)| note.faces.iter().any(|f| members.faces.contains(f)))
                    .map(|(key, _)| Entity::FaceNote(key)),
            );
            records.extend(members.faces.into_iter().map(Entity::Face));
            records.extend(supports.curves.into_iter().map(Entity::Curve));
            records.extend(supports.surfaces.into_iter().map(Entity::Surface));
            Ok(records)
        })
}

/// Slots outside a scope cannot be reused by edits inside it.
fn restrict<K, V>(
    table: &mut SlotMap<K, V>,
    entity: fn(Key<K>) -> Entity,
    keep: &BTreeSet<Entity>,
) {
    let outside: Vec<_> = table
        .keys()
        .filter(|&key| !keep.contains(&entity(key)))
        .collect();
    for key in outside {
        table.reserve(key);
    }
}

fn restore<K, V: Clone>(
    table: &mut SlotMap<K, V>,
    original: &SlotMap<K, V>,
    entity: fn(Key<K>) -> Entity,
    keep: &BTreeSet<Entity>,
    shared: &BTreeSet<Entity>,
) -> Result<(), OperationError> {
    for key in original.keys() {
        let entity = entity(key);
        if (!keep.contains(&entity) || shared.contains(&entity))
            && !table.contains_key(key)
            && !table.restore_from(original, key)
        {
            return Err(ContextError::Inconsistent.into());
        }
    }
    Ok(())
}

impl Operation {
    /// Edits only the selected bodies. Their records keep their keys. A changed support
    /// also used outside the selection receives a separate key for its selected users.
    pub fn with_bodies<T, E: From<OperationError>>(
        &mut self,
        keys: &[BodyKey],
        edit: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        let owners = keys.iter().copied().map(Owner::Body).collect::<Vec<_>>();
        self.with_owners(&owners, edit)
    }

    /// [`Self::with_bodies`] for any bodies, sheets and wireframes.
    pub fn with_owners<T, E: From<OperationError>>(
        &mut self,
        keys: &[Owner],
        edit: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        self.step(|op| {
            let part = op.part()?;
            part.check_ownership()?;
            let selected: BTreeSet<_> = keys.iter().copied().collect();
            for &key in &selected {
                part.owner_placement(key).map_err(OperationError::from)?;
            }
            let others: Vec<_> = part
                .owners()
                .filter(|owner| !selected.contains(owner))
                .collect();
            let frame = match keys {
                [key] => Some(part.owner_placement(*key).map_err(OperationError::from)?),
                _ => None,
            };
            let previous_frame = part.scope_frame;
            if others.is_empty() {
                op.working.scope_frame = frame;
                let value = edit(op)?;
                op.working.scope_frame = previous_frame;
                return Ok(value);
            }
            let keep = members(part, keys)?;
            let mut outside = members(part, &others)?;
            for (key, _) in part
                .curves()
                .filter(|(k, _)| !keep.contains(&Entity::Curve(*k)))
            {
                outside.extend(
                    part.supporting_surface(key)
                        .map_err(OperationError::from)?
                        .map(Entity::Surface),
                );
            }
            let shared = keep
                .intersection(&outside)
                .copied()
                .collect::<BTreeSet<_>>();
            // Initialize local cache slots before restricting the geometry used to size them.
            part.cache();
            let original = part.shared();
            let part = &mut op.working;
            part.restrict_to(&keep).map_err(OperationError::from)?;
            part.scope_frame = frame;
            op.advance_scope()?;
            let previous_shared = op.shared_supports.clone();
            op.shared_supports.extend(&shared);
            let value = edit(op)?;
            op.part()?.check_ownership()?;
            op.shared_supports = previous_shared;
            let part = &mut op.working;
            let scoped = part.derived.clone();
            let prepared = Derived::get(&scoped, &part.geometry)
                .map_err(|_| OperationError::from(ContextError::Inconsistent))?;
            let g = Arc::make_mut(&mut part.geometry);
            let old = &original.geometry;
            restore(
                &mut g.vertices,
                &old.vertices,
                Entity::Vertex,
                &keep,
                &shared,
            )?;
            restore(&mut g.curves, &old.curves, Entity::Curve, &keep, &shared)?;
            restore(
                &mut g.surfaces,
                &old.surfaces,
                Entity::Surface,
                &keep,
                &shared,
            )?;
            restore(&mut g.edges, &old.edges, Entity::Edge, &keep, &shared)?;
            restore(&mut g.faces, &old.faces, Entity::Face, &keep, &shared)?;
            restore(&mut g.shells, &old.shells, Entity::Shell, &keep, &shared)?;
            restore(&mut g.marks, &old.marks, Entity::Mark, &keep, &shared)?;
            restore(
                &mut g.profiles,
                &old.profiles,
                Entity::Profile,
                &keep,
                &shared,
            )?;
            restore(&mut g.threads, &old.threads, Entity::Thread, &keep, &shared)?;
            restore(
                &mut g.face_notes,
                &old.face_notes,
                Entity::FaceNote,
                &keep,
                &shared,
            )?;
            restore(
                Arc::make_mut(&mut part.owners.bodies),
                &original.owners.bodies,
                Entity::Body,
                &keep,
                &shared,
            )?;
            restore(
                Arc::make_mut(&mut part.owners.sheets),
                &original.owners.sheets,
                Entity::Sheet,
                &keep,
                &shared,
            )?;
            restore(
                Arc::make_mut(&mut part.owners.wireframes),
                &original.owners.wireframes,
                Entity::Wireframe,
                &keep,
                &shared,
            )?;
            Arc::make_mut(&mut part.shell_owners).extend(
                original
                    .shell_owners
                    .iter()
                    .filter(|(k, _)| !keep.contains(&Entity::Shell(**k))),
            );
            Arc::make_mut(&mut part.metadata).face_colours.extend(
                original
                    .metadata
                    .face_colours
                    .iter()
                    .filter(|(k, _)| !keep.contains(&Entity::Face(**k)))
                    .map(|(&k, &v)| (k, v)),
            );
            Arc::make_mut(&mut part.metadata).face_marks.extend(
                original
                    .metadata
                    .face_marks
                    .iter()
                    .filter(|(k, _)| !keep.contains(&Entity::Face(**k)))
                    .map(|(&k, v)| (k, v.clone())),
            );
            let outside = original.derived().map_err(OperationError::from)?;
            part.derived = Arc::new(
                Derived::for_scope(&part.geometry, |key| {
                    prepared.faces.get(key).or_else(|| outside.faces.get(key))
                })
                .map_err(OperationError::from)?
                .into(),
            );
            part.scope_frame = previous_frame;
            op.advance_scope()?;
            Ok(value)
        })
    }

    fn advance_scope(&mut self) -> Result<(), OperationError> {
        let mut changes = ChangeMap::identity(&self.working);
        changes.target = self.working.stream.advance()?;
        self.changes.then(&changes)?;
        self.working.complete = Arc::default();
        self.working.placed_bounds = Arc::default();
        Ok(())
    }
}

impl Part {
    fn restrict_to(&mut self, keep: &BTreeSet<Entity>) -> Result<(), ContextError> {
        let previous = self.derived.clone();
        let prepared =
            Derived::get(&previous, &self.geometry).map_err(|_| ContextError::Inconsistent)?;
        let g = Arc::make_mut(&mut self.geometry);
        restrict(&mut g.vertices, Entity::Vertex, keep);
        restrict(&mut g.curves, Entity::Curve, keep);
        restrict(&mut g.surfaces, Entity::Surface, keep);
        restrict(&mut g.edges, Entity::Edge, keep);
        restrict(&mut g.faces, Entity::Face, keep);
        restrict(&mut g.shells, Entity::Shell, keep);
        restrict(&mut g.marks, Entity::Mark, keep);
        restrict(&mut g.profiles, Entity::Profile, keep);
        restrict(&mut g.threads, Entity::Thread, keep);
        restrict(&mut g.face_notes, Entity::FaceNote, keep);
        restrict(Arc::make_mut(&mut self.owners.bodies), Entity::Body, keep);
        restrict(Arc::make_mut(&mut self.owners.sheets), Entity::Sheet, keep);
        restrict(
            Arc::make_mut(&mut self.owners.wireframes),
            Entity::Wireframe,
            keep,
        );
        Arc::make_mut(&mut self.shell_owners).retain(|k, _| keep.contains(&Entity::Shell(*k)));
        Arc::make_mut(&mut self.metadata)
            .face_colours
            .retain(|k, _| keep.contains(&Entity::Face(*k)));
        Arc::make_mut(&mut self.metadata)
            .face_marks
            .retain(|k, _| keep.contains(&Entity::Face(*k)));
        self.derived = Arc::new(Derived::for_scope(g, |key| prepared.faces.get(key))?.into());
        self.complete = Arc::default();
        self.placed_bounds = Arc::default();
        Ok(())
    }

    /// Leaves out of each thread the faces the part does not have.
    fn keep_thread_faces(&mut self) {
        let geometry = &self.geometry;
        let trimmed = geometry
            .threads
            .iter()
            .filter(|(_, thread)| {
                thread
                    .faces
                    .iter()
                    .any(|&f| !geometry.faces.contains_key(f))
            })
            .map(|(key, _)| key)
            .collect::<Vec<_>>();
        for key in trimmed {
            let g = Arc::make_mut(&mut self.geometry);
            if let Some(thread) = g.threads.get_mut(key) {
                Arc::make_mut(thread)
                    .faces
                    .retain(|&f| g.faces.contains_key(f));
            }
        }
    }

    /// Leaves out of each face note the faces the part does not have.
    fn keep_face_note_faces(&mut self) {
        let geometry = &self.geometry;
        let trimmed = geometry
            .face_notes
            .iter()
            .filter(|(_, note)| note.faces.iter().any(|&f| !geometry.faces.contains_key(f)))
            .map(|(key, _)| key)
            .collect::<Vec<_>>();
        for key in trimmed {
            let g = Arc::make_mut(&mut self.geometry);
            if let Some(note) = g.face_notes.get_mut(key) {
                Arc::make_mut(note)
                    .faces
                    .retain(|&f| g.faces.contains_key(f));
            }
        }
    }

    /// Forks the selected bodies. Their local records keep their keys and validity.
    pub fn fork_bodies(&self, keys: &[BodyKey]) -> Result<(Part, ChangeMap), OperationError> {
        self.fork_owners(&keys.iter().copied().map(Owner::Body).collect::<Vec<_>>())
    }

    /// [`Self::fork_bodies`] for any bodies, sheets and wireframes.
    pub fn fork_owners(&self, keys: &[Owner]) -> Result<(Part, ChangeMap), OperationError> {
        let (mut fork, map) = self.fork()?;
        let keep = members(self, keys)?;
        if self.owners().all(|owner| keep.contains(&owner.into())) {
            return Ok((fork, map));
        }
        fork.restrict_to(&keep)?;
        fork.keep_thread_faces();
        fork.keep_face_note_faces();
        let mut tracking = self.tracking.fork(self, false, false);
        tracking.restrict(&keep);
        fork.tracking = Arc::new(tracking);
        if let Some(step) = fork.owner_history.as_mut().and_then(Arc::get_mut) {
            step.replacements.extend(
                self.owners()
                    .filter(|owner| !keep.contains(&Entity::from(*owner)))
                    .map(|owner| (owner, BTreeSet::new())),
            );
        }
        let map = ChangeMap::copied(self, &fork, keep.into_iter().map(|e| (e, e)))?;
        Ok((fork, map))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::part::BASE_TOLERANCE;

    #[test]
    fn replacing_a_shared_wire_curve_in_a_scope_keeps_the_other_wire() -> Result<(), OperationError>
    {
        let mut create = Operation::construction()?;
        let mut batch = create.batch()?;
        let curve = batch.add_free_curve(Arc::new(Curve::Line(
            crate::geometry::Line::new(1.).expect("unit line"),
        )))?;
        let mut wires = Vec::new();
        for _ in 0..2 {
            let ends = [
                batch.add_vertex(Point3::ZERO, BASE_TOLERANCE)?,
                batch.add_vertex(Point3::X, BASE_TOLERANCE)?,
            ];
            let edge = batch.add_edge(
                curve,
                golf_spaces::Isometry3::IDENTITY,
                (Umm(0.), Umm(1.)),
                ends,
                BASE_TOLERANCE,
            )?;
            let shell = batch.add_shell_contents(ShellInput::Wire(vec![edge]))?;
            let body = batch.add_body(shell, vec![], None)?;
            wires.push((body, edge));
        }
        let installed = batch.materialize()?;
        let old_curve = installed.curve(curve)?;
        let selected = installed.body(wires[0].0)?;
        let other = installed.body(wires[1].0)?;
        let selected_edge = installed.edge(wires[0].1)?;
        let other_edge = installed.edge(wires[1].1)?;
        let (mut part, _) = create.commit()?;
        let before = part.snapshot()?;
        let ((new_curve, new_edge), changes) = part.edit(|op| {
            op.with_bodies(&[selected], |op| {
                assert_eq!(op.part()?.bodies().count(), 1);
                assert!(op.part()?.edge(other_edge).is_err());
                let mut batch = op.batch()?;
                let curve = batch.curve(old_curve)?;
                batch.replace_free_curve(
                    curve,
                    Arc::new(Curve::Line(
                        crate::geometry::Line::new(2.).expect("longer line"),
                    )),
                )?;
                let installed = batch.materialize()?;
                Ok::<_, OperationError>((
                    installed.curve(curve)?,
                    installed
                        .changes()
                        .edge(selected_edge)?
                        .expect("revised edge"),
                ))
            })
        })?;
        assert_ne!(new_curve, old_curve);
        assert_eq!(changes.curve(old_curve)?, Some(old_curve));
        assert_eq!(part.edge_record(new_edge)?.curve_key(), new_curve);
        assert_eq!(part.edge_record(other_edge)?.curve_key(), old_curve);
        assert!(std::ptr::eq(part.body(other)?, before.body(other)?));
        assert!(std::ptr::eq(
            part.curve(old_curve)?,
            before.curve(old_curve)?
        ));
        part.check_ownership()
    }

    #[test]
    fn scoped_surface_replacement_and_removal_preserve_outside_uses() -> Result<(), OperationError>
    {
        for (shared, remove) in [(true, false), (true, true), (false, false)] {
            let mut create = Operation::construction()?;
            let mut batch = create.batch()?;
            let plane = || Arc::new(Surface::Plane(crate::geometry::Plane));
            let surface = batch.add_surface(plane())?;
            let other_surface = if shared {
                surface
            } else {
                batch.add_surface(plane())?
            };
            let mut pair = Vec::new();
            for support in [surface, other_surface] {
                let face = batch.add_face(
                    support,
                    golf_spaces::Isometry3::IDENTITY,
                    true,
                    vec![],
                    BASE_TOLERANCE,
                )?;
                let shell = batch.add_shell_contents(ShellInput::Faces(vec![face]))?;
                pair.push((batch.add_body(shell, vec![], None)?, shell, face));
            }
            let r = batch.materialize()?;
            let (body, shell, face) = pair[0];
            let (body, shell, face) = (r.body(body)?, r.shell(shell)?, r.face(face)?);
            let other_face = r.face(pair[1].2)?;
            let old = r.surface(surface)?;
            let other = r.surface(other_surface)?;
            let (mut part, _) = create.commit()?;
            let before = part.snapshot()?;
            let (new, changes) = part.edit(|op| {
                op.with_bodies(&[body], |op| {
                    let mut batch = op.batch()?;
                    let s = batch.surface(old)?;
                    if remove {
                        let (b, h, f) = (batch.body(body)?, batch.shell(shell)?, batch.face(face)?);
                        batch.remove_body(b)?;
                        batch.remove_shell(h)?;
                        batch.remove_face(f)?;
                        batch.remove_surface(s)?;
                        batch.materialize()?;
                        Ok::<_, OperationError>(None)
                    } else {
                        batch.replace_surface(
                            s,
                            Arc::new(Surface::Cylinder(
                                crate::geometry::Cylinder::new(2.).expect("positive radius"),
                            )),
                        )?;
                        Ok(Some(batch.materialize()?.surface(s)?))
                    }
                })
            })?;
            assert!(std::ptr::eq(part.surface(other)?, before.surface(other)?));
            assert_eq!(part.face_record(other_face)?.surface_key(), other);
            if let Some(new) = new {
                assert_eq!(
                    part.face_record(changes.face(face)?.expect("retained face"))?
                        .surface_key(),
                    new
                );
                assert_eq!(part.surfaces().count(), 2);
                assert_eq!(changes.surface(old)?, Some(if shared { old } else { new }));
            }
            part.check_ownership()?;
        }
        Ok(())
    }
}
