/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The edits part of the contract in src/part/CONTRACT.md.

#[path = "../part_contract/common.rs"]
pub mod common;

use std::sync::Arc;

use golf_core::geometry::AccessError;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Coedge;
use golf_core::part::Entity;
use golf_core::part::Level;
use golf_core::part::Operation;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_core::part::PartError;
use golf_core::part::Reason;
use golf_core::part::Source;
use golf_core::part::ToleranceChange;
use golf_core::part::VertexKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::common::AREA_ROUNDING;
use crate::common::ROUNDING;
use crate::common::assert_handles_match_tables;
use crate::common::corner;
use crate::common::cube;
use crate::common::line;
use crate::common::snapshot;
use crate::common::split_top;
use crate::common::vertex;

fn face_domain(part: &Part, f: golf_core::part::FaceKey) -> Arc<golf_core::part::FaceDomain> {
    part.face(f)
        .expect("the face exists")
        .domain()
        .expect("the face's domain closes")
}

fn area(part: &Part, f: golf_core::part::FaceKey) -> f64 {
    part.face(f)
        .expect("the face exists")
        .area()
        .expect("the face's domain closes")
}

#[test]
fn splitting_an_edge_keeps_the_invariants_and_records_what_it_did() {
    let (before, _) = cube();
    let live_before = before;
    let before = live_before.snapshot().expect("complete part snapshot");
    let e = before.edges().next().expect("the cube has edges").0;
    let faces = before
        .edge_faces(e)
        .expect("the edge exists")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let mut operation = Operation::new(live_before).expect("the part is current");
    let split = operation
        .split_edge(e, Umm(0.5))
        .expect("0.5 is inside the edge");
    let (part, changes, record) = operation
        .commit_with_report()
        .expect("the complete split accepts");
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.edges().count(), 13);
    for &face in &faces {
        let face = changes
            .face(face)
            .expect("the map is valid")
            .expect("the face remains");
        assert_eq!(
            part.face(face).expect("the face exists").loops()[0].len(),
            5
        );
    }
    assert_eq!(
        record.made,
        vec![Entity::Vertex(split.vertex), Entity::Edge(split.after)]
    );
    let shell = before.shells().next().expect("the cube has a shell").0;
    assert_eq!(
        record.changed,
        vec![
            Entity::Edge(split.before),
            Entity::Face(
                changes
                    .face(faces[0])
                    .expect("the map is valid")
                    .expect("the face remains")
            ),
            Entity::Face(
                changes
                    .face(faces[1])
                    .expect("the map is valid")
                    .expect("the face remains")
            ),
            Entity::Shell(
                changes
                    .shell(shell)
                    .expect("the map is valid")
                    .expect("the shell remains")
            ),
            Entity::Body(part.bodies().next().expect("cube body").0)
        ]
    );
    assert_eq!(record.removed, vec![]);
    for made in [Entity::Edge(split.after), Entity::Vertex(split.vertex)] {
        assert_eq!(
            record
                .sources
                .iter()
                .filter(|(entity, _)| *entity == made)
                .map(|(_, source)| *source)
                .collect::<Vec<_>>(),
            vec![Source {
                part: before.key(),
                key: Entity::Edge(e)
            }]
        );
    }
    assert_eq!(record.tolerances, vec![]);
    let point = part
        .vertex(split.vertex)
        .expect("the vertex exists")
        .point_local();
    assert!((point - Point3::new(0., 0.5, 0.)).length() <= ROUNDING);
}

#[test]
fn an_edge_split_and_joined_again_is_one_edge_on_its_curve() {
    let (before, _) = cube();
    let (e, rec) = before.edges().next().expect("the cube has edges");
    let (curve, range, ends) = (rec.owned_curve_local(), rec.range(), rec.ends());
    let faces = before
        .edge_faces(e)
        .expect("the edge exists")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let mut operation = Operation::new(before).expect("the part is current");
    let split = operation
        .split_edge(e, Umm(0.5))
        .expect("0.5 is inside the edge");
    let pcurves = faces
        .iter()
        .map(|&face| {
            let face = split
                .changes
                .face(face)
                .expect("the map is valid")
                .expect("the face remains");
            let record = operation
                .part()
                .expect("the candidate is queryable")
                .face(face)
                .expect("the face exists");
            let coedge = record.loops()[0]
                .iter()
                .find(|coedge| coedge.edge.key == split.before)
                .expect("the face uses the edge");
            (face, coedge.pcurve.clone())
        })
        .collect::<Vec<_>>();
    let joined = operation
        .join_edges(
            split.before,
            split.after,
            split.vertex,
            &curve,
            range,
            |face, _| {
                pcurves
                    .iter()
                    .find(|(key, _)| *key == face)
                    .and_then(|(_, pcurve)| pcurve.clone())
            },
        )
        .expect("only the pieces use their joint");
    let (part, changes, record) = operation
        .commit_with_report()
        .expect("the split and join accept together");
    assert_eq!(part.validate(), vec![]);
    assert_eq!((part.edges().count(), part.vertices().count()), (12, 8));
    assert_eq!(
        part.edge(joined.edge)
            .expect("the joined edge exists")
            .ends(),
        ends
    );
    assert_eq!(
        part.vertex(split.vertex).err(),
        Some(AccessError::Missing {
            part: part.key(),
            entity: Entity::Vertex(split.vertex)
        })
    );
    for face in faces {
        assert_eq!(
            part.face(
                changes
                    .face(face)
                    .expect("the map is valid")
                    .expect("the face remains")
            )
            .expect("the face exists")
            .loops()[0]
                .len(),
            4
        );
    }
    assert_eq!(record.made, vec![Entity::Edge(joined.edge)]);
    assert_eq!(record.removed, vec![Entity::Edge(e)]);
}

#[test]
fn a_face_split_along_a_new_edge_and_merged_again_is_whole() {
    let (mut part, faces) = cube();
    let split = split_top(&mut part, faces[1]);
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.faces().count(), 7);
    assert!((area(&part, split.kept) - 0.5).abs() <= AREA_ROUNDING);
    assert!((area(&part, split.made) - 0.5).abs() <= AREA_ROUNDING);
    let shell = part.shells().next().expect("the cube has a shell").0;
    let live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let mut operation = Operation::new(live_part).expect("the split part is current");
    let merged = operation
        .merge_faces(split.kept, split.made)
        .expect("the halves share a surface");
    let replacement = merged
        .changes
        .shell(shell)
        .expect("the merge mapping is valid")
        .expect("the containing shell survives");
    assert_eq!(replacement.index(), shell.index());
    assert_eq!(replacement.version(), shell.version() + 2);
    let (next, _, record) = operation.commit_with_report().expect("the merge accepts");
    assert_eq!(next.validate(), vec![]);
    assert_eq!(next.faces().count(), 6);
    assert_eq!(next.edges().count(), 12);
    assert!((area(&next, merged.face) - 1.).abs() <= AREA_ROUNDING);
    assert_eq!(record.removed.len(), 2);
    assert_eq!(
        record.changed,
        vec![
            Entity::Face(merged.face),
            Entity::Shell(replacement),
            Entity::Body(next.shell_body(replacement).expect("shell").expect("owner"))
        ]
    );
    assert_eq!(
        record
            .sources
            .iter()
            .filter(|(entity, _)| *entity == Entity::Face(merged.face))
            .map(|(_, source)| *source)
            .collect::<Vec<_>>(),
        vec![
            Source {
                part: part.key(),
                key: Entity::Face(split.kept)
            },
            Source {
                part: part.key(),
                key: Entity::Face(split.made)
            }
        ]
    );
}

#[test]
fn a_merged_face_takes_the_larger_of_the_two_tolerances() {
    const RAISED: f64 = 1e-4;
    for raise_kept in [false, true] {
        let (mut part, faces) = cube();
        let split = split_top(&mut part, faces[1]);
        let mut operation = Operation::new(part).expect("the split part is current");
        let changes = common::raise(
            &mut operation,
            Entity::Face(if raise_kept { split.kept } else { split.made }),
            RAISED,
            Reason::Fit,
        )
        .expect("the tolerance is a length");
        let kept = changes
            .face(split.kept)
            .expect("the map is valid")
            .expect("the face remains");
        let made = changes
            .face(split.made)
            .expect("the map is valid")
            .expect("the face remains");
        let (raised, _) = operation.commit().expect("the tolerance edit accepts");
        let mut operation = Operation::new(raised).expect("the raised part is current");
        let merged = operation
            .merge_faces(kept, made)
            .expect("the halves share a surface");
        let (part, _, report) = operation.commit_with_report().expect("the merge accepts");
        assert_eq!(
            part.face(merged.face)
                .expect("the merged face exists")
                .tolerance(),
            RAISED
        );
        if raise_kept {
            assert_eq!(report.tolerances, vec![]);
        } else {
            assert_eq!(
                report.tolerances,
                vec![ToleranceChange {
                    target: Source {
                        part: part.key(),
                        key: Entity::Face(merged.face)
                    },
                    from: BASE_TOLERANCE,
                    to: RAISED,
                    reason: Some(Reason::Merge)
                }]
            );
        }
    }
}

#[test]
fn a_tolerance_marked_as_a_maximum_stays_one_when_raised_split_joined_or_merged() {
    const RAISED: f64 = 1e-5;
    let (part, faces) = cube();
    let (edge, record) = part.edges().next().expect("the cube has edges");
    let (curve, range) = (record.owned_curve_local(), record.range());
    let mut operation = Operation::new(part).expect("the part is current");
    let changes =
        common::mark_maximum(&mut operation, Entity::Edge(edge)).expect("the edge exists");
    let edge = changes
        .edge(edge)
        .expect("the map is valid")
        .expect("the edge remains");
    let changes = common::raise(&mut operation, Entity::Edge(edge), RAISED, Reason::Gap)
        .expect("the tolerance is a length");
    let edge = changes
        .edge(edge)
        .expect("the map is valid")
        .expect("the edge remains");
    let split = operation
        .split_edge(edge, Umm(0.5))
        .expect("0.5 is inside the edge");
    let marked = |part: &Part| {
        part.edges()
            .filter(|(_, record)| record.tolerance_is_maximum())
            .map(|(key, record)| (key, record.tolerance()))
            .collect::<Vec<_>>()
    };
    let mut expected = vec![(split.before, RAISED), (split.after, RAISED)];
    expected.sort_by_key(|(key, _)| *key);
    assert_eq!(
        marked(operation.part().expect("the candidate is queryable")),
        expected
    );
    let joined = operation
        .join_edges(
            split.before,
            split.after,
            split.vertex,
            &curve,
            range,
            |_, _| None,
        )
        .expect("only the pieces use their joint");
    let (mut part, changes) = operation.commit().expect("the edge edits accept");
    assert_eq!(marked(&part), [(joined.edge, RAISED)]);
    let top = changes
        .face(faces[1])
        .expect("the map is valid")
        .expect("the top remains");

    let (_, changes) = part
        .edit(|operation| common::mark_maximum(operation, Entity::Face(top)))
        .expect("the face mark accepts");
    let top = changes
        .face(top)
        .expect("the map is valid")
        .expect("the top remains");
    let split = split_top(&mut part, top);
    assert!(
        part.face(split.made)
            .expect("the new half exists")
            .tolerance_is_maximum()
    );
    let (mut part, faces) = cube();
    let split = split_top(&mut part, faces[1]);

    let (merged, _) = part
        .edit(|operation| {
            let changes = common::mark_maximum(operation, Entity::Face(split.made))?;
            let made = changes.face(split.made)?.expect("the marked half remains");
            operation.merge_faces(split.kept, made)
        })
        .expect("the marked half can merge");
    assert!(
        part.face(merged.face)
            .expect("the merged face exists")
            .tolerance_is_maximum()
    );
    assert_eq!(
        part.faces()
            .filter(|(_, record)| record.tolerance_is_maximum())
            .count(),
        1
    );
}

