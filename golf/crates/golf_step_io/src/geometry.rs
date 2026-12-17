/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Points, placements, curves and surfaces, in millimetres and radians.

use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Ellipse;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::OffsetOptions;
use golf_core::geometry::Plane;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::Recognised;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::UVmm;
use golf_core::geometry::offset_surface;
use golf_core::nurbs::CurveEnd;
use golf_core::nurbs::Homogeneous;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::Spline;
use golf_core::nurbs::SplineSurface;
use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_step::Entity;
use golf_step::Id;
use golf_step::Record;
use golf_step::StepData;
use golf_step::Value;
use itertools::Itertools;

use crate::error::At;
use crate::error::InstanceKind;
use crate::error::Problem;
use crate::error::Read;
use crate::error::problem;
use crate::error::unsupported;
use crate::units::Units;

/// The share of a NURBS's domain width to which an edge's ends are found on it, and within which
/// an end is taken as the domain's end. A reading rule of STEP, not the rounding of a parameter:
/// it scales with the domain's width, not with the size of its ends, so that a domain far from
/// zero does not move an end that is a short length along the curve from the domain's end onto it.
const ENDPOINT_SHARE: f64 = 1e-12;

/// The entities read as B-spline surfaces, simple or in complex instances.
const B_SPLINE_SURFACES: [&str; 5] = [
    "B_SPLINE_SURFACE",
    "B_SPLINE_SURFACE_WITH_KNOTS",
    "BEZIER_SURFACE",
    "QUASI_UNIFORM_SURFACE",
    "UNIFORM_SURFACE",
];

/// Reads geometry from `data` in one representation's units.
#[derive(Clone, Copy)]
pub(crate) struct Geometry<'a> {
    pub data: &'a StepData,
    pub units: Units,
    /// How close two points must be to be one, in millimetres.
    pub tolerance: f64,
    /// The largest length or coordinate read, in millimetres.
    pub max_length: f64,
    /// The most parts of a surface one search for its nearest point examines.
    pub search_limit: usize,
}

/// An `AXIS2_PLACEMENT_3D`: an origin, and unit z and x axes at right angles.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Axes {
    pub origin: Point3,
    pub z: Vector3,
    pub x: Vector3,
}

impl Axes {
    fn y(&self) -> Vector3 {
        self.z.cross(self.x)
    }

    pub fn isometry(&self) -> Result<Isometry<3>, GeometryError> {
        golf_core::geometry::isometry_from_axes(self.origin, self.z, self.x)
    }
}

/// A file's surface, as it is read.
pub(crate) struct FileSurface {
    pub surface: Surface,
    pub isometry: golf_spaces::Rigid<Isometry<3>>,
    /// Whether the file wrote it as a NURBS, a swept surface or a spindle or horn torus, and it
    /// was found to be a plane, cylinder, cone, sphere, torus or surface of revolution.
    pub recognised: bool,
    /// Whether its normal points the other way from the file's.
    pub reversed: bool,
    /// How far the file's surface was found from it, where it was recognised.
    pub apart: Error,
    /// How far snapping the sides that nearly collapse to points moved the file's surface.
    pub snapped: f64,
}

impl FileSurface {
    fn analytic((surface, isometry): (Surface, Isometry<3>)) -> Result<Self, GeometryError> {
        let isometry = golf_spaces::Rigid::new(isometry)?;
        Ok(Self {
            surface,
            isometry,
            recognised: false,
            reversed: false,
            apart: Error::ZERO,
            snapped: 0.,
        })
    }
}

/// A file's 3D curve, before it is cut to an edge.
#[derive(Clone, Debug)]
pub(crate) enum FileCurve {
    /// Through `origin` along unit `direction`.
    Line { origin: Point3, direction: Vector3 },
    /// `origin + a·cos θ·x + b·sin θ·y`: a circle where `a` and `b` are equal.
    Conic { axes: Axes, radii: (f64, f64) },
    /// With clamped knots.
    Nurbs(Spline<Vector3>),
}

