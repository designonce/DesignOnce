/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::owners::OwnerDrafts;
use super::owners::OwnerKind;
use super::owners::current_key;
use super::*;

impl Batch<'_> {
    /// Installs the batch's records, carrying or computing the prepared values of each face it
    /// installs, and returns the batch's result.
    pub(super) fn install(&mut self) -> Result<BatchResult, OperationError> {
        let part = self.operation.part()?;
        if self.vertices.is_empty()
            && self.curves.is_empty()
            && self.surfaces.is_empty()
            && self.edges.is_empty()
            && self.faces.is_empty()
            && self.shells.is_empty()
            && self.bodies.is_empty()
            && self.sheets.is_empty()
            && self.wireframes.is_empty()
        {
            fn unchanged<K>(references: &BTreeSet<DraftId>) -> BTreeMap<DraftId, Key<K>> {
                references
                    .iter()
                    .filter_map(|&id| Some((id, id.existing()?)))
                    .collect()
            }
            let mut changes = ChangeMap::identity(part);
            let mut body_drafts = std::mem::take(&mut self.bodies);
            let mut sheet_drafts = std::mem::take(&mut self.sheets);
            let mut wireframe_drafts = std::mem::take(&mut self.wireframes);
            let mut bodies = unchanged(&body_drafts.references);
            let mut sheets = unchanged(&sheet_drafts.references);
            let mut wireframes = unchanged(&wireframe_drafts.references);
            let mut installed = Installed::default();
            if self.submitted {
                let part = &mut self.operation.working;
                changes.target = part.stream.advance()?;
                let mut targets = InstallTargets {
                    shared: &self.operation.shared_supports,
                    previous: &mut self.operation.command_targets,
                    installed: BTreeSet::new(),
                    created: &mut changes.created,
                    source: changes.source.key(),
                };
                if !body_drafts.placements.is_empty() {
                    bodies = install_placements(
                        part,
                        &mut body_drafts,
                        &mut changes.bodies,
                        &mut targets,
                    )?;
                }
                if !sheet_drafts.placements.is_empty() {
                    sheets = install_placements(
                        part,
                        &mut sheet_drafts,
                        &mut changes.sheets,
                        &mut targets,
                    )?;
                }
                if !wireframe_drafts.placements.is_empty() {
                    wireframes = install_placements(
                        part,
                        &mut wireframe_drafts,
                        &mut changes.wireframes,
                        &mut targets,
                    )?;
                }
                targets.previous.append(&mut targets.installed);
                let source = changes.source.key();
                installed = self.metadata.install(
                    &mut part.metadata,
                    &mut part.geometry,
                    &BTreeMap::new(),
                    MetadataChanges {
                        faces: &mut changes.faces,
                        marks: &mut changes.marks,
                        profiles: &mut changes.profiles,
                        threads: &mut changes.threads,
                        face_notes: &mut changes.face_notes,
                        created: &mut changes.created,
                        targets: &mut self.operation.command_targets,
                    },
                    &BTreeSet::new(),
                    source,
                )?;
                self.operation.changes.then(&changes)?;
            }
            let result = BatchResult {
                id: self.id,
                changes,
                vertices: unchanged(&self.references),
                curves: unchanged(&self.curve_references),
                surfaces: unchanged(&self.surface_references),
                edges: unchanged(&self.edge_references),
                faces: unchanged(&self.face_references),
                shells: unchanged(&self.shell_references),
                bodies,
                sheets,
                wireframes,
                made_marks: installed.marks,
                profiles: installed.profiles,
                made_threads: installed.made_threads,
                threads: installed.threads,
                made_face_notes: installed.made_face_notes,
            };
            return Ok(result);
        }
        let _ = part.warm_derived_parallel();
        let indexes = &part.derived()?.indexes;
        let mut affected_edges: BTreeMap<EdgeKey, EdgeAffected> = self
            .edges
            .iter()
            .filter_map(|(&id, draft)| {
                Some((
                    id.existing()?,
                    draft.as_ref().map(|d| d.affected).unwrap_or_default(),
                ))
            })
            .collect();
        for (vertex, draft) in self
            .vertices
            .iter()
            .filter_map(|(id, draft)| Some((id.existing()?, draft.as_ref())))
        {
            for &edge in indexes.vertex_edges.parents(vertex) {
                affected_edges.entry(edge).or_default().vertices |=
                    draft.is_none_or(|d| d.point_changed || d.tolerance_changed);
            }
        }
        for curve in self.curves.keys().filter_map(|id| id.existing()) {
            for &edge in indexes.curve_edges.parents(curve) {
                affected_edges.entry(edge).or_default().curve = true;
            }
        }
        let mut affected_faces = BTreeMap::<FaceKey, FaceAffected>::new();
        for (&edge, affected) in &affected_edges {
            for &face in indexes.edge_faces.parents(edge) {
                let parent = affected_faces.entry(face).or_default();
                parent.vertices |= affected.vertices;
                parent.boundary_keys = true;
                parent.edges |=
                    affected.curve || affected.placement || affected.range || affected.tolerance;
            }
        }
        self.surfaces
            .keys()
            .filter_map(|&id| id.existing())
            .flat_map(|key| indexes.surface_faces.parents(key))
            .for_each(|&key| affected_faces.entry(key).or_default().surface = true);
        for (&id, draft) in &self.faces {
            if let Some(key) = id.existing() {
                affected_faces.entry(key).or_default().extend(
                    draft
                        .as_ref()
                        .map(|d| d.affected)
                        .unwrap_or(FaceAffected::ALL),
                );
            }
        }
        let mut affected_shells: BTreeMap<ShellKey, ShellAffected> = self
            .shells
            .iter()
            .filter_map(|(&id, draft)| Some((id.existing()?, draft.as_ref()?.affected)))
            .collect();
        for edge in affected_edges.keys() {
            for &shell in indexes.edge_shells.parents(*edge) {
                let affected = affected_shells.entry(shell).or_default();
                affected.face_bounds = true;
                affected.indexed_members |= self
                    .edges
                    .get(&DraftId::Existing(edge.cast()))
                    .is_some_and(|draft| draft.as_ref().is_none_or(|d| d.affected.vertices));
            }
        }
        for vertex in self.vertices.keys().filter_map(|id| id.existing()) {
            for &shell in indexes.vertex_shells.parents(vertex) {
                affected_shells.entry(shell).or_default().face_bounds = true;
            }
        }
        for (&face, affected) in &affected_faces {
            let bounds_changed = affected.bounds_changed();
            for &shell in indexes.face_shells.parents(face) {
                let shell = affected_shells.entry(shell).or_default();
                shell.face_bounds |= bounds_changed;
                shell.indexed_members |= affected.loops;
            }
        }
        for surface in self.surfaces.keys().filter_map(|&id| id.existing()) {
            if indexes
                .surface_curves
                .parents(surface)
                .iter()
                .any(|key| !self.curves.contains_key(&DraftId::Existing(key.cast())))
            {
                return Err(OperationError::UnhandledSurfaceCurves {
                    part: part.key(),
                    surface,
                });
            }
        }
        let source = self.operation.part()?.context().clone();
        let part = &mut self.operation.working;
        part.complete = Arc::default();
        let target = part.stream.advance()?;
        let mut changes = ChangeMap {
            implicit_identity: true,
            source,
            target,
            vertices: BTreeMap::new(),
            curves: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            edges: BTreeMap::new(),
            faces: BTreeMap::new(),
            shells: BTreeMap::new(),
            bodies: BTreeMap::new(),
            sheets: BTreeMap::new(),
            wireframes: BTreeMap::new(),
            marks: BTreeMap::new(),
            profiles: BTreeMap::new(),
            threads: BTreeMap::new(),
            face_notes: BTreeMap::new(),
            created: BTreeSet::new(),
        };
        let mut targets = InstallTargets {
            shared: &self.operation.shared_supports,
            previous: &mut self.operation.command_targets,
            installed: BTreeSet::new(),
            created: &mut changes.created,
            source: changes.source.key(),
        };
        let cache = Arc::make_mut(&mut part.cache);
        cache.get_or_init(|| part.geometry.prepare_cache());
        let cache = cache.get_mut().ok_or(ContextError::Inconsistent)?;
        let derived = Arc::make_mut(&mut part.derived)
            .get_mut()
            .ok_or(ContextError::Inconsistent)?;
        let geometry = Arc::make_mut(&mut part.geometry);
        let resolved = install_records(
            &mut geometry.vertices,
            std::mem::take(&mut self.vertices)
                .into_iter()
                .map(|(id, record)| {
                    (
                        id,
                        Installation::Command(record.map(|draft| Arc::new(draft.record))),
                    )
                }),
            &self.references,
            &mut changes.vertices,
            Entity::Vertex,
            &mut targets,
            |_, _| Ok(()),
        )?;
        derived.indexes.revise_vertices(&changes.vertices)?;
        let surfaces = install_records(
            &mut geometry.surfaces,
            std::mem::take(&mut self.surfaces)
                .into_iter()
                .map(|(id, record)| (id, Installation::Command(record))),
            &self.surface_references,
            &mut changes.surfaces,
            Entity::Surface,
            &mut targets,
            |old, new| {
                let registration = Arc::make_mut(&mut derived.registration);
                if let Some((key, _)) = old {
                    registration.surface(key.cast(), None);
                }
                if let Some((key, shape)) = new {
                    registration.surface(key.cast(), Some(std::ptr::from_ref(shape) as usize));
                }
                Ok(())
            },
        )?;
        derived.indexes.revise_surfaces(&changes.surfaces)?;
        let curves = std::mem::take(&mut self.curves)
            .into_iter()
            .map(|(id, draft)| {
                let record = draft
                    .map(|draft| -> Result<_, OperationError> {
                        Ok(Arc::new(match draft {
                            CurveDraft::Free(curve) => StoredCurve::Free(curve),
                            CurveDraft::OnSurface {
                                surface,
                                pcurve,
                                depth,
                            } => {
                                let surface =
                                    resolve_handle(surface.id, &surfaces, &geometry.surfaces)?;
                                let depth =
                                    depth.unwrap_or_else(|| surface.depth().saturating_add(1));
                                StoredCurve::on_surface_at_depth(surface, pcurve, depth)
                                    .map_err(crate::part::PartError::Geometry)?
                            }
                        }))
                    })
                    .transpose()?;
                Ok((id, Installation::Command(record)))
            })
            .collect::<Result<Vec<_>, OperationError>>()?;
        let curves = install_records(
            &mut geometry.curves,
            curves,
            &self.curve_references,
            &mut changes.curves,
            Entity::Curve,
            &mut targets,
            |old, new| {
                derived.indexes.curve(old, new)?;
                let registration = Arc::make_mut(&mut derived.registration);
                if let Some((key, _)) = old {
                    registration.curve(key.cast(), None);
                }
                if let Some((key, curve)) = new {
                    registration.curve(key.cast(), Some(registration::CurveIdentity::of(curve)));
                }
                Ok(())
            },
        )?;
        derived.indexes.revise_curves(&changes.curves)?;
        let install_edge = |curve, ends: [DraftId; 2], placement, range, tolerance, maximum| {
            let curve = resolve_handle(curve, &curves, &geometry.curves)?;
            let [start, end] = ends.map(|id| resolve_handle(id, &resolved, &geometry.vertices));
            Ok::<_, OperationError>(Arc::new(Edge::new(
                curve,
                placement,
                range,
                [start?, end?],
                tolerance,
                maximum,
            )))
        };
        let mut edges = BTreeMap::new();
        for (id, draft) in std::mem::take(&mut self.edges) {
            let edge = draft
                .map(|d| {
                    install_edge(
                        d.curve.id,
                        d.ends.map(|v| v.id),
                        d.placement,
                        d.range,
                        d.tolerance,
                        d.maximum,
                    )
                })
                .transpose()?;
            edges.insert(id, Installation::Command(edge));
        }
        for &key in affected_edges.keys() {
            let id = DraftId::Existing(key.cast());
            if let std::collections::btree_map::Entry::Vacant(slot) = edges.entry(id) {
                let old = geometry.edges.get(key).ok_or(AccessError::Missing {
                    part: changes.source.key(),
                    entity: Entity::Edge(key),
                })?;
                slot.insert(Installation::Dependency(install_edge(
                    DraftId::Existing(old.curve.key.cast()),
                    old.ends().map(|v| DraftId::Existing(v.cast())),
                    old.placement_local,
                    old.range,
                    old.tolerance,
                    old.maximum,
                )?));
            }
        }
        let edges = install_records(
            &mut geometry.edges,
            edges,
            &self.edge_references,
            &mut changes.edges,
            Entity::Edge,
            &mut targets,
            |old, new| {
                let affected = old
                    .and_then(|(key, _)| affected_edges.get(&key))
                    .copied()
                    .unwrap_or_default();
                derived.indexes.edge(old, new, affected)?;
                cache.install_edge(old, new, affected);
                Ok(())
            },
        )?;
        derived.indexes.revise_edges(&changes.edges)?;
        let surface_handle = |id| resolve_handle(id, &surfaces, &geometry.surfaces);
        let edge_handle = |id| resolve_handle(id, &edges, &geometry.edges);
        let mut faces = BTreeMap::new();
        // Faces whose surface or its placement changed other than by a rigid motion: their marks'
        // parameters no longer hold, so only marks set in this batch carry over.
        let mut stale_marks = BTreeSet::new();
        for (id, draft) in std::mem::take(&mut self.faces) {
            let record = draft
                .map(|draft| {
                    if draft.colour.is_some()
                        || id
                            .existing()
                            .is_some_and(|key| part.metadata.face_colours.contains_key(&key))
                    {
                        self.metadata.faces.insert(id, draft.colour);
                    } else {
                        self.metadata.faces.remove(&id);
                    }
                    let surface = surface_handle(draft.surface.id)?;
                    let affected = id
                        .existing()
                        .and_then(|key| affected_faces.get(&key))
                        .copied()
                        .unwrap_or(draft.affected);
                    let original = draft.original.as_ref().filter(|_| {
                        !affected.rigid_motion
                            && (affected.surface || affected.placement || affected.edges)
                    });
                    let moved_surface = draft.original.as_ref().is_some_and(|original| {
                        !Arc::ptr_eq(&surface.pointer, &original.surface.pointer)
                            || original.placement_local != draft.placement
                    });
                    if moved_surface
                        && !affected.rigid_motion
                        && let Some(key) = id.existing()
                    {
                        stale_marks.insert(key);
                    }
                    let mut stale_pcurves = BTreeSet::new();
                    if let Some(original) = original {
                        for coedge in original.loops.iter().flatten() {
                            if let Some(pcurve) = &coedge.pcurve {
                                let key = coedge.edge.key;
                                let replacement = edges
                                    .get(&DraftId::Existing(key.cast()))
                                    .and_then(|key| geometry.edges.get(*key));
                                if moved_surface
                                    || replacement.is_some_and(|edge| {
                                        changed_pcurve_inputs(&coedge.edge, edge)
                                    })
                                {
                                    stale_pcurves.insert((key, Arc::as_ptr(pcurve)));
                                }
                            }
                        }
                    }
                    let loops = draft
                        .loops
                        .into_iter()
                        .map(|row| {
                            row.into_iter()
                                .map(|coedge| {
                                    let edge = edge_handle(coedge.edge.id)?;
                                    let key = coedge.edge.id.existing();
                                    let stale_pcurve =
                                        coedge.pcurve.as_ref().is_some_and(|pcurve| {
                                            key.is_some_and(|key| {
                                                stale_pcurves.contains(&(key, Arc::as_ptr(pcurve)))
                                            })
                                        });
                                    let mut made = coedge.for_edge(edge);
                                    if stale_pcurve {
                                        made.set_pcurve(None);
                                    }
                                    Ok::<_, OperationError>(made)
                                })
                                .collect::<Result<_, _>>()
                        })
                        .collect::<Result<_, _>>()?;
                    Ok::<_, OperationError>(Arc::new(Face {
                        surface,
                        placement_local: draft.placement,
                        same_sense: draft.same_sense,
                        loops,
                        tolerance: draft.tolerance,
                        maximum: draft.maximum,
                    }))
                })
                .transpose()?;
            faces.insert(id, Installation::Command(record));
        }
        for (&key, affected) in &affected_faces {
            let id = DraftId::Existing(key.cast());
            if let std::collections::btree_map::Entry::Vacant(slot) = faces.entry(id) {
                let original = geometry.faces.get(key).ok_or(AccessError::Missing {
                    part: changes.source.key(),
                    entity: Entity::Face(key),
                })?;
                let mut face = original.as_ref().clone();
                face.surface = surface_handle(DraftId::Existing(face.surface.key.cast()))?;
                let changed_surface =
                    !Arc::ptr_eq(&face.surface.pointer, &original.surface.pointer);
                if changed_surface && !affected.rigid_motion {
                    stale_marks.insert(key);
                }
                for coedge in face.loops.iter_mut().flatten() {
                    let edge = edge_handle(DraftId::Existing(coedge.edge.key.cast()))?;
                    let stale_pcurve = changed_surface
                        || (affected.edges && changed_pcurve_inputs(&coedge.edge, &edge));
                    let mut made = coedge.for_edge(edge);
                    if stale_pcurve {
                        made.set_pcurve(None);
                    }
                    *coedge = made;
                }
                slot.insert(Installation::Dependency(Arc::new(face)));
            }
        }
        let mut body_drafts = std::mem::take(&mut self.bodies);
        let mut sheet_drafts = std::mem::take(&mut self.sheets);
        let mut wireframe_drafts = std::mem::take(&mut self.wireframes);
        let mut part_bounds_changed = owners_moved(&part.owners.bodies, &body_drafts)
            || owners_moved(&part.owners.sheets, &sheet_drafts)
            || owners_moved(&part.owners.wireframes, &wireframe_drafts);
        let mut unprepared = Vec::new();
        let edge = |key: EdgeKey| edge_handle(DraftId::Existing(key.cast())).ok();
        let vertex = |key: VertexKey| {
            resolve_handle(DraftId::Existing(key.cast()), &resolved, &geometry.vertices).ok()
        };
        let faces = install_records(
            &mut geometry.faces,
            faces,
            &self.face_references,
            &mut changes.faces,
            Entity::Face,
            &mut targets,
            |old, new| {
                let affected = old
                    .and_then(|(key, _)| affected_faces.get(&key))
                    .copied()
                    .unwrap_or(FaceAffected::ALL);
                part_bounds_changed |= old.is_none() || new.is_none() || affected.bounds_changed();
                derived.indexes.face(old, new, affected)?;
                let held = old.and_then(|(key, _)| derived.faces.remove(key));
                let prepared = cache.install_face(old, new, held, affected, edge, vertex);
                if let Some((key, _)) = new {
                    match prepared {
                        Some(prepared) => {
                            derived.faces.insert(key, prepared);
                        }
                        None => unprepared.push(key),
                    }
                }
                Ok(())
            },
        )?;
        derived.indexes.revise_faces(&changes.faces)?;
        let unprepared = unprepared
            .into_iter()
            .map(|key| {
                let face = geometry.faces.get(key).ok_or(ContextError::Inconsistent)?;
                Ok((key, face.as_ref()))
            })
            .collect::<Result<Vec<_>, ContextError>>()?;
        for (key, prepared) in crate::part::levels::prepare_faces(unprepared) {
            derived.faces.insert(key, prepared);
        }
        let mut shells = BTreeMap::new();
        let face_handle = |id| resolve_handle(id, &faces, &geometry.faces);
        for (id, draft) in std::mem::take(&mut self.shells) {
            let record = draft
                .map(|draft| {
                    let contents = draft.contents.try_map(
                        |f| face_handle(f.id),
                        |e| resolve_handle(e.id, &edges, &geometry.edges),
                        |v| resolve_handle(v.id, &resolved, &geometry.vertices),
                    )?;
                    install_shell(contents)
                })
                .transpose()?;
            shells.insert(id, Installation::Command(record));
        }
        for &key in affected_shells.keys() {
            let id = DraftId::Existing(key.cast());
            if let std::collections::btree_map::Entry::Vacant(slot) = shells.entry(id) {
                let original = geometry.shells.get(key).ok_or(AccessError::Missing {
                    part: changes.source.key(),
                    entity: Entity::Shell(key),
                })?;
                let contents = original
                    .contents()
                    .try_map(
                        |f| face_handle(DraftId::Existing(f.key.cast())),
                        |e| {
                            resolve_handle(DraftId::Existing(e.key.cast()), &edges, &geometry.edges)
                        },
                        |v| {
                            resolve_handle(
                                DraftId::Existing(v.key.cast()),
                                &resolved,
                                &geometry.vertices,
                            )
                        },
                    )
                    .map_err(|error| match error {
                        OperationError::Removed => {
                            OperationError::RemovedMember(Entity::Shell(key))
                        }
                        other => other,
                    })?;
                slot.insert(Installation::Dependency(install_shell(contents)?));
            }
        }
        let shells = install_records(
            &mut geometry.shells,
            shells,
            &self.shell_references,
            &mut changes.shells,
            Entity::Shell,
            &mut targets,
            |old, new| {
                let affected = old
                    .and_then(|(key, _)| affected_shells.get(&key))
                    .copied()
                    .unwrap_or_default();
                if old
                    .into_iter()
                    .chain(new)
                    .any(|(_, shell)| !matches!(shell.contents(), ShellContents::Faces(_)))
                {
                    part_bounds_changed |=
                        old.is_none() || new.is_none() || affected.tree_inputs_changed();
                }
                derived.indexes.shell(old, new, affected)?;
                cache.install_shell(old.map(|(key, _)| key), new.map(|(key, _)| key), affected);
                Ok(())
            },
        )?;
        let resolve_shell =
            |id| resolve_handle(id, &shells, &geometry.shells).map(|handle| handle.key);
        let changed_shells = &changes.shells;
        let body_records = owner_installations(
            (&part.owners.bodies, &part.shell_owners, &part.retired_slots),
            &mut body_drafts,
            changed_shells,
            &resolve_shell,
            geometry,
        )?;
        let sheet_records = owner_installations(
            (&part.owners.sheets, &part.shell_owners, &part.retired_slots),
            &mut sheet_drafts,
            changed_shells,
            &resolve_shell,
            geometry,
        )?;
        let wireframe_records = owner_installations(
            (
                &part.owners.wireframes,
                &part.shell_owners,
                &part.retired_slots,
            ),
            &mut wireframe_drafts,
            changed_shells,
            &resolve_shell,
            geometry,
        )?;
        release_shells(&part.owners.bodies, &body_records, &mut part.shell_owners);
        release_shells(&part.owners.sheets, &sheet_records, &mut part.shell_owners);
        release_shells(
            &part.owners.wireframes,
            &wireframe_records,
            &mut part.shell_owners,
        );
        let mut bodies = install_owners(
            (
                &mut part.owners.bodies,
                &mut part.shell_owners,
                &mut part.retired_slots,
            ),
            body_records,
            &body_drafts.references,
            &mut changes.bodies,
            &mut targets,
        )?;
        let mut sheets = install_owners(
            (
                &mut part.owners.sheets,
                &mut part.shell_owners,
                &mut part.retired_slots,
            ),
            sheet_records,
            &sheet_drafts.references,
            &mut changes.sheets,
            &mut targets,
        )?;
        let mut wireframes = install_owners(
            (
                &mut part.owners.wireframes,
                &mut part.shell_owners,
                &mut part.retired_slots,
            ),
            wireframe_records,
            &wireframe_drafts.references,
            &mut changes.wireframes,
            &mut targets,
        )?;
        if !body_drafts.placements.is_empty() {
            bodies.extend(install_placements(
                part,
                &mut body_drafts,
                &mut changes.bodies,
                &mut targets,
            )?);
        }
        if !sheet_drafts.placements.is_empty() {
            sheets.extend(install_placements(
                part,
                &mut sheet_drafts,
                &mut changes.sheets,
                &mut targets,
            )?);
        }
        if !wireframe_drafts.placements.is_empty() {
            wireframes.extend(install_placements(
                part,
                &mut wireframe_drafts,
                &mut changes.wireframes,
                &mut targets,
            )?);
        }
        targets.previous.append(&mut targets.installed);
        let source = changes.source.key();
        let installed = self.metadata.install(
            &mut part.metadata,
            &mut part.geometry,
            &faces,
            MetadataChanges {
                faces: &mut changes.faces,
                marks: &mut changes.marks,
                profiles: &mut changes.profiles,
                threads: &mut changes.threads,
                face_notes: &mut changes.face_notes,
                created: targets.created,
                targets: targets.previous,
            },
            &stale_marks,
            source,
        )?;
        if part_bounds_changed {
            part.placed_bounds = Arc::default();
        }
        if self.operation.shared_supports.is_empty() {
            self.operation.changes.then(&changes)?;
        } else {
            // Scoped callers follow the replacement. The whole part retains the original
            // support for its other users and gains a separate support for the selection.
            let mut global = changes.clone();
            for key in &self.operation.shared_supports {
                let added = match *key {
                    Entity::Curve(k) => global.curves.remove(&k).flatten().map(Entity::Curve),
                    Entity::Surface(k) => global.surfaces.remove(&k).flatten().map(Entity::Surface),
                    _ => None,
                };
                global.created.extend(added);
            }
            self.operation.changes.then(&global)?;
        }
        let result = BatchResult {
            id: self.id,
            changes,
            vertices: resolved,
            curves,
            surfaces,
            edges,
            faces,
            shells,
            bodies,
            sheets,
            wireframes,
            made_marks: installed.marks,
            profiles: installed.profiles,
            made_threads: installed.made_threads,
            threads: installed.threads,
            made_face_notes: installed.made_face_notes,
        };
        Ok(result)
    }
}

