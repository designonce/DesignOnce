/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A curve projected onto a surface, to its nearest points or along lines, held as a pcurve on
//! the surface; and the point of a surface a line meets nearest a point of the line.

use std::cell::Cell;
use std::sync::Arc;

use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::geometry::Approximation;
use crate::geometry::Curve;
use crate::geometry::FitError;
use crate::geometry::FitOptions;
use crate::geometry::GeometryError;
use crate::geometry::Line;
use crate::geometry::NurbsCurve;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::PlacedOwnerRef;
use crate::geometry::PlacedRef;
use crate::geometry::SpaceCurve;
use crate::geometry::Surface;
use crate::geometry::Umm;
use crate::geometry::meet::Raised;
use crate::geometry::meet::Track;
use crate::intersect::CurveMeeting;
use crate::intersect::curve_surface;
use crate::nurbs::Homogeneous;

/// Which point of the surface each point of the curve goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// The surface's point nearest the curve's point.
    Nearest,
    /// The surface's point that the line through the curve's point along the direction meets
    /// nearest it, within `reach` either way.
    Along {
        /// The direction of the lines; need not be a unit vector.
        direction: Vector3,
        /// How far along the line from the curve's point the surface is looked for, in
        /// millimetres.
        reach: f64,
    },
    /// The surface's point that the line from `eye` through the curve's point meets nearest the
    /// curve's point, within `reach` either way of it.
    From {
        /// The point every line passes through.
        eye: Point3,
        /// How far along the line from the curve's point the surface is looked for, in
        /// millimetres.
        reach: f64,
    },
}

impl Projection {
    /// Where the line of the projection through `point` meets `surface`, as
    /// [`line_surface_nearest`] finds it within half `tolerance`. `None` for `Nearest`, where it
    /// meets it nowhere within reach, and where the line has no direction.
    pub fn meeting(
        self,
        point: Point3,
        surface: PlacedOwnerRef<'_, Surface>,
        tolerance: f64,
    ) -> Option<CurveMeeting> {
        let (direction, reach) = match self {
            Self::Along { direction, reach } => (direction, reach),
            Self::From { eye, reach } => (point - eye, reach),
            Self::Nearest => return None,
        };
        let direction = direction.try_normalize()?;
        line_surface_nearest(point, direction, reach, surface, tolerance / 2.)
    }
}