impl Geometry<'_> {
    fn entity(&self, id: Id) -> Read<&Entity> {
        self.data.entity(id).at(id)
    }

    fn record(&self, id: Id, name: &str) -> Read<&Record> {
        self.data.record(id, name).at(id)
    }

    /// A length or coordinate of instance `id` in the file's units, in millimetres: an error
    /// where it is larger than [`Self::max_length`].
    fn length(&self, id: Id, value: f64) -> Read<f64> {
        let length = value * self.units.length;
        match length.abs() <= self.max_length {
            true => Ok(length),
            false => Err(problem(
                id,
                Problem::TooLarge {
                    length,
                    limit: self.max_length,
                },
            )),
        }
    }

    /// A `CARTESIAN_POINT` with `V::DIM` coordinates, scaled to millimetres.
    pub fn point<V: Coords>(&self, id: Id) -> Read<V> {
        let coords = self.record(id, "CARTESIAN_POINT")?.reals(1).at(id)?;
        if coords.len() < V::DIM {
            return Err(problem(
                id,
                Problem::Coordinates {
                    found: coords.len(),
                    needed: V::DIM,
                },
            ));
        }
        let scaled = coords
            .iter()
            .take(V::DIM)
            .map(|&x| self.length(id, x))
            .collect::<Read<Vec<_>>>()?;
        Ok(V::from_fn(|i| scaled[i]))
    }

    pub fn point3(&self, id: Id) -> Read<Point3> {
        self.point(id)
    }

    /// A `VERTEX_POINT`'s point.
    pub fn vertex_point(&self, id: Id) -> Read<Point3> {
        let r = self.record(id, "VERTEX_POINT")?;
        self.point3(r.reference(1).at(id)?)
    }

    /// An `EDGE_CURVE`'s two `VERTEX_POINT`s, from its start to its end.
    pub fn edge_vertices(&self, id: Id) -> Read<[Id; 2]> {
        let r = self.record(id, "EDGE_CURVE")?;
        Ok([r.reference(1).at(id)?, r.reference(2).at(id)?])
    }

    /// A `DIRECTION`, normalised.
    pub fn direction(&self, id: Id) -> Read<Vector3> {
        let ratios = self.record(id, "DIRECTION")?.reals(1).at(id)?;
        if ratios.len() < 3 {
            return Err(problem(id, Problem::Ratios(ratios.len())));
        }
        Vector3::new(ratios[0], ratios[1], ratios[2])
            .try_normalize_over(1e-300)
            .ok_or_else(|| problem(id, Problem::ZeroDirection))
    }

    /// A `VECTOR`: its direction times its magnitude, in millimetres.
    pub fn vector(&self, id: Id) -> Read<Vector3> {
        let record = self.record(id, "VECTOR")?;
        let direction = self.direction(record.reference(1).at(id)?)?;
        Ok(direction * self.length(id, record.real(2).at(id)?)?)
    }

    /// An `AXIS2_PLACEMENT_3D`, missing axes taken as Part 42 does.
    pub fn axes(&self, id: Id) -> Read<Axes> {
        let record = self.record(id, "AXIS2_PLACEMENT_3D")?;
        let origin = self.point3(record.reference(1).at(id)?)?;
        let z = match record.optional_reference(2).at(id)? {
            Some(axis) => self.direction(axis)?,
            None => Vector3::Z,
        };
        // Part 42 takes x where the axis is not along it, and otherwise y.
        let x = match record.optional_reference(3).at(id)? {
            Some(reference) => self.direction(reference)?,
            None if z.x.abs() < 1. - 1e-12 => Vector3::X,
            None => Vector3::Y,
        };
        let x = (x - z * x.dot(z))
            .try_normalize_over(1e-12)
            .ok_or_else(|| problem(id, Problem::ReferenceAlongAxis))?;
        Ok(Axes { origin, z, x })
    }

    /// A 3D curve, looking through `SURFACE_CURVE`s and the like to their 3D curve.
    pub fn curve(&self, id: Id) -> Read<FileCurve> {
        let entity = self.entity(id)?;
        if let Some(record) = entity.simple() {
            match record.name.as_str() {
                "LINE" => {
                    let origin = self.point3(record.reference(1).at(id)?)?;
                    let vector = self.vector(record.reference(2).at(id)?)?;
                    let direction = vector
                        .try_normalize_over(1e-300)
                        .ok_or_else(|| problem(id, Problem::LineDirection))?;
                    return Ok(FileCurve::Line { origin, direction });
                }
                "CIRCLE" => {
                    let axes = self.axes(record.reference(1).at(id)?)?;
                    let radius = self.length(id, record.real(2).at(id)?)?;
                    return Ok(FileCurve::Conic {
                        axes,
                        radii: (radius, radius),
                    });
                }
                "ELLIPSE" => {
                    let axes = self.axes(record.reference(1).at(id)?)?;
                    let radii = (
                        self.length(id, record.real(2).at(id)?)?,
                        self.length(id, record.real(3).at(id)?)?,
                    );
                    return Ok(FileCurve::Conic { axes, radii });
                }
                "TRIMMED_CURVE" => return self.curve(record.reference(1).at(id)?),
                "POLYLINE" => {
                    let points = record
                        .references(1)
                        .at(id)?
                        .into_iter()
                        .map(|p| self.point3(p))
                        .collect::<Read<Vec<_>>>()?;
                    return Ok(FileCurve::Nurbs(polyline(points).at(id)?));
                }
                "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" => {
                    return self.curve(record.reference(1).at(id)?);
                }
                _ => {}
            }
        }
        if entity.is("B_SPLINE_CURVE")
            || entity.is("B_SPLINE_CURVE_WITH_KNOTS")
            || entity.is("BEZIER_CURVE")
            || entity.is("QUASI_UNIFORM_CURVE")
            || entity.is("UNIFORM_CURVE")
        {
            return Ok(FileCurve::Nurbs(self.b_spline_curve(entity)?));
        }
        Err(unsupported(id, InstanceKind::Curve, entity.name()))
    }

    /// A B-spline curve of any kind, simple or complex (rational), with its knots clamped.
    fn b_spline_curve(&self, entity: &Entity) -> Read<Spline<Vector3>> {
        let id = entity.id;
        // The inherited parameters: in one record for a simple instance, or split across its
        // parts for a complex one.
        let (base, base_at) = match entity.simple() {
            Some(record) => (record, 1),
            None => (entity.expect("B_SPLINE_CURVE").at(id)?, 0),
        };
        let degree = degree(base.integer(base_at).at(id)?).at(id)?;
        let points = base
            .references(base_at + 1)
            .at(id)?
            .into_iter()
            .map(|p| self.point3(p))
            .collect::<Read<Vec<_>>>()?;
        let knots = match (entity.simple(), entity.record("B_SPLINE_CURVE_WITH_KNOTS")) {
            (Some(record), Some(_)) => expand(
                record.integers(6).at(id)?,
                record.reals(7).at(id)?,
                degree,
                points.len(),
            )
            .at(id)?,
            (None, Some(record)) => expand(
                record.integers(0).at(id)?,
                record.reals(1).at(id)?,
                degree,
                points.len(),
            )
            .at(id)?,
            _ => implicit_knots(entity, degree, points.len()).at(id)?,
        };
        let weights = match entity.record("RATIONAL_B_SPLINE_CURVE") {
            Some(record) => Some(record.reals(0).at(id)?),
            None => None,
        };
        // STEP allows knots that are not clamped at the ends of the domain.
        let knots = KnotVector::unclamped(knots, degree).at(id)?;
        Spline::from_homogeneous(knots, homogeneous(points, weights))
            .and_then(|curve| curve.clamped())
            .at(id)
    }

    /// A surface, given points on the face it bounds to size a straight profile of a swept
    /// surface, and the part of a surface of revolution to make.
    pub fn surface(&self, id: Id, face_points: &[Point3]) -> Read<FileSurface> {
        let entity = self.entity(id)?;
        if let Some(record) = entity.simple() {
            let axes = || self.axes(record.reference(1).at(id)?);
            let placed = |made: Result<(Surface, Isometry<3>), GeometryError>| {
                made.and_then(FileSurface::analytic).at(id)
            };
            match record.name.as_str() {
                "PLANE" => {
                    let a = axes()?;
                    return placed(Plane::about(a.origin, a.z, a.x).map(|(s, i)| (s.into(), i)));
                }
                "CYLINDRICAL_SURFACE" => {
                    let (a, radius) = (axes()?, self.length(id, record.real(2).at(id)?)?);
                    return placed(
                        Cylinder::about(a.origin, a.z, a.x, radius).map(|(s, i)| (s.into(), i)),
                    );
                }
                "CONICAL_SURFACE" => {
                    let (a, radius) = (axes()?, self.length(id, record.real(2).at(id)?)?);
                    let half_angle = record.real(3).at(id)? * self.units.angle;
                    return placed(
                        Cone::about(a.origin, a.z, a.x, radius, half_angle)
                            .map(|(s, i)| (s.into(), i)),
                    );
                }
                "SPHERICAL_SURFACE" => {
                    let (a, radius) = (axes()?, self.length(id, record.real(2).at(id)?)?);
                    return placed(
                        Sphere::about(a.origin, a.z, a.x, radius).map(|(s, i)| (s.into(), i)),
                    );
                }
                "TOROIDAL_SURFACE" | "DEGENERATE_TOROIDAL_SURFACE" => {
                    let a = axes()?;
                    let (major, minor) = (
                        self.length(id, record.real(2).at(id)?)?,
                        self.length(id, record.real(3).at(id)?)?,
                    );
                    if major > minor {
                        return placed(
                            Torus::about(a.origin, a.z, a.x, major, minor)
                                .map(|(s, i)| (s.into(), i)),
                        );
                    }
                    // A spindle or horn torus: the part of its tube outside its axis (or, if the
                    // file selects it, inside), turned about the axis.
                    let outer = match record.name.as_str() {
                        "DEGENERATE_TOROIDAL_SURFACE" => record.boolean(4).at(id)?,
                        _ => true,
                    };
                    let crossing = real::acos((-major / minor).clamp(-1., 1.));
                    let (from, to) = match outer {
                        true => (-crossing, crossing),
                        false => (crossing, TAU - crossing),
                    };
                    let tube = Spline::arc(
                        a.origin + a.x * major,
                        [a.x * minor, a.z * minor],
                        from,
                        to,
                        false,
                    )
                    .at(id)?;
                    return self
                        .nurbs_surface(revolve(&tube, a.origin, a.z, a.x).at(id)?)
                        .at(id);
                }
                "RECTANGULAR_TRIMMED_SURFACE" => {
                    return self.surface(record.reference(1).at(id)?, face_points);
                }
                "OFFSET_SURFACE" => return self.offset(id, record, face_points),
                "SURFACE_OF_LINEAR_EXTRUSION" => {
                    let profile = self.profile(record.reference(1).at(id)?, face_points)?;
                    // The profile is clamped. Evaluating its basis at the ends can introduce
                    // rounding even when the first and last control points coincide.
                    let points = profile.homogeneous();
                    let closed = points
                        .first()
                        .zip(points.last())
                        .is_some_and(|(first, last)| first.point() == last.point());
                    let profile = if closed {
                        let knots = profile.knots();
                        let closed =
                            KnotVector::new(knots.knots().to_vec(), knots.degree(), true).at(id)?;
                        Spline::from_homogeneous(closed, points.to_vec()).at(id)?
                    } else {
                        profile
                    };
                    let along = self.vector(record.reference(2).at(id)?)?;
                    let found = Surface::extruded(&profile, along, self.tolerance).at(id)?;
                    return Ok(FileSurface {
                        recognised: !matches!(found.surface, Surface::Extrusion(_)),
                        surface: found.surface,
                        isometry: found.isometry,
                        reversed: found.reversed,
                        apart: found.apart,
                        snapped: 0.,
                    });
                }
                "SURFACE_OF_REVOLUTION" => {
                    let profile = self.profile(record.reference(1).at(id)?, face_points)?;
                    let axis_id = record.reference(2).at(id)?;
                    let axis = self.record(axis_id, "AXIS1_PLACEMENT")?;
                    let origin = self.point3(axis.reference(1).at(axis_id)?)?;
                    let z = match axis.optional_reference(2).at(axis_id)? {
                        Some(d) => self.direction(d)?,
                        None => Vector3::Z,
                    };
                    let x = towards_profile(&profile, origin, z)
                        .ok_or_else(|| problem(id, Problem::ProfileOnAxis))?;
                    return self
                        .nurbs_surface(revolve(&profile, origin, z, x).at(id)?)
                        .at(id);
                }
                _ => {}
            }
        }
        if B_SPLINE_SURFACES.iter().any(|name| entity.is(name)) {
            return self.nurbs_surface(self.b_spline_surface(entity)?).at(id);
        }
        Err(unsupported(id, InstanceKind::Surface, entity.name()))
    }

    /// An `OFFSET_SURFACE`: its basis moved its distance along the basis's normal. A basis whose
    /// recognised form has no offset, but which the file gives as a B-spline surface or an
    /// extrusion, is offset as that NURBS.
    fn offset(&self, id: Id, record: &Record, face_points: &[Point3]) -> Read<FileSurface> {
        let basis = record.reference(1).at(id)?;
        let distance = self.length(id, record.real(2).at(id)?)?;
        match offset(self.surface(basis, face_points)?, distance, face_points) {
            Err(GeometryError::UnsupportedOffset) => {
                match self.offset_basis_nurbs(basis, face_points)? {
                    Some(nurbs) => {
                        offset(self.unrecognised(nurbs).at(id)?, distance, face_points).at(id)
                    }
                    None => Err(problem(id, GeometryError::UnsupportedOffset)),
                }
            }
            found => found.at(id),
        }
    }

    /// Surface `id` as a NURBS, where the file gives it as a B-spline surface or a surface of
    /// linear extrusion, the extrusion over every height at which a point of its section is
    /// within `face_points`' extent along it.
    fn offset_basis_nurbs(&self, id: Id, face_points: &[Point3]) -> Read<Option<SplineSurface>> {
        let entity = self.entity(id)?;
        if B_SPLINE_SURFACES.iter().any(|name| entity.is(name)) {
            return self.b_spline_surface(entity).map(Some);
        }
        let Some(record) = entity.simple() else {
            return Ok(None);
        };
        match record.name.as_str() {
            "RECTANGULAR_TRIMMED_SURFACE" => {
                self.offset_basis_nurbs(record.reference(1).at(id)?, face_points)
            }
            "SURFACE_OF_LINEAR_EXTRUSION" => {
                let profile = self.profile(record.reference(1).at(id)?, face_points)?;
                let along = self
                    .vector(record.reference(2).at(id)?)?
                    .try_normalize_over(1e-300)
                    .ok_or_else(|| problem(id, Problem::ZeroDirection))?;
                let height = |p: Point3| (p - Point3::ZERO).dot(along);
                // A section point's height is between its control points' least and greatest, and
                // an offset moves no point along the extrusion.
                let (least, most) =
                    extent_of(profile.homogeneous().iter().map(|h| height(h.point())));
                let (low, high) = extent(face_points, |p| height(*p));
                let (low, high) = (low - most, high - least);
                let net = profile
                    .homogeneous()
                    .iter()
                    .flat_map(|h| {
                        [low, high].map(|v| Homogeneous::new(h.point() + along * v, h.weight))
                    })
                    .collect();
                let heights = KnotVector::new(vec![low, low, high, high], 1, false).at(id)?;
                SplineSurface::from_homogeneous(profile.knots().clone(), heights, net)
                    .map(Some)
                    .at(id)
            }
            _ => Ok(None),
        }
    }

    fn b_spline_surface(&self, entity: &Entity) -> Read<SplineSurface> {
        let id = entity.id;
        let (base, at) = match entity.simple() {
            Some(record) => (record, 1),
            None => (entity.expect("B_SPLINE_SURFACE").at(id)?, 0),
        };
        let (degree_u, degree_v) = (
            degree(base.integer(at).at(id)?).at(id)?,
            degree(base.integer(at + 1).at(id)?).at(id)?,
        );
        let rows = base
            .list(at + 2)
            .at(id)?
            .iter()
            .map(|row| {
                row.as_list()
                    .ok_or_else(|| problem(id, Problem::ControlRows))?
                    .iter()
                    .map(|p| match p {
                        Value::Ref(p) => self.point3(*p),
                        _ => Err(problem(id, Problem::ControlPoint)),
                    })
                    .collect::<Read<Vec<_>>>()
            })
            .collect::<Read<Vec<_>>>()?;
        let (count_u, count_v) = (rows.len(), rows.first().map_or(0, Vec::len));
        if rows.iter().any(|row| row.len() != count_v) {
            return Err(problem(id, Problem::RowLengths));
        }
        let knots = match (
            entity.simple(),
            entity.record("B_SPLINE_SURFACE_WITH_KNOTS"),
        ) {
            (Some(record), Some(_)) => (
                expand(
                    record.integers(8).at(id)?,
                    record.reals(10).at(id)?,
                    degree_u,
                    count_u,
                )
                .at(id)?,
                expand(
                    record.integers(9).at(id)?,
                    record.reals(11).at(id)?,
                    degree_v,
                    count_v,
                )
                .at(id)?,
            ),
            (None, Some(record)) => (
                expand(
                    record.integers(0).at(id)?,
                    record.reals(2).at(id)?,
                    degree_u,
                    count_u,
                )
                .at(id)?,
                expand(
                    record.integers(1).at(id)?,
                    record.reals(3).at(id)?,
                    degree_v,
                    count_v,
                )
                .at(id)?,
            ),
            _ => (
                implicit_knots(entity, degree_u, count_u).at(id)?,
                implicit_knots(entity, degree_v, count_v).at(id)?,
            ),
        };
        let weights = match entity.record("RATIONAL_B_SPLINE_SURFACE") {
            Some(record) => Some(
                record
                    .list(0)
                    .at(id)?
                    .iter()
                    .map(|row| {
                        row.as_list()
                            .ok_or_else(|| problem(id, Problem::WeightRows))?
                            .iter()
                            .map(|w| w.as_real().ok_or_else(|| problem(id, Problem::Weight)))
                            .collect::<Read<Vec<_>>>()
                    })
                    .collect::<Read<Vec<_>>>()?,
            ),
            None => None,
        };
        if let Some(weights) = &weights
            && (weights.len() != count_u || weights.iter().any(|row| row.len() != count_v))
        {
            return Err(problem(id, Problem::WeightCount));
        }
        let net = rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| homogeneous(row, weights.as_ref().map(|w| w[i].clone())))
            .collect_vec();
        // STEP allows knots that are not clamped at the ends of the domain. The rows run along
        // `v`, one for each control point along `u`.
        let (u, v) = (
            KnotVector::unclamped(knots.0, degree_u).at(id)?,
            KnotVector::unclamped(knots.1, degree_v).at(id)?,
        );
        SplineSurface::from_homogeneous(u, v, net.concat())
            .and_then(|surface| surface.clamped())
            .at(id)
    }

    /// `surface` as the plane, cylinder, cone, sphere, torus or surface of revolution it is, or
    /// else as a NURBS in standard position: periodic in each parameter where its two edges are
    /// one curve, and with each edge within the tolerance of one point collapsed to it.
    fn nurbs_surface(&self, surface: SplineSurface) -> Result<FileSurface, GeometryError> {
        if let Some(found) = Surface::recognised(&surface, self.tolerance) {
            let found = if matches!(found.surface, Surface::Revolution(_)) {
                sphere_from_poles(&surface).unwrap_or(found)
            } else {
                found
            };
            return Ok(FileSurface {
                surface: found.surface,
                isometry: found.isometry,
                recognised: true,
                reversed: found.reversed,
                apart: found.apart,
                snapped: 0.,
            });
        }
        self.unrecognised(surface)
    }

    /// `surface` as a NURBS in standard position, as [`Self::nurbs_surface`] gives one it does not
    /// recognise.
    fn unrecognised(&self, surface: SplineSurface) -> Result<FileSurface, GeometryError> {
        let (surface, isometry, snapped) =
            golf_core::geometry::NurbsSurface::imported(surface, self.tolerance)?;
        Ok(FileSurface {
            snapped,
            ..FileSurface::analytic((surface.into(), isometry))?
        })
    }

    /// The profile of a swept surface as a NURBS curve. A line is cut to cover `face_points`.
    fn profile(&self, id: Id, face_points: &[Point3]) -> Read<Spline<Vector3>> {
        match self.curve(id)? {
            FileCurve::Nurbs(nurbs) => Ok(nurbs),
            FileCurve::Line { origin, direction } => {
                let (low, high) = extent(face_points, |p| (p - origin).dot(direction));
                Spline::new(
                    KnotVector::new(vec![low, low, high, high], 1, false).at(id)?,
                    vec![origin + direction * low, origin + direction * high],
                    None,
                )
                .at(id)
            }
            FileCurve::Conic { axes, radii } => {
                let circle = Spline::arc(axes.origin, [axes.x, axes.y()], 0., TAU, false).at(id)?;
                // A circle stretched along its axes is the ellipse.
                let points = circle
                    .homogeneous()
                    .iter()
                    .map(|h| {
                        let d = h.point() - axes.origin;
                        let (x, y) = (d.dot(axes.x), d.dot(axes.y()));
                        let p = axes.origin + axes.x * (x * radii.0) + axes.y() * (y * radii.1);
                        Homogeneous::new(p, h.weight)
                    })
                    .collect();
                Spline::from_homogeneous(circle.knots().clone(), points).at(id)
            }
        }
    }
}

