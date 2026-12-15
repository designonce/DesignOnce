/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The face of a blend whose size follows a law along a line or an arc. Each section square to the
//! edge is the blend of one size there: the section of size one, scaled about the edge by the
//! law's value. It touches both faces along the whole edge, and is tangent to them.
//!
//! Along a line the law is a polynomial in length, and the face is exact. Along an arc the face is
//! rational in the arc's rational parameter `t`, whose angle is `2 atan(τ (2t - 1))` about the
//! piece's middle, and the law is followed through a polynomial in `t`: the law at the angle that
//! keeps the arctangent's series to a fixed degree. Its distance from the law is proven within a
//! solver's share of the tolerance, and the face through those sections is exact.

use std::ops::Add;
use std::ops::Mul;

use golf_core::geometry::Curve;
use golf_core::geometry::Isometry;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::nurbs::Homogeneous;
use golf_core::nurbs::KnotVector;
use golf_core::part::BASE_TOLERANCE;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_surfacing::Radius;
use golf_surfacing::SurfacingError;

use super::section::Across;
use super::section::Blended;
use crate::OpError;
use crate::assemble::Run;
use crate::planar::run;

/// The highest degree along the arc of a face along an arc. A design value, not rounding.
const MOST_ARC_DEGREE: usize = 12;

/// How many times the pieces of an arc are doubled before a law that cannot be followed within
/// the tolerance is refused.
const MOST_DOUBLINGS: usize = 10;

/// The section of size one across an edge, as a rational Bézier curve of its offsets from the edge,
/// from the first face to the second.
#[derive(Clone, Debug)]
pub(super) struct Section {
    weights: Vec<f64>,
    /// The offsets, each multiplied by its weight.
    points: Vec<Vector2>,
}

impl Section {
    /// The section of `unit`, the blend of size one across `across`: a fillet's arc, or a chamfer's
    /// line.
    pub fn new(across: &Across, unit: &Blended) -> Result<Self, OpError> {
        let x = across.point;
        let [a, b] = unit.meets.map(|m| m - x);
        let Some(centre) = unit.centre else {
            return Ok(Self {
                weights: vec![1., 1.],
                points: vec![a, b],
            });
        };
        let c = centre - x;
        let middle = unit.middle - x;
        // The cosine of half the arc's angle: its radius is one.
        let cos = (a - c).dot(middle - c);
        let size = rounding::size_of([x, centre, unit.middle]);
        if rounding::sign(cos, rounding::over(4, size)) != rounding::Sign::Positive {
            return Err(OpError::Unsupported(
                "a varying fillet whose arc turns half a circle or more",
            ));
        }
        // The middle point is where the arc's end tangents meet, times its weight.
        Ok(Self {
            weights: vec![1., cos, 1.],
            points: vec![a, c * cos + (middle - c), b],
        })
    }

    /// The least offset along the section's first axis, which the section stays at or above.
    fn least_first(&self) -> f64 {
        self.points
            .iter()
            .zip(&self.weights)
            .map(|(p, w)| p.x / w)
            .fold(f64::INFINITY, f64::min)
    }
}

/// Where the sections along an edge are placed.
#[derive(Clone, Copy, Debug)]
pub(super) enum Path {
    /// Along a line from `start` in the unit direction `along`. The section's axes are `across` and
    /// `up`, with the edge at their origin.
    Line {
        start: Point3,
        along: Vector3,
        across: Vector3,
        up: Vector3,
    },
    /// Round the axis through `centre` along the unit `axis`, from the unit `radial` towards the
    /// unit `turn`, both square to the axis and each other. The section's axes are the direction
    /// from the axis and `axis`, with their origin at `centre`; the edge is `radius` along the
    /// first.
    Arc {
        centre: Point3,
        axis: Vector3,
        radial: Vector3,
        turn: Vector3,
        radius: f64,
    },
}

