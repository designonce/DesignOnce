/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The surface checks part of the contract in src/geometry/CONTRACT.md: closure across a parameter,
//! iso circles and limit normals.

use std::f64::consts::FRAC_1_SQRT_2;

use golf_core::geometry::GeometryError;
use golf_core::geometry::NurbsSurface;
use golf_core::geometry::Plane;
use golf_core::geometry::SeamContinuity;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::limit_normal;
use golf_core::nurbs::KnotVector;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// Rounding of unit vectors and lengths of about 1 computed from NURBS evaluations.
const ROUNDING: f64 = 1e-12;

/// A cylinder of `radius` about z from height 0 to 3, as four rational quadratic quarter circles in
/// `u` over `[0, 1]` and a line in `v`, with its last row of control points moved by `gap` along x.
fn cylinder(radius: f64, gap: f64) -> golf_core::nurbs::NurbsSurface {
    let w = FRAC_1_SQRT_2;
    let ring = [
        (1., 0., 1.),
        (1., 1., w),
        (0., 1., 1.),
        (-1., 1., w),
        (-1., 0., 1.),
        (-1., -1., w),
        (0., -1., 1.),
        (1., -1., w),
        (1., 0., 1.),
    ];
    let last = ring.len() - 1;
    let points = ring
        .iter()
        .enumerate()
        .flat_map(|(i, &(x, y, _))| {
            let shift = if i == last { gap } else { 0. };
            [0., 3.].map(|z| Point3::new(radius * x + shift, radius * y, z))
        })
        .collect();
    let weights = ring.iter().flat_map(|&(_, _, w)| [w, w]).collect();
    golf_core::nurbs::NurbsSurface::new(
        KnotVector::new(
            vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.],
            2,
            false,
        )
        .expect("the knots are valid"),
        KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("the knots are valid"),
        points,
        Some(weights),
    )
    .expect("the surface is valid")
}

fn whole() -> [UVmm; 2] {
    [UVmm::new(0., 0.), UVmm::new(1., 1.)]
}

#[test]
fn a_nurbs_cylinder_meets_itself_around_and_is_c1_and_g2_there() {
    let surface = Surface::Nurbs(Box::new(NurbsSurface::new(cylinder(2., 0.))));
    // The quarter circles are mirror images at their ends, so the speed rises at the start of `u`
    // as it falls at the end: the derivatives agree there, the second derivatives do not.
    assert_eq!(
        surface.closure(whole(), 0, 1e-9, 1e-9),
        Ok(Some(SeamContinuity {
            geometric: 2,
            parametric: 1,
        }))
    );
    assert_eq!(surface.closure(whole(), 1, 1e-3, 1e-9), Ok(None));
    let half = [UVmm::new(0., 0.), UVmm::new(0.5, 1.)];
    assert_eq!(surface.closure(half, 0, 1e-3, 1e-9), Ok(None));
}

#[test]
fn a_gap_between_the_boundary_curves_closes_only_within_a_larger_tolerance() {
    let surface = Surface::Nurbs(Box::new(NurbsSurface::new(cylinder(2., 0.01))));
    assert_eq!(surface.closure(whole(), 0, 1e-3, 1e-9), Ok(None));
    // The moved control point turns the last tangent by about 0.005 radians.
    assert_eq!(
        surface.closure(whole(), 0, 0.02, 1e-9),
        Ok(Some(SeamContinuity {
            geometric: 0,
            parametric: 0,
        }))
    );
}

#[test]
fn a_plane_meets_itself_only_across_no_more_than_the_tolerance() {
    let plane = Surface::Plane(Plane);
    let thin = [UVmm::new(0., 0.), UVmm::new(1e-4, 5.)];
    assert_eq!(plane.closure(whole(), 0, 1e-3, 1e-9), Ok(None));
    assert_eq!(
        plane.closure(thin, 0, 1e-3, 1e-9),
        Ok(Some(SeamContinuity {
            geometric: 2,
            parametric: 2,
        }))
    );
}

#[test]
fn a_rectangle_outside_a_nurbs_domain_is_refused() {
    let surface = Surface::Nurbs(Box::new(NurbsSurface::new(cylinder(2., 0.))));
    let outside = [UVmm::new(0., 0.), UVmm::new(2., 1.)];
    assert_eq!(
        surface.closure(outside, 0, 1e-3, 1e-9),
        Err(GeometryError::SurfaceDomain)
    );
}

#[test]
fn a_nurbs_cylinders_circles_are_about_its_axis() {
    let surface = NurbsSurface::new(cylinder(2., 0.));
    let axis = surface
        .iso_circle_axis(1, 1e-6)
        .expect("the iso curves at fixed v are circles");
    assert!(axis.direction().cross(Vector3::Z).length() <= ROUNDING);
    assert!(axis.distance_to(Point3::ZERO) <= ROUNDING);
    // The iso curves at fixed u are lines.
    assert_eq!(surface.iso_circle_axis(0, 1e-6), None);
    // With one control point moved, the iso curves at fixed v are no longer circles.
    let moved = NurbsSurface::new(cylinder(2., 0.01));
    assert_eq!(moved.iso_circle_axis(1, 1e-6), None);
}

#[test]
fn a_collapsed_edge_has_the_normal_of_the_flat_patch_it_bounds() {
    // A flat triangle in the plane z = x, its side at u = 0 collapsed to a point.
    let apex = Point3::new(0., 0., 0.);
    let points = vec![
        apex,
        apex,
        Point3::new(1., -1., 1.),
        Point3::new(1., 1., 1.),
    ];
    let nurbs = golf_core::nurbs::NurbsSurface::new(
        KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("the knots are valid"),
        KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("the knots are valid"),
        points,
        None,
    )
    .expect("the surface is valid");
    let expected = Vector3::new(-1., 0., 1.).normalize();
    let surface = Surface::Nurbs(Box::new(NurbsSurface::new(nurbs.clone())));
    for v in [0., 0.3, 1.] {
        let found = surface
            .limit_normal(UVmm::new(0., v), Vector2::new(1., 0.))
            .expect("the collapsed edge has a limit normal");
        assert!((found - expected).length() <= ROUNDING, "{v}: {found:?}");
        let d = nurbs.derivatives::<3>(Point2::new(0., v));
        assert_eq!(limit_normal(&d, Vector2::new(1., 0.)), Some(found));
    }
}
