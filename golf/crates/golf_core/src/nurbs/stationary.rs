/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Boxes of a NURBS surface's parameters that hold every point where two equations made from the
//! surface hold together. Each Bézier patch's equations are polynomials in Bernstein form; a part
//! of the patch is dropped where all the coefficients of one of them have one sign, and halved
//! otherwise.

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::nurbs::BezierPatch;
use crate::nurbs::SplineSurface;
use crate::nurbs::bernstein::Bernstein;
use crate::nurbs::bernstein::ProductWeights;
use crate::nurbs::bernstein::basis;
use crate::nurbs::bezier::split_net;

/// The equations [`SplineSurface::stationary_boxes`] finds the solutions of, at a point `S` of the
/// surface, inside the rectangle and along each of its sides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StationaryEquations {
    /// Inside, `(S - p)·S_u = 0` and `(S - p)·S_v = 0`, where `|S - p|` is stationary; along a
    /// side, the derivative of `|S - p|²` along it is zero.
    DistanceTo(Point3),
    /// Inside, `d·S_u = 0` and `d·S_v = 0`; along a side, the derivative of `d·S` along it is
    /// zero.
    Along(Vector3),
    /// Inside, `|S - p| = r` and `(S - p)·S_v = 0`; along a side, `|S - p| = r`.
    DistanceFrom(Point3, f64),
    /// Inside, the derivatives of `n·d` along `u` and along `v` are zero, for the unit normal `n`
    /// along `S_u × S_v`; along a side, its derivative along the side is zero. Both hold where
    /// `S_u × S_v` is zero, and all over a patch whose normal is the same everywhere.
    NormalAlong(Vector3),
    /// Inside, `(S × S_u)·n = 0` and `(S × S_v)·n = 0`, where the angle of `S` about the direction
    /// `n` is stationary; along a side, `(S × S')·n = 0` for the derivative `S'` along it. Both
    /// hold where `S` is along `n`.
    AngleAround(Vector3),
    /// Inside, `across·S = 0` and `(S_u × S_v)·(along × across) = 0`, where `along·S` is
    /// stationary over the points where `across·S` is zero; along a side, `across·S = 0`.
    Directed {
        /// The direction whose component along the surface is stationary.
        along: Vector3,
        /// The normal of the plane through the origin the points must lie on.
        across: Vector3,
    },
}

/// Where [`SplineSurface::stationary_boxes`] found that solutions may be.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StationaryBoxes {
    /// Points where both equations are zero to rounding, each with a rectangle of parameters, low
    /// corner then high, proven to hold no other solution.
    pub single: Vec<(Point2, (Point2, Point2))>,
    /// Rectangles no wider each way than the error of a parameter solved to rounding, neither
    /// proven to hold no solution nor proven to hold one.
    pub unresolved: Vec<(Point2, Point2)>,
    /// Rectangles that may hold any number of solutions: those over which one equation is zero to
    /// rounding, and where `crowded`, the parts left untested.
    pub wide: Vec<(Point2, Point2)>,
    /// Rectangles, some of no width one way, all through which both equations hold to rounding.
    pub held: Vec<(Point2, Point2)>,
    /// For the sides `u = lo`, `u = hi`, `v = lo` and `v = hi` in turn, intervals of the parameter
    /// along the side, together holding every solution on it.
    pub sides: [Vec<(f64, f64)>; 4],
    /// Whether the parts of a patch were crowded: more than 1024 were tested, or over two depths in
    /// a row each had between 1.5 and 2.5 times as many as the one before, as along a curve, with
    /// more than 8 at the last depth. `wide` then holds the parts of the first depth quartered into
    /// more than 8, which hold the parts left untested.
    pub crowded: bool,
}

impl StationaryBoxes {
    /// Calls `settles` with each wide part and the starts to try in it: its middle, and for a
    /// part of `wide` itself also its corners. A part for which it returns `false` is quartered and
    /// each quarter is tried, up to `splits` times. Returns the parts refused after `splits`.
    pub(crate) fn search_wide(
        &self,
        splits: usize,
        mut settles: impl FnMut(Rectangle, &[Point2]) -> bool,
    ) -> Vec<Rectangle> {
        let mut refused = Vec::new();
        let mut parts = self
            .wide
            .iter()
            .map(|&(a, b)| (a, b, 0))
            .collect::<Vec<_>>();
        while let Some((a, b, depth)) = parts.pop() {
            let starts = [
                (a + b) / 2.,
                a,
                b,
                Point2::new(a.x, b.y),
                Point2::new(b.x, a.y),
            ];
            let tried = if depth == 0 {
                &starts[..]
            } else {
                &starts[..1]
            };
            if settles((a, b), tried) {
                continue;
            }
            if depth < splits {
                let m = (a + b) / 2.;
                parts.extend([
                    (a, m, depth + 1),
                    (m, b, depth + 1),
                    (Point2::new(m.x, a.y), Point2::new(b.x, m.y), depth + 1),
                    (Point2::new(a.x, m.y), Point2::new(m.x, b.y), depth + 1),
                ]);
            } else {
                refused.push((a, b));
            }
        }
        refused
    }
}

/// Which way a surface's normal points against a direction, all over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalSign {
    /// `(S_u × S_v)·d` is positive, apart from where it may be zero at the domain's sides and
    /// corners.
    Along,
    /// `(S_u × S_v)·d` is negative, apart from where it may be zero at the domain's sides and
    /// corners.
    Against,
}

/// The most times [`SplineSurface::normal_sign`] halves a patch each way.
const SIGN_HALVINGS: usize = 4;

/// The sign over the patch, allowing zero sides and the corners certified as zero.
fn sign_over(part: Rounded, halvings: usize, zero_corners: [bool; 4]) -> Option<i8> {
    let zero_sides = [0, 1, 2, 3].map(|side| part.zero_along(side));
    let [rows, columns] = part.polynomial.shape;
    let corners = [0, columns - 1, (rows - 1) * columns, rows * columns - 1];
    let clear = |sign: f64| {
        part.polynomial
            .coefficients
            .iter()
            .enumerate()
            .all(|(k, &c)| {
                c * sign > part.rounding
                    || (c.abs() <= part.rounding
                        && (corners
                            .iter()
                            .zip(zero_corners)
                            .any(|(&index, zero)| zero && index == k)
                            || zero_sides.iter().enumerate().any(|(side, &zero)| {
                                zero && part.along_side(side).any(|index| index == k)
                            })))
            })
            && part
                .polynomial
                .coefficients
                .iter()
                .any(|&c| c * sign > part.rounding)
    };
    match (clear(1.), clear(-1.)) {
        (true, false) => Some(1),
        (false, true) => Some(-1),
        _ if halvings == 0 || part.zero() => None,
        _ => {
            let whole = Part {
                lo: Point2::ZERO,
                hi: Point2::ONE,
                polynomials: [part.clone(), part],
            };
            let quarters = halves(whole, 0)
                .into_iter()
                .flat_map(|half| halves(half, 1))
                .map(|q| {
                    let corners = [
                        q.lo,
                        Point2::new(q.lo.x, q.hi.y),
                        Point2::new(q.hi.x, q.lo.y),
                        q.hi,
                    ]
                    .map(|p| {
                        (p.x == 0. || p.x == 1.)
                            && (p.y == 0. || p.y == 1.)
                            && zero_corners[2 * usize::from(p.x == 1.) + usize::from(p.y == 1.)]
                    });
                    let [p, _] = q.polynomials;
                    sign_over(p, halvings - 1, corners)
                })
                .collect::<Option<Vec<_>>>()?;
            match (
                quarters.iter().all(|&s| s > 0),
                quarters.iter().all(|&s| s < 0),
            ) {
                (true, _) => Some(1),
                (_, true) => Some(-1),
                _ => None,
            }
        }
    }
}

/// A range of a parameter, low end then high.
type Range = (f64, f64);
/// A rectangle of parameters, low corner then high.
type Rectangle = (Point2, Point2);

