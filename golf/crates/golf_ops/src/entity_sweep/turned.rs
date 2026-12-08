/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The exact surfaces lines and arcs sweep under a turn or a translation, as NURBS: the curve's
//! control net carried along each control point's arc or line, which moves every point of the
//! curve as the motion does. With them, the solid a planar face sweeps about an axis neither in
//! its plane nor along its normal.

use std::f64::consts::FRAC_PI_2;
use std::f64::consts::PI;
use std::f64::consts::TAU;

use golf_core::geometry::Curve;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::nurbs::Homogeneous;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::NurbsCurve;
use golf_core::nurbs::NurbsSurface;
use golf_core::part::EdgeKey;
use golf_core::part::Part;
use golf_sketch::Combine;
use golf_sketch::Region;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

use super::Motion;
use super::planar;
use super::planar::Seg;
use crate::BooleanOp;
use crate::OpError;

/// A line or arc edge in the part's frame.
#[derive(Clone, Copy, Debug)]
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
}

impl EdgeCurve {
    /// The edge from its start to its end; `Unsupported` where it is not a line or an arc.
    pub(super) fn of(part: &Part, edge: EdgeKey) -> Result<Self, OpError> {
        let record = part.edge_record(edge)?;
        let place = super::placement(part, crate::solids::edge_owner(part, edge)?)?;
        let unsupported = OpError::Unsupported("sweeping an edge that is not a line or an arc");
        let (curve, isometry) = record.curve_local().as_free().ok_or(unsupported.clone())?;
        let (from, to) = record.range();
        match curve.as_ref() {
            Curve::Line(_) => Ok(Self::Line(record.end_points_local().map(|p| place * p))),
            Curve::Circle(circle) => {
                let angle = |u: f64| circle.arc().signum() * u / circle.radius();
                Ok(Self::Arc {
                    frame: place.compose(isometry)?,
                    radius: circle.radius(),
                    from: angle(from.0),
                    to: angle(to.0),
                })
            }
            _ => Err(unsupported),
        }
    }

    /// The curve as a NURBS curve, from its start to its end.
    pub(super) fn nurbs(self) -> Result<NurbsCurve<Vector3>, OpError> {
        match self {
            Self::Line(ends) => Ok(NurbsCurve::new(
                KnotVector::bezier(1).map_err(GeometryError::from)?,
                ends.to_vec(),
                None,
            )
            .map_err(GeometryError::from)?),
            Self::Arc {
                frame,
                radius,
                from,
                to,
            } => {
                let axes = [Vector3::X, Vector3::Y].map(|v| frame.rotation() * v * radius);
                Ok(NurbsCurve::arc(
                    frame.translation(),
                    axes,
                    from,
                    to,
                    (to - from).abs() >= TAU,
                )
                .map_err(GeometryError::from)?)
            }
        }
    }
}

/// The path a point follows under `motion` as a NURBS curve whose control points and weights
/// depend on the point only through an affine map, with the motion's knots: a line for a
/// translation, and for a turn an arc in quarter-turn pieces, a point on the axis staying put.
fn path(p: Point3, motion: Motion) -> Result<NurbsCurve<Vector3>, OpError> {
    match motion {
        Motion::Translate(t) => Ok(NurbsCurve::new(
            KnotVector::bezier(1).map_err(GeometryError::from)?,
            vec![p, p + t],
            None,
        )
        .map_err(GeometryError::from)?),
        Motion::Turn {
            origin,
            direction,
            angle,
        } => {
            let foot = origin + direction * (p - origin).dot(direction);
            let out = p - foot;
            Ok(
                NurbsCurve::arc(foot, [out, direction.cross(out)], 0., angle, angle >= TAU)
                    .map_err(GeometryError::from)?,
            )
        }
    }
}

/// The surface `curve` sweeps under `motion`: `u` the curve's, `v` the motion's, from 0 to the
/// number of the path's pieces.
pub(super) fn swept_surface(
    curve: &NurbsCurve<Vector3>,
    motion: Motion,
) -> Result<NurbsSurface, OpError> {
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
    Ok(
        NurbsSurface::from_homogeneous(curve.knots().clone(), v, net)
            .map_err(GeometryError::from)?,
    )
}

/// The sheet of the face on `surface` over its `u` and the `v` from `v[0]` to `v[1]`.
fn sheet_on(surface: &NurbsSurface, v: [f64; 2], tolerance: f64) -> Result<Part, OpError> {
    let (u0, u1) = surface.u_knots().domain();
    // Centred on the origin, so that the rounding of its points is that of its size.
    let (centred, translation) = surface
        .recentred()
        .map_err(golf_core::geometry::GeometryError::from)?;
    let placed = Placed::new(
        Surface::Nurbs(Box::new(golf_core::geometry::NurbsSurface::new(centred))),
        Rigid::new(golf_spaces::Isometry3::from_translation(-translation))?,
    );
    let (sheet, _) = crate::sheets::face_on_domain(placed, true, [u0, v[0], u1, v[1]], tolerance)?;
    Ok(sheet)
}

/// The sheets of the faces an edge sweeps under `motion`: one, or for an arc that a turn's axis
/// crosses, one for each piece between the crossings. An arc across an axis through its centre
/// turned more than half a turn is refused: its pieces would cover one sphere twice.
pub(super) fn swept_sheets(
    curve: EdgeCurve,
    motion: Motion,
    tolerance: f64,
) -> Result<Vec<Part>, OpError> {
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
            at.sort_by(|a, b| ((a - from) * (to - from)).total_cmp(&((b - from) * (to - from))));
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
        _ => vec![curve],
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
fn turn(origin: Point3, direction: Vector3, angle: f64) -> Result<Rigid<Isometry3>, OpError> {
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
        let segs = segs.iter().flatten().copied().collect::<Vec<_>>();
        for k in 0..count as usize {
            let start = turn(origin, direction, k as f64 * step)?;
            let step_motion = Motion::Turn {
                origin,
                direction,
                angle: step,
            };
            let mut faces = Vec::new();
            for seg in &segs {
                match seg.lifted(plane)? {
                    EdgeCurve::Line(ends) => faces.extend(super::line_sweep(
                        ends.map(|p| start * p),
                        step_motion,
                        tolerance,
                    )?),
                    EdgeCurve::Arc {
                        frame,
                        radius,
                        from,
                        to,
                    } => faces.extend(swept_sheets(
                        EdgeCurve::Arc {
                            frame: start.compose(frame)?,
                            radius,
                            from,
                            to,
                        },
                        step_motion,
                        tolerance,
                    )?),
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
        .flat_map(|seg| seg.extremes(across))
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
            seg.extremes(across)
                .into_iter()
                .chain(seg.extremes(across.perp()))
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
