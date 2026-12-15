/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::SurfaceBounds;
use super::cells;
use super::cells::CellSurface;
use super::derivatives::sin_cos_derivatives;
use super::hierarchy::SurfaceHierarchy;
use super::profile::ProfileBounds;
use super::search;
use crate::geometry::Depth;
use crate::geometry::GeometryError;
use crate::geometry::Pcurve;
use crate::geometry::ProjectError;
use crate::geometry::Sinusoid;
use crate::geometry::Spiral;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::kept_hierarchy::KeptHierarchy;

/// Rounding allowed in bounds from evaluation, relative to them.
const EVALUATION_ROUNDING: f64 = 64. * f64::EPSILON;
/// How far the surface may stray from a projection cell's bilinear patch, as a share of the
/// profile's size.
const CELL_STRAYING: f64 = 0.25;

/// A profile in the plane of distance from z and height along z, turned about z while it rises
/// [`Self::rise`] and moves [`Self::drift`] away from the axis for each radian it turns: a
/// helicoid in the general sense. Without drift, the profile's points follow circular helices
/// about z ([`Sinusoid`]); with it, conical helices ([`Spiral`]).
///
/// At the angle `θ` about z from x, a profile point at distance `ρ` and height `h` is at distance
/// `ρ + drift·θ` from the axis and height `h + rise·θ`. `u` is `θ` times [`Self::u_scale`], and
/// `v` the profile's `u`. The surface covers the angles from [`Self::angles`]; outside them `u` is
/// clamped, and `v` is clamped, or wrapped where the profile is a whole circle or ellipse.
#[derive(Clone, Debug)]
pub struct Helicoid {
    profile: Pcurve,
    rise: f64,
    drift: f64,
    angles: [f64; 2],
    u_scale: f64,
    profile_bounds: ProfileBounds,
    /// A lower bound on the distance from the axis over the surface; positive.
    nearest: f64,
    /// An upper bound on the distance from the axis over the surface.
    farthest: f64,
    /// An upper bound on the profile's distance from the axis, at the angle zero.
    most: f64,
    /// A bound on the profile's distance from its start.
    size: f64,
    minimum_jacobian: f64,
    hierarchy: KeptHierarchy<SurfaceHierarchy>,
}

impl Helicoid {
    /// The zero-origin line, circle, ellipse or NURBS `profile`, in the plane of distance from z
    /// (its x) and height along z (its y), turned about z from the angle `angles[0]` to
    /// `angles[1]` in radians, rising `rise` and moving `drift` away from the axis each radian.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::Start`]: the profile has a nonzero origin.
    /// - [`GeometryError::UnsupportedCurve`]: the profile is of another kind, or its tangent
    ///   jumps.
    /// - [`GeometryError::Rise`]: `rise` is zero or not finite.
    /// - [`GeometryError::Coefficient`]: `drift` is not finite.
    /// - [`GeometryError::Arc`]: the angles are not finite, or the first is not below the second.
    /// - [`GeometryError::Radius`]: some point of the surface could reach the axis.
    /// - [`GeometryError::SweepRegularity`]: the profile's speed is not shown to stay positive.
    /// - [`GeometryError::Depth`]: the profile is nested too deeply.
    pub fn new(
        profile: Pcurve,
        rise: f64,
        drift: f64,
        angles: [f64; 2],
    ) -> Result<Self, GeometryError> {
        if !(rise.is_finite() && rise != 0.) {
            return Err(GeometryError::Rise(rise));
        }
        if !drift.is_finite() {
            return Err(GeometryError::Coefficient);
        }
        let [from, to] = angles;
        if !(from.is_finite() && to.is_finite() && from < to) {
            return Err(GeometryError::Arc(to - from));
        }
        if profile.origin() != 0. {
            return Err(GeometryError::Start(profile.origin()));
        }
        let profile = super::profile::whole_closed(profile)?;
        let profile_bounds = ProfileBounds::new(&profile)?;
        if profile
            .curve()
            .derivative_breaks()
            .iter()
            .any(|&(_, continuity)| continuity < 1)
        {
            return Err(GeometryError::UnsupportedCurve);
        }
        // The profile's distance from the axis is within [least, most]; `most - x` is an affine
        // measure, which `reach` bounds.
        let most = profile.reach(|p| p.x)?;
        let least = most - profile.reach(|p| most - p.x)?;
        let moved = [drift * from, drift * to];
        let nearest = least + moved[0].min(moved[1]);
        let farthest = most + moved[0].max(moved[1]);
        // Rounding of the largest of the distances summed.
        let round = rounding::of(
            least
                .abs()
                .max(most.abs())
                .max(moved[0].abs())
                .max(moved[1].abs()),
        );
        if !(nearest > round && farthest.is_finite()) {
            return Err(GeometryError::Radius(nearest));
        }
        let start = profile.point(Umm(0.)).0;
        let size = profile.reach(|p| (p - start).length())?;
        let u_scale = farthest;
        // In the turning frame `S_θ = (drift, R, rise)` and `S_v = (ρ', 0, h')`, so that
        // `|S_θ × S_v| ≥ R·|C'|`; `u` is `θ` times the scale.
        let speed = profile_bounds.minimum_speed(&profile)?;
        let minimum_jacobian = nearest * speed / u_scale * (1. - EVALUATION_ROUNDING);
        if !(minimum_jacobian.is_finite() && minimum_jacobian > 0.) {
            return Err(GeometryError::SweepRegularity);
        }
        Ok(Self {
            profile,
            rise,
            drift,
            angles,
            u_scale,
            profile_bounds,
            nearest,
            farthest,
            most,
            size,
            minimum_jacobian,
            hierarchy: KeptHierarchy::default(),
        })
    }

