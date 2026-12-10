/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! How far a curve is from a point, a line or a plane, and whether it is within a tolerance of
//! one.

use core::f64::consts::FRAC_PI_4;

use golf_spaces::Coords;
use golf_spaces::real;

use super::Curve;
use super::Sinusoid;
use super::Spiral;
use crate::geometry::Fit;
use crate::geometry::Flat;
use crate::geometry::GeometryError;
use crate::geometry::Umm;
use crate::nurbs::Homogeneous;
use crate::nurbs::bezier_split;

/// The share of a tolerance to which the distance compared with it is found.
const PRECISION_SHARE: f64 = 1e-3;
/// The share of a curve's size below which distances from it are rounding.
const ROUNDING: f64 = 1e-13;
/// The most times a piece of a curve is halved.
const MAX_HALVINGS: u32 = 40;
/// Points sampled along each Bézier span, or along the whole of any other curve, to fit to.
const SPAN_SAMPLES: usize = 8;
const CURVE_SAMPLES: usize = 64;

impl<V: Coords> Curve<V> {
    /// An upper bound on the largest distance of the curve from `flat`, at most `precision`, or
    /// rounding of the curve's size, above it, unless a piece was halved forty times. A mapped
    /// curve and a curve of coordinate maps are
    /// [`UnsupportedCurve`](GeometryError::UnsupportedCurve).
    pub fn deviation(&self, flat: &Flat<V>, precision: f64) -> Result<f64, GeometryError> {
        Ok(self
            .deviation_to(flat, precision, f64::INFINITY)?
            .unwrap_or(f64::INFINITY))
    }

    /// [`Self::deviation`], or `None` once a point of the curve is found further than `most` from
    /// `flat`.
    fn deviation_to(
        &self,
        flat: &Flat<V>,
        precision: f64,
        most: f64,
    ) -> Result<Option<f64>, GeometryError> {
        let pieces = self.pieces()?;
        let size = pieces
            .iter()
            .flat_map(Piece::hull)
            .map(|p| p.abs().max_element())
            .fold(0., f64::max);
        let precision = precision.max(ROUNDING * size);
        let mut lower = 0_f64;
        let mut upper = 0_f64;
        let mut stack = pieces.into_iter().map(|p| (p, 0)).collect::<Vec<_>>();
        while let Some((piece, halvings)) = stack.pop() {
            lower = piece
                .ends()
                .into_iter()
                .map(|p| flat.distance(p))
                .fold(lower, f64::max);
            if lower > most {
                return Ok(None);
            }
            let furthest = piece
                .hull()
                .into_iter()
                .map(|p| flat.distance(p))
                .fold(0., f64::max);
            if furthest <= lower {
                continue;
            }
            match furthest <= lower + precision || halvings >= MAX_HALVINGS {
                true => upper = upper.max(furthest),
                false => stack.extend(piece.halves().map(|half| (half, halvings + 1))),
            }
        }
        Ok(Some(upper.max(lower)))
    }

    /// The point in the middle of samples of the curve, where the curve is within `tolerance` of
    /// it; with [`Self::deviation`] to a thousandth of `tolerance`.
    pub fn point_within(&self, tolerance: f64) -> Result<Option<Fit<V>>, GeometryError> {
        let samples = self.samples()?;
        let middle = samples.iter().fold(V::ZERO, |sum, p| sum + *p) / samples.len() as f64;
        self.within(Some(Flat::Point(middle)), tolerance)
    }

    /// The line along which samples of the curve spread most ([`Flat::line_through`]), where the
    /// curve is within `tolerance` of it; with [`Self::deviation`] to a thousandth of `tolerance`.
    pub fn line_within(&self, tolerance: f64) -> Result<Option<Fit<V>>, GeometryError> {
        self.within(Flat::line_through(&self.samples()?), tolerance)
    }

    /// The plane across which samples of the curve spread least ([`Flat::plane_through`]), where
    /// the curve is within `tolerance` of it; with [`Self::deviation`] to a thousandth of
    /// `tolerance`.
    pub fn plane_within(&self, tolerance: f64) -> Result<Option<Fit<V>>, GeometryError> {
        self.within(Flat::plane_through(&self.samples()?), tolerance)
    }

