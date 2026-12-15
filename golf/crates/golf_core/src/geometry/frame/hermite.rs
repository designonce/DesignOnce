/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::geometry::Curve;
use crate::geometry::Depth;
use crate::geometry::FrameBounds;
use crate::geometry::FrameDerivatives;
use crate::geometry::FrameMode;
use crate::geometry::GeometryError;
use crate::geometry::Placed;
use crate::geometry::Umm;
use crate::geometry::frame::sweep::FRAME_ORDERS;
use crate::geometry::frame::sweep::THIRD_ORDERS;

/// The least length, by its bounds, of the interpolated direction moved across the tangent, before
/// it is normalised.
const MIN_REFERENCE_LENGTH: f64 = 0.5;
/// The least speed of the path over an interval, by its bounds, relative to the most.
const MIN_RELATIVE_SPEED: f64 = 1e-12;

/// Proven bounds on a [`HermiteFrame`] over one of its pieces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameIntervalBounds {
    /// The path parameters where the piece starts and ends.
    pub range: [Umm; 2],
    /// Bounds on the frame's derivatives over the piece.
    pub derivatives: FrameBounds,
    /// A lower bound on the length of the interpolated x direction moved across the tangent,
    /// before it is made a unit vector: at least a half.
    pub minimum_reference_length: f64,
}

#[derive(Clone, Debug)]
struct Segment {
    bounds: FrameIntervalBounds,
    controls: [Vector3; 4],
}

/// A frame along a path whose curvature is continuous, through x directions given along it.
#[derive(Clone, Debug)]
pub struct HermiteFrame {
    path: Placed<Curve<Vector3>>,
    segments: Vec<Segment>,
    /// How x turns about the tangent at the samples, which the pieces between them follow.
    mode: FrameMode,
}

impl HermiteFrame {
    /// A frame through the x directions `samples` gives, placed as the path is, at parameters from
    /// the path's start to its end that include every interior knot. At each sample x does not
    /// turn about the tangent, as a rotation-minimizing frame's does not.
    pub fn new(
        path: Placed<Curve<Vector3>>,
        samples: &[(Umm, Vector3)],
    ) -> Result<Self, GeometryError> {
        Self::with_mode(path, samples, FrameMode::RotationMinimizing)
    }

    /// [`HermiteFrame::new`], with x at each sample turning about the tangent at the path's
    /// torsion, as a Frenet frame's does. [`UndefinedFrame`](GeometryError::UndefinedFrame) where
    /// the path's curvature at a sample is zero to rounding.
    pub fn frenet(
        path: Placed<Curve<Vector3>>,
        samples: &[(Umm, Vector3)],
    ) -> Result<Self, GeometryError> {
        Self::with_mode(path, samples, FrameMode::Frenet)
    }

