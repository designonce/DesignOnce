/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Refining a [`TriMesh`] by rules: which diagonal each quad keeps, and which edge to split next.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::collections::HashMap;

use golf_spaces::Point2;

use crate::mesh::predicates::incircle;
use crate::mesh::tri_mesh::EdgeId;
use crate::mesh::tri_mesh::Split;
use crate::mesh::tri_mesh::TriMesh;
use crate::mesh::tri_mesh::VertexId;

/// Chooses between the two diagonals of a quad.
pub(crate) trait FlipRule<V, E> {
    /// Whether to replace edge `e` with the quad's other diagonal. Only asked where both are
    /// valid.
    fn should_flip(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> bool;
}

/// Chooses which edges to split, and where.
pub(crate) trait RefineRule<V, E>: FlipRule<V, E> {
    /// How much the edge needs splitting; `None` where it needs none. Larger is split first.
    fn priority(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> Option<f64>;

    /// Where to split edge `e`, in parameters unwrapped next to its start, and the new vertex's
    /// data.
    fn split_point(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> (Point2, V);

    /// Whether a point from [`Self::split_point`] is inside the region the mesh is of; a split at a
    /// point outside it is refused. By default, every point is inside.
    fn inside(&mut self, _at: Point2) -> bool {
        true
    }

    /// Whether splitting inside side `e` at `at`, from [`Self::split_point`], helps: improves what
    /// asked for it by about as much as a split should. By default, every split does.
    fn helps(&mut self, _mesh: &TriMesh<V, E>, _e: EdgeId, _at: Point2) -> bool {
        true
    }
}

/// The Delaunay diagonal, by the circle test in the domain's parameters.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DelaunayFlip;

impl<V, E> FlipRule<V, E> for DelaunayFlip {
    fn should_flip(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> bool {
        mesh.quad(e)
            .is_some_and(|q| incircle(q.points[0], q.points[1], q.points[2], q.points[3]) > 0.)
    }
}

/// What [`flip_until_stable`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Flipped {
    /// How many flips were made.
    pub flips: usize,
    /// The edges flipped and the sides of their quads.
    pub touched: Vec<EdgeId>,
}

/// How many times the rule's flips, at the start and after one split, flip an edge. A rule mixing
/// several measures can flip a few edges round in a cycle.
const FLIPS_PER_EDGE: u32 = 4;

/// Flips edges, starting from `seeds` and spreading to the sides of each flipped quad, until the
/// rule keeps every diagonal it is asked about, or `limit` flips. No edge is flipped more than
/// `per_edge` times.
pub(crate) fn flip_until_stable<V, E, R: FlipRule<V, E> + ?Sized>(
    mesh: &mut TriMesh<V, E>,
    rule: &mut R,
    seeds: impl IntoIterator<Item = EdgeId>,
    limit: usize,
    per_edge: u32,
) -> Flipped {
    let mut stack = seeds.into_iter().collect::<Vec<_>>();
    let mut touched = Vec::new();
    let mut flips = 0;
    // Flips of each edge, counted only where there is a cap.
    let mut times = (per_edge < u32::MAX).then(HashMap::<EdgeId, u32>::new);
    while let Some(e) = stack.pop() {
        if flips >= limit {
            break;
        }
        if let Some(times) = &times
            && times.get(&e).is_some_and(|&n| n >= per_edge)
        {
            continue;
        }
        if mesh.can_flip(e).is_err() || !rule.should_flip(mesh, e) {
            continue;
        }
        mesh.flip_checked(e);
        flips += 1;
        if let Some(times) = &mut times {
            *times.entry(e).or_default() += 1;
        }
        touched.push(e);
        let (left, right) = mesh.edge_triangles(e);
        for side in [Some(left), right]
            .into_iter()
            .flatten()
            .flat_map(|t| mesh.triangle_edges(t))
            .filter(|&s| s != e)
        {
            touched.push(side);
            stack.push(side);
        }
    }
    Flipped { flips, touched }
}

/// What a [`Refiner`] stopped for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// No edge needs splitting.
    Done,
    /// A constraint edge needs splitting. The caller splits it, or not, then calls
    /// [`Refiner::after_split`] or [`Refiner::run`] again.
    SplitConstraint(EdgeId),
    /// The mesh reached the vertex limit.
    Limit,
    /// Far more splits were refused than made: the mesh has slivers no split or flip escapes.
    Stalled,
}

/// Counts of what a [`Refiner`] has done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RefineStats {
    /// How many edges were split.
    pub splits: usize,
    /// How many edges were flipped.
    pub flips: usize,
    /// Splits refused because the point would fold a triangle, lie on a corner or be outside the
    /// region, or the split would follow too many in a row that did not help.
    pub refused: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Entry {
    priority: f64,
    edge: EdgeId,
    version: u32,
}

impl Eq for Entry {}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.priority
            .total_cmp(&other.priority)
            .then(other.edge.cmp(&self.edge))
            .then(self.version.cmp(&other.version))
    }
}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Splits the edges a [`RefineRule`] asks for, largest priority first, flipping around each new
/// vertex by the rule.
#[derive(Clone, Debug)]
pub(crate) struct Refiner {
    queue: BinaryHeap<Entry>,
    max_vertices: usize,
    /// The most flips after one split.
    max_flips: usize,
    /// What the refiner has done so far.
    pub stats: RefineStats,
    /// The edges whose splits the mesh refused and which were not flipped instead.
    pub(in crate::mesh) refused: Vec<EdgeId>,
    /// For each vertex a split made, how many splits in a row that did not help led to it.
    misses: Vec<u32>,
}

