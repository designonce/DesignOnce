/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Exact NURBS surfaces across closed loops of curves that are not planar: the ruled surface
//! between two runs of curves, and the bilinear Coons patch of three or four.

use golf_core::nurbs::Homogeneous;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::NormalSign;
use golf_core::nurbs::NurbsCurve;
use golf_core::nurbs::NurbsSurface;
use golf_core::nurbs::bezier_split;
use golf_spaces::Point2;
use golf_spaces::Vector1;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::SurfacingError;

type H = Homogeneous<Vector3>;

/// The surface [`fill`] makes, over parameters from 0 to 1 each way.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    /// The surface.
    pub surface: NurbsSurface,
    /// Which way the surface's normal points along the direction the loop turns about.
    pub sign: NormalSign,
    /// Where each curve runs along the surface's sides.
    pub sides: Vec<Side>,
}

/// Where a curve of a [`fill`] runs in the surface's parameters: on the line from `from` to `to`,
/// at the share of the way along it that `map` gives at each share of the curve's own parameters
/// from the start of its domain to the end. The map is rational of degree 1 in pieces, exact: a
/// rational segment put in standard form runs at a rate such a map gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    /// Where the curve's start is, in the surface's parameters.
    pub from: Point2,
    /// Where the curve's end is, in the surface's parameters.
    pub to: Point2,
    /// The share of the way from `from` to `to` at each share of the curve's parameters.
    pub map: NurbsCurve<Vector1>,
}

/// The surface across `curves`, a closed loop of curves each starting where the one before ends
/// exactly, exact, so that its sides are runs of the curves. `joints` lists, in order, the curves
/// that may start a side: two or more of them, the four where the loop turns most sharply where
/// more are given. Runs between two joints give the ruled surface between them, which collapses to
/// a point at each of their shared ends; three give a Coons patch with its fourth side collapsed at
/// the third run's start; four give a Coons patch. Within a run each curve takes an equal share of
/// the side's parameters.
///
/// `normal` is the direction the loop turns about. A surface whose normal may vanish inside it or
/// change sign along `normal`, as a folded surface's does, is
/// [`Unsupported`](crate::SurfacingError::Unsupported) ([`Fill::sign`] gives
/// the sign), as is a Coons patch with a weight that is not positive.
pub fn fill(
    curves: &[NurbsCurve<Vector3>],
    joints: &[usize],
    normal: Vector3,
) -> Result<Fill, SurfacingError> {
    let pieces = curves
        .iter()
        .enumerate()
        .map(|(k, c)| Pieces::of(k, c))
        .collect::<Result<Vec<_>, _>>()?;
    let n = pieces.len();
    if joints.len() < 2 || joints.iter().any(|&j| j >= n) || !joints.is_sorted() {
        return Err(SurfacingError::Invalid(
            "a cap needs two or more joints, in order, among its curves",
        ));
    }
    let corners = corners(&pieces, joints);
    let count = |s: usize| (corners[(s + 1) % corners.len()] + n - corners[s]) % n;
    let count = |s: usize| match count(s) {
        0 => n,
        c => c,
    };
    let runs = (0..corners.len())
        .map(|s| {
            let run = (0..count(s))
                .map(|k| &pieces[(corners[s] + k) % n])
                .collect::<Vec<_>>();
            joined(&run)
        })
        .collect::<Vec<_>>();
    // Each side as the patch runs it, and the line it runs along in the parameters.
    let (surface, used, lines) = match runs.as_slice() {
        [a, b] => {
            let (surface, used) = ruled(a, &b.reversed())?;
            (
                surface,
                used.to_vec(),
                vec![[(0., 0.), (1., 0.)], [(0., 1.), (1., 1.)]],
            )
        }
        [a, b, c] => {
            let corner = Pieces::point(c.start(), b.degree);
            let (surface, used) = coons([a.clone(), b.clone(), corner, c.reversed()])?;
            (surface, used.to_vec(), coons_lines())
        }
        [a, b, c, d] => {
            let (surface, used) = coons([a.clone(), b.clone(), c.reversed(), d.reversed()])?;
            (surface, used.to_vec(), coons_lines())
        }
        _ => return Err(SurfacingError::Invalid("a cap needs two to four sides")),
    };
    let sides = (0..n)
        .map(|i| {
            used.iter()
                .zip(&lines)
                .find_map(|(side, line)| side.side_of(i, *line))
                .ok_or(SurfacingError::Invalid("a cap's curve is on no side"))?
        })
        .collect::<Result<Vec<_>, _>>()?;
    let sign = surface
        .normal_sign(normal)
        .ok_or(SurfacingError::Unsupported(
            "a cap across a loop that is not planar whose exact surface may fold",
        ))?;
    Ok(Fill {
        surface,
        sign,
        sides,
    })
}

