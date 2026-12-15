/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Differences.

use std::collections::HashMap;
use std::f64::consts::PI;

use golf_modelling_api::Diff;
use golf_modelling_api::DiffMethod;
use golf_modelling_api::DiffOptions;
use golf_modelling_api::DiffRegion;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Location;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::Vector3;

/// How near a volume or length of flat triangles must be to its closed form, relative to the
/// parts' size.
const ROUNDING: f64 = 1e-9;

/// How near an exact volume, integrated over the faces, must be to its closed form, relative.
const INTEGRATED: f64 = 1e-6;

fn near(found: f64, expected: f64, size: f64) -> bool {
    (found - expected).abs() <= ROUNDING * size
}

fn integrated(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= INTEGRATED * expected.abs().max(1.)
}

fn cube() -> Part {
    Part::cuboid(10., 10., 10., None).expect("a cube")
}

fn diff_by(a: &Part, b: &Part, method: DiffMethod, chord: f64) -> Diff {
    let options = DiffOptions {
        chord: Some(chord),
        method,
        ..DiffOptions::default()
    };
    a.diff(b, &options).expect("a difference")
}

fn volumes(regions: &[DiffRegion]) -> Vec<f64> {
    regions.iter().map(|r| r.volume).collect()
}

/// A plate 20 by 20 by 5 with a hole of `radius` through it.
fn plate_with_hole(radius: f64) -> Part {
    let mut part = Part::cuboid(20., 20., 5., None).expect("a plate");
    part.hole(
        &[Location::translation(0., 0., 2.5).expect("finite location")],
        radius,
        None,
    )
    .expect("a hole through the plate");
    part
}

#[test]
fn totals_are_existing_region_sums() {
    let box_part = cube();
    let mut disjoint = cube();
    disjoint
        .move_by(&Location::translation(30., 0., 0.).expect("finite location"))
        .expect("the second cube moves clear of the first");
    let resized = Part::cuboid(12., 10., 10., None).expect("a resized box");
    for method in [DiffMethod::Exact, DiffMethod::Mesh] {
        for other in [&box_part, &disjoint, &resized] {
            let d = diff_by(&box_part, other, method, 0.01);
            let totals = d.totals();
            assert_eq!(totals.added, d.added.iter().map(|r| r.volume).sum::<f64>());
            assert_eq!(
                totals.removed,
                d.removed.iter().map(|r| r.volume).sum::<f64>()
            );
            assert_eq!(
                totals.common,
                d.common.iter().map(|r| r.volume).sum::<f64>()
            );
            assert_eq!(totals.net, totals.added - totals.removed);
        }
    }
}

#[test]
fn a_part_has_no_difference_from_itself() {
    let mut owner = cube();
    let key = owner.part().key();
    // A read-only snapshot is enough to diff.
    let part = owner.snapshot();
    let d = part
        .diff(&part, &DiffOptions::default())
        .expect("diff reads a snapshot");
    assert_eq!(part.part().key(), key);
    owner
        .move_by(&Location::translation(1., 0., 0.).expect("finite location"))
        .expect("the owner stays editable after the diff");
    assert_eq!(d.method, DiffMethod::Exact);
    assert_eq!(d.fallback, None);
    assert!(d.is_same());
    assert_eq!(volumes(&d.common).len(), 1);
    assert!(integrated(d.common[0].volume, 1000.), "{}", d.summary());
}

#[test]
fn a_wider_hole_is_one_ring_removed_exactly() {
    let d = plate_with_hole(2.)
        .diff(&plate_with_hole(3.), &DiffOptions::default())
        .expect("a difference");
    assert_eq!(d.method, DiffMethod::Exact, "{}", d.summary());
    assert_eq!((d.removed.len(), d.added.len(), d.common.len()), (1, 0, 1));
    let ring = &d.removed[0];
    assert!(
        integrated(ring.volume, PI * (9. - 4.) * 5.),
        "{}",
        ring.volume
    );
    assert!(integrated(d.common[0].volume, 2000. - PI * 9. * 5.));
    assert!((ring.centre - Point3::new(0., 0., 0.)).length() <= INTEGRATED * 20.);
    let solid = ring.part().expect("the ring's solid");
    assert_eq!(solid.num_faces(), 4);
}