/// The most times a part of a side is halved.
const SIDE_DEPTH: usize = 30;
/// The most parts of one patch tested inside; past it, or where the parts grow as along a curve
/// ([`along_a_curve`]), the parts of the first depth with more than [`FEW_PARTS`] are given in
/// [`StationaryBoxes::wide`]: a design value.
const MOST_PARTS: usize = 1024;
/// The most parts of one patch at one depth that are given in [`StationaryBoxes::wide`] in place
/// of the parts of a deeper one, where the parts are crowded: a design value.
const FEW_PARTS: usize = 8;
/// How many depths in a row the parts grow as along a curve before they are taken to be crowded:
/// a design value.
const CURVE_DEPTHS: usize = 2;
/// The least and most growth of the parts from one depth to the next that is taken as along a
/// curve: a design value.
const CURVE_GROWTH: (f64, f64) = (1.5, 2.5);
/// The most parts of one side kept at one depth; past it, the parts are given as they are: a
/// design value.
const MOST_SIDE_PARTS: usize = 8;

impl SplineSurface {
    /// Rectangles and side intervals of the parameters from `lo` to `hi` that together hold every
    /// solution of `equations` there, proven from each Bézier patch's equations as polynomials, for
    /// positive weights, to rounding. Unless [`StationaryBoxes::crowded`], each isolated solution
    /// where neither equation is zero to rounding near it is in `single` or `unresolved`. Empty
    /// where `lo` is not below `hi` both ways or either is not finite.
    pub(crate) fn stationary_boxes(
        &self,
        equations: StationaryEquations,
        lo: Point2,
        hi: Point2,
    ) -> StationaryBoxes {
        if !valid_rectangle(lo, hi) {
            return StationaryBoxes::default();
        }
        let mut weights = ProductWeights::default();
        boxes(
            lo,
            hi,
            self.bezier_patches().into_iter().filter_map(|patch| {
                let patch = clipped(patch, lo, hi)?;
                let polynomials = Polynomials::new(&patch, equations, &mut weights);
                Some((patch.u, patch.v, polynomials))
            }),
        )
    }

    /// The sign of `(S_u × S_v)·d`, allowing zero sides and exactly collinear corner tangents.
    /// Returns `None` where the coefficients and four subdivisions do not prove the sign.
    pub fn normal_sign(&self, d: Vector3) -> Option<NormalSign> {
        let mut weights = ProductWeights::default();
        let length = d.length();
        let (lo, hi) = self.domain();
        let signs = self
            .bezier_patches()
            .iter()
            .map(|patch| {
                let (m, m_error) = scaled_normal(patch, &mut weights);
                let zero_corners = [
                    patch.u.0 == lo.x && patch.v.0 == lo.y,
                    patch.u.0 == lo.x && patch.v.1 == hi.y,
                    patch.u.1 == hi.x && patch.v.0 == lo.y,
                    patch.u.1 == hi.x && patch.v.1 == hi.y,
                ];
                let zero_corners =
                    std::array::from_fn(|k| zero_corners[k] && patch.collinear_corner(k));
                // Each coordinate is within `m_error`, so their sum along `d` within this.
                let rounding = 3. * m_error * length + rounding::over(3, largest(&m) * length);
                sign_over(
                    Rounded {
                        polynomial: toward(&m, d),
                        rounding,
                    },
                    SIGN_HALVINGS,
                    zero_corners,
                )
            })
            .collect::<Option<Vec<_>>>()?;
        match (signs.iter().all(|&s| s > 0), signs.iter().all(|&s| s < 0)) {
            (true, _) => Some(NormalSign::Along),
            (_, true) => Some(NormalSign::Against),
            _ => None,
        }
    }

    /// For each Bézier patch, the polynomials [`StationaryEquations::NormalAlong`] is made from.
    pub(crate) fn normal_turns(&self) -> Vec<NormalTurns> {
        let mut weights = ProductWeights::default();
        self.bezier_patches()
            .iter()
            .map(|patch| NormalTurns {
                u: patch.u,
                v: patch.v,
                turns: normal_turns(patch, &mut weights),
            })
            .collect()
    }
}

impl BezierPatch {
    fn collinear_corner(&self, corner: usize) -> bool {
        let [m, n] = self.degrees;
        if m == 0 || n == 0 {
            return true;
        }
        let (u, next_u) = if corner / 2 == 0 { (0, 1) } else { (m, m - 1) };
        let (v, next_v) = if corner.is_multiple_of(2) {
            (0, 1)
        } else {
            (n, n - 1)
        };
        let points = [
            self.net[u * (n + 1) + v],
            self.net[next_u * (n + 1) + v],
            self.net[u * (n + 1) + next_v],
        ];
        // Homogeneous determinants test collinearity without rounding a division by the weights.
        [(0, 1), (0, 2), (1, 2)].into_iter().all(|(x, y)| {
            let [a, b, c] = points.map(|h| robust::Coord3D {
                x: h.weighted[x],
                y: h.weighted[y],
                z: h.weight,
            });
            robust::orient3d(
                a,
                b,
                c,
                robust::Coord3D {
                    x: 0.,
                    y: 0.,
                    z: 0.,
                },
            ) == 0.
        })
    }
}

/// Whether `lo` is below `hi` both ways and both are finite.
pub(in crate::nurbs) fn valid_rectangle(lo: Point2, hi: Point2) -> bool {
    lo.x < hi.x && lo.y < hi.y && lo.is_finite() && hi.is_finite()
}

/// The boxes of each part of a patch over `u` by `v` and its polynomials, in the parameters of
/// the rectangle from `lo` to `hi` that the parts tile.
pub(in crate::nurbs) fn boxes(
    lo: Point2,
    hi: Point2,
    parts: impl Iterator<Item = (Range, Range, Polynomials)>,
) -> StationaryBoxes {
    let mut found = StationaryBoxes::default();
    // The error of a parameter solved to rounding, as the `geometry` module solves them.
    let size = rounding::size_of([lo, hi]);
    let solved = rounding::solved(size, rounding::stop(rounding::of(size), size));
    for (u, v, polynomials) in parts {
        let to_uv = |s: f64, t: f64| Point2::new(u.0 + (u.1 - u.0) * s, v.0 + (v.1 - v.0) * t);
        let to_uvs = |boxes: Vec<Rectangle>| {
            boxes
                .into_iter()
                .map(move |(a, b)| (to_uv(a.x, a.y), to_uv(b.x, b.y)))
        };
        let finest = Point2::new(solved / (u.1 - u.0), solved / (v.1 - v.0));
        let parts = inside(&polynomials.inside, finest);
        found.single.extend(
            parts
                .single
                .into_iter()
                .map(|(at, (a, b))| (to_uv(at.x, at.y), (to_uv(a.x, a.y), to_uv(b.x, b.y)))),
        );
        found.unresolved.extend(to_uvs(parts.unresolved));
        found.wide.extend(to_uvs(parts.wide));
        found.held.extend(to_uvs(parts.held));
        found.crowded |= parts.crowded;
        let touches = [u.0 == lo.x, u.1 == hi.x, v.0 == lo.y, v.1 == hi.y];
        for (side, &touched) in touches.iter().enumerate() {
            if !touched {
                continue;
            }
            let (from, to) = match side {
                0 | 1 => v,
                _ => u,
            };
            found.sides[side].extend(
                roots(&polynomials.side(side))
                    .into_iter()
                    .map(|(a, b)| (from + (to - from) * a, from + (to - from) * b)),
            );
        }
    }
    found
}

/// [`SplineSurface::stationary_boxes`] for [`StationaryEquations::NormalAlong`] with `d`, from
/// the surface's [`SplineSurface::normal_turns`], which `turns` gives only for a valid rectangle.
pub(crate) fn normal_along_boxes<'t>(
    turns: impl FnOnce() -> &'t [NormalTurns],
    d: Vector3,
    lo: Point2,
    hi: Point2,
) -> StationaryBoxes {
    if !valid_rectangle(lo, hi) {
        return StationaryBoxes::default();
    }
    boxes(
        lo,
        hi,
        turns().iter().filter_map(|turns| turns.part(d, lo, hi)),
    )
}