/// Whether a batch changes the shells an owner holds, adds or removes an owner, or moves one.
fn owners_moved<R: OwnerKind>(table: &SlotMap<R, Arc<R>>, drafts: &OwnerDrafts) -> bool {
    !drafts.placements.is_empty()
        || drafts.drafts.iter().any(|(id, draft)| {
            match (id.existing().and_then(|key| table.get(key)), draft) {
                (Some(old), Some(new)) => {
                    new.bounding.id.existing() != Some(old.bounding())
                        || !new.voids.iter().map(|shell| shell.id.existing()).eq(old
                            .voids()
                            .iter()
                            .copied()
                            .map(Some))
                }
                _ => true,
            }
        })
}

type OwnerState<'a, R> = (
    &'a SlotMap<R, Arc<R>>,
    &'a BTreeMap<ShellKey, Owner>,
    &'a BTreeMap<Owner, u32>,
);

/// The records a batch installs for one kind of owner: those its commands staged, and a revision
/// of each owner that holds a changed shell.
fn owner_installations<R: OwnerKind>(
    (table, shell_owners, retired): OwnerState<'_, R>,
    drafts: &mut OwnerDrafts,
    changed_shells: &BTreeMap<ShellKey, Option<ShellKey>>,
    resolve_shell: &impl Fn(DraftId) -> Result<ShellKey, OperationError>,
    geometry: &Geometry,
) -> Result<BTreeMap<DraftId, Installation<R>>, OperationError> {
    let mut records = BTreeMap::new();
    for (id, draft) in std::mem::take(&mut drafts.drafts) {
        let existing = id
            .existing()
            .and_then(|key| table.get(key).map(|record| (key, record)));
        let record = draft
            .map(|draft| {
                let voids = draft
                    .voids
                    .into_iter()
                    .map(|shell| resolve_shell(shell.id))
                    .collect::<Result<_, _>>()?;
                let placement = drafts
                    .placements
                    .remove(&id)
                    .or_else(|| existing.map(|(_, record)| record.placement()))
                    .unwrap_or_else(BodyPlacement::identity);
                prepare_owner(
                    R::made(
                        existing.map(|(key, record)| record.first_key().unwrap_or(key)),
                        resolve_shell(draft.bounding.id)?,
                        voids,
                        placement,
                        draft.colour,
                    ),
                    geometry,
                )
            })
            .transpose()?;
        records.insert(id, Installation::Command(record));
    }
    let tables =
        |first: Owner| R::key_of(first).and_then(|first| current_key(first, table, retired));
    for key in changed_shells
        .keys()
        .filter_map(|shell| tables(*shell_owners.get(shell)?))
    {
        let id = DraftId::Existing(key.cast());
        if let std::collections::btree_map::Entry::Vacant(slot) = records.entry(id) {
            let original = table.get(key).ok_or(ContextError::Inconsistent)?;
            let resolve = |shell: ShellKey| {
                resolve_shell(DraftId::Existing(shell.cast())).map_err(|error| match error {
                    OperationError::Removed => OperationError::RemovedMember(R::entity(key)),
                    other => other,
                })
            };
            let placement = drafts.placements.remove(&id);
            let record = prepare_owner(
                R::made(
                    Some(original.first_key().unwrap_or(key)),
                    resolve(original.bounding())?,
                    original
                        .voids()
                        .iter()
                        .copied()
                        .map(resolve)
                        .collect::<Result<_, _>>()?,
                    placement.unwrap_or(original.placement()),
                    original.colour(),
                ),
                geometry,
            )?;
            slot.insert(if placement.is_some() {
                Installation::Command(Some(record))
            } else {
                Installation::Dependency(record)
            });
        }
    }
    Ok(records)
}

