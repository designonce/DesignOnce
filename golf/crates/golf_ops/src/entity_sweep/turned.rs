/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The exact surfaces curves sweep under a turn or a translation, as NURBS: the curve's control
//! net carried along each control point's arc or line, which moves every point of the curve as the
//! motion does. With them, the solid a planar face sweeps about an axis neither in its plane nor
//! along its normal.

use std::f64::consts::FRAC_PI_2;
use std::f64::consts::PI;
use std::f64::consts::TAU;

use golf_core::geometry::Curve;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::meet;
use golf_core::nurbs::Homogeneous;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::Spline;
use golf_core::nurbs::SplineSurface;
use golf_core::part::EdgeKey;
use golf_core::part::Part;
use golf_sketch::Combine;
use golf_sketch::Region;
use golf_sketch::WireCurve;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::Motion;
use super::planar;
use super::planar::Seg;
use crate::BooleanOp;
use crate::OpError;

/// An edge's curve in the part's frame, from its start to its end.
#[derive(Clone, Debug)]
pub(super) enum EdgeCurve {
    Line([Point3; 2]),
    /// About the origin of `frame`'s x and y plane, of `radius`, from the angle `from` to `to`
    /// from its x axis.
    Arc {
        frame: Rigid<Isometry3>,
        radius: f64,
        from: f64,
        to: f64,
    },
    /// An arc of an ellipse, a polyline or a NURBS curve, exactly, or a cubic B-spline fitted to
    /// any other curve.
    Nurbs(Spline<Vector3>),
    /// A sinusoid, such as a helix, from the edge's start at `u = 0` to its end at its span,
    /// placed by `place`.
    Wave {
        wave: Sinusoid<Vector3>,
        place: Rigid<Isometry3>,
        /// How far a fit of it may be from it where the fit is checked.
        fit_tolerance: f64,
    },
}

/// The share of an edge's tolerance that a fit of its curve may be from the curve where the fit is
/// checked, which leaves the rest for rounding in the sheet swept from the fit.
const FIT_SHARE: f64 = 0.5;

impl EdgeCurve {
    /// The edge from its start to its end: exact for lines, arcs of circles and ellipses,
    /// polylines, NURBS curves and sinusoids such as helices, and otherwise a cubic B-spline within
    /// the edge's tolerance of it where the fit is checked.
    pub(super) fn of(part: &Part, edge: EdgeKey) -> Result<Self, OpError> {
        let record = part.edge_record(edge)?;
        let place = super::placement(part, crate::solids::edge_owner(part, edge)?)?;
        let (from, to) = record.range();
        let curve = record.curve_local();
        let free = curve.as_free();
        match free
            .as_ref()
            .map(|(free, isometry)| (free.as_ref(), *isometry))
        {
            Some((Curve::Line(_), _)) => {
                Ok(Self::Line(record.end_points_local().map(|p| place * p)))
            }
            Some((Curve::Circle(circle), isometry)) => {
                let angle = |u: f64| circle.arc().signum() * u / circle.radius();
                Ok(Self::Arc {
                    frame: place.compose(isometry)?,
                    radius: circle.radius(),
                    from: angle(from.0),
                    to: angle(to.0),
                })
            }
            Some((
                exact @ (Curve::Ellipse(_) | Curve::Nurbs(_) | Curve::Polyline(_)),
                isometry,
            )) => {
                let place = place.compose(isometry)?;
                Ok(Self::Nurbs(placed_nurbs(exact, (from.0, to.0), |p| {
                    place * p
                })?))
            }
            _ => {
                let fit_tolerance = FIT_SHARE * record.tolerance();
                let Some((wave, isometry)) = meet::Track::sinusoid(&curve) else {
                    return Ok(Self::Nurbs(fitted(
                        |u| curve.point(u),
                        (from.0, to.0),
                        place,
                        fit_tolerance,
                    )?));
                };
                let (wave, offset) = wave.along(
                    from.0 - meet::Track::origin(&curve),
                    (to.0 - from.0).signum(),
                    (to.0 - from.0).abs(),
                )?;
                let isometry = isometry.translated(isometry.rotation() * offset)?;
                Ok(Self::Wave {
                    wave,
                    place: place.compose(isometry)?,
                    fit_tolerance,
                })
            }
        }
    }

