/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where two faces are one surface over part of them, within the tolerance, and the curves that
//! bound that part where the surfaces move apart.

use std::borrow::Borrow;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_spaces::PlacementError;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

use crate::geometry::Domain;
use crate::geometry::DomainCoedge;
use crate::geometry::DomainCovertex;
use crate::geometry::DomainLoop;
use crate::geometry::FaceGeometry;
use crate::geometry::FitOptions;
use crate::geometry::GeometryError;
use crate::geometry::Location;
use crate::geometry::OffsetOptions;
use crate::geometry::OffsetParameters;
use crate::geometry::Placed;
use crate::geometry::Surface;
use crate::geometry::TurnedOver;
use crate::geometry::UVmm;
use crate::intersect::IntersectError;
use crate::intersect::UnresolvedSection;
use crate::intersect::closed::MOST_SAME_TURN;
use crate::intersect::face::Known;
use crate::intersect::face::Segment;
use crate::intersect::face::clipped;
use crate::intersect::march;

/// How far from the second surface, as a share of the tolerance, the curve that bounds where two
/// faces are one keeps.
pub(in crate::intersect) const BAND_SHARE: f64 = 0.5;
/// Steps each way of the grid over a face's parameters on which points of the band are looked for.
const BAND_GRID: usize = 32;
/// How many marching steps from a point already traced a seed is taken to be on that curve.
const TRACED_STEPS: f64 = 2.;
/// Bisections that find a seed between two points of the grid, one in the band and one not.
const SEED_BISECTIONS: usize = 40;

/// A point of the grid over the face traced on: where it is, its parameters, and, where its
/// nearest point of the other surface is inside the other face, its distance from that point,
/// signed by the side of the surface's normal it is on, and the sine of the angle between their
/// normals.
#[derive(Clone, Copy)]
struct Sample {
    uv: Point2,
    over: Option<(f64, f64)>,
}

/// A part where two faces are one surface within half the tolerance.
pub(in crate::intersect) enum Band {
    /// No step of the grid leaves the part: the faces are one wherever they overlap there.
    Whole,
    /// The curves that bound the part, inside the meeting box.
    Bounded(Vec<Segment>),
}

