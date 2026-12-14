/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Integrals over a face's parameters, by Green's theorem: with `G(u, v)` the integral of `f` along
//! `u` from the lowest `u` of the face, the integral over the face is the integral of `G dv` round
//! its loops.
//!
//! The boundary is cut into pieces along which `G dv` is smooth, and the pieces whose error is
//! largest are halved until the whole is within the agreement asked for. `G` itself is a fixed
//! rule on a grid of `u` that does not move with `v`, so that it is as smooth as `f` between the
//! grid's lines, which the pieces are also cut at.

use std::cell::RefCell;
use std::collections::BinaryHeap;

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use itertools::Itertools;

use super::CoedgeKind;
use super::Domain;
use super::Limit;
use crate::geometry::Curve;
use crate::geometry::Map;
use crate::geometry::Pcurve;
use crate::geometry::RowU;
use crate::geometry::Surface;
use crate::geometry::SurfaceRow;
use crate::geometry::UVmm;
use crate::geometry::Umm;

/// Cells of the inner rule's grid across the width of the face's parameters, on a surface other
/// than a plane.
const INNER_CELLS: usize = 16;
/// The tightest agreement integrated from coarse starting pieces: [`COARSE_INNER_CELLS`] cells, and
/// pcurves cut only where they may turn sharply.
const COARSE_AGREEMENT: f64 = 1e-6;
/// Cells of the inner rule's grid, on a surface other than a plane, at a coarse agreement.
const COARSE_INNER_CELLS: usize = 4;
/// How many times the agreement a running sum of the pieces' errors must come within before they
/// are summed afresh to decide.
const NEAR_AGREEMENT: f64 = 2.;
/// The most halvings of the boundary's pieces.
const MOST_HALVINGS: usize = 4096;
/// The share of its last low an error must fall to for halving to count as lowering it.
const FLOOR_DROP: f64 = 0.5;
/// Pieces beyond twice those at the error's last low after which halving stops, as it no longer
/// lowers the error, which rounding then holds up.
const FLOOR_PIECES: usize = 64;
/// Steps along a piece when looking for where it crosses a line of `u` or `v`.
const CROSSING_STEPS: usize = 16;
/// Halvings of a step when placing a crossing.
const HALVINGS: usize = 52;

/// The nodes of the Kronrod rule of 15 points on [-1, 1], from the outermost to the middle; those
/// at odd places are the nodes of the Gauss rule of 7.
const KRONROD_NODES: [f64; 8] = [
    0.991_455_371_120_812_6,
    0.949_107_912_342_758_5,
    0.864_864_423_359_769_1,
    0.741_531_185_599_394_4,
    0.586_087_235_467_691_1,
    0.405_845_151_377_397_2,
    0.207_784_955_007_898_5,
    0.,
];
const KRONROD_WEIGHTS: [f64; 8] = [
    0.022_935_322_010_529_22,
    0.063_092_092_629_978_55,
    0.104_790_010_322_250_2,
    0.140_653_259_715_525_9,
    0.169_004_726_639_267_9,
    0.190_350_578_064_785_4,
    0.204_432_940_075_298_9,
    0.209_482_141_084_727_8,
];
/// The weights of the Gauss rule of 7 points, at `KRONROD_NODES[1]`, `[3]`, `[5]` and `[7]`.
const GAUSS_WEIGHTS: [f64; 4] = [
    0.129_484_966_168_869_7,
    0.279_705_391_489_276_7,
    0.381_830_050_505_118_9,
    0.417_959_183_673_469_4,
];

/// The nodes and weights of the Gauss–Legendre rule of 4 points on [0, 1].
fn gauss_4() -> [(f64, f64); 4] {
    let a = (3. / 7. - 2. / 7. * (6f64 / 5.).sqrt()).sqrt();
    let b = (3. / 7. + 2. / 7. * (6f64 / 5.).sqrt()).sqrt();
    let wa = (18. + 30f64.sqrt()) / 36.;
    let wb = (18. - 30f64.sqrt()) / 36.;
    [(-b, wb), (-a, wa), (a, wa), (b, wb)].map(|(x, w)| ((x + 1.) / 2., w / 2.))
}

/// An integral of `K` components over a face's parameters.
pub(super) struct Integral<const K: usize> {
    pub(super) value: [f64; K],
    /// Each component's estimated error: the boundary rule's and the inner rule's.
    pub(super) error: [f64; K],
    /// Whether every component's boundary rule error came within the agreement before halving ran
    /// out or stopped lowering it, and every value and error is finite.
    pub(super) converged: bool,
    /// Whether the loops run clockwise in the parameters, so that every component was turned.
    pub(super) turned: bool,
}

