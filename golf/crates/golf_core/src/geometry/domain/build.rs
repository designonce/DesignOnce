/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Building a face's domain from its edges: known pcurves kept, the rest fitted,
//! seams left out, and the loops closed.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use itertools::Itertools;

use super::Domain;
use super::DomainError;
use super::EdgeId;
use super::Open;
use super::VertexId;
use super::close;
use super::close::Cell;
use super::close::CutPiece;
use super::close::CutTransition;
use super::close::ParameterLimits;
use super::close::RawCrossing;
use super::close::Side;
use crate::geometry::Curve;
use crate::geometry::FitError;
use crate::geometry::FitOptions;
use crate::geometry::Fitted;
use crate::geometry::Isometry;
use crate::geometry::Line;
use crate::geometry::Pcurve;
use crate::geometry::PlacedRef;
use crate::geometry::ProjectionRequest;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::check_parameter_range;
use crate::geometry::fit_pcurve_range;
use crate::geometry::pcurve::fit::MAX_ADAPTIVE_HALVINGS;
use crate::geometry::pcurve::fit::Sample;
use crate::geometry::pcurve::fit::SampledRange;
use crate::geometry::pcurve::fit::evaluate_pcurve_fit;
use crate::geometry::pcurve::fit::fit_piece_from_samples;
use crate::geometry::pcurve::fit::interpolate_uv;
use crate::geometry::pcurve::fit::largest;
use crate::geometry::pcurve::fit::piece_turns;
use crate::geometry::pcurve::fit::sample_range_unwrapped;
use crate::geometry::pcurve::fit::try_simple_from_samples;

/// Maximum bisection steps when refining a 3D-to-UV periodic cut crossing.
const CROSSING_BISECTIONS: usize = 64;
/// Number of evenly spaced samples checked on a fitted piece to detect uncaptured cell escapes.
const POST_FIT_CHECKS: usize = 65;
/// Fractional probes evaluated across a suspect chord leaf, endpoints included.
const LEAF_PROBES: [f64; 5] = [0., 0.25, 0.5, 0.75, 1.];
/// Factor combining two adjacent crossing solver requests into a local coincidence bound.
const COINCIDENCE_SOLVER_FACTOR: f64 = 2.;

/// One use of an edge by a face's loop, as [`face_domain`] takes it.
#[derive(Clone, Copy, Debug)]
pub struct DomainEdge<'a> {
    /// The caller's identifier for the edge.
    pub edge: EdgeId,
    /// The edge's own curve, to fit a pcurve to where none is known.
    pub view: Option<PlacedRef<'a, Curve<Vector3>>>,
    /// Whether the loop runs along the edge from its end to its start.
    pub reversed: bool,
    /// The part of the curve the edge covers, in increasing `u`. Unknown pcurves are fitted over
    /// this range.
    pub range: (Umm, Umm),
    /// The vertices at the edge's start and end, as the edge runs.
    pub ends: [VertexId; 2],
    /// A pcurve construction already knows, sharing the edge's `u`; fitted where `None`.
    pub known: Option<&'a Pcurve>,
    /// The curve's uncertainty, in millimetres, used when deciding whether to refine its pcurve.
    pub tolerance: f64,
    /// Where the vertices at the edge's start and end are, in the frame `isometry` places the
    /// surface in, where they are known.
    pub points: Option<[Point3; 2]>,
}

/// Choices and limits for [`face_domain`].
#[derive(Clone, Copy, Debug)]
pub struct DomainOptions {
    /// How pcurves are fitted to edges that have none.
    pub fit: FitOptions,
    /// How far apart two points can be and still be one, in space and in the face's parameters.
    pub tolerance: f64,
}

/// How a face's domain was made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DomainReport {
    /// The furthest a fitted pcurve, raised onto the surface, was found from its edge.
    pub error: f64,
    /// The furthest an edge was found from the surface.
    pub gap: f64,
    /// Edges used twice by the face, a period apart, that its domain no longer uses.
    pub seams: Vec<EdgeId>,
    /// Whether a pcurve was accepted within input uncertainty without reaching its target.
    pub loosened: bool,
    /// Fitted pcurves kept short of the tolerance, where the options keep the best.
    pub missed: usize,
    /// Pcurves fitted, as against known.
    pub fitted: usize,
    /// Each pcurve fitted and each seam left out.
    pub record: golf_spaces::Record,
}

/// The domain of a face on `surface`, which `isometry` places in the edges' frame, bounded by
/// `loops`. Each loop's coedges end where the next starts.
///
/// One [`EdgeId`] names one edge: a pcurve fitted over an edge's range is reused for another use
/// of it with the same curve, placement, range and tolerance, each moved into its own period.
pub fn face_domain(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    same_sense: bool,
    loops: &[Vec<DomainEdge<'_>>],
    options: &DomainOptions,
) -> Result<(Domain, DomainReport), DomainError> {
    face_domain_and_fits(surface, isometry, same_sense, loops, options, None)
}

/// What a use's fitted pcurve was found to be from its edge, as [`crate::geometry::precision`]
/// describes.
#[derive(Clone, Copy, Debug)]
pub(in crate::geometry) struct UseFit {
    /// The furthest the edge's curve was found from the surface at the fit's samples over the
    /// edge's range; `None` if the fit failed or reported a non-finite gap.
    pub curve_to_surface: Option<f64>,
    /// Largest gap and strip area of the fitted trim before closure.
    pub strip: Option<(f64, crate::geometry::precision::StripSamples)>,
}

/// [`face_domain`], also writing to `fits_out`, where given, a row for each loop, with each use's
/// [`UseFit`] where its pcurve was fitted, as far as the loops were read before any failure.
pub(in crate::geometry) fn face_domain_and_fits(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    same_sense: bool,
    loops: &[Vec<DomainEdge<'_>>],
    options: &DomainOptions,
    fits_out: Option<&mut Vec<Vec<Option<UseFit>>>>,
) -> Result<(Domain, DomainReport), DomainError> {
    let periods = surface.periods();
    if !periods.iter().any(Option::is_some) {
        return non_periodic_face_domain(surface, isometry, same_sense, loops, options, fits_out);
    }
    periodic_face_domain(surface, isometry, same_sense, loops, options, fits_out)
}

fn non_periodic_face_domain(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    same_sense: bool,
    loops: &[Vec<DomainEdge<'_>>],
    options: &DomainOptions,
    mut fits_out: Option<&mut Vec<Vec<Option<UseFit>>>>,
) -> Result<(Domain, DomainReport), DomainError> {
    let measure = fits_out.is_some();
    let mut report = DomainReport::default();
    let mut opens = Vec::with_capacity(loops.len());
    let mut fits = HashMap::<EdgeId, (FitInput, Fitted)>::new();
    for l in loops {
        if let Some(rows) = fits_out.as_deref_mut() {
            rows.push(Vec::with_capacity(l.len()));
        }
        let mut open = Vec::with_capacity(l.len());
        for use_ in l {
            let pcurve = match use_.known {
                Some(known) => {
                    if let Some(row) = fits_out.as_deref_mut().and_then(|rows| rows.last_mut()) {
                        row.push(None);
                    }
                    known.clone()
                }
                None => {
                    let view = use_.view.ok_or(DomainError::NoPcurve(use_.edge))?;
                    let fit = FitOptions {
                        curve_tolerance: options.fit.curve_tolerance.max(use_.tolerance),
                        ..options.fit
                    };
                    let (input, fitted) = match fits.entry(use_.edge) {
                        Entry::Occupied(held) if held.get().0.matches(use_, view) => {
                            held.into_mut()
                        }
                        entry => {
                            let fitted =
                                fit_pcurve_range(surface, isometry, view, use_.range, &fit)
                                    .map_err(DomainError::Fit)?;
                            let measured = measure.then_some((surface, isometry, &fitted));
                            let input = FitInput::of(use_, view, measured);
                            entry.insert_entry((input, fitted)).into_mut()
                        }
                    };
                    let (input, fitted) = (&*input, &*fitted);
                    if let Some(row) = fits_out.as_deref_mut().and_then(|rows| rows.last_mut()) {
                        row.push(input.found);
                    }
                    apply_fit_report(
                        &mut report,
                        fitted.error,
                        fitted.gap,
                        fitted.converged,
                        fitted.converged && !fitted.target_met,
                        fit.target(),
                    );
                    fitted.pcurve.clone()
                }
            };
            let (low, high) = use_.range;
            let [a, b] = use_.ends;
            let (start_vertex, end_vertex) = match use_.reversed {
                false => (a, b),
                true => (b, a),
            };
            let at = use_
                .points
                .map(|ps| ps.map(|p| isometry.inverse_transform_point(p)));
            let start_at = at.map(|[a, b]| if use_.reversed { b } else { a });
            open.push(Open {
                edge: use_.edge,
                reversed: use_.reversed,
                pcurve,
                range: (low.0, high.0),
                start: start_vertex,
                end: end_vertex,
                start_at,
            });
        }
        opens.push(open);
    }
    let domain = close::close(surface, same_sense, &opens, options.tolerance)?;
    Ok((domain, report))
}

fn apply_fit_report(
    report: &mut DomainReport,
    error: f64,
    gap: f64,
    converged: bool,
    loosened: bool,
    target: f64,
) {
    report.fitted += 1;
    report.error = largest([report.error, error].into_iter());
    report.gap = largest([report.gap, gap].into_iter());
    report.missed += usize::from(!converged);
    report.loosened |= loosened;
    report.record = report.record.with(golf_spaces::Event {
        kind: golf_spaces::EventKind::Approximation,
        what: "pcurve fitted".into(),
        requested: Some(target),
        achieved: golf_spaces::Error::estimated(error),
    });
}

#[derive(Clone, Debug)]
struct OccurrenceReport {
    error: f64,
    gap: f64,
    converged: bool,
    loosened: bool,
    target: f64,
    use_fit: Option<UseFit>,
}

struct MeasureTarget<'a> {
    view: PlacedRef<'a, Curve<Vector3>>,
    range: (Umm, Umm),
    surface: &'a Surface,
    isometry: &'a golf_spaces::Rigid<Isometry<3>>,
}

struct SeamSplit<'a> {
    rejoined: Vec<Vec<PreUse<'a>>>,
    seams: Vec<EdgeId>,
    omitted: Vec<PreUse<'a>>,
}

impl OccurrenceReport {
    fn from_single(fitted: &Fitted, target: f64, measured: Option<MeasureTarget<'_>>) -> Self {
        let use_fit = measured.map(|m| UseFit {
            curve_to_surface: Some(fitted.gap).filter(|g| g.is_finite()),
            strip: crate::geometry::precision::strip_samples(
                m.range,
                m.surface,
                Some(&fitted.pcurve),
                |u| m.isometry.inverse_transform_point(m.view.point(u)),
            ),
        });
        Self {
            error: fitted.error,
            gap: fitted.gap,
            converged: fitted.converged,
            loosened: fitted.converged && !fitted.target_met,
            target,
            use_fit,
        }
    }

    fn apply(&self, report: &mut DomainReport) {
        apply_fit_report(
            report,
            self.error,
            self.gap,
            self.converged,
            self.loosened,
            self.target,
        );
    }
}

fn measure_domain_coedges(
    target: MeasureTarget<'_>,
    gap: f64,
    coedges: &[&super::DomainCoedge],
) -> UseFit {
    let mut by_param = coedges
        .iter()
        .map(|c| {
            let (a, b) = c.ends();
            ((a.0.min(b.0), a.0.max(b.0)), &c.pcurve)
        })
        .collect_vec();
    by_param.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
    UseFit {
        curve_to_surface: Some(gap).filter(|g| g.is_finite()),
        strip: crate::geometry::precision::strip_samples_pieces(
            target.range,
            target.surface,
            &by_param,
            |u| {
                target
                    .isometry
                    .inverse_transform_point(target.view.point(u))
            },
        ),
    }
}

#[derive(Clone)]
struct PreUse<'a> {
    loop_idx: usize,
    use_idx: usize,
    use_: DomainEdge<'a>,
    view: Option<PlacedRef<'a, Curve<Vector3>>>,
    fit: FitOptions,
    period_shift: Vector2,
    /// Directed UV samples along traversal order, shifted into this loop's continuous sheet.
    samples: Vec<(f64, Point2)>,
    /// Cached unshifted increasing-`t` samples for unknown edges.
    base_sampled: Option<SampledRange>,
    start: VertexId,
    end: VertexId,
    start_at: Option<Point3>,
}

impl PreUse<'_> {
    fn ends(&self) -> (f64, f64) {
        let (low, high) = self.use_.range;
        match self.use_.reversed {
            false => (low.0, high.0),
            true => (high.0, low.0),
        }
    }

    fn midpoint_uv(
        &self,
        surface: &Surface,
        isometry: &golf_spaces::Rigid<Isometry<3>>,
    ) -> Result<Point2, DomainError> {
        let (low, high) = self.use_.range;
        let mid = Umm((low.0 + high.0) / 2.);
        if let Some(known) = self.use_.known {
            return Ok(known.point(mid).0 + self.period_shift);
        }
        if let Some(sampled) = &self.base_sampled {
            if let Ok(idx) = sampled
                .samples
                .binary_search_by(|s| s.t.0.total_cmp(&mid.0))
            {
                return Ok(sampled.samples[idx].uv.0 + self.period_shift);
            }
            if let Some(view) = self.view {
                let hint = interpolate_uv(&sampled.samples, mid.0);
                let local = isometry.inverse_transform_point(view.point(mid));
                let uv = surface
                    .project_within(&local, hint, self.fit.target())
                    .map_err(|_| DomainError::Fit(FitError::Ambiguous))?;
                return Ok(uv.0 + self.period_shift);
            }
        }
        Err(DomainError::NoPcurve(self.use_.edge))
    }
}

fn periodic_face_domain(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    same_sense: bool,
    loops: &[Vec<DomainEdge<'_>>],
    options: &DomainOptions,
    mut fits_out: Option<&mut Vec<Vec<Option<UseFit>>>>,
) -> Result<(Domain, DomainReport), DomainError> {
    let measure = fits_out.is_some();
    let periods = surface.periods();
    let loops_given = loops
        .iter()
        .map(|l| l.iter().map(|u| u.edge).collect_vec())
        .collect_vec();
    type OccTarget<'a> = (PlacedRef<'a, Curve<Vector3>>, (Umm, Umm));
    let mut occ_reports: Vec<Vec<Option<OccurrenceReport>>> =
        loops.iter().map(|l| vec![None; l.len()]).collect();
    let mut occ_targets: Vec<Vec<Option<OccTarget<'_>>>> =
        loops.iter().map(|l| vec![None; l.len()]).collect();
    let base_row = fits_out.as_deref().map_or(0, Vec::len);
    if let Some(rows) = fits_out.as_deref_mut() {
        rows.extend(loops.iter().map(|l| vec![None; l.len()]));
    }

    // Stage A: coarse unwrapped sampling (cached per `(EdgeId, FitInput)`) and loop alignment.
    let mut sampled_cache = HashMap::<EdgeId, (FitInput, SampledRange)>::new();
    let mut pre_loops = Vec::with_capacity(loops.len());
    for (loop_idx, l) in loops.iter().enumerate() {
        let mut previous_end: Option<UVmm> = None;
        let mut row = Vec::with_capacity(l.len());
        for (use_idx, &use_) in l.iter().enumerate() {
            let fit = FitOptions {
                curve_tolerance: options.fit.curve_tolerance.max(use_.tolerance),
                ..options.fit
            };
            let (low, high) = use_.range;
            let (from, to) = match use_.reversed {
                false => (low.0, high.0),
                true => (high.0, low.0),
            };
            let (view, base_sampled, raw_directed) = match use_.known {
                Some(known) => (None, None, close::sample_pcurve(known, from, to, periods)),
                None => {
                    let view = use_.view.ok_or(DomainError::NoPcurve(use_.edge))?;
                    check_parameter_range(view.span(), view.geometry.period(), use_.range)?;
                    let sampled = match sampled_cache.entry(use_.edge) {
                        Entry::Occupied(held) if held.get().0.matches(&use_, view) => {
                            held.get().1.clone()
                        }
                        entry => {
                            let sampled =
                                sample_range_unwrapped(surface, isometry, view, use_.range, &fit)
                                    .map_err(DomainError::Fit)?;
                            let key = FitInput::of(&use_, view, None);
                            entry.insert_entry((key, sampled.clone()));
                            sampled
                        }
                    };
                    let mut directed = sampled
                        .samples
                        .iter()
                        .map(|s| (s.t.0, s.uv.0))
                        .collect_vec();
                    if use_.reversed {
                        directed.reverse();
                    }
                    (Some(view), Some(sampled), directed)
                }
            };
            let start_uv = raw_directed.first().map_or(Point2::ZERO, |&(_, p)| p);
            let period_shift = match previous_end {
                Some(prev) => UVmm(start_uv).period_offset(prev, periods),
                None => Vector2::ZERO,
            };
            let samples = raw_directed
                .into_iter()
                .map(|(t, p)| (t, p + period_shift))
                .collect_vec();
            previous_end = samples.last().map(|&(_, p)| UVmm(p));
            let [a, b] = use_.ends;
            let (start, end) = match use_.reversed {
                false => (a, b),
                true => (b, a),
            };
            let start_at = use_
                .points
                .map(|ps| ps.map(|p| isometry.inverse_transform_point(p)))
                .map(|[a, b]| if use_.reversed { b } else { a });
            row.push(PreUse {
                loop_idx,
                use_idx,
                use_,
                view,
                fit,
                period_shift,
                samples,
                base_sampled,
                start,
                end,
                start_at,
            });
        }
        pre_loops.push(row);
    }

    // Stage B: seam detection and removal before cutting.
    let vertices = pre_loops
        .iter()
        .flatten()
        .filter_map(|p| Some((p.start, p.start_at?)))
        .collect::<HashMap<_, _>>();
    let SeamSplit {
        rejoined,
        seams,
        omitted: omitted_seams,
    } = without_seams_pre(surface, isometry, pre_loops, options.tolerance)?;

    // Fit omitted unknown seam edges once over their full range for exact report/UseFit accounting.
    let mut seam_fits = HashMap::<EdgeId, (FitInput, OccurrenceReport)>::new();
    for pre in omitted_seams {
        if pre.use_.known.is_some() {
            continue;
        }
        let view = pre.view.ok_or(DomainError::NoPcurve(pre.use_.edge))?;
        let report_entry = match seam_fits.entry(pre.use_.edge) {
            Entry::Occupied(held) if held.get().0.matches(&pre.use_, view) => held.get().1.clone(),
            entry => {
                let sampled = pre
                    .base_sampled
                    .as_ref()
                    .ok_or(DomainError::NoPcurve(pre.use_.edge))?;
                let fitted = fit_piece_from_samples(
                    surface,
                    isometry,
                    view,
                    pre.use_.range,
                    sampled,
                    &pre.fit,
                    false,
                )
                .map_err(DomainError::Fit)?;
                let occ = OccurrenceReport::from_single(
                    &fitted,
                    pre.fit.target(),
                    measure.then_some(MeasureTarget {
                        view,
                        range: pre.use_.range,
                        surface,
                        isometry,
                    }),
                );
                entry.insert_entry((FitInput::of(&pre.use_, view, None), occ.clone()));
                occ
            }
        };
        if let Some(rows) = fits_out.as_deref_mut() {
            rows[base_row + pre.loop_idx][pre.use_idx] = report_entry.use_fit;
        }
        occ_reports[pre.loop_idx][pre.use_idx] = Some(report_entry);
    }

    // Choose cell from remaining non-seam unwrapped samples, then slice & fit per piece.
    let uv_samples = rejoined
        .iter()
        .map(|l| {
            l.iter()
                .map(|p| p.samples.iter().map(|&(_, uv)| uv).collect_vec())
                .collect_vec()
        })
        .collect_vec();
    let cell = close::cell_for(surface, same_sense, &uv_samples, options.tolerance);

    let mut piece_loops = Vec::with_capacity(rejoined.len());
    for l in rejoined {
        let mut loop_pieces = Vec::new();
        for pre in l {
            if let Some(known) = pre.use_.known {
                let open = Open {
                    edge: pre.use_.edge,
                    reversed: pre.use_.reversed,
                    pcurve: known
                        .translated(pre.period_shift)
                        .map_err(crate::geometry::GeometryError::from)?,
                    range: (pre.use_.range.0.0, pre.use_.range.1.0),
                    start: pre.start,
                    end: pre.end,
                    start_at: pre.start_at,
                };
                loop_pieces.extend(close::split_known(&cell, &open, &pre.samples)?);
                continue;
            }
            let view = pre.view.ok_or(DomainError::NoPcurve(pre.use_.edge))?;
            let base = pre
                .base_sampled
                .as_ref()
                .ok_or(DomainError::NoPcurve(pre.use_.edge))?;
            // Whole-range `exact` / `straight` fast path: if one analytic/straight pcurve covers
            // the edge and slices cleanly into in-cell pieces, skip per-piece fitting.
            if let Some(fitted) =
                try_simple_from_samples(surface, isometry, view, pre.use_.range, base, &pre.fit)
                    .map_err(DomainError::Fit)?
            {
                let moved = fitted
                    .pcurve
                    .translated(pre.period_shift)
                    .map_err(crate::geometry::GeometryError::from)?;
                let (from, to) = pre.ends();
                let open = Open {
                    edge: pre.use_.edge,
                    reversed: pre.use_.reversed,
                    pcurve: moved,
                    range: (pre.use_.range.0.0, pre.use_.range.1.0),
                    start: pre.start,
                    end: pre.end,
                    start_at: pre.start_at,
                };
                let fitted_samples = close::sample_pcurve(&open.pcurve, from, to, periods);
                if let Ok(mut pieces) = close::split_known(&cell, &open, &fitted_samples) {
                    let fast_valid = pieces.iter().all(|p| {
                        let (t_lo, t_hi) = (p.from.min(p.to), p.from.max(p.to));
                        p.pcurve.domain() == (Umm(t_lo), Umm(t_hi))
                            && find_cell_escape(&cell, &p.pcurve, p.from, p.to).is_none()
                    });
                    if fast_valid {
                        for p in &mut pieces {
                            p.occ = Some((pre.loop_idx, pre.use_idx));
                        }
                        let occ = OccurrenceReport {
                            error: fitted.error,
                            gap: fitted.gap,
                            converged: fitted.converged,
                            loosened: fitted.converged && !fitted.target_met,
                            target: pre.fit.target(),
                            use_fit: None,
                        };
                        occ_targets[pre.loop_idx][pre.use_idx] = Some((view, pre.use_.range));
                        occ_reports[pre.loop_idx][pre.use_idx] = Some(occ);
                        loop_pieces.extend(pieces);
                        continue;
                    }
                }
            }

            // 3D->UV crossing split -> per-piece `fit_from_samples`.
            let (pieces, occ) = split_and_fit_unknown(&cell, surface, isometry, &pre)?;
            occ_targets[pre.loop_idx][pre.use_idx] = Some((view, pre.use_.range));
            occ_reports[pre.loop_idx][pre.use_idx] = Some(occ);
            loop_pieces.extend(pieces);
        }
        piece_loops.push(loop_pieces);
    }

    // Aggregate DomainReport in original input loop order, followed by seam repair events.
    let mut report = DomainReport::default();
    occ_reports
        .iter()
        .flatten()
        .flatten()
        .for_each(|occ| occ.apply(&mut report));
    for _ in &seams {
        report.record = report.record.with(golf_spaces::Event {
            kind: golf_spaces::EventKind::Repair,
            what: "seam edge left out of the domain".into(),
            requested: None,
            achieved: golf_spaces::Error::ZERO,
        });
    }
    report.seams = seams;

    let (domain, coedge_occs) =
        close::close_pieces_with_map(&cell, &loops_given, piece_loops, &vertices)?;
    if let Some(rows) = fits_out {
        let by_occ = domain
            .loops()
            .iter()
            .zip(&coedge_occs)
            .flat_map(|(dom_loop, occ_loop)| dom_loop.coedges.iter().zip(occ_loop))
            .filter_map(|(coedge, &occ)| occ.map(|key| (key, coedge)))
            .fold(
                HashMap::<(usize, usize), Vec<&super::DomainCoedge>>::new(),
                |mut map, (key, coedge)| {
                    map.entry(key).or_default().push(coedge);
                    map
                },
            );
        for ((loop_idx, use_idx), coedges) in by_occ {
            if let (Some(occ), Some((view, range))) = (
                &occ_reports[loop_idx][use_idx],
                occ_targets[loop_idx][use_idx],
            ) {
                rows[base_row + loop_idx][use_idx] = Some(measure_domain_coedges(
                    MeasureTarget {
                        view,
                        range,
                        surface,
                        isometry,
                    },
                    occ.gap,
                    &coedges,
                ));
            }
        }
    }
    Ok((domain, report))
}

