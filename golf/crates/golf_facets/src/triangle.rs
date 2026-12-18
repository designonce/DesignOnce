/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Closest points between points, segments and triangles.

use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use robust::Coord3D;
use robust::orient3d;

pub(crate) type Triangle = [Point3; 3];

/// The point of the triangle nearest `p`.
pub(crate) fn closest_on_triangle(p: &Point3, [a, b, c]: &Triangle) -> Point3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0. && d2 <= 0. {
        return *a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0. && d4 <= d3 {
        return *b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0. && d1 >= 0. && d3 <= 0. {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0. && d5 <= d6 {
        return *c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0. && d2 >= 0. && d6 <= 0. {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0. && d4 - d3 >= 0. && d5 - d6 >= 0. {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1. / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

/// The nearest points of the segments from `p1` to `q1` and from `p2` to `q2`, in that order.
fn segment_closest((p1, q1): (&Point3, &Point3), (p2, q2): (&Point3, &Point3)) -> [Point3; 2] {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.length_squared(), d2.length_squared(), d2.dot(r));
    let (s, t) = if a <= f64::MIN_POSITIVE && e <= f64::MIN_POSITIVE {
        (0., 0.)
    } else if a <= f64::MIN_POSITIVE {
        (0., (f / e).clamp(0., 1.))
    } else {
        let c = d1.dot(r);
        if e <= f64::MIN_POSITIVE {
            ((-c / a).clamp(0., 1.), 0.)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom > 0. {
                ((b * f - c * e) / denom).clamp(0., 1.)
            } else {
                0.
            };
            let mut t = (b * s + f) / e;
            if t < 0. {
                t = 0.;
                s = (-c / a).clamp(0., 1.);
            } else if t > 1. {
                t = 1.;
                s = ((b - c) / a).clamp(0., 1.);
            }
            (s, t)
        }
    };
    [p1 + d1 * s, p2 + d2 * t]
}

struct Contact {
    point: Point3,
    depth: f64,
}

fn orient(a: Point3, b: Point3, c: Point3, p: Point3) -> f64 {
    let coord = |p: Point3| Coord3D {
        x: p.x,
        y: p.y,
        z: p.z,
    };
    orient3d(coord(a), coord(b), coord(c), coord(p))
}

/// A noncoplanar segment's contact, with zero depth at an endpoint.
fn crossing((p, q): (&Point3, &Point3), [a, b, c]: &Triangle) -> Option<Contact> {
    let (dp, dq) = (orient(*a, *b, *c, *p), orient(*a, *b, *c, *q));
    // These comparisons are exact orientation signs, not determinant epsilon tests.
    if (dp == 0. && dq == 0.) || (dp > 0. && dq > 0.) || (dp < 0. && dq < 0.) {
        return None;
    }
    let sides = [
        orient(*p, *q, *a, *b),
        orient(*p, *q, *b, *c),
        orient(*p, *q, *c, *a),
    ];
    if !(sides.iter().all(|&s| s >= 0.) || sides.iter().all(|&s| s <= 0.)) {
        return None;
    }
    let largest = dp.abs().max(dq.abs());
    let (wp, wq) = (dp.abs() / largest, dq.abs() / largest);
    let point = if wp <= wq {
        p + (q - p) * (wp / (wp + wq))
    } else {
        q + (p - q) * (wq / (wp + wq))
    };
    let depth = dp.abs().min(dq.abs()) / (b - a).cross(c - a).length();
    Some(Contact { point, depth })
}

fn edges(t: &Triangle) -> [(&Point3, &Point3); 3] {
    [(&t[0], &t[1]), (&t[1], &t[2]), (&t[2], &t[0])]
}

/// Whether an edge passes strictly through the other beyond coordinate rounding.
/// Coplanar overlap, endpoint contact and shared corners alone are touches.
pub(crate) fn meet(a: &Triangle, b: &Triangle, shared: Option<(usize, usize)>, near: f64) -> bool {
    let straddles = |t: &Triangle, of: &Triangle| {
        let bound = near * (of[1] - of[0]).cross(of[2] - of[0]).length();
        let sides = t.map(|p| orient(of[0], of[1], of[2], p));
        sides.iter().any(|&s| s > bound) && sides.iter().any(|&s| s < -bound)
    };
    // An edge can meet an edge without crossing either triangle's interior.
    if !straddles(a, b) || !straddles(b, a) {
        return false;
    }
    let direction = (a[1] - a[0])
        .cross(a[2] - a[0])
        .cross((b[1] - b[0]).cross(b[2] - b[0]))
        .abs();
    let axis = if direction.x >= direction.y && direction.x >= direction.z {
        0
    } else if direction.y >= direction.z {
        1
    } else {
        2
    };
    let interval = |t: &Triangle, of: &Triangle| {
        edges(t)
            .into_iter()
            .filter_map(|(p, q)| {
                let (dp, dq) = (
                    orient(of[0], of[1], of[2], *p),
                    orient(of[0], of[1], of[2], *q),
                );
                if dp == 0. {
                    Some((p - a[0])[axis])
                } else if (dp > 0. && dq < 0.) || (dp < 0. && dq > 0.) {
                    Some(((p - a[0]) + (q - p) * (dp / (dp - dq)))[axis])
                } else {
                    None
                }
            })
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| {
                [lo.min(p), hi.max(p)]
            })
    };
    let [alo, ahi] = interval(a, b);
    let [blo, bhi] = interval(b, a);
    // A single common endpoint has no overlap of the interval interiors.
    if ahi.min(bhi) <= alo.max(blo) {
        return false;
    }
    let crosses = |e, t| crossing(e, t).is_some_and(|contact| contact.depth > near);
    match shared {
        None => edges(a).iter().any(|e| crosses(*e, b)) || edges(b).iter().any(|e| crosses(*e, a)),
        // A contact away from a shared corner leaves through its opposite side.
        Some((i, j)) => crosses(edges(a)[(i + 1) % 3], b) || crosses(edges(b)[(j + 1) % 3], a),
    }
}

/// The nearest points of two triangles, of `a` then of `b`: one point where they cross, otherwise
/// reached at a corner of one against the other or between two of their edges.
pub(crate) fn triangle_closest(a: &Triangle, b: &Triangle) -> [Point3; 2] {
    let crossing = edges(a)
        .iter()
        .find_map(|e| crossing(*e, b))
        .or_else(|| edges(b).iter().find_map(|e| crossing(*e, a)));
    if let Some(contact) = crossing {
        return [contact.point, contact.point];
    }
    let corners = a
        .iter()
        .map(|p| [*p, closest_on_triangle(p, b)])
        .chain(b.iter().map(|p| [closest_on_triangle(p, a), *p]));
    let sides = edges(a)
        .into_iter()
        .flat_map(|e| edges(b).into_iter().map(move |f| segment_closest(e, f)));
    let gap = |[p, q]: &[Point3; 2]| (q - p).length_squared();
    corners
        .chain(sides)
        .fold([a[0], closest_on_triangle(&a[0], b)], |best, pair| {
            if gap(&pair) < gap(&best) { pair } else { best }
        })
}

/// The solid angle the triangle covers seen from `p`, by Van Oosterom and Strackee.
pub(crate) fn solid_angle(p: &Point3, t: &Triangle) -> f64 {
    let [a, b, c]: [Vector3; 3] = t.map(|v| v - p);
    let (la, lb, lc) = (a.length(), b.length(), c.length());
    let numerator = a.dot(b.cross(c));
    let denominator = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
    2. * real::atan2(numerator, denominator)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FacetBody;

    fn face(points: Triangle) -> FacetBody {
        FacetBody::new(points.to_vec(), vec![[0, 1, 2]])
            .expect("the triangle has three finite corners")
    }

    #[test]
    fn a_triangle_inside_another_in_its_plane_touches_it_far_from_the_origin() {
        for x in [0., 2_f64.powi(40)] {
            // The second triangle lies strictly inside the first.
            let corners = [(0., 0.), (1., 0.), (0., 1.)].into_iter().chain([
                (0.125, 0.125),
                (0.625, 0.125),
                (0.125, 0.625),
            ]);
            let points = corners.map(|(u, v)| Point3::new(x + u, v, 0.)).collect();
            let body = FacetBody::new(points, vec![[0, 1, 2], [3, 4, 5]]).expect("two triangles");
            assert_eq!(body.issues(), [], "at x = {x}");
        }
    }

    fn assert_crossing(a: Triangle, b: Triangle, proper: bool) {
        let permutations = [
            [0, 1, 2],
            [1, 2, 0],
            [2, 0, 1],
            [0, 2, 1],
            [2, 1, 0],
            [1, 0, 2],
        ];
        for scale in [0.125, 1., 8.] {
            for shift in [Vector3::ZERO, Vector3::splat(2_f64.powi(20))] {
                for order in permutations {
                    let a = order.map(|i| a[i] * scale + shift);
                    let b = b.map(|p| p * scale + shift);
                    for (a, b) in [(a, b), (b, a)] {
                        let body = FacetBody::new(
                            a.into_iter().chain(b).collect(),
                            vec![[0, 1, 2], [3, 4, 5]],
                        )
                        .expect("two triangles have finite points");
                        let expected = if proper {
                            vec![crate::FacetIssue::Crossing { triangles: [0, 1] }]
                        } else {
                            vec![]
                        };
                        assert_eq!(body.issues(), expected, "scale {scale}, shift {shift:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn edge_interiors_touch_at_one_point_without_crossing() {
        let a = [Point3::ZERO, Point3::X * 2., Point3::Y * 2.];
        let b = [
            Point3::new(1., 1., -1.),
            Point3::new(1., 1., 1.),
            Point3::new(1., 3., 0.),
        ];
        assert_crossing(a, b, false);
        for scale in [0.125, 1., 8.] {
            for shift in [Vector3::ZERO, Vector3::splat(2_f64.powi(20))] {
                for i in 0..3 {
                    for j in 0..3 {
                        let a = std::array::from_fn(|k| a[(k + i) % 3] * scale + shift);
                        let b = std::array::from_fn(|k| b[(k + j) % 3] * scale + shift);
                        assert_eq!(face(a).distance(&face(b)), 0.);
                        assert!(!meet(&a, &b, None, 0.));
                    }
                }
            }
        }
    }

    #[test]
    fn disjoint_triangles_beside_a_plane_line_do_not_cross() {
        // The intersection line of these planes misses both triangle interiors.
        let rise = 2_f64.powi(-40);
        let a = [Point3::ZERO, Point3::X, Point3::Y];
        let b = [
            Point3::new(1.25, 0., -rise),
            Point3::new(2., 0., rise),
            Point3::new(1.25, 1., rise),
        ];
        assert_crossing(a, b, false);
        assert!(face(a).distance(&face(b)) > 0.);
    }

    #[test]
    fn near_parallel_segments_distinguish_crossing_from_disjoint() {
        let a = [
            Point3::ZERO,
            Point3::new(1., 0., 0.3),
            Point3::new(0., 1., 0.7),
        ];
        // Binary-grid x/y values with independently rounded heights on a tilted plane.
        let p = Point3::new(-0.4375, 0.4375, 0.17500000000000018);
        let q = Point3::new(1., -0.5, -0.05000000000000021);
        for scale in [0.125, 1., 8.] {
            for shift in [Vector3::ZERO, Vector3::X * 2_f64.powi(20)] {
                for order in [
                    [0, 1, 2],
                    [1, 2, 0],
                    [2, 0, 1],
                    [0, 2, 1],
                    [2, 1, 0],
                    [1, 0, 2],
                ] {
                    let a = order.map(|i| a[i] * scale + shift);
                    let (p, q) = (p * scale + shift, q * scale + shift);
                    assert!(crossing((&p, &q), &a).is_none());
                    assert!(crossing((&q, &p), &a).is_none());
                }
            }
        }
        assert_crossing(a, [p, q, p + Vector3::Z], false);
        let flat = [Point3::ZERO, Point3::X, Point3::Y];
        let rise = 2_f64.powi(-40);
        let p = Point3::new(0.25, 0.25, -rise);
        let q = Point3::new(0.5, 0.25, rise);
        assert!(crossing((&p, &q), &flat).is_some());
    }

    #[test]
    fn vertex_one_rounding_step_to_either_side_is_a_touch() {
        let a = [Point3::ZERO, Point3::X * 2., Point3::Y * 2.];
        for side in [-1., 1.] {
            let b = [
                Point3::new(0.25, 0.25, side * f64::EPSILON),
                Point3::new(0.75, 0.25, 1.),
                Point3::new(0.25, 0.75, 1.),
            ];
            assert_crossing(a, b, false);
            if side < 0. {
                assert_eq!(face(a).distance(&face(b)), 0.);
            } else {
                assert_eq!(face(a).distance(&face(b)), f64::EPSILON);
            }
        }
    }

    #[test]
    fn clear_pass_through_is_a_proper_crossing() {
        let a = [Point3::ZERO, Point3::X * 2., Point3::Y * 2.];
        let b = [
            Point3::new(0.25, 0.25, -0.5),
            Point3::new(0.75, 0.25, 0.5),
            Point3::new(0.25, 0.75, 0.5),
        ];
        assert_crossing(a, b, true);
        assert_eq!(face(a).distance(&face(b)), 0.);
    }

    #[test]
    fn passage_must_exceed_the_coordinate_rounding_depth() {
        let a = [Point3::ZERO, Point3::X * 2., Point3::Y * 2.];
        let rounding = face(a).coordinate_rounding_depth();
        assert_eq!(rounding, 64. * f64::EPSILON * 2.);
        for (depth, proper) in [
            (rounding.next_down(), false),
            (rounding, false),
            (rounding.next_up(), true),
        ] {
            let b = [
                Point3::new(0.25, 0.25, -depth),
                Point3::new(0.75, 0.25, 1.),
                Point3::new(0.25, 0.75, 1.),
            ];
            assert_eq!(meet(&a, &b, None, rounding), proper);
            assert_eq!(face(a).distance(&face(b)), 0.);
        }
    }

    #[test]
    fn shared_point_indices_exclude_only_the_shared_contact() {
        let points = vec![
            Point3::ZERO,
            Point3::X * 2.,
            Point3::Y * 2.,
            Point3::Z,
            -Point3::X,
        ];
        let edge = FacetBody::new(points.clone(), vec![[0, 1, 2], [0, 1, 3]])
            .expect("triangles share a side");
        assert_eq!(edge.issues(), []);
        let corner =
            FacetBody::new(points, vec![[0, 1, 2], [0, 3, 4]]).expect("triangles share a corner");
        assert_eq!(corner.issues(), []);
        let folded = FacetBody::new(
            vec![
                Point3::ZERO,
                Point3::X * 2.,
                Point3::Y * 2.,
                Point3::new(0.5, 0.5, -1.),
                Point3::new(0.5, 0.5, 1.),
            ],
            vec![[0, 1, 2], [0, 3, 4]],
        )
        .expect("triangles share a corner and cross elsewhere");
        assert_eq!(
            folded.issues(),
            [crate::FacetIssue::Crossing { triangles: [0, 1] }]
        );
    }

    #[test]
    fn endpoint_and_coplanar_contacts_are_touches() {
        let a = [Point3::ZERO, Point3::X * 2., Point3::Y * 2.];
        for b in [
            [
                Point3::new(0.25, 0.25, 0.),
                Point3::new(0.75, 0.25, 1.),
                Point3::new(0.25, 0.75, 1.),
            ],
            [
                Point3::new(0.25, 0.25, 0.),
                Point3::new(0.75, 0.25, 0.),
                Point3::new(0.25, 0.75, 0.),
            ],
            [Point3::ZERO, -Point3::X, Point3::Z],
            [Point3::ZERO, Point3::X * 2., Point3::Z],
        ] {
            assert_crossing(a, b, false);
            assert_eq!(face(a).distance(&face(b)), 0.);
        }
    }

    #[test]
    fn translated_perpendicular_edges_are_nearest_at_their_midpoints() {
        let x = 2_f64.powi(40);
        for half_width in [0.25, 2.] {
            let a = face([
                Point3::new(x - half_width, 0., 0.),
                Point3::new(x + half_width, 0., 0.),
                Point3::new(x, 0., -2.),
            ]);
            let b = face([
                Point3::new(x, -half_width, 1.),
                Point3::new(x, half_width, 1.),
                Point3::new(x, 0., 3.),
            ]);
            assert_eq!(a.distance(&b), 1., "half-width {half_width}");
        }
    }

    #[test]
    fn an_edge_through_a_face_has_zero_distance_even_at_a_shallow_angle() {
        let a = face([Point3::ZERO, Point3::X * 2., Point3::Y * 2.]);
        for rise in [2_f64.powi(-55), 0.25] {
            let b = face([
                Point3::new(0.25, 0.25, -rise),
                Point3::new(0.75, 0.25, rise),
                Point3::new(0.75, 0.5, rise),
            ]);
            assert_eq!(a.distance(&b), 0., "rise {rise}");
        }
    }
}
