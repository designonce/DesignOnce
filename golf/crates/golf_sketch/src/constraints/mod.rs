/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Lines and circles in a sketch's coordinates constrained to touch curves and pass through
//! points.
//!
//! A target curve is read whole, at its own parameter; whether a contact falls inside an edge's
//! span is left to the caller. A [`Tangency`] says how a solution may sit against a target: the
//! inside of a circle is its disc, of another closed curve the region it bounds, and of an open
//! curve or a line the side to its left. Lines, circles and points are solved in closed form; other
//! curves by Newton's method from samples along them, so a solution there can be missed.

mod lines;
mod system;

use golf_core::geometry::Pcurve;
use golf_core::geometry::Umm;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
pub use lines::LineSolution;
pub use lines::lines_tangent_at_angle;
pub use lines::lines_tangent_to_two;
use nalgebra::DVector;
use system::Quadric;

/// Samples along a curve target that its contacts with a solution are searched from.
const SAMPLES: usize = 24;
/// Seeds of the search for circles touching a curve target, per piece of it along which both
/// coordinates only rise or only fall.
const SEEDS_PER_PIECE: usize = 2;
/// Halvings of a piece of a curve target to find where a coordinate turns.
const HALVINGS: usize = 40;
/// Pieces a curve target is cut into to tell its inside and whether it stays to one side of a
/// solution.
const OUTLINE_PIECES: usize = 64;
/// How many powers of two either side of the inputs' size a line of solutions is tested at: at radii
/// of the size times each, and at steps of that from the line's known points.
const FAMILY_SPREAD: i32 = 10;

/// Why the functions of this module could not look for solutions.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ConstraintError {
    /// The tolerance is not finite and above zero.
    #[error("the tolerance is not positive")]
    Tolerance,
    /// A radius asked for, or a circle target's, is not positive.
    #[error("a radius is not positive")]
    Radius,
    /// A line target's or a reference direction has no length.
    #[error("a direction has no length")]
    Direction,
    /// A line was asked to touch a [`Target::Line`].
    #[error("a line cannot touch a line")]
    LineAgainstLine,
    /// The conditions hold for a family of solutions, not for isolated ones.
    #[error("infinitely many solutions")]
    Infinite,
}

/// How a solution may sit against a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tangency {
    /// Any way.
    Unqualified,
    /// The solution encloses the target.
    Enclosing,
    /// The solution lies inside the target.
    Enclosed,
    /// Each lies outside the other.
    Outside,
}

/// Something a solution touches or passes through.
#[derive(Clone, Copy, Debug)]
pub enum Target<'a> {
    /// A point the solution passes through.
    Point(Point2),
    /// The whole line through `origin` along `direction`.
    Line {
        /// A point on the line, from which contacts are measured.
        origin: Point2,
        /// The line's direction, not of zero length.
        direction: Vector2,
    },
    /// A whole circle.
    Circle {
        /// The centre.
        centre: Point2,
        /// The radius, above zero.
        radius: f64,
    },
    /// Another curve, searched over `span` of its `u`.
    Curve {
        /// The curve, in the sketch's coordinates.
        curve: &'a Pcurve,
        /// The range of the curve's parameter, from start to end, to search.
        span: (f64, f64),
    },
}

/// A target and how a solution may sit against it.
#[derive(Clone, Copy, Debug)]
pub struct Touch<'a> {
    /// What the solution touches or passes through.
    pub target: Target<'a>,
    /// How the solution may sit against the target.
    pub tangency: Tangency,
}

impl<'a> Touch<'a> {
    /// `target`, touched as `tangency` allows.
    pub fn new(target: Target<'a>, tangency: Tangency) -> Self {
        Self { target, tangency }
    }

    /// `target`, touched in any way: [`Tangency::Unqualified`].
    pub fn any(target: Target<'a>) -> Self {
        Self::new(target, Tangency::Unqualified)
    }
}