/// Removes the shells of the owners about to be replaced from the index of shell owners.
fn release_shells<R: OwnerKind>(
    table: &SlotMap<R, Arc<R>>,
    records: &BTreeMap<DraftId, Installation<R>>,
    shell_owners: &mut Arc<BTreeMap<ShellKey, Owner>>,
) {
    for old in records
        .keys()
        .filter_map(|id| id.existing())
        .filter_map(|key| table.get(key))
    {
        let owners = Arc::make_mut(shell_owners);
        for shell in old.shells() {
            owners.remove(&shell);
        }
    }
}

type OwnerTablesMut<'a, R> = (
    &'a mut Arc<SlotMap<R, Arc<R>>>,
    &'a mut Arc<BTreeMap<ShellKey, Owner>>,
    &'a mut Arc<BTreeMap<Owner, u32>>,
);

fn install_owners<R: OwnerKind>(
    (table, shell_owners, retired): OwnerTablesMut<'_, R>,
    records: BTreeMap<DraftId, Installation<R>>,
    references: &BTreeSet<DraftId>,
    changes: &mut BTreeMap<Key<R>, Option<Key<R>>>,
    targets: &mut InstallTargets<'_>,
) -> Result<BTreeMap<DraftId, Key<R>>, OperationError> {
    if records.is_empty() {
        return Ok(references
            .iter()
            .filter_map(|&id| Some((id, id.existing()?)))
            .collect());
    }
    let resolved = install_records(
        Arc::make_mut(table),
        records,
        references,
        changes,
        R::entity,
        targets,
        |_, _| Ok(()),
    )?;
    let owners = Arc::make_mut(shell_owners);
    for (&id, &key) in &resolved {
        if id.existing() == Some(key) {
            continue;
        }
        let record = table.get(key).ok_or(ContextError::Inconsistent)?;
        let first = record.first_key().unwrap_or(key);
        if first.index() != key.index() {
            Arc::make_mut(retired).insert(R::owner(first), key.index());
        }
        for shell in record.shells() {
            if owners.insert(shell, R::owner(first)).is_some() {
                return Err(OperationError::SharedShell(shell));
            }
        }
    }
    Ok(resolved)
}