/// The face of a varying blend and where it meets each face, from the path's start to its end.
#[derive(Clone, Debug)]
pub(super) struct Swept {
    pub surface: Placed<Surface>,
    pub contacts: [Run; 2],
}

/// A Bézier patch from the first length along the path to the second: its rows of weighted points,
/// one row for each control point along the path.
type Patch = (f64, f64, Vec<Vec<Homogeneous<Vector3>>>);

/// The face along `path` of the sections of `section`, each scaled about the edge by the law of
/// `pieces`. Each piece is `(from, to, size)` in length along the path from its start, and starts
/// where the one before ends; every size is positive.
pub(super) fn sweep(
    path: &Path,
    pieces: &[(f64, f64, Radius)],
    section: &Section,
) -> Result<Swept, OpError> {
    let mut patches = Vec::new();
    for (from, to, size) in pieces {
        match *path {
            Path::Line {
                start,
                along,
                across,
                up,
            } => {
                let carrier = Carrier {
                    weights: vec![1.; 2],
                    edge: vec![start + along * *from, start + along * *to],
                    axes: [vec![across; 2], vec![up; 2]],
                };
                let grid = carrier.patch(&size.bernstein(*from, *to), section);
                patches.push((*from, *to, grid));
            }
            Path::Arc { radius, centre, .. } => {
                let most = size.hull(*from, *to).1;
                // The sections stay off the axis: their points nearest it are still past it.
                let nearest = radius + most * section.least_first().min(0.);
                let error = rounding::over(4, rounding::size_of([centre]) + radius + most);
                if rounding::sign(nearest - BASE_TOLERANCE, error) != rounding::Sign::Positive {
                    return Err(OpError::Unsupported("a blend that reaches its axis"));
                }
                arc_patches(path, (*from, *to, size), section, &mut patches)?;
            }
        }
    }
    joined(&patches, section)
}

/// The edge and the section's axes along a piece of the path as rational Bézier curves of one
/// degree: the weights, and the edge's point and the axes each multiplied by the weight.
struct Carrier {
    weights: Vec<f64>,
    edge: Vec<Vector3>,
    axes: [Vec<Vector3>; 2],
}

impl Carrier {
    /// The patch of the sections of `section` scaled by the size whose Bernstein coefficients over
    /// the piece are `size`.
    fn patch(&self, size: &[f64], section: &Section) -> Vec<Vec<Homogeneous<Vector3>>> {
        let first = product(size, &self.axes[0]);
        let second = product(size, &self.axes[1]);
        let degree = first.len() - 1;
        let edge = elevate(&self.edge, degree);
        let weights = elevate(&self.weights, degree);
        (0..=degree)
            .map(|i| {
                section
                    .points
                    .iter()
                    .zip(&section.weights)
                    .map(|(p, w)| Homogeneous {
                        weighted: edge[i] * *w + first[i] * p.x + second[i] * p.y,
                        weight: weights[i] * *w,
                    })
                    .collect()
            })
            .collect()
    }
}

