/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;

use golf_core::geometry::ChordLeaf;
use golf_core::geometry::Curve;
use golf_core::geometry::Flat;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::Loft;
use golf_core::geometry::LoftSection;
use golf_core::geometry::LoftSpline;
use golf_core::geometry::Mapped;
use golf_core::geometry::Pcurve;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Ranged;
use golf_core::geometry::meet::placed;
use golf_spaces::Error;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector1;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use nalgebra::DMatrix;

use crate::InvalidInput;
use crate::SurfacingError;
use crate::UnsupportedInput;

/// Gauss–Legendre steps along a curve when measuring its length.
const LENGTH_STEPS: usize = 32;
/// Samples along a section for its normal.
const SECTION_SAMPLES: usize = 64;
/// How many times the tolerance, along its curve, a section's start may be from one of its curves'
/// ends and be taken at that end.
const SNAP: f64 = 10.;
/// How far from across the way between two sections, as the cosine, a section's turning must be to
/// say which way it runs.
const ACROSS: f64 = 1e-6;
/// Shares of a section's length at which two sections' points are compared to choose a start.
const MATCH_SAMPLES: usize = 32;
/// How much smaller, relative, another start's sum of squared distances must be to be taken over
/// the point nearest the section before's start.
const CLEARLY: f64 = 1e-9;
/// Steps across a loft face, each way, used to propose a fallback plane and to estimate error only
/// for curve kinds without a proven plane bound (`Mapped`, `Coordinates`).
const SIMPLER_STEPS: usize = 16;
/// Maximum adaptive leaf halvings when proving a NURBS section stays within `tolerance` of a plane.
const MAX_PLANE_HALVINGS: usize = 16;
/// Parameter shares along each section sampled to propose a candidate plane.
const PLANE_PROPOSAL_SHARES: [f64; 7] = [0., 0.25, 1. / 3., 0.5, 2. / 3., 0.75, 1.];

/// Result of checking whether a loft section stays within `tolerance` of a candidate plane.
#[derive(Debug)]
enum PlaneCheck {
    /// Proven upper bound `<= tolerance`.
    Within(f64),
    /// Proven witness `> tolerance`, or an unresolved/unproven curve of a supported kind.
    Outside,
    /// Curve kind without a proven plane bound (`Mapped`, `Coordinates`).
    Unsupported,
}

/// A piece of a section after [`compatible`]: part of curve `source` of the section as given.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// The index of the curve of the section as given that this piece is part of.
    pub source: usize,
    /// The piece.
    pub section: LoftSection,
}

/// How [`compatible`] matches the points of each section with the next one's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoftMatching {
    /// At equal shares of each section's length.
    #[default]
    Length,
    /// Curve to curve: each curve with the one in the same place round the next section, which
    /// must have as many.
    Curves,
}

fn point(c: &LoftSection, t: f64) -> Point3 {
    c.isometry * c.curve.point(Umm(t))
}

/// How a loft through more than two sections runs between them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoftPath {
    /// Each point of a side follows the spline through the sections.
    #[default]
    Smooth,
    /// Ruled between each section and the next, with edges at the sections between.
    Ruled,
}

/// Gauss–Legendre points along the curve, two in each of [`LENGTH_STEPS`] steps: each parameter
/// with its weight, the length of curve it stands for.
fn gauss(c: &LoftSection) -> impl Iterator<Item = (f64, f64)> + '_ {
    let (a, b) = c.range;
    let step = (b - a) / LENGTH_STEPS as f64;
    let g = 0.5 / 3f64.sqrt();
    (0..LENGTH_STEPS)
        .flat_map(move |k| [0.5 - g, 0.5 + g].map(|x| a + step * (k as f64 + x)))
        .map(move |t| (t, c.curve.tangent(Umm(t)).length() * step.abs() / 2.))
}

/// The curve's length: in closed form for lines and arcs, whose `u` is length.
fn length(c: &LoftSection) -> f64 {
    match &c.curve {
        Curve::Line(_) | Curve::Circle(_) => (c.range.1 - c.range.0).abs(),
        _ => gauss(c).map(|(_, w)| w).sum(),
    }
}

/// The curve's length, and the integral of its points over its length: in closed form for lines
/// and arcs.
fn moment(c: &LoftSection) -> (f64, Vector3) {
    let (a, b) = c.range;
    match &c.curve {
        Curve::Line(_) => {
            let l = (b - a).abs();
            (l, (point(c, a) + point(c, b)) * (l / 2.))
        }
        Curve::Circle(circle) => {
            // An arc of angle `α` has its centre of length `r sin(α/2) / (α/2)` from the circle's
            // centre, towards its middle.
            let (l, r) = ((b - a).abs(), circle.radius());
            let middle = circle.point::<Vector3>(Umm((a + b) / 2.)) / r;
            let local = middle * (2. * r * r * real::sin(l / (2. * r)));
            (
                l,
                c.isometry.rotation() * local + c.isometry.translation() * l,
            )
        }
        _ => gauss(c).fold((0., Vector3::ZERO), |(l, m), (t, w)| {
            (l + w, m + point(c, t) * w)
        }),
    }
}

/// Points spread along the closed run of curves.
fn samples<'a>(section: impl ExactSizeIterator<Item = &'a LoftSection>) -> Vec<Point3> {
    let per = SECTION_SAMPLES.div_ceil(section.len()).max(2);
    section
        .flat_map(|c| {
            let (a, b) = c.range;
            (0..per).map(move |k| point(c, a + (b - a) * k as f64 / per as f64))
        })
        .collect()
}

/// Whether every curve of the run is proven within `tolerance` of the plane across `turning`
/// through the middle of points spread along the run. A curve of a kind [`off_plane`] has no bound
/// for is not.
fn in_plane<'a>(
    section: impl ExactSizeIterator<Item = &'a LoftSection> + Clone,
    turning: Vector3,
    tolerance: f64,
) -> bool {
    let Some(normal) = turning.try_normalize() else {
        return false;
    };
    let points = samples(section.clone());
    let middle = points.iter().sum::<Vector3>() / points.len() as f64;
    section.into_iter().all(|c| {
        matches!(
            off_plane(c, middle, normal, tolerance),
            PlaneCheck::Within(_)
        )
    })
}

/// The direction the closed run of curves turns about, by Newell's method on points spread along
/// it: as long as the area it bounds, seen along that direction.
pub fn turning<'a>(section: impl ExactSizeIterator<Item = &'a LoftSection>) -> Vector3 {
    golf_core::geometry::winding::polygon_area(&samples(section))
}

/// The `i`th of the shares at which two sections' points are compared.
fn match_share(i: usize) -> f64 {
    (i as f64 + 0.5) / MATCH_SAMPLES as f64
}

/// A section's curves in the order it is run, each with its index in the section as given.
struct Run {
    curves: Vec<(usize, LoftSection)>,
    /// Where each curve starts as a share of the run's length, and last 1.
    at: Vec<f64>,
    length: f64,
}

impl Run {
    fn new(curves: Vec<(usize, LoftSection)>) -> Self {
        let lengths = curves.iter().map(|(_, c)| length(c)).collect::<Vec<_>>();
        let total = lengths.iter().sum::<f64>();
        let at = std::iter::once(0.)
            .chain(lengths.iter().scan(0., |at, l| {
                *at += l / total;
                Some(*at)
            }))
            .collect();
        Self {
            curves,
            at,
            length: total,
        }
    }

