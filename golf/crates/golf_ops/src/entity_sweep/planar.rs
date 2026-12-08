/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sweeps that stay in one plane: a planar face or edge moved along its plane or turned about its
//! normal sweeps an area of that plane.

use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Pcurve;
use golf_core::part::Part;
use golf_sketch::Combine;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::real;

use crate::OpError;

/// A motion that keeps a plane's points in it, in the plane's coordinates.
#[derive(Clone, Copy, Debug)]
pub(super) enum PlaneMotion {
    Translate(Vector2),
    /// About `centre` by `angle` radians, anticlockwise where positive, at most a whole turn.
    Turn {
        centre: Point2,
        angle: f64,
    },
}

impl PlaneMotion {
    fn apply(self, p: Point2) -> Point2 {
        match self {
            Self::Translate(t) => p + t,
            Self::Turn { centre, angle } => centre + turned(p - centre, angle),
        }
    }

    /// The same motion in equal steps of at most half a turn, each starting where the one before
    /// ends: a curve's sweep in one such step bounds one region.
    fn steps(self) -> Vec<Self> {
        match self {
            Self::Translate(_) => vec![self],
            Self::Turn { centre, angle } => {
                let count = (angle.abs() / PI).ceil().max(1.);
                let step = angle / count;
                (0..count as usize)
                    .map(|_| Self::Turn {
                        centre,
                        angle: step,
                    })
                    .collect()
            }
        }
    }
}

fn turned(v: Vector2, angle: f64) -> Vector2 {
    let (sin, cos) = (real::sin(angle), real::cos(angle));
    Vector2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
}

fn cross(a: Vector2, b: Vector2) -> f64 {
    a.x * b.y - a.y * b.x
}

fn angle_of(v: Vector2) -> f64 {
    real::atan2(v.y, v.x)
}

/// A line or an arc of a loop in a plane, in the loop's direction.
#[derive(Clone, Copy, Debug)]
pub(super) enum Seg {
    Line([Point2; 2]),
    /// About `centre` from `start`, turning `turn` radians, anticlockwise where positive.
    Arc {
        centre: Point2,
        start: Point2,
        end: Point2,
        turn: f64,
    },
}

impl Seg {
    pub(super) fn of(curve: &WireCurve) -> Result<Self, OpError> {
        let [a, b] = curve.ends();
        match curve.pcurve.curve() {
            Curve::Line(_) => Ok(Self::Line([a, b])),
            Curve::Circle(circle) => {
                let centre = curve.pcurve.isometry() * Point2::ZERO;
                let (from, to) = curve.pcurve.domain();
                let heading = match curve.reversed {
                    false => curve.pcurve.tangent(from),
                    true => -curve.pcurve.tangent(to),
                };
                let size = (to.0 - from.0) / circle.radius();
                Ok(Self::Arc {
                    centre,
                    start: a,
                    end: b,
                    turn: size.copysign(cross(a - centre, heading)),
                })
            }
            _ => Err(OpError::Unsupported(
                "sweeping a planar face or edge whose curves are not lines or arcs",
            )),
        }
    }

    /// The segments of a loop with exactly shared endpoints, including the closing pair.
    pub(super) fn joined(segs: Vec<Self>) -> Vec<Self> {
        let mut joined: Vec<Self> = Vec::with_capacity(segs.len());
        let first = segs.first().map(|s| s.ends()[0]);
        let count = segs.len();
        for (i, seg) in segs.into_iter().enumerate() {
            let [a, b] = seg.ends();
            let start = joined.last().map_or(a, |s| s.ends()[1]);
            let end = if i + 1 == count {
                first.unwrap_or(b)
            } else {
                b
            };
            joined.push(match seg {
                Self::Line(_) => Self::Line([start, end]),
                Self::Arc { centre, turn, .. } => Self::Arc {
                    centre,
                    start,
                    end,
                    turn,
                },
            });
        }
        joined
    }