impl Target<'_> {
    /// A line target with no direction is [`ConstraintError::Direction`], and a circle target
    /// whose radius is not positive is [`ConstraintError::Radius`].
    fn check(&self) -> Result<(), ConstraintError> {
        match *self {
            Target::Line { direction, .. } if direction.try_normalize().is_none() => {
                Err(ConstraintError::Direction)
            }
            Target::Circle { radius, .. } => positive(radius, ConstraintError::Radius),
            _ => Ok(()),
        }
    }

    /// How far the target reaches from the origin, at its point, origin, circle or start.
    fn size(&self) -> f64 {
        match *self {
            Target::Point(p) => p.length(),
            Target::Line { origin, .. } => origin.length(),
            Target::Circle { centre, radius } => centre.length() + radius,
            Target::Curve { curve, span } => curve.point(Umm(span.0)).0.length(),
        }
    }
}

/// Where a solution touches a target: the point, and the target's parameter there: length along a
/// line from its origin, along a circle from its +x side anticlockwise, a curve's own `u`, and 0
/// for a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// Where the solution touches the target.
    pub point: Point2,
    /// The target's parameter at the point.
    pub on_target: f64,
}

/// A circle that meets the conditions asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct CircleSolution {
    /// The centre.
    pub centre: Point2,
    /// The radius, above zero.
    pub radius: f64,
    /// One per target the solution touches, in order; `None` where it is the target itself.
    pub contacts: Vec<Option<Contact>>,
}

fn left(v: &Vector2) -> Vector2 {
    Vector2::new(-v.y, v.x)
}

/// A curve target's point and unit left normal at `t`, and its tangent.
fn frame(curve: &Pcurve, t: f64) -> (Point2, Vector2, Vector2) {
    let p = curve.point(Umm(t)).0;
    let d = curve.tangent(Umm(t));
    let n = left(&d)
        .try_normalize_over(f64::MIN_POSITIVE)
        .unwrap_or_default();
    (p, n, d)
}

/// The parameters spread across a span.
fn samples((a, b): (f64, f64)) -> impl Iterator<Item = f64> {
    (0..SAMPLES).map(move |k| a + (b - a) * (k as f64 + 0.5) / SAMPLES as f64)
}

/// What a search reads from a curve target over its span: points along it, ends included; the
/// side of it its inside is on, 1 for its left; and the parameters to seed the search for circles
/// touching it from.
struct Outline {
    points: Vec<Point2>,
    inside: f64,
    seeds: Vec<f64>,
}

impl Outline {
    /// The inside of an open curve is its left, and of a closed one the left where it turns
    /// anticlockwise. The seeds are spread along each piece of the curve along which both
    /// coordinates only rise or only fall, as far as its tangents at the ends of
    /// [`OUTLINE_PIECES`] equal pieces show.
    fn new(curve: &Pcurve, (a, b): (f64, f64)) -> Self {
        let at = |k: usize| a + (b - a) * k as f64 / OUTLINE_PIECES as f64;
        let points = (0..=OUTLINE_PIECES)
            .map(|k| curve.point(Umm(at(k))).0)
            .collect::<Vec<_>>();
        let (p, q) = (points[0], points[OUTLINE_PIECES]);
        let left = (p - q).length() > 1e-9 * (1. + p.length())
            || points.windows(2).map(|w| w[0].perp_dot(w[1])).sum::<f64>() >= 0.;
        let mut breaks = vec![a, b];
        for k in 0..OUTLINE_PIECES {
            let (lo, hi) = (at(k), at(k + 1));
            for axis in 0..2 {
                let rising = |t: f64| curve.tangent(Umm(t))[axis] > 0.;
                let from = rising(lo);
                if from == rising(hi) {
                    continue;
                }
                let (mut x, mut y) = (lo, hi);
                for _ in 0..HALVINGS {
                    let m = (x + y) / 2.;
                    match rising(m) == from {
                        true => x = m,
                        false => y = m,
                    }
                }
                breaks.push((x + y) / 2.);
            }
        }
        breaks.sort_by(f64::total_cmp);
        let seeds = breaks
            .windows(2)
            .flat_map(|w| {
                (0..SEEDS_PER_PIECE)
                    .map(move |k| w[0] + (w[1] - w[0]) * (k as f64 + 0.5) / SEEDS_PER_PIECE as f64)
            })
            .collect();
        Self {
            points,
            inside: if left { 1. } else { -1. },
            seeds,
        }
    }