fn prepare_owner<R: OwnerKind>(
    mut record: R,
    geometry: &Geometry,
) -> Result<Arc<R>, OperationError> {
    let limit = record.shells().try_fold(0.0_f64, |limit, key| {
        Ok::<_, OperationError>(
            limit.max(
                geometry
                    .shells
                    .get(key)
                    .ok_or(OperationError::Removed)?
                    .coordinate_limit_local(),
            ),
        )
    })?;
    record.set_coordinate_limit_local(limit);
    check_placement(&record, geometry)?;
    Ok(Arc::new(record))
}

fn check_placement<R: OwnerKind>(record: &R, geometry: &Geometry) -> Result<(), OperationError> {
    let pose = record.placement().rigid();
    // Reserve a factor of 16 for rotation products and sums, then half the range for translation.
    const LOCAL_LIMIT: f64 = f64::MAX / 32.;
    const TRANSLATION_LIMIT: f64 = f64::MAX / 2.;
    if pose == golf_spaces::Rigid::IDENTITY
        || (record.coordinate_limit_local() <= LOCAL_LIMIT
            && pose.translation().abs().max_element() <= TRANSLATION_LIMIT)
    {
        return Ok(());
    }
    if record.shells().all(|key| {
        geometry
            .shells
            .get(key)
            .is_some_and(|shell| shell.fits_placement(pose))
    }) {
        Ok(())
    } else {
        Err(OperationError::InvalidPlacement)
    }
}

