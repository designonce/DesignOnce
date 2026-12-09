/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::OnceLock;

use golf_bvh::Bvh;
use golf_spaces::Vector3;
use itertools::Either;
use itertools::Itertools;

use super::Part;
use super::placed_part::MovedRecords;
use crate::geometry::AccessError;
use crate::geometry::BodyPlacement;
use crate::geometry::ContextError;
use crate::geometry::CurveKey;
use crate::geometry::Edge;
use crate::geometry::EdgeBounds;
use crate::geometry::EdgeKey;
use crate::geometry::EdgeQuery;
use crate::geometry::Entity;
use crate::geometry::Face;
use crate::geometry::FaceKey;
use crate::geometry::FacePrepared;
use crate::geometry::FaceQuery;
use crate::geometry::FaceRow;
use crate::geometry::FaceValues;
use crate::geometry::Key;
use crate::geometry::PartKey;
use crate::geometry::Query;
use crate::geometry::Shell;
use crate::geometry::ShellKey;
use crate::geometry::ShellQuery;
use crate::geometry::StoredCurve;
use crate::geometry::Surface;
use crate::geometry::SurfaceKey;
use crate::geometry::Vertex;
use crate::geometry::VertexKey;
use crate::geometry::VertexQuery;
use crate::geometry::Viewed;

/// A part as it is read: its own records, or the records a [`PlacedPart`](crate::part::PlacedPart)
/// moved to another frame.
///
/// With moved records, vertices, edges, faces and shells come from the moved records, every body
/// placement is the identity and the view has no part identity; curves, surfaces, adjacency and
/// colours come from the source part. Without, every read is the part's.
#[derive(Clone, Copy)]
pub struct PartView<'a> {
    part: &'a Part,
    moved: Option<&'a MovedRecords>,
}

impl std::fmt::Debug for PartView<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartView")
            .field("part", &self.part.key())
            .field("moved", &self.moved.is_some())
            .finish()
    }
}