#[test]
fn a_longer_box_adds_its_end_exactly() {
    let mut longer = Part::cuboid(12., 10., 10., None).expect("a longer box");
    longer
        .move_by(&Location::translation(1., 0., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    longer.set_name("other").expect("name the second box");
    let mut first = cube();
    first.set_name("bracket").expect("name the first box");
    let d = first
        .diff(&longer, &DiffOptions::default())
        .expect("a difference");
    assert_eq!(d.method, DiffMethod::Exact, "{}", d.summary());
    assert!(d.removed.is_empty());
    assert_eq!(volumes(&d.added).len(), 1);
    for region in d.added.iter().chain(&d.common) {
        assert_eq!(region.part().expect("region solid").name(), None);
    }
    let end = &d.added[0];
    assert!(integrated(end.volume, 200.), "{}", end.volume);
    assert!(near(end.bounding_box.min.x, 5., 10.) && near(end.bounding_box.max.x, 7., 10.));
    assert!(
        d.summary().contains("added: 1 region, volume 200\n"),
        "{}",
        d.summary()
    );
}

#[test]
fn each_exact_region_is_a_closed_mesh_of_its_solid() {
    let d = plate_with_hole(2.)
        .diff(&plate_with_hole(3.), &DiffOptions::default())
        .expect("a difference");
    for region in d.removed.iter().chain(&d.common) {
        let volume = closed_volume(region).expect("a closed mesh");
        // The mesh is within the chord of the faces, so its volume within its area times that.
        assert!(
            (volume - region.volume).abs() <= area(region) * d.chord,
            "{volume} {}",
            region.volume
        );
    }
}

/// The volume a region's mesh encloses, or `None` where a side of a triangle is not used once
/// each way.
fn closed_volume(region: &DiffRegion) -> Option<f64> {
    let sides = region
        .triangles
        .iter()
        .flat_map(|&[p, q, r]| [(p, q), (q, r), (r, p)])
        .fold(HashMap::<(u32, u32), i32>::new(), |mut sides, (p, q)| {
            *sides.entry((p, q)).or_default() += 1;
            sides
        });
    let closed = sides
        .iter()
        .all(|(&(p, q), &n)| n == 1 && sides.get(&(q, p)) == Some(&1));
    closed.then(|| {
        region
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| region.points[i as usize]);
                a.dot(b.cross(c)) / 6.
            })
            .sum()
    })
}

#[test]
fn an_unknown_method_is_an_invalid_argument() {
    let error = "both".parse::<DiffMethod>().expect_err("not a method");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!("mesh".parse::<DiffMethod>(), Ok(DiffMethod::Mesh));
}

#[test]
fn a_part_has_no_mesh_difference_from_itself() {
    let d = diff_by(&cube(), &cube(), DiffMethod::Mesh, 0.01);
    assert_eq!(d.method, DiffMethod::Mesh);
    assert!(d.is_same());
    assert_eq!(volumes(&d.common).len(), 1);
    assert!(near(d.common[0].volume, 1000., 1000.));
}

#[test]
fn a_diff_with_regions_left_out_as_too_shallow_is_not_the_same() {
    let d = Diff {
        removed: Vec::new(),
        added: Vec::new(),
        common: Vec::new(),
        method: DiffMethod::Mesh,
        fallback: None,
        face_matching_fallback: None,
        chord: 0.01,
        deviation: Some(0.01),
        ignored: 1,
    };
    assert!(!d.is_same());
}