#[test]
fn a_face_merged_with_one_that_took_in_a_third_comes_from_both_the_part_had() {
    let (part, faces) = cube();
    let top = faces[1];
    let (a, b) = (vertex(&part, 5), vertex(&part, 6));
    let centre = Point3::new(0.5, 0.5, 1.);
    let side = |batch: &mut golf_core::part::Batch<'_>, from, to, ends| {
        let (curve, range) = line(from, to);
        batch.add_placed_edge(&curve, range, ends, BASE_TOLERANCE)
    };
    let mut operation = Operation::new(part).expect("the part is current");
    let mut batch = operation.batch().expect("the operation is editable");
    let c = batch
        .add_vertex(centre, BASE_TOLERANCE)
        .expect("the point is finite");
    let a_ref = batch.vertex(a).expect("the corner exists");
    let b_ref = batch.vertex(b).expect("the corner exists");
    let along = [
        side(&mut batch, corner(5), centre, [a_ref, c]).expect("the first side is valid"),
        side(&mut batch, centre, corner(6), [c, b_ref]).expect("the second side is valid"),
    ];
    let result = batch.materialize().expect("the sides have valid structure");
    let c = result.vertex(c).expect("the centre was installed");
    let along = along
        .into_iter()
        .map(|edge| Coedge::new(result.edge(edge).expect("the side was installed"), false))
        .collect();
    let half = operation
        .split_face(top, 0, [0, 2], along)
        .expect("the chain joins the corners");
    let part = operation.part().expect("the candidate is queryable");
    let ends = part.face(half.made).expect("the half exists").loops()[0]
        .iter()
        .map(|coedge| {
            let [start, end] = coedge.edge.ends();
            if coedge.reversed { start } else { end }
        })
        .collect::<Vec<_>>();
    let far = *ends
        .iter()
        .find(|&&key| key != a && key != b && key != c)
        .expect("the half has an original corner");
    let after = [c, far].map(|key| {
        ends.iter()
            .position(|&other| other == key)
            .expect("the loop passes each endpoint")
    });
    let point = part.vertex(far).expect("the corner exists").point_local();
    let mut batch = operation.batch().expect("the operation is editable");
    let ends = [
        batch.vertex(c).expect("the centre exists"),
        batch.vertex(far).expect("the corner exists"),
    ];
    let spoke = side(&mut batch, centre, point, ends).expect("the spoke is valid");
    let result = batch.materialize().expect("the spoke has valid structure");
    let spoke = result.edge(spoke).expect("the spoke was installed");
    let quarter = operation
        .split_face(half.made, 0, after, vec![Coedge::new(spoke, false)])
        .expect("the spoke joins the corners");
    let top = operation
        .report()
        .expect("the report is available")
        .revisions
        .face(top)
        .expect("the map is valid")
        .expect("the top remains");
    let (before, _) = operation.commit().expect("the three pieces accept");
    let live_before = before;
    let before = live_before.snapshot().expect("complete part snapshot");
    let shell = before.shells().next().expect("the cube has a shell").0;
    let mut operation = Operation::new(live_before).expect("the split part is current");
    let merged = operation
        .merge_faces(quarter.kept, quarter.made)
        .expect("the pieces share an edge and surface");
    let merged = operation
        .merge_faces(top, merged.face)
        .expect("the pieces share edges and surface");
    let (part, _, report) = operation.commit_with_report().expect("both merges accept");
    let replacement = report
        .revisions
        .shell(shell)
        .expect("the composed mapping is valid")
        .expect("the containing shell survives");
    assert_eq!(replacement.index(), shell.index());
    assert_eq!(replacement.version(), shell.version() + 4);
    assert_eq!(part.validate(), vec![]);
    let mut expected = [top, quarter.kept, quarter.made]
        .map(|face| Source {
            part: before.key(),
            key: Entity::Face(face),
        })
        .to_vec();
    expected.sort();
    assert_eq!(
        report
            .sources
            .iter()
            .filter(|(entity, _)| *entity == Entity::Face(merged.face))
            .map(|(_, source)| *source)
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn edges_joined_come_from_both_edges_the_part_had() {
    let (part, _) = cube();
    let (edge, record) = part.edges().next().expect("the cube has edges");
    let (curve, range) = (record.owned_curve_local(), record.range());
    let mut before = part;
    let (split, _) = before
        .edit(|operation| operation.split_edge(edge, Umm(0.5)))
        .expect("0.5 is inside the edge");
    let live_before = before;
    let before = live_before.snapshot().expect("complete part snapshot");
    let mut operation = Operation::new(live_before).expect("the split part is current");
    let joined = operation
        .join_edges(
            split.before,
            split.after,
            split.vertex,
            &curve,
            range,
            |_, _| None,
        )
        .expect("only the pieces use their joint");
    let (_, _, report) = operation.commit_with_report().expect("the join accepts");
    let mut expected = vec![
        Source {
            part: before.key(),
            key: Entity::Edge(split.before),
        },
        Source {
            part: before.key(),
            key: Entity::Edge(split.after),
        },
    ];
    expected.sort();
    assert_eq!(
        report
            .sources
            .iter()
            .filter(|(entity, _)| *entity == Entity::Edge(joined.edge))
            .map(|(_, source)| *source)
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn a_copy_kept_from_before_edits_gives_the_part_back_exactly_with_its_values() {
    let (mut part, faces) = cube();
    let before = snapshot(&part);
    let mark = part.snapshot().expect("complete part snapshot");
    let e = part.edges().next().expect("the cube has edges").0;
    let using = part
        .edge_faces(e)
        .expect("the edge exists")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let domains = using
        .iter()
        .map(|&face| face_domain(&mark, face))
        .collect::<Vec<_>>();
    let split = split_top(&mut part, faces[1]);
    let mut next = part;
    next.edit(|operation| {
        let edge = operation.split_edge(e, Umm(0.25))?;
        common::raise(operation, Entity::Edge(edge.before), 1e-3, Reason::Gap)?;
        let changes = operation.report()?.revisions;
        let top = changes.face(split.kept)?.expect("the top remains");
        let half = changes.face(split.made)?.expect("the half remains");
        operation.merge_faces(top, half)?;
        let changes = operation.report()?.revisions;
        let bottom = changes.face(faces[0])?.expect("the bottom remains");
        common::raise(operation, Entity::Face(bottom), 1e-5, Reason::Gap)?;
        let side = operation
            .report()?
            .revisions
            .face(faces[2])?
            .expect("the side remains");
        common::remove_face(operation, side)?;
        Ok::<_, OperationError>(())
    })
    .expect("the complete edit accepts");
    assert_ne!(snapshot(&next), before);
    part = mark;
    assert_eq!(snapshot(&part), before);
    for (&face, kept) in using.iter().zip(&domains) {
        assert!(Arc::ptr_eq(&face_domain(&part, face), kept));
    }
    assert_eq!(part.validate(), vec![]);
    let (fresh, _) = cube();
    for &face in &faces {
        assert_eq!(
            part.face(face).expect("the face exists").area(),
            fresh.face(face).expect("the fresh face exists").area()
        );
    }
}

#[test]
fn a_view_to_an_untouched_face_survives_a_published_edit() {
    let (before, faces) = cube();
    let (top, bottom) = (faces[1], faces[0]);
    let stream = before.key().index();
    let copy = before.snapshot().expect("complete part snapshot");
    let kept = copy.face(top).expect("the face exists");
    let edge = before.edges().next().expect("the cube has edges").0;
    let mut published = before;
    let before = published.snapshot().expect("complete part snapshot");
    let (_, changes) = published
        .edit(|operation| operation.split_edge(edge, Umm(0.5)))
        .expect("0.5 is inside the edge");
    assert_eq!(
        kept.area(),
        before.face(top).expect("the retained top exists").area()
    );
    assert_eq!(published.key().index(), stream);
    assert_eq!(published.face_record(top).map(|_| ()), Ok(()));
    assert_eq!(
        published.face_record(bottom).map(|_| ()),
        Err(AccessError::Missing {
            part: published.key(),
            entity: Entity::Face(bottom)
        })
    );
    assert_eq!(changes.face(top), Ok(Some(top)));
    let bottom = changes
        .face(bottom)
        .expect("the map is valid")
        .expect("the bottom remains");
    assert_eq!(published.face_record(bottom).map(|_| ()), Ok(()));
    let mut part = published;
    part.edit(|operation| -> Result<_, golf_core::part::OperationError> {
        common::remove_face(operation, bottom)?;
        Ok(())
    })
    .expect("the bottom and its memberships can be removed");
    assert_eq!(
        part.face_record(bottom).map(|_| ()),
        Err(AccessError::Missing {
            part: part.key(),
            entity: Entity::Face(bottom)
        })
    );
    let (other, _) = cube();
    assert_ne!(other.key().index(), stream);
}

#[test]
fn a_tolerance_only_rises_and_each_rise_is_recorded() {
    let (before, _) = cube();
    let edge = before.edges().next().expect("the cube has edges").0;
    let mut operation = Operation::new(before).expect("the part is current");
    let changes = common::raise(&mut operation, Entity::Edge(edge), 1e-5, Reason::Gap)
        .expect("the tolerance is a length");
    let edge = changes
        .edge(edge)
        .expect("the map is valid")
        .expect("the edge remains");
    let first_key = operation.part().expect("the candidate is queryable").key();
    common::raise(&mut operation, Entity::Edge(edge), 1e-6, Reason::Fit)
        .expect("a smaller bound changes nothing");
    let (part, _, report) = operation.commit_with_report().expect("the edit accepts");
    assert_eq!(
        report.tolerances,
        vec![ToleranceChange {
            target: Source {
                part: first_key,
                key: Entity::Edge(edge)
            },
            from: BASE_TOLERANCE,
            to: 1e-5,
            reason: Some(Reason::Gap)
        }]
    );
    assert_eq!(part.edge(edge).expect("the edge exists").tolerance(), 1e-5);
}

fn derive_all(
    part: &Part,
    faces: &[golf_core::part::FaceKey],
) -> Vec<Arc<golf_core::part::FaceDomain>> {
    for &f in faces {
        part.face_mesh(f)
            .expect("the face exists")
            .get_or_init(|| 1_u32)
            .expect("valid context")
            .expect("typed mesh");
    }
    for (key, _) in part.edges() {
        part.edge_parameters(key)
            .expect("the edge exists")
            .get_or_init(|| 2_u32)
            .expect("valid context")
            .expect("typed plan");
    }
    faces.iter().map(|&f| face_domain(part, f)).collect()
}

#[test]
fn editing_an_edge_replaces_the_domains_and_drops_the_meshes_of_its_faces_and_its_points() {
    let (before, faces) = cube();
    let domains = derive_all(&before, &faces);
    let edge = before.edges().next().expect("the cube has edges").0;
    let using = before
        .edge_faces(edge)
        .expect("the edge exists")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let mut part = before;
    let (split, changes) = part
        .edit(|operation| operation.split_edge(edge, Umm(0.5)))
        .expect("0.5 is inside the edge");
    for (face, domain) in faces.into_iter().zip(&domains) {
        let kept = !using.contains(&face);
        let face = changes
            .face(face)
            .expect("the map is valid")
            .expect("the face remains");
        assert_eq!(Arc::ptr_eq(&face_domain(&part, face), domain), kept);
        assert_eq!(part.holds(Level::FaceMesh, face), kept);
    }
    let points = |edge| {
        part.edge_parameters(edge)
            .expect("the edge exists")
            .is_set()
            .expect("valid context")
    };
    assert_eq!((points(split.before), points(split.after)), (false, false));
    assert!(
        part.edges()
            .filter(|&(key, _)| key != split.before && key != split.after)
            .map(|(key, _)| key)
            .all(points)
    );
}

#[test]
fn raising_a_vertex_s_tolerance_drops_the_meshes_of_its_faces() {
    let (before, faces) = cube();
    let domains = derive_all(&before, &faces);
    let vertex = vertex(&before, 0);
    let using = before
        .vertex_edges(vertex)
        .expect("the vertex exists")
        .iter()
        .flat_map(|&edge| {
            before
                .edge_faces(edge)
                .expect("the edge exists")
                .iter()
                .copied()
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let mut part = before;
    let (_, changes) = part
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::raise(operation, Entity::Vertex(vertex), 1e-3, Reason::Merge)?;
            Ok(())
        })
        .expect("the tolerance edit accepts");
    assert_eq!(using.len(), 6, "three edges, each between two faces");
    for (face, domain) in faces.into_iter().zip(&domains) {
        let kept = !using.contains(&face);
        let face = changes
            .face(face)
            .expect("the map is valid")
            .expect("the face remains");
        assert_eq!(Arc::ptr_eq(&face_domain(&part, face), domain), kept);
        assert_eq!(part.holds(Level::FaceMesh, face), kept);
        assert!(part.holds(Level::EdgePoints, face));
    }
}

#[test]
fn a_tolerance_that_is_not_a_length_is_refused() {
    for to in [f64::NAN, f64::INFINITY, -1.] {
        let (part, _) = cube();
        let live_part = part;
        let part = live_part.snapshot().expect("complete part snapshot");
        let edge = part.edges().next().expect("the cube has edges").0;
        let before = snapshot(&part);
        let mut operation = Operation::new(live_part).expect("the part is current");
        assert!(matches!(
            common::raise(&mut operation, Entity::Edge(edge), to, Reason::Gap),
            Err(OperationError::Record(PartError::Tolerance(_)))
        ));
        let error = operation
            .commit()
            .expect_err("the invalid tolerance prevents acceptance");
        let OperationError::Record(PartError::Tolerance(actual)) = error else {
            panic!("expected the submitted tolerance error, got {error:?}");
        };
        assert_eq!(actual.to_bits(), to.to_bits());
        assert_eq!(snapshot(&part), before);
    }
}

#[test]
fn split_edges_still_share_their_curve_after_the_part_is_moved() {
    let (before, _) = cube();
    let edge = before.edges().next().expect("the cube has edges").0;
    let mut part = before;
    let (split, _) = part
        .edit(|operation| operation.split_edge(edge, Umm(0.5)))
        .expect("0.5 is inside the edge");
    let mut moved = part;
    let (_, changes) = moved
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(1., 2., 3.)))
        .expect("the movement is rigid");
    let curve = |key| {
        &moved
            .edge_record(
                changes
                    .edge(key)
                    .expect("the map is valid")
                    .expect("the edge remains"),
            )
            .expect("the moved edge exists")
            .curve
            .pointer
    };
    assert!(Arc::ptr_eq(curve(split.before), curve(split.after)));
}

#[test]
fn moved_and_mirrored_loft_edges_keep_their_exact_curves() {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Loft;
    use golf_core::geometry::LoftSection;
    use golf_core::geometry::Mirror;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Surface;
    use golf_core::geometry::meet::Raised;
    use golf_core::geometry::meet::Track;
    use golf_spaces::Isometry3;
    use golf_spaces::Point2;
    use golf_spaces::Rotation3;

    // Rounding in the loft evaluation and rigid transformations.
    const ROUNDING: f64 = 1e-12;
    let sections = [(2., 0.), (4., 3.)]
        .map(|(radius, z)| LoftSection {
            curve: Curve::Circle(Circle::new(radius, 3.).expect("a positive radius and arc")),
            isometry: golf_spaces::Rigid::new(Isometry3::translation(1., 2., z))
                .expect("finite section placement"),
            range: (0., 3.),
        })
        .to_vec();
    let loft = Loft::new(sections, vec![0., 3.], 3., false, None)
        .expect("two sections at different heights");
    let surface = Arc::new(Placed::new(
        Surface::Loft(Box::new(loft)),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation = Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    for (from, to) in [
        (Point2::ZERO, Point2::new(3., 0.)),
        (Point2::new(1., 0.), Point2::new(1., 3.)),
    ] {
        let (line, isometry) = Line::between(&from, &to).expect("the endpoints differ");
        let curve = Arc::new(
            SpaceCurve::on_surface(
                surface.clone(),
                Pcurve::new(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
                ),
            )
            .expect("the loft is shallow"),
        );
        let ends = [0., curve.span()].map(|u| {
            batch
                .add_vertex(curve.point(Umm(u)), BASE_TOLERANCE)
                .expect("the tolerance is positive")
        });
        let edge = batch
            .add_placed_edge(&curve, (Umm(0.), Umm(line.length())), ends, BASE_TOLERANCE)
            .expect("the endpoints exist");
        common::own(&mut batch, golf_core::part::ShellInput::Wire(vec![edge]));
    }
    batch
        .materialize()
        .expect("the loft edges have valid structure");
    let (part, _) = operation.commit().expect("the loft edges accept");
    let live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let (move_base, _) = part
        .fork()
        .expect("the movement branch forks before reflection");
    let motion = Isometry3::from_parts(Vector3::new(-3., 2., 5.), Rotation3::from_rotation_x(0.4));
    let mirror = Mirror::new(Point3::new(0.5, 1., 0.), Vector3::new(1., 2., 3.))
        .expect("the plane has a normal");
    let mut moved = move_base;
    let (_, moved_keys) = moved
        .edit(|op| op.move_by(&motion))
        .expect("the movement is rigid");
    for (key, _) in part.edges() {
        let edge = moved
            .edge(
                moved_keys
                    .edge(key)
                    .expect("the map is valid")
                    .expect("the edge remains"),
            )
            .expect("the moved edge exists");
        let original = part.edge(key).expect("the original edge exists");
        assert!(Arc::ptr_eq(&edge.curve.pointer, &original.curve.pointer));
        let golf_core::geometry::StoredCurve::OnSurface {
            pcurve,
            free: Some(shortcut),
            ..
        } = edge.curve_data()
        else {
            panic!("the loft section has a stored shortcut");
        };
        let golf_core::geometry::StoredCurve::OnSurface {
            pcurve: old_pcurve,
            free: Some(old_shortcut),
            ..
        } = original.curve_data()
        else {
            panic!("the original loft section has a stored shortcut");
        };
        assert!(Arc::ptr_eq(pcurve, old_pcurve));
        assert!(Arc::ptr_eq(shortcut, old_shortcut));
    }
    let mut mirrored = live_part;
    let (_, mirrored_keys) = mirrored
        .edit(|op| op.mirror_by(&mirror))
        .expect("a loft can be mirrored");
    for (transformed, keys, reflected) in [
        (&moved, &moved_keys, false),
        (&mirrored, &mirrored_keys, true),
    ] {
        for (key, record) in part.edges() {
            let edge = transformed
                .edge(
                    keys.edge(key)
                        .expect("the map is valid")
                        .expect("the edge remains"),
                )
                .expect("the transformed edge exists");
            let original = record.curve_local();
            let curve = edge.curve().expect("placed curve");
            let (own, isometry) = curve.as_free().expect("the exact curve is preserved");
            let nurbs = |c: golf_core::geometry::SpaceCurveRef<'_>| {
                matches!(c.curve(), Some((golf_core::geometry::Curve::Nurbs(_), _)))
            };
            assert_eq!(nurbs(curve), nurbs(original));
            let golf_core::geometry::SpaceCurveRef::OnSurface {
                surface, pcurve, ..
            } = curve
            else {
                panic!("the edge must retain its surface and pcurve");
            };
            let raised = Raised {
                surface: &surface,
                pcurve,
            };
            for share in [0., 0.25, 0.5, 0.75, 1.] {
                let u = Umm(curve.span() * share);
                let (point, tangent) = match reflected {
                    true => (
                        mirror.point(original.point(u)),
                        mirror.vector(original.tangent(u)),
                    ),
                    false => (
                        motion * original.point(u),
                        motion.rotation * original.tangent(u),
                    ),
                };
                assert!((curve.point(u) - point).length() <= ROUNDING);
                assert!((curve.tangent(u) - tangent).length() <= ROUNDING);
                assert!((isometry * own.point(u) - point).length() <= ROUNDING);
                assert!((isometry.rotation() * own.tangent(u) - tangent).length() <= ROUNDING);
                assert!((raised.at(u.0) - point).length() <= ROUNDING);
                assert!((raised.along(u.0) - tangent).length() <= ROUNDING);
            }
        }
    }
}

fn polyline_face(
    corners: Vec<Point3>,
    surface: golf_core::geometry::Surface,
) -> (
    Arc<Part>,
    golf_core::part::EdgeKey,
    golf_core::part::FaceKey,
) {
    let start = corners[0];
    let line = golf_core::geometry::Polyline::new(corners).expect("the corners are apart");
    let span = golf_core::geometry::Curve::<Vector3>::Polyline(line.clone()).span();
    let curve = golf_core::geometry::SpaceCurve::free(
        golf_core::geometry::Curve::Polyline(line),
        golf_spaces::Rigid::IDENTITY,
    );
    let surface = golf_core::geometry::Placed::new(surface, golf_spaces::Rigid::IDENTITY);
    let mut operation = Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let vertex = batch
        .add_vertex(start, BASE_TOLERANCE)
        .expect("the point is finite");
    let edge = batch
        .add_placed_edge(
            &curve,
            (Umm(0.), Umm(span)),
            [vertex, vertex],
            BASE_TOLERANCE,
        )
        .expect("the closed edge is valid");
    let face = batch
        .add_placed_face(
            &surface,
            true,
            vec![vec![Coedge::new(edge, false)]],
            BASE_TOLERANCE,
        )
        .expect("the loop joins");
    common::own(&mut batch, golf_core::part::ShellInput::Faces(vec![face]));
    let result = batch.materialize().expect("the face has valid structure");
    let edge = result.edge(edge).expect("the edge was installed");
    let face = result.face(face).expect("the face was installed");
    let (part, _) = operation
        .commit()
        .expect("the structurally valid face accepts");
    (part.into(), edge, face)
}

#[test]
fn a_polyline_edge_of_a_plane_face_takes_its_distance_from_the_plane_as_its_tolerance() {
    // A square round on itself, one corner a power of two above the plane z = 0.
    let lift = 1. / 1024.;
    let corners = vec![
        Point3::new(0., 0., 0.),
        Point3::new(1., 0., 0.),
        Point3::new(1., 1., lift),
        Point3::new(0., 1., 0.),
        Point3::new(0., 0., 0.),
    ];
    let plane = golf_core::geometry::Surface::Plane(golf_core::geometry::Plane);
    let (before, edge, face) = polyline_face(corners, plane);
    let mut part = Arc::try_unwrap(before).expect("one fixture owner");
    let record = part
        .edit_with_report(|operation| -> Result<_, golf_core::part::OperationError> {
            operation.raise_polyline_gaps(face)?;
            Ok(())
        })
        .expect("the polyline projects onto the plane");
    let changes = &record.revisions;
    let e = changes
        .edge(edge)
        .expect("the map is valid")
        .expect("the edge remains");
    assert_eq!(part.edge(e).expect("the edge exists").tolerance(), lift);
    assert_eq!(
        record.tolerances,
        vec![ToleranceChange {
            target: Source {
                part: part.key(),
                key: Entity::Edge(e)
            },
            from: BASE_TOLERANCE,
            to: lift,
            reason: Some(Reason::Gap),
        }]
    );
}

#[test]
fn a_polyline_edge_of_a_curved_face_takes_a_sampled_distance_and_refuses_points_off_it() {
    let cylinder = || {
        golf_core::geometry::Surface::Cylinder(
            golf_core::geometry::Cylinder::new(1.).expect("the radius is positive"),
        )
    };
    // A square with its corners on the unit cylinder about z, its sides' middles inside it.
    let square = [(1., 0.), (0., 1.), (-1., 0.), (0., -1.), (1., 0.)]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec();
    let (before, edge, face) = polyline_face(square, cylinder());
    let mut part = Arc::try_unwrap(before).expect("one fixture owner");
    let record = part
        .edit_with_report(|operation| -> Result<_, golf_core::part::OperationError> {
            operation.raise_polyline_gaps(face)?;
            Ok(())
        })
        .expect("the polyline projects onto the cylinder");
    let changes = &record.revisions;
    let e = changes
        .edge(edge)
        .expect("the map is valid")
        .expect("the edge remains");
    let [change] = record.tolerances[..] else {
        panic!("one tolerance rises: {:?}", record.tolerances);
    };
    assert_eq!(
        (change.target, change.reason),
        (
            Source {
                part: part.key(),
                key: Entity::Edge(e)
            },
            Some(Reason::Sampled)
        )
    );
    let middle = 1. - 0.5f64.sqrt();
    assert!(
        (change.to - middle).abs() <= ROUNDING,
        "the middles are {middle} from the cylinder, not {}",
        change.to
    );
    // A corner on the cylinder's axis has no nearest point on it.
    let through_axis = [(1., 0.), (0., 0.), (0., 1.), (1., 0.)]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec();
    let (part, edge, face) = polyline_face(through_axis, cylinder());
    let key = part.key();
    let original = snapshot(&part);
    let mut part = Arc::try_unwrap(part).expect("one fixture owner");
    let failure = part.edit(|operation| {
        assert_eq!(
            operation.raise_polyline_gaps(face).err(),
            Some(OperationError::RecordAt {
                part: key,
                source: PartError::Unprojected { edge, points: 1 }
            })
        );
        Ok::<_, OperationError>(())
    });
    assert_eq!(
        failure.err(),
        Some(golf_core::geometry::ContextError::Failed.into())
    );
    assert_eq!(snapshot(&part), original);
}

fn colour(red: f32, alpha: Option<f32>) -> golf_core::part::Colour {
    golf_core::part::Colour {
        red,
        green: 0.5,
        blue: 0.25,
        alpha,
    }
}

#[test]
fn colours_are_kept_through_copies_moves_splits_and_going_back_to_a_copy_and_keep_derived_data() {
    let (before, faces) = cube();
    let top_domain = face_domain(&before, faces[1]);
    let mark = before.snapshot().expect("complete part snapshot");
    let mut part = before;
    let (_, changes) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            batch.set_colour(Some(colour(0.75, None)))?;
            let top = batch.face(faces[1])?;
            batch.set_face_colour(top, Some(colour(0.25, Some(0.5))))?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect("the colours accept");
    let top = changes
        .face(faces[1])
        .expect("the map is valid")
        .expect("the top remains");
    assert!(Arc::ptr_eq(&face_domain(&part, top), &top_domain));
    assert_eq!(part.face_colour(top), Some(colour(0.25, Some(0.5))));
    assert_eq!(part.face_colour(faces[0]), Some(colour(0.75, None)));
    let (move_base, _) = part
        .fork()
        .expect("the movement branch forks before splitting");
    let mut moved = move_base;
    let (_, changes) = moved
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(1., 0., 0.)))
        .expect("the movement is rigid");
    let moved_top = changes
        .face(top)
        .expect("the map is valid")
        .expect("the top remains");
    assert_eq!(moved.face_colour(moved_top), Some(colour(0.25, Some(0.5))));
    assert_eq!(
        part.snapshot().expect("complete part snapshot").colour(),
        Some(colour(0.75, None))
    );
    let split = split_top(&mut part, top);
    assert_eq!(part.face_colour(split.made), Some(colour(0.25, Some(0.5))));
    part = mark;
    assert_eq!(part.colour(), None);
    assert_eq!(part.face_colour(faces[1]), None);
}