/// The integral of `f` over the face's parameters, each component's estimated error within `agree`
/// of the size of its terms unless halving runs out or stops lowering it. `f` takes a point's
/// parameters and the surface's point and first derivatives there, and gives each component's value
/// and its size: the size of what the value is made from, which a value that cancels to nothing, as
/// a plane's share of a volume can, is judged against. `f`'s first component must be positive, as
/// an area is: its sign says which way round the loops run, and every component is turned to match.
/// On a plane `f` must be a polynomial of degree at most 7 along `u`, as the inner rule there is
/// one step of four points. A gap along `v` between consecutive pcurves of a loop is closed by a
/// line. At [`COARSE_AGREEMENT`] or looser, the pieces start coarse and are halved where their
/// errors need it.
pub(super) fn integrate<const K: usize>(
    surface: &Surface,
    domain: &Domain,
    agree: f64,
    f: impl Fn(UVmm, Point3, [Vector3; 2]) -> ([f64; K], [f64; K]),
) -> Integral<K> {
    let Some((lo, hi)) = domain.parameter_box() else {
        return Integral {
            value: [0.; K],
            error: [0.; K],
            converged: true,
            turned: false,
        };
    };
    let coarse = agree >= COARSE_AGREEMENT;
    let knots = knot_lines(surface, lo, hi);
    // The inner rule's grid along `u`: the surface's knots, and on a curved surface even cells.
    let mut grid = vec![lo.x, hi.x];
    grid.extend(knots[0].iter().filter(|&&k| k > lo.x && k < hi.x));
    if !matches!(surface, Surface::Plane(_)) {
        let width = hi.x - lo.x;
        let cells = match coarse {
            true => COARSE_INNER_CELLS,
            false => INNER_CELLS,
        };
        grid.extend((1..cells).map(|k| lo.x + width * k as f64 / cells as f64));
    }
    grid.sort_by(f64::total_cmp);
    grid.dedup();
    let keep = matches!(surface, Surface::Nurbs(_) | Surface::Revolution(_));
    let inner = Inner::new(surface, &grid, &f, keep);
    // Lines across which `G dv` is not smooth: the grid's lines of `u`, the surface's knots of `v`,
    // and the lines the surface collapses along.
    let mut lines = [grid.clone(), knots[1].clone()];
    for c in domain.loops.iter().flat_map(|l| &l.coedges) {
        if let CoedgeKind::Limit(Limit::Singularity { axis, at }) = c.kind {
            lines[axis].push(at);
        }
    }
    let mut heap = BinaryHeap::new();
    let mut pieces = Vec::new();
    for c in domain.loops.iter().flat_map(|l| &l.coedges) {
        let (from, to) = c.ends();
        for (a, b) in smooth_spans(&c.pcurve, (from.0, to.0), &lines, coarse) {
            pieces.push(BoundaryPiece::new(&c.pcurve, a, b, &inner));
        }
    }
    let closing = closing_lines(domain);
    for line in &closing {
        for (a, b) in smooth_spans(line, (0., line.span()), &lines, false) {
            pieces.push(BoundaryPiece::new(line, a, b, &inner));
        }
    }
    let total = |pieces: &[BoundaryPiece<K>]| {
        let mut value = [0.; K];
        let mut size = [0.; K];
        let mut error = [0.; K];
        for p in pieces {
            for i in 0..K {
                value[i] += p.value[i];
                size[i] += p.size[i];
                error[i] += p.error[i];
            }
        }
        (value, size, error)
    };
    // The scale each component's error is measured against: the size of its terms, or its value
    // where larger, so that one whose terms cancel, as a volume's can, is not held to its own small
    // value.
    let (value, size, mut error) = total(&pieces);
    let scale: [f64; K] =
        std::array::from_fn(|i| size[i].max(value[i].abs()).max(f64::MIN_POSITIVE));
    for (at, p) in pieces.iter().enumerate() {
        heap.push(Worst(p.worst(&scale), at));
    }
    // The inner rule's error, from the starting pieces, before halving adds more.
    let inner_error = match surface {
        Surface::Plane(_) => [0.; K],
        _ => inner_error(&inner, &pieces),
    };
    let most = pieces.len() + MOST_HALVINGS;
    let mut converged = false;
    // The worst share of the agreement reached at the error's last low, and the pieces then.
    let mut low = (f64::INFINITY, pieces.len());
    loop {
        // The errors are kept as a running sum, and summed afresh to decide where that is near
        // the agreement.
        let near = (0..K).all(|i| error[i] <= NEAR_AGREEMENT * agree * scale[i]);
        if near {
            error = total(&pieces).2;
            if (0..K).all(|i| error[i] <= agree * scale[i]) {
                converged = true;
                break;
            }
        }
        if pieces.len() >= most {
            break;
        }
        let share = (0..K)
            .map(|i| error[i] / (agree * scale[i]))
            .fold(0., f64::max);
        if share < FLOOR_DROP * low.0 {
            low = (share, pieces.len());
        } else if pieces.len() >= 2 * low.1 + FLOOR_PIECES {
            break;
        }
        let Some(Worst(_, at)) = heap.pop() else {
            break;
        };
        let piece = &pieces[at];
        let (pcurve, a, b) = (piece.pcurve, piece.from, piece.to);
        let middle = (a + b) / 2.;
        let old = piece.error;
        pieces[at] = BoundaryPiece::new(pcurve, a, middle, &inner);
        heap.push(Worst(pieces[at].worst(&scale), at));
        pieces.push(BoundaryPiece::new(pcurve, middle, b, &inner));
        let last = pieces.len() - 1;
        heap.push(Worst(pieces[last].worst(&scale), last));
        for i in 0..K {
            error[i] += pieces[at].error[i] + pieces[last].error[i] - old[i];
        }
    }
    let (value, _, error) = total(&pieces);
    let turned = value[0] < 0.;
    let value = match turned {
        true => value.map(|x| -x),
        false => value,
    };
    let error = std::array::from_fn(|i| error[i] + inner_error[i]);
    // Finite pieces can still overflow when summed.
    let finite = value.iter().chain(&error).all(|x| x.is_finite());
    Integral {
        value,
        error,
        converged: converged && finite,
        turned,
    }
}

