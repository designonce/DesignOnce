/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A surface cut into leaves: parts close enough to flat to stand for by the bilinear patch through
//! their four corners, each with bounds on how far it strays from that patch and which way its
//! normals point, and a BVH of boxes that hold them, in the surface's own frame.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::FRAC_PI_4;
use core::f64::consts::PI;
use std::borrow::Cow;
use std::collections::HashMap;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Coords;
use golf_spaces::Matrix2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::along_segment;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Itertools;

use crate::nurbs::Homogeneous;
use crate::nurbs::NurbsSurface;
use crate::nurbs::bezier::quarters;
use crate::nurbs::bezier::split_net;
use crate::nurbs::chords::cone_unit;

/// How flat a leaf must be: its normals turning through at most `turn`, twice their spread, and
/// the surface within `sag` times the leaf's longer diagonal of the bilinear patch through its
/// corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadLimits {
    /// The largest angle, in radians, a leaf's normals may turn through: twice their spread.
    pub turn: f64,
    /// The furthest the surface may be from a leaf's bilinear patch, as a share of the leaf's
    /// longer diagonal.
    pub sag: f64,
}

impl QuadLimits {
    /// The larger of `leaf`'s normals' turn over `turn` and its sag over `sag` times its diagonal:
    /// at most one, to rounding, where it meets the limits. Normals it does not bound do not count,
    /// and a leaf of no size with no sag is flat.
    #[inline]
    pub fn unevenness(&self, leaf: &QuadLeaf) -> f64 {
        let bent = match leaf.bounds.spread < PI {
            true => 2. * leaf.bounds.spread / self.turn,
            false => 0.,
        };
        let (sag, size) = (leaf.bounds.sag, leaf.diagonal());
        let sagging = if sag == 0. {
            0.
        } else if size > 0. {
            sag / (self.sag * size)
        } else {
            f64::INFINITY
        };
        bent.max(sagging)
    }

    /// Whether `leaf` meets the limits: its [`unevenness`](Self::unevenness) is at most one, to
    /// rounding.
    #[inline]
    pub fn met_by(&self, leaf: &QuadLeaf) -> bool {
        self.unevenness(leaf) <= 1. + LIMIT_ROUNDING
    }
}

/// How far past one a leaf's unevenness may be by rounding and the leaf still meet its limits, as
/// where it is cut into parts that each turn through the limit.
const LIMIT_ROUNDING: f64 = 1e-12;

/// The limits a NURBS surface's own leaves are cut to.
pub const NURBS_SURFACE_LIMITS: QuadLimits = QuadLimits {
    turn: FRAC_PI_4,
    sag: 0.4,
};

/// The most times a leaf is halved to meet its limits.
const MOST_HALVINGS: usize = 8;

/// Pushes onto `leaves` the pieces `first` is cut into, each with its leaf: `first` halved across
/// the way whose halves are flatter, by `limits`, until each meets `limits`, at most eight times,
/// and only while halving makes it flatter. `halves` gives the two halves of a piece across an
/// axis, with their leaves. In order along the halvings, low half first.
pub(crate) fn cut_to_limits<P>(
    first: (P, QuadLeaf),
    halves: impl Fn(&P, &QuadLeaf, usize) -> [(P, QuadLeaf); 2],
    limits: &QuadLimits,
    leaves: &mut Vec<(P, QuadLeaf)>,
) {
    let mut pending = vec![(first, 0)];
    while let Some(((piece, leaf), depth)) = pending.pop() {
        let here = limits.unevenness(&leaf);
        if limits.met_by(&leaf) || depth == MOST_HALVINGS {
            leaves.push((piece, leaf));
            continue;
        }
        let [(along_u, by_u), (along_v, by_v)] = [0, 1].map(|axis| {
            let halves = halves(&piece, &leaf, axis);
            let worse = limits
                .unevenness(&halves[0].1)
                .max(limits.unevenness(&halves[1].1));
            (worse, halves)
        });
        let (worse, [low, high]) = match along_v < along_u {
            true => (along_v, by_v),
            false => (along_u, by_u),
        };
        if worse >= here {
            leaves.push((piece, leaf));
            continue;
        }
        pending.push((high, depth + 1));
        pending.push((low, depth + 1));
    }
}

/// The rectangle from `lo` to `hi` halved across `axis`: the low half, then the high half.
#[inline]
pub fn halved(lo: Point2, hi: Point2, axis: usize) -> [(Point2, Point2); 2] {
    let middle = (lo[axis] + hi[axis]) / 2.;
    let (mut low_hi, mut high_lo) = (hi, lo);
    low_hi[axis] = middle;
    high_lo[axis] = middle;
    [(lo, low_hi), (high_lo, hi)]
}

/// The corners of the rectangle from `lo` to `hi`, in the order of [`QuadLeaf::corners`].
#[inline]
pub(crate) fn rectangle_corners(lo: Point2, hi: Point2) -> [Point2; 4] {
    [lo, Point2::new(hi.x, lo.y), Point2::new(lo.x, hi.y), hi]
}

/// The rectangle from `lo` to `hi` cut in half both ways: low u and low v, low u and high v, high u
/// and low v, then high u and high v.
#[inline]
pub fn quartered(lo: Point2, hi: Point2) -> [(Point2, Point2); 4] {
    let [low, high] = halved(lo, hi, 0);
    let [a, b] = halved(low.0, low.1, 1);
    let [c, d] = halved(high.0, high.1, 1);
    [a, b, c, d]
}

/// Bounds on a surface over the bilinear patch through four of its points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadBounds {
    /// The furthest any point of the surface over the patch is from the patch.
    pub sag: f64,
    /// A unit direction every unit normal over the patch is within `spread` of; a spread of `PI`
    /// says nothing.
    pub heading: Vector3,
    /// The largest angle, in radians, between `heading` and any unit normal over the patch.
    pub spread: f64,
}

/// A part of a surface over the rectangle of parameters from `lo` to `hi`, close enough to flat to
/// stand for by the bilinear patch through its corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadLeaf {
    /// The low `u` and `v` of the leaf's rectangle of parameters.
    pub lo: Point2,
    /// The high `u` and `v` of the leaf's rectangle of parameters.
    pub hi: Point2,
    /// The surface's points at (lo, lo), (hi, lo), (lo, hi) and (hi, hi) of u and v.
    pub corners: [Point3; 4],
    /// How far the surface over the leaf is from its bilinear patch, and which way its normals
    /// point.
    pub bounds: QuadBounds,
}

