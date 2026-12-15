/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A grid of cells over a surface defined over a rectangle of parameters, each a leaf: the bilinear
//! patch through its corners, with a bound on how far the surface strays from it.

use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::hierarchy::estimated_normals;
use crate::geometry::UVmm;
use crate::nurbs::LeafData;
use crate::nurbs::QuadBounds;
use crate::nurbs::QuadLeaf;
use crate::nurbs::SurfaceHierarchy;

/// How many times the largest change of a derivative across a cell its second derivative is taken
/// as, where the surface has no proven bound.
const ESTIMATE_MARGIN: f64 = 2.;

/// The most cells along each parameter [`grid`] gives.
const MOST_GRID_CELLS: usize = 1024;

/// How many cells each way, over `widths` of the parameters, keep a surface whose second
/// derivatives are bounded by `second` within `straying` of each cell's bilinear patch, half of it
/// along each parameter; at least one and at most [`MOST_GRID_CELLS`].
pub(super) fn grid(widths: [f64; 2], [uu, _, vv]: [f64; 3], straying: f64) -> [usize; 2] {
    [(widths[0], uu), (widths[1], vv)].map(|(width, second)| {
        // `second·h²/8` is at most half of `straying`.
        let step = (4. * straying / second).sqrt();
        match step.is_finite() && step > 0. {
            true => ((width / step).ceil() as usize).clamp(1, MOST_GRID_CELLS),
            false => 1,
        }
    })
}

/// A surface defined over a rectangle of parameters, cut into a grid of cells and searched from it.
pub(super) trait CellSurface {
    /// The lowest and highest parameters the surface is defined over.
    fn rectangle(&self) -> [UVmm; 2];
    /// Whether `u` goes round, so that a projection does not stop at its ends.
    fn closed_u(&self) -> bool;
    fn point(&self, uv: UVmm) -> Point3;
    fn derivatives(&self, uv: UVmm) -> [Vector3; 2];
    /// The point, its first derivatives, and `S_uu`, `S_uv` and `S_vv`.
    fn second_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2], [Vector3; 3]);
    /// Proven bounds on `|S_uu|`, `|S_uv|` and `|S_vv|` over the box from `lo` to `hi`, where it
    /// has them.
    fn proven_second_bounds(&self, lo: UVmm, hi: UVmm) -> Option<[f64; 3]>;
}

/// The hierarchy of [`grid_leaves`], proven where the surface's bounds on its second derivatives
/// are.
pub(super) fn grid_hierarchy(
    surface: &impl CellSurface,
    rectangle: [UVmm; 2],
    cells: [usize; 2],
) -> SurfaceHierarchy {
    SurfaceHierarchy::boxed(
        grid_leaves(surface, rectangle, cells),
        surface
            .proven_second_bounds(rectangle[0], rectangle[1])
            .is_some(),
        LeafData::None,
    )
}

/// The leaves of a grid of `cells` each way, at least one, over the rectangle from `lo` to `hi`:
/// each straying from its corners by `(M_uu·h_u² + M_vv·h_v²) / 8`, for the surface's proven bounds
/// on its second derivatives over the leaf where it has them, and otherwise an estimate from the
/// change of the derivatives along the leaf's sides. Its normals are estimated from its corners'.
fn grid_leaves(
    surface: &impl CellSurface,
    [lo, hi]: [UVmm; 2],
    cells: [usize; 2],
) -> Vec<QuadLeaf> {
    let [nu, nv] = cells.map(|n| n.max(1));
    let (du, dv) = ((hi.u() - lo.u()) / nu as f64, (hi.v() - lo.v()) / nv as f64);
    let at = |i: usize, j: usize| UVmm::new(lo.u() + du * i as f64, lo.v() + dv * j as f64);
    let nodes = (0..=nu)
        .flat_map(|i| (0..=nv).map(move |j| (i, j)))
        .map(|(i, j)| {
            let uv = at(i, j);
            (surface.point(uv), surface.derivatives(uv))
        })
        .collect::<Vec<_>>();
    let node = |i: usize, j: usize| &nodes[i * (nv + 1) + j];
    (0..nu)
        .flat_map(|i| (0..nv).map(move |j| (i, j)))
        .map(|(i, j)| {
            let corners = [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)].map(|(a, b)| node(a, b));
            // An estimate where none is proven: the largest change of each derivative along the
            // cell's sides, over the side.
            let [uu, _, vv] = surface
                .proven_second_bounds(at(i, j), at(i + 1, j + 1))
                .unwrap_or_else(|| {
                    let change = |a: usize, b: usize, k: usize, step: f64| {
                        (corners[a].1[k] - corners[b].1[k]).length() / step * ESTIMATE_MARGIN
                    };
                    let uu = change(1, 0, 0, du).max(change(3, 2, 0, du));
                    let vv = change(2, 0, 1, dv).max(change(3, 1, 1, dv));
                    [uu, 0., vv]
                });
            let (heading, spread) = estimated_normals(corners.map(|c| c.1));
            QuadLeaf {
                lo: at(i, j).0,
                hi: at(i + 1, j + 1).0,
                corners: corners.map(|c| c.0),
                bounds: QuadBounds {
                    sag: (uu * du * du + vv * dv * dv) / 8.,
                    heading,
                    spread,
                },
            }
        })
        .collect()
}
