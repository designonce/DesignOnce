/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::Surface;
use golf_core::geometry::SurfaceBounds;
use golf_core::geometry::UVmm;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::SplineSurface;
use golf_spaces::Vector3;

use crate::InvalidInput;
use crate::SurfacingError;
use crate::UnsupportedInput;

/// Degree of each Hermite patch in both parameters.
const DEGREE: usize = 5;
/// Shares of each patch's sides checked: its ends, quarters and middle, and the two-point
/// Gauss–Legendre nodes `(1 ∓ 1/√3) / 2`, which no quarter shares.
const CHECKS: [f64; 7] = [
    0.,
    0.21132486540518713,
    0.25,
    0.5,
    0.75,
    0.7886751345948129,
    1.,
];
/// How many times the differences found at the checked points are taken as.
const ESTIMATE_MARGIN: f64 = 2.;
/// The share of a first derivative's difference, over its patch, counted as a distance.
const DERIVATIVE_SHARE: f64 = 0.25;
/// The most the normal may turn, by its bounds, across a patch along either parameter, in radians.
const NORMAL_VARIATION: f64 = 0.5;
/// Rounding allowed in the points compared, relative to their size.
const ROUNDING: f64 = 256. * f64::EPSILON;
/// Refinement rounds before an unresolved fit fails.
const MAX_REFINEMENTS: usize = 24;
/// Default spatial fitting tolerance in millimetres.
const DEFAULT_TOLERANCE: f64 = 1e-6;
/// Default maximum number of tensor-product cells.
const MAX_PATCHES: usize = 65536;

/// The accuracy [`fit_surface`] works to and the most work it does. The default asks for 1e-6 mm
/// within 65536 patches.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceFitOptions {
    /// How far, in millimetres, the fit may be found from the source; finite and above zero.
    pub tolerance: f64,
    /// The most patches the surface may have, above zero.
    pub max_patches: usize,
}

impl Default for SurfaceFitOptions {
    fn default() -> Self {
        Self {
            tolerance: DEFAULT_TOLERANCE,
            max_patches: MAX_PATCHES,
        }
    }
}

