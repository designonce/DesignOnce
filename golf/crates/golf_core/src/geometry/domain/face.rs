/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Work on one face from its surface and domain alone: where a point is, area,
//! centre and box.

use core::cell::Cell;
use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_bvh::Aabb;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::rounding::Sign;
use itertools::Itertools;

use super::Domain;
use super::integrate::integrate;
use crate::geometry::Isometry;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::meet::Track;

/// Where a point of a face's parameters is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    /// Inside the face.
    Inside,
    /// On the face's boundary, within the tolerance asked for.
    On,
    /// Outside the face.
    Outside,
}

/// Where a point of a face's parameters is, and how far it is from the boundary there where it is
/// not on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// Inside the face, this far from its boundary in the parameters.
    Inside(f64),
    /// On the face's boundary, within the tolerance asked for.
    On,
    /// Outside the face, this far from its boundary in the parameters; infinite for a face with
    /// no loops.
    Outside(f64),
}

impl Domain {
    pub(super) fn boundary(&self) -> &super::query::Boundary {
        self.boundary
            .get_or_init(|| Box::new(super::query::Boundary::new(&self.loops)))
    }

    /// Whether `uv` is inside the face, on its boundary within `tolerance` in the parameters, or
    /// outside: by the loops' pcurves themselves, as leaves with bounds on how far each strays from
    /// its chord and which way it points. The bounds of a mapped, coordinate or other curve with no
    /// closed form are estimated.
    pub fn locate(&self, uv: UVmm, tolerance: f64) -> Location {
        self.boundary().locate(&self.loops, uv.0, tolerance)
    }

    /// Where `uv` is against the face and how far from its boundary, in the parameters: the distance
    /// to the nearest point of its loops' pcurves; on the boundary within `tolerance`, and otherwise
    /// inside or outside as [`Self::locate`] finds it.
    pub fn placement(&self, uv: UVmm, tolerance: f64) -> Placement {
        self.boundary().placement(&self.loops, uv.0, tolerance)
    }

    /// How many times the face's loops wind anticlockwise round `uv`, less how many clockwise: the
    /// signed crossings of a ray along +u from it. The loops' points at `uv`'s `v` count as below it.
    pub fn winding(&self, uv: UVmm) -> i32 {
        self.boundary().winding(&self.loops, uv.0)
    }

    /// A point of the face's parameters inside it, from lines across its loops placed by the loops'
    /// range of `v` and their longest coedge. `None` where the face has no loops, or no line finds
    /// a stretch inside.
    pub fn interior_point(&self) -> Option<UVmm> {
        self.boundary().interior_point(&self.loops).map(UVmm)
    }

    /// [`Self::interior_point`], how far it is from the boundary, and the face's shortest coedge,
    /// found once for the domain. `None` where the face has no point inside.
    pub fn interior(&self) -> Option<Interior> {
        *self.interior.get_or_init(|| {
            let boundary = self.boundary();
            let point = boundary.interior_point(&self.loops)?;
            let clearance = match boundary.placement(&self.loops, point, 0.) {
                Placement::Inside(d) => d,
                Placement::On | Placement::Outside(_) => return None,
            };
            Some(Interior {
                point: UVmm(point),
                clearance,
                shortest_coedge: self
                    .loops
                    .iter()
                    .flat_map(|l| &l.coedges)
                    .map(super::DomainCoedge::length)
                    .filter(|&l| l > 0.)
                    .fold(f64::INFINITY, f64::min),
            })
        })
    }

    /// The middle of the widest stretch inside the face of the line through `origin` along
    /// `direction`, and that stretch's length, in the parameters. `None` where `direction` has no
    /// length, or the line finds no stretch inside.
    pub fn widest_along(&self, origin: UVmm, direction: Vector2) -> Option<(UVmm, f64)> {
        let line = super::query::LineThrough {
            origin: origin.0,
            direction: direction.try_normalize_over(f64::MIN_POSITIVE)?,
        };
        self.boundary()
            .widest_inside(&self.loops, line)
            .map(|(p, width)| (UVmm(p), width))
    }

    /// Each coedge of the face with a point within `within` of `uv` in the parameters, by its loop
    /// and its place in the loop, and its distance from `uv`.
    pub fn coedges_near(&self, uv: UVmm, within: f64) -> Vec<((usize, usize), f64)> {
        self.boundary().coedges_near(&self.loops, uv.0, within)
    }

    /// Whether a loop of the face crosses itself or another loop, by where the leaves of their
    /// pcurves meet. Loops that run along each other, as a slit does, cross; loops that only touch,
    /// as at a shared vertex, do not.
    pub fn loops_cross(&self) -> bool {
        !self.boundary().crossings(&self.loops, true).is_empty()
    }

    /// Where the loops cross, as [`Self::loops_cross`] finds it.
    pub fn loop_crossings(&self) -> Vec<super::LoopCrossing> {
        self.boundary().crossings(&self.loops, false)
    }

    /// The lowest corner of the window, one period wide along each periodic parameter, that the
    /// face's loops sit in the middle of: the lowest of points on them, less half the room the period
    /// leaves beside them. Points of the face moved into this window by whole periods are among its
    /// loops.
    pub fn period_window(&self, periods: [Option<f64>; 2]) -> Option<Point2> {
        let (lo, hi) = self.ends_box()?;
        Some(Vector2::from_fn(|i| match periods[i] {
            Some(p) => lo[i] - ((p - (hi[i] - lo[i])) / 2.).max(0.),
            None => lo[i],
        }))
    }

    /// `uv` moved by whole periods into the face's [`Self::period_window`]; `uv` itself for a face
    /// with no loops.
    pub fn in_period_window(&self, periods: [Option<f64>; 2], uv: UVmm) -> UVmm {
        match self.period_window(periods) {
            Some(lo) => {
                let middle = Vector2::from_fn(|i| lo[i] + periods[i].map_or(0., |p| p / 2.));
                uv.nearest_period(UVmm(middle), periods)
            }
            None => uv,
        }
    }

    /// A box of the face's parameters that holds every loop, as its lowest and highest corners;
    /// `None` for a face with no loops.
    pub fn parameter_box(&self) -> Option<(Point2, Point2)> {
        self.loops
            .iter()
            .flat_map(|l| &l.coedges)
            .map(pcurve_box)
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
    }

    /// A parameter enclosure is available only if every trim curve has a bounded range.
    pub fn enclosing_parameter_box(&self) -> Option<(Point2, Point2)> {
        let mut edges = self.loops().iter().flat_map(|l| &l.coedges);
        let bounds = |edge: &super::DomainCoedge| {
            let (a, b) = edge.ends();
            certified_pcurve_box(&edge.pcurve, a.0, b.0)
        };
        let first = bounds(edges.next()?)?;
        edges.try_fold(first, |(lo, hi), edge| {
            let (a, b) = bounds(edge)?;
            Some((lo.min(a), hi.max(b)))
        })
    }

    /// True certifies that the point is outside. False includes inconclusive trim tests.
    pub(in crate::geometry) fn proves_outside(&self, point: Point2) -> bool {
        fn crossings(
            edge: &super::DomainCoedge,
            a: f64,
            b: f64,
            p: Point2,
            depth: usize,
        ) -> Option<i32> {
            // A discontinuous or fitted map cannot supply a winding certificate.
            if !matches!(
                edge.pcurve.curve(),
                crate::geometry::Curve::Line(_)
                    | crate::geometry::Curve::Circle(_)
                    | crate::geometry::Curve::Ellipse(_)
            ) {
                return None;
            }
            let (lo, hi) = certified_pcurve_box(&edge.pcurve, a, b)?;
            if hi.x < p.x || hi.y < p.y || lo.y > p.y {
                return Some(0);
            }
            if lo.x > p.x {
                return Some(
                    i32::from(edge.pcurve.point(Umm(b)).0.y > p.y)
                        - i32::from(edge.pcurve.point(Umm(a)).0.y > p.y),
                );
            }
            if depth == 0 {
                return None;
            }
            let mid = (a + b) / 2.;
            Some(crossings(edge, a, mid, p, depth - 1)? + crossings(edge, mid, b, p, depth - 1)?)
        }
        // Unresolved boxes at this depth leave the minimum radius at zero.
        const MAX_HALVINGS: usize = 8;
        let total = self.loops().iter().try_fold(0, |total, l| {
            let mut sum = total;
            for (i, e) in l.coedges.iter().enumerate() {
                let (a, b) = e.ends();
                sum += crossings(e, a.0, b.0, point, MAX_HALVINGS)?;
                let next = &l.coedges[(i + 1) % l.coedges.len()];
                let end = e.pcurve.point(b).0;
                let start = next.pcurve.point(next.ends().0).0;
                if end.x.min(start.x) > point.x {
                    sum += i32::from(start.y > point.y) - i32::from(end.y > point.y);
                } else if end.x.max(start.x) >= point.x
                    && end.y.min(start.y) <= point.y
                    && end.y.max(start.y) >= point.y
                {
                    return None;
                }
            }
            Some(sum)
        });
        !self.loops().is_empty() && total == Some(0)
    }

