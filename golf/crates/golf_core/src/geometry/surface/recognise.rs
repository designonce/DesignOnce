/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Finding the plane, cylinder, cone, sphere, torus or surface of revolution that a NURBS surface
//! is.
//!
//! CAD systems write these surfaces with their isocurves along the shape's lines and circles: the
//! rulings and circles of a cylinder or cone, the meridians and parallels of a sphere or torus. So
//! the isocurves at the knots, classed as straight or round by their curvature, choose which shape
//! to try, and the round ones give its axis and radii. The shape is then checked against points
//! all over the NURBS.

use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::Isometry2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Itertools;

use super::Cone;
use super::Cylinder;
use super::Plane;
use super::Revolution;
use super::Sphere;
use super::Surface;
use super::Torus;
use crate::geometry::Curve;
use crate::geometry::Isometry;
use crate::geometry::ProjectionRequest;
use crate::geometry::UVmm;
use crate::nurbs::Homogeneous;
use crate::nurbs::NurbsCurve;
use crate::nurbs::NurbsSurface;

/// How many equal steps along each knot span an isocurve's curvature is measured at.
const CURVATURE_STEPS: usize = 8;
/// How many equal steps along each knot span, each way, a surface is checked at.
const CHECK_STEPS: usize = 4;
/// The most a round isocurve's radius may vary, as a fraction of it, and its plane turn, in
/// radians. Only a filter: the shape it suggests is checked against the surface itself.
const ROUND: f64 = 1e-3;

/// A NURBS surface, or a NURBS profile moved along a direction, as a simpler surface.
#[derive(Clone, Debug)]
pub struct Recognised {
    /// The simpler surface, before it is placed.
    pub surface: Surface,
    /// The rigid motion that places the surface on the NURBS.
    pub isometry: golf_spaces::Rigid<Isometry<3>>,
    /// Whether the surface's normal points the other way from the NURBS's.
    pub reversed: bool,
    /// The furthest the NURBS was found from the surface at samples, an estimate.
    pub apart: Error,
}

impl Surface {
    /// `nurbs` as a plane, cylinder, cone, sphere, torus or surface of revolution, where it is one
    /// to within a tenth of `tolerance`.
    pub fn recognised(nurbs: &NurbsSurface, tolerance: f64) -> Option<Recognised> {
        let tolerance = SHARE * tolerance;
        let breaks = |knots: &crate::nurbs::KnotVector| knots.breakpoints().collect_vec();
        let (u_breaks, v_breaks) = (breaks(nurbs.u_knots()), breaks(nurbs.v_knots()));
        // Each isocurve at a knot of one parameter runs along the other.
        let along_v = u_breaks
            .iter()
            .map(|&u| Isocurve::of(&nurbs.isocurve_u(u), tolerance))
            .collect_vec();
        let along_u = v_breaks
            .iter()
            .map(|&v| Isocurve::of(&nurbs.isocurve_v(v), tolerance))
            .collect_vec();
        candidates(nurbs, &along_u, &along_v)
            .into_iter()
            .find_map(|(surface, isometry)| {
                let isometry = golf_spaces::Rigid::new(isometry).ok()?;
                let apart = within(nurbs, &surface, &isometry, tolerance)?;
                Some(Recognised {
                    reversed: reversed(nurbs, &surface, &isometry),
                    surface,
                    isometry,
                    apart: Error::estimated(apart),
                })
            })
    }
}

/// The share of a tolerance a recognised surface may be from the NURBS.
const SHARE: f64 = 0.1;

/// An isocurve, by its curvature.
#[derive(Clone, Copy, Debug)]
enum Isocurve {
    /// Shorter than the tolerance, as at a pole, so of any shape.
    Point,
    Straight,
    Round {
        centre: Point3,
        /// Unit, and across the circle's plane.
        axis: Vector3,
        radius: f64,
    },
    Other,
}

