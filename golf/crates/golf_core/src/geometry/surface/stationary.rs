/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Every stationary point of a [`SurfaceObjective`] over a rectangle of a surface's parameters, and
//! the queries made from them: the farthest point from a point, the points whose normal passes
//! through a point, the points at a distance from a point and the point farthest along a direction.

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::cell::OnceCell;

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::rounding::Sign;

use super::Surface;
use crate::geometry::Objective;
use crate::geometry::Searched;
use crate::geometry::Stationary;
use crate::geometry::StationaryKind;
use crate::geometry::SurfaceObjective;
use crate::geometry::UVmm;
use crate::geometry::domain::GOLDEN_STEPS;
use crate::geometry::domain::golden_minimum;
use crate::nurbs::StationaryBoxes;
use crate::nurbs::StationaryEquations;

/// Newton steps a search takes from one start.
const STEPS: usize = 60;
/// How far past the rectangle, as a share of its size, Newton steps may go before they are
/// stopped.
const MARGIN: f64 = 0.25;
/// Samples along a side or an iso line of a surface that is not a NURBS.
const SAMPLES: usize = 256;
/// Starts each way across the rectangle of a surface with neither a NURBS form nor a turn or
/// extrusion to reduce the search to lines.
const GRID: usize = 16;
/// A change of sign across which the Newton step where it settles is above this share of the
/// interval searched is a jump, not a zero: a design value, not a rounding bound.
const JUMP: f64 = 1e-6;
/// The share of the square of the derivatives' size below which their cross product is taken as
/// zero, where the surface has no normal.
const COLLAPSED: f64 = 1e-9;
/// Samples along a side where the surface has no normal, for [`SurfaceObjective::NormalAlong`].
const COLLAPSED_SAMPLES: usize = 32;
/// The share of the square of a Hessian's size below which its determinant is taken as zero.
const FLAT: f64 = 1e-9;
/// The step, as a share of the rectangle's size, to the points a degenerate stationary point is
/// compared with to find its kind: a design value, not a rounding bound.
const NEARBY: f64 = 1e-4;
/// The step, as a share of the rectangle's size, of the differences that stand in for second
/// derivatives where a surface has none.
const DIFFERENCE: f64 = 1e-6;

/// A product above this bound retains its complete 106-bit significand above underflow.
const EXACT_PRODUCT_FLOOR: f64 = f64::MIN_POSITIVE / (f64::EPSILON * f64::EPSILON);

/// `relative` must be the result of translating `original` by `-point`.
fn translation_is_exact(
    original: &crate::nurbs::NurbsSurface,
    relative: &crate::nurbs::NurbsSurface,
    point: Point3,
) -> bool {
    original.homogeneous().len() == relative.homogeneous().len()
        && original
            .homogeneous()
            .iter()
            .zip(relative.homogeneous())
            .all(|(a, b)| {
                a.weight == b.weight
                    && (0..3).all(|k| {
                        let product = point[k] * a.weight;
                        if !product.is_finite() {
                            return false;
                        }
                        if point[k] != 0.
                            && a.weight != 1.
                            && (product.abs() < EXACT_PRODUCT_FLOOR
                                || point[k].mul_add(a.weight, -product) != 0.)
                        {
                            return false;
                        }
                        let value = a.weighted[k];
                        let difference = value - product;
                        if difference != b.weighted[k] || !(value.abs() + product.abs()).is_finite()
                        {
                            return false;
                        }
                        let virtual_term = difference - value;
                        let error =
                            (value - (difference - virtual_term)) + (-product - virtual_term);
                        error == 0.
                    })
            })
}

impl Surface {
    /// Every point of the parameters from `domain[0]` to `domain[1]` where `objective` is
    /// stationary, with its kind; the points along the rectangle's sides where it is stationary
    /// along the side, and the corners where it is least or greatest along the sides, as
    /// [`StationaryKind::Boundary`]; and for [`Objective::DistanceFrom`], the points where it is
    /// zero on the sides and on the line where a parameter that goes round starts, and where `u` is
    /// least or greatest along a curve of zeros inside, as [`StationaryKind::Root`]. A side across
    /// which the surface closes on itself over the whole rectangle is not a side. Each point is
    /// found to rounding. Where the objective is stationary along a curve or over an area, some of
    /// its points are given. For [`SurfaceObjective::NormalAlong`], where the surface has no normal
    /// the objective is that of [`Surface::limit_normal`] approached from the rectangle's middle,
    /// and along a side where it has none, the points where that is stationary along the side are
    /// found from samples. Empty for a rectangle that is not finite and wider than nothing both
    /// ways, or an objective that is not finite. On a NURBS, [`Searched::crowded`] says whether
    /// isolated points may be missing.
    pub fn stationary(
        &self,
        objective: impl Into<SurfaceObjective>,
        domain: [UVmm; 2],
    ) -> Searched<Vec<Stationary<UVmm>>> {
        let objective = objective.into();
        let [lo, hi] = domain.map(|uv| uv.0);
        let finite = match objective {
            SurfaceObjective::Point(Objective::DistanceTo(p) | Objective::Along(p))
            | SurfaceObjective::NormalAlong(p) => p.is_finite(),
            SurfaceObjective::Point(Objective::DistanceFrom(p, r)) => {
                p.is_finite() && r.is_finite()
            }
            SurfaceObjective::AngleAround { axis, from } => {
                let seen = from - axis * from.dot(axis);
                axis.is_finite()
                    && from.is_finite()
                    && seen.length() > rounding::over(3, from.length())
            }
            SurfaceObjective::Directed { along, across } => along.is_finite() && across.is_finite(),
        };
        if !(finite && lo.is_finite() && hi.is_finite() && lo.x < hi.x && lo.y < hi.y) {
            return Searched::default();
        }
        let search = Search::new(self, objective, lo, hi);
        let mut found = search.inside(System::Stationary);
        found.extend(search.sides(System::Stationary));
        if let SurfaceObjective::Directed { .. } = objective {
            found.extend(search.along_creases());
        } else {
            found.extend(search.corners());
            found.extend(search.creases(true));
        }
        if let SurfaceObjective::Point(Objective::DistanceFrom(..)) = objective {
            found.extend(search.inside(System::Root));
            found.extend(search.sides(System::Root));
        }
        Searched {
            found: search.merged(found),
            crowded: search.crowded(),
        }
    }

    /// [`Self::stationary`] for [`SurfaceObjective::NormalAlong`] with `direction`, without the
    /// points on the rectangle's sides and at its corners: the points inside, and those along
    /// creases inside.
    pub(in crate::geometry) fn normal_stationary_inside(
        &self,
        direction: Vector3,
        domain: [UVmm; 2],
    ) -> Vec<Stationary<UVmm>> {
        let [lo, hi] = domain.map(|uv| uv.0);
        if !(direction.is_finite()
            && lo.is_finite()
            && hi.is_finite()
            && lo.x < hi.x
            && lo.y < hi.y)
        {
            return Vec::new();
        }
        let search = Search::new(self, SurfaceObjective::NormalAlong(direction), lo, hi);
        let mut found = search.inside(System::Stationary);
        found.extend(search.creases(false));
        search.merged(found)
    }

    /// A certified global maximum has `crowded` false.
    /// Otherwise [`Self::stationary`] supplies both fields.
    pub fn farthest(&self, p: &Point3, domain: [UVmm; 2]) -> Searched<Option<Stationary<UVmm>>> {
        if let Surface::Nurbs(n) = self {
            let [lo, hi] = domain.map(|uv| uv.0);
            let (start, end) = n.nurbs().domain();
            if p.is_finite()
                && lo.is_finite()
                && hi.is_finite()
                && lo.x < hi.x
                && lo.y < hi.y
                && lo.cmpge(start).all()
                && hi.cmple(end).all()
            {
                let search = Search::new(self, Objective::DistanceTo(*p).into(), lo, hi);
                if let Some(found) = greatest(search.corners()) {
                    let point = self.point(found.at);
                    let rounding = rounding::over(4, search.frame().max(p.abs().max_element()));
                    // Positive weights put the surface in its control points' convex hull.
                    if n.nurbs().homogeneous().iter().all(|h| {
                        let control = h.point();
                        control == point || (control - p).length() + rounding <= found.value
                    }) {
                        return Searched {
                            found: Some(found),
                            crowded: false,
                        };
                    }
                }
            }
        }
        self.stationary(Objective::DistanceTo(*p), domain)
            .map(greatest)
    }

