/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The fillet a ball makes along a line between two planes while its radius follows a polynomial
//! law: a canal surface, built exactly as a rational surface.
//!
//! The ball of radius `r(s)` touching both planes has its centre at `c(s) = o + s e + r(s) w`. Its
//! characteristic circle is the set of unit directions `n` from the centre with
//! `n · c'(s) = -r'(s)`. The two contact directions `m_a` and `m_b` lie on it for every `s`, so the
//! circle is reached from `m_a` by reflecting `m_a` in the plane across
//! `v = (1 - t) d0 + t (m_b - m_a)`, where `d0 = σ c' × m_a` is the circle's tangent at `m_a`. That
//! reflection is rational in `s` and `t`, and its denominator `|v|²` is
//! `(1 - t)² (|c'|² - r'²) + 2 t (1 - t) sin α + t² (2 - 2 cos α)`, where `|c'|² - r'²` is
//! `1 + (r' |w × m_a|)²`: a sum of two squares, never zero.

use std::ops::Add;
use std::ops::Mul;

use golf_core::geometry::CanalPiece;
use golf_core::geometry::CanalRecord;
use golf_core::nurbs::Homogeneous;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::NurbsSurface;
use golf_spaces::Point3;
use golf_spaces::Vector1;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::SurfacingError;

mod curves;

pub use curves::BallFit;
pub use curves::Implicit;
pub use curves::fit_on_balls;
pub use curves::implicit_error;
pub use curves::tube_error;

/// A radius along the edge: `r(s) = Σ coefficients[k] (s - start)^k`.
#[derive(Clone, Debug, PartialEq)]
pub struct Radius {
    /// The `s` the polynomial is centred on.
    pub start: f64,
    /// The coefficients, of the constant term first.
    pub coefficients: Vec<f64>,
}

impl Radius {
    /// The radius at `s`.
    pub fn at(&self, s: f64) -> f64 {
        let x = s - self.start;
        self.coefficients
            .iter()
            .rev()
            .fold(0., |sum, c| sum * x + c)
    }

    /// `dr/ds` at `s`.
    pub fn slope(&self, s: f64) -> f64 {
        let x = s - self.start;
        self.coefficients
            .iter()
            .enumerate()
            .skip(1)
            .rev()
            .fold(0., |sum, (k, c)| sum * x + c * k as f64)
    }

    /// The Bernstein coefficients of the radius from `a` to `b`, of its degree.
    pub fn bernstein(&self, a: f64, b: f64) -> Vec<f64> {
        let power = self.over(a, b);
        let n = power.len().saturating_sub(1);
        (0..=n)
            .map(|i| {
                (0..=i).fold(0., |sum, k| {
                    sum + power[k] * binomial(i, k) / binomial(n, k)
                })
            })
            .collect()
    }

    /// `dr/ds` as a radius of one degree less.
    pub fn derivative(&self) -> Radius {
        let coefficients = self
            .coefficients
            .iter()
            .enumerate()
            .skip(1)
            .map(|(k, c)| c * k as f64)
            .collect::<Vec<_>>();
        Radius {
            start: self.start,
            coefficients: match coefficients.is_empty() {
                true => vec![0.],
                false => coefficients,
            },
        }
    }

    /// The least and greatest of the radius's Bernstein coefficients from `a` to `b`, between which
    /// the radius stays there.
    pub fn hull(&self, a: f64, b: f64) -> (f64, f64) {
        self.bernstein(a, b)
            .into_iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), c| {
                (lo.min(c), hi.max(c))
            })
    }

    /// The radius of the polynomial `s(u)` given by its coefficients in `u`, as coefficients in `u`.
    fn composed(&self, s: &[f64]) -> Poly2<f64> {
        let mut shifted = s.to_vec();
        shifted[0] -= self.start;
        let x = Poly2::along_u(shifted);
        let mut coefficients = self.coefficients.iter().rev();
        let first = Poly2::constant(coefficients.next().copied().unwrap_or(0.));
        coefficients.fold(first, |sum, c| {
            sum.product(&x, |a, b| a * b).sum(&Poly2::constant(*c))
        })
    }

    /// The radius `by` larger everywhere.
    pub fn grown(&self, by: f64) -> Radius {
        let mut coefficients = self.coefficients.clone();
        coefficients[0] += by;
        Radius {
            start: self.start,
            coefficients,
        }
    }

    /// Whether the radius is proven positive from `a` to `b`, from its Bernstein coefficients on
    /// halves of the range down to `MOST_HALVINGS` times.
    pub fn is_positive(&self, a: f64, b: f64) -> bool {
        self.positive_from(a, b, 0)
    }

    fn positive_from(&self, a: f64, b: f64, depth: usize) -> bool {
        let degree = self.coefficients.len();
        let (least, most) = self.hull(a, b);
        let positive =
            |x: f64| rounding::sign(x, rounding::over(degree, most)) == rounding::Sign::Positive;
        if positive(least) {
            return true;
        }
        if depth >= MOST_HALVINGS || !positive(self.at(a)) || !positive(self.at(b)) {
            return false;
        }
        let middle = (a + b) / 2.;
        self.positive_from(a, middle, depth + 1) && self.positive_from(middle, b, depth + 1)
    }

    /// The coefficients of `r(a + u (b - a))` in `u`.
    fn over(&self, a: f64, b: f64) -> Vec<f64> {
        let mut c = self.coefficients.clone();
        let shift = a - self.start;
        let n = c.len();
        for i in 0..n {
            for j in (i..n.saturating_sub(1)).rev() {
                c[j] += shift * c[j + 1];
            }
        }
        let h = b - a;
        let mut scale = 1.;
        for coefficient in &mut c {
            *coefficient *= scale;
            scale *= h;
        }
        c
    }
}

/// A Bézier patch of a canal's surface over `s` from the first number to the second, as its rows of
/// weighted control points.
type PatchRows = (f64, f64, Vec<Vec<Homogeneous<Vector3>>>);

/// Pieces of a radius law, each where it starts and ends along the line and its radius there.
type RadiusPieces = Vec<(f64, f64, Radius)>;

/// The surface of the balls along a line between two planes, as the line, the move of the ball's
/// centre per unit of radius, and the unit directions from the centre to where it touches each
/// plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Canal {
    /// The point of the line where `s` is zero.
    origin: Point3,
    /// The line's unit direction.
    along: Vector3,
    /// The ball's centre moves by this for each unit of radius.
    centre: Vector3,
    contacts: [Vector3; 2],
    /// `±1`, so that the circle's tangent at the first contact turns towards the second.
    turn: f64,
}

/// How many times a piece is halved to make its weights positive or to prove it regular.
const MOST_HALVINGS: usize = 8;

impl Canal {
    /// The canal of the balls inside the part (convex) or outside it, along the line through
    /// `origin` with unit direction `along`, between the planes with outward unit `normals`.
    pub fn new(
        origin: Point3,
        along: Vector3,
        normals: [Vector3; 2],
        convex: bool,
        tolerance: f64,
    ) -> Result<Self, SurfacingError> {
        let centre = crate::fillet_axis(
            &Point3::ZERO,
            &along,
            &normals[0],
            &normals[1],
            1.,
            convex,
            tolerance,
        )?;
        let contacts = match convex {
            true => normals,
            false => normals.map(|n| -n),
        };
        let turn = along.dot(contacts[0].cross(contacts[1]));
        if rounding::sign(turn, rounding::of(1.)) == rounding::Sign::Zero {
            return Err(SurfacingError::Invalid("an edge between parallel faces"));
        }
        Ok(Self {
            origin,
            along,
            centre,
            contacts,
            turn: turn.signum(),
        })
    }

    /// The unit direction of the line the balls' centres follow.
    pub fn along(&self) -> Vector3 {
        self.along
    }