    fn of(target: &Target) -> Option<Self> {
        match *target {
            Target::Curve { curve, span } => Some(Outline::new(curve, span)),
            _ => None,
        }
    }
}

/// The parameter near `t0` on the curve where its tangent is square to the way to `c`.
fn foot(curve: &Pcurve, span: (f64, f64), c: &Point2, t0: f64) -> Option<f64> {
    let f = |v: &DVector<f64>| {
        let (p, _, d) = frame(curve, v[0]);
        DVector::from_element(1, d.dot(p - c))
    };
    system::newton(f, DVector::from_element(1, t0), &[(0, span)]).map(|t| t[0])
}

/// A condition on a solution circle, with a curve target's outline.
enum Condition<'a> {
    Touch(&'a Touch<'a>, Option<Outline>),
    Radius(f64),
    Centre(Point2),
    On(&'a Target<'a>, Option<Outline>),
}

/// One equation, or one condition on a curve target that is solved with a parameter on it.
#[derive(Clone, Copy)]
enum Term<'a> {
    Quadric(Quadric),
    /// The centre is the radius from the curve on side `side` (1 for the left).
    Beside {
        curve: &'a Pcurve,
        span: (f64, f64),
        seeds: &'a [f64],
        side: f64,
    },
    /// The centre lies on the curve.
    On {
        curve: &'a Pcurve,
        span: (f64, f64),
        seeds: &'a [f64],
    },
}

/// `|c - p|² = (radius + sign r)²`.
fn circle_quadric(centre: &Point2, radius: f64, sign: f64) -> Quadric {
    Quadric {
        a: 1.,
        b: -1.,
        l: Vector3::new(-2. * centre.x, -2. * centre.y, -2. * radius * sign),
        k: centre.length_squared() - radius * radius,
    }
}

/// `n · (c - origin) = side r`, `n` the unit left normal.
fn line_quadric(origin: &Point2, direction: &Vector2, side: f64) -> Quadric {
    let n = left(&direction.normalize());
    Quadric::linear(Vector3::new(n.x, n.y, -side), -n.dot(*origin))
}

impl<'a> Condition<'a> {
    fn touch(touch: &'a Touch<'a>) -> Self {
        Condition::Touch(touch, Outline::of(&touch.target))
    }

    fn on(target: &'a Target<'a>) -> Self {
        Condition::On(target, Outline::of(target))
    }

    fn size(&self) -> f64 {
        match self {
            Condition::Touch(touch, _) => touch.target.size(),
            Condition::On(target, _) => target.size(),
            Condition::Radius(r) => *r,
            Condition::Centre(c) => c.length(),
        }
    }

