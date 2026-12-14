/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Intersections of surfaces in closed form, where the pair has one.

use golf_bvh::Aabb;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::Axis;
use crate::geometry::Surface;
use crate::intersect::Branch;
use crate::intersect::SurfaceIntersection;
use crate::intersect::analytic::Analytic;
use crate::intersect::march;
use crate::intersect::pieces;

/// How near to parallel, as the sine of the angle between them, two directions must be to count as
/// parallel.
const PARALLEL: f64 = 1e-12;

/// The curves where `a` and `b` meet near `bounds`. Pairs with a closed form get it; the others
/// are marched within `bounds`. `tolerance` is how far apart, in millimetres, two surfaces may be
/// and still be one: refused where it is not finite and above zero; by default golf's base
/// tolerance, or the rounding of the box's largest coordinate where that is larger.
pub fn surfaces<'a, 'b>(
    a: impl Into<crate::geometry::PlacedOwnerRef<'a, Surface>>,
    b: impl Into<crate::geometry::PlacedOwnerRef<'b, Surface>>,
    bounds: &Aabb<Vector3>,
    tolerance: impl golf_spaces::IntoTolerance,
) -> Result<SurfaceIntersection, crate::intersect::IntersectError> {
    let tolerance = tolerance.into_tolerance()?.resolve(
        crate::geometry::BASE_TOLERANCE,
        rounding::size_of([bounds.min, bounds.max]),
    );
    let a = a.into();
    let b = b.into();
    Ok(
        in_closed_form(a, b, bounds, tolerance, || None).unwrap_or_else(|| {
            if same_surface(a, b, bounds, tolerance, &|_| true) {
                return SurfaceIntersection::COINCIDENT;
            }
            marched(a, b, bounds, tolerance, None, &[], &[])
        }),
    )
}

/// Where two surfaces meet in closed form near `bounds`, where they have one. Two planes, or two
/// surfaces turned about axes, are one where they keep within `tolerance` of each other over the
/// box, whatever the angle between their normals or axes, or else, where their normals or axes are
/// within [`MOST_SAME_TURN`] of parallel, over the box `over` gives, where it gives one.
pub(in crate::intersect) fn in_closed_form(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
    over: impl FnOnce() -> Option<Aabb<Vector3>>,
) -> Option<SurfaceIntersection> {
    let (x, y) = (Analytic::of(a)?, Analytic::of(b)?);
    if one_over(&x, &y, bounds, tolerance)
        || (nearly_parallel(&x, &y) && over().is_some_and(|o| one_over(&x, &y, &o, tolerance)))
    {
        return Some(SurfaceIntersection::COINCIDENT);
    }
    either_way(&x, &y, tolerance)
}

/// Whether two planes' normals, or two turned surfaces' axes, are within [`MOST_SAME_TURN`] of
/// parallel, so that they may be one over a box smaller than the one they are met near.
fn nearly_parallel(x: &Analytic, y: &Analytic) -> bool {
    match (*x, *y) {
        (Analytic::Plane { normal: n, .. }, Analytic::Plane { normal: m, .. }) => {
            n.cross(m).length() <= MOST_SAME_TURN
        }
        _ => match (turned_about(x), turned_about(y)) {
            (Some((_, p)), Some((_, q))) => p.cross(q).length() <= MOST_SAME_TURN,
            _ => false,
        },
    }
}

/// Whether two surfaces meet in closed form anywhere.
pub(in crate::intersect) fn has_closed_form(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    tolerance: f64,
) -> bool {
    Analytic::of(a)
        .zip(Analytic::of(b))
        .is_some_and(|(x, y)| either_way(&x, &y, tolerance).is_some())
}

fn either_way(x: &Analytic, y: &Analytic, tolerance: f64) -> Option<SurfaceIntersection> {
    closed_form(x, y, tolerance).or_else(|| closed_form(y, x, tolerance))
}

