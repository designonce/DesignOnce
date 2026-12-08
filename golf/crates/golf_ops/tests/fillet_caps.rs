/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The fillets part of the contract in CONTRACT.md.

mod common;

use core::f64::consts::FRAC_PI_2;

use golf_core::body_mesh::UvSource;
use golf_core::geometry::Curve;
use golf_core::geometry::Surface;
use golf_core::mesh::Tolerance;
use golf_core::part::Entity;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::BooleanOp;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;

/// The angular tolerance used to recognize tangency along a blend.
const TANGENT: f64 = 1e-9;

fn capped_l(operation: BooleanOp, radius: f64, centre_y: f64, centre_z: f64) -> Part {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(0., 0.),
        Point2::new(10., 0.),
        Point2::new(10., 4.),
        Point2::new(4., 4.),
        Point2::new(4., 10.),
        Point2::new(0., 10.),
    ]);
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("a closed L"))
        .pop()
        .expect("the L bounds a region");
    let mut part = golf_ops::extrude(&region, &Isometry3::IDENTITY, 20.)
        .expect("the L extrudes")
        .0;
    let cylinder = common::placed(
        &golf_ops::cylinder(radius, 14.)
            .expect("the cap cylinder is valid")
            .0,
        &Isometry3::from_parts(
            Vector3::new(-2., centre_y, centre_z),
            Rotation3::from_axis_angle(Vector3::Y, FRAC_PI_2),
        ),
    );
    golf_ops::boolean(&mut part, &cylinder, operation).expect("the cylinder trims the L");
    part
}

fn check_capped_blend(mut round: Part, caps: usize, cap_radius: f64, topology: (usize, usize)) {
    let part = round.snapshot().expect("complete part snapshot");
    let selected = part
        .edges()
        .filter(|(_, e)| {
            e.curve_local()
                .as_free()
                .is_some_and(|(curve, _)| matches!(curve.as_ref(), Curve::Line(_)))
                && e.ends().iter().all(|&v| {
                    let p = part.vertex(v).expect("an edge endpoint").point_local();
                    p.x == 4. && p.y == 4.
                })
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    assert_eq!(selected.len(), 1);
    let old_caps = part
        .faces()
        .filter(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Cylinder(_)))
        .map(|(f, rec)| (f, rec.surface_local()))
        .collect::<Vec<_>>();
    assert_eq!(old_caps.len(), caps);
    let record = golf_ops::fillet_cut(&mut round, &selected, 1.)
        .expect("the inner edge rounds against curved caps");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.faces().count(), round.edges().count()), topology);
    assert!(round.edge(selected[0]).is_err());
    assert!(record.removed.contains(&Entity::Edge(selected[0])));
    let made = record
        .sources
        .iter()
        .filter_map(|&(entity, source)| match entity {
            Entity::Face(face) if source.key == Entity::Edge(selected[0]) => {
                assert_eq!(source.part, part.key());
                Some(face)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(made.len(), 1);
    let blend = round.face(made[0]).expect("the blend face exists");
    assert!(
        matches!(*blend.surface_local().as_geometry(), Surface::Cylinder(ref c) if c.radius() == 1.)
    );
    let tangencies = blend
        .loops()
        .iter()
        .flatten()
        .filter(|c| {
            round
                .edge_faces(c.edge_key())
                .expect("the edge belongs to the result")
                .iter()
                .any(|&f| {
                    let surface = round.face(f).expect("an adjacent face").surface_local();
                    matches!(*surface.as_geometry(), Surface::Plane(_))
                        && (surface.isometry.rotation() * Vector3::Z).z.abs() <= TANGENT
                })
        })
        .map(|c| {
            round
                .edge(c.edge_key())
                .expect("the blend edge has two faces")
                .smooth_at_middle(TANGENT)
                .expect("the blend edge is regular")
        })
        .collect::<Vec<_>>();
    assert_eq!(tangencies, [true, true]);
    for (old, surface) in old_caps {
        assert!(
            matches!(*surface.as_geometry(), Surface::Cylinder(ref c) if c.radius() == cap_radius)
        );
        let retained = record
            .sources
            .iter()
            .filter_map(|&(entity, source)| match entity {
                Entity::Face(face)
                    if source.part == part.key() && source.key == Entity::Face(old) =>
                {
                    Some(face)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(retained.len(), 1, "cap {old:?} retained as {retained:?}");
        assert!(
            round
                .face(retained[0])
                .expect("the cap remains")
                .surface_local()
                .same_geometry(&surface)
        );
    }
    assert!(
        record
            .sources
            .iter()
            .all(|(_, source)| source.part == part.key())
    );
    let mesh = golf_core::body_mesh::mesh(&round, &Tolerance::new(0.05, 0.3), UvSource::Pcurve)
        .expect("the rounded part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

#[test]
fn a_concave_line_rounds_to_caps_on_the_outside_of_a_cylinder() {
    check_capped_blend(capped_l(BooleanOp::Common, 8., 4., 10.), 2, 8., (9, 21));
}

#[test]
fn a_concave_line_rounds_to_a_cap_on_the_inside_of_a_cylinder() {
    check_capped_blend(capped_l(BooleanOp::Cut, 8., 4., 20.), 1, 8., (9, 21));
}

#[test]
fn a_cylindrical_cap_of_the_fillets_radius_keeps_its_own_source() {
    check_capped_blend(capped_l(BooleanOp::Common, 1., 4.5, 10.), 1, 1., (6, 10));
}