    /// Every point from `domain[0]` to `domain[1]`, not on a side, where the line to `p` is normal
    /// to the surface or `p` is on it: the stationary points of the distance from `p` inside the
    /// rectangle, as [`Self::stationary`] finds them.
    pub fn normal_points(&self, p: &Point3, domain: [UVmm; 2]) -> Searched<Vec<Stationary<UVmm>>> {
        self.stationary(Objective::DistanceTo(*p), domain)
            .map(|found| {
                found
                    .into_iter()
                    .filter(|s| s.kind != StationaryKind::Boundary)
                    .collect()
            })
    }

    /// Points from `domain[0]` to `domain[1]` at `distance` from `p`: at least one on each curve
    /// of them, where it meets a side or where its `u` is least or greatest, as
    /// [`Self::stationary`] finds them.
    pub fn at_distance(
        &self,
        p: &Point3,
        distance: f64,
        domain: [UVmm; 2],
    ) -> Searched<Vec<Stationary<UVmm>>> {
        self.stationary(Objective::DistanceFrom(*p, distance), domain)
            .map(|found| {
                found
                    .into_iter()
                    .filter(|s| s.kind == StationaryKind::Root)
                    .collect()
            })
    }

    /// The point from `domain[0]` to `domain[1]` farthest along the unit direction `direction`, as
    /// [`Self::stationary`] finds it; `None` where that finds no point.
    pub fn farthest_along(
        &self,
        direction: &Vector3,
        domain: [UVmm; 2],
    ) -> Searched<Option<Stationary<UVmm>>> {
        self.stationary(Objective::Along(*direction), domain)
            .map(greatest)
    }

    /// The point at `uv`, its first derivatives and its second derivatives `S_uu`, `S_uv` and
    /// `S_vv`; where the surface gives no second derivatives, from differences of the first
    /// `step` apart.
    pub(in crate::geometry) fn second_derivatives(
        &self,
        uv: Point2,
        step: f64,
    ) -> (Point3, [Vector3; 2], Second) {
        if let Some(d) = self.partial_derivatives::<3>(UVmm(uv)) {
            return (d[0][0], [d[1][0], d[0][1]], [d[2][0], d[1][1], d[0][2]]);
        }
        let (point, first) = self.point_and_derivatives(UVmm(uv));
        let along = |k: usize| {
            let mut offset = Point2::ZERO;
            offset[k] = step;
            let [a, b] = [uv + offset, uv - offset].map(|at| self.derivatives(UVmm(at)));
            [(a[0] - b[0]) / (2. * step), (a[1] - b[1]) / (2. * step)]
        };
        let [u, v] = [along(0), along(1)];
        (point, first, [u[0], (u[1] + v[0]) / 2., v[1]])
    }

    /// The unit normal along `S_u × S_v` at `uv`, and its derivatives along `u` and `v`, from the
    /// second derivatives [`Self::second_derivatives`] gives with `step`. `None` where the surface
    /// has no normal: where `|S_u × S_v|` is at most [`COLLAPSED`] of `(|S_u| + |S_v|)²`.
    pub(in crate::geometry) fn normal_turn(
        &self,
        uv: Point2,
        step: f64,
    ) -> Option<(Vector3, [Vector3; 2])> {
        let (_, [su, sv], [suu, suv, svv]) = self.second_derivatives(uv, step);
        let normal = su.cross(sv);
        let length = normal.length();
        if !has_normal(su, sv) {
            return None;
        }
        let n = normal / length;
        let turn = [suu.cross(sv) + su.cross(suv), suv.cross(sv) + su.cross(svv)]
            .map(|dn| (dn - n * n.dot(dn)) / length);
        Some((n, turn))
    }

    /// The unit normal along `S_u × S_v` at `uv`, or where the surface has none there, as
    /// [`Self::normal_turn`] decides, [`Self::limit_normal`] approached from `toward`.
    pub(in crate::geometry) fn normal_toward(
        &self,
        uv: Point2,
        toward: Vector2,
    ) -> Option<Vector3> {
        let [su, sv] = self.derivatives(UVmm(uv));
        match has_normal(su, sv) {
            true => Some(su.cross(sv).normalize()),
            false => self.limit_normal(UVmm(uv), toward),
        }
    }
}

/// The point of greatest value.
fn greatest(found: Vec<Stationary<UVmm>>) -> Option<Stationary<UVmm>> {
    found.into_iter().max_by(|a, b| a.value.total_cmp(&b.value))
}

/// Whether `su × sv` is longer than [`COLLAPSED`] of `(|su| + |sv|)²`.
fn has_normal(su: Vector3, sv: Vector3) -> bool {
    let length = su.cross(sv).length();
    length > COLLAPSED * (su.length() + sv.length()).powi(2) && length.is_finite()
}

/// Which equations a search solves: the objective's gradient, or, for
/// [`Objective::DistanceFrom`], the objective and its derivative along `v`.
#[derive(Clone, Copy, PartialEq)]
enum System {
    Stationary,
    Root,
}

/// How Newton steps from a start end.
enum Ended {
    /// At a point inside the rectangle, to rounding.
    Settled(Point2),
    /// Outside the rectangle.
    Left,
    /// Without settling: after [`STEPS`] steps, or at a singular step.
    Stalled,
}

/// How many times a wide box none of whose Newton starts settles inside it is split into
/// quarters, each giving a start at its middle: a design value.
const SPLITS: usize = 3;

/// The second derivatives `S_uu`, `S_uv` and `S_vv`.
type Second = [Vector3; 3];

struct Search<'s> {
    surface: &'s Surface,
    objective: SurfaceObjective,
    lo: Point2,
    hi: Point2,
    /// The period of each parameter where the rectangle covers a whole one.
    wraps: [Option<f64>; 2],
    size: f64,
    /// The step in the parameters below which Newton steps have settled: each point is found to
    /// the rounding of the parameters.
    stop: f64,
    /// How far outside the rectangle a point found by Newton steps may be and be taken onto it:
    /// the error of a parameter read from a solver that stopped at `stop`.
    solved: f64,
    /// For a NURBS, the boxes [`crate::nurbs::NurbsSurface::stationary_boxes`] gives for each
    /// [`System`], once asked for.
    boxes: [OnceCell<StationaryBoxes>; 2],
    /// The largest coordinate of the surface's points over the rectangle, from a NURBS's control
    /// points or another surface's hierarchy, once asked for; 0 for a mesh.
    frame: OnceCell<f64>,
    relative_nurbs:
        OnceCell<Result<Option<crate::nurbs::IndexedSurface>, crate::nurbs::NurbsError>>,
}

impl<'s> Search<'s> {
    fn new(surface: &'s Surface, objective: SurfaceObjective, lo: Point2, hi: Point2) -> Self {
        let periods = surface.periods();
        let wraps = std::array::from_fn(|k| {
            periods[k].filter(|&period| {
                hi[k] - lo[k] >= period - rounding::period_margin(lo[k], hi[k], period)
            })
        });
        let parameters = rounding::size_of([lo, hi]);
        let stop = rounding::stop(rounding::of(parameters), parameters);
        Self {
            surface,
            objective,
            lo,
            hi,
            wraps,
            size: (hi - lo).length(),
            stop,
            solved: rounding::solved(parameters, stop),
            boxes: Default::default(),
            frame: OnceCell::new(),
            relative_nurbs: OnceCell::new(),
        }
    }

    /// The largest coordinate of the surface's points over the rectangle, which bounds the
    /// rounding of its points as they are computed.
    fn frame(&self) -> f64 {
        *self.frame.get_or_init(|| match self.surface {
            Surface::Nurbs(n) => {
                rounding::size_of(n.nurbs().homogeneous().iter().map(|h| h.point()))
            }
            _ => self
                .surface
                .hierarchy(UVmm(self.lo), UVmm(self.hi))
                .map_or(0., |h| {
                    let aabb = h.aabb();
                    rounding::size_of([aabb.min, aabb.max])
                }),
        })
    }

    /// Whether the boxes found so far for any system were crowded.
    fn crowded(&self) -> bool {
        self.boxes
            .iter()
            .filter_map(OnceCell::get)
            .any(|b| b.crowded)
    }

    /// The boxes holding the solutions of `system`, on a NURBS.
    fn nurbs_boxes(&self, system: System) -> Option<&StationaryBoxes> {
        let Surface::Nurbs(n) = self.surface else {
            return None;
        };
        Some(self.boxes[system as usize].get_or_init(|| {
            let equations = self.nurbs_equations(system);
            let local = match equations {
                StationaryEquations::DistanceTo(_) => {
                    Some(StationaryEquations::DistanceTo(Point3::ZERO))
                }
                StationaryEquations::DistanceFrom(_, radius) => {
                    Some(StationaryEquations::DistanceFrom(Point3::ZERO, radius))
                }
                _ => None,
            };
            if let Some(equations) = local
                && let Some(relative) = self.relative_surface()
            {
                return relative.stationary_boxes(equations, self.lo, self.hi);
            }
            n.indexed().stationary_boxes(equations, self.lo, self.hi)
        }))
    }

