/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;

use golf_spaces::Point2;
use golf_spaces::Vector2;

use crate::mesh::domain::Domain;
use crate::mesh::domain::Offset;
use crate::mesh::domain::STEPS;
use crate::mesh::domain::add;
use crate::mesh::domain::neg;
use crate::mesh::domain::sub;
use crate::mesh::earcut::EarError;
use crate::mesh::earcut::triangulate;
use crate::mesh::predicates::orient;
use crate::mesh::predicates::segments_meet;
use crate::mesh::tri_mesh::AssembleError;
use crate::mesh::tri_mesh::InvalidMesh;
use crate::mesh::tri_mesh::LiftedTriangle;
use crate::mesh::tri_mesh::TriMesh;
use crate::mesh::tri_mesh::assemble;

/// A closed loop of the region's boundary, with the region on its left.
#[derive(Clone, Debug)]
pub struct Boundary<V, E> {
    /// Parameters, unwrapped so that each point is the nearest copy of itself to the one before.
    pub points: Vec<(Point2, V)>,
    /// Segment `i` runs from point `i` to point `i + 1`; the last back to the first.
    pub segments: Vec<E>,
}

/// A place on a [`Boundary`]: the loop, and the segment or point in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    /// The index of the loop among the boundaries given.
    pub boundary: usize,
    /// The index of the segment or point in the loop.
    pub index: usize,
}

