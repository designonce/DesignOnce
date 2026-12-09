/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;
use crate::geometry::SecondaryMap;

#[derive(Clone, Debug, Default)]
pub(in crate::part) struct Indexes {
    pub vertex_edges: Links<Vertex, Edge>,
    pub curve_edges: Links<StoredCurve, Edge>,
    pub surface_curves: Links<Surface, StoredCurve>,
    pub surface_faces: Links<Surface, Face>,
    pub edge_faces: Links<Edge, Face>,
    pub edge_shells: Links<Edge, Shell>,
    pub vertex_shells: Links<Vertex, Shell>,
    pub face_shells: Links<Face, Shell>,
}

#[derive(Debug)]
pub(in crate::part) struct Links<C, P> {
    parents: SecondaryMap<C, BTreeSet<Key<P>>>,
    children: SecondaryMap<P, BTreeSet<Key<C>>>,
}

impl<C, P> Default for Links<C, P> {
    fn default() -> Self {
        Self {
            parents: SecondaryMap::new(),
            children: SecondaryMap::new(),
        }
    }
}

impl<C, P> Clone for Links<C, P> {
    fn clone(&self) -> Self {
        Self {
            parents: self.parents.clone(),
            children: self.children.clone(),
        }
    }
}

impl<C, P: 'static> Links<C, P> {
    pub fn children(&self) -> impl Iterator<Item = Key<C>> + '_ {
        self.parents.keys()
    }

    pub fn children_of(&self, parent: Key<P>) -> impl Iterator<Item = Key<C>> + '_ {
        self.children.get(parent).into_iter().flatten().copied()
    }

    /// The child's parents in key order; none for a child with no parents.
    pub fn parents(&self, child: Key<C>) -> &BTreeSet<Key<P>> {
        self.parents
            .get(child)
            .unwrap_or(const { &BTreeSet::new() })
    }

    fn add_parent(&mut self, child: Key<C>, parent: Key<P>) -> Result<(), ContextError> {
        self.parents
            .entry(child)
            .ok_or(ContextError::Inconsistent)?
            .or_default()
            .insert(parent);
        Ok(())
    }

    fn remove_parent(&mut self, child: Key<C>, parent: Key<P>) {
        if let Some(parents) = self.parents.get_mut(child) {
            parents.remove(&parent);
            if parents.is_empty() {
                self.parents.remove(child);
            }
        }
    }

    fn revise_children(
        &mut self,
        changes: &BTreeMap<Key<C>, Option<Key<C>>>,
    ) -> Result<(), ContextError> {
        let mut replacements = Vec::new();
        for (&old, &new) in changes {
            let Some(parents) = self.parents.remove(old) else {
                continue;
            };
            for &parent in &parents {
                let children = self
                    .children
                    .get_mut(parent)
                    .ok_or(ContextError::Inconsistent)?;
                children.remove(&old);
                if let Some(new) = new {
                    children.insert(new);
                } else if children.is_empty() {
                    self.children.remove(parent);
                }
            }
            if let Some(new) = new {
                replacements.push((new, parents));
            }
        }
        for (key, parents) in replacements {
            self.parents.insert(key, parents);
        }
        Ok(())
    }

    /// Omit membership on a pure parent rekey to move its existing set.
    fn install(
        &mut self,
        old: Option<Key<P>>,
        new: Option<Key<P>>,
        membership: Option<impl Iterator<Item = Key<C>>>,
    ) -> Result<(), ContextError> {
        let previous = old
            .and_then(|key| self.children.remove(key))
            .unwrap_or_default();
        let Some(new) = new else {
            if let Some(old) = old {
                for child in previous {
                    self.remove_parent(child, old);
                }
            }
            return Ok(());
        };
        let children = if let Some(membership) = membership {
            let children = membership.collect::<BTreeSet<_>>();
            if let Some(old) = old {
                for child in previous.difference(&children) {
                    self.remove_parent(*child, old);
                }
            }
            for child in children.difference(&previous) {
                self.add_parent(*child, new)?;
            }
            if let Some(old) = old {
                for child in previous.intersection(&children) {
                    self.rekey_parent(*child, old, new)?;
                }
            }
            children
        } else {
            if let Some(old) = old {
                for &child in &previous {
                    self.rekey_parent(child, old, new)?;
                }
            }
            previous
        };
        if !children.is_empty() {
            self.children.insert(new, children);
        }
        Ok(())
    }

    fn rekey_parent(
        &mut self,
        child: Key<C>,
        old: Key<P>,
        new: Key<P>,
    ) -> Result<(), ContextError> {
        let parents = self
            .parents
            .get_mut(child)
            .ok_or(ContextError::Inconsistent)?;
        parents.remove(&old);
        parents.insert(new);
        Ok(())
    }

    fn validate(
        &self,
        issues: &mut Vec<crate::part::Issue>,
        child_entity: fn(Key<C>) -> Entity,
        parent_entity: fn(Key<P>) -> Entity,
    ) {
        let forward = self
            .parents
            .iter()
            .flat_map(|(child, parents)| parents.iter().map(move |&parent| (child, parent)))
            .filter(|(child, parent)| {
                self.children
                    .get(*parent)
                    .is_none_or(|keys| !keys.contains(child))
            });
        let reverse = self
            .children
            .iter()
            .flat_map(|(parent, children)| children.iter().map(move |&child| (child, parent)))
            .filter(|(child, parent)| {
                self.parents
                    .get(*child)
                    .is_none_or(|keys| !keys.contains(parent))
            });
        issues.extend(forward.chain(reverse).map(|(child, parent)| {
            crate::part::Issue::Adjacency {
                child: child_entity(child),
                parent: parent_entity(parent),
            }
        }));
    }

    #[cfg(test)]
    pub(super) fn assert_pairs(&self, pairs: impl Iterator<Item = (Key<C>, Key<P>)>) {
        let mut parents = BTreeMap::<_, BTreeSet<_>>::new();
        let mut children = BTreeMap::<_, BTreeSet<_>>::new();
        for (child, parent) in pairs {
            parents.entry(child).or_default().insert(parent);
            children.entry(parent).or_default().insert(child);
        }
        assert_eq!(
            self.parents
                .iter()
                .map(|(k, v)| (k, v.clone()))
                .collect::<BTreeMap<_, _>>(),
            parents
        );
        assert_eq!(
            self.children
                .iter()
                .map(|(k, v)| (k, v.clone()))
                .collect::<BTreeMap<_, _>>(),
            children
        );
    }

    #[cfg(test)]
    pub fn link(&mut self, child: Key<C>, parent: Key<P>) {
        self.add_parent(child, parent).expect("valid test child");
        self.children
            .entry(parent)
            .expect("installed parent generation")
            .or_default()
            .insert(child);
    }

    #[cfg(test)]
    pub fn unlink(&mut self, child: Key<C>, parent: Key<P>) {
        self.remove_parent(child, parent);
        if let Some(children) = self.children.get_mut(parent) {
            children.remove(&child);
            if children.is_empty() {
                self.children.remove(parent);
            }
        }
    }
}

