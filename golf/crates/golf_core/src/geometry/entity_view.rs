/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::geometry::AccessError;
use crate::geometry::BodyPlacement;
use crate::geometry::Edge;
use crate::geometry::EdgeBounds;
use crate::geometry::EdgeKey;
use crate::geometry::Entity;
use crate::geometry::FaceKey;
use crate::geometry::Handle;
use crate::geometry::Identity;
use crate::geometry::Key;
use crate::geometry::Keyed;
use crate::geometry::Shell;
use crate::geometry::Vertex;
use crate::part::PartView;

mod frame;
mod shell;
pub use shell::ShellError;
pub use shell::grouped_shells;
pub use shell::grouped_solids;
pub use shell::grouped_with_roles;
pub use shell::nested_shell_kinds;
pub use shell::nesting_of_faces;
pub use shell::shell_contains;

mod relation;

/// A record of a part and the part view it was read from.
///
/// A query reads as its record through [`Deref`](std::ops::Deref). Methods ending in `_local`
/// give values in the frame of the body, sheet or wireframe that owns the record; the others give
/// them in the part's frame, through [`body_placement`](Self::body_placement).
#[derive(Debug)]
pub struct Query<'a, T: Keyed> {
    key: Key<T::Kind>,
    record: &'a Arc<T>,
    part: PartView<'a>,
    placement: Result<BodyPlacement, AccessError>,
}

/// A [`Query`] of a [`Vertex`].
pub type VertexQuery<'a> = Query<'a, Vertex>;
/// A [`Query`] of an [`Edge`].
pub type EdgeQuery<'a> = Query<'a, Edge>;
/// A [`Query`] of a [`Shell`].
pub type ShellQuery<'a> = Query<'a, Shell>;

impl<T: Keyed> Copy for Query<'_, T> {}

impl<T: Keyed> Clone for Query<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Keyed> std::ops::Deref for Query<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.record
    }
}

/// A kind of record a [`Query`] can hold: how a part view finds and lists it.
pub trait Viewed: Keyed + Sized + 'static {
    /// The view's record for `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] when the view has no record for `key`.
    fn find<'a>(part: PartView<'a>, key: Key<Self::Kind>) -> Result<&'a Arc<Self>, AccessError>;
    /// The view's records of this kind with their keys, in key order.
    fn listed<'a>(part: PartView<'a>) -> impl Iterator<Item = (Key<Self::Kind>, &'a Arc<Self>)>;
    /// `key` as an [`Entity`] of this kind.
    fn entity(key: Key<Self::Kind>) -> Entity;
}

impl<'a, T: Viewed> Query<'a, T> {
    fn with_record(key: Key<T::Kind>, record: &'a Arc<T>, part: PartView<'a>) -> Self {
        Self {
            key,
            record,
            part,
            placement: part.body_placement(T::entity(key)),
        }
    }

    /// The record of `part` for `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Context`] when the part's edit was aborted, and [`AccessError::Missing`]
    /// when the part has no record for `key`.
    pub fn new(key: Key<T::Kind>, part: PartView<'a>) -> Result<Self, AccessError> {
        part.validate_read()?;
        Ok(Self::with_record(key, T::find(part, key)?, part))
    }

    /// The record of `part` that `handle` holds.
    ///
    /// # Errors
    ///
    /// As [`new`](Self::new), and [`AccessError::MismatchedRecord`] unless the handle's record is
    /// the one the view holds for its key.
    pub fn attach(handle: &Handle<T>, part: PartView<'a>) -> Result<Self, AccessError> {
        part.validate_read()?;
        let record = T::find(part, handle.key)?;
        if !Arc::ptr_eq(&handle.pointer, record) {
            return Err(AccessError::MismatchedRecord(T::entity(handle.key)));
        }
        Ok(Self::with_record(handle.key, record, part))
    }

    /// The record of `part` that `identity` names.
    ///
    /// # Errors
    ///
    /// [`AccessError::Detached`] on a moved view, else [`AccessError::OtherPart`] unless the
    /// view's key is the identity's part. Only then the errors of [`new`](Self::new), so another
    /// part's identity gives that error even after an abort.
    pub fn bind(identity: Identity<Key<T::Kind>>, part: PartView<'a>) -> Result<Self, AccessError> {
        if part.key().ok_or(AccessError::Detached)? != identity.part {
            return Err(AccessError::OtherPart);
        }
        Self::new(identity.key, part)
    }

