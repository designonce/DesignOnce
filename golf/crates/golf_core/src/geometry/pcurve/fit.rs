/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fitting a pcurve to an edge on a surface.

use core::f64::consts::TAU;
use std::borrow::Cow;

use golf_spaces::Coords;
use golf_spaces::Isometry2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation2;
use golf_spaces::Vector1;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Itertools;

use crate::geometry::Angle;
use crate::geometry::Circle;
use crate::geometry::Coordinates;
use crate::geometry::Curve;
use crate::geometry::Ellipse;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::Line;
use crate::geometry::Map;
use crate::geometry::Mapped;
use crate::geometry::NurbsCurve;
use crate::geometry::Pcurve;
use crate::geometry::PlacedRef;
use crate::geometry::ProjectError;
use crate::geometry::ProjectionRequest;
use crate::geometry::Sinusoid;
use crate::geometry::Surface;
use crate::geometry::Turning;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::check_parameter_range;
use crate::nurbs::Homogeneous;
use crate::nurbs::KnotVector;
use crate::nurbs::NurbsError;

mod numerical;

/// How [`fit_pcurve`] fits a cubic pcurve to the edge's points on the surface, where no exact or
/// simpler shape fits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FitMethod {
    /// A least-squares fit to the points sampled along each span. The default.
    #[default]
    LeastSquares,
    /// A cubic Hermite curve through the points at the span ends, with the slopes there.
    Hermite,
}

/// How [`fit_pcurve`] samples the edge's nearest points on the surface for a cubic fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FitSampling {
    /// Each sample is projected onto the surface on its own, and the spans start evenly spaced.
    Uniform,
    /// Each sample is projected from the previous one's point on the surface, and the span ends
    /// are chosen by stepping along the edge before the fit. The default.
    #[default]
    Marching,
}

/// Maximum fraction of a surface period allowed between consecutive unwrapped coarse samples.
pub(in crate::geometry) const MAX_PERIOD_STEP: f64 = 0.25;
/// Maximum recursive halvings of a coarse sample interval on a periodic surface.
pub(in crate::geometry) const MAX_ADAPTIVE_HALVINGS: usize = 10;
/// Minimum initial sample intervals before midpoint insertion.
const MIN_SAMPLE_STEPS: usize = 4;
/// Minimum samples on a cut piece before topping up.
const MIN_PIECE_SAMPLES: usize = MIN_SAMPLE_STEPS * 2 + 1;
/// How many equal steps each cubic span is checked at. Least squares fits every other step.
const STEPS_PER_SPAN: usize = 8;
/// The fraction of its error before a split above which a span's error counts as not falling.
const STALLED: f64 = 0.9;
/// How many splits in a row may leave a span's error not falling before the fit gives up. Spans
/// still long for the curve can take a few.
const STRIKES: usize = 8;
/// The fraction of the tolerance a pcurve must be within at the points it is checked at. The
/// error between those points can be a little larger.
const CHECKED_FRACTION: f64 = 0.5;
/// The share of the checked tolerance allowed perpendicular to a straight UV fit.
const STRAIGHT_FRACTION: f64 = 0.25;
/// The preferred fitting error as a share of the input uncertainty.
const TARGET_FRACTION: f64 = 0.1;
/// The default minimum preferred fitting tolerance, in millimetres.
const MIN_TARGET: f64 = TARGET_FRACTION * crate::nurbs::DEFAULT_TOLERANCE;
/// How much of the edge's gap from the surface, measured at a span's samples, the span's pcurve
/// may be off by, up to the input uncertainty: the edge's place is not known more closely.
const GAP_SHARE: f64 = 1.;

/// Choices and limits for [`fit_pcurve`]. The default has an exact curve and surface.
#[derive(Clone, Copy, Debug)]
pub struct FitOptions {
    /// How a cubic pcurve is fitted.
    pub method: FitMethod,
    /// How the edge's points on the surface are sampled for a cubic fit.
    pub sampling: FitSampling,
    /// The minimum preferred fitting tolerance, in millimetres.
    pub tolerance: f64,
    /// Input uncertainty of the curve, in millimetres.
    pub curve_tolerance: f64,
    /// Input uncertainty of the surface, in millimetres.
    pub surface_tolerance: f64,
    /// The most spans a cubic pcurve may have.
    pub max_spans: usize,
    /// Whether to return the best fit found with [`converged`](Fitted::converged) false,
    /// rather than fail with [`FitError::NotConverged`], where no fit is good enough.
    pub keep_best: bool,
}

impl Default for FitOptions {
    fn default() -> Self {
        Self {
            method: FitMethod::default(),
            sampling: FitSampling::default(),
            tolerance: MIN_TARGET,
            curve_tolerance: 0.,
            surface_tolerance: 0.,
            max_spans: 1 << 14,
            keep_best: false,
        }
    }
}

impl FitOptions {
    /// Preferred error relative to the projected curve, in millimetres.
    pub fn target(&self) -> f64 {
        self.tolerance
            .max(TARGET_FRACTION * self.curve_tolerance.max(self.surface_tolerance))
    }

    pub(in crate::geometry) fn allowance(&self) -> f64 {
        self.target()
            .max(self.curve_tolerance)
            .max(self.surface_tolerance)
    }

    /// The larger of the curve and surface uncertainties: zero where the input is exact.
    fn uncertainty(&self) -> f64 {
        self.curve_tolerance.max(self.surface_tolerance)
    }

    /// Whether the input is uncertain and the edge, found `gap` from the surface, is within that
    /// uncertainty of it.
    fn holds(&self, gap: f64) -> bool {
        // The uncertainty was found at other points than the gap, so the gap may exceed it as far
        // as a fit checked to `CHECKED_FRACTION` of a tolerance may exceed that between its points.
        self.uncertainty() > 0. && gap <= self.uncertainty() / CHECKED_FRACTION
    }

    /// How far beyond the edge's gap from the surface a pcurve may be from the edge.
    fn beyond_gap(&self) -> f64 {
        self.uncertainty() * CHECKED_FRACTION
    }
}

/// A pcurve that [`fit_pcurve`] fitted to an edge, with how closely it fits.
#[derive(Clone, Debug)]
pub struct Fitted {
    /// `None` when an exact or specialised representation succeeded before numerical fitting.
    pub method: Option<FitMethod>,
    /// The fitted pcurve in the surface's parameters, sharing the edge's parameter.
    pub pcurve: crate::geometry::Pcurve,
    /// The furthest the pcurve, raised onto the surface, was found from the edge's nearest points
    /// on the surface, in millimetres.
    pub error: f64,
    /// The furthest the edge was found from the surface, in millimetres.
    pub gap: f64,
    /// Whether the fit reached its target or was accepted within the input uncertainty.
    pub converged: bool,
    /// Whether the fit reached [`FitOptions::target`], rather than being accepted within the
    /// input uncertainty.
    pub target_met: bool,
}

impl Fitted {
    /// The pcurve with its error, and its fit recorded against the `requested` error.
    /// The error is found at a finite number of points, so it is an estimate, not a proven bound.
    pub fn toleranced(&self, requested: f64) -> golf_spaces::Toleranced<crate::geometry::Pcurve> {
        golf_spaces::Toleranced::from_event(
            self.pcurve.clone(),
            golf_spaces::Event {
                kind: golf_spaces::EventKind::Approximation,
                what: "pcurve fitted".into(),
                requested: Some(requested),
                achieved: golf_spaces::Error::estimated(self.error),
            },
        )
    }
}

/// Why [`fit_pcurve`] found no pcurve for an edge.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum FitError {
    /// The edge's nearest points on the surface could not be found, or their parameters jump
    /// between nearby points of the edge, as near a pole or a seam, so no pcurve can follow them.
    #[error("the surface's parameters are not unique at any point of the edge")]
    Ambiguous,
    /// No fit came within the target before the fit ran out of spans or its error stopped
    /// falling, and [`FitOptions::keep_best`] was off.
    #[error("no fit within {tolerance} with {spans} spans: the error was {error}")]
    NotConverged {
        /// The target, in millimetres: [`FitOptions::target`].
        tolerance: f64,
        /// How many spans the last fit had.
        spans: usize,
        /// The last fit's error, in millimetres.
        error: f64,
    },
    /// A NURBS pcurve could not be made: see [`NurbsError`].
    #[error(transparent)]
    Nurbs(#[from] NurbsError),
    /// A pcurve could not be made or placed, or the range of [`fit_pcurve_range`] is not within
    /// the edge: see [`GeometryError`].
    #[error(transparent)]
    Geometry(#[from] GeometryError),
}

/// A pcurve for `edge` on `surface`, which `isometry` places in the edge's frame. It is in the
/// period of the surface's parameters where the edge starts.
///
/// It is exact where `exact` finds one, and otherwise: a line or a degree 1 NURBS where the
/// edge's nearest points on the surface run straight at a steady rate; a line at a [`Turning`] rate
/// where they run along a NURBS isoline at one; a sinusoid at the rate a circle, ellipse or
/// sinusoid edge turns where one follows it; a line at a fitted rate where they run straight; on a
/// cylinder, for a NURBS edge, `v` its height exactly and `u` its [`Angle`] where that is exact, or
/// else fitted on its own; and otherwise a cubic using `options.method`. Each shape but the cubic
/// is taken within the target, or else within the input uncertainty; a line at a fitted rate can be
/// a limit of a NURBS surface's parameters that the edge reaches. It is checked at finitely many
/// points. Refinement may stop within input uncertainty when it makes little progress.
pub fn fit_pcurve(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    options: &FitOptions,
) -> Result<Fitted, FitError> {
    fit_range_unchecked(
        surface,
        isometry,
        edge,
        (Umm(0.), Umm(edge.span())),
        options,
    )
}

/// [`fit_pcurve`] restricted to `range` of `edge`'s `u`, validated by
/// [`check_parameter_range`](crate::geometry::check_parameter_range). The returned pcurve's
/// [`Pcurve::origin`](crate::geometry::Pcurve::origin) is `range.0`, and `error` and `gap` are
/// measured strictly over `range`.
pub fn fit_pcurve_range(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    options: &FitOptions,
) -> Result<Fitted, FitError> {
    check_parameter_range(edge.span(), edge.geometry.period(), range)?;
    fit_range_unchecked(surface, isometry, edge, range, options)
}

fn fit_range_unchecked(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    options: &FitOptions,
) -> Result<Fitted, FitError> {
    let sampled = sample_range_unwrapped(surface, isometry, edge, range, options)?;
    fit_from_samples(surface, isometry, edge, range, &sampled, options)
}

#[derive(Clone, Debug)]
pub(in crate::geometry) struct SampledRange {
    pub(in crate::geometry) samples: Vec<Sample>,
    pub(in crate::geometry) turns: Option<f64>,
}

/// Samples `edge` over `range` on `surface` to angular resolution (with midpoints) on one sheet.
pub(in crate::geometry) fn sample_range_unwrapped(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    options: &FitOptions,
) -> Result<SampledRange, FitError> {
    let env = FitEnv::new(surface, isometry, edge, range, &[], options);
    let (from, to) = (range.0.0, range.1.0);
    let span = to - from;
    let leaf_limits = edge.geometry.leaf_limits();
    let coarse = coalesce_params(
        crate::geometry::placed::curve_chord_leaves(edge.geometry, (from, to), &leaf_limits)
            .into_iter()
            .flat_map(|(lap, leaf)| [leaf.domain.0 + lap, leaf.domain.1 + lap])
            .chain(
                (0..=MIN_SAMPLE_STEPS).map(|i| from + span * i as f64 / MIN_SAMPLE_STEPS as f64),
            ),
        from,
        to,
    );
    let periods = surface.periods();
    let surface_breaks = surface_interior_breaks(surface);
    let has_surface_breaks = surface_breaks.iter().any(|b| !b.is_empty());
    if !periods.iter().any(Option::is_some) {
        let (coarse, seed) = if has_surface_breaks {
            let coarse_params = coarse.iter().copied().map(Umm).collect_vec();
            let coarse_samples = env.track.samples(&coarse_params)?;
            let extras = surface_knot_crossings(&coarse_samples, &surface_breaks, periods);
            let coarse = match extras.is_empty() {
                true => coarse,
                false => coalesce_params(coarse.into_iter().chain(extras), from, to),
            };
            (coarse, coarse_samples)
        } else {
            (coarse, Vec::new())
        };
        let with_mids = with_midpoints(&coarse);
        let samples = match seed.is_empty() {
            true => env.track.samples(&with_mids)?,
            false => env.track.samples_seeded(&with_mids, &seed, None)?,
        };
        let turns = frequency(edge.geometry).map(|omega| omega * span / TAU);
        return Ok(SampledRange { samples, turns });
    }
    let params = coarse.into_iter().map(Umm).collect_vec();
    let start_uvs = env.track.start(&params)?;
    let start_samples = params
        .iter()
        .zip(start_uvs)
        .map(|(&t, uv)| env.track.sample(t, uv))
        .collect_vec();
    let start_len = start_samples.len();
    let mut out = Vec::with_capacity(params.len() * 2);
    // `start` returns more than one sample only when the edge begins at a singular point (such as
    // a pole), where the periodic coordinate is indeterminate and halving toward it cannot shrink
    // the periodic hazard. Keep those initial samples as seeded by `start`.
    out.extend(start_samples);
    params[start_len..].iter().try_for_each(|&t_b| {
        refine_unwrapped_step(&env.track, periods, &leaf_limits, t_b, None, 0, &mut out)
    })?;
    if has_surface_breaks {
        let extras = surface_knot_crossings(&out, &surface_breaks, periods);
        if !extras.is_empty() {
            let merged = merge_preserving_seed(&out, extras, from, to)
                .into_iter()
                .map(Umm)
                .collect_vec();
            out = env.track.samples_seeded(&merged, &out, None)?;
        }
    }
    let turns = frequency(edge.geometry)
        .map(|omega| omega * span / TAU)
        .or_else(|| unwrapped_turns(&out, periods));
    Ok(SampledRange {
        samples: out,
        turns,
    })
}

fn nurbs_breakpoints_in(
    nurbs: &crate::geometry::NurbsCurve<Vector3>,
    from: f64,
    to: f64,
) -> Vec<f64> {
    let knots = nurbs.nurbs().knots();
    if let Some(period) = nurbs.period().filter(|&p| p.is_finite() && p > 0.) {
        let (min, max) = knots.domain();
        let first = ((from - max) / period).floor() as i64;
        let last = ((to - min) / period).ceil() as i64;
        (first..=last)
            .flat_map(|lap| {
                let shift = lap as f64 * period;
                knots
                    .breakpoints()
                    .map(move |k| k + shift)
                    .filter(|&t| t > from && t < to)
            })
            .collect()
    } else {
        knots
            .breakpoints()
            .filter(|&t| t > from && t < to)
            .collect()
    }
}

fn coalesce_params(params: impl IntoIterator<Item = f64>, from: f64, to: f64) -> Vec<f64> {
    let param_tol = rounding::of(rounding::range_size(from, to));
    let mut sorted = params
        .into_iter()
        .filter(|t| t.is_finite() && *t > from && *t < to)
        .collect_vec();
    sorted.sort_by(f64::total_cmp);
    let mut out = Vec::with_capacity(sorted.len() + 2);
    out.push(from);
    for t in sorted {
        if out.last().is_none_or(|&prev| t - prev > param_tol) && to - t > param_tol {
            out.push(t);
        }
    }
    out.push(to);
    out
}

fn with_midpoints(params: &[f64]) -> Vec<Umm> {
    params
        .iter()
        .enumerate()
        .flat_map(|(i, &t)| {
            let mid = (i > 0)
                .then(|| (params[i - 1] + t) / 2.)
                .filter(|&m| params[i - 1] < m && m < t)
                .map(Umm);
            mid.into_iter().chain(core::iter::once(Umm(t)))
        })
        .collect()
}

fn merge_preserving_seed(
    seed: &[Sample],
    extras: impl IntoIterator<Item = f64>,
    from: f64,
    to: f64,
) -> Vec<f64> {
    let param_tol = rounding::of(rounding::range_size(from, to));
    // Keep exact seed parameters so `samples_seeded` reuses them without re-projecting.
    let mut params = seed
        .iter()
        .map(|s| s.t.0)
        .filter(|t| t.is_finite() && *t >= from && *t <= to)
        .collect_vec();
    for t in extras {
        if t.is_finite()
            && t >= from
            && t <= to
            && params.iter().all(|&p| (p - t).abs() > param_tol)
        {
            params.push(t);
        }
    }
    params.sort_by(f64::total_cmp);
    params.dedup();
    params
}

fn interior_knots(breaks: impl Iterator<Item = f64>) -> Vec<f64> {
    let all = breaks.collect_vec();
    if all.len() <= 2 {
        Vec::new()
    } else {
        all[1..all.len() - 1].to_vec()
    }
}

fn curve_interior_breaks<V: Coords>(curve: &Curve<V>) -> Vec<f64> {
    match curve {
        Curve::Nurbs(n) => interior_knots(n.nurbs().knots().breakpoints()),
        Curve::Polyline(p) => interior_knots(p.corners().iter().copied()),
        _ => Vec::new(),
    }
}

fn surface_interior_breaks(surface: &Surface) -> [Vec<f64>; 2] {
    match surface {
        Surface::Nurbs(n) => [
            interior_knots(n.nurbs().u_knots().breakpoints()),
            interior_knots(n.nurbs().v_knots().breakpoints()),
        ],
        Surface::Revolution(r) => [Vec::new(), curve_interior_breaks(r.profile())],
        Surface::Extrusion(e) => [
            e.profile()
                .map_or_else(Vec::new, |(c, _)| curve_interior_breaks(&c)),
            Vec::new(),
        ],
        Surface::Sweep(s) => [curve_interior_breaks(s.profile().curve()), Vec::new()],
        Surface::Offset(o) => surface_interior_breaks(o.base()),
        Surface::Plane(_)
        | Surface::Cylinder(_)
        | Surface::Cone(_)
        | Surface::Sphere(_)
        | Surface::Torus(_)
        | Surface::Loft(_)
        | Surface::Mesh(_) => [Vec::new(), Vec::new()],
    }
}

// Linearly estimates parameters where consecutive sample UVs cross interior surface knots.
fn surface_knot_crossings(
    samples: &[Sample],
    breaks: &[Vec<f64>; 2],
    periods: [Option<f64>; 2],
) -> Vec<f64> {
    let mut extras = Vec::new();
    for [a, b] in samples.array_windows() {
        let dt = b.t.0 - a.t.0;
        if dt <= 0. {
            continue;
        }
        for axis in 0..2 {
            let knots = &breaks[axis];
            if knots.is_empty() {
                continue;
            }
            let (ua, ub) = (a.uv.0[axis], b.uv.0[axis]);
            let du = ub - ua;
            if du == 0. {
                continue;
            }
            let (lo, hi) = (ua.min(ub), ua.max(ub));
            let turns = periods[axis].map_or(0..=0, |period| {
                let first = ((lo - knots[knots.len() - 1]) / period).floor() as i64;
                let last = ((hi - knots[0]) / period).ceil() as i64;
                first..=last
            });
            for turn in turns {
                let shift = periods[axis].map_or(0., |period| turn as f64 * period);
                for &knot in knots {
                    let k = knot + shift;
                    if lo < k && k < hi {
                        let t = a.t.0 + dt * ((k - ua) / du);
                        if a.t.0 < t && t < b.t.0 {
                            extras.push(t);
                        }
                    }
                }
            }
        }
    }
    extras
}

pub(in crate::geometry) fn uv_step_far(a: UVmm, b: UVmm, periods: [Option<f64>; 2]) -> bool {
    (0..2).any(|axis| {
        periods[axis].is_some_and(|period| (b.0[axis] - a.0[axis]).abs() > MAX_PERIOD_STEP * period)
    })
}

fn midpoint_deviates(a: UVmm, mid: UVmm, b: UVmm, periods: [Option<f64>; 2]) -> bool {
    (0..2).any(|axis| {
        periods[axis].is_some_and(|period| {
            let linear = 0.5 * (a.0[axis] + b.0[axis]);
            (mid.0[axis] - linear).abs() > MAX_PERIOD_STEP * period
        })
    })
}

/// Flags intervals whose leaf spread or transverse periodic travel can span a quarter period.
fn interval_unwrapped_hazard(
    track: &Track<'_>,
    limits: &crate::geometry::LeafLimits,
    a: Sample,
    b: Sample,
    periods: [Option<f64>; 2],
) -> (bool, bool) {
    const MAX_UNWRAPPED_TURN: f64 = core::f64::consts::FRAC_PI_2;
    let da = track.surface.derivatives(a.uv);
    let db = track.surface.derivatives(b.uv);
    let [_, s_max_a] = rounding::stretches(da);
    let [_, s_max_b] = rounding::stretches(db);
    let circ_floor = rounding::of(rounding::size_of([a.foot, b.foot]));
    let clamped = track.surface.clamped_rectangle();
    // For a periodic axis paired with an open axis, compare leaf chords and periodic speed in the
    // same metric transverse to the endpoint open tangents so sheared or rescaled periodic
    // surfaces keep consistent units.
    let open_axis = [0, 1].map(|axis| {
        let period = periods[axis]?;
        if periods[1 - axis].is_some() {
            return None;
        }
        let other = 1 - axis;
        let open_span = clamped
            .map(|[lo, hi]| (hi.0[other] - lo.0[other]).abs())
            .filter(|&span| span.is_finite() && span > 0.)
            .or_else(|| {
                let dv = (b.uv.0[other] - a.uv.0[other]).abs();
                (dv.is_finite() && dv > 0.).then_some(dv)
            });
        let (e_a, e_b) = match open_span {
            Some(span) => (
                (da[other] * span).try_normalize_over(circ_floor)?,
                (db[other] * span).try_normalize_over(circ_floor)?,
            ),
            None => (
                da[other].try_normalize_over(rounding::of(s_max_a))?,
                db[other].try_normalize_over(rounding::of(s_max_b))?,
            ),
        };
        if e_a.dot(e_b) < 0. {
            return None;
        }
        let e_mid = (e_a + e_b).try_normalize_over(rounding::of(1.))?;
        let sin_open = e_a.cross(e_b).length();
        let sa_t = da[axis].cross(e_a).length();
        let sb_t = db[axis].cross(e_b).length();
        if period * sa_t <= circ_floor && period * sb_t <= circ_floor {
            return None;
        }
        Some((e_mid, sin_open, sa_t, sb_t))
    });
    let (total_spread, periodic_extent) =
        crate::geometry::placed::curve_chord_leaves(track.edge.geometry, (a.t.0, b.t.0), limits)
            .into_iter()
            .fold(
                (0.0_f64, [0.0_f64; 2]),
                |(spread, mut extent), (_, leaf)| {
                    let chord = track.isometry.inverse_transform_vector(
                        track
                            .edge
                            .isometry
                            .transform_vector(leaf.ends[1] - leaf.ends[0]),
                    );
                    let chord_len = chord.length();
                    for axis in 0..2 {
                        if periods[axis].is_none() {
                            continue;
                        }
                        let c_perp = match open_axis[axis] {
                            Some((e_mid, sin_open, _, _)) => {
                                (chord - e_mid * chord.dot(e_mid)).length() + chord_len * sin_open
                            }
                            None => chord_len,
                        };
                        extent[axis] += c_perp + 2. * leaf.bounds.sag;
                    }
                    (spread + leaf.bounds.spread, extent)
                },
            );
    let can_wrap = (0..2).any(|axis| {
        periods[axis].is_some_and(|period| {
            let (sa, sb) = match open_axis[axis] {
                Some((_, _, sa_t, sb_t)) => (sa_t, sb_t),
                None => (da[axis].length(), db[axis].length()),
            };
            let circ_a = period * sa;
            let circ_b = period * sb;
            match (circ_a > circ_floor, circ_b > circ_floor) {
                (true, true) => periodic_extent[axis] >= MAX_PERIOD_STEP * circ_a.min(circ_b),
                (true, false) => periodic_extent[axis] >= MAX_PERIOD_STEP * circ_a,
                (false, true) => periodic_extent[axis] >= MAX_PERIOD_STEP * circ_b,
                (false, false) => periodic_extent[axis] > 0.,
            }
        })
    });
    (total_spread >= MAX_UNWRAPPED_TURN || can_wrap, can_wrap)
}

fn refine_unwrapped_step(
    track: &Track<'_>,
    periods: [Option<f64>; 2],
    leaf_limits: &crate::geometry::LeafLimits,
    t_b: Umm,
    cached_b: Option<Sample>,
    depth: usize,
    out: &mut Vec<Sample>,
) -> Result<(), FitError> {
    let a = *out.last().ok_or(FitError::Ambiguous)?;
    let b = match cached_b {
        Some(raw) => Sample {
            uv: raw.uv.nearest_period(a.uv, periods),
            ..raw
        },
        None => {
            let uv_b = track.project(&track.local(t_b), Some(a.uv))?;
            track.sample(t_b, uv_b)
        }
    };
    let t_mid = (a.t.0 + t_b.0) / 2.;
    let can_split = a.t.0 < t_mid && t_mid < t_b.0;
    let step_far = uv_step_far(a.uv, b.uv, periods);
    if !can_split {
        if step_far {
            return Err(FitError::Ambiguous);
        }
        out.push(b);
        return Ok(());
    }
    let hint = UVmm((a.uv.0 + b.uv.0) / 2.);
    let uv_mid = track.project(&track.local(Umm(t_mid)), Some(hint))?;
    let mid = track.sample(Umm(t_mid), uv_mid);
    let uv_unresolved = step_far
        || uv_step_far(a.uv, mid.uv, periods)
        || uv_step_far(mid.uv, b.uv, periods)
        || midpoint_deviates(a.uv, mid.uv, b.uv, periods);
    let (geom_subdivide, geom_can_wrap) =
        interval_unwrapped_hazard(track, leaf_limits, a, b, periods);
    if uv_unresolved || geom_subdivide {
        if depth >= MAX_ADAPTIVE_HALVINGS {
            if uv_unresolved || geom_can_wrap {
                return Err(FitError::Ambiguous);
            }
            out.push(mid);
            out.push(b);
            return Ok(());
        }
        refine_unwrapped_step(
            track,
            periods,
            leaf_limits,
            Umm(t_mid),
            Some(mid),
            depth + 1,
            out,
        )?;
        refine_unwrapped_step(track, periods, leaf_limits, t_b, Some(b), depth + 1, out)?;
    } else {
        out.push(mid);
        out.push(b);
    }
    Ok(())
}

fn unwrapped_turns(samples: &[Sample], periods: [Option<f64>; 2]) -> Option<f64> {
    if !periods.iter().any(Option::is_some) || samples.len() < 2 {
        return None;
    }
    let turns = (0..2)
        .filter_map(|axis| {
            let period = periods[axis]?;
            let travel: f64 = samples
                .windows(2)
                .map(|w| (w[1].uv.0[axis] - w[0].uv.0[axis]).abs())
                .sum();
            Some(travel / period)
        })
        .fold(0.0_f64, f64::max);
    Some(turns)
}

pub(in crate::geometry) fn piece_turns(
    surface: &Surface,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    samples: &[Sample],
) -> Option<f64> {
    let span = range.1.0 - range.0.0;
    if let Some(omega) = frequency(edge.geometry) {
        return Some(omega * span / TAU);
    }
    unwrapped_turns(samples, surface.periods())
}

/// Ensures at least [`MIN_PIECE_SAMPLES`] unwrapped samples over `range`, reusing `seed`.
fn ensure_piece_samples<'a>(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    seed: &'a [Sample],
    options: &FitOptions,
) -> Result<Cow<'a, [Sample]>, FitError> {
    if seed.len() >= MIN_PIECE_SAMPLES {
        return Ok(Cow::Borrowed(seed));
    }
    let env = FitEnv::new(surface, isometry, edge, range, seed, options);
    let (from, to) = (range.0.0, range.1.0);
    let span = to - from;
    let steps = MIN_PIECE_SAMPLES - 1;
    let uniform = (0..=steps).map(|i| from + span * i as f64 / steps as f64);
    let params = merge_preserving_seed(seed, uniform, from, to)
        .into_iter()
        .map(Umm)
        .collect_vec();
    Ok(Cow::Owned(env.track.samples_seeded(&params, seed, None)?))
}

