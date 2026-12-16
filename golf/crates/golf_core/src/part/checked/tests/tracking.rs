/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Vector3;

use super::*;
use crate::geometry::ProfileCurve;
use crate::geometry::ProfileKind;
use crate::geometry::ProfileWire;

const POINTS: [Point3; 4] = [Point3::ZERO, Point3::X, Point3::new(1., 1., 0.), Point3::Y];

#[test]
fn missing_thread_aborts_the_whole_revision() {
    let Square {
        mut part, edges, ..
    } = square();
    let before = part.key();
    let failed: Result<((), ChangeMap), OperationError> = part.edit(|op| {
        op.split_edge(edges[0], Umm(0.5))?;
        op.expect_new_threads(1);
        Ok(())
    });
    assert!(matches!(
        failed,
        Err(OperationError::ThreadCount {
            expected: 1,
            actual: 0
        })
    ));
    assert_eq!(part.key(), before);
    part.edit(|op| op.split_edge(edges[0], Umm(0.5)))
        .expect("original edge remains editable");
}

struct Square {
    part: Part,
    face: FaceKey,
    edges: Vec<EdgeKey>,
    vertices: [VertexKey; 4],
    sheet: BodyKey,
}

fn line(batch: &mut Batch<'_>, from: usize, to: usize) -> BatchRef<StoredCurve> {
    let (line, _) =
        crate::geometry::Line::between(&POINTS[from], &POINTS[to]).expect("distinct corners");
    batch
        .add_free_curve(Arc::new(Curve::Line(line)))
        .expect("line curve")
}

fn square() -> Square {
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let vertices = POINTS.map(|point| batch.add_vertex(point, TOLERANCE).expect("corner"));
    let edges = (0..4)
        .map(|i| {
            let j = (i + 1) % 4;
            let (_, placement) =
                crate::geometry::Line::between(&POINTS[i], &POINTS[j]).expect("distinct corners");
            let curve = line(&mut batch, i, j);
            batch
                .add_edge(
                    curve,
                    placement,
                    (Umm(0.), Umm(1.)),
                    [vertices[i], vertices[j]],
                    TOLERANCE,
                )
                .expect("side")
        })
        .collect::<Vec<_>>();
    let surface = batch
        .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
        .expect("plane");
    let face = batch
        .add_face(
            surface,
            crate::geometry::Isometry::<3>::IDENTITY,
            true,
            vec![edges.iter().map(|&edge| Coedge::new(edge, false)).collect()],
            TOLERANCE,
        )
        .expect("square face");
    let shell = batch.add_shell(vec![face]).expect("face shell");
    let sheet = batch.add_body(shell, vec![], None).expect("sheet body");
    let result = batch.materialize().expect("construction materializes");
    let face = result.face(face).expect("face key");
    let edges = edges
        .into_iter()
        .map(|edge| result.edge(edge).expect("edge key"))
        .collect();
    let vertices = vertices.map(|v| result.vertex(v).expect("corner key"));
    let sheet = result.body(sheet).expect("sheet key");
    let (part, _) = operation.commit().expect("construction accepts");
    Square {
        part,
        face,
        edges,
        vertices,
        sheet,
    }
}

/// Splits `face` of `part` along the diagonal from corner 0 to corner 2.
fn split_diagonally(part: &mut Part, face: FaceKey, vertices: [VertexKey; 4]) -> FaceSplit {
    part.edit(|operation| split_in(operation, face, vertices))
        .expect("the square splits")
        .0
}

fn resolved<T: Tracked>(part: &Part, id: TrackedId<T>) -> Vec<Key<T>> {
    part.resolve(id).expect("the identity resolves")
}

