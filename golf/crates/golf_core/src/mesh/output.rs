/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;

use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::geometry::AccessError;
use crate::geometry::ContextError;
use crate::geometry::DomainError;
use crate::geometry::EdgeKey;
use crate::geometry::FaceKey;
use crate::mesh::StartError;

/// A triangle mesh in which faces meeting along an edge share its vertices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    /// The points, each once, in the body's units.
    pub positions: Vec<Point3>,
    /// The triangles, each naming its corners by their indices in `positions`.
    pub triangles: Vec<Triangle>,
}

/// A triangle of a [`Mesh`], on one face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle {
    /// Its corners as indices of [`Mesh::positions`], anticlockwise seen from the side the face's
    /// normals point to.
    pub vertices: [u32; 3],
    /// The face it tessellates.
    pub face: FaceKey,
    /// The face's unit normal at each corner.
    pub normals: [Vector3; 3],
}

impl Mesh {
    /// The sides used by one triangle only, as pairs of vertices in the order the triangle runs
    /// them, sorted.
    pub fn open_edges(&self) -> Vec<[u32; 2]> {
        let mut uses: HashMap<[u32; 2], i32> = HashMap::new();
        for t in &self.triangles {
            let [a, b, c] = t.vertices;
            for (p, q) in [(a, b), (b, c), (c, a)] {
                let (key, sign) = match p < q {
                    true => ([p, q], 1),
                    false => ([q, p], -1),
                };
                *uses.entry(key).or_default() += sign;
            }
        }
        let mut open = uses
            .into_iter()
            .filter(|&(_, n)| n != 0)
            .map(|(k, n)| match n > 0 {
                true => k,
                false => [k[1], k[0]],
            })
            .collect::<Vec<_>>();
        open.sort();
        open
    }

    /// What keeps the mesh from being a closed surface, in a fixed order: points that are not
    /// finite; triangles naming missing or repeated points, and triangles collapsed onto a line;
    /// sides not used once each way; and points round which the triangles form more than one fan.
    pub fn issues(&self) -> Vec<MeshIssue> {
        let mut issues = Vec::new();
        let n = self.positions.len();
        for (point, p) in self.positions.iter().enumerate() {
            if !p.is_finite() {
                issues.push(MeshIssue::NotFinite {
                    point: point as u32,
                });
            }
        }
        // Each side, lower point first, with whether it runs from its higher point; and each
        // corner's point, with the triangle's other two corners in order.
        let mut sides = Vec::with_capacity(self.triangles.len() * 3);
        let mut around = Vec::with_capacity(self.triangles.len() * 3);
        for (triangle, t) in self.triangles.iter().enumerate() {
            let [a, b, c] = t.vertices;
            if t.vertices.iter().any(|&i| i as usize >= n) || a == b || b == c || c == a {
                issues.push(MeshIssue::Index { triangle });
                continue;
            }
            let [pa, pb, pc] = t.vertices.map(|i| self.positions[i as usize]);
            let (ab, ac) = (pb - pa, pc - pa);
            let flat = rounding::of_triangle([pa, pb, pc]);
            if ab.cross(ac).length() <= flat {
                issues.push(MeshIssue::Collapsed { triangle });
            }
            for (p, q, r) in [(a, b, c), (b, c, a), (c, a, b)] {
                sides.push(([p.min(q), p.max(q)], p > q));
                around.push((p, [q, r]));
            }
        }
        sides.sort_unstable();
        for run in sides.chunk_by(|x, y| x.0 == y.0) {
            let side = run[0].0;
            let backward = run.iter().filter(|s| s.1).count() as u32;
            let forward = run.len() as u32 - backward;
            if forward != 1 || backward != 1 {
                issues.push(MeshIssue::Side {
                    side,
                    forward,
                    backward,
                });
            }
        }
        around.sort_unstable_by_key(|&(p, _)| p);
        for run in around.chunk_by(|x, y| x.0 == y.0) {
            let corners = run.iter().map(|&(_, c)| c).collect::<Vec<_>>();
            let fans = fans(&corners);
            if fans > 1 {
                issues.push(MeshIssue::Fans {
                    point: run[0].0,
                    fans,
                });
            }
        }
        issues
    }

