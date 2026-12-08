/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Extremes of the distance between two surfaces, or a curve and a surface: local solves from
//! guesses for points of two surfaces where the distance between them, or along a direction, is
//! stationary, or for points where surfaces meet; and the greatest distance from a curve to a
//! surface.

use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::geometry::Curve;
use crate::geometry::Objective;
use crate::geometry::Placed;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::meet::Foot;
use crate::geometry::meet::farthest_by;
use crate::geometry::meet::placed;

/// What [`stationary_pair`] makes stationary between a point of each surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PairObjective {
    /// The distance: the line between the points is normal to both surfaces, or the points are
    /// the same.
    Distance,
    /// The distance along the unit direction: the line between the points is along it and the
    /// surfaces' normals are parallel there.
    Along(Vector3),
}

/// Newton steps a local solve takes.
const STEPS: usize = 60;
/// How far past its domain, as a share of the domains' size, a parameter may step.
const MARGIN: f64 = 0.25;
/// The step of the differences that stand in for derivatives, as a share of the domains' size.
const DIFFERENCE: f64 = 1e-7;
/// The share of the size of the normal equations added to their diagonal: the damping of the
/// steps, not a rounding bound.
const DAMPING: f64 = 1e-12;

/// The parameters of a point of `a` over `domains[0]` and of `b` over `domains[1]` where
/// `objective` is stationary, found by Newton steps from `guesses`; `None` where they do not
/// settle on a solution inside the domains.
pub fn stationary_pair(
    a: &Placed<Surface>,
    b: &Placed<Surface>,
    objective: PairObjective,
    domains: [[UVmm; 2]; 2],
    guesses: [UVmm; 2],
) -> Option<[UVmm; 2]> {
    let [lo, hi] = [0, 1].map(|end| {
        let [p, q] = [domains[0][end], domains[1][end]];
        [p.u(), p.v(), q.u(), q.v()]
    });
    let size = (0..4).map(|k| hi[k] - lo[k]).fold(0., f64::max);
    if !(size.is_finite() && size > 0. && (0..4).all(|k| lo[k] <= hi[k])) {
        return None;
    }
    // The points are found to the rounding of the parameters.
    let parameters = (0..4)
        .map(|k| lo[k].abs().max(hi[k].abs()))
        .fold(0., f64::max);
    let stop = rounding::stop(rounding::of(parameters), parameters);
    let onto = rounding::solved(parameters, stop);
    let (across, unknowns, direction) = match objective {
        PairObjective::Distance => (None, 4, 0.),
        PairObjective::Along(d) => (Some(d.any_orthonormal_pair()), 6, d.length()),
    };
    let equations = |x: &[f64]| -> (Vec<f64>, f64) {
        let (p, [pu, pv]) = a.point_and_derivatives(UVmm::new(x[0], x[1]));
        let (q, [qu, qv]) = b.point_and_derivatives(UVmm::new(x[2], x[3]));
        let r = p - q;
        let tangents = [pu, pv, qu, qv]
            .iter()
            .map(|t| t.length())
            .fold(0., f64::max);
        // The size of the terms of the equations: dot products of the difference of the points,
        // whose coordinates have the rounding of the points, and of `w`, with the derivatives.
        let points = rounding::size_of([p, q]);
        match (objective, across) {
            (PairObjective::Along(d), Some((e1, e2))) => {
                let w = d - e1 * x[4] - e2 * x[5];
                let scale = points.max(w.length()) * tangents;
                (
                    vec![
                        r.dot(e1),
                        r.dot(e2),
                        pu.dot(w),
                        pv.dot(w),
                        qu.dot(w),
                        qv.dot(w),
                    ],
                    scale,
                )
            }
            _ => (
                vec![r.dot(pu), r.dot(pv), -r.dot(qu), -r.dot(qv)],
                points * tangents,
            ),
        }
    };
    let mut x = [
        guesses[0].u(),
        guesses[0].v(),
        guesses[1].u(),
        guesses[1].v(),
    ]
    .into_iter()
    .chain([0.; 2])
    .take(unknowns)
    .collect::<Vec<_>>();
    let clamp = |x: &mut [f64], margin: f64| {
        (0..4).for_each(|k| x[k] = x[k].clamp(lo[k] - margin, hi[k] + margin));
    };
    clamp(&mut x, 0.);
    // A solution at `x`, taken onto the domains, where it is inside them to the stop.
    let onto_domains = |x: &mut [f64]| {
        let inside = (0..4).all(|k| x[k] >= lo[k] - onto && x[k] <= hi[k] + onto);
        clamp(x, 0.);
        inside.then(|| [UVmm::new(x[0], x[1]), UVmm::new(x[2], x[3])])
    };
    let h = DIFFERENCE * size;
    for _ in 0..STEPS {
        let (f, scale) = equations(&x);
        // A dot product of three coordinates, each with the rounding of its size.
        if f.iter().all(|v| v.abs() <= rounding::over(6, scale)) {
            return onto_domains(&mut x);
        }
        let jacobian = (0..unknowns)
            .map(|k| {
                let [mut up, mut down] = [x.clone(), x.clone()];
                up[k] += h;
                down[k] -= h;
                let (fu, _) = equations(&up);
                let (fd, _) = equations(&down);
                fu.iter()
                    .zip(&fd)
                    .map(|(a, b)| (a - b) / (2. * h))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        // Damped least squares, which also steps where the solutions are not isolated, as where
        // the points meet along a curve.
        let normal = jacobian
            .iter()
            .map(|a| jacobian.iter().map(|b| dot(a, b)).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        let damping = DAMPING * (0..unknowns).map(|k| normal[k][k]).sum::<f64>();
        let damped = normal
            .iter()
            .enumerate()
            .map(|(k, column)| {
                let mut column = column.clone();
                column[k] += damping;
                column
            })
            .collect::<Vec<_>>();
        let gradient = jacobian.iter().map(|c| dot(c, &f)).collect::<Vec<_>>();
        let step = solve_linear(&damped, &gradient)?;
        let before = x.clone();
        x.iter_mut().zip(&step).for_each(|(x, s)| *x -= s);
        clamp(&mut x, MARGIN * size);
        let moved = x
            .iter()
            .zip(&before)
            .map(|(a, b)| (a - b).abs())
            .collect::<Vec<_>>();
        if !moved.iter().all(|m| m.is_finite()) {
            return None;
        }
        // The parameters settle to their stop, and the multiples of the directions across `d`
        // to the stop for values of `d`'s length.
        let settled = moved.iter().enumerate().all(|(k, &m)| match k < 4 {
            true => m <= stop,
            false => {
                let size = direction.max(x[k].abs()).max(before[k].abs());
                m <= rounding::stop(rounding::of(size), size)
            }
        });
        if settled {
            let (f, scale) = equations(&x);
            // Where the last step was within `moved` of a solution, each equation is within
            // its rounding and the most it changes over that step.
            let reach = jacobian
                .iter()
                .zip(&moved)
                .map(|(column, m)| column.iter().map(|v| v.abs()).fold(0., f64::max) * m)
                .sum::<f64>();
            let solved = rounding::over(6, scale) + reach;
            return match f.iter().all(|v| v.abs() <= solved) {
                true => onto_domains(&mut x),
                false => None,
            };
        }
    }
    None
}

/// The parameters of the point where `a` over `domains[0]` and `b` over `domains[1]` meet on the
/// plane through `origin` normal to `normal`, found by Newton steps from `guesses`; `None` where
/// they do not settle on such a point inside the domains, or `normal` is zero.
pub fn meeting_on_plane(
    a: &Placed<Surface>,
    b: &Placed<Surface>,
    origin: Point3,
    normal: Vector3,
    domains: [[UVmm; 2]; 2],
    guesses: [UVmm; 2],
) -> Option<[UVmm; 2]> {
    let normal = normal.try_normalize_over(rounding::of(normal.abs().max_element()))?;
    let found = meeting(&domains, &guesses, |x| {
        let (p, [pu, pv]) = a.point_and_derivatives(UVmm::new(x[0], x[1]));
        let (q, [qu, qv]) = b.point_and_derivatives(UVmm::new(x[2], x[3]));
        let r = p - q;
        let f = vec![r.x, r.y, r.z, (p - origin).dot(normal)];
        let column = |t: Vector3, on_plane: bool| {
            vec![t.x, t.y, t.z, if on_plane { t.dot(normal) } else { 0. }]
        };
        let columns = vec![
            column(pu, true),
            column(pv, true),
            column(-qu, false),
            column(-qv, false),
        ];
        (f, columns, rounding::size_of([p, q, origin]))
    })?;
    Some([found[0], found[1]])
}

/// The parameters of the point where `surfaces` over `domains` meet, found by Newton steps from
/// `guesses`; `None` where they do not settle on such a point inside the domains.
pub fn meeting_of_three(
    surfaces: [&Placed<Surface>; 3],
    domains: [[UVmm; 2]; 3],
    guesses: [UVmm; 3],
) -> Option<[UVmm; 3]> {
    let found = meeting(&domains, &guesses, |x| {
        let [(p, [pu, pv]), (q, [qu, qv]), (s, [su, sv])] =
            [0, 1, 2].map(|k| surfaces[k].point_and_derivatives(UVmm::new(x[2 * k], x[2 * k + 1])));
        let [r, t] = [p - q, p - s];
        let f = vec![r.x, r.y, r.z, t.x, t.y, t.z];
        let column = |first: Vector3, second: Vector3| {
            vec![first.x, first.y, first.z, second.x, second.y, second.z]
        };
        let zero = Vector3::ZERO;
        let columns = vec![
            column(pu, pu),
            column(pv, pv),
            column(-qu, zero),
            column(-qv, zero),
            column(zero, -su),
            column(zero, -sv),
        ];
        (f, columns, rounding::size_of([p, q, s]))
    })?;
    Some([found[0], found[1], found[2]])
}

/// Damped Newton steps on square `equations` of a pair of parameters for each of `domains`, from
/// `guesses`, to where each equation is zero to its rounding. `equations` gives the values, the
/// columns of their derivatives and the size of the points they are differences of.
fn meeting(
    domains: &[[UVmm; 2]],
    guesses: &[UVmm],
    equations: impl Fn(&[f64]) -> (Vec<f64>, Vec<Vec<f64>>, f64),
) -> Option<Vec<UVmm>> {
    let [lo, hi] = [0, 1].map(|end| {
        domains
            .iter()
            .flat_map(|d| [d[end].u(), d[end].v()])
            .collect::<Vec<_>>()
    });
    let unknowns = lo.len();
    let size = (0..unknowns).map(|k| hi[k] - lo[k]).fold(0., f64::max);
    if !(size.is_finite() && size > 0. && (0..unknowns).all(|k| lo[k] <= hi[k])) {
        return None;
    }
    // The points are found to the rounding of the parameters.
    let parameters = (0..unknowns)
        .map(|k| rounding::range_size(lo[k], hi[k]))
        .fold(0., f64::max);
    let stop = rounding::stop(rounding::of(parameters), parameters);
    // Steps are cut back onto the domains, so that where the solutions are not isolated the
    // steps move along them inside the domains, and a solution outside them is not settled on.
    let clamp = |x: &mut [f64]| (0..unknowns).for_each(|k| x[k] = x[k].clamp(lo[k], hi[k]));
    let found = |x: &[f64]| Some(x.chunks(2).map(|p| UVmm::new(p[0], p[1])).collect());
    let mut x = guesses
        .iter()
        .flat_map(|g| [g.u(), g.v()])
        .collect::<Vec<_>>();
    clamp(&mut x);
    for _ in 0..STEPS {
        let (f, jacobian, points) = equations(&x);
        // A coordinate of a point, or a dot product of three, each with the rounding of the
        // points.
        let bound = rounding::over(6, points);
        if f.iter().all(|v| v.abs() <= bound) {
            return found(&x);
        }
        let normal = jacobian
            .iter()
            .map(|a| jacobian.iter().map(|b| dot(a, b)).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        let damping = DAMPING * (0..unknowns).map(|k| normal[k][k]).sum::<f64>();
        let damped = normal
            .iter()
            .enumerate()
            .map(|(k, column)| {
                let mut column = column.clone();
                column[k] += damping;
                column
            })
            .collect::<Vec<_>>();
        let gradient = jacobian.iter().map(|c| dot(c, &f)).collect::<Vec<_>>();
        let step = solve_linear(&damped, &gradient)?;
        let before = x.clone();
        x.iter_mut().zip(&step).for_each(|(x, s)| *x -= s);
        clamp(&mut x);
        let moved = x
            .iter()
            .zip(&before)
            .map(|(a, b)| (a - b).abs())
            .collect::<Vec<_>>();
        if !moved.iter().all(|m| m.is_finite()) {
            return None;
        }
        if moved.iter().all(|&m| m <= stop) {
            let (f, _, points) = equations(&x);
            // Where the last step was within `moved` of a solution, each equation is within its
            // rounding and the most it changes over that step.
            let solved = f.iter().enumerate().all(|(i, v)| {
                let reach = jacobian
                    .iter()
                    .zip(&moved)
                    .map(|(column, m)| column[i].abs() * m)
                    .sum::<f64>();
                v.abs() <= rounding::over(6, points) + reach
            });
            return match solved {
                true => found(&x),
                false => None,
            };
        }
    }
    None
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The solution `s` of `m s = f`, where `m` is given by columns; `None` where `m` is singular.
fn solve_linear(columns: &[Vec<f64>], f: &[f64]) -> Option<Vec<f64>> {
    let n = f.len();
    let mut rows = (0..n)
        .map(|i| {
            (0..n)
                .map(|j| columns[j][i])
                .chain([f[i]])
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    for col in 0..n {
        let pivot = (col..n).max_by(|&a, &b| rows[a][col].abs().total_cmp(&rows[b][col].abs()))?;
        // A zero pivot gives a solution that is not finite, refused below.
        if rows[pivot][col].is_nan() {
            return None;
        }
        rows.swap(col, pivot);
        let (above, below) = rows.split_at_mut(col + 1);
        let top = &above[col];
        for row in below {
            let factor = row[col] / top[col];
            row.iter_mut()
                .zip(top)
                .skip(col)
                .for_each(|(x, t)| *x -= factor * t);
        }
    }
    let mut s = vec![0.; n];
    for i in (0..n).rev() {
        let known = (i + 1..n).map(|j| rows[i][j] * s[j]).sum::<f64>();
        s[i] = (rows[i][n] - known) / rows[i][i];
    }
    s.iter().all(|v| v.is_finite()).then_some(s)
}

/// The greatest distance from a point of a curve to a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Greatest {
    /// The curve's parameter.
    pub at: Umm,
    /// The parameters of the surface's nearest point to the curve's point.
    pub foot: UVmm,
    /// The distance from the curve's point to the surface's point, in millimetres.
    pub distance: f64,
    /// Whether a search for a nearest point was crowded, as
    /// [`Searched::crowded`](crate::geometry::Searched::crowded) says: a nearer point may be
    /// missing, so the distance may be too great.
    pub crowded: bool,
}

/// The point of `curve` over `range` farthest from its nearest point of `surface` over `domain`,
/// with that nearest point: within `tolerance` below the greatest of those distances, unless more
/// than 4096 halvings of the curve's leaves could hold a farther point. The curve's breaks and the
/// ends of the range are among the points tried. `None` where the range is not finite or no
/// nearest point is found for a point tried.
pub fn greatest_distance(
    curve: &Curve<Vector3>,
    range: (f64, f64),
    surface: &Surface,
    domain: [UVmm; 2],
    tolerance: f64,
) -> Option<Greatest> {
    if !(range.0.is_finite() && range.1.is_finite()) {
        return None;
    }
    let crowded = std::cell::Cell::new(false);
    let nearest = |p: Vector3| {
        let searched = surface.stationary(Objective::DistanceTo(p), domain);
        crowded.set(crowded.get() || searched.crowded);
        searched
            .found
            .into_iter()
            .min_by(|a, b| a.value.total_cmp(&b.value))
            .map(|s| Foot {
                at: s.at,
                point: surface.point(s.at),
                distance: s.value,
            })
            .ok_or(())
    };
    let found = farthest_by(
        &placed(curve, golf_spaces::Rigid::IDENTITY),
        range,
        nearest,
        tolerance,
    )
    .ok()?;
    Some(Greatest {
        at: Umm(found.at),
        foot: found.foot.at,
        distance: found.foot.distance,
        crowded: crowded.get(),
    })
}