impl Part {
    /// A [`PartView`] that reads this part's own records.
    pub fn view(&self) -> PartView<'_> {
        PartView::new(self, None)
    }

    /// Checks that this part's records may be read.
    ///
    /// # Errors
    ///
    /// [`AccessError::Context`] where the part comes from an aborted operation.
    pub fn validate_read(&self) -> Result<(), AccessError> {
        self.view().validate_read()
    }

    /// The placement of the body or working frame in which the part stores the record: the record's
    /// working frame, else the placement of the owner of its one shell, else the part's scope
    /// frame.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such record, and
    /// [`AccessError::MissingFrame`] where none of these gives a placement.
    pub fn body_placement(&self, entity: Entity) -> Result<BodyPlacement, AccessError> {
        self.view().body_placement(entity)
    }

    /// The vertex record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such vertex.
    pub fn vertex(&self, key: VertexKey) -> Result<&Vertex, AccessError> {
        self.view().vertex(key)
    }

    /// The edge record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such edge.
    pub fn edge_record(&self, key: EdgeKey) -> Result<&Edge, AccessError> {
        self.view().edge_record(key)
    }

    /// The face record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such face.
    pub fn face_record(&self, key: FaceKey) -> Result<&Face, AccessError> {
        self.view().face_record(key)
    }

    /// The shell record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such shell.
    pub fn shell_record(&self, key: ShellKey) -> Result<&Shell, AccessError> {
        self.view().shell_record(key)
    }

    /// The curve record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such curve.
    pub fn curve(&self, key: CurveKey) -> Result<&StoredCurve, AccessError> {
        self.view().curve(key)
    }

    /// The surface record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such surface.
    pub fn surface(&self, key: SurfaceKey) -> Result<&Surface, AccessError> {
        self.view().surface(key)
    }

    /// Every vertex record with its key, in key order.
    pub fn vertices(&self) -> impl Iterator<Item = (VertexKey, &Vertex)> {
        self.view().vertices()
    }

    /// Every edge record with its key, in key order.
    pub fn edges(&self) -> impl Iterator<Item = (EdgeKey, &Edge)> {
        self.view().edges()
    }

    /// Every face record with its key, in key order.
    pub fn faces(&self) -> impl Iterator<Item = (FaceKey, &Face)> {
        self.view().faces()
    }

    /// Every shell record with its key, in key order.
    pub fn shells(&self) -> impl Iterator<Item = (ShellKey, &Shell)> {
        self.view().shells()
    }

    /// A [`VertexQuery`] that reads the vertex `key` with the records around it.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where there is no such vertex, and [`AccessError::Context`] where
    /// the part comes from an aborted operation.
    pub fn vertex_query(&self, key: VertexKey) -> Result<VertexQuery<'_>, AccessError> {
        self.view().vertex_query(key)
    }

    /// A [`EdgeQuery`] that reads the edge `key` with the records around it.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where there is no such edge, and [`AccessError::Context`] where the
    /// part comes from an aborted operation.
    pub fn edge(&self, key: EdgeKey) -> Result<EdgeQuery<'_>, AccessError> {
        self.view().edge(key)
    }

    /// A [`FaceQuery`] that reads the face `key` with the records around it.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where there is no such face, and [`AccessError::Context`] where the
    /// part comes from an aborted operation.
    pub fn face(&self, key: FaceKey) -> Result<FaceQuery<'_>, AccessError> {
        self.view().face(key)
    }

    /// A [`ShellQuery`] that reads the shell `key` with the records around it.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where there is no such shell, and [`AccessError::Context`] where
    /// the part comes from an aborted operation.
    pub fn shell(&self, key: ShellKey) -> Result<ShellQuery<'_>, AccessError> {
        self.view().shell(key)
    }

    /// The edges that end at the vertex, in key order.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such vertex.
    pub fn vertex_edges(&self, key: VertexKey) -> Result<&BTreeSet<EdgeKey>, AccessError> {
        self.view().vertex_edges(key)
    }

    /// The faces whose loops use the edge, in key order.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such edge.
    pub fn edge_faces(&self, key: EdgeKey) -> Result<&BTreeSet<FaceKey>, AccessError> {
        self.view().edge_faces(key)
    }

    /// The shells that hold the face, in key order.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such face.
    pub fn face_shells(&self, key: FaceKey) -> Result<&BTreeSet<ShellKey>, AccessError> {
        self.view().face_shells(key)
    }
}

impl<'a> PartView<'a> {
    pub(in crate::part) fn new(part: &'a Part, moved: Option<&'a MovedRecords>) -> Self {
        Self { part, moved }
    }

