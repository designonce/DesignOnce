/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

mod text;

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::TAU;

use golf_core::geometry::GeometryError;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Umm;
use golf_core::geometry::UvMap;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::Ranged;
use golf_core::nurbs::Spline;
use golf_sketch::Corners;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Coords as _;
use golf_spaces::Isometry2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation2;
use golf_spaces::Vector2;
use golf_spaces::real;
use golf_spaces::rounding;
pub use text::Font;

use crate::Align;
use crate::ErrorKind;
use crate::Keep;
use crate::Location;
use crate::ModelError;
use crate::Plane;
use crate::Result;
use crate::placement::ANGULAR_TOLERANCE;
use crate::placement::align_offset;

/// How far apart, in millimetres, curve ends may be and still join, and curves may be and still
/// meet.
pub(crate) const JOIN: f64 = 1e-6;
/// How far from the end two curves that follow one another share they may meet: the ends are
/// within [`JOIN`] of each other, and the meeting within [`JOIN`] of each curve.
const AT_SHARED_END: f64 = 2. * JOIN;
/// How many steps from a shared end to a meeting [`stays_together`] checks.
const TOGETHER_SAMPLES: usize = 16;
/// How far a spline's extent may be short of its true value, as a share of its size.
const EXTENT_ROUNDING: f64 = 1e-14;
/// How many times a piece of a spline is halved, at most, in finding its extent.
const EXTENT_HALVINGS: usize = 64;

/// Which side of a sketch's outlines and holes [`Sketch::outline`] puts its band on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutlineSide {
    /// The band lies inside each outline and outside each hole, the width wide.
    Inside,
    /// The band lies outside each outline and inside each hole, the width wide.
    Outside,
    /// The width on each side, so the band is twice the width wide.
    Both,
}

/// A curve of a sketch, in its plane's coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum SketchCurve {
    /// A straight line.
    Line {
        /// Where the line starts.
        start: Point2,
        /// Where the line ends.
        end: Point2,
    },
    /// The arc about `centre` from `start`, turning `angle` degrees, anticlockwise where positive.
    Arc {
        /// The arc's centre.
        centre: Point2,
        /// Where the arc starts.
        start: Point2,
        /// How far the arc turns, in degrees, anticlockwise where positive.
        angle: f64,
    },
    /// A whole circle.
    Circle {
        /// The circle's centre.
        centre: Point2,
        /// The circle's radius, in millimetres.
        radius: f64,
    },
    /// A NURBS curve.
    Spline(Spline<Vector2>),
}

impl SketchCurve {
    /// The arc from `start` to `end` about `centre`, in millimetres.
    /// It turns anticlockwise unless `clockwise` is true.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) if the points are non-finite,
    /// coincide or give different radii beyond rounding.
    pub fn arc_between(
        start: Point2,
        end: Point2,
        centre: Point2,
        clockwise: bool,
    ) -> Result<Self> {
        let (a, b) = (start - centre, end - centre);
        let (ra, rb) = (a.length(), b.length());
        let bound = rounding::of(rounding::size_of([start, end, centre]));
        if !ra.is_finite()
            || !rb.is_finite()
            || rounding::sign(ra.min(rb).min((end - start).length()), bound)
                != rounding::Sign::Positive
        {
            return Err(ModelError::invalid(
                "arc_between",
                "give three distinct finite points",
            ));
        }
        if rounding::sign(ra - rb, bound) != rounding::Sign::Zero {
            return Err(ModelError::invalid(
                "arc_between",
                "the ends must be equally far from the centre",
            ));
        }
        let turn = real::atan2(a.perp_dot(b), a.dot(b));
        let sweep = if clockwise {
            -(-turn).rem_euclid(TAU)
        } else {
            turn.rem_euclid(TAU)
        };
        Ok(Self::Arc {
            centre,
            start,
            angle: sweep.to_degrees(),
        })
    }

    /// The arc from `a` through `b` to `c`.
    pub fn arc_through(a: Point2, b: Point2, c: Point2) -> Result<Self> {
        let (ab, ac) = (b - a, c - a);
        let d = 2. * ab.perp_dot(ac);
        if d.abs() <= JOIN * JOIN {
            return Err(ModelError::invalid(
                "arc_through",
                "the three points are on one line",
            ));
        }
        let centre = a + Vector2::new(
            ac.y * ab.length_squared() - ab.y * ac.length_squared(),
            ab.x * ac.length_squared() - ac.x * ab.length_squared(),
        ) / d;
        let turn = |p: Point2| (p - centre).to_angle();
        let anticlockwise = d > 0.;
        let sweep = (turn(c) - turn(a)).rem_euclid(TAU);
        let angle = match anticlockwise {
            true => sweep,
            false => sweep - TAU,
        };
        Ok(SketchCurve::Arc {
            centre,
            start: a,
            angle: angle.to_degrees(),
        })
    }

    /// The spline build123d's `Spline(*points, tangents=tangents)` makes, leaving the first point
    /// and reaching the last along the tangents where given.
    pub fn spline(points: &[Point2], tangents: Option<[Vector2; 2]>) -> Result<Self> {
        crate::spline::build123d_spline(points, tangents).map(SketchCurve::Spline)
    }

    fn arc_end(&self) -> Option<Point2> {
        match *self {
            SketchCurve::Arc {
                centre,
                start,
                angle,
            } => Some(centre + Rotation2::new(angle.to_radians()) * (start - centre)),
            _ => None,
        }
    }

    /// The centre, radius, start angle and signed sweep in radians of an arc or circle.
    fn circle(&self) -> Option<(Point2, f64, f64, f64)> {
        match *self {
            SketchCurve::Arc {
                centre,
                start,
                angle,
            } => {
                let r = start - centre;
                Some((centre, r.length(), r.to_angle(), angle.to_radians()))
            }
            SketchCurve::Circle { centre, radius } => Some((centre, radius, 0., TAU)),
            SketchCurve::Line { .. } | SketchCurve::Spline(_) => None,
        }
    }

    /// The least and greatest of `p · direction` over the curve's points `p`.
    pub(crate) fn extent(&self, direction: Vector2) -> (f64, f64) {
        let along = |p: Point2| p.dot(direction);
        let range = |values: &mut dyn Iterator<Item = f64>| {
            values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            })
        };
        match self {
            SketchCurve::Line { start, end } => range(&mut [*start, *end].into_iter().map(along)),
            SketchCurve::Spline(curve) => spline_extent(curve, direction),
            SketchCurve::Arc { start, .. } | SketchCurve::Circle { centre: start, .. } => {
                let Some((centre, radius, from, sweep)) = self.circle() else {
                    return (f64::INFINITY, f64::NEG_INFINITY);
                };
                let ends = match self.arc_end() {
                    Some(end) => vec![*start, end],
                    None => Vec::new(),
                };
                let extremes = [direction, -direction]
                    .into_iter()
                    .filter_map(|d| d.try_normalize())
                    .filter(|d| on_sweep(d.to_angle(), from, sweep, 0.))
                    .map(|d| centre + d * radius);
                range(&mut ends.into_iter().chain(extremes).map(along))
            }
        }
    }

    fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        let (x, y) = (self.extent(Vector2::X), self.extent(Vector2::Y));
        ([x.0, y.0], [x.1, y.1])
    }

    /// Adds the curve to `sketch`, which joins it to the others.
    fn add_to(
        &self,
        sketch: &mut golf_sketch::Sketch,
    ) -> core::result::Result<(), golf_sketch::SketchError> {
        match self {
            SketchCurve::Line { start, end } => {
                sketch.segment(*start, *end);
            }
            SketchCurve::Arc {
                centre,
                start,
                angle,
            } => {
                sketch.arc(*centre, *start, angle.to_radians())?;
            }
            SketchCurve::Circle { centre, radius } => {
                sketch.circle(*centre, *radius);
            }
            SketchCurve::Spline(curve) => {
                sketch.add(golf_sketch::Entity::Spline(curve.clone()));
            }
        }
        Ok(())
    }
}