/// Why a region could not be triangulated.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum StartError {
    /// The boundary with this index has fewer than three distinct points, or not one segment per
    /// point.
    #[error("boundary {0} has fewer than three points, or not one segment per point")]
    TooFewPoints(usize),
    /// The boundary with this index winds round a period more than once, or round both periods.
    #[error("boundary {0} winds round more than once, or round both periods")]
    Winding(usize),
    /// This many boundaries wind round a period, where a region needs none, or two going opposite
    /// ways.
    #[error("{0} boundaries wind round; only none or two going opposite ways bound a region")]
    Windings(usize),
    /// Every pair of segments that meet, by their places in the boundaries as given; never empty.
    #[error("segments meet, in pairs: {0:?}")]
    Crossings(Vec<(Place, Place)>),
    /// No boundary encloses the region, or on a domain periodic both ways, no line of either
    /// parameter is clear of the holes.
    #[error("no boundary encloses the region")]
    NoOuter,
    /// The hole with this index is inside no outline.
    #[error("hole {0} is inside no outline")]
    Unplaced(usize),
    /// The two boundaries that wind round a period cannot be joined by a segment that crosses no
    /// boundary.
    #[error("the two boundaries that wind round cannot be joined by a segment crossing nothing")]
    NoBridge,
    /// No boundaries were given, and the domain is not periodic in both parameters.
    #[error("a region with no boundary needs both periods")]
    Empty,
    /// Ear clipping could not triangulate a polygon of the region.
    #[error(transparent)]
    Ear(#[from] EarError),
    /// The triangles of a polygon cover an area other than the polygon's, beyond rounding: they
    /// overlap or leave a gap.
    #[error("the triangles cover an area of {found}, where the region's is {expected}")]
    Overlap {
        /// The area the triangles cover, in the domain's parameters.
        found: f64,
        /// The area of the polygon.
        expected: f64,
    },
    /// The triangles could not be joined into one mesh.
    #[error(transparent)]
    Assemble(#[from] AssembleError),
    /// The joined mesh broke one of its invariants.
    #[error(transparent)]
    Invalid(#[from] InvalidMesh),
}

/// A boundary in steps: each point's vertex and its place unwrapped along the loop.
struct Lifted {
    vertices: Vec<u32>,
    points: Vec<Point2>,
    /// Whole periods from the first point round the loop back to it.
    winding: Offset,
}

impl Lifted {
    /// Point `r` along the loop, past the end continuing round it again.
    fn at(&self, domain: &Domain, r: usize) -> Point2 {
        let n = self.points.len();
        let turns = (r / n) as i64;
        self.points[r % n] + domain.shift([self.winding[0] * turns, self.winding[1] * turns])
    }

    fn signed_area(&self) -> f64 {
        shoelace(&self.points)
    }

    /// A point to place the loop by: the middle of its first segment, which is not where it
    /// touches another loop at a vertex.
    fn inside_point(&self) -> Point2 {
        (self.points[0] + self.points[1 % self.points.len()]) / 2.
    }

    fn contains(&self, p: Point2) -> bool {
        let n = self.points.len();
        (0..n)
            .map(|i| {
                let (a, b) = (self.points[i], self.points[(i + 1) % n]);
                match (a.y <= p.y, b.y > p.y) {
                    (true, true) if orient(a, b, p) > 0. => 1,
                    (false, false) if orient(a, b, p) < 0. => -1,
                    _ => 0,
                }
            })
            .sum::<i32>()
            != 0
    }
}

/// A loop split where it passes through one place twice (in any periods) into loops that do not.
/// The segments that close each part are keyed in `constraints` by their new ends.
fn split_pinches<E>(
    domain: &Domain,
    l: Lifted,
    constraints: &mut HashMap<(u32, u32, Offset), E>,
) -> Vec<Lifted> {
    let n = l.points.len();
    let cells = l.points.iter().map(|&p| domain.wrap(p)).collect::<Vec<_>>();
    // A loop that does not wind round, visiting one place a period apart, already bounds one
    // region when unwrapped; split, it would make two loops winding round opposite ways.
    // Adding zero makes -0 and 0 one key.
    let key = |p: Point2| ((p.x + 0.).to_bits(), (p.y + 0.).to_bits());
    let mut at: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for (i, (cell, _)) in cells.iter().enumerate() {
        at.entry(key(*cell)).or_default().push(i);
    }
    let repeat = (0..n).find_map(|i| {
        at[&key(cells[i].0)]
            .iter()
            .copied()
            .find(|&j| j > i && (l.winding != [0, 0] || cells[j].1 == cells[i].1))
            .map(|j| (i, j))
    });
    let Some((i, j)) = repeat else {
        return vec![l];
    };
    // The segment into the second visit now closes the first part at the first visit, and the
    // segment into the first visit closes the second part at the second. Both visits are at one
    // place in the first period, so the segments' whole periods do not change.
    let mut rekey = |from: usize, old_to: usize, new_to: usize, wrapped: Offset| {
        let k = sub(add(cells[old_to].1, wrapped), cells[from].1);
        if let Some(data) = constraints.remove(&(l.vertices[from], l.vertices[old_to], k)) {
            constraints.insert((l.vertices[from], l.vertices[new_to], k), data);
        }
    };
    rekey(j - 1, j, i, [0, 0]);
    let before_i = (i + n - 1) % n;
    rekey(before_i, i, j, if i == 0 { l.winding } else { [0, 0] });
    let winding_first = sub(cells[j].1, cells[i].1);
    let shift = domain.shift(l.winding);
    let first = Lifted {
        vertices: l.vertices[i..j].to_vec(),
        points: l.points[i..j].to_vec(),
        winding: winding_first,
    };
    let second = Lifted {
        vertices: l.vertices[j..]
            .iter()
            .chain(&l.vertices[..i])
            .copied()
            .collect(),
        points: l.points[j..]
            .iter()
            .copied()
            .chain(l.points[..i].iter().map(|&p| p + shift))
            .collect(),
        winding: sub(l.winding, winding_first),
    };
    [first, second]
        .into_iter()
        .filter(|part| part.points.len() >= 3)
        .flat_map(|part| split_pinches(domain, part, constraints))
        .collect()
}

/// The boundary without a point at the same place, in steps, as the point before it, and without
/// the segment between them; and, for each segment kept, its index in `boundary`.
fn without_repeats<V, E>(
    domain: &Domain,
    boundary: Boundary<V, E>,
) -> (Boundary<V, E>, Vec<usize>) {
    let n = boundary.points.len();
    let steps = boundary
        .points
        .iter()
        .map(|(p, _)| domain.steps_of(*p))
        .collect::<Vec<_>>();
    let repeat = |i: usize| n > 1 && steps[i] == steps[(i + n - 1) % n];
    if !(0..n).any(repeat) {
        let all = (0..boundary.segments.len()).collect();
        return (boundary, all);
    }
    // Point `i` and segment `i - 1`, which ends at it, go together.
    let (mut points, mut segments) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let mut kept = boundary
        .points
        .into_iter()
        .zip(boundary.segments)
        .enumerate()
        .map(|(i, (point, segment))| (repeat(i), point, segment))
        .collect::<Vec<_>>();
    // Keep at least one point of a boundary that is all one place.
    if kept.iter().all(|(r, ..)| *r) {
        kept[0].0 = false;
    }
    let count = kept.len();
    for i in 0..count {
        let (repeat, ..) = kept[i];
        if repeat {
            continue;
        }
        // The segment out of a kept point is the one out of the last point at its place.
        let last = (1..count)
            .map(|k| (i + k) % count)
            .take_while(|&j| kept[j].0)
            .last()
            .unwrap_or(i);
        points.push(i);
        segments.push(last);
    }
    let mut taken = kept
        .into_iter()
        .map(|(_, point, segment)| (Some(point), Some(segment)))
        .collect::<Vec<_>>();
    let boundary = Boundary {
        points: points.iter().filter_map(|&i| taken[i].0.take()).collect(),
        segments: segments.iter().filter_map(|&j| taken[j].1.take()).collect(),
    };
    (boundary, segments)
}

/// The signed area of a closed polygon, taken about its first point so that large coordinates do
/// not cancel.
fn shoelace(points: &[Point2]) -> f64 {
    let Some(&o) = points.first() else {
        return 0.;
    };
    let n = points.len();
    shoelace_about(o, (0..n).map(|i| (points[i], points[(i + 1) % n])))
}

/// The signed area swept about `o` by the sides `(p, q)`, of the points less `o` as rounded. Each
/// product is kept exactly and the sum compensated, so the result is near that area even where
/// the sides are far from `o` against the area, as along a sliver.
fn shoelace_about(o: Point2, sides: impl Iterator<Item = (Point2, Point2)>) -> f64 {
    let (sum, carry) = sides
        .flat_map(|(p, q)| {
            let (p, q) = (p - o, q - o);
            let (a, b) = (p.x * q.y, -(q.x * p.y));
            [a, p.x.mul_add(q.y, -a), b, (-q.x).mul_add(p.y, -b)]
        })
        .fold((0., 0.), |(sum, carry): (f64, f64), x| {
            let t = sum + x;
            let lost = match sum.abs() >= x.abs() {
                true => (sum - t) + x,
                false => (x - t) + sum,
            };
            (t, carry + lost)
        });
    (sum + carry) / 2.
}

/// A polygon to ear-clip, in steps: each point names its vertex and where it is.
#[derive(Default)]
struct Polygon {
    points: Vec<Point2>,
    vertices: Vec<u32>,
    outer: Vec<usize>,
    holes: Vec<Vec<usize>>,
}

impl Polygon {
    /// One outline, with no holes yet.
    fn outline(l: &Lifted) -> Self {
        let mut polygon = Polygon::default();
        polygon.outer = (0..l.points.len())
            .map(|i| polygon.push(l.vertices[i], l.points[i]))
            .collect();
        polygon
    }

    /// The signed area of the outline less the holes, about the outline's first point.
    fn area(&self) -> f64 {
        let Some(&first) = self.outer.first() else {
            return 0.;
        };
        let sides = std::iter::once(&self.outer)
            .chain(&self.holes)
            .flat_map(|ring| {
                let n = ring.len();
                (0..n).map(move |i| (self.points[ring[i]], self.points[ring[(i + 1) % n]]))
            });
        shoelace_about(self.points[first], sides)
    }

    fn push(&mut self, vertex: u32, at: Point2) -> usize {
        self.points.push(at);
        self.vertices.push(vertex);
        self.points.len() - 1
    }

    fn add_hole(&mut self, domain: &Domain, hole: &Lifted, shift: Offset) {
        let ids = (0..hole.points.len())
            .map(|i| self.push(hole.vertices[i], hole.points[i] + domain.shift(shift)))
            .collect();
        self.holes.push(ids);
    }
}

impl<V: Default, E: Default> TriMesh<V, E> {
    /// The triangulation of the region `boundaries` enclose, before any refinement. Its vertices
    /// are the boundaries' points, and the boundaries' segments are its constraints.
    ///
    /// A region of a periodic domain may be bounded by loops that do not wind round, or by two
    /// that wind round one period in opposite directions (a band), with holes. On a domain
    /// periodic in both parameters, a region with no boundary is the whole domain.
    pub fn from_boundaries(
        domain: Domain,
        boundaries: Vec<Boundary<V, E>>,
    ) -> Result<Self, StartError> {
        let mut vertices = Vec::new();
        let mut constraints = HashMap::new();
        let mut lifted = Vec::with_capacity(boundaries.len());
        let mut kept = Vec::with_capacity(boundaries.len());
        for (b, boundary) in boundaries.into_iter().enumerate() {
            let (boundary, segments) = without_repeats(&domain, boundary);
            kept.push(segments);
            let n = boundary.points.len();
            if n < 3 || boundary.segments.len() != n {
                return Err(StartError::TooFewPoints(b));
            }
            let steps = boundary
                .points
                .iter()
                .map(|(p, _)| domain.steps_of(*p))
                .collect::<Vec<_>>();
            // The closing segment runs from the last point to the copy of the first nearest it.
            let winding = domain.nearest_offset(steps[n - 1] - steps[0]);
            if winding.iter().filter(|&&w| w != 0).count() > 1
                || winding.iter().any(|w| w.abs() > 1)
            {
                return Err(StartError::Winding(b));
            }
            let first = vertices.len() as u32;
            let ids = (first..first + n as u32).collect::<Vec<_>>();
            let lifts = steps.iter().map(|&q| domain.wrap(q)).collect::<Vec<_>>();
            for ((cell, _), (_, data)) in lifts.iter().zip(boundary.points) {
                vertices.push((*cell, data));
            }
            for (i, data) in boundary.segments.into_iter().enumerate() {
                let j = (i + 1) % n;
                let k_end = match j {
                    0 => add(lifts[0].1, winding),
                    _ => lifts[j].1,
                };
                constraints.insert((ids[i], ids[j], sub(k_end, lifts[i].1)), data);
            }
            lifted.push(Lifted {
                vertices: ids,
                points: steps,
                winding,
            });
        }
        check_crossings(&domain, &lifted, &kept)?;
        let lifted = lifted
            .into_iter()
            .flat_map(|l| split_pinches(&domain, l, &mut constraints))
            .collect::<Vec<_>>();

        let winding = (0..lifted.len())
            .filter(|&b| lifted[b].winding != [0, 0])
            .collect::<Vec<_>>();
        let doubly_periodic = domain.period(0).is_some() && domain.period(1).is_some();
        let holes_only = lifted.iter().all(|l| l.signed_area() < 0.);
        let (polygons, mut euler) = match winding.as_slice() {
            [] if lifted.is_empty() => {
                return match doubly_periodic {
                    true => torus(domain, vertices),
                    false => Err(StartError::Empty),
                };
            }
            [] if doubly_periodic && holes_only => {
                torus_with_holes(&domain, &lifted, &mut vertices)?
            }
            [] => discs(&domain, &lifted)?,
            &[a, b] if lifted[a].winding == neg(lifted[b].winding) => band(&domain, &lifted, a, b)?,
            other => return Err(StartError::Windings(other.len())),
        };

        let mut triangles: Vec<LiftedTriangle> = Vec::new();
        for polygon in &polygons {
            let (tris, touches) = triangulate(
                &polygon.points,
                &polygon.outer,
                &polygon.holes,
                domain.step_scale(),
            )?;
            // Where a hole touches the polygon, each side of the touch is its own vertex: the
            // polygon's vertex there takes the hole's side out, and the hole's the polygon's. The
            // region is then no longer round the hole.
            euler += touches.len() as i64;
            for touch in touches {
                let vertex = |i: usize| polygon.vertices[i];
                let offset = |from: usize, to: usize| {
                    sub(
                        domain.wrap(polygon.points[to]).1,
                        domain.wrap(polygon.points[from]).1,
                    )
                };
                let hole_out = (
                    vertex(touch.hole),
                    vertex(touch.hole_next),
                    offset(touch.hole, touch.hole_next),
                );
                let ring_out = (
                    vertex(touch.ring),
                    vertex(touch.ring_next),
                    offset(touch.ring, touch.ring_next),
                );
                let (hole_data, ring_data) =
                    (constraints.remove(&hole_out), constraints.remove(&ring_out));
                if let Some(data) = hole_data {
                    constraints.insert((vertex(touch.ring), hole_out.1, hole_out.2), data);
                }
                if let Some(data) = ring_data {
                    constraints.insert((vertex(touch.hole), ring_out.1, ring_out.2), data);
                }
            }
            // Of the points less the first point, as rounded, as the region's area is: the exact
            // orientation test gives the sign exactly but its size only roughly. Each triangle's
            // rounding is a small part of its own terms, which `scale` sums.
            let o = polygon.points[polygon.outer[0]];
            let (found, scale) = tris.iter().fold((0., 0.), |(sum, scale), t| {
                let [a, b, c] = t.map(|i| polygon.points[i] - o);
                let (x, y) = ((b - a).x * (c - a).y, (c - a).x * (b - a).y);
                (sum + (x - y) / 2., scale + x.abs() + y.abs())
            });
            let expected = polygon.area();
            if (found - expected).abs() > 1e-9 * f64::max(scale, expected.abs()) {
                return Err(StartError::Overlap { found, expected });
            }
            triangles.extend(tris.iter().map(|t| {
                t.map(|i| {
                    let v = polygon.vertices[i];
                    let cell = vertices[v as usize].0;
                    (v, domain.nearest_offset(polygon.points[i] - cell))
                })
            }));
        }
        let mesh = assemble(domain, vertices, &triangles, constraints, euler)?;
        mesh.validate()?;
        Ok(mesh)
    }
}

/// One polygon for a domain periodic both ways bounded only by holes: one period of each
/// parameter, from a corner clear of every hole. Its four corners are one new vertex, and its
/// opposite sides are joined back together when the triangles are assembled.
fn torus_with_holes<V: Default>(
    domain: &Domain,
    lifted: &[Lifted],
    vertices: &mut Vec<(Point2, V)>,
) -> Result<(Vec<Polygon>, i64), StartError> {
    let corner = Point2::new(
        clear_of(lifted, 0).ok_or(StartError::NoOuter)?,
        clear_of(lifted, 1).ok_or(StartError::NoOuter)?,
    );
    let (cell, _) = domain.wrap(corner);
    let v = vertices.len() as u32;
    vertices.push((cell, V::default()));
    let mut polygon = Polygon::default();
    for (i, j) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
        polygon.outer.push(polygon.points.len());
        polygon.push(v, corner + domain.shift([i, j]));
    }
    let outline = Lifted {
        vertices: Vec::new(),
        points: polygon.outer.iter().map(|&s| polygon.points[s]).collect(),
        winding: [0, 0],
    };
    for (h, hole) in lifted.iter().enumerate() {
        let shift =
            placement(domain, &outline, hole.inside_point()).ok_or(StartError::Unplaced(h))?;
        polygon.add_hole(domain, hole, shift);
    }
    Ok((vec![polygon], -(lifted.len() as i64)))
}

/// A place along periodic `axis`, in steps, in the middle of the widest gap no loop covers.
fn clear_of(lifted: &[Lifted], axis: usize) -> Option<f64> {
    let mut spans = lifted
        .iter()
        .map(|l| {
            let (lo, hi) = l
                .points
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                    (lo.min(p[axis]), hi.max(p[axis]))
                });
            let start = lo.rem_euclid(STEPS);
            (start, start + (hi - lo))
        })
        .collect::<Vec<_>>();
    if spans.is_empty() {
        return Some(0.);
    }
    if spans.iter().any(|(lo, hi)| hi - lo >= STEPS) {
        return None;
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Walk round one period from each span's end to the next span's start.
    let mut best: Option<(f64, f64)> = None;
    let mut reach = spans[0].1;
    let n = spans.len();
    for k in 1..=n {
        let next = match k < n {
            true => spans[k].0,
            false => spans[0].0 + STEPS,
        };
        if next > reach && best.is_none_or(|(width, _)| next - reach > width) {
            best = Some((next - reach, ((reach + next) / 2.).round()));
        }
        if k < n {
            reach = reach.max(spans[k].1);
        }
    }
    best.map(|(_, middle)| middle)
}

