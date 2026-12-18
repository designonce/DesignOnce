/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where a point is against a curve, how near two curves come, and where they meet, in two
//! dimensions or three, each over a range of the curves' parameters.
//!
//! Lines, circles, ellipses and helices are sinusoids placed by an isometry, and are solved in
//! closed form where the problem has one: a point's nearest point on a line or conic, and where two
//! lines or conics meet. Every other curve, and a helix against anything, is searched by its
//! leaves: its curve's hierarchy ([`CurveHierarchy`](crate::geometry::CurveHierarchy)), or for a
//! track with no curve of its own, leaves built for the search, each part close enough to straight
//! to stand for by its chord, with bounds on how far the curve strays from the chord and which way
//! its tangents point there.

mod analytic;
mod directed;
mod pair;
mod ranged;
mod roots;
mod stationary;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::BinaryHeap;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Matrix2;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::segment_distance;
use golf_spaces::segments_nearest;
use itertools::Itertools;

pub use self::directed::Flattened;
pub use self::directed::LineHit;
pub use self::directed::Seen;
pub use self::directed::line_hits;
pub use self::directed::plane_hits;
pub use self::pair::PivotTouches;
pub use self::pair::pivot_touches;
use self::ranged::Bounded;
pub use self::ranged::Ranged;
pub use self::ranged::leaves_cover_range;
pub use self::ranged::proven_children;
pub(in crate::geometry) use self::stationary::Foot;
pub use self::stationary::at_distance;
pub use self::stationary::extent;
pub use self::stationary::farthest;
pub(in crate::geometry) use self::stationary::farthest_by;
pub use self::stationary::farthest_from;
pub use self::stationary::feet;
pub use self::stationary::stationary;
pub use self::stationary::tangents_through;
use crate::geometry::ChordBounds;
use crate::geometry::ChordLeaf;
use crate::geometry::Curve;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::Sinusoid;
use crate::geometry::SpaceCurve;
use crate::geometry::SpaceCurveRef;
use crate::geometry::Stored;
use crate::geometry::Surface;
use crate::geometry::Umm;
use crate::geometry::edge_graph::UnionFind;

/// Newton steps finding where two leaves come nearest.
const NEWTON_STEPS: usize = 40;
/// Rounds of taking each piece's nearest point to the other's after them.
const ALTERNATIONS: usize = 32;
/// Halvings of a pair of leaves, past which the pair is taken as it is.
const MOST_HALVINGS: usize = 60;
/// The sine of the angle under which two curves meeting are taken to touch rather than cross.
const TOUCHING: f64 = 1e-6;
/// Points along a leaf tested for lying on another, to call them one curve there.
const ALONG_SAMPLES: usize = 5;
/// Points of the stretch between two meetings tested for the curves staying together there, before
/// that is proven.
const STRETCH_SAMPLES: usize = 3;
/// The step, as a share of the parameters' size, below which a search has settled.
const SETTLED: f64 = 1e-15;
/// The share of the curves' size within which a search for their nearest points takes a pair of
/// leaves as no nearer than the best found.
const CLOSEST_SHARE: f64 = 1e-12;
/// How many times the epsilon apart two meetings may be and be one contact.
const ONE_CONTACT: f64 = 2.;

/// A curve in two or three dimensions, as these queries need it.
pub trait Track<V: Coords> {
    /// The point at `u`, in the frame the curve is placed in.
    fn at(&self, u: f64) -> V;
    /// The derivative of [`Self::at`] by `u`.
    fn along(&self, u: f64) -> V;
    /// The point and derivative at `u`, evaluated together.
    fn at_and_along(&self, u: f64) -> (V, V) {
        if let Some((Curve::Nurbs(nurbs), isometry)) = self.curve() {
            let [point, tangent] = nurbs.spline().derivatives::<2>(u - self.origin());
            return (
                isometry.transform_point(point),
                isometry.transform_vector(tangent),
            );
        }
        (self.at(u), self.along(u))
    }
    /// The curve as a sinusoid placed by an isometry, where it is a line, circle, ellipse or helix.
    fn sinusoid(&self) -> Option<(Sinusoid<V>, Rigid<V::Isometry>)>;
    /// Parameters in `(lo, hi)` past which the curve may not be smooth: a NURBS's knots, a
    /// polyline's corners.
    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64>;
    /// The parameter `u` corresponding to the underlying curve's `u = 0`.
    fn origin(&self) -> f64 {
        0.
    }
    /// The curve this one is, placed by an isometry, whose hierarchy its searches read; `None`
    /// where it has none, and its leaves are built for each search.
    fn curve(&self) -> Option<(&Curve<V>, Rigid<V::Isometry>)> {
        None
    }
    /// Whether the curve is straight between its breaks, as a polyline is.
    fn straight_between_breaks(&self) -> bool {
        false
    }
}

/// A curve placed by an isometry: a pcurve in a surface's parameters, or a curve in space.
#[derive(Clone, Copy, Debug)]
pub struct PlacedCurve<'a, V: Coords> {
    /// The curve in its own coordinates.
    pub curve: &'a Curve<V>,
    /// The isometry that places [`curve`](Self::curve).
    pub isometry: Rigid<V::Isometry>,
}

impl<V: Coords> Track<V> for PlacedCurve<'_, V> {
    fn at(&self, u: f64) -> V {
        self.isometry.transform_point(self.curve.point(Umm(u)))
    }

    fn along(&self, u: f64) -> V {
        self.isometry.transform_vector(self.curve.tangent(Umm(u)))
    }

    fn sinusoid(&self) -> Option<(Sinusoid<V>, Rigid<V::Isometry>)> {
        self.curve.sinusoid().map(|s| (s, self.isometry))
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        self.curve.interior_breaks(lo, hi)
    }

    fn curve(&self) -> Option<(&Curve<V>, Rigid<V::Isometry>)> {
        Some((self.curve, self.isometry))
    }

    fn straight_between_breaks(&self) -> bool {
        matches!(self.curve, Curve::Polyline(_))
    }
}

impl Track<Vector2> for Pcurve {
    fn at(&self, u: f64) -> Vector2 {
        self.point(Umm(u)).0
    }

    fn along(&self, u: f64) -> Vector2 {
        self.tangent(Umm(u))
    }

    fn origin(&self) -> f64 {
        self.origin()
    }

    fn sinusoid(&self) -> Option<(Sinusoid<Vector2>, Rigid<golf_spaces::Isometry2>)> {
        self.curve().sinusoid().map(|s| (s, self.isometry()))
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        let origin = self.origin();
        placed(self.curve(), self.isometry())
            .breaks(lo - origin, hi - origin)
            .into_iter()
            .map(|t| t + origin)
            .collect()
    }

    fn curve(&self) -> Option<(&Curve<Vector2>, Rigid<golf_spaces::Isometry2>)> {
        Some((self.curve(), self.isometry()))
    }

    fn straight_between_breaks(&self) -> bool {
        matches!(self.curve(), Curve::Polyline(_))
    }
}

/// A pcurve raised through a placed surface onto it.
#[derive(Clone, Copy, Debug)]
pub struct Raised<'a, S = std::sync::Arc<Surface>> {
    /// The placed surface the pcurve lies on.
    pub surface: &'a Placed<Surface, S>,
    /// The curve in the surface's parameters.
    pub pcurve: &'a Pcurve,
}

impl<S: Stored<Surface>> Raised<'_, S> {
    /// The curve as a free curve over the pcurve's span, with the same `u`, placed in space, where
    /// it is exactly one: a straight pcurve along a loft's section of a line or an arc, or along
    /// `v` from its first section to its last, or along `u` or `v` of a NURBS surface. `None`
    /// otherwise.
    pub fn as_free(&self) -> Option<(Curve<Vector3>, golf_spaces::Rigid<Isometry3>)> {
        let (start, velocity) = self.pcurve.straight()?;
        let (curve, isometry) = match self.surface.as_geometry() {
            Surface::Loft(loft) => loft.straight(start, velocity, self.pcurve.span())?,
            Surface::Nurbs(nurbs) => (
                nurbs.straight(start, velocity, self.pcurve.span())?,
                Isometry3::IDENTITY,
            ),
            _ => return None,
        };
        Some((
            curve,
            self.surface
                .isometry
                .compose(golf_spaces::Rigid::new(isometry).ok()?)
                .ok()?,
        ))
    }
}

impl<S: Stored<Surface>> Track<Vector3> for Raised<'_, S> {
    fn at(&self, u: f64) -> Vector3 {
        self.surface.isometry * self.surface.as_geometry().point(self.pcurve.point(Umm(u)))
    }

    fn along(&self, u: f64) -> Vector3 {
        let [su, sv] = self
            .surface
            .as_geometry()
            .derivatives(self.pcurve.point(Umm(u)));
        let d = self.pcurve.tangent(Umm(u));
        self.surface.isometry.rotation() * (su * d.x + sv * d.y)
    }

    fn origin(&self) -> f64 {
        self.pcurve.origin()
    }

    /// On a plane, a line, circle or ellipse in its parameters. On a cylinder, cone, sphere or
    /// torus, a line along `u`, a circle round the axis, or along `v`: a line on a cylinder or a
    /// cone, a circle round the centre of a sphere or round the middle of a torus's tube. On a
    /// sweep, a line along `v` where [`Sweep::along_v`](crate::geometry::Sweep::along_v) gives
    /// the curve there: a circle or circular helix. On a helicoid that does not drift, a line
    /// along `u`, a circular helix ([`Helicoid::along_u`](crate::geometry::Helicoid::along_u)).
    fn sinusoid(&self) -> Option<(Sinusoid<Vector3>, Rigid<Isometry3>)> {
        let (pcurve, placed) = (self.pcurve, self.surface.isometry);
        let up = |v: Vector2| Vector3::new(v.x, v.y, 0.);
        match self.surface.as_geometry() {
            Surface::Sweep(sweep) => {
                let Curve::Line(line) = pcurve.curve() else {
                    return None;
                };
                let (0, u) = pcurve.iso()? else {
                    return None;
                };
                let origin = Umm(pcurve.origin());
                let (start, d) = (pcurve.point(origin), pcurve.tangent(origin));
                let (path, at) = sweep.along_v(u)?;
                let (wave, offset) = path.along(start.v(), d.y, line.length()).ok()?;
                let at = at.translated(at.rotation() * offset).ok()?;
                Some((wave, placed.compose(at).ok()?))
            }
            Surface::Helicoid(helicoid) => {
                let Curve::Line(line) = pcurve.curve() else {
                    return None;
                };
                let (1, v) = pcurve.iso()? else {
                    return None;
                };
                let origin = Umm(pcurve.origin());
                let (start, d) = (pcurve.point(origin), pcurve.tangent(origin));
                let (helix, at) = helicoid.along_u(v)?;
                let (wave, offset) = helix.along(start.u(), d.x, line.length()).ok()?;
                let at = at.translated(at.rotation() * offset).ok()?;
                Some((wave, placed.compose(at).ok()?))
            }
            Surface::Plane(_) => {
                let flat = pcurve.curve().sinusoid()?;
                let s = Sinusoid::new(
                    up(flat.d()),
                    up(flat.a()),
                    up(flat.b()),
                    flat.omega(),
                    flat.span(),
                )
                .ok()?;
                let isometry = pcurve.isometry();
                let shift = isometry.translation();
                let turn = Rotation3::from_axis_angle(Vector3::Z, isometry.rotation().angle());
                Some((
                    s,
                    placed
                        .compose(
                            golf_spaces::Rigid::new(Isometry3::from_parts(up(shift), turn)).ok()?,
                        )
                        .ok()?,
                ))
            }
            surface @ (Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Sphere(_)
            | Surface::Torus(_)) => {
                let Curve::Line(line) = pcurve.curve() else {
                    return None;
                };
                let origin = Umm(pcurve.origin());
                let start = pcurve.point(origin);
                let d = pcurve.tangent(origin);
                let (fixed, _) = pcurve.iso()?;
                // The rate along the parameter that is not fixed, with its sign.
                let rate = d.length() * d[1 - fixed].signum();
                let (p, [_, along_v]) = surface.point_and_derivatives(start);
                let span = line.length();
                let about = |centre: Vector3| {
                    placed
                        .compose(Rigid::new(Isometry3::from_translation(centre)).ok()?)
                        .ok()
                };
                // Round the circle of `radius` about `centre` that `v` runs along, `v` its length.
                let round_v = |radius: f64, centre: Vector3| {
                    let s = Sinusoid::new(
                        Vector3::ZERO,
                        p - centre,
                        along_v * radius * rate.signum(),
                        rate.abs() / radius,
                        span,
                    )
                    .ok()?;
                    Some((s, about(centre)?))
                };
                match fixed {
                    // Round the axis at the start's height, one way or the other.
                    1 => {
                        let s = Sinusoid::new(
                            Vector3::ZERO,
                            Vector3::new(p.x, p.y, 0.),
                            Vector3::new(-p.y, p.x, 0.) * rate.signum(),
                            rate.abs() / crate::geometry::domain::u_per_radian(surface)?,
                            span,
                        )
                        .ok()?;
                        Some((s, about(Vector3::new(0., 0., p.z))?))
                    }
                    _ => match surface {
                        // Along the straight line of the surface through the start.
                        Surface::Cylinder(_) | Surface::Cone(_) => {
                            let s = Sinusoid::new(
                                along_v * rate,
                                Vector3::ZERO,
                                Vector3::ZERO,
                                0.,
                                span,
                            )
                            .ok()?;
                            Some((s, about(p)?))
                        }
                        Surface::Sphere(s) => round_v(s.radius(), Vector3::ZERO),
                        Surface::Torus(t) => {
                            let (sin, cos) = real::sin_cos(start.0.x / t.major_radius());
                            round_v(
                                t.minor_radius(),
                                Vector3::new(cos, sin, 0.) * t.major_radius(),
                            )
                        }
                        _ => None,
                    },
                }
            }
            _ => None,
        }
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        self.pcurve.breaks(lo, hi)
    }

    fn straight_between_breaks(&self) -> bool {
        matches!(self.surface.as_geometry(), Surface::Plane(_))
            && matches!(self.pcurve.curve(), Curve::Polyline(_))
    }
}