    /// The point at `share` of the run's length, the run started at curve `k`.
    fn at_share(&self, k: usize, share: f64) -> Point3 {
        let s = self.at[k] + share;
        let s = if s >= 1. { s - 1. } else { s };
        let j = self.at[1..self.curves.len()].partition_point(|&end| end < s);
        let (lo, hi) = (self.at[j], self.at[j + 1]);
        let f = match hi > lo {
            true => ((s - lo) / (hi - lo)).clamp(0., 1.),
            false => 0.,
        };
        let (_, c) = &self.curves[j];
        let (a, b) = c.range;
        point(c, a + (b - a) * f)
    }

    /// The run started where its points, at each share of its length, are nearest `targets` by the
    /// sum of their squared distances: at its first curve unless another is clearly better.
    fn best_start(mut self, targets: &[Point3]) -> Self {
        let apart = |k: usize| {
            targets
                .iter()
                .enumerate()
                .map(|(i, p)| (self.at_share(k, match_share(i)) - p).length_squared())
                .sum::<f64>()
        };
        let (_, k) = (1..self.curves.len()).fold((apart(0), 0), |best, k| {
            let d = apart(k);
            match d < best.0 * (1. - CLEARLY) {
                true => (d, k),
                false => best,
            }
        });
        match k {
            0 => self,
            _ => {
                self.curves.rotate_left(k);
                Self::new(self.curves)
            }
        }
    }

    /// The run started at the curve from which its curves' starts, in order, are nearest the starts
    /// of `before`'s curves by the sum of their squared distances.
    fn curves_started_like(mut self, before: &Run) -> Self {
        let n = self.curves.len();
        let start = |(_, c): &(usize, LoftSection)| point(c, c.range.0);
        let apart = |k: usize| {
            (0..n)
                .map(|j| {
                    (start(&self.curves[(j + k) % n]) - start(&before.curves[j])).length_squared()
                })
                .sum::<f64>()
        };
        let k = (0..n)
            .min_by(|&a, &b| apart(a).total_cmp(&apart(b)))
            .unwrap_or(0);
        self.curves.rotate_left(k);
        Self::new(self.curves)
    }
}

/// The run's curves without their indices.
fn curves_of(run: &[(usize, LoftSection)]) -> impl ExactSizeIterator<Item = &LoftSection> + Clone {
    run.iter().map(|(_, c)| c)
}

/// The centre of the run's curves, weighted by length.
fn centre<'a>(section: impl Iterator<Item = &'a LoftSection>) -> Point3 {
    let (length, sum) = section
        .map(moment)
        .fold((0., Vector3::ZERO), |(l, m), (dl, dm)| (l + dl, m + dm));
    sum / length
}

/// The box round a run of curves, from the bounds of its curves' leaves.
#[derive(Clone, Copy, Debug)]
pub struct Extent {
    /// The middle of the box.
    pub centre: Point3,
    /// The length of the box's diagonal.
    pub diagonal: f64,
    /// How far each coordinate of the box's sides is from the curves' own extremes: a box round the
    /// curves, and within this of the smallest.
    pub slack: f64,
}

impl Extent {
    /// The box round the curves, or `None` when some curve's bounds are not proven.
    pub fn of<'a>(mut section: impl Iterator<Item = &'a LoftSection>) -> Option<Self> {
        let (bounds, slack) = section.try_fold((None, 0f64), |(bounds, slack), c| {
            let track = placed(&c.curve, c.isometry);
            let ranged = Ranged::new(&track, c.range);
            let leaves = ranged.proven_leaves()?;
            let sag = leaves.iter().map(|l| l.bounds.sag).fold(0., f64::max);
            let curve = leaves
                .iter()
                .map(ChordLeaf::aabb)
                .reduce(|a, b| a.union(&b))?;
            let bounds = match bounds {
                Some(sofar) => curve.union(&sofar),
                None => curve,
            };
            Some((Some(bounds), slack.max(sag)))
        })?;
        let bounds = bounds?;
        Some(Self {
            centre: (bounds.min + bounds.max) / 2.,
            diagonal: (bounds.max - bounds.min).length(),
            slack,
        })
    }
}

/// The section run the other way.
fn reversed(section: &[(usize, LoftSection)]) -> Vec<(usize, LoftSection)> {
    section
        .iter()
        .rev()
        .map(|(i, c)| {
            let (a, b) = c.range;
            (
                *i,
                LoftSection {
                    range: (b, a),
                    ..c.clone()
                },
            )
        })
        .collect()
}

/// The section started at its point nearest `p`: the curve there cut in two, or, for a section of
/// one curve with a period, its range moved round to start there. Otherwise a point within
/// [`SNAP`] times `tolerance` of a curve's end, along the curve, is that end.
fn started_near(
    section: &[(usize, LoftSection)],
    p: &Point3,
    tolerance: f64,
) -> Vec<(usize, LoftSection)> {
    let nearest = section
        .iter()
        .enumerate()
        .filter_map(|(k, (_, c))| {
            let local = c.isometry.inverse_transform_point(*p);
            let t = c
                .curve
                .project_for_or(&local, None, ProjectionRequest::Foot(tolerance))
                .ok()?
                .0;
            let (lo, hi) = (c.range.0.min(c.range.1), c.range.0.max(c.range.1));
            let t = t.clamp(lo, hi);
            Some((k, t, (point(c, t) - p).length()))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2));
    let Some((k, t, _)) = nearest else {
        return section.to_vec();
    };
    let n = section.len();
    let (i, c) = &section[k];
    let (a, b) = c.range;
    let piece = |range| (*i, LoftSection { range, ..c.clone() });
    // A closed curve moved round to start anywhere leaves no piece narrower than the tolerance.
    if let (1, Some(period)) = (n, c.curve.period()) {
        // Run backwards from near the start of the period, it is moved a period on, so that its
        // parameters are not below zero.
        let shift = match t + (b - a) < 0. {
            true => period,
            false => 0.,
        };
        return vec![piece((t + shift, t + shift + (b - a)))];
    }
    let rest = |from: usize, to: usize| (from..to).map(|j| section[j % n].clone());
    let speed = c.curve.tangent(Umm(t)).length();
    let near = SNAP * tolerance / speed.max(f64::MIN_POSITIVE);
    match ((t - a).abs() <= near, (t - b).abs() <= near) {
        (true, _) => rest(k, k + n).collect(),
        (_, true) => rest(k + 1, k + 1 + n).collect(),
        _ => std::iter::once(piece((t, b)))
            .chain(rest(k + 1, k + n))
            .chain(std::iter::once(piece((a, t))))
            .collect(),
    }
}

