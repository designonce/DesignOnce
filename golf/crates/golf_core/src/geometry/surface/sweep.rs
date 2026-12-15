/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::SurfaceBounds;
use super::cells;
use super::cells::CellSurface;
use super::hierarchy::SurfaceHierarchy;
use super::profile::ProfileBounds;
use super::search;
use crate::geometry::Curve;
use crate::geometry::Depth;
use crate::geometry::GeometryError;
use crate::geometry::Pcurve;
use crate::geometry::ProjectError;
use crate::geometry::SweepFrame;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::kept_hierarchy::KeptHierarchy;

/// Rounding allowed in bounds from evaluation, relative to them.
const EVALUATION_ROUNDING: f64 = 64. * f64::EPSILON;
/// How far the surface may stray from a projection cell's bilinear patch, as a share of the
/// profile's reach from the path.
const CELL_STRAYING: f64 = 0.25;
/// The most times a stretch of the path between the frame's breaks is halved to show the sweep
/// regular. Each halving halves what the bound at a piece's middle loses towards its ends.
const REGULARITY_HALVINGS: u32 = 16;

/// A profile in a frame's x and y plane, carried along its path: `u` is the profile's and `v` the
/// path's. Outside its rectangle of parameters `u` is clamped, or wrapped where the profile is a
/// whole circle or ellipse, and `v` is clamped.
#[derive(Clone, Debug)]
pub struct Sweep {
    profile: Pcurve,
    frame: Arc<SweepFrame>,
    range: [Umm; 2],
    profile_bounds: ProfileBounds,
    /// How far the profile reaches from the path.
    radius: f64,
    minimum_jacobian: f64,
    hierarchy: KeptHierarchy<SurfaceHierarchy>,
}

impl Sweep {
    /// The sweep of a zero-origin line, circle, ellipse or NURBS `profile` whose tangent does not
    /// jump, along `frame` over `range` of its path. [`Start`](GeometryError::Start) where
    /// `profile` has a nonzero origin; [`SweepRegularity`](GeometryError::SweepRegularity) where
    /// `S_u × S_v` cannot be shown not to vanish; whether the surface meets itself is not checked.
    pub fn new(
        profile: Pcurve,
        frame: Arc<SweepFrame>,
        range: [Umm; 2],
    ) -> Result<Self, GeometryError> {
        if profile.origin() != 0. {
            return Err(GeometryError::Start(profile.origin()));
        }
        let isometry = profile.isometry();
        let [from, to] = range.map(|u| u.0);
        let span = frame.path().geometry.span();
        if !(0. <= from && from < to && to <= span) {
            return Err(GeometryError::ParameterRange { from, to, span });
        }
        let depth = profile.curve().depth().max(frame.depth()).saturating_add(1);
        if depth > crate::geometry::MAX_DEPTH {
            return Err(GeometryError::Depth(depth));
        }
        let whole = |period: f64| {
            period.is_finite() && rounding::params_equal(period, profile.span(), period)
        };
        let curve = match profile.curve() {
            Curve::Circle(c) if whole(c.period()) => {
                crate::geometry::Circle::new(c.radius(), c.period().copysign(c.arc()))?.into()
            }
            Curve::Ellipse(e) if whole(e.period()) => crate::geometry::Ellipse::new(
                e.x_radius(),
                e.y_radius(),
                e.start(),
                e.period().copysign(e.arc()),
            )?
            .into(),
            other => other.clone(),
        };
        let profile = Pcurve::new(curve, isometry);
        let profile_bounds = ProfileBounds::new(&profile)?;
        if profile
            .curve()
            .derivative_breaks()
            .iter()
            .any(|&(_, continuity)| continuity < 1)
        {
            return Err(GeometryError::UnsupportedCurve);
        }
        let radius = profile.reach(|p| p.length())?;
        let turning_reach =
            frame.turning_reach([profile.reach_along(0)?, profile.reach_along(1)?], radius);
        let profile_speed = profile_bounds.minimum_speed(&profile)?;
        let breaks = std::iter::once(range[0])
            .chain(
                frame
                    .derivative_breaks()
                    .into_iter()
                    .filter(|u| from < u.0 && u.0 < to),
            )
            .chain(std::iter::once(range[1]))
            .collect::<Vec<_>>();
        let minimum_jacobian = breaks.windows(2).try_fold(f64::INFINITY, |minimum, pair| {
            let bounds = frame
                .bounds(pair[0], pair[1])
                .ok_or(GeometryError::SweepRegularity)?;
            // S_u is across the tangent; S_v along it is at least the speed along the tangent of
            // a point at the profile's reach.
            let speed = frame
                .speed_at_reach(pair[0], pair[1], turning_reach, REGULARITY_HALVINGS)
                .ok_or(GeometryError::SweepRegularity)?;
            let turn = turning_reach * bounds.axes[2][0];
            let along = speed - EVALUATION_ROUNDING * (bounds.origin[0] + turn);
            let jacobian = profile_speed * along * (1. - EVALUATION_ROUNDING);
            match jacobian.is_finite() && jacobian > 0. {
                true => Ok(minimum.min(jacobian)),
                false => Err(GeometryError::SweepRegularity),
            }
        })?;
        let surface = Self {
            profile,
            frame,
            range,
            profile_bounds,
            radius,
            minimum_jacobian,
            hierarchy: KeptHierarchy::default(),
        };
        let [lo, hi] = surface.rectangle();
        surface
            .derivative_bounds(lo, hi)
            .ok_or(GeometryError::Coefficient)?;
        Ok(surface)
    }