/// Whether `y` is one with `x` within `tolerance` over `bounds`, whatever the angle between their
/// normals or axes.
fn one_over(x: &Analytic, y: &Analytic, bounds: &Aabb<Vector3>, tolerance: f64) -> bool {
    let corners = (0..8).map(|i| {
        let pick = |k: usize, lo: f64, hi: f64| if i >> k & 1 == 0 { lo } else { hi };
        Point3::new(
            pick(0, bounds.min.x, bounds.max.x),
            pick(1, bounds.min.y, bounds.max.y),
            pick(2, bounds.min.z, bounds.max.z),
        )
    });
    let centre = bounds.min + (bounds.max - bounds.min) * 0.5;
    // How far a turn about `pivot` that takes `from` to `to`, both unit, moves a point of the box:
    // the distance from `pivot` times |to - from|, which is twice the sine of half the angle.
    let turning = |pivot: Point3, from: Vector3, to: Vector3| {
        let far = corners
            .clone()
            .map(|c| (c - pivot).length())
            .fold(0., f64::max);
        far * (to - from).length()
    };
    let (onto, moved) = match (*x, *y) {
        (Analytic::Plane { normal: n, .. }, Analytic::Plane { origin, normal: m }) => {
            let pivot = centre - m * (centre - origin).dot(m);
            let normal = n * n.dot(m).signum();
            (
                Analytic::Plane {
                    origin: pivot,
                    normal,
                },
                turning(pivot, m, normal),
            )
        }
        (
            Analytic::Cylinder {
                origin: o1,
                axis: a1,
                radius: r1,
            },
            Analytic::Cylinder {
                origin: o2,
                axis: a2,
                radius: r2,
            },
        ) => {
            // A point's distances from two axes differ by at most the distance from its foot on
            // either axis to the other axis.
            let (Ok(p), Ok(q)) = (Axis::new(o1, a1), Axis::new(o2, a2)) else {
                return false;
            };
            let apart = p
                .furthest_from(&q, p.span_over(bounds))
                .max(q.furthest_from(&p, q.span_over(bounds)));
            return apart + (r1 - r2).abs() <= tolerance;
        }
        _ => {
            let (Some((o1, a1)), Some((o2, a2))) = (turned_about(x), turned_about(y)) else {
                return false;
            };
            let pivot = o2 + a2 * (centre - o2).dot(a2);
            let axis = a1 * a1.dot(a2).signum();
            let on_axis = o1 + a1 * (pivot - o1).dot(a1);
            let origin = on_axis + axis * (o2 - pivot).dot(a2);
            let onto = match *y {
                Analytic::Cone {
                    radius, half_angle, ..
                } => Analytic::Cone {
                    origin,
                    axis,
                    radius,
                    half_angle,
                },
                Analytic::Torus { major, minor, .. } => Analytic::Torus {
                    centre: origin,
                    axis,
                    major,
                    minor,
                },
                Analytic::Plane { .. } | Analytic::Cylinder { .. } | Analytic::Sphere { .. } => {
                    return false;
                }
            };
            (onto, turning(pivot, a2, axis) + (on_axis - pivot).length())
        }
    };
    moved <= tolerance
        && either_way(x, &onto, tolerance - moved).is_some_and(|found| found.coincident)
}