    /// The ways the condition can hold, each the terms that state it.
    fn ways(&self) -> Vec<Vec<Term<'_>>> {
        let sides = |tangency: Tangency, inside: f64| match tangency {
            Tangency::Unqualified => vec![1., -1.],
            Tangency::Enclosed | Tangency::Enclosing => vec![inside],
            Tangency::Outside => vec![-inside],
        };
        match self {
            Condition::Touch(touch, outline) => match &touch.target {
                Target::Point(p) => vec![vec![Term::Quadric(circle_quadric(p, 0., 1.))]],
                Target::Line { origin, direction } => match touch.tangency {
                    Tangency::Enclosing => Vec::new(),
                    t => sides(t, 1.)
                        .into_iter()
                        .map(|s| vec![Term::Quadric(line_quadric(origin, direction, s))])
                        .collect(),
                },
                Target::Circle { centre, radius } => {
                    let signs = match touch.tangency {
                        Tangency::Unqualified => vec![1., -1.],
                        Tangency::Outside => vec![1.],
                        Tangency::Enclosed | Tangency::Enclosing => vec![-1.],
                    };
                    signs
                        .into_iter()
                        .map(|s| vec![Term::Quadric(circle_quadric(centre, *radius, s))])
                        .collect()
                }
                Target::Curve { curve, span } => {
                    let (inside, seeds) = outline
                        .as_ref()
                        .map_or((1., &[][..]), |o| (o.inside, &o.seeds[..]));
                    sides(touch.tangency, inside)
                        .into_iter()
                        .map(|side| {
                            vec![Term::Beside {
                                curve,
                                span: *span,
                                seeds,
                                side,
                            }]
                        })
                        .collect()
                }
            },
            Condition::Radius(r) => {
                vec![vec![Term::Quadric(Quadric::linear(Vector3::Z, -r))]]
            }
            Condition::Centre(c) | Condition::On(Target::Point(c), _) => vec![vec![
                Term::Quadric(Quadric::linear(Vector3::X, -c.x)),
                Term::Quadric(Quadric::linear(Vector3::Y, -c.y)),
            ]],
            Condition::On(Target::Line { origin, direction }, _) => {
                vec![vec![Term::Quadric(line_quadric(origin, direction, 0.))]]
            }
            Condition::On(Target::Circle { centre, radius }, _) => {
                vec![vec![Term::Quadric(Quadric {
                    a: 1.,
                    b: 0.,
                    l: Vector3::new(-2. * centre.x, -2. * centre.y, 0.),
                    k: centre.length_squared() - radius * radius,
                })]]
            }
            Condition::On(Target::Curve { curve, span }, outline) => vec![vec![Term::On {
                curve,
                span: *span,
                seeds: outline.as_ref().map_or(&[][..], |o| &o.seeds[..]),
            }]],
        }
    }
}

/// Every combination of one way of each condition.
fn combinations<'s>(conditions: &'s [Condition]) -> Vec<Vec<Term<'s>>> {
    conditions.iter().fold(vec![Vec::new()], |sofar, c| {
        let ways = c.ways();
        sofar
            .iter()
            .flat_map(|terms| {
                ways.iter().map(move |way| {
                    let mut next = terms.clone();
                    next.extend(way.iter().copied());
                    next
                })
            })
            .collect()
    })
}

/// The circles `(x, y, r)` meeting one combination of terms: in closed form, or from each set of
/// samples on the curve terms, with each curve's tangent there standing in for it, refined by
/// Newton's method with the curves' parameters.
fn candidates(terms: &[Term]) -> Result<Vec<Vector3>, system::Family> {
    let curves = terms
        .iter()
        .filter(|t| !matches!(t, Term::Quadric(_)))
        .count();
    let quadric = |term: &Term, t: Option<f64>| match (*term, t) {
        (Term::Quadric(q), _) => q,
        (Term::Beside { curve, side, .. }, Some(t)) => {
            let (p, _, d) = frame(curve, t);
            line_quadric(&p, &d, side)
        }
        (Term::On { curve, .. }, Some(t)) => {
            let (p, _, d) = frame(curve, t);
            line_quadric(&p, &d, 0.)
        }
        _ => Quadric::linear(Vector3::ZERO, 0.),
    };
    if curves == 0 {
        let Ok(equations) =
            <[Quadric; 3]>::try_from(terms.iter().map(|t| quadric(t, None)).collect::<Vec<_>>())
        else {
            return Ok(Vec::new());
        };
        return system::solve(&equations);
    }
    // Each set of samples, one per curve term.
    let spans = terms
        .iter()
        .filter_map(|t| match t {
            Term::Beside { span, .. } | Term::On { span, .. } => Some(*span),
            Term::Quadric(_) => None,
        })
        .collect::<Vec<_>>();
    let per_curve = terms
        .iter()
        .filter_map(|t| match t {
            Term::Beside { seeds, .. } | Term::On { seeds, .. } => Some(*seeds),
            Term::Quadric(_) => None,
        })
        .collect::<Vec<_>>();
    let seeds = per_curve
        .iter()
        .fold(vec![Vec::new()], |sofar: Vec<Vec<f64>>, these| {
            sofar
                .iter()
                .flat_map(|s| {
                    these.iter().map(move |&t| {
                        let mut next = s.clone();
                        next.push(t);
                        next
                    })
                })
                .collect()
        });
    let mut found = Vec::new();
    for seed in seeds {
        let mut k = 0;
        let equations = terms
            .iter()
            .map(|term| match term {
                Term::Quadric(_) => quadric(term, None),
                _ => {
                    k += 1;
                    quadric(term, Some(seed[k - 1]))
                }
            })
            .collect::<Vec<_>>();
        let Ok(equations) = <[Quadric; 3]>::try_from(equations) else {
            continue;
        };
        // A family from the tangents standing in for the curves is not one of the curves'.
        for z in system::solve(&equations).unwrap_or_default() {
            if let Some(z) = refine(terms, z, &seed, &spans) {
                found.push(z);
            }
        }
    }
    Ok(found)
}