impl Track<Vector3> for SpaceCurveRef<'_> {
    fn at(&self, u: f64) -> Vector3 {
        self.point(Umm(u))
    }

    fn along(&self, u: f64) -> Vector3 {
        self.tangent(Umm(u))
    }

    fn origin(&self) -> f64 {
        match self {
            SpaceCurveRef::OnSurface { pcurve, .. } if pcurve.origin() != 0. => pcurve.origin(),
            _ => 0.,
        }
    }

    fn sinusoid(&self) -> Option<(Sinusoid<Vector3>, Rigid<Isometry3>)> {
        match self {
            SpaceCurveRef::Free(c) => c.geometry.sinusoid().map(|s| (s, c.isometry)),
            SpaceCurveRef::OnSurface {
                free: Some(c),
                pcurve,
                ..
            } if pcurve.origin() == 0. => c.geometry.sinusoid().map(|s| (s, c.isometry)),
            SpaceCurveRef::OnSurface {
                surface, pcurve, ..
            } => Raised { surface, pcurve }.sinusoid(),
        }
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        match self {
            SpaceCurveRef::Free(c) => placed(c.geometry, c.isometry).breaks(lo, hi),
            SpaceCurveRef::OnSurface {
                free: Some(c),
                pcurve,
                ..
            } if pcurve.origin() == 0. => placed(c.geometry, c.isometry).breaks(lo, hi),
            SpaceCurveRef::OnSurface { pcurve, .. } => pcurve.breaks(lo, hi),
        }
    }

    fn curve(&self) -> Option<(&Curve<Vector3>, Rigid<Isometry3>)> {
        match self {
            SpaceCurveRef::Free(c) => Some((c.geometry, c.isometry)),
            SpaceCurveRef::OnSurface {
                free: Some(c),
                pcurve,
                ..
            } if pcurve.origin() == 0. => Some((c.geometry, c.isometry)),
            SpaceCurveRef::OnSurface { .. } => None,
        }
    }

    fn straight_between_breaks(&self) -> bool {
        matches!(self, SpaceCurveRef::Free(c) if matches!(c.geometry, Curve::Polyline(_)))
    }
}

impl Track<Vector3> for SpaceCurve {
    fn at(&self, u: f64) -> Vector3 {
        self.point(Umm(u))
    }
    fn along(&self, u: f64) -> Vector3 {
        self.tangent(Umm(u))
    }
    fn origin(&self) -> f64 {
        self.borrowed().origin()
    }
    fn sinusoid(&self) -> Option<(Sinusoid<Vector3>, Rigid<Isometry3>)> {
        self.borrowed().sinusoid()
    }
    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        self.borrowed().breaks(lo, hi)
    }
    fn curve(&self) -> Option<(&Curve<Vector3>, Rigid<Isometry3>)> {
        match self {
            SpaceCurve::Free(c) => Some((&c.geometry, c.isometry)),
            SpaceCurve::OnSurface {
                free: Some(c),
                pcurve,
                ..
            } if pcurve.origin() == 0. => Some((&c.geometry, c.isometry)),
            SpaceCurve::OnSurface { .. } => None,
        }
    }

    fn straight_between_breaks(&self) -> bool {
        self.borrowed().straight_between_breaks()
    }
}

/// The curve placed by `isometry`, as a [`PlacedCurve`].
pub fn placed<V: Coords>(curve: &Curve<V>, isometry: Rigid<V::Isometry>) -> PlacedCurve<'_, V> {
    PlacedCurve { curve, isometry }
}

/// The point of a curve nearest a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nearest<V> {
    /// The curve's parameter at the nearest point.
    pub u: f64,
    /// The nearest point on the curve.
    pub point: V,
    /// The distance from the point to the curve, in the units of `V`: millimetres in space.
    pub distance: f64,
}

impl<V: Coords, T: Track<V>> Ranged<'_, V, T> {
    /// The point of the curve over the range nearest `p`.
    pub fn nearest(&self, p: V) -> Nearest<V> {
        let (lo, hi) = self.range;
        let curve = self.track();
        let at = |u: f64| nearest_at(curve, u, p);
        if let Some(candidates) = analytic::nearest_candidates(curve, lo, hi, p) {
            return candidates.into_iter().map(at).fold(at(lo), nearer);
        }
        let best = nearer(at(lo), at(hi));
        let candidates = self.near(p, best.distance);
        nearest_on_leaves(&self.bounded, candidates, p, best)
    }

    fn near_within_range(
        &self,
        (lo, hi): (f64, f64),
        p: V,
        reach: f64,
    ) -> impl Iterator<Item = ChordLeaf<V>> + '_ {
        self.near(p, reach).into_iter().filter_map(move |leaf| {
            let (from, to) = (leaf.domain.0.max(lo), leaf.domain.1.min(hi));
            match (from, to) == leaf.domain {
                true => Some(leaf),
                false => (from < to).then(|| self.bounded.part(&leaf, (from, to))),
            }
        })
    }

    fn nearest_within_range(&self, within: (f64, f64), p: V) -> Nearest<V> {
        let (lo, hi) = (within.0.min(within.1), within.0.max(within.1));
        let curve = self.track();
        let at = |u: f64| nearest_at(curve, u, p);
        if let Some(candidates) = analytic::nearest_candidates(curve, lo, hi, p) {
            return candidates.into_iter().map(at).fold(at(lo), nearer);
        }
        let best = nearer(at(lo), at(hi));
        let parts = self.near_within_range((lo, hi), p, best.distance);
        nearest_on_leaves(&self.bounded, parts, p, best)
    }

    fn is_within_range(&self, within: (f64, f64), p: V, epsilon: f64) -> bool {
        let (lo, hi) = (within.0.min(within.1), within.0.max(within.1));
        let curve = self.track();
        let at = |u: f64| nearest_at(curve, u, p);
        if let Some(candidates) = analytic::nearest_candidates(curve, lo, hi, p) {
            return at(lo).distance <= epsilon
                || candidates.into_iter().any(|u| at(u).distance <= epsilon);
        }
        let best = nearer(at(lo), at(hi));
        if best.distance <= epsilon {
            return true;
        }
        let parts = self.near_within_range((lo, hi), p, epsilon);
        nearest_on_leaves_within(&self.bounded, parts, p, best, epsilon, Some(epsilon)).distance
            <= epsilon
    }

    /// The parameter of the point of the curve over the range within `epsilon` of `p`, where there
    /// is one.
    pub fn on(&self, p: V, epsilon: f64) -> Option<f64> {
        let (lo, hi) = self.range;
        let curve = self.track();
        let at = |u: f64| nearest_at(curve, u, p);
        if let Some(candidates) = analytic::nearest_candidates(curve, lo, hi, p) {
            let found = candidates.into_iter().map(at).fold(at(lo), nearer);
            return (found.distance <= epsilon).then_some(found.u);
        }
        let best = nearer(at(lo), at(hi));
        let limit = best.distance.min(epsilon);
        let candidates = self.near(p, limit);
        if candidates.is_empty() {
            return (best.distance <= epsilon).then_some(best.u);
        }
        let found = nearest_on_leaves_within(&self.bounded, candidates, p, best, epsilon, None);
        (found.distance <= epsilon).then_some(found.u)
    }

    /// Whether the curve over its range comes within `epsilon` of `p`, returning immediately as
    /// soon as any witness point within `epsilon` is found.
    pub fn is_within(&self, p: V, epsilon: f64) -> bool {
        let (lo, hi) = self.range;
        let curve = self.track();
        let at = |u: f64| nearest_at(curve, u, p);
        if let Some(candidates) = analytic::nearest_candidates(curve, lo, hi, p) {
            return at(lo).distance <= epsilon
                || candidates.into_iter().any(|u| at(u).distance <= epsilon);
        }
        let best = nearer(at(lo), at(hi));
        if best.distance <= epsilon {
            return true;
        }
        let candidates = self.near(p, epsilon);
        if candidates.is_empty() {
            return false;
        }
        nearest_on_leaves_within(&self.bounded, candidates, p, best, epsilon, Some(epsilon))
            .distance
            <= epsilon
    }
}

/// The point of `curve` over `range` nearest `p`.
pub fn nearest<V: Coords>(curve: &impl Track<V>, range: (f64, f64), p: V) -> Nearest<V> {
    Ranged::new(curve, range).nearest(p)
}

/// The parameter of the point of `curve` over `range` within `epsilon` of `p`, where there is one.
pub fn on<V: Coords>(curve: &impl Track<V>, range: (f64, f64), p: V, epsilon: f64) -> Option<f64> {
    Ranged::new(curve, range).on(p, epsilon)
}

/// The leaves of `curve` over `range`, in order along it, each cut to the range.
pub(in crate::geometry) fn leaves<V: Coords>(
    curve: &impl Track<V>,
    range: (f64, f64),
) -> Vec<ChordLeaf<V>> {
    Ranged::new(curve, range).leaves().to_vec()
}

/// `leaf`, of `curve`, halved at the middle of its range.
pub(in crate::geometry) fn halves<V: Coords>(
    curve: &impl Track<V>,
    leaf: &ChordLeaf<V>,
) -> [ChordLeaf<V>; 2] {
    Bounded::new(curve, leaf.domain).halves(leaf)
}

/// Whether `curve` over `range` may come within `distance` of `p`: for a line or conic, whether
/// its nearest point does, to rounding, and otherwise whether the box of one of its leaves does.
pub fn near<V: Coords>(curve: &impl Track<V>, range: (f64, f64), p: V, distance: f64) -> bool {
    Ranged::new(curve, range).comes_within(p, distance)
}

/// The stretches of `range`, increasing and apart, of the leaves of `curve` whose boxes grown by
/// `by`, moved by `into` into the frame of `near`, overlap a box of `near` for which `close` holds,
/// given the box's index, the leaf's chord's ends there and how far the leaf strays from its chord.
pub fn stretches_near<V: Coords>(
    curve: &impl Track<V>,
    range: (f64, f64),
    near: &Bvh<V>,
    into: &Rigid<V::Isometry>,
    by: f64,
    close: impl Fn(usize, [V; 2], f64) -> bool,
) -> Vec<(f64, f64)> {
    let mut stretches: Vec<(f64, f64)> = Vec::new();
    let ranged = Ranged::new(curve, range);
    for leaf in ranged.leaves() {
        let ends = leaf.ends.map(|p| into.transform_point(p));
        let grown = Aabb::around(ends.into_iter()).grown(leaf.bounds.sag + by);
        let found = near.find(|b| b.overlaps(&grown), |i| close(i, ends, leaf.bounds.sag));
        if found.is_none() {
            continue;
        }
        match stretches.last_mut() {
            Some(last) if last.1 >= leaf.domain.0 => last.1 = last.1.max(leaf.domain.1),
            _ => stretches.push(leaf.domain),
        }
    }
    stretches
}

/// The nearer of two points of a curve.
fn nearer<V: Coords>(a: Nearest<V>, b: Nearest<V>) -> Nearest<V> {
    match b.distance < a.distance {
        true => b,
        false => a,
    }
}

/// The point of `curve` at `u`, and its distance from `p`.
fn nearest_at<V: Coords>(curve: &impl Track<V>, u: f64, p: V) -> Nearest<V> {
    let point = curve.at(u);
    Nearest {
        u,
        point,
        distance: point.distance(p),
    }
}

