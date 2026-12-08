/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Lines constrained to touch targets. A line is held as its unit left normal `n` and `h`, its
//! points being those with `n · p = h`. A target sits inside a line where it is to the line's left.

use core::f64::consts::TAU;

use golf_core::geometry::Pcurve;
use golf_core::geometry::Umm;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Vector2;
use golf_spaces::real;
use nalgebra::DVector;

use super::ConstraintError;
use super::Contact;
use super::Tangency;
use super::Target;
use super::Touch;
use super::frame;
use super::samples;
use super::system;

/// A line through `origin`, where it touches its first target, along the unit `direction`.
#[derive(Clone, Debug, PartialEq)]
pub struct LineSolution {
    /// Where the line touches its first target.
    pub origin: Point2,
    /// The line's direction, of unit length.
    pub direction: Vector2,
    /// One per target, in order.
    pub contacts: Vec<Option<Contact>>,
}

/// A target as lines read it: a point or circle by its centre and radius, or another curve.
enum Round<'a> {
    Disc(Point2, f64),
    Curve(&'a Pcurve, (f64, f64)),
}

fn round<'a>(target: &Target<'a>) -> Result<Round<'a>, ConstraintError> {
    match target {
        Target::Point(p) => Ok(Round::Disc(*p, 0.)),
        Target::Circle { centre, radius } => Ok(Round::Disc(*centre, *radius)),
        Target::Curve { curve, span } => Ok(Round::Curve(curve, *span)),
        Target::Line { .. } => Err(ConstraintError::LineAgainstLine),
    }
}

/// The sides of the line a target may be on: 1 for its left. The inside of a line is its left, so
/// a line encloses a target on its left, the two are outside each other where it is on its right,
/// and a line is never inside a target.
fn sides(tangency: Tangency) -> Vec<f64> {
    match tangency {
        Tangency::Unqualified => vec![1., -1.],
        Tangency::Enclosing => vec![1.],
        Tangency::Outside => vec![-1.],
        Tangency::Enclosed => Vec::new(),
    }
}

fn normal(theta: f64) -> Vector2 {
    Vector2::new(real::cos(theta), real::sin(theta))
}

/// Where the line `(n, h)` touches the target, if it does within `tolerance` on an allowed side.
fn touches(touch: &Touch, n: &Vector2, h: f64, tolerance: f64) -> Option<Contact> {
    let side_ok = |s: f64| sides(touch.tangency).iter().any(|&a| a * s > 0. || s == 0.);
    match round(&touch.target).ok()? {
        Round::Disc(c, r) => {
            let off = n.dot(c) - h;
            if (off.abs() - r).abs() > tolerance || (r > 0. && !side_ok(off)) {
                return None;
            }
            let point = c - n * off;
            let d = point - c;
            Some(Contact {
                point,
                on_target: if r > 0. {
                    real::atan2(d.y, d.x).rem_euclid(TAU) * r
                } else {
                    0.
                },
            })
        }
        Round::Curve(curve, span) => {
            // Where the curve runs along the line.
            let along = |t: f64| {
                let (_, _, d) = frame(curve, t);
                n.dot(d)
            };
            samples(span)
                .filter_map(|t0| {
                    let f = |v: &DVector<f64>| DVector::from_element(1, along(v[0]));
                    system::newton(f, DVector::from_element(1, t0), &[(0, span)]).map(|t| t[0])
                })
                .find_map(|t| {
                    let (p, _, d) = frame(curve, t);
                    let off = n.dot(p) - h;
                    // The curve is on the side its curvature turns to: its own left where it turns
                    // anticlockwise.
                    let (_, _, e) = frame(curve, t + 1e-6 * (span.1 - span.0));
                    let turn = d.perp_dot(e);
                    let bulge = if n.dot(super::left(&d)) > 0. {
                        turn
                    } else {
                        -turn
                    };
                    (off.abs() <= tolerance && side_ok(bulge)).then_some(Contact {
                        point: p,
                        on_target: t,
                    })
                })
        }
    }
}

