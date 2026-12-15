/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::geometry::Curve;
use crate::geometry::Depth;
use crate::geometry::GeometryError;
use crate::geometry::HermiteFrame;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::Sinusoid;
use crate::geometry::Umm;
use crate::geometry::frame::shifted::ShiftedFrame;
use crate::geometry::surface::sin_cos_derivatives;

/// How far, as a sine, an axis taken as the same all along may lean towards the path's turning, for
/// the rounding [`rounding::ROUNDING`] allows in the frame and in the path's control points.
const AXIS_LEAN: f64 = 64. * rounding::ROUNDING;
/// The most orders of a frame's derivatives, the frame itself included.
pub(in crate::geometry) const FRAME_ORDERS: usize = 3;
/// The most orders of a frame's derivatives within the `geometry` module, up to the third
/// derivatives.
pub(in crate::geometry) const THIRD_ORDERS: usize = FRAME_ORDERS + 1;
/// `BINOMIAL[n][k]` is `n` choose `k`, for the orders a frame is differentiated to.
pub(in crate::geometry) const BINOMIAL: [[f64; THIRD_ORDERS]; THIRD_ORDERS] = [
    [1., 0., 0., 0.],
    [1., 1., 0., 0.],
    [1., 2., 1., 0.],
    [1., 3., 3., 1.],
];
/// How many times larger than its derivatives' bound a frame's second derivatives may be summed to,
/// which must stay finite.
const SECOND_DERIVATIVE_SUMS: f64 = 4.;

/// How a frame's x and y axes turn about the path's tangent as they move along it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameMode {
    /// The axes keep their angle to the path's principal normal, so they turn with the path's
    /// torsion. They are undefined where the path's curvature is zero, and turn without bound
    /// near there.
    Frenet,
    /// The axes do not turn about the tangent: each one's derivative is along the tangent.
    RotationMinimizing,
}

/// A frame and its derivatives by the path's parameter at one point, from the frame itself to
/// order `COUNT - 1`.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameDerivatives<const COUNT: usize> {
    /// The origin followed by its derivatives with respect to the path parameter.
    pub origin: [Vector3; COUNT],
    /// X, Y and the path's unit tangent, each followed by its derivatives with respect to the path
    /// parameter.
    pub axes: [[Vector3; COUNT]; 3],
}

/// Proven bounds on a frame's derivatives by the path's parameter over an interval.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameBounds {
    /// A lower bound of the origin's velocity along the frame's third axis, the path's unit
    /// tangent: the path's speed, unless the frame is shifted.
    pub minimum_speed: f64,
    /// Upper magnitudes of the origin's first, second and third derivatives.
    pub origin: [f64; 3],
    /// Upper magnitudes of first, second and third derivatives for X, Y and the unit tangent.
    pub axes: [[f64; 3]; 3],
}

impl FrameBounds {
    pub(in crate::geometry) fn union(self, other: Self) -> Self {
        Self {
            minimum_speed: self.minimum_speed.min(other.minimum_speed),
            origin: std::array::from_fn(|i| self.origin[i].max(other.origin[i])),
            axes: std::array::from_fn(|i| {
                std::array::from_fn(|j| self.axes[i][j].max(other.axes[i][j]))
            }),
        }
    }
}

#[derive(Clone, Debug)]
enum Representation {
    Analytic(Box<AnalyticFrame>),
    Interpolated(Box<HermiteFrame>),
    Shifted(Box<ShiftedFrame>),
}

/// A frame along a sweep's path: an origin and right-handed unit axes x, y and the path's unit
/// tangent at each of the path's parameters.
#[derive(Clone, Debug)]
pub struct SweepFrame {
    representation: Representation,
}

impl SweepFrame {
    /// A frame along a circular arc or a circular helix, with x at the start `initial_x` moved
    /// across the tangent.
    pub fn analytic(
        path: Placed<Curve<Vector3>>,
        initial_x: Vector3,
        mode: FrameMode,
    ) -> Result<Self, GeometryError> {
        Ok(Self {
            representation: Representation::Analytic(Box::new(AnalyticFrame::analytic(
                path, initial_x, mode,
            )?)),
        })
    }