/// The lines a Coons patch's sides run along, each with its parameter: bottom, right, top, left.
fn coons_lines() -> Vec<[(f64, f64); 2]> {
    vec![
        [(0., 0.), (1., 0.)],
        [(1., 0.), (1., 1.)],
        [(0., 1.), (1., 1.)],
        [(0., 0.), (0., 1.)],
    ]
}

/// The joints that start the sides: all of them where at most four, otherwise the four where the
/// loop turns most sharply, in order.
fn corners(pieces: &[Pieces], joints: &[usize]) -> Vec<usize> {
    if joints.len() <= 4 {
        return joints.to_vec();
    }
    let n = pieces.len();
    let turn = |k: usize| {
        let before = &pieces[(k + n - 1) % n];
        let end = before.end_direction();
        let start = pieces[k].start_direction();
        end.dot(start)
    };
    let mut sharpest = joints.to_vec();
    sharpest.sort_by(|&a, &b| turn(a).total_cmp(&turn(b)).then(a.cmp(&b)));
    let mut corners = sharpest[..4].to_vec();
    corners.sort_unstable();
    corners
}

/// A curve as Bézier pieces of one degree, each in standard form (its end weights 1), over
/// parameters from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
struct Pieces {
    degree: usize,
    /// From 0 to 1, one more than the segments.
    breaks: Vec<f64>,
    segments: Vec<Vec<H>>,
    /// Where each segment came from, but those of a side collapsed to a point.
    origins: Vec<Option<Origin>>,
}

/// The part of a curve given to [`fill`] a segment is: curve `curve` from `t.0` to `t.1` of its
/// parameters, each from 0 to 1, run at the segment's own parameter `σ = f(t')` for `t'` the share
/// from `t.0` to `t.1`, with `f(x) = x / (x + rho (1 - x))`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Origin {
    curve: usize,
    t: (f64, f64),
    rho: f64,
}

/// `f_rho` of [`Origin`]: `f_r ∘ f_s = f_(r s)`, and run from the other end it is `f_(1 / rho)`.
fn rate(rho: f64, x: f64) -> f64 {
    x / (x + rho * (1. - x))
}

impl Origin {
    fn reversed(self) -> Self {
        Self {
            curve: self.curve,
            t: (self.t.1, self.t.0),
            rho: 1. / self.rho,
        }
    }

    /// The parts before and after the segment's own parameter `at`, each run at its own parameter
    /// from 0 to 1, then put in standard form by `rhos`.
    fn split(self, at: f64, rhos: [f64; 2]) -> [Self; 2] {
        // The share of the curve's parameters at `at`; before it, `σ / at = f_r(t'')` for
        // `r = rho / (rho + a (1 - rho))` with `a` that share.
        let a = rate(1. / self.rho, at);
        let middle = self.t.0 + (self.t.1 - self.t.0) * a;
        let before = self.rho / (self.rho + a * (1. - self.rho));
        let back = self.reversed();
        let b = rate(1. / back.rho, 1. - at);
        let after = 1. / (back.rho / (back.rho + b * (1. - back.rho)));
        [
            Self {
                curve: self.curve,
                t: (self.t.0, middle),
                rho: before * rhos[0],
            },
            Self {
                curve: self.curve,
                t: (middle, self.t.1),
                rho: after * rhos[1],
            },
        ]
    }
}

