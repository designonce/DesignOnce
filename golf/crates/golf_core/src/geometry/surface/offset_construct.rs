/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::f64::consts::FRAC_PI_2;
use std::f64::consts::PI;
use std::sync::Arc;

use golf_spaces::Coords;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Vector2;
use golf_spaces::rounding;
use golf_spaces::rounding::Sign;

use super::Cone;
use super::Cylinder;
use super::Extrusion;
use super::Offset;
use super::OffsetBases;
use super::OffsetOptions;
use super::Plane;
use super::Revolution;
use super::Sphere;
use super::Surface;
use super::Torus;
use super::TurnedOver;
use super::offset;
use super::offset_bounds::Bounded;
use crate::geometry::Circle;
use crate::geometry::Curve;
use crate::geometry::GeometryError;
use crate::geometry::NurbsCurve;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::Sinusoid;
use crate::geometry::UVmm;

/// A map from a surface's parameters to those of its offset: each parameter scaled, then moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetParameters {
    scale: Vector2,
    translation: Vector2,
}

impl OffsetParameters {
    /// The map that leaves the parameters as they are.
    pub const IDENTITY: Self = Self {
        scale: Vector2::ONE,
        translation: Vector2::ZERO,
    };

    /// The factor each parameter is multiplied by; negative where it runs the other way.
    pub fn scale(&self) -> Vector2 {
        self.scale
    }

    /// What is added to each parameter after it is scaled.
    pub fn translation(&self) -> Vector2 {
        self.translation
    }

    /// Whether a face must flip `same_sense` when its pcurves use this map.
    pub fn reverses_orientation(&self) -> bool {
        self.scale.x.is_sign_negative() != self.scale.y.is_sign_negative()
    }

    /// Source parameters to the reduced surface; nonfinite inputs or results return `None`.
    pub fn apply(&self, uv: UVmm) -> Option<UVmm> {
        let mapped = uv.0 * self.scale + self.translation;
        (uv.0.is_finite() && mapped.is_finite()).then_some(UVmm(mapped))
    }

    /// The reduced surface's parameters `uv` back to the source's; nonfinite inputs or results
    /// return `None`.
    pub fn inverse(&self, uv: UVmm) -> Option<UVmm> {
        let mapped = (uv.0 - self.translation) / self.scale;
        (uv.0.is_finite() && mapped.is_finite()).then_some(UVmm(mapped))
    }

    /// The map back from the reduced surface's parameters to the source's.
    pub fn inverted(&self) -> Self {
        Self {
            scale: Vector2::ONE / self.scale,
            translation: -self.translation / self.scale,
        }
    }

    /// `source` mapped onto the reduced surface, with the same parameter and span: as it is where
    /// the map changes nothing, and otherwise exactly for lines, conics, sinusoids, spirals, NURBS
    /// and mapped curves of these, a line or conic as a sinusoid;
    /// [`UnsupportedCurve`](GeometryError::UnsupportedCurve) for other kinds.
    pub fn pcurve(&self, source: &Pcurve) -> Result<Pcurve, GeometryError> {
        let isometry = source.isometry();
        if self.scale == Vector2::ONE && self.translation == Vector2::ZERO {
            return Ok(source.clone());
        }
        if let Some(wave) = source.curve().sinusoid() {
            let transform = |v| (isometry.rotation() * v) * self.scale;
            let wave = Sinusoid::new(
                transform(wave.d()),
                transform(wave.a()),
                transform(wave.b()),
                wave.omega(),
                wave.span(),
            )?;
            let translation = isometry.translation() * self.scale + self.translation;
            if !translation.is_finite() {
                return Err(GeometryError::Coefficient);
            }
            return Pcurve::at_origin(
                Curve::Sinusoid(wave),
                golf_spaces::Rigid::new(Isometry2::from_translation(translation))?,
                source.origin(),
            );
        }
        let Curve::Nurbs(curve) = source.curve() else {
            let translation = isometry.translation() * self.scale + self.translation;
            if !translation.is_finite() {
                return Err(GeometryError::Coefficient);
            }
            return Pcurve::at_origin(
                linearly_mapped(source.curve(), |v| (isometry.rotation() * v) * self.scale)?,
                golf_spaces::Rigid::new(Isometry2::from_translation(translation))?,
                source.origin(),
            );
        };
        let net = curve
            .spline()
            .homogeneous()
            .iter()
            .map(|h| crate::nurbs::Homogeneous {
                weighted: (isometry.rotation() * h.weighted + isometry.translation() * h.weight)
                    * self.scale
                    + self.translation * h.weight,
                weight: h.weight,
            })
            .collect();
        let mapped = crate::nurbs::Spline::from_homogeneous(curve.spline().knots().clone(), net)?;
        Pcurve::at_origin(
            NurbsCurve::new(mapped)?.into(),
            golf_spaces::Rigid::IDENTITY,
            source.origin(),
        )
    }
}

