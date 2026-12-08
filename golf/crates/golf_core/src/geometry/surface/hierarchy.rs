/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Each surface cut into quad leaves by one rule: a leaf is flat enough when its bounds meet a pair
//! of limits ([`QuadLimits`]), its normals turning through at most a set angle and the surface
//! within a share of its diagonal of the bilinear patch through its corners. Each kind of surface
//! has its own pair. The leaves and the hierarchy they make are in the surface's own frame.
//!
//! The bounds are exact for planes, cylinders and cones; proven for spheres and tori from their
//! second derivatives, for extrusions and revolutions from their curves' leaves where those are
//! proven, for a NURBS from the Bézier net each leaf keeps, and for an offset from the bounds on
//! its derivatives each leaf keeps. A sweep's and a loft's leaves are a grid, with sags from bounds
//! on their second derivatives, proven for a sweep and estimated for a loft that has none, and
//! normals estimated from their corners'.

use core::f64::consts::FRAC_PI_4;
use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::borrow::Cow;
use std::sync::Arc;
use std::sync::OnceLock;

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::segment_distance;

use super::Cone;
use super::Extrusion;
use super::Revolution;
use super::Surface;
use super::SurfaceBounds;
use crate::geometry::ChordBounds;
use crate::geometry::ChordLeaf;
use crate::geometry::Curve;
use crate::geometry::Isometry;
use crate::geometry::UVmm;
use crate::geometry::Umm;
pub use crate::nurbs::LeafData;
pub use crate::nurbs::NURBS_SURFACE_LIMITS;
pub use crate::nurbs::QuadBounds;
pub use crate::nurbs::QuadLeaf;
pub use crate::nurbs::QuadLimits;
pub use crate::nurbs::SurfaceHierarchy;
use crate::nurbs::cut_to_limits;
use crate::nurbs::halved;
use crate::nurbs::rectangle_corners;

/// Limits for a cylinder, on its exact bounds.
pub const CYLINDER_LIMITS: QuadLimits = QuadLimits {
    turn: FRAC_PI_4,
    sag: 0.4,
};
/// Limits for a cone, on its exact bounds.
pub const CONE_LIMITS: QuadLimits = QuadLimits {
    turn: FRAC_PI_4,
    sag: 0.4,
};
/// Limits for a sphere, on its bounds from its second derivatives.
pub const SPHERE_LIMITS: QuadLimits = QuadLimits {
    turn: FRAC_PI_4,
    sag: 0.4,
};
/// Limits for a torus, on its bounds from its second derivatives.
pub const TORUS_LIMITS: QuadLimits = QuadLimits {
    turn: FRAC_PI_4,
    sag: 0.4,
};
/// Limits for an extrusion, on its section's leaves.
pub const EXTRUSION_LIMITS: QuadLimits = QuadLimits {
    turn: FRAC_PI_4,
    sag: 0.4,
};
/// Limits for a revolution, on its profile's leaves and the arcs round its axis.
pub const REVOLUTION_LIMITS: QuadLimits = QuadLimits {
    turn: FRAC_PI_4,
    sag: 0.4,
};
/// Limits for an offset, on the bounds of its certified patches.
pub const OFFSET_LIMITS: QuadLimits = QuadLimits {
    turn: FRAC_PI_4,
    sag: 0.4,
};

/// How many times the most angle between its corners' normals an estimated leaf's normals may
/// turn from its heading.
const NORMAL_MARGIN: f64 = 2.;

/// A surface's hierarchy, built the first time it is asked for and shared by the surface's clones,
/// whether made before or after it was built.
#[derive(Clone, Default)]
pub(in crate::geometry) struct KeptSurfaceHierarchy(Arc<OnceLock<SurfaceHierarchy>>);

impl KeptSurfaceHierarchy {
    pub(in crate::geometry) fn get_or_init(
        &self,
        build: impl FnOnce() -> SurfaceHierarchy,
    ) -> &SurfaceHierarchy {
        self.0.get_or_init(build)
    }
}

impl core::fmt::Debug for KeptSurfaceHierarchy {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("KeptSurfaceHierarchy")
            .finish_non_exhaustive()
    }
}