    /// The curve moved by `by`.
    pub(super) fn moved(&self, by: Rigid<Isometry3>) -> Result<Self, OpError> {
        Ok(match self {
            Self::Line(ends) => Self::Line(ends.map(|p| by * p)),
            &Self::Arc {
                frame,
                radius,
                from,
                to,
            } => Self::Arc {
                frame: by.compose(frame)?,
                radius,
                from,
                to,
            },
            Self::Nurbs(curve) => Self::Nurbs(placed(curve, |p| by * p)?),
            &Self::Wave {
                wave,
                place,
                fit_tolerance,
            } => Self::Wave {
                wave,
                place: by.compose(place)?,
                fit_tolerance,
            },
        })
    }

    /// A bound on the distance of the curve's points from `from`: exact for a line or an arc, for
    /// a NURBS curve the distance of its furthest control point, whose hull holds the curve, and
    /// for a sinusoid the furthest its steady part goes plus the sizes of its waves.
    pub(super) fn reach(&self, from: Point3) -> f64 {
        match self {
            Self::Line(ends) => ends.iter().map(|&p| (p - from).length()).fold(0., f64::max),
            Self::Arc { frame, radius, .. } => (frame.translation() - from).length() + radius,
            Self::Nurbs(curve) => curve
                .control_points()
                .map(|p| (p - from).length())
                .fold(0., f64::max),
            Self::Wave { wave, place, .. } => {
                let steady = [0., wave.span()]
                    .map(|u| (*place * (wave.d() * u) - from).length())
                    .into_iter()
                    .fold(0., f64::max);
                steady + wave.a().length() + wave.b().length()
            }
        }
    }

    /// The plane of an arc, or of a NURBS curve whose control points are within `tolerance` of
    /// one, whose z axis is its normal, with the curve in it as a segment; `None` for a line or a
    /// curve that is not planar. A NURBS curve's points are within `tolerance` of the plane, being
    /// in the hull of its control points. A sinusoid within `tolerance` of a plane is that plane's
    /// as its fit is.
    pub(super) fn planar(
        &self,
        tolerance: f64,
    ) -> Result<Option<(Rigid<Isometry3>, Seg)>, OpError> {
        match self {
            Self::Line(_) => Ok(None),
            Self::Wave { wave, .. } => match flat(wave, tolerance) {
                true => Self::Nurbs(self.nurbs()?).planar(tolerance),
                false => Ok(None),
            },
            &Self::Arc {
                frame,
                radius,
                from,
                to,
            } => Ok(Some((
                frame,
                Seg::Arc {
                    centre: Point2::ZERO,
                    start: Point2::new(radius * real::cos(from), radius * real::sin(from)),
                    end: Point2::new(radius * real::cos(to), radius * real::sin(to)),
                    turn: to - from,
                },
            ))),
            Self::Nurbs(curve) => {
                let points = curve.control_points().collect::<Vec<_>>();
                let Some(&first) = points.first() else {
                    return Ok(None);
                };
                let furthest = |by: &dyn Fn(Point3) -> Vector3| {
                    points
                        .iter()
                        .map(|&p| by(p))
                        .max_by(|a, b| a.length().total_cmp(&b.length()))
                };
                let Some(along) = furthest(&|p| p - first) else {
                    return Ok(None);
                };
                let normal = furthest(&|p| along.cross(p - first))
                    .and_then(|n| n.try_normalize_over(f64::MIN_POSITIVE));
                let Some(normal) = normal else {
                    return Ok(None);
                };
                if points
                    .iter()
                    .any(|&p| (p - first).dot(normal).abs() > tolerance)
                {
                    return Ok(None);
                }
                let (_, isometry) = Plane::about(first, normal, along)?;
                let frame = Rigid::new(isometry)?;
                let flat = curve
                    .homogeneous()
                    .iter()
                    .map(|h| {
                        let p = frame.inverse_transform_point(h.point());
                        Homogeneous::new(Vector2::new(p.x, p.y), h.weight)
                    })
                    .collect();
                let flat = Spline::from_homogeneous(curve.knots().clone(), flat)?;
                let pcurve = Pcurve::new(Curve::Nurbs(NurbsCurve::new(flat)?), Rigid::IDENTITY);
                Ok(Some((
                    frame,
                    Seg::Curve(WireCurve {
                        pcurve,
                        reversed: false,
                    }),
                )))
            }
        }
    }