    /// Bounds the radii of points in the planar trim about `centre`.
    pub(in crate::geometry) fn planar_radii(
        &self,
        centre: Point2,
        (lo, hi): (Point2, Point2),
    ) -> (f64, f64) {
        let farthest = |lo: Point2, hi: Point2| {
            let e = (lo - centre).abs().max((hi - centre).abs());
            real::hypot(e.x, e.y)
        };
        let mut high = farthest(lo, hi);
        // An arc rectangle has corners outside the disk. Smaller rectangles tighten its radius.
        if let [boundary] = self.loops()
            && let [edge] = boundary.coedges.as_slice()
            && matches!(
                edge.pcurve.curve(),
                crate::geometry::Curve::Circle(_) | crate::geometry::Curve::Ellipse(_)
            )
        {
            let (a, b) = edge.ends();
            const ARC_INTERVALS: u32 = 32;
            let at = |i: u32| {
                if i == ARC_INTERVALS {
                    b.0
                } else {
                    a.0 + (b.0 - a.0) * (f64::from(i) / f64::from(ARC_INTERVALS))
                }
            };
            if let Some(upper) = (0..ARC_INTERVALS).try_fold(0_f64, |r, i| {
                let (lo, hi) = certified_pcurve_box(&edge.pcurve, at(i), at(i + 1))?;
                Some(r.max(farthest(lo, hi)))
            }) {
                high = high.min(upper);
            }
        }
        if !self.proves_outside(centre) {
            return (0., high);
        }
        let mut minimum = f64::INFINITY;
        for boundary in self.loops() {
            for (i, edge) in boundary.coedges.iter().enumerate() {
                let p = &edge.pcurve;
                let isometry = p.isometry();
                let local = isometry.inverse_transform_point(centre);
                let distance = real::hypot(local.x, local.y);
                let radius = match p.curve() {
                    crate::geometry::Curve::Line(_) => local.y.abs(),
                    crate::geometry::Curve::Circle(c) => (distance - c.radius()).abs(),
                    crate::geometry::Curve::Ellipse(e) => (e.x_radius().min(e.y_radius())
                        - distance)
                        .max(distance - e.x_radius().max(e.y_radius()))
                        .max(0.),
                    _ => 0.,
                };
                // The closing segment can reduce the minimum by at most its length.
                let end = p.point(edge.ends().1).0;
                let next = &boundary.coedges[(i + 1) % boundary.coedges.len()];
                let gap = end.distance(next.pcurve.point(next.ends().0).0);
                let scale = distance
                    .max(isometry.translation().abs().max_element())
                    .max(radius);
                let lower = radius - gap - crate::geometry::enclosure_rounding(scale);
                if !lower.is_finite() {
                    return (0., high);
                }
                minimum = minimum.min(lower);
            }
        }
        (minimum.max(0.), high)
    }

    /// The lowest and highest corners of the ends of the loops' leaves; `None` for a face with no
    /// loops.
    pub fn ends_box(&self) -> Option<(Point2, Point2)> {
        *self.ends_box.get_or_init(|| self.boundary().ends_box())
    }
}

/// A point inside a face, how far it is from the face's boundary, and the length of the face's
/// shortest coedge, each in the parameters.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Interior {
    /// A point inside the face, in its parameters.
    pub point: UVmm,
    /// The distance from `point` to the nearest coedge.
    pub clearance: f64,
    /// The length of the shortest coedge of any length
    /// ([`DomainCoedge::length`](crate::geometry::DomainCoedge::length)).
    pub shortest_coedge: f64,
}

/// A face's area, and what it adds to the volume of a closed part and to that volume's first
/// moment, with how near the integrals are.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FaceMeasure {
    pub(in crate::geometry) flux: FaceFlux,
    pub(in crate::geometry) strips: std::sync::Arc<[BoundaryStrip]>,
    /// The face's area, in square millimetres.
    pub area: f64,
    /// The face's first moment of area: its centre of area times its area.
    pub area_moment: Vector3,
    /// What the face adds to the signed volume of a closed part, in cubic millimetres, about the
    /// part origin. Use [`enclosed`](Self::enclosed) to sum faces.
    pub volume: f64,
    /// Volume first moment about the part origin.
    pub moment: Vector3,
    /// The estimated errors of `area` and `volume`, not bounds: the boundary rule's and the inner
    /// rule's.
    pub area_error: f64,
    /// The estimated error of `volume`, not a bound; see [`area_error`](Self::area_error).
    pub volume_error: f64,
    /// The agreement the integrals were asked for; 0 where they are sums, which are exact.
    pub agreement: f64,
    /// Whether the boundary rule's estimated errors came within the agreement before halving ran
    /// out or stopped lowering them, with every value and error finite.
    pub converged: bool,
}

/// Surface integrals in coordinates relative to a nearby reference point.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::geometry) struct FaceFlux {
    pub origin: Point3,
    pub origin_rounding: f64,

    pub normal: Vector3,
    pub normal_error: Vector3,
    /// Component i is the integral of coordinate i times normal component i.
    pub linear: Vector3,
    pub moment: Vector3,
    pub volume_error: f64,
}

/// Estimated strip area and reach, sampled before trim closure or inferred from edge tolerance.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::geometry) struct BoundaryStrip {
    pub centre: Point3,
    pub radius: f64,
    pub vector: Option<Vector3>,
    pub area: f64,
}

impl FaceFlux {
    pub(in crate::geometry) fn about(self, origin: Point3) -> (f64, Vector3, f64) {
        let d = self.origin - origin;
        let volume = (self.linear.element_sum() + d.dot(self.normal)) / 3.;
        let moment = self.moment + d * (self.linear + d * self.normal / 2.);
        (
            volume,
            moment,
            self.volume_error + d.abs().dot(self.normal_error) / 3.,
        )
    }
}

/// Signed volume and first moment of a group of faces about a nearby origin.
#[derive(Clone, Copy, Debug, Default)]
pub struct EnclosedMeasure {
    /// The signed volume the faces enclose, in cubic millimetres.
    pub volume: f64,
    /// The estimated error of `volume`, in cubic millimetres; infinite where it cannot be
    /// estimated.
    pub volume_error: f64,
    origin: Point3,
    moment: Vector3,
}

impl EnclosedMeasure {
    /// The centre of the enclosed volume; `None` when the volume is zero.
    pub fn centre(&self) -> Option<Point3> {
        (self.volume != 0.).then(|| self.origin + self.moment / self.volume)
    }

    /// The same measure in the frame where `at` places the frame it was measured in.
    pub fn placed(self, at: golf_spaces::Rigid<Isometry<3>>) -> Self {
        Self {
            origin: at.transform_point(self.origin),
            moment: at.transform_vector(self.moment),
            ..self
        }
    }

    /// Add an independently measured body's volume and translate its first moment.
    pub fn add_body(&mut self, body: Self) {
        self.moment += body.moment + (body.origin - self.origin) * body.volume;
        self.volume += body.volume;
        self.volume_error += body.volume_error;
    }
}