/// Halvings of a leaf, past which the nearest point is taken from it as it is.
const NEAREST_HALVINGS: usize = 40;
/// The share of the distance and the leaf's chord by which a leaf must be able to come nearer than
/// the best point found to be searched.
const NEARER_SHARE: f64 = 1e-12;

/// A leaf that could hold a point nearer than the best found, ordered for a search by how near
/// it can come.
struct Candidate<V: Coords> {
    leaf: ChordLeaf<V>,
    below: f64,
    depth: usize,
}

impl<V: Coords> Candidate<V> {
    fn new(leaf: ChordLeaf<V>, p: V, depth: usize) -> Self {
        let below = (segment_distance(&leaf.ends, p) - leaf.bounds.sag).max(0.);
        Self { leaf, below, depth }
    }
}

impl<V: Coords> PartialEq for Candidate<V> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl<V: Coords> Eq for Candidate<V> {}

impl<V: Coords> PartialOrd for Candidate<V> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<V: Coords> Ord for Candidate<V> {
    /// The nearer leaf is the greater, so that a max-heap gives it first; ties go to the lower
    /// leaf, so that the order does not depend on how the heap is built.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .below
            .total_cmp(&self.below)
            .then(other.leaf.domain.0.total_cmp(&self.leaf.domain.0))
    }
}

/// The point of `curve` on `leaves` nearest `p`, or `best` where none is nearer by more than
/// [`NEARER_SHARE`] of the distance and the leaf's chord. A leaf along which the distance may stop
/// falling or rising more than once is halved until it cannot.
fn nearest_on_leaves<V: Coords, T: Track<V>>(
    bounded: &Bounded<'_, V, T>,
    leaves: impl IntoIterator<Item = ChordLeaf<V>>,
    p: V,
    best: Nearest<V>,
) -> Nearest<V> {
    nearest_on_leaves_within(bounded, leaves, p, best, f64::INFINITY, None)
}

/// [`nearest_on_leaves`], pruning leaves whose distance lower bound exceeds `cap` and stopping
/// early once `best.distance <= stop_at` when `stop_at` is `Some`.
fn nearest_on_leaves_within<V: Coords, T: Track<V>>(
    bounded: &Bounded<'_, V, T>,
    leaves: impl IntoIterator<Item = ChordLeaf<V>>,
    p: V,
    mut best: Nearest<V>,
    cap: f64,
    stop_at: Option<f64>,
) -> Nearest<V> {
    let curve = bounded.track;
    let mut pending = leaves
        .into_iter()
        .map(|leaf| Candidate::new(leaf, p, 0))
        .filter(|c| c.below <= cap && c.below < best.distance)
        .collect::<BinaryHeap<_>>();
    while let Some(c) = pending.pop() {
        if stop_at.is_some_and(|t| best.distance <= t) {
            break;
        }
        if c.below > cap || c.below >= best.distance {
            break;
        }
        if let Some(t) = stop_at {
            if c.leaf.ends[0].distance(p) <= t {
                return Nearest {
                    u: c.leaf.domain.0,
                    point: c.leaf.ends[0],
                    distance: c.leaf.ends[0].distance(p),
                };
            }
            if c.leaf.ends[1].distance(p) <= t {
                return Nearest {
                    u: c.leaf.domain.1,
                    point: c.leaf.ends[1],
                    distance: c.leaf.ends[1].distance(p),
                };
            }
            let mid = nearest_at(curve, (c.leaf.domain.0 + c.leaf.domain.1) * 0.5, p);
            best = nearer(best, mid);
            if best.distance <= t {
                break;
            }
        }
        if c.below >= best.distance - NEARER_SHARE * (best.distance + c.leaf.chord()) {
            continue;
        }
        if c.depth == NEAREST_HALVINGS || bounded.turns_at_most_once(&c.leaf, p) {
            best = nearer(best, nearest_at(curve, leaf_nearest(curve, &c.leaf, p), p));
            continue;
        }
        let halves = bounded.halves(&c.leaf);
        best = nearer(best, nearest_at(curve, halves[0].domain.1, p));
        if stop_at.is_some_and(|t| best.distance <= t) {
            break;
        }
        pending.extend(
            halves
                .into_iter()
                .map(|half| Candidate::new(half, p, c.depth + 1))
                .filter(|h| h.below <= cap && h.below < best.distance),
        );
    }
    best
}

/// The distance from `p` to `curve` over `leaf`: in closed form for a line or conic, including
/// pole-free piecewise-monotone [`Map::Turning`] and [`Map::Angle`] reparameterizations of one.
pub(in crate::geometry) fn leaf_distance<V: Coords>(
    curve: &impl Track<V>,
    leaf: &ChordLeaf<V>,
    p: V,
) -> f64 {
    let (lo, hi) = leaf.domain;
    let at = |u: f64| nearest_at(curve, u, p);
    if let Some(candidates) = analytic::nearest_candidates(curve, lo, hi, p) {
        return candidates.into_iter().map(at).fold(at(lo), nearer).distance;
    }
    if let Some((Curve::Mapped(m), iso)) = curve.curve()
        && matches!(
            m.map(),
            crate::geometry::Map::Turning(_) | crate::geometry::Map::Angle(_)
        )
    {
        let origin = curve.origin();
        let (u0, u1) = (lo - origin, hi - origin);
        if let Some((s_lo, s_hi)) = m.map().certified_range_over(u0, u1) {
            let inner = placed(m.shape(), iso);
            if let Some(candidates) = analytic::nearest_candidates(&inner, s_lo, s_hi, p) {
                return candidates
                    .into_iter()
                    .map(|s| inner.at(s).distance(p))
                    .fold(inner.at(s_lo).distance(p), f64::min);
            }
        }
    }
    searched_distance(curve, leaf, p)
}

/// [`leaf_distance`] by halving the leaf, for any curve.
fn searched_distance<V: Coords>(curve: &impl Track<V>, leaf: &ChordLeaf<V>, p: V) -> f64 {
    let (lo, hi) = leaf.domain;
    let ends = nearer(nearest_at(curve, lo, p), nearest_at(curve, hi, p));
    nearest_on_leaves(&Bounded::new(curve, leaf.domain), [*leaf], p, ends).distance
}

/// Steps of regula falsi placing where the distance stops falling along a leaf.
const FALSI_STEPS: usize = 60;

/// The parameter on `leaf` nearest `p`, where the distance stops falling or rising along it at
/// most once: where its slope changes from falling to rising, or else the nearer end.
fn leaf_nearest<V: Coords>(curve: &impl Track<V>, leaf: &ChordLeaf<V>, p: V) -> f64 {
    let (lo, hi) = leaf.domain;
    let slope = |u: f64| {
        let (point, tangent) = curve.at_and_along(u);
        (point - p).dot(tangent)
    };
    let distance = |u: f64| curve.at(u).distance_squared(p);
    let (at_lo, at_hi) = (distance(lo), distance(hi));
    let (end, end_distance) = match at_hi < at_lo {
        true => (hi, at_hi),
        false => (lo, at_lo),
    };
    if end_distance == 0. {
        return end;
    }
    let (mut a, mut b) = (lo.next_up(), hi.next_down());
    if a > b {
        return end;
    }
    if a == b {
        return if distance(a) < distance(end) { a } else { end };
    }
    let (mut fa, mut fb) = (slope(a), slope(b));
    if !(fa < 0. && fb > 0.) {
        return end;
    }
    // The Illinois form of regula falsi, which halves the weight of an end kept twice running.
    let mut kept = 0i8;
    for _ in 0..FALSI_STEPS {
        let m = a + (b - a) * (-fa / (fb - fa));
        if !(m > a && m < b) {
            break;
        }
        let fm = slope(m);
        if fm < 0. {
            (a, fa) = (m, fm);
            if kept == -1 {
                fb /= 2.;
            }
            kept = -1;
        } else {
            (b, fb) = (m, fm);
            if kept == 1 {
                fa /= 2.;
            }
            kept = 1;
        }
        if b - a <= SETTLED * (1. + a.abs()) {
            break;
        }
    }
    let root = match fa.abs() < fb.abs() {
        true => a,
        false => b,
    };
    match distance(root) < distance(end) {
        true => root,
        false => end,
    }
}

/// Where two curves come nearest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Closest<V> {
    /// The first curve's parameter at its nearest point.
    pub a: f64,
    /// The second curve's parameter at its nearest point.
    pub b: f64,
    /// The nearest point on each curve, the first curve's first.
    pub points: [V; 2],
    /// The distance between the two points, in the units of `V`: millimetres in space.
    pub distance: f64,
}

/// A pair of leaves of two curves, ordered for a search by how near they can come.
struct Pair<V: Coords> {
    x: ChordLeaf<V>,
    y: ChordLeaf<V>,
    below: f64,
    depth: usize,
}

impl<V: Coords> Pair<V> {
    fn new(x: ChordLeaf<V>, y: ChordLeaf<V>, depth: usize) -> Self {
        let below = (segments_nearest(&x.ends, &y.ends).2 - x.bounds.sag - y.bounds.sag).max(0.);
        Self { x, y, below, depth }
    }
}

impl<V: Coords> PartialEq for Pair<V> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl<V: Coords> Eq for Pair<V> {}

impl<V: Coords> PartialOrd for Pair<V> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<V: Coords> Ord for Pair<V> {
    /// The nearer pair is the greater, so that a max-heap gives it first; ties go to the lower
    /// leaves, so that the order does not depend on how the heap is built.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .below
            .total_cmp(&self.below)
            .then(other.x.domain.0.total_cmp(&self.x.domain.0))
            .then(other.y.domain.0.total_cmp(&self.y.domain.0))
    }
}

/// The points of `a` at `s` and `b` at `t`, and how far apart they are.
fn closest_at<V: Coords>(a: &impl Track<V>, s: f64, b: &impl Track<V>, t: f64) -> Closest<V> {
    let points = [a.at(s), b.at(t)];
    Closest {
        a: s,
        b: t,
        points,
        distance: points[0].distance(points[1]),
    }
}

/// The nearer of two pairs of points.
fn closer<V: Coords>(x: Closest<V>, y: Closest<V>) -> Closest<V> {
    match y.distance < x.distance {
        true => y,
        false => x,
    }
}

/// The nearest points of `a` over `ra` and `b` over `rb`, or the first pair found within
/// `epsilon`, which does not say there are no others.
pub fn closest<V: Coords>(
    a: &impl Track<V>,
    ra: (f64, f64),
    b: &impl Track<V>,
    rb: (f64, f64),
    epsilon: f64,
) -> Closest<V> {
    let (a, b) = (Ranged::new(a, ra), Ranged::new(b, rb));
    let (ta, tb) = (a.track(), b.track());
    let make = |s: f64, t: f64| closest_at(ta, s, tb, t);
    // The ends of each against the other bound the answer from above.
    let mut best = make(a.range.0, b.range.0);
    for s in [a.range.0, a.range.1] {
        let n = b.nearest(ta.at(s));
        if n.distance < best.distance {
            best = make(s, n.u);
        }
    }
    for t in [b.range.0, b.range.1] {
        let n = a.nearest(tb.at(t));
        if n.distance < best.distance {
            best = make(n.u, t);
        }
    }
    let others = b.leaves();
    let mut queue = BinaryHeap::new();
    a.pairs(others, best.distance, |x, j| {
        queue.push(Pair::new(x, others[j], 0));
    });
    let size = a.size().max(b.size());
    let settled = epsilon.max(CLOSEST_SHARE * size);
    while let Some(pair) = queue.pop() {
        if best.distance <= epsilon || pair.below >= best.distance - settled {
            break;
        }
        let found = pair_closest(ta, &pair.x, tb, &pair.y, Some(epsilon));
        if found.distance < best.distance {
            best = found;
        }
        let (sx, sy) = (pair.x.bounds.sag, pair.y.bounds.sag);
        if pair.depth >= MOST_HALVINGS || sx + sy <= settled {
            continue;
        }
        let (xs, ys) = match sx >= sy {
            true => (a.bounded.halves(&pair.x).to_vec(), vec![pair.y]),
            false => (vec![pair.x], b.bounded.halves(&pair.y).to_vec()),
        };
        for x in &xs {
            for y in &ys {
                let next = Pair::new(*x, *y, pair.depth + 1);
                if next.below < best.distance - settled {
                    queue.push(next);
                }
            }
        }
    }
    best
}

