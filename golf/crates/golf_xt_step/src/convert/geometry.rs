/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! XT curves and surfaces as STEP entities. Each XT kind is one arm of [`Converter::curve_at`]
//! or [`Converter::surface_at`]: a kind STEP holds exactly is written there, and any other kind
//! returns the [`Omission`] that leaves out the faces that need it.

use std::f64::consts::FRAC_PI_2;

use golf_core::nurbs::KnotVector;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_step::Id;
use golf_step::Value;
use golf_xt::model::BCurve;
use golf_xt::model::Cone;
use golf_xt::model::CurveId;
use golf_xt::model::CurveKind;
use golf_xt::model::Line;
use golf_xt::model::SpunSurface;
use golf_xt::model::SurfaceId;
use golf_xt::model::SurfaceKind;
use golf_xt::model::Torus;
use golf_xt::model::Vec3;
use golf_xt::model::nurbs::Knots;
use golf_xt::model::nurbs::NurbsCurve;
use golf_xt::model::nurbs::NurbsSurface;

use super::Converter;
use super::dot;
use super::norm;
use crate::report::FitSource;
use crate::report::Omission;
use crate::writer::MM_PER_M;
use crate::writer::enumeration;
use crate::writer::logical;
use crate::writer::r;
use crate::writer::real;
use crate::writer::reals;
use crate::writer::rec;
use crate::writer::s;

/// How deeply curves and surfaces may refer to others, as trimmed curves and offset surfaces
/// do; deeper is taken as a cycle.
const MAX_DEPTH: usize = 12;

/// A written surface.
#[derive(Clone, Copy, Debug)]
pub(super) struct StepSurface {
    pub(super) id: Id,
    /// Whether the STEP surface's natural normal is opposite the XT surface's, so a face's
    /// `same_sense` is inverted.
    pub(super) reversed: bool,
}