/// Lines from both targets read as discs, each on each allowed side; [`system::Family`] where the
/// discs are one, on one side, so that every line touching one touches the other.
fn closed_form(
    a: (Point2, f64, &[f64]),
    b: (Point2, f64, &[f64]),
) -> Result<Vec<(f64, f64)>, system::Family> {
    let mut found = Vec::new();
    let d = a.0 - b.0;
    let length = d.length();
    if length <= f64::MIN_POSITIVE {
        let one =
            a.2.iter()
                .any(|sa| b.2.iter().any(|sb| sa * a.1 == sb * b.1));
        return match one {
            true => Err(system::Family::default()),
            false => Ok(found),
        };
    }
    let phi = real::atan2(d.y, d.x);
    for &sa in a.2 {
        for &sb in b.2 {
            let s = sa * a.1 - sb * b.1;
            if s.abs() > length * (1. + 1e-12) {
                continue;
            }
            let spread = real::acos((s / length).clamp(-1., 1.));
            for theta in [phi + spread, phi - spread] {
                let n = normal(theta);
                found.push((theta, n.dot(a.0) - sa * a.1));
            }
        }
    }
    Ok(found)
}

/// Every line touching both targets.
pub fn lines_tangent_to_two(
    first: &Touch,
    second: &Touch,
    tolerance: f64,
) -> Result<Vec<LineSolution>, ConstraintError> {
    super::positive(tolerance, ConstraintError::Tolerance)?;
    first.target.check()?;
    second.target.check()?;
    let (a, b) = (round(&first.target)?, round(&second.target)?);
    // A disc and the sides it may be on; a curve's sample read as a point, either side.
    let as_disc = |r: &Round, t: Option<f64>, tangency: Tangency| -> (Point2, f64, Vec<f64>) {
        match (r, t) {
            (Round::Disc(c, radius), _) => {
                let s = if *radius > 0. {
                    sides(tangency)
                } else {
                    vec![1.]
                };
                (*c, *radius, s)
            }
            (Round::Curve(curve, _), Some(t)) => (curve.point(Umm(t)).0, 0., vec![1.]),
            (Round::Curve(..), None) => (Point2::ZERO, 0., Vec::new()),
        }
    };
    let span = |r: &Round| match r {
        Round::Curve(_, s) => Some(*s),
        Round::Disc(..) => None,
    };
    let seeds_of = |r: &Round| -> Vec<Option<f64>> {
        match span(r) {
            Some(s) => samples(s).map(Some).collect(),
            None => vec![None],
        }
    };
    let mut lines = Vec::new();
    for ta in seeds_of(&a) {
        for tb in seeds_of(&b) {
            let (ca, ra, sa) = as_disc(&a, ta, first.tangency);
            let (cb, rb, sb) = as_disc(&b, tb, second.tangency);
            // Two samples of curves read as one point say nothing of the curves.
            let lines_here = match closed_form((ca, ra, &sa), (cb, rb, &sb)) {
                Ok(lines) => lines,
                Err(_) if ta.is_some() || tb.is_some() => Vec::new(),
                Err(_) => return Err(ConstraintError::Infinite),
            };
            for (theta, h) in lines_here {
                let line = match (ta.is_some() || tb.is_some(), ta, tb) {
                    (false, ..) => Some((theta, h)),
                    (true, ta, tb) => refine(&a, &b, (theta, h), ta, tb, (&sa, &sb)),
                };
                if let Some(line) = line {
                    lines.push(line);
                }
            }
        }
    }
    Ok(keep(lines, &[first, second], tolerance))
}