fn sphere_from_poles(surface: &SplineSurface) -> Option<Recognised> {
    let (u_knots, v_knots) = (surface.u_knots(), surface.v_knots());
    let bound = rounding::of(rounding::size_of(
        surface.homogeneous().iter().map(|h| h.point()),
    ));
    // A single meridian span can have a pole at both ends and no parallel at a knot.
    let poles = |knots: &KnotVector, isocurve: fn(&SplineSurface, f64) -> Spline<Vector3>| {
        if knots.spans().count() != 1 {
            return None;
        }
        let (low, high) = knots.domain();
        let [a, b] = [low, high].map(|at| {
            let curve = isocurve(surface, at);
            let point = curve.homogeneous().first()?.point();
            curve
                .homogeneous()
                .iter()
                .all(|h| (h.point() - point).length() <= bound)
                .then_some(point)
        });
        Some([a?, b?])
    };
    let [a, b] = poles(u_knots, SplineSurface::isocurve_u)
        .or_else(|| poles(v_knots, SplineSurface::isocurve_v))?;
    let axis = b - a;
    let centre = a + axis / 2.;
    let radius = axis.length() / 2.;
    let samples = |knots: &KnotVector| {
        // Squared radius in homogeneous coordinates has twice the spline's degree.
        let steps = 2 * knots.degree();
        let breaks = knots.breakpoints().collect_vec();
        breaks
            .array_windows()
            .flat_map(|[a, b]| (0..steps).map(move |i| a + (b - a) * i as f64 / steps as f64))
            .chain(breaks.last().copied())
            .collect_vec()
    };
    let apart = samples(u_knots)
        .into_iter()
        .cartesian_product(samples(v_knots))
        .try_fold(0_f64, |apart, (u, v)| {
            let gap = ((surface.point(Point2::new(u, v)) - centre).length() - radius).abs();
            (gap <= bound).then_some(apart.max(gap))
        })?;
    let (min, max) = surface.domain();
    let middle = (min + max) / 2.;
    let out = surface.point(middle) - centre;
    let (sphere, isometry) = Sphere::about(centre, axis, out, radius).ok()?;
    Some(Recognised {
        surface: Surface::Sphere(sphere),
        isometry: golf_spaces::Rigid::new(isometry).ok()?,
        reversed: out.dot(surface.normal(middle)) < 0.,
        apart: Error::estimated(apart),
    })
}