#[test]
fn every_record_of_a_new_part_has_an_identity_that_resolves_to_it() {
    let Square {
        part,
        face,
        edges,
        vertices,
        sheet,
    } = square();
    let id = part.tracked_id(face).expect("face identity");
    assert_eq!(resolved(&part, id), vec![face]);
    for &edge in &edges {
        assert_eq!(
            resolved(&part, part.tracked_id(edge).expect("edge")),
            vec![edge]
        );
    }
    for vertex in vertices {
        assert_eq!(
            resolved(&part, part.tracked_id(vertex).expect("vertex")),
            vec![vertex]
        );
    }
    assert_eq!(
        resolved(&part, part.tracked_id(sheet).expect("sheet")),
        vec![sheet]
    );
    let ids = edges
        .iter()
        .map(|&edge| part.stable_id(edge).expect("edge identity"))
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), 4);
}

#[test]
fn a_split_leads_the_old_identity_to_new_identities_for_each_piece() {
    let Square {
        mut part,
        face,
        edges,
        vertices,
        ..
    } = square();
    let saved = part.tracked_id(face).expect("face identity");
    let side = part.tracked_id(edges[0]).expect("edge identity");
    let split = split_diagonally(&mut part, face, vertices);
    assert_eq!(
        resolved(&part, saved),
        BTreeSet::from([split.kept, split.made])
            .into_iter()
            .collect::<Vec<_>>()
    );
    let kept = part.stable_id(split.kept).expect("kept identity");
    let made = part.stable_id(split.made).expect("made identity");
    assert_ne!(kept, saved.id);
    assert_ne!(made, saved.id);
    assert_ne!(kept, made);
    assert_eq!(resolved(&part, side), vec![edges[0]]);
    assert_eq!(part.stable_id(edges[0]).expect("unchanged side"), side.id);
}

#[test]
fn an_edge_split_keeps_vertices_and_leads_the_edge_to_both_halves() {
    let Square {
        mut part,
        edges,
        vertices,
        ..
    } = square();
    let edge = part.tracked_id(edges[0]).expect("edge identity");
    let corner = part.tracked_id(vertices[0]).expect("vertex identity");
    let (split, _) = part
        .edit(|operation| operation.split_edge(edges[0], Umm(0.5)))
        .expect("the side splits");
    assert_eq!(
        resolved(&part, edge).into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([split.before, split.after])
    );
    assert_eq!(resolved(&part, corner), vec![vertices[0]]);
    let middle = part.tracked_id(split.vertex).expect("new vertex identity");
    assert_ne!(middle.id, corner.id);
}

#[test]
fn a_merge_gives_one_new_identity_and_a_later_split_shows_through_every_input() {
    let Square {
        mut part,
        face,
        vertices,
        ..
    } = square();
    let original = part.tracked_id(face).expect("face identity");
    let split = split_diagonally(&mut part, face, vertices);
    let kept = part.tracked_id(split.kept).expect("kept identity");
    let made = part.tracked_id(split.made).expect("made identity");
    let (merge, _) = part
        .edit(|operation| operation.merge_faces(split.kept, split.made))
        .expect("the halves merge");
    let merged = part.stable_id(merge.face).expect("merged identity");
    assert!(![original.id, kept.id, made.id].contains(&merged));
    for id in [original, kept, made] {
        assert_eq!(resolved(&part, id), vec![merge.face]);
    }
    let resplit = split_diagonally(&mut part, merge.face, vertices);
    let pieces = BTreeSet::from([resplit.kept, resplit.made])
        .into_iter()
        .collect::<Vec<_>>();
    for id in [original, kept, made] {
        assert_eq!(resolved(&part, id), pieces);
    }
}

