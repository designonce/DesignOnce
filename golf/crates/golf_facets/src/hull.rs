/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;

use golf_spaces::Point3;
use robust::Coord3D;
use robust::orient3d;

use crate::FacetBody;
use crate::FacetError;

/// The convex hull of `points`: a closed body of the points on it, each triangle anticlockwise
/// from outside. Which side of a triangle a point is on is decided exactly. Points on the hull's
/// surface between its corners are left out.
///
/// # Errors
///
/// - [`FacetError::NotFinite`] when a point has a coordinate that is infinite or NaN.
/// - [`FacetError::Flat`] when the points lie in one plane, or fewer than four are distinct.
pub fn convex_hull(points: &[Point3]) -> Result<FacetBody, FacetError> {
    if let Some(point) = points.iter().position(|p| !p.is_finite()) {
        return Err(FacetError::NotFinite { point });
    }
    let mut points = points.to_vec();
    points.sort_by(|a, b| {
        a.x.total_cmp(&b.x)
            .then(a.y.total_cmp(&b.y))
            .then(a.z.total_cmp(&b.z))
    });
    points.dedup();
    let simplex = simplex(&points).ok_or(FacetError::Flat)?;
    let mut hull = Hull {
        points: &points,
        faces: Vec::new(),
        edges: HashMap::new(),
    };
    let first = simplex.map(|corners| hull.add(corners));
    for p in (0..points.len() as u32).filter(|p| !simplex.iter().any(|c| c.contains(p))) {
        if let Some(&f) = first.iter().find(|&&f| hull.above(f, p)) {
            hull.faces[f].outside.push(p);
        }
    }
    let mut ahead = first.to_vec();
    while let Some(f) = ahead.pop() {
        if hull.faces[f].alive {
            ahead.extend(hull.raise(f));
        }
    }
    hull.into_body()
}

/// The four faces of a tetrahedron of the points, each anticlockwise from outside; `None` where
/// the points lie in one plane.
fn simplex(points: &[Point3]) -> Option<[[u32; 3]; 4]> {
    let far = |score: &dyn Fn(Point3) -> f64| {
        (0..points.len())
            .map(|i| (i, score(points[i])))
            .filter(|(_, s)| *s > 0.)
            .max_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(i, _)| i)
    };
    let pa = *points.first()?;
    let b = far(&|p| (p - pa).length_squared())?;
    let pb = points[b];
    let c = far(&|p| (pb - pa).cross(p - pa).length_squared())?;
    let pc = points[c];
    let d = far(&|p| orient(pa, pb, pc, p).abs())?;
    let corners = [0, b, c, d].map(|i| i as u32);
    Some(
        [[0, 1, 2, 3], [0, 3, 1, 2], [1, 3, 2, 0], [2, 3, 0, 1]].map(|[i, j, k, l]| {
            let [i, j, k, l] = [i, j, k, l].map(|n| corners[n]);
            let at = |n: u32| points[n as usize];
            match orient(at(i), at(j), at(k), at(l)) < 0. {
                true => [i, k, j],
                false => [i, j, k],
            }
        }),
    )
}

/// Negative where `p` is on the side of `a`, `b` and `c` from which they run anticlockwise,
/// positive on the other side and zero in their plane, exactly.
fn orient(a: Point3, b: Point3, c: Point3, p: Point3) -> f64 {
    let coord = |p: Point3| Coord3D {
        x: p.x,
        y: p.y,
        z: p.z,
    };
    orient3d(coord(a), coord(b), coord(c), coord(p))
}

struct Face {
    corners: [u32; 3],
    /// The points above the face and above no face made before it.
    outside: Vec<u32>,
    alive: bool,
}

struct Hull<'a> {
    points: &'a [Point3],
    faces: Vec<Face>,
    /// The face each edge runs anticlockwise round, by its start and end.
    edges: HashMap<(u32, u32), usize>,
}

impl Hull<'_> {
    fn at(&self, p: u32) -> Point3 {
        self.points[p as usize]
    }

    fn above(&self, f: usize, p: u32) -> bool {
        let [a, b, c] = self.faces[f].corners.map(|i| self.at(i));
        orient(a, b, c, self.at(p)) < 0.
    }

    fn add(&mut self, corners: [u32; 3]) -> usize {
        let f = self.faces.len();
        for (i, j) in sides(corners) {
            self.edges.insert((i, j), f);
        }
        self.faces.push(Face {
            corners,
            outside: Vec::new(),
            alive: true,
        });
        f
    }

    /// Takes in the point of face `f`'s outside furthest from it, replacing the faces it sees by
    /// faces to it, and gives the new faces with points outside them.
    fn raise(&mut self, f: usize) -> Vec<usize> {
        let [a, b, c] = self.faces[f].corners.map(|i| self.at(i));
        let normal = (b - a).cross(c - a);
        let height = |p: u32| normal.dot(self.at(p) - a);
        let Some(apex) = self.faces[f]
            .outside
            .iter()
            .copied()
            .max_by(|&p, &q| height(p).total_cmp(&height(q)))
        else {
            return Vec::new();
        };
        let mut seen = vec![f];
        let mut visible = std::collections::HashSet::from([f]);
        let mut horizon = Vec::new();
        let mut next = 0;
        while next < seen.len() {
            let g = seen[next];
            next += 1;
            for (i, j) in sides(self.faces[g].corners) {
                let Some(&h) = self.edges.get(&(j, i)) else {
                    continue;
                };
                if visible.contains(&h) {
                    continue;
                }
                match self.above(h, apex) {
                    true => {
                        visible.insert(h);
                        seen.push(h);
                    }
                    false => horizon.push((i, j)),
                }
            }
        }
        let mut orphans = Vec::new();
        for &g in &seen {
            self.faces[g].alive = false;
            orphans.append(&mut self.faces[g].outside);
            for (i, j) in sides(self.faces[g].corners) {
                if self.edges.get(&(i, j)) == Some(&g) {
                    self.edges.remove(&(i, j));
                }
            }
        }
        let made = horizon
            .into_iter()
            .map(|(i, j)| self.add([i, j, apex]))
            .collect::<Vec<_>>();
        for p in orphans.into_iter().filter(|&p| p != apex) {
            if let Some(&g) = made.iter().find(|&&g| self.above(g, p)) {
                self.faces[g].outside.push(p);
            }
        }
        made.into_iter()
            .filter(|&g| !self.faces[g].outside.is_empty())
            .collect()
    }

    fn into_body(self) -> Result<FacetBody, FacetError> {
        let mut index = HashMap::new();
        let mut points = Vec::new();
        let triangles = self
            .faces
            .iter()
            .filter(|f| f.alive)
            .map(|f| {
                f.corners.map(|p| {
                    *index.entry(p).or_insert_with(|| {
                        points.push(self.at(p));
                        points.len() as u32 - 1
                    })
                })
            })
            .collect();
        FacetBody::new(points, triangles)
    }
}

fn sides([a, b, c]: [u32; 3]) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}