impl Isocurve {
    fn of(curve: &NurbsCurve<Vector3>, tolerance: f64) -> Self {
        let breaks = curve.knots().breakpoints().collect_vec();
        let params = breaks
            .iter()
            .array_windows()
            .flat_map(|[&a, &b]| {
                (0..CURVATURE_STEPS).map(move |i| a + (b - a) * i as f64 / CURVATURE_STEPS as f64)
            })
            .chain(breaks.last().copied())
            .collect_vec();
        let samples = params
            .iter()
            .map(|&t| curve.derivatives::<3>(t))
            .collect_vec();
        let length = samples
            .iter()
            .array_windows()
            .map(|[a, b]| (b[0] - a[0]).length())
            .sum::<f64>();
        if length <= tolerance {
            return Isocurve::Point;
        }
        // At each sample, the curvature and the direction across the plane it turns in.
        let bends = samples
            .iter()
            .map(|[_, d1, d2]| {
                let across = d1.cross(*d2);
                (across.length() / d1.length().powi(3), across)
            })
            .collect_vec();
        let most = bends.iter().map(|(k, _)| *k).fold(0., f64::max);
        // A curve bending no more than this anywhere is within the tolerance of its chord.
        if most * length * length / 8. <= tolerance {
            return Isocurve::Straight;
        }
        let least = bends.iter().map(|(k, _)| *k).fold(f64::INFINITY, f64::min);
        if !(least > 0. && most - least <= ROUND * least) {
            return Isocurve::Other;
        }
        let [_, d1, d2] = samples[0];
        let Some(axis) = bends[0]
            .1
            .try_normalize_over(rounding::of(d1.length() * d2.length()))
        else {
            return Isocurve::Other;
        };
        if !bends
            .iter()
            .all(|(_, across)| across.normalize().dot(axis) >= real::cos(ROUND))
        {
            return Isocurve::Other;
        }
        // Each sample's centre of curvature, a radius from it towards where it turns.
        let centres = samples
            .iter()
            .zip(&bends)
            .map(|([p, d1, _], (k, _))| p + axis.cross(d1.normalize()) / *k)
            .collect_vec();
        let centre = centres.iter().fold(Vector3::ZERO, |sum, c| sum + c) / centres.len() as f64;
        let radius = bends.iter().map(|(k, _)| 1. / k).sum::<f64>() / bends.len() as f64;
        Isocurve::Round {
            centre,
            axis,
            radius,
        }
    }
}

/// The shapes the isocurves of `nurbs` along `u` and along `v` suggest, most likely first.
fn candidates(
    nurbs: &NurbsSurface,
    along_u: &[Isocurve],
    along_v: &[Isocurve],
) -> Vec<(Surface, Isometry<3>)> {
    let kinds = |curves: &[Isocurve]| {
        let shaped = curves
            .iter()
            .filter(|c| !matches!(c, Isocurve::Point))
            .collect_vec();
        let straight = shaped.iter().all(|c| matches!(c, Isocurve::Straight));
        let rounds = shaped
            .iter()
            .filter_map(|c| match c {
                Isocurve::Round {
                    centre,
                    axis,
                    radius,
                } => Some((*centre, *axis, *radius)),
                _ => None,
            })
            .collect_vec();
        let round = !shaped.is_empty() && rounds.len() == shaped.len();
        (straight && !shaped.is_empty(), round.then_some(rounds))
    };
    let (u_straight, u_rounds) = kinds(along_u);
    let (v_straight, v_rounds) = kinds(along_v);
    let mut found = Vec::new();
    // A flat ring has straight isocurves one way and round ones the other, like a cylinder.
    if u_straight || v_straight {
        found.extend(plane(nurbs));
    }
    for (straight, rounds) in [(u_straight, &v_rounds), (v_straight, &u_rounds)] {
        if let (true, Some(rounds)) = (straight, rounds) {
            found.extend(cylinder(rounds));
            found.extend(cone(rounds));
        }
    }
    if let (Some(u_rounds), Some(v_rounds)) = (&u_rounds, &v_rounds) {
        for (tube, parallels) in [(u_rounds, v_rounds), (v_rounds, u_rounds)] {
            found.extend(sphere(tube, parallels));
            found.extend(torus(tube, parallels));
        }
    }
    // Circles along one parameter about one axis, and any profile along the other.
    let (min, max) = nurbs.domain();
    let middle = (min + max) / 2.;
    if let Some(rounds) = &u_rounds {
        found.extend(revolution(rounds, &nurbs.isocurve_u(middle.x)));
    }
    if let Some(rounds) = &v_rounds {
        found.extend(revolution(rounds, &nurbs.isocurve_v(middle.y)));
    }
    found
}