impl Surface {
    /// The surface's hierarchy over at least the part of the rectangle from `lo` to `hi` inside
    /// the surface's own, kept on the surface or built for this call; `None` for a mesh.
    pub fn hierarchy(&self, lo: UVmm, hi: UVmm) -> Option<Cow<'_, SurfaceHierarchy>> {
        let (lo, hi) = (lo.0.min(hi.0), lo.0.max(hi.0));
        let built = |leaves: Vec<QuadLeaf>, proven: bool| {
            Some(Cow::Owned(SurfaceHierarchy::boxed(
                leaves,
                proven,
                LeafData::None,
            )))
        };
        match self {
            Surface::Nurbs(s) => Some(Cow::Borrowed(s.hierarchy())),
            Surface::Offset(s) => Some(Cow::Borrowed(s.hierarchy())),
            Surface::Sweep(s) => Some(Cow::Borrowed(s.hierarchy())),
            Surface::Loft(s) => Some(match s.short_of_estimated(lo, hi) {
                true => Cow::Owned(s.grid_over([lo, hi])),
                false => Cow::Borrowed(s.hierarchy()),
            }),
            Surface::Mesh(_) => None,
            Surface::Plane(_)
            | Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Sphere(_)
            | Surface::Torus(_)
            | Surface::Extrusion(_)
            | Surface::Revolution(_) => {
                let (leaves, proven) = self.closed_leaves(lo, hi);
                built(leaves, proven)
            }
        }
    }

    /// The part from `lo` to `hi`, inside its rectangle, of leaf `k` of `hierarchy`, the surface's
    /// over some rectangle. Its corners are the surface's points there; its bounds hold over it, by
    /// the same means as the leaf's.
    pub fn part(&self, hierarchy: &SurfaceHierarchy, k: usize, lo: Point2, hi: Point2) -> QuadLeaf {
        let leaf = hierarchy.leaf(k);
        if lo == leaf.lo && hi == leaf.hi {
            return leaf;
        }
        if let Some(net) = hierarchy.net(k) {
            return net.part(lo, hi);
        }
        if let Some(bounds) = hierarchy.derivative_bounds(k) {
            return self.bounded_leaf(lo, hi, Some(bounds));
        }
        match self {
            Surface::Plane(_)
            | Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Sphere(_)
            | Surface::Torus(_) => self.analytic_leaf(lo, hi),
            Surface::Extrusion(e) => {
                let section = ChordLeaf {
                    domain: (leaf.lo.x, leaf.hi.x),
                    ends: [leaf.corners[0], leaf.corners[1]].map(|p| p.truncate()),
                    bounds: ChordBounds {
                        sag: leaf.bounds.sag,
                        heading: Vector2::new(-leaf.bounds.heading.y, leaf.bounds.heading.x),
                        spread: leaf.bounds.spread,
                    },
                };
                extrusion_leaf(
                    &section_part(e.section(), e.placed(), &section, lo.x, hi.x),
                    lo.y,
                    hi.y,
                )
            }
            Surface::Revolution(r) => {
                let profile = profile_piece(r.profile(), r.placed(), lo.y, hi.y);
                revolution_leaf(r, &profile, lo.x, hi.x)
            }
            Surface::Sweep(s) => {
                self.bounded_leaf(lo, hi, s.derivative_bounds(UVmm(lo), UVmm(hi)).as_ref())
            }
            // Leaves whose bounds hold over all of their parts; a mesh has no hierarchy.
            Surface::Loft(_) | Surface::Offset(_) | Surface::Nurbs(_) | Surface::Mesh(_) => {
                scaled_part(&leaf, self.corners(lo, hi), lo, hi)
            }
        }
    }

    /// The surface's points at the corners of the rectangle from `lo` to `hi`, in the order of
    /// [`QuadLeaf::corners`].
    fn corners(&self, lo: Point2, hi: Point2) -> [Point3; 4] {
        rectangle_corners(lo, hi).map(|uv| self.point(UVmm(uv)))
    }

    /// The leaves over the rectangle from `lo` to `hi` of a plane, cylinder, cone, sphere, torus,
    /// extrusion or revolution, cut to the kind's limits, and whether their bounds are proven; none
    /// for other surfaces.
    fn closed_leaves(&self, lo: Point2, hi: Point2) -> (Vec<QuadLeaf>, bool) {
        let rectangles = |us: Vec<f64>, vs: Vec<f64>, limits: &QuadLimits| {
            let first = us.windows(2).flat_map(|u| {
                vs.windows(2)
                    .map(move |v| (Point2::new(u[0], v[0]), Point2::new(u[1], v[1])))
            });
            let mut cut = Vec::new();
            for (lo, hi) in first {
                cut_to_limits(
                    ((), self.analytic_leaf(lo, hi)),
                    |_, leaf, axis| {
                        halved(leaf.lo, leaf.hi, axis)
                            .map(|(lo, hi)| ((), self.analytic_leaf(lo, hi)))
                    },
                    limits,
                    &mut cut,
                );
            }
            (cut.into_iter().map(|(_, leaf)| leaf).collect(), true)
        };
        match self {
            Surface::Plane(_) => (vec![self.analytic_leaf(lo, hi)], true),
            Surface::Cylinder(c) => rectangles(
                turns(lo.x, hi.x, c.radius(), CYLINDER_LIMITS.turn),
                vec![lo.y, hi.y],
                &CYLINDER_LIMITS,
            ),
            Surface::Cone(c) => rectangles(
                turns(lo.x, hi.x, c.u_scale(), CONE_LIMITS.turn),
                cone_heights(c, lo.y, hi.y),
                &CONE_LIMITS,
            ),
            Surface::Sphere(s) => rectangles(
                turns(lo.x, hi.x, s.radius(), SPHERE_LIMITS.turn),
                turns(lo.y, hi.y, s.radius(), SPHERE_LIMITS.turn),
                &SPHERE_LIMITS,
            ),
            Surface::Torus(t) => rectangles(
                turns(lo.x, hi.x, t.major_radius(), TORUS_LIMITS.turn),
                turns(lo.y, hi.y, t.minor_radius(), TORUS_LIMITS.turn),
                &TORUS_LIMITS,
            ),
            Surface::Extrusion(e) => extrusion_leaves(e, lo, hi),
            Surface::Revolution(r) => revolution_leaves(r, lo, hi),
            _ => (Vec::new(), true),
        }
    }

    /// The leaf over the rectangle from `lo` to `hi` of a plane, cylinder, cone, sphere or torus,
    /// which turns less than half way round each way, with its bounds in closed form.
    fn analytic_leaf(&self, lo: Point2, hi: Point2) -> QuadLeaf {
        let h = hi - lo;
        let bounds = match self {
            Surface::Plane(_) => QuadBounds {
                sag: 0.,
                heading: Vector3::Z,
                spread: 0.,
            },
            Surface::Cylinder(c) => {
                let r = c.radius();
                let turn = h.x / r;
                let (sin, cos) = real::sin_cos((lo.x + hi.x) / (2. * r));
                QuadBounds {
                    sag: arc_sag(r, turn),
                    heading: Vector3::new(cos, sin, 0.),
                    spread: turn / 2.,
                }
            }
            Surface::Cone(c) => cone_bounds(c, lo, hi),
            Surface::Sphere(s) => {
                let r = s.radius();
                globe_bounds(
                    (h.x * h.x + h.y * h.y) / (8. * r),
                    lo.midpoint(hi) / r,
                    h / r,
                )
            }
            Surface::Torus(t) => {
                let (big, small) = (t.major_radius(), t.minor_radius());
                let [uu, _, vv] = self.second_bounds(UVmm(lo), UVmm(hi)).value;
                let sag = (uu * h.x * h.x + vv * h.y * h.y) / 8.;
                let middle = Point2::new((lo.x + hi.x) / (2. * big), (lo.y + hi.y) / (2. * small));
                match big > small {
                    true => globe_bounds(sag, middle, Vector2::new(h.x / big, h.y / small)),
                    // A torus whose tube reaches its axis turns its normals over there.
                    false => QuadBounds {
                        sag,
                        heading: Vector3::Z,
                        spread: PI,
                    },
                }
            }
            _ => QuadBounds {
                sag: f64::INFINITY,
                heading: Vector3::Z,
                spread: PI,
            },
        };
        QuadLeaf {
            lo,
            hi,
            corners: self.corners(lo, hi),
            bounds,
        }
    }

    /// [`bounded_leaf`] of the surface.
    fn bounded_leaf(&self, lo: Point2, hi: Point2, bounds: Option<&SurfaceBounds>) -> QuadLeaf {
        bounded_leaf(
            &|uv| self.point(UVmm(uv)),
            &|uv| self.derivatives(UVmm(uv)),
            lo,
            hi,
            bounds,
        )
    }
}