/// Polygons for loops that do not wind round: each outline with the holes inside it.
fn discs(domain: &Domain, lifted: &[Lifted]) -> Result<(Vec<Polygon>, i64), StartError> {
    let (outers, holes): (Vec<usize>, Vec<usize>) =
        (0..lifted.len()).partition(|&b| lifted[b].signed_area() > 0.);
    if outers.is_empty() {
        return Err(StartError::NoOuter);
    }
    let mut polygons = outers
        .iter()
        .map(|&o| Polygon::outline(&lifted[o]))
        .collect::<Vec<_>>();
    for &h in &holes {
        let (o, shift) = innermost(domain, lifted, &outers, lifted[h].inside_point())
            .ok_or(StartError::Unplaced(h))?;
        polygons[o].add_hole(domain, &lifted[h], shift);
    }
    Ok((polygons, outers.len() as i64 - holes.len() as i64))
}

/// Of the outlines `outlines` names, the slot of the smallest that has `p` inside it, and the
/// whole periods that move `p` there.
fn innermost(
    domain: &Domain,
    lifted: &[Lifted],
    outlines: &[usize],
    p: Point2,
) -> Option<(usize, Offset)> {
    outlines
        .iter()
        .enumerate()
        .filter_map(|(slot, &o)| {
            placement(domain, &lifted[o], p).map(|shift| (slot, shift, lifted[o].signed_area()))
        })
        .min_by(|x, y| x.2.total_cmp(&y.2))
        .map(|(slot, shift, _)| (slot, shift))
}

