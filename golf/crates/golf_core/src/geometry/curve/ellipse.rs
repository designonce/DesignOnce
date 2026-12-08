/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

use golf_spaces::Coords;
use golf_spaces::real;

use super::planar;
use super::wrap;
use super::xy;
use crate::geometry::GeometryError;
use crate::geometry::Umm;
use crate::geometry::error::positive_radius;
use crate::geometry::frame::placed_towards;

/// The most Newton steps a projection takes.
const MAX_STEPS: usize = 32;
/// The most times a Newton step that gets no nearer is halved.
const MAX_HALVINGS: usize = 30;

/// An arc of the ellipse `(x_radius cos θ, y_radius sin θ)` about the origin. `u` is the change
/// in `θ` from [`Self::start`], times [`Self::scale`].
///
/// Unlike a circle's, an arc's start cannot be turned onto the first axis by an isometry, as that
/// would also turn the ellipse's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipse {
    x_radius: f64,
    y_radius: f64,
    /// `θ` where the arc starts.
    start: f64,
    /// The span of the arc in `u`: positive where `θ` increases along it, and negative where it
    /// decreases.
    arc: f64,
}

impl Ellipse {
    /// The arc with radii `x_radius` and `y_radius`, in millimetres, from `θ = start`, in radians,
    /// for `arc` in `u`; a negative `arc` runs with `θ` decreasing.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::Radius`]: a radius is not positive and finite.
    /// - [`GeometryError::Angle`]: `start` is not finite.
    /// - [`GeometryError::Arc`]: `arc` is zero or not finite.
    pub fn new(x_radius: f64, y_radius: f64, start: f64, arc: f64) -> Result<Self, GeometryError> {
        if !start.is_finite() {
            return Err(GeometryError::Angle(start));
        }
        if !arc.is_finite() || arc == 0. {
            return Err(GeometryError::Arc(arc));
        }
        Ok(Self {
            x_radius: positive_radius(x_radius)?,
            y_radius: positive_radius(y_radius)?,
            start,
            arc,
        })
    }

    /// The whole ellipse, from the first axis towards the second.
    pub fn full(x_radius: f64, y_radius: f64) -> Result<Self, GeometryError> {
        Self::new(x_radius, y_radius, 0., TAU * (x_radius + y_radius) / 2.)
    }

    /// The arc about `centre` with its first radius along `x_axis` and its second towards
    /// `towards`, from `start` for `arc`, and the isometry that places it there. `start` and
    /// `arc` are as for [`Self::new`].
    pub fn from_centre<V: Coords>(
        centre: &V,
        x_axis: &V,
        towards: &V,
        radii: (f64, f64),
        start: f64,
        arc: f64,
    ) -> Result<(Self, V::Isometry), GeometryError> {
        let (isometry, turn) = placed_towards(centre, x_axis, Some(towards))?;
        // Where the second axis had to go the other way, `θ` is negated.
        let ellipse = Self::new(radii.0, radii.1, turn * start, turn * arc)?;
        Ok((ellipse, isometry))
    }

    /// `θ` where the arc starts, in radians.
    pub fn start(&self) -> f64 {
        self.start
    }

    /// The radius along the first axis, in millimetres.
    pub fn x_radius(&self) -> f64 {
        self.x_radius
    }

    /// The radius along the second axis, in millimetres.
    pub fn y_radius(&self) -> f64 {
        self.y_radius
    }

    /// The span of the arc in `u`: negative where `θ` decreases along it.
    pub fn arc(&self) -> f64 {
        self.arc
    }

    /// The mean of the radii: `u` per radian of `θ`.
    pub fn scale(&self) -> f64 {
        (self.x_radius + self.y_radius) / 2.
    }

    /// The span of the arc in `u`, always positive: the range of `u` is `[0, span]`.
    pub fn span(&self) -> f64 {
        self.arc.abs()
    }

    /// The span in `u` of the whole ellipse: `u` repeats after it.
    pub fn period(&self) -> f64 {
        TAU * self.scale()
    }

    /// `θ` at `u`.
    pub(in crate::geometry) fn angle(&self, u: Umm) -> f64 {
        self.start + self.arc.signum() * u.0 / self.scale()
    }

    /// The point at `u`.
    pub fn point<V: Coords>(&self, u: Umm) -> V {
        let (sin, cos) = real::sin_cos(self.angle(u));
        planar::<V>(self.x_radius * cos, self.y_radius * sin)
    }

    /// The derivative of the point by `u` at `u`. Its length is not 1 unless the radii are equal.
    pub fn tangent<V: Coords>(&self, u: Umm) -> V {
        let (sin, cos) = real::sin_cos(self.angle(u));
        planar::<V>(-self.x_radius * sin, self.y_radius * cos) * (self.arc.signum() / self.scale())
    }

    /// A parameter where the ellipse is nearest `p`, by Newton steps from `seed` and from the
    /// hint, taking the nearer: near the hint where there is one, and otherwise in `[0, period)`.
    pub(super) fn project<V: Coords>(&self, p: &V, hint: Option<Umm>, seed: Umm) -> Umm {
        let (a, b) = (self.x_radius, self.y_radius);
        let (px, py) = xy(p);
        let at = |theta: f64| {
            let (sin, cos) = real::sin_cos(theta);
            (a * cos - px, b * sin - py, -a * sin, b * cos)
        };
        let distance = |theta: f64| {
            let (dx, dy, _, _) = at(theta);
            dx * dx + dy * dy
        };
        let newton = |mut theta: f64| {
            for _ in 0..MAX_STEPS {
                let (dx, dy, tx, ty) = at(theta);
                // f is the derivative of half the squared distance; the second derivative of the
                // point is minus the point itself, which gives f'.
                let f = dx * tx + dy * ty;
                let full = tx * tx + ty * ty - dx * (dx + px) - dy * (dy + py);
                // Where the distance curves down, the full step heads for a farthest point, so the
                // step without the curvature term is taken instead.
                let df = if full > 0. { full } else { tx * tx + ty * ty };
                if df <= 0. {
                    break;
                }
                let mut step = f / df;
                // A step that gets no nearer is halved until it does.
                let before = dx * dx + dy * dy;
                for _ in 0..MAX_HALVINGS {
                    if distance(theta - step) <= before {
                        break;
                    }
                    step /= 2.;
                }
                theta -= step;
                if step.abs() <= 1e-15 * (1. + theta.abs()) {
                    break;
                }
            }
            theta
        };
        let seeded = newton(self.angle(seed));
        // From a hint, Newton can stop at a farthest point or reach the farther of two nearest
        // points, so the result from the seed is used where it is nearer.
        let theta = match hint.map(|hint| newton(self.angle(hint))) {
            Some(hinted) if distance(hinted) <= distance(seeded) => hinted,
            _ => seeded,
        };
        let u = self.arc.signum() * (theta - self.start) * self.scale();
        match hint {
            Some(_) => Umm(u),
            None => Umm(wrap(u, self.period())),
        }
    }
}