/// Removes seam uses before cutting and rejoins the remaining uses into closed loops.
fn without_seams_pre<'a>(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    loops: Vec<Vec<PreUse<'a>>>,
    tolerance: f64,
) -> Result<SeamSplit<'a>, DomainError> {
    let periods = surface.periods();
    let uses =
        loops
            .iter()
            .flatten()
            .fold(HashMap::<EdgeId, Vec<&PreUse<'a>>>::new(), |mut map, u| {
                map.entry(u.use_.edge).or_default().push(u);
                map
            });
    let mut seams = uses
        .into_iter()
        .filter_map(|(edge, list)| {
            let [a, b] = list.as_slice() else {
                return None;
            };
            if a.use_.reversed == b.use_.reversed || a.use_.range != b.use_.range {
                return None;
            }
            let pair = (|| -> Result<Option<EdgeId>, DomainError> {
                let uv_a = a.midpoint_uv(surface, isometry)?;
                let uv_b = b.midpoint_uv(surface, isometry)?;
                let offset = uv_b - uv_a;
                let whole = (0..2).all(|axis| match periods[axis] {
                    Some(period) => {
                        let turns = (offset[axis] / period).round();
                        (offset[axis] - turns * period).abs() <= tolerance
                    }
                    None => offset[axis].abs() <= tolerance,
                });
                Ok(whole.then_some(edge))
            })();
            pair.transpose()
        })
        .collect::<Result<Vec<_>, DomainError>>()?;
    seams.sort();
    if seams.is_empty() {
        return Ok(SeamSplit {
            rejoined: loops,
            seams,
            omitted: Vec::new(),
        });
    }
    let mut rejoined = Vec::new();
    let mut omitted = Vec::new();
    for l in loops {
        let Some(first) = l.iter().position(|u| seams.contains(&u.use_.edge)) else {
            rejoined.push(l);
            continue;
        };
        let mut rotated = l;
        rotated.rotate_left(first + 1);
        let mut runs: Vec<Vec<PreUse<'a>>> = Vec::new();
        let mut run = Vec::new();
        for item in rotated {
            if seams.contains(&item.use_.edge) {
                omitted.push(item);
                runs.push(core::mem::take(&mut run));
            } else {
                run.push(item);
            }
        }
        runs.retain(|r| !r.is_empty());
        while let Some(mut chain) = runs.pop() {
            loop {
                let (start, end) = (chain[0].start, chain[chain.len() - 1].end);
                if start == end {
                    break;
                }
                let Some(next) = runs.iter().position(|r| r[0].start == end) else {
                    return Err(DomainError::Open(end));
                };
                chain.extend(runs.swap_remove(next));
            }
            rejoined.push(chain);
        }
    }
    Ok(SeamSplit {
        rejoined,
        seams,
        omitted,
    })
}

#[derive(Clone, Copy)]
struct PeriodicContext<'a> {
    cell: &'a Cell<'a>,
    surface: &'a Surface,
    isometry: &'a golf_spaces::Rigid<Isometry<3>>,
    view: PlacedRef<'a, Curve<Vector3>>,
    pre: &'a PreUse<'a>,
}

#[derive(Clone, Copy)]
struct PieceBounds {
    from: f64,
    to: f64,
    enters: Option<Side>,
    leaves: Option<Side>,
    start_uv: Option<Point2>,
    end_uv: Option<Point2>,
    start_vertex: Option<VertexId>,
    end_vertex: Option<VertexId>,
    top_level: bool,
}

/// Refined 3D-to-UV periodic cut crossing keeping measured sample separate from snapped covertex.
struct Crossing3D {
    t: f64,
    axis: usize,
    direction: i64,
    sample: Sample,
    incident_other_cell: i64,
}

fn project_on_sheet(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    view: PlacedRef<'_, Curve<Vector3>>,
    t: f64,
    hint: UVmm,
    request: ProjectionRequest,
    fallback_tol: f64,
) -> Result<Sample, DomainError> {
    let local = isometry.inverse_transform_point(view.point(Umm(t)));
    let uv = match surface.project_for(&local, Some(hint), request) {
        Ok(uv) => uv,
        Err(crate::geometry::ProjectError::Unsettled)
            if matches!(request, ProjectionRequest::Foot(_)) =>
        {
            surface
                .project_within(&local, Some(hint), fallback_tol)
                .map_err(|_| DomainError::Fit(FitError::Ambiguous))?
        }
        Err(_) => return Err(DomainError::Fit(FitError::Ambiguous)),
    };
    let uv = uv.nearest_period(hint, surface.periods());
    let foot = surface.point(uv);
    Ok(Sample {
        t: Umm(t),
        uv,
        foot,
        gap: (foot - local).length(),
    })
}

/// Returns `(uv_stop, uv_limit, param_request)` for crossing refinement along `axis` at `uv`,
/// guaranteeing `uv_stop <= uv_limit` and deriving `param_request` from `fit`'s caller tolerances.
fn crossing_uv_bounds(
    surface: &Surface,
    uv: UVmm,
    axis: usize,
    period: f64,
    uv_scale: f64,
    fit: &FitOptions,
) -> Result<(f64, f64, f64), DomainError> {
    let derivs = surface.derivatives(uv);
    let [_, s_max] = rounding::stretches(derivs);
    let axis_stretch = derivs[axis].length();
    let uv_floor = rounding::of(uv_scale);
    if axis_stretch > rounding::of(s_max) {
        let uv_limit = rounding::to_uv(fit.allowance(), axis_stretch)
            .ok_or(DomainError::Fit(FitError::Ambiguous))?
            .max(uv_floor);
        let uv_need = rounding::to_uv(fit.target(), axis_stretch)
            .ok_or(DomainError::Fit(FitError::Ambiguous))?;
        let param_req = rounding::stop(uv_need, uv_scale).min(uv_limit);
        let uv_stop = uv_floor.min(uv_limit);
        return Ok((uv_stop, uv_limit, param_req));
    }
    let deg_floor = rounding::of(uv_scale.max(period));
    if let Some(uv_limit) = rounding::to_uv(fit.allowance(), s_max)
        && let Some(uv_need) = rounding::to_uv(fit.target(), s_max)
        && uv_limit.is_finite()
        && uv_need.is_finite()
    {
        let uv_limit = uv_limit.max(deg_floor);
        let uv_need = uv_need.max(uv_floor);
        let param_req = rounding::stop(uv_need, uv_scale).min(uv_limit);
        let uv_stop = uv_floor.min(uv_limit);
        return Ok((uv_stop, uv_limit, param_req));
    }
    Ok((rounding::floor(uv_scale), deg_floor, deg_floor))
}

fn verify_crossing_sample(
    surface: &Surface,
    fit: &FitOptions,
    axis: usize,
    boundary: f64,
    period: f64,
    uv_scale: f64,
    sample: Sample,
) -> Result<Sample, DomainError> {
    let mut snapped_uv = sample.uv.0;
    snapped_uv[axis] = boundary;
    let raised_snapped = surface.point(UVmm(snapped_uv));
    let raised_move = (raised_snapped - sample.foot).length();
    let spatial_size = rounding::size_of([sample.foot, raised_snapped]);
    let spatial_limit = fit.allowance() + rounding::of(spatial_size);
    let uv_move = (sample.uv.0[axis] - boundary).abs();
    let (_, uv_limit, _) = crossing_uv_bounds(surface, sample.uv, axis, period, uv_scale, fit)?;
    if !(raised_move.is_finite()
        && uv_move.is_finite()
        && raised_move <= spatial_limit
        && uv_move <= uv_limit)
    {
        return Err(DomainError::Fit(FitError::Ambiguous));
    }
    Ok(sample)
}

/// Signed-bracket bisection for where `ctx.view` crosses `axis == boundary` between `a` and `b`.
fn refine_crossing_3d(
    ctx: &PeriodicContext<'_>,
    a: (f64, Point2),
    b: (f64, Point2),
    axis: usize,
    boundary: f64,
    period: f64,
) -> Result<Sample, DomainError> {
    let fit = &ctx.pre.fit;
    let (mut t_lo, mut uv_lo) = a;
    let (mut t_hi, mut uv_hi) = b;
    let f_lo_init = uv_lo[axis] - boundary;
    let f_hi_init = uv_hi[axis] - boundary;
    let uv_scale = uv_lo[axis].abs().max(uv_hi[axis].abs()).max(boundary.abs());
    let verify =
        |s: Sample| verify_crossing_sample(ctx.surface, fit, axis, boundary, period, uv_scale, s);
    let request_for = |uv: UVmm| -> Result<(ProjectionRequest, f64), DomainError> {
        let derivs = ctx.surface.derivatives(uv);
        let [s_min, s_max] = rounding::stretches(derivs);
        let spatial_scale = rounding::size_of([ctx.surface.point(uv)]);
        let (uv_stop, _, param_req) =
            crossing_uv_bounds(ctx.surface, uv, axis, period, uv_scale, fit)?;
        let req = if s_min > rounding::of(s_max) {
            ProjectionRequest::Foot(rounding::stop(fit.target(), spatial_scale))
        } else {
            ProjectionRequest::Parameter(param_req)
        };
        Ok((req, uv_stop))
    };
    let (req_mid, mut uv_stop) = request_for(UVmm((uv_lo + uv_hi) / 2.))?;
    if f_lo_init == 0. || f_hi_init == 0. || (f_lo_init < 0.) == (f_hi_init < 0.) {
        let (t, uv) = if f_lo_init.abs() <= f_hi_init.abs() {
            (t_lo, uv_lo)
        } else {
            (t_hi, uv_hi)
        };
        let end = project_on_sheet(
            ctx.surface,
            ctx.isometry,
            ctx.view,
            t,
            UVmm(uv),
            req_mid,
            fit.target(),
        )?;
        return verify(end);
    }
    let neg_lo = f_lo_init < 0.;
    let param_scale = rounding::range_size(t_lo, t_hi);
    let param_floor = rounding::floor(param_scale);
    let mut current = project_on_sheet(
        ctx.surface,
        ctx.isometry,
        ctx.view,
        (t_lo + t_hi) / 2.,
        UVmm((uv_lo + uv_hi) / 2.),
        req_mid,
        fit.target(),
    )?;
    let mut best = current;
    let mut accepted: Option<Sample> = None;
    for _ in 0..CROSSING_BISECTIONS {
        let f_m = current.uv.0[axis] - boundary;
        let current_ok = verify(current).is_ok();
        if current_ok && accepted.is_none_or(|prev| f_m.abs() < (prev.uv.0[axis] - boundary).abs())
        {
            accepted = Some(current);
        }
        if f_m.abs() < (best.uv.0[axis] - boundary).abs() {
            best = current;
        }
        if (f_m == 0. || f_m.abs() <= uv_stop) && current_ok {
            break;
        }
        if (f_m < 0.) == neg_lo {
            t_lo = current.t.0;
            uv_lo = current.uv.0;
        } else {
            t_hi = current.t.0;
            uv_hi = current.uv.0;
        }
        let t_m = (t_lo + t_hi) / 2.;
        let exhausted = t_m == t_lo || t_m == t_hi;
        let floor_accepted = (t_hi - t_lo).abs() <= param_floor && accepted.is_some();
        if exhausted || floor_accepted {
            // Check whether either bracket endpoint is closer to `boundary` than our best.
            let (cand_t, cand_uv) =
                if (uv_lo[axis] - boundary).abs() <= (uv_hi[axis] - boundary).abs() {
                    (t_lo, uv_lo)
                } else {
                    (t_hi, uv_hi)
                };
            let ref_dist = accepted.map_or((best.uv.0[axis] - boundary).abs(), |a| {
                (a.uv.0[axis] - boundary).abs()
            });
            if (cand_uv[axis] - boundary).abs() < ref_dist
                && let Ok((req, _)) = request_for(UVmm(cand_uv))
                && let Ok(end_s) = project_on_sheet(
                    ctx.surface,
                    ctx.isometry,
                    ctx.view,
                    cand_t,
                    UVmm(cand_uv),
                    req,
                    fit.target(),
                )
            {
                let end_dist = (end_s.uv.0[axis] - boundary).abs();
                if end_dist < (best.uv.0[axis] - boundary).abs() {
                    best = end_s;
                }
                if verify(end_s).is_ok()
                    && accepted.is_none_or(|prev| end_dist < (prev.uv.0[axis] - boundary).abs())
                {
                    accepted = Some(end_s);
                }
            }
            break;
        }
        let hint = UVmm((uv_lo + uv_hi) / 2.);
        let (req, step_uv_stop) = request_for(hint)?;
        uv_stop = step_uv_stop;
        current = project_on_sheet(
            ctx.surface,
            ctx.isometry,
            ctx.view,
            t_m,
            hint,
            req,
            fit.target(),
        )?;
    }
    if verify(current).is_ok()
        && accepted.is_none_or(|prev| {
            (current.uv.0[axis] - boundary).abs() < (prev.uv.0[axis] - boundary).abs()
        })
    {
        accepted = Some(current);
    }
    if let Some(ok) = accepted {
        return Ok(ok);
    }
    if (current.uv.0[axis] - boundary).abs() < (best.uv.0[axis] - boundary).abs() {
        best = current;
    }
    verify(best)
}

fn find_crossings_3d(
    ctx: &PeriodicContext<'_>,
    samples: &[(f64, Point2)],
) -> Result<Vec<Crossing3D>, DomainError> {
    let mut crossings = Vec::new();
    for pair in samples.windows(2) {
        let ((ta, a), (tb, b)) = (pair[0], pair[1]);
        let (ca, cb) = (ctx.cell.cell_coords(&a), ctx.cell.cell_coords(&b));
        let mid_cell = ctx.cell.interior_cell([a, b], (a + b) / 2.);
        let mut found = Vec::new();
        for axis in 0..2 {
            let ParameterLimits::Periodic { start, period } = ctx.cell.axes[axis] else {
                continue;
            };
            let (low, high) = (ca[axis].min(cb[axis]), ca[axis].max(cb[axis]));
            let direction = (cb[axis] - ca[axis]).signum();
            let other = 1 - axis;
            for k in low + 1..=high {
                let boundary = start + k as f64 * period;
                let sample = refine_crossing_3d(ctx, (ta, a), (tb, b), axis, boundary, period)?;
                found.push(Crossing3D {
                    t: sample.t.0,
                    axis,
                    direction,
                    sample,
                    incident_other_cell: mid_cell[other],
                });
            }
        }
        if ta <= tb {
            found.sort_by(|x, y| x.t.total_cmp(&y.t));
        } else {
            found.sort_by(|x, y| y.t.total_cmp(&x.t));
        }
        crossings.extend(found);
    }
    Ok(crossings)
}

struct FittedSubPiece {
    cut_piece: CutPiece,
    fitted: Fitted,
    crossing_gap: f64,
    cell_shift: Vector2,
}

impl OccurrenceReport {
    fn from_pieces(
        pieces: &[&Fitted],
        extra_gaps: impl IntoIterator<Item = f64>,
        target: f64,
    ) -> Self {
        Self {
            error: largest(pieces.iter().map(|f| f.error)),
            gap: largest(pieces.iter().map(|f| f.gap).chain(extra_gaps)),
            converged: pieces.iter().all(|f| f.converged),
            loosened: pieces.iter().any(|f| f.converged && !f.target_met),
            target,
            use_fit: None,
        }
    }
}

fn crossing_local_uv_tol(ctx: &PeriodicContext<'_>, uv: UVmm) -> [f64; 2] {
    let derivs = ctx.surface.derivatives(uv);
    [0, 1].map(|axis| {
        let axis_scale = uv.0[axis].abs();
        let req = match ctx.cell.axes[axis] {
            ParameterLimits::Periodic { period, .. } => {
                let scale = axis_scale.max(period);
                crossing_uv_bounds(ctx.surface, uv, axis, period, scale, &ctx.pre.fit)
                    .map_or(0., |(_, _, param_req)| param_req)
            }
            ParameterLimits::Open { .. } => {
                let [_, s_max] = rounding::stretches(derivs);
                let axis_stretch = derivs[axis].length();
                if axis_stretch > rounding::of(s_max)
                    && let Some(uv_need) = rounding::to_uv(ctx.pre.fit.target(), axis_stretch)
                    && uv_need.is_finite()
                {
                    rounding::stop(uv_need, axis_scale)
                } else {
                    0.
                }
            }
        };
        COINCIDENCE_SOLVER_FACTOR * req
    })
}

fn split_and_fit_unknown(
    cell: &Cell<'_>,
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    pre: &PreUse<'_>,
) -> Result<(Vec<CutPiece>, OccurrenceReport), DomainError> {
    let view = pre.view.ok_or(DomainError::NoPcurve(pre.use_.edge))?;
    let base = pre
        .base_sampled
        .as_ref()
        .ok_or(DomainError::NoPcurve(pre.use_.edge))?;
    let mut directed_samples: Vec<Sample> = base
        .samples
        .iter()
        .map(|s| Sample {
            uv: UVmm(s.uv.0 + pre.period_shift),
            ..*s
        })
        .collect();
    if pre.use_.reversed {
        directed_samples.reverse();
    }
    let (from, to) = pre.ends();
    let ctx = PeriodicContext {
        cell,
        surface,
        isometry,
        view,
        pre,
    };
    let bounds = PieceBounds {
        from,
        to,
        enters: None,
        leaves: None,
        start_uv: None,
        end_uv: None,
        start_vertex: Some(pre.start),
        end_vertex: Some(pre.end),
        top_level: true,
    };
    let sub_pieces = slice_and_fit_interval(&ctx, bounds, &directed_samples)?;

    let fitted_refs = sub_pieces.iter().map(|p| &p.fitted).collect_vec();
    let occ = OccurrenceReport::from_pieces(
        &fitted_refs,
        sub_pieces
            .iter()
            .map(|p| p.crossing_gap)
            .chain(base.samples.iter().map(|s| s.gap)),
        pre.fit.target(),
    );
    let pieces: Vec<CutPiece> = sub_pieces.into_iter().map(|p| p.cut_piece).collect();
    Ok((pieces, occ))
}