    /// The record of the canal over the pieces, each `(from, to, radius)`, for the surface
    /// [`Canal::surface`] builds of them.
    pub fn record(&self, pieces: &[(f64, f64, &Radius)]) -> CanalRecord {
        CanalRecord {
            origin: self.origin,
            along: self.along,
            centre: self.centre,
            contacts: self.contacts,
            pieces: pieces
                .iter()
                .map(|(from, to, radius)| CanalPiece {
                    from: *from,
                    to: *to,
                    start: radius.start,
                    coefficients: radius.coefficients.clone(),
                })
                .collect(),
        }
    }

    /// The canal and its pieces that `record` holds. Refuses contacts that do not turn about the
    /// line.
    pub fn from_record(record: &CanalRecord) -> Result<(Self, RadiusPieces), SurfacingError> {
        let turn = record
            .along
            .dot(record.contacts[0].cross(record.contacts[1]));
        if rounding::sign(turn, rounding::of(1.)) == rounding::Sign::Zero {
            return Err(SurfacingError::Invalid(
                "a canal whose contacts are parallel",
            ));
        }
        let canal = Self {
            origin: record.origin,
            along: record.along,
            centre: record.centre,
            contacts: record.contacts,
            turn: turn.signum(),
        };
        let pieces = record
            .pieces
            .iter()
            .map(|p| {
                (
                    p.from,
                    p.to,
                    Radius {
                        start: p.start,
                        coefficients: p.coefficients.clone(),
                    },
                )
            })
            .collect();
        Ok((canal, pieces))
    }

    /// The canal of the same balls' centres with each radius `by` larger, in the same parameters,
    /// for radii grown by `by` with [`Radius::grown`]: its points are this canal's moved by `by`
    /// along the directions from the balls' centres.
    pub fn grown(&self, by: f64) -> Self {
        Self {
            origin: self.origin - self.centre * by,
            ..*self
        }
    }

    /// The unit directions from a ball's centre to where it touches each plane.
    pub fn contacts(&self) -> [Vector3; 2] {
        self.contacts
    }

    /// The centre of the ball of radius `r` at `s`.
    pub fn centre(&self, s: f64, r: f64) -> Point3 {
        self.origin + self.along * s + self.centre * r
    }

    /// Where the ball of radius `r` at `s` touches plane `i`.
    pub fn contact(&self, i: usize, s: f64, r: f64) -> Point3 {
        self.centre(s, r) + self.contacts[i] * r
    }

    /// The unit direction from a ball's centre to the point at `t` of its arc from the first
    /// contact to the second, where the radius changes by `slope` per length.
    pub fn direction(&self, slope: f64, t: f64) -> Vector3 {
        let [a, b] = self.contacts;
        let tangent = (self.along + self.centre * slope).cross(a) * self.turn;
        let v = tangent * (1. - t) + (b - a) * t;
        a - v * (2. * a.dot(v) / v.length_squared())
    }

    /// The point at `s` and `t` of the canal of `radius`.
    pub fn point(&self, radius: &Radius, s: f64, t: f64) -> Point3 {
        let r = radius.at(s);
        self.centre(s, r) + self.direction(radius.slope(s), t) * r
    }

    /// The point of the arc at `s` halfway between the contacts, on the ball of radius `r`
    /// changing by `slope`: the arc's point on the plane that halves the angle between the planes.
    pub fn arc_middle(&self, s: f64, r: f64, slope: f64) -> Point3 {
        let a = self.along + self.centre * slope;
        let speed = a.length_squared();
        // The circle in the directions from the ball's centre, and the middle of the chord.
        let centre = a * (-slope / speed);
        let across = ((speed - slope * slope) / speed).sqrt();
        let chord = (self.contacts[0] + self.contacts[1]) * 0.5 - centre;
        self.centre(s, r) + (centre + chord.normalize() * across) * r
    }

    /// The curve where the canal of the pieces, each `(from, to, radius)` and each starting where
    /// the one before ends, touches plane `i`, its `u` running with `s`.
    pub fn contact_curve(
        &self,
        i: usize,
        pieces: &[(f64, f64, &Radius)],
    ) -> Result<golf_core::nurbs::NurbsCurve, SurfacingError> {
        let degree = pieces
            .iter()
            .map(|(_, _, r)| r.coefficients.len().saturating_sub(1).max(1))
            .max()
            .ok_or(SurfacingError::Invalid("a canal of no pieces"))?;
        let step = self.centre + self.contacts[i];
        let mut points = Vec::new();
        let mut knots = vec![pieces[0].0; degree + 1];
        for (k, &(from, to, radius)) in pieces.iter().enumerate() {
            let mut b = radius.bernstein(from, to);
            elevate(&mut b, degree);
            let skip = usize::from(k > 0);
            points.extend(b.iter().enumerate().skip(skip).map(|(j, r)| {
                self.origin
                    + self.along * (from + (to - from) * j as f64 / degree as f64)
                    + step * *r
            }));
            let count = if k + 1 == pieces.len() {
                degree + 1
            } else {
                degree
            };
            knots.extend(std::iter::repeat_n(to, count));
        }
        let knots = KnotVector::new(knots, degree, false)?;
        Ok(golf_core::nurbs::NurbsCurve::new(knots, points, None)?)
    }

    /// The characteristic circle at `s` of the ball of radius `r` changing by `slope`: its centre,
    /// its unit normal along the centre's motion, and its radius.
    pub fn circle(&self, s: f64, r: f64, slope: f64) -> (Point3, Vector3, f64) {
        let a = self.along + self.centre * slope;
        let speed = a.length_squared();
        let centre = self.centre(s, r) - a * (r * slope / speed);
        (
            centre,
            a / speed.sqrt(),
            r * ((speed - slope * slope) / speed).sqrt(),
        )
    }