#[test]
fn a_tiny_move_is_a_thin_region_removed_and_one_added() {
    let mut moved = cube();
    moved
        .move_by(&Location::translation(0.1, 0., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    let d = diff_by(&cube(), &moved, DiffMethod::Mesh, 0.01);
    assert_eq!((d.removed.len(), d.added.len(), d.common.len()), (1, 1, 1));
    let [removed, added] = [&d.removed[0], &d.added[0]];
    for r in [removed, added] {
        assert!(near(r.volume, 10., 1000.), "{}", r.volume);
        assert!(near(
            r.depth.expect("a removed or added region has a depth"),
            0.1,
            10.
        ));
    }
    assert!(near(removed.bounding_box.min.x, -5., 10.));
    assert!(near(removed.bounding_box.max.x, -5. + 0.1, 10.));
    assert!(near(added.bounding_box.max.x, 5. + 0.1, 10.));
    assert_eq!(d.common[0].depth, None);
}

/// A plate 20 by 20 by 8 with a hole of radius 1.5 through it, and a slot 1.5 deep in its top
/// that cuts the hole's wall at a shallow angle; with `block`, a separate block on its top too.
fn slot_across_a_hole(block: bool) -> Part {
    let at = |x, y, z| Location::translation(x, y, z).expect("finite location");
    let mut part = Part::cuboid(20., 20., 8., Some(&at(0., 0., 2.2))).expect("a plate");
    let hole = Part::cylinder(1.5, 10., Some(&at(0., 0., 2.2))).expect("a hole's tool");
    part.cut(&hole).expect("the hole cuts");
    let mut slot = Part::cuboid(7., 1.6, 1.55, Some(&at(0., 0., 6.2 - 1.45 / 2.))).expect("a slot");
    let turn = (at(-1.9, 1.3, 0.) * Location::rotation(0., 0., 68.96).expect("finite turn"))
        .expect("finite location");
    slot.move_by(&turn).expect("the slot's tool moves");
    part.cut(&slot).expect("the slot cuts");
    if block {
        let block = Part::cuboid(2., 2., 2., Some(&at(-7., -7., 7.))).expect("a block");
        part.fuse(&block).expect("the block fuses");
    }
    part
}

#[test]
fn a_thin_wedge_both_parts_share_is_no_region() {
    // The slot leaves thin wedges of the plate against the hole, where the mesh moved outward
    // crosses itself. Both parts have them, so they found the same solids removed and added.
    let d = diff_by(
        &slot_across_a_hole(false),
        &slot_across_a_hole(true),
        DiffMethod::Mesh,
        0.135,
    );
    assert!(d.removed.is_empty(), "{:?}", volumes(&d.removed));
    assert_eq!(d.added.len(), 1, "{:?}", volumes(&d.added));
    assert!((d.added[0].volume - 8.).abs() < 1., "{}", d.added[0].volume);
    assert_eq!(d.ignored, 6);
}

#[test]
fn each_mesh_region_apart_is_its_own_mesh_largest_first() {
    let post = |x: f64, height: f64| {
        let mut part = Part::cuboid(2., 2., height, None).expect("a post");
        part.move_by(&Location::translation(x, 0., 5. + height / 2.).expect("finite location"))
            .expect("the fixture operation accepts");
        part
    };
    let mut posts = cube();
    posts
        .fuse_all(&[post(-3., 1.), post(3., 2.)])
        .expect("posts on the cube");
    let d = diff_by(&cube(), &posts, DiffMethod::Mesh, 0.01);
    assert!(d.removed.is_empty());
    let found = volumes(&d.added);
    assert_eq!(found.len(), 2);
    assert!(
        near(found[0], 8., 1000.) && near(found[1], 4., 1000.),
        "{found:?}"
    );
    assert!((d.added[0].centre - Point3::new(3., 0., 6.)).length() <= ROUNDING * 10.);
    let region = d.added[1].part().expect("a closed region");
    assert_eq!(region.num_solids(), 1);
    assert!(
        d.summary().contains("added: 2 regions, volume 12\n"),
        "{}",
        d.summary()
    );
}

#[test]
fn a_wider_hole_by_mesh_is_one_ring_and_the_rest_in_common() {
    let d = diff_by(
        &plate_with_hole(2.),
        &plate_with_hole(2.05),
        DiffMethod::Mesh,
        0.001,
    );
    assert_eq!((d.removed.len(), d.added.len(), d.common.len()), (1, 0, 1));
    let depth = d.removed[0].depth.expect("a removed region has a depth");
    // The depth is measured on the meshes, each within the deviation of its faces.
    let deviation = d.deviation.expect("the mesh Booleans' deviation");
    assert!((depth - 0.05).abs() <= 2. * deviation, "{depth}");
    let ring = PI * (2.05f64.powi(2) - 4.) * 5.;
    // A region's volume is off by at most its area times the deviation.
    let area = 2. * PI * 2.05 * 5. * 2.;
    assert!(
        (d.removed[0].volume - ring).abs() <= area * deviation,
        "{}",
        d.removed[0].volume
    );
    // With the common region the ring makes up the first plate, within its hole's area times the
    // deviation.
    let first = 2000. - PI * 4. * 5.;
    let whole = d.removed[0].volume + d.common[0].volume;
    assert!(
        (whole - first).abs() <= 2. * PI * 2. * 5. * deviation,
        "{whole}"
    );
}

/// The triangles of `a` that `b` has a triangle on, as `[a's, b's]` indices, with the same three
/// corners.
fn coincident(a: &DiffRegion, b: &DiffRegion) -> Vec<[usize; 2]> {
    let corners = |r: &DiffRegion, t: &[u32; 3]| {
        let mut c = t.map(|i| {
            let p = r.points[i as usize];
            [p.x, p.y, p.z].map(|x| (x * 1e5).round() as i64)
        });
        c.sort();
        c
    };
    let all = |r: &DiffRegion| {
        r.triangles
            .iter()
            .map(|t| corners(r, t))
            .collect::<Vec<_>>()
    };
    let (p, q) = (all(a), all(b));
    (0..p.len())
        .flat_map(|i| (0..q.len()).map(move |j| [i, j]))
        .filter(|&[i, j]| p[i] == q[j])
        .collect()
}

fn normal(r: &DiffRegion, t: &[u32; 3]) -> Vector3 {
    let [p, q, s] = t.map(|i| r.points[i as usize]);
    (q - p).cross(s - p)
}

#[test]
fn the_common_mesh_shares_no_triangle_facing_the_same_way_with_a_region() {
    let block = Part::cuboid(40., 40., 20., None).expect("a block");
    let mut tool = Part::cuboid(10., 10., 10., None).expect("a pocket");
    tool.move_by(&Location::translation(0., 0., 7.).expect("finite location"))
        .expect("the fixture operation accepts");
    let before = Part::difference(&block, &[&tool]).expect("a pocket");
    let d = diff_by(&before, &block, DiffMethod::Mesh, 0.01);
    assert_eq!((d.removed.len(), d.added.len(), d.common.len()), (0, 1, 1));
    let common = &d.common[0];
    let shared = coincident(common, &d.added[0]);
    assert!(!shared.is_empty());
    for [i, j] in shared {
        let same =
            normal(common, &common.triangles[i]).dot(normal(&d.added[0], &d.added[0].triangles[j]));
        assert!(same < 0., "{same}");
    }
}

/// Two rings joined by an arm, before and after the arm: the arm's faces lie on the rings'.
fn rings(arm: bool) -> Part {
    let plane = Plane::new(Point3::ZERO, Vector3::X, Vector3::new(0., -1., 0.)).expect("a plane");
    let p = |x: f64, y: f64| Point2::new(x, y);
    let ring = |x: f64, y: f64, outer: f64, inner: f64| {
        let circle = |r: f64| {
            Sketch::circle(r)
                .expect("a circle")
                .translated(x, y)
                .expect("finite sketch motion")
        };
        circle(outer)
            .cut(&circle(inner))
            .expect("a ring")
            .placed_on(&plane)
            .expect("finite plane placement")
            .extrude_both_ways(6.71748)
            .expect("a ring extruded")
    };
    let mut part = ring(7.27555, 34.39822, 16.41517, 13.13951);
    part.fuse(&ring(-66.73784, 2.00391, 9.57144, 7.32753))
        .expect("two rings");
    if !arm {
        return part;
    }
    let arc = |a: Point2, b: Point2, c: Point2| SketchCurve::arc_through(a, b, c).expect("an arc");
    let line = |start: Point2, end: Point2| SketchCurve::Line { start, end };
    let arm = Sketch::from_curves(&[
        arc(
            p(12.55987, 18.85687),
            p(-7.76232, 27.81642),
            p(-0.55642, 48.82452),
        ),
        line(p(-0.55642, 48.82452), p(-9.31173, 44.0713)),
        arc(
            p(-10.94944, 41.32611),
            p(-10.21997, 42.75203),
            p(-9.31173, 44.0713),
        ),
        arc(
            p(-10.94944, 41.32611),
            p(-10.58588, 26.5806),
            p(0., 16.30922),
        ),
        arc(p(0., 16.30922), p(1.9494, 15.95746), p(3.92998, 15.92256)),
        line(p(12.55987, 18.85687), p(3.92998, 15.92256)),
    ])
    .expect("the arm's outline")
    .placed_on(&plane)
    .expect("finite plane placement")
    .extrude_both_ways(6.71748)
    .expect("the arm");
    part.fuse(&arm).expect("the arm joined");
    part
}

#[test]
fn an_arm_on_a_rings_face_is_one_region_added_exactly_and_by_mesh() {
    // The arm's inner face lies on the ring's outer face, and the join leaves a strip of both.
    let (before, after) = (rings(false), rings(true));
    let expected = after.volume().expect("a volume") - before.volume().expect("a volume");
    let exact = diff_by(&before, &after, DiffMethod::Auto, 0.01);
    assert_eq!(exact.method, DiffMethod::Exact, "{}", exact.summary());
    let mesh = diff_by(&before, &after, DiffMethod::Mesh, 0.01);
    for d in [&exact, &mesh] {
        assert!(d.removed.is_empty(), "{}", d.summary());
        assert_eq!(d.added.len(), 1, "{}", d.summary());
        let added = &d.added[0];
        // The mesh is within the deviation of the faces, so its volume within its area times that.
        let deviation = d.deviation.unwrap_or(0.01);
        assert!(
            (added.volume - expected).abs() <= area(added) * deviation,
            "{} {expected}",
            added.volume
        );
        assert!(closed_volume(added).is_some());
    }
}

fn area(region: &DiffRegion) -> f64 {
    region
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| region.points[i as usize]);
            (b - a).cross(c - a).length() / 2.
        })
        .sum()
}

