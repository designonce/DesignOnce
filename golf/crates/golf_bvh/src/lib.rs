/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A bounding volume hierarchy over axis-aligned boxes, in one to three dimensions.
//!
//! Each node holds up to four boxes side by side, each either an item or a child node. The boxes
//! are stored in `f32`, relative to the middle of the box around them all and rounded outwards so
//! that each holds the `f64` box it was made from. Distances are measured in `f64`.
//!
//! Storing the boxes relative to their middle keeps the rounding in proportion to the size of the
//! whole hierarchy, however far it is from the origin.
//!
//! [`Bvh::new`] builds a hierarchy over a slice of [`Aabb`]s, and each item is the index of its
//! box. [`Bvh::overlapping`], [`Bvh::visit_within`] and [`Bvh::pairs`] visit the items whose boxes
//! meet a query; [`Bvh::nearest`] and [`Bvh::nearest_by`] find the nearest item to a point.
//!
//! # Examples
//!
//! ```
//! use golf_bvh::{Aabb, Bvh};
//! use golf_spaces::Point2;
//!
//! let boxes = [
//!     Aabb { min: Point2::new(0., 0.), max: Point2::new(1., 1.) },
//!     Aabb { min: Point2::new(5., 0.), max: Point2::new(6., 1.) },
//! ];
//! let bvh = Bvh::new(&boxes);
//! let mut found = Vec::new();
//! let query = Aabb { min: Point2::new(4., 0.5), max: Point2::new(7., 0.5) };
//! bvh.overlapping(&query, |item| found.push(item));
//! assert_eq!(found, [1]);
//! assert_eq!(bvh.nearest(&Point2::new(2., 0.)), Some(0));
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use core::ops::Range;

use golf_spaces::Coords;
pub use golf_spaces::Point;
pub use golf_spaces::Vector;

/// The most boxes a node holds.
const WIDTH: usize = 4;
/// The most dimensions a node holds; a node of fewer leaves the rest unused.
const MAX_DIM: usize = 3;
/// The deepest a query can descend. Each level divides the items by nearly `WIDTH`, so this
/// covers `u32::MAX` items.
const MAX_DEPTH: usize = 20;
/// The most nodes a query holds to come back to: each node it descends through leaves at most
/// `WIDTH - 1` siblings.
const STACK: usize = MAX_DEPTH * (WIDTH - 1) + 1;
/// Marks a lane that holds an item rather than a child node.
const ITEM: u32 = 1 << 31;
/// Marks a lane that holds nothing.
const EMPTY: u32 = u32::MAX;
/// The most items a hierarchy holds, so that an item's index, and its place as `node * WIDTH +
/// lane`, stay below [`ITEM`].
const MAX_ITEMS: usize = u32::MAX as usize / 8;

/// An axis-aligned box, empty where `min` is above `max` along any axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb<V: Coords> {
    /// The corner with the smallest coordinate along each axis.
    pub min: V,
    /// The corner with the largest coordinate along each axis.
    pub max: V,
}

impl<V: Coords> Aabb<V> {
    /// The box around `points`, skipping NaN coordinates. Empty, with `min` above `max`, when there
    /// are none.
    pub fn around(points: impl Iterator<Item = V>) -> Self {
        points.fold(
            Self {
                min: V::splat(f64::INFINITY),
                max: V::splat(f64::NEG_INFINITY),
            },
            |aabb, p| Self {
                min: aabb.min.min(p),
                max: aabb.max.max(p),
            },
        )
    }