/// Adds the patches of the piece `(from, to, size)` along the arc `path`, each turning at most a
/// quarter turn and few enough that its size is within [`rounding::stop`] of the tolerance of the
/// law's.
fn arc_patches(
    path: &Path,
    (from, to, size): (f64, f64, &Radius),
    section: &Section,
    patches: &mut Vec<Patch>,
) -> Result<(), OpError> {
    let Path::Arc {
        centre,
        axis,
        radial,
        turn,
        radius,
    } = *path
    else {
        return Err(OpError::Invalid("an arc's patches along a line"));
    };
    let degree = size.coefficients.len().saturating_sub(1).max(1);
    // The arctangent's series is kept to `2 terms + 1`, so that the size is of degree
    // `degree (2 terms + 1)` and the face two more.
    let terms = ((MOST_ARC_DEGREE - 2) / degree).saturating_sub(1) / 2;
    let terms = terms.max(1);
    let (lowest, highest) = size.derivative().hull(from, to);
    let slope = lowest.abs().max(highest.abs());
    let scale = rounding::size_of([centre]) + radius;
    let need = rounding::stop(BASE_TOLERANCE, scale);
    let angle = (to - from) / radius;
    let quarters = (angle / core::f64::consts::FRAC_PI_2).ceil().max(1.) as usize;
    let count = (0..=MOST_DOUBLINGS)
        .map(|k| quarters << k)
        .find(|&n| {
            let half = angle / n as f64 / 2.;
            let tau = real::tan(half / 2.);
            // The series' error at `τ` bounds it over the piece, twice for the angle and twice
            // again for keeping the piece's ends; the size changes by at most `slope` per length.
            let error = 4. * tau.powi(2 * terms as i32 + 3) / (2 * terms + 3) as f64;
            radius * error * slope + rounding::of(scale) <= need
        })
        .ok_or(OpError::Unsupported(
            "a varying blend along an arc whose law cannot be followed within the tolerance",
        ))?;
    let place = |k: usize| from + (to - from) * k as f64 / count as f64;
    let along = |phi: f64| radial * real::cos(phi) + turn * real::sin(phi);
    for k in 0..count {
        let (a, b) = (place(k), place(k + 1));
        let (start, end) = (a / radius, b / radius);
        let half = (end - start) / 2.;
        let middle = start + half;
        let cos = real::cos(half);
        let tau = real::tan(half / 2.);
        let directions = [along(start), along(middle), along(end)];
        let carrier = Carrier {
            weights: vec![1., cos, 1.],
            edge: vec![
                centre + directions[0] * radius,
                centre * cos + directions[1] * radius,
                centre + directions[2] * radius,
            ],
            axes: [directions.to_vec(), vec![axis, axis * cos, axis]],
        };
        // The length along the path at `t`, with its ends where the piece's are.
        let series = arctangent(tau, terms);
        let at_end = series.iter().fold(0., |sum, c| sum + c);
        let length = series
            .iter()
            .enumerate()
            .map(|(j, c)| {
                let scaled = c * half * radius / at_end;
                match j {
                    0 => scaled + middle * radius,
                    _ => scaled,
                }
            })
            .collect::<Vec<_>>();
        let along_t = Radius {
            start: 0.,
            coefficients: composed(size, &length),
        };
        let grid = carrier.patch(&along_t.bernstein(0., 1.), section);
        patches.push((a, b, grid));
    }
    Ok(())
}

/// The coefficients in `t` of the arctangent's series, to the power `2 terms + 1`, at `τ (2t - 1)`:
/// half the angle from the middle of a rational quadratic arc whose ends are at `t` 0 and 1, to the
/// series' error.
fn arctangent(tau: f64, terms: usize) -> Vec<f64> {
    let x = vec![-tau, 2. * tau];
    let square = multiply(&x, &x);
    let mut power = x.clone();
    let mut sum = x;
    for k in 1..=terms {
        power = multiply(&power, &square);
        let sign = if k % 2 == 0 { 1. } else { -1. };
        let share = sign / (2 * k + 1) as f64;
        sum.resize(power.len(), 0.);
        sum.iter_mut()
            .zip(&power)
            .for_each(|(s, p)| *s += share * p);
    }
    sum
}

/// The product of two polynomials given by their coefficients, constant first.
fn multiply(a: &[f64], b: &[f64]) -> Vec<f64> {
    let mut c = vec![0.; a.len() + b.len() - 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            c[i + j] += x * y;
        }
    }
    c
}

/// The coefficients in `t` of `radius` at the length whose coefficients in `t` are `length`.
fn composed(radius: &Radius, length: &[f64]) -> Vec<f64> {
    let mut shifted = length.to_vec();
    shifted[0] -= radius.start;
    let mut coefficients = radius.coefficients.iter().rev();
    let first = vec![coefficients.next().copied().unwrap_or(0.)];
    coefficients.fold(first, |sum, c| {
        let mut next = multiply(&sum, &shifted);
        next[0] += c;
        next
    })
}