    /// The frame `frame` gives, interpolated through its x directions.
    pub fn interpolated(frame: HermiteFrame) -> Self {
        Self {
            representation: Representation::Interpolated(Box::new(frame)),
        }
    }

    /// The frame `base` with its origin moved by `offset`'s point at each of `base`'s parameters,
    /// along `base`'s x and y. Its axes are `base`'s, so its sections stay square to `base`'s path.
    /// `offset` starts at zero, spans `base`'s path, and has continuous second derivatives; `base`
    /// is not itself shifted.
    pub fn shifted(base: SweepFrame, offset: Pcurve) -> Result<Self, GeometryError> {
        Ok(Self {
            representation: Representation::Shifted(Box::new(ShiftedFrame::new(base, offset)?)),
        })
    }

    /// The frame and the offset a shifted frame was made from.
    pub fn shift(&self) -> Option<(&SweepFrame, &Pcurve)> {
        match &self.representation {
            Representation::Shifted(frame) => Some((frame.base(), frame.offset())),
            _ => None,
        }
    }

    /// The frame reflected by `mirror`, at the same parameters: its origin and x reflected, and its
    /// y the old y reflected and turned round, so that it stays right-handed.
    pub fn mirrored(&self, mirror: &crate::geometry::Mirror) -> Result<Self, GeometryError> {
        match &self.representation {
            Representation::Analytic(frame) => {
                // A Frenet or rotation-minimising frame reflected is the reflected path's own.
                let x = self
                    .derivatives::<1>(Umm(0.))
                    .ok_or(GeometryError::UndefinedFrame)?
                    .axes[0][0];
                Self::analytic(mirror.curve(&frame.path)?, mirror.vector(x), frame.mode)
            }
            Representation::Interpolated(frame) => Ok(Self::interpolated(frame.mirrored(mirror)?)),
            // The reflected y is turned round, so the offset along it is too.
            Representation::Shifted(frame) => Self::shifted(
                frame.base().mirrored(mirror)?,
                crate::geometry::UvMap::NegateV.pcurve(frame.offset())?,
            ),
        }
    }

    /// Which transverse axis, 0 for x and 1 for y, is shown from the frame's definition to be the
    /// same all along the path; `None` where neither is.
    pub fn constant_axis(&self) -> Option<usize> {
        match &self.representation {
            Representation::Analytic(frame) => {
                // Along a circle the binormal stays put, and neither frame turns against it.
                if frame.curve.d() != Vector3::ZERO || frame.roll_rate != 0. {
                    return None;
                }
                let (sin, cos) = golf_spaces::real::sin_cos(frame.roll);
                if rounding::sign(cos, rounding::of(1.)) == rounding::Sign::Zero {
                    Some(0)
                } else if rounding::sign(sin, rounding::of(1.)) == rounding::Sign::Zero {
                    Some(1)
                } else {
                    None
                }
            }
            Representation::Interpolated(frame) => frame.constant_axis(),
            Representation::Shifted(_) => None,
        }
    }

    /// The most a profile reaching `reach` along x and y, and `radius` from the origin, can reach
    /// against the path's turning: only its reach across an axis that stays the same, and a little
    /// for that axis's rounding.
    pub fn turning_reach(&self, reach: [f64; 2], radius: f64) -> f64 {
        match self.constant_axis() {
            Some(axis) => (reach[1 - axis] + AXIS_LEAN * radius).min(radius),
            None => radius,
        }
    }

    /// The path whose tangent the frame's sections are square to; a shifted frame's origin is off
    /// it by the offset.
    pub fn path(&self) -> &Placed<Curve<Vector3>> {
        match &self.representation {
            Representation::Analytic(frame) => &frame.path,
            Representation::Interpolated(frame) => frame.path(),
            Representation::Shifted(frame) => frame.base().path(),
        }
    }

    /// The curve the point at `offset` along the frame's x and y follows, with the path's `u`: a
    /// circle or circular helix with `a` along x, `b` along y and `d` along z, and the placement
    /// that puts it beside the path. `None` unless the frame is analytic and its axes keep their
    /// angle to the path's normal, as a Frenet frame does and any analytic frame along a circle.
    pub fn point_path(&self, offset: Vector2) -> Option<(Sinusoid<Vector3>, Rigid<Isometry3>)> {
        match &self.representation {
            Representation::Analytic(frame) => frame.point_path(offset),
            _ => None,
        }
    }