    fn ends(self) -> [Point2; 2] {
        match self {
            Self::Line(ends) => ends,
            Self::Arc { start, end, .. } => [start, end],
        }
    }

    fn reversed(self) -> Self {
        match self {
            Self::Line([a, b]) => Self::Line([b, a]),
            Self::Arc { centre, turn, .. } => Self::Arc {
                centre,
                start: self.ends()[1],
                end: self.ends()[0],
                turn: -turn,
            },
        }
    }

    fn moved(self, motion: PlaneMotion) -> Self {
        match self {
            Self::Line(ends) => Self::Line(ends.map(|p| motion.apply(p))),
            Self::Arc {
                centre,
                start,
                end,
                turn,
            } => Self::Arc {
                centre: motion.apply(centre),
                start: motion.apply(start),
                end: motion.apply(end),
                turn,
            },
        }
    }

    /// The ends, and for an arc the points on it furthest along and against `direction`: the
    /// points where a linear function along it is least and greatest.
    pub(super) fn extremes(self, direction: Vector2) -> Vec<Point2> {
        let mut points = self.ends().to_vec();
        if let Self::Arc {
            centre,
            start,
            turn,
            ..
        } = self
            && let Some(unit) = direction.try_normalize_over(f64::MIN_POSITIVE)
        {
            let out = start - centre;
            let from = angle_of(out);
            for at in [angle_of(unit), angle_of(-unit)] {
                if ((at - from) * turn.signum()).rem_euclid(TAU) < turn.abs() {
                    points.push(centre + turned(Vector2::X * out.length(), at));
                }
            }
        }
        points
    }

    /// The segment in space, in the plane `plane` places.
    pub(super) fn lifted(
        self,
        plane: Rigid<Isometry3>,
    ) -> Result<super::turned::EdgeCurve, OpError> {
        let lift = |p: Point2| plane * golf_spaces::Point3::new(p.x, p.y, 0.);
        Ok(match self {
            Self::Line(ends) => super::turned::EdgeCurve::Line(ends.map(lift)),
            Self::Arc {
                centre,
                start,
                turn,
                ..
            } => {
                let out = start - centre;
                let from = angle_of(out);
                let shift =
                    Isometry3::from_translation(golf_spaces::Vector3::new(centre.x, centre.y, 0.));
                super::turned::EdgeCurve::Arc {
                    frame: plane.compose(Rigid::new(shift)?)?,
                    radius: out.length(),
                    from,
                    to: from + turn,
                }
            }
        })
    }

    fn length(self) -> f64 {
        match self {
            Self::Line([a, b]) => (b - a).length(),
            Self::Arc {
                centre,
                start,
                turn,
                ..
            } => (start - centre).length() * turn.abs(),
        }
    }

    pub(super) fn pcurve(self) -> Result<Pcurve, OpError> {
        match self {
            Self::Line([a, b]) => crate::extrude::line_pcurve(a, b),
            Self::Arc {
                centre,
                start,
                turn,
                ..
            } => {
                let out = start - centre;
                let towards = Vector2::new(-out.y, out.x);
                let (circle, isometry) =
                    Circle::from_centre(&centre, &start, &towards, turn * out.length())?;
                Ok(Pcurve::new(
                    Curve::Circle(circle),
                    Rigid::new(isometry).map_err(golf_core::geometry::GeometryError::from)?,
                ))
            }
        }
    }

    /// Whether the motion carries the middle of the segment towards its right, away from a region
    /// whose loops have it on their left.
    fn leads(self, motion: PlaneMotion) -> bool {
        let (middle, heading) = match self {
            Self::Line([a, b]) => (a.midpoint(b), b - a),
            Self::Arc {
                centre,
                start,
                turn,
                ..
            } => {
                let out = turned(start - centre, turn / 2.);
                (centre + out, Vector2::new(-out.y, out.x) * turn.signum())
            }
        };
        let velocity = match motion {
            PlaneMotion::Translate(t) => t,
            PlaneMotion::Turn { centre, angle } => {
                let out = middle - centre;
                Vector2::new(-out.y, out.x) * angle.signum()
            }
        };
        cross(heading, velocity) < 0.
    }

