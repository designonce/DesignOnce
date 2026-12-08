/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Ear clipping of a polygon with holes, after joining each hole to the outline by a bridge.

use std::collections::BinaryHeap;
use std::collections::HashMap;

use golf_spaces::Point2;
use golf_spaces::Vector2;

use crate::mesh::predicates::in_triangle;
use crate::mesh::predicates::orient;

/// Why ear clipping could not triangulate a polygon with holes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EarError {
    /// No point of the outline can be joined to a hole by a straight side that crosses nothing:
    /// the hole with this index.
    #[error("no point of the outline can be joined to hole {0}")]
    NoBridge(usize),
    /// No corner left can be cut off as a triangle: this many corners were left.
    #[error("ear clipping found no ear with {0} corners left")]
    Stuck(usize),
}

/// Where a hole touches the polygon at a point, as indices into `points`: the polygon's point
/// there and the one after it, and the hole's point there and the one after it. The polygon's
/// side into the touch goes on with the hole's side out of it, and the hole's side into it with
/// the polygon's side out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::mesh) struct Touch {
    pub ring: usize,
    pub ring_next: usize,
    pub hole: usize,
    pub hole_next: usize,
}

/// Triangles of the anticlockwise `outer` with clockwise `holes`, as indices into `points`, and
/// where holes touch the polygon. `scale` turns a coordinate difference into a length along each
/// axis, for telling how flat an ear is and which ears to clip first; the tests that decide
/// validity are exact and do not use it.
pub(in crate::mesh) fn triangulate(
    points: &[Point2],
    outer: &[usize],
    holes: &[Vec<usize>],
    scale: Vector2,
) -> Result<(Vec<[usize; 3]>, Vec<Touch>), EarError> {
    let mut ring = outer.to_vec();
    let mut order = (0..holes.len()).collect::<Vec<_>>();
    let rightmost = |hole: &[usize]| {
        (0..hole.len())
            .max_by(|&a, &b| {
                let (pa, pb) = (points[hole[a]], points[hole[b]]);
                pa.x.total_cmp(&pb.x).then(pb.y.total_cmp(&pa.y))
            })
            .unwrap_or(0)
    };
    order.sort_by(|&a, &b| {
        let (pa, pb) = (
            points[holes[a][rightmost(&holes[a])]],
            points[holes[b][rightmost(&holes[b])]],
        );
        pb.x.total_cmp(&pa.x)
    });
    let mut touches = Vec::new();
    for h in order {
        let hole = &holes[h];
        let n = hole.len();
        let mut spliced = Vec::with_capacity(ring.len() + n + 2);
        // A hole touching the ring at a point joins it there: the ring passes through that place
        // twice, once into the hole and once out of it.
        let touch = (0..n).find_map(|s| {
            ring.iter()
                .position(|&v| points[v] == points[hole[s]])
                .map(|at| (s, at))
        });
        match touch {
            Some((start, at)) => {
                touches.push(Touch {
                    ring: ring[at],
                    ring_next: ring[(at + 1) % ring.len()],
                    hole: hole[start],
                    hole_next: hole[(start + 1) % n],
                });
                spliced.extend_from_slice(&ring[..=at]);
                spliced.extend((1..=n).map(|i| hole[(start + i) % n]));
                spliced.extend_from_slice(&ring[at + 1..]);
            }
            None => {
                let start = rightmost(hole);
                let at = bridge(points, &ring, points[hole[start]]).ok_or(EarError::NoBridge(h))?;
                spliced.extend_from_slice(&ring[..=at]);
                spliced.extend((0..=n).map(|i| hole[(start + i) % n]));
                spliced.extend_from_slice(&ring[at..]);
            }
        }
        ring = spliced;
    }
    Ok((clip(points, &ring, scale)?, touches))
}

