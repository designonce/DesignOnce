/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! Tests across the `mesh` module: random edits, the Delaunay rule, and refining analytic
//! surfaces.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::TAU;

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::mesh::Axis;
use crate::mesh::Boundary;
use crate::mesh::CurveMap;
use crate::mesh::Domain;
use crate::mesh::EdgeId;
use crate::mesh::Sag;
use crate::mesh::SurfaceMap;
use crate::mesh::Tolerance;
use crate::mesh::TriMesh;
use crate::mesh::curve_plan;
use crate::mesh::distance_to_segment;
use crate::mesh::refine::DelaunayFlip;
use crate::mesh::refine::FlipRule;
use crate::mesh::refine::RefineRule;
use crate::mesh::refine::Refiner;
use crate::mesh::refine::Step;
use crate::mesh::refine::flip_until_stable;
use crate::mesh::unfold;

/// SplitMix64, so the random tests repeat exactly.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// In `[0, 1)`, on a grid of 2^-20 so that sums of a few stay exact.
    fn unit(&mut self) -> f64 {
        (self.next() >> 44) as f64 / (1u64 << 20) as f64
    }
}

fn boundary(points: Vec<Point2>) -> Boundary<(), ()> {
    let n = points.len();
    Boundary {
        points: points.into_iter().map(|p| (p, ())).collect(),
        segments: vec![(); n],
    }
}

/// Random splits and flips, checking the mesh after each.
fn edit_randomly(mesh: &mut TriMesh<(), ()>, rng: &mut Rng, edits: usize) {
    for _ in 0..edits {
        let e = EdgeId((rng.next() % mesh.edge_count() as u64) as u32);
        if rng.next().is_multiple_of(2) && mesh.can_flip(e).is_ok() {
            mesh.flip(e).expect("can_flip said it could");
        } else {
            let [a, b] = mesh.edge_points(e);
            let at = a + (b - a) * (0.25 + rng.unit() / 2.);
            if mesh.can_split_edge(e, at).is_ok() {
                mesh.split_edge(e, at, ())
                    .expect("can_split_edge said it could");
            }
        }
        assert_eq!(mesh.validate(), Ok(()));
    }
}

#[test]
fn random_edits_of_a_star_with_a_hole() {
    let mut rng = Rng(7);
    for _ in 0..20 {
        let n = 5 + (rng.next() % 20) as usize;
        let outer = (0..n)
            .map(|i| {
                let angle = TAU * i as f64 / n as f64;
                let radius = 0.5 + rng.unit();
                Point2::new(radius * angle.cos(), radius * angle.sin())
            })
            .collect();
        let hole = (0..4)
            .rev()
            .map(|i| {
                let angle = TAU * i as f64 / 4.;
                Point2::new(0.2 * angle.cos(), 0.2 * angle.sin())
            })
            .collect();
        let mut mesh =
            TriMesh::from_boundaries(Domain::plane(), vec![boundary(outer), boundary(hole)])
                .expect("a star around a small hole starts");
        edit_randomly(&mut mesh, &mut rng, 200);
    }
}

#[test]
fn random_edits_of_a_wavy_band() {
    let mut rng = Rng(11);
    let domain = Domain::new([Axis::Periodic { period: 4. }, Axis::Open]);
    for _ in 0..20 {
        let n = 3 + (rng.next() % 12) as usize;
        let bottom = (0..n)
            .map(|i| Point2::new(4. * i as f64 / n as f64, 0.5 * rng.unit()))
            .collect();
        let top = (0..n)
            .rev()
            .map(|i| Point2::new(4. * i as f64 / n as f64 + 0.125, 2. - 0.5 * rng.unit()))
            .collect();
        let mut mesh = TriMesh::from_boundaries(domain, vec![boundary(bottom), boundary(top)])
            .expect("a band starts");
        edit_randomly(&mut mesh, &mut rng, 200);
    }
}

#[test]
fn random_edits_of_a_narrow_tall_band() {
    // Few points round, so the triangles either side of an edge can share another side.
    let mut rng = Rng(5);
    let domain = Domain::new([Axis::Periodic { period: 4. }, Axis::Open]);
    for _ in 0..20 {
        let bottom = (0..3)
            .map(|i| Point2::new(4. * i as f64 / 3., 0.))
            .collect();
        let top = (0..3)
            .rev()
            .map(|i| Point2::new(4. * i as f64 / 3. + 0.5, 20.))
            .collect();
        let mut mesh = TriMesh::from_boundaries(domain, vec![boundary(bottom), boundary(top)])
            .expect("a band starts");
        edit_randomly(&mut mesh, &mut rng, 300);
    }
}

