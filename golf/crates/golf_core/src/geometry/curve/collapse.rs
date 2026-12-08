/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;

use golf_spaces::Coords;
use golf_spaces::Pose;
use golf_spaces::real;
use golf_spaces::rounding;

use super::Circle;
use super::Curve;
use super::Line;
use crate::geometry::Umm;

/// The share of a tolerance a collapse to a simpler kind may use.
const SHARE: f64 = 0.1;
/// Points of an ellipse at which its distance from the circle it collapses to is measured.
const COLLAPSE_SAMPLES: usize = 1024;
/// The share of the distance measured added for what the samples miss.
const COLLAPSE_MARGIN: f64 = 1e-3;

impl<V: Coords> Curve<V> {
    /// A simpler kind of curve within a tenth of `tolerance` of this one: an arc so
    /// flat it is a line, or an ellipse so round it is a circle. With the isometry from the simpler
    /// curve's standard position to this curve's, and how far apart the two are. `None` where
    /// there is no simpler kind close enough.
    pub fn collapsed(&self, tolerance: f64) -> Option<(Curve<V>, V::Isometry, f64)> {
        let limit = SHARE * tolerance;
        match self {
            Curve::Circle(c) => {
                let angle = c.span() / c.radius();
                if angle >= PI {
                    return None;
                }
                let sag = c.radius() * (1. - real::cos(angle / 2.));
                (sag <= limit).then(|| {
                    let (start, end) = (self.point(Umm(0.)), self.point(Umm(c.span())));
                    Line::between(&start, &end)
                        .ok()
                        .map(|(line, placed)| (Curve::Line(line), placed, sag))
                })?
            }
            Curve::Ellipse(e) => {
                // The ellipse is at least half the difference of its radii from any circle, so
                // none closer than that is within the share.
                if (e.x_radius() - e.y_radius()).abs() / 2. > limit {
                    return None;
                }
                let span = e.span();
                let closed = rounding::is_whole_period(0., span, e.period());
                // A whole ellipse starts and ends at one point, so its first half fixes the circle.
                let reach = if closed { span / 2. } else { span };
                let [start, middle, end] = [0., reach / 2., reach].map(|u| self.point(Umm(u)));
                let (circle, placed): (Circle, V::Isometry) =
                    Circle::through(&start, &middle, &end).ok()?;
                let circle = match closed {
                    true => Circle::new(circle.radius(), circle.arc().signum() * circle.period())
                        .ok()?,
                    false => circle,
                };
                // How far the ellipse is from the circle built through three of its points,
                // measured along it. Their difference turns at most twice a turn, so samples this
                // close miss less than a thousandth of the largest.
                let centre = placed.transform_point(V::ZERO);
                let apart = (0..=COLLAPSE_SAMPLES)
                    .map(|k| {
                        let p = self.point(Umm(span * k as f64 / COLLAPSE_SAMPLES as f64));
                        ((p - centre).length() - circle.radius()).abs()
                    })
                    .fold(0., f64::max)
                    * (1. + COLLAPSE_MARGIN);
                (apart <= limit).then_some((Curve::Circle(circle), placed, apart))
            }
            _ => None,
        }
    }
}