    /// [`HermiteFrame::new`] or [`HermiteFrame::frenet`] as `mode` names.
    pub fn with_mode(
        path: Placed<Curve<Vector3>>,
        samples: &[(Umm, Vector3)],
        mode: FrameMode,
    ) -> Result<Self, GeometryError> {
        let depth = path.depth().saturating_add(1);
        if depth > crate::geometry::MAX_DEPTH {
            return Err(GeometryError::Depth(depth));
        }
        let breaks = path.geometry.derivative_breaks();
        if samples.len() < 2
            || samples[0].0.0 != 0.
            || samples
                .last()
                .is_some_and(|last| last.0.0 != path.geometry.span())
            || samples
                .iter()
                .any(|(u, x)| !u.0.is_finite() || !x.is_finite())
            || samples.windows(2).any(|p| p[0].0.0 >= p[1].0.0)
            || breaks
                .iter()
                .any(|(u, c)| *c < 2 || !samples.iter().any(|(s, _)| s == u))
        {
            return Err(GeometryError::FrameSamples);
        }
        // Bounds over each interval between samples, so that they tighten as the samples close.
        let bounds = match path.as_geometry() {
            Curve::Nurbs(n) => {
                let segments = n.spline().bezier_segments();
                samples
                    .windows(2)
                    .map(|w| {
                        let (from, to) = (w[0].0.0, w[1].0.0);
                        let bounds = segments
                            .iter()
                            .filter(|s| s.domain.0 < to && from < s.domain.1)
                            .map(|s| {
                                s.derivative_bounds_over::<5>(
                                    from.max(s.domain.0),
                                    to.min(s.domain.1),
                                )
                                .ok_or(GeometryError::Coefficient)
                            })
                            .try_fold([0f64; 4], |most, b| {
                                let b = b?;
                                Ok::<_, GeometryError>(std::array::from_fn(|i| {
                                    most[i].max(b[i + 1])
                                }))
                            })?;
                        Ok(((from, to), bounds))
                    })
                    .collect::<Result<Vec<_>, GeometryError>>()?
            }
            // A spiral's bounds grow with `|u|`.
            Curve::Spiral(s) => samples
                .windows(2)
                .map(|w| {
                    let range = (w[0].0.0, w[1].0.0);
                    (
                        range,
                        [
                            s.speed_most(range),
                            s.second_most(range),
                            s.third_most(range),
                            s.fourth_most(range),
                        ],
                    )
                })
                .collect(),
            curve => {
                let sinusoid = curve.sinusoid().ok_or(GeometryError::UnsupportedCurve)?;
                let radius = sinusoid.a().length() + sinusoid.b().length();
                vec![(
                    (0., curve.span()),
                    [
                        sinusoid.d().length() + sinusoid.omega() * radius,
                        sinusoid.omega().powi(2) * radius,
                        sinusoid.omega().powi(3) * radius,
                        sinusoid.omega().powi(4) * radius,
                    ],
                )]
            }
        };
        let nodes = samples
            .iter()
            .map(|&(u, x)| {
                let [_, first, second] = path
                    .derivatives::<3>(u)
                    .ok_or(GeometryError::UnsupportedCurve)?;
                let index = bounds.partition_point(|((_, end), _)| *end <= u.0);
                let (_, [speed_bound, _, _, _]) = bounds
                    .get(index)
                    .or_else(|| bounds.last())
                    .ok_or(GeometryError::UnsupportedCurve)?;
                let tangent = normalized::<2>(
                    [first, second, Vector3::ZERO, Vector3::ZERO],
                    rounding::of(*speed_bound),
                )
                .ok_or(GeometryError::UndefinedFrame)?;
                let x = x
                    .try_normalize_over(f64::MIN_POSITIVE)
                    .ok_or(GeometryError::ZeroAxis)?;
                let x = (x - tangent[0] * tangent[0].dot(x))
                    .try_normalize_over(rounding::of(1.))
                    .ok_or(GeometryError::ParallelAxes)?;
                let derivative = -tangent[0] * tangent[1].dot(x)
                    + match mode {
                        FrameMode::RotationMinimizing => Vector3::ZERO,
                        // x' = -T (T'·x) + |C'| τ (T × x), with the torsion
                        // τ = (C' × C'')·C''' / |C' × C''|².
                        FrameMode::Frenet => {
                            let [_, _, _, third] = path
                                .derivatives::<4>(u)
                                .ok_or(GeometryError::UnsupportedCurve)?;
                            let bend = first.cross(second);
                            if rounding::sign(
                                bend.length(),
                                rounding::of(first.length() * second.length()),
                            ) != rounding::Sign::Positive
                            {
                                return Err(GeometryError::UndefinedFrame);
                            }
                            tangent[0].cross(x)
                                * (first.length() * bend.dot(third) / bend.length_squared())
                        }
                    };
                if !x.is_finite() || !derivative.is_finite() {
                    return Err(GeometryError::Coefficient);
                }
                Ok((u.0, x, derivative))
            })
            .collect::<Result<Vec<_>, GeometryError>>()?;
        let segments = nodes
            .windows(2)
            .map(|nodes| {
                let (from, x0, dx0) = nodes[0];
                let (to, x1, dx1) = nodes[1];
                let h = to - from;
                let [speed_bound, second_bound, third_bound, fourth_bound] = bounds
                    .iter()
                    .filter(|((a, b), _)| *a < to && *b > from)
                    .fold([0f64; 4], |b, (_, next)| {
                        std::array::from_fn(|i| b[i].max(next[i]))
                    });
                let middle = from + h / 2.;
                let [_, velocity] = path
                    .derivatives::<2>(Umm(middle))
                    .ok_or(GeometryError::UnsupportedCurve)?;
                let minimum_speed = velocity.length() - second_bound * (h / 2.);
                let controls = [x0, x0 + dx0 * (h / 3.), x1 - dx1 * (h / 3.), x1];
                let reference_change = controls
                    .iter()
                    .map(|q| (*q - x0).length())
                    .fold(0f64, f64::max);
                // Projection changes q by at most |q-x0| + |T-T0|, with x0 perpendicular to T0.
                let minimum_reference_length =
                    1. - 2. * reference_change - second_bound * h / minimum_speed;
                if !(minimum_speed.is_finite()
                    && minimum_speed > MIN_RELATIVE_SPEED * speed_bound
                    && minimum_reference_length.is_finite()
                    && minimum_reference_length >= MIN_REFERENCE_LENGTH
                    && controls.iter().all(|q| q.is_finite()))
                {
                    return Err(GeometryError::FrameInterval { from, to });
                }
                let t1 = second_bound / minimum_speed;
                let t2 = third_bound / minimum_speed + 3. * t1.powi(2);
                // With `P = I - T Tᵀ`, `T' = P v' / |v|`; differentiating that twice more, with
                // `|P'| <= 2 t1` and `|P''| <= 2 t2 + 2 t1²`, bounds `|T'''|`.
                let t3 = fourth_bound / minimum_speed
                    + 6. * t1 * third_bound / minimum_speed
                    + 3. * t1 * t2
                    + 6. * t1.powi(3);
                let q0 = controls.iter().map(|p| p.length()).fold(0f64, f64::max);
                let q1 = controls
                    .windows(2)
                    .map(|p| ((p[1] - p[0]) * (3. / h)).length())
                    .try_fold(0f64, |bound, value| {
                        value.is_finite().then_some(bound.max(value))
                    })
                    .ok_or(GeometryError::FrameInterval { from, to })?;
                let q2 = controls
                    .windows(3)
                    .map(|p| ((p[2] - p[1] * 2. + p[0]) * (6. / h.powi(2))).length())
                    .try_fold(0f64, |bound, value| {
                        value.is_finite().then_some(bound.max(value))
                    })
                    .ok_or(GeometryError::FrameInterval { from, to })?;
                let q3 = ((controls[3] - controls[2] * 3. + controls[1] * 3. - controls[0])
                    * (6. / h.powi(3)))
                .length();
                // r=(I-TT^t)q; the orthogonal projector has norm one.
                let r1 = q1 + 2. * t1 * q0;
                let r2 = q2 + 4. * t1 * q1 + 2. * (t2 + t1.powi(2)) * q0;
                // `|P'''| <= 2 t3 + 6 t1 t2`.
                let r3 =
                    q3 + 6. * t1 * q2 + 6. * (t2 + t1.powi(2)) * q1 + (2. * t3 + 6. * t1 * t2) * q0;
                let x1 = r1 / minimum_reference_length;
                let x2 = r2 / minimum_reference_length + 3. * x1.powi(2);
                // As `t3` from the path's bounds, with `r` in place of the path's derivative.
                let x3 = r3 / minimum_reference_length
                    + 6. * x1 * r2 / minimum_reference_length
                    + 3. * x1 * x2
                    + 6. * x1.powi(3);
                let derivatives = FrameBounds {
                    minimum_speed,
                    origin: [speed_bound, second_bound, third_bound],
                    axes: [
                        [x1, x2, x3],
                        [
                            t1 + x1,
                            t2 + 2. * t1 * x1 + x2,
                            t3 + 3. * t2 * x1 + 3. * t1 * x2 + x3,
                        ],
                        [t1, t2, t3],
                    ],
                };
                if derivatives.axes.iter().flatten().any(|v| !v.is_finite()) {
                    return Err(GeometryError::FrameInterval { from, to });
                }
                Ok(Segment {
                    bounds: FrameIntervalBounds {
                        range: [Umm(from), Umm(to)],
                        derivatives,
                        minimum_reference_length,
                    },
                    controls,
                })
            })
            .collect::<Result<Vec<_>, GeometryError>>()?;
        Ok(Self {
            path,
            segments,
            mode,
        })
    }

