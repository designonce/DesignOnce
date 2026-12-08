/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where a curve is met by a line or a plane through a point, and a curve's coordinates across a
//! direction, on which the queries of two dimensions or one answer queries along that direction.

use golf_spaces::Coords;
use golf_spaces::Pose;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::Track;
use super::stationary::extent;
use super::stationary::stationary;
use crate::geometry::Objective;
use crate::geometry::Sinusoid;
use crate::geometry::Stationary;
use crate::geometry::StationaryKind;
use crate::geometry::Umm;

/// A curve's coordinates along fewer axes than it has: its point `x` is `W` with coordinate `k`
/// `x · axes[k]`. Along orthonormal axes, distances between its points are the curve's distances
/// with the parts along the other directions left out.
#[derive(Clone, Copy, Debug)]
pub struct Flattened<'a, T, V> {
    /// The curve whose coordinates are taken.
    pub track: &'a T,
    /// The axes, of which the first one or two are read: one for each coordinate of the
    /// flattened points.
    pub axes: [V; 2],
}

impl<'a, T: Track<Vector3>> Flattened<'a, T, Vector3> {
    /// The curve's coordinates across the unit `direction`, along two unit axes square to it and
    /// to each other.
    pub fn across(track: &'a T, direction: Vector3) -> Self {
        let (x, y) = direction.any_orthonormal_pair();
        Self {
            track,
            axes: [x, y],
        }
    }
}

impl<'a, T, V: Coords> Flattened<'a, T, V> {
    /// The coordinates of `p` along the axes.
    pub fn flatten<W: Coords>(&self, p: V) -> W {
        W::from_fn(|k| p.dot(self.axes[k]))
    }
}

impl<T: Track<V>, V: Coords, W: Coords> Track<W> for Flattened<'_, T, V> {
    fn at(&self, u: f64) -> W {
        self.flatten(self.track.at(u))
    }

    fn along(&self, u: f64) -> W {
        self.flatten(self.track.along(u))
    }

    /// The track's sinusoid with its terms taken along the axes, where it does not fold onto a
    /// point or, for a conic, onto a segment, to rounding.
    fn sinusoid(&self) -> Option<(Sinusoid<W>, Rigid<W::Isometry>)> {
        let (s, isometry) = self.track.sinusoid()?;
        let flat = |v: V| -> W { self.flatten(isometry.transform_vector(v)) };
        let (d, a, b) = (flat(s.d()), flat(s.a()), flat(s.b()));
        let size = s.d().length().max(s.a().length()).max(s.b().length());
        let folded = match s.omega() == 0. {
            true => d.length() <= rounding::of(size),
            // The part of the longer wave term square to the shorter one.
            false => {
                let (long, short) = match a.length_squared() >= b.length_squared() {
                    true => (a, b),
                    false => (b, a),
                };
                let across = match short.try_normalize() {
                    Some(along) => (long - along * long.dot(along)).length(),
                    None => 0.,
                };
                across <= rounding::of(size)
            }
        };
        if folded {
            return None;
        }
        let s = Sinusoid::new(d, a, b, s.omega(), s.span()).ok()?;
        let shift = self.flatten(isometry.translation());
        Some((s, Rigid::new(W::Isometry::from_translation(shift)).ok()?))
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        self.track.breaks(lo, hi)
    }

    fn origin(&self) -> f64 {
        self.track.origin()
    }

    fn straight_between_breaks(&self) -> bool {
        self.track.straight_between_breaks()
    }
}

/// A curve seen from an eye on a plane: its point `x` is where the line from the eye through `x`
/// meets the plane, in coordinates along two unit axes of the plane, square to each other, from
/// the eye's foot on it. Defined off the plane through the eye parallel to the view plane.
#[derive(Clone, Copy, Debug)]
pub struct Seen<'a, T> {
    /// The curve that is seen.
    pub track: &'a T,
    eye: Vector3,
    /// The view plane's unit normal.
    normal: Vector3,
    /// How far the view plane is from the eye along `normal`; never zero to rounding.
    height: f64,
    axes: [Vector3; 2],
}

