/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Threads of helicoid faces, with the cylinders or cones about their axis that neighbour them.
//!
//! Every point of a helicoid keeps two values as it turns about the thread's axis: its distance
//! from the axis less the taper's growth from the frame's origin to its height ("reduced
//! radius"), and its height less the rise to its angle ("phase"), which repeats every lead. A
//! face's profile drawn in those two values is the thread's form, whatever angle the face starts
//! at, so the faces' profiles give the form, the starts and the diameters in closed form.

use std::collections::BTreeSet;
use std::f64::consts::PI;
use std::f64::consts::TAU;

use golf_bvh::Aabb;
use golf_core::geometry::Axis;
use golf_core::geometry::Curve;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::Part;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_threads::Hand;
use itertools::Itertools;

use super::Thread;
use super::ThreadKind;
use super::extent_along;
use super::naming::Measured;
use super::side_of;
use crate::AXIS_TOLERANCE;
use crate::FeatureError;
use crate::Skipped;
use crate::components::components;
use crate::neighbors_of;

/// A helicoid face, or a NURBS face that is one.
struct Flight {
    key: FaceKey,
    /// In the plane of distance from the placement's z and height along it, at its angle zero.
    profile: Pcurve,
    /// How far the profile rises along z for each radian it turns.
    rise: f64,
    /// How far the profile moves away from z for each radian it turns.
    drift: f64,
    placement: Rigid<Isometry3>,
    bounds: Aabb<Vector3>,
    /// The least and greatest of the profile's parameter over the face's loops.
    range: [f64; 2],
    tolerance: f64,
}

/// A cylinder or cone face.
struct Turned {
    key: FaceKey,
    placement: Rigid<Isometry3>,
    /// The radius at the surface's own z = 0.
    radius: f64,
    /// How much the radius grows for each unit along the surface's own z.
    slope: f64,
    bounds: Aabb<Vector3>,
    tolerance: f64,
}

enum Read {
    Flight(Flight),
    Turned(Turned),
}

/// The threads of `part` made of helicoid faces, each a set of neighbouring faces of one screw.
pub(super) fn threads(part: &Part, skipped: &mut Vec<Skipped>) -> Vec<Thread> {
    let of_kind = |helicoid: bool| {
        part.faces().filter(
            move |(_, face)| match face.surface_local().geometry.as_ref() {
                Surface::Helicoid(_) | Surface::Nurbs(_) => helicoid,
                Surface::Cylinder(_) | Surface::Cone(_) => !helicoid,
                _ => false,
            },
        )
    };
    let mut flights = Vec::new();
    for (key, face) in of_kind(true) {
        match read(part, key, face.tolerance()) {
            Ok(Some(Read::Flight(flight))) => flights.push(flight),
            Ok(_) => {}
            Err(skip) => skipped.push(skip.into()),
        }
    }
    if flights.is_empty() {
        return Vec::new();
    }
    let mut turned = Vec::new();
    for (key, face) in of_kind(false) {
        match read(part, key, face.tolerance()) {
            Ok(Some(Read::Turned(face))) => turned.push(face),
            Ok(_) => {}
            Err(skip) => skipped.push(skip.into()),
        }
    }
    let neighbors = neighbors_of(
        part,
        flights
            .iter()
            .map(|f| f.key)
            .chain(turned.iter().map(|t| t.key)),
        skipped,
    );
    let mut found = Vec::new();
    for (frame, members, bounds) in screws(&flights) {
        let fitting = turned
            .iter()
            .filter(|t| frame.holds_turned(t, &bounds.union(&t.bounds)))
            .collect_vec();
        let keys = members
            .iter()
            .map(|f| f.key)
            .chain(fitting.iter().map(|t| t.key))
            .collect::<BTreeSet<_>>();
        let links = keys
            .iter()
            .flat_map(|a| {
                neighbors
                    .get(a)
                    .into_iter()
                    .flatten()
                    .filter(|b| keys.contains(b))
                    .map(move |&b| (*a, b))
            })
            .collect_vec();
        for group in components(keys.iter().copied(), links) {
            let flights = members
                .iter()
                .copied()
                .filter(|f| group.binary_search(&f.key).is_ok())
                .collect_vec();
            let turned = fitting
                .iter()
                .copied()
                .filter(|t| group.binary_search(&t.key).is_ok())
                .collect_vec();
            if flights.is_empty() {
                continue;
            }
            match thread(part, &flights, &turned) {
                Ok(Some(thread)) => found.push(thread),
                Ok(None) => {}
                Err(skip) => skipped.push(skip.into()),
            }
        }
    }
    found
}