/// `curve` with the linear `map` applied to each of its points, at the same `u`: a line or conic as
/// a sinusoid, a mapped curve with its shape mapped;
/// [`UnsupportedCurve`](GeometryError::UnsupportedCurve) for a polyline, whose `u` is its length,
/// and for curves of coordinates.
fn linearly_mapped(
    curve: &Curve<Vector2>,
    map: impl Fn(Vector2) -> Vector2 + Copy,
) -> Result<Curve<Vector2>, GeometryError> {
    if let Some(wave) = curve.sinusoid() {
        return Ok(Curve::Sinusoid(Sinusoid::new(
            map(wave.d()),
            map(wave.a()),
            map(wave.b()),
            wave.omega(),
            wave.span(),
        )?));
    }
    Ok(match curve {
        Curve::Nurbs(n) => {
            let nurbs = n.spline();
            let net = nurbs
                .homogeneous()
                .iter()
                .map(|h| crate::nurbs::Homogeneous {
                    weighted: map(h.weighted),
                    weight: h.weight,
                })
                .collect();
            let mapped = crate::nurbs::Spline::from_homogeneous(nurbs.knots().clone(), net)?;
            Curve::Nurbs(NurbsCurve::new(mapped)?)
        }
        Curve::Spiral(s) => Curve::Spiral(s.mapped(map)?),
        Curve::Mapped(m) => Curve::Mapped(m.reshaped(linearly_mapped(m.shape(), map)?)?),
        Curve::Line(_)
        | Curve::Circle(_)
        | Curve::Ellipse(_)
        | Curve::Sinusoid(_)
        | Curve::Polyline(_)
        | Curve::Coordinates(_) => return Err(GeometryError::UnsupportedCurve),
    })
}

/// A surface moved along its normal, as [`offset_surface`] gives it.
#[derive(Clone, Debug)]
pub struct OffsetSurface {
    /// In the source surface's local coordinate frame.
    pub surface: Placed<Surface>,
    /// The map from the source surface's parameters to the returned surface's.
    pub parameters: OffsetParameters,
    /// The rectangle on the returned surface, ordered even when an axis is reversed.
    pub domain: [UVmm; 2],
    /// Along how many principal directions of the surface moved the result is past its radius of
    /// curvature: of the base, or of an offset's own base where the offset is moved by the sum of
    /// the distances.
    pub turned_over: TurnedOver,
}