/// For one Bézier patch over `u` by `v`, the polynomials `V_u` and `V_v` whose dot products with
/// a unit direction `d` are the numerators of the derivatives of `n·d` along `u` and along `v`,
/// each with the rounding of that product; `None` where the normal is the same all over it.
#[derive(Debug)]
pub(crate) struct NormalTurns {
    u: (f64, f64),
    v: (f64, f64),
    turns: Option<[(Bernstein<Vector3>, f64); 2]>,
}

impl NormalTurns {
    /// The ranges of the part of the patch from `lo` to `hi` and the polynomials of
    /// [`StationaryEquations::NormalAlong`] with `d` over it; `None` where they overlap in less
    /// than a rectangle.
    pub(in crate::nurbs) fn part(
        &self,
        d: Vector3,
        lo: Point2,
        hi: Point2,
    ) -> Option<(Range, Range, Polynomials)> {
        let ranges = [self.u, self.v];
        let clipped =
            [0, 1].map(|axis| (ranges[axis].0.max(lo[axis]), ranges[axis].1.min(hi[axis])));
        if clipped.iter().any(|(a, b)| a >= b) {
            return None;
        }
        let polynomials = match &self.turns {
            None => Polynomials::flat(),
            Some(turns) => Polynomials::from_turns(
                turns
                    .each_ref()
                    .map(|(turn, rounding)| (clip(toward(turn, d), ranges, lo, hi), *rounding)),
            ),
        };
        Some((clipped[0], clipped[1], polynomials))
    }
}

/// The part of `polynomial`, over `ranges`, from `lo` to `hi`, which overlap it in a rectangle.
pub(in crate::nurbs) fn clip(
    polynomial: Bernstein<f64>,
    ranges: [(f64, f64); 2],
    lo: Point2,
    hi: Point2,
) -> Bernstein<f64> {
    (0..2).fold(polynomial, |mut polynomial, axis| {
        let (mut from, to) = ranges[axis];
        let (a, b) = (lo[axis], hi[axis]);
        if from < a {
            let (_, high) = split_net(
                &polynomial.coefficients,
                polynomial.shape,
                axis,
                (a - from) / (to - from),
            );
            polynomial.coefficients = high;
            from = a;
        }
        if b < to {
            let (low, _) = split_net(
                &polynomial.coefficients,
                polynomial.shape,
                axis,
                (b - from) / (to - from),
            );
            polynomial.coefficients = low;
        }
        polynomial
    })
}

/// The part of `patch` from `lo` to `hi`; `None` where they overlap in less than a rectangle, or
/// where splitting it fails.
pub(crate) fn clipped(patch: BezierPatch, lo: Point2, hi: Point2) -> Option<BezierPatch> {
    let ranges = [(lo.x, hi.x), (lo.y, hi.y)];
    (0..2).try_fold(patch, |patch, axis| {
        let (from, to) = [patch.u, patch.v][axis];
        let (a, b) = ranges[axis];
        if to <= a || from >= b {
            return None;
        }
        let patch = match from < a {
            true => patch.split(axis, a).map(|[_, high]| high)?,
            false => patch,
        };
        match b < to {
            true => patch.split(axis, b).map(|[low, _]| low),
            false => Some(patch),
        }
    })
}

/// One patch's equations as polynomials over `[0, 1]²`, with the rounding of each.
pub(in crate::nurbs) struct Polynomials {
    /// The two equations inside.
    inside: [Rounded; 2],
    /// The equation along the sides `u = 0` and `u = 1`, and along `v = 0` and `v = 1`.
    along: [Rounded; 2],
}

/// A polynomial and how near zero its coefficients may be by rounding alone.
#[derive(Clone)]
struct Rounded {
    polynomial: Bernstein<f64>,
    rounding: f64,
}

impl Rounded {
    /// Whether every coefficient is above the rounding, or every one below its negative.
    fn one_sign(&self) -> bool {
        let coefficients = &self.polynomial.coefficients;
        coefficients.iter().all(|&c| c > self.rounding)
            || coefficients.iter().all(|&c| c < -self.rounding)
    }

    fn one_sign_along(&self, side: usize) -> bool {
        [1., -1.].into_iter().any(|sign| {
            self.along_side(side)
                .all(|k| self.polynomial.coefficients[k] * sign > self.rounding)
        })
    }

    fn zero(&self) -> bool {
        let coefficients = &self.polynomial.coefficients;
        coefficients.iter().all(|c| c.abs() <= self.rounding)
    }

    /// The indices of the coefficients along side `side` (`u = 0`, `u = 1`, `v = 0`, `v = 1`).
    fn along_side(&self, side: usize) -> impl Iterator<Item = usize> + use<> {
        let [rows, columns] = self.polynomial.shape;
        let (first, step, count) = match side {
            0 => (0, 1, columns),
            1 => ((rows - 1) * columns, 1, columns),
            2 => (0, columns, rows),
            _ => (columns - 1, columns, rows),
        };
        (0..count).map(move |k| first + k * step)
    }

    /// Whether the polynomial is zero to rounding along side `side`.
    fn zero_along(&self, side: usize) -> bool {
        self.along_side(side)
            .all(|k| self.polynomial.coefficients[k].abs() <= self.rounding)
    }

    /// The polynomial divided by the parameter that is zero along side `side`: by `u`, `1 - u`,
    /// `v` or `1 - v`, of one degree less along it; `None` where it has degree zero along it. Its
    /// rounding is that of the polynomial times the degree.
    fn divided(self, side: usize) -> Option<Self> {
        let axis = side / 2;
        let columns = self.polynomial.shape[1];
        let n = self.polynomial.shape[axis]
            .checked_sub(1)
            .filter(|&n| n > 0)?;
        let mut shape = self.polynomial.shape;
        shape[axis] = n;
        // `u Q` has the coefficients `i q_(i-1) / n`, and `(1 - u) Q` has `(n - i) q_i / n`: the
        // coefficient `k` of `Q` is `n` times that `k + 1` of the polynomial over `k + 1`, or
        // that `k` over `n - k`.
        let coefficients = (0..shape[0])
            .flat_map(|i| (0..shape[1]).map(move |j| [i, j]))
            .map(|mut ij| {
                let k = ij[axis];
                let share = match side % 2 {
                    0 => {
                        ij[axis] += 1;
                        k + 1
                    }
                    _ => n - k,
                };
                self.polynomial.coefficients[ij[0] * columns + ij[1]] * n as f64 / share as f64
            })
            .collect();
        Some(Self {
            polynomial: Bernstein {
                coefficients,
                shape,
            },
            rounding: self.rounding * n as f64,
        })
    }
}

/// `b`, whose degree along `axis` is less than its form there, in the form of one degree less:
/// each coefficient from the nearer end, undoing a raise of the degree.
fn lowered(b: &Bernstein<Vector3>, axis: usize) -> Bernstein<Vector3> {
    let n = b.shape[axis] - 1;
    if n == 0 {
        return b.clone();
    }
    let mut shape = b.shape;
    shape[axis] = n;
    let columns = b.shape[1];
    let at = |line: usize, i: usize| match axis {
        0 => b.coefficients[i * columns + line],
        _ => b.coefficients[line * columns + i],
    };
    let lines = (0..b.shape[1 - axis])
        .map(|line| {
            // Raised, `c` gives `b_i = (i c_(i-1) + (n - i) c_i) / n`.
            let mut c = vec![Vector3::ZERO; n];
            let half = n / 2;
            for i in 0..half.max(1) {
                c[i] = match i {
                    0 => at(line, 0),
                    _ => (at(line, i) * n as f64 - c[i - 1] * i as f64) / (n - i) as f64,
                };
            }
            for i in (half.max(1)..n).rev() {
                c[i] = match i + 1 == n {
                    true => at(line, n),
                    false => {
                        (at(line, i + 1) * n as f64 - c[i + 1] * (n - i - 1) as f64)
                            / (i + 1) as f64
                    }
                };
            }
            c
        })
        .collect::<Vec<_>>();
    let coefficients = (0..shape[0])
        .flat_map(|i| (0..shape[1]).map(move |j| (i, j)))
        .map(|(i, j)| match axis {
            0 => lines[j][i],
            _ => lines[i][j],
        })
        .collect();
    Bernstein {
        coefficients,
        shape,
    }
}