#[test]
fn a_removed_record_resolves_to_nothing_and_an_unknown_successor_fails() {
    let Square {
        mut part,
        face,
        edges,
        sheet,
        ..
    } = square();
    let face_id = part.tracked_id(face).expect("face identity");
    let edge_id = part.tracked_id(edges[1]).expect("edge identity");
    let sheet_id = part.tracked_id(sheet).expect("sheet identity");
    let before = part.snapshot().expect("the input snapshot");
    let report = part
        .edit_with_report(|operation| {
            operation.record_unresolved(Entity::Face(face))?;
            let mut batch = operation.batch()?;
            let face = batch.face(face)?;
            batch.set_face_tolerance(face, TOLERANCE * 2., false)?;
            batch.materialize().map(drop)
        })
        .expect("the edit commits");
    assert_eq!(
        part.resolve(face_id),
        Err(TrackingError::Unresolved {
            part: part.key(),
            kind: TrackedKind::Face,
            id: face_id.id.value(),
        })
    );
    assert_eq!(resolved(&part, edge_id), vec![edges[1]]);
    let sheet = part.bodies().next().expect("the revised sheet").0;
    assert_eq!(resolved(&part, sheet_id), vec![sheet]);
    let current = part.faces().next().expect("the square").0;
    let changes = report
        .tracked_changes(&before, &part)
        .expect("the committed changes");
    assert_eq!(changes.unresolved, vec![Entity::Face(face)]);
    assert!(!changes.removed.contains(&Entity::Face(face)));
    assert!(!changes.created.contains(&Entity::Face(current)));
    let fresh = part.tracked_id(current).expect("new identity");
    assert_ne!(fresh.id, face_id.id);
    part.edit(|operation| {
        let shell = part_shell(operation.part()?, sheet)?;
        let face = operation
            .part()?
            .shell(shell)?
            .face_keys()
            .next()
            .expect("a face");
        let mut batch = operation.batch()?;
        let body = batch.body(sheet)?;
        batch.remove_body(body)?;
        let shell = batch.shell(shell)?;
        batch.remove_shell(shell)?;
        let face = batch.face(face)?;
        batch.remove_face(face)?;
        batch.materialize()?;
        operation.remove_unused()
    })
    .expect("the sheet is removed");
    assert_eq!(part.resolve(sheet_id), Ok(Vec::new()));
    assert_eq!(part.resolve(fresh), Ok(Vec::new()));
    assert!(matches!(
        part.resolve(face_id),
        Err(TrackingError::Unresolved { .. })
    ));
    let mut flat = part.fork().expect("fork").0;
    flat.flatten_tracking();
    assert_eq!(flat.resolve(sheet_id), Ok(Vec::new()));
    assert!(matches!(
        flat.resolve(face_id),
        Err(TrackingError::Unresolved { .. })
    ));
}

#[test]
fn a_failed_edit_leaves_the_identities_as_they_were() {
    let Square {
        mut part,
        face,
        vertices,
        ..
    } = square();
    let id = part.tracked_id(face).expect("face identity");
    let before = part.tracking_snapshot();
    let version = part.key();
    let failed: Result<((), ChangeMap), OperationError> = part.edit(|operation| {
        split_in(operation, face, vertices)?;
        Err(OperationError::Removed)
    });
    assert_eq!(failed.err(), Some(OperationError::Removed));
    assert_eq!(part.key(), version);
    assert_eq!(part.tracking_snapshot(), before);
    assert_eq!(resolved(&part, id), vec![face]);
}

fn split_in(
    operation: &mut Operation,
    face: FaceKey,
    vertices: [VertexKey; 4],
) -> Result<FaceSplit, OperationError> {
    let part = operation.part()?;
    let ends = part.face_record(face)?.loops[0]
        .iter()
        .map(|coedge| {
            let ends = part.edge_record(coedge.edge.key)?.ends();
            Ok(ends[usize::from(!coedge.reversed)])
        })
        .collect::<Result<Vec<_>, OperationError>>()?;
    let after = [vertices[0], vertices[2]].map(|corner| {
        ends.iter()
            .position(|&end| end == corner)
            .expect("the corner is on the loop")
    });
    let mut batch = operation.batch()?;
    let ends = [batch.vertex(vertices[0])?, batch.vertex(vertices[2])?];
    let (diagonal_line, placement) =
        crate::geometry::Line::between(&POINTS[0], &POINTS[2]).expect("diagonal");
    let span = diagonal_line.length();
    let curve = batch.add_free_curve(Arc::new(Curve::Line(diagonal_line)))?;
    let diagonal = batch.add_edge(curve, placement, (Umm(0.), Umm(span)), ends, TOLERANCE)?;
    let diagonal = batch.materialize()?.edge(diagonal)?;
    operation.split_face(face, 0, after, vec![Coedge::new(diagonal, false)])
}

