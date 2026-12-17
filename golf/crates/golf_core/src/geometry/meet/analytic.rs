/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Closed forms for lines and conics, as sinusoids placed by isometries: the nearest point of one
//! to a point, and where two meet.
//!
//! In a plane a conic `o + a·cos φ + b·sin φ` is where `|M⁻¹(x - o)| = 1`, with `M` the matrix of
//! `a` and `b`; putting the other curve into that gives a quadratic in a line's `u`, or a
//! trigonometric polynomial of degree two in a conic's angle. In space, each curve first meets the
//! other's plane, or, lying in it, is taken to the plane's two coordinates.

use core::f64::consts::TAU;

use golf_spaces::Coords;
use golf_spaces::Vector2;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Itertools;

use super::Meet;
use super::TOUCHING;
use super::Track;
use super::cross;
use super::nearest;
use super::roots::Trig;
use super::sine;

#[cfg(test)]
mod affine_tests {
    use golf_spaces::Isometry3;
    use golf_spaces::Point3;
    use golf_spaces::Rigid;

    use super::*;

    fn line(weights: Option<Vec<f64>>) -> crate::geometry::Curve {
        let knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 4., 4.], 1, false).expect("one linear span");
        crate::geometry::Curve::Nurbs(
            crate::geometry::NurbsCurve::new(
                crate::nurbs::Spline::new(
                    knots,
                    vec![Point3::new(2., -1., 0.5), Point3::new(6., 3., 0.5)],
                    weights,
                )
                .expect("two control points"),
            )
            .expect("knots start at zero"),
        )
    }

    fn general_nearest<T: Track<Point3>>(
        ranged: &crate::geometry::meet::Ranged<'_, Point3, T>,
        query: Point3,
    ) -> crate::geometry::meet::Nearest<Point3> {
        let (lo, hi) = ranged.range;
        let track = ranged.track();
        let start = super::super::nearest_at(track, lo, query);
        let end = super::super::nearest_at(track, hi, query);
        let best = super::super::nearer(start, end);
        let candidates = ranged.near(query, best.distance);
        super::super::nearest_on_leaves(&ranged.bounded, candidates, query, best)
    }

    #[test]
    fn affine_nurbs_nearest_candidates_keep_native_parameters_and_trim() {
        for shift in [Point3::ZERO, Point3::splat(1e6)] {
            let geometry = line(Some(vec![2., 2.]));
            let curve = super::super::placed(
                &geometry,
                Rigid::new(Isometry3::from_translation(shift)).expect("a translation"),
            );
            for (lo, hi) in [(0., 4.), (1., 3.)] {
                let ranged = crate::geometry::meet::Ranged::new(&curve, (lo, hi));
                for u in [-1., 0., 0.5, 2., 3.5, 4., 5.] {
                    let query = shift + Point3::new(2. + u, -1. + u, 1.5);
                    let expected = u.clamp(lo, hi);
                    let found = nearest_candidates(&curve, lo, hi, query)
                        .expect("an equal-weight linear span has a closed form");
                    let rounding = rounding::of(rounding::size_of([query, curve.at(expected)]));
                    let parameter_rounding = rounding / Point3::new(1., 1., 0.).length();
                    assert!((found[0] - expected).abs() <= parameter_rounding);
                    let nearest = ranged.nearest(query);
                    assert!((nearest.u - expected).abs() <= parameter_rounding);
                    assert!((nearest.point - curve.at(expected)).length() <= rounding);
                    let general = general_nearest(&ranged, query);
                    assert!((nearest.u - general.u).abs() <= parameter_rounding);
                    assert!((nearest.point - general.point).length() <= rounding);
                }
            }
        }
    }

    #[test]
    fn rational_linear_nearest_points_keep_their_nonuniform_parameter_rate() {
        let geometry = line(Some(vec![1., 2.]));
        let curve = super::super::placed(&geometry, Rigid::IDENTITY);
        let expected = 2.;
        let query = curve.at(expected) + Point3::Z;
        let found = super::super::nearest(&curve, (1., 3.), query);
        let rounding = rounding::of(rounding::range_size(1., 3.));
        assert!((found.u - expected).abs() <= rounding);
    }

    #[test]
    fn affine_nurbs_pcurve_nearest_candidates_keep_the_shifted_origin() {
        let knots =
            crate::nurbs::KnotVector::new(vec![0., 0., 4., 4.], 1, false).expect("one linear span");
        let curve = crate::geometry::Curve::Nurbs(
            crate::geometry::NurbsCurve::new(
                crate::nurbs::Spline::new(
                    knots,
                    vec![Vector2::new(2., -1.), Vector2::new(6., 3.)],
                    None,
                )
                .expect("two control points"),
            )
            .expect("knots start at zero"),
        );
        let pcurve = crate::geometry::Pcurve::at_origin(curve, Rigid::IDENTITY, 7.)
            .expect("a finite parameter origin");
        let found = super::super::nearest(&pcurve, (8., 10.), Vector2::new(5., 0.));
        let rounding = rounding::of(10.);
        assert!((found.u - 9.).abs() <= rounding);
    }
}