    fn derivatives(&self, uv: Point2) -> (Point3, [Vector3; 2], Second) {
        self.surface.second_derivatives(uv, DIFFERENCE * self.size)
    }

    fn relative_surface(&self) -> Option<&crate::nurbs::IndexedSurface> {
        let SurfaceObjective::Point(
            Objective::DistanceTo(target) | Objective::DistanceFrom(target, _),
        ) = self.objective
        else {
            return None;
        };
        let Surface::Nurbs(nurbs) = self.surface else {
            return None;
        };
        // Translation can overflow homogeneous coordinates of a finite surface.
        let Ok(Some(relative)) = self.relative_nurbs.get_or_init(|| {
            let translated = nurbs.nurbs().translated(&-target)?;
            Ok(translation_is_exact(nurbs.nurbs(), &translated, target)
                .then(|| crate::nurbs::IndexedSurface::new(translated)))
        }) else {
            return None;
        };
        Some(relative)
    }

    fn relative_derivatives(&self, uv: Point2) -> Option<(Point3, [Vector3; 2], Second)> {
        let d = self.relative_surface()?.derivatives::<3>(uv);
        Some((d[0][0], [d[1][0], d[0][1]], [d[2][0], d[1][1], d[0][2]]))
    }

    fn value(&self, uv: Point2) -> f64 {
        let objective = match self.objective {
            SurfaceObjective::Point(objective) => objective,
            SurfaceObjective::AngleAround { axis, from } => {
                let at = self.surface.point(UVmm(uv));
                if self.on_axis(axis, at) {
                    return f64::NAN;
                }
                let x = (from - axis * from.dot(axis)).normalize();
                let y = axis.cross(x);
                return real::atan2(at.dot(y), at.dot(x));
            }
            SurfaceObjective::Directed { along, .. } => {
                return self.surface.point(UVmm(uv)).dot(along);
            }
            SurfaceObjective::NormalAlong(d) => {
                let middle = (self.lo + self.hi) / 2.;
                return self
                    .surface
                    .normal_toward(uv, middle - uv)
                    .map_or(f64::NAN, |n| n.dot(d));
            }
        };
        let at = self.surface.point(UVmm(uv));
        match objective {
            Objective::DistanceTo(p) => (at - p).length(),
            Objective::Along(d) => at.dot(d),
            Objective::DistanceFrom(p, r) => (at - p).length() - r,
        }
    }

    /// The derivatives of [`SurfaceObjective::NormalAlong`] along `u` and `v` at `uv`, their
    /// derivatives, rows by the first derivative, and the size of the terms each first derivative
    /// is made of; not finite where the surface has no normal.
    fn normal_equations(&self, d: Vector3, uv: Point2) -> ([f64; 2], [[f64; 2]; 2], [f64; 2]) {
        let Some(s) = self.surface.partial_derivatives::<4>(UVmm(uv)) else {
            return self.normal_equations_from_differences(d, uv);
        };
        let (su, sv) = (s[1][0], s[0][1]);
        if !has_normal(su, sv) {
            return ([f64::NAN; 2], [[f64::NAN; 2]; 2], [f64::NAN; 2]);
        }
        // With `N = S_u × S_v`, `L = |N|` and `n = N / L`, the derivative of `n·d` along `i` is
        // `n_i·d` with `n_i = (N_i - n (n·N_i)) / L`; along `j` after it, that is
        // `(N_ij·d - (n_j·d)(n·N_i) - (n·d)(n_j·N_i + n·N_ij) - (n_i·d)(n·N_j)) / L`.
        let normal = su.cross(sv);
        let length = normal.length();
        let n = normal / length;
        let first = [
            s[2][0].cross(sv) + su.cross(s[1][1]),
            s[1][1].cross(sv) + su.cross(s[0][2]),
        ];
        let second = [
            s[3][0].cross(sv) + 2. * s[2][0].cross(s[1][1]) + su.cross(s[2][1]),
            s[2][1].cross(sv) + s[2][0].cross(s[0][2]) + su.cross(s[1][2]),
            s[1][2].cross(sv) + 2. * s[1][1].cross(s[0][2]) + su.cross(s[0][3]),
        ];
        let turn = first.map(|f| (f - n * n.dot(f)) / length);
        let along = n.dot(d);
        let hessian = |i: usize, j: usize| {
            let nij = second[i + j];
            (nij.dot(d)
                - turn[j].dot(d) * n.dot(first[i])
                - along * (turn[j].dot(first[i]) + n.dot(nij))
                - turn[i].dot(d) * n.dot(first[j]))
                / length
        };
        let cross = hessian(0, 1);
        (
            [turn[0].dot(d), turn[1].dot(d)],
            [[hessian(0, 0), cross], [cross, hessian(1, 1)]],
            turn.map(|t| t.length()),
        )
    }

    /// [`Self::normal_equations`] for a surface that gives no third derivatives: the derivatives
    /// of the normal from its second derivatives or their differences, and their derivatives
    /// from differences of those.
    fn normal_equations_from_differences(
        &self,
        d: Vector3,
        uv: Point2,
    ) -> ([f64; 2], [[f64; 2]; 2], [f64; 2]) {
        let h = DIFFERENCE * self.size;
        let turn = |at: Point2| self.surface.normal_turn(at, h).map(|(_, turn)| turn);
        let gradient = |at: Point2| turn(at).map_or([f64::NAN; 2], |t| t.map(|t| t.dot(d)));
        let [du, dv] = [0, 1].map(|k| {
            let mut step = Point2::ZERO;
            step[k] = h;
            let [a, b] = [uv + step, uv - step].map(gradient);
            [(a[0] - b[0]) / (2. * h), (a[1] - b[1]) / (2. * h)]
        });
        let cross = (du[1] + dv[0]) / 2.;
        let sizes = turn(uv).map_or([f64::NAN; 2], |t| t.map(|t| t.length()));
        (gradient(uv), [[du[0], cross], [cross, dv[1]]], sizes)
    }

    /// The equations of `system` at `uv` and their Jacobian, rows by equation.
    fn equations(&self, system: System, uv: Point2) -> ([f64; 2], [[f64; 2]; 2]) {
        if let SurfaceObjective::NormalAlong(d) = self.objective {
            let (g, jacobian, _) = self.normal_equations(d, uv);
            return (g, jacobian);
        }
        let relative = self.relative_derivatives(uv);
        let (at, [su, sv], [suu, suv, svv]) = relative.unwrap_or_else(|| self.derivatives(uv));
        let objective = match self.objective {
            SurfaceObjective::Point(objective) => objective,
            // `(S × S_u)·n` and `(S × S_v)·n`, the angle's derivatives times the square of `S`
            // seen along `n`; their derivatives along `u` and `v` in turn.
            SurfaceObjective::AngleAround { axis: n, .. } => {
                let triple = |a: Vector3, b: Vector3| n.dot(a.cross(b));
                return (
                    [triple(at, su), triple(at, sv)],
                    [
                        [triple(at, suu), triple(sv, su) + triple(at, suv)],
                        [triple(su, sv) + triple(at, suv), triple(at, svv)],
                    ],
                );
            }
            // `across·S` and `(S_u × S_v)·m` for `m = along × across`: where `along·S` is
            // stationary over the points where `across·S` is zero.
            SurfaceObjective::Directed { along, across } => {
                let m = along.cross(across);
                let triple = |a: Vector3, b: Vector3| m.dot(a.cross(b));
                return (
                    [across.dot(at), triple(su, sv)],
                    [
                        [across.dot(su), across.dot(sv)],
                        [
                            triple(suu, sv) + triple(su, suv),
                            triple(suv, sv) + triple(su, svv),
                        ],
                    ],
                );
            }
            SurfaceObjective::NormalAlong(_) => unreachable!("its equations are returned above"),
        };
        match (objective, system) {
            (Objective::Along(d), _) => (
                [d.dot(su), d.dot(sv)],
                [[d.dot(suu), d.dot(suv)], [d.dot(suv), d.dot(svv)]],
            ),
            (Objective::DistanceFrom(p, r), System::Root) => {
                let to = match relative.is_some() {
                    true => at,
                    false => at - p,
                };
                (
                    [(to.length_squared() - r * r) / 2., to.dot(sv)],
                    [
                        [to.dot(su), to.dot(sv)],
                        [su.dot(sv) + to.dot(suv), sv.dot(sv) + to.dot(svv)],
                    ],
                )
            }
            (Objective::DistanceTo(p) | Objective::DistanceFrom(p, _), _) => {
                let to = match relative.is_some() {
                    true => at,
                    false => at - p,
                };
                let cross = su.dot(sv) + to.dot(suv);
                (
                    [to.dot(su), to.dot(sv)],
                    [
                        [su.dot(su) + to.dot(suu), cross],
                        [cross, sv.dot(sv) + to.dot(svv)],
                    ],
                )
            }
        }
    }