    /// A query of each record of this kind in the view, in key order.
    pub fn all(part: PartView<'a>) -> impl Iterator<Item = Self> {
        T::listed(part).map(move |(key, record)| Self::with_record(key, record, part))
    }

    /// The record's [key](crate::part#terms).
    pub fn key(&self) -> Key<T::Kind> {
        self.key
    }

    /// The record, borrowed for as long as the part view.
    pub fn record(&self) -> &'a T {
        self.record
    }

    /// The record, kept independently of the part borrow.
    pub fn handle(&self) -> Handle<T> {
        Handle::new(self.key, self.record.clone())
    }

    /// The part version and the record's key.
    ///
    /// # Errors
    ///
    /// [`AccessError::Context`] when the part's edit was aborted, and [`AccessError::Detached`]
    /// on a moved view.
    pub fn identity(&self) -> Result<Identity<Key<T::Kind>>, AccessError> {
        self.part.validate_read()?;
        Ok(Identity {
            part: self.part.key().ok_or(AccessError::Detached)?,
            key: self.key,
        })
    }

    /// The placement that takes the record's owner frame into the part's frame.
    ///
    /// # Errors
    ///
    /// [`AccessError::Context`] when the part's edit was aborted, and
    /// [`AccessError::MissingFrame`] when no body or edit frame gives the placement.
    pub fn body_placement(&self) -> Result<BodyPlacement, AccessError> {
        self.part.validate_read()?;
        self.placement
    }
}

impl<'a> Query<'a, Vertex> {
    /// The edges that start or end at the vertex.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read.
    pub fn incident_edges(&self) -> Result<&'a BTreeSet<EdgeKey>, AccessError> {
        self.part.vertex_edges(self.key)
    }

    /// Each face at the vertex once, in key order.
    pub fn incident_faces(&self) -> Result<Vec<FaceKey>, AccessError> {
        let mut faces = self.incident_edges()?.iter().try_fold(
            Vec::new(),
            |mut faces, &edge| -> Result<_, AccessError> {
                faces.extend(self.part.edge_faces(edge)?);
                Ok(faces)
            },
        )?;
        faces.sort();
        faces.dedup();
        Ok(faces)
    }
}

impl<'a> Query<'a, Edge> {
    /// Whether the part's cache already holds the edge's box.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read.
    pub fn holds_bounds(&self) -> Result<bool, AccessError> {
        Ok(self.part.edge_bounds_cell(self.key)?.get().is_some())
    }

    /// A box round the edge, from the part's cache, worked out and stored there the first time.
    /// `None` when the curve gives no finite box over the edge's range.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read.
    pub fn bounds_local(&self) -> Result<Option<EdgeBounds>, AccessError> {
        let cell = self.part.edge_bounds_cell(self.key)?;
        if let Some(held) = cell.get() {
            return Ok(*held);
        }
        let bounds = cell.get_or_init(|| self.record.bounds_uncached_local());
        self.part.validate_read()?;
        Ok(*bounds)
    }

    /// The edge's two vertices as the edge record holds them.
    pub fn vertices(&self) -> [Query<'a, Vertex>; 2] {
        self.record.ends.each_ref().map(|handle| Query {
            key: handle.key,
            record: &handle.pointer,
            part: self.part,
            placement: self.placement,
        })
    }

    /// The faces whose loops use the edge.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read.
    pub fn incident_faces(&self) -> Result<&'a BTreeSet<FaceKey>, AccessError> {
        self.part.edge_faces(self.key)
    }

    /// How many coedges use the edge, both uses of a seam in one face among them.
    pub fn uses(&self) -> Result<usize, AccessError> {
        self.incident_faces()?.iter().try_fold(0, |uses, &key| {
            let face = self.part.face_record(key)?;
            Ok(uses + face.coedges(self.key).count())
        })
    }
}

