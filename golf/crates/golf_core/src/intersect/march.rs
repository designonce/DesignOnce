/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Intersections of surfaces without a closed form, traced in steps.

use golf_bvh::Aabb;
use golf_spaces::Coords;
use golf_spaces::Matrix3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::FaceGeometry;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::intersect::Branch;
use crate::intersect::branch::Stop;
use crate::intersect::crossing::side;
use crate::intersect::face::Known;
use crate::intersect::face::on_known;

/// Points each way across the box that seeds are looked for from.
const SEED_GRID: usize = 10;
/// How many of the longest steps make the box's diagonal.
pub(in crate::intersect) const STEPS_ACROSS: f64 = 400.;
/// The most the tangent may turn in one step, in radians.
pub(in crate::intersect) const TURN: f64 = 0.05;
/// The share of [`TURN`] below which a step is doubled again, up to the longest.
const GROWS: f64 = 0.25;
/// The shortest step, as a share of the longest.
const LEAST_STEP: f64 = 1e-6;
/// The shortest step, in tolerances.
pub(in crate::intersect) const LEAST_TOLERANCES: f64 = 10.;
/// The shortest step that turns too far, as a share of the smallest radius of either surface times
/// [`TURN`], where that is shorter than [`LEAST_TOLERANCES`] tolerances.
const TIGHTEST_SHARE: f64 = 0.25;
/// How far a chord of a marched branch may stray from the surfaces, as a share of its length times
/// [`TURN`].
pub(in crate::intersect) const SAG_SHARE: f64 = 0.25;
/// How many least steps from a surface's edge a branch's corrector may fail for the branch to end
/// there.
const END_REACH: f64 = 2.;
/// Most points one branch may have.
pub(in crate::intersect) const MOST_POINTS: usize = 20_000;
/// Corrector iterations for each step.
const CORRECTIONS: usize = 16;
/// How little, as a share of the tolerance, a corrected point moves in its last iteration.
const SETTLES: f64 = 1e-3;
/// `|su|` of a revolution where its profile is furthest from the axis, since `u` is scaled by that
/// distance. A normal is measured against it there and nearer the axis, where `su` goes to zero.
const REVOLUTION_WIDEST_SU: f64 = 1.;

/// The unit normal from the derivatives `su` and `sv` of `surface`; `None` where their cross
/// product is within its rounding of zero, or is zero on a closed form, whose only zeros are its
/// poles and apex.
pub(in crate::intersect) fn unit_normal(
    surface: &Surface,
    [su, sv]: [Vector3; 2],
) -> Option<Vector3> {
    let bound = match surface {
        Surface::Plane(_)
        | Surface::Cylinder(_)
        | Surface::Cone(_)
        | Surface::Sphere(_)
        | Surface::Torus(_) => f64::MIN_POSITIVE,
        Surface::Revolution(_) => rounding::of(su.length().max(REVOLUTION_WIDEST_SU) * sv.length()),
        _ => rounding::of(su.length() * sv.length()),
    };
    su.cross(sv).try_normalize_over(bound)
}

/// A point of a surface near `p`, found to within `tolerance`, with the surface's unit normal
/// there and its parameters. From a `hint`, the point is only refined, so it need not be the
/// nearest of all.
pub(in crate::intersect) fn nearest(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    p: &Point3,
    hint: Option<UVmm>,
    tolerance: f64,
) -> Option<(Point3, Vector3, UVmm)> {
    let local = surface.isometry.inverse_transform_point(*p);
    let uv = match hint {
        Some(h) => surface.geometry.refine_from(&local, h, tolerance),
        None => surface.geometry.project_within(&local, None, tolerance),
    }
    .ok()?;
    let normal = surface.isometry.rotation()
        * unit_normal(surface.geometry, surface.geometry.derivatives(uv))?;
    Some((surface.isometry * surface.geometry.point(uv), normal, uv))
}

/// Why no point of both surfaces was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::intersect) enum Missed {
    /// The surfaces' normals were parallel, as where they touch or two branches cross.
    Parallel,
    /// A point did not project onto a surface, the correction did not settle, or a step left the
    /// box the correction was kept to.
    Unsettled,
}

/// A point of both surfaces, with the unit direction along which they meet there.
#[derive(Clone, Copy, Debug)]
pub(in crate::intersect) struct Corrected {
    pub point: Point3,
    pub tangent: Vector3,
    /// A bound on how far `point` is from each surface.
    pub off: f64,
    /// The parameters on each surface of its point nearest `point`.
    pub uv: [UVmm; 2],
}

/// A point of both surfaces near `p`: on the line where their tangent planes meet, nearest `p`
/// across `direction`, corrected until both surfaces are within `tolerance` of it.
pub(in crate::intersect) fn corrected(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    p: Point3,
    direction: Option<Vector3>,
    tolerance: f64,
) -> Result<Corrected, Missed> {
    corrected_within(a, b, p, direction, None, None, tolerance)
}

/// [`corrected`], given up as `Unsettled` where a step leaves `within`, where one is given, and
/// with the first feet refined from `hints`, the parameters on each surface of a point near `p`,
/// where they are given.
pub(in crate::intersect) fn corrected_within(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    mut p: Point3,
    direction: Option<Vector3>,
    within: Option<&Aabb<Vector3>>,
    hints: Option<[UVmm; 2]>,
    tolerance: f64,
) -> Result<Corrected, Missed> {
    let (mut ha, mut hb) = (hints.map(|h| h[0]), hints.map(|h| h[1]));
    // The feet need be found only as closely as the correction settles.
    let settles = tolerance * SETTLES;
    for _ in 0..CORRECTIONS {
        let (pa, na, ua) = nearest(a, &p, ha, settles).ok_or(Missed::Unsettled)?;
        let (pb, nb, ub) = nearest(b, &p, hb, settles).ok_or(Missed::Unsettled)?;
        (ha, hb) = (Some(ua), Some(ub));
        let tangent = na.cross(nb);
        if tangent.length() < 1e-9 {
            return touching(a, b, p, direction, [ua, ub], tolerance);
        }
        let across = direction.unwrap_or(tangent);
        let m = Matrix3::from_cols(na, nb, across).transpose();
        if m.determinant() == 0. {
            return Err(Missed::Unsettled);
        }
        // Solve for the displacement from p. Near tangency, cancellation between world
        // coordinates can move the solution away from both tangent planes.
        let rhs = Vector3::new(na.dot(pa - p), nb.dot(pb - p), 0.);
        let next = p + m.inverse() * rhs;
        if within.is_some_and(|w| !inside(w, &next)) {
            return Err(Missed::Unsettled);
        }
        let moved = (next - p).length();
        let feet = (p - pa).length().max((p - pb).length());
        // The feet are points of the surfaces, so each is at most this far from `next`.
        let off = feet + moved;
        p = next;
        if moved <= settles {
            // A foot clamped to its surface's rectangle can leave a settled point off the
            // surface, as past the end of a line two surfaces share.
            if feet > tolerance {
                return Err(Missed::Unsettled);
            }
            if (pa - pb).length() <= tolerance {
                return Ok(Corrected {
                    point: p,
                    tangent: tangent.normalize(),
                    off,
                    uv: [ua, ub],
                });
            }
        }
    }
    let (pa, na, ua) = nearest(a, &p, ha, settles).ok_or(Missed::Unsettled)?;
    let (pb, nb, ub) = nearest(b, &p, hb, settles).ok_or(Missed::Unsettled)?;
    let off = (p - pa).length().max((p - pb).length());
    match (pa - pb).length() <= tolerance && off <= tolerance {
        true => Ok(Corrected {
            point: p,
            tangent: na.cross(nb).normalize(),
            off,
            uv: [ua, ub],
        }),
        false => Err(Missed::Unsettled),
    }
}

/// Where `a` and `b` touch near `p`, their normals parallel: the point of both nearest `p` across
/// `direction`, or across the curve where none is given, with the direction along which the gap
/// between them does not bend. `Parallel` where the surfaces are more than `tolerance` apart, or
/// where the gap bends every way, as where they touch at a point or two branches cross.
fn touching(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    mut p: Point3,
    direction: Option<Vector3>,
    mut uv: [UVmm; 2],
    tolerance: f64,
) -> Result<Corrected, Missed> {
    let settles = tolerance * SETTLES;
    for _ in 0..CORRECTIONS {
        let (pa, na, ua) = nearest(a, &p, Some(uv[0]), settles).ok_or(Missed::Unsettled)?;
        let (pb, nb, ub) = nearest(b, &p, Some(uv[1]), settles).ok_or(Missed::Unsettled)?;
        uv = [ua, ub];
        if (pa - pb).length() > tolerance {
            return Err(Missed::Parallel);
        }
        let nb = if nb.dot(na) < 0. { -nb } else { nb };
        let gap = Gap::at([a, b], uv, na).ok_or(Missed::Unsettled)?;
        let flat = gap.flat().ok_or(Missed::Parallel)?;
        let along = match direction {
            Some(d) if flat.dot(d) < 0. => -flat,
            _ => flat,
        };
        // Across the curve, the gap's slope is the difference of the normals, and it bends as
        // `gap` gives: one Newton step takes the point to where the slope is zero.
        // Both are unit vectors, so their cross product has the rounding of one.
        let across = na
            .cross(direction.unwrap_or(along))
            .try_normalize_over(rounding::of(1.))
            .ok_or(Missed::Unsettled)?;
        let (bend, bend_error) = gap.bend(across);
        if rounding::sign(bend, bend_error) == rounding::Sign::Zero {
            return Err(Missed::Unsettled);
        }
        let middle = pa + (pb - pa) * 0.5;
        let next = p - across * ((na - nb).dot(across) / bend) + na * (middle - p).dot(na);
        let moved = (next - p).length();
        let off = (p - pa).length().max((p - pb).length()) + moved;
        p = next;
        if moved <= settles {
            return Ok(Corrected {
                point: p,
                tangent: along,
                off,
                uv,
            });
        }
    }
    Err(Missed::Unsettled)
}

/// How the gap between two surfaces that touch bends: the second derivative, along each unit
/// direction of their common tangent plane, of the second's height over the first along their
/// common normal.
struct Gap {
    /// Two unit directions across each other in the tangent plane.
    axes: [Vector3; 2],
    /// The bend along `axes[0]` is `form[0]`, along `axes[1]` `form[2]`, and the cross term is
    /// `form[1]`: along `x axes[0] + y axes[1]` it bends `form[0] x² + 2 form[1] x y + form[2] y²`.
    form: [f64; 3],
    /// A bound on the rounding of each term of `form`.
    error: f64,
}

impl Gap {
    /// The gap between `surfaces` at their parameters `uv`, where both have the unit normal
    /// `normal`. `None` where either surface gives no second derivatives or its derivatives there
    /// span no plane.
    fn at(
        surfaces: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
        uv: [UVmm; 2],
        normal: Vector3,
    ) -> Option<Self> {
        let first = normal.any_orthonormal_vector();
        let axes = [first, normal.cross(first)];
        let diagonal = (axes[0] + axes[1]).normalize();
        let [x, y, d] = [axes[0], axes[1], diagonal].map(|w| {
            let (ha, ea) = height_bend(surfaces[0], uv[0], normal, w)?;
            let (hb, eb) = height_bend(surfaces[1], uv[1], normal, w)?;
            Some((hb - ha, ea + eb))
        });
        let ((x, ex), (y, ey), (d, ed)) = (x?, y?, d?);
        Some(Self {
            axes,
            form: [x, d - (x + y) / 2., y],
            error: ex + ey + ed,
        })
    }