/// `base` over `range` moved by `distance` along its normal: as the same kind where the offset of a
/// plane, cylinder, cone, sphere, ring torus or turned arc is one, or the base itself for a
/// distance of zero; otherwise an [`Offset`] of a base [`OffsetOptions::bases`] takes, and
/// [`UnsupportedOffset`](GeometryError::UnsupportedOffset) for other bases. With
/// [`OffsetBases::Every`], an offset is its own base moved by the sum of the distances, over the
/// part of the range inside its rectangle. A range past an open side of a NURBS's domain or past a
/// sphere's poles, and with [`OffsetBases::Every`] past the sides an extrusion, revolution, loft or
/// sweep has bounds over, is cut back to it.
pub fn offset_surface(
    base: Arc<Surface>,
    distance: f64,
    range: [UVmm; 2],
    options: &OffsetOptions,
) -> Result<OffsetSurface, GeometryError> {
    offset::check_offset(distance, range)?;
    if let (Surface::Offset(inner), OffsetBases::Every) = (base.as_ref(), options.bases)
        && distance != 0.
    {
        // An offset's normal is its base's, or its reverse all over.
        let along = inner.distance() + inner.normal_sense()? * distance;
        let [a, b] = inner.rectangle();
        let cut = [UVmm(range[0].0.max(a.0)), UVmm(range[1].0.min(b.0))];
        return offset_surface(inner.base().clone(), along, cut, options);
    }
    let range = within_sides(&base, range, options.bases)?;
    let [lo, hi] = range;
    let mut parameters = OffsetParameters {
        scale: Vector2::ONE,
        translation: Vector2::ZERO,
    };
    let mut turned_over = TurnedOver::Neither;
    let mut placement = Isometry3::IDENTITY;
    let radius = |r: f64| {
        let result = r + distance;
        match rounding::sign(result, rounding::of(r + distance.abs())) {
            Sign::Positive | Sign::Negative if result.is_finite() => Ok(result),
            _ => Err(GeometryError::OffsetRegularity),
        }
    };
    let surface = if distance == 0. {
        if let Surface::Offset(offset) = base.as_ref() {
            turned_over = offset.turned_over()?;
        }
        base.as_ref().clone()
    } else {
        match base.as_ref() {
            Surface::Plane(_) => {
                placement = Isometry3::translation(0., 0., distance);
                Plane.into()
            }
            Surface::Cylinder(c) => {
                let signed = radius(c.radius())?;
                let r = signed.abs();
                parameters.scale.x = r / c.radius();
                if signed < 0. {
                    parameters.translation.x = PI * r;
                    turned_over = TurnedOver::One;
                }
                Cylinder::new(r)?.into()
            }
            Surface::Cone(c) => {
                let (placed, cone, scale) = offset_cone(c, distance, lo.v(), hi.v())?;
                placement = placed;
                parameters.scale.x = scale;
                cone.into()
            }
            Surface::Sphere(s) => {
                let signed = radius(s.radius())?;
                let r = signed.abs();
                parameters.scale = Vector2::splat(r / s.radius());
                if signed < 0. {
                    parameters.translation.x = PI * r;
                    parameters.scale.y = -parameters.scale.y;
                    turned_over = TurnedOver::Both;
                }
                Sphere::new(r)?.into()
            }
            Surface::Torus(t) => {
                let signed = radius(t.minor_radius())?;
                let r = signed.abs();
                if t.major_radius() - r <= rounding::of(t.major_radius() + r) {
                    let offset = Offset::new(base.clone(), distance, range, options)?;
                    turned_over = offset.turned_over()?;
                    offset.into()
                } else {
                    parameters.scale.y = r / t.minor_radius();
                    // The tube turns over; round the axis, the circles stay on the axis's side.
                    if signed < 0. {
                        parameters.translation.y = PI * r;
                        turned_over = TurnedOver::One;
                    }
                    Torus::new(t.major_radius(), r)?.into()
                }
            }
            Surface::Revolution(turned) => match turned.profile() {
                Curve::Circle(arc) => {
                    let (offset, scale) = offset_turned_arc(turned, arc, distance, lo.v(), hi.v())?;
                    parameters.scale = scale;
                    offset.into()
                }
                _ => {
                    let offset = Offset::new(base.clone(), distance, range, options)?;
                    turned_over = offset.turned_over()?;
                    offset.into()
                }
            },
            _ => {
                let offset = Offset::new(base, distance, range, options)?;
                turned_over = offset.turned_over()?;
                offset.into()
            }
        }
    };
    if !parameters.scale.is_finite() || parameters.scale.x == 0. || parameters.scale.y == 0. {
        return Err(GeometryError::Coefficient);
    }
    let [lo, hi] = match &surface {
        Surface::Offset(offset) if distance != 0. => offset.rectangle(),
        _ => [lo, hi],
    };
    let a = parameters.apply(lo).ok_or(GeometryError::Coefficient)?;
    let b = parameters.apply(hi).ok_or(GeometryError::Coefficient)?;
    let domain = [UVmm(a.0.min(b.0)), UVmm(a.0.max(b.0))];
    if domain[0].u() >= domain[1].u()
        || domain[0].v() >= domain[1].v()
        || !(domain[1].0 - domain[0].0).is_finite()
    {
        return Err(GeometryError::SurfaceDomain);
    }
    if distance != 0. && !matches!(surface, Surface::Offset(_)) {
        for corner in 0..4 {
            let uv = UVmm::new(domain[corner & 1].u(), domain[corner >> 1].v());
            let at = surface
                .partial_derivatives::<3>(uv)
                .ok_or(GeometryError::Coefficient)?;
            if at.iter().flatten().any(|d| !d.is_finite())
                || !placement.transform_point(at[0][0]).is_finite()
            {
                return Err(GeometryError::Coefficient);
            }
        }
    }
    Ok(OffsetSurface {
        surface: Placed::new(surface, golf_spaces::Rigid::new(placement)?),
        parameters,
        domain,
        turned_over,
    })
}

