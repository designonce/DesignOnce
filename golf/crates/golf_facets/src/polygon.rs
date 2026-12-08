/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Polygons split into triangles.

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

/// The polygon's corners split into triangles anticlockwise about its own normal, by cutting off
/// one corner at a time whose triangle holds no other corner. A corner equal to the one before it
/// is left out. A polygon of no area is split as a fan from its first corner, and so is one whose
/// area is within rounding of zero where no triangle of that fan turns against the polygon's normal
/// or no corner can be cut. Gives no triangles where fewer than three distinct corners are left,
/// and `None` for fewer than three corners or where no corner can be cut.
pub fn ear_clip(polygon: &[Point3]) -> Option<Vec<[usize; 3]>> {
    let n = polygon.len();
    if n < 3 {
        return None;
    }
    let corners = (0..n)
        .filter(|&i| polygon[i] != polygon[(i + n - 1) % n])
        .collect::<Vec<_>>();
    let m = corners.len();
    if m < 3 {
        return Some(Vec::new());
    }
    let at = |k: usize| polygon[corners[k % m]];
    let fan = || {
        (1..m - 1)
            .map(|k| [corners[0], corners[k], corners[k + 1]])
            .collect()
    };
    let crosses = (1..m - 1)
        .map(|k| (at(k) - at(0)).cross(at(k + 1) - at(0)))
        .collect::<Vec<_>>();
    let summed: Vector3 = crosses.iter().sum();
    let fan_side = (1..m).map(|k| (at(k) - at(0)).length()).fold(0., f64::max);
    let corner = rounding::size_of((0..m).map(at));
    let flat = (m - 2) as f64 * rounding::of_cross(corner, fan_side, fan_side);
    // A normal within rounding of zero may still be that of a polygon with an area. The fan is
    // kept there only where none of its triangles turns against the normal; otherwise the polygon
    // is clipped about the normal, and split as a fan only where no corner can be cut.
    let unresolved = summed.try_normalize_over(flat).is_none();
    if unresolved && crosses.iter().all(|c| c.dot(summed) >= 0.) {
        return Some(fan());
    }
    let Some(normal) = summed.try_normalize_over(f64::MIN_POSITIVE) else {
        return Some(fan());
    };
    let longest = (0..m)
        .map(|k| at(k + 1) - at(k))
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))?;
    let Some(x) = longest.try_normalize_over(f64::MIN_POSITIVE) else {
        return Some(fan());
    };
    let y = normal.cross(x);
    let flat = (0..m)
        .map(|k| Point2::new((at(k) - at(0)).dot(x), (at(k) - at(0)).dot(y)))
        .collect::<Vec<_>>();
    let turn = |a: Point2, b: Point2, c: Point2| (b - a).perp_dot(c - a);
    let mut left = (0..m).collect::<Vec<_>>();
    let mut triangles = Vec::new();
    while left.len() > 3 {
        let l = left.len();
        let ear = (0..l).find(|&k| {
            let (a, b, c) = (left[(k + l - 1) % l], left[k], left[(k + 1) % l]);
            let (pa, pb, pc) = (flat[a], flat[b], flat[c]);
            turn(pa, pb, pc) > 0.
                && left.iter().all(|&o| {
                    o == a
                        || o == b
                        || o == c
                        || !(turn(pa, pb, flat[o]) >= 0.
                            && turn(pb, pc, flat[o]) >= 0.
                            && turn(pc, pa, flat[o]) >= 0.)
                })
        });
        let Some(ear) = ear else {
            return unresolved.then(fan);
        };
        triangles.push([left[(ear + l - 1) % l], left[ear], left[(ear + 1) % l]]);
        left.remove(ear);
    }
    triangles.push([left[0], left[1], left[2]]);
    Some(
        triangles
            .into_iter()
            .map(|t| t.map(|k| corners[k]))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_concave_polygon_far_from_the_origin_is_clipped_not_fanned() {
        // An L of area 5, whose summed cross products are within rounding of zero at 2^40.
        let outline = [(3., 0.), (3., 1.), (1., 1.), (1., 3.), (0., 3.), (0., 0.)];
        for x in [0., 2_f64.powi(40)] {
            let points = outline.map(|(u, v)| Point3::new(x + u, v, 0.));
            let doubled = ear_clip(&points)
                .expect("the L splits")
                .into_iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| points[i]);
                    (b - a).cross(c - a).z
                })
                .collect::<Vec<_>>();
            assert!(doubled.iter().all(|&d| d > 0.), "at x = {x}: {doubled:?}");
            assert_eq!(doubled.iter().sum::<f64>(), 10., "at x = {x}");
        }
    }
}
