/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::geometry as g;
use golf_core::nurbs as n;
use golf_spaces::Coords;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Rotation2;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use serde::Deserialize;
use serde::Serialize;

use crate::Error;
use crate::Unsupported;
use crate::ValueError;
use crate::snapshot::snapshot_enum;
use crate::snapshot::snapshot_record;

/// A rigid placement: a rotation, then a translation. The default places nothing: no rotation and
/// no translation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// The translation, in millimetres.
    pub translation: [f64; 3],
    /// The rotation as a unit quaternion `[x, y, z, w]`.
    pub rotation: [f64; 4],
}
impl Default for Transform {
    fn default() -> Self {
        Self::from_kernel(golf_spaces::Rigid::IDENTITY)
    }
}

impl Transform {
    /// The placement `p` as written.
    pub fn from_kernel(p: golf_spaces::Rigid<Isometry3>) -> Self {
        Self {
            translation: p.translation().to_array(),
            rotation: p.rotation().to_array(),
        }
    }
    /// The placement as the kernel holds it.
    ///
    /// # Errors
    ///
    /// [`ValueError::Placement`] when a value is not finite or the
    /// rotation is not a unit quaternion.
    pub fn to_kernel(&self) -> Result<golf_spaces::Rigid<Isometry3>, Error> {
        let translation = Vector3::from_array(self.translation);
        let rotation = Rotation3::from_array(self.rotation);
        golf_spaces::Rigid::new(Isometry3::from_parts(translation, rotation))
            .map_err(|_| Error::Value(ValueError::Placement))
    }
}

snapshot_record! {
    /// A curve in a surface's parameters, as a [`Pcurve`](golf_core::geometry::Pcurve): a
    /// 2-D curve placed by a rotation and a translation.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct PcurveRecord as SnapshotPcurve {
        /// The 2-D curve, in its own frame.
        pub curve: CurveRecord,
        /// The translation, in the surface's parameters.
        pub translation: [f64; 2],
        /// The rotation, as its cosine and sine.
        pub rotation: [f64; 2],
        /// The edge's `u` at the curve's `u = 0`; 0 when the pcurve is not shifted.
        pub origin: f64,
    }
}
impl PcurveRecord {
    pub(crate) fn from_kernel(p: &g::Pcurve) -> Result<Self, Error> {
        let isometry = p.isometry();
        let rotation = isometry.rotation();
        let origin = p.origin();
        if !origin.is_finite() {
            return Err(Error::Value(ValueError::PcurveOrigin));
        }
        Ok(Self {
            curve: CurveRecord::from_kernel(p.curve())?,
            translation: isometry.translation().to_array(),
            rotation: [rotation.cos(), rotation.sin()],
            origin: if origin == 0. { 0. } else { origin },
        })
    }

    pub(crate) fn to_kernel(&self) -> Result<g::Pcurve, Error> {
        finite(self.translation)?;
        finite(self.rotation)?;
        let [cos, sin] = self.rotation;
        let pose = Isometry2::from_parts(
            Vector2::from_array(self.translation),
            Rotation2::from_cos_sin_unchecked(cos, sin),
        );
        let isometry =
            golf_spaces::Rigid::new(pose).map_err(|_| Error::Value(ValueError::PcurveRotation))?;
        Ok(g::Pcurve::at_origin(
            self.curve.to_kernel()?,
            isometry,
            self.origin,
        )?)
    }
}

/// The knots of a NURBS, as a [`KnotVector`](golf_core::nurbs::KnotVector).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Knots {
    /// The knots, in increasing order.
    pub values: Vec<f64>,
    /// The degree.
    pub degree: usize,
    /// Whether the knots are periodic; otherwise they are clamped.
    pub closed: bool,
}
impl Knots {
    fn from_kernel(k: &n::KnotVector) -> Self {
        Self {
            values: k.knots().to_vec(),
            degree: k.degree(),
            closed: k.is_closed(),
        }
    }
    fn to_kernel(&self) -> Result<n::KnotVector, Error> {
        Ok(n::KnotVector::new(
            self.values.clone(),
            self.degree,
            self.closed,
        )?)
    }
}

/// A NURBS control point in homogeneous form, as a
/// [`Homogeneous`](golf_core::nurbs::Homogeneous).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WeightedPoint {
    /// The point's coordinates multiplied by its weight: two for a 2-D curve, three in space, one
    /// for a [`MapRecord`].
    pub weighted: Vec<f64>,
    /// The weight.
    pub weight: f64,
}
impl WeightedPoint {
    fn from_kernel<V: Coords>(p: &n::Homogeneous<V>) -> Result<Self, Error> {
        Ok(Self {
            weighted: coordinates(p.weighted)?,
            weight: p.weight,
        })
    }
    fn to_kernel<V: Coords>(&self) -> Result<n::Homogeneous<V>, Error> {
        Ok(n::Homogeneous {
            weighted: vector(&self.weighted)?,
            weight: self.weight,
        })
    }
}

