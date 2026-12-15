/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The sheets a sinusoid, such as a helix, sweeps exactly. Moved along a vector, it sweeps an
//! extrusion of its projection across the vector; a circular helix moved along its axis or turned
//! about it sweeps a piece of its cylinder.

use std::f64::consts::PI;
use std::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Extrusion;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::Part;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;

use super::Motion;
use crate::OpError;

/// The sheets `wave`, placed by `place`, sweeps under `motion`, where they have an exact form: any
/// translation, and a turn about a circular helix's own axis to within `tolerance`. `None` for
/// other turns.
pub(super) fn swept_sheets(
    wave: &Sinusoid<Vector3>,
    place: Rigid<Isometry3>,
    motion: Motion,
    tolerance: f64,
) -> Result<Option<Vec<Part>>, OpError> {
    let helix = Helix::of(wave, place);
    let sheet = match motion {
        Motion::Translate(t) => match helix {
            // Moved by its part along the axis in place of `t`, each point moves less than
            // `tolerance` from where `t` moves it.
            Some(helix) if (t - helix.axis * t.dot(helix.axis)).length() <= tolerance => {
                helix.moved_along(t.dot(helix.axis), tolerance)?
            }
            _ => extruded(wave, place, t, tolerance)?,
        },
        Motion::Turn {
            origin,
            direction,
            angle,
        } => match helix.filter(|h| h.turn_displacement(origin, direction, angle) <= tolerance) {
            Some(helix) => helix.turned(direction, angle, tolerance)?,
            None => return Ok(None),
        },
    };
    Ok(Some(vec![sheet]))
}

/// The sheet `wave`, placed by `place`, sweeps moved along `t`: on the extrusion along `t` of its
/// projection across `t`, between the curve and the curve moved.
fn extruded(
    wave: &Sinusoid<Vector3>,
    place: Rigid<Isometry3>,
    t: Vector3,
    tolerance: f64,
) -> Result<Part, OpError> {
    let start = place * wave.point(Umm(0.));
    let (_, frame) = Plane::about(start, t, t.any_orthonormal_vector())?;
    let frame = Rigid::new(frame)?;
    // The curve in the frame: `c + d·u + a·cos ωu + b·sin ωu`, with z along `t`.
    let local = |v: Vector3| frame.inverse_transform_vector(place.rotation() * v);
    let c = frame.inverse_transform_point(place.translation());
    let [d, a, b] = [wave.d(), wave.a(), wave.b()].map(local);
    let (omega, span) = (wave.omega(), wave.span());
    let flat = |v: Vector3| Vector2::new(v.x, v.y);
    let section = Sinusoid::new(flat(d), flat(a), flat(b), omega, span)?;
    let surface = Extrusion::new(
        Curve::Sinusoid(section),
        Isometry2::from_translation(flat(c)),
    )?;
    // The curve in the extrusion's parameters: its `u`, and its height along `t` as `v`.
    let height = Sinusoid::new(
        Vector2::new(1., d.z),
        Vector2::new(0., a.z),
        Vector2::new(0., b.z),
        omega,
        span,
    )?;
    let (back, back_offset) = height.along(span, -1., span)?;
    let low = Vector2::new(0., c.z);
    let high = low + Vector2::new(0., t.length());
    let wave_pcurve = |curve: Sinusoid<Vector2>, at: Vector2| -> Result<Arc<Pcurve>, OpError> {
        Ok(Arc::new(Pcurve::new(
            Curve::Sinusoid(curve),
            Rigid::new(Isometry2::from_translation(at))?,
        )))
    };
    let on = |at: Vector2, u: f64| at + height.point(Umm(u));
    let boundary = vec![
        wave_pcurve(height, low)?,
        line_pcurve(on(low, span), on(high, span))?,
        wave_pcurve(back, high + back_offset)?,
        line_pcurve(on(high, 0.), on(low, 0.))?,
    ];
    let (sheet, _) = crate::sheets::face_on_surface(
        Placed::new(Surface::Extrusion(Box::new(surface)), frame),
        true,
        &[boundary],
        tolerance,
    )?;
    Ok(sheet)
}

/// The straight pcurve from `from` to `to`.
fn line_pcurve(from: Point2, to: Point2) -> Result<Arc<Pcurve>, OpError> {
    let (line, placement) = Line::between(&from, &to)?;
    Ok(Arc::new(Pcurve::new(
        Curve::Line(line),
        Rigid::new(placement)?,
    )))
}