/// The circles' centre, axis and radius, with the axes turned to agree with the first.
fn mean(rounds: &[(Point3, Vector3, f64)]) -> Option<(Point3, Vector3, f64)> {
    let (first_axis, count) = (rounds.first()?.1, rounds.len() as f64);
    let (centre, axis, radius) = rounds.iter().fold(
        (Vector3::ZERO, Vector3::ZERO, 0.),
        |(centre, axis, radius), (c, a, r)| {
            let a = match a.dot(first_axis) < 0. {
                true => -a,
                false => *a,
            };
            (centre + c, axis + a, radius + r)
        },
    );
    Some((
        centre / count,
        axis.try_normalize_over(f64::MIN_POSITIVE)?,
        radius / count,
    ))
}

/// Any direction across `axis`.
pub(super) fn across(axis: &Vector3) -> Vector3 {
    match axis.x.abs() < 0.9 {
        true => Vector3::X,
        false => Vector3::Y,
    }
}

/// The plane through the middle of `nurbs`, across its normal there.
fn plane(nurbs: &NurbsSurface) -> Option<(Surface, Isometry<3>)> {
    let middle = middle(nurbs);
    let normal = nurbs.normal(middle);
    let (plane, isometry) = Plane::about(nurbs.point(middle), normal, across(&normal)).ok()?;
    Some((Surface::Plane(plane), isometry))
}

/// The middle of the domain of `nurbs`.
fn middle(nurbs: &NurbsSurface) -> Point2 {
    let (min, max) = nurbs.domain();
    (min + max) / 2.
}

fn cylinder(rounds: &[(Point3, Vector3, f64)]) -> Option<(Surface, Isometry<3>)> {
    let (centre, axis, radius) = mean(rounds)?;
    let (cylinder, isometry) = Cylinder::about(centre, axis, across(&axis), radius).ok()?;
    Some((Surface::Cylinder(cylinder), isometry))
}

/// The cone through the first and last circles, where their radii differ.
fn cone(rounds: &[(Point3, Vector3, f64)]) -> Option<(Surface, Isometry<3>)> {
    let ((c0, a0, r0), (c1, _, r1)) = (rounds.first()?, rounds.last()?);
    let rise = (c1 - c0).dot(*a0);
    if rise == 0. || r0 == r1 {
        return None;
    }
    let half_angle = real::atan((r1 - r0) / rise);
    let (cone, isometry) = Cone::about(*c0, *a0, across(a0), *r0, half_angle).ok()?;
    Some((Surface::Cone(cone), isometry))
}

/// The sphere whose great circles are `meridians`, with its poles on the axis of `parallels`.
fn sphere(
    meridians: &[(Point3, Vector3, f64)],
    parallels: &[(Point3, Vector3, f64)],
) -> Option<(Surface, Isometry<3>)> {
    let (centre, _, radius) = mean(meridians)?;
    let (_, axis, _) = mean(parallels)?;
    let (sphere, isometry) = Sphere::about(centre, axis, across(&axis), radius).ok()?;
    Some((Surface::Sphere(sphere), isometry))
}

/// The torus whose tube circles are `tube`, about the axis of `parallels`.
fn torus(
    tube: &[(Point3, Vector3, f64)],
    parallels: &[(Point3, Vector3, f64)],
) -> Option<(Surface, Isometry<3>)> {
    let (_, _, minor) = mean(tube)?;
    let (on_axis, axis, _) = mean(parallels)?;
    let (tube_centre, _, _) = tube.first()?;
    let offset = tube_centre - on_axis;
    let centre = on_axis + axis * offset.dot(axis);
    let major = (tube_centre - centre).length();
    let (torus, isometry) = Torus::about(centre, axis, across(&axis), major, minor).ok()?;
    Some((Surface::Torus(torus), isometry))
}