snapshot_enum! {
    /// A curve in its own frame, in the plane or in space, as a kernel
    /// [`Curve`](golf_core::geometry::Curve). Points and vectors have two coordinates for a curve
    /// in a surface's parameters and three in space. Lengths are in millimetres.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum CurveRecord as SnapshotCurve {
        /// A [`Line`](golf_core::geometry::Line) from the origin along the first axis.
        Line {
            /// The line's length.
            length: f64,
        },
        /// A [`Circle`](golf_core::geometry::Circle) arc about the origin, starting on the first
        /// axis.
        Circle {
            /// The radius.
            radius: f64,
            /// The length of the arc: positive where it turns from the first axis towards the
            /// second.
            arc: f64,
        },
        /// An [`Ellipse`](golf_core::geometry::Ellipse) arc about the origin.
        Ellipse {
            /// The radius along the first axis.
            x_radius: f64,
            /// The radius along the second axis.
            y_radius: f64,
            /// The angle `θ`, in radians, where the arc starts.
            start: f64,
            /// The span of the arc in `u`: positive where `θ` increases along it.
            arc: f64,
        },
        /// A [`NurbsCurve`](golf_core::geometry::NurbsCurve).
        Nurbs {
            /// The knots.
            knots: Knots,
            /// The control points.
            points: Vec<WeightedPoint>,
        },
        /// A [`Sinusoid`](golf_core::geometry::Sinusoid): `d·u + a·cos(ωu) + b·sin(ωu)` for
        /// `u` from zero to `span`.
        Sinusoid {
            /// The vector `d`.
            d: Vec<f64>,
            /// The vector `a`.
            a: Vec<f64>,
            /// The vector `b`.
            b: Vec<f64>,
            /// `ω`, in radians per unit of `u`.
            omega: f64,
            /// The span of `u`.
            span: f64,
        },
        /// A [`Spiral`](golf_core::geometry::Spiral):
        /// `d·u + (a + a1·u)·cos(ωu) + (b + b1·u)·sin(ωu)` for `u` from zero to `span`.
        Spiral {
            /// The vector `d`.
            d: Vec<f64>,
            /// The vector `a`.
            a: Vec<f64>,
            /// The vector `b`.
            b: Vec<f64>,
            /// The vector `a1`.
            a1: Vec<f64>,
            /// The vector `b1`.
            b1: Vec<f64>,
            /// `ω`, in radians per unit of `u`.
            omega: f64,
            /// The span of `u`.
            span: f64,
        },
        /// A [`Polyline`](golf_core::geometry::Polyline) through points.
        Polyline {
            /// The corners, at least two, no two in a row the same.
            points: Vec<Vec<f64>>,
        },
        /// A [`Mapped`](golf_core::geometry::Mapped) curve: the point at `u` is `shape`'s at
        /// `map(u)`.
        Mapped {
            /// The curve the points lie on.
            shape: Box<CurveRecord>,
            /// How the curve's `u` is taken to `shape`'s.
            map: MapRecord,
        },
        /// A curve whose each coordinate is a map of `u`
        /// ([`Coordinates`](golf_core::geometry::Coordinates)).
        Coordinates {
            /// One map per coordinate.
            maps: Vec<MapRecord>,
        },
    }
}
fn check_sinusoid_scale(omega: f64, span: f64) -> Result<(), Error> {
    // Evaluation uses first and second derivatives and a squared parameter interval.
    if !span.powi(2).is_normal()
        || (omega != 0. && !(omega.powi(2).is_normal() && (omega * span).powi(2).is_normal()))
    {
        return Err(Error::Value(ValueError::SinusoidScale));
    }
    Ok(())
}