#[test]
fn delaunay_flips_leave_no_point_inside_a_triangles_circle() {
    let coord = |p: Point2| robust::Coord { x: p.x, y: p.y };
    let mut rng = Rng(3);
    for _ in 0..10 {
        let n = 8 + (rng.next() % 40) as usize;
        let mut angles = (0..n).map(|_| TAU * rng.unit()).collect::<Vec<_>>();
        angles.sort_by(f64::total_cmp);
        angles.dedup();
        // On an ellipse: in convex position, and no four on one circle.
        let points = angles
            .iter()
            .map(|a| Point2::new(3. * a.cos(), a.sin()))
            .collect::<Vec<_>>();
        let mut mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(points.clone())])
            .expect("a convex polygon starts");
        let seeds = mesh.edge_ids().collect::<Vec<_>>();
        flip_until_stable(&mut mesh, &mut DelaunayFlip, seeds, 100_000, u32::MAX);
        assert_eq!(mesh.validate(), Ok(()));
        assert_eq!(mesh.triangle_count(), points.len() - 2);
        for t in mesh.triangle_ids() {
            let [a, b, c] = mesh.triangle_points(t);
            assert!(robust::orient2d(coord(a), coord(b), coord(c)) > 0.);
            for &d in points.iter().filter(|d| ![a, b, c].contains(d)) {
                let inside = robust::incircle(coord(a), coord(b), coord(c), coord(d));
                assert!(
                    inside < 0.,
                    "{d} is inside the circle through {a}, {b}, {c}"
                );
            }
        }
    }
}

/// A rule that always takes the other diagonal, so its flips never settle.
struct AlwaysFlip;

impl FlipRule<(), ()> for AlwaysFlip {
    fn should_flip(&mut self, _: &TriMesh<(), ()>, _: EdgeId) -> bool {
        true
    }
}

impl RefineRule<(), ()> for AlwaysFlip {
    fn priority(&mut self, _: &TriMesh<(), ()>, _: EdgeId) -> Option<f64> {
        None
    }

    fn split_point(&mut self, mesh: &TriMesh<(), ()>, e: EdgeId) -> (Point2, ()) {
        let [a, b] = mesh.edge_points(e);
        ((a + b) / 2., ())
    }
}

#[test]
fn a_rule_whose_flips_never_settle_flips_each_edge_a_few_times_at_the_start() {
    // An octagon with its corners on one circle, so the Delaunay flips leave it alone; its five
    // diagonals flip into each other's quads.
    let octagon = [
        (2., -1.),
        (2., 1.),
        (1., 2.),
        (-1., 2.),
        (-2., 1.),
        (-2., -1.),
        (-1., -2.),
        (1., -2.),
    ]
    .map(|(x, y)| Point2::new(x, y))
    .to_vec();
    let mut mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(octagon)])
        .expect("an octagon starts");
    let refiner = Refiner::new(&mut mesh, &mut AlwaysFlip, usize::MAX);
    assert_eq!(refiner.stats.flips, 5 * 4);
}

/// A rule that asks for `side` to be split, at a point all but on the corner across it.
struct OnCorner {
    side: EdgeId,
}

impl FlipRule<(), ()> for OnCorner {
    fn should_flip(&mut self, _: &TriMesh<(), ()>, _: EdgeId) -> bool {
        false
    }
}

impl RefineRule<(), ()> for OnCorner {
    fn priority(&mut self, _: &TriMesh<(), ()>, e: EdgeId) -> Option<f64> {
        (e == self.side).then_some(2.)
    }

    fn split_point(&mut self, mesh: &TriMesh<(), ()>, e: EdgeId) -> (Point2, ()) {
        let [a, b, c, _] = mesh.quad(e).expect("an inside side").points;
        (c + ((a + b) / 2. - c) * 1e-7, ())
    }
}

#[test]
fn a_side_is_not_split_at_a_point_all_but_on_the_corner_across_it() {
    let octagon = [
        (2., -1.),
        (2., 1.),
        (1., 2.),
        (-1., 2.),
        (-2., 1.),
        (-2., -1.),
        (-1., -2.),
        (1., -2.),
    ]
    .map(|(x, y)| Point2::new(x, y))
    .to_vec();
    let mut mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(octagon)])
        .expect("an octagon starts");
    let mut rule = OnCorner {
        side: mesh
            .edge_ids()
            .find(|&e| !mesh.is_constraint(e))
            .expect("an inside side"),
    };
    let mut refiner = Refiner::new(&mut mesh, &mut rule, usize::MAX);
    assert_eq!(refiner.run(&mut mesh, &mut rule), Step::Done);
    assert_eq!((mesh.vertex_count(), refiner.stats.refused), (8, 1));
}

/// A rule that splits each inside side longer than 1 at its middle, and holds only the points with
/// `y` no more than 0.
struct LowerHalf;

impl FlipRule<(), ()> for LowerHalf {
    fn should_flip(&mut self, _: &TriMesh<(), ()>, _: EdgeId) -> bool {
        false
    }
}

