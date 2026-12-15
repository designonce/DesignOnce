/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sufficient tests on placed records. A failed test leaves the pair to the
//! geometric search, including partial curves and freeform geometry.

use golf_core::geometry::SpaceCurveRef;
use golf_core::geometry::Surface;
use golf_core::geometry::meet::Track;
use golf_core::part::Face;
use golf_spaces::Vector3;
use golf_spaces::real;

/// Whether two faces on a common support point the same way. The axes must
/// agree exactly up to sign. A small tilt can matter far from the frame origin.
/// For cones keep the same signed slope and reference circle to avoid switching
/// nappes. The caller still has to compare the trimmed regions.
pub(super) fn support(a: &Face, b: &Face, budget: f64) -> Option<bool> {
    let x = a.surface_local();
    let y = b.surface_local();
    let delta = x.isometry.translation() - y.isometry.translation();
    let u = x.isometry.rotation() * Vector3::Z;
    let v = y.isometry.rotation() * Vector3::Z;
    let parallel = u == v || u == -v;
    let same = a.same_sense() == b.same_sense();
    match (x.as_geometry(), y.as_geometry()) {
        (Surface::Plane(_), Surface::Plane(_)) if parallel => {
            (delta.dot(u).abs() <= budget).then_some(same == (u == v))
        }
        (Surface::Cylinder(p), Surface::Cylinder(q)) if parallel => {
            (delta.cross(u).length() + (p.radius() - q.radius()).abs() <= budget).then_some(same)
        }
        (Surface::Sphere(p), Surface::Sphere(q)) => {
            (delta.length() + (p.radius() - q.radius()).abs() <= budget).then_some(same)
        }
        (Surface::Torus(p), Surface::Torus(q)) if parallel => (delta.length()
            + (p.major_radius() - q.major_radius()).abs()
            + (p.minor_radius() - q.minor_radius()).abs()
            <= budget)
            .then_some(same),
        (Surface::Cone(p), Surface::Cone(q)) if u == v => {
            (delta == Vector3::ZERO && p.half_angle() == q.half_angle() && p.radius() == q.radius())
                .then_some(same)
        }
        // Compare the entire spline, including both knot vectors and weights.
        (Surface::Nurbs(p), Surface::Nurbs(q)) if x.isometry == y.isometry => {
            (p.spline() == q.spline()).then_some(same)
        }
        _ => None,
    }
}

/// Compare the whole parameter intervals, in either direction. For lines the
/// endpoint errors bound the error everywhere by linear interpolation. For
/// arcs put the cosine and sine axes at the start of travel. The sum of the
/// centre and axis errors bounds the point error at equal angles. Add the
/// maximum speed per radian times the difference in swept angle. This also
/// distinguishes complementary arcs with the same endpoints.
pub(super) fn whole(
    a: &SpaceCurveRef<'_>,
    ra: (f64, f64),
    b: &SpaceCurveRef<'_>,
    rb: (f64, f64),
    budget: f64,
) -> Option<bool> {
    if ra == rb
        && let (SpaceCurveRef::Free(x), SpaceCurveRef::Free(y)) = (a, b)
        && x.isometry == y.isometry
        && x.as_geometry() == y.as_geometry()
    {
        return Some(true);
    }
    let (x, p) = a.sinusoid()?;
    let (y, q) = b.sinusoid()?;
    let ra = (ra.0 - a.origin(), ra.1 - a.origin());
    let rb = (rb.0 - b.origin(), rb.1 - b.origin());
    if x.omega() == 0. && y.omega() == 0. {
        let d = p.rotation() * x.d();
        let e = q.rotation() * y.d();
        // If the tolerance covers both ends, endpoint proximity alone
        // cannot distinguish a shared line from two edges at a corner.
        if (ra.1 - ra.0) * d.length() <= 2. * budget || (rb.1 - rb.0) * e.length() <= 2. * budget {
            return None;
        }
        let same = d.dot(e) > 0.;
        let (first, last) = if same { rb } else { (rb.1, rb.0) };
        let delta = p.translation() - q.translation();
        return ((delta + d * ra.0 - e * first).length() <= budget
            && (delta + d * ra.1 - e * last).length() <= budget)
            .then_some(same);
    }
    if x.d() != Vector3::ZERO || y.d() != Vector3::ZERO {
        return None;
    }
    let centre = p.translation().distance(q.translation());
    if centre > budget {
        return None;
    }
    let axes = |a: Vector3, b: Vector3, t: f64| {
        let (s, c) = real::sin_cos(t);
        (a * c + b * s, b * c - a * s)
    };
    let (u, v) = axes(p.rotation() * x.a(), p.rotation() * x.b(), ra.0 * x.omega());
    let (h, k) = (q.rotation() * y.a(), q.rotation() * y.b());
    let orientation = u.cross(v).dot(h.cross(k));
    if orientation == 0. {
        return None;
    }
    let same = orientation > 0.;
    let (r, s) = axes(h, k, if same { rb.0 } else { rb.1 } * y.omega());
    let turn = ((ra.1 - ra.0) * x.omega() - (rb.1 - rb.0) * y.omega()).abs();
    let error = centre
        + u.distance(r)
        + v.distance(if same { s } else { -s })
        + turn * (h.length() + k.length());
    (error <= budget).then_some(same)
}

