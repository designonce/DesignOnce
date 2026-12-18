/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where a curve meets a surface.

use core::f64::consts::FRAC_PI_2;
use std::collections::HashMap;

use golf_bvh::Aabb;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::ChordLeaf;
use crate::geometry::Curve;
use crate::geometry::FaceLeafParts;
use crate::geometry::RayQuadric;
use crate::geometry::SpaceCurveRef;
use crate::geometry::Surface;
use crate::geometry::SurfaceHierarchy;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::meet::Ranged;
use crate::geometry::meet::leaves_cover_range;
use crate::geometry::meet::stretches_near;

/// Where a curve meets a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveMeeting {
    /// The curve's parameter.
    pub t: f64,
    /// The curve's point at `t`.
    pub point: Point3,
    /// The surface's parameters at its point nearest `point`.
    pub uv: UVmm,
    /// Whether the curve only touches the surface there and leaves on the side it came from.
    pub touching: bool,
}

/// Where a curve meets a surface: at a point, or along a stretch where the curve stays within the
/// tolerance of the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CurveSurfaceMeeting {
    /// The curve crosses or touches the surface at one point.
    Point(CurveMeeting),
    /// The curve stays within the tolerance of the surface over a range of its parameter.
    Stretch {
        /// The curve's parameters at the ends of the stretch, in increasing order.
        t: (f64, f64),
        /// The curve's points at the ends of the stretch.
        points: [Point3; 2],
        /// The surface's parameters at its points nearest `points`.
        uv: [UVmm; 2],
    },
}

impl CurveSurfaceMeeting {
    /// The meeting at the point, or at both ends of the stretch.
    pub fn ends(&self) -> impl Iterator<Item = CurveMeeting> + use<> {
        let (from, to) = match self {
            Self::Point(m) => (*m, None),
            Self::Stretch { .. } => (self.at_end(0), Some(self.at_end(1))),
        };
        core::iter::once(from).chain(to)
    }

    /// The meeting at a point; `None` for a stretch.
    pub fn as_point(&self) -> Option<&CurveMeeting> {
        match self {
            Self::Point(m) => Some(m),
            Self::Stretch { .. } => None,
        }
    }

    /// The meeting at the start (`end` 0) or the end (`end` 1) of the stretch, or the point.
    pub fn at_end(&self, end: usize) -> CurveMeeting {
        match *self {
            Self::Point(m) => m,
            Self::Stretch { t, points, uv } => CurveMeeting {
                t: [t.0, t.1][end],
                point: points[end],
                uv: uv[end],
                touching: false,
            },
        }
    }

    /// The meeting with each of its points moved to `point` of its curve parameter.
    fn placed(self, point: impl Fn(f64) -> Point3) -> Self {
        match self {
            Self::Point(m) => Self::Point(CurveMeeting {
                point: point(m.t),
                ..m
            }),
            Self::Stretch { t, uv, .. } => Self::Stretch {
                t,
                points: [point(t.0), point(t.1)],
                uv,
            },
        }
    }
}

/// The meetings at points of `found`, a stretch giving none.
fn points_only(found: Vec<CurveSurfaceMeeting>) -> Vec<CurveMeeting> {
    found
        .iter()
        .filter_map(CurveSurfaceMeeting::as_point)
        .copied()
        .collect()
}

/// Samples along the range before any are added between them, and steps of the grid over a curve's
/// whole range that the stretches near a face's leaves are sampled on.
const SAMPLES: usize = 64;
/// The fewest steps a stretch near the surface is sampled in.
const LEAST_STEPS: usize = 8;
/// How many times its chord a step's length along the curve may be, between samples.
const ARC_SHARE: f64 = 1.25;
/// The most halvings of the step between two samples nearer the surface than to each other.
const HALVINGS: usize = 16;
/// Bisections refining where the curve crosses the surface.
const BISECTIONS: usize = 60;
/// Golden-section steps finding where the curve comes nearest the surface at a touch.
const GOLDEN_STEPS: usize = 80;
/// The golden ratio's inverse, the share of the stretch each golden-section step keeps.
const GOLDEN: f64 = 0.618_033_988_749_894_8;
/// Maximum parameter separation, as a share of the range, for merging nearby points.
const SAME_SHARE: f64 = 1e-9;

/// Meetings in increasing curve parameter, a stretch by its start. A line meets a plane or quadric
/// in closed form: a line within `tolerance` of the surface over the whole range, as a line in a
/// plane or along a cylinder's or cone's straight direction, gives one stretch over the range.
/// Two quadric roots with penetration within `tolerance` give one touch.
/// On sampled curves, a resolved stationary dip through the surface gives two crossings if
/// its depth exceeds normal-separation rounding and both roots have consistent projections.
/// A stationary point on the surface within rounding gives one touch. Otherwise a same-side
/// approach uses the distance search. A stretch inside tolerance that reaches an end of the
/// sampled range, or covers it, gives a stretch, its ends found to where the curve leaves the
/// tolerance; one where the curve comes back to the side it came from gives a touch.
pub fn curve_surface<'a, 's>(
    curve: impl Into<SpaceCurveRef<'a>>,
    range: (f64, f64),
    surface: impl Into<crate::geometry::PlacedOwnerRef<'s, Surface>>,
    tolerance: f64,
) -> Vec<CurveSurfaceMeeting> {
    full(curve.into(), range, surface.into(), tolerance, 0.)
}

/// All meetings for section tracing when no leaf restriction is available.
/// As in [`section_events_near`], a dip within the tolerance is one touch.
pub fn section_events<'a, 's>(
    curve: impl Into<SpaceCurveRef<'a>>,
    range: (f64, f64),
    surface: impl Into<crate::geometry::PlacedOwnerRef<'s, Surface>>,
    tolerance: f64,
) -> Vec<CurveSurfaceMeeting> {
    full(curve.into(), range, surface.into(), tolerance, tolerance)
}

fn full(
    curve: SpaceCurveRef<'_>,
    range: (f64, f64),
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    tolerance: f64,
    depth: f64,
) -> Vec<CurveSurfaceMeeting> {
    let curve = &curve;
    let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
    if let Some(found) = line_in_closed_form(curve, (lo, hi), surface, tolerance) {
        return found;
    }
    let ranged = Ranged::new(curve, (lo, hi));
    let leaves = ranged.leaves();
    if let Some(proven) = ranged.proven_leaves()
        && let Some(certified) =
            try_certified_leaves(curve, (lo, hi), proven, surface, tolerance, depth, true)
    {
        return certified;
    }
    let mut found = sampled_with(curve, (lo, hi), surface, tolerance, depth, SAMPLES, true);
    if !leaves.is_empty() {
        let extra =
            supplemental_leaf_meetings(curve, (lo, hi), leaves, surface, None, tolerance, depth);
        merge_meetings(&mut found, extra, lo, hi, tolerance);
    }
    found
}

/// [`curve_surface`]'s meetings at points, looking only where the curve comes within `tolerance` of
/// one of `parts`, the parts of the surface's leaves that may hold part of a face, which must hold
/// every part of the surface where a meeting is wanted. A line within `tolerance` of the surface
/// over the whole range gives no meeting; a sampled stretch within it that reaches an end of the
/// range gives its end points.
pub fn curve_surface_near<'a, 's>(
    curve: impl Into<SpaceCurveRef<'a>>,
    range: (f64, f64),
    surface: impl Into<crate::geometry::PlacedOwnerRef<'s, Surface>>,
    parts: &FaceLeafParts<'_>,
    tolerance: f64,
) -> Vec<CurveMeeting> {
    points_only(near(
        curve.into(),
        range,
        surface.into(),
        parts,
        tolerance,
        0.,
        false,
    ))
}

/// Boundary seeds for tracing a face section. A sampled dip no deeper than the caller's
/// search reach (`tolerance`) supplies one contact. Deeper resolved dips supply both roots.
/// The Boolean uses the edge and destination face. [`crate::intersect::face_face`] uses twenty times its face
/// tolerance.
pub fn section_seeds_near<'a, 's>(
    curve: impl Into<SpaceCurveRef<'a>>,
    range: (f64, f64),
    surface: impl Into<crate::geometry::PlacedOwnerRef<'s, Surface>>,
    parts: &FaceLeafParts<'_>,
    tolerance: f64,
) -> Vec<CurveMeeting> {
    points_only(near(
        curve.into(),
        range,
        surface.into(),
        parts,
        tolerance,
        tolerance,
        false,
    ))
}

/// Boundary events for a section, including stretches within the surface's
/// tolerance. The caller still clips them to the trimmed face. As for
/// [`section_seeds_near`], a shallow dip is a contact.
pub fn section_events_near<'a, 's>(
    curve: impl Into<SpaceCurveRef<'a>>,
    range: (f64, f64),
    surface: impl Into<crate::geometry::PlacedOwnerRef<'s, Surface>>,
    parts: &FaceLeafParts<'_>,
    tolerance: f64,
) -> Vec<CurveSurfaceMeeting> {
    near(
        curve.into(),
        range,
        surface.into(),
        parts,
        tolerance,
        tolerance,
        true,
    )
}

