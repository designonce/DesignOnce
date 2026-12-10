/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Putting curves and surfaces into a standard form.
//!
//! Centred on the origin, the rounding in evaluating a curve or surface is in proportion to its
//! size rather than to its distance from the origin. Parameterised by length, a unit of parameter
//! is about a unit of length, so tolerances on parameters mean about the same everywhere.

use golf_spaces::Coords;
use golf_spaces::Vector3;
use itertools::Itertools;

use crate::error::GeometryError;
use crate::nurbs::Homogeneous;
use crate::nurbs::ParameterMap;
use crate::nurbs::Spline;
use crate::nurbs::SplineSurface;

/// The narrowest domain [`Spline::parameterized_by_length`] and
/// [`SplineSurface::parameterized_by_length`] give, as a share of the size of the control points'
/// box: a curve shorter than that is squeezed into a domain where parameters are bunched too
/// closely to tell apart. A curve of no size takes a domain of one.
pub const MIN_DOMAIN_SHARE: f64 = 1e-6;
/// How closely lengths are measured for parameterising by them, as a share of the size of the
/// control points' box.
const LENGTH_SHARE: f64 = 1e-9;

/// The length of the box's diagonal, where it is finite.
pub(in crate::nurbs) fn size<V: Coords>(aabb: &golf_bvh::Aabb<V>) -> f64 {
    let d = (aabb.max - aabb.min).length();
    if d.is_finite() { d } else { 0. }
}

/// The domain a curve or isocurve of `length` takes, in a net of `size`.
fn by_length(length: f64, size: f64) -> f64 {
    match length.max(MIN_DOMAIN_SHARE * size) {
        d if d > 0. && d.is_finite() => d,
        _ => 1.,
    }
}

impl<V: Coords> Spline<V> {
    /// The curve moved so its control points' box is centred on the origin, and the translation
    /// that moved it. An error where the box's centre overflows.
    pub fn recentred(&self) -> Result<(Self, V), GeometryError> {
        let aabb = self.control_box();
        let translation = -(aabb.min + aabb.max) / 2.;
        Ok((self.translated(&translation)?, translation))
    }

    /// The curve with its knots mapped linearly onto a domain from zero to its length, or to
    /// [`MIN_DOMAIN_SHARE`] of its size if that is longer, and the map.
    pub fn parameterized_by_length(&self) -> Result<(Self, ParameterMap), GeometryError> {
        let size = size(&self.control_box());
        let length = self
            .arc_length((LENGTH_SHARE * size).max(f64::MIN_POSITIVE))
            .value;
        let map = ParameterMap {
            from: self.domain(),
            to: (0., by_length(length, size)),
        };
        Ok((self.reparameterized(map.to.0, map.to.1)?, map))
    }
}

impl SplineSurface {
    /// The surface moved so its control points' box is centred on the origin, and the translation
    /// that moved it. An error where the box's centre overflows.
    pub fn recentred(&self) -> Result<(Self, Vector3), GeometryError> {
        let aabb = self.control_box();
        let translation = -(aabb.min + aabb.max) / 2.;
        Ok((self.translated(&translation)?, translation))
    }

    /// The surface with its knots mapped linearly onto domains from zero to the length of its
    /// longest isocurve each way, or to [`MIN_DOMAIN_SHARE`] of its size where that is longer,
    /// and the maps of u and v.
    pub fn parameterized_by_length(&self) -> Result<(Self, [ParameterMap; 2]), GeometryError> {
        let (min, max) = self.domain();
        let size = size(&self.control_box());
        let (u, v) = self.isocurve_lengths((LENGTH_SHARE * size).max(f64::MIN_POSITIVE));
        let maps = [(min.x, max.x, u), (min.y, max.y, v)].map(|(from_min, from_max, length)| {
            ParameterMap {
                from: (from_min, from_max),
                to: (0., by_length(length, size)),
            }
        });
        Ok((self.reparameterized(maps[0].to, maps[1].to)?, maps))
    }