impl QuadLeaf {
    /// The box of the corners grown by the sag, which holds the leaf.
    #[inline]
    pub fn aabb(&self) -> Aabb<Vector3> {
        Aabb::around(self.corners.into_iter()).grown(self.bounds.sag)
    }

    /// The length of the longer diagonal between the corners.
    #[inline]
    pub fn diagonal(&self) -> f64 {
        let [a, b, c, d] = self.corners;
        (d - a).length().max((c - b).length())
    }

    /// The unit normal of the plane nearest the corners, from the diagonals between them; `None`
    /// where they are parallel to rounding.
    #[inline]
    pub fn plane_normal(&self) -> Option<Vector3> {
        let [a, b, c, d] = self.corners;
        let (first, second) = (d - a, c - b);
        let error = rounding::of_cross(
            rounding::size_of(self.corners),
            first.length(),
            second.length(),
        );
        first.cross(second).try_normalize_over(error)
    }

    /// The least and the most of `p · axis` over the leaf, `axis` a unit vector.
    #[inline]
    pub fn along(&self, axis: Vector3) -> (f64, f64) {
        let (lo, hi) = self
            .corners
            .iter()
            .map(|p| p.dot(axis))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                (lo.min(x), hi.max(x))
            });
        (lo - self.bounds.sag, hi + self.bounds.sag)
    }

    /// The bilinear patch through the corners at `(s, t)` across the leaf.
    #[inline]
    pub fn at(&self, st: Point2) -> Point3 {
        let [p00, p10, p01, p11] = self.corners;
        let (s, t) = (st.x, st.y);
        p00 * ((1. - s) * (1. - t)) + p10 * (s * (1. - t)) + p01 * ((1. - s) * t) + p11 * (s * t)
    }

    /// The uv where `p` is seeded, or the middle of the leaf where `keep` refuses that. `None`
    /// where it refuses both.
    #[inline]
    pub fn seed(&self, p: &Point3, keep: impl Fn(Point2) -> bool) -> Option<Point2> {
        [self.uv(self.guess(p).0), self.uv(Point2::new(0.5, 0.5))]
            .into_iter()
            .find(|uv| keep(*uv))
    }

    /// No point of the leaf is nearer `p` than this. Every point of the bilinear patch is within a
    /// quarter of its twist of one of the two triangles that split it, and the leaf is within its
    /// sag of the patch.
    #[inline]
    pub fn nearest_possible(&self, p: &Point3) -> f64 {
        let [c00, c10, c01, c11] = self.corners;
        let twist = (c00 - c10 - c01 + c11).length();
        self.nearest_on_triangles(p).1 - twist / 4. - self.bounds.sag
    }

    /// Where on the bilinear patch, kept within the leaf, `p` is seeded, as `(s, t)` across the
    /// leaf, and how far from `p` that is.
    #[inline]
    pub fn guess(&self, p: &Point3) -> (Point2, f64) {
        let (st, _) = self.bilinear_from(p, self.nearest_on_triangles(p).0);
        let st = st.map(|x| x.clamp(0., 1.));
        (st, (self.at(st) - p).length())
    }

    /// Where the two triangles that split the leaf along its diagonal come nearest `p`, as `(s, t)`
    /// across the leaf, and the nearest to `p` they could be.
    #[inline]
    fn nearest_on_triangles(&self, p: &Point3) -> (Point2, f64) {
        let corners_st = [
            Point2::new(0., 0.),
            Point2::new(1., 0.),
            Point2::new(0., 1.),
            Point2::new(1., 1.),
        ];
        [[0, 1, 3], [0, 3, 2]]
            .map(|[a, b, c]| {
                let (weights, nearer_by) =
                    nearest_on_triangle(p, &[self.corners[a], self.corners[b], self.corners[c]]);
                let point = self.corners[a] * weights[0]
                    + self.corners[b] * weights[1]
                    + self.corners[c] * weights[2];
                let st = corners_st[a] * weights[0]
                    + corners_st[b] * weights[1]
                    + corners_st[c] * weights[2];
                ((point - p).length() - nearer_by, st)
            })
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map_or((Point2::new(0.5, 0.5), f64::INFINITY), |(distance, st)| {
                (st, distance)
            })
    }

    /// Where the bilinear patch comes nearest `p`, by Gauss–Newton steps from `start`, as `(s, t)`
    /// across the leaf, and how far it is from `p` there.
    #[inline]
    fn bilinear_from(&self, p: &Point3, start: Point2) -> (Point2, f64) {
        let [p00, p10, p01, p11] = self.corners;
        let (mut s, mut t): (f64, f64) = (start.x, start.y);
        for _ in 0..BILINEAR_STEPS {
            let r = self.at(Point2::new(s, t)) - p;
            let ds = (p10 - p00) * (1. - t) + (p11 - p01) * t;
            let dt = (p01 - p00) * (1. - s) + (p11 - p10) * s;
            let (a, b, c) = (ds.dot(ds), ds.dot(dt), dt.dot(dt));
            let gram = Matrix2::from_cols_array(&[a, b, b, c]);
            let det = gram.determinant();
            if det <= f64::EPSILON * a * c || !det.is_finite() {
                break;
            }
            let (gs, gt) = (ds.dot(r), dt.dot(r));
            let step = Point2::new(c * gs - b * gt, a * gt - b * gs) / det;
            let error = rounding::solution_error(rounding::condition2(gram), step.length());
            if !error.is_finite() || error >= BEYOND_SIDE {
                break;
            }
            // A point well past a side belongs to the next leaf, so it is not chased further.
            s = (s - step.x).clamp(-BEYOND_SIDE, 1. + BEYOND_SIDE);
            t = (t - step.y).clamp(-BEYOND_SIDE, 1. + BEYOND_SIDE);
        }
        let st = Point2::new(s, t);
        (st, (self.at(st) - p).length())
    }

    /// The uv at `st` across the leaf, kept inside it. Its high sides are kept just short, as a
    /// knot is evaluated in the span after it, which past a crease turns another way.
    #[inline]
    fn uv(&self, st: Point2) -> Point2 {
        let st = st.map(|x| x.clamp(0., 1.));
        let uv = self.lo + (self.hi - self.lo) * st;
        Point2::new(
            uv.x.min(self.hi.x.next_down()),
            uv.y.min(self.hi.y.next_down()),
        )
    }
}