fn install_placements<R: OwnerKind>(
    part: &mut Part,
    drafts: &mut OwnerDrafts,
    changes: &mut BTreeMap<Key<R>, Option<Key<R>>>,
    targets: &mut InstallTargets<'_>,
) -> Result<BTreeMap<DraftId, Key<R>>, OperationError> {
    let revisions = std::mem::take(&mut drafts.placements)
        .into_iter()
        .map(|(id, placement)| {
            let key = id.existing().ok_or(OperationError::Removed)?;
            let original = R::table(part).get(key).ok_or(OperationError::Removed)?;
            let record = original.placed(original.first_key().unwrap_or(key), placement);
            check_placement(&record, &part.geometry)?;
            Ok((id, Installation::Command(Some(Arc::new(record)))))
        })
        .collect::<Result<Vec<_>, OperationError>>()?;
    let resolved = install_records(
        Arc::make_mut(R::table_mut(part)),
        revisions,
        &drafts.references,
        changes,
        R::entity,
        targets,
        |_, _| Ok(()),
    )?;
    for (&id, &key) in &resolved {
        if id
            .existing()
            .is_some_and(|old: Key<R>| old.index() != key.index())
        {
            let first = R::table(part)
                .get(key)
                .and_then(|record| record.first_key())
                .ok_or(ContextError::Inconsistent)?;
            Arc::make_mut(&mut part.retired_slots).insert(R::owner(first), key.index());
        }
    }
    part.placed_bounds = Arc::default();
    Ok(resolved)
}