/// A sweep, helicoid or offset over `range` of its parameters as a B-spline surface in the same
/// parameters, of quintic patches meeting with continuous first derivatives, with knots where the
/// source's derivatives may jump, and the furthest it was found from the source, an estimate
/// within `options.tolerance`.
pub fn fit_surface(
    source: &Surface,
    range: [UVmm; 2],
    options: &SurfaceFitOptions,
) -> Result<(SplineSurface, f64), SurfacingError> {
    let [lo, hi] = range;
    if !options.tolerance.is_finite() || options.tolerance <= 0. || options.max_patches == 0 {
        return Err(SurfacingError::Invalid(InvalidInput::FitOptions));
    }
    if !lo.0.is_finite()
        || !hi.0.is_finite()
        || !(hi.0 - lo.0).is_finite()
        || lo.u() >= hi.u()
        || lo.v() >= hi.v()
    {
        return Err(SurfacingError::Invalid(InvalidInput::FitRectangle));
    }
    let breaks = match source {
        Surface::Sweep(s) => s.derivative_breaks(),
        Surface::Helicoid(s) => s.derivative_breaks(),
        Surface::Offset(s) => s.derivative_breaks(),
        _ => {
            return Err(SurfacingError::Unsupported(
                UnsupportedInput::FitSurfaceKind,
            ));
        }
    };
    let mut axes = [Vec::new(), Vec::new()];
    for (axis, breaks) in breaks.into_iter().enumerate() {
        axes[axis] = std::iter::once(lo.0[axis])
            .chain(
                breaks
                    .into_iter()
                    .filter(|&t| lo.0[axis] < t && t < hi.0[axis]),
            )
            .chain(std::iter::once(hi.0[axis]))
            .collect();
        axes[axis].sort_by(f64::total_cmp);
        axes[axis].dedup();
    }
    for _ in 0..MAX_REFINEMENTS {
        let cells = (axes[0].len() - 1)
            .checked_mul(axes[1].len() - 1)
            .ok_or(SurfacingError::SurfaceFitUnsettled)?;
        if cells > options.max_patches {
            return Err(SurfacingError::SurfaceFitUnsettled);
        }
        let fitted = hermite(source, &axes)?;
        let mut split = [
            vec![false; axes[0].len() - 1],
            vec![false; axes[1].len() - 1],
        ];
        let mut worst = 0f64;
        for (i, us) in axes[0].windows(2).enumerate() {
            for (j, vs) in axes[1].windows(2).enumerate() {
                let width = [us[1] - us[0], vs[1] - vs[0]];
                let low = UVmm::new(us[0], vs[0]);
                let high = UVmm::new(us[1], vs[1]);
                let bounds = match source {
                    Surface::Sweep(s) => s.derivative_bounds(low, high),
                    Surface::Helicoid(s) => s.derivative_bounds(low, high),
                    Surface::Offset(s) => s.derivative_bounds(low, high),
                    _ => None,
                }
                .ok_or(SurfacingError::SurfaceFitUnsettled)?;
                let middle = UVmm(low.0 + (high.0 - low.0) / 2.);
                let at = source
                    .partial_derivatives::<2>(middle)
                    .ok_or(SurfacingError::SurfaceFitUnsettled)?;
                let turn = normal_variation(bounds, width, at[1][0].cross(at[0][1]).length());
                if turn.iter().any(|&n| !n.is_finite() || n > NORMAL_VARIATION) {
                    split[0][i] |= !turn[0].is_finite() || turn[0] > NORMAL_VARIATION;
                    split[1][j] |= !turn[1].is_finite() || turn[1] > NORMAL_VARIATION;
                    continue;
                }
                let mut position = 0f64;
                let mut derivative = [0f64; 2];
                let mut rounding = 0f64;
                for a in CHECKS {
                    for b in CHECKS {
                        let uv = UVmm::new(
                            if a == 1. { us[1] } else { us[0] + width[0] * a },
                            if b == 1. { vs[1] } else { vs[0] + width[1] * b },
                        );
                        let actual = source
                            .partial_derivatives::<2>(uv)
                            .ok_or(SurfacingError::SurfaceFitUnsettled)?;
                        let fit = fitted.derivatives::<2>(uv.0);
                        let residual = [
                            (actual[0][0] - fit[0][0]).length(),
                            (actual[1][0] - fit[1][0]).length() * width[0],
                            (actual[0][1] - fit[0][1]).length() * width[1],
                        ];
                        if residual.iter().any(|r| !r.is_finite()) {
                            return Err(SurfacingError::SurfaceFitUnsettled);
                        }
                        position = position.max(residual[0]);
                        derivative[0] = derivative[0].max(residual[1]);
                        derivative[1] = derivative[1].max(residual[2]);
                        rounding = rounding.max(ROUNDING * actual[0][0].length());
                    }
                }
                let estimate = ESTIMATE_MARGIN
                    * (position + DERIVATIVE_SHARE * (derivative[0] + derivative[1]))
                    + rounding;
                if !estimate.is_finite() || rounding >= options.tolerance {
                    return Err(SurfacingError::SurfaceFitUnsettled);
                }
                worst = worst.max(estimate);
                if estimate > options.tolerance {
                    // Split the parameter with the larger scaled residual; equal residuals split
                    // both.
                    split[0][i] |= derivative[0] >= derivative[1];
                    split[1][j] |= derivative[1] >= derivative[0];
                }
            }
        }
        if split.iter().all(|axis| axis.iter().all(|s| !s)) {
            return Ok((fitted, worst));
        }
        for (axis, split) in axes.iter_mut().zip(split) {
            let mut refined = Vec::with_capacity(axis.len() + split.iter().filter(|s| **s).count());
            for (pair, split) in axis.windows(2).zip(split) {
                refined.push(pair[0]);
                if split {
                    let mid = pair[0] + (pair[1] - pair[0]) / 2.;
                    if !(pair[0] < mid && mid < pair[1]) {
                        return Err(SurfacingError::SurfaceFitUnsettled);
                    }
                    refined.push(mid);
                }
            }
            refined.push(*axis.last().ok_or(SurfacingError::SurfaceFitUnsettled)?);
            *axis = refined;
        }
    }
    Err(SurfacingError::SurfaceFitUnsettled)
}