    /// The smallest box that holds both boxes.
    pub fn union(&self, other: &Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// The square of the distance from `p` to the nearest point of the box. Zero inside, and
    /// infinite where `p` has a NaN coordinate.
    pub fn distance_squared(&self, p: &V) -> f64 {
        if p.is_nan() {
            return f64::INFINITY;
        }
        (0..V::DIM)
            .map(|k| (self.min[k] - p[k]).max(p[k] - self.max[k]).max(0.).powi(2))
            .sum()
    }

    /// The box of the points both boxes hold; `None` where they share no point.
    pub fn intersection(&self, other: &Self) -> Option<Self> {
        let both = Self {
            min: self.min.max(other.min),
            max: self.max.min(other.max),
        };
        (0..V::DIM)
            .all(|k| both.min[k] <= both.max[k])
            .then_some(both)
    }

    /// Whether the two boxes share a point.
    pub fn overlaps(&self, other: &Self) -> bool {
        (0..V::DIM).all(|k| self.min[k] <= other.max[k] && other.min[k] <= self.max[k])
    }

    /// The box grown by `by` on every side.
    pub fn grown(&self, by: f64) -> Self {
        Self {
            min: self.min - V::splat(by),
            max: self.max + V::splat(by),
        }
    }

    /// How far `p` is outside the box along the axis it is furthest out on. Zero inside, and
    /// infinite where `p` has a NaN coordinate.
    pub fn gap(&self, p: &V) -> f64 {
        if p.is_nan() {
            return f64::INFINITY;
        }
        (0..V::DIM).fold(0., |gap: f64, k| {
            gap.max(self.min[k] - p[k]).max(p[k] - self.max[k])
        })
    }
}

/// Moving a value by this fraction of itself, plus [`TINY`], moves it by more than half the gap
/// between neighbouring `f32` values, so rounding it to the nearest `f32` then cannot undo the move.
const NUDGE: f64 = f32::EPSILON as f64;
/// The smallest positive `f32`.
const TINY: f64 = f32::from_bits(1) as f64;

/// An `f32` at or below `x`, and `x` itself when it is infinite.
fn down(x: f64) -> f32 {
    if x.is_infinite() {
        return x as f32;
    }
    (x - x.abs() * NUDGE - TINY).min(f64::from(f32::MAX)) as f32
}

/// An `f32` at or above `x`, and `x` itself when it is infinite.
fn up(x: f64) -> f32 {
    if x.is_infinite() {
        return x as f32;
    }
    (x + x.abs() * NUDGE + TINY).max(f64::from(f32::MIN)) as f32
}

/// An `f32` at or below `distance`, which may be infinite but not negative.
fn down_distance(distance: f64) -> f32 {
    (distance * (1. - NUDGE) - TINY).min(f64::from(f32::MAX)) as f32
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Node {
    /// The bounds of each lane's box along each axis. An empty lane's box has `min` at infinity
    /// and `max` at minus infinity.
    min: [[f32; WIDTH]; MAX_DIM],
    max: [[f32; WIDTH]; MAX_DIM],
    /// Each lane's child node, or its item with `ITEM` set, or `EMPTY`.
    lanes: [u32; WIDTH],
}

impl Node {
    /// The box of `lane`, moved back by `origin` and rounded outwards again.
    fn aabb<V: Coords>(&self, lane: usize, origin: &V) -> Aabb<V> {
        Aabb {
            min: V::from_fn(|k| (origin[k] + f64::from(self.min[k][lane])).next_down()),
            max: V::from_fn(|k| (origin[k] + f64::from(self.max[k][lane])).next_up()),
        }
    }

    /// Whether the box of `lane` is empty along one of the first `dim` axes, as an empty lane's is.
    fn is_void(&self, lane: usize, dim: usize) -> bool {
        (0..dim).any(|k| self.min[k][lane] > self.max[k][lane])
    }

    /// The square of the distance from `p`, relative to the origin, to each lane's box.
    fn distances_squared<V: Coords>(&self, p: &V) -> [f64; WIDTH] {
        let mut distances = [0.; WIDTH];
        for k in 0..V::DIM {
            for (lane, distance) in distances.iter_mut().enumerate() {
                let gap = (f64::from(self.min[k][lane]) - p[k])
                    .max(p[k] - f64::from(self.max[k][lane]))
                    .max(0.);
                *distance += gap * gap;
            }
        }
        distances
    }
}

/// A bounding volume hierarchy over boxes, each item named by the index of its box in the slice
/// it was built from. Stored boxes are rounded outwards to `f32`, so a query can find an item
/// whose own box is just outside it.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Bvh<V: Coords> {
    nodes: Vec<Node>,
    /// The node and lane of each item, as `node * WIDTH + lane`.
    places: Vec<u32>,
    /// The middle of the box around every item. The nodes hold their boxes relative to it.
    origin: V,
}

impl<V: Coords> Default for Bvh<V> {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl<V: Coords> Bvh<V> {
    /// A hierarchy over `boxes`, whose items are their indices. A box may be infinite, or empty
    /// with `min` above `max`.
    ///
    /// # Panics
    ///
    /// When there are more than `u32::MAX / 8` boxes.
    pub fn new(boxes: &[Aabb<V>]) -> Self {
        assert!(
            boxes.len() <= MAX_ITEMS,
            "{} boxes, more than a hierarchy holds",
            boxes.len()
        );
        let mut items = (0..boxes.len() as u32).collect::<Vec<_>>();
        let nodes = node_count(boxes.len());
        let mut bvh = Self {
            nodes: Vec::with_capacity(nodes),
            places: vec![0; boxes.len()],
            origin: middle(boxes),
        };
        if !items.is_empty() {
            bvh.build(boxes, &mut items);
        }
        debug_assert_eq!(bvh.nodes.len(), nodes);
        bvh
    }

