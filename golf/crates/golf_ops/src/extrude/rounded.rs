/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The tapered extrusion whose sides, where they move apart at a corner, are joined by a cone with
//! its apex at the corner.

use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::GeometryError;
use golf_core::geometry::HermiteFrame;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_core::geometry::isometry_from_axes;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Batch;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::OpError;
use crate::cap;
use crate::cap::Cap;
use crate::cap::Coedge;
use crate::cap::EdgeKey;
use crate::cap::VertexKey;
use crate::check::Empty;
use crate::check::checked;
use crate::orient;

type FaceKey = golf_core::part::BatchRef<golf_core::geometry::Face>;

/// Newton steps finding where two moved curves of a loop meet.
const MEET_STEPS: usize = 32;
/// How far apart, as a share of the base tolerance, two moved curves may be where they are taken
/// to meet: a quarter, which leaves the rest of the tolerance for the fit of an edge through such
/// points.
const MEET_SHARE: f64 = 0.25;
/// The most points along a curve a sweep's frame is drawn through, halving the pieces between them
/// until their bounds show the frame is regular.
const MOST_FRAME_SAMPLES: usize = 4096;

/// The region extruded `distance` along the plane's normal with its sides turned in by `angle`
/// radians, out where negative; each corner the sides move apart at is a cone about the normal
/// with its apex at the corner. A line's side is a plane, an arc's a cone, and any other curve's the
/// sweep of a straight line along it, square to it, leaning by `angle`.
///
/// # Errors
///
/// [`OpError::Geometry`] when `plane` is not a rigid transform. [`OpError::Invalid`] when
/// `distance` is zero or not finite, or `angle` is not within a quarter turn. [`OpError::Invalid`]
/// also when a loop is open, loops cross or touch, a hole is misplaced, or the taper closes a side,
/// folds a curve's side, or meets itself before the top. [`OpError::Unsupported`] for a curve other
/// than a line or an arc whose curvature jumps, or that closes a loop on its own.
/// [`OpError::Context`] holding the issue, or [`OpError::NotPositive`], when the result fails its
/// check. Other errors when the result cannot be built.
pub fn extrude_tapered_rounded(
    region: &Region,
    plane: &Isometry<3>,
    distance: f64,
    angle: f64,
) -> Result<(Part, OperationRecord), OpError> {
    checked(
        build(region, golf_spaces::Rigid::new(*plane)?, distance, angle)?,
        Empty::Refused,
    )
}

/// Whether a taper of `angle` radians moves the sides of `region` apart at a corner of its loops,
/// so that [`extrude_tapered_rounded`] puts a cone there.
pub fn taper_opens_corners(region: &Region, angle: f64) -> bool {
    if angle == 0. {
        return false;
    }
    let out = -angle.signum();
    let region = super::profile::merged(region);
    loops(&region).any(|wire| corners(wire).iter().any(|c| !c.smooth && c.turn * out > 0.))
}

fn loops(region: &Region) -> impl Iterator<Item = &Wire> {
    std::iter::once(&region.outer).chain(&region.holes)
}

/// The unit directions the wire runs in at the start and end of curve `c`.
fn headings(c: &WireCurve) -> [Vector2; 2] {
    let (from, to) = c.pcurve.domain();
    let [start, end] = [from, to].map(|u| c.pcurve.tangent(u).normalize());
    match c.reversed {
        false => [start, end],
        true => [-end, -start],
    }
}

/// Where a wire runs from one curve on to the next.
#[derive(Clone, Copy, Debug)]
struct Corner {
    at: Point2,
    /// The angle the wire turns by, anticlockwise positive, in `(-π, π]`.
    turn: f64,
    smooth: bool,
}

/// The corner at the start of each curve of a closed wire; none for a wire of one closed curve.
fn corners(wire: &Wire) -> Vec<Corner> {
    let m = wire.curves.len();
    if m == 1 {
        return Vec::new();
    }
    (0..m)
        .map(|j| {
            let [_, before] = headings(&wire.curves[(j + m - 1) % m]);
            let [after, _] = headings(&wire.curves[j]);
            Corner {
                at: wire.curves[j].ends()[0],
                turn: real::atan2(before.perp_dot(after), before.dot(after)),
                smooth: golf_sketch::smooth(before, after),
            }
        })
        .collect()
}

/// The direction out of the region square to its boundary, to the right of the wire's heading.
fn out_of(heading: Vector2) -> Vector2 {
    Vector2::new(heading.y, -heading.x)
}

/// A curve of a loop and how its offset is found.
#[derive(Clone, Copy, Debug)]
enum Side<'w> {
    /// A line from `start`, heading along `along`.
    Line { start: Point2, along: Vector2 },
    /// An arc about `centre` of `radius`, turning `turn` radians as the wire runs; `out` is +1
    /// where the region's outside is away from the centre and -1 where it is towards it.
    Arc {
        centre: Point2,
        radius: f64,
        turn: f64,
        out: f64,
    },
    /// Any other curve, whose offset is found point by point and whose side is a sweep.
    Curve(&'w WireCurve),
}

impl<'w> Side<'w> {
    fn new(c: &'w WireCurve) -> Self {
        let [heading, _] = headings(c);
        match c.pcurve.curve() {
            Curve::Line(_) => Side::Line {
                start: c.ends()[0],
                along: heading,
            },
            Curve::Circle(circle) => {
                let centre = c.pcurve.isometry() * Point2::ZERO;
                let start = c.ends()[0];
                let out = out_of(heading).dot(start - centre).signum();
                let way = match c.reversed {
                    false => circle.arc().signum(),
                    true => -circle.arc().signum(),
                };
                Side::Arc {
                    centre,
                    radius: circle.radius(),
                    turn: way * c.pcurve.span() / circle.radius(),
                    out,
                }
            }
            _ => Side::Curve(c),
        }
    }