/// Where leaves `x` of `a` and `y` of `b` come nearest.
fn pair_closest<V: Coords>(
    a: &impl Track<V>,
    x: &ChordLeaf<V>,
    b: &impl Track<V>,
    y: &ChordLeaf<V>,
    distance_need: Option<f64>,
) -> Closest<V> {
    let reached = |pair: &Closest<V>| {
        pair.distance == 0.
            || distance_need.is_some_and(|need| {
                pair.distance <= need
                    && pair.distance <= rounding::stop(need, rounding::size_of(pair.points))
            })
    };
    let (xr, yr) = (x.domain, y.domain);
    // Gauss-Newton from where the chords come nearest, then each the nearest on its leaf to the
    // other in turn, and each end of one against the other.
    let (fs, ft, _) = segments_nearest(&x.ends, &y.ends);
    let (mut s, mut t) = (xr.0 + (xr.1 - xr.0) * fs, yr.0 + (yr.1 - yr.0) * ft);
    for _ in 0..NEWTON_STEPS {
        let pair = closest_at(a, s, b, t);
        if reached(&pair) {
            return pair;
        }
        let r = pair.points[0] - pair.points[1];
        let (da, db) = (a.along(s), b.along(t));
        let (la, lb) = (da.length(), db.length());
        if !(la > 0. && lb > 0.) {
            break;
        }
        let (ua, ub) = (da / la, db / lb);
        let (aa, ab, bb) = (ua.dot(ua), ua.dot(ub), ub.dot(ub));
        let gram = Matrix2::from_cols_array(&[aa, -ab, -ab, bb]);
        let det = gram.determinant();
        if !det.is_finite() || det <= 0. {
            break;
        }
        let (ga, gb) = (ua.dot(r), -ub.dot(r));
        let (sa, sb) = (-(bb * ga + ab * gb) / det, -(ab * ga + aa * gb) / det);
        let length = sa.abs().max(sb.abs());
        let size = length.max(r.length());
        let error = rounding::solution_error(rounding::condition2(gram), size);
        if !error.is_finite() || error > rounding::stop(length, size) {
            break;
        }
        let (ds, dt) = (sa / la, sb / lb);
        let (ns, nt) = ((s + ds).clamp(xr.0, xr.1), (t + dt).clamp(yr.0, yr.1));
        let moved = (ns - s).abs() + (nt - t).abs();
        (s, t) = (ns, nt);
        if moved <= SETTLED * (1. + s.abs() + t.abs()) {
            break;
        }
    }
    for _ in 0..ALTERNATIONS {
        let pair = closest_at(a, s, b, t);
        if reached(&pair) {
            return pair;
        }
        let nt = leaf_nearest(b, y, pair.points[0]);
        let ns = leaf_nearest(a, x, b.at(nt));
        let moved = (ns - s).abs() + (nt - t).abs();
        (s, t) = (ns, nt);
        if moved <= SETTLED * (1. + s.abs() + t.abs()) {
            break;
        }
    }
    let from_x = [xr.0, xr.1].map(|s| closest_at(a, s, b, leaf_nearest(b, y, a.at(s))));
    let from_y = [yr.0, yr.1].map(|t| closest_at(a, leaf_nearest(a, x, b.at(t)), b, t));
    from_x
        .into_iter()
        .chain(from_y)
        .fold(closest_at(a, s, b, t), closer)
}

/// Where two curves meet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Meet<V> {
    /// At a point: the parameters on each, the point on the first, how far apart the two points
    /// are, and whether the curves touch there rather than cross.
    Point {
        /// The first curve's parameter.
        a: f64,
        /// The second curve's parameter.
        b: f64,
        /// The point on the first curve.
        point: V,
        /// How far apart the two curves' points are, in the units of `V`: millimetres in space.
        distance: f64,
        /// Whether the curves' tangents are parallel there, so they touch rather than cross.
        touching: bool,
    },
    /// Along a stretch where they are one curve: each one's range, the second's in the order that
    /// matches the first's.
    Overlap {
        /// The first curve's range of parameters.
        a: (f64, f64),
        /// The second curve's range, from the parameter that matches the first's start to the one
        /// that matches its end.
        b: (f64, f64),
    },
}

impl<V> Meet<V> {
    /// Where on the first curve they meet: at the point, or at both ends of the stretch.
    pub fn on_a(&self) -> impl Iterator<Item = f64> + use<V> {
        let (from, to) = match *self {
            Meet::Point { a, .. } => (a, None),
            Meet::Overlap { a, .. } => (a.0, Some(a.1)),
        };
        core::iter::once(from).chain(to)
    }

    /// Where on the second curve they meet: at the point, or at both ends of the stretch.
    pub fn on_b(&self) -> impl Iterator<Item = f64> + use<V> {
        let (from, to) = match *self {
            Meet::Point { b, .. } => (b, None),
            Meet::Overlap { b, .. } => (b.0, Some(b.1)),
        };
        core::iter::once(from).chain(to)
    }
}

/// Where `a` over `ra` and `b` over `rb` meet within `epsilon`, sorted along `a`.
pub fn intersections<V: Coords>(
    a: &impl Track<V>,
    ra: (f64, f64),
    b: &impl Track<V>,
    rb: (f64, f64),
    epsilon: f64,
) -> Vec<Meet<V>> {
    Ranged::new(a, ra).intersections(&Ranged::new(b, rb), epsilon)
}

impl<V: Coords, A: Track<V>> Ranged<'_, V, A> {
    /// Where this track over its range and `b` over its own meet within `epsilon`, sorted along
    /// this one.
    pub fn intersections<B: Track<V>>(&self, b: &Ranged<'_, V, B>, epsilon: f64) -> Vec<Meet<V>> {
        let found =
            match analytic::intersections(self.track(), self.range, b.track(), b.range, epsilon) {
                Some(found) => found,
                None => searched(self, b, epsilon),
            };
        tidy(self, b, found, epsilon)
    }
}

/// Where `curve` over `range` meets itself ([`Ranged::self_intersections`]).
pub fn self_intersections<V: Coords>(
    curve: &impl Track<V>,
    range: (f64, f64),
    epsilon: f64,
) -> Vec<Meet<V>> {
    Ranged::new(curve, range).self_intersections(epsilon)
}

impl<V: Coords, T: Track<V>> Ranged<'_, V, T> {
    /// Where the track over its range meets itself, `a` before `b` along it: everywhere but where
    /// it runs on from one point to the next, and where its two ends meet.
    pub fn self_intersections(&self, epsilon: f64) -> Vec<Meet<V>> {
        let curve = self.track();
        let leaves = self.leaves();
        let boxes = leaves
            .iter()
            .map(|l| l.aabb().grown(epsilon))
            .collect::<Vec<_>>();
        let (lo, hi) = self.range;
        let closed = curve.at(lo).distance(curve.at(hi)) <= epsilon;
        let last = leaves.len().saturating_sub(1);
        (0..leaves.len())
            .flat_map(|i| (i + 1..leaves.len()).map(move |j| (i, j)))
            .filter(|&(i, j)| boxes[i].overlaps(&boxes[j]))
            .flat_map(|(i, j)| {
                // Where leaves that follow one another, or the first and last of a closed curve,
                // join.
                let joins = [
                    (j == i + 1).then(|| curve.at(leaves[i].domain.1)),
                    (closed && i == 0 && j == last).then(|| curve.at(lo)),
                ];
                intersections(curve, leaves[i].domain, curve, leaves[j].domain, epsilon)
                    .into_iter()
                    .filter(move |m| match *m {
                        Meet::Point { point, .. } => {
                            !joins.iter().flatten().any(|p| p.distance(point) <= epsilon)
                        }
                        Meet::Overlap { .. } => true,
                    })
            })
            .collect()
    }
}

/// [`intersections`] from the leaves: a pair whose tangents point apart meets at most once, and a
/// pair that is one curve is an overlap; any other is halved.
fn searched<V: Coords, A: Track<V>, B: Track<V>>(
    a: &Ranged<'_, V, A>,
    b: &Ranged<'_, V, B>,
    epsilon: f64,
) -> Vec<Meet<V>> {
    let (ta, tb) = (a.track(), b.track());
    let others = b.leaves();
    let mut stack = Vec::new();
    a.pairs(others, epsilon, |x, j| {
        stack.push((x, others[j], 0usize));
    });
    let mut found = Vec::new();
    while let Some((x, y, depth)) = stack.pop() {
        let (sx, sy) = (x.bounds.sag, y.bounds.sag);
        if segments_nearest(&x.ends, &y.ends).2 > sx + sy + epsilon {
            continue;
        }
        let (apart, tiny) = (apart(&x.bounds, &y.bounds), sx <= epsilon && sy <= epsilon);
        // Curves that are one show it on their leaves as built, or while halving has left them
        // further than the tolerance from straight; leaves halved to within it, round a touch, can
        // stay within it of each other along their length without being one curve.
        if !apart
            && (depth == 0 || !tiny)
            && let Some(overlap) = shared(ta, &x, tb, &y, epsilon)
        {
            found.push(overlap);
            continue;
        }
        if apart || tiny || depth >= MOST_HALVINGS {
            let c = pair_closest(ta, &x, tb, &y, None);
            if c.distance <= epsilon {
                found.push(Meet::Point {
                    a: c.a,
                    b: c.b,
                    point: c.points[0],
                    distance: c.distance,
                    touching: sine(ta.along(c.a), tb.along(c.b)) <= TOUCHING,
                });
            }
            continue;
        }
        match sx >= sy {
            true => {
                for h in a.bounded.halves(&x) {
                    stack.push((h, y, depth + 1));
                }
            }
            false => {
                for h in b.bounded.halves(&y) {
                    stack.push((x, h, depth + 1));
                }
            }
        }
    }
    found
}

/// Whether every tangent of one leaf points away from every tangent of the other, either way
/// along it: then the two meet at most once, as the chord between two meetings would point both
/// ways.
fn apart<V: Coords>(x: &ChordBounds<V>, y: &ChordBounds<V>) -> bool {
    let cos = x.heading.dot(y.heading).abs().min(1.);
    let between = real::acos(cos);
    x.spread + y.spread < core::f64::consts::FRAC_PI_2 && between > x.spread + y.spread
}

/// The sine of the angle between two directions.
fn sine<V: Coords>(p: V, q: V) -> f64 {
    let (lp, lq) = (p.length(), q.length());
    if lp == 0. || lq == 0. {
        return 0.;
    }
    let cos = (p.dot(q) / (lp * lq)).clamp(-1., 1.);
    (1. - cos * cos).max(0.).sqrt()
}

/// The stretch over which leaves `x` of `a` and `y` of `b` are one curve within `epsilon`, where
/// they share more than a point.
fn shared<V: Coords>(
    a: &impl Track<V>,
    x: &ChordLeaf<V>,
    b: &impl Track<V>,
    y: &ChordLeaf<V>,
    epsilon: f64,
) -> Option<Meet<V>> {
    let diameter = x.chord() + x.bounds.sag + x.bounds.sag;
    if rounding::with_gap(diameter, rounding::size_of(x.ends)) <= epsilon {
        return None;
    }
    let on_x = |u: f64| leaf_nearest(a, x, b.at(u));
    let on_y = |u: f64| leaf_nearest(b, y, a.at(u));
    let near_y = |u: f64| b.at(on_y(u)).distance(a.at(u)) <= epsilon;
    // The stretch of x: its ends where they are on y, otherwise y's ends' nearest points, tested
    // along it.
    let (lo, hi) = [x.domain.0, x.domain.1]
        .into_iter()
        .filter(|&u| near_y(u))
        .chain([y.domain.0, y.domain.1].into_iter().filter_map(|u| {
            let v = on_x(u);
            (a.at(v).distance(b.at(u)) <= epsilon).then_some(v)
        }))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), u| {
            (lo.min(u), hi.max(u))
        });
    if hi <= lo || a.at(lo).distance(a.at(hi)) <= epsilon {
        return None;
    }
    let all_on = (0..=ALONG_SAMPLES)
        .map(|k| lo + (hi - lo) * k as f64 / ALONG_SAMPLES as f64)
        .all(near_y);
    if !all_on {
        return None;
    }
    Some(Meet::Overlap {
        a: (lo, hi),
        b: (on_y(lo), on_y(hi)),
    })
}

fn cmp_overlap_pair(a: &((f64, f64), (f64, f64)), b: &((f64, f64), (f64, f64))) -> Ordering {
    a.0.0.total_cmp(&b.0.0)
}

fn cmp_meet_start<V: Coords>(a: &Meet<V>, b: &Meet<V>) -> Ordering {
    let start = |m: &Meet<V>| match *m {
        Meet::Point { a, .. } => a,
        Meet::Overlap { a, .. } => a.0,
    };
    start(a).total_cmp(&start(b))
}

fn sort_groups_by_x<V: Coords>(groups: &mut [Vec<usize>], places: &[V]) {
    for indices in groups.iter_mut() {
        indices.sort_by(|&i, &j| places[i][0].total_cmp(&places[j][0]));
    }
    groups.sort_by(|left, right| places[left[0]][0].total_cmp(&places[right[0]][0]));
}