struct FitEnv<'a> {
    track: Track<'a>,
    options: FitOptions,
    observed_gap: std::cell::Cell<f64>,
}

impl<'a> FitEnv<'a> {
    fn new(
        surface: &'a Surface,
        isometry: &'a golf_spaces::Rigid<Isometry<3>>,
        edge: PlacedRef<'a, Curve<Vector3>>,
        range: (Umm, Umm),
        samples: &[Sample],
        options: &FitOptions,
    ) -> Self {
        let floor = least_tolerance(&edge, isometry, range, samples);
        let options = FitOptions {
            tolerance: options.tolerance.max(floor),
            ..*options
        };
        let track = Track {
            surface,
            isometry,
            edge,
            range,
            tolerance: options.target(),
        };
        let observed_gap = std::cell::Cell::new(largest(
            samples.iter().map(|s| s.gap).filter(|g| g.is_finite()),
        ));
        Self {
            track,
            options,
            observed_gap,
        }
    }

    fn check(&self, pcurve: Pcurve, samples: &[Sample]) -> Checked {
        let (errors, excesses): (Vec<_>, Vec<_>) = samples
            .iter()
            .map(|s| {
                let on = self.track.surface.point(pcurve.point(s.t));
                let edge = self.track.local(s.t);
                ((on - s.foot).length(), (on - edge).length() - s.gap)
            })
            .unzip();
        Checked {
            fitted: Fitted::from_pcurve(pcurve, &errors, samples, self.observed_gap.get()),
            excess: largest(excesses.into_iter()),
        }
    }

    fn verify(&self, pcurve: Pcurve, samples: &[Sample]) -> Checked {
        let (errors, _, excesses, mid_gap) = self.track.errors(&pcurve, samples, None);
        record_gap(&self.observed_gap, mid_gap);
        Checked {
            fitted: Fitted::from_pcurve(pcurve, &errors, samples, self.observed_gap.get()),
            excess: largest(excesses.into_iter()),
        }
    }

    fn finish(&self, mut fitted: Fitted) -> Fitted {
        fitted.gap = largest([fitted.gap, self.observed_gap.get()].into_iter());
        fitted
    }

    fn near(&self, checked: &Checked) -> bool {
        self.options.holds(checked.fitted.gap) && checked.excess <= self.options.beyond_gap()
    }

    fn accept(&self, checked: Checked, target: f64) -> Option<Fitted> {
        match checked.fitted.error <= target {
            true => Some(self.finish(checked.fitted)),
            false => self.near(&checked).then(|| {
                self.finish(Fitted {
                    target_met: false,
                    ..checked.fitted
                })
            }),
        }
    }

    fn accept_verified(&self, pcurve: Pcurve, samples: &[Sample], target: f64) -> Option<Fitted> {
        let screen = self.check(pcurve, samples);
        if screen.fitted.error > target && !self.near(&screen) {
            return None;
        }
        let verified = self.verify(screen.fitted.pcurve, samples);
        self.accept(verified, target)
    }
}

/// Evaluates `pcurve` against `sampled` over `range` under `options`, updating error, gap, and
/// convergence status.
pub(in crate::geometry) fn evaluate_pcurve_fit(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    sampled: &SampledRange,
    options: &FitOptions,
    pcurve: Pcurve,
) -> Result<Fitted, FitError> {
    let samples = ensure_piece_samples(surface, isometry, edge, range, &sampled.samples, options)?;
    let env = FitEnv::new(surface, isometry, edge, range, &samples, options);
    let target = env.options.target() * CHECKED_FRACTION;
    let checked = env.verify(pcurve, &samples);
    let fitted = match checked.fitted.error <= target {
        true => env.finish(checked.fitted),
        false if env.near(&checked) => env.finish(Fitted {
            target_met: false,
            ..checked.fitted
        }),
        false => env.finish(Fitted {
            converged: false,
            target_met: false,
            ..checked.fitted
        }),
    };
    Ok(fitted)
}

/// Tries whole-range `exact` and `straight` candidates against `sampled`.
pub(in crate::geometry) fn try_simple_from_samples(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    sampled: &SampledRange,
    options: &FitOptions,
) -> Result<Option<Fitted>, FitError> {
    let samples = ensure_piece_samples(surface, isometry, edge, range, &sampled.samples, options)?;
    let env = FitEnv::new(surface, isometry, edge, range, &samples, options);
    try_simple_candidates(&env, &samples)
}

fn try_simple_candidates(env: &FitEnv<'_>, samples: &[Sample]) -> Result<Option<Fitted>, FitError> {
    let from = env.track.from();
    let target = env.options.target() * CHECKED_FRACTION;
    let periods = env.track.surface.periods();
    let local_points = samples.iter().map(|s| (s.t.0 - from, s.uv.0)).collect_vec();
    let mut fallback: Option<Checked> = None;
    let try_candidate = |p: Pcurve, fallback: &mut Option<Checked>| -> Option<Fitted> {
        let screen = env.check(p, samples);
        if screen.fitted.error > target && !env.near(&screen) {
            return None;
        }
        let verified = env.verify(screen.fitted.pcurve, samples);
        if verified.fitted.error <= target {
            return Some(env.finish(verified.fitted));
        }
        if fallback.is_none() && env.near(&verified) {
            *fallback = Some(verified);
        }
        None
    };
    if let Some(p) = exact_candidate(&env.track, samples, &local_points)
        && let Some(found) = try_candidate(p, &mut fallback)
    {
        return Ok(Some(found));
    }
    if !samples
        .iter()
        .array_windows()
        .any(|[a, b]| a.far_from(b, periods))
    {
        for p in straight(samples)? {
            if let Some(found) = try_candidate(p, &mut fallback) {
                return Ok(Some(found));
            }
        }
    }
    Ok(fallback.map(|found| {
        env.finish(Fitted {
            target_met: false,
            ..found.fitted
        })
    }))
}

/// Fits a piece from `sampled`; `force_numerical` fits a cubic directly.
pub(in crate::geometry) fn fit_piece_from_samples(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    sampled: &SampledRange,
    options: &FitOptions,
    force_numerical: bool,
) -> Result<Fitted, FitError> {
    let samples = ensure_piece_samples(surface, isometry, edge, range, &sampled.samples, options)?;
    let env = FitEnv::new(surface, isometry, edge, range, &samples, options);
    if !force_numerical {
        return fit_with_env(&env, &samples, sampled.turns);
    }
    cubic(
        &env.track,
        &env.options,
        sampled.turns,
        Target::Free,
        &samples,
        &env.observed_gap,
    )
}

pub(in crate::geometry) fn fit_from_samples(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    sampled: &SampledRange,
    options: &FitOptions,
) -> Result<Fitted, FitError> {
    let samples = &sampled.samples;
    let env = FitEnv::new(surface, isometry, edge, range, samples, options);
    fit_with_env(&env, samples, sampled.turns)
}

fn fit_with_env(
    env: &FitEnv<'_>,
    samples: &[Sample],
    turns: Option<f64>,
) -> Result<Fitted, FitError> {
    let track = &env.track;
    let options = &env.options;
    let observed_gap = &env.observed_gap;
    let from = track.from();
    let target = options.target() * CHECKED_FRACTION;
    if let Some(simple) = try_simple_candidates(env, samples)? {
        return Ok(simple);
    }
    let accepted = |pcurve: Pcurve| env.accept_verified(pcurve, samples, target);
    let local_points = samples.iter().map(|s| (s.t.0 - from, s.uv.0)).collect_vec();
    // Straight in the surface's parameters, at a rate of its own: the line, and the rate along it,
    // or else a limit of the surface's parameters that the edge runs along.
    let along = Along::of(samples, target * STRAIGHT_FRACTION)
        .or_else(|| Along::bound(track, samples, options));
    // Exactly, where the edge's own angle, or its own `u`, takes it along each knot span of the
    // surface at a linear fractional rate, as along a rational arc or line.
    if let Some(exact) = along.as_ref().and_then(|along| {
        turning(
            track,
            along,
            frequency(track.edge.geometry).unwrap_or(0.),
            samples,
            observed_gap,
        )
        .and_then(accepted)
    }) {
        return Ok(exact);
    }
    if let Some(omega) = frequency(track.edge.geometry) {
        // The simpler shape is chosen by its distance in the surface's parameters, which can be
        // shorter than in space, so where it misses, the sinusoid itself is tried.
        if let Ok((sinusoid, isometry)) = Sinusoid::fit(omega, &local_points, target)
            && let Some(found) = [
                golf_spaces::Rigid::new(isometry)
                    .ok()
                    .and_then(|placement| sinusoid.simplified(&placement, &local_points, target)),
                Some((Curve::Sinusoid(sinusoid), isometry)),
            ]
            .into_iter()
            .flatten()
            .filter_map(|(curve, iso)| {
                crate::geometry::Pcurve::at_origin(curve, golf_spaces::Rigid::new(iso).ok()?, from)
                    .ok()
            })
            .find_map(accepted)
        {
            return Ok(found);
        }
    }
    if let Some(along) = &along {
        let strict = FitOptions {
            keep_best: false,
            ..*options
        };
        if let Ok(fitted) = cubic(
            track,
            &strict,
            turns,
            Target::Along(along),
            samples,
            observed_gap,
        ) {
            return Ok(fitted);
        }
    }
    // On a cylinder, `v` is the height, which is the edge's own, so only `u` is fitted. A cone's
    // nearest point to an edge a little off it is at another height, so a cone is left out.
    if let Some((height_map, seg_breaks)) =
        height(track.surface, track.isometry, &track.edge, track.range)
    {
        // Exactly, where each span of the edge is a rational quadratic arc about the axis.
        if let Some(exact) =
            angle(track, &height_map, &seg_breaks, samples, observed_gap).and_then(accepted)
        {
            return Ok(exact);
        }
        let strict = FitOptions {
            keep_best: false,
            ..*options
        };
        if let Ok(fitted) = cubic(
            track,
            &strict,
            turns,
            Target::Height(&height_map),
            samples,
            observed_gap,
        ) {
            return Ok(fitted);
        }
    }
    cubic(track, options, turns, Target::Free, samples, observed_gap)
}

/// Extracts `nurbs` over `[from, to]` and reparameterizes its domain to `[0, to - from]`.
fn nurbs_segment_over(
    nurbs: &crate::nurbs::NurbsCurve<Vector3>,
    from: f64,
    to: f64,
) -> Option<crate::nurbs::NurbsCurve<Vector3>> {
    let (min, max) = nurbs.domain();
    let len = to - from;
    if !(from.is_finite() && to.is_finite() && len > 0.) {
        return None;
    }
    let seg = if !nurbs.knots().is_closed() {
        if from == min && to == max && min == 0. {
            return Some(nurbs.clone());
        }
        let a = from.clamp(min, max);
        let b = to.clamp(min, max);
        if a >= b {
            return None;
        }
        nurbs.segment(a, b).ok()?
    } else {
        let period = max - min;
        if !(period.is_finite() && period > 0.) {
            return None;
        }
        if len > period + rounding::period_margin(from, to, period) {
            return None;
        }
        if from == min && to == max && min == 0. {
            return Some(nurbs.clone());
        }
        let a = nurbs.knots().wrap(from)?;
        let full_turn = rounding::is_whole_period(from, to, period);
        if full_turn {
            nurbs.segment(a, a).ok()?
        } else {
            let b = nurbs.knots().wrap(to)?;
            if a == b {
                return None;
            }
            nurbs.segment(a, b).ok()?
        }
    };
    seg.reparameterized(0., len).ok()
}

/// Height along a cylinder's axis for a NURBS `edge` over `range`, plus local breakpoints.
fn height(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: &PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
) -> Option<(Map, Vec<f64>)> {
    let (Surface::Cylinder(_), Curve::Nurbs(nurbs)) = (surface, edge.geometry) else {
        return None;
    };
    let seg = nurbs_segment_over(nurbs.nurbs(), range.0.0, range.1.0)?;
    let to_surface = isometry.inverse().ok()?.compose(edge.isometry).ok()?;
    let heights = seg
        .homogeneous()
        .iter()
        .map(|h| Homogeneous::new(Vector1::new((to_surface * h.point()).z), h.weight))
        .collect();
    let height = crate::nurbs::NurbsCurve::from_homogeneous(seg.knots().clone(), heights).ok()?;
    let breaks = seg.knots().breakpoints().collect_vec();
    Some((Map::nurbs(height).ok()?, breaks))
}

/// Cylinder pcurve for a NURBS edge over `track.range` with `height` as `v` and an [`Angle`] `u`.
fn angle(
    track: &Track,
    height: &Map,
    local_breaks: &[f64],
    seed: &[Sample],
    observed_gap: &std::cell::Cell<f64>,
) -> Option<Pcurve> {
    let (Surface::Cylinder(cylinder), Curve::Nurbs(_)) = (track.surface, track.edge.geometry)
    else {
        return None;
    };
    let origin = track.from();
    let params = local_breaks
        .iter()
        .array_windows()
        .flat_map(|[&a, &b]| {
            (0..=TURNING_STEPS)
                .map(move |i| Umm(origin + a + (b - a) * i as f64 / TURNING_STEPS as f64))
        })
        .collect_vec();
    let samples = track
        .samples_seeded(&params, seed, Some(observed_gap))
        .ok()?;
    let pieces = samples
        .chunks(TURNING_STEPS + 1)
        .zip(local_breaks.iter().array_windows())
        .map(|(piece, [&a, &b])| {
            let points = piece
                .iter()
                .map(|s| (s.t.0 - origin, s.uv.u()))
                .collect_vec();
            Angle::fit_piece(cylinder.radius(), a, b, &points)
        })
        .collect::<Option<Vec<_>>>()?;
    let u = Map::Angle(Angle::new(cylinder.radius(), local_breaks.to_vec(), pieces).ok()?);
    let coordinates = Coordinates::new(vec![u, height.clone()]).ok()?;
    crate::geometry::Pcurve::at_origin(
        Curve::Coordinates(coordinates),
        golf_spaces::Rigid::IDENTITY,
        origin,
    )
    .ok()
}