/// The inner rule's error, estimated for each pcurve's run of pieces from the difference, at the
/// run's middle, between the rule on its grid and on that grid with every cell halved, times how
/// far the run goes along `v`.
fn inner_error<F, const K: usize>(inner: &Inner<'_, F>, pieces: &[BoundaryPiece<'_, K>]) -> [f64; K]
where
    F: Fn(UVmm, Point3, [Vector3; 2]) -> ([f64; K], [f64; K]),
{
    let grid = inner
        .grid
        .iter()
        .tuple_windows()
        .flat_map(|(&a, &b)| [a, (a + b) / 2.])
        .chain(inner.grid.last().copied())
        .collect::<Vec<_>>();
    let fine = Inner::new(inner.surface, &grid, inner.f, false);
    pieces
        .chunk_by(|a, b| std::ptr::eq(a.pcurve, b.pcurve))
        .fold([0.; K], |mut sum, run| {
            let (first, last) = (&run[0], &run[run.len() - 1]);
            let p = first.pcurve.point(Umm((first.from + last.to) / 2.)).0;
            let travel = run.iter().map(|piece| piece.travel).sum::<f64>();
            let (coarse, _) = inner.at(p.x, p.y);
            let (fine, _) = fine.at(p.x, p.y);
            for i in 0..K {
                sum[i] += (coarse[i] - fine[i]).abs() * travel;
            }
            sum
        })
}

/// Straight pcurves across the gaps along `v` between the end of each pcurve and the start of the
/// next in its loop. A horizontal segment contributes zero to the integral.
fn closing_lines(domain: &Domain) -> Vec<Pcurve> {
    domain
        .loops
        .iter()
        .flat_map(|l| l.coedges.iter().circular_tuple_windows())
        .filter_map(|(c, next)| {
            let end = c.pcurve.point(c.ends().1).0;
            let start = next.pcurve.point(next.ends().0).0;
            if start.y == end.y {
                return None;
            }
            let (line, isometry) = crate::geometry::Line::between(&end, &start).ok()?;
            Some(Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).ok()?,
            ))
        })
        .collect()
}

/// The `u` of a loft at each knot of its NURBS sections: each section's knots inside its range, at
/// the same share of the loft's `u` from 0 to its length.
fn loft_knots(loft: &crate::geometry::Loft) -> Vec<f64> {
    let length = loft.length();
    let mut lines = loft
        .sections()
        .iter()
        .filter_map(|s| match &s.curve {
            crate::geometry::Curve::Nurbs(n) => Some((
                n.spline().knots().breakpoints().collect_vec(),
                n.period(),
                s.range,
            )),
            _ => None,
        })
        .flat_map(|(knots, period, (a, b))| {
            let (lo, hi) = (a.min(b), a.max(b));
            // A range of a closed curve can run past its period: its knots repeat every period.
            knots
                .into_iter()
                .flat_map(move |t| match period {
                    Some(p) if p > 0. => {
                        let first = ((lo - t) / p).floor() as i64;
                        let last = ((hi - t) / p).ceil() as i64;
                        (first..=last).map(|m| t + m as f64 * p).collect_vec()
                    }
                    _ => vec![t],
                })
                .filter(move |&t| lo < t && t < hi)
                .map(move |t| length * (t - a) / (b - a))
        })
        .collect_vec();
    lines.sort_by(f64::total_cmp);
    lines.dedup();
    lines
}