impl CurveRecord {
    pub(crate) fn from_kernel<V: Coords>(curve: &g::Curve<V>) -> Result<Self, Error> {
        Ok(match curve {
            g::Curve::Line(c) => Self::Line { length: c.length() },
            g::Curve::Circle(c) => Self::Circle {
                radius: c.radius(),
                arc: c.arc(),
            },
            g::Curve::Ellipse(c) => Self::Ellipse {
                x_radius: c.x_radius(),
                y_radius: c.y_radius(),
                start: c.start(),
                arc: c.arc(),
            },
            g::Curve::Nurbs(c) => Self::Nurbs {
                knots: Knots::from_kernel(c.spline().knots()),
                points: c
                    .spline()
                    .homogeneous()
                    .iter()
                    .map(WeightedPoint::from_kernel)
                    .collect::<Result<_, _>>()?,
            },
            g::Curve::Sinusoid(c) => {
                check_sinusoid_scale(c.omega(), c.span())?;
                Self::Sinusoid {
                    d: coordinates(c.d())?,
                    a: coordinates(c.a())?,
                    b: coordinates(c.b())?,
                    omega: c.omega(),
                    span: c.span(),
                }
            }
            g::Curve::Polyline(c) => Self::Polyline {
                points: c
                    .points()
                    .iter()
                    .copied()
                    .map(coordinates)
                    .collect::<Result<_, _>>()?,
            },
            g::Curve::Mapped(c) => Self::Mapped {
                shape: Box::new(Self::from_kernel(c.shape())?),
                map: MapRecord::from_kernel(c.map())?,
            },
            g::Curve::Coordinates(c) => Self::Coordinates {
                maps: c
                    .maps()
                    .iter()
                    .map(MapRecord::from_kernel)
                    .collect::<Result<_, _>>()?,
            },
            g::Curve::Spiral(c) => {
                check_sinusoid_scale(c.omega(), c.span())?;
                Self::Spiral {
                    d: coordinates(c.d())?,
                    a: coordinates(c.a())?,
                    b: coordinates(c.b())?,
                    a1: coordinates(c.a1())?,
                    b1: coordinates(c.b1())?,
                    omega: c.omega(),
                    span: c.span(),
                }
            }
        })
    }
    pub(crate) fn to_kernel<V: Coords>(&self) -> Result<g::Curve<V>, Error> {
        Ok(match self {
            Self::Mapped { shape, map } => {
                g::Curve::Mapped(g::Mapped::with_map(shape.to_kernel()?, map.to_kernel()?)?)
            }
            Self::Coordinates { maps } => g::Curve::Coordinates(g::Coordinates::new(
                maps.iter()
                    .map(MapRecord::to_kernel)
                    .collect::<Result<_, _>>()?,
            )?),
            Self::Line { length } => g::Curve::Line(g::Line::new(*length)?),
            Self::Circle { radius, arc } => g::Curve::Circle(g::Circle::new(*radius, *arc)?),
            Self::Ellipse {
                x_radius,
                y_radius,
                start,
                arc,
            } => g::Curve::Ellipse(g::Ellipse::new(*x_radius, *y_radius, *start, *arc)?),
            Self::Nurbs { knots, points } => {
                g::Curve::Nurbs(g::NurbsCurve::new(n::Spline::from_homogeneous(
                    knots.to_kernel()?,
                    points
                        .iter()
                        .map(WeightedPoint::to_kernel)
                        .collect::<Result<_, _>>()?,
                )?)?)
            }
            Self::Sinusoid {
                d,
                a,
                b,
                omega,
                span,
            } => {
                check_sinusoid_scale(*omega, *span)?;
                g::Curve::Sinusoid(g::Sinusoid::new(
                    vector(d)?,
                    vector(a)?,
                    vector(b)?,
                    *omega,
                    *span,
                )?)
            }
            Self::Spiral {
                d,
                a,
                b,
                a1,
                b1,
                omega,
                span,
            } => {
                check_sinusoid_scale(*omega, *span)?;
                g::Curve::Spiral(g::Spiral::new(
                    vector(d)?,
                    vector(a)?,
                    vector(b)?,
                    vector(a1)?,
                    vector(b1)?,
                    *omega,
                    *span,
                )?)
            }
            Self::Polyline { points } => g::Curve::Polyline(g::Polyline::new(
                points.iter().map(|p| vector(p)).collect::<Result<_, _>>()?,
            )?),
        })
    }
}

snapshot_enum! {
    /// A free curve in its own frame, or a curve on a surface named by its table index.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum StoredCurveRecord as SnapshotStoredCurve {
        /// A curve in space in its own frame.
        Free {
            /// The curve.
            curve: CurveRecord,
        },
        /// A curve that lies on a surface of the same part.
        OnSurface {
            /// The surface.
            surface: crate::Reference,
            /// The curve in the surface's parameters.
            pcurve: PcurveRecord,
            /// How many levels of geometry the curve is built on: zero for geometry built from
            /// numbers alone. Reading keeps it.
            #[serde(default)]
            depth: u8,
            /// The same curve over the pcurve's span, with the same `u`, where the kernel holds
            /// one.
            #[serde(default)]
            free: Option<Box<PlacedCurveRecord>>,
        },
    }
}

snapshot_record! {
    /// A curve in space, placed.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct PlacedCurveRecord as SnapshotPlacedCurve {
        /// The curve, in its own frame.
        pub curve: CurveRecord,
        /// The rigid placement of the curve's own frame.
        pub placement: Transform,
    }
}