fn near(
    curve: SpaceCurveRef<'_>,
    range: (f64, f64),
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    parts: &FaceLeafParts<'_>,
    tolerance: f64,
    crossing_depth: f64,
    include_stretches: bool,
) -> Vec<CurveSurfaceMeeting> {
    let curve = &curve;
    let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
    if let Some(found) = line_in_closed_form(curve, (lo, hi), surface, tolerance) {
        return found;
    }
    // In the surface's frame, a leaf of the curve is kept apart from a part of a leaf of the
    // surface where their boxes keep more than the tolerance apart, or along the part's plane they
    // do.
    let close = |k: usize, ends: [Point3; 2], straying: f64| {
        let near = Aabb::around(ends.into_iter()).grown(straying + tolerance);
        parts.of_leaf(k).any(|part| {
            if !part.aabb().overlaps(&near) {
                return false;
            }
            let Some(n) = part.plane_normal() else {
                return true;
            };
            let (c0, c1) = part.along(n);
            let (e0, e1) = (ends[0].dot(n), ends[1].dot(n));
            let (l0, l1) = (e0.min(e1) - straying, e0.max(e1) + straying);
            l0 <= c1 + tolerance && c0 <= l1 + tolerance
        })
    };
    let same = SAME_SHARE * (hi - lo).abs().max(f64::MIN_POSITIVE);
    let Ok(into) = surface.isometry.inverse() else {
        return sampled_with(
            curve,
            (lo, hi),
            surface,
            tolerance,
            crossing_depth,
            SAMPLES,
            include_stretches,
        );
    };
    let ranged = Ranged::new(curve, (lo, hi));
    let all_leaves = ranged.leaves();
    let active_leaves = overlapping_curve_leaves(all_leaves, parts, &into, tolerance);
    if ranged.proven() && leaves_cover_range(all_leaves, (lo, hi)) {
        if active_leaves.is_empty() {
            return Vec::new();
        }
        if let Some(certified) = try_certified_leaves(
            curve,
            (lo, hi),
            &active_leaves,
            surface,
            tolerance,
            crossing_depth,
            include_stretches,
        ) {
            return certified;
        }
    }
    // Each stretch is sampled on the steps of a grid over the whole range that it reaches into,
    // each step halved until the stretch has at least LEAST_STEPS, so that where the stretch ends
    // only chooses which samples are looked at and how many times the grid is halved.
    let stretches = stretches_near(curve, (lo, hi), parts.bvh(), &into, tolerance, close);
    let step = (hi - lo) / SAMPLES as f64;
    let at = |k: usize| match k == SAMPLES {
        true => hi,
        false => lo + step * k as f64,
    };
    let mut found: Vec<CurveSurfaceMeeting> = grid_runs(stretches, lo, hi)
        .into_iter()
        .flat_map(|(first, last)| {
            let (a, b) = (at(first), at(last));
            let cells = last - first;
            let halved = LEAST_STEPS.div_ceil(cells).next_power_of_two();
            sampled_with(
                curve,
                (a, b),
                surface,
                tolerance,
                crossing_depth,
                cells * halved,
                include_stretches,
            )
            .into_iter()
            .filter(move |m| {
                let Some(m) = m.as_point() else { return true };
                let inner_end =
                    |end: f64, at: f64| (m.t - end).abs() <= same && (end - at).abs() > same;
                !(inner_end(a, lo) || inner_end(b, hi)) || m.touching
            })
        })
        .collect();
    if !active_leaves.is_empty() {
        let extra = supplemental_leaf_meetings(
            curve,
            (lo, hi),
            &active_leaves,
            surface,
            Some(parts),
            tolerance,
            crossing_depth,
        );
        merge_meetings(&mut found, extra, lo, hi, tolerance);
    }
    found
}

/// The signed distance of `p` from the surface along its normal at the nearest point, and the
/// parameters of that point: refined from `hint` where there is one, as for a point next to one
/// already placed, and searched for otherwise.
pub(in crate::intersect) fn side(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    p: &Point3,
    hint: Option<UVmm>,
) -> Option<(f64, UVmm)> {
    side_and_normal(surface, p, hint).map(|(s, uv, _)| (s, uv))
}

/// How far `p` is from the surface's point at `uv`: its distance from the surface, where `uv` is
/// its nearest point, even past a bounded surface's edge, where its distance along the normal there
/// is not.
fn apart(surface: crate::geometry::PlacedOwnerRef<'_, Surface>, p: &Point3, uv: UVmm) -> f64 {
    (surface.isometry * surface.geometry.point(uv) - p).length()
}

/// [`side`], with the surface's unit normal there.
fn side_and_normal(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    p: &Point3,
    hint: Option<UVmm>,
) -> Option<(f64, UVmm, Vector3)> {
    let local = surface.isometry.inverse_transform_point(*p);
    let uv = match hint {
        Some(hint) => surface.geometry.refine_from(&local, hint, 0.),
        None => surface.geometry.project(&local, None),
    }
    .ok()?;
    side_at(surface, &local, uv)
}

/// [`side_and_normal`] at the nearest point of all, searched for from `hint`: for a point whose
/// nearest may be on another part of the surface than the hint's, as the next turn of a helicoid.
fn nearest_side_and_normal(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    p: &Point3,
    hint: Option<UVmm>,
) -> Option<(f64, UVmm, Vector3)> {
    let local = surface.isometry.inverse_transform_point(*p);
    let uv = surface.geometry.project(&local, hint).ok()?;
    side_at(surface, &local, uv)
}

/// The signed distance of `local`, in the surface's frame, from its point at `uv` along its
/// normal there, the parameters, and the normal placed.
fn side_at(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    local: &Point3,
    uv: UVmm,
) -> Option<(f64, UVmm, Vector3)> {
    let n =
        crate::intersect::march::unit_normal(surface.geometry, surface.geometry.derivatives(uv))?;
    Some((
        (local - surface.geometry.point(uv)).dot(n),
        uv,
        surface.isometry.rotation() * n,
    ))
}

/// A line's meetings with a plane, cylinder, sphere or cone; `None` for other curves and surfaces.
fn line_in_closed_form(
    curve: &SpaceCurveRef<'_>,
    (lo, hi): (f64, f64),
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    tolerance: f64,
) -> Option<Vec<CurveSurfaceMeeting>> {
    let (free, placement) = curve.as_free()?;
    if !matches!(free.as_ref(), Curve::Line(_)) {
        return None;
    }
    // A line's point is its start plus its unit direction times the parameter.
    let start = curve.point(Umm(0.));
    let iso = &surface.isometry;
    let o = iso.inverse_transform_point(start);
    let ends = [lo, hi].map(|t| curve.point(Umm(t)));
    let size = rounding::size_of([
        ends[0],
        ends[1],
        iso.inverse_transform_point(ends[0]),
        iso.inverse_transform_point(ends[1]),
        o,
        iso.translation(),
        placement.translation(),
    ])
    .max(rounding::range_size(lo, hi));
    let roots = match surface.as_geometry() {
        Surface::Plane(_) => {
            let along = rounding::to_t(rounding::of(size), hi - lo);
            let rate = iso.inverse_transform_vector(curve.tangent(Umm(0.))).z;
            match along.is_some_and(|bound| rate.abs() > bound) {
                true => vec![(-o.z / rate, false)],
                false => Vec::new(),
            }
        }
        geometry => {
            let v = iso.inverse_transform_vector(curve.point(Umm(1.)) - start);
            RayQuadric::of(geometry)?.meetings(o, v, tolerance)
        }
    };
    let meets = |t: f64, touching: bool| {
        let point = curve.point(Umm(t));
        let (_, uv) = side(surface, &point, None)?;
        (apart(surface, &point, uv) <= tolerance).then_some(CurveMeeting {
            t,
            point,
            uv,
            touching,
        })
    };
    // A line within the tolerance of a plane at both ends and its middle lies on it, as its
    // distance from the plane changes linearly along it. One within the tolerance of a cylinder,
    // sphere or cone there must also stay within it between them. The parameter is the length
    // along the line, so a step of the rounding of its size is too short to tell points apart.
    if let [Some(start), Some(_), Some(end)] = [lo, (lo + hi) / 2., hi].map(|t| meets(t, false))
        && (matches!(*surface.as_geometry(), Surface::Plane(_))
            || stays_within(
                |t| side(surface, &curve.point(Umm(t)), None).map(|(s, _)| s),
                (lo, hi),
                tolerance,
                rounding::of(size),
            ))
    {
        return Some(vec![match lo == hi {
            true => CurveSurfaceMeeting::Point(start),
            false => CurveSurfaceMeeting::Stretch {
                t: (lo, hi),
                points: [start.point, end.point],
                uv: [start.uv, end.uv],
            },
        }]);
    }
    // A root past an end of the range is at that end, where the end is within the tolerance.
    let mut found = roots
        .into_iter()
        .filter_map(|(t, touching)| meets(t.clamp(lo, hi), touching))
        .chain([lo, hi].into_iter().filter_map(|t| meets(t, false)))
        .collect::<Vec<_>>();
    let same = SAME_SHARE * (hi - lo).abs().max(f64::MIN_POSITIVE);
    found.sort_by(|a, b| a.t.total_cmp(&b.t));
    found.dedup_by(|a, b| (a.t - b.t).abs() <= same && a.point.distance(b.point) <= tolerance);
    Some(found.into_iter().map(CurveSurfaceMeeting::Point).collect())
}

/// Whether `off`, a line's signed distance from a cylinder, sphere or cone by its parameter,
/// stays within `tolerance` from `lo` to `hi`, sampled no closer than `resolution`. The distance
/// is convex along the line, as the surface bounds a convex solid on the side against its normal,
/// so between two samples it lies above the lines through the samples next to them. A sample is
/// added between two where those lines go further than `tolerance` below.
fn stays_within(
    off: impl Fn(f64) -> Option<f64>,
    (lo, hi): (f64, f64),
    tolerance: f64,
    resolution: f64,
) -> bool {
    let mut samples = Vec::new();
    for t in [lo, (lo + hi) / 2., hi] {
        match off(t) {
            Some(d) if d.abs() <= tolerance => samples.push((t, d)),
            _ => return false,
        }
    }
    loop {
        let open = (0..samples.len() - 1).find(|&i| {
            samples[i + 1].0 - samples[i].0 > resolution && lowest(&samples, i) < -tolerance
        });
        let Some(i) = open else {
            return true;
        };
        let t = (samples[i].0 + samples[i + 1].0) / 2.;
        match off(t) {
            Some(d) if d.abs() <= tolerance => samples.insert(i + 1, (t, d)),
            _ => return false,
        }
    }
}

/// The least a convex function through `samples`, in increasing parameter, can be between samples
/// `i` and `i + 1`: no less than the line through each pair of samples next to them; minus
/// infinity where there is neither pair.
fn lowest(samples: &[(f64, f64)], i: usize) -> f64 {
    let (a, b) = (samples[i], samples[i + 1]);
    // Each line by a point on it and its slope.
    let line = |p: (f64, f64), q: (f64, f64)| (p, (q.1 - p.1) / (q.0 - p.0));
    let at = |((t0, v0), slope): ((f64, f64), f64), t: f64| v0 + slope * (t - t0);
    let left = i.checked_sub(1).map(|j| line(a, samples[j]));
    let right = samples.get(i + 2).map(|&c| line(b, c));
    let lines = left.into_iter().chain(right).collect::<Vec<_>>();
    let above = |t: f64| {
        lines
            .iter()
            .map(|&l| at(l, t))
            .fold(f64::NEG_INFINITY, f64::max)
    };
    // The greater of two lines is least where they cross, or at an end.
    let crossing = match (left, right) {
        (Some((p, sp)), Some((q, sq))) if sp != sq => {
            Some(((q.1 - sq * q.0 - p.1 + sp * p.0) / (sp - sq)).clamp(a.0, b.0))
        }
        _ => None,
    };
    [a.0, b.0]
        .into_iter()
        .chain(crossing)
        .map(above)
        .fold(f64::INFINITY, f64::min)
}

/// Which side of the surface a signed distance is on, by more than `tolerance`; zero within it.
fn class(s: f64, tolerance: f64) -> i8 {
    match s {
        s if s > tolerance => 1,
        s if s < -tolerance => -1,
        _ => 0,
    }
}

/// A sample of the curve: its parameter, point, signed distance from the surface and the
/// surface's parameters nearest it.
#[derive(Clone, Copy)]
struct Sample {
    t: f64,
    point: Point3,
    side: Option<(f64, UVmm)>,
    /// How fast the signed distance changes along the curve there.
    slope: Option<f64>,
    /// Surface normal at the projected foot, in the common frame.
    normal: Option<Vector3>,
}