/// The whole periods that move `p` inside `outline`, if any do.
fn placement(domain: &Domain, outline: &Lifted, p: Point2) -> Option<Offset> {
    let (lo, hi) = outline.points.iter().fold(
        (
            Point2::new(f64::INFINITY, f64::INFINITY),
            Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
        ),
        |(lo, hi), q| (lo.min(*q), hi.max(*q)),
    );
    let range = |axis: usize| match domain.period(axis) {
        None => 0..=0,
        Some(_) => {
            let from = ((lo[axis] - p[axis]) / STEPS).floor() as i64;
            let to = ((hi[axis] - p[axis]) / STEPS).ceil() as i64;
            from..=to
        }
    };
    range(0)
        .flat_map(|i| range(1).map(move |j| [i, j]))
        .find(|&k| outline.contains(p + domain.shift(k)))
}

/// One polygon for the band between boundaries `a` and `b`, which wind round in opposite
/// directions: one period of each, joined by a segment and that segment a period on. Each other
/// outline is a region of its own, with the holes inside it.
fn band(
    domain: &Domain,
    lifted: &[Lifted],
    a: usize,
    b: usize,
) -> Result<(Vec<Polygon>, i64), StartError> {
    let (la, lb) = (&lifted[a], &lifted[b]);
    let (islands, holes): (Vec<usize>, Vec<usize>) = (0..lifted.len())
        .filter(|&i| i != a && i != b)
        .partition(|&i| lifted[i].signed_area() > 0.);
    let mut polygons = islands
        .iter()
        .map(|&o| Polygon::outline(&lifted[o]))
        .collect::<Vec<_>>();
    let mut band_holes = Vec::with_capacity(holes.len());
    for &h in &holes {
        let island = innermost(domain, lifted, &islands, lifted[h].inside_point());
        match island {
            Some((slot, shift)) => polygons[slot].add_hole(domain, &lifted[h], shift),
            None => band_holes.push(h),
        }
    }
    let euler = islands.len() as i64 - holes.len() as i64;
    let both_periodic = domain.period(0).is_some() && domain.period(1).is_some();
    // On a domain periodic both ways, the copies a period either side across the band are tried
    // too.
    let pairs = Pairs {
        spare: la.winding.iter().position(|&w| w == 0).unwrap_or(1),
        across: if both_periodic { &[-1, 0, 1] } else { &[0] },
    };
    for (_, i, j, k) in pairs.nearest(domain, la, lb) {
        let start = la.points[i];
        let end = lb.points[j] + domain.shift(k);
        if crosses_anything(domain, lifted, start, end, (a, i), (b, j)) {
            continue;
        }
        let bridge = Bridge {
            start: i,
            crossings: Vec::new(),
            end: j,
            shift: k,
        };
        if let Some(polygon) = bridge.polygon(domain, lifted, a, b, &band_holes)? {
            polygons.push(polygon);
            return Ok((polygons, euler));
        }
    }
    // Every straight segment from `a` to `b` crosses a hole: join them through holes instead.
    let bridge =
        through_holes(domain, lifted, a, b, &band_holes, &pairs).ok_or(StartError::NoBridge)?;
    let polygon = bridge
        .polygon(domain, lifted, a, b, &band_holes)?
        .ok_or(StartError::NoBridge)?;
    polygons.push(polygon);
    Ok((polygons, euler))
}

/// Which copies of a point to try when joining two loops.
struct Pairs {
    /// The axis the band does not wind round.
    spare: usize,
    /// Whole periods along `spare` past the nearest copy.
    across: &'static [i64],
}

impl Pairs {
    /// For each point `i` of `from`, the nearest copy of a point `j` of `to` for each of `across`,
    /// as the squared length in the domain's scale, `i`, `j` and the copy's periods; shortest
    /// first.
    fn nearest(
        &self,
        domain: &Domain,
        from: &Lifted,
        to: &Lifted,
    ) -> Vec<(f64, usize, usize, Offset)> {
        let scale = domain.step_scale();
        let mut candidates = from
            .points
            .iter()
            .enumerate()
            .flat_map(|(i, &p)| {
                self.across.iter().filter_map(move |&e| {
                    to.points
                        .iter()
                        .enumerate()
                        .map(|(j, &q)| {
                            let mut k = domain.nearest_offset(p - q);
                            k[self.spare] += e;
                            let d = (q + domain.shift(k) - p) * scale;
                            (d.length_squared(), i, j, k)
                        })
                        .min_by(|x, y| x.0.total_cmp(&y.0))
                })
            })
            .collect::<Vec<_>>();
        candidates.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));
        candidates
    }

    /// As [`Pairs::nearest`], also with each point of `to` and the nearest point of `from` to it.
    fn both_ways(
        &self,
        domain: &Domain,
        from: &Lifted,
        to: &Lifted,
    ) -> Vec<(f64, usize, usize, Offset)> {
        let mut candidates = self.nearest(domain, from, to);
        candidates.extend(
            self.nearest(domain, to, from)
                .into_iter()
                .map(|(d, j, i, k)| (d, i, j, neg(k))),
        );
        candidates.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));
        candidates.dedup();
        candidates
    }
}

/// A path that cuts a band into one polygon: from point `start` of the boundary `a`, through
/// holes, to point `end` of the copy `shift` of the boundary `b`.
struct Bridge {
    start: usize,
    crossings: Vec<Crossing>,
    end: usize,
    shift: Offset,
}

/// A hole the path passes through, entering at one point of the copy `shift` of hole `hole` and
/// leaving at another, or touching the hole where both are one point.
struct Crossing {
    hole: usize,
    shift: Offset,
    enter: usize,
    leave: usize,
}

