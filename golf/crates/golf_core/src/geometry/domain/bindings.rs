/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::geometry::AccessError;
use crate::geometry::EdgeId;
use crate::geometry::EdgeKey;
use crate::geometry::Entity;
use crate::geometry::Face;
use crate::geometry::FaceDomain;
use crate::geometry::Vertex;
use crate::geometry::VertexId;
use crate::geometry::VertexKey;

fn replacements<K: Copy + Ord, V>(
    key: impl Fn(&V) -> K,
    pairs: impl Iterator<Item = (K, V)>,
    entity: impl Fn(K) -> Entity,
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

/// Which record replaces each edge and vertex of a face's boundary.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoundaryReplacements {
    edges: BTreeMap<EdgeKey, EdgeKey>,
    vertices: BTreeMap<VertexKey, VertexKey>,
}

impl BoundaryReplacements {
    /// Pairs the coedges of two boundaries, each an edge and its end vertices, in order.
    ///
    /// # Errors
    ///
    /// [`AccessError::Unbound`] where the boundaries have different numbers of coedges, naming the
    /// first edge of `old` (or of `new` where `old` is empty), or where one record would be
    /// replaced by two, or two by one.
    pub fn between(
        old: &[(EdgeKey, [VertexKey; 2])],
        new: &[(EdgeKey, [VertexKey; 2])],
    ) -> Result<Self, AccessError> {
        let first = old.first().or(new.first());
        if let Some(&(edge, _)) = first.filter(|_| old.len() != new.len()) {
            return Err(AccessError::Unbound(Entity::Edge(edge)));
        }
        let pairs = || old.iter().zip(new);
        Ok(Self {
            edges: replacements(
                |key| *key,
                pairs().map(|(&(a, _), &(b, _))| (a, b)),
                Entity::Edge,
            )?,
            vertices: replacements(
                |key| *key,
                pairs().flat_map(|((_, a), (_, b))| a.iter().copied().zip(b.iter().copied())),
                Entity::Vertex,
            )?,
        })
    }

    /// The edge that replaces `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Unbound`] where no edge replaces it.
    pub fn edge(&self, key: EdgeKey) -> Result<EdgeKey, AccessError> {
        self.edges
            .get(&key)
            .copied()
            .ok_or(AccessError::Unbound(Entity::Edge(key)))
    }

