/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The sketch dimension solver. Each constraint is one or two residual equations in the sketch's
//! unknowns: each point's coordinates and each circle's radius. Each arc adds one of its own, that
//! its end is as far from its centre as its start. The unknowns fall into groups that no equation
//! joins, and each group is solved on its own by damped Newton steps (Levenberg–Marquardt). The
//! rank of the Jacobian at the solution gives the freedom left. A constraint none of whose
//! equations adds to the rank of the ones before it is redundant; an equation that adds nothing
//! and does not hold where the others are solved is a conflict.

use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_core::geometry::edge_graph::UnionFind;
use golf_spaces::Vector2;
use golf_spaces::real;
use golf_spaces::rounding;
use nalgebra::DMatrix;
use nalgebra::DVector;

use crate::Constraint;
use crate::Entity;
use crate::EntityId;
use crate::Sketch;
use crate::SketchError;

/// Damped Newton steps for one group, at most.
const STEPS: usize = 200;
/// How near zero, relative to the size of the sketch, every length residual must be for a group to
/// be solved; an angle's, in radians, is weighted by the size.
const SOLVED: f64 = 1e-12;
/// The share of the largest singular value under which a singular value of a Jacobian counts as
/// zero.
const RANK: f64 = 1e-8;
/// The damping a solve starts with, and the most it may reach before it stops.
const DAMPING: (f64, f64) = (1e-3, 1e12);

/// What a solve found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SolveReport {
    /// How many ways the solved sketch can still move: 0 where it is fully constrained.
    pub freedom: usize,
    /// The constraints, by their place in the sketch's list, that the ones before them already
    /// imply.
    pub redundant: Vec<usize>,
}

/// Why [`solve`] could not make a sketch's constraints hold.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SolveError {
    /// A constraint or curve names an entity that is missing or is not a point
    /// ([`SketchError::NoEntity`], [`SketchError::NotAPoint`]).
    #[error(transparent)]
    Sketch(#[from] SketchError),
    /// The constraint joins entities it does not apply to, such as the radius of a line.
    #[error("constraint {0} does not apply to the entities it names")]
    Mismatch(usize),
    /// The constraint asks for a negative distance, a radius that is not positive, or a value that
    /// is not finite.
    #[error("constraint {0} asks for a size or angle no sketch can have")]
    Invalid(usize),
    /// A constraint needs the line's direction, and its two ends are at one place.
    #[error("line {0:?} has no length, so it has no direction")]
    NoLength(EntityId),
    /// The constraints, by their place in the sketch's list, that cannot hold with the ones before
    /// them.
    #[error("constraints {0:?} conflict with the ones before them")]
    Conflict(Vec<usize>),
    /// The steps found no solution, though no constraint conflicts with another. The largest
    /// residual left is given as a length, an angle's being the length it turns along the size of
    /// the sketch.
    #[error("no solution was found: the largest residual left is {0}")]
    Unsolved(f64),
}

/// Where an arc's or circle's radius comes from: an unknown of its own, or the distance from an
/// arc's centre to its start.
#[derive(Clone, Copy, Debug)]
enum Radius {
    Own(usize),
    Arc { centre: usize, start: usize },
}

/// One residual equation, over the unknowns. A point is the index of its x, its y following.
#[derive(Clone, Copy, Debug)]
enum Equation {
    /// `x[a] - x[b]`.
    Same(usize, usize),
    /// `x[a] - value`.
    Fixed(usize, f64),
    /// The distance between two points, less `value`.
    Length(usize, usize, f64),
    /// How far the point is to the left of the line from `start` to `end`, less `value`.
    Beside {
        point: usize,
        start: usize,
        end: usize,
        value: f64,
    },
    /// The turn from the first line to the second, less `value`, within half a turn.
    Turn([usize; 2], [usize; 2], f64),
    /// The sine of the angle between two lines.
    Cross([usize; 2], [usize; 2]),
    /// The cosine of the angle between two lines.
    Dot([usize; 2], [usize; 2]),
    /// The radius, less `value`.
    RadiusIs(Radius, f64),
    /// The distance between two centres, less the radii each with its sign.
    Centres {
        centres: [usize; 2],
        radii: [Radius; 2],
        signs: [f64; 2],
    },
    /// How far the centre is to the left of the line, less the radius with its sign.
    LineTouches {
        start: usize,
        end: usize,
        centre: usize,
        radius: Radius,
        sign: f64,
    },
    /// An arc's end as far from its centre as its start.
    ArcEnd {
        centre: usize,
        start: usize,
        end: usize,
    },
    /// The distance between a point and a centre, less the radius.
    OnCircle {
        point: usize,
        centre: usize,
        radius: Radius,
    },
    /// The length of the first line, less the second's.
    SameLength([usize; 2], [usize; 2]),
    /// The first radius, less the second.
    SameRadius(Radius, Radius),
    /// `x[a]` less the mean of the other two.
    Halfway(usize, [usize; 2]),
    /// How far the points are to the left of the line, added together.
    Opposite {
        points: [usize; 2],
        start: usize,
        end: usize,
    },
    /// How far the second point is past the first along the line.
    Level {
        points: [usize; 2],
        start: usize,
        end: usize,
    },
}