fn install_shell(contents: crate::part::ShellRecords) -> Result<Arc<Shell>, OperationError> {
    if let ShellContents::Wire(edges) = &contents
        && !edges.is_empty()
    {
        let mut adjacent = BTreeMap::<_, Vec<_>>::new();
        let mut keys = BTreeSet::new();
        for edge in edges {
            if !keys.insert(edge.key) {
                return Err(OperationError::InvalidWire);
            }
            let [a, b] = edge.ends();
            adjacent.entry(a).or_default().push(b);
            adjacent.entry(b).or_default().push(a);
        }
        let mut reachable = vec![*adjacent.keys().next().ok_or(OperationError::InvalidWire)?];
        while let Some(vertex) = reachable.pop() {
            if let Some(mut neighbours) = adjacent.remove(&vertex) {
                reachable.append(&mut neighbours);
            }
        }
        if !adjacent.is_empty() {
            return Err(OperationError::InvalidWire);
        }
    }
    Ok(Arc::new(Shell::from_contents(contents)))
}

/// The marks, profiles, threads and face notes a batch made.
#[derive(Default)]
struct Installed {
    /// Each mark made, with the marks it came from.
    marks: Vec<(MarkKey, Vec<SourceEntity>)>,
    /// The key of each profile added or replaced, in the order of the edits.
    profiles: Vec<ProfileKey>,
    /// Each thread added, with the threads it came from.
    made_threads: Vec<(ThreadKey, Vec<SourceEntity>)>,
    /// The key of each thread added or replaced, in the order of the edits.
    threads: Vec<ThreadKey>,
    /// Each face note added, with the face notes it came from.
    made_face_notes: Vec<(FaceNoteKey, Vec<SourceEntity>)>,
}

/// Where `MetadataEdit::install` records what it changes.
struct MetadataChanges<'a> {
    faces: &'a mut BTreeMap<FaceKey, Option<FaceKey>>,
    marks: &'a mut BTreeMap<MarkKey, Option<MarkKey>>,
    profiles: &'a mut BTreeMap<ProfileKey, Option<ProfileKey>>,
    threads: &'a mut BTreeMap<ThreadKey, Option<ThreadKey>>,
    face_notes: &'a mut BTreeMap<FaceNoteKey, Option<FaceNoteKey>>,
    created: &'a mut BTreeSet<Entity>,
    targets: &'a mut BTreeSet<Entity>,
}