/// The polynomial whose coefficients are those of `b` along `d`.
fn toward(b: &Bernstein<Vector3>, d: Vector3) -> Bernstein<f64> {
    Bernstein {
        coefficients: b.coefficients.iter().map(|c| c.dot(d)).collect(),
        shape: b.shape,
    }
}

/// `M = B_u × B_v` over `patch`, `S_u × S_v` times a positive factor, with `B_axis = A_axis w - A
/// w_axis` for the weighted points `A` and weights `w`, or `A_axis` where the weights are all the
/// same; and how far each coordinate of `M` may be from its exact value by rounding.
fn scaled_normal(patch: &BezierPatch, weights: &mut ProductWeights) -> (Bernstein<Vector3>, f64) {
    let shape = [patch.degrees[0] + 1, patch.degrees[1] + 1];
    let first = patch.net.first().map_or(1., |h| h.weight);
    let rational = patch.net.iter().any(|h| h.weight != first);
    let w = Bernstein {
        coefficients: patch.net.iter().map(|h| h.weight).collect(),
        shape,
    };
    let a = Bernstein {
        coefficients: patch.net.iter().map(|h| h.weighted).collect(),
        shape,
    };
    // `A_axis w - A w_axis` has one degree less along the axis than its form here.
    let mut tangent = |axis: usize| match rational {
        true => lowered(
            &a.derivative(axis)
                .times(&w, weights)
                .minus(&a.times(&w.derivative(axis), weights)),
            axis,
        ),
        false => a.derivative(axis),
    };
    let (bu, bv) = (tangent(0), tangent(1));
    let m = cross(&bu, &bv, weights);
    // A coordinate of `A` has the rounding of the largest. One of `B_axis`, `n` times differences
    // of `A`'s coefficients, has `2 n` times that, or where rational, with its two products by
    // the weights and their differences, `12 n` times the rounding of `A` times the weights.
    let frame = rounding::size_of(a.coefficients.iter().copied());
    let most_weight = w.coefficients.iter().fold(0., |m: f64, c| m.max(c.abs()));
    let tangent_error = |axis: usize| {
        let n = patch.degrees[axis].max(1) as f64;
        match rational {
            true => 12. * n * rounding::of(frame * most_weight),
            false => 2. * n * rounding::of(frame),
        }
    };
    // A coordinate of `M = B_u × B_v`: each of its two products carries its factors' errors.
    let m_error = 2. * (largest(&bu) * tangent_error(1) + largest(&bv) * tangent_error(0))
        + rounding::over(2, largest(&bu) * largest(&bv));
    (m, m_error)
}

/// The length of the longest coefficient of `p`.
fn largest(p: &Bernstein<Vector3>) -> f64 {
    p.coefficients
        .iter()
        .fold(0., |l: f64, c| l.max(c.length()))
}

/// The turns of [`NormalTurns`] of `patch`.
fn normal_turns(
    patch: &BezierPatch,
    weights: &mut ProductWeights,
) -> Option<[(Bernstein<Vector3>, f64); 2]> {
    // `M` is `S_u × S_v` times a positive factor, and `n·d = M·d / |M|`. The numerator of its
    // derivative is `(M_axis·d) |M|² - (M·d) (M·M_axis)`, which is `V_axis·d` for
    // `V_axis = M_axis |M|² - M (M·M_axis)`.
    let (m, m_error) = scaled_normal(patch, weights);
    if flat(&m, m_error) {
        return None;
    }
    let square = dot(&m, &m, weights);
    let most = largest(&m);
    Some([0, 1].map(|axis| {
        let turn = m.derivative(axis);
        let degree = m.shape[axis].saturating_sub(1).max(1) as f64;
        let grown = turn.times(&square, weights);
        let turned = m.times(&dot(&m, &turn, weights), weights);
        let scale = largest(&grown).max(largest(&turned));
        // `M_axis` is `n` times differences of `M`'s coefficients, for its degree `n` along the
        // axis, so its error is `2 n` times `M`'s. Through the two products of three factors and
        // their dot products, that is at most `32 n |M|²` times the error of `M`, and the
        // products add their own rounding.
        let error = 32. * degree * most * most * m_error + rounding::over(6, scale);
        (grown.minus(&turned), error)
    }))
}

impl Polynomials {
    /// The polynomials where `n·d` is the same all over a patch: zero.
    fn flat() -> Self {
        let zero = Rounded {
            polynomial: Bernstein {
                coefficients: vec![0.],
                shape: [1, 1],
            },
            rounding: 0.,
        };
        Self {
            inside: [zero.clone(), zero.clone()],
            along: [zero.clone(), zero],
        }
    }

    /// The polynomials of a pair of equations, inside and along the sides `u = 0` and `u = 1`, then
    /// `v = 0` and `v = 1`, each with its rounding.
    pub(in crate::nurbs) fn from_products(
        inside: [(Bernstein<f64>, f64); 2],
        along: [(Bernstein<f64>, f64); 2],
    ) -> Self {
        let rounded = |(polynomial, rounding)| Rounded {
            polynomial,
            rounding,
        };
        Self {
            inside: inside.map(rounded),
            along: along.map(rounded),
        }
    }

    /// The polynomials from the derivatives along `u` and along `v` and their roundings.
    fn from_turns([u, v]: [(Bernstein<f64>, f64); 2]) -> Self {
        let rounded = |(polynomial, rounding)| Rounded {
            polynomial,
            rounding,
        };
        let (u, v) = (rounded(u), rounded(v));
        Self {
            inside: [u.clone(), v.clone()],
            along: [v, u],
        }
    }