/// `curve` from `start` to `end`, which are on it, as an edge: its curve in standard position,
/// the isometry that places it, and how far a NURBS recognised as a simpler curve was found from
/// it. The edge runs along the curve where `same_sense`, and against it otherwise. Where `closed`,
/// it goes all the way round. `None` for an edge shorter than `tolerance`.
pub(crate) fn trimmed(
    curve: &FileCurve,
    start: &Point3,
    end: &Point3,
    closed: bool,
    same_sense: bool,
    tolerance: f64,
) -> Result<Option<(Curve<Vector3>, Isometry<3>, Error)>, Problem> {
    let sense = if same_sense { 1. } else { -1. };
    match curve {
        FileCurve::Line { origin, direction } => {
            let along = |p: &Point3| (p - origin).dot(*direction);
            let length = (along(end) - along(start)) * sense;
            if length.abs() <= tolerance {
                return Ok(None);
            }
            if length < 0. {
                return Err(Problem::WrongWay(-length));
            }
            // The file's line sets the sense, but can miss a shared vertex. Keep the
            // topological endpoints so that consecutive straight edges meet there.
            let foot = |p| origin + direction * along(p);
            let gap = (start - foot(start))
                .length()
                .max((end - foot(end)).length());
            let (line, isometry) =
                if gap <= crate::read::MAX_TOLERANCE.min(END_REPAIR_SHARE * length) {
                    Line::between(start, end)?
                } else {
                    // Leave large discrepancies for add_edge to report as gaps.
                    Line::along(&foot(start), &(direction * sense), length)?
                };
            Ok(Some((Curve::Line(line), isometry, Error::ZERO)))
        }
        FileCurve::Conic { axes, radii } => {
            let (a, b) = *radii;
            let angle = |p: &Point3| {
                let d = p - axes.origin;
                real::atan2(d.dot(axes.y()) / b, d.dot(axes.x) / a)
            };
            let (from, to) = (angle(start), angle(end));
            let turn = match closed {
                true => TAU,
                false => ((to - from) * sense).rem_euclid(TAU),
            };
            // Vertices at the same angle bound no arc.
            if turn * a.max(b) <= tolerance {
                return Ok(None);
            }
            let y = axes.y() * sense;
            let made = match a == b {
                true => {
                    let on =
                        axes.origin + (axes.x * real::cos(from) + axes.y() * real::sin(from)) * a;
                    let tangent = axes.z.cross(on - axes.origin) * sense;
                    Circle::from_centre(&axes.origin, &on, &tangent, turn * a)
                        .map(|(c, i)| (Curve::Circle(c), i))
                }
                false => {
                    let scale = (a + b) / 2.;
                    Ellipse::from_centre(
                        &axes.origin,
                        &axes.x,
                        &y,
                        (a, b),
                        from * sense,
                        turn * scale,
                    )
                    .map(|(e, i)| (Curve::Ellipse(e), i))
                }
            };
            Ok(Some(made.map(|(c, i)| (c, i, Error::ZERO))?))
        }
        FileCurve::Nurbs(nurbs) => {
            // Projected and trimmed in the parameters of the curve moved to start at zero.
            let along = NurbsCurve::new(nurbs.clone())?;
            let spline = along.spline();
            let span = along.span();
            let ends_meet = (spline.point(0.) - spline.point(span)).length() <= tolerance;
            let endpoint_precision = ENDPOINT_SHARE * span;
            let snap = |t: f64| match t {
                t if t.abs() <= endpoint_precision => 0.,
                t if (t - span).abs() <= endpoint_precision => span,
                t => t,
            };
            let project = |p: &Point3| {
                let request = ProjectionRequest::Parameter(endpoint_precision);
                along.project_for_or(p, None, request, 0.).0
            };
            let (t_start, t_end) = (snap(project(start)), snap(project(end)));
            // Along the curve's own direction.
            let (low, high) = match same_sense {
                true => (t_start, t_end),
                false => (t_end, t_start),
            };
            // On a curve whose ends meet, an edge can run on past its end to its start.
            let wraps = ends_meet && (closed || high < low);
            if closed && !ends_meet {
                return Err(Problem::ClosedOpenCurve);
            }
            if !wraps && high <= low {
                if (spline.point(high) - spline.point(low)).length() <= tolerance {
                    return Ok(None);
                }
                let min = nurbs.domain().0;
                return Err(Problem::WrongOrder {
                    low: low + min,
                    high: high + min,
                });
            }
            let piece = match wraps {
                true => wrapped(spline, low, if closed { low } else { high })?,
                false if (low, high) == (0., span) => spline.clone(),
                false => spline.segment(low, high)?,
            };
            let piece = if ends_meet || spline.knots().is_closed() {
                piece
            } else {
                let (first, last) = if same_sense {
                    (start, end)
                } else {
                    (end, start)
                };
                fit_endpoints(
                    piece,
                    (low == 0.).then_some(*first),
                    (high == span).then_some(*last),
                )?
            };
            let piece = match same_sense {
                true => piece,
                false => piece.reversed(),
            };
            if shorter_than(&piece, tolerance) {
                return Ok(None);
            }
            Ok(Some(Curve::recognised(piece, tolerance)?))
        }
    }
}