/// The sections, each a closed run of curves end to end, cut so that piece `k` of each is matched
/// with piece `k` of the others. Each section after the first turns the same way as the one before
/// about the way from it to this one.
///
/// - By [`LoftMatching::Length`], piece `k` of each covers the same share of its length. Each
///   section after the first starts at its point nearest where the one before starts, and every
///   section is cut where any is cut: at the ends of its curves and the same shares of the others.
///   A start within `SNAP` times `tolerance` of a curve's end is that end, and cuts within
///   `tolerance` of each other along the longest section are one.
/// - By [`LoftMatching::Curves`], the pieces are the sections' curves, each section started at the
///   curve from which its curves' starts are nearest the one before's.
///
/// Within a piece, points are matched by share of the curve's parameter, which is length along
/// lines and arcs.
pub fn compatible(
    sections: &[Vec<LoftSection>],
    matching: LoftMatching,
    tolerance: f64,
) -> Result<Vec<Vec<Piece>>, SurfacingError> {
    if sections.len() < 2 {
        return Err(SurfacingError::Invalid(InvalidInput::LoftSections));
    }
    if sections.iter().any(Vec::is_empty) {
        return Err(SurfacingError::Invalid(InvalidInput::EmptySection));
    }
    if matching == LoftMatching::Curves && sections.iter().any(|s| s.len() != sections[0].len()) {
        return Err(SurfacingError::Invalid(InvalidInput::SectionCurveCounts));
    }
    let mut runs: Vec<Run> = Vec::new();
    // The last run's turning and centre.
    // The last run's turning, centre and whether it lies in a plane.
    let mut last = (Vector3::ZERO, Point3::ZERO, true);
    for section in sections {
        let run = section.iter().cloned().enumerate().collect::<Vec<_>>();
        let (run, turned, centred) = match runs.last() {
            None => {
                let run = Run::new(run);
                let (turned, centred) = (
                    turning(curves_of(&run.curves)),
                    centre(curves_of(&run.curves)),
                );
                (run, turned, centred)
            }
            // Both ways round, each started near where the one before starts.
            Some(before) => {
                let (_, c) = &before.curves[0];
                let start = point(c, c.range.0);
                // Curve to curve, a section of one curve with a period, such as a circle, may
                // still start anywhere round it; any other is not cut.
                let ways = [run.clone(), reversed(&run)].map(|r| match matching {
                    LoftMatching::Curves if r.len() > 1 || r[0].1.curve.period().is_none() => r,
                    _ => started_near(&r, &start, tolerance),
                });
                // Sections run the same way round where they turn the same way about the way from
                // one to the next. That holds for sections at right angles, whose turnings' product
                // is zero; where it says nothing, as for sections about one centre, the way they
                // turn is compared directly.
                // A loop out of a plane can turn against the way from one section to the next in
                // its turning while running round it the right way in plan, as a twisted one does:
                // where either is, the turnings are compared directly, and the sections are refused
                // where that does not decide it.
                let [ahead, back] = ways;
                let (was, now) = (last.0, turning(curves_of(&ahead)));
                let centred = centre(curves_of(&ahead));
                let towards = centred - last.1;
                let scale = was.length() * towards.length();
                let planar = last.2 && in_plane(curves_of(&ahead), now, tolerance);
                let across = was.dot(towards).abs().min(now.dot(towards).abs()) > ACROSS * scale;
                let direct = was.dot(now);
                let direct_decided = direct.abs() > ACROSS * was.length() * now.length();
                let agree = match (planar, across) {
                    (true, true) => (was.dot(towards) > 0.) == (now.dot(towards) > 0.),
                    (true, false) => direct >= 0.,
                    (false, _) if direct_decided => direct > 0.,
                    (false, _) => {
                        return Err(SurfacingError::Unsupported(UnsupportedInput::LoftDirection));
                    }
                };
                let (way, turned) = match agree {
                    true => (ahead, now),
                    false => {
                        let turned = turning(curves_of(&back));
                        (back, turned)
                    }
                };
                let run = match matching {
                    LoftMatching::Length => {
                        let targets = (0..MATCH_SAMPLES)
                            .map(|i| before.at_share(0, match_share(i)))
                            .collect::<Vec<_>>();
                        Run::new(way).best_start(&targets)
                    }
                    LoftMatching::Curves => Run::new(way).curves_started_like(before),
                };
                (run, turned, centred)
            }
        };
        let planar = in_plane(curves_of(&run.curves), turned, tolerance);
        last = (turned, centred, planar);
        runs.push(run);
    }
    Ok(pieces(&runs, matching, tolerance))
}

/// [`compatible`] for open sections, each a run of curves end to end whose ends are apart. Each
/// section after the first runs the way that puts its ends nearer the one before's, by the sum of
/// the distances between their starts and between their ends; no section is started elsewhere.
pub fn compatible_open(
    sections: &[Vec<LoftSection>],
    matching: LoftMatching,
    tolerance: f64,
) -> Result<Vec<Vec<Piece>>, SurfacingError> {
    if sections.len() < 2 {
        return Err(SurfacingError::Invalid(InvalidInput::LoftSections));
    }
    if sections.iter().any(Vec::is_empty) {
        return Err(SurfacingError::Invalid(InvalidInput::EmptySection));
    }
    if matching == LoftMatching::Curves && sections.iter().any(|s| s.len() != sections[0].len()) {
        return Err(SurfacingError::Invalid(InvalidInput::SectionCurveCounts));
    }
    let ends = |run: &[(usize, LoftSection)]| match (run.first(), run.last()) {
        (Some((_, a)), Some((_, b))) => [point(a, a.range.0), point(b, b.range.1)],
        _ => [Point3::ZERO; 2],
    };
    let mut runs: Vec<Run> = Vec::new();
    for section in sections {
        let run = section.iter().cloned().enumerate().collect::<Vec<_>>();
        let run = match runs.last() {
            None => run,
            Some(before) => {
                let [s, e] = ends(&before.curves);
                let back = reversed(&run);
                let apart = |r: &[(usize, LoftSection)]| {
                    let [a, b] = ends(r);
                    (a - s).length() + (b - e).length()
                };
                match apart(&back) < apart(&run) {
                    true => back,
                    false => run,
                }
            }
        };
        runs.push(Run::new(run));
    }
    Ok(pieces(&runs, matching, tolerance))
}

/// The runs cut into matched pieces as [`compatible`] describes, once each is started and turned.
fn pieces(runs: &[Run], matching: LoftMatching, tolerance: f64) -> Vec<Vec<Piece>> {
    if matching == LoftMatching::Curves {
        return runs
            .iter()
            .map(|run| {
                run.curves
                    .iter()
                    .map(|(source, section)| Piece {
                        source: *source,
                        section: section.clone(),
                    })
                    .collect()
            })
            .collect();
    }
    let mut cuts = runs
        .iter()
        .flat_map(|run| run.at.iter().copied())
        .collect::<Vec<_>>();
    cuts.sort_by(f64::total_cmp);
    let longest = runs.iter().map(|r| r.length).fold(0., f64::max);
    let same = tolerance / longest.max(f64::MIN_POSITIVE);
    cuts.dedup_by(|a, b| (*a - *b).abs() <= same);
    runs.iter()
        .map(|Run { curves, at, .. }| {
            cuts.windows(2)
                .map(|w| {
                    let middle = (w[0] + w[1]) / 2.;
                    let k = (0..curves.len())
                        .find(|&k| at[k] <= middle && middle <= at[k + 1])
                        .unwrap_or(curves.len() - 1);
                    let (i, c) = &curves[k];
                    let (a, b) = c.range;
                    let share = |s: f64| ((s - at[k]) / (at[k + 1] - at[k])).clamp(0., 1.);
                    Piece {
                        source: *i,
                        section: LoftSection {
                            range: (a + (b - a) * share(w[0]), a + (b - a) * share(w[1])),
                            ..c.clone()
                        },
                    }
                })
                .collect()
        })
        .collect()
}

/// Each section's `v`: from 0, the distance between the centres of each section and the next.
pub fn spacing(sections: &[Vec<LoftSection>]) -> Vec<f64> {
    let centres = sections
        .iter()
        .map(|s| centre(s.iter()))
        .collect::<Vec<_>>();
    let mut v = vec![0.];
    for w in centres.windows(2) {
        v.push(v[v.len() - 1] + (w[1] - w[0]).length());
    }
    v
}