#[test]
fn a_fork_resolves_inherited_identities_and_refuses_ones_its_source_made_later() {
    let Square {
        mut part,
        face,
        edges,
        vertices,
        ..
    } = square();
    let saved = part.tracked_id(face).expect("face identity");
    let (mut fork, _) = part.fork().expect("fork");
    let (parent_split, _) = part
        .edit(|operation| operation.split_edge(edges[0], Umm(0.5)))
        .expect("the parent's side splits");
    let (fork_split, _) = fork
        .edit(|operation| operation.split_edge(edges[0], Umm(0.5)))
        .expect("the fork's side splits");
    let parent_half = part.tracked_id(parent_split.after).expect("parent half");
    let fork_half = fork.tracked_id(fork_split.after).expect("fork half");
    assert_eq!(parent_half.id, fork_half.id);
    assert_eq!(
        fork.resolve(parent_half),
        Err(TrackingError::NotInherited {
            issuer: part.key(),
            part: fork.key(),
            kind: TrackedKind::Edge,
            id: parent_half.id.value(),
        })
    );
    assert!(matches!(
        part.resolve(fork_half),
        Err(TrackingError::ForeignPart { .. })
    ));
    let parent_face = resolved(&part, saved);
    let fork_face = resolved(&fork, saved);
    assert_eq!(parent_face.len(), 1);
    let corners = fork_vertices(&fork, vertices);
    let split = split_diagonally(&mut fork, fork_face[0], corners);
    assert_eq!(resolved(&part, saved), parent_face);
    assert_eq!(
        resolved(&fork, saved),
        BTreeSet::from([split.kept, split.made])
            .into_iter()
            .collect::<Vec<_>>()
    );
    let unrelated = square().part;
    assert!(matches!(
        unrelated.resolve(saved),
        Err(TrackingError::ForeignPart { .. })
    ));
}

#[test]
fn a_tracking_table_resolves_as_its_version_did_after_later_edits() {
    let Square {
        mut part,
        face,
        edges,
        vertices,
        ..
    } = square();
    let saved = part.tracked_id(face).expect("face identity");
    let side = part.tracked_id(edges[0]).expect("edge identity");
    let table = part.tracking_table(&[TrackedKind::Face]);
    let (fork, _) = part.fork().expect("fork");
    let split = split_diagonally(&mut part, face, vertices);
    let made = part.tracked_id(split.made).expect("a new piece");

    assert_eq!(table.revision(), saved.issuer);
    assert_eq!(table.resolve(saved), Ok(vec![face]));
    assert_eq!(resolved(&part, saved).len(), 2);
    assert_eq!(
        table.tracked::<Face>().collect::<Vec<_>>(),
        [(face, saved.id)]
    );
    assert_eq!(table.stable_id(face), Some(saved.id));
    assert!(matches!(
        table.resolve(made),
        Err(TrackingError::ForeignPart { .. })
    ));
    assert!(matches!(
        table.resolve(side),
        Err(TrackingError::ForeignPart { .. })
    ));
    assert_eq!(table.given_out(TrackedKind::Face), 1);
    assert_eq!(table.given_out(TrackedKind::Edge), 0);
    let forked = fork.tracking_table(&[TrackedKind::Face]);
    assert_eq!(forked.resolve(saved), Ok(vec![face]));
    assert_eq!(
        forked.resolve(side),
        Err(TrackingError::ForeignPart {
            issuer: side.issuer,
            part: fork.key(),
            kind: TrackedKind::Edge,
            id: side.id.value(),
        })
    );
    assert_eq!(forked.ancestry(), fork.ancestry());
}

