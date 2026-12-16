/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

impl Operation {
    /// Reflects every record of the part in `mirror`, in one batch.
    ///
    /// # Errors
    ///
    /// [`OperationError::InvalidPlacement`] where a reflected placement is not finite, and the
    /// operation's earlier failure.
    pub fn mirror_by(
        &mut self,
        mirror: &crate::geometry::Mirror,
    ) -> Result<BatchResult, OperationError> {
        self.step(|operation| {
            let mut batch = operation.batch()?;
            match batch.stage_mirror(mirror) {
                Ok(()) => batch.materialize(),
                Err(error @ OperationError::InvalidPlacement) => batch.operation.fail(error),
                Err(error) => Err(error),
            }
        })
    }

    /// Expresses all records in the supplied working frame. Each owner's placement then
    /// becomes the identity, so part-frame reads also return working-frame coordinates.
    pub fn express_in_frame(
        &mut self,
        frame: crate::geometry::BodyPlacement,
    ) -> Result<BatchResult, OperationError> {
        self.step(|operation| {
            let part = operation.part()?;
            let members = part
                .owners()
                .map(|owner| Ok((owner, part.owner_placement(owner)?)))
                .collect::<Result<Vec<_>, OperationError>>()?;
            let mut batch = operation.batch()?;
            for (key, placement) in members {
                if placement != frame {
                    let motion = frame
                        .inverse()
                        .and_then(|inv| inv.compose(placement))
                        .map_err(|_| OperationError::InvalidPlacement)?;
                    batch.reframe_records(key, motion.rigid())?;
                }
                let owner = batch.owner(key)?;
                batch.set_owner_placement(owner, BodyPlacement::identity())?;
            }
            batch.materialize()
        })
    }

    /// Moves the body, sheet or wireframe `owner` by `motion`, changing only its placement, in one
    /// batch.
    ///
    /// # Errors
    ///
    /// [`OperationError::InvalidPlacement`] where `motion` is not rigid or the moved placement is
    /// not finite, and [`OperationError::Access`] where the part has no such owner.
    pub fn move_owner_by(
        &mut self,
        owner: Owner,
        motion: &crate::geometry::Isometry<3>,
    ) -> Result<BatchResult, OperationError> {
        self.step(|operation| {
            let current = operation.part()?.owner_placement(owner)?;
            let rigid =
                golf_spaces::Rigid::new(*motion).map_err(|_| OperationError::InvalidPlacement)?;
            let placement = if rigid == golf_spaces::Rigid::IDENTITY {
                current
            } else {
                BodyPlacement::from_rigid(
                    rigid
                        .compose(current.rigid())
                        .map_err(|_| OperationError::InvalidPlacement)?,
                )
            };
            let part = operation.part()?;
            let faces = part.owner_members(owner)?.faces;
            let threads = part
                .threads()
                .filter(|(_, thread)| {
                    !thread.faces.is_empty() && thread.faces.iter().all(|f| faces.contains(f))
                })
                .map(|(key, thread)| Ok((key, thread.moved(rigid)?)))
                .collect::<Result<Vec<_>, crate::geometry::GeometryError>>()
                .map_err(|_| OperationError::InvalidPlacement)?;
            let mut batch = operation.batch()?;
            let reference = batch.owner(owner)?;
            batch.set_owner_placement(reference, placement)?;
            for (key, thread) in threads {
                batch.replace_thread(key, thread)?;
            }
            batch.materialize()
        })
    }

    /// Moves the current candidate in one batch, preserving parameter-space caches.
    pub fn move_by(
        &mut self,
        isometry: &crate::geometry::Isometry<3>,
    ) -> Result<BatchResult, OperationError> {
        self.step(|operation| {
            let Ok(isometry) = golf_spaces::Rigid::new(*isometry) else {
                return operation.fail(OperationError::InvalidPlacement);
            };
            if isometry == golf_spaces::Rigid::IDENTITY {
                return operation.batch()?.materialize();
            }
            let mut batch = operation.batch()?;
            if let Err(error) = batch.stage_move(isometry) {
                return batch.operation.fail(error);
            }
            batch.materialize()
        })
    }
}