/// Why [`ProjectedCurve::new`] or [`ProjectedCurve::over`] could not project a curve.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ProjectedCurveError {
    /// The line from the curve's point meets the surface nowhere within reach, or has no
    /// direction.
    #[error("the projection of the curve's point at u = {u} meets the surface nowhere")]
    Missed {
        /// The curve's parameter at the point.
        u: f64,
    },
    /// A pcurve could not be fitted to the projected points within the tolerance.
    #[error(transparent)]
    Fit(#[from] FitError),
    /// The range is not inside the curve's span, or a curve could not be built or placed; see
    /// [`GeometryError`].
    #[error(transparent)]
    Geometry(#[from] GeometryError),
}

/// A curve projected onto a placed surface: its pcurve there, raised onto the surface, with the
/// curve's `u`.
#[derive(Clone, Debug)]
pub struct ProjectedCurve {
    surface: Arc<Placed<Surface>>,
    pcurve: Pcurve,
    /// The furthest the raised pcurve was found from the projection where it was checked.
    error: f64,
}

impl ProjectedCurve {
    /// The projection of `curve` over its span onto `surface`, within `tolerance` of the true
    /// projection at the points it is checked at, and sharing the curve's `u`.
    ///
    /// - On a plane, each projection is exact, with [`error`](Self::error) zero, for a NURBS or a
    ///   line, unless for [`From`](Projection::From) its control points are not all on one side of
    ///   the plane through `eye` parallel to the surface.
    /// - Otherwise [`Nearest`](Projection::Nearest) is
    ///   [`fit_pcurve`](crate::geometry::fit_pcurve) of the curve, with its errors where the
    ///   nearest points are not unique. [`Along`](Projection::Along) and `From` find each point
    ///   where [`line_surface_nearest`] puts it, fit a cubic through them within half the tolerance
    ///   and fit the pcurve to that within the other half.
    /// - [`Missed`](ProjectedCurveError::Missed) where a line from a point of the curve meets the
    ///   surface nowhere within its reach, or, for `From`, a point of the curve is at `eye`.
    pub fn new(
        curve: PlacedRef<'_, Curve<Vector3>>,
        surface: Arc<Placed<Surface>>,
        projection: Projection,
        tolerance: f64,
    ) -> Result<Self, ProjectedCurveError> {
        Self::over(curve, (0., curve.span()), surface, projection, tolerance)
    }

    /// The projection of the part of `curve` over `range` of its `u`, as [`Self::new`] makes it,
    /// with `u` from zero at `range.0`. A range that does not increase within the curve's span is
    /// [`ParameterRange`](GeometryError::ParameterRange).
    pub fn over(
        curve: PlacedRef<'_, Curve<Vector3>>,
        range: (f64, f64),
        surface: Arc<Placed<Surface>>,
        projection: Projection,
        tolerance: f64,
    ) -> Result<Self, ProjectedCurveError> {
        let span = curve.span();
        if !(0. <= range.0 && range.0 < range.1 && range.1 <= span) {
            return Err(GeometryError::ParameterRange {
                from: range.0,
                to: range.1,
                span,
            }
            .into());
        }
        let whole = range == (0., span);
        if let Surface::Plane(_) = surface.as_geometry()
            && let Some(pcurve) =
                onto_plane(&curve, surface.isometry.raw(), projection, range, tolerance)?
        {
            let pcurve = match whole {
                true => pcurve,
                false => pcurve.trimmed(range.0, range.1)?,
            };
            return Ok(Self {
                surface,
                pcurve,
                error: 0.,
            });
        }
        let options = |tolerance: f64| FitOptions {
            tolerance,
            ..FitOptions::default()
        };
        if projection == Projection::Nearest {
            let fitted = crate::geometry::fit_pcurve_range(
                &surface.geometry,
                &surface.isometry,
                curve,
                (Umm(range.0), Umm(range.1)),
                &options(tolerance),
            )?;
            return Ok(Self {
                pcurve: fitted.toleranced(tolerance).value.rebased(),
                error: fitted.error,
                surface,
            });
        }
        let missed = Cell::new(None);
        let point = |u: Umm| match projection.meeting(curve.point(u), (&*surface).into(), tolerance)
        {
            Some(meeting) => meeting.point,
            None => {
                missed.set(missed.get().or(Some(u.0)));
                Vector3::splat(f64::NAN)
            }
        };
        let approximated = NurbsCurve::approximate(point, (Umm(range.0), Umm(range.1)), tolerance);
        if let Some(u) = missed.get() {
            return Err(ProjectedCurveError::Missed { u });
        }
        // The approximation's own `u` is zero at `range.0`.
        let approximation = approximated?;
        let placement = Rigid::new(approximation.isometry).map_err(GeometryError::from)?;
        let along = Placed::new(Curve::Nurbs(approximation.curve), placement);
        let fitted = crate::geometry::fit_pcurve(
            &surface.geometry,
            &surface.isometry,
            along.as_ref(),
            &options(tolerance / 2.),
        )?;
        Ok(Self {
            pcurve: fitted.toleranced(tolerance / 2.).value,
            error: approximation.error + fitted.error,
            surface,
        })
    }

    /// The parts of `range` of `curve`'s `u` over which `projection` meets `surface`, as
    /// [`label_runs`] finds them, to steps over which the curve moves about `tolerance`.
    /// [`Nearest`](Projection::Nearest) meets it over the whole range.
    pub fn landing(
        curve: PlacedRef<'_, Curve<Vector3>>,
        range: (f64, f64),
        surface: PlacedOwnerRef<'_, Surface>,
        projection: Projection,
        tolerance: f64,
    ) -> Vec<(f64, f64)> {
        if projection == Projection::Nearest {
            return vec![range];
        }
        let resolution = resolution(|u| curve.point(Umm(u)), range, tolerance);
        label_runs(range, resolution, |u| {
            projection
                .meeting(curve.point(Umm(u)), surface, tolerance)
                .is_some()
        })
        .into_iter()
        .filter_map(|(lands, run)| lands.then_some(run))
        .collect()
    }

    /// The placed surface the curve is projected onto.
    pub fn surface(&self) -> &Arc<Placed<Surface>> {
        &self.surface
    }

    /// The pcurve on the surface, which shares the curve's `u`.
    pub fn pcurve(&self) -> &Pcurve {
        &self.pcurve
    }

    /// The furthest the curve was found from the true projection where it was checked: an
    /// estimate, zero where the projection is exact.
    pub fn error(&self) -> f64 {
        self.error
    }

    /// The curve runs from `u = 0` to `u = span`.
    pub fn span(&self) -> f64 {
        self.pcurve.span()
    }

    /// The point and its first `COUNT - 1` derivatives by `u`, on a plane. `None` on any other
    /// surface, or where the pcurve has no such derivatives.
    pub fn derivatives<const COUNT: usize>(&self, u: Umm) -> Option<[Vector3; COUNT]> {
        let Surface::Plane(_) = self.surface.as_geometry() else {
            return None;
        };
        let values = self.pcurve.derivatives::<COUNT>(u)?;
        let isometry = &self.surface.isometry;
        Some(std::array::from_fn(|i| {
            let v = Vector3::new(values[i].x, values[i].y, 0.);
            match i {
                0 => isometry.transform_point(v),
                _ => isometry.transform_vector(v),
            }
        }))
    }

    /// The part from `from` to `to` of its `u`, with `u` from zero there.
    pub fn trimmed(&self, from: f64, to: f64) -> Result<Self, GeometryError> {
        Ok(Self {
            pcurve: self.pcurve.trimmed(from, to)?,
            ..self.clone()
        })
    }

    /// The curve run the other way: its point at `u` is this curve's at `span - u`.
    /// [`UnsupportedCurve`](GeometryError::UnsupportedCurve) unless its pcurve is a line or a
    /// NURBS.
    pub fn reversed(&self) -> Result<Self, GeometryError> {
        let placement = self.pcurve.isometry();
        let (curve, isometry) = match self.pcurve.curve() {
            Curve::Line(line) => {
                let start = placement.raw().transform_point(Vector2::ZERO);
                let end = placement
                    .raw()
                    .transform_point(Vector2::new(line.length(), 0.));
                let (line, isometry) = Line::between(&end, &start)?;
                (Curve::Line(line), Rigid::new(isometry)?)
            }
            Curve::Nurbs(n) => (
                Curve::Nurbs(NurbsCurve::new(n.nurbs().reversed())?),
                placement,
            ),
            _ => return Err(GeometryError::UnsupportedCurve),
        };
        Ok(Self {
            pcurve: Pcurve::new(curve, isometry),
            ..self.clone()
        })
    }

    /// The curve moved by `isometry`, with the same pcurve. A move past what `f64` holds is
    /// [`Placement`](GeometryError::Placement).
    pub fn moved(&self, isometry: Rigid<Isometry3>) -> Result<Self, GeometryError> {
        Ok(Self {
            surface: Arc::new(self.surface.moved(isometry)?),
            ..self.clone()
        })
    }

    /// The curve on its surface, with the same `u`.
    pub fn space_curve(&self) -> Result<SpaceCurve, GeometryError> {
        SpaceCurve::on_surface(self.surface.clone(), self.pcurve.clone())
    }

    /// A cubic B-spline within `tolerance` of the curve at the points it is checked at, as
    /// [`NurbsCurve::approximate`] gives it.
    pub fn approximate(&self, tolerance: f64) -> Result<Approximation<Vector3>, GeometryError> {
        NurbsCurve::approximate(|u| self.at(u.0), (Umm(0.), Umm(self.span())), tolerance)
    }

    fn raised(&self) -> Raised<'_> {
        Raised {
            surface: &self.surface,
            pcurve: &self.pcurve,
        }
    }
}