    /// Moves `other`'s points and triangles after this mesh's, its triangles' corners moved by this
    /// mesh's number of points. `PointLimit`, with this mesh unchanged, where the points would pass
    /// `u32::MAX`.
    pub fn extend(&mut self, other: Mesh) -> Result<(), MeshError> {
        let count = self.positions.len();
        if count.saturating_add(other.positions.len()) > u32::MAX as usize {
            return Err(MeshError::PointLimit);
        }
        let offset = count as u32;
        self.positions.extend(other.positions);
        self.triangles
            .extend(other.triangles.into_iter().map(|mut t| {
                // A corner past `other`'s points stays past the joined mesh's.
                t.vertices = t.vertices.map(|v| v.saturating_add(offset));
                t
            }));
        Ok(())
    }

    /// The volume enclosed, positive where the triangles face out.
    pub fn signed_volume(&self) -> f64 {
        self.triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.vertices.map(|i| self.positions[i as usize]);
                a.dot(b.cross(c)) / 6.
            })
            .sum()
    }

    /// The total area of the triangles.
    pub fn area(&self) -> f64 {
        self.triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.vertices.map(|i| self.positions[i as usize]);
                (b - a).cross(c - a).length() / 2.
            })
            .sum()
    }
}

/// The number of fans the triangles round a point form, each triangle given by its other two
/// corners in order: two triangles are in one fan where they share a side from the point.
fn fans(corners: &[[u32; 2]]) -> usize {
    let mut parent = (0..corners.len()).collect::<Vec<_>>();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    // A point is rarely in more than a few triangles, so the first triangle holding each corner is
    // found by looking back along the list.
    for (i, pair) in corners.iter().enumerate() {
        for &q in pair {
            if let Some(j) = corners[..i].iter().position(|c| c.contains(&q)) {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                parent[a.max(b)] = a.min(b);
            }
        }
    }
    (0..corners.len())
        .filter(|&i| root(&mut parent, i) == i)
        .count()
}

/// Something that keeps a mesh from being a valid surface.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MeshIssue {
    /// The triangle names a point the mesh does not have, or one point twice.
    #[error("MeshIssue::Index")]
    Index {
        /// The index of the triangle in [`Mesh::triangles`].
        triangle: usize,
    },
    /// The point has a coordinate that is not a finite number.
    #[error("MeshIssue::NotFinite")]
    NotFinite {
        /// The index of the point in [`Mesh::positions`].
        point: u32,
    },
    /// The triangle's corners lie on one line in space.
    #[error("MeshIssue::Collapsed")]
    Collapsed {
        /// The index of the triangle in [`Mesh::triangles`].
        triangle: usize,
    },
    /// The side, lower point first, is used `forward` times from its lower point and `backward`
    /// times from its higher.
    #[error("MeshIssue::Side")]
    Side {
        /// The side's two points, as indices of [`Mesh::positions`], lower first.
        side: [u32; 2],
        /// How many triangles run the side from its lower point.
        forward: u32,
        /// How many triangles run the side from its higher point.
        backward: u32,
    },
    /// The triangles round the point form more than one fan.
    #[error("MeshIssue::Fans")]
    Fans {
        /// The index of the point in [`Mesh::positions`].
        point: u32,
        /// How many fans the triangles round it form.
        fans: usize,
    },
}

/// Why a face could not be triangulated.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum TriangulationError {
    /// The face has no width between two vertices, so it has no triangles; see
    /// [`FaceMesh::is_flat`](crate::mesh::FaceMesh::is_flat).
    #[error("it has no width")]
    NoWidth,
    /// The face was given to be meshed on its surface but the source gives it as triangles.
    #[error("it has no surface to triangulate on")]
    NoSurface,
    /// The face's loops, cut along its surface's periods, do not join into closed outlines.
    #[error("its loops do not join up past the cuts")]
    Unjoined,
    /// The source gives no surface parameters for a point of one of the face's edges.
    #[error("the source gives no point of its parameters for a point of one of its edges")]
    NoUv,
    /// The first triangulation of the face's outline failed.
    #[error(transparent)]
    Start(StartError),
}