/// Where faces `a` and `b` are one surface within half the tolerance, inside `bounds` and, where
/// given, near the boxes `near`. Each curve that bounds that part lies on one face's surface, half
/// the tolerance from the other's, and gives that distance as [`Segment::apart`]. `None` where no
/// part of the faces at least two steps of a [`BAND_GRID`] grid across is one.
/// [`IntersectError::Unresolved`] where the part has an edge inside the faces and no curve along
/// it can be traced.
pub(in crate::intersect) fn band(
    a: &FaceGeometry<'_>,
    b: &FaceGeometry<'_>,
    bounds: &Aabb<Vector3>,
    near: Option<&[Aabb<Vector3>]>,
    known: &[Known<'_>],
    tolerance: f64,
) -> Result<Option<Band>, IntersectError> {
    // The offset of a surface with a closed form is one too, so the other is traced on.
    let swap =
        !closed_form(b.surface.geometry.borrow()) && closed_form(a.surface.geometry.borrow());
    band_in_order(a, b, bounds, near, known, tolerance, swap)
}

fn band_in_order(
    a: &FaceGeometry<'_>,
    b: &FaceGeometry<'_>,
    bounds: &Aabb<Vector3>,
    near: Option<&[Aabb<Vector3>]>,
    known: &[Known<'_>],
    tolerance: f64,
    swap: bool,
) -> Result<Option<Band>, IntersectError> {
    let [on, base] = if swap { [b, a] } else { [a, b] };
    let level = BAND_SHARE * tolerance;
    // Looked for first only at points where the faces' leaves come within the tolerance of each
    // other, and the whole grid made only where there is a part.
    let found = |within| samples(on, base, bounds, within, tolerance);
    let inside = |s: &Sample| {
        s.over
            .is_some_and(|(d, sine)| d.abs() <= level && sine <= MOST_SAME_TURN)
    };
    let n = BAND_GRID + 1;
    let wide = |grid: &[Option<Sample>]| {
        let at = |i: usize, j: usize| grid[i * n + j].as_ref().is_some_and(inside);
        (1..n - 1).any(|i| {
            (1..n - 1)
                .any(|j| at(i, j) && at(i - 1, j) && at(i + 1, j) && at(i, j - 1) && at(i, j + 1))
        })
    };
    // A point of the part is within the tolerance of where the leaves come near.
    if near.is_some() && !found(near).is_some_and(|grid| wide(&grid)) {
        return Ok(None);
    }
    let Some(grid) = found(None) else {
        return Ok(None);
    };
    // Over an area, not only along a line where the faces touch: a point of the grid is in the
    // band with its four neighbours.
    if !wide(&grid) {
        return Ok(None);
    }
    let size = (bounds.max - bounds.min).length().max(tolerance);
    let step = size / march::STEPS_ACROSS;
    // The box curves are traced in: a seed outside it is clipped away whether traced or not.
    let reach = bounds.grown(step);
    let untraced = IntersectError::Unresolved(UnresolvedSection::CoincidentEdge);
    // Seeds where a step of the grid leaves the band, found by bisection, by the side of the base
    // surface the band's edge is on there.
    let mut seeds: [Vec<Point3>; 2] = [Vec::new(), Vec::new()];
    let mut left = false;
    for i in 0..n {
        for j in 0..n {
            let Some(s) = grid[i * n + j].filter(inside) else {
                continue;
            };
            let neighbours = [(1, 0), (0, 1), (-1, 0), (0, -1)].into_iter().filter_map(
                |(di, dj): (i64, i64)| {
                    let (x, y) = (i as i64 + di, j as i64 + dj);
                    (x >= 0 && y >= 0 && (x as usize) < n && (y as usize) < n)
                        .then(|| grid[x as usize * n + y as usize])
                        .flatten()
                },
            );
            for t in neighbours {
                let Some((d, _)) = t.over.filter(|&(d, _)| d.abs() > level) else {
                    continue;
                };
                left = true;
                let side = level.copysign(d);
                match seed(on, base, s.uv, t.uv, side, tolerance) {
                    Some(seed) => seeds[usize::from(d < 0.)].push(seed),
                    None => {
                        let p = on.surface.isometry * on.surface.geometry.point(UVmm(s.uv));
                        if reach.distance_squared(&p) == 0. {
                            return Err(untraced);
                        }
                    }
                }
            }
        }
    }
    if !left {
        return Ok(Some(Band::Whole));
    }
    let mut segments = Vec::new();
    for (k, seeds) in seeds.iter().enumerate() {
        if seeds.is_empty() {
            continue;
        }
        let side = if k == 0 { level } else { -level };
        let Ok(OffsetFace {
            surface, domain, ..
        }) = offset_face(base, side, &OffsetOptions::default())
        else {
            // Only one NURBS fit may be smooth enough to offset. Restart both sides
            // on the other grid so no curve from the first attempt survives.
            if !swap
                && matches!(a.surface.as_geometry(), Surface::Nurbs(_))
                && matches!(b.surface.as_geometry(), Surface::Nurbs(_))
            {
                // The first grid already saw the faces separate. A coarser
                // grid missing that departure must leave it to marching.
                return match band_in_order(a, b, bounds, near, known, tolerance, true)? {
                    Some(Band::Whole) => Ok(None),
                    result => Ok(result),
                };
            }
            return Ok(None);
        };
        let moved = FaceGeometry {
            trim_precision: None,
            surface: surface.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let mut traced: Vec<Point3> = Vec::new();
        let mut branches = Vec::new();
        for &p in seeds {
            if traced
                .iter()
                .any(|q| (q - p).length() < TRACED_STEPS * step)
            {
                continue;
            }
            let Some(branch) = march::trace(
                &march::Tracing {
                    surfaces: [on.surface, moved.surface],
                    known: &[],
                    step,
                    tolerance,
                },
                p,
                &reach,
                march::MOST_POINTS,
                None,
            ) else {
                continue;
            };
            if let crate::intersect::Branch::Points { points, .. } = &branch {
                traced.extend(points.iter().copied());
            }
            branches.push(branch);
        }
        // Each seed in the box is on a curve traced, so that no part of the band's edge is left.
        if seeds.iter().any(|p| {
            reach.distance_squared(p) == 0.
                && !traced
                    .iter()
                    .any(|q| (q - p).length() < TRACED_STEPS * step)
        }) {
            return Err(untraced);
        }
        let pieces = clipped(on.clone(), moved, &branches, bounds, tolerance, None, known)?;
        for mut s in pieces {
            let (pcurve, error) = onto(base, &s, tolerance)?;
            s.pcurves[1] = pcurve;
            s.error = golf_spaces::Error::estimated(s.error.bound().max(error));
            s.apart = Some(match swap {
                false => side,
                true => {
                    // The traced face is `b`, `side` from `a` along `a`'s normal.
                    let p = s.point(0.);
                    let normal = |f: &FaceGeometry<'_>| {
                        march::nearest(f.surface, &p, None, tolerance).map(|(_, n, _)| n)
                    };
                    let agree = normal(a)
                        .zip(normal(b))
                        .is_none_or(|(na, nb)| na.dot(nb) >= 0.);
                    if agree { -side } else { side }
                }
            });
            if swap {
                s.pcurves.swap(0, 1);
            }
            segments.push(s);
        }
    }
    Ok(Some(Band::Bounded(segments)))
}

/// The grid of [`BAND_GRID`] steps each way over `on`'s box of parameters, row by row: each point
/// inside `on` and near `bounds`, and within the tolerance of one of the boxes `within` where given,
/// with how it lies over `other`. `None` where `on` has no box of parameters.
fn samples(
    on: &FaceGeometry<'_>,
    other: &FaceGeometry<'_>,
    bounds: &Aabb<Vector3>,
    within: Option<&[Aabb<Vector3>]>,
    tolerance: f64,
) -> Option<Vec<Option<Sample>>> {
    let (lo, hi) = march::clamped_parameter_box(on)?;
    // Points out of the box are out of the band, but looked at so that its edge is found between
    // them and points in it.
    let near = bounds.grown((bounds.max - bounds.min).length().max(tolerance));
    let low = UVmm(other.low());
    let periods = other.surface.as_geometry().periods();
    let n = BAND_GRID + 1;
    let mut grid = Vec::with_capacity(n * n);
    for i in 0..n {
        let mut hint = None;
        for j in 0..n {
            let t = Vector2::new(i as f64, j as f64) / BAND_GRID as f64;
            let uv = lo + (hi - lo) * t;
            let p = on.surface.isometry * on.surface.geometry.point(UVmm(uv));
            let far = |boxes: &[Aabb<Vector3>]| {
                boxes
                    .iter()
                    .all(|r| r.distance_squared(&p) > tolerance * tolerance)
            };
            if near.distance_squared(&p) > 0.
                || within.is_some_and(far)
                || on.domain.locate(UVmm(uv), 0.) == Location::Outside
            {
                grid.push(None);
                continue;
            }
            let found = march::nearest(other.surface, &p, hint, tolerance);
            hint = found.map(|(_, _, uv)| uv).or(hint);
            let over = found.and_then(|(q, n, uvb)| {
                let window = uvb.into_window(low, periods);
                if other.domain.locate(window, 0.) == Location::Outside {
                    return None;
                }
                let m = march::nearest(on.surface, &p, Some(UVmm(uv)), tolerance)?.1;
                Some((signed(p - q, n), m.cross(n).length()))
            });
            grid.push(Some(Sample { uv, over }));
        }
    }
    Some(grid)
}

/// The point of `on` between parameters `inner`, in the band, and `outer`, out of it, that is
/// `side` from `base` along its normal, by bisection.
fn seed(
    on: &FaceGeometry<'_>,
    base: &FaceGeometry<'_>,
    inner: Point2,
    outer: Point2,
    side: f64,
    tolerance: f64,
) -> Option<Point3> {
    let at = |uv: Point2| on.surface.isometry * on.surface.geometry.point(UVmm(uv));
    let off = |p: &Point3| {
        march::nearest(base.surface, p, None, tolerance).map(|(q, n, _)| signed(p - q, n) / side)
    };
    let (mut lo, mut hi) = (inner, outer);
    for _ in 0..SEED_BISECTIONS {
        let middle = (lo + hi) / 2.;
        match off(&at(middle))? < 1. {
            true => lo = middle,
            false => hi = middle,
        }
    }
    Some(at((lo + hi) / 2.))
}

/// The length of `offset`, from a surface whose normal is `normal`, with the sign of the side of the
/// surface it is on: past the end of the surface, where the offset runs along it, not its part
/// along the normal alone.
fn signed(offset: Vector3, normal: Vector3) -> f64 {
    offset.length().copysign(offset.dot(normal))
}

fn closed_form(surface: &Surface) -> bool {
    matches!(
        surface,
        Surface::Plane(_)
            | Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Sphere(_)
            | Surface::Torus(_)
    )
}

/// A face moved along its normal by [`offset_face`].
#[derive(Clone, Debug)]
pub struct OffsetFace {
    /// The moved surface, placed as the face's surface is.
    pub surface: Placed<Surface>,
    /// The face's trim loops on the moved surface's parameters.
    pub domain: Domain,
    /// The map from the face surface's parameters to the moved surface's.
    pub parameters: OffsetParameters,
    /// [`turned_over`](crate::geometry::OffsetSurface::turned_over).
    pub turned_over: TurnedOver,
}

/// Why [`offset_face`] could not move a face's surface along its normal.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum OffsetFaceError {
    /// The surface has no offset of this distance over the face.
    #[error("the surface cannot be moved along its normal: {0}")]
    Unsupported(GeometryError),
    /// The moved surface's parameters run the other way round.
    #[error("the moved surface is turned over")]
    Reversed,
    /// A trim curve cannot be mapped onto the moved surface's parameters.
    #[error("a trim curve cannot be moved: {0}")]
    TrimCurve(GeometryError),
    /// The face has no box of parameters.
    #[error("the face has no box of parameters")]
    NoBox,
    /// The face's placement and the moved surface's cannot be combined into one with finite
    /// coordinates.
    #[error(transparent)]
    Placement(#[from] PlacementError),
}

/// `face`'s surface moved `distance` along the surface's normal, over the face's box of
/// parameters, with the face's loops on the moved surface. Which surface kinds have an offset is
/// [`offset_surface`](crate::geometry::offset_surface)'s contract with `options`.
pub fn offset_face(
    face: &FaceGeometry<'_>,
    distance: f64,
    options: &OffsetOptions,
) -> Result<OffsetFace, OffsetFaceError> {
    let (lo, hi) = march::clamped_parameter_box(face).ok_or(OffsetFaceError::NoBox)?;
    let base = Arc::clone(face.surface.geometry);
    let moved = crate::geometry::offset_surface(base, distance, [UVmm(lo), UVmm(hi)], options)
        .map_err(OffsetFaceError::Unsupported)?;
    let map = moved.parameters;
    if map.reverses_orientation() {
        return Err(OffsetFaceError::Reversed);
    }
    let loops = face
        .domain
        .loops()
        .iter()
        .map(|l| {
            let coedges = l
                .coedges
                .iter()
                .map(|c| {
                    let uv = map
                        .apply(UVmm(c.start.uv))
                        .ok_or(OffsetFaceError::TrimCurve(GeometryError::Coefficient))?;
                    Ok(DomainCoedge {
                        kind: c.kind,
                        pcurve: map.pcurve(&c.pcurve).map_err(OffsetFaceError::TrimCurve)?,
                        start: DomainCovertex {
                            uv: uv.0,
                            vertex: c.start.vertex,
                        },
                    })
                })
                .collect::<Result<Vec<_>, OffsetFaceError>>()?;
            Ok(DomainLoop {
                kind: l.kind,
                coedges,
            })
        })
        .collect::<Result<Vec<_>, OffsetFaceError>>()?;
    let isometry = face.surface.isometry.compose(moved.surface.isometry)?;
    Ok(OffsetFace {
        surface: Placed::from_storage(moved.surface.geometry.clone(), isometry),
        domain: Domain::new(loops),
        parameters: map,
        turned_over: moved.turned_over,
    })
}

/// Samples along a piece at which its pcurve on the surface it is moved off is checked.
const PCURVE_CHECKS: usize = 64;

/// The pcurve of `segment`'s curve on `face`'s surface, fitted to it, and the furthest it was
/// found, raised onto the surface, from the curve: at the fit's samples and at [`PCURVE_CHECKS`]
/// along the curve.
fn onto(
    face: &FaceGeometry<'_>,
    segment: &Segment,
    tolerance: f64,
) -> Result<(crate::geometry::Pcurve, f64), IntersectError> {
    let view = crate::geometry::Placed::borrowing(&segment.curve, segment.isometry);
    let options = FitOptions {
        tolerance,
        keep_best: true,
        ..FitOptions::default()
    };
    let fitted = crate::geometry::fit_pcurve(
        face.surface.geometry.borrow(),
        &face.surface.isometry,
        view,
        &options,
    )?;
    let pcurve = fitted.toleranced(options.tolerance).value;
    let span = segment.curve.span();
    let at = (0..=PCURVE_CHECKS)
        .map(|k| span * k as f64 / PCURVE_CHECKS as f64)
        .collect::<Vec<_>>();
    let gap = crate::intersect::face::gap(
        &pcurve,
        face.surface,
        &segment.curve,
        segment.isometry.raw(),
        &at,
    );
    Ok((pcurve, fitted.error.max(gap)))
}