fn point(x: &[f64], p: usize) -> Vector2 {
    Vector2::new(x[p], x[p + 1])
}

fn radius(x: &[f64], r: Radius) -> f64 {
    match r {
        Radius::Own(i) => x[i],
        Radius::Arc { centre, start } => (point(x, start) - point(x, centre)).length(),
    }
}

/// How far `p` is to the left of the line from `s` to `e`.
fn beside(p: Vector2, s: Vector2, e: Vector2) -> f64 {
    (e - s).perp_dot(p - s) / (e - s).length()
}

impl Equation {
    fn value(&self, x: &[f64]) -> f64 {
        let along = |[s, e]: [usize; 2]| point(x, e) - point(x, s);
        match *self {
            Equation::Same(a, b) => x[a] - x[b],
            Equation::Fixed(a, value) => x[a] - value,
            Equation::Length(a, b, value) => (point(x, a) - point(x, b)).length() - value,
            Equation::Beside {
                point: p,
                start,
                end,
                value,
            } => beside(point(x, p), point(x, start), point(x, end)) - value,
            Equation::Turn(a, b, value) => {
                let (u, v) = (along(a), along(b));
                let turn = real::atan2(u.perp_dot(v), u.dot(v)) - value;
                (turn + PI).rem_euclid(TAU) - PI
            }
            Equation::Cross(a, b) => {
                let (u, v) = (along(a), along(b));
                u.perp_dot(v) / (u.length() * v.length())
            }
            Equation::Dot(a, b) => {
                let (u, v) = (along(a), along(b));
                u.dot(v) / (u.length() * v.length())
            }
            Equation::RadiusIs(r, value) => radius(x, r) - value,
            Equation::Centres {
                centres: [a, b],
                radii,
                signs,
            } => {
                (point(x, a) - point(x, b)).length()
                    - signs[0] * radius(x, radii[0])
                    - signs[1] * radius(x, radii[1])
            }
            Equation::LineTouches {
                start,
                end,
                centre,
                radius: r,
                sign,
            } => beside(point(x, centre), point(x, start), point(x, end)) - sign * radius(x, r),
            Equation::ArcEnd { centre, start, end } => {
                let c = point(x, centre);
                (point(x, end) - c).length() - (point(x, start) - c).length()
            }
            Equation::OnCircle {
                point: p,
                centre,
                radius: r,
            } => (point(x, p) - point(x, centre)).length() - radius(x, r),
            Equation::SameLength(a, b) => along(a).length() - along(b).length(),
            Equation::SameRadius(a, b) => radius(x, a) - radius(x, b),
            Equation::Halfway(a, [b, c]) => x[a] - (x[b] + x[c]) / 2.,
            Equation::Opposite {
                points: [a, b],
                start,
                end,
            } => {
                let (s, e) = (point(x, start), point(x, end));
                beside(point(x, a), s, e) + beside(point(x, b), s, e)
            }
            Equation::Level { points, start, end } => {
                let line = along([start, end]);
                along(points).dot(line) / line.length()
            }
        }
    }

    /// Whether the residual is an angle, or its sine or cosine, rather than a length.
    fn angle(&self) -> bool {
        matches!(
            self,
            Equation::Turn(..) | Equation::Cross(..) | Equation::Dot(..)
        )
    }