/// What a cubic is fitted as.
#[derive(Clone, Copy)]
enum Target<'a> {
    /// The pcurve itself.
    Free,
    /// The rate along a line.
    Along(&'a Along),
    /// `u`, with `v` the given map.
    Height(&'a Map),
}

/// The pcurve `along` a line of a NURBS surface's parameter, at the rate a [`Turning`] map in
/// pieces between the surface's knots gives, where the edge turns at `omega`, or at its own `u`
/// where that is zero. Where the edge does not run so, the result is wrong and the caller's check
/// rejects it.
fn turning(
    track: &Track,
    along: &Along,
    omega: f64,
    seed: &[Sample],
    observed_gap: &std::cell::Cell<f64>,
) -> Option<crate::geometry::Pcurve> {
    let Surface::Nurbs(nurbs) = track.surface else {
        return None;
    };
    let direction = along.placed.rotation() * Vector2::X;
    let axis = match (direction.x.abs() <= ISOLINE, direction.y.abs() <= ISOLINE) {
        (false, true) => 0,
        (true, false) => 1,
        _ => return None,
    };
    let knots = match axis {
        0 => nurbs.nurbs().u_knots(),
        _ => nurbs.nurbs().v_knots(),
    }
    .breakpoints()
    .collect_vec();
    let start = UVmm(along.placed * Point2::ZERO);
    let end = UVmm(along.placed * Point2::new(along.line.length(), 0.));
    let (low, high) = (
        start.0[axis].min(end.0[axis]),
        start.0[axis].max(end.0[axis]),
    );
    // The knots inside the line, in each period it crosses.
    let period = track.surface.periods()[axis];
    let turns = period.map_or(0..=0, |period| {
        let first = ((low - knots[knots.len() - 1]) / period).floor() as i64;
        let last = ((high - knots[0]) / period).ceil() as i64;
        first..=last
    });
    let (from, to) = (track.from(), track.to());
    let len = to - from;
    let edge_period = track.edge.geometry.period();
    let mut breaks = Vec::new();
    for turn in turns {
        let shift = period.map_or(0., |period| turn as f64 * period);
        for &knot in &knots {
            let k = knot + shift;
            if !(low < k && k < high) {
                continue;
            }
            // Bracket `k` in `seed` so periodic edge projections lift cleanly into `(from, to)`.
            // Count an exact hit on a shared interior sample once rather than twice.
            let mut bracket_hint = None;
            for (idx, [sa, sb]) in seed.array_windows().enumerate() {
                let (va, vb) = (sa.uv.0[axis], sb.uv.0[axis]);
                let hint = if (va < k && k < vb) || (vb < k && k < va) {
                    let frac = ((k - va) / (vb - va)).clamp(0., 1.);
                    Some(sa.t.0 + (sb.t.0 - sa.t.0) * frac)
                } else if vb == k && va != k {
                    Some(sb.t.0)
                } else if idx == 0 && va == k && vb != k {
                    Some(sa.t.0)
                } else {
                    None
                };
                if let Some(hint) = hint
                    && bracket_hint.replace(hint).is_some()
                {
                    // Multiple crossings of the same surface knot: skip turning specialization.
                    return None;
                }
            }
            let Some(t_hint) = bracket_hint else {
                continue;
            };
            let mut uv = start;
            uv.0[axis] = k;
            let point = track.isometry * track.surface.point(uv);
            let Ok(projected) = fit_projection(
                track.edge.project_for(
                    &point,
                    Some(Umm(t_hint)),
                    ProjectionRequest::Foot(track.tolerance),
                ),
                || track.edge.project(&point, Some(Umm(t_hint))),
            ) else {
                continue;
            };
            let t = match edge_period {
                Some(ep) => projected.nearest_period(Umm(t_hint), ep).0,
                None => projected.0,
            };
            if from < t && t < to {
                breaks.push(t);
            }
        }
    }
    // A NURBS edge's own rate can change form at its knots (including wrapped periods).
    if let Curve::Nurbs(c) = track.edge.geometry {
        breaks.extend(nurbs_breakpoints_in(c, from, to));
    }
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    let edge_breaks = [from].into_iter().chain(breaks).chain([to]).collect_vec();
    let mut local_breaks = edge_breaks.iter().map(|&t| t - from).collect_vec();
    local_breaks[0] = 0.;
    if let Some(last) = local_breaks.last_mut() {
        *last = len;
    }
    if !local_breaks.iter().array_windows().all(|[a, b]| a < b) {
        return None;
    }
    let params = edge_breaks
        .iter()
        .array_windows()
        .flat_map(|[&a, &b]| {
            (0..=TURNING_STEPS).map(move |i| Umm(a + (b - a) * i as f64 / TURNING_STEPS as f64))
        })
        .collect_vec();
    let samples = track
        .samples_seeded(&params, seed, Some(observed_gap))
        .ok()?;
    let pieces = samples
        .chunks(TURNING_STEPS + 1)
        .zip(local_breaks.iter().array_windows())
        .map(|(piece, [&a, &b])| {
            let points = piece
                .iter()
                .map(|s| (s.t.0 - from, along.at(s.uv)))
                .collect_vec();
            let middle = (a + b) / 2.;
            let offset = match omega {
                0. => middle,
                omega => omega * middle,
            };
            Turning::fit_piece(omega, offset, &points)
        })
        .collect::<Option<Vec<_>>>()?;
    let map = Turning::new(omega, local_breaks, pieces).ok()?;
    crate::geometry::Pcurve::at_origin(
        Curve::Mapped(Mapped::turning(Curve::Line(along.line), map).ok()?),
        along.placed,
        from,
    )
    .ok()
}

/// How nearly a line in a surface's parameters must run along one of them to be along it.
const ISOLINE: f64 = 1e-9;
/// How near a limit of a surface's parameters an edge's nearest point is on it: the search for it
/// stops at the limit.
const ON_LIMIT: f64 = 1e-12;
/// How many equal steps along each piece of a [`Turning`] or [`Angle`] map it is fitted at.
const TURNING_STEPS: usize = 8;

/// A straight line in a surface's parameters that samples run along in one direction.
struct Along {
    line: Line,
    /// From the line's standard position to the surface's parameters.
    placed: golf_spaces::Rigid<Isometry<2>>,
    /// Whether the line is a limit of the surface's parameters.
    bound: bool,
}

impl Along {
    /// The line from the first of `samples` to the last, where every one is within `within` of it
    /// and each is further along it than the one before.
    fn of(samples: &[Sample], within: f64) -> Option<Self> {
        let (first, last) = (samples.first()?, samples.last()?);
        let line = Line::new((last.uv - first.uv).length()).ok()?;
        let placed = golf_spaces::Rigid::new(towards(first.uv.0, last.uv.0)).ok()?;
        let local = samples
            .iter()
            .map(|s| placed.inverse_transform_point(s.uv.0))
            .collect_vec();
        let straight = local.iter().all(|p| p.y.abs() <= within)
            && local.iter().array_windows().all(|[a, b]| a.x < b.x);
        straight.then_some(Self {
            line,
            placed,
            bound: false,
        })
    }

    /// The limit of a NURBS surface's parameters that the edge reaches and runs along within the
    /// input uncertainty, from the first of `samples` moved onto it to the last.
    fn bound(track: &Track, samples: &[Sample], options: &FitOptions) -> Option<Self> {
        let Surface::Nurbs(nurbs) = track.surface else {
            return None;
        };
        if !samples.iter().all(|s| options.holds(s.gap)) {
            return None;
        }
        let (low, high) = nurbs.nurbs().domain();
        let periods = track.surface.periods();
        let (first, last) = (samples.first()?, samples.last()?);
        (0..2)
            .filter(|&axis| periods[axis].is_none())
            .flat_map(|axis| [(axis, low[axis]), (axis, high[axis])])
            .find_map(|(axis, limit)| {
                let onto = |s: &Sample| {
                    let mut uv = s.uv;
                    uv.0[axis] = limit;
                    uv
                };
                // Where the edge passes outside the surface, its nearest points stop at the limit.
                let reaches = samples
                    .iter()
                    .any(|s| (s.uv.0[axis] - limit).abs() <= ON_LIMIT);
                let near = samples.iter().all(|s| {
                    (track.surface.point(onto(s)) - track.local(s.t)).length() - s.gap
                        <= options.beyond_gap()
                });
                let (start, end) = (onto(first), onto(last));
                let line = Line::new((end.0 - start.0).length()).ok()?;
                let placed = golf_spaces::Rigid::new(towards(start.0, end.0)).ok()?;
                // A sample at a side the surface collapses to a point moves onto the line too.
                let onward = samples
                    .iter()
                    .map(|s| placed.inverse_transform_point(onto(s).0).x)
                    .array_windows()
                    .all(|[a, b]| a <= b);
                (reaches && near && onward).then_some(Self {
                    line,
                    placed,
                    bound: true,
                })
            })
    }

    /// How far along the line `uv` is.
    fn at(&self, uv: UVmm) -> f64 {
        self.placed.inverse_transform_point(uv.0).x
    }
}

/// The rate, in radians per unit of `u`, at which `curve` turns, where it turns at a steady one.
/// Its pcurve on a surface of revolution can then be a [`Sinusoid`] at that rate.
fn frequency(curve: &Curve<Vector3>) -> Option<f64> {
    match curve {
        Curve::Circle(c) => Some(1. / c.radius()),
        Curve::Ellipse(c) => Some(1. / c.scale()),
        Curve::Sinusoid(c) => (c.omega() > 0.).then(|| c.omega()),
        Curve::Line(_)
        | Curve::Spiral(_)
        | Curve::Nurbs(_)
        | Curve::Mapped(_)
        | Curve::Coordinates(_)
        | Curve::Polyline(_) => None,
    }
}

/// One point of an edge, with its nearest point on the surface.
#[derive(Clone, Copy, Debug)]
pub(in crate::geometry) struct Sample {
    pub(in crate::geometry) t: Umm,
    pub(in crate::geometry) uv: UVmm,
    /// In the surface's standard position.
    pub(in crate::geometry) foot: Point3,
    /// From the edge to `foot`.
    pub(in crate::geometry) gap: f64,
}

impl Sample {
    /// Whether a periodic parameter moves more than a quarter of its period from `self` to
    /// `other`, which leaves it unclear which period `other` is in.
    pub(in crate::geometry) fn far_from(&self, other: &Sample, periods: [Option<f64>; 2]) -> bool {
        uv_step_far(self.uv, other.uv, periods)
    }
}

pub(in crate::geometry) fn interpolate_uv(seed: &[Sample], t: f64) -> Option<UVmm> {
    seeded_hint_and_span(seed, t).map(|(uv, _)| uv)
}

pub(super) fn seeded_hint_and_span(seed: &[Sample], t: f64) -> Option<(UVmm, f64)> {
    let first = seed.first()?;
    if t <= first.t.0 {
        return Some((first.uv, (first.t.0 - t).abs()));
    }
    let last = seed.last()?;
    if t >= last.t.0 {
        return Some((last.uv, (t - last.t.0).abs()));
    }
    let idx = seed.partition_point(|s| s.t.0 < t);
    if seed[idx].t.0 == t {
        return Some((seed[idx].uv, 0.));
    }
    let (a, b) = (seed[idx - 1], seed[idx]);
    let span = b.t.0 - a.t.0;
    let alpha = (t - a.t.0) / span;
    Some((UVmm(a.uv.0.lerp(b.uv.0, alpha)), span))
}

/// An edge and the surface it is fitted to.
struct Track<'a> {
    surface: &'a Surface,
    isometry: &'a golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'a, Curve<Vector3>>,
    range: (Umm, Umm),
    /// What the fit is to come within, which the edge's nearest points need be found no closer
    /// than.
    tolerance: f64,
}

fn fit_projection<T>(
    requested: Result<T, ProjectError>,
    fallback: impl FnOnce() -> Result<T, ProjectError>,
) -> Result<T, ProjectError> {
    match requested {
        Err(ProjectError::Unsettled) => fallback(),
        result => result,
    }
}

impl Track<'_> {
    fn from(&self) -> f64 {
        self.range.0.0
    }

    fn to(&self) -> f64 {
        self.range.1.0
    }

    fn length(&self) -> f64 {
        self.range.1.0 - self.range.0.0
    }

    /// The edge's point at `t`, in the surface's standard position.
    fn local(&self, t: Umm) -> Point3 {
        self.isometry.inverse_transform_point(self.edge.point(t))
    }

    fn requested_foot(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        need: f64,
    ) -> Result<UVmm, ProjectError> {
        let request = ProjectionRequest::Foot(need);
        // A NURBS is searched from the hint alone where there is one. Without one, the point
        // reached from a leaf's seed can be farther than another point of that leaf.
        match self.surface {
            Surface::Nurbs(s) if hint.is_some() => s.project_near_for(p, hint, request),
            surface => surface.project_for(p, hint, request),
        }
    }

    /// The parameters of the surface's point nearest `p`, the copy by whole periods nearest
    /// `hint` where there is one.
    fn project(&self, p: &Point3, hint: Option<UVmm>) -> Result<UVmm, FitError> {
        fit_projection(self.requested_foot(p, hint, self.tolerance), || {
            self.surface.project_within(p, hint, self.tolerance)
        })
        .map_err(|_| FitError::Ambiguous)
    }

    fn refined(&self, p: &Point3, hint: UVmm, need: f64, tolerance: f64) -> Result<UVmm, FitError> {
        fit_projection(self.requested_foot(p, Some(hint), need), || {
            self.surface.refine_from(p, hint, tolerance)
        })
        .map_err(|_| FitError::Ambiguous)
    }

    /// The edge's nearest point on the surface at `t`, at `uv`.
    fn sample(&self, t: Umm, uv: UVmm) -> Sample {
        let foot = self.surface.point(uv);
        Sample {
            t,
            uv,
            foot,
            gap: (foot - self.local(t)).length(),
        }
    }

    /// The parameters of the edge's nearest points on the surface at the first of `params`, which
    /// increase, up to the first away from where the surface collapses to a point, which its own
    /// projection decides; each before it is decided by the one after, as at a pole any value of
    /// one parameter is nearest.
    fn start(&self, params: &[Umm]) -> Result<Vec<UVmm>, FitError> {
        let collapsed = self.surface.singular_points(self.tolerance);
        let unique = |uv: UVmm| {
            let p = self.surface.point(uv);
            collapsed.iter().all(|c| (c - p).length() > self.tolerance)
        };
        let mut any = None;
        let (first, uv) = params
            .iter()
            .enumerate()
            .filter_map(|(i, &t)| self.project(&self.local(t), None).ok().map(|uv| (i, uv)))
            .find(|&(i, uv)| {
                any.get_or_insert((i, uv));
                unique(uv)
            })
            .or(any)
            .ok_or(FitError::Ambiguous)?;
        let mut uvs = params[..first]
            .iter()
            .rev()
            .try_fold(vec![uv], |mut uvs, &t| {
                let hint = uvs.last().copied();
                uvs.push(self.project(&self.local(t), hint)?);
                Ok::<_, FitError>(uvs)
            })?;
        uvs.reverse();
        Ok(uvs)
    }

    /// The edge's nearest points on the surface at `params`, which increase. Each periodic
    /// parameter runs on from one sample to the next without jumping by a period.
    fn samples(&self, params: &[Umm]) -> Result<Vec<Sample>, FitError> {
        self.samples_recording(params, None)
    }

    fn samples_recording(
        &self,
        params: &[Umm],
        observed_gap: Option<&std::cell::Cell<f64>>,
    ) -> Result<Vec<Sample>, FitError> {
        let make = |t: Umm, uv: UVmm| {
            let s = self.sample(t, uv);
            if let Some(cell) = observed_gap {
                record_gap(cell, s.gap);
            }
            s
        };
        let start = self.start(params)?;
        let initial = params
            .iter()
            .zip(start)
            .map(|(&t, uv)| make(t, uv))
            .collect_vec();
        params[initial.len()..]
            .iter()
            .try_fold(initial, |mut out, &t| {
                let hint = out.last().map(|s| s.uv);
                let uv = self.project(&self.local(t), hint)?;
                out.push(make(t, uv));
                Ok(out)
            })
    }

    /// Like [`Self::samples`], keeping every sample in the periodic sheet of `seed` and recording
    /// each measured gap as it is produced.
    fn samples_seeded(
        &self,
        params: &[Umm],
        seed: &[Sample],
        observed_gap: Option<&std::cell::Cell<f64>>,
    ) -> Result<Vec<Sample>, FitError> {
        if seed.is_empty() {
            return self.samples_recording(params, observed_gap);
        }
        let mut out = Vec::with_capacity(params.len());
        let mut previous: Option<Sample> = None;
        for &t in params {
            if let Ok(idx) = seed.binary_search_by(|s| s.t.0.total_cmp(&t.0)) {
                let s = seed[idx];
                if let Some(cell) = observed_gap {
                    record_gap(cell, s.gap);
                }
                out.push(s);
                previous = Some(s);
                continue;
            }
            let hint = match (previous, seeded_hint_and_span(seed, t.0)) {
                (Some(prev), Some((_, bracket))) if (t.0 - prev.t.0).abs() < bracket => prev.uv,
                (_, Some((sh, _))) => sh,
                (Some(prev), None) => prev.uv,
                (None, None) => return self.samples_recording(params, observed_gap),
            };
            let uv = self.project(&self.local(t), Some(hint))?;
            let s = self.sample(t, uv);
            if let Some(cell) = observed_gap {
                record_gap(cell, s.gap);
            }
            out.push(s);
            previous = Some(s);
        }
        Ok(out)
    }

    /// Per-sample pcurve errors, `previous` errors, excess beyond gap, and the largest gap
    /// measured at the verification midpoints between consecutive samples.
    fn errors(
        &self,
        pcurve: &crate::geometry::Pcurve,
        samples: &[Sample],
        previous: Option<&Fitted>,
    ) -> (Vec<f64>, Vec<f64>, Vec<f64>, f64) {
        // From the pcurve's point at `t` to the foot, beyond the gap to the edge's point, and the
        // measured gap itself.
        let misses = |t: Umm, foot: Point3, edge: Point3| {
            let on = self.surface.point(pcurve.point(t));
            let gap = (foot - edge).length();
            [(on - foot).length(), (on - edge).length() - gap, gap]
        };
        let miss = |uv: UVmm, foot: Point3| (self.surface.point(uv) - foot).length();
        let (errors, old_errors, excesses, mid_gaps): (Vec<_>, Vec<_>, Vec<_>, Vec<_>) = samples
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let between = samples.get(i + 1).map_or([0.; 4], |next| {
                    let t = Umm((s.t.0 + next.t.0) / 2.);
                    let edge = self.local(t);
                    // The samples either side were found with the whole surface searched, so the
                    // edge's nearest point between them is beside their middle.
                    let middle = UVmm((s.uv.0 + next.uv.0) / 2.);
                    self.refined(&edge, middle, self.tolerance, self.tolerance)
                        .map_or([f64::NAN, f64::NAN, f64::NAN, 0.], |nearest| {
                            let foot = self.surface.point(nearest);
                            let [error, excess, gap] = misses(t, foot, edge);
                            [
                                error,
                                previous.map_or(0., |old| miss(old.point(t), foot)),
                                excess,
                                gap,
                            ]
                        })
                });
                let [error, excess, _] = misses(s.t, s.foot, self.local(s.t));
                (
                    largest([error, between[0]].into_iter()),
                    largest(
                        [
                            previous.map_or(0., |old| miss(old.point(s.t), s.foot)),
                            between[1],
                        ]
                        .into_iter(),
                    ),
                    largest([excess, between[2]].into_iter()),
                    between[3],
                )
            })
            .multiunzip();
        (errors, old_errors, excesses, largest(mid_gaps.into_iter()))
    }
}

impl Fitted {
    /// The pcurve's point at the edge's parameter `u`.
    pub fn point(&self, u: Umm) -> UVmm {
        self.pcurve.point(u)
    }

    fn from_pcurve(
        pcurve: crate::geometry::Pcurve,
        errors: &[f64],
        samples: &[Sample],
        mid_gap: f64,
    ) -> Self {
        Self {
            method: None,
            pcurve,
            error: largest(errors.iter().copied()),
            gap: largest(samples.iter().map(|s| s.gap).chain([mid_gap])),
            converged: true,
            target_met: true,
        }
    }
}

/// A fit, and the furthest it was found from the edge beyond the edge's gap from the surface.
#[derive(Debug)]
struct Checked {
    fitted: Fitted,
    excess: f64,
}

/// Records a finite measured gap into `cell`, keeping the largest observed.
pub(super) fn record_gap(cell: &std::cell::Cell<f64>, gap: f64) {
    if gap.is_finite() {
        cell.set(largest([cell.get(), gap].into_iter()));
    }
}

/// The largest of `values`, or NaN where one is NaN.
pub(in crate::geometry) fn largest(values: impl Iterator<Item = f64>) -> f64 {
    values.fold(0., |max, v| match v.is_nan() || v > max {
        true => v,
        false => max,
    })
}

/// The frame at `from` with its x axis towards `to`.
fn towards(from: Point2, to: Point2) -> Isometry<2> {
    let direction = to - from;
    Isometry2::from_parts(from, real::rotation2(real::atan2(direction.y, direction.x)))
}