    /// The direction out of the region at `p`, the curve's start where `end` is 0 and its end where
    /// it is 1, as the wire runs.
    fn out_at(&self, p: Point2, end: usize) -> Vector2 {
        match *self {
            Side::Line { along, .. } => out_of(along),
            Side::Arc { centre, out, .. } => (p - centre).normalize() * out,
            Side::Curve(c) => out_of(headings(c)[end]),
        }
    }

    /// The gradient at `p`, in the region's coordinates with height last, of how far a point is
    /// out of the side's surface, where the side moves out by `rate` per unit of height; `None` for
    /// a curve other than a line or an arc.
    fn gradient(&self, p: Point2, rate: f64) -> Option<Vector3> {
        let (across, up) = match *self {
            Side::Line { along, .. } => (out_of(along), -rate),
            Side::Arc { centre, out, .. } => ((p - centre).normalize(), -out * rate),
            Side::Curve(_) => return None,
        };
        Some(Vector3::new(across.x, across.y, up))
    }

    /// The point where the side moved out by `offset` meets `other` moved out alike, of those
    /// nearest `near`; `None` where they do not meet or turn straight back, or either is a curve
    /// other than a line or an arc.
    fn meet(&self, other: &Side, offset: f64, near: Point2) -> Option<Point2> {
        let nearest = |points: [Point2; 2]| {
            points
                .into_iter()
                .filter(|p| p.is_finite())
                .min_by(|a, b| (*a - near).length().total_cmp(&(*b - near).length()))
        };
        // The points `q + s a` at distance `r` from `c`.
        let on_circle = |q: Point2, a: Vector2, c: Point2, r: f64| {
            let d = q - c;
            let (b, k) = (a.dot(d), d.length_squared() - r * r);
            let root = (b * b - k).sqrt();
            nearest([q + a * (-b - root), q + a * (-b + root)])
        };
        match (*self, *other) {
            (
                Side::Line { start, along },
                Side::Line {
                    start: other,
                    along: a,
                },
            ) => {
                let (q, p) = (start + out_of(along) * offset, other + out_of(a) * offset);
                let cross = along.perp_dot(a);
                let error = golf_spaces::rounding::of(1.);
                if golf_spaces::rounding::sign(cross, error) == golf_spaces::rounding::Sign::Zero {
                    return None;
                }
                Some(q + along * ((p - q).perp_dot(a) / cross))
            }
            (
                Side::Line { start, along },
                Side::Arc {
                    centre,
                    radius,
                    out,
                    ..
                },
            )
            | (
                Side::Arc {
                    centre,
                    radius,
                    out,
                    ..
                },
                Side::Line { start, along },
            ) => on_circle(
                start + out_of(along) * offset,
                along,
                centre,
                radius + out * offset,
            ),
            (
                Side::Arc {
                    centre: c0,
                    radius: r0,
                    out: o0,
                    ..
                },
                Side::Arc {
                    centre: c1,
                    radius: r1,
                    out: o1,
                    ..
                },
            ) => {
                let (r0, r1) = (r0 + o0 * offset, r1 + o1 * offset);
                let apart = c1 - c0;
                let d = apart.length();
                let along = apart / d;
                let x = (d * d + r0 * r0 - r1 * r1) / (2. * d);
                let y = (r0 * r0 - x * x).sqrt();
                let across = Vector2::new(-along.y, along.x);
                nearest([c0 + along * x + across * y, c0 + along * x - across * y])
            }
            (Side::Curve(_), _) | (_, Side::Curve(_)) => None,
        }
    }
}

/// The `u` of `c`, its own, where the wire leaves it at `end` or enters it otherwise.
fn wire_end(c: &WireCurve, end: bool) -> f64 {
    let (from, to) = c.pcurve.domain();
    match end != c.reversed {
        true => to.0,
        false => from.0,
    }
}

/// The point of `c` at its own `u` moved `offset` out of the region, and its derivative by `u`;
/// `None` where the curve has no direction.
fn moved_point(c: &WireCurve, u: f64, offset: f64) -> Option<(Point2, Vector2)> {
    let [p, d1, d2] = c.pcurve.derivatives::<3>(Umm(u))?;
    let t = d1.try_normalize()?;
    let speed = d1.length();
    // The unit tangent turns by the second derivative across it, over the speed.
    let turn = (d2 - t * t.dot(d2)) / speed;
    let out = match c.reversed {
        false => offset,
        true => -offset,
    };
    Some((p + out_of(t) * out, d1 + out_of(turn) * out))
}