    /// The part the view reads.
    pub fn part(self) -> &'a Part {
        self.part
    }

    /// `None` where the records are moved: a moved view has no identity to bind.
    pub fn key(self) -> Option<PartKey> {
        match self.moved {
            Some(_) => None,
            None => Some(self.part.key()),
        }
    }

    /// Checks that the part's records may be read.
    ///
    /// # Errors
    ///
    /// [`AccessError::Context`] where the part comes from an aborted operation.
    pub fn validate_read(self) -> Result<(), AccessError> {
        match self.part.context().is_valid() {
            true => Ok(()),
            false => Err(ContextError::Aborted.into()),
        }
    }

    /// The identity for every entity of a moved view. For a part's own view: the record's working
    /// frame, else the placement of the owner of its one shell, else the scope frame.
    pub fn body_placement(self, entity: Entity) -> Result<BodyPlacement, AccessError> {
        self.validate_read()?;
        if self.moved.is_some() {
            return Ok(BodyPlacement::identity());
        }
        let part = self.part;
        if !part.geometry.contains(entity, &part.owners) {
            return Err(part.missing(entity));
        }
        if let Some(frame) = part.working_frames.get(&entity) {
            return Ok(*frame);
        }
        let indexes = &part.derived()?.indexes;
        let only = |shells: &BTreeSet<ShellKey>| shells.iter().copied().collect_array();
        let shell = match entity {
            Entity::Vertex(k) => only(indexes.vertex_shells.parents(k)).map(|[s]| s),
            Entity::Edge(k) => only(indexes.edge_shells.parents(k)).map(|[s]| s),
            Entity::Face(k) => only(indexes.face_shells.parents(k)).map(|[s]| s),
            Entity::Shell(k) => Some(k),
            _ => None,
        };
        shell
            .and_then(|s| part.owner_of(s))
            .and_then(|owner| part.owners.placement(owner))
            .or(part.scope_frame)
            .ok_or(AccessError::MissingFrame(entity))
    }

    /// The vertex record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the view has no such vertex.
    pub fn vertex(self, key: VertexKey) -> Result<&'a Vertex, AccessError> {
        Vertex::find(self, key).map(Arc::as_ref)
    }

    /// The edge record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the view has no such edge.
    pub fn edge_record(self, key: EdgeKey) -> Result<&'a Edge, AccessError> {
        Edge::find(self, key).map(Arc::as_ref)
    }

    /// The face record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the view has no such face.
    pub fn face_record(self, key: FaceKey) -> Result<&'a Face, AccessError> {
        Face::find(self, key).map(Arc::as_ref)
    }

    /// The shell record `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the view has no such shell.
    pub fn shell_record(self, key: ShellKey) -> Result<&'a Shell, AccessError> {
        Shell::find(self, key).map(Arc::as_ref)
    }

    /// The curve record `key`, from the part the view reads: a moved view does not move curves.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such curve.
    pub fn curve(self, key: CurveKey) -> Result<&'a StoredCurve, AccessError> {
        self.part
            .geometry
            .curves
            .get(key)
            .map(Arc::as_ref)
            .ok_or_else(|| self.part.missing(Entity::Curve(key)))
    }

    /// The surface record `key`, from the part the view reads: a moved view does not move surfaces.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such surface.
    pub fn surface(self, key: SurfaceKey) -> Result<&'a Surface, AccessError> {
        self.part
            .geometry
            .surfaces
            .get(key)
            .map(Arc::as_ref)
            .ok_or_else(|| self.part.missing(Entity::Surface(key)))
    }

    /// Every vertex record with its key, in key order.
    pub fn vertices(self) -> impl Iterator<Item = (VertexKey, &'a Vertex)> {
        Vertex::listed(self).map(|(key, record)| (key, record.as_ref()))
    }

    /// Every edge record with its key, in key order.
    pub fn edges(self) -> impl Iterator<Item = (EdgeKey, &'a Edge)> {
        Edge::listed(self).map(|(key, record)| (key, record.as_ref()))
    }

    /// Every face record with its key, in key order.
    pub fn faces(self) -> impl Iterator<Item = (FaceKey, &'a Face)> {
        Face::listed(self).map(|(key, record)| (key, record.as_ref()))
    }

    /// Every shell record with its key, in key order.
    pub fn shells(self) -> impl Iterator<Item = (ShellKey, &'a Shell)> {
        Shell::listed(self).map(|(key, record)| (key, record.as_ref()))
    }

    /// A [`VertexQuery`] that reads the vertex `key` with the records around it.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where there is no such vertex, and [`AccessError::Context`] where
    /// the part comes from an aborted operation.
    pub fn vertex_query(self, key: VertexKey) -> Result<VertexQuery<'a>, AccessError> {
        Query::new(key, self)
    }

    /// A [`EdgeQuery`] that reads the edge `key` with the records around it.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where there is no such edge, and [`AccessError::Context`] where the
    /// part comes from an aborted operation.
    pub fn edge(self, key: EdgeKey) -> Result<EdgeQuery<'a>, AccessError> {
        Query::new(key, self)
    }

    /// A [`FaceQuery`] that reads the face `key` with the records around it.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where there is no such face, and [`AccessError::Context`] where the
    /// part comes from an aborted operation.
    pub fn face(self, key: FaceKey) -> Result<FaceQuery<'a>, AccessError> {
        FaceQuery::new(key, self)
    }

    /// A [`ShellQuery`] that reads the shell `key` with the records around it.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where there is no such shell, and [`AccessError::Context`] where
    /// the part comes from an aborted operation.
    pub fn shell(self, key: ShellKey) -> Result<ShellQuery<'a>, AccessError> {
        Query::new(key, self)
    }

    /// The edges of the part the view reads that end at the vertex, in key order.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such vertex.
    pub fn vertex_edges(self, key: VertexKey) -> Result<&'a BTreeSet<EdgeKey>, AccessError> {
        Vertex::find(self.part.view(), key)?;
        Ok(self.part.derived()?.indexes.vertex_edges.parents(key))
    }

    /// The faces of the part the view reads whose loops use the edge, in key order.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such edge.
    pub fn edge_faces(self, key: EdgeKey) -> Result<&'a BTreeSet<FaceKey>, AccessError> {
        Edge::find(self.part.view(), key)?;
        Ok(self.part.derived()?.indexes.edge_faces.parents(key))
    }

    /// The shells of the part the view reads that hold the face, in key order.
    ///
    /// # Errors
    ///
    /// [`AccessError::Missing`] where the part has no such face.
    pub fn face_shells(self, key: FaceKey) -> Result<&'a BTreeSet<ShellKey>, AccessError> {
        Face::find(self.part.view(), key)?;
        Ok(self.part.derived()?.indexes.face_shells.parents(key))
    }

    /// The face's own colour, or else the part's colour, after the context check.
    pub(crate) fn colour_or_part(
        self,
        key: FaceKey,
    ) -> Result<Option<crate::geometry::Colour>, AccessError> {
        self.validate_read()?;
        Ok(self.part.own_face_colour(key).or(self.part.colour()))
    }

    pub(crate) fn face_row(self, key: FaceKey) -> Result<FaceRow<'a>, AccessError> {
        let Some(moved) = self.moved else {
            let (values, prepared) = self.part_row(key)?;
            return Ok(FaceRow::Part { values, prepared });
        };
        self.validate_read()?;
        let face = moved
            .faces
            .get(&key)
            .ok_or_else(|| self.part.missing(Entity::Face(key)))?;
        Ok(FaceRow::Moved {
            values: &face.values,
            prepared: &face.prepared,
            source: self.part_row(key)?,
        })
    }

    /// The part's two rows of a face: its cache values and its row of the derived table, which is
    /// built here if it is not yet. A missing row is `ContextError::Inconsistent`.
    fn part_row(self, key: FaceKey) -> Result<(&'a FaceValues, &'a FacePrepared), AccessError> {
        let values = self.part.cache().face_values(self.part.context(), key)?;
        let prepared = self
            .part
            .derived()?
            .faces
            .get(key)
            .ok_or(ContextError::Inconsistent)?;
        self.validate_read()?;
        Ok((values, prepared))
    }

    pub(crate) fn edge_bounds_cell(
        self,
        key: EdgeKey,
    ) -> Result<&'a OnceLock<Option<EdgeBounds>>, AccessError> {
        let Some(moved) = self.moved else {
            return Ok(self.part.cache().edge_bounds(self.part.context(), key)?);
        };
        self.validate_read()?;
        moved
            .edges
            .get(&key)
            .map(|(_, bounds)| bounds)
            .ok_or_else(|| self.part.missing(Entity::Edge(key)))
    }

    pub(crate) fn shell_tree_cell(
        self,
        key: ShellKey,
    ) -> Result<&'a OnceLock<Arc<Bvh<Vector3>>>, AccessError> {
        let Some(moved) = self.moved else {
            return Ok(self.part.cache().shell_tree(self.part.context(), key)?);
        };
        self.validate_read()?;
        moved
            .shells
            .get(&key)
            .map(|shell| &shell.tree)
            .ok_or_else(|| self.part.missing(Entity::Shell(key)))
    }
}