/// `found` with points of one contact, or inside an overlap, made one, and overlaps that meet made
/// one, sorted along the first curve.
fn tidy<V: Coords, A: Track<V>, B: Track<V>>(
    a: &Ranged<'_, V, A>,
    b: &Ranged<'_, V, B>,
    found: Vec<Meet<V>>,
    epsilon: f64,
) -> Vec<Meet<V>> {
    let (ta, tb) = (a.track(), b.track());
    let mut overlaps = found
        .iter()
        .filter_map(|m| match *m {
            Meet::Overlap { a, b } => Some((a, b)),
            Meet::Point { .. } => None,
        })
        .collect::<Vec<_>>();
    overlaps.sort_by(cmp_overlap_pair);
    let mut merged: Vec<((f64, f64), (f64, f64))> = Vec::new();
    // Overlaps that meet along the first curve are one where the second runs on from one into the
    // next, and not where it starts again round a closed curve.
    let half = (b.range.1 - b.range.0) / 2.;
    for (ra, rb) in overlaps {
        match merged.last_mut() {
            Some(last)
                if (ta.at(last.0.1).distance(ta.at(ra.0)) <= epsilon || ra.0 <= last.0.1)
                    && (last.1.1 - rb.0).abs() <= half =>
            {
                if ra.1 > last.0.1 {
                    last.0.1 = ra.1;
                    last.1.1 = rb.1;
                }
            }
            _ => merged.push((ra, rb)),
        }
    }
    // A point inside an overlap's range on both curves is of the overlap, or at one of its ends to
    // rounding. On a closed second curve, a parameter at one end of its range is also tested at
    // the other.
    let b_ends = [tb.at(b.range.0), tb.at(b.range.1)];
    let b_closed = b_ends[0].distance(b_ends[1]) <= ONE_CONTACT * epsilon;
    let overlap_ends = merged
        .iter()
        .map(|_| (OnceCell::new(), OnceCell::new()))
        .collect::<Vec<_>>();
    let at_end = |p: V, q: V| p.distance(q) <= rounding::of(rounding::size_of([p, q]));
    let in_overlap = |m: &Meet<V>| {
        let Meet::Point { a: u, b: v, .. } = *m else {
            return false;
        };
        let point_a = OnceCell::new();
        let point_b = OnceCell::new();
        let round_b = OnceCell::new();
        let inside =
            |w: f64, (p, q): (f64, f64), point: &dyn Fn() -> V, ends: &dyn Fn() -> [V; 2]| {
                (p.min(q) <= w && w <= p.max(q)) || {
                    let point = point();
                    let ends = ends();
                    at_end(point, ends[0]) || at_end(point, ends[1])
                }
            };
        let on_a = || *point_a.get_or_init(|| ta.at(u));
        let on_b = || *point_b.get_or_init(|| tb.at(v));
        let round = || {
            *round_b.get_or_init(|| {
                if !b_closed {
                    None
                } else if at_end(on_b(), b_ends[0]) {
                    Some(b.range.1)
                } else if at_end(on_b(), b_ends[1]) {
                    Some(b.range.0)
                } else {
                    None
                }
            })
        };
        merged
            .iter()
            .zip(&overlap_ends)
            .any(|(&(ra, rb), (pa, pb))| {
                let ends_a = || *pa.get_or_init(|| [ta.at(ra.0), ta.at(ra.1)]);
                let ends_b = || *pb.get_or_init(|| [tb.at(rb.0), tb.at(rb.1)]);
                inside(u, ra, &on_a, &ends_a)
                    && (inside(v, rb, &on_b, &ends_b)
                        || round().is_some_and(|w| inside(w, rb, &|| tb.at(w), &ends_b)))
            })
    };
    let mut points = found
        .into_iter()
        .filter(|m| matches!(m, Meet::Point { .. }) && !in_overlap(m))
        .collect::<Vec<_>>();
    points.sort_by(cmp_meet_start::<V>);
    let near = |p: V, q: V| p.distance(q) <= ONE_CONTACT * epsilon;
    let one_contact = |x: &Meet<V>, y: &Meet<V>| match (*x, *y) {
        (Meet::Point { a: xa, b: xb, .. }, Meet::Point { a: ya, b: yb, .. }) => {
            of_one_contact(a, b, [xa, xb], [ya, yb], epsilon)
        }
        _ => false,
    };
    let distance_of = |m: &Meet<V>| match *m {
        Meet::Point { distance, .. } => distance,
        Meet::Overlap { .. } => 0.,
    };
    let places = points
        .iter()
        .filter_map(|m| match *m {
            Meet::Point { point, .. } => Some(point),
            Meet::Overlap { .. } => None,
        })
        .collect::<Vec<_>>();
    let closed = ta.at(a.range.0).distance(ta.at(a.range.1)) <= ONE_CONTACT * epsilon;
    let ends = (closed && places.len() > 2).then(|| (0, places.len() - 1));
    let mut sets = UnionFind::new(points.len());
    (1..points.len())
        .map(|i| (i - 1, i))
        .chain(ends)
        .for_each(|(i, j)| {
            if sets.root(i) != sets.root(j) && one_contact(&points[i], &points[j]) {
                sets.join(i, j);
            }
        });
    // Points already connected cannot add another contact. Search between their components,
    // keeping every point available because another branch can meet any part of a component.
    let groups = (0..places.len()).fold(BTreeMap::<usize, Vec<usize>>::new(), |mut groups, i| {
        groups.entry(sets.root(i)).or_default().push(i);
        groups
    });
    let mut groups = groups.into_values().collect::<Vec<_>>();
    sort_groups_by_x(&mut groups, &places);
    groups.iter().enumerate().for_each(|(k, left)| {
        let last = left[left.len() - 1];
        groups[k + 1..]
            .iter()
            .take_while(|right| places[right[0]][0] - places[last][0] <= ONE_CONTACT * epsilon)
            .for_each(|right| {
                if sets.root(left[0]) == sets.root(right[0]) {
                    return;
                }
                let connected = left.iter().any(|&i| {
                    let start = right
                        .partition_point(|&j| places[i][0] - places[j][0] > ONE_CONTACT * epsilon);
                    right[start..]
                        .iter()
                        .take_while(|&&j| places[j][0] - places[i][0] <= ONE_CONTACT * epsilon)
                        .any(|&j| {
                            near(places[i], places[j])
                                && one_contact(&points[i.min(j)], &points[i.max(j)])
                        })
                });
                if connected {
                    sets.join(left[0], right[0]);
                }
            });
    });
    // The nearest point of each contact, the first along the first curve where two are as near.
    let best = (0..points.len()).fold(BTreeMap::<usize, usize>::new(), |mut best, i| {
        let kept = best.entry(sets.root(i)).or_insert(i);
        if distance_of(&points[i]) < distance_of(&points[*kept]) {
            *kept = i;
        }
        best
    });
    let mut kept = best.values().map(|&i| points[i]).collect::<Vec<_>>();
    kept.extend(merged.into_iter().map(|(a, b)| Meet::Overlap { a, b }));
    kept.sort_by(cmp_meet_start::<V>);
    kept
}

/// Whether the meetings of `a` and `b` at the pairs of parameters `x` and `y` are of one contact:
/// each curve, from one to the other, directly or, where its range is closed, round through the
/// range's ends, is within `epsilon` of the other's stretch between them at points sampled along
/// it, and within twice `epsilon` everywhere along it, as the curves' leaves prove. A point found
/// twice, or a touch, is one contact, even where the curves are as far apart as `epsilon` along
/// it. Two crossings at one place, as where one curve crosses itself, are two, and so are two
/// places within `epsilon` between which a curve goes farther away, or between which that is not
/// proven.
pub fn one_contact<V: Coords>(
    a: &impl Track<V>,
    ra: (f64, f64),
    b: &impl Track<V>,
    rb: (f64, f64),
    x: [f64; 2],
    y: [f64; 2],
    epsilon: f64,
) -> bool {
    of_one_contact(&Ranged::new(a, ra), &Ranged::new(b, rb), x, y, epsilon)
}

/// [`one_contact`] over ranged curves.
fn of_one_contact<V: Coords, A: Track<V>, B: Track<V>>(
    a: &Ranged<'_, V, A>,
    b: &Ranged<'_, V, B>,
    [xa, xb]: [f64; 2],
    [ya, yb]: [f64; 2],
    epsilon: f64,
) -> bool {
    let (ta, tb) = (a.track(), b.track());
    let near = |p: V, q: V| p.distance(q) <= ONE_CONTACT * epsilon;
    // The ways `curve` runs between the two parameters: directly, and, where its range is closed,
    // from the first away from the second, round through the range's ends.
    let ways = |curve: &dyn Fn(f64) -> V, range: (f64, f64), [from, to]: [f64; 2]| {
        let round = near(curve(range.0), curve(range.1)).then(|| {
            let (start, end) = match from <= to {
                true => (range.0, range.1),
                false => (range.1, range.0),
            };
            vec![(from, start), (end, to)]
        });
        core::iter::once(vec![(from, to)])
            .chain(round)
            .collect::<Vec<_>>()
    };
    let on_a = ways(&|u| ta.at(u), a.range, [xa, ya]);
    let on_b = ways(&|u| tb.at(u), b.range, [xb, yb]);
    // Whether each point of `curve` sampled inside each range of `way` is within `epsilon` of
    // `other` along `along`: a quick test, which [`Together`] proves where it holds.
    let samples_near = |curve: &dyn Fn(f64) -> V,
                        way: &[(f64, f64)],
                        other: &dyn Fn((f64, f64), V) -> bool,
                        along: &[(f64, f64)]| {
        way.iter().all(|&(from, to)| {
            (1..=STRETCH_SAMPLES).all(|k| {
                let share = k as f64 / (STRETCH_SAMPLES + 1) as f64;
                let p = curve(from + (to - from) * share);
                along.iter().any(|&(f, t)| other((f.min(t), f.max(t)), p))
            })
        })
    };
    let to_a = |range: (f64, f64), p: V| a.is_within_range(range, p, epsilon);
    let to_b = |range: (f64, f64), p: V| b.is_within_range(range, p, epsilon);
    let side_a = Side {
        at: &|u| ta.at(u),
        within: &|p, epsilon| a.is_within_range(a.range, p, epsilon),
        nearest: &|range, p| a.nearest_within_range(range, p).u,
        nearest_on: &|leaf, p| leaf_nearest(ta, leaf, p),
        leaves: a.leaves(),
        part: &|leaf, range| a.bounded.part(leaf, range),
    };
    let side_b = Side {
        at: &|u| tb.at(u),
        within: &|p, epsilon| b.is_within_range(b.range, p, epsilon),
        nearest: &|range, p| b.nearest_within_range(range, p).u,
        nearest_on: &|leaf, p| leaf_nearest(tb, leaf, p),
        leaves: b.leaves(),
        part: &|leaf, range| b.bounded.part(leaf, range),
    };
    // The proof allows the curves `ONE_CONTACT` times `epsilon` apart: meetings are within `epsilon`,
    // so along a touch, or between two finds of one meeting, the curves can be `epsilon` apart to
    // rounding, which no number of pieces proves within `epsilon`.
    on_a.iter().cartesian_product(&on_b).any(|(pa, pb)| {
        samples_near(&|u| ta.at(u), pa, &to_b, pb)
            && samples_near(&|u| tb.at(u), pb, &to_a, pa)
            && ((side_a.close_to(pa, (side_b.at)(pb[0].0), ONE_CONTACT * epsilon)
                && side_b.close_to(pb, (side_a.at)(pa[0].0), ONE_CONTACT * epsilon))
                || Together::new(ONE_CONTACT * epsilon).holds(&side_a, pa, &side_b, pb))
    })
}

/// A curve as [`Together`] reads it.
struct Side<'r, V: Coords> {
    at: &'r dyn Fn(f64) -> V,
    within: &'r dyn Fn(V, f64) -> bool,
    /// The parameter of a point of the curve, over a range from its lower end to its higher, near
    /// a point.
    nearest: &'r dyn Fn((f64, f64), V) -> f64,
    /// The parameter of a point of the curve over a leaf near a point.
    nearest_on: &'r dyn Fn(&ChordLeaf<V>, V) -> f64,
    /// The curve's leaves over its range, in order.
    leaves: &'r [ChordLeaf<V>],
    /// The part of a leaf over a range inside it, from its lower end to its higher.
    part: &'r LeafPart<'r, V>,
}

/// The part of a leaf over a range inside it, from its lower end to its higher.
type LeafPart<'r, V> = dyn Fn(&ChordLeaf<V>, (f64, f64)) -> ChordLeaf<V> + 'r;