impl FaceMeasure {
    /// Signed volume, centre of mass and estimated volume error of all supplied faces.
    /// The enclosing box sets the integration origin and the radius for the residual vector area.
    pub fn enclosed<'a>(
        faces: impl Iterator<Item = &'a Self>,
        bounds: Option<Aabb<Vector3>>,
    ) -> EnclosedMeasure {
        let mut faces = faces.peekable();
        let Some(first) = faces.peek() else {
            return EnclosedMeasure::default();
        };
        let (origin, radius) = bounds
            .filter(|b| b.min.is_finite() && b.max.is_finite() && b.min.cmple(b.max).all())
            .map_or((first.flux.origin, f64::INFINITY), |b| {
                let half = (b.max - b.min) / 2.;
                (b.min + half, half.length())
            });
        let mut volume = 0.;
        let mut moment = Vector3::ZERO;
        let mut error = 0.;
        let mut normal = Vector3::ZERO;
        let mut strips = 0.;

        for face in faces {
            let (v, m, e) = face.flux.about(origin);
            volume += v;
            moment += m;
            // Rounding a placed face origin changes its volume share by the displacement
            // dotted with its vector area, divided by three.
            error += e + face.flux.origin_rounding * face.flux.normal.abs().element_sum() / 3.;
            for strip in &face.strips[..] {
                let offset = strip.centre - origin;
                let flux = (strip
                    .vector
                    .map_or_else(|| strip.area * offset.length(), |v| v.dot(offset).abs())
                    + strip.area * strip.radius)
                    / 3.;
                strips += flux;
            }
            normal += face.flux.normal;
        }
        EnclosedMeasure {
            origin,
            moment,
            volume,
            volume_error: if radius.is_finite() && strips.is_finite() && normal.is_finite() {
                error + strips.max(radius * normal.length() / 3.)
            } else {
                f64::INFINITY
            },
        }
    }

    /// The face's centre of area; `None` when the area is zero.
    pub fn centre(&self) -> Option<Point3> {
        (self.area != 0.).then(|| self.area_moment / self.area)
    }
}

/// The agreement measures are integrated to unless the caller needs another: each component's
/// estimated error within this share of the size of its terms.
pub const MEASURE_AGREEMENT: f64 = 1e-10;

/// The face's area and first moment of area, and what it adds to the volume of a closed part and to
/// that volume's first moment, by the divergence theorem, in the part frame where `isometry` places
/// the surface: the integrals of `p·n / 3` and of `(x², y², z²)·n / 2` over the face, with `n` its
/// outward unit normal, along the surface's normal where `same_sense`. Each component's estimated
/// error comes within `agree` of the size of its terms, or `converged` is false.
pub fn measure(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    same_sense: bool,
    domain: &Domain,
    agree: f64,
) -> FaceMeasure {
    measure_turned(surface, isometry, same_sense, domain, agree).0
}

/// [`measure`], and whether the domain's loops run clockwise in the parameters, against the way
/// the measure takes them.
pub(in crate::geometry) fn measure_turned(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    same_sense: bool,
    domain: &Domain,
    agree: f64,
) -> (FaceMeasure, bool) {
    let local = domain
        .loops()
        .iter()
        .flat_map(|l| &l.coedges)
        .next()
        .map_or(Point3::ZERO, |edge| surface.point(UVmm(edge.start.uv)));
    let origin = isometry * local;
    let integrand = |_, p: Point3, [su, sv]: [Vector3; 2]| {
        let n = isometry.rotation() * su.cross(sv);
        let p = isometry.rotation() * (p - local);
        let weight = n.length();
        let distance = p.length();
        let far = distance * weight;
        let square = distance * far / 2.;
        let linear = p * n;
        let moment = p * linear / 2.;
        (
            [
                weight,
                p.x * weight,
                p.y * weight,
                p.z * weight,
                n.x,
                n.y,
                n.z,
                linear.x,
                linear.y,
                linear.z,
                moment.x,
                moment.y,
                moment.z,
            ],
            [
                weight, far, far, far, weight, weight, weight, far, far, far, square, square,
                square,
            ],
        )
    };
    let integral = integrate(surface, domain, agree, integrand);
    let [area, ax, ay, az, nx, ny, nz, lx, ly, lz, x, y, z] = integral.value;
    let sign = if same_sense { 1. } else { -1. };
    let flux = FaceFlux {
        origin,
        origin_rounding: rounding::of(local.abs().max(isometry.translation().abs()).max_element()),
        normal: Vector3::new(nx, ny, nz) * sign,
        normal_error: Vector3::new(integral.error[4], integral.error[5], integral.error[6]),
        linear: Vector3::new(lx, ly, lz) * sign,
        moment: Vector3::new(x, y, z) * sign,
        volume_error: integral.error[7..10].iter().sum::<f64>() / 3.,
    };
    let (volume, moment, volume_error) = flux.about(Point3::ZERO);
    let measure = FaceMeasure {
        strips: Default::default(),
        flux,
        area,
        area_moment: origin * area + Vector3::new(ax, ay, az),
        volume,
        moment,
        area_error: integral.error[0],
        volume_error,
        agreement: agree,
        converged: integral.converged,
    };
    (measure, integral.turned)
}

/// How many even spans each coedge's strip is cut into in [`close_to_edges`], before its pcurve's and
/// its edge's breaks cut it further.
const STRIP_SPANS: usize = 32;
/// How many pieces, an even number, each span of a strip is summed over in [`close_to_edges`]: a
/// fitted curve's error, and so the strip's width, can wave once or twice over a span.
const SPAN_PIECES: usize = 8;

/// Adds to what `measure` says the face adds to a closed part's volume, and to its first moment,
/// the strip between each coedge's pcurve, raised onto the surface `isometry` places, and the
/// curve of its edge, which `coedges` give with each: the faces either side of an edge then both
/// run to its curve, where the edge's tolerance lets their pcurves lie a little off it and each
/// other, so that the faces of a closed part enclose a volume, which their origin does not change.
/// The strip leaves the face's area as it is. `turned` says the domain's loops run clockwise in
/// the parameters, as [`measure_turned`] finds.
pub(in crate::geometry) fn close_to_edges<'a>(
    measure: &mut FaceMeasure,
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    (same_sense, turned): (bool, bool),
    coedges: impl IntoIterator<Item = (&'a super::DomainCoedge, crate::geometry::SpaceCurveRef<'a>)>,
) {
    let origin = measure.flux.origin;
    let (mut normal, mut linear, mut moment) = (Vector3::ZERO, Vector3::ZERO, Vector3::ZERO);
    for (coedge, curve) in coedges {
        let (from, to) = coedge.ends();
        let (lo, hi) = (from.0.min(to.0), from.0.max(to.0));
        // Spans over which both the pcurve and the curve are smooth, so that the gap between
        // them, which a fitted curve's error makes wave once a span, is smooth over each.
        let mut cuts = (0..=STRIP_SPANS)
            .map(|k| from.0 + (to.0 - from.0) * k as f64 / STRIP_SPANS as f64)
            .chain(coedge.pcurve.breaks(lo, hi))
            .chain(curve.breaks(lo, hi))
            .collect::<Vec<_>>();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        if to.0 < from.0 {
            cuts.reverse();
        }
        // From the face's origin to the pcurve's point, and on from there to the curve's, at the
        // ends of each span's pieces the way the loop runs.
        let points = cuts
            .iter()
            .tuple_windows()
            .flat_map(|(&a, &b)| {
                (0..SPAN_PIECES).map(move |k| a + (b - a) * k as f64 / SPAN_PIECES as f64)
            })
            .chain(cuts.last().copied())
            .map(|u| {
                let p = isometry * surface.point(coedge.pcurve.point(Umm(u)));
                (p - origin, curve.point(Umm(u)) - p)
            })
            .collect::<Vec<_>>();
        // The strip p + s g, s from 0 to 1, oriented by g × p' so that it carries the face's
        // boundary from the pcurve onto the curve: over a piece, its normal times its area is
        // a + s b, with p and g at the piece's middle. Summed over the pieces and over pairs of
        // them, and the two sums' errors, as the square of the pieces' length, cancelled.
        let sum = |step: usize| {
            let (mut n_sum, mut l_sum, mut m_sum) = (Vector3::ZERO, Vector3::ZERO, Vector3::ZERO);
            for (start, end) in points.iter().step_by(step).tuple_windows() {
                let (p, g) = ((start.0 + end.0) / 2., (start.1 + end.1) / 2.);
                let (a, b) = (g.cross(end.0 - start.0), g.cross(end.1 - start.1));
                let n = a + b / 2.;
                n_sum += n;
                l_sum += p * n + g * (a / 2. + b / 3.);
                m_sum += p * p * n / 2.;
            }
            [n_sum, l_sum, m_sum]
        };
        let ([n1, l1, m1], [n2, l2, m2]) = (sum(1), sum(2));
        normal += (4. * n1 - n2) / 3.;
        linear += (4. * l1 - l2) / 3.;
        moment += (4. * m1 - m2) / 3.;
    }
    // The loops run round the face's normal one way or the other, as the measure found.
    let sign = if same_sense != turned { 1. } else { -1. };
    measure.flux.normal += normal * sign;
    measure.flux.linear += linear * sign;
    measure.flux.moment += moment * sign;
    (measure.volume, measure.moment, measure.volume_error) = measure.flux.about(Point3::ZERO);
}