    /// The vertex that replaces `key`.
    ///
    /// # Errors
    ///
    /// [`AccessError::Unbound`] where no vertex replaces it.
    pub fn vertex(&self, key: VertexKey) -> Result<VertexKey, AccessError> {
        self.vertices
            .get(&key)
            .copied()
            .ok_or(AccessError::Unbound(Entity::Vertex(key)))
    }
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
        self.unbound(domain).is_none()
    }

    /// The first edge or vertex `domain` names, coedge by coedge, that these bindings name no
    /// record for.
    pub fn unbound(&self, domain: &FaceDomain) -> Option<Entity> {
        let edge = |id: EdgeId| {
            (!self.edges.contains_key(&id)).then(|| Entity::Edge(crate::geometry::edge_key(id)))
        };
        let vertex = |id: VertexId| {
            (!self.vertices.contains_key(&id))
                .then(|| Entity::Vertex(crate::geometry::vertex_key(id)))
        };
        match domain {
            FaceDomain::Parametric(domain) => domain
                .domain
                .loops()
                .iter()
                .flat_map(|row| &row.coedges)
                .find_map(|coedge| {
                    coedge
                        .edge()
                        .and_then(edge)
                        .or_else(|| coedge.start.vertex.and_then(vertex))
                }),
            FaceDomain::Facets(domain) => domain.vertices.iter().find_map(|&(id, _)| vertex(id)),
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
            Entity::Edge,
        )?;
        let vertices = replacements(
            |handle: &&crate::geometry::VertexHandle| handle.key,
            pairs().flat_map(|(a, b)| a.edge.ends().into_iter().zip(&b.edge.ends)),
            Entity::Vertex,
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
        edge: impl Fn(EdgeKey) -> Option<crate::geometry::EdgeHandle>,
        vertex: impl Fn(VertexKey) -> Option<crate::geometry::VertexHandle>,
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
                .ok_or(AccessError::Unbound(Entity::Edge(
                    crate::geometry::edge_key(id),
                )))
        };
        let vertex = |id| {
            vertex_handle(id)
                .map(|handle| (id, handle))
                .ok_or(AccessError::Unbound(Entity::Vertex(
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
    pub edges: BTreeMap<EdgeKey, crate::geometry::EdgeHandle>,
    pub vertices: BTreeMap<VertexKey, crate::geometry::VertexHandle>,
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
            .ok_or(AccessError::Unbound(Entity::Edge(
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
            .ok_or(AccessError::Unbound(Entity::Vertex(
                crate::geometry::vertex_key(id),
            )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transferred_identity_correspondence_rejects_splits_and_merges() {
        let [a, b, c, d] =
            [1, 2, 3, 4].map(|slot| EdgeKey::from_parts(slot, 1).expect("a nonzero edge key"));
        for (pairs, source) in [(vec![(a, c), (a, d)], a), (vec![(a, c), (b, c)], b)] {
            assert_eq!(
                replacements(|key| *key, pairs.into_iter(), Entity::Edge),
                Err(AccessError::Unbound(Entity::Edge(source)))
            );
        }
        assert_eq!(
            replacements(
                |key| *key,
                [(a, c), (a, c), (b, d)].into_iter(),
                Entity::Edge
            ),
            Ok(BTreeMap::from([(a, c), (b, d)]))
        );
        let [a, b, c, d] =
            [1, 2, 3, 4].map(|slot| VertexKey::from_parts(slot, 1).expect("a nonzero vertex key"));
        for (pairs, source) in [(vec![(a, c), (a, d)], a), (vec![(a, c), (b, c)], b)] {
            assert_eq!(
                replacements(|key| *key, pairs.into_iter(), Entity::Vertex),
                Err(AccessError::Unbound(Entity::Vertex(source)))
            );
        }
    }

    #[test]
    fn boundary_replacements_pair_coedges_in_order_and_refuse_splits_merges_and_other_lengths() {
        let [a, b, c, d] =
            [1, 2, 3, 4].map(|slot| EdgeKey::from_parts(slot, 1).expect("a nonzero edge key"));
        let [p, q, r, s] =
            [1, 2, 3, 4].map(|slot| VertexKey::from_parts(slot, 1).expect("a nonzero vertex key"));
        // A seam: the same edge twice, each time with the same ends.
        let to = BoundaryReplacements::between(
            &[(a, [p, q]), (b, [q, p]), (a, [p, q])],
            &[(c, [r, s]), (d, [s, r]), (c, [r, s])],
        )
        .expect("each record is replaced by one");
        assert_eq!(
            ([to.edge(a), to.edge(b)], [to.vertex(p), to.vertex(q)]),
            ([Ok(c), Ok(d)], [Ok(r), Ok(s)])
        );
        assert_eq!(to.edge(c), Err(AccessError::Unbound(Entity::Edge(c))));
        assert_eq!(to.vertex(r), Err(AccessError::Unbound(Entity::Vertex(r))));

        for (old, new, refused) in [
            // Of different lengths.
            (
                vec![(a, [p, q]), (b, [q, p])],
                vec![(c, [r, s])],
                Entity::Edge(a),
            ),
            (vec![], vec![(c, [r, s])], Entity::Edge(c)),
            // An edge replaced by two, then two by one.
            (
                vec![(a, [p, q]), (a, [p, q])],
                vec![(c, [r, s]), (d, [r, s])],
                Entity::Edge(a),
            ),
            (
                vec![(a, [p, q]), (b, [p, q])],
                vec![(c, [r, s]), (c, [r, s])],
                Entity::Edge(b),
            ),
            // A vertex replaced by two, then two by one.
            (vec![(a, [p, p])], vec![(c, [r, s])], Entity::Vertex(p)),
            (vec![(a, [p, q])], vec![(c, [r, r])], Entity::Vertex(q)),
        ] {
            assert_eq!(
                BoundaryReplacements::between(&old, &new),
                Err(AccessError::Unbound(refused)),
                "{old:?} to {new:?}"
            );
        }
    }
}