/// The Bernstein coefficients of the product of two polynomials given by theirs.
fn product<T: Copy + Add<Output = T> + Mul<f64, Output = T>>(a: &[f64], b: &[T]) -> Vec<T> {
    let (m, n) = (a.len() - 1, b.len() - 1);
    (0..=m + n)
        .map(|k| {
            let low = k.saturating_sub(n);
            let high = k.min(m);
            let term = |i: usize| b[k - i] * (a[i] * binomial(m, i) * binomial(n, k - i));
            (low + 1..=high).fold(term(low), |sum, i| sum + term(i)) * (1. / binomial(m + n, k))
        })
        .collect()
}

/// The Bernstein coefficients `b` raised to `degree`, which is at least theirs.
fn elevate<T: Copy + Add<Output = T> + Mul<f64, Output = T>>(b: &[T], degree: usize) -> Vec<T> {
    let mut b = b.to_vec();
    while b.len() <= degree {
        let n = b.len() as f64;
        let mut raised = Vec::with_capacity(b.len() + 1);
        raised.push(b[0]);
        for i in 1..b.len() {
            let share = i as f64 / n;
            raised.push(b[i - 1] * share + b[i] * (1. - share));
        }
        raised.push(b[b.len() - 1]);
        b = raised;
    }
    b
}

