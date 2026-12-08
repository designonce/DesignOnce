/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::geometry::AccessError;
use crate::geometry::EdgeId;
use crate::geometry::Face;
use crate::geometry::FaceDomain;
use crate::geometry::Vertex;
use crate::geometry::VertexId;

fn replacements<K: Copy + Ord, V>(
    key: impl Fn(&V) -> K,
    pairs: impl Iterator<Item = (K, V)>,
    entity: impl Fn(K) -> crate::geometry::Entity,
) -> Result<BTreeMap<K, V>, AccessError> {
    let mut forward = BTreeMap::new();
    let mut reverse = BTreeMap::new();
    for (old, value) in pairs {
        let new = key(&value);
        if forward
            .insert(old, value)
            .is_some_and(|previous| key(&previous) != new)
            || reverse
                .insert(new, old)
                .is_some_and(|previous| previous != old)
        {
            return Err(AccessError::Unbound(entity(old)));
        }
    }
    Ok(forward)
}

/// The part records that a face domain's [`EdgeId`]s and [`VertexId`]s name.
#[derive(Clone, Debug, Default)]
pub struct DomainBindings {
    /// The edge record each edge identifier names.
    pub edges: BTreeMap<EdgeId, crate::geometry::EdgeHandle>,
    /// The vertex record each vertex identifier names.
    pub vertices: BTreeMap<VertexId, crate::geometry::VertexHandle>,
}

impl DomainBindings {
    pub(in crate::geometry) fn for_face(
        domain: &FaceDomain,
        face: &Face,
    ) -> Result<Self, AccessError> {
        let handles = FaceHandles::of(face);
        Self::resolve(
            domain,
            |id| handles.edges.get(&crate::geometry::edge_key(id)).cloned(),
            |id| {
                handles
                    .vertices
                    .get(&crate::geometry::vertex_key(id))
                    .cloned()
            },
        )
    }

    /// Whether these bindings name a record for every edge and vertex `domain` names.
    pub fn covers(&self, domain: &FaceDomain) -> bool {
        match domain {
            FaceDomain::Parametric(domain) => domain
                .domain
                .loops()
                .iter()
                .flat_map(|row| &row.coedges)
                .all(|coedge| {
                    coedge.edge().is_none_or(|id| self.edges.contains_key(&id))
                        && coedge
                            .start
                            .vertex
                            .is_none_or(|id| self.vertices.contains_key(&id))
                }),
            FaceDomain::Facets(domain) => domain
                .vertices
                .iter()
                .all(|(id, _)| self.vertices.contains_key(id)),
        }
    }

    /// The retained domain's original IDs bound to replacement handles. Incompatible boundary
    /// incidences, including seam uses omitted by the fitter, return an error.
    pub(in crate::geometry) fn for_replacement(
        old: &Face,
        new: &Face,
        domain: &FaceDomain,
        held: Option<&Self>,
    ) -> Result<Self, AccessError> {
        let pairs = || old.loops.iter().flatten().zip(new.loops.iter().flatten());
        let edges = replacements(
            |handle: &&crate::geometry::EdgeHandle| handle.key,
            pairs().map(|(a, b)| (a.edge.key, &b.edge)),
            crate::geometry::Entity::Edge,
        )?;
        let vertices = replacements(
            |handle: &&crate::geometry::VertexHandle| handle.key,
            pairs().flat_map(|(a, b)| a.edge.ends().into_iter().zip(&b.edge.ends)),
            crate::geometry::Entity::Vertex,
        )?;
        Self::rebind(
            domain,
            held,
            |key| edges.get(&key).copied().cloned(),
            |key| vertices.get(&key).copied().cloned(),
        )
    }

    pub(in crate::geometry) fn rebind(
        domain: &FaceDomain,
        previous: Option<&Self>,
        edge: impl Fn(crate::geometry::EdgeKey) -> Option<crate::geometry::EdgeHandle>,
        vertex: impl Fn(crate::geometry::VertexKey) -> Option<crate::geometry::VertexHandle>,
    ) -> Result<Self, AccessError> {
        Self::resolve(
            domain,
            |id| {
                edge(match previous {
                    Some(bindings) => bindings.edges.get(&id)?.key,
                    None => crate::geometry::edge_key(id),
                })
            },
            |id| {
                vertex(match previous {
                    Some(bindings) => bindings.vertices.get(&id)?.key,
                    None => crate::geometry::vertex_key(id),
                })
            },
        )
    }