impl MetadataEdit {
    fn install(
        &mut self,
        metadata: &mut Arc<Metadata>,
        geometry: &mut Arc<Geometry>,
        resolved: &BTreeMap<DraftId, FaceKey>,
        MetadataChanges {
            faces: changes,
            marks: mark_changes,
            profiles: profile_changes,
            threads: thread_changes,
            face_notes: note_changes,
            created,
            targets,
        }: MetadataChanges<'_>,
        stale_marks: &BTreeSet<FaceKey>,
        part: PartKey,
    ) -> Result<Installed, OperationError> {
        if let Some(colour) = self.colour {
            Arc::make_mut(metadata).colour = colour;
        }
        if let Some(name) = self.name.take() {
            Arc::make_mut(metadata).name = Some(name);
        }
        if let Some(program) = self.program.take() {
            Arc::make_mut(metadata).program = Some(program);
        }
        if let Some(product) = self.product.take() {
            Arc::make_mut(metadata).product = product;
        }
        for (&old, &new) in changes.iter() {
            if let Some(colour) = metadata.face_colours.get(&old).copied() {
                let colours = &mut Arc::make_mut(metadata).face_colours;
                colours.remove(&old);
                if let Some(key) = new {
                    colours.insert(key, colour);
                }
            }
        }
        for (&old, &new) in changes.iter() {
            if let Some(marks) = metadata.face_marks.get(&old).cloned() {
                let held = &mut Arc::make_mut(metadata).face_marks;
                held.remove(&old);
                if let Some(key) = new.filter(|_| !stale_marks.contains(&old)) {
                    held.insert(key, marks);
                }
            }
        }
        let mut made = Vec::new();
        let mut taken = BTreeSet::new();
        for (id, inputs) in std::mem::take(&mut self.marks) {
            let key = match id.existing() {
                Some(old) => *changes.entry(old).or_insert(Some(old)),
                None => resolved.get(&id).copied(),
            };
            let Some(key) = key else {
                continue;
            };
            targets.insert(Entity::Face(key));
            let records = &mut Arc::make_mut(geometry).marks;
            let mut keys = Vec::with_capacity(inputs.len());
            for input in inputs {
                if let MarkInput::Kept(old) | MarkInput::Continues(old, _) = input {
                    if !records.contains_key(old) {
                        return Err(AccessError::Missing {
                            part,
                            entity: Entity::Mark(old),
                        }
                        .into());
                    }
                    if !taken.insert(old) {
                        return Err(OperationError::RepeatedMark(old));
                    }
                }
                keys.push(match input {
                    MarkInput::Kept(old) => old,
                    MarkInput::Continues(old, mark) => {
                        let new = records.insert(Arc::new(mark));
                        mark_changes.insert(old, Some(new));
                        new
                    }
                    MarkInput::Made(mark, sources) => {
                        let new = records.insert(Arc::new(mark));
                        created.insert(Entity::Mark(new));
                        made.push((new, sources));
                        new
                    }
                });
            }
            let held = &mut Arc::make_mut(metadata).face_marks;
            match keys.is_empty() {
                true => held.remove(&key),
                false => held.insert(key, keys.into()),
            };
        }
        if !geometry.marks.is_empty() {
            let mut held = BTreeSet::new();
            for &mark in metadata.face_marks.values().flat_map(|keys| keys.iter()) {
                if !held.insert(mark) || mark_changes.get(&mark).is_some_and(Option::is_some) {
                    return Err(OperationError::RepeatedMark(mark));
                }
            }
            let loose = geometry
                .marks
                .keys()
                .filter(|mark| !held.contains(mark))
                .collect::<Vec<_>>();
            if !loose.is_empty() {
                let records = &mut Arc::make_mut(geometry).marks;
                for mark in loose {
                    records.remove(mark);
                    mark_changes.entry(mark).or_insert(None);
                }
            }
        }
        for (&id, &colour) in &self.faces {
            let key = match id.existing() {
                Some(old) => *changes.entry(old).or_insert(Some(old)),
                None => resolved.get(&id).copied(),
            };
            if let Some(key) = key {
                targets.insert(Entity::Face(key));
                if metadata.face_colours.get(&key).copied() == colour {
                    continue;
                }
                let colours = &mut Arc::make_mut(metadata).face_colours;
                match colour {
                    Some(colour) => colours.insert(key, colour),
                    None => colours.remove(&key),
                };
            }
        }
        let mut profiles = Vec::new();
        for edit in std::mem::take(&mut self.profiles) {
            let records = &mut Arc::make_mut(geometry).profiles;
            let missing = |key| AccessError::Missing {
                part,
                entity: Entity::Profile(key),
            };
            match edit {
                ProfileEdit::Add(profile) => {
                    let new = records.insert(Arc::new(profile));
                    created.insert(Entity::Profile(new));
                    profiles.push(new);
                }
                ProfileEdit::Replace(key, profile) => {
                    *records.get_mut(key).ok_or_else(|| missing(key))? = Arc::new(profile);
                    profiles.push(key);
                }
                ProfileEdit::Remove(old) => {
                    records.remove(old).ok_or_else(|| missing(old))?;
                    profile_changes.insert(old, None);
                }
            }
        }
        // A face replaced one for one keeps its threads unless its surface moved; a face removed
        // or rebuilt on another surface leaves them. A thread set in this batch follows each face
        // its caller named that the batch replaces.
        let follow = |faces: &[FaceKey], set: bool| -> Vec<FaceKey> {
            faces
                .iter()
                .filter_map(|&face| match changes.get(&face) {
                    None => Some(face),
                    Some(&new) => new.filter(|_| set || !stale_marks.contains(&face)),
                })
                .collect()
        };
        if !changes.is_empty() {
            let moved = geometry
                .threads
                .iter()
                .filter_map(|(key, thread)| {
                    let faces = follow(&thread.faces, false);
                    (faces != thread.faces).then_some((key, faces))
                })
                .collect::<Vec<_>>();
            for (key, faces) in moved {
                if let Some(thread) = Arc::make_mut(geometry).threads.get_mut(key) {
                    Arc::make_mut(thread).faces = faces;
                }
            }
        }
        let mut made_threads = Vec::new();
        let mut threads = Vec::new();
        for edit in std::mem::take(&mut self.threads) {
            let records = &mut Arc::make_mut(geometry).threads;
            let missing = |key| AccessError::Missing {
                part,
                entity: Entity::Thread(key),
            };
            match edit {
                ThreadEdit::Add(mut thread, faces, sources) => {
                    thread.faces = faces
                        .into_iter()
                        .filter_map(|id| match id.existing() {
                            Some(old) => follow(&[old], true).pop(),
                            None => resolved.get(&id).copied(),
                        })
                        .collect();
                    let new = records.insert(Arc::new(thread));
                    created.insert(Entity::Thread(new));
                    made_threads.push((new, sources));
                    threads.push(new);
                }
                ThreadEdit::Replace(key, mut thread) => {
                    thread.faces = follow(&thread.faces, true);
                    *records.get_mut(key).ok_or_else(|| missing(key))? = Arc::new(thread);
                    threads.push(key);
                }
                ThreadEdit::Remove(old) => {
                    records.remove(old).ok_or_else(|| missing(old))?;
                    thread_changes.insert(old, None);
                }
            }
        }
        // A face note follows each face replaced one for one, whatever its surface; a face removed
        // leaves it.
        if !changes.is_empty() {
            let moved = geometry
                .face_notes
                .iter()
                .filter_map(|(key, note)| {
                    let faces = follow(&note.faces, true);
                    (faces != note.faces).then_some((key, faces))
                })
                .collect::<Vec<_>>();
            for (key, faces) in moved {
                if let Some(note) = Arc::make_mut(geometry).face_notes.get_mut(key) {
                    Arc::make_mut(note).faces = faces;
                }
            }
        }
        let mut made_face_notes = Vec::new();
        for edit in std::mem::take(&mut self.face_notes) {
            let records = &mut Arc::make_mut(geometry).face_notes;
            let missing = |key| AccessError::Missing {
                part,
                entity: Entity::FaceNote(key),
            };
            match edit {
                FaceNoteEdit::Add(mut note, faces, sources) => {
                    note.faces = faces
                        .into_iter()
                        .filter_map(|id| match id.existing() {
                            Some(old) => follow(&[old], true).pop(),
                            None => resolved.get(&id).copied(),
                        })
                        .collect();
                    let new = records.insert(Arc::new(note));
                    created.insert(Entity::FaceNote(new));
                    made_face_notes.push((new, sources));
                }
                FaceNoteEdit::Replace(key, mut note) => {
                    note.faces = follow(&note.faces, true);
                    *records.get_mut(key).ok_or_else(|| missing(key))? = Arc::new(note);
                }
                FaceNoteEdit::Remove(old) => {
                    records.remove(old).ok_or_else(|| missing(old))?;
                    note_changes.insert(old, None);
                }
            }
        }
        Ok(Installed {
            marks: made,
            profiles,
            made_threads,
            threads,
            made_face_notes,
        })
    }
}