    /// The equation of `system` along parameter `axis` at `uv`, and its derivative along it. For
    /// [`SurfaceObjective::NormalAlong`] where the surface has no normal, from differences of the
    /// objective.
    fn along(&self, system: System, axis: usize, uv: Point2) -> (f64, f64) {
        let (g, slope, _) = self.along_sized(system, axis, uv);
        (g, slope)
    }

    /// [`Self::along`], and the size of the terms the equation is made of.
    fn along_sized(&self, system: System, axis: usize, uv: Point2) -> (f64, f64, f64) {
        let objective = match self.objective {
            SurfaceObjective::Point(objective) => objective,
            SurfaceObjective::NormalAlong(d) => {
                let (g, jacobian, sizes) = self.normal_equations(d, uv);
                if g[axis].is_finite() {
                    return (g[axis], jacobian[axis][axis], sizes[axis]);
                }
                let h = DIFFERENCE * self.size;
                let mut step = Point2::ZERO;
                step[axis] = h;
                let [a, m, b] = [uv - step, uv, uv + step].map(|at| self.value(at));
                // The values are at most 1.
                return ((b - a) / (2. * h), (b - 2. * m + a) / (h * h), 1. / h);
            }
            SurfaceObjective::AngleAround { axis: n, .. } => {
                let (at, first, [suu, _, svv]) = self.derivatives(uv);
                let (s, ss) = (first[axis], [suu, svv][axis]);
                return (
                    n.dot(at.cross(s)),
                    n.dot(at.cross(ss)),
                    self.frame().max(at.length()) * s.length(),
                );
            }
            SurfaceObjective::Directed { across, .. } => {
                let (at, first, _) = self.derivatives(uv);
                return (
                    across.dot(at),
                    across.dot(first[axis]),
                    self.frame().max(at.length()),
                );
            }
        };
        let relative = self.relative_derivatives(uv);
        let (at, first, [suu, _, svv]) = relative.unwrap_or_else(|| self.derivatives(uv));
        let (s, ss) = (first[axis], [suu, svv][axis]);
        match (objective, system) {
            (Objective::Along(d), _) => (d.dot(s), d.dot(ss), s.length()),
            (Objective::DistanceFrom(p, r), System::Root) => {
                let to = match relative.is_some() {
                    true => at,
                    false => at - p,
                };
                (
                    (to.length_squared() - r * r) / 2.,
                    to.dot(s),
                    to.length_squared().max(r * r),
                )
            }
            (Objective::DistanceTo(p) | Objective::DistanceFrom(p, _), _) => {
                let to = match relative.is_some() {
                    true => at,
                    false => at - p,
                };
                (to.dot(s), s.dot(s) + to.dot(ss), to.length() * s.length())
            }
        }
    }

    /// How far apart `a` and `b` are in the parameters, the shorter way round a parameter that
    /// wraps.
    fn parameters_apart(&self, a: Point2, b: Point2) -> f64 {
        let apart = |k: usize| {
            let d = (a[k] - b[k]).abs();
            self.wraps[k].map_or(d, |period| (d % period).min(period - d % period))
        };
        real::hypot(apart(0), apart(1))
    }

    /// `uv` with each parameter that wraps taken into the rectangle.
    fn wrapped(&self, mut uv: Point2) -> Point2 {
        for k in 0..2 {
            if let Some(period) = self.wraps[k] {
                uv[k] = self.lo[k] + (uv[k] - self.lo[k]).rem_euclid(period);
            }
        }
        uv
    }

    /// `uv` taken onto the rectangle where it is within rounding of it; `None` where it is further
    /// out.
    fn onto(&self, uv: Point2) -> Option<Point2> {
        let uv = self.wrapped(uv);
        let slack = self.solved;
        let inside = (0..2).all(|k| uv[k] >= self.lo[k] - slack && uv[k] <= self.hi[k] + slack);
        inside.then(|| uv.clamp(self.lo, self.hi))
    }

    /// Where Newton steps on the equations of `system` from `start` settle inside the rectangle.
    fn newton(&self, system: System, start: Point2) -> Option<Point2> {
        let reach = Point2::splat(MARGIN * self.size);
        match self.newton_ends(system, start, (self.lo - reach, self.hi + reach)) {
            Ended::Settled(uv) => Some(uv),
            Ended::Left | Ended::Stalled => None,
        }
    }

    /// How Newton steps on the equations of `system` from `start` end, leaving where a step is
    /// outside `bounds`.
    fn newton_ends(&self, system: System, start: Point2, bounds: (Point2, Point2)) -> Ended {
        let mut uv = start;
        let reach = MARGIN * self.size;
        let settled = |uv: Point2| self.onto(uv).map_or(Ended::Left, Ended::Settled);
        for _ in 0..STEPS {
            let (g, [[a, b], [c, d]]) = self.equations(system, uv);
            if g == [0., 0.] {
                return settled(uv);
            }
            let det = a * d - b * c;
            let step = Point2::new((-d * g[0] + b * g[1]) / det, (c * g[0] - a * g[1]) / det);
            if !step.is_finite() {
                return Ended::Stalled;
            }
            let step = match step.length() > reach {
                true => step * (reach / step.length()),
                false => step,
            };
            uv = self.wrapped(uv + step);
            let outside = (0..2).any(|k| uv[k] < bounds.0[k] || uv[k] > bounds.1[k]);
            if outside {
                return Ended::Left;
            }
            if step.length() <= self.stop {
                return settled(uv);
            }
        }
        Ended::Stalled
    }

    /// The points inside the rectangle where the equations of `system` hold.
    fn inside(&self, system: System) -> Vec<Stationary<UVmm>> {
        let lines = match system {
            System::Stationary => self.turned_lines(),
            System::Root => None,
        };
        if let Some(lines) = lines {
            return lines
                .into_iter()
                .flat_map(|(axis, at)| {
                    let mut from = self.lo;
                    from[1 - axis] = at;
                    self.along_line(system, axis, from)
                        .into_iter()
                        .map(move |t| {
                            let mut uv = from;
                            uv[axis] = t;
                            uv
                        })
                })
                .map(|uv| self.found(system, uv, self.collapsed(uv)))
                .collect();
        }
        let points = match self.nurbs_boxes(system) {
            Some(boxes) => self
                .box_solutions(system, boxes)
                .into_iter()
                .chain(joined(&boxes.held).into_iter().map(|(a, b)| {
                    let middle = (a + b) / 2.;
                    self.newton_within(system, middle, (a, b)).unwrap_or(middle)
                }))
                .collect::<Vec<_>>(),
            None => {
                let width = (self.hi - self.lo) / GRID as f64;
                (0..GRID * GRID)
                    .filter_map(|k| {
                        let centre = self.lo
                            + Point2::new((k / GRID) as f64 + 0.5, (k % GRID) as f64 + 0.5) * width;
                        self.newton(system, centre)
                    })
                    .collect()
            }
        };
        points
            .into_iter()
            .map(|uv| self.found(system, uv, self.collapsed(uv)))
            .collect()
    }

    /// The solutions of `system` from the parts of `boxes` that hold every isolated one inside
    /// unless they are crowded, each point once. Each point of [`StationaryBoxes::single`] is taken
    /// by Newton steps kept in its part, and kept where they do not settle there. Each unresolved
    /// part gives where Newton steps kept in it settle, or its middle. Each wide part gives where
    /// Newton steps from its middle and corners settle, leaving where they go further from it than
    /// its size; where none settles inside it, it is split into quarters, up to [`SPLITS`] times,
    /// each giving a start at its middle.
    fn box_solutions(&self, system: System, boxes: &StationaryBoxes) -> Vec<Point2> {
        let twin = 2. * self.solved;
        let mut points = Vec::new();
        let mut by_u = ByKey::default();
        let mut add = |uv: Point2| {
            let new = uv.is_finite()
                && self
                    .near_in_u(&by_u, uv.x, twin)
                    .all(|j| self.parameters_apart(points[j], uv) > twin);
            if new {
                by_u.insert(uv.x, points.len());
                points.push(uv);
            }
        };
        for &(at, part) in &boxes.single {
            add(self.newton_within(system, at, part).unwrap_or(at));
        }
        for &(a, b) in &boxes.unresolved {
            let middle = (a + b) / 2.;
            add(self.newton_within(system, middle, (a, b)).unwrap_or(middle));
        }
        let reach = Point2::splat(MARGIN * self.size);
        let mut wide = boxes
            .wide
            .iter()
            .map(|&(a, b)| (a, b, 0))
            .collect::<Vec<_>>();
        while let Some((a, b, depth)) = wide.pop() {
            let in_box = |uv: Point2| {
                (0..2).all(|k| uv[k] >= a[k] - self.solved && uv[k] <= b[k] + self.solved)
            };
            let bounds = (
                (a - (b - a)).max(self.lo - reach),
                (b + (b - a)).min(self.hi + reach),
            );
            let mut settled_inside = false;
            let corners = [a, b, Point2::new(a.x, b.y), Point2::new(b.x, a.y)];
            std::iter::once((a + b) / 2.)
                .chain(corners.into_iter().filter(|_| depth == 0))
                .filter_map(|start| match self.newton_ends(system, start, bounds) {
                    Ended::Settled(uv) => Some(uv),
                    Ended::Left | Ended::Stalled => None,
                })
                .for_each(|uv| {
                    settled_inside |= in_box(uv);
                    add(uv);
                });
            if !settled_inside && depth < SPLITS {
                let m = (a + b) / 2.;
                wide.extend([
                    (a, m, depth + 1),
                    (m, b, depth + 1),
                    (Point2::new(m.x, a.y), Point2::new(b.x, m.y), depth + 1),
                    (Point2::new(a.x, m.y), Point2::new(m.x, b.y), depth + 1),
                ]);
            }
        }
        points
    }

