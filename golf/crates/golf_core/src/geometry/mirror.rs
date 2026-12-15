/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Placed curves and surfaces reflected in a plane. An isometry cannot reflect, so each geometry
//! is first reflected in its own frame, keeping its kind and changing its parameters as little as
//! possible.

use std::sync::Arc;

use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Matrix2;
use golf_spaces::Matrix3;
use golf_spaces::Point3;
use golf_spaces::Rotation2;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

use crate::geometry::Circle;
use crate::geometry::Coordinates;
use crate::geometry::Curve;
use crate::geometry::Ellipse;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::LoftSection;
use crate::geometry::NurbsCurve;
use crate::geometry::Offset;
use crate::geometry::OffsetOptions;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::Polyline;
use crate::geometry::Sinusoid;
use crate::geometry::Surface;
use crate::geometry::Sweep;
use crate::geometry::UVmm;

/// A reflection in the plane through `point` square to the unit `normal`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mirror {
    point: Point3,
    normal: Vector3,
}

/// The reflection across a placed geometry's own xy plane.
const OWN_Z: Mirror = Mirror {
    point: Point3::ZERO,
    normal: Vector3::Z,
};

/// How a mirrored surface's parameters are its own: the same, or with `u` or `v` negated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UvMap {
    /// The mirrored surface has the same parameters.
    Same,
    /// The mirrored surface's `u` is the negated `u` of the original.
    NegateU,
    /// The mirrored surface's `v` is the negated `v` of the original.
    NegateV,
}

impl Mirror {
    /// The reflection in the plane through `point` square to `normal`; a zero normal is refused.
    pub fn new(point: Point3, normal: Vector3) -> Result<Self, GeometryError> {
        let normal = normal.try_normalize().ok_or(GeometryError::ZeroAxis)?;
        Ok(Self { point, normal })
    }

    /// The reflection of the point `p`.
    pub fn point(&self, p: Point3) -> Point3 {
        p - self.normal * (2. * (p - self.point).dot(self.normal))
    }

    /// The reflection of the vector `v`, which does not depend on the plane's point.
    pub fn vector(&self, v: Vector3) -> Vector3 {
        v - self.normal * (2. * v.dot(self.normal))
    }

    /// This reflection after `isometry` after reflecting the local axis `axis`: an isometry.
    fn placement(
        &self,
        isometry: golf_spaces::Rigid<Isometry<3>>,
        axis: usize,
    ) -> Result<golf_spaces::Rigid<Isometry<3>>, GeometryError> {
        let reflect = Matrix3::IDENTITY
            - Matrix3::from_cols(
                self.normal * (2. * self.normal.x),
                self.normal * (2. * self.normal.y),
                self.normal * (2. * self.normal.z),
            );
        let local = Matrix3::from_diagonal(Vector3::from_array(core::array::from_fn(|i| {
            if i == axis { -1. } else { 1. }
        })));
        let turn = reflect * Matrix3::from_quat(isometry.rotation()) * local;
        Ok(golf_spaces::Rigid::new(Isometry3::from_parts(
            self.point(isometry.translation()),
            Rotation3::from_mat3(&turn).normalize(),
        ))?)
    }

    /// A plane at `placement` reflected, its normal the reflection of the plane's: its local y
    /// turns over, so a curve in its x and y reflects across its x axis, as
    /// [`UvMap::NegateV`] reflects a pcurve.
    ///
    /// # Errors
    ///
    /// [`GeometryError`] where the reflected placement is not finite.
    pub fn plane(
        &self,
        placement: golf_spaces::Rigid<Isometry<3>>,
    ) -> Result<golf_spaces::Rigid<Isometry<3>>, GeometryError> {
        self.placement(placement, 1)
    }

    /// `placement` seen in the mirror: it moves a reflected point to the reflection of the point
    /// `placement` moves it to.
    pub fn conjugate(
        &self,
        placement: golf_spaces::Rigid<Isometry<3>>,
    ) -> Result<golf_spaces::Rigid<Isometry<3>>, GeometryError> {
        Ok(self
            .placement(placement, 2)?
            .compose(self.placement(golf_spaces::Rigid::IDENTITY, 2)?.inverse()?)?)
    }

