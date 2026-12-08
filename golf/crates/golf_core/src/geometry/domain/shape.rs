/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! How far round its axis a face turns, how far from the axis it reaches, and which way it bends.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_spaces::Coords;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::Domain;
use super::Location;
use crate::geometry::Surface;
use crate::geometry::UVmm;

/// How many cells each way the grid of points a face's bend is sampled at has.
const BEND_CELLS: usize = 16;

// A cross component takes two products and a subtraction, a dot takes three products and
// two additions. Normalizing adds a dot, a square root and a division. Sixteen epsilons
// cover this chain and the final product and quotient on evaluated derivatives.
const FORM_ROUNDING: f64 = 16. * f64::EPSILON;

/// Which way a face bends, against the normal pointing out of its material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curvature {
    /// Level both ways, within the tolerance asked for.
    Flat,
    /// Bending away from the normal one way or both, and towards it neither: the outside of a boss
    /// or a ball.
    Convex,
    /// Bending towards the normal one way or both, and away from it neither: a bore, or a fillet in
    /// an inside corner.
    Concave,
    /// Bending away from the normal one way and towards it the other.
    Saddle,
    /// One of the others at some points and another at others.
    Varies,
}

/// How far round its axis, in radians, a face of a cylinder, cone, sphere, torus or surface of
/// revolution turns: a whole turn where it wraps round, and otherwise the range of `u` its loops'
/// parameter box holds, which may be a little wider than the face where a loop curves in `u`.
/// `None` for other surfaces and a face with no loops.
pub fn angular_range(surface: &Surface, domain: &Domain) -> Option<f64> {
    let per_radian = u_per_radian(surface)?;
    let (lo, hi) = domain.parameter_box()?;
    Some(match domain.wraps(0) {
        true => TAU,
        false => ((hi.x - lo.x) / per_radian).min(TAU),
    })
}

/// How far `u` runs for a radian round the axis of a cylinder, cone, sphere, torus or surface of
/// revolution; `None` for other surfaces.
pub(in crate::geometry) fn u_per_radian(surface: &Surface) -> Option<f64> {
    match surface {
        Surface::Cylinder(c) => Some(c.radius()),
        Surface::Cone(c) => Some(c.u_scale()),
        Surface::Sphere(s) => Some(s.radius()),
        Surface::Torus(t) => Some(t.major_radius()),
        Surface::Revolution(r) => Some(r.u_scale()),
        _ => None,
    }
}

/// Which way the face bends against its outward normal, the surface's where `same_sense`. A
/// principal curvature counts as level where an arc of it as long as the diagonal of the face's
/// parameter box strays no more than `tolerance` from its chord. A torus face whose parameter box
/// reaches both halves of the tube [`Varies`](Curvature::Varies); surfaces other than planes, cylinders, cones and
/// spheres are judged at a grid of points inside the face, which may miss a region between them.
/// `None` for a face with no loops, and for a surface with no second derivatives.
pub fn curvature(
    surface: &Surface,
    same_sense: bool,
    domain: &Domain,
    tolerance: f64,
) -> Option<Curvature> {
    let (lo, hi) = domain.parameter_box()?;
    let reach = (hi - lo).length();
    let at = |uv: UVmm| bend(surface, uv, same_sense, reach, tolerance);
    if let Surface::Torus(t) = surface {
        // The tube's outer half, within a quarter turn of its outermost point, bends the same way
        // along and round it, and its inner half a different way each; a grid of points could
        // miss a narrow strip of one half beside the other.
        let (from, to) = (lo.y / t.minor_radius(), hi.y / t.minor_radius());
        let next_half = FRAC_PI_2 + PI * (((from - FRAC_PI_2) / PI).floor() + 1.);
        if domain.wraps(1) || next_half < to {
            return Some(Curvature::Varies);
        }
    }
    match surface {
        Surface::Plane(_) => Some(Curvature::Flat),
        Surface::Cylinder(_) | Surface::Cone(_) | Surface::Sphere(_) => {
            at(domain.interior_point()?)
        }
        _ => {
            surface.partial_derivatives::<3>(domain.interior_point()?)?;
            let cell = (hi - lo) / BEND_CELLS as f64;
            let mut found = None;
            for i in 0..BEND_CELLS {
                for j in 0..BEND_CELLS {
                    let uv = UVmm(
                        lo + Vector2::new(cell.x * (i as f64 + 0.5), cell.y * (j as f64 + 0.5)),
                    );
                    if domain.locate(uv, 0.) != Location::Inside {
                        continue;
                    }
                    let Some(bend) = at(uv) else {
                        continue;
                    };
                    found = match found {
                        Some(seen) if seen != bend => return Some(Curvature::Varies),
                        _ => Some(bend),
                    };
                }
            }
            found.or_else(|| at(domain.interior_point()?))
        }
    }
}