impl RefineRule<(), ()> for LowerHalf {
    fn priority(&mut self, mesh: &TriMesh<(), ()>, e: EdgeId) -> Option<f64> {
        let [a, b] = mesh.edge_points(e);
        (!mesh.is_constraint(e) && (b - a).length() > 1.).then(|| (b - a).length())
    }

    fn split_point(&mut self, mesh: &TriMesh<(), ()>, e: EdgeId) -> (Point2, ()) {
        let [a, b] = mesh.edge_points(e);
        ((a + b) / 2., ())
    }

    fn inside(&mut self, at: Point2) -> bool {
        at.y <= 0.
    }
}

#[test]
fn a_side_is_not_split_at_a_point_outside_the_region() {
    let octagon = [
        (2., -1.),
        (2., 1.),
        (1., 2.),
        (-1., 2.),
        (-2., 1.),
        (-2., -1.),
        (-1., -2.),
        (1., -2.),
    ]
    .map(|(x, y)| Point2::new(x, y))
    .to_vec();
    let mut mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(octagon)])
        .expect("an octagon starts");
    let mut rule = LowerHalf;
    let mut refiner = Refiner::new(&mut mesh, &mut rule, usize::MAX);
    assert_eq!(refiner.run(&mut mesh, &mut rule), Step::Done);
    let added = mesh
        .vertex_ids()
        .skip(8)
        .map(|v| mesh.position(v))
        .collect::<Vec<_>>();
    // The points the rule asks for in the lower half, and the splits it refuses in the upper.
    assert_eq!((added.len(), refiner.stats.refused), (38, 9));
    assert!(added.iter().all(|p| p.y <= 0.), "{added:?}");
}

/// A rule that splits each inside side longer than a hundredth at its middle, none of which helps.
struct NeverHelps;

impl FlipRule<(), ()> for NeverHelps {
    fn should_flip(&mut self, _: &TriMesh<(), ()>, _: EdgeId) -> bool {
        false
    }
}

impl RefineRule<(), ()> for NeverHelps {
    fn priority(&mut self, mesh: &TriMesh<(), ()>, e: EdgeId) -> Option<f64> {
        let [a, b] = mesh.edge_points(e);
        (!mesh.is_constraint(e) && (b - a).length() > 0.01).then(|| (b - a).length())
    }

    fn split_point(&mut self, mesh: &TriMesh<(), ()>, e: EdgeId) -> (Point2, ()) {
        let [a, b] = mesh.edge_points(e);
        ((a + b) / 2., ())
    }

    fn helps(&mut self, _: &TriMesh<(), ()>, _: EdgeId, _: Point2) -> bool {
        false
    }
}

#[test]
fn refinement_stops_after_a_few_splits_in_a_row_that_do_not_help() {
    let octagon = [
        (2., -1.),
        (2., 1.),
        (1., 2.),
        (-1., 2.),
        (-2., 1.),
        (-2., -1.),
        (-1., -2.),
        (1., -2.),
    ]
    .map(|(x, y)| Point2::new(x, y))
    .to_vec();
    let mut mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(octagon)])
        .expect("an octagon starts");
    let mut rule = NeverHelps;
    let mut refiner = Refiner::new(&mut mesh, &mut rule, usize::MAX);
    assert_eq!(refiner.run(&mut mesh, &mut rule), Step::Done);
    // The octagon's 8 corners and the points no more than `MISSES` splits deep from them; every
    // split deeper refused.
    assert_eq!((mesh.vertex_count(), refiner.stats.refused), (1162, 4110));
}

/// How far a measure of a few units may be from its closed form by rounding.
const ROUNDING: f64 = 1e-12;

#[test]
fn halving_a_side_on_a_cylinder_halves_the_turn_between_its_ends_normals() {
    let square = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)]
        .map(|(x, y)| Point2::new(x, y))
        .to_vec();
    let mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(square)])
        .expect("the square starts");
    let tolerance = Tolerance {
        chord: 0.,
        angle: 0.1,
        max_length: 0.,
    };
    let mut sag = Sag::new(Cylinder(1.), tolerance);
    let diagonal = mesh
        .edge_ids()
        .find(|&e| !mesh.is_constraint(e))
        .expect("a diagonal");
    let [a, b] = mesh.edge_points(diagonal);
    let effect = sag
        .split_effect(&mesh, diagonal, (a + b) / 2.)
        .expect("the diagonal has a triangle each side");
    // The ends' normals are a radian apart.
    assert!((effect.side - 10.).abs() <= ROUNDING, "{effect:?}");
    assert!((effect.halves - 5.).abs() <= ROUNDING, "{effect:?}");
    assert!(!effect.turns_over && effect.helps(), "{effect:?}");
}