    /// The curve as a NURBS curve, from its start to its end.
    pub(super) fn nurbs(&self) -> Result<Spline<Vector3>, OpError> {
        match *self {
            Self::Line(ends) => Ok(Spline::new(KnotVector::bezier(1)?, ends.to_vec(), None)?),
            Self::Arc {
                frame,
                radius,
                from,
                to,
            } => {
                let axes = [Vector3::X, Vector3::Y].map(|v| frame.rotation() * v * radius);
                Ok(Spline::arc(
                    frame.translation(),
                    axes,
                    from,
                    to,
                    (to - from).abs() >= TAU,
                )?)
            }
            Self::Nurbs(ref curve) => Ok(curve.clone()),
            Self::Wave {
                wave,
                place,
                fit_tolerance,
            } => fitted(|u| wave.point(u), (0., wave.span()), place, fit_tolerance),
        }
    }
}

/// Whether `wave` stays within `tolerance` of a plane through its start: one across the largest
/// of the cross products of its waves and its steady part over its span.
fn flat(wave: &Sinusoid<Vector3>, tolerance: f64) -> bool {
    let steady = wave.d() * wave.span();
    let size = [wave.a(), wave.b(), steady]
        .map(|v| v.length())
        .into_iter()
        .fold(0., f64::max);
    let normal = [
        wave.a().cross(wave.b()),
        wave.a().cross(steady),
        wave.b().cross(steady),
    ]
    .into_iter()
    .max_by(|p, q| p.length().total_cmp(&q.length()))
    .and_then(|n| n.try_normalize_over(rounding::of(size * size)));
    // With all three along one line to rounding, the curve is on that line.
    let Some(normal) = normal else {
        return true;
    };
    // `d·u + a·(cos ωu − 1) + b·sin ωu` from the start.
    steady.dot(normal).abs() + 2. * wave.a().dot(normal).abs() + wave.b().dot(normal).abs()
        <= tolerance
}

/// A cubic B-spline within `tolerance` of `point` from `u = from` to `to` where the fit is checked,
/// placed by `place`, run the way the range runs.
fn fitted(
    point: impl Fn(Umm) -> Point3,
    (from, to): (f64, f64),
    place: Rigid<Isometry3>,
    tolerance: f64,
) -> Result<Spline<Vector3>, OpError> {
    let range = (Umm(from.min(to)), Umm(from.max(to)));
    let fit = NurbsCurve::approximate(point, range, tolerance)?;
    let place = place.compose(Rigid::new(fit.isometry)?)?;
    let fit = placed(fit.curve.spline(), |p| place * p)?;
    Ok(match from > to {
        true => fit.reversed(),
        false => fit,
    })
}

/// `curve` over `range` of its `u` as a NURBS curve run the way the range runs, each control point
/// placed by `place`: exact for lines, arcs of circles and ellipses, polylines and NURBS curves.
pub(super) fn placed_nurbs(
    curve: &Curve<Vector3>,
    range: (f64, f64),
    place: impl Fn(Point3) -> Point3,
) -> Result<Spline<Vector3>, OpError> {
    let local = crate::loft::local_nurbs(curve, range)?;
    let local = match range.0 > range.1 {
        true => local.reversed(),
        false => local,
    };
    placed(&local, place)
}

/// `curve` with each control point placed by `place`, an affine map.
fn placed(
    curve: &Spline<Vector3>,
    place: impl Fn(Point3) -> Point3,
) -> Result<Spline<Vector3>, OpError> {
    Ok(Spline::from_homogeneous(
        curve.knots().clone(),
        curve
            .homogeneous()
            .iter()
            .map(|h| Homogeneous::new(place(h.point()), h.weight))
            .collect(),
    )?)
}

/// The path a point follows under `motion` as a NURBS curve whose control points and weights
/// depend on the point only through an affine map, with the motion's knots: a line for a
/// translation, and for a turn an arc in quarter-turn pieces, a point on the axis staying put.
fn path(p: Point3, motion: Motion) -> Result<Spline<Vector3>, OpError> {
    match motion {
        Motion::Translate(t) => Ok(Spline::new(KnotVector::bezier(1)?, vec![p, p + t], None)?),
        Motion::Turn {
            origin,
            direction,
            angle,
        } => {
            let foot = origin + direction * (p - origin).dot(direction);
            let out = p - foot;
            Ok(Spline::arc(
                foot,
                [out, direction.cross(out)],
                0.,
                angle,
                angle >= TAU,
            )?)
        }
    }
}