impl Pieces {
    /// Curve `index`, `curve`, over parameters from 0 to 1.
    fn of(index: usize, curve: &NurbsCurve<Vector3>) -> Result<Self, SurfacingError> {
        let curve = curve.clamped()?.reparameterized(0., 1.)?;
        let found = curve.bezier_segments();
        let breaks = std::iter::once(0.)
            .chain(found.iter().map(|s| s.domain.1))
            .collect::<Vec<_>>();
        let last = breaks.len() - 1;
        let (segments, origins) = found
            .iter()
            .map(|s| {
                let (points, rho) = standard(&s.points);
                let origin = Origin {
                    curve: index,
                    t: s.domain,
                    rho,
                };
                (points, Some(origin))
            })
            .unzip();
        Ok(Self {
            degree: curve.degree(),
            breaks: breaks
                .iter()
                .enumerate()
                .map(|(k, &b)| if k == last { 1. } else { b })
                .collect(),
            segments,
            origins,
        })
    }

    /// Where curve `curve` runs along this side, which runs along `line`, if it does.
    fn side_of(&self, curve: usize, line: [(f64, f64); 2]) -> Option<Result<Side, SurfacingError>> {
        let mine = (0..self.segments.len())
            .filter(|&k| self.origins[k].is_some_and(|o| o.curve == curve))
            .collect::<Vec<_>>();
        let (&first, &last) = (mine.first()?, mine.last()?);
        let (b0, b1) = (self.breaks[first], self.breaks[last + 1]);
        // In the side's order: each segment's start on the curve and share of the curve's part
        // of the side, and its rate, in weights of a rational map of degree 1: `f_rho` has the
        // weights `rho` and 1 at its ends.
        let share = |b: f64| (b - b0) / (b1 - b0);
        let mut points = vec![];
        let mut weight = 1.;
        for &k in &mine {
            let o = self.origins[k]?;
            points.push((o.t.0, share(self.breaks[k]), weight));
            weight /= o.rho;
        }
        let o = self.origins[last]?;
        points.push((o.t.1, 1., weight));
        // The map runs with the curve's parameter, which may run against the side.
        if points[0].0 > points[points.len() - 1].0 {
            points.reverse();
        }
        let at = |x: f64| {
            let (from, to) = (line[0], line[1]);
            let s = b0 + (b1 - b0) * x;
            Point2::new(from.0 + (to.0 - from.0) * s, from.1 + (to.1 - from.1) * s)
        };
        let (start, end) = (points[0].1, points[points.len() - 1].1);
        let knots = std::iter::once(points[0].0)
            .chain(points.iter().map(|p| p.0))
            .chain(std::iter::once(points[points.len() - 1].0))
            .collect();
        let map = KnotVector::new(knots, 1, false)
            .map_err(SurfacingError::from)
            .and_then(|knots| {
                let values = points
                    .iter()
                    .map(|p| Vector1::new((p.1 - start) / (end - start)))
                    .collect();
                let weights = points.iter().map(|p| p.2).collect();
                Ok(NurbsCurve::new(knots, values, Some(weights))?)
            });
        Some(map.map(|map| Side {
            from: at(start),
            to: at(end),
            map,
        }))
    }

    /// The point `at`, of `degree`, as a curve that stays there.
    fn point(at: Vector3, degree: usize) -> Self {
        Self {
            degree,
            breaks: vec![0., 1.],
            segments: vec![vec![H::new(at, 1.); degree + 1]],
            origins: vec![None],
        }
    }

    fn start(&self) -> Vector3 {
        self.segments[0][0].point()
    }

    /// The unit direction the curve leaves its start in, from its first control point that is
    /// not at the start.
    fn start_direction(&self) -> Vector3 {
        let s = &self.segments[0];
        s.iter()
            .map(|h| h.point() - s[0].point())
            .find(|d| *d != Vector3::ZERO)
            .unwrap_or(Vector3::ZERO)
            .normalize_or_zero()
    }

    /// The unit direction the curve reaches its end in.
    fn end_direction(&self) -> Vector3 {
        -self.reversed().start_direction()
    }

    fn reversed(&self) -> Self {
        Self {
            degree: self.degree,
            breaks: self.breaks.iter().rev().map(|b| 1. - b).collect(),
            segments: self
                .segments
                .iter()
                .rev()
                .map(|s| s.iter().rev().copied().collect())
                .collect(),
            origins: self
                .origins
                .iter()
                .rev()
                .map(|o| o.map(Origin::reversed))
                .collect(),
        }
    }

