/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The regions part of the contract in CONTRACT.md: combining regions.

use core::f64::consts::PI;

use golf_sketch::Combine;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::combine;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Point2;

const TOLERANCE: f64 = 1e-9;
/// How near an area of lines and arcs must be to its closed form, relative to it.
const AREA_ROUNDING: f64 = 1e-12;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn regions_of(build: impl FnOnce(&mut Sketch)) -> Vec<Region> {
    let mut s = Sketch::new(SketchSurface::XY);
    build(&mut s);
    regions(&wires(&s, TOLERANCE).expect("the curves are valid"))
}

fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Region> {
    regions_of(|s| {
        s.polygon(&[p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]);
    })
}

fn circle(x: f64, y: f64, r: f64) -> Vec<Region> {
    regions_of(|s| {
        s.circle(p(x, y), r);
    })
}

fn combined(a: &[Region], b: &[Region], op: Combine) -> Vec<Region> {
    combine(a, b, op, TOLERANCE).expect("the regions combine")
}

/// The regions' areas and how many holes each has, in order.
fn shape(regions: &[Region]) -> Vec<(f64, usize)> {
    regions.iter().map(|r| (r.area(), r.holes.len())).collect()
}

fn shape_is(regions: &[Region], expected: &[(f64, usize)]) {
    let found = shape(regions);
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for ((area, holes), (want, want_holes)) in found.iter().zip(expected) {
        assert_eq!(holes, want_holes, "{found:?}");
        assert!(
            (area - want).abs() <= AREA_ROUNDING * want,
            "{found:?} against {expected:?}"
        );
    }
}

#[test]
fn overlapping_rectangles_fuse_cut_and_intersect() {
    let a = rectangle(0., 0., 4., 2.);
    let b = rectangle(2., 1., 6., 3.);
    shape_is(&combined(&a, &b, Combine::Fuse), &[(14., 0)]);
    shape_is(&combined(&a, &b, Combine::Cut), &[(6., 0)]);
    shape_is(&combined(&a, &b, Combine::Intersect), &[(2., 0)]);
}

#[test]
fn rectangles_touching_along_a_side_fuse_into_one_and_share_no_area() {
    let a = rectangle(0., 0., 2., 2.);
    let b = rectangle(2., 0., 4., 2.);
    let fused = combined(&a, &b, Combine::Fuse);
    shape_is(&fused, &[(8., 0)]);
    assert_eq!(fused[0].outer.curves.len(), 6);
    shape_is(&combined(&a, &b, Combine::Cut), &[(4., 0)]);
    assert!(combined(&a, &b, Combine::Intersect).is_empty());
}

#[test]
fn rectangles_touching_at_a_corner_stay_two_regions() {
    let a = rectangle(0., 0., 2., 2.);
    let b = rectangle(2., 2., 4., 4.);
    shape_is(&combined(&a, &b, Combine::Fuse), &[(4., 0), (4., 0)]);
    assert!(combined(&a, &b, Combine::Intersect).is_empty());
}

#[test]
fn a_circle_cuts_a_rectangle_along_an_arc() {
    // A circle of radius 2 centred on the rectangle's right side: half of it is inside.
    let a = rectangle(0., 0., 4., 4.);
    let b = circle(4., 2., 2.);
    shape_is(&combined(&a, &b, Combine::Cut), &[(16. - 2. * PI, 0)]);
    shape_is(&combined(&a, &b, Combine::Fuse), &[(16. + 2. * PI, 0)]);
    shape_is(&combined(&a, &b, Combine::Intersect), &[(2. * PI, 0)]);
}

#[test]
fn a_rectangle_tangent_to_a_circle_fuses_into_a_slot() {
    // The rectangle's long sides touch the circle at its top and bottom, where its corners are.
    let a = rectangle(0., -2., 6., 2.);
    let b = circle(0., 0., 2.);
    shape_is(&combined(&a, &b, Combine::Fuse), &[(24. + 2. * PI, 0)]);
}

#[test]
fn a_rectangle_cut_from_inside_another_leaves_a_hole_and_apart_they_share_nothing() {
    let a = rectangle(0., 0., 6., 6.);
    let b = rectangle(2., 2., 4., 4.);
    shape_is(&combined(&a, &b, Combine::Cut), &[(32., 1)]);
    shape_is(&combined(&a, &b, Combine::Intersect), &[(4., 0)]);
    let apart = rectangle(10., 10., 12., 12.);
    assert!(combined(&a, &apart, Combine::Intersect).is_empty());
    shape_is(&combined(&a, &apart, Combine::Fuse), &[(36., 0), (4., 0)]);
}