#[test]
fn face_leaf_part_and_nearest_node_colours_keep_their_precedence() {
    let (before, faces) = cube();
    let mut part = before;
    let (_, changes) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            batch.set_colour(Some(colour(0.5, None)))?;
            let top = batch.face(faces[1])?;
            batch.set_face_colour(top, Some(colour(0.25, None)))?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect("the colours accept");
    let faces = faces
        .into_iter()
        .map(|face| {
            changes
                .face(face)
                .expect("the map is valid")
                .expect("the face remains")
        })
        .collect::<Vec<_>>();
    let mut assembly = golf_core::part::Assembly::new();
    let identity = golf_spaces::typed::Isometry::identity();
    let outer = assembly
        .add_node(
            assembly.root_key(),
            "outer".into(),
            identity,
            Some(colour(0.1, None)),
        )
        .expect("outer");
    let group = assembly
        .add_node(outer, "inner".into(), identity, Some(colour(0.2, None)))
        .expect("inner");
    let body = part.bodies().next().expect("box body").0;
    let key = assembly.store_part(part.into()).expect("complete part");
    for (name, override_colour) in [("plain", None), ("red", Some(colour(0.9, None)))] {
        assembly
            .place_body(
                group,
                golf_core::part::PlacedBody {
                    part: key,
                    owner: golf_core::part::Owner::Body(body),
                    name: name.into(),
                    colour: override_colour,
                    placement: identity,
                },
            )
            .expect("placed body");
    }
    let uses = assembly.body_instances();
    let effective = |i: usize, f| {
        assembly
            .instance_face_colour(&uses[i], f)
            .expect("face colour")
    };
    assert_eq!(effective(0, faces[1]), Some(colour(0.25, None)));
    assert_eq!(effective(0, faces[0]), Some(colour(0.5, None)));
    assert_eq!(effective(1, faces[1]), Some(colour(0.25, None)));
    assert_eq!(effective(1, faces[0]), Some(colour(0.9, None)));
    let (bare, bare_faces) = cube();
    let body = bare.bodies().next().expect("box body").0;
    let part = assembly.store_part(bare.into()).expect("complete part");
    assembly
        .place_body(
            group,
            golf_core::part::PlacedBody {
                part,
                owner: golf_core::part::Owner::Body(body),
                name: "bare".into(),
                colour: None,
                placement: identity,
            },
        )
        .expect("bare box");
    let bare = assembly.body_instances().pop().expect("placed box");
    assert_eq!(
        assembly
            .instance_face_colour(&bare, bare_faces[0])
            .expect("face colour"),
        Some(colour(0.2, None))
    );
}