/// Gauss–Newton steps towards where a bilinear patch comes nearest a point.
const BILINEAR_STEPS: usize = 4;
/// How far past a side of a leaf, as a share of the way across it, a step on its bilinear patch may
/// go.
const BEYOND_SIDE: f64 = 0.5;

/// Bounds on the size of a surface's first and second derivatives over a box of its parameters,
/// and on the length of `S_u × S_v` from below.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceBounds {
    /// `|S_u|` and `|S_v|`.
    pub first: [f64; 2],
    /// `|S_uu|`, `|S_uv|` and `|S_vv|`.
    pub second: [f64; 3],
    /// The least `|S_u × S_v|` can be over the box.
    pub minimum_jacobian: f64,
}

/// What a hierarchy's leaves keep beyond their corners and bounds, for parts of them.
#[derive(Clone, Debug, Default)]
pub enum LeafData {
    /// Nothing: the surface's own geometry gives the rest.
    #[default]
    None,
    /// Each leaf's u-major Bézier net, `shape[0]` by `shape[1]` points, one leaf after another.
    Nets {
        /// The number of points of each net along `u` and along `v`.
        shape: [usize; 2],
        /// The nets' points, `shape[0] * shape[1]` for each leaf, in the leaves' order.
        points: Vec<Homogeneous<Vector3>>,
    },
    /// Bounds on the surface's derivatives over each leaf.
    Bounds(Vec<SurfaceBounds>),
}

/// A leaf as a hierarchy keeps it: its corners as indices into the hierarchy's samples.
#[derive(Clone, Copy, Debug)]
struct Kept {
    lo: Point2,
    hi: Point2,
    corners: [u32; 4],
    bounds: QuadBounds,
}

/// A surface cut into leaves, and a BVH of boxes that hold them.
#[derive(Clone, Debug)]
pub struct SurfaceHierarchy {
    /// The leaves' corner points, each once: two leaves share a sample only where their points
    /// there are the same to the bit.
    samples: Vec<Point3>,
    leaves: Vec<Kept>,
    /// One item for each leaf: a box that holds it.
    bvh: Bvh<Vector3>,
    /// The union of the leaves' boxes.
    aabb: Aabb<Vector3>,
    /// Whether every leaf's sag and box are proven rather than estimated from samples.
    proven: bool,
    kept: LeafData,
}

impl SurfaceHierarchy {
    /// The hierarchy of `leaves`, each with a box that holds it, and what they keep, one entry per
    /// leaf in the same order.
    pub fn new(leaves: Vec<(QuadLeaf, Aabb<Vector3>)>, proven: bool, kept: LeafData) -> Self {
        let mut samples = Vec::new();
        let mut index = HashMap::new();
        let mut sample = |p: Point3| {
            *index
                .entry([p.x, p.y, p.z].map(f64::to_bits))
                .or_insert_with(|| {
                    samples.push(p);
                    (samples.len() - 1) as u32
                })
        };
        let (leaves, boxes): (Vec<_>, Vec<_>) = leaves
            .into_iter()
            .map(|(leaf, aabb)| {
                let kept = Kept {
                    lo: leaf.lo,
                    hi: leaf.hi,
                    corners: leaf.corners.map(&mut sample),
                    bounds: leaf.bounds,
                };
                (kept, aabb)
            })
            .unzip();
        samples.shrink_to_fit();
        let aabb = boxes
            .iter()
            .copied()
            .reduce(|a, b| a.union(&b))
            .unwrap_or_else(|| Aabb::around(std::iter::empty()));
        let kept = match kept {
            LeafData::Nets { shape, mut points } => {
                points.shrink_to_fit();
                LeafData::Nets { shape, points }
            }
            LeafData::Bounds(mut bounds) => {
                bounds.shrink_to_fit();
                LeafData::Bounds(bounds)
            }
            LeafData::None => LeafData::None,
        };
        Self {
            bvh: Bvh::new(&boxes),
            aabb,
            leaves,
            samples,
            proven,
            kept,
        }
    }

    /// The hierarchy of `leaves`, each held by its [`QuadLeaf::aabb`].
    pub fn boxed(leaves: Vec<QuadLeaf>, proven: bool, kept: LeafData) -> Self {
        let leaves = leaves
            .into_iter()
            .map(|leaf| {
                let aabb = leaf.aabb();
                (leaf, aabb)
            })
            .collect();
        Self::new(leaves, proven, kept)
    }

    /// The number of leaves.
    pub fn len(&self) -> usize {
        self.leaves.len()
    }

    /// Whether there are no leaves.
    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    /// Leaf `k` with its rectangle and its corners' points.
    #[inline]
    pub fn leaf(&self, k: usize) -> QuadLeaf {
        let Kept {
            lo,
            hi,
            corners,
            bounds,
        } = self.leaves[k];
        QuadLeaf {
            lo,
            hi,
            corners: corners.map(|i| self.samples[i as usize]),
            bounds,
        }
    }

    /// The indices into [`Self::samples`] of leaf `k`'s corners.
    pub fn corner_samples(&self, k: usize) -> [u32; 4] {
        self.leaves[k].corners
    }

    /// The leaves' corner points, each once. Two leaves share a sample only where their points
    /// there are equal to the bit.
    pub fn samples(&self) -> &[Point3] {
        &self.samples
    }

    /// A BVH with one item for each leaf, by its index: a box that holds the leaf.
    #[inline]
    pub fn bvh(&self) -> &Bvh<Vector3> {
        &self.bvh
    }

    /// The union of the leaves' boxes.
    pub fn aabb(&self) -> Aabb<Vector3> {
        self.aabb
    }

    /// Whether every leaf's sag and box are proven, rather than estimated from samples.
    #[inline]
    pub fn proven(&self) -> bool {
        self.proven
    }

    /// Leaf `k` with its Bézier net, where the leaves keep their nets.
    #[inline]
    pub fn net(&self, k: usize) -> Option<LeafNet> {
        match &self.kept {
            LeafData::Nets { shape, points } => {
                let n = shape[0] * shape[1];
                Some(LeafNet {
                    leaf: self.leaf(k),
                    net: points[k * n..(k + 1) * n].to_vec(),
                    shape: *shape,
                })
            }
            LeafData::Bounds(_) | LeafData::None => None,
        }
    }