fn changed_pcurve_inputs(old: &Edge, new: &Edge) -> bool {
    !Arc::ptr_eq(&old.curve.pointer, &new.curve.pointer)
        || old.placement_local != new.placement_local
        || new.range.0.0 < old.range.0.0
        || new.range.1.0 > old.range.1.0
}

enum Installation<T> {
    Command(Option<Arc<T>>),
    Dependency(Arc<T>),
}

struct InstallTargets<'a> {
    shared: &'a BTreeSet<Entity>,
    previous: &'a mut BTreeSet<Entity>,
    installed: BTreeSet<Entity>,
    created: &'a mut BTreeSet<Entity>,
    source: PartKey,
}

fn install_records<T: Keyed>(
    table: &mut SlotMap<T::Kind, Arc<T>>,
    records: impl IntoIterator<Item = (DraftId, Installation<T>)>,
    references: &BTreeSet<DraftId>,
    changes: &mut BTreeMap<Key<T::Kind>, Option<Key<T::Kind>>>,
    entity: fn(Key<T::Kind>) -> Entity,
    targets: &mut InstallTargets<'_>,
    mut installed: impl FnMut(
        Option<(Key<T::Kind>, &T)>,
        Option<(Key<T::Kind>, &T)>,
    ) -> Result<(), ContextError>,
) -> Result<BTreeMap<DraftId, Key<T::Kind>>, OperationError> {
    let mut resolved = BTreeMap::new();
    for (id, installation) in records {
        let (record, command) = match installation {
            Installation::Command(record) => (record, true),
            Installation::Dependency(record) => (Some(record), false),
        };
        let old = match id {
            DraftId::Existing(key) => Some(key.cast()),
            DraftId::Added(_) => None,
        };
        let previous = old
            .map(|key| {
                let record = if targets.shared.contains(&entity(key)) {
                    table.reserve(key)
                } else {
                    table.remove(key)
                };
                record
                    .map(|record| (key, record))
                    .ok_or(AccessError::Missing {
                        part: targets.source,
                        entity: entity(key),
                    })
            })
            .transpose()?;
        let next = record.map(|record| table.insert(record));
        installed(
            previous
                .as_ref()
                .map(|(key, record)| (*key, record.as_ref())),
            next.and_then(|key| table.get(key).map(|record| (key, record.as_ref()))),
        )?;
        let previous_target = old.is_some_and(|key| targets.previous.remove(&entity(key)));
        if let Some(key) = old {
            changes.insert(key, next);
        }
        if let Some(key) = next {
            if previous_target || command {
                targets.installed.insert(entity(key));
            }
            if old.is_none() {
                targets.created.insert(entity(key));
            }
            resolved.insert(id, key);
        }
    }
    references.iter().for_each(|&id| {
        if let DraftId::Existing(key) = id {
            let key = key.cast();
            if table.contains_key(key) {
                resolved.entry(id).or_insert(key);
            }
        }
    });
    Ok(resolved)
}

fn resolve_handle<T: Keyed>(
    id: DraftId,
    resolved: &BTreeMap<DraftId, Key<T::Kind>>,
    table: &SlotMap<T::Kind, Arc<T>>,
) -> Result<Handle<T>, OperationError> {
    let key = resolved
        .get(&id)
        .copied()
        .or_else(|| id.existing())
        .ok_or(OperationError::Removed)?;
    let record = table.get(key).ok_or(OperationError::Removed)?;
    Ok(Handle::new(key, record.clone()))
}