fn normal_variation(bounds: SurfaceBounds, width: [f64; 2], middle_jacobian: f64) -> [f64; 2] {
    let [u, v] = bounds.first;
    let [uu, uv, vv] = bounds.second;
    let change = [(uu * v + u * uv) * width[0], (uv * v + u * vv) * width[1]];
    let local_minimum = middle_jacobian - (change[0] + change[1]) / 2. - ROUNDING * u * v;
    change.map(|n| n / bounds.minimum_jacobian.max(local_minimum))
}

fn hermite(source: &Surface, axes: &[Vec<f64>; 2]) -> Result<SplineSurface, SurfacingError> {
    let knots = axes
        .iter()
        .map(|axis| {
            let last = axis.len() - 1;
            KnotVector::new(
                axis.iter()
                    .enumerate()
                    .flat_map(|(i, &t)| {
                        std::iter::repeat_n(
                            t,
                            if i == 0 || i == last {
                                DEGREE + 1
                            } else {
                                DEGREE
                            },
                        )
                    })
                    .collect(),
                DEGREE,
                false,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let sites = axes.each_ref().map(|axis| {
        axis.windows(2)
            .flat_map(|p| [p[0], p[0] + (p[1] - p[0]) / 2.])
            .chain(axis.last().copied())
            .collect::<Vec<_>>()
    });
    let nodes = sites[0]
        .iter()
        .flat_map(|&u| {
            sites[1].iter().map(move |&v| {
                // Three orders, so that `S_uv`, which the patches' corners take, is not left zero.
                source
                    .partial_derivatives::<3>(UVmm::new(u, v))
                    .ok_or(SurfacingError::SurfaceFitUnsettled)
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let count = knots
        .iter()
        .map(KnotVector::control_point_count)
        .collect::<Vec<_>>();
    let total = count[0]
        .checked_mul(count[1])
        .ok_or(SurfacingError::SurfaceFitUnsettled)?;
    let mut points = vec![Vector3::ZERO; total];
    for (i, us) in axes[0].windows(2).enumerate() {
        for (j, vs) in axes[1].windows(2).enumerate() {
            let rows: [[[_; DEGREE + 1]; 2]; 3] = std::array::from_fn(|v| {
                std::array::from_fn(|derivative| {
                    controls(std::array::from_fn(|u| {
                        let at = nodes[(2 * i + u) * sites[1].len() + 2 * j + v];
                        [at[0][derivative], at[1][derivative] * (us[1] - us[0])]
                    }))
                })
            });
            for a in 0..=DEGREE {
                let column = controls(rows.map(|r| [r[0][a], r[1][a] * (vs[1] - vs[0])]));
                for (b, p) in column.into_iter().enumerate() {
                    if !p.is_finite() {
                        return Err(SurfacingError::SurfaceFitUnsettled);
                    }
                    points[(DEGREE * i + a) * count[1] + DEGREE * j + b] = p;
                }
            }
        }
    }
    Ok(SplineSurface::new(
        knots[0].clone(),
        knots[1].clone(),
        points,
        None,
    )?)
}

/// Quintic Bézier controls from positions and unit-interval derivatives at 0, 1/2 and 1.
fn controls(samples: [[Vector3; 2]; 3]) -> [Vector3; DEGREE + 1] {
    let origin = samples[0][0];
    let [[p0, d0], [pm, dm], [p1, d1]] = samples.map(|[p, d]| [p - origin, d]);
    let a = p0 + d0 / DEGREE as f64;
    let b = p1 - d1 / DEGREE as f64;
    let sum = (32. * pm - p0 - 5. * a - 5. * b - p1) / 10.;
    let difference = (16. * dm / 5. + p0 + 3. * a - 3. * b - p1) / 2.;
    [
        p0,
        a,
        (sum - difference) / 2.,
        (sum + difference) / 2.,
        b,
        p1,
    ]
    .map(|p| p + origin)
}