#[test]
fn a_loose_edge_loosens_only_its_own_pcurve_fit() {
    const EXPECTED_TARGETS: [f64; 4] = [1e-4, 1e-8, 1e-8, 1e-8];
    let (before, faces) = cube();
    let face = faces[0];
    let loose = before.face(face).expect("the face exists").loops()[0][0]
        .edge
        .key;
    let mut part = before;
    let (_, changes) = part
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::raise(operation, Entity::Edge(loose), 1e-3, Reason::Gap)?;
            Ok(())
        })
        .expect("the tolerance edit accepts");
    let face = changes
        .face(face)
        .expect("the map is valid")
        .expect("the face remains");
    let requested = part
        .face(face)
        .expect("the face exists")
        .domain_report()
        .expect("the face context is valid")
        .events()
        .filter(|e| e.what == "pcurve fitted")
        .map(|e| e.requested.expect("a fit asks for a tolerance"))
        .collect::<Vec<_>>();
    assert_eq!(requested, EXPECTED_TARGETS);
}

fn scanned_vertex_edges(part: &Part) -> Vec<(VertexKey, Vec<golf_core::part::EdgeKey>)> {
    part.vertices()
        .map(|(v, _)| {
            let edges = part
                .edges()
                .filter(|(_, rec)| rec.ends().contains(&v))
                .map(|(e, _)| e)
                .collect();
            (v, edges)
        })
        .collect()
}

