/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! NURBS faces that are helicoids with straight profiles: a line turned about an axis while it
//! rises along it at a constant rate, as the flanks of a thread written to a file are.
//!
//! CAD systems write a helicoid with its isocurves one way along helices, as they write a
//! cylinder with its isocurves along circles. The isocurve across the middle of the face that is
//! nearest a helix gives the axis and the rise. Each sample of the face is then turned back along
//! its helix to the angle zero, as distance from the axis and height along it; on a helicoid they
//! all lie on its profile.

use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsSurface;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::UVmm;
use golf_core::geometry::isometry_from_axes;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Itertools;

/// How many equal steps along each knot span, each way, a face is sampled at.
const STEPS: usize = 4;

/// A NURBS face as a helicoid without drift whose profile is a line.
pub(super) struct Screw {
    /// Its z is the axis, and its x points to the middle of the face.
    pub(super) placement: Rigid<Isometry3>,
    /// How far the profile rises along z for each radian it turns.
    pub(super) rise: f64,
    /// The line through the samples, in the plane of distance from z and height along it at the
    /// angle zero, from 0 to its length.
    pub(super) profile: Pcurve,
    pub(super) length: f64,
}

/// The NURBS face `nurbs`, placed by `placement`, as a helicoid with a straight profile over the
/// parameter box from `lo` to `hi`: one isocurve across the middle of the box is within `bound`
/// of the helix nearest it, and every sample of the box within `bound` of the helicoid. Distances
/// are measured in the plane through the axis, which is no nearer than the helicoid.
///
/// `None` where neither isocurve is, where the samples rise less than `bound` over their turn, as
/// a surface of revolution does, or where they stay within `bound` of one distance from the
/// axis, as a cylinder does: neither has one rise.
pub(super) fn screw(
    nurbs: &NurbsSurface,
    placement: Rigid<Isometry3>,
    (lo, hi): (Point2, Point2),
    bound: f64,
) -> Option<Screw> {
    let spline = nurbs.spline();
    let us = steps(spline.u_knots().breakpoints(), lo.x, hi.x);
    let vs = steps(spline.v_knots().breakpoints(), lo.y, hi.y);
    let at = |u: f64, v: f64| placement.transform_point(nurbs.point(UVmm::new(u, v)));
    // The isocurve along `v` at the middle `u`, then the one along `u` at the middle `v`, with
    // the parameters across it and along it.
    let (mu, mv) = (us[us.len() / 2], vs[vs.len() / 2]);
    [
        (spline.isocurve_u(mu), &us, &vs, false),
        (spline.isocurve_v(mv), &vs, &us, true),
    ]
    .into_iter()
    .find_map(|(isocurve, across, along, swapped)| {
        let row = |a: f64| {
            along
                .iter()
                .map(|&b| if swapped { at(b, a) } else { at(a, b) })
                .collect_vec()
        };
        let (helix, isometry) = Sinusoid::nearest_helix(&isocurve)?;
        let placed = placement.compose(Rigid::new(isometry).ok()?).ok()?;
        let middle = across.len() / 2;
        let first = row(across[middle]);
        let turn = Turn::new(&helix, placed, first[first.len() / 2])?;
        // The middle row is the isocurve: near its helix, its samples unwind to near one point.
        let (unwound, mut turned) = turn.unwound(&first, 0.);
        let centre = unwound.iter().fold(Vector2::ZERO, |sum, p| sum + *p) / unwound.len() as f64;
        if unwound.iter().any(|p| (*p - centre).length() > bound) {
            return None;
        }
        // Each row starts where the one before it, nearer the middle, left off.
        let mut samples = unwound;
        for side in [
            across[middle + 1..].iter().collect_vec(),
            across[..middle].iter().rev().collect_vec(),
        ] {
            let mut start = 0.;
            for &a in side {
                let points = row(a);
                start = turn.near(start, points[points.len() / 2]);
                let (unwound, angles) = turn.unwound(&points, start);
                samples.extend(unwound);
                turned = (turned.0.min(angles.0), turned.1.max(angles.1));
            }
        }
        if turn.rise.abs() * (turned.1 - turned.0) <= bound {
            return None;
        }
        let [start, end] = line_through(&samples, bound)?;
        if (end.x - start.x).abs() <= bound {
            return None;
        }
        let (line, at) = Line::between(&start, &end).ok()?;
        Some(Screw {
            placement: Rigid::new(isometry_from_axes(turn.origin, turn.axis, turn.x).ok()?).ok()?,
            rise: turn.rise,
            length: line.length(),
            profile: Pcurve::new(Curve::Line(line), Rigid::new(at).ok()?),
        })
    })
}