/// Which way the surface bends at `uv`, as [`curvature`] counts it; `None` where it has no
/// second derivatives or no normal.
fn bend(
    surface: &Surface,
    uv: UVmm,
    same_sense: bool,
    reach: f64,
    tolerance: f64,
) -> Option<Curvature> {
    let curved = |radius: f64, cosine: f64| {
        let k = if same_sense { -cosine } else { cosine } / radius;
        [(0., 0.), (k, FORM_ROUNDING * k.abs())]
    };
    let [low, high] = match surface {
        Surface::Plane(_) => [(0., 0.); 2],
        Surface::Cylinder(c) => curved(c.radius(), 1.),
        Surface::Cone(c) => {
            let radius = uv.v().mul_add(c.slope(), c.radius()).abs();
            if radius == 0. {
                return None;
            }
            curved(radius, real::cos(c.half_angle()))
        }
        _ => Forms::at(surface, uv, same_sense).ok()?.principal(),
    };
    // An arc of curvature `k` and chord `c` strays `k c² / 8` from it.
    let way = |(k, error): (f64, f64)| {
        let sag = reach * reach / 8.;
        if (k.abs() + error) * sag <= tolerance {
            Some(0)
        } else if (k.abs() - error) * sag > tolerance {
            Some(if k < 0. { -1 } else { 1 })
        } else {
            None
        }
    };
    Some(match (way(low)?, way(high)?) {
        (0, 0) => Curvature::Flat,
        (a, b) if a <= 0 && b <= 0 => Curvature::Convex,
        (a, b) if a >= 0 && b >= 0 => Curvature::Concave,
        _ => Curvature::Saddle,
    })
}

/// A surface's first and second fundamental forms at a point, in the surface's own frame, the
/// second against the normal out of the face. A curvature is negative where the surface bends away
/// from that normal.
pub(in crate::geometry) struct Forms {
    derivatives: [Vector3; 2],
    normal: Vector3,
    jacobian: f64,
    /// `E`, `F` and `G`.
    first: [f64; 3],
    /// `L`, `M` and `N`.
    second: [f64; 3],
}

/// Why a surface has no fundamental forms at a point.
#[derive(Debug)]
pub(in crate::geometry) enum NoForms {
    NoSecondDerivatives,
    IllConditioned,
    NoNormal,
}

impl Forms {
    /// The forms at `uv`, the normal the surface's where `same_sense`.
    pub(in crate::geometry) fn at(
        surface: &Surface,
        uv: UVmm,
        same_sense: bool,
    ) -> Result<Self, NoForms> {
        let d = surface
            .partial_derivatives::<3>(uv)
            .ok_or(NoForms::NoSecondDerivatives)?;
        let (su, sv) = (d[1][0], d[0][1]);
        let cross = su.cross(sv);
        let normal = cross
            .try_normalize_over(rounding::of(su.length() * sv.length()))
            .ok_or(NoForms::NoNormal)?
            * match same_sense {
                true => 1.,
                false => -1.,
            };
        // Curvature divides quadratic forms by the squared Jacobian. Their numerator
        // can lose all its digits when sin² of the derivative angle is below rounding.
        let gram_scale = su.length_squared() * sv.length_squared();
        if cross.length_squared() <= rounding::of(gram_scale) {
            return Err(NoForms::IllConditioned);
        }
        Ok(Self {
            derivatives: [su, sv],
            jacobian: cross.dot(normal),
            normal,
            first: [su.dot(su), su.dot(sv), sv.dot(sv)],
            second: [
                d[2][0].dot(normal),
                d[1][1].dot(normal),
                d[0][2].dot(normal),
            ],
        })
    }