/// The surface's knots along `u` and along `v`, where it has any: a loft's are its sections' knots.
/// Along a periodic parameter they are shifted by every whole period that puts them in the box from
/// `lo` to `hi`, as the surface wraps there.
fn knot_lines(surface: &Surface, lo: Point2, hi: Point2) -> [Vec<f64>; 2] {
    let breakpoints = |knots: &crate::nurbs::KnotVector| knots.breakpoints().collect_vec();
    let lines = match surface {
        Surface::Nurbs(n) => [
            breakpoints(n.spline().u_knots()),
            breakpoints(n.spline().v_knots()),
        ],
        Surface::Extrusion(e) => match e.section() {
            crate::geometry::Curve::Nurbs(n) => [breakpoints(n.spline().knots()), Vec::new()],
            _ => Default::default(),
        },
        Surface::Revolution(r) => match r.profile() {
            crate::geometry::Curve::Nurbs(n) => [Vec::new(), breakpoints(n.spline().knots())],
            _ => Default::default(),
        },
        Surface::Loft(loft) => [loft_knots(loft), Vec::new()],
        _ => Default::default(),
    };
    let periods = surface.periods();
    let [u, v] = lines;
    [(u, 0), (v, 1)].map(|(lines, axis)| {
        let (lo, hi) = (lo[axis], hi[axis]);
        let Some(period) = periods[axis] else {
            return lines;
        };
        lines
            .into_iter()
            .flat_map(|k| {
                let first = ((lo - k) / period).ceil() as i64;
                let last = ((hi - k) / period).floor() as i64;
                (first..=last).map(move |shift| k + shift as f64 * period)
            })
            .collect()
    })
}

/// The integral of `f` along `u` from the grid's start to `u`, at `v`: the whole cells below `u`,
/// and the part of the cell holding it, each by the rule.
struct Inner<'a, F> {
    surface: &'a Surface,
    grid: &'a [f64],
    rule: [(f64, f64); 4],
    f: &'a F,
    /// The surface along `u`, moved to each `v` asked for.
    row: RefCell<SurfaceRow<'a>>,
    /// The rule's points in each whole cell of the grid, prepared for rows, or none.
    kept: Vec<RowU>,
}

impl<'a, F> Inner<'a, F> {
    /// The rule on `grid` over `surface`, with the points of its whole cells prepared for rows
    /// where `keep`.
    fn new(surface: &'a Surface, grid: &'a [f64], f: &'a F, keep: bool) -> Self {
        let rule = gauss_4();
        let kept = match keep {
            true => grid
                .iter()
                .tuple_windows()
                .flat_map(|(&a, &b)| rule.map(|(x, _)| surface.row_u(a + (b - a) * x)))
                .collect(),
            false => Vec::new(),
        };
        Self {
            surface,
            grid,
            rule,
            f,
            // At any `v`, as `at` moves it first.
            row: RefCell::new(surface.row(0.)),
            kept,
        }
    }

    /// The integral, and the integral of each term's size.
    fn at<const K: usize>(&self, u: f64, v: f64) -> ([f64; K], [f64; K])
    where
        F: Fn(UVmm, Point3, [Vector3; 2]) -> ([f64; K], [f64; K]),
    {
        let mut row = self.row.borrow_mut();
        row.move_to(v);
        let (mut sum, mut size) = ([0.; K], [0.; K]);
        // The cell from `a` to `b`, and the grid's cell it is, if it is a whole one.
        let mut add = |a: f64, b: f64, cell: Option<usize>| {
            let step = b - a;
            for (k, &(x, w)) in self.rule.iter().enumerate() {
                let at = a + step * x;
                let kept = cell.and_then(|c| self.kept.get(c * self.rule.len() + k));
                let (p, derivatives) = match kept {
                    Some(prepared) => row.point_and_derivatives_with(prepared),
                    None => row.point_and_derivatives(at),
                };
                let (values, sizes) = (self.f)(UVmm::new(at, v), p, derivatives);
                for i in 0..K {
                    sum[i] += values[i] * w * step;
                    size[i] += (sizes[i] * w * step).abs();
                }
            }
        };
        let start = self.grid[0];
        match u < start {
            // Below the grid, as a pcurve between the samples its box was taken from can be.
            true => add(start, u, None),
            false => {
                let mut a = start;
                for (c, &b) in self.grid[1..].iter().enumerate() {
                    if b >= u {
                        break;
                    }
                    add(a, b, Some(c));
                    a = b;
                }
                add(a, u, None);
            }
        }
        (sum, size)
    }
}

/// A piece of a coedge's pcurve, from `from` to `to`, with its integral of `G dv` by the Kronrod
/// rule, the integral of its terms' sizes, and its error: how far the Gauss rule's is from it.
struct BoundaryPiece<'a, const K: usize> {
    pcurve: &'a Pcurve,
    from: f64,
    to: f64,
    value: [f64; K],
    size: [f64; K],
    error: [f64; K],
    /// The integral of `|dv|` along the piece, by the Kronrod rule.
    travel: f64,
}