fn slice_and_fit_interval(
    ctx: &PeriodicContext<'_>,
    bounds: PieceBounds,
    initial_directed: &[Sample],
) -> Result<Vec<FittedSubPiece>, DomainError> {
    let mut directed_samples = initial_directed.to_vec();
    for depth in 0..=MAX_ADAPTIVE_HALVINGS {
        let uv_pairs = directed_samples
            .iter()
            .map(|s| (s.t.0, s.uv.0))
            .collect_vec();
        let crossings = find_crossings_3d(ctx, &uv_pairs)?;
        let spatial_tol = ctx.pre.fit.allowance();
        let raw_for_transitions = crossings
            .iter()
            .map(|c| RawCrossing {
                t: c.t,
                axis: c.axis,
                direction: c.direction,
                uv: c.sample.uv.0,
                incident_other_cell: c.incident_other_cell,
                uv_tol: crossing_local_uv_tol(ctx, c.sample.uv),
                spatial_tol,
            })
            .collect_vec();
        let start_raw_uv = directed_samples.first().map_or(Point2::ZERO, |s| s.uv.0);
        let end_raw_uv = directed_samples.last().map_or(Point2::ZERO, |s| s.uv.0);
        let transitions = close::canonical_transitions(
            ctx.cell,
            [(bounds.from, start_raw_uv), (bounds.to, end_raw_uv)],
            &uv_pairs,
            raw_for_transitions,
        )?;
        let crossing_samples = match_crossing_samples(&transitions, &crossings);
        let count = transitions.len() + 1;
        let mut out = Vec::with_capacity(count);
        let mut escape_retry: Option<(Sample, Vector2)> = None;
        for j in 0..count {
            let (t0, enters, start_uv, start_sample) = match j {
                0 => (
                    bounds.from,
                    bounds.enters,
                    bounds.start_uv,
                    directed_samples.first().copied(),
                ),
                _ => {
                    let tr = transitions[j - 1];
                    (
                        tr.t,
                        Some(tr.enter_side),
                        Some(tr.enter_uv),
                        crossing_samples[j - 1],
                    )
                }
            };
            let (t1, leaves, end_uv, end_sample) = match transitions.get(j) {
                Some(&tr) => (
                    tr.t,
                    Some(tr.leave_side),
                    Some(tr.leave_uv),
                    crossing_samples[j],
                ),
                None => (
                    bounds.to,
                    bounds.leaves,
                    bounds.end_uv,
                    directed_samples.last().copied(),
                ),
            };
            let start_vertex = if j == 0 { bounds.start_vertex } else { None };
            let end_vertex = if j + 1 == count {
                bounds.end_vertex
            } else {
                None
            };

            let mut piece_directed = Vec::new();
            if let Some(s0) = start_sample {
                let s0 = if s0.t.0 == t0 {
                    s0
                } else {
                    project_on_sheet(
                        ctx.surface,
                        ctx.isometry,
                        ctx.view,
                        t0,
                        s0.uv,
                        ProjectionRequest::Foot(ctx.pre.fit.target()),
                        ctx.pre.fit.target(),
                    )?
                };
                piece_directed.push(s0);
            }
            piece_directed.extend(
                directed_samples
                    .iter()
                    .copied()
                    .filter(|s| close::strictly_between(s.t.0, t0, t1)),
            );
            if let Some(s1) = end_sample {
                let s1 = if s1.t.0 == t1 {
                    s1
                } else {
                    project_on_sheet(
                        ctx.surface,
                        ctx.isometry,
                        ctx.view,
                        t1,
                        s1.uv,
                        ProjectionRequest::Foot(ctx.pre.fit.target()),
                        ctx.pre.fit.target(),
                    )?
                };
                piece_directed.push(s1);
            }
            if piece_directed.is_empty() {
                return Err(DomainError::Fit(FitError::Ambiguous));
            }
            let crossing_gap = largest(start_sample.into_iter().chain(end_sample).map(|s| s.gap));
            let sub_bounds = PieceBounds {
                from: t0,
                to: t1,
                enters,
                leaves,
                start_uv,
                end_uv,
                start_vertex,
                end_vertex,
                top_level: bounds.top_level && transitions.is_empty(),
            };
            let mut current_samples = piece_directed;
            let mut certified = None;
            for fit_retry in 0..=MAX_ADAPTIVE_HALVINGS {
                let mut piece_result =
                    fit_single_piece(ctx, sub_bounds, &current_samples, crossing_gap)?;
                let piece_shift = piece_result.cell_shift;
                let Some(escape) =
                    find_cell_escape(ctx.cell, &piece_result.cut_piece.pcurve, t0, t1)
                else {
                    certified = Some(piece_result);
                    break;
                };
                let escape_t = escape.param();
                let mut ordered = current_samples.clone();
                if t0 > t1 {
                    ordered.reverse();
                }
                let hint = interpolate_uv(&ordered, escape_t)
                    .ok_or(DomainError::Fit(FitError::Ambiguous))?;
                let probe = project_on_sheet(
                    ctx.surface,
                    ctx.isometry,
                    ctx.view,
                    escape_t,
                    hint,
                    ProjectionRequest::Foot(ctx.pre.fit.target()),
                    ctx.pre.fit.target(),
                )?;
                if cell_overshoot(ctx.cell, probe.uv.0 + piece_shift) > 0. {
                    if depth >= MAX_ADAPTIVE_HALVINGS {
                        return Err(DomainError::Fit(FitError::Ambiguous));
                    }
                    // Re-slice the full interval with the new escape witness instead of recursing
                    // inside `sub_bounds`, whose cut endpoints belong to the prior wall crossing.
                    escape_retry = Some((probe, piece_shift));
                    break;
                }
                // The 3D curve stayed inside the cell: try knot insertion for an uncertified NURBS
                // hull first (preserving geometry identically). If no evaluated point escapes past
                // tolerance (only a conservative hull/map bound or fitting-tolerance wall residual),
                // accept the fitted piece rather than failing the face.
                match escape {
                    CellEscape::UnverifiedHull(_) => {
                        if let Some(refined_pc) = refine_nurbs_hull_in_cell(
                            ctx.cell,
                            &piece_result.cut_piece.pcurve,
                            t0,
                            t1,
                        ) {
                            piece_result.cut_piece.pcurve = refined_pc.clone();
                            piece_result.fitted.pcurve = refined_pc;
                            certified = Some(piece_result);
                            break;
                        }
                        if !matches!(piece_result.cut_piece.pcurve.curve(), Curve::Nurbs(_))
                            || fit_retry >= MAX_ADAPTIVE_HALVINGS
                        {
                            certified = Some(piece_result);
                            break;
                        }
                    }
                    CellEscape::Uncertified(_) => {
                        certified = Some(piece_result);
                        break;
                    }
                    CellEscape::Point(t) => {
                        let over =
                            cell_overshoot(ctx.cell, piece_result.cut_piece.pcurve.point(Umm(t)).0);
                        let wall_tol = ctx.cell.tolerance.max(ctx.pre.fit.tolerance);
                        if over <= wall_tol && fit_retry >= 2 {
                            certified = Some(piece_result);
                            break;
                        }
                        if fit_retry >= MAX_ADAPTIVE_HALVINGS {
                            return Err(DomainError::Fit(FitError::Ambiguous));
                        }
                    }
                }
                current_samples = insert_escape_sample(ctx, &current_samples, probe, piece_shift)?;
            }
            if escape_retry.is_some() {
                break;
            }
            out.push(certified.ok_or(DomainError::Fit(FitError::Ambiguous))?);
        }
        if let Some((probe, piece_shift)) = escape_retry {
            directed_samples = insert_escape_sample(ctx, &directed_samples, probe, piece_shift)?;
            continue;
        }
        return Ok(out);
    }
    Err(DomainError::Fit(FitError::Ambiguous))
}

fn match_crossing_samples(
    transitions: &[CutTransition],
    crossings: &[Crossing3D],
) -> Vec<Option<Sample>> {
    transitions
        .iter()
        .map(|tr| {
            crossings
                .iter()
                .min_by(|a, b| (a.t - tr.t).abs().total_cmp(&(b.t - tr.t).abs()))
                .map(|c| c.sample)
        })
        .collect()
}

fn insert_escape_sample(
    ctx: &PeriodicContext<'_>,
    directed: &[Sample],
    probe: Sample,
    piece_shift: Vector2,
) -> Result<Vec<Sample>, DomainError> {
    let mut ordered = directed.to_vec();
    let reversed = ordered.len() >= 2 && ordered[0].t.0 > ordered[ordered.len() - 1].t.0;
    if reversed {
        ordered.reverse();
    }
    let pos = ordered.partition_point(|s| s.t.0 < probe.t.0);
    if ordered.get(pos).is_none_or(|s| s.t.0 != probe.t.0) {
        ordered.insert(pos, probe);
    } else {
        // `probe.t` already exists; split an adjacent sub-bracket to refine without stalling.
        let mut inserted = false;
        let neighbors = [
            pos.checked_sub(1).map(|l| (ordered[l].t.0, probe.t.0)),
            ordered.get(pos + 1).map(|r| (probe.t.0, r.t.0)),
        ];
        for (a, b) in neighbors.into_iter().flatten() {
            let mid = (a + b) / 2.;
            if !(a < mid && mid < b) {
                continue;
            }
            let hint =
                interpolate_uv(&ordered, mid).ok_or(DomainError::Fit(FitError::Ambiguous))?;
            let extra = project_on_sheet(
                ctx.surface,
                ctx.isometry,
                ctx.view,
                mid,
                hint,
                ProjectionRequest::Foot(ctx.pre.fit.target()),
                ctx.pre.fit.target(),
            )?;
            let extra_pos = ordered.partition_point(|s| s.t.0 < mid);
            if ordered.get(extra_pos).is_none_or(|s| s.t.0 != mid) {
                ordered.insert(extra_pos, extra);
                inserted = true;
                if cell_overshoot(ctx.cell, extra.uv.0 + piece_shift) > 0. {
                    break;
                }
            }
        }
        if !inserted {
            return Err(DomainError::Fit(FitError::Ambiguous));
        }
    }
    if reversed {
        ordered.reverse();
    }
    Ok(ordered)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CellEscape {
    Point(f64),
    UnverifiedHull(f64),
    Uncertified(f64),
}

impl CellEscape {
    fn param(self) -> f64 {
        match self {
            Self::Point(t) | Self::UnverifiedHull(t) | Self::Uncertified(t) => t,
        }
    }
}

fn periodic_wall_slack(start: f64, period: f64) -> f64 {
    rounding::of(period.max(start.abs()).max((start + period).abs()))
}

pub(super) fn cell_overshoot(cell: &Cell<'_>, uv_in_cell: Point2) -> f64 {
    axis_overshoot(cell, 0, uv_in_cell.x).max(axis_overshoot(cell, 1, uv_in_cell.y))
}

fn axis_overshoot(cell: &Cell<'_>, axis: usize, value: f64) -> f64 {
    let ParameterLimits::Periodic { start, period } = cell.axes[axis] else {
        return 0.;
    };
    let slack = periodic_wall_slack(start, period);
    let over = (start - value).max(value - (start + period));
    if over > slack { over } else { 0. }
}

fn greville_param(knots: &[f64], deg: usize, idx: usize, origin: f64, lo: f64, hi: f64) -> f64 {
    let greville = if deg > 0 && idx + deg < knots.len() {
        knots[idx + 1..=idx + deg].iter().sum::<f64>() / deg as f64
    } else {
        0.5 * (lo + hi) - origin
    };
    let t = (origin + greville).clamp(lo, hi);
    if t <= lo || t >= hi {
        0.5 * (lo + hi)
    } else {
        t
    }
}

enum MapBounds {
    Exact {
        min: f64,
        max: f64,
        t_min: f64,
        t_max: f64,
    },
    Hull {
        min: f64,
        max: f64,
        t_min: f64,
        t_max: f64,
    },
    Uncertified(f64),
}

impl MapBounds {
    fn unpacked(self) -> Result<(f64, f64, f64, f64, bool), f64> {
        match self {
            Self::Exact {
                min,
                max,
                t_min,
                t_max,
            } => Ok((min, max, t_min, t_max, false)),
            Self::Hull {
                min,
                max,
                t_min,
                t_max,
            } => Ok((min, max, t_min, t_max, true)),
            Self::Uncertified(t) => Err(t),
        }
    }
}

/// Bounds a 1D [`crate::geometry::Map`] over `[lo, hi]`, flagging interior poles or non-finite
/// pieces.
fn certified_map_bounds(map: &crate::geometry::Map, origin: f64, lo: f64, hi: f64) -> MapBounds {
    let (local_lo, local_hi) = (lo - origin, hi - origin);
    let mid = 0.5 * (lo + hi);
    if !(local_lo.is_finite() && local_hi.is_finite()) {
        return MapBounds::Uncertified(mid);
    }
    match map {
        crate::geometry::Map::Nurbs(nm) => {
            let inner = nm.curve();
            let (dom_lo, dom_hi) = inner.domain();
            let slack = rounding::of(
                rounding::range_size(dom_lo, dom_hi).max(rounding::range_size(lo, hi)),
            );
            if local_lo < dom_lo - slack || local_hi > dom_hi + slack {
                return MapBounds::Uncertified(mid);
            }
            let deg = inner.degree();
            let knots = inner.knots();
            let raw_knots = knots.knots();
            let first = knots
                .span(local_lo.clamp(dom_lo, dom_hi))
                .saturating_sub(deg);
            let last = knots.span(local_hi.clamp(dom_lo, dom_hi));
            let Some((min, max, t_min, t_max)) = inner
                .control_points()
                .enumerate()
                .skip(first)
                .take(last.saturating_sub(first) + 1)
                .try_fold(
                    (f64::INFINITY, f64::NEG_INFINITY, mid, mid),
                    |(lo_v, hi_v, t_lo, t_hi), (idx, cp)| {
                        if !cp.0.is_finite() {
                            return None;
                        }
                        let t = greville_param(raw_knots, deg, idx, origin, lo, hi);
                        let (lo_v, t_lo) = if cp.0 < lo_v { (cp.0, t) } else { (lo_v, t_lo) };
                        let (hi_v, t_hi) = if cp.0 > hi_v { (cp.0, t) } else { (hi_v, t_hi) };
                        Some((lo_v, hi_v, t_lo, t_hi))
                    },
                )
            else {
                return MapBounds::Uncertified(mid);
            };
            if !(min.is_finite() && max.is_finite()) {
                return MapBounds::Uncertified(mid);
            }
            MapBounds::Hull {
                min,
                max,
                t_min,
                t_max,
            }
        }
        crate::geometry::Map::Turning(_) | crate::geometry::Map::Angle(_) => {
            let Some((min, max)) = map.certified_range_over(local_lo, local_hi) else {
                return MapBounds::Uncertified(mid);
            };
            MapBounds::Exact {
                min,
                max,
                t_min: mid,
                t_max: mid,
            }
        }
    }
}

fn sinusoid_shape_escape(
    cell: &Cell<'_>,
    shape: &Curve<Vector2>,
    iso: golf_spaces::Rigid<Isometry<2>>,
    s_a: f64,
    s_b: f64,
) -> Option<f64> {
    let sin = shape.sinusoid()?;
    let (s_lo, s_hi) = (s_a.min(s_b), s_a.max(s_b));
    let axes = [0, 1].map(|axis| matches!(cell.axes[axis], ParameterLimits::Periodic { .. }));
    sin.coordinate_extrema(iso.raw(), s_lo, s_hi, axes)
        .into_iter()
        .filter_map(|s| {
            let over = cell_overshoot(cell, iso * shape.point(Umm(s)));
            (over > 0.).then_some((over, s))
        })
        .max_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, s)| s)
}

fn polyline_shape_escape(
    cell: &Cell<'_>,
    poly: &crate::geometry::Polyline<Vector2>,
    iso: golf_spaces::Rigid<Isometry<2>>,
    s_a: f64,
    s_b: f64,
) -> Option<f64> {
    let (s_lo, s_hi) = (s_a.min(s_b), s_a.max(s_b));
    [s_lo, s_hi]
        .into_iter()
        .chain(
            poly.corners()
                .iter()
                .copied()
                .filter(|&c| s_lo < c && c < s_hi),
        )
        .filter_map(|s| {
            let over = cell_overshoot(cell, iso * poly.point(Umm(s)));
            (over > 0.).then_some((over, s))
        })
        .max_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, s)| s)
}

/// Certifies `pcurve` inside `cell` over `[lo, hi]`, returning any escape or missing bound.
fn certify_in_cell(cell: &Cell<'_>, pcurve: &Pcurve, lo: f64, hi: f64) -> Option<CellEscape> {
    let iso = pcurve.isometry();
    let origin = pcurve.origin();
    let (local_lo, local_hi) = (lo - origin, hi - origin);
    let mid = 0.5 * (lo + hi);
    match pcurve.curve() {
        Curve::Line(_) => [lo, hi]
            .into_iter()
            .filter_map(|t| {
                let over = cell_overshoot(cell, pcurve.point(Umm(t)).0);
                (over > 0.).then_some((over, t))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, t)| CellEscape::Point(t)),
        Curve::Polyline(poly) => polyline_shape_escape(cell, poly, iso, local_lo, local_hi)
            .map(|s| CellEscape::Point(origin + s)),
        Curve::Circle(_) | Curve::Ellipse(_) | Curve::Sinusoid(_) => {
            sinusoid_shape_escape(cell, pcurve.curve(), iso, local_lo, local_hi)
                .map(|s| CellEscape::Point(origin + s))
        }
        Curve::Nurbs(n) => {
            let inner = n.nurbs();
            let (dom_lo, dom_hi) = inner.domain();
            let slack = rounding::of(
                rounding::range_size(dom_lo, dom_hi).max(rounding::range_size(lo, hi)),
            );
            if local_lo < dom_lo - slack || local_hi > dom_hi + slack {
                return Some(CellEscape::Uncertified(mid));
            }
            let deg = inner.degree();
            let knots = inner.knots();
            let raw_knots = knots.knots();
            let first = knots
                .span(local_lo.clamp(dom_lo, dom_hi))
                .saturating_sub(deg);
            let last = knots.span(local_hi.clamp(dom_lo, dom_hi));
            let active_count = last.saturating_sub(first) + 1;
            if !inner
                .homogeneous()
                .iter()
                .skip(first)
                .take(active_count)
                .all(|h| h.weight.is_finite() && h.weight > 0.)
            {
                return Some(CellEscape::Uncertified(mid));
            }
            inner
                .control_points()
                .enumerate()
                .skip(first)
                .take(active_count)
                .filter_map(|(idx, cp)| {
                    let over = cell_overshoot(cell, iso * cp);
                    (over > 0.).then(|| (over, greville_param(raw_knots, deg, idx, origin, lo, hi)))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, t)| CellEscape::UnverifiedHull(t))
        }
        Curve::Coordinates(coords) => {
            let bx = match certified_map_bounds(&coords.maps()[0], origin, lo, hi).unpacked() {
                Ok(v) => v,
                Err(t) => return Some(CellEscape::Uncertified(t)),
            };
            let by = match certified_map_bounds(&coords.maps()[1], origin, lo, hi).unpacked() {
                Ok(v) => v,
                Err(t) => return Some(CellEscape::Uncertified(t)),
            };
            let (x_min, x_max, tx_min, tx_max, x_hull) = bx;
            let (y_min, y_max, ty_min, ty_max, y_hull) = by;
            let corners = [
                (Point2::new(x_min, y_min), tx_min, ty_min),
                (Point2::new(x_min, y_max), tx_min, ty_max),
                (Point2::new(x_max, y_min), tx_max, ty_min),
                (Point2::new(x_max, y_max), tx_max, ty_max),
            ];
            corners
                .into_iter()
                .filter_map(|(pt, t_x, t_y)| {
                    let world = iso * pt;
                    let over_x = axis_overshoot(cell, 0, world.x);
                    let over_y = axis_overshoot(cell, 1, world.y);
                    let (over, raw_t) = if over_x >= over_y {
                        (over_x, t_x)
                    } else {
                        (over_y, t_y)
                    };
                    let t = if raw_t <= lo || raw_t >= hi {
                        mid
                    } else {
                        raw_t
                    };
                    (over > 0.).then_some((over, t))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, t)| {
                    if x_hull || y_hull {
                        CellEscape::UnverifiedHull(t)
                    } else {
                        CellEscape::Uncertified(t)
                    }
                })
        }
        Curve::Mapped(mapped) => {
            let (s_min, s_max, t_min, t_max, is_hull) =
                match certified_map_bounds(mapped.map(), origin, lo, hi).unpacked() {
                    Ok(v) => v,
                    Err(t) => return Some(CellEscape::Uncertified(t)),
                };
            let shape = mapped.shape();
            let escape_for_s = |s_bad: f64| {
                let raw_t = if (s_bad - s_min).abs() <= (s_bad - s_max).abs() {
                    t_min
                } else {
                    t_max
                };
                let t = if raw_t <= lo || raw_t >= hi {
                    mid
                } else {
                    raw_t
                };
                if is_hull {
                    CellEscape::UnverifiedHull(t)
                } else {
                    CellEscape::Uncertified(t)
                }
            };
            match shape {
                Curve::Line(_) => [(s_min, t_min), (s_max, t_max)]
                    .into_iter()
                    .filter_map(|(s, t)| {
                        let over = cell_overshoot(cell, iso * shape.point(Umm(s)));
                        (over > 0.).then_some((over, t))
                    })
                    .max_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, t)| {
                        if is_hull {
                            CellEscape::UnverifiedHull(t)
                        } else {
                            CellEscape::Uncertified(t)
                        }
                    }),
                Curve::Polyline(poly) => {
                    polyline_shape_escape(cell, poly, iso, s_min, s_max).map(escape_for_s)
                }
                Curve::Circle(_) | Curve::Ellipse(_) | Curve::Sinusoid(_) => {
                    sinusoid_shape_escape(cell, shape, iso, s_min, s_max).map(escape_for_s)
                }
                _ => Some(CellEscape::Uncertified(mid)),
            }
        }
        Curve::Spiral(_) => Some(CellEscape::Uncertified(mid)),
    }
}

fn insert_knot_near<V: golf_spaces::Coords>(
    curve: &crate::nurbs::NurbsCurve<V>,
    local_t: f64,
) -> Option<crate::nurbs::NurbsCurve<V>> {
    if let Ok(next) = curve.insert_knot(local_t, 1) {
        return Some(next);
    }
    let knots = curve.knots().knots();
    let best_mid = knots
        .windows(2)
        .filter(|w| w[1] > w[0])
        .min_by(|a, b| {
            let da = (0.5 * (a[0] + a[1]) - local_t).abs();
            let db = (0.5 * (b[0] + b[1]) - local_t).abs();
            da.total_cmp(&db)
        })
        .map(|w| 0.5 * (w[0] + w[1]))?;
    curve.insert_knot(best_mid, 1).ok()
}