#[test]
fn a_mesh_region_as_a_part_has_a_face_for_each_face_it_came_from() {
    let d = diff_by(
        &plate_with_hole(2.),
        &plate_with_hole(5.),
        DiffMethod::Mesh,
        0.01,
    );
    // The ring: the plate's top and bottom, the narrow hole's wall and the wide hole's wall.
    let ring = d.removed[0].part().expect("a closed region");
    assert_eq!(ring.faces().len(), 4);
    // The plate with the wide hole: its four sides, top, bottom and the wide hole's wall.
    let common = d.common[0].part().expect("a closed region");
    assert_eq!(common.faces().len(), 7);
}

#[test]
fn a_mesh_region_face_on_a_surface_of_both_parts_is_one_face_from_both() {
    let d = diff_by(
        &plate_with_hole(2.),
        &plate_with_hole(5.),
        DiffMethod::Mesh,
        0.01,
    );
    let (part, sources) = d.common[0]
        .part_with_sources()
        .expect("the common region's faces");
    let (other, _) = d.common[0]
        .part_with_sources()
        .expect("another materialization");
    assert!(sources[0].face.normal(&other).is_err());
    assert_eq!(
        sources.iter().map(|f| f.face).collect::<Vec<_>>(),
        part.faces().into_vec()
    );
    // The top, bottom and four sides lie on both plates' faces, the wide hole's wall on the
    // second plate's alone.
    let mut counts = sources
        .iter()
        .map(|f| f.sources.clone().map(|faces| faces.len()))
        .collect::<Vec<_>>();
    counts.sort();
    assert_eq!(
        counts,
        [[0, 1], [1, 1], [1, 1], [1, 1], [1, 1], [1, 1], [1, 1]]
    );
}