impl<'a> Query<'a, Shell> {
    fn face_query(
        &self,
        handle: &'a crate::geometry::FaceHandle,
    ) -> Result<crate::geometry::FaceQuery<'a>, AccessError> {
        crate::geometry::FaceQuery::cached(&handle.pointer, handle.key, self.part)
    }

    /// A box round all the shell's faces, or `None` for a shell with no faces.
    ///
    /// # Errors
    ///
    /// A [`DomainError`](crate::geometry::DomainError) when the part cannot be read or a face's
    /// box cannot be found.
    pub fn bounds_local(
        &self,
    ) -> Result<Option<golf_bvh::Aabb<golf_spaces::Vector3>>, crate::geometry::DomainError> {
        self.part.validate_read()?;
        let bounds = self
            .record
            .bounds_with_local(|face| self.face_query(face))?;
        self.part.validate_read()?;
        Ok(bounds)
    }

    /// Whether the part's cache already holds the tree of the shell's face boxes.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read.
    pub fn holds_face_tree(&self) -> Result<bool, AccessError> {
        Ok(self.part.shell_tree_cell(self.key)?.get().is_some())
    }

    /// A bounding volume tree of the boxes of the shell's faces, in shell order, from the part's
    /// cache, built and stored there the first time.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read or a face's box cannot be found.
    pub fn face_tree_local(&self) -> Result<Arc<golf_bvh::Bvh<golf_spaces::Vector3>>, AccessError> {
        let cell = self.part.shell_tree_cell(self.key)?;
        if let Some(value) = cell.get() {
            return Ok(value.clone());
        }
        let bounds = self.record.boxes_with_local(|face| self.face_query(face))?;
        self.part.validate_read()?;
        let tree =
            cell.get_or_init(|| Arc::new(crate::geometry::rays::face_tree(bounds.into_iter())));
        self.part.validate_read()?;
        Ok(tree.clone())
    }

    /// Each face of the shell, in shell order, with its surface and domain ready for ray tests.
    /// The geometry is `None` for a face on a mesh surface.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read or a face's geometry cannot be found.
    pub fn prepared_faces_local(
        &self,
    ) -> Result<Vec<(FaceKey, Option<crate::geometry::FaceGeometry<'a>>)>, AccessError> {
        let faces = self
            .record
            .ray_faces_with_local(|face| self.face_query(face))?;
        self.part.validate_read()?;
        Ok(faces)
    }

    /// The [`prepared_faces_local`](Self::prepared_faces_local) and the
    /// [`face_tree_local`](Self::face_tree_local) of the shell together.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read or a face's geometry cannot be found.
    pub fn prepared_shell_local(&self) -> Result<crate::geometry::PreparedShell<'a>, AccessError> {
        let cell = self.part.shell_tree_cell(self.key)?;
        if let Some(tree) = cell.get() {
            return Ok((self.prepared_faces_local()?, tree.clone()));
        }
        let handles = self.record.face_handles();
        let mut faces = Vec::with_capacity(handles.len());
        let mut bounds = Vec::with_capacity(handles.len());
        for handle in handles {
            let query = self.face_query(handle)?;
            let geometry = query.try_ray_geometry_local()?;
            // A mesh face has bounds even though it supplies no parametric ray geometry.
            bounds.push(match &geometry {
                Some(geometry) => geometry.bounds,
                None => crate::geometry::domain::available_geometry(query.bounds_local())?,
            });
            faces.push((handle.key, geometry));
        }
        self.part.validate_read()?;
        let tree =
            cell.get_or_init(|| Arc::new(crate::geometry::rays::face_tree(bounds.into_iter())));
        self.part.validate_read()?;
        Ok((faces, tree.clone()))
    }

    /// The shell's faces, ready to count where rays cross them, with each crossing named by its
    /// face. A ray meets a face when it comes within `tolerance`, in millimetres.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read or a face's geometry cannot be found.
    pub fn walls_local(
        &self,
        tolerance: f64,
    ) -> Result<crate::geometry::FaceWalls<'a>, AccessError> {
        Ok(crate::geometry::FaceWalls::with_prepared_trees(
            [self.prepared_shell_local()?],
            tolerance,
        ))
    }

    /// The shell's faces, ready to count where rays cross them, without their keys. A ray meets a
    /// face when it comes within `tolerance`, in millimetres.
    ///
    /// # Errors
    ///
    /// An [`AccessError`] when the part cannot be read or a face's geometry cannot be found.
    pub fn parametric_walls_local(
        &self,
        tolerance: f64,
    ) -> Result<crate::geometry::Walls<'a>, AccessError> {
        let (faces, tree) = self.prepared_shell_local()?;
        Ok(crate::geometry::Walls::with_tree(
            faces.into_iter().map(|(_, geometry)| geometry).collect(),
            tree,
            tolerance,
        ))
    }
}