    /// The profile carried along the path, in the frame's x and y.
    pub fn profile(&self) -> &Pcurve {
        &self.profile
    }

    /// The frame that carries the profile.
    pub fn frame(&self) -> &Arc<SweepFrame> {
        &self.frame
    }

    /// The curve along `v` at `u`, over the whole path with `v` as its `u`, where the frame
    /// carries the profile's point there along a circle or circular helix, as
    /// [`SweepFrame::point_path`] gives it; `None` otherwise.
    pub fn along_v(
        &self,
        u: f64,
    ) -> Option<(
        crate::geometry::Sinusoid<Vector3>,
        golf_spaces::Rigid<golf_spaces::Isometry3>,
    )> {
        let u = self.inside(UVmm::new(u, self.range[0].0)).u();
        let offset = self.profile.isometry() * self.profile.curve().point(Umm(u));
        self.frame.point_path(offset)
    }

    /// The range of the frame's path the profile is carried over.
    pub fn range(&self) -> [Umm; 2] {
        self.range
    }

    /// The lowest and highest parameters: the profile's span in `u` and the path's range in `v`.
    pub fn rectangle(&self) -> [UVmm; 2] {
        [
            UVmm::new(0., self.range[0].0),
            UVmm::new(self.profile.span(), self.range[1].0),
        ]
    }

    /// The profile's period along `u`, where it is a whole circle or ellipse, and `None` along `v`.
    pub fn periods(&self) -> [Option<f64>; 2] {
        let period = match self.profile.curve() {
            Curve::Circle(_) | Curve::Ellipse(_) => self
                .profile
                .curve()
                .period()
                .filter(|&p| p == self.profile.span()),
            _ => None,
        };
        [period, None]
    }

    /// `uv` wrapped round a whole profile and clamped to the rectangle otherwise.
    fn inside(&self, uv: UVmm) -> UVmm {
        let [lo, hi] = self.rectangle();
        let u = match self.periods()[0] {
            Some(period) => uv.u().rem_euclid(period),
            None => uv.u().clamp(lo.u(), hi.u()),
        };
        UVmm::new(u, uv.v().clamp(lo.v(), hi.v()))
    }