/// A flat square whose normal is up but at `against`, where it is down.
struct FlippedAt {
    against: Point2,
}

impl SurfaceMap for FlippedAt {
    fn point(&self, uv: Point2) -> Point3 {
        Point3::new(uv.x, uv.y, 0.)
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        match uv == self.against {
            true => Some(-Vector3::Z),
            false => Some(Vector3::Z),
        }
    }
}

#[test]
fn a_split_at_a_point_whose_normal_is_reversed_turns_triangles_over_and_does_not_help() {
    let square = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)]
        .map(|(x, y)| Point2::new(x, y))
        .to_vec();
    let mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(square)])
        .expect("the square starts");
    let diagonal = mesh
        .edge_ids()
        .find(|&e| !mesh.is_constraint(e))
        .expect("a diagonal");
    let [a, b] = mesh.edge_points(diagonal);
    let middle = (a + b) / 2.;
    let mut sag = Sag::new(FlippedAt { against: middle }, TOLERANCE);
    let effect = sag
        .split_effect(&mesh, diagonal, middle)
        .expect("the diagonal has a triangle each side");
    assert!(effect.turns_over && !effect.helps(), "{effect:?}");
}

#[test]
fn halving_a_side_along_a_cylinder_s_axis_does_not_help_the_triangles_across_it() {
    let diamond = [(0., 0.), (2., 1.5), (0., 3.), (-2., 1.5)]
        .map(|(x, y)| Point2::new(x, y))
        .to_vec();
    let mut mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(diamond)])
        .expect("the diamond starts");
    let mut along = mesh
        .edge_ids()
        .find(|&e| !mesh.is_constraint(e))
        .expect("a diagonal");
    if mesh.edge_points(along).iter().any(|p| p.x != 0.) {
        mesh.flip(along)
            .expect("the diamond's other diagonal is inside it");
        along = mesh
            .edge_ids()
            .find(|&e| !mesh.is_constraint(e))
            .expect("a diagonal");
    }
    let mut sag = Sag::new(Cylinder(1.), TOLERANCE);
    let [a, b] = mesh.edge_points(along);
    let effect = sag
        .split_effect(&mesh, along, (a + b) / 2.)
        .expect("the diagonal has a triangle each side");
    // A line along the axis is on the cylinder; the triangles are as wide round it either way.
    assert_eq!(effect.side, 0.);
    assert!(
        effect.triangles.is_some_and(|[before, _]| before > 1.) && !effect.helps(),
        "{effect:?}"
    );
}

#[test]
fn a_polygon_across_the_cut_triangulates_as_it_does_inside_the_period() {
    let domain = Domain::new([Axis::Periodic { period: 4. }, Axis::Open]);
    let hexagon = |shift: f64| {
        [
            (1., 0.),
            (2., 0.),
            (2.75, 1.),
            (2., 2.),
            (1., 2.),
            (0.25, 1.),
        ]
        .iter()
        .map(|&(x, y)| Point2::new(x + shift, y))
        .collect::<Vec<_>>()
    };
    let triangles = |shift: f64| {
        let mut mesh = TriMesh::from_boundaries(domain, vec![boundary(hexagon(shift))])
            .expect("the hexagon starts");
        let seeds = mesh.edge_ids().collect::<Vec<_>>();
        flip_until_stable(&mut mesh, &mut DelaunayFlip, seeds, 1000, u32::MAX);
        mesh.triangle_ids()
            .map(|t| mesh.triangle(t))
            .collect::<Vec<_>>()
    };
    assert_eq!(triangles(0.), triangles(2.5));
}

#[test]
fn a_circle_plan_has_the_fewest_chords_within_the_tolerance() {
    struct Circle(f64);
    impl CurveMap for Circle {
        fn point(&self, t: f64) -> Point3 {
            let a = t / self.0;
            Point3::new(self.0 * a.cos(), self.0 * a.sin(), 0.)
        }
    }
    let circle = Circle(10.);
    let tolerance = Tolerance {
        chord: 0.01,
        angle: 0.,
        max_length: 0.,
    };
    let plan = curve_plan(&circle, (0., TAU * 10.), true, &tolerance).expect("the range increases");
    assert_eq!(plan.value.len() - 1, 71);
}

struct Cylinder(f64);

impl SurfaceMap for Cylinder {
    fn point(&self, uv: Point2) -> Point3 {
        let a = uv.x / self.0;
        Point3::new(self.0 * a.cos(), self.0 * a.sin(), uv.y)
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        let a = uv.x / self.0;
        Some(Vector3::new(a.cos(), a.sin(), 0.))
    }
}

struct Sphere(f64);