/// A line or a conic in the frame its curve is placed in.
#[derive(Clone, Copy, Debug)]
pub(super) enum AnalyticShape<V> {
    /// `o + d·u`.
    Straight { o: V, d: V },
    /// `o + a·cos(ωu) + b·sin(ωu)`.
    Conic { o: V, a: V, b: V, omega: f64 },
}

/// The curve as a line or a conic, where it is one; a helix is neither.
pub(super) fn shape<V: Coords>(curve: &impl Track<V>) -> Option<AnalyticShape<V>> {
    let (s, isometry) = curve.sinusoid()?;
    let turn = |v: V| isometry.transform_vector(v);
    let o = isometry.translation();
    if s.omega() == 0. {
        return Some(AnalyticShape::Straight { o, d: turn(s.d()) });
    }
    (s.d().length() == 0.).then(|| AnalyticShape::Conic {
        o,
        a: turn(s.a()),
        b: turn(s.b()),
        omega: s.omega(),
    })
}

/// The parameters in `[lo, hi]` of a line or conic where its distance to `p` may be least: the
/// line's projection, clamped, or the conic's turning points; with the range's ends the nearest is
/// among them. `None` for any other curve.
pub(super) fn nearest_candidates<V: Coords>(
    curve: &impl Track<V>,
    lo: f64,
    hi: f64,
    p: V,
) -> Option<Vec<f64>> {
    let origin = curve.origin();
    let (local_lo, local_hi) = (lo - origin, hi - origin);
    if let Some((crate::geometry::Curve::Nurbs(nurbs), placement)) = curve.curve() {
        let nurbs = nurbs.spline();
        let (from, to) = nurbs.domain();
        if nurbs.degree() == 1
            && !nurbs.knots().is_closed()
            && from <= local_lo
            && local_hi <= to
            && let [a, b] = nurbs.homogeneous()
            && a.weight == b.weight
        {
            let (a, b) = (a.point(), b.point());
            let direction = b - a;
            if a != b && direction.is_finite() {
                let scale = direction.abs().max_element();
                let direction = direction / scale;
                let local = placement.inverse_transform_point(p);
                let fraction = ((local - a) / scale).dot(direction) / direction.dot(direction);
                let u = origin + from + (to - from) * fraction;
                return Some(vec![u.clamp(lo, hi), hi]);
            }
        }
    }
    let mut candidates = match shape(curve)? {
        AnalyticShape::Straight { o, d } => {
            vec![
                ((p - o).dot(d) / d.dot(d)).clamp(local_lo, local_hi),
                local_hi,
            ]
        }
        AnalyticShape::Conic { o, a, b, omega } if round(a, b) => {
            // A circle is nearest a point at the point's own angle about its centre.
            let q = p - o;
            let (x, y) = (q.dot(a), q.dot(b));
            let mut found = vec![local_hi];
            if x != 0. || y != 0. {
                found.extend(at_angle(
                    real::atan2(y, x).rem_euclid(TAU),
                    omega,
                    local_lo,
                    local_hi,
                ));
            }
            found
        }
        AnalyticShape::Conic { o, a, b, omega } => {
            let q = p - o;
            let (aa, bb, ab) = (a.dot(a), b.dot(b), a.dot(b));
            // Half the slope of the squared distance by the angle:
            // ½(B - A) sin 2θ + C cos 2θ + (q·a) sin θ - (q·b) cos θ.
            let slope = Trig {
                c0: 0.,
                terms: [(-q.dot(b), q.dot(a)), (ab, (bb - aa) / 2.)],
            };
            let size = aa + bb + q.length() * (a.length() + b.length());
            let mut found = vec![local_hi];
            if let Some(angles) = slope.roots(size) {
                found.extend(
                    angles
                        .into_iter()
                        .flat_map(|t| at_angle(t, omega, local_lo, local_hi)),
                );
            }
            found
        }
    };
    if origin != 0. {
        candidates
            .iter_mut()
            .for_each(|u| *u = (*u + origin).clamp(lo, hi));
    }
    Some(candidates)
}