/// The corners of the square in `part`, which may have been edited since it was made.
fn fork_vertices(part: &Part, vertices: [VertexKey; 4]) -> [VertexKey; 4] {
    vertices.map(|vertex| {
        let id = part.tracked_id(vertex).expect("the corner is kept");
        part.resolve(id).expect("the corner resolves")[0]
    })
}

#[test]
fn flattening_keeps_every_resolution_and_is_stable() {
    let Square {
        mut part,
        face,
        edges,
        vertices,
        ..
    } = square();
    let original = part.tracked_id(face).expect("face identity");
    let edge = part.tracked_id(edges[0]).expect("edge identity");
    let split = split_diagonally(&mut part, face, vertices);
    let made = part.tracked_id(split.made).expect("made identity");
    let kept = part.tracked_id(split.kept).expect("kept identity");
    part.edit(|operation| operation.split_edge(edges[0], Umm(0.25)))
        .expect("the side splits");
    let halves = [kept, made].map(|id| resolved(&part, id)[0]);
    let (merge, _) = part
        .edit(|operation| operation.merge_faces(halves[0], halves[1]))
        .expect("the halves merge");
    let ids = [original, made];
    let before = ids.map(|id| part.resolve(id));
    let edge_before = part.resolve(edge);
    assert_eq!(before[0], Ok(vec![merge.face]));
    let key = part.key();
    part.flatten_tracking();
    assert_eq!(part.key(), key);
    assert_eq!(ids.map(|id| part.resolve(id)), before);
    assert_eq!(part.resolve(edge), edge_before);
    let once = part.tracking_snapshot();
    part.flatten_tracking();
    assert_eq!(part.tracking_snapshot(), once);
}

#[test]
fn unchanged_forks_share_an_origin_until_one_is_edited() {
    let Square { part, .. } = square();
    let (first, _) = part.fork().expect("first fork");
    let (second, _) = part.fork().expect("second fork");
    assert_eq!(first.unchanged_origin(), part.key());
    assert_eq!(second.unchanged_origin(), part.key());
    let (copy_of_first, _) = first.fork().expect("fork of a fork");
    assert_eq!(copy_of_first.unchanged_origin(), part.key());
    let mut renamed = first.fork().expect("fork to rename").0;
    renamed
        .edit(|operation| {
            let mut batch = operation.batch()?;
            batch.set_name("renamed".to_owned())?;
            batch.materialize()
        })
        .expect("the rename commits");
    assert_eq!(renamed.unchanged_origin(), renamed.key());
    let (copy_of_renamed, _) = renamed.fork().expect("fork of an edited part");
    let (other_copy, _) = renamed.fork().expect("second fork of the edited part");
    assert_eq!(copy_of_renamed.unchanged_origin(), renamed.key());
    assert_eq!(
        copy_of_renamed.unchanged_origin(),
        other_copy.unchanged_origin()
    );
    assert_ne!(copy_of_renamed.unchanged_origin(), part.key());
    let snapshot = first.snapshot().expect("snapshot");
    assert_eq!(snapshot.unchanged_origin(), part.key());
}

#[test]
fn a_partial_fork_keeps_retained_identities_and_starts_a_new_origin() {
    let Square {
        part, sheet, face, ..
    } = square();
    let face_id = part.tracked_id(face).expect("face identity");
    let sheet_id = part.tracked_id(sheet).expect("sheet identity");
    let mut two = part.fork().expect("fork").0;
    let other = add_point(&mut two);
    let (subset, _) = two.fork_owners(&[Owner::Body(sheet)]).expect("subset");
    assert_eq!(resolved(&subset, face_id), vec![face]);
    assert_eq!(resolved(&subset, sheet_id), vec![sheet]);
    let other_id = two.tracked_id(other).expect("point identity");
    assert_eq!(subset.resolve(other_id), Ok(Vec::new()));
    assert_eq!(subset.unchanged_origin(), subset.key());
}