#[test]
fn a_grid_of_ribs_cut_by_a_circle_keeps_each_ribs_ends_inside_it() {
    // Eleven ribs each way, 0.5 wide, every 2 across a disc of radius 10: their union inside it.
    let ribs = (-5..=5)
        .flat_map(|i| {
            let c = 2. * f64::from(i);
            [
                rectangle(c - 0.25, -12., c + 0.25, 12.),
                rectangle(-12., c - 0.25, 12., c + 0.25),
            ]
        })
        .collect::<Vec<_>>();
    let grid = ribs.iter().skip(1).fold(ribs[0].clone(), |all, rib| {
        combined(&all, rib, Combine::Fuse)
    });
    assert_eq!(grid.len(), 1);
    // 22 ribs of 0.5 × 24, less the 121 crossings counted twice, each 0.5 × 0.5; the grid's 100
    // holes are its cells.
    let area = 22. * 0.5 * 24. - 121. * 0.25;
    shape_is(&grid, &[(area, 100)]);
    // Inside a disc of radius 10, the grid is one region whose holes are the cells wholly inside
    // the disc; cells the circle crosses open to the outside.
    let inside = combined(&grid, &circle(0., 0., 10.), Combine::Intersect);
    let edges = (-5..5)
        .map(|i| 2. * f64::from(i) + 0.25)
        .collect::<Vec<_>>();
    let whole = edges
        .iter()
        .flat_map(|&x| edges.iter().map(move |&y| (x, y)))
        .filter(|&(x, y)| {
            [x, x + 1.5].iter().all(|&u| {
                [y, y + 1.5]
                    .iter()
                    .all(|&v| golf_spaces::real::hypot(u, v) < 10.)
            })
        })
        .count();
    assert_eq!(
        inside.iter().map(|r| r.holes.len()).collect::<Vec<_>>(),
        [whole]
    );
}

#[test]
fn a_side_both_share_running_the_same_way_is_kept_once() {
    // B sits on A's bottom side, inside A.
    let a = rectangle(0., 0., 4., 4.);
    let b = rectangle(1., 0., 3., 2.);
    let fused = combined(&a, &b, Combine::Fuse);
    shape_is(&fused, &[(16., 0)]);
    assert_eq!(fused[0].outer.curves.len(), 6);
    shape_is(&combined(&a, &b, Combine::Cut), &[(12., 0)]);
    shape_is(&combined(&a, &b, Combine::Intersect), &[(4., 0)]);
}

#[test]
fn a_region_over_a_rings_hole_fills_it_or_widens_it() {
    let ring = combine(
        &rectangle(0., 0., 6., 6.),
        &rectangle(2., 2., 4., 4.),
        Combine::Cut,
        TOLERANCE,
    )
    .expect("a ring");
    let over = rectangle(1., 1., 5., 5.);
    shape_is(&combined(&ring, &over, Combine::Fuse), &[(36., 0)]);
    shape_is(&combined(&ring, &over, Combine::Cut), &[(20., 1)]);
    shape_is(&combined(&ring, &over, Combine::Intersect), &[(12., 1)]);
}

#[test]
fn an_empty_operand_leaves_the_other_or_nothing() {
    let a = rectangle(0., 0., 2., 2.);
    shape_is(&combined(&a, &[], Combine::Fuse), &[(4., 0)]);
    shape_is(&combined(&a, &[], Combine::Cut), &[(4., 0)]);
    assert!(combined(&a, &[], Combine::Intersect).is_empty());
    shape_is(&combined(&[], &a, Combine::Fuse), &[(4., 0)]);
    assert!(combined(&[], &a, Combine::Cut).is_empty());
}

#[test]
fn circles_touching_from_outside_stay_two_regions() {
    let a = circle(0., 0., 1.);
    let b = circle(3., 0., 2.);
    shape_is(&combined(&a, &b, Combine::Fuse), &[(PI, 0), (4. * PI, 0)]);
    assert!(combined(&a, &b, Combine::Intersect).is_empty());
}

#[test]
fn an_overlap_within_the_tolerance_is_a_touch_and_a_strip_twice_as_wide_a_sliver() {
    let a = rectangle(0., 0., 4., 2.);
    let b = rectangle(4. - TOLERANCE / 2., 0., 8., 2.);
    assert!(combined(&a, &b, Combine::Intersect).is_empty());
    // A strip 1.5 tolerances wide: no point of it is further than the tolerance from its sides.
    let b = rectangle(0., 0., 4. - 1.5 * TOLERANCE, 2.);
    assert_eq!(
        combine(&a, &b, Combine::Cut, TOLERANCE).map(|r| shape(&r)),
        Err(golf_sketch::SketchError::Sliver)
    );
}

/// A disk of radius 9 about `c`, and the band its leading half covers when it turns half a turn
/// about (-5, 0): the band's outer and inner arcs touch the disk's circle where they leave its
/// ends, along its tangent.
fn disk_and_band(c: Point2) -> (Vec<Region>, Vec<Region>) {
    let o = p(-5., 0.);
    let u = (c - o).normalize();
    let reach = 9. + (c - o).length();
    let near = 9. - (c - o).length();
    let (far, nearest) = (o + u * reach, o - u * near);
    let disk = circle(c.x, c.y, 9.);
    let band = regions_of(|s| {
        s.arc(o, far, PI).expect("an arc");
        s.arc(o - (c - o), o - u * reach, PI).expect("an arc");
        s.arc(o, nearest, PI).expect("an arc");
        s.arc(c, far, PI).expect("an arc");
    });
    (disk, band)
}

#[test]
fn a_band_leaving_a_disk_along_its_tangent_fuses_with_it_in_either_order() {
    // Centres where the touches, found as double roots, were placed more than the tolerance off.
    for c in [p(2.48, 2.), p(1.37, 2.29), p(1.74, 3.16)] {
        let (disk, band) = disk_and_band(c);
        let fused = shape(&combined(&disk, &band, Combine::Fuse));
        shape_is(&combined(&band, &disk, Combine::Fuse), &fused);
        assert_eq!(fused.len(), 1);
    }
}