    /// Where Newton steps on the equations of `system` from `start`, each taken onto the box from
    /// `a` to `b`, settle; `None` where they stall or a step is held at the box's side.
    fn newton_within(
        &self,
        system: System,
        start: Point2,
        (a, b): (Point2, Point2),
    ) -> Option<Point2> {
        let mut uv = start;
        for _ in 0..STEPS {
            let (g, [[p, q], [r, s]]) = self.equations(system, uv);
            if g == [0., 0.] {
                return self.onto(uv);
            }
            let det = p * s - q * r;
            let step = Point2::new((-s * g[0] + q * g[1]) / det, (r * g[0] - p * g[1]) / det);
            if !step.is_finite() {
                return None;
            }
            if step.length() <= self.stop {
                return self.onto(uv + step);
            }
            let next = (uv + step).clamp(a, b);
            if next == uv {
                return None;
            }
            uv = next;
        }
        None
    }

    /// The indices in `by_u` of the points whose `u` is within `reach` of `u`, the shorter way
    /// round where `u` wraps, and maybe others.
    fn near_in_u<'a>(
        &self,
        by_u: &'a ByKey,
        u: f64,
        reach: f64,
    ) -> impl Iterator<Item = usize> + use<'a> {
        let period = self.wraps[0];
        by_u.near(u, reach).chain(
            period
                .into_iter()
                .flat_map(move |p| by_u.near(u - p, reach).chain(by_u.near(u + p, reach))),
        )
    }

    /// For a surface whose stationary points lie on known iso lines, those lines, each as the
    /// parameter along it and the value of the other: a turned surface's meridians in the plane
    /// through its axis and the point or direction, and an extrusion's row at the point's height.
    /// Where the objective is the same all round a turn, the middle meridian.
    fn turned_lines(&self) -> Option<Vec<(usize, f64)>> {
        let target = match self.objective {
            SurfaceObjective::Point(
                Objective::DistanceTo(p) | Objective::Along(p) | Objective::DistanceFrom(p, _),
            )
            | SurfaceObjective::NormalAlong(p) => p,
            SurfaceObjective::AngleAround { .. } | SurfaceObjective::Directed { .. } => {
                return None;
            }
        };
        match self.surface {
            Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Sphere(_)
            | Surface::Torus(_)
            | Surface::Revolution(_) => {
                let period = self.surface.periods()[0]?;
                let per_radian = period / TAU;
                let (lo, hi) = (self.lo.x, self.hi.x);
                let across = real::hypot(target.x, target.y);
                let at_axis = across <= rounding::of(target.length());
                if at_axis {
                    return Some(vec![(1, (lo + hi) / 2.)]);
                }
                let toward = real::atan2(target.y, target.x);
                let mut lines = Vec::new();
                for angle in [toward, toward + PI] {
                    let first = angle * per_radian;
                    let mut u = first + ((lo - first) / period).ceil() * period;
                    while u <= hi {
                        lines.push((1, u));
                        u += period;
                        if self.wraps[0].is_some() {
                            break;
                        }
                    }
                }
                Some(lines)
            }
            Surface::Extrusion(_) => match self.objective {
                // The normal is the same all along `v`.
                SurfaceObjective::NormalAlong(_) => Some(vec![(0, (self.lo.y + self.hi.y) / 2.)]),
                SurfaceObjective::Point(Objective::Along(d)) => {
                    match d.z.abs() <= rounding::of(d.length()) {
                        true => Some(vec![(0, (self.lo.y + self.hi.y) / 2.)]),
                        false => Some(Vec::new()),
                    }
                }
                _ => match (self.lo.y..=self.hi.y).contains(&target.z) {
                    true => Some(vec![(0, target.z)]),
                    false => Some(Vec::new()),
                },
            },
            Surface::Plane(_) => match self.objective {
                SurfaceObjective::Point(Objective::Along(_)) | SurfaceObjective::NormalAlong(_) => {
                    Some(Vec::new())
                }
                _ => {
                    let foot = Point2::new(target.x, target.y);
                    let inside = (0..2).all(|k| foot[k] >= self.lo[k] && foot[k] <= self.hi[k]);
                    Some(match inside {
                        true => vec![(0, foot.y)],
                        false => Vec::new(),
                    })
                }
            },
            _ => None,
        }
    }

    /// The parameters along the line through `from` along parameter `axis`, across the
    /// rectangle, where the equation of `system` along it holds, found from samples.
    fn along_line(&self, system: System, axis: usize, from: Point2) -> Vec<f64> {
        let (a, b) = (self.lo[axis], self.hi[axis]);
        let f = |t: f64| {
            let mut uv = from;
            uv[axis] = t;
            self.along(system, axis, uv)
        };
        let ts = (0..=SAMPLES)
            .map(|k| a + (b - a) * k as f64 / SAMPLES as f64)
            .collect::<Vec<_>>();
        let (values, signs): (Vec<f64>, Vec<Sign>) = ts
            .iter()
            .map(|&t| {
                let mut uv = from;
                uv[axis] = t;
                let (g, _, size) = self.along_sized(system, axis, uv);
                (g, rounding::sign(g, rounding::of(size)))
            })
            .unzip();
        let mut found = Vec::new();
        let mut k = 0;
        while k <= SAMPLES {
            // A run of samples where the equation is zero to rounding gives its middle.
            if signs[k] == Sign::Zero {
                let start = k;
                while k < SAMPLES && signs[k + 1] == Sign::Zero {
                    k += 1;
                }
                found.push((ts[start] + ts[k]) / 2.);
                k += 1;
                continue;
            }
            let change = k < SAMPLES
                && matches!(
                    (signs[k], signs[k + 1]),
                    (Sign::Positive, Sign::Negative) | (Sign::Negative, Sign::Positive)
                );
            if change {
                found.extend(solve(&f, ts[k], ts[k + 1], (a, b)));
            } else if k > 0
                && k < SAMPLES
                && signs[k] != Sign::Unknown
                && signs[k - 1] == signs[k]
                && signs[k + 1] == signs[k]
                && values[k].abs() < values[k - 1].abs()
                && values[k].abs() < values[k + 1].abs()
            {
                found.extend(solve(&f, ts[k - 1], ts[k + 1], (a, b)));
            }
            k += 1;
        }
        found
    }

    /// The equations of `system` that [`crate::nurbs::NurbsSurface::stationary_boxes`] bounds.
    fn nurbs_equations(&self, system: System) -> StationaryEquations {
        match (self.objective, system) {
            (SurfaceObjective::NormalAlong(d), _) => StationaryEquations::NormalAlong(d),
            (SurfaceObjective::AngleAround { axis, .. }, _) => {
                StationaryEquations::AngleAround(axis)
            }
            (SurfaceObjective::Directed { along, across }, _) => {
                StationaryEquations::Directed { along, across }
            }
            (SurfaceObjective::Point(Objective::Along(d)), _) => StationaryEquations::Along(d),
            (SurfaceObjective::Point(Objective::DistanceFrom(p, r)), System::Root) => {
                StationaryEquations::DistanceFrom(p, r)
            }
            (
                SurfaceObjective::Point(Objective::DistanceTo(p) | Objective::DistanceFrom(p, _)),
                _,
            ) => StationaryEquations::DistanceTo(p),
        }
    }

    /// The points on the rectangle's sides where the equation of `system` along the side holds.
    /// For [`System::Root`], the line at the low end of a parameter that wraps is searched too, so
    /// that a curve of zeros that goes all the way round has a point.
    fn sides(&self, system: System) -> Vec<Stationary<UVmm>> {
        let nurbs_sides = self.nurbs_boxes(system).map(|boxes| &boxes.sides);
        (0..4)
            .filter(|&side| {
                self.wraps[side / 2].is_none() || (system == System::Root && side % 2 == 0)
            })
            .flat_map(|side| {
                // Sides 0 and 1 are `u = lo` and `u = hi`, along `v`; 2 and 3 along `u`.
                let axis = 1 - side / 2;
                let mut from = self.lo;
                if side % 2 == 1 {
                    from[1 - axis] = self.hi[1 - axis];
                }
                let mut middle = from;
                middle[axis] = (self.lo[axis] + self.hi[axis]) / 2.;
                let collapsed = matches!(self.objective, SurfaceObjective::NormalAlong(_))
                    && self.without_normal(middle);
                if collapsed {
                    return self.collapsed_extremes(axis, from);
                }
                let ts = match &nurbs_sides {
                    Some(sides) => {
                        let f = |t: f64| {
                            let mut uv = from;
                            uv[axis] = t;
                            self.along(system, axis, uv)
                        };
                        let range = (self.lo[axis], self.hi[axis]);
                        sides[side]
                            .iter()
                            .filter_map(|&(a, b)| solve(&f, a, b, range))
                            .collect()
                    }
                    None => self.along_line(system, axis, from),
                };
                ts.into_iter()
                    .map(|t| {
                        let mut uv = from;
                        uv[axis] = t;
                        self.found(system, uv, true)
                    })
                    .collect()
            })
            .collect()
    }

    /// The ends of the side through `from` along parameter `axis`, where the surface has no
    /// normal, and the points between [`COLLAPSED_SAMPLES`] samples of it where the objective is
    /// least or greatest along it, found by golden-section search.
    fn collapsed_extremes(&self, axis: usize, from: Point2) -> Vec<Stationary<UVmm>> {
        let at = |t: f64| {
            let mut uv = from;
            uv[axis] = t;
            uv
        };
        let (a, b) = (self.lo[axis], self.hi[axis]);
        let ts = (0..=COLLAPSED_SAMPLES)
            .map(|k| a + (b - a) * k as f64 / COLLAPSED_SAMPLES as f64)
            .collect::<Vec<_>>();
        let values = ts.iter().map(|&t| self.value(at(t))).collect::<Vec<_>>();
        let turns = (1..COLLAPSED_SAMPLES).filter_map(|k| {
            let (before, here, after) = (values[k - 1], values[k], values[k + 1]);
            // The values are at most 1.
            let [rise, fall] =
                [here - before, after - here].map(|step| rounding::sign(step, rounding::of(1.)));
            let sign = match (
                rise == Sign::Positive && fall != Sign::Positive,
                rise == Sign::Negative && fall != Sign::Negative,
            ) {
                (true, _) => -1.,
                (_, true) => 1.,
                _ => return None,
            };
            Some(golden_minimum(ts[k - 1], ts[k + 1], GOLDEN_STEPS, |t| {
                sign * self.value(at(t))
            }))
        });
        [a, b]
            .into_iter()
            .chain(turns)
            .map(|t| Stationary {
                at: UVmm(at(t)),
                value: self.value(at(t)),
                kind: StationaryKind::Boundary,
            })
            .collect()
    }

    /// The corners where the objective is least or greatest along the two sides that meet there.
    fn corners(&self) -> Vec<Stationary<UVmm>> {
        if self.wraps.iter().any(Option::is_some) {
            return Vec::new();
        }
        (0..4)
            .filter_map(|k| {
                let (i, j) = (k / 2, k % 2);
                let uv = Point2::new([self.lo.x, self.hi.x][i], [self.lo.y, self.hi.y][j]);
                // The normal's turn is not defined at a corner where the surface has no normal.
                if let SurfaceObjective::NormalAlong(_) = self.objective {
                    return self.extreme_along_lines(uv).then(|| Stationary {
                        at: UVmm(uv),
                        value: self.value(uv),
                        kind: StationaryKind::Boundary,
                    });
                }
                let (g, _) = self.equations(System::Stationary, uv);
                let into = [g[0] * [1., -1.][i], g[1] * [1., -1.][j]];
                let extreme = (into[0] >= 0. && into[1] >= 0.) || (into[0] <= 0. && into[1] <= 0.);
                extreme.then(|| Stationary {
                    at: UVmm(uv),
                    value: self.value(uv),
                    kind: StationaryKind::Boundary,
                })
            })
            .collect()
    }

    /// The values of `u` and of `v` inside the rectangle where a NURBS, or the NURBS profile of a
    /// surface of revolution or section of an extrusion, has a crease.
    fn crease_lines(&self) -> [Vec<f64>; 2] {
        let nurbs_creases = |curve: &crate::geometry::Curve<golf_spaces::Vector2>| match curve {
            crate::geometry::Curve::Nurbs(c) => c.nurbs().knots().creases().to_vec(),
            _ => Vec::new(),
        };
        let creases = match self.surface {
            Surface::Nurbs(n) => {
                [n.nurbs().u_knots(), n.nurbs().v_knots()].map(|knots| knots.creases().to_vec())
            }
            Surface::Revolution(r) => [Vec::new(), nurbs_creases(r.profile())],
            Surface::Extrusion(e) => [nurbs_creases(e.section()), Vec::new()],
            _ => [Vec::new(), Vec::new()],
        };
        std::array::from_fn(|k| {
            creases[k]
                .iter()
                .copied()
                .filter(|&c| self.lo[k] < c && c < self.hi[k])
                .collect()
        })
    }

    /// The points along creases where the objective is stationary along them, and the points
    /// where a crease meets another, or a side where `sides`, and the objective is least or
    /// greatest along both lines there, as [`StationaryKind::Boundary`].
    fn creases(&self, sides: bool) -> Vec<Stationary<UVmm>> {
        let lines = self.crease_lines();
        let along = self.along_creases();
        let with_sides = |k: usize| {
            let sides = match (self.wraps[k], sides) {
                (None, true) => vec![self.lo[k], self.hi[k]],
                _ => Vec::new(),
            };
            lines[k]
                .iter()
                .map(|&c| (c, true))
                .chain(sides.into_iter().map(|c| (c, false)))
        };
        let crossings = with_sides(0)
            .flat_map(|u| with_sides(1).map(move |v| (u, v)))
            .filter(|((_, u_crease), (_, v_crease))| *u_crease || *v_crease)
            .map(|((u, _), (v, _))| Point2::new(u, v))
            .filter(|&uv| self.extreme_along_lines(uv))
            .map(|uv| Stationary {
                at: UVmm(uv),
                value: self.value(uv),
                kind: StationaryKind::Boundary,
            });
        along.into_iter().chain(crossings).collect()
    }

    /// Whether the objective at `uv` is no more, or no less, than at the points a short step
    /// away along `u` and along `v` that are inside the rectangle.
    fn extreme_along_lines(&self, uv: Point2) -> bool {
        let here = self.value(uv);
        let step = NEARBY * self.size;
        let around = (0..4)
            .map(|k| {
                let mut at = uv;
                at[k / 2] += [step, -step][k % 2];
                self.wrapped(at)
            })
            .filter(|at| (0..2).all(|k| at[k] >= self.lo[k] && at[k] <= self.hi[k]))
            .map(|at| self.value(at) - here)
            .collect::<Vec<_>>();
        around.iter().all(|&d| d >= 0.) || around.iter().all(|&d| d <= 0.)
    }

    /// Whether the surface has no normal at `uv`, as where a side collapses to a point.
    fn without_normal(&self, uv: Point2) -> bool {
        let [su, sv] = self.surface.derivatives(UVmm(uv));
        su.cross(sv).length() <= COLLAPSED * (su.length() + sv.length()).powi(2)
    }

    /// Whether a point found inside is not a stationary point of the objective over the surface's
    /// points, only of its parameters: for [`SurfaceObjective::NormalAlong`], where the surface has
    /// no normal; for a function of the point, where a side collapses to a point, a derivative of
    /// no length. Where both derivatives have length but are parallel, as along a fold of the
    /// difference of two curves, the point is a stationary point of the function.
    fn collapsed(&self, uv: Point2) -> bool {
        if !self.without_normal(uv) {
            return false;
        }
        if let SurfaceObjective::NormalAlong(_) = self.objective {
            return true;
        }
        let [su, sv] = self.surface.derivatives(UVmm(uv));
        let (shorter, sum) = (su.length().min(sv.length()), su.length() + sv.length());
        shorter * shorter <= COLLAPSED * sum * sum
    }

    fn found(&self, system: System, uv: Point2, boundary: bool) -> Stationary<UVmm> {
        let axis_hit = match self.objective {
            SurfaceObjective::AngleAround { axis, .. } => {
                self.on_axis(axis, self.surface.point(UVmm(uv)))
            }
            _ => false,
        };
        let kind = match (system, boundary) {
            _ if axis_hit => StationaryKind::Root,
            (System::Root, _) => StationaryKind::Root,
            (System::Stationary, true) => StationaryKind::Boundary,
            (System::Stationary, false) => self.kind(uv),
        };
        Stationary {
            at: UVmm(uv),
            value: self.value(uv),
            kind,
        }
    }

    /// The kind of the stationary point `uv` inside the rectangle: from the objective's second
    /// derivatives, or where they do not decide it, from the objective at points around it.
    fn kind(&self, uv: Point2) -> StationaryKind {
        if let SurfaceObjective::Directed { across, .. } = self.objective {
            return self.directed_kind(across, uv);
        }
        if let SurfaceObjective::Point(
            Objective::DistanceTo(target) | Objective::DistanceFrom(target, _),
        ) = self.objective
        {
            let at = self.surface.point(UVmm(uv));
            if (at - target).length() <= rounding::over(3, rounding::size_of([at, target])) {
                return StationaryKind::Minimum;
            }
        }
        let (_, [[a, b], [_, d]]) = self.equations(System::Stationary, uv);
        let det = a * d - b * b;
        let flat = FLAT * (a.abs() + b.abs() + d.abs()).powi(2);
        if det > flat {
            return match a + d > 0. {
                true => StationaryKind::Minimum,
                false => StationaryKind::Maximum,
            };
        }
        if det < -flat {
            return StationaryKind::Saddle;
        }
        let here = self.value(uv);
        let step = NEARBY * self.size;
        let around = (0..8)
            .map(|k| {
                let (sin, cos) = real::sin_cos(k as f64 * TAU / 8.);
                let at = uv + Point2::new(cos, sin) * step;
                self.value(self.wrapped(at).clamp(self.lo, self.hi)) - here
            })
            .collect::<Vec<_>>();
        match (
            around.iter().all(|&d| d >= 0.),
            around.iter().all(|&d| d <= 0.),
        ) {
            (true, _) => StationaryKind::Minimum,
            (_, true) => StationaryKind::Maximum,
            _ => StationaryKind::Saddle,
        }
    }

    /// Whether `at` is on the line through the origin along the unit `axis`, to the rounding of
    /// the surface's points.
    fn on_axis(&self, axis: Vector3, at: Point3) -> bool {
        let size = self.frame().max(rounding::size_of([at]));
        (at - axis * at.dot(axis)).length() <= rounding::over(3, size)
    }

    /// The kind of the stationary point `uv` of [`SurfaceObjective::Directed`]: from the objective
    /// at the points a short step each way along the curve where `across·S` is zero.
    fn directed_kind(&self, across: Vector3, uv: Point2) -> StationaryKind {
        let (_, [su, sv], _) = self.derivatives(uv);
        let Some(along) = Point2::new(across.dot(sv), -across.dot(su)).try_normalize() else {
            return StationaryKind::Saddle;
        };
        let here = self.value(uv);
        let step = NEARBY * self.size;
        let [ahead, behind] = [step, -step].map(|h| {
            let at = self.onto_level(across, uv + along * h);
            self.value(at) - here
        });
        match (ahead >= 0. && behind >= 0., ahead <= 0. && behind <= 0.) {
            (true, _) => StationaryKind::Minimum,
            (_, true) => StationaryKind::Maximum,
            _ => StationaryKind::Saddle,
        }
    }

    /// `uv` taken by Newton steps along the gradient of `across·S` onto where it is zero.
    fn onto_level(&self, across: Vector3, mut uv: Point2) -> Point2 {
        for _ in 0..STEPS {
            let (at, [su, sv], _) = self.derivatives(uv);
            let gradient = Point2::new(across.dot(su), across.dot(sv));
            let step = gradient * (-across.dot(at) / gradient.length_squared());
            if !step.is_finite() {
                break;
            }
            uv += step;
            if step.length() <= self.stop {
                break;
            }
        }
        uv
    }

    /// The points along creases inside the rectangle where the equation of
    /// [`System::Stationary`] along them holds, as [`StationaryKind::Boundary`].
    fn along_creases(&self) -> Vec<Stationary<UVmm>> {
        let lines = self.crease_lines();
        (0..2)
            .flat_map(|k| {
                lines[k].iter().flat_map(move |&c| {
                    let mut from = self.lo;
                    from[k] = c;
                    let axis = 1 - k;
                    self.along_line(System::Stationary, axis, from)
                        .into_iter()
                        .map(move |t| {
                            let mut uv = from;
                            uv[axis] = t;
                            self.found(System::Stationary, uv, true)
                        })
                })
            })
            .collect()
    }

    /// `found` with each point found more than once kept once, the kind inside the rectangle kept
    /// over [`StationaryKind::Boundary`], in order of value.
    fn merged(&self, found: Vec<Stationary<UVmm>>) -> Vec<Stationary<UVmm>> {
        // A point that is not finite would break the order of the keys below.
        let mut paired = found
            .into_iter()
            .map(|s| (s, self.surface.point(s.at)))
            .filter(|(s, point)| s.at.0.is_finite() && point.is_finite())
            .collect::<Vec<_>>();
        paired.sort_by_key(|(s, _)| s.kind == StationaryKind::Boundary);
        let (found, points): (Vec<_>, Vec<_>) = paired.into_iter().unzip();
        // Where the surface has no normal, one point may have several limit normals.
        let normal = matches!(self.objective, SurfaceObjective::NormalAlong(_));
        let collapsed = found
            .iter()
            .map(|s| self.collapsed(s.at.0))
            .collect::<Vec<_>>();
        let twin_apart = 2. * self.solved;
        // A saddle of `Directed` along its curve, and a point where that curve crosses itself, are
        // solutions of more than one fold, found only to the square root of the rounding.
        let directed = matches!(self.objective, SurfaceObjective::Directed { .. });
        let fold_apart = match directed {
            true => (self.solved * self.size).sqrt(),
            false => twin_apart,
        };
        let mut by_u = ByKey::default();
        let mut by_x = ByKey::default();
        let mut kept = Vec::<usize>::new();
        for k in 0..found.len() {
            let s = &found[k];
            let root = s.kind == StationaryKind::Root;
            // A point found to the rounding of the parameters is within the rounding of its
            // coordinates of the point.
            let reach = rounding::over(3, rounding::size_of([points[k]]));
            let same = self
                .near_in_u(&by_u, s.at.u(), fold_apart)
                .chain(by_x.near(points[k].x, reach))
                .any(|j| {
                    let other = &found[j];
                    // Two copies of one point are each found to `solved` in the parameters. Distinct
                    // parameters can give one point, as on the difference of two curves: those are
                    // one point only where a side collapses to it.
                    let apart = self.parameters_apart(other.at.0, s.at.0);
                    let folded = directed
                        && s.kind != StationaryKind::Boundary
                        && other.kind == s.kind
                        && apart <= fold_apart;
                    let twin = apart <= twin_apart
                        || folded
                        || ((collapsed[j] || collapsed[k])
                            && (points[j] - points[k]).length() <= reach);
                    // The values are at most 1.
                    let alike = !normal || (other.value - s.value).abs() <= rounding::over(3, 1.);
                    twin && alike && (other.kind == StationaryKind::Root) == root
                });
            if !same {
                by_u.insert(s.at.u(), k);
                by_x.insert(points[k].x, k);
                kept.push(k);
            }
        }
        let mut kept = kept.into_iter().map(|k| found[k]).collect::<Vec<_>>();
        kept.sort_by(|a, b| {
            a.value
                .total_cmp(&b.value)
                .then(a.at.u().total_cmp(&b.at.u()))
                .then(a.at.v().total_cmp(&b.at.v()))
        });
        kept
    }
}

