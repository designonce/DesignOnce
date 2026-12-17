/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Shared surface parameter-box and speed helpers.

use golf_core::geometry::Domain;
use golf_core::geometry::PlacedOwnerRef;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_spaces::Point2;
use golf_spaces::rounding;

/// Points along each coedge of a face whose parameters give the box of its parameters, and steps
/// each way across that box at which its speeds are sampled.
const BOX_SAMPLES: usize = 8;

/// The axis-aligned parameter box `[lo, hi]` sampled along every coedge of `domain`, or `None`
/// when `domain` has no coedges.
pub(crate) fn parameter_box(domain: &Domain) -> Option<[Point2; 2]> {
    let mut lo = Point2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut any = false;
    for c in domain.loops().iter().flat_map(|l| &l.coedges) {
        let (from, to) = c.ends();
        for k in 0..=BOX_SAMPLES {
            let u = from.0 + (to.0 - from.0) * k as f64 / BOX_SAMPLES as f64;
            let p = c.pcurve.point(Umm(u)).0;
            lo = lo.min(p);
            hi = hi.max(p);
            any = true;
        }
    }
    any.then_some([lo, hi])
}

/// The slowest nonzero speed along `u` and `v` of `surface` over the parameter box `[lo, hi]`.
/// Speeds at or below rounding of the box midpoint's coordinate magnitude are skipped so poles do
/// not force zero. Returns `f64::INFINITY` for an axis whose speed is zero everywhere sampled.
pub(crate) fn slowest_speeds<'a>(
    surface: impl Into<PlacedOwnerRef<'a, Surface>>,
    lo: Point2,
    hi: Point2,
) -> [f64; 2] {
    let surface = surface.into();
    let middle = (lo + hi) / 2.;
    let size = rounding::size_of([surface.point(UVmm(middle))]);
    let zero = rounding::of(size);
    (0..=BOX_SAMPLES)
        .flat_map(|i| (0..=BOX_SAMPLES).map(move |j| (i, j)))
        .map(|(i, j)| {
            let at = |k: usize, axis: usize| {
                lo[axis] + (hi[axis] - lo[axis]) * k as f64 / BOX_SAMPLES as f64
            };
            let (_, speeds) = surface.point_and_derivatives(UVmm(Point2::new(at(i, 0), at(j, 1))));
            speeds.map(|d| d.length())
        })
        .fold([f64::INFINITY; 2], |least, speeds| {
            std::array::from_fn(|axis| match speeds[axis] > zero {
                true => least[axis].min(speeds[axis]),
                false => least[axis],
            })
        })
}