/// The face's area, integrated round its boundary to [`MEASURE_AGREEMENT`].
pub fn area(surface: &Surface, domain: &Domain) -> f64 {
    measure(
        surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        domain,
        MEASURE_AGREEMENT,
    )
    .area
}

/// The face's centre of area, in the part frame where `isometry` places the surface, integrated to
/// [`MEASURE_AGREEMENT`]; `None` when the area is zero.
pub fn centre(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    domain: &Domain,
) -> Option<Point3> {
    measure(surface, isometry, true, domain, MEASURE_AGREEMENT).centre()
}

/// The box of the parameters holding the coedge's pcurve between its ends, as
/// [`pcurve_range_box`] gives it.
fn pcurve_box(coedge: &super::DomainCoedge) -> (Point2, Point2) {
    let (from, to) = coedge.ends();
    pcurve_range_box(&coedge.pcurve, from, to)
}

/// The box of the parameters holding `pcurve` from `from` to `to`: exact for lines, polylines,
/// circles and ellipses, the last two to within rounding, whatever their radii, and to the
/// rounding of a NURBS map's control points.
pub(in crate::geometry) fn pcurve_range_box(
    pcurve: &crate::geometry::Pcurve,
    from: Umm,
    to: Umm,
) -> (Point2, Point2) {
    let origin = pcurve.origin();
    curve_range_box(
        pcurve.curve(),
        pcurve.isometry().raw(),
        from.0 - origin,
        to.0 - origin,
    )
}

fn certified_pcurve_box(
    pcurve: &crate::geometry::Pcurve,
    from: f64,
    to: f64,
) -> Option<(Point2, Point2)> {
    let origin = pcurve.origin();
    certified_curve_box(
        pcurve.curve(),
        pcurve.isometry(),
        from - origin,
        to - origin,
    )
}