impl Viewed for Vertex {
    fn find<'a>(part: PartView<'a>, key: VertexKey) -> Result<&'a Arc<Self>, AccessError> {
        match part.moved {
            Some(moved) => moved.vertices.get(&key),
            None => part.part.geometry.vertices.get(key),
        }
        .ok_or_else(|| part.part.missing(Self::entity(key)))
    }

    fn listed<'a>(part: PartView<'a>) -> impl Iterator<Item = (VertexKey, &'a Arc<Self>)> {
        match part.moved {
            Some(moved) => Either::Left(moved.vertices.iter().map(|(&key, record)| (key, record))),
            None => Either::Right(part.part.geometry.vertices.iter()),
        }
    }

    fn entity(key: VertexKey) -> Entity {
        Entity::Vertex(key)
    }
}

impl Viewed for Edge {
    fn find<'a>(part: PartView<'a>, key: EdgeKey) -> Result<&'a Arc<Self>, AccessError> {
        match part.moved {
            Some(moved) => moved.edges.get(&key).map(|(record, _)| record),
            None => part.part.geometry.edges.get(key),
        }
        .ok_or_else(|| part.part.missing(Self::entity(key)))
    }

    fn listed<'a>(part: PartView<'a>) -> impl Iterator<Item = (EdgeKey, &'a Arc<Self>)> {
        match part.moved {
            Some(moved) => {
                Either::Left(moved.edges.iter().map(|(&key, (record, _))| (key, record)))
            }
            None => Either::Right(part.part.geometry.edges.iter()),
        }
    }

    fn entity(key: EdgeKey) -> Entity {
        Entity::Edge(key)
    }
}