    fn within(
        &self,
        flat: Option<Flat<V>>,
        tolerance: f64,
    ) -> Result<Option<Fit<V>>, GeometryError> {
        let Some(flat) = flat else {
            return Ok(None);
        };
        let deviation = self.deviation_to(&flat, PRECISION_SHARE * tolerance, tolerance)?;
        Ok(deviation
            .filter(|&deviation| deviation <= tolerance)
            .map(|deviation| Fit { flat, deviation }))
    }

    /// Points along the curve: equal steps along each Bézier span of a NURBS, the corners of a
    /// polyline, and equal steps along any other curve.
    fn samples(&self) -> Result<Vec<V>, GeometryError> {
        match self {
            Curve::Nurbs(n) => Ok(n
                .spline()
                .bezier_segments()
                .iter()
                .flat_map(|s| {
                    let (a, b) = s.domain;
                    (0..=SPAN_SAMPLES).map(move |k| a + (b - a) * k as f64 / SPAN_SAMPLES as f64)
                })
                .map(|t| n.spline().point(t))
                .collect()),
            Curve::Polyline(p) => Ok(p.points().to_vec()),
            Curve::Mapped(_) | Curve::Coordinates(_) => Err(GeometryError::UnsupportedCurve),
            _ => {
                let span = self.span();
                Ok((0..=CURVE_SAMPLES)
                    .map(|k| self.point(Umm(span * k as f64 / CURVE_SAMPLES as f64)))
                    .collect())
            }
        }
    }

    /// The curve cut into pieces each inside the hull of a few points.
    fn pieces(&self) -> Result<Vec<Piece<V>>, GeometryError> {
        match self {
            Curve::Nurbs(n) => Ok(n
                .spline()
                .bezier_segments()
                .into_iter()
                .map(|s| Piece::Bezier(s.points))
                .collect()),
            Curve::Polyline(p) => Ok(p
                .points()
                .windows(2)
                .map(|w| Piece::Segment(w[0], w[1]))
                .collect()),
            Curve::Mapped(_) | Curve::Coordinates(_) => Err(GeometryError::UnsupportedCurve),
            Curve::Spiral(spiral) => {
                let span = spiral.span();
                let parts = ((spiral.omega() * span / FRAC_PI_4).ceil() as usize).max(1);
                Ok((0..parts)
                    .map(|k| Piece::Spiral {
                        spiral: *spiral,
                        from: span * k as f64 / parts as f64,
                        to: span * (k + 1) as f64 / parts as f64,
                    })
                    .collect())
            }
            _ => {
                let wave = self.sinusoid().ok_or(GeometryError::UnsupportedCurve)?;
                // Parts that turn through at most an eighth of a turn.
                let span = wave.span();
                let parts = ((wave.omega() * span / FRAC_PI_4).ceil() as usize).max(1);
                Ok((0..parts)
                    .map(|k| Piece::Wave {
                        wave,
                        from: span * k as f64 / parts as f64,
                        to: span * (k + 1) as f64 / parts as f64,
                    })
                    .collect())
            }
        }
    }
}

/// A piece of a curve, which lies inside the hull of [`Piece::hull`]'s points and ends at
/// [`Piece::ends`].
enum Piece<V: Coords> {
    /// The Bézier curve of these control points, whose weights are positive.
    Bezier(Vec<Homogeneous<V>>),
    Segment(V, V),
    /// The sinusoid from `from` to `to`, which turns through less than a half turn.
    Wave {
        wave: Sinusoid<V>,
        from: f64,
        to: f64,
    },
    /// The spiral from `from` to `to`.
    Spiral {
        spiral: Spiral<V>,
        from: f64,
        to: f64,
    },
}

impl<V: Coords> Piece<V> {
    fn ends(&self) -> [V; 2] {
        match self {
            Piece::Bezier(points) => [points[0].point(), points[points.len() - 1].point()],
            Piece::Segment(a, b) => [*a, *b],
            Piece::Wave { wave, from, to } => [wave.point(Umm(*from)), wave.point(Umm(*to))],
            Piece::Spiral { spiral, from, to } => {
                [spiral.point(Umm(*from)), spiral.point(Umm(*to))]
            }
        }
    }