snapshot_enum! {
    /// A surface in its own frame, as a kernel [`Surface`](golf_core::geometry::Surface).
    /// Lengths are in millimetres and angles in radians.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum SurfaceRecord as SnapshotSurface {
        /// The xy [`Plane`](golf_core::geometry::Plane).
        Plane,
        /// A profile carried along a path ([`Sweep`](golf_core::geometry::Sweep)).
        Sweep {
            /// The profile, in the frame's x and y plane, with origin 0.
            profile: PcurveRecord,
            /// The frame that carries the profile.
            frame: SweepFrameRecord,
            /// The range of the path's `u` the surface covers.
            range: [f64; 2],
        },
        /// A profile turned about z while it rises along it
        /// ([`Helicoid`](golf_core::geometry::Helicoid)).
        Helicoid {
            /// The profile, in the plane of distance from the axis and height along it, with
            /// origin 0.
            profile: PcurveRecord,
            /// How far the profile rises along z for each radian it turns; negative for a
            /// left-handed surface.
            rise: f64,
            /// How far the profile moves away from the axis for each radian it turns.
            drift: f64,
            /// The angles about z, in radians, the surface covers.
            angles: [f64; 2],
        },
        /// A [`Loft`](golf_core::geometry::Loft) through sections.
        Loft {
            /// The sections, in order.
            sections: Vec<LoftSectionRecord>,
            /// Each section's `v`, increasing.
            v: Vec<f64>,
            /// The end of `u`, which runs from 0.
            length: f64,
            /// Whether the sections are whole closed curves and `u` goes round.
            closed: bool,
            /// The spline through the sections, which three or more sections need; `None` for
            /// two.
            spline: Option<LoftSplineRecord>,
        },
        /// A [`Cylinder`](golf_core::geometry::Cylinder) about z.
        Cylinder {
            /// The radius.
            radius: f64,
        },
        /// A [`Cone`](golf_core::geometry::Cone) about z, with radius `radius + v tan(half_angle)`
        /// at height `v`.
        Cone {
            /// The radius at `v = 0`.
            radius: f64,
            /// The angle between the axis and the cone's side.
            half_angle: f64,
        },
        /// A [`Sphere`](golf_core::geometry::Sphere) about the origin.
        Sphere {
            /// The radius.
            radius: f64,
        },
        /// A ring [`Torus`](golf_core::geometry::Torus) about z.
        Torus {
            /// The radius of the circle through the tube's centres.
            major_radius: f64,
            /// The radius of the tube, less than the major radius.
            minor_radius: f64,
        },
        /// A curve in the plane z = 0 moved along z
        /// ([`Extrusion`](golf_core::geometry::Extrusion)).
        Extrusion {
            /// The curve, with origin 0.
            section: PcurveRecord,
        },
        /// A profile turned about z ([`Revolution`](golf_core::geometry::Revolution)).
        Revolution {
            /// The profile, in the plane of distance from the axis and height along it, with
            /// origin 0.
            profile: PcurveRecord,
            /// Whether the surface's `u` scale comes from the profile's largest distance from the
            /// axis, as the kernel's
            /// [`uses_extent_scale`](golf_core::geometry::Revolution::uses_extent_scale) gives.
            /// Reading refuses a value the profile does not give.
            extent_scale: bool,
        },
        /// A [`NurbsSurface`](golf_core::geometry::NurbsSurface).
        Nurbs {
            /// The knots along `u`.
            u: Knots,
            /// The knots along `v`.
            v: Knots,
            /// The control points.
            net: Vec<WeightedPoint>,
        },
        /// A NURBS surface built from balls along a line, with the record of the balls.
        /// It is their envelope or, of degree one in `v`, the ruled surface between their two
        /// contacts ([`NurbsSurface::chords`](golf_core::geometry::NurbsSurface::chords)).
        Canal {
            /// The knots along `u`.
            u: Knots,
            /// The knots along `v`.
            v: Knots,
            /// The control points.
            net: Vec<WeightedPoint>,
            /// The balls the surface is built from.
            canal: CanalSurfaceRecord,
        },
        /// Triangles over shared points ([`MeshPatch`](golf_core::geometry::MeshPatch)).
        Mesh {
            /// The points.
            positions: Vec<[f64; 3]>,
            /// The triangles, each three indices into `positions`, anticlockwise about the
            /// outward side.
            triangles: Vec<[u32; 3]>,
        },
        /// A surface moved along its normal ([`Offset`](golf_core::geometry::Offset)).
        Offset {
            /// The surface moved.
            base: Box<SurfaceRecord>,
            /// How far it is moved along its normal `S_u × S_v`.
            distance: f64,
            /// The rectangle of `base`'s parameters the offset covers, as its lowest `[u, v]`
            /// then its highest.
            rectangle: [[f64; 2]; 2],
        },
    }
}
impl SurfaceRecord {
    pub(crate) fn from_kernel(s: &g::Surface) -> Result<Self, Error> {
        Ok(match s {
            g::Surface::Plane(_) => Self::Plane,
            g::Surface::Cylinder(s) => Self::Cylinder { radius: s.radius() },
            g::Surface::Cone(s) => Self::Cone {
                radius: s.radius(),
                half_angle: s.half_angle(),
            },
            g::Surface::Sphere(s) => Self::Sphere { radius: s.radius() },
            g::Surface::Torus(s) => Self::Torus {
                major_radius: s.major_radius(),
                minor_radius: s.minor_radius(),
            },
            g::Surface::Extrusion(s) => Self::Extrusion {
                section: PcurveRecord::from_kernel(&g::Pcurve::new(
                    s.section().clone(),
                    s.placed(),
                ))?,
            },
            g::Surface::Revolution(s) => Self::Revolution {
                extent_scale: s.uses_extent_scale(),
                profile: PcurveRecord::from_kernel(&g::Pcurve::new(
                    s.profile().clone(),
                    s.placed(),
                ))?,
            },
            g::Surface::Nurbs(s) => {
                let u = Knots::from_kernel(s.spline().u_knots());
                let v = Knots::from_kernel(s.spline().v_knots());
                let net = s
                    .spline()
                    .homogeneous()
                    .iter()
                    .map(WeightedPoint::from_kernel)
                    .collect::<Result<_, _>>()?;
                match s.canal() {
                    Some(canal) => Self::Canal {
                        u,
                        v,
                        net,
                        canal: CanalSurfaceRecord::from_kernel(canal)?,
                    },
                    None => Self::Nurbs { u, v, net },
                }
            }
            g::Surface::Mesh(s) => Self::Mesh {
                positions: s.facets().points().iter().map(|p| p.to_array()).collect(),
                triangles: s.facets().triangles().to_vec(),
            },
            g::Surface::Offset(s)
                if s.required_patches() > g::OffsetOptions::default().max_patches =>
            {
                return Err(Error::Unsupported(Unsupported::OffsetPatches));
            }
            g::Surface::Offset(s) => Self::Offset {
                base: Box::new(Self::from_kernel(s.base())?),
                distance: s.distance(),
                rectangle: s.rectangle().map(|uv| uv.0.to_array()),
            },
            g::Surface::Loft(s) => Self::Loft {
                sections: s
                    .sections()
                    .iter()
                    .map(|section| {
                        section.validate_range()?;
                        Ok(LoftSectionRecord {
                            curve: CurveRecord::from_kernel(&section.curve)?,
                            placement: Transform::from_kernel(section.isometry),
                            range: finite([section.range.0, section.range.1])?,
                        })
                    })
                    .collect::<Result<_, Error>>()?,
                v: finite(s.v())?.to_vec(),
                length: s.length(),
                closed: s.periods()[0].is_some(),
                spline: s
                    .v_spline()
                    .map(|spline| {
                        Ok::<_, Error>(LoftSplineRecord {
                            knots: spline.knots.knots().to_vec(),
                            degree: spline.knots.degree(),
                            inverse: finite(spline.inverse.as_slice())?.to_vec(),
                        })
                    })
                    .transpose()?,
            },
            g::Surface::Sweep(s) => Self::Sweep {
                profile: PcurveRecord::from_kernel(s.profile())?,
                frame: SweepFrameRecord::from_kernel(s.frame())?,
                range: s.range().map(|u| u.0),
            },
            g::Surface::Helicoid(s) => Self::Helicoid {
                profile: PcurveRecord::from_kernel(s.profile())?,
                rise: s.rise(),
                drift: s.drift(),
                angles: s.angles(),
            },
        })
    }
    pub(crate) fn to_kernel(&self) -> Result<g::Surface, Error> {
        Ok(match self {
            Self::Loft {
                sections,
                v,
                length,
                closed,
                spline,
            } => {
                let count = sections.len();
                finite(v)?;
                let spline = spline
                    .as_ref()
                    .map(|s| {
                        if count.checked_mul(count) != Some(s.inverse.len()) {
                            return Err(Error::Value(ValueError::LoftInverse));
                        }
                        let knots = n::KnotVector::new(s.knots.clone(), s.degree, false)?;
                        finite(&s.inverse)?;
                        Ok(g::LoftSpline {
                            knots,
                            inverse: nalgebra::DMatrix::from_column_slice(count, count, &s.inverse),
                        })
                    })
                    .transpose()?;
                let sections = sections
                    .iter()
                    .map(|s| {
                        finite(s.range)?;
                        let curve = s.curve.to_kernel()?;
                        Ok(g::LoftSection {
                            curve,
                            isometry: s.placement.to_kernel()?,
                            range: (s.range[0], s.range[1]),
                        })
                    })
                    .collect::<Result<_, Error>>()?;
                g::Surface::Loft(Box::new(g::Loft::new(
                    sections,
                    v.clone(),
                    *length,
                    *closed,
                    spline,
                )?))
            }
            Self::Sweep {
                profile,
                frame,
                range,
            } => g::Surface::Sweep(Box::new(g::Sweep::new(
                profile.to_kernel()?,
                Arc::new(frame.to_kernel()?),
                range.map(g::Umm),
            )?)),
            Self::Helicoid {
                profile,
                rise,
                drift,
                angles,
            } => g::Surface::Helicoid(Box::new(g::Helicoid::new(
                profile.to_kernel()?,
                *rise,
                *drift,
                *angles,
            )?)),
            Self::Plane => g::Surface::Plane(g::Plane),
            Self::Cylinder { radius } => g::Surface::Cylinder(g::Cylinder::new(*radius)?),
            Self::Cone { radius, half_angle } => {
                g::Surface::Cone(g::Cone::new(*radius, *half_angle)?)
            }
            Self::Sphere { radius } => g::Surface::Sphere(g::Sphere::new(*radius)?),
            Self::Torus {
                major_radius,
                minor_radius,
            } => g::Surface::Torus(g::Torus::new(*major_radius, *minor_radius)?),
            Self::Extrusion { section } => {
                let p = section.to_kernel()?;
                if p.origin() != 0. {
                    return Err(Error::Value(ValueError::ShiftedExtrusion));
                }
                g::Surface::Extrusion(Box::new(g::Extrusion::from_placed(
                    p.curve().clone(),
                    p.isometry(),
                )?))
            }
            Self::Revolution {
                profile,
                extent_scale,
            } => {
                let p = profile.to_kernel()?;
                if p.origin() != 0. {
                    return Err(Error::Value(ValueError::ShiftedRevolution));
                }
                let revolution = g::Revolution::from_placed(p.curve().clone(), p.isometry())?;
                if revolution.uses_extent_scale() != *extent_scale {
                    return Err(Error::Value(ValueError::RevolutionScale));
                }
                g::Surface::Revolution(Box::new(revolution))
            }
            Self::Nurbs { u, v, net } => {
                g::Surface::Nurbs(g::NurbsSurface::new(nurbs_to_kernel(u, v, net)?))
            }
            Self::Canal { u, v, net, canal } => g::Surface::Nurbs(g::NurbsSurface::with_canal(
                nurbs_to_kernel(u, v, net)?,
                canal.to_kernel()?,
            )?),
            Self::Mesh {
                positions,
                triangles,
            } => g::Surface::Mesh(Arc::new(g::MeshPatch::new(golf_facets::FacetBody::new(
                positions.iter().copied().map(Vector3::from_array).collect(),
                triangles.clone(),
            )?))),
            Self::Offset {
                base,
                distance,
                rectangle,
            } => g::Surface::Offset(Box::new(g::Offset::new(
                Arc::new(base.to_kernel()?),
                *distance,
                rectangle.map(|uv| g::UVmm::new(uv[0], uv[1])),
                &g::OffsetOptions {
                    bases: g::OffsetBases::Every,
                    ..g::OffsetOptions::default()
                },
            )?)),
        })
    }
}