    /// The placed curve reflected, at the same parameters.
    pub fn curve(
        &self,
        placed: &Placed<Curve<Vector3>>,
    ) -> Result<Placed<Curve<Vector3>>, GeometryError> {
        Ok(Placed::new(
            reflected(
                &placed.geometry,
                |v: Vector3| Vector3::new(v.x, v.y, -v.z),
                true,
            )?,
            self.placement(placed.isometry, 2)?,
        ))
    }

    /// The placed surface reflected, and how its parameters are the old surface's.
    pub fn surface(
        &self,
        placed: &Placed<Surface>,
    ) -> Result<(Placed<Surface>, UvMap), GeometryError> {
        let flip_z = |v: Vector3| Vector3::new(v.x, v.y, -v.z);
        let (geometry, axis, map) = match placed.as_geometry() {
            Surface::Plane(_) => (placed.as_geometry().clone(), 2, UvMap::Same),
            Surface::Cylinder(_)
            | Surface::Cone(_)
            | Surface::Sphere(_)
            | Surface::Torus(_)
            | Surface::Revolution(_) => (placed.as_geometry().clone(), 1, UvMap::NegateU),
            Surface::Extrusion(_) => (placed.as_geometry().clone(), 2, UvMap::NegateV),
            Surface::Nurbs(n) => {
                let surface = n.spline();
                let net = surface
                    .homogeneous()
                    .iter()
                    .map(|h| crate::nurbs::Homogeneous {
                        weighted: flip_z(h.weighted),
                        weight: h.weight,
                    })
                    .collect();
                let reflected = crate::nurbs::SplineSurface::from_homogeneous(
                    surface.u_knots().clone(),
                    surface.v_knots().clone(),
                    net,
                )?;
                (
                    Surface::Nurbs(crate::geometry::NurbsSurface::new(reflected)),
                    2,
                    UvMap::Same,
                )
            }
            Surface::Loft(loft) => {
                // Each section reflected in the loft's frame.
                let sections = loft
                    .sections()
                    .iter()
                    .map(|s| {
                        Ok(LoftSection {
                            curve: reflected(&s.curve, flip_z, true)?,
                            isometry: OWN_Z.placement(s.isometry, 2)?,
                            range: s.range,
                        })
                    })
                    .collect::<Result<Vec<_>, GeometryError>>()?;
                (
                    Surface::Loft(Box::new(loft.with_sections(sections)?)),
                    2,
                    UvMap::Same,
                )
            }
            Surface::Helicoid(helicoid) => (Surface::from(helicoid.mirrored()?), 1, UvMap::NegateU),
            Surface::Sweep(sweep) => {
                // The frame reflected across its own z, with its y turned round to stay
                // right-handed, carries the profile reflected across its x axis.
                let frame = sweep.frame().mirrored(&OWN_Z)?;
                let profile = UvMap::NegateV.pcurve(sweep.profile())?;
                (
                    Surface::from(Sweep::new(profile, Arc::new(frame), sweep.range())?),
                    2,
                    UvMap::Same,
                )
            }
            Surface::Offset(offset) => {
                // The base reflected across the offset's own z, placed as that gives it; the
                // distance turns over where the base's normal does against its parameters.
                let (base, map) = OWN_Z.surface(&Placed::new(
                    (**offset.base()).clone(),
                    golf_spaces::Rigid::IDENTITY,
                ))?;
                let [lo, hi] = offset.rectangle();
                let range = match map {
                    UvMap::Same => [lo, hi],
                    UvMap::NegateU => [UVmm::new(-hi.u(), lo.v()), UVmm::new(-lo.u(), hi.v())],
                    UvMap::NegateV => [UVmm::new(lo.u(), -hi.v()), UVmm::new(hi.u(), -lo.v())],
                };
                let distance = match map.turns_over() {
                    true => offset.distance(),
                    false => -offset.distance(),
                };
                let reflected = Offset::new(
                    base.geometry,
                    distance,
                    range,
                    &OffsetOptions {
                        bases: crate::geometry::OffsetBases::Every,
                        ..OffsetOptions::default()
                    },
                )?;
                return Ok((
                    Placed::new(
                        Surface::Offset(Box::new(reflected)),
                        self.placement(placed.isometry, 2)?.compose(base.isometry)?,
                    ),
                    map,
                ));
            }
            Surface::Mesh(_) => return Err(GeometryError::UnsupportedSurface),
        };
        Ok((
            Placed::new(geometry, self.placement(placed.isometry, axis)?),
            map,
        ))
    }
}