/// The most splits in a row that do not help, as [`RefineRule::helps`] finds, refinement makes on
/// the way to a point.
// A split that does not help can leave sides the next splits and flips mend.
pub(in crate::mesh) const MISSES: u32 = 5;

impl Refiner {
    /// A refiner with every edge of `mesh` queued, after flipping every diagonal the rule prefers.
    pub(crate) fn new<V, E, R: RefineRule<V, E>>(
        mesh: &mut TriMesh<V, E>,
        rule: &mut R,
        max_vertices: usize,
    ) -> Self {
        let mut refiner = Self {
            queue: BinaryHeap::new(),
            max_vertices,
            max_flips: 10_000,
            stats: RefineStats::default(),
            refused: Vec::new(),
            misses: Vec::new(),
        };
        // Lawson's flips can take a number of flips that grows with the square of the edges.
        let limit = (mesh.edge_count() * mesh.edge_count()).clamp(refiner.max_flips, 50_000_000);
        // Delaunay first: it needs no surface evaluated, and leaves the rule few flips to make.
        let seeds = mesh.edge_ids().rev().collect::<Vec<_>>();
        refiner.stats.flips +=
            flip_until_stable(mesh, &mut DelaunayFlip, seeds, limit, u32::MAX).flips;
        let seeds = mesh.edge_ids().rev().collect::<Vec<_>>();
        refiner.stats.flips += flip_until_stable(mesh, rule, seeds, limit, FLIPS_PER_EDGE).flips;
        refiner.push(mesh, rule, mesh.edge_ids().collect::<Vec<_>>());
        refiner
    }

    fn push<V, E, R: RefineRule<V, E>>(
        &mut self,
        mesh: &TriMesh<V, E>,
        rule: &mut R,
        edges: Vec<EdgeId>,
    ) {
        for e in edges {
            if let Some(priority) = rule.priority(mesh, e) {
                self.queue.push(Entry {
                    priority,
                    edge: e,
                    version: mesh.version(e),
                });
            }
        }
    }