fn add_point(part: &mut Part) -> BodyKey {
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        let vertex = batch.add_vertex(Point3::Z, TOLERANCE)?;
        let shell = batch.add_shell_contents(ShellContents::Point(vertex))?;
        let body = batch.add_body(shell, vec![], None)?;
        batch.materialize()?.body(body)
    })
    .expect("the point is added")
    .0
}

#[test]
fn saved_identities_restore_onto_a_copy_of_the_same_records() {
    let Square {
        mut part,
        face,
        vertices,
        ..
    } = square();
    let saved = part.tracked_id(face).expect("face identity");
    let split = split_diagonally(&mut part, face, vertices);
    let snapshot = part.tracking_snapshot();
    let (copy, _) = part.detach().expect("copy");
    let mut restored = copy
        .restore_saved(snapshot.clone())
        .expect("the identities fit");
    assert!(restored.frozen());
    assert_eq!(restored.key(), part.key());
    assert_eq!(restored.ancestry(), part.ancestry());
    assert_eq!(restored.unchanged_origin(), part.unchanged_origin());
    assert_eq!(
        resolved(&restored, saved),
        BTreeSet::from([split.kept, split.made])
            .into_iter()
            .collect::<Vec<_>>()
    );
    assert_eq!(
        restored.edit(|_| Ok::<_, OperationError>(())).err(),
        Some(OperationError::Frozen)
    );
    let (editable, _) = restored.fork_loaded().expect("an editable copy");
    assert_ne!(editable.key().stream(), part.key().stream());
    assert!(editable.restored_from(part.key()));
    assert_eq!(editable.unchanged_origin(), part.key());
    assert_eq!(
        resolved(&editable, saved),
        BTreeSet::from([split.kept, split.made])
            .into_iter()
            .collect::<Vec<_>>()
    );
    let mut wrong = snapshot.clone();
    wrong.nodes[TrackedKind::Face as usize].pop();
    assert!(copy.restore_saved(wrong).is_err());
    let mut unedited = snapshot;
    unedited.unedited = true;
    assert_eq!(
        copy.restore_saved(unedited).err(),
        Some(ContextError::Inconsistent.into())
    );
}

fn part_shell(part: &Part, body: BodyKey) -> Result<ShellKey, OperationError> {
    Ok(part.body(body)?.bounding)
}

fn set_product(part: &mut Part, product: Product) -> Result<(), OperationError> {
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        batch.set_product(product)?;
        batch.materialize()?;
        Ok(())
    })
    .map(|_| ())
}

#[test]
fn a_chosen_product_follows_its_members_through_forks_and_a_saved_copy() {
    let Square {
        mut part, sheet, ..
    } = square();
    let point = add_point(&mut part);
    assert_eq!(part.product(), &Product::Automatic);
    assert_eq!(
        part.product_owners(),
        Ok(vec![Owner::Body(sheet), Owner::Body(point)])
    );

    let member = part
        .product_member(Owner::Body(sheet))
        .expect("the sheet's identity");
    let chosen = Product::Explicit(BTreeSet::from([member]));
    set_product(&mut part, chosen.clone()).expect("the product is chosen");
    assert_eq!(part.product(), &chosen);
    assert_eq!(part.product_owners(), Ok(vec![Owner::Body(sheet)]));

    let (fork, _) = part.fork().expect("a fork");
    assert_eq!(fork.product_owners(), Ok(vec![Owner::Body(sheet)]));

    let snapshot = part.tracking_snapshot();
    assert_eq!(snapshot.product, chosen);
    let (copy, _) = part.detach().expect("copy");
    let copy = copy.restore_saved(snapshot).expect("the identities fit");
    assert_eq!(copy.product(), &chosen);
    assert_eq!(copy.product_owners(), Ok(vec![Owner::Body(sheet)]));
}