impl SurfaceMap for Sphere {
    fn point(&self, uv: Point2) -> Point3 {
        let (lon, lat) = (uv.x / self.0, uv.y / self.0);
        Point3::new(
            self.0 * lat.cos() * lon.cos(),
            self.0 * lat.cos() * lon.sin(),
            self.0 * lat.sin(),
        )
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        Some(self.point(uv) / self.0)
    }
}

struct Torus(f64, f64);

impl SurfaceMap for Torus {
    fn point(&self, uv: Point2) -> Point3 {
        let (theta, phi) = (uv.x / self.0, uv.y / self.1);
        let ring = self.0 + self.1 * phi.cos();
        Point3::new(ring * theta.cos(), ring * theta.sin(), self.1 * phi.sin())
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        let (theta, phi) = (uv.x / self.0, uv.y / self.1);
        Some(Vector3::new(
            phi.cos() * theta.cos(),
            phi.cos() * theta.sin(),
            phi.sin(),
        ))
    }
}

struct Saddle;

impl SurfaceMap for Saddle {
    fn point(&self, uv: Point2) -> Point3 {
        Point3::new(uv.x, uv.y, (uv.x * uv.x - uv.y * uv.y) / 2.)
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        Some(Vector3::new(-uv.x, uv.y, 1.).normalize())
    }
}

const TOLERANCE: Tolerance = Tolerance {
    chord: 0.01,
    angle: 0.5,
    max_length: 0.,
};

/// What refining a mesh by [`Sag`] gave.
#[derive(Debug, PartialEq)]
struct Refined {
    triangles: Vec<[crate::mesh::VertexId; 3]>,
    /// Interior edges whose chord is still over the tolerance.
    edges_over: usize,
    /// Triangles whose middle strays from the surface by more than one and a half times the chord
    /// tolerance.
    triangles_over: usize,
    /// Triangles with a corner unwrapped outside the first period of the first parameter. The
    /// tests assert golden values, which change with the order of refinement.
    across_the_cut: usize,
}

fn refine<M: SurfaceMap>(mut mesh: TriMesh<(), ()>, map: M) -> Refined {
    let mut rule = Sag::new(map, TOLERANCE);
    let mut refiner = Refiner::new(&mut mesh, &mut rule, 1_000_000);
    assert_eq!(refiner.run(&mut mesh, &mut rule), Step::Done);
    assert_eq!(mesh.validate(), Ok(()));
    let edges_over = mesh
        .edge_ids()
        .filter(|&e| !mesh.is_constraint(e) && rule.excess(&mesh, e) > 1.)
        .count();
    let period = mesh.domain().period(0).unwrap_or(f64::INFINITY);
    let mut triangles_over = 0;
    let mut across_the_cut = 0;
    for t in mesh.triangle_ids() {
        let corners = mesh.triangle(t).map(|v| rule.point(&mesh, v));
        let uv = mesh.triangle_points(t);
        if uv.iter().any(|p| p.x < 0. || p.x >= period) {
            across_the_cut += 1;
        }
        // Two corners on one pole: the triangle is a line in space, left out of a mesh.
        if (0..3).any(|i| (corners[i] - corners[(i + 1) % 3]).length() < 1e-12) {
            continue;
        }
        let middle_uv = (uv[0] + uv[1] + uv[2]) / 3.;
        let middle = (corners[0] + corners[1] + corners[2]) / 3.;
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize();
        let stray = (rule.map.point(middle_uv) - middle).dot(normal).abs();
        if stray > 1.5 * TOLERANCE.chord {
            triangles_over += 1;
        }
    }
    Refined {
        triangles: mesh.triangle_ids().map(|t| mesh.triangle(t)).collect(),
        edges_over,
        triangles_over,
        across_the_cut,
    }
}

/// Points of a circle of radius `r` round the axis at height `v`, as the cylinder's parameters,
/// planned to the tolerance; reversed to run against the first parameter.
fn rim(r: f64, v: f64, reversed: bool) -> Vec<Point2> {
    struct Rim(f64);
    impl CurveMap for Rim {
        fn point(&self, t: f64) -> Point3 {
            let a = t / self.0;
            Point3::new(self.0 * a.cos(), self.0 * a.sin(), 0.)
        }
    }
    let plan = curve_plan(&Rim(r), (0., TAU * r), true, &TOLERANCE).expect("the range increases");
    let params = &plan.value[..plan.value.len() - 1];
    let mut points = params
        .iter()
        .map(|&t| Point2::new(t, v))
        .collect::<Vec<_>>();
    if reversed {
        points.reverse();
    }
    points
}

fn cylinder_band(r: f64, height: f64) -> TriMesh<(), ()> {
    let domain = Domain::new([Axis::Periodic { period: TAU * r }, Axis::Open]);
    TriMesh::from_boundaries(
        domain,
        vec![boundary(rim(r, 0., false)), boundary(rim(r, height, true))],
    )
    .expect("the band starts")
}