    /// The derivative of [`Self::value`] by each unknown it reads, each passed to `add` with the
    /// unknown, which may come more than once. A distance between two points at one place is
    /// differentiated along +x.
    fn gradient(&self, x: &[f64], add: &mut dyn FnMut(usize, f64)) {
        fn by_point(add: &mut dyn FnMut(usize, f64), p: usize, d: Vector2) {
            add(p, d.x);
            add(p + 1, d.y);
        }
        // The direction from `b` to `a`, the derivative of their distance by `a`.
        let unit = |a: usize, b: usize| {
            (point(x, a) - point(x, b))
                .try_normalize()
                .unwrap_or(Vector2::X)
        };
        let by_radius = |add: &mut dyn FnMut(usize, f64), r: Radius, scale: f64| match r {
            Radius::Own(i) => add(i, scale),
            Radius::Arc { centre, start } => {
                let u = unit(start, centre) * scale;
                by_point(add, start, u);
                by_point(add, centre, -u);
            }
        };
        // How far `p` is to the left of the line from `s` to `e`, by each of them.
        let by_beside = |add: &mut dyn FnMut(usize, f64), p: usize, s: usize, e: usize| {
            let (d, q) = (point(x, e) - point(x, s), point(x, p) - point(x, s));
            let length = d.length();
            let by_q = Vector2::new(-d.y, d.x) / length;
            let by_d = Vector2::new(q.y, -q.x) / length - d * (d.perp_dot(q) / length.powi(3));
            by_point(add, p, by_q);
            by_point(add, e, by_d);
            by_point(add, s, -(by_q + by_d));
        };
        match *self {
            Equation::Same(a, b) => {
                add(a, 1.);
                add(b, -1.);
            }
            Equation::Fixed(a, _) => add(a, 1.),
            Equation::Length(a, b, _) => {
                let u = unit(a, b);
                by_point(add, a, u);
                by_point(add, b, -u);
            }
            Equation::Beside {
                point: p,
                start,
                end,
                ..
            } => by_beside(add, p, start, end),
            Equation::Turn(a, b, _) | Equation::Cross(a, b) | Equation::Dot(a, b) => {
                let along = |[s, e]: [usize; 2]| point(x, e) - point(x, s);
                let (u, v) = (along(a), along(b));
                // The sine and cosine are of the turn, whose derivative scales theirs.
                let scale = match self {
                    Equation::Cross(..) => u.dot(v) / (u.length() * v.length()),
                    Equation::Dot(..) => -u.perp_dot(v) / (u.length() * v.length()),
                    _ => 1.,
                };
                let by_u = Vector2::new(u.y, -u.x) / u.length_squared() * scale;
                let by_v = Vector2::new(-v.y, v.x) / v.length_squared() * scale;
                for ([s, e], d) in [(a, by_u), (b, by_v)] {
                    by_point(add, e, d);
                    by_point(add, s, -d);
                }
            }
            Equation::RadiusIs(r, _) => by_radius(add, r, 1.),
            Equation::Centres {
                centres: [a, b],
                radii,
                signs,
            } => {
                let u = unit(a, b);
                by_point(add, a, u);
                by_point(add, b, -u);
                for (r, sign) in radii.into_iter().zip(signs) {
                    by_radius(add, r, -sign);
                }
            }
            Equation::LineTouches {
                start,
                end,
                centre,
                radius,
                sign,
            } => {
                by_beside(add, centre, start, end);
                by_radius(add, radius, -sign);
            }
            Equation::ArcEnd { centre, start, end } => {
                let (to_end, to_start) = (unit(end, centre), unit(start, centre));
                by_point(add, end, to_end);
                by_point(add, start, -to_start);
                by_point(add, centre, to_start - to_end);
            }
            Equation::OnCircle {
                point,
                centre,
                radius,
            } => {
                let u = unit(point, centre);
                by_point(add, point, u);
                by_point(add, centre, -u);
                by_radius(add, radius, -1.);
            }
            Equation::SameLength(a, b) => {
                for ([s, e], sign) in [(a, 1.), (b, -1.)] {
                    let u = unit(e, s) * sign;
                    by_point(add, e, u);
                    by_point(add, s, -u);
                }
            }
            Equation::SameRadius(a, b) => {
                by_radius(add, a, 1.);
                by_radius(add, b, -1.);
            }
            Equation::Halfway(a, [b, c]) => {
                add(a, 1.);
                add(b, -0.5);
                add(c, -0.5);
            }
            Equation::Opposite { points, start, end } => {
                for p in points {
                    by_beside(add, p, start, end);
                }
            }
            Equation::Level {
                points: [a, b],
                start,
                end,
            } => {
                let (d, q) = (point(x, end) - point(x, start), point(x, b) - point(x, a));
                let length = d.length();
                let by_q = d / length;
                let by_d = q / length - d * (d.dot(q) / length.powi(3));
                by_point(add, b, by_q);
                by_point(add, a, -by_q);
                by_point(add, end, by_d);
                by_point(add, start, -by_d);
            }
        }
    }