    /// The canal over the pieces, each `(from, to, radius)` and each starting where the one before
    /// ends, as one surface: `u` is `s` and `v` runs from the first contact at 0 to the second
    /// at 1. The radii must join with their slopes for the surface to be smooth across the joins.
    /// Refuses a piece that could not be proven regular, where its balls' envelope may fold, or
    /// whose radius could not be proven positive.
    pub fn surface(&self, pieces: &[(f64, f64, &Radius)]) -> Result<NurbsSurface, SurfacingError> {
        let degree = pieces
            .iter()
            .map(|(_, _, r)| r.coefficients.len().saturating_sub(1).max(1))
            .max()
            .ok_or(SurfacingError::Invalid("a canal of no pieces"))?;
        let p = 3 * degree - 2;
        if p > golf_core::nurbs::MAX_DEGREE {
            return Err(SurfacingError::Unsupported(
                "a canal whose radius is of this degree",
            ));
        }
        let mut patches = Vec::new();
        let mut sign = None;
        for &(from, to, radius) in pieces {
            if to.partial_cmp(&from) != Some(core::cmp::Ordering::Greater) {
                return Err(SurfacingError::Invalid("a canal piece of no length"));
            }
            self.split_piece(from, to, radius, degree, p, 0, &mut patches, &mut sign)?;
        }
        let rows = patches.len() * p + 1;
        let mut net = Vec::with_capacity(rows * 3);
        let mut knots = vec![patches[0].0; p + 1];
        for (k, (_, to, grid)) in patches.iter().enumerate() {
            for (i, row) in grid.iter().enumerate() {
                if i == 0 && k > 0 {
                    // The row both patches share: the average of the two, equal to rounding.
                    let start = net.len() - 3;
                    for (j, h) in row.iter().enumerate() {
                        let before: &mut Homogeneous<Vector3> = &mut net[start + j];
                        *before = (*before + *h) * 0.5;
                    }
                    continue;
                }
                net.extend(row.iter().copied());
            }
            let count = if k + 1 == patches.len() { p + 1 } else { p };
            knots.extend(std::iter::repeat_n(*to, count));
        }
        let u = KnotVector::new(knots, p, false)?;
        let v = KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)?;
        Ok(NurbsSurface::from_homogeneous(u, v, net)?)
    }

    /// Adds the patches of `radius` from `from` to `to`, halving the piece where a weight is not
    /// positive or its regularity is not proven, and checking each patch turns the same way.
    #[allow(clippy::too_many_arguments)]
    fn split_piece(
        &self,
        from: f64,
        to: f64,
        radius: &Radius,
        degree: usize,
        p: usize,
        depth: usize,
        patches: &mut Vec<PatchRows>,
        sign: &mut Option<rounding::Sign>,
    ) -> Result<(), SurfacingError> {
        // The regularity below is decided for balls of positive radius.
        let (least, most) = radius.hull(from, to);
        if rounding::sign(least, rounding::over(degree + 1, most)) != rounding::Sign::Positive {
            let ends_positive = [from, to].into_iter().all(|s| {
                rounding::sign(radius.at(s), rounding::over(degree + 1, most))
                    == rounding::Sign::Positive
            });
            if !ends_positive || depth >= MOST_HALVINGS {
                return Err(SurfacingError::Invalid(
                    "a canal whose radius is not positive all along it",
                ));
            }
            let middle = (from + to) / 2.;
            self.split_piece(from, middle, radius, degree, p, depth + 1, patches, sign)?;
            return self.split_piece(middle, to, radius, degree, p, depth + 1, patches, sign);
        }
        let patch = Patch::new(self, from, to, radius, degree);
        let weights = patch.w.bernstein(p, 2);
        let weights_size = weights.max_abs();
        let positive = weights.c.iter().flatten().all(|w| {
            rounding::sign(*w, rounding::over(p + 1, weights_size)) == rounding::Sign::Positive
        });
        let turns = match positive {
            true => patch.regular(),
            false => None,
        };
        let middle = (from + to) / 2.;
        let Some(turns) = turns else {
            if depth >= MOST_HALVINGS {
                return Err(match positive {
                    true => SurfacingError::Invalid(
                        "a radius law that bends too sharply for its fillet, whose balls' \
                         envelope may fold",
                    ),
                    false => SurfacingError::Unsupported("a canal whose weights stay negative"),
                });
            }
            self.split_piece(from, middle, radius, degree, p, depth + 1, patches, sign)?;
            return self.split_piece(middle, to, radius, degree, p, depth + 1, patches, sign);
        };
        match sign {
            Some(s) if *s != turns => {
                return Err(SurfacingError::Invalid(
                    "a radius law whose fillet turns over along the edge",
                ));
            }
            _ => *sign = Some(turns),
        }
        let points = patch.x.bernstein(p, 2);
        let grid = points
            .c
            .iter()
            .zip(&weights.c)
            .map(|(row, ws)| {
                row.iter()
                    .zip(ws)
                    .map(|(x, w)| Homogeneous {
                        weighted: *x,
                        weight: *w,
                    })
                    .collect()
            })
            .collect();
        patches.push((from, to, grid));
        Ok(())
    }
}

/// Where a plane cuts a canal, fitted: the curve from the first contact to the second; how far it
/// may be from the plane and from the canal, proven; and the least and greatest `s` of the balls
/// whose characteristic circles that distance is measured to.
#[derive(Clone, Debug)]
pub struct PlaneCut {
    /// The fitted curve, from the first contact to the second.
    pub curve: golf_core::nurbs::NurbsCurve<Vector3>,
    /// How far, in millimetres, the curve may be from the plane and from the canal, proven.
    pub error: f64,
    /// The least `s` of the balls the error is measured to.
    pub low: f64,
    /// The greatest `s` of the balls the error is measured to.
    pub high: f64,
}

/// How many equal steps of `t` a cut is first fitted through.
const FIRST_CUT_STEPS: usize = 8;

/// The most equal steps of `t` a cut is fitted through before it is refused.
const MOST_CUT_STEPS: usize = 1 << 9;

/// How many equal steps of a piece of a cut the signs of its balls' `s` less the end of a piece of
/// radius are found at, to find where it crosses that end.
const CROSSING_SAMPLES: usize = 16;

/// How many times the step where the balls' `s` crosses the end of a piece of radius is halved.
const CROSSING_HALVINGS: usize = 60;

/// The most iterations the `s` of a point of a cut is solved in.
const CUT_ITERATIONS: usize = 60;

