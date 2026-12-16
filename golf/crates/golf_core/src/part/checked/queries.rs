/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use itertools::Itertools;

use super::*;
use crate::geometry::FaceError;
use crate::geometry::ThreadBound;

impl Part {
    /// `faces` in sets that join through edges or vertices they share, each set in the order
    /// `faces` gives, the sets in the order of their first faces.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such face, or an edge a face uses.
    pub fn joined_faces(&self, faces: &[FaceKey]) -> Result<Vec<Vec<FaceKey>>, OperationError> {
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i];
            }
            i
        }
        let mut parent = (0..faces.len()).collect::<Vec<_>>();
        let mut first = BTreeMap::new();
        for (i, &face) in faces.iter().enumerate() {
            for coedge in self.face_record(face)?.loops().iter().flatten() {
                let edge = coedge.edge_key();
                let [start, end] = self.edge_record(edge)?.ends();
                for entity in [
                    Entity::Edge(edge),
                    Entity::Vertex(start),
                    Entity::Vertex(end),
                ] {
                    let j = *first.entry(entity).or_insert(i);
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
        let mut sets = BTreeMap::<usize, Vec<FaceKey>>::new();
        for (i, &face) in faces.iter().enumerate() {
            sets.entry(root(&mut parent, i)).or_default().push(face);
        }
        Ok(sets.into_values().collect())
    }

    /// Checks that the part is complete: each shell has exactly one owner and is not empty, each
    /// face is in exactly one shell, each edge and vertex is in exactly one shell, and no working
    /// frame is open. A version must be complete to leave an edit.
    ///
    /// # Errors
    ///
    /// [`OperationError::IncompleteOwnership`] where the part is not complete, and
    /// [`OperationError::Context`] where it comes from an aborted operation.
    pub fn check_ownership(&self) -> Result<(), OperationError> {
        if !self.context().is_valid() {
            return Err(ContextError::Aborted.into());
        }
        if !self.working_frames.is_empty() {
            return Err(OperationError::IncompleteOwnership {
                part: self.key(),
                empty_shell: None,
            });
        }
        if self.complete.get().is_none() {
            let indexes = &self.derived()?.indexes;
            let complete = self.shell_owners.len() == self.geometry.shells.len()
                && self.each_face_in_one_shell()
                && self.shells().all(|(key, shell)| {
                    self.shell_owners.contains_key(&key)
                        && match shell.contents() {
                            ShellContents::Faces(faces) => !faces.is_empty(),
                            ShellContents::Wire(edges) => !edges.is_empty(),
                            ShellContents::Point(_) => true,
                        }
                })
                && self
                    .vertices()
                    .all(|(key, _)| indexes.vertex_shells.parents(key).len() == 1)
                && self
                    .edges()
                    .all(|(key, _)| indexes.edge_shells.parents(key).len() == 1);
            self.complete.get_or_init(|| complete);
        }
        if self.complete.get() == Some(&true) {
            Ok(())
        } else {
            let empty_shell = self
                .shells()
                .find_map(|(key, shell)| match shell.contents() {
                    ShellContents::Faces(faces) if faces.is_empty() => Some(key),
                    ShellContents::Wire(edges) if edges.is_empty() => Some(key),
                    _ => None,
                });
            Err(OperationError::IncompleteOwnership {
                part: self.key(),
                empty_shell,
            })
        }
    }

    /// Every body with its key, in key order.
    pub fn bodies(&self) -> impl Iterator<Item = (BodyKey, &Body)> {
        self.owners
            .bodies
            .iter()
            .map(|(key, body)| (key, body.as_ref()))
    }

    /// For each body whose bounding shell is closed, its bounding shell followed by its void shells
    /// in key order; the lists in the order of their bounding shells' keys.
    ///
    /// # Errors
    ///
    /// [`AccessError::Context`] where the part comes from an aborted operation.
    pub fn solid_shells(&self) -> Result<Vec<Vec<ShellKey>>, AccessError> {
        self.validate_read()?;
        let mut groups = Vec::new();
        for (_, body) in self.bodies() {
            if self.shell_record(body.bounding)?.closed_by_face_uses() {
                let mut voids = body.voids.to_vec();
                voids.sort_unstable();
                groups.push(
                    std::iter::once(body.bounding)
                        .chain(voids)
                        .collect::<Vec<_>>(),
                );
            }
        }
        groups.sort_unstable_by_key(|group| group[0]);
        Ok(groups)
    }

    /// The body `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such body.
    pub fn body(&self, key: BodyKey) -> Result<&Body, AccessError> {
        self.owners
            .bodies
            .get(key)
            .map(Arc::as_ref)
            .ok_or(self.missing(Entity::Body(key)))
    }

    /// Whether the shell is an outer or a void shell: [`ShellKind::Outer`] for a body's bounding
    /// shell and for the shell of a sheet or wireframe, [`ShellKind::Void`] for a body's other
    /// shells. `None` where the shell has no owner.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such shell.
    pub fn shell_kind(&self, key: ShellKey) -> Result<Option<ShellKind>, AccessError> {
        self.shell_owner(key)?
            .map(|owner| {
                self.owner_shells(owner).map(|shells| {
                    if shells.first() == Some(&key) {
                        ShellKind::Outer
                    } else {
                        ShellKind::Void
                    }
                })
            })
            .transpose()
    }

    /// The body that has the shell; `None` where its owner is a sheet or wireframe, or it has none.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such shell.
    pub fn shell_body(&self, key: ShellKey) -> Result<Option<BodyKey>, AccessError> {
        Ok(self.shell_owner(key)?.and_then(Owner::body))
    }

    /// The shells that hold the edge, in key order.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such edge.
    pub fn edge_shells(&self, key: EdgeKey) -> Result<&BTreeSet<ShellKey>, AccessError> {
        self.edge_record(key)?;
        Ok(self.derived()?.indexes.edge_shells.parents(key))
    }

    /// The shells that hold the vertex, in key order.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such vertex.
    pub fn vertex_shells(&self, key: VertexKey) -> Result<&BTreeSet<ShellKey>, AccessError> {
        self.vertex(key)?;
        Ok(self.derived()?.indexes.vertex_shells.parents(key))
    }

    /// Every curve record with its key, in key order.
    pub fn curves(&self) -> impl Iterator<Item = (CurveKey, &StoredCurve)> {
        self.geometry
            .curves
            .iter()
            .map(|(key, value)| (key, value.as_ref()))
    }

    /// Every surface record with its key, in key order.
    pub fn surfaces(&self) -> impl Iterator<Item = (SurfaceKey, &Surface)> {
        self.geometry
            .surfaces
            .iter()
            .map(|(key, value)| (key, value.as_ref()))
    }

    /// A [`VertexHandle`](crate::geometry::VertexHandle): the vertex `key` with its record, which
    /// stays readable whatever later happens to the part.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such vertex.
    pub fn vertex_handle(
        &self,
        key: VertexKey,
    ) -> Result<crate::geometry::VertexHandle, AccessError> {
        super::read::handle(self, key)
    }

    /// A [`EdgeHandle`](crate::geometry::EdgeHandle): the edge `key` with its record, which stays
    /// readable whatever later happens to the part.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such edge.
    pub fn edge_handle(&self, key: EdgeKey) -> Result<crate::geometry::EdgeHandle, AccessError> {
        super::read::handle(self, key)
    }

    /// A [`FaceHandle`](crate::geometry::FaceHandle): the face `key` with its record, which stays
    /// readable whatever later happens to the part.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such face.
    pub fn face_handle(&self, key: FaceKey) -> Result<crate::geometry::FaceHandle, AccessError> {
        super::read::handle(self, key)
    }

    /// A [`SurfaceHandle`](crate::geometry::SurfaceHandle): the surface `key` with its record,
    /// which stays readable whatever later happens to the part.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such surface.
    pub fn surface_handle(
        &self,
        key: SurfaceKey,
    ) -> Result<crate::geometry::SurfaceHandle, AccessError> {
        self.geometry
            .surfaces
            .get(key)
            .map(|record| Handle::new(key, record.clone()))
            .ok_or_else(|| self.missing(Entity::Surface(key)))
    }

    /// The two meshes the part keeps of the face.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such face, and [`AccessError::Context`] where
    /// the part comes from an aborted operation.
    pub fn face_meshes(
        &self,
        key: FaceKey,
    ) -> Result<crate::part::MeshEntry<'_, crate::mesh::KeptFaceMesh>, AccessError> {
        self.validate_read()?;
        self.face_record(key)?;
        let entry = self.cache().face_meshes(self.context(), key)?;
        self.validate_read()?;
        Ok(entry)
    }

    /// The two plans of the edge's mesh points the part keeps.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such edge, and [`AccessError::Context`] where
    /// the part comes from an aborted operation.
    pub fn edge_plans(
        &self,
        key: EdgeKey,
    ) -> Result<crate::part::MeshEntry<'_, crate::mesh::EdgePlan>, AccessError> {
        self.validate_read()?;
        self.edge_record(key)?;
        let entry = self.cache().edge_plans(self.context(), key)?;
        self.validate_read()?;
        Ok(entry)
    }

    /// The surface the curve lies on; `None` for a curve on no surface.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such curve.
    pub fn supporting_surface(&self, key: CurveKey) -> Result<Option<SurfaceKey>, AccessError> {
        self.curve(key).map(StoredCurve::supporting_surface)
    }

    /// The face's colour: its own, else its owner's, else the part's; `None` where none has one or
    /// the part has no such face.
    pub fn face_colour(&self, key: FaceKey) -> Option<Colour> {
        self.own_face_colour(key)
            .or_else(|| {
                let [shell] = self
                    .face_shells(key)
                    .ok()?
                    .iter()
                    .copied()
                    .collect_array()?;
                let owner = self.owner_of(shell)?;
                self.owner_tables().colour(owner)
            })
            .or(self.colour())
    }

    /// The face's marks, curves on it that bound nothing, in the face's order; none for an unknown
    /// key.
    pub fn face_marks(&self, key: FaceKey) -> impl Iterator<Item = (MarkKey, &Mark)> + Clone + '_ {
        self.face_mark_keys(key)
            .iter()
            .filter_map(|&mark| Some((mark, self.geometry.marks.get(mark)?.as_ref())))
    }

    /// The keys of the face's marks, in the face's order; none for an unknown key.
    pub fn face_mark_keys(&self, key: FaceKey) -> &[MarkKey] {
        self.metadata
            .face_marks
            .get(&key)
            .map_or(&[], |marks| marks)
    }

    /// The mark record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such mark.
    pub fn mark(&self, key: MarkKey) -> Result<&Mark, AccessError> {
        self.geometry
            .marks
            .get(key)
            .map(Arc::as_ref)
            .ok_or_else(|| AccessError::Missing {
                part: self.key(),
                entity: Entity::Mark(key),
            })
    }

    /// The profile `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such profile.
    pub fn profile(&self, key: ProfileKey) -> Result<&Profile, AccessError> {
        self.geometry
            .profiles
            .get(key)
            .map(Arc::as_ref)
            .ok_or_else(|| AccessError::Missing {
                part: self.key(),
                entity: Entity::Profile(key),
            })
    }

    /// Every profile of the part, in key order.
    pub fn profiles(&self) -> impl Iterator<Item = (ProfileKey, &Profile)> {
        self.geometry
            .profiles
            .iter()
            .map(|(key, profile)| (key, profile.as_ref()))
    }

    /// Whether the part holds marks, threads or face notes, which edits carry onto the faces they
    /// rebuild.
    pub fn annotated(&self) -> bool {
        self.marks().next().is_some()
            || self.threads().next().is_some()
            || self.face_notes().next().is_some()
    }

    /// The face note `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such note.
    pub fn face_note(&self, key: FaceNoteKey) -> Result<&FaceNote, AccessError> {
        self.geometry
            .face_notes
            .get(key)
            .map(Arc::as_ref)
            .ok_or_else(|| AccessError::Missing {
                part: self.key(),
                entity: Entity::FaceNote(key),
            })
    }

    /// Every face note of the part, in key order.
    pub fn face_notes(&self) -> impl Iterator<Item = (FaceNoteKey, &FaceNote)> {
        self.geometry
            .face_notes
            .iter()
            .map(|(key, note)| (key, note.as_ref()))
    }

    /// The thread `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such thread.
    pub fn thread(&self, key: ThreadKey) -> Result<&ThreadNote, AccessError> {
        self.geometry
            .threads
            .get(key)
            .map(Arc::as_ref)
            .ok_or_else(|| AccessError::Missing {
                part: self.key(),
                entity: Entity::Thread(key),
            })
    }

    /// Every thread of the part, in key order.
    pub fn threads(&self) -> impl Iterator<Item = (ThreadKey, &ThreadNote)> {
        self.geometry
            .threads
            .iter()
            .map(|(key, thread)| (key, thread.as_ref()))
    }

    /// Where the thread `key` starts and stops along its frame's z now: each bound where it was
    /// placed, cut short where the thread's faces now end sooner, as
    /// [`thread_extent_over`](Self::thread_extent_over) gives it over all its faces.
    ///
    /// # Errors
    ///
    /// [`FaceError`] where the part has no such thread, a face of it cannot be read, or the
    /// thread's frame gives no axis.
    pub fn thread_extent(&self, key: ThreadKey) -> Result<[f64; 2], FaceError> {
        let thread = self.thread(key)?;
        self.thread_extent_over(thread, thread.faces.iter().copied())
    }

    /// Where `thread` starts and stops along its frame's z on `faces`, faces of this part: each
    /// bound where it was placed, cut short where the faces end sooner along the axis. Where the
    /// faces reach nowhere, the band is where it was placed.
    ///
    /// # Errors
    ///
    /// [`FaceError`] where a face cannot be read or the thread's frame gives no axis.
    pub fn thread_extent_over(
        &self,
        thread: &ThreadNote,
        faces: impl IntoIterator<Item = FaceKey>,
    ) -> Result<[f64; 2], FaceError> {
        let axis = crate::geometry::typed::Axis::from_raw(crate::geometry::Axis::new(
            thread.frame * Point3::ZERO,
            thread.frame.transform_vector(golf_spaces::Vector3::Z),
        )?);
        let [start, stop] = thread.band.map(ThreadBound::at);
        Ok(match self.faces_extent_along_axis(faces, &axis)? {
            Some((low, high)) => [start.max(low), stop.min(high)],
            None => [start, stop],
        })
    }

    /// The least and greatest distance along `axis` over `faces`, faces of this part; `None` where
    /// none of them has loops.
    ///
    /// # Errors
    ///
    /// [`FaceError`] where a face cannot be read or its loops do not make a domain.
    pub fn faces_extent_along_axis(
        &self,
        faces: impl IntoIterator<Item = FaceKey>,
        axis: &crate::geometry::typed::Axis<golf_spaces::Part>,
    ) -> Result<Option<(f64, f64)>, FaceError> {
        faces
            .into_iter()
            .try_fold(None, |reach: Option<(f64, f64)>, face| {
                Ok(match (reach, self.face(face)?.extent_along_axis(axis)?) {
                    (Some((a, b)), Some((low, high))) => Some((a.min(low), b.max(high))),
                    (reach, found) => reach.or(found),
                })
            })
    }

    /// The face that holds the mark `key`; `None` where the part has no such mark.
    pub fn mark_face(&self, key: MarkKey) -> Option<FaceKey> {
        self.metadata
            .face_marks
            .iter()
            .find(|(_, marks)| marks.contains(&key))
            .map(|(&face, _)| face)
    }

    /// Each face that has marks, in key order, with the keys of its marks in the face's order.
    pub fn marks(&self) -> impl Iterator<Item = (FaceKey, &[MarkKey])> {
        self.metadata
            .face_marks
            .iter()
            .map(|(&face, marks)| (face, &marks[..]))
    }

    /// The face's own colour; `None` where it has none or the part has no such face.
    pub fn own_face_colour(&self, key: FaceKey) -> Option<Colour> {
        self.metadata.face_colours.get(&key).copied()
    }

    /// Whether each face of the part is in exactly one shell, and each shell's faces are faces of
    /// the part.
    pub fn each_face_in_one_shell(&self) -> bool {
        let mut listed = self
            .shells()
            .flat_map(|(_, shell)| shell.face_keys())
            .collect::<Vec<_>>();
        listed.sort_unstable();
        listed.len() == self.geometry.faces.len()
            && listed.windows(2).all(|pair| pair[0] != pair[1])
            && listed
                .iter()
                .all(|key| self.geometry.faces.contains_key(*key))
    }
}