/// The place in `ring` of the vertex that point `m`, inside the ring, can be joined to by a segment
/// crossing nothing: by casting a ray from `m` in `+x` (Eberly's method).
fn bridge(points: &[Point2], ring: &[usize], m: Point2) -> Option<usize> {
    let n = ring.len();
    let mut nearest: Option<(f64, usize)> = None;
    for i in 0..n {
        let (p, q) = (points[ring[i]], points[ring[(i + 1) % n]]);
        // Seen from inside, the ray leaves through a side going up.
        if !(p.y <= m.y && q.y >= m.y && p.y != q.y) {
            continue;
        }
        let x = p.x + (m.y - p.y) * (q.x - p.x) / (q.y - p.y);
        if x < m.x {
            continue;
        }
        let candidate = match p.x >= q.x {
            true => i,
            false => (i + 1) % n,
        };
        if nearest.is_none_or(|(best, _)| x < best) {
            nearest = Some((x, candidate));
        }
    }
    let (x, first) = nearest?;
    let p = points[ring[first]];
    let hit = Point2::new(x, m.y);
    // A corner inside the triangle from m to the hit and the candidate would block the view: take
    // the one at the least angle to the ray instead.
    let (lo, hi) = match p.y < m.y {
        true => (p, hit),
        false => (hit, p),
    };
    let mut best = (first, f64::INFINITY, f64::INFINITY);
    for (i, &v) in ring.iter().enumerate() {
        let r = points[v];
        if r == m || r.x < m.x {
            continue;
        }
        let inside = r == p || r == hit || in_triangle(m, lo, hi, r);
        if !inside || !sees(points, ring, i, m) {
            continue;
        }
        let tan = (r.y - m.y).abs() / (r.x - m.x);
        let distance = (r - m).length_squared();
        if tan < best.1 || (tan == best.1 && distance < best.2) {
            best = (i, tan, distance);
        }
    }
    Some(best.0)
}

/// Whether `m` lies inside the ring's interior angle at place `i`.
fn sees(points: &[Point2], ring: &[usize], i: usize, m: Point2) -> bool {
    let n = ring.len();
    let (a, p, b) = (
        points[ring[(i + n - 1) % n]],
        points[ring[i]],
        points[ring[(i + 1) % n]],
    );
    match orient(a, p, b) >= 0. {
        true => orient(a, p, m) > 0. && orient(p, b, m) > 0.,
        false => orient(a, p, m) > 0. || orient(p, b, m) > 0.,
    }
}

/// Whether a triangle is so flat that a corner is all but on the opposite side: an ear only taken
/// where there is no other.
fn is_flat(a: Point2, b: Point2, c: Point2, scale: Vector2) -> bool {
    const FLAT: f64 = 1e-9;
    let (ab, ac, bc) = ((b - a) * scale, (c - a) * scale, (c - b) * scale);
    let longest = ab
        .length_squared()
        .max(ac.length_squared())
        .max(bc.length_squared());
    ab.perp_dot(ac).abs() <= FLAT * longest
}

/// How near a triangle is to equilateral, in lengths along each axis: 1 for equilateral, 0 for
/// flat, below 0 for clockwise.
fn shape(a: Point2, b: Point2, c: Point2, scale: Vector2) -> f64 {
    let (ab, ac, bc) = ((b - a) * scale, (c - a) * scale, (c - b) * scale);
    let sides = ab.length_squared() + ac.length_squared() + bc.length_squared();
    match sides > 0. {
        true => 2. * 3f64.sqrt() * ab.perp_dot(ac) / sides,
        false => 0.,
    }
}

/// A corner that may be clipped, with the neighbours it had when its shape was found: it is out
/// of date once either changes.
#[derive(Clone, Copy, Debug)]
struct Ear {
    shape: f64,
    i: usize,
    prev: usize,
    next: usize,
}

impl PartialEq for Ear {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Ear {}

impl Ord for Ear {
    /// Better shapes first, then lower corners, so the order does not depend on the heap.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.shape
            .total_cmp(&other.shape)
            .then(other.i.cmp(&self.i))
            .then(other.prev.cmp(&self.prev))
            .then(other.next.cmp(&self.next))
    }
}