/// The circle near `z`, with curve parameters near `seeds` and inside `spans`, that meets the terms
/// exactly.
fn refine(terms: &[Term], z: Vector3, seeds: &[f64], spans: &[(f64, f64)]) -> Option<Vector3> {
    let start = DVector::from_iterator(
        3 + seeds.len(),
        z.to_array().into_iter().chain(seeds.iter().copied()),
    );
    let f = |v: &DVector<f64>| {
        let c = Vector3::new(v[0], v[1], v[2]);
        let mut out = Vec::new();
        let mut k = 3;
        for term in terms {
            match *term {
                Term::Quadric(q) => out.push(q.value(&c)),
                Term::Beside { curve, side, .. } => {
                    let (p, n, _) = frame(curve, v[k]);
                    let at = p + n * (side * c.z);
                    out.extend([c.x - at.x, c.y - at.y]);
                    k += 1;
                }
                Term::On { curve, .. } => {
                    let p = curve.point(Umm(v[k])).0;
                    out.extend([c.x - p.x, c.y - p.y]);
                    k += 1;
                }
            }
        }
        DVector::from_vec(out)
    };
    let spans = spans
        .iter()
        .enumerate()
        .map(|(k, &span)| (3 + k, span))
        .collect::<Vec<_>>();
    let solved = system::newton(f, start, &spans)?;
    Some(Vector3::new(solved[0], solved[1], solved[2]))
}