impl<'a, T: Track<Vector3>> Seen<'a, T> {
    /// The curve seen from `eye` on the plane through `origin` with the unit `normal`; `None`
    /// where the eye is on the plane to rounding, and every point is seen at the eye.
    pub fn new(track: &'a T, eye: Vector3, origin: Vector3, normal: Vector3) -> Option<Self> {
        let height = (origin - eye).dot(normal);
        let size = rounding::size_of([eye, origin]);
        if rounding::sign(height, rounding::of(size)) == rounding::Sign::Zero {
            return None;
        }
        let (x, y) = normal.any_orthonormal_pair();
        Some(Self {
            track,
            eye,
            normal,
            height,
            axes: [x, y],
        })
    }

    /// How far `p` is from the plane through the eye parallel to the view plane, positive on the
    /// view plane's side.
    pub fn depth(&self, p: Vector3) -> f64 {
        (p - self.eye).dot(self.normal) * self.height.signum()
    }

    /// Where `p` is seen on the plane; not finite where its [`Self::depth`] is zero.
    pub fn see(&self, p: Vector3) -> Vector2 {
        let q = p - self.eye;
        let scale = self.height / q.dot(self.normal);
        Vector2::new(q.dot(self.axes[0]), q.dot(self.axes[1])) * scale
    }

    /// The stretches of `range`, in order, along which the curve is further than `margin` from
    /// the plane through the eye: the parameters where its depth is `±margin`, within `epsilon`,
    /// split the range, and the stretches whose middle is further are kept.
    pub fn defined(&self, range: (f64, f64), margin: f64, epsilon: f64) -> Vec<(f64, f64)> {
        let side = self.normal * self.height.signum();
        let [least, greatest] =
            extent(self.track, range, side, epsilon).map(|s| s.value - self.eye.dot(side));
        if least > margin || greatest < -margin {
            return vec![range];
        }
        if least >= -margin && greatest <= margin {
            return Vec::new();
        }
        let mut cuts = [-margin, margin]
            .into_iter()
            .flat_map(|m| plane_hits(self.track, range, self.eye + side * m, side, epsilon))
            .chain([range.0, range.1])
            .collect::<Vec<_>>();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        cuts.windows(2)
            .map(|w| (w[0], w[1]))
            .filter(|&(lo, hi)| {
                hi > lo && self.depth(self.track.at(0.5 * (lo + hi))).abs() > margin
            })
            .collect()
    }
}

impl<T: Track<Vector3>> Track<Vector2> for Seen<'_, T> {
    fn at(&self, u: f64) -> Vector2 {
        self.see(self.track.at(u))
    }

    fn along(&self, u: f64) -> Vector2 {
        let (q, dq) = (self.track.at(u) - self.eye, self.track.along(u));
        let (w, dw) = (q.dot(self.normal), dq.dot(self.normal));
        let coords = |v: Vector3| Vector2::new(v.dot(self.axes[0]), v.dot(self.axes[1]));
        (coords(dq) * w - coords(q) * dw) * (self.height / (w * w))
    }

    fn sinusoid(&self) -> Option<(Sinusoid<Vector2>, Rigid<golf_spaces::Isometry2>)> {
        None
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        self.track.breaks(lo, hi)
    }

    fn origin(&self) -> f64 {
        self.track.origin()
    }
}

/// A point where a line meets a curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineHit {
    /// The curve's parameter.
    pub u: f64,
    /// How far along the line's direction from its origin the curve's point is.
    pub along: f64,
    /// The curve's point's distance from the line.
    pub gap: f64,
}

