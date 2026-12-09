/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which sides of one owner's mesh may be used once, by the owner's kind.

use std::collections::HashSet;

use crate::mesh::Mesh;
use crate::mesh::MeshIssue;

/// The sides of one owner's mesh that may be used once: those that run along a free edge of a
/// sheet, each as its two points, lower first. A side runs along a free edge where its two points
/// are next to each other in the edge's points, in order along it. Empty for a body, which is
/// expected closed, and for a wireframe, which has no triangles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SideRule {
    open: HashSet<[u32; 2]>,
}

impl SideRule {
    /// The rule that allows each of `sides` to be used once. A side whose two points are one is
    /// left out.
    pub(in crate::mesh) fn new(sides: impl IntoIterator<Item = [u32; 2]>) -> Self {
        let open = sides
            .into_iter()
            .filter(|[a, b]| a != b)
            .map(|[a, b]| [a.min(b), a.max(b)])
            .collect();
        Self { open }
    }

    /// [`Mesh::issues`] without each side used once that is one of these.
    pub fn issues(&self, mesh: &Mesh) -> Vec<MeshIssue> {
        let mut issues = mesh.issues();
        issues.retain(|issue| match issue {
            MeshIssue::Side {
                side,
                forward,
                backward,
            } => forward + backward != 1 || !self.open.contains(side),
            _ => true,
        });
        issues
    }

    /// The rule for a copy of the mesh in which point `i` has become point `one[i]`, as when points
    /// that are equal in single precision are joined. A side whose two ends become one point is
    /// left out.
    pub fn with_points_joined(&self, one: &[u32]) -> Self {
        let to = |p: u32| one.get(p as usize).copied().unwrap_or(p);
        Self::new(self.open.iter().map(|&[a, b]| [to(a), to(b)]))
    }

    /// Whether the rule allows no side to be used once.
    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// Adds `other`'s sides, for a mesh joined after `points` points.
    pub(in crate::mesh) fn join(&mut self, other: &Self, points: u32) {
        self.open
            .extend(other.open.iter().map(|side| side.map(|p| p + points)));
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point3;
    use golf_spaces::Vector3;

    use super::*;
    use crate::geometry::FaceKey;
    use crate::mesh::Triangle;

    /// Two triangles of the unit square, 0 1 2 3 round its rim, sharing the diagonal 0 2.
    fn square() -> Mesh {
        let face = FaceKey::from_parts(1, 1).expect("a version of one is not zero");
        Mesh {
            positions: [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]]
                .map(Point3::from)
                .to_vec(),
            triangles: [[0, 1, 2], [0, 2, 3]]
                .map(|vertices| Triangle {
                    vertices,
                    face,
                    normals: [Vector3::Z; 3],
                })
                .to_vec(),
        }
    }

    fn rim() -> SideRule {
        SideRule::new([[0, 1], [2, 1], [2, 3], [3, 0]])
    }

    #[test]
    fn a_side_used_once_is_allowed_only_where_the_rule_holds_it() {
        let mut half = square();
        assert_eq!(rim().issues(&half), vec![]);
        assert_eq!(SideRule::default().issues(&half).len(), 4);
        half.triangles.remove(1);
        assert_eq!(
            rim().issues(&half),
            vec![MeshIssue::Side {
                side: [0, 2],
                forward: 0,
                backward: 1,
            }]
        );
    }

    #[test]
    fn a_side_used_twice_the_same_way_is_an_issue_on_a_free_edge_too() {
        let mut twice = square();
        twice.triangles.push(twice.triangles[0]);
        let sides = rim()
            .issues(&twice)
            .into_iter()
            .filter(|i| matches!(i, MeshIssue::Side { .. }))
            .collect::<Vec<_>>();
        assert_eq!(
            sides,
            vec![
                MeshIssue::Side {
                    side: [0, 1],
                    forward: 2,
                    backward: 0,
                },
                MeshIssue::Side {
                    side: [0, 2],
                    forward: 1,
                    backward: 2,
                },
                MeshIssue::Side {
                    side: [1, 2],
                    forward: 2,
                    backward: 0,
                },
            ]
        );
    }

    #[test]
    fn joining_points_moves_the_rule_s_sides_and_leaves_out_those_that_become_one_point() {
        // Point 1 joined to 0: side 0 1 becomes no side, and 1 2 becomes 0 2.
        let joined = rim().with_points_joined(&[0, 0, 2, 3]);
        assert_eq!(joined, SideRule::new([[0, 2], [2, 3], [0, 3]]));
        let mut moved = SideRule::new([[0, 1]]);
        moved.join(&rim(), 4);
        assert_eq!(
            moved,
            SideRule::new([[0, 1], [4, 5], [5, 6], [6, 7], [4, 7]])
        );
    }
}