    /// The unknowns the equation reads.
    fn unknowns(&self) -> Vec<usize> {
        let p = |i: usize| [i, i + 1];
        let r = |r: Radius| match r {
            Radius::Own(i) => vec![i],
            Radius::Arc { centre, start } => [p(centre), p(start)].concat(),
        };
        match *self {
            Equation::Same(a, b) => vec![a, b],
            Equation::Fixed(a, _) => vec![a],
            Equation::Length(a, b, _) => [p(a), p(b)].concat(),
            Equation::Beside {
                point, start, end, ..
            } => [p(point), p(start), p(end)].concat(),
            Equation::Turn(a, b, _) | Equation::Cross(a, b) | Equation::Dot(a, b) => {
                [p(a[0]), p(a[1]), p(b[0]), p(b[1])].concat()
            }
            Equation::RadiusIs(radius, _) => r(radius),
            Equation::Centres { centres, radii, .. } => [
                p(centres[0]).to_vec(),
                p(centres[1]).to_vec(),
                r(radii[0]),
                r(radii[1]),
            ]
            .concat(),
            Equation::LineTouches {
                start,
                end,
                centre,
                radius,
                ..
            } => [
                p(start).to_vec(),
                p(end).to_vec(),
                p(centre).to_vec(),
                r(radius),
            ]
            .concat(),
            Equation::ArcEnd { centre, start, end } => [p(centre), p(start), p(end)].concat(),
            Equation::OnCircle {
                point,
                centre,
                radius,
            } => [p(point).to_vec(), p(centre).to_vec(), r(radius)].concat(),
            Equation::SameLength(a, b) => [p(a[0]), p(a[1]), p(b[0]), p(b[1])].concat(),
            Equation::SameRadius(a, b) => [r(a), r(b)].concat(),
            Equation::Halfway(a, [b, c]) => vec![a, b, c],
            Equation::Opposite { points, start, end } | Equation::Level { points, start, end } => {
                [p(points[0]), p(points[1]), p(start), p(end)].concat()
            }
        }
    }
}

/// The sketch's unknowns, and where each entity's start among them.
struct Unknowns {
    values: Vec<f64>,
    at: Vec<Option<usize>>,
}

impl Unknowns {
    fn of(sketch: &Sketch) -> Self {
        let mut values = Vec::new();
        let at = sketch
            .entities
            .iter()
            .map(|e| match e {
                Entity::Point(p) => {
                    values.extend([p.x, p.y]);
                    Some(values.len() - 2)
                }
                Entity::Circle { radius, .. } => {
                    values.push(*radius);
                    Some(values.len() - 1)
                }
                _ => None,
            })
            .collect();
        Self { values, at }
    }

    /// The size of the sketch: the diagonal of the box around its points, or its largest radius
    /// where that is larger, and 1 where both are 0. And its reach: its largest coordinate or
    /// radius.
    fn extent(&self, sketch: &Sketch) -> (f64, f64) {
        let (mut low, mut high) = (Vector2::INFINITY, Vector2::NEG_INFINITY);
        let (mut radius, mut reach) = (0f64, 0f64);
        for (e, at) in sketch.entities.iter().zip(&self.at) {
            match (e, at) {
                (Entity::Point(_), Some(i)) => {
                    let p = point(&self.values, *i);
                    (low, high) = (low.min(p), high.max(p));
                    reach = reach.max(p.abs().max_element());
                }
                (Entity::Circle { .. }, Some(i)) => {
                    radius = radius.max(self.values[*i].abs());
                    reach = reach.max(self.values[*i].abs());
                }
                _ => {}
            }
        }
        let size = match low.x <= high.x {
            true => (high - low).length().max(radius),
            false => radius,
        };
        (if size > 0. { size } else { 1. }, reach)
    }

    fn point(&self, sketch: &Sketch, id: EntityId) -> Result<usize, SketchError> {
        sketch.point_at(id)?;
        self.at[id.0].ok_or(SketchError::NotAPoint(id))
    }

    /// A line's start and end.
    fn line(&self, sketch: &Sketch, id: EntityId) -> Option<[usize; 2]> {
        match sketch.entities.get(id.0)? {
            Entity::Line { start, end } => Some([
                self.point(sketch, *start).ok()?,
                self.point(sketch, *end).ok()?,
            ]),
            _ => None,
        }
    }

    /// An arc's or circle's centre and radius.
    fn round(&self, sketch: &Sketch, id: EntityId) -> Option<(usize, Radius)> {
        match sketch.entities.get(id.0)? {
            Entity::Circle { centre, .. } => Some((
                self.point(sketch, *centre).ok()?,
                Radius::Own(self.at[id.0]?),
            )),
            Entity::Arc { centre, start, .. } => {
                let centre = self.point(sketch, *centre).ok()?;
                let start = self.point(sketch, *start).ok()?;
                Some((centre, Radius::Arc { centre, start }))
            }
            _ => None,
        }
    }
}

/// `+1` where `value` is not negative, `-1` where it is: the side a solution keeps.
fn side(value: f64) -> f64 {
    if value < 0. { -1. } else { 1. }
}