fn refine_hull_loop<S>(
    cell: &Cell<'_>,
    range: (f64, f64),
    origin: f64,
    span: f64,
    mut state: S,
    build: impl Fn(&S) -> Option<Pcurve>,
    step: impl Fn(&mut S, f64) -> Option<()>,
) -> Option<Pcurve> {
    let (lo, hi) = range;
    for _ in 0..MAX_ADAPTIVE_HALVINGS {
        let candidate = build(&state)?;
        match certify_in_cell(cell, &candidate, lo, hi) {
            None => return Some(candidate),
            Some(CellEscape::UnverifiedHull(escape_t)) => {
                let local_t = escape_t - origin;
                if !(local_t > 0. && local_t < span) {
                    return None;
                }
                step(&mut state, local_t)?;
            }
            Some(CellEscape::Point(_) | CellEscape::Uncertified(_)) => return None,
        }
    }
    let candidate = build(&state)?;
    certify_in_cell(cell, &candidate, lo, hi)
        .is_none()
        .then_some(candidate)
}

fn refine_nurbs_hull_in_cell(cell: &Cell<'_>, pcurve: &Pcurve, t0: f64, t1: f64) -> Option<Pcurve> {
    let range = (t0.min(t1), t0.max(t1));
    let iso = pcurve.isometry();
    let origin = pcurve.origin();
    let span = pcurve.curve().span();
    match pcurve.curve() {
        Curve::Nurbs(n) => refine_hull_loop(
            cell,
            range,
            origin,
            span,
            n.nurbs().clone(),
            |cur| {
                Pcurve::at_origin(
                    Curve::Nurbs(crate::geometry::NurbsCurve::new(cur.clone()).ok()?),
                    iso,
                    origin,
                )
                .ok()
            },
            |cur, local_t| {
                *cur = insert_knot_near(cur, local_t)?;
                Some(())
            },
        ),
        Curve::Coordinates(coords) => {
            let basis = [Vector2::X, Vector2::Y];
            let affects_periodic = [0, 1].map(|src| {
                let col = iso.transform_vector(basis[src]);
                (0..2).any(|dst| {
                    matches!(cell.axes[dst], ParameterLimits::Periodic { .. }) && col[dst] != 0.
                })
            });
            refine_hull_loop(
                cell,
                range,
                origin,
                span,
                coords.maps().to_vec(),
                |maps| {
                    let cand = crate::geometry::Coordinates::new(maps.clone()).ok()?;
                    Pcurve::at_origin(Curve::Coordinates(cand), iso, origin).ok()
                },
                |maps, local_t| {
                    let mut refined_any = false;
                    for (axis, map) in maps.iter_mut().enumerate() {
                        if !affects_periodic[axis] {
                            continue;
                        }
                        if let crate::geometry::Map::Nurbs(nm) = map
                            && let Some(next) = insert_knot_near(nm.curve(), local_t)
                        {
                            *map = crate::geometry::Map::nurbs(next).ok()?;
                            refined_any = true;
                        }
                    }
                    refined_any.then_some(())
                },
            )
        }
        Curve::Mapped(mapped) => {
            let crate::geometry::Map::Nurbs(nm) = mapped.map() else {
                return None;
            };
            let shape = mapped.shape().clone();
            refine_hull_loop(
                cell,
                range,
                origin,
                span,
                nm.curve().clone(),
                |cur| {
                    let cand = crate::geometry::Mapped::new(shape.clone(), cur.clone()).ok()?;
                    Pcurve::at_origin(Curve::Mapped(cand), iso, origin).ok()
                },
                |cur, local_t| {
                    *cur = insert_knot_near(cur, local_t)?;
                    Some(())
                },
            )
        }
        _ => None,
    }
}

fn find_cell_escape(cell: &Cell<'_>, pcurve: &Pcurve, t0: f64, t1: f64) -> Option<CellEscape> {
    if !cell
        .axes
        .iter()
        .any(|a| matches!(a, ParameterLimits::Periodic { .. }))
    {
        return None;
    }
    let (lo, hi) = (t0.min(t1), t0.max(t1));
    let cert = certify_in_cell(cell, pcurve, lo, hi);
    if cert.is_none() || matches!(cert, Some(CellEscape::Point(_))) {
        return cert;
    }
    let leaves = pcurve.chord_leaves((lo, hi));
    let proven_full_coverage = matches!(cert, Some(CellEscape::UnverifiedHull(_)))
        && matches!(pcurve.curve(), Curve::Nurbs(_))
        && crate::geometry::meet::leaves_cover_range(&leaves, (lo, hi));
    let suspect_leaves = leaves
        .into_iter()
        .filter(|leaf| {
            (0..2).any(|axis| {
                let ParameterLimits::Periodic { start, period } = cell.axes[axis] else {
                    return false;
                };
                let slack = periodic_wall_slack(start, period);
                let min_c = leaf.ends[0][axis].min(leaf.ends[1][axis]) - leaf.bounds.sag;
                let max_c = leaf.ends[0][axis].max(leaf.ends[1][axis]) + leaf.bounds.sag;
                min_c < start - slack || max_c > start + period + slack
            })
        })
        .collect_vec();
    let leaf_probes = suspect_leaves
        .iter()
        .flat_map(|leaf| {
            let a = leaf.domain.0;
            let b = leaf.domain.1;
            LEAF_PROBES.map(move |s| a + s * (b - a))
        })
        .filter(|&t| lo < t && t < hi);
    let cert_probe = cert.map(CellEscape::param);
    let deepest = |probes: &mut dyn Iterator<Item = f64>| {
        probes
            .filter_map(|t| {
                let over = cell_overshoot(cell, pcurve.point(Umm(t)).0);
                (over > 0.).then_some((over, t))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, t)| CellEscape::Point(t))
    };
    if proven_full_coverage {
        if let Some(escape) = deepest(&mut leaf_probes.chain(cert_probe)) {
            return Some(escape);
        }
        return cert;
    }
    // Keep the uniform probe floor alongside suspect-leaf probes when coverage is uncertified.
    let grid =
        (1..POST_FIT_CHECKS - 1).map(|k| lo + (hi - lo) * k as f64 / (POST_FIT_CHECKS - 1) as f64);
    if let Some(escape) = deepest(&mut grid.chain(leaf_probes).chain(cert_probe)) {
        return Some(escape);
    }
    cert
}

pub(super) fn certify_or_refine_in_cell(
    cell: &Cell<'_>,
    pcurve: &Pcurve,
    t0: f64,
    t1: f64,
) -> Option<Pcurve> {
    match find_cell_escape(cell, pcurve, t0, t1) {
        None => Some(pcurve.clone()),
        Some(CellEscape::UnverifiedHull(_)) => refine_nurbs_hull_in_cell(cell, pcurve, t0, t1),
        Some(CellEscape::Point(_) | CellEscape::Uncertified(_)) => None,
    }
}

fn fit_single_piece(
    ctx: &PeriodicContext<'_>,
    bounds: PieceBounds,
    piece_directed: &[Sample],
    crossing_gap: f64,
) -> Result<FittedSubPiece, DomainError> {
    let (t0, t1) = (bounds.from, bounds.to);
    let (t_lo, t_hi) = (t0.min(t1), t0.max(t1));
    let mid_t = (t_lo + t_hi) / 2.;
    let mut ordered_raw = piece_directed.to_vec();
    if t0 > t1 {
        ordered_raw.reverse();
    }
    let mid_hint =
        interpolate_uv(&ordered_raw, mid_t).ok_or(DomainError::Fit(FitError::Ambiguous))?;
    let mid_sample = project_on_sheet(
        ctx.surface,
        ctx.isometry,
        ctx.view,
        mid_t,
        mid_hint,
        ProjectionRequest::Foot(ctx.pre.fit.target()),
        ctx.pre.fit.target(),
    )?;
    // Determine the piece's target cell from the interior sample farthest from cut boundaries so
    // a tangent contact at the midpoint cannot assign the opposite cell.
    let interior_uvs = piece_directed
        .iter()
        .filter(|s| close::strictly_between(s.t.0, t0, t1))
        .map(|s| s.uv.0)
        .chain([mid_sample.uv.0]);
    let piece_cell = ctx.cell.interior_cell(interior_uvs, mid_sample.uv.0);
    let cell_shift = ctx.cell.period_shift(piece_cell);

    // Restore increasing-t order, include `mid_sample`, and shift into the target cell.
    let mut inc_samples: Vec<Sample> = ordered_raw
        .into_iter()
        .chain([mid_sample])
        .map(|s| Sample {
            uv: UVmm(s.uv.0 + cell_shift),
            ..s
        })
        .collect();
    inc_samples.sort_by(|a, b| a.t.0.total_cmp(&b.t.0));
    inc_samples.dedup_by(|a, b| a.t.0 == b.t.0);
    if inc_samples.is_empty() {
        return Err(DomainError::Fit(FitError::Ambiguous));
    }

    let first_uv = inc_samples[0].uv.0;
    let last_uv = inc_samples[inc_samples.len() - 1].uv.0;
    let (raw_start_uv, raw_end_uv) = if t0 <= t1 {
        (first_uv, last_uv)
    } else {
        (last_uv, first_uv)
    };
    let target_start = bounds.start_uv.unwrap_or(raw_start_uv);
    let target_end = bounds.end_uv.unwrap_or(raw_end_uv);

    let (edge_lo, edge_hi) = (ctx.pre.use_.range.0.0, ctx.pre.use_.range.1.0);
    let edge_slack = rounding::of(rounding::range_size(edge_lo, edge_hi));
    let mut fitted = match check_parameter_range(
        ctx.view.span(),
        ctx.view.geometry.period(),
        (Umm(t_lo), Umm(t_hi)),
    ) {
        Ok(()) => {
            let turns = piece_turns(ctx.surface, ctx.view, (Umm(t_lo), Umm(t_hi)), &inc_samples);
            let sampled = SampledRange {
                samples: inc_samples.clone(),
                turns,
            };
            let first_fit = fit_piece_from_samples(
                ctx.surface,
                ctx.isometry,
                ctx.view,
                (Umm(t_lo), Umm(t_hi)),
                &sampled,
                &ctx.pre.fit,
                false,
            )
            .map_err(DomainError::Fit)?;
            ensure_cut_endpoints(ctx, first_fit, bounds, [target_start, target_end], &sampled)?
        }
        Err(err) => {
            let in_range = t_lo.is_finite()
                && t_hi.is_finite()
                && t_lo < t_hi
                && t_lo >= edge_lo - edge_slack
                && t_hi <= edge_hi + edge_slack;
            let is_narrow =
                in_range && (t_hi - t_lo) <= rounding::of(rounding::range_size(t_lo, t_hi));
            if !is_narrow {
                return Err(DomainError::Fit(FitError::Geometry(err)));
            }
            fit_sliver_straight(
                ctx,
                (t_lo, t_hi),
                if t0 <= t1 {
                    [target_start, target_end]
                } else {
                    [target_end, target_start]
                },
                &inc_samples,
            )?
        }
    };

    let mut points = Vec::with_capacity(piece_directed.len().max(2));
    points.push(target_start);
    points.extend(
        piece_directed
            .iter()
            .filter(|s| close::strictly_between(s.t.0, t0, t1))
            .map(|s| s.uv.0 + cell_shift),
    );
    points.push(target_end);

    let (dom_lo, dom_hi) = fitted.pcurve.domain();
    let whole = bounds.top_level && ctx.pre.use_.range == (dom_lo, dom_hi);
    fitted.gap = largest([fitted.gap, crossing_gap].into_iter());
    let cut_piece = CutPiece {
        edge: ctx.pre.use_.edge,
        reversed: ctx.pre.use_.reversed,
        pcurve: fitted.pcurve.clone(),
        from: t0,
        to: t1,
        whole,
        points,
        start_vertex: bounds.start_vertex,
        end_vertex: bounds.end_vertex,
        enters: bounds.enters,
        leaves: bounds.leaves,
        occ: Some((ctx.pre.loop_idx, ctx.pre.use_idx)),
    };
    Ok(FittedSubPiece {
        cut_piece,
        fitted,
        crossing_gap,
        cell_shift,
    })
}

fn ensure_cut_endpoints(
    ctx: &PeriodicContext<'_>,
    fitted: Fitted,
    bounds: PieceBounds,
    target_ends: [Point2; 2],
    sampled: &SampledRange,
) -> Result<Fitted, DomainError> {
    let has_enter = bounds.enters.is_some();
    let has_leave = bounds.leaves.is_some();
    if !has_enter && !has_leave {
        return Ok(fitted);
    }
    let (t0, t1) = (bounds.from, bounds.to);
    let (t_lo, t_hi) = (t0.min(t1), t0.max(t1));
    let fit = &ctx.pre.fit;
    let matches_cuts = |pcurve: &Pcurve| {
        let actual = [pcurve.point(Umm(t0)).0, pcurve.point(Umm(t1)).0];
        let bound = close::uv_rounding([actual[0], actual[1], target_ends[0], target_ends[1]]);
        (!has_enter
            || (actual[0].distance(target_ends[0]) <= bound
                && cell_overshoot(ctx.cell, actual[0]) == 0.))
            && (!has_leave
                || (actual[1].distance(target_ends[1]) <= bound
                    && cell_overshoot(ctx.cell, actual[1]) == 0.))
    };
    if matches_cuts(&fitted.pcurve) {
        return Ok(fitted);
    }
    let try_snap = |candidate: &Pcurve, prior_gap: f64| -> Result<Option<Fitted>, DomainError> {
        let actual = [candidate.point(Umm(t0)).0, candidate.point(Umm(t1)).0];
        let desired = [
            if has_enter { target_ends[0] } else { actual[0] },
            if has_leave { target_ends[1] } else { actual[1] },
        ];
        let uv_move = actual[0]
            .distance(desired[0])
            .max(actual[1].distance(desired[1]));
        let uv_limit = [desired[0], desired[1]]
            .into_iter()
            .filter_map(|p| {
                let [s_min, _] = rounding::stretches(ctx.surface.derivatives(UVmm(p)));
                rounding::to_uv(fit.allowance(), s_min)
            })
            .fold(f64::INFINITY, f64::min);
        let snap_tol = if uv_limit.is_finite() {
            uv_limit.max(close::uv_rounding([
                actual[0], actual[1], desired[0], desired[1],
            ]))
        } else {
            uv_move.max(close::uv_rounding([
                actual[0], actual[1], desired[0], desired[1],
            ]))
        };
        let Some(snapped) = close::snapped(candidate, (t0, t1), actual, desired, snap_tol) else {
            return Ok(None);
        };
        if !matches_cuts(&snapped) {
            return Ok(None);
        }
        let mut remeasured = evaluate_pcurve_fit(
            ctx.surface,
            ctx.isometry,
            ctx.view,
            (Umm(t_lo), Umm(t_hi)),
            sampled,
            fit,
            snapped,
        )
        .map_err(DomainError::Fit)?;
        remeasured.gap = largest([remeasured.gap, prior_gap].into_iter());
        Ok((remeasured.converged || fit.keep_best).then_some(remeasured))
    };
    let first_snap = match try_snap(&fitted.pcurve, fitted.gap)? {
        Some(snapped) if snapped.converged => return Ok(snapped),
        other => other,
    };
    // Anchor canonical cut UV endpoints while retaining measured 3D feet and gaps so the
    // cubic interpolant lands on the canonical covertices (for both exact and numerical inputs).
    let mut anchored = sampled.clone();
    if let Some(first) = anchored.samples.first_mut() {
        let (pin, uv) = if t0 <= t1 {
            (has_enter, target_ends[0])
        } else {
            (has_leave, target_ends[1])
        };
        if pin {
            first.uv = UVmm(uv);
        }
    }
    if let Some(last) = anchored.samples.last_mut() {
        let (pin, uv) = if t0 <= t1 {
            (has_leave, target_ends[1])
        } else {
            (has_enter, target_ends[0])
        };
        if pin {
            last.uv = UVmm(uv);
        }
    }
    let numeric = fit_piece_from_samples(
        ctx.surface,
        ctx.isometry,
        ctx.view,
        (Umm(t_lo), Umm(t_hi)),
        &anchored,
        fit,
        true,
    )
    .map_err(DomainError::Fit)?;
    if matches_cuts(&numeric.pcurve) {
        return Ok(numeric);
    }
    if let Some(snapped) = try_snap(&numeric.pcurve, numeric.gap)? {
        return Ok(snapped);
    }
    if fit.keep_best
        && let Some(snapped) = first_snap
    {
        return Ok(snapped);
    }
    Err(DomainError::Fit(FitError::Ambiguous))
}

fn fit_sliver_straight(
    ctx: &PeriodicContext<'_>,
    (t_lo, t_hi): (f64, f64),
    ends: [Point2; 2],
    samples: &[Sample],
) -> Result<Fitted, DomainError> {
    let fit = &ctx.pre.fit;
    let len = t_hi - t_lo;
    if !(t_lo.is_finite() && t_hi.is_finite() && len.is_finite() && len > 0.) {
        return Err(DomainError::Fit(FitError::Ambiguous));
    }
    let chord = ends[1] - ends[0];
    let pcurve = if chord.length() == len
        && let Ok((line, iso)) = Line::between(&ends[0], &ends[1])
        && let Ok(iso) = golf_spaces::Rigid::new(iso)
        && let Ok(cand) = Pcurve::at_origin(Curve::Line(line), iso, t_lo)
        && {
            let actual = [cand.point(Umm(t_lo)).0, cand.point(Umm(t_hi)).0];
            let bound = close::uv_rounding([ends[0], ends[1], actual[0], actual[1]]);
            cand.domain() == (Umm(t_lo), Umm(t_hi))
                && actual[0].distance(ends[0]) <= bound
                && actual[1].distance(ends[1]) <= bound
        } {
        cand
    } else {
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., len, len], 1, false)
            .map_err(FitError::Nurbs)
            .map_err(DomainError::Fit)?;
        let nurbs = crate::nurbs::NurbsCurve::new(knots, vec![ends[0], ends[1]], None)
            .map_err(FitError::Nurbs)
            .map_err(DomainError::Fit)?;
        Pcurve::at_origin(
            Curve::Nurbs(crate::geometry::NurbsCurve::new(nurbs)?),
            golf_spaces::Rigid::IDENTITY,
            t_lo,
        )?
    };
    let mut seed: Vec<Sample> = samples
        .iter()
        .copied()
        .filter(|s| t_lo <= s.t.0 && s.t.0 <= t_hi)
        .collect();
    for t in [t_lo, (t_lo + t_hi) / 2., t_hi] {
        if !seed.iter().any(|s| s.t.0 == t) {
            let s = project_on_sheet(
                ctx.surface,
                ctx.isometry,
                ctx.view,
                t,
                pcurve.point(Umm(t)),
                ProjectionRequest::Foot(fit.target()),
                fit.target(),
            )?;
            seed.push(s);
        }
    }
    seed.sort_by(|a, b| a.t.0.total_cmp(&b.t.0));
    seed.dedup_by(|a, b| a.t.0 == b.t.0);
    let sampled = SampledRange {
        samples: seed,
        turns: None,
    };
    let fitted = evaluate_pcurve_fit(
        ctx.surface,
        ctx.isometry,
        ctx.view,
        (Umm(t_lo), Umm(t_hi)),
        &sampled,
        fit,
        pcurve,
    )
    .map_err(DomainError::Fit)?;
    if fitted.converged || fit.keep_best {
        Ok(fitted)
    } else {
        Err(DomainError::Fit(FitError::Ambiguous))
    }
}

/// What a pcurve was fitted to: an edge's curve, where it is placed, the part of it the edge covers
/// and its tolerance. A fit is reused only for a use with the same input.
struct FitInput {
    curve: *const Curve<Vector3>,
    placement: golf_spaces::Rigid<Isometry<3>>,
    range: (Umm, Umm),
    tolerance: f64,
    /// How far the fit was found from the edge, where that was asked for.
    found: Option<UseFit>,
}

impl FitInput {
    /// The input of a fit for `use_` of `view`, with how far `fitted`, on `surface` placed by the
    /// isometry, was found from it where `measured` gives them.
    fn of(
        use_: &DomainEdge<'_>,
        view: PlacedRef<'_, Curve<Vector3>>,
        measured: Option<(&Surface, &golf_spaces::Rigid<Isometry<3>>, &Fitted)>,
    ) -> Self {
        let found = measured.map(|(surface, isometry, fitted)| UseFit {
            curve_to_surface: Some(fitted.gap).filter(|gap| gap.is_finite()),
            strip: crate::geometry::precision::strip_samples(
                use_.range,
                surface,
                Some(&fitted.pcurve),
                |u| isometry.inverse_transform_point(view.point(u)),
            ),
        });
        Self {
            curve: view.geometry,
            placement: view.isometry,
            range: use_.range,
            tolerance: use_.tolerance,
            found,
        }
    }