/// A helicoid, cylinder or cone face of `part`, or a NURBS face that is a helicoid; `None` for
/// other faces and a face with no loops.
fn read(
    part: &Part,
    key: FaceKey,
    tolerance: f64,
) -> Result<Option<Read>, (FaceKey, FeatureError)> {
    let fail = |error: FeatureError| (key, error);
    let query = part.face(key).map_err(|e| fail(e.into()))?;
    let surface = query.surface().map_err(|e| fail(e.into()))?;
    let placement = surface.isometry;
    let bounds = || {
        query
            .bounds()
            .map(golf_core::geometry::typed::Bounds::raw)
            .map_err(|e| fail(e.into()))
    };
    let turned = |radius: f64, slope: f64| {
        Ok(Some(Read::Turned(Turned {
            key,
            placement,
            radius,
            slope,
            bounds: bounds()?,
            tolerance,
        })))
    };
    let geometry: &Surface = surface.geometry;
    match geometry {
        Surface::Helicoid(helicoid) => {
            let Some((lo, hi)) = query.parameter_box().map_err(|e| fail(e.into()))? else {
                return Ok(None);
            };
            Ok(Some(Read::Flight(Flight {
                key,
                profile: helicoid.profile().clone(),
                rise: helicoid.rise(),
                drift: helicoid.drift(),
                placement,
                bounds: bounds()?,
                range: [lo.y, hi.y],
                tolerance,
            })))
        }
        Surface::Nurbs(nurbs) => {
            let Some(box_) = query.parameter_box().map_err(|e| fail(e.into()))? else {
                return Ok(None);
            };
            let edges = part
                .face_record(key)
                .map_err(|e| fail(e.into()))?
                .edges_uncached()
                .into_iter()
                .map(|edge| part.edge_record(edge).map(|e| e.tolerance()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| fail(e.into()))?;
            let bound = edges.into_iter().fold(tolerance, f64::max);
            let Some(screw) = super::screw::screw(nurbs, placement, box_, bound) else {
                return Ok(None);
            };
            Ok(Some(Read::Flight(Flight {
                key,
                profile: screw.profile,
                rise: screw.rise,
                drift: 0.,
                placement: screw.placement,
                bounds: bounds()?,
                range: [0., screw.length],
                tolerance: bound,
            })))
        }
        Surface::Cylinder(cylinder) => turned(cylinder.radius(), 0.),
        Surface::Cone(cone) => turned(cone.radius(), cone.slope()),
        _ => Ok(None),
    }
}

/// The helicoid faces about one axis with one rise and one taper, with the frame of the first and
/// the box round them all.
fn screws(flights: &[Flight]) -> Vec<(Frame, Vec<&Flight>, Aabb<Vector3>)> {
    let mut screws: Vec<(Frame, Vec<&Flight>, Aabb<Vector3>)> = Vec::new();
    for flight in flights {
        match screws
            .iter_mut()
            .find(|(frame, _, bounds)| frame.holds(flight, &bounds.union(&flight.bounds)))
        {
            Some((_, members, bounds)) => {
                members.push(flight);
                *bounds = bounds.union(&flight.bounds);
            }
            None => screws.push((Frame::of(flight), vec![flight], flight.bounds)),
        }
    }
    screws
}

/// A thread's axis, with a direction square to it that angles about the axis are measured from,
/// and how its helicoids rise and widen as they turn.
struct Frame {
    axis: Axis,
    x: Vector3,
    y: Vector3,
    /// How far the thread rises along the axis for each radian it turns: positive for a
    /// right-handed thread.
    rise: f64,
    /// How much the thread's radius grows for each unit along the axis; not negative.
    slope: f64,
    /// The first helicoid's tolerance.
    tolerance: f64,
}

/// Where a face's placement puts its own frame in a thread's [`Frame`].
struct Place {
    /// 1 where the face's z is the thread's axis's direction, -1 where it is the opposite.
    sense: f64,
    /// How far along the axis the face's origin is.
    at: f64,
    /// The angle of the face's x about the axis.
    angle: f64,
}

impl Frame {
    /// The frame of `flight`'s own axis, turned where needed so that the thread does not narrow
    /// along it.
    fn of(flight: &Flight) -> Self {
        let placement = flight.placement;
        let rise = flight.rise;
        let ratio = flight.drift / rise;
        let axis = Axis::Z.moved(placement);
        let (axis, sense) = match ratio < 0. {
            true => (axis.reversed(), -1.),
            false => (axis, 1.),
        };
        let x = placement.transform_vector(Vector3::X);
        Frame {
            axis,
            x,
            y: axis.direction().cross(x),
            rise,
            slope: ratio * sense,
            tolerance: flight.tolerance,
        }
    }

    fn place(&self, placement: Rigid<Isometry3>) -> Place {
        let z = placement.transform_vector(Vector3::Z);
        let x = placement.transform_vector(Vector3::X);
        Place {
            sense: if z.dot(self.axis.direction()) < 0. {
                -1.
            } else {
                1.
            },
            at: self
                .axis
                .position_of(placement.transform_point(Point3::ZERO)),
            angle: real::atan2(x.dot(self.y), x.dot(self.x)),
        }
    }

    /// Whether `flight` is about the axis, and rises and widens as the thread does within the two
    /// faces' tolerances over the length `bounds` spans along the axis.
    fn holds(&self, flight: &Flight, bounds: &Aabb<Vector3>) -> bool {
        let (from, to) = self.axis.span_over(bounds);
        let length = to - from;
        let tolerance = self.tolerance + flight.tolerance;
        self.axis
            .coaxial(&Axis::Z.moved(flight.placement), bounds, AXIS_TOLERANCE)
            // Over `length` the helices turn `length / rise` radians.
            && (flight.rise - self.rise).abs() * length <= tolerance * self.rise.abs()
            && (self.place(flight.placement).sense * flight.drift / flight.rise - self.slope).abs()
                * length
                <= tolerance
    }

    /// Whether `turned` is about the axis and widens along it as the thread does, within the two
    /// faces' tolerances over the length `bounds` spans along the axis.
    fn holds_turned(&self, turned: &Turned, bounds: &Aabb<Vector3>) -> bool {
        let (from, to) = self.axis.span_over(bounds);
        self.axis
            .coaxial(&Axis::Z.moved(turned.placement), bounds, AXIS_TOLERANCE)
            && (self.place(turned.placement).sense * turned.slope - self.slope).abs() * (to - from)
                <= self.tolerance + turned.tolerance
    }
}

/// A helicoid face's profile in its thread's frame.
struct Section<'f> {
    flight: &'f Flight,
    place: Place,
    rise: f64,
    slope: f64,
}

