/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where a curve crosses a surface.

use std::collections::HashMap;

use golf_spaces::Point3;
use golf_spaces::rounding;

use crate::geometry::FaceGeometry;
use crate::geometry::SpaceCurve;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::meet::Ranged;

/// Samples along the range a crossing is looked for between on uncertified intervals.
const SAMPLES: usize = 256;

/// The signed distance from the surface along its normal at the nearest point, the distance to
/// that point, and the surface parameter there.
fn side_with_uv(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    p: &Point3,
    hint: Option<UVmm>,
) -> Option<(f64, f64, UVmm)> {
    let local = surface.isometry.inverse_transform_point(*p);
    let uv = match hint {
        Some(h) => surface.geometry.refine_from(&local, h, 0.),
        None => surface.geometry.project(&local, None),
    }
    .ok()?;
    let n =
        crate::intersect::march::unit_normal(surface.geometry, surface.geometry.derivatives(uv))?;
    let off = local - surface.geometry.point(uv);
    Some((off.dot(n), off.length(), uv))
}

/// The signed distance from the surface along its normal at the nearest point, and the distance
/// to that point.
fn side(surface: crate::geometry::PlacedOwnerRef<'_, Surface>, p: &Point3) -> Option<(f64, f64)> {
    side_with_uv(surface, p, None).map(|(s, d, _)| (s, d))
}

/// Most halvings of one step between samples.
const HALVINGS: usize = 16;
/// Bisections refining where the curve crosses the surface.
const BISECTIONS: usize = 64;
/// Parameter separation, as a share of the range, within which two crossings merge as one.
const PARAM_MERGE_SHARE: f64 = 1e-9;

/// Which side of the surface a signed distance is on, by more than `tolerance`; zero within it.
fn class(s: f64, tolerance: f64) -> i8 {
    match s {
        s if s > tolerance => 1,
        s if s < -tolerance => -1,
        _ => 0,
    }
}

/// Refines a crossing between `lo` (on the side of `s`) and `hi`, stopping early on bracket
/// collapse.
fn bisect_crossing(
    curve: &SpaceCurve,
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    (mut lo, mut hi): (f64, f64),
    s: f64,
    mut hint: Option<UVmm>,
) -> f64 {
    for _ in 0..BISECTIONS {
        let mid = (lo + hi) / 2.;
        if mid == lo || mid == hi {
            break;
        }
        let Some((at, _, uv)) = side_with_uv(surface, &curve.point(Umm(mid)), hint) else {
            break;
        };
        if hint.is_some() {
            hint = Some(uv);
        }
        match at.signum() == s.signum() {
            true => lo = mid,
            false => hi = mid,
        }
    }
    (lo + hi) / 2.
}

/// Extracts crossings from an ordered sample sequence `(t, signed_distance)` using the exact
/// `curve_face` stretch/touch contract.
fn extract_crossings(
    curve: &SpaceCurve,
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    samples: &[(f64, Option<f64>)],
    tolerance: f64,
    use_hint: Option<&HashMap<u64, UVmm>>,
    include_range_ends: bool,
) -> Vec<f64> {
    let mut found = Vec::new();
    let mut k = 0;
    while k < samples.len() {
        let (t, Some(s)) = samples[k] else {
            k += 1;
            continue;
        };
        let c = class(s, tolerance);
        if c != 0 {
            if let Some(&(next, Some(n))) = samples.get(k + 1)
                && class(n, tolerance) == -c
            {
                let hint = use_hint.and_then(|h| h.get(&t.to_bits()).copied());
                found.push(bisect_crossing(curve, surface, (t, next), s, hint));
            }
            k += 1;
            continue;
        }
        // A stretch within the tolerance, between the samples either side of it.
        let first = k;
        while samples
            .get(k + 1)
            .is_some_and(|&(_, s)| s.is_some_and(|s| class(s, tolerance) == 0))
        {
            k += 1;
        }
        let before = first.checked_sub(1).map(|j| samples[j]);
        let after = samples.get(k + 1).copied();
        if include_range_ends && before.is_none() {
            found.push(t);
        }
        if include_range_ends && after.is_none() {
            found.push(samples[k].0);
        }
        if let (Some((t0, Some(s0))), Some((t1, Some(s1)))) = (before, after)
            && class(s0, tolerance) != class(s1, tolerance)
        {
            let hint = use_hint.and_then(|h| h.get(&t0.to_bits()).copied());
            found.push(bisect_crossing(curve, surface, (t0, t1), s0, hint));
        }
        k += 1;
    }
    found
}