impl Canal {
    /// Where the plane through `point` with unit `normal` cuts the canal of the pieces, each
    /// `(from, to, radius)` and each starting where the one before ends with its value and slope,
    /// whose contacts cross it at `crossings`: a cubic through points of the cut at equal steps of
    /// `t`, with as many steps as bring its proven error within `need`, in parts joined where the
    /// cut crosses from one piece to the next, its knot repeated three times there. Past the
    /// pieces, the first or last piece's radius runs on.
    ///
    /// The error is the larger of the curve's distance from the plane, from its control points,
    /// and its distance from the canal, bounded over each of its pieces from polynomials that
    /// vanish on the canal, split where the balls they are measured to cross from one piece of
    /// radius to the next.
    pub fn plane_cut(
        &self,
        pieces: &[(f64, f64, &Radius)],
        point: Point3,
        normal: Vector3,
        crossings: [f64; 2],
        need: f64,
    ) -> Result<PlaneCut, SurfacingError> {
        let radius = |s: f64| radius_at(pieces, s);
        let [a, b] = [0, 1].map(|i| {
            radius(crossings[i]).map(|r| self.contact(i, crossings[i], r.at(crossings[i])))
        });
        let ends = [a?, b?];
        let size = rounding::size_of([point, ends[0], ends[1]])
            + rounding::range_size(crossings[0], crossings[1]);
        // An error in the `s` of a point moves it off the plane of its ball's characteristic
        // circle by up to |c'| times as much, which the error bound below takes 1 + 2 |c'| times.
        let steepest = crossings
            .iter()
            .map(|s| radius(*s).map(|r| r.slope(*s).abs()))
            .try_fold(0_f64, |most, k| k.map(|k| most.max(k)))?;
        let speed = 1. + self.centre.length() * steepest;
        let stop = rounding::stop(need / (1. + 2. * speed), size);
        let off = |s: f64, t: f64| -> Result<f64, SurfacingError> {
            Ok((self.point(radius(s)?, s, t) - point).dot(normal))
        };
        // How fast the point moves across the plane along `s`, but for the turn of its direction.
        let rate = |s: f64, t: f64| -> Result<f64, SurfacingError> {
            let k = radius(s)?.slope(s);
            Ok((self.along + (self.centre + self.direction(k, t)) * k).dot(normal))
        };
        let solve = |t: f64, guess: f64| -> Result<f64, SurfacingError> {
            let (mut s0, mut g0) = (guess, off(guess, t)?);
            let first = rate(s0, t)?;
            if rounding::sign(first, rounding::of(1.)) == rounding::Sign::Zero {
                return Err(SurfacingError::Unsupported(
                    "a plane cut of a canal that runs along the plane",
                ));
            }
            let mut s1 = s0 - g0 / first;
            let mut g1 = off(s1, t)?;
            for _ in 0..CUT_ITERATIONS {
                if (s1 - s0).abs() <= stop || g1 == 0. {
                    return Ok(s1);
                }
                if g1 == g0 {
                    break;
                }
                let s2 = s1 - g1 * (s1 - s0) / (g1 - g0);
                (s0, g0) = (s1, g1);
                s1 = s2;
                g1 = off(s1, t)?;
            }
            Err(SurfacingError::Unsupported(
                "a plane cut of a canal whose points could not be solved",
            ))
        };
        // Where the cut crosses from one piece of radius to the next, the fit is split, so that
        // each part interpolates a cut whose curvature does not jump.
        let mut nodes = vec![(0., crossings[0])];
        for &(_, k, before) in &pieces[..pieces.len().saturating_sub(1)] {
            let off = |t: f64| (self.point(before, k, t) - point).dot(normal);
            for j in 0..CROSSING_SAMPLES {
                let (mut a, mut b) = (
                    j as f64 / CROSSING_SAMPLES as f64,
                    (j + 1) as f64 / CROSSING_SAMPLES as f64,
                );
                if (off(a) < 0.) == (off(b) < 0.) {
                    continue;
                }
                for _ in 0..CROSSING_HALVINGS {
                    let middle = (a + b) / 2.;
                    match (off(a) < 0.) == (off(middle) < 0.) {
                        true => a = middle,
                        false => b = middle,
                    }
                }
                let t = (a + b) / 2.;
                if 0. < t && t < 1. {
                    nodes.push((t, k));
                }
            }
        }
        nodes.push((1., crossings[1]));
        nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut steps = FIRST_CUT_STEPS;
        loop {
            let mut curves = Vec::with_capacity(nodes.len() - 1);
            let mut values = Vec::with_capacity(nodes.len() - 1);
            let mut reached = 0.;
            for w in nodes.windows(2) {
                let [(t0, s0), (t1, s1)] = [w[0], w[1]];
                let t = |j: usize| t0 + (t1 - t0) * j as f64 / steps as f64;
                let mut along = Vec::with_capacity(steps + 1);
                let mut guess = s0;
                for j in 0..=steps {
                    let s = match j {
                        0 => s0,
                        _ if j == steps => s1,
                        _ => solve(t(j), guess)?,
                    };
                    guess = s;
                    along.push(s);
                }
                let points = along
                    .iter()
                    .enumerate()
                    .map(|(j, s)| Ok(self.point(radius(*s)?, *s, t(j))))
                    .collect::<Result<Vec<_>, SurfacingError>>()?;
                let length = points
                    .windows(2)
                    .map(|w| (w[1] - w[0]).length())
                    .sum::<f64>();
                let parameters = (0..=steps)
                    .map(|j| reached + length * j as f64 / steps as f64)
                    .collect::<Vec<_>>();
                reached += length;
                // At the cut's ends, the cut's derivatives where it leaves each contact, so that
                // the curve leaves it as the cut does.
                // The parameter runs `length` over the part's `t`.
                let scale = (t1 - t0) / length;
                let at_end = [(t0 == 0.).then_some(0), (t1 == 1.).then_some(1)];
                let [first, last] = at_end.map(|i| {
                    i.and_then(|i| self.cut_leaving(i, crossings[i], normal, scale, pieces))
                });
                let ends = [first.transpose()?, last.transpose()?];
                curves.push(golf_core::nurbs::NurbsCurve::interpolate(
                    &parameters,
                    &points,
                    3,
                    ends.map(|e| e.map(|(d, _)| d)),
                )?);
                let ss = along.iter().map(|s| Vector1::new(*s)).collect::<Vec<_>>();
                // The `s` of the balls each point is measured to, on the curve's knots.
                values.push(golf_core::nurbs::NurbsCurve::interpolate(
                    &parameters,
                    &ss,
                    3,
                    ends.map(|e| e.map(|(_, k)| Vector1::new(k))),
                )?);
            }
            let curve = joined(curves)?;
            let balls = joined(values)?;
            let plane = curve
                .control_points()
                .map(|p| (p - point).dot(normal).abs())
                .fold(0., f64::max)
                + rounding::over(4, size);
            let mut error = plane;
            for (piece, s) in curve.bezier_segments().iter().zip(balls.bezier_segments()) {
                let x = piece.points.iter().map(|h| h.point()).collect::<Vec<_>>();
                let s = s.points.iter().map(|h| h.point().0).collect::<Vec<_>>();
                error = error.max(self.segment_error(pieces, &x, &s, size)?);
            }
            if error <= need {
                let (low, high) = balls
                    .control_points()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), s| {
                        (lo.min(s.0), hi.max(s.0))
                    });
                return Ok(PlaneCut {
                    curve,
                    error,
                    low,
                    high,
                });
            }
            if steps >= MOST_CUT_STEPS {
                return Err(SurfacingError::Unsupported(
                    "a plane cut of a canal that could not be fitted within its need",
                ));
            }
            steps *= 2;
        }
    }

    /// The derivative along `t` of the cut by the plane with unit `normal` where it meets contact
    /// `i` at `s`, its `t` there 0 or 1, and the derivative of its balls' `s`, each times `scale`;
    /// `None` where the contact runs along the plane.
    ///
    /// The cut's point is the canal's point at `t` of the ball at `s(t)` that keeps it on the
    /// plane. At a contact the direction from the ball's centre is the contact's whatever the
    /// radius's slope, so the point moves by `p = e + (w + m) r'` for each unit of `s`, and by
    /// `r ∂d/∂t` for each of `t`; `s` changes by `-r ∂d/∂t · n / (p · n)` for each unit of `t`.
    fn cut_leaving(
        &self,
        i: usize,
        s: f64,
        normal: Vector3,
        scale: f64,
        pieces: &[(f64, f64, &Radius)],
    ) -> Option<Result<(Vector3, f64), SurfacingError>> {
        let radius = match radius_at(pieces, s) {
            Ok(radius) => radius,
            Err(e) => return Some(Err(e)),
        };
        let slope = radius.slope(s);
        let p = self.along + (self.centre + self.contacts[i]) * slope;
        let rate = p.dot(normal);
        if rounding::sign(rate, rounding::of(p.length())) == rounding::Sign::Zero {
            return None;
        }
        let turning = self.direction_dt(slope, i as f64) * radius.at(s);
        let s_t = -turning.dot(normal) / rate;
        Some(Ok(((p * s_t + turning) * scale, s_t * scale)))
    }

    /// The derivative along `t` of [`Canal::direction`].
    fn direction_dt(&self, slope: f64, t: f64) -> Vector3 {
        let [a, b] = self.contacts;
        let tangent = (self.along + self.centre * slope).cross(a) * self.turn;
        let v = tangent * (1. - t) + (b - a) * t;
        let dv = (b - a) - tangent;
        let n = v.length_squared();
        let k = 2. * a.dot(v) / n;
        let dk = 2. * a.dot(dv) / n - 4. * a.dot(v) * v.dot(dv) / (n * n);
        -(dv * k + v * dk)
    }

    /// How far the Bézier piece with control points `x` may be from the canal of the pieces, where
    /// `s`, the control values of a Bézier polynomial of the same parameter and degree, gives the
    /// ball each of its points is measured to; `size` is the size of the coordinates.
    ///
    /// Where the control values of `s` stay over one piece of radius, the error is bounded from
    /// polynomials that vanish on that piece's canal. Otherwise the piece of curve is split where
    /// `s` crosses an end of a piece of radius, each part is bounded against the piece of radius
    /// its middle is over, and the rounding of the splitting is added.
    pub fn segment_error(
        &self,
        pieces: &[(f64, f64, &Radius)],
        x: &[Vector3],
        s: &[f64],
        size: f64,
    ) -> Result<f64, SurfacingError> {
        let (low, high) = s
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(*v), hi.max(*v))
            });
        let last = pieces.len().saturating_sub(1);
        let knots = pieces[..last]
            .iter()
            .map(|p| p.1)
            .filter(|k| low < *k && *k < high)
            .collect::<Vec<_>>();
        if knots.is_empty() {
            return self.piece_error(radius_at(pieces, (low + high) / 2.)?, x, s, size);
        }
        let value = |u: f64| bezier_split(s, u).0.last().copied().unwrap_or(f64::NAN);
        let mut cuts = vec![0., 1.];
        for k in knots {
            let off = |u: f64| value(u) - k;
            for j in 0..CROSSING_SAMPLES {
                let (mut a, mut b) = (
                    j as f64 / CROSSING_SAMPLES as f64,
                    (j + 1) as f64 / CROSSING_SAMPLES as f64,
                );
                if (off(a) < 0.) == (off(b) < 0.) {
                    continue;
                }
                for _ in 0..CROSSING_HALVINGS {
                    let middle = (a + b) / 2.;
                    match (off(a) < 0.) == (off(middle) < 0.) {
                        true => a = middle,
                        false => b = middle,
                    }
                }
                cuts.push((a + b) / 2.);
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        let mut error = 0_f64;
        for w in cuts.windows(2) {
            let (u0, u1) = (w[0], w[1]);
            let middle = value((u0 + u1) / 2.);
            let k = pieces
                .iter()
                .position(|(a, b, _)| *a <= middle && middle <= *b)
                .unwrap_or(if middle < pieces[0].0 { 0 } else { last });
            let (from, to, radius) = pieces[k];
            let lowest = if k == 0 { f64::NEG_INFINITY } else { from };
            let highest = if k == last { f64::INFINITY } else { to };
            let part = bezier_part(x, u0, u1);
            let balls = bezier_part(s, u0, u1)
                .into_iter()
                .map(|v| v.clamp(lowest, highest))
                .collect::<Vec<_>>();
            error = error.max(self.piece_error(radius, &part, &balls, size)?);
        }
        Ok(error + rounding::over(4 * x.len(), size))
    }

    /// How far the Bézier piece with control points `x` may be from the canal of `radius`,
    /// where `s`, the control values of a Bézier polynomial of the same parameter, gives the ball
    /// each of its points is measured to; `size` is the size of the coordinates.
    ///
    /// For a point `x` and the ball at `s`, of centre `c` and radius `r`, `Ψ = |x - c|² - r²` and
    /// `Γ = (x - c) · c' + r r'` (primes along `s`) vanish where `x` is on the ball's
    /// characteristic circle. `x` is `|Γ| / |c'|` from the circle's plane, which `|c'| ≥ 1` keeps
    /// within `|Γ|`, and the point `k` of the circle in the half-plane through `x` and the circle's
    /// axis is then within `b + |c'| (|Ψ| + b (2 r + b)) / r` of `x`: across the axis, the two
    /// differ by `(Ψ - (z² - Z²)) / (√(ρ² - z²) + √(r² - Z²))`, with `z` and `Z` their heights
    /// along the axis and `ρ = |x - c|`, and `√(r² - Z²) = r √(|c'|² - r'²) / |c'| ≥ r / |c'|`.
    /// `Ψ` and `Γ` are polynomials along the piece, so their Bernstein coefficients bound them.
    fn piece_error(
        &self,
        radius: &Radius,
        x: &[Vector3],
        s: &[f64],
        size: f64,
    ) -> Result<f64, SurfacingError> {
        let (low, high) = s
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(*v), hi.max(*v))
            });
        let slope = radius.derivative();
        let (least, most) = radius.hull(low, high);
        if rounding::sign(least, rounding::over(4, most)) != rounding::Sign::Positive {
            return Err(SurfacingError::Unsupported(
                "a plane cut of a canal where its radius may not be positive",
            ));
        }
        let (slope_least, slope_most) = slope.hull(low, high);
        let steepest = slope_least.abs().max(slope_most.abs());
        // |c'| = |e + w r'| with e across w.
        let speed = 1. + self.centre.length() * steepest;
        // Worked relative to the piece's first point, so that the rounding is of the ball's size.
        let origin = x[0];
        let x = Poly2::along_u(power(&x.iter().map(|p| *p - origin).collect::<Vec<_>>()));
        let s = power(s);
        let r = radius.composed(&s);
        let r_s = slope.composed(&s);
        let centre = Poly2::constant(self.origin - origin)
            .sum(&Poly2::along_u(s).scaled(self.along))
            .sum(&r.scaled(self.centre));
        let q = x.sum(&centre.times(-1.));
        let c_s = Poly2::constant(self.along).sum(&r_s.scaled(self.centre));
        let psi = q.dot(&q).sum(&r.product(&r, |a, b| a * b).times(-1.));
        let gamma = q.dot(&c_s).sum(&r.product(&r_s, |a, b| a * b));
        let largest = |p: &Poly2<f64>| p.bernstein(p.degrees().0, 0).max_abs();
        // Each coefficient is a sum of products of the factors' coefficients, then a sum of those
        // in the change to Bernstein coefficients; and the first point's place adds its rounding to
        // `q`.
        let (q_most, r_most) = (q.max_abs(), r.max_abs());
        let (c_most, r_s_most) = (c_s.max_abs(), r_s.max_abs());
        let terms = q.count().max(r.count());
        let placed = rounding::over(x.count(), size);
        let psi_error = rounding::over(psi.count() * terms, q_most * q_most + r_most * r_most)
            + 2. * q_most * placed;
        let gamma_error =
            rounding::over(gamma.count() * terms, q_most * c_most + r_most * r_s_most)
                + c_most * placed;
        let b = largest(&gamma) + gamma_error;
        let psi = largest(&psi) + psi_error;
        Ok(b + speed * (psi + b * (2. * most + b)) / least)
    }
}