fn certified_curve_box(
    curve: &crate::geometry::Curve<Vector2>,
    pose: golf_spaces::Rigid<Isometry<2>>,
    from: f64,
    to: f64,
) -> Option<(Point2, Point2)> {
    use crate::geometry::Curve;
    if !from.is_finite() || !to.is_finite() {
        return None;
    }

    let rectangle = |[x0, x1]: [f64; 2], [y0, y1]: [f64; 2]| {
        let b = Aabb::around(
            [
                Point2::new(x0, y0),
                Point2::new(x0, y1),
                Point2::new(x1, y0),
                Point2::new(x1, y1),
            ]
            .into_iter()
            .map(|p| pose * p),
        );
        (b.min, b.max)
    };
    let arc = |a: f64, b: f64, rx: f64, ry: f64| {
        let (cos, sin) = crate::geometry::surface::trig_ranges(a.min(b), a.max(b))?;
        Some(rectangle(cos.map(|v| rx * v), sin.map(|v| ry * v)))
    };
    let (lo, hi) = match curve {
        Curve::Mapped(m) => {
            let (a, b) = m.map().enclosing_range(from, to)?;
            return certified_curve_box(m.shape(), pose, a, b);
        }
        Curve::Coordinates(c) => rectangle(
            c.maps()[0].enclosing_range(from, to)?.into(),
            c.maps()[1].enclosing_range(from, to)?.into(),
        ),
        Curve::Circle(c) => {
            let angle = |u: f64| c.arc().signum() * u / c.radius();
            arc(angle(from), angle(to), c.radius(), c.radius())?
        }
        Curve::Ellipse(e) => arc(
            e.angle(Umm(from)),
            e.angle(Umm(to)),
            e.x_radius(),
            e.y_radius(),
        )?,
        Curve::Line(_) => {
            let a = pose * curve.point(Umm(from));
            let b = pose * curve.point(Umm(to));
            (a.min(b), a.max(b))
        }
        Curve::Polyline(_) | Curve::Nurbs(_) | Curve::Sinusoid(_) | Curve::Spiral(_) => {
            curve_range_box(curve, pose.raw(), from, to)
        }
    };
    let coefficient_scale = match curve {
        Curve::Sinusoid(s) => {
            (s.d().abs() * from.abs().max(to.abs()) + s.a().abs() + s.b().abs()).max_element()
        }
        Curve::Spiral(s) => {
            let reach = from.abs().max(to.abs());
            ((s.d().abs() + s.a1().abs() + s.b1().abs()) * reach + s.a().abs() + s.b().abs())
                .max_element()
        }
        _ => 0.,
    };
    let magnitude = lo
        .abs()
        .max(hi.abs())
        .max(pose.translation().abs())
        .max_element()
        .max(coefficient_scale);
    let pad = Vector2::splat(crate::geometry::enclosure_rounding(magnitude));
    let (lo, hi) = (lo - pad, hi + pad);
    (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

fn around_points(points: impl IntoIterator<Item = Point2>, by: f64) -> (Point2, Point2) {
    let (lo, hi) = points.into_iter().fold(
        (
            Point2::from([f64::INFINITY; 2]),
            Point2::from([f64::NEG_INFINITY; 2]),
        ),
        |(lo, hi), p| (lo.min(p), hi.max(p)),
    );
    (lo - Vector2::splat(by), hi + Vector2::splat(by))
}

fn nurbs_range_box(
    n: &crate::geometry::NurbsCurve<Vector2>,
    isometry: &Isometry<2>,
    lo: f64,
    hi: f64,
) -> (Point2, Point2) {
    let inner = n.spline();
    let (dom_lo, dom_hi) = inner.domain();
    let all_controls = || around_points(inner.control_points().map(|q| isometry * q), 0.);
    let active_box = |a: f64, b: f64| -> (Point2, Point2) {
        if a <= dom_lo && b >= dom_hi {
            return all_controls();
        }
        if a >= b {
            let p = isometry * inner.point(a);
            return (p, p);
        }
        if let Ok(seg) = inner.segment(a, b) {
            return around_points(seg.control_points().map(|q| isometry * q), 0.);
        }
        let deg = inner.degree();
        let knots = inner.knots();
        let first = knots.span(a).saturating_sub(deg);
        let last = knots.span(b);
        around_points(
            inner
                .control_points()
                .skip(first)
                .take(last.saturating_sub(first) + 1)
                .map(|q| isometry * q),
            0.,
        )
    };
    if lo >= dom_lo && hi <= dom_hi {
        return active_box(lo, hi);
    }
    if let Some(period) = n.period().filter(|&p| p.is_finite() && p > 0.)
        && (hi - lo) < period
    {
        let first_turn = (lo / period).floor();
        let last_turn = (hi / period).floor();
        if first_turn.is_finite() && last_turn.is_finite() {
            let mut box_lo = Point2::from([f64::INFINITY; 2]);
            let mut box_hi = Point2::from([f64::NEG_INFINITY; 2]);
            let mut any = false;
            for turn in first_turn as i64..=last_turn as i64 {
                let lap = turn as f64 * period;
                let a = (lo.max(lap) - lap).clamp(dom_lo, dom_hi);
                let b = (hi.min(lap + period) - lap).clamp(dom_lo, dom_hi);
                if a < b {
                    let (sub_lo, sub_hi) = active_box(a, b);
                    box_lo = box_lo.min(sub_lo);
                    box_hi = box_hi.max(sub_hi);
                    any = true;
                }
            }
            if any {
                return (box_lo, box_hi);
            }
        }
    }
    all_controls()
}

/// The box of `curve` placed by `isometry` from `lo` to `hi`, from its chord leaves, each end grown
/// by the leaf's sag; `None` where the leaves do not cover the range.
fn leaves_box(
    curve: &crate::geometry::Curve<Vector2>,
    isometry: &Isometry<2>,
    lo: f64,
    hi: f64,
) -> Option<(Point2, Point2)> {
    let leaves = curve.chord_leaves((lo, hi), &curve.leaf_limits());
    if !crate::geometry::meet::leaves_cover_range(&leaves, (lo, hi)) {
        return None;
    }
    let (mut box_lo, mut box_hi) =
        around_points([lo, hi].map(|u| isometry * curve.point(Umm(u))), 0.);
    for leaf in &leaves {
        let sag = Vector2::splat(leaf.bounds.sag);
        for end in leaf.ends {
            let p = isometry * end;
            box_lo = box_lo.min(p - sag);
            box_hi = box_hi.max(p + sag);
        }
    }
    Some((box_lo, box_hi))
}

/// [`pcurve_range_box`] for `curve` placed by `isometry`.
fn curve_range_box(
    curve: &crate::geometry::Curve<Vector2>,
    isometry: &Isometry<2>,
    from: f64,
    to: f64,
) -> (Point2, Point2) {
    let (lo, hi) = (from.min(to), from.max(to));
    if lo == hi {
        let p = isometry * curve.point(Umm(lo));
        return (p, p);
    }
    match curve {
        crate::geometry::Curve::Line(_) => {
            around_points([lo, hi].map(|u| isometry * curve.point(Umm(u))), 0.)
        }
        crate::geometry::Curve::Circle(c) => {
            let angle = |u: f64| c.arc().signum() * u / c.radius();
            conic_arc_box(isometry, (c.radius(), c.radius()), (angle(lo), angle(hi)))
        }
        crate::geometry::Curve::Ellipse(e) => conic_arc_box(
            isometry,
            (e.x_radius(), e.y_radius()),
            (e.angle(Umm(lo)), e.angle(Umm(hi))),
        ),
        crate::geometry::Curve::Polyline(p) => around_points(
            [lo, hi]
                .into_iter()
                .chain(p.corners().iter().copied().filter(|&u| lo < u && u < hi))
                .map(|u| isometry * curve.point(Umm(u))),
            0.,
        ),
        crate::geometry::Curve::Nurbs(n) => nurbs_range_box(n, isometry, lo, hi),
        crate::geometry::Curve::Sinusoid(s) => {
            let (box_lo, box_hi) = around_points(
                s.coordinate_extrema(isometry, lo, hi, [true, true])
                    .into_iter()
                    .map(|u| isometry * curve.point(Umm(u))),
                0.,
            );
            let coefficient_scale =
                (s.d().abs() * lo.abs().max(hi.abs()) + s.a().abs() + s.b().abs()).max_element();
            let magnitude = box_lo
                .abs()
                .max(box_hi.abs())
                .max(isometry.translation.abs())
                .max_element()
                .max(coefficient_scale);
            let pad = Vector2::splat(crate::geometry::enclosure_rounding(magnitude));
            (box_lo - pad, box_hi + pad)
        }
        crate::geometry::Curve::Spiral(s) => {
            leaves_box(curve, isometry, lo, hi).unwrap_or_else(|| {
                // The curve strays from its chord by at most its second derivative's bound times
                // the range squared over eight.
                let bend = s.second_most((lo, hi)) * (hi - lo) * (hi - lo) / 8.;
                around_points([lo, hi].map(|u| isometry * curve.point(Umm(u))), bend)
            })
        }
        crate::geometry::Curve::Mapped(m) => {
            let (low, high) = m.map().range_over(lo, hi);
            curve_range_box(m.shape(), isometry, low, high)
        }
        crate::geometry::Curve::Coordinates(c) => {
            let [(x_low, x_high), (y_low, y_high)] = [0, 1].map(|k| c.maps()[k].range_over(lo, hi));
            let corners = [
                Point2::new(x_low, y_low),
                Point2::new(x_low, y_high),
                Point2::new(x_high, y_low),
                Point2::new(x_high, y_high),
            ]
            .map(|corner| isometry * corner);
            around_points(corners, 0.)
        }
    }
}

/// The box of the arc of `(radii.0 cos θ, radii.1 sin θ)`, placed by `isometry`, between the
/// angles `angles`: its ends and the angles between them where a coordinate turns, grown by the
/// rounding of points that far from the origin.
fn conic_arc_box(
    isometry: &Isometry<2>,
    radii: (f64, f64),
    angles: (f64, f64),
) -> (Point2, Point2) {
    use core::f64::consts::PI;
    let (lo, hi) = (angles.0.min(angles.1), angles.0.max(angles.1));
    let (x, y) = (
        isometry.transform_vector(Vector2::new(radii.0, 0.)),
        isometry.transform_vector(Vector2::new(0., radii.1)),
    );
    let centre = isometry * Point2::ZERO;
    let at = |t: f64| {
        let (sin, cos) = real::sin_cos(t);
        centre + x * cos + y * sin
    };
    let (mut low, mut high) = (at(lo).min(at(hi)), at(lo).max(at(hi)));
    for axis in 0..2 {
        // Coordinate `axis` is `centre + x cos θ + y sin θ` there, which turns where
        // `tan θ = y / x` along that axis, once every half turn.
        let turn = real::atan2(y[axis], x[axis]);
        let first = ((lo - turn) / PI).ceil();
        // Two turns in a row are the coordinate's least and most.
        for k in 0..2 {
            let t = turn + (first + k as f64) * PI;
            if t <= hi {
                let p = at(t);
                low = low.min(p);
                high = high.max(p);
            }
        }
    }
    let rounding = rounding::of(centre.abs().max_element() + radii.0.max(radii.1));
    (
        low - Vector2::splat(rounding),
        high + Vector2::splat(rounding),
    )
}

/// The box round the face, in the part frame where `isometry` places the surface, for reports:
/// its [`extent_along`] each axis, with `edges` as there. Empty for a face with no loops.
pub fn tight_face_bounds<'e>(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    domain: &Domain,
    edges: &dyn Fn(crate::geometry::EdgeId) -> Option<crate::geometry::SpaceCurveRef<'e>>,
) -> Aabb<Vector3> {
    let mut corners = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for (axis, toward) in [Vector3::X, Vector3::Y, Vector3::Z].into_iter().enumerate() {
        if let Some((lo, hi)) = extent_along(surface, isometry, domain, toward, edges) {
            (corners[0][axis], corners[1][axis]) = (lo, hi);
        }
    }
    Aabb {
        min: Point3::from(corners[0]),
        max: Point3::from(corners[1]),
    }
}

/// The lowest and highest positions along unit `direction`, from the origin, of the face's points,
/// in the part frame where `isometry` places the surface: the least and greatest of the stationary
/// points of the position over the face's parameter box that are on the face
/// ([`Surface::stationary`]) and the extremes along its coedges: along the 3D curve `edges` gives
/// for a coedge's edge, in the same frame, and otherwise along its pcurve raised onto the surface.
/// Where a search for stationary points is crowded and may miss one, the least and greatest along
/// the face's leaf parts instead, grown by their sags. `None` for a face with no loops.
pub fn extent_along<'e>(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    domain: &Domain,
    direction: Vector3,
    edges: &dyn Fn(crate::geometry::EdgeId) -> Option<crate::geometry::SpaceCurveRef<'e>>,
) -> Option<(f64, f64)> {
    let (lo, hi) = domain.parameter_box()?;
    let placed = crate::geometry::Placed::borrowing(surface, *isometry);
    let along = Along {
        direction,
        local: placed.isometry.rotation().inverse() * direction,
        offset: (placed.isometry * Point3::ZERO).dot(direction),
        placed,
        lo,
        hi,
        crowded: Cell::new(false),
    };
    // A NURBS lies between the least and greatest positions of its control points.
    let net = match surface {
        Surface::Nurbs(n) => {
            let points = n
                .spline()
                .homogeneous()
                .iter()
                .map(|h| h.point())
                .collect_vec();
            let (least, most) = points
                .iter()
                .map(|p| p.dot(along.local))
                .minmax_by(f64::total_cmp)
                .into_option()?;
            // Each position is a sum of three products of a coordinate and the unit direction's.
            let error = rounding::over(3, rounding::size_of(points));
            if most - least <= error {
                return Some((least + along.offset, most + along.offset));
            }
            Some((least - error + along.offset, most + error + along.offset))
        }
        _ => None,
    };
    let edges = domain
        .loops
        .iter()
        .flat_map(|l| &l.coedges)
        .flat_map(|c| along.coedge(c, edges));
    let inside = along
        .stationary([lo, hi])
        .filter(|s| {
            domain.locate(s.at, rounding::of(rounding::size_of([lo, hi]))) != Location::Outside
        })
        .map(|s| s.value);
    let found = edges
        .chain(inside)
        .filter(|x| x.is_finite())
        .minmax_by(f64::total_cmp)
        .into_option();
    if !along.crowded.get() {
        return found;
    }
    let leaves = leaf_extent(surface, isometry, domain, direction);
    match (leaves, net) {
        (Some((a, b)), Some((c, d))) => Some((a.max(c), b.min(d))),
        (leaves, net) => leaves.or(net).or(found),
    }
}