/// The least and greatest of `p · direction` over the spline's points `p`.
fn spline_extent(curve: &Spline<Vector2>, direction: Vector2) -> (f64, f64) {
    let value = |h: &golf_core::nurbs::Homogeneous<Vector2>| (h.weighted / h.weight).dot(direction);
    let size = curve
        .homogeneous()
        .iter()
        .map(|h| value(h).abs())
        .fold(0., f64::max);
    let short = EXTENT_ROUNDING * size.max(1.);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut pieces = curve
        .bezier_segments()
        .into_iter()
        .map(|s| (s.points, 0))
        .collect::<Vec<_>>();
    while let Some((points, halvings)) = pieces.pop() {
        let ends = [&points[0], &points[points.len() - 1]].map(value);
        lo = lo.min(ends[0]).min(ends[1]);
        hi = hi.max(ends[0]).max(ends[1]);
        let (least, most) = points
            .iter()
            .map(value)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            });
        if (least < lo - short || most > hi + short) && halvings < EXTENT_HALVINGS {
            let (before, after) = golf_core::nurbs::bezier_split(&points, 0.5);
            pieces.push((before, halvings + 1));
            pieces.push((after, halvings + 1));
        }
    }
    (lo, hi)
}

/// Whether the angle `a` lies on the sweep from `from` turning `sweep` radians, within
/// `tolerance` radians of it.
fn on_sweep(a: f64, from: f64, sweep: f64, tolerance: f64) -> bool {
    let d = match sweep >= 0. {
        true => (a - from).rem_euclid(TAU),
        false => (from - a).rem_euclid(TAU),
    };
    d <= sweep.abs() + tolerance || d >= TAU - tolerance
}