    /// The surface with each clamped edge whose control points are all within `tolerance` of its
    /// first collapsed to exactly one point, the middle of their box; edges that share a corner
    /// collapse together, to the middle of the box of all their control points. With it, the
    /// furthest any control point moved from where it was, which no point of the surface moves
    /// further than.
    pub fn with_degenerate_edges_snapped(&self, tolerance: f64) -> (Self, f64) {
        let edges = self.degenerate_edges_within(tolerance);
        let (count_u, count_v) = self.counts();
        let (u, v) = (self.u_knots(), self.v_knots());
        let ends = [false, true];
        // The control points of each side that collapses, at the ends of u and of v.
        let u_sides = ends
            .into_iter()
            .filter(|&end| edges.u[usize::from(end)].is_some() && u.clamped_at(end))
            .map(|end| {
                let row = match end {
                    false => 0,
                    true => count_u - 1,
                };
                (0..count_v).map(|j| row * count_v + j).collect_vec()
            })
            .collect_vec();
        let v_sides = ends
            .into_iter()
            .filter(|&end| edges.v[usize::from(end)].is_some() && v.clamped_at(end))
            .map(|end| {
                let column = match end {
                    false => 0,
                    true => count_v - 1,
                };
                (0..count_u).map(|i| i * count_v + column).collect_vec()
            })
            .collect_vec();
        // A side at an end of u and one at an end of v share a corner, so then all collapsing
        // sides join one group. Two sides at the ends of one parameter share no control point.
        let groups = if u_sides.is_empty() || v_sides.is_empty() {
            u_sides.into_iter().chain(v_sides).collect_vec()
        } else {
            vec![u_sides.into_iter().chain(v_sides).flatten().collect_vec()]
        };
        let original = self.homogeneous();
        let mut net = original.to_vec();
        let mut moved = 0f64;
        for group in groups {
            let aabb = golf_bvh::Aabb::around(group.iter().map(|&i| original[i].point()));
            let middle = (aabb.min + aabb.max) / 2.;
            for i in group {
                moved = moved.max((original[i].point() - middle).length());
                net[i] = Homogeneous::new(middle, original[i].weight);
            }
        }
        let snapped = Self::from_valid(self.u_knots().clone(), self.v_knots().clone(), net);
        (snapped, moved)
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Point3;
    use golf_spaces::Vector2;
    use golf_spaces::Vector3;

    use super::*;
    use crate::nurbs::DEFAULT_TOLERANCE;
    use crate::nurbs::DegenerateEdges;
    use crate::nurbs::KnotVector;

    /// A quarter of a circle of radius 2 about `(10, 20)`.
    fn quarter_circle() -> Spline<Vector2> {
        Spline::new(
            KnotVector::bezier(2).expect("valid"),
            vec![
                Point2::new(12., 20.),
                Point2::new(12., 22.),
                Point2::new(10., 22.),
            ],
            Some(vec![1., std::f64::consts::FRAC_1_SQRT_2, 1.]),
        )
        .expect("valid")
    }

    #[test]
    fn recentring_a_curve() {
        let curve = quarter_circle();
        let (centred, translation) = curve.recentred().expect("a finite curve");
        assert_eq!(translation, Vector2::new(-11., -21.));
        // Dividing out the weight of the middle control point rounds it a little.
        assert_eq!(
            centred.control_box(),
            golf_bvh::Aabb {
                min: Point2::new(-1., -1.),
                max: Point2::new(1.0000000000000004, 1.0000000000000004)
            }
        );
        assert_eq!(centred.point(0.5) - translation, curve.point(0.5));
    }

    #[test]
    fn parameterizing_a_curve_by_length() {
        /// How far the quarter circle's integrated length may be from π by rounding.
        const LENGTH_ROUNDING: f64 = 1e-15;
        /// How far a point at a mapped parameter may be from the same point found directly, by
        /// rounding, for points about 20 from the origin.
        const POINT_ROUNDING: f64 = 1e-14;
        let curve = quarter_circle();
        let (by_length, map) = curve.parameterized_by_length().expect("a finite length");
        let (start, end) = by_length.domain();
        assert_eq!(start, 0.);
        assert!(
            (end - std::f64::consts::PI).abs() <= LENGTH_ROUNDING,
            "{end}"
        );
        let half = map.apply(0.5);
        assert!(
            (half - std::f64::consts::FRAC_PI_2).abs() <= LENGTH_ROUNDING,
            "{half}"
        );
        let apart = (by_length.point(half) - curve.point(0.5)).length();
        assert!(
            apart <= POINT_ROUNDING,
            "the mapped point is {apart} from the curve's"
        );

        // A short curve keeps its own length; one of no size takes a domain of one.
        let short =
            Spline::bezier(vec![Point2::new(0., 0.), Point2::new(0.01, 0.)]).expect("valid");
        let (by_length, _) = short.parameterized_by_length().expect("a finite length");
        assert!((by_length.domain().1 - 0.01).abs() <= 1e-15);
        let point = Spline::bezier(vec![Point2::new(1., 1.), Point2::new(1., 1.)]).expect("valid");
        let (by_length, _) = point.parameterized_by_length().expect("a finite length");
        assert_eq!(by_length.domain(), (0., 1.));
    }

    /// A flat 3 by 7 patch at `(5, 5, 5)`, over a domain 1 by 2.
    fn patch() -> SplineSurface {
        SplineSurface::new(
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid"),
            KnotVector::new(vec![0., 0., 2., 2.], 1, false).expect("valid"),
            vec![
                Point3::new(5., 5., 5.),
                Point3::new(5., 12., 5.),
                Point3::new(8., 5., 5.),
                Point3::new(8., 12., 5.),
            ],
            None,
        )
        .expect("valid")
    }

    #[test]
    fn recentring_and_parameterizing_a_surface() {
        let surface = patch();
        let (centred, translation) = surface.recentred().expect("a finite surface");
        assert_eq!(translation, Vector3::new(-6.5, -8.5, -5.));
        let aabb = centred.control_box();
        assert_eq!(aabb.min + aabb.max, Vector3::ZERO);

        let (by_length, maps) = surface.parameterized_by_length().expect("finite lengths");
        assert_eq!(by_length.domain(), (Point2::ZERO, Point2::new(3., 7.)));
        assert_eq!(
            maps,
            [
                ParameterMap {
                    from: (0., 1.),
                    to: (0., 3.)
                },
                ParameterMap {
                    from: (0., 2.),
                    to: (0., 7.)
                }
            ]
        );
    }

    /// A pole written a little apart, as STEP files often write them, snapped to one point.
    #[test]
    fn snapping_a_degenerate_edge() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let surface = SplineSurface::new(
            KnotVector::bezier(1).expect("valid"),
            KnotVector::bezier(2).expect("valid"),
            vec![
                Point3::new(0., 0., 0.),
                Point3::new(3e-7, 0., 0.),
                Point3::new(0., -2e-7, 0.),
                Point3::new(1., 0., 1.),
                Point3::new(1., 1., 1.),
                Point3::new(0., 1., 1.),
            ],
            Some(vec![1., w, 1., 1., w, 1.]),
        )
        .expect("valid");
        assert_eq!(
            surface.degenerate_edges_within(DEFAULT_TOLERANCE),
            DegenerateEdges::NONE
        );
        // Each control point of the pole is this far from the middle of their box.
        const MOVED: f64 = 1.8027756377319946e-7;
        let (snapped, moved) = surface.with_degenerate_edges_snapped(1e-6);
        assert_eq!(moved, MOVED);
        assert_eq!(
            snapped.degenerate_edges_within(DEFAULT_TOLERANCE),
            DegenerateEdges {
                u: [Some(0.), None],
                v: [None, None]
            }
        );
        assert_eq!(
            snapped.homogeneous()[..3]
                .iter()
                .map(Homogeneous::point)
                .collect::<Vec<_>>(),
            vec![Point3::new(1.5e-7, -1e-7, 0.); 3]
        );
    }

