/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Edges joined at the vertices they share, by their ids alone, and the vertices points within a
//! tolerance share.

use std::collections::BTreeMap;
use std::collections::HashMap;

use golf_spaces::Coords;

/// Union-find over `0..n`.
pub struct UnionFind(Vec<usize>);

impl UnionFind {
    /// `n` items, each in a set of its own.
    pub fn new(n: usize) -> Self {
        Self((0..n).collect())
    }

    /// The item that stands for the set `i` is in: the smallest item of the set.
    ///
    /// # Panics
    ///
    /// Where `i` is not below the number of items.
    pub fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    /// Joins the sets `a` and `b` are in into one.
    ///
    /// # Panics
    ///
    /// Where `a` or `b` is not below the number of items.
    pub fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b)] = a.min(b);
    }
}

/// Edges, each with the vertices it starts and ends at.
#[derive(Clone, Debug)]
pub struct EdgeGraph<E, V> {
    /// In the order of their ids.
    edges: Vec<(E, [V; 2])>,
    /// The half-edges leaving each vertex. Half-edge `2i` runs edge `i` forwards from its start,
    /// and `2i + 1` backwards from its end.
    leaving: BTreeMap<V, Vec<usize>>,
}

/// Edges joined end to end, each with whether it runs from its end to its start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeRun<E> {
    /// The edges in order along the run, each with whether it runs from its end to its start.
    pub edges: Vec<(E, bool)>,
    /// Whether the run ends where it starts, at a vertex no other edge meets.
    pub closed: bool,
}

impl<E: Copy + Ord, V: Copy + Ord> EdgeGraph<E, V> {
    /// An id given twice is two edges.
    pub fn new(edges: impl IntoIterator<Item = (E, [V; 2])>) -> Self {
        let mut edges = edges.into_iter().collect::<Vec<_>>();
        edges.sort_by_key(|(e, _)| *e);
        let leaving = edges.iter().enumerate().fold(
            BTreeMap::<V, Vec<usize>>::new(),
            |mut leaving, (i, (_, ends))| {
                for (k, v) in ends.iter().enumerate() {
                    leaving.entry(*v).or_default().push(2 * i + k);
                }
                leaving
            },
        );
        Self { edges, leaving }
    }

    /// The edges as runs through vertices where exactly two edge ends meet, every edge in one
    /// run. A run ends at a vertex where one end, or more than two, meet. Runs are in the order of
    /// their lowest edges, each running its lowest edge forwards; a closed run starts with it.
    pub fn chains(&self) -> Vec<EdgeRun<E>> {
        self.chains_among(|_| true)
    }

    /// [`Self::chains`] of the edges `keep` picks, where vertices count the ends of every edge.
    pub fn chains_among(&self, keep: impl Fn(E) -> bool) -> Vec<EdgeRun<E>> {
        let from = |h: usize| self.edges[h / 2].1[h % 2];
        let meeting = |v: V| self.leaving.get(&v).map_or(&[][..], Vec::as_slice);
        // The half-edge that carries on from where `h` arrives, if only two ends meet there.
        let onwards = |h: usize| match meeting(from(h ^ 1)) {
            &[a, b] => Some(if a == h ^ 1 { b } else { a }),
            _ => None,
        };
        let mut taken = vec![false; self.edges.len()];
        let mut out = Vec::new();
        for (c, (edge, _)) in self.edges.iter().enumerate() {
            if taken[c] || !keep(*edge) {
                continue;
            }
            taken[c] = true;
            let mut after = vec![2 * c];
            while let Some(h) = onwards(after[after.len() - 1]).filter(|h| !taken[h / 2]) {
                taken[h / 2] = true;
                after.push(h);
            }
            let mut before = Vec::new();
            while let Some(h) = onwards(before.last().copied().unwrap_or(2 * c) ^ 1)
                .map(|h| h ^ 1)
                .filter(|h| !taken[h / 2])
            {
                taken[h / 2] = true;
                before.push(h);
            }
            before.reverse();
            before.extend(after);
            let start = from(before[0]);
            let closed = from(before[before.len() - 1] ^ 1) == start && meeting(start).len() == 2;
            out.push(EdgeRun {
                edges: before
                    .iter()
                    .map(|&h| (self.edges[h / 2].0, h % 2 == 1))
                    .collect(),
                closed,
            });
        }
        out
    }