impl Track<Vector3> for ProjectedCurve {
    fn at(&self, u: f64) -> Vector3 {
        self.raised().at(u)
    }

    fn along(&self, u: f64) -> Vector3 {
        self.raised().along(u)
    }

    fn sinusoid(&self) -> Option<(crate::geometry::Sinusoid<Vector3>, Rigid<Isometry3>)> {
        self.raised().sinusoid()
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        self.raised().breaks(lo, hi)
    }
}

/// The exact pcurve of `curve`'s projection onto the plane that `plane` places, where the curve
/// is a NURBS or a line; `None` for other curves, and for `From` where the control points are not
/// all on one side of the plane through the eye parallel to the plane.
fn onto_plane(
    curve: &PlacedRef<'_, Curve<Vector3>>,
    plane: &Isometry3,
    projection: Projection,
    range: (f64, f64),
    tolerance: f64,
) -> Result<Option<Pcurve>, ProjectedCurveError> {
    let (knots, points) = match curve.as_geometry() {
        Curve::Nurbs(n) => (n.nurbs().knots().clone(), n.nurbs().homogeneous().to_vec()),
        Curve::Line(line) => {
            let knots =
                crate::nurbs::KnotVector::new(vec![0., 0., line.length(), line.length()], 1, false)
                    .map_err(GeometryError::from)?;
            let ends = [Umm(0.), Umm(line.length())]
                .map(|u| Homogeneous::new(curve.geometry.point(u), 1.));
            (knots, ends.to_vec())
        }
        _ => return Ok(None),
    };
    // Each control point in the plane's frame, where the plane is z = 0.
    let local = points
        .iter()
        .map(|h| {
            let p = plane.inverse_transform_point(curve.isometry.transform_point(h.point()));
            (p, h.weight)
        })
        .collect::<Vec<_>>();
    let reach = match projection {
        Projection::Nearest => None,
        Projection::Along { reach, .. } | Projection::From { reach, .. } => Some(reach),
    };
    if let Some(reach) = reach {
        if !reach.is_finite() || reach <= 0. {
            return Err(ProjectedCurveError::Missed { u: range.0 });
        }
        let along = match projection {
            Projection::Along { direction, .. } => Some(
                plane
                    .inverse_transform_vector(direction)
                    .try_normalize()
                    .ok_or(ProjectedCurveError::Missed { u: range.0 })?
                    .z
                    .abs(),
            ),
            _ => None,
        };
        let eye = match projection {
            Projection::From { eye, .. } => plane.inverse_transform_point(eye),
            _ => Point3::ZERO,
        };
        // Allow the same perpendicular error at a segment end as the line/plane query.
        let slack = tolerance / 2.;
        if along.is_some_and(|z| z <= rounding::of(1.)) {
            return Err(ProjectedCurveError::Missed { u: range.0 });
        }
        let covers = |points: &[(Point3, f64)], allowed: f64| {
            let height = points.iter().map(|(p, _)| p.z.abs()).fold(0., f64::max);
            if let Some(z) = along {
                return z > rounding::of(1.) && height <= z * reach + allowed;
            }
            let min = points
                .iter()
                .map(|(p, _)| p.z - eye.z)
                .fold(f64::INFINITY, f64::min);
            let max = points
                .iter()
                .map(|(p, _)| p.z - eye.z)
                .fold(f64::NEG_INFINITY, f64::max);
            let separation = min.max(-max);
            let distance = points
                .iter()
                .map(|(p, _)| p.distance(eye))
                .fold(0., f64::max);
            separation > 0. && (height - allowed) * distance <= reach * separation
        };
        if !covers(&local, 0.) {
            let placed = crate::nurbs::NurbsCurve::from_homogeneous(
                knots.clone(),
                local.iter().map(|&(p, w)| Homogeneous::new(p, w)).collect(),
            )
            .map_err(GeometryError::from)?;
            let restricted = placed
                .segment(range.0, range.1)
                .map_err(GeometryError::from)?;
            let mut pending = vec![restricted];
            let mut remaining = RUN_SAMPLES;
            let mut clipped = false;
            while let Some(span) = pending.pop() {
                let (a, b) = span.domain();
                let middle = a + (b - a) / 2.;
                for u in [a, middle, b] {
                    let p = span.point(u);
                    let z = along.unwrap_or_else(|| (p.z - eye.z).abs() / p.distance(eye));
                    if !z.is_finite() || z == 0. || p.z.abs() > reach * z + slack {
                        return Err(ProjectedCurveError::Missed { u });
                    }
                }
                let hull = span
                    .homogeneous()
                    .iter()
                    .map(|p| (p.point(), p.weight))
                    .collect::<Vec<_>>();
                if !covers(&hull, 0.) && covers(&hull, slack) {
                    // Only a clipped line end may meet here. Check every other span before
                    // letting the line query supply that endpoint's UV.
                    clipped = true;
                } else if !covers(&hull, 0.) {
                    if remaining == 0 || middle == a || middle == b {
                        return Ok(None);
                    }
                    remaining -= 1;
                    let (left, right) = span.split(middle).map_err(GeometryError::from)?;
                    pending.extend([right, left]);
                }
            }
            if clipped {
                return Ok(None);
            }
        }
    }
    let mapped = match projection {
        Projection::Nearest | Projection::Along { .. } => {
            let d = match projection {
                Projection::Along { direction, .. } => plane.inverse_transform_vector(direction),
                _ => Vector3::Z,
            };
            // A direction no steeper than rounding against the plane meets it nowhere.
            let d = d
                .try_normalize()
                .ok_or(ProjectedCurveError::Missed { u: range.0 })?;
            if rounding::sign(d.z, rounding::of(1.)) == rounding::Sign::Zero {
                return Err(ProjectedCurveError::Missed { u: range.0 });
            }
            local
                .iter()
                .map(|&(p, w)| {
                    let q = p - d * (p.z / d.z);
                    Homogeneous::new(Vector2::new(q.x, q.y), w)
                })
                .collect::<Vec<_>>()
        }
        Projection::From { eye, .. } => {
            let e = plane.inverse_transform_point(eye);
            // The point e + (p - e) e.z / (e.z - p.z), with its weight times p.z - e.z: a common
            // factor of the weights, of either sign, leaves the curve alone.
            let heights = local.iter().map(|(p, _)| p.z - e.z).collect::<Vec<_>>();
            let side = heights.first().map_or(0., |h| h.signum());
            if side == 0. || heights.iter().any(|h| h.signum() != side) {
                return Ok(None);
            }
            local
                .iter()
                .zip(&heights)
                .map(|(&(p, w), &h)| {
                    let q = e + (p - e) * (-e.z / h);
                    Homogeneous::new(Vector2::new(q.x, q.y), w * h * side)
                })
                .collect::<Vec<_>>()
        }
    };
    let flat =
        crate::nurbs::NurbsCurve::from_homogeneous(knots, mapped).map_err(GeometryError::from)?;
    Ok(Some(Pcurve::new(
        Curve::Nurbs(NurbsCurve::new(flat)?),
        Rigid::IDENTITY,
    )))
}