impl Section<'_> {
    /// A profile point, as distance from the face's axis and height along it at the face's angle
    /// zero, as reduced radius and phase.
    fn reduced(&self, p: Point2) -> Point2 {
        let z = self.place.at + self.place.sense * p.y;
        Point2::new(p.x - self.slope * z, z - self.rise * self.place.angle)
    }

    /// The least and greatest reduced radius over the face, where its profile is a line or an
    /// arc.
    fn reach(&self) -> Option<(f64, f64)> {
        let across = Vector2::new(1., -self.slope * self.place.sense);
        let (lo, hi) = linear_range(&self.flight.profile, self.flight.range, across)?;
        let shift = self.slope * self.place.at;
        Some((lo - shift, hi - shift))
    }

    /// The ends of the face's profile, where it is a line.
    fn line(&self) -> Option<[Point2; 2]> {
        let profile = &self.flight.profile;
        matches!(profile.curve(), Curve::Line(_))
            .then(|| self.flight.range.map(|v| profile.point(Umm(v)).0))
    }
}

/// The least and greatest of `across · p` over the points `p` of `profile` from `from` to `to`,
/// where it is a line or a circle.
fn linear_range(profile: &Pcurve, [from, to]: [f64; 2], across: Vector2) -> Option<(f64, f64)> {
    let at = |v: f64| across.dot(profile.point(Umm(v)).0);
    let ends = [at(from), at(to)];
    match profile.curve() {
        Curve::Line(_) => ends.into_iter().minmax().into_option(),
        Curve::Circle(circle) => {
            let placement = profile.isometry();
            let centre = placement * Point2::ZERO;
            let x = placement * Point2::X - centre;
            let y = placement * Point2::Y - centre;
            // `across` is greatest at this angle from the circle's first axis, and least opposite.
            let peak = real::atan2(across.dot(y), across.dot(x));
            let inside = [peak, peak + PI].into_iter().filter_map(|angle| {
                let u = circle.arc().signum() * angle * circle.radius() + profile.origin();
                let u = from + (u - from).rem_euclid(circle.period());
                (u <= to).then(|| at(u))
            });
            ends.into_iter().chain(inside).minmax().into_option()
        }
        _ => None,
    }
}