impl Sample {
    fn off(&self) -> Option<f64> {
        self.side.map(|(s, _)| s)
    }
}

/// Move the spline controls into the common frame before evaluating their weighted sum.
fn relative_spline(
    curve: SpaceCurveRef<'_>,
) -> Option<(Curve, golf_spaces::Rigid<golf_spaces::Isometry3>, Vector3)> {
    let SpaceCurveRef::Free(placed) = curve else {
        return None;
    };
    let Curve::Nurbs(spline) = placed.as_geometry() else {
        return None;
    };
    let frame = placed.isometry;
    if frame.translation() == Vector3::ZERO {
        return None;
    }
    // Keep the origin inside the control box. In particular, a distant surface origin along a
    // tangent must not round distinct control coordinates to the same value.
    let bounds = spline.control_box();
    let rotation = frame.rotation();
    let surface_origin = rotation.inverse() * -frame.translation();
    let origin = surface_origin.clamp(bounds.min, bounds.max);
    if origin == Vector3::ZERO {
        return None;
    }
    let shifted = spline.spline().translated(&-origin).ok()?;
    // Rotating a distant translation out and back can turn tangential rounding into normal motion.
    let frame = frame.translated(rotation * origin).ok()?;
    // An identity rotation copies its operand exactly. For a rotation, count the size of each
    // control-axis contribution before cancellation in the common frame.
    let rotation_size = if rotation == golf_spaces::Rotation3::IDENTITY
        || rotation == -golf_spaces::Rotation3::IDENTITY
    {
        Vector3::ZERO
    } else {
        (rotation * Vector3::X).abs() * origin.x.abs()
            + (rotation * Vector3::Y).abs() * origin.y.abs()
            + (rotation * Vector3::Z).abs() * origin.z.abs()
    };
    Some((
        Curve::Nurbs(crate::geometry::NurbsCurve::new(shifted).ok()?),
        frame,
        rotation_size,
    ))
}

/// Curve leaves overlapping at least one face leaf part in `parts`, plus immediate neighbors.
fn overlapping_curve_leaves(
    leaves: &[ChordLeaf<Vector3>],
    parts: &FaceLeafParts<'_>,
    into: &golf_spaces::Rigid<crate::geometry::Isometry<3>>,
    tolerance: f64,
) -> Vec<ChordLeaf<Vector3>> {
    let bvh = parts.bvh();
    let mut keep = vec![false; leaves.len()];
    for (idx, leaf) in leaves.iter().enumerate() {
        let ends = leaf.ends.map(|p| *into * p);
        let near = Aabb::around(ends.into_iter()).grown(leaf.bounds.sag + tolerance);
        let mut hit = false;
        bvh.overlapping(&near, |k| {
            if hit {
                return;
            }
            hit = parts.of_leaf(k).any(|part| {
                if !part.aabb().overlaps(&near) {
                    return false;
                }
                let Some(n) = part.plane_normal() else {
                    return true;
                };
                let (c0, c1) = part.along(n);
                let (e0, e1) = (ends[0].dot(n), ends[1].dot(n));
                let (l0, l1) = (e0.min(e1) - leaf.bounds.sag, e0.max(e1) + leaf.bounds.sag);
                l0 <= c1 + tolerance && c0 <= l1 + tolerance
            });
        });
        if hit {
            keep[idx] = true;
            if let Some(prev) = idx.checked_sub(1) {
                keep[prev] = true;
            }
            if idx + 1 < leaves.len() {
                keep[idx + 1] = true;
            }
        }
    }
    leaves
        .iter()
        .zip(keep)
        .filter_map(|(&leaf, kept)| kept.then_some(leaf))
        .collect()
}

/// Whether `surface` admits a single-sheet normal-cone monotonicity certificate.
pub(in crate::intersect) fn supports_monotone_certificate(surface: &Surface) -> bool {
    matches!(
        surface,
        Surface::Plane(_)
            | Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Sphere(_)
            | Surface::Torus(_)
    )
}

fn merged_surface_cone_in_box(
    hier: &SurfaceHierarchy,
    local_box: &Aabb<Vector3>,
    rot: golf_spaces::Rotation3,
) -> Option<(Vector3, f64)> {
    if !hier.proven() || hier.is_empty() {
        return None;
    }
    let mut cones: Vec<(Vector3, f64)> = Vec::new();
    let mut bad = false;
    hier.bvh().overlapping(local_box, |k| {
        if bad {
            return;
        }
        let leaf = hier.leaf(k);
        let spread = leaf.bounds.spread;
        let heading = leaf.bounds.heading;
        if !spread.is_finite() || spread >= FRAC_PI_2 || heading == Vector3::ZERO {
            bad = true;
            return;
        }
        match (rot * heading).try_normalize() {
            Some(unit_h) => cones.push((unit_h, spread)),
            None => bad = true,
        }
    });
    (!bad && !cones.is_empty())
        .then(|| crate::intersect::face::merged_cone(&cones))
        .flatten()
}

/// Whether signed distance from `c_leaf` to `surface` is certified strictly monotone on a single
/// smooth projection sheet.
pub(in crate::intersect) fn interval_certified_monotone(
    c_leaf: &ChordLeaf<Vector3>,
    p_a: &Point3,
    uv_a: UVmm,
    p_b: &Point3,
    uv_b: UVmm,
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
) -> bool {
    if !supports_monotone_certificate(surface.geometry) {
        return false;
    }
    let spread_c = c_leaf.bounds.spread;
    if !spread_c.is_finite() || spread_c >= FRAC_PI_2 || c_leaf.bounds.heading == Vector3::ZERO {
        return false;
    }
    let Some(h_c) = c_leaf.bounds.heading.try_normalize() else {
        return false;
    };
    let apart_a = apart(surface, p_a, uv_a);
    let apart_b = apart(surface, p_b, uv_b);
    let chord = (c_leaf.ends[1] - c_leaf.ends[0]).length();
    let max_d = apart_a.max(apart_b) + 0.5 * chord + c_leaf.bounds.sag;
    if !max_d.is_finite() {
        return false;
    }
    let grown = c_leaf.aabb().grown(max_d);
    let iso = surface.isometry;
    let rot = iso.rotation();
    let Some((h_s, spread_s)) = (match surface.as_geometry() {
        Surface::Plane(_) => Some((rot * Vector3::Z, 0.)),
        _ => {
            let Some(local_box) = crate::intersect::face::box_in_local(&grown, iso) else {
                return false;
            };
            let Some(hier) =
                crate::intersect::face::smooth_analytic_hierarchy(surface.geometry, &local_box)
            else {
                return false;
            };
            merged_surface_cone_in_box(&hier, &local_box, rot)
        }
    }) else {
        return false;
    };
    let total = spread_c + spread_s;
    total < FRAC_PI_2 && h_c.dot(h_s).abs() > real::sin(total)
}

/// Supplemental parameter runs derived from surface leaves narrower than `legacy_step` along any
/// curve leaf in `leaves`, merging overlapping or adjacent surface brackets into contiguous runs.
///
/// For `Surface::Nurbs`, individual adaptive knot/Bézier leaves localize narrow features; for
/// uniform-grid surfaces (`Loft`, `Sweep`), only a surface whose whole overlap box is narrower
/// than `legacy_step` needs a supplemental bracket.
pub(in crate::intersect) fn surface_derived_runs(
    leaves: &[ChordLeaf<Vector3>],
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    parts: Option<&FaceLeafParts<'_>>,
    legacy_step: f64,
    tolerance: f64,
) -> Vec<Vec<f64>> {
    let Ok(into) = surface.isometry.inverse() else {
        return Vec::new();
    };
    let is_nurbs = matches!(*surface.as_geometry(), Surface::Nurbs(_));
    let hier: Option<&SurfaceHierarchy> = match surface.as_geometry() {
        Surface::Nurbs(n) => Some(n.hierarchy()),
        Surface::Loft(l) => Some(l.hierarchy()),
        Surface::Sweep(s) => Some(s.hierarchy()),
        Surface::Helicoid(s) => Some(s.hierarchy()),
        _ => None,
    };
    if parts.is_none() && hier.is_none() {
        return Vec::new();
    }
    let mut intervals: Vec<(f64, f64, f64)> = Vec::new();
    for leaf in leaves {
        let (a, b) = leaf.domain;
        let span = b - a;
        if span <= 0. {
            continue;
        }
        let ends = leaf.ends.map(|p| into * p);
        let d = ends[1] - ends[0];
        let d2 = d.length_squared();
        if d2 <= rounding::squared(rounding::of(rounding::size_of(ends))) {
            continue;
        }
        let near = Aabb::around(ends.into_iter()).grown(leaf.bounds.sag + tolerance);
        let mut emit_box = |s_box: Aabb<Vector3>| {
            if !s_box.overlaps(&near) {
                return;
            }
            let center = (s_box.min + s_box.max) * 0.5;
            let half = (s_box.max - s_box.min) * 0.5;
            let u_center = (center - ends[0]).dot(d) / d2;
            let d_len = d2.sqrt();
            let u_half = (half.x * d.x.abs()
                + half.y * d.y.abs()
                + half.z * d.z.abs()
                + (leaf.bounds.sag + tolerance) * d_len)
                / d2;
            if 2. * u_half * span >= legacy_step {
                return;
            }
            let t_lo = (a + (u_center - u_half).clamp(0., 1.) * span).clamp(a, b);
            let t_mid = (a + u_center.clamp(0., 1.) * span).clamp(a, b);
            let t_hi = (a + (u_center + u_half).clamp(0., 1.) * span).clamp(a, b);
            if t_hi > t_lo {
                intervals.push((t_lo, t_mid, t_hi));
            }
        };
        if is_nurbs {
            if let Some(parts) = parts {
                parts.bvh().overlapping(&near, |k| {
                    for part in parts.of_leaf(k) {
                        emit_box(part.aabb());
                    }
                });
            } else if let Some(hier) = hier {
                hier.bvh().overlapping(&near, |k| {
                    emit_box(hier.leaf(k).aabb());
                });
            }
        } else if let Some(hier) = hier {
            emit_box(hier.aabb());
        }
    }
    if intervals.is_empty() {
        return Vec::new();
    }
    intervals.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.2.total_cmp(&y.2)));
    let mut clusters: Vec<(f64, f64, Vec<f64>)> = Vec::new();
    for (t_lo, t_mid, t_hi) in intervals {
        let slack = rounding::of(rounding::range_size(t_lo, t_hi));
        match clusters.last_mut() {
            Some(cluster) if t_lo <= cluster.1 + slack => {
                cluster.1 = cluster.1.max(t_hi);
                cluster.2.push(t_lo);
                cluster.2.push(t_mid);
                cluster.2.push(t_hi);
            }
            _ => clusters.push((t_lo, t_hi, vec![t_lo, t_mid, t_hi])),
        }
    }
    clusters
        .into_iter()
        .filter_map(|(lo, hi, mut knots)| {
            let slack = rounding::of(rounding::range_size(lo, hi));
            knots.sort_by(f64::total_cmp);
            knots.dedup_by(|a, b| (*a - *b).abs() <= slack);
            (knots.len() >= 2).then_some(knots)
        })
        .collect()
}