#[test]
fn an_exact_region_has_no_sources() {
    let d = diff_by(
        &plate_with_hole(2.),
        &plate_with_hole(5.),
        DiffMethod::Exact,
        0.01,
    );
    assert_eq!(d.common[0].part_with_sources().expect("no sources").1, []);
}

#[test]
fn a_mesh_region_as_a_part_keeps_faces_that_meet_at_a_shallow_angle_apart() {
    // A wedge on the cube's top, its top rising 10 degrees along x.
    let plane = Plane::new(Point3::ZERO, Vector3::X, Vector3::new(0., -1., 0.)).expect("a plane");
    let rise = 10. * golf_spaces::real::tan(10f64.to_radians());
    let p = |x: f64, y: f64| Point2::new(x, y);
    let line = |start: Point2, end: Point2| SketchCurve::Line { start, end };
    let wedge = Sketch::from_curves(&[
        line(p(-5., 5.), p(5., 5.)),
        line(p(5., 5.), p(5., 5. + rise)),
        line(p(5., 5. + rise), p(-5., 5.)),
    ])
    .expect("the wedge's outline")
    .placed_on(&plane)
    .expect("finite plane placement")
    .extrude_both_ways(5.)
    .expect("the wedge");
    let mut after = cube();
    after.fuse(&wedge).expect("the wedge on the cube");
    let d = diff_by(&cube(), &after, DiffMethod::Mesh, 0.01);
    assert_eq!(d.added.len(), 1, "{}", d.summary());
    // Its bottom, top, end and two sides, the top and bottom 10 degrees apart.
    let region = d.added[0].part().expect("a closed region");
    assert_eq!(region.faces().len(), 5);
}