#[cfg(test)]
mod tests {
    use core::f64::consts::PI;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Ellipse;
    use golf_core::geometry::PlacedRef;
    use golf_core::geometry::SpaceCurveRef;
    use golf_spaces::Rigid;

    use super::whole;

    #[test]
    fn equal_ends_do_not_make_complementary_ellipses_one_arc() {
        // The signed span is the angle times the mean radius, in millimetres.
        let arc = |start, turn| Ellipse::new(4., 2., start, 3. * turn).expect("valid ellipse");
        let top = arc(0., PI);
        let range = (0., top.span());
        let top = Curve::Ellipse(top);
        let top = SpaceCurveRef::Free(PlacedRef::from_storage(&top, Rigid::IDENTITY));
        let compare = |ellipse: Ellipse| {
            let other = Curve::Ellipse(ellipse);
            let other = SpaceCurveRef::Free(PlacedRef::from_storage(&other, Rigid::IDENTITY));
            whole(&top, range, &other, range, 1e-6)
        };
        assert_eq!(compare(arc(0., PI)), Some(true));
        assert_eq!(compare(arc(PI, -PI)), Some(false));
        assert_eq!(compare(arc(0., -PI)), None);
        assert_eq!(whole(&top, range, &top, (0., range.1 / 2.), 1e-6), None);
    }
}

#[test]
fn a_raised_line_uses_its_parameter_origin_and_both_endpoints() {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::PlacedRef;
    use golf_core::geometry::Plane;
    use golf_spaces::Isometry3;
    use golf_spaces::Point3;
    use golf_spaces::Rigid;
    let plane = Surface::Plane(Plane);
    let line = Line::new(3.).expect("segment");
    let pcurve = Pcurve::at_origin(Curve::Line(line), Rigid::IDENTITY, 7.).expect("offset");
    let raised = SpaceCurveRef::OnSurface {
        surface: PlacedRef::from_storage(&plane, Rigid::IDENTITY),
        pcurve: &pcurve,
        depth: 1,
        free: None,
    };
    let check = |start, end| {
        let (segment, frame) = Line::between(&start, &end).expect("segment");
        let curve = Curve::Line(segment);
        let other = SpaceCurveRef::Free(PlacedRef::from_storage(
            &curve,
            Rigid::<Isometry3>::new(frame).expect("frame"),
        ));
        whole(&raised, (7., 10.), &other, (0., segment.length()), 1e-6)
    };
    let end = Point3::X * 3.;
    assert_eq!(check(Point3::ZERO, end), Some(true));
    assert_eq!(check(end, Point3::ZERO), Some(false));
    assert_eq!(check(Point3::ZERO, end + Point3::Y * 2e-6), None);
}

#[test]
fn short_segments_at_a_corner_need_more_than_endpoint_proximity() {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::PlacedRef;
    use golf_spaces::Isometry3;
    use golf_spaces::Rigid;
    use golf_spaces::Rotation3;
    let budget = 1e-3;
    let length = budget / 2.;
    let segment = Curve::Line(Line::new(length).expect("short line"));
    let line = |by| {
        SpaceCurveRef::Free(PlacedRef::from_storage(
            &segment,
            Rigid::new(by).expect("frame"),
        ))
    };
    let a = line(Isometry3::IDENTITY);
    let b = line(Isometry3::from_rotation(Rotation3::from_rotation_z(
        core::f64::consts::FRAC_PI_2,
    )));
    let range = (0., length);
    assert_eq!(whole(&a, range, &b, range, budget), None);
}