/// The leaf over the rectangle from `lo` to `hi` of a surface whose points are `point` and first
/// derivatives `derivatives`, and whose derivatives `bounds` bound there: its sag
/// `(M_uu·h_u² + M_vv·h_v²) / 8`, and its heading the normal at its middle. Its normals turn from
/// that at most as fast as `|S_uu × S_v + S_u × S_uv|` over `|S_u × S_v|` along `u`, and the same
/// with `u` and `v` swapped along `v`, over half its sides. With no bounds, its sag is infinite and
/// its normals unbounded.
pub(super) fn bounded_leaf(
    point: &impl Fn(Point2) -> Point3,
    derivatives: &impl Fn(Point2) -> [Vector3; 2],
    lo: Point2,
    hi: Point2,
    bounds: Option<&SurfaceBounds>,
) -> QuadLeaf {
    let unbounded = QuadBounds {
        sag: f64::INFINITY,
        heading: Vector3::Z,
        spread: PI,
    };
    let bounds = match bounds {
        None => unbounded,
        Some(SurfaceBounds {
            first: [fu, fv],
            second: [uu, uv, vv],
            minimum_jacobian,
        }) => {
            let h = hi - lo;
            let sag = (uu * h.x * h.x + vv * h.y * h.y) / 8.;
            let [su, sv] = derivatives(lo.midpoint(hi));
            let turning =
                (h.x * (uu * fv + fu * uv) + h.y * (uv * fv + fu * vv)) / (2. * minimum_jacobian);
            let spread = turning + rounding::of(1.);
            match su.cross(sv).try_normalize_over(rounding::of(fu * fv)) {
                Some(heading) if spread < PI => QuadBounds {
                    sag,
                    heading,
                    spread,
                },
                _ => QuadBounds { sag, ..unbounded },
            }
        }
    };
    QuadLeaf {
        lo,
        hi,
        corners: rectangle_corners(lo, hi).map(point),
        bounds,
    }
}