/// Where curves `before` and `after` of a loop meet, each moved `offset` out of the region, found
/// by Newton steps from their own `u` at `guess`, and those `u`; `None` where no point within
/// `gap`, the space the sketch leaves between them, and a share of the base tolerance of both is
/// found on them.
fn meet_moved(
    [before, after]: [&WireCurve; 2],
    guess: [f64; 2],
    offset: f64,
    gap: f64,
) -> Option<(Point2, [f64; 2])> {
    let within = |c: &WireCurve, u: f64| {
        let (from, to) = c.pcurve.domain();
        u.clamp(from.0, to.0)
    };
    let close = gap + MEET_SHARE * BASE_TOLERANCE;
    let [mut s, mut t] = guess;
    let mut best: Option<(f64, Point2, [f64; 2])> = None;
    for _ in 0..MEET_STEPS {
        let (p, dp) = moved_point(before, s, offset)?;
        let (q, dq) = moved_point(after, t, offset)?;
        let apart = q - p;
        let distance = apart.length();
        let improved = best.is_none_or(|(least, ..)| distance < least);
        if improved {
            best = Some((distance, p + apart / 2., [s, t]));
        } else if distance <= close {
            // Rounding stops the steps getting any closer.
            break;
        }
        // Where p + dp ds = q + dq dt.
        let det = dp.perp_dot(-dq);
        let error = golf_spaces::rounding::of(dp.length() * dq.length());
        if golf_spaces::rounding::sign(det, error) == golf_spaces::rounding::Sign::Zero {
            break;
        }
        s = within(before, s + apart.perp_dot(-dq) / det);
        t = within(after, t + dp.perp_dot(apart) / det);
    }
    best.filter(|(distance, ..)| *distance <= close)
        .map(|(_, point, at)| (point, at))
}

/// `c` from its own `u` at `from` to `to`, moved `offset` out of the region: a cubic through the
/// moved points, within half the base tolerance of them where checked, running from `from`.
fn moved_curve(c: &WireCurve, (from, to): (f64, f64), offset: f64) -> Result<Pcurve, OpError> {
    let way = (to - from).signum();
    let fit = NurbsCurve::<Vector2>::approximate(
        |w| moved_point(c, from + way * w.0, offset).map_or(Vector2::splat(f64::NAN), |(p, _)| p),
        (Umm(0.), Umm((to - from).abs())),
        BASE_TOLERANCE,
    )
    .map_err(|e| match e {
        GeometryError::NotFinite => OpError::Invalid(
            "a curve of a rounded tapered extrusion has no direction where it is moved",
        ),
        e => e.into(),
    })?;
    Ok(Pcurve::new(
        Curve::Nurbs(fit.curve),
        golf_spaces::Rigid::new(fit.isometry).map_err(GeometryError::from)?,
    ))
}

/// The places a loop's curves move to at the top: each corner's top point at the end of the
/// curve before it and at the start of the curve after, which differ where a cone fills the
/// corner.
struct Moved<'w> {
    wire: &'w Wire,
    sides: Vec<Side<'w>>,
    corners: Vec<Corner>,
    /// Whether a cone fills each corner.
    cones: Vec<bool>,
    ends: Vec<[Point2; 2]>,
    /// The `u`, each curve's own, of the curve before each corner and of the curve after it, at
    /// the corner's top points.
    params: Vec<[f64; 2]>,
    /// The arc on the top round each corner a cone fills, from the end of the curve before to the
    /// start of the one after.
    fills: Vec<Option<WireCurve>>,
    /// The top of each curve, in the wire's direction.
    tops: Vec<WireCurve>,
}

impl<'w> Moved<'w> {
    /// The loop on the top: round each corner's arc, where it has one, then along the curve after.
    fn top(&self) -> Wire {
        Wire {
            curves: self
                .fills
                .iter()
                .zip(&self.tops)
                .flat_map(|(fill, top)| fill.iter().chain([top]).cloned())
                .chain(
                    self.fills
                        .is_empty()
                        .then(|| self.tops.clone())
                        .into_iter()
                        .flatten(),
                )
                .collect(),
            closed: true,
        }
    }

    /// The sides before and after corner `j`, where their surfaces meet along a conic from the
    /// corner up to its top point: where the sides close in, one of them is an arc, and the other
    /// a line or an arc.
    fn meeting(&self, j: usize) -> Option<[Side<'w>; 2]> {
        let [before, after] = self.closing(j)?;
        let arc = |s: &Side| matches!(s, Side::Arc { .. });
        let curve = |s: &Side| matches!(s, Side::Curve(_));
        ((arc(&before) || arc(&after)) && !curve(&before) && !curve(&after))
            .then_some([before, after])
    }

    /// The curves before and after corner `j`, where the sides close in there and one of them is a
    /// curve other than a line or an arc, so that they meet along a curve found point by point.
    fn traced(&self, j: usize) -> Option<[&'w WireCurve; 2]> {
        let m = self.sides.len();
        let curve = |s: &Side| matches!(s, Side::Curve(_));
        let [before, after] = self.closing(j)?;
        (curve(&before) || curve(&after))
            .then(|| [&self.wire.curves[(j + m - 1) % m], &self.wire.curves[j]])
    }

    /// The sides before and after corner `j`, where they close in there, so that their surfaces
    /// meet along a curve from the corner up to its top point.
    fn closing(&self, j: usize) -> Option<[Side<'w>; 2]> {
        let m = self.sides.len();
        let (c, before, after) = (self.corners[j], self.sides[(j + m - 1) % m], self.sides[j]);
        (!c.smooth && !self.cones[j] && self.ends[j][0] != c.at).then_some([before, after])
    }
}

