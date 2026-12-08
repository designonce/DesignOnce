/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Nearest points on straight segments, in any number of dimensions.

use crate::Coords;

/// How far along the segment between `ends` the point nearest `p` is, from 0 to 1; 0 where the
/// ends are one point.
pub fn along_segment<V: Coords>(ends: &[V; 2], p: V) -> f64 {
    let direction = ends[1] - ends[0];
    let length_squared = direction.length_squared();
    match length_squared > 0. {
        true => ((p - ends[0]).dot(direction) / length_squared).clamp(0., 1.),
        false => 0.,
    }
}

/// The distance from `p` to the segment between `ends`.
pub fn segment_distance<V: Coords>(ends: &[V; 2], p: V) -> f64 {
    let s = along_segment(ends, p);
    (ends[0] + (ends[1] - ends[0]) * s - p).length()
}

/// The dot product of the wedges `a ∧ b` and `c ∧ d`, from their 2×2 minors: equal to
/// `(a·c)(b·d) - (a·d)(b·c)`, but without its cancellation where `a` and `b` are nearly parallel.
fn wedges_dot<V: Coords>(a: V, b: V, c: V, d: V) -> f64 {
    let mut sum = 0.;
    for i in 0..V::DIM {
        for j in i + 1..V::DIM {
            sum += (a[i] * b[j] - a[j] * b[i]) * (c[i] * d[j] - c[j] * d[i]);
        }
    }
    sum
}

/// The fractions along segments `a` and `b` of their nearest points, and how far apart those are.
pub fn segments_nearest<V: Coords>(a: &[V; 2], b: &[V; 2]) -> (f64, f64, f64) {
    let (d1, d2, r) = (a[1] - a[0], b[1] - b[0], a[0] - b[0]);
    let (aa, ee, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let at = |s: f64, t: f64| (a[0] + d1 * s - (b[0] + d2 * t)).length();
    if aa <= 0. && ee <= 0. {
        return (0., 0., r.length());
    }
    if aa <= 0. {
        let t = (f / ee).clamp(0., 1.);
        return (0., t, at(0., t));
    }
    let c = d1.dot(r);
    if ee <= 0. {
        let s = (-c / aa).clamp(0., 1.);
        return (s, 0., at(s, 0.));
    }
    let bb = d1.dot(d2);
    // `aa·ee - bb²` and `bb·f - c·ee`, as wedges, so that segments crossing at a small angle keep
    // their crossing.
    let denom = wedges_dot(d1, d2, d1, d2);
    let mut s = match denom > 0. {
        true => (wedges_dot(d1, d2, d2, r) / denom).clamp(0., 1.),
        false => 0.,
    };
    let mut t = (bb * s + f) / ee;
    if t < 0. {
        t = 0.;
        s = (-c / aa).clamp(0., 1.);
    } else if t > 1. {
        t = 1.;
        s = ((bb - c) / aa).clamp(0., 1.);
    }
    (s, t, at(s, t))
}