    fn hull(&self) -> Vec<V> {
        match self {
            Piece::Bezier(points) => points.iter().map(Homogeneous::point).collect(),
            Piece::Segment(a, b) => vec![*a, *b],
            Piece::Wave { wave, from, to } => {
                // The point is `d u` plus an arc of an ellipse, `a cos + b sin`. The arc is inside
                // the triangle of its ends and where their tangents meet, and `d u` is on the
                // segment between its ends, so the point is inside the hull of their sums.
                let swing = |u: f64| {
                    let (sin, cos) = real::sin_cos(wave.omega() * u);
                    wave.a() * cos + wave.b() * sin
                };
                let half = wave.omega() * (to - from) / 2.;
                let corner = swing((from + to) / 2.) / real::cos(half);
                [swing(*from), swing(*to), corner]
                    .into_iter()
                    .flat_map(|w| [wave.d() * *from + w, wave.d() * *to + w])
                    .collect()
            }
            Piece::Spiral { spiral, from, to } => {
                // The second derivative is `a·(−ω² cos) + b·(−ω² sin) + a1·(−ω² u cos − 2ω sin)
                // + b1·(−ω² u sin + 2ω cos)`. The piece's offset from its chord is minus the
                // integral of that against a kernel at least zero whose integral is at most the
                // width squared over eight, so it is a sum of the four vectors, each scaled by at
                // most its coefficient's bound times that. The hull lies in the spiral's own span.
                let omega = spiral.omega();
                let reach = from.abs().max(to.abs());
                let kernel = (to - from).powi(2) / 8.;
                let wave = omega * omega * kernel;
                let growth = (omega * omega * reach + 2. * omega) * kernel;
                let axes = [
                    spiral.a() * wave,
                    spiral.b() * wave,
                    spiral.a1() * growth,
                    spiral.b1() * growth,
                ];
                let ends = [spiral.point(Umm(*from)), spiral.point(Umm(*to))];
                (0..1_usize << axes.len())
                    .map(|corner| {
                        axes.iter().enumerate().fold(V::ZERO, |sum, (j, axis)| {
                            match corner >> j & 1 == 1 {
                                true => sum + *axis,
                                false => sum - *axis,
                            }
                        })
                    })
                    .flat_map(|offset| ends.map(|end| end + offset))
                    .collect()
            }
        }
    }

    fn halves(self) -> [Self; 2] {
        match self {
            Piece::Bezier(points) => {
                let (before, after) = bezier_split(&points, 0.5);
                [Piece::Bezier(before), Piece::Bezier(after)]
            }
            Piece::Segment(a, b) => {
                let middle = a.midpoint(b);
                [Piece::Segment(a, middle), Piece::Segment(middle, b)]
            }
            Piece::Wave { wave, from, to } => {
                let middle = (from + to) / 2.;
                [
                    Piece::Wave {
                        wave,
                        from,
                        to: middle,
                    },
                    Piece::Wave {
                        wave,
                        from: middle,
                        to,
                    },
                ]
            }
            Piece::Spiral { spiral, from, to } => {
                let middle = (from + to) / 2.;
                [
                    Piece::Spiral {
                        spiral,
                        from,
                        to: middle,
                    },
                    Piece::Spiral {
                        spiral,
                        from: middle,
                        to,
                    },
                ]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Vector3;

    use super::*;

    /// Every piece of a spiral with no pitch has its hull in the spiral's plane, so no piece is
    /// halved and the deviation from that plane is zero.
    #[test]
    fn a_flat_spiral_is_not_halved() {
        let flat = Curve::Spiral(Spiral::helix(1., 4., 0., 2.).expect("the radii differ"));
        let plane = Flat::Plane {
            point: Vector3::ZERO,
            normal: Vector3::Z,
        };
        let pieces = flat.pieces().expect("a spiral has pieces");
        assert!(
            pieces
                .iter()
                .flat_map(Piece::hull)
                .all(|p| plane.distance(p) == 0.)
        );
        assert_eq!(flat.deviation(&plane, 1e-9), Ok(0.));
    }
}