/// Limit a repair to one percent of the local control segment so it cannot
/// reverse a short end tangent, even within the STEP import tolerance ceiling.
const END_REPAIR_SHARE: f64 = 0.01;

fn fit_endpoints(
    mut piece: Spline<Vector3>,
    first: Option<Point3>,
    last: Option<Point3>,
) -> Result<Spline<Vector3>, GeometryError> {
    let end = piece.homogeneous().len() - 1;
    for (side, i, neighbour, vertex) in [
        (CurveEnd::Start, 0, 1, first),
        (CurveEnd::End, end, end - 1, last),
    ] {
        let Some(vertex) = vertex else { continue };
        let poles = piece.homogeneous();
        let point = poles[i].point();
        let gap = (point - vertex).length();
        let length = (point - poles[neighbour].point()).length();
        // An exported interior trim becomes a clamped end. Leave gaps within the
        // precision of imported records alone on reread.
        if gap > crate::read::PRECISE_TOLERANCE
            && gap <= crate::read::MAX_TOLERANCE.min(END_REPAIR_SHARE * length)
        {
            piece = match piece.with_end_point(side, vertex) {
                Ok(moved) => moved,
                Err(GeometryError::NotClamped { .. }) => continue,
                Err(error) => return Err(error),
            };
        }
    }
    Ok(piece)
}

/// Whether `nurbs` is no longer than `tolerance`. The chord between its ends is no longer than it,
/// and, with positive weights, its control polygon no shorter, so its length is integrated only
/// where the tolerance falls between the two.
fn shorter_than(nurbs: &Spline<Vector3>, tolerance: f64) -> bool {
    let (min, max) = nurbs.domain();
    if (nurbs.point(max) - nurbs.point(min)).length() > tolerance {
        return false;
    }
    let polygon = nurbs
        .control_points()
        .tuple_windows()
        .map(|(a, b)| (b - a).length())
        .sum::<f64>();
    if polygon <= tolerance && nurbs.homogeneous().iter().all(|h| h.weight > 0.) {
        return true;
    }
    nurbs.arc_length(tolerance).value <= tolerance
}

/// The part of `nurbs`, whose ends meet, from `from` on past its end to `to`, or all the way
/// round from `from` where they are equal, as an open curve.
fn wrapped(nurbs: &Spline<Vector3>, from: f64, to: f64) -> Result<Spline<Vector3>, GeometryError> {
    let degree = nurbs.degree();
    let closed = KnotVector::new(nurbs.knots().knots().to_vec(), degree, true)?;
    let piece =
        Spline::from_homogeneous(closed, nurbs.homogeneous().to_vec())?.segment(from, to)?;
    let open = KnotVector::new(piece.knots().knots().to_vec(), degree, false)?;
    Spline::from_homogeneous(open, piece.homogeneous().to_vec())
}

/// `points` with `weights`, or with weight 1.
fn homogeneous(points: Vec<Point3>, weights: Option<Vec<f64>>) -> Vec<Homogeneous<Vector3>> {
    match weights {
        Some(weights) => points
            .into_iter()
            .zip(weights)
            .map(|(p, w)| Homogeneous::new(p, w))
            .collect(),
        None => points
            .into_iter()
            .map(|p| Homogeneous::new(p, 1.))
            .collect(),
    }
}

/// A B-spline's degree, which must be at least 1.
fn degree(value: i64) -> Result<usize, Problem> {
    match usize::try_from(value) {
        Ok(degree) if degree >= 1 => Ok(degree),
        _ => Err(Problem::Degree(value)),
    }
}

/// The number of knots of a B-spline of `degree` with `count` control points.
fn knot_count(degree: usize, count: usize) -> Result<usize, Problem> {
    match count > degree {
        true => Ok(count + degree + 1),
        false => Err(Problem::TooFewPoints { count, degree }),
    }
}