/// The least and greatest along unit `direction`, in the part frame where `isometry` places the
/// surface, of the corners of the face's leaf parts ([`super::FaceLeafParts`]), grown by their
/// sags and by the rounding of the positions. `None` where the surface has no hierarchy.
fn leaf_extent(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    domain: &Domain,
    direction: Vector3,
) -> Option<(f64, f64)> {
    let parts = super::FaceLeafParts::of_face(surface, domain)?;
    let placed = parts
        .parts()
        .map(|part| part.placed(*isometry))
        .collect_vec();
    let (least, most) = placed
        .iter()
        .map(|part| part.along(direction))
        .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))?;
    // Each position is a sum of three products of a coordinate and the unit direction's.
    let error = rounding::over(3, rounding::size_of(placed.iter().flat_map(|p| p.corners)));
    Some((least - error, most + error))
}

/// The position along a direction over a face's surface placed in the part, and the face's
/// parameter box.
struct Along<'a> {
    placed: crate::geometry::PlacedRef<'a, Surface>,
    /// In the part frame.
    direction: Vector3,
    /// In the surface's frame.
    local: Vector3,
    /// The position of the surface's origin.
    offset: f64,
    lo: Point2,
    hi: Point2,
    /// Whether a search for stationary points was crowded, so that it may have missed one.
    crowded: Cell<bool>,
}

impl Along<'_> {
    /// The stationary points of the position over the rectangle from `lo` to `hi`, valued in the
    /// part frame. A crowded search sets [`Self::crowded`].
    fn stationary(
        &self,
        [lo, hi]: [Point2; 2],
    ) -> impl Iterator<Item = crate::geometry::Stationary<UVmm>> {
        let searched = self.placed.geometry.stationary(
            crate::geometry::Objective::Along(self.local),
            [UVmm(lo), UVmm(hi)],
        );
        self.crowded.set(self.crowded.get() || searched.crowded);
        searched
            .found
            .into_iter()
            .map(|s| crate::geometry::Stationary {
                value: s.value + self.offset,
                ..s
            })
    }

    /// The parameter a coedge holds, and its value, where its pcurve is a line along `u` or `v`,
    /// or within [`crate::geometry::BASE_TOLERANCE`] of one on the surface.
    fn iso(&self, coedge: &super::DomainCoedge) -> Option<(usize, f64)> {
        if let Some(iso) = coedge.pcurve.iso() {
            return Some(iso);
        }
        let crate::geometry::Curve::Nurbs(n) = coedge.pcurve.curve() else {
            return None;
        };
        let placement = coedge.pcurve.isometry();
        let points = n
            .spline()
            .control_points()
            .map(|p| placement.transform_point(p))
            .collect::<Vec<_>>();
        let (lo, hi) = points
            .iter()
            .fold(None, |held: Option<(Point2, Point2)>, &p| {
                Some(held.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))
            })?;
        (0..2).find_map(|k| {
            let drift = hi[k] - lo[k];
            // Twice the fastest the surface moves along the held parameter at the control points.
            let speed = points
                .iter()
                .map(|&p| self.placed.geometry.derivatives(UVmm(p))[k].length())
                .fold(0., f64::max);
            (hi[1 - k] - lo[1 - k] > drift && 2. * drift * speed <= crate::geometry::BASE_TOLERANCE)
                .then_some((k, (lo[k] + hi[k]) / 2.))
        })
    }

    /// Positions along the coedge among which are its least and greatest: those at its ends and
    /// where the position along it is stationary, except along a side of the face's parameter
    /// box, where [`Self::stationary`] over the box finds them.
    fn coedge<'e>(
        &self,
        coedge: &super::DomainCoedge,
        edges: &dyn Fn(crate::geometry::EdgeId) -> Option<crate::geometry::SpaceCurveRef<'e>>,
    ) -> Vec<f64> {
        let (from, to) = coedge.ends();
        let raised = crate::geometry::meet::Raised {
            surface: &self.placed,
            pcurve: &coedge.pcurve,
        };
        let size = rounding::size_of([self.lo, self.hi]);
        let near = |a: f64, b: f64| rounding::params_equal(a, b, size);
        let end_points = [from, to].map(|u| raised.at(u.0));
        let ends = end_points.map(|p| p.dot(self.direction));
        // The extremes along the coedge are found to the base tolerance, the precision of a
        // record built exactly.
        let stop = rounding::stop(
            crate::geometry::BASE_TOLERANCE,
            rounding::size_of(end_points),
        );
        // On a plane the position is `local.x u + local.y v` past the origin's.
        if let Surface::Plane(_) = self.placed.geometry {
            let across = Vector2::new(self.local.x, self.local.y);
            let rate = across.length();
            if rounding::sign(rate, rounding::of(self.local.length())) != Sign::Positive {
                return ends.to_vec();
            }
            return crate::geometry::meet::extent(
                &coedge.pcurve,
                (from.0, to.0),
                across / rate,
                stop,
            )
            .map(|s| s.value * rate + self.offset)
            .to_vec();
        }
        match self.iso(coedge) {
            Some((k, at)) if near(at, self.lo[k]) || near(at, self.hi[k]) => ends.to_vec(),
            // Along `u` or `v` inside the box, on a surface where that is not a line or conic in
            // space: the stationary points along a side of a narrow rectangle.
            Some((k, at)) if raised.sinusoid().is_none() => {
                let (box_lo, box_hi) = super::pcurve_range_box(&coedge.pcurve, from, to);
                let (a, b) = (box_lo[1 - k], box_hi[1 - k]);
                let width = ISO_WIDTH * (self.hi[k] - self.lo[k]);
                // On both sides, so that where a crease of the surface crosses the coedge, one
                // of the two rectangles has the crossing as an extreme along both.
                [
                    (self.lo[k].max(at - width), at),
                    (at, self.hi[k].min(at + width)),
                ]
                .into_iter()
                .flat_map(|(near_lo, near_hi)| {
                    let (mut lo, mut hi) = (Point2::splat(near_lo), Point2::splat(near_hi));
                    (lo[1 - k], hi[1 - k]) = (a, b);
                    self.stationary([lo, hi])
                })
                .filter(|s| near(s.at.0[k], at))
                .map(|s| s.value)
                .chain(ends)
                .collect()
            }
            // The edge's own curve, which shares the pcurve's `u`, keeps proven leaves; a raised
            // pcurve's are estimated afresh for each search.
            _ => {
                let range = (from.0, to.0);
                let found = match coedge.kind {
                    super::CoedgeKind::Edge { edge, .. } => edges(edge).map(|curve| {
                        crate::geometry::meet::extent(&curve, range, self.direction, stop)
                    }),
                    super::CoedgeKind::Limit(_) => None,
                };
                found
                    .unwrap_or_else(|| {
                        crate::geometry::meet::extent(&raised, range, self.direction, stop)
                    })
                    .map(|s| s.value)
                    .to_vec()
            }
        }
    }
}