/// The part from `lo` to `hi`, with corners `corners`, of `leaf`, whose sag is
/// `(M_uu·h_u² + M_vv·h_v²) / 8` for bounds that hold over all of it: the leaf's sag scaled by the
/// square of the larger share of its sides the part takes, and the leaf's normals.
fn scaled_part(leaf: &QuadLeaf, corners: [Point3; 4], lo: Point2, hi: Point2) -> QuadLeaf {
    let (whole, h) = (leaf.hi - leaf.lo, hi - lo);
    let share = |axis: usize| match whole[axis] > 0. {
        true => h[axis] / whole[axis],
        false => 0.,
    };
    let share = share(0).max(share(1));
    QuadLeaf {
        lo,
        hi,
        corners,
        bounds: QuadBounds {
            sag: leaf.bounds.sag * share * share,
            ..leaf.bounds
        },
    }
}

/// A unit direction about the normals at the corners whose first derivatives are `derivatives`,
/// and [`NORMAL_MARGIN`] times the most angle they make with it; `PI` where they do not turn less
/// than a right angle.
pub(super) fn estimated_normals(derivatives: [[Vector3; 2]; 4]) -> (Vector3, f64) {
    crate::nurbs::cone(derivatives.into_iter().map(|[su, sv]| su.cross(sv)))
        .map_or((Vector3::Z, PI), |(heading, spread)| {
            (heading, (spread * NORMAL_MARGIN).min(PI))
        })
}