    /// The bounds on the surface's derivatives over leaf `k`, where the leaves keep them.
    #[inline]
    pub fn derivative_bounds(&self, k: usize) -> Option<&SurfaceBounds> {
        match &self.kept {
            LeafData::Bounds(bounds) => bounds.get(k),
            LeafData::Nets { .. } | LeafData::None => None,
        }
    }

    /// The leaf whose bilinear patch comes nearest `p`, and the seed from it, unless `keep`
    /// refuses both the seed and the middle of the leaf.
    #[inline]
    pub fn first(&self, p: &Point3, keep: impl Fn(Point2) -> bool) -> Option<(usize, Point2)> {
        let at = self
            .bvh
            .nearest_by(p, |k| self.leaf(k).guess(p).1.powi(2))?;
        Some((at, self.leaf(at).seed(p, keep)?))
    }

    /// The leaves that could hold a point of the surface within `reach` of `p`, with the nearest
    /// any of their points could be.
    #[inline]
    pub fn within(&self, p: &Point3, reach: f64) -> Vec<(usize, f64)> {
        let mut within = Vec::new();
        if reach < 0. {
            return within;
        }
        self.bvh.visit(
            |aabb| aabb.distance_squared(p) <= reach * reach,
            |k| {
                let nearest_possible = self.leaf(k).nearest_possible(p);
                if nearest_possible <= reach {
                    within.push((k, nearest_possible));
                }
            },
        );
        within
    }

    /// Whether a leaf not holding `at` could hold a point of the surface nearer `p` than `reach`.
    #[inline]
    pub fn could_be_nearer(&self, p: &Point3, reach: f64, at: Point2) -> bool {
        if reach <= 0. {
            return false;
        }
        self.bvh
            .find(
                |aabb| aabb.distance_squared(p) < reach * reach,
                |k| {
                    let Kept { lo, hi, .. } = self.leaves[k];
                    let holds = (0..2).all(|i| lo[i] <= at[i] && at[i] <= hi[i]);
                    !holds && self.leaf(k).nearest_possible(p) < reach
                },
            )
            .is_some()
    }
}

/// A leaf of a NURBS surface, or a part of one, with its Bézier net.
#[derive(Clone, Debug)]
pub struct LeafNet {
    /// The leaf, or the part of it, the net covers.
    pub leaf: QuadLeaf,
    /// u-major, `shape[0]` by `shape[1]`.
    net: Vec<Homogeneous<Vector3>>,
    shape: [usize; 2],
}

impl LeafNet {
    /// Whether every point of the part is further than `radius` from `p`. `near` is a uv where the
    /// surface comes near `p`. `false` where that cannot be shown.
    #[inline]
    pub fn outside(&self, p: &Point3, radius: f64, near: Point2) -> bool {
        let (lo, hi) = (self.leaf.lo, self.leaf.hi);
        let across = (near - lo) / (hi - lo);
        crate::nurbs::outside::outside(&self.net, self.shape, p, radius, across)
    }

    /// True when the homogeneous squared-distance polynomial at `radius` has a positive definite
    /// Hessian throughout this part.
    pub fn distance_strictly_convex(&self, p: &Point3, radius: f64) -> bool {
        /// Largest control net examined by the optional convexity certificate.
        const MAX_CONVEX_NET_POINTS: usize = 16;
        self.net.len() <= MAX_CONVEX_NET_POINTS
            && crate::nurbs::outside::distance_strictly_convex(&self.net, self.shape, p, radius)
    }

    /// Whether every point of the part is further than `radius` from `p` along the unit
    /// `direction`, as every control point is to rounding: the part lies in its net's hull.
    pub fn beyond(&self, p: &Point3, direction: Vector3, radius: f64) -> bool {
        crate::nurbs::outside::beyond(&self.net, p, direction, radius)
    }

    /// The two halves across the direction with the greater control-point variation.
    pub fn bisected(&self) -> [Self; 2] {
        let [rows, cols] = self.shape;
        let variation = |axis: usize| {
            let (count, stride) = if axis == 0 { (rows, cols) } else { (cols, 1) };
            self.net
                .iter()
                .enumerate()
                .filter(|(i, _)| (i / stride) % count + 1 < count)
                .map(|(i, h)| (h.point() - self.net[i + stride].point()).length())
                .fold(0., f64::max)
                * (count - 1) as f64
        };
        let axis = usize::from(variation(1) > variation(0));
        let (low, high) = split_net(&self.net, self.shape, axis, 0.5);
        let [a, b] = halved(self.leaf.lo, self.leaf.hi, axis);
        [(low, a), (high, b)].map(|(net, (lo, hi))| {
            let corners = net_corners(&net, self.shape);
            Self {
                leaf: QuadLeaf {
                    lo,
                    hi,
                    corners,
                    bounds: QuadBounds {
                        sag: net_sag(&net, self.shape, &corners),
                        ..self.leaf.bounds
                    },
                },
                net,
                shape: self.shape,
            }
        })
    }

    /// The part cut in half both ways: low u and low v, low u and high v, high u and low v, then
    /// high u and high v. Each has its corners and sag from its own net, and the part's normals.
    pub fn quarters(&self) -> [Self; 4] {
        let rectangles = quartered(self.leaf.lo, self.leaf.hi);
        let nets = quarters(&self.net, self.shape);
        let quarter = |net: Vec<Homogeneous<Vector3>>, (lo, hi): (Point2, Point2)| {
            let corners = net_corners(&net, self.shape);
            Self {
                leaf: QuadLeaf {
                    lo,
                    hi,
                    corners,
                    bounds: QuadBounds {
                        sag: net_sag(&net, self.shape, &corners),
                        ..self.leaf.bounds
                    },
                },
                net,
                shape: self.shape,
            }
        };
        let [a, b, c, d] = nets;
        let [ra, rb, rc, rd] = rectangles;
        [
            quarter(a, ra),
            quarter(b, rb),
            quarter(c, rc),
            quarter(d, rd),
        ]
    }