    fn matches(&self, use_: &DomainEdge<'_>, view: PlacedRef<'_, Curve<Vector3>>) -> bool {
        core::ptr::eq(self.curve, view.geometry)
            && self.placement == view.isometry
            && self.range == use_.range
            && self.tolerance == use_.tolerance
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::PI;
    use core::f64::consts::TAU;

    use golf_spaces::Isometry2;
    use golf_spaces::Isometry3;
    use golf_spaces::real;

    use super::*;
    use crate::geometry::Circle;
    use crate::geometry::CoedgeKind;
    use crate::geometry::Cylinder;
    use crate::geometry::Limit;
    use crate::geometry::Placed;
    use crate::geometry::Sphere;
    use crate::geometry::Torus;
    use crate::geometry::domain::area;

    const FIT_TOL: f64 = 1e-6;

    fn rigid2(iso: Isometry2) -> golf_spaces::Rigid<Isometry<2>> {
        golf_spaces::Rigid::new(iso).expect("finite 2D placement")
    }

    fn rigid3(iso: Isometry3) -> golf_spaces::Rigid<Isometry<3>> {
        golf_spaces::Rigid::new(iso).expect("finite 3D placement")
    }
    const DOMAIN_TOL: f64 = 1e-5;

    fn default_domain_options() -> DomainOptions {
        DomainOptions {
            fit: FitOptions {
                tolerance: FIT_TOL,
                ..FitOptions::default()
            },
            tolerance: DOMAIN_TOL,
        }
    }

    fn fit_world_nurbs(knots: &[f64], samples: &[(f64, Point3)]) -> Curve<Vector3> {
        let (fitted_curve, iso) = crate::geometry::NurbsCurve::fit_and_standardised(knots, samples)
            .expect("fit world curve");
        let Curve::Nurbs(nurbs) = fitted_curve else {
            panic!("expected nurbs");
        };
        let raw = crate::nurbs::NurbsCurve::new(
            nurbs.nurbs().knots().clone(),
            nurbs
                .nurbs()
                .control_points()
                .map(|p| iso * p)
                .collect_vec(),
            None,
        )
        .expect("shifted back");
        Curve::Nurbs(crate::geometry::NurbsCurve::new(raw).expect("valid nurbs"))
    }

    /// Samples a 3D curve on a cylinder `(cos(theta), sin(theta), z(t))` as a cubic NURBS.
    fn cylinder_nurbs_curve(
        radius: f64,
        span: f64,
        breaks: usize,
        uv_fn: impl Fn(f64) -> (f64, f64),
    ) -> Curve<Vector3> {
        let knots = (0..=breaks)
            .map(|i| span * i as f64 / breaks as f64)
            .collect_vec();
        let samples = (0..=breaks * 4)
            .map(|i| {
                let t = span * i as f64 / (breaks * 4) as f64;
                let (theta, z) = uv_fn(t);
                let (s, c) = real::sin_cos(theta);
                (t, Point3::new(radius * c, radius * s, z))
            })
            .collect_vec();
        fit_world_nurbs(&knots, &samples)
    }

    #[test]
    fn multi_turn_almost_helix_thread_fits_per_piece_with_exact_covertices_and_area() {
        const RADIUS: f64 = 1.;
        const TURNS: f64 = 3.;
        const PITCH: f64 = 1.;
        const RUNOUT_BUMP: f64 = 0.2;
        const AREA_TOL: f64 = 1e-4;

        let cyl = Surface::Cylinder(Cylinder::new(RADIUS).expect("radius"));
        let span = TURNS * TAU;
        // 3-turn almost-helix: turns 0..2 are linear in v (`z = u / TAU * PITCH`), turn 2..3
        // adds a smooth run-out bend (`RUNOUT_BUMP * sin^2`).
        let thread = cylinder_nurbs_curve(RADIUS, span, 96, |t| {
            let turn = t / TAU;
            let bump = if turn > 2. {
                let s = (turn - 2.).clamp(0., 1.);
                RUNOUT_BUMP * real::sin(core::f64::consts::PI * s).powi(2)
            } else {
                0.
            };
            (t, PITCH * turn + bump)
        });
        // Close a cylindrical strip bounded below by `thread` (running +u from z=0 to z=3) and
        // above by `thread` shifted +0.5 in z (running -u), joined by two vertical lines at u=0.
        let top_thread = thread.clone();
        let (right_line, right_iso) = Line::between(
            &Point3::new(RADIUS, 0., TURNS * PITCH),
            &Point3::new(RADIUS, 0., TURNS * PITCH + 0.5),
        )
        .expect("right edge");
        let right_curve = Curve::Line(right_line);
        let (left_line, left_iso) =
            Line::between(&Point3::new(RADIUS, 0., 0.5), &Point3::new(RADIUS, 0., 0.))
                .expect("left edge");
        let left_curve = Curve::Line(left_line);

        let loop_edges = vec![vec![
            DomainEdge {
                edge: EdgeId(1),
                view: Some(Placed::borrowing(&thread, golf_spaces::Rigid::IDENTITY)),
                reversed: false,
                range: (Umm(0.), Umm(span)),
                ends: [VertexId(0), VertexId(1)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([
                    Point3::new(RADIUS, 0., 0.),
                    Point3::new(RADIUS, 0., TURNS * PITCH),
                ]),
            },
            DomainEdge {
                edge: EdgeId(2),
                view: Some(Placed::borrowing(&right_curve, rigid3(right_iso))),
                reversed: false,
                range: (Umm(0.), Umm(right_curve.span())),
                ends: [VertexId(1), VertexId(2)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([
                    Point3::new(RADIUS, 0., TURNS * PITCH),
                    Point3::new(RADIUS, 0., TURNS * PITCH + 0.5),
                ]),
            },
            DomainEdge {
                edge: EdgeId(3),
                view: Some(Placed::borrowing(
                    &top_thread,
                    rigid3(Isometry3::translation(0., 0., 0.5)),
                )),
                reversed: true,
                range: (Umm(0.), Umm(span)),
                ends: [VertexId(3), VertexId(2)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([
                    Point3::new(RADIUS, 0., 0.5),
                    Point3::new(RADIUS, 0., TURNS * PITCH + 0.5),
                ]),
            },
            DomainEdge {
                edge: EdgeId(4),
                view: Some(Placed::borrowing(&left_curve, rigid3(left_iso))),
                reversed: false,
                range: (Umm(0.), Umm(left_curve.span())),
                ends: [VertexId(3), VertexId(0)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([Point3::new(RADIUS, 0., 0.5), Point3::new(RADIUS, 0., 0.)]),
            },
        ]];
        let mut fits = Vec::new();
        let (domain, report) = face_domain_and_fits(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            true,
            &loop_edges,
            &default_domain_options(),
            Some(&mut fits),
        )
        .expect("multi-turn almost-helix builds domain");

        // Occurrence-level report & 33-point UseFit accounting.
        assert_eq!(report.fitted, 4);
        assert!(report.error.is_finite() && report.error <= DOMAIN_TOL);
        assert!(report.gap.is_finite() && report.gap <= DOMAIN_TOL);
        assert_eq!(fits.len(), 1);
        assert_eq!(fits[0].len(), 4);
        for use_fit in &fits[0] {
            let uf = use_fit.expect("unknown edge has UseFit");
            assert!(uf.curve_to_surface.is_some_and(|g| g.is_finite()));
            assert!(uf.strip.is_some_and(|(e, _)| e <= DOMAIN_TOL));
        }

        // Thread edge (EdgeId(1)) was cut across 3 periodic turns into 4 pieces; every cut piece's
        // `pcurve.domain()` equals its explicit `range`, and pcurve.point(t_cut) matches covertex.
        let thread_pieces = domain
            .loops()
            .iter()
            .flat_map(|l| &l.coedges)
            .filter(|c| c.edge() == Some(EdgeId(1)))
            .collect_vec();
        assert_eq!(thread_pieces.len(), 4);
        let mut saw_straight = false;
        let mut saw_curved = false;
        for c in &thread_pieces {
            let CoedgeKind::Edge {
                range: Some((lo, hi)),
                ..
            } = c.kind
            else {
                panic!("expected split range on thread piece: {:?}", c.kind);
            };
            assert_eq!(c.pcurve.domain(), (lo, hi));
            let actual = c.pcurve.point(lo).0;
            assert!(
                actual.distance(c.start.uv) <= close::uv_rounding([actual, c.start.uv]),
                "cut piece start diverged from covertex"
            );
            match c.pcurve.curve() {
                Curve::Line(_) | Curve::Mapped(_) => saw_straight = true,
                Curve::Nurbs(n) if n.nurbs().degree() == 1 => saw_straight = true,
                Curve::Nurbs(_) | Curve::Coordinates(_) => saw_curved = true,
                _ => {}
            }
        }
        assert!(saw_straight, "expected straight turns to simplify");
        assert!(saw_curved, "expected bent run-out turn to fit numerically");

        // Opposite periodic cut sides have bit-for-bit equal `v_cut` values and exact limits.
        let period_limits = domain
            .limits()
            .filter(|l| matches!(l, Limit::Period { axis: 0, .. }))
            .count();
        assert_eq!(period_limits, 6);
        let mut cut_u_min = f64::INFINITY;
        let mut cut_u_max = f64::NEG_INFINITY;
        for l in domain.loops() {
            for c in &l.coedges {
                if let CoedgeKind::Limit(Limit::Period { axis: 0, at }) = c.kind {
                    cut_u_min = cut_u_min.min(at);
                    cut_u_max = cut_u_max.max(at);
                }
            }
        }
        let mut left_vs = Vec::new();
        let mut right_vs = Vec::new();
        for l in domain.loops() {
            let n = l.coedges.len();
            for (i, c) in l.coedges.iter().enumerate() {
                if let CoedgeKind::Limit(Limit::Period { axis: 0, at }) = c.kind {
                    let end_uv = l.coedges[(i + 1) % n].start.uv;
                    let target = if at == cut_u_min {
                        &mut left_vs
                    } else {
                        assert_eq!(at, cut_u_max);
                        &mut right_vs
                    };
                    target.push(c.start.uv.y.to_bits());
                    target.push(end_uv.y.to_bits());
                }
            }
        }
        left_vs.sort();
        right_vs.sort();
        assert_eq!(
            left_vs, right_vs,
            "opposite periodic cut sides must share bit-exact v_cut"
        );
        // Closed-form strip area on radius-1 cylinder: 3 turns * TAU * height 0.5 = 1.5 * TAU.
        let expected_area = TURNS * TAU * RADIUS * 0.5;
        let measured_area = area(&cyl, &domain);
        assert!(
            (measured_area - expected_area).abs() <= AREA_TOL,
            "expected area {expected_area}, got {measured_area}"
        );
        let interior = domain.interior().expect("helix strip has interior point");
        assert_eq!(domain.winding(interior.point), 1);
    }

    #[test]
    fn torus_corner_crossing_handles_exact_near_and_reversed_traversals() {
        const MAJOR: f64 = 3.;
        const MINOR: f64 = 1.;
        let torus = Surface::Torus(Torus::new(MAJOR, MINOR).expect("torus"));
        let u_period = TAU * MAJOR;
        let v_period = TAU * MINOR;

        // Build a 4-edge loop on the torus whose diagonal edge crosses both periodic cuts at the
        // exact corner, near-corner (+u then +v), near-corner (+v then +u), and reversed.
        for (v_offset, reversed) in [(0., false), (0.05, false), (-0.05, false), (0., true)] {
            let torus_nurbs = |du_fn: Box<dyn Fn(f64) -> (f64, f64)>| -> Curve<Vector3> {
                let knots = (0..=8).map(|i| i as f64 / 8.).collect_vec();
                let pts = (0..=32)
                    .map(|i| {
                        let t = i as f64 / 32.;
                        let (u, v) = du_fn(t);
                        (t, torus.point(UVmm::new(u, v)))
                    })
                    .collect_vec();
                fit_world_nurbs(&knots, &pts)
            };
            // Main strip `[0, +0.5]` bounded below by `e_diag` (`(t*u_p, t*v_p)` when `v_offset ==
            // 0`, passing through `(0.5*u_p, 0.5*v_p)` by exact odd symmetry), paired with a second
            // disjoint band `[-0.5, -0.25]` so vertex `v` spans `[-0.5, +0.5]` and `cut()` places
            // `u_cut = 0.5 * u_p` and `v_cut = 0.5 * v_p` identically.
            let e_diag = torus_nurbs(Box::new(move |t| {
                (t * u_period, t * v_period + v_offset * real::sin(PI * t))
            }));
            let e_diag_top = torus_nurbs(Box::new(move |t| {
                (
                    t * u_period,
                    t * v_period + 0.5 + v_offset * real::sin(PI * t),
                )
            }));
            let e_up = torus_nurbs(Box::new(|t| (u_period, v_period + 0.5 * t)));
            let e_down = torus_nurbs(Box::new(|t| (0., 0.5 * (1. - t))));
            let b_bot = torus_nurbs(Box::new(|t| (t * u_period, t * v_period - 0.5)));
            let b_top = torus_nurbs(Box::new(|t| (t * u_period, t * v_period - 0.25)));
            let b_up = torus_nurbs(Box::new(|t| (u_period, v_period - 0.5 + 0.25 * t)));
            let b_down = torus_nurbs(Box::new(|t| (0., -0.25 - 0.25 * t)));

            let p0 = torus.point(UVmm::new(0., 0.));
            let p1 = torus.point(UVmm::new(u_period, v_period));
            let p2 = torus.point(UVmm::new(u_period, v_period + 0.5));
            let p3 = torus.point(UVmm::new(0., 0.5));
            let q0 = torus.point(UVmm::new(0., -0.5));
            let q1 = torus.point(UVmm::new(u_period, v_period - 0.5));
            let q2 = torus.point(UVmm::new(u_period, v_period - 0.25));
            let q3 = torus.point(UVmm::new(0., -0.25));

            let band_loop = if !reversed {
                vec![
                    DomainEdge {
                        edge: EdgeId(5),
                        view: Some(Placed::borrowing(&b_bot, golf_spaces::Rigid::IDENTITY)),
                        reversed: false,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(4), VertexId(5)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([q0, q1]),
                    },
                    DomainEdge {
                        edge: EdgeId(6),
                        view: Some(Placed::borrowing(&b_up, golf_spaces::Rigid::IDENTITY)),
                        reversed: false,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(5), VertexId(6)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([q1, q2]),
                    },
                    DomainEdge {
                        edge: EdgeId(7),
                        view: Some(Placed::borrowing(&b_top, golf_spaces::Rigid::IDENTITY)),
                        reversed: true,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(7), VertexId(6)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([q3, q2]),
                    },
                    DomainEdge {
                        edge: EdgeId(8),
                        view: Some(Placed::borrowing(&b_down, golf_spaces::Rigid::IDENTITY)),
                        reversed: false,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(7), VertexId(4)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([q3, q0]),
                    },
                ]
            } else {
                vec![
                    DomainEdge {
                        edge: EdgeId(8),
                        view: Some(Placed::borrowing(&b_down, golf_spaces::Rigid::IDENTITY)),
                        reversed: true,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(7), VertexId(4)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([q3, q0]),
                    },
                    DomainEdge {
                        edge: EdgeId(7),
                        view: Some(Placed::borrowing(&b_top, golf_spaces::Rigid::IDENTITY)),
                        reversed: false,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(7), VertexId(6)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([q3, q2]),
                    },
                    DomainEdge {
                        edge: EdgeId(6),
                        view: Some(Placed::borrowing(&b_up, golf_spaces::Rigid::IDENTITY)),
                        reversed: true,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(5), VertexId(6)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([q1, q2]),
                    },
                    DomainEdge {
                        edge: EdgeId(5),
                        view: Some(Placed::borrowing(&b_bot, golf_spaces::Rigid::IDENTITY)),
                        reversed: true,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(4), VertexId(5)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([q0, q1]),
                    },
                ]
            };

            let mut loop_edges = if !reversed {
                vec![vec![
                    DomainEdge {
                        edge: EdgeId(1),
                        view: Some(Placed::borrowing(&e_diag, golf_spaces::Rigid::IDENTITY)),
                        reversed: false,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(0), VertexId(1)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([p0, p1]),
                    },
                    DomainEdge {
                        edge: EdgeId(2),
                        view: Some(Placed::borrowing(&e_up, golf_spaces::Rigid::IDENTITY)),
                        reversed: false,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(1), VertexId(2)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([p1, p2]),
                    },
                    DomainEdge {
                        edge: EdgeId(3),
                        view: Some(Placed::borrowing(&e_diag_top, golf_spaces::Rigid::IDENTITY)),
                        reversed: true,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(3), VertexId(2)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([p3, p2]),
                    },
                    DomainEdge {
                        edge: EdgeId(4),
                        view: Some(Placed::borrowing(&e_down, golf_spaces::Rigid::IDENTITY)),
                        reversed: false,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(3), VertexId(0)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([p3, p0]),
                    },
                ]]
            } else {
                // Reverse the entire loop (flipped sense) so the unknown diagonal runs reversed.
                vec![vec![
                    DomainEdge {
                        edge: EdgeId(4),
                        view: Some(Placed::borrowing(&e_down, golf_spaces::Rigid::IDENTITY)),
                        reversed: true,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(3), VertexId(0)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([p3, p0]),
                    },
                    DomainEdge {
                        edge: EdgeId(3),
                        view: Some(Placed::borrowing(&e_diag_top, golf_spaces::Rigid::IDENTITY)),
                        reversed: false,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(3), VertexId(2)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([p3, p2]),
                    },
                    DomainEdge {
                        edge: EdgeId(2),
                        view: Some(Placed::borrowing(&e_up, golf_spaces::Rigid::IDENTITY)),
                        reversed: true,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(1), VertexId(2)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([p1, p2]),
                    },
                    DomainEdge {
                        edge: EdgeId(1),
                        view: Some(Placed::borrowing(&e_diag, golf_spaces::Rigid::IDENTITY)),
                        reversed: true,
                        range: (Umm(0.), Umm(1.)),
                        ends: [VertexId(0), VertexId(1)],
                        known: None,
                        tolerance: FIT_TOL,
                        points: Some([p0, p1]),
                    },
                ]]
            };
            loop_edges.push(band_loop);
            let (domain, report) = face_domain(
                &torus,
                &golf_spaces::Rigid::IDENTITY,
                !reversed,
                &loop_edges,
                &default_domain_options(),
            )
            .expect("torus corner domain closes cleanly");
            assert_eq!(report.fitted, 8);
            assert!(domain.wraps(0) && domain.wraps(1));
            let mut diag_ranges = Vec::new();
            for l in domain.loops() {
                let n = l.coedges.len();
                for (i, c) in l.coedges.iter().enumerate() {
                    let next = &l.coedges[(i + 1) % n];
                    let (_, end_t) = c.ends();
                    let end_uv = c.pcurve.point(end_t).0;
                    assert!(
                        end_uv.distance(next.start.uv) <= DOMAIN_TOL,
                        "torus corner coedge discontinuity: {:?} vs {:?}",
                        end_uv,
                        next.start.uv
                    );
                    if let CoedgeKind::Edge {
                        edge,
                        range: Some((lo, hi)),
                        ..
                    } = c.kind
                    {
                        assert!(hi.0 > lo.0, "zero-width torus piece emitted");
                        assert_eq!(c.pcurve.domain(), (lo, hi));
                        if edge == EdgeId(1) {
                            diag_ranges.push((lo.0, hi.0));
                        }
                    }
                }
            }
            diag_ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
            let expected_pieces = if v_offset == 0. { 2 } else { 3 };
            assert_eq!(
                diag_ranges.len(),
                expected_pieces,
                "diagonal must split into {expected_pieces} pieces for v_offset={v_offset}"
            );
            assert_eq!(diag_ranges[0].0, 0.);
            assert_eq!(diag_ranges.last().expect("last diagonal piece").1, 1.);
            for w in diag_ranges.windows(2) {
                assert_eq!(w[0].1, w[1].0, "diagonal cut pieces must meet identically");
            }
        }
    }

    #[test]
    fn excursion_tangent_touch_along_cut_and_aliased_periodic_nurbs() {
        const RADIUS: f64 = 1.;
        let cyl = Surface::Cylinder(Cylinder::new(RADIUS).expect("cylinder"));
        // 1. Excursion-and-return on equal endpoint cells, tangent touch on u_cut, and along u_cut.
        // Build a cell with cut at u = 0 (`start = 0., period = TAU`).
        let cell = Cell {
            surface: &cyl,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: TAU,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: DOMAIN_TOL,
        };
        let fit = FitOptions {
            tolerance: FIT_TOL,
            ..FitOptions::default()
        };
        // Narrow excursion dipping across u = 0 to u = -0.3 around t = 0.37 and returning to
        // u = 0.2 on `[0, 1]`. Seed coarse samples that all stay strictly inside `u > 0` so
        // `find_cell_escape` is guaranteed to trigger, detect the excursion, and split it.
        let excursion = cylinder_nurbs_curve(RADIUS, 1., 24, |t| {
            let bump = -0.5 * real::exp(-((t - 0.37) / 0.03).powi(2));
            (0.2 + bump, t)
        });
        let view = Placed::borrowing(&excursion, golf_spaces::Rigid::IDENTITY);
        let coarse_ts = [0., 0.2, 0.5, 0.8, 1.];
        let coarse_samples = coarse_ts
            .into_iter()
            .map(|t| {
                let p = view.point(Umm(t));
                let uv = cyl.project(&p, Some(UVmm::new(0.2, t))).expect("coarse uv");
                let foot = cyl.point(uv);
                Sample {
                    t: Umm(t),
                    uv,
                    foot,
                    gap: (foot - p).length(),
                }
            })
            .collect_vec();
        assert!(
            coarse_samples.iter().all(|s| s.uv.u() > 0.),
            "seed samples must stay strictly inside u > 0 to exercise find_cell_escape"
        );
        let sampled = SampledRange {
            samples: coarse_samples,
            turns: Some(0.1),
        };
        let pre = PreUse {
            loop_idx: 0,
            use_idx: 0,
            use_: DomainEdge {
                edge: EdgeId(1),
                view: Some(view),
                reversed: false,
                range: (Umm(0.), Umm(1.)),
                ends: [VertexId(0), VertexId(1)],
                known: None,
                tolerance: FIT_TOL,
                points: None,
            },
            view: Some(view),
            fit,
            period_shift: Vector2::ZERO,
            samples: sampled
                .samples
                .iter()
                .map(|s| (s.t.0, s.uv.0))
                .collect_vec(),
            base_sampled: Some(sampled),
            start: VertexId(0),
            end: VertexId(1),
            start_at: None,
        };
        let (pieces, _) = split_and_fit_unknown(&cell, &cyl, &golf_spaces::Rigid::IDENTITY, &pre)
            .expect("excursion splits cleanly");
        assert_eq!(
            pieces.len(),
            3,
            "excursion-and-return should produce 3 pieces"
        );
        for p in &pieces {
            assert!(
                find_cell_escape(&cell, &p.pcurve, p.from, p.to).is_none(),
                "fitted excursion piece stayed outside cell"
            );
        }

        // Fit-only overshoot: a smooth curve grazing `u = 0` from above (`u = 0.05 * (t - 0.5)^2`)
        // must produce a certified in-cell pcurve (all NURBS control points inside the cell).
        let grazing_above = cylinder_nurbs_curve(RADIUS, 1., 16, |t| {
            let d = t - 0.5;
            (0.05 * d * d, t)
        });
        let graze_view = Placed::borrowing(&grazing_above, golf_spaces::Rigid::IDENTITY);
        let graze_sampled = sample_range_unwrapped(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            graze_view,
            (Umm(0.), Umm(1.)),
            &fit,
        )
        .expect("grazing above sampled");
        let graze_pre = PreUse {
            samples: graze_sampled
                .samples
                .iter()
                .map(|s| (s.t.0, s.uv.0))
                .collect_vec(),
            base_sampled: Some(graze_sampled),
            view: Some(graze_view),
            ..pre
        };
        let (graze_pieces, _) =
            split_and_fit_unknown(&cell, &cyl, &golf_spaces::Rigid::IDENTITY, &graze_pre)
                .expect("grazing curve certifies containment");
        assert_eq!(graze_pieces.len(), 1);
        assert!(
            find_cell_escape(
                &cell,
                &graze_pieces[0].pcurve,
                graze_pieces[0].from,
                graze_pieces[0].to
            )
            .is_none(),
            "published grazing pcurve must certify conservative cell containment"
        );

        // Tangent touch on u_cut from above (`y >= 0`) and from below (`y <= 0`): both stay 1
        // piece and land inside the cell (from-below shifts into `[0, TAU]` near `TAU`), even when
        // a 3D probe lands directly on `u = 0.0`.
        const TAN_ANGLE: f64 = 0.01;
        let (tan_s, tan_c) = real::sin_cos(TAN_ANGLE);
        let tan_knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 0., 0.5, 0.5, 1., 1., 1.], 2, false)
                .expect("tan knots");
        for sign in [1., -1.] {
            let tangent = Curve::Nurbs(
                crate::geometry::NurbsCurve::new(
                    crate::nurbs::NurbsCurve::new(
                        tan_knots.clone(),
                        vec![
                            Point3::new(RADIUS * tan_c, sign * RADIUS * tan_s, 0.),
                            Point3::new(RADIUS, 0., 0.25),
                            Point3::new(RADIUS, 0., 0.5),
                            Point3::new(RADIUS, 0., 0.75),
                            Point3::new(RADIUS * tan_c, sign * RADIUS * tan_s, 1.),
                        ],
                        None,
                    )
                    .expect("tangent nurbs"),
                )
                .expect("valid tangent"),
            );
            let tan_view = Placed::borrowing(&tangent, golf_spaces::Rigid::IDENTITY);
            let tan_sampled = sample_range_unwrapped(
                &cyl,
                &golf_spaces::Rigid::IDENTITY,
                tan_view,
                (Umm(0.), Umm(1.)),
                &fit,
            )
            .expect("tangent sampled");
            let tan_pre = PreUse {
                samples: tan_sampled
                    .samples
                    .iter()
                    .map(|s| (s.t.0, s.uv.0))
                    .collect_vec(),
                base_sampled: Some(tan_sampled),
                view: Some(tan_view),
                ..pre
            };
            let (tan_pieces, _) =
                split_and_fit_unknown(&cell, &cyl, &golf_spaces::Rigid::IDENTITY, &tan_pre)
                    .expect("tangent touch succeeds");
            assert_eq!(tan_pieces.len(), 1);
            let u_quarter = tan_pieces[0].pcurve.point(Umm(0.25)).u();
            assert!(
                (0. ..=TAU).contains(&u_quarter),
                "tangent sign={sign} placed piece outside cell: u={u_quarter}"
            );
            assert!(
                find_cell_escape(
                    &cell,
                    &tan_pieces[0].pcurve,
                    tan_pieces[0].from,
                    tan_pieces[0].to
                )
                .is_none()
            );
        }

        // Edge running along u_cut (`u = 0`, `v = t`).
        let (along_line, along_iso) =
            Line::between(&Point3::new(RADIUS, 0., 0.), &Point3::new(RADIUS, 0., 1.))
                .expect("along line");
        let along_curve = Curve::Line(along_line);
        let along_view = Placed::borrowing(&along_curve, rigid3(along_iso));
        let along_sampled = sample_range_unwrapped(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            along_view,
            (Umm(0.), Umm(1.)),
            &fit,
        )
        .expect("along sampled");
        let along_pre = PreUse {
            samples: along_sampled
                .samples
                .iter()
                .map(|s| (s.t.0, s.uv.0))
                .collect_vec(),
            base_sampled: Some(along_sampled),
            view: Some(along_view),
            ..pre
        };
        let (along_pieces, _) =
            split_and_fit_unknown(&cell, &cyl, &golf_spaces::Rigid::IDENTITY, &along_pre)
                .expect("along cut succeeds");
        assert_eq!(along_pieces.len(), 1);

        // 2. Aliased multi-turn NURBS on a periodic NURBS cylinder whose coarse initial samples
        // jump > 0.5 period per step (genuinely triggering adaptive halving in
        // `refine_unwrapped_step`).
        const SEGS: usize = 8;
        const ALIAS_TURNS: f64 = 2.5;
        const MAX_WRAP_TOL: f64 = 0.1;
        let u_knots =
            crate::nurbs::KnotVector::new((0..=SEGS + 6).map(|i| i as f64).collect_vec(), 3, true)
                .expect("closed u knots");
        let v_knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("v knots");
        let ring = (0..SEGS)
            .map(|i| {
                let a = TAU * i as f64 / SEGS as f64;
                (real::cos(a), real::sin(a))
            })
            .collect_vec();
        let ctrl = (0..SEGS + 3)
            .flat_map(|i| {
                let (x, y) = ring[i % SEGS];
                [Point3::new(x, y, 0.), Point3::new(x, y, 2.)]
            })
            .collect_vec();
        let periodic_nurbs = Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(
            crate::nurbs::NurbsSurface::new(u_knots, v_knots, ctrl, None).expect("periodic cyl"),
        )));
        let nurbs_period = periodic_nurbs.periods()[0].expect("u is periodic");
        const COARSE_BREAKS: usize = 12;
        let accel_nurbs = cylinder_nurbs_curve(1., 1., COARSE_BREAKS, |t| {
            (ALIAS_TURNS * TAU * t.powi(4), 1.)
        });
        let accel_view = Placed::borrowing(&accel_nurbs, golf_spaces::Rigid::IDENTITY);
        let loose_fit = FitOptions {
            curve_tolerance: 0.25,
            ..fit
        };
        let sampled_multi = sample_range_unwrapped(
            &periodic_nurbs,
            &golf_spaces::Rigid::IDENTITY,
            accel_view,
            (Umm(0.), Umm(1.)),
            &loose_fit,
        )
        .expect("forward unwrapping resolves aliased NURBS on periodic NURBS");
        // Build the exact depth-0 parameter set (uniform 17 steps + 0.5 + NURBS breaks, plus one
        // mandatory midpoint per initial interval) and verify `sampled_multi` strictly exceeds it.
        let mut initial_ts: Vec<f64> = (0..=17)
            .map(|k| k as f64 / 17.)
            .chain((0..=COARSE_BREAKS).map(|k| k as f64 / COARSE_BREAKS as f64))
            .chain([0.5])
            .collect();
        initial_ts.sort_by(f64::total_cmp);
        initial_ts.dedup();
        let depth0_count = 2 * initial_ts.len() - 1;
        assert!(
            sampled_multi.samples.len() > depth0_count,
            "expected recursive subdivision past depth-0 ({depth0_count}), got {}",
            sampled_multi.samples.len()
        );
        let u_span =
            sampled_multi.samples.last().expect("last").uv.u() - sampled_multi.samples[0].uv.u();
        assert!(
            (u_span - ALIAS_TURNS * nurbs_period).abs() <= MAX_WRAP_TOL * nurbs_period,
            "aliased periodic NURBS lost turns: u_span={u_span}, expected {}",
            ALIAS_TURNS * nurbs_period
        );

        // 2b. Slender straight axial rulings on both an analytic cylinder (L = 10_000, R = 0.001)
        // and a periodic NURBS cylinder (L / R = 50_000) succeed without false Ambiguous or
        // recursive subdivision, while a steep 68-turn mapped helix (`r = 1, H = 100`) on the
        // same periodic NURBS cylinder still resolves every turn despite tiny 3D bend.
        const SLENDER_R: f64 = 0.001;
        const SLENDER_L: f64 = 10_000.;
        let thin_cyl = Surface::Cylinder(Cylinder::new(SLENDER_R).expect("thin cylinder"));
        let (axial_line, axial_iso) = Line::between(
            &Point3::new(SLENDER_R, 0., 0.),
            &Point3::new(SLENDER_R, 0., SLENDER_L),
        )
        .expect("axial line");
        let axial_curve = Curve::Line(axial_line);
        let axial_sampled = sample_range_unwrapped(
            &thin_cyl,
            &golf_spaces::Rigid::IDENTITY,
            Placed::borrowing(&axial_curve, rigid3(axial_iso)),
            (Umm(0.), Umm(SLENDER_L)),
            &fit,
        )
        .expect("slender axial line on thin cylinder must not fail");
        assert_eq!(
            axial_sampled.samples.len(),
            9,
            "straight axial edge on thin cylinder should not recursively subdivide"
        );

        const NURBS_AXIAL_L: f64 = 50_000.;
        let long_ctrl = (0..SEGS + 3)
            .flat_map(|i| {
                let (x, y) = ring[i % SEGS];
                [Point3::new(x, y, 0.), Point3::new(x, y, NURBS_AXIAL_L)]
            })
            .collect_vec();
        let long_nurbs_cyl = Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(
            crate::nurbs::NurbsSurface::new(
                crate::nurbs::KnotVector::new(
                    (0..=SEGS + 6).map(|i| i as f64).collect_vec(),
                    3,
                    true,
                )
                .expect("long u knots"),
                crate::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
                    .expect("long v knots"),
                long_ctrl,
                None,
            )
            .expect("long periodic cyl"),
        )));
        let (long_line, long_iso) = Line::between(
            &Point3::new(1., 0., 0.),
            &Point3::new(1., 0., NURBS_AXIAL_L),
        )
        .expect("long axial line");
        let long_curve = Curve::Line(long_line);
        let long_sampled = sample_range_unwrapped(
            &long_nurbs_cyl,
            &golf_spaces::Rigid::IDENTITY,
            Placed::borrowing(&long_curve, rigid3(long_iso)),
            (Umm(0.), Umm(NURBS_AXIAL_L)),
            &fit,
        )
        .expect("slender axial line on periodic NURBS cylinder must not fail");
        assert_eq!(
            long_sampled.samples.len(),
            9,
            "straight axial edge on periodic NURBS should not recursively subdivide"
        );