/// The surface `curve` sweeps under `motion`: `u` the curve's, `v` the motion's, from 0 to the
/// number of the path's pieces.
pub(super) fn swept_surface(
    curve: &Spline<Vector3>,
    motion: Motion,
) -> Result<SplineSurface, OpError> {
    let paths = curve
        .homogeneous()
        .iter()
        .map(|h| path(h.point(), motion))
        .collect::<Result<Vec<_>, _>>()?;
    let first = paths
        .first()
        .ok_or(OpError::Invalid("a curve with no control points"))?;
    let v = first.knots().clone();
    let net = curve
        .homogeneous()
        .iter()
        .zip(&paths)
        .flat_map(|(h, path)| {
            path.homogeneous().iter().map(move |p| Homogeneous {
                weighted: p.weighted * h.weight,
                weight: p.weight * h.weight,
            })
        })
        .collect();
    Ok(SplineSurface::from_homogeneous(
        curve.knots().clone(),
        v,
        net,
    )?)
}

/// The sheet of the face on `surface` over its `u` and the `v` from `v[0]` to `v[1]`.
fn sheet_on(surface: &SplineSurface, v: [f64; 2], tolerance: f64) -> Result<Part, OpError> {
    let (u0, u1) = surface.u_knots().domain();
    // Centred on the origin, so that the rounding of its points is that of its size.
    let (centred, translation) = surface.recentred()?;
    let placed = Placed::new(
        Surface::Nurbs(golf_core::geometry::NurbsSurface::new(centred)),
        Rigid::new(golf_spaces::Isometry3::from_translation(-translation))?,
    );
    let (sheet, _) = crate::sheets::face_on_domain(placed, true, [u0, v[0], u1, v[1]], tolerance)?;
    Ok(sheet)
}

/// The sheets of the faces an edge sweeps under `motion`: one, or for a curve that a turn's axis
/// crosses, one for each piece between the crossings. An arc across an axis through its centre
/// turned more than half a turn is refused: its pieces would cover one sphere twice.
pub(super) fn swept_sheets(
    curve: EdgeCurve,
    motion: Motion,
    tolerance: f64,
) -> Result<Vec<Part>, OpError> {
    let curve = match curve {
        EdgeCurve::Wave { wave, place, .. } => {
            if let Some(sheets) = super::wave::swept_sheets(&wave, place, motion, tolerance)? {
                return Ok(sheets);
            }
            EdgeCurve::Nurbs(curve.nurbs()?)
        }
        curve => curve,
    };
    let pieces = match (curve, motion) {
        (
            EdgeCurve::Arc {
                frame,
                radius,
                from,
                to,
            },
            Motion::Turn {
                origin,
                direction,
                angle,
            },
        ) => {
            let (crossings, place) = axis_crossings(frame, radius, (origin, direction), tolerance);
            let margin = tolerance / radius;
            let mut at = crossings
                .into_iter()
                .filter_map(|phi| {
                    // The angle of the arc's range at `phi`, inside it by more than the margin.
                    let sign = (to - from).signum();
                    let off = ((phi - from) * sign).rem_euclid(TAU);
                    (off > margin && off < (to - from).abs() - margin).then_some(from + off * sign)
                })
                .collect::<Vec<_>>();
            if to > from {
                at.sort_by(f64::total_cmp);
            } else if to < from {
                at.sort_by(f64::total_cmp);
                at.reverse();
            }
            // Pieces either side of an axis through the circle's centre turn about one sphere,
            // which more than half a turn covers twice.
            if place == AxisPlace::ThroughCentre && !at.is_empty() && angle > PI {
                return Err(OpError::Unsupported(
                    "an arc across an axis through its centre turned more than half a turn",
                ));
            }
            std::iter::once(from)
                .chain(at)
                .chain([to])
                .collect::<Vec<_>>()
                .windows(2)
                .map(|w| EdgeCurve::Arc {
                    frame,
                    radius,
                    from: w[0],
                    to: w[1],
                })
                .collect()
        }
        (
            EdgeCurve::Nurbs(nurbs),
            Motion::Turn {
                origin, direction, ..
            },
        ) => {
            let (from, to) = nurbs.domain();
            // The curve with its `u` from zero, as the searches take it.
            let track = Curve::Nurbs(NurbsCurve::new(nurbs.clone())?);
            let track = meet::PlacedCurve {
                curve: &track,
                isometry: Rigid::IDENTITY,
            };
            let ends = [from, to].map(|u| nurbs.point(u));
            // A crossing within the tolerance of an end is that end's.
            let cuts = meet::line_hits(&track, (0., to - from), origin, direction, tolerance)
                .into_iter()
                .map(|hit| from + hit.u)
                .filter(|&u| {
                    let p = nurbs.point(u);
                    ends.iter().all(|&end| (p - end).length() > tolerance)
                })
                .collect::<Vec<_>>();
            match cuts.is_empty() {
                true => vec![EdgeCurve::Nurbs(nurbs)],
                false => std::iter::once(from)
                    .chain(cuts)
                    .chain([to])
                    .collect::<Vec<_>>()
                    .windows(2)
                    .map(|w| Ok(EdgeCurve::Nurbs(nurbs.segment(w[0], w[1])?)))
                    .collect::<Result<_, OpError>>()?,
            }
        }
        (curve, _) => vec![curve],
    };
    pieces
        .into_iter()
        .map(|piece| {
            let surface = swept_surface(&piece.nurbs()?, motion)?;
            let (v0, v1) = surface.v_knots().domain();
            sheet_on(&surface, [v0, v1], tolerance)
        })
        .collect()
}