fn nurbs_to_kernel(u: &Knots, v: &Knots, net: &[WeightedPoint]) -> Result<n::SplineSurface, Error> {
    Ok(n::SplineSurface::from_homogeneous(
        u.to_kernel()?,
        v.to_kernel()?,
        net.iter()
            .map(WeightedPoint::to_kernel)
            .collect::<Result<_, _>>()?,
    )?)
}

/// The balls along a line a canal surface is built from, as their envelope or as the ruled surface
/// between their contacts ([`CanalRecord`](golf_core::geometry::CanalRecord)). The ball at `s`,
/// the surface's `u`, has its centre at `origin + along s + centre r(s)` and radius `r(s)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanalSurfaceRecord {
    /// A point of the line, in the surface's frame.
    pub origin: Vec<f64>,
    /// The line's unit direction.
    pub along: Vec<f64>,
    /// The direction, times the radius, from the line to each ball's centre.
    pub centre: Vec<f64>,
    /// The unit directions from a ball's centre to where it touches each face.
    pub contacts: [Vec<f64>; 2],
    /// The radius over the surface's `u`, each piece starting where the one before ends.
    pub pieces: Vec<CanalPieceRecord>,
}

/// A piece of a canal's radius ([`CanalPiece`](golf_core::geometry::CanalPiece)):
/// `r(s) = Σ coefficients[k] (s - start)^k` from `from` to `to`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanalPieceRecord {
    /// Where the piece starts, in the surface's `u`.
    pub from: f64,
    /// Where the piece ends, in the surface's `u`.
    pub to: f64,
    /// The `s` the polynomial is taken about.
    pub start: f64,
    /// The polynomial's coefficients, lowest power first.
    pub coefficients: Vec<f64>,
}