    /// Two short sides of a biquadratic patch that share the corner at the origin, each with its
    /// other two control points at `(d, 0, 0)`, collapse to one point, the middle of both sides'
    /// box, and the furthest move is from where each control point was.
    #[test]
    fn snapping_two_sides_that_share_a_corner() {
        const D: f64 = 1. / 1024.;
        let short = Point3::new(D, 0., 0.);
        let net = vec![
            Point3::ZERO,
            short,
            short,
            short,
            Point3::new(1., 1., 1.),
            Point3::new(1., 3., 2.),
            short,
            Point3::new(3., 1., 2.),
            Point3::new(3., 3., 4.),
        ];
        let surface = SplineSurface::new(
            KnotVector::bezier(2).expect("valid"),
            KnotVector::bezier(2).expect("valid"),
            net.clone(),
            None,
        )
        .expect("valid");
        let sides = DegenerateEdges {
            u: [Some(0.), None],
            v: [Some(0.), None],
        };
        assert_eq!(surface.degenerate_edges_within(1e-3), sides);
        let (snapped, moved) = surface.with_degenerate_edges_snapped(1e-3);
        let points = snapped
            .homogeneous()
            .iter()
            .map(Homogeneous::point)
            .collect::<Vec<_>>();
        let middle = Point3::new(D / 2., 0., 0.);
        // The side u = 0, then the side v = 0.
        for i in [0, 1, 2, 3, 6] {
            assert_eq!(points[i], middle, "control point {i}");
        }
        assert_eq!(snapped.degenerate_edges_within(0.), sides);
        let furthest = net
            .iter()
            .zip(&points)
            .map(|(before, after)| (after - before).length())
            .fold(0., f64::max);
        assert!(moved >= furthest, "{moved} is short of {furthest}");
        assert_eq!(moved, D / 2.);
    }
}
