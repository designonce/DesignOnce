/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Point2;

fn coord(p: Point2) -> robust::Coord<f64> {
    robust::Coord { x: p.x, y: p.y }
}

/// Positive when `a`, `b`, `c` turn anticlockwise, zero when they are collinear. Exact.
pub fn orient(a: Point2, b: Point2, c: Point2) -> f64 {
    robust::orient2d(coord(a), coord(b), coord(c))
}

/// Positive when `d` is inside the circle through the anticlockwise triangle `a`, `b`, `c`. Exact.
pub(crate) fn incircle(a: Point2, b: Point2, c: Point2, d: Point2) -> f64 {
    robust::incircle(coord(a), coord(b), coord(c), coord(d))
}

/// Whether `p` is inside or on the anticlockwise triangle `a`, `b`, `c`.
pub(in crate::mesh) fn in_triangle(a: Point2, b: Point2, c: Point2, p: Point2) -> bool {
    orient(a, b, p) >= 0. && orient(b, c, p) >= 0. && orient(c, a, p) >= 0.
}

/// Whether the closed segments `a`–`b` and `c`–`d` share a point.
pub(in crate::mesh) fn segments_meet(a: Point2, b: Point2, c: Point2, d: Point2) -> bool {
    let (d1, d2) = (orient(a, b, c), orient(a, b, d));
    let (d3, d4) = (orient(c, d, a), orient(c, d, b));
    if d1 * d2 < 0. && d3 * d4 < 0. {
        return true;
    }
    let within = |p: Point2, q: Point2, r: Point2| {
        r.x >= p.x.min(q.x) && r.x <= p.x.max(q.x) && r.y >= p.y.min(q.y) && r.y <= p.y.max(q.y)
    };
    (d1 == 0. && within(a, b, c))
        || (d2 == 0. && within(a, b, d))
        || (d3 == 0. && within(c, d, a))
        || (d4 == 0. && within(c, d, b))
}