    /// Adds a node over `items` and its children, and returns its index.
    fn build(&mut self, boxes: &[Aabb<V>], items: &mut [u32]) -> u32 {
        let at = self.nodes.len();
        self.nodes.push(Node {
            min: [[f32::INFINITY; WIDTH]; MAX_DIM],
            max: [[f32::NEG_INFINITY; WIDTH]; MAX_DIM],
            lanes: [EMPTY; WIDTH],
        });
        let (sizes, count) = groups(items.len(), |range, at| halve(boxes, &mut items[range], at));
        let mut rest = items;
        let mut groups: [&mut [u32]; WIDTH] = Default::default();
        for (group, size) in groups.iter_mut().zip(sizes) {
            (*group, rest) = std::mem::take(&mut rest).split_at_mut(size);
        }
        for (lane, group) in groups.into_iter().take(count).enumerate() {
            let aabb = union(boxes, group);
            let entry = match group {
                [item] => {
                    self.places[*item as usize] = (at * WIDTH + lane) as u32;
                    *item | ITEM
                }
                _ => self.build(boxes, group),
            };
            let node = &mut self.nodes[at];
            node.lanes[lane] = entry;
            // The difference is out by at most half the gap between neighbouring `f64` values,
            // which rounding outwards to `f32` more than covers.
            for k in 0..V::DIM {
                node.min[k][lane] = down(aabb.min[k] - self.origin[k]);
                node.max[k][lane] = up(aabb.max[k] - self.origin[k]);
            }
        }
        at as u32
    }

    /// The number of items.
    pub fn len(&self) -> usize {
        self.places.len()
    }

    /// Whether there are no items.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// The box of `item`, rounded outwards as it is stored.
    ///
    /// # Panics
    ///
    /// When `item` is not below [`len`](Self::len).
    pub fn aabb(&self, item: usize) -> Aabb<V> {
        let place = self.places[item] as usize;
        self.nodes[place / WIDTH].aabb(place % WIDTH, &self.origin)
    }

    /// Calls `visit` with every item whose stored box, grown by `slack` on every side, holds `p`.
    /// `slack` must not be negative.
    pub fn visit_within(&self, p: &V, slack: f64, visit: impl FnMut(usize)) {
        self.visit(|aabb| aabb.gap(p) <= slack, visit);
    }

    /// Calls `visit` with every item whose stored box overlaps `query`.
    pub fn overlapping(&self, query: &Aabb<V>, visit: impl FnMut(usize)) {
        self.visit(|aabb| aabb.overlaps(query), visit);
    }

    /// Calls `visit` with each index into `boxes` and item whose stored box overlaps that box: the
    /// broad phase of intersecting two sets of boxes. Pairs come in order of `boxes`.
    pub fn pairs(&self, boxes: &[Aabb<V>], mut visit: impl FnMut(usize, usize)) {
        for (a, aabb) in boxes.iter().enumerate() {
            self.overlapping(aabb, |b| visit(a, b));
        }
    }

    /// The item whose stored box is nearest `p`. `None` where there are no items or `p` has a NaN
    /// coordinate.
    pub fn nearest(&self, p: &V) -> Option<usize> {
        self.nearest_by(p, |item| self.aabb(item).distance_squared(p))
    }

