/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::Curve;
use golf_core::geometry::GeometryError;
use golf_core::geometry::HermiteFrame;
use golf_core::geometry::Placed;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_spaces::Coords;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::FrenetTwist;
use crate::InvalidInput;
use crate::SurfacingError;
use crate::UnsupportedInput;

/// The most times the intervals are halved before the frame is `FrameUnsettled`.
const MAX_REFINEMENTS: usize = 24;
/// How many times the differences found from the directions carried along are taken as.
const ESTIMATE_MARGIN: f64 = 2.;
/// The share of the tolerance each of the two errors may take: carrying the directions along the
/// path, and interpolating between them.
const ERROR_SHARE: f64 = 0.5;
/// Shares of each interval at which the frame is checked against directions carried along it: its
/// eighths and quarters, its middle, its end, and the two-point Gauss–Legendre nodes
/// `(1 ∓ 1/√3) / 2`.
const REFERENCE_FRACTIONS: [f64; 8] = [
    0.125,
    0.21132486540518713,
    0.25,
    0.5,
    0.75,
    0.7886751345948129,
    0.875,
    1.,
];
/// The most passes of [`frenet_frame`], each halving some intervals: enough to halve one interval
/// down to the rounding of its parameters.
const MAX_FRENET_PASSES: usize = 64;
/// How far, as a length of unit vectors, x may move over an interval of [`frenet_frame`], its
/// derivatives at the ends times a third of the width included, before the interval is halved
/// without building the frame. A design value below the quarter [`HermiteFrame`] allows.
const MOST_MOVE: f64 = 0.125;
/// The most `profile_radius × |τ|` a NURBS path of [`frenet_frame`] may reach anywhere, for the
/// path's torsion `τ`: the frame turns about the path at `τ` for each unit of length, so no point
/// of the profile moves round the path faster than the path's point moves along it. A design value,
/// not rounding: `τ` grows without bound where a path nearly straightens, and there the profile
/// would turn over within a short stretch.
const MOST_TWIST: f64 = 1.;
/// The least sine of the angle between a direction and the tangent it is moved across.
const MIN_NORMAL_COMPONENT: f64 = 1e-12;
/// The default tolerance on the directions at the profile radius, in millimetres.
const DEFAULT_TOLERANCE: f64 = 1e-6;
/// The default most intervals of a frame.
const DEFAULT_INTERVAL_LIMIT: usize = 16384;

/// The accuracy [`rotation_minimizing_frame`] and [`frenet_frame`] work to and the most work they
/// do.
#[derive(Clone, Copy, Debug)]
pub struct FrameOptions {
    /// How far from the path, in millimetres, the frame's directions are checked; finite and above
    /// zero. The default is 1.
    pub profile_radius: f64,
    /// How far, in millimetres at `profile_radius`, the frame's directions may be from those
    /// carried along the path. The default is 1e-6.
    pub tolerance: f64,
    /// The most intervals the frame may have.
    pub max_intervals: usize,
}