/// The angles from `frame`'s x axis of the points of the circle of `radius` about its origin in
/// its x and y plane that are on the axis through `origin` along unit `direction`, within
/// `tolerance`, and how the axis lies against the circle.
fn axis_crossings(
    frame: Rigid<Isometry3>,
    radius: f64,
    (origin, direction): (Point3, Vector3),
    tolerance: f64,
) -> (Vec<f64>, AxisPlace) {
    let o = frame.inverse_transform_point(origin);
    let d = frame.inverse_transform_vector(direction);
    let flat = Vector2::new(d.x, d.y);
    let angle_of = |p: Vector2| golf_spaces::real::atan2(p.y, p.x);
    // Across the plane, the axis meets it at one point; it also passes within the tolerance of
    // the circle where its line in the plane meets the circle at a height within the tolerance.
    if d.z.abs() * radius > tolerance {
        let p = o - d * (o.z / d.z);
        let p = Vector2::new(p.x, p.y);
        let mut found = Vec::new();
        if (p.length() - radius).abs() <= tolerance {
            found.push(p);
        }
        if let Some(unit) = flat.try_normalize_over(f64::MIN_POSITIVE) {
            let flat_o = Vector2::new(o.x, o.y);
            let foot = flat_o - unit * flat_o.dot(unit);
            let away = foot.length();
            if away < radius {
                let half = (radius * radius - away * away).sqrt();
                for q in [foot + unit * half, foot - unit * half] {
                    let height = o.z + d.z * (q - flat_o).dot(flat) / flat.length_squared();
                    if height.abs() <= tolerance
                        && found
                            .iter()
                            .all(|f: &Vector2| (*f - q).length() > tolerance)
                    {
                        found.push(q);
                    }
                }
            }
        }
        return (found.into_iter().map(angle_of).collect(), AxisPlace::Across);
    }
    // Off the plane, by the height of its point nearest the circle's centre.
    let nearest = o - d * o.dot(d);
    if nearest.z.abs() > tolerance {
        return (Vec::new(), AxisPlace::Across);
    }
    // In the plane, the axis meets the circle where the line does.
    let Some(unit) = flat.try_normalize_over(f64::MIN_POSITIVE) else {
        return (Vec::new(), AxisPlace::Across);
    };
    let o = Vector2::new(o.x, o.y);
    let foot = o - unit * o.dot(unit);
    let away = foot.length();
    let place = match away <= tolerance {
        true => AxisPlace::ThroughCentre,
        false => AxisPlace::InPlane,
    };
    if away > radius + tolerance {
        return (Vec::new(), place);
    }
    let found = match radius - away <= tolerance {
        true => vec![angle_of(foot)],
        false => {
            let half = (radius * radius - away * away).sqrt();
            vec![angle_of(foot + unit * half), angle_of(foot - unit * half)]
        }
    };
    (found, place)
}