/// A straight flank: whether its material is below it along the axis, and its ends as reduced
/// radius and phase.
struct Flank {
    up: bool,
    ends: [Point2; 2],
}

/// A flank's line through the thread: its phase at the middle reduced radius, from 0 to the lead,
/// and how fast the phase changes with the reduced radius.
#[derive(Clone, Copy)]
struct Line {
    up: bool,
    phase: f64,
    slope: f64,
}

/// The thread of `flights` and `turned`, a set of neighbouring faces of one screw; `None` where
/// its diameters or its side cannot be told.
fn thread(
    part: &Part,
    flights: &[&Flight],
    turned: &[&Turned],
) -> Result<Option<Thread>, (FaceKey, FeatureError)> {
    let first = flights[0];
    let frame = Frame::of(first);
    let tolerance = flights
        .iter()
        .map(|f| f.tolerance)
        .chain(turned.iter().map(|t| t.tolerance))
        .fold(0., f64::max);
    let lead = TAU * frame.rise.abs();
    let sections = flights
        .iter()
        .map(|&flight| Section {
            flight,
            place: frame.place(flight.placement),
            rise: frame.rise,
            slope: frame.slope,
        })
        .collect_vec();
    let radii = turned
        .iter()
        .map(|t| t.radius - frame.slope * frame.place(t.placement).at)
        .collect_vec();
    let reaches = sections.iter().map(Section::reach).collect_vec();
    let outer = extreme(
        radii.iter().copied().reduce(f64::max),
        reaches.iter().flatten().map(|r| r.1).reduce(f64::max),
        |f, t| f > t + tolerance,
    );
    let inner = extreme(
        radii.iter().copied().reduce(f64::min),
        reaches.iter().flatten().map(|r| r.0).reduce(f64::min),
        |f, t| f < t - tolerance,
    );
    let (Some(outer), Some(inner)) = (outer, inner) else {
        return Ok(None);
    };
    let near = |a: f64, b: f64| (a - b).abs() <= tolerance;
    let mut major_faces = Vec::new();
    let mut minor_faces = Vec::new();
    let mut flanks = Vec::new();
    for (face, &radius) in turned.iter().zip(&radii) {
        if near(radius, outer) {
            major_faces.push(face.key);
        } else if near(radius, inner) {
            minor_faces.push(face.key);
        }
    }
    let mut straight = Vec::new();
    for (section, reach) in sections.iter().zip(&reaches) {
        let key = section.flight.key;
        if let Some(ends) = section.line() {
            flanks.push(key);
            straight.push((section, ends));
            continue;
        }
        match reach.map(|(lo, hi)| (near(hi, outer), near(lo, inner))) {
            Some((true, false)) => major_faces.push(key),
            Some((false, true)) => minor_faces.push(key),
            _ => flanks.push(key),
        }
    }
    let axis_keys = major_faces.iter().chain(&minor_faces).chain(&flanks);
    let Some(side) = side_of(part, &frame.axis, axis_keys.copied())? else {
        return Ok(None);
    };
    let Some((from, to)) = extent_along(part, &frame.axis, flights.iter().map(|f| f.key))? else {
        return Ok(None);
    };
    let straight = straight
        .into_iter()
        .map(|(section, ends)| {
            let up = facing_up(part, section.flight.key, &frame)?;
            Ok(up.map(|up| {
                (
                    Flank {
                        up,
                        ends: ends.map(|p| section.reduced(p)),
                    },
                    ends,
                )
            }))
        })
        .collect::<Result<Vec<_>, (FaceKey, FeatureError)>>()?;
    let lines = Lines {
        flanks: straight.iter().flatten().map(|(flank, _)| flank).collect(),
        middle: (outer + inner) / 2.,
        depth: outer - inner,
        lead,
        tolerance,
    };
    let starts = lines.starts();
    let pitch = starts.map(|n| lead / f64::from(n));
    let pitch_radius = pitch.and_then(|pitch| lines.pitch_radius(pitch, inner, outer));
    let form = flank_angle(straight.iter().flatten().map(|(_, ends)| *ends), tolerance);
    let grow = |radius: f64| 2. * (radius + frame.slope * from);
    let hand = match frame.rise > 0. {
        true => Hand::Right,
        false => Hand::Left,
    };
    let taper = 2. * frame.slope;
    let length = to - from;
    let designation = match (starts, pitch, form) {
        (Some(starts), Some(pitch), Some((flank_angle, angle_tolerance))) => Measured {
            side,
            hand,
            starts,
            pitch,
            flank_angle,
            angle_tolerance,
            taper,
            length,
            major: grow(outer),
            minor: grow(inner),
            pitch_diameter: pitch_radius.map(grow),
            tolerance,
        }
        .designation(),
        _ => None,
    };
    let origin = frame.axis.origin() + frame.axis.direction() * from;
    let axis = Axis::new(origin, frame.axis.direction()).map_err(|e| (first.key, e.into()))?;
    major_faces.sort();
    minor_faces.sort();
    flanks.sort();
    Ok(Some(Thread {
        kind: ThreadKind::Modelled,
        axis,
        major_diameter: grow(outer),
        minor_diameter: grow(inner),
        pitch_diameter: pitch_radius.map(grow),
        major_faces,
        minor_faces,
        flanks,
        side,
        hand: Some(hand),
        pitch,
        starts,
        flank_angle: form.map(|(angle, _)| angle),
        taper,
        length,
        designation,
        record: None,
    }))
}