/// Where the circle about `c` of radius `r` touches the target, if it touches it within
/// `tolerance` and sits against it as allowed; `Some(None)` where it is the target itself.
fn touches(
    touch: &Touch,
    outline: Option<&Outline>,
    c: &Point2,
    r: f64,
    tolerance: f64,
) -> Option<Option<Contact>> {
    match &touch.target {
        Target::Point(p) => {
            { ((c - p).length() - r).abs() <= tolerance }.then_some(Some(Contact {
                point: *p,
                on_target: 0.,
            }))
        }
        Target::Line { origin, direction } => {
            let d = direction.normalize();
            let off = left(&d).dot(c - origin);
            let side_ok = match touch.tangency {
                Tangency::Unqualified => true,
                Tangency::Enclosed => off > 0.,
                Tangency::Outside => off < 0.,
                Tangency::Enclosing => false,
            };
            let along = d.dot(c - origin);
            (side_ok && (off.abs() - r).abs() <= tolerance).then_some(Some(Contact {
                point: origin + d * along,
                on_target: along,
            }))
        }
        Target::Circle { centre, radius } => {
            let d = (c - centre).length();
            if d <= tolerance && (r - radius).abs() <= tolerance {
                return Some(None);
            }
            let outside = (d - (radius + r)).abs() <= tolerance;
            let enclosing = (d - (r - radius)).abs() <= tolerance && r > *radius;
            let enclosed = (d - (radius - r)).abs() <= tolerance && *radius > r;
            let ok = match touch.tangency {
                Tangency::Unqualified => outside || enclosing || enclosed,
                Tangency::Outside => outside,
                Tangency::Enclosing => enclosing,
                Tangency::Enclosed => enclosed,
            };
            if !ok || d <= tolerance {
                return None;
            }
            // Round a target it encloses, a solution touches the far side of it.
            let away = match touch.tangency {
                Tangency::Enclosing => true,
                Tangency::Unqualified => enclosing && !outside,
                Tangency::Outside | Tangency::Enclosed => false,
            };
            let dir = (c - centre) / d * if away { -1. } else { 1. };
            Some(Some(Contact {
                point: centre + dir * *radius,
                on_target: real::atan2(dir.y, dir.x).rem_euclid(core::f64::consts::TAU) * radius,
            }))
        }
        Target::Curve { curve, span } => {
            // The nearest sample, refined.
            let distance = |t: f64| ((curve.point(Umm(t)).0 - c).length() - r).abs();
            let t0 = samples(*span).min_by(|a, b| distance(*a).total_cmp(&distance(*b)))?;
            let t = foot(curve, *span, c, t0)?;
            let (p, n, _) = frame(curve, t);
            if ((p - c).length() - r).abs() > tolerance {
                return None;
            }
            let side = n.dot(c - p);
            let outline = outline?;
            let all_out = |inner: bool| {
                outline.points.iter().all(|q| match inner {
                    true => (q - c).length() <= r + tolerance,
                    false => (q - c).length() >= r - tolerance,
                })
            };
            let ok = match touch.tangency {
                Tangency::Unqualified => true,
                Tangency::Enclosed => side * outline.inside > 0. && all_out(false),
                Tangency::Enclosing => side * outline.inside > 0. && all_out(true),
                Tangency::Outside => side * outline.inside < 0. && all_out(false),
            };
            ok.then_some(Some(Contact {
                point: p,
                on_target: t,
            }))
        }
    }
}

/// Whether the centre is on the target within `tolerance`.
fn on(target: &Target, c: &Point2, tolerance: f64) -> bool {
    match target {
        Target::Point(p) => (c - p).length() <= tolerance,
        Target::Line { origin, direction } => {
            left(&direction.normalize()).dot(c - origin).abs() <= tolerance
        }
        Target::Circle { centre, radius } => ((c - centre).length() - radius).abs() <= tolerance,
        Target::Curve { curve, span } => samples(*span).any(|t0| {
            foot(curve, *span, c, t0)
                .is_some_and(|t| (curve.point(Umm(t)).0 - c).length() <= tolerance)
        }),
    }
}

/// Every circle meeting all the conditions, which state three equations between them; an error
/// where one way of meeting them holds for a family of circles that the conditions allow.
fn solve_circles(
    conditions: &[Condition],
    tolerance: f64,
) -> Result<Vec<CircleSolution>, ConstraintError> {
    positive(tolerance, ConstraintError::Tolerance)?;
    for condition in conditions {
        match condition {
            Condition::Touch(touch, _) => touch.target.check()?,
            Condition::On(target, _) => target.check()?,
            Condition::Radius(r) => positive(*r, ConstraintError::Radius)?,
            Condition::Centre(_) => {}
        }
    }
    let size = conditions.iter().map(Condition::size).fold(0., f64::max);
    // Inputs all at the origin, such as lines through it, have no size of their own.
    let size = match size > 0. {
        true => size,
        false => 1.,
    };
    let mut found: Vec<CircleSolution> = Vec::new();
    for terms in combinations(conditions) {
        let candidates = match candidates(&terms) {
            Ok(candidates) => candidates,
            // A family none of whose tested points the conditions allow gives nothing.
            Err(family) => {
                match family.points.is_empty()
                    || tested(&family, size).any(|z| meets(conditions, &z, tolerance).is_some())
                {
                    true => return Err(ConstraintError::Infinite),
                    false => continue,
                }
            }
        };
        for z in candidates {
            let Some(solution) = meets(conditions, &z, tolerance) else {
                continue;
            };
            let seen = found.iter().any(|s| {
                (s.centre - solution.centre).length() <= tolerance
                    && (s.radius - solution.radius).abs() <= tolerance
            });
            if !seen {
                found.push(solution);
            }
        }
    }
    Ok(found)
}