/// The cuts from `lo` to `hi` of a parameter that is `radius` times an angle, into as few equal
/// parts as turn through at most `turn` each. The surface repeats after a whole turn, so cuts
/// that would go round more than once cover one turn from the end nearer zero.
fn turns(lo: f64, hi: f64, radius: f64, turn: f64) -> Vec<f64> {
    let whole = TAU * radius.abs();
    let (lo, hi) = match hi - lo - rounding::of(lo.abs().max(hi.abs())) > whole {
        false => (lo, hi),
        true if lo.abs() <= hi.abs() => (lo, lo + whole),
        true => (hi - whole, hi),
    };
    let parts = (hi - lo) / radius.abs() / turn;
    let count = (parts - rounding::of(parts)).ceil().max(1.) as usize;
    (0..=count)
        .map(|k| match k == count {
            true => hi,
            false => lo + (hi - lo) * k as f64 / count as f64,
        })
        .collect()
}

/// How far an arc of `radius` turning through `turn` is from its chord: `2 r sin²(turn / 4)`.
fn arc_sag(radius: f64, turn: f64) -> f64 {
    let quarter = real::sin(turn / 4.);
    2. * radius.abs() * quarter * quarter
}

/// The bounds of a sphere, or a torus, over angles `turns` round each way about `middle`, with sag
/// `sag`: its normal at `(u, v)` is `(cos v cos u, cos v sin u, sin v)`, which turns by at most
/// half each angle from the middle's.
fn globe_bounds(sag: f64, middle: Point2, turns: Vector2) -> QuadBounds {
    let (sin_u, cos_u) = real::sin_cos(middle.x);
    let (sin_v, cos_v) = real::sin_cos(middle.y);
    QuadBounds {
        sag,
        heading: Vector3::new(cos_v * cos_u, cos_v * sin_u, sin_v),
        spread: ((turns.x + turns.y) / 2.).min(PI),
    }
}

/// The heights from `lo` to `hi` of a cone, cut at its apex where that is between them.
fn cone_heights(cone: &Cone, lo: f64, hi: f64) -> Vec<f64> {
    match cone.apex() {
        Some(apex) if rounding::splits(apex, lo, hi) => vec![lo, apex, hi],
        _ => vec![lo, hi],
    }
}

/// The bounds of a cone from `lo` to `hi`: each circle across it is within its arc's sag of the
/// chord between the leaf's sides. The normals turn round the axis by no more than the arc, or
/// point anywhere where the leaf crosses the apex.
fn cone_bounds(cone: &Cone, lo: Point2, hi: Point2) -> QuadBounds {
    let scale = cone.u_scale();
    let turn = (hi.x - lo.x) / scale;
    let (sin, cos) = real::sin_cos((lo.x + hi.x) / (2. * scale));
    // A cut within rounding of an end can leave both sides of the apex in one leaf.
    let [low, high] = [lo.y, hi.y].map(|v| v.mul_add(cone.slope(), cone.radius()));
    let radius = |v: f64| cone.radius() + v * cone.slope();
    let sag = arc_sag(radius(lo.y).abs().max(radius(hi.y).abs()), turn);
    if low.min(high) < 0. && low.max(high) > 0. {
        return QuadBounds {
            sag,
            heading: Vector3::Z,
            spread: PI,
        };
    }
    let side = if low.abs() > high.abs() { low } else { high }.signum();
    match (Vector3::new(cos, sin, -cone.slope()) * side).try_normalize() {
        Some(heading) => QuadBounds {
            sag,
            heading,
            spread: (turn / 2.).min(PI),
        },
        None => QuadBounds {
            sag,
            heading: Vector3::Z,
            spread: PI,
        },
    }
}