impl Converter<'_, '_, '_> {
    /// The STEP curve of an XT curve: its basis curve for a trimmed curve, whose edges' vertices
    /// bound it.
    pub(super) fn curve(&mut self, id: CurveId) -> Result<Id, Omission> {
        self.curve_at(id, 0)
    }

    fn curve_at(&mut self, id: CurveId, depth: usize) -> Result<Id, Omission> {
        if let Some(&done) = self.curves.get(&id.0) {
            return Ok(done);
        }
        if depth > MAX_DEPTH {
            return Err(Omission::BadGeometry);
        }
        let model = self.model;
        let curve = model.curve(id).ok_or(Omission::BadGeometry)?;
        let step = match &curve.kind {
            CurveKind::Line(l) => {
                let origin = finite(l.origin)?;
                let direction = unit(l.direction)?;
                let p = self.writer.point(origin);
                let d = self.writer.direction(direction);
                let v = self.writer.add("VECTOR", vec![s(""), r(d), real(1.0)]);
                self.writer.add("LINE", vec![s(""), r(p), r(v)])
            }
            CurveKind::Circle(c) => {
                let radius = length(c.radius)?;
                let axes = self.axes(c.centre, c.normal, c.x_axis)?;
                self.writer.add("CIRCLE", vec![s(""), r(axes), radius])
            }
            CurveKind::Ellipse(e) => {
                let major = length(e.major_radius)?;
                let minor = length(e.minor_radius)?;
                let axes = self.axes(e.centre, e.normal, e.x_axis)?;
                self.writer
                    .add("ELLIPSE", vec![s(""), r(axes), major, minor])
            }
            CurveKind::BCurve(b) => self.b_spline_curve(&b.nurbs, b.self_int)?,
            CurveKind::Trimmed(t) => {
                let basis = t.basis.ok_or(Omission::BadGeometry)?;
                self.curve_at(basis, depth + 1)?
            }
            CurveKind::Intersection(_) => return Err(Omission::IntersectionCurve),
            CurveKind::Sp(_) => return Err(Omission::SpCurve),
            CurveKind::Pe(_) => return Err(Omission::ForeignGeometry),
            CurveKind::Unknown { .. } => return Err(Omission::UnknownGeometry),
        };
        self.curves.insert(id.0, step);
        *self
            .tally
            .geometry
            .entry(curve.kind.type_name().to_owned())
            .or_default() += 1;
        Ok(step)
    }

    /// What an edge on this curve is fitted to, or `None` when STEP holds the curve exactly:
    /// an INTERSECTION or SP_CURVE, or a trimmed curve over one.
    pub(super) fn fit_source(&self, id: CurveId) -> Option<FitSource> {
        let mut at = id;
        for _ in 0..=MAX_DEPTH {
            match &self.model.curve(at)?.kind {
                CurveKind::Trimmed(t) => at = t.basis?,
                CurveKind::Intersection(_) => return Some(FitSource::Intersection),
                CurveKind::Sp(_) => return Some(FitSource::SpCurve),
                _ => return None,
            }
        }
        None
    }

    /// The STEP surface of an XT surface.
    pub(super) fn surface(&mut self, id: SurfaceId) -> Result<StepSurface, Omission> {
        self.surface_at(id, 0)
    }

    fn surface_at(&mut self, id: SurfaceId, depth: usize) -> Result<StepSurface, Omission> {
        if let Some(&done) = self.surfaces.get(&id.0) {
            return Ok(done);
        }
        if depth > MAX_DEPTH {
            return Err(Omission::BadGeometry);
        }
        let model = self.model;
        let surface = model.surface(id).ok_or(Omission::BadGeometry)?;
        let same = |id| StepSurface {
            id,
            reversed: false,
        };
        let step = match &surface.kind {
            SurfaceKind::Plane(p) => {
                let axes = self.axes(p.origin, p.normal, p.x_axis)?;
                same(self.writer.add("PLANE", vec![s(""), r(axes)]))
            }
            SurfaceKind::Cylinder(c) => {
                let radius = length(c.radius)?;
                let axes = self.axes(c.origin, c.axis, c.x_axis)?;
                same(
                    self.writer
                        .add("CYLINDRICAL_SURFACE", vec![s(""), r(axes), radius]),
                )
            }
            SurfaceKind::Cone(c) => same(self.cone(c)?),
            SurfaceKind::Sphere(sphere) => {
                let radius = length(sphere.radius)?;
                let axes = self.axes(sphere.centre, sphere.axis, sphere.x_axis)?;
                same(
                    self.writer
                        .add("SPHERICAL_SURFACE", vec![s(""), r(axes), radius]),
                )
            }
            SurfaceKind::Torus(t) => same(self.torus(t)?),
            SurfaceKind::BSurface(b) => same(self.b_spline_surface(&b.nurbs)?),
            SurfaceKind::Swept(swept) => {
                // XT's `C(u) + v D` is ISO 42's extrusion with the same parameters and normal.
                let section = swept.section.ok_or(Omission::BadGeometry)?;
                let curve = self.curve_at(section, depth + 1)?;
                let d = self.writer.direction(unit(swept.sweep)?);
                let v = self.writer.add("VECTOR", vec![s(""), r(d), real(1.0)]);
                same(
                    self.writer
                        .add("SURFACE_OF_LINEAR_EXTRUSION", vec![s(""), r(curve), r(v)]),
                )
            }
            SurfaceKind::Spun(spun) => self.spun(spun, depth + 1)?,
            SurfaceKind::Offset(o) => {
                // XT offsets along the basis normal times the basis sense; ISO 42 along the STEP
                // basis surface's natural normal. Both offset surfaces have the normal of their
                // basis surface.
                let base_id = o.surface.ok_or(Omission::BadGeometry)?;
                let base_sense = model.surface(base_id).ok_or(Omission::BadGeometry)?.sense;
                let base = self.surface_at(base_id, depth + 1)?;
                let flip = if base.reversed { -1.0 } else { 1.0 };
                let distance = o.offset * MM_PER_M * base_sense.sign() * flip;
                if !distance.is_finite() {
                    return Err(Omission::BadGeometry);
                }
                StepSurface {
                    id: self.writer.add(
                        "OFFSET_SURFACE",
                        vec![s(""), r(base.id), real(distance), logical(false)],
                    ),
                    reversed: base.reversed,
                }
            }
            SurfaceKind::BlendedEdge(_) | SurfaceKind::BlendBound(_) => {
                return Err(Omission::BlendSurface);
            }
            SurfaceKind::Pe(_) => return Err(Omission::ForeignGeometry),
            SurfaceKind::Unknown { .. } => return Err(Omission::UnknownGeometry),
        };
        self.surfaces.insert(id.0, step);
        *self
            .tally
            .geometry
            .entry(surface.kind.type_name().to_owned())
            .or_default() += 1;
        Ok(step)
    }

    fn axes(&mut self, origin: Vec3, axis: Vec3, reference: Vec3) -> Result<Id, Omission> {
        let origin = finite(origin)?;
        let axis = unit(axis)?;
        let reference = unit(reference)?;
        Ok(self.writer.axes(origin, axis, reference))
    }

    /// XT's cone `P + v A + (X cos u + Y sin u)(r + v tan a)` is ISO 42's with the same axes
    /// when `tan a > 0`. Otherwise the axis is reversed, which keeps the radius at `P` and the
    /// normal away from the axis. A negative radius moves the origin to the apex.
    fn cone(&mut self, c: &Cone) -> Result<Id, Omission> {
        let (sin, cos) = (c.sin_half_angle.abs(), c.cos_half_angle.abs());
        let narrowing = c.sin_half_angle * c.cos_half_angle < 0.0;
        let axis = unit(c.axis)?;
        let axis = if narrowing { axis.map(|x| -x) } else { axis };
        if !(sin.is_finite() && cos.is_finite() && cos > 0.0 && c.radius.is_finite()) {
            return Err(Omission::BadGeometry);
        }
        if sin == 0.0 {
            let radius = length(c.radius)?;
            let axes = self.axes(c.origin, axis, c.x_axis)?;
            return Ok(self
                .writer
                .add("CYLINDRICAL_SURFACE", vec![s(""), r(axes), radius]));
        }
        let (origin, radius) = if c.radius < 0.0 {
            let apex = -c.radius * cos / sin;
            ([0, 1, 2].map(|i| c.origin[i] + axis[i] * apex), 0.0)
        } else {
            (c.origin, c.radius)
        };
        let half_angle = libm::atan2(sin, cos);
        let axes = self.axes(origin, axis, c.x_axis)?;
        Ok(self.writer.add(
            "CONICAL_SURFACE",
            vec![s(""), r(axes), real(radius * MM_PER_M), real(half_angle)],
        ))
    }

    fn torus(&mut self, t: &Torus) -> Result<Id, Omission> {
        let (a, b) = (t.major_radius, t.minor_radius);
        if !(a.is_finite() && b.is_finite() && b > 0.0) {
            return Err(Omission::BadGeometry);
        }
        if a < 0.0 {
            if -a >= b {
                return Err(Omission::BadGeometry);
            }
            return self.lemon_torus(t);
        }
        let axes = self.axes(t.centre, t.axis, t.x_axis)?;
        let (major, minor) = (real(a.abs() * MM_PER_M), real(b * MM_PER_M));
        Ok(if a >= b {
            self.writer
                .add("TOROIDAL_SURFACE", vec![s(""), r(axes), major, minor])
        } else if a > 0.0 {
            self.writer.add(
                "DEGENERATE_TOROIDAL_SURFACE",
                vec![s(""), r(axes), major, minor, logical(true)],
            )
        } else {
            self.writer
                .add("SPHERICAL_SURFACE", vec![s(""), r(axes), minor])
        })
    }

    fn lemon_torus(&mut self, torus: &Torus) -> Result<Id, Omission> {
        let (a, b) = (torus.major_radius, torus.minor_radius);
        let h = libm::acos(-a / b);
        let radius = a + b;
        let pole_height = b * libm::sin(h);
        let tangent_height = b * libm::tan(h / 2.0);
        let weight = libm::cos(h / 2.0);
        let axis = unit(torus.axis)?;
        let x = dot(torus.x_axis, axis);
        let radial = unit(std::array::from_fn(|i| torus.x_axis[i] - x * axis[i]))?;
        // The profile goes from the lower pole to the upper pole, preserving the XT normal.
        let values: Vec<_> = [
            (0.0, -pole_height, 1.0),
            (radius, -tangent_height, weight),
            (radius, 0.0, 1.0),
            (radius, tangent_height, weight),
            (0.0, pole_height, 1.0),
        ]
        .into_iter()
        .flat_map(|(r, z, w)| {
            let [x, y, z] =
                std::array::from_fn(|i| (torus.centre[i] + r * radial[i] + z * axis[i]) * w);
            [x, y, z, w]
        })
        .collect();
        let knots = Knots::new(2, vec![0.0, 0.5, 1.0], vec![3, 2, 3], 5, false)
            .map_err(|_| Omission::BadGeometry)?;
        let profile =
            NurbsCurve::new(knots, &values, 4, true).map_err(|_| Omission::BadGeometry)?;
        let curve = self.b_spline_curve(&profile, None)?;
        self.revolution(curve, torus.centre, axis)
    }

    fn revolution(&mut self, curve: Id, origin: Vec3, axis: Vec3) -> Result<Id, Omission> {
        let origin = self.writer.point(finite(origin)?);
        let axis = self.writer.direction(unit(axis)?);
        let placement = self
            .writer
            .add("AXIS1_PLACEMENT", vec![s(""), r(origin), r(axis)]);
        Ok(self
            .writer
            .add("SURFACE_OF_REVOLUTION", vec![s(""), r(curve), r(placement)]))
    }

    fn spun(&mut self, spun: &SpunSurface, depth: usize) -> Result<StepSurface, Omission> {
        let profile = spun.profile.ok_or(Omission::BadGeometry)?;
        let model = self.model;
        let kind = &model.curve(profile).ok_or(Omission::BadGeometry)?.kind;
        let can_limit = matches!(
            kind,
            CurveKind::Line(_)
                | CurveKind::Circle(_)
                | CurveKind::Ellipse(_)
                | CurveKind::BCurve(_)
        );
        let limited = if !can_limit || (spun.start_param.is_none() && spun.end_param.is_none()) {
            None
        } else {
            let domain = model
                .curve_domain(profile)
                .map_err(|_| Omission::BadGeometry)?;
            let [min, max] = domain.range;
            let range = [
                spun.start_param.unwrap_or(min),
                spun.end_param.unwrap_or(max),
            ];
            let range = match kind {
                CurveKind::BCurve(_) if domain.period.is_none() => range.map(|t| t.clamp(min, max)),
                _ => range,
            };
            let [lo, hi] = range;
            let whole_period = domain.period.is_some_and(|period| {
                lo.is_finite()
                    && hi.is_finite()
                    && (hi - lo >= period || rounding::is_whole_period(lo, hi, period))
            });
            if range == domain.range || whole_period {
                None
            } else {
                match kind {
                    CurveKind::Circle(c) => Some(conic_profile(
                        c.centre,
                        c.x_axis.map(|x| x * c.radius),
                        c.y_axis().map(|y| y * c.radius),
                        range,
                    )?),
                    CurveKind::Ellipse(e) => Some(conic_profile(
                        e.centre,
                        e.x_axis.map(|x| x * e.major_radius),
                        e.y_axis().map(|y| y * e.minor_radius),
                        range,
                    )?),
                    CurveKind::BCurve(b) => Some(spline_profile(b, range)?),
                    CurveKind::Line(line) if lo.is_infinite() || hi.is_infinite() => {
                        let (apex, ray) = match spun.start_param {
                            Some(start) => (start, 1.0),
                            None => (hi, -1.0),
                        };
                        return self.spun_ray(spun, line, apex, ray);
                    }
                    CurveKind::Line(_) => {
                        let knots =
                            Knots::new(1, vec![lo * MM_PER_M, hi * MM_PER_M], vec![2, 2], 2, false)
                                .map_err(|_| Omission::BadGeometry)?;
                        let point = |t| {
                            model
                                .curve_eval(profile, t)
                                .map(|c| c.point)
                                .map_err(|_| Omission::BadGeometry)
                        };
                        let points = [point(lo)?, point(hi)?].concat();
                        Some(
                            NurbsCurve::new(knots, &points, 3, false)
                                .map_err(|_| Omission::BadGeometry)?,
                        )
                    }
                    _ => None,
                }
            }
        };
        let curve = match limited {
            Some(curve) => {
                // Golf reads the bounds from the spline knots. It looks through TRIMMED_CURVE.
                let id = self.b_spline_curve(&curve, None)?;
                *self
                    .tally
                    .geometry
                    .entry(kind.type_name().to_owned())
                    .or_default() += 1;
                id
            }
            None => self.curve_at(profile, depth)?,
        };
        // STEP puts the spin parameter first and the profile parameter second, opposite to XT.
        Ok(StepSurface {
            id: self.revolution(curve, spun.base, spun.axis)?,
            reversed: true,
        })
    }

    fn spun_ray(
        &mut self,
        spun: &SpunSurface,
        line: &Line,
        apex: f64,
        ray: f64,
    ) -> Result<StepSurface, Omission> {
        let origin = std::array::from_fn(|i| line.origin[i] + apex * line.direction[i]);
        let axis = unit(spun.axis)?;
        let direction = unit(line.direction)?;
        let axial = dot(axis, direction);
        let radial = std::array::from_fn(|i| direction[i] - axial * axis[i]);
        let x_axis = unit(radial)?.map(|x| x * ray);
        if axial.abs() <= rounding::of(1.0) {
            let axes = self.axes(origin, axis.map(|x| -x * ray), x_axis)?;
            return Ok(StepSurface {
                id: self.writer.add("PLANE", vec![s(""), r(axes)]),
                reversed: true,
            });
        }
        // A cone points away from its axis. XT's normal points inward when u rises along the axis.
        let cone = Cone {
            origin,
            axis: axis.map(|x| x * ray * axial.signum()),
            x_axis,
            radius: 0.0,
            sin_half_angle: norm(radial),
            cos_half_angle: axial.abs(),
        };
        Ok(StepSurface {
            id: self.cone(&cone)?,
            reversed: axial > 0.0,
        })
    }

    /// A B-spline curve with XT's knots as stored, distinct values with multiplicities, and its
    /// control points divided by their weights. A periodic curve keeps its knots unclamped.
    pub(super) fn b_spline_curve(
        &mut self,
        nurbs: &NurbsCurve,
        self_int: Option<i64>,
    ) -> Result<Id, Omission> {
        if nurbs.dim != 3 {
            return Err(Omission::BadGeometry);
        }
        let poles = nurbs
            .poles()
            .into_iter()
            .map(finite)
            .collect::<Result<Vec<_>, _>>()?;
        let weights = nurbs.weights();
        if weights.iter().any(|w| !w.is_finite()) {
            return Err(Omission::BadGeometry);
        }
        let degree = integer(nurbs.knots.degree)?;
        let (multiplicities, knots) = knot_values(&nurbs.knots)?;
        let points = Value::List(poles.into_iter().map(|p| r(self.writer.point(p))).collect());
        let form = enumeration(curve_form(nurbs.curve_form));
        let closed = logical(nurbs.closed || nurbs.knots.periodic);
        let self_intersect = logical(self_int == Some(3));
        let unspecified = enumeration("UNSPECIFIED");
        Ok(if nurbs.rational {
            self.writer.add_complex(vec![
                rec("BOUNDED_CURVE", vec![]),
                rec(
                    "B_SPLINE_CURVE",
                    vec![degree, points, form, closed, self_intersect],
                ),
                rec(
                    "B_SPLINE_CURVE_WITH_KNOTS",
                    vec![multiplicities, knots, unspecified],
                ),
                rec("CURVE", vec![]),
                rec("GEOMETRIC_REPRESENTATION_ITEM", vec![]),
                rec("RATIONAL_B_SPLINE_CURVE", vec![reals(weights)]),
                rec("REPRESENTATION_ITEM", vec![s("")]),
            ])
        } else {
            self.writer.add(
                "B_SPLINE_CURVE_WITH_KNOTS",
                vec![
                    s(""),
                    degree,
                    points,
                    form,
                    closed,
                    self_intersect,
                    multiplicities,
                    knots,
                    unspecified,
                ],
            )
        })
    }

    /// A B-spline surface with rows of control points by `u` index, each row along `v`: XT's
    /// vertex `(i, j)` is at `i * n_v + j`, so its order is STEP's.
    pub(super) fn b_spline_surface(&mut self, nurbs: &NurbsSurface) -> Result<Id, Omission> {
        let (n_u, n_v) = (nurbs.n_u(), nurbs.n_v());
        let mut rows = Vec::with_capacity(n_u);
        let mut weights = Vec::with_capacity(n_u);
        for i in 0..n_u {
            let mut row = Vec::with_capacity(n_v);
            let mut row_weights = Vec::with_capacity(n_v);
            for j in 0..n_v {
                let (p, w) = nurbs.pole(i, j).ok_or(Omission::BadGeometry)?;
                if !w.is_finite() {
                    return Err(Omission::BadGeometry);
                }
                row.push(r(self.writer.point(finite(p)?)));
                row_weights.push(w);
            }
            rows.push(Value::List(row));
            weights.push(reals(row_weights));
        }
        let (u_degree, v_degree) = (
            integer(nurbs.u_knots.degree)?,
            integer(nurbs.v_knots.degree)?,
        );
        let (u_multiplicities, u_knots) = knot_values(&nurbs.u_knots)?;
        let (v_multiplicities, v_knots) = knot_values(&nurbs.v_knots)?;
        let form = enumeration(surface_form(nurbs.surface_form));
        let u_closed = logical(nurbs.u_closed || nurbs.u_knots.periodic);
        let v_closed = logical(nurbs.v_closed || nurbs.v_knots.periodic);
        let unspecified = enumeration("UNSPECIFIED");
        let rows = Value::List(rows);
        Ok(if nurbs.rational {
            self.writer.add_complex(vec![
                rec("BOUNDED_SURFACE", vec![]),
                rec(
                    "B_SPLINE_SURFACE",
                    vec![
                        u_degree,
                        v_degree,
                        rows,
                        form,
                        u_closed,
                        v_closed,
                        logical(false),
                    ],
                ),
                rec(
                    "B_SPLINE_SURFACE_WITH_KNOTS",
                    vec![
                        u_multiplicities,
                        v_multiplicities,
                        u_knots,
                        v_knots,
                        unspecified,
                    ],
                ),
                rec("GEOMETRIC_REPRESENTATION_ITEM", vec![]),
                rec("RATIONAL_B_SPLINE_SURFACE", vec![Value::List(weights)]),
                rec("REPRESENTATION_ITEM", vec![s("")]),
                rec("SURFACE", vec![]),
            ])
        } else {
            self.writer.add(
                "B_SPLINE_SURFACE_WITH_KNOTS",
                vec![
                    s(""),
                    u_degree,
                    v_degree,
                    rows,
                    form,
                    u_closed,
                    v_closed,
                    logical(false),
                    u_multiplicities,
                    v_multiplicities,
                    u_knots,
                    v_knots,
                    unspecified,
                ],
            )
        })
    }
}