/// The cylinders' and cones' extreme reduced radius, which is exact, or the helicoids' where it
/// goes `past` it.
fn extreme(
    turned: Option<f64>,
    flights: Option<f64>,
    past: impl Fn(f64, f64) -> bool,
) -> Option<f64> {
    match (turned, flights) {
        (Some(t), Some(f)) if past(f, t) => Some(f),
        (Some(t), _) => Some(t),
        (None, f) => f,
    }
}

/// Whether the material is below the face along the axis, from its outward normal at a point
/// inside it; `None` where the normal there is square to the axis.
fn facing_up(
    part: &Part,
    key: FaceKey,
    frame: &Frame,
) -> Result<Option<bool>, (FaceKey, FeatureError)> {
    let query = part.face(key).map_err(|e| (key, e.into()))?;
    let (uv, _) = query
        .point_inside()
        .map_err(|e| (key, e.into()))?
        .ok_or((key, FeatureError::NoPointInside))?;
    let Some(normal) = query.normal(uv).map_err(|e| (key, e.into()))? else {
        return Ok(None);
    };
    // Both are unit vectors: their product has the rounding of a sum of three terms of 1.
    let along = normal.raw().dot(frame.axis.direction());
    Ok((along.abs() > rounding::over(3, 1.)).then_some(along > 0.))
}

/// The angle between the flanks, where every straight flank, by its true profile's `ends`, makes
/// one angle with the axis within `tolerance` over its length, and the tolerance of that angle.
fn flank_angle(flanks: impl Iterator<Item = [Point2; 2]>, tolerance: f64) -> Option<(f64, f64)> {
    let angles = flanks
        .map(|[a, b]| {
            let d = b - a;
            // From the line square to the axis, whichever way the flank leans.
            (real::atan2(d.y.abs(), d.x.abs()), tolerance / d.length())
        })
        .collect_vec();
    let &(first, slack) = angles.first()?;
    let widest = angles.iter().map(|a| a.1).fold(slack, f64::max);
    angles
        .iter()
        .all(|&(angle, own)| (angle - first).abs() <= own + slack)
        .then_some((2. * first, 2. * widest))
}

/// A thread's straight flanks, and the thread's measures they are read with.
struct Lines<'a> {
    flanks: Vec<&'a Flank>,
    /// The reduced radius halfway between the crests and the roots.
    middle: f64,
    /// The reduced radius between the crests and the roots.
    depth: f64,
    lead: f64,
    tolerance: f64,
}