fn indexed_vertex_edges(part: &Part) -> Vec<(VertexKey, Vec<golf_core::part::EdgeKey>)> {
    part.vertices()
        .map(|(v, _)| {
            (
                v,
                part.vertex_edges(v)
                    .expect("the vertex exists")
                    .iter()
                    .copied()
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

#[test]
fn the_edges_at_each_vertex_stay_those_a_scan_finds_through_edits() {
    let (before, faces) = cube();
    assert_eq!(indexed_vertex_edges(&before), scanned_vertex_edges(&before));
    let (edge, rec) = before.edges().next().expect("the cube has edges");
    let (curve, range) = (rec.owned_curve_local(), rec.range());
    let mut part = before;
    let (split, _) = part
        .edit(|operation| operation.split_edge(edge, Umm(0.5)))
        .expect("0.5 is inside the edge");
    assert_eq!(indexed_vertex_edges(&part), scanned_vertex_edges(&part));

    let (_, changes) = part
        .edit(|operation| {
            operation.join_edges(
                split.before,
                split.after,
                split.vertex,
                &curve,
                range,
                |_, _| None,
            )
        })
        .expect("only the pieces use their joint");
    assert_eq!(indexed_vertex_edges(&part), scanned_vertex_edges(&part));
    let faces = faces
        .into_iter()
        .map(|face| {
            changes
                .face(
                    split
                        .changes
                        .face(face)
                        .expect("the split map is valid")
                        .expect("the face remains"),
                )
                .expect("the join map is valid")
                .expect("the face remains")
        })
        .collect::<Vec<_>>();
    let split = split_top(&mut part, faces[1]);
    let faces = faces
        .into_iter()
        .map(|face| {
            split
                .changes
                .face(face)
                .expect("the split map is valid")
                .expect("the face remains")
        })
        .collect::<Vec<_>>();
    assert_eq!(indexed_vertex_edges(&part), scanned_vertex_edges(&part));

    part.edit(|operation| {
        operation.merge_faces(split.kept, split.made)?;
        let side = operation
            .report()?
            .revisions
            .face(faces[2])?
            .expect("the side remains");
        common::remove_face(operation, side)?;
        let side = operation
            .report()?
            .revisions
            .face(faces[4])?
            .expect("the side remains");
        common::remove_face(operation, side)?;
        operation.remove_unused()?;
        Ok::<_, OperationError>(())
    })
    .expect("the topology edits accept");
    assert_eq!(indexed_vertex_edges(&part), scanned_vertex_edges(&part));
    assert_eq!(part.edges().count(), 11);
}

#[test]
fn a_new_surface_keeps_the_face_tolerance_and_only_newly_supplied_pcurves() {
    let (before, faces) = cube();
    let live_before = before;
    let before = live_before.snapshot().expect("complete part snapshot");
    let bottom = faces[0];
    let record = before.face(bottom).expect("the bottom exists");
    let surface = record.owned_surface_local();
    let mut loops = record.key_loops();
    let old = Arc::new(golf_core::geometry::Pcurve::new(
        golf_core::geometry::Curve::Line(
            golf_core::geometry::Line::new(1.).expect("1 is positive"),
        ),
        golf_spaces::Rigid::IDENTITY,
    ));
    loops[0][0].pcurve = Some(old.clone());
    loops[0][1].pcurve = Some(old.clone());
    loops[0][2].pcurve = None;
    let supplied = Arc::new((*old).clone());
    let mut part = live_before;
    let (face, _) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(bottom)?;
            let loops = common::bind_loops(&mut batch, loops)?;
            batch.set_face_loops(face, loops)?;
            batch.raise_face_tolerance(face, 1e-3, Reason::Gap)?;
            let result = batch.materialize()?;
            let bottom = result.face(face)?;
            let mut revised = operation.part()?.face_record(bottom)?.key_loops();
            revised[0][0].pcurve = Some(supplied.clone());
            revised[0][2].pcurve = Some(old.clone());
            let mut batch = operation.batch()?;
            let face = batch.face(bottom)?;
            let shape = batch.add_surface(Arc::new(surface.as_geometry().clone()))?;
            batch.set_face_surface(face, shape, surface.isometry, record.same_sense())?;
            let revised = common::bind_loops(&mut batch, revised)?;
            batch.set_face_loops(face, revised)?;
            batch.materialize()?.face(face)
        })
        .expect("the replacement plane accepts");
    let record = part.face(face).expect("the revised face exists");
    assert_eq!(record.tolerance(), 1e-3);
    let row = &record.loops()[0];
    assert!(Arc::ptr_eq(
        row[0].pcurve.as_ref().expect("new allocation"),
        &supplied
    ));
    assert!(row[1].pcurve.is_none());
    assert!(Arc::ptr_eq(
        row[2].pcurve.as_ref().expect("new use on a different edge"),
        &old
    ));
    assert!(!record.surface_local().same_geometry(surface.as_ref()));
}

#[test]
fn a_seam_joined_keeps_a_pcurve_for_each_of_its_uses() {
    use core::f64::consts::FRAC_PI_2;
    use core::f64::consts::TAU;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Pcurve;
    use golf_spaces::Isometry2;
    use golf_spaces::Rotation2;
    use golf_spaces::Vector2;

    // A band round the unit cylinder about z, 2 high, its seam at x = 1 split at half height.
    let surface = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Cylinder(
            golf_core::geometry::Cylinder::new(1.).expect("the radius is positive"),
        ),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation = Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let [bottom, middle, top] = [0., 1., 2.].map(|z| {
        batch
            .add_vertex(Point3::new(1., 0., z), BASE_TOLERANCE)
            .expect("the tolerance is a length")
    });
    let round = |z: f64| {
        let pcurve = Pcurve::new(
            Curve::Line(Line::new(TAU).expect("the length is positive")),
            golf_spaces::Rigid::new(Isometry2::from_parts(
                Vector2::new(0., z),
                Rotation2::IDENTITY,
            ))
            .expect("finite pcurve placement"),
        );
        Arc::new(
            golf_core::geometry::SpaceCurve::on_surface(surface.clone(), pcurve)
                .expect("the depth is small"),
        )
    };
    let circles = [(0., bottom), (2., top)].map(|(z, v)| {
        batch
            .add_placed_edge(&round(z), (Umm(0.), Umm(TAU)), [v, v], BASE_TOLERANCE)
            .expect("the vertex exists")
    });
    let (seam, range) = line(Point3::new(1., 0., 0.), Point3::new(1., 0., 2.));
    let [a, b] = [((0., 1.), [bottom, middle]), ((1., 2.), [middle, top])].map(|((s, t), ends)| {
        batch
            .add_placed_edge(&seam, (Umm(s), Umm(t)), ends, BASE_TOLERANCE)
            .expect("the vertices exist")
    });
    // The seam's pcurve up the band's side at u = TAU, and down it at u = 0.
    let up_the_side = |u: f64| {
        Some(Arc::new(Pcurve::new(
            Curve::Line(Line::new(range.1.0).expect("the length is positive")),
            golf_spaces::Rigid::new(Isometry2::from_parts(
                Vector2::new(u, 0.),
                Rotation2::new(FRAC_PI_2),
            ))
            .expect("finite pcurve placement"),
        )))
    };
    let (up, down) = (up_the_side(TAU), up_the_side(0.));
    let coedge = |edge, reversed, pcurve: &Option<Arc<Pcurve>>| {
        Coedge::new(edge, reversed).with_pcurve(pcurve.clone())
    };
    let face = batch
        .add_placed_face(
            &surface,
            true,
            vec![vec![
                coedge(circles[0], false, &None),
                coedge(a, false, &up),
                coedge(b, false, &up),
                coedge(circles[1], true, &None),
                coedge(b, true, &down),
                coedge(a, true, &down),
            ]],
            BASE_TOLERANCE,
        )
        .expect("the loop joins up");
    common::own(&mut batch, golf_core::part::ShellInput::Faces(vec![face]));
    let result = batch.materialize().expect("the band has valid structure");
    let face = result.face(face).expect("the band was installed");
    let a = result.edge(a).expect("the seam was installed");
    let b = result.edge(b).expect("the seam was installed");
    let middle = result.vertex(middle).expect("the joint was installed");
    let joined = operation
        .join_edges(a, b, middle, &seam, range, |_, coedge| {
            coedge.pcurve.clone()
        })
        .expect("only the seam halves use their joint");
    let face = joined
        .changes
        .face(face)
        .expect("the map is valid")
        .expect("the band remains");
    let joined = joined.edge;
    let (part, _) = operation
        .commit()
        .expect("the construction and join accept");
    let pcurves = part.face(face).expect("the band exists").loops()[0]
        .iter()
        .filter(|c| c.edge.key == joined)
        .map(|c| (c.reversed, c.pcurve.clone()))
        .collect::<Vec<_>>();
    assert_eq!(pcurves, vec![(false, up), (true, down)]);
    let view = part.face(face).expect("the band exists");
    let domain = view.domain().expect("the band closes");
    assert_eq!(domain.parametric().map(|d| d.report.fitted), Some(0));
}

#[test]
fn views_to_vertices_and_edges_resolve_until_their_records_change() {
    let (before, _) = cube();
    let e = before.edges().next().expect("the cube has edges").0;
    let (v, w) = (vertex(&before, 0), vertex(&before, 7));
    let stream = before.key().index();
    let at_v_part = before.snapshot().expect("complete part snapshot");
    let at_v = at_v_part.vertex_query(v).expect("the vertex exists");
    let mut part = before;
    let (_, changes) = part
        .edit(|operation| {
            operation.split_edge(e, Umm(0.5))?;
            common::raise(operation, Entity::Vertex(v), 1e-3, Reason::Merge)?;
            Ok::<_, OperationError>(())
        })
        .expect("the edits accept");
    assert_eq!(part.key().index(), stream);
    assert_eq!(part.vertex(w).map(|_| ()), Ok(()));
    assert_eq!(
        part.vertex(v).map(|_| ()),
        Err(AccessError::Missing {
            part: part.key(),
            entity: Entity::Vertex(v)
        })
    );
    assert_eq!(
        part.edge_record(e).map(|_| ()),
        Err(AccessError::Missing {
            part: part.key(),
            entity: Entity::Edge(e)
        })
    );
    assert_eq!(changes.vertex(w), Ok(Some(w)));
    assert_eq!(at_v.tolerance(), BASE_TOLERANCE);
    let current = changes
        .vertex(v)
        .expect("the map is valid")
        .expect("the vertex remains");
    assert_eq!(
        Arc::new(part.snapshot().expect("complete part snapshot"))
            .vertex_query(current)
            .expect("the replacement exists")
            .tolerance(),
        1e-3
    );
}

#[test]
fn merging_refuses_faces_on_other_surfaces_and_faces_that_share_no_edge() {
    let (mut part, faces) = cube();
    let key = part.key();
    let top = faces[1];
    for (a, b) in [(faces[0], top), (top, top)] {
        let result = part.edit(|operation| {
            assert_eq!(
                operation.merge_faces(a, b).err(),
                Some(OperationError::RecordAt {
                    part: key,
                    source: PartError::Unmergeable(a, b)
                })
            );
            Ok::<_, OperationError>(())
        });
        assert_eq!(
            result.err(),
            Some(golf_core::geometry::ContextError::Failed.into())
        );
    }
    let surface = part
        .face(top)
        .expect("the top exists")
        .owned_surface_local();
    let corners = [(0.25, 0.25), (0.75, 0.25), (0.75, 0.75), (0.25, 0.75)]
        .map(|(x, y)| Point3::new(x, y, 1.));

    let (inner, _) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let vertices = corners
                .into_iter()
                .map(|point| batch.add_vertex(point, BASE_TOLERANCE))
                .collect::<Result<Vec<_>, _>>()?;
            let coedges = (0..4)
                .map(|k| {
                    let (curve, range) = line(corners[k], corners[(k + 1) % 4]);
                    let edge = batch.add_placed_edge(
                        &curve,
                        range,
                        [vertices[k], vertices[(k + 1) % 4]],
                        BASE_TOLERANCE,
                    )?;
                    Ok(Coedge::new(edge, false))
                })
                .collect::<Result<Vec<_>, OperationError>>()?;
            let face = batch.add_placed_face(&surface, true, vec![coedges], BASE_TOLERANCE)?;
            common::own(&mut batch, golf_core::part::ShellInput::Faces(vec![face]));
            batch.materialize()?.face(face)
        })
        .expect("the independent square has valid structure");
    let live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let mut operation = Operation::new(live_part).expect("the independent square accepts");
    assert_eq!(
        operation.merge_faces(top, inner).err(),
        Some(OperationError::RecordAt {
            part: part.key(),
            source: PartError::Apart(top, inner)
        })
    );
    assert_eq!(
        operation.commit().err(),
        Some(golf_core::geometry::ContextError::Failed.into())
    );
}

#[test]
fn removing_a_bounding_shell_alone_names_its_body() {
    let (before, faces) = cube();
    let shell = before.shells().next().expect("the cube has a shell").0;
    let body = before.shell_body(shell).expect("shell").expect("owner");
    let mut part = before;
    let result = part.edit_with_report(|operation| -> Result<_, golf_core::part::OperationError> {
        let mut batch = operation.batch()?;
        let shell = batch.shell(shell)?;
        batch.remove_shell(shell)?;
        batch.materialize()?;
        Ok(())
    });
    assert_eq!(
        result.unwrap_err(),
        OperationError::RemovedMember(Entity::Body(body))
    );
    assert_eq!(part.shells().count(), 1);
    assert!(faces.iter().all(|&face| part.face(face).is_ok()));
}

#[test]
fn a_joined_edge_is_closed_where_the_two_edges_other_ends_are_one_vertex() {
    let circle = golf_core::geometry::Circle::full(1.).expect("the radius is positive");
    let curve = Arc::new(golf_core::geometry::SpaceCurve::free(
        golf_core::geometry::Curve::Circle(circle),
        golf_spaces::Rigid::IDENTITY,
    ));
    let round = (Umm(0.), Umm(core::f64::consts::TAU));
    let mut operation = Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let v = batch
        .add_vertex(Point3::new(1., 0., 0.), BASE_TOLERANCE)
        .expect("the tolerance is a length");
    let e = batch
        .add_placed_edge(&curve, round, [v, v], BASE_TOLERANCE)
        .expect("the vertex exists");
    let plane = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
        golf_spaces::Rigid::IDENTITY,
    ));
    let disc = batch
        .add_placed_face(
            &plane,
            true,
            vec![vec![Coedge::new(e, false)]],
            BASE_TOLERANCE,
        )
        .expect("the circle closes");
    common::own(&mut batch, golf_core::part::ShellInput::Faces(vec![disc]));
    let result = batch.materialize().expect("the disc has valid structure");
    let disc = result.face(disc).expect("the disc was installed");
    let e = result.edge(e).expect("the circle was installed");
    let v = result.vertex(v).expect("the endpoint was installed");
    let split = operation
        .split_edge(e, Umm(core::f64::consts::PI))
        .expect("halfway round is inside the edge");
    let joined = operation
        .join_edges(
            split.before,
            split.after,
            split.vertex,
            &curve,
            round,
            |_, coedge| coedge.pcurve.clone(),
        )
        .expect("only the pieces use their joint");
    let disc = joined
        .changes
        .face(
            split
                .changes
                .face(disc)
                .expect("the map is valid")
                .expect("the disc remains"),
        )
        .expect("the map is valid")
        .expect("the disc remains");
    let joined = joined.edge;
    let (part, _) = operation
        .commit()
        .expect("the construction and topology edits accept");
    assert_eq!(part.edge(joined).expect("the edge exists").ends(), [v, v]);
    assert_eq!((part.edges().count(), part.vertices().count()), (1, 1));
    assert_eq!(
        part.face(disc).expect("the disc exists").loops()[0].len(),
        1
    );
}

#[test]
fn joining_refuses_edges_that_do_not_meet_at_a_vertex_only_they_use() {
    let (mut part, _) = cube();
    let key = part.key();
    let corner = vertex(&part, 0);
    let at = part
        .vertex_edges(corner)
        .expect("the vertex exists")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let away = part
        .edges()
        .map(|(edge, _)| edge)
        .find(|edge| !at.contains(edge))
        .expect("the cube has edges away from the corner");
    let record = part.edge(at[0]).expect("the edge exists");
    let (curve, range) = (record.owned_curve_local(), record.range());
    for (a, b) in [(at[0], at[0]), (at[0], away), (at[0], at[1])] {
        let result = part.edit(|operation| {
            assert_eq!(
                operation
                    .join_edges(a, b, corner, &curve, range, |_, _| None)
                    .err(),
                Some(OperationError::RecordAt {
                    part: key,
                    source: PartError::Unjoinable(a, b)
                })
            );
            Ok::<_, OperationError>(())
        });
        assert_eq!(
            result.err(),
            Some(golf_core::geometry::ContextError::Failed.into())
        );
    }
}