/// Direct leaf-endpoint search when every active leaf is certified monotone against `surface`.
fn try_certified_leaves(
    curve: &SpaceCurveRef<'_>,
    (lo, hi): (f64, f64),
    active_leaves: &[ChordLeaf<Vector3>],
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    tolerance: f64,
    crossing_depth: f64,
    stretches: bool,
) -> Option<Vec<CurveSurfaceMeeting>> {
    if active_leaves.is_empty() {
        return Some(Vec::new());
    }
    if !supports_monotone_certificate(surface.geometry) {
        return None;
    }
    let mut cache: HashMap<u64, Option<(f64, UVmm)>> = HashMap::new();
    let mut eval = |t: f64| -> (Point3, Option<(f64, UVmm)>) {
        let p = curve.point(Umm(t));
        let res = *cache
            .entry(t.to_bits())
            .or_insert_with(|| side(surface, &p, None));
        (p, res)
    };
    for leaf in active_leaves {
        let (p0, s0) = eval(leaf.domain.0);
        let (p1, s1) = eval(leaf.domain.1);
        let (_, uv0) = s0?;
        let (_, uv1) = s1?;
        if !interval_certified_monotone(leaf, &p0, uv0, &p1, uv1, surface) {
            return None;
        }
    }
    let same = SAME_SHARE * (hi - lo).abs().max(f64::MIN_POSITIVE);
    let slack = rounding::of(rounding::range_size(lo, hi));
    let mut runs: Vec<Vec<f64>> = Vec::new();
    for leaf in active_leaves {
        let (a, b) = leaf.domain;
        match runs.last_mut() {
            Some(run) if run.last().is_some_and(|&prev| (a - prev).abs() <= slack) => {
                if b > run.last().copied().unwrap_or(a) {
                    run.push(b);
                }
            }
            _ => runs.push(vec![a, b]),
        }
    }
    let query = MeetingQuery {
        curve,
        whole_range: (lo, hi),
        surface,
        tolerance,
        crossing_depth,
    };
    let mut found = Vec::new();
    for knots in runs {
        let run_lo = knots[0];
        let run_hi = knots.last().copied().unwrap_or(run_lo);
        let run_found = extract_meetings_from_knots(&query, &knots, false, true, stretches);
        for m in run_found {
            // A stretch cut short by the run gives nothing in `extract_meetings`.
            let kept = match m {
                CurveSurfaceMeeting::Point(m) => {
                    let inner_end =
                        |end: f64, at: f64| (m.t - end).abs() <= same && (end - at).abs() > same;
                    !(inner_end(run_lo, lo) || inner_end(run_hi, hi)) || m.touching
                }
                CurveSurfaceMeeting::Stretch { .. } => true,
            };
            if kept {
                found.push(m);
            }
        }
    }
    sort_meetings(&mut found, lo, hi, tolerance);
    Some(found)
}

/// Supplemental crossings from curve or surface leaves narrower than one uniform grid step.
fn supplemental_leaf_meetings(
    curve: &SpaceCurveRef<'_>,
    (lo, hi): (f64, f64),
    active_leaves: &[ChordLeaf<Vector3>],
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    parts: Option<&FaceLeafParts<'_>>,
    tolerance: f64,
    crossing_depth: f64,
) -> Vec<CurveMeeting> {
    let legacy_step = (hi - lo) / SAMPLES as f64;
    let slack = rounding::of(rounding::range_size(lo, hi));
    let same = SAME_SHARE * (hi - lo).abs().max(f64::MIN_POSITIVE);
    let mut runs: Vec<Vec<f64>> = Vec::new();

    if active_leaves
        .iter()
        .any(|l| l.domain.1 > l.domain.0 && l.domain.1 - l.domain.0 < legacy_step)
    {
        let mut cache: HashMap<u64, (Point3, Option<(f64, UVmm)>)> = HashMap::new();
        let mut eval = |t: f64| -> (Point3, Option<(f64, UVmm)>) {
            *cache.entry(t.to_bits()).or_insert_with(|| {
                let p = curve.point(Umm(t));
                (p, side(surface, &p, None))
            })
        };
        let mut mark = vec![false; active_leaves.len()];
        for (idx, leaf) in active_leaves.iter().enumerate() {
            let (a, b) = leaf.domain;
            if b <= a || b - a >= legacy_step {
                continue;
            }
            let (pa, sa) = eval(a);
            let (pb, sb) = eval(b);
            let interesting = match (sa, sb) {
                (Some((s0, _)), Some((s1, _))) => {
                    let c0 = class(s0, tolerance);
                    let c1 = class(s1, tolerance);
                    c0 == 0
                        || c1 == 0
                        || c0 != c1
                        || s0.abs() + s1.abs()
                            < ARC_SHARE * (pb - pa).length() + 2. * leaf.bounds.sag
                }
                _ => false,
            };
            if interesting {
                mark[idx] = true;
                if let Some(prev) = idx.checked_sub(1) {
                    mark[prev] = true;
                }
                if idx + 1 < active_leaves.len() {
                    mark[idx + 1] = true;
                }
            }
        }
        for (leaf, kept) in active_leaves.iter().zip(mark) {
            if !kept || leaf.domain.1 <= leaf.domain.0 {
                continue;
            }
            let (a, b) = leaf.domain;
            let mid = (a + b) / 2.;
            match runs.last_mut() {
                Some(run) if run.last().is_some_and(|&prev| (a - prev).abs() <= slack) => {
                    if mid > run.last().copied().unwrap_or(a) && mid < b {
                        run.push(mid);
                    }
                    if b > run.last().copied().unwrap_or(a) {
                        run.push(b);
                    }
                }
                _ => {
                    let mut run = vec![a];
                    if mid > a && mid < b {
                        run.push(mid);
                    }
                    run.push(b);
                    runs.push(run);
                }
            }
        }
    }

    runs.extend(surface_derived_runs(
        active_leaves,
        surface,
        parts,
        legacy_step,
        tolerance,
    ));

    if runs.is_empty() {
        return Vec::new();
    }
    let query = MeetingQuery {
        curve,
        whole_range: (lo, hi),
        surface,
        tolerance,
        crossing_depth,
    };
    let mut extra = Vec::new();
    for knots in runs {
        let run_lo = knots[0];
        let run_hi = knots.last().copied().unwrap_or(run_lo);
        for m in points_only(extract_meetings_from_knots(
            &query, &knots, true, false, false,
        )) {
            let inner_end =
                |end: f64, at: f64| (m.t - end).abs() <= same && (end - at).abs() > same;
            if !(inner_end(run_lo, lo) || inner_end(run_hi, hi)) || m.touching {
                extra.push(m);
            }
        }
    }
    extra
}

/// `extra`'s meetings at points added to `base`, in increasing curve parameter, apart from those
/// within a stretch of `base`.
fn merge_meetings(
    base: &mut Vec<CurveSurfaceMeeting>,
    extra: Vec<CurveMeeting>,
    lo: f64,
    hi: f64,
    tolerance: f64,
) {
    if extra.is_empty() {
        return;
    }
    let same = SAME_SHARE * (hi - lo).abs().max(f64::MIN_POSITIVE);
    let stretches = base
        .iter()
        .filter_map(|m| match m {
            CurveSurfaceMeeting::Stretch { t, .. } => Some(*t),
            CurveSurfaceMeeting::Point(_) => None,
        })
        .collect::<Vec<_>>();
    base.extend(
        extra
            .into_iter()
            .filter(|m| {
                !stretches
                    .iter()
                    .any(|&(a, b)| a - same <= m.t && m.t <= b + same)
            })
            .map(CurveSurfaceMeeting::Point),
    );
    sort_meetings(base, lo, hi, tolerance);
}

/// Sorts meetings by their start's curve parameter, and keeps one of two points at the same
/// parameter within `tolerance` of each other.
fn sort_meetings(found: &mut Vec<CurveSurfaceMeeting>, lo: f64, hi: f64, tolerance: f64) {
    let same = SAME_SHARE * (hi - lo).abs().max(f64::MIN_POSITIVE);
    found.sort_by(|a, b| a.at_end(0).t.total_cmp(&b.at_end(0).t));
    found.dedup_by(|a, b| match (a, b) {
        (CurveSurfaceMeeting::Point(a), CurveSurfaceMeeting::Point(b)) => {
            (a.t - b.t).abs() <= same && a.point.distance(b.point) <= tolerance
        }
        _ => false,
    });
}

struct MeetingQuery<'a, 's> {
    curve: &'a SpaceCurveRef<'a>,
    whole_range: (f64, f64),
    surface: crate::geometry::PlacedOwnerRef<'s, Surface>,
    tolerance: f64,
    crossing_depth: f64,
}

struct LocalFrame<'a, 's> {
    curve: SpaceCurveRef<'a>,
    surface: crate::geometry::PlacedOwnerRef<'s, Surface>,
    rotation_size: Vector3,
}

fn extract_meetings_from_knots(
    query: &MeetingQuery<'_, '_>,
    knots: &[f64],
    halve: bool,
    include_range_ends: bool,
    stretches: bool,
) -> Vec<CurveSurfaceMeeting> {
    let placement = query.surface.isometry.translation();
    let common = golf_spaces::Rigid::IDENTITY
        .translated(-placement)
        .and_then(|shift| {
            Ok((
                query.curve.moved(shift)?,
                query.surface.isometry.translated(-placement)?,
            ))
        });
    let (curve, frame) = match common {
        Ok(found) => found,
        Err(_) => (*query.curve, query.surface.isometry),
    };
    let shifted = relative_spline(curve);
    let (curve, rotation_size) = match &shifted {
        Some((geometry, frame, size)) => (
            SpaceCurveRef::Free(crate::geometry::Placed::borrowing(geometry, *frame)),
            *size,
        ),
        None => (curve, Vector3::ZERO),
    };
    let mut surface = query.surface;
    surface.isometry = frame;
    let sample = |t: f64, hint: Option<UVmm>| {
        let point = curve.point(Umm(t));
        let found = side_and_normal(surface, &point, hint);
        Sample {
            t,
            point,
            side: found.map(|(s, uv, _)| (s, uv)),
            normal: found.map(|(_, _, n)| n),
            slope: found.map(|(_, _, n)| n.dot(curve.tangent(Umm(t)))),
        }
    };
    let unhinted_coarse = halve && matches!(*surface.as_geometry(), Surface::Nurbs(_));
    let mut coarse: Vec<Sample> = Vec::with_capacity(knots.len());
    for &t in knots {
        let hint = if unhinted_coarse {
            None
        } else {
            coarse.last().and_then(|s| s.side).map(|(_, uv)| uv)
        };
        coarse.push(sample(t, hint));
    }
    let samples = if halve && coarse.len() >= 2 {
        let mut refined = vec![coarse[0]];
        let mut stack = coarse
            .windows(2)
            .rev()
            .map(|w| (w[0], w[1], 0usize))
            .collect::<Vec<_>>();
        while let Some((a, b, depth)) = stack.pop() {
            let close = match (a.off(), b.off()) {
                (Some(s0), Some(s1)) => {
                    let c = class(s0, query.tolerance);
                    let turns = match (a.slope, b.slope) {
                        (Some(d0), Some(d1)) => d0 * f64::from(c) <= 0. && d1 * f64::from(c) >= 0.,
                        _ => true,
                    };
                    c == class(s1, query.tolerance)
                        && c != 0
                        && turns
                        && s0.abs() + s1.abs() < ARC_SHARE * (b.point - a.point).length()
                }
                _ => false,
            };
            if close && depth < HALVINGS {
                let m = sample((a.t + b.t) / 2., a.side.map(|(_, uv)| uv));
                stack.push((m, b, depth + 1));
                stack.push((a, m, depth + 1));
                continue;
            }
            refined.push(b);
        }
        refined
    } else {
        coarse
    };
    let local = LocalFrame {
        curve,
        surface,
        rotation_size,
    };
    extract_meetings(query, &local, &samples, include_range_ends, stretches)
}