/// The straight pcurves from the first sample to the last: a line, which runs at one unit of
/// parameter per unit of `u`, and a degree 1 NURBS, which runs at any steady rate.
fn straight(samples: &[Sample]) -> Result<Vec<crate::geometry::Pcurve>, FitError> {
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        return Ok(Vec::new());
    };
    let origin = first.t.0;
    let span = last.t.0 - origin;
    let line = crate::geometry::Pcurve::at_origin(
        Curve::Line(Line::new(span)?),
        golf_spaces::Rigid::new(towards(first.uv.0, last.uv.0)).map_err(GeometryError::from)?,
        origin,
    )?;
    let knots = KnotVector::new(vec![0., 0., span, span], 1, false)?;
    let points = vec![first.uv.0, last.uv.0];
    let linear = NurbsCurve::new(crate::nurbs::NurbsCurve::new(knots, points, None)?)?;
    let nurbs = crate::geometry::Pcurve::at_origin(
        Curve::Nurbs(linear),
        golf_spaces::Rigid::IDENTITY,
        origin,
    )?;
    Ok(vec![line, nurbs])
}

/// The exact pcurve of `edge` on `surface`, which `isometry` places in the edge's frame, where
/// `exact` finds one within `tolerance` of the edge at the points it is checked at. It is the
/// pcurve [`fit_pcurve`] tries first, for construction to give where it knows the edge's shape.
pub fn exact_pcurve(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    tolerance: f64,
) -> Result<Option<Fitted>, FitError> {
    exact_range_unchecked(
        surface,
        isometry,
        edge,
        (Umm(0.), Umm(edge.span())),
        tolerance,
    )
}

/// [`exact_pcurve`] restricted to `range` of `edge`'s `u`, validated by
/// [`check_parameter_range`](crate::geometry::check_parameter_range).
pub fn exact_pcurve_range(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    tolerance: f64,
) -> Result<Option<Fitted>, FitError> {
    check_parameter_range(edge.span(), edge.geometry.period(), range)?;
    exact_range_unchecked(surface, isometry, edge, range, tolerance)
}

fn exact_range_unchecked(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    tolerance: f64,
) -> Result<Option<Fitted>, FitError> {
    let options = FitOptions {
        tolerance,
        ..Default::default()
    };
    let initial_tol = tolerance.max(least_tolerance(&edge, isometry, range, &[]));
    if exact(surface, isometry, &edge, range, initial_tol).is_none() {
        return Ok(None);
    }
    let sampled = match sample_range_unwrapped(surface, isometry, edge, range, &options) {
        Ok(sampled) => sampled,
        Err(FitError::Ambiguous) => return Ok(None),
        Err(err) => return Err(err),
    };
    let env = FitEnv::new(surface, isometry, edge, range, &sampled.samples, &options);
    let from = env.track.from();
    let local_points = sampled
        .samples
        .iter()
        .map(|s| (s.t.0 - from, s.uv.0))
        .collect_vec();
    let Some(pcurve) = exact_candidate(&env.track, &sampled.samples, &local_points) else {
        return Ok(None);
    };
    let target = env.options.target() * CHECKED_FRACTION;
    let screen = env.check(pcurve, &sampled.samples);
    if screen.fitted.error > target {
        return Ok(None);
    }
    let verified = env.verify(screen.fitted.pcurve, &sampled.samples);
    Ok((verified.fitted.error <= target).then(|| env.finish(verified.fitted)))
}

/// The least tolerance for fitting `edge` over `range`: the rounding floor of sampled points and
/// both frames' origins.
fn least_tolerance(
    edge: &PlacedRef<'_, Curve<Vector3>>,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    range: (Umm, Umm),
    samples: &[Sample],
) -> f64 {
    let (from, to) = range;
    let mid = Umm((from.0 + to.0) / 2.);
    let base = [
        edge.point(from),
        edge.point(mid),
        edge.point(to),
        edge.isometry.translation(),
        isometry.translation(),
    ]
    .iter()
    .map(|p| p.length())
    .fold(0., f64::max);
    let sampled = samples
        .iter()
        .flat_map(|s| [s.foot, isometry.inverse_transform_point(edge.point(s.t))])
        .map(|p| p.length())
        .fold(0., f64::max);
    rounding::floor(base.max(sampled))
}

fn exact_candidate(
    track: &Track<'_>,
    samples: &[Sample],
    local_points: &[(f64, Point2)],
) -> Option<Pcurve> {
    let from = track.from();
    let (pcurve, isometry) = exact(
        track.surface,
        track.isometry,
        &track.edge,
        track.range,
        track.tolerance,
    )
    .map(|found| in_period(found, samples[0].uv, track.surface.periods()))
    .map(|(pcurve, isometry)| match &pcurve {
        Curve::Sinusoid(c) => golf_spaces::Rigid::new(isometry)
            .ok()
            .and_then(|placement| {
                c.simplified(&placement, local_points, track.tolerance * CHECKED_FRACTION)
            })
            .unwrap_or((pcurve, isometry)),
        _ => (pcurve, isometry),
    })?;
    let isometry = golf_spaces::Rigid::new(isometry).ok()?;
    Pcurve::at_origin(pcurve, isometry, from).ok()
}

/// The exact pcurve of `edge` over `range` on `surface`, in local parameter `s = u - from`
/// spanning `[0, to - from]`.
fn exact(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: &PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    tolerance: f64,
) -> Option<(Curve<Vector2>, Isometry<2>)> {
    // `u` per radian round the axis.
    let u_scale = match surface {
        Surface::Plane(_) => return on_plane(surface, isometry, edge, range),
        Surface::Extrusion(_)
        | Surface::Nurbs(_)
        | Surface::Loft(_)
        | Surface::Sweep(_)
        | Surface::Offset(_)
        | Surface::Mesh(_) => return None,
        Surface::Cylinder(s) => s.radius(),
        Surface::Cone(s) => s.u_scale(),
        Surface::Sphere(s) => s.radius(),
        Surface::Torus(s) => s.major_radius(),
        Surface::Revolution(s) => s.u_scale(),
    };
    let (from, to) = (range.0.0, range.1.0);
    let len = to - from;
    // `c + d·s + a·cos ωs + b·sin ωs` in the surface's standard position for `s = u - from`.
    let wave = edge.geometry.sinusoid()?;
    let to_surface = isometry.inverse().ok()?.compose(edge.isometry).ok()?;
    let [d, a0, b0] = [wave.d(), wave.a(), wave.b()].map(|v| to_surface.rotation() * v);
    let omega = wave.omega();
    let (sin_f, cos_f) = real::sin_cos(omega * from);
    let c = to_surface.translation() + d * from;
    let a = a0 * cos_f + b0 * sin_f;
    let b = b0 * cos_f - a0 * sin_f;
    // A curve that turns round the axis at one distance from it has waves across the axis that
    // trace a circle. One in a plane through the axis has them along one line.
    let across = a.truncate().perp_dot(b.truncate());
    let turns = omega > 0.
        && across.abs() > (a.truncate().length_squared() + b.truncate().length_squared()) / 4.;
    let (start, turning, v) = match turns {
        true => {
            let reach = (a.truncate().length() + b.truncate().length()) / 2.;
            let v = match surface {
                Surface::Sphere(s) => Wave::fixed(s.radius() * real::atan2(c.z, reach)),
                Surface::Torus(s) => {
                    Wave::fixed(s.minor_radius() * real::atan2(c.z, reach - s.major_radius()))
                }
                // Where its profile is at that distance from the axis and that height.
                Surface::Revolution(_) => {
                    let point = Point3::new(reach, 0., c.z);
                    let uv = fit_projection(
                        surface.project_for(&point, None, ProjectionRequest::Foot(tolerance)),
                        || surface.project(&point, None),
                    )
                    .ok()?;
                    Wave::fixed(uv.v())
                }
                _ => Wave::new(c.z, d.z, [a.z, b.z]),
            };
            (real::atan2(a.y, a.x), across.signum() * omega, v)
        }
        false => {
            // The plane is the one through the middle of the range.
            let middle = len / 2.;
            let (sin, cos) = real::sin_cos(omega * middle);
            let radial_scale = rounding::size_of([c, d * middle, a, b]);
            let side = (c + d * middle + a * cos + b * sin)
                .truncate()
                .try_normalize_over(rounding::of(radial_scale))?;
            // Out from the axis, and up it.
            let flat = |v: Vector3| Vector2::new(v.truncate().dot(side), v.z);
            let (c, a, b) = (flat(c), flat(a), flat(b));
            let v = match surface {
                Surface::Sphere(s) => Wave::round(Vector2::ZERO, s.radius(), c, a, b, omega)?,
                Surface::Torus(s) => Wave::round(
                    Vector2::new(s.major_radius(), 0.),
                    s.minor_radius(),
                    c,
                    a,
                    b,
                    omega,
                )?,
                // A profile has no steady rate along it.
                Surface::Revolution(_) => return None,
                _ => Wave::new(c.y, flat(d).y, [a.y, b.y]),
            };
            (real::atan2(side.y, side.x), 0., v)
        }
    };
    let sinusoid = Sinusoid::new(
        Vector2::new(u_scale * turning, v.rate),
        Vector2::new(0., v.waves[0]),
        Vector2::new(0., v.waves[1]),
        match v.waves {
            [0., 0.] => 0.,
            _ => omega,
        },
        len,
    )
    .ok()?;
    Some((
        Curve::Sinusoid(sinusoid),
        Isometry2::from_parts(Vector2::new(u_scale * start, v.at), Rotation2::IDENTITY),
    ))
}

/// `v` along an edge: `at + rate·u + waves[0]·cos ωu + waves[1]·sin ωu`.
struct Wave {
    at: f64,
    rate: f64,
    waves: [f64; 2],
}

impl Wave {
    fn new(at: f64, rate: f64, waves: [f64; 2]) -> Self {
        Self { at, rate, waves }
    }

    fn fixed(at: f64) -> Self {
        Self::new(at, 0., [0.; 2])
    }

    /// `v` as `scale` times the angle about `centre` of the circle `c + a·cos ωu + b·sin ωu`.
    fn round(
        centre: Vector2,
        scale: f64,
        c: Vector2,
        a: Vector2,
        b: Vector2,
        omega: f64,
    ) -> Option<Self> {
        if omega <= 0. {
            return None;
        }
        let first = c + a - centre;
        Some(Self::new(
            scale * real::atan2(first.y, first.x),
            scale * a.perp_dot(b).signum() * omega,
            [0.; 2],
        ))
    }
}

/// `found` moved by whole periods so that it starts in the period nearest `start`.
fn in_period(
    (pcurve, isometry): (Curve<Vector2>, Isometry<2>),
    start: UVmm,
    periods: [Option<f64>; 2],
) -> (Curve<Vector2>, Isometry<2>) {
    let moved = UVmm(isometry * pcurve.point(Umm(0.))).period_offset(start, periods);
    let isometry = Isometry2::from_parts(isometry.translation + moved, isometry.rotation);
    (pcurve, isometry)
}

/// Planar pcurve of `edge` over `range` in local parameter `s = u - from` on `[0, to - from]`.
fn on_plane(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edge: &PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
) -> Option<(Curve<Vector2>, Isometry<2>)> {
    if !matches!(surface, Surface::Plane(_)) {
        return None;
    }
    let (from, to) = (range.0.0, range.1.0);
    let len = to - from;
    let to_plane = isometry.inverse().ok()?.compose(edge.isometry).ok()?;
    let x = (to_plane.rotation() * Vector3::X).truncate();
    let placed = Isometry2::from_parts(
        to_plane.translation().truncate(),
        real::rotation2(real::atan2(x.y, x.x)),
    );
    // The edge's frame turns the plane over, which negates `θ` along an arc in the plane.
    let mirrored = (to_plane.rotation() * Vector3::Z).z < 0.;
    let flip = |angle: f64| match mirrored {
        true => -angle,
        false => angle,
    };
    match edge.geometry {
        Curve::Line(_) => {
            let start = (to_plane * edge.geometry.point(Umm(from))).truncate();
            Some((
                Curve::Line(Line::new(len).ok()?),
                Isometry2::from_parts(start, placed.rotation),
            ))
        }
        Curve::Circle(c) => {
            let way = flip(c.arc()).signum();
            let rotated = placed
                * Isometry2::from_parts(Vector2::ZERO, real::rotation2(way * from / c.radius()));
            Some((
                Curve::Circle(Circle::new(c.radius(), way * len).ok()?),
                rotated,
            ))
        }
        Curve::Ellipse(c) => {
            let way = flip(c.arc()).signum();
            let start = flip(c.start()) + way * from / c.scale();
            Some((
                Curve::Ellipse(Ellipse::new(c.x_radius(), c.y_radius(), start, way * len).ok()?),
                placed,
            ))
        }
        Curve::Sinusoid(c) => {
            let flat = |v: Vector3| (to_plane.rotation() * v).truncate();
            let [d, a0, b0] = [flat(c.d()), flat(c.a()), flat(c.b())];
            let (sin_f, cos_f) = real::sin_cos(c.omega() * from);
            let a = a0 * cos_f + b0 * sin_f;
            let b = b0 * cos_f - a0 * sin_f;
            let sinusoid = Sinusoid::new(d, a, b, c.omega(), len).ok()?;
            Some((
                Curve::Sinusoid(sinusoid),
                Isometry2::from_parts(
                    to_plane.translation().truncate() + d * from,
                    Rotation2::IDENTITY,
                ),
            ))
        }
        // An edge is not written so; its shape on its own would be.
        Curve::Mapped(_) | Curve::Coordinates(_) => None,
        // Fitted by the general path.
        Curve::Spiral(_) => None,
        Curve::Polyline(c) => {
            let span = c.span();
            let a = from.clamp(0., span);
            let b = to.clamp(0., span);
            if a >= b {
                return None;
            }
            let start_3d = c.point(Umm(a));
            let start_uv = (to_plane * start_3d).truncate();
            let rel_uv = |q: Point3| (to_plane.rotation() * (q - start_3d)).truncate();
            let mut params = vec![0.];
            let mut local_points = vec![Point2::ZERO];
            for (&q, &corner) in c.points().iter().zip(c.corners()) {
                if rounding::splits(corner, a, b) {
                    params.push(corner - from);
                    local_points.push(rel_uv(q));
                }
            }
            params.push(len);
            local_points.push(rel_uv(c.point(Umm(b))));
            let placed = Isometry2::from_translation(start_uv);
            let param_tol = rounding::of(rounding::range_size(from, to).max(len));
            let mut cumulative = 0.;
            let mut preserves_speed = true;
            for ([p0, p1], [t0, t1]) in local_points.array_windows().zip(params.array_windows()) {
                let seg = (*p1 - *p0).length();
                cumulative += seg;
                if seg <= 0.
                    || (seg - (*t1 - *t0)).abs() > param_tol
                    || (cumulative - *t1).abs() > param_tol
                {
                    preserves_speed = false;
                    break;
                }
            }
            if preserves_speed {
                Some((
                    Curve::Polyline(crate::geometry::Polyline::new(local_points).ok()?),
                    placed,
                ))
            } else {
                let knots = core::iter::once(0.)
                    .chain(params)
                    .chain(core::iter::once(len))
                    .collect_vec();
                let nurbs = crate::nurbs::NurbsCurve::new(
                    KnotVector::new(knots, 1, false).ok()?,
                    local_points,
                    None,
                )
                .ok()?;
                Some((Curve::Nurbs(NurbsCurve::new(nurbs).ok()?), placed))
            }
        }
        Curve::Nurbs(c) => {
            let seg = nurbs_segment_over(c.nurbs(), from, to)?;
            let (points, weights): (Vec<Point2>, Vec<f64>) = seg
                .homogeneous()
                .iter()
                .map(|h| ((to_plane * h.point()).truncate(), h.weight))
                .unzip();
            let nurbs =
                crate::nurbs::NurbsCurve::new(seg.knots().clone(), points, Some(weights)).ok()?;
            Some((
                Curve::Nurbs(NurbsCurve::new(nurbs).ok()?),
                Isometry2::IDENTITY,
            ))
        }
    }
}