fn conic_profile(
    centre: Vec3,
    x_radius: Vec3,
    y_radius: Vec3,
    [lo, hi]: [f64; 2],
) -> Result<NurbsCurve, Omission> {
    let span = hi - lo;
    if !lo.is_finite() || !hi.is_finite() || span <= 0.0 {
        return Err(Omission::BadGeometry);
    }
    // Use arcs of at most a quarter turn to rounding, with middle poles where the tangents meet.
    let quarters = span / FRAC_PI_2;
    let pieces = (quarters - rounding::of(quarters)).ceil().clamp(1.0, 4.0) as usize;
    let step = span / pieces as f64;
    let weight = libm::cos(step / 2.0);
    let pole = |t, w| {
        let (sin, cos) = libm::sincos(t);
        let [x, y, z] =
            std::array::from_fn(|i| centre[i] * w + x_radius[i] * cos + y_radius[i] * sin);
        [x, y, z, w]
    };
    let mut points = pole(lo, 1.0).to_vec();
    for i in 0..pieces {
        points.extend(pole(lo + step * (i as f64 + 0.5), weight));
        let end = if i + 1 == pieces {
            hi
        } else {
            lo + step * (i + 1) as f64
        };
        points.extend(pole(end, 1.0));
    }
    let knots = (0..=pieces).map(|i| i as f64).collect();
    let mut multiplicities = vec![2; pieces + 1];
    multiplicities[0] = 3;
    multiplicities[pieces] = 3;
    let knots = Knots::new(2, knots, multiplicities, 2 * pieces + 1, false)
        .map_err(|_| Omission::BadGeometry)?;
    NurbsCurve::new(knots, &points, 4, true).map_err(|_| Omission::BadGeometry)
}