/// How a turn's axis lies against a circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisPlace {
    /// Not in the circle's plane.
    Across,
    /// In its plane, off its centre.
    InPlane,
    /// In its plane, through its centre.
    ThroughCentre,
}

/// The turn about the line through `origin` along unit `direction` by `angle`, as a placement.
pub(super) fn turn(
    origin: Point3,
    direction: Vector3,
    angle: f64,
) -> Result<Rigid<Isometry3>, OpError> {
    let rotation = Rotation3::from_axis_angle(direction, angle);
    Ok(Rigid::new(Isometry3::from_parts(
        origin - rotation * origin,
        rotation,
    ))?)
}

/// The solid a planar face sweeps turned about an axis that is neither in its plane nor along its
/// normal. `loops` are the face's outer loop then its holes in the coordinates of `plane`, whose z
/// axis is the face's normal; `direction` is a unit vector and `angle` positive, at most a whole
/// turn.
///
/// Points of the plane on the line where it meets the plane through the axis and the normal move
/// along the plane; on either side of it they move off the plane to that side, so the face is cut
/// there. Each half is swept in equal steps of at most a quarter turn: each step's solid is bounded
/// by the half where the step starts and ends and by the surfaces its curves sweep. The steps and
/// the halves are fused, so that where a large turn sweeps back through itself the solid is the
/// space it passes through.
pub(super) fn face_solid(
    loops: &[Vec<Seg>],
    plane: Rigid<Isometry3>,
    (origin, direction, angle): (Point3, Vector3, f64),
    tolerance: f64,
) -> Result<Part, OpError> {
    let normal = plane.rotation() * Vector3::Z;
    let across = plane.inverse_transform_vector(normal.cross(direction));
    let across = Vector2::new(across.x, across.y)
        .try_normalize_over(f64::MIN_POSITIVE)
        .ok_or(OpError::Invalid(
            "a turn about the face's normal leaves its plane",
        ))?;
    let at = plane.inverse_transform_point(origin);
    let at = Point2::new(at.x, at.y);
    let region = planar::region(loops, tolerance)?.ok_or(OpError::Invalid("a face of no area"))?;
    let halves = halves(&region, loops, at, across, tolerance)?;
    let count = (angle / FRAC_PI_2).ceil().max(1.);
    let step = angle / count;
    let mut solids = Vec::new();
    for half in &halves {
        let segs = std::iter::once(&half.outer)
            .chain(&half.holes)
            .map(|wire| {
                Ok(Seg::joined(
                    wire.curves
                        .iter()
                        .map(Seg::of)
                        .collect::<Result<_, OpError>>()?,
                ))
            })
            .collect::<Result<Vec<Vec<Seg>>, OpError>>()?;
        let segs = segs.into_iter().flatten().collect::<Vec<_>>();
        for k in 0..count as usize {
            let start = turn(origin, direction, k as f64 * step)?;
            let step_motion = Motion::Turn {
                origin,
                direction,
                angle: step,
            };
            let mut faces = Vec::new();
            for seg in &segs {
                match seg.lifted(plane)?.moved(start)? {
                    EdgeCurve::Line(ends) => {
                        faces.extend(super::line_sweep(ends, step_motion, tolerance)?);
                    }
                    curve => faces.extend(swept_sheets(curve, step_motion, tolerance)?),
                }
            }
            for at in [k, k + 1] {
                let placed = turn(origin, direction, at as f64 * step)?.compose(plane)?;
                faces.push(crate::sheets::face_from_region(half, placed.raw())?.0);
            }
            let keys = faces
                .iter()
                .flat_map(|sheet| sheet.faces().map(move |(face, _)| (sheet, face)))
                .collect::<Vec<_>>();
            let (solid, _) = crate::sheets::sew_solid(&keys, tolerance)?;
            solids.push((k, solid));
        }
    }
    // The halves of each step, which meet along the surface the cut sweeps, are fused first, then
    // the steps, which meet where one ends and the next starts.
    solids.sort_by_key(|(k, _)| *k);
    let mut solids = solids.into_iter().map(|(_, solid)| solid);
    let mut fused = solids.next().ok_or(OpError::Invalid("a face of no area"))?;
    for solid in solids {
        crate::boolean::boolean(&mut fused, &solid, BooleanOp::Fuse)?;
    }
    Ok(fused)
}