    /// The frame reflected by `mirror`, at the same parameters: its path and the directions its x
    /// is drawn from reflected, so that its x is the old x reflected and its y the old y reflected
    /// and turned round.
    pub(in crate::geometry) fn mirrored(
        &self,
        mirror: &crate::geometry::Mirror,
    ) -> Result<Self, GeometryError> {
        Ok(Self {
            path: mirror.curve(&self.path)?,
            segments: self
                .segments
                .iter()
                .map(|s| Segment {
                    bounds: s.bounds,
                    controls: s.controls.map(|q| mirror.vector(q)),
                })
                .collect(),
            mode: self.mode,
        })
    }

    /// [`crate::geometry::SweepFrame::constant_axis`] for a frame along a NURBS path, whose curve
    /// lies within its control points.
    pub(in crate::geometry) fn constant_axis(&self) -> Option<usize> {
        let Curve::Nurbs(n) = self.path.as_geometry() else {
            return None;
        };
        // The control points are compared in the path's own coordinates, where they are given,
        // and only their differences are turned into the placed frame.
        let points = n.spline().control_points().collect::<Vec<_>>();
        let first = *points.first()?;
        let rotation = self.path.isometry.rotation();
        let flat = rounding::of(rounding::size_of(points.iter().copied()));
        let planar = |normal: Vector3| {
            points
                .iter()
                .all(|p| (rotation * (*p - first)).dot(normal).abs() <= flat)
        };
        let controls = self
            .segments
            .iter()
            .flat_map(|s| s.controls)
            .collect::<Vec<_>>();
        let x = controls.first()?.try_normalize_over(rounding::of(1.))?;
        let along = controls
            .iter()
            .all(|q| q.cross(x).length() <= rounding::of(q.length()));
        if along && planar(x) {
            return Some(0);
        }
        let [_, d] = self.path.derivatives::<2>(Umm(0.))?;
        let normal = d
            .cross(x)
            .try_normalize_over(rounding::of(d.length() * x.length()))?;
        let error = rounding::of(rounding::size_of(controls.iter().copied()));
        let across = controls.iter().all(|q| q.dot(normal).abs() <= error);
        (across && planar(normal)).then_some(1)
    }