/// The cubic curves `parts`, each starting at the parameter and the point where the one before
/// ends, as one curve whose knot at each join is repeated three times.
fn joined<V: golf_spaces::Coords>(
    parts: Vec<golf_core::nurbs::NurbsCurve<V>>,
) -> Result<golf_core::nurbs::NurbsCurve<V>, SurfacingError> {
    let mut parts = parts.into_iter();
    let first = parts
        .next()
        .ok_or(SurfacingError::Invalid("a cut of no parts"))?;
    let mut knots = first.knots().knots().to_vec();
    let mut points = first.control_points().collect::<Vec<_>>();
    for part in parts {
        knots.pop();
        knots.extend(part.knots().knots().iter().skip(4));
        points.extend(part.control_points().skip(1));
    }
    let knots = KnotVector::new(knots, 3, false)?;
    Ok(golf_core::nurbs::NurbsCurve::new(knots, points, None)?)
}

/// The radius of the piece over `s`, or of the first or last piece where `s` is before or after
/// them all.
pub fn radius_at<'a>(
    pieces: &[(f64, f64, &'a Radius)],
    s: f64,
) -> Result<&'a Radius, SurfacingError> {
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return Err(SurfacingError::Invalid("a canal of no pieces"));
    };
    Ok(pieces
        .iter()
        .find(|(a, b, _)| *a <= s && s <= *b)
        .map_or(if s < first.0 { first.2 } else { last.2 }, |p| p.2))
}

/// The control points of the Bézier piece with control points `x` from `u0` to `u1` of its
/// parameter, by de Casteljau's steps.
fn bezier_part<T: Copy + Add<Output = T> + Mul<f64, Output = T>>(
    x: &[T],
    u0: f64,
    u1: f64,
) -> Vec<T> {
    // The piece up to `u1`, then that piece from `u0 / u1` of it.
    let (left, _) = bezier_split(x, u1);
    match u1 > 0. {
        true => bezier_split(&left, u0 / u1).1,
        false => left,
    }
}