    /// Splits edges until none needs it, a constraint edge does, or the vertex limit is reached.
    pub(crate) fn run<V, E: Clone + Default, R: RefineRule<V, E>>(
        &mut self,
        mesh: &mut TriMesh<V, E>,
        rule: &mut R,
    ) -> Step {
        while let Some(entry) = self.queue.pop() {
            if entry.version != mesh.version(entry.edge) {
                continue;
            }
            if mesh.vertex_count() >= self.max_vertices {
                self.queue.push(entry);
                return Step::Limit;
            }
            if self.stats.refused > 10_000 + 10 * self.stats.splits {
                self.queue.push(entry);
                return Step::Stalled;
            }
            if mesh.is_constraint(entry.edge) {
                return Step::SplitConstraint(entry.edge);
            }
            let (at, data) = rule.split_point(mesh, entry.edge);
            if !rule.inside(at) {
                self.refuse(entry.edge);
                continue;
            }
            let misses = match rule.helps(mesh, entry.edge, at) {
                true => 0,
                false => self.misses_at(mesh.edge_ends(entry.edge)) + 1,
            };
            if misses > MISSES {
                self.refuse(entry.edge);
                continue;
            }
            // A point all but on a corner beside the edge would be a second vertex there.
            let split = match corner_at(mesh, entry.edge, at) {
                true => None,
                false => mesh.split_edge(entry.edge, at, data).ok(),
            };
            match split {
                Some(split) => {
                    self.record_misses(split.vertex, misses);
                    self.after_split(mesh, rule, &split);
                }
                // A corner all but on the edge's middle: joining it across the quad instead
                // leaves edges that can be split.
                None if mesh.can_flip(entry.edge).is_ok() && rule.should_flip(mesh, entry.edge) => {
                    self.stats.refused += 1;
                    mesh.flip_checked(entry.edge);
                    self.stats.flips += 1;
                    let mut edges = vec![entry.edge];
                    let (left, right) = mesh.edge_triangles(entry.edge);
                    edges.extend(
                        [Some(left), right]
                            .into_iter()
                            .flatten()
                            .flat_map(|t| mesh.triangle_edges(t)),
                    );
                    self.push(mesh, rule, edges);
                }
                None => self.refuse(entry.edge),
            }
        }
        Step::Done
    }

    /// The most splits in a row that did not help on the way to either of `ends`.
    fn misses_at(&self, ends: [VertexId; 2]) -> u32 {
        ends.iter()
            .map(|v| self.misses.get(v.index()).copied().unwrap_or(0))
            .fold(0, u32::max)
    }

    fn record_misses(&mut self, v: VertexId, misses: u32) {
        if self.misses.len() <= v.index() {
            self.misses.resize(v.index() + 1, 0);
        }
        self.misses[v.index()] = misses;
    }

    fn refuse(&mut self, e: EdgeId) {
        self.stats.refused += 1;
        self.refused.push(e);
    }

    /// Flips around a new vertex and queues the edges near it again. [`Self::run`] calls it for
    /// its own splits; call it after splitting a constraint edge.
    pub(crate) fn after_split<V, E, R: RefineRule<V, E>>(
        &mut self,
        mesh: &mut TriMesh<V, E>,
        rule: &mut R,
        split: &Split,
    ) {
        self.stats.splits += 1;
        let before = near(mesh, split.vertex);
        let flipped = flip_until_stable(mesh, rule, before.clone(), self.max_flips, FLIPS_PER_EDGE);
        self.stats.flips += flipped.flips;
        let mut queue = before;
        queue.extend(flipped.touched);
        queue.extend(near(mesh, split.vertex));
        queue.sort();
        queue.dedup();
        self.push(mesh, rule, queue);
    }
}

/// How near a point, as a share of an edge's length, a corner beside the edge must be to count as
/// on it.
const ON_CORNER: f64 = 1e-6;

/// Whether a corner across `e` is within `ON_CORNER` of the edge's length of `at`, given in
/// parameters unwrapped next to the edge's start.
fn corner_at<V, E>(mesh: &TriMesh<V, E>, e: EdgeId, at: Point2) -> bool {
    let [a, b] = mesh.edge_points(e);
    let reach = ON_CORNER * (b - a).length();
    mesh.across(e).iter().any(|&c| (c - at).length() <= reach)
}

/// The edges of the triangles at vertex `v`.
fn near<V, E>(mesh: &TriMesh<V, E>, v: VertexId) -> Vec<EdgeId> {
    let mut edges = mesh
        .triangles_around(v)
        .into_iter()
        .flat_map(|t| mesh.triangle_edges(t))
        .collect::<Vec<_>>();
    edges.sort();
    edges.dedup();
    edges
}
