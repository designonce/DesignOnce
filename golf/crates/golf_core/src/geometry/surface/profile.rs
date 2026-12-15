/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Vector2;
use golf_spaces::rounding;

use crate::geometry::Curve;
use crate::geometry::Depth;
use crate::geometry::GeometryError;
use crate::geometry::Pcurve;
use crate::geometry::Umm;

/// The most intervals halved when bounding a profile's speed from below.
const MAX_PROFILE_INTERVALS: usize = 16384;
/// Rounding allowed in the lower bound on the speed, relative to the upper bound.
const SPEED_ROUNDING: f64 = 64. * f64::EPSILON;

/// Proven bounds on a line, circle, ellipse or NURBS profile's speed and `|C''|`, and what gives
/// its least speed.
#[derive(Clone, Copy, Debug)]
pub(super) struct ProfileBounds {
    pub speed: f64,
    pub second: f64,
    pub slowest: Slowest,
}

/// Where a profile's least speed comes from.
#[derive(Clone, Copy, Debug)]
pub(super) enum Slowest {
    /// The least speed, from a closed form.
    Known(f64),
    /// A NURBS profile, searched for its least speed with this rounding allowed in each speed.
    Searched { allowance: f64 },
}

impl ProfileBounds {
    /// [`UnsupportedCurve`](GeometryError::UnsupportedCurve) for other kinds of profile, and
    /// [`Start`](GeometryError::Start) for a shifted profile.
    pub fn new(profile: &Pcurve) -> Result<Self, GeometryError> {
        if profile.origin() != 0. {
            return Err(GeometryError::Start(profile.origin()));
        }
        let depth = profile.curve().depth().saturating_add(1);
        if depth > crate::geometry::MAX_DEPTH {
            return Err(GeometryError::Depth(depth));
        }
        let (speed, second, slowest) = match profile.curve() {
            Curve::Line(_) => (1., 0., Slowest::Known(1.)),
            Curve::Circle(c) => (1., 1. / c.radius(), Slowest::Known(1.)),
            Curve::Ellipse(e) => {
                let radius = e.x_radius().max(e.y_radius());
                (
                    radius / e.scale(),
                    radius / e.scale().powi(2),
                    Slowest::Known(e.x_radius().min(e.y_radius()) / e.scale()),
                )
            }
            Curve::Nurbs(n) => {
                let [speed, second] = n.spline().bezier_segments().iter().try_fold(
                    [0f64; 2],
                    |[speed, second], span| {
                        let [_, first, bend] = span
                            .derivative_bounds::<3>()
                            .ok_or(GeometryError::Coefficient)?;
                        Ok::<_, GeometryError>([speed.max(first), second.max(bend)])
                    },
                )?;
                (
                    speed,
                    second,
                    Slowest::Searched {
                        allowance: speed_allowance(n.spline(), speed),
                    },
                )
            }
            _ => return Err(GeometryError::UnsupportedCurve),
        };
        if !(speed.is_finite() && second.is_finite() && speed > 0.) {
            return Err(GeometryError::Coefficient);
        }
        Ok(Self {
            speed,
            second,
            slowest,
        })
    }

    /// A proven lower bound on the profile's speed;
    /// [`SweepRegularity`](GeometryError::SweepRegularity) where none positive is found.
    pub fn minimum_speed(&self, profile: &Pcurve) -> Result<f64, GeometryError> {
        let allowance = match self.slowest {
            Slowest::Known(speed) => return Ok(speed),
            Slowest::Searched { allowance } => allowance,
        };
        if allowance >= self.speed || !allowance.is_finite() {
            return Err(GeometryError::SweepRegularity);
        }
        let mut pending = vec![(0., profile.span())];
        let mut minimum = f64::INFINITY;
        for _ in 0..MAX_PROFILE_INTERVALS {
            let Some((from, to)) = pending.pop() else {
                break;
            };
            let middle = from + (to - from) / 2.;
            let speed = profile.tangent(Umm(middle)).length()
                - self.second * ((to - from) / 2.)
                - allowance;
            if speed.is_finite() && speed > 0. {
                minimum = minimum.min(speed);
            } else if from < middle && middle < to {
                pending.extend([(middle, to), (from, middle)]);
            } else {
                return Err(GeometryError::SweepRegularity);
            }
        }
        match pending.is_empty() {
            true => Ok(minimum),
            false => Err(GeometryError::SweepRegularity),
        }
    }
}

/// `profile` with a circle or ellipse that goes once round, to rounding, made exactly whole, so
/// that it wraps at its period.
pub(super) fn whole_closed(profile: Pcurve) -> Result<Pcurve, GeometryError> {
    let whole =
        |period: f64| period.is_finite() && rounding::params_equal(period, profile.span(), period);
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
        _ => return Ok(profile),
    };
    Ok(Pcurve::new(curve, profile.isometry()))
}

/// The period of a profile that is a whole circle or ellipse; `None` for others.
pub(super) fn whole_period(profile: &Pcurve) -> Option<f64> {
    match profile.curve() {
        Curve::Circle(_) | Curve::Ellipse(_) => {
            profile.curve().period().filter(|&p| p == profile.span())
        }
        _ => None,
    }
}

/// The rounding in a speed of `curve` computed from its derivative, where `speed` bounds its speed.
fn speed_allowance(curve: &crate::nurbs::Spline<Vector2>, speed: f64) -> f64 {
    let knots = curve.knots();
    let width = knots
        .spans()
        .map(|i| knots.knots()[i + 1] - knots.knots()[i])
        .fold(f64::INFINITY, f64::min);
    let (low, high) = curve
        .homogeneous()
        .iter()
        .fold((f64::INFINITY, 0f64), |(lo, hi), p| {
            (lo.min(p.weight), hi.max(p.weight))
        });
    // Each derivative basis term scales as degree / width. For a rational curve the
    // subtraction (A' - C w') / w also carries the error in C = A / w.
    let term = rounding::size_of(curve.control_points())
        * (high / low).powi(2)
        * (curve.degree() as f64 / width);
    SPEED_ROUNDING * speed + rounding::over(curve.degree() + 1, term)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use golf_spaces::Isometry2;
    use golf_spaces::Point2;
    use golf_spaces::Vector3;

    use super::*;
    use crate::geometry::Circle;
    use crate::geometry::FrameMode;
    use crate::geometry::NurbsCurve;
    use crate::geometry::Placed;
    use crate::geometry::Sweep;
    use crate::geometry::SweepFrame;

    #[test]
    fn a_sweep_needs_profile_speed_above_derivative_rounding() {
        const OFFSET: f64 = 1e12;
        let arc = Circle::new(10., 1.).expect("a circular arc");
        let frame = Arc::new(
            SweepFrame::analytic(
                Placed::new(arc.into(), golf_spaces::Rigid::IDENTITY),
                Vector3::Z,
                FrameMode::RotationMinimizing,
            )
            .expect("a circle has an analytic frame"),
        );
        let sweep = |length| {
            let line = crate::nurbs::Spline::bezier(vec![
                Point2::new(OFFSET, 0.),
                Point2::new(OFFSET + length, 0.),
            ])
            .expect("two control points");
            let profile = Pcurve::new(
                Curve::Nurbs(NurbsCurve::new(line).expect("a unit parameter span")),
                golf_spaces::Rigid::new(Isometry2::translation(-OFFSET, 0.))
                    .expect("valid test placement"),
            );
            Sweep::new(profile, frame.clone(), [Umm(0.), Umm(1.)])
        };
        assert!(matches!(sweep(1.), Err(GeometryError::SweepRegularity)));
        assert!(sweep(3.).is_ok());
    }
}