/// The points of `curve` over `range` within `epsilon` of the line through `origin` along the unit
/// `direction`, in order along the range: each point where the curve's distance from the line is
/// least nearby, an end of the range included where the distance grows from it into the range.
/// Points within `epsilon` of each other in their distance from the line are one, as in
/// [`stationary`](crate::geometry::meet::stationary), and so are the ends of a range whose ends are
/// one point.
pub fn line_hits(
    curve: &impl Track<Vector3>,
    range: (f64, f64),
    origin: Vector3,
    direction: Vector3,
    epsilon: f64,
) -> Vec<LineHit> {
    let flat = Flattened::across(curve, direction);
    let o: Vector2 = flat.flatten(origin);
    least_within(curve, &flat, range, o, epsilon)
        .into_iter()
        .map(|s| LineHit {
            u: s.at.0,
            along: (curve.at(s.at.0) - origin).dot(direction),
            gap: s.value,
        })
        .collect()
}

/// The parameters of `curve` over `range` where it crosses or touches the plane through `origin`
/// with the unit `normal` (in two dimensions, the line through `origin` square to `normal`), in
/// order: each point where the curve passes from further than `epsilon` on one side to further than
/// it on the other, within `epsilon` of the plane, and each point within `epsilon` of it where its
/// distance from the plane is stationary, or an end of the range, as
/// [`stationary`](crate::geometry::meet::stationary) finds them for [`Objective::Along`]. The ends
/// of a range whose ends are one point are one.
pub fn plane_hits<V: Coords>(
    curve: &impl Track<V>,
    range: (f64, f64),
    origin: V,
    normal: V,
    epsilon: f64,
) -> Vec<f64> {
    let side = |u: f64| (curve.at(u) - origin).dot(normal);
    let found = stationary(curve, range, Objective::Along(normal), epsilon);
    let size = rounding::range_size(range.0, range.1);
    let mut hits = Vec::new();
    for (k, s) in found.iter().enumerate() {
        let here = side(s.at.0);
        if here.abs() <= epsilon {
            hits.push(s.at.0);
            continue;
        }
        // Between two stationary points the distance is monotone, and crosses zero at most once.
        let Some(next) = found.get(k + 1) else {
            continue;
        };
        let there = side(next.at.0);
        if there.abs() <= epsilon || here.signum() == there.signum() {
            continue;
        }
        let (mut lo, mut hi) = (s.at.0, next.at.0);
        for _ in 0..BISECTIONS {
            let middle = 0.5 * (lo + hi);
            let value = side(middle);
            if value.abs() <= epsilon || rounding::params_equal(lo, hi, size) {
                lo = middle;
                hi = middle;
                break;
            }
            match value.signum() == here.signum() {
                true => lo = middle,
                false => hi = middle,
            }
        }
        hits.push(0.5 * (lo + hi));
    }
    hits.dedup_by(|b, a| rounding::params_equal(*a, *b, size));
    let closed = curve.at(range.0).distance(curve.at(range.1)) <= epsilon;
    if closed
        && hits.len() > 1
        && hits
            .first()
            .is_some_and(|&u| rounding::params_equal(u, range.0, size))
        && hits
            .last()
            .is_some_and(|&u| rounding::params_equal(u, range.1, size))
    {
        hits.pop();
    }
    hits
}

/// The most halvings of a stretch to find where a curve crosses a plane.
const BISECTIONS: usize = 100;