/// Indices in order of a key, to find those whose key is near a value.
#[derive(Default)]
struct ByKey(Vec<(f64, usize)>);

impl ByKey {
    /// The indices whose key is within `reach` of `key`.
    fn near(&self, key: f64, reach: f64) -> impl Iterator<Item = usize> + '_ {
        let from = self.0.partition_point(|&(k, _)| k < key - reach);
        self.0[from..]
            .iter()
            .take_while(move |&&(k, _)| k <= key + reach)
            .map(|&(_, index)| index)
    }

    fn insert(&mut self, key: f64, index: usize) {
        let at = self.0.partition_point(|&(k, _)| k < key);
        self.0.insert(at, (key, index));
    }
}

/// `boxes` with each run of boxes of the same height that meet end to end along `u` joined into
/// one, and then each run of the same width along `v`.
fn joined(boxes: &[(Point2, Point2)]) -> Vec<(Point2, Point2)> {
    (0..2).fold(boxes.to_vec(), |mut boxes, axis| {
        let across = 1 - axis;
        boxes.sort_by(|a, b| {
            a.0[across]
                .total_cmp(&b.0[across])
                .then(a.1[across].total_cmp(&b.1[across]))
                .then(a.0[axis].total_cmp(&b.0[axis]))
        });
        boxes.into_iter().fold(Vec::new(), |mut runs, (lo, hi)| {
            match runs.last_mut() {
                Some((last_lo, last_hi))
                    if last_lo[across] == lo[across]
                        && last_hi[across] == hi[across]
                        && last_hi[axis] == lo[axis] =>
                {
                    last_hi[axis] = hi[axis];
                }
                _ => runs.push((lo, hi)),
            }
            runs
        })
    })
}

