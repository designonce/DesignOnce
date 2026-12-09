/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What one request meshes: a part, its records a request covers, and each of their faces read
//! once.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use super::prepared::PreparedFace;
use crate::geometry::AccessError;
use crate::geometry::EdgeKey;
use crate::geometry::Entity;
use crate::geometry::FaceKey;
use crate::mesh::MeshError;
use crate::part::Members;
use crate::part::Owner;
use crate::part::Part;

/// Where an edge's points come from in a face's parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UvSource {
    /// The coedge's pcurve.
    Pcurve,
    /// The edge's point projected onto the surface.
    Lower,
}

/// What one request meshes: a part, one of its owners with that owner's vertices, edges and
/// faces (or some of its faces), and each of those faces read once.
pub struct MeshScope<'a> {
    part: &'a Part,
    owner: Owner,
    uv: UvSource,
    members: Members,
    faces: BTreeMap<FaceKey, PreparedFace<'a>>,
    /// The faces whose domain could not be read, in key order, each with why.
    unread: Vec<(FaceKey, MeshError)>,
    free_edges: BTreeSet<EdgeKey>,
}

impl<'a> MeshScope<'a> {
    /// The vertices, edges and faces of one body, sheet or wireframe. `Err(MeshError::Access)`
    /// where the part cannot be read, the owner is not the part's, or a face's query cannot be
    /// opened; a face whose domain cannot be read is in [`Self::unread`].
    pub fn of_owner(part: &'a Part, owner: Owner, uv: UvSource) -> Result<Self, MeshError> {
        part.validate_read()?;
        let members = part.owner_members(owner)?;
        let faces = members.faces.iter().copied().collect::<Vec<_>>();
        Self::new(part, owner, uv, members, &faces)
    }

    /// `faces` of `owner`, with the owner's vertices and edges. `Err(MeshError::Access)` as
    /// [`Self::of_owner`] gives it, and where one of `faces` is not the owner's.
    pub fn of_owner_faces(
        part: &'a Part,
        owner: Owner,
        faces: &[FaceKey],
        uv: UvSource,
    ) -> Result<Self, MeshError> {
        part.validate_read()?;
        let members = part.owner_members(owner)?;
        if let Some(&face) = faces.iter().find(|face| !members.faces.contains(face)) {
            return Err(AccessError::Missing {
                part: part.key(),
                entity: Entity::Face(face),
            }
            .into());
        }
        Self::new(part, owner, uv, members, faces)
    }

    fn new(
        part: &'a Part,
        owner: Owner,
        uv: UvSource,
        members: Members,
        keys: &[FaceKey],
    ) -> Result<Self, MeshError> {
        let mut faces = BTreeMap::new();
        let mut unread = BTreeMap::new();
        for &key in keys {
            match PreparedFace::read(part, key, uv) {
                Ok(face) => {
                    faces.insert(key, face);
                }
                Err(error @ MeshError::Domain { .. }) => {
                    unread.insert(key, error);
                }
                Err(error) => return Err(error),
            }
        }
        let free_edges = match owner {
            Owner::Sheet(_) => {
                let records = members
                    .faces
                    .iter()
                    .map(|&key| part.face_record(key))
                    .collect::<Result<Vec<_>, _>>()?;
                crate::geometry::coedge_uses(records)
                    .into_iter()
                    .filter(|&(_, uses)| uses == 1)
                    .map(|(edge, _)| edge)
                    .collect()
            }
            Owner::Body(_) | Owner::Wireframe(_) => BTreeSet::new(),
        };
        Ok(Self {
            part,
            owner,
            uv,
            members,
            faces,
            unread: unread.into_iter().collect(),
            free_edges,
        })
    }

    /// The part the scope reads.
    pub fn part(&self) -> &'a Part {
        self.part
    }

    /// The body, sheet or wireframe the scope covers.
    pub fn owner(&self) -> Owner {
        self.owner
    }

    /// Where the scope takes its edges' points in a face's parameters from.
    pub fn uv(&self) -> UvSource {
        self.uv
    }

    /// The owner's shells and their vertices, edges and faces.
    pub fn members(&self) -> &Members {
        &self.members
    }

    /// The faces whose bound domain could not be read, in key order: those with no domain, and
    /// those whose domain names an edge or vertex that is bound to no current record.
    pub fn unread(&self) -> &[(FaceKey, MeshError)] {
        &self.unread
    }

    /// The edges of a sheet that its faces use once, counting coedges; empty for a body and a
    /// wireframe.
    pub fn free_edges(&self) -> &BTreeSet<EdgeKey> {
        &self.free_edges
    }

    pub(in crate::mesh) fn face(&self, key: FaceKey) -> Option<&PreparedFace<'a>> {
        self.faces.get(&key)
    }

    /// The face at `key`, to change in a test.
    #[cfg(test)]
    pub(in crate::mesh) fn face_mut(&mut self, key: FaceKey) -> Option<&mut PreparedFace<'a>> {
        self.faces.get_mut(&key)
    }

    /// The faces read, in key order.
    pub(in crate::mesh) fn faces(&self) -> impl Iterator<Item = &PreparedFace<'a>> {
        self.faces.values()
    }

    /// The face at `key`, where it was read and has a parametric domain.
    pub(in crate::mesh) fn surface_face(&self, key: FaceKey) -> Option<&PreparedFace<'a>> {
        self.face(key).filter(|face| !face.is_facets())
    }

    /// The faces read with a parametric domain, in key order.
    pub(in crate::mesh) fn surface_faces(&self) -> impl Iterator<Item = &PreparedFace<'a>> {
        self.faces.values().filter(|face| !face.is_facets())
    }

    /// The mesh faces read, in key order.
    pub(in crate::mesh) fn facet_faces(&self) -> impl Iterator<Item = &PreparedFace<'a>> {
        self.faces.values().filter(|face| face.is_facets())
    }
}
