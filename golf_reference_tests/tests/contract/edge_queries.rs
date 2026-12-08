/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

/// Rounding allowance for integration of a unit straight edge.
const ROUNDING: f64 = 1e-12;

#[test]
fn retained_edge_queries_need_descendants_without_retaining_composition() {
    let owner = Arc::new(cube());
    let weak = Arc::downgrade(&owner);
    let key = owner.edges().next().expect("the cube has edges").0;
    let record = owner.edge_handle(key).expect("the edge exists").pointer;
    let ends = record.end_points_local();
    let expected_midpoint = (ends[0] + ends[1]) / 2.;
    let view = golf::geometry::EdgeHandle::new(key, record.clone());
    drop(owner);
    assert!(weak.upgrade().is_none());
    assert!((record.length() - 1.).abs() <= ROUNDING);
    assert_eq!(record.centre_local(), expected_midpoint);
    assert_eq!(record.vertex_keys().count(), 2);
    assert_eq!(
        record.shape(1e-9, 1e-6),
        (golf::geometry::CurveKind::Line, None)
    );
    assert_eq!(record.axis_local(1e-9, 1e-6), Ok(None));
    assert_eq!(view.bounds_uncached_local(), record.bounds_uncached_local());
    assert_eq!(view.length(), record.length());
    assert_eq!(view.point_at_share_local(0.5), expected_midpoint);
    assert_eq!(
        view.tangent_at_share_local(0.5),
        record.tangent_at_share_local(0.5)
    );
}

#[test]
fn edge_records_evaluate_loaded_children_without_context() {
    const EDGE_ROUNDING: f64 = 4. * f64::EPSILON;
    let part = cube();
    let key = part.edges().next().expect("the cube has an edge").0;
    let edge = part.edge_handle(key).expect("the edge is registered");
    let record = &*edge;
    assert!(!record.is_closed());
    let [start, end] = record.ends();
    assert_eq!(record.other_end(start), Some(end));
    assert_eq!(record.other_end(end), Some(start));
    assert_eq!(record.other_end(VertexKey::default()), None);
    let endpoints = record.end_points_local();
    assert!(
        endpoints
            .iter()
            .zip(record.vertex_positions_local())
            .all(|(actual, expected)| (*actual - expected).length() <= EDGE_ROUNDING)
    );
    assert_eq!(
        record.curve_local().point(record.range.0),
        record.end_points_local()[0]
    );
    let [a, b] = record.vertex_positions_local();
    let midpoint = golf::geometry::Umm((record.range.0.0 + record.range.1.0) / 2.);
    assert!((record.curve_local().point(midpoint) - (a + (b - a) / 2.)).length() <= EDGE_ROUNDING);
    assert!(
        (record.curve_local().tangent(midpoint) - (b - a) / (record.range.1.0 - record.range.0.0))
            .length()
            <= EDGE_ROUNDING
    );
    let mut closed = record.clone();
    closed.update(|inputs| inputs.ends[1] = inputs.ends[0].clone());
    assert!(closed.is_closed());
    assert_eq!(closed.other_end(start), Some(start));
}