    /// The `initial_x` an analytic frame was made with; `None` for the other kinds.
    pub fn initial_x(&self) -> Option<Vector3> {
        match &self.representation {
            Representation::Analytic(frame) => Some(frame.initial_x),
            _ => None,
        }
    }

    /// The interpolated frame a frame was made from with [`interpolated`](Self::interpolated);
    /// `None` for the other kinds.
    pub fn hermite(&self) -> Option<&HermiteFrame> {
        match &self.representation {
            Representation::Interpolated(frame) => Some(frame),
            _ => None,
        }
    }

    /// How the axes turn about the tangent; a shifted frame turns as its base does.
    pub fn mode(&self) -> FrameMode {
        match &self.representation {
            Representation::Analytic(frame) => frame.mode,
            Representation::Interpolated(frame) => frame.mode(),
            Representation::Shifted(frame) => frame.base().mode(),
        }
    }

    /// The path parameters inside the path where the frame's derivatives may jump, in order: the
    /// joins of an interpolated or shifted frame's pieces. Empty for a frame along an arc or helix.
    pub fn derivative_breaks(&self) -> Vec<Umm> {
        match &self.representation {
            Representation::Analytic(_) => Vec::new(),
            Representation::Interpolated(frame) => frame
                .interval_bounds()
                .skip(1)
                .map(|b| b.range[0])
                .collect(),
            Representation::Shifted(frame) => frame.derivative_breaks(),
        }
    }

    /// Proven bounds on the frame's derivatives over the closed interval from `from` to `to`.
    pub fn bounds(&self, from: Umm, to: Umm) -> Option<FrameBounds> {
        if !(0. <= from.0 && from.0 <= to.0 && to.0 <= self.path().geometry.span()) {
            return None;
        }
        match &self.representation {
            Representation::Analytic(frame) => Some(frame.bounds),
            Representation::Interpolated(frame) => frame.bounds(from, to),
            Representation::Shifted(frame) => frame.bounds(from, to),
        }
    }

    /// A positive lower bound, over the closed interval from `from` to `to`, of the speed along the
    /// path's tangent of every point within `reach` of the origin in the plane of x and y, carried
    /// with the frame; a value not above zero where none is found. Pieces of the interval whose
    /// bound is not positive are halved, `halvings` times at most. `None` outside the path, or
    /// where the frame's values or bounds are not finite.
    pub fn speed_at_reach(&self, from: Umm, to: Umm, reach: f64, halvings: u32) -> Option<f64> {
        if !(from.0 <= to.0 && reach.is_finite()) {
            return None;
        }
        // The tangent's second derivative may jump where the path's third does, and a shifted
        // frame's origin where its pieces join.
        let breaks = match self.shift() {
            Some(_) => self.derivative_breaks(),
            None => self
                .path()
                .geometry
                .derivative_breaks()
                .into_iter()
                .filter(|&(_, continuity)| continuity < 3)
                .map(|(u, _)| u)
                .collect(),
        };
        let ends = std::iter::once(from)
            .chain(breaks.into_iter().filter(|u| from.0 < u.0 && u.0 < to.0))
            .chain(std::iter::once(to))
            .collect::<Vec<_>>();
        ends.windows(2).try_fold(f64::INFINITY, |least, piece| {
            // A piece whose bound is not positive makes the interval's not positive.
            if least <= 0. {
                return Some(least);
            }
            let speed = self.speed_at_reach_within(piece[0], piece[1], reach, halvings)?;
            Some(least.min(speed))
        })
    }