/// The curves of `wire` moved out by `offset`, joined at its corners.
fn moved(wire: &Wire, offset: f64) -> Result<Moved<'_>, OpError> {
    let sides = wire.curves.iter().map(Side::new).collect::<Vec<_>>();
    let corners = corners(wire);
    let m = sides.len();
    if let [Side::Curve(_)] = sides.as_slice() {
        return Err(OpError::Unsupported(
            "a rounded tapered extrusion of a loop of one curve other than a circle",
        ));
    }
    if corners.is_empty() && !matches!(sides.as_slice(), [Side::Arc { .. }]) {
        return Err(OpError::Invalid(
            "profile loops must be closed and have curves",
        ));
    }
    let gaps = wire.gaps();
    let cones = corners
        .iter()
        .map(|c| !c.smooth && c.turn * offset > 0.)
        .collect::<Vec<_>>();
    let (ends, params): (Vec<_>, Vec<_>) = corners
        .iter()
        .zip(&cones)
        .enumerate()
        .map(|(j, (c, &cone))| {
            let b = (j + m - 1) % m;
            let (before, after) = (sides[b], sides[j]);
            let (out_before, out_after) = (before.out_at(c.at, 1), after.out_at(c.at, 0));
            let at = [
                wire_end(&wire.curves[b], true),
                wire_end(&wire.curves[j], false),
            ];
            if c.smooth || cone || offset == 0. {
                return Ok(([c.at + out_before * offset, c.at + out_after * offset], at));
            }
            let parted =
                OpError::Invalid("the sides of a rounded tapered extrusion part before its top");
            if matches!(before, Side::Curve(_)) || matches!(after, Side::Curve(_)) {
                let (meet, at) =
                    meet_moved([&wire.curves[b], &wire.curves[j]], at, offset, gaps[j])
                        .ok_or(parted)?;
                return Ok(([meet, meet], at));
            }
            let meet = before.meet(&after, offset, c.at).ok_or(parted)?;
            Ok(([meet, meet], at))
        })
        .collect::<Result<Vec<_>, OpError>>()?
        .into_iter()
        .unzip();
    let tops = (0..m)
        .map(|j| match sides[j] {
            Side::Line { along, .. } => {
                let (from, to) = (ends[j][1], ends[(j + 1) % m][0]);
                if (to - from).dot(along) <= BASE_TOLERANCE {
                    return Err(OpError::Invalid(
                        "a side of a rounded tapered extrusion closes before its top",
                    ));
                }
                Ok(WireCurve {
                    pcurve: super::line_pcurve(from, to)?,
                    reversed: false,
                })
            }
            Side::Arc {
                centre,
                radius,
                turn,
                out,
            } => {
                let top = radius + out * offset;
                if top <= BASE_TOLERANCE {
                    return Err(OpError::Invalid(
                        "an arc of a rounded tapered extrusion closes before its top",
                    ));
                }
                if m == 1 {
                    let from = centre + (wire.curves[j].ends()[0] - centre) * (top / radius);
                    return Ok(WireCurve {
                        pcurve: arc_pcurve(centre, from, turn, top)?,
                        reversed: false,
                    });
                }
                // The turn from the top's start to its end: the arc's own, less what the corners
                // where its sides meet the next take off.
                let (from, to) = (ends[j][1], ends[(j + 1) % m][0]);
                let angle = |p: Point2| real::atan2((p - centre).y, (p - centre).x);
                let (sin, cos) = real::sin_cos(angle(to) - angle(from) - turn);
                let sweep = turn + real::atan2(sin, cos);
                if sweep * turn <= 0. || (sweep * top).abs() <= BASE_TOLERANCE {
                    return Err(OpError::Invalid(
                        "an arc of a rounded tapered extrusion closes before its top",
                    ));
                }
                Ok(WireCurve {
                    pcurve: arc_pcurve(centre, from, sweep, top)?,
                    reversed: false,
                })
            }
            Side::Curve(c) => {
                let (from, to) = (params[j][1], params[(j + 1) % m][0]);
                let (start, end) = (ends[j][1], ends[(j + 1) % m][0]);
                let ahead = match c.reversed {
                    false => to > from,
                    true => to < from,
                };
                if !ahead || (end - start).length() <= BASE_TOLERANCE {
                    return Err(OpError::Invalid(
                        "a side of a rounded tapered extrusion closes before its top",
                    ));
                }
                Ok(WireCurve {
                    pcurve: moved_curve(c, (from, to), offset)?,
                    reversed: false,
                })
            }
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    let fills = corners
        .iter()
        .zip(&cones)
        .zip(&ends)
        .map(|((c, &cone), ends)| {
            cone.then(|| {
                Ok(WireCurve {
                    pcurve: arc_pcurve(c.at, ends[0], c.turn, offset.abs())?,
                    reversed: false,
                })
            })
            .transpose()
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    Ok(Moved {
        wire,
        sides,
        corners,
        cones,
        ends,
        params,
        fills,
        tops,
    })
}

/// The arc about `centre` from `from`, turning `turn` radians, of `radius`.
fn arc_pcurve(centre: Point2, from: Point2, turn: f64, radius: f64) -> Result<Pcurve, OpError> {
    let radial = from - centre;
    let towards = Vector2::new(-radial.y, radial.x);
    let (circle, isometry) = Circle::from_centre(&centre, &from, &towards, turn * radius)?;
    Ok(Pcurve::new(
        Curve::Circle(circle),
        golf_spaces::Rigid::new(isometry).map_err(GeometryError::from)?,
    ))
}

fn build(
    region: &Region,
    plane: golf_spaces::Rigid<Isometry<3>>,
    distance: f64,
    angle: f64,
) -> Result<Operation, OpError> {
    if !distance.is_finite() || distance == 0. {
        return Err(OpError::Invalid("an extrusion needs a non-zero distance"));
    }
    if !(angle.is_finite() && angle.abs() < core::f64::consts::FRAC_PI_2) {
        return Err(OpError::Invalid(
            "a taper needs an angle between a quarter turn either way",
        ));
    }
    super::profile::check(region)?;
    let region = super::profile::merged(region);
    let offset = -real::tan(angle) * distance.abs();
    let wires = loops(&region).collect::<Vec<_>>();
    let moved = wires
        .iter()
        .map(|w| moved(w, offset))
        .collect::<Result<Vec<_>, _>>()?;
    let top = Region {
        outer: moved[0].top(),
        holes: moved[1..].iter().map(Moved::top).collect(),
    };
    super::profile::check(&top)
        .map_err(|_| OpError::Invalid("the top of a rounded tapered extrusion meets itself"))?;
    let mut operation = Operation::construction()?;
    {
        let mut edit = operation.batch()?;
        let normal = plane.rotation() * Vector3::Z;
        let bottom = Cap::new(&mut edit, plane)?;
        let top = Cap::new(&mut edit, plane.translated(normal * distance)?)?;
        let mut builder = Builder {
            edit: &mut edit,
            plane,
            distance,
            offset,
            faces: Vec::new(),
        };
        let (mut bottoms, mut tops) = (Vec::new(), Vec::new());
        for (wire, moved) in wires.iter().zip(&moved) {
            let (low, high) = builder.wire(wire, moved, &bottom, &top)?;
            bottoms.push(low);
            tops.push(high);
        }
        let rising = distance > 0.;
        let mut faces = builder.faces;
        faces.push(bottom.face(&mut edit, bottoms, !rising)?);
        faces.push(top.face(&mut edit, tops, rising)?);
        let bounding = edit.add_shell(faces)?;
        edit.add_body(bounding, Vec::new(), None)?;
        edit.materialize()?;
    }
    Ok(operation)
}

struct Builder<'e, 'b> {
    edit: &'e mut Batch<'b>,
    plane: golf_spaces::Rigid<Isometry<3>>,
    distance: f64,
    offset: f64,
    faces: Vec<FaceKey>,
}

impl Builder<'_, '_> {
    /// The point `p` of the region's plane, raised `height` along its normal.
    fn at(&self, p: Point2, height: f64) -> Point3 {
        self.plane * Point3::new(p.x, p.y, height)
    }

    fn out(&self, v: Vector2) -> Vector3 {
        self.plane.rotation() * Vector3::new(v.x, v.y, 0.)
    }

    /// The axis of the cones, from the region towards the top.
    fn up(&self) -> Vector3 {
        self.plane.rotation() * Vector3::Z * self.distance.signum()
    }

    fn line(
        &mut self,
        [a, b]: [Point3; 2],
        ends: [VertexKey; 2],
        tolerance: f64,
    ) -> Result<EdgeKey, OpError> {
        let (line, isometry) = Line::between(&a, &b)?;
        let length = line.length();
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).map_err(GeometryError::from)?,
        );
        Ok(self
            .edit
            .add_placed_edge(&curve, (Umm(0.), Umm(length)), ends, tolerance)?)
    }

    /// The edge where the surfaces of `sides` meet, from `corner` on the region to `top` on the
    /// top: a conic, as each side's surface is a plane or a cone about the region's normal, and two
    /// such cones that move out alike meet in a plane. It is the rational quadratic through its ends
    /// with its tangents there, and through the point where the line from the middle of its chord
    /// to where the tangents meet crosses the arc's cone.
    fn conic(
        &mut self,
        [before, after]: [Side; 2],
        corner: Point2,
        top: Point2,
        ends: [VertexKey; 2],
        tolerance: f64,
    ) -> Result<EdgeKey, OpError> {
        let rate = self.offset / self.distance;
        let (p0, p2) = (
            Vector3::new(corner.x, corner.y, 0.),
            Vector3::new(top.x, top.y, self.distance),
        );
        let tangent = |p: Vector3| {
            let xy = Point2::new(p.x, p.y);
            let t = before.gradient(xy, rate)?.cross(after.gradient(xy, rate)?);
            Some(t * (t.z * self.distance).signum())
        };
        let (Some(t0), Some(t2)) = (tangent(p0), tangent(p2)) else {
            return Err(OpError::Invalid(
                "a conic edge needs sides of lines and arcs",
            ));
        };
        let chord = p2 - p0;
        // Where p0 + a t0 = p2 + b t2.
        let (a00, a01, a11) = (t0.dot(t0), t0.dot(t2), t2.dot(t2));
        let (b0, b1) = (chord.dot(t0), chord.dot(t2));
        let det = a01 * a01 - a00 * a11;
        let error = golf_spaces::rounding::of(a00 * a11);
        if golf_spaces::rounding::sign(det, error) == golf_spaces::rounding::Sign::Zero {
            // Tangents along one line: the sides meet along the straight line between the ends.
            return self.line(
                [self.at(corner, 0.), self.at(top, self.distance)],
                ends,
                tolerance,
            );
        }
        let (a, b) = ((a01 * b1 - a11 * b0) / det, (a00 * b1 - a01 * b0) / det);
        if !(a > 0. && b < 0.) {
            return Err(OpError::Invalid(
                "the sides of a rounded tapered extrusion meet along a curve that turns back",
            ));
        }
        let middle = p0 + t0 * a;
        let Some(Side::Arc {
            centre,
            radius,
            out,
            ..
        }) = [before, after]
            .into_iter()
            .find(|s| matches!(s, Side::Arc { .. }))
        else {
            return Err(OpError::Invalid("a conic edge needs an arc's side"));
        };
        // The point `q + s d` on the arc's cone, `|xy - centre| = radius + out rate z`.
        let q = (p0 + p2) / 2.;
        let d = middle - q;
        let k = out * rate;
        let (from_axis, across) = (Point2::new(q.x, q.y) - centre, Vector2::new(d.x, d.y));
        let (rho, rise) = (radius + k * q.z, k * d.z);
        let quadratic = [
            across.length_squared() - rise * rise,
            2. * (from_axis.dot(across) - rho * rise),
            from_axis.length_squared() - rho * rho,
        ];
        // In the form that keeps both roots' accuracy, also for a parabola, where the line meets
        // the cone once and the leading term vanishes.
        let [sa, sb, sc] = quadratic;
        let half = -(sb + sb.signum() * (sb * sb - 4. * sa * sc).sqrt()) / 2.;
        let shoulder = [half / sa, sc / half]
            .into_iter()
            .find(|s| 0. < *s && *s < 1.)
            .ok_or(OpError::Invalid(
                "the sides of a rounded tapered extrusion meet along no conic between their ends",
            ))?;
        let weight = shoulder / (1. - shoulder);
        let place = |p: Vector3| self.plane * Point3::new(p.x, p.y, p.z);
        let nurbs = golf_core::nurbs::Spline::from_homogeneous(
            golf_core::nurbs::KnotVector::bezier(2)?,
            vec![
                golf_core::nurbs::Homogeneous::new(place(p0), 1.),
                golf_core::nurbs::Homogeneous::new(place(middle), weight),
                golf_core::nurbs::Homogeneous::new(place(p2), 1.),
            ],
        )?;
        let (curve, back) = golf_core::geometry::NurbsCurve::standardised(nurbs)?;
        let span = curve.span();
        let curve = SpaceCurve::free(
            Curve::Nurbs(curve),
            golf_spaces::Rigid::new(back).map_err(GeometryError::from)?,
        );
        Ok(self
            .edit
            .add_placed_edge(&curve, (Umm(0.), Umm(span)), ends, tolerance)?)
    }

    /// The edge where the sides of `curves`, the curves before and after a corner, meet, from the
    /// corner up to the top: a cubic, within half the base tolerance of where the moved curves
    /// meet where checked, its `u` from 0 at the bottom.
    fn traced(
        &mut self,
        curves: [&WireCurve; 2],
        gap: f64,
        ends: [VertexKey; 2],
        tolerance: f64,
    ) -> Result<EdgeKey, OpError> {
        let (plane, distance, offset) = (self.plane, self.distance, self.offset);
        let h = distance.abs();
        let guess = [wire_end(curves[0], true), wire_end(curves[1], false)];
        let fit = NurbsCurve::<Vector3>::approximate(
            |z| {
                let share = z.0 / h;
                meet_moved(curves, guess, offset * share, gap)
                    .map_or(Vector3::splat(f64::NAN), |(p, _)| {
                        plane * Point3::new(p.x, p.y, distance * share)
                    })
            },
            (Umm(0.), Umm(h)),
            BASE_TOLERANCE,
        )
        .map_err(|e| match e {
            GeometryError::NotFinite => {
                OpError::Invalid("the sides of a rounded tapered extrusion part before its top")
            }
            e => e.into(),
        })?;
        let span = fit.curve.span();
        let curve = SpaceCurve::free(
            Curve::Nurbs(fit.curve),
            golf_spaces::Rigid::new(fit.isometry).map_err(GeometryError::from)?,
        );
        Ok(self
            .edit
            .add_placed_edge(&curve, (Umm(0.), Umm(span)), ends, tolerance)?)
    }

    /// The side of a curve other than a line or an arc: the straight line from the curve up to
    /// where it is moved at the top, carried along the curve in a frame whose x is the plane's
    /// normal. Its `u` is along that line from the curve, and its `v` the curve's own.
    fn sweep(&self, c: &WireCurve) -> Result<Placed<Surface>, OpError> {
        let isometry = c.pcurve.isometry();
        let origin = isometry * Point2::ZERO;
        let placement = Isometry3::from_parts(
            self.plane * Point3::new(origin.x, origin.y, 0.),
            self.plane.rotation() * real::rotation3(Vector3::Z, real::angle2(isometry.rotation())),
        );
        let path = Placed::new(
            c.pcurve.curve().in_xy_plane()?,
            golf_spaces::Rigid::new(placement).map_err(GeometryError::from)?,
        );
        let span = c.pcurve.span();
        let normal = self.plane.rotation() * Vector3::Z;
        let mut at = std::iter::once(0.)
            .chain(
                path.geometry
                    .derivative_breaks()
                    .into_iter()
                    .map(|(u, _)| u.0),
            )
            .chain(std::iter::once(span))
            .collect::<Vec<_>>();
        let frame = loop {
            let samples = at.iter().map(|&u| (Umm(u), normal)).collect::<Vec<_>>();
            match HermiteFrame::new(path.clone(), &samples) {
                Err(GeometryError::FrameInterval { from, to }) if at.len() < MOST_FRAME_SAMPLES => {
                    at.insert(at.partition_point(|&u| u <= from), from + (to - from) / 2.);
                }
                built => break built,
            }
        }
        .map_err(|e| match e {
            GeometryError::FrameSamples | GeometryError::UnsupportedCurve => {
                OpError::Unsupported("a rounded tapered extrusion of a curve whose curvature jumps")
            }
            e => e.into(),
        })?;
        // The frame's y is to the right of the curve's own direction, out of the region where the
        // wire runs along it.
        let out = match c.reversed {
            false => self.offset,
            true => -self.offset,
        };
        let profile = super::line_pcurve(Point2::ZERO, Point2::new(self.distance, out))?;
        let sweep = Sweep::new(
            profile,
            Arc::new(SweepFrame::interpolated(frame)),
            [Umm(0.), Umm(span)],
        )
        .map_err(|e| match e {
            GeometryError::SweepRegularity => OpError::Invalid(
                "a side of a rounded tapered extrusion folds, moved further than its curve bends",
            ),
            e => e.into(),
        })?;
        Ok(Placed::new(
            Surface::from(sweep),
            golf_spaces::Rigid::IDENTITY,
        ))
    }

    /// The pcurves on the sweep of `c`, side `j` of `moved`, of its edges along the bottom, up at
    /// its end, along the top and up at its start: lines, but none up a corner where the sides
    /// meet along a curve.
    fn on_sweep(
        &self,
        c: &WireCurve,
        moved: &Moved<'_>,
        j: usize,
    ) -> Result<[Option<Pcurve>; 4], OpError> {
        let next = (j + 1) % moved.sides.len();
        let p = |u: f64, v: f64| Point2::new(u, v);
        let length = Vector2::new(self.distance, self.offset).length();
        let ruling = |k: usize, end: bool| {
            (moved.corners[k].smooth || moved.cones[k])
                .then(|| {
                    let v = wire_end(c, end);
                    super::line_pcurve(p(0., v), p(length, v))
                })
                .transpose()
        };
        Ok([
            Some(super::line_pcurve(p(0., 0.), p(0., c.pcurve.span()))?),
            ruling(next, true)?,
            Some(super::line_pcurve(
                p(length, moved.params[j][1]),
                p(length, moved.params[next][0]),
            )?),
            ruling(j, false)?,
        ])
    }

    /// The faces of one loop, and the loops of its edges on the bottom and the top, in the wire's
    /// direction.
    fn wire(
        &mut self,
        wire: &Wire,
        moved: &Moved,
        bottom: &Cap,
        top: &Cap,
    ) -> Result<(Vec<Coedge>, Vec<Coedge>), OpError> {
        let m = wire.curves.len();
        let tolerances = cap::corner_tolerances(wire);
        let gaps = wire.gaps();
        let plane = self.plane;
        let low = cap::corners(self.edit, wire, &tolerances, |p| {
            plane * Point3::new(p.x, p.y, 0.)
        })?;
        let lows = wire
            .curves
            .iter()
            .enumerate()
            .map(|(j, c)| bottom.edge(self.edit, c, cap::curve_ends(&low, j, c)))
            .collect::<Result<Vec<_>, _>>()?;
        let lows = wire
            .curves
            .iter()
            .zip(lows)
            .map(|(c, e)| Coedge::new(e, c.reversed))
            .collect::<Vec<_>>();
        let rising = self.distance > 0.;
        if moved.corners.is_empty() {
            // One closed curve: its side is bounded by a loop at each end.
            let start = moved.tops[0].ends()[0];
            let vertex = self
                .edit
                .add_vertex(self.at(start, self.distance), tolerances[0])?;
            let high = top.edge(self.edit, &moved.tops[0], [vertex, vertex])?;
            let mut loops = vec![vec![lows[0].clone()], vec![Coedge::new(high, true)]];
            if !rising {
                loops = loops.into_iter().map(orient::reversed).collect();
            }
            let face = self.side(&moved.sides[0], wire.curves[0].ends(), loops)?;
            self.faces.push(face);
            return Ok((lows, vec![Coedge::new(high, false)]));
        }
        // Each corner's top vertices, at the end of the curve before and the start of the one
        // after, and the edges up to them from the corner.
        let mut highs = Vec::new();
        let mut ups = Vec::new();
        for (j, (ends, &cone)) in moved.ends.iter().zip(&moved.cones).enumerate() {
            let tolerance = tolerances[j];
            let corner = moved.corners[j].at;
            let before = self
                .edit
                .add_vertex(self.at(ends[0], self.distance), tolerance)?;
            let after = match cone {
                true => self
                    .edit
                    .add_vertex(self.at(ends[1], self.distance), tolerance)?,
                false => before,
            };
            let up_before = match (moved.meeting(j), moved.traced(j)) {
                (Some(sides), _) => {
                    self.conic(sides, corner, ends[0], [low[j], before], tolerance)?
                }
                (None, Some(curves)) => {
                    self.traced(curves, gaps[j], [low[j], before], tolerance)?
                }
                (None, None) => self.line(
                    [self.at(corner, 0.), self.at(ends[0], self.distance)],
                    [low[j], before],
                    tolerance,
                )?,
            };
            let up_after = match cone {
                true => self.line(
                    [self.at(corner, 0.), self.at(ends[1], self.distance)],
                    [low[j], after],
                    tolerance,
                )?,
                false => up_before,
            };
            highs.push([before, after]);
            ups.push([up_before, up_after]);
        }
        let mut ring = Vec::new();
        for j in 0..m {
            let next = (j + 1) % m;
            if let Some(fill) = &moved.fills[j] {
                let arc = top.edge(self.edit, fill, highs[j])?;
                ring.push(Coedge::new(arc, false));
                let face = self.cone(moved.corners[j], moved.ends[j], ups[j], arc, fill)?;
                self.faces.push(face);
            }
            let high = top.edge(self.edit, &moved.tops[j], [highs[j][1], highs[next][0]])?;
            ring.push(Coedge::new(high, false));
            // Along the bottom with the wire, up at its end, back along the top, down at its start.
            let mut round = vec![
                lows[j].clone(),
                Coedge::new(ups[next][0], false),
                Coedge::new(high, true),
                Coedge::new(ups[j][1], true),
            ];
            if let Side::Curve(c) = moved.sides[j] {
                let pcurves = self.on_sweep(c, moved, j)?;
                round = round
                    .into_iter()
                    .zip(pcurves)
                    .map(|(coedge, p)| coedge.with_pcurve(p.map(Arc::new)))
                    .collect();
            }
            let mut loops = vec![round];
            if !rising {
                loops = loops.into_iter().map(orient::reversed).collect();
            }
            let face = self.side(&moved.sides[j], wire.curves[j].ends(), loops)?;
            self.faces.push(face);
        }
        Ok((lows, ring))
    }

    /// The face a curve from `start` to `end` sweeps, bounded by `loops`.
    fn side(
        &mut self,
        side: &Side,
        [start, end]: [Point2; 2],
        loops: Vec<Vec<Coedge>>,
    ) -> Result<FaceKey, OpError> {
        let (h, offset) = (self.distance.abs(), self.offset);
        let (surface, middle, out) = match *side {
            Side::Line { along, .. } => {
                let out = out_of(along);
                let rise = self.out(out) * offset + self.up() * h;
                let normal = self.out(along).cross(rise);
                let isometry = isometry_from_axes(self.at(start, 0.), normal, self.out(along))?;
                let middle = start + (end - start) / 2.;
                (
                    Placed::new(
                        Surface::Plane(Plane),
                        golf_spaces::Rigid::new(isometry).map_err(GeometryError::from)?,
                    ),
                    middle,
                    out,
                )
            }
            Side::Arc {
                centre,
                radius,
                turn,
                out,
            } => {
                let (cone, isometry) = Cone::about(
                    self.at(centre, 0.),
                    self.up(),
                    self.out(start - centre),
                    radius,
                    real::atan(out * offset / h),
                )?;
                let (sin, cos) = real::sin_cos(turn / 2.);
                let radial = start - centre;
                let middle = centre
                    + Vector2::new(
                        cos * radial.x - sin * radial.y,
                        sin * radial.x + cos * radial.y,
                    );
                (
                    Placed::new(
                        Surface::Cone(cone),
                        golf_spaces::Rigid::new(isometry).map_err(GeometryError::from)?,
                    ),
                    middle,
                    side.out_at(middle, 0),
                )
            }
            Side::Curve(c) => {
                let u = Umm(c.pcurve.span() / 2.);
                let along = c.pcurve.tangent(u);
                let heading = match c.reversed {
                    false => along,
                    true => -along,
                };
                (
                    self.sweep(c)?,
                    c.pcurve.point(u).0,
                    out_of(heading.normalize()),
                )
            }
        };
        let at = self.at(middle + out * (offset / 2.), self.distance / 2.);
        let same = orient::same_sense(&surface, at, self.out(out))?;
        Ok(self
            .edit
            .add_placed_face(&Arc::new(surface), same, loops, BASE_TOLERANCE)?)
    }

    /// The cone at corner `c`, from the edges up to the top points `ends` to the arc between them
    /// on the top.
    fn cone(
        &mut self,
        c: Corner,
        ends: [Point2; 2],
        [up_before, up_after]: [EdgeKey; 2],
        arc: EdgeKey,
        fill: &WireCurve,
    ) -> Result<FaceKey, OpError> {
        let (h, radius) = (self.distance.abs(), self.offset.abs());
        let axis = self.up();
        let x = self.plane.rotation() * Vector3::X;
        let (cone, isometry) = Cone::from_apex(self.at(c.at, 0.), axis, x, real::atan(radius / h))?;
        let y = axis.cross(x);
        let angle = |p: Point2| {
            let d = self.out(p - c.at);
            real::atan2(d.dot(y), d.dot(x))
        };
        // Seen along the axis, the wire turns its own way where the axis is the plane's normal.
        let turn = c.turn * self.distance.signum();
        let first = angle(ends[0]);
        let last = first + turn;
        let slant = (radius * radius + h * h).sqrt();
        let ruling = |u: f64| {
            golf_surfacing::linear_pcurve((0., slant), Point2::new(u, 0.), Point2::new(u, h))
        };
        let along = golf_surfacing::linear_pcurve(
            (0., fill.pcurve.span()),
            Point2::new(first, h),
            Point2::new(last, h),
        )?;
        let coedge = |edge, reversed, pcurve: Pcurve| {
            Coedge::new(edge, reversed).with_pcurve(Some(Arc::new(pcurve)))
        };
        // Up to the top after the corner, back along the arc, down from the top before it.
        let mut loops = vec![vec![
            coedge(up_after, false, ruling(last)?),
            coedge(arc, true, along),
            coedge(up_before, true, ruling(first)?),
        ]];
        if self.distance < 0. {
            loops = loops.into_iter().map(orient::reversed).collect();
        }
        let surface = Placed::new(
            Surface::Cone(cone),
            golf_spaces::Rigid::new(isometry).map_err(GeometryError::from)?,
        );
        let (sin, cos) = real::sin_cos(c.turn / 2.);
        let start = (ends[0] - c.at) / self.offset;
        let out = Vector2::new(cos * start.x - sin * start.y, sin * start.x + cos * start.y);
        let at = self.at(c.at + out * (self.offset / 2.), self.distance / 2.);
        let same = orient::same_sense(&surface, at, self.out(out))?;
        Ok(self
            .edit
            .add_placed_face(&Arc::new(surface), same, loops, BASE_TOLERANCE)?)
    }
}