/// The width, as a share of the face's parameter box, of the rectangle one of whose sides is a
/// coedge along `u` or `v` inside the box: a design value, not a rounding bound.
const ISO_WIDTH: f64 = 1e-3;

/// The least and greatest of `n · direction` over the outward unit normals `n` of a face of
/// `surface`, placed by `isometry`, whose normal is the surface's where `same_sense`.
pub(in crate::geometry) fn normal_extent_along<'e>(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    same_sense: bool,
    domain: &Domain,
    direction: Vector3,
    edges: &dyn Fn(crate::geometry::EdgeId) -> Option<crate::geometry::SpaceCurveRef<'e>>,
) -> Option<(f64, f64)> {
    let sense = match same_sense {
        true => 1.,
        false => -1.,
    };
    let (lo, hi) = domain.parameter_box()?;
    let local = isometry.rotation().inverse() * direction;
    let ordered = |a: f64, b: f64| (a.min(b), a.max(b));
    let per_radian = match surface {
        Surface::Plane(_) => {
            let value = sense * local.z;
            return Some((value, value));
        }
        Surface::Sphere(s) => {
            let centre = (*isometry * Point3::ZERO).dot(direction);
            let (near, far) = extent_along(surface, isometry, domain, direction, edges)?;
            return Some(ordered(
                sense * (near - centre) / s.radius(),
                sense * (far - centre) / s.radius(),
            ));
        }
        Surface::Cylinder(_) | Surface::Cone(_) => super::u_per_radian(surface)?,
        _ => {
            let (least, most) = normal_stationary(surface, domain, local)?;
            return Some(ordered(sense * least, sense * most));
        }
    };
    // Turning by `θ` about the axis turns the normal with it, so along `local` the normal is
    // `a (x cos θ + y sin θ) + b z` for the normal `(a, 0, b)` at `θ = 0`.
    let [du, dv] = surface.derivatives(UVmm(Point2::new(0., (lo.y + hi.y) / 2.)));
    let n = du.cross(dv).try_normalize_over(f64::MIN_POSITIVE)? * sense;
    let (cos_part, sin_part, level) = (n.x * local.x, n.x * local.y, n.z * local.z);
    let at = |theta: f64| {
        let (sin, cos) = real::sin_cos(theta);
        level + cos_part * cos + sin_part * sin
    };
    let reach = real::hypot(cos_part, sin_part);
    let (from, to) = (lo.x / per_radian, hi.x / per_radian);
    if domain.wraps(0) || to - from >= TAU {
        return Some((level - reach, level + reach));
    }
    let peak = real::atan2(sin_part, cos_part);
    let (near, far) = ordered(at(from), at(to));
    Some((
        match super::turns_through(from, to, peak + PI) {
            true => level - reach,
            false => near,
        },
        match super::turns_through(from, to, peak) {
            true => level + reach,
            false => far,
        },
    ))
}

/// The least and greatest of `n·direction`, for the unit normal `n` along `S_u × S_v`, over the
/// face: of the points on it that [`Surface::normal_stationary_inside`] gives over its parameter
/// box, and of [`CoedgeNormals::extremes`] along each coedge. `None` for a face with no loops.
fn normal_stationary(surface: &Surface, domain: &Domain, direction: Vector3) -> Option<(f64, f64)> {
    let (lo, hi) = domain.parameter_box()?;
    let size = (hi - lo).length();
    let edges = domain.loops.iter().flat_map(|l| &l.coedges).flat_map(|c| {
        let normals = CoedgeNormals {
            surface,
            pcurve: &c.pcurve,
            middle: (lo + hi) / 2.,
            step: NORMAL_STEP * size,
        };
        let (from, to) = c.ends();
        normals.extremes((from.0.min(to.0), from.0.max(to.0)), direction)
    });
    let inside = surface
        .normal_stationary_inside(direction, [UVmm(lo), UVmm(hi)])
        .into_iter()
        .filter(|s| {
            domain.locate(s.at, rounding::of(rounding::size_of([lo, hi]))) != Location::Outside
        })
        .map(|s| s.value);
    edges
        .chain(inside)
        .filter(|x| x.is_finite())
        .minmax_by(f64::total_cmp)
        .into_option()
}

/// Steps along a coedge at which [`normal_stationary`] takes the slope of the normal's component.
const COEDGE_SAMPLES: usize = 32;
/// Steps of the golden-section search for an extreme between two of those steps.
pub(in crate::geometry) const GOLDEN_STEPS: usize = 60;
/// The step, as a share of the diagonal of a face's parameter box, of the differences that stand
/// in for derivatives of the normal along a coedge where the surface gives none.
const NORMAL_STEP: f64 = 1e-6;

/// The unit normal of a surface along `S_u × S_v` along a pcurve; where the surface has none, the
/// normal approached from `middle`.
struct CoedgeNormals<'a> {
    surface: &'a Surface,
    pcurve: &'a crate::geometry::Pcurve,
    middle: Point2,
    /// The step in the parameters of the differences that stand in for derivatives.
    step: f64,
}

impl CoedgeNormals<'_> {
    fn at(&self, t: f64, direction: Vector3) -> f64 {
        let uv = self.pcurve.point(Umm(t)).0;
        self.surface
            .normal_toward(uv, self.middle - uv)
            .map_or(f64::NAN, |n| n.dot(direction))
    }

    /// The sign of the derivative of [`Self::at`], within its rounding.
    fn slope(&self, t: f64, direction: Vector3) -> Sign {
        let uv = self.pcurve.point(Umm(t)).0;
        let tangent = self.pcurve.tangent(Umm(t));
        if let Some((_, [nu, nv])) = self.surface.normal_turn(uv, self.step) {
            let size = nu.length() * tangent.x.abs() + nv.length() * tangent.y.abs();
            return rounding::sign(
                (nu * tangent.x + nv * tangent.y).dot(direction),
                rounding::of(size),
            );
        }
        let dt = self.step / tangent.length();
        // The values are at most 1.
        rounding::sign(
            (self.at(t + dt, direction) - self.at(t - dt, direction)) / (2. * dt),
            rounding::of(1. / dt),
        )
    }

    /// The values at the ends of `range` and at each extreme between two samples of the slope
    /// that differ in sign beyond rounding, with none between them.
    fn extremes(&self, (from, to): (f64, f64), direction: Vector3) -> Vec<f64> {
        let samples = (0..=COEDGE_SAMPLES)
            .map(|k| from + (to - from) * k as f64 / COEDGE_SAMPLES as f64)
            .chain(self.pcurve.breaks(from, to))
            .sorted_by(f64::total_cmp)
            .map(|t| (t, self.slope(t, direction)))
            .filter(|(_, sign)| matches!(sign, Sign::Positive | Sign::Negative))
            .collect_vec();
        let turns = samples
            .iter()
            .tuple_windows()
            .filter(|((_, a), (_, b))| a != b)
            .map(|(&(low, a), &(high, _))| {
                let sign = match a {
                    Sign::Positive => -1.,
                    _ => 1.,
                };
                let t = golden_minimum(low, high, GOLDEN_STEPS, |t| sign * self.at(t, direction));
                self.at(t, direction)
            });
        [from, to]
            .map(|t| self.at(t, direction))
            .into_iter()
            .chain(turns)
            .collect()
    }
}