/// The control points of the Bézier piece with control points `x` before `u` and after it.
fn bezier_split<T: Copy + Add<Output = T> + Mul<f64, Output = T>>(
    x: &[T],
    u: f64,
) -> (Vec<T>, Vec<T>) {
    let mut row = x.to_vec();
    let mut left = vec![row[0]];
    let mut right = vec![row[row.len() - 1]];
    while row.len() > 1 {
        row = row.windows(2).map(|w| w[0] * (1. - u) + w[1] * u).collect();
        left.push(row[0]);
        right.push(row[row.len() - 1]);
    }
    right.reverse();
    (left, right)
}

/// The power coefficients in `u` of the Bézier polynomial with control values `b` over 0 to 1.
fn power<T: Coefficient>(b: &[T]) -> Vec<T> {
    let n = b.len() - 1;
    (0..=n)
        .map(|k| {
            let sum = (0..=k).fold(T::default(), |sum, i| {
                let sign = if (k - i) % 2 == 0 { 1. } else { -1. };
                sum + b[i] * (sign * binomial(k, i))
            });
            sum * binomial(n, k)
        })
        .collect()
}

/// The polynomials of one piece of canal in `u` from 0 to 1 over the piece and in `t`: the
/// homogeneous point `x`, its weight `w`, and what its regularity is decided from.
struct Patch {
    x: Poly2<Vector3>,
    w: Poly2<f64>,
    /// `r(u)`.
    r: Poly2<f64>,
    /// The centre's derivative in `u`.
    centre_u: Poly2<Vector3>,
    /// The unnormalised direction from the centre: `w` times the unit direction.
    n: Poly2<Vector3>,
}

impl Patch {
    fn new(canal: &Canal, from: f64, to: f64, radius: &Radius, degree: usize) -> Self {
        let h = to - from;
        let mut rc = radius.over(from, to);
        rc.resize(degree + 1, 0.);
        let r = Poly2::along_u(rc.clone());
        // dr/ds in u.
        let slope = Poly2::along_u(
            (1..rc.len())
                .map(|k| rc[k] * k as f64 / h)
                .collect::<Vec<_>>(),
        );
        let [a, b] = canal.contacts;
        let e = canal.along;
        let centre =
            Poly2::along_u(vec![canal.origin + e * from, e * h]).sum(&r.scaled(canal.centre));
        let centre_u = centre.du();
        // d0 = turn (e + slope w) × a, in t's power basis with v = d0 + t (d1 - d0).
        let d0 = Poly2::constant(e.cross(a) * canal.turn)
            .sum(&slope.scaled(canal.centre.cross(a) * canal.turn));
        let d1 = Poly2::constant(b - a);
        let v = d0.sum(&d1.sum(&d0.times(-1.)).times_t());
        let w = v.dot(&v);
        // a · v = t (a · b - 1), since d0 is across a.
        let along_a = Poly2::constant(a.dot(b) - 1.).times_t();
        let n = w.scaled(a).sum(&along_a.product(&v, |s, x| x * (-2. * s)));
        let x = w
            .product(&centre, |s, x| x * s)
            .sum(&r.product(&n, |s, x| x * s));
        Self {
            x,
            w,
            r,
            centre_u,
            n,
        }
    }

    /// The sign of `(x_u × x_t) · n` over the patch, where every box of it is proven to have that
    /// sign, or `None`. It is the sign of
    /// `w (c_u × n_t) · n + r (n_u × n_t) · n`, from `x = c + r n / w`.
    fn regular(&self) -> Option<rounding::Sign> {
        let n_t = self.n.dt();
        let n_u = self.n.du();
        let first = self.centre_u.product(&n_t, |a, b| a.cross(b)).dot(&self.n);
        let second = n_u.product(&n_t, |a, b| a.cross(b)).dot(&self.n);
        let g = self
            .w
            .product(&first, |a, b| a * b)
            .sum(&self.r.product(&second, |a, b| a * b));
        let (du, dt) = g.degrees();
        let grid = g.bernstein(du, dt);
        // Each coefficient is a sum of products, each at most the product of its factors' largest
        // coefficients.
        let size = self.w.max_abs() * self.centre_u.max_abs() * n_t.max_abs() * self.n.max_abs()
            + self.r.max_abs() * n_u.max_abs() * n_t.max_abs() * self.n.max_abs();
        let terms = (self.w.count() * self.centre_u.count() + self.r.count() * n_u.count())
            * n_t.count()
            * self.n.count()
            * (du + 1)
            * (dt + 1);
        prove_sign(grid.c, rounding::over(terms, size), 0)
    }
}

/// The one sign of the polynomial whose Bernstein coefficients are `grid` over its box, halving the
/// box in turn along each direction where its coefficients do not all have one sign beyond `bound`.
fn prove_sign(grid: Vec<Vec<f64>>, bound: f64, depth: usize) -> Option<rounding::Sign> {
    let signs = grid
        .iter()
        .flatten()
        .map(|c| rounding::sign(*c, bound))
        .collect::<Vec<_>>();
    let first = signs[0];
    if matches!(first, rounding::Sign::Positive | rounding::Sign::Negative)
        && signs.iter().all(|s| *s == first)
    {
        return Some(first);
    }
    if depth >= 2 * MOST_HALVINGS {
        return None;
    }
    let (low, high) = match depth % 2 {
        0 => split_rows(&grid),
        _ => {
            let transposed = transpose(&grid);
            let (low, high) = split_rows(&transposed);
            (transpose(&low), transpose(&high))
        }
    };
    let low = prove_sign(low, bound, depth + 1)?;
    let high = prove_sign(high, bound, depth + 1)?;
    (low == high).then_some(low)
}

fn transpose(grid: &[Vec<f64>]) -> Vec<Vec<f64>> {
    (0..grid[0].len())
        .map(|j| grid.iter().map(|row| row[j]).collect())
        .collect()
}

/// The Bernstein coefficients of the two halves of the first direction, by de Casteljau.
fn split_rows(grid: &[Vec<f64>]) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let n = grid.len();
    let mut work = grid.to_vec();
    let mut low = vec![work[0].clone()];
    let mut high = vec![work[n - 1].clone()];
    for level in 1..n {
        for i in 0..n - level {
            work[i] = work[i]
                .iter()
                .zip(&work[i + 1])
                .map(|(a, b)| (a + b) / 2.)
                .collect();
        }
        low.push(work[0].clone());
        high.push(work[n - level - 1].clone());
    }
    high.reverse();
    (low, high)
}

/// A polynomial in `u` and `t`: `c[i][j]` is the coefficient of `u^i t^j`.
#[derive(Clone, Debug)]
struct Poly2<T> {
    c: Vec<Vec<T>>,
}

trait Coefficient: Copy + Default + Add<Output = Self> + Mul<f64, Output = Self> {
    fn magnitude(self) -> f64;
}

impl Coefficient for f64 {
    fn magnitude(self) -> f64 {
        self.abs()
    }
}

impl Coefficient for Vector3 {
    fn magnitude(self) -> f64 {
        self.length()
    }
}

impl<T: Coefficient> Poly2<T> {
    fn constant(value: T) -> Self {
        Self {
            c: vec![vec![value]],
        }
    }

    fn along_u(values: Vec<T>) -> Self {
        Self {
            c: values.into_iter().map(|v| vec![v]).collect(),
        }
    }

    fn degrees(&self) -> (usize, usize) {
        (
            self.c.len() - 1,
            self.c.iter().map(Vec::len).max().unwrap_or(1) - 1,
        )
    }

    fn at(&self, i: usize, j: usize) -> T {
        self.c
            .get(i)
            .and_then(|row| row.get(j))
            .copied()
            .unwrap_or_default()
    }

    fn sum(&self, other: &Self) -> Self {
        let (a, b) = self.degrees();
        let (c, d) = other.degrees();
        Self {
            c: (0..=a.max(c))
                .map(|i| {
                    (0..=b.max(d))
                        .map(|j| self.at(i, j) + other.at(i, j))
                        .collect()
                })
                .collect(),
        }
    }