/// `meridian`, which crosses the circles `parallels`, turned about their axis.
fn revolution(
    parallels: &[(Point3, Vector3, f64)],
    meridian: &NurbsCurve<Vector3>,
) -> Option<(Surface, Isometry<3>)> {
    let (on_axis, axis, _) = mean(parallels)?;
    let (low, high) = meridian.domain();
    let out = meridian.point((low + high) / 2.) - on_axis;
    let isometry =
        crate::geometry::isometry_from_axes(on_axis, axis, out - axis * out.dot(axis)).ok()?;
    // The meridian in the plane through the axis: its distance out from it, and its height.
    let section = meridian
        .homogeneous()
        .iter()
        .map(|h| {
            let local = isometry.inverse_transform_point(h.point());
            Homogeneous::new(Point2::new(local.x, local.z), h.weight)
        })
        .collect();
    let profile = crate::nurbs::NurbsCurve::from_homogeneous(meridian.knots().clone(), section)
        .ok()?
        .parameterized_by_length()
        .ok()?
        .0;
    let profile = Curve::Nurbs(crate::geometry::NurbsCurve::new(profile).ok()?);
    let revolution = Revolution::new(profile, Isometry2::IDENTITY).ok()?;
    Some((revolution.into(), isometry))
}

/// The parameters of `nurbs` at which it is checked: `CHECK_STEPS` along each knot span each way.
fn check_points(nurbs: &NurbsSurface) -> Vec<Point2> {
    let steps = |knots: &crate::nurbs::KnotVector| {
        let breaks = knots.breakpoints().collect_vec();
        breaks
            .iter()
            .array_windows()
            .flat_map(|[&a, &b]| {
                (0..CHECK_STEPS).map(move |i| a + (b - a) * i as f64 / CHECK_STEPS as f64)
            })
            .chain(breaks.last().copied())
            .collect_vec()
    };
    let (us, vs) = (steps(nurbs.u_knots()), steps(nurbs.v_knots()));
    us.iter()
        .cartesian_product(&vs)
        .map(|(&u, &v)| Point2::new(u, v))
        .collect()
}

/// How far the check points of `nurbs` are from `surface`, placed by `isometry`, at most, where
/// each is within `tolerance` of it.
fn within(
    nurbs: &NurbsSurface,
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    tolerance: f64,
) -> Option<f64> {
    check_points(nurbs).iter().try_fold(0f64, |apart, &uv| {
        let local = isometry.inverse_transform_point(nurbs.point(uv));
        // The measured separation is added to the face tolerance.
        let need = tolerance.min(rounding::of(rounding::size_of([local])));
        let request = ProjectionRequest::Distance(need);
        let on = surface
            .project_for(&local, None, request)
            .or_else(|_| surface.project_for(&local, Some(UVmm::new(0., 0.)), request))
            .ok()?;
        let off = (surface.point(on) - local).length();
        (off <= tolerance).then_some(apart.max(off))
    })
}