/// The middle of the interval from `low` to `high` that a golden-section search for the least
/// `score` narrows to in `steps` steps.
pub(in crate::geometry) fn golden_minimum(
    mut low: f64,
    mut high: f64,
    steps: usize,
    score: impl Fn(f64) -> f64,
) -> f64 {
    let ratio = (5f64.sqrt() - 1.) / 2.;
    let (mut x, mut y) = (high - (high - low) * ratio, low + (high - low) * ratio);
    let (mut at_x, mut at_y) = (score(x), score(y));
    for _ in 0..steps {
        match at_x < at_y {
            true => {
                (high, y, at_y) = (y, x, at_x);
                x = high - (high - low) * ratio;
                at_x = score(x);
            }
            false => {
                (low, x, at_x) = (x, y, at_y);
                y = low + (high - low) * ratio;
                at_y = score(y);
            }
        }
    }
    (low + high) / 2.
}

#[cfg(test)]
mod certificate_tests {
    use super::*;

    #[test]
    fn a_sinusoid_bounds_the_angular_step_before_squaring()
    -> Result<(), crate::geometry::GeometryError> {
        use std::f64::consts::PI;
        use std::f64::consts::TAU;
        let (sin, cos) = real::sin_cos(PI / 32.);
        let omega = 1e-180;
        let span = TAU / omega;
        let curve = crate::geometry::Curve::Sinusoid(crate::geometry::Sinusoid::new(
            Vector2::ZERO,
            Vector2::new(cos, sin),
            Vector2::new(-sin, cos),
            omega,
            span,
        )?);
        let (_, hi) = certified_curve_box(&curve, golf_spaces::Rigid::IDENTITY, 0., span)
            .expect("finite disk");
        assert!(curve.point(Umm((TAU - PI / 32.) / omega)).x <= hi.x);
        Ok(())
    }

    #[test]
    fn curve_range_box_handles_sinusoid_nurbs_polyline_ext_and_reversed_ranges() {
        use std::f64::consts::TAU;

        const BOX_ROUNDING: f64 = 1e-11;
        let id = Isometry::<2>::IDENTITY;

        // Multi-turn sinusoid with drift |d_x| > omega * r_x (monotone in x) and oscillatory y.
        let sin = crate::geometry::Curve::Sinusoid(
            crate::geometry::Sinusoid::new(
                Vector2::new(5., 0.1),
                Vector2::new(0.2, 1.0),
                Vector2::new(0.0, 0.5),
                TAU,
                3.5,
            )
            .expect("valid sinusoid"),
        );
        let (s_lo, s_hi) = curve_range_box(&sin, &id, 0.25, 3.25);
        let (s_lo_rev, s_hi_rev) = curve_range_box(&sin, &id, 3.25, 0.25);
        assert_eq!((s_lo, s_hi), (s_lo_rev, s_hi_rev));
        for k in 0..=500 {
            let u = 0.25 + 3.0 * k as f64 / 500.;
            let p = sin.point(Umm(u));
            assert!(p.x >= s_lo.x - BOX_ROUNDING && p.x <= s_hi.x + BOX_ROUNDING);
            assert!(p.y >= s_lo.y - BOX_ROUNDING && p.y <= s_hi.y + BOX_ROUNDING);
        }

        // Multi-turn sinusoid placed far from the origin (1e6) with rounding-padded enclosure.
        let far_sin = crate::geometry::Curve::Sinusoid(
            crate::geometry::Sinusoid::new(
                Vector2::new(0., 0.),
                Vector2::new(1., 0.),
                Vector2::new(0., 2.),
                TAU,
                1.0,
            )
            .expect("valid sinusoid"),
        );
        let far_iso = Isometry::<2>::translation(1e6, -1e6);
        let (f_lo, f_hi) = curve_range_box(&far_sin, &far_iso, 0., 1.);
        let expected_pad = crate::geometry::enclosure_rounding(1e6 + 2.);
        for k in 0..=200 {
            let u = k as f64 / 200.;
            let p = far_iso * far_sin.point(Umm(u));
            assert!(
                p.x >= f_lo.x && p.x <= f_hi.x,
                "{p:?} outside [{f_lo:?}, {f_hi:?}]"
            );
            assert!(
                p.y >= f_lo.y && p.y <= f_hi.y,
                "{p:?} outside [{f_lo:?}, {f_hi:?}]"
            );
        }
        assert!((f_hi.x - (1e6 + 1.)).abs() <= 2. * expected_pad);
        assert!((f_lo.y - (-1e6 - 2.)).abs() <= 2. * expected_pad);

        // Open NURBS sub-range is tighter than full control box.
        let open_nurbs = crate::geometry::Curve::Nurbs(
            crate::geometry::NurbsCurve::new(
                crate::nurbs::Spline::bezier(vec![
                    Point2::new(0., 0.),
                    Point2::new(1., 10.),
                    Point2::new(2., 0.),
                    Point2::new(3., -10.),
                ])
                .expect("cubic bezier"),
            )
            .expect("valid nurbs"),
        );
        let (full_lo, full_hi) = curve_range_box(&open_nurbs, &id, 0., 1.);
        let (sub_lo, sub_hi) = curve_range_box(&open_nurbs, &id, 0., 0.25);
        assert!(sub_hi.x < full_hi.x);
        assert!(sub_lo.y > full_lo.y);
        for k in 0..=40 {
            let u = 0.25 * k as f64 / 40.;
            let p = open_nurbs.point(Umm(u));
            assert!(p.x >= sub_lo.x - BOX_ROUNDING && p.x <= sub_hi.x + BOX_ROUNDING);
            assert!(p.y >= sub_lo.y - BOX_ROUNDING && p.y <= sub_hi.y + BOX_ROUNDING);
        }

        // Closed periodic NURBS straddling seam [span - 0.5, span + 0.5] and shifted lap.
        let closed_knots =
            crate::nurbs::KnotVector::new(vec![-1., 0., 1., 2., 3., 4., 5., 6.], 2, true)
                .expect("closed quadratic knots");
        let closed_pts = vec![
            Point2::new(1., 0.),
            Point2::new(1., 1.),
            Point2::new(-1., 1.),
            Point2::new(-1., -1.),
            Point2::new(1., -1.),
        ];
        let closed_nurbs = crate::geometry::Curve::Nurbs(
            crate::geometry::NurbsCurve::new(
                crate::nurbs::Spline::new(closed_knots, closed_pts, None).expect("closed nurbs"),
            )
            .expect("valid closed nurbs"),
        );
        let span = closed_nurbs.span();
        let (seam_lo, seam_hi) = curve_range_box(&closed_nurbs, &id, span - 0.4, span + 0.4);
        for k in 0..=80 {
            let u = (span - 0.4) + 0.8 * k as f64 / 80.;
            let p = closed_nurbs.point(Umm(u));
            assert!(p.x >= seam_lo.x - BOX_ROUNDING && p.x <= seam_hi.x + BOX_ROUNDING);
            assert!(p.y >= seam_lo.y - BOX_ROUNDING && p.y <= seam_hi.y + BOX_ROUNDING);
        }

        // Polyline: sub-range excludes excluded corners, and extrapolated range includes linear extension.
        let poly = crate::geometry::Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                Point2::new(0., 0.),
                Point2::new(2., 0.),
                Point2::new(2., 5.),
            ])
            .expect("valid polyline"),
        );
        let (p_lo, p_hi) = curve_range_box(&poly, &id, 0.5, 1.5);
        assert_eq!(p_lo, Point2::new(0.5, 0.));
        assert_eq!(p_hi, Point2::new(1.5, 0.));
        let (ext_lo, ext_hi) = curve_range_box(&poly, &id, -1.0, poly.span() + 2.0);
        assert_eq!(ext_lo, Point2::new(-1., 0.));
        assert_eq!(ext_hi, Point2::new(2., 7.));
    }
}