    fn times(&self, k: f64) -> Self {
        Self {
            c: self
                .c
                .iter()
                .map(|row| row.iter().map(|v| *v * k).collect())
                .collect(),
        }
    }

    fn times_t(&self) -> Self {
        Self {
            c: self
                .c
                .iter()
                .map(|row| {
                    std::iter::once(T::default())
                        .chain(row.iter().copied())
                        .collect()
                })
                .collect(),
        }
    }

    fn product<U: Coefficient, V: Coefficient>(
        &self,
        other: &Poly2<U>,
        f: impl Fn(T, U) -> V,
    ) -> Poly2<V> {
        let (a, b) = self.degrees();
        let (c, d) = other.degrees();
        let mut out = vec![vec![V::default(); b + d + 1]; a + c + 1];
        for (i, row) in self.c.iter().enumerate() {
            for (j, x) in row.iter().enumerate() {
                for (k, other_row) in other.c.iter().enumerate() {
                    for (l, y) in other_row.iter().enumerate() {
                        out[i + k][j + l] = out[i + k][j + l] + f(*x, *y);
                    }
                }
            }
        }
        Poly2 { c: out }
    }

    fn du(&self) -> Self {
        let rows = self
            .c
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, row)| row.iter().map(|v| *v * i as f64).collect())
            .collect::<Vec<_>>();
        match rows.is_empty() {
            true => Self::constant(T::default()),
            false => Self { c: rows },
        }
    }

    fn dt(&self) -> Self {
        Self {
            c: self
                .c
                .iter()
                .map(|row| {
                    let d = row
                        .iter()
                        .enumerate()
                        .skip(1)
                        .map(|(j, v)| *v * j as f64)
                        .collect::<Vec<_>>();
                    match d.is_empty() {
                        true => vec![T::default()],
                        false => d,
                    }
                })
                .collect(),
        }
    }

    fn count(&self) -> usize {
        self.c.iter().map(Vec::len).sum()
    }

    fn max_abs(&self) -> f64 {
        self.c
            .iter()
            .flatten()
            .map(|v| v.magnitude())
            .fold(0., f64::max)
    }

    /// The Bernstein coefficients of degrees `p` in `u` and `q` in `t` on the unit square. The
    /// degrees must be at least the polynomial's.
    fn bernstein(&self, p: usize, q: usize) -> Self {
        let convert = |values: &[T], n: usize| -> Vec<T> {
            (0..=n)
                .map(|i| {
                    (0..=i.min(values.len().saturating_sub(1))).fold(T::default(), |sum, k| {
                        sum + values[k] * (binomial(i, k) / binomial(n, k))
                    })
                })
                .collect()
        };
        let rows = self.c.iter().map(|row| convert(row, q)).collect::<Vec<_>>();
        let columns = (0..=q)
            .map(|j| convert(&rows.iter().map(|row| row[j]).collect::<Vec<_>>(), p))
            .collect::<Vec<_>>();
        Self {
            c: (0..=p)
                .map(|i| columns.iter().map(|column| column[i]).collect())
                .collect(),
        }
    }
}

impl Poly2<f64> {
    fn scaled(&self, v: Vector3) -> Poly2<Vector3> {
        self.product(&Poly2::constant(v), |s, x: Vector3| x * s)
    }
}

impl Poly2<Vector3> {
    fn dot(&self, other: &Self) -> Poly2<f64> {
        self.product(other, |a, b| a.dot(b))
    }
}

/// Raises the Bernstein coefficients `b` to `degree`.
fn elevate(b: &mut Vec<f64>, degree: usize) {
    while b.len() < degree + 1 {
        let n = b.len();
        let raised = (0..=n)
            .map(|i| {
                let t = i as f64 / n as f64;
                let left = if i > 0 { b[i - 1] * t } else { 0. };
                let right = if i < n { b[i] * (1. - t) } else { 0. };
                left + right
            })
            .collect();
        *b = raised;
    }
}