    /// The profile, in the plane of distance from the axis and height along it.
    pub fn profile(&self) -> &Pcurve {
        &self.profile
    }

    /// How far the profile rises along z for each radian it turns: positive for a right-handed
    /// surface, negative for a left-handed one.
    pub fn rise(&self) -> f64 {
        self.rise
    }

    /// How far the profile moves away from the axis for each radian it turns; negative towards
    /// it.
    pub fn drift(&self) -> f64 {
        self.drift
    }

    /// The angles about z, in radians, the surface covers.
    pub fn angles(&self) -> [f64; 2] {
        self.angles
    }

    /// `u` per radian about z, in millimetres: a bound on the furthest the surface is from the
    /// axis.
    pub fn u_scale(&self) -> f64 {
        self.u_scale
    }

    /// The lowest and highest parameters: the angles' `u` and the profile's span in `v`.
    pub fn rectangle(&self) -> [UVmm; 2] {
        let [from, to] = self.angles.map(|a| a * self.u_scale);
        [UVmm::new(from, 0.), UVmm::new(to, self.profile.span())]
    }

    /// `None` along `u`, and the profile's period along `v` where it is a whole circle or ellipse.
    pub fn periods(&self) -> [Option<f64>; 2] {
        [None, super::profile::whole_period(&self.profile)]
    }

    /// `uv` clamped to the rectangle, and wrapped round a whole profile along `v`.
    fn inside(&self, uv: UVmm) -> UVmm {
        let [lo, hi] = self.rectangle();
        let v = match self.periods()[1] {
            Some(period) => uv.v().rem_euclid(period),
            None => uv.v().clamp(lo.v(), hi.v()),
        };
        UVmm::new(uv.u().clamp(lo.u(), hi.u()), v)
    }

    /// The curve along `u` at `v` where the surface does not drift: a circular helix about z,
    /// placed at the profile point's height, with the surface's `u` as its own from the angle zero
    /// and its span the furthest `u` from there of the surface. `None` where the surface drifts or
    /// the profile point is on the axis.
    pub fn along_u(&self, v: f64) -> Option<(Sinusoid<Vector3>, Rigid<Isometry3>)> {
        if self.drift != 0. {
            return None;
        }
        let section = self.section(self.inside(UVmm::new(0., v)).v());
        let [lo, hi] = self.rectangle();
        let wave = Sinusoid::new(
            Vector3::new(0., 0., self.rise / self.u_scale),
            Vector3::new(section.x, 0., 0.),
            Vector3::new(0., section.x, 0.),
            1. / self.u_scale,
            lo.u().abs().max(hi.u().abs()),
        )
        .ok()?;
        let placed = Rigid::new(Isometry3::translation(0., 0., section.y)).ok()?;
        Some((wave, placed))
    }