/// Why a part could not be read or planned for meshing, why one of its faces has no triangles, or
/// why a mesh is not whole.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum MeshError {
    /// The joined mesh has more points than a `u32` index can name.
    #[error("the joined mesh exceeds the point index limit")]
    PointLimit,
    /// The part has no record the mesher asked for.
    #[error(transparent)]
    Access(#[from] AccessError),
    /// A face has no domain to mesh in.
    #[error("face {face:?} has no domain: {error}")]
    Domain {
        /// The face.
        face: FaceKey,
        /// Why its domain could not be made.
        error: DomainError,
    },
    /// A face could not be triangulated.
    #[error("face {face:?} could not be triangulated: {reason}")]
    Triangulation {
        /// The face.
        face: FaceKey,
        /// Why not.
        reason: TriangulationError,
    },
    /// A face's outline crosses itself however finely its edges are sampled.
    #[error("the boundary of face {face:?} crosses itself however finely its edges are sampled")]
    SelfIntersectingBoundary {
        /// The face.
        face: FaceKey,
    },
    /// Refining a face would take more vertices than the limit.
    #[error("face {face:?} reached the limit of {limit} vertices")]
    VertexLimit {
        /// The face.
        face: FaceKey,
        /// The most vertices one face's mesh may have.
        limit: usize,
    },
    /// Refining a face stopped because far more of its splits were refused than made.
    #[error("refining face {face:?} stalled: far more splits were refused than made")]
    Stalled {
        /// The face.
        face: FaceKey,
    },
    /// A face could not take a point that a neighbouring face added on an edge they share.
    #[error(
        "face {face:?} could not take a point of edge {edge:?} that its neighbour added: {reason}"
    )]
    Stitch {
        /// The face.
        face: FaceKey,
        /// The edge the point is on.
        edge: EdgeKey,
        /// Why the face could not take it.
        reason: StitchReason,
    },
    /// A face has no triangles in the body's mesh, and is not one allowed to have none.
    #[error("face {face:?} has no triangles in the body's mesh")]
    Omitted {
        /// The face.
        face: FaceKey,
    },
    /// The joined mesh is not a valid surface, for each of these reasons.
    #[error(fmt = fmt_mesherror_invalid)]
    Invalid(Vec<MeshIssue>),
}

/// Why a face could not take a point that a neighbouring face added on an edge they share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, thiserror::Error)]
pub enum StitchReason {
    /// The point has no place in the face's parameters.
    #[error("the point has no place in the face's parameters")]
    NoParameters,
    /// The point cannot be joined to the ends of the chord it splits without leaving the face.
    #[error("the point cannot be joined to the chord's ends inside the face")]
    Blocked,
    /// Splitting the chord at the point would fold a triangle.
    #[error("splitting the chord there would fold a triangle")]
    Fold,
}

impl From<ContextError> for MeshError {
    fn from(error: ContextError) -> Self {
        Self::Access(error.into())
    }
}