/// The meetings of the curve with the surface, from `steps` even steps between samples, halved
/// where they come near the surface. A run of more than one sample within the tolerance that
/// reaches an end of the range, or next to a point that cannot be placed, gives a stretch where
/// `stretches`, and its end samples otherwise.
fn sampled_with(
    curve: &SpaceCurveRef<'_>,
    (lo, hi): (f64, f64),
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    tolerance: f64,
    crossing_depth: f64,
    steps: usize,
    stretches: bool,
) -> Vec<CurveSurfaceMeeting> {
    let query = MeetingQuery {
        curve,
        whole_range: (lo, hi),
        surface,
        tolerance,
        crossing_depth,
    };
    // Subtracting the translation from itself leaves exactly zero, keeping local coordinates small
    // when both curve and surface sit far from the origin.
    let placement = surface.isometry.translation();
    let common = golf_spaces::Rigid::IDENTITY
        .translated(-placement)
        .and_then(|shift| {
            Ok((
                curve.moved(shift)?,
                surface.isometry.translated(-placement)?,
            ))
        });
    let (curve, frame) = match common {
        Ok(found) => found,
        Err(_) => (*curve, surface.isometry),
    };
    let shifted = relative_spline(curve);
    let (curve, rotation_size) = match &shifted {
        Some((geometry, frame, size)) => (
            SpaceCurveRef::Free(crate::geometry::Placed::borrowing(geometry, *frame)),
            *size,
        ),
        None => (curve, Vector3::ZERO),
    };
    let mut surface = surface;
    surface.isometry = frame;
    let sample_from = |t: f64, point: Point3, found: Option<(f64, UVmm, Vector3)>| Sample {
        t,
        point,
        side: found.map(|(s, uv, _)| (s, uv)),
        normal: found.map(|(_, _, n)| n),
        slope: found.map(|(_, _, n)| n.dot(curve.tangent(Umm(t)))),
    };
    let sample = |t: f64, hint: Option<UVmm>| {
        let point = curve.point(Umm(t));
        sample_from(t, point, side_and_normal(surface, &point, hint))
    };
    let at = |k: usize| match k == steps {
        true => hi,
        false => lo + (hi - lo) * k as f64 / steps as f64,
    };
    // Each sample's nearest point searched for from the one before, so that the search starts near
    // the foot. Only refined from it, the foot would stay on the part of the surface the one
    // before is near, and miss where the curve crosses another, as the next turn of a helicoid.
    let mut coarse: Vec<Sample> = Vec::with_capacity(steps + 1);
    for k in 0..=steps {
        let hint = coarse.last().and_then(|s| s.side).map(|(_, uv)| uv);
        let point = curve.point(Umm(at(k)));
        coarse.push(sample_from(
            at(k),
            point,
            nearest_side_and_normal(surface, &point, hint),
        ));
    }
    // A point's distance from the surface changes by no more than the length along the curve, so
    // the curve can come back to the surface between two samples on one side only where their
    // distances add up to less than that length, and where the distance turns back between them:
    // it heads towards the surface at the first and away at the second. Those steps are halved,
    // so that two crossings close together, or a touch between them, are found.
    let mut samples = vec![coarse[0]];
    let mut stack = coarse
        .windows(2)
        .rev()
        .map(|w| (w[0], w[1], 0usize))
        .collect::<Vec<_>>();
    while let Some((a, b, depth)) = stack.pop() {
        let close = match (a.off(), b.off()) {
            (Some(s0), Some(s1)) => {
                let c = class(s0, tolerance);
                let turns = match (a.slope, b.slope) {
                    (Some(d0), Some(d1)) => d0 * f64::from(c) <= 0. && d1 * f64::from(c) >= 0.,
                    _ => true,
                };
                c == class(s1, tolerance)
                    && c != 0
                    && turns
                    && s0.abs() + s1.abs() < ARC_SHARE * (b.point - a.point).length()
            }
            _ => false,
        };
        if close && depth < HALVINGS {
            let m = sample((a.t + b.t) / 2., a.side.map(|(_, uv)| uv));
            stack.push((m, b, depth + 1));
            stack.push((a, m, depth + 1));
            continue;
        }
        samples.push(b);
    }
    let local = LocalFrame {
        curve,
        surface,
        rotation_size,
    };
    extract_meetings(&query, &local, &samples, true, stretches)
}