    fn new(
        patch: &BezierPatch,
        equations: StationaryEquations,
        weights: &mut ProductWeights,
    ) -> Self {
        let shape = [patch.degrees[0] + 1, patch.degrees[1] + 1];
        let first = patch.net.first().map_or(1., |h| h.weight);
        let rational = patch.net.iter().any(|h| h.weight != first);
        let w = Bernstein {
            coefficients: patch.net.iter().map(|h| h.weight).collect(),
            shape,
        };
        let a = Bernstein {
            coefficients: patch.net.iter().map(|h| h.weighted).collect(),
            shape,
        };
        // `S - p = H / w`, with `H = A - p w`.
        let relative = |p: Point3| Bernstein {
            coefficients: patch
                .net
                .iter()
                .map(|h| match rational {
                    true => h.weighted - p * h.weight,
                    false => h.point() - p,
                })
                .collect(),
            shape,
        };
        // The numerator of `(S - p)·S_axis`: `w (H·H_axis) - w_axis (H·H)`, or `H·H_axis`.
        let stationary = |h: &Bernstein<Vector3>, axis: usize, weights: &mut ProductWeights| {
            let along = dot(h, &h.derivative(axis), weights);
            match rational {
                true => along
                    .times(&w, weights)
                    .minus(&dot(h, h, weights).times(&w.derivative(axis), weights)),
                false => along,
            }
        };
        // The rounding of each polynomial, from the sizes of the values it is made from, in the
        // frame they are computed in: the control points, the point `p` and the weights. A
        // coordinate of `H` has the rounding of `H`'s frame, and one of its derivative along an
        // axis, `n` times differences of `H`'s coefficients, `2 n` times that. A dot product of
        // three such coordinates, with the rounding of the products, has `12` times the rounding
        // of the product of their sizes, or `24` where rational, for its two terms.
        let w_size = match rational {
            true => w.coefficients.iter().fold(0., |m: f64, c| m.max(c.abs())),
            false => 1.,
        };
        let terms = match rational {
            true => 24,
            false => 12,
        };
        let n = |axis: usize| patch.degrees[axis].max(1) as f64;
        let h_size =
            |p: Point3| w_size * rounding::size_of(patch.net.iter().map(|h| h.point()).chain([p]));
        // H has its frame's rounding, multiplied by H's local size in each product.
        let product_size = |p: Point3, h: &Bernstein<Vector3>| {
            let frame = h_size(p);
            let local = largest(h) + rounding::of(frame);
            frame.max(local) * local
        };
        let stationary_error =
            |size: f64, axis: usize| rounding::over(terms, 2. * n(axis) * w_size * size);
        let rounded = |polynomial: Bernstein<f64>, rounding: f64| Rounded {
            polynomial,
            rounding,
        };
        let [inside, along] = match equations {
            StationaryEquations::NormalAlong(d) => {
                return match normal_turns(patch, weights) {
                    None => Self::flat(),
                    Some(turns) => {
                        Self::from_turns(turns.map(|(turn, rounding)| (toward(&turn, d), rounding)))
                    }
                };
            }
            StationaryEquations::DistanceTo(p) => {
                let h = relative(p);
                let size = product_size(p, &h);
                let [u, v] = [0, 1].map(|axis| {
                    rounded(stationary(&h, axis, weights), stationary_error(size, axis))
                });
                [[u.clone(), v.clone()], [v, u]]
            }
            StationaryEquations::Along(d) => {
                let frame = rounding::size_of(a.coefficients.iter().copied());
                let [u, v] = [0, 1].map(|axis| {
                    let polynomial = match rational {
                        true => toward(&a.derivative(axis), d)
                            .times(&w, weights)
                            .minus(&toward(&a, d).times(&w.derivative(axis), weights)),
                        false => toward(&a.derivative(axis), d),
                    };
                    let size = 2. * n(axis) * w_size * frame * d.length();
                    rounded(polynomial, rounding::over(terms, size))
                });
                [[u.clone(), v.clone()], [v, u]]
            }
            StationaryEquations::DistanceFrom(p, r) => {
                let h = relative(p);
                let square = dot(&h, &h, weights);
                let level = match rational {
                    true => square.minus(&w.times(&w, weights).scaled(r * r)),
                    false => Bernstein {
                        coefficients: square.coefficients.iter().map(|c| c - r * r).collect(),
                        shape: square.shape,
                    },
                };
                let size = product_size(p, &h);
                let level = rounded(
                    level,
                    rounding::over(terms, size.max(w_size * w_size * r * r)),
                );
                let v = rounded(stationary(&h, 1, weights), stationary_error(size, 1));
                [[level.clone(), v], [level.clone(), level]]
            }
            StationaryEquations::AngleAround(axis) => {
                // `S × S_axis` is `(A × A_axis) / w²`, as `A × A` is zero.
                let frame = rounding::size_of(a.coefficients.iter().copied());
                let [u, v] = [0, 1].map(|k| {
                    let tangent = a.derivative(k);
                    let polynomial = toward(&cross(&a, &tangent, weights), axis);
                    // A coordinate of `A_k`, `n` times differences of `A`'s coefficients, has
                    // `2 n` times the rounding of `A`'s; each coordinate of the cross product has
                    // two products, carrying their factors' errors, and the dot product three.
                    let (most, most_tangent) = (largest(&a), largest(&tangent));
                    let coordinate = 2. * (most * 2. * n(k) + most_tangent) * rounding::of(frame)
                        + rounding::over(2, most * most_tangent);
                    let error = 3. * axis.length() * coordinate
                        + rounding::over(3, most * most_tangent * axis.length());
                    rounded(polynomial, error)
                });
                [[u.clone(), v.clone()], [v, u]]
            }
            StationaryEquations::Directed { along, across } => {
                // `across·S` is `across·A / w`.
                let frame = rounding::size_of(a.coefficients.iter().copied());
                let level = rounded(
                    toward(&a, across),
                    rounding::over(3, frame * across.length()),
                );
                let (m, m_error) = scaled_normal(patch, weights);
                let toward_m = along.cross(across);
                let lagrange = rounded(
                    toward(&m, toward_m),
                    3. * toward_m.length() * m_error
                        + rounding::over(3, largest(&m) * toward_m.length()),
                );
                [[level.clone(), lagrange], [level.clone(), level]]
            }
        };
        Self { inside, along }
    }

    /// The equation along side `side` (`u = 0`, `u = 1`, `v = 0`, `v = 1`), in the parameter
    /// along it.
    fn side(&self, side: usize) -> Rounded {
        let Rounded {
            polynomial,
            rounding,
        } = &self.along[side / 2];
        let [rows, columns] = polynomial.shape;
        let coefficients = match side {
            0 => polynomial.coefficients[..columns].to_vec(),
            1 => polynomial.coefficients[(rows - 1) * columns..].to_vec(),
            2 => (0..rows)
                .map(|i| polynomial.coefficients[i * columns])
                .collect(),
            _ => (0..rows)
                .map(|i| polynomial.coefficients[i * columns + columns - 1])
                .collect(),
        };
        Rounded {
            polynomial: Bernstein {
                shape: [coefficients.len(), 1],
                coefficients,
            },
            rounding: *rounding,
        }
    }
}

impl Bernstein<f64> {
    fn scaled(&self, factor: f64) -> Self {
        Self {
            coefficients: self.coefficients.iter().map(|c| c * factor).collect(),
            shape: self.shape,
        }
    }
}

/// Whether every coefficient of `m`, each coordinate within `error` of its exact value, is along
/// the longest one to that error, and so `m` has the same direction all over the patch.
fn flat(m: &Bernstein<Vector3>, error: f64) -> bool {
    let Some(longest) = m
        .coefficients
        .iter()
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
    else {
        return false;
    };
    let most = longest.length();
    let along = *longest / most;
    most > 0.
        && m.coefficients.iter().all(|c| {
            c.dot(along) > 0. && c.cross(along).length() <= error + rounding::over(2, most)
        })
}

/// The dot product of two polynomials with vector coefficients.
pub(in crate::nurbs) fn dot(
    a: &Bernstein<Vector3>,
    b: &Bernstein<Vector3>,
    weights: &mut ProductWeights,
) -> Bernstein<f64> {
    let component = |p: &Bernstein<Vector3>, k: usize| Bernstein {
        coefficients: p.coefficients.iter().map(|c| c[k]).collect(),
        shape: p.shape,
    };
    (0..3)
        .map(|k| component(a, k).times(&component(b, k), weights))
        .reduce(|sum, term| Bernstein {
            coefficients: sum
                .coefficients
                .iter()
                .zip(&term.coefficients)
                .map(|(x, y)| x + y)
                .collect(),
            shape: sum.shape,
        })
        .unwrap_or_else(|| component(a, 0))
}

/// The cross product of two polynomials with vector coefficients.
pub(in crate::nurbs) fn cross(
    a: &Bernstein<Vector3>,
    b: &Bernstein<Vector3>,
    weights: &mut ProductWeights,
) -> Bernstein<Vector3> {
    let component = |p: &Bernstein<Vector3>, k: usize| Bernstein {
        coefficients: p.coefficients.iter().map(|c| c[k]).collect(),
        shape: p.shape,
    };
    let [x, y, z] = [1, 2, 0].map(|k| {
        let (i, j) = (k, (k + 1) % 3);
        component(a, i)
            .times(&component(b, j), weights)
            .minus(&component(a, j).times(&component(b, i), weights))
    });
    Bernstein {
        coefficients: (0..x.coefficients.len())
            .map(|k| Vector3::new(x.coefficients[k], y.coefficients[k], z.coefficients[k]))
            .collect(),
        shape: x.shape,
    }
}

/// A part of `[0, 1]²` and the two polynomials over it, as polynomials over `[0, 1]²`.
struct Part {
    lo: Point2,
    hi: Point2,
    polynomials: [Rounded; 2],
}