        // Steep 68-turn mapped helix (4 turns per coarse interval, total 3D tangent spread per
        // coarse step ~0.25 rad < FRAC_PI_2): periodic-axis travel bound resolves all 68 turns.
        const STEEP_TURNS: f64 = 68.;
        const STEEP_RISE: f64 = 100.;
        let steep_span = STEEP_TURNS * TAU;
        let steep_helix = Curve::Sinusoid(
            crate::geometry::Sinusoid::new(
                Vector3::new(0., 0., STEEP_RISE),
                Vector3::new(1., 0., 0.),
                Vector3::new(0., 1., 0.),
                1.,
                steep_span,
            )
            .expect("steep helix"),
        );
        let id_map = crate::geometry::Turning::new(
            0.,
            vec![0., steep_span],
            vec![crate::geometry::Piece {
                offset: 0.,
                a: 1.,
                b: 0.,
                c: 0.,
            }],
        )
        .expect("identity turning map");
        let mapped_helix = Curve::Mapped(
            crate::geometry::Mapped::turning(steep_helix, id_map).expect("mapped steep helix"),
        );
        let steep_sampled = sample_range_unwrapped(
            &long_nurbs_cyl,
            &golf_spaces::Rigid::IDENTITY,
            Placed::borrowing(&mapped_helix, golf_spaces::Rigid::IDENTITY),
            (Umm(0.), Umm(steep_span)),
            &loose_fit,
        )
        .expect("steep 68-turn mapped helix unwraps cleanly");
        let steep_u_span =
            steep_sampled.samples.last().expect("last").uv.u() - steep_sampled.samples[0].uv.u();
        assert!(
            (steep_u_span - STEEP_TURNS * nurbs_period).abs() <= MAX_WRAP_TOL * nurbs_period,
            "steep mapped helix lost turns: u_span={steep_u_span}, expected {}",
            STEEP_TURNS * nurbs_period
        );

