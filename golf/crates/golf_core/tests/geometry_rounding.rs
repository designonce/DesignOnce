/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The sizes `golf_spaces::rounding` takes for placed lines, circles and planes cover their
//! evaluation error, checked against points that are exact in binary.

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

/// A placement far from the origin whose sum with a small dyadic coordinate is exact in binary.
fn far() -> Isometry3 {
    Isometry3::from_translation(Vector3::new(
        1_073_741_824.,
        -1_073_741_824.,
        1_073_741_824.,
    ))
}

/// Whether `point` is within the rounding of its own size and of `placement`'s translation from
/// `exact`.
fn within(point: Point3, exact: Point3, placement: Isometry3) -> bool {
    let size = rounding::size_of([point, placement.translation]);
    (point - exact).abs().max_element() <= rounding::of(size)
}

#[test]
fn a_placed_line_is_within_the_rounding_of_its_placement() {
    let placement = far();
    let line = Placed::new(
        Curve::<Vector3>::Line(Line::new(4.).expect("the length is positive")),
        golf_spaces::Rigid::new(placement).expect("valid test placement"),
    );
    [0., 0.5, 1.25, 4.].iter().for_each(|&u| {
        let exact = placement.translation + Vector3::new(u, 0., 0.);
        assert!(within(line.as_ref().point(Umm(u)), exact, placement), "{u}");
    });
}

#[test]
fn a_placed_circle_is_within_the_rounding_of_its_placement() {
    let placement = far();
    let circle = Placed::new(
        Curve::<Vector3>::Circle(
            Circle::new(2., 4. * core::f64::consts::PI).expect("a whole circle"),
        ),
        golf_spaces::Rigid::new(placement).expect("valid test placement"),
    );
    let quarter = core::f64::consts::PI;
    [
        (0., Vector3::new(2., 0., 0.)),
        (quarter, Vector3::new(0., 2., 0.)),
        (2. * quarter, Vector3::new(-2., 0., 0.)),
        (3. * quarter, Vector3::new(0., -2., 0.)),
    ]
    .iter()
    .for_each(|&(u, at)| {
        let exact = placement.translation + at;
        assert!(
            within(circle.as_ref().point(Umm(u)), exact, placement),
            "{u}"
        );
    });
}

#[test]
fn a_placed_plane_is_within_the_rounding_of_its_placement() {
    let placement = far();
    let plane = Placed::new(
        Surface::Plane(golf_core::geometry::Plane),
        golf_spaces::Rigid::new(placement).expect("valid test placement"),
    );
    [(0., 0.), (0.5, -2.25), (-3., 1.75)]
        .iter()
        .for_each(|&(u, v)| {
            let exact = placement.translation + Vector3::new(u, v, 0.);
            assert!(
                within(plane.point(UVmm::new(u, v)), exact, placement),
                "{u} {v}"
            );
        });
}