/// Whether the conic `a·cos φ + b·sin φ` is a circle: `a` and `b` square to each other and as long.
fn round<V: Coords>(a: V, b: V) -> bool {
    let (aa, bb) = (a.length_squared(), b.length_squared());
    let error = rounding::of(aa);
    (aa - bb).abs() <= error && a.dot(b).abs() <= error
}

/// The parameters in `[lo, hi]` of a sinusoid of frequency `omega` at angle `theta`.
pub(super) fn at_angle(theta: f64, omega: f64, lo: f64, hi: f64) -> Vec<f64> {
    let first = ((lo * omega - theta) / TAU).ceil() as i64;
    let last = ((hi * omega - theta) / TAU).floor() as i64;
    (first..=last)
        .map(|k| (theta + k as f64 * TAU) / omega)
        .collect()
}

/// A parameter on one of the two curves where they may meet: on the first or the second.
#[derive(Clone, Copy, Debug)]
enum Candidate {
    First(f64),
    Second(f64),
}

/// Where two lines or conics meet within `epsilon`, unsorted and with repeats; `None` where either
/// is another curve.
pub(super) fn intersections<V: Coords>(
    a: &impl Track<V>,
    ra: (f64, f64),
    b: &impl Track<V>,
    rb: (f64, f64),
    epsilon: f64,
) -> Option<Vec<Meet<V>>> {
    let (sa, sb) = (shape(a)?, shape(b)?);
    let (oa, ob) = (a.origin(), b.origin());
    let local_ra = (ra.0 - oa, ra.1 - oa);
    let local_rb = (rb.0 - ob, rb.1 - ob);
    // Ends meeting the other curve are found by the ends themselves, whatever the closed form.
    let mut candidates = vec![
        Candidate::First(ra.0),
        Candidate::First(ra.1),
        Candidate::Second(rb.0),
        Candidate::Second(rb.1),
    ];
    let mut coincident = false;
    match meets(sa, local_ra, sb, local_rb, epsilon) {
        Some(found) => candidates.extend(found.into_iter().map(|c| match c {
            Candidate::First(u) => Candidate::First(u + oa),
            Candidate::Second(v) => Candidate::Second(v + ob),
        })),
        None => coincident = true,
    }
    let mut out = Vec::new();
    if coincident {
        out.extend(overlaps(a, ra, b, rb, epsilon));
    }
    for c in candidates {
        let (u, v, point, distance) = match c {
            Candidate::First(u) => {
                let u = u.clamp(ra.0, ra.1);
                let point = a.at(u);
                let n = nearest(b, rb, point);
                (u, n.u, point, n.distance)
            }
            Candidate::Second(v) => {
                let v = v.clamp(rb.0, rb.1);
                let n = nearest(a, ra, b.at(v));
                (n.u, v, n.point, n.distance)
            }
        };
        if distance <= epsilon {
            out.push(Meet::Point {
                a: u,
                b: v,
                point,
                distance,
                touching: sine(a.along(u), b.along(v)) <= TOUCHING,
            });
        }
    }
    Some(out)
}

/// The candidates where two shapes may meet, from their closed forms; `None` where they are one
/// curve over some stretch, a line along a line or a conic on a conic.
fn meets<V: Coords>(
    sa: AnalyticShape<V>,
    ra: (f64, f64),
    sb: AnalyticShape<V>,
    rb: (f64, f64),
    epsilon: f64,
) -> Option<Vec<Candidate>> {
    let swapped = |found: Option<Vec<Candidate>>| {
        found.map(|list| {
            list.into_iter()
                .map(|c| match c {
                    Candidate::First(u) => Candidate::Second(u),
                    Candidate::Second(u) => Candidate::First(u),
                })
                .collect()
        })
    };
    match (sa, sb) {
        (AnalyticShape::Straight { o: oa, d: da }, AnalyticShape::Straight { o: ob, d: db }) => {
            lines(oa, da, ob, db, epsilon)
        }
        (AnalyticShape::Conic { .. }, AnalyticShape::Straight { .. }) => {
            conic_and(sa, sb, rb, epsilon)
        }
        (AnalyticShape::Straight { .. }, AnalyticShape::Conic { .. }) => {
            swapped(conic_and(sb, sa, ra, epsilon))
        }
        // Conics in two planes meet on the line where the planes meet, where each crosses the
        // other's plane; where one only touches the other's plane, the other may pass within
        // `epsilon` of it only away from where it touches, where the other crosses its plane.
        (AnalyticShape::Conic { .. }, AnalyticShape::Conic { .. }) => {
            let mut found = conic_and(sa, sb, rb, epsilon)?;
            found.extend(swapped(conic_and(sb, sa, ra, epsilon))?);
            Some(found)
        }
    }
}