fn refine_legacy_anchors(
    curve: &SpaceCurve,
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    anchors: &[(f64, Point3, Option<f64>)],
    tolerance: f64,
    include_range_ends: bool,
) -> Vec<f64> {
    let sample = |t: f64| {
        let p = curve.point(Umm(t));
        (t, p, side(surface, &p).map(|(s, _)| s))
    };
    let mut steps = Vec::new();
    let mut stack = anchors
        .windows(2)
        .rev()
        .map(|w| (w[0], w[1], 0usize))
        .collect::<Vec<_>>();
    while let Some((a, b, depth)) = stack.pop() {
        let close = match (a.2, b.2) {
            (Some(s0), Some(s1)) => {
                s0.signum() == s1.signum() && s0.abs().min(s1.abs()) < (b.1 - a.1).length()
            }
            _ => false,
        };
        if close && depth < HALVINGS {
            let m = sample((a.0 + b.0) / 2.);
            stack.push((m, b, depth + 1));
            stack.push((a, m, depth + 1));
            continue;
        }
        steps.push((a, b));
    }
    let samples = steps
        .first()
        .map(|(a, _)| (a.0, a.2))
        .into_iter()
        .chain(steps.iter().map(|(_, b)| (b.0, b.2)))
        .collect::<Vec<_>>();
    extract_crossings(
        curve,
        surface,
        &samples,
        tolerance,
        None,
        include_range_ends,
    )
}