#[test]
fn a_product_member_the_part_never_had_is_refused() {
    let Square { mut part, .. } = square();
    let key = part.key();
    let unknown = Product::Explicit(BTreeSet::from([ProductMember::Body(StableId::new(99))]));
    assert_eq!(
        set_product(&mut part, unknown),
        Err(OperationError::UnknownProductMember)
    );
    assert_eq!(part.key(), key);
    assert_eq!(part.product(), &Product::Automatic);
}

#[test]
fn an_owner_made_in_an_operation_can_be_chosen_as_its_product_at_the_commit() {
    let Square { mut part, .. } = square();
    let ((point, other), _) = part
        .edit(|operation| {
            let [point, other] = [1., 2.].map(|z| {
                let mut batch = operation.batch()?;
                let vertex = batch.add_vertex(Point3::new(0., 0., z), TOLERANCE)?;
                let shell = batch.add_shell_contents(ShellContents::Point(vertex))?;
                let body = batch.add_body(shell, vec![], None)?;
                batch.materialize()?.body(body)
            });
            let (point, other) = (point?, other?);
            operation.choose_product(BTreeSet::from([Owner::Body(point)]))?;
            Ok::<_, OperationError>((point, other))
        })
        .expect("the points are added and one is chosen");
    let member = part
        .product_member(Owner::Body(point))
        .expect("its identity");
    assert_eq!(part.product(), &Product::Explicit(BTreeSet::from([member])));
    assert_eq!(part.product_owners(), Ok(vec![Owner::Body(point)]));

    // An owner a later step removes fails the commit, which leaves the part as it was.
    let key = part.key();
    let removed = part.edit(|operation| {
        operation.choose_product(BTreeSet::from([Owner::Body(other)]))?;
        let shell = operation.part()?.body(other)?.bounding;
        let mut batch = operation.batch()?;
        let body = batch.owner(Owner::Body(other))?;
        batch.remove_owner(body)?;
        let shell = batch.shell(shell)?;
        batch.remove_shell(shell)?;
        batch.materialize()?;
        operation.remove_unused()?;
        Ok::<_, OperationError>(())
    });
    assert!(
        matches!(removed, Err(OperationError::Access(_))),
        "{removed:?}"
    );
    assert_eq!(part.key(), key);
    assert_eq!(part.product_owners(), Ok(vec![Owner::Body(point)]));
}

/// The closed triangle (0, 0), (1, 0), (0, 1) on the XY plane.
fn triangle() -> Profile {
    let corners = [Point2::ZERO, Point2::X, Point2::Y];
    let curves = (0..3)
        .map(|i| {
            let (line, isometry) =
                crate::geometry::Line::between(&corners[i], &corners[(i + 1) % 3])
                    .expect("distinct corners");
            ProfileCurve {
                pcurve: Arc::new(Pcurve::new(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(isometry).expect("a rigid placement"),
                )),
                reversed: false,
            }
        })
        .collect();
    Profile {
        kind: ProfileKind::Sketch,
        plane: golf_spaces::Rigid::IDENTITY,
        wires: vec![ProfileWire {
            curves,
            closed: true,
        }],
    }
}

/// Where each curve of `profile` starts, in the part's frame.
fn profile_starts(profile: &Profile) -> Vec<Point3> {
    profile
        .wires
        .iter()
        .flat_map(|wire| &wire.curves)
        .map(|c| {
            let (from, to) = c.pcurve.domain();
            let p = c.pcurve.point(if c.reversed { to } else { from });
            profile.plane * Point3::new(p.0.x, p.0.y, 0.)
        })
        .collect()
}