/// The leaves of `curve`, placed by `placed`, over `lo` to `hi` of its parameter, in order, and
/// whether their bounds are proven: those [`Curve::leaves_over`] builds for the range, or else the
/// curve's own, those at the ends cut there. A closed curve's own leaves repeat each period.
fn curve_leaves(
    curve: &Curve<Vector2>,
    placed: golf_spaces::Rigid<Isometry<2>>,
    lo: f64,
    hi: f64,
) -> (Vec<ChordLeaf<Vector2>>, bool) {
    let place = |leaf: ChordLeaf<Vector2>| ChordLeaf {
        ends: leaf.ends.map(|p| placed.transform_point(p)),
        bounds: ChordBounds {
            heading: placed.transform_vector(leaf.bounds.heading),
            ..leaf.bounds
        },
        ..leaf
    };
    if let Some((leaves, proven)) = curve.leaves_over((lo, hi)) {
        return (leaves.into_iter().map(place).collect(), proven);
    }
    let (limits, span) = (curve.leaf_limits(), curve.span());
    let shifts = match curve.period() {
        Some(period) => {
            let first = (lo / period).floor() as i64;
            let last = ((hi / period).ceil() as i64).max(first + 1);
            (first..last).map(|k| k as f64 * period).collect::<Vec<_>>()
        }
        None => vec![0.],
    };
    let leaves = shifts
        .into_iter()
        .flat_map(|shift| {
            let (from, to) = ((lo - shift).max(0.), (hi - shift).min(span));
            let leaves = match from <= to {
                true => curve.chord_leaves((from, to), &limits),
                false => Vec::new(),
            };
            leaves.into_iter().map(move |leaf| {
                let placed = place(leaf);
                ChordLeaf {
                    domain: (placed.domain.0 + shift, placed.domain.1 + shift),
                    ..placed
                }
            })
        })
        .collect();
    // The curve's own leaves' bounds are proven where a bound on its second derivative is known.
    (leaves, curve.second_most((0., span)).is_some())
}

/// The piece of `curve`, placed by `placed`, from `lo` to `hi`, as one leaf: within the furthest of
/// its leaves' sags and their ends' distances from its chord, and its tangents within the most any
/// leaf's turns from the leaves' mean heading, with its leaves' spread.
fn profile_piece(
    curve: &Curve<Vector2>,
    placed: golf_spaces::Rigid<Isometry<2>>,
    lo: f64,
    hi: f64,
) -> ChordLeaf<Vector2> {
    let (leaves, _) = curve_leaves(curve, placed, lo, hi);
    let ends = [lo, hi].map(|u| placed.transform_point(curve.point(Umm(u))));
    if let [only] = leaves.as_slice() {
        return *only;
    }
    let sag = leaves
        .iter()
        .map(|l| {
            let off = l.ends.map(|p| segment_distance(&ends, p));
            l.bounds.sag + off[0].max(off[1])
        })
        .fold(0f64, f64::max);
    let heading = leaves
        .iter()
        .map(|l| l.bounds.heading)
        .sum::<Vector2>()
        .try_normalize_over(rounding::over(leaves.len(), 1.));
    let bounds = match heading {
        Some(heading) => ChordBounds {
            sag,
            heading,
            spread: leaves
                .iter()
                .map(|l| l.bounds.heading.angle(heading) + l.bounds.spread)
                .fold(0f64, f64::max)
                .min(PI),
        },
        None => ChordBounds {
            sag,
            heading: Vector2::X,
            spread: PI,
        },
    };
    ChordLeaf {
        domain: (lo, hi),
        ends,
        bounds,
    }
}

/// The part from `lo` to `hi`, inside its domain, of `leaf`, a leaf of `curve` placed by `placed`.
fn section_part(
    curve: &Curve<Vector2>,
    placed: golf_spaces::Rigid<Isometry<2>>,
    leaf: &ChordLeaf<Vector2>,
    lo: f64,
    hi: f64,
) -> ChordLeaf<Vector2> {
    let shift = match curve.period() {
        Some(period) => (leaf.domain.0 / period).floor() * period,
        None => 0.,
    };
    let unshifted = ChordLeaf {
        domain: (leaf.domain.0 - shift, leaf.domain.1 - shift),
        ..*leaf
    };
    let part = curve.part(&placed, &unshifted, (lo - shift, hi - shift));
    ChordLeaf {
        domain: (lo, hi),
        ..part
    }
}

/// The leaf of an extrusion over `section`, a leaf of its placed section, from height `lo` to `hi`:
/// within the section leaf's sag of the bilinear patch, which is flat, and its normals the
/// section's tangents turned by a right angle in the plane.
fn extrusion_leaf(section: &ChordLeaf<Vector2>, lo: f64, hi: f64) -> QuadLeaf {
    let [p, q] = section.ends;
    let h = section.bounds.heading;
    QuadLeaf {
        lo: Point2::new(section.domain.0, lo),
        hi: Point2::new(section.domain.1, hi),
        corners: [p.extend(lo), q.extend(lo), p.extend(hi), q.extend(hi)],
        bounds: QuadBounds {
            sag: section.bounds.sag,
            heading: Vector3::new(h.y, -h.x, 0.),
            spread: section.bounds.spread.min(PI),
        },
    }
}