impl<'a, const K: usize> BoundaryPiece<'a, K> {
    fn new<F: Fn(UVmm, Point3, [Vector3; 2]) -> ([f64; K], [f64; K])>(
        pcurve: &'a Pcurve,
        from: f64,
        to: f64,
        inner: &Inner<'_, F>,
    ) -> Self {
        let (middle, half) = ((from + to) / 2., (to - from) / 2.);
        let (mut kronrod, mut gauss, mut size) = ([0.; K], [0.; K], [0.; K]);
        let mut travel = 0.;
        let mut add = |x: f64, kronrod_weight: f64, gauss_weight: f64| {
            let t = Umm(middle + half * x);
            let p = pcurve.point(t).0;
            let dv = pcurve.tangent(t).y * half;
            travel += (dv * kronrod_weight).abs();
            if dv == 0. {
                return;
            }
            let (values, sizes) = inner.at(p.x, p.y);
            for i in 0..K {
                kronrod[i] += values[i] * dv * kronrod_weight;
                gauss[i] += values[i] * dv * gauss_weight;
                size[i] += sizes[i] * (dv * kronrod_weight).abs();
            }
        };
        for (k, (&x, &w)) in KRONROD_NODES.iter().zip(&KRONROD_WEIGHTS).enumerate() {
            let g = match k % 2 {
                1 => GAUSS_WEIGHTS[k / 2],
                _ => 0.,
            };
            add(x, w, g);
            if x != 0. {
                add(-x, w, g);
            }
        }
        Self {
            pcurve,
            from,
            to,
            value: kronrod,
            size,
            error: std::array::from_fn(|i| (kronrod[i] - gauss[i]).abs()),
            travel,
        }
    }

    /// The piece's largest error against `scale`, for halving the worst first.
    fn worst(&self, scale: &[f64; K]) -> f64 {
        (0..K).map(|i| self.error[i] / scale[i]).fold(0., f64::max)
    }
}

/// A piece's place in the queue by its error, the worst first.
struct Worst(f64, usize);

impl PartialEq for Worst {
    fn eq(&self, other: &Self) -> bool {
        self.0.total_cmp(&other.0).is_eq()
    }
}

impl Eq for Worst {}

impl PartialOrd for Worst {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Worst {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0).then(other.1.cmp(&self.1))
    }
}