    pub(in crate::geometry) fn normal(&self) -> Vector3 {
        self.normal
    }

    /// Each principal curvature with its absolute rounding error, the lower curvature first.
    fn principal(&self) -> [(f64, f64); 2] {
        let ([e, f, g], [l, m, n]) = (self.first, self.second);
        let area = self.jacobian * self.jacobian;
        let mean = (e * n - 2. * f * m + g * l) / (2. * area);
        let gauss = (l * n - m * m) / area;
        let spread = (mean * mean - gauss).max(0.).sqrt();
        let area_error =
            2. * FORM_ROUNDING * self.derivatives[0].length() * self.derivatives[1].length()
                / self.jacobian.abs();
        let mean_error = mean.abs() * area_error
            + FORM_ROUNDING * ((e * n).abs() + (2. * f * m).abs() + (g * l).abs()) / (2. * area);
        let gauss_error = gauss.abs() * area_error + FORM_ROUNDING * ((l * n).abs() + m * m) / area;
        let disc_error = mean_error * (2. * mean.abs() + mean_error)
            + gauss_error
            + FORM_ROUNDING * (mean * mean + gauss.abs());
        // The largest square-root change is on the lower side, clipped at zero.
        let spread_error = if spread * spread > disc_error {
            disc_error / (spread + (spread * spread - disc_error).sqrt())
        } else {
            disc_error.sqrt()
        };
        [mean - spread, mean + spread].map(|k| (k, mean_error + spread_error))
    }

    /// The normal curvature along `direction`, with its rounding error.
    pub(in crate::geometry) fn along(&self, direction: Vector3) -> Result<(f64, f64), NoForms> {
        let [su, sv] = self.derivatives;
        let [l, m, n] = self.second;
        let tangent = self.normal.cross(direction);
        let length = tangent.length_squared();
        if length <= rounding::squared(rounding::of(direction.length())) || !length.is_finite() {
            return Err(NoForms::NoNormal);
        }
        let jacobian = self.jacobian;
        let a = tangent.dot(sv) / jacobian;
        let b = -tangent.dot(su) / jacobian;
        let terms = [l * a * a, 2. * m * a * b, n * b * b];
        let k = terms.iter().sum::<f64>() / length;
        let scale = self.derivatives.map(|s| s.length());
        let j = jacobian.abs();
        let conditioning = scale[0] * scale[1] / j;
        let normal_error = FORM_ROUNDING * conditioning;
        let tangent_error = (normal_error + FORM_ROUNDING) * direction.length();
        let component_error = |coordinate: f64, derivative: f64| {
            derivative * (tangent_error + FORM_ROUNDING * tangent.length()) / j
                + coordinate.abs() * normal_error
        };
        let da = component_error(a, scale[1]);
        let db = component_error(b, scale[0]);
        let numerator_error = FORM_ROUNDING * terms.map(f64::abs).iter().sum::<f64>()
            + l.abs() * da * (2. * a.abs() + da)
            + 2. * m.abs() * (a.abs() * db + b.abs() * da + da * db)
            + n.abs() * db * (2. * b.abs() + db);
        let length_error =
            tangent_error * (2. * tangent.length() + tangent_error) + FORM_ROUNDING * length;
        if length_error >= length {
            return Err(NoForms::IllConditioned);
        }
        Ok((
            k,
            (numerator_error + k.abs() * length_error) / (length - length_error),
        ))
    }
}