    /// The pieces between the points where the motion's velocity runs along the curve, in order:
    /// along each piece the distance from the turn's centre, or the place across a translation,
    /// only grows or only shrinks.
    fn split(self, motion: PlaneMotion, tolerance: f64) -> Vec<Self> {
        match (self, motion) {
            (Self::Line([a, b]), PlaneMotion::Turn { centre, .. }) => {
                let along = b - a;
                let share = (centre - a).dot(along) / along.length_squared();
                let margin = tolerance / along.length();
                match margin < share && share < 1. - margin {
                    true => {
                        let foot = a + along * share;
                        vec![Self::Line([a, foot]), Self::Line([foot, b])]
                    }
                    false => vec![self],
                }
            }
            (Self::Line(_), PlaneMotion::Translate(_)) => vec![self],
            (
                Self::Arc {
                    centre,
                    start,
                    turn,
                    ..
                },
                _,
            ) => {
                let radius = (start - centre).length();
                let across = match motion {
                    PlaneMotion::Turn { centre: about, .. } => {
                        let off = centre - about;
                        if off.length() <= tolerance {
                            return vec![self];
                        }
                        angle_of(off)
                    }
                    PlaneMotion::Translate(t) => angle_of(t) + PI / 2.,
                };
                let from = angle_of(start - centre);
                let margin = tolerance / radius;
                let mut cuts = [across, across + PI]
                    .map(|at| ((at - from) * turn.signum()).rem_euclid(TAU))
                    .into_iter()
                    .filter(|&cut| margin < cut && cut < turn.abs() - margin)
                    .collect::<Vec<_>>();
                cuts.sort_by(f64::total_cmp);
                let mut pieces = Vec::new();
                let mut done = 0.;
                for cut in cuts.into_iter().chain([turn.abs()]) {
                    pieces.push(Self::Arc {
                        centre,
                        start: centre + turned(start - centre, done * turn.signum()),
                        end: if cut == turn.abs() {
                            self.ends()[1]
                        } else {
                            centre + turned(start - centre, cut * turn.signum())
                        },
                        turn: (cut - done) * turn.signum(),
                    });
                    done = cut;
                }
                pieces
            }
        }
    }
}

/// The curve a point follows under `motion`, or `None` where it stays put.
fn path(p: Point2, motion: PlaneMotion, tolerance: f64) -> Option<Seg> {
    match motion {
        PlaneMotion::Translate(t) => Some(Seg::Line([p, p + t])),
        PlaneMotion::Turn { centre, angle } => {
            ((p - centre).length() > tolerance).then_some(Seg::Arc {
                centre,
                start: p,
                end: centre + turned(p - centre, angle),
                turn: angle,
            })
        }
    }
}

/// The region of loops of segments, its outer loop anticlockwise, or `None` where its area is
/// within the loops' length times `tolerance` of zero.
pub(super) fn region(loops: &[Vec<Seg>], tolerance: f64) -> Result<Option<Region>, OpError> {
    let wire = |segs: &[Seg]| -> Result<Wire, OpError> {
        Ok(Wire {
            curves: segs
                .iter()
                .map(|s| {
                    Ok(WireCurve {
                        pcurve: s.pcurve()?,
                        reversed: false,
                    })
                })
                .collect::<Result<_, OpError>>()?,
            closed: true,
        })
    };
    let Some((outer, holes)) = loops.split_first() else {
        return Ok(None);
    };
    let mut outer_wire = wire(outer)?;
    let area = outer_wire.signed_area();
    let length = outer.iter().map(|s| s.length()).sum::<f64>();
    if area.abs() <= length * tolerance {
        return Ok(None);
    }
    let flip = area < 0.;
    if flip {
        let reversed = outer.iter().rev().map(|s| s.reversed()).collect::<Vec<_>>();
        outer_wire = wire(&reversed)?;
    }
    let holes = holes
        .iter()
        .map(|segs| match flip {
            false => wire(segs),
            true => wire(&segs.iter().rev().map(|s| s.reversed()).collect::<Vec<_>>()),
        })
        .collect::<Result<_, _>>()?;
    Ok(Some(Region {
        outer: outer_wire,
        holes,
    }))
}