/// A box with one face's surface turned against its loop, so that face cannot be meshed.
fn box_with_a_face_that_cannot_be_meshed() -> Part {
    let mut part = cube()
        .into_edit()
        .expect("start kernel edit")
        .commit()
        .expect("accepted version")
        .0;
    let face = part
        .faces()
        .map(|(f, _)| f)
        .next()
        .expect("a box has faces");
    let rec = part.face(face).expect("the face is in the part");
    let same_sense = rec.same_sense();
    let surface_key = rec.surface.key;
    let placement = rec.placement_local;
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        let face = batch.face(face)?;
        let surface = batch.surface(surface_key)?;
        batch.set_face_surface(face, surface, placement, !same_sense)?;
        batch.materialize()?.face(face)
    })
    .expect("the reversed surface has valid structure");
    Part::from_part(part).expect("committed part")
}

fn mesh_options() -> DiffOptions {
    DiffOptions {
        method: DiffMethod::Mesh,
        ..DiffOptions::default()
    }
}

/// A part of the triangles over `corners`, from a text STL file.
fn stl(corners: &[[f64; 3]], triangles: &[[usize; 3]]) -> Part {
    let facet = |t: &[usize; 3]| {
        let vertices = t
            .map(|i| {
                let [x, y, z] = corners[i];
                format!("vertex {x} {y} {z}\n")
            })
            .concat();
        format!("facet normal 0 0 0\nouter loop\n{vertices}endloop\nendfacet\n")
    };
    let text = format!(
        "solid s\n{}endsolid s\n",
        triangles.iter().map(facet).collect::<String>()
    );
    golf_modelling_api::import_stl(text.as_bytes(), 10.).expect("a mesh reads")
}

#[test]
fn an_open_part_is_refused() {
    let corners = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    // A tetrahedron without its bottom face.
    let open = stl(&corners, &[[0, 1, 3], [0, 3, 2], [1, 2, 3]]);
    let closed = stl(&corners, &[[0, 1, 3], [0, 3, 2], [1, 2, 3], [0, 2, 1]]);
    for method in [DiffMethod::Auto, DiffMethod::Mesh] {
        let options = DiffOptions {
            method,
            ..DiffOptions::default()
        };
        // The open mesh is a sheet, so the part has no solids to compare.
        let error = open.diff(&closed, &options).expect_err("an open part");
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert_eq!(
            error.message,
            "the first part's product has no solids; a diff compares solids"
        );
    }
}

#[test]
fn the_mesh_booleans_refuse_a_part_with_a_face_that_did_not_mesh() {
    let error = box_with_a_face_that_cannot_be_meshed()
        .diff(&cube(), &mesh_options())
        .expect_err("a face has no triangles");
    assert_eq!(error.kind, ErrorKind::Failed);
    assert!(
        error
            .message
            .starts_with("the mesh of the first part leaves out a face: "),
        "{}",
        error.message
    );
}

#[test]
fn mesh_regions_put_back_onto_a_curved_face_do_not_fold() {
    let (outer, inner) = (Part::cylinder(5., 10., None), Part::cylinder(4., 10., None));
    let (outer, inner) = (outer.expect("a cylinder"), inner.expect("a cylinder"));
    let d = diff_by(&outer, &inner, DiffMethod::Mesh, 0.05);
    assert_eq!((d.removed.len(), d.added.len(), d.common.len()), (1, 0, 1));
    for region in d.removed.iter().chain(&d.common) {
        let part = golf_facets::FacetBody::new(region.points.clone(), region.triangles.clone())
            .expect("a region's mesh");
        assert_eq!(part.issues(), &[], "{}", region.summary());
    }
    // Each region's volume is within its area times the deviation of its closed form.
    let deviation = d.deviation.expect("the mesh Booleans' deviation");
    for (region, expected) in [
        (&d.removed[0], PI * 9. * 10.),
        (&d.common[0], PI * 16. * 10.),
    ] {
        assert!(
            (region.volume - expected).abs() <= area(region) * deviation,
            "{} {expected}",
            region.volume
        );
    }
}