    /// The edges in sets joined through the vertices they share. Sets are in the order of their
    /// lowest edges, and each set's edges in id order.
    pub fn connected(&self) -> Vec<Vec<E>> {
        let mut sets = UnionFind::new(self.edges.len());
        for leaving in self.leaving.values() {
            for h in leaving {
                sets.join(leaving[0] / 2, h / 2);
            }
        }
        let mut number = HashMap::new();
        let mut out = Vec::<Vec<E>>::new();
        for (i, (edge, _)) in self.edges.iter().enumerate() {
            let next = number.len();
            let n = *number.entry(sets.root(i)).or_insert(next);
            match out.get_mut(n) {
                Some(set) => set.push(*edge),
                None => out.push(vec![*edge]),
            }
        }
        out
    }

    /// The edges, each run from its start to its end, in closed loops. Each loop starts with the
    /// lowest edge no earlier loop holds, and each next edge is the lowest one not yet taken that
    /// starts where the last ends, until an edge ends where the loop starts. Returns `None` when
    /// no edge not yet taken starts where a loop's last edge ends.
    pub fn loops(&self) -> Option<Vec<Vec<E>>> {
        let mut taken = vec![false; self.edges.len()];
        let mut out = Vec::new();
        while let Some(first) = taken.iter().position(|t| !t) {
            taken[first] = true;
            let start = self.edges[first].1[0];
            let mut l = vec![first];
            let mut at = self.edges[first].1[1];
            while at != start {
                let next = self
                    .leaving
                    .get(&at)?
                    .iter()
                    .find_map(|&h| (h % 2 == 0 && !taken[h / 2]).then_some(h / 2))?;
                taken[next] = true;
                l.push(next);
                at = self.edges[next].1[1];
            }
            out.push(l.into_iter().map(|i| self.edges[i].0).collect());
        }
        Some(out)
    }
}

/// The vertex of each point: points within `tolerance` of each other, directly or through other
/// points, share one. Vertices are numbered from zero in the order of their first points.
/// `tolerance` is positive.
pub fn end_vertices<P: Coords>(points: &[P], tolerance: f64) -> Vec<usize> {
    // `as` saturates, so points far out share cells, which only costs time.
    let cell = |p: P| {
        std::array::from_fn::<i64, 3, _>(|d| match d < P::DIM {
            true => (p[d] / tolerance).floor() as i64,
            false => 0,
        })
    };
    let grid = points.iter().enumerate().fold(
        HashMap::<[i64; 3], Vec<usize>>::new(),
        |mut grid, (i, p)| {
            grid.entry(cell(*p)).or_default().push(i);
            grid
        },
    );
    let neighbours = 3_usize.pow(P::DIM as u32);
    let mut sets = UnionFind::new(points.len());
    for (i, p) in points.iter().enumerate() {
        let at = cell(*p);
        for k in 0..neighbours {
            let near = std::array::from_fn::<i64, 3, _>(|d| match d < P::DIM {
                true => at[d].saturating_add((k / 3_usize.pow(d as u32) % 3) as i64 - 1),
                false => 0,
            });
            for &j in grid.get(&near).into_iter().flatten() {
                if j < i && points[j].distance(*p) <= tolerance {
                    sets.join(i, j);
                }
            }
        }
    }
    let mut number = HashMap::new();
    (0..points.len())
        .map(|i| {
            let root = sets.root(i);
            let next = number.len();
            *number.entry(root).or_insert(next)
        })
        .collect()
}
