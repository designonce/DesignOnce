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

#[test]
fn editing_raw_edge_inputs_keeps_retained_geometry_and_completed_plans_independent() {
    let part = cube();
    let key = part.edges().next().expect("the cube has an edge").0;
    let retained = part.edge(key).expect("the edge attaches");
    let held = part
        .edge_parameters(key)
        .expect("the edge has its parameter cell")
        .get_or_init(|| 7_u32)
        .expect("valid context")
        .expect("typed plan");
    let original_range = retained.range;
    let mut changed = (*retained).clone();
    changed.update(|inputs| inputs.range.1 = inputs.range.0);
    assert_eq!(changed.range, (original_range.0, original_range.0));
    assert_eq!(retained.range, original_range);
    assert!(Arc::ptr_eq(
        &held,
        &part
            .edge_parameters(key)
            .expect("the edge has its parameter cell")
            .get::<u32>()
            .expect("valid context")
            .expect("retained plan")
    ));
}

#[test]
fn a_failed_edge_input_update_keeps_the_original_inputs_and_completed_plan() {
    let part = cube();
    let key = part.edges().next().expect("the cube has an edge").0;
    let retained = part.edge(key).expect("the edge attaches");
    let original_range = retained.range;
    let mut changed = (*retained).clone();
    let held = part
        .edge_parameters(key)
        .expect("the edge has its parameter cell")
        .get_or_init(|| 7_u32)
        .expect("valid context")
        .expect("typed plan");
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        changed.update(|inputs| {
            inputs.range.1 = inputs.range.0;
            panic!("the edit callback fails");
        });
    }));
    assert!(failed.is_err());
    assert_eq!(changed.range, original_range);
    assert!(Arc::ptr_eq(
        &held,
        &part
            .edge_parameters(key)
            .expect("the edge has its parameter cell")
            .get::<u32>()
            .expect("valid context")
            .expect("retained plan")
    ));
}

#[test]
fn cached_edge_handles_share_completed_plans_and_retained_results_survive_eviction() {
    for warm_before in [false, true] {
        let mut part = cube();
        let key = part.edges().next().expect("the cube has an edge").0;
        let retained = part.edge(key).expect("the edge attaches");
        let cloned = part.edge(key).expect("the same edge attaches");
        if warm_before {
            part.edge_parameters(key)
                .expect("the edge has its parameter cell")
                .get_or_init(|| vec![0_f64, 1.])
                .expect("valid context")
                .expect("typed plan");
        }
        for edge in [&retained, &cloned] {
            assert_eq!(
                part.edge_parameters(key)
                    .expect("the edge has its parameter cell")
                    .is_set(),
                Ok(warm_before)
            );
            assert_eq!(edge.end_points_local(), retained.end_points_local());
        }
        let held = part
            .edge_parameters(key)
            .expect("the edge has its parameter cell")
            .get_or_init(|| vec![0_f64, 1.])
            .expect("valid context")
            .expect("late plan");
        assert!(Arc::ptr_eq(
            &held,
            &part
                .edge_parameters(key)
                .expect("the edge has its parameter cell")
                .get::<Vec<f64>>()
                .expect("valid context")
                .expect("shared plan")
        ));
        let faces = part.faces().map(|(face, _)| face).collect::<Vec<_>>();
        let key_before_release = part.key();
        let record = retained.handle().pointer;
        Arc::get_mut(&mut part)
            .expect("unique cube")
            .release(golf::part::Kept::EdgePoints, &faces)
            .expect("cache eviction");
        assert_eq!(part.key(), key_before_release);
        assert_eq!(
            part.edge_parameters(key)
                .expect("the edge has its parameter cell")
                .is_set(),
            Ok(false)
        );
        assert!(Arc::ptr_eq(
            &record,
            &part.edge_handle(key).expect("current edge").pointer
        ));
        let late = part
            .edge_parameters(key)
            .expect("the edge has its parameter cell")
            .get_or_init(|| vec![2_f64, 3.])
            .expect("retained context remains valid")
            .expect("new plan");
        drop(part);
        assert_eq!(*held, vec![0., 1.]);
        assert_eq!(*late, vec![2., 3.]);
        assert!(!Arc::ptr_eq(&held, &late));
    }
}