/// The equations each constraint states, from the sketch as it is, which settles the sides that
/// tangents and distances from lines keep.
fn equations(
    sketch: &Sketch,
    unknowns: &Unknowns,
) -> Result<Vec<(Option<usize>, Equation)>, SolveError> {
    let x = &unknowns.values;
    let mut out = Vec::new();
    for e in &sketch.entities {
        if let Entity::Arc { centre, start, end } = e {
            out.push((
                None,
                Equation::ArcEnd {
                    centre: unknowns.point(sketch, *centre)?,
                    start: unknowns.point(sketch, *start)?,
                    end: unknowns.point(sketch, *end)?,
                },
            ));
        }
    }
    for (k, c) in sketch.constraints.iter().enumerate() {
        let mismatch = || SolveError::Mismatch(k);
        let at = |id: EntityId| unknowns.point(sketch, id).map_err(|_| mismatch());
        let line = |id: EntityId| unknowns.line(sketch, id).ok_or_else(mismatch);
        let round = |id: EntityId| unknowns.round(sketch, id).ok_or_else(mismatch);
        // A line whose direction the constraint reads.
        let directed = |id: EntityId| {
            let [s, e] = line(id)?;
            match point(x, s) == point(x, e) {
                true => Err(SolveError::NoLength(id)),
                false => Ok([s, e]),
            }
        };
        let valid = match *c {
            Constraint::Distance(_, _, value) => value.is_finite() && value >= 0.,
            Constraint::Radius(_, value) => value.is_finite() && value > 0.,
            Constraint::Angle(_, _, value) => value.is_finite(),
            _ => true,
        };
        if !valid {
            return Err(SolveError::Invalid(k));
        }
        let rows = match *c {
            Constraint::Fixed(p) => {
                let p = at(p)?;
                vec![Equation::Fixed(p, x[p]), Equation::Fixed(p + 1, x[p + 1])]
            }
            Constraint::Coincident(a, b) => {
                let (a, b) = (at(a)?, at(b)?);
                vec![Equation::Same(a, b), Equation::Same(a + 1, b + 1)]
            }
            Constraint::Horizontal(l) => {
                let [s, e] = line(l)?;
                vec![Equation::Same(s + 1, e + 1)]
            }
            Constraint::Vertical(l) => {
                let [s, e] = line(l)?;
                vec![Equation::Same(s, e)]
            }
            Constraint::Distance(a, b, value) => match (at(a), at(b)) {
                (Ok(a), Ok(b)) if value == 0. => {
                    vec![Equation::Same(a, b), Equation::Same(a + 1, b + 1)]
                }
                (Ok(a), Ok(b)) => vec![Equation::Length(a, b, value)],
                (Ok(p), Err(_)) | (Err(_), Ok(p)) => {
                    let [s, e] = directed(if at(a).is_ok() { b } else { a })?;
                    let now = beside(point(x, p), point(x, s), point(x, e));
                    vec![Equation::Beside {
                        point: p,
                        start: s,
                        end: e,
                        value: side(now) * value,
                    }]
                }
                _ => return Err(mismatch()),
            },
            Constraint::Angle(a, b, value) => {
                vec![Equation::Turn(directed(a)?, directed(b)?, value)]
            }
            Constraint::Parallel(a, b) => vec![Equation::Cross(directed(a)?, directed(b)?)],
            Constraint::Perpendicular(a, b) => vec![Equation::Dot(directed(a)?, directed(b)?)],
            Constraint::Radius(r, value) => vec![Equation::RadiusIs(round(r)?.1, value)],
            Constraint::Tangent(a, b) => match (round(a), round(b)) {
                (Ok((centre, r)), Err(_)) | (Err(_), Ok((centre, r))) => {
                    let [s, e] = directed(if round(a).is_ok() { b } else { a })?;
                    let now = beside(point(x, centre), point(x, s), point(x, e));
                    vec![Equation::LineTouches {
                        start: s,
                        end: e,
                        centre,
                        radius: r,
                        sign: side(now),
                    }]
                }
                (Ok((ca, ra)), Ok((cb, rb))) => {
                    // Touching from outside where the centres are nearer the sum of the radii
                    // than their difference, and from inside otherwise, the larger round outside.
                    let d = (point(x, ca) - point(x, cb)).length();
                    let (a, b) = (radius(x, ra), radius(x, rb));
                    let signs = match (d - (a + b)).abs() <= (d - (a - b).abs()).abs() {
                        true => [1., 1.],
                        false => [side(a - b), -side(a - b)],
                    };
                    vec![Equation::Centres {
                        centres: [ca, cb],
                        radii: [ra, rb],
                        signs,
                    }]
                }
                _ => return Err(mismatch()),
            },
            Constraint::OnCircle { point, circle } => {
                let (centre, radius) = round(circle)?;
                vec![Equation::OnCircle {
                    point: at(point)?,
                    centre,
                    radius,
                }]
            }
            Constraint::Equal(a, b) => match (line(a), line(b)) {
                (Ok(a), Ok(b)) => vec![Equation::SameLength(a, b)],
                _ => vec![Equation::SameRadius(round(a)?.1, round(b)?.1)],
            },
            Constraint::Midpoint { point, line: l } => {
                let (p, [s, e]) = (at(point)?, line(l)?);
                vec![
                    Equation::Halfway(p, [s, e]),
                    Equation::Halfway(p + 1, [s + 1, e + 1]),
                ]
            }
            Constraint::Symmetric {
                points: [a, b],
                line: l,
            } => {
                let (points, [start, end]) = ([at(a)?, at(b)?], directed(l)?);
                vec![
                    Equation::Opposite { points, start, end },
                    Equation::Level { points, start, end },
                ]
            }
        };
        out.extend(rows.into_iter().map(|row| (Some(k), row)));
    }
    Ok(out)
}