/// The spans of `pcurve` over `range`, in the direction it runs, along which it is smooth and
/// crosses none of `lines`: lines of `u` first and of `v` second. A NURBS is cut at its knots, a
/// polyline at its corners, and a mapped or coordinate curve at its maps' breaks. Where `coarse`, a
/// NURBS is cut only at knots repeated as often as its degree, and maps' breaks are not cut.
fn smooth_spans(
    pcurve: &Pcurve,
    range: (f64, f64),
    lines: &[Vec<f64>; 2],
    coarse: bool,
) -> Vec<(f64, f64)> {
    let (from, to) = range;
    let (lo, hi) = (from.min(to), from.max(to));
    if hi <= lo {
        return Vec::new();
    }
    let origin = pcurve.origin();
    let (local_lo, local_hi) = (lo - origin, hi - origin);
    let mut cuts = vec![lo, hi];
    match pcurve.curve() {
        Curve::Nurbs(n) => {
            let knots = n.spline().knots();
            let repeats = match coarse {
                true => knots.degree(),
                false => 1,
            };
            let distinct = knots
                .knots()
                .iter()
                .dedup_with_count()
                .filter(|&(count, _)| count >= repeats)
                .map(|(_, &t)| t);
            match n.period() {
                Some(period) if period.is_finite() && period > 0. => {
                    cuts.extend(distinct.flat_map(|k| {
                        let first = ((local_lo - k) / period).floor() as i64;
                        let last = ((local_hi - k) / period).ceil() as i64;
                        (first..=last)
                            .map(move |turn| origin + k + turn as f64 * period)
                            .filter(move |&u| u > lo && u < hi)
                    }));
                }
                _ => cuts.extend(distinct.map(|t| origin + t).filter(|&u| u > lo && u < hi)),
            }
        }
        Curve::Polyline(l) => cuts.extend(
            l.corners()
                .iter()
                .map(|&t| origin + t)
                .filter(|&u| u > lo && u < hi),
        ),
        Curve::Mapped(m) if !coarse => cuts.extend(
            m.map()
                .breaks()
                .map(|t| origin + t)
                .filter(|&u| u > lo && u < hi),
        ),
        Curve::Coordinates(c) if !coarse => cuts.extend(
            c.maps()
                .iter()
                .flat_map(Map::breaks)
                .map(|t| origin + t)
                .filter(|&u| u > lo && u < hi),
        ),
        _ => {}
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let at = |t: f64| pcurve.point(Umm(t)).0;
    let mut crossings = Vec::new();
    for pair in cuts.windows(2) {
        let step = (pair[1] - pair[0]) / CROSSING_STEPS as f64;
        let mut pa = at(pair[0]);
        for k in 0..CROSSING_STEPS {
            let (a, b) = (pair[0] + step * k as f64, pair[0] + step * (k + 1) as f64);
            let pb = at(b);
            for (axis, values) in lines.iter().enumerate() {
                for &line in values {
                    crossings.extend(crossing(&at, (a, b), (pa, pb), axis, line));
                }
            }
            pa = pb;
        }
    }
    cuts.extend(crossings);
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let spans = cuts.windows(2).map(|w| (w[0], w[1]));
    match to < from {
        true => spans.rev().map(|(a, b)| (b, a)).collect(),
        false => spans.collect(),
    }
}

/// Where in `(a, b]` the pcurve crosses `line` along `axis`: `b` where it reaches the line there
/// from off it, and otherwise where its ends are either side of it.
fn crossing(
    at: &impl Fn(f64) -> Point2,
    (a, b): (f64, f64),
    (pa, pb): (Point2, Point2),
    axis: usize,
    line: f64,
) -> Option<f64> {
    let (sa, sb) = (pa[axis] - line, pb[axis] - line);
    if sb == 0. && sa != 0. {
        return Some(b);
    }
    if sa * sb >= 0. {
        return None;
    }
    let (mut x, mut y) = (a, b);
    for _ in 0..HALVINGS {
        let m = (x + y) / 2.;
        if m == x || m == y {
            break;
        }
        match (at(m)[axis] - line) * sa > 0. {
            true => x = m,
            false => y = m,
        }
    }
    Some((x + y) / 2.)
}

#[cfg(test)]
mod tests {
    use golf_spaces::real;

    use super::*;

    #[test]
    fn a_lofts_knot_lines_are_its_nurbs_sections_knots_at_their_share_of_its_length() {
        // A quadratic in three pieces, joined by double knots at a third and two thirds, run from
        // 0.25 to 1 of its parameters: the knots inside are at 1/9 and 5/9 of the way along.
        let points = (0..7)
            .map(|k| Vector3::new(k as f64, (k % 2) as f64, 0.))
            .collect::<Vec<_>>();
        let knots = crate::nurbs::KnotVector::new(
            vec![0., 0., 0., 1. / 3., 1. / 3., 2. / 3., 2. / 3., 1., 1., 1.],
            2,
            false,
        )
        .expect("knots of a quadratic");
        let curve = crate::geometry::NurbsCurve::new(
            crate::nurbs::Spline::new(knots, points, None).expect("a quadratic"),
        )
        .expect("a NURBS curve");
        let section = |z: f64| crate::geometry::LoftSection {
            curve: crate::geometry::Curve::Nurbs(curve.clone()),
            isometry: golf_spaces::Rigid::new(golf_spaces::Isometry3::from_translation(
                Vector3::Z * z,
            ))
            .expect("a translation"),
            range: (0.25, 1.),
        };
        let loft = crate::geometry::Loft::new(
            vec![section(0.), section(1.)],
            vec![0., 1.],
            9.,
            false,
            None,
        )
        .expect("a loft");
        let [u, v] = knot_lines(&Surface::Loft(Box::new(loft)), Point2::ZERO, Point2::ONE);
        let want = [1., 5.];
        assert_eq!(u.len(), want.len(), "{u:?}");
        for (found, want) in u.iter().zip(want) {
            assert!(
                (found - want).abs() <= golf_spaces::rounding::of(9.),
                "{u:?}"
            );
        }
        assert!(v.is_empty());
    }

    #[test]
    fn a_closed_lofts_knot_lines_repeat_past_the_period_of_its_sections() {
        // A closed quadratic with a knot at each whole parameter, period 4, run from 3.5 to 5.5:
        // past 4 it is back at its start, so its knots at 4 and 5 are inside, at a quarter and
        // three quarters of the way along.
        let points =
            [(1., 0.), (0., 2.), (-1., 1.), (-1., -1.)].map(|(x, y)| Vector3::new(x, y, 0.));
        let knots = crate::nurbs::KnotVector::new((0..9).map(f64::from).collect(), 2, true)
            .expect("knots in order");
        let curve = crate::geometry::NurbsCurve::new(
            crate::nurbs::Spline::new(
                knots,
                points.iter().chain(&points[..2]).copied().collect(),
                None,
            )
            .expect("a closed quadratic"),
        )
        .expect("a NURBS curve");
        assert_eq!(curve.period(), Some(4.));
        let section = |z: f64| crate::geometry::LoftSection {
            curve: crate::geometry::Curve::Nurbs(curve.clone()),
            isometry: golf_spaces::Rigid::new(golf_spaces::Isometry3::from_translation(
                Vector3::Z * z,
            ))
            .expect("a translation"),
            range: (3.5, 5.5),
        };
        let loft = crate::geometry::Loft::new(
            vec![section(0.), section(1.)],
            vec![0., 1.],
            8.,
            false,
            None,
        )
        .expect("a loft");
        let [u, _] = knot_lines(&Surface::Loft(Box::new(loft)), Point2::ZERO, Point2::ONE);
        assert_eq!(u.len(), 2, "{u:?}");
        for (found, want) in u.iter().zip([2., 6.]) {
            assert!(
                (found - want).abs() <= golf_spaces::rounding::of(8.),
                "{u:?}"
            );
        }
    }

    #[test]
    fn the_kronrod_and_gauss_rules_integrate_polynomials_of_their_degree_exactly() {
        // Kronrod's 15 points are exact to degree 22 and Gauss's 7 to degree 13, over [-1, 1].
        let integral = |weights: &dyn Fn(usize) -> f64, degree: i32| {
            KRONROD_NODES
                .iter()
                .enumerate()
                .map(|(k, &x)| {
                    let w = weights(k);
                    match x == 0. {
                        true => w * x.powi(degree),
                        false => w * (x.powi(degree) + (-x).powi(degree)),
                    }
                })
                .sum::<f64>()
        };
        let kronrod = |k: usize| KRONROD_WEIGHTS[k];
        let gauss = |k: usize| match k % 2 {
            1 => GAUSS_WEIGHTS[k / 2],
            _ => 0.,
        };
        for degree in (0..=22).step_by(2) {
            let exact = 2. / (degree + 1) as f64;
            assert!(
                (integral(&kronrod, degree) - exact).abs() <= RULE_ROUNDING,
                "{degree}"
            );
            if degree <= 13 {
                assert!(
                    (integral(&gauss, degree) - exact).abs() <= RULE_ROUNDING,
                    "{degree}"
                );
            }
        }
    }

    /// How near a rule's sum may be to the exact integral of a polynomial it is exact for.
    const RULE_ROUNDING: f64 = 1e-15;

    /// A unit square, one line pcurve a side.
    fn square() -> Domain {
        let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)];
        sides(
            &(0..4)
                .map(|i| [corners[i], corners[(i + 1) % 4]])
                .collect_vec(),
        )
    }

    /// One loop of line pcurves, each from its first point to its second.
    fn sides(ends: &[[(f64, f64); 2]]) -> Domain {
        let coedges = ends
            .iter()
            .enumerate()
            .map(|(i, &[a, b])| {
                let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
                let (line, isometry) = crate::geometry::Line::between(&a, &b).expect("apart");
                super::super::DomainCoedge {
                    kind: CoedgeKind::Edge {
                        edge: super::super::EdgeId(i as u64),
                        reversed: false,
                        range: None,
                    },
                    pcurve: Pcurve::new(
                        Curve::Line(line),
                        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
                    ),
                    start: super::super::DomainCovertex {
                        uv: a,
                        vertex: None,
                    },
                }
            })
            .collect();
        Domain::new(vec![super::super::DomainLoop {
            kind: super::super::LoopKind::Outer,
            coedges,
        }])
    }

    #[test]
    fn a_gap_along_v_between_consecutive_pcurves_is_closed() {
        // A gap on the right side closes along the missing side of the square.
        for gap in [0., 256. * f64::EPSILON, 0.1] {
            let domain = sides(&[
                [(0., 0.), (1., 0.)],
                [(1., 0.), (1., 1. - gap)],
                [(1., 1.), (0., 1.)],
                [(0., 1.), (0., 0.)],
            ]);
            let integral = integrate(
                &Surface::Plane(crate::geometry::Plane),
                &domain,
                crate::geometry::MEASURE_AGREEMENT,
                |_, _, _| ([1.], [1.]),
            );
            assert!(integral.converged);
            assert!(
                (integral.value[0] - 1.).abs() <= RULE_ROUNDING,
                "gap {gap}: {:?}",
                integral.value
            );
        }
    }

    #[test]
    fn the_inner_rule_s_error_is_estimated() {
        // Waves along `u` too short for the inner rule's sixteen cells to follow exactly, on a
        // surface other than a plane, where the inner rule is not exact.
        const WAVES: f64 = 40.;
        /// How far, as a share of the actual error, the estimate may be from it.
        const ESTIMATE_SPREAD: f64 = 0.1;
        let surface =
            Surface::Cylinder(crate::geometry::Cylinder::new(1.).expect("the radius is positive"));
        let integral = integrate(
            &surface,
            &square(),
            crate::geometry::MEASURE_AGREEMENT,
            |uv, _, _| ([1. + real::cos(WAVES * uv.u())], [1.]),
        );
        let exact = 1. + real::sin(WAVES) / WAVES;
        let actual = (integral.value[0] - exact).abs();
        assert!(
            (integral.error[0] - actual).abs() <= ESTIMATE_SPREAD * actual,
            "{} against {actual}",
            integral.error[0]
        );
    }

    #[test]
    fn an_integral_whose_halving_stops_lowering_the_error_stops_and_says_so() {
        // `f` is 1 with noise, as rounding gives, too large for the agreement: halving a piece
        // does not lower its rules' difference.
        const NOISE: f64 = 1e-8;
        /// A golden value: it changes with the rules for halving.
        const GOLDEN_EVALUATIONS: usize = 8280;
        let evaluations = std::cell::Cell::new(0);
        let f = |uv: UVmm, _, _| {
            evaluations.set(evaluations.get() + 1);
            let bits = uv.v().to_bits().wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let value = 1. + NOISE * ((bits >> 11) as f64 / (1u64 << 53) as f64 - 0.5);
            ([value], [value])
        };
        let integral = integrate(
            &Surface::Plane(crate::geometry::Plane),
            &square(),
            crate::geometry::MEASURE_AGREEMENT,
            f,
        );
        assert!(!integral.converged);
        assert_eq!(evaluations.get(), GOLDEN_EVALUATIONS);
    }

    #[test]
    fn an_integral_comes_within_the_agreement_asked_for() {
        // A narrow peak along a line across the square, which the pieces must be halved to follow.
        const WIDTH: f64 = 0.01;
        let f = |uv: UVmm, _, _| {
            let off = uv.v() - 0.3;
            let value = 1. / (off * off + WIDTH * WIDTH);
            ([value], [value])
        };
        let exact = (real::atan(0.7 / WIDTH) + real::atan(0.3 / WIDTH)) / WIDTH;
        for agree in [1e-4, 1e-10] {
            let integral = integrate(&Surface::Plane(crate::geometry::Plane), &square(), agree, f);
            assert!(integral.converged, "{agree}");
            assert!(
                (integral.value[0] - exact).abs() <= agree * exact,
                "{agree}: {:?}",
                integral.value
            );
        }
    }

    #[test]
    fn finite_boundary_pieces_do_not_hide_overflow_in_the_total() {
        let domain = Domain::new((0..4).flat_map(|_| square().loops).collect());
        let integral = integrate(
            &Surface::Plane(crate::geometry::Plane),
            &domain,
            crate::geometry::MEASURE_AGREEMENT,
            |_, _, _| ([f64::MAX / 2.], [f64::MAX / 2.]),
        );
        assert!(!integral.converged);
    }

    #[test]
    fn shifted_smooth_spans_cut_polyline_mapped_coordinates_and_closed_nurbs_in_edge_frame() {
        const ORIGIN: f64 = 5.;
        let no_lines = [Vec::new(), Vec::new()];
        // Shifted polyline with interior corner at local u = 1 -> edge u = 6.
        let poly = crate::geometry::Polyline::new(vec![
            Point2::new(0., 0.),
            Point2::new(1., 0.),
            Point2::new(1., 1.),
        ])
        .expect("corner polyline");
        let p_poly = Pcurve::at_origin(Curve::Polyline(poly), golf_spaces::Rigid::IDENTITY, ORIGIN)
            .expect("shifted polyline");
        assert_eq!(
            smooth_spans(&p_poly, (ORIGIN, ORIGIN + 2.), &no_lines, false),
            vec![(5., 6.), (6., 7.)]
        );
        // Shifted Mapped curve with interior knot break at local u = 1 -> edge u = 6.
        let map_knots = crate::nurbs::KnotVector::new(vec![0., 0., 1., 2., 2.], 1, false)
            .expect("linear knots");
        let map_curve = crate::nurbs::Spline::new(
            map_knots,
            vec![
                golf_spaces::Vector1::new(0.),
                golf_spaces::Vector1::new(1.),
                golf_spaces::Vector1::new(2.),
            ],
            None,
        )
        .expect("map curve");
        let line = crate::geometry::Line::new(2.).expect("line");
        let mapped =
            crate::geometry::Mapped::new(Curve::Line(line), map_curve.clone()).expect("mapped");
        let p_mapped =
            Pcurve::at_origin(Curve::Mapped(mapped), golf_spaces::Rigid::IDENTITY, ORIGIN)
                .expect("shifted mapped");
        assert_eq!(
            smooth_spans(&p_mapped, (ORIGIN, ORIGIN + 2.), &no_lines, false),
            vec![(5., 6.), (6., 7.)]
        );
        // Shifted Coordinates curve with interior break at local u = 1 -> edge u = 6.
        let map = Map::nurbs(map_curve).expect("nurbs map");
        let coords = crate::geometry::Coordinates::new(vec![map.clone(), map]).expect("coords");
        let p_coords = Pcurve::at_origin(
            Curve::Coordinates(coords),
            golf_spaces::Rigid::IDENTITY,
            ORIGIN,
        )
        .expect("shifted coords");
        assert_eq!(
            smooth_spans(&p_coords, (ORIGIN, ORIGIN + 2.), &no_lines, false),
            vec![(5., 6.), (6., 7.)]
        );
        // Shifted closed NURBS spanning a wrapped period [5.5, 9.5]
        // (period 4, knots 0, 1, 2, 3, 4).
        let closed_knots =
            crate::nurbs::KnotVector::new(vec![-1., 0., 1., 2., 3., 4., 5.], 1, true)
                .expect("closed linear knots");
        let closed_nurbs = crate::geometry::NurbsCurve::new(
            crate::nurbs::Spline::new(
                closed_knots,
                vec![
                    Point2::new(0., 0.),
                    Point2::new(1., 0.),
                    Point2::new(1., 1.),
                    Point2::new(0., 1.),
                    Point2::new(0., 0.),
                ],
                None,
            )
            .expect("closed nurbs"),
        )
        .expect("wrapped nurbs");
        let p_closed = Pcurve::at_origin(
            Curve::Nurbs(closed_nurbs),
            golf_spaces::Rigid::IDENTITY,
            ORIGIN,
        )
        .expect("shifted closed nurbs");
        assert_eq!(
            smooth_spans(&p_closed, (ORIGIN + 0.5, ORIGIN + 4.5), &no_lines, false),
            vec![(5.5, 6.), (6., 7.), (7., 8.), (8., 9.), (9., 9.5)]
        );
    }
}