struct MirroredSurface {
    surface: Arc<Surface>,
    placement: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
    map: crate::geometry::UvMap,
}

impl Batch<'_> {
    fn reframe_records(
        &mut self,
        owner: Owner,
        motion: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
    ) -> Result<(), OperationError> {
        let part = self.operation.part()?;
        let Members {
            vertices,
            edges,
            faces,
            ..
        } = part.owner_members(owner)?;
        let vertices = vertices
            .into_iter()
            .map(|key| Ok((key, motion * part.vertex(key)?.point_local)))
            .collect::<Result<Vec<_>, OperationError>>()?;
        let edges = edges
            .into_iter()
            .map(|key| {
                let mut draft = self.edge_draft(part.edge_record(key)?);
                draft.affected.placement = true;
                draft.placement = motion
                    .compose(draft.placement)
                    .map_err(|_| OperationError::InvalidPlacement)?;
                Ok((DraftId::Existing(key.cast()), Some(draft)))
            })
            .collect::<Result<Vec<_>, OperationError>>()?;
        let faces = faces
            .into_iter()
            .map(|key| {
                let original = part
                    .geometry
                    .faces
                    .get(key)
                    .ok_or(OperationError::Removed)?;
                let mut draft = self.face_draft(original, part.own_face_colour(key));
                draft.affected.rigid_motion = true;
                draft.affected.placement = true;
                draft.placement = motion
                    .compose(draft.placement)
                    .map_err(|_| OperationError::InvalidPlacement)?;
                Ok((DraftId::Existing(key.cast()), Some(draft)))
            })
            .collect::<Result<Vec<_>, OperationError>>()?;
        for (key, point) in vertices {
            let vertex = self.vertex(key)?;
            self.set_vertex_point(vertex, point)?;
        }
        self.submitted |= !edges.is_empty() || !faces.is_empty();
        self.edges.extend(edges);
        self.faces.extend(faces);
        Ok(())
    }

    fn stage_move(
        &mut self,
        isometry: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
    ) -> Result<(), OperationError> {
        let part = self.operation.part()?;
        let placements = part
            .owners()
            .map(|owner| {
                let placement = isometry
                    .compose(part.owner_placement(owner)?.rigid())
                    .map_err(|_| OperationError::InvalidPlacement)?;
                Ok((owner, BodyPlacement::from_rigid(placement)))
            })
            .collect::<Result<Vec<_>, OperationError>>()?;
        let profiles = part
            .profiles()
            .map(|(key, profile)| Ok((key, profile.moved(isometry)?)))
            .collect::<Result<Vec<_>, crate::geometry::GeometryError>>()
            .map_err(|_| OperationError::InvalidPlacement)?;
        let threads = part
            .threads()
            .map(|(key, thread)| Ok((key, thread.moved(isometry)?)))
            .collect::<Result<Vec<_>, crate::geometry::GeometryError>>()
            .map_err(|_| OperationError::InvalidPlacement)?;
        for (owner, placement) in placements {
            let reference = self.owner(owner)?;
            self.set_owner_placement(reference, placement)?;
        }
        for (key, profile) in profiles {
            self.replace_profile(key, profile)?;
        }
        for (key, thread) in threads {
            self.replace_thread(key, thread)?;
        }
        Ok(())
    }

    fn stage_mirror(&mut self, mirror: &crate::geometry::Mirror) -> Result<(), OperationError> {
        let part = self.operation.part()?;
        let profiles = part
            .profiles()
            .map(|(key, profile)| Ok((key, profile.mirrored(mirror)?)))
            .collect::<Result<Vec<_>, crate::geometry::GeometryError>>()
            .map_err(crate::part::PartError::from)?;
        let threads = part
            .threads()
            .map(|(key, thread)| Ok((key, thread.mirrored(mirror)?)))
            .collect::<Result<Vec<_>, crate::geometry::GeometryError>>()
            .map_err(crate::part::PartError::from)?;
        // Share reflected shapes across owners. Their local records carry the rigid
        // correction P⁻¹ M P M, giving the local reflection P⁻¹ M P after M.
        let correction = |entity| -> Result<_, OperationError> {
            let p = part.body_placement(entity)?.rigid();
            if p == golf_spaces::Rigid::IDENTITY {
                return Ok(p);
            }
            p.inverse()
                .map_err(|_| OperationError::InvalidPlacement)?
                .compose(mirror.conjugate(p).map_err(crate::part::PartError::from)?)
                .map_err(|_| OperationError::InvalidPlacement)
        };
        let used_curves = part
            .geometry
            .edges
            .iter()
            .map(|(_, edge)| edge.curve.key)
            .collect::<BTreeSet<_>>();
        let used_surfaces = part
            .geometry
            .faces
            .iter()
            .map(|(_, face)| face.surface.key)
            .chain(
                used_curves
                    .iter()
                    .filter_map(|key| part.geometry.curves.get(*key))
                    .filter_map(|curve| curve.supporting_surface()),
            )
            .collect::<BTreeSet<_>>();
        let mut shapes = BTreeMap::<usize, Arc<MirroredSurface>>::new();
        let surfaces = part
            .geometry
            .surfaces
            .iter()
            .filter(|(key, _)| used_surfaces.contains(key))
            .map(|(key, shape)| {
                let address = Arc::as_ptr(shape) as usize;
                let result = match shapes.get(&address) {
                    Some(result) => result.clone(),
                    None => {
                        let placed = crate::geometry::Placed::from_storage(
                            shape.clone(),
                            golf_spaces::Rigid::IDENTITY,
                        );
                        let (mirrored, map) = mirror
                            .surface(&placed)
                            .map_err(crate::part::PartError::from)?;
                        let result = Arc::new(MirroredSurface {
                            surface: mirrored.geometry,
                            placement: mirrored.isometry,
                            map,
                        });
                        shapes.insert(address, result.clone());
                        result
                    }
                };
                Ok((key, result))
            })
            .collect::<Result<BTreeMap<_, _>, OperationError>>()?;
        let mut free_shapes = BTreeMap::<usize, Arc<crate::geometry::Placed<Curve>>>::new();
        let mut curve_frames = BTreeMap::new();
        let curves = part
            .geometry
            .curves
            .iter()
            .map(|(key, curve)| {
                let id = DraftId::Existing(key.cast());
                if !used_curves.contains(&key) {
                    return Ok((id, None));
                }
                let (draft, placement) = match curve.as_ref() {
                    StoredCurve::Free(shape) => {
                        let address = Arc::as_ptr(shape) as usize;
                        let mirrored = match free_shapes.get(&address) {
                            Some(mirrored) => Arc::clone(mirrored),
                            None => {
                                let placed = crate::geometry::Placed::from_storage(
                                    shape.clone(),
                                    golf_spaces::Rigid::IDENTITY,
                                );
                                let mirrored = Arc::new(
                                    mirror
                                        .curve(&placed)
                                        .map_err(crate::part::PartError::from)?,
                                );
                                free_shapes.insert(address, mirrored.clone());
                                mirrored
                            }
                        };
                        (
                            CurveDraft::Free(mirrored.geometry.clone()),
                            mirrored.isometry,
                        )
                    }
                    StoredCurve::OnSurface {
                        surface,
                        pcurve,
                        depth,
                        ..
                    } => {
                        let reflected = surfaces
                            .get(&surface.key)
                            .ok_or_else(|| part.missing(Entity::Surface(surface.key)))?;
                        (
                            CurveDraft::OnSurface {
                                surface: self.reference(DraftId::Existing(surface.key.cast())),
                                pcurve: Arc::new(
                                    reflected
                                        .map
                                        .pcurve(pcurve)
                                        .map_err(crate::part::PartError::from)?,
                                ),
                                depth: Some(*depth),
                            },
                            reflected.placement,
                        )
                    }
                };
                curve_frames.insert(key, placement);
                Ok((id, Some(draft)))
            })
            .collect::<Result<BTreeMap<_, _>, OperationError>>()?;
        let vertices = part
            .geometry
            .vertices
            .iter()
            .map(|(key, vertex)| {
                let point = correction(Entity::Vertex(key))? * mirror.point(vertex.point_local);
                Ok((point != vertex.point_local).then_some((key, point)))
            })
            .collect::<Result<Vec<_>, OperationError>>()?;
        let edges = part
            .geometry
            .edges
            .iter()
            .map(|(key, edge)| {
                let frame = curve_frames
                    .get(&edge.curve.key)
                    .ok_or_else(|| part.missing(Entity::Curve(edge.curve.key)))?;
                let mut draft = self.edge_draft(edge);
                draft.affected.placement = true;
                draft.placement = correction(Entity::Edge(key))?
                    .compose(
                        mirror
                            .conjugate(edge.placement_local)
                            .map_err(crate::part::PartError::from)?,
                    )
                    .map_err(|_| OperationError::InvalidPlacement)?
                    .compose(*frame)
                    .map_err(|_| OperationError::InvalidPlacement)?;
                Ok((DraftId::Existing(key.cast()), Some(draft)))
            })
            .collect::<Result<BTreeMap<_, _>, OperationError>>()?;
        let mut mirrored_marks = Vec::new();
        let faces = part
            .geometry
            .faces
            .iter()
            .map(|(key, face)| {
                let reflected = surfaces
                    .get(&face.surface.key)
                    .ok_or_else(|| part.missing(Entity::Surface(face.surface.key)))?;
                let mut draft = self.face_draft(face, part.own_face_colour(key));
                draft.affected.placement = true;
                draft.affected.orientation = true;
                draft.affected.loops = true;
                draft.placement = correction(Entity::Face(key))?
                    .compose(
                        mirror
                            .conjugate(face.placement_local)
                            .map_err(crate::part::PartError::from)?,
                    )
                    .map_err(|_| OperationError::InvalidPlacement)?
                    .compose(reflected.placement)
                    .map_err(|_| OperationError::InvalidPlacement)?;
                draft.same_sense = face.same_sense == reflected.map.turns_over();
                let marks = part
                    .face_marks(key)
                    .map(|(old, mark)| {
                        let pcurve = reflected
                            .map
                            .pcurve(mark.pcurve())
                            .map_err(crate::part::PartError::from)?;
                        let mark = mark
                            .with_pcurve(pcurve, mark.range())
                            .map_err(crate::part::PartError::from)?;
                        Ok::<_, crate::part::PartError>(MarkInput::Continues(old, mark))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if !marks.is_empty() {
                    mirrored_marks.push((DraftId::Existing(key.cast()), marks));
                }
                draft.loops = draft
                    .loops
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .rev()
                            .map(|coedge| {
                                Ok(Coedge::new(coedge.edge, !coedge.reversed).with_pcurve(
                                    coedge
                                        .pcurve
                                        .map(|pcurve| reflected.map.pcurve(&pcurve).map(Arc::new))
                                        .transpose()
                                        .map_err(crate::part::PartError::from)?,
                                ))
                            })
                            .collect::<Result<_, OperationError>>()
                    })
                    .collect::<Result<_, _>>()?;
                Ok((DraftId::Existing(key.cast()), Some(draft)))
            })
            .collect::<Result<BTreeMap<_, _>, OperationError>>()?;
        let surfaces = part
            .geometry
            .surfaces
            .iter()
            .map(|(key, _)| {
                (
                    DraftId::Existing(key.cast()),
                    surfaces.get(&key).map(|result| result.surface.clone()),
                )
            })
            .collect();
        vertices
            .into_iter()
            .flatten()
            .try_for_each(|(key, point)| {
                let reference = self.vertex(key)?;
                self.set_vertex_point(reference, point)
            })?;
        for (id, marks) in mirrored_marks {
            self.metadata.marks.insert(id, marks);
        }
        self.surfaces = surfaces;
        self.curves = curves;
        self.edges = edges;
        self.faces = faces;
        self.submitted |= !self.surfaces.is_empty()
            || !self.curves.is_empty()
            || !self.edges.is_empty()
            || !self.faces.is_empty();
        for (key, profile) in profiles {
            self.replace_profile(key, profile)?;
        }
        for (key, thread) in threads {
            self.replace_thread(key, thread)?;
        }
        Ok(())
    }
}