    /// [`Self::speed_at_reach`] over an interval where the tangent's second derivative and the
    /// origin's are continuous.
    fn speed_at_reach_within(&self, from: Umm, to: Umm, reach: f64, halvings: u32) -> Option<f64> {
        let bounds = self.bounds(from, to)?;
        let half = (to.0 - from.0) / 2.;
        let middle = Umm(from.0 + half);
        let at = self.derivatives::<3>(middle)?;
        let [_, velocity, acceleration] = at.origin;
        let [tangent, turn, turn_rate] = at.axes[2];
        let [speed_bound, second_bound, third_bound] = bounds.origin;
        let [t1, t2, t3] = bounds.axes[2];
        // A point O + X a + Y b moves along T at g = O'·T - (X a + Y b)·T' >= O'·T - reach |T'|,
        // as X'·T = -X·T' and Y'·T = -Y·T'. With P = O'·T, P' = O''·T + O'·T' and
        // P'' = O'''·T + 2 O''·T' + O'·T''; unless the frame is shifted, O' = |O'| T, so O'·T' = 0
        // throughout and P'' = O'''·T + O''·T'.
        let (slope, bend) = match self.shift() {
            Some(_) => (
                second_bound + speed_bound * t1,
                third_bound + 2. * second_bound * t1 + speed_bound * t2,
            ),
            None => (second_bound, third_bound + second_bound * t1),
        };
        // Rounding of the values at the middle, carried across the piece.
        let rounding = rounding::of(speed_bound + slope * half + reach * (t1 + t2 * half));
        // Over the piece, g is at least: the least speed less the most turning; its value at the
        // middle less half the width times a bound on |g'|; and, at s from the middle,
        // P + P' s - reach |T' + T'' s| less s²/2 times bounds on |P''| and reach |T'''|. That
        // last is concave in s, so it is least at an end.
        let direct = bounds.minimum_speed - reach * t1;
        let first = velocity.dot(tangent) - reach * turn.length() - half * (slope + reach * t2);
        let along = |s: f64| {
            velocity.dot(tangent) + (acceleration.dot(tangent) + velocity.dot(turn)) * s
                - reach * (turn + turn_rate * s).length()
        };
        let second = along(-half).min(along(half)) - half * half / 2. * (bend + reach * t3);
        let speed = direct.max(first - rounding).max(second - rounding);
        if !speed.is_finite() {
            return None;
        }
        if speed > 0. || halvings == 0 || !(from.0 < middle.0 && middle.0 < to.0) {
            return Some(speed);
        }
        let low = self.speed_at_reach_within(from, middle, reach, halvings - 1)?;
        if low <= 0. {
            return Some(low);
        }
        let high = self.speed_at_reach_within(middle, to, reach, halvings - 1)?;
        Some(low.min(high))
    }

    /// The origin and axes at `u` with up to their second derivatives; `None` for higher orders
    /// and outside the path.
    pub fn derivatives<const COUNT: usize>(&self, u: Umm) -> Option<FrameDerivatives<COUNT>> {
        if COUNT > FRAME_ORDERS {
            return None;
        }
        self.derivatives_to_third(u)
    }

    /// [`Self::derivatives`] with up to their third derivatives.
    pub(in crate::geometry) fn derivatives_to_third<const COUNT: usize>(
        &self,
        u: Umm,
    ) -> Option<FrameDerivatives<COUNT>> {
        if !(0. ..=self.path().geometry.span()).contains(&u.0) {
            return None;
        }
        match &self.representation {
            Representation::Analytic(frame) => frame.derivatives(u),
            Representation::Interpolated(frame) => frame.derivatives_to_third(u),
            Representation::Shifted(frame) => frame.derivatives(u),
        }
    }
}

impl Depth for SweepFrame {
    fn depth(&self) -> u8 {
        match &self.representation {
            Representation::Shifted(frame) => frame.depth(),
            _ => self.path().depth().saturating_add(1),
        }
    }
}

/// An immutable frame along a circular arc or constant-pitch circular helix.
#[derive(Clone, Debug)]
struct AnalyticFrame {
    path: Placed<Curve<Vector3>>,
    curve: Sinusoid<Vector3>,
    normal: [Vector3; 3],
    binormal: [Vector3; 3],
    tangent: [Vector3; 3],
    roll: f64,
    roll_rate: f64,
    mode: FrameMode,
    /// As given to [`SweepFrame::analytic`].
    initial_x: Vector3,
    bounds: FrameBounds,
}