/// Knots from distinct values and their multiplicities, for `count` control points of `degree`.
fn expand(
    multiplicities: Vec<i64>,
    values: Vec<f64>,
    degree: usize,
    count: usize,
) -> Result<Vec<f64>, Problem> {
    let total = knot_count(degree, count)?;
    if multiplicities.len() != values.len() {
        return Err(Problem::Multiplicities {
            multiplicities: multiplicities.len(),
            knots: values.len(),
        });
    }
    let multiplicities = multiplicities
        .into_iter()
        .map(|m| {
            usize::try_from(m)
                .ok()
                .filter(|m| (1..=degree + 1).contains(m))
                .ok_or(Problem::Multiplicity {
                    multiplicity: m,
                    degree,
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let sum = multiplicities.iter().sum::<usize>();
    if sum != total {
        return Err(Problem::KnotCount { sum, count, degree });
    }
    Ok(multiplicities
        .into_iter()
        .zip(values)
        .flat_map(|(m, k)| core::iter::repeat_n(k, m))
        .collect())
}

/// The knots of a B-spline whose kind implies them: a Bézier (each piece of `degree` sharing
/// ends), quasi-uniform (clamped, unit spacing) or uniform.
fn implicit_knots(entity: &Entity, degree: usize, count: usize) -> Result<Vec<f64>, Problem> {
    let total = knot_count(degree, count)?;
    if entity.is("BEZIER_CURVE") || entity.is("BEZIER_SURFACE") {
        let pieces = (count - 1) / degree.max(1);
        let mut knots = vec![0.0; degree + 1];
        for i in 1..pieces {
            knots.extend(core::iter::repeat_n(i as f64, degree));
        }
        knots.extend(core::iter::repeat_n(pieces as f64, degree + 1));
        Ok(knots)
    } else if entity.is("QUASI_UNIFORM_CURVE") || entity.is("QUASI_UNIFORM_SURFACE") {
        let interior = total - 2 * (degree + 1);
        let mut knots = vec![0.0; degree + 1];
        knots.extend((1..=interior).map(|i| i as f64));
        knots.extend(core::iter::repeat_n((interior + 1) as f64, degree + 1));
        Ok(knots)
    } else {
        Ok((0..total).map(|i| i as f64 - degree as f64).collect())
    }
}

/// Points joined by straight segments, segment `i` over `[i, i + 1]`.
fn polyline(points: Vec<Point3>) -> Result<Spline<Vector3>, GeometryError> {
    let n = points.len();
    let mut knots = vec![0.0];
    knots.extend((0..n).map(|i| i as f64));
    knots.push(n.saturating_sub(1) as f64);
    Spline::new(KnotVector::new(knots, 1, false)?, points, None)
}

/// The unit direction across `z` towards the first control point of `profile` off the axis
/// through `origin`.
fn towards_profile(profile: &Spline<Vector3>, origin: Point3, z: Vector3) -> Option<Vector3> {
    profile
        .homogeneous()
        .iter()
        .map(|h| {
            let d = h.point() - origin;
            d - z * d.dot(z)
        })
        .find(|r| r.length() > 1e-9)
        .and_then(|r| r.try_normalize_over(1e-300))
}

/// `profile` turned a full turn about the axis through `origin` along unit `z`, as a rational
/// NURBS surface: `u` round the axis and `v` along the profile, as STEP's surface of revolution
/// has them, so its normal faces the same way. `x` is a unit direction across the axis.
fn revolve(
    profile: &Spline<Vector3>,
    origin: Point3,
    z: Vector3,
    x: Vector3,
) -> Result<SplineSurface, GeometryError> {
    let y = z.cross(x);
    let unit = Spline::arc(Point3::ZERO, [Vector3::X, Vector3::Y], 0., TAU, false)?;
    // Turning a profile point's (a, b) is linear in (cos, sin), so the arc's control points turn
    // it exactly.
    let net = unit
        .homogeneous()
        .iter()
        .flat_map(|c| {
            let c = c.point();
            profile.homogeneous().iter().map(move |h| {
                let d = h.point() - origin;
                let (a, b) = (d.dot(x), d.dot(y));
                let p = origin + z * d.dot(z) + x * (a * c.x - b * c.y) + y * (a * c.y + b * c.x);
                (p, h.weight)
            })
        })
        .zip(
            unit.homogeneous()
                .iter()
                .flat_map(|c| core::iter::repeat_n(c.weight, profile.homogeneous().len())),
        )
        .map(|((p, w), arc_weight)| Homogeneous::new(p, w * arc_weight))
        .collect();
    SplineSurface::from_homogeneous(unit.knots().clone(), profile.knots().clone(), net)
}

/// The least and greatest of `values`; infinities where there are none.
fn extent_of(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
        (lo.min(x), hi.max(x))
    })
}

/// `basis` moved `distance` along the file's normal. The offset of an offset of a NURBS or torus
/// is the offset of that base by both distances, the second along the first offset's normal.
fn offset(
    basis: FileSurface,
    distance: f64,
    face_points: &[Point3],
) -> Result<FileSurface, GeometryError> {
    let FileSurface {
        surface,
        isometry,
        recognised,
        reversed,
        apart,
        snapped,
    } = basis;
    let along = if reversed { -distance } else { distance };
    let (base, along, range) = match surface {
        Surface::Offset(inner) => {
            // Past its base's centres of curvature on one side, an offset's normal turns over.
            let range = inner.rectangle();
            let middle = UVmm(range[0].0 + (range[1].0 - range[0].0) / 2.);
            let [a, b] = inner.derivatives(middle);
            let [c, d] = inner.base().derivatives(middle);
            let sign = a.cross(b).dot(c.cross(d)).signum();
            (
                Arc::clone(inner.base()),
                inner.distance() + sign * along,
                range,
            )
        }
        surface => {
            let range = offset_range(&surface, isometry, face_points);
            (Arc::new(surface), along, range)
        }
    };
    let found = offset_surface(base, along, range, &OffsetOptions::default())?;
    Ok(FileSurface {
        isometry: isometry.compose(found.surface.isometry)?,
        surface: found.surface.as_geometry().clone(),
        recognised,
        reversed: reversed != found.parameters.reverses_orientation(),
        apart,
        snapped,
    })
}

/// The rectangle of `surface`'s parameters an offset is built over: a NURBS's domain, a whole
/// period along a parameter that has one, and along any other the parameters `face_points` project
/// to, widened to the next numbers where they are one, or from -1 to 1 where there are none.
fn offset_range(
    surface: &Surface,
    isometry: golf_spaces::Rigid<Isometry<3>>,
    face_points: &[Point3],
) -> [UVmm; 2] {
    if let Surface::Nurbs(nurbs) = surface {
        let (lo, hi) = nurbs.spline().domain();
        return [UVmm(lo), UVmm(hi)];
    }
    // A point that cannot be projected, as one on a cylinder's axis, says nothing of the range.
    let projected = face_points
        .iter()
        .filter_map(|p| {
            surface
                .project(&isometry.inverse_transform_point(*p), None)
                .ok()
        })
        .collect_vec();
    let periods = surface.periods();
    let [u, v] = std::array::from_fn(|axis| {
        if let Some(period) = periods[axis] {
            return (0., period);
        }
        match extent_of(projected.iter().map(|uv| uv.0[axis])) {
            (lo, hi) if lo < hi => (lo, hi),
            (lo, hi) if lo == hi => (lo.next_down(), hi.next_up()),
            _ => (-1., 1.),
        }
    });
    [UVmm::new(u.0, v.0), UVmm::new(u.1, v.1)]
}

/// The range of `measure` over `points`, widened by half its span (and at least a little), to
/// cover a face with room to spare.
fn extent(points: &[Point3], measure: impl Fn(&Point3) -> f64) -> (f64, f64) {
    let (low, high) = extent_of(points.iter().map(measure));
    if !(low.is_finite() && high.is_finite()) {
        return (-1., 1.);
    }
    let margin = ((high - low) / 2.).max(1e-3 * (1. + low.abs().max(high.abs())));
    (low - margin, high + margin)
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::SurfaceKind;
    use golf_spaces::Point2;

    use super::*;

    /// The problem with curve `#9` of `lines`, where it cannot be read.
    fn curve_problem(lines: &str) -> Option<Problem> {
        let file = format!(
            "ISO-10303-21;HEADER;ENDSEC;DATA;#1=CARTESIAN_POINT('',(0.,0.,0.));\
             #2=CARTESIAN_POINT('',(1.,0.,0.));{lines}ENDSEC;END-ISO-10303-21;"
        );
        let data = StepData::parse(file.as_bytes()).expect("the test file parses");
        let geometry = Geometry {
            data: &data,
            units: Units {
                length: 1.,
                angle: 1.,
            },
            tolerance: 1e-6,
            max_length: crate::read::MAX_LENGTH,
            search_limit: golf_core::geometry::SEARCH_LIMIT,
        };
        geometry.curve(Id(9)).err().map(|warning| warning.problem)
    }

    /// A rational surface whose knots along v are not clamped, with one row of control points
    /// whose weights are all equal and one whose weights differ.
    #[test]
    fn a_surface_on_knots_that_are_not_clamped_keeps_its_shape() {
        /// How far a point of the surface read may be from the same point of the one written, by
        /// rounding.
        const ROUNDING: f64 = 1e-14;
        let points = [
            (0., 0., 0.),
            (0., 1., 1.),
            (0., 2., 0.),
            (1., 0., 0.),
            (1., 1., 2.),
            (1., 2., 1.),
        ];
        let weights = [2., 2., 2., 1., 3., 1.];
        let cartesian = points
            .iter()
            .enumerate()
            .map(|(k, (x, y, z))| format!("#{}=CARTESIAN_POINT('',({x:?},{y:?},{z:?}));", k + 1))
            .collect::<String>();
        let file = format!(
            "ISO-10303-21;HEADER;ENDSEC;DATA;{cartesian}#9=(BOUNDED_SURFACE() \
             B_SPLINE_SURFACE(1,2,((#1,#2,#3),(#4,#5,#6)),.UNSPECIFIED.,.F.,.F.,.F.) \
             B_SPLINE_SURFACE_WITH_KNOTS((2,2),(1,1,1,1,1,1),(0.,1.),(0.,1.,2.,3.,4.,5.),\
             .UNSPECIFIED.) GEOMETRIC_REPRESENTATION_ITEM() \
             RATIONAL_B_SPLINE_SURFACE(((2.,2.,2.),(1.,3.,1.))) REPRESENTATION_ITEM('') \
             SURFACE());ENDSEC;END-ISO-10303-21;"
        );
        let data = StepData::parse(file.as_bytes()).expect("the test file parses");
        let geometry = Geometry {
            data: &data,
            units: Units {
                length: 1.,
                angle: 1.,
            },
            tolerance: 1e-6,
            max_length: crate::read::MAX_LENGTH,
            search_limit: golf_core::geometry::SEARCH_LIMIT,
        };
        let entity = geometry.entity(Id(9)).expect("the surface is in the file");
        let read = geometry.b_spline_surface(entity).expect("a valid surface");
        let written = SplineSurface::new(
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("clamped"),
            KnotVector::unclamped(vec![0., 1., 2., 3., 4., 5.], 2).expect("in order"),
            points.map(|(x, y, z)| Point3::new(x, y, z)).to_vec(),
            Some(weights.to_vec()),
        )
        .expect("a 2 by 3 net");
        assert_eq!(read.v_knots().knots(), [2., 2., 2., 3., 3., 3.]);
        let apart = (0..=10)
            .flat_map(|i| (0..=10).map(move |j| (i, j)))
            .map(|(i, j)| {
                let uv = golf_spaces::Point2::new(i as f64 / 10., 2. + j as f64 / 10.);
                (read.point(uv) - written.point(uv)).length()
            })
            .fold(0., f64::max);
        assert!(apart <= ROUNDING, "{apart}");
    }

    #[test]
    fn a_clamped_spline_meets_its_vertices_in_either_sense() {
        const PRECISION: f64 = 1e-7;
        let spline = Spline::new(
            KnotVector::bezier(3).expect("cubic"),
            vec![Point3::ZERO, Point3::Y, Point3::X + Point3::Y, Point3::X],
            Some(vec![2., 1., 1., 3.]),
        )
        .expect("four weighted poles");
        let gap = 0.000204 * Vector3::Z;
        let a = Point3::ZERO + gap;
        let b = Point3::X - gap;
        let curve = FileCurve::Nurbs(spline);
        for (start, end, forward) in [(a, b, true), (b, a, false)] {
            let (piece, at, _) = trimmed(&curve, &start, &end, false, forward, PRECISION)
                .expect("valid sense")
                .expect("nonempty");
            for (t, point) in [(0., start), (piece.span(), end)] {
                assert!(
                    (at * piece.point(golf_core::geometry::Umm(t)) - point).length() <= PRECISION
                );
            }
        }
    }

    #[test]
    fn a_repair_neither_crosses_a_large_gap_nor_distorts_a_short_end_segment() {
        let spline =
            Spline::bezier(vec![Point3::ZERO, 0.001 * Point3::Y, Point3::X]).expect("three poles");
        let fixed = fit_endpoints(
            spline.clone(),
            Some(0.000204 * Vector3::Z),
            Some(Point3::X + 0.002 * Vector3::Z),
        )
        .expect("valid spline");
        assert_eq!(fixed.homogeneous(), spline.homogeneous());
        let precise = fit_endpoints(
            spline.clone(),
            None,
            Some(Point3::X + crate::read::PRECISE_TOLERANCE * Vector3::Z),
        )
        .expect("valid spline");
        assert_eq!(precise.homogeneous(), spline.homogeneous());
    }

    #[test]
    fn trimming_a_nurbs_uses_the_projected_ends_for_near_and_far_vertices() {
        const PRECISION: f64 = 1e-12;
        let nurbs = Spline::bezier(vec![Point3::ZERO, Point3::Y, Point3::X])
            .expect("three poles for a quadratic");
        let [start, end] = [0.25, 0.75].map(|t| nurbs.point(t));
        let curve = FileCurve::Nurbs(nurbs);
        for height in [PRECISION, 0.000204, 10.] {
            let offset = height * Vector3::Z;
            let (piece, at, _) = trimmed(
                &curve,
                &(start + offset),
                &(end + offset),
                false,
                true,
                PRECISION,
            )
            .expect("the parameters are in order")
            .expect("the endpoints are apart");
            for (t, point) in [(0., start), (piece.span(), end)] {
                assert!(
                    (at * piece.point(golf_core::geometry::Umm(t)) - point).length() <= PRECISION
                );
            }
        }
    }

    #[test]
    fn a_nurbs_on_knots_that_do_not_start_at_zero_is_trimmed_at_its_vertices() {
        /// How near the trimmed edge's ends come to its vertices: the reader's tolerance.
        const TOLERANCE: f64 = 1e-12;
        let quadratic = |points: [Point3; 4]| {
            let knots = KnotVector::new(vec![0.3, 0.3, 0.3, 0.6, 0.9, 0.9, 0.9], 2, false)
                .expect("clamped knots from 0.3 to 0.9");
            Spline::new(knots, points.to_vec(), None).expect("four points for two spans")
        };
        let open = quadratic([Point3::ZERO, Point3::Y, Point3::new(1., 1., 0.), Point3::X]);
        // Its ends meet, so an edge from a later point to an earlier one runs on past its end.
        let looped = quadratic([
            Point3::ZERO,
            Point3::new(2., 0., 0.),
            Point3::new(1., 2., 0.),
            Point3::ZERO,
        ]);
        let edges = [
            (&open, 0.3, 0.9, true),
            (&open, 0.3, 0.7, true),
            (&open, 0.9, 0.7, false),
            (&looped, 0.8, 0.4, true),
        ];
        for (spline, from, to, same_sense) in edges {
            let [start, end] = [from, to].map(|t| spline.point(t));
            let (piece, at, _) = trimmed(
                &FileCurve::Nurbs(spline.clone()),
                &start,
                &end,
                false,
                same_sense,
                TOLERANCE,
            )
            .expect("the parameters are in order")
            .expect("the endpoints are apart");
            let ends = [0., piece.span()].map(|u| at * piece.point(golf_core::geometry::Umm(u)));
            assert!(
                (ends[0] - start).length() <= TOLERANCE && (ends[1] - end).length() <= TOLERANCE,
                "{from} to {to}: {ends:?} for {start:?} to {end:?}"
            );
        }
    }

    #[test]
    fn a_curve_is_shorter_than_the_tolerance_as_its_integrated_length_says() {
        const TOLERANCE: f64 = 1e-3;
        // Quadratics from the origin to `(end, 0, 0)` through `(end / 2, rise, 0)`, with the middle
        // weight `weight`: a long chord, a short polygon, and a short chord with a long polygon.
        let curve = |end: f64, rise: f64, weight: f64| {
            Spline::from_homogeneous(
                KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("clamped"),
                vec![
                    Homogeneous::new(Point3::ZERO, 1.),
                    Homogeneous::new(Point3::new(end / 2., rise, 0.), weight),
                    Homogeneous::new(Point3::new(end, 0., 0.), 1.),
                ],
            )
            .expect("three points for a quadratic")
        };
        for (end, rise, weight) in [
            (2e-3, 0., 1.),
            (4e-4, 1e-4, 1.),
            (4e-4, 1e-4, 3.),
            (1e-4, 3e-3, 1.),
            (1e-4, 4e-4, 0.5),
            (1e-4, 4e-4, 2.),
        ] {
            let c = curve(end, rise, weight);
            assert_eq!(
                shorter_than(&c, TOLERANCE),
                c.arc_length(TOLERANCE).value <= TOLERANCE,
                "{end} {rise} {weight}"
            );
        }
    }

    #[test]
    fn a_b_spline_with_no_control_points_is_refused() {
        assert_eq!(
            curve_problem(
                "#9=B_SPLINE_CURVE_WITH_KNOTS('',1,(),.UNSPECIFIED.,.F.,.F.,(1,1,1,1),\
                 (0.,1.,2.,3.),.UNSPECIFIED.);"
            ),
            Some(Problem::TooFewPoints {
                count: 0,
                degree: 1
            })
        );
    }

    #[test]
    fn knot_multiplicities_are_checked_before_they_are_expanded() {
        let with_knots = |multiplicities: &str| {
            curve_problem(&format!(
                "#9=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#2),.UNSPECIFIED.,.F.,.F.,\
                 ({multiplicities}),(0.,1.),.UNSPECIFIED.);"
            ))
        };
        assert_eq!(with_knots("2,2"), None);
        assert_eq!(
            with_knots("1000000000000,2"),
            Some(Problem::Multiplicity {
                multiplicity: 1_000_000_000_000,
                degree: 1
            })
        );
        assert_eq!(
            with_knots("2,1"),
            Some(Problem::KnotCount {
                sum: 3,
                count: 2,
                degree: 1
            })
        );
        assert_eq!(
            with_knots("2"),
            Some(Problem::Multiplicities {
                multiplicities: 1,
                knots: 2
            })
        );
    }

    /// How far a point moved along a basis's normal may be from the offset read, by rounding and
    /// by the solver stop of a projection, for surfaces about ten millimetres across.
    const OFFSET_ROUNDING: f64 = 1e-9;

    /// Surface `#9` of `lines`, in millimetres, with axes `#3` along z and `#5` against it at the
    /// origin, sized by `face_points`.
    fn read_surface(lines: &str, face_points: &[Point3]) -> FileSurface {
        let file = format!(
            "ISO-10303-21;HEADER;ENDSEC;DATA;#1=CARTESIAN_POINT('',(0.,0.,0.));\
             #2=DIRECTION('',(0.,0.,1.));#3=AXIS2_PLACEMENT_3D('',#1,#2,$);\
             #4=DIRECTION('',(0.,0.,-1.));#5=AXIS2_PLACEMENT_3D('',#1,#4,$);\
             {lines}ENDSEC;END-ISO-10303-21;"
        );
        let data = StepData::parse(file.as_bytes()).expect("the test file parses");
        let geometry = Geometry {
            data: &data,
            units: Units {
                length: 1.,
                angle: 1.,
            },
            tolerance: 1e-6,
            max_length: crate::read::MAX_LENGTH,
            search_limit: golf_core::geometry::SEARCH_LIMIT,
        };
        geometry
            .surface(Id(9), face_points)
            .expect("the surface reads")
    }

    /// How far `point` is from the nearest point of `surface`.
    fn distance_to(surface: &FileSurface, point: Point3) -> f64 {
        let local = surface.isometry.inverse_transform_point(point);
        let uv = surface
            .surface
            .project(&local, None)
            .expect("the point projects");
        (surface.surface.point(uv) - local).length()
    }

    #[test]
    fn an_offset_of_an_analytic_surface_is_one_of_its_kind_through_its_points_moved_along_its_normal()
     {
        let half = core::f64::consts::FRAC_1_SQRT_2;
        // Each basis's point (1, 1, 0), (0, 3, 1), (1, 0, 0), (3, 0, 0) or (6, 0, 0) moved along
        // the basis's normal by the distance, and whether the surface read faces the other way
        // from the offset's.
        let cases = [
            (
                "#8=PLANE('',#3);#9=OFFSET_SURFACE('',#8,2.,.F.);",
                SurfaceKind::Plane,
                Point3::new(1., 1., 2.),
                false,
            ),
            (
                "#8=PLANE('',#5);#9=OFFSET_SURFACE('',#8,-2.,.F.);",
                SurfaceKind::Plane,
                Point3::new(1., 1., 2.),
                false,
            ),
            (
                "#8=PLANE('',#3);#7=OFFSET_SURFACE('',#8,2.,.F.);\
                 #9=OFFSET_SURFACE('',#7,3.,.F.);",
                SurfaceKind::Plane,
                Point3::new(1., 1., 5.),
                false,
            ),
            (
                "#8=CYLINDRICAL_SURFACE('',#3,3.);#9=OFFSET_SURFACE('',#8,2.,.F.);",
                SurfaceKind::Cylinder,
                Point3::new(0., 5., 1.),
                false,
            ),
            (
                "#8=CYLINDRICAL_SURFACE('',#3,3.);#9=OFFSET_SURFACE('',#8,-5.,.F.);",
                SurfaceKind::Cylinder,
                Point3::new(0., -2., 1.),
                false,
            ),
            (
                "#8=CONICAL_SURFACE('',#3,1.,0.7853981633974483);\
                 #9=OFFSET_SURFACE('',#8,1.,.F.);",
                SurfaceKind::Cone,
                Point3::new(1. + half, 0., -half),
                false,
            ),
            (
                "#8=SPHERICAL_SURFACE('',#3,3.);#9=OFFSET_SURFACE('',#8,2.,.F.);",
                SurfaceKind::Sphere,
                Point3::new(5., 0., 0.),
                false,
            ),
            (
                "#8=SPHERICAL_SURFACE('',#3,3.);#9=OFFSET_SURFACE('',#8,-5.,.F.);",
                SurfaceKind::Sphere,
                Point3::new(-2., 0., 0.),
                true,
            ),
            (
                "#8=TOROIDAL_SURFACE('',#3,5.,1.);#9=OFFSET_SURFACE('',#8,0.5,.F.);",
                SurfaceKind::Torus,
                Point3::new(6.5, 0., 0.),
                false,
            ),
        ];
        for (lines, kind, moved, reversed) in cases {
            let read = read_surface(lines, &[Point3::new(1., 1., 2.)]);
            assert_eq!(read.surface.kind(), kind, "{lines}");
            assert_eq!(read.reversed, reversed, "{lines}");
            let apart = distance_to(&read, moved);
            assert!(apart <= OFFSET_ROUNDING, "{lines}: {apart} from {moved:?}");
        }
    }

    #[test]
    fn an_offset_of_a_nurbs_or_an_extrusion_is_through_its_points_moved_along_its_normal() {
        const DISTANCE: f64 = 0.5;
        // A bicubic Bezier patch over (0, 0) to (10, 10), raised inside.
        let heights = [
            [0., 0., 0., 0.],
            [0., 2., 1., 0.],
            [0., 1., 3., 0.],
            [0., 0., 0., 0.],
        ];
        let net = (0..4)
            .flat_map(|i| (0..4).map(move |j| (i, j)))
            .map(|(i, j)| Point3::new(10. * i as f64 / 3., 10. * j as f64 / 3., heights[i][j]))
            .collect_vec();
        let points = net
            .iter()
            .enumerate()
            .map(|(k, p)| {
                format!(
                    "#{}=CARTESIAN_POINT('',({:?},{:?},{:?}));",
                    10 + k,
                    p.x,
                    p.y,
                    p.z
                )
            })
            .collect::<String>();
        let rows = (0..4)
            .map(|i| {
                format!(
                    "({})",
                    (0..4).map(|j| format!("#{}", 10 + 4 * i + j)).join(",")
                )
            })
            .join(",");
        let patch = read_surface(
            &format!(
                "{points}#8=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({rows}),.UNSPECIFIED.,.F.,.F.,.F.,\
                 (4,4),(4,4),(0.,1.),(0.,1.),.UNSPECIFIED.);\
                 #9=OFFSET_SURFACE('',#8,{DISTANCE:?},.F.);"
            ),
            &[],
        );
        assert_eq!(patch.surface.kind(), SurfaceKind::Offset);
        let cubic = || KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false);
        let base = SplineSurface::new(
            cubic().expect("cubic knots"),
            cubic().expect("cubic knots"),
            net,
            None,
        )
        .expect("the patch is a NURBS");
        // A section in the plane z = 0 from (0, 0) to (9, 0), swept up z over heights 0 to 5.
        let swept = read_surface(
            &format!(
                "#20=CARTESIAN_POINT('',(0.,0.,0.));#21=CARTESIAN_POINT('',(3.,2.,0.));\
                 #22=CARTESIAN_POINT('',(6.,-2.,0.));#23=CARTESIAN_POINT('',(9.,0.,0.));\
                 #24=B_SPLINE_CURVE_WITH_KNOTS('',3,(#20,#21,#22,#23),.UNSPECIFIED.,.F.,.F.,\
                 (4,4),(0.,1.),.UNSPECIFIED.);#25=VECTOR('',#2,1.);\
                 #8=SURFACE_OF_LINEAR_EXTRUSION('',#24,#25);\
                 #9=OFFSET_SURFACE('',#8,{DISTANCE:?},.F.);"
            ),
            &[Point3::new(0., 0., 0.), Point3::new(9., 0., 5.)],
        );
        assert_eq!(swept.surface.kind(), SurfaceKind::Offset);
        let section = [(0., 0.), (3., 2.), (6., -2.), (9., 0.)];
        let profile = Spline::new(
            cubic().expect("cubic knots"),
            section.map(|(x, y)| Point3::new(x, y, 0.)).to_vec(),
            None,
        )
        .expect("the section is a NURBS");
        for (u, v) in [(0.25, 0.5), (0.5, 0.5), (0.7, 0.3)] {
            let [[p, along_v], [along_u, _]] = base.derivatives::<2>(Point2::new(u, v));
            let moved = p + along_u.cross(along_v).normalize() * DISTANCE;
            let apart = distance_to(&patch, moved);
            assert!(apart <= OFFSET_ROUNDING, "{apart} from {moved:?}");
            // The extrusion's normal is the section's tangent across z.
            let [p, tangent] = profile.derivatives::<2>(u);
            let moved =
                p + Vector3::Z * (5. * v) + tangent.cross(Vector3::Z).normalize() * DISTANCE;
            let apart = distance_to(&swept, moved);
            assert!(apart <= OFFSET_ROUNDING, "{apart} from {moved:?}");
        }
    }
}