impl Lines<'_> {
    /// The flanks' surfaces: one line for each set of flanks on one surface, in the order of
    /// their first flanks.
    fn surfaces(&self) -> Vec<Line> {
        let mut surfaces: Vec<Line> = Vec::new();
        for flank in &self.flanks {
            let [a, b] = flank.ends;
            let run = b.x - a.x;
            // A line along the axis in these values is a cylinder or cone's, and gives no flank.
            if run.abs() <= self.tolerance {
                continue;
            }
            let slope = (b.y - a.y) / run;
            let line = Line {
                up: flank.up,
                phase: (a.y + slope * (self.middle - a.x)).rem_euclid(self.lead),
                slope,
            };
            if !surfaces.iter().any(|s| self.same(s, &line, false)) {
                surfaces.push(line);
            }
        }
        surfaces
    }

    /// Whether two lines face the same way and lean alike, and, unless `lean_only`, are one.
    fn same(&self, a: &Line, b: &Line, lean_only: bool) -> bool {
        let apart = (a.phase - b.phase).rem_euclid(self.lead);
        a.up == b.up
            && (a.slope - b.slope).abs() * self.depth <= self.tolerance
            && (lean_only || apart.min(self.lead - apart) <= self.tolerance)
    }

    /// The number of starts: how many surfaces of each lean there are in a lead, where every lean
    /// has as many, a lead apart divided evenly.
    fn starts(&self) -> Option<u32> {
        let leans =
            self.surfaces()
                .into_iter()
                .fold(Vec::<(Line, Vec<f64>)>::new(), |mut leans, line| {
                    match leans
                        .iter_mut()
                        .find(|(first, _)| self.same(first, &line, true))
                    {
                        Some((_, phases)) => phases.push(line.phase),
                        None => leans.push((line, vec![line.phase])),
                    }
                    leans
                });
        let count = leans.first()?.1.len();
        let step = self.lead / count as f64;
        let even = leans.into_iter().all(|(_, mut phases)| {
            phases.sort_by(f64::total_cmp);
            // The gap from each phase to the next, round the lead; a lone phase's is the lead.
            phases.len() == count
                && phases.iter().circular_tuple_windows().all(|(a, b)| {
                    (self.lead - (a - b).rem_euclid(self.lead) - step).abs() <= self.tolerance
                })
        });
        even.then(|| u32::try_from(count).ok()).flatten()
    }

    /// The reduced radius between `inner` and `outer` at which the material between a flank
    /// facing down and the next facing up is half of `pitch` long along the axis.
    fn pitch_radius(&self, pitch: f64, inner: f64, outer: f64) -> Option<f64> {
        let surfaces = self.surfaces();
        let up = surfaces.iter().find(|s| s.up)?;
        let down = surfaces.iter().find(|s| !s.up)?;
        let change = up.slope - down.slope;
        if change.abs() * self.depth <= self.tolerance {
            return None;
        }
        let short = up.phase - down.phase - pitch / 2.;
        let short = short - pitch * (short / pitch).round();
        let radius = self.middle - short / change;
        (inner - self.tolerance <= radius && radius <= outer + self.tolerance).then_some(radius)
    }
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Circle;

    use super::*;

    /// Rounding allowance for coordinates of a few mm on a unit circle.
    const ROUNDING: f64 = 1e-12;

    /// The arc from `start` through `middle` to `end`, as a profile from 0 to its span.
    fn arc(start: (f64, f64), middle: (f64, f64), end: (f64, f64)) -> (Pcurve, [f64; 2]) {
        let [start, middle, end] = [start, middle, end].map(|(x, y)| Point2::new(x, y));
        let (circle, placed) = Circle::through(&start, &middle, &end).expect("an arc");
        let span = circle.span();
        let profile = Pcurve::new(Curve::Circle(circle), Rigid::new(placed).expect("rigid"));
        (profile, [0., span])
    }

    #[test]
    fn an_arc_reaches_furthest_inside_or_at_an_end() {
        // Halves of the unit circle about (5, 0), either way round, and a quarter.
        for (start, middle, end, across, expected) in [
            ((5., -1.), (6., 0.), (5., 1.), (1., 0.), (5., 6.)),
            ((5., 1.), (6., 0.), (5., -1.), (1., 0.), (5., 6.)),
            ((5., -1.), (4., 0.), (5., 1.), (1., 0.), (4., 5.)),
            ((5., -1.), (6., 0.), (5., 1.), (0., 1.), (-1., 1.)),
            (
                (6., 0.),
                (5. + 0.5_f64.sqrt(), 0.5_f64.sqrt()),
                (5., 1.),
                (1., 0.),
                (5., 6.),
            ),
        ] {
            let (profile, range) = arc(start, middle, end);
            let (lo, hi) = linear_range(&profile, range, Vector2::new(across.0, across.1))
                .expect("an arc's range");
            assert!(
                (lo - expected.0).abs() <= ROUNDING && (hi - expected.1).abs() <= ROUNDING,
                "{start:?} {middle:?} {end:?} along {across:?}: {lo}, {hi}"
            );
        }
    }
}