/// The least and greatest distance, in millimetres, from the axis of a cylinder, cone or torus
/// face of `surface` over `domain`; `None` for other surfaces.
pub(in crate::geometry) fn radial_range(surface: &Surface, domain: &Domain) -> Option<(f64, f64)> {
    let (lo, hi) = domain.parameter_box()?;
    match surface {
        Surface::Cylinder(c) => Some((c.radius(), c.radius())),
        Surface::Cone(c) => {
            let [a, b] = [lo.y, hi.y].map(|v| (c.radius() + v * c.slope()).abs());
            Some((a.min(b), a.max(b)))
        }
        Surface::Torus(t) => {
            let (big, small) = (t.major_radius(), t.minor_radius());
            let (from, to) = (lo.y / small, hi.y / small);
            let rho = |angle: f64| big + small * real::cos(angle);
            let (near, far) = (rho(from).min(rho(to)), rho(from).max(rho(to)));
            Some((
                match turns_through(from, to, PI) {
                    true => big - small,
                    false => near,
                },
                match turns_through(from, to, 0.) {
                    true => big + small,
                    false => far,
                },
            ))
        }
        _ => None,
    }
}

/// Whether an angle a whole number of turns from `angle` lies from `from` to `to`.
pub(in crate::geometry) fn turns_through(from: f64, to: f64, angle: f64) -> bool {
    angle + TAU * ((from - angle) / TAU).ceil() <= to
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skew_patch(shear: f64) -> Surface {
        // S(u,v) = (u+v, s*v, (u+v)^2/2), as a biquadratic Bezier patch.
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("quadratic Bezier knots");
        let points = (0..3)
            .flat_map(|i| {
                (0..3).map(move |j| {
                    let (u, v) = (f64::from(i) / 2., f64::from(j) / 2.);
                    let z = (f64::from(i == 2) + f64::from(j == 2)) / 2. + u * v;
                    Vector3::new(u + v, shear * v, z)
                })
            })
            .collect();
        let patch = crate::nurbs::NurbsSurface::new(knots.clone(), knots, points, None)
            .expect("three by three control net");
        Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(patch)))
    }

    #[test]
    fn a_cone_near_its_apex_keeps_the_curvature_of_its_small_radius() {
        let cone = crate::geometry::Cone::new(1e6, real::atan(0.1)).expect("regular cone");
        let v = -9_999_999.99_f64;
        let rho = v.mul_add(cone.slope(), cone.radius());
        let rounded = cone.radius() + v * cone.slope();
        let cosine = real::cos(cone.half_angle());
        let tolerance = (cosine / rho + cosine / rounded) / 16.;
        let expected = if rho < rounded {
            Curvature::Convex
        } else {
            Curvature::Flat
        };
        assert_ne!(rho, rounded);
        assert_eq!(
            bend(&Surface::Cone(cone), UVmm::new(0., v), true, 1., tolerance),
            Some(expected)
        );
    }

    #[test]
    fn curvature_above_the_gram_cutoff_needs_a_resolved_numerator() {
        let surface = skew_patch(1.01e-6);
        let uv = UVmm::new(0., 0.);
        let forms = Forms::at(&surface, uv, true).expect("independent derivatives");
        let (k, error) = forms
            .along(Vector3::new(0.001, 1., 0.))
            .expect("finite curvature interval");
        assert!(k.abs() <= error && (k - 1e-6 / (1. + 1e-6)).abs() <= error);
        assert_eq!(forms.along(Vector3::X).expect("resolved curvature").0, 1.);
        assert_eq!(bend(&surface, uv, true, 10., 1e-3), None);
    }

    #[test]
    fn curved_skew_patch_has_unresolved_curvature() {
        let surface = skew_patch(1e-10);
        assert!(matches!(
            Forms::at(&surface, UVmm::new(0., 0.), true),
            Err(NoForms::IllConditioned)
        ));
    }

    #[test]
    fn curvature_along_a_direction_needs_a_resolved_tangent_component() {
        let forms = Forms::at(
            &Surface::Plane(crate::geometry::Plane),
            UVmm::new(0., 0.),
            true,
        )
        .expect("the plane has two independent derivatives");
        let rounding = rounding::of(1.);
        assert!(matches!(
            forms.along(Vector3::Z + Vector3::X * (rounding / 2.)),
            Err(NoForms::NoNormal)
        ));
        assert_eq!(
            forms
                .along(Vector3::Z + Vector3::X * (2. * rounding))
                .expect("resolved tangent"),
            (0., 0.)
        );
    }
}