/// Solves the sketch's constraints, moving its points and radii as little as the damped steps
/// allow, and reports the freedom left and the constraints that are redundant. A sketch is left as
/// it was where the solve fails.
pub fn solve(sketch: &mut Sketch) -> Result<SolveReport, SolveError> {
    let unknowns = Unknowns::of(sketch);
    let rows = equations(sketch, &unknowns)?;
    let groups = Groups::of(&rows, unknowns.values.len());
    let (size, reach) = unknowns.extent(sketch);
    let need = SOLVED * size;
    let measure = Measure {
        weights: rows
            .iter()
            .map(|(_, row)| if row.angle() { size } else { 1. })
            .collect(),
        tolerance: need.max(rounding::floor(reach)),
        stop: rounding::stop(need, reach),
    };
    let mut x = unknowns.values.clone();
    let all = (0..rows.len()).collect::<Vec<_>>();
    let mut worst = groups.solve(&mut x, &rows, &all, &measure);
    let gains = groups.gains(&x, &rows, sketch.constraints.len());
    let freedom = unknowns.values.len() - gains.rank;
    // Where the solve fails, an equation that adds no rank to the ones before it conflicts with
    // them if it does not hold where the equations that add rank are solved.
    if worst > measure.tolerance && gains.added.contains(&false) {
        let independent = all
            .iter()
            .copied()
            .filter(|&r| gains.added[r])
            .collect::<Vec<_>>();
        x.copy_from_slice(&unknowns.values);
        groups.solve(&mut x, &rows, &independent, &measure);
        let left = |r: usize| (measure.weights[r] * rows[r].1.value(&x)).abs();
        let mut conflicts = all
            .iter()
            .filter(|&&r| !gains.added[r] && left(r) > measure.tolerance)
            .filter_map(|&r| rows[r].0)
            .collect::<Vec<_>>();
        conflicts.dedup();
        if !conflicts.is_empty() {
            return Err(SolveError::Conflict(conflicts));
        }
        worst = all.iter().map(|&r| left(r)).fold(0., f64::max);
    }
    if worst > measure.tolerance {
        return Err(SolveError::Unsolved(worst));
    }
    let redundant = (0..sketch.constraints.len())
        .filter(|&k| gains.of[k] == Some(0))
        .collect();
    for (e, at) in sketch.entities.iter_mut().zip(&unknowns.at) {
        match (e, at) {
            (Entity::Point(p), Some(i)) => *p = golf_spaces::Point2::new(x[*i], x[i + 1]),
            (Entity::Circle { radius, .. }, Some(i)) => *radius = x[*i],
            _ => {}
        }
    }
    Ok(SolveReport { freedom, redundant })
}

/// How residuals are measured: each equation's weight, the sketch's size for an angle and 1 for a
/// length, so that every weighted residual is a length; and how near zero they must be.
struct Measure {
    weights: Vec<f64>,
    tolerance: f64,
    stop: f64,
}

/// The groups of unknowns that no equation joins, each with the equations that read it, and each
/// unknown's place among its group's.
struct Groups {
    groups: Vec<Group>,
    column: Vec<usize>,
}

struct Group {
    members: Vec<usize>,
    rows: Vec<usize>,
}

/// The rank of the equations' Jacobian; whether each equation adds to the rank of the ones before
/// it; and how much each constraint adds, `None` for a constraint with no equations.
struct Gains {
    rank: usize,
    added: Vec<bool>,
    of: Vec<Option<usize>>,
}