/// The parts of `[0, 1]²` that hold the common zeros of a pair of polynomials, in the lists of
/// [`StationaryBoxes`].
#[derive(Default)]
struct Inside {
    single: Vec<(Point2, Rectangle)>,
    unresolved: Vec<Rectangle>,
    wide: Vec<Rectangle>,
    held: Vec<Rectangle>,
    crowded: bool,
}

/// The common zeros of `pair` in `[0, 1]²`: each proven the only one in a part, and the parts
/// that may hold others, no wider each way than `finest` or with one polynomial zero over them to
/// rounding; and apart from them, the parts and the sides of parts over which both are zero to
/// rounding. A part proven to hold no zero is dropped, and any other is quartered.
fn inside(pair: &[Rounded; 2], finest: Point2) -> Inside {
    let mut found = Inside::default();
    let mut parts = vec![Part {
        lo: Point2::ZERO,
        hi: Point2::ONE,
        polynomials: pair.clone(),
    }];
    let excluded = |part: &Part| part.polynomials.iter().any(Rounded::one_sign);
    // How many parts each depth has.
    let mut counts = Vec::new();
    // The parts of the first depth with more than `FEW_PARTS` quarters, those not excluded.
    let mut first_many = None;
    while !parts.is_empty() {
        let quartered = parts.len();
        parts.retain(|part| !excluded(part));
        counts.push(parts.len());
        if quartered > FEW_PARTS && first_many.is_none() {
            first_many = Some(
                parts
                    .iter()
                    .map(|part| (part.lo, part.hi))
                    .collect::<Vec<_>>(),
            );
        }
        if counts.iter().sum::<usize>() > MOST_PARTS || along_a_curve(&counts) {
            found.crowded = true;
            found.wide.extend(first_many.unwrap_or_default());
            return found;
        }
        let mut next = Vec::new();
        for part in parts.drain(..) {
            match part.polynomials.each_ref().map(Rounded::zero) {
                [true, true] => {
                    found.held.push((part.lo, part.hi));
                    continue;
                }
                [false, false] => {}
                _ => {
                    found.wide.push((part.lo, part.hi));
                    continue;
                }
            }
            let part = deflated(part, &mut found.held);
            if excluded(&part) {
                continue;
            }
            match one_zero(&part.polynomials, finest / (part.hi - part.lo)) {
                Zeros::None => continue,
                Zeros::One(x) => {
                    found
                        .single
                        .push((part.lo + (part.hi - part.lo) * x, (part.lo, part.hi)));
                    continue;
                }
                Zeros::Unknown => {}
            }
            if (0..2).all(|k| part.hi[k] - part.lo[k] <= finest[k]) {
                found.unresolved.push((part.lo, part.hi));
                continue;
            }
            next.extend(quarters(part, excluded));
        }
        parts = next;
    }
    found
}

/// Whether the parts of each depth, `counts`, grow as along a curve: more than [`FEW_PARTS`] at
/// the last depth, and from each of the last [`CURVE_DEPTHS`] depths to the next, between
/// [`CURVE_GROWTH`] times as many, as halving each way doubles the parts along a curve.
fn along_a_curve(counts: &[usize]) -> bool {
    let (least, most) = CURVE_GROWTH;
    counts.last().is_some_and(|&last| last > FEW_PARTS)
        && counts.len() > CURVE_DEPTHS
        && counts[counts.len() - CURVE_DEPTHS - 1..]
            .windows(2)
            .all(|pair| {
                let growth = pair[1] as f64 / pair[0] as f64;
                (least..=most).contains(&growth)
            })
}

/// What [`one_zero`] proved of a pair of polynomials over `[0, 1]²`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zeros {
    /// Nothing: the part must be split.
    Unknown,
    /// They have no common zero there.
    None,
    /// They have at most one common zero there, and are both zero to rounding at this point,
    /// within the error of a solved parameter of it.
    One(Point2),
}

/// The most share of the distance to a zero that a step of [`one_zero`] may leave, for it to
/// step towards one rather than split the part: a design value.
const MOST_CONTRACTION: f64 = 0.5;
/// The most steps [`one_zero`] takes towards a zero.
const ZERO_STEPS: usize = 64;

/// What can be proven of the common zeros of `pair` in `X = [0, 1]²`, for every pair of
/// polynomials whose coefficients are within the rounding of theirs, stepping no finer than
/// `finest` each way.
///
/// Where every matrix `J` in the bounds of the Jacobian over `X` has `|I - Y J| <= q < 1` in the
/// largest-row norm, for the inverse `Y` of the middle of those bounds, every such `J` is
/// invertible, so the polynomials have at most one common zero in `X`, and `x - Y f(x)` taken onto
/// `X` brings any point of `X` at least `1 - q` of the way towards it. Its steps from the middle
/// settle on the one point of `X` they would not move, which is that zero where there is one;
/// where the polynomials are not zero there, they have none.
fn one_zero(pair: &[Rounded; 2], finest: Point2) -> Zeros {
    let largest = |coefficients: &[f64]| coefficients.iter().fold(0., |m: f64, c| m.max(c.abs()));
    // The middle and half the width of the bounds of each derivative, rows by polynomial: each
    // coefficient of a derivative is `n` times a difference of two coefficients.
    let jacobian = pair.each_ref().map(|r| {
        [0, 1].map(|axis| {
            let n = (r.polynomial.shape[axis] - 1) as f64;
            let derivative = r.polynomial.derivative(axis);
            let (low, high) = derivative
                .coefficients
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &c| {
                    (l.min(c), h.max(c))
                });
            let error = 2. * n * r.rounding + rounding::over(2, largest(&derivative.coefficients));
            ((low + high) / 2., (high - low) / 2. + error)
        })
    });
    let centre = jacobian.map(|row| row.map(|(c, _)| c));
    let det = centre[0][0] * centre[1][1] - centre[0][1] * centre[1][0];
    let y = [
        [centre[1][1] / det, -centre[0][1] / det],
        [-centre[1][0] / det, centre[0][0] / det],
    ];
    if !y.iter().flatten().all(|c| c.is_finite()) {
        return Zeros::Unknown;
    }
    // The largest row sum of `|I - Y J|` over the bounds `J`.
    let q = (0..2)
        .map(|i| {
            (0..2)
                .map(|j| {
                    let identity = if i == j { 1. } else { 0. };
                    let product = (0..2).map(|k| y[i][k] * centre[k][j]).sum::<f64>();
                    let spread = (0..2)
                        .map(|k| {
                            y[i][k].abs() * jacobian[k][j].1
                                + rounding::over(2, (y[i][k] * centre[k][j]).abs())
                        })
                        .sum::<f64>();
                    (identity - product).abs() + spread
                })
                .sum::<f64>()
        })
        .fold(0., f64::max)
        + rounding::over(4, 1.);
    if q.is_nan() || q > MOST_CONTRACTION {
        return Zeros::Unknown;
    }
    let values = |x: Point2| pair.each_ref().map(|r| value_at(r, x));
    let mut x = Point2::splat(0.5);
    for _ in 0..ZERO_STEPS {
        let f = values(x).map(|(value, _)| value);
        let next = Point2::new(
            x.x - (y[0][0] * f[0] + y[0][1] * f[1]),
            x.y - (y[1][0] * f[0] + y[1][1] * f[1]),
        )
        .clamp(Point2::ZERO, Point2::ONE);
        // How far `next` may be from the point the steps settle on, each way.
        let reach = (next - x).abs().max_element() * q / (1. - q);
        x = next;
        if !reach.is_finite() {
            return Zeros::Unknown;
        }
        if reach > finest.min_element() {
            continue;
        }
        // A zero would be within `reach` of `x`, where each polynomial differs from its value
        // at `x` by at most its derivatives' bounds times `reach`.
        let empty = values(x)
            .iter()
            .zip(&jacobian)
            .any(|(&(value, error), row)| {
                let change = row.iter().map(|(c, r)| (c.abs() + r) * reach).sum::<f64>();
                value.abs() > error + change
            });
        return match empty {
            true => Zeros::None,
            false => Zeros::One(x),
        };
    }
    Zeros::Unknown
}

