/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

#[test]
fn prepared_domain_traversal_needs_only_its_retained_bindings() {
    let part = cube();
    let face = part.faces().next().expect("the cube has a face").0;
    let retained = part.face_handle(face).expect("the face exists");
    drop(part);
    let bound = retained
        .uncached()
        .bound_domain()
        .expect("the retained face closes");
    let weak_face = Arc::downgrade(&retained.pointer);
    drop(retained);
    assert!(weak_face.upgrade().is_none());
    assert_eq!(bound.bindings.edges.len(), 4);
    assert_eq!(bound.bindings.vertices.len(), 4);
    for (&id, handle) in &bound.bindings.edges {
        let edge = bound.edge(id).expect("the retained edge binds");
        assert!(std::ptr::eq(edge, &**handle));
        assert_eq!(edge.ends(), handle.ends());
    }
    for (&id, handle) in &bound.bindings.vertices {
        assert!(std::ptr::eq(
            bound.vertex(id).expect("the retained vertex binds"),
            &**handle
        ));
    }
}

/// Meshes every face of each owner of `part` at the owner's base tolerance, which keeps each
/// face's mesh and its edges' points.
fn warm(part: &Part) {
    for owner in part.owners() {
        let faces = part
            .owner_members(owner)
            .expect("the owner is the part's")
            .faces
            .into_iter()
            .collect::<Vec<_>>();
        let meshed = golf::mesh::mesh_faces(
            part,
            owner,
            &faces,
            &golf::mesh::base_tolerance(part, owner).expect("the owner has a size"),
            golf::mesh::UvSource::Pcurve,
        )
        .expect("the part can be read");
        assert_eq!(meshed.failed, Vec::new(), "the cube meshes");
    }
}

/// The points `part` keeps for the edge `key`.
fn kept_points(part: &Part, key: EdgeKey) -> Arc<golf::mesh::EdgePlan> {
    part.edge_plans(key)
        .expect("the edge has its plan entry")
        .kept()
        .expect("valid context")
        .base
        .expect("the edge's points are kept")
}

#[test]
fn editing_raw_edge_inputs_keeps_retained_geometry_and_completed_plans_independent() {
    let part = cube();
    let key = part.edges().next().expect("the cube has an edge").0;
    let retained = part.edge(key).expect("the edge attaches");
    warm(&part);
    let held = kept_points(&part, key);
    let original_range = retained.range;
    let mut changed = (*retained).clone();
    changed.update(|inputs| inputs.range.1 = inputs.range.0);
    assert_eq!(changed.range, (original_range.0, original_range.0));
    assert_eq!(retained.range, original_range);
    assert!(Arc::ptr_eq(&held, &kept_points(&part, key)));
}

#[test]
fn a_failed_edge_input_update_keeps_the_original_inputs_and_completed_plan() {
    let part = cube();
    let key = part.edges().next().expect("the cube has an edge").0;
    let retained = part.edge(key).expect("the edge attaches");
    let original_range = retained.range;
    let mut changed = (*retained).clone();
    warm(&part);
    let held = kept_points(&part, key);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        changed.update(|inputs| {
            inputs.range.1 = inputs.range.0;
            panic!("the edit callback fails");
        });
    }));
    assert!(failed.is_err());
    assert_eq!(changed.range, original_range);
    assert!(Arc::ptr_eq(&held, &kept_points(&part, key)));
}

#[test]
fn cached_edge_handles_share_completed_plans_and_retained_results_survive_eviction() {
    for warm_before in [false, true] {
        let mut part = cube();
        let key = part.edges().next().expect("the cube has an edge").0;
        let retained = part.edge(key).expect("the edge attaches");
        let cloned = part.edge(key).expect("the same edge attaches");
        if warm_before {
            warm(&part);
        }
        for edge in [&retained, &cloned] {
            assert_eq!(
                part.edge_plans(key)
                    .expect("the edge has its plan entry")
                    .kept()
                    .map(|kept| !kept.is_empty()),
                Ok(warm_before)
            );
            assert_eq!(edge.end_points_local(), retained.end_points_local());
        }
        warm(&part);
        let held = kept_points(&part, key);
        // Meshing again reads the kept points rather than planning the edge again.
        warm(&part);
        assert!(Arc::ptr_eq(&held, &kept_points(&part, key)));
        let faces = part.faces().map(|(face, _)| face).collect::<Vec<_>>();
        let key_before_release = part.key();
        let record = retained.handle().pointer;
        Arc::get_mut(&mut part)
            .expect("unique cube")
            .release(golf::part::Level::EdgePoints, &faces)
            .expect("cache eviction");
        assert_eq!(part.key(), key_before_release);
        assert_eq!(
            part.edge_plans(key)
                .expect("the edge has its plan entry")
                .kept()
                .map(|kept| !kept.is_empty()),
            Ok(false)
        );
        assert_eq!(Arc::strong_count(&held), 1);
        assert!(Arc::ptr_eq(
            &record,
            &part.edge_handle(key).expect("current edge").pointer
        ));
        warm(&part);
        let late = kept_points(&part, key);
        drop(part);
        assert!(!Arc::ptr_eq(&held, &late));
    }
}