impl Groups {
    fn of(rows: &[(Option<usize>, Equation)], n: usize) -> Self {
        let reads = rows.iter().map(|(_, r)| r.unknowns()).collect::<Vec<_>>();
        let mut sets = UnionFind::new(n);
        for read in &reads {
            for w in read.windows(2) {
                sets.join(w[0], w[1]);
            }
        }
        let mut index = vec![None; n];
        let mut groups: Vec<Group> = Vec::new();
        let mut column = vec![0; n];
        for (i, at) in column.iter_mut().enumerate() {
            let root = sets.root(i);
            let g = *index[root].get_or_insert(groups.len());
            if g == groups.len() {
                groups.push(Group {
                    members: Vec::new(),
                    rows: Vec::new(),
                });
            }
            *at = groups[g].members.len();
            groups[g].members.push(i);
        }
        for (r, read) in reads.iter().enumerate() {
            if let Some(g) = read.first().and_then(|&u| index[sets.root(u)]) {
                groups[g].rows.push(r);
            }
        }
        Self { groups, column }
    }

    /// Solves each group for the equations `using`, and gives the largest weighted residual left.
    fn solve(
        &self,
        x: &mut [f64],
        rows: &[(Option<usize>, Equation)],
        using: &[usize],
        measure: &Measure,
    ) -> f64 {
        let mut keep = vec![false; rows.len()];
        for &r in using {
            keep[r] = true;
        }
        self.groups
            .iter()
            .map(|g| {
                let (own, weights): (Vec<_>, Vec<_>) = g
                    .rows
                    .iter()
                    .filter(|&&r| keep[r])
                    .map(|&r| (rows[r].1, measure.weights[r]))
                    .unzip();
                let system = System {
                    members: &g.members,
                    column: &self.column,
                    rows: &own,
                    weights: &weights,
                };
                system.solve(x, measure.stop)
            })
            .fold(0., f64::max)
    }

    /// The rank each constraint adds, taking the equations in order and keeping an orthonormal
    /// basis of the rows that added to it in each group.
    fn gains(&self, x: &[f64], rows: &[(Option<usize>, Equation)], constraints: usize) -> Gains {
        let mut of = vec![None; constraints];
        let mut added = vec![false; rows.len()];
        let mut rank = 0;
        for g in &self.groups {
            let equations = g.rows.iter().map(|&r| rows[r].1).collect::<Vec<_>>();
            let weights = vec![1.; equations.len()];
            let system = System {
                members: &g.members,
                column: &self.column,
                rows: &equations,
                weights: &weights,
            };
            let j = system.jacobian(x);
            let mut basis: Vec<DVector<f64>> = Vec::new();
            for (i, &r) in g.rows.iter().enumerate() {
                let row = j.row(i).transpose();
                let mut left = row.clone();
                // Twice, so that rounding leaves no part along the basis.
                for _ in 0..2 {
                    for b in &basis {
                        left -= b * b.dot(&left);
                    }
                }
                added[r] = left.norm() > RANK * row.norm();
                if added[r] {
                    basis.push(left.normalize());
                    rank += 1;
                }
                if let Some(k) = rows[r].0 {
                    *of[k].get_or_insert(0) += usize::from(added[r]);
                }
            }
        }
        Gains { rank, added, of }
    }
}

/// Weighted equations in one group's unknowns.
struct System<'a> {
    members: &'a [usize],
    /// Each unknown's place among `members`, for the unknowns the rows read.
    column: &'a [usize],
    rows: &'a [Equation],
    weights: &'a [f64],
}

