/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::OnceLock;

use golf_spaces::Rigid;

use super::Part;
use super::read::PartView;
use crate::geometry::AccessError;
use crate::geometry::Edge;
use crate::geometry::EdgeKey;
use crate::geometry::Entity;
use crate::geometry::Face;
use crate::geometry::FaceKey;
use crate::geometry::Handle;
use crate::geometry::Isometry;
use crate::geometry::Shell;
use crate::geometry::ShellKey;
use crate::geometry::Vertex;
use crate::geometry::VertexKey;

/// A part's vertices, edges, faces and shells in a supplied frame.
pub struct PlacedPart<'a> {
    source: &'a Part,
    placement: Rigid<Isometry<3>>,
    moved: Option<MovedRecords>,
}

/// The source part's records with every body placement composed into them, with each record's
/// own derived values.
pub(in crate::part) struct MovedRecords {
    pub(in crate::part) vertices: BTreeMap<VertexKey, Arc<Vertex>>,
    pub(in crate::part) edges:
        BTreeMap<EdgeKey, (Arc<Edge>, OnceLock<Option<crate::geometry::EdgeBounds>>)>,
    pub(in crate::part) faces: BTreeMap<FaceKey, MovedFace>,
    pub(in crate::part) shells: BTreeMap<ShellKey, MovedShell>,
}

pub(in crate::part) struct MovedFace {
    pub(in crate::part) record: Arc<Face>,
    pub(in crate::part) values: crate::geometry::FaceValues,
    /// Made from the source face's prepared values when first asked for.
    pub(in crate::part) prepared: OnceLock<Box<crate::geometry::FacePrepared>>,
}

pub(in crate::part) struct MovedShell {
    pub(in crate::part) record: Arc<Shell>,
    pub(in crate::part) tree: OnceLock<Arc<golf_bvh::Bvh<golf_spaces::Vector3>>>,
}

impl<'a> PlacedPart<'a> {
    /// The part `source` placed by `placement`.
    ///
    /// # Errors
    ///
    /// [`AccessError::InvalidPlacement`] where `placement` is not rigid, and
    /// [`AccessError::Context`] where `source` comes from an aborted operation.
    pub fn new(source: &'a Part, placement: Isometry<3>) -> Result<Self, AccessError> {
        Self::in_frame(
            source,
            Rigid::new(placement).map_err(|_| AccessError::InvalidPlacement)?,
        )
    }

    /// Borrows the source's records where the placement and every body placement are the
    /// identity; otherwise composes them into copies of the records.
    pub fn in_frame(source: &'a Part, placement: Rigid<Isometry<3>>) -> Result<Self, AccessError> {
        source.validate_read()?;
        if placement == Rigid::IDENTITY {
            let entities = source
                .vertices()
                .map(|(k, _)| Entity::Vertex(k))
                .chain(source.edges().map(|(k, _)| Entity::Edge(k)))
                .chain(source.faces().map(|(k, _)| Entity::Face(k)))
                .chain(source.shells().map(|(k, _)| Entity::Shell(k)));
            if entities.into_iter().all(|entity| {
                source.body_placement(entity) == Ok(crate::geometry::BodyPlacement::identity())
            }) {
                return Ok(Self {
                    source,
                    placement,
                    moved: None,
                });
            }
        }
        let frame = |entity| {
            let at = source.body_placement(entity)?.rigid();
            placement
                .compose(at)
                .map_err(|_| AccessError::InvalidPlacement)
        };
        let compose = |entity, original| {
            let placement = frame(entity)?;
            placement
                .compose(original)
                .map_err(|_| AccessError::InvalidPlacement)
        };
        let vertices = source
            .vertices()
            .map(|(key, record)| {
                let point = frame(Entity::Vertex(key))? * record.point_local();
                if !point.is_finite() {
                    return Err(AccessError::InvalidPlacement);
                }
                Ok((
                    key,
                    Arc::new(Vertex {
                        point_local: point,
                        ..record.clone()
                    }),
                ))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let edges = source
            .edges()
            .map(|(key, record)| {
                let [a, b] = record.ends();
                let ends = [
                    Handle::new(
                        a,
                        vertices
                            .get(&a)
                            .ok_or(source.missing(Entity::Vertex(a)))?
                            .clone(),
                    ),
                    Handle::new(
                        b,
                        vertices
                            .get(&b)
                            .ok_or(source.missing(Entity::Vertex(b)))?
                            .clone(),
                    ),
                ];
                Ok((
                    key,
                    (
                        Arc::new(record.moved_local(
                            compose(Entity::Edge(key), record.placement_local)?,
                            ends,
                        )),
                        OnceLock::new(),
                    ),
                ))
            })
            .collect::<Result<BTreeMap<_, _>, AccessError>>()?;
        let faces = source
            .faces()
            .map(|(key, record)| {
                let loops = record
                    .loops()
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|c| {
                                let key = c.edge_key();
                                Ok(c.clone().with_edge(Handle::new(
                                    key,
                                    edges
                                        .get(&key)
                                        .ok_or(source.missing(Entity::Edge(key)))?
                                        .0
                                        .clone(),
                                )))
                            })
                            .collect::<Result<Vec<_>, AccessError>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((
                    key,
                    MovedFace {
                        record: Arc::new(record.moved_local(
                            compose(Entity::Face(key), record.placement_local)?,
                            loops,
                        )),
                        values: crate::geometry::FaceValues::default(),
                        prepared: OnceLock::new(),
                    },
                ))
            })
            .collect::<Result<BTreeMap<_, _>, AccessError>>()?;
        let shells = source
            .shells()
            .map(|(key, record)| {
                let contents = record.contents().try_map(
                    |f| {
                        faces
                            .get(&f.key)
                            .map(|face| Handle::new(f.key, face.record.clone()))
                            .ok_or(source.missing(Entity::Face(f.key)))
                    },
                    |e| {
                        edges
                            .get(&e.key)
                            .map(|(edge, _)| Handle::new(e.key, edge.clone()))
                            .ok_or(source.missing(Entity::Edge(e.key)))
                    },
                    |v| {
                        vertices
                            .get(&v.key)
                            .map(|vertex| Handle::new(v.key, vertex.clone()))
                            .ok_or(source.missing(Entity::Vertex(v.key)))
                    },
                )?;
                Ok((
                    key,
                    MovedShell {
                        record: Arc::new(Shell::from_contents(contents)),
                        tree: OnceLock::new(),
                    },
                ))
            })
            .collect::<Result<BTreeMap<_, _>, AccessError>>()?;
        source.validate_read()?;
        Ok(Self {
            source,
            placement,
            moved: Some(MovedRecords {
                vertices,
                edges,
                faces,
                shells,
            }),
        })
    }

    /// A [`PartView`] of the placed records. Its [`key`](PartView::key) is `Some` only where no
    /// record had to be moved (the identity frame and every body placement the identity), so
    /// callers must not rely on either answer.
    pub fn view(&self) -> PartView<'_> {
        PartView::new(self.source, self.moved.as_ref())
    }

    /// The placement of the source part.
    pub fn placement(&self) -> Rigid<Isometry<3>> {
        self.placement
    }

    /// The part this placed part reads.
    pub fn source(&self) -> &'a Part {
        self.source
    }
}
