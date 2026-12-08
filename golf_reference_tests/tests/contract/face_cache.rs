/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

#[test]
fn checked_face_handles_keep_domains_and_bound_results_outlive_the_part() {
    const CUBE_ROUNDING: f64 = 8. * f64::EPSILON;
    let part = cube();
    let face = part.faces().next().expect("the cube has faces").0;
    let weak = Arc::downgrade(&part);
    let handle = part.face_handle(face).expect("the face exists");
    let cached = part.face(face).expect("the canonical face binds");
    {
        let attached = FaceQuery::attach(&handle, part.view()).expect("the root is canonical");
        assert_eq!(
            attached
                .neighbors()
                .expect("the composition is available")
                .len(),
            4
        );
    }
    let domain = cached.domain().expect("the retained descendants close");
    assert!(Arc::ptr_eq(
        &domain,
        &cached.domain().expect("the installed result is kept")
    ));
    assert!(Arc::ptr_eq(
        &domain,
        cached
            .prepared()
            .expect("the part keeps the face's prepared values")
            .domain()
            .expect("the cube face's domain closes")
    ));
    let bound = cached.bound_domain().expect("the retained handles bind");
    let area = cached.area();
    drop(part);
    assert!(weak.upgrade().is_none());
    assert_eq!(bound.bindings.edges.len(), 4);
    assert_eq!(bound.bindings.vertices.len(), 4);
    bound.bindings.edges.keys().for_each(|&id| {
        let edge = bound.edge(id).expect("the boundary is retained");
        assert!(
            edge.end_points_local()
                .into_iter()
                .zip(edge.vertex_positions_local())
                .all(|(curve, vertex)| (curve - vertex).length() <= CUBE_ROUNDING)
        );
    });
    assert_eq!(handle.uncached().area(), area);
    let weak_record = Arc::downgrade(&handle.pointer);
    drop(handle);
    assert!(weak_record.upgrade().is_none());
    assert!(matches!(
        domain.as_ref(),
        golf::geometry::FaceDomain::Parametric(_)
    ));
}

#[test]
fn retained_domains_survive_record_updates_and_failed_callbacks() {
    let part = cube();
    let face = part.faces().next().expect("the cube has faces").0;
    let handle = part.face_handle(face).expect("the face exists");
    let original = &*handle;
    let source = original.uncached();
    let domain = source.domain().expect("the original domain closes");
    let parameters = domain
        .parametric()
        .expect("the cube is parametric")
        .domain
        .parameter_box();
    let mut changed = original.clone();
    changed.update(|inputs| inputs.loops.clear());
    assert!(matches!(
        changed.uncached().domain(),
        Err(golf::geometry::DomainError::NoOuterLoop)
    ));
    assert_eq!(
        domain
            .parametric()
            .expect("the retained domain stays usable")
            .domain
            .parameter_box(),
        parameters
    );
    let mut failed = original.clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        failed.update(|inputs| {
            inputs.loops.clear();
            panic!("the edit callback fails");
        });
    }));
    assert!(result.is_err());
    assert_eq!(failed.edges_uncached(), original.edges_uncached());
    let query = failed.uncached();
    assert_eq!(query.area(), source.area());
    assert_eq!(
        query
            .domain()
            .expect("the original inputs remain")
            .parametric()
            .expect("the cube remains parametric")
            .domain
            .parameter_box(),
        parameters
    );
}