        // Sheared + knot-rescaled periodic NURBS cylinder (`z += SHEAR_A * y`, u-knots scaled by
        // `KNOT_SCALE` so `|dS/du| < rounding::of(|dS/dv|)`): transverse metric still resolves
        // all +68 signed turns of the same steep mapped helix.
        const SHEAR_A: f64 = 20.;
        const KNOT_SCALE: f64 = 1e8;
        let sheared_ctrl = (0..SEGS + 3)
            .flat_map(|i| {
                let (x, y) = ring[i % SEGS];
                let shear = SHEAR_A * y;
                [
                    Point3::new(x, y, shear - 2. * SHEAR_A),
                    Point3::new(x, y, shear + NURBS_AXIAL_L),
                ]
            })
            .collect_vec();
        let sheared_nurbs_cyl = Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(
            crate::nurbs::NurbsSurface::new(
                crate::nurbs::KnotVector::new(
                    (0..=SEGS + 6).map(|i| i as f64 * KNOT_SCALE).collect_vec(),
                    3,
                    true,
                )
                .expect("sheared u knots"),
                crate::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
                    .expect("sheared v knots"),
                sheared_ctrl,
                None,
            )
            .expect("sheared periodic cyl"),
        )));
        let sheared_period = sheared_nurbs_cyl.periods()[0].expect("sheared cylinder u period");
        let sheared_sampled = sample_range_unwrapped(
            &sheared_nurbs_cyl,
            &golf_spaces::Rigid::IDENTITY,
            Placed::borrowing(&mapped_helix, golf_spaces::Rigid::IDENTITY),
            (Umm(0.), Umm(steep_span)),
            &loose_fit,
        )
        .expect("sheared knot-rescaled steep 68-turn mapped helix unwraps cleanly");
        let sheared_u_span = sheared_sampled.samples.last().expect("last").uv.u()
            - sheared_sampled.samples[0].uv.u();
        assert!(
            (sheared_u_span - STEEP_TURNS * sheared_period).abs() <= MAX_WRAP_TOL * sheared_period,
            "sheared periodic NURBS lost turns: u_span={sheared_u_span}, expected {}",
            STEEP_TURNS * sheared_period
        );

        // 3. Shifted closed NURBS evaluated one full period past its stored knot span succeeds.
        let closed_knots =
            crate::nurbs::KnotVector::new((0..=SEGS + 6).map(|i| i as f64).collect_vec(), 3, true)
                .expect("closed curve knots");
        let closed_ctrl = (0..SEGS + 3)
            .map(|i| {
                let (x, y) = ring[i % SEGS];
                Point3::new(x, y, 1.)
            })
            .collect_vec();
        let closed_curve = Curve::Nurbs(
            crate::geometry::NurbsCurve::new(
                crate::nurbs::NurbsCurve::new(closed_knots, closed_ctrl, None)
                    .expect("closed nurbs curve"),
            )
            .expect("valid closed nurbs curve"),
        );
        let closed_period = closed_curve.period().expect("closed nurbs is periodic");
        let shifted_closed = sample_range_unwrapped(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            Placed::borrowing(&closed_curve, golf_spaces::Rigid::IDENTITY),
            (Umm(closed_period), Umm(2. * closed_period)),
            &loose_fit,
        )
        .expect("shifted closed NURBS unwraps cleanly");
        let closed_u_span =
            shifted_closed.samples.last().expect("last").uv.u() - shifted_closed.samples[0].uv.u();
        assert!((closed_u_span - TAU).abs() <= MAX_WRAP_TOL * TAU);

        // 4. Tight 3D U-turn / hairpin on a cylinder turns PI radians over ~0.03 mm without
        // triggering a false Ambiguous error from the 3D turn guard.
        const HAIRPIN_R: f64 = 0.005;
        let hairpin = cylinder_nurbs_curve(RADIUS, 1., 8, |t| {
            let a = core::f64::consts::PI * t;
            (
                1. + HAIRPIN_R * real::cos(a),
                0.5 + HAIRPIN_R * real::sin(a),
            )
        });
        sample_range_unwrapped(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            Placed::borrowing(&hairpin, golf_spaces::Rigid::IDENTITY),
            (Umm(0.), Umm(1.)),
            &fit,
        )
        .expect("tight 3D hairpin on cylinder unwraps without false Ambiguous");
    }

    #[test]
    fn crossing_refinement_at_large_origin_poles_keep_best_and_post_close_precision() {
        const FAR: f64 = 1e6;
        const STEEP_SPAN: f64 = 1e-4;
        let cyl = Surface::Cylinder(Cylinder::new(1.).expect("cylinder"));
        let cell = Cell {
            surface: &cyl,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: TAU,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: DOMAIN_TOL,
        };
        // 1. Steep off-centre crossing at parameter scale 1e6 AND sheet UV near 1e6 with tight
        // spatial allowance: bisection must continue past both `param_floor` and `uv_stop` until
        // the raised 3D point satisfies `tight_fit.allowance()`.
        let steep_circle = Curve::Circle(Circle::full(1.).expect("unit circle"));
        let steep_view = Placed::borrowing(&steep_circle, golf_spaces::Rigid::IDENTITY);
        let t_a = FAR - 0.5 * STEEP_SPAN;
        let t_b = FAR + 0.5 * STEEP_SPAN;
        let sheet_shift = (FAR / TAU).round() * TAU;
        let uv_a = cyl
            .project(
                &steep_view.point(Umm(t_a)),
                Some(UVmm::new(sheet_shift, 0.)),
            )
            .expect("start projection on cylinder")
            .0;
        let uv_b = cyl
            .project(&steep_view.point(Umm(t_b)), Some(UVmm(uv_a)))
            .expect("end projection on cylinder")
            .0;
        let boundary = uv_a.x + 0.37 * (uv_b.x - uv_a.x);
        let tight_fit = FitOptions {
            tolerance: 1e-9,
            ..FitOptions::default()
        };
        let pre_steep = PreUse {
            loop_idx: 0,
            use_idx: 0,
            use_: DomainEdge {
                edge: EdgeId(1),
                view: Some(steep_view),
                reversed: false,
                range: (Umm(t_a), Umm(t_b)),
                ends: [VertexId(0), VertexId(1)],
                known: None,
                tolerance: 1e-9,
                points: None,
            },
            view: Some(steep_view),
            fit: tight_fit,
            period_shift: Vector2::ZERO,
            samples: vec![(t_a, uv_a), (t_b, uv_b)],
            base_sampled: None,
            start: VertexId(0),
            end: VertexId(1),
            start_at: None,
        };
        let ctx_steep = PeriodicContext {
            cell: &cell,
            surface: &cyl,
            isometry: &golf_spaces::Rigid::IDENTITY,
            view: steep_view,
            pre: &pre_steep,
        };
        let refined = refine_crossing_3d(&ctx_steep, (t_a, uv_a), (t_b, uv_b), 0, boundary, TAU)
            .expect("shifted 1e6 off-centre crossing refines to spatial allowance");
        let raised_boundary = cyl.point(UVmm::new(boundary, refined.uv.v()));
        let spatial_err = (raised_boundary - refined.foot).length();
        let spatial_bound = tight_fit.allowance()
            + rounding::of(rounding::size_of([raised_boundary, refined.foot]));
        assert!(
            spatial_err <= spatial_bound,
            "off-centre 1e6 crossing exceeded spatial allowance: {spatial_err} > {spatial_bound}"
        );

        // 1b. World-space 1e6-translated and scaled (R = 100) cylinder crossing refinement.
        const WORLD_RADIUS: f64 = 100.;
        let big_cyl = Surface::Cylinder(Cylinder::new(WORLD_RADIUS).expect("big cylinder"));
        let big_period = big_cyl.periods()[0].expect("big cylinder u period");
        let world_iso = rigid3(Isometry3::translation(FAR, -FAR, FAR));
        let big_circle = Curve::Circle(Circle::full(WORLD_RADIUS).expect("big circle"));
        let big_view = Placed::borrowing(&big_circle, world_iso);
        let big_cell = Cell {
            surface: &big_cyl,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: big_period,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: DOMAIN_TOL,
        };
        let big_fit = FitOptions {
            tolerance: FIT_TOL,
            ..FitOptions::default()
        };
        let pre_big = PreUse {
            view: Some(big_view),
            fit: big_fit,
            use_: DomainEdge {
                view: Some(big_view),
                range: (Umm(0.), Umm(big_circle.span())),
                tolerance: FIT_TOL,
                ..pre_steep.use_
            },
            ..pre_steep.clone()
        };
        let ctx_big = PeriodicContext {
            cell: &big_cell,
            surface: &big_cyl,
            isometry: &world_iso,
            view: big_view,
            pre: &pre_big,
        };
        let big_hit = refine_crossing_3d(
            &ctx_big,
            (0., Point2::new(-1., 0.)),
            (2.3, Point2::new(1.3, 0.)),
            0,
            0.,
            big_period,
        )
        .expect("world-translated and scaled crossing refines cleanly");
        let big_snapped = big_cyl.point(UVmm::new(0., big_hit.uv.v()));
        let big_err = (big_snapped - big_hit.foot).length();
        let big_limit =
            big_fit.allowance() + rounding::of(rounding::size_of([big_snapped, big_hit.foot]));
        assert!(big_err <= big_limit);

        // 2. Pole-adjacent crossing on a sphere (`axis_stretch <= rounding::of(s_max)`): verifies
        // `uv_stop <= uv_limit` has no 10x inversion near a pole.
        let sphere = Surface::Sphere(Sphere::new(1.).expect("sphere"));
        let pole_cell = Cell {
            surface: &sphere,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: TAU,
                },
                ParameterLimits::Open {
                    low: Some(-core::f64::consts::FRAC_PI_2),
                    high: Some(core::f64::consts::FRAC_PI_2),
                },
            ],
            anticlockwise: true,
            tolerance: DOMAIN_TOL,
        };
        let lat = core::f64::consts::FRAC_PI_2 - 1e-13;
        let r_lat = real::cos(lat);
        let z_lat = real::sin(lat);
        let tiny_circle = Curve::Circle(Circle::full(r_lat.max(1e-12)).expect("pole circle"));
        let tiny_iso = rigid3(Isometry3::translation(0., 0., z_lat));
        let tiny_view = Placed::borrowing(&tiny_circle, tiny_iso);
        let pole_fit = FitOptions {
            tolerance: FIT_TOL,
            ..FitOptions::default()
        };
        let pre_pole = PreUse {
            view: Some(tiny_view),
            fit: pole_fit,
            use_: DomainEdge {
                view: Some(tiny_view),
                range: (Umm(0.), Umm(tiny_circle.span())),
                ..pre_steep.use_
            },
            ..pre_steep.clone()
        };
        let ctx_pole = PeriodicContext {
            cell: &pole_cell,
            surface: &sphere,
            isometry: &golf_spaces::Rigid::IDENTITY,
            view: tiny_view,
            pre: &pre_pole,
        };
        let (pole_stop, pole_limit, pole_req) =
            crossing_uv_bounds(&sphere, UVmm::new(0., lat), 0, TAU, TAU, &pole_fit)
                .expect("pole bounds");
        assert!(
            pole_stop <= pole_limit && pole_req <= pole_limit,
            "uv_stop and param_req must never exceed uv_limit"
        );
        let pole_hit = refine_crossing_3d(
            &ctx_pole,
            (0., Point2::new(-0.1, lat)),
            (0.2 * tiny_circle.span(), Point2::new(0.1, lat)),
            0,
            0.,
            TAU,
        )
        .expect("pole-adjacent crossing refines cleanly");
        assert!(pole_hit.uv.u().abs() <= pole_limit);

        // 3. `ensure_cut_endpoints` with `keep_best: true` and numerical `first_fit` retains
        // canonical cut covertices instead of turning `keep_best: true` into Ambiguous.
        let wave = cylinder_nurbs_curve(1., 1., 8, |t| (0.5 * t, 0.2 * real::sin(TAU * t)));
        let wave_view = Placed::borrowing(&wave, golf_spaces::Rigid::IDENTITY);
        let keep_best_fit = FitOptions {
            tolerance: 1e-12,
            max_spans: 2,
            keep_best: true,
            ..FitOptions::default()
        };
        let wave_sampled = sample_range_unwrapped(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            wave_view,
            (Umm(0.), Umm(1.)),
            &keep_best_fit,
        )
        .expect("wave sampled");
        let pre_wave = PreUse {
            view: Some(wave_view),
            fit: keep_best_fit,
            use_: DomainEdge {
                view: Some(wave_view),
                range: (Umm(0.), Umm(1.)),
                ..pre_steep.use_
            },
            ..pre_steep.clone()
        };
        let ctx_wave = PeriodicContext {
            cell: &cell,
            surface: &cyl,
            isometry: &golf_spaces::Rigid::IDENTITY,
            view: wave_view,
            pre: &pre_wave,
        };
        let first_num = fit_piece_from_samples(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            wave_view,
            (Umm(0.), Umm(1.)),
            &wave_sampled,
            &keep_best_fit,
            true,
        )
        .expect("numerical first fit");
        assert!(first_num.method.is_some());
        let shifted_target = [
            wave_sampled.samples[0].uv.0 + Vector2::new(1e-5, 0.),
            wave_sampled.samples.last().expect("last").uv.0,
        ];
        let cut_bounds = PieceBounds {
            from: 0.,
            to: 1.,
            enters: Some(Side::Left),
            leaves: None,
            start_uv: Some(shifted_target[0]),
            end_uv: None,
            start_vertex: None,
            end_vertex: Some(VertexId(1)),
            top_level: false,
        };
        let anchored = ensure_cut_endpoints(
            &ctx_wave,
            first_num,
            cut_bounds,
            shifted_target,
            &wave_sampled,
        )
        .expect("keep_best numerical fit anchors canonical cut endpoint");
        let actual_start = anchored.pcurve.point(Umm(0.)).0;
        let actual_end = anchored.pcurve.point(Umm(1.)).0;
        assert!(
            actual_start.distance(shifted_target[0])
                <= close::uv_rounding([
                    actual_start,
                    actual_end,
                    shifted_target[0],
                    shifted_target[1],
                ])
        );

        // 4. Post-`close_pieces` `UseFit` measurement reflects `on_covertices` snapping: a vertex
        // displaced by 5e-4 inside a 1e-2 closing tolerance moves the published coedge, and
        // `fits_out` reports that post-close error rather than the pre-close exact line's ~0.
        const VERTEX_SHIFT: f64 = 5e-4;
        const LOOSE_CLOSE_TOL: f64 = 1e-2;
        let rect_edges = [
            (Point3::new(1., 0., 0.), Point3::new(1., 0., 1.)),
            (Point3::new(1., 0., 1.), Point3::new(0., 1., 1.)),
            (Point3::new(0., 1., 1.), Point3::new(0., 1., 0.)),
            (Point3::new(0., 1., 0.), Point3::new(1., 0., 0.)),
        ];
        let e0 = cylinder_nurbs_curve(1., 1., 4, |t| (0., t));
        let e1 = cylinder_nurbs_curve(1., 1., 4, |t| (core::f64::consts::FRAC_PI_2 * t, 1.));
        let e2 = cylinder_nurbs_curve(1., 1., 4, |t| (core::f64::consts::FRAC_PI_2, 1. - t));
        let e3 = cylinder_nurbs_curve(1., 1., 4, |t| (core::f64::consts::FRAC_PI_2 * (1. - t), 0.));
        let moved_v0 = cyl.point(UVmm::new(VERTEX_SHIFT, 0.));
        let p1 = rect_edges[0].1;
        let p2 = rect_edges[1].1;
        let p3 = rect_edges[2].1;
        let snapped_loop = vec![vec![
            DomainEdge {
                edge: EdgeId(10),
                view: Some(Placed::borrowing(&e0, golf_spaces::Rigid::IDENTITY)),
                reversed: false,
                range: (Umm(0.), Umm(1.)),
                ends: [VertexId(0), VertexId(1)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([moved_v0, p1]),
            },
            DomainEdge {
                edge: EdgeId(11),
                view: Some(Placed::borrowing(&e1, golf_spaces::Rigid::IDENTITY)),
                reversed: false,
                range: (Umm(0.), Umm(1.)),
                ends: [VertexId(1), VertexId(2)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([p1, p2]),
            },
            DomainEdge {
                edge: EdgeId(12),
                view: Some(Placed::borrowing(&e2, golf_spaces::Rigid::IDENTITY)),
                reversed: false,
                range: (Umm(0.), Umm(1.)),
                ends: [VertexId(2), VertexId(3)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([p2, p3]),
            },
            DomainEdge {
                edge: EdgeId(13),
                view: Some(Placed::borrowing(&e3, golf_spaces::Rigid::IDENTITY)),
                reversed: false,
                range: (Umm(0.), Umm(1.)),
                ends: [VertexId(3), VertexId(0)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([p3, moved_v0]),
            },
        ]];
        let mut post_fits = Vec::new();
        let (snapped_dom, _) = face_domain_and_fits(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            true,
            &snapped_loop,
            &DomainOptions {
                tolerance: LOOSE_CLOSE_TOL,
                fit: FitOptions {
                    tolerance: FIT_TOL,
                    ..FitOptions::default()
                },
            },
            Some(&mut post_fits),
        )
        .expect("vertex-snapped cylinder patch closes");
        let (measured, _) = post_fits[0][0]
            .expect("first edge UseFit")
            .strip
            .expect("strip measured");
        let emitted_e0 = snapped_dom
            .loops()
            .iter()
            .flat_map(|l| &l.coedges)
            .find(|c| c.edge() == Some(EdgeId(10)))
            .expect("emitted coedge for edge 10");
        let (expected_err, _) = crate::geometry::precision::strip_samples(
            (Umm(0.), Umm(1.)),
            &cyl,
            Some(&emitted_e0.pcurve),
            |u| e0.point(u),
        )
        .expect("direct measurement of emitted coedge");
        assert_eq!(measured, expected_err);
        assert!(
            measured > FIT_TOL,
            "UseFit must reflect post-close snapped pcurve error, got {measured}"
        );
    }

    #[test]
    fn narrow_sliver_piece_and_unresolvable_sliver_at_large_origin() {
        const ORIGIN: f64 = 1e6;
        const SLIVER_WIDTH: f64 = 1e-8;
        const LARGE_LOOP_TOL: f64 = 1e-2;
        let cyl = Surface::Cylinder(Cylinder::new(1.).expect("cylinder"));
        let circle = Curve::Circle(Circle::full(1.).expect("circle"));
        let view = Placed::borrowing(&circle, golf_spaces::Rigid::IDENTITY);
        let t_lo = ORIGIN;
        let t_hi = ORIGIN + SLIVER_WIDTH;
        let p0 = cyl.project(&view.point(Umm(t_lo)), None).expect("p0").0;
        let p1 = cyl
            .project(&view.point(Umm(t_hi)), Some(UVmm(p0)))
            .expect("p1")
            .0;
        let fit = FitOptions {
            tolerance: FIT_TOL,
            ..FitOptions::default()
        };
        let cell = Cell {
            surface: &cyl,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: TAU,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: LARGE_LOOP_TOL,
        };
        let pre = PreUse {
            loop_idx: 0,
            use_idx: 0,
            use_: DomainEdge {
                edge: EdgeId(1),
                view: Some(view),
                reversed: false,
                range: (Umm(t_lo), Umm(t_hi)),
                ends: [VertexId(0), VertexId(1)],
                known: None,
                tolerance: 0.,
                points: None,
            },
            view: Some(view),
            fit,
            period_shift: Vector2::ZERO,
            samples: vec![(t_lo, p0), (t_hi, p1)],
            base_sampled: None,
            start: VertexId(0),
            end: VertexId(1),
            start_at: None,
        };
        let ctx = PeriodicContext {
            cell: &cell,
            surface: &cyl,
            isometry: &golf_spaces::Rigid::IDENTITY,
            view,
            pre: &pre,
        };
        let sliver =
            fit_sliver_straight(&ctx, (t_lo, t_hi), [p0, p1], &[]).expect("valid sliver succeeds");
        assert_eq!(sliver.pcurve.domain(), (Umm(t_lo), Umm(t_hi)));
        assert!(sliver.error <= FIT_TOL);
        assert!(sliver.gap <= rounding::of(1.));

        // Displacement of 0.75 * U under input uncertainty U exceeds FitEnv's 0.5 * U excess limit
        // and is rejected, proving slivers obey the exact same acceptance rules as regular fits.
        const UNCERTAINTY: f64 = 1e-4;
        let uncertain_pre = PreUse {
            fit: FitOptions {
                tolerance: FIT_TOL,
                curve_tolerance: UNCERTAINTY,
                ..FitOptions::default()
            },
            ..pre.clone()
        };
        let uncertain_ctx = PeriodicContext {
            pre: &uncertain_pre,
            ..ctx
        };
        let excess_sliver = fit_sliver_straight(
            &uncertain_ctx,
            (t_lo, t_hi),
            [p0, p1 + Vector2::new(0., 0.75 * UNCERTAINTY)],
            &[],
        );
        assert_eq!(
            excess_sliver.err(),
            Some(DomainError::Fit(FitError::Ambiguous))
        );

        // Displacement above `FIT_TOL` but far below `LARGE_LOOP_TOL` is still rejected, proving
        // loop-closing tolerance never relaxes sliver fitting.
        let displaced =
            fit_sliver_straight(&ctx, (t_lo, t_hi), [p0, p1 + Vector2::new(0., 1e-4)], &[]);
        assert_eq!(displaced.err(), Some(DomainError::Fit(FitError::Ambiguous)));

        // Real narrow sliver flowing through `slice_and_fit_interval`: an arc ending `SLIVER_WIDTH`
        // past a periodic cut at `ORIGIN = 1e6` slices cleanly into a regular piece and a valid
        // sliver piece with real measured samples.
        const ARC_LEN: f64 = 0.1;
        let arc_lo = ORIGIN - ARC_LEN;
        let arc_hi = ORIGIN + SLIVER_WIDTH;
        let arc_start_uv = cyl
            .project(&view.point(Umm(arc_lo)), None)
            .expect("arc start projection")
            .0;
        let arc_cut_uv = cyl
            .project(&view.point(Umm(ORIGIN)), Some(UVmm(arc_start_uv)))
            .expect("arc cut projection")
            .0;
        let arc_end_uv = cyl
            .project(&view.point(Umm(arc_hi)), Some(UVmm(arc_cut_uv)))
            .expect("arc end projection")
            .0;
        let sliver_cell = Cell {
            surface: &cyl,
            axes: [
                ParameterLimits::Periodic {
                    start: arc_cut_uv.x,
                    period: TAU,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: DOMAIN_TOL,
        };
        let arc_sampled = sample_range_unwrapped(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            view,
            (Umm(arc_lo), Umm(arc_hi)),
            &fit,
        )
        .expect("arc sampled for real sliver");
        let arc_pre = PreUse {
            use_: DomainEdge {
                range: (Umm(arc_lo), Umm(arc_hi)),
                ..pre.use_
            },
            samples: arc_sampled
                .samples
                .iter()
                .map(|s| (s.t.0, s.uv.0))
                .collect(),
            base_sampled: Some(arc_sampled),
            ..pre.clone()
        };
        let (sliced_pieces, sliced_occ) =
            split_and_fit_unknown(&sliver_cell, &cyl, &golf_spaces::Rigid::IDENTITY, &arc_pre)
                .expect("real narrow sliver through slice_and_fit_interval succeeds");
        assert_eq!(sliced_pieces.len(), 2);
        assert_eq!(sliced_pieces[1].to, arc_hi);
        assert!(sliced_occ.converged && sliced_occ.error <= FIT_TOL);
        assert!(arc_end_uv.x > arc_cut_uv.x);

        // Mixed piece outcomes fed into `OccurrenceReport::from_pieces`: one loosened piece and
        // one unconverged piece record both `missed == 1` and `loosened == true` with finite error.
        let loosened_piece = Fitted {
            pcurve: sliver.pcurve.clone(),
            error: 5e-6,
            gap: 1e-6,
            converged: true,
            target_met: false,
            method: None,
        };
        let missed_piece = Fitted {
            pcurve: sliver.pcurve,
            error: 2e-5,
            gap: 2e-6,
            converged: false,
            target_met: false,
            method: None,
        };
        let mut rep = DomainReport::default();
        OccurrenceReport::from_pieces(&[&loosened_piece, &missed_piece], [], FIT_TOL)
            .apply(&mut rep);
        assert_eq!(rep.missed, 1);
        assert!(rep.loosened);
        assert_eq!(rep.error, 2e-5);
        assert_eq!(rep.gap, 2e-6);
    }

    #[test]
    fn exact_containment_certifies_sinusoid_cuts_and_catches_overshoots_and_poles() {
        const RADIUS: f64 = 1.;
        let cyl = Surface::Cylinder(Cylinder::new(RADIUS).expect("cylinder"));
        let cell = Cell {
            surface: &cyl,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: TAU,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: DOMAIN_TOL,
        };
        let fit = FitOptions {
            tolerance: FIT_TOL,
            ..FitOptions::default()
        };

        // 1. Multi-turn (1.5 turns) tilted ellipse on a cylinder bypasses `fast_eligible` and cuts
        // into `Curve::Sinusoid` pieces meeting the periodic cut wall; exact sinusoid certification
        // must accept them instead of failing with `Ambiguous`.
        const TILT: f64 = 0.5;
        let (st, ct) = real::sin_cos(TILT);
        let rx = RADIUS / ct;
        let ry = RADIUS;
        let (tilt_ellipse, tilt_iso) = crate::geometry::Ellipse::from_centre(
            &Point3::ZERO,
            &Vector3::new(ct, 0., st),
            &Vector3::new(0., 1., 0.),
            (rx, ry),
            0.,
            1.5 * TAU * 0.5 * (rx + ry),
        )
        .expect("tilted ellipse");
        let tilt_span = tilt_ellipse.span();
        let tilt_curve = Curve::Ellipse(tilt_ellipse);
        let tilt_view = Placed::borrowing(&tilt_curve, rigid3(tilt_iso));
        let tilt_sampled = sample_range_unwrapped(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            tilt_view,
            (Umm(0.), Umm(tilt_span)),
            &fit,
        )
        .expect("multi-turn tilted ellipse samples");
        let tilt_pre = PreUse {
            loop_idx: 0,
            use_idx: 0,
            use_: DomainEdge {
                edge: EdgeId(1),
                view: Some(tilt_view),
                reversed: false,
                range: (Umm(0.), Umm(tilt_span)),
                ends: [VertexId(0), VertexId(1)],
                known: None,
                tolerance: FIT_TOL,
                points: None,
            },
            view: Some(tilt_view),
            fit,
            period_shift: Vector2::ZERO,
            samples: tilt_sampled
                .samples
                .iter()
                .map(|s| (s.t.0, s.uv.0))
                .collect(),
            base_sampled: Some(tilt_sampled),
            start: VertexId(0),
            end: VertexId(1),
            start_at: None,
        };
        let (sin_pieces, _) =
            split_and_fit_unknown(&cell, &cyl, &golf_spaces::Rigid::IDENTITY, &tilt_pre)
                .expect("multi-turn sinusoid cut pieces certify cleanly");
        assert_eq!(sin_pieces.len(), 2);
        assert!(
            sin_pieces
                .iter()
                .any(|p| matches!(p.pcurve.curve(), Curve::Sinusoid(_))),
            "expected at least one Curve::Sinusoid cut piece"
        );
        for p in &sin_pieces {
            assert!(find_cell_escape(&cell, &p.pcurve, p.from, p.to).is_none());
        }

        // 1b. Cut single-turn tilted ellipse (`turns == 1.0`, fast-path eligible) through public
        // `face_domain`: because `Sinusoid` cannot be trimmed by `Pcurve::piece`, the fast path
        // falls through to per-piece fitting so every cut coedge's `pcurve.domain()` matches its
        // coedge range identically.
        let (single_tilt, single_iso) = crate::geometry::Ellipse::from_centre(
            &Point3::ZERO,
            &Vector3::new(ct, 0., st),
            &Vector3::new(0., 1., 0.),
            (rx, ry),
            0.,
            TAU * 0.5 * (rx + ry),
        )
        .expect("single-turn tilted ellipse");
        let single_span = single_tilt.span();
        let single_curve = Curve::Ellipse(single_tilt);
        let top_circle = Curve::Circle(Circle::full(RADIUS).expect("top circle"));
        let top_iso = rigid3(Isometry3::translation(0., 0., 2.));
        let (single_dom, _) = face_domain(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            true,
            &[
                vec![DomainEdge {
                    edge: EdgeId(10),
                    view: Some(Placed::borrowing(&single_curve, rigid3(single_iso))),
                    reversed: false,
                    range: (Umm(0.), Umm(single_span)),
                    ends: [VertexId(0), VertexId(0)],
                    known: None,
                    tolerance: FIT_TOL,
                    points: Some([Point3::new(RADIUS, 0., 0.), Point3::new(RADIUS, 0., 0.)]),
                }],
                vec![DomainEdge {
                    edge: EdgeId(11),
                    view: Some(Placed::borrowing(&top_circle, top_iso)),
                    reversed: true,
                    range: (Umm(0.), Umm(top_circle.span())),
                    ends: [VertexId(1), VertexId(1)],
                    known: None,
                    tolerance: FIT_TOL,
                    points: Some([Point3::new(RADIUS, 0., 2.), Point3::new(RADIUS, 0., 2.)]),
                }],
            ],
            &default_domain_options(),
        )
        .expect("single-turn tilted ellipse band builds domain");
        let tilt_coedges = single_dom
            .loops()
            .iter()
            .flat_map(|l| &l.coedges)
            .filter(|c| c.edge() == Some(EdgeId(10)))
            .collect_vec();
        assert_eq!(tilt_coedges.len(), 2);
        for c in &tilt_coedges {
            let CoedgeKind::Edge {
                range: Some((lo, hi)),
                ..
            } = c.kind
            else {
                panic!("expected split range on single-turn tilted ellipse coedge");
            };
            assert_eq!(c.pcurve.domain(), (lo, hi));
        }

        // 2. Sinusoid touching `u = 0` strictly from inside certifies (`None`), while a sinusoid
        // with a between-probe overshoot peak strictly below `u = 0` is caught as `Point`.
        let inside_sin = Pcurve::new(
            Curve::Sinusoid(
                crate::geometry::Sinusoid::new(
                    Vector2::new(0., 1.),
                    Vector2::new(-1., 0.),
                    Vector2::ZERO,
                    TAU,
                    1.,
                )
                .expect("inside sin"),
            ),
            rigid2(Isometry2::translation(1., 0.)),
        );
        assert_eq!(find_cell_escape(&cell, &inside_sin, 0., 1.), None);

        const DIP_T: f64 = 0.5037;
        const DIP_DEPTH: f64 = 1e-4;
        let (dip_s, dip_c) = real::sin_cos(TAU * DIP_T);
        let dip_sin = Pcurve::new(
            Curve::Sinusoid(
                crate::geometry::Sinusoid::new(
                    Vector2::new(0., 1.),
                    Vector2::new(-dip_c, 0.),
                    Vector2::new(-dip_s, 0.),
                    TAU,
                    1.,
                )
                .expect("dip sin"),
            ),
            rigid2(Isometry2::translation(1. - DIP_DEPTH, 0.)),
        );
        // Every uniform `POST_FIT_CHECKS` probe stays strictly inside the cell; exact closed-form
        // extrema must catch the between-probe dip at `DIP_T`.
        assert!(
            (1..POST_FIT_CHECKS - 1)
                .map(|k| k as f64 / (POST_FIT_CHECKS - 1) as f64)
                .all(|t| cell_overshoot(&cell, dip_sin.point(Umm(t)).0) == 0.)
        );
        let Some(CellEscape::Point(found_dip)) = find_cell_escape(&cell, &dip_sin, 0., 1.) else {
            panic!("expected exact between-probe sinusoid dip to be caught");
        };
        assert!((found_dip - DIP_T).abs() <= rounding::of(1.));

        // 3. Mapped(Line, Turning): pole-free inside cell certifies, piece-end jump past wall is
        // rejected, and an interior denominator pole (`c * T + 1 == 0`) returns `Uncertified`.
        let line_shape = Curve::Line(Line::new(2.).expect("line"));
        let valid_turning = crate::geometry::Turning::new(
            0.,
            vec![0., 1.],
            vec![crate::geometry::Piece {
                offset: 0.,
                a: 1.,
                b: 0.5,
                c: 0.,
            }],
        )
        .expect("valid turning");
        let valid_mapped = Pcurve::new(
            Curve::Mapped(
                crate::geometry::Mapped::turning(line_shape.clone(), valid_turning)
                    .expect("mapped"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert_eq!(find_cell_escape(&cell, &valid_mapped, 0., 1.), None);

        // Piece 0 ends at u = -0.1 on the left of break 0.5 while piece 1 starts at u = 1.0 on the
        // right; evaluating only `map.at(break)` would miss the left-hand escape.
        let jump_turning = crate::geometry::Turning::new(
            0.,
            vec![0., 0.5, 1.],
            vec![
                crate::geometry::Piece {
                    offset: 0.,
                    a: -2.2,
                    b: 1.0,
                    c: 0.,
                },
                crate::geometry::Piece {
                    offset: 0.5,
                    a: 1.,
                    b: 1.0,
                    c: 0.,
                },
            ],
        )
        .expect("jump turning");
        let jump_mapped = Pcurve::new(
            Curve::Mapped(
                crate::geometry::Mapped::turning(line_shape.clone(), jump_turning)
                    .expect("jump mapped"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(find_cell_escape(&cell, &jump_mapped, 0., 1.).is_some());

        // Denominator `c * u + 1 = -2 * u + 1` vanishes at `u = 0.5` inside `(0, 1)`.
        let pole_turning = crate::geometry::Turning::new(
            0.,
            vec![0., 1.],
            vec![crate::geometry::Piece {
                offset: 0.,
                a: 0.,
                b: 0.5,
                c: -2.,
            }],
        )
        .expect("pole turning");
        let pole_mapped = Pcurve::new(
            Curve::Mapped(
                crate::geometry::Mapped::turning(line_shape, pole_turning).expect("pole mapped"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(matches!(
            certify_in_cell(&cell, &pole_mapped, 0., 1.),
            Some(CellEscape::Uncertified(_))
        ));
    }

    #[test]
    fn seams_mixed_known_unknown_and_non_periodic_closing() {
        const RADIUS: f64 = 1.;
        let cyl = Surface::Cylinder(Cylinder::new(RADIUS).expect("cylinder"));
        let bottom = Curve::Circle(Circle::full(RADIUS).expect("bottom"));
        let top = Curve::Circle(Circle::full(RADIUS).expect("top"));
        let (seam_line, seam_iso) =
            Line::between(&Point3::new(RADIUS, 0., 0.), &Point3::new(RADIUS, 0., 2.))
                .expect("seam");
        let seam_curve = Curve::Line(seam_line);
        let seam_known = Pcurve::new(
            Curve::Line(Line::new(2.).expect("known seam")),
            rigid2(Isometry2::new(Vector2::ZERO, core::f64::consts::FRAC_PI_2)),
        );

        let p0 = Point3::new(RADIUS, 0., 0.);
        let p1 = Point3::new(RADIUS, 0., 2.);
        let seam_loop = |first_seam_known: Option<&'static ()>| -> Vec<Vec<DomainEdge<'_>>> {
            vec![vec![
                DomainEdge {
                    edge: EdgeId(1),
                    view: Some(Placed::borrowing(&bottom, golf_spaces::Rigid::IDENTITY)),
                    reversed: false,
                    range: (Umm(0.), Umm(TAU * RADIUS)),
                    ends: [VertexId(0), VertexId(0)],
                    known: None,
                    tolerance: FIT_TOL,
                    points: Some([p0, p0]),
                },
                DomainEdge {
                    edge: EdgeId(2),
                    view: Some(Placed::borrowing(&seam_curve, rigid3(seam_iso))),
                    reversed: false,
                    range: (Umm(0.), Umm(2.)),
                    ends: [VertexId(0), VertexId(1)],
                    known: first_seam_known.map(|()| &seam_known),
                    tolerance: FIT_TOL,
                    points: Some([p0, p1]),
                },
                DomainEdge {
                    edge: EdgeId(3),
                    view: Some(Placed::borrowing(
                        &top,
                        rigid3(Isometry3::translation(0., 0., 2.)),
                    )),
                    reversed: true,
                    range: (Umm(0.), Umm(TAU * RADIUS)),
                    ends: [VertexId(1), VertexId(1)],
                    known: None,
                    tolerance: FIT_TOL,
                    points: Some([p1, p1]),
                },
                DomainEdge {
                    edge: EdgeId(2),
                    view: Some(Placed::borrowing(&seam_curve, rigid3(seam_iso))),
                    reversed: true,
                    range: (Umm(0.), Umm(2.)),
                    ends: [VertexId(0), VertexId(1)],
                    known: None,
                    tolerance: FIT_TOL,
                    points: Some([p0, p1]),
                },
            ]]
        };

        // Both-unknown seam: seam detected and removed, both uses populated in fits_out.
        let mut fits_both = Vec::new();
        let (dom_both, rep_both) = face_domain_and_fits(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            true,
            &seam_loop(None),
            &default_domain_options(),
            Some(&mut fits_both),
        )
        .expect("both-unknown seam");
        assert_eq!(rep_both.seams, vec![EdgeId(2)]);
        assert_eq!(rep_both.fitted, 4);
        assert_eq!(fits_both[0].iter().filter(|f| f.is_some()).count(), 4);
        assert!(dom_both.wraps(0));

        // Mixed known + unknown seam: still detected as seam; known gets None in fits_out.
        let mut fits_mixed = Vec::new();
        let (_, rep_mixed) = face_domain_and_fits(
            &cyl,
            &golf_spaces::Rigid::IDENTITY,
            true,
            &seam_loop(Some(&())),
            &default_domain_options(),
            Some(&mut fits_mixed),
        )
        .expect("mixed known+unknown seam");
        assert_eq!(rep_mixed.seams, vec![EdgeId(2)]);
        assert_eq!(rep_mixed.fitted, 3);
        assert!(fits_mixed[0][1].is_none());
        assert!(fits_mixed[0][3].is_some());

        // Zero-turn pole slit seam on a sphere + open-axis singularities + all-seams-removed.
        let sphere = Surface::Sphere(Sphere::new(1.).expect("sphere"));
        let meridian =
            Curve::Circle(Circle::new(1., core::f64::consts::PI).expect("half meridian"));
        let meridian_iso = rigid3(Isometry3::from_rotation(
            golf_spaces::Rotation3::from_rotation_y(core::f64::consts::FRAC_PI_2),
        ));
        let pole_s = Point3::new(0., 0., -1.);
        let pole_n = Point3::new(0., 0., 1.);
        let all_seam_loop = vec![vec![
            DomainEdge {
                edge: EdgeId(7),
                view: Some(Placed::borrowing(&meridian, meridian_iso)),
                reversed: false,
                range: (Umm(0.), Umm(core::f64::consts::PI)),
                ends: [VertexId(0), VertexId(1)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([pole_s, pole_n]),
            },
            DomainEdge {
                edge: EdgeId(7),
                view: Some(Placed::borrowing(&meridian, meridian_iso)),
                reversed: true,
                range: (Umm(0.), Umm(core::f64::consts::PI)),
                ends: [VertexId(0), VertexId(1)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([pole_s, pole_n]),
            },
        ]];
        let (sphere_dom, sphere_rep) = face_domain(
            &sphere,
            &golf_spaces::Rigid::IDENTITY,
            true,
            &all_seam_loop,
            &default_domain_options(),
        )
        .expect("all-seams-removed sphere builds perimeter domain");
        assert_eq!(sphere_rep.seams, vec![EdgeId(7)]);
        assert_eq!(sphere_dom.loops().len(), 1);
        assert!(
            sphere_dom
                .limits()
                .any(|l| matches!(l, Limit::Singularity { axis: 1, .. }))
        );

        // Inner-only loop on a torus builds outer perimeter + inner loop cleanly; LooseInner on
        // a plane still reports the original input loop index.
        let torus = Surface::Torus(Torus::new(3., 1.).expect("torus"));
        let inner_hole = Curve::Circle(Circle::new(0.2, -TAU * 0.2).expect("cw hole"));
        let hole_pcurve = Pcurve::new(
            Curve::Circle(Circle::new(0.2, -TAU * 0.2).expect("cw uv hole")),
            rigid2(Isometry2::translation(1., 0.)),
        );
        let hole_loop = vec![vec![DomainEdge {
            edge: EdgeId(9),
            view: Some(Placed::borrowing(
                &inner_hole,
                rigid3(Isometry3::translation(4., 0., 0.)),
            )),
            reversed: false,
            range: (Umm(0.), Umm(inner_hole.span())),
            ends: [VertexId(0), VertexId(0)],
            known: Some(&hole_pcurve),
            tolerance: FIT_TOL,
            points: None,
        }]];
        let (torus_dom, _) = face_domain(
            &torus,
            &golf_spaces::Rigid::IDENTITY,
            true,
            &hole_loop,
            &default_domain_options(),
        )
        .expect("inner-only torus adds perimeter");
        assert_eq!(torus_dom.loops().len(), 2);

        // Empty loop + LooseInner on plane.
        let plane = Surface::Plane(crate::geometry::Plane);
        let sq = |ox: f64, ccw: bool| {
            let pts = if ccw {
                [
                    Point3::new(ox, 0., 0.),
                    Point3::new(ox + 1., 0., 0.),
                    Point3::new(ox + 1., 1., 0.),
                    Point3::new(ox, 1., 0.),
                ]
            } else {
                [
                    Point3::new(ox, 0., 0.),
                    Point3::new(ox, 1., 0.),
                    Point3::new(ox + 1., 1., 0.),
                    Point3::new(ox + 1., 0., 0.),
                ]
            };
            (0..4)
                .map(|i| {
                    let (line, iso) = Line::between(&pts[i], &pts[(i + 1) % 4]).expect("side");
                    (Curve::Line(line), iso, pts[i], pts[(i + 1) % 4])
                })
                .collect_vec()
        };
        let outer_sq = sq(0., true);
        let loose_sq = sq(5., false);
        fn mk_loop(
            sides: &[(Curve<Vector3>, Isometry3, Point3, Point3)],
            base: u64,
        ) -> Vec<DomainEdge<'_>> {
            sides
                .iter()
                .enumerate()
                .map(|(i, (c, iso, a, b))| DomainEdge {
                    edge: EdgeId(base + i as u64),
                    view: Some(Placed::borrowing(c, rigid3(*iso))),
                    reversed: false,
                    range: (Umm(0.), Umm(c.span())),
                    ends: [
                        VertexId(base + i as u64),
                        VertexId(base + ((i + 1) % 4) as u64),
                    ],
                    known: None,
                    tolerance: FIT_TOL,
                    points: Some([*a, *b]),
                })
                .collect_vec()
        }
        let loose_err = face_domain(
            &plane,
            &golf_spaces::Rigid::IDENTITY,
            true,
            &[mk_loop(&outer_sq, 0), vec![], mk_loop(&loose_sq, 10)],
            &default_domain_options(),
        );
        assert_eq!(loose_err.err(), Some(DomainError::LooseInner(2)));
    }

    #[test]
    fn find_cell_escape_fast_path_deepest_nurbs_witness_and_estimated_fallback() {
        let cyl = Surface::Cylinder(Cylinder::new(1.).expect("cylinder"));
        let cell = Cell {
            surface: &cyl,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: 2.,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: 1e-6,
        };

        // (a) Certified line and NURBS inside periodic cell return None immediately.
        let inner_line = Pcurve::new(
            Curve::Line(Line::new(1.).expect("line")),
            rigid2(Isometry2::translation(0.5, 0.)),
        );
        assert_eq!(find_cell_escape(&cell, &inner_line, 0., 1.), None);

        let inner_nurbs = Pcurve::new(
            Curve::Nurbs(
                crate::geometry::NurbsCurve::new(
                    crate::nurbs::NurbsCurve::bezier(vec![
                        Point2::new(0.2, 0.),
                        Point2::new(1.0, 1.),
                        Point2::new(1.8, 0.),
                    ])
                    .expect("bezier"),
                )
                .expect("nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert_eq!(find_cell_escape(&cell, &inner_nurbs, 0., 1.), None);

        // (b) Escaping unverified NURBS finds the deepest witness (past x = 2.0 at t = 0.5).
        let escaping_nurbs = Pcurve::new(
            Curve::Nurbs(
                crate::geometry::NurbsCurve::new(
                    crate::nurbs::NurbsCurve::bezier(vec![
                        Point2::new(1.8, 0.),
                        Point2::new(2.6, 0.5),
                        Point2::new(1.8, 1.),
                    ])
                    .expect("bezier"),
                )
                .expect("nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let Some(CellEscape::Point(t_esc)) = find_cell_escape(&cell, &escaping_nurbs, 0., 1.)
        else {
            panic!("expected CellEscape::Point for escaping NURBS");
        };
        const ESCAPE_ROUNDING: f64 = 1e-12;
        assert!(
            (t_esc - 0.5).abs() <= ESCAPE_ROUNDING,
            "expected deepest escape at 0.5, got {t_esc}"
        );
        assert!(cell_overshoot(&cell, escaping_nurbs.point(Umm(t_esc)).0) > 0.);

        // (c) NURBS-map Coordinates pcurve whose hull escapes and whose actual curve escapes
        // wider than 1/64 of the range still returns CellEscape::Point rather than accepting.
        let knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 0., 0.25, 0.5, 0.75, 1., 1., 1.], 2, false)
                .expect("knots");
        let mx = crate::geometry::Map::nurbs(
            crate::nurbs::NurbsCurve::new(
                knots.clone(),
                vec![
                    golf_spaces::Vector1::new(1.9),
                    golf_spaces::Vector1::new(1.9),
                    golf_spaces::Vector1::new(2.3),
                    golf_spaces::Vector1::new(1.9),
                    golf_spaces::Vector1::new(1.9),
                    golf_spaces::Vector1::new(1.9),
                ],
                None,
            )
            .expect("x map"),
        )
        .expect("map x");
        let my = crate::geometry::Map::nurbs(
            crate::nurbs::NurbsCurve::new(
                knots,
                vec![
                    golf_spaces::Vector1::new(0.),
                    golf_spaces::Vector1::new(0.2),
                    golf_spaces::Vector1::new(0.4),
                    golf_spaces::Vector1::new(0.6),
                    golf_spaces::Vector1::new(0.8),
                    golf_spaces::Vector1::new(1.0),
                ],
                None,
            )
            .expect("y map"),
        )
        .expect("map y");
        let coord_pcurve = Pcurve::new(
            Curve::Coordinates(crate::geometry::Coordinates::new(vec![mx, my]).expect("coords")),
            golf_spaces::Rigid::IDENTITY,
        );
        let Some(CellEscape::Point(t_coord)) = find_cell_escape(&cell, &coord_pcurve, 0., 1.)
        else {
            panic!("expected CellEscape::Point for escaping Coordinates pcurve");
        };
        assert!(cell_overshoot(&cell, coord_pcurve.point(Umm(t_coord)).0) > 0.);
    }

    #[test]
    fn slice_and_fit_interval_reslices_full_interval_on_near_wall_escape() {
        // A small circle on a unit sphere whose arc starts and ends at positive longitude `u > 0`
        // while dipping across the periodic seam `u = 0` down to `u < 0` in the middle. When the
        // initial coarse samples all sit at `u > 0`, iteration 0 fits one piece, `find_cell_escape`
        // detects the real 3D escape, and `escape_retry` re-slices the full interval cleanly into
        // three certified pieces with no degenerate slivers.
        let sphere = Surface::Sphere(crate::geometry::Sphere::new(1.).expect("unit sphere"));
        let center_angle = 0.2_f64;
        let half_angle = 0.5_f64;
        let r = real::sin(half_angle);
        let d = real::cos(half_angle);
        // Circle in the local XY plane at `z = d`, rotated so its axis points along
        // `(cos(center_angle), sin(center_angle), 0)` in sphere coordinates.
        let axis_rot = Isometry3::rotation(Vector3::Z * center_angle)
            * Isometry3::rotation(Vector3::Y * core::f64::consts::FRAC_PI_2);
        let edge_iso = rigid3(axis_rot * Isometry3::translation(0., 0., d));
        let circle = Curve::Circle(Circle::full(r).expect("small circle"));
        let view = Placed::borrowing(&circle, edge_iso);
        // On this circle, `theta = 0.2 * PI` has `u > 0`, `theta = 0.5 * PI` reaches `u = +0.7`,
        // `theta = 1.1 * PI` is still at `u > 0`, `theta = 1.5 * PI` dips across `u = 0` to
        // `u = -0.3`, and `theta = 2.0 * PI` returns to `u = +0.2`.
        let t_start = 0.2 * PI * r;
        let t_end = 2. * PI * r;
        let range = (Umm(t_start), Umm(t_end));
        let fit = FitOptions {
            tolerance: FIT_TOL,
            ..FitOptions::default()
        };
        let cell = Cell {
            surface: &sphere,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: TAU,
                },
                ParameterLimits::Open {
                    low: Some(-core::f64::consts::FRAC_PI_2),
                    high: Some(core::f64::consts::FRAC_PI_2),
                },
            ],
            anticlockwise: true,
            tolerance: DOMAIN_TOL,
        };
        let pre = PreUse {
            loop_idx: 0,
            use_idx: 0,
            use_: DomainEdge {
                edge: EdgeId(1),
                view: Some(view),
                reversed: false,
                range,
                ends: [VertexId(0), VertexId(1)],
                known: None,
                tolerance: FIT_TOL,
                points: Some([view.point(Umm(t_start)), view.point(Umm(t_end))]),
            },
            view: Some(view),
            fit,
            period_shift: Vector2::ZERO,
            samples: Vec::new(),
            base_sampled: None,
            start: VertexId(0),
            end: VertexId(1),
            start_at: Some(view.point(Umm(t_start))),
        };
        let ctx = PeriodicContext {
            cell: &cell,
            surface: &sphere,
            isometry: &golf_spaces::Rigid::IDENTITY,
            view,
            pre: &pre,
        };
        // Coarse samples all staying inside `u > 0` so iteration 0 finds zero initial crossings
        // and must trigger the `escape_retry` full-interval re-slice.
        let sample_at = |t: f64| {
            let p = view.point(Umm(t));
            let uv = sphere.project(&p, None).expect("sphere project");
            let mut u = uv.0.x;
            if u < 0. {
                u += TAU;
            }
            Sample {
                t: Umm(t),
                uv: UVmm::new(u, uv.0.y),
                foot: p,
                gap: 0.,
            }
        };
        let directed = [t_start, 0.5 * PI * r, 1.0 * PI * r, t_end]
            .into_iter()
            .map(sample_at)
            .collect_vec();
        assert!(
            directed.iter().all(|s| s.uv.0.x > 0. && s.uv.0.x < PI),
            "coarse samples must stay inside (0, PI) to force escape_retry"
        );
        let bounds = PieceBounds {
            from: t_start,
            to: t_end,
            enters: None,
            leaves: None,
            start_uv: None,
            end_uv: None,
            start_vertex: Some(VertexId(0)),
            end_vertex: Some(VertexId(1)),
            top_level: true,
        };
        let pieces =
            slice_and_fit_interval(&ctx, bounds, &directed).expect("full-interval re-slice");
        assert_eq!(
            pieces.len(),
            3,
            "expected clean 3-piece split across seam excursion"
        );
        for piece in &pieces {
            let width = (piece.cut_piece.to - piece.cut_piece.from).abs();
            assert!(
                width > 1e-2,
                "unexpected degenerate sliver piece of width {width}"
            );
            assert_eq!(
                find_cell_escape(
                    &cell,
                    &piece.cut_piece.pcurve,
                    piece.cut_piece.from,
                    piece.cut_piece.to,
                ),
                None,
                "every piece must be certified inside the periodic cell"
            );
        }
    }
}