#[test]
fn a_merged_face_keeps_its_own_colour() {
    let (mut part, faces) = cube();
    let split = split_top(&mut part, faces[1]);

    let (merged, _) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let top = batch.face(split.kept)?;
            let half = batch.face(split.made)?;
            batch.set_face_colour(top, Some(colour(0.25, None)))?;
            batch.set_face_colour(half, Some(colour(0.75, None)))?;
            let result = batch.materialize()?;
            operation.merge_faces(result.face(top)?, result.face(half)?)
        })
        .expect("the colours and merge accept together");
    assert_eq!(part.face_colour(merged.face), Some(colour(0.25, None)));
}

#[test]
fn splitting_refuses_a_point_outside_the_edge_and_a_loop_the_face_does_not_have() {
    let (mut part, faces) = cube();
    let edge = part.edges().next().expect("the cube has edges").0;
    let result = part.edit(|operation| {
        assert_eq!(
            operation.split_edge(edge, Umm(1.)).err(),
            Some(OperationError::Record(PartError::SplitPoint {
                at: 1.,
                from: 0.,
                to: 1.
            }))
        );
        Ok::<_, OperationError>(())
    });
    assert_eq!(
        result.err(),
        Some(golf_core::geometry::ContextError::Failed.into())
    );
    let result = part.edit(|operation| {
        assert_eq!(
            operation.split_face(faces[0], 1, [0, 2], Vec::new()).err(),
            Some(OperationError::Record(PartError::NoLoop(1)))
        );
        Ok::<_, OperationError>(())
    });
    assert_eq!(
        result.err(),
        Some(golf_core::geometry::ContextError::Failed.into())
    );
}

#[test]
fn a_mirrored_part_maps_its_keys_and_runs_each_loop_the_other_way() {
    let (before, _) = cube();
    let e = before.edges().next().expect("the cube has edges").0;
    let mut part = before;
    let (split, _) = part
        .edit(|operation| operation.split_edge(e, Umm(0.5)))
        .expect("0.5 is inside the edge");
    let mirror =
        golf_core::geometry::Mirror::new(Point3::new(0.5, 0., 0.), Vector3::X).expect("a plane");
    let mut mirrored = part;
    let part = mirrored.snapshot().expect("complete part snapshot");
    let (_, changes) = mirrored
        .edit(|op| op.mirror_by(&mirror))
        .expect("planes and lines are reflected");
    assert_eq!(mirrored.validate(), Vec::<golf_core::part::Issue>::new());
    let expected = (
        part.vertices()
            .map(|(key, _)| {
                changes
                    .vertex(key)
                    .expect("the map is valid")
                    .expect("the vertex remains")
            })
            .collect::<Vec<_>>(),
        part.edges()
            .map(|(key, _)| {
                changes
                    .edge(key)
                    .expect("the map is valid")
                    .expect("the edge remains")
            })
            .collect::<Vec<_>>(),
        part.faces()
            .map(|(key, _)| {
                changes
                    .face(key)
                    .expect("the map is valid")
                    .expect("the face remains")
            })
            .collect::<Vec<_>>(),
    );
    assert_eq!(
        (
            mirrored.vertices().map(|(key, _)| key).collect::<Vec<_>>(),
            mirrored.edges().map(|(key, _)| key).collect::<Vec<_>>(),
            mirrored.faces().map(|(key, _)| key).collect::<Vec<_>>()
        ),
        expected
    );
    for ((_, a), (_, b)) in part.vertices().zip(mirrored.vertices()) {
        assert_eq!(b.point_local(), mirror.point(a.point_local()));
    }
    for ((_, a), (_, b)) in part.faces().zip(mirrored.faces()) {
        // A plane's parameters are kept, so its normal turns over and the face's sense with it.
        assert_eq!(b.same_sense(), !a.same_sense());
        let run_back = a
            .loops()
            .iter()
            .map(|l| {
                l.iter()
                    .rev()
                    .map(|c| {
                        (
                            changes
                                .edge(c.edge.key)
                                .expect("the map is valid")
                                .expect("the edge remains"),
                            !c.reversed,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let found = b
            .loops()
            .iter()
            .map(|l| {
                l.iter()
                    .map(|c| (c.edge.key, c.reversed))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(found, run_back);
    }
    let curve = |b: &Part, e| b.edge(e).expect("the edge exists").curve.pointer.clone();
    assert!(Arc::ptr_eq(
        &curve(
            &mirrored,
            changes
                .edge(split.before)
                .expect("the map is valid")
                .expect("the edge remains")
        ),
        &curve(
            &mirrored,
            changes
                .edge(split.after)
                .expect("the map is valid")
                .expect("the edge remains")
        )
    ));
}

#[test]
fn copies_of_a_part_keep_old_surfaces_and_drop_replaced_ones() {
    use golf_core::geometry::Placed;
    use golf_core::geometry::Plane;
    use golf_core::geometry::StoredCurve;
    use golf_core::geometry::Surface;
    use golf_spaces::Isometry3;
    let (before, faces) = cube();
    let mut first = before;
    let (face, _) = first
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(faces[0])?;
            let surface = batch.add_surface(Arc::new(Surface::Plane(Plane)))?;
            batch.set_face_surface(face, surface, Isometry3::IDENTITY, true)?;
            batch.materialize()?.face(face)
        })
        .expect("the new plane accepts");
    let view = first.face(face).expect("the face exists");
    let original_key = view.surface.key;
    let original_surface = view.surface.pointer.clone();
    let loops = view.key_loops();
    assert!(first.edges().all(|(_, edge)| match edge.curve_data() {
        StoredCurve::OnSurface { surface, .. } => !Arc::ptr_eq(&surface.pointer, &original_surface),
        StoredCurve::Free(_) => true,
    }));
    let edge = view.edges().expect("current face edges")[0];
    let replacement = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
    let retained = Arc::downgrade(&replacement.geometry);
    let mut part = first;
    let first = part.snapshot().expect("complete part snapshot");
    let (new_key, changes) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(face)?;
            let surface = batch.add_surface(replacement.geometry.clone())?;
            batch.set_face_surface(face, surface, replacement.isometry, true)?;
            let loops = common::bind_loops(&mut batch, loops)?;
            batch.set_face_loops(face, loops)?;
            let result = batch.materialize()?;
            let surface = result.surface(surface)?;
            operation.remove_unused()?;
            Ok::<_, OperationError>(surface)
        })
        .expect("the replacement and explicit pruning accept");
    drop(replacement);
    assert!(
        matches!(part.surface(original_key), Err(golf_core::geometry::AccessError::Missing { part: owner, entity: Entity::Surface(key) }) if owner == part.key() && key == original_key)
    );
    assert!(std::ptr::eq(
        first
            .surface(original_key)
            .expect("the snapshot keeps its old surface"),
        Arc::as_ptr(&original_surface)
    ));
    let edge = changes
        .edge(edge)
        .expect("the map is valid")
        .expect("the edge remains");
    let mut next = part;
    let part = next.snapshot().expect("complete part snapshot");
    next.edit(|operation| -> Result<_, golf_core::part::OperationError> {
        let changes = common::raise(operation, Entity::Edge(edge), 1e-3, Reason::Gap)?;
        let edge = changes.edge(edge)?.expect("the edge remains");
        common::raise(operation, Entity::Edge(edge), 2e-3, Reason::Gap)?;
        Ok(())
    })
    .expect("the later tolerance edits accept");
    drop(next);
    drop(part);
    let restored = first.face(face).expect("the snapshot keeps its face");
    assert_eq!(restored.surface.key, original_key);
    assert!(Arc::ptr_eq(&restored.surface.pointer, &original_surface));
    assert!(
        matches!(first.surface(new_key), Err(golf_core::geometry::AccessError::Missing { part: owner, entity: Entity::Surface(key) }) if owner == first.key() && key == new_key)
    );
    assert!(retained.upgrade().is_none());
}

#[test]
fn mirroring_maps_keys_and_makes_new_domains() {
    let (before, faces) = cube();
    let edge = before
        .face(faces[0])
        .expect("the face exists")
        .edges()
        .expect("current face edges")[0];
    let mut part = before;
    let (_, changes) = part
        .edit(|operation| common::mark_maximum(operation, Entity::Edge(edge)))
        .expect("the maximum mark accepts");
    let faces = faces
        .into_iter()
        .map(|face| {
            changes
                .face(face)
                .expect("the map is valid")
                .expect("the face remains")
        })
        .collect::<Vec<_>>();
    let domains = derive_all(&part, &faces);
    let mirror = golf_core::geometry::Mirror::new(Point3::ZERO, Vector3::X)
        .expect("the mirror normal is nonzero");
    let mut reflected = part;
    let part = reflected.snapshot().expect("complete part snapshot");
    let (_, changes) = reflected
        .edit(|op| op.mirror_by(&mirror))
        .expect("planar faces can be mirrored");
    let expected = part
        .faces()
        .map(|(key, _)| {
            changes
                .face(key)
                .expect("the map is valid")
                .expect("the face remains")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        reflected.faces().map(|(key, _)| key).collect::<Vec<_>>(),
        expected
    );
    for (face, domain) in faces.into_iter().zip(&domains) {
        let face = changes
            .face(face)
            .expect("the map is valid")
            .expect("the face remains");
        assert!(!Arc::ptr_eq(&face_domain(&reflected, face), domain));
    }
}

/// A unit square face on the plane z = 0, whose edges' curves lie on the face's surface: the part
/// and the face.
fn square_on_its_surface() -> (Part, golf_core::part::FaceKey) {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Plane;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Surface;
    use golf_spaces::Point2;
    let placed = Arc::new(Placed::new(
        Surface::Plane(Plane),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation = Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let surface = batch
        .add_surface(placed.geometry.clone())
        .expect("the surface is supported");
    let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| Point2::new(x, y));
    let vertices = corners.map(|p| {
        batch
            .add_vertex(Point3::new(p.x, p.y, 0.), BASE_TOLERANCE)
            .expect("the tolerance is a length")
    });
    let coedges = (0..4)
        .map(|k| {
            let (line, isometry) =
                Line::between(&corners[k], &corners[(k + 1) % 4]).expect("the corners differ");
            let range = (Umm(0.), Umm(line.length()));
            let pcurve = Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
            );
            let curve =
                SpaceCurve::on_surface(placed.clone(), pcurve).expect("the plane is shallow");
            let (curve, placement) = batch
                .add_placed_curve_with_surface(&curve, surface)
                .expect("the curve is on the registered plane");
            let ends = [vertices[k], vertices[(k + 1) % 4]];
            let edge = batch
                .add_edge(curve, placement, range, ends, BASE_TOLERANCE)
                .expect("the vertices exist");
            Coedge::new(edge, false)
        })
        .collect();
    let face = batch
        .add_face(
            surface,
            placed.isometry,
            true,
            vec![coedges],
            BASE_TOLERANCE,
        )
        .expect("the loop joins up");
    common::own(&mut batch, golf_core::part::ShellInput::Faces(vec![face]));
    let result = batch.materialize().expect("the square has valid structure");
    let face = result.face(face).expect("the square was installed");
    let (part, _) = operation.commit().expect("the square accepts");
    (part, face)
}

#[test]
fn supporting_surfaces_survive_pruning_after_faces_release_them() {
    use golf_core::geometry::Placed;
    use golf_core::geometry::Plane;
    use golf_core::geometry::StoredCurve;
    use golf_core::geometry::Surface;
    let (before, face) = square_on_its_surface();
    let (edge, view) = before
        .edges()
        .find(|(_, edge)| matches!(edge.curve_data(), StoredCurve::OnSurface { .. }))
        .expect("the square has on-surface curves");
    let supporting = match view.curve_data() {
        StoredCurve::OnSurface { surface, .. } => surface.pointer.clone(),
        StoredCurve::Free(_) => unreachable!("the edge was selected by its curve kind"),
    };
    assert!(Arc::ptr_eq(
        &before.face(face).expect("the face exists").surface.pointer,
        &supporting
    ));
    let key = before
        .supporting_surface(view.curve.key)
        .expect("the curve exists")
        .expect("the curve is on a surface");
    let mut part = before;
    let (_, changes) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(face)?;
            let placed = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
            let surface = batch.add_surface(placed.geometry.clone())?;
            batch.set_face_surface(face, surface, placed.isometry, true)?;
            batch.materialize()?;
            operation.remove_unused()?;
            Ok::<_, OperationError>(())
        })
        .expect("the face replacement and explicit pruning accept");
    let edge = changes
        .edge(edge)
        .expect("the map is valid")
        .expect("the edge remains");
    assert!(std::ptr::eq(
        part.surface(key)
            .expect("the composite dependency remains registered"),
        Arc::as_ptr(&supporting)
    ));
    assert!(
        part.faces()
            .all(|(_, face)| !Arc::ptr_eq(&face.surface.pointer, &supporting))
    );
    let curve = part
        .edge(edge)
        .expect("the edge remains")
        .curve
        .pointer
        .clone();
    assert!(
        matches!(&*curve, StoredCurve::OnSurface { surface, .. } if Arc::ptr_eq(&surface.pointer, &supporting))
    );
}

#[test]
fn maximum_tolerance_marks_keep_numerical_payloads_and_publish_new_parent_keys() {
    for kind in 0..3 {
        let (before, faces) = cube();
        derive_all(&before, &faces);
        let bounds = before.bounds().expect("the source part is valid");
        let face = faces[0];
        let edge = before
            .face(face)
            .expect("the face exists")
            .edges()
            .expect("current face edges")[0];
        let vertex = before.edge(edge).expect("the edge exists").ends()[0];
        let entity = match kind {
            0 => Entity::Face(face),
            1 => Entity::Edge(edge),
            _ => Entity::Vertex(vertex),
        };
        let copy = before.snapshot().expect("complete part snapshot");
        let snapshot = copy.face(face).expect("the face exists");
        let domain = snapshot.domain().expect("the domain is made");
        let mut part = before;
        let (_, changes) = part
            .edit(|operation| common::mark_maximum(operation, entity))
            .expect("the mark accepts");
        let current = changes
            .face(face)
            .expect("the map is valid")
            .expect("the face remains");
        assert_ne!(changes.entity(entity), Ok(Some(entity)));
        assert_ne!(current, face);
        assert!(part.holds_bounds());
        assert_eq!(part.bounds(), Ok(bounds));
        assert!(Arc::ptr_eq(
            &part
                .face(current)
                .expect("the face exists")
                .domain()
                .expect("the domain is retained"),
            &domain
        ));
        assert!(part.holds(Level::FaceMesh, current));
        assert!(part.holds(Level::EdgePoints, current));
        assert_eq!(part.validate(), vec![]);
    }
}

#[test]
fn edits_reconnect_shared_parents_before_reads_and_after_going_back_to_a_copy() {
    let (before, faces) = cube();
    let face = faces[0];
    let retained = before.face_handle(face).expect("the face exists");
    let edge = retained.pointer.loops[0][0].edge.clone();
    let vertex = edge.pointer.ends[0].clone();
    let mark = before.snapshot().expect("complete part snapshot");
    let mut operation = Operation::new(before).expect("the part is current");
    let changes = common::raise(
        &mut operation,
        Entity::Vertex(vertex.key),
        1e-3,
        Reason::Gap,
    )
    .expect("the vertex exists");
    let part = operation.part().expect("the candidate is queryable");
    assert_handles_match_tables(part);
    assert_eq!(vertex.pointer.tolerance, BASE_TOLERANCE);
    let current = changes
        .vertex(vertex.key)
        .expect("the map is valid")
        .expect("the vertex remains");
    assert_eq!(
        part.vertex(current)
            .expect("the revised vertex exists")
            .tolerance(),
        1e-3
    );
    let edge_key = changes
        .edge(edge.key)
        .expect("the map is valid")
        .expect("the edge remains");
    common::mark_maximum(&mut operation, Entity::Edge(edge_key)).expect("the edge exists");
    assert_handles_match_tables(operation.part().expect("the candidate is queryable"));
    let (part, _, report) = operation.commit_with_report().expect("the edits accept");
    assert!(report.changed.contains(&Entity::Vertex(current)));
    assert!(
        report
            .changed
            .iter()
            .any(|entity| matches!(entity, Entity::Face(_)))
    );
    drop(part);
    assert!(Arc::ptr_eq(
        &retained.pointer,
        &mark
            .face_handle(face)
            .expect("the snapshot keeps its face")
            .pointer
    ));
    assert!(Arc::ptr_eq(
        &edge.pointer,
        &mark
            .edge_handle(edge.key)
            .expect("the snapshot keeps its edge")
            .pointer
    ));
    assert_handles_match_tables(&mark);
    assert!(Arc::ptr_eq(
        &vertex.pointer,
        &mark
            .vertex_handle(vertex.key)
            .expect("the snapshot keeps its vertex")
            .pointer
    ));
}

#[test]
fn merging_requires_the_same_shape_and_placement_even_when_planes_coincide() {
    let (mut original, faces) = cube();
    let split = split_top(&mut original, faces[1]);
    let view = original.face(split.kept).expect("the split face exists");
    let surface = view.owned_surface_local();
    let sense = view.same_sense();
    let shifted = surface
        .isometry
        .compose(
            golf_spaces::Rigid::new(golf_spaces::Isometry3::translation(1., 0., 0.))
                .expect("finite placement"),
        )
        .expect("finite placement");
    let branches = (0..3)
        .map(|_| original.fork().expect("all branches fork before editing").0)
        .collect::<Vec<_>>();
    for ((replacement, mergeable), base) in [
        (
            golf_core::geometry::Placed::from_storage(surface.geometry.clone(), surface.isometry),
            true,
        ),
        (
            golf_core::geometry::Placed::from_storage(surface.geometry.clone(), shifted),
            false,
        ),
        (
            golf_core::geometry::Placed::new(surface.as_geometry().clone(), surface.isometry),
            false,
        ),
    ]
    .into_iter()
    .zip(branches)
    {
        let source = base.snapshot().expect("complete part snapshot");
        let mut operation = Operation::new(base).expect("the branch is current");

        let mut batch = operation.batch().expect("the operation is editable");
        let half = batch.face(split.made).expect("the half exists");
        let shape = batch
            .add_surface(replacement.geometry)
            .expect("the plane is supported");
        batch
            .set_face_surface(half, shape, replacement.isometry, sense)
            .expect("the placement is rigid");
        let result = batch
            .materialize()
            .expect("the replacement has valid structure");
        let half = result.face(half).expect("the revised half exists");
        let candidate = operation
            .part()
            .expect("the replacement is queryable")
            .key();
        let result = operation.merge_faces(split.kept, half);
        if mergeable {
            result.expect("the same shape and frame can merge");
            let (part, _) = operation.commit().expect("the merge accepts");
            assert_eq!(part.faces().count(), 6);
            assert_eq!(part.validate(), vec![]);
        } else {
            assert_eq!(
                result.err(),
                Some(OperationError::RecordAt {
                    part: candidate,
                    source: PartError::Unmergeable(split.kept, half)
                })
            );
            assert_eq!(
                operation.commit().err(),
                Some(golf_core::geometry::ContextError::Failed.into())
            );
            assert_eq!(source.faces().count(), 7);

            assert_eq!(source.validate(), vec![]);
        }
    }
}

#[test]
fn changing_every_face_of_a_shell_in_one_edit_leaves_its_handles_current() {
    let (before, faces) = cube();
    let mut part = before;
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        for &face in &faces {
            let face = batch.face(face)?;
            batch.set_face_colour(face, Some(colour(1., None)))?;
        }
        batch.materialize()?;
        Ok::<_, OperationError>(())
    })
    .expect("all face colours accept together");
    assert_eq!(part.validate(), vec![]);
    assert_handles_match_tables(&part);
}