impl CanalSurfaceRecord {
    fn from_kernel(c: &g::CanalRecord) -> Result<Self, Error> {
        Ok(Self {
            origin: coordinates(c.origin)?,
            along: coordinates(c.along)?,
            centre: coordinates(c.centre)?,
            contacts: [coordinates(c.contacts[0])?, coordinates(c.contacts[1])?],
            pieces: c
                .pieces
                .iter()
                .map(|p| {
                    finite([p.from, p.to, p.start])?;
                    Ok(CanalPieceRecord {
                        from: p.from,
                        to: p.to,
                        start: p.start,
                        coefficients: finite(p.coefficients.clone())?,
                    })
                })
                .collect::<Result<_, Error>>()?,
        })
    }

    fn to_kernel(&self) -> Result<g::CanalRecord, Error> {
        Ok(g::CanalRecord {
            origin: vector(&self.origin)?,
            along: vector(&self.along)?,
            centre: vector(&self.centre)?,
            contacts: [vector(&self.contacts[0])?, vector(&self.contacts[1])?],
            pieces: self
                .pieces
                .iter()
                .map(|p| g::CanalPiece {
                    from: p.from,
                    to: p.to,
                    start: p.start,
                    coefficients: p.coefficients.clone(),
                })
                .collect(),
        })
    }
}