impl System<'_> {
    fn residuals(&self, x: &[f64]) -> DVector<f64> {
        DVector::from_iterator(
            self.rows.len(),
            self.rows
                .iter()
                .zip(self.weights)
                .map(|(r, w)| w * r.value(x)),
        )
    }

    fn jacobian(&self, x: &[f64]) -> DMatrix<f64> {
        let mut j = DMatrix::zeros(self.rows.len(), self.members.len());
        for (i, (row, w)) in self.rows.iter().zip(self.weights).enumerate() {
            row.gradient(x, &mut |u, d| j[(i, self.column[u])] += w * d);
        }
        j
    }

    /// Solves the equations by damped Newton steps, moving only `members` of `x`, and gives the
    /// largest residual left.
    fn solve(&self, x: &mut [f64], stop: f64) -> f64 {
        if self.rows.is_empty() {
            return 0.;
        }
        let n = self.members.len();
        let mut lambda = DAMPING.0;
        let mut now = self.residuals(x);
        let identity = DMatrix::<f64>::identity(n, n);
        let mut before = vec![0.; n];
        for _ in 0..STEPS {
            if now.amax() <= stop {
                break;
            }
            let j = self.jacobian(x);
            let a = j.transpose() * &j;
            let g = j.transpose() * &now;
            let mut moved = false;
            while lambda <= DAMPING.1 {
                let damped = &a + &identity * lambda;
                let Some(step) = damped.cholesky().map(|c| c.solve(&-&g)) else {
                    lambda *= 10.;
                    continue;
                };
                for (c, &m) in self.members.iter().enumerate() {
                    before[c] = x[m];
                    x[m] += step[c];
                }
                let next = self.residuals(x);
                if next.norm() < now.norm() {
                    now = next;
                    lambda = (lambda / 10.).max(1e-15);
                    moved = true;
                    break;
                }
                for (c, &m) in self.members.iter().enumerate() {
                    x[m] = before[c];
                }
                lambda *= 10.;
            }
            if !moved {
                break;
            }
        }
        now.amax()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far an analytic derivative may be from its central difference, which is good to about
    /// the cube root of the rounding.
    const DIFFERENCE: f64 = 1e-7;

    #[test]
    fn a_dimension_inside_the_acceptance_tolerance_is_refined() {
        let mut sketch = Sketch::new(crate::SketchSurface::Plane(golf_spaces::Rigid::IDENTITY));
        let a = sketch.point(golf_spaces::Point2::ZERO);
        let b = sketch.point(golf_spaces::Point2::new(1., 0.));
        let target = 1. + SOLVED / 2.;
        sketch.constraints = vec![Constraint::Distance(a, b, target)];
        solve(&mut sketch).expect("the distance can be reached");
        let distance = (sketch.point_at(b).expect("endpoint")
            - sketch.point_at(a).expect("endpoint"))
        .length();
        assert!((distance - target).abs() <= rounding::stop(SOLVED, 1.));
    }

    #[test]
    fn fixed_points_accept_distance_errors_only_within_coordinate_rounding() {
        let reach = 1e8;
        for (difference, ok) in [
            (0., true),
            (rounding::floor(reach) / 2., true),
            (rounding::floor(reach) * 8., false),
        ] {
            let mut sketch = Sketch::new(crate::SketchSurface::Plane(golf_spaces::Rigid::IDENTITY));
            let a = sketch.point(golf_spaces::Point2::new(reach, 0.));
            let b = sketch.point(golf_spaces::Point2::new(reach + 1., 0.));
            sketch.constraints = vec![
                Constraint::Fixed(a),
                Constraint::Fixed(b),
                Constraint::Distance(a, b, 1. + difference),
            ];
            let report = solve(&mut sketch);
            if ok {
                assert!(report.is_ok());
            } else {
                assert_eq!(report, Err(SolveError::Conflict(vec![2])));
            }
        }
    }

    #[test]
    fn each_equations_gradient_is_its_derivative() {
        let x = [0.3, -0.2, 2.1, 0.4, 1.7, 2.6, -0.5, 1.9, 1.25];
        let (radius, arc) = (
            Radius::Own(8),
            Radius::Arc {
                centre: 0,
                start: 2,
            },
        );
        let equations = [
            Equation::Same(0, 3),
            Equation::Fixed(1, 0.5),
            Equation::Length(0, 2, 1.),
            Equation::Beside {
                point: 4,
                start: 0,
                end: 2,
                value: 0.1,
            },
            Equation::Turn([0, 2], [4, 6], 0.3),
            Equation::Cross([0, 2], [4, 6]),
            Equation::Dot([0, 2], [4, 6]),
            Equation::RadiusIs(arc, 2.),
            Equation::Centres {
                centres: [0, 4],
                radii: [arc, radius],
                signs: [1., -1.],
            },
            Equation::LineTouches {
                start: 2,
                end: 4,
                centre: 6,
                radius,
                sign: -1.,
            },
            Equation::ArcEnd {
                centre: 0,
                start: 2,
                end: 6,
            },
            Equation::OnCircle {
                point: 4,
                centre: 0,
                radius: arc,
            },
            Equation::OnCircle {
                point: 4,
                centre: 0,
                radius,
            },
            Equation::SameLength([0, 2], [4, 6]),
            Equation::SameRadius(arc, radius),
            Equation::Halfway(0, [2, 4]),
            Equation::Opposite {
                points: [0, 2],
                start: 4,
                end: 6,
            },
            Equation::Level {
                points: [0, 2],
                start: 4,
                end: 6,
            },
        ];
        for equation in equations {
            let mut analytic = [0.; 9];
            equation.gradient(&x, &mut |u, d| analytic[u] += d);
            for (u, &found) in analytic.iter().enumerate() {
                let h = 1e-6;
                let (mut up, mut down) = (x, x);
                up[u] += h;
                down[u] -= h;
                let central = (equation.value(&up) - equation.value(&down)) / (2. * h);
                assert!(
                    (found - central).abs() <= DIFFERENCE,
                    "{equation:?} by {u}: {found} is not {central}"
                );
            }
        }
    }
}