impl Bridge {
    /// The polygon of the band cut along the path and along its copy a period on, with the band's
    /// holes the path does not pass through inside it. `None` when the cut does not make a
    /// polygon going anticlockwise, or the path meets itself or its copies.
    fn polygon(
        &self,
        domain: &Domain,
        lifted: &[Lifted],
        a: usize,
        b: usize,
        band_holes: &[usize],
    ) -> Result<Option<Polygon>, StartError> {
        let (la, lb) = (&lifted[a], &lifted[b]);
        let on = la.winding;
        if self.crosses_itself(domain, lifted, a, b) {
            return Ok(None);
        }
        let mut polygon = Polygon::default();
        // Points `from` to `to` of `l` in its direction, in the copy `shift`.
        let mut walk = |l: &Lifted, from: usize, to: usize, shift: Offset| {
            let n = l.points.len();
            let to = if to < from { to + n } else { to };
            for r in from..=to {
                polygon.outer.push(polygon.points.len());
                polygon.push(l.vertices[r % n], l.at(domain, r) + domain.shift(shift));
            }
        };
        let na = la.points.len();
        walk(la, self.start, self.start + na, [0, 0]);
        // A period on, the path runs from `a` to `b` along one side of each hole it passes
        // through; coming back, it runs along the other side.
        for c in &self.crossings {
            walk(&lifted[c.hole], c.enter, c.leave, add(c.shift, on));
        }
        // `b` continues from the copy of its point `end` next to the path a period on.
        walk(
            lb,
            self.end,
            self.end + lb.points.len(),
            add(self.shift, on),
        );
        for c in self.crossings.iter().rev() {
            walk(&lifted[c.hole], c.leave, c.enter, c.shift);
        }
        let as_lifted = Lifted {
            vertices: Vec::new(),
            points: polygon.outer.iter().map(|&s| polygon.points[s]).collect(),
            winding: [0, 0],
        };
        if as_lifted.signed_area() <= 0. {
            return Ok(None);
        }
        // A hole the path only touches stays a hole, touching the polygon at that point.
        let cut = self
            .crossings
            .iter()
            .filter(|c| c.enter != c.leave)
            .map(|c| c.hole)
            .collect::<HashSet<_>>();
        let placed = band_holes
            .iter()
            .filter(|h| !cut.contains(h))
            .map(|&h| {
                placement(domain, &as_lifted, lifted[h].inside_point())
                    .map(|shift| (h, shift))
                    .ok_or(StartError::Unplaced(h))
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (h, shift) in placed {
            polygon.add_hole(domain, &lifted[h], shift);
        }
        Ok(Some(polygon))
    }

    /// Whether the path's segments meet each other, or their copies a period either side round
    /// the band, other than where one segment ends and the next starts at a hole it touches.
    fn crosses_itself(&self, domain: &Domain, lifted: &[Lifted], a: usize, b: usize) -> bool {
        let point = |l: usize, i: usize, shift: Offset| lifted[l].points[i] + domain.shift(shift);
        let mut from = point(a, self.start, [0, 0]);
        let mut segments = Vec::with_capacity(self.crossings.len() + 1);
        for c in &self.crossings {
            segments.push((from, point(c.hole, c.enter, c.shift)));
            from = point(c.hole, c.leave, c.shift);
        }
        segments.push((from, point(b, self.end, self.shift)));
        let round = domain.shift(lifted[a].winding);
        let n = segments.len();
        (0..n).any(|s| {
            (s..n).any(|t| {
                [-1., 0., 1.].iter().any(|&e| {
                    if s == t && e == 0. {
                        return false;
                    }
                    let (p, q) = segments[s];
                    let (u, v) = (segments[t].0 + round * e, segments[t].1 + round * e);
                    match (q == u, p == v) {
                        (true, _) => orient(p, q, v) == 0. && (v - q).dot(p - q) > 0.,
                        (_, true) => orient(u, v, q) == 0. && (q - p).dot(u - p) > 0.,
                        _ => segments_meet(p, q, u, v),
                    }
                })
            })
        })
    }
}

/// The shortest path, by the length of its segments, from boundary `a` to boundary `b` through
/// the holes `holes`, each of its segments joining two loops and crossing nothing.
fn through_holes(
    domain: &Domain,
    lifted: &[Lifted],
    a: usize,
    b: usize,
    holes: &[usize],
    pairs: &Pairs,
) -> Option<Bridge> {
    /// How a loop is reached: the path's length to it, the loop before and the point it leaves
    /// from, the point reached, and the copy of the loop reached.
    #[derive(Clone, Copy)]
    struct Reach {
        length: f64,
        prev: usize,
        leave: usize,
        enter: usize,
        shift: Offset,
    }
    let mut reach: Vec<Option<Reach>> = vec![None; lifted.len()];
    let mut done = vec![false; lifted.len()];
    reach[a] = Some(Reach {
        length: 0.,
        prev: a,
        leave: 0,
        enter: 0,
        shift: [0, 0],
    });
    loop {
        let (x, rx) = (0..lifted.len())
            .filter(|&x| !done[x])
            .filter_map(|x| reach[x].map(|r| (x, r)))
            .min_by(|p, q| p.1.length.total_cmp(&q.1.length))?;
        if x == b {
            break;
        }
        done[x] = true;
        for &y in holes.iter().chain([&b]) {
            if done[y] {
                continue;
            }
            let bound = reach[y].map_or(f64::INFINITY, |r| r.length);
            let found = pairs
                .both_ways(domain, &lifted[x], &lifted[y])
                .into_iter()
                .map(|(d, i, j, k)| (rx.length + d.sqrt(), i, j, add(rx.shift, k)))
                .take_while(|&(length, ..)| length < bound)
                .find(|&(_, i, j, k)| {
                    let start = lifted[x].points[i] + domain.shift(rx.shift);
                    let end = lifted[y].points[j] + domain.shift(k);
                    !crosses_anything(domain, lifted, start, end, (x, i), (y, j))
                });
            if let Some((length, leave, enter, shift)) = found {
                reach[y] = Some(Reach {
                    length,
                    prev: x,
                    leave,
                    enter,
                    shift,
                });
            }
        }
    }
    let rb = reach[b]?;
    let mut crossings = Vec::new();
    let (mut x, mut leave) = (rb.prev, rb.leave);
    while x != a {
        let r = reach[x]?;
        crossings.push(Crossing {
            hole: x,
            shift: r.shift,
            enter: r.enter,
            leave,
        });
        (x, leave) = (r.prev, r.leave);
    }
    crossings.reverse();
    Some(Bridge {
        start: leave,
        crossings,
        end: rb.enter,
        shift: rb.shift,
    })
}

/// Whether the segment from `start` to `end` meets any boundary segment, in any period, other than
/// at its own ends (point `ia` of one boundary and `ib` of another).
fn crosses_anything(
    domain: &Domain,
    lifted: &[Lifted],
    start: Point2,
    end: Point2,
    ia: (usize, usize),
    ib: (usize, usize),
) -> bool {
    let (lo, hi) = (start.min(end), start.max(end));
    lifted.iter().enumerate().any(|(b, l)| {
        let n = l.points.len();
        (0..n).any(|i| {
            let (p, q) = (l.at(domain, i), l.at(domain, i + 1));
            copies(domain, p, q, lo, hi).into_iter().any(|k| {
                let (p, q) = (p + domain.shift(k), q + domain.shift(k));
                let touches_end = |r: Point2, (bb, ii): (usize, usize)| {
                    b == bb && (ii == i || ii == (i + 1) % n) && (r == start || r == end)
                };
                if touches_end(p, ia)
                    || touches_end(q, ia)
                    || touches_end(p, ib)
                    || touches_end(q, ib)
                {
                    // Sharing an end is fine; running along the segment is not.
                    let shared = if p == start || p == end { p } else { q };
                    let other = if shared == p { q } else { p };
                    let (s, e) = if shared == start {
                        (start, end)
                    } else {
                        (end, start)
                    };
                    return orient(s, e, other) == 0. && (other - s).dot(e - s) > 0.;
                }
                segments_meet(start, end, p, q)
            })
        })
    })
}

/// The whole periods that move the segment from `p` to `q` to overlap the box from `lo` to `hi`.
fn copies(domain: &Domain, p: Point2, q: Point2, lo: Point2, hi: Point2) -> Vec<Offset> {
    let (slo, shi) = (p.min(q), p.max(q));
    let range = |axis: usize| match domain.period(axis) {
        None => 0..=0,
        Some(_) => {
            let from = ((lo[axis] - shi[axis]) / STEPS).floor() as i64;
            let to = ((hi[axis] - slo[axis]) / STEPS).ceil() as i64;
            from..=to
        }
    };
    range(0)
        .flat_map(|i| range(1).map(move |j| [i, j]))
        .filter(|&k| {
            let s = domain.shift(k);
            slo.x + s.x <= hi.x && shi.x + s.x >= lo.x && slo.y + s.y <= hi.y && shi.y + s.y >= lo.y
        })
        .collect()
}

/// Finds every pair of boundary segments that meet, in any periods, other than at an end they share.
/// Segment `i` of boundary `b` is named as segment `given[b][i]`.
fn check_crossings(
    domain: &Domain,
    lifted: &[Lifted],
    given: &[Vec<usize>],
) -> Result<(), StartError> {
    struct Segment {
        place: Place,
        p: Point2,
        q: Point2,
    }
    // Each segment moved to start in the first period, and its copies a period either side.
    let cell_hi = Point2::new(
        domain.period(0).map_or(f64::INFINITY, |_| STEPS),
        domain.period(1).map_or(f64::INFINITY, |_| STEPS),
    );
    let cell_lo = Point2::new(
        domain.period(0).map_or(f64::NEG_INFINITY, |_| 0.),
        domain.period(1).map_or(f64::NEG_INFINITY, |_| 0.),
    );
    let mut segments = Vec::new();
    for (b, (l, given)) in lifted.iter().zip(given).enumerate() {
        for (i, &index) in given.iter().enumerate() {
            let (p, q) = (l.at(domain, i), l.at(domain, i + 1));
            let (_, k) = domain.wrap(p);
            let back = domain.shift(k);
            let (p, q) = (p - back, q - back);
            for k in copies(domain, p, q, cell_lo, cell_hi) {
                let s = domain.shift(k);
                segments.push(Segment {
                    place: Place { boundary: b, index },
                    p: p + s,
                    q: q + s,
                });
            }
        }
    }
    segments.sort_by(|a, b| a.p.x.min(a.q.x).total_cmp(&b.p.x.min(b.q.x)));
    let mut active: Vec<usize> = Vec::new();
    let mut crossings = Vec::new();
    let mut found = HashSet::new();
    for s in 0..segments.len() {
        let seg = &segments[s];
        let lo = seg.p.x.min(seg.q.x);
        active.retain(|&t| segments[t].p.x.max(segments[t].q.x) >= lo);
        for &t in &active {
            let other = &segments[t];
            if other.place == seg.place {
                continue;
            }
            // Segments that only touch at an end they share are fine: neighbours along a loop,
            // and a loop that passes through one vertex twice.
            let shared = [seg.p, seg.q]
                .iter()
                .find(|p| **p == other.p || **p == other.q)
                .copied();
            let meets = match shared {
                Some(x) => {
                    let a = if seg.p == x { seg.q } else { seg.p };
                    let b = if other.p == x { other.q } else { other.p };
                    along_from(x, a, b, domain.step_scale())
                }
                _ => segments_meet(seg.p, seg.q, other.p, other.q),
            };
            if meets && found.insert((other.place, seg.place)) {
                crossings.push((other.place, seg.place));
            }
        }
        active.push(s);
    }
    match crossings.is_empty() {
        true => Ok(()),
        false => Err(StartError::Crossings(crossings)),
    }
}

/// The sine of the angle, in the face's parameters, under which two segments from one point run
/// along each other: far above the rounding of a periodic parameter to whole steps over a chord,
/// and far below any angle between two chords that a triangle between them could fill.
const ALONG: f64 = 1e-9;

/// Whether the segments from `x` to `a` and from `x` to `b`, in steps of `scale` along each axis,
/// leave `x` the same way, so that one runs along the other, to rounding: as the chords of two
/// circles touching inside each other at `x` do, where each is sampled at the same angles round its
/// centre.
fn along_from(x: Point2, a: Point2, b: Point2, scale: Vector2) -> bool {
    let (u, v) = ((a - x) * scale, (b - x) * scale);
    orient(x, a, b).abs() * scale.x * scale.y <= ALONG * u.length() * v.length() && u.dot(v) > 0.
}

/// The whole of a domain periodic in both parameters, as a four by four grid.
fn torus<V: Default, E: Default>(
    domain: Domain,
    mut vertices: Vec<(Point2, V)>,
) -> Result<TriMesh<V, E>, StartError> {
    const N: u32 = 4;
    let step = STEPS / N as f64;
    for j in 0..N {
        for i in 0..N {
            vertices.push((Point2::new(i as f64 * step, j as f64 * step), V::default()));
        }
    }
    let corner = |i: u32, j: u32| (j % N * N + i % N, [(i / N) as i64, (j / N) as i64]);
    let triangles = (0..N)
        .flat_map(|j| (0..N).map(move |i| (i, j)))
        .flat_map(|(i, j)| {
            [
                [corner(i, j), corner(i + 1, j), corner(i + 1, j + 1)],
                [corner(i, j), corner(i + 1, j + 1), corner(i, j + 1)],
            ]
        })
        .collect::<Vec<_>>();
    let mesh = assemble(domain, vertices, &triangles, HashMap::new(), 0)?;
    mesh.validate()?;
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::domain::Axis;

    fn boundary(points: &[(f64, f64)]) -> Boundary<(), ()> {
        Boundary {
            points: points
                .iter()
                .map(|&(x, y)| (Point2::new(x, y), ()))
                .collect(),
            segments: vec![(); points.len()],
        }
    }

    fn area(mesh: &TriMesh<(), ()>) -> f64 {
        mesh.triangle_ids()
            .map(|t| {
                let [a, b, c] = mesh.triangle_points(t);
                orient(a, b, c) / 2.
            })
            .sum()
    }

    fn cylinder() -> Domain {
        Domain::new([Axis::Periodic { period: 4. }, Axis::Open])
    }

    fn torus_domain() -> Domain {
        Domain::new([Axis::Periodic { period: 4. }, Axis::Periodic { period: 4. }])
    }

    /// Whether some triangle crosses the line where the first parameter wraps round.
    fn crosses_the_cut(mesh: &TriMesh<(), ()>) -> bool {
        mesh.triangle_ids()
            .any(|t| mesh.triangle_points(t).iter().any(|p| p.x < 0. || p.x > 4.))
    }

    #[test]
    fn a_wedge_far_narrower_than_its_distance_from_its_first_point_starts() {
        // Two arcs of radius 94 that meet at the first point and are 6e-7 apart at the other end.
        // The terms of the region's area about its first point are thousands of square
        // millimetres, and its triangles' a millionth of one: summed plainly, the area's rounding
        // is twice the check's allowance.
        let points = [
            (71.09556846875523, 62.13413525947719),
            (74.89712056582673, 57.49479915220991),
            (78.39644365316146, 52.62345685327535),
            (81.57941707086053, 47.53976546953029),
            (84.43319671051313, 42.264238990471824),
            (86.94626684444505, 36.81816550906504),
            (89.10848659461284, 31.22352131886608),
            (90.91113085362959, 25.502882234080463),
            (92.34692549279528, 19.679332490403002),
            (93.41007671505879, 13.776371594247385),
            (94.09629443446468, 7.81781949625276),
            (94.40280958774255, 1.8277204717162043),
            (94.40281000000002, 1.8277200000000007),
            (94.09629484200659, 7.817819081293379),
            (93.41007711069705, 13.776371235217004),
            (92.3469258694423, 19.679332185791733),
            (90.91113120435591, 25.50288198170668),
            (89.10848691270355, 31.22352111589132),
            (86.94626712345502, 36.818165352013345),
            (84.43319694432053, 42.264238875253405),
            (81.57941725371842, 47.53976539146944),
            (78.39644377974703, 52.623456807142304),
            (74.89712063128815, 57.494799132256745),
        ];
        let mesh =
            TriMesh::from_boundaries(Domain::plane(), vec![boundary(&points)]).expect("it starts");
        assert_eq!(mesh.triangle_count(), points.len() - 2);
    }

    #[test]
    fn a_square_with_a_hole() {
        let outer = boundary(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)]);
        let hole = boundary(&[(1., 1.), (1., 3.), (3., 3.), (3., 1.)]);
        let mesh = TriMesh::from_boundaries(Domain::plane(), vec![outer, hole]).expect("it starts");
        assert_eq!(mesh.triangle_count(), 8);
        assert_eq!(area(&mesh), 12.);
    }