impl Default for FrameOptions {
    fn default() -> Self {
        Self {
            profile_radius: 1.,
            tolerance: DEFAULT_TOLERANCE,
            max_intervals: DEFAULT_INTERVAL_LIMIT,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Node {
    u: Umm,
    point: Vector3,
    tangent: Vector3,
    x: Vector3,
}

impl Node {
    fn at(path: &Curve<Vector3>, u: Umm, minimum_speed: f64) -> Result<Self, SurfacingError> {
        let [point, velocity] = path
            .derivatives::<2>(u)
            .ok_or(GeometryError::UnsupportedCurve)?;
        let speed = velocity.length();
        if !(point.is_finite() && speed.is_finite() && speed > minimum_speed) {
            return Err(GeometryError::UndefinedFrame.into());
        }
        Ok(Self {
            u,
            point,
            tangent: velocity / speed,
            x: Vector3::ZERO,
        })
    }

    fn transported(mut self, previous: Self) -> Result<Self, SurfacingError> {
        let failure = || GeometryError::FrameInterval {
            from: previous.u.0,
            to: self.u.0,
        };
        let chord = (self.point - previous.point)
            .try_normalize_over(f64::MIN_POSITIVE)
            .ok_or_else(failure)?;
        let reflected_x = previous.x - chord * (2. * chord.dot(previous.x));
        let reflected_tangent = previous.tangent - chord * (2. * chord.dot(previous.tangent));
        let second = (self.tangent - reflected_tangent)
            .try_normalize_over(f64::MIN_POSITIVE)
            .ok_or_else(failure)?;
        let x = reflected_x - second * (2. * second.dot(reflected_x));
        self.x = (x - self.tangent * self.tangent.dot(x))
            .try_normalize_over(MIN_NORMAL_COMPONENT)
            .ok_or_else(failure)?;
        if !self.x.is_finite() {
            return Err(failure().into());
        }
        Ok(self)
    }
}

/// A frame along an open path whose curvature is continuous, interpolated through directions
/// carried along it without twist, until its directions are within `options.tolerance` of those
/// carried, at `options.profile_radius` from the path, by estimate.
/// [`FrameUnsettled`](crate::SurfacingError::FrameUnsettled) where that
/// takes more than `options.max_intervals`.
pub fn rotation_minimizing_frame(
    path: Placed<Curve<Vector3>>,
    initial_x: Vector3,
    options: &FrameOptions,
) -> Result<SweepFrame, SurfacingError> {
    let breaks = checked_path(&path, initial_x, options)?;
    let speed_bounds = match path.as_geometry() {
        Curve::Nurbs(n) => n
            .spline()
            .bezier_segments()
            .into_iter()
            .map(|span| {
                (
                    span.domain.1,
                    span.derivative_bounds::<2>().map(|bounds| bounds[1]),
                )
            })
            .collect::<Vec<_>>(),
        Curve::Sinusoid(s) => vec![(
            s.span(),
            Some(s.d().length() + s.omega().abs() * (s.a().length() + s.b().length())),
        )],
        Curve::Spiral(s) => vec![(s.span(), Some(s.speed_most((0., s.span()))))],
        _ => Vec::new(),
    };
    let node_at = |u: Umm| {
        let i = speed_bounds.partition_point(|(end, _)| *end <= u.0);
        let scale = speed_bounds
            .get(i)
            .or_else(|| speed_bounds.last())
            .and_then(|(_, bound)| *bound);
        Node::at(
            &path.geometry,
            u,
            scale.map_or(f64::MIN_POSITIVE, rounding::of),
        )
    };
    let mut first = node_at(Umm(0.))?;
    let last = node_at(Umm(path.geometry.span()))?;
    if first.point == last.point {
        return Err(SurfacingError::Unsupported(UnsupportedInput::ClosedPath));
    }
    let initial_x = path.isometry.rotation().inverse()
        * initial_x
            .try_normalize_over(f64::MIN_POSITIVE)
            .ok_or(GeometryError::ZeroAxis)?;
    first.x = (initial_x - first.tangent * first.tangent.dot(initial_x))
        .try_normalize_over(MIN_NORMAL_COMPONENT)
        .ok_or(GeometryError::ParallelAxes)?;
    let mut parameters = std::iter::once(0.)
        .chain(breaks.iter().map(|(u, _)| u.0))
        .chain(std::iter::once(path.geometry.span()))
        .collect::<Vec<_>>();
    for _ in 0..MAX_REFINEMENTS {
        if parameters.len() - 1 > options.max_intervals {
            return Err(SurfacingError::FrameUnsettled);
        }
        let mut nodes = vec![first];
        let mut previous = first;
        let transported = parameters.iter().skip(1).try_for_each(|&u| {
            previous = node_at(Umm(u))?.transported(previous)?;
            nodes.push(previous);
            Ok::<_, SurfacingError>(())
        });
        let candidate = transported.and_then(|()| {
            let samples = nodes
                .iter()
                .map(|n| (n.u, path.isometry.rotation() * n.x))
                .collect::<Vec<_>>();
            Ok(HermiteFrame::new(path.clone(), &samples)?)
        });
        let candidate = match candidate {
            Ok(candidate) => candidate,
            Err(SurfacingError::Geometry(GeometryError::FrameInterval { .. })) => {
                parameters = refined(
                    &parameters,
                    &vec![true; parameters.len() - 1],
                    options.max_intervals,
                )?;
                continue;
            }
            Err(error) => return Err(error),
        };
        let mut transport_error = 0f64;
        let mut interpolation_error = 0f64;
        let mut refine = vec![false; nodes.len() - 1];
        let mut global = first;
        for (i, pair) in nodes.windows(2).enumerate() {
            let [from, to] = [pair[0].u.0, pair[1].u.0];
            let mut local = pair[0];
            let mut local_error = 0f64;
            for fraction in REFERENCE_FRACTIONS {
                let u = if fraction == 1. {
                    to
                } else {
                    from + (to - from) * fraction
                };
                let at = node_at(Umm(u))?;
                global = at.transported(global)?;
                local = at.transported(local)?;
                let actual = candidate
                    .derivatives::<1>(Umm(u))
                    .ok_or(GeometryError::UndefinedFrame)?;
                local_error = local_error
                    .max((actual.axes[0][0] - path.isometry.rotation() * local.x).length());
            }
            let node_error =
                (global.x - pair[1].x).length() * options.profile_radius * ESTIMATE_MARGIN;
            local_error = local_error * options.profile_radius * ESTIMATE_MARGIN;
            if !(node_error.is_finite() && local_error.is_finite()) {
                return Err(GeometryError::Coefficient.into());
            }
            transport_error = transport_error.max(node_error);
            interpolation_error = interpolation_error.max(local_error);
            refine[i] = local_error > ERROR_SHARE * options.tolerance;
        }
        if transport_error <= ERROR_SHARE * options.tolerance
            && interpolation_error <= ERROR_SHARE * options.tolerance
        {
            return Ok(SweepFrame::interpolated(candidate));
        }
        if transport_error > ERROR_SHARE * options.tolerance {
            refine.fill(true);
        }
        parameters = refined(&parameters, &refine, options.max_intervals)?;
    }
    Err(SurfacingError::FrameUnsettled)
}

/// A frame along an open path whose curvature is continuous and nowhere zero, through x directions
/// that keep their angle to the path's principal normal, as a Frenet frame's do: interpolated by a
/// [`HermiteFrame::frenet`] until its x directions are within `options.tolerance` of those, at
/// `options.profile_radius` from the path, by estimate. Its x at the start is `initial_x` moved
/// across the tangent. A NURBS path must be proven to bend everywhere, with
/// `options.profile_radius` times its torsion at most one: a point of the profile moves round the
/// path no faster than along it. [`FrenetTwist`](crate::SurfacingError::FrenetTwist) names the
/// first stretch where it is not. Paths of other kinds are not checked.
/// [`UndefinedFrame`](GeometryError::UndefinedFrame) where the curvature is zero to rounding at a
/// point the frame is made or checked at; [`FrameUnsettled`](crate::SurfacingError::FrameUnsettled)
/// where the frame takes more than `options.max_intervals`.
pub fn frenet_frame(
    path: Placed<Curve<Vector3>>,
    initial_x: Vector3,
    options: &FrameOptions,
) -> Result<SweepFrame, SurfacingError> {
    let breaks = checked_path(&path, initial_x, options)?;
    if let Curve::Nurbs(nurbs) = path.as_geometry()
        && let Err(twist) = nurbs
            .spline()
            .torsion_within(MOST_TWIST / options.profile_radius)
    {
        let (from, to) = twist.domain;
        return Err(SurfacingError::FrenetTwist(FrenetTwist {
            from,
            to,
            at: path.isometry * path.geometry.point(Umm(from + (to - from) / 2.)),
            straightens: twist.straightens,
        }));
    }
    // The unit tangent, principal normal and binormal at `u`, placed as the path is, and the
    // turn of x about the tangent, `|C'| τ` with the torsion τ = (C' × C'')·C''' / |C' × C''|².
    let axes = |u: f64| {
        let [_, first, second, third] = path
            .derivatives::<4>(Umm(u))
            .ok_or(GeometryError::UnsupportedCurve)?;
        let bend = first.cross(second);
        let binormal = bend
            .try_normalize_over(rounding::of(first.length() * second.length()))
            .ok_or(GeometryError::UndefinedFrame)?;
        let tangent = first / first.length();
        let turning = (second - tangent * tangent.dot(second)) / first.length();
        let twist = first.length() * bend.dot(third) / bend.length_squared();
        Ok::<_, SurfacingError>(([tangent, binormal.cross(tangent), binormal], turning, twist))
    };
    let ([tangent, normal, binormal], _, _) = axes(0.)?;
    let x = (initial_x - tangent * tangent.dot(initial_x))
        .try_normalize_over(MIN_NORMAL_COMPONENT * initial_x.length())
        .ok_or(GeometryError::ParallelAxes)?;
    let (along_normal, along_binormal) = (x.dot(normal), x.dot(binormal));
    // The x direction at `u` and its derivative.
    let frenet = |u: f64| {
        let ([tangent, normal, binormal], turning, twist) = axes(u)?;
        let x = normal * along_normal + binormal * along_binormal;
        let derivative = tangent.cross(x) * twist - tangent * turning.dot(x);
        Ok::<_, SurfacingError>((x, derivative))
    };
    let mut parameters = std::iter::once(0.)
        .chain(breaks.iter().map(|(u, _)| u.0))
        .chain(std::iter::once(path.geometry.span()))
        .collect::<Vec<_>>();
    for _ in 0..MAX_FRENET_PASSES {
        let directions = parameters
            .iter()
            .map(|&u| frenet(u))
            .collect::<Result<Vec<_>, SurfacingError>>()?;
        // Intervals over which x moves too far for the frame to interpolate are halved first.
        let quick = parameters
            .windows(2)
            .zip(directions.windows(2))
            .map(|(u, x)| {
                let width = u[1] - u[0];
                (x[1].0 - x[0].0).length() + (x[0].1.length() + x[1].1.length()) * width / 3.
                    > MOST_MOVE
            })
            .collect::<Vec<_>>();
        if quick.contains(&true) {
            parameters = refined(&parameters, &quick, options.max_intervals)?;
            continue;
        }
        let samples = parameters
            .iter()
            .zip(&directions)
            .map(|(&u, &(x, _))| (Umm(u), x))
            .collect::<Vec<_>>();
        let candidate = match HermiteFrame::frenet(path.clone(), &samples) {
            Ok(candidate) => candidate,
            Err(GeometryError::FrameInterval { from, .. }) => {
                let split = parameters
                    .windows(2)
                    .map(|pair| pair[0] == from)
                    .collect::<Vec<_>>();
                parameters = refined(&parameters, &split, options.max_intervals)?;
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let refine = parameters
            .windows(2)
            .map(|pair| {
                let error = REFERENCE_FRACTIONS
                    .iter()
                    .map(|&fraction| {
                        let u = match fraction == 1. {
                            true => pair[1],
                            false => pair[0] + (pair[1] - pair[0]) * fraction,
                        };
                        let actual = candidate
                            .derivatives::<1>(Umm(u))
                            .ok_or(GeometryError::UndefinedFrame)?;
                        Ok::<_, SurfacingError>((actual.axes[0][0] - frenet(u)?.0).length())
                    })
                    .try_fold(0f64, |most, error| error.map(|e| most.max(e)))?
                    * options.profile_radius
                    * ESTIMATE_MARGIN;
                match error.is_finite() {
                    true => Ok(error > options.tolerance),
                    false => Err(SurfacingError::from(GeometryError::Coefficient)),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !refine.contains(&true) {
            return Ok(SweepFrame::interpolated(candidate));
        }
        parameters = refined(&parameters, &refine, options.max_intervals)?;
    }
    Err(SurfacingError::FrameUnsettled)
}

/// The path's derivative breaks, after checking the options and the path as the frames need:
/// `Invalid` options, `FrameSamples` where the curvature may jump, `Unsupported` where the path is
/// closed.
fn checked_path(
    path: &Placed<Curve<Vector3>>,
    initial_x: Vector3,
    options: &FrameOptions,
) -> Result<Vec<(Umm, isize)>, SurfacingError> {
    if !(options.profile_radius.is_finite()
        && options.profile_radius > 0.
        && options.tolerance.is_finite()
        && options.tolerance > 0.
        && options.max_intervals > 0
        && initial_x.is_finite())
    {
        return Err(SurfacingError::Invalid(InvalidInput::FrameOptions));
    }
    let breaks = path.geometry.derivative_breaks();
    if breaks.iter().any(|(_, continuity)| *continuity < 2) {
        return Err(GeometryError::FrameSamples.into());
    }
    if path.geometry.period().is_some_and(|period| {
        let span = path.geometry.span();
        span > period || rounding::is_whole_period(0., span, period)
    }) {
        return Err(SurfacingError::Unsupported(UnsupportedInput::ClosedPath));
    }
    Ok(breaks)
}

fn refined(
    parameters: &[f64],
    split: &[bool],
    max_intervals: usize,
) -> Result<Vec<f64>, SurfacingError> {
    let count = parameters.len() - 1 + split.iter().filter(|&&refine| refine).count();
    if count > max_intervals {
        return Err(SurfacingError::FrameUnsettled);
    }
    let mut result = Vec::with_capacity(count + 1);
    result.push(parameters[0]);
    for (pair, &refine) in parameters.windows(2).zip(split) {
        if refine {
            let middle = pair[0] + (pair[1] - pair[0]) / 2.;
            if !(pair[0] < middle && middle < pair[1]) {
                return Err(SurfacingError::FrameUnsettled);
            }
            result.push(middle);
        }
        result.push(pair[1]);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Circle;
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;

    use super::*;

    #[test]
    fn a_slow_endpoint_must_have_a_resolved_tangent_before_choosing_the_axes() {
        for (speed, expected) in [
            (0.5e-12, GeometryError::UndefinedFrame),
            (2e-12, GeometryError::ParallelAxes),
        ] {
            let spline = golf_core::nurbs::Spline::bezier(vec![
                Vector3::ZERO,
                Vector3::X * (speed / 2.),
                Vector3::X * 0.5,
            ])
            .expect("quadratic path");
            let curve = golf_core::geometry::NurbsCurve::new(spline).expect("finite domain");
            let frame = rotation_minimizing_frame(
                Placed::new(curve.into(), golf_spaces::Rigid::IDENTITY),
                Vector3::X,
                &FrameOptions::default(),
            );
            assert!(matches!(frame, Err(SurfacingError::Geometry(error)) if error == expected));
        }
    }

    #[test]
    fn transport_checks_a_whole_period_and_the_path_rotation() {
        let period = core::f64::consts::TAU;
        let frame = |span, rotation| {
            let arc = Circle::new(1., span).expect("positive arc");
            let placement = Isometry3::from_parts(Vector3::ZERO, rotation);
            rotation_minimizing_frame(
                Placed::new(
                    arc.into(),
                    golf_spaces::Rigid::new(placement).map_err(|_| GeometryError::Coefficient)?,
                ),
                Vector3::Z,
                &FrameOptions::default(),
            )
        };
        assert!(matches!(
            frame(period * (1. - 0.5e-12), Rotation3::IDENTITY),
            Err(SurfacingError::Unsupported(UnsupportedInput::ClosedPath))
        ));
        assert!(frame(period * (1. - 2e-12), Rotation3::IDENTITY).is_ok());
        let scaled = |delta| Rotation3::from_xyzw(0., 0., 0., 1. + delta);
        let digits = (core::f64::consts::FRAC_1_SQRT_2 * 1e7).round() / 1e7;
        for rotation in [
            scaled(0.5e-12),
            scaled(2e-12),
            Rotation3::from_xyzw(0., 0., digits, digits),
        ] {
            let frame =
                frame(1., rotation).expect("a rotation within glam's allowance is accepted");
            assert!(golf_spaces::is_rigid(*frame.path().isometry.raw()));
        }
        assert!(matches!(
            frame(1., scaled(1e-3)),
            Err(SurfacingError::Geometry(GeometryError::Coefficient))
        ));
    }
}