#[test]
fn an_edit_ended_by_an_error_leaves_the_shells_current() {
    let (mut part, faces) = cube();
    let before = snapshot(&part);
    let result = part.edit(|operation| {
        let mut batch = operation.batch()?;
        let face = batch.face(faces[0])?;
        batch.set_face_colour(face, Some(colour(1., None)))?;
        batch.materialize()?;
        let mut batch = operation.batch()?;
        let missing = batch.face(golf_core::part::FaceKey::default())?;
        batch.set_face_colour(missing, Some(colour(1., None)))?;
        batch.materialize()?;
        Ok::<_, OperationError>(())
    });
    assert!(
        matches!(result, Err(OperationError::Access(AccessError::Missing { entity: Entity::Face(key), .. })) if key == golf_core::part::FaceKey::default())
    );
    assert_eq!(part.validate(), vec![]);
    assert_eq!(snapshot(&part), before);
    assert_handles_match_tables(&part);
}

#[test]
fn a_bounding_shell_gets_its_role_from_its_body() {
    let (part, _) = cube();
    let (owner, body) = part.bodies().next().expect("box body");
    assert_eq!(
        part.shell_kind(body.bounding),
        Ok(Some(golf_core::part::ShellKind::Outer))
    );
    assert_eq!(part.shell_body(body.bounding), Ok(Some(owner)));
}