impl Indexes {
    pub fn validate(&self, issues: &mut Vec<crate::part::Issue>) {
        self.vertex_edges
            .validate(issues, Entity::Vertex, Entity::Edge);
        self.curve_edges
            .validate(issues, Entity::Curve, Entity::Edge);
        self.surface_curves
            .validate(issues, Entity::Surface, Entity::Curve);
        self.surface_faces
            .validate(issues, Entity::Surface, Entity::Face);
        self.edge_faces.validate(issues, Entity::Edge, Entity::Face);
        self.edge_shells
            .validate(issues, Entity::Edge, Entity::Shell);
        self.vertex_shells
            .validate(issues, Entity::Vertex, Entity::Shell);
        self.face_shells
            .validate(issues, Entity::Face, Entity::Shell);
    }
    pub fn revise_vertices(
        &mut self,
        changes: &BTreeMap<VertexKey, Option<VertexKey>>,
    ) -> Result<(), ContextError> {
        self.vertex_shells.revise_children(changes)?;
        self.vertex_edges.revise_children(changes)
    }
    pub fn revise_surfaces(
        &mut self,
        changes: &BTreeMap<SurfaceKey, Option<SurfaceKey>>,
    ) -> Result<(), ContextError> {
        self.surface_curves.revise_children(changes)?;
        self.surface_faces.revise_children(changes)
    }
    pub fn revise_curves(
        &mut self,
        changes: &BTreeMap<CurveKey, Option<CurveKey>>,
    ) -> Result<(), ContextError> {
        self.curve_edges.revise_children(changes)
    }
    pub fn revise_edges(
        &mut self,
        changes: &BTreeMap<EdgeKey, Option<EdgeKey>>,
    ) -> Result<(), ContextError> {
        self.edge_shells.revise_children(changes)?;
        self.edge_faces.revise_children(changes)
    }
    pub fn revise_faces(
        &mut self,
        changes: &BTreeMap<FaceKey, Option<FaceKey>>,
    ) -> Result<(), ContextError> {
        self.face_shells.revise_children(changes)
    }