/// The pcurve straight from `a` at `u = ta` to `b` at `u = tb` of its edge, sharing the edge's
/// `u`: a line where `u` is the distance along it, otherwise a line run at the rate that needs.
pub fn linear_pcurve((ta, tb): (f64, f64), a: Point2, b: Point2) -> Result<Pcurve, SurfacingError> {
    let end = ta.max(tb);
    if end.is_nan() || end <= 0. || ta == tb {
        return Err(SurfacingError::Invalid(InvalidInput::PcurveRange));
    }
    let at = |t: f64| a + (b - a) * ((t - ta) / (tb - ta));
    // `p` is found by running the line back from `a` to `u = 0`, which loses precision for a short
    // range far from 0; the ranges of lofts' pieces are of the size of their sections.
    let (p, q) = (at(0.), at(end));
    let (line, isometry) = Line::between(&p, &q)?;
    let rate = (q - p).length() / end;
    let curve = match (rate - 1.).abs() <= 1e-12 {
        true => Curve::Line(line),
        false => {
            let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., end, end], 1, false)?;
            let map = golf_core::nurbs::Spline::new(
                knots,
                vec![Vector1::new(0.), Vector1::new(rate * end)],
                None,
            )?;
            Curve::Mapped(Mapped::new(Curve::Line(line), map)?)
        }
    };
    Ok(Pcurve::new(
        curve,
        golf_spaces::Rigid::new(isometry).map_err(golf_core::geometry::GeometryError::from)?,
    ))
}

/// One face of a loft: its surface, and each piece's pcurve on it.
#[derive(Clone, Debug)]
pub struct LoftFace {
    /// The surface.
    pub surface: Loft,
    /// Each piece's curve in the surface's parameters, in the order of the pieces.
    pub pcurves: Vec<Pcurve>,
}

/// The spline through sections at increasing `v`: none for two sections, and for more, of degree
/// up to three, with knots that average the sections' parameters so that the spline through them
/// is unique.
///
/// # Errors
///
/// - [`SurfacingError::Invalid`] where no such spline is unique, as for three or more sections at
///   one `v`.
/// - [`SurfacingError::Geometry`] with [`GeometryError::KnotNotFinite`],
///   [`GeometryError::KnotsDecrease`] or [`GeometryError::KnotOutOfRange`] for knots, averaged
///   from `v`, that are not finite or do not increase.
pub fn loft_spline(v: &[f64]) -> Result<Option<LoftSpline>, SurfacingError> {
    let n = v.len();
    if n < 3 {
        return Ok(None);
    }
    let degree = 3.min(n - 1);
    let mut knots = vec![v[0]; degree + 1];
    for j in 1..n - degree {
        knots.push(v[j..j + degree].iter().sum::<f64>() / degree as f64);
    }
    knots.extend(std::iter::repeat_n(v[n - 1], degree + 1));
    let knots =
        golf_core::nurbs::KnotVector::new(knots, degree, false).map_err(|error| match error {
            GeometryError::EmptyDomain => SurfacingError::Invalid(InvalidInput::SectionsAtSameV),
            other => SurfacingError::Geometry(other),
        })?;
    let rows = v
        .iter()
        .map(|&at| knots.basis_values(at))
        .collect::<Vec<_>>();
    let matrix = DMatrix::from_fn(n, n, |j, k| rows[j][k]);
    let inverse = matrix
        .try_inverse()
        .ok_or(SurfacingError::Invalid(InvalidInput::SectionsAtSameV))?;
    Ok(Some(LoftSpline { knots, inverse }))
}

/// The face through `pieces`, piece `k` of every section, at `v`. Its `u` runs along the first
/// section's piece for that piece's length of parameter. Where `closed`, each piece is its whole
/// closed section and the face goes all the way round.
pub fn loft_face(pieces: &[&Piece], v: &[f64], closed: bool) -> Result<LoftFace, SurfacingError> {
    let spline = loft_spline(v)?;
    face_through(pieces, v, |sections, length| {
        Loft::new(sections, v.to_vec(), length, closed, spline)
    })
}

/// The faces through each of `faces`, as [`loft_face`] makes each, as pieces of one loft: for any
/// two, [`Loft::same_loft`] holds.
pub fn loft_faces(
    faces: &[Vec<&Piece>],
    v: &[f64],
    closed: bool,
) -> Result<Vec<LoftFace>, SurfacingError> {
    let mut made: Vec<LoftFace> = Vec::with_capacity(faces.len());
    for pieces in faces {
        let face = match made.first() {
            None => loft_face(pieces, v, closed)?,
            Some(first) => face_through(pieces, v, |sections, length| {
                first.surface.piece(sections, length)
            })?,
        };
        made.push(face);
    }
    Ok(made)
}