/// The parameters from `lo` to `hi` at `STEPS` equal steps along each span between `breaks`.
fn steps(breaks: impl Iterator<Item = f64>, lo: f64, hi: f64) -> Vec<f64> {
    let inner = breaks.filter(|&t| lo < t && t < hi);
    std::iter::once(lo)
        .chain(inner)
        .chain(std::iter::once(hi))
        .tuple_windows()
        .flat_map(|(a, b)| (0..STEPS).map(move |i| a + (b - a) * i as f64 / STEPS as f64))
        .chain(std::iter::once(hi))
        .collect()
}

/// A helix's axis, with a direction across it that angles are measured from, and its rise.
struct Turn {
    origin: Point3,
    /// Unit; the helix turns anticlockwise about it.
    axis: Vector3,
    /// Unit, across the axis.
    x: Vector3,
    y: Vector3,
    /// How far the helix rises along the axis for each radian it turns.
    rise: f64,
}

impl Turn {
    /// The axis and rise of `helix`, placed by `placement`, with angles measured from the
    /// direction from the axis to `start`; `None` where `start` is within the rounding of the
    /// axis.
    fn new(helix: &Sinusoid<Vector3>, placement: Rigid<Isometry3>, start: Point3) -> Option<Self> {
        // The helix turns anticlockwise about `a × b`, rising `d` for each unit of `u`.
        let (a, b) = (helix.a(), helix.b());
        let axis = placement
            .transform_vector(a.cross(b))
            .try_normalize_over(rounding::of(a.length() * b.length()))?;
        let origin = placement.transform_point(Point3::ZERO);
        let out = start - origin;
        let x = (out - axis * out.dot(axis))
            .try_normalize_over(rounding::of(rounding::size_of([start, origin])))?;
        Some(Self {
            origin,
            axis,
            x,
            y: axis.cross(x),
            rise: placement.transform_vector(helix.d()).dot(axis) / helix.omega(),
        })
    }

    /// The angle of `p` about the axis, from x, the whole turns added that bring it nearest
    /// `before`.
    fn near(&self, before: f64, p: Point3) -> f64 {
        let d = p - self.origin;
        let angle = real::atan2(d.dot(self.y), d.dot(self.x));
        before + (angle - before + PI).rem_euclid(TAU) - PI
    }

    /// Each sample of `row`, a row along a helix whose middle sample is at the angle `start`,
    /// turned back along the helix to the angle zero, as distance from the axis and height along
    /// it; with the least and greatest angles. Each angle is taken nearest the one before it,
    /// nearer the middle.
    fn unwound(&self, row: &[Point3], start: f64) -> (Vec<Point2>, (f64, f64)) {
        let middle = row.len() / 2;
        let mut angles = vec![start; row.len()];
        for j in middle + 1..row.len() {
            angles[j] = self.near(angles[j - 1], row[j]);
        }
        for j in (0..middle).rev() {
            angles[j] = self.near(angles[j + 1], row[j]);
        }
        let range = angles
            .iter()
            .copied()
            .minmax()
            .into_option()
            .unwrap_or((start, start));
        let unwound = row
            .iter()
            .zip(angles)
            .map(|(p, angle)| {
                let d = *p - self.origin;
                let along = d.dot(self.axis);
                Point2::new((d - self.axis * along).length(), along - self.rise * angle)
            })
            .collect();
        (unwound, range)
    }
}