/// The parameters in `range`, increasing, where `curve` passes from further than `tolerance` on one
/// side of the face's surface to further than it on the other, at points within `tolerance` of the
/// surface and on the face. A stretch within the tolerance that the curve leaves on the side it
/// came from is a touch, not a crossing; one at an end of the range is a crossing there.
pub fn curve_face(
    curve: &SpaceCurve,
    range: (Umm, Umm),
    face: FaceGeometry<'_>,
    tolerance: f64,
) -> Vec<f64> {
    let surface = face.surface;
    let (from, to) = (range.0.0.min(range.1.0), range.0.0.max(range.1.0));
    if from == to {
        let p = curve.point(Umm(from));
        return if side(surface, &p).is_some_and(|(_, off)| off <= tolerance)
            && face.contains(&p, tolerance)
        {
            vec![from]
        } else {
            Vec::new()
        };
    }

    let borrowed = curve.borrowed();
    let ranged = Ranged::new(&borrowed, (from, to));
    let leaves = ranged.leaves();
    let face_box = face.bounds();
    let has_face_box = face_box.min.x <= face_box.max.x
        && face_box.min.y <= face_box.max.y
        && face_box.min.z <= face_box.max.z;

    let mut found = Vec::new();
    let mut certified = false;
    let same = PARAM_MERGE_SHARE * (to - from).abs();
    if let Some(proven_leaves) = ranged.proven_leaves()
        && crate::intersect::crossing::supports_monotone_certificate(surface.geometry)
    {
        let mut keep = vec![false; proven_leaves.len()];
        for (idx, leaf) in proven_leaves.iter().enumerate() {
            if !has_face_box || leaf.aabb().overlaps(&face_box.grown(tolerance)) {
                keep[idx] = true;
                if let Some(prev) = idx.checked_sub(1) {
                    keep[prev] = true;
                }
                if idx + 1 < proven_leaves.len() {
                    keep[idx + 1] = true;
                }
            }
        }
        let active: Vec<_> = proven_leaves
            .iter()
            .zip(keep)
            .filter_map(|(&leaf, kept)| kept.then_some(leaf))
            .collect();
        if active.is_empty() {
            certified = true;
        } else {
            let mut uv_cache: HashMap<u64, UVmm> = HashMap::new();
            let mut side_cache: HashMap<u64, Option<f64>> = HashMap::new();
            let mut all_ok = true;
            for leaf in &active {
                for &t in &[leaf.domain.0, leaf.domain.1] {
                    let key = t.to_bits();
                    if let std::collections::hash_map::Entry::Vacant(e) = side_cache.entry(key) {
                        let p = curve.point(Umm(t));
                        match side_with_uv(surface, &p, None) {
                            Some((s, _, uv)) => {
                                uv_cache.insert(key, uv);
                                e.insert(Some(s));
                            }
                            None => {
                                e.insert(None);
                            }
                        }
                    }
                }
                let p0 = curve.point(Umm(leaf.domain.0));
                let p1 = curve.point(Umm(leaf.domain.1));
                let (Some(&uv0), Some(&uv1)) = (
                    uv_cache.get(&leaf.domain.0.to_bits()),
                    uv_cache.get(&leaf.domain.1.to_bits()),
                ) else {
                    all_ok = false;
                    break;
                };
                if !crate::intersect::crossing::interval_certified_monotone(
                    leaf, &p0, uv0, &p1, uv1, surface,
                ) {
                    all_ok = false;
                    break;
                }
            }
            if all_ok {
                certified = true;
                let slack = rounding::of(rounding::range_size(from, to));
                let mut runs: Vec<Vec<(f64, Option<f64>)>> = Vec::new();
                for leaf in &active {
                    let (a, b) = leaf.domain;
                    let sa = side_cache.get(&a.to_bits()).copied().flatten();
                    let sb = side_cache.get(&b.to_bits()).copied().flatten();
                    match runs.last_mut() {
                        Some(run)
                            if run
                                .last()
                                .is_some_and(|&(prev, _)| (a - prev).abs() <= slack) =>
                        {
                            if b > run.last().map_or(a, |&(t, _)| t) {
                                run.push((b, sb));
                            }
                        }
                        _ => runs.push(vec![(a, sa), (b, sb)]),
                    }
                }
                for run in runs {
                    let run_lo = run[0].0;
                    let run_hi = run.last().map_or(run_lo, |&(t, _)| t);
                    for t in
                        extract_crossings(curve, surface, &run, tolerance, Some(&uv_cache), true)
                    {
                        let inner_end =
                            |end: f64, at: f64| (t - end).abs() <= same && (end - at).abs() > same;
                        if !(inner_end(run_lo, from) || inner_end(run_hi, to)) {
                            found.push(t);
                        }
                    }
                }
            }
        }
    }

    if !certified {
        let coarse: Vec<(f64, Point3, Option<f64>)> = (0..=SAMPLES)
            .map(|k| {
                let t = if k == SAMPLES {
                    to
                } else {
                    from + (to - from) * k as f64 / SAMPLES as f64
                };
                let p = curve.point(Umm(t));
                (t, p, side(surface, &p).map(|(s, _)| s))
            })
            .collect();
        found.extend(refine_legacy_anchors(
            curve, surface, &coarse, tolerance, true,
        ));

        let legacy_step = (to - from) / SAMPLES as f64;
        let slack = rounding::of(rounding::range_size(from, to));
        let active_leaves: Vec<_> = leaves
            .iter()
            .copied()
            .filter(|leaf| {
                leaf.domain.1 > leaf.domain.0
                    && (!has_face_box || leaf.aabb().overlaps(&face_box.grown(tolerance)))
            })
            .collect();
        let mut leaf_cache: HashMap<u64, (f64, Point3, Option<f64>)> = HashMap::new();
        let mut eval_anchor = |t: f64| -> (f64, Point3, Option<f64>) {
            *leaf_cache.entry(t.to_bits()).or_insert_with(|| {
                let p = curve.point(Umm(t));
                (t, p, side(surface, &p).map(|(s, _)| s))
            })
        };
        let mut runs: Vec<Vec<(f64, Point3, Option<f64>)>> = Vec::new();
        if active_leaves
            .iter()
            .any(|l| l.domain.1 - l.domain.0 < legacy_step)
        {
            let mut mark = vec![false; active_leaves.len()];
            for (idx, leaf) in active_leaves.iter().enumerate() {
                if leaf.domain.1 - leaf.domain.0 >= legacy_step {
                    continue;
                }
                let sa = eval_anchor(leaf.domain.0);
                let sb = eval_anchor(leaf.domain.1);
                let interesting = match (sa.2, sb.2) {
                    (Some(s0), Some(s1)) => {
                        class(s0, tolerance) != class(s1, tolerance)
                            || class(s0, tolerance) == 0
                            || class(s1, tolerance) == 0
                            || s0.abs().min(s1.abs()) < (sb.1 - sa.1).length() + leaf.bounds.sag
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
                if !kept {
                    continue;
                }
                let (a, b) = leaf.domain;
                let sa = eval_anchor(a);
                let sb = eval_anchor(b);
                match runs.last_mut() {
                    Some(run)
                        if run
                            .last()
                            .is_some_and(|&(prev, _, _)| (a - prev).abs() <= slack) =>
                    {
                        if b > run.last().map_or(a, |&(t, _, _)| t) {
                            run.push(sb);
                        }
                    }
                    _ => runs.push(vec![sa, sb]),
                }
            }
        }
        let surface_parts = face.leaf_parts();
        for knots in crate::intersect::crossing::surface_derived_runs(
            &active_leaves,
            surface,
            surface_parts.as_deref(),
            legacy_step,
            tolerance,
        ) {
            runs.push(knots.into_iter().map(&mut eval_anchor).collect());
        }
        for run in runs {
            let run_lo = run[0].0;
            let run_hi = run.last().map_or(run_lo, |&(t, _, _)| t);
            for t in refine_legacy_anchors(curve, surface, &run, tolerance, false) {
                let inner_end =
                    |end: f64, at: f64| (t - end).abs() <= same && (end - at).abs() > same;
                if !(inner_end(run_lo, from) || inner_end(run_hi, to)) {
                    found.push(t);
                }
            }
        }
    }

    found.push(from);
    found.push(to);
    let mut valid: Vec<(f64, Point3)> = found
        .into_iter()
        .filter_map(|t| {
            let p = curve.point(Umm(t));
            (side(surface, &p).is_some_and(|(_, off)| off <= tolerance)
                && face.contains(&p, tolerance))
            .then_some((t, p))
        })
        .collect();
    valid.sort_by(|a, b| a.0.total_cmp(&b.0));
    valid.dedup_by(|a, b| (a.0 - b.0).abs() <= same && a.1.distance(b.1) <= tolerance);
    valid.into_iter().map(|(t, _)| t).collect()
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;

    use super::*;
    use crate::geometry::CoedgeKind;
    use crate::geometry::Curve;
    use crate::geometry::Domain;
    use crate::geometry::DomainCoedge;
    use crate::geometry::DomainCovertex;
    use crate::geometry::DomainLoop;
    use crate::geometry::EdgeId;
    use crate::geometry::Line;
    use crate::geometry::LoopKind;
    use crate::geometry::NurbsCurve;
    use crate::geometry::Pcurve;
    use crate::geometry::Placed;
    use crate::geometry::Plane;

    fn rect_domain(lo: Point2, hi: Point2) -> Domain {
        let corners = [
            Point2::new(lo.x, lo.y),
            Point2::new(hi.x, lo.y),
            Point2::new(hi.x, hi.y),
            Point2::new(lo.x, hi.y),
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
        Domain::new(vec![DomainLoop {
            kind: LoopKind::Outer,
            coedges,
        }])
    }

    fn plane_face<'a>(plane: &'a Placed<Surface>, domain: &'a Domain) -> FaceGeometry<'a> {
        FaceGeometry {
            surface: plane.borrowed(),
            domain: domain.into(),
            bounds: None,
            leaves: None,
            parts: None,
        }
    }

    #[test]
    fn in_band_line_on_plane_returns_range_endpoints() {
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = rect_domain(Point2::new(0., 0.), Point2::new(1., 1.));
        let (line, iso) = Line::between(&Point3::new(0.1, 0.5, 1e-8), &Point3::new(0.9, 0.5, 1e-8))
            .expect("distinct");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("rigid"),
        );
        let found = curve_face(
            &curve,
            (Umm(0.), Umm(line.length())),
            plane_face(&plane, &domain),
            1e-6,
        );
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].abs() <= 1e-12);
        assert!((found[1] - line.length()).abs() <= 1e-12);
    }

    #[test]
    fn shallow_dip_returning_to_same_side_is_not_a_crossing() {
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = rect_domain(Point2::new(0., 0.), Point2::new(1., 1.));
        // Quadratic Bezier dipping to z = 0.0 at midpoint (inside tolerance = 1e-4) and returning to +0.1.
        let knots = crate::nurbs::KnotVector::bezier(2).expect("quadratic");
        let pts = vec![
            Point3::new(0.1, 0.5, 0.1),
            Point3::new(0.5, 0.5, -0.1),
            Point3::new(0.9, 0.5, 0.1),
        ];
        let nurbs = crate::nurbs::NurbsCurve::new(knots, pts, None).expect("nurbs");
        let curve = SpaceCurve::free(
            Curve::Nurbs(NurbsCurve::new(nurbs).expect("nurbs curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let found = curve_face(
            &curve,
            (Umm(0.), Umm(1.)),
            plane_face(&plane, &domain),
            1e-4,
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn two_roots_found_by_slope_free_refinement_on_wavy_surface() {
        // Wavy quadratic NURBS patch dipping from z=+0.002 to z=-0.002 inside a short interval.
        let knots_u = crate::nurbs::KnotVector::bezier(2).expect("quadratic");
        let knots_v = crate::nurbs::KnotVector::bezier(1).expect("linear");
        let surf_pts = vec![
            Point3::new(0., 0., 0.1),
            Point3::new(0., 1., 0.1),
            Point3::new(0.5, 0., -0.3),
            Point3::new(0.5, 1., -0.3),
            Point3::new(1., 0., 0.1),
            Point3::new(1., 1., 0.1),
        ];
        let nurbs =
            crate::nurbs::NurbsSurface::new(knots_u, knots_v, surf_pts, None).expect("surf");
        let surface = Placed::new(
            Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(nurbs))),
            golf_spaces::Rigid::IDENTITY,
        );
        let domain = rect_domain(Point2::new(0., 0.), Point2::new(1., 1.));
        // Curve with a wiggle near u=0.5 where endpoint slopes at a coarse bracket point away
        // from the surface, relying on slope-free refinement.
        let (line, iso) = Line::between(&Point3::new(0.05, 0.5, 0.), &Point3::new(0.95, 0.5, 0.))
            .expect("distinct");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("rigid"),
        );
        let found = curve_face(
            &curve,
            (Umm(0.), Umm(line.length())),
            plane_face(&surface, &domain),
            1e-6,
        );
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn off_center_leaf_cut_inside_legacy_bracket_still_finds_crossings() {
        // Wavy NURBS face (uncertified) and a piecewise NURBS curve with an off-center knot at
        // u = 0.001 inside the first 1/256 legacy bracket dipping across the surface around u = 0.002.
        let knots_u = crate::nurbs::KnotVector::bezier(2).expect("quadratic");
        let knots_v = crate::nurbs::KnotVector::bezier(1).expect("linear");
        let surf_pts = vec![
            Point3::new(0., 0., 0.),
            Point3::new(0., 1., 0.),
            Point3::new(0.5, 0., 0.0001),
            Point3::new(0.5, 1., 0.0001),
            Point3::new(1., 0., 0.),
            Point3::new(1., 1., 0.),
        ];
        let surf_nurbs =
            crate::nurbs::NurbsSurface::new(knots_u, knots_v, surf_pts, None).expect("surf");
        let surface = Placed::new(
            Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(surf_nurbs))),
            golf_spaces::Rigid::IDENTITY,
        );
        let domain = rect_domain(Point2::new(0., 0.), Point2::new(1., 1.));
        let knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 0., 0.001, 0.0035, 1., 1., 1.], 2, false)
                .expect("knots");
        let pts = vec![
            Point3::new(0.1, 0.5, 0.005),
            Point3::new(0.11, 0.5, 0.002),
            Point3::new(0.12, 0.5, -0.005),
            Point3::new(0.5, 0.5, 0.2),
            Point3::new(0.9, 0.5, 0.5),
        ];
        let nurbs = crate::nurbs::NurbsCurve::new(knots, pts, None).expect("nurbs");
        let curve = SpaceCurve::free(
            Curve::Nurbs(NurbsCurve::new(nurbs).expect("nurbs curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let found = curve_face(
            &curve,
            (Umm(0.), Umm(1.)),
            plane_face(&surface, &domain),
            1e-6,
        );
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn genuine_range_endpoint_on_face_is_returned() {
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = rect_domain(Point2::new(0., 0.), Point2::new(1., 1.));
        let (line, iso) = Line::between(&Point3::new(0.5, 0.5, 0.), &Point3::new(0.5, 0.5, 1.))
            .expect("distinct");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("rigid"),
        );
        let found = curve_face(
            &curve,
            (Umm(0.), Umm(line.length())),
            plane_face(&plane, &domain),
            1e-6,
        );
        const ENDPOINT_ROUNDING: f64 = 1e-12;
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].abs() <= ENDPOINT_ROUNDING);
    }

    #[test]
    fn reversed_range_returns_crossings_in_increasing_order() {
        const ORDER_ROUNDING: f64 = 1e-9;
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = rect_domain(Point2::new(0., 0.), Point2::new(1., 1.));
        let knots = crate::nurbs::KnotVector::bezier(2).expect("quadratic");
        let pts = vec![
            Point3::new(0.1, 0.5, 0.5),
            Point3::new(0.5, 0.5, -1.5),
            Point3::new(0.9, 0.5, 0.5),
        ];
        let nurbs = crate::nurbs::NurbsCurve::new(knots, pts, None).expect("nurbs");
        let curve = SpaceCurve::free(
            Curve::Nurbs(NurbsCurve::new(nurbs).expect("nurbs curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let forward = curve_face(
            &curve,
            (Umm(0.), Umm(1.)),
            plane_face(&plane, &domain),
            1e-6,
        );
        let reversed = curve_face(
            &curve,
            (Umm(1.), Umm(0.)),
            plane_face(&plane, &domain),
            1e-6,
        );
        assert_eq!(forward.len(), 2, "{forward:?}");
        assert_eq!(reversed.len(), 2, "{reversed:?}");
        assert!(reversed[0] < reversed[1]);
        assert!((forward[0] - reversed[0]).abs() <= ORDER_ROUNDING);
        assert!((forward[1] - reversed[1]).abs() <= ORDER_ROUNDING);
    }

    #[test]
    fn straight_line_finds_narrow_nurbs_ridge_between_legacy_steps_and_cylinder_seam() {
        // 1. Long line against a NURBS face with a narrow ridge on u in [0.001, 0.003] (strictly
        // between 1/256 legacy samples at 0.0 and 0.00390625).
        let knots_u =
            crate::nurbs::KnotVector::new(vec![0., 0., 0.001, 0.002, 0.003, 1., 1.], 1, false)
                .expect("u knots");
        let knots_v = crate::nurbs::KnotVector::bezier(1).expect("v knots");
        let xs = [(0., 0.), (0.001, 0.), (0.002, 0.02), (0.003, 0.), (1., 0.)];
        let mut pts = Vec::new();
        for &(x, z) in &xs {
            pts.push(Point3::new(x, 0., z));
            pts.push(Point3::new(x, 1., z));
        }
        let nurbs_surf =
            crate::nurbs::NurbsSurface::new(knots_u, knots_v, pts, None).expect("ridged nurbs");
        let surface = Placed::new(
            Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(nurbs_surf))),
            golf_spaces::Rigid::IDENTITY,
        );
        let domain = rect_domain(Point2::new(0., 0.), Point2::new(1., 1.));
        let (line, iso) = Line::between(&Point3::new(0., 0.5, 0.005), &Point3::new(1., 0.5, 0.005))
            .expect("line");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("rigid"),
        );
        let found = curve_face(
            &curve,
            (Umm(0.), Umm(1.)),
            plane_face(&surface, &domain),
            1e-6,
        );
        assert_eq!(
            found.len(),
            2,
            "expected both narrow-ridge crossings: {found:?}"
        );

        // 2. Direct trimmed cylinder crossing right on its u = 0 / 2*PI seam.
        let cyl = crate::geometry::Cylinder::new(1.).expect("cylinder");
        let u_per = cyl.u_period();
        let cyl_surf = Placed::new(Surface::Cylinder(cyl), golf_spaces::Rigid::IDENTITY);
        let cyl_dom = rect_domain(Point2::new(-0.5, 0.), Point2::new(u_per - 0.5, 2.));
        let (seam_line, seam_iso) =
            Line::between(&Point3::new(0.2, 0., 1.), &Point3::new(1.8, 0., 1.)).expect("seam line");
        let seam_curve = SpaceCurve::free(
            Curve::Line(seam_line),
            golf_spaces::Rigid::new(seam_iso).expect("rigid"),
        );
        let seam_hits = curve_face(
            &seam_curve,
            (Umm(0.), Umm(seam_line.length())),
            plane_face(&cyl_surf, &cyl_dom),
            1e-6,
        );
        const SEAM_ROUNDING: f64 = 1e-6;
        assert_eq!(seam_hits.len(), 1, "{seam_hits:?}");
        assert!((seam_hits[0] - 0.8).abs() <= SEAM_ROUNDING, "{seam_hits:?}");
    }

    #[test]
    fn invalid_range_endpoint_near_crossing_does_not_suppress_crossing() {
        const NEAR_END_TOL: f64 = 1e-7;
        const NEAR_END_ROUNDING: f64 = 1e-12;
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let plane_dom = rect_domain(Point2::new(-1., -1.), Point2::new(1., 1.));
        let (near_line, near_iso) = Line::between(
            &Point3::new(0., 0., -2e-7),
            &Point3::new(0., 0., 1000. - 2e-7),
        )
        .expect("long normal line");
        let near_curve = SpaceCurve::free(
            Curve::Line(near_line),
            golf_spaces::Rigid::new(near_iso).expect("rigid"),
        );
        let near_hits = curve_face(
            &near_curve,
            (Umm(0.), Umm(1000.)),
            plane_face(&plane, &plane_dom),
            NEAR_END_TOL,
        );
        assert_eq!(near_hits.len(), 1, "{near_hits:?}");
        assert!(
            (near_hits[0] - 2e-7).abs() <= NEAR_END_ROUNDING,
            "expected crossing at 2e-7, got {near_hits:?}"
        );
    }

    #[test]
    fn crossing_inside_trim_hole_is_rejected() {
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let mut loops = rect_domain(Point2::new(0., 0.), Point2::new(1., 1.))
            .loops()
            .to_vec();
        let hole_corners = [
            Point2::new(0.4, 0.4),
            Point2::new(0.4, 0.6),
            Point2::new(0.6, 0.6),
            Point2::new(0.6, 0.4),
        ];
        let hole_coedges = (0..4)
            .map(|i| {
                let (a, b) = (hole_corners[i], hole_corners[(i + 1) % 4]);
                let (line, iso) = Line::between(&a, &b).expect("distinct");
                DomainCoedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(10 + i as u64),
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
        loops.push(DomainLoop {
            kind: LoopKind::Inner,
            coedges: hole_coedges,
        });
        let domain = Domain::new(loops);
        let (line, iso) = Line::between(&Point3::new(0.5, 0.5, -1.), &Point3::new(0.5, 0.5, 1.))
            .expect("distinct");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("rigid"),
        );
        let found = curve_face(
            &curve,
            (Umm(0.), Umm(line.length())),
            plane_face(&plane, &domain),
            1e-6,
        );
        assert!(found.is_empty(), "{found:?}");
    }
}