    #[test]
    fn two_separate_squares() {
        let a = boundary(&[(0., 0.), (1., 0.), (1., 1.), (0., 1.)]);
        let b = boundary(&[(2., 0.), (3., 0.), (3., 1.), (2., 1.)]);
        let mesh = TriMesh::from_boundaries(Domain::plane(), vec![a, b]).expect("it starts");
        assert_eq!(mesh.triangle_count(), 4);
        assert_eq!(area(&mesh), 2.);
    }

    #[test]
    fn a_band_round_a_cylinder() {
        let bottom = boundary(&[(0.5, 0.), (1.5, 0.), (2.5, 0.)]);
        let top = boundary(&[(2.5, 1.), (1.5, 1.), (0.5, 1.)]);
        let mesh = TriMesh::from_boundaries(cylinder(), vec![bottom, top]).expect("it starts");
        assert_eq!((mesh.vertex_count(), mesh.triangle_count()), (6, 6));
        assert_eq!(area(&mesh), 4.);
        assert!(crosses_the_cut(&mesh));
    }

    #[test]
    fn a_band_whose_points_straight_across_are_hidden() {
        // Each tooth leans over the next point along, so only the tips can be reached from the top.
        let teeth = (0..4)
            .flat_map(|i| [(i as f64, 0.), (i as f64 + 1.25, 9.)])
            .collect::<Vec<_>>();
        let top = boundary(&[(3., 10.), (2., 10.), (1., 10.), (0., 10.)]);
        let mesh =
            TriMesh::from_boundaries(cylinder(), vec![top, boundary(&teeth)]).expect("it starts");
        assert_eq!(area(&mesh), 22.);
    }