/// The line near `(theta, h)` that touches both targets, curves at parameters near their seeds.
fn refine(
    a: &Round,
    b: &Round,
    (theta, h): (f64, f64),
    ta: Option<f64>,
    tb: Option<f64>,
    sides: (&[f64], &[f64]),
) -> Option<(f64, f64)> {
    let start = DVector::from_iterator(
        2 + ta.is_some() as usize + tb.is_some() as usize,
        [theta, h].into_iter().chain(ta).chain(tb),
    );
    let f = |v: &DVector<f64>| {
        let n = normal(v[0]);
        let mut out = Vec::new();
        let mut k = 2;
        for (r, side) in [(a, sides.0), (b, sides.1)] {
            match r {
                // Either side would do for a disc that may be on both: the line `(θ + π, -h)`
                // is the same line with the disc on its other side, and `keep` takes the two as
                // one.
                Round::Disc(c, radius) => {
                    out.push(n.dot(*c) - v[1] - side.first().copied().unwrap_or(1.) * radius)
                }
                Round::Curve(curve, _) => {
                    let (p, _, d) = frame(curve, v[k]);
                    out.extend([n.dot(p) - v[1], n.dot(d)]);
                    k += 1;
                }
            }
        }
        DVector::from_vec(out)
    };
    let spans = [a, b]
        .into_iter()
        .filter_map(|r| match r {
            Round::Curve(_, span) => Some(*span),
            Round::Disc(..) => None,
        })
        .enumerate()
        .map(|(k, span)| (2 + k, span))
        .collect::<Vec<_>>();
    let solved = system::newton(f, start, &spans)?;
    Some((solved[0], solved[1]))
}

/// The lines that touch every target within `tolerance`, once each whichever way they run.
fn keep(lines: Vec<(f64, f64)>, touches_: &[&Touch], tolerance: f64) -> Vec<LineSolution> {
    let mut kept: Vec<(Vector2, f64, LineSolution)> = Vec::new();
    for (theta, h) in lines {
        if !(theta.is_finite() && h.is_finite()) {
            continue;
        }
        let n = normal(theta);
        let contacts = touches_
            .iter()
            .map(|t| touches(t, &n, h, tolerance))
            .collect::<Vec<_>>();
        if contacts.iter().any(Option::is_none) {
            continue;
        }
        let same = kept.iter().any(|(m, g, _)| {
            ((m - n).length() <= 1e-9 && (g - h).abs() <= tolerance)
                || ((m + n).length() <= 1e-9 && (g + h).abs() <= tolerance)
        });
        if same {
            continue;
        }
        let origin = contacts[0].map_or(n * h, |c| c.point);
        kept.push((
            n,
            h,
            LineSolution {
                origin,
                direction: Vector2::new(n.y, -n.x),
                contacts,
            },
        ));
    }
    kept.into_iter().map(|(_, _, s)| s).collect()
}

/// Every line touching the target at `angle` radians anticlockwise from `reference`.
pub fn lines_tangent_at_angle(
    target: &Touch,
    reference: Vector2,
    angle: f64,
    tolerance: f64,
) -> Result<Vec<LineSolution>, ConstraintError> {
    super::positive(tolerance, ConstraintError::Tolerance)?;
    target.target.check()?;
    let d = real::rotation2(angle)
        * reference
            .try_normalize_over(f64::MIN_POSITIVE)
            .ok_or(ConstraintError::Direction)?;
    let n = super::left(&d);
    let theta = real::atan2(n.y, n.x);
    let lines = match round(&target.target)? {
        Round::Disc(c, r) => {
            let s = if r > 0. {
                sides(target.tangency)
            } else {
                vec![1.]
            };
            s.into_iter()
                .map(|s| (theta, n.dot(c) - s * r))
                .collect::<Vec<_>>()
        }
        Round::Curve(curve, span) => samples(span)
            .filter_map(|t0| {
                let f = |v: &DVector<f64>| {
                    let (_, _, e) = frame(curve, v[0]);
                    DVector::from_element(1, n.dot(e))
                };
                system::newton(f, DVector::from_element(1, t0), &[(0, span)])
                    .map(|t| (theta, n.dot(curve.point(Umm(t[0])).0)))
            })
            .collect(),
    };
    Ok(keep(lines, &[target], tolerance))
}