    /// The part from `lo` to `hi`, inside the leaf's rectangle, with its corners and sag from its
    /// own net, split from the leaf's, and the leaf's normals.
    pub fn part(&self, lo: Point2, hi: Point2) -> QuadLeaf {
        let (from, to) = (self.leaf.lo, self.leaf.hi);
        let net = (0..2).fold(Cow::Borrowed(&self.net[..]), |net, axis| {
            let width = to[axis] - from[axis];
            if width <= 0. {
                return net;
            }
            let (a, b) = (
                (lo[axis] - from[axis]) / width,
                ((hi[axis] - from[axis]) / width).min(1.),
            );
            let net = match b < 1. {
                true => Cow::Owned(split_net(&net, self.shape, axis, b).0),
                false => net,
            };
            match a > 0. && b > 0. {
                true => Cow::Owned(split_net(&net, self.shape, axis, a / b).1),
                false => net,
            }
        });
        let corners = net_corners(&net, self.shape);
        QuadLeaf {
            lo,
            hi,
            corners,
            bounds: QuadBounds {
                sag: net_sag(&net, self.shape, &corners),
                ..self.leaf.bounds
            },
        }
    }
}

impl NurbsSurface {
    /// The surface's hierarchy: its Bézier patches cut into leaves that meet `limits`, each keeping
    /// its net and with bounds proven from it.
    pub fn quad_hierarchy(&self, limits: &QuadLimits) -> SurfaceHierarchy {
        let shape = [self.u_knots().degree() + 1, self.v_knots().degree() + 1];
        let mut cut = Vec::new();
        let first = self.bezier_patches().into_iter().flat_map(|patch| {
            let lo = Point2::new(patch.u.0, patch.v.0);
            let hi = Point2::new(patch.u.1, patch.v.1);
            leaf_nets(&patch.net, shape, lo, hi)
        });
        for (net, lo, hi) in first {
            let leaf = net_leaf(&net, shape, lo, hi);
            cut_to_limits(
                (net, leaf),
                |net, leaf, axis| {
                    let (low, high) = split_net(net, shape, axis, 0.5);
                    let [(a, b), (c, d)] = halved(leaf.lo, leaf.hi, axis);
                    let (low_leaf, high_leaf) =
                        (net_leaf(&low, shape, a, b), net_leaf(&high, shape, c, d));
                    [(low, low_leaf), (high, high_leaf)]
                },
                limits,
                &mut cut,
            );
        }
        let points = cut
            .iter()
            .flat_map(|(net, _)| net.iter().copied())
            .collect();
        let leaves = cut
            .into_iter()
            .map(|(net, leaf)| (leaf, Aabb::around(net.iter().map(Homogeneous::point))))
            .collect();
        // A NURBS surface's weights are positive, so its nets bound it.
        SurfaceHierarchy::new(leaves, true, LeafData::Nets { shape, points })
    }
}

/// The longest a NURBS leaf may be for its width, in its parameters.
const ASPECT: f64 = 2.;
/// The most leaves a Bézier patch is cut into along its longer side.
const MAX_LEAVES: usize = 8;
/// How many times a leaf whose corners meet across a direction may be halved across it.
const MEETING_HALVINGS: usize = 2;
/// How far apart two corners of a leaf may be and meet, as a share of its net's size.
const MEETING_SHARE: f64 = 1e-9;

/// The leaves of the patch from `lo` to `hi` whose u-major Bézier net of `shape` is `net`, each
/// with its net and its rectangle: cut along its longer side into equal leaves at most [`ASPECT`]
/// times as long as they are wide, at most [`MAX_LEAVES`], each halved where its corners meet.
fn leaf_nets(
    net: &[Homogeneous<Vector3>],
    shape: [usize; 2],
    lo: Point2,
    hi: Point2,
) -> Vec<(Vec<Homogeneous<Vector3>>, Point2, Point2)> {
    let width = hi - lo;
    let axis = usize::from(width.x < width.y);
    let count = ((width[axis] / width[1 - axis] / ASPECT).ceil() as usize).clamp(1, MAX_LEAVES);
    let mut rest = net.to_vec();
    let mut leaves = Vec::new();
    for k in 0..count {
        let (piece, after) = split_net(&rest, shape, axis, 1. / (count - k) as f64);
        rest = after;
        let (mut leaf_lo, mut leaf_hi) = (lo, hi);
        leaf_lo[axis] = lo[axis] + width[axis] * k as f64 / count as f64;
        if k + 1 < count {
            leaf_hi[axis] = lo[axis] + width[axis] * (k + 1) as f64 / count as f64;
        }
        halved_where_corners_meet(piece, shape, leaf_lo, leaf_hi, 0, &mut leaves);
    }
    leaves
}

/// Pushes the leaf from `lo` to `hi` whose u-major Bézier net is `net` onto `leaves`. A leaf whose
/// corners meet across a direction runs all the way round and back, so its corners say nothing
/// about it; it is halved across that direction first, at most [`MEETING_HALVINGS`] times.
fn halved_where_corners_meet(
    net: Vec<Homogeneous<Vector3>>,
    shape: [usize; 2],
    lo: Point2,
    hi: Point2,
    depth: usize,
    leaves: &mut Vec<(Vec<Homogeneous<Vector3>>, Point2, Point2)>,
) {
    let [c00, c10, c01, c11] = net_corners(&net, shape);
    let aabb = Aabb::around(net.iter().map(Homogeneous::point));
    let size = (aabb.max - aabb.min).length();
    // Corners far from the origin are rounded by more than a small leaf's size allows for.
    let meet = |a: Point3, b: Point3| {
        (a - b).length() <= MEETING_SHARE * size + rounding::of(rounding::size_of([a, b]))
    };
    let axis = match (
        meet(c00, c10) && meet(c01, c11),
        meet(c00, c01) && meet(c10, c11),
    ) {
        _ if depth == MEETING_HALVINGS || size == 0. => None,
        (true, _) => Some(0),
        (_, true) => Some(1),
        _ => None,
    };
    let Some(axis) = axis else {
        leaves.push((net, lo, hi));
        return;
    };
    let (first, second) = split_net(&net, shape, axis, 0.5);
    let [(a, b), (c, d)] = halved(lo, hi, axis);
    halved_where_corners_meet(first, shape, a, b, depth + 1, leaves);
    halved_where_corners_meet(second, shape, c, d, depth + 1, leaves);
}