    #[test]
    fn a_band_with_a_slot_up_to_its_top() {
        // The slot's two sides meet the top at one point, which the loop passes a period apart.
        let points = [
            (0., 2.),
            (1., 0.),
            (3., 0.),
            (4., 2.),
            (3., 2.),
            (2., 2.),
            (1., 2.),
        ];
        let mesh =
            TriMesh::from_boundaries(cylinder(), vec![boundary(&points)]).expect("it starts");
        assert_eq!(mesh.triangle_count(), 5);
        assert_eq!(area(&mesh), 6.);
    }

    #[test]
    fn a_point_given_twice_in_a_row_is_one_point() {
        let outline = boundary(&[(0., 0.), (4., 0.), (4., 0.), (4., 4.), (0., 4.)]);
        let mesh = TriMesh::from_boundaries(Domain::plane(), vec![outline]).expect("it starts");
        assert_eq!((mesh.vertex_count(), mesh.triangle_count()), (4, 2));
        assert_eq!(area(&mesh), 16.);
    }

    #[test]
    fn a_hole_inside_an_island_inside_a_hole() {
        let square = |lo: f64, hi: f64, outline: bool| {
            let points = [(lo, lo), (hi, lo), (hi, hi), (lo, hi)];
            match outline {
                true => boundary(&points),
                false => boundary(&[points[0], points[3], points[2], points[1]]),
            }
        };
        let loops = vec![
            square(0., 10., true),
            square(1., 9., false),
            square(2., 8., true),
            square(3., 7., false),
        ];
        let mesh = TriMesh::from_boundaries(Domain::plane(), loops).expect("it starts");
        assert_eq!(area(&mesh), 56.);
    }

    #[test]
    fn a_strip_round_a_cylinder_three_times() {
        // Between two helices a quarter apart, rising one per period, closed by short ends.
        let lower = (0..=12).map(|i| (i as f64, i as f64 / 4.));
        let upper = (0..=12).rev().map(|i| (i as f64, i as f64 / 4. + 0.25));
        let points = lower.chain(upper).collect::<Vec<_>>();
        let mesh =
            TriMesh::from_boundaries(cylinder(), vec![boundary(&points)]).expect("it starts");
        assert_eq!(mesh.triangle_count(), points.len() - 2);
        assert_eq!(area(&mesh), 3.);
        assert!(crosses_the_cut(&mesh));
    }

    #[test]
    fn a_whole_torus() {
        let mesh = TriMesh::<(), ()>::from_boundaries(torus_domain(), vec![]).expect("it starts");
        assert_eq!(
            (
                mesh.vertex_count(),
                mesh.edge_count(),
                mesh.triangle_count()
            ),
            (16, 48, 32)
        );
        assert_eq!(area(&mesh), 16.);
    }