#[test]
fn a_cylinder_band_refines_within_the_tolerance() {
    let refined = refine(cylinder_band(2., 3.), Cylinder(2.));
    assert_eq!((refined.edges_over, refined.triangles_over), (0, 0));
    assert_eq!(refined.across_the_cut, 2);
}

#[test]
fn a_long_thin_cylinder_makes_no_fan() {
    let refined = refine(cylinder_band(1., 20.), Cylinder(1.));
    assert_eq!((refined.edges_over, refined.triangles_over), (0, 0));
}

#[test]
fn refining_is_deterministic() {
    let a = refine(cylinder_band(2., 3.), Cylinder(2.));
    let b = refine(cylinder_band(2., 3.), Cylinder(2.));
    assert_eq!(a, b);
}

#[test]
fn a_whole_sphere_refines_within_the_tolerance() {
    let r = 3.;
    let domain = Domain::new([Axis::Periodic { period: TAU * r }, Axis::Open]);
    let pole = FRAC_PI_2 * r;
    let third = TAU * r / 3.;
    let south = (0..3)
        .map(|i| Point2::new(third * i as f64, -pole))
        .collect();
    let north = (0..3)
        .rev()
        .map(|i| Point2::new(third * i as f64, pole))
        .collect();
    let mesh = TriMesh::from_boundaries(domain, vec![boundary(south), boundary(north)])
        .expect("the sphere starts");
    let refined = refine(mesh, Sphere(r));
    assert_eq!((refined.edges_over, refined.triangles_over), (0, 0));
    assert_eq!(refined.across_the_cut, 79);
}

#[test]
fn a_whole_torus_refines_within_the_tolerance() {
    let (big, small) = (5., 1.);
    let domain = Domain::new([
        Axis::Periodic { period: TAU * big },
        Axis::Periodic {
            period: TAU * small,
        },
    ]);
    let mesh = TriMesh::from_boundaries(domain, vec![]).expect("the torus starts");
    let refined = refine(mesh, Torus(big, small));
    assert_eq!((refined.edges_over, refined.triangles_over), (0, 0));
    assert_eq!(refined.across_the_cut, 69);
}

#[test]
fn a_saddle_refines_within_the_tolerance() {
    let square = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)]
        .map(|(x, y)| Point2::new(x, y))
        .to_vec();
    // The sides are parabolas on the surface; sample them finely enough to be within the chord.
    let sides = (0..4)
        .flat_map(|i| {
            let (a, b) = (square[i], square[(i + 1) % 4]);
            (0..16).map(move |k| a + (b - a) * (k as f64 / 16.))
        })
        .collect();
    let mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(sides)])
        .expect("the square starts");
    let refined = refine(mesh, Saddle);
    assert_eq!((refined.edges_over, refined.triangles_over), (0, 0));
}

#[test]
fn a_helical_strip_refines_within_the_tolerance() {
    let r = 2.;
    let period = TAU * r;
    let domain = Domain::new([Axis::Periodic { period }, Axis::Open]);
    // Three turns, rising 1 per turn, a quarter wide; the helices are straight in the parameters.
    let steps = 3 * 72;
    let lower = (0..=steps).map(|i| {
        let u = 3. * period * i as f64 / steps as f64;
        Point2::new(u, u / period)
    });
    let upper = (0..=steps).rev().map(|i| {
        let u = 3. * period * i as f64 / steps as f64;
        Point2::new(u, u / period + 0.25)
    });
    let mesh = TriMesh::from_boundaries(domain, vec![boundary(lower.chain(upper).collect())])
        .expect("the strip starts");
    let refined = refine(mesh, Cylinder(r));
    assert_eq!((refined.edges_over, refined.triangles_over), (0, 0));
    assert_eq!(refined.across_the_cut, 6);
}

#[test]
fn the_distance_to_a_segment_is_to_its_nearest_end_past_it() {
    let (a, b) = (Point3::new(0., 0., 0.), Point3::new(1., 0., 0.));
    assert_eq!(distance_to_segment(Point3::new(0.5, 2., 0.), a, b), 2.);
    assert_eq!(distance_to_segment(Point3::new(4., 4., 0.), a, b), 5.);
}