/// The leaf over `lo` to `hi` whose u-major Bézier net of `shape` is `net`, of positive weights,
/// with its bounds proven from the net.
pub(in crate::nurbs) fn net_leaf(
    net: &[Homogeneous<Vector3>],
    shape: [usize; 2],
    lo: Point2,
    hi: Point2,
) -> QuadLeaf {
    let corners = net_corners(net, shape);
    let (heading, spread) = net_normals(net, shape);
    QuadLeaf {
        lo,
        hi,
        corners,
        bounds: QuadBounds {
            sag: net_sag(net, shape, &corners),
            heading,
            spread,
        },
    }
}

/// The surface's points at the corners of the patch whose u-major net of `shape` is `net`, in the
/// order of [`QuadLeaf::corners`].
fn net_corners(net: &[Homogeneous<Vector3>], [rows, cols]: [usize; 2]) -> [Point3; 4] {
    [0, (rows - 1) * cols, cols - 1, rows * cols - 1].map(|at| net[at].point())
}

/// How far the patch whose u-major net of `shape` is `net` can be from the bilinear patch through
/// `corners`, its corners, at the same `(s, t)`.
///
/// The bilinear patch is the Bézier patch whose net is the patch at (i/p, j/q). A polynomial patch
/// is no further from it than its own net is from those points. A rational patch weighs its net
/// differently from the bilinear patch: by a factor of up to `ratio` either way, which moves it by
/// up to `ratio - 1` times the spread of those points about their middle.
fn net_sag(net: &[Homogeneous<Vector3>], [rows, cols]: [usize; 2], corners: &[Point3; 4]) -> f64 {
    let leaf = QuadLeaf {
        lo: Point2::ZERO,
        hi: Point2::ZERO,
        corners: *corners,
        bounds: QuadBounds {
            sag: 0.,
            heading: Vector3::ZERO,
            spread: PI,
        },
    };
    let at_net = |i: usize, j: usize| {
        leaf.at(Point2::new(
            i as f64 / (rows - 1) as f64,
            j as f64 / (cols - 1) as f64,
        ))
    };
    let grid = (0..rows).flat_map(|i| (0..cols).map(move |j| (i, j)));
    let net_straying = grid
        .clone()
        .map(|(i, j)| (net[i * cols + j].point() - at_net(i, j)).length())
        .fold(0., f64::max);
    let (lightest, heaviest) = net.iter().fold((f64::INFINITY, 0f64), |(min, max), h| {
        (min.min(h.weight), max.max(h.weight))
    });
    let middle = corners.iter().sum::<Vector3>() / 4.;
    let spread = grid
        .map(|(i, j)| (at_net(i, j) - middle).length())
        .fold(0., f64::max);
    net_straying + (heaviest / lightest - 1.) * spread
}

/// A unit direction every normal of the patch whose u-major net of `shape` is `net`, of positive
/// weights, is within the returned angle of; an angle of `PI` where the net does not bound them.
///
/// `S_u` is a sum, with weights of at least zero, of the differences from each control point to
/// each one in a later row, and `S_v` of those to each one in a later column; where every weight is
/// the same, of the differences between neighbours alone. Their cross product, the normal, is
/// within the angle [`crossed`] gives of their headings' cross product.
fn net_normals(net: &[Homogeneous<Vector3>], [rows, cols]: [usize; 2]) -> (Vector3, f64) {
    let unbounded = (Vector3::ZERO, PI);
    let points = net.iter().map(Homogeneous::point).collect::<Vec<_>>();
    let at = |i: usize, j: usize| points[i * cols + j];
    let even = net.iter().map(|q| q.weight).all_equal();
    let along_u = pairs(rows, even).flat_map(|(i, k)| {
        (0..cols)
            .cartesian_product(0..cols)
            .filter(move |&(j, l)| !even || j == l)
            .map(move |(j, l)| at(k, l) - at(i, j))
    });
    let along_v = pairs(cols, even).flat_map(|(j, l)| {
        (0..rows)
            .cartesian_product(0..rows)
            .filter(move |&(i, k)| !even || i == k)
            .map(move |(i, k)| at(k, l) - at(i, j))
    });
    match (cone(along_u), cone(along_v)) {
        (Some((a, alpha)), Some((b, beta))) => crossed(a, alpha, b, beta).unwrap_or(unbounded),
        _ => unbounded,
    }
}

/// The pairs of indices below `count`, the first before the second: next to each other only where
/// `neighbours`.
fn pairs(count: usize, neighbours: bool) -> impl Iterator<Item = (usize, usize)> {
    (0..count)
        .array_combinations()
        .map(|[a, b]| (a, b))
        .filter(move |&(a, b)| !neighbours || b == a + 1)
}

/// The unit direction that `directions`, unit or not, are about, and the most angle any makes with
/// it; `None` where that is a right angle or more, or there is no direction. Zero vectors add
/// nothing.
pub fn cone(directions: impl Iterator<Item = Vector3>) -> Option<(Vector3, f64)> {
    let units = directions
        .filter(|d| *d != Vector3::ZERO)
        .map(cone_unit)
        .collect::<Option<Vec<_>>>()?;
    let heading = cone_unit(units.iter().sum::<Vector3>())?;
    let spread = units
        .iter()
        .map(|d| real::acos(d.dot(heading).clamp(-1., 1.)))
        .fold(0., f64::max);
    (spread < FRAC_PI_2).then_some((heading, spread))
}

/// The unit direction of `a × b`, and the most angle `x × y` makes with it for any unit `x` within
/// `alpha` of `a` and `y` within `beta` of `b`; `None` where that is not bounded.
///
/// `|x - a|` is at most `2 sin(alpha / 2)`, so `|x × y - a × b|` is at most the sum of that and
/// `y`'s, which turns `a × b` by at most the arcsine of it over `|a × b|`.
fn crossed(a: Vector3, alpha: f64, b: Vector3, beta: f64) -> Option<(Vector3, f64)> {
    let across = a.cross(b);
    let size = across.length();
    let off = 2. * real::sin(alpha.min(PI) / 2.) + 2. * real::sin(beta.min(PI) / 2.);
    (off < size).then(|| (across / size, real::asin(off / size)))
}