    /// The point and its mixed derivatives by `u` and `v` up to order `COUNT - 1` together, those
    /// of higher order zero; `None` for `COUNT` above 3.
    pub fn partial_derivatives<const COUNT: usize>(
        &self,
        uv: UVmm,
    ) -> Option<[[Vector3; COUNT]; COUNT]> {
        if COUNT > 3 {
            return None;
        }
        self.derivatives_to_third(uv)
    }

    /// [`Self::partial_derivatives`] up to order 3; `None` for `COUNT` above 4.
    pub(in crate::geometry) fn derivatives_to_third<const COUNT: usize>(
        &self,
        uv: UVmm,
    ) -> Option<[[Vector3; COUNT]; COUNT]> {
        let uv = self.inside(uv);
        let along = self.profile.curve().derivatives::<COUNT>(Umm(uv.u()))?;
        let frame = self.frame.derivatives_to_third::<COUNT>(Umm(uv.v()))?;
        let isometry = self.profile.isometry();
        Some(std::array::from_fn(|i| {
            let profile = match i {
                0 => isometry * along[i],
                _ => isometry.rotation() * along[i],
            };
            std::array::from_fn(|j| {
                if i + j >= COUNT {
                    return Vector3::ZERO;
                }
                frame.axes[0][j] * profile.x
                    + frame.axes[1][j] * profile.y
                    + match i {
                        0 => frame.origin[j],
                        _ => Vector3::ZERO,
                    }
            })
        }))
    }

    /// The point at `uv`; NaN where the frame or profile has no derivatives there.
    pub fn point(&self, uv: UVmm) -> Point3 {
        self.point_and_derivatives(uv).0
    }

    /// The derivatives of the point by `u` and by `v` at `uv`; NaN where the frame or profile has
    /// no derivatives there.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.point_and_derivatives(uv).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`; NaN where the frame or profile has
    /// no derivatives there.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        match self.partial_derivatives::<2>(uv) {
            Some(d) => (d[0][0], [d[1][0], d[0][1]]),
            None => (Point3::splat(f64::NAN), [Vector3::splat(f64::NAN); 2]),
        }
    }

    /// Proven bounds over the box from `lo` to `hi`, clamped to the rectangle; `None` where they
    /// are not finite.
    pub fn derivative_bounds(&self, lo: UVmm, hi: UVmm) -> Option<SurfaceBounds> {
        let [lo, hi] = [lo, hi].map(|uv| self.inside(uv));
        let (from, to) = (lo.v().min(hi.v()), lo.v().max(hi.v()));
        let frame = self.frame.bounds(Umm(from), Umm(to))?;
        let transverse: [f64; 2] =
            std::array::from_fn(|i| golf_spaces::real::hypot(frame.axes[0][i], frame.axes[1][i]));
        let first = [
            self.profile_bounds.speed,
            frame.origin[0] + self.radius * transverse[0],
        ]
        .map(|b| b * (1. + EVALUATION_ROUNDING));
        let second = [
            self.profile_bounds.second,
            self.profile_bounds.speed * transverse[0],
            frame.origin[1] + self.radius * transverse[1],
        ]
        .map(|b| b * (1. + EVALUATION_ROUNDING));
        first
            .iter()
            .chain(&second)
            .all(|d| d.is_finite())
            .then_some(SurfaceBounds {
                first,
                second,
                minimum_jacobian: self.minimum_jacobian,
            })
    }

    /// Where the derivatives may jump: the profile's breaks along `u` and the frame's along `v`.
    pub fn derivative_breaks(&self) -> [Vec<f64>; 2] {
        [
            self.profile
                .curve()
                .derivative_breaks()
                .into_iter()
                .map(|(u, _)| u.0)
                .collect(),
            self.frame
                .derivative_breaks()
                .into_iter()
                .map(|u| u.0)
                .filter(|&v| self.range[0].0 < v && v < self.range[1].0)
                .collect(),
        ]
    }

    /// The surface's hierarchy: a grid of cells over its rectangle, fine enough that it strays from
    /// each by at most a quarter of the profile's reach from the path, built the first time it is
    /// asked for and shared by its clones.
    pub fn hierarchy(&self) -> &SurfaceHierarchy {
        self.hierarchy
            .get_or_init(|| cells::grid_hierarchy(self, self.rectangle(), self.cells()))
    }

    /// Enough cells that the surface strays from each by at most [`CELL_STRAYING`] of the
    /// profile's reach.
    fn cells(&self) -> [usize; 2] {
        let [lo, hi] = self.rectangle();
        match self.proven_second_bounds() {
            Some(second) => cells::grid(
                [hi.u() - lo.u(), hi.v() - lo.v()],
                second,
                CELL_STRAYING * self.radius,
            ),
            None => [1; 2],
        }
    }

    /// The nearest point inside the rectangle ([`search::project_cells`]).
    pub(super) fn project(&self, p: &Point3, hint: Option<UVmm>) -> Result<UVmm, ProjectError> {
        search::project_cells(self, self.hierarchy(), p, hint)
    }

    /// The point Newton steps from `hint` settle on ([`search::refine_cells`]).
    pub(super) fn refine_from(&self, p: &Point3, hint: UVmm) -> Result<UVmm, ProjectError> {
        search::refine_cells(self, self.hierarchy(), p, hint)
    }
}

