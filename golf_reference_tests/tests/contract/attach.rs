/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

#[test]
fn attachment_rejects_sibling_edits_with_identical_keys() {
    let part = cube();
    let face = part.faces().next().expect("the cube has a face").0;
    let vertex = part.face(face).expect("the face exists").loops()[0][0]
        .edge
        .pointer
        .ends[0]
        .key;
    let [left, right] = [1e-4, 2e-4].map(|tolerance| {
        let (mut target, _) = part.fork().expect("independent branch");
        let (_, changes) = target
            .edit(|operation| {
                let mut batch = operation.batch()?;
                let vertex = batch.vertex(vertex)?;
                batch.raise_vertex_tolerance(vertex, tolerance, golf::part::Reason::Gap)?;
                batch.materialize()?;
                Ok::<_, golf::part::OperationError>(())
            })
            .expect("the sibling tolerance edit accepts");
        (target, changes)
    });
    let left_face = left
        .1
        .face(face)
        .expect("the left map is valid")
        .expect("the face remains");
    let right_face = right
        .1
        .face(face)
        .expect("the right map is valid")
        .expect("the face remains");
    assert_eq!(left_face, right_face);
    assert_ne!(left.0.key(), right.0.key());
    assert!(matches!(
        FaceQuery::attach(&left.0.face_handle(left_face).expect("the left record exists"), right.0.view()),
        Err(AccessError::MismatchedRecord(Entity::Face(key))) if key == left_face
    ));
    assert!(
        FaceQuery::attach(
            &right
                .0
                .face_handle(right_face)
                .expect("the right record exists"),
            right.0.view()
        )
        .is_ok_and(|view| view.key() == Ok(right_face))
    );
}

#[test]
fn attachment_checks_canonical_records_even_when_stores_share_keys() {
    let part = cube();
    let other = cube();
    let edge = part.edges().next().expect("the cube has an edge").0;
    let face = part.faces().next().expect("the cube has a face").0;
    let vertex = part.vertices().next().expect("the cube has a vertex").0;
    assert_eq!(other.edges().next().map(|(key, _)| key), Some(edge));
    assert_eq!(other.faces().next().map(|(key, _)| key), Some(face));
    assert_eq!(other.vertices().next().map(|(key, _)| key), Some(vertex));
    assert!(matches!(
        EdgeQuery::attach(&part.edge_handle(edge).expect("the edge exists"), other.view()),
        Err(AccessError::MismatchedRecord(Entity::Edge(key))) if key == edge
    ));
    assert!(matches!(
        FaceQuery::attach(&part.face_handle(face).expect("the face exists"), other.view()),
        Err(AccessError::MismatchedRecord(Entity::Face(key))) if key == face
    ));
    assert!(matches!(
        golf::geometry::VertexQuery::attach(
            &part.vertex_handle(vertex).expect("the vertex exists"), other.view()),
        Err(AccessError::MismatchedRecord(Entity::Vertex(key))) if key == vertex
    ));
    let view = EdgeQuery::attach(
        &part.edge_handle(edge).expect("the edge exists"),
        part.view(),
    )
    .expect("the canonical record attaches");
    assert_eq!(view.incident_faces(), part.edge_faces(edge));
}

#[test]
fn a_retained_record_cannot_attach_to_an_edited_context() {
    let original = cube();
    let face = original.faces().next().expect("the cube has a face").0;
    let vertex = original.face(face).expect("the face exists").loops()[0][0]
        .edge
        .pointer
        .ends[0]
        .key;
    let mut edited = original.fork().expect("editable cube").0;
    let original = edited.snapshot().expect("complete snapshot");
    edited
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let vertex = batch.vertex(vertex)?;
            batch.raise_vertex_tolerance(vertex, 1e-4, golf::part::Reason::Gap)?;
            batch.materialize()?;
            Ok::<_, golf::part::OperationError>(())
        })
        .expect("the tolerance edit accepts");
    let edited = Arc::new(edited);
    assert!(matches!(
        FaceQuery::attach(&original.face_handle(face).expect("the old face exists"), edited.view()),
        Err(AccessError::Missing { part, entity: Entity::Face(key) }) if part == edited.key() && key == face
    ));
    let retained = FaceQuery::attach(
        &original.face_handle(face).expect("the face exists"),
        original.view(),
    )
    .expect("the old context still owns the old record");
    assert_eq!(
        retained.neighbors(),
        original
            .face(face)
            .expect("the original face is retained")
            .neighbors()
    );
}
