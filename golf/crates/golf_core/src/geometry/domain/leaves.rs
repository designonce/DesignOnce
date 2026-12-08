/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The leaves of a face's surface that may hold part of the face.

use std::borrow::Cow;
use std::collections::HashMap;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::Domain;
use super::face::Location;
use crate::geometry::Isometry;
use crate::geometry::LeafData;
use crate::geometry::QuadBounds;
use crate::geometry::QuadLeaf;
use crate::geometry::Surface;
use crate::geometry::SurfaceHierarchy;
use crate::geometry::UVmm;

/// The leaves of a face's surface's hierarchy over the face's box of parameters that may hold part
/// of the face, in the surface's own frame.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FaceLeaves {
    /// The face's box of parameters, which the leaves are cut to, and over which the surface's
    /// hierarchy is asked for.
    lo: Point2,
    hi: Point2,
    /// Whole periods, each way, from the hierarchy's leaves to near the box, which each leaf's
    /// shift is counted from, so that a box many periods from them needs no large shift.
    offset: Point2,
    /// In increasing order of the leaf's index.
    picked: Vec<FaceLeaf>,
}

/// A leaf of a face's surface's hierarchy, moved by whole periods, past [`FaceLeaves`]' offset,
/// into the face's box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct FaceLeaf {
    leaf: u32,
    periods: [i16; 2],
}

impl FaceLeaves {
    /// A box that holds the whole face these are the leaves of, on `surface` placed by `isometry`
    /// ([`FaceLeafParts::bounds`]).
    pub fn bounds(
        &self,
        surface: &Surface,
        isometry: golf_spaces::Rigid<Isometry<3>>,
    ) -> Aabb<Vector3> {
        parts_bounds(FaceLeafParts::new(surface, self), isometry)
    }
}

/// The leaves of `surface`'s hierarchy, each moved by whole periods into a box of parameters
/// holding every coedge, that may hold part of the face `domain` bounds. None for a face with no
/// loops or on a mesh.
pub fn face_leaves(surface: &Surface, domain: &Domain) -> FaceLeaves {
    let Some((lo, hi)) = domain.parameter_box() else {
        return FaceLeaves::default();
    };
    match surface.hierarchy(UVmm(lo), UVmm(hi)) {
        Some(hierarchy) => picked(surface, domain, &hierarchy, lo, hi),
        None => FaceLeaves::default(),
    }
}