    /// The bend along the unit tangent `w`, and a bound on its rounding.
    fn bend(&self, w: Vector3) -> (f64, f64) {
        let [a, b, c] = self.form;
        let (x, y) = (w.dot(self.axes[0]), w.dot(self.axes[1]));
        (
            a * x * x + 2. * b * x * y + c * y * y,
            self.error * (x * x + 2. * (x * y).abs() + y * y),
        )
    }

    /// The unit direction along which the gap does not bend, where it bends the other way across
    /// it. `None` where it bends every way, or no way, beyond its rounding.
    fn flat(&self) -> Option<Vector3> {
        let [a, b, c] = self.form;
        let mean = (a + c) / 2.;
        let spread = real::hypot((a - c) / 2., b);
        // The eigenvalue of larger size, then the other from the determinant, as the difference of
        // two near values would lose it.
        let large = mean + spread.copysign(mean);
        if rounding::sign(large, self.error) == rounding::Sign::Zero {
            return None;
        }
        let small = (a * c - b * b) / large;
        let small_error = self.error * (1. + (a.abs() + 2. * b.abs() + c.abs()) / large.abs());
        if rounding::sign(small, small_error) != rounding::Sign::Zero {
            return None;
        }
        let [x, y] = [[b, small - a], [small - c, b]]
            .into_iter()
            .max_by(|p, q| real::hypot(p[0], p[1]).total_cmp(&real::hypot(q[0], q[1])))?;
        (self.axes[0] * x + self.axes[1] * y).try_normalize_over(small_error + self.error)
    }
}

pub(super) fn tangency_radius(
    surfaces: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    p: Point3,
    tangent: Vector3,
    tolerance: f64,
) -> Option<f64> {
    let (qa, normal, ua) = nearest(surfaces[0], &p, None, tolerance)?;
    let (_, _, ub) = nearest(surfaces[1], &qa, None, tolerance)?;
    let gap = Gap::at(surfaces, [ua, ub], normal)?;
    let across = normal
        .cross(tangent)
        .try_normalize_over(rounding::of(tangent.length()))?;
    let (bend, error) = gap.bend(across);
    (bend.abs() > error).then(|| 1. / bend.abs())
}

/// How many second derivatives a surface's bend along a tangent sums.
const BEND_TERMS: usize = 3;

/// The second derivative of `surface`'s height along `normal`, along the unit tangent `w` at its
/// parameters `uv`, with a bound on its rounding. `None` where the surface gives no second
/// derivatives, or its first derivatives there span no plane.
fn height_bend(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    uv: UVmm,
    normal: Vector3,
    w: Vector3,
) -> Option<(f64, f64)> {
    let d = surface.geometry.partial_derivatives::<3>(uv)?;
    let (su, sv, suu, suv, svv) = (d[1][0], d[0][1], d[2][0], d[1][1], d[0][2]);
    let into = surface.isometry.rotation().inverse();
    let (n, w) = (into * normal, into * w);
    // The parameter steps whose first derivatives give `w`.
    let (guu, guv, gvv) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let det = guu * gvv - guv * guv;
    if rounding::sign(det, rounding::over(BEND_TERMS, guu * gvv)) != rounding::Sign::Positive {
        return None;
    }
    let (ru, rv) = (su.dot(w), sv.dot(w));
    let (du, dv) = ((gvv * ru - guv * rv) / det, (guu * rv - guv * ru) / det);
    let terms = [suu * (du * du), suv * (2. * du * dv), svv * (dv * dv)];
    let size = terms.iter().map(|t| t.length()).fold(0., f64::max);
    Some((
        n.dot(terms[0] + terms[1] + terms[2]),
        rounding::over(BEND_TERMS, size),
    ))
}

/// Whether the segment from `p` to `q` meets `bounds`.
fn meets(bounds: &Aabb<Vector3>, p: &Point3, q: &Point3) -> bool {
    let d = q - p;
    let (mut lo, mut hi) = (0f64, 1f64);
    for k in 0..3 {
        if d[k] == 0. {
            if p[k] < bounds.min[k] || p[k] > bounds.max[k] {
                return false;
            }
            continue;
        }
        let (a, b) = ((bounds.min[k] - p[k]) / d[k], (bounds.max[k] - p[k]) / d[k]);
        lo = lo.max(a.min(b));
        hi = hi.min(a.max(b));
    }
    lo <= hi
}

fn inside(bounds: &Aabb<Vector3>, p: &Point3) -> bool {
    (0..3).all(|i| bounds.min[i] <= p[i] && p[i] <= bounds.max[i])
}