/// `extrusion` over `range` moved by `distance` along its normal, as an [`Offset`] of it with an
/// open NURBS section carried on `margin[0]` of its `u` past each end, along the polynomials of
/// its end spans, so that the map moves `u` by that margin. The offset is over the whole of the
/// section's `u` and over `range` grown by `margin[1]` along `v`. Where the section cannot be
/// carried on, the offset is of the extrusion as it is.
///
/// # Errors
///
/// [`OffsetRegularity`](GeometryError::OffsetRegularity) where the offset is turned over, and the
/// errors of [`Offset::new`] with [`OffsetBases::Every`].
pub fn offset_extrusion(
    extrusion: &Extrusion,
    distance: f64,
    range: [UVmm; 2],
    [margin, height]: [f64; 2],
) -> Result<OffsetSurface, GeometryError> {
    offset::check_offset(distance, range)?;
    // Carried on in spans of their own, the section has knots of single multiplicity at its old
    // ends, which its derivatives do not jump across.
    let carried_on = match extrusion.section() {
        Curve::Nurbs(section) if margin > 0. && !section.spline().knots().is_closed() => section
            .spline()
            .extended_in_pieces(margin, margin, 1)
            .ok()
            .and_then(|longer| NurbsCurve::new(longer).ok())
            .map(|longer| (Curve::Nurbs(longer), margin)),
        _ => None,
    };
    let (section, shift) = carried_on.unwrap_or_else(|| (extrusion.section().clone(), 0.));
    let span = section.span();
    let longer = Extrusion::from_placed(section, extrusion.placed())?;
    let [lo, hi] = range;
    let whole = [
        UVmm::new(0., lo.v() - height.max(0.)),
        UVmm::new(span, hi.v() + height.max(0.)),
    ];
    let options = OffsetOptions {
        bases: OffsetBases::Every,
        ..OffsetOptions::default()
    };
    let offset = Offset::new(Arc::new(longer.into()), distance, whole, &options)?;
    if offset.turned_over()? != TurnedOver::Neither {
        return Err(GeometryError::OffsetRegularity);
    }
    Ok(OffsetSurface {
        surface: Placed::new(offset.into(), golf_spaces::Rigid::IDENTITY),
        parameters: OffsetParameters {
            scale: Vector2::ONE,
            translation: Vector2::new(shift, 0.),
        },
        domain: whole,
        turned_over: TurnedOver::Neither,
    })
}

fn within_sides(
    surface: &Surface,
    range: [UVmm; 2],
    bases: OffsetBases,
) -> Result<[UVmm; 2], GeometryError> {
    let bounded = match bases {
        OffsetBases::Every => Bounded::new(surface).ok(),
        OffsetBases::TorusAndSmoothNurbs => None,
    };
    let (min, max) = match (surface, bounded) {
        (_, Some(bounded)) => {
            let [min, max] = bounded.domain();
            (min, max)
        }
        (Surface::Nurbs(n), None) => {
            let (min, max) = n.spline().domain();
            let open = n.periods().map(|p| p.is_none());
            let side = |at: Vector2, unbounded: f64| {
                Vector2::from_fn(|i| if open[i] { at[i] } else { unbounded })
            };
            (side(min, f64::NEG_INFINITY), side(max, f64::INFINITY))
        }
        (Surface::Sphere(s), None) => {
            let pole = FRAC_PI_2 * s.radius();
            (
                Vector2::new(f64::NEG_INFINITY, -pole),
                Vector2::new(f64::INFINITY, pole),
            )
        }
        _ => return Ok(range),
    };
    let [lo, hi] = range;
    let cut = [UVmm(lo.0.max(min)), UVmm(hi.0.min(max))];
    if cut[0].u() >= cut[1].u() || cut[0].v() >= cut[1].v() {
        return Err(GeometryError::SurfaceDomain);
    }
    Ok(cut)
}