fn extract_meetings(
    query: &MeetingQuery<'_, '_>,
    local: &LocalFrame<'_, '_>,
    samples: &[Sample],
    include_range_ends: bool,
    stretches: bool,
) -> Vec<CurveSurfaceMeeting> {
    let curve = local.curve;
    let original = query.curve;
    let (lo, hi) = query.whole_range;
    let surface = local.surface;
    let placed_surface = query.surface;
    let rotation_size = local.rotation_size;
    let tolerance = query.tolerance;
    let crossing_depth = query.crossing_depth;
    let sample = |t: f64, hint: Option<UVmm>| {
        let point = curve.point(Umm(t));
        let found = side_and_normal(surface, &point, hint);
        Sample {
            t,
            point,
            side: found.map(|(s, uv, _)| (s, uv)),
            normal: found.map(|(_, _, n)| n),
            slope: found.map(|(_, _, n)| n.dot(curve.tangent(Umm(t)))),
        }
    };
    // A meeting is placed on the surface by searching, as steps from a hint may settle on a point
    // that is not the nearest.
    let meeting_at = |s: Sample, touching: bool| {
        let (_, uv) = s.side?;
        (apart(surface, &s.point, uv) <= tolerance).then_some(CurveMeeting {
            t: s.t,
            point: s.point,
            uv,
            touching,
        })
    };
    let meeting = |t, touching| meeting_at(sample(t, None), touching);
    // Compare the separation in its normal direction. Pure tangential coordinates on an
    // axis-aligned plane introduce no rounding in that direction.
    let separation_error = |s: &Sample| {
        let (_, uv) = s.side?;
        let n = s.normal?;
        let local = surface.isometry.inverse_transform_point(s.point);
        let foot = surface.geometry.point(uv);
        let local_n = surface.isometry.inverse_transform_vector(n);
        let relative = curve.placement().translation();
        let controls = match curve {
            SpaceCurveRef::Free(c) => {
                if let Curve::Nurbs(spline) = c.as_geometry() {
                    let spline = spline.spline();
                    let knots = spline.knots();
                    let degree = knots.degree();
                    let start = knots.span(knots.constrain(s.t)) - degree;
                    let weights = (c.isometry.rotation().inverse() * n).abs();
                    spline
                        .control_points()
                        .skip(start)
                        .take(degree + 1)
                        .map(|p| p.abs().dot(weights))
                        .fold(0., f64::max)
                } else {
                    0.
                }
            }
            _ => 0.,
        };
        let size = controls
            + (local.abs() + foot.abs()).dot(local_n.abs())
            + (rotation_size + s.point.abs() + relative.abs() + (s.point - relative).abs())
                .dot(n.abs());
        // Two rotations, subtraction and a three-term dot product.
        const SEPARATION_ROUNDING: f64 = 16. * f64::EPSILON;
        Some(SEPARATION_ROUNDING * size)
    };
    // Project from both ends at the same parameter. Disagreeing feet or opposed normals
    // leave the branch unresolved. A normal foot has no tangential displacement.
    let midpoint = |a: Sample, b: Sample| {
        let t = (a.t + b.t) / 2.;
        let at = sample(t, Some(a.side?.1));
        {
            let other = sample(t, Some(b.side?.1));
            let (side, uv) = at.side?;
            let foot = surface.isometry * surface.geometry.point(uv);
            let other_foot = surface.isometry * surface.geometry.point(other.side?.1);
            let normal = at.normal?;
            if foot.distance(other_foot) > tolerance
                || normal.dot(other.normal?) <= 0.
                || normal.dot(a.normal?) <= 0.
                || normal.dot(b.normal?) <= 0.
                || (at.point - foot - normal * side).length() > tolerance
            {
                return None;
            }
        }
        Some(at)
    };
    let opposite_sides = |a: Sample, b: Sample| {
        Some(
            a.off()?.abs().min(b.off()?.abs()) > tolerance
                && a.off()?.signum() != b.off()?.signum(),
        )
    };
    let refine = |mut a: Sample, mut b: Sample, slope: bool| {
        let value = |s: Sample| if slope { s.slope } else { s.off() };
        let left = value(a)?;
        if left.signum() == value(b)?.signum() {
            return None;
        }
        let through = !slope && opposite_sides(a, b)?;
        for _ in 0..BISECTIONS {
            // A coarse bracket can span a bend or project onto the edge of a bounded surface.
            // Use one foot to narrow an established sign change until the two hints are local.
            let at = if through && a.point.distance(b.point) > tolerance {
                sample((a.t + b.t) / 2., Some(a.side?.1))
            } else {
                midpoint(a, b)?
            };
            let v = value(at)?;
            if !v.is_finite() {
                return None;
            }
            if v == 0. || at.t == a.t || at.t == b.t {
                return Some(at);
            }
            if v.signum() == left.signum() {
                a = at;
            } else {
                b = at;
            }
        }
        midpoint(a, b)
    };
    let crossing = |a: Sample, b: Sample| {
        // Samples outside the search reach on opposite sides already establish a crossing.
        // Inside the reach, each side of a shallow dip needs a root resolved to rounding.
        let resolved_sides = opposite_sides(a, b)?;
        let at = refine(a, b, false)?;
        // The root can lie between adjacent representable parameters.
        let t_error = f64::EPSILON * at.t.abs() * at.slope?.abs();
        if apart(surface, &at.point, at.side?.1) > tolerance
            || (!resolved_sides && at.off()?.abs() > separation_error(&at)? + t_error)
        {
            return None;
        }
        let checked = sample(at.t, None);
        // Check the normal residual at both feet. Their tangential positions agree to the
        // projection tolerance, which can exceed rounding along the normal.
        if (!resolved_sides && checked.off()?.abs() > separation_error(&checked)? + t_error)
            || checked.normal?.dot(at.normal?) <= 0.
            || surface
                .geometry
                .point(checked.side?.1)
                .distance(surface.geometry.point(at.side?.1))
                > tolerance
        {
            return None;
        }
        meeting_at(checked, false)
    };
    // When the slope cannot locate a touch, minimize the distance between the samples, reusing the
    // surviving golden-section evaluation with per-bracket-point UV hints so opposing sheets cannot
    // cross-contaminate.
    let nearest = |a: &Sample, b: &Sample| {
        let eval = |t: f64, hint: Option<UVmm>| -> Option<(f64, UVmm)> {
            let (s, uv) = side(placed_surface, &original.point(Umm(t)), hint)?;
            Some((s.abs(), uv))
        };
        let (mut x, mut y) = (a.t, b.t);
        let (mut hx, mut hy) = (a.side.map(|(_, uv)| uv), b.side.map(|(_, uv)| uv));
        let mut p = y - GOLDEN * (y - x);
        let mut q = x + GOLDEN * (y - x);
        let (mut fp, mut hp) = {
            let (v, uv) = eval(p, hx)?;
            (v, Some(uv))
        };
        let (mut fq, mut hq) = {
            let (v, uv) = eval(q, hy)?;
            (v, Some(uv))
        };
        let mut best = if fp <= fq { (p, hp?) } else { (q, hq?) };
        for _ in 1..GOLDEN_STEPS {
            if y - x <= rounding::floor(rounding::range_size(x, y)) || p == x || q == y {
                break;
            }
            if fp <= fq {
                y = q;
                hy = hq;
                q = p;
                fq = fp;
                hq = hp;
                p = y - GOLDEN * (y - x);
                if p <= x || p >= q {
                    break;
                }
                let hint = if (p - x).abs() <= (q - p).abs() {
                    hx
                } else {
                    hq
                };
                let (v, uv) = eval(p, hint)?;
                fp = v;
                hp = Some(uv);
                best = if fp <= fq { (p, uv) } else { (q, hq?) };
            } else {
                x = p;
                hx = hp;
                p = q;
                fp = fq;
                hp = hq;
                q = x + GOLDEN * (y - x);
                if q <= p || q >= y {
                    break;
                }
                let hint = if (y - q).abs() <= (q - p).abs() {
                    hy
                } else {
                    hp
                };
                let (v, uv) = eval(q, hint)?;
                fq = v;
                hq = Some(uv);
                best = if fq < fp { (q, uv) } else { (p, hp?) };
            }
        }
        Some(best)
    };
    // Whether a sample is within the tolerance of the surface: on neither side of it, and near the
    // surface's point nearest it, which past a bounded surface's edge it need not be.
    let within = |s: &Sample| {
        s.side.is_some_and(|(off, uv)| {
            class(off, tolerance) == 0 && apart(surface, &s.point, uv) <= tolerance
        })
    };
    // Where the curve leaves the tolerance between `inside`, within it, and `outside`, a placed
    // sample beyond it: the last bisection within it.
    let leaves = |mut inside: Sample, mut outside: Sample| {
        for _ in 0..BISECTIONS {
            let at = sample((inside.t + outside.t) / 2., inside.side.map(|(_, uv)| uv));
            if at.t == inside.t || at.t == outside.t {
                break;
            }
            match within(&at) {
                true => inside = at,
                false => outside = at,
            }
        }
        inside.t
    };
    let mut found = Vec::new();
    let mut k = 0;
    while k < samples.len() {
        let Some(s) = samples[k].off() else {
            k += 1;
            continue;
        };
        let c = class(s, tolerance);
        if c != 0 {
            if let Some(next) = samples.get(k + 1)
                && next.off().is_some_and(|n| class(n, tolerance) == -c)
            {
                found.extend(crossing(samples[k], *next).map(CurveSurfaceMeeting::Point));
            }
            k += 1;
            continue;
        }
        // A stretch within the tolerance, between the samples either side of it.
        let first = k;
        while samples
            .get(k + 1)
            .is_some_and(|s| s.off().is_some_and(|s| class(s, tolerance) == 0))
        {
            k += 1;
        }
        let before = first.checked_sub(1).map(|j| samples[j]);
        let after = samples.get(k + 1).copied();
        let side_of = |s: Option<Sample>| s.and_then(|s| s.off()).map(|s| class(s, tolerance));
        match (before, after, side_of(before), side_of(after)) {
            // Through the surface, between the samples either side.
            (Some(b), Some(a), Some(x), Some(y)) if x == -y => {
                found.extend(crossing(b, a).map(CurveSurfaceMeeting::Point));
            }
            // Back to the side it came from: a touch where the curve comes nearest the surface.
            (Some(b), Some(a), Some(before_side), Some(_)) => {
                let mut located = false;
                if let Some(mid) = refine(b, a, true)
                    && let Some((off, uv)) = mid.side
                    && let Some(rounding) = separation_error(&mid)
                {
                    if off.abs() <= rounding && apart(surface, &mid.point, uv) <= tolerance {
                        found.push(CurveSurfaceMeeting::Point(CurveMeeting {
                            t: mid.t,
                            point: mid.point,
                            uv,
                            touching: true,
                        }));
                        located = true;
                    } else if off.abs() > rounding.max(crossing_depth)
                        && off.signum() != f64::from(before_side)
                        && let (Some(first), Some(second)) = (crossing(b, mid), crossing(mid, a))
                    {
                        found.extend([first, second].map(CurveSurfaceMeeting::Point));
                        located = true;
                    }
                }
                if !located {
                    found.extend(
                        nearest(&b, &a)
                            .and_then(|(t, _)| meeting(t, true))
                            .map(CurveSurfaceMeeting::Point),
                    );
                }
            }
            // At an end of the range, or next to a point that could not be placed: each run of
            // samples within the tolerance is a stretch where `stretches`, its ends where the curve
            // leaves it, and its end samples otherwise. Skipped on supplemental runs (where the
            // grid over the whole range already handles stretches at its ends) and on runs cut
            // short inside `(lo, hi)`.
            _ if include_range_ends => {
                let same_end = SAME_SHARE * (hi - lo).abs().max(f64::MIN_POSITIVE);
                let cut_left = before.is_none() && (samples[first].t - lo).abs() > same_end;
                let cut_right = after.is_none() && (samples[k].t - hi).abs() > same_end;
                let whole = !cut_left && !cut_right;
                if whole && stretches && k > first {
                    let placed = |s: Option<Sample>| s.filter(|s| s.off().is_some());
                    let mut j = first;
                    while j <= k {
                        if !within(&samples[j]) {
                            j += 1;
                            continue;
                        }
                        let a = j;
                        while j < k && within(&samples[j + 1]) {
                            j += 1;
                        }
                        let below = match a > first {
                            true => Some(samples[a - 1]),
                            false => placed(before),
                        };
                        let above = match j < k {
                            true => Some(samples[j + 1]),
                            false => placed(after),
                        };
                        let start = below.map_or(samples[a].t, |s| leaves(samples[a], s));
                        let end = above.map_or(samples[j].t, |s| leaves(samples[j], s));
                        match (start < end, meeting(start, false), meeting(end, false)) {
                            (true, Some(start), Some(end)) => {
                                found.push(CurveSurfaceMeeting::Stretch {
                                    t: (start.t, end.t),
                                    points: [start.point, end.point],
                                    uv: [start.uv, end.uv],
                                });
                            }
                            (_, start, end) => {
                                found.extend(
                                    start.into_iter().chain(end).map(CurveSurfaceMeeting::Point),
                                );
                            }
                        }
                        j += 1;
                    }
                } else if whole {
                    // One sample within the tolerance at an end of the range, on the other side
                    // of the surface from the sample next to it, past the tolerance: the curve
                    // crosses the surface between them, inside the range, which is where it meets
                    // it, rather than at the end, which a grazing crossing leaves far from it.
                    let inside = match (k == first, before, after) {
                        (true, None, Some(next)) => Some((samples[first], next)),
                        (true, Some(previous), None) => Some((previous, samples[first])),
                        _ => None,
                    };
                    let crossed = inside.and_then(|(a, b)| {
                        let end = match before.is_none() {
                            true => a,
                            false => b,
                        };
                        let resolved = end.off()?.abs() > separation_error(&end)?;
                        let opposite = a.off()?.signum() != b.off()?.signum();
                        (resolved && opposite).then(|| crossing(a, b)).flatten()
                    });
                    match crossed {
                        Some(m) => found.push(CurveSurfaceMeeting::Point(m)),
                        None => {
                            found.extend(
                                meeting(samples[first].t, false).map(CurveSurfaceMeeting::Point),
                            );
                            if k > first {
                                found.extend(
                                    meeting(samples[k].t, false).map(CurveSurfaceMeeting::Point),
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        k += 1;
    }
    sort_meetings(&mut found, lo, hi, tolerance);
    found
        .into_iter()
        .map(|m| m.placed(|t| original.point(Umm(t))))
        .collect()
}

/// The runs of cells of a grid of [`SAMPLES`] steps from `lo` to `hi` that `stretches`, in order
/// of their starts, reach into, as the first cell and the one past the last: at least one cell
/// for each stretch, and one run where they meet.
fn grid_runs(
    stretches: impl IntoIterator<Item = (f64, f64)>,
    lo: f64,
    hi: f64,
) -> Vec<(usize, usize)> {
    let step = (hi - lo) / SAMPLES as f64;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (a, b) in stretches {
        let first = (((a - lo) / step).floor().max(0.) as usize).min(SAMPLES - 1);
        let last = (((b - lo) / step).ceil().max(0.) as usize).min(SAMPLES);
        match runs.last_mut() {
            Some(run) if run.1 >= first => run.1 = run.1.max(last),
            _ => runs.push((first, last.max(first + 1))),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_beside_a_helicoid_meets_each_of_its_turns() {
        use crate::geometry::Line;
        use crate::geometry::SpaceCurve;

        // A line up through ten turns of a flank, at distance 5 half a turn round from where the
        // flank starts: it crosses each turn, 1 apart, at heights 0.5 to 9.5.
        const TOLERANCE: f64 = 1e-7;
        let flank = crate::intersect::face::tests::flank(10.);
        let (line, iso) = Line::between(&Point3::new(-5., 0., -0.5), &Point3::new(-5., 0., 10.5))
            .expect("distinct ends");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("valid test placement"),
        );
        let heights = curve_surface(&curve, (0., line.length()), &flank, TOLERANCE)
            .iter()
            .map(|m| m.as_point().expect("the line crosses the flank").point.z)
            .collect::<Vec<_>>();
        // A point within the tolerance of a turn is within the tolerance over the cosine of the
        // turn's slope, 1 a turn round 5, of its height.
        let along = TOLERANCE * (1. + (1. / (core::f64::consts::TAU * 5.)).powi(2)).sqrt();
        assert_eq!(heights.len(), 10, "{heights:?}");
        for (k, z) in heights.iter().enumerate() {
            assert!((z - (0.5 + k as f64)).abs() <= along, "{heights:?}");
        }
    }

    #[test]
    fn a_line_crosses_a_plane_when_its_rise_exceeds_coordinate_rounding() {
        use crate::geometry::Line;
        use crate::geometry::Placed;
        use crate::geometry::Plane;
        use crate::geometry::SpaceCurve;

        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        for (rise, count) in [(0.5e-6, 0), (2e-6, 1)] {
            let a = Point3::new(1e6, 0., -rise / 2.);
            let b = Point3::new(1e6 + 1., 0., rise / 2.);
            let (line, iso) = Line::between(&a, &b).expect("distinct ends");
            let curve = SpaceCurve::free(
                Curve::Line(line),
                golf_spaces::Rigid::new(iso).expect("valid test placement"),
            );
            let meetings = curve_surface(&curve, (0., line.length()), &plane, 1e-12);
            assert_eq!(meetings.len(), count);
            assert!(meetings.iter().all(|m| m.as_point().is_some()));
        }
    }

    #[test]
    fn a_stretch_at_either_end_of_a_range_is_sampled_in_the_cell_there() {
        assert_eq!(grid_runs([(0., 0.)], 0., 1.), vec![(0, 1)]);
        assert_eq!(grid_runs([(1., 1.)], 0., 1.), vec![(SAMPLES - 1, SAMPLES)]);
        assert_eq!(
            grid_runs([(0., 0.1), (0.1, 0.2), (1., 1.)], 0., 1.),
            vec![(0, 13), (SAMPLES - 1, SAMPLES)]
        );
    }

    fn wavy_bezier_surface() -> crate::geometry::Placed<Surface> {
        // Single quadratic Bezier patch over [0, 1]^2 whose z dips negative at u=0.5 (z=-0.2) and
        // is positive at u=0, 1 (z=+0.15), giving two roots at u ≈ 0.20 and u ≈ 0.80 inside the
        // same surface leaf (away from endpoints and midpoint).
        let knots_u = crate::nurbs::KnotVector::bezier(2).expect("quadratic");
        let knots_v = crate::nurbs::KnotVector::bezier(1).expect("linear");
        let points = vec![
            Point3::new(0., 0., 0.15),
            Point3::new(0., 1., 0.15),
            Point3::new(0.5, 0., -0.55),
            Point3::new(0.5, 1., -0.55),
            Point3::new(1., 0., 0.15),
            Point3::new(1., 1., 0.15),
        ];
        let nurbs = crate::nurbs::SplineSurface::new(knots_u, knots_v, points, None)
            .expect("valid wavy patch");
        crate::geometry::Placed::new(
            Surface::Nurbs(crate::geometry::NurbsSurface::new(nurbs)),
            golf_spaces::Rigid::IDENTITY,
        )
    }

    #[test]
    fn flat_line_finds_two_roots_inside_single_wavy_nurbs_surface_leaf() {
        use crate::geometry::Line;
        use crate::geometry::SpaceCurve;

        let surface = wavy_bezier_surface();
        let (line, iso) = Line::between(&Point3::new(0., 0.5, 0.), &Point3::new(1., 0.5, 0.))
            .expect("distinct ends");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("rigid"),
        );
        let meetings = curve_surface(&curve, (0., line.length()), &surface, 1e-6);
        assert_eq!(meetings.len(), 2, "{meetings:?}");
        assert!(
            meetings
                .iter()
                .all(|m| m.as_point().is_some_and(|m| !m.touching))
        );
    }

    #[test]
    fn off_center_leaf_cut_inside_legacy_bracket_does_not_suppress_split() {
        use crate::geometry::NurbsCurve;
        use crate::geometry::Placed;
        use crate::geometry::Plane;
        use crate::geometry::SpaceCurve;

        // Piecewise quadratic NURBS over [0, 1] with an off-center knot inside the first 1/64
        // legacy bracket (at u = 0.004) and a dip crossing z = 0 around u = 0.009.
        let knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 0., 0.004, 0.014, 1., 1., 1.], 2, false)
                .expect("valid knots");
        let pts = vec![
            Point3::new(0., 0., 0.02),
            Point3::new(0.002, 0., 0.01),
            Point3::new(0.009, 0., -0.02),
            Point3::new(0.5, 0., 0.5),
            Point3::new(1., 0., 1.),
        ];
        let nurbs = crate::nurbs::Spline::new(knots, pts, None).expect("valid nurbs");
        let curve = SpaceCurve::free(
            Curve::Nurbs(NurbsCurve::new(nurbs).expect("nurbs curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let meetings = curve_surface(&curve, (0., 1.), &plane, 1e-7);
        assert_eq!(meetings.len(), 2, "{meetings:?}");
    }

    #[test]
    fn locally_transverse_leaf_near_cylinder_axis_is_not_certified_monotone() {
        use crate::geometry::Cylinder;
        use crate::geometry::Line;
        use crate::geometry::Placed;
        use crate::geometry::SpaceCurve;

        let cyl = Placed::new(
            Surface::Cylinder(Cylinder::new(1.).expect("positive radius")),
            golf_spaces::Rigid::IDENTITY,
        );
        let (line, iso) = Line::between(&Point3::new(-2., 0., 0.), &Point3::new(2., 0., 0.))
            .expect("distinct ends");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("rigid"),
        );
        let borrowed = curve.borrowed();
        let ranged = Ranged::new(&borrowed, (0., line.length()));
        let leaf = ranged.leaves()[0];
        let p0 = curve.point(Umm(leaf.domain.0));
        let p1 = curve.point(Umm(leaf.domain.1));
        let (_, uv0) = side(cyl.borrowed(), &p0, None).expect("projects");
        let (_, uv1) = side(cyl.borrowed(), &p1, None).expect("projects");
        assert!(!interval_certified_monotone(
            &leaf,
            &p0,
            uv0,
            &p1,
            uv1,
            cyl.borrowed()
        ));
        let meetings = curve_surface(&curve, (0., line.length()), &cyl, 1e-7);
        assert_eq!(meetings.len(), 2, "{meetings:?}");
    }

    #[test]
    fn broad_cone_pair_is_not_certified_monotone() {
        use core::f64::consts::PI;

        use crate::geometry::Circle;
        use crate::geometry::Placed;
        use crate::geometry::Plane;
        use crate::geometry::SpaceCurve;

        let circle = Circle::new(1., PI).expect("semicircle");
        let curve = SpaceCurve::free(
            Curve::Circle(circle),
            golf_spaces::Rigid::new(golf_spaces::Isometry3::from_parts(
                Point3::new(0., 0., -0.5),
                golf_spaces::Rotation3::from_rotation_x(FRAC_PI_2),
            ))
            .expect("rigid"),
        );
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let leaf = ChordLeaf {
            domain: (0., PI),
            ends: [curve.point(Umm(0.)), curve.point(Umm(PI))],
            bounds: crate::geometry::ChordBounds {
                sag: 1.,
                heading: Vector3::Z,
                spread: FRAC_PI_2,
            },
        };
        let (_, uv0) = side(plane.borrowed(), &leaf.ends[0], None).expect("projects");
        let (_, uv1) = side(plane.borrowed(), &leaf.ends[1], None).expect("projects");
        assert!(!interval_certified_monotone(
            &leaf,
            &leaf.ends[0],
            uv0,
            &leaf.ends[1],
            uv1,
            plane.borrowed()
        ));
        let meetings = curve_surface(&curve, (0., PI), &plane, 1e-7);
        assert_eq!(meetings.len(), 2, "{meetings:?}");
    }

    #[test]
    fn line_across_a_torus_finds_four_crossings() {
        use crate::geometry::Line;
        use crate::geometry::Placed;
        use crate::geometry::SpaceCurve;
        use crate::geometry::Torus;

        let torus = Placed::new(
            Surface::Torus(Torus::new(3., 1.).expect("valid torus")),
            golf_spaces::Rigid::IDENTITY,
        );
        let (line, iso) = Line::between(&Point3::new(-5., 0., 0.), &Point3::new(5., 0., 0.))
            .expect("distinct ends");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("rigid"),
        );
        const CROSSING_ROUNDING: f64 = 1e-6;
        let meetings = curve_surface(&curve, (0., line.length()), &torus, 1e-7);
        assert_eq!(meetings.len(), 4, "{meetings:?}");
        for (m, expected_x) in meetings.iter().zip([-4., -2., 2., 4.]) {
            let point = m.as_point().expect("a crossing at a point").point;
            assert!((point.x - expected_x).abs() <= CROSSING_ROUNDING, "{m:?}");
        }
    }

    #[test]
    fn nurbs_with_narrow_bump_between_legacy_steps_is_found_by_surface_cuts_and_never_certified() {
        use crate::geometry::Line;
        use crate::geometry::Placed;
        use crate::geometry::SpaceCurve;

        // Flat NURBS sheet at z = 0 except a narrow ridge to z = 0.02 on u in [0.004, 0.006]
        // (strictly between the legacy 1/64 grid samples at 0.0 and 0.015625).
        let knots_u =
            crate::nurbs::KnotVector::new(vec![0., 0., 0.004, 0.005, 0.006, 1., 1.], 1, false)
                .expect("u knots");
        let knots_v = crate::nurbs::KnotVector::bezier(1).expect("v knots");
        let xs = [(0., 0.), (0.004, 0.), (0.005, 0.02), (0.006, 0.), (1., 0.)];
        let mut pts = Vec::new();
        for &(x, z) in &xs {
            pts.push(Point3::new(x, 0., z));
            pts.push(Point3::new(x, 1., z));
        }
        let nurbs_surf =
            crate::nurbs::SplineSurface::new(knots_u, knots_v, pts, None).expect("ridged nurbs");
        let surface = Placed::new(
            Surface::Nurbs(crate::geometry::NurbsSurface::new(nurbs_surf)),
            golf_spaces::Rigid::IDENTITY,
        );
        let (line, iso) = Line::between(&Point3::new(0., 0.5, 0.005), &Point3::new(1., 0.5, 0.005))
            .expect("long line");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("rigid"),
        );
        // General NURBS surfaces must never certify monotone.
        let borrowed = curve.borrowed();
        let ranged = Ranged::new(&borrowed, (0., 1.));
        let leaf = ranged.leaves()[0];
        let (_, uv0) = side(surface.borrowed(), &leaf.ends[0], None).expect("projects");
        let (_, uv1) = side(surface.borrowed(), &leaf.ends[1], None).expect("projects");
        assert!(!interval_certified_monotone(
            &leaf,
            &leaf.ends[0],
            uv0,
            &leaf.ends[1],
            uv1,
            surface.borrowed()
        ));
        let meetings = curve_surface(&curve, (0., 1.), &surface, 1e-6);
        assert_eq!(
            meetings.len(),
            2,
            "expected both narrow-ridge crossings: {meetings:?}"
        );

        // Two-scale dimensional check on `surface_derived_runs`:
        // 1. Short 0.01 mm chord with legacy_step = 1e-4 mm, box width 2e-5 mm, and tol = 1e-6 mm:
        //    correct padded width is 2.2e-5 mm < 1e-4 mm (emits run spanning ~2.2e-5 mm); the old
        //    dimensionally broken formula overpadded tol by 1/|d| = 100x to 2.2e-4 mm >= 1e-4 mm
        //    and dropped the run entirely.
        const SHORT_CHORD: f64 = 0.01;
        const SHORT_TOL: f64 = 1e-6;
        const SHORT_STEP: f64 = 1e-4;
        const WIDTH_ROUNDING: f64 = 1e-11;
        let short_knots_u =
            crate::nurbs::KnotVector::new(vec![0., 0., 0.004, 0.00402, 0.00404, 1., 1.], 1, false)
                .expect("short u knots");
        let short_knots_v = crate::nurbs::KnotVector::bezier(1).expect("short v knots");
        let mut short_pts = Vec::new();
        for &(x, z) in &[
            (0., 0.),
            (0.004, 0.),
            (0.00402, 0.0002),
            (0.00404, 0.),
            (0.01, 0.),
        ] {
            short_pts.push(Point3::new(x, 0., z));
            short_pts.push(Point3::new(x, 0.01, z));
        }
        let short_surf = Placed::new(
            Surface::Nurbs(crate::geometry::NurbsSurface::new(
                crate::nurbs::SplineSurface::new(short_knots_u, short_knots_v, short_pts, None)
                    .expect("short nurbs"),
            )),
            golf_spaces::Rigid::IDENTITY,
        );
        let (short_line, short_iso) = Line::between(
            &Point3::new(0., 0.005, 0.0001),
            &Point3::new(SHORT_CHORD, 0.005, 0.0001),
        )
        .expect("short line");
        let short_curve = SpaceCurve::free(
            Curve::Line(short_line),
            golf_spaces::Rigid::new(short_iso).expect("rigid"),
        );
        let short_borrowed = short_curve.borrowed();
        let short_ranged = Ranged::new(&short_borrowed, (0., SHORT_CHORD));
        let short_runs = surface_derived_runs(
            short_ranged.leaves(),
            short_surf.borrowed(),
            None,
            SHORT_STEP,
            SHORT_TOL,
        );
        assert_eq!(short_runs.len(), 1, "expected 1 merged run: {short_runs:?}");
        let short_lo = short_runs[0][0];
        let short_hi = *short_runs[0].last().expect("non-empty run");
        // Two adjacent 2e-5 mm spans [0.004, 0.00402] and [0.00402, 0.00404], each padded by 1e-6.
        assert!(
            (short_lo - (0.004 - SHORT_TOL)).abs() <= WIDTH_ROUNDING
                && (short_hi - (0.00404 + SHORT_TOL)).abs() <= WIDTH_ROUNDING,
            "expected [0.003999, 0.004041], got [{short_lo}, {short_hi}]"
        );

        // 2. Long 100 mm chord with tol = 0.01 mm: the old formula underpadded tol by 100x
        //    (1e-4 mm instead of 0.01 mm). Verify exact +-tol bracket expansion.
        const LONG_CHORD: f64 = 100.;
        const LONG_TOL: f64 = 0.01;
        let long_knots_u =
            crate::nurbs::KnotVector::new(vec![0., 0., 0.004, 0.005, 0.006, 1., 1.], 1, false)
                .expect("long u knots");
        let long_knots_v = crate::nurbs::KnotVector::bezier(1).expect("long v knots");
        let mut long_pts = Vec::new();
        for &(x, z) in &xs {
            long_pts.push(Point3::new(x * LONG_CHORD, 0., z * LONG_CHORD));
            long_pts.push(Point3::new(x * LONG_CHORD, LONG_CHORD, z * LONG_CHORD));
        }
        let long_surf = Placed::new(
            Surface::Nurbs(crate::geometry::NurbsSurface::new(
                crate::nurbs::SplineSurface::new(long_knots_u, long_knots_v, long_pts, None)
                    .expect("long nurbs"),
            )),
            golf_spaces::Rigid::IDENTITY,
        );
        let (long_line, long_iso) = Line::between(
            &Point3::new(0., 0.5 * LONG_CHORD, 0.005 * LONG_CHORD),
            &Point3::new(LONG_CHORD, 0.5 * LONG_CHORD, 0.005 * LONG_CHORD),
        )
        .expect("long line");
        let long_curve = SpaceCurve::free(
            Curve::Line(long_line),
            golf_spaces::Rigid::new(long_iso).expect("rigid"),
        );
        let long_borrowed = long_curve.borrowed();
        let long_ranged = Ranged::new(&long_borrowed, (0., LONG_CHORD));
        let long_runs = surface_derived_runs(
            long_ranged.leaves(),
            long_surf.borrowed(),
            None,
            LONG_CHORD / SAMPLES as f64,
            LONG_TOL,
        );
        assert_eq!(long_runs.len(), 1, "expected 1 merged run: {long_runs:?}");
        let long_lo = long_runs[0][0];
        let long_hi = *long_runs[0].last().expect("non-empty run");
        assert!(
            (long_lo - (0.4 - LONG_TOL)).abs() <= WIDTH_ROUNDING
                && (long_hi - (0.6 + LONG_TOL)).abs() <= WIDTH_ROUNDING,
            "expected [0.39, 0.61], got [{long_lo}, {long_hi}]"
        );
    }

    #[test]
    fn monotone_certificate_holds_on_both_sides_of_cone_bound_and_far_from_origin() {
        use crate::geometry::Line;
        use crate::geometry::Placed;
        use crate::geometry::Plane;
        use crate::geometry::SpaceCurve;

        let shift = golf_spaces::Isometry3::translation(1e6, -1e6, 1e6);
        let plane = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(shift).expect("rigid"),
        );
        let make_line = |dz: f64| {
            let (l, iso) = Line::between(
                &(shift * Point3::new(0., 0., -dz)),
                &(shift * Point3::new(1., 0., dz)),
            )
            .expect("line");
            SpaceCurve::free(Curve::Line(l), golf_spaces::Rigid::new(iso).expect("rigid"))
        };
        let crossing = make_line(0.1);
        let b_cross = crossing.borrowed();
        let l_cross = Ranged::new(&b_cross, (0., b_cross.span())).leaves()[0];
        let (_, uv0) = side(plane.borrowed(), &l_cross.ends[0], None).expect("projects");
        let (_, uv1) = side(plane.borrowed(), &l_cross.ends[1], None).expect("projects");
        assert!(interval_certified_monotone(
            &l_cross,
            &l_cross.ends[0],
            uv0,
            &l_cross.ends[1],
            uv1,
            plane.borrowed()
        ));
        let parallel = make_line(0.);
        let b_par = parallel.borrowed();
        let l_par = Ranged::new(&b_par, (0., b_par.span())).leaves()[0];
        let (_, puv0) = side(plane.borrowed(), &l_par.ends[0], None).expect("projects");
        let (_, puv1) = side(plane.borrowed(), &l_par.ends[1], None).expect("projects");
        assert!(!interval_certified_monotone(
            &l_par,
            &l_par.ends[0],
            puv0,
            &l_par.ends[1],
            puv1,
            plane.borrowed()
        ));
    }

    #[test]
    fn root_on_curve_leaf_boundary_is_not_dropped_by_section_seeds_near() {
        use crate::geometry::CoedgeKind;
        use crate::geometry::Domain;
        use crate::geometry::DomainCoedge;
        use crate::geometry::DomainCovertex;
        use crate::geometry::DomainLoop;
        use crate::geometry::EdgeId;
        use crate::geometry::FaceGeometry;
        use crate::geometry::Line;
        use crate::geometry::LoopKind;
        use crate::geometry::NurbsCurve;
        use crate::geometry::Pcurve;
        use crate::geometry::Placed;
        use crate::geometry::Plane;
        use crate::geometry::SpaceCurve;

        // Piecewise linear NURBS from z=-1 to z=+1 with a knot right at u=0.5 (z=0) where it
        // crosses the planar face.
        let knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 0.5, 1., 1.], 1, false).expect("knots");
        let pts = vec![
            Point3::new(0.5, 0.5, -1.),
            Point3::new(0.5, 0.5, 0.),
            Point3::new(0.5, 0.5, 1.),
        ];
        let nurbs = crate::nurbs::Spline::new(knots, pts, None).expect("nurbs");
        let curve = SpaceCurve::free(
            Curve::Nurbs(NurbsCurve::new(nurbs).expect("nurbs curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let corners = [
            golf_spaces::Point2::new(0., 0.),
            golf_spaces::Point2::new(1., 0.),
            golf_spaces::Point2::new(1., 1.),
            golf_spaces::Point2::new(0., 1.),
        ];
        let coedges = (0..4)
            .map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                let (line, iso) = Line::between(&a, &b).expect("distinct");
                DomainCoedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(i as u64),
                        reversed: false,
                        range: None,
                    },
                    pcurve: Pcurve::new(
                        Curve::Line(line),
                        golf_spaces::Rigid::new(iso).expect("rigid"),
                    ),
                    start: DomainCovertex {
                        uv: a,
                        vertex: None,
                    },
                }
            })
            .collect();
        let domain = Domain::new(vec![DomainLoop {
            kind: LoopKind::Outer,
            coedges,
        }]);
        let face = FaceGeometry {
            trim_precision: None,
            surface: plane.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        const ROOT_ROUNDING: f64 = 1e-6;
        let parts = face.leaf_parts().expect("plane has leaves");
        let near_meetings = curve_surface_near(&curve, (0., 1.), &plane, &parts, 1e-6);
        assert_eq!(near_meetings.len(), 1, "{near_meetings:?}");
        assert!((near_meetings[0].t - 0.5).abs() <= ROOT_ROUNDING);
        let seed_meetings = section_seeds_near(&curve, (0., 1.), &plane, &parts, 1e-6);
        let events = super::section_events_near(&curve, (0., 1.), &plane, &parts, 1e-6);
        assert_eq!(super::points_only(events), seed_meetings);
        assert_eq!(seed_meetings.len(), 1, "{seed_meetings:?}");
        assert!((seed_meetings[0].t - 0.5).abs() <= ROOT_ROUNDING);
    }
}
