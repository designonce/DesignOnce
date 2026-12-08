/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Closest points between points, segments and triangles.

use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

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

/// Whether the segment from `p` to `q` passes through the triangle.
fn crosses(segment: (&Point3, &Point3), triangle: &Triangle) -> bool {
    crossing(segment, triangle).is_some()
}

/// Where the segment from `p` to `q` passes through the triangle.
fn crossing((p, q): (&Point3, &Point3), [a, b, c]: &Triangle) -> Option<Point3> {
    let (e1, e2, d) = (b - a, c - a, q - p);
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det.abs() <= f64::MIN_POSITIVE {
        return None;
    }
    let s = p - a;
    let u = s.dot(h) / det;
    if !(0. ..=1.).contains(&u) {
        return None;
    }
    let qv = s.cross(e1);
    let v = d.dot(qv) / det;
    if v < 0. || u + v > 1. {
        return None;
    }
    let t = e2.dot(qv) / det;
    (0. ..=1.).contains(&t).then(|| p + d * t)
}

fn edges(t: &Triangle) -> [(&Point3, &Point3); 3] {
    [(&t[0], &t[1]), (&t[1], &t[2]), (&t[2], &t[0])]
}

/// Whether the triangles cross, touch or overlap, apart from where they share a corner: `shared`
/// names that corner of each. Triangles are in one plane where each corner of either is within
/// `near` of the other's plane.
pub(crate) fn meet(a: &Triangle, b: &Triangle, shared: Option<(usize, usize)>, near: f64) -> bool {
    if within_plane(a, b, near) && within_plane(b, a, near) {
        return overlap(a, b, near);
    }
    match shared {
        None => edges(a).iter().any(|e| crosses(*e, b)) || edges(b).iter().any(|e| crosses(*e, a)),
        // Where they share a corner, they meet elsewhere only along a line from it, which leaves
        // one of them through the side opposite that corner.
        Some((i, j)) => crosses(edges(a)[(i + 1) % 3], b) || crosses(edges(b)[(j + 1) % 3], a),
    }
}

/// Whether each corner of `t` is within `near` of the plane of `of`, which has an area.
fn within_plane(t: &Triangle, of: &Triangle, near: f64) -> bool {
    // Only a zero cross product has no normal. One within rounding of zero is still used: refusing
    // it would send triangles that overlap in one plane to the test for crossing edges, which finds
    // none there.
    let normal = (of[1] - of[0])
        .cross(of[2] - of[0])
        .try_normalize_over(f64::MIN_POSITIVE);
    normal.is_some_and(|n| t.iter().all(|p| (p - of[0]).dot(n).abs() <= near))
}

/// Whether triangles in one plane overlap by more than `near`: no side of either has the other
/// wholly beyond it.
fn overlap(a: &Triangle, b: &Triangle, near: f64) -> bool {
    let (e1, e2) = (a[1] - a[0], a[2] - a[0]);
    let normal = e1.cross(e2);
    let corner = rounding::size_of(a.iter().chain(b).copied());
    let beyond = |(u, v): (&Point3, &Point3)| {
        // A product of three differences of points, each at most `longest`.
        let longest = e1.length().max(e2.length()).max((v - u).length());
        let flat = rounding::of_cross(corner, longest, longest) * longest;
        let Some(out) = normal.cross(v - u).try_normalize_over(flat) else {
            return false;
        };
        let span = |t: &Triangle| {
            t.iter()
                .map(|p| (p - u).dot(out))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                })
        };
        let ((a_lo, a_hi), (b_lo, b_hi)) = (span(a), span(b));
        a_hi <= b_lo + near || b_hi <= a_lo + near
    };
    !edges(a).into_iter().chain(edges(b)).any(beyond)
}

/// The nearest points of two triangles, of `a` then of `b`: one point where they cross, otherwise
/// reached at a corner of one against the other or between two of their edges.
pub(crate) fn triangle_closest(a: &Triangle, b: &Triangle) -> [Point3; 2] {
    let crossing = edges(a)
        .iter()
        .find_map(|e| crossing(*e, b))
        .or_else(|| edges(b).iter().find_map(|e| crossing(*e, a)));
    if let Some(p) = crossing {
        return [p, p];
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
    fn a_triangle_inside_another_in_its_plane_crosses_it_far_from_the_origin() {
        for x in [0., 2_f64.powi(40)] {
            // The second triangle lies strictly inside the first.
            let corners = [(0., 0.), (1., 0.), (0., 1.)].into_iter().chain([
                (0.125, 0.125),
                (0.625, 0.125),
                (0.125, 0.625),
            ]);
            let points = corners.map(|(u, v)| Point3::new(x + u, v, 0.)).collect();
            let body = FacetBody::new(points, vec![[0, 1, 2], [3, 4, 5]]).expect("two triangles");
            assert_eq!(
                body.issues(),
                [crate::FacetIssue::Crossing { triangles: [0, 1] }],
                "at x = {x}"
            );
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