/// The offset of `turned`, an arc turned about z, over the arc's parameters `from` to `to`: the arc
/// about the same centre, its radius grown by `distance` where it turns anticlockwise and shrunk
/// where it turns clockwise, turned about z. `v` is scaled with the radius and `u` with the
/// furthest the profile is from the axis. An arc that shrinks to its centre, or whose part over the
/// range, before or after the offset, crosses the axis, is
/// [`OffsetRegularity`](GeometryError::OffsetRegularity).
fn offset_turned_arc(
    turned: &Revolution,
    arc: &Circle,
    distance: f64,
    from: f64,
    to: f64,
) -> Result<(Revolution, Vector2), GeometryError> {
    let sign = arc.arc().signum();
    let radius = arc.radius() + sign * distance;
    let size = arc.radius() + distance.abs();
    if !(radius.is_finite() && radius > rounding::of(size)) {
        return Err(GeometryError::OffsetRegularity);
    }
    let placed = turned.placed();
    // The angles about the arc's centre, from x, of the range's ends: where the cosine is least,
    // the arc is nearest the axis.
    let first = placed.rotation() * Vector2::X;
    let turn = golf_spaces::real::atan2(first.y, first.x);
    let [a, b] = [from, to].map(|v| turn + sign * v / arc.radius());
    let [least, _] =
        offset::cosine_range([a.min(b), a.max(b)]).ok_or(GeometryError::Coefficient)?;
    let rounding = rounding::of(size.max(placed.translation().x.abs()));
    if placed.translation().x + arc.radius() * least < -rounding
        || placed.translation().x + radius * least <= rounding
    {
        return Err(GeometryError::OffsetRegularity);
    }
    let scale = radius / arc.radius();
    let offset = Revolution::from_placed(
        Curve::Circle(Circle::new(radius, arc.arc() * scale)?),
        placed,
    )?;
    let u_scale = offset.u_scale() / turned.u_scale();
    Ok((offset, Vector2::new(u_scale, scale)))
}