/// The branches where `a` and `b` meet inside `bounds`, traced from seeds found from the middle of
/// each of `regions` that no branch already passes through, or from a grid over the box where
/// there are none, then from `extra`.
pub(in crate::intersect) fn march(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
    regions: Option<&[Aabb<Vector3>]>,
    extra: &[Point3],
    known: &[Known<'_>],
) -> Vec<Branch> {
    let size = (bounds.max - bounds.min).length().max(tolerance);
    let step = size / STEPS_ACROSS;
    let reach = bounds.grown(step);
    let at = |n: usize, axis: usize| {
        bounds.min[axis]
            + (bounds.max[axis] - bounds.min[axis]) * (n as f64 + 0.5) / SEED_GRID as f64
    };
    let grid = (0..SEED_GRID).flat_map(|i| {
        (0..SEED_GRID).flat_map(move |j| {
            (0..SEED_GRID).map(move |k| (Point3::new(at(i, 0), at(j, 1), at(k, 2)), None))
        })
    });
    // A branch's points are at most a step apart, so one passing through a region has a point
    // within a step of it.
    let starts = match regions {
        Some(regions) => regions
            .iter()
            .map(|r| ((r.min + r.max) / 2., Some(r.grown(step))))
            .collect::<Vec<_>>(),
        None => grid.collect(),
    };
    // A correction is given up where a step goes as far again as the box is across, and its seed is
    // kept only inside the reach.
    let wide = bounds.grown(size);
    let mut branches: Vec<Branch> = Vec::new();
    let mut traced: Vec<Point3> = Vec::new();
    for (p, region) in starts.into_iter().chain(extra.iter().map(|&p| (p, None))) {
        if region.is_some_and(|r| traced.iter().any(|q| inside(&r, q))) {
            continue;
        }
        let Ok(Corrected { point: seed, .. }) =
            corrected_within(a, b, p, None, Some(&wide), None, tolerance)
        else {
            continue;
        };
        if !inside(&reach, &seed) || traced.iter().any(|q| (q - seed).length() < 2. * step) {
            continue;
        }
        let Some(branch) = trace(
            &Tracing {
                surfaces: [a, b],
                known,
                step,
                tolerance,
            },
            seed,
            &reach,
            MOST_POINTS,
            None,
        ) else {
            continue;
        };
        if let Branch::Points { points, .. } = &branch {
            traced.extend(points.iter().copied());
        }
        branches.push(branch);
    }
    branches
}

/// Points by the cell of a grid they are in, for finding those near a point.
pub(in crate::intersect) struct Grid {
    cells: std::collections::HashMap<[i64; 3], Vec<Point3>>,
    width: f64,
}

impl Grid {
    /// The grid of `points`, for finding those within `width` of a point.
    fn new(points: &[Point3], width: f64) -> Self {
        let width = width.max(f64::MIN_POSITIVE);
        let cells = points.iter().fold(
            std::collections::HashMap::<[i64; 3], Vec<Point3>>::new(),
            |mut cells, p| {
                cells.entry(cell(p, width)).or_default().push(*p);
                cells
            },
        );
        Self { cells, width }
    }

    /// Whether a point is within the width of `p`.
    fn near(&self, p: &Point3) -> bool {
        let [x, y, z] = cell(p, self.width);
        (x - 1..=x + 1).any(|i| {
            (y - 1..=y + 1).any(|j| {
                (z - 1..=z + 1).any(|k| {
                    self.cells
                        .get(&[i, j, k])
                        .is_some_and(|c| c.iter().any(|q| (q - p).length() < self.width))
                })
            })
        })
    }
}

fn cell(p: &Point3, width: f64) -> [i64; 3] {
    [0, 1, 2].map(|k| (p[k] / width).floor() as i64)
}

/// The shortest step a step that turns too far is halved to: as [`LEAST_TOLERANCES`] gives, or
/// shorter where a cylinder, sphere or torus's tube curves round so small a radius that a step that
/// long turns further than [`TURN`].
fn least_turning(
    surfaces: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    tolerance: f64,
    step: f64,
) -> f64 {
    let tightest = surfaces
        .iter()
        .filter_map(|s| match s.as_geometry() {
            Surface::Cylinder(c) => Some(c.radius()),
            Surface::Sphere(s) => Some(s.radius()),
            Surface::Torus(t) => Some(t.minor_radius()),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    (LEAST_TOLERANCES * tolerance)
        .min(TIGHTEST_SHARE * TURN * tightest)
        .max(step * LEAST_STEP)
}

/// The branch through `seed`, traced each way until it leaves `reach`, comes back to `seed`, has
/// `most_points`, or finds no point of both surfaces; the last two are its stops. Given up, as
/// `None`, where it comes near a point of `avoid`. Steps are at
/// most `step`, and are halved where no point is found or the tangent turns more than [`TURN`],
/// down to the longer of [`LEAST_STEP`] times `step` and [`LEAST_TOLERANCES`] times `tolerance`,
/// or for a turn [`least_turning`] where that is shorter.
/// Where the surfaces' normals are parallel, tracing stops at once, but where they touch along a
/// curve, as [`touching`] finds. `None` where no point of both
/// surfaces is found at `seed`, or where fewer than two points are, which make no curve.
pub(in crate::intersect) fn trace(
    tracing: &Tracing<'_, '_>,
    seed: Point3,
    reach: &Aabb<Vector3>,
    most_points: usize,
    avoid: Option<&Grid>,
) -> Option<Branch> {
    let Tracing {
        surfaces: [a, b],
        step,
        tolerance,
        ..
    } = *tracing;
    let start = corrected(a, b, seed, None, tolerance).ok()?;
    let least = (LEAST_TOLERANCES * tolerance).max(step * LEAST_STEP);
    let turning = least_turning([a, b], tolerance, step);
    let mut halves = Vec::new();
    let mut stopped = Vec::new();
    for sign in [1., -1.] {
        let mut points = vec![seed];
        let (mut p, mut off, mut uv) = (seed, start.off, start.uv);
        let mut closed = false;
        let mut tangent = start.tangent * sign;
        let mut h = step;
        loop {
            if points.len() >= most_points {
                stopped.push(Stop::PointLimit);
                break;
            }
            let predicted = p + tangent * h;
            let found = corrected_within(a, b, predicted, Some(tangent), None, Some(uv), tolerance)
                .map(|c| match c.tangent.dot(tangent) < 0. {
                    true => (c.point, -c.tangent, c.off, c.uv),
                    false => (c.point, c.tangent, c.off, c.uv),
                });
            let (next, t, next_off, next_uv) = match found {
                Ok((next, t, o, uv)) if t.dot(tangent) >= real::cos(TURN) => (next, t, o, uv),
                Ok(_) if h / 2. >= turning => {
                    h /= 2.;
                    continue;
                }
                Err(Missed::Unsettled) if h / 2. >= least => {
                    h /= 2.;
                    continue;
                }
                _ => {
                    // Where the corrector stops by a known stretch, the branch ends where it
                    // crosses it.
                    if let Some(q) = tracing.known_crossing(&p, tangent) {
                        points.push(q);
                        break;
                    }
                    let near = off.max(tolerance);
                    let ended = [a, b]
                        .iter()
                        .any(|s| at_end(*s, &p, END_REACH * least, near));
                    stopped.push(match ended {
                        true => Stop::SurfaceEnd,
                        false => Stop::Corrector,
                    });
                    break;
                }
            };
            if points.len() > 3 && (next - seed).length() < h {
                closed = true;
                break;
            }
            if avoid.is_some_and(|g| g.near(&next)) {
                return None;
            }
            points.push(next);
            if t.dot(tangent) > real::cos(TURN * GROWS) {
                h = (h * 2.).min(step);
            }
            (p, tangent, off, uv) = (next, t, next_off, next_uv);
            if !inside(reach, &p) {
                break;
            }
        }
        if closed {
            return Some(Branch::points(
                started([a, b], points, tolerance),
                true,
                stopped,
            ));
        }
        halves.push(points);
    }
    let mut points = halves.pop().unwrap_or_default();
    points.reverse();
    if let Some(forward) = halves.pop() {
        points.extend(forward.into_iter().skip(1));
    }
    (points.len() >= 2).then(|| Branch::points(points, false, stopped))
}

/// A fixed direction along which a closed branch starts furthest back: along no axis or diagonal.
const START_DIRECTION: [f64; 3] = [0.577, 0.613, 0.539];

/// The points of a closed branch round from the point of it furthest back along
/// [`START_DIRECTION`]: the vertex of the parabola through the point of `points` furthest back and
/// its neighbours, corrected onto both surfaces, then the traced points from the next on; or the
/// traced points from the one within [`START_SHARE`] of a chord of that vertex.
fn started(
    [a, b]: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    points: Vec<Point3>,
    tolerance: f64,
) -> Vec<Point3> {
    let n = points.len();
    let direction = Vector3::from(START_DIRECTION).normalize();
    let along = |p: &Point3| p.dot(direction);
    let Some(k) = (0..n).min_by(|&i, &j| along(&points[i]).total_cmp(&along(&points[j]))) else {
        return points;
    };
    let (before, here, after) = (points[(k + n - 1) % n], points[k], points[(k + 1) % n]);
    let (h0, h1) = ((here - before).length(), (after - here).length());
    if h0 <= 0. || h1 <= 0. {
        return points;
    }
    // The parabola through the three heights, against the distance along the chords from
    // `before`: its vertex, kept between `before` and `after`.
    let first = (along(&here) - along(&before)) / h0;
    let bend = ((along(&after) - along(&here)) / h1 - first) / (h0 + h1);
    let x = match bend > 0. {
        true => (h0 / 2. - first / (2. * bend)).clamp(0., h0 + h1),
        false => h0,
    };
    let guess = match x <= h0 {
        true => before + (here - before) * (x / h0),
        false => here + (after - here) * ((x - h0) / h1),
    };
    // The traced points either side of the start, and the chord between them.
    let (back, next) = match x < h0 {
        true => ((k + n - 1) % n, k),
        false => (k, (k + 1) % n),
    };
    let chord = (points[next] - points[back]).length();
    let start = corrected(a, b, guess, None, tolerance).map_or(here, |c| c.point);
    let traced = &points;
    let round = |first: usize| (0..n).map(move |i| traced[(first + i) % n]);
    match [back, next]
        .into_iter()
        .find(|&i| (start - points[i]).length() <= START_SHARE * chord)
    {
        Some(first) => round(first).collect(),
        None => core::iter::once(start).chain(round(next)).collect(),
    }
}

/// The share of a chord within which a closed branch's start is taken at the traced point it is
/// near, so that no chord of the branch is much shorter than the chords beside it.
const START_SHARE: f64 = 0.25;

/// The branches inside both faces through `starts`, points on an edge of either face within the
/// tolerance of the other face's surface, inside it: each traced both ways from a start until it
/// leaves either face or reaches one of the `known` stretches, at a start or else where it leaves
/// a face over a known stretch, its last point inside or the point it reached the stretch at, or
/// stops. A branch from a start on a known
/// stretch along it is none. `None` where a branch runs within [`HUGS`] tolerances of a face's
/// boundary away from its ends, along an edge rather than across the faces, or closes from a start,
/// which it only touches the faces' boundary at.
pub(in crate::intersect) fn between(
    faces: [FaceGeometry<'_>; 2],
    starts: &[Point3],
    known: &[Known<'_>],
    bounds: &Aabb<Vector3>,
    tolerance: f64,
) -> Option<Vec<Branch>> {
    let size = (bounds.max - bounds.min).length().max(tolerance);
    let step = size / STEPS_ACROSS;
    let lows = faces.each_ref().map(|f| f.low());
    let mut used = vec![false; starts.len()];
    let mut traced: Vec<Vec<Point3>> = Vec::new();
    let mut branches = Vec::new();
    // How near a start must be to a traced branch to be on it: a branch's chords stray from the
    // curve by up to their sag.
    let on_branch = LEAST_TOLERANCES * tolerance + step * TURN;
    let walk = Walk {
        faces: faces.clone(),
        lows,
        starts,
        known,
        step,
        least: (LEAST_TOLERANCES * tolerance).max(step * LEAST_STEP),
        turning: least_turning(faces.each_ref().map(|f| f.surface), tolerance, step),
        tolerance,
    };
    for i in 0..starts.len() {
        if used[i]
            || traced
                .iter()
                .any(|t| near_polyline(t, &starts[i], on_branch))
        {
            continue;
        }
        used[i] = true;
        let Ok(start) = corrected(
            faces[0].surface,
            faces[1].surface,
            starts[i],
            None,
            tolerance,
        ) else {
            continue;
        };
        let halves = [1., -1.].map(|sign| walk.inside(&start, i, sign, &mut used));
        if halves.iter().flatten().any(|half| half.hugs) {
            return None;
        }
        let [forward, back] = halves;
        if forward.is_none() && back.is_none() {
            continue;
        }
        // A branch that closes from a start touches the faces' boundary there.
        if [&forward, &back]
            .into_iter()
            .flatten()
            .any(|half| half.closed)
        {
            return None;
        }
        let stopped = [&forward, &back]
            .into_iter()
            .flatten()
            .filter_map(|half| half.stopped)
            .collect::<Vec<_>>();
        let mut points = back.map(|b| b.points).unwrap_or_default();
        points.reverse();
        // A start found near the faces but off their meeting, as where an edge passes within the
        // reach of the other face, is where it was corrected to.
        points.push(
            match (start.point - starts[i]).length() <= LEAST_TOLERANCES * tolerance {
                true => starts[i],
                false => start.point,
            },
        );
        points.extend(forward.map(|f| f.points).unwrap_or_default());
        if points.len() < 2 {
            continue;
        }
        traced.push(points.clone());
        branches.push(Branch::points(points, false, stopped));
    }
    Some(branches)
}

/// How many times a point of a known stretch and of a chord are each projected onto the other in
/// turn, to find where they come nearest.
const NEAREST_ROUNDS: usize = 3;

/// Points along each side of a grid over a face's parameters looked at for seeds of closed
/// branches.
const LOOP_GRID: usize = 32;

/// Which closed branches two faces may meet in: ones that bound a disc on both surfaces, and ones
/// round each face's period in each of its parameters.
#[derive(Clone, Debug)]
pub(in crate::intersect) struct LoopSearch {
    /// Whether a closed branch bounding a disc on both surfaces may exist.
    pub discs: bool,
    pub round: [[bool; 2]; 2],
}

/// The closed branches where the faces meet inside `bounds`, but for those through `already`,
/// points traced before, looked for as `look` says: those bounding discs from seeds on a grid over
/// either face's parameters ([`loop_seeds`]), and those round a period from seeds along a line
/// across it ([`round_seeds`]). Branches that do not close are dropped.
pub(in crate::intersect) fn loops(
    faces: [FaceGeometry<'_>; 2],
    bounds: &Aabb<Vector3>,
    tolerance: f64,
    already: &[Point3],
    look: LoopSearch,
) -> Vec<Branch> {
    let [a, b] = faces.each_ref().map(|f| f.surface);
    let size = (bounds.max - bounds.min).length().max(tolerance);
    let step = size / STEPS_ACROSS;
    let reach = bounds.grown(step);
    let wide = bounds.grown(size);
    let before = Grid::new(already, 2. * step);
    let avoid = (!already.is_empty()).then_some(&before);
    let others = [b, a];
    let mut seeds: Vec<(Point3, [UVmm; 2])> = Vec::new();
    for k in 0..2 {
        let map_pair = |(p, uv_self, uv_other)| {
            let hints = if k == 0 {
                [uv_self, uv_other]
            } else {
                [uv_other, uv_self]
            };
            (p, hints)
        };
        if look.discs {
            seeds.extend(
                loop_seeds(faces[k].clone(), others[k], &reach)
                    .into_iter()
                    .map(map_pair),
            );
        }
        for i in (0..2).filter(|&i| look.round[k][i]) {
            seeds.extend(
                round_seeds(faces[k].clone(), others[k], i, &reach)
                    .into_iter()
                    .map(map_pair),
            );
        }
    }
    let mut traced: Vec<Point3> = Vec::new();
    let mut found = Vec::new();
    for (p, hints) in seeds {
        let Ok(Corrected { point: seed, .. }) =
            corrected_within(a, b, p, None, Some(&wide), Some(hints), tolerance)
        else {
            continue;
        };
        if !inside(&reach, &seed)
            || before.near(&seed)
            || traced.iter().any(|q| (q - seed).length() < 2. * step)
        {
            continue;
        }
        let Some(branch) = trace(
            &Tracing {
                surfaces: [a, b],
                known: &[],
                step,
                tolerance,
            },
            seed,
            &reach,
            MOST_POINTS,
            avoid,
        ) else {
            continue;
        };
        if let Branch::Points { points, .. } = &branch {
            traced.extend(points.iter().copied());
        }
        if branch.closed() {
            found.push(branch);
        }
    }
    found
}

/// Points of `face`'s surface in or next to a step through `within`, on a grid over the box of its
/// parameters, from which a closed branch with `other` may be traced: between neighbours on
/// opposite sides of `other`, and where the distance from `other` is least of a point and its
/// neighbours.
fn loop_seeds(
    face: FaceGeometry<'_>,
    other: crate::geometry::PlacedOwnerRef<'_, Surface>,
    within: &Aabb<Vector3>,
) -> Vec<(Point3, UVmm, UVmm)> {
    let Some((lo, hi)) = clamped_parameter_box(&face) else {
        return Vec::new();
    };
    let n = LOOP_GRID + 1;
    let samples = (0..n)
        .flat_map(|i| (0..n).map(move |j| (i, j)))
        .map(|(i, j)| {
            let t = golf_spaces::Vector2::new(i as f64, j as f64) / LOOP_GRID as f64;
            let uv = UVmm(lo + (hi - lo) * t);
            (face.surface.isometry * face.surface.geometry.point(uv), uv)
        })
        .collect::<Vec<_>>();
    // A point is looked at where it, or the step to a neighbour, meets the box.
    let mut looked = samples
        .iter()
        .map(|(p, _)| inside(within, p))
        .collect::<Vec<_>>();
    for k in 0..n * n {
        for m in [k + 1, k + n] {
            if m < n * n
                && (m != k + 1 || m % n != 0)
                && meets(within, &samples[k].0, &samples[m].0)
            {
                looked[k] = true;
                looked[m] = true;
            }
        }
    }
    // Each row's points projected onto the other surface from the one before.
    let mut grid = Vec::with_capacity(n * n);
    for i in 0..n {
        let mut hint = None;
        for j in 0..n {
            let (p, uv_self) = samples[i * n + j];
            let found = looked[i * n + j].then(|| side(other, &p, hint)).flatten();
            hint = found.map(|(_, uv)| uv).or(hint);
            grid.push((p, uv_self, found));
        }
    }
    let at = |i: usize, j: usize| grid[i * n + j];
    let mut seeds = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let (p, uv_self, Some((d, uv_other))) = at(i, j) else {
                continue;
            };
            let neighbours = [(1, 0), (0, 1), (-1, 0), (0, -1)]
                .into_iter()
                .filter_map(|(di, dj): (i64, i64)| {
                    let (x, y) = (i as i64 + di, j as i64 + dj);
                    (x >= 0 && y >= 0 && (x as usize) < n && (y as usize) < n)
                        .then(|| at(x as usize, y as usize))
                })
                .collect::<Vec<_>>();
            // Across to the next point each way, where the side changes.
            for (q, _, e) in neighbours
                .iter()
                .take(2)
                .filter_map(|&(q, u, found)| Some((q, u, found?.0)))
            {
                if d.signum() != e.signum() {
                    seeds.push(((p + q) / 2., uv_self, uv_other));
                }
            }
            let least = neighbours.iter().all(|&(_, _, found)| {
                found.is_some_and(|(e, _)| e.signum() == d.signum() && e.abs() > d.abs())
            });
            if least {
                seeds.push((p, uv_self, uv_other));
            }
        }
    }
    seeds
}

/// Points along a line across a face's period looked at for seeds of closed branches round it.
const ROUND_SAMPLES: usize = 64;

/// Points of `face`'s surface in or next to a step through `within`, along the line of its
/// parameters where parameter `round`, which the face goes round, is at the low end of its box:
/// between neighbours on opposite sides of `other`, and where the distance from `other` is least
/// of a point and its neighbours. A closed branch round the period crosses that line.
fn round_seeds(
    face: FaceGeometry<'_>,
    other: crate::geometry::PlacedOwnerRef<'_, Surface>,
    round: usize,
    within: &Aabb<Vector3>,
) -> Vec<(Point3, UVmm, UVmm)> {
    let Some((lo, hi)) = clamped_parameter_box(&face) else {
        return Vec::new();
    };
    let along = 1 - round;
    let samples = (0..=ROUND_SAMPLES)
        .map(|k| {
            let mut uv = lo;
            uv[along] = lo[along] + (hi[along] - lo[along]) * k as f64 / ROUND_SAMPLES as f64;
            let uv = UVmm(uv);
            (face.surface.isometry * face.surface.geometry.point(uv), uv)
        })
        .collect::<Vec<_>>();
    // A point is looked at where it, or the step to a neighbour, meets the box.
    let looked = (0..samples.len())
        .map(|k| {
            inside(within, &samples[k].0)
                || [k.checked_sub(1), Some(k + 1)]
                    .into_iter()
                    .flatten()
                    .filter_map(|m| samples.get(m))
                    .any(|(q, _)| meets(within, &samples[k].0, q))
        })
        .collect::<Vec<_>>();
    let mut hint = None;
    let line = samples
        .into_iter()
        .zip(looked)
        .map(|((p, uv_self), looked)| {
            let found = looked.then(|| side(other, &p, hint)).flatten();
            hint = found.map(|(_, uv)| uv).or(hint);
            (p, uv_self, found)
        })
        .collect::<Vec<_>>();
    let mut seeds = Vec::new();
    for k in 0..line.len() {
        let (p, uv_self, Some((d, uv_other))) = line[k] else {
            continue;
        };
        let neighbours = [k.checked_sub(1), Some(k + 1)]
            .into_iter()
            .flatten()
            .filter_map(|j| line.get(j).copied())
            .collect::<Vec<_>>();
        if let Some(&(q, _, Some((e, _)))) = line.get(k + 1)
            && d.signum() != e.signum()
        {
            seeds.push(((p + q) / 2., uv_self, uv_other));
        }
        if neighbours.iter().all(|&(_, _, found)| {
            found.is_some_and(|(e, _)| e.signum() == d.signum() && e.abs() > d.abs())
        }) {
            seeds.push((p, uv_self, uv_other));
        }
    }
    seeds
}

/// The face's parameter box from [`crate::geometry::Domain::parameter_box`], clamping only
/// non-periodic axes to [`Surface::clamped_rectangle`] so periodic trims across a seam keep their
/// full extent.
pub(in crate::intersect) fn clamped_parameter_box(
    face: &FaceGeometry<'_>,
) -> Option<(golf_spaces::Point2, golf_spaces::Point2)> {
    let (mut lo, mut hi) = face.domain.parameter_box()?;
    if let Some([c_lo, c_hi]) = face.surface.geometry.clamped_rectangle() {
        let periods = face.surface.geometry.periods();
        for axis in 0..2 {
            if periods[axis].is_none() {
                lo[axis] = lo[axis].clamp(c_lo.0[axis], c_hi.0[axis]);
                hi[axis] = hi[axis].clamp(c_lo.0[axis], c_hi.0[axis]);
            }
        }
        let (a, b) = (lo.min(hi), lo.max(hi));
        lo = a;
        hi = b;
    }
    Some((lo, hi))
}

/// Whether `p` is within `reach` of the polyline through `points`, or of one of them.
fn near_polyline(points: &[Point3], p: &Point3, reach: f64) -> bool {
    points.iter().any(|q| (q - p).length() <= reach)
        || points.windows(2).any(|w| {
            let (a, d) = (w[0], w[1] - w[0]);
            let t = ((p - a).dot(d) / d.length_squared().max(f64::MIN_POSITIVE)).clamp(0., 1.);
            (a + d * t - p).length() <= reach
        })
}

/// One way along a branch from a start, inside both faces.
struct Half {
    /// The points after the start, the last the start the branch ends at where it leaves a face.
    points: Vec<Point3>,
    closed: bool,
    stopped: Option<Stop>,
    /// Whether a point of it, away from its ends, is within [`HUGS`] tolerances of either face's
    /// boundary.
    hugs: bool,
}

/// What tracing a branch inside two faces needs.
struct Walk<'a, 'b> {
    faces: [FaceGeometry<'b>; 2],
    lows: [golf_spaces::Point2; 2],
    starts: &'a [Point3],
    known: &'a [Known<'b>],
    step: f64,
    least: f64,
    /// The shortest step that turns too far ([`least_turning`]).
    turning: f64,
    tolerance: f64,
}

impl Walk<'_, '_> {
    /// Whether the point with parameters `uv` on each face's surface is on both faces.
    fn holds(&self, uv: [UVmm; 2]) -> bool {
        (0..2).all(|k| {
            let face = &self.faces[k];
            let at = uv[k].into_window(UVmm(self.lows[k]), face.surface.geometry.periods());
            face.contains_trim_uv(at, self.tolerance)
        })
    }

    /// Where the step of `h` from `p`, with parameters `uv`, along `tangent` to `next`, which is
    /// out of a face, crosses a known stretch: the step is halved until the points of both
    /// surfaces inside and outside the faces are within the tolerance of each other, or no point
    /// is found between them, as near where the surfaces touch; the point of a stretch nearest
    /// the chord between those two is the crossing where it is within the stretch's reach of it.
    fn crossing_out(
        &self,
        p: Point3,
        next: Point3,
        tangent: Vector3,
        uv: [UVmm; 2],
        h: f64,
    ) -> Option<Point3> {
        let [a, b] = self.faces.each_ref().map(|f| f.surface);
        let (mut inside, mut outside) = ((0., p), (h, next));
        while outside.0 - inside.0 > self.tolerance {
            let m = (inside.0 + outside.0) / 2.;
            let Ok(c) = corrected_within(
                a,
                b,
                p + tangent * m,
                Some(tangent),
                None,
                Some(uv),
                self.tolerance,
            ) else {
                break;
            };
            match self.holds(c.uv) {
                true => inside = (m, c.point),
                false => outside = (m, c.point),
            }
        }
        let (q, r) = (inside.1, outside.1);
        let chord = r - q;
        let on_chord = |c: Point3| {
            let t = (c - q).dot(chord) / chord.length_squared().max(f64::MIN_POSITIVE);
            q + chord * t.clamp(0., 1.)
        };
        self.known.iter().find_map(|known| {
            // The stretch's point nearest the chord, by projecting each onto the other in turn.
            let mut c = known.nearest(&q)?;
            for _ in 0..NEAREST_ROUNDS {
                c = known.nearest(&on_chord(c))?;
            }
            ((on_chord(c) - c).length() <= known.reach).then_some(c)
        })
    }

    /// The start, other than `from` while the branch has no other point, within reach of the chord
    /// from `p` to `q` and nearest `p` along it.
    fn start_on(&self, from: usize, first: bool, p: &Point3, q: &Point3) -> Option<usize> {
        let d = q - p;
        let reach = LEAST_TOLERANCES * self.tolerance + d.length() * TURN;
        (0..self.starts.len())
            .filter(|&j| !(first && j == from))
            .filter_map(|j| {
                let s = self.starts[j];
                let along = (s - p).dot(d) / d.length_squared().max(f64::MIN_POSITIVE);
                let t = along.clamp(0., 1.);
                // A start behind the step is on it only at its start.
                let reach = match along < 0. {
                    true => LEAST_TOLERANCES * self.tolerance,
                    false => reach,
                };
                ((p + d * t - s).length() <= reach).then_some((t, j))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, j)| j)
    }

    /// The branch from `start`, the corrected point of start `from`, along its tangent times
    /// `sign`, while it is inside both faces and off the known stretches; `None` where its first
    /// step leaves a face before reaching another start, or runs along a known stretch.
    fn inside(&self, start: &Corrected, from: usize, sign: f64, used: &mut [bool]) -> Option<Half> {
        let [a, b] = self.faces.each_ref().map(|f| f.surface);
        let origin = self.starts[from];
        let mut points = Vec::new();
        // Whether each point is within HUGS tolerances of either face's boundary.
        let mut near = Vec::new();
        let hugging = |near: &[bool]| {
            near.len() > 2 * END_POINTS
                && near[END_POINTS..near.len() - END_POINTS].iter().any(|&n| n)
        };
        let (mut p, mut tangent, mut uv) = (origin, start.tangent * sign, start.uv);
        let mut h = self.step;
        loop {
            let hugs = hugging(&near);
            if points.len() >= MOST_POINTS {
                return Some(Half {
                    points,
                    closed: false,
                    stopped: Some(Stop::PointLimit),
                    hugs,
                });
            }
            let predicted = p + tangent * h;
            let found = corrected_within(
                a,
                b,
                predicted,
                Some(tangent),
                None,
                Some(uv),
                self.tolerance,
            )
            .map(|c| match c.tangent.dot(tangent) < 0. {
                true => (c.point, -c.tangent, c.uv),
                false => (c.point, c.tangent, c.uv),
            });
            let (next, t, next_uv) = match found {
                Ok((next, t, uv)) if t.dot(tangent) >= real::cos(TURN) => (next, t, uv),
                Ok(_) if h / 2. >= self.turning => {
                    h /= 2.;
                    continue;
                }
                Err(Missed::Unsettled) if h / 2. >= self.least => {
                    h /= 2.;
                    continue;
                }
                _ => {
                    // A branch that stops at its start goes nowhere that way.
                    if points.is_empty() {
                        return None;
                    }
                    // Where a surface ends at the face's edge, the branch stops near the start
                    // there: short of it by up to the shortest steps, or either way along the curve
                    // by as much as the edge strays from its surface, divided by the sine of the
                    // angle it meets the other surface at. The reach is the one a cut end is put
                    // on the boundary from.
                    let reach = END_REACH * self.least
                        + 2. * (LEAST_TOLERANCES * self.tolerance + self.step * TURN * SAG_SHARE);
                    // A start behind the way the branch runs is the end only within the
                    // shortest step.
                    if let Some(j) = (0..self.starts.len())
                        .filter(|&j| j != from)
                        .map(|j| (j, (self.starts[j] - p).length()))
                        .filter(|&(j, d)| {
                            let ahead = (self.starts[j] - p).dot(tangent) >= 0.;
                            d <= if ahead {
                                reach
                            } else {
                                LEAST_TOLERANCES * self.tolerance
                            }
                        })
                        .min_by(|x, y| x.1.total_cmp(&y.1))
                        .map(|(j, _)| j)
                    {
                        used[j] = true;
                        points.push(self.starts[j]);
                        return Some(Half {
                            points,
                            closed: false,
                            stopped: None,
                            hugs,
                        });
                    }
                    let tracing = Tracing {
                        surfaces: [a, b],
                        known: self.known,
                        step: self.step,
                        tolerance: self.tolerance,
                    };
                    if let Some(q) = tracing.known_crossing(&p, tangent) {
                        points.push(q);
                        return Some(Half {
                            points,
                            closed: false,
                            stopped: None,
                            hugs,
                        });
                    }
                    // The faces hold points a little past their surfaces' ends, where a branch
                    // may stop too.
                    let ended = [a, b].iter().any(|s| {
                        at_end(*s, &p, END_REACH * self.least, self.tolerance)
                            || past_end(*s, &p, self.tolerance)
                    });
                    // Nor does one that runs into a surface's end within that reach of its own
                    // start, as near as an end is put on the boundary from: it is the start.
                    if ended && points.iter().all(|q| (q - origin).length() <= reach) {
                        return None;
                    }
                    return Some(Half {
                        points,
                        closed: false,
                        stopped: Some(match ended {
                            true => Stop::SurfaceEnd,
                            false => Stop::Corrector,
                        }),
                        hugs,
                    });
                }
            };
            let first = points.is_empty();
            let reached = on_known(self.known, &next);
            if !self.holds(next_uv) || reached {
                // Out of a face, or onto a known stretch: the branch ends at the start where it
                // left, or else on the known stretch it reached, unless it runs along it.
                let Some(j) = self.start_on(from, first, &p, &next) else {
                    // A walk from a start on a known stretch, or corrected onto one, runs along it.
                    let from_known =
                        on_known(self.known, &origin) || on_known(self.known, &start.point);
                    if reached && !(first && from_known) {
                        points.push(next);
                        return Some(Half {
                            points,
                            closed: false,
                            stopped: None,
                            hugs,
                        });
                    }
                    if first {
                        return None;
                    }
                    // A step out of a face over a known stretch, which gives no start there, as
                    // where the face's edge lies on the other surface, ends where it crosses it.
                    let stopped =
                        if !reached && let Some(q) = self.crossing_out(p, next, tangent, uv, h) {
                            points.push(q);
                            None
                        } else {
                            Some(Stop::TrimExit)
                        };
                    return Some(Half {
                        points,
                        closed: false,
                        stopped,
                        hugs,
                    });
                };
                if first {
                    // A piece shorter than a step, from start to start, is inside both faces at
                    // its middle.
                    let middle = corrected_within(
                        a,
                        b,
                        (origin + self.starts[j]) / 2.,
                        Some(tangent),
                        None,
                        Some(uv),
                        self.tolerance,
                    );
                    if !middle.is_ok_and(|m| self.holds(m.uv) && !on_known(self.known, &m.point)) {
                        return None;
                    }
                }
                used[j] = true;
                points.push(self.starts[j]);
                return Some(Half {
                    points,
                    closed: false,
                    stopped: None,
                    hugs,
                });
            }
            if points.len() > 3 && (next - origin).length() < h {
                return Some(Half {
                    points,
                    closed: true,
                    stopped: None,
                    hugs,
                });
            }
            points.push(next);
            near.push(self.near_boundary(next_uv));
            if t.dot(tangent) > real::cos(TURN * GROWS) {
                h = (h * 2.).min(self.step);
            }
            (p, tangent, uv) = (next, t, next_uv);
        }
    }

    /// Whether the point with parameters `uv` on each face's surface is within [`HUGS`]
    /// tolerances of either face's boundary.
    fn near_boundary(&self, uv: [UVmm; 2]) -> bool {
        (0..2).any(|k| {
            let face = &self.faces[k];
            let at = uv[k].into_window(UVmm(self.lows[k]), face.surface.geometry.periods());
            face.domain.locate(at, HUGS * self.tolerance) == crate::geometry::Location::On
        })
    }
}

/// What tracing a branch needs: the two surfaces, the stretches known to lie on both, which a
/// branch whose corrector stops by one ends on, the longest step and the tolerance.
pub(in crate::intersect) struct Tracing<'a, 'b> {
    pub surfaces: [crate::geometry::PlacedOwnerRef<'b, Surface>; 2],
    pub known: &'a [Known<'b>],
    /// The longest step of the march.
    pub step: f64,
    pub tolerance: f64,
}

impl Tracing<'_, '_> {
    /// Where the branch from `p` along `tangent`, whose corrector stopped it, crosses a known
    /// stretch within the longest step: the point of the stretch where the surfaces' normals are
    /// parallel, as they are wherever two curves on both surfaces cross. `None` where that point
    /// is not proven the only one near `p`, or the chord to it turns from `tangent` by more than
    /// [`TURN`].
    pub(in crate::intersect) fn known_crossing(
        &self,
        p: &Point3,
        tangent: Vector3,
    ) -> Option<Point3> {
        self.known
            .iter()
            .find_map(|known| self.crossing_on(known, p, tangent))
    }

    /// [`Self::known_crossing`] on one stretch. The window reaches [`CROSSING_WIDTH`] longest
    /// steps along the stretch each way from its point nearest `p`, by a proven bound on the
    /// stretch's slowest speed over it, or to the stretch's ends. Over it, the normals' turn
    /// `g` about it has a proven bound `L` on its slope and `e` on its error, so a piece where
    /// `|g|` at both ends exceeds what `L` and `e` allow holds no zero. The pieces left, split to
    /// the bisection's stop, must be one run no longer than twice the tolerance, with `g` of
    /// opposite signs beyond `e` at its ends; its middle is the crossing. A run that reaches an end
    /// of the stretch where `|g|` is within `e`, with `g` beyond `e` at its other end, crosses at
    /// that end.
    fn crossing_on(&self, known: &Known<'_>, p: &Point3, tangent: Vector3) -> Option<Point3> {
        let (from, to) = known.range;
        let t = known.curve.project(p, None).ok()?.0;
        let t = match known.curve.period() {
            Some(period) => from + (t - from).rem_euclid(period),
            None => t,
        }
        .clamp(from, to);
        if (known.curve.point(Umm(t)) - p).length() > self.step {
            return None;
        }
        let (lo, hi) = crossing_window(known, t, CROSSING_WIDTH * self.step)?;
        let Turning { slope, error } = self.turning(known, lo, hi)?;
        let g = |t: f64| self.normals_apart(known, t);
        let stop = rounding::stop(self.tolerance, rounding::size_of([*p]).max(self.step));
        let length =
            |a: f64, b: f64| (known.curve.point(Umm(b)) - known.curve.point(Umm(a))).length();
        let mut pieces = vec![(lo, g(lo)?, hi, g(hi)?)];
        let mut kept = Vec::new();
        let mut split = 0;
        while let Some((a, ga, b, gb)) = pieces.pop() {
            if ga.abs() + gb.abs() - 2. * error > slope * (b - a) {
                continue;
            }
            if length(a, b) <= stop {
                kept.push((a, ga, b, gb));
                continue;
            }
            split += 1;
            if split > MOST_CROSSING_SPLITS {
                return None;
            }
            let m = (a + b) / 2.;
            let gm = g(m)?;
            pieces.push((a, ga, m, gm));
            pieces.push((m, gm, b, gb));
        }
        kept.sort_by(|x, y| x.0.total_cmp(&y.0));
        let (first, last) = (kept.first()?, kept.last()?);
        // One run of pieces, across which `g` changes sign, so a zero is in it and every zero is;
        // its middle is within the tolerance of each where it is no longer than twice that.
        let run = kept.windows(2).all(|w| w[0].2 == w[1].0);
        let (start, end) = ((first.0, first.1), (last.2, last.3));
        // A stretch that ends where the normals are parallel to within `e` may end at the
        // crossing: a run that reaches that end, with `g` beyond `e` at its other end, ends there.
        let ends = match known.curve.period() {
            Some(period) => !rounding::is_whole_period(from, to, period),
            None => true,
        };
        let at_end = |(t, g): (f64, f64)| ends && (t == from || t == to) && g.abs() <= error;
        let crosses =
            (start.1.abs() > error && end.1.abs() > error && (start.1 > 0.) != (end.1 > 0.))
                || (at_end(end) && start.1.abs() > error)
                || (at_end(start) && end.1.abs() > error);
        if !run || !crosses || length(start.0, end.0) > 2. * self.tolerance {
            return None;
        }
        let q = match (at_end(start), at_end(end)) {
            (_, true) => known.curve.point(Umm(end.0)),
            (true, _) => known.curve.point(Umm(start.0)),
            _ => known.curve.point(Umm((start.0 + end.0) / 2.)),
        };
        let chord = q - p;
        (chord.length() <= self.step && chord.dot(tangent) >= real::cos(TURN) * chord.length())
            .then_some(q)
    }

    /// The sine of the angle between the surfaces' unit normals at their points nearest the point
    /// of `known` at `t`, about the stretch's direction there.
    fn normals_apart(&self, known: &Known<'_>, t: f64) -> Option<f64> {
        let c = known.curve.point(Umm(t));
        let along = known.curve.tangent(Umm(t));
        let along = along * rounding::to_t(1., along.length())?;
        let [na, nb] = self
            .surfaces
            .map(|surface| nearest(surface, &c, None, self.tolerance * SETTLES).map(|n| n.1));
        Some(na?.cross(nb?).dot(along))
    }

    /// Proven bounds over `lo..hi` of `known` on how fast [`Self::normals_apart`] changes with the
    /// curve's parameter, and on its error. `None` where the stretch is not a line, circle or NURBS
    /// whose speed is bounded away from zero there, or a
    /// surface's second derivatives are not proven over where its nearest points run, or its
    /// normal is not bounded away from having no direction there.
    fn turning(&self, known: &Known<'_>, lo: f64, hi: f64) -> Option<Turning> {
        let Speeds {
            fastest: speed,
            tangent_turn,
            ..
        } = speeds(known, lo, hi)?;
        let settles = self.tolerance * SETTLES;
        // A point of the stretch has the rounding of its coordinates.
        let size = rounding::size_of([known.curve.point(Umm(lo)), known.curve.point(Umm(hi))]);
        let mut slope = tangent_turn;
        let mut error = rounding::of(NORMALS_ROUNDING);
        for surface in self.surfaces {
            let Bend { bend, skew } = self.bend(surface, known, (lo, hi), speed)?;
            // The nearest point of a surface to a point off it by the stretch's reach moves
            // faster than the point by up to `1 / (1 - bend · reach)`.
            let off = bend * known.reach;
            if off >= 1. {
                return None;
            }
            slope += bend * speed / (1. - off);
            // A foot is off by the solver's stop and the point's rounding, moved on as the point
            // is; the unit normal from `S_u × S_v` rounds by the skew of the parameters.
            error += bend * (settles + rounding::of(size)) / (1. - off)
                + rounding::of(NORMALS_ROUNDING * skew);
        }
        Some(Turning { slope, error })
    }

    /// [`Bend`] of `surface` near its points nearest `known` over `range`, which moves at `speed`
    /// per unit of its parameter.
    fn bend(
        &self,
        surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
        known: &Known<'_>,
        (lo, hi): (f64, f64),
        speed: f64,
    ) -> Option<Bend> {
        if matches!(*surface.as_geometry(), Surface::Plane(_)) {
            return Some(Bend { bend: 0., skew: 1. });
        }
        let settles = self.tolerance * SETTLES;
        // Feet at more points of the range until a box round them is proven to hold them all.
        (FEW_FEET..=MOST_FEET)
            .map(|k| 1_usize << k)
            .find_map(|pieces| {
                let mut hint = None;
                let mut feet = Vec::new();
                for i in 0..=pieces {
                    let t = lo + (hi - lo) * i as f64 / pieces as f64;
                    let (_, _, uv) = nearest(surface, &known.curve.point(Umm(t)), hint, settles)?;
                    hint = Some(uv);
                    feet.push(uv);
                }
                let low = UVmm::new(
                    feet.iter().map(UVmm::u).fold(f64::INFINITY, f64::min),
                    feet.iter().map(UVmm::v).fold(f64::INFINITY, f64::min),
                );
                let high = UVmm::new(
                    feet.iter().map(UVmm::u).fold(f64::NEG_INFINITY, f64::max),
                    feet.iter().map(UVmm::v).fold(f64::NEG_INFINITY, f64::max),
                );
                // Every nearest point is within half a piece of a foot found, and the feet move at
                // most `speed / ((1 - bend · reach) least)`, `least` the parameters' smallest
                // stretch over the box; each foot found is off by the solver's stop. The box grown
                // by that travel holds them once `least` and `bend` are taken over it.
                let mut margin = 0.;
                for _ in 0..MARGIN_TRIES {
                    let lo_uv = UVmm::new(low.u() - margin, low.v() - margin);
                    let hi_uv = UVmm::new(high.u() + margin, high.v() + margin);
                    let Stretch { least, bend, skew } = stretch(surface.geometry, lo_uv, hi_uv)?;
                    let off = bend * known.reach;
                    if off >= 1. {
                        return None;
                    }
                    let travel =
                        (speed * (hi - lo) / (2. * pieces as f64) / (1. - off) + settles) / least;
                    if travel <= margin {
                        return Some(Bend { bend, skew });
                    }
                    margin = travel * MARGIN_GROWTH;
                }
                None
            })
    }
}

/// How many longest steps each way along a known stretch a branch's crossing with it is looked for.
const CROSSING_WIDTH: f64 = 2.;
/// How many times the window of a known stretch is widened to reach the crossing width each way.
const WINDOW_TRIES: usize = 8;
/// How many pieces a window of a NURBS stretch is cut into to bound its speed.
const SPEED_PIECES: usize = 256;
/// The most pieces a window of a known stretch is split into looking for a crossing.
const MOST_CROSSING_SPLITS: usize = 4096;
/// How many roundings of 1 the cross and dot products of unit normals and a unit tangent hold.
const NORMALS_ROUNDING: f64 = 8.;
/// How many times a box's margin is grown to hold the nearest points of a stretch.
const MARGIN_TRIES: usize = 4;
/// How much more than the travel last bounded a box's margin is grown to.
const MARGIN_GROWTH: f64 = 1.25;
/// The fewest pieces, as a power of two, a stretch's range is cut into for the feet that bound
/// where its nearest points run.
const FEW_FEET: u32 = 2;
/// The most such pieces, as a power of two.
const MOST_FEET: u32 = 10;

/// Bounds on how fast a function changes with a parameter, and on the error of its values.
struct Turning {
    slope: f64,
    error: f64,
}

/// Proven bounds over a range of a known stretch, per unit of its parameter.
struct Speeds {
    slowest: f64,
    fastest: f64,
    /// How fast its unit tangent turns.
    tangent_turn: f64,
}

/// A parameter window reaching `reach` along the curve each way from `t`, or its ends.
fn crossing_window(known: &Known<'_>, t: f64, reach: f64) -> Option<(f64, f64)> {
    let (from, to) = known.range;
    let mut width = rounding::to_t(reach, known.curve.tangent(Umm(t)).length())?;
    for _ in 0..WINDOW_TRIES {
        let (lo, hi) = ((t - width).max(from), (t + width).min(to));
        let needed = rounding::to_t(reach, speeds(known, lo, hi)?.slowest)?;
        if needed <= width || (lo == from && hi == to) {
            return Some((lo, hi));
        }
        width = needed.max(width * 2.);
    }
    None
}

/// [`Speeds`] of `known` over `lo..hi`. `None` where the stretch is not a line, circle or NURBS
/// whose speed is bounded away from zero there.
fn speeds(known: &Known<'_>, lo: f64, hi: f64) -> Option<Speeds> {
    let (curve, _) = known.curve.as_free()?;
    let speed = |t: f64| known.curve.tangent(Umm(t)).length();
    // A line's tangent does not turn, and a circle's turns at its speed over its radius. A NURBS
    // moves within each piece of the range at its speed at the piece's middle, give or take its
    // spans' bound on `|C''|` over half the piece; its tangent turns at most at the bound over
    // its slowest speed.
    match curve.as_ref() {
        crate::geometry::Curve::Line(_) => {
            let middle = speed((lo + hi) / 2.);
            Some(Speeds {
                slowest: middle,
                fastest: middle,
                tangent_turn: 0.,
            })
        }
        crate::geometry::Curve::Circle(c) => {
            let middle = speed((lo + hi) / 2.);
            Some(Speeds {
                slowest: middle,
                fastest: middle,
                tangent_turn: middle / c.radius(),
            })
        }
        crate::geometry::Curve::Nurbs(n) => {
            let (slowest, fastest) = (0..SPEED_PIECES)
                .map(|k| {
                    let a = lo + (hi - lo) * k as f64 / SPEED_PIECES as f64;
                    let b = lo + (hi - lo) * (k + 1) as f64 / SPEED_PIECES as f64;
                    let middle = speed((a + b) / 2.);
                    let moved = n.second_most(a, b) * (b - a) / 2. + rounding::of(middle);
                    (middle - moved, middle + moved)
                })
                .fold((f64::INFINITY, 0_f64), |(slow, fast), (s, f)| {
                    (slow.min(s), fast.max(f))
                });
            (slowest > 0.).then(|| Speeds {
                slowest,
                fastest,
                tangent_turn: n.second_most(lo, hi) / slowest,
            })
        }
        _ => None,
    }
}

/// Over a box of a surface's parameters: a lower bound on how far a unit step of them moves its
/// point, an upper bound on how fast its unit normal turns per unit of length, and an upper bound
/// on `|S_u| |S_v| / |S_u × S_v|`.
struct Stretch {
    least: f64,
    bend: f64,
    skew: f64,
}

/// Near where a stretch's nearest points on a surface run: an upper bound on how fast its unit
/// normal turns per unit of length, zero for a plane, and on `|S_u| |S_v| / |S_u × S_v|`.
struct Bend {
    bend: f64,
    skew: f64,
}

/// [`Stretch`] over the box from `lo` to `hi`, from proven bounds on the surface's second
/// derivatives and its first derivatives at the box's middle; `None` where those are not proven
/// or its normal may have no direction in the box.
fn stretch(surface: &Surface, lo: UVmm, hi: UVmm) -> Option<Stretch> {
    let second = surface.second_bounds(lo, hi);
    if !second.error.is_proven() {
        return None;
    }
    let [uu, uv, vv] = second.value.map(|b| b + second.error.bound());
    let middle = UVmm::new((lo.u() + hi.u()) / 2., (lo.v() + hi.v()) / 2.);
    let [su, sv] = surface.derivatives(middle);
    let (hu, hv) = ((hi.u() - lo.u()) / 2., (hi.v() - lo.v()) / 2.);
    // How far the first derivatives may move from their values at the middle, with their rounding.
    let size = su.length().max(sv.length());
    let eu = uu * hu + uv * hv + rounding::of(size);
    let ev = uv * hu + vv * hv + rounding::of(size);
    let (most_u, most_v) = (su.length() + eu, sv.length() + ev);
    let normal = su.cross(sv).length() - (eu * most_v + su.length() * ev);
    if normal <= 0. {
        return None;
    }
    // The smallest singular value of [S_u S_v] is |S_u × S_v| over the largest, which is at most
    // √(|S_u|² + |S_v|²).
    let least = normal / real::hypot(most_u, most_v);
    // From the second derivatives' whole vectors, or tighter where the parameters are skew, from
    // the principal curvatures.
    let bend = ((uu + uv) * most_v + (uv + vv) * most_u) / (normal * least);
    let bend = surface
        .curvature_bound(lo, hi)
        .map_or(bend, |curvature| curvature.min(bend));
    Some(Stretch {
        least,
        bend,
        skew: most_u * most_v / normal,
    })
}

/// How many tolerances from a face's boundary a traced branch may come, away from its ends, and
/// still be taken as crossing the face rather than running along its edge.
const HUGS: f64 = 20.;
/// Points at each end of a traced branch, next to the boundary it starts or ends on, that are not
/// looked at for its coming near the boundary.
const END_POINTS: usize = 2;

/// Whether `p` is on `surface` within `near`, and within `reach` of the surface at an edge of its
/// clamped rectangle that it is not wrapped across and that does not collapse to a point.
fn at_end(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    p: &Point3,
    reach: f64,
    near: f64,
) -> bool {
    let Some((local, uv, ends)) = ends(surface, p, near) else {
        return false;
    };
    let edge = ends.iter().any(|&(k, end)| {
        let mut at = uv;
        at.0[k] = end;
        (surface.geometry.point(at) - local).length() <= reach
    });
    edge && (surface.geometry.point(uv) - local).length() <= near
}

/// Whether `p` is past `surface` at an edge of its clamped rectangle as [`at_end`] takes them: the
/// nearest point of the surface to it is on that edge, and further from it than `near`.
fn past_end(surface: crate::geometry::PlacedOwnerRef<'_, Surface>, p: &Point3, near: f64) -> bool {
    let Some((local, uv, ends)) = ends(surface, p, near) else {
        return false;
    };
    ends.iter().any(|&(k, end)| uv.0[k] == end)
        && (surface.geometry.point(uv) - local).length() > near
}

/// A point in a surface's frame, its parameters, and the ends of the surface's rectangle it is at.
type Ends = (Point3, UVmm, Vec<(usize, f64)>);

/// `p` in `surface`'s frame, the parameters of its nearest point of the surface, and the edges of
/// the surface's clamped rectangle, as a parameter and its value there, that it is not wrapped
/// across and that do not collapse to a point within `near`.
fn ends(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    p: &Point3,
    near: f64,
) -> Option<Ends> {
    let [lo, hi] = surface.geometry.clamped_rectangle()?;
    let local = surface.isometry.inverse_transform_point(*p);
    let uv = surface.geometry.project(&local, None).ok()?;
    let periods = surface.geometry.periods();
    // A side that collapses to a point, as at a pole, is not where the surface ends: a curve goes
    // on through it.
    let collapsed = surface.geometry.singularities(near);
    let ends = (0..2)
        .filter(|&k| periods[k].is_none())
        .flat_map(|k| {
            [lo, hi]
                .into_iter()
                .zip(collapsed[k])
                .filter(|(_, pole)| pole.is_none())
                .map(move |(end, _)| (k, end.0[k]))
        })
        .collect();
    Some((local, uv, ends))
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry3;

    use super::*;
    use crate::geometry::Placed;
    use crate::geometry::Plane;

    /// The saddle `z = x y` over [-1, 1]², as a NURBS.
    fn saddle() -> Placed<Surface> {
        let corners = [(-1., -1.), (-1., 1.), (1., -1.), (1., 1.)]
            .map(|(x, y)| Point3::new(x, y, x * y))
            .to_vec();
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid");
        let nurbs = crate::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
            .expect("four corners");
        let (surface, isometry) =
            crate::geometry::NurbsSurface::standardised(nurbs).expect("the saddle has size");
        Placed::new(
            Surface::Nurbs(surface),
            golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
        )
    }

    fn level() -> Placed<Surface> {
        Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY)
    }

    #[test]
    fn a_crossing_window_reaches_past_a_stretch_that_slows_down() {
        let knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 0., 0.1, 0.15, 1., 1., 1.], 2, false)
                .expect("a clamped knot vector");
        let points = [-0.58, -0.43, -0.205, 0.245, 0.67]
            .map(|x| Vector3::new(x, 0., 0.))
            .to_vec();
        let nurbs = crate::nurbs::Spline::new(knots, points, None).expect("a quadratic");
        let axis = crate::geometry::SpaceCurve::free(
            crate::geometry::Curve::Nurbs(crate::geometry::NurbsCurve::new(nurbs).expect("from 0")),
            golf_spaces::Rigid::IDENTITY,
        );
        let known = Known {
            curve: axis.borrowed(),
            range: (0., 1.),
            bounds: None,
            reach: 0.,
        };
        let t = 0.1;
        let reach = 0.6;
        let (lo, hi) = crossing_window(&known, t, reach).expect("a positive speed throughout");
        let centre = known.curve.point(Umm(t));
        let moved = |end| (known.curve.point(Umm(end)) - centre).length();
        assert!(lo == 0. || moved(lo) >= reach);
        assert!(hi == 1. || moved(hi) >= reach);
    }

    #[test]
    fn a_plane_at_the_outermost_point_of_a_torus_has_no_branch_to_trace() {
        let centre = Point3::new(400., -180., 600.);
        let torus = Placed::new(
            Surface::Torus(crate::geometry::Torus::new(26.5, 4.).expect("regular torus")),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                centre,
                golf_spaces::Rotation3::from_xyzw(0.5, 0.5, -0.5, 0.5),
            ))
            .expect("valid test placement"),
        );
        let contact = centre + Vector3::Z * 30.5;
        let plane = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::translation(contact.x, contact.y, contact.z))
                .expect("valid test placement"),
        );
        // A nearby seed is within the distance tolerance of both surfaces.
        let seed = contact + Vector3::Y * 1e-4;
        let region = Aabb {
            min: contact - Vector3::ONE,
            max: contact + Vector3::ONE,
        };
        let branch = trace(
            &Tracing {
                surfaces: [torus.borrowed(), plane.borrowed()],
                known: &[],
                step: 0.01,
                tolerance: 1e-6,
            },
            seed,
            &region,
            MOST_POINTS,
            None,
        );
        assert!(branch.is_none(), "the plane touches the torus at one point");
    }

    #[test]
    fn a_nearest_point_needs_a_resolved_surface_normal() {
        for (rise, expected) in [(0.5e-12, None), (2e-12, Some(Vector3::Z))] {
            let knots = crate::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
                .expect("linear knots");
            let v = Vector3::new(1., rise, 0.);
            let patch = crate::nurbs::SplineSurface::new(
                knots.clone(),
                knots,
                vec![Point3::ZERO, v, Point3::X, Point3::X + v],
                None,
            )
            .expect("four corners");
            let surface = Placed::new(
                Surface::Nurbs(crate::geometry::NurbsSurface::new(patch)),
                golf_spaces::Rigid::IDENTITY,
            );
            let found = nearest(
                surface.borrowed(),
                &Point3::ZERO,
                Some(UVmm::new(0., 0.)),
                0.,
            );
            assert_eq!(found.map(|(_, normal, _)| normal), expected);
        }
    }

    #[test]
    fn a_corrected_point_is_within_its_bound_of_both_surfaces() {
        // A cylinder of radius 1 about z, and a sphere of radius 1.5 about (0.8, 0, 0).
        let cylinder = Placed::new(
            Surface::Cylinder(crate::geometry::Cylinder::new(1.).expect("the radius is positive")),
            golf_spaces::Rigid::IDENTITY,
        );
        let centre = Point3::new(0.8, 0., 0.);
        let sphere = Placed::new(
            Surface::Sphere(crate::geometry::Sphere::new(1.5).expect("the radius is positive")),
            golf_spaces::Rigid::new(Isometry3::translation(centre.x, centre.y, centre.z))
                .expect("finite placement"),
        );
        for start in [
            Point3::new(1., 0., 1.4),
            Point3::new(0., 1., 0.9),
            Point3::new(-0.3, 0.9, -0.5),
        ] {
            let c = corrected(cylinder.borrowed(), sphere.borrowed(), start, None, 1e-3)
                .expect("the surfaces meet near the start");
            let to_cylinder = (real::hypot(c.point.x, c.point.y) - 1.).abs();
            let to_sphere = ((c.point - centre).length() - 1.5).abs();
            assert!(to_cylinder <= c.off, "{to_cylinder} past {}", c.off);
            assert!(to_sphere <= c.off, "{to_sphere} past {}", c.off);
        }
    }

    #[test]
    fn a_point_past_the_end_of_an_edge_two_clamped_surfaces_share_is_on_neither() {
        const TOLERANCE: f64 = 1e-7;
        // The strip in x = 0 from z = -1 to 1, and the strip turned 30° about y and moved so that
        // its side at z = -1 is the first's at z = 1: they share the line x = 0, z = 1 from y = 0
        // to 10. Past y = 10 the line is where the planes of both strips meet, and both strips'
        // nearest points are their shared corner.
        let turn = core::f64::consts::FRAC_PI_6;
        let (sin, cos) = real::sin_cos(turn);
        let flat = strip(10.);
        let turned = flat
            .moved(
                golf_spaces::Rigid::new(Isometry3::from_parts(
                    Vector3::new(sin, 0., 1. + cos),
                    golf_spaces::Rotation3::from_rotation_y(turn),
                ))
                .expect("finite placement"),
            )
            .expect("a turned strip");
        let [a, b] = [flat.borrowed(), turned.borrowed()];
        for (y, on_both) in [
            (5., true),
            (10. + TOLERANCE / 2., true),
            (10. + 2. * TOLERANCE, false),
        ] {
            let side = Point3::new(0., y, 1.);
            match corrected(a, b, side, None, TOLERANCE) {
                Ok(on) => {
                    assert!(on_both, "{y}: {on:?}");
                    assert!((on.point - side).length() <= on.off, "{:?}", on.point);
                    assert!(on.off <= TOLERANCE, "{y}: {}", on.off);
                }
                Err(missed) => assert!(!on_both && missed == Missed::Unsettled, "{y}: {missed:?}"),
            }
        }
    }

    #[test]
    fn a_trace_of_fewer_than_two_points_is_no_branch() {
        let reach = Aabb {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(1., 1., 1.),
        };
        // With room for one point, both ways stop at the seed.
        let seed = Point3::new(0., 0.5, 0.);
        assert!(
            trace(
                &Tracing {
                    surfaces: [saddle().borrowed(), level().borrowed()],
                    known: &[],
                    step: 0.01,
                    tolerance: 1e-7
                },
                seed,
                &reach,
                1,
                None
            )
            .is_none()
        );
    }

    #[test]
    fn a_correction_that_steps_out_of_its_box_is_given_up() {
        // From above the saddle and the plane z = 0, the first step goes down to z = 0, out of a
        // box a tenth across round the start.
        let (a, b) = (saddle(), level());
        let start = Point3::new(0.5, 0.5, 1.);
        let near = Aabb {
            min: start - Vector3::splat(0.05),
            max: start + Vector3::splat(0.05),
        };
        assert!(
            corrected_within(a.borrowed(), b.borrowed(), start, None, None, None, 1e-7).is_ok()
        );
        assert_eq!(
            corrected_within(
                a.borrowed(),
                b.borrowed(),
                start,
                None,
                Some(&near),
                None,
                1e-7
            )
            .map(|c| c.point),
            Err(Missed::Unsettled)
        );
    }

    #[test]
    fn a_trace_into_where_the_surfaces_touch_stops_for_its_corrector() {
        // The saddle meets the plane z = 0 along x = 0 and y = 0, and touches it where they cross.
        let (a, b) = (saddle(), level());
        let reach = Aabb {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(1., 1., 1.),
        };
        let branch = trace(
            &Tracing {
                surfaces: [a.borrowed(), b.borrowed()],
                known: &[],
                step: 0.01,
                tolerance: 1e-7,
            },
            Point3::new(0., 0.5, 0.),
            &reach,
            MOST_POINTS,
            None,
        );
        let Some(Branch::Points { stopped, .. }) = branch else {
            panic!("a traced branch is points");
        };
        assert_eq!(stopped, vec![Stop::Corrector]);
    }

    #[test]
    fn a_point_beyond_a_corner_of_a_patch_is_past_its_end_and_one_on_it_is_not() {
        // The saddle ends at x = 1 and y = 1, where its corner is (1, 1, 1): a point on the
        // saddle's own formula a little beyond it is nearest the corner, and more than the
        // tolerance from it.
        let saddle = saddle();
        let tolerance = 1e-7;
        let beyond = Point3::new(1. + 1e-5, 1. + 1e-5, (1. + 1e-5) * (1. + 1e-5));
        assert!(past_end(saddle.borrowed(), &beyond, tolerance));
        assert!(!past_end(
            saddle.borrowed(),
            &Point3::new(1., 1., 1.),
            tolerance
        ));
        assert!(!past_end(
            saddle.borrowed(),
            &Point3::new(0.5, 0.5, 0.25),
            tolerance
        ));
    }

    #[test]
    fn a_trim_exit_without_a_boundary_point_is_incomplete() {
        let (saddle, level) = (saddle(), level());
        let Surface::Nurbs(nurbs) = saddle.as_geometry() else {
            panic!("the saddle is a NURBS");
        };
        let (lo, hi) = nurbs.spline().domain();
        let cutoff = saddle
            .project(&Point3::new(0., 0.51, 0.), None)
            .expect("the cutoff lies on the saddle");
        let domains = [
            crate::intersect::face::tests::rectangle(
                lo,
                golf_spaces::Point2::new(hi.x, cutoff.v()),
            ),
            crate::intersect::face::tests::rectangle(
                golf_spaces::Point2::splat(-2.),
                golf_spaces::Point2::splat(2.),
            ),
        ];
        let faces = [saddle.borrowed(), level.borrowed()]
            .into_iter()
            .zip(&domains)
            .map(|(surface, domain)| FaceGeometry {
                surface,
                domain: domain.into(),
                trim_precision: None,
                bounds: None,
                leaves: None,
                parts: None,
            })
            .collect::<Vec<_>>();
        let faces = [faces[0].clone(), faces[1].clone()];
        let starts = [Point3::new(0., 0.25, 0.)];
        let h = 1. / 64.;
        let tolerance = 1e-7;
        let walk = Walk {
            lows: faces.each_ref().map(|f| f.low()),
            faces,
            starts: &starts,
            known: &[],
            step: h,
            least: h,
            turning: h,
            tolerance,
        };
        let start = corrected(
            saddle.borrowed(),
            level.borrowed(),
            starts[0],
            None,
            tolerance,
        )
        .expect("the start is on both surfaces");
        let sign = if start.tangent.y > 0. { 1. } else { -1. };
        let half = walk
            .inside(&start, 0, sign, &mut [true])
            .expect("walk reaches the trim");
        assert_eq!(half.stopped, Some(Stop::TrimExit));
        assert!(half.stopped.is_some_and(|stop| stop.short()));
        assert!(!half.closed);
    }

    #[test]
    fn a_branch_that_stops_for_its_corrector_near_its_start_is_kept() {
        // From (0, 2 h) on the saddle's line x = 0, steps of h reach the origin, where the saddle
        // touches the plane z = 0 and the corrector stops. The start is nearer than the reach an
        // end is put on a surface's end from, but the saddle does not end there.
        let (saddle, level) = (saddle(), level());
        let Surface::Nurbs(nurbs) = saddle.as_geometry() else {
            panic!("the saddle is a NURBS");
        };
        let (lo, hi) = nurbs.spline().domain();
        let domains = [
            crate::intersect::face::tests::rectangle(lo, hi),
            crate::intersect::face::tests::rectangle(
                golf_spaces::Point2::splat(-2.),
                golf_spaces::Point2::splat(2.),
            ),
        ];
        let face = |surface, domain| FaceGeometry {
            trim_precision: None,
            surface,
            domain: crate::geometry::DomainRef::Borrowed(domain),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let faces = [
            face(saddle.borrowed(), &domains[0]),
            face(level.borrowed(), &domains[1]),
        ];
        let (h, tolerance) = (1. / 64., 1e-7);
        let starts = [Point3::new(0., 2. * h, 0.)];
        let walk = Walk {
            lows: faces.each_ref().map(|f| f.low()),
            faces,
            starts: &starts,
            known: &[],
            step: h,
            least: h,
            turning: h,
            tolerance,
        };
        let start = corrected(
            saddle.borrowed(),
            level.borrowed(),
            starts[0],
            None,
            tolerance,
        )
        .expect("the start is on both surfaces");
        let sign = match start.tangent.y < 0. {
            true => 1.,
            false => -1.,
        };
        let half = walk
            .inside(&start, 0, sign, &mut [true])
            .expect("the branch has a piece towards the origin");
        assert_eq!(half.stopped, Some(Stop::Corrector));
        assert_eq!(half.points, vec![Point3::new(0., h, 0.)]);
    }

    /// A strip of a sweep, from z = -1 to 1 above the y axis from 0 to 10, its path's parameter
    /// running from 0 to `span`.
    fn strip(span: f64) -> Placed<Surface> {
        let knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 0., 0., span, span, span, span], 3, false)
                .expect("clamped cubic knots");
        let points = (0..4)
            .map(|i| Point3::new(0., 10. * i as f64 / 3., 0.))
            .collect();
        let line = crate::nurbs::Spline::new(knots, points, None).expect("a straight cubic");
        let path = Placed::new(
            crate::geometry::Curve::Nurbs(crate::geometry::NurbsCurve::new(line).expect("a path")),
            golf_spaces::Rigid::IDENTITY,
        );
        let samples = [0., span].map(|u| (crate::geometry::Umm(u), Vector3::Z));
        let frame = crate::geometry::SweepFrame::interpolated(
            crate::geometry::HermiteFrame::new(path, &samples).expect("a frame along the path"),
        );
        let (line, isometry) = crate::geometry::Line::between(
            &golf_spaces::Point2::new(-1., 0.),
            &golf_spaces::Point2::new(1., 0.),
        )
        .expect("the ends are apart");
        let profile = crate::geometry::Pcurve::new(
            crate::geometry::Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        );
        let sweep = crate::geometry::Sweep::new(
            profile,
            std::sync::Arc::new(frame),
            [crate::geometry::Umm(0.), crate::geometry::Umm(span)],
        )
        .expect("a flat strip");
        Placed::new(
            Surface::Sweep(Box::new(sweep)),
            golf_spaces::Rigid::IDENTITY,
        )
    }

    #[test]
    fn a_trace_to_a_nurbs_surface_s_end_stops_there() {
        // The plane x = 0.3 meets the saddle along a line that runs to both its ends at y = ±1.
        let across = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::new(0.3, 0., 0.),
                golf_spaces::Rotation3::from_rotation_y(core::f64::consts::FRAC_PI_2),
            ))
            .expect("finite placement"),
        );
        let reach = Aabb {
            min: Point3::new(-2., -2., -2.),
            max: Point3::new(2., 2., 2.),
        };
        let branch = trace(
            &Tracing {
                surfaces: [saddle().borrowed(), across.borrowed()],
                known: &[],
                step: 0.05,
                tolerance: 1e-7,
            },
            Point3::new(0.3, 0.13, 0.039),
            &reach,
            MOST_POINTS,
            None,
        );
        let Some(Branch::Points { stopped, .. }) = branch else {
            panic!("a traced branch is points");
        };
        assert_eq!(stopped, vec![Stop::SurfaceEnd; 2]);
    }

    #[test]
    fn a_trace_to_a_clamped_surface_s_end_stops_there_however_fast_its_parameters_run() {
        let reach = Aabb {
            min: Point3::new(-1., -5., -1.),
            max: Point3::new(1., 15., 1.),
        };
        for span in [10., 10_000.] {
            let branch = trace(
                &Tracing {
                    surfaces: [strip(span).borrowed(), level().borrowed()],
                    known: &[],
                    step: 0.5,
                    tolerance: 1e-7,
                }, // Off the steps' grid, so that no point lands on an end.
                Point3::new(0., 5.3, 0.),
                &reach,
                MOST_POINTS,
                None,
            );
            let Some(Branch::Points { stopped, .. }) = branch else {
                panic!("a traced branch is points");
            };
            assert_eq!(stopped, vec![Stop::SurfaceEnd; 2], "{span}");
        }
    }

    #[test]
    fn a_loop_much_smaller_than_the_longest_step_is_traced_closed() {
        // A rod of radius 2 along x through a cylinder of radius 500 about z: a loop 12.6 round
        // where it enters, traced with steps of at most 2.5.
        let big = Placed::new(
            Surface::Cylinder(
                crate::geometry::Cylinder::new(500.).expect("the radius is positive"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let rod = Placed::new(
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("the radius is positive")),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::new(0., 0., 10.),
                real::rotation3(Vector3::Y, core::f64::consts::FRAC_PI_2),
            ))
            .expect("finite placement"),
        );
        let reach = Aabb {
            min: Point3::new(-510., -10., 0.),
            max: Point3::new(510., 10., 20.),
        };
        let branch = trace(
            &Tracing {
                surfaces: [big.borrowed(), rod.borrowed()],
                known: &[],
                step: 2.5,
                tolerance: 1e-7,
            },
            Point3::new(500., 0., 12.),
            &reach,
            MOST_POINTS,
            None,
        );
        let Some(Branch::Points {
            closed, stopped, ..
        }) = branch
        else {
            panic!("a traced branch is points");
        };
        assert!(closed);
        assert_eq!(stopped, Vec::new());
    }

    #[test]
    fn a_trace_with_too_few_points_stops_at_its_limit() {
        let (a, b) = (saddle(), level());
        let reach = Aabb {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(1., 1., 1.),
        };
        let branch = trace(
            &Tracing {
                surfaces: [a.borrowed(), b.borrowed()],
                known: &[],
                step: 0.01,
                tolerance: 1e-7,
            },
            Point3::new(0.5, 0., 0.),
            &reach,
            5,
            None,
        );
        let Some(Branch::Points {
            stopped, points, ..
        }) = branch
        else {
            panic!("a traced branch is points");
        };
        // Five points each way, sharing the seed.
        assert_eq!(stopped, vec![Stop::PointLimit, Stop::PointLimit]);
        assert_eq!(points.len(), 9);
    }

    #[test]
    fn surfaces_that_do_not_meet_at_the_seed_give_no_branch() {
        let above = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::translation(0., 0., 1.)).expect("finite placement"),
        );
        let reach = Aabb {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(1., 1., 2.),
        };
        let branch = trace(
            &Tracing {
                surfaces: [level().borrowed(), above.borrowed()],
                known: &[],
                step: 0.01,
                tolerance: 1e-7,
            },
            Point3::new(0., 0., 0.5),
            &reach,
            MOST_POINTS,
            None,
        );
        assert!(branch.is_none(), "{branch:?}");
    }

    #[test]
    fn a_closed_branch_starts_at_a_traced_point_where_its_start_is_one() {
        // The unit circle where a cylinder about z meets z = 0, traced at 36 points, one of them
        // furthest back along the start direction or else two either side of that place.
        let cylinder = Placed::new(
            Surface::Cylinder(crate::geometry::Cylinder::new(1.).expect("the radius is positive")),
            golf_spaces::Rigid::IDENTITY,
        );
        let back = real::atan2(-START_DIRECTION[1], -START_DIRECTION[0]);
        let circle = |offset: f64| {
            (0..36)
                .map(|i| {
                    let angle = back + core::f64::consts::TAU * (i as f64 + offset) / 36.;
                    Point3::new(real::cos(angle), real::sin(angle), 0.)
                })
                .collect::<Vec<_>>()
        };
        let level = level();
        let surfaces = [cylinder.borrowed(), level.borrowed()];
        let on = circle(0.);
        assert_eq!(started(surfaces, on.clone(), 1e-9), on);
        let between = circle(0.5);
        let found = started(surfaces, between.clone(), 1e-9);
        assert_eq!(found[1..], between[..]);
        let furthest = Point3::new(real::cos(back), real::sin(back), 0.);
        assert!((found[0] - furthest).length() <= 1e-9, "{:?}", found[0]);
    }
}