impl PartialOrd for Ear {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Triangles of `ring`, clipping the ear nearest equilateral first, so that long convex runs are
/// not left as a fan from one corner.
fn clip(points: &[Point2], ring: &[usize], scale: Vector2) -> Result<Vec<[usize; 3]>, EarError> {
    // Where the ring touches itself, its two sides are triangulated apart.
    if let Some((first, second)) = split_at_touch(points, ring) {
        let mut triangles = clip(points, &first, scale)?;
        triangles.extend(clip(points, &second, scale)?);
        return Ok(triangles);
    }
    let n = ring.len();
    let mut next = (0..n).map(|i| (i + 1) % n).collect::<Vec<_>>();
    let mut prev = (0..n).map(|i| (i + n - 1) % n).collect::<Vec<_>>();
    let at = |i: usize| points[ring[i]];
    let reflex =
        |prev: &[usize], next: &[usize], i: usize| orient(at(prev[i]), at(i), at(next[i])) <= 0.;
    let ear = |prev: &[usize], next: &[usize], i: usize| Ear {
        shape: shape(at(prev[i]), at(i), at(next[i]), scale),
        i,
        prev: prev[i],
        next: next[i],
    };
    let mut is_reflex = (0..n).map(|i| reflex(&prev, &next, i)).collect::<Vec<_>>();
    // Every corner that has been reflex; only these can lie inside an ear.
    let mut reflexes = (0..n).filter(|&i| is_reflex[i]).collect::<Vec<_>>();
    let mut alive = vec![true; n];
    let mut left = n;
    let mut triangles = Vec::with_capacity(n.saturating_sub(2));
    let mut ears = (0..n)
        .filter(|&i| !is_reflex[i])
        .map(|i| ear(&prev, &next, i))
        .collect::<BinaryHeap<_>>();
    // Ears that failed a test, tried again once the heap is empty: a clip elsewhere can clear them.
    let mut blocked = Vec::new();
    let mut clipped = true;
    // Flat ears are taken only after a whole round of the blocked ears finds no other.
    let mut allow_flat = false;
    while left > 3 {
        let Some(e) = ears.pop() else {
            if !clipped {
                if allow_flat {
                    return Err(EarError::Stuck(left));
                }
                allow_flat = true;
            }
            clipped = false;
            ears.extend(blocked.drain(..));
            if ears.is_empty() {
                return Err(EarError::Stuck(left));
            }
            continue;
        };
        let i = e.i;
        if !alive[i] || is_reflex[i] || prev[i] != e.prev || next[i] != e.next {
            continue;
        }
        let (a, c) = (prev[i], next[i]);
        let (pa, pb, pc) = (at(a), at(i), at(c));
        // A point at a corner is that corner, or the same vertex met again where the polygon
        // touches itself.
        let valid = (allow_flat || !is_flat(pa, pb, pc, scale))
            && !reflexes.iter().any(|&j| {
                let pj = at(j);
                alive[j]
                    && is_reflex[j]
                    && pj != pa
                    && pj != pb
                    && pj != pc
                    && in_triangle(pa, pb, pc, pj)
            });
        if !valid {
            blocked.push(e);
            continue;
        }
        triangles.push([ring[a], ring[i], ring[c]]);
        alive[i] = false;
        next[a] = c;
        prev[c] = a;
        left -= 1;
        clipped = true;
        allow_flat = false;
        for v in [a, c] {
            let was = is_reflex[v];
            is_reflex[v] = reflex(&prev, &next, v);
            match is_reflex[v] {
                true if !was => reflexes.push(v),
                true => {}
                false => ears.push(ear(&prev, &next, v)),
            }
        }
    }
    let i = (0..n).find(|&i| alive[i]).ok_or(EarError::Stuck(0))?;
    let (a, c) = (prev[i], next[i]);
    if orient(at(a), at(i), at(c)) <= 0. {
        return Err(EarError::Stuck(3));
    }
    triangles.push([ring[a], ring[i], ring[c]]);
    Ok(triangles)
}

/// The ring split in two where it passes through one place at two different points, if both
/// sides enclose some area; each part keeps one of the two points. Where a hole touches the
/// outline, the ring also passes one place twice, but the hole's side encloses none.
fn split_at_touch(points: &[Point2], ring: &[usize]) -> Option<(Vec<usize>, Vec<usize>)> {
    let mut seen: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for (j, &v) in ring.iter().enumerate() {
        let p = points[v];
        seen.entry((p.x.to_bits(), p.y.to_bits()))
            .or_default()
            .push(j);
    }
    let area = |part: &[usize]| {
        let o = points[part[0]];
        (0..part.len())
            .map(|k| {
                let (p, q) = (points[part[k]] - o, points[part[(k + 1) % part.len()]] - o);
                p.x * q.y - q.x * p.y
            })
            .sum::<f64>()
    };
    let mut places = seen
        .into_values()
        .filter(|places| places.len() > 1)
        .collect::<Vec<_>>();
    places.sort();
    places.into_iter().find_map(|places| {
        places.iter().enumerate().find_map(|(a, &i)| {
            places[a + 1..].iter().find_map(|&j| {
                if ring[i] == ring[j] {
                    return None;
                }
                let first = ring[i..j].to_vec();
                let second = ring[j..]
                    .iter()
                    .chain(&ring[..i])
                    .copied()
                    .collect::<Vec<_>>();
                let fine = first.len() >= 3
                    && second.len() >= 3
                    && area(&first) > 0.
                    && area(&second) > 0.;
                fine.then_some((first, second))
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(points: &[Point2], tris: &[[usize; 3]]) -> f64 {
        tris.iter()
            .map(|t| orient(points[t[0]], points[t[1]], points[t[2]]) / 2.)
            .sum()
    }

    #[test]
    fn a_square_with_a_square_hole() {
        let points = [
            (0., 0.),
            (4., 0.),
            (4., 4.),
            (0., 4.),
            (1., 1.),
            (1., 3.),
            (3., 3.),
            (3., 1.),
        ]
        .map(|(x, y)| Point2::new(x, y));
        let (tris, _) = triangulate(
            &points,
            &[0, 1, 2, 3],
            &[vec![4, 5, 6, 7]],
            Vector2::new(1., 1.),
        )
        .expect("it triangulates");
        assert_eq!(tris.len(), 8);
        assert_eq!(area(&points, &tris), 12.);
        assert!(
            tris.iter()
                .all(|t| orient(points[t[0]], points[t[1]], points[t[2]]) > 0.)
        );
    }

    #[test]
    fn a_ring_touching_itself() {
        // Two squares meeting at their corner (2, 2), walked as one ring.
        let points = [
            (0., 0.),
            (2., 0.),
            (2., 2.),
            (4., 2.),
            (4., 4.),
            (2., 4.),
            (2., 2.),
            (0., 2.),
        ]
        .map(|(x, y)| Point2::new(x, y));
        let ring = (0..points.len()).collect::<Vec<_>>();
        let (tris, _) =
            triangulate(&points, &ring, &[], Vector2::new(1., 1.)).expect("it triangulates");
        assert_eq!(tris.len(), 4);
        assert_eq!(area(&points, &tris), 8.);
    }

    #[test]
    fn collinear_points_along_a_side_are_kept() {
        let points = [(0., 0.), (1., 0.), (2., 0.), (3., 0.), (3., 1.), (0., 1.)]
            .map(|(x, y)| Point2::new(x, y));
        let (tris, _) = triangulate(&points, &[0, 1, 2, 3, 4, 5], &[], Vector2::new(1., 1.))
            .expect("it triangulates");
        assert_eq!(tris.len(), 4);
        assert_eq!(area(&points, &tris), 3.);
    }

    #[test]
    fn a_comb_triangulates() {
        // Teeth pointing up from a base: many reflex corners.
        let mut points = vec![Point2::new(0., 0.), Point2::new(10., 0.)];
        for i in (0..5).rev() {
            let x = i as f64 * 2.;
            points.extend([
                Point2::new(x + 2., 5.),
                Point2::new(x + 1.5, 5.),
                Point2::new(x + 1.5, 1.),
                Point2::new(x + 0.5, 1.),
                Point2::new(x + 0.5, 5.),
                Point2::new(x, 5.),
            ]);
        }
        points.dedup();
        let outer = (0..points.len()).collect::<Vec<_>>();
        let (tris, _) =
            triangulate(&points, &outer, &[], Vector2::new(1., 1.)).expect("it triangulates");
        assert_eq!(tris.len(), points.len() - 2);
        assert_eq!(area(&points, &tris), 30.);
    }

    #[test]
    fn a_long_convex_run_is_not_clipped_as_a_fan() {
        // Points along y = x², closed by the chord back to the start.
        let points = (0..=32)
            .map(|i| Point2::new(i as f64, (i * i) as f64))
            .collect::<Vec<_>>();
        let ring = (0..points.len()).collect::<Vec<_>>();
        let (tris, _) =
            triangulate(&points, &ring, &[], Vector2::new(1., 1.)).expect("it triangulates");
        assert_eq!(tris.len(), points.len() - 2);
        assert!(
            tris.iter()
                .all(|t| orient(points[t[0]], points[t[1]], points[t[2]]) > 0.)
        );
        // Under the chord, 32 · 1024 / 2, less under the points, the sum of (i² + (i + 1)²) / 2.
        assert_eq!(area(&points, &tris), 16384. - 10928.);
        let most = (0..points.len())
            .map(|v| tris.iter().filter(|t| t.contains(&v)).count())
            .max();
        assert_eq!(most, Some(11));
    }
}