    /// The same curve with a break at `t`, splitting the segment it falls in.
    fn split_at(&self, t: f64) -> Self {
        let Some(k) =
            (0..self.segments.len()).find(|&k| self.breaks[k] < t && t < self.breaks[k + 1])
        else {
            return self.clone();
        };
        let (a, b) = (self.breaks[k], self.breaks[k + 1]);
        let at = (t - a) / (b - a);
        let (left, right) = bezier_split(&self.segments[k], at);
        let ((left, rho_left), (right, rho_right)) = (standard(&left), standard(&right));
        let mut breaks = self.breaks.clone();
        breaks.insert(k + 1, t);
        let mut segments = self.segments.clone();
        segments.splice(k..=k, [left, right]);
        let mut origins = self.origins.clone();
        let parts = match self.origins[k] {
            Some(o) => o.split(at, [rho_left, rho_right]).map(Some),
            None => [None, None],
        };
        origins.splice(k..=k, parts);
        Self {
            degree: self.degree,
            breaks,
            segments,
            origins,
        }
    }

    fn elevated_to(&self, degree: usize) -> Self {
        let segments = (self.degree..degree).fold(self.segments.clone(), |segments, p| {
            segments.iter().map(|s| elevate(s, p)).collect()
        });
        Self {
            degree: degree.max(self.degree),
            segments,
            ..self.clone()
        }
    }

    /// The control points and knots of the curve as one NURBS: each break `degree` times.
    fn net(&self) -> Result<(KnotVector, Vec<H>), SurfacingError> {
        let p = self.degree;
        let last = self.breaks.len() - 1;
        let knots = std::iter::repeat_n(0., p + 1)
            .chain(
                self.breaks[1..last]
                    .iter()
                    .flat_map(|&b| std::iter::repeat_n(b, p)),
            )
            .chain(std::iter::repeat_n(1., p + 1))
            .collect();
        // Each segment starts at the point the one before ends at, both of weight 1.
        let points = self.segments[0][..1]
            .iter()
            .chain(self.segments.iter().flat_map(|s| &s[1..]))
            .copied()
            .collect();
        Ok((KnotVector::new(knots, p, false)?, points))
    }
}

/// The Bézier segment in standard form: its weights times `ρ^i` and divided by the first, with `ρ`
/// the one that makes the last weight 1 too, and that `ρ`. That leaves its shape alone, and runs
/// it at the parameter `σ = f_ρ(τ)` of [`Origin`] for its old parameter `τ`.
fn standard(points: &[H]) -> (Vec<H>, f64) {
    let p = points.len() - 1;
    let (first, last) = (points[0].weight, points[p].weight);
    let rho = match p {
        0 => 1.,
        _ => golf_spaces::real::powf(first / last, 1. / p as f64),
    };
    let standard = points
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let point = *h * (rho.powi(i as i32) / first);
            // The ends land on weight 1 exactly, whatever `ρ^p` rounds to.
            match i == 0 || i == p {
                true => H::new(point.point(), 1.),
                false => point,
            }
        })
        .collect();
    (standard, rho)
}

/// The Bézier segment of degree `p` as one of degree `p + 1`.
fn elevate(points: &[H], p: usize) -> Vec<H> {
    let n = (p + 1) as f64;
    (0..=p + 1)
        .map(|i| match i {
            0 => points[0],
            _ if i == p + 1 => points[p],
            _ => {
                let a = i as f64 / n;
                points[i - 1] * a + points[i] * (1. - a)
            }
        })
        .collect()
}

/// The two curves at one degree, broken at each break of either: breaks within rounding of each
/// other taken as one, which moves where a segment starts in the parameters but not its shape.
fn compatible(a: &Pieces, b: &Pieces) -> (Pieces, Pieces) {
    let degree = a.degree.max(b.degree);
    let (mut a, mut b) = (a.elevated_to(degree), b.elevated_to(degree));
    let mut breaks = a
        .breaks
        .iter()
        .chain(&b.breaks)
        .copied()
        .collect::<Vec<_>>();
    breaks.sort_by(f64::total_cmp);
    breaks.dedup_by(|x, y| rounding::params_equal(*x, *y, 1.));
    for pieces in [&mut a, &mut b] {
        for &t in &breaks {
            if let Some(near) = pieces
                .breaks
                .iter_mut()
                .find(|b| rounding::params_equal(**b, t, 1.))
            {
                *near = t;
            } else {
                *pieces = pieces.split_at(t);
            }
        }
    }
    (a, b)
}