/// The leaves of an extrusion over `lo` to `hi`: one along `v` for each leaf of its section, cut to
/// [`EXTRUSION_LIMITS`]; and whether their bounds are proven.
fn extrusion_leaves(e: &Extrusion, lo: Point2, hi: Point2) -> (Vec<QuadLeaf>, bool) {
    let (sections, proven) = curve_leaves(e.section(), e.placed(), lo.x, hi.x);
    let mut cut = Vec::new();
    for section in sections {
        let leaf = extrusion_leaf(&section, lo.y, hi.y);
        cut_to_limits(
            (section, leaf),
            |section, leaf, axis| match axis {
                0 => halved(leaf.lo, leaf.hi, 0).map(|(a, b)| {
                    let part = section_part(e.section(), e.placed(), section, a.x, b.x);
                    let leaf = extrusion_leaf(&part, lo.y, hi.y);
                    (part, leaf)
                }),
                _ => halved(leaf.lo, leaf.hi, 1)
                    .map(|(a, b)| (*section, extrusion_leaf(section, a.y, b.y))),
            },
            &EXTRUSION_LIMITS,
            &mut cut,
        );
    }
    (cut.into_iter().map(|(_, leaf)| leaf).collect(), proven)
}

/// The leaf of a revolution over `profile`, a leaf of its placed profile, from `lo` to `hi` round
/// its axis. A point of it is within the profile leaf's sag of the profile's chord turned about the
/// axis, and that within the sag of an arc at the chord's furthest from the axis of the bilinear
/// patch. Its normals are within the profile leaf's spread of its heading turned across, and then
/// turn round the axis with the arc.
fn revolution_leaf(r: &Revolution, profile: &ChordLeaf<Vector2>, lo: f64, hi: f64) -> QuadLeaf {
    let scale = r.u_scale();
    let turned = |u: f64, p: Point2| {
        let (sin, cos) = real::sin_cos(u / scale);
        Point3::new(p.x * cos, p.x * sin, p.y)
    };
    let [p, q] = profile.ends;
    let turn = (hi - lo) / scale;
    let (sin, cos) = real::sin_cos((lo + hi) / (2. * scale));
    let h = profile.bounds.heading;
    let heading = Vector3::new(h.y * cos, h.y * sin, -h.x);
    let spread = (profile.bounds.spread + turn / 2.).min(PI);
    // Past the axis the normal turns over; a leaf on both sides of it has normals every way.
    let sag = profile.bounds.sag;
    let (heading, spread) = match r.past_axis() {
        true if p.x.max(q.x) + sag < 0. => (-heading, spread),
        true if p.x.min(q.x) - sag < 0. => (heading, PI),
        _ => (heading, spread),
    };
    QuadLeaf {
        lo: Point2::new(lo, profile.domain.0),
        hi: Point2::new(hi, profile.domain.1),
        corners: [turned(lo, p), turned(hi, p), turned(lo, q), turned(hi, q)],
        bounds: QuadBounds {
            sag: sag + arc_sag(p.x.abs().max(q.x.abs()), turn),
            heading,
            spread,
        },
    }
}