    /// The item nearest `p` by `distance_squared`, which must never be less than the square of the
    /// distance from `p` to the item's box, and is taken as infinite where it is NaN. `None` where
    /// there are no items or `p` has a NaN coordinate.
    pub fn nearest_by(&self, p: &V, distance_squared: impl Fn(usize) -> f64) -> Option<usize> {
        if p.is_nan() {
            return None;
        }
        let distance_squared = |item| match distance_squared(item) {
            d if d.is_nan() => f64::INFINITY,
            d => d,
        };
        let local = *p - self.origin;
        let mut best = None;
        let mut best_distance = f64::INFINITY;
        // Each node's distance is kept rounded down to `f32`, which still never prunes a node
        // that could hold a nearer item. `local` is rounded to nearest, so for `p` more than about
        // 1e8 times the hierarchy's size away a lane may be measured an `f64` step too far.
        let mut stack = [(0f32, 0u32); STACK];
        let mut depth = usize::from(!self.nodes.is_empty());
        while depth > 0 {
            depth -= 1;
            let (node_distance, at) = stack[depth];
            if best.is_some() && f64::from(node_distance) >= best_distance {
                continue;
            }
            let node = &self.nodes[at as usize];
            let distances = node.distances_squared(&local);
            // The nearest item is measured first, as it is the likeliest to rule out the rest.
            let nearest_item = (0..WIDTH)
                .filter(|&lane| !node.is_void(lane, V::DIM) && node.lanes[lane] & ITEM != 0)
                .min_by(|&a, &b| distances[a].total_cmp(&distances[b]));
            if let Some(lane) = nearest_item
                && (best.is_none() || distances[lane] < best_distance)
            {
                let item = (node.lanes[lane] & !ITEM) as usize;
                let distance = distance_squared(item);
                if best.is_none() || distance < best_distance {
                    best_distance = distance;
                    best = Some(item);
                }
            }
            let first = depth;
            for (lane, &entry) in node.lanes.iter().enumerate() {
                if node.is_void(lane, V::DIM)
                    || Some(lane) == nearest_item
                    || best.is_some() && distances[lane] >= best_distance
                {
                    continue;
                }
                if entry & ITEM != 0 {
                    let item = (entry & !ITEM) as usize;
                    let distance = distance_squared(item);
                    if best.is_none() || distance < best_distance {
                        best_distance = distance;
                        best = Some(item);
                    }
                } else {
                    stack[depth] = (down_distance(distances[lane]), entry);
                    depth += 1;
                }
            }
            // The nearest child goes on top, so it is searched first.
            if let Some(nearest) = (first..depth).min_by(|&a, &b| stack[a].0.total_cmp(&stack[b].0))
            {
                stack.swap(nearest, depth - 1);
            }
        }
        best
    }

    /// Calls `visit` with every item whose box `accept` accepts.
    ///
    /// `accept` is also asked about the box around each group of items, and the group is skipped
    /// where it refuses. So it must accept a box whenever it accepts any box inside it. It may
    /// refuse more boxes as the visit goes on.
    pub fn visit(&self, accept: impl Fn(&Aabb<V>) -> bool, mut visit: impl FnMut(usize)) {
        self.find(accept, |item| {
            visit(item);
            false
        });
    }

    /// The first item whose box `accept` accepts and that passes `test`, which is called with no
    /// item after that one. `accept` follows the rules of [`Bvh::visit`].
    pub fn find(
        &self,
        accept: impl Fn(&Aabb<V>) -> bool,
        mut test: impl FnMut(usize) -> bool,
    ) -> Option<usize> {
        let mut stack = [0u32; STACK];
        let mut depth = usize::from(!self.nodes.is_empty());
        while depth > 0 {
            depth -= 1;
            let node = &self.nodes[stack[depth] as usize];
            for (lane, &entry) in node.lanes.iter().enumerate() {
                if entry == EMPTY || !accept(&node.aabb(lane, &self.origin)) {
                    continue;
                }
                if entry & ITEM != 0 {
                    let item = (entry & !ITEM) as usize;
                    if test(item) {
                        return Some(item);
                    }
                } else {
                    stack[depth] = entry;
                    depth += 1;
                }
            }
        }
        None
    }
}

/// How many of `count` items, more than `WIDTH`, go in the first part when they are halved: a
/// multiple of `WIDTH`, so that the nodes at the bottom of the tree are full.
fn first_half(count: usize) -> usize {
    (count.div_ceil(WIDTH).div_ceil(2) * WIDTH).min(count)
}

/// The sizes of the groups, in order, that [`Bvh::build`] splits `count` items into, one per lane,
/// and how many there are. A group of one is an item, and any larger group a child node. The items
/// are halved, then each half of more than `WIDTH`: `split` is called with each range of the items
/// that is halved and the length of its first part.
fn groups(count: usize, mut split: impl FnMut(Range<usize>, usize)) -> ([usize; WIDTH], usize) {
    let mut sizes = [0; WIDTH];
    if count <= WIDTH {
        sizes[..count].fill(1);
        return (sizes, count);
    }
    let mut halves = [0; WIDTH];
    let mut found = 0;
    let half = first_half(count);
    split(0..count, half);
    let mut start = 0;
    for half in [half, count - half] {
        if half <= WIDTH {
            halves[found] = half;
            found += 1;
        } else {
            let first = first_half(half);
            split(start..start + half, first);
            halves[found] = first;
            halves[found + 1] = half - first;
            found += 2;
        }
        start += half;
    }
    // A small group is spread over the lanes left spare, its items each taking one.
    let mut spare = WIDTH - found;
    let mut used = 0;
    for &size in &halves[..found] {
        if size - 1 <= spare {
            sizes[used..used + size].fill(1);
            used += size;
            spare -= size - 1;
        } else {
            sizes[used] = size;
            used += 1;
        }
    }
    (sizes, used)
}

/// How many nodes [`Bvh::build`] makes over `count` items.
fn node_count(count: usize) -> usize {
    let (sizes, used) = groups(count, |_, _| {});
    usize::from(count > 0)
        + sizes[..used]
            .iter()
            .filter(|&&size| size > 1)
            .map(|&size| node_count(size))
            .sum::<usize>()
}

/// The middle of the finite bounds of `boxes` along each axis, zero along an axis with none.
fn middle<V: Coords>(boxes: &[Aabb<V>]) -> V {
    V::from_fn(|k| {
        let (low, high) = boxes
            .iter()
            .flat_map(|aabb| [aabb.min[k], aabb.max[k]])
            .filter(|x| x.is_finite())
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), x| {
                (low.min(x), high.max(x))
            });
        match low <= high {
            true => low.midpoint(high),
            false => 0.,
        }
    })
}