fn binomial(n: usize, k: usize) -> f64 {
    (0..k.min(n - k)).fold(1., |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

/// The patches as one surface, its `u` the length along the path and its `v` running from the first
/// face at 0 to the second at 1, and its sides there as curves along the path.
fn joined(patches: &[Patch], section: &Section) -> Result<Swept, OpError> {
    let degree = patches
        .iter()
        .map(|(_, _, grid)| grid.len() - 1)
        .max()
        .ok_or(OpError::Invalid("a varying blend of no pieces"))?;
    let across = section.points.len();
    let mut net: Vec<Homogeneous<Vector3>> = Vec::new();
    let mut knots = vec![patches[0].0; degree + 1];
    for (k, (_, to, grid)) in patches.iter().enumerate() {
        // Each column along the path raised to the surface's degree.
        let columns = (0..across)
            .map(|j| elevate(&grid.iter().map(|row| row[j]).collect::<Vec<_>>(), degree))
            .collect::<Vec<_>>();
        for i in 0..=degree {
            let row = columns.iter().map(|c| c[i]);
            if i == 0 && k > 0 {
                // The row both patches share: the average of the two, equal to rounding.
                let start = net.len() - across;
                for (before, h) in net[start..].iter_mut().zip(row) {
                    *before = (*before + h) * 0.5;
                }
                continue;
            }
            net.extend(row);
        }
        let count = if k + 1 == patches.len() {
            degree + 1
        } else {
            degree
        };
        knots.extend(std::iter::repeat_n(*to, count));
    }
    let nurbs = |e: golf_core::geometry::GeometryError| OpError::from(SurfacingError::from(e));
    let u = KnotVector::new(knots, degree, false).map_err(nurbs)?;
    let v = KnotVector::new(
        [vec![0.; across], vec![1.; across]].concat(),
        across - 1,
        false,
    )
    .map_err(nurbs)?;
    let contact = |j: usize| -> Result<Run, OpError> {
        let points = net.iter().skip(j).step_by(across).copied().collect();
        let curve = golf_core::nurbs::Spline::from_homogeneous(u.clone(), points).map_err(nurbs)?;
        run(
            Curve::Nurbs(golf_core::geometry::NurbsCurve::new(curve)?),
            Isometry::<3>::identity(),
        )
    };
    let contacts = [contact(0)?, contact(across - 1)?];
    let surface =
        golf_core::nurbs::SplineSurface::from_homogeneous(u.clone(), v, net).map_err(nurbs)?;
    Ok(Swept {
        surface: Placed::new(
            Surface::Nurbs(golf_core::geometry::NurbsSurface::new(surface)),
            golf_spaces::Rigid::new(Isometry::<3>::identity())?,
        ),
        contacts,
    })
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Umm;

    use super::*;
    use crate::fillet::Kind;

    /// A plane z = 5 beside a cylinder of radius 10 about z, their edge the circle where they meet,
    /// and the fillet of size one across it.
    fn rim() -> (Across, Section) {
        let across = Across {
            point: Vector2::new(10., 0.),
            into: [Vector2::new(-1., 0.), Vector2::new(0., -1.)],
            normals: [Vector2::new(0., 1.), Vector2::new(1., 0.)],
        };
        let unit = across
            .blend(Kind::Round(1.))
            .expect("a fillet of radius one fits");
        let section = Section::new(&across, &unit).expect("a quarter circle");
        (across, section)
    }

    #[test]
    fn a_law_along_an_arc_is_followed_within_a_share_of_the_tolerance_and_touches_both_faces() {
        let (_, section) = rim();
        let radius = 10.;
        let path = Path::Arc {
            centre: Point3::new(0., 0., 5.),
            axis: Vector3::Z,
            radial: Vector3::X,
            turn: Vector3::Y,
            radius,
        };
        // From 1 to 2 over half a turn, in length.
        let length = core::f64::consts::PI * radius;
        let law = Radius {
            start: 0.,
            coefficients: vec![1., 1. / length],
        };
        let swept = sweep(&path, &[(0., length, law.clone())], &section).expect("the face builds");
        let need = rounding::stop(BASE_TOLERANCE, 15.) + rounding::of(15.);
        for (k, contact) in swept.contacts.iter().enumerate() {
            for i in 0..=64 {
                let u = contact.from + (contact.to - contact.from) * f64::from(i) / 64.;
                let p = contact.curve.point(Umm(u));
                let reach = Vector2::new(p.x, p.y).length();
                let angle = real::atan2(p.y, p.x).rem_euclid(core::f64::consts::TAU);
                let expected = law.at(angle * radius);
                // On the plane the contact is the size in from the edge, on the cylinder below it.
                let (on_face, off_edge) = match k {
                    0 => (p.z - 5., radius - reach),
                    _ => (reach - radius, 5. - p.z),
                };
                assert!(
                    on_face.abs() <= rounding::of(15.) * 16.,
                    "{p:?} is off its face"
                );
                assert!(
                    (off_edge - expected).abs() <= need,
                    "at {angle} the size is {off_edge}, not {expected}"
                );
            }
        }
    }

    #[test]
    fn a_law_along_a_line_is_exact() {
        let (across, _) = rim();
        let line = Across {
            point: Vector2::ZERO,
            ..across
        };
        let unit = line
            .blend(Kind::Round(1.))
            .expect("a fillet of radius one fits");
        let section = Section::new(&line, &unit).expect("a quarter circle");
        let path = Path::Line {
            start: Point3::ZERO,
            along: Vector3::Y,
            across: Vector3::X,
            up: Vector3::Z,
        };
        let law = Radius {
            start: 0.,
            coefficients: vec![1., 0.5, -0.05],
        };
        let swept = sweep(&path, &[(0., 10., law.clone())], &section).expect("the face builds");
        let contact = &swept.contacts[0];
        for i in 0..=16 {
            let u = contact.from + (contact.to - contact.from) * f64::from(i) / 16.;
            let p = contact.curve.point(Umm(u));
            let bound = rounding::over(16, 10.);
            assert!(p.z.abs() <= bound, "{p:?} is off the plane");
            assert!(
                (-p.x - law.at(p.y)).abs() <= bound,
                "at {} the size is {}",
                p.y,
                -p.x
            );
        }
    }
}