fn spline_profile(b: &BCurve, [lo, hi]: [f64; 2]) -> Result<NurbsCurve, Omission> {
    let nurbs = &b.nurbs;
    let source = &nurbs.knots;
    let [min, max] = source.range();
    if nurbs.dim != 3 || !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return Err(Omission::BadGeometry);
    }
    let knots = if source.periodic {
        KnotVector::new(source.expanded().to_vec(), source.degree, true)
    } else {
        KnotVector::unclamped(source.expanded().to_vec(), source.degree)
    }
    .map_err(|_| Omission::BadGeometry)?;
    let poles = nurbs.poles().into_iter().map(Vector3::from).collect();
    let curve = golf_core::nurbs::NurbsCurve::new(knots, poles, Some(nurbs.weights()))
        .and_then(|curve| {
            let bound = |t: f64| {
                if (min..=max).contains(&t) {
                    t
                } else {
                    source.wrap(t)
                }
            };
            curve.segment(bound(lo), bound(hi))
        })
        .map_err(|_| Omission::BadGeometry)?;
    let (values, multiplicities) = curve
        .knots()
        .knots()
        .chunk_by(|a, b| a == b)
        .map(|run| (run[0], run.len()))
        .unzip();
    let knots = Knots::new(
        source.degree,
        values,
        multiplicities,
        curve.homogeneous().len(),
        false,
    )
    .map_err(|_| Omission::BadGeometry)?;
    let vertex_dim = if nurbs.rational { 4 } else { 3 };
    let points: Vec<_> = curve
        .homogeneous()
        .iter()
        .flat_map(|h| {
            let [x, y, z] = h.weighted.to_array();
            [x, y, z, h.weight].into_iter().take(vertex_dim)
        })
        .collect();
    let mut clipped = NurbsCurve::new(knots, &points, vertex_dim, nurbs.rational)
        .map_err(|_| Omission::BadGeometry)?;
    clipped.curve_form = nurbs.curve_form;
    Ok(clipped)
}