/// The point of `triangle` nearest `p`, as weights on its corners, and how much nearer `p` the
/// triangle could be than that point.
#[inline]
fn nearest_on_triangle(p: &Point3, triangle: &[Point3; 3]) -> ([f64; 3], f64) {
    let [a, b, c] = triangle;
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0. && d2 <= 0. {
        return ([1., 0., 0.], 0.);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0. && d4 <= d3 {
        return ([0., 1., 0.], 0.);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0. && d1 >= 0. && d3 <= 0. && d1 - d3 > 0. {
        let v = d1 / (d1 - d3);
        return ([1. - v, v, 0.], 0.);
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0. && d5 <= d6 {
        return ([0., 0., 1.], 0.);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0. && d2 >= 0. && d6 <= 0. && d2 - d6 > 0. {
        let w = d2 / (d2 - d6);
        return ([1. - w, 0., w], 0.);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0. && d4 - d3 >= 0. && d5 - d6 >= 0. && (d4 - d3) + (d5 - d6) > 0. {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return ([0., 1. - w, w], 0.);
    }
    let total = va + vb + vc;
    if ab.cross(ac).length_squared() > FLAT_TRIANGLE * ab.length_squared() * ac.length_squared() {
        let (v, w) = (vb / total, vc / total);
        return ([1. - v - w, v, w], 0.);
    }
    // A triangle with next to no area: the nearest point of its sides, which no point of the
    // triangle is further from than its inradius.
    let inradius = ab.cross(ac).length() / (ab.length() + (c - b).length() + ac.length());
    let weights = [(0, 1), (1, 2), (0, 2)]
        .map(|(from, to)| {
            let along = along_segment(&[triangle[from], triangle[to]], *p);
            let mut weights = [0.; 3];
            weights[from] = 1. - along;
            weights[to] = along;
            let point = a * weights[0] + b * weights[1] + c * weights[2];
            ((point - p).length(), weights)
        })
        .into_iter()
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map_or([1., 0., 0.], |(_, weights)| weights);
    (weights, inradius)
}

/// The square of the sine of the angle between two sides of a triangle below which it has next to
/// no area.
const FLAT_TRIANGLE: f64 = 1e-12;

#[cfg(test)]
mod tests {
    use golf_spaces::Vector2;

    use super::*;
    use crate::nurbs::KnotVector;

    #[test]
    fn a_part_is_beyond_a_distance_along_a_direction_only_where_its_net_is() {
        for offset in [Vector3::ZERO, Vector3::splat(1e6)] {
            let shape = [3, 2];
            let net = (0..3)
                .flat_map(|i| (0..2).map(move |j| Point3::new(i as f64 / 2., j as f64, 0.)))
                .map(|point| Homogeneous::new(point + offset, 1.))
                .collect::<Vec<_>>();
            let leaf = net_leaf(&net, shape, Point2::ZERO, Point2::ONE);
            let part = LeafNet { leaf, net, shape };
            let above = Point3::new(0.5, 0.5, 1.) + offset;
            let error = rounding::over(5, rounding::size_of([above]));
            assert!(part.beyond(&above, -Vector3::Z, 1. - 2. * error));
            assert!(!part.beyond(&above, -Vector3::Z, 1. - error / 2.));
            assert!(!part.beyond(&above, Vector3::Z, 0.));
        }
    }

    /// A rational bicubic-by-quadratic surface with three spans each way and a wavy net.
    fn wavy() -> NurbsSurface {
        let points = (0..6)
            .flat_map(|i| {
                (0..5).map(move |j| {
                    let (x, y) = (i as f64, j as f64);
                    Point3::new(2. * x, y, (real::sin(x * 1.3) + real::cos(y * 0.7)) * 1.5)
                })
            })
            .collect();
        let weights = (0..6)
            .flat_map(|i| (0..5).map(move |j| 1. + 0.3 * ((i + j) % 3) as f64))
            .collect();
        NurbsSurface::new(
            KnotVector::new(vec![0., 0., 0., 0., 1., 2., 3., 3., 3., 3.], 3, false).expect("valid"),
            KnotVector::new(vec![0., 0., 0., 1., 2., 3., 3., 3.], 2, false).expect("valid"),
            points,
            Some(weights),
        )
        .expect("a degree 3 by 2 surface with matching knots is valid")
    }

    /// Points at a 13 by 13 grid over the rectangle from `lo` to `hi`, sides included.
    fn grid(surface: &NurbsSurface, lo: Point2, hi: Point2) -> Vec<Point3> {
        (0..=12)
            .cartesian_product(0..=12)
            .map(|(i, j)| lo + (hi - lo) * Vector2::new(i as f64 / 12., j as f64 / 12.))
            .map(|uv| surface.point(uv))
            .collect()
    }

    #[test]
    fn a_nurbs_surface_is_cut_until_each_leaf_meets_the_limits() {
        /// Leaves of the wavy surface's nine patches cut to the limits.
        const LEAVES: usize = 20;
        let hierarchy = wavy().quad_hierarchy(&NURBS_SURFACE_LIMITS);
        assert_eq!(hierarchy.len(), LEAVES, "Expected {LEAVES} leaves");
        let uneven = (0..hierarchy.len())
            .map(|k| hierarchy.leaf(k))
            .filter(|leaf| !NURBS_SURFACE_LIMITS.met_by(leaf))
            .collect::<Vec<_>>();
        assert_eq!(uneven, Vec::new());
    }

    #[test]
    fn every_leaf_box_holds_its_leaf() {
        /// How far outside its box a point on a box's side may be found, by rounding.
        const ON_SIDE: f64 = 1e-9;
        let surface = wavy();
        let hierarchy = surface.quad_hierarchy(&NURBS_SURFACE_LIMITS);
        let outside = (0..hierarchy.len())
            .flat_map(|k| {
                let leaf = hierarchy.leaf(k);
                let aabb = hierarchy.bvh().aabb(k);
                grid(&surface, leaf.lo, leaf.hi)
                    .into_iter()
                    .filter(move |p| aabb.gap(p) > ON_SIDE)
            })
            .count();
        assert_eq!(outside, 0);
    }

    /// No point of a leaf, or of a quarter of one split from its net, is nearer a point than its
    /// bound says.
    #[test]
    fn a_leaf_and_its_quarters_are_no_nearer_than_their_bounds() {
        /// How far a bound may be above the nearest of the points sampled from it, by rounding.
        const ROUNDING: f64 = 1e-12;
        let surface = wavy();
        let hierarchy = surface.quad_hierarchy(&NURBS_SURFACE_LIMITS);
        let points = (0..6)
            .flat_map(|i| (0..4).flat_map(move |j| (0..4).map(move |k| (i, j, k))))
            .map(|(i, j, k)| {
                Point3::new(
                    2.5 * i as f64 - 1.,
                    1.5 * j as f64 - 0.5,
                    2. * k as f64 - 3.,
                )
            })
            .collect::<Vec<_>>();
        let above = (0..hierarchy.len())
            .flat_map(|k| {
                let net = hierarchy.net(k).expect("a NURBS leaf keeps its net");
                let quarters = net.quarters().map(|quarter| quarter.leaf);
                std::iter::once(net.leaf).chain(quarters)
            })
            .flat_map(|leaf| {
                let samples = grid(&surface, leaf.lo, leaf.hi);
                points
                    .iter()
                    .filter(move |p| {
                        let nearest = samples
                            .iter()
                            .map(|q| (q - **p).length())
                            .fold(f64::INFINITY, f64::min);
                        leaf.nearest_possible(p) > nearest + ROUNDING
                    })
                    .collect::<Vec<_>>()
            })
            .count();
        assert_eq!(above, 0);
    }

    #[test]
    fn a_part_split_from_a_leafs_net_is_the_leafs_surface_over_the_part() {
        /// How far a corner split from a net may be from the surface's point, by rounding.
        const ROUNDING: f64 = 1e-12;
        let surface = wavy();
        let hierarchy = surface.quad_hierarchy(&NURBS_SURFACE_LIMITS);
        let net = hierarchy.net(0).expect("a NURBS leaf keeps its net");
        let (lo, hi) = (net.leaf.lo, net.leaf.hi);
        let (a, b) = (
            lo + (hi - lo) * Vector2::new(0.25, 0.1),
            lo + (hi - lo) * Vector2::new(0.6, 0.8),
        );
        let part = net.part(a, b);
        let expected =
            [a, Point2::new(b.x, a.y), Point2::new(a.x, b.y), b].map(|uv| surface.point(uv));
        let apart = part
            .corners
            .iter()
            .zip(expected)
            .map(|(c, e)| (c - e).length())
            .fold(0., f64::max);
        assert!(apart <= ROUNDING, "{apart}");
    }

    /// A leaf with no sag, whose normals are bounded by nothing.
    fn flat(lo: Point2, hi: Point2, corners: [Point3; 4]) -> QuadLeaf {
        QuadLeaf {
            lo,
            hi,
            corners,
            bounds: QuadBounds {
                sag: 0.,
                heading: Vector3::Z,
                spread: PI,
            },
        }
    }

    #[test]
    fn a_nonzero_direction_too_short_to_normalize_prevents_a_cone() {
        assert_eq!(
            cone([Vector3::X, Vector3::ZERO].into_iter()),
            Some((Vector3::X, 0.))
        );
        assert_eq!(cone([Vector3::X, Vector3::Y * 1e-200].into_iter()), None);
        assert_eq!(cone([Vector3::X, Vector3::Y * 2e-162].into_iter()), None);
    }

    #[test]
    fn the_bilinear_seed_keeps_its_start_when_the_step_error_reaches_half_a_leaf() {
        let seed = |width| {
            let leaf = flat(
                Point2::ZERO,
                Point2::ONE,
                [
                    Point3::ZERO,
                    Point3::X,
                    Point3::Y * width,
                    Point3::new(1., width, 0.),
                ],
            );
            leaf.bilinear_from(&Point3::new(0.5, width * 0.5, 0.), Point2::ZERO)
                .0
        };
        assert_eq!(seed(2f64.powi(-25)), Point2::splat(0.5));
        assert_eq!(seed(2f64.powi(-27)), Point2::ZERO);
    }

    #[test]
    fn nearby_corners_of_a_translated_leaf_trigger_halving() {
        let pieces = |width| {
            let net = [0., width]
                .into_iter()
                .flat_map(|x| [0., 1.].map(|y| Homogeneous::new(Point3::new(1e6 + x, y, 0.), 1.)))
                .collect::<Vec<_>>();
            leaf_nets(&net, [2, 2], Point2::ZERO, Point2::ONE).len()
        };
        assert_eq!(pieces(0.5e-6), 4);
        assert_eq!(pieces(2e-6), 1);
    }

    #[test]
    fn the_bilinear_patch_finds_a_point_above_it() {
        let leaf = flat(
            Point2::new(0., 0.),
            Point2::new(1., 1.),
            [
                Point3::new(0., 0., 0.),
                Point3::new(4., 0., 0.),
                Point3::new(0., 2., 0.),
                Point3::new(4., 2., 0.),
            ],
        );
        assert_eq!(
            leaf.bilinear_from(&Point3::new(1., 1.5, 3.), Point2::new(0.5, 0.5)),
            (Point2::new(0.25, 0.75), 3.)
        );
    }

    /// A leaf 1e6 from the origin whose diagonals differ in direction by `lift` over a length of
    /// about 1.5.
    fn far_leaf(lift: f64) -> QuadLeaf {
        let far = 1e6;
        flat(
            Point2::ZERO,
            Point2::ONE,
            [
                Point3::new(far, far, 0.),
                Point3::new(far + 1., far, 0.),
                Point3::new(far + 2., far + 1., lift),
                Point3::new(far + 1., far + 1., 0.),
            ],
        )
    }

    #[test]
    fn a_leaf_whose_diagonals_are_parallel_to_the_rounding_of_its_corners_has_no_plane() {
        // The corners' rounding is about 1e-6 here.
        assert_eq!(far_leaf(1e-7).plane_normal(), None);
        let normal = far_leaf(1e-4)
            .plane_normal()
            .expect("diagonals apart by more than rounding");
        assert!(
            (normal - Vector3::new(1., -1., 0.) / 2_f64.sqrt()).length() <= rounding::of(1.),
            "{normal}"
        );
    }

    /// Far along u, a fraction of a narrow leaf is less than the gap between neighbouring values.
    #[test]
    fn seeds_stay_short_of_the_high_sides_of_a_leaf() {
        let leaf = flat(
            Point2::new(1e6, 0.),
            Point2::new(1e6 + 1e-4, 1.),
            [Point3::ZERO; 4],
        );
        assert_eq!(
            leaf.uv(Point2::new(1., 1.)),
            Point2::new((1e6 + 1e-4f64).next_down(), 1f64.next_down())
        );
    }
}