/// The leaves of a revolution over `lo` to `hi`: for each leaf of its profile, as many round the
/// axis as turn through at most [`REVOLUTION_LIMITS`]' turn each, cut to those limits; and whether
/// their bounds are proven.
fn revolution_leaves(r: &Revolution, lo: Point2, hi: Point2) -> (Vec<QuadLeaf>, bool) {
    let around = turns(lo.x, hi.x, r.u_scale(), REVOLUTION_LIMITS.turn);
    let (profiles, proven) = curve_leaves(r.profile(), r.placed(), lo.y, hi.y);
    let mut cut = Vec::new();
    for profile in profiles {
        for arc in around.windows(2) {
            let leaf = revolution_leaf(r, &profile, arc[0], arc[1]);
            cut_to_limits(
                (profile, leaf),
                |profile, leaf, axis| match axis {
                    0 => halved(leaf.lo, leaf.hi, 0)
                        .map(|(a, b)| (*profile, revolution_leaf(r, profile, a.x, b.x))),
                    _ => halved(leaf.lo, leaf.hi, 1).map(|(a, b)| {
                        let part = section_part(r.profile(), r.placed(), profile, a.y, b.y);
                        let leaf = revolution_leaf(r, &part, a.x, b.x);
                        (part, leaf)
                    }),
                },
                &REVOLUTION_LIMITS,
                &mut cut,
            );
        }
    }
    (cut.into_iter().map(|(_, leaf)| leaf).collect(), proven)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_patch_covers_rounding_in_its_normal() {
        let a = 2f64.powi(-27);
        let su = Vector3::new(1. + a, 1., 0.);
        let sv = Vector3::new(1., 1. - a, 1.);
        let bounds = SurfaceBounds {
            first: [su.length(), sv.length()],
            second: [0.; 3],
            minimum_jacobian: 1.,
        };
        let leaf = bounded_leaf(
            &|p| su * p.x + sv * p.y,
            &|_| [su, sv],
            Point2::ZERO,
            Point2::ONE,
            Some(&bounds),
        );
        let exact = Vector3::new(1., -(1. + a), -a * a);
        assert!(leaf.bounds.heading.angle(exact) <= leaf.bounds.spread);
    }

    #[test]
    fn nearly_parallel_derivatives_give_an_unbounded_normal() {
        for (separation, spread) in [(0.5e-12, PI), (2e-12, rounding::of(1.))] {
            let sv = Vector3::new(1., separation, 0.);
            let bounds = SurfaceBounds {
                first: [1., sv.length()],
                second: [0.; 3],
                minimum_jacobian: separation,
            };
            let leaf = bounded_leaf(
                &|p| Vector3::X * p.x + sv * p.y,
                &|_| [Vector3::X, sv],
                Point2::ZERO,
                Point2::ONE,
                Some(&bounds),
            );
            assert_eq!(leaf.bounds.spread, spread);
        }
    }

    #[test]
    fn a_cone_leaf_straddling_an_unsplit_apex_covers_both_normals() {
        let cone = Cone::new(0., FRAC_PI_4).expect("valid cone");
        for (lo, count) in [(-0.5e-12, 2), (-2e-12, 3)] {
            let cuts = cone_heights(&cone, lo, 1.);
            assert_eq!(cuts.len(), count);
            let bounds = cone_bounds(&cone, Point2::new(0., lo), Point2::new(1., cuts[1]));
            assert_eq!(bounds.spread, if count == 2 { PI } else { 0.5 });
        }
    }

    #[test]
    fn cuts_going_round_more_than_once_cover_one_turn_from_the_end_nearer_zero() {
        let whole = TAU * 2.;
        assert_eq!(
            turns(0., 1e300, 2., FRAC_PI_4),
            turns(0., whole, 2., FRAC_PI_4)
        );
        assert_eq!(
            turns(-1e300, 1., 2., FRAC_PI_4),
            turns(1. - whole, 1., 2., FRAC_PI_4)
        );
        assert_eq!(turns(0., whole, 2., FRAC_PI_4).len(), 9);
        let cone = Surface::Cone(Cone::new(2., FRAC_PI_4).expect("valid cone"));
        let wide = cone
            .hierarchy(UVmm::new(-1e300, 0.), UVmm::new(0., 1.))
            .expect("a cone has a hierarchy");
        let once = cone
            .hierarchy(UVmm::new(-whole, 0.), UVmm::new(0., 1.))
            .expect("a cone has a hierarchy");
        assert_eq!(wide.len(), once.len());
    }

    #[test]
    fn nearly_opposite_profile_headings_give_an_unbounded_normal() {
        for (separation, expected) in [(1e-12, Vector2::X), (3e-12, Vector2::Y)] {
            let line = crate::geometry::Polyline::new(vec![
                Point2::ZERO,
                Point2::X,
                Point2::new(0., separation),
            ])
            .expect("two opposite segments");
            let profile = Curve::from(line);
            let piece = profile_piece(&profile, golf_spaces::Rigid::IDENTITY, 0., profile.span());
            assert_eq!(piece.bounds.heading, expected);
            assert_eq!(piece.bounds.spread == PI, expected == Vector2::X);
        }
    }
}