    /// The curve along `u` at `v` where the surface drifts: a conical helix about z, as
    /// [`Self::along_u`] gives a circular one. `None` where the surface does not drift.
    pub fn along_u_drifting(&self, v: f64) -> Option<(Spiral<Vector3>, Rigid<Isometry3>)> {
        if self.drift == 0. {
            return None;
        }
        let section = self.section(self.inside(UVmm::new(0., v)).v());
        let [lo, hi] = self.rectangle();
        let grow = self.drift / self.u_scale;
        let spiral = Spiral::new(
            Vector3::new(0., 0., self.rise / self.u_scale),
            Vector3::new(section.x, 0., 0.),
            Vector3::new(0., section.x, 0.),
            Vector3::new(grow, 0., 0.),
            Vector3::new(0., grow, 0.),
            1. / self.u_scale,
            lo.u().abs().max(hi.u().abs()),
        )
        .ok()?;
        let placed = Rigid::new(Isometry3::translation(0., 0., section.y)).ok()?;
        Some((spiral, placed))
    }

    /// The placed profile's point at `v`: its distance from the axis and its height at the angle
    /// zero.
    fn section(&self, v: f64) -> golf_spaces::Point2 {
        self.profile.point(Umm(v)).0
    }

    /// The point and its mixed derivatives by `u` and `v` up to order `COUNT - 1` together, those
    /// of higher order zero; `None` where the profile has no derivatives there.
    pub fn partial_derivatives<const COUNT: usize>(
        &self,
        uv: UVmm,
    ) -> Option<[[Vector3; COUNT]; COUNT]> {
        let uv = self.inside(uv);
        let along = self.profile.curve().derivatives::<COUNT>(Umm(uv.v()))?;
        let isometry = self.profile.isometry();
        let profile: [golf_spaces::Vector2; COUNT] = std::array::from_fn(|j| match j {
            0 => isometry * along[0],
            _ => isometry.rotation() * along[j],
        });
        let scale = self.u_scale;
        let around = sin_cos_derivatives::<COUNT>(uv.u() / scale, 1. / scale);
        // `R = ρ + drift·u/s` and `Z = h + rise·u/s`, so `∂ᵢ(R cos) = R cos⁽ⁱ⁾ + i·(drift/s)
        // cos⁽ⁱ⁻¹⁾` by `u`, and derivatives by `v` reach only `ρ` and `h`.
        let (drift, rise) = (self.drift / scale, self.rise / scale);
        let radius = profile[0].x + drift * uv.u();
        Some(std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                if i + j >= COUNT {
                    return Vector3::ZERO;
                }
                let [sin, cos] = around[i];
                match j {
                    0 => {
                        let [before_sin, before_cos] = match i {
                            0 => [0., 0.],
                            _ => around[i - 1],
                        };
                        let k = i as f64 * drift;
                        Vector3::new(
                            radius * cos + k * before_cos,
                            radius * sin + k * before_sin,
                            match i {
                                0 => profile[0].y + rise * uv.u(),
                                1 => rise,
                                _ => 0.,
                            },
                        )
                    }
                    _ => Vector3::new(
                        profile[j].x * cos,
                        profile[j].x * sin,
                        match i {
                            0 => profile[j].y,
                            _ => 0.,
                        },
                    ),
                }
            })
        }))
    }

    /// The point at `uv`; NaN where the profile has no derivatives there.
    pub fn point(&self, uv: UVmm) -> Point3 {
        self.point_and_derivatives(uv).0
    }

    /// The derivatives of the point by `u` and by `v` at `uv`; NaN where the profile has no
    /// derivatives there.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.point_and_derivatives(uv).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`; NaN where the profile has no
    /// derivatives there.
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
        let scale = self.u_scale;
        // The distance from the axis over the box's angles.
        let [a, b] = [lo.u(), hi.u()].map(|u| self.drift * u / scale);
        let reach = (self.most + a.max(b)).min(self.farthest);
        let (drift, rise) = (self.drift, self.rise);
        let first = [
            golf_spaces::real::hypot(golf_spaces::real::hypot(drift, reach), rise) / scale,
            self.profile_bounds.speed,
        ]
        .map(|b| b * (1. + EVALUATION_ROUNDING));
        let second = [
            golf_spaces::real::hypot(reach, 2. * drift) / (scale * scale),
            self.profile_bounds.speed / scale,
            self.profile_bounds.second,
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

    /// Where the derivatives may jump: none along `u`, and the profile's breaks along `v`.
    pub fn derivative_breaks(&self) -> [Vec<f64>; 2] {
        [
            Vec::new(),
            self.profile
                .curve()
                .derivative_breaks()
                .into_iter()
                .map(|(u, _)| u.0)
                .collect(),
        ]
    }

    /// The surface's hierarchy: a grid of cells over its rectangle, fine enough that it strays from
    /// each by at most a quarter of the profile's size, built the first time it is asked for and
    /// shared by its clones.
    pub fn hierarchy(&self) -> &SurfaceHierarchy {
        self.hierarchy
            .get_or_init(|| cells::grid_hierarchy(self, self.rectangle(), self.cells()))
    }

    fn cells(&self) -> [usize; 2] {
        let [lo, hi] = self.rectangle();
        match self.proven_second_bounds(lo, hi) {
            Some(second) => cells::grid(
                [hi.u() - lo.u(), hi.v() - lo.v()],
                second,
                CELL_STRAYING * self.size.max(self.nearest),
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

    /// The surface reflected in the plane y = 0: the same profile turning the other way, at the
    /// negated angles, so that the point at `(u, v)` before is at `(-u, v)`.
    pub fn mirrored(&self) -> Result<Self, GeometryError> {
        let [from, to] = self.angles;
        Self::new(self.profile.clone(), -self.rise, -self.drift, [-to, -from])
    }
}

impl CellSurface for Helicoid {
    fn rectangle(&self) -> [UVmm; 2] {
        Helicoid::rectangle(self)
    }

    fn closed_u(&self) -> bool {
        false
    }

    fn point(&self, uv: UVmm) -> Point3 {
        Helicoid::point(self, uv)
    }

    fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        Helicoid::derivatives(self, uv)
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

    fn proven_second_bounds(&self, lo: UVmm, hi: UVmm) -> Option<[f64; 3]> {
        self.derivative_bounds(lo, hi).map(|b| b.second)
    }
}

impl Depth for Helicoid {
    fn depth(&self) -> u8 {
        self.profile.curve().depth().saturating_add(1)
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use golf_spaces::Point2;

    use super::*;
    use crate::geometry::Curve;
    use crate::geometry::Line;

    /// A line from `(4, 0)` to `(6, 0)` in the plane of distance and height, turned two turns
    /// rising `pitch` each turn: the flat flank of a square thread.
    fn flank(pitch: f64, drift: f64) -> Helicoid {
        let (line, placed) =
            Line::between(&Point2::new(4., 0.), &Point2::new(6., 0.)).expect("the points differ");
        let placed = Rigid::new(placed).expect("a rigid placement");
        Helicoid::new(
            Pcurve::new(Curve::Line(line), placed),
            pitch / TAU,
            drift,
            [0., 2. * TAU],
        )
        .expect("the flank is off the axis")
    }

    #[test]
    fn a_point_turns_and_rises_with_its_angle() {
        let bound = rounding::of(10.);
        let surface = flank(2., 0.);
        let scale = surface.u_scale();
        // A quarter turn round, half way along the flank: at distance 5, a quarter of a pitch up.
        let p = surface.point(UVmm::new(scale * TAU / 4., 1.));
        assert!(
            p.distance(Point3::new(0., 5., 0.5)) <= bound,
            "{p:?} is not a quarter turn round"
        );
    }

    #[test]
    fn derivatives_match_differences_of_points() {
        const STEP: f64 = 1e-6;
        // Differences of points one step apart are within the step times the second derivatives
        // of the derivative, and rounding over the step.
        const BOUND: f64 = 1e-6;
        let surface = flank(2., -0.1);
        let uv = UVmm::new(7., 0.7);
        let (_, [su, sv]) = surface.point_and_derivatives(uv);
        let p = surface.point(uv);
        let du = (surface.point(UVmm::new(uv.u() + STEP, uv.v())) - p) / STEP;
        let dv = (surface.point(UVmm::new(uv.u(), uv.v() + STEP)) - p) / STEP;
        assert!((du - su).length() <= BOUND, "{du:?} against {su:?}");
        assert!((dv - sv).length() <= BOUND, "{dv:?} against {sv:?}");
        let second = surface
            .partial_derivatives::<3>(uv)
            .expect("a line has derivatives");
        let [_, [suu_after, ..]] = [0., STEP].map(|du| {
            let d = surface
                .partial_derivatives::<2>(UVmm::new(uv.u() + du, uv.v()))
                .expect("a line has derivatives");
            [d[1][0], d[0][1]]
        });
        let suu = (suu_after - su) / STEP;
        assert!(
            (suu - second[2][0]).length() <= BOUND,
            "{suu:?} against {:?}",
            second[2][0]
        );
    }

    #[test]
    fn a_line_along_u_is_the_helix_of_its_profile_point() {
        let bound = rounding::of(20.);
        let surface = flank(2., 0.);
        let (wave, placed) = surface.along_u(2.).expect("the surface does not drift");
        for u in [0., 3., 40.] {
            let on_surface = surface.point(UVmm::new(u, 2.));
            let on_helix = placed * wave.point(Umm(u));
            assert!(
                on_surface.distance(on_helix) <= bound,
                "{on_surface:?} against {on_helix:?} at {u}"
            );
        }
    }

    #[test]
    fn a_drifting_line_along_u_is_a_conical_helix() {
        let bound = rounding::of(20.);
        let surface = flank(2., -0.1);
        assert!(surface.along_u(2.).is_none());
        let (spiral, placed) = surface.along_u_drifting(2.).expect("the surface drifts");
        for u in [0., 3., 40.] {
            let on_surface = surface.point(UVmm::new(u, 2.));
            let on_spiral = placed * spiral.point(Umm(u));
            assert!(
                on_surface.distance(on_spiral) <= bound,
                "{on_surface:?} against {on_spiral:?} at {u}"
            );
        }
    }

    #[test]
    fn a_profile_that_would_reach_the_axis_is_refused() {
        let (line, placed) =
            Line::between(&Point2::new(4., 0.), &Point2::new(6., 0.)).expect("the points differ");
        let placed = Rigid::new(placed).expect("a rigid placement");
        // Moving 1 towards the axis each radian, 4 radians bring the profile's start to it.
        let made = Helicoid::new(Pcurve::new(Curve::Line(line), placed), 0.3, -1., [0., 4.]);
        assert!(matches!(made, Err(GeometryError::Radius(_))));
    }

    #[test]
    fn a_mirrored_helicoid_turns_the_other_way() {
        let bound = rounding::of(20.);
        let surface = flank(2., -0.1);
        let mirrored = surface
            .mirrored()
            .expect("the mirror image is off the axis");
        for uv in [UVmm::new(3., 0.5), UVmm::new(30., 1.5)] {
            let p = surface.point(uv);
            let q = mirrored.point(UVmm::new(-uv.u(), uv.v()));
            assert!(
                Point3::new(p.x, -p.y, p.z).distance(q) <= bound,
                "{p:?} against {q:?}"
            );
        }
    }
}