/// Where two surfaces with no closed form meet near the box, or that they are one. Neighbouring
/// pieces of one loft or sweep meet along their shared sides ([`pieces::neighbours`]); other
/// surfaces are marched from the middles of `regions`, or a grid over `bounds` where there are
/// none, and from `seeds`, each branch ended where it crosses one of the `known` stretches where
/// its corrector stops by it. Surfaces that are one are not looked for.
pub(in crate::intersect) fn marched(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
    regions: Option<&[Aabb<Vector3>]>,
    seeds: &[Point3],
    known: &[crate::intersect::face::Known<'_>],
) -> SurfaceIntersection {
    pieces::neighbours(a, b, bounds, tolerance).unwrap_or_else(|| {
        SurfaceIntersection::new(
            march::march(a, b, bounds, tolerance, regions, seeds, known),
            false,
        )
    })
}

/// Points of a grid over the box, each way, projected onto a surface to test two for being one;
/// also how many of them must be looked at.
pub(in crate::intersect) const SAME_GRID: usize = 4;
/// The most points each way of a grid over the box, doubled from [`SAME_GRID`] while fewer than
/// that many points are looked at.
const SAME_GRID_MOST: usize = 16;
/// How many times the tolerance over the grid's spacing the normals of two surfaces that are one
/// may turn apart.
pub(in crate::intersect) const SAME_TURN: f64 = 10.;
/// The sine of the most the normals of two surfaces that are one may turn apart, however small the
/// box.
pub(in crate::intersect) const MOST_SAME_TURN: f64 = 0.05;

/// Whether `a` and `b` are one surface within the box: every point of `a` nearest a point of a grid
/// over the box, of those inside it and reached along `a`'s normal, and that `inside` holds, is on
/// `b` within `tolerance`, with the two surfaces' normals along one line there. Where fewer than
/// [`SAME_GRID`] points are looked at and `inside` left some out, the grid is made finer, up to
/// [`SAME_GRID_MOST`] points each way; with fewer still, they are not one.
pub(in crate::intersect) fn same_surface(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
    inside: &dyn Fn(&Point3) -> bool,
) -> bool {
    let size = bounds.max - bounds.min;
    // Two surfaces within the tolerance of each other across the box, as two fits of one shape,
    // turn apart by up to about the tolerance over the spacing of the grid's points.
    let spacing = size.length() / SAME_GRID as f64;
    let turn = (SAME_TURN * tolerance / spacing).clamp(PARALLEL.sqrt(), MOST_SAME_TURN);
    let (mut tested, mut left_out) = (0, false);
    let mut n = SAME_GRID;
    // No point of a finer grid is one of a coarser grid's, so none is looked at twice.
    while n <= SAME_GRID_MOST && (n == SAME_GRID || left_out) {
        let at = |i: usize| (i as f64 + 0.5) / n as f64;
        let grid = (0..n).flat_map(|i| (0..n).flat_map(move |j| (0..n).map(move |k| (i, j, k))));
        for (i, j, k) in grid {
            let q = bounds.min + size * Vector3::new(at(i), at(j), at(k));
            let Some((p, na, _)) = march::nearest(a, &q, None, 0.) else {
                return false;
            };
            // A point of `a` reached at an end of its parameters, where `a` stops, is not nearest
            // across it: two surfaces that only meet there, as the pieces of a loft do, would be
            // found one there.
            let off = q - p;
            let across = (off - na * off.dot(na)).length() > tolerance;
            if across
                || (0..3)
                    .any(|x| p[x] < bounds.min[x] - tolerance || p[x] > bounds.max[x] + tolerance)
            {
                continue;
            }
            if !inside(&p) {
                left_out = true;
                continue;
            }
            let Some((r, nb, _)) = march::nearest(b, &p, None, 0.) else {
                return false;
            };
            if (r - p).length() > tolerance || na.cross(nb).length() > turn {
                return false;
            }
            tested += 1;
        }
        if tested >= SAME_GRID {
            return true;
        }
        n *= 2;
    }
    false
}

/// The closed form for `x` against `y`, in that order, where there is one.
fn closed_form(x: &Analytic, y: &Analytic, tolerance: f64) -> Option<SurfaceIntersection> {
    // The curves, and whether the surfaces only touch along them.
    let (branches, touching) = match (*x, *y) {
        (
            Analytic::Plane {
                origin: p,
                normal: n,
            },
            Analytic::Plane {
                origin: q,
                normal: m,
            },
        ) => {
            let direction = n.cross(m);
            if direction.length() <= rounding::of(1.) {
                return Some(match (q - p).dot(n).abs() <= tolerance {
                    true => SurfaceIntersection::COINCIDENT,
                    false => SurfaceIntersection::new(Vec::new(), false),
                });
            }
            // The point on both planes nearest the first plane's origin; |n × m|² keeps its
            // precision for planes nearly parallel.
            let origin = p + direction.cross(n) * ((q - p).dot(m) / direction.length_squared());
            let direction = direction.normalize();
            (vec![Branch::Line { origin, direction }], false)
        }
        (
            Analytic::Plane {
                origin: p,
                normal: n,
            },
            Analytic::Cylinder {
                origin: o,
                axis: a,
                radius: r,
            },
        ) if a.cross(n).length() > PARALLEL => {
            let along = a.dot(n);
            if along.abs() <= PARALLEL {
                // The axis is along the plane: lines where the plane cuts the circle across it.
                let d = (o - p).dot(n);
                let side = n.cross(a).normalize();
                let foot = o - n * d;
                let line = |h: f64| Branch::Line {
                    origin: foot + side * h,
                    direction: a,
                };
                match (r - d.abs()).abs() <= tolerance {
                    true => (vec![line(0.)], true),
                    false if d.abs() < r => {
                        let half = (r * r - d * d).sqrt();
                        (vec![line(half), line(-half)], false)
                    }
                    false => (Vec::new(), false),
                }
            } else {
                // An ellipse: its minor axis across both the axis and the normal, its major the
                // radius stretched by the slant.
                let centre = o + a * ((p - o).dot(n) / along);
                let minor = a.cross(n).normalize();
                let major = n.cross(minor).normalize();
                let ellipse = Branch::Ellipse {
                    centre,
                    major,
                    normal: n,
                    radii: (r / along.abs(), r),
                    start: 0.,
                };
                (vec![ellipse], false)
            }
        }
        (
            Analytic::Plane {
                origin: p,
                normal: n,
            },
            Analytic::Sphere {
                centre: c,
                radius: r,
            },
        ) => {
            let d = (c - p).dot(n);
            match d.abs() < r - tolerance {
                true => {
                    let circle = Branch::Circle {
                        centre: c - n * d,
                        normal: n,
                        radius: (r * r - d * d).sqrt(),
                    };
                    (vec![circle], false)
                }
                false => (Vec::new(), false),
            }
        }
        (
            Analytic::Sphere {
                centre: c1,
                radius: r1,
            },
            Analytic::Sphere {
                centre: c2,
                radius: r2,
            },
        ) => {
            let d = (c2 - c1).length();
            if d <= tolerance {
                return Some(match (r1 - r2).abs() <= tolerance {
                    true => SurfaceIntersection::COINCIDENT,
                    false => SurfaceIntersection::new(Vec::new(), false),
                });
            }
            let along = (r1 * r1 - r2 * r2 + d * d) / (2. * d);
            let normal = (c2 - c1) / d;
            match along.abs() < r1 - tolerance {
                true => {
                    let circle = Branch::Circle {
                        centre: c1 + normal * along,
                        normal,
                        radius: (r1 * r1 - along * along).sqrt(),
                    };
                    (vec![circle], false)
                }
                false => (Vec::new(), false),
            }
        }
        (
            Analytic::Cylinder {
                origin: o1,
                axis: a1,
                radius: r1,
            },
            Analytic::Cylinder {
                origin: o2,
                axis: a2,
                radius: r2,
            },
        ) if a1.cross(a2).length() <= PARALLEL => {
            // Parallel axes: lines through where the two circles across them meet.
            let offset = (o2 - o1) - a1 * (o2 - o1).dot(a1);
            let d = offset.length();
            if d <= tolerance {
                return Some(match (r1 - r2).abs() <= tolerance {
                    true => SurfaceIntersection::COINCIDENT,
                    false => SurfaceIntersection::new(Vec::new(), false),
                });
            }
            // How far towards the second axis the lines are from the first.
            let along = (r1 * r1 - r2 * r2 + d * d) / (2. * d);
            let x = offset / d;
            let y = a1.cross(x);
            let line = |a: f64, h: f64| Branch::Line {
                origin: o1 + x * a + y * h,
                direction: a1,
            };
            // How far apart the surfaces are where they come nearest, side by side or one inside
            // the other; where they touch, the line is on the first's circle, towards the second's
            // axis or away from it.
            let gap = (d - (r1 + r2)).abs().min((d - (r1 - r2).abs()).abs());
            if gap <= tolerance {
                (vec![line(r1 * along.signum(), 0.)], true)
            } else if along.abs() > r1 {
                (Vec::new(), false)
            } else {
                let half = (r1 * r1 - along * along).sqrt();
                (vec![line(along, half), line(along, -half)], false)
            }
        }
        (
            Analytic::Cylinder {
                origin: o1,
                axis: a1,
                radius: r1,
            },
            Analytic::Cylinder {
                origin: o2,
                axis: a2,
                radius: r2,
            },
        ) if (r1 - r2).abs() <= tolerance
            && (o2 - o1).dot(a1.cross(a2).normalize()).abs() <= tolerance =>
        {
            // Equal radii and axes that meet: ellipses in the two planes halving the angles
            // between the axes, through where the axes meet.
            let across = a1.cross(a2);
            let s = (o2 - o1).cross(a2).dot(across) / across.length_squared();
            let origin = o1 + a1 * s;
            let mut branches = Vec::new();
            for normal in [(a1 - a2).normalize(), (a1 + a2).normalize()] {
                let plane = Analytic::Plane { origin, normal };
                branches.extend(closed_form(&plane, x, tolerance)?.branches);
            }
            (branches, false)
        }
        (
            Analytic::Plane {
                origin: p,
                normal: n,
            },
            Analytic::Cone {
                origin: o,
                axis: a,
                radius,
                half_angle,
            },
        ) if apex(o, a, radius, half_angle).is_some_and(|v| (v - p).dot(n).abs() <= tolerance)
            && a.cross(n).length() > PARALLEL =>
        {
            let slope = real::tan(half_angle);
            rulings(o - a * (radius / slope), a, slope, n)
        }
        (
            Analytic::Plane {
                origin: p,
                normal: n,
            },
            Analytic::Cone {
                origin: o,
                axis: a,
                radius,
                half_angle,
            },
        ) if a.cross(n).length() > PARALLEL => {
            let v = apex(o, a, radius, half_angle)?;
            (hyperbolas(v, a, real::tan(half_angle), p, n)?, false)
        }
        (
            Analytic::Cone {
                origin: o1,
                axis: a1,
                radius: r1,
                half_angle: h1,
            },
            Analytic::Cone {
                origin: o2,
                axis: a2,
                radius: r2,
                half_angle: h2,
            },
        ) if a1.cross(a2).length() <= PARALLEL
            && (real::tan(h1).abs() - real::tan(h2).abs()).abs() <= PARALLEL =>
        {
            // Parallel axes and equal slopes: the cones' equations differ by a linear term, so
            // they meet where the plane it gives meets either cone. That plane halves the line
            // between the apexes.
            let (v1, v2) = (apex(o1, a1, r1, h1)?, apex(o2, a2, r2, h2)?);
            let d = v2 - v1;
            let along = d.dot(a1);
            if (d - a1 * along).length() <= tolerance {
                return coaxial(x, y, tolerance);
            }
            let slope = real::tan(h1);
            let normal = (d - a1 * (along * (1. + slope * slope))).normalize();
            let plane = Analytic::Plane {
                origin: v1 + d * 0.5,
                normal,
            };
            return closed_form(&plane, x, tolerance);
        }
        _ => return coaxial(x, y, tolerance),
    };
    Some(SurfaceIntersection::new(branches, touching))
}

/// The apex of a cone `radius` across at `origin`, growing by `tan(half_angle)` along `axis`;
/// `None` where it does not narrow, as a cylinder.
fn apex(origin: Point3, axis: Vector3, radius: f64, half_angle: f64) -> Option<Point3> {
    let slope = real::tan(half_angle);
    (slope.abs() > PARALLEL).then(|| origin - axis * (radius / slope))
}

/// The lines along which a plane through a cone's apex, with unit normal `normal` not along the
/// axis, meets the cone, `slope` its radius's growth along its unit `axis`: two that cross at the
/// apex, one where the plane touches the cone along it, or none where the plane meets it only
/// there. Whether the plane only touches.
fn rulings(apex: Point3, axis: Vector3, slope: f64, normal: Vector3) -> (Vec<Branch>, bool) {
    // A line through the apex along axis + slope * w, for w a unit vector at right angles to the
    // axis, is on the plane where w's part along the normal's part across the axis is `along`.
    let c = axis.dot(normal);
    let across = normal - axis * c;
    let s = across.length();
    let (e1, e2) = (across / s, axis.cross(across / s));
    let along = -c / (slope * s);
    let line = |side: f64| Branch::Line {
        origin: apex,
        direction: (axis + (e1 * along + e2 * side) * slope).normalize(),
    };
    let left = 1. - along * along;
    if left.abs() <= TOUCHING_TURN {
        (vec![line(0.)], true)
    } else if left < 0. {
        (Vec::new(), false)
    } else {
        let side = left.sqrt();
        (vec![line(side), line(-side)], false)
    }
}

/// The branches of the hyperbola where the plane through `origin` with unit `normal` meets the
/// cone with apex `apex`, unit `axis` and `slope` its radius's growth along it, one on each side
/// of the apex: where the plane is steeper than the cone's side and misses the apex. `None` for
/// any other plane, or where the hyperbola is too near a parabola ([`LONGEST_HYPERBOLA`]).
fn hyperbolas(
    apex: Point3,
    axis: Vector3,
    slope: f64,
    origin: Point3,
    normal: Vector3,
) -> Option<Vec<Branch>> {
    // In the plane, `q` along `m`, which is square to the normal in the plane of the normal and
    // the axis, and `y` along `axis × e1`, the cone is `A (q - q0)² + y² = h² k² / A`.
    let c = axis.dot(normal);
    let across = normal - axis * c;
    let s = across.length();
    let e1 = across / s;
    let m = axis * s - e1 * c;
    let k2 = slope * slope;
    let h = (origin - apex).dot(normal);
    let a = c * c - k2 * s * s;
    if a >= 0. || 1. / -a > LONGEST_HYPERBOLA * LONGEST_HYPERBOLA {
        return None;
    }
    let centre = apex + normal * h + m * (h * s * c * (1. + k2) / a);
    let reach = h.abs() * slope.abs();
    let radii = (reach / -a, reach / (-a).sqrt());
    Some(
        [m, -m]
            .into_iter()
            .map(|major| Branch::Hyperbola {
                centre,
                major,
                normal,
                radii,
                start: 0.,
            })
            .collect(),
    )
}

/// How many times its conjugate radius a hyperbola's distance from its centre to its vertex may
/// be for it to be found in closed form.
const LONGEST_HYPERBOLA: f64 = 1e3;

/// How near to one, as one less its square, the cosine of the angle between a plane through a
/// cone's apex and the cone's side must be for the plane to touch the cone along a line.
const TOUCHING_TURN: f64 = 1e-12;

/// A surface's profile in the half-plane through the axis it is turned about: `x` out from the
/// axis, `y` along it.
#[derive(Clone, Copy, Debug)]
enum Profile {
    /// Through `at`, along unit `along`.
    Line {
        at: Vector2,
        along: Vector2,
    },
    Circle {
        centre: Vector2,
        radius: f64,
    },
}

/// Where two surfaces turned about one axis meet: the circles about it through where their
/// profiles meet, which touch where the profiles do, or one surface where the profiles are one.
/// `None` where they share no axis.
fn coaxial(x: &Analytic, y: &Analytic, tolerance: f64) -> Option<SurfaceIntersection> {
    let (origin, axis) = turned_about(x).or_else(|| turned_about(y))?;
    let (p, q) = (
        profile(x, origin, axis, tolerance)?,
        profile(y, origin, axis, tolerance)?,
    );
    let Some(points) = meet(p, q, tolerance) else {
        return Some(SurfaceIntersection::COINCIDENT);
    };
    let points = points
        .into_iter()
        .filter(|(at, _)| at.x > tolerance)
        .collect::<Vec<_>>();
    // Profiles that touch meet at that point alone.
    let touching = points.iter().any(|&(_, touch)| touch);
    let branches = points
        .iter()
        .map(|&(at, _)| Branch::Circle {
            centre: origin + axis * at.y,
            normal: axis,
            radius: at.x,
        })
        .collect();
    Some(SurfaceIntersection::new(branches, touching))
}

/// The axis a cylinder, cone or torus is turned about: a point of it and its unit direction.
fn turned_about(s: &Analytic) -> Option<(Point3, Vector3)> {
    match *s {
        Analytic::Cylinder { origin, axis, .. } | Analytic::Cone { origin, axis, .. } => {
            Some((origin, axis))
        }
        Analytic::Torus { centre, axis, .. } => Some((centre, axis)),
        Analytic::Plane { .. } | Analytic::Sphere { .. } => None,
    }
}

/// The surface's profile about the axis through `origin` along unit `axis`, where it is turned
/// about that axis to within `tolerance`.
fn profile(s: &Analytic, origin: Point3, axis: Vector3, tolerance: f64) -> Option<Profile> {
    let along = |p: Point3| (p - origin).dot(axis);
    let on_axis = |p: Point3| ((p - origin) - axis * along(p)).length() <= tolerance;
    let parallel = |d: Vector3| d.cross(axis).length() <= PARALLEL;
    Some(match *s {
        Analytic::Plane { origin: p, normal } if parallel(normal) => Profile::Line {
            at: Vector2::new(0., along(p)),
            along: Vector2::X,
        },
        Analytic::Cylinder {
            origin: c,
            axis: b,
            radius,
        } if parallel(b) && on_axis(c) => Profile::Line {
            at: Vector2::new(radius, along(c)),
            along: Vector2::Y,
        },
        Analytic::Cone {
            origin: c,
            axis: b,
            radius,
            half_angle,
        } if parallel(b) && on_axis(c) => Profile::Line {
            at: Vector2::new(radius, along(c)),
            // Out from the axis by the half angle's tangent for each step along the cone's axis.
            along: Vector2::new(real::tan(half_angle), b.dot(axis).signum()).normalize(),
        },
        Analytic::Sphere { centre, radius } if on_axis(centre) => Profile::Circle {
            centre: Vector2::new(0., along(centre)),
            radius,
        },
        Analytic::Torus {
            centre,
            axis: b,
            major,
            minor,
        } if parallel(b) && on_axis(centre) => Profile::Circle {
            centre: Vector2::new(major, along(centre)),
            radius: minor,
        },
        _ => return None,
    })
}

/// Where two profiles meet, to within `tolerance`: the one point where they touch, marked `true`,
/// or the points where they cross. `None` where they are one.
fn meet(p: Profile, q: Profile, tolerance: f64) -> Option<Vec<(Vector2, bool)>> {
    Some(match (p, q) {
        (Profile::Line { at: a, along: d }, Profile::Line { at: b, along: e }) => {
            let cross = d.perp_dot(e);
            if cross.abs() <= rounding::of(1.) {
                return match (b - a).perp_dot(d).abs() <= tolerance {
                    true => None,
                    false => Some(Vec::new()),
                };
            }
            vec![(a + d * ((b - a).perp_dot(e) / cross), false)]
        }
        (Profile::Line { at, along }, Profile::Circle { centre, radius })
        | (Profile::Circle { centre, radius }, Profile::Line { at, along }) => {
            let foot = at + along * (centre - at).dot(along);
            let off = (centre - foot).length();
            if (off - radius).abs() <= tolerance {
                vec![(foot, true)]
            } else if off < radius {
                let w = (radius * radius - off * off).sqrt();
                vec![(foot - along * w, false), (foot + along * w, false)]
            } else {
                Vec::new()
            }
        }
        (
            Profile::Circle {
                centre: c1,
                radius: r1,
            },
            Profile::Circle {
                centre: c2,
                radius: r2,
            },
        ) => {
            let d = (c2 - c1).length();
            if d <= tolerance {
                return match (r1 - r2).abs() <= tolerance {
                    true => None,
                    false => Some(Vec::new()),
                };
            }
            let u = (c2 - c1) / d;
            if (d - (r1 + r2)).abs() <= tolerance {
                vec![(c1 + u * r1, true)]
            } else if (d - (r1 - r2).abs()).abs() <= tolerance {
                vec![(c1 + u * (r1 * (r1 - r2).signum()), true)]
            } else if d < r1 + r2 && d > (r1 - r2).abs() {
                let along = (r1 * r1 - r2 * r2 + d * d) / (2. * d);
                let h = (r1 * r1 - along * along).sqrt();
                let across = Vector2::new(-u.y, u.x);
                let m = c1 + u * along;
                vec![(m - across * h, false), (m + across * h, false)]
            } else {
                Vec::new()
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Placed;

    /// The patch over `x` from 0 to `length` and `y` from 0 to 1, with `z` rising by `rise` along
    /// `x` over each unit.
    fn patch(length: f64, rise: f64) -> Placed<Surface> {
        let corners = [(0., 0.), (0., 1.), (length, 0.), (length, 1.)]
            .map(|(x, y)| Point3::new(x, y, rise * x))
            .to_vec();
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid");
        let nurbs = crate::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
            .expect("four corners");
        let (surface, isometry) =
            crate::geometry::NurbsSurface::standardised(nurbs).expect("the patch has size");
        Placed::new(
            Surface::Nurbs(surface),
            golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
        )
    }

    #[test]
    fn two_fits_of_one_shape_are_one_surface_where_both_faces_are() {
        // Within 2e-4 of each other and their normals that far apart, over x from 0 to 1; the
        // first runs on to x = 2, where the second does not.
        let (long, short) = (patch(2., 0.), patch(1., 2e-4));
        let bounds = Aabb {
            min: Vector3::new(0., 0., -0.01),
            max: Vector3::new(2., 1., 0.01),
        };
        assert!(same_surface(
            long.borrowed(),
            short.borrowed(),
            &bounds,
            1e-3,
            &|p| p.x <= 1.
        ));
        assert!(!same_surface(
            long.borrowed(),
            short.borrowed(),
            &bounds,
            1e-3,
            &|_| true
        ));
    }
}