    fn resolve(
        domain: &FaceDomain,
        edge_handle: impl Fn(EdgeId) -> Option<crate::geometry::EdgeHandle>,
        vertex_handle: impl Fn(VertexId) -> Option<crate::geometry::VertexHandle>,
    ) -> Result<Self, AccessError> {
        let edge = |id| {
            edge_handle(id)
                .map(|handle| (id, handle))
                .ok_or(AccessError::Unbound(crate::geometry::Entity::Edge(
                    crate::geometry::edge_key(id),
                )))
        };
        let vertex = |id| {
            vertex_handle(id)
                .map(|handle| (id, handle))
                .ok_or(AccessError::Unbound(crate::geometry::Entity::Vertex(
                    crate::geometry::vertex_key(id),
                )))
        };
        Ok(match domain {
            FaceDomain::Parametric(domain) => {
                let coedges = || domain.domain.loops().iter().flat_map(|row| &row.coedges);
                Self {
                    edges: coedges()
                        .filter_map(|coedge| coedge.edge())
                        .map(edge)
                        .collect::<Result<_, AccessError>>()?,
                    vertices: coedges()
                        .filter_map(|coedge| coedge.start.vertex)
                        .map(vertex)
                        .collect::<Result<_, AccessError>>()?,
                }
            }
            FaceDomain::Facets(domain) => Self {
                edges: BTreeMap::new(),
                vertices: domain
                    .vertices
                    .iter()
                    .map(|&(id, _)| vertex(id))
                    .collect::<Result<_, AccessError>>()?,
            },
        })
    }
}

/// The handles of a face's edges and their vertices, by key.
pub(in crate::geometry) struct FaceHandles {
    pub edges: BTreeMap<crate::geometry::EdgeKey, crate::geometry::EdgeHandle>,
    pub vertices: BTreeMap<crate::geometry::VertexKey, crate::geometry::VertexHandle>,
}

impl FaceHandles {
    pub(in crate::geometry) fn of(face: &Face) -> Self {
        let edges: BTreeMap<_, _> = face
            .loops
            .iter()
            .flatten()
            .map(|coedge| (coedge.edge.key, coedge.edge.clone()))
            .collect();
        let vertices = edges
            .values()
            .flat_map(|edge| &edge.ends)
            .map(|handle| (handle.key, handle.clone()))
            .collect();
        Self { edges, vertices }
    }
}

/// A face's domain with the records its identifiers name.
pub struct BoundDomain {
    /// The face's domain.
    pub domain: Arc<FaceDomain>,
    /// The edge and vertex records the domain's identifiers name.
    pub bindings: Arc<DomainBindings>,
}

impl BoundDomain {
    /// The edge record `id` names.
    ///
    /// # Errors
    ///
    /// [`AccessError::Unbound`] when the bindings name no edge for `id`.
    pub fn edge(&self, id: EdgeId) -> Result<&crate::geometry::Edge, AccessError> {
        self.bindings
            .edges
            .get(&id)
            .map(|handle| &**handle)
            .ok_or(AccessError::Unbound(crate::geometry::Entity::Edge(
                crate::geometry::edge_key(id),
            )))
    }

    /// The vertex record `id` names.
    ///
    /// # Errors
    ///
    /// [`AccessError::Unbound`] when the bindings name no vertex for `id`.
    pub fn vertex(&self, id: VertexId) -> Result<&Vertex, AccessError> {
        self.bindings
            .vertices
            .get(&id)
            .map(|handle| &**handle)
            .ok_or(AccessError::Unbound(crate::geometry::Entity::Vertex(
                crate::geometry::vertex_key(id),
            )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transferred_identity_correspondence_rejects_splits_and_merges() {
        let [a, b, c, d] = [1, 2, 3, 4]
            .map(|slot| crate::geometry::EdgeKey::from_parts(slot, 1).expect("a nonzero edge key"));
        for (pairs, source) in [(vec![(a, c), (a, d)], a), (vec![(a, c), (b, c)], b)] {
            assert_eq!(
                replacements(|key| *key, pairs.into_iter(), crate::geometry::Entity::Edge),
                Err(AccessError::Unbound(crate::geometry::Entity::Edge(source)))
            );
        }
        assert_eq!(
            replacements(
                |key| *key,
                [(a, c), (a, c), (b, d)].into_iter(),
                crate::geometry::Entity::Edge
            ),
            Ok(BTreeMap::from([(a, c), (b, d)]))
        );
        let [a, b, c, d] = [1, 2, 3, 4].map(|slot| {
            crate::geometry::VertexKey::from_parts(slot, 1).expect("a nonzero vertex key")
        });
        for (pairs, source) in [(vec![(a, c), (a, d)], a), (vec![(a, c), (b, c)], b)] {
            assert_eq!(
                replacements(
                    |key| *key,
                    pairs.into_iter(),
                    crate::geometry::Entity::Vertex
                ),
                Err(AccessError::Unbound(crate::geometry::Entity::Vertex(
                    source
                )))
            );
        }
    }
}
