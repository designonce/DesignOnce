/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The fillets part of the contract in CONTRACT.md.

mod common;

use core::f64::consts::PI;

use common::edit_fork;
use golf_core::body_mesh::UvSource;
use golf_core::geometry::Surface;
use golf_core::mesh::Tolerance;
use golf_core::part::Entity;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use itertools::Itertools;

/// Rounding allowed when integrating these analytic surfaces.
const VOLUME_ROUNDING: f64 = 1e-8;

fn webbed_cylinder() -> Part {
    let mut part = golf_ops::cylinder(5., 4.).expect("the cylinder is valid").0;
    let web = common::placed(
        &golf_ops::cuboid(8., 4., 4.).expect("the web is valid").0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(0., -2., 0.)),
    );
    golf_ops::boolean(&mut part, &web, golf_ops::BooleanOp::Fuse).expect("the web joins");
    part
}

#[test]
fn a_concave_line_beside_a_cylinder_adds_a_tangent_blend_and_keeps_its_end_planes() {
    let part = webbed_cylinder();
    let edge = part
        .edges()
        .find(|(key, e)| {
            let p = e.curve_local().point(e.range().0);
            p.y > 0.
                && part
                    .edge(*key)
                    .expect("edge has faces")
                    .sharp_at_middle(1e-9)
                    .expect("edge is regular")
                    == Some(false)
                && {
                    let [a, b] = e
                        .ends()
                        .map(|v| part.vertex(v).expect("an edge end exists").point_local());
                    a.z != b.z
                }
        })
        .map(|(e, _)| e)
        .expect("the cylinder meets the web");
    let (round, record) = edit_fork(&part, |target| golf_ops::fillet_cut(target, &[edge], 1.))
        .expect("the concave cylinder and plane blend");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.faces().count(), round.edges().count()), (7, 15));
    let blend_faces = record
        .sources
        .iter()
        .filter_map(|(entity, source)| match (entity, source.key) {
            (Entity::Face(f), Entity::Edge(e)) if e == edge => Some(*f),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(blend_faces.len(), 1);
    let blend = round
        .face(blend_faces[0])
        .expect("the blend face exists")
        .surface_local();
    assert!(matches!(*blend.as_geometry(), Surface::Cylinder(ref c) if c.radius() == 1.));
    assert!(
        record
            .sources
            .iter()
            .all(|(_, source)| source.part == record.input)
    );
    let centre = Point3::new(27_f64.sqrt(), 3., 0.);
    let q = Point3::new(5. * centre.x / 6., 2.5, 0.);
    let p = Point3::new(21_f64.sqrt(), 2., 0.);
    let r = Point3::new(centre.x, 2., 0.);
    let cross = |a: Point3, b: Point3| a.x * b.y - a.y * b.x;
    let area = (cross(p, r) + cross(centre, q - (r - Point3::ZERO)) - PI / 3.
        + 25. * (golf_spaces::real::atan2(p.y, p.x) - PI / 6.))
        / 2.;
    let before = part
        .mass_properties()
        .expect("the original has a domain")
        .volume;
    let after = round
        .mass_properties()
        .expect("the blend has a domain")
        .volume;
    assert!(
        (after - before - 4. * area).abs() <= VOLUME_ROUNDING,
        "added {}, expected {}",
        after - before,
        4. * area
    );
    let (again, repeated) = edit_fork(&part, |target| golf_ops::fillet_cut(target, &[edge], 1.))
        .expect("the same input rounds again");
    assert!(
        repeated
            .sources
            .iter()
            .all(|(_, source)| source.part == repeated.input)
    );
    let sources = |report: &golf_core::part::OperationRecord| {
        report
            .sources
            .iter()
            .map(|&(entity, source)| (entity, source.key))
            .collect::<Vec<_>>()
    };
    assert_eq!(sources(&record), sources(&repeated));
    assert_eq!(
        round.edges().map(|(e, _)| e).collect::<Vec<_>>(),
        again.edges().map(|(e, _)| e).collect::<Vec<_>>()
    );
    let mesh = golf_core::body_mesh::mesh(&round, &Tolerance::new(0.05, 0.3), UvSource::Pcurve)
        .expect("the rounded part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

fn quarter_boss() -> Part {
    let plate = golf_ops::cuboid(10., 10., 2.)
        .expect("the plate is valid")
        .0;
    let mut boss = golf_ops::cylinder(5., 6.).expect("the boss is valid").0;
    let quarter = golf_ops::cuboid(10., 10., 6.)
        .expect("the clipping box is valid")
        .0;
    golf_ops::boolean(&mut boss, &quarter, golf_ops::BooleanOp::Common)
        .expect("the boss is quartered");
    let mut part = plate;
    golf_ops::boolean(&mut part, &boss, golf_ops::BooleanOp::Fuse).expect("the boss joins");
    part
}

#[test]
fn a_concave_quarter_circle_adds_a_torus_clipped_to_both_end_planes() {
    let part = quarter_boss();
    let edge = part
        .edges()
        .find(|(e, _)| {
            part.edge(*e)
                .expect("edge has faces")
                .sharp_at_middle(1e-9)
                .expect("edge is regular")
                == Some(false)
        })
        .map(|(e, _)| e)
        .expect("the boss has a concave root");
    let (round, record) = edit_fork(&part, |target| golf_ops::fillet_cut(target, &[edge], 1.))
        .expect("the partial root circle rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    let before = part
        .mass_properties()
        .expect("the original has a domain")
        .volume;
    let after = round
        .mass_properties()
        .expect("the round has a domain")
        .volume;
    let added = PI / 2. * (6. * (1. - PI / 4.) - 1. / 6.);
    assert!(
        (after - before - added).abs() <= VOLUME_ROUNDING,
        "added {}, expected {added}",
        after - before
    );
    assert!(
        record
            .sources
            .iter()
            .all(|(_, source)| source.part == record.input)
    );
    let (again, repeated) = edit_fork(&part, |target| golf_ops::fillet_cut(target, &[edge], 1.))
        .expect("the same input rounds again");
    assert!(
        repeated
            .sources
            .iter()
            .all(|(_, source)| source.part == repeated.input)
    );
    let sources = |report: &golf_core::part::OperationRecord| {
        report
            .sources
            .iter()
            .map(|&(entity, source)| (entity, source.key))
            .collect::<Vec<_>>()
    };
    assert_eq!(sources(&record), sources(&repeated));
    assert_eq!(
        round.edges().map(|(e, _)| e).collect::<Vec<_>>(),
        again.edges().map(|(e, _)| e).collect::<Vec<_>>()
    );
    let mesh = golf_core::body_mesh::mesh(&round, &Tolerance::new(0.05, 0.3), UvSource::Pcurve)
        .expect("the rounded part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

fn concave_upright(part: &Part) -> golf_core::part::EdgeKey {
    part.edges()
        .find(|(e, rec)| {
            let p = rec.curve_local().point(rec.range().0);
            p.y > 0.
                && part
                    .edge(*e)
                    .expect("edge has faces")
                    .sharp_at_middle(1e-9)
                    .expect("edge is regular")
                    == Some(false)
        })
        .map(|(e, _)| e)
        .expect("the part has a concave edge")
}

#[test]
fn an_additive_blend_preserves_a_separate_wall_body() {
    let mut part = webbed_cylinder();
    let wall = common::placed(
        &golf_ops::cuboid(0.05, 0.1, 4.)
            .expect("the wall is valid")
            .0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(4.45, 2.3, 0.)),
    );
    golf_ops::boolean(&mut part, &wall, golf_ops::BooleanOp::Fuse).expect("the wall is disjoint");
    let edge = concave_upright(&part);
    let owner = part
        .edge_shells(edge)
        .expect("selected edge")
        .iter()
        .copied()
        .collect_array()
        .map(|[s]| part.shell_body(s).expect("owner").expect("owned"))
        .expect("one shell");
    let wall = part
        .bodies()
        .find(|(key, _)| *key != owner)
        .expect("separate wall")
        .0;
    let original = part.snapshot().expect("two solid bodies");
    golf_ops::fillet_cut(&mut part, &[edge], 1.).expect("blend the selected solid");
    assert!(std::ptr::eq(
        part.body(wall).expect("wall retained"),
        original.body(wall).expect("original wall")
    ));
    assert_eq!(part.bodies().count(), 2);
}

#[test]
fn an_additive_blend_too_large_for_its_faces_is_refused() {
    let part = webbed_cylinder();
    let edge = concave_upright(&part);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet_cut(target, &[edge], 10.)).map(|_| ()),
        Err(golf_ops::OpError::Unsupported(
            "a blend too large for its faces"
        ))
    );
}

#[test]
fn a_long_concave_arc_whose_end_plane_crosses_its_interior_is_refused() {
    let mut part = common::placed(
        &golf_ops::cuboid(20., 20., 2.)
            .expect("the plate is valid")
            .0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(-10., -10., 0.)),
    );
    let boss = golf_ops::cylinder(5., 6.).expect("the boss is valid").0;
    let rib = common::placed(
        &golf_ops::cuboid(8., 2., 6.).expect("the rib is valid").0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(0., -1., 0.)),
    );
    golf_ops::boolean(&mut part, &boss, golf_ops::BooleanOp::Fuse).expect("the boss joins");
    golf_ops::boolean(&mut part, &rib, golf_ops::BooleanOp::Fuse).expect("the rib joins");
    let edge =
        part.edges()
            .find(|(e, rec)| {
                rec.curve_local().as_free().is_some_and(|(c, _)| {
                    matches!(c.as_ref(), golf_core::geometry::Curve::Circle(_))
                }) && part
                    .edge(*e)
                    .expect("edge has faces")
                    .sharp_at_middle(1e-9)
                    .expect("edge is regular")
                    == Some(false)
            })
            .map(|(e, _)| e)
            .expect("the root is a concave arc");
    assert!(matches!(
        edit_fork(&part, |target| golf_ops::fillet_cut(target, &[edge], 1.)),
        Err(golf_ops::OpError::Unsupported(
            "a concave blend whose end plane crosses its arc"
        ))
    ));
}

#[test]
fn a_concave_arc_adds_a_torus_ending_on_an_oblique_plane() {
    let mut part = quarter_boss();
    let clip = common::placed(
        &golf_ops::cuboid(10., 10., 6.)
            .expect("the clipping box is valid")
            .0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(1., 0., 0.)),
    );
    golf_ops::boolean(&mut part, &clip, golf_ops::BooleanOp::Common)
        .expect("the boss and plate are clipped");
    let edge = part
        .edges()
        .find(|(e, _)| {
            part.edge(*e)
                .expect("edge has faces")
                .sharp_at_middle(1e-9)
                .expect("edge is regular")
                == Some(false)
        })
        .map(|(e, _)| e)
        .expect("the boss has a concave root");
    let (round, record) = edit_fork(&part, |target| golf_ops::fillet_cut(target, &[edge], 1.))
        .expect("the root rounds into its oblique end plane");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!(
        round
            .faces()
            .filter(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Torus(_)))
            .count(),
        1
    );
    assert_eq!(
        record
            .sources
            .iter()
            .filter(|(e, source)| matches!(e, Entity::Face(_)) && source.key == Entity::Edge(edge))
            .count(),
        1
    );
    assert!(
        record
            .sources
            .iter()
            .all(|(_, source)| source.part == record.input)
    );
    let mesh = golf_core::body_mesh::mesh(&round, &Tolerance::new(0.05, 0.3), UvSource::Pcurve)
        .expect("the rounded part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

#[test]
fn concave_tools_meeting_at_a_vertex_are_refused() {
    let mut part = webbed_cylinder();
    let plate = common::placed(
        &golf_ops::cuboid(20., 20., 1.)
            .expect("the plate is valid")
            .0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(-10., -10., 0.)),
    );
    golf_ops::boolean(&mut part, &plate, golf_ops::BooleanOp::Fuse)
        .expect("the web joins the plate");
    let line = part
        .edges()
        .find(|(e, rec)| {
            let [a, b] = rec
                .ends()
                .map(|v| part.vertex(v).expect("the edge end exists").point_local());
            a.z != b.z
                && a.y > 0.
                && part
                    .edge(*e)
                    .expect("edge has faces")
                    .sharp_at_middle(1e-9)
                    .expect("edge is regular")
                    == Some(false)
        })
        .map(|(e, _)| e)
        .expect("the web has a concave upright");
    let arc = part
        .edge(line)
        .expect("the line exists")
        .ends()
        .into_iter()
        .flat_map(|v| {
            part.vertex_edges(v)
                .expect("the vertex belongs to the part")
                .iter()
                .copied()
        })
        .find(|e| {
            part.edge(*e)
                .expect("the neighbour exists")
                .curve_local()
                .as_free()
                .is_some_and(|(c, _)| matches!(c.as_ref(), golf_core::geometry::Curve::Circle(_)))
                && part
                    .edge(*e)
                    .expect("edge has faces")
                    .sharp_at_middle(1e-9)
                    .expect("edge is regular")
                    == Some(false)
        })
        .expect("the root arc meets the web");
    assert!(matches!(
        edit_fork(&part, |target| golf_ops::fillet_cut(
            target,
            &[line, arc],
            1.
        )),
        Err(golf_ops::OpError::Unsupported(
            "concave blends meeting at a vertex"
        ))
    ));
}