/// Whether `surface`'s normal points the other way from `nurbs`'s, in the middle of its domain:
/// `false` where no point of it can be found there.
fn reversed(
    nurbs: &NurbsSurface,
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
) -> bool {
    let middle = middle(nurbs);
    let local = isometry.inverse_transform_point(nurbs.point(middle));
    let request = ProjectionRequest::Foot(rounding::of(rounding::size_of([local])));
    surface
        .project_for_or_within(&local, None, request, 0.)
        .or_else(|_| surface.project_for_or_within(&local, Some(UVmm::new(0., 0.)), request, 0.))
        .is_ok_and(|uv| {
            let [du, dv] = surface.derivatives(uv);
            (isometry.rotation() * du.cross(dv)).dot(nurbs.normal(middle)) < 0.
        })
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_1_SQRT_2;

    use super::*;
    use crate::nurbs::KnotVector;

    const TOLERANCE: f64 = 1e-8;

    /// `profile`, points `(r, z)` with weights, turned a quarter of the way about z from x, as a
    /// NURBS of degree `degree` along the profile and a rational quadratic round the axis.
    fn revolved(profile: &[(f64, f64, f64)], degree: usize) -> NurbsSurface {
        let turn = [(1., 0., 1.), (1., 1., FRAC_1_SQRT_2), (0., 1., 1.)];
        let (points, weights): (Vec<_>, Vec<_>) = profile
            .iter()
            .flat_map(|&(r, z, w)| {
                turn.iter()
                    .map(move |&(x, y, t)| (Point3::new(r * x, r * y, z), w * t))
            })
            .unzip();
        let clamped = |degree: usize, count: usize| {
            let inner = count - degree - 1;
            let knots = std::iter::repeat_n(0., degree + 1)
                .chain((1..=inner).map(|i| i as f64 / (inner + 1) as f64))
                .chain(std::iter::repeat_n(1., degree + 1))
                .collect();
            KnotVector::new(knots, degree, false).expect("valid knots")
        };
        NurbsSurface::new(
            clamped(degree, profile.len()),
            clamped(2, 3),
            points,
            Some(weights),
        )
        .expect("valid control points")
    }

    #[test]
    fn a_bend_needs_a_resolved_plane_to_be_round() {
        let kind = |sine| {
            // A short quadratic arc with nearly parallel velocity and acceleration at its start.
            let width = 1e-5;
            let knots = KnotVector::new(vec![0., 0., 0., width, width, width], 2, false)
                .expect("quadratic knots");
            let curve = NurbsCurve::new(
                knots,
                vec![
                    Point3::ZERO,
                    Vector3::X * (0.5 * width),
                    Vector3::X * width + Vector3::new(1., sine, 0.) * (0.5 * width * width),
                ],
                None,
            )
            .expect("quadratic arc");
            Isocurve::of(&curve, 0.)
        };
        assert!(matches!(kind(0.5 * rounding::of(1.)), Isocurve::Other));
        assert!(matches!(
            kind(1.5 * rounding::of(1.)),
            Isocurve::Round { .. }
        ));
    }

    fn found(nurbs: &NurbsSurface) -> Option<(Surface, Point3, bool)> {
        Surface::recognised(nurbs, TOLERANCE)
            .map(|r| (r.surface, r.isometry.translation(), r.reversed))
    }

    /// How near a recognised shape's sizes and place may be to their closed forms: rounding.
    const SHAPE_ROUNDING: f64 = 1e-14;

    fn near(actual: f64, expected: f64) -> bool {
        (actual - expected).abs() <= SHAPE_ROUNDING * expected.abs().max(1.)
    }

    fn placed_at(origin: Point3, expected: Point3) -> bool {
        (origin - expected).length() <= SHAPE_ROUNDING * expected.length().max(1.)
    }

    #[test]
    fn a_quarter_tube_is_a_cylinder() {
        let tube = revolved(&[(2., 0., 1.), (2., 3., 1.)], 1);
        let (surface, origin, reversed) = found(&tube).expect("the tube is a cylinder");
        let Surface::Cylinder(cylinder) = surface else {
            panic!("{surface:?} is not a cylinder");
        };
        assert!(near(cylinder.radius(), 2.), "{cylinder:?}");
        assert!(placed_at(origin, Point3::new(0., 0., 1.5)), "{origin:?}");
        assert!(reversed);
    }

    #[test]
    fn a_widening_quarter_tube_is_a_cone() {
        let tube = revolved(&[(2., 0., 1.), (3., 3., 1.)], 1);
        let (surface, origin, reversed) = found(&tube).expect("the tube is a cone");
        let Surface::Cone(cone) = surface else {
            panic!("{surface:?} is not a cone");
        };
        // Widening by 1 over a height of 3.
        assert!(near(cone.radius(), 2.), "{cone:?}");
        assert!(near(cone.half_angle(), real::atan(1f64 / 3.)), "{cone:?}");
        assert!(placed_at(origin, Point3::ZERO), "{origin:?}");
        assert!(reversed);
    }

    #[test]
    fn a_quarter_ring_is_a_plane() {
        let ring = revolved(&[(1., 0., 1.), (3., 0., 1.)], 1);
        let (surface, origin, reversed) = found(&ring).expect("the ring is a plane");
        assert!(matches!(surface, Surface::Plane(_)), "{surface:?}");
        // The middle of the box round the ring's control points.
        let middle = 2f64.sqrt();
        assert!(
            placed_at(origin, Point3::new(middle, middle, 0.)),
            "{origin:?}"
        );
        assert!(!reversed);
    }

    #[test]
    fn a_turned_quarter_circle_is_a_sphere() {
        let cap = revolved(&[(2., 0., 1.), (2., 2., FRAC_1_SQRT_2), (0., 2., 1.)], 2);
        let (surface, origin, reversed) = found(&cap).expect("the cap is a sphere");
        let Surface::Sphere(sphere) = surface else {
            panic!("{surface:?} is not a sphere");
        };
        assert!(near(sphere.radius(), 2.), "{sphere:?}");
        assert!(placed_at(origin, Point3::ZERO), "{origin:?}");
        assert!(reversed);
    }

    #[test]
    fn a_turned_circle_off_the_axis_is_a_torus() {
        let tube = revolved(&[(6., 0., 1.), (6., 1., FRAC_1_SQRT_2), (5., 1., 1.)], 2);
        let (surface, origin, reversed) = found(&tube).expect("the tube is a torus");
        let Surface::Torus(torus) = surface else {
            panic!("{surface:?} is not a torus");
        };
        assert!(near(torus.major_radius(), 5.), "{torus:?}");
        assert!(near(torus.minor_radius(), 1.), "{torus:?}");
        assert!(placed_at(origin, Point3::ZERO), "{origin:?}");
        assert!(reversed);
    }

    /// A cubic profile, neither straight nor round, turned about the axis.
    #[test]
    fn a_turned_cubic_is_a_surface_of_revolution() {
        // How far its profile reaches from the axis, where it is placed, and whether its normal
        // is the other way.
        const EXPECTED: (f64, [f64; 3], bool) = (
            3.,
            [1.79745944201195e-17, -1.903283973405238e-17, 1.5],
            true,
        );
        let bulb = revolved(
            &[(2., 0., 1.), (3., 1., 1.), (2.5, 2., 1.), (3., 3., 1.)],
            3,
        );
        let (surface, origin, reversed) = found(&bulb).expect("the bulb is turned");
        let Surface::Revolution(revolution) = surface else {
            panic!("{surface:?} is not a surface of revolution");
        };
        assert_eq!((revolution.u_scale(), origin.into(), reversed), EXPECTED);
    }

    #[test]
    fn a_different_parameterisation_does_not_add_to_the_sampled_surface_gap() {
        let tube = revolved(&[(2., 0., 1.), (2., 3., 1.)], 1);
        // The same cylinder with a quadratic height along its meridian.
        let knots =
            KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("quadratic knots");
        let profile = NurbsCurve::new(
            knots,
            vec![
                Point2::new(2., 0.),
                Point2::new(2., 0.25),
                Point2::new(2., 3.),
            ],
            None,
        )
        .expect("valid meridian");
        let profile =
            Curve::Nurbs(crate::geometry::NurbsCurve::new(profile).expect("bounded meridian"));
        let candidate = Revolution::new(profile, Isometry2::IDENTITY).expect("positive radius");
        let gap = within(
            &tube,
            &candidate.into(),
            &golf_spaces::Rigid::IDENTITY,
            1e-4,
        )
        .expect("coincident cylinders");
        assert!(gap <= rounding::of(3.), "{gap}");
    }

    /// A saddle has straight isocurves both ways, but is not flat.
    #[test]
    fn a_saddle_is_not_recognised() {
        let saddle = NurbsSurface::new(
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid"),
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid"),
            vec![
                Point3::new(0., 0., 0.),
                Point3::new(0., 1., 0.),
                Point3::new(1., 0., 0.),
                Point3::new(1., 1., 1.),
            ],
            None,
        )
        .expect("a bilinear patch is valid");
        assert!(found(&saddle).is_none());
    }
}