/// Where two lines come nearest, as a parameter on the second; `None` where they are parallel and
/// within `epsilon`, as one line.
fn lines<V: Coords>(oa: V, da: V, ob: V, db: V, epsilon: f64) -> Option<Vec<Candidate>> {
    let w = oa - ob;
    let (aa, bb) = (da.dot(da), db.dot(db));
    // From cross products rather than dot products, which cancel where the lines are near
    // parallel: `t = ((da × w) · n) / |n|²` with `n = da × db`.
    let (n, along) = (wedge(da, db), wedge(da, w));
    let nn = dot_wedges(&n, &n);
    // Parallel, and one line where the first's origin is on the second.
    let off = w - db * (db.dot(w) / bb);
    if nn <= rounding::squared(rounding::of(aa.sqrt() * bb.sqrt())) && off.length() <= epsilon {
        return None;
    }
    if nn == 0. {
        return Some(Vec::new());
    }
    let t = dot_wedges(&along, &n) / nn;
    Some(vec![Candidate::Second(t)])
}

/// The cross product of two vectors: its three components in space, or one in the plane.
fn wedge<V: Coords>(p: V, q: V) -> [f64; 3] {
    match V::DIM == 3 {
        true => {
            let c = cross(p, q);
            [c[0], c[1], c[2]]
        }
        false => [p[0] * q[1] - p[1] * q[0], 0., 0.],
    }
}