/// The wire's curves moved by `isometry`, after reflecting them across the x axis where `flip`.
fn moved_wire(wire: &Wire, isometry: golf_spaces::Rigid<Isometry2>, flip: bool) -> Result<Wire> {
    let curves = wire
        .curves
        .iter()
        .map(|c| {
            let pcurve = match flip {
                true => UvMap::NegateV
                    .pcurve(&c.pcurve)
                    .map_err(|e| ModelError::new(ErrorKind::Failed, "sketch", e.to_string()))?,
                false => c.pcurve.clone(),
            };
            Ok(WireCurve {
                pcurve: pcurve.with_isometry(
                    isometry
                        .compose(pcurve.isometry())
                        .map_err(|e| ModelError::invalid("sketch", e.to_string()))?,
                ),
                reversed: c.reversed,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Wire {
        curves,
        closed: wire.closed,
    })
}

/// Whether two curves that share an end stay within [`JOIN`] of each other from that end to a
/// meeting: the curves meet tangentially, so one stays near the other for a while past the end.
/// Each range runs from the shared end to the meeting, and the curves are compared at the same
/// shares of it.
fn stays_together(a: &Pcurve, a_range: (f64, f64), b: &Pcurve, b_range: (f64, f64)) -> bool {
    (0..=TOGETHER_SAMPLES).all(|k| {
        let share = k as f64 / TOGETHER_SAMPLES as f64;
        let on = |pcurve: &Pcurve, (from, to): (f64, f64)| {
            pcurve.point(Umm(from + share * (to - from))).0
        };
        (on(a, a_range) - on(b, b_range)).length() <= JOIN
    })
}

/// The first two loops, by their places, where a curve crosses or touches another, or the same
/// loop twice; curves that follow one another in a loop may meet only at the end they share.
fn meeting(wires: &[Wire]) -> Option<(usize, usize)> {
    let curves = wires
        .iter()
        .enumerate()
        .flat_map(|(w, wire)| (0..wire.curves.len()).map(move |k| (w, k)))
        .collect::<Vec<_>>();
    let curve = |(w, k): (usize, usize)| &wires[w].curves[k];
    let ranged = curves
        .iter()
        .map(|&at| {
            let pcurve = &curve(at).pcurve;
            Ranged::new(pcurve, (0., pcurve.span()))
        })
        .collect::<Vec<_>>();
    let boxes = ranged
        .iter()
        .map(|r| r.aabb().map(|b| b.grown(JOIN)))
        .collect::<Vec<_>>();
    let allowed = |a: (usize, usize), b: (usize, usize), meet: &Meet<Vector2>| {
        let n = wires[a.0].curves.len();
        let follow = a.0 == b.0 && ((a.1 + 1) % n == b.1 || (b.1 + 1) % n == a.1);
        let (pa, pb) = (&curve(a).pcurve, &curve(b).pcurve);
        let at = |pcurve: &Pcurve, u: f64| pcurve.point(Umm(u)).0;
        // The parameters of each curve's end that the other curve's end is within `JOIN` of.
        let shared = [0., pa.span()]
            .into_iter()
            .flat_map(|ua| [0., pb.span()].into_iter().map(move |ub| (ua, ub)))
            .filter(|&(ua, ub)| (at(pa, ua) - at(pb, ub)).length() <= JOIN)
            .collect::<Vec<_>>();
        match meet {
            Meet::Point {
                a: ma,
                b: mb,
                point,
                ..
            } => {
                follow
                    && shared.iter().any(|&(ua, ub)| {
                        (at(pa, ua) - *point).length() <= AT_SHARED_END
                            || stays_together(pa, (ua, *ma), pb, (ub, *mb))
                    })
            }
            Meet::Overlap { .. } => false,
        }
    };
    if let Some(i) = (0..curves.len()).find(|&i| !ranged[i].self_intersections(JOIN).is_empty()) {
        return Some((curves[i].0, curves[i].0));
    }
    (0..curves.len()).find_map(|i| {
        (i + 1..curves.len()).find_map(|j| {
            let near = match (&boxes[i], &boxes[j]) {
                (Some(a), Some(b)) => a.overlaps(b),
                _ => false,
            };
            let meets = near
                && ranged[i]
                    .intersections(&ranged[j], JOIN)
                    .iter()
                    .any(|m| !allowed(curves[i], curves[j], m));
            meets.then_some((curves[i].0, curves[j].0))
        })
    })
}

/// Curves on a plane that bound an area. A point is inside the sketch where an odd number of its
/// loops are around it, so a loop inside another is a hole, and one inside a hole is an island.
#[derive(Clone, Debug)]
pub struct Sketch {
    plane: Plane,
    /// Closed, in the plane's coordinates, none crossing or touching another.
    wires: Vec<Wire>,
}

impl PartialEq for Sketch {
    fn eq(&self, other: &Self) -> bool {
        self.plane == other.plane
            && matches!((self.curves(), other.curves()), (Ok(a), Ok(b)) if a == b)
    }
}

impl Sketch {
    /// The sketch the closed loops the curves make bound, on the XY plane. Curves join where their
    /// ends are within a millionth of a millimetre; curves of no length, and loops that cross or
    /// touch themselves or each other, are refused.
    pub fn from_curves(curves: &[SketchCurve]) -> Result<Self> {
        Self::joined("sketch", curves)
    }

    fn joined(operation: &'static str, curves: &[SketchCurve]) -> Result<Self> {
        let invalid = |e: golf_sketch::SketchError| ModelError::invalid(operation, e.to_string());
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        curves
            .iter()
            .try_for_each(|c| c.add_to(&mut sketch))
            .map_err(invalid)?;
        let wires = golf_sketch::wires(&sketch, JOIN).map_err(invalid)?;
        if let Some(open) = wires.iter().find(|w| !w.closed) {
            let end = open.curves.last().map(|c| c.ends()[1]).unwrap_or_default();
            return Err(ModelError::invalid(
                operation,
                format!("the curves do not close: a run of them ends at {end:?}"),
            ));
        }
        match meeting(&wires) {
            Some((i, j)) if i == j => Err(ModelError::invalid(
                operation,
                "a loop crosses or touches itself",
            )),
            Some((i, _)) => Err(ModelError::invalid(
                operation,
                format!("loop {i} meets another loop"),
            )),
            None => Ok(Self {
                plane: Plane::XY,
                wires,
            }),
        }
    }

    /// The polygon through `corners`, in the order given, where they are. A corner within a
    /// millionth of a millimetre of the one before it, or of the first where it is the last, is
    /// left out. Fewer than three corners left, or sides that cross, are refused.
    pub fn polygon(corners: &[Point2]) -> Result<Self> {
        let mut corners = corners.to_vec();
        corners.dedup_by(|p, before| (*p - *before).length() <= JOIN);
        while let [first, .., last] = corners[..]
            && (last - first).length() <= JOIN
        {
            corners.pop();
        }
        if corners.len() < 3 {
            return Err(ModelError::invalid(
                "polygon",
                "a polygon needs three or more distinct corners",
            ));
        }
        let n = corners.len();
        let sides = (0..n)
            .map(|i| SketchCurve::Line {
                start: corners[i],
                end: corners[(i + 1) % n],
            })
            .collect::<Vec<_>>();
        Self::joined("polygon", &sides)
    }

    /// A rectangle about the origin.
    pub fn rectangle(width: f64, height: f64) -> Result<Self> {
        positive("rectangle", &[width, height])?;
        let (w, h) = (width / 2., height / 2.);
        Self::polygon(&[
            Point2::new(-w, -h),
            Point2::new(w, -h),
            Point2::new(w, h),
            Point2::new(-w, h),
        ])
    }

    /// A rectangle about the origin with its corners rounded to `radius`, which must be less than
    /// half each side.
    pub fn rounded_rectangle(width: f64, height: f64, radius: f64) -> Result<Self> {
        positive("rounded_rectangle", &[width, height, radius])?;
        if width <= 2. * radius || height <= 2. * radius {
            return Err(ModelError::invalid(
                "rounded_rectangle",
                "the width and height must be more than twice the radius",
            ));
        }
        let (w, h) = (width / 2. - radius, height / 2. - radius);
        let corners = [(w, -h), (w, h), (-w, h), (-w, -h)];
        let curves = corners
            .iter()
            .enumerate()
            .flat_map(|(k, &(x, y))| {
                let centre = Point2::new(x, y);
                let from = Vector2::from_angle(k as f64 * FRAC_PI_2 - FRAC_PI_2) * radius;
                let to = Vector2::from_angle(k as f64 * FRAC_PI_2) * radius;
                let (nx, ny) = corners[(k + 1) % 4];
                let next = Point2::new(nx, ny) + Vector2::from_angle(k as f64 * FRAC_PI_2) * radius;
                [
                    SketchCurve::Arc {
                        centre,
                        start: centre + from,
                        angle: 90.,
                    },
                    SketchCurve::Line {
                        start: centre + to,
                        end: next,
                    },
                ]
            })
            .collect::<Vec<_>>();
        Self::joined("rounded_rectangle", &curves)
    }

    /// A circle about the origin.
    pub fn circle(radius: f64) -> Result<Self> {
        positive("circle", &[radius])?;
        Self::joined(
            "circle",
            &[SketchCurve::Circle {
                centre: Point2::ZERO,
                radius,
            }],
        )
    }

    /// A regular polygon in the circle of `radius` about the origin, with a corner on the x axis.
    pub fn regular_polygon(radius: f64, sides: usize) -> Result<Self> {
        positive("regular_polygon", &[radius])?;
        if sides < 3 {
            return Err(ModelError::invalid(
                "regular_polygon",
                "a regular polygon needs three or more sides",
            ));
        }
        let corners = (0..sides)
            .map(|i| Point2::from_angle(TAU * i as f64 / sides as f64) * radius)
            .collect::<Vec<_>>();
        Self::polygon(&corners)
    }

    /// A slot along the x axis about the origin: two half circles `width` across, their centres
    /// `centre_distance` apart, joined by straight sides; a circle where the distance is zero.
    pub fn slot(centre_distance: f64, width: f64) -> Result<Self> {
        positive("slot", &[width])?;
        if !(centre_distance >= 0. && centre_distance.is_finite()) {
            return Err(ModelError::invalid(
                "slot",
                "the distance between the centres cannot be negative",
            ));
        }
        let r = width / 2.;
        if centre_distance == 0. {
            return Self::circle(r);
        }
        let c = centre_distance / 2.;
        let (right, left) = (Point2::new(c, 0.), Point2::new(-c, 0.));
        Self::joined(
            "slot",
            &[
                SketchCurve::Line {
                    start: Point2::new(-c, -r),
                    end: Point2::new(c, -r),
                },
                SketchCurve::Arc {
                    centre: right,
                    start: Point2::new(c, -r),
                    angle: 180.,
                },
                SketchCurve::Line {
                    start: Point2::new(c, r),
                    end: Point2::new(-c, r),
                },
                SketchCurve::Arc {
                    centre: left,
                    start: Point2::new(-c, r),
                    angle: 180.,
                },
            ],
        )
    }

    /// A slot along the x axis about the origin, `length` long overall and `width` across.
    pub fn slot_overall(length: f64, width: f64) -> Result<Self> {
        if length < width {
            return Err(ModelError::invalid(
                "slot_overall",
                "a slot cannot be shorter than it is wide",
            ));
        }
        Self::slot(length - width, width)
    }

    /// A trapezoid about the origin: its bottom side `width` long, `height` high, its sides at
    /// these inner angles in degrees to the bottom.
    pub fn trapezoid(width: f64, height: f64, left_angle: f64, right_angle: f64) -> Result<Self> {
        positive("trapezoid", &[width, height])?;
        if ![left_angle, right_angle]
            .iter()
            .all(|a| *a > 0. && *a < 180.)
        {
            return Err(ModelError::invalid(
                "trapezoid",
                "the angles are not between 0 and 180 degrees",
            ));
        }
        let inset = |angle: f64| match angle == 90. {
            true => 0.,
            false => height / golf_spaces::real::tan(angle.to_radians()),
        };
        let (left, right) = (inset(left_angle), inset(right_angle));
        let (w, h) = (width / 2., height / 2.);
        if width - left - right <= 0. {
            return Err(ModelError::invalid(
                "trapezoid",
                "the angles leave the top side with no length",
            ));
        }
        Self::polygon(&[
            Point2::new(-w, -h),
            Point2::new(w, -h),
            Point2::new(w - right, h),
            Point2::new(-w + left, h),
        ])
    }

    /// The plane the sketch lies on.
    pub fn plane(&self) -> &Plane {
        &self.plane
    }

    /// Each curve of the sketch placed on its plane, as a curve in space over its own span.
    pub(crate) fn free_curves(
        &self,
    ) -> Result<Vec<golf_core::geometry::Placed<golf_core::geometry::Curve<golf_spaces::Vector3>>>>
    {
        self.space_curves()?
            .into_iter()
            .map(|(curve, _)| {
                let (free, placement) = curve.as_free().ok_or_else(|| {
                    ModelError::unsupported("project", "a sketch curve with no form in space")
                })?;
                Ok(golf_core::geometry::Placed::new(
                    free.into_owned(),
                    placement,
                ))
            })
            .collect()
    }

    /// Each curve of the sketch placed on its plane, with the range of its `u` the sketch uses.
    pub(crate) fn space_curves(
        &self,
    ) -> Result<Vec<(golf_core::geometry::SpaceCurve, (f64, f64))>> {
        let surface = std::sync::Arc::new(golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
            self.plane.isometry()?,
        ));
        self.wires
            .iter()
            .flat_map(|w| &w.curves)
            .map(|c| {
                let span = c.pcurve.span();
                let curve = golf_core::geometry::SpaceCurve::on_surface(
                    surface.clone(),
                    c.pcurve.clone().rebased(),
                )
                .map_err(ModelError::geometry)?;
                Ok((curve, (0., span)))
            })
            .collect()
    }

    /// The sketch's curves, loop by loop, each in the direction its loop runs.
    pub fn curves(&self) -> Result<Vec<SketchCurve>> {
        self.wires
            .iter()
            .flat_map(|w| w.curves.iter().map(sketch_curve))
            .collect()
    }

    /// The box round the curves in the plane's coordinates, as its lowest and highest corners;
    /// infinite and inside out for a sketch with no curves.
    pub fn bounds(&self) -> Result<([f64; 2], [f64; 2])> {
        Ok(self.curves()?.iter().map(SketchCurve::bounds).fold(
            ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]),
            |(lo, hi), (a, b)| {
                (
                    [lo[0].min(a[0]), lo[1].min(a[1])],
                    [hi[0].max(b[0]), hi[1].max(b[1])],
                )
            },
        ))
    }

    /// The area inside the sketch, in square millimetres.
    pub fn area(&self) -> f64 {
        golf_sketch::regions(&self.wires)
            .iter()
            .map(golf_sketch::Region::area)
            .sum()
    }

    /// The least and greatest signed distances of the curves from the line through `origin` along
    /// the unit `direction`, positive to its left.
    pub(crate) fn side_range(&self, origin: Point2, direction: Vector2) -> Result<(f64, f64)> {
        let across = direction.perp();
        let offset = origin.dot(across);
        Ok(self
            .curves()?
            .iter()
            .map(|c| c.extent(across))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| {
                (lo.min(a - offset), hi.max(b - offset))
            }))
    }

    /// The sketch moved in its plane so that its box is aligned as `align` says along the plane's
    /// x and y axes.
    pub fn aligned(&self, align: [Option<Align>; 2]) -> Result<Self> {
        if self.wires.is_empty() {
            return Ok(self.clone());
        }
        let (lo, hi) = self.bounds()?;
        let [dx, dy] = align_offset(lo, hi, align);
        self.translated(dx, dy)
    }

    /// The same sketch on its plane facing the other way: its curves reflected across the plane's
    /// x axis, so that each stays where it is in space.
    pub(crate) fn turned_over(&self) -> Result<Self> {
        let plane = Plane::new(self.plane.origin, self.plane.x_dir, -self.plane.z_dir)?;
        Ok(Self {
            plane,
            wires: self
                .wires
                .iter()
                .map(|w| moved_wire(w, golf_spaces::Rigid::IDENTITY, true))
                .collect::<Result<Vec<_>>>()?,
        })
    }

    /// The sketch moved in its plane by `x` and `y`.
    pub fn translated(&self, x: f64, y: f64) -> Result<Self> {
        self.moved_in_plane(Isometry2::from_parts(
            Vector2::new(x, y),
            Rotation2::IDENTITY,
        ))
    }

    /// The sketch turned in its plane by `angle` degrees about the plane's origin.
    pub fn rotated(&self, angle: f64) -> Result<Self> {
        self.moved_in_plane(Isometry2::from_parts(
            Vector2::ZERO,
            Rotation2::new(angle.to_radians()),
        ))
    }

    fn moved_in_plane(&self, isometry: Isometry2) -> Result<Self> {
        let isometry = golf_spaces::Rigid::new(isometry)
            .map_err(|e| ModelError::invalid("sketch", e.to_string()))?;
        Ok(Self {
            plane: self.plane,
            wires: self
                .wires
                .iter()
                .map(|w| moved_wire(w, isometry, false))
                .collect::<Result<_>>()?,
        })
    }

    /// The sketch with its plane moved by `location`, in world coordinates.
    pub fn moved(&self, location: &Location) -> Result<Self> {
        Ok(Self {
            plane: self.plane.moved(location)?,
            wires: self.wires.clone(),
        })
    }

    /// The sketch placed on `plane` as it is on the XY plane: its plane is taken as given in
    /// `plane`'s coordinates.
    pub fn placed_on(&self, plane: &Plane) -> Result<Self> {
        Ok(Self {
            plane: plane.moved_local(&self.plane.location()?)?,
            wires: self.wires.clone(),
        })
    }

    /// The other sketch's wires in this sketch's coordinates; its plane must be this one, facing
    /// either way.
    fn wires_of(&self, other: &Sketch, operation: &'static str) -> Result<Vec<Wire>> {
        let normal = self.plane.z_dir.dot(other.plane.z_dir);
        let offset = self.plane.to_local(other.plane.origin).z;
        if (normal.abs() - 1.).abs() > ANGULAR_TOLERANCE || offset.abs() > JOIN {
            return Err(ModelError::invalid(
                operation,
                "the sketches are on different planes",
            ));
        }
        let flip = normal < 0.;
        // Where a point of the other sketch, reflected across its x axis first where the planes
        // face apart, lies in this one.
        let map = |p: Point2| {
            let p = match flip {
                true => Point2::new(p.x, -p.y),
                false => p,
            };
            let local = self
                .plane
                .to_local(other.plane.to_world(Point3::new(p.x, p.y, 0.)));
            Point2::new(local.x, local.y)
        };
        let origin = map(Point2::ZERO);
        let x = map(Point2::X) - origin;
        let isometry =
            Isometry2::from_parts(origin, Rotation2::new(golf_spaces::real::atan2(x.y, x.x)));
        let isometry = golf_spaces::Rigid::new(isometry)
            .map_err(|e| ModelError::invalid(operation, e.to_string()))?;
        other
            .wires
            .iter()
            .map(|w| moved_wire(w, isometry, flip))
            .collect()
    }

    /// This sketch and `other` (in this one's coordinates) combined by `op`.
    fn combined(
        &self,
        other: &Sketch,
        operation: &'static str,
        op: golf_sketch::Combine,
    ) -> Result<Self> {
        let theirs = self.wires_of(other, operation)?;
        let out = golf_sketch::combine(
            &golf_sketch::regions(&self.wires),
            &golf_sketch::regions(&theirs),
            op,
            JOIN,
        )
        .map_err(|e| match e {
            golf_sketch::SketchError::Geometry(GeometryError::UnsupportedCurve) => {
                ModelError::unsupported(operation, "combining these curves")
            }
            golf_sketch::SketchError::Sliver => ModelError::invalid(operation, e.to_string()),
            e => ModelError::new(ErrorKind::Failed, operation, e.to_string()),
        })?;
        Ok(self.with_regions(out))
    }

    /// The sketch on this one's plane bounded by `regions`, in its coordinates.
    fn with_regions(&self, regions: Vec<golf_sketch::Region>) -> Self {
        Self {
            plane: self.plane,
            wires: regions
                .into_iter()
                .flat_map(|r| core::iter::once(r.outer).chain(r.holes))
                .collect(),
        }
    }

    /// The area inside either sketch. The sketches must be on one plane.
    pub fn fuse(&self, other: &Sketch) -> Result<Self> {
        self.combined(other, "fuse", golf_sketch::Combine::Fuse)
    }

    /// The area inside this sketch and outside `other`.
    pub fn cut(&self, other: &Sketch) -> Result<Self> {
        self.combined(other, "cut", golf_sketch::Combine::Cut)
    }

    /// The area inside both sketches.
    pub fn intersect(&self, other: &Sketch) -> Result<Self> {
        self.combined(other, "intersect", golf_sketch::Combine::Intersect)
    }

    /// This sketch fused with each of `others`.
    pub fn fuse_all(&self, others: &[Sketch]) -> Result<Self> {
        others
            .iter()
            .try_fold(self.clone(), |all, other| all.fuse(other))
    }

    /// This sketch with each of `others` cut from it.
    pub fn cut_all(&self, others: &[Sketch]) -> Result<Self> {
        others
            .iter()
            .try_fold(self.clone(), |all, other| all.cut(other))
    }

    /// The sketch moved to each location, given in its plane's coordinates, and fused.
    pub fn placed_at(&self, locations: &[Location]) -> Result<Self> {
        if locations.is_empty() {
            return Err(ModelError::invalid(
                "placed_at",
                "no locations to place the sketch at",
            ));
        }
        let copies = locations
            .iter()
            .map(|l| {
                Ok(Self {
                    plane: self.plane.moved_local(l)?,
                    wires: self.wires.clone(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let empty = Self {
            plane: self.plane,
            wires: Vec::new(),
        };
        empty.fuse_all(&copies)
    }

    /// The sketch with each corner of its outlines and holes, where the curves either side meet at
    /// an angle, rounded by an arc of `radius` touching both, whether they are lines, arcs or
    /// splines. A radius too large for the curves beside a corner is refused.
    pub fn fillet_corners(&self, radius: f64) -> Result<Self> {
        let op = "fillet_corners";
        positive(op, &[radius])?;
        let out =
            golf_sketch::fillet_corners(&self.regions(op)?, radius, JOIN).map_err(|e| match e {
                golf_sketch::SketchError::Crossing => {
                    ModelError::invalid(op, "an arc crosses another loop, or leaves a hole outside")
                }
                e => sketch_error(op, e),
            })?;
        Ok(self.with_regions(out))
    }

    /// The sketch grown by `distance`, or shrunk where it is negative, with arcs at the corners
    /// the outline moves away from. Areas that grow into each other become one, and parts
    /// narrower than twice the distance shrink to nothing; a sketch with nothing left is refused.
    /// A spline or ellipse moves as a cubic within the join distance of its offset.
    pub fn offset(&self, distance: f64) -> Result<Self> {
        let op = "offset";
        let out = golf_sketch::offset(&self.regions(op)?, distance, JOIN)
            .map_err(|e| sketch_error(op, e))?;
        Ok(self.with_regions(out))
    }

    /// The sketch grown by `distance`, as [`offset`](Self::offset) grows it, with the corners the
    /// outline moves away from filled by `corners`: [`Corners::Extend`] runs a line on along each
    /// moved curve to where the two meet.
    pub fn offset_with(&self, distance: f64, corners: Corners) -> Result<Self> {
        let op = "offset_with";
        let out = golf_sketch::offset_with(&self.regions(op)?, distance, corners, JOIN)
            .map_err(|e| sketch_error(op, e))?;
        Ok(self.with_regions(out))
    }

    /// The band `width` wide along the sketch's outlines and holes: inside the sketch, outside
    /// it, or both, the outer edge of the band moved as [`Sketch::offset_with`] moves it. Where
    /// the sketch shrunk by `width` leaves nothing, the inside band is the whole sketch. A width
    /// that is not positive is refused.
    pub fn outline(&self, width: f64, side: OutlineSide, corners: Corners) -> Result<Self> {
        let op = "outline";
        positive(op, &[width])?;
        let regions = self.regions(op)?;
        let moved =
            |distance: f64| match golf_sketch::offset_with(&regions, distance, corners, JOIN) {
                Ok(out) => Ok(Some(out)),
                Err(golf_sketch::SketchError::Empty) => Ok(None),
                Err(e) => Err(sketch_error(op, e)),
            };
        let (outer, inner) = match side {
            OutlineSide::Inside => (Some(regions.clone()), moved(-width)?),
            OutlineSide::Outside => (moved(width)?, Some(regions.clone())),
            OutlineSide::Both => (moved(width)?, moved(-width)?),
        };
        let outer =
            outer.ok_or_else(|| ModelError::invalid(op, "nothing is left of the sketch"))?;
        let band = match inner {
            None => outer,
            Some(inner) => golf_sketch::combine(&outer, &inner, golf_sketch::Combine::Cut, JOIN)
                .map_err(|e| sketch_error(op, e))?,
        };
        Ok(self.with_regions(band))
    }

    /// The part of the sketch on one side of the line through `through` along `direction`, in the
    /// plane's coordinates: its left for [`Keep::Above`], its right for [`Keep::Below`]. Keeping
    /// both sides, and a side with nothing on it, are refused.
    pub fn split(&self, through: Point2, direction: Vector2, keep: Keep) -> Result<Self> {
        let op = "split";
        let along = direction
            .try_normalize()
            .ok_or_else(|| ModelError::invalid(op, "the line's direction has no length"))?;
        let across = match keep {
            Keep::Above => along.perp(),
            Keep::Below => -along.perp(),
            Keep::Both => return Err(ModelError::invalid(op, "a split keeps one side")),
        };
        // A sketch with no area is refused before its bounds are used.
        self.regions(op)?;
        // A rectangle on the kept side of the line, reaching past the sketch every way: no point of
        // it is further from `through` than the box's centre is, and half the box's diagonal more.
        let (lo, hi) = self.bounds()?;
        let (lo, hi) = (Point2::new(lo[0], lo[1]), Point2::new(hi[0], hi[1]));
        let reach = (through - (lo + hi) / 2.).length() + (hi - lo).length();
        let side = Sketch::polygon(&[
            through - along * reach,
            through + along * reach,
            through + along * reach + across * reach,
            through - along * reach + across * reach,
        ])?;
        let side = Self {
            plane: self.plane,
            wires: side.wires,
        };
        let out = self.intersect(&side)?;
        match out.wires.is_empty() {
            true => Err(ModelError::invalid(
                op,
                "the sketch has nothing on that side of the line",
            )),
            false => Ok(out),
        }
    }

    /// The regions the kernel builds from: outer wires and their holes, in the plane's
    /// coordinates.
    pub(crate) fn regions(&self, operation: &'static str) -> Result<Vec<golf_sketch::Region>> {
        match self.wires.is_empty() {
            true => Err(ModelError::invalid(operation, "the sketch bounds no area")),
            false => Ok(golf_sketch::regions(&self.wires)),
        }
    }

    /// The open wires, which only a [`Chain`]'s sketch holds.
    pub(crate) fn chains(&self) -> Vec<&Wire> {
        self.wires.iter().filter(|w| !w.closed).collect()
    }

    /// The record a part keeps for the sketch, or for a chain's where `kind` says so.
    pub(crate) fn profile(
        &self,
        kind: golf_core::part::ProfileKind,
    ) -> Result<golf_core::part::Profile> {
        use golf_core::part::ProfileCurve;
        use golf_core::part::ProfileWire;
        Ok(golf_core::part::Profile {
            kind,
            plane: self.plane.isometry()?,
            wires: self
                .wires
                .iter()
                .map(|w| ProfileWire {
                    curves: w
                        .curves
                        .iter()
                        .map(|c| ProfileCurve {
                            pcurve: std::sync::Arc::new(c.pcurve.clone()),
                            reversed: c.reversed,
                        })
                        .collect(),
                    closed: w.closed,
                })
                .collect(),
        })
    }

    /// The sketch a part's `profile` records.
    pub(crate) fn from_profile(profile: &golf_core::part::Profile) -> Result<Self> {
        Ok(Self {
            plane: Plane::from_location(&Location::from_pose(*profile.plane.raw())?),
            wires: profile
                .wires
                .iter()
                .map(|w| Wire {
                    curves: w
                        .curves
                        .iter()
                        .map(|c| WireCurve {
                            pcurve: (*c.pcurve).clone(),
                            reversed: c.reversed,
                        })
                        .collect(),
                    closed: w.closed,
                })
                .collect(),
        })
    }
}

/// Curves on a plane joined end to end into one open chain, which bounds no area: a profile for
/// the open builders, which sweep it into a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    /// Holds one open wire.
    pub(crate) sketch: Sketch,
}

impl Chain {
    /// The chain the curves make on the XY plane, joined where their ends are within a millionth of
    /// a millimetre. Curves that close a loop, that make more than one chain, that cross or touch
    /// away from where they join, or of no length, are refused.
    pub fn from_curves(curves: &[SketchCurve]) -> Result<Self> {
        let operation = "chain";
        let invalid = |e: golf_sketch::SketchError| ModelError::invalid(operation, e.to_string());
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        curves
            .iter()
            .try_for_each(|c| c.add_to(&mut sketch))
            .map_err(invalid)?;
        let wires = golf_sketch::wires(&sketch, JOIN).map_err(invalid)?;
        match wires.as_slice() {
            [w] if !w.closed => {}
            [_] => {
                return Err(ModelError::invalid(
                    operation,
                    "the curves close a loop: a sketch holds closed curves",
                ));
            }
            _ => {
                return Err(ModelError::invalid(
                    operation,
                    "the curves make more than one chain",
                ));
            }
        }
        if meeting(&wires).is_some() {
            return Err(ModelError::invalid(
                operation,
                "the chain crosses or touches itself",
            ));
        }
        Ok(Self {
            sketch: Sketch {
                plane: Plane::XY,
                wires,
            },
        })
    }

    /// The straight lines through `points` in the order given. A point within a millionth of a
    /// millimetre of the one before it is left out; fewer than two points left are refused.
    pub fn polyline(points: &[Point2]) -> Result<Self> {
        let mut points = points.to_vec();
        points.dedup_by(|p, before| (*p - *before).length() <= JOIN);
        if points.len() < 2 {
            return Err(ModelError::invalid(
                "polyline",
                "a polyline needs two or more distinct points",
            ));
        }
        let lines = points
            .windows(2)
            .map(|w| SketchCurve::Line {
                start: w[0],
                end: w[1],
            })
            .collect::<Vec<_>>();
        Self::from_curves(&lines)
    }

    /// The plane the chain lies on.
    pub fn plane(&self) -> &Plane {
        self.sketch.plane()
    }

    /// The chain's curves from its start to its end, each in the direction the chain runs.
    pub fn curves(&self) -> Result<Vec<SketchCurve>> {
        self.sketch.curves()
    }

    /// Where the chain starts and ends, in its plane's coordinates.
    pub(crate) fn ends(&self) -> Option<[Point2; 2]> {
        let curves = &self.sketch.wires.first()?.curves;
        Some([curves.first()?.ends()[0], curves.last()?.ends()[1]])
    }

    /// The chain placed on `plane` as it is on the XY plane, as [`Sketch::placed_on`] places a
    /// sketch.
    pub fn placed_on(&self, plane: &Plane) -> Result<Self> {
        Ok(Self {
            sketch: self.sketch.placed_on(plane)?,
        })
    }

    /// The chain with its plane moved by `location`, in world coordinates.
    pub fn moved(&self, location: &Location) -> Result<Self> {
        Ok(Self {
            sketch: self.sketch.moved(location)?,
        })
    }

    /// The chain moved in its plane by `x` and `y`.
    pub fn translated(&self, x: f64, y: f64) -> Result<Self> {
        Ok(Self {
            sketch: self.sketch.translated(x, y)?,
        })
    }

    /// The chain turned in its plane by `angle` degrees about the plane's origin.
    pub fn rotated(&self, angle: f64) -> Result<Self> {
        Ok(Self {
            sketch: self.sketch.rotated(angle)?,
        })
    }

    /// The chain moved `distance` to its left, seen from the side the plane's normal points to, or
    /// to its right where `distance` is negative. Each curve moves to the points that far from it;
    /// where the moved curves part at a corner, `corners` fills the gap, and the chain's ends get
    /// nothing. The moved curves are cut where they cross, and the parts nearer the chain than the
    /// distance are left out, as are stretches where two moved curves lie on one another running
    /// opposite ways, as along a slot twice the distance wide. The rest join end to end into chains
    /// that run the chain's way, and parts that join into a loop are a sketch each. Where a chain
    /// or loop so joined touches itself without crossing, as where a neck is twice the distance
    /// wide, it is split there, and the part between its passes through the touch is a loop of its
    /// own; one that still crosses or lies on itself is refused. A spline moves as a cubic within
    /// the join distance of its offset. Nothing left is an empty offset.
    pub fn offset(&self, distance: f64, corners: Corners) -> Result<ChainOffset> {
        self.offset_to("offset", distance, golf_sketch::Sides::Left, corners)
    }

    /// [`Chain::offset`] to both sides at once: `distance` to the left and to the right, the two
    /// sides cut against each other. A distance that is not positive is refused.
    pub fn offset_both(&self, distance: f64, corners: Corners) -> Result<ChainOffset> {
        let op = "offset_both";
        positive(op, &[distance])?;
        self.offset_to(op, distance, golf_sketch::Sides::Both, corners)
    }

    fn offset_to(
        &self,
        operation: &'static str,
        distance: f64,
        sides: golf_sketch::Sides,
        corners: Corners,
    ) -> Result<ChainOffset> {
        let wires = self.sketch.chains();
        let options = golf_sketch::OffsetOptions {
            distance,
            corners,
            tolerance: JOIN,
        };
        let sides = wires.iter().map(|&w| (w, sides)).collect::<Vec<_>>();
        let out =
            golf_sketch::offset_wires(&sides, &options).map_err(|e| sketch_error(operation, e))?;
        let pieces = out
            .pieces
            .iter()
            .map(|p| p.path.pcurve(JOIN))
            .collect::<core::result::Result<Vec<_>, _>>()
            .map_err(|e| sketch_error(operation, e))?;
        let raw =
            golf_sketch::raw_offsets(&sides, &options).map_err(|e| sketch_error(operation, e))?;
        let pieces = without_doubled(operation, pieces, &raw.pieces)?;
        let mut found = ChainOffset {
            chains: Vec::new(),
            loops: Vec::new(),
        };
        for joined in golf_sketch::offset_chains(&pieces, JOIN) {
            for wire in split_at_touches(operation, joined)? {
                let closed = wire.closed;
                let sketch = Sketch {
                    plane: self.sketch.plane,
                    wires: vec![wire],
                };
                match closed {
                    true => found.loops.push(sketch),
                    false => found.chains.push(Chain { sketch }),
                }
            }
        }
        Ok(found)
    }
}

/// `pieces` less their stretches that a curve of `raw` runs along the other way, within [`JOIN`]:
/// there the offset is two moved curves on top of one another, bounding nothing between them.
fn without_doubled(
    operation: &'static str,
    pieces: Vec<Pcurve>,
    raw: &[golf_sketch::OffsetPiece],
) -> Result<Vec<Pcurve>> {
    let raw = raw
        .iter()
        .map(|r| Ranged::new(&r.path, r.path.range()))
        .collect::<Vec<_>>();
    let raw_boxes = raw
        .iter()
        .map(|r| r.aabb().map(|b| b.grown(JOIN)))
        .collect::<Vec<_>>();
    let mut kept = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let (lo, hi) = piece.domain();
        let ranged = Ranged::new(&piece, (lo.0, hi.0));
        let doubled = match ranged.aabb().map(|b| b.grown(JOIN)) {
            None => Vec::new(),
            Some(own) => raw
                .iter()
                .zip(&raw_boxes)
                .filter(|(_, b)| b.as_ref().is_some_and(|b| b.overlaps(&own)))
                .flat_map(|(r, _)| ranged.intersections(r, JOIN))
                .filter_map(|m| match m {
                    Meet::Overlap { a, b } if (a.1 - a.0) * (b.1 - b.0) < 0. => {
                        Some((a.0.min(a.1), a.0.max(a.1)))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>(),
        };
        if doubled.is_empty() {
            kept.push(piece);
            continue;
        }
        let mut from = lo.0;
        let mut stretches = doubled;
        stretches.sort_by(|x, y| x.0.total_cmp(&y.0));
        for (start, end) in stretches.into_iter().chain([(hi.0, hi.0)]) {
            if start > from && longer_than_join(&piece, from, start) {
                kept.push(
                    piece
                        .piece(from, start)
                        .map_err(|e| ModelError::invalid(operation, e.to_string()))?
                        .rebased(),
                );
            }
            from = from.max(end);
        }
    }
    Ok(kept)
}

/// Whether `pcurve` from `from` to `to` is longer than [`JOIN`], as the chords between its
/// leaves' ends, which are no longer than it, measure it.
fn longer_than_join(pcurve: &Pcurve, from: f64, to: f64) -> bool {
    pcurve
        .chord_leaves((from, to))
        .iter()
        .map(|l| (l.ends[1] - l.ends[0]).length())
        .sum::<f64>()
        > JOIN
}

/// `wire` split where two of its curves that do not follow one another touch: the part from one
/// pass through the touch to the next is a loop, and the rest keeps the wire's ends, or is a loop
/// too where the wire is closed. The part that holds the wire's start comes first; a part that
/// still crosses or touches itself is refused.
fn split_at_touches(operation: &'static str, wire: Wire) -> Result<Vec<Wire>> {
    let Some((i, ua, j, ub)) = touch(&wire) else {
        if meeting(core::slice::from_ref(&wire)).is_some() {
            return Err(ModelError::invalid(
                operation,
                "an offset crosses itself, or meets itself along a stretch",
            ));
        }
        return Ok(vec![wire]);
    };
    let (i0, i1) = split_curve(operation, &wire.curves[i], ua)?;
    let (j0, j1) = split_curve(operation, &wire.curves[j], ub)?;
    let c = &wire.curves;
    let rest = Wire {
        curves: c[..i]
            .iter()
            .cloned()
            .chain(i0)
            .chain(j1)
            .chain(c[j + 1..].iter().cloned())
            .collect(),
        closed: wire.closed,
    };
    let looped = Wire {
        curves: i1
            .into_iter()
            .chain(c[i + 1..j].iter().cloned())
            .chain(j0)
            .collect(),
        closed: true,
    };
    let mut parts = Vec::new();
    for part in [rest, looped] {
        if !part.curves.is_empty() {
            parts.extend(split_at_touches(operation, part)?);
        }
    }
    Ok(parts)
}

/// The first curves `i < j` of `wire`, by their places, that do not follow one another and meet at
/// a point where the wire touches itself rather than crosses, with the parameters of the point on
/// each: where the curves meet with parallel tangents, or where the wire's two passes through the
/// point, each two arms out of it, do not cross.
fn touch(wire: &Wire) -> Option<(usize, f64, usize, f64)> {
    let n = wire.curves.len();
    let ranged = wire
        .curves
        .iter()
        .map(|c| {
            let (lo, hi) = c.pcurve.domain();
            Ranged::new(&c.pcurve, (lo.0, hi.0))
        })
        .collect::<Vec<_>>();
    (0..n).find_map(|i| {
        (i + 2..n)
            .filter(|&j| !(wire.closed && i == 0 && j == n - 1))
            .find_map(|j| {
                ranged[i]
                    .intersections(&ranged[j], JOIN)
                    .into_iter()
                    .find_map(|m| match m {
                        Meet::Point {
                            a,
                            b,
                            point,
                            touching,
                            ..
                        } => {
                            let apart = || {
                                let (pa, pb) = (arms(wire, i, a, point)?, arms(wire, j, b, point)?);
                                crossing(pa, pb).map(|crosses| !crosses)
                            };
                            (touching || apart() == Some(true)).then_some((i, a, j, b))
                        }
                        Meet::Overlap { .. } => None,
                    })
            })
    })
}

/// A unit direction out of a point of a wire, with the most its angle can be from the exact one by
/// rounding.
type Arm = (Vector2, f64);

/// The two directions the wire leaves `point` in along its pass through it at `u` on curve `k`:
/// both ways along the curve where the point is inside it, or along the curve and the curve that
/// follows it, or comes before it, where the point is within [`JOIN`] of an end. `None` where the
/// point is an open wire's end, or a tangent there has no direction.
fn arms(wire: &Wire, k: usize, u: f64, point: Vector2) -> Option<[Arm; 2]> {
    let n = wire.curves.len();
    let curve = &wire.curves[k];
    let (lo, hi) = curve.pcurve.domain();
    let at = |c: &WireCurve, u: f64| c.pcurve.point(Umm(u)).0;
    let from_lo = (at(curve, lo.0) - point).length();
    let from_hi = (at(curve, hi.0) - point).length();
    // The arm along `c` out of its start where `start`, else out of its end, the way it runs.
    let arm = |c: &WireCurve, start: bool| {
        let (lo, hi) = c.pcurve.domain();
        let (u, sign) = if start { (lo.0, 1.) } else { (hi.0, -1.) };
        direction(c.pcurve.tangent(Umm(u)) * sign, at(c, u))
    };
    if from_lo.min(from_hi) > JOIN {
        let along = direction(curve.pcurve.tangent(Umm(u)), point)?;
        return Some([along, (-along.0, along.1)]);
    }
    let at_lo = from_lo <= from_hi;
    // The end at `lo` is where the wire enters the curve, unless the wire runs it backwards.
    let entry = at_lo != curve.reversed;
    let neighbour = match (entry, wire.closed) {
        (true, _) if k > 0 => k - 1,
        (true, true) => n - 1,
        (false, _) if k + 1 < n => k + 1,
        (false, true) => 0,
        _ => return None,
    };
    let other = &wire.curves[neighbour];
    // The neighbour's end at the point: its exit where it comes before, its entry where it follows.
    let other_lo = entry == other.reversed;
    Some([arm(curve, at_lo)?, arm(other, other_lo)?])
}

/// `tangent` at `point` as a unit direction, with the error of its angle: the rounding of the
/// coordinates it is computed among, over its length, and of the unit vector.
fn direction(tangent: Vector2, point: Vector2) -> Option<Arm> {
    let length = tangent.length();
    let error = rounding::of(1. + rounding::size_of([point]) / length);
    tangent.try_normalize_over(error).map(|unit| (unit, error))
}

/// Whether the pass with arms `b` crosses the pass with arms `a` at the point they share: whether
/// one of `b`'s arms is in each of the two angles `a`'s arms part the turn round the point into.
/// `None` where an arm is within its rounding of another, as where the passes are tangent there.
fn crossing([(a0, e0), (a1, e1)]: [Arm; 2], b: [Arm; 2]) -> Option<bool> {
    // The angle anticlockwise from `a0` to `v`, in [0, 2π).
    let turn = |v: Vector2| {
        let angle = real::atan2(a0.perp_dot(v), a0.dot(v));
        if angle < 0. { angle + TAU } else { angle }
    };
    let arithmetic = rounding::of(TAU);
    let apart = |angle: f64, error: f64| angle > error && angle < TAU - error;
    let span = turn(a1);
    if !apart(span, e0 + e1 + arithmetic) {
        return None;
    }
    let inside = |(v, e): Arm| {
        let angle = turn(v);
        let near_a0 = e0 + e + arithmetic;
        let near_a1 = near_a0 + e1 + arithmetic;
        (apart(angle, near_a0) && (angle - span).abs() > near_a1).then_some(angle < span)
    };
    Some(inside(b[0])? != inside(b[1])?)
}

/// `curve` cut at `u`, its parameter, into the parts before and after it the way the wire runs;
/// a part no longer than [`JOIN`] ([`longer_than_join`]) is left out. Each part's parameters start
/// at zero.
fn split_curve(
    operation: &'static str,
    curve: &WireCurve,
    u: f64,
) -> Result<(Option<WireCurve>, Option<WireCurve>)> {
    let (lo, hi) = curve.pcurve.domain();
    let part = |from: f64, to: f64| -> Result<Option<WireCurve>> {
        if to <= from || !longer_than_join(&curve.pcurve, from, to) {
            return Ok(None);
        }
        let pcurve = curve
            .pcurve
            .piece(from, to)
            .map_err(|e| ModelError::invalid(operation, e.to_string()))?
            .rebased();
        Ok(Some(WireCurve {
            pcurve,
            reversed: curve.reversed,
        }))
    };
    let (before, after) = (part(lo.0, u)?, part(u, hi.0)?);
    Ok(match curve.reversed {
        false => (before, after),
        true => (after, before),
    })
}

/// What [`Chain::offset`] and [`Chain::offset_both`] leave: the parts that join into open chains,
/// and those that join into loops.
#[derive(Clone, Debug, PartialEq)]
pub struct ChainOffset {
    /// In the order of their first parts; each runs the chain's way.
    pub chains: Vec<Chain>,
    /// A sketch for each loop, in the order of their first parts; its curves run the chain's way.
    pub loops: Vec<Sketch>,
}

/// The parts of `curves` at least `distance` from every curve of `chains`, the sign of the
/// distance aside: each curve is cut where it crosses itself or another, and where it passes that
/// distance from a chain, and the parts nearer a chain are left out. Of parts that are the same
/// the first is kept, and parts no longer than the join distance are left out. The curves are in
/// the chains' plane's coordinates, and the parts keep the way their curves run. Chains on
/// different planes are refused.
pub fn trim_offsets(
    curves: &[SketchCurve],
    chains: &[Chain],
    distance: f64,
) -> Result<Vec<SketchCurve>> {
    let op = "trim_offsets";
    if let Some(first) = chains.first()
        && chains.iter().any(|c| c.sketch.plane != first.sketch.plane)
    {
        return Err(ModelError::invalid(
            op,
            "the chains are on different planes",
        ));
    }
    let pieces = curves
        .iter()
        .map(|c| {
            Ok(golf_sketch::OffsetPiece {
                path: golf_sketch::OffsetPath::Curve(c.pcurve(op)?),
                source: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let originals = chains
        .iter()
        .flat_map(|c| c.sketch.wires.iter().flat_map(|w| &w.curves))
        .map(|c| c.pcurve.clone())
        .collect::<Vec<_>>();
    golf_sketch::trim_offsets(&pieces, &originals, distance, JOIN)
        .map_err(|e| sketch_error(op, e))?
        .iter()
        .map(|p| {
            let pcurve = p.path.pcurve(JOIN).map_err(|e| sketch_error(op, e))?;
            sketch_curve(&WireCurve {
                pcurve,
                reversed: false,
            })
        })
        .collect()
}

impl SketchCurve {
    /// The curve as a pcurve run the way it runs, from `u` of zero.
    fn pcurve(&self, operation: &'static str) -> Result<Pcurve> {
        let geometry = |e: GeometryError| ModelError::invalid(operation, e.to_string());
        let (curve, isometry) = match self {
            SketchCurve::Line { start, end } => {
                let (line, isometry) =
                    golf_core::geometry::Line::between(start, end).map_err(geometry)?;
                (golf_core::geometry::Curve::Line(line), isometry)
            }
            SketchCurve::Arc {
                centre,
                start,
                angle,
            } => {
                let radius = (*start - *centre).length();
                let towards = (*start - *centre).perp() * angle.signum();
                let length = radius * angle.abs().to_radians();
                let (circle, isometry) =
                    golf_core::geometry::Circle::from_centre(centre, start, &towards, length)
                        .map_err(geometry)?;
                (golf_core::geometry::Curve::Circle(circle), isometry)
            }
            SketchCurve::Circle { centre, radius } => (
                golf_core::geometry::Curve::Circle(
                    golf_core::geometry::Circle::full(*radius).map_err(geometry)?,
                ),
                Isometry2::from_translation(*centre),
            ),
            SketchCurve::Spline(nurbs) => {
                let (curve, isometry) =
                    golf_core::geometry::NurbsCurve::standardised(nurbs.clone())
                        .map_err(geometry)?;
                (golf_core::geometry::Curve::Nurbs(curve), isometry)
            }
        };
        Ok(Pcurve::new(
            curve,
            golf_spaces::Rigid::new(isometry).map_err(|e| geometry(GeometryError::from(e)))?,
        ))
    }
}

fn sketch_error(operation: &'static str, e: golf_sketch::SketchError) -> ModelError {
    use golf_sketch::SketchError as E;
    match e {
        E::Geometry(GeometryError::UnsupportedCurve) => {
            ModelError::unsupported(operation, "these curves")
        }
        E::Empty => ModelError::invalid(operation, "nothing is left of the sketch"),
        E::Radius(_) | E::Distance(_) | E::TooLarge(_) | E::Sliver => {
            ModelError::invalid(operation, e.to_string())
        }
        e => ModelError::new(ErrorKind::Failed, operation, e.to_string()),
    }
}

/// The wire's curve as a sketch's curve, in the direction the wire runs it: a line, an arc, a
/// whole circle, or a spline.
fn sketch_curve(c: &WireCurve) -> Result<SketchCurve> {
    let [start, end] = c.ends();
    let isometry = c.pcurve.isometry();
    Ok(match c.pcurve.curve() {
        golf_core::geometry::Curve::Circle(circle) => {
            let centre = isometry * Point2::ZERO;
            let sweep = circle.arc() / circle.radius();
            match sweep.abs() >= TAU - ANGULAR_TOLERANCE {
                true => SketchCurve::Circle {
                    centre,
                    radius: circle.radius(),
                },
                false => SketchCurve::Arc {
                    centre,
                    start,
                    angle: match c.reversed {
                        false => sweep,
                        true => -sweep,
                    }
                    .to_degrees(),
                },
            }
        }
        golf_core::geometry::Curve::Nurbs(n) => {
            let nurbs = n.spline();
            let mut placed = nurbs
                .homogeneous()
                .iter()
                .map(|h| golf_core::nurbs::Homogeneous {
                    weighted: isometry.rotation() * h.weighted + isometry.translation() * h.weight,
                    weight: h.weight,
                })
                .collect::<Vec<_>>();
            let knots = match c.reversed {
                false => nurbs.knots().clone(),
                true => {
                    placed.reverse();
                    nurbs.knots().reversed()
                }
            };
            SketchCurve::Spline(
                Spline::from_homogeneous(knots, placed)
                    .map_err(|e| ModelError::new(ErrorKind::Failed, "sketch", e.to_string()))?,
            )
        }
        golf_core::geometry::Curve::Line(_) => SketchCurve::Line { start, end },
        // Only lines, arcs and splines are put in, and combining them cuts each into pieces of
        // its own kind.
        _ => {
            return Err(ModelError::new(
                ErrorKind::Failed,
                "sketch",
                "a curve that is not a line, an arc or a spline",
            ));
        }
    })
}

pub(crate) fn positive(operation: &'static str, values: &[f64]) -> Result<()> {
    match values.iter().all(|v| v.is_finite() && *v > 0.) {
        true => Ok(()),
        false => Err(ModelError::invalid(
            operation,
            "sizes must be positive and finite",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a box may be from its closed form by rounding.
    const BOX_ROUNDING: f64 = 1e-12;

    fn arc(centre: [f64; 2], start: [f64; 2], angle: f64) -> SketchCurve {
        SketchCurve::Arc {
            centre: centre.into(),
            start: start.into(),
            angle,
        }
    }

    #[test]
    fn an_arcs_box_reaches_the_extremes_it_passes() {
        let near = |(lo, hi): ([f64; 2], [f64; 2]), expected: ([f64; 2], [f64; 2])| {
            (0..2).all(|i| {
                (lo[i] - expected.0[i]).abs() <= BOX_ROUNDING
                    && (hi[i] - expected.1[i]).abs() <= BOX_ROUNDING
            })
        };
        assert!(near(
            arc([0., 0.], [1., 0.], 180.).bounds(),
            ([-1., 0.], [1., 1.])
        ));
        assert!(near(
            arc([0., 0.], [0., 1.], -90.).bounds(),
            ([0., 0.], [1., 1.])
        ));
    }

    #[test]
    fn a_splines_box_reaches_the_extremes_between_its_ends() {
        // A cubic Bézier from (0, 0) to (3, 0) through control points at height 3: it peaks at
        // three quarters of that, half way along.
        let curve = Spline::new(
            golf_core::nurbs::KnotVector::bezier(3).expect("degree 3"),
            vec![
                Point2::new(0., 0.),
                Point2::new(1., 3.),
                Point2::new(2., 3.),
                Point2::new(3., 0.),
            ],
            None,
        )
        .expect("a cubic");
        let (lo, hi) = SketchCurve::Spline(curve).bounds();
        assert!(
            (lo[0] - 0.).abs() <= BOX_ROUNDING
                && (lo[1] - 0.).abs() <= BOX_ROUNDING
                && (hi[0] - 3.).abs() <= BOX_ROUNDING
                && (hi[1] - 2.25).abs() <= BOX_ROUNDING,
            "{lo:?} {hi:?}"
        );
    }
}