/// The face through `pieces` at `v`, its surface made by `surface` from their sections and the
/// length of the first's range.
fn face_through(
    pieces: &[&Piece],
    v: &[f64],
    surface: impl FnOnce(Vec<LoftSection>, f64) -> Result<Loft, GeometryError>,
) -> Result<LoftFace, SurfacingError> {
    let first = pieces
        .first()
        .ok_or(SurfacingError::Invalid(InvalidInput::NoLoftPieces))?;
    let length = (first.section.range.1 - first.section.range.0).abs();
    let surface = surface(pieces.iter().map(|p| p.section.clone()).collect(), length)?;
    let pcurves = pieces
        .iter()
        .zip(v)
        .map(|(p, &v)| linear_pcurve(p.section.range, Point2::new(0., v), Point2::new(length, v)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(LoftFace { surface, pcurves })
}

/// A plane, cylinder or cone that a loft face between two sections is, within `tolerance`: the
/// surface, the isometry that places it, and how far the loft is from it. Two sections whose points
/// all lie in one plane give a plane; two coaxial circles matched at the same angle give a cylinder
/// or a cone. The distance is proven for planes through sections of lines, circles, ellipses,
/// polylines, sinusoids and NURBS curves, and for coaxial cylinders and cones; it is estimated from
/// a grid of points only for planes through [`Mapped`](golf_core::geometry::Curve::Mapped) or
/// [`Coordinates`](golf_core::geometry::Curve::Coordinates) sections.
pub fn simpler(face: &Loft, tolerance: f64) -> Option<(Surface, Isometry<3>, Error)> {
    let sections = face.sections();
    let v = face.v();
    if sections.len() != 2 {
        return None;
    }
    let build_grid = || {
        let (u_span, v_span) = (face.length(), (v[0], v[v.len() - 1]));
        (0..=SIMPLER_STEPS)
            .flat_map(|i| {
                (0..=SIMPLER_STEPS).map(move |j| {
                    let s = i as f64 / SIMPLER_STEPS as f64;
                    let t = j as f64 / SIMPLER_STEPS as f64;
                    UVmm::new(u_span * s, v_span.0 + (v_span.1 - v_span.0) * t)
                })
            })
            .map(|uv| face.point(uv))
            .collect::<Vec<_>>()
    };
    let mut grid_cache: Option<Vec<Point3>> = None;
    let check_plane = |surface: Surface,
                       isometry: Isometry<3>,
                       grid_cache: &mut Option<Vec<Point3>>|
     -> Option<(Surface, Isometry<3>, Error)> {
        let (o, n) = (isometry * Point3::ZERO, isometry.rotation * Vector3::Z);
        let d0 = off_plane(&sections[0], o, n, tolerance);
        let d1 = off_plane(&sections[1], o, n, tolerance);
        let error = match (d0, d1) {
            (PlaneCheck::Outside, _) | (_, PlaneCheck::Outside) => return None,
            (PlaneCheck::Within(a), PlaneCheck::Within(b)) => Error::proven(a.max(b)),
            (a, b) => {
                let proven_part = match (a, b) {
                    (PlaneCheck::Within(v), _) | (_, PlaneCheck::Within(v)) => v,
                    _ => 0.,
                };
                let grid = grid_cache.get_or_insert_with(build_grid);
                let est = grid
                    .iter()
                    .map(|p| {
                        let local = isometry.inverse_transform_point(*p);
                        surface
                            .project_for_or_within(
                                &local,
                                None,
                                ProjectionRequest::Distance(tolerance),
                                0.,
                            )
                            .map_or(f64::INFINITY, |uv| (surface.point(uv) - local).length())
                    })
                    .fold(proven_part, f64::max);
                Error::estimated(est)
            }
        };
        (error.bound() <= tolerance).then_some((surface, isometry, error))
    };

    let proposal = sections
        .iter()
        .flat_map(|c| {
            let (a, b) = c.range;
            PLANE_PROPOSAL_SHARES.map(move |s| point(c, a + (b - a) * s))
        })
        .collect::<Vec<_>>();
    if let Some((surface, isometry)) = plane_through(&proposal)
        && let Some(found) = check_plane(surface, isometry, &mut grid_cache)
    {
        return Some(found);
    }
    let grid_plane = plane_through(grid_cache.get_or_insert_with(build_grid));
    if let Some((surface, isometry)) = grid_plane
        && let Some(found) = check_plane(surface, isometry, &mut grid_cache)
    {
        return Some(found);
    }
    coaxial(&sections[0], &sections[1], tolerance)
}

/// Checks whether `c` over `c.range` stays within `tolerance` of the plane through `o` across
/// unit `n`.
fn off_plane(c: &LoftSection, o: Point3, n: Vector3, tolerance: f64) -> PlaneCheck {
    let from = |p: Point3| n.dot(p - o).abs();
    let check_bound = |bound: f64| {
        if bound <= tolerance {
            PlaneCheck::Within(bound)
        } else {
            PlaneCheck::Outside
        }
    };
    let (lo, hi) = (c.range.0.min(c.range.1), c.range.0.max(c.range.1));
    match &c.curve {
        Curve::Line(_) => check_bound(from(point(c, lo)).max(from(point(c, hi)))),
        Curve::Circle(circle) => {
            let axis = c.isometry.rotation() * Vector3::Z;
            let tilt = (n - axis * n.dot(axis)).length();
            check_bound(from(c.isometry * Point3::ZERO) + circle.radius() * tilt)
        }
        Curve::Ellipse(ellipse) => {
            let centre = c.isometry * Point3::ZERO;
            let ex = c.isometry.rotation() * Vector3::X;
            let ey = c.isometry.rotation() * Vector3::Y;
            check_bound(
                from(centre)
                    + real::hypot(
                        ellipse.x_radius() * n.dot(ex),
                        ellipse.y_radius() * n.dot(ey),
                    ),
            )
        }
        Curve::Polyline(poly) => {
            let mut bound = from(point(c, lo)).max(from(point(c, hi)));
            for (&corner_u, &corner_p) in poly.corners().iter().zip(poly.points()) {
                if corner_u > lo && corner_u < hi {
                    bound = bound.max(from(c.isometry * corner_p));
                }
            }
            check_bound(bound)
        }
        Curve::Sinusoid(s) => {
            let o_s = c.isometry * Point3::ZERO;
            let d = c.isometry.rotation() * s.d();
            let a = c.isometry.rotation() * s.a();
            let b = c.isometry.rotation() * s.b();
            let linear_max = from(o_s + d * lo).max(from(o_s + d * hi));
            check_bound(linear_max + real::hypot(n.dot(a), n.dot(b)))
        }
        Curve::Spiral(s) => {
            // The amplitude across the plane is the length of a vector that changes linearly with
            // `u`, so, as the linear part's distance, it is most at an end of the range.
            let o_s = c.isometry * Point3::ZERO;
            let turn = c.isometry.rotation();
            let [a, b, a1, b1] = [s.a(), s.b(), s.a1(), s.b1()].map(|v| n.dot(turn * v));
            let d = turn * s.d();
            let linear_max = from(o_s + d * lo).max(from(o_s + d * hi));
            let amplitude = |u: f64| real::hypot(a + a1 * u, b + b1 * u);
            check_bound(linear_max + amplitude(lo).max(amplitude(hi)))
        }
        Curve::Nurbs(nurbs) => {
            let (dom_lo, dom_hi) = nurbs.spline().domain();
            if nurbs.period().is_some() || (lo >= dom_lo && hi <= dom_hi) {
                let cp_max = nurbs
                    .spline()
                    .control_points()
                    .map(|cp| from(c.isometry * cp))
                    .fold(0., f64::max);
                if cp_max <= tolerance {
                    return PlaneCheck::Within(cp_max);
                }
            }
            let track = placed(&c.curve, c.isometry);
            let ranged = Ranged::new(&track, (lo, hi));
            let Some(leaves) = ranged.proven_leaves() else {
                return PlaneCheck::Outside;
            };
            let mut stack: Vec<(ChordLeaf<Vector3>, usize)> =
                leaves.iter().rev().map(|&l| (l, 0)).collect();
            let mut max_bound = 0f64;
            while let Some((leaf, depth)) = stack.pop() {
                let d0 = from(leaf.ends[0]);
                let d1 = from(leaf.ends[1]);
                let end_max = d0.max(d1);
                if end_max > tolerance {
                    return PlaneCheck::Outside;
                }
                let upper = end_max + leaf.bounds.sag;
                if upper <= tolerance {
                    max_bound = max_bound.max(upper);
                    continue;
                }
                if depth >= MAX_PLANE_HALVINGS {
                    return PlaneCheck::Outside;
                }
                let Some(children) =
                    golf_core::geometry::meet::proven_children(&track, leaf.domain)
                else {
                    return PlaneCheck::Outside;
                };
                for child in children.into_iter().rev() {
                    stack.push((child, depth + 1));
                }
            }
            PlaneCheck::Within(max_bound)
        }
        Curve::Mapped(_) | Curve::Coordinates(_) => PlaneCheck::Unsupported,
    }
}

/// The plane through the points' middle across the direction they spread least along, or `None`
/// where there are none.
fn plane_through(points: &[Point3]) -> Option<(Surface, Isometry<3>)> {
    let Some(Flat::Plane { point, normal }) = Flat::plane_through(points) else {
        return None;
    };
    let x = across_of(&normal);
    let (plane, isometry) = golf_core::geometry::Plane::about(point, normal, x).ok()?;
    Some((Surface::Plane(plane), isometry))
}

/// The cylinder or cone through two coaxial circles, with a proven analytic upper bound on the
/// distance from the ruled loft `P(s, t) = (1 - t) A(s) + t B(s)` to the candidate surface.
fn coaxial(
    a: &LoftSection,
    b: &LoftSection,
    tolerance: f64,
) -> Option<(Surface, Isometry<3>, Error)> {
    let (Curve::Circle(ca), Curve::Circle(cb)) = (&a.curve, &b.curve) else {
        return None;
    };
    let (oa, ob) = (a.isometry * Point3::ZERO, b.isometry * Point3::ZERO);
    let (za, zb) = (
        a.isometry.rotation() * Vector3::Z,
        b.isometry.rotation() * Vector3::Z,
    );
    let (ra, rb) = (ca.radius(), cb.radius());
    let height = (ob - oa).dot(za);
    if height.abs() <= tolerance {
        return None;
    }
    let delta_theta_a = ca.arc().signum() * (a.range.1 - a.range.0) / ra;
    let delta_theta_b = cb.arc().signum() * (b.range.1 - b.range.0) / rb;
    if delta_theta_a == 0. || delta_theta_b == 0. {
        return None;
    }
    let (pa, pb) = (point(a, a.range.0), point(b, b.range.0));
    let u_a = (pa - oa) / ra;
    let t_a = za.cross(u_a) * delta_theta_a.signum();
    let u_b = (pb - ob) / rb;
    let t_b = zb.cross(u_b) * delta_theta_b.signum();

    // Compare `B(s)` against the exact phase-matched generator endpoint `B_ideal(s)` on the
    // candidate cylinder/cone: by convexity of Euclidean norm, every point on every ruling
    // `(1 - t) A(s) + t B(s)` is within `max_s ||B(s) - B_ideal(s)||` of the surface.
    let delta_c = (ob - (oa + za * height)).length();
    let delta_s = (delta_theta_b.abs() - delta_theta_a.abs()).abs();
    let sweep_err = if delta_s <= PI {
        2. * rb * real::sin(delta_s / 2.)
    } else {
        2. * rb
    };
    let size = rounding::size_of([oa, ob, pa, pb])
        .max(ra)
        .max(rb)
        .max(height.abs());
    let pad = rounding::over(8, size);

    let bound_for = |rb_surf: f64| -> f64 {
        let p = u_b * rb - u_a * rb_surf;
        let q = t_b * rb - t_a * rb_surf;
        let pp = p.length_squared();
        let qq = q.length_squared();
        let pq = p.dot(q);
        let sv_max = (0.5 * (pp + qq + real::hypot(pp - qq, 2. * pq)))
            .max(0.)
            .sqrt();
        delta_c + sv_max + sweep_err + pad
    };

    if (rb - ra).abs() <= tolerance {
        let err = bound_for(ra);
        if err <= tolerance {
            let (c, isometry) = golf_core::geometry::Cylinder::about(oa, za, pa - oa, ra).ok()?;
            return Some((Surface::Cylinder(c), isometry, Error::proven(err)));
        }
    }
    if (rb - ra).abs() > 0. {
        let err = bound_for(rb);
        if err <= tolerance {
            let (c, isometry) = golf_core::geometry::Cone::about(
                oa,
                za,
                pa - oa,
                ra,
                real::atan((rb - ra) / height),
            )
            .ok()?;
            return Some((Surface::Cone(c), isometry, Error::proven(err)));
        }
    }
    None
}

/// A unit direction at right angles to `n`.
fn across_of(n: &Vector3) -> Vector3 {
    let pick = match n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        true => Vector3::X,
        false => match n.y.abs() <= n.z.abs() {
            true => Vector3::Y,
            false => Vector3::Z,
        },
    };
    (pick - n * n.dot(pick)).normalize()
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Circle;

    use super::*;

    /// How far apart two ways of finding one point may be by rounding.
    const ROUNDING: f64 = 1e-12;

    fn line(a: [f64; 3], b: [f64; 3]) -> LoftSection {
        let (line, isometry) =
            Line::between(&Point3::from(a), &Point3::from(b)).expect("the ends are apart");
        LoftSection {
            curve: Curve::Line(line),
            isometry: golf_spaces::Rigid::new(isometry).expect("finite section placement"),
            range: (0., line.length()),
        }
    }

    #[test]
    fn a_run_with_a_bump_between_its_samples_is_not_in_a_plane() {
        const TOLERANCE: f64 = 1e-6;
        // Three curves take 22 samples each, at k / 22 of each range; the bump is at 1 / 44.
        let per = SECTION_SAMPLES.div_ceil(3);
        let mut knots = vec![0., 0., 0.5 / per as f64];
        knots.extend((1..per).map(|k| k as f64 / per as f64));
        knots.extend([1., 1.]);
        let mut points = vec![
            Point3::ZERO,
            Point3::new(0.5 / per as f64, 0., 10. * TOLERANCE),
        ];
        points.extend((1..=per).map(|k| Point3::new(k as f64 / per as f64, 0., 0.)));
        let bumpy = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                golf_core::nurbs::KnotVector::new(knots, 1, false).expect("knots rise"),
                points,
                None,
            )
            .expect("as many points as the knots need"),
        )
        .expect("a valid NURBS");
        let bottom = LoftSection {
            curve: Curve::Nurbs(bumpy),
            isometry: golf_spaces::Rigid::IDENTITY,
            range: (0., 1.),
        };
        let sides = [
            line([1., 0., 0.], [0.5, 1., 0.]),
            line([0.5, 1., 0.], [0., 0., 0.]),
        ];
        let run = [bottom.clone(), sides[0].clone(), sides[1].clone()];
        assert!(
            samples(run.iter()).iter().all(|p| p.z.abs() <= TOLERANCE),
            "every sample misses the bump"
        );
        assert!(!in_plane(run.iter(), Vector3::Z, TOLERANCE));
        let flat = [
            line([0., 0., 0.], [1., 0., 0.]),
            sides[0].clone(),
            sides[1].clone(),
        ];
        assert!(in_plane(flat.iter(), Vector3::Z, TOLERANCE));
    }

    #[test]
    fn a_flat_spiral_is_in_its_plane_and_a_conical_one_is_not() {
        const TOLERANCE: f64 = 1e-7;
        let section = |pitch: f64| {
            let spiral = golf_core::geometry::Spiral::helix(1., 3., pitch, 2.).expect("a spiral");
            LoftSection {
                range: (0., spiral.span()),
                curve: Curve::Spiral(spiral),
                isometry: golf_spaces::Rigid::IDENTITY,
            }
        };
        let flat = off_plane(&section(0.), Point3::ZERO, Vector3::Z, TOLERANCE);
        assert!(
            matches!(flat, PlaneCheck::Within(bound) if bound <= ROUNDING),
            "{flat:?}"
        );
        let rising = off_plane(&section(0.5), Point3::ZERO, Vector3::Z, TOLERANCE);
        assert!(matches!(rising, PlaneCheck::Outside), "{rising:?}");
        // Across the plane of the flat spiral its radius, up to three, reaches the plane's side.
        let across = off_plane(&section(0.), Point3::ZERO, Vector3::X, TOLERANCE);
        assert!(matches!(across, PlaneCheck::Outside), "{across:?}");
    }

    #[test]
    fn a_section_starts_at_the_foot_of_near_and_far_points() {
        let curve = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::bezier(vec![Point3::ZERO, Point3::X])
                .expect("the endpoints differ"),
        )
        .expect("the parameter starts at zero");
        let section = LoftSection {
            curve: Curve::from(curve),
            range: (0., 1.),
            isometry: golf_spaces::Rigid::IDENTITY,
        };
        for height in [ROUNDING, 100.] {
            let query = Point3::new(0.25, 0., height);
            let pieces = started_near(&[(0, section.clone())], &query, ROUNDING);
            assert_eq!(pieces.len(), 2);
            let first = &pieces[0].1;
            assert!((point(first, first.range.0) - Point3::X * 0.25).length() <= ROUNDING);
        }
    }

    #[test]
    fn a_run_started_at_another_curve_by_share_is_the_run_made_from_there() {
        // Sides of different lengths, one run against its curve, and a half circle.
        let half = Circle::new(2., 2. * core::f64::consts::PI).expect("the arc is valid");
        let curves = [
            line([-2., 0., 0.], [-1., -1., 0.]),
            LoftSection {
                range: (4., 0.),
                ..line([3., -1., 0.], [-1., -1., 0.])
            },
            line([3., -1., 0.], [2., 0., 0.]),
            LoftSection {
                curve: Curve::Circle(half),
                isometry: golf_spaces::Rigid::IDENTITY,
                range: (0., 2. * core::f64::consts::PI),
            },
        ]
        .into_iter()
        .enumerate()
        .collect::<Vec<_>>();
        let run = Run::new(curves.clone());
        for k in 0..curves.len() {
            let mut turned = curves.clone();
            turned.rotate_left(k);
            let turned = Run::new(turned);
            for i in 0..MATCH_SAMPLES {
                let (a, b) = (
                    run.at_share(k, match_share(i)),
                    turned.at_share(0, match_share(i)),
                );
                assert!((a - b).length() <= ROUNDING, "{k} {i}: {a:?} {b:?}");
            }
        }
    }

    fn loft_between(a: LoftSection, b: LoftSection, closed: bool) -> Loft {
        let len = (a.range.1 - a.range.0).abs();
        Loft::new(vec![a, b], vec![0., 1.], len, closed, None).expect("valid 2-section loft")
    }

    #[test]
    fn simpler_proves_coaxial_cone_offset_tilt_reversals_and_sweeps() {
        const TOL: f64 = 1e-4;
        let arc =
            |r: f64, sweep_rad: f64, iso: golf_spaces::Isometry3, range: (f64, f64)| LoftSection {
                curve: Curve::Circle(Circle::new(r, sweep_rad * r).expect("circle")),
                isometry: golf_spaces::Rigid::new(iso).expect("rigid"),
                range,
            };

        // 1. Coaxial cone (r = 3 at z = 0 to r = 1 at z = 4) -> proven Cone.
        let c0 = arc(3., PI, golf_spaces::Isometry3::IDENTITY, (0., 3. * PI));
        let c1 = arc(
            1.,
            PI,
            golf_spaces::Isometry3::translation(0., 0., 4.),
            (0., PI),
        );
        let (surf, _, err) =
            simpler(&loft_between(c0.clone(), c1, false), TOL).expect("coaxial cone");
        assert!(matches!(surf, Surface::Cone(_)));
        assert!(err.is_proven() && err.bound() <= TOL, "{err:?}");

        // 2. Small offset + tilt within TOL accepted with proven_bound >= grid_estimate; large
        // offset rejected.
        let small_shift = golf_spaces::Isometry3::translation(0.2 * TOL, 0., 5.)
            * golf_spaces::Isometry3::rotation(Vector3::X * (0.1 * TOL / 2.));
        let base_cyl = arc(2., PI, golf_spaces::Isometry3::IDENTITY, (0., 2. * PI));
        let shifted_cyl = arc(2., PI, small_shift, (0., 2. * PI));
        let face_shifted = loft_between(base_cyl.clone(), shifted_cyl, false);
        let (surf_s, iso_s, err_s) = simpler(&face_shifted, TOL).expect("shifted cylinder");
        assert!(matches!(surf_s, Surface::Cylinder(_)));
        assert!(err_s.is_proven() && err_s.bound() <= TOL);
        // Verify proven_bound >= grid_estimate across a 17x17 grid.
        let mut grid_max = 0f64;
        for i in 0..=SIMPLER_STEPS {
            for j in 0..=SIMPLER_STEPS {
                let p = face_shifted.point(UVmm::new(
                    face_shifted.length() * i as f64 / SIMPLER_STEPS as f64,
                    j as f64 / SIMPLER_STEPS as f64,
                ));
                let local = iso_s.inverse_transform_point(p);
                let uv = surf_s.project(&local, None).expect("cylinder projection");
                grid_max = grid_max.max((surf_s.point(uv) - local).length());
            }
        }
        assert!(
            err_s.bound() >= grid_max,
            "proven bound {} must upper-bound grid estimate {grid_max}",
            err_s.bound()
        );

        let far_shift = arc(
            2.,
            PI,
            golf_spaces::Isometry3::translation(2. * TOL, 0., 5.),
            (0., 2. * PI),
        );
        assert!(simpler(&loft_between(base_cyl.clone(), far_shift, false), TOL).is_none());

        // 3. Reversed-travel: flipped axis (180 deg around X) + reversed range (sweeping the exact
        // same arc in the same physical direction) is accepted; opposite physical travel is
        // rejected!
        let flipped_iso = golf_spaces::Isometry3::from_parts(
            Vector3::new(0., 0., 5.),
            golf_spaces::Rotation3::from_axis_angle(Vector3::X, PI),
        );
        // Circle with flipped Z runs in -Y for positive u; reversing range (0 -> -2*PI) runs in +Y
        // matching `base_cyl`!
        let same_phys = arc(2., PI, flipped_iso, (0., -2. * PI));
        let (surf_rev, _, err_rev) =
            simpler(&loft_between(base_cyl.clone(), same_phys, false), TOL)
                .expect("flipped axis with reversed range travels same way");
        assert!(matches!(surf_rev, Surface::Cylinder(_)));
        assert!(err_rev.is_proven());

        let opp_phys = arc(
            2.,
            -PI,
            golf_spaces::Isometry3::translation(0., 0., 5.),
            (0., 2. * PI),
        );
        assert!(
            simpler(&loft_between(base_cyl.clone(), opp_phys, false), TOL).is_none(),
            "opposite travel direction must be rejected"
        );

        // 4. Mismatched & multi-turn sweeps: large mismatch rejected; multi-turn matching sweeps
        // accepted; edge-case sweep mismatch with `2 * rb * sin(delta_s / 2)` just under `TOL`
        // accepted!
        let mismatched = arc(
            2.,
            PI + 0.1,
            golf_spaces::Isometry3::translation(0., 0., 5.),
            (0., 2. * (PI + 0.1)),
        );
        assert!(simpler(&loft_between(base_cyl.clone(), mismatched, false), TOL).is_none());

        // Large sweep mismatch (`delta_s = 1.5 * PI > PI`) through `simpler` must be rejected.
        let quarter = arc(2., 0.5 * PI, golf_spaces::Isometry3::IDENTITY, (0., PI));
        let full_b = arc(
            2.,
            2. * PI,
            golf_spaces::Isometry3::translation(0., 0., 5.),
            (0., 4. * PI),
        );
        assert!(simpler(&loft_between(quarter, full_b, false), TOL).is_none());

        // Multi-turn circles (checked directly on `coaxial`, since `Loft::new` caps periodic
        // ranges at one period): matching multi-turn sweeps accepted; mismatched rejected.
        let multi_a = arc(2., 3. * PI, golf_spaces::Isometry3::IDENTITY, (0., 6. * PI));
        let multi_b = arc(
            2.,
            3. * PI,
            golf_spaces::Isometry3::translation(0., 0., 5.),
            (0., 6. * PI),
        );
        assert!(
            coaxial(&multi_a, &multi_b, TOL)
                .is_some_and(|(s, _, e)| matches!(s, Surface::Cylinder(_)) && e.is_proven())
        );
        let one_turn = arc(
            2.,
            PI,
            golf_spaces::Isometry3::translation(0., 0., 5.),
            (0., 2. * PI),
        );
        assert!(coaxial(&multi_a, &one_turn, TOL).is_none());

        // Edge-case sweep mismatch: 2 * rb * sin(delta_s / 2) = 0.8 * TOL < TOL -> accepted!
        let rb = 2.0;
        let delta_s = 2. * real::asin((0.8 * TOL) / (2. * rb));
        let near_match = arc(
            rb,
            PI + delta_s,
            golf_spaces::Isometry3::translation(0., 0., 5.),
            (0., rb * (PI + delta_s)),
        );
        let (surf_nm, _, err_nm) = simpler(&loft_between(base_cyl, near_match, false), TOL)
            .expect("sweep mismatch with 2*rb*sin(delta_s/2) < TOL must be accepted");
        assert!(matches!(surf_nm, Surface::Cylinder(_)));
        assert!(err_nm.is_proven() && err_nm.bound() <= TOL);
    }

    #[test]
    fn simpler_rejects_narrow_nurbs_bump_between_grid_lines_and_proves_wrapped_closed_nurbs() {
        const TOL: f64 = 1e-4;
        // 1. Planar NURBS at z = 0 except a narrow bump to z = 5e-3 between 0 and 1/16
        // (at u = 1/32, so all 17 grid lines at k/16 sit at z = 0!): MUST be rejected!
        let mut knots = vec![0., 0., 1. / 32.];
        for k in 1..16 {
            knots.push(k as f64 / 16.);
        }
        knots.extend([1., 1.]);
        let mut pts = vec![Point3::new(0., 0., 0.), Point3::new(1. / 32., 0., 5e-3)];
        for k in 1..=16 {
            pts.push(Point3::new(k as f64 / 16., 0., 0.));
        }
        let bumpy = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                golf_core::nurbs::KnotVector::new(knots, 1, false).expect("knots"),
                pts,
                None,
            )
            .expect("bumpy nurbs"),
        )
        .expect("valid nurbs");
        let s0 = LoftSection {
            curve: Curve::Nurbs(bumpy),
            isometry: golf_spaces::Rigid::IDENTITY,
            range: (0., 1.),
        };
        let s1 = line([0., 1., 0.], [1., 1., 0.]);
        assert!(
            simpler(&loft_between(s0.clone(), s1, false), TOL).is_none(),
            "narrow NURBS bump between 1/16 grid lines must not simplify to a plane"
        );

        // 1b. Same narrow-bump NURBS paired with an unsupported `Mapped` planar line: proven
        // rejection on the NURBS must not be erased by the grid fallback on the mapped partner.
        let map_knots =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("knots");
        let map_curve = golf_core::nurbs::Spline::new(
            map_knots,
            vec![Vector1::new(0.), Vector1::new(1.)],
            None,
        )
        .expect("map");
        let mapped_line = golf_core::geometry::Mapped::new(
            Curve::Line(Line::new(1.).expect("unit line")),
            map_curve,
        )
        .expect("mapped line");
        let s_mapped = LoftSection {
            curve: Curve::Mapped(mapped_line),
            isometry: golf_spaces::Rigid::new(golf_spaces::Isometry3::translation(0., 1., 0.))
                .expect("rigid"),
            range: (0., 1.),
        };
        assert!(
            simpler(&loft_between(s0, s_mapped, false), TOL).is_none(),
            "mapped partner must not override proven NURBS rejection"
        );

        // 1c. Far-from-origin (1e6) NURBS plane check on both sides of tolerance.
        let far = golf_spaces::Rigid::new(golf_spaces::Isometry3::translation(1e6, -1e6, 1e6))
            .expect("far rigid");
        let make_far_nurbs = |dz: f64| LoftSection {
            curve: Curve::Nurbs(
                golf_core::geometry::NurbsCurve::new(
                    golf_core::nurbs::Spline::bezier(vec![
                        Point3::new(0., 0., 0.),
                        Point3::new(0.5, 0., dz),
                        Point3::new(1., 0., 0.),
                    ])
                    .expect("bezier"),
                )
                .expect("valid nurbs"),
            ),
            isometry: far,
            range: (0., 1.),
        };
        let far_line = LoftSection {
            curve: Curve::Line(Line::new(1.).expect("line")),
            isometry: golf_spaces::Rigid::new(golf_spaces::Isometry3::translation(
                1e6,
                -1e6 + 1.,
                1e6,
            ))
            .expect("rigid"),
            range: (0., 1.),
        };
        assert!(
            simpler(
                &loft_between(make_far_nurbs(0.5 * TOL), far_line.clone(), false),
                TOL
            )
            .is_some_and(|(s, _, e)| matches!(s, Surface::Plane(_)) && e.is_proven())
        );
        assert!(
            simpler(
                &loft_between(make_far_nurbs(5. * TOL), far_line, false),
                TOL
            )
            .is_none()
        );

        // 2. Wrapped planar closed NURBS (shifted range [1.5, 5.5] across seam 4.0) lofted to a
        // concentric planar circle in z = 0 -> accepted as proven Plane!
        let closed_knots =
            golf_core::nurbs::KnotVector::new(vec![-1., 0., 1., 2., 3., 4., 5., 6.], 2, true)
                .expect("closed knots");
        let closed_nurbs = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                closed_knots,
                vec![
                    Point3::new(2., 0., 0.),
                    Point3::new(2., 2., 0.),
                    Point3::new(-2., 2., 0.),
                    Point3::new(-2., -2., 0.),
                    Point3::new(2., -2., 0.),
                ],
                None,
            )
            .expect("closed planar nurbs"),
        )
        .expect("valid closed nurbs");
        let per = closed_nurbs.period().expect("closed period");
        let wrapped = LoftSection {
            curve: Curve::Nurbs(closed_nurbs),
            isometry: golf_spaces::Rigid::IDENTITY,
            range: (1.5, 1.5 + per),
        };
        let inner = LoftSection {
            curve: Curve::Circle(Circle::full(0.5).expect("inner circle")),
            isometry: golf_spaces::Rigid::IDENTITY,
            range: (0., core::f64::consts::TAU * 0.5),
        };
        let (surf, _, err) = simpler(&loft_between(wrapped, inner, true), TOL)
            .expect("wrapped planar closed NURBS simplifies to plane");
        assert!(matches!(surf, Surface::Plane(_)));
        assert!(err.is_proven() && err.bound() <= TOL);
    }

    #[test]
    fn extent_of_a_circle_and_a_spline_is_within_its_slack_of_their_exact_boxes() {
        let circle = LoftSection {
            curve: Curve::Circle(Circle::full(2.).expect("circle")),
            isometry: golf_spaces::Rigid::new(golf_spaces::Isometry3::translation(1., 1., 0.))
                .expect("rigid"),
            range: (0., core::f64::consts::TAU * 2.),
        };
        // The curve of x = 2t, y = 2t(1 - t) has its extremes at x = 0 and 2 and y = 0 and 1 / 2.
        let arch = LoftSection {
            curve: Curve::Nurbs(
                golf_core::geometry::NurbsCurve::new(
                    golf_core::nurbs::Spline::bezier(vec![
                        Point3::new(0., 0., 0.),
                        Point3::new(1., 1., 0.),
                        Point3::new(2., 0., 0.),
                    ])
                    .expect("bezier"),
                )
                .expect("valid nurbs"),
            ),
            isometry: golf_spaces::Rigid::IDENTITY,
            range: (0., 1.),
        };
        for (section, centre, diagonal) in [
            (circle, Point3::new(1., 1., 0.), 4. * 2f64.sqrt()),
            (arch, Point3::new(1., 0.25, 0.), real::hypot(2., 0.5)),
        ] {
            let extent = Extent::of([&section].into_iter()).expect("proven bounds");
            let slack = extent.slack + ROUNDING;
            assert!((extent.centre - centre).length() <= 3f64.sqrt() * slack);
            assert!((extent.diagonal - diagonal).abs() <= 2. * 3f64.sqrt() * slack);
        }
    }
}