fn finite(p: Vec3) -> Result<Vec3, Omission> {
    super::finite_point(p)
}

/// The vector scaled to unit length; a zero or non-finite vector defines no direction.
fn unit(v: Vec3) -> Result<Vec3, Omission> {
    let n = norm(v);
    if n.is_finite() && n > 0.0 && dot(v, v).is_finite() {
        Ok(v.map(|x| x / n))
    } else {
        Err(Omission::BadGeometry)
    }
}

/// A positive length in metres, as millimetres.
fn length(x: f64) -> Result<Value, Omission> {
    if x.is_finite() && x > 0.0 {
        Ok(real(x * MM_PER_M))
    } else {
        Err(Omission::BadGeometry)
    }
}

fn integer(n: usize) -> Result<Value, Omission> {
    i64::try_from(n)
        .map(Value::Integer)
        .map_err(|_| Omission::BadGeometry)
}

/// The multiplicities and distinct knots, as STEP lists them.
fn knot_values(knots: &Knots) -> Result<(Value, Value), Omission> {
    let multiplicities = knots
        .multiplicities
        .iter()
        .map(|&m| integer(m))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((
        Value::List(multiplicities),
        reals(knots.values.iter().copied()),
    ))
}

/// STEP's `b_spline_curve_form` for XT's `curve_form`.
fn curve_form(form: Option<i64>) -> &'static str {
    match form {
        Some(3) => "POLYLINE_FORM",
        Some(4) => "CIRCULAR_ARC",
        Some(5) => "ELLIPTIC_ARC",
        Some(6) => "PARABOLIC_ARC",
        Some(7) => "HYPERBOLIC_ARC",
        _ => "UNSPECIFIED",
    }
}

/// STEP's `b_spline_surface_form` for XT's `surface_form`.
fn surface_form(form: Option<i64>) -> &'static str {
    match form {
        Some(3) => "PLANE_SURF",
        Some(4) => "CYLINDRICAL_SURF",
        Some(5) => "CONICAL_SURF",
        Some(6) => "SPHERICAL_SURF",
        Some(7) => "TOROIDAL_SURF",
        Some(8) => "SURF_OF_REVOLUTION",
        Some(9) => "RULED_SURF",
        Some(10) => "QUADRIC_SURF",
        Some(11) => "SURF_OF_LINEAR_EXTRUSION",
        _ => "UNSPECIFIED",
    }
}