fn edit_profiles(
    part: &mut Part,
    edit: impl FnOnce(&mut Batch<'_>) -> Result<Option<usize>, OperationError>,
) -> Option<ProfileKey> {
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        let index = edit(&mut batch)?;
        let result = batch.materialize()?;
        Ok::<_, OperationError>(index.map(|i| result.profiles()[i]))
    })
    .expect("the profiles change")
    .0
}

#[test]
fn a_profile_keeps_its_identity_through_replacement_moves_mirrors_and_scoped_edits() {
    let Square {
        mut part, sheet, ..
    } = square();
    let added = edit_profiles(&mut part, |batch| batch.add_profile(triangle()).map(Some))
        .expect("an added profile");
    let id = part.tracked_id(added).expect("the profile's identity");
    let sheet_id = part.tracked_id(sheet).expect("the sheet's identity");
    let up = golf_spaces::Rigid::new(Isometry3::from_parts(
        Point3::new(0., 0., 2.),
        golf_spaces::Rotation3::IDENTITY,
    ))
    .expect("a move");
    let raised = triangle().moved(up).expect("a moved triangle");
    edit_profiles(&mut part, |batch| {
        batch.replace_profile(added, raised.clone()).map(Some)
    });
    let [now] = resolved(&part, id)[..] else {
        panic!("one profile");
    };
    assert_eq!(now, added);
    assert_eq!(part.profile(now), Ok(&raised));

    part.edit(|operation| operation.move_by(up.raw()).map(|_| ()))
        .expect("the part moves");
    let [now] = resolved(&part, id)[..] else {
        panic!("one profile");
    };
    let at = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
    let near = golf_spaces::rounding::of(4.);
    let same = |found: Vec<Point3>, expected: [Point3; 3]| {
        found.len() == 3
            && found
                .iter()
                .zip(expected)
                .all(|(a, b)| (*a - b).length() <= near)
    };
    assert!(same(
        profile_starts(part.profile(now).expect("the moved profile")),
        [at(0., 0., 4.), at(1., 0., 4.), at(0., 1., 4.)]
    ));

    let mirror = crate::geometry::Mirror::new(Point3::ZERO, Vector3::Z).expect("a mirror");
    part.edit(|operation| operation.mirror_by(&mirror).map(|_| ()))
        .expect("the part mirrors");
    let [now] = resolved(&part, id)[..] else {
        panic!("one profile");
    };
    let mirrored = part.profile(now).expect("the mirrored profile");
    assert_eq!(mirrored.plane.rotation() * Vector3::Z, -Vector3::Z);
    // The loop keeps its sense about the plane's normal, which turned over: the reflected
    // triangle runs through its corners the other way.
    assert!(same(
        profile_starts(mirrored),
        [at(0., 0., -4.), at(0., 1., -4.), at(1., 0., -4.)]
    ));

    let [sheet] = resolved(&part, sheet_id)[..] else {
        panic!("one sheet");
    };
    part.edit(|operation| {
        operation.with_bodies(&[sheet], |op| {
            op.move_owner_by(Owner::Body(sheet), up.raw()).map(|_| ())
        })
    })
    .expect("the sheet moves on its own");
    assert_eq!(resolved(&part, id), vec![now]);

    let (fork, _) = part.fork().expect("a fork");
    assert_eq!(resolved(&fork, id), vec![now]);
    // A fork of every owner is a plain fork; one of some owners keeps no profile.
    add_point(&mut part);
    let [sheet] = resolved(&part, sheet_id)[..] else {
        panic!("one sheet");
    };
    let (subset, _) = part.fork_owners(&[Owner::Body(sheet)]).expect("a subset");
    assert_eq!(resolved(&subset, id), Vec::<ProfileKey>::new());

    edit_profiles(&mut part, |batch| batch.remove_profile(now).map(|()| None));
    assert_eq!(resolved(&part, id), Vec::<ProfileKey>::new());
    assert_eq!(part.profiles().count(), 0);
}