impl AnalyticFrame {
    fn analytic(
        path: Placed<Curve<Vector3>>,
        initial_x: Vector3,
        mode: FrameMode,
    ) -> Result<Self, GeometryError> {
        let depth = path.depth().saturating_add(1);
        if depth > crate::geometry::MAX_DEPTH {
            return Err(GeometryError::Depth(depth));
        }
        let curve = match path.as_geometry() {
            Curve::Circle(_) | Curve::Sinusoid(_) => {
                path.geometry.sinusoid().ok_or(GeometryError::Coefficient)?
            }
            _ => return Err(GeometryError::UnsupportedCurve),
        };
        let speed = curve
            .constant_speed()
            .ok_or(GeometryError::UnsupportedCurve)?;
        let radius = curve.a().length();
        let angular_speed = curve.omega() * radius;
        let curvature = (angular_speed / speed) * (curve.omega() / speed);
        if !(speed.is_finite()
            && speed > 0.
            && radius.is_finite()
            && radius > 0.
            && curvature.is_finite()
            && curvature > 0.)
        {
            return Err(GeometryError::UndefinedFrame);
        }
        if !initial_x.is_finite() {
            return Err(GeometryError::Coefficient);
        }
        let a = curve.a() / radius;
        let b = curve.b() / radius;
        let drift = curve.d() / speed;
        let turning = angular_speed / speed;
        let normal = [Vector3::ZERO, -a, -b];
        let binormal = [a.cross(b) * turning, a.cross(drift), b.cross(drift)];
        let tangent = [drift, b * turning, -a * turning];
        let first_x = path.isometry.rotation().inverse()
            * initial_x
                .try_normalize_over(f64::MIN_POSITIVE)
                .ok_or(GeometryError::ZeroAxis)?;
        let first_tangent = tangent[0] + tangent[1];
        let first_x = (first_x - first_tangent * first_tangent.dot(first_x))
            .try_normalize_over(rounding::of(1.))
            .ok_or(GeometryError::ParallelAxes)?;
        let roll = golf_spaces::real::atan2(
            first_x.dot(binormal[0] + binormal[1]),
            first_x.dot(normal[1]),
        );
        let roll_rate = match mode {
            FrameMode::Frenet => 0.,
            // Cancelling torsion leaves each transverse axis's derivative parallel to the tangent.
            FrameMode::RotationMinimizing => -curve.omega() * drift.dot(a.cross(b)),
        };
        let frequency = curve.omega() + roll_rate.abs();
        let bounds = FrameBounds {
            minimum_speed: speed,
            origin: [
                speed,
                angular_speed * curve.omega(),
                angular_speed * curve.omega().powi(2),
            ],
            axes: [
                [frequency, frequency.powi(2), frequency.powi(3)],
                [frequency, frequency.powi(2), frequency.powi(3)],
                [
                    turning * curve.omega(),
                    turning * curve.omega().powi(2),
                    turning * curve.omega().powi(3),
                ],
            ],
        };
        let frame = Self {
            path,
            curve,
            normal,
            binormal,
            tangent,
            roll,
            roll_rate,
            mode,
            initial_x,
            bounds,
        };
        // The furthest the origin goes and the largest angles reached are finite over the path.
        let origin_bound = curve.d().length() * curve.span()
            + 2. * radius
            + frame.path.isometry.translation().length();
        let derivative_bound = angular_speed * curve.omega();
        if !((SECOND_DERIVATIVE_SUMS * frequency.powi(2)).is_finite()
            && (frequency * curve.span()).is_finite()
            && origin_bound.is_finite()
            && derivative_bound.is_finite())
        {
            return Err(GeometryError::Coefficient);
        }
        Ok(frame)
    }

    fn point_path(&self, offset: Vector2) -> Option<(Sinusoid<Vector3>, Rigid<Isometry3>)> {
        if self.roll_rate != 0. {
            return None;
        }
        let (sin, cos) = golf_spaces::real::sin_cos(self.roll);
        let along_normal = offset.x * cos - offset.y * sin;
        let along_binormal = offset.x * sin + offset.y * cos;
        let carried = |k: usize| self.normal[k] * along_normal + self.binormal[k] * along_binormal;
        // The normal and binormal turn about the path's axis as `a` and `b` do, so the point's `b`
        // is its `a` turned a quarter turn about the axis, and its steady part is along the axis.
        let a = self.curve.a() + carried(1);
        let axis = self.curve.a().cross(self.curve.b());
        let radius = a.length();
        let lift = self.curve.d().dot(axis) / axis.length();
        let wave = Sinusoid::new(
            Vector3::new(0., 0., lift),
            Vector3::new(radius, 0., 0.),
            Vector3::new(0., radius, 0.),
            self.curve.omega(),
            self.curve.span(),
        )
        .ok()?;
        let placed =
            Rigid::new(crate::geometry::isometry_from_axes(carried(0), axis, a).ok()?).ok()?;
        Some((wave, self.path.isometry.compose(placed).ok()?))
    }