#[test]
fn a_shell_view_resolves_while_the_part_has_its_record() {
    let (part, _) = cube();
    let shell = part.shells().next().expect("the cube has a shell").0;
    let stream = part.key().index();
    assert_eq!(part.shell_record(shell).map(|_| ()), Ok(()));
    let mut published = part;
    let (_, changes) = published
        .edit(|operation| {
            let faces = operation
                .part()?
                .shell_record(shell)?
                .face_keys()
                .collect::<Vec<_>>();
            let mut batch = operation.batch()?;
            let shell = batch.shell(shell)?;
            let faces = faces
                .into_iter()
                .map(|key| batch.face(key))
                .collect::<Result<_, _>>()?;
            batch.set_shell_faces(shell, faces)?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect("the shell kind edit accepts");
    assert_eq!(published.key().index(), stream);
    assert_eq!(
        published.shell_record(shell).map(|_| ()),
        Err(AccessError::Missing {
            part: published.key(),
            entity: Entity::Shell(shell)
        })
    );
    let shell = changes
        .shell(shell)
        .expect("the map is valid")
        .expect("the shell remains");
    let view_part = published.snapshot().expect("complete part snapshot");
    let view = view_part
        .shell(shell)
        .expect("the replacement shell exists");
    let mut changed = published;
    changed
        .edit(|operation| {
            let part = operation.part()?;
            let body = part.shell_body(shell)?.expect("owner");
            let faces = part.shell(shell)?.face_keys().collect::<Vec<_>>();
            let mut batch = operation.batch()?;
            let owner = batch.body(body)?;
            let old = batch.shell(shell)?;
            let faces = faces
                .into_iter()
                .map(|key| batch.face(key))
                .collect::<Result<Vec<_>, _>>()?;
            let new_shell = batch.add_shell(faces)?;
            batch.set_body_shells(owner, new_shell, Vec::new())?;
            batch.remove_shell(old)?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect("the shell removal accepts");
    assert_eq!(
        changed.shell_record(shell).map(|_| ()),
        Err(AccessError::Missing {
            part: changed.key(),
            entity: Entity::Shell(shell)
        })
    );
    let (other, _) = cube();
    assert_ne!(other.key().index(), stream);
    assert_eq!(view.face_keys().len(), 6);
}

#[test]
fn an_edit_cannot_continue_after_one_of_its_methods_fails() {
    let (part, faces) = cube();
    let live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let before = snapshot(&part);
    let mut operation = Operation::new(live_part).expect("the part is current");
    let mut batch = operation.batch().expect("the operation is editable");
    let face = batch.face(faces[0]).expect("the face exists");
    batch
        .set_face_colour(face, Some(colour(1., None)))
        .expect("the colour is valid");
    batch.materialize().expect("the first candidate is valid");
    let candidate = operation
        .part()
        .expect("the first candidate is queryable")
        .key();
    let mut batch = operation.batch().expect("the next phase is editable");
    let expected = OperationError::Access(AccessError::Missing {
        part: candidate,
        entity: Entity::Face(golf_core::part::FaceKey::default()),
    });
    assert_eq!(
        batch.face(golf_core::part::FaceKey::default()).err(),
        Some(expected.clone())
    );
    drop(batch);
    assert_eq!(operation.batch().err(), Some(expected.clone()));
    assert_eq!(operation.part().err(), Some(expected.clone()));
    assert_eq!(operation.commit().err(), Some(expected));
    assert_eq!(snapshot(&part), before);
    assert_eq!(part.validate(), vec![]);
}

#[test]
fn a_face_view_s_identity_binds_to_the_record_it_names() {
    let (part, faces) = cube();
    let copy = part.snapshot().expect("complete part snapshot");
    let view = copy.face(faces[0]).expect("the face exists");
    let identity = view.identity().expect("the view has a full part identity");
    let other_copy = part.snapshot().expect("complete part snapshot");
    let bound = golf_core::geometry::FaceQuery::bind(identity, other_copy.view())
        .expect("the same record binds");
    assert_eq!(bound.key(), Ok(faces[0]));
    let mut changed = part;
    changed
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::raise(operation, Entity::Face(faces[0]), 1e-4, Reason::Gap)?;
            Ok(())
        })
        .expect("the tolerance edit accepts");
    assert!(matches!(
        golf_core::geometry::FaceQuery::bind(identity, changed.view()),
        Err(golf_core::geometry::AccessError::OtherPart)
    ));
}

#[test]
fn unchanged_retained_view_resolves_across_part_colour_edit() {
    let (before, faces) = cube();
    let key = faces[0];
    let retained_part = before.snapshot().expect("complete part snapshot");
    let retained = retained_part.face(key).expect("the original face exists");
    let mut after = before;
    let before = after.snapshot().expect("complete part snapshot");
    let (_, changes) = after
        .edit(|operation| {
            let mut batch = operation.batch()?;
            batch.set_colour(None)?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect("a part colour edit succeeds");
    assert_ne!(before.key(), after.key());
    assert_eq!(changes.face(key), Ok(Some(key)));
    assert!(std::ptr::eq(
        Arc::as_ptr(
            &retained
                .handle()
                .expect("an attached face has a handle")
                .pointer
        ),
        after.face_record(key).expect("unchanged allocation")
    ));
    assert_eq!(after.key().index(), before.key().index());
}

#[test]
fn a_split_seam_keeps_a_pcurve_for_each_piece_and_use() {
    use core::f64::consts::FRAC_PI_2;
    use core::f64::consts::TAU;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Pcurve;
    use golf_spaces::Isometry2;
    use golf_spaces::Rotation2;
    use golf_spaces::Vector2;

    let surface = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Cylinder(
            golf_core::geometry::Cylinder::new(1.).expect("the radius is positive"),
        ),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation = Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let [bottom, top] = [0., 2.].map(|z| {
        batch
            .add_vertex(Point3::new(1., 0., z), BASE_TOLERANCE)
            .expect("the tolerance is a length")
    });
    let round = |z: f64| {
        let pcurve = Pcurve::new(
            Curve::Line(Line::new(TAU).expect("the length is positive")),
            golf_spaces::Rigid::new(Isometry2::from_parts(
                Vector2::new(0., z),
                Rotation2::IDENTITY,
            ))
            .expect("finite pcurve placement"),
        );
        Arc::new(
            golf_core::geometry::SpaceCurve::on_surface(surface.clone(), pcurve)
                .expect("the depth is small"),
        )
    };
    let circles = [(0., bottom), (2., top)].map(|(z, v)| {
        batch
            .add_placed_edge(&round(z), (Umm(0.), Umm(TAU)), [v, v], BASE_TOLERANCE)
            .expect("the vertex exists")
    });
    let (seam, range) = line(Point3::new(1., 0., 0.), Point3::new(1., 0., 2.));
    let s = batch
        .add_placed_edge(&seam, range, [bottom, top], BASE_TOLERANCE)
        .expect("the vertices exist");
    let up_the_side = |u: f64| {
        Some(Arc::new(Pcurve::new(
            Curve::Line(Line::new(range.1.0).expect("the length is positive")),
            golf_spaces::Rigid::new(Isometry2::from_parts(
                Vector2::new(u, 0.),
                Rotation2::new(FRAC_PI_2),
            ))
            .expect("finite pcurve placement"),
        )))
    };
    let (up, down) = (up_the_side(TAU), up_the_side(0.));
    let coedge = |edge, reversed, pcurve: &Option<Arc<Pcurve>>| {
        Coedge::new(edge, reversed).with_pcurve(pcurve.clone())
    };
    let face = batch
        .add_placed_face(
            &surface,
            true,
            vec![vec![
                coedge(circles[0], false, &None),
                coedge(s, false, &up),
                coedge(circles[1], true, &None),
                coedge(s, true, &down),
            ]],
            BASE_TOLERANCE,
        )
        .expect("the loop joins up");
    common::own(&mut batch, golf_core::part::ShellInput::Faces(vec![face]));
    let result = batch.materialize().expect("the band has valid structure");
    let face = result.face(face).expect("the band was installed");
    let s = result.edge(s).expect("the seam was installed");
    let split = operation
        .split_edge(s, Umm(1.))
        .expect("half height is inside the seam");
    let face = split
        .changes
        .face(face)
        .expect("the map is valid")
        .expect("the band remains");
    let (part, _) = operation
        .commit()
        .expect("the construction and split accept");
    let pcurves = part.face(face).expect("the band exists").loops()[0]
        .iter()
        .filter(|c| c.edge.key == split.before || c.edge.key == split.after)
        .map(|c| (c.edge.key == split.before, c.reversed, c.pcurve.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        pcurves,
        [
            (true, false, up.clone()),
            (false, false, up),
            (false, true, down.clone()),
            (true, true, down),
        ]
    );
    let domain = part
        .face(face)
        .expect("the band exists")
        .domain()
        .expect("the supplied pcurves close the band");
    assert_eq!(domain.parametric().map(|d| d.report.fitted), Some(0));
}

#[test]
fn separate_coedge_identities_do_not_alias_retained_domain_bindings() {
    use core::f64::consts::FRAC_PI_2;
    use core::f64::consts::TAU;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Pcurve;
    use golf_spaces::Isometry2;
    use golf_spaces::Rotation2;
    use golf_spaces::Vector2;

    let surface = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Cylinder(
            golf_core::geometry::Cylinder::new(1.).expect("the radius is positive"),
        ),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation = Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let [bottom, top] = [0., 2.].map(|z| {
        batch
            .add_vertex(Point3::new(1., 0., z), BASE_TOLERANCE)
            .expect("the tolerance is a length")
    });
    let round = |z: f64| {
        let pcurve = Pcurve::new(
            Curve::Line(Line::new(TAU).expect("the length is positive")),
            golf_spaces::Rigid::new(Isometry2::from_parts(
                Vector2::new(0., z),
                Rotation2::IDENTITY,
            ))
            .expect("finite pcurve placement"),
        );
        Arc::new(
            golf_core::geometry::SpaceCurve::on_surface(surface.clone(), pcurve)
                .expect("the depth is small"),
        )
    };
    let circles = [(0., bottom), (2., top)].map(|(z, v)| {
        batch
            .add_placed_edge(&round(z), (Umm(0.), Umm(TAU)), [v, v], BASE_TOLERANCE)
            .expect("the vertex exists")
    });
    let (seam, range) = line(Point3::new(1., 0., 0.), Point3::new(1., 0., 2.));
    let s = batch
        .add_placed_edge(&seam, range, [bottom, top], BASE_TOLERANCE)
        .expect("the vertices exist");
    let up_the_side = |u: f64| {
        Some(Arc::new(Pcurve::new(
            Curve::Line(Line::new(range.1.0).expect("the length is positive")),
            golf_spaces::Rigid::new(Isometry2::from_parts(
                Vector2::new(u, 0.),
                Rotation2::new(FRAC_PI_2),
            ))
            .expect("finite pcurve placement"),
        )))
    };
    let (up, down) = (up_the_side(TAU), up_the_side(0.));
    let coedge = |edge, reversed, pcurve: &Option<Arc<Pcurve>>| {
        Coedge::new(edge, reversed).with_pcurve(pcurve.clone())
    };
    let face = batch
        .add_placed_face(
            &surface,
            true,
            vec![vec![
                coedge(circles[0], false, &None),
                coedge(s, false, &up),
                coedge(circles[1], true, &None),
                coedge(s, true, &down),
            ]],
            BASE_TOLERANCE,
        )
        .expect("the loop joins up");
    let shell = batch.add_shell(vec![face]).expect("the band exists");
    batch
        .add_body(shell, Vec::new(), None)
        .expect("the band body");
    let result = batch.materialize().expect("the band has valid structure");
    let shell = result.shell(shell).expect("the shell resolves");
    let face = result.face(face).expect("the band resolves");
    let seam = result.edge(s).expect("the seam resolves");
    let before = operation.commit().expect("the initial band accepts").0;
    let live_before = before;
    let before = live_before.snapshot().expect("complete part snapshot");
    before
        .face(face)
        .expect("the face exists")
        .bound_domain()
        .expect("the original domain binds");
    let original_tree = before
        .shell(shell)
        .expect("band shell")
        .face_tree_local()
        .expect("original tree");
    let mut after = live_before;
    let (face, changes) = after
        .edit(|operation| {
            let record = before.edge(seam).expect("the seam exists");
            let mut batch = operation.batch()?;
            let curve = batch.curve(record.curve_key())?;
            let [a, b] = record.ends();
            let ends = [batch.vertex(a)?, batch.vertex(b)?];
            let twin = batch.add_edge(
                curve,
                record.placement_local,
                record.range(),
                ends,
                record.tolerance(),
            )?;
            let loops = before
                .face(face)
                .expect("the band exists")
                .key_loops()
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|coedge| {
                            Ok(coedge.for_edge(if coedge.edge == seam && coedge.reversed {
                                twin
                            } else {
                                batch.edge(coedge.edge)?
                            }))
                        })
                        .collect::<Result<Vec<_>, OperationError>>()
                })
                .collect::<Result<Vec<_>, OperationError>>()?;
            let face = batch.face(face)?;
            batch.set_face_loops(face, loops)?;
            batch.materialize()?.face(face)
        })
        .expect("separating one seam use has valid structure");
    assert_eq!(after.validate_structure(), Vec::new());
    let shell = changes
        .shell(shell)
        .expect("valid changes")
        .expect("revised shell");
    let shell = after.shell(shell).expect("current shell");
    assert_eq!(shell.holds_face_tree(), Ok(false));
    let rebuilt = shell.face_tree_local().expect("current tree");
    assert!(!Arc::ptr_eq(&original_tree, &rebuilt));
    assert_eq!(rebuilt.aabb(0), common::shell_face_tree(&shell).aabb(0));
    let expected = after
        .face(face)
        .expect("the band remains")
        .edges()
        .expect("current face edges")
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    let fresh = after
        .face_record(face)
        .expect("the band remains")
        .uncached()
        .bound_domain()
        .expect("fresh bindings compute");
    let fresh_keys = fresh
        .bindings
        .edges
        .values()
        .map(|handle| handle.key)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        fresh_keys, expected,
        "the fresh domain distinguishes both seam keys"
    );
    let held = after
        .face(face)
        .expect("the band remains")
        .bound_domain()
        .expect("selected bindings compute");
    let held_keys = held
        .bindings
        .edges
        .values()
        .map(|handle| handle.key)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        held_keys, expected,
        "retained domains cannot collapse distinct current coedges to one key"
    );
}