/// A cubic, fitted as `target_shape`, within the tolerance at its samples. Where the
/// edge goes round `turns` times, no span starts more than two turns long.
fn cubic(
    track: &Track,
    options: &FitOptions,
    turns: Option<f64>,
    target_shape: Target,
    seed: &[Sample],
    observed_gap: &std::cell::Cell<f64>,
) -> Result<Fitted, FitError> {
    let target = options.target() * CHECKED_FRACTION;
    let allowance = options.allowance() * CHECKED_FRACTION;
    let periods = track.surface.periods();
    let (from, to) = (track.from(), track.to());
    let span = to - from;
    // Samples nearly a whole number of turns apart, and the points halfway between them, can
    // each be in the period nearest the one before and pass. A span of at most two turns keeps
    // its steps within a quarter of one.
    let first = turns.map_or(1, |turns| {
        ((turns / 2.).ceil() as usize).max(1).next_power_of_two()
    });
    let first = first.min(options.max_spans.max(1));
    let mut breaks = (0..first)
        .map(|i| from + span * i as f64 / first as f64)
        .chain([to])
        .collect_vec();
    let mut sampler = numerical::Sampler::new(track, options.sampling, seed, observed_gap);
    if options.sampling == FitSampling::Marching {
        // The fitted curve decides whether refinement below input uncertainty is worthwhile.
        breaks = sampler.march(&breaks, allowance, options.max_spans)?;
    }
    let mut error = f64::INFINITY;
    // For each span, the error of the span it was split from, and how many splits in a row up to
    // it left the error above `STALLED` of the one before.
    let mut history = vec![(f64::INFINITY, 0); breaks.len() - 1];
    let mut best: Option<Fitted> = None;
    let mut previous: Option<Fitted> = None;
    loop {
        let spans = breaks.len() - 1;
        let give_up = |best: Option<Fitted>, error: f64, gap: f64| match (
            options.keep_best,
            best.filter(|b| !b.error.is_nan()),
        ) {
            (true, Some(best)) => Ok(Fitted {
                gap: largest([best.gap, gap].into_iter()),
                converged: false,
                target_met: false,
                ..best
            }),
            _ => Err(FitError::NotConverged {
                tolerance: options.target(),
                spans,
                error,
            }),
        };
        // `STEPS_PER_SPAN` samples from the start of each span, then the end of the last.
        let params = breaks
            .iter()
            .array_windows()
            .flat_map(|[&a, &b]| {
                (0..STEPS_PER_SPAN)
                    .map(move |i| Umm(a + (b - a) * i as f64 / STEPS_PER_SPAN as f64))
            })
            .chain([Umm(to)])
            .collect_vec();
        if !params.iter().array_windows().all(|[a, b]| a < b) {
            return give_up(best, error, observed_gap.get());
        }
        let samples = sampler.samples(&params)?;
        let mut local_breaks = breaks.iter().map(|&t| t - from).collect_vec();
        local_breaks[0] = 0.;
        if let Some(last) = local_breaks.last_mut() {
            *last = span;
        }
        let mut local_points = samples
            .iter()
            .step_by(2)
            .map(|s| (s.t.0 - from, s.uv.0))
            .collect_vec();
        if let Some(first_pt) = local_points.first_mut() {
            first_pt.0 = 0.;
        }
        if let Some(last_pt) = local_points.last_mut() {
            last_pt.0 = span;
        }
        if !local_breaks.iter().array_windows().all(|[a, b]| a < b)
            || !local_points.iter().array_windows().all(|[a, b]| a.0 < b.0)
        {
            return give_up(best, error, observed_gap.get());
        }
        let (curve, isometry) = match (options.method, target_shape) {
            (FitMethod::Hermite, shape) => sampler.hermite(&samples, shape)?,
            (FitMethod::LeastSquares, Target::Along(along)) => {
                let rates = local_points
                    .iter()
                    .map(|&(t, uv)| (t, along.at(UVmm(uv))))
                    .collect_vec();
                let mapped = Mapped::fit(Curve::Line(along.line), &local_breaks, &rates)?;
                (Curve::Mapped(mapped), *along.placed.raw())
            }
            (FitMethod::LeastSquares, Target::Height(height)) => {
                let u = local_points.iter().map(|&(t, uv)| (t, uv.x)).collect_vec();
                let coordinates =
                    Coordinates::new(vec![Map::fit(&local_breaks, &u)?, height.clone()])?;
                (Curve::Coordinates(coordinates), Isometry2::IDENTITY)
            }
            (FitMethod::LeastSquares, Target::Free) => {
                NurbsCurve::fit_and_standardised(&local_breaks, &local_points)?
            }
        };
        let isometry = golf_spaces::Rigid::new(isometry).map_err(GeometryError::from)?;
        let pcurve = Pcurve::at_origin(curve, isometry, from)?;
        let (errors, old_errors, excesses, mid_gap) =
            track.errors(&pcurve, &samples, previous.as_ref());
        record_gap(observed_gap, mid_gap);
        let mut fitted = Fitted::from_pcurve(pcurve, &errors, &samples, observed_gap.get());
        record_gap(observed_gap, fitted.gap);
        fitted.gap = observed_gap.get();
        fitted.method = Some(options.method);
        error = fitted.error;

        // Refining the rate along a line cannot correct a bend away from that line, unless the
        // line is a limit of the surface that the edge passes inside of.
        if let Target::Along(along) = target_shape
            && !along.bound
            && samples.iter().any(|s| {
                along.placed.inverse_transform_point(s.uv.0).y.abs() > target * STRAIGHT_FRACTION
            })
        {
            return give_up(Some(fitted), error, observed_gap.get());
        }

        let unambiguous = !samples
            .iter()
            .array_windows()
            .any(|[a, b]| a.far_from(b, periods));
        if let Some(mut old) = previous.take() {
            old.error = largest(old_errors.iter().copied().chain([old.error]));
            old.gap = largest([old.gap, observed_gap.get()].into_iter());
            let useful = old.error - error >= options.target();
            if unambiguous && old.error <= allowance && !useful {
                old.target_met = old.error <= target;
                return Ok(old);
            }
        }

        // A span is split where it misses its target, or where its samples are too far apart to
        // tell which period each is in. Its target is raised to the edge's gap from the surface at
        // its samples, up to the allowance. Along a limit of the surface, a point is also within
        // where it is no further from the edge than the gap and that share of the allowance.
        let bound = matches!(target_shape, Target::Along(along) if along.bound);
        let missed = (0..spans)
            .map(|index| {
                let range = index * STEPS_PER_SPAN..=(index + 1) * STEPS_PER_SPAN;
                let gap = largest(samples[range.clone()].iter().map(|s| s.gap));
                let target = target.max((GAP_SHARE * gap * CHECKED_FRACTION).min(allowance));
                errors[range.clone()]
                    .iter()
                    .zip(&excesses[range])
                    .any(|(&e, &x)| {
                        let near = bound && options.holds(gap) && x <= options.beyond_gap();
                        e.is_nan() || (e > target && !near)
                    })
            })
            .collect_vec();
        let split = (0..spans)
            .map(|index| {
                missed[index]
                    || samples[index * STEPS_PER_SPAN..=(index + 1) * STEPS_PER_SPAN]
                        .iter()
                        .array_windows()
                        .any(|[a, b]| a.far_from(b, periods))
            })
            .collect_vec();
        let split_count = split.iter().filter(|&&s| s).count();
        if split_count == 0 {
            // Spans within a target the edge's gap raised are within the input uncertainty.
            fitted.target_met = fitted.error <= target;
            return Ok(fitted);
        }
        if unambiguous && error <= allowance {
            previous = Some(fitted.clone());
        }
        // Splitting a span of a smooth curve divides the error about sixteenfold once the spans
        // are short, a kink only halves it, and a jump leaves it. Where splits in a row leave it,
        // more spans cannot help.
        let span_errors = (0..spans)
            .map(|index| {
                largest(
                    errors[index * STEPS_PER_SPAN..=(index + 1) * STEPS_PER_SPAN]
                        .iter()
                        .copied(),
                )
            })
            .collect_vec();
        // A span split only to tell which period its samples are in is not counted: its error can
        // only fall once they are close enough to tell. One whose error is NaN is.
        let strikes = (0..spans)
            .map(|index| {
                let (parent, strikes) = history[index];
                let error = span_errors[index];
                match (missed[index], error.is_nan() || error > STALLED * parent) {
                    (false, _) => strikes,
                    (true, true) => strikes + 1,
                    (true, false) => 0,
                }
            })
            .collect_vec();
        if best
            .as_ref()
            .is_none_or(|b| fitted.error < b.error || b.error.is_nan())
        {
            best = Some(fitted);
        }
        let stalled = (0..spans).any(|index| split[index] && strikes[index] >= STRIKES);
        if stalled || spans + split_count > options.max_spans {
            if let Some(mut accepted) = previous {
                accepted.gap = largest([accepted.gap, observed_gap.get()].into_iter());
                accepted.target_met = accepted.error <= target;
                return Ok(accepted);
            }
            return give_up(best, error, observed_gap.get());
        }
        let mut next = Vec::with_capacity(spans + split_count + 1);
        let mut next_history = Vec::with_capacity(spans + split_count);
        for (index, [&a, &b]) in breaks.iter().array_windows().enumerate() {
            next.push(a);
            match split[index] {
                true => {
                    next.push((a + b) / 2.);
                    next_history.extend([(span_errors[index], strikes[index]); 2]);
                }
                false => next_history.push(history[index]),
            }
        }
        next.push(to);
        breaks = next;
        history = next_history;
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_PI_2;
    use core::f64::consts::PI;

    use golf_spaces::Isometry3;
    use golf_spaces::Vector2;

    use super::*;
    use crate::geometry::Plane;
    use crate::geometry::Sphere;
    use crate::geometry::isometry_from_axes;

    const FIT_TOLERANCE: f64 = 1e-8;
    const WINDING_ROUNDING: f64 = 1e-12;

    fn fit(surface: &Surface, isometry: &Isometry<3>, curve: Curve, placed: Isometry<3>) -> Fitted {
        let edge = crate::geometry::Placed::borrowing(
            &curve,
            golf_spaces::Rigid::new(placed).expect("finite placement"),
        );
        fit_pcurve(
            surface,
            &golf_spaces::Rigid::new(*isometry).expect("finite placement"),
            edge,
            &FitOptions {
                tolerance: FIT_TOLERANCE,
                ..Default::default()
            },
        )
        .expect("the edge lies on the surface")
    }

    fn tilted_plane() -> Isometry<3> {
        isometry_from_axes(
            Point3::new(1., 2., 3.),
            Vector3::new(1., 1., 1.),
            Vector3::X,
        )
        .expect("the axes are independent")
    }

    /// Moves by `(x, y)` in the plane of `frame`, turning by `angle` about its z.
    fn in_plane(frame: &Isometry<3>, x: f64, y: f64, angle: f64) -> Isometry<3> {
        frame * Isometry3::from_parts(Vector3::new(x, y, 0.), real::rotation3(Vector3::Z, angle))
    }

    /// A full circle where a plane at `distance` from the centre of a sphere of radius 10 cuts
    /// it, tilted from the sphere's poles and clear of them.
    fn circle_on_sphere(centre: Point3, distance: f64) -> (Curve, Isometry<3>) {
        let normal = Vector3::new(real::sin(1_f64), 0., real::cos(1_f64));
        let radius = (10_f64.powi(2) - distance.powi(2)).sqrt();
        let placed = isometry_from_axes(centre + normal * distance, normal, Vector3::Y)
            .expect("y is perpendicular to the normal");
        (
            Curve::Circle(Circle::full(radius).expect("the plane cuts the sphere")),
            placed,
        )
    }

    fn cubic_spans(fitted: &Fitted) -> Option<usize> {
        match fitted.pcurve.curve() {
            Curve::Nurbs(c) => Some(c.nurbs().knots().spans().count()),
            _ => None,
        }
    }

    /// How far an exact pcurve, raised onto its surface, may be found from its edge: rounding.
    const EXACT_ROUNDING: f64 = 1e-14;

    fn placement(fitted: &Fitted) -> (Vector2, f64) {
        let isometry = fitted.pcurve.isometry();
        (isometry.translation(), real::angle2(isometry.rotation()))
    }

    #[test]
    fn line_above_a_narrow_nurbs_patch_fits_its_spatial_foot() {
        let knots = KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots");
        let width = 1e-4;
        let points = vec![
            Point3::ZERO,
            Point3::Y * width,
            Point3::X,
            Point3::new(1., width, 0.),
        ];
        let patch = crate::nurbs::NurbsSurface::new(knots.clone(), knots, points, None)
            .expect("bilinear rectangle");
        let surface = Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(patch)));
        let fitted = fit(
            &surface,
            &Isometry3::IDENTITY,
            Curve::Line(Line::new(0.5).expect("positive length")),
            Isometry3::translation(0.25, width / 2., 1.),
        );
        assert!(fitted.target_met);
        for t in [0., 0.25, 0.5] {
            let foot = surface.point(fitted.point(Umm(t)));
            assert!(foot.distance(Point3::new(0.25 + t, width / 2., 0.)) <= FIT_TOLERANCE);
        }
    }

    #[test]
    fn line_on_a_plane_is_a_line() {
        const EXPECTED_PLACEMENT: (Vector2, f64) = (
            Vector2::new(4.999999999999999, 6.999999999999998),
            -0.9272952180016123,
        );
        let plane = tilted_plane();
        let line = Line::new(5.).expect("the length is positive");
        let placed = in_plane(&plane, 5., 7., real::atan2(-4_f64, 3.));
        let fitted = fit(&Surface::Plane(Plane), &plane, Curve::Line(line), placed);
        assert_eq!(fitted.pcurve.curve(), &Curve::Line(line));
        assert_eq!(placement(&fitted), EXPECTED_PLACEMENT);
    }

    #[test]
    fn line_on_a_plane_far_from_the_origin_is_a_line() {
        // Coordinates near 1e9 are rounded to about 1e-7, a hundred times the tolerance asked for.
        let far = Isometry3::from_parts(
            Vector3::splat(1e9) + Vector3::new(0.123, 0.456, 0.789),
            real::rotation3(Vector3::new(1., 2., 3.).normalize(), 0.7),
        );
        let plane = far * tilted_plane();
        let line = Line::new(5.).expect("the length is positive");
        let placed = in_plane(&plane, 5., 7., real::atan2(-4., 3.));
        let fitted = fit(&Surface::Plane(Plane), &plane, Curve::Line(line), placed);
        assert_eq!(fitted.pcurve.curve(), &Curve::Line(line));
    }

    #[test]
    fn arc_turned_over_on_a_plane_runs_the_other_way() {
        const RADIUS: f64 = 3.;
        const EXPECTED_ARC: f64 = -2.;
        const EXPECTED_PLACEMENT: (Vector2, f64) = (
            Vector2::new(-1.9999999999999996, 3.999999999999999),
            0.6999999999999998,
        );
        let plane = tilted_plane();
        let arc = Circle::new(RADIUS, -EXPECTED_ARC).expect("the arc is not zero");
        let turned_over = in_plane(&plane, -2., 4., 0.7) * Isometry3::rotation(Vector3::X * PI);
        let fitted = fit(
            &Surface::Plane(Plane),
            &plane,
            Curve::Circle(arc),
            turned_over,
        );
        let expected =
            Curve::Circle(Circle::new(RADIUS, EXPECTED_ARC).expect("the arc is not zero"));
        assert_eq!(fitted.pcurve.curve(), &expected);
        assert_eq!(placement(&fitted), EXPECTED_PLACEMENT);
    }

    #[test]
    fn ellipse_turned_over_on_a_plane_starts_and_runs_the_other_way() {
        const EXPECTED_START: f64 = -0.5;
        const EXPECTED_ARC: f64 = -2.;
        let plane = tilted_plane();
        let arc = Ellipse::new(3., 2., -EXPECTED_START, -EXPECTED_ARC).expect("the arc is valid");
        let turned_over = in_plane(&plane, -2., 4., 0.7) * Isometry3::rotation(Vector3::X * PI);
        let fitted = fit(
            &Surface::Plane(Plane),
            &plane,
            Curve::Ellipse(arc),
            turned_over,
        );
        let expected = Curve::Ellipse(
            Ellipse::new(3., 2., EXPECTED_START, EXPECTED_ARC).expect("the arc is valid"),
        );
        assert_eq!(fitted.pcurve.curve(), &expected);
    }

    #[test]
    fn wave_in_a_plane_is_the_same_wave() {
        const EXPECTED_PLACEMENT: (Vector2, f64) =
            (Vector2::new(0.9999999999999999, 1.9999999999999998), 0.);
        let plane = tilted_plane();
        let wave = Sinusoid::new(Vector3::X, Vector3::Y * 0.5, Vector3::ZERO, 1., 5.)
            .expect("the coefficients are valid");
        let fitted = fit(
            &Surface::Plane(Plane),
            &plane,
            Curve::Sinusoid(wave),
            in_plane(&plane, 1., 2., 0.3),
        );
        // The wave turned by 0.3 into the plane's parameters, and placed at (1, 2).
        let expected = Sinusoid::new(
            Vector2::new(0.9553364891256054, 0.2955202066613395),
            Vector2::new(-0.14776010333066975, 0.4776682445628027),
            Vector2::ZERO,
            1.,
            5.,
        )
        .expect("the coefficients are valid");
        assert_eq!(fitted.pcurve.curve(), &Curve::Sinusoid(expected));
        assert_eq!(placement(&fitted), EXPECTED_PLACEMENT);
        assert!(fitted.error <= EXACT_ROUNDING, "{}", fitted.error);
    }

    /// A plane through the axis of a cylinder of radius 2, tilted by `tilt`, cuts it in an
    /// ellipse whose pcurve runs straight round the cylinder and waves up and down it.
    #[test]
    fn slanted_section_of_a_cylinder_is_a_sinusoid() {
        // A cubic needs 228 spans to come within 4.5e-9.
        const EXPECTED_PLACEMENT: (Vector2, f64) = (Vector2::new(3.1415926535897936, 1.), 0.);
        let tilt = 0.6_f64;
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("radius is positive"));
        let (ellipse, placed) = Ellipse::from_centre(
            &Point3::new(0., 0., 1.),
            &Vector3::new(0., real::cos(tilt), real::sin(tilt)),
            &-Vector3::X,
            (2. / real::cos(tilt), 2.),
            0.,
            core::f64::consts::TAU * (2. / real::cos(tilt) + 2.) / 2.,
        )
        .expect("the axes are across each other");
        let fitted = fit(
            &cylinder,
            &Isometry3::IDENTITY,
            Curve::Ellipse(ellipse),
            placed,
        );
        // Straight round the cylinder at `u` per unit along the ellipse, and a wave of height
        // 2·tan(tilt) up it.
        let expected = Sinusoid::new(
            Vector2::new(0.9043110846774528, 0.),
            Vector2::new(0., 1.3682736166833849),
            Vector2::ZERO,
            1. / ellipse.scale(),
            ellipse.span(),
        )
        .expect("the coefficients are valid");
        assert_eq!(fitted.pcurve.curve(), &Curve::Sinusoid(expected));
        assert_eq!(placement(&fitted), EXPECTED_PLACEMENT);
        assert!(fitted.error <= EXACT_ROUNDING, "{}", fitted.error);
    }

    #[test]
    fn circle_round_a_cylinder_is_a_line() {
        const EXPECTED_LENGTH: f64 = 8. * PI;
        const EXPECTED_PLACEMENT: (Vector2, f64) = (Vector2::new(0., 1.5), 0.);
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(4.).expect("radius is positive"));
        let circle = Curve::Circle(Circle::full(4.).expect("radius is positive"));
        let placed = Isometry3::translation(0., 0., 1.5);
        let fitted = fit(&cylinder, &Isometry3::IDENTITY, circle, placed);
        assert_eq!(
            fitted.pcurve.curve(),
            &Curve::Line(Line::new(EXPECTED_LENGTH).expect("the length is positive"))
        );
        assert_eq!(placement(&fitted), EXPECTED_PLACEMENT);
    }

    /// The pcurve, where it starts and how it is turned, and its error.
    fn exactly(
        surface: Surface,
        curve: Curve,
        placed: Isometry<3>,
    ) -> (Curve<Vector2>, (Vector2, f64), f64) {
        let fitted = fit(&surface, &Isometry3::IDENTITY, curve, placed);
        let placement = placement(&fitted);
        (fitted.pcurve.curve().clone(), placement, fitted.error)
    }

    #[test]
    fn line_along_a_cylinder_is_a_line() {
        let expected = (
            Curve::Line(Line::new(4.).expect("the length is positive")),
            (Vector2::new(PI, -1.), FRAC_PI_2),
            8.881784197001252e-16,
        );
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("radius is positive"));
        let (line, placed) = Line::between(&Point3::new(0., 2., -1.), &Point3::new(0., 2., 3.))
            .expect("the points differ");
        assert_eq!(exactly(cylinder, Curve::Line(line), placed), expected);
    }

    /// An arc turning the other way round the axis, its frame turned over, runs back along `u`.
    #[test]
    fn arc_turning_back_round_a_cylinder_is_a_line() {
        let expected = (
            Curve::Line(Line::new(3.).expect("the length is positive")),
            (Vector2::new(0., 1.5), PI),
            3.1401849173675503e-16,
        );
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("radius is positive"));
        let arc = Curve::Circle(Circle::new(2., 3.).expect("the arc is not zero"));
        let turned_over = Isometry3::translation(0., 0., 1.5)
            * Isometry3::rotation(Vector3::X * core::f64::consts::PI);
        assert_eq!(exactly(cylinder, arc, turned_over), expected);
    }

    #[test]
    fn circle_round_a_cone_is_straight() {
        let expected = (
            Curve::Sinusoid(
                Sinusoid::new(
                    Vector2::new(0.8290332989921776, 0.),
                    Vector2::ZERO,
                    Vector2::ZERO,
                    0.,
                    22.736789878589203,
                )
                .expect("the coefficients are valid"),
            ),
            (Vector2::new(0., 2.), 0.),
            6.661338147750939e-15,
        );
        let cone = crate::geometry::Cone::new(3., 0.3).expect("the cone is valid");
        let radius = 3. + 2. * real::tan(0.3_f64);
        let circle = Curve::Circle(Circle::full(radius).expect("radius is positive"));
        let placed = Isometry3::translation(0., 0., 2.);
        assert_eq!(exactly(Surface::Cone(cone), circle, placed), expected);
    }

    #[test]
    fn line_through_the_apex_of_a_cone_is_straight() {
        let expected = (
            Curve::Sinusoid(
                Sinusoid::new(
                    Vector2::new(0., 0.9553364891256058),
                    Vector2::ZERO,
                    Vector2::ZERO,
                    0.,
                    3.1402548046142567,
                )
                .expect("the coefficients are valid"),
            ),
            (Vector2::new(-6.6428923067645425, 1.), 0.),
            8.881784197001252e-16,
        );
        let cone = crate::geometry::Cone::new(3., 0.3).expect("the cone is valid");
        let slope = real::tan(0.3_f64);
        let at = |v: f64| Point3::new(-(3. + v * slope) * 0.6, -(3. + v * slope) * 0.8, v);
        let (line, placed) = Line::between(&at(1.), &at(4.)).expect("the points differ");
        assert_eq!(
            exactly(Surface::Cone(cone), Curve::Line(line), placed),
            expected
        );
    }

    #[test]
    fn circle_round_a_torus_is_straight() {
        let expected = (
            Curve::Sinusoid(
                Sinusoid::new(
                    Vector2::new(-1.1997006525438696, 0.),
                    Vector2::ZERO,
                    Vector2::ZERO,
                    0.,
                    3.,
                )
                .expect("the coefficients are valid"),
            ),
            (Vector2::new(0., 4.), 0.),
            6.661338147750939e-16,
        );
        let torus = crate::geometry::Torus::new(5., 2.).expect("the radii are valid");
        // Two thirds of the way up the tube, and back from its outermost point.
        let angle = 2_f64;
        let circle = Curve::Circle(
            Circle::new(5. + 2. * real::cos(angle), -3.).expect("the arc is not zero"),
        );
        let placed = Isometry3::translation(0., 0., 2. * real::sin(angle));
        assert_eq!(exactly(Surface::Torus(torus), circle, placed), expected);
    }

    #[test]
    fn circle_round_the_tube_of_a_torus_is_a_line() {
        let expected = (
            Curve::Line(Line::new(5.).expect("the length is positive")),
            (Vector2::new(10., 3.1415926535897922), FRAC_PI_2),
            1.2609709600486848e-15,
        );
        let torus = crate::geometry::Torus::new(5., 2.).expect("the radii are valid");
        // In the plane through the axis at 2 radians round it, from the top of the tube inwards.
        let side = Vector3::new(real::cos(2_f64), real::sin(2_f64), 0.);
        let placed = isometry_from_axes(side * 5., side.cross(Vector3::Z), Vector3::Z)
            .expect("the axes are across each other");
        let arc = Curve::Circle(Circle::new(2., 5.).expect("the arc is not zero"));
        assert_eq!(exactly(Surface::Torus(torus), arc, placed), expected);
    }

    /// A rational quadratic quarter of a cylinder of radius 2 and height 3, as a NURBS: a circle
    /// round it has a straight pcurve whose rate along the line follows the arc's weights, which a
    /// turning map gives exactly. Its pieces are fitted to the arc's nearest points on the NURBS,
    /// which are found only as closely as the fit's tolerance of 1e-8 needs, to about 1e-9.
    #[test]
    fn circle_round_a_nurbs_tube_is_a_line_at_a_turning_rate() {
        const EXPECTED_ERROR: f64 = 5.273505462015056e-10;
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let clamped = |knots: Vec<f64>, degree| {
            crate::nurbs::KnotVector::new(knots, degree, false).expect("valid knots")
        };
        let quarter = [(1., 0., 1.), (1., 1., w), (0., 1., 1.)];
        let (points, weights): (Vec<_>, Vec<_>) = [0., 3.]
            .iter()
            .flat_map(|&z| {
                quarter
                    .iter()
                    .map(move |&(x, y, wt)| (Point3::new(2. * x, 2. * y, z), wt))
            })
            .unzip();
        let tube = crate::nurbs::NurbsSurface::new(
            clamped(vec![0., 0., 1., 1.], 1),
            clamped(vec![0., 0., 0., 1., 1., 1.], 2),
            points,
            Some(weights),
        )
        .expect("valid control points");
        let (tube, placed_tube) =
            crate::geometry::NurbsSurface::standardised(tube).expect("the tube has size");
        let arc = Curve::Circle(Circle::new(2., 2. * FRAC_PI_2).expect("the arc is not zero"));
        let fitted = fit(
            &Surface::Nurbs(Box::new(tube)),
            &placed_tube,
            arc,
            Isometry3::translation(0., 0., 1.),
        );
        let turning = matches!(
            fitted.pcurve.curve(),
            Curve::Mapped(m) if matches!(m.map(), crate::geometry::Map::Turning(_))
        );
        assert!(turning, "{:?}", fitted.pcurve);
        assert_eq!(fitted.error, EXPECTED_ERROR);
    }

    /// Two turns of radius 2.5 rising 0.8 a turn, written as a thread is: arcs of 60°, each a
    /// rational quadratic whose middle control point rises halfway. On a cylinder of radius 2.5,
    /// `v` is the edge's height and `u` its angle, each exact.
    #[test]
    fn rational_arcs_rising_round_a_cylinder_have_an_exact_pcurve() {
        const ARCS: usize = 12;
        let (radius, rise) = (2.5, 0.8 / 6.);
        let half = 30_f64.to_radians();
        let (points, weights): (Vec<_>, Vec<_>) = (0..=2 * ARCS)
            .map(|k| {
                let angle = half * k as f64;
                let (reach, weight) = match k % 2 {
                    0 => (radius, 1.),
                    _ => (radius / real::cos(half), real::cos(half)),
                };
                (
                    Point3::new(
                        reach * real::cos(angle),
                        reach * real::sin(angle),
                        rise * k as f64 / 2.,
                    ),
                    weight,
                )
            })
            .unzip();
        let knots = [0., 0., 0.]
            .into_iter()
            .chain((1..ARCS).flat_map(|i| [i as f64; 2]))
            .chain([ARCS as f64; 3])
            .collect();
        let arcs = crate::nurbs::NurbsCurve::new(
            crate::nurbs::KnotVector::new(knots, 2, false).expect("valid knots"),
            points,
            Some(weights),
        )
        .expect("valid control points");
        let (nurbs, placed) = NurbsCurve::standardised(arcs).expect("the arcs have length");
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(radius).expect("radius is positive"));
        let fitted = fit(&cylinder, &Isometry3::IDENTITY, Curve::Nurbs(nurbs), placed);
        let exact = matches!(
            fitted.pcurve.curve(),
            Curve::Coordinates(c) if matches!(c.maps()[0], Map::Angle(_))
        );
        assert!(exact, "{:?}", fitted.pcurve);
        assert!(fitted.error <= EXACT_ROUNDING, "{}", fitted.error);
    }

    /// On a quarter-circle profile about `(3, 0)` turned about z, a circle round the axis half a
    /// radian up the profile.
    #[test]
    fn circle_round_a_surface_of_revolution_is_straight() {
        // Round at the profile's reach over the circle's radius, half a radian up the profile.
        let expected = (
            Curve::Sinusoid(
                Sinusoid::new(
                    Vector2::new(1.031570556179195, 0.),
                    Vector2::ZERO,
                    Vector2::ZERO,
                    0.,
                    24.363569780245367,
                )
                .expect("the coefficients are valid"),
            ),
            (Vector2::new(0., 0.5), 0.),
            3.64856516669287e-15,
        );
        let arc = Circle::new(1., FRAC_PI_2).expect("the arc is not zero");
        let profile =
            crate::geometry::Revolution::new(Curve::Circle(arc), Isometry2::translation(3., 0.))
                .expect("the profile is off the axis");
        let (sin, cos) = real::sin_cos(0.5_f64);
        let circle = Curve::Circle(Circle::full(3. + cos).expect("radius is positive"));
        let placed = Isometry3::translation(0., 0., sin);
        assert_eq!(exactly(profile.into(), circle, placed), expected);
    }

    #[test]
    fn circle_round_a_sphere_is_straight() {
        let expected = (
            Curve::Sinusoid(
                Sinusoid::new(
                    Vector2::new(1.25, 0.),
                    Vector2::ZERO,
                    Vector2::ZERO,
                    0.,
                    50.26548245743669,
                )
                .expect("the coefficients are valid"),
            ),
            (Vector2::new(0., -6.4350110879328435), 0.),
            7.160723346098895e-15,
        );
        let sphere = Surface::Sphere(Sphere::new(10.).expect("radius is positive"));
        let circle = Curve::Circle(Circle::full(8.).expect("radius is positive"));
        let placed = Isometry3::translation(0., 0., -6.);
        assert_eq!(exactly(sphere, circle, placed), expected);
    }

    #[test]
    fn meridian_from_a_pole_is_a_line() {
        const EXPECTED_LENGTH: f64 = 10. * FRAC_PI_2;
        const EXPECTED_PLACEMENT: (Vector2, f64) = (
            Vector2::new(4.999999999999998, 15.707963267948967),
            -FRAC_PI_2,
        );
        let sphere = Surface::Sphere(Sphere::new(10.).expect("radius is positive"));
        let longitude = 0.5_f64;
        let normal = Vector3::new(-real::sin(longitude), real::cos(longitude), 0.);
        let placed = isometry_from_axes(Point3::ZERO, normal, Vector3::Z)
            .expect("the pole is perpendicular to the normal");
        let quarter =
            Curve::Circle(Circle::new(10., 10. * FRAC_PI_2).expect("the arc is not zero"));
        let fitted = fit(&sphere, &Isometry3::IDENTITY, quarter, placed);
        assert_eq!(
            fitted.pcurve.curve(),
            &Curve::Line(Line::new(EXPECTED_LENGTH).expect("the length is positive"))
        );
        assert_eq!(placement(&fitted), EXPECTED_PLACEMENT);
    }

    #[test]
    fn tilted_circle_on_a_sphere_is_a_cubic() {
        const EXPECTED_SPANS: Option<usize> = Some(500);
        let sphere = Surface::Sphere(Sphere::new(10.).expect("radius is positive"));
        let (circle, placed) = circle_on_sphere(Point3::ZERO, 8.);
        let fitted = fit(&sphere, &Isometry3::IDENTITY, circle, placed);
        assert_eq!(fitted.method, Some(FitMethod::LeastSquares));
        assert_eq!(cubic_spans(&fitted), EXPECTED_SPANS);
    }

    #[test]
    fn a_span_may_be_off_by_the_edges_gap_within_the_input_uncertainty() {
        const GAP: f64 = 1e-3;
        const EXPECTED_SPANS: Option<usize> = Some(27);
        // The circle lies on a sphere of radius 10, so it is `GAP` inside this one everywhere.
        let sphere = Surface::Sphere(Sphere::new(10. + GAP).expect("radius is positive"));
        let (circle, placed) = circle_on_sphere(Point3::ZERO, 8.);
        let edge = crate::geometry::Placed::borrowing(
            &circle,
            golf_spaces::Rigid::new(placed).expect("finite placement"),
        );
        let options = FitOptions {
            curve_tolerance: GAP,
            ..Default::default()
        };
        let fitted = fit_pcurve(&sphere, &golf_spaces::Rigid::IDENTITY, edge, &options)
            .expect("the circle is within its uncertainty of the sphere");
        assert!((fitted.gap - GAP).abs() <= GAP * 1e-9, "{}", fitted.gap);
        assert!(fitted.converged && fitted.error <= GAP, "{}", fitted.error);
        assert_eq!(cubic_spans(&fitted), EXPECTED_SPANS);
    }

    #[test]
    fn a_bent_projection_rejects_a_straight_fit_before_refining() {
        const TOLERANCE: f64 = 1e-6;
        const CHECK_STEPS: usize = 257;
        let surface = Surface::Plane(Plane);
        let curve = Curve::Circle(Circle::new(1., FRAC_PI_2).expect("positive quarter arc"));
        let track = Track {
            surface: &surface,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY),
            range: (Umm(0.), Umm(curve.span())),
            tolerance: TOLERANCE,
        };
        let endpoints = track
            .samples(&[Umm(0.), Umm(curve.span())])
            .expect("the arc lies on the plane");
        let along = Along::of(&endpoints, TOLERANCE).expect("two endpoints suggest a line");
        for method in [FitMethod::LeastSquares, FitMethod::Hermite] {
            let options = FitOptions {
                method,
                sampling: FitSampling::Uniform,
                tolerance: TOLERANCE,
                ..Default::default()
            };
            let failed = cubic(
                &track,
                &options,
                None,
                Target::Along(&along),
                &[],
                &std::cell::Cell::new(0.),
            );
            assert!(
                matches!(failed, Err(FitError::NotConverged { spans: 1, .. })),
                "{method:?}: {failed:?}"
            );
            let free = cubic(
                &track,
                &options,
                None,
                Target::Free,
                &[],
                &std::cell::Cell::new(0.),
            )
            .expect("the unrestricted fit follows the arc");
            assert!(free.converged);
            for i in 0..=CHECK_STEPS {
                let t = Umm(curve.span() * i as f64 / CHECK_STEPS as f64);
                let error = (surface.point(free.point(t)) - track.edge.point(t)).length();
                assert!(error <= TOLERANCE, "{method:?}: {error}");
            }
        }
    }

    #[test]
    fn an_unproductive_refinement_returns_the_previous_spline() {
        const UNCERTAINTY: f64 = 1e-3;
        const CHECK_STEPS: usize = 257;
        for (sampling, method, omega, spans, amplitude) in [
            (
                FitSampling::Uniform,
                FitMethod::LeastSquares,
                6. * PI,
                1,
                1e-4,
            ),
            (
                FitSampling::Uniform,
                FitMethod::LeastSquares,
                6. * PI,
                2,
                2e-4,
            ),
            (FitSampling::Uniform, FitMethod::Hermite, 6. * PI, 1, 1e-4),
            (
                FitSampling::Marching,
                FitMethod::LeastSquares,
                40. * PI,
                8,
                1e-4,
            ),
            (FitSampling::Marching, FitMethod::Hermite, 40. * PI, 8, 3e-5),
        ] {
            let surface = Surface::Plane(Plane);
            let curve = Curve::Sinusoid(
                Sinusoid::new(Vector3::X, Vector3::ZERO, amplitude * Vector3::Y, omega, 1.)
                    .expect("a regular oscillating curve"),
            );
            let track = Track {
                surface: &surface,
                isometry: &golf_spaces::Rigid::IDENTITY,
                edge: crate::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY),
                range: (Umm(0.), Umm(curve.span())),
                tolerance: MIN_TARGET,
            };
            let options = FitOptions {
                method,
                sampling,
                curve_tolerance: UNCERTAINTY,
                ..Default::default()
            };
            let first = cubic(
                &track,
                &FitOptions {
                    tolerance: if sampling == FitSampling::Marching {
                        UNCERTAINTY
                    } else {
                        options.target()
                    },
                    curve_tolerance: 0.,
                    max_spans: spans,
                    keep_best: true,
                    ..options
                },
                None,
                Target::Free,
                &[],
                &std::cell::Cell::new(0.),
            )
            .expect("the initial fit is retained for comparison");
            assert_eq!(first.converged, sampling == FitSampling::Marching);
            let accepted = cubic(
                &track,
                &options,
                None,
                Target::Free,
                &[],
                &std::cell::Cell::new(0.),
            )
            .expect("the coarse fit is within input uncertainty");
            assert!(accepted.converged);
            assert!(
                !accepted.target_met,
                "{method:?}/{sampling:?}: first={}, accepted={}, spans={:?}",
                first.error,
                accepted.error,
                cubic_spans(&accepted)
            );
            assert_eq!(accepted.pcurve, first.pcurve);
            assert_eq!(cubic_spans(&accepted), Some(spans));
            for i in 0..=CHECK_STEPS {
                let t = Umm(curve.span() * i as f64 / CHECK_STEPS as f64);
                let error = (surface.point(accepted.point(t)) - track.edge.point(t)).length();
                assert!(error <= UNCERTAINTY, "{method:?}: {error}");
            }
        }
    }

    #[test]
    fn denser_checks_can_disqualify_the_previous_fit() {
        const UNCERTAINTY: f64 = 1e-3;
        let surface = Surface::Plane(Plane);
        let curve = Curve::Sinusoid(
            Sinusoid::new(
                Vector3::X,
                Vector3::ZERO,
                UNCERTAINTY * Vector3::Y,
                32. * PI + 4.,
                1.,
            )
            .expect("a regular oscillating curve"),
        );
        let track = Track {
            surface: &surface,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY),
            range: (Umm(0.), Umm(curve.span())),
            tolerance: MIN_TARGET,
        };
        let options = FitOptions {
            sampling: FitSampling::Uniform,
            curve_tolerance: UNCERTAINTY,
            max_spans: 1,
            ..Default::default()
        };
        let first = cubic(
            &track,
            &options,
            None,
            Target::Free,
            &[],
            &std::cell::Cell::new(0.),
        )
        .expect("the first checks miss the rapid oscillation");
        assert!(first.converged && !first.target_met);
        let refined = cubic(
            &track,
            &FitOptions {
                max_spans: 2,
                ..options
            },
            None,
            Target::Free,
            &[],
            &std::cell::Cell::new(0.),
        );
        assert!(
            matches!(refined, Err(FitError::NotConverged { spans: 2, .. })),
            "{refined:?}"
        );
    }

    #[test]
    fn a_fit_short_of_spans_keeps_its_best_where_asked() {
        const EXPECTED_SPANS: Option<usize> = Some(8);
        const EXPECTED_ERROR: f64 = 0.3317006643236458;
        let sphere = Surface::Sphere(Sphere::new(10.).expect("radius is positive"));
        let (circle, placed) = circle_on_sphere(Point3::ZERO, 8.);
        let edge = crate::geometry::Placed::borrowing(
            &circle,
            golf_spaces::Rigid::new(placed).expect("finite placement"),
        );
        let short = FitOptions {
            tolerance: FIT_TOLERANCE,
            max_spans: 8,
            ..FitOptions::default()
        };
        let failed = fit_pcurve(&sphere, &golf_spaces::Rigid::IDENTITY, edge, &short);
        assert!(
            matches!(failed, Err(FitError::NotConverged { .. })),
            "{failed:?}"
        );
        let kept = fit_pcurve(
            &sphere,
            &golf_spaces::Rigid::IDENTITY,
            edge,
            &FitOptions {
                keep_best: true,
                ..short
            },
        )
        .expect("the best fit is kept");
        assert!(
            !kept.converged,
            "the kept fit did not come within the tolerance"
        );
        assert_eq!(cubic_spans(&kept), EXPECTED_SPANS);
        assert_eq!(kept.error, EXPECTED_ERROR);
    }

    #[test]
    fn translating_a_tilted_circle_preserves_fitting_accuracy() {
        const DISTANCE: f64 = 1e6;
        const LOCAL_ROUNDING: f64 = 4. * DISTANCE * f64::EPSILON;
        const CHECK_STEPS: usize = 513;
        let sphere = Surface::Sphere(Sphere::new(10.).expect("radius is positive"));
        let (circle, placed) = circle_on_sphere(Point3::ZERO, 8.);
        let local = fit(&sphere, &Isometry3::IDENTITY, circle.clone(), placed);
        let shift = Isometry3::translation(DISTANCE, -DISTANCE, DISTANCE);
        let moved = shift * placed;
        let translated = fit(&sphere, &shift, circle.clone(), moved);
        assert_eq!(local.method, Some(FitMethod::LeastSquares));
        assert_eq!(translated.method, local.method);
        assert!(local.target_met && translated.target_met);
        (0..=CHECK_STEPS).for_each(|i| {
            let t = Umm(circle.span() * i as f64 / CHECK_STEPS as f64);
            let expected = placed * circle.point(t);
            // World placement followed by its inverse loses low bits at large translations.
            let round_trip = shift.inverse_transform_point(moved * circle.point(t));
            assert!((round_trip - expected).length() <= LOCAL_ROUNDING);
            assert!((sphere.point(local.point(t)) - expected).length() <= FIT_TOLERANCE);
            assert!(
                (sphere.point(translated.point(t)) - expected).length()
                    <= FIT_TOLERANCE + LOCAL_ROUNDING
            );
            assert!(
                (translated.point(t) - local.point(t)).length()
                    <= 2. * FIT_TOLERANCE + LOCAL_ROUNDING
            );
        });
    }

    #[test]
    fn every_fitting_combination_follows_a_tilted_circle_on_a_sphere() {
        const TOLERANCE: f64 = 1e-6;
        const CHECK_STEPS: usize = 513;
        let surface = Surface::Sphere(Sphere::new(10.).expect("positive radius"));
        let (curve, placement) = circle_on_sphere(Point3::ZERO, 8.);
        let edge = crate::geometry::Placed::borrowing(
            &curve,
            golf_spaces::Rigid::new(placement).expect("finite placement"),
        );
        for method in [FitMethod::LeastSquares, FitMethod::Hermite] {
            for sampling in [FitSampling::Uniform, FitSampling::Marching] {
                let options = FitOptions {
                    method,
                    sampling,
                    tolerance: TOLERANCE,
                    ..Default::default()
                };
                let fit = fit_pcurve(&surface, &golf_spaces::Rigid::IDENTITY, edge, &options)
                    .expect("the tilted circle fits on its sphere");
                assert_eq!(fit.method, Some(method));
                assert!(fit.converged);
                for i in 0..=CHECK_STEPS {
                    let t = Umm(curve.span() * i as f64 / CHECK_STEPS as f64);
                    let error = (surface.point(fit.point(t)) - edge.point(t)).length();
                    assert!(error <= TOLERANCE, "{method:?}/{sampling:?}: {error}");
                }
            }
        }
    }

    /// A helix of radius 2 round a cylinder, 40 turns at a pitch of 0.25.
    fn helix() -> Sinusoid<Vector3> {
        helix_of(40.)
    }

    fn helix_of(turns: f64) -> Sinusoid<Vector3> {
        let (radius, omega, pitch) = (2., 0.5, 0.25);
        Sinusoid::new(
            Vector3::new(0., 0., pitch * omega / core::f64::consts::TAU),
            Vector3::new(radius, 0., 0.),
            Vector3::new(0., radius, 0.),
            omega,
            turns * core::f64::consts::TAU / omega,
        )
        .expect("the coefficients are valid")
    }

    fn rise(fitted: &Fitted, span: f64) -> Vector2 {
        fitted.point(Umm(span)) - fitted.point(Umm(0.))
    }

    /// Sampled 64 times, a step of the helix is more than half a turn, and the samples run back
    /// the other way round the cylinder.
    #[test]
    fn helix_of_many_turns_goes_round_the_right_way() {
        // 40 turns of 2π·2 round the cylinder, and 40 of 0.25 up it.
        const EXPECTED_RISE: Vector2 = Vector2::new(502.6548245743669, 10.);
        let helix = helix();
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("radius is positive"));
        let fitted = fit(
            &cylinder,
            &Isometry3::IDENTITY,
            Curve::Sinusoid(helix),
            Isometry3::IDENTITY,
        );
        assert_eq!(rise(&fitted, helix.span()), EXPECTED_RISE);
    }

    /// A helix of 15 turns tilted off the cylinder's axis, which leaves the cylinder further the
    /// higher it rises, so only a cubic follows it. Over one span, its eight steps are each nearly
    /// two turns, and the points halfway nearly one.
    #[test]
    fn tilted_helix_of_many_turns_goes_round_the_right_way() {
        const EXPECTED_RISE: Vector2 = Vector2::new(188.49555546538753, 3.7499999999981246);
        const EXPECTED_SPANS: Option<usize> = Some(127);
        let helix = helix_of(15.);
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("radius is positive"));
        let tilt = Isometry3::rotation(Vector3::X * 1e-6);
        let fitted = fit(
            &cylinder,
            &Isometry3::IDENTITY,
            Curve::Sinusoid(helix),
            tilt,
        );
        assert_eq!(rise(&fitted, helix.span()), EXPECTED_RISE);
        assert_eq!(cubic_spans(&fitted), EXPECTED_SPANS);
    }

    #[test]
    fn every_fitting_combination_preserves_a_tilted_helixs_winding() {
        const PROJECTION_BOUND: f64 = 4e-6;
        const CHECK_STEPS: usize = 2053;
        let helix = helix_of(15.);
        let curve = Curve::Sinusoid(helix);
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("positive radius"));
        let placement = Isometry3::rotation(Vector3::X * 1e-6);
        let edge = crate::geometry::Placed::borrowing(
            &curve,
            golf_spaces::Rigid::new(placement).expect("finite placement"),
        );
        for method in [FitMethod::LeastSquares, FitMethod::Hermite] {
            for sampling in [FitSampling::Uniform, FitSampling::Marching] {
                let fitted = fit_pcurve(
                    &cylinder,
                    &golf_spaces::Rigid::IDENTITY,
                    edge,
                    &FitOptions {
                        method,
                        sampling,
                        ..Default::default()
                    },
                )
                .expect("the tilted helix's projection is smooth");
                assert_eq!(fitted.method, Some(method));
                assert!(fitted.converged);
                for i in 0..=CHECK_STEPS {
                    let t = Umm(curve.span() * i as f64 / CHECK_STEPS as f64);
                    let point = edge.point(t);
                    let expected = cylinder
                        .project(&point, Some(UVmm::new(t.0, point.z)))
                        .expect("the helix stays away from the cylinder's axis");
                    let error = (fitted.point(t) - expected).length();
                    assert!(
                        error <= PROJECTION_BOUND,
                        "{method:?}/{sampling:?}: {error}"
                    );
                }
            }
        }
    }

    /// The tilted helix needs 8 spans to start with. With at most 4, the fit starts with 4 and
    /// can only give up, or keep its best, whose error says how far off it is.
    #[test]
    fn a_fit_too_short_of_spans_to_start_keeps_its_best_where_asked() {
        const EXPECTED_ERROR: f64 = 7.2024963271998184e-6;
        let helix = helix_of(15.);
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("radius is positive"));
        let curve = Curve::Sinusoid(helix);
        let placed = Isometry3::rotation(Vector3::X * 1e-6);
        let edge = crate::geometry::Placed::borrowing(
            &curve,
            golf_spaces::Rigid::new(placed).expect("finite placement"),
        );
        let short = FitOptions {
            max_spans: 4,
            ..FitOptions::default()
        };
        let failed = fit_pcurve(&cylinder, &golf_spaces::Rigid::IDENTITY, edge, &short);
        assert!(
            matches!(failed, Err(FitError::NotConverged { .. })),
            "{failed:?}"
        );
        let kept = fit_pcurve(
            &cylinder,
            &golf_spaces::Rigid::IDENTITY,
            edge,
            &FitOptions {
                keep_best: true,
                ..short
            },
        )
        .expect("the best fit is kept");
        assert!(
            !kept.converged,
            "the kept fit did not come within the tolerance"
        );
        assert_eq!(kept.error, EXPECTED_ERROR);
    }

    /// The same helix as a NURBS, which gives no rate to sample by: the pcurve is still checked
    /// halfway between samples, where one going the wrong way round misses.
    #[test]
    fn nurbs_helix_of_many_turns_goes_round_the_right_way() {
        const EXPECTED_RISE: Vector2 = Vector2::new(40. * TAU * 2., 10.);
        let (fitted, span) = nurbs_helix(40., 320);
        assert!((rise(&fitted, span) - EXPECTED_RISE).length() <= WINDING_ROUNDING);
    }

    /// With 16 turns, the eight samples of a first span of the whole edge are each two turns
    /// apart, and the points halfway one: all of them pass a pcurve that does not go round.
    #[test]
    fn nurbs_helix_of_an_even_number_of_turns_goes_round() {
        // 16 turns of 2π·2 round the cylinder, and 16 of 0.25 up it.
        const EXPECTED_RISE: Vector2 = Vector2::new(16. * TAU * 2., 4.);
        let (fitted, span) = nurbs_helix(16., 128);
        assert!((rise(&fitted, span) - EXPECTED_RISE).length() <= WINDING_ROUNDING);
        // The pcurve is a line in UV following the cubic's rate round all 16 turns.
        assert!(
            matches!(
                fitted.pcurve.curve(),
                Curve::Mapped(m) if matches!(m.shape(), Curve::Line(_))
            ),
            "{:?}",
            fitted.pcurve
        );
    }

    /// The pcurve on a cylinder of radius 2 of a helix of `turns` written as a cubic of `spans`,
    /// and its span.
    fn nurbs_helix(turns: f64, spans: usize) -> (Fitted, f64) {
        const CHECK_STEPS: usize = 257;
        let helix = helix_of(turns);
        let span = helix.span();
        let breaks = (0..=spans)
            .map(|i| span * i as f64 / spans as f64)
            .collect_vec();
        let points = (0..=spans * 8)
            .map(|i| span * i as f64 / (spans * 8) as f64)
            .map(|u| (u, helix.point(Umm(u))))
            .collect_vec();
        let (nurbs, placed) =
            NurbsCurve::fit_and_standardised(&breaks, &points).expect("enough points");
        let curve_tolerance = largest(
            points
                .iter()
                .map(|&(u, point)| (placed * nurbs.point(Umm(u)) - point).length()),
        );
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("radius is positive"));
        let view = crate::geometry::Placed::borrowing(
            &nurbs,
            golf_spaces::Rigid::new(placed).expect("finite placement"),
        );
        let options = FitOptions {
            curve_tolerance,
            ..Default::default()
        };
        let fitted = fit_pcurve(&cylinder, &golf_spaces::Rigid::IDENTITY, view, &options)
            .expect("the approximate helix can be projected onto the cylinder");
        (0..=CHECK_STEPS).for_each(|i| {
            let t = Umm(span * i as f64 / CHECK_STEPS as f64);
            let expected = cylinder
                .project(&view.point(t), Some(UVmm::new(t.0, helix.point(t).z)))
                .expect("the helix stays clear of the cylinder axis");
            assert!((fitted.point(t) - expected).length() <= options.allowance());
        });
        (fitted, span)
    }

    #[test]
    fn trimmed_numerical_fits_preserve_origin_and_noncanonical_periodic_sheets() {
        const BOUND: f64 = 1e-5;
        const TANGENT_BOUND: f64 = 1e-3;
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("positive radius"));
        let period = cylinder.periods()[0].expect("cylinder u is periodic");
        let helix = Curve::Sinusoid(helix_of(4.));
        let circle = Curve::Circle(Circle::full(2.).expect("positive radius"));
        let tilted = golf_spaces::Rigid::new(Isometry3::rotation(Vector3::X * 0.15))
            .expect("finite placement");

        // Nonzero positive start on tilted helix and negative start on tilted periodic circle.
        let cases: [(&Curve<Vector3>, (Umm, Umm)); 2] = [
            (&helix, (Umm(4.5), Umm(11.5))),
            (&circle, (Umm(-4.5), Umm(-1.2))),
        ];
        for (curve, range) in cases {
            let edge = crate::geometry::Placed::borrowing(curve, tilted);
            let base = sample_range_unwrapped(
                &cylinder,
                &golf_spaces::Rigid::IDENTITY,
                edge,
                range,
                &FitOptions::default(),
            )
            .expect("sample range");
            for sheet in [-2_i64, 0, 2] {
                let shift = Vector2::new(sheet as f64 * period, 0.);
                let shifted_samples = base
                    .samples
                    .iter()
                    .map(|s| Sample {
                        uv: UVmm(s.uv.0 + shift),
                        ..*s
                    })
                    .collect_vec();
                let shifted = SampledRange {
                    samples: shifted_samples.clone(),
                    turns: base.turns,
                };
                for method in [FitMethod::LeastSquares, FitMethod::Hermite] {
                    for sampling in [FitSampling::Uniform, FitSampling::Marching] {
                        let options = FitOptions {
                            method,
                            sampling,
                            ..Default::default()
                        };
                        let fitted = fit_from_samples(
                            &cylinder,
                            &golf_spaces::Rigid::IDENTITY,
                            edge,
                            range,
                            &shifted,
                            &options,
                        )
                        .expect("shifted numerical fit");
                        assert!(fitted.converged);
                        assert_eq!(fitted.method, Some(method));
                        assert_eq!(fitted.pcurve.origin(), range.0.0);
                        assert!(fitted.pcurve.defined_over(range));
                        assert!(
                            (fitted.pcurve.domain().1.0 - range.1.0).abs()
                                <= rounding::of(rounding::range_size(range.0.0, range.1.0))
                        );
                        for k in 0..=16 {
                            let t = Umm(range.0.0 + (range.1.0 - range.0.0) * k as f64 / 16.);
                            let uv = fitted.point(t);
                            let expected_sheet = seeded_hint_and_span(&shifted_samples, t.0)
                                .expect("seeded sheet hint")
                                .0;
                            let projected = cylinder
                                .project(&edge.point(t), Some(expected_sheet))
                                .expect("projection on sheet");
                            assert!(
                                (uv.0 - projected.0).length() <= BOUND,
                                "sheet={sheet} {method:?}/{sampling:?} t={}: uv={uv:?}",
                                t.0
                            );
                            let raised = cylinder.point(uv);
                            let foot = cylinder.point(projected);
                            assert!((raised - foot).length() <= BOUND);
                            // Raised tangent matches the projected curve's tangent direction.
                            let [du, dv] = cylinder.derivatives(uv);
                            let uv_tan = fitted.pcurve.tangent(t);
                            let raised_tan = du * uv_tan.x + dv * uv_tan.y;
                            let edge_tan = edge.tangent(t);
                            let normal = du.cross(dv).normalize();
                            let projected_tan = edge_tan - normal * edge_tan.dot(normal);
                            assert!(
                                (raised_tan.normalize() - projected_tan.normalize()).length()
                                    <= TANGENT_BOUND,
                                "sheet={sheet} {method:?}/{sampling:?} t={}",
                                t.0
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn closed_nurbs_trims_handle_wrapped_negative_seam_and_full_turn_ranges() {
        // Closed cubic NURBS ring on a plane and on a cylinder of radius 2.
        const RADIUS: f64 = 2.;
        const SEGMENTS: usize = 8;
        let pts = (0..SEGMENTS)
            .map(|i| {
                let a = TAU * i as f64 / SEGMENTS as f64;
                Point3::new(RADIUS * real::cos(a), RADIUS * real::sin(a), 0.)
            })
            .collect_vec();
        let knots = (0..=SEGMENTS + 6).map(|i| i as f64).collect_vec();
        let ctrl = pts
            .iter()
            .copied()
            .chain(pts.iter().take(3).copied())
            .collect_vec();
        let periodic = crate::nurbs::NurbsCurve::new(
            KnotVector::new(knots, 3, true).expect("periodic cubic knots"),
            ctrl,
            None,
        )
        .expect("closed cubic nurbs");
        let curve = Curve::Nurbs(NurbsCurve::new(periodic).expect("valid nurbs"));
        let period = curve.period().expect("periodic nurbs");
        let edge = crate::geometry::Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY);
        let plane = Surface::Plane(Plane);
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(RADIUS).expect("positive radius"));

        let ranges = [
            (0.2 * period, 0.7 * period),
            (0.75 * period, 1.25 * period),
            (-0.25 * period, 0.25 * period),
            (0., 0.5 * period),
            (0.5 * period, period),
            (0.3 * period, 1.3 * period),
        ];
        const PLANE_ROUNDING: f64 = 1e-11;
        const CYLINDER_BOUND: f64 = 1e-5;
        for (from, to) in ranges {
            let range = (Umm(from), Umm(to));
            let on_plane_fit = fit_pcurve_range(
                &plane,
                &golf_spaces::Rigid::IDENTITY,
                edge,
                range,
                &FitOptions::default(),
            )
            .expect("planar closed nurbs trim");
            assert_eq!(on_plane_fit.pcurve.origin(), from);
            assert_eq!(on_plane_fit.pcurve.domain(), range);
            for k in 0..=16 {
                let t = Umm(from + (to - from) * k as f64 / 16.);
                let raised = plane.point(on_plane_fit.point(t));
                assert!((raised - edge.point(t)).length() <= PLANE_ROUNDING);
            }

            let on_cyl = fit_pcurve_range(
                &cylinder,
                &golf_spaces::Rigid::IDENTITY,
                edge,
                range,
                &FitOptions::default(),
            )
            .expect("cylindrical closed nurbs trim");
            assert_eq!(on_cyl.pcurve.origin(), from);
            assert_eq!(on_cyl.pcurve.domain(), range);
            for k in 0..=16 {
                let t = Umm(from + (to - from) * k as f64 / 16.);
                let raised = cylinder.point(on_cyl.point(t));
                let foot = cylinder
                    .project(&edge.point(t), Some(on_cyl.point(t)))
                    .expect("cylinder foot");
                assert!((raised - cylinder.point(foot)).length() <= CYLINDER_BOUND);
            }
        }
    }

    #[test]
    fn closed_nurbs_partial_trim_at_large_origin_is_not_promoted_to_full_loop() {
        const LARGE_ORIGIN: f64 = 1e12;
        const POINT_ROUNDING: f64 = 1e-9;
        // Period = 0.25: at 1e12, rounding::of(1e12) = 1.0 >> 0.25, so a naive absolute check
        // would treat a half-turn [1e12, 1e12 + 0.125] as a full loop.
        const SEGMENTS: usize = 4;
        let pts = (0..SEGMENTS)
            .map(|i| {
                let a = TAU * i as f64 / SEGMENTS as f64;
                Point3::new(2. * real::cos(a), 2. * real::sin(a), 0.)
            })
            .collect_vec();
        let knots = (0..=SEGMENTS + 6).map(|i| i as f64 * 0.0625).collect_vec();
        let ctrl = pts
            .iter()
            .copied()
            .chain(pts.iter().take(3).copied())
            .collect_vec();
        let periodic = crate::nurbs::NurbsCurve::new(
            KnotVector::new(knots, 3, true).expect("periodic knots"),
            ctrl,
            None,
        )
        .expect("closed nurbs");
        let half = nurbs_segment_over(&periodic, LARGE_ORIGIN, LARGE_ORIGIN + 0.125)
            .expect("half-turn segment");
        assert!((half.domain().1 - 0.125).abs() <= POINT_ROUNDING);
        // Midpoint of the half-turn matches periodic(0.0625), not periodic(0.125) of a full loop.
        let mid_expected = periodic.point(0.0625);
        assert!((half.point(0.0625) - mid_expected).length() <= POINT_ROUNDING);
    }

    #[test]
    fn turning_keeps_exact_map_when_coarse_sample_lands_on_surface_knot() {
        // Two-span quadratic NURBS half-cylinder with an interior knot at v = 0.5, which lands
        // directly on the middle sample of the symmetric half-circle.
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let clamped = |knots: Vec<f64>, degree| {
            crate::nurbs::KnotVector::new(knots, degree, false).expect("valid knots")
        };
        let half = [
            (1., 0., 1.),
            (1., 1., w),
            (0., 1., 1.),
            (-1., 1., w),
            (-1., 0., 1.),
        ];
        let (points, weights): (Vec<_>, Vec<_>) = [0., 3.]
            .iter()
            .flat_map(|&z| {
                half.iter()
                    .map(move |&(x, y, wt)| (Point3::new(2. * x, 2. * y, z), wt))
            })
            .unzip();
        let tube = crate::nurbs::NurbsSurface::new(
            clamped(vec![0., 0., 1., 1.], 1),
            clamped(vec![0., 0., 0., 0.5, 0.5, 1., 1., 1.], 2),
            points,
            Some(weights),
        )
        .expect("two-span half cylinder");
        let (tube, placed_tube) =
            crate::geometry::NurbsSurface::standardised(tube).expect("has size");
        let arc = Curve::Circle(Circle::new(2., 2. * PI).expect("half circle"));
        let fitted = fit(
            &Surface::Nurbs(Box::new(tube)),
            &placed_tube,
            arc,
            Isometry3::translation(0., 0., 1.),
        );
        assert!(
            matches!(
                fitted.pcurve.curve(),
                Curve::Mapped(m) if matches!(m.map(), crate::geometry::Map::Turning(_))
            ),
            "expected Turning map across interior knot hit: {:?}",
            fitted.pcurve
        );
    }

    #[test]
    fn returning_and_far_translated_planar_polylines_keep_exact_parameters() {
        const POINT_ROUNDING: f64 = 1e-12;
        let plane = Surface::Plane(Plane);

        // Returning path: (0,0) -> (1,0) -> (1,1) -> (1,0) revisits its final UV point at t = 1.
        let returning = Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                Point3::new(0., 0., 0.),
                Point3::new(1., 0., 0.),
                Point3::new(1., 1., 0.),
                Point3::new(1., 0., 0.),
            ])
            .expect("returning polyline"),
        );
        let fitted = exact_pcurve_range(
            &plane,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&returning, golf_spaces::Rigid::IDENTITY),
            (Umm(0.25), Umm(3.)),
            FIT_TOLERANCE,
        )
        .expect("valid range")
        .expect("exact returning polyline");
        assert!(matches!(fitted.pcurve.curve(), Curve::Polyline(_)));
        assert!((fitted.point(Umm(1.)).0 - Point2::new(1., 0.)).length() <= POINT_ROUNDING);
        assert!((fitted.point(Umm(2.)).0 - Point2::new(1., 1.)).length() <= POINT_ROUNDING);
        assert!((fitted.point(Umm(3.)).0 - Point2::new(1., 0.)).length() <= POINT_ROUNDING);

        // Far-translated in-plane polyline keeps translation in its placement so span stays
        // accurate and `defined_over` holds even at 1e9 translation.
        const FAR_TRANSLATION: f64 = 1e9;
        let right_angle = Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                Point3::new(0., 0., 0.),
                Point3::new(0.3, 0., 0.),
                Point3::new(0.3, 0.3, 0.),
            ])
            .expect("right angle polyline"),
        );
        let far_iso =
            golf_spaces::Rigid::new(Isometry3::translation(FAR_TRANSLATION, FAR_TRANSLATION, 0.))
                .expect("finite placement");
        let far_fit = exact_pcurve_range(
            &plane,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&right_angle, far_iso),
            (Umm(0.), Umm(0.6)),
            FIT_TOLERANCE,
        )
        .expect("valid range")
        .expect("far translated polyline");
        assert!(matches!(far_fit.pcurve.curve(), Curve::Polyline(_)));
        assert!(far_fit.pcurve.defined_over((Umm(0.), Umm(0.6))));
        assert!(
            (far_fit.point(Umm(0.3)).0 - Point2::new(FAR_TRANSLATION + 0.3, FAR_TRANSLATION))
                .length()
                <= rounding::of(FAR_TRANSLATION)
        );
    }

    #[test]
    fn cubic_preserves_localized_coarse_sample_gap_missed_by_spline_grid() {
        const BUMP: f64 = 2e-4;
        // 1-span cubic spline on a plane uses 9 samples (k/8); place a bump at seed sample 1/64
        // that sits off the 1-span cubic grid.
        let surface = Surface::Plane(Plane);
        let circle = Curve::Circle(Circle::new(2., 2.).expect("arc"));
        let edge = crate::geometry::Placed::borrowing(&circle, golf_spaces::Rigid::IDENTITY);
        let range = (Umm(0.), Umm(2.));
        let mut sampled = sample_range_unwrapped(
            &surface,
            &golf_spaces::Rigid::IDENTITY,
            edge,
            range,
            &FitOptions::default(),
        )
        .expect("samples");
        sampled.samples[1].gap = BUMP;
        let track = Track {
            surface: &surface,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge,
            range,
            tolerance: 1e-6,
        };
        let fitted = cubic(
            &track,
            &FitOptions {
                tolerance: 1e-3,
                ..Default::default()
            },
            None,
            Target::Free,
            &sampled.samples,
            &std::cell::Cell::new(0.),
        )
        .expect("cubic fit");
        assert!(
            fitted.gap >= BUMP,
            "localized coarse seed gap was lost: {}",
            fitted.gap
        );
    }

    #[test]
    fn planar_polyline_trim_emits_polyline_in_plane_and_linear_nurbs_when_foreshortened() {
        const POINT_ROUNDING: f64 = 1e-12;
        let plane = Surface::Plane(Plane);
        let flat = Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                Point3::new(0., 0., 0.),
                Point3::new(1., 0., 0.),
                Point3::new(1., 2., 0.),
                Point3::new(0., 2., 0.),
            ])
            .expect("valid polyline"),
        );
        let flat_fit = fit_pcurve_range(
            &plane,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&flat, golf_spaces::Rigid::IDENTITY),
            (Umm(0.5), Umm(2.5)),
            &FitOptions::default(),
        )
        .expect("in-plane polyline trim");
        assert!(matches!(flat_fit.pcurve.curve(), Curve::Polyline(_)));
        assert_eq!(flat_fit.pcurve.origin(), 0.5);
        assert!((flat_fit.point(Umm(1.)).0 - Point2::new(1., 0.)).length() <= POINT_ROUNDING);

        // Tilted slightly out of z = 0 (within 1e-4 fit tolerance), foreshortening segments past
        // parameter rounding so exact corner parameters require a degree-1 NURBS.
        let tilted = Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                Point3::new(0., 0., 0.),
                Point3::new(1., 0., 5e-5),
                Point3::new(1., 2., 0.),
            ])
            .expect("valid tilted polyline"),
        );
        let corner_t = Point3::new(1., 0., 5e-5).length();
        let tilted_fit = fit_pcurve_range(
            &plane,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&tilted, golf_spaces::Rigid::IDENTITY),
            (Umm(0.25), Umm(corner_t + 1.5)),
            &FitOptions {
                tolerance: 1e-4,
                ..Default::default()
            },
        )
        .expect("foreshortened polyline trim");
        assert!(
            matches!(tilted_fit.pcurve.curve(), Curve::Nurbs(n) if n.nurbs().knots().degree() == 1),
            "{:?}",
            tilted_fit.pcurve
        );
        assert_eq!(tilted_fit.pcurve.origin(), 0.25);
        assert!(
            (tilted_fit.point(Umm(corner_t)).0 - Point2::new(1., 0.)).length() <= POINT_ROUNDING
        );
    }

    #[test]
    fn exact_pcurve_range_fits_trimmed_analytics_and_rejects_invalid_ranges() {
        const POINT_ROUNDING: f64 = 1e-12;
        let plane = Surface::Plane(Plane);
        let cylinder =
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("positive radius"));

        // Trimmed line on plane.
        let line = Curve::Line(Line::new(5.).expect("positive length"));
        let line_fit = exact_pcurve_range(
            &plane,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&line, golf_spaces::Rigid::IDENTITY),
            (Umm(1.2), Umm(3.7)),
            FIT_TOLERANCE,
        )
        .expect("valid range")
        .expect("exact line");
        assert_eq!(line_fit.pcurve.origin(), 1.2);
        assert_eq!(line_fit.pcurve.domain(), (Umm(1.2), Umm(3.7)));
        assert!((line_fit.point(Umm(2.5)).0 - Point2::new(2.5, 0.)).length() <= EXACT_ROUNDING);

        // Mirrored trimmed circle on plane.
        let circle = Curve::Circle(Circle::full(3.).expect("positive radius"));
        let flipped = golf_spaces::Rigid::new(Isometry3::rotation(Vector3::X * PI))
            .expect("finite placement");
        let arc_fit = exact_pcurve_range(
            &plane,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&circle, flipped),
            (Umm(2.), Umm(5.)),
            FIT_TOLERANCE,
        )
        .expect("valid range")
        .expect("exact mirrored circle");
        assert_eq!(arc_fit.pcurve.origin(), 2.);
        for t in [2., 3.5, 5.] {
            let raised = plane.point(arc_fit.point(Umm(t)));
            assert!((raised - flipped * circle.point(Umm(t))).length() <= POINT_ROUNDING);
        }

        // Trimmed ellipse on plane.
        let ellipse = Curve::Ellipse(Ellipse::new(3., 2., 0.2, 4.).expect("valid ellipse"));
        let ellipse_fit = exact_pcurve_range(
            &plane,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&ellipse, golf_spaces::Rigid::IDENTITY),
            (Umm(0.7), Umm(3.1)),
            FIT_TOLERANCE,
        )
        .expect("valid range")
        .expect("exact ellipse");
        assert_eq!(ellipse_fit.pcurve.origin(), 0.7);
        for t in [0.7, 1.9, 3.1] {
            let raised = plane.point(ellipse_fit.point(Umm(t)));
            assert!((raised - ellipse.point(Umm(t))).length() <= POINT_ROUNDING);
        }

        // Trimmed helix on cylinder.
        let helix = Curve::Sinusoid(helix_of(3.));
        let helix_fit = exact_pcurve_range(
            &cylinder,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&helix, golf_spaces::Rigid::IDENTITY),
            (Umm(3.), Umm(9.)),
            FIT_TOLERANCE,
        )
        .expect("valid range")
        .expect("exact helix");
        assert_eq!(helix_fit.pcurve.origin(), 3.);
        for t in [3., 6., 9.] {
            let raised = cylinder.point(helix_fit.point(Umm(t)));
            assert!((raised - helix.point(Umm(t))).length() <= POINT_ROUNDING);
        }

        // Invalid ranges rejected.
        assert!(
            exact_pcurve_range(
                &plane,
                &golf_spaces::Rigid::IDENTITY,
                crate::geometry::Placed::borrowing(&line, golf_spaces::Rigid::IDENTITY),
                (Umm(3.), Umm(1.)),
                FIT_TOLERANCE,
            )
            .is_err()
        );
        assert!(
            exact_pcurve_range(
                &plane,
                &golf_spaces::Rigid::IDENTITY,
                crate::geometry::Placed::borrowing(&line, golf_spaces::Rigid::IDENTITY),
                (Umm(0.), Umm(6.)),
                FIT_TOLERANCE,
            )
            .is_err()
        );
        let period = circle.period().expect("periodic");
        assert!(
            exact_pcurve_range(
                &plane,
                &golf_spaces::Rigid::IDENTITY,
                crate::geometry::Placed::borrowing(&circle, golf_spaces::Rigid::IDENTITY),
                (Umm(1e6), Umm(1e6 + period * 1.1)),
                FIT_TOLERANCE,
            )
            .is_err()
        );
    }

    #[test]
    fn check_parameter_range_bounds_hold_on_both_sides_and_at_large_shifts() {
        let slack_open = rounding::of(10.);
        assert!(
            crate::geometry::check_parameter_range(10., None, (Umm(-0.5 * slack_open), Umm(10.)))
                .is_ok()
        );
        assert!(
            crate::geometry::check_parameter_range(10., None, (Umm(-2. * slack_open), Umm(10.)))
                .is_err()
        );
        assert!(
            crate::geometry::check_parameter_range(
                10.,
                None,
                (Umm(0.), Umm(10. + 0.5 * slack_open))
            )
            .is_ok()
        );
        assert!(
            crate::geometry::check_parameter_range(
                10.,
                None,
                (Umm(0.), Umm(10. + 2. * slack_open))
            )
            .is_err()
        );

        let period = TAU;
        for shift in [-1e6, 0., 1e6] {
            let margin = rounding::period_margin(shift, shift + period, period);
            assert!(
                crate::geometry::check_parameter_range(
                    period,
                    Some(period),
                    (Umm(shift), Umm(shift + period + 0.5 * margin))
                )
                .is_ok()
            );
            assert!(
                crate::geometry::check_parameter_range(
                    period,
                    Some(period),
                    (Umm(shift), Umm(shift + period + 2. * margin))
                )
                .is_err()
            );
        }
    }

    #[test]
    fn midpoint_peak_gap_is_reported_by_exact_and_range_fits() {
        const PEAK_HEIGHT: f64 = 0.25;
        const GAP_ROUNDING: f64 = 1e-12;
        const GRID_STEPS: usize = 64;
        // Three-segment polyline peaking at parameter `half_leg` and returning to z = 0 at
        // `2 * half_leg`, with a long tail on z = 0 so a uniform 1-span cubic grid misses the
        // peak while chord-leaf corner sampling captures it.
        let half_leg = (0.25_f64 + PEAK_HEIGHT * PEAK_HEIGHT).sqrt();
        let tail_len = (2 * GRID_STEPS - 2) as f64 * half_leg;
        let pts = vec![
            Point3::new(0., 0., 0.),
            Point3::new(0.5, 0., PEAK_HEIGHT),
            Point3::new(1., 0., 0.),
            Point3::new(1. + tail_len, 0., 0.),
        ];
        let poly = Curve::Polyline(crate::geometry::Polyline::new(pts).expect("valid polyline"));
        let span = poly.span();
        let plane = Surface::Plane(Plane);
        let fitted = fit_pcurve_range(
            &plane,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&poly, golf_spaces::Rigid::IDENTITY),
            (Umm(0.), Umm(span)),
            &FitOptions {
                tolerance: FIT_TOLERANCE,
                ..Default::default()
            },
        )
        .expect("planar projection fits");
        assert!(
            (fitted.gap - PEAK_HEIGHT).abs() <= GAP_ROUNDING,
            "expected midpoint peak gap {PEAK_HEIGHT}, got {}",
            fitted.gap
        );

        // Even when simple candidates fail and a uniform 1-span cubic fit checks only grid and
        // midpoint parameters `>= L / 16 > 2 * half_leg` (all on `z = 0`), the rejected simple
        // candidate's midpoint peak gap is carried through into the returned fit.
        let knots = KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots");
        let flat_nurbs = Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(
            crate::nurbs::NurbsSurface::new(
                knots.clone(),
                knots,
                vec![
                    Point3::new(0., -1., 0.),
                    Point3::new(0., 1., 0.),
                    Point3::new(span + 2., -1., 0.),
                    Point3::new(span + 2., 1., 0.),
                ],
                None,
            )
            .expect("flat patch"),
        )));
        let bend_y = 0.1;
        // Match total span `2 * GRID_STEPS * half_leg` so the seed midpoint hits `half_leg` exactly.
        let exact_tail_x = (tail_len * tail_len / 4. - bend_y * bend_y).sqrt();
        let curve_poly = Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                Point3::new(0., 0., 0.),
                Point3::new(0.5, 0., PEAK_HEIGHT),
                Point3::new(1., 0., 0.),
                Point3::new(1. + exact_tail_x, bend_y, 0.),
                Point3::new(1. + 2. * exact_tail_x, 0., 0.),
            ])
            .expect("bent polyline"),
        );
        let curve_span = curve_poly.span();
        assert!((curve_span - span).abs() <= GAP_ROUNDING);
        let cubic_fit = fit_pcurve_range(
            &flat_nurbs,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&curve_poly, golf_spaces::Rigid::IDENTITY),
            (Umm(0.), Umm(curve_span)),
            &FitOptions {
                sampling: FitSampling::Uniform,
                tolerance: 1e-3,
                max_spans: 1,
                keep_best: true,
                ..Default::default()
            },
        )
        .expect("cubic fit completes");
        assert!(cubic_fit.method.is_some());
        assert!(
            (cubic_fit.gap - PEAK_HEIGHT).abs() <= GAP_ROUNDING,
            "rejected candidate midpoint gap lost across cubic fit: {}",
            cubic_fit.gap
        );

        // A failed coarse midpoint refinement (`Track::errors` returning `NaN` for error) must
        // never poison `mid_gap` with `NaN`.
        const FAR_Z: f64 = 1e160;
        let offset_line = Curve::Line(Line::new(1.).expect("unit line"));
        let offset_surf = Surface::Offset(Box::new(
            crate::geometry::Offset::new(
                std::sync::Arc::new(flat_nurbs),
                1.,
                [UVmm::new(0., 0.), UVmm::new(1., 1.)],
                &crate::geometry::OffsetOptions::default(),
            )
            .expect("offset flat patch"),
        ));
        let offset_track = Track {
            surface: &offset_surf,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(
                &offset_line,
                golf_spaces::Rigid::new(Isometry3::translation(0., 0., FAR_Z))
                    .expect("finite placement"),
            ),
            range: (Umm(0.), Umm(1.)),
            tolerance: FIT_TOLERANCE,
        };
        let offset_pcurve = Pcurve::new(
            Curve::Line(Line::new(1.).expect("line")),
            golf_spaces::Rigid::IDENTITY,
        );
        let far_samples = vec![
            Sample {
                t: Umm(0.),
                uv: UVmm::new(0., 0.5),
                foot: Point3::new(0., 0., 1.),
                gap: 0.,
            },
            Sample {
                t: Umm(1.),
                uv: UVmm::new(1., 0.5),
                foot: Point3::new(1., 0., 1.),
                gap: 0.,
            },
        ];
        let (errors, _, _, mid_gap) = offset_track.errors(&offset_pcurve, &far_samples, None);
        assert!(errors[0].is_nan());
        assert_eq!(mid_gap, 0.);

        // A narrow unprojectable spike on `[1/64, 2/64]` is resolved directly by angular sampling
        // and rejected as `Ambiguous`; partial `Sampler::samples` passes still record `PEAK_HEIGHT`
        // before failing and carry that peak through a subsequent cubic fit.
        let mid_span = 0.5 - 2. / 64.;
        let spike_knots = KnotVector::new(
            vec![
                0.,
                0.,
                0.,
                0.,
                1. / 64.,
                1. / 64.,
                1. / 64.,
                2. / 64.,
                2. / 64.,
                2. / 64.,
                0.5,
                0.5,
                0.5,
                1.,
                1.,
                1.,
                1.,
            ],
            3,
            false,
        )
        .expect("spike knots");
        let spike_curve = Curve::Nurbs(
            crate::geometry::NurbsCurve::new(
                crate::nurbs::NurbsCurve::new(
                    spike_knots,
                    vec![
                        Point3::new(0., 0., 1.),
                        Point3::new(1. / 192., 0., 1.),
                        Point3::new(2. / 192., 0., 1.),
                        Point3::new(1. / 64., 0., 1. + PEAK_HEIGHT),
                        Point3::new(4. / 192., 0., FAR_Z),
                        Point3::new(5. / 192., 0., FAR_Z),
                        Point3::new(2. / 64., 0., 1.),
                        Point3::new(2. / 64. + mid_span / 3., 0., 1.),
                        Point3::new(2. / 64. + 2. * mid_span / 3., 0., 1.),
                        Point3::new(0.5, 0., 1.),
                        Point3::new(0.5 + 1. / 6., 0., 1.),
                        Point3::new(0.5 + 2. / 6., 0., 1.),
                        Point3::new(1., 0.2, 1.),
                    ],
                    None,
                )
                .expect("spike nurbs"),
            )
            .expect("valid spike nurbs"),
        );
        // Angular sampling resolves the spike span directly and rejects the unprojectable spike.
        let spike_fit = fit_pcurve_range(
            &offset_surf,
            &golf_spaces::Rigid::IDENTITY,
            crate::geometry::Placed::borrowing(&spike_curve, golf_spaces::Rigid::IDENTITY),
            (Umm(0.), Umm(1.)),
            &FitOptions {
                sampling: FitSampling::Uniform,
                tolerance: FIT_TOLERANCE,
                ..Default::default()
            },
        );
        assert_eq!(spike_fit.err(), Some(FitError::Ambiguous));

        let spike_track = Track {
            surface: &offset_surf,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(&spike_curve, golf_spaces::Rigid::IDENTITY),
            range: (Umm(0.), Umm(1.)),
            tolerance: FIT_TOLERANCE,
        };
        let clean_track = Track {
            surface: &offset_surf,
            isometry: &golf_spaces::Rigid::IDENTITY,
            edge: crate::geometry::Placed::borrowing(
                &offset_line,
                golf_spaces::Rigid::new(Isometry3::translation(0., 0., 1.))
                    .expect("finite placement"),
            ),
            range: (Umm(0.), Umm(1.)),
            tolerance: FIT_TOLERANCE,
        };
        for sampling in [FitSampling::Uniform, FitSampling::Marching] {
            let shared_gap = std::cell::Cell::new(0.);
            let mut failing = numerical::Sampler::new(&spike_track, sampling, &[], &shared_gap);
            let partial = failing.samples(&[Umm(0.), Umm(1. / 64.), Umm(3. / 128.), Umm(1.)]);
            assert_eq!(partial.err(), Some(FitError::Ambiguous));
            assert!(
                (shared_gap.get() - PEAK_HEIGHT).abs() <= GAP_ROUNDING,
                "partial {sampling:?} sampling lost peak gap: {}",
                shared_gap.get()
            );
            let fallback = cubic(
                &clean_track,
                &FitOptions {
                    sampling,
                    tolerance: FIT_TOLERANCE,
                    ..Default::default()
                },
                None,
                Target::Free,
                &[],
                &shared_gap,
            )
            .expect("fallback cubic succeeds");
            assert!(
                (fallback.gap - PEAK_HEIGHT).abs() <= GAP_ROUNDING,
                "fallback {sampling:?} fit lost partial peak gap: {}",
                fallback.gap
            );
        }
    }

    #[test]
    fn trimmed_turning_specialization_respects_range_origin() {
        const POINT_ROUNDING: f64 = 1e-9;
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let clamped = |knots: Vec<f64>, degree| {
            crate::nurbs::KnotVector::new(knots, degree, false).expect("valid knots")
        };
        let quarter = [(1., 0., 1.), (1., 1., w), (0., 1., 1.)];
        let (points, weights): (Vec<_>, Vec<_>) = [0., 3.]
            .iter()
            .flat_map(|&z| {
                quarter
                    .iter()
                    .map(move |&(x, y, wt)| (Point3::new(2. * x, 2. * y, z), wt))
            })
            .unzip();
        let tube = crate::nurbs::NurbsSurface::new(
            clamped(vec![0., 0., 1., 1.], 1),
            clamped(vec![0., 0., 0., 1., 1., 1.], 2),
            points,
            Some(weights),
        )
        .expect("valid control points");
        let (tube, placed_tube) =
            crate::geometry::NurbsSurface::standardised(tube).expect("the tube has size");
        let placed_tube = golf_spaces::Rigid::new(placed_tube).expect("finite placement");
        let nurbs = Surface::Nurbs(Box::new(tube));
        let circle = Curve::Circle(Circle::full(2.).expect("circle"));
        let from = 0.5;
        let to = 2. * FRAC_PI_2 - 0.3;
        let fitted = fit_pcurve_range(
            &nurbs,
            &placed_tube,
            crate::geometry::Placed::borrowing(
                &circle,
                golf_spaces::Rigid::new(Isometry3::translation(0., 0., 1.5))
                    .expect("finite placement"),
            ),
            (Umm(from), Umm(to)),
            &FitOptions {
                tolerance: FIT_TOLERANCE,
                ..Default::default()
            },
        )
        .expect("trimmed turning fit");
        assert!(fitted.converged);
        assert_eq!(fitted.pcurve.origin(), from);
        assert!(matches!(fitted.pcurve.curve(), Curve::Mapped(_)));
        for k in 0..=8 {
            let t = from + (to - from) * k as f64 / 8.;
            let raised = placed_tube * nurbs.point(fitted.point(Umm(t)));
            let expected = circle.point(Umm(t)) + Vector3::new(0., 0., 1.5);
            assert!((raised - expected).length() <= POINT_ROUNDING);
        }
    }

    #[test]
    fn coalesce_params_merges_rounding_neighbors_and_along_of_stays_strict() {
        for shift in [0., 1e6] {
            let (from, to) = (shift, shift + 4.);
            let tol = rounding::of(rounding::range_size(from, to));
            let mid = shift + 2.;
            let merged = coalesce_params(
                [
                    from + 0.5 * tol,
                    mid,
                    mid + 0.5 * tol,
                    mid + 2. * tol,
                    to - 0.5 * tol,
                ],
                from,
                to,
            );
            assert_eq!(merged, vec![from, mid, mid + 2. * tol, to]);
        }

        let make = |t: f64, u: f64| Sample {
            t: Umm(t),
            uv: UVmm::new(u, 0.),
            foot: Point3::new(u, 0., 0.),
            gap: 0.,
        };
        assert!(Along::of(&[make(0., 0.), make(0.5, 0.5), make(1., 1.)], 1e-6).is_some());
        assert!(Along::of(&[make(0., 0.), make(0.01, 0.), make(1., 1.)], 1e-6).is_none());
        assert!(Along::of(&[make(0., 0.), make(0.5, 0.6), make(1., 0.5)], 1e-6).is_none());

        // Periodic surface knot crossings wrap interior knots into the shifted sample period.
        let shifted = [make(0., 10.2), make(1., 11.8)];
        let breaks = [vec![0.5], Vec::new()];
        let crossings = surface_knot_crossings(&shifted, &breaks, [Some(1.0), None]);
        assert_eq!(crossings.len(), 2);
        assert!((crossings[0] - (10.5 - 10.2) / 1.6).abs() <= 1e-12);
        assert!((crossings[1] - (11.5 - 10.2) / 1.6).abs() <= 1e-12);
    }

    #[test]
    fn multi_span_uneven_nurbs_catches_straight_error_between_coarse_samples() {
        const SPANS: usize = 12;
        const CHECK_STEPS: usize = 257;
        // Planar cubic B-spline with 12 spans in `u` and an unevenly spaced interior span
        // (concentrated inside one of the 12 spans so a 9-point coarse grid skips over it).
        let u_knots_vec = [0., 0., 0., 0.]
            .into_iter()
            .chain((1..SPANS).flat_map(|i| [i as f64; 3]))
            .chain([SPANS as f64; 4])
            .collect_vec();
        let u_knots = KnotVector::new(u_knots_vec, 3, false).expect("cubic u knots");
        let v_knots = KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear v knots");
        let mut xs = Vec::with_capacity(3 * SPANS + 1);
        for span in 0..SPANS {
            let x0 = span as f64;
            if span == 5 {
                // Odd-like cubic distortion inside span 5: matches linear at endpoints and midpoint
                // while departing strongly at quarter points.
                xs.push(x0);
                xs.push(x0 + 0.05);
                xs.push(x0 + 0.95);
            } else {
                xs.push(x0);
                xs.push(x0 + 1. / 3.);
                xs.push(x0 + 2. / 3.);
            }
        }
        xs.push(SPANS as f64);
        let points = xs
            .iter()
            .flat_map(|&x| [Point3::new(x, -1., 0.), Point3::new(x, 1., 0.)])
            .collect_vec();
        let patch = crate::nurbs::NurbsSurface::new(u_knots, v_knots, points, None)
            .expect("multi-span planar nurbs");
        let surface = Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(patch)));
        let line = Curve::Line(Line::new(SPANS as f64).expect("positive length"));
        let edge = crate::geometry::Placed::borrowing(&line, golf_spaces::Rigid::IDENTITY);
        let options = FitOptions {
            tolerance: 1e-6,
            ..Default::default()
        };
        let fitted = fit_pcurve(&surface, &golf_spaces::Rigid::IDENTITY, edge, &options)
            .expect("uneven multi-span nurbs fits");
        assert!(fitted.converged);
        assert!(fitted.target_met);
        assert!(
            !matches!(fitted.pcurve.curve(), Curve::Line(_)),
            "linear candidate must not bypass uneven interior surface span"
        );
        for i in 0..=CHECK_STEPS {
            let t = Umm(SPANS as f64 * i as f64 / CHECK_STEPS as f64);
            let raised = surface.point(fitted.point(t));
            let err = (raised - edge.point(t)).length();
            assert!(
                err <= options.tolerance,
                "pcurve error {err:e} exceeds tolerance at t={}",
                t.0
            );
        }
    }
}