    /// How x turns about the tangent at the samples.
    pub fn mode(&self) -> FrameMode {
        self.mode
    }

    /// The samples that [`HermiteFrame::with_mode`], given [`mode`](Self::mode), makes this frame
    /// from again: the x direction at each segment's start, and at the end.
    pub fn samples(&self) -> Vec<(Umm, Vector3)> {
        self.segments
            .iter()
            .map(|s| (s.bounds.range[0], s.controls[0]))
            .chain(
                self.segments
                    .last()
                    .map(|s| (s.bounds.range[1], s.controls[3])),
            )
            .collect()
    }

    /// The path the frame runs along, placed.
    pub fn path(&self) -> &Placed<Curve<Vector3>> {
        &self.path
    }

    /// The bounds over each piece of the frame, in order along the path.
    pub fn interval_bounds(&self) -> impl Iterator<Item = &FrameIntervalBounds> {
        self.segments.iter().map(|s| &s.bounds)
    }

    /// Proven bounds on the frame's derivatives over the closed interval from `from` to `to`.
    pub fn bounds(&self, from: Umm, to: Umm) -> Option<FrameBounds> {
        if !(0. <= from.0 && from.0 <= to.0 && to.0 <= self.path.geometry.span()) {
            return None;
        }
        let first = self
            .segments
            .partition_point(|s| s.bounds.range[1].0 < from.0);
        self.segments[first..]
            .iter()
            .take_while(|s| s.bounds.range[0].0 <= to.0)
            .map(|s| s.bounds.derivatives)
            .reduce(FrameBounds::union)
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
        if COUNT > THIRD_ORDERS || !(0. ..=self.path.geometry.span()).contains(&u.0) {
            return None;
        }
        if COUNT == 0 {
            return Some(FrameDerivatives {
                origin: [Vector3::ZERO; COUNT],
                axes: [[Vector3::ZERO; COUNT]; 3],
            });
        }
        let raw = match COUNT {
            1 => {
                let [p, d] = self.path.derivatives::<2>(u)?;
                [p, d, Vector3::ZERO, Vector3::ZERO, Vector3::ZERO]
            }
            2 => {
                let [p, d, dd] = self.path.derivatives::<3>(u)?;
                [p, d, dd, Vector3::ZERO, Vector3::ZERO]
            }
            3 => {
                let [p, d, dd, ddd] = self.path.derivatives::<4>(u)?;
                [p, d, dd, ddd, Vector3::ZERO]
            }
            _ => self.path.derivatives::<5>(u)?,
        };
        let index = self
            .segments
            .partition_point(|s| s.bounds.range[1].0 <= u.0)
            .min(self.segments.len() - 1);
        let segment = &self.segments[index];
        let tangent = normalized::<COUNT>(
            [raw[1], raw[2], raw[3], raw[4]],
            rounding::of(segment.bounds.derivatives.origin[0]),
        )?;
        let [from, to] = segment.bounds.range.map(|v| v.0);
        let h = to - from;
        let t = (u.0 - from) / h;
        let q = segment.controls;
        let a = [q[0].lerp(q[1], t), q[1].lerp(q[2], t), q[2].lerp(q[3], t)];
        let b = [a[0].lerp(a[1], t), a[1].lerp(a[2], t)];
        let reference = [
            b[0].lerp(b[1], t),
            (b[1] - b[0]) * (3. / h),
            (a[2] - a[1] * 2. + a[0]) * (6. / h.powi(2)),
            (q[3] - q[2] * 3. + q[1] * 3. - q[0]) * (6. / h.powi(3)),
        ];
        let along = [
            tangent[0].dot(reference[0]),
            tangent[1].dot(reference[0]) + tangent[0].dot(reference[1]),
            tangent[2].dot(reference[0])
                + 2. * tangent[1].dot(reference[1])
                + tangent[0].dot(reference[2]),
            tangent[3].dot(reference[0])
                + 3. * tangent[2].dot(reference[1])
                + 3. * tangent[1].dot(reference[2])
                + tangent[0].dot(reference[3]),
        ];
        let x = normalized::<COUNT>(
            [
                reference[0] - tangent[0] * along[0],
                reference[1] - tangent[1] * along[0] - tangent[0] * along[1],
                reference[2]
                    - tangent[2] * along[0]
                    - tangent[1] * (2. * along[1])
                    - tangent[0] * along[2],
                reference[3]
                    - tangent[3] * along[0]
                    - tangent[2] * (3. * along[1])
                    - tangent[1] * (3. * along[2])
                    - tangent[0] * along[3],
            ],
            f64::MIN_POSITIVE,
        )?;
        let y = [
            tangent[0].cross(x[0]),
            tangent[1].cross(x[0]) + tangent[0].cross(x[1]),
            tangent[2].cross(x[0]) + tangent[1].cross(x[1]) * 2. + tangent[0].cross(x[2]),
            tangent[3].cross(x[0])
                + tangent[2].cross(x[1]) * 3.
                + tangent[1].cross(x[2]) * 3.
                + tangent[0].cross(x[3]),
        ];
        Some(FrameDerivatives {
            origin: std::array::from_fn(|i| raw[i]),
            axes: [x, y, tangent].map(|axis| std::array::from_fn(|i| axis[i])),
        })
    }
}