/// The ruled surface from `a` at `v = 0` to `b` at `v = 1`, which start and end at the same points,
/// and the two as it runs them.
fn ruled(a: &Pieces, b: &Pieces) -> Result<(NurbsSurface, [Pieces; 2]), SurfacingError> {
    let (a, b) = compatible(a, b);
    let (u, low) = a.net()?;
    let (_, high) = b.net()?;
    let net = low
        .into_iter()
        .zip(high)
        .flat_map(|(l, h)| [l, h])
        .collect();
    Ok((
        NurbsSurface::from_homogeneous(u, KnotVector::bezier(1)?, net)?,
        [a, b],
    ))
}

/// The bilinear Coons patch whose sides are `bottom` (`v = 0`), `right` (`u = 1`), `top` (`v = 1`)
/// and `left` (`u = 0`), each running with its parameter, bottom and top from the left side to the
/// right, left and right from the bottom to the top. Every piece is in standard form, so the sides
/// meet at the corners in homogeneous points too, and the patch interpolates them exactly. Also
/// the sides as it runs them, in that order.
fn coons(
    [bottom, right, top, left]: [Pieces; 4],
) -> Result<(NurbsSurface, [Pieces; 4]), SurfacingError> {
    let (bottom, top) = compatible(&bottom, &top);
    let (left, right) = compatible(&left, &right);
    let used = [bottom.clone(), right.clone(), top.clone(), left.clone()];
    let (u, bottom) = bottom.net()?;
    let (_, top) = top.net()?;
    let (v, left) = left.net()?;
    let (_, right) = right.net()?;
    let (gu, gv) = (greville(&u), greville(&v));
    let corners = [
        bottom[0],
        bottom[bottom.len() - 1],
        top[top.len() - 1],
        top[0],
    ];
    let net = gu
        .iter()
        .enumerate()
        .flat_map(|(i, &s)| {
            let (bottom, top, left, right) = (&bottom, &top, &left, &right);
            gv.iter().enumerate().map(move |(j, &t)| {
                let across = bottom[i] * (1. - t) + top[i] * t;
                let along = left[j] * (1. - s) + right[j] * s;
                let bilinear = corners[0] * ((1. - s) * (1. - t))
                    + corners[1] * (s * (1. - t))
                    + corners[2] * (s * t)
                    + corners[3] * ((1. - s) * t);
                across + along + bilinear * -1.
            })
        })
        .collect::<Vec<_>>();
    if net.iter().any(|h| h.weight <= 0.) {
        return Err(SurfacingError::Unsupported(
            "a Coons cap whose control weights are not all positive",
        ));
    }
    Ok((NurbsSurface::from_homogeneous(u, v, net)?, used))
}

/// The Greville abscissae: where each control point stands in the parameters, which a linear
/// function's coefficients are its values at.
fn greville(knots: &KnotVector) -> Vec<f64> {
    let p = knots.degree();
    let t = knots.knots();
    (0..knots.control_point_count())
        .map(|i| t[i + 1..=i + p].iter().sum::<f64>() / p as f64)
        .collect()
}

/// The curves end to end as one, each taking an equal share of the parameters.
fn joined(run: &[&Pieces]) -> Pieces {
    let degree = run.iter().map(|p| p.degree).max().unwrap_or(1);
    let share = 1. / run.len() as f64;
    let elevated = run
        .iter()
        .map(|p| p.elevated_to(degree))
        .collect::<Vec<_>>();
    let mut breaks = std::iter::once(0.)
        .chain(
            elevated
                .iter()
                .enumerate()
                .flat_map(|(k, p)| p.breaks[1..].iter().map(move |b| (k as f64 + b) * share)),
        )
        .collect::<Vec<_>>();
    let last = breaks.len() - 1;
    breaks[last] = 1.;
    Pieces {
        degree,
        breaks,
        origins: elevated.iter().flat_map(|p| p.origins.clone()).collect(),
        segments: elevated.into_iter().flat_map(|p| p.segments).collect(),
    }
}