/// The offset of `cone` over heights `from` to `to`: the same cone moved along its axis by
/// `-σ·d·sin α`, with radius `r + σ·d·cos α` at `v = 0`, where `σ` is the sign of the radius over
/// the range and `α` the half angle; `v` is kept and `u` scaled. A range across the apex, or an
/// offset that reaches it, is [`OffsetRegularity`](GeometryError::OffsetRegularity).
fn offset_cone(
    cone: &Cone,
    distance: f64,
    from: f64,
    to: f64,
) -> Result<(Isometry3, Cone, f64), GeometryError> {
    let radius_at_v = |v: f64| cone.radius() + v * cone.slope();
    let ends = [radius_at_v(from), radius_at_v(to)];
    let size = (cone.radius().abs() + distance.abs())
        .max(rounding::range_size(from, to) * cone.slope().abs());
    let rounding = rounding::of(size);
    // The side of the apex the range is on, from its end further from the apex.
    let sign = match ends[0].abs() >= ends[1].abs() {
        true => ends[0].signum(),
        false => ends[1].signum(),
    };
    let (sin, cos) = golf_spaces::real::sin_cos(cone.half_angle());
    let moved = ends.map(|r| r * sign + distance * cos);
    // An end at the apex stays a point where the move takes the cone in towards its axis: the
    // offset is the cone with its apex further along, and the face ends at that apex. Moved out,
    // the apex would open.
    let at_apex = |k: usize| ends[k].abs() <= rounding && moved[k] <= rounding;
    if (0..2).any(|k| {
        !at_apex(k)
            && (ends[k].signum() != sign
                || ends[k].abs() <= rounding
                || moved[k].is_nan()
                || moved[k] <= rounding)
    }) || (0..2).all(at_apex)
    {
        return Err(GeometryError::OffsetRegularity);
    }
    let offset = Cone::new(cone.radius() + sign * distance * cos, cone.half_angle())?;
    let placement = Isometry3::translation(0., 0., -sign * distance * sin);
    Ok((placement, offset, offset.u_scale() / cone.u_scale()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cylinders_and_turned_arcs_reject_radii_within_rounding_of_zero() {
        let cylinder = Surface::from(Cylinder::new(1.).expect("unit cylinder"));
        let arc = Circle::new(1., PI).expect("semicircle");
        let turned = Revolution::new(
            Curve::Circle(arc),
            Isometry2::from_translation(Vector2::new(3., 0.)),
        )
        .expect("arc clear of the axis");
        for surface in [cylinder, Surface::from(turned)] {
            let base = Arc::new(surface);
            let offset = |remaining| {
                offset_surface(
                    base.clone(),
                    -1. + remaining,
                    [UVmm::new(0., 0.), UVmm::new(1., 1.)],
                    &OffsetOptions::default(),
                )
            };
            assert!(matches!(
                offset(1e-12),
                Err(GeometryError::OffsetRegularity)
            ));
            assert!(offset(3e-12).is_ok());
        }
    }

    #[test]
    fn an_extrusion_moves_as_its_offset_carried_on_past_its_section_and_its_range() {
        // The parabola y = x², x = u - 1 for u from 0 to 2, whose radius of curvature is a half
        // at its vertex; carried on, it is the same parabola.
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., 0., 2., 2., 2.], 2, false)
            .expect("quadratic knots");
        let points = vec![
            Vector2::new(-1., 1.),
            Vector2::new(0., -1.),
            Vector2::new(1., 1.),
        ];
        let parabola = crate::nurbs::Spline::new(knots, points, None).expect("a parabola");
        let section = Curve::Nurbs(NurbsCurve::new(parabola).expect("a section"));
        let extrusion = Extrusion::new(section, Isometry2::IDENTITY).expect("an extrusion");
        let range = [UVmm::new(0., 0.), UVmm::new(2., 1.)];
        let (distance, margin) = (0.25, 0.5);
        let moved = offset_extrusion(&extrusion, distance, range, [margin; 2])
            .expect("moved away from the vertex's centre of curvature");
        assert_eq!(moved.parameters.translation(), Vector2::new(margin, 0.));
        assert_eq!(
            moved.domain,
            [
                UVmm::new(0., -margin),
                UVmm::new(2. + 2. * margin, 1. + margin)
            ]
        );
        // `S_u × S_v` at x is (2x, -1) over its length.
        let expected = |x: f64, v: f64| {
            let across = Vector2::new(2. * x, -1.).normalize() * distance;
            golf_spaces::Point3::new(x + across.x, x * x + across.y, v)
        };
        // The points are a few units from the origin, and found in a few dozen operations.
        let bound = 64. * rounding::of(4.);
        for (u, v) in [
            (0., 0.),
            (0.5, 0.25),
            (1., 1.),
            (2., 1.5),
            (-margin, -margin),
        ] {
            let at = moved
                .parameters
                .apply(UVmm::new(u, v))
                .expect("finite parameters");
            let found = moved.surface.as_geometry().point(at);
            assert!((found - expected(u - 1., v)).length() <= bound, "{u} {v}");
        }
        // Moved by a whole unit towards the vertex's centre of curvature, the surface folds.
        assert!(matches!(
            offset_extrusion(&extrusion, -1., range, [margin; 2]),
            Err(GeometryError::OffsetRegularity)
        ));
    }

    #[test]
    fn the_inverted_map_takes_moved_parameters_back() {
        let base = Arc::new(Surface::from(Cylinder::new(2.).expect("a cylinder")));
        // Past the axis, the map both scales and moves `u`.
        let moved = offset_surface(
            base,
            -3.,
            [UVmm::new(0., 0.), UVmm::new(1., 1.)],
            &OffsetOptions::default(),
        )
        .expect("a cylinder of radius 1 on the other side");
        let uv = UVmm::new(0.75, 0.5);
        let there = moved.parameters.apply(uv).expect("finite");
        assert_ne!(there, uv);
        let back = moved.parameters.inverted().apply(there).expect("finite");
        assert!((back.0 - uv.0).length() <= rounding::of(PI * 2.));
    }

    #[test]
    fn a_torus_near_the_axis_uses_a_certified_offset() {
        let base = Arc::new(Surface::from(Torus::new(2., 1.).expect("ring torus")));
        for (gap, analytic) in [(2e-12, false), (6e-12, true)] {
            let offset = offset_surface(
                base.clone(),
                1. - gap,
                [UVmm::new(0., 0.), UVmm::new(1., 1.)],
                &OffsetOptions::default(),
            )
            .expect("regular on the outer arc");
            assert_eq!(
                matches!(offset.surface.as_geometry(), Surface::Torus(_)),
                analytic
            );
        }
    }

    #[test]
    fn the_cone_height_range_sets_the_rounding_at_its_narrow_end() {
        let cone = Cone::new(0., std::f64::consts::FRAC_PI_4).expect("unit slope");
        assert!(matches!(
            offset_cone(&cone, 0.1, 0.5e-6, 1e6),
            Err(GeometryError::OffsetRegularity)
        ));
        assert!(offset_cone(&cone, 0.1, 2e-6, 1e6).is_ok());
    }

    #[test]
    fn a_turned_arc_offset_stays_clear_of_the_axis() {
        let arc = Circle::new(1., PI).expect("semicircle");
        for (gap, regular) in [(1e-12, false), (3e-12, true)] {
            let placed = Isometry2::from_translation(Vector2::new(2. + gap, 0.));
            let turned = Revolution::new(Curve::Circle(arc), placed).expect("regular base");
            assert_eq!(
                offset_turned_arc(&turned, &arc, 1., 0., PI).is_ok(),
                regular
            );
        }
    }
}