/// A circular helix, or a circle, placed in the part.
struct Helix {
    /// The point of the axis level with the helix's start.
    centre: Point3,
    /// The unit direction the helix turns anticlockwise about.
    axis: Vector3,
    /// From the centre to the helix's start.
    start: Vector3,
    radius: f64,
    /// The angle the helix turns through about `axis`, and how far it rises along it, signed.
    turn: f64,
    rise: f64,
}

impl Helix {
    /// `wave` placed by `place`, where it is a circular helix or a circle: a sinusoid of constant
    /// speed that turns.
    fn of(wave: &Sinusoid<Vector3>, place: Rigid<Isometry3>) -> Option<Self> {
        wave.constant_speed()?;
        let (a, b) = (wave.a(), wave.b());
        if wave.omega() == 0. || a == Vector3::ZERO {
            return None;
        }
        // `a` and `b` are across each other and of one length, which is not zero.
        let axis = a.cross(b).normalize();
        Some(Self {
            centre: place.translation(),
            axis: place.rotation() * axis,
            start: place.rotation() * a,
            radius: a.length(),
            turn: wave.omega() * wave.span(),
            rise: wave.d().dot(axis) * wave.span(),
        })
    }

    /// A bound on how far a point of the helix moves differently turned `angle` about the line
    /// through `origin` along unit `direction` and turned about the helix's own axis.
    fn turn_displacement(&self, origin: Point3, direction: Vector3, angle: f64) -> f64 {
        // Each axis turned about the point of the other nearest the centre: the parallel axes
        // through that point and the centre move a point by at most twice their distance and the
        // sine of half the turn.
        let off = self.centre - origin;
        let offset = (off - direction * off.dot(direction)).length();
        let reach = offset + real::hypot(self.radius, self.rise);
        let axis = self.axis * self.axis.dot(direction).signum();
        super::turn_displacement(direction, axis, angle, reach)
            + 2. * offset * real::sin(angle.min(PI) / 2.)
    }

    /// The helix's cylinder about its axis pointing along `towards`, and the end of the helix in
    /// its parameters, whose start is at `u` and `v` zero.
    fn cylinder(&self, towards: Vector3) -> Result<(Placed<Surface>, Point2), OpError> {
        let side = self.axis.dot(towards).signum();
        let (cylinder, isometry) =
            Cylinder::about(self.centre, self.axis * side, self.start, self.radius)?;
        let end = Point2::new(self.radius * self.turn * side, self.rise * side);
        Ok((
            Placed::new(Surface::Cylinder(cylinder), Rigid::new(isometry)?),
            end,
        ))
    }

    /// The sheet the helix sweeps moved `along` its axis.
    fn moved_along(&self, along: f64, tolerance: f64) -> Result<Part, OpError> {
        let (cylinder, end) = self.cylinder(self.axis)?;
        band(cylinder, end, Vector2::new(0., along), tolerance)
    }

    /// The sheet the helix sweeps turned about unit `direction` by positive `angle`, at most a
    /// whole turn: the whole band of the cylinder between its ends' heights for a whole turn.
    fn turned(&self, direction: Vector3, angle: f64, tolerance: f64) -> Result<Part, OpError> {
        let (cylinder, end) = self.cylinder(direction)?;
        if angle >= TAU {
            let period = TAU * self.radius;
            let (sheet, _) = crate::sheets::face_on_domain(
                cylinder,
                true,
                [0., end.y.min(0.), period, end.y.max(0.)],
                tolerance,
            )?;
            return Ok(sheet);
        }
        band(
            cylinder,
            end,
            Vector2::new(self.radius * angle, 0.),
            tolerance,
        )
    }
}

/// The sheet on `cylinder` between the helix from its parameters' origin to `end` and the helix
/// moved by `by` in them.
fn band(
    cylinder: Placed<Surface>,
    end: Point2,
    by: Vector2,
    tolerance: f64,
) -> Result<Part, OpError> {
    let mut corners = [Point2::ZERO, end, end + by, by];
    // Anticlockwise in the parameters, so that the face is on the loop's left.
    if end.x * by.y - end.y * by.x < 0. {
        corners.reverse();
    }
    let boundary = (0..4)
        .map(|i| line_pcurve(corners[i], corners[(i + 1) % 4]))
        .collect::<Result<Vec<_>, _>>()?;
    let (sheet, _) = crate::sheets::face_on_surface(cylinder, true, &[boundary], tolerance)?;
    Ok(sheet)
}