impl UvMap {
    /// Whether the map turns the parameters over, so that a mirrored face keeps its sense.
    pub fn turns_over(&self) -> bool {
        *self != UvMap::Same
    }

    /// The pcurve on the mirrored surface, at the same parameters.
    pub fn pcurve(&self, pcurve: &Pcurve) -> Result<Pcurve, GeometryError> {
        let flip = match self {
            UvMap::Same => return Ok(pcurve.clone()),
            UvMap::NegateU => Matrix2::from_diagonal(Vector2::new(-1., 1.)),
            UvMap::NegateV => Matrix2::from_diagonal(Vector2::new(1., -1.)),
        };
        // The pcurve reflected across its own x axis, placed by the map after its isometry after
        // that reflection.
        let own = Matrix2::from_diagonal(Vector2::new(1., -1.));
        let isometry = pcurve.isometry();
        let rotation = isometry.rotation();
        let turned = Matrix2::from_cols(rotation * Vector2::X, rotation * Vector2::Y);
        let turn = flip * turned * own;
        Pcurve::at_origin(
            reflected(pcurve.curve(), |v: Vector2| Vector2::new(v.x, -v.y), false)?,
            golf_spaces::Rigid::new(Isometry2::from_parts(
                flip * isometry.translation(),
                Rotation2::new(golf_spaces::real::atan2(turn.x_axis.y, turn.x_axis.x)),
            ))?,
            pcurve.origin(),
        )
    }
}

/// The curve reflected by `flip`, which negates coordinates, at the same parameters.
///
/// `across_plane` says `flip` reflects across the plane a line, circle or ellipse lies in, which
/// leaves them unchanged. Otherwise it reflects across the x axis, which reverses a circle or
/// ellipse.
fn reflected<V: golf_spaces::Coords>(
    curve: &Curve<V>,
    flip: impl Fn(V) -> V + Copy,
    across_plane: bool,
) -> Result<Curve<V>, GeometryError> {
    Ok(match curve {
        Curve::Line(_) => curve.clone(),
        Curve::Circle(c) => match across_plane {
            true => curve.clone(),
            false => Curve::Circle(Circle::new(c.radius(), -c.arc())?),
        },
        Curve::Ellipse(e) => match across_plane {
            true => curve.clone(),
            false => Curve::Ellipse(Ellipse::new(
                e.x_radius(),
                e.y_radius(),
                -e.start(),
                -e.arc(),
            )?),
        },
        Curve::Nurbs(n) => {
            let nurbs = n.spline();
            let net = nurbs
                .homogeneous()
                .iter()
                .map(|h| crate::nurbs::Homogeneous {
                    weighted: flip(h.weighted),
                    weight: h.weight,
                })
                .collect();
            let reflected = crate::nurbs::Spline::from_homogeneous(nurbs.knots().clone(), net)?;
            Curve::Nurbs(NurbsCurve::new(reflected)?)
        }
        Curve::Sinusoid(s) => Curve::Sinusoid(Sinusoid::new(
            flip(s.d()),
            flip(s.a()),
            flip(s.b()),
            s.omega(),
            s.span(),
        )?),
        Curve::Spiral(s) => Curve::Spiral(s.mapped(flip)?),
        Curve::Polyline(p) => Curve::Polyline(Polyline::new(
            p.points().iter().map(|&q| flip(q)).collect(),
        )?),
        Curve::Mapped(m) => Curve::Mapped(m.reshaped(reflected(m.shape(), flip, across_plane)?)?),
        Curve::Coordinates(c) => {
            let signs = flip(V::from_fn(|_| 1.));
            let maps = c
                .maps()
                .iter()
                .enumerate()
                .map(|(i, m)| match signs[i] < 0. {
                    true => m.negated(),
                    false => Ok(m.clone()),
                })
                .collect::<Result<_, _>>()?;
            Curve::Coordinates(Coordinates::new(maps)?)
        }
    })
}