/// The points of a family to test against the conditions: its known points and, along a line of
/// them, the points from each whose radius, or whose distance from it, is `size` times a power of
/// two up to [`FAMILY_SPREAD`] either way.
fn tested(family: &system::Family, size: f64) -> impl Iterator<Item = Vector3> + '_ {
    let along = family.direction.into_iter().flat_map(move |u| {
        family.points.iter().flat_map(move |&z| {
            (-FAMILY_SPREAD..=FAMILY_SPREAD).flat_map(move |k| {
                let d = size * 2f64.powi(k);
                let to_radius = (u.z != 0.).then(|| (d - z.z) / u.z);
                [d, -d].into_iter().chain(to_radius).map(move |s| z + u * s)
            })
        })
    });
    family.points.iter().copied().chain(along)
}

/// The circle `(x, y, r)` as a solution, if it meets every condition within `tolerance`.
fn meets(conditions: &[Condition], z: &Vector3, tolerance: f64) -> Option<CircleSolution> {
    let (c, r) = (Point2::new(z.x, z.y), z.z);
    if !(r > tolerance && z.is_finite()) {
        return None;
    }
    let mut contacts = Vec::new();
    for condition in conditions {
        let ok = match condition {
            Condition::Touch(touch, outline) => {
                contacts.push(touches(touch, outline.as_ref(), &c, r, tolerance)?);
                true
            }
            Condition::Radius(want) => (r - want).abs() <= tolerance,
            Condition::Centre(want) => (c - want).length() <= tolerance,
            Condition::On(target, _) => on(target, &c, tolerance),
        };
        if !ok {
            return None;
        }
    }
    Some(CircleSolution {
        centre: c,
        radius: r,
        contacts,
    })
}

fn positive(value: f64, error: ConstraintError) -> Result<(), ConstraintError> {
    match value.is_finite() && value > 0. {
        true => Ok(()),
        false => Err(error),
    }
}

/// Every circle touching all three targets.
pub fn circles_tangent_to_three(
    first: &Touch,
    second: &Touch,
    third: &Touch,
    tolerance: f64,
) -> Result<Vec<CircleSolution>, ConstraintError> {
    solve_circles(
        &[
            Condition::touch(first),
            Condition::touch(second),
            Condition::touch(third),
        ],
        tolerance,
    )
}

/// Every circle of `radius` touching both targets.
pub fn circles_tangent_to_two_with_radius(
    first: &Touch,
    second: &Touch,
    radius: f64,
    tolerance: f64,
) -> Result<Vec<CircleSolution>, ConstraintError> {
    solve_circles(
        &[
            Condition::touch(first),
            Condition::touch(second),
            Condition::Radius(radius),
        ],
        tolerance,
    )
}

/// Every circle touching both targets whose centre lies on `centre_on`.
pub fn circles_tangent_to_two_centred_on(
    first: &Touch,
    second: &Touch,
    centre_on: &Target,
    tolerance: f64,
) -> Result<Vec<CircleSolution>, ConstraintError> {
    solve_circles(
        &[
            Condition::touch(first),
            Condition::touch(second),
            Condition::on(centre_on),
        ],
        tolerance,
    )
}

/// Every circle about `centre` touching the target.
pub fn circles_tangent_with_centre(
    target: &Touch,
    centre: Point2,
    tolerance: f64,
) -> Result<Vec<CircleSolution>, ConstraintError> {
    solve_circles(
        &[Condition::touch(target), Condition::Centre(centre)],
        tolerance,
    )
}

/// Every circle of `radius` touching the target whose centre lies on `centre_on`.
pub fn circles_tangent_with_radius_centred_on(
    target: &Touch,
    centre_on: &Target,
    radius: f64,
    tolerance: f64,
) -> Result<Vec<CircleSolution>, ConstraintError> {
    solve_circles(
        &[
            Condition::touch(target),
            Condition::on(centre_on),
            Condition::Radius(radius),
        ],
        tolerance,
    )
}
