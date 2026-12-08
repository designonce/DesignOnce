/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::cell::Cell;
use std::sync::Arc;

use golf_core::part::OperationRecord;
use golf_core::part::Part;

use crate::BooleanOp;
use crate::OpError;

thread_local! {
    static COLD: Cell<Option<bool>> = const { Cell::new(None) };
    static READS: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn compare_caches() -> bool {
    COLD.get().is_some()
}

pub(super) fn read_snapshot(snapshot: Arc<Part>) -> Arc<Part> {
    let Some(cold) = COLD.get() else {
        return snapshot;
    };
    READS.set(READS.get() + 1);
    if cold {
        Arc::new(
            snapshot
                .snapshot()
                .expect("complete part snapshot")
                .with_empty_cache_for_test(),
        )
    } else {
        snapshot
    }
}

fn compare(source: &Part, run: impl Fn(&mut Part) -> Result<OperationRecord, OpError>) {
    let [warm, cold] = [false, true].map(|cold| {
        let (mut part, _) = source.fork().expect("fresh stream");
        READS.set(0);
        COLD.set(Some(cold));
        let report = run(&mut part).expect("operation succeeds");
        COLD.set(None);
        assert!(READS.get() > 0, "operation must take an internal snapshot");
        assert!(part.validate().is_empty());
        (part, report)
    });
    let (a, ra) = warm;
    let (b, rb) = cold;
    assert_eq!(ra.made, rb.made);
    assert_eq!(ra.changed, rb.changed);
    assert_eq!(ra.removed, rb.removed);
    assert!(a.entities().eq(b.entities()));
    assert!(
        a.vertices()
            .map(|(k, v)| (k, v.point_local()))
            .eq(b.vertices().map(|(k, v)| (k, v.point_local())))
    );
    assert_eq!(a.bounds(), b.bounds());
    assert_eq!(a.mass_properties(), b.mass_properties());
    for (f, ar) in a.faces() {
        let br = b.face_record(f).expect("same face");
        assert_eq!(ar.surface_key(), br.surface_key());
        let loops = |face: &golf_core::part::Face| {
            face.loops()
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|c| (c.edge_key(), c.reversed))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(loops(ar), loops(br));
        assert_eq!(
            a.face(f).expect("face").domain_report(),
            b.face(f).expect("face").domain_report()
        );
    }
}

#[test]
fn a_warm_or_cold_internal_snapshot_gives_the_same_boolean() {
    let plate = crate::cuboid(12., 12., 4.).expect("plate").0;
    let tool = {
        let mut target = crate::cylinder(1., 10.).expect("pin").0;
        target
            .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(5., 5., -2.)))
            .expect("place pin");
        target
    };
    compare(&plate, |part| crate::boolean(part, &tool, BooleanOp::Cut));
}

#[test]
fn a_warm_or_cold_internal_snapshot_gives_the_same_fillet() {
    let cube = crate::cuboid(10., 10., 10.).expect("cube").0;
    let edge = cube.edges().next().expect("edge").0;
    compare(&cube, |part| crate::fillet(part, &[edge], 0.25));
}

#[test]
fn a_warm_or_cold_internal_snapshot_gives_the_same_replane_and_resurface() {
    let cube = crate::cuboid(10., 10., 10.).expect("cube").0;
    let cylinder = crate::cylinder(5., 10.).expect("cylinder").0;
    for source in [cube, cylinder] {
        compare(&source, |part| crate::offset(part, -0.5));
    }
}

fn edge_face_address(
    operation: &golf_core::part::Operation,
    edge: golf_core::part::EdgeKey,
) -> usize {
    let part = operation.part().expect("the operation's part");
    let faces = part.edge_faces(edge).expect("the edge's faces");
    std::ptr::from_ref(faces.iter().next().expect("a face of the edge")) as usize
}

#[test]
fn staging_a_batch_preserves_an_untouched_edge_face_index_entry() {
    let cube = crate::cuboid(10., 10., 10.).expect("cube").0;
    let edge = cube.edges().next().expect("edge").0;
    let mut operation = golf_core::part::Operation::new(cube).expect("edit the cube");
    let before = edge_face_address(&operation, edge);
    let ((), _) = crate::stage(&mut operation, |batch, part| {
        assert!(part.edge_faces(edge).is_ok());
        batch.add_vertex(
            golf_spaces::Point3::new(20., 0., 0.),
            golf_core::part::BASE_TOLERANCE,
        )?;
        Ok(())
    })
    .expect("an unrelated vertex is added");
    // A view kept alive through the install would make it copy the index, and move this entry.
    assert_eq!(edge_face_address(&operation, edge), before);
}

#[test]
fn a_warm_or_cold_internal_snapshot_gives_the_same_rim_fillet() {
    let cylinder = crate::cylinder(5., 10.).expect("cylinder").0;
    let rim = cylinder.edges().next().expect("a circle").0;
    compare(&cylinder, |part| crate::fillet(part, &[rim], 1.));
}

/// A 20 × 12 rectangle with its corners rounded to 3, extruded 5.
fn rounded_rectangle() -> Part {
    const JOIN: f64 = 1e-9;
    let p = golf_spaces::Point2::new;
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.polygon(&[p(-10., -6.), p(10., -6.), p(10., 6.), p(-10., 6.)]);
    let square = golf_sketch::regions(&golf_sketch::wires(&sketch, JOIN).expect("the lines join"));
    let rounded = golf_sketch::fillet_corners(&square, 3., JOIN)
        .expect("the corners round")
        .pop()
        .expect("one region");
    crate::extrude(&rounded, &golf_spaces::Isometry3::IDENTITY, 5.)
        .expect("it extrudes")
        .0
}

#[test]
fn a_warm_or_cold_internal_snapshot_gives_the_same_chain_fillet() {
    let part = rounded_rectangle();
    let top = part
        .edges()
        .filter(|(_, e)| {
            e.ends()
                .iter()
                .all(|&v| part.vertex(v).is_ok_and(|v| v.point_local().z == 5.))
        })
        .map(|(k, _)| k)
        .collect::<Vec<_>>();
    assert_eq!(top.len(), 8);
    compare(&part, |part| crate::fillet(part, &top, 1.));
}

#[test]
fn a_warm_or_cold_internal_snapshot_gives_the_same_boolean_that_turns_a_sphere() {
    let r = 2.5;
    // The sphere's poles are on z. The cylinder ends at the sphere's centre. Its rim passes
    // through both poles.
    let sphere = crate::sphere(r).expect("sphere").0;
    let mut cylinder = crate::cylinder(r, 20.).expect("cylinder").0;
    cylinder
        .edit(|op| {
            op.move_by(&golf_spaces::Isometry3::from_parts(
                golf_spaces::Vector3::new(-20., 0., 0.),
                golf_spaces::Rotation3::from_rotation_y(core::f64::consts::FRAC_PI_2),
            ))
        })
        .expect("lay the cylinder along x");
    compare(&sphere, |part| {
        let record = crate::boolean(part, &cylinder, BooleanOp::Fuse)?;
        // The contact probe and edit each turn the sphere. The build takes the third view.
        assert_eq!(READS.get(), 3);
        Ok(record)
    });
}