impl<V: Coords> Side<'_, V> {
    /// The part over `from` to `to` of the leaf that holds it, or the point where the two are one;
    /// `None` where no leaf holds it.
    fn piece(&self, (from, to): (f64, f64)) -> Option<ChordLeaf<V>> {
        let (lo, hi) = (from.min(to), from.max(to));
        if lo == hi {
            let p = (self.at)(lo);
            return Some(ChordLeaf {
                domain: (lo, hi),
                ends: [p, p],
                bounds: ChordBounds {
                    sag: 0.,
                    heading: V::ZERO,
                    spread: core::f64::consts::PI,
                },
            });
        }
        let leaf = self
            .leaves
            .iter()
            .find(|l| l.domain.0 <= lo && hi <= l.domain.1)?;
        Some((self.part)(leaf, (lo, hi)))
    }

    fn close_to(&self, ranges: &[(f64, f64)], point: V, epsilon: f64) -> bool {
        ranges.iter().all(|&(from, to)| {
            let (lo, hi) = (from.min(to), from.max(to));
            if lo == hi {
                let at = (self.at)(lo);
                return rounding::with_gap(at.distance(point), rounding::size_of([at, point]))
                    <= epsilon;
            }
            let first = self.leaves.partition_point(|leaf| leaf.domain.1 <= lo);
            let last = self.leaves.partition_point(|leaf| leaf.domain.0 < hi);
            let leaves = &self.leaves[first..last];
            !leaves.is_empty()
                && leaves[0].domain.0 <= lo
                && hi <= leaves[leaves.len() - 1].domain.1
                && leaves.iter().all(|leaf| {
                    let farthest = leaf.ends[0]
                        .distance(point)
                        .max(leaf.ends[1].distance(point));
                    let size = rounding::size_of(leaf.ends.into_iter().chain([point]));
                    rounding::with_gap(farthest + leaf.bounds.sag, size) <= epsilon
                })
        })
    }

    /// A parameter strictly between `from` and `to` where one of the leaves ends.
    fn break_inside(&self, (from, to): (f64, f64)) -> Option<f64> {
        let (lo, hi) = (from.min(to), from.max(to));
        self.leaves
            .iter()
            .map(|l| l.domain.1)
            .find(|&u| lo < u && u < hi)
    }
}

/// The most pieces into which [`Together`] cuts two stretches before it gives up: a design value.
const MOST_PIECES: usize = 256;

/// A proof that two stretches of curves stay within `epsilon` of each other.
struct Together {
    epsilon: f64,
    /// How many more pieces it may cut.
    budget: Cell<usize>,
}

impl Together {
    fn new(epsilon: f64) -> Self {
        Self {
            epsilon,
            budget: Cell::new(MOST_PIECES),
        }
    }

    /// Whether every point of `p` along `on_p` is proven within `epsilon` of `q` along `on_q`, and
    /// every point of `q` along `on_q` within `epsilon` of `p` along `on_p`. Each is a run of
    /// ranges, from one end to the other, that the curve runs through in turn. It cuts both into
    /// pieces matched from their starts, each the part of one leaf. A pair holds where the farther
    /// of each piece's ends from the other's chord and their sags add to at most `epsilon`: a point
    /// of one curve is within its sag of its chord, a point of that chord within the farther end's
    /// distance of the other chord, and a point of that chord within the other's sag of its curve.
    /// It gives up where it has cut [`MOST_PIECES`] pieces, or a curve's point is farther than
    /// `epsilon` from the other curve.
    fn holds<V: Coords>(
        &self,
        p: &Side<'_, V>,
        on_p: &[(f64, f64)],
        q: &Side<'_, V>,
        on_q: &[(f64, f64)],
    ) -> bool {
        let Some(left) = self.budget.get().checked_sub(1) else {
            return false;
        };
        self.budget.set(left);
        if let [first, rest @ ..] = on_p
            && !rest.is_empty()
        {
            let Some((head, tail)) = cut(q, on_q, (p.at)(first.1)) else {
                return false;
            };
            return self.holds(p, &[*first], q, &head) && self.holds(p, rest, q, &tail);
        }
        if on_q.len() > 1 {
            return self.holds(q, on_q, p, on_p);
        }
        let (&[s], &[t]) = (on_p, on_q) else {
            return false;
        };
        if let Some(u) = p.break_inside(s) {
            return self.cut_at(p, s, u, q, t, None);
        }
        if q.break_inside(t).is_some() {
            return self.holds(q, on_q, p, on_p);
        }
        let (Some(x), Some(y)) = (p.piece(s), q.piece(t)) else {
            return false;
        };
        let gap = [
            (x.ends[0], &y.ends),
            (x.ends[1], &y.ends),
            (y.ends[0], &x.ends),
            (y.ends[1], &x.ends),
        ]
        .into_iter()
        .map(|(end, chord)| segment_distance(chord, end))
        .fold(0., f64::max);
        let size = rounding::size_of(x.ends.into_iter().chain(y.ends));
        if rounding::with_gap(gap + x.bounds.sag + y.bounds.sag, size) <= self.epsilon {
            return true;
        }
        // The piece farther from its chord is halved, the other cut at a point near its middle.
        let (p, s, q, t, y) = match y.bounds.sag > x.bounds.sag {
            true => (q, t, p, s, x),
            false => (p, s, q, t, y),
        };
        let m = (s.0 + s.1) / 2.;
        if !(s.0.min(s.1) < m && m < s.0.max(s.1)) {
            return false;
        }
        let at = (p.at)(m);
        let v = (q.nearest_on)(&y, at);
        if (q.at)(v).distance(at) > self.epsilon && !(q.within)(at, self.epsilon) {
            return false;
        }
        self.cut_at(p, s, m, q, t, Some(v))
    }

    fn cut_at<V: Coords>(
        &self,
        p: &Side<'_, V>,
        s: (f64, f64),
        u: f64,
        q: &Side<'_, V>,
        t: (f64, f64),
        v: Option<f64>,
    ) -> bool {
        let v = match v {
            _ if t.0 == t.1 => t.0,
            Some(v) => v,
            None => (q.nearest)((t.0.min(t.1), t.0.max(t.1)), (p.at)(u)),
        };
        self.holds(p, &[(s.0, u)], q, &[(t.0, v)]) && self.holds(p, &[(u, s.1)], q, &[(v, t.1)])
    }
}

/// A run of ranges of parameters.
type Ranges = Vec<(f64, f64)>;

/// `run`, a run of ranges of `q`, cut at a point near `p`: the run before and the run after. `None`
/// where the run is empty.
fn cut<V: Coords>(q: &Side<'_, V>, run: &[(f64, f64)], p: V) -> Option<(Ranges, Ranges)> {
    let (k, v) = run
        .iter()
        .enumerate()
        .map(|(k, &(from, to))| match from == to {
            true => (k, from),
            false => (k, (q.nearest)((from.min(to), from.max(to)), p)),
        })
        .min_by(|x, y| (q.at)(x.1).distance(p).total_cmp(&(q.at)(y.1).distance(p)))?;
    let kept = |pieces: Vec<(f64, f64)>| {
        let wide = pieces
            .into_iter()
            .filter(|(from, to)| from != to)
            .collect::<Vec<_>>();
        match wide.is_empty() {
            true => vec![(v, v)],
            false => wide,
        }
    };
    let before = run[..k].iter().copied().chain([(run[k].0, v)]).collect();
    let after = [(v, run[k].1)]
        .into_iter()
        .chain(run[k + 1..].iter().copied())
        .collect();
    Some((kept(before), kept(after)))
}

/// The cross product of two vectors of three dimensions.
fn cross<V: Coords>(p: V, q: V) -> V {
    V::from_fn(|i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        p[j] * q[k] - p[k] * q[j]
    })
}

#[cfg(test)]
mod tests {
    use core::f64::consts::SQRT_2;

    use golf_spaces::Isometry2;
    use golf_spaces::Rotation2;

    use super::*;

    /// How much further, in millimetres, the searched distance may be than the closed form: the
    /// search stops within `NEARER_SHARE` of the distance and the leaf's chord, here under 10 mm.
    const AGREE: f64 = NEARER_SHARE * 10.;
    /// How much nearer the searched distance may be, by rounding.
    const ROUNDING: f64 = 1e-14;

    #[test]
    fn the_nearest_point_before_a_distant_corner_uses_the_incoming_tangent() {
        let far = 1e8;
        let line = crate::geometry::Polyline::new(vec![
            Vector2::ZERO,
            Vector2::new(far, 0.),
            Vector2::new(far + 1., 0.),
            Vector2::new(far + 1., 1.),
        ])
        .expect("three segments");
        let curve = Pcurve::new(Curve::Polyline(line), golf_spaces::Rigid::IDENTITY);
        let query = Vector2::new(far + 0.5, 1.);
        assert_eq!(
            nearest(&curve, (far, far + 1.), query).point,
            Vector2::new(query.x, 0.)
        );
    }

    /// A polyline through `corners`, placed where they are.
    fn polyline(corners: Vec<Vector2>) -> Pcurve {
        let line = crate::geometry::Polyline::new(corners).expect("corners apart");
        Pcurve::new(Curve::Polyline(line), Rigid::IDENTITY)
    }

    /// A polyline that crosses itself at (1, 1), on its first and third segments, at lengths
    /// `SQRT_2` and `2 + 3 SQRT_2` along it.
    fn self_crossing() -> Pcurve {
        polyline(vec![
            Vector2::ZERO,
            Vector2::new(2., 2.),
            Vector2::new(2., 0.),
            Vector2::new(0., 2.),
        ])
    }

    /// The line x = 1 from (1, -1) to (1, 3), at (1, 1) halfway.
    fn upright_line() -> Pcurve {
        Pcurve::new(
            Curve::Line(crate::geometry::Line::new(4.).expect("a line")),
            Rigid::new(Isometry2::from_parts(
                Vector2::new(1., -1.),
                Rotation2::new(core::f64::consts::FRAC_PI_2),
            ))
            .expect("rigid"),
        )
    }

    /// A point where `a` at `u` meets `b` at `v`, at `a`'s point.
    fn met(a: &Pcurve, u: f64, v: f64) -> Meet<Vector2> {
        Meet::Point {
            a: u,
            b: v,
            point: a.at(u),
            distance: 0.,
            touching: false,
        }
    }