#[test]
fn a_length_limit_on_a_cylinder_adds_rows_not_slivers() {
    // A band 140 round and 54.7 high. The angle allows chords of 2.2 across it, so its rims have
    // 63 points each, and sides of at most 10 need 6 rows: 756 triangles in a grid.
    let r = 22.29;
    let tolerance = Tolerance {
        chord: 0.05,
        angle: 0.1,
        max_length: 10.,
    };
    struct Rim(f64);
    impl CurveMap for Rim {
        fn point(&self, t: f64) -> Point3 {
            let a = t / self.0;
            Point3::new(self.0 * a.cos(), self.0 * a.sin(), 0.)
        }
    }
    let period = TAU * r;
    let plan = curve_plan(&Rim(r), (0., period), true, &tolerance).expect("the range increases");
    let params = &plan.value[..plan.value.len() - 1];
    assert_eq!(params.len(), 63);
    let rim = |v: f64| params.iter().map(move |&t| Point2::new(t, v));
    let domain = Domain::new([Axis::Periodic { period }, Axis::Open]);
    let mut mesh = TriMesh::from_boundaries(
        domain,
        vec![
            boundary(rim(0.).collect()),
            boundary(rim(54.7).rev().collect()),
        ],
    )
    .expect("the band starts");
    let mut rule = Sag::new(Cylinder(r), tolerance);
    let mut refiner = Refiner::new(&mut mesh, &mut rule, 1_000_000);
    assert_eq!(refiner.run(&mut mesh, &mut rule), Step::Done);
    let longest = mesh
        .edge_ids()
        .map(|e| rule.measure(&mesh, e).1)
        .fold(0., f64::max);
    assert!(longest <= tolerance.max_length, "{longest}");
    assert_eq!(mesh.triangle_count(), 1_410);
}

/// A flat square's surface, its normal up.
struct Flat;

impl SurfaceMap for Flat {
    fn point(&self, uv: Point2) -> Point3 {
        Point3::new(uv.x, uv.y, 0.)
    }

    fn normal(&self, _: Point2) -> Option<Vector3> {
        Some(Vector3::Z)
    }
}

/// The unit square's triangulation, and its corners from the origin anticlockwise.
fn unit_square() -> (TriMesh<(), ()>, [Point2; 4]) {
    let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| Point2::new(x, y));
    let mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(corners.to_vec())])
        .expect("the square starts");
    (mesh, corners)
}

/// The triangles of `mesh` facing against [`Flat`] with the vertex at parameters `moved` placed at
/// `to` and every other on the surface.
fn against(mesh: &TriMesh<(), ()>, moved: Point2, to: Point3) -> usize {
    let place = |mesh: &TriMesh<(), ()>, v| match mesh.position(v) == moved {
        true => to,
        false => Flat.point(mesh.position(v)),
    };
    mesh.triangle_ids()
        .filter(|&t| {
            unfold::faces_against(mesh, t, &place, &|mesh, v| Flat.normal(mesh.position(v)))
        })
        .count()
}

/// Unfolds every triangle of `mesh` as [`against`] places its vertices, moving only `movable`.
fn unfold_all(mesh: &mut TriMesh<(), ()>, moved: Point2, to: Point3, movable: Option<Point2>) {
    let place = |mesh: &TriMesh<(), ()>, v| match mesh.position(v) == moved {
        true => to,
        false => Flat.point(mesh.position(v)),
    };
    let triangles = mesh.triangle_ids().collect::<Vec<_>>();
    unfold::unfold(
        mesh,
        &triangles,
        &place,
        &|mesh, v| Flat.normal(mesh.position(v)),
        &|mesh, v| Some(mesh.position(v)) == movable,
        &|_, _| false,
    );
}

#[test]
fn a_triangle_turned_over_by_a_corner_s_place_is_turned_back_by_a_flip() {
    let (mut mesh, [_, b, _, d]) = unit_square();
    let diagonal = mesh
        .edge_ids()
        .find(|&e| !mesh.is_constraint(e))
        .expect("a diagonal");
    if mesh.edge_points(diagonal).contains(&b) {
        mesh.flip(diagonal)
            .expect("the square's diagonals both fit");
    }
    // With the last corner placed past the diagonal from the first to the third, the triangle on
    // the three faces down; across the other diagonal both face up.
    let to = Point3::new(0.6, 0.5, 0.);
    assert_eq!(against(&mesh, d, to), 1);
    unfold_all(&mut mesh, d, to, None);
    assert_eq!(against(&mesh, d, to), 0);
    let diagonal = mesh
        .edge_ids()
        .find(|&e| !mesh.is_constraint(e))
        .expect("a diagonal");
    let mut ends = mesh.edge_points(diagonal);
    ends.sort_by(|p, q| p.x.total_cmp(&q.x));
    assert_eq!(ends, [d, b]);
}

#[test]
fn a_triangle_no_flip_turns_back_is_turned_back_by_moving_its_own_corner() {
    let (mut mesh, [_, b, ..]) = unit_square();
    let diagonal = mesh
        .edge_ids()
        .find(|&e| !mesh.is_constraint(e))
        .expect("a diagonal");
    let [p, q] = mesh.edge_points(diagonal);
    let split = mesh
        .split_edge(diagonal, (p + q) / 2., ())
        .expect("the diagonal splits at its middle");
    let near = Point2::new(0.5, 0.05);
    mesh.move_vertex(split.vertex, near)
        .expect("the point moves inside the square");
    // With the second corner placed above the inside point, the triangle on the bottom side faces
    // down, and no flip of its other sides fits.
    let to = Point3::new(1., 0.2, 0.);
    assert_eq!(against(&mesh, b, to), 1);
    unfold_all(&mut mesh, b, to, Some(near));
    assert_eq!(
        (against(&mesh, b, to), mesh.position(split.vertex)),
        (0, Point2::new(0.5, 0.5))
    );
}