    pub fn curve(
        &mut self,
        old: Option<(CurveKey, &StoredCurve)>,
        new: Option<(CurveKey, &StoredCurve)>,
    ) -> Result<(), ContextError> {
        self.surface_curves.install(
            old.map(|v| v.0),
            new.map(|v| v.0),
            new.map(|(_, curve)| curve.supporting_surface().into_iter()),
        )
    }
    pub fn edge(
        &mut self,
        old: Option<(EdgeKey, &Edge)>,
        new: Option<(EdgeKey, &Edge)>,
        affected: EdgeAffected,
    ) -> Result<(), ContextError> {
        let membership = new
            .filter(|_| old.is_none() || affected.vertices)
            .map(|(_, edge)| edge.ends().into_iter());
        self.vertex_edges
            .install(old.map(|v| v.0), new.map(|v| v.0), membership)?;
        self.curve_edges.install(
            old.map(|v| v.0),
            new.map(|v| v.0),
            new.filter(|_| old.is_none() || affected.curve)
                .map(|(_, edge)| std::iter::once(edge.curve.key)),
        )
    }
    pub fn face(
        &mut self,
        old: Option<(FaceKey, &Face)>,
        new: Option<(FaceKey, &Face)>,
        affected: FaceAffected,
    ) -> Result<(), ContextError> {
        let membership = new
            .filter(|_| old.is_none() || affected.loops)
            .map(|(_, face)| face.loops.iter().flatten().map(|c| c.edge.key));
        self.edge_faces
            .install(old.map(|v| v.0), new.map(|v| v.0), membership)?;
        self.surface_faces.install(
            old.map(|v| v.0),
            new.map(|v| v.0),
            new.filter(|_| old.is_none() || affected.surface)
                .map(|(_, face)| std::iter::once(face.surface.key)),
        )
    }
    pub fn shell(
        &mut self,
        old: Option<(ShellKey, &Shell)>,
        new: Option<(ShellKey, &Shell)>,
        affected: ShellAffected,
    ) -> Result<(), ContextError> {
        let members =
            new.filter(|_| old.is_none() || affected.membership || affected.indexed_members);
        self.edge_shells.install(
            old.map(|v| v.0),
            new.map(|v| v.0),
            members.map(|(_, shell)| shell.edge_keys()),
        )?;
        self.vertex_shells.install(
            old.map(|v| v.0),
            new.map(|v| v.0),
            members.map(|(_, shell)| shell.vertex_keys()),
        )?;
        let membership = new
            .filter(|_| old.is_none() || affected.membership)
            .map(|(_, shell)| shell.face_keys());
        self.face_shells
            .install(old.map(|v| v.0), new.map(|v| v.0), membership)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rekeys_preserve_both_directions_when_children_exchange_slots() {
        let a = EdgeKey::from_parts(0, 1).expect("valid key");
        let b = EdgeKey::from_parts(1, 1).expect("valid key");
        let moved_a = EdgeKey::from_parts(1, 3).expect("valid successor");
        let moved_b = EdgeKey::from_parts(0, 3).expect("valid successor");
        let f = FaceKey::from_parts(0, 1).expect("valid key");
        let g = FaceKey::from_parts(1, 1).expect("valid key");
        let new_f = FaceKey::from_parts(0, 3).expect("valid successor");
        let mut links = Links::<Edge, Face>::default();
        links.link(a, f);
        links.link(a, g);
        links.link(b, g);
        links
            .revise_children(&[(a, Some(moved_a)), (b, Some(moved_b))].into())
            .expect("current child keys");
        links
            .install(Some(f), Some(new_f), None::<std::iter::Empty<_>>)
            .expect("current parent key");
        assert_eq!(links.parents(moved_a), &BTreeSet::from([new_f, g]));
        assert_eq!(links.parents(moved_b), &BTreeSet::from([g]));
        assert!(links.parents(a).is_empty());
        assert!(links.parents(b).is_empty());
        assert_eq!(links.children.get(g), Some(&[moved_a, moved_b].into()));
        assert_eq!(links.children.get(new_f), Some(&[moved_a].into()));
        assert!(links.children.get(f).is_none());
        let mut issues = Vec::new();
        links.validate(&mut issues, Entity::Edge, Entity::Face);
        assert!(issues.is_empty());
        links.children.remove(new_f);
        links.validate(&mut issues, Entity::Edge, Entity::Face);
        assert_eq!(
            issues,
            [crate::part::Issue::Adjacency {
                child: Entity::Edge(moved_a),
                parent: Entity::Face(new_f)
            }]
        );
    }
}