fn fmt_mesherror_invalid(issues: &[MeshIssue], fmt: &mut std::fmt::Formatter) -> std::fmt::Result {
    let issues = issues.iter().fold(
        std::collections::BTreeMap::<String, usize>::new(),
        |mut acc, i| {
            let issue = format!("{i}");
            *acc.entry(issue).or_default() += 1;
            acc
        },
    );
    let mut f = fmt.debug_struct("MeshError::Invalid");

    for (iss, n) in issues {
        f.field(&iss, &n);
    }
    f.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh(positions: &[[f64; 3]], triangles: &[[u32; 3]]) -> Mesh {
        let face = FaceKey::from_parts(1, 1).expect("a version of one is not zero");
        Mesh {
            positions: positions.iter().map(|&p| Point3::from(p)).collect(),
            triangles: triangles
                .iter()
                .map(|&vertices| Triangle {
                    vertices,
                    face,
                    normals: [Vector3::Z; 3],
                })
                .collect(),
        }
    }

    /// The issues of `mesh` that are not sides, for a mesh too small to close.
    fn but_sides(mesh: &Mesh) -> Vec<MeshIssue> {
        let mut issues = mesh.issues();
        issues.retain(|issue| !matches!(issue, MeshIssue::Side { .. }));
        issues
    }

    const CORNERS: [[f64; 3]; 4] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    const TETRAHEDRON: [[u32; 3]; 4] = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];

    #[test]
    fn a_closed_tetrahedron_is_valid_and_an_open_sheet_only_by_a_rule_for_its_rim() {
        assert_eq!(mesh(&CORNERS, &TETRAHEDRON).issues(), vec![]);
        let sheet = mesh(&CORNERS, &[[0, 1, 2], [1, 3, 2]]);
        // A sheet's boundary is open, so it is not a closed body.
        assert_eq!(sheet.issues().len(), 4);
        let rim = crate::mesh::SideRule::new([[0, 1], [1, 3], [3, 2], [2, 0]]);
        assert_eq!(rim.issues(&sheet), vec![]);
    }

    #[test]
    fn four_uses_of_a_side_that_cancel_in_open_edges_are_an_issue() {
        // Two tetrahedra on one face, the second's copy of it turned: the shared face's sides
        // are each used twice each way, which `open_edges` does not see.
        let mut corners = CORNERS.to_vec();
        corners.push([1., 1., -1.]);
        let mut triangles = TETRAHEDRON.to_vec();
        triangles.extend([[0, 1, 2], [0, 4, 1], [1, 4, 2], [2, 4, 0]]);
        let both = mesh(&corners, &triangles);
        assert_eq!(both.open_edges(), Vec::<[u32; 2]>::new());
        let sides = both
            .issues()
            .into_iter()
            .filter(|i| matches!(i, MeshIssue::Side { .. }))
            .collect::<Vec<_>>();
        assert_eq!(
            sides,
            vec![
                MeshIssue::Side {
                    side: [0, 1],
                    forward: 2,
                    backward: 2
                },
                MeshIssue::Side {
                    side: [0, 2],
                    forward: 2,
                    backward: 2
                },
                MeshIssue::Side {
                    side: [1, 2],
                    forward: 2,
                    backward: 2
                },
            ]
        );
    }

    #[test]
    fn two_bodies_touching_at_a_point_have_two_fans_there() {
        let mut corners = CORNERS.to_vec();
        corners.extend([[-1., 0., 0.], [0., -1., 0.], [0., 0., -1.]]);
        let mut triangles = TETRAHEDRON.to_vec();
        triangles.extend([[0, 5, 4], [0, 4, 6], [0, 6, 5], [4, 5, 6]]);
        assert_eq!(
            mesh(&corners, &triangles).issues(),
            vec![MeshIssue::Fans { point: 0, fans: 2 }]
        );
    }

    #[test]
    fn a_triangle_of_distinct_points_on_one_line_is_collapsed() {
        let line = mesh(&[[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]], &[[0, 1, 2]]);
        assert_eq!(but_sides(&line), vec![MeshIssue::Collapsed { triangle: 0 }]);
    }

    #[test]
    fn a_triangle_far_from_the_origin_is_collapsed_within_the_rounding_of_its_corners() {
        // At 1e4 from the origin, a corner's rounding is 1e-8.
        let off = |y: f64| {
            mesh(
                &[[1e4, 0., 0.], [1e4 + 1., 0., 0.], [1e4 + 2., y, 0.]],
                &[[0, 1, 2]],
            )
        };
        assert_eq!(
            but_sides(&off(1e-9)),
            vec![MeshIssue::Collapsed { triangle: 0 }]
        );
        assert_eq!(but_sides(&off(1e-7)), vec![]);
    }

    #[test]
    fn a_missing_point_a_repeated_one_and_one_not_finite_are_issues() {
        let bad = mesh(
            &[[0., 0., 0.], [1., 0., 0.], [f64::NAN, 1., 0.]],
            &[[0, 1, 3], [0, 0, 1]],
        );
        assert_eq!(
            but_sides(&bad),
            vec![
                MeshIssue::NotFinite { point: 2 },
                MeshIssue::Index { triangle: 0 },
                MeshIssue::Index { triangle: 1 },
            ]
        );
    }
}