/// The points of `flat`, the coordinates of `curve`, over `range` where the distance from `o` is
/// least nearby and at most `epsilon`: a minimum inside the range, or an end of the range where
/// the next point found inside is not a minimum. The last end is left out where it is the same
/// point of `curve` as the first end, and both are kept.
fn least_within<V: Coords, W: Coords>(
    curve: &impl Track<V>,
    flat: &impl Track<W>,
    range: (f64, f64),
    o: W,
    epsilon: f64,
) -> Vec<Stationary<Umm>> {
    let found = stationary(flat, range, Objective::DistanceTo(o), epsilon);
    let least = |k: usize| match found[k].kind {
        StationaryKind::Minimum => true,
        StationaryKind::Boundary => {
            let inward = match k == 0 {
                true => found.get(1),
                false => found.get(k - 1),
            };
            inward.is_none_or(|s| s.kind != StationaryKind::Minimum)
        }
        _ => false,
    };
    let mut kept = (0..found.len())
        .filter(|&k| found[k].value <= epsilon && least(k))
        .map(|k| found[k])
        .collect::<Vec<_>>();
    let size = rounding::range_size(range.0, range.1);
    // An end that is also a minimum is given once.
    kept.dedup_by(|b, a| rounding::params_equal(a.at.0, b.at.0, size));
    let closed = curve.at(range.0).distance(curve.at(range.1)) <= epsilon;
    if closed
        && kept.len() > 1
        && kept
            .first()
            .is_some_and(|s| rounding::params_equal(s.at.0, range.0, size))
        && kept
            .last()
            .is_some_and(|s| rounding::params_equal(s.at.0, range.1, size))
    {
        kept.pop();
    }
    kept
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_PI_2;
    use core::f64::consts::FRAC_PI_4;
    use core::f64::consts::PI;
    use core::f64::consts::SQRT_2;

    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;

    use super::*;
    use crate::geometry::Circle;
    use crate::geometry::Curve;
    use crate::geometry::Line;
    use crate::geometry::meet::Meet;
    use crate::geometry::meet::intersections;
    use crate::geometry::meet::placed;

    /// A placed curve whose parameter starts at `origin`.
    struct Shifted<'a> {
        curve: &'a Curve<Vector3>,
        isometry: Rigid<Isometry3>,
        origin: f64,
    }

    impl Track<Vector3> for Shifted<'_> {
        fn at(&self, u: f64) -> Vector3 {
            placed(self.curve, self.isometry).at(u - self.origin)
        }

        fn along(&self, u: f64) -> Vector3 {
            placed(self.curve, self.isometry).along(u - self.origin)
        }

        fn sinusoid(&self) -> Option<(Sinusoid<Vector3>, Rigid<Isometry3>)> {
            placed(self.curve, self.isometry).sinusoid()
        }

        fn breaks(&self, _: f64, _: f64) -> Vec<f64> {
            Vec::new()
        }

        fn origin(&self) -> f64 {
            self.origin
        }
    }

    fn rigid(isometry: Isometry3) -> Rigid<Isometry3> {
        Rigid::new(isometry).expect("a rigid placement")
    }

    /// How far, in millimetres or parameters, a value found in closed form may be from the exact
    /// one among values of a few units.
    const ROUNDING: f64 = 1e-12;
    /// The tolerance the tests' intersections are found to.
    const EPSILON: f64 = 1e-9;

    #[test]
    fn a_tilted_circle_seen_along_z_meets_a_line_where_its_ellipse_does() {
        // The circle of radius 2 in the plane of x and (y + z) / √2 is seen along z as the
        // ellipse x² / 4 + y² / 2 = 1, which the line seen as y = 1 meets at x = ±√2.
        let circle = Curve::Circle(Circle::new(2., 4. * PI).expect("a circle"));
        let tilted = rigid(Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_axis_angle(Vector3::X, FRAC_PI_4),
        ));
        let length = 2. * 34_f64.sqrt();
        let line = Curve::Line(Line::new(length).expect("a line"));
        let towards =
            Rotation3::from_rotation_arc(Vector3::X, Vector3::new(6., 0., -10.).normalize());
        let line = placed(
            &line,
            rigid(Isometry3::from_parts(Vector3::new(-3., 1., 5.), towards)),
        );
        // The circle's parameter starts at 10, so the closed form must read it from there.
        let shifted = Shifted {
            curve: &circle,
            isometry: tilted,
            origin: 10.,
        };
        let (a, b) = (
            Flattened::across(&shifted, Vector3::Z),
            Flattened::across(&line, Vector3::Z),
        );
        assert!(Track::<Vector2>::sinusoid(&a).is_some());
        assert!(Track::<Vector2>::sinusoid(&b).is_some());
        let found = intersections::<Vector2>(&a, (10., 10. + 4. * PI), &b, (0., length), EPSILON);
        let mut xs = found
            .iter()
            .map(|m| match *m {
                Meet::Point { a: u, .. } => shifted.at(u).x,
                Meet::Overlap { .. } => f64::NAN,
            })
            .collect::<Vec<_>>();
        xs.sort_by(f64::total_cmp);
        assert_eq!(xs.len(), 2, "{found:?}");
        assert!(
            (xs[0] + SQRT_2).abs() <= ROUNDING && (xs[1] - SQRT_2).abs() <= ROUNDING,
            "{xs:?}"
        );
    }

    #[test]
    fn a_circle_seen_edge_on_has_no_sinusoid() {
        let circle = Curve::Circle(Circle::new(2., 1.).expect("an arc"));
        let track = placed(&circle, Rigid::IDENTITY);
        let flat = Flattened::across(&track, Vector3::Y);
        assert!(Track::<Vector2>::sinusoid(&flat).is_none());
    }

    #[test]
    fn lines_apart_in_space_meet_where_the_eye_sees_them_cross() {
        // From (0, 0, 10) onto z = 0, (u - 1, 0, 5) is seen at (2u - 2, 0) and
        // (1/2, v - 1, 5/2) at (2/3, 4(v - 1)/3): they cross at u = 4/3, v = 1.
        let line = Curve::Line(Line::new(2.).expect("a line"));
        let a = placed(&line, rigid(Isometry3::translation(-1., 0., 5.)));
        let along_y = Rotation3::from_axis_angle(Vector3::Z, FRAC_PI_2);
        let b = placed(
            &line,
            rigid(Isometry3::from_parts(Vector3::new(0.5, -1., 2.5), along_y)),
        );
        let eye = Vector3::new(0., 0., 10.);
        let sa = Seen::new(&a, eye, Vector3::ZERO, Vector3::Z).expect("the eye is off the plane");
        let sb = Seen::new(&b, eye, Vector3::ZERO, Vector3::Z).expect("the eye is off the plane");
        assert!((sa.see(Vector3::new(1., 2., 5.)).length() - 2. * 5_f64.sqrt()).abs() <= ROUNDING);
        let found = intersections(&sa, (0., 2.), &sb, (0., 2.), EPSILON);
        let [Meet::Point { a: u, b: v, .. }] = found[..] else {
            panic!("one crossing, found {found:?}");
        };
        assert!(
            (u - 4. / 3.).abs() <= ROUNDING && (v - 1.).abs() <= ROUNDING,
            "{u} {v}"
        );
    }

    #[test]
    fn a_curve_through_the_eyes_plane_is_seen_on_either_side_of_it() {
        // (1, 0, 9 + u) crosses the plane through the eye at u = 1.
        let line = Curve::Line(Line::new(2.).expect("a line"));
        let up = Rotation3::from_rotation_arc(Vector3::X, Vector3::Z);
        let track = placed(
            &line,
            rigid(Isometry3::from_parts(Vector3::new(1., 0., 9.), up)),
        );
        let seen = Seen::new(&track, Vector3::new(0., 0., 10.), Vector3::ZERO, Vector3::Z)
            .expect("the eye is off the plane");
        assert!((seen.depth(track.at(0.)) - 1.).abs() <= ROUNDING);
        let found = seen.defined((0., 2.), 0.1, EPSILON);
        assert_eq!(found.len(), 2, "{found:?}");
        let ends = [found[0].0, found[0].1, found[1].0, found[1].1];
        [0., 0.9, 1.1, 2.]
            .iter()
            .zip(ends)
            .for_each(|(want, got)| assert!((want - got).abs() <= EPSILON, "{found:?}"));
        // A line at one depth is seen whole, or not at all within the margin.
        let level = placed(&line, rigid(Isometry3::translation(1., 0., 5.)));
        let seen = Seen::new(&level, Vector3::new(0., 0., 10.), Vector3::ZERO, Vector3::Z)
            .expect("the eye is off the plane");
        assert_eq!(seen.defined((0., 2.), 0.1, EPSILON), vec![(0., 2.)]);
        assert_eq!(seen.defined((0., 2.), 6., EPSILON), Vec::new());
    }
}