/// The ends of the line nearest `points` in least squares, at the first and last of their feet,
/// where every point is within `bound` of it.
fn line_through(points: &[Point2], bound: f64) -> Option<[Point2; 2]> {
    let count = points.len() as f64;
    let centre = points.iter().fold(Vector2::ZERO, |sum, p| sum + *p) / count;
    let (xx, xy, yy) = points.iter().fold((0., 0., 0.), |(xx, xy, yy), p| {
        let d = *p - centre;
        (xx + d.x * d.x, xy + d.x * d.y, yy + d.y * d.y)
    });
    // The direction of most spread, from the points' second moments.
    let angle = real::atan2(2. * xy, xx - yy) / 2.;
    let along = Vector2::new(real::cos(angle), real::sin(angle));
    let across = Vector2::new(-along.y, along.x);
    if points
        .iter()
        .any(|p| (*p - centre).dot(across).abs() > bound)
    {
        return None;
    }
    let (from, to) = points
        .iter()
        .map(|p| (*p - centre).dot(along))
        .minmax()
        .into_option()?;
    Some([centre + along * from, centre + along * to])
}

#[cfg(test)]
mod tests {
    use golf_core::nurbs::KnotVector;
    use golf_core::nurbs::SplineSurface;

    use super::*;

    /// How many arcs of 60° the flanks have: two turns.
    const ARCS: usize = 12;
    /// How far the flanks rise each turn.
    const LEAD: f64 = 1.;
    /// Bounds just over and just under how far the flanks' rational arcs, whose middle control
    /// points rise halfway, are from a helix of this lead where they are sampled: 1.478e-3, a
    /// quarter of the way along each arc.
    const OVER: f64 = 1.5e-3;
    const UNDER: f64 = 1.45e-3;

    /// A flank from radius 3 to radius 3.6, falling 0.3 across, about z as a file writes one:
    /// arcs of 60°, each a rational quadratic whose middle control point rises halfway, at the
    /// heights `height` gives each control point's angle.
    fn flank(height: impl Fn(f64) -> f64) -> NurbsSurface {
        let half = 30_f64.to_radians();
        let row = |radius: f64, drop: f64| {
            (0..=2 * ARCS)
                .map(|k| {
                    let angle = half * k as f64;
                    let reach = match k % 2 {
                        0 => radius,
                        _ => radius / real::cos(half),
                    };
                    // A middle control point rises halfway between its arc's ends.
                    let rise = match k % 2 {
                        0 => height(angle),
                        _ => (height(angle - half) + height(angle + half)) / 2.,
                    };
                    Point3::new(
                        reach * real::cos(angle),
                        reach * real::sin(angle),
                        rise - drop,
                    )
                })
                .collect_vec()
        };
        let points = [row(3., 0.), row(3.6, 0.3)].concat();
        let weights = (0..2)
            .flat_map(|_| {
                (0..=2 * ARCS).map(|k| match k % 2 {
                    0 => 1.,
                    _ => real::cos(half),
                })
            })
            .collect();
        let v = [0., 0., 0.]
            .into_iter()
            .chain((1..ARCS).flat_map(|i| [i as f64; 2]))
            .chain([ARCS as f64; 3])
            .collect();
        let spline = SplineSurface::new(
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots"),
            KnotVector::new(v, 2, false).expect("quadratic knots"),
            points,
            Some(weights),
        )
        .expect("valid control points");
        NurbsSurface::new(spline)
    }

    /// The screw of all of `nurbs`, placed far from the origin.
    fn screw_of(nurbs: &NurbsSurface, bound: f64) -> Option<Screw> {
        let far = Rigid::new(Isometry3::from_translation(Vector3::new(1e6, -2e6, 3e6)))
            .expect("a translation");
        screw(nurbs, far, nurbs.spline().domain(), bound)
    }

    #[test]
    fn arcs_rising_round_an_axis_are_a_helicoid_within_their_unevenness() {
        let even = flank(|angle| LEAD * angle / TAU);
        let screw = screw_of(&even, OVER).expect("a helicoid within its unevenness");
        // Over its two turns the helix is within the bound of the lead's.
        let turn = 2. * TAU;
        assert!(
            (screw.rise - LEAD / TAU).abs() * turn <= OVER,
            "{}",
            screw.rise
        );
        assert!(screw_of(&even, UNDER).is_none());
    }

    #[test]
    fn a_screw_whose_lead_grows_is_not_a_helicoid() {
        // The lead grows by a tenth over the two turns.
        let growing = flank(|angle| LEAD * angle / TAU * (1. + angle / (40. * TAU)));
        assert!(screw_of(&growing, OVER).is_none());
    }

    #[test]
    fn a_surface_of_revolution_is_not_a_helicoid() {
        let level = flank(|_| 0.);
        assert!(screw_of(&level, OVER).is_none());
    }
}