impl Depth for HermiteFrame {
    fn depth(&self) -> u8 {
        self.path.depth().saturating_add(1)
    }
}

fn normalized<const COUNT: usize>(
    [v, dv, ddv, dddv]: [Vector3; 4],
    min_length: f64,
) -> Option<[Vector3; 4]> {
    let length = v.length();
    if !(length.is_finite() && length > min_length) {
        return None;
    }
    let t = v / length;
    let mut result = [t, Vector3::ZERO, Vector3::ZERO, Vector3::ZERO];
    if COUNT > 1 {
        let dlength = t.dot(dv);
        let dt = (dv - t * dlength) / length;
        result[1] = dt;
        if COUNT > 2 {
            let ddlength = dt.dot(dv) + t.dot(ddv);
            let ddt = (ddv - t * ddlength - dt * (2. * dlength)) / length;
            result[2] = ddt;
            if COUNT > 3 {
                let dddlength = ddt.dot(dv) + 2. * dt.dot(ddv) + t.dot(dddv);
                result[3] =
                    (dddv - t * dddlength - dt * (3. * ddlength) - ddt * (3. * dlength)) / length;
            }
        }
    }
    result.iter().all(|v| v.is_finite()).then_some(result)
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
                crate::geometry::Line::new(1.).expect("unit line").into(),
                golf_spaces::Rigid::new(placement).expect("valid test placement"),
            );
            let frame = HermiteFrame::new(path, &[(Umm(0.), Vector3::Z), (Umm(1.), Vector3::Z)])
                .expect("a rotation within glam's allowance is accepted");
            assert!(golf_spaces::is_rigid(*frame.path().isometry.raw()));
        }
        let scaled = Rotation3::from_xyzw(0., 0., 0., 1. + 1e-3);
        assert_eq!(
            golf_spaces::Rigid::new(Isometry3::from_parts(Vector3::ZERO, scaled)),
            Err(golf_spaces::PlacementError::Invalid)
        );
    }

    #[test]
    fn a_control_outside_rounding_of_the_path_plane_has_no_constant_axis() {
        let across = (Vector3::Y + Vector3::Z).normalize();
        let normal = Vector3::X.cross(across);
        let curve = crate::nurbs::Spline::bezier(vec![
            Vector3::ZERO,
            Vector3::X * 0.5,
            Vector3::X + across * 0.2,
        ])
        .expect("quadratic path");
        let path = Placed::new(
            crate::geometry::NurbsCurve::new(curve)
                .expect("finite path")
                .into(),
            golf_spaces::Rigid::IDENTITY,
        );
        for (lean, axis) in [(0.5e-12, Some(1)), (0.85e-12, None), (2e-12, None)] {
            let samples = (0..=16)
                .map(|i| {
                    let t = f64::from(i) / 16.;
                    (Umm(t), across + normal * (t * lean))
                })
                .collect::<Vec<_>>();
            let frame = HermiteFrame::new(path.clone(), &samples).expect("short regular intervals");
            assert_eq!(frame.constant_axis(), axis);
        }
    }

    #[test]
    fn a_planar_path_placed_far_from_the_origin_keeps_its_constant_axis() {
        let curve = crate::nurbs::Spline::bezier(vec![
            Vector3::ZERO,
            Vector3::new(0.5, 0.5, 0.),
            Vector3::X,
        ])
        .expect("quadratic path");
        let rotation = Rotation3::from_axis_angle(Vector3::new(1., 1., 0.).normalize(), 0.3);
        let normal = rotation * Vector3::Z;
        for translation in [Vector3::ZERO, Vector3::new(1e5 + 0.1, 1e5 / 3., -0.7e5)] {
            let path = Placed::new(
                crate::geometry::NurbsCurve::new(curve.clone())
                    .expect("finite path")
                    .into(),
                golf_spaces::Rigid::new(Isometry3::from_parts(translation, rotation))
                    .expect("valid test placement"),
            );
            let samples = (0..=16)
                .map(|i| (Umm(f64::from(i) / 16.), normal))
                .collect::<Vec<_>>();
            let frame = HermiteFrame::new(path, &samples).expect("short regular intervals");
            assert_eq!(frame.constant_axis(), Some(0), "{translation}");
        }
    }

    #[test]
    fn an_unresolved_endpoint_speed_has_no_frame_direction() {
        for (speed, expected) in [
            (0.5e-12, GeometryError::UndefinedFrame),
            (2e-12, GeometryError::FrameInterval { from: 0., to: 1. }),
        ] {
            let curve = crate::nurbs::Spline::bezier(vec![
                Vector3::ZERO,
                Vector3::X * (speed / 2.),
                Vector3::X * 0.5,
            ])
            .expect("quadratic path");
            let path = Placed::new(
                crate::geometry::NurbsCurve::new(curve)
                    .expect("finite path")
                    .into(),
                golf_spaces::Rigid::IDENTITY,
            );
            let result = HermiteFrame::new(path, &[(Umm(0.), Vector3::Y), (Umm(1.), Vector3::Y)]);
            assert_eq!(
                result.expect_err("the interval cannot certify its reference direction"),
                expected
            );
        }
    }
}