/// Where the line through `origin` along the unit `direction` meets `surface` nearest `origin`,
/// within `reach` either way of it and within `tolerance` of the surface, as `curve_surface`
/// finds the line's meetings, a stretch at its end nearer `origin`; of two equally near, the one
/// ahead along `direction`. The meeting's
/// `t` is how far along `direction` from `origin` it is. `None` where it meets the surface
/// nowhere within reach.
pub fn line_surface_nearest(
    origin: Point3,
    direction: Vector3,
    reach: f64,
    surface: PlacedOwnerRef<'_, Surface>,
    tolerance: f64,
) -> Option<CurveMeeting> {
    // Each half of the line starts at `origin`, so that a meeting near it keeps its precision.
    [1., -1.]
        .into_iter()
        .filter_map(|way| {
            let (line, isometry) =
                Line::between(&origin, &(origin + direction * (way * reach))).ok()?;
            let line = SpaceCurve::free(Curve::Line(line), Rigid::new(isometry).ok()?);
            // A stretch is met first at its start, the end nearer `origin`.
            let meetings = curve_surface(&line, (0., reach), surface, tolerance);
            meetings
                .into_iter()
                .map(|m| m.at_end(0))
                .map(|m| CurveMeeting { t: way * m.t, ..m })
                .min_by(|a, b| a.t.abs().total_cmp(&b.t.abs()))
        })
        .min_by(|a, b| a.t.abs().total_cmp(&b.t.abs()).then(b.t.total_cmp(&a.t)))
}