/// The parts of `region` on each side of the line through `at` across `across`, or the region
/// whole where the line does not cross it.
pub(super) fn halves(
    region: &Region,
    loops: &[Vec<Seg>],
    at: Point2,
    across: Vector2,
    tolerance: f64,
) -> Result<Vec<Region>, OpError> {
    let reach = loops
        .iter()
        .flatten()
        .flat_map(|seg| seg.extremes(across, tolerance))
        .map(|p| (p - at).dot(across))
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], s| {
            [lo.min(s), hi.max(s)]
        });
    if reach[0] >= -tolerance || reach[1] <= tolerance {
        return Ok(vec![region.clone()]);
    }
    let size = loops
        .iter()
        .flatten()
        .flat_map(|seg| {
            seg.extremes(across, tolerance)
                .into_iter()
                .chain(seg.extremes(across.perp(), tolerance))
        })
        .map(|p| (p - at).length())
        .fold(0., f64::max)
        * 2.;
    let along = across.perp();
    let mut halves = Vec::new();
    for side in [1., -1.] {
        let corners = [
            at - along * size,
            at + along * size,
            at + along * size + across * (size * side),
            at - along * size + across * (size * side),
        ];
        let segs = (0..4)
            .map(|i| Seg::Line([corners[i], corners[(i + 1) % 4]]))
            .collect::<Vec<_>>();
        let half = planar::region(&[segs], tolerance)?
            .ok_or(OpError::Invalid("a half plane of no area"))?;
        halves.extend(golf_sketch::combine(
            std::slice::from_ref(region),
            &[half],
            Combine::Intersect,
            tolerance,
        )?);
    }
    Ok(halves)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f64 = 1e-7;

    #[test]
    fn an_axis_all_but_in_a_circle_s_plane_meets_it_where_it_passes_the_circle() {
        // Along x, rising 1e-9 per unit, from a thousand back and a micron below the plane: it
        // crosses the plane by the unit circle, at y = 0.5.
        let direction = Vector3::new(1., 0., 1e-9).normalize();
        let origin = Point3::new(-1000., 0.5, -1e-6);
        let (found, place) = axis_crossings(Rigid::IDENTITY, 1., (origin, direction), TOLERANCE);
        assert_eq!(place, AxisPlace::InPlane);
        let mut found = found
            .iter()
            .map(|a| a.to_degrees().round())
            .collect::<Vec<_>>();
        found.sort_by(f64::total_cmp);
        assert_eq!(found, [30., 150.]);
    }

    #[test]
    fn an_axis_across_a_circle_s_plane_within_the_tolerance_of_it_where_it_passes_meets_it() {
        // Along x, rising 1.1e-7 per unit through (0, 0.5, 0): it crosses the plane inside the
        // circle, and passes it at (±√3/2, 0.5) at heights of ±0.95e-7.
        let direction = Vector3::new(1., 0., 1.1e-7).normalize();
        let origin = Point3::new(0., 0.5, 0.);
        let (found, place) = axis_crossings(Rigid::IDENTITY, 1., (origin, direction), TOLERANCE);
        assert_eq!(place, AxisPlace::Across);
        let mut found = found
            .iter()
            .map(|a| a.to_degrees().round())
            .collect::<Vec<_>>();
        found.sort_by(f64::total_cmp);
        assert_eq!(found, [30., 150.]);
    }

    #[test]
    fn an_axis_in_a_circle_s_plane_within_the_tolerance_of_touching_it_meets_it_once() {
        // Half a tolerance inside the unit circle: the half chord is about √(r · tolerance), far
        // more than the tolerance, but the axis is within the tolerance of the circle.
        let origin = Point3::new(0., 1. - TOLERANCE / 2., 0.);
        let (found, place) = axis_crossings(Rigid::IDENTITY, 1., (origin, Vector3::X), TOLERANCE);
        assert_eq!(place, AxisPlace::InPlane);
        assert_eq!(found.len(), 1);
    }
}