/// The value of `r`'s polynomial at `x` in `[0, 1]²`, and its error: the rounding of the
/// coefficients, as the Bernstein polynomials are positive and sum to 1, and of the sum.
fn value_at(r: &Rounded, x: Point2) -> (f64, f64) {
    let [rows, columns] = r.polynomial.shape;
    let (along_u, along_v) = (basis(rows - 1, x.x), basis(columns - 1, x.y));
    let coefficients = &r.polynomial.coefficients;
    let value = (0..rows)
        .map(|i| {
            along_u[i]
                * (0..columns)
                    .map(|j| along_v[j] * coefficients[i * columns + j])
                    .sum::<f64>()
        })
        .sum::<f64>();
    let largest = coefficients.iter().fold(0., |m: f64, c| m.max(c.abs()));
    (value, r.rounding + rounding::over(rows + columns, largest))
}

fn deflated(mut part: Part, lines: &mut Vec<Rectangle>) -> Part {
    for side in 0..4 {
        let mut found = false;
        while part.polynomials.iter().all(|p| p.zero_along(side)) {
            let [a, b] = part.polynomials.clone().map(|p| p.divided(side));
            let (Some(a), Some(b)) = (a, b) else {
                break;
            };
            part.polynomials = [a, b];
            found = true;
        }
        // An exact side factor can be removed from one equation where the other excludes that side.
        // A small nonzero residual cannot be divided out without changing roots near the side.
        for k in 0..2 {
            while part.polynomials[k]
                .along_side(side)
                .all(|j| part.polynomials[k].polynomial.coefficients[j] == 0.)
                && part.polynomials[1 - k].one_sign_along(side)
            {
                let Some(divided) = part.polynomials[k].clone().divided(side) else {
                    break;
                };
                part.polynomials[k] = divided;
            }
        }
        if found {
            let (mut lo, mut hi) = (part.lo, part.hi);
            match side {
                0 => hi.x = lo.x,
                1 => lo.x = hi.x,
                2 => hi.y = lo.y,
                _ => lo.y = hi.y,
            }
            lines.push((lo, hi));
        }
    }
    part
}

/// The quarters of `part`: its halves along `u` that `excluded` keeps, each halved along `v`.
fn quarters(part: Part, excluded: impl Fn(&Part) -> bool) -> Vec<Part> {
    halves(part, 0)
        .into_iter()
        .filter(|half| !excluded(half))
        .flat_map(|half| halves(half, 1))
        .collect()
}

/// The two halves of `part` along `axis`.
fn halves(part: Part, axis: usize) -> [Part; 2] {
    let split = part.polynomials.each_ref().map(|r| {
        let (low, high) = split_net(&r.polynomial.coefficients, r.polynomial.shape, axis, 0.5);
        [low, high]
    });
    let middle = (part.lo[axis] + part.hi[axis]) / 2.;
    [0, 1].map(|side| {
        let (mut lo, mut hi) = (part.lo, part.hi);
        match side {
            0 => hi[axis] = middle,
            _ => lo[axis] = middle,
        }
        Part {
            lo,
            hi,
            polynomials: [0, 1].map(|p| Rounded {
                polynomial: Bernstein {
                    coefficients: split[p][side].clone(),
                    shape: part.polynomials[p].polynomial.shape,
                },
                rounding: part.polynomials[p].rounding,
            }),
        }
    })
}