    #[test]
    fn a_band_round_a_torus_given_a_period_off() {
        let bottom = boundary(&[(0.5, 0.5), (1.5, 0.5), (2.5, 0.5)]);
        let top = boundary(&[(2.5, -2.5), (1.5, -2.5), (0.5, -2.5)]);
        let mesh = TriMesh::from_boundaries(torus_domain(), vec![bottom, top]).expect("it starts");
        assert_eq!(mesh.triangle_count(), 6);
        assert_eq!(area(&mesh), 4.);
    }

    #[test]
    fn a_torus_with_two_holes() {
        let hole =
            |x: f64, y: f64| boundary(&[(x, y), (x, y + 0.5), (x + 0.5, y + 0.5), (x + 0.5, y)]);
        let mesh = TriMesh::from_boundaries(torus_domain(), vec![hole(1., 1.), hole(2.5, 2.5)])
            .expect("it starts");
        assert_eq!(area(&mesh), 15.5);
    }

    #[test]
    fn a_hole_given_a_period_away() {
        let outer = boundary(&[(1., 0.), (3., 0.), (3., 2.), (1., 2.)]);
        let hole = boundary(&[(5.5, 0.5), (5.5, 1.5), (6.5, 1.5), (6.5, 0.5)]);
        let mesh = TriMesh::from_boundaries(cylinder(), vec![outer, hole]).expect("it starts");
        assert_eq!(mesh.triangle_count(), 8);
        assert_eq!(area(&mesh), 3.);
    }

    #[test]
    fn a_band_with_a_hole_across_the_cut() {
        let bottom = boundary(&[(0.5, 0.), (1.5, 0.), (2.5, 0.)]);
        let top = boundary(&[(2.5, 2.), (1.5, 2.), (0.5, 2.)]);
        let hole = boundary(&[(3.75, 0.75), (3.75, 1.25), (4.25, 1.25), (4.25, 0.75)]);
        let mesh =
            TriMesh::from_boundaries(cylinder(), vec![bottom, top, hole]).expect("it starts");
        assert_eq!(area(&mesh), 7.75);
    }

    #[test]
    fn a_band_whose_every_line_across_crosses_a_hole() {
        // Two rows of four holes, each row's gaps a quarter wide and the other row's holes over
        // them: a line across passes through a gap in each row only if it leans less than a
        // quarter per unit, and then cannot move a quarter between the rows.
        let bottom = boundary(&[(0.5, 0.), (1.5, 0.), (2.5, 0.), (3.5, 0.)]);
        let top = boundary(&[(3.5, 3.), (2.5, 3.), (1.5, 3.), (0.5, 3.)]);
        let rectangle =
            |x: f64, y: f64| boundary(&[(x, y), (x, y + 1.), (x + 0.75, y + 1.), (x + 0.75, y)]);
        let holes = (0..4).flat_map(|k| {
            let x = f64::from(k);
            [rectangle(x, 0.5), rectangle(x + 0.5, 1.75)]
        });
        let boundaries = [bottom, top].into_iter().chain(holes).collect();
        let mesh = TriMesh::from_boundaries(cylinder(), boundaries).expect("it starts");
        assert_eq!(area(&mesh), 6.);
    }

    #[test]
    fn a_band_with_an_island_inside_a_hole() {
        let bottom = boundary(&[(0.5, 0.), (1.5, 0.), (2.5, 0.)]);
        let top = boundary(&[(2.5, 2.), (1.5, 2.), (0.5, 2.)]);
        let hole = boundary(&[(1.25, 0.5), (1.25, 1.5), (2.75, 1.5), (2.75, 0.5)]);
        let island = boundary(&[(1.5, 0.75), (2.5, 0.75), (2.5, 1.25), (1.5, 1.25)]);
        let mesh = TriMesh::from_boundaries(cylinder(), vec![bottom, top, hole, island])
            .expect("it starts");
        assert_eq!(area(&mesh), 7.);
    }

    #[test]
    fn a_loop_through_one_vertex_twice() {
        // Two squares meeting at their corner (2, 2), walked as one loop.
        let points = [
            (0., 0.),
            (2., 0.),
            (2., 2.),
            (4., 2.),
            (4., 4.),
            (2., 4.),
            (2., 2.),
            (0., 2.),
        ];
        let mesh =
            TriMesh::from_boundaries(Domain::plane(), vec![boundary(&points)]).expect("it starts");
        assert_eq!(mesh.triangle_count(), 4);
        assert_eq!(area(&mesh), 8.);
    }

    #[test]
    fn holes_touching_the_outline_at_a_vertex() {
        let outer = boundary(&[(0., 0.), (4., 0.), (4., 2.), (4., 4.), (4., 6.), (0., 6.)]);
        let hole = |y: f64| boundary(&[(4., y), (3., y - 0.25), (2.5, y), (3., y + 0.25)]);
        let mesh = TriMesh::from_boundaries(Domain::plane(), vec![outer, hole(2.), hole(4.)])
            .expect("it starts");
        assert_eq!(area(&mesh), 23.25);
    }

    #[test]
    fn a_hole_whose_side_runs_along_the_outline_s_from_a_shared_corner_is_refused() {
        // The hole's side from its corner at the origin runs along the outline's side to (3, 1), a
        // rounding inside it: the region between them has no area, so the start refuses it rather
        // than leave a triangle with none there.
        let outer = boundary(&[(0., 0.), (3., 1.), (3., 3.), (0., 3.)]);
        let hole = boundary(&[(0., 0.), (0.5, 1.), (1., 1.), (1., 1. / 3. + 1e-15)]);
        assert!(matches!(
            TriMesh::from_boundaries(Domain::plane(), vec![outer, hole]),
            Err(StartError::Crossings(_))
        ));
    }

    #[test]
    fn crossing_boundaries_are_refused() {
        let a = boundary(&[(0., 0.), (2., 0.), (2., 2.), (0., 2.)]);
        let b = boundary(&[(1., 1.), (1., 3.), (3., 3.), (3., 1.)]);
        assert!(matches!(
            TriMesh::from_boundaries(Domain::plane(), vec![a, b]),
            Err(StartError::Crossings(_))
        ));
    }

    #[test]
    fn every_crossing_names_the_segments_as_given_after_a_repeated_point() {
        // The repeated point (4, 0) drops segment 1, so the side x = 4 is segment 2 as given.
        let outline = boundary(&[(0., 0.), (4., 0.), (4., 0.), (4., 4.), (0., 4.)]);
        let across = boundary(&[(3., 1.), (5., 1.), (5., 3.), (3., 3.)]);
        let place = |boundary, index| Place { boundary, index };
        assert_eq!(
            TriMesh::from_boundaries(Domain::plane(), vec![outline, across]).err(),
            Some(StartError::Crossings(vec![
                (place(1, 0), place(0, 2)),
                (place(1, 2), place(0, 2)),
            ]))
        );
    }

    #[test]
    fn a_boundary_meeting_its_copy_a_period_on_is_refused() {
        // Wider than the period of 4.
        let wide = boundary(&[(0., 0.), (5., 0.), (5., 1.), (0., 1.)]);
        assert!(matches!(
            TriMesh::from_boundaries(cylinder(), vec![wide]),
            Err(StartError::Crossings(_))
        ));
    }
}