/// A zero of `f`, which gives a value and its derivative, from the interval `a` to `b`: by Newton
/// steps kept inside it where the values at its ends differ in sign, and by Newton steps from its
/// middle otherwise, which must settle inside `range`. `None` where the values change sign by a
/// jump rather than through zero.
fn solve(f: &impl Fn(f64) -> (f64, f64), a: f64, b: f64, range: (f64, f64)) -> Option<f64> {
    let (fa, fb) = (f(a).0, f(b).0);
    if fa == 0. {
        return Some(a);
    }
    if fb == 0. {
        return Some(b);
    }
    let bracket = fa.signum() != fb.signum();
    let (mut low, mut high) = (a, b);
    let width = (range.1 - range.0).abs();
    // The zero is found to the rounding of the parameter.
    let size = rounding::range_size(range.0, range.1);
    let stop = rounding::stop(rounding::of(size), size);
    let mut t = (a + b) / 2.;
    for _ in 0..STEPS * 2 {
        let (g, slope) = f(t);
        if g == 0. {
            return Some(t);
        }
        if bracket {
            match g.signum() == fa.signum() {
                true => low = t,
                false => high = t,
            }
        }
        let mut next = t - g / slope;
        if bracket && !(low < next && next < high) {
            next = (low + high) / 2.;
        }
        if !next.is_finite() {
            return None;
        }
        let settled = (next - t).abs() <= stop || (bracket && high - low <= stop);
        t = next;
        if settled {
            break;
        }
        if !bracket && !(range.0 - MARGIN * width..=range.1 + MARGIN * width).contains(&t) {
            return None;
        }
    }
    // Where the values jump across zero, the Newton step from the end of the bisection goes
    // well past it.
    let (g, slope) = f(t);
    let settled = match bracket {
        true => (g / slope).abs() <= JUMP * (b - a).abs() + stop,
        false => (g / slope).abs() <= stop,
    };
    let slack = rounding::solved(size, stop);
    (settled && t >= range.0 - slack && t <= range.1 + slack).then(|| t.clamp(range.0, range.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_underflowed_product_residual_does_not_certify_a_translation() {
        let weight = 1_f64.next_up();
        let surface = crate::nurbs::NurbsSurface::new(
            crate::nurbs::KnotVector::bezier(1).expect("linear u"),
            crate::nurbs::KnotVector::bezier(1).expect("linear v"),
            vec![Point3::ZERO; 4],
            Some(vec![1., weight, 1., weight]),
        )
        .expect("positive finite weights");
        let point = Point3::splat(f64::MIN_POSITIVE.next_up());
        let translated = surface
            .translated(&-point)
            .expect("finite local coordinates");
        assert!(!translation_is_exact(&surface, &translated, point));
        let unit = crate::nurbs::NurbsSurface::new(
            crate::nurbs::KnotVector::bezier(1).expect("linear u"),
            crate::nurbs::KnotVector::bezier(1).expect("linear v"),
            vec![Point3::ZERO; 4],
            None,
        )
        .expect("a finite constant patch");
        let translated = unit.translated(&-point).expect("finite local coordinates");
        assert!(translation_is_exact(&unit, &translated, point));
    }

    #[test]
    fn normal_points_near_a_collapsed_side_keep_the_unique_interior_foot() {
        for middle_weight in [1., 2., 3.] {
            for scale in [1., 100.] {
                for offset in [Vector3::ZERO, Vector3::splat(1e6)] {
                    let surface = Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(
                        crate::nurbs::NurbsSurface::new(
                            crate::nurbs::KnotVector::bezier(1).expect("linear u"),
                            crate::nurbs::KnotVector::bezier(1).expect("linear v"),
                            [
                                Vector3::ZERO,
                                Vector3::ZERO,
                                Vector3::X,
                                Vector3::X + Vector3::Y,
                            ]
                            .map(|p| offset + p * scale)
                            .to_vec(),
                            Some(vec![1., middle_weight, 1., middle_weight]),
                        )
                        .expect("a bilinear triangular patch"),
                    )));
                    let point = offset + Point3::new(0.25, 0.125, 1.) * scale;
                    let domain = [UVmm::new(0., 0.), UVmm::new(1., 1.)];
                    let found = surface.normal_points(&point, domain);
                    assert_eq!(
                        found.found.len(),
                        1,
                        "weight={middle_weight}, scale={scale}, offset={offset:?}"
                    );
                    let foot = &found.found[0];
                    let expected = Point2::new(0.25, 1. / (middle_weight + 1.));
                    let error = rounding::over(8, rounding::size_of([offset, point])) / scale;
                    assert!(
                        (foot.at.0 - expected).length() <= error,
                        "uv={:?}, error={error}, weight={middle_weight}, scale={scale}",
                        foot.at.0
                    );
                    assert!((foot.value - scale).abs() <= error * scale);
                    assert_eq!(foot.kind, StationaryKind::Minimum);
                }
            }
        }
    }

    fn narrow_patch(rational: bool, offset: Vector3) -> Surface {
        let points = (0..4)
            .flat_map(|i| {
                (0..4).map(move |j| offset + Vector3::new((i + j) as f64, 2. * (i + j) as f64, 0.))
            })
            .collect();
        let weights = rational.then(|| (0..16).map(|i| 1. + (i % 3) as f64 / 4.).collect());
        Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(
            crate::nurbs::NurbsSurface::new(
                crate::nurbs::KnotVector::bezier(3).expect("a cubic basis"),
                crate::nurbs::KnotVector::bezier(3).expect("a cubic basis"),
                points,
                weights,
            )
            .expect("a finite positive-weight patch"),
        )))
    }

    #[test]
    fn a_surface_with_an_interior_bulge_keeps_the_stationary_search() {
        let surface = Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(
            crate::nurbs::NurbsSurface::new(
                crate::nurbs::KnotVector::bezier(2).expect("quadratic u"),
                crate::nurbs::KnotVector::bezier(1).expect("linear v"),
                [(0., 0.), (0.5, 2.), (1., 0.)]
                    .into_iter()
                    .flat_map(|(x, z)| [0., 1.].map(move |y| Point3::new(x, y, z)))
                    .collect(),
                None,
            )
            .expect("a parabolic cylinder patch"),
        )));
        let point = Point3::new(0.5, 0.5, -2.);
        let domain = [UVmm::new(0., 0.), UVmm::new(1., 1.)];
        let actual = surface.farthest(&point, domain);
        assert_eq!(
            actual,
            surface
                .stationary(Objective::DistanceTo(point), domain)
                .map(greatest)
        );
        let found = actual.found.expect("a maximum on the curved boundary");
        assert!((found.at.0.x - 0.5).abs() <= rounding::of(1.));
        assert!((found.value - 9.25_f64.sqrt()).abs() <= rounding::of(3.));
    }

    #[test]
    fn a_control_hull_extreme_is_the_farthest_surface_point() {
        for rational in [false, true] {
            for offset in [Vector3::ZERO, Vector3::splat(1e6)] {
                let surface = narrow_patch(rational, offset);
                let point = offset + Point3::new(6., 9., -3.);
                for domain in [
                    [UVmm::new(0., 0.), UVmm::new(1., 1.)],
                    [UVmm::new(0.25, 0.25), UVmm::new(0.75, 0.75)],
                ] {
                    let expected = surface
                        .stationary(Objective::DistanceTo(point), domain)
                        .map(greatest);
                    let actual = surface.farthest(&point, domain);
                    assert_eq!(actual.found, expected.found);
                    if domain[0] == UVmm::new(0., 0.) {
                        assert!(!actual.crowded);
                        assert_eq!(actual.found.expect("the corner maximum").at, domain[0]);
                        assert_eq!(
                            actual.found.expect("the corner maximum").value,
                            (point - offset).length()
                        );
                    } else {
                        assert_eq!(actual.crowded, expected.crowded);
                    }
                }
            }
        }
    }
}