fn binomial(n: usize, k: usize) -> f64 {
    (0..k.min(n - k)).fold(1., |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;

    use super::*;

    /// A box edge along y from the origin, between the planes x = 0 and z = 0 of a box in the
    /// positive octant.
    fn canal() -> Canal {
        Canal::new(
            Point3::ZERO,
            Vector3::Y,
            [-Vector3::X, -Vector3::Z],
            true,
            golf_core::geometry::BASE_TOLERANCE,
        )
        .expect("the planes meet at a right angle")
    }

    /// `r(s) = 4 - 0.4 s + 0.02 s²`, which is 4, 2, 4 at s = 0, 10, 20 as a Bézier law.
    fn quadratic() -> Radius {
        Radius {
            start: 0.,
            coefficients: vec![4., -0.4, 0.02],
        }
    }

    fn cubic() -> Radius {
        // The Bézier law 2, 3, 5, 3 over 0 to 20.
        let b = [2., 3., 5., 3.];
        let c = [
            b[0],
            3. * (b[1] - b[0]),
            3. * (b[2] - 2. * b[1] + b[0]),
            b[3] - 3. * b[2] + 3. * b[1] - b[0],
        ];
        Radius {
            start: 0.,
            coefficients: c
                .iter()
                .enumerate()
                .map(|(k, v)| v / 20f64.powi(k as i32))
                .collect(),
        }
    }

    fn check_on_balls(radius: &Radius, pieces: &[(f64, f64)]) {
        let canal = canal();
        let refs = pieces
            .iter()
            .map(|&(a, b)| (a, b, radius))
            .collect::<Vec<_>>();
        let surface = canal.surface(&refs).expect("the law is gentle enough");
        let (lo, hi) = (pieces[0].0, pieces[pieces.len() - 1].1);
        let bound = rounding::over(64, 30.);
        for i in 0..=40 {
            let s = lo + (hi - lo) * f64::from(i) / 40.;
            let r = radius.at(s);
            let c = canal.centre(s, r);
            let slope = radius.slope(s);
            let a = canal.along + canal.centre * slope;
            for j in 0..=10 {
                let t = f64::from(j) / 10.;
                let x = surface.point(Point2::new(s, t));
                assert!(
                    ((x - c).length() - r).abs() <= bound,
                    "{x:?} at {s}, {t} is off the ball"
                );
                assert!(
                    ((x - c).dot(a) + r * slope).abs() <= bound,
                    "{x:?} at {s}, {t} is off the characteristic circle"
                );
                assert!(
                    (x - canal.point(radius, s, t)).length() <= bound,
                    "the surface and the closed form differ at {s}, {t}"
                );
            }
            for (k, t) in [0., 1.].into_iter().enumerate() {
                let x = surface.point(Point2::new(s, t));
                assert!(
                    (x - canal.contact(k, s, r)).length() <= bound,
                    "{x:?} at {s} is not the contact on plane {k}"
                );
            }
        }
    }

    #[test]
    fn a_quadratic_law_gives_a_surface_on_its_balls_through_their_contacts() {
        check_on_balls(&quadratic(), &[(-2., 22.)]);
    }

    #[test]
    fn a_cubic_law_gives_a_surface_on_its_balls_through_their_contacts() {
        check_on_balls(&cubic(), &[(0., 20.)]);
    }

    #[test]
    fn pieces_of_one_law_join_in_one_surface() {
        check_on_balls(&quadratic(), &[(0., 7.), (7., 20.)]);
    }

    #[test]
    fn the_contacts_are_touched_where_the_ball_meets_each_plane() {
        let canal = canal();
        let x = canal.contact(0, 3., 2.);
        assert_eq!(x, Point3::new(0., 3., 2.));
        assert_eq!(canal.contact(1, 3., 2.), Point3::new(2., 3., 0.));
    }

    #[test]
    fn a_law_that_bends_faster_than_its_balls_can_follow_is_refused() {
        // r = 4 - 3 (s - 2)²: the centres turn towards the edge far more tightly than the radius.
        let sharp = Radius {
            start: 2.,
            coefficients: vec![4., 0., -3.],
        };
        assert_eq!(
            canal().surface(&[(1., 3., &sharp)]).map(|_| ()),
            Err(SurfacingError::Invalid(
                "a radius law that bends too sharply for its fillet, whose balls' envelope may \
                 fold"
            ))
        );
    }

    #[test]
    fn the_characteristic_circle_holds_the_points_of_the_arc() {
        let canal = canal();
        let radius = quadratic();
        let (centre, normal, r) = canal.circle(5., radius.at(5.), radius.slope(5.));
        let bound = rounding::over(16, 10.);
        for j in 0..=8 {
            let x = canal.point(&radius, 5., f64::from(j) / 8.);
            assert!(((x - centre).length() - r).abs() <= bound);
            assert!((x - centre).dot(normal).abs() <= bound);
        }
    }

    #[test]
    fn the_contact_curves_run_through_the_contacts() {
        let canal = canal();
        let radius = cubic();
        let bound = rounding::over(16, 30.);
        for i in 0..2 {
            let curve = canal
                .contact_curve(i, &[(-1., 8., &radius), (8., 20., &radius)])
                .expect("a curve of the law's degree");
            for k in 0..=12 {
                let s = -1. + 21. * f64::from(k) / 12.;
                let expected = canal.contact(i, s, radius.at(s));
                assert!((curve.point(s) - expected).length() <= bound, "{s}");
            }
        }
    }

    #[test]
    fn the_middle_of_an_arc_is_on_its_circle_as_far_from_each_contact() {
        let canal = canal();
        let (s, r, slope) = (3., 2.5, 0.3);
        let middle = canal.arc_middle(s, r, slope);
        let (centre, normal, radius) = canal.circle(s, r, slope);
        let bound = rounding::over(16, 10.);
        assert!(((middle - centre).length() - radius).abs() <= bound);
        assert!((middle - centre).dot(normal).abs() <= bound);
        let [a, b] = [0, 1].map(|i| (middle - canal.contact(i, s, r)).length());
        assert!((a - b).abs() <= bound);
    }

    /// The least over the balls of radius `r(s)` from `lo` to `hi` of the distance from `x` to
    /// each ball's surface, by a scan and a ternary search.
    fn from_balls(canal: &Canal, r: impl Fn(f64) -> f64, x: Point3, lo: f64, hi: f64) -> f64 {
        let d = |s: f64| (x - canal.centre(s, r(s))).length() - r(s);
        let samples = 4000;
        let step = (hi - lo) / f64::from(samples);
        let best = (0..=samples)
            .map(|i| lo + step * f64::from(i))
            .min_by(|a, b| d(*a).total_cmp(&d(*b)))
            .expect("samples");
        let (mut a, mut b) = (best - step, best + step);
        for _ in 0..200 {
            let (p, q) = (a + (b - a) / 3., b - (b - a) / 3.);
            match d(p) <= d(q) {
                true => b = q,
                false => a = p,
            }
        }
        d((a + b) / 2.)
    }

    #[test]
    fn a_plane_cut_is_within_its_proven_error_of_the_plane_and_the_canal() {
        let canal = canal();
        let need = 1e-8;
        // The box's end face y = 0, square to the edge, and a plane leaning across it.
        for (radius, normal) in [
            (quadratic(), -Vector3::Y),
            (cubic(), -Vector3::Y),
            (quadratic(), Vector3::new(0.3, -1., 0.2).normalize()),
        ] {
            let slope = radius.derivative();
            let crossings = [0, 1].map(|i| {
                // The contact is linear in s and r: Newton steps to where it crosses the plane.
                let origin = canal.contact(i, 0., 0.);
                let (along, out) = (
                    canal.contact(i, 1., 0.) - origin,
                    canal.contact(i, 0., 1.) - origin,
                );
                let mut s = 0.;
                for _ in 0..60 {
                    let p = canal.contact(i, s, radius.at(s));
                    s -= p.dot(normal) / (along + out * slope.at(s)).dot(normal);
                }
                s
            });
            let cut = canal
                .plane_cut(&[(0., 20., &radius)], Point3::ZERO, normal, crossings, need)
                .expect("the cut fits");
            assert!(cut.error <= need, "{}", cut.error);
            let (lo, hi) = cut.curve.domain();
            for k in 0..=200 {
                let x = cut.curve.point(lo + (hi - lo) * f64::from(k) / 200.);
                assert!(x.dot(normal).abs() <= cut.error, "{x:?} is off the plane");
                let gap = from_balls(&canal, |s| radius.at(s), x, cut.low - 1., cut.high + 1.);
                assert!(
                    gap.abs() <= cut.error + rounding::over(64, 30.),
                    "{x:?} is {gap} off"
                );
            }
            for (i, s) in crossings.into_iter().enumerate() {
                let end = cut.curve.point(if i == 0 { lo } else { hi });
                let contact = canal.contact(i, s, radius.at(s));
                assert!((end - contact).length() <= rounding::over(64, 30.));
                // The cut leaves the contact square to the plane's normal and the contact's.
                let [_, d] = cut.curve.derivatives::<2>(if i == 0 { lo } else { hi });
                let way = normal.cross(canal.contacts[i]).normalize();
                assert!(
                    d.normalize().cross(way).length() <= rounding::over(64, 1.),
                    "the cut leaves contact {i} along {d:?}, not {way:?}"
                );
            }
        }
    }

    #[test]
    fn a_plane_cut_whose_balls_cross_into_the_next_piece_is_within_its_error_of_that_piece() {
        let canal = canal();
        let need = 1e-7;
        // Two pieces joined with their value and slope at s = 0.4, whose second derivatives
        // differ: the steep first piece leaves the middle of the cut on balls past its end.
        let first = Radius {
            start: 0.,
            coefficients: vec![4., -0.8, 0.5],
        };
        let second = Radius {
            start: 0.4,
            coefficients: vec![3.76, -0.4, 0.01],
        };
        let pieces = [(0., 0.4, &first), (0.4, 20., &second)];
        let r = |s: f64| match s <= 0.4 {
            true => first.at(s),
            false => second.at(s),
        };
        // The contacts are at y = s, so both cross the end face y = 0 at s = 0.
        let cut = canal
            .plane_cut(&pieces, Point3::ZERO, -Vector3::Y, [0., 0.], need)
            .expect("the cut fits");
        assert!(cut.high > 0.4, "the cut's balls reach only {}", cut.high);
        assert!(cut.error <= need, "{}", cut.error);
        let (lo, hi) = cut.curve.domain();
        for k in 0..=200 {
            let x = cut.curve.point(lo + (hi - lo) * f64::from(k) / 200.);
            let gap = from_balls(&canal, r, x, cut.low - 1., cut.high + 1.);
            assert!(
                gap.abs() <= cut.error + rounding::over(64, 30.),
                "{x:?} is {gap} off"
            );
        }
    }

    #[test]
    fn a_canal_whose_radius_reaches_zero_is_refused() {
        // The Bézier law 0.3, 6, 6 over 0 to 20 runs through zero at about s = -0.53.
        let radius = Radius {
            start: 0.,
            coefficients: vec![0.3, 0.57, -0.01425],
        };
        assert_eq!(
            canal().surface(&[(-1.07, 20., &radius)]).map(|_| ()),
            Err(SurfacingError::Invalid(
                "a canal whose radius is not positive all along it"
            ))
        );
        assert!(canal().surface(&[(-0.2, 20., &radius)]).is_ok());
    }
}