/// The leaves of `hierarchy`, `surface`'s over the box from `lo` to `hi` that holds every coedge of
/// `domain`, that may hold part of the face, each moved by whole periods into the box.
fn picked(
    surface: &Surface,
    domain: &Domain,
    hierarchy: &SurfaceHierarchy,
    lo: Point2,
    hi: Point2,
) -> FaceLeaves {
    let periods = surface.periods();
    let offset = offset(hierarchy, periods, lo);
    let (near_lo, near_hi) = (lo - offset, hi - offset);
    // Each leaf, moved into the box, with its rectangle cut to the box.
    let cut = (0..hierarchy.len())
        .flat_map(|k| {
            let leaf = hierarchy.leaf(k);
            shifts(&leaf, near_lo, near_hi, periods)
                .filter_map(move |shift| {
                    cut_to(&leaf, shift, periods, near_lo, near_hi).map(|(a, b)| {
                        let picked = FaceLeaf {
                            leaf: k as u32,
                            periods: shift,
                        };
                        (picked, (a + offset, b + offset))
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let touched = domain.boundary().leaf_bounds().collect::<Vec<_>>();
    let touching = Bvh::new(&touched);
    let mut held = cut
        .iter()
        .map(|&(_, (a, b))| {
            let rectangle = Aabb { min: a, max: b };
            touching
                .find(
                    |t| t.overlaps(&rectangle),
                    |i| touched[i].overlaps(&rectangle),
                )
                .is_some()
        })
        .collect::<Vec<_>>();
    // The rectangles by each of their sides' values, to find those beside each other.
    let by_side = cut.iter().enumerate().fold(
        HashMap::<(usize, u64), Vec<usize>>::new(),
        |mut by_side, (at, &(_, (a, b)))| {
            for (side, value) in [a.x, a.y, b.x, b.y].into_iter().enumerate() {
                by_side.entry((side, value.to_bits())).or_default().push(at);
            }
            by_side
        },
    );
    // A connected group untouched by boundary boxes has one winding throughout.
    let mut visited = held.clone();
    let mut pending = Vec::new();
    for start in 0..cut.len() {
        if visited[start] {
            continue;
        }
        let (a, b) = cut[start].1;
        let inside = domain.locate(UVmm(a.midpoint(b)), 0.) != Location::Outside;
        visited[start] = true;
        pending.push(start);
        while let Some(at) = pending.pop() {
            held[at] = inside;
            let (a, b) = cut[at].1;
            // Its high sides are its neighbours' low sides, and its low sides their high sides.
            let sides = [(0, b.x), (1, b.y), (2, a.x), (3, a.y)];
            pending.extend(
                sides
                    .into_iter()
                    .flat_map(|(side, value)| by_side.get(&(side, value.to_bits())))
                    .flatten()
                    .copied()
                    .filter(|&next| {
                        beside(&cut[at].1, &cut[next].1)
                            && !std::mem::replace(&mut visited[next], true)
                    }),
            );
        }
    }
    FaceLeaves {
        lo,
        hi,
        offset,
        picked: cut
            .into_iter()
            .zip(held)
            .filter_map(|((picked, _), held)| held.then_some(picked))
            .collect(),
    }
}

/// Whole periods, each way, that move the leaves of `hierarchy` to within a period of `lo`, the
/// low corner of a box: zero where a parameter is not closed.
fn offset(hierarchy: &SurfaceHierarchy, periods: [Option<f64>; 2], lo: Point2) -> Point2 {
    let start = (0..hierarchy.len())
        .map(|k| hierarchy.leaf(k).lo)
        .reduce(Point2::min)
        .unwrap_or(lo);
    Point2::from_array([0, 1].map(|i| match periods[i] {
        Some(p) if p > 0. => ((lo[i] - start[i]) / p).floor() * p,
        _ => 0.,
    }))
}

/// The whole periods, each way, that move `leaf` onto the box from `lo` to `hi`: none where a
/// parameter is not closed.
fn shifts(
    leaf: &QuadLeaf,
    lo: Point2,
    hi: Point2,
    periods: [Option<f64>; 2],
) -> impl Iterator<Item = [i16; 2]> {
    let range = |axis: usize| -> (i16, i16) {
        match periods[axis] {
            Some(p) if p > 0. => {
                let first = ((lo[axis] - leaf.hi[axis]) / p).ceil();
                let last = ((hi[axis] - leaf.lo[axis]) / p).floor();
                (first as i16, last as i16)
            }
            _ => (0, 0),
        }
    };
    let ((u0, u1), (v0, v1)) = (range(0), range(1));
    (u0..=u1).flat_map(move |i| (v0..=v1).map(move |j| [i, j]))
}

/// The rectangle of `leaf`, moved by `shift` whole periods, cut to the box from `lo` to `hi`;
/// `None` where they do not overlap, or meet only along a side where the box has width that way.
fn cut_to(
    leaf: &QuadLeaf,
    shift: [i16; 2],
    periods: [Option<f64>; 2],
    lo: Point2,
    hi: Point2,
) -> Option<(Point2, Point2)> {
    let moved = moved_by(shift, periods);
    let (a, b) = ((leaf.lo + moved).max(lo), (leaf.hi + moved).min(hi));
    (0..2)
        .all(|i| a[i] < b[i] || (a[i] == b[i] && lo[i] == hi[i]))
        .then_some((a, b))
}

/// `shift` whole periods, as a move of the parameters.
fn moved_by(shift: [i16; 2], periods: [Option<f64>; 2]) -> Point2 {
    Point2::from_array([0, 1].map(|i| f64::from(shift[i]) * periods[i].unwrap_or(0.)))
}

/// Whether two rectangles share part of a side.
fn beside((a0, a1): &(Point2, Point2), (b0, b1): &(Point2, Point2)) -> bool {
    let overlap = |i: usize| a0[i].max(b0[i]) < a1[i].min(b1[i]);
    let touch = |i: usize| a1[i] == b0[i] || b1[i] == a0[i];
    (touch(0) && overlap(1)) || (touch(1) && overlap(0))
}

/// A face's leaves, each cut to the face's box of parameters, with the hierarchy they are leaves
/// of, in the surface's own frame and parameters.
#[derive(Clone, Debug)]
pub struct FaceLeafParts<'s> {
    surface: &'s Surface,
    hierarchy: Cow<'s, SurfaceHierarchy>,
    /// Each part with the index of its leaf, in increasing order of the index.
    parts: Vec<(u32, QuadLeaf)>,
}

impl<'s> FaceLeafParts<'s> {
    /// The parts of `leaves`, a face's leaves of `surface`; `None` where the surface has no
    /// hierarchy.
    pub fn new(surface: &'s Surface, leaves: &FaceLeaves) -> Option<Self> {
        if leaves.picked.is_empty() {
            return (!matches!(surface, Surface::Mesh(_))).then(|| Self {
                surface,
                hierarchy: Cow::Owned(SurfaceHierarchy::boxed(Vec::new(), true, LeafData::None)),
                parts: Vec::new(),
            });
        }
        let hierarchy = surface.hierarchy(UVmm(leaves.lo), UVmm(leaves.hi))?;
        Some(Self::cut(surface, hierarchy, leaves))
    }

    /// The parts of the leaves ([`face_leaves`]) of the face `domain` bounds on `surface`; `None`
    /// where the surface has no hierarchy.
    pub fn of_face(surface: &'s Surface, domain: &Domain) -> Option<Self> {
        let Some((lo, hi)) = domain.parameter_box() else {
            return Self::new(surface, &FaceLeaves::default());
        };
        let hierarchy = surface.hierarchy(UVmm(lo), UVmm(hi))?;
        let leaves = picked(surface, domain, &hierarchy, lo, hi);
        Some(Self::cut(surface, hierarchy, &leaves))
    }

    /// The parts of `leaves`, a face's leaves of `surface`, whose hierarchy over their box is
    /// `hierarchy`.
    fn cut(
        surface: &'s Surface,
        hierarchy: Cow<'s, SurfaceHierarchy>,
        leaves: &FaceLeaves,
    ) -> Self {
        let (lo, hi) = (leaves.lo - leaves.offset, leaves.hi - leaves.offset);
        let periods = surface.periods();
        let parts = leaves
            .picked
            .iter()
            .filter_map(
                |&FaceLeaf {
                     leaf: k,
                     periods: shift,
                 }| {
                    let leaf = hierarchy.leaf(k as usize);
                    let (a, b) = cut_to(&leaf, shift, periods, lo, hi)?;
                    let moved = moved_by(shift, periods);
                    Some((
                        k,
                        surface.part(&hierarchy, k as usize, a - moved, b - moved),
                    ))
                },
            )
            .collect();
        Self {
            surface,
            hierarchy,
            parts,
        }
    }

    /// The BVH of the surface's hierarchy, whose items are its leaves' indices.
    pub fn bvh(&self) -> &Bvh<Vector3> {
        self.hierarchy.bvh()
    }

    /// The face's parts of leaf `k` of the hierarchy: none, or one for each period it is moved by.
    pub fn of_leaf(&self, k: usize) -> impl Iterator<Item = &QuadLeaf> {
        let first = self.parts.partition_point(|&(i, _)| (i as usize) < k);
        self.parts[first..]
            .iter()
            .take_while(move |&&(i, _)| i as usize == k)
            .map(|(_, part)| part)
    }

    /// Every part, in the order of their leaves.
    pub fn parts(&self) -> impl Iterator<Item = &QuadLeaf> {
        self.parts.iter().map(|(_, part)| part)
    }

    /// The part from `lo` to `hi`, inside its rectangle, of `part`, a part of leaf `k` of the
    /// hierarchy ([`Surface::part`]).
    pub fn part(&self, k: usize, lo: Point2, hi: Point2) -> QuadLeaf {
        self.surface.part(&self.hierarchy, k, lo, hi)
    }

    /// Every part, with the index of its leaf.
    pub fn indexed(&self) -> impl Iterator<Item = (usize, &QuadLeaf)> {
        self.parts.iter().map(|(k, part)| (*k as usize, part))
    }

    /// Whether there are no parts: no leaf may hold part of the face.
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// A box that holds the whole face, in the frame where `isometry` places the surface: the
    /// union of its parts' corners there, grown by their sags.
    pub fn bounds(&self, isometry: golf_spaces::Rigid<Isometry<3>>) -> Aabb<Vector3> {
        self.parts()
            .map(|part| placed_leaf(part, isometry).aabb())
            .reduce(|a, b| a.union(&b))
            .unwrap_or_else(|| Aabb::around(std::iter::empty()))
    }
}

/// `leaf` moved by `isometry`: its corners and heading, as its sag and spread do not change.
pub fn placed_leaf(leaf: &QuadLeaf, isometry: golf_spaces::Rigid<Isometry<3>>) -> QuadLeaf {
    QuadLeaf {
        corners: leaf.corners.map(|c: Point3| isometry * c),
        bounds: QuadBounds {
            heading: isometry.rotation() * leaf.bounds.heading,
            ..leaf.bounds
        },
        ..*leaf
    }
}

/// A box that holds the whole face, in the part frame where `isometry` places the surface: the
/// union of the boxes of its leaves' parts ([`FaceLeafParts::bounds`]). It holds the face where the
/// hierarchy's bounds are proven.
pub fn face_bounds(
    surface: &Surface,
    isometry: golf_spaces::Rigid<Isometry<3>>,
    domain: &Domain,
) -> Aabb<Vector3> {
    parts_bounds(FaceLeafParts::of_face(surface, domain), isometry)
}

/// The box of `parts` placed by `isometry`, empty where there are none.
fn parts_bounds(
    parts: Option<FaceLeafParts<'_>>,
    isometry: golf_spaces::Rigid<Isometry<3>>,
) -> Aabb<Vector3> {
    parts.map_or_else(
        || Aabb::around(std::iter::empty()),
        |parts| parts.bounds(isometry),
    )
}