/// The dot product of two [`wedge`]s.
fn dot_wedges(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The candidates where conic `sa` meets `sb`, a line or a conic, over `rb`; `None` where they are
/// one curve over a stretch.
fn conic_and<V: Coords>(
    sa: AnalyticShape<V>,
    sb: AnalyticShape<V>,
    rb: (f64, f64),
    epsilon: f64,
) -> Option<Vec<Candidate>> {
    let AnalyticShape::Conic {
        o: oa,
        a: aa,
        b: ba,
        ..
    } = sa
    else {
        return Some(Vec::new());
    };
    // The conic's plane: two unit directions in it and, in space, its normal.
    let Some(e1) = aa.try_normalize() else {
        return Some(Vec::new());
    };
    let (e2, normal) = match V::DIM == 3 {
        true => {
            let Some(n) = cross(aa, ba).try_normalize_over(rounding::of(aa.length() * ba.length()))
            else {
                return Some(Vec::new());
            };
            (cross(n, e1), Some(n))
        }
        false => (V::from_fn(|i| if i == 0 { -e1[1] } else { e1[0] }), None),
    };
    let flat_point = |x: V| [(x - oa).dot(e1), (x - oa).dot(e2)];
    let flat_vector = |v: V| [v.dot(e1), v.dot(e2)];
    let axes = [flat_vector(aa), flat_vector(ba)];
    match sb {
        AnalyticShape::Straight { o, d } => {
            if let Some(n) = normal {
                let (across, height) = (n.dot(d), n.dot(o - oa));
                if across.abs() > rounding::of(d.length()) {
                    return Some(vec![Candidate::Second(-height / across)]);
                }
                if height.abs() > epsilon {
                    return Some(Vec::new());
                }
            }
            // `o - oa` has the rounding of the larger of the two.
            let off = rounding::of(o.length().max(oa.length()));
            Some(
                line(axes, flat_point(o), flat_vector(d), off)
                    .into_iter()
                    .map(Candidate::Second)
                    .collect(),
            )
        }
        AnalyticShape::Conic { o, a, b, omega } => {
            if let Some(n) = normal {
                let (height, ca, cb) = (n.dot(o - oa), n.dot(a), n.dot(b));
                let size = (o - oa).length() + a.length() + b.length();
                let across = Trig {
                    c0: height,
                    terms: [(ca, cb)],
                };
                match across.roots(size) {
                    // In the first's plane: met in its two coordinates.
                    None if height.abs() <= epsilon => {}
                    None => return Some(Vec::new()),
                    Some(angles) => {
                        return Some(
                            angles
                                .into_iter()
                                .flat_map(|t| at_angle(t, omega, rb.0, rb.1))
                                .map(Candidate::Second)
                                .collect(),
                        );
                    }
                }
            }
            let off = rounding::of(o.length().max(oa.length()));
            let angles = conic(axes, flat_point(o), flat_vector(a), flat_vector(b), off)?;
            Some(
                angles
                    .into_iter()
                    .flat_map(|t| at_angle(t, omega, rb.0, rb.1))
                    .map(Candidate::Second)
                    .collect(),
            )
        }
    }
}

/// `M⁻¹ x`, with `M` the matrix of `a` and `b`, or `None` where they are parallel.
fn inverse([a, b]: [[f64; 2]; 2], x: [f64; 2]) -> Option<[f64; 2]> {
    let det = a[0] * b[1] - b[0] * a[1];
    let size = real::hypot(a[0], a[1]) * real::hypot(b[0], b[1]);
    if matches!(
        rounding::sign(det, rounding::of(size)),
        rounding::Sign::Zero | rounding::Sign::Unknown
    ) {
        return None;
    }
    Some([
        (b[1] * x[0] - b[0] * x[1]) / det,
        (a[0] * x[1] - a[1] * x[0]) / det,
    ])
}

/// The `u` of the line `o + d·u` where it meets the conic, or comes nearest to it where it
/// misses: the roots of `|α + β u|² = 1`, or the vertex of that quadratic. `o` may be `off` from
/// where it is exactly.
fn line(axes: [[f64; 2]; 2], o: [f64; 2], d: [f64; 2], off: f64) -> Vec<f64> {
    let (Some(alpha), Some(beta)) = (inverse(axes, o), inverse(axes, d)) else {
        return Vec::new();
    };
    let dot = |p: [f64; 2], q: [f64; 2]| p[0] * q[0] + p[1] * q[1];
    let (qa, qb, qc) = (
        dot(beta, beta),
        2. * dot(alpha, beta),
        dot(alpha, alpha) - 1.,
    );
    if qa == 0. {
        return Vec::new();
    }
    let vertex = -qb / (2. * qa);
    let disc = qb * qb - 4. * qa * qc;
    // How far `α` may be from exact: `off` in the conic's units, at most over its shortest
    // stretch, the determinant over the longest.
    let [a, b] = axes;
    let longest = real::hypot(real::hypot(a[0], a[1]), real::hypot(b[0], b[1]));
    let det = (a[0] * b[1] - b[0] * a[1]).abs();
    let moved = off * longest / det;
    let (size_a, size_b) = (dot(alpha, alpha).sqrt(), qa.sqrt());
    // A discriminant within its error of zero is a touch at the vertex: its root would place the
    // touch √ε off it. `qc` holds the rounding of `|α|²` and of 1; `α`'s error moves `qb` by up to
    // `2|β|` and `qc` by up to `2|α|` times it.
    let error = rounding::of(qb * qb + 4. * qa * (size_a * size_a + 1.))
        + moved * (4. * qb.abs() * size_b + 8. * qa * size_a);
    if disc <= error {
        return vec![vertex];
    }
    let root = disc.sqrt() / (2. * qa);
    vec![vertex - root, vertex + root]
}

/// The angles of `o + a·cos φ + b·sin φ` where it meets the conic defined by `axes`, or
/// comes nearest where it misses; `o` may be `off` from where it is exactly.
/// Returns `None` where the two are one conic.
fn conic(axes: [[f64; 2]; 2], o: [f64; 2], a: [f64; 2], b: [f64; 2], off: f64) -> Option<Vec<f64>> {
    let (Some(alpha), Some(beta), Some(gamma)) =
        (inverse(axes, o), inverse(axes, a), inverse(axes, b))
    else {
        return Some(Vec::new());
    };
    let dot = |p: [f64; 2], q: [f64; 2]| p[0] * q[0] + p[1] * q[1];
    let (aa, bb, cc) = (dot(alpha, alpha), dot(beta, beta), dot(gamma, gamma));
    // Where both are circles the second is a circle about `alpha` once the first is the unit
    // circle, and they meet where the two circles do, or come nearest where they miss.
    let flat_round = |p: [f64; 2], q: [f64; 2]| round(Vector2::from(p), Vector2::from(q));
    if flat_round(axes[0], axes[1]) && flat_round(beta, gamma) {
        // The first is a circle, so `off` over its radius is how far `α` may be from exact.
        return circles(
            alpha,
            beta,
            gamma,
            off / real::hypot(axes[0][0], axes[0][1]),
        );
    }
    let f = Trig {
        c0: aa + (bb + cc) / 2. - 1.,
        terms: [
            (2. * dot(alpha, beta), 2. * dot(alpha, gamma)),
            ((bb - cc) / 2., dot(beta, gamma)),
        ],
    };
    let size = (aa.sqrt() + bb.sqrt() + cc.sqrt()).powi(2) + 1.;
    f.roots(size)
}

/// The angles on the circle `α + β cos φ + γ sin φ`, with `β` and `γ` square and as long, where it
/// meets the unit circle, or comes nearest it where it misses; `None` where the two are one. `α`
/// may be `moved` from where it is exactly.
fn circles(alpha: [f64; 2], beta: [f64; 2], gamma: [f64; 2], moved: f64) -> Option<Vec<f64>> {
    let d = real::hypot(alpha[0], alpha[1]);
    let r = real::hypot(beta[0], beta[1]);
    if d <= rounding::of(1. + r) + moved {
        return match (r - 1.).abs() <= rounding::of(1.) {
            true => None,
            false => Some(Vec::new()),
        };
    }
    let (ux, uy) = (alpha[0] / d, alpha[1] / d);
    // Along the line between the centres, where the line through the two meetings crosses it.
    // Where that is the unit circle's edge within its rounding the circles touch there: the root
    // `h` of the rounding would place the touch √ε off it.
    let x = (d * d + 1. - r * r) / (2. * d);
    // `x` moves with `d` at `(d² - 1 + r²) / 2d²`.
    let touching = 1. - x.abs()
        <= rounding::of((d * d + 1. + r * r) / (2. * d))
            + moved * (d * d - 1. + r * r).abs() / (2. * d * d);
    let x = x.clamp(-1., 1.);
    let h = match touching {
        true => 0.,
        false => (1. - x * x).sqrt(),
    };
    let det = beta[0] * gamma[1] - gamma[0] * beta[1];
    let angle = |p: [f64; 2]| {
        let (px, py) = (p[0] - alpha[0], p[1] - alpha[1]);
        let cos = (gamma[1] * px - gamma[0] * py) / det;
        let sin = (beta[0] * py - beta[1] * px) / det;
        real::atan2(sin, cos).rem_euclid(TAU)
    };
    let mut found = vec![angle([ux * x - uy * h, uy * x + ux * h])];
    if h > 0. {
        found.push(angle([ux * x + uy * h, uy * x - ux * h]));
    }
    Some(found)
}

/// Where `a` and `b`, one curve over some stretch, overlap within `epsilon`: of the stretches of
/// `a` between its ends and the nearest points on it of `b`'s ends, those whose middle is on `b`.
pub(super) fn overlaps<V: Coords>(
    a: &impl Track<V>,
    ra: (f64, f64),
    b: &impl Track<V>,
    rb: (f64, f64),
    epsilon: f64,
) -> Vec<Meet<V>> {
    let mut cuts = [ra.0, ra.1]
        .into_iter()
        .chain([rb.0, rb.1].into_iter().filter_map(|v| {
            let n = nearest(a, ra, b.at(v));
            (n.distance <= epsilon).then_some(n.u)
        }))
        .collect::<Vec<_>>();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let on_b = |u: f64| nearest(b, rb, a.at(u)).u;
    cuts.into_iter()
        .tuple_windows()
        .filter_map(|(lo, hi)| {
            // A stretch is a point where its middle as well as its ends are within `epsilon`;
            // the ends of a whole closed curve are one point.
            let mid = (lo + hi) / 2.;
            let short = [lo, mid]
                .into_iter()
                .all(|u| a.at(u).distance(a.at(hi)) <= epsilon);
            let middle = nearest(b, rb, a.at(mid));
            if short || middle.distance > epsilon {
                return None;
            }
            let (mut b0, mut b1) = (on_b(lo), on_b(hi));
            let rising = on_b(lo + (hi - lo) / 4.) < middle.u;
            let at_end = |u: f64, end: f64| b.at(u).distance(b.at(end)) <= epsilon;
            if b.at(b0).distance(b.at(b1)) <= epsilon {
                // A short overhang can project both ends to the same
                // endpoint of an open track. It does not cover that track.
                if b.at(rb.0).distance(b.at(rb.1)) > epsilon {
                    return None;
                }
                // Where the stretch of `a` closes, so does that of `b`: all of its range, the way
                // `a` runs along it.
                (b0, b1) = match rising {
                    true => rb,
                    false => (rb.1, rb.0),
                };
            } else {
                // An end at the point where a closed `b` starts and ends is the one on the side
                // the stretch runs from or to.
                let (first, last) = match rising {
                    true => (rb.0, rb.1),
                    false => (rb.1, rb.0),
                };
                if (b0 - middle.u) * (last - first) > 0. && at_end(b0, first) {
                    b0 = first;
                }
                if (b1 - middle.u) * (last - first) < 0. && at_end(b1, last) {
                    b1 = last;
                }
            }
            Some(Meet::Overlap {
                a: (lo, hi),
                b: (b0, b1),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use golf_spaces::Vector3;

    #[test]
    fn an_overhang_does_not_cover_the_other_open_track() {
        use golf_spaces::Rigid;

        use crate::geometry::Circle;
        use crate::geometry::Curve;
        use crate::geometry::Line;
        use crate::geometry::meet::Meet;
        use crate::geometry::meet::intersections;
        use crate::geometry::meet::placed;
        let (line, pose) = Line::between(&Vector3::ZERO, &(Vector3::X * 3.)).expect("line");
        let (circle, frame) =
            Circle::through(&Vector3::X, &Vector3::Y, &-Vector3::X).expect("circle");
        for (curve, location) in [
            (Curve::<Vector3>::Line(line), pose),
            (Curve::Circle(circle), frame),
        ] {
            let track = placed(&curve, Rigid::new(location).expect("placement"));
            for (a, b) in [((0., 2.), (3e-6, 2.000003)), ((3e-6, 2.000003), (0., 2.))] {
                let hits = intersections(&track, a, &track, b, 2e-6);
                let spans: Vec<_> = hits
                    .iter()
                    .filter_map(|m| match m {
                        Meet::Overlap { a, b } => Some([*a, *b]),
                        _ => None,
                    })
                    .collect();
                assert_eq!(spans.len(), 1, "{hits:?}");
                for (lo, hi) in spans[0] {
                    assert!(
                        (lo - 3e-6).abs() < 1e-9 && (hi - 2.).abs() < 1e-9,
                        "{hits:?}"
                    );
                }
            }
            if matches!(curve, Curve::Circle(_)) {
                let full = (0., core::f64::consts::TAU);
                assert!(
                    intersections(&track, full, &track, full, 2e-6)
                        .iter()
                        .any(|m| matches!(*m,Meet::Overlap{a,b} if a==full && b==full))
                );
            }
        }
    }

    #[test]
    fn a_line_crosses_a_conic_only_with_a_resolved_plane() {
        for (sine, count) in [(0.5e-12, 0), (2e-12, 1)] {
            let conic = crate::geometry::Curve::Sinusoid(
                crate::geometry::Sinusoid::new(
                    Vector3::ZERO,
                    Vector3::X,
                    Vector3::new(1., sine, 0.),
                    1.,
                    2.,
                )
                .expect("finite axes"),
            );
            let point = conic.point(crate::geometry::Umm(core::f64::consts::FRAC_PI_2));
            let (line, placement) =
                crate::geometry::Line::between(&(point - Vector3::Z), &(point + Vector3::Z))
                    .expect("vertical line");
            let line = crate::geometry::Curve::Line(line);
            let hits = crate::geometry::meet::intersections(
                &crate::geometry::meet::placed(&conic, golf_spaces::Rigid::IDENTITY),
                (1.2, 1.8),
                &crate::geometry::meet::placed(
                    &line,
                    golf_spaces::Rigid::new(placement).expect("valid test placement"),
                ),
                (0., 2.),
                1e-14,
            );
            assert_eq!(hits.len(), count);
        }
    }
}