/// The intervals of `[0, 1]` that may hold a zero of the polynomial in one parameter `side`.
fn roots(side: &Rounded) -> Vec<(f64, f64)> {
    let mut kept = Vec::new();
    let mut parts = vec![(0., 1., side.clone())];
    for _ in 0..SIDE_DEPTH {
        let mut next = Vec::new();
        for (a, b, part) in parts.drain(..) {
            if part.one_sign() {
                continue;
            }
            if part.zero() {
                kept.push((a, b));
                continue;
            }
            let coefficients = &part.polynomial.coefficients;
            let (low, high) = split_net(coefficients, [coefficients.len(), 1], 0, 0.5);
            let middle = (a + b) / 2.;
            let half = |coefficients: Vec<f64>| Rounded {
                polynomial: Bernstein {
                    shape: [coefficients.len(), 1],
                    coefficients,
                },
                rounding: part.rounding,
            };
            next.push((a, middle, half(low)));
            next.push((middle, b, half(high)));
        }
        if next.len() > MOST_SIDE_PARTS {
            kept.extend(next.into_iter().map(|(a, b, _)| (a, b)));
            return kept;
        }
        parts = next;
    }
    kept.extend(
        parts
            .into_iter()
            .filter(|(_, _, part)| !part.one_sign())
            .map(|(a, b, _)| (a, b)),
    );
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::KnotVector;
    use crate::nurbs::test_surfaces::bowl;

    /// A polynomial over `[0, 1]²` with the given coefficients, rounded to the rounding of 1.
    fn rounded(coefficients: Vec<f64>, shape: [usize; 2]) -> Rounded {
        Rounded {
            polynomial: Bernstein {
                coefficients,
                shape,
            },
            rounding: rounding::of(1.),
        }
    }

    /// The common zeros [`one_zero`] proves of `f` and `g`, stepping to the rounding of 1.
    fn zeros(f: &Rounded, g: &Rounded) -> Zeros {
        one_zero(&[f.clone(), g.clone()], Point2::splat(rounding::of(1.)))
    }

    #[test]
    fn an_excluded_side_factor_does_not_obscure_an_interior_root() {
        let cases = [
            (
                [
                    rounded(vec![-0.25, 0.75], [2, 1]),
                    rounded(vec![0., 0., -0.5, 0.5], [2, 2]),
                ],
                Point2::new(0.25, 0.5),
            ),
            (
                [
                    rounded(vec![0.75, -0.25], [2, 1]),
                    rounded(vec![-0.5, 0.5, 0., 0.], [2, 2]),
                ],
                Point2::new(0.75, 0.5),
            ),
            (
                [
                    rounded(vec![-0.25, 0.75], [1, 2]),
                    rounded(vec![0., -0.5, 0., 0.5], [2, 2]),
                ],
                Point2::new(0.5, 0.25),
            ),
            (
                [
                    rounded(vec![0.75, -0.25], [1, 2]),
                    rounded(vec![-0.5, 0., 0.5, 0.], [2, 2]),
                ],
                Point2::new(0.5, 0.75),
            ),
        ];
        for (pair, expected) in cases {
            for polynomials in [pair.clone(), [pair[1].clone(), pair[0].clone()]] {
                let part = Part {
                    lo: Point2::ZERO,
                    hi: Point2::ONE,
                    polynomials,
                };
                let mut held = Vec::new();
                let deflated = deflated(part, &mut held);
                assert_eq!(
                    zeros(&deflated.polynomials[0], &deflated.polynomials[1]),
                    Zeros::One(expected)
                );
                assert!(held.is_empty());
            }
        }
    }

    #[test]
    fn a_boundary_root_prevents_removing_its_side_factor() {
        let part = Part {
            lo: Point2::ZERO,
            hi: Point2::ONE,
            polynomials: [
                rounded(vec![-0.5, 0.5], [1, 2]),
                rounded(vec![0., 0., -0.25, 0.75], [2, 2]),
            ],
        };
        let deflated = deflated(part, &mut Vec::new());
        deflated.polynomials.iter().for_each(|p| {
            let (value, error) = value_at(p, Point2::new(0., 0.5));
            assert!(value.abs() <= error);
        });
    }

    #[test]
    fn a_small_nonzero_side_residual_keeps_its_nearby_root() {
        const RESIDUAL: f64 = rounding::ROUNDING / 2.;
        const ROOT_U: f64 = 1. / 16.;
        let part = Part {
            lo: Point2::ZERO,
            hi: Point2::ONE,
            polynomials: [
                rounded(vec![-ROOT_U, 1. - ROOT_U], [2, 1]),
                rounded(
                    vec![RESIDUAL, RESIDUAL, -0.5 + RESIDUAL, 0.5 + RESIDUAL],
                    [2, 2],
                ),
            ],
        };
        let root = Point2::new(ROOT_U, 0.5 - RESIDUAL / ROOT_U);
        let deflated = deflated(part, &mut Vec::new());
        deflated.polynomials.iter().for_each(|p| {
            let (value, error) = value_at(p, root);
            assert!(value.abs() <= error);
        });
    }

    #[test]
    fn a_box_around_a_simple_root_holds_one_and_a_box_around_two_does_not() {
        let line_s = rounded(vec![-0.5, 0.5], [2, 1]);
        let line_t = rounded(vec![-0.5, 0.5], [1, 2]);
        // `s - ½` and `t - ½`, zero together only at the middle.
        assert_eq!(zeros(&line_s, &line_t), Zeros::One(Point2::splat(0.5)));
        // `s + t - 1.2` and `s - t`, crossing at an angle at `(0.6, 0.6)`.
        let diagonal = rounded(vec![-1.2, -0.2, -0.2, 0.8], [2, 2]);
        let anti = rounded(vec![0., -1., 1., 0.], [2, 2]);
        let Zeros::One(at) = zeros(&diagonal, &anti) else {
            panic!("the lines cross once");
        };
        assert!((at - Point2::splat(0.6)).abs().max_element() <= rounding::over(8, 1.));
        // A zero at a corner of the box is found too.
        let at_corner = rounded(vec![-1., 0.], [2, 1]);
        assert_eq!(zeros(&at_corner, &line_t), Zeros::One(Point2::new(1., 0.5)));
        // `s - 2`, zero outside the box: none.
        let outside = rounded(vec![-2., -1.], [2, 1]);
        assert_eq!(zeros(&outside, &line_t), Zeros::None);
        // `(s - 0.3)(s - 0.7) = s² - s + 0.21` has the Bernstein coefficients 0.21, -0.29 and
        // 0.21: with `t - ½`, it is zero at two points.
        let two = rounded(vec![0.21, -0.29, 0.21], [3, 1]);
        assert_eq!(zeros(&two, &line_t), Zeros::Unknown);
        // `(s - 0.4)(s - 0.9)`, coefficients 0.36, -0.29 and 0.06, zero twice, its derivative's
        // bounds not centred on zero.
        let two = rounded(vec![0.36, -0.29, 0.06], [3, 1]);
        assert_eq!(zeros(&two, &line_t), Zeros::Unknown);
    }

    /// Asserts that `boxes` give the bowl's middle as its only solution inside, proven to be the
    /// only one in each part given with it.
    fn assert_only_the_middle(boxes: &StationaryBoxes) {
        let middle = Point2::new(0.5, 0.5);
        assert!(!boxes.single.is_empty());
        assert!(boxes.single.iter().all(|&(at, (lo, hi))| {
            (at - middle).abs().max_element() <= rounding::over(4, 1.) && at.clamp(lo, hi) == at
        }));
        assert!(boxes.unresolved.is_empty(), "{:?}", boxes.unresolved);
        assert!(boxes.wide.is_empty(), "{:?}", boxes.wide);
        assert!(!boxes.crowded);
    }

    #[test]
    fn stationary_boxes_hold_the_only_stationary_point_of_a_bowl() {
        for equations in [
            StationaryEquations::DistanceTo(Point3::new(0.5, 0.5, -1.)),
            StationaryEquations::Along(Vector3::Z),
        ] {
            let boxes = bowl().stationary_boxes(equations, Point2::ZERO, Point2::ONE);
            assert_only_the_middle(&boxes);
            // Along each side, the stationary point is at its middle.
            for side in &boxes.sides {
                assert!(!side.is_empty());
                assert!(
                    side.iter()
                        .all(|&(a, b)| a <= 0.5 + 1e-6 && b >= 0.5 - 1e-6)
                );
            }
        }
        let empty = bowl().stationary_boxes(
            StationaryEquations::Along(Vector3::Z),
            Point2::ONE,
            Point2::ZERO,
        );
        assert_eq!(empty, StationaryBoxes::default());
    }

    #[test]
    fn the_normal_s_component_along_the_bowl_s_axis_is_stationary_only_at_its_middle() {
        let equations = StationaryEquations::NormalAlong(Vector3::Z);
        let boxes = bowl().stationary_boxes(equations, Point2::ZERO, Point2::ONE);
        assert!(boxes.held.is_empty(), "{:?}", boxes.held);
        assert_only_the_middle(&boxes);
    }

    /// The bowl moved by `offset`.
    fn moved_bowl(offset: Vector3) -> SplineSurface {
        let bowl = bowl();
        let points = bowl
            .homogeneous()
            .iter()
            .map(|h| h.point() + offset)
            .collect();
        SplineSurface::new(bowl.u_knots().clone(), bowl.v_knots().clone(), points, None)
            .expect("nine points for the knots")
    }

    #[test]
    fn the_angle_about_the_bowl_s_axis_is_stationary_only_where_the_axis_meets_it() {
        // Centred on z, `(S × S_u)·z = -(y - ½)` and `(S × S_v)·z = x - ½`: both zero only at the
        // middle, on the axis, and neither along a side.
        let centred = moved_bowl(Vector3::new(-0.5, -0.5, 0.));
        let equations = StationaryEquations::AngleAround(Vector3::Z);
        let boxes = centred.stationary_boxes(equations, Point2::ZERO, Point2::ONE);
        assert_only_the_middle(&boxes);
        assert!(boxes.sides.iter().all(Vec::is_empty), "{:?}", boxes.sides);
        // Off the axis, with `x` from 1 to 2, `(S × S_v)·z = x` is never zero: the angle has no
        // stationary point inside or along a side.
        let off = moved_bowl(Vector3::new(1., -0.5, 0.));
        let boxes = off.stationary_boxes(equations, Point2::ZERO, Point2::ONE);
        assert!(boxes.single.is_empty(), "{:?}", boxes.single);
        assert!(
            boxes.unresolved.is_empty() && boxes.wide.is_empty(),
            "{boxes:?}"
        );
        assert!(boxes.sides.iter().all(Vec::is_empty), "{:?}", boxes.sides);
    }

    #[test]
    fn the_height_of_the_centred_bowl_over_y_zero_is_least_at_its_middle() {
        // `y = v - ½` is zero along `v = ½`, where `z = (u - ½)²` is stationary only at `u = ½`;
        // that line meets the sides `u = 0` and `u = 1` at `v = ½` and no other side.
        let centred = moved_bowl(Vector3::new(-0.5, -0.5, 0.));
        let equations = StationaryEquations::Directed {
            along: Vector3::Z,
            across: Vector3::Y,
        };
        let boxes = centred.stationary_boxes(equations, Point2::ZERO, Point2::ONE);
        assert_only_the_middle(&boxes);
        for side in &boxes.sides[..2] {
            assert!(!side.is_empty(), "{:?}", boxes.sides);
            assert!(
                side.iter()
                    .all(|&(a, b)| a <= 0.5 + rounding::over(4, 1.)
                        && b >= 0.5 - rounding::over(4, 1.)),
                "{:?}",
                boxes.sides
            );
        }
        assert!(
            boxes.sides[2..].iter().all(Vec::is_empty),
            "{:?}",
            boxes.sides
        );
    }

    #[test]
    fn a_flat_patch_holds_the_normal_s_component_over_all_of_it() {
        let knots = || KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("clamped knots");
        let points = [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
            .map(|(x, y)| Point3::new(x, y, 0.))
            .to_vec();
        let plane = SplineSurface::new(knots(), knots(), points, None).expect("four points");
        let boxes = plane.stationary_boxes(
            StationaryEquations::NormalAlong(Vector3::X),
            Point2::ZERO,
            Point2::ONE,
        );
        assert!(boxes.single.is_empty(), "{:?}", boxes.single);
        assert_eq!(boxes.held, vec![(Point2::ZERO, Point2::ONE)]);
    }
}