impl CellSurface for Sweep {
    fn rectangle(&self) -> [UVmm; 2] {
        Sweep::rectangle(self)
    }

    fn closed_u(&self) -> bool {
        self.periods()[0].is_some()
    }

    fn point(&self, uv: UVmm) -> Point3 {
        Sweep::point(self, uv)
    }

    fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        Sweep::derivatives(self, uv)
    }

    fn second_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2], [Vector3; 3]) {
        match self.partial_derivatives::<3>(uv) {
            Some(d) => (d[0][0], [d[1][0], d[0][1]], [d[2][0], d[1][1], d[0][2]]),
            None => (
                Point3::splat(f64::NAN),
                [Vector3::splat(f64::NAN); 2],
                [Vector3::splat(f64::NAN); 3],
            ),
        }
    }

    fn proven_second_bounds(&self) -> Option<[f64; 3]> {
        let [lo, hi] = self.rectangle();
        self.derivative_bounds(lo, hi).map(|b| b.second)
    }
}

impl Depth for Sweep {
    fn depth(&self) -> u8 {
        self.profile
            .curve()
            .depth()
            .max(self.frame.depth())
            .saturating_add(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nearly_whole_clockwise_ellipse_wraps_at_its_period() {
        let path = crate::geometry::Circle::full(10.).expect("positive radius");
        let frame = Arc::new(
            SweepFrame::analytic(
                crate::geometry::Placed::new(Curve::Circle(path), golf_spaces::Rigid::IDENTITY),
                Vector3::X,
                crate::geometry::FrameMode::RotationMinimizing,
            )
            .expect("circular path"),
        );
        let period = crate::geometry::Ellipse::full(2., 1.)
            .expect("positive radii")
            .period();
        for (gap, closed) in [(0.5, true), (1.5, false)] {
            let span = period - gap * rounding::of(period);
            let profile = Pcurve::new(
                crate::geometry::Ellipse::new(2., 1., 1., -span)
                    .expect("clockwise arc")
                    .into(),
                golf_spaces::Rigid::IDENTITY,
            );
            let sweep =
                Sweep::new(profile, frame.clone(), [Umm(0.), Umm(1.)]).expect("regular sweep");
            let end = if closed { period } else { span };
            assert_eq!(sweep.profile().span(), end);
            assert_eq!(sweep.rectangle()[1].u(), end);
            assert_eq!(sweep.periods()[0], closed.then_some(period));
            let probe = |u| sweep.point(UVmm::new(u, 0.));
            assert_eq!(probe(2. * period), probe(if closed { 0. } else { end }));
        }
    }
}