pub(crate) fn finite<T: AsRef<[f64]>>(values: T) -> Result<T, Error> {
    if values.as_ref().iter().all(|v| v.is_finite()) {
        Ok(values)
    } else {
        Err(Error::Value(ValueError::NotFinite))
    }
}
fn coordinates<V: Coords>(v: V) -> Result<Vec<f64>, Error> {
    finite((0..V::DIM).map(|i| v[i]).collect())
}
fn vector<V: Coords>(values: &[f64]) -> Result<V, Error> {
    if values.len() != V::DIM {
        return Err(Error::Value(ValueError::Dimension));
    }
    finite(values)?;
    Ok(V::from_fn(|i| values[i]))
}

snapshot_record! {
    /// One section of a loft ([`LoftSection`](golf_core::geometry::LoftSection)).
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct LoftSectionRecord as SnapshotLoftSection {
        /// The section's curve, in space, in its own frame.
        pub curve: CurveRecord,
        /// Where the curve is placed in the surface's frame.
        pub placement: Transform,
        /// The range of the curve's `u` the section covers, either way.
        pub range: [f64; 2],
    }
}
/// The spline a loft of three or more sections follows across them
/// ([`LoftSpline`](golf_core::geometry::LoftSpline)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoftSplineRecord {
    /// The spline's knots.
    pub knots: Vec<f64>,
    /// The spline's degree.
    pub degree: usize,
    /// The inverse of the matrix of the spline's basis at the sections, one column after
    /// another: as many rows and columns as there are sections.
    pub inverse: Vec<f64>,
}

/// One piece of a [`MapRecord::Turning`] or [`MapRecord::Angle`] ([`Piece`](golf_core::geometry::Piece)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PieceRecord {
    /// The offset in the piece's function.
    pub offset: f64,
    /// The coefficient `a`.
    pub a: f64,
    /// The coefficient `b`.
    pub b: f64,
    /// The coefficient `c`.
    pub c: f64,
}
impl PieceRecord {
    fn from_kernel(p: &g::Piece) -> Result<Self, Error> {
        let piece = Self {
            offset: p.offset,
            a: p.a,
            b: p.b,
            c: p.c,
        };
        piece.check()?;
        Ok(piece)
    }

    fn check(&self) -> Result<(), Error> {
        finite([self.offset, self.a, self.b, self.c]).map(|_| ())
    }

    fn to_kernel(&self) -> Result<g::Piece, Error> {
        self.check()?;
        Ok(g::Piece {
            offset: self.offset,
            a: self.a,
            b: self.b,
            c: self.c,
        })
    }
}
snapshot_enum! {
    /// How a [`CurveRecord::Mapped`] curve's `u` is taken to its shape's, or one coordinate of a
    /// [`CurveRecord::Coordinates`] curve ([`Map`](golf_core::geometry::Map)).
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum MapRecord as SnapshotMap {
        /// A NURBS of one coordinate.
        Nurbs {
            /// The knots.
            knots: Knots,
            /// The control points, each of one coordinate.
            points: Vec<WeightedPoint>,
        },
        /// Pieces `(a·T + b) / (c·T + 1)`, with `T = tan((ω·u − offset) / 2)`, or `u − offset`
        /// where `ω` is zero ([`Turning`](golf_core::geometry::Turning)).
        Turning {
            /// `ω`, in radians per unit of `u`.
            omega: f64,
            /// Where the pieces meet, increasing from zero: one more than the pieces.
            breaks: Vec<f64>,
            /// The pieces.
            pieces: Vec<PieceRecord>,
        },
        /// Pieces each an angle whose half has a tangent linear fractional in `u`
        /// ([`Angle`](golf_core::geometry::Angle)).
        Angle {
            /// The factor the angle is multiplied by.
            scale: f64,
            /// Where the pieces meet, increasing from zero: one more than the pieces.
            breaks: Vec<f64>,
            /// The pieces.
            pieces: Vec<PieceRecord>,
        },
    }
}
impl MapRecord {
    fn from_kernel(map: &g::Map) -> Result<Self, Error> {
        Ok(match map {
            g::Map::Nurbs(m) => Self::Nurbs {
                knots: Knots::from_kernel(m.spline().knots()),
                points: m
                    .spline()
                    .homogeneous()
                    .iter()
                    .map(WeightedPoint::from_kernel)
                    .collect::<Result<_, _>>()?,
            },
            g::Map::Turning(m) => Self::Turning {
                omega: m.omega(),
                breaks: finite(m.breaks())?.to_vec(),
                pieces: m
                    .pieces()
                    .iter()
                    .map(PieceRecord::from_kernel)
                    .collect::<Result<_, _>>()?,
            },
            g::Map::Angle(m) => Self::Angle {
                scale: m.scale(),
                breaks: finite(m.breaks())?.to_vec(),
                pieces: m
                    .pieces()
                    .iter()
                    .map(PieceRecord::from_kernel)
                    .collect::<Result<_, _>>()?,
            },
        })
    }
    fn to_kernel(&self) -> Result<g::Map, Error> {
        Ok(match self {
            Self::Nurbs { knots, points } => g::Map::nurbs(n::Spline::from_homogeneous(
                knots.to_kernel()?,
                points
                    .iter()
                    .map(WeightedPoint::to_kernel)
                    .collect::<Result<_, _>>()?,
            )?)?,
            Self::Turning {
                omega,
                breaks,
                pieces,
            } => {
                finite(breaks)?;
                g::Map::Turning(g::Turning::new(
                    *omega,
                    breaks.clone(),
                    pieces
                        .iter()
                        .map(PieceRecord::to_kernel)
                        .collect::<Result<_, _>>()?,
                )?)
            }
            Self::Angle {
                scale,
                breaks,
                pieces,
            } => {
                finite(breaks)?;
                g::Map::Angle(g::Angle::new(
                    *scale,
                    breaks.clone(),
                    pieces
                        .iter()
                        .map(PieceRecord::to_kernel)
                        .collect::<Result<_, _>>()?,
                )?)
            }
        })
    }
}