/// The equal steps [`label_runs`] first reads a range at. A run shorter than one step can be
/// missed.
pub(crate) const RUN_SAMPLES: usize = 64;

/// The most times [`label_runs`] halves a step: more than an `f64` can tell apart.
const MOST_HALVINGS: usize = 64;

/// `range` in runs over each of which `label` gives one value, in order, neighbouring runs with
/// different values. `label` is read at a fixed number of equal steps, and where two reads differ,
/// the step between them is halved until it is no longer than `resolution`. Each run's ends are
/// where its value was read, so runs are apart by at most `resolution`.
pub fn label_runs<L: PartialEq + Clone>(
    (from, to): (f64, f64),
    resolution: f64,
    mut label: impl FnMut(f64) -> L,
) -> Vec<(L, (f64, f64))> {
    let at = |k: usize| match k == RUN_SAMPLES {
        true => to,
        false => from + (to - from) * k as f64 / RUN_SAMPLES as f64,
    };
    let mut runs = Vec::new();
    let mut start = from;
    // The last read of the current run's value.
    let mut current = (from, label(from));
    for k in 1..=RUN_SAMPLES {
        let end = (at(k), label(at(k)));
        while end.1 != current.1 {
            let (mut lo, mut hi, mut after) = (current.0, end.0, end.1.clone());
            for _ in 0..MOST_HALVINGS {
                let mid = lo + (hi - lo) / 2.;
                if hi - lo <= resolution || mid <= lo || mid >= hi {
                    break;
                }
                let read = label(mid);
                match read == current.1 {
                    true => lo = mid,
                    false => {
                        hi = mid;
                        after = read;
                    }
                }
            }
            let (_, value) = std::mem::replace(&mut current, (hi, after));
            runs.push((value, (start, lo)));
            start = hi;
        }
        current = end;
    }
    runs.push((current.1, (start, to)));
    runs
}

/// The step of `u` over which `curve` moves about `tolerance`, from its chords over `range` at
/// a fixed number of equal steps; the whole range where it does not move.
pub fn resolution(curve: impl Fn(f64) -> Point3, (from, to): (f64, f64), tolerance: f64) -> f64 {
    let step = (to - from) / RUN_SAMPLES as f64;
    let length = (0..RUN_SAMPLES)
        .map(|k| (curve(from + step * (k + 1) as f64) - curve(from + step * k as f64)).length())
        .sum::<f64>();
    match length > 0. {
        true => tolerance * (to - from) / length,
        false => to - from,
    }
}