impl Viewed for Face {
    fn find<'a>(part: PartView<'a>, key: FaceKey) -> Result<&'a Arc<Self>, AccessError> {
        match part.moved {
            Some(moved) => moved.faces.get(&key).map(|face| &face.record),
            None => part.part.geometry.faces.get(key),
        }
        .ok_or_else(|| part.part.missing(Self::entity(key)))
    }

    fn listed<'a>(part: PartView<'a>) -> impl Iterator<Item = (FaceKey, &'a Arc<Self>)> {
        match part.moved {
            Some(moved) => Either::Left(moved.faces.iter().map(|(&key, face)| (key, &face.record))),
            None => Either::Right(part.part.geometry.faces.iter()),
        }
    }

    fn entity(key: FaceKey) -> Entity {
        Entity::Face(key)
    }
}

impl Viewed for Shell {
    fn find<'a>(part: PartView<'a>, key: ShellKey) -> Result<&'a Arc<Self>, AccessError> {
        match part.moved {
            Some(moved) => moved.shells.get(&key).map(|shell| &shell.record),
            None => part.part.geometry.shells.get(key),
        }
        .ok_or_else(|| part.part.missing(Self::entity(key)))
    }

    fn listed<'a>(part: PartView<'a>) -> impl Iterator<Item = (ShellKey, &'a Arc<Self>)> {
        match part.moved {
            Some(moved) => Either::Left(
                moved
                    .shells
                    .iter()
                    .map(|(&key, shell)| (key, &shell.record)),
            ),
            None => Either::Right(part.part.geometry.shells.iter()),
        }
    }

    fn entity(key: ShellKey) -> Entity {
        Entity::Shell(key)
    }
}

/// The record `T` with key `key`, kept independently of the part.
pub(in crate::part) fn handle<T: Viewed>(
    part: &Part,
    key: Key<T::Kind>,
) -> Result<crate::geometry::Handle<T>, AccessError> {
    Ok(crate::geometry::Handle::new(
        key,
        T::find(part.view(), key)?.clone(),
    ))
}