snapshot_record! {
    /// A frame carried along a path, which a [`SurfaceRecord::Sweep`] carries its profile in
    /// ([`SweepFrame`](golf_core::geometry::SweepFrame)).
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct SweepFrameRecord as SnapshotSweepFrame {
        /// The path, in space, in its own frame.
        pub path: CurveRecord,
        /// Where the path is placed in the surface's frame.
        pub placement: Transform,
        /// How the frame turns along the path.
        pub orientation: FrameOrientation,
        /// Moves the origin along the frame's x and y at each of the path's parameters.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub offset: Option<Box<PcurveRecord>>,
    }
}
snapshot_enum! {
    /// How a [`SweepFrameRecord`] turns along its path.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum FrameOrientation as SnapshotFrameOrientation {
        /// A frame along a circular arc or helix, with its x at the start given.
        Analytic {
            /// The frame's x direction at the path's start, in the path's frame.
            initial_x: [f64; 3],
            /// Whether the frame follows the path's curvature (Frenet); otherwise it turns as
            /// little as it can about the tangent.
            frenet: bool,
        },
        /// A frame through x directions at parameters of the path
        /// ([`HermiteFrame`](golf_core::geometry::HermiteFrame)).
        Hermite {
            /// The x directions, from the path's start to its end.
            samples: Vec<FrameSample>,
            /// Whether x turns about the tangent at the path's torsion at each sample (Frenet);
            /// otherwise it does not turn there.
            frenet: bool,
        },
    }
}
/// The x direction of a [`FrameOrientation::Hermite`] frame at one parameter of its path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameSample {
    /// The path's `u`.
    pub u: f64,
    /// The frame's x direction there, in the path's frame.
    pub x: [f64; 3],
}
impl SweepFrameRecord {
    fn from_kernel(frame: &g::SweepFrame) -> Result<Self, Error> {
        if let Some((base, offset)) = frame.shift() {
            return Ok(Self {
                offset: Some(Box::new(PcurveRecord::from_kernel(offset)?)),
                ..Self::from_kernel(base)?
            });
        }
        let orientation = if let Some(initial_x) = frame.initial_x() {
            FrameOrientation::Analytic {
                initial_x: initial_x.to_array(),
                frenet: frame.mode() == g::FrameMode::Frenet,
            }
        } else {
            let hermite = frame
                .hermite()
                .ok_or(Error::Unsupported(Unsupported::SweepFrame))?;
            FrameOrientation::Hermite {
                samples: hermite
                    .samples()
                    .into_iter()
                    .map(|(u, x)| FrameSample {
                        u: u.0,
                        x: x.to_array(),
                    })
                    .collect(),
                frenet: hermite.mode() == g::FrameMode::Frenet,
            }
        };
        Ok(Self {
            path: CurveRecord::from_kernel(&frame.path().geometry)?,
            placement: Transform::from_kernel(frame.path().isometry),
            orientation,
            offset: None,
        })
    }
    fn to_kernel(&self) -> Result<g::SweepFrame, Error> {
        let path = g::Placed::new(self.path.to_kernel()?, self.placement.to_kernel()?);
        let frame = match &self.orientation {
            FrameOrientation::Analytic { initial_x, frenet } => g::SweepFrame::analytic(
                path,
                Vector3::from_array(*initial_x),
                if *frenet {
                    g::FrameMode::Frenet
                } else {
                    g::FrameMode::RotationMinimizing
                },
            )?,
            FrameOrientation::Hermite { samples, frenet } => {
                g::SweepFrame::interpolated(g::HermiteFrame::with_mode(
                    path,
                    &samples
                        .iter()
                        .map(|s| (g::Umm(s.u), Vector3::from_array(s.x)))
                        .collect::<Vec<_>>(),
                    if *frenet {
                        g::FrameMode::Frenet
                    } else {
                        g::FrameMode::RotationMinimizing
                    },
                )?)
            }
        };
        Ok(match &self.offset {
            Some(offset) => g::SweepFrame::shifted(frame, offset.to_kernel()?)?,
            None => frame,
        })
    }
}