    #[test]
    fn a_line_through_where_a_curve_crosses_itself_crosses_it_twice() {
        let crossing = self_crossing();
        let line = upright_line();
        let found = intersections(&crossing, (0., crossing.span()), &line, (0., 4.), 1e-9);
        let on_crossing = found
            .iter()
            .flat_map(|m| m.on_a())
            .map(|u| crossing.at(u))
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            on_crossing
                .iter()
                .all(|p| p.distance(Vector2::ONE) <= ROUNDING),
            "{on_crossing:?}"
        );
    }

    #[test]
    fn a_crossing_found_either_side_of_another_branchs_is_one_contact() {
        // Along the line, the crossing with the polyline's first segment is found twice, either
        // side of the crossing with its third.
        let (line, crossing) = (upright_line(), self_crossing());
        let (first, third) = (SQRT_2, 2. + 3. * SQRT_2);
        let step = 1e-4;
        let found = vec![
            met(&line, 2. - step, first - step),
            met(&line, 2., third),
            met(&line, 2. + step, first + step),
        ];
        let tidied = tidy(
            &Ranged::new(&line, (0., 4.)),
            &Ranged::new(&crossing, (0., crossing.span())),
            found,
            1e-3,
        );
        let on_crossing = tidied.iter().flat_map(|m| m.on_b()).collect::<Vec<_>>();
        assert_eq!(on_crossing, [first - step, third], "{tidied:?}");
    }

    #[test]
    fn combined_track_evaluation_keeps_placement_origin_and_native_parameter() {
        const ORIGIN: f64 = 1e8;
        for rational in [false, true] {
            for translation in [Vector2::ZERO, Vector2::splat(1e6)] {
                let net = crate::nurbs::Spline::new(
                    crate::nurbs::KnotVector::bezier(2).expect("quadratic knots"),
                    vec![Vector2::ZERO, Vector2::X * 0.5, Vector2::ONE],
                    rational.then_some(vec![1., 2., 1.]),
                )
                .expect("a finite curve");
                let curve = Pcurve::at_origin(
                    Curve::Nurbs(crate::geometry::NurbsCurve::new(net).expect("a unit domain")),
                    Rigid::new(Isometry2::new(translation, core::f64::consts::FRAC_PI_2))
                        .expect("a rigid placement"),
                    ORIGIN,
                )
                .expect("a finite origin");
                for t in [0., 0.25, 0.5, 0.75, 1.] {
                    let u = ORIGIN + t;
                    let (point, tangent) = curve.at_and_along(u);
                    let separate_point = curve.at(u);
                    let separate_tangent = curve.along(u);
                    assert!(
                        point.distance(separate_point)
                            <= rounding::of(rounding::size_of([point, separate_point]))
                    );
                    assert!(
                        tangent.distance(separate_tangent)
                            <= rounding::of(rounding::size_of([tangent, separate_tangent]))
                    );
                }
            }
        }
    }

    #[test]
    fn short_shared_leaves_are_contacts_but_longer_shared_leaves_are_overlaps() {
        for scale in [1., 100.] {
            for shift in [Vector2::ZERO, Vector2::splat(1e6)] {
                let curve = polyline(vec![shift, shift + Vector2::X * scale]);
                let ranged = Ranged::new(&curve, (0., curve.span()));
                let leaf = ranged.leaves()[0];
                let error = rounding::of(rounding::size_of(leaf.ends));
                assert_eq!(
                    shared(&curve, &leaf, &curve, &leaf, scale + error + error),
                    None
                );
                assert_eq!(
                    shared(&curve, &leaf, &curve, &leaf, scale - error - error),
                    Some(Meet::Overlap {
                        a: leaf.domain,
                        b: leaf.domain
                    }),
                );
            }
        }
    }

    #[test]
    fn short_stretches_share_a_contact_within_their_bounds() {
        for scale in [1., 100.] {
            for shift in [Vector2::ZERO, Vector2::splat(1e6)] {
                let curve = polyline(vec![
                    shift,
                    shift + Vector2::X * scale,
                    shift + Vector2::Y * scale,
                    shift,
                ]);
                let range = (0., curve.span());
                assert!(one_contact(
                    &curve,
                    range,
                    &curve,
                    range,
                    [0., 0.],
                    [range.1, range.1],
                    scale
                ));
            }
        }
    }

    #[test]
    fn subdivided_parabolas_stay_together_with_a_local_distance_witness() {
        const EPSILON: f64 = 0.05;
        const SEPARATION: f64 = 0.01;
        let parabola = |shift: Vector2| {
            let net = crate::nurbs::Spline::bezier(vec![
                shift,
                shift + Vector2::X * 0.5,
                shift + Vector2::ONE,
            ])
            .expect("a quadratic parabola");
            Pcurve::new(
                Curve::Nurbs(crate::geometry::NurbsCurve::new(net).expect("a valid parabola")),
                Rigid::IDENTITY,
            )
        };
        let a = parabola(Vector2::ZERO);
        let b = parabola(Vector2::Y * SEPARATION);
        let ra = Ranged::new(&a, (0., 1.));
        let rb = Ranged::new(&b, (0., 1.));
        let coarse = |curve: &Pcurve| ChordLeaf {
            domain: (0., 1.),
            ends: [curve.at(0.), curve.at(1.)],
            bounds: ChordBounds {
                sag: 1.,
                heading: Vector2::X,
                spread: core::f64::consts::PI,
            },
        };
        let la = [coarse(&a)];
        let lb = [coarse(&b)];
        let sa = Side {
            at: &|u| a.at(u),
            within: &|p, epsilon| ra.is_within_range(ra.range, p, epsilon),
            nearest: &|range, p| ra.nearest_within_range(range, p).u,
            nearest_on: &|leaf, p| leaf_nearest(&a, leaf, p),
            leaves: &la,
            part: &|leaf, range| ra.bounded.part(leaf, range),
        };
        let sb = Side {
            at: &|u| b.at(u),
            within: &|p, epsilon| rb.is_within_range(rb.range, p, epsilon),
            nearest: &|range, p| rb.nearest_within_range(range, p).u,
            nearest_on: &|leaf, p| leaf_nearest(&b, leaf, p),
            leaves: &lb,
            part: &|leaf, range| rb.bounded.part(leaf, range),
        };
        assert!(Together::new(EPSILON).holds(&sa, &[(0., 1.)], &sb, &[(0., 1.)]));
    }

    #[test]
    fn a_pair_already_at_zero_distance_is_its_exact_crossing() {
        let horizontal = polyline(vec![-Vector2::X, Vector2::X]);
        let vertical = polyline(vec![-Vector2::Y, Vector2::Y]);
        let a = Ranged::new(&horizontal, (0., 2.));
        let b = Ranged::new(&vertical, (0., 2.));
        assert_eq!(
            pair_closest(&horizontal, &a.leaves()[0], &vertical, &b.leaves()[0], None),
            Closest {
                a: 1.,
                b: 1.,
                points: [Vector2::ZERO; 2],
                distance: 0.
            },
        );
        assert_eq!(leaf_nearest(&horizontal, &a.leaves()[0], Vector2::X), 2.);
        assert_eq!(leaf_nearest(&horizontal, &a.leaves()[0], -Vector2::X), 0.);
    }

    #[test]
    fn reused_trim_search_keeps_the_unique_nearest_parameter_and_point() {
        let nurbs = crate::nurbs::Spline::bezier(vec![
            Vector2::ZERO,
            Vector2::new(0.5, 0.),
            Vector2::new(1.5, 0.),
            Vector2::new(2., 0.),
        ])
        .expect("a cubic line");
        let curve = Pcurve::new(
            Curve::Nurbs(crate::geometry::NurbsCurve::new(nurbs).expect("a valid curve")),
            Rigid::IDENTITY,
        );
        let ranged = Ranged::new(&curve, (0., curve.span()));
        [0.1, 0.5, 0.9].into_iter().for_each(|u: f64| {
            let point = curve.at(u) + Vector2::Y;
            let expected = nearest(&curve, (0.2, 0.8), point);
            let reused = ranged.nearest_within_range((0.2, 0.8), point);
            let parameter_rounding = rounding::to_t(AGREE, curve.along(expected.u).length())
                .expect("the cubic line has nonzero speed");
            assert!((expected.u - reused.u).abs() <= parameter_rounding);
            assert!(expected.point.distance(reused.point) <= AGREE);
            assert!(reused.point.distance(curve.at(u.clamp(0.2, 0.8))) <= AGREE);
        });
    }

    #[test]
    fn proximity_witnesses_over_a_trim_match_the_nearest_distance() {
        let nurbs = crate::nurbs::Spline::bezier(vec![
            Vector2::ZERO,
            Vector2::new(0., 2.),
            Vector2::new(2., -1.),
            Vector2::new(2., 1.),
        ])
        .expect("a cubic curve");
        let curve = Pcurve::new(
            Curve::Nurbs(crate::geometry::NurbsCurve::new(nurbs).expect("a valid curve")),
            Rigid::IDENTITY,
        );
        let ranged = Ranged::new(&curve, (0., curve.span()));
        let epsilon = 0.1;
        let actual = [
            ((0., 1.), Vector2::new(0., 0.05)),
            ((0.2, 0.8), curve.at(0.5) + Vector2::new(0., 0.05)),
            ((0.2, 0.8), Vector2::new(0., -1.)),
            ((0.2, 0.8), Vector2::ZERO),
            ((0.5, 0.5), curve.at(0.5)),
        ]
        .map(|(range, point)| {
            let expected_nearest = nearest(&curve, range, point);
            let reused = ranged.nearest_within_range(range, point);
            assert!(
                (expected_nearest.distance - reused.distance).abs() <= AGREE,
                "{range:?}, {point:?}: {expected_nearest:?}, {reused:?}"
            );
            let expected = expected_nearest.distance <= epsilon;
            let found = ranged.is_within_range(range, point, epsilon);
            assert_eq!(found, expected, "{range:?}, {point:?}");
            found
        });
        assert_eq!(actual, [true, true, false, false, true]);
    }

    #[test]
    fn spaced_crossings_stay_separate() {
        let count = 256;
        let span = 2. * count as f64;
        let line = polyline(vec![Vector2::ZERO, Vector2::new(span, 0.)]);
        let crossing = polyline(
            (0..=count)
                .map(|k| Vector2::new(2. * k as f64, if k % 2 == 0 { -1. } else { 1. }))
                .collect(),
        );
        let found = (0..count)
            .map(|k| {
                let x = 2. * k as f64 + 1.;
                met(&line, x, x * SQRT_2)
            })
            .collect::<Vec<_>>();
        let tidied = tidy(
            &Ranged::new(&line, (0., span)),
            &Ranged::new(&crossing, (0., crossing.span())),
            found.clone(),
            1e-3,
        );
        assert_eq!(tidied, found);
    }

    #[test]
    fn dense_finds_of_one_crossing_keep_the_first_nearest_point() {
        let (line, crossing) = (upright_line(), self_crossing());
        let first = SQRT_2;
        let found = (0..1024)
            .map(|k| {
                let step = k as f64 * 1e-9;
                met(&line, 2. + step, first + step)
            })
            .collect();
        let tidied = tidy(
            &Ranged::new(&line, (0., 4.)),
            &Ranged::new(&crossing, (0., crossing.span())),
            found,
            1e-3,
        );
        assert_eq!(tidied, [met(&line, 2., first)]);
    }

    #[test]
    fn crossings_found_at_both_ends_of_a_closed_curve_are_one_contact_each() {
        // A square from (1, 1), round to it again, meets the polyline's first and third segments
        // there, each found at both of its ends.
        let square = polyline(vec![
            Vector2::ONE,
            Vector2::new(1., 3.),
            Vector2::new(3., 3.),
            Vector2::new(3., 1.),
            Vector2::ONE,
        ]);
        let crossing = self_crossing();
        let (first, third) = (SQRT_2, 2. + 3. * SQRT_2);
        let (span, step) = (square.span(), 1e-4);
        let found = vec![
            met(&square, 0., first),
            met(&square, step, third),
            met(&square, span - step, first),
            met(&square, span, third),
        ];
        let tidied = tidy(
            &Ranged::new(&square, (0., span)),
            &Ranged::new(&crossing, (0., crossing.span())),
            found,
            1e-3,
        );
        let on_crossing = tidied.iter().flat_map(|m| m.on_b()).collect::<Vec<_>>();
        assert_eq!(on_crossing, [first, third], "{tidied:?}");
    }

    #[test]
    fn two_meetings_between_which_a_curve_leaves_between_the_samples_are_two() {
        // The second curve runs along the first but for a bump 0.01 high from x = 0.1 to 0.12,
        // between the points of each sampled to test that they stay within 0.001.
        let line = polyline(vec![Vector2::ZERO, Vector2::X]);
        let bumped = polyline(vec![
            Vector2::ZERO,
            Vector2::new(0.1, 0.),
            Vector2::new(0.11, 0.01),
            Vector2::new(0.12, 0.),
            Vector2::X,
        ]);
        let found = vec![met(&line, 0., 0.), met(&line, 1., bumped.span())];
        let tidied = tidy(
            &Ranged::new(&line, (0., 1.)),
            &Ranged::new(&bumped, (0., bumped.span())),
            found,
            1e-3,
        );
        let on_line = tidied.iter().flat_map(|m| m.on_a()).collect::<Vec<_>>();
        assert_eq!(on_line, [0., 1.], "{tidied:?}");
    }

    /// [`of_one_contact`] testing its samples against the whole of the other curve, and its
    /// ways only where their samples are near it.
    fn one_contact_by_whole_curves(
        a: &Ranged<'_, Vector2, Pcurve>,
        b: &Ranged<'_, Vector2, Pcurve>,
        [xa, xb]: [f64; 2],
        [ya, yb]: [f64; 2],
        epsilon: f64,
    ) -> bool {
        let (ta, tb) = (a.track(), b.track());
        let near = |p: Vector2, q: Vector2| p.distance(q) <= ONE_CONTACT * epsilon;
        let runs =
            |curve: &dyn Fn(f64) -> Vector2, other: &dyn Fn(Vector2) -> f64, from: f64, to: f64| {
                (1..=STRETCH_SAMPLES).all(|k| {
                    let share = k as f64 / (STRETCH_SAMPLES + 1) as f64;
                    other(curve(from + (to - from) * share)) <= epsilon
                })
            };
        let ways = |curve: &dyn Fn(f64) -> Vector2,
                    other: &dyn Fn(Vector2) -> f64,
                    range: (f64, f64),
                    [from, to]: [f64; 2]| {
            let (lo, hi) = (from.min(to), from.max(to));
            let direct = runs(curve, other, lo, hi).then(|| vec![(from, to)]);
            let round = (near(curve(range.0), curve(range.1))
                && runs(curve, other, range.0, lo)
                && runs(curve, other, hi, range.1))
            .then(|| {
                let (start, end) = match from <= to {
                    true => (range.0, range.1),
                    false => (range.1, range.0),
                };
                vec![(from, start), (end, to)]
            });
            direct.into_iter().chain(round).collect::<Vec<_>>()
        };
        let to_b = |p: Vector2| b.nearest(p).distance;
        let to_a = |p: Vector2| a.nearest(p).distance;
        let on_a = ways(&|u| ta.at(u), &to_b, a.range, [xa, ya]);
        let on_b = ways(&|u| tb.at(u), &to_a, b.range, [xb, yb]);
        let side_a = Side {
            at: &|u| ta.at(u),
            within: &|p, epsilon| a.nearest(p).distance <= epsilon,
            nearest: &|range, p| nearest(ta, range, p).u,
            nearest_on: &|leaf, p| leaf_nearest(ta, leaf, p),
            leaves: a.leaves(),
            part: &|leaf, range| a.bounded.part(leaf, range),
        };
        let side_b = Side {
            at: &|u| tb.at(u),
            within: &|p, epsilon| b.nearest(p).distance <= epsilon,
            nearest: &|range, p| nearest(tb, range, p).u,
            nearest_on: &|leaf, p| leaf_nearest(tb, leaf, p),
            leaves: b.leaves(),
            part: &|leaf, range| b.bounded.part(leaf, range),
        };
        on_a.iter()
            .cartesian_product(&on_b)
            .any(|(pa, pb)| Together::new(ONE_CONTACT * epsilon).holds(&side_a, pa, &side_b, pb))
    }

    #[test]
    fn meetings_tested_against_the_matched_stretch_are_one_contact_as_against_the_whole_curve() {
        // A closed curve at radius 3, zigzagging by 0.3, for the first and third quarter turns, and
        // at 4.5 for the others, against a circle of radius 3.2: within 0.5 of each other along
        // the first and third.
        let corners = |count: usize, radius: &dyn Fn(usize) -> f64, turn: f64| {
            (0..=count)
                .map(|k| {
                    let angle = turn + core::f64::consts::TAU * (k % count) as f64 / count as f64;
                    Vector2::new(real::cos(angle), real::sin(angle)) * radius(k % count)
                })
                .collect::<Vec<_>>()
        };
        let wandering = polyline(corners(
            40,
            &|k| match k % 20 < 10 {
                true => 3. + 0.3 * (k % 2) as f64,
                false => 4.5,
            },
            0.,
        ));
        let circle = polyline(corners(37, &|_| 3.2, 0.05));
        let epsilon = 0.5;
        let a = Ranged::new(&wandering, (0., wandering.span()));
        let b = Ranged::new(&circle, (0., circle.span()));
        let meetings = (0..=60)
            .map(|k| wandering.span() * k as f64 / 60.)
            .filter_map(|u| {
                let found = b.nearest(wandering.at(u));
                (found.distance <= epsilon).then_some([u, found.u])
            })
            .collect::<Vec<_>>();
        let (old, new): (Vec<_>, Vec<_>) = meetings
            .iter()
            .array_combinations()
            .map(|[&x, &y]| {
                (
                    one_contact_by_whole_curves(&a, &b, x, y, epsilon),
                    of_one_contact(&a, &b, x, y, epsilon),
                )
            })
            .unzip();
        assert_eq!(new, old);
        assert!(old.contains(&true) && old.contains(&false), "{old:?}");
    }

    #[test]
    fn a_meeting_at_an_overlaps_end_to_rounding_is_of_the_overlap() {
        // Far from the origin, the meeting is 1e-10 past the overlap's end, within the rounding
        // of the coordinates, 1e-9, though more than 1e-12 in parameters.
        let start = Vector2::new(1000., 0.);
        let line = polyline(vec![start, start + Vector2::new(1e-3, 0.)]);
        let end = 5e-4;
        let past = end + 1e-10;
        let found = vec![
            Meet::Overlap {
                a: (0., end),
                b: (0., end),
            },
            met(&line, past, past),
        ];
        let range = (0., line.span());
        let tidied = tidy(
            &Ranged::new(&line, range),
            &Ranged::new(&line, range),
            found,
            1e-9,
        );
        assert_eq!(
            tidied,
            [Meet::Overlap {
                a: (0., end),
                b: (0., end),
            }]
        );
    }

    #[test]
    fn a_line_through_a_closed_curves_start_where_it_crosses_itself_crosses_it_twice() {
        // The polyline starts and ends at (1, 1), where its third segment crosses it.
        let figure = polyline(vec![
            Vector2::ONE,
            Vector2::new(2., 2.),
            Vector2::new(2., 0.),
            Vector2::new(0., 2.),
            Vector2::ZERO,
            Vector2::ONE,
        ]);
        let line = upright_line();
        let found = intersections(&figure, (0., figure.span()), &line, (0., 4.), 1e-9);
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn another_branch_crossing_inside_an_overlap_is_a_meeting() {
        // The polyline runs along the line from (0, 0) to (2, 0), then back across it at (4/3, 0).
        let line = Pcurve::new(
            Curve::Line(crate::geometry::Line::new(4.).expect("a line")),
            Rigid::IDENTITY,
        );
        let back = polyline(vec![
            Vector2::ZERO,
            Vector2::new(2., 0.),
            Vector2::new(2., 2.),
            Vector2::new(1., -1.),
        ]);
        let found = intersections(&line, (0., 4.), &back, (0., back.span()), 1e-9);
        let crossings = found
            .iter()
            .filter_map(|m| match *m {
                Meet::Point { point, .. } => Some(point),
                Meet::Overlap { .. } => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(crossings.len(), 1, "{found:?}");
        assert!(
            crossings[0].distance(Vector2::new(4. / 3., 0.)) <= 1e-9,
            "{crossings:?}"
        );
    }

    #[test]
    fn a_leafs_distance_in_closed_form_is_the_searched_one() {
        let placed = Isometry2::from_parts(Vector2::new(1., -1.), Rotation2::new(0.3));
        let arc = crate::geometry::Circle::new(2., 5.).expect("an arc");
        let backwards = crate::geometry::Circle::new(2., -5.).expect("an arc turning away");
        let ellipse = crate::geometry::Ellipse::new(3., 1., 0.4, 7.).expect("an elliptic arc");
        let line = crate::geometry::Line::new(4.).expect("a line");
        for curve in [
            Curve::Circle(arc),
            Curve::Circle(backwards),
            Curve::Ellipse(ellipse),
            Curve::Line(line),
        ] {
            let pcurve = Pcurve::new(
                curve,
                golf_spaces::Rigid::new(placed).expect("finite pcurve placement"),
            );
            let leaves = leaves(&pcurve, (0., pcurve.span()));
            for p in [(0., 0.), (3., 1.), (-2., 4.), (1.5, -0.5)].map(|(x, y)| Vector2::new(x, y)) {
                for leaf in &leaves {
                    let found = leaf_distance(&pcurve, leaf, p);
                    let searched = searched_distance(&pcurve, leaf, p);
                    assert!(
                        found <= searched + ROUNDING && searched - found <= AGREE,
                        "{found} against {searched}"
                    );
                }
            }
        }
    }

    #[test]
    fn shifted_pcurve_and_raised_keep_analytic_and_ranged_queries_at_large_origin() {
        const ORIGIN: f64 = 1e6;
        const ROUNDING: f64 = 1e-9;
        let placed = Rigid::new(Isometry2::from_parts(
            Vector2::new(1., -2.),
            Rotation2::new(0.4),
        ))
        .expect("rigid");
        let arc = Curve::Circle(crate::geometry::Circle::new(3., 4.).expect("valid arc"));
        let base = Pcurve::new(arc.clone(), placed);
        let shifted = Pcurve::at_origin(arc, placed, ORIGIN).expect("valid origin");
        let range = (ORIGIN, ORIGIN + 4.);
        let query = shifted.point(Umm(ORIGIN + 1.5)).0 + Vector2::new(0.2, -0.3);

        // Analytic nearest and ranged nearest match the unshifted curve shifted by ORIGIN.
        let found = nearest(&shifted, range, query);
        let expected = nearest(&base, (0., 4.), query);
        assert!((found.u - (expected.u + ORIGIN)).abs() <= ROUNDING);
        assert!((found.point - expected.point).length() <= ROUNDING);

        // Shifted Ranged::index stays on Bounding::Curve (proven) at 1e6 with 0.5 * slack
        // overhang, and drops off the curve hierarchy beyond 2 * slack on a nonperiodic curve.
        let slack = golf_spaces::rounding::of(golf_spaces::rounding::range_size(range.0, range.1));
        let ranged = Ranged::new(&shifted, (range.0 - 0.5 * slack, range.1 + 0.5 * slack));
        assert!(ranged.proven());
        assert!((ranged.nearest(query).u - found.u).abs() <= ROUNDING);

        let (nurbs, _) = crate::geometry::NurbsCurve::fit_and_standardised(
            &[0., 2.],
            &[
                (0., Vector2::ZERO),
                (0.5, Vector2::new(0.5, 0.2)),
                (1., Vector2::new(1., 0.1)),
                (1.5, Vector2::new(1.5, -0.1)),
                (2., Vector2::new(2., 0.)),
            ],
        )
        .expect("open cubic nurbs");
        let shifted_nurbs =
            Pcurve::at_origin(nurbs.into(), Rigid::IDENTITY, ORIGIN).expect("origin");
        let (n_lo, n_hi) = (shifted_nurbs.domain().0.0, shifted_nurbs.domain().1.0);
        let n_slack = golf_spaces::rounding::of(golf_spaces::rounding::range_size(n_lo, n_hi));
        assert!(Ranged::new(&shifted_nurbs, (n_lo - 0.5 * n_slack, n_hi + 0.5 * n_slack)).proven());
        assert!(!Ranged::new(&shifted_nurbs, (n_lo - 2. * n_slack, n_hi)).proven());
        assert!(!Ranged::new(&shifted_nurbs, (n_lo, n_hi + 2. * n_slack)).proven());

        // Analytic intersections of two shifted pcurves return edge-frame parameters.
        let line = Curve::Line(crate::geometry::Line::new(10.).expect("valid line"));
        let cross = Pcurve::at_origin(
            line,
            Rigid::new(Isometry2::translation(
                -2.,
                shifted.point(Umm(ORIGIN + 2.)).0.y,
            ))
            .expect("rigid"),
            -50.,
        )
        .expect("valid origin");
        let hits = intersections(&shifted, range, &cross, (-50., -40.), 1e-9);
        assert_eq!(hits.len(), 1);
        for hit in hits {
            if let Meet::Point { a, b, point, .. } = hit {
                assert!((range.0..=range.1).contains(&a));
                assert!((-50. ..=-40.).contains(&b));
                assert!((shifted.point(Umm(a)).0 - point).length() <= ROUNDING);
                assert!((cross.point(Umm(b)).0 - point).length() <= ROUNDING);
            }
        }

        // Raised shifted line on a cylinder keeps closed-form sinusoid and edge-frame nearest.
        let cyl = crate::geometry::Placed::new(
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("positive radius")),
            Rigid::new(Isometry3::translation(1., 2., 3.)).expect("rigid"),
        );
        let along = Pcurve::at_origin(
            Curve::Line(crate::geometry::Line::new(5.).expect("positive length")),
            Rigid::new(Isometry2::new(Vector2::new(1., 0.5), 0.)).expect("rigid"),
            ORIGIN,
        )
        .expect("valid origin");
        let raised = Raised {
            surface: &cyl,
            pcurve: &along,
        };
        assert!(raised.sinusoid().is_some());
        let p3 = raised.at(ORIGIN + 2.25) + Vector3::new(0.1, 0.1, 0.1);
        let hit3 = nearest(&raised, (ORIGIN, ORIGIN + 5.), p3);
        let base_along = along.clone().rebased();
        let base_raised = Raised {
            surface: &cyl,
            pcurve: &base_along,
        };
        let expected3 = nearest(&base_raised, (0., 5.), p3);
        assert!((hit3.u - (expected3.u + ORIGIN)).abs() <= ROUNDING);
        assert!((hit3.point - expected3.point).length() <= ROUNDING);
    }

    #[test]
    fn mapped_turning_leaf_distance_and_ranged_is_within_agree_with_nearest() {
        let shape = Curve::Circle(crate::geometry::Circle::full(2.).expect("circle"));
        let turning = crate::geometry::Turning::new(
            0.5,
            vec![0., 2.5],
            vec![crate::geometry::Piece {
                offset: 0.,
                a: 2.,
                b: 0.,
                c: 0.2,
            }],
        )
        .expect("turning");
        let mapped =
            Curve::Mapped(crate::geometry::Mapped::turning(shape, turning).expect("mapped"));
        let track = placed(&mapped, Rigid::IDENTITY);
        let ranged = Ranged::new(&track, (0.2, 2.0));
        let probes = [
            Vector2::new(2.0, 0.0),
            Vector2::new(0.0, 2.0),
            Vector2::new(1.5, 1.5),
            Vector2::new(-1.0, 0.5),
            Vector2::new(5.0, -3.0),
        ];
        for p in probes {
            let found = ranged.nearest(p);
            let leaf_min = ranged
                .leaves()
                .iter()
                .map(|leaf| leaf_distance(&track, leaf, p))
                .fold(f64::INFINITY, f64::min);
            assert!(
                (leaf_min - found.distance).abs() <= 1e-6,
                "p={p:?} leaf_min={leaf_min} found={}",
                found.distance
            );
            assert!(ranged.is_within(p, found.distance + 1e-5));
            if found.distance > 2e-5 {
                assert!(!ranged.is_within(p, found.distance - 1e-5));
            }
        }
    }
}