/// The box around the boxes of `items`.
fn union<V: Coords>(boxes: &[Aabb<V>], items: &[u32]) -> Aabb<V> {
    items
        .iter()
        .fold(Aabb::around(std::iter::empty()), |aabb, &item| {
            aabb.union(&boxes[item as usize])
        })
}

/// Orders `items` so that the first `at` have the lowest centres along the axis their boxes'
/// centres spread furthest.
fn halve<V: Coords>(boxes: &[Aabb<V>], items: &mut [u32], at: usize) {
    // Twice the centre, which orders the items the same.
    let centre = |item: &u32| {
        let aabb = &boxes[*item as usize];
        aabb.min + aabb.max
    };
    let spread = Aabb::around(items.iter().map(centre));
    let axis = (spread.max - spread.min).max_position();
    if at < items.len() {
        items.select_nth_unstable_by(at, |a, b| centre(a)[axis].total_cmp(&centre(b)[axis]));
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Vector2;
    use golf_spaces::Vector3;
    use golf_spaces::real;

    use super::*;

    /// Unit squares along a diagonal, the `i`th from `(i, i)` to `(i + 1, i + 1)`.
    fn diagonal(count: usize) -> Bvh<Vector2> {
        Bvh::new(
            &(0..count)
                .map(|i| {
                    let at = i as f64;
                    Aabb {
                        min: Point2::new(at, at),
                        max: Point2::new(at + 1., at + 1.),
                    }
                })
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn items_within_a_slack() {
        let bvh = diagonal(100);
        let mut found = Vec::new();
        bvh.visit_within(&Point2::new(42.05, 41.95), 0.1, |item| found.push(item));
        found.sort();
        assert_eq!(found, vec![41, 42]);

        let mut nan = 0;
        bvh.visit_within(&Point2::new(f64::NAN, 50.5), 0.1, |_| nan += 1);
        assert_eq!(nan, 0);
    }

    /// Each square holds a point at its top right corner, and the nearest point is not in the
    /// nearest square.
    #[test]
    fn the_nearest_item_by_its_own_distance() {
        let bvh = diagonal(100);
        let corner = |item: usize| Point2::new(item as f64 + 1., item as f64 + 1.);
        let p = Point2::new(30.1, 30.05);
        assert_eq!(bvh.nearest(&p), Some(30));
        assert_eq!(
            bvh.nearest_by(&p, |item| (corner(item) - p).length_squared()),
            Some(29)
        );
    }

    /// The deepest path runs through the largest group at each level.
    #[test]
    fn queries_reach_the_deepest_node() {
        let mut count = u32::MAX as usize / 8;
        let mut depth = 0;
        while count > 1 {
            let (sizes, used) = groups(count, |_, _| {});
            count = sizes[..used].iter().copied().max().unwrap_or(0);
            depth += 1;
        }
        assert!(depth <= MAX_DEPTH, "{depth}");
    }

    /// At a million units an `f32` step is 0.0625, but relative to the middle of the hierarchy it
    /// is in proportion to the hierarchy's size.
    #[test]
    fn boxes_far_from_the_origin_stay_tight() {
        /// How far a stored box may reach past its own in a hierarchy 0.01 wide a million from the
        /// origin: two `f32` steps at half its width, and two `f64` steps at a million.
        const EXCESS: f64 = 2e-9;
        let at = |x: f64| Point2::new(1e6 + x, -1e6 + x);
        let boxes = (0..10)
            .map(|i| Aabb::<Vector2> {
                min: at(i as f64 * 0.001),
                max: at(i as f64 * 0.001 + 0.0005),
            })
            .collect::<Vec<_>>();
        let bvh = Bvh::new(&boxes);
        for (i, given) in boxes.iter().enumerate() {
            let stored = bvh.aabb(i);
            assert_eq!(stored.union(given), stored, "box {i}");
            let excess = (given.min - stored.min).max(stored.max - given.max);
            assert!(
                excess.max_element() <= EXCESS,
                "box {i} is {excess:?} too large"
            );
        }
        assert_eq!(bvh.nearest(&at(0.0071)), Some(7));
    }

    #[test]
    fn boxes_round_outwards() {
        let mut seed = 7u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..100_000 {
            let bits = next();
            let x = (bits >> 11) as f64 / (1u64 << 53) as f64
                * 2f64.powi((bits % 300) as i32 - 160)
                * if bits & 1 == 0 { 1. } else { -1. };
            for x in [x, f64::from(x as f32)] {
                let (low, high) = (down(x), up(x));
                assert!(f64::from(low) <= x && x <= f64::from(high), "{x}");
                assert!(low.next_up().next_up().next_up() >= x as f32, "{x}");
                assert!(high.next_down().next_down().next_down() <= x as f32, "{x}");
            }
        }
        for x in [
            0.,
            -0.,
            1e300,
            -1e300,
            f64::from(f32::MAX),
            f64::from(f32::MIN),
        ] {
            assert!(f64::from(down(x)) <= x && x <= f64::from(up(x)), "{x}");
        }
        for x in [f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!((down(x.into()), up(x.into())), (x, x));
        }
        for distance in [0., 1e-46, 1e-45, 2.5, 1e300, f64::INFINITY] {
            assert!(f64::from(down_distance(distance)) <= distance, "{distance}");
        }
    }

    /// The boxes of the side faces of a prism over a regular polygon, ten long, in a shuffled
    /// order.
    fn prism_sides(count: usize) -> Vec<Aabb<Vector3>> {
        let corner = |i: usize| {
            let angle = core::f64::consts::TAU * i as f64 / count as f64;
            Vector3::new(real::cos(angle), real::sin(angle), 0.)
        };
        (0..count)
            .map(|i| {
                let side = i * 7 % count;
                let (a, b) = (corner(side), corner(side + 1));
                Aabb::around([a, b, a + Vector3::Z * 10., b + Vector3::Z * 10.].into_iter())
            })
            .collect()
    }

    #[test]
    fn long_boxes_split_where_their_centres_spread() {
        let boxes = prism_sides(200);
        let mut items = (0..200).collect::<Vec<u32>>();
        halve(&boxes, &mut items, 100);
        let (left, right) = items.split_at(100);
        let centres = |half: &[u32]| {
            Aabb::around(
                half.iter()
                    .map(|&i| boxes[i as usize].min + boxes[i as usize].max),
            )
        };
        let (left, right) = (centres(left), centres(right));
        assert!(
            (0..2).any(|k| left.max[k] <= right.min[k]),
            "{left:?} and {right:?} are not apart along x or y"
        );
    }

    #[test]
    fn the_nearest_item() {
        let bvh = diagonal(100);
        assert_eq!(bvh.nearest(&Point2::new(70.5, 60.)), Some(65));
        assert!(bvh.nearest(&Point2::new(f64::INFINITY, 0.)).is_some());
        assert_eq!(bvh.nearest(&Point2::new(-5., -5.)), Some(0));
        assert_eq!(bvh.nearest(&Point2::new(f64::NAN, 50.5)), None);
        assert_eq!(Bvh::<Vector2>::new(&[]).nearest(&Point2::new(0., 0.)), None);
    }
}