#[test]
fn a_triangle_on_three_points_of_a_curve_round_a_cylinder_is_flipped_away() {
    // The bottom's three points run round the cylinder, all but in a line in its parameters, so
    // the triangle on them stands across the surface. The other diagonal strays further from the
    // surface, but its triangles turn less from it.
    let (a, b, c, d) = (
        Point2::new(0., 0.),
        Point2::new(0.2, -1e-4),
        Point2::new(0.4, 0.),
        Point2::new(0.9, 5.),
    );
    let mut mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(vec![a, b, c, d])])
        .expect("the quad starts");
    let diagonal = mesh
        .edge_ids()
        .find(|&e| !mesh.is_constraint(e))
        .expect("a diagonal");
    if mesh.edge_points(diagonal).contains(&b) {
        mesh.flip(diagonal).expect("the quad's diagonals both fit");
    }
    let tolerance = Tolerance {
        chord: 0.03,
        angle: 15f64.to_radians(),
        max_length: 0.,
    };
    assert!(Sag::new(Cylinder(1.5), tolerance).should_flip(&mesh, diagonal));
}

#[test]
fn a_folded_triangle_is_turned_back_after_a_flip_of_its_side_is_tried_and_undone() {
    // Random edits of the square leave nine vertices; with the bottom right corner placed 0.3
    // above it, one triangle faces down. A flip of one of its sides is tried and undone, which
    // gives the two triangles beside that side each other's ids, before a move turns it back.
    let mut rng = Rng(97);
    let (mut mesh, [_, b, ..]) = unit_square();
    edit_randomly(&mut mesh, &mut rng, 5);
    let to = Point3::new(1., 0.30433332443237304, 0.);
    let inside = |p: Point2| p.x > 0. && p.x < 1. && p.y > 0. && p.y < 1.;
    let place = |mesh: &TriMesh<(), ()>, v| match mesh.position(v) == b {
        true => to,
        false => Flat.point(mesh.position(v)),
    };
    let normal = |mesh: &TriMesh<(), ()>, v| Flat.normal(mesh.position(v));
    let triangles = mesh.triangle_ids().collect::<Vec<_>>();
    assert_eq!((mesh.vertex_count(), against(&mesh, b, to)), (9, 1));
    unfold::unfold(
        &mut mesh,
        &triangles,
        &place,
        &normal,
        &|mesh, v| inside(mesh.position(v)),
        &|_, _| false,
    );
    assert_eq!(against(&mesh, b, to), 0);
}

#[test]
fn a_diagonal_flipped_to_beside_points_of_a_curve_round_a_cylinder_is_not_flipped_back() {
    // Each rim runs round the cylinder through points all but in a line in its parameters, every
    // other one a little inside, so that triangles on three of them stand across the surface.
    let tolerance = Tolerance {
        chord: 0.03,
        angle: 15f64.to_radians(),
        max_length: 0.,
    };
    for seed in 0..100 {
        let mut rng = Rng(seed);
        let n = 4 + (seed % 8) as usize;
        let width = 0.5 + 2. * rng.unit();
        let mut points = (0..=n)
            .map(|k| {
                let inside = match k % 2 {
                    1 => -1e-4 * (1. + rng.unit()),
                    _ => 0.,
                };
                Point2::new(width * k as f64 / n as f64, inside)
            })
            .collect::<Vec<_>>();
        points.push(Point2::new(width, 0.3 + 2. * rng.unit()));
        points.push(Point2::new(0., 0.3 + 2. * rng.unit()));
        let mut mesh = TriMesh::from_boundaries(Domain::plane(), vec![boundary(points)])
            .expect("the rim and its top start");
        edit_randomly(&mut mesh, &mut rng, (seed % 6) as usize);
        let should_flip =
            |mesh: &TriMesh<(), ()>, e| Sag::new(Cylinder(1.5), tolerance).should_flip(mesh, e);
        for e in mesh.edge_ids().collect::<Vec<_>>() {
            if mesh.can_flip(e).is_err() || !should_flip(&mesh, e) {
                continue;
            }
            mesh.flip_checked(e);
            assert!(
                !should_flip(&mesh, e),
                "seed {seed}: {:?}",
                mesh.edge_points(e)
            );
            mesh.flip_checked(e);
        }
    }
}