    fn derivatives<const COUNT: usize>(&self, u: Umm) -> Option<FrameDerivatives<COUNT>> {
        if COUNT > THIRD_ORDERS {
            return None;
        }
        let (sin, cos) = golf_spaces::real::sin_cos(self.curve.omega() * u.0);
        let wave = |coefficients: [Vector3; 3]| -> [Vector3; COUNT] {
            let [constant, mut a, mut b] = coefficients;
            std::array::from_fn(|order| {
                let value = a * cos + b * sin;
                (a, b) = (b * self.curve.omega(), -a * self.curve.omega());
                value + if order == 0 { constant } else { Vector3::ZERO }
            })
        };
        let path = self.curve.derivatives::<COUNT>(u);
        let origin = std::array::from_fn(|order| match order {
            0 => self.path.isometry * path[0],
            _ => self.path.isometry.rotation() * path[order],
        });
        let normal = wave(self.normal);
        let binormal = wave(self.binormal);
        let tangent = wave(self.tangent);
        let roll = sin_cos_derivatives::<COUNT>(self.roll + self.roll_rate * u.0, self.roll_rate);
        let transverse = |y: bool| {
            std::array::from_fn(|order| {
                let value = (0..=order)
                    .map(|k| {
                        let [sin, cos] = roll[order - k];
                        let factor = BINOMIAL[order][k];
                        match y {
                            false => (normal[k] * cos + binormal[k] * sin) * factor,
                            true => (binormal[k] * cos - normal[k] * sin) * factor,
                        }
                    })
                    .sum::<Vector3>();
                self.path.isometry.rotation() * value
            })
        };
        Some(FrameDerivatives {
            origin,
            axes: [
                transverse(false),
                transverse(true),
                tangent.map(|d| self.path.isometry.rotation() * d),
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;

    use super::*;

    #[test]
    fn a_path_rotation_received_is_normalised() {
        let digits = (core::f64::consts::FRAC_1_SQRT_2 * 1e7).round() / 1e7;
        for rotation in [
            Rotation3::from_xyzw(0., 0., 0., 1. + 0.5e-12),
            Rotation3::from_xyzw(0., 0., 0., 1. + 2e-12),
            Rotation3::from_xyzw(0., 0., digits, digits),
        ] {
            let placement = Isometry3::from_parts(Vector3::ZERO, rotation);
            let path = Placed::new(
                crate::geometry::Circle::new(1., 1.)
                    .expect("unit arc")
                    .into(),
                golf_spaces::Rigid::new(placement).expect("valid test placement"),
            );
            let frame = SweepFrame::analytic(path, Vector3::Z, FrameMode::Frenet)
                .expect("a rotation within glam's allowance is accepted");
            assert!(golf_spaces::is_rigid(*frame.path().isometry.raw()));
        }
    }

    #[test]
    fn a_point_carried_by_a_frenet_frame_along_a_helix_follows_a_circular_helix() {
        /// Rounding in the frame's and the helix's evaluation of points about 20 from the
        /// origin.
        const POINT_ROUNDING: f64 = 1e-12 * 64.;
        let placement = Isometry3::from_parts(
            Vector3::new(3., -2., 5.),
            Rotation3::from_axis_angle(Vector3::new(1., 2., 2.).normalize(), 0.7),
        );
        let place = golf_spaces::Rigid::new(placement).expect("a rigid placement");
        for turns in [1.5, -1.5] {
            let helix = Sinusoid::helix(10., 30., turns).expect("a helix");
            let path = Placed::new(Curve::Sinusoid(helix), place);
            let frenet =
                SweepFrame::analytic(path.clone(), Vector3::new(0.3, 1., 0.2), FrameMode::Frenet)
                    .expect("a Frenet frame along a helix");
            for offset in [
                Vector2::new(1., 1.),
                Vector2::new(-1., 0.5),
                Vector2::new(0., -2.),
            ] {
                let (wave, placed) = frenet.point_path(offset).expect("a helix");
                assert!(wave.constant_speed().is_some(), "{wave:?}");
                for i in 0..=16 {
                    let u = Umm(helix.span() * f64::from(i) / 16.);
                    let at = frenet.derivatives::<1>(u).expect("a frame");
                    let carried =
                        at.origin[0] + at.axes[0][0] * offset.x + at.axes[1][0] * offset.y;
                    let found = placed * wave.point(u);
                    assert!(
                        (found - carried).length() <= POINT_ROUNDING,
                        "{turns} turns, {offset:?} at {u:?}: {found:?} against {carried:?}"
                    );
                }
            }
            let turning = SweepFrame::analytic(path, Vector3::Z, FrameMode::RotationMinimizing)
                .expect("a rotation-minimising frame along a helix");
            assert!(turning.point_path(Vector2::new(1., 1.)).is_none());
        }
    }

    #[test]
    fn the_speed_at_a_reach_is_positive_only_within_the_least_radius_of_curvature() {
        /// Samples of the curvature and of the speed at the reach.
        const SAMPLES: u32 = 4096;
        /// The most halvings asked for.
        const HALVINGS: u32 = 16;
        /// The share of the least radius of curvature at which the speed is shown positive.
        const WITHIN: f64 = 0.98;
        /// The share of the sampled least radius of curvature past which the speed is negative
        /// somewhere: the sampled least radius is at least the true one.
        const PAST: f64 = 1.01;
        // A plane cubic whose speed runs from 12 to 22, so that its acceleration has a large part
        // along its tangent, with a frame of eight pieces.
        let path = crate::geometry::NurbsCurve::new(
            crate::nurbs::Spline::bezier(vec![
                golf_spaces::Point3::new(0., 0., 0.),
                golf_spaces::Point3::new(4., 0., 0.),
                golf_spaces::Point3::new(10., 1., 0.),
                golf_spaces::Point3::new(12., 8., 0.),
            ])
            .expect("a regular cubic"),
        )
        .expect("zero start parameter");
        let path = Placed::new(Curve::Nurbs(path), golf_spaces::Rigid::IDENTITY);
        let span = path.geometry.span();
        let samples = (0..=8)
            .map(|i| (Umm(span * f64::from(i) / 8.), Vector3::Z))
            .collect::<Vec<_>>();
        let frame =
            SweepFrame::interpolated(HermiteFrame::new(path, &samples).expect("a plane frame"));
        let at = |i: u32| {
            frame
                .derivatives::<2>(Umm(span * f64::from(i) / f64::from(SAMPLES)))
                .expect("inside the path")
        };
        let least_radius = (0..=SAMPLES)
            .map(|i| {
                let at = at(i);
                at.origin[1].length() / at.axes[2][1].length()
            })
            .fold(f64::INFINITY, f64::min);
        let bound = |share: f64| {
            frame
                .speed_at_reach(Umm(0.), Umm(span), share * least_radius, HALVINGS)
                .expect("finite bounds")
        };
        // A little within the least radius the bound is positive, and below the speed at the
        // reach everywhere.
        let within = bound(WITHIN);
        assert!(within > 0., "{within}");
        for i in 0..=SAMPLES {
            let at = at(i);
            let reach = WITHIN * least_radius;
            let speed = at.origin[1].dot(at.axes[2][0]) - reach * at.axes[2][1].length();
            assert!(within <= speed, "at {i}: {within} above {speed}");
        }
        let past = bound(PAST);
        assert!(past <= 0., "{past}");
    }

    #[test]
    fn third_derivatives_agree_with_differences_and_stay_within_their_bounds() {
        /// The step of the central differences of the second derivatives.
        const STEP: f64 = 1e-5;
        /// How far a third derivative may be from the central difference of the second ones,
        /// relative to its size: the fifth derivative's term in the step squared, and rounding
        /// over the step.
        const DIFFERENCED_THIRD: f64 = 1e-5;
        /// Rounding in the derivatives against their bounds.
        const BOUND_ROUNDING: f64 = 1e-10;
        let helix = Sinusoid::helix(3., 2., 1.5).expect("a helix");
        let analytic = SweepFrame::analytic(
            Placed::new(Curve::from(helix), golf_spaces::Rigid::IDENTITY),
            Vector3::new(1., 0., 0.3),
            FrameMode::RotationMinimizing,
        )
        .expect("a helix has a frame");
        let knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false)
                .expect("two cubic spans");
        let points = vec![
            golf_spaces::Point3::new(0., 1., 0.),
            golf_spaces::Point3::new(1., 0., 0.5),
            golf_spaces::Point3::new(3., 0., 0.),
            golf_spaces::Point3::new(5., 1., -0.5),
            golf_spaces::Point3::new(6., 0., 0.),
        ];
        let path = crate::geometry::NurbsCurve::new(
            crate::nurbs::Spline::new(knots, points, Some(vec![1., 0.9, 1.1, 1., 1.]))
                .expect("positive weights"),
        )
        .expect("a path");
        let samples = (0..=32)
            .map(|i| (Umm(i as f64 / 16.), Vector3::new(0.3, 0.2, 1.)))
            .collect::<Vec<_>>();
        let interpolated = SweepFrame::interpolated(
            HermiteFrame::new(
                Placed::new(Curve::Nurbs(path), golf_spaces::Rigid::IDENTITY),
                &samples,
            )
            .expect("a frame"),
        );
        let offset = crate::geometry::Pcurve::new(
            Curve::Nurbs(
                crate::geometry::NurbsCurve::new(
                    crate::nurbs::Spline::new(
                        crate::nurbs::KnotVector::new(
                            vec![0., 0., 0., 0., 1., 2., 2., 2., 2.],
                            3,
                            false,
                        )
                        .expect("two cubic spans"),
                        vec![
                            golf_spaces::Point2::new(0.2, 0.),
                            golf_spaces::Point2::new(0.5, -0.3),
                            golf_spaces::Point2::new(-0.1, 0.4),
                            golf_spaces::Point2::new(0.3, 0.6),
                            golf_spaces::Point2::new(0., -0.2),
                        ],
                        None,
                    )
                    .expect("an offset"),
                )
                .expect("a valid domain"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let shifted = SweepFrame::shifted(interpolated.clone(), offset).expect("a shifted frame");
        for frame in [analytic, interpolated, shifted] {
            let span = frame.path().geometry.span();
            let breaks = frame.derivative_breaks();
            let steps = 64;
            for i in 0..steps {
                let u = span * (i as f64 + 0.5) / steps as f64;
                let bounds = frame.bounds(Umm(u), Umm(u)).expect("inside the path");
                // The difference is taken within one piece of the frame.
                if breaks.iter().any(|b| (b.0 - u).abs() <= STEP) {
                    continue;
                }
                let at = frame
                    .derivatives_to_third::<4>(Umm(u))
                    .expect("third derivatives");
                let second = |du: f64| {
                    frame
                        .derivatives::<3>(Umm(u + du))
                        .expect("second derivatives")
                };
                let (ahead, behind) = (second(STEP), second(-STEP));
                let differenced = |a: Vector3, b: Vector3| (a - b) / (2. * STEP);
                let pairs =
                    std::iter::once((at.origin[3], differenced(ahead.origin[2], behind.origin[2])))
                        .chain((0..3).map(|k| {
                            (
                                at.axes[k][3],
                                differenced(ahead.axes[k][2], behind.axes[k][2]),
                            )
                        }));
                for (exact, differenced) in pairs {
                    assert!(
                        (exact - differenced).length() <= DIFFERENCED_THIRD * (1. + exact.length()),
                        "at {u}: {exact:?} against {differenced:?}"
                    );
                }
                assert!(at.origin[3].length() <= bounds.origin[2] + BOUND_ROUNDING);
                for k in 0..3 {
                    assert!(
                        at.axes[k][3].length() <= bounds.axes[k][2] + BOUND_ROUNDING,
                        "axis {k} at {u}: {} above {}",
                        at.axes[k][3].length(),
                        bounds.axes[k][2]
                    );
                }
            }
        }
    }
}