/// The region one segment sweeps in one step of a motion, or `None` where it sweeps no area.
fn band(seg: Seg, motion: PlaneMotion, tolerance: f64) -> Result<Option<Region>, OpError> {
    let [start, end] = seg.ends();
    let segs = [
        Some(seg),
        path(end, motion, tolerance),
        Some(seg.moved(motion).reversed()),
        path(start, motion, tolerance).map(Seg::reversed),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    region(&[segs], tolerance)
}

/// The sheets of the area that `loops` (a face's outer loop then its holes, or a lone edge's one
/// segment list with `closed` false) sweep under `motion`, in the plane `plane` places, fused: for
/// a face, the face at the start and the end and what the pieces of its boundary moving away from
/// it sweep; for an edge, what each of its pieces sweeps. Empty where they sweep no area.
pub(super) fn swept_area(
    loops: &[Vec<Seg>],
    closed: bool,
    plane: Rigid<Isometry3>,
    motion: PlaneMotion,
    tolerance: f64,
) -> Result<Vec<Part>, OpError> {
    let mut regions = Vec::new();
    if closed && let Some(start) = region(loops, tolerance)? {
        regions.push(start);
    }
    // The area a face covers is the face and what the pieces of its boundary that move away from
    // it sweep; the other pieces sweep only what those cover.
    let pieces = loops
        .iter()
        .flatten()
        .filter(|seg| seg.length() > tolerance)
        .flat_map(|seg| seg.split(motion, tolerance))
        .filter(|piece| !closed || piece.leads(motion))
        .collect::<Vec<_>>();
    let mut at = pieces;
    for step in motion.steps() {
        for &piece in &at {
            if let Some(region) = band(piece, step, tolerance)? {
                regions.push(region);
            }
        }
        at = at.iter().map(|s| s.moved(step)).collect();
    }
    // A whole turn ends where it starts.
    let whole = matches!(motion, PlaneMotion::Turn { angle, .. } if angle.abs() >= TAU);
    if closed && !whole {
        let end = loops
            .iter()
            .map(|segs| segs.iter().map(|s| s.moved(motion)).collect())
            .collect::<Vec<_>>();
        if let Some(end) = region(&end, tolerance)? {
            regions.push(end);
        }
    }
    let Some((first, rest)) = regions.split_first() else {
        return Ok(Vec::new());
    };
    let mut fused = vec![first.clone()];
    for region in rest {
        fused = golf_sketch::combine(
            &fused,
            std::slice::from_ref(region),
            Combine::Fuse,
            tolerance,
        )?;
    }
    fused
        .iter()
        .map(|region| Ok(crate::sheets::face_from_region(region, plane.raw())?.0))
        .collect()
}

#[cfg(test)]
mod tests {
    use golf_spaces::rounding;

    use super::*;

    #[test]
    fn all_arc_loops_share_the_closing_endpoint_exactly() {
        let first = Point2::new(2., 0.);
        let middle = Point2::new(-2., 0.);
        let gap = rounding::of(2.) / 2.;
        let joined = Seg::joined(vec![
            Seg::Arc {
                centre: Point2::ZERO,
                start: first,
                end: middle,
                turn: PI,
            },
            Seg::Arc {
                centre: Point2::ZERO,
                start: middle + Vector2::splat(gap),
                end: first + Vector2::splat(gap),
                turn: PI,
            },
        ]);
        assert_eq!(joined.len(), 2);
        assert_eq!(joined[0].ends()[1], joined[1].ends()[0]);
        assert_eq!(joined[1].ends()[1], joined[0].ends()[0]);
    }
}
