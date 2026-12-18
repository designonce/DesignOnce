/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::part::Part;
use golf_modelling_api as api;
use golf_transfer::Change;
use golf_transfer::File;
use golf_transfer::Model;
use golf_transfer::Options;
use golf_transfer::PartChange;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn model(part: &Arc<Part>) -> std::result::Result<Model, golf_transfer::Error> {
    let (part, _) = golf_transfer::Part::from_part(part, &Options::default())?;
    Ok(Model {
        parts: vec![part],
        ..Model::default()
    })
}

type Edited = (Arc<Part>, Arc<Part>, golf_core::part::OperationRecord);

/// The cuboid, the cuboid with one face recoloured, and the record of that edit.
fn recoloured() -> std::result::Result<Edited, Box<dyn std::error::Error>> {
    let before = Arc::new(api::Part::cuboid(10., 8., 6., None)?.part().fork()?.0);
    let face = before.faces().next().expect("a cuboid has faces").0;
    let mut after = before.fork()?.0;
    let (record, _) = after.edit(|operation| {
        let mut edit = operation.batch()?;
        let face = edit.face(face)?;
        edit.set_face_colour(
            face,
            Some(golf_core::geometry::Colour {
                red: 1.,
                green: 0.,
                blue: 0.,
                alpha: None,
            }),
        )?;
        edit.materialize()?;
        operation.report()
    })?;
    let after = std::sync::Arc::new(after);
    Ok((before, after, record))
}

#[test]
fn unchanged_part_gives_an_empty_change() -> Result {
    let part = api::Part::cuboid(1., 2., 3., None)?.retained_part();
    let (change, _) = PartChange::between(&part, &part, &Options::default())?;
    assert_eq!(change.removed, golf_transfer::Removed::default());
    assert!(change.added.faces.is_empty() && change.added.edges.is_empty());
    Ok(())
}

#[test]
fn a_recolour_keeps_the_face_record() -> Result {
    let (before, after, _) = recoloured()?;
    let (change, _) = PartChange::between(&before, &after, &Options::default())?;
    assert!(change.removed.faces.is_empty());
    assert!(change.added.faces.is_empty());
    assert_eq!(change.face_colours.len(), 1);
    assert!(change.removed.edges.is_empty());
    assert!(change.added.edges.is_empty());
    Ok(())
}

#[test]
fn an_applied_change_gives_the_new_model() -> Result {
    let (before, after, _) = recoloured()?;
    let (change, _) = PartChange::between(&before, &after, &Options::default())?;
    let change = Change {
        parts: vec![change],
        record: None,
        ..Default::default()
    };
    let bytes = File::Change {
        change: Box::new(change),
    }
    .to_bytes()?;
    let File::Change { change } = File::from_bytes(&bytes)? else {
        panic!("a change was written");
    };
    let mut applied = model(&before)?;
    applied.apply(&change)?;
    let want = Model {
        assembly: applied.assembly.clone(),
        ..model(&after)?
    };
    assert_eq!(applied, want);
    let ids = |m: &Model| {
        let mut ids = m.parts[0].faces.iter().map(|f| f.id).collect::<Vec<_>>();
        ids.sort();
        ids
    };
    assert_eq!(ids(&applied), ids(&want));
    let (read, _) = applied.parts[0].to_part()?;
    assert_eq!(read.faces().count(), after.faces().count());
    Ok(())
}

#[test]
fn the_record_is_carried() -> Result {
    let (_, _, record) = recoloured()?;
    let record = golf_transfer::Record::from_kernel(&record);
    assert_eq!(record.changed.len(), 1);
    assert!(record.changed[0].starts_with("Face("));
    Ok(())
}

#[test]
fn assembly_changes_keep_actual_leaf_ids_and_stale_changes_roll_back() -> Result {
    use golf_core::part::Assembly;
    use golf_core::part::PlacedBody;
    use golf_spaces::typed::Isometry;

    let mut part = api::Part::cuboid(2., 3., 4., None)?.part().fork()?.0;
    let original = Arc::new(part.snapshot()?);
    let first = original.bodies().next().expect("body").0;
    let mut before = Assembly::new();
    let source = before.store_part(original.clone())?;
    let root = before.root_key();
    let leaf = PlacedBody {
        part: source,
        owner: golf_core::part::Owner::Body(first),
        name: "shared".into(),
        colour: None,
        placement: Isometry::identity(),
    };
    let a = before.place_body(root, leaf.clone())?;
    let b = before.place_body(root, leaf)?;
    let mut after = before.clone();
    let record = part.edit_with_report(|op| {
        op.move_by(&golf_spaces::Isometry3::translation(3., 0., 0.))
            .map(|_| ())
    })?;
    let target = Arc::new(part);
    after.replace_part_for(source, target, &record.revisions, &[a])?;
    after.set_leaf_placement(
        b,
        Isometry::translation_by(0., 5., 0.).expect("finite fixture placement"),
    )?;
    let options = Options::default();
    let change = Change::between_assemblies(&before, &after, &options)?;
    let model = Model::from_assembly(&before, &options)?;
    let mut replayed = model.clone();
    replayed.apply(&change)?;
    let expected = File::Model {
        model: Box::new(Model::from_assembly(&after, &options)?),
    }
    .to_bytes()?;
    assert_eq!(
        File::Model {
            model: Box::new(replayed.clone())
        }
        .to_bytes()?,
        expected
    );
    let snapshot = replayed.clone();
    assert!(replayed.apply(&change).is_err());
    assert_eq!(replayed, snapshot);

    let mut moved = before.clone();
    moved.set_leaf_placement(
        a,
        Isometry::translation_by(7., 0., 0.).expect("finite fixture placement"),
    )?;
    let change = Change::between_assemblies(
        &before,
        &moved,
        &Options {
            meshes: Some(golf_core::mesh::Tolerance::new(0.1, 0.3)),
        },
    )?;
    let edits = change.occurrences.as_ref().expect("occurrence message");
    assert!(edits.added_parts.is_empty());
    assert!(change.parts.is_empty());
    assert_eq!(edits.leaves.len(), 1);
    let mut replayed = model;
    replayed.apply(&change)?;
    assert_eq!(
        File::Model {
            model: Box::new(replayed)
        }
        .to_bytes()?,
        File::Model {
            model: Box::new(Model::from_assembly(&moved, &options)?)
        }
        .to_bytes()?
    );
    Ok(())
}

#[test]
fn a_native_placement_keeps_an_empty_group_unchanged() -> Result {
    let group = api::Group {
        name: "empty".into(),
        members: vec![],
    };
    let bytes = api::export_transfer(&group, 0.1, 15.)?;
    let File::Model { mut model } = File::from_bytes(&bytes)? else {
        panic!("group export");
    };
    assert_eq!(model.script_uses, Some(vec![]));
    assert_eq!(model.layout, None);

    let before = model.read_assembly()?.assembly;
    let mut after = before.clone();
    let cube = api::Part::cuboid(2., 2., 2., None)?;
    let owner = cube.part().bodies().next().expect("a cube has a body").0;
    let part = after.store_part(cube.retained_part())?;
    after.place_body(
        after.root_key(),
        golf_core::part::PlacedBody {
            part,
            owner: golf_core::part::Owner::Body(owner),
            name: "cube".into(),
            colour: None,
            placement: golf_spaces::typed::Isometry::identity(),
        },
    )?;
    let options = Options::default();
    let change = Change::between_assemblies(&before, &after, &options)?;
    let mut native = Model::from_assembly(&before, &options)?;
    native.apply(&change)?;
    assert_eq!(native, Model::from_assembly(&after, &options)?);

    assert!(matches!(
        model.apply(&change),
        Err(golf_transfer::Error::Change(
            golf_transfer::ChangeError::NativeChange
        ))
    ));
    assert_eq!(File::Model { model }.to_bytes()?, bytes);
    Ok(())
}

#[test]
fn public_transfer_excludes_detached_definitions() -> Result {
    use golf_transfer::AssemblyDefinition;
    use golf_transfer::AssemblyLayout;
    use golf_transfer::Definition;
    use golf_transfer::PlacementRecord;

    let use_of = |target| PlacementRecord {
        occurrence_id: Default::default(),
        target,
        location: Default::default(),
        name: None,
        colour: None,
        bodies: None,
    };
    let cube = Arc::new(api::Part::cuboid(1., 2., 3., None)?);
    let empty_part = golf_core::part::Operation::construction()?.commit()?.0;
    let empty_part = Arc::new(api::Part::from_part(empty_part)?);
    let empty_assembly = AssemblyDefinition {
        occurrence_id: Default::default(),
        name: "empty assembly".into(),
        children: vec![],
    };
    let with_detached = api::AssemblyModel {
        parts: vec![
            cube.clone(),
            Arc::new(api::Part::cuboid(4., 5., 6., None)?),
            empty_part.clone(),
        ],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: vec![
                AssemblyDefinition {
                    occurrence_id: Default::default(),
                    name: "detached assembly".into(),
                    children: vec![use_of(Definition::Part(1))],
                },
                empty_assembly.clone(),
                AssemblyDefinition {
                    occurrence_id: Default::default(),
                    name: "module".into(),
                    children: vec![
                        use_of(Definition::Part(2)),
                        use_of(Definition::Part(0)),
                        use_of(Definition::Assembly(1)),
                    ],
                },
            ],
            roots: vec![
                use_of(Definition::Assembly(2)),
                use_of(Definition::Assembly(2)),
            ],
        },
    };
    let mut layout = with_detached.layout.clone();
    layout.assemblies.remove(0);
    layout.assemblies[1].children[0].target = Definition::Part(1);
    layout.assemblies[1].children[2].target = Definition::Assembly(0);
    for placement in &mut layout.roots {
        placement.target = Definition::Assembly(1);
    }
    let reachable = api::AssemblyModel {
        parts: vec![cube, empty_part],
        layout,
    };

    for preserve_ids in [true, false] {
        assert_eq!(
            with_detached.export_transfer(0.1, 15., preserve_ids)?,
            reachable.export_transfer(0.1, 15., preserve_ids)?
        );
    }
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    with_detached.write_view_transfer(&mut actual, 0.1, 15.)?;
    reachable.write_view_transfer(&mut expected, 0.1, 15.)?;
    assert_eq!(actual, expected);
    let imported = api::AssemblyTransferImport::read(&actual)?;
    assert_eq!(imported.model.layout, reachable.layout);
    assert_eq!(imported.model.parts.len(), 2);
    assert_eq!(imported.model.parts[0].num_solids(), 1);
    assert_eq!(imported.model.parts[1].num_solids(), 0);
    Ok(())
}

#[test]
fn replacing_a_definition_at_the_same_view_row_requires_a_refresh() -> Result {
    let view = |width| -> std::result::Result<Model, Box<dyn std::error::Error>> {
        let graph = api::AssemblyModel {
            parts: vec![Arc::new(api::Part::cuboid(width, 2., 3., None)?)],
            layout: golf_transfer::AssemblyLayout {
                name: "model".into(),
                roots: vec![golf_transfer::PlacementRecord {
                    occurrence_id: Default::default(),
                    target: golf_transfer::Definition::Part(0),
                    location: Default::default(),
                    name: None,
                    colour: None,
                    bodies: None,
                }],
                ..Default::default()
            },
        };
        let mut bytes = Vec::new();
        graph.write_view_transfer(&mut bytes, 0.1, 15.)?;
        let File::Model { model } = File::from_bytes(&bytes)? else {
            panic!("assembly view");
        };
        Ok(*model)
    };
    let source = view(1.)?;
    let target = view(4.)?;
    assert_eq!(
        source.parts[0].ownership.part,
        target.parts[0].ownership.part
    );
    assert!(matches!(
        Change::between_authored_models(&source, &target),
        Err(golf_transfer::Error::Change(
            golf_transfer::ChangeError::RefreshRequired
        ))
    ));
    Ok(())
}

#[test]
fn an_occurrence_change_that_adds_or_reorders_parts_clears_the_slot_table() -> Result {
    use golf_transfer::AssemblyLayout;
    use golf_transfer::Definition;
    use golf_transfer::PlacementRecord;

    let use_of = |index| PlacementRecord {
        occurrence_id: Default::default(),
        target: Definition::Part(index),
        location: Default::default(),
        name: None,
        colour: None,
        bodies: None,
    };
    let mut graph = api::AssemblyModel {
        parts: vec![Arc::new(api::Part::cuboid(1., 2., 3., None)?)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            roots: vec![use_of(0)],
            ..AssemblyLayout::default()
        },
    };
    let snapshot =
        |graph: &api::AssemblyModel| -> std::result::Result<_, Box<dyn std::error::Error>> {
            let File::Model { model } = File::from_bytes(&graph.export_transfer(0.1, 15., true)?)?
            else {
                panic!("saved assembly export");
            };
            assert_eq!(
                model.script_slots.as_ref().map(Vec::len),
                Some(graph.parts.len())
            );
            Ok(model)
        };
    let before = snapshot(&graph)?;
    graph
        .parts
        .push(Arc::new(api::Part::cuboid(4., 5., 6., None)?));
    graph.layout.roots.push(use_of(1));
    let after = snapshot(&graph)?;
    let mut reordered = after.clone();
    reordered.parts.reverse();
    let layout = reordered.layout.as_mut().expect("authored snapshot");
    layout.roots[0].target = Definition::Part(1);
    layout.roots[1].target = Definition::Part(0);

    for (source, mut target) in [(before, after.clone()), (after, reordered)] {
        let change = Change::between_authored_models(&source, &target)?;
        let mut applied = source;
        applied.apply(&change)?;
        target.script_slots = None;
        assert_eq!(applied, target);
        File::Model { model: applied }.to_bytes()?;
    }
    Ok(())
}

#[test]
fn successive_splits_replay_and_restore_every_retired_id() -> Result {
    use golf_core::part::Assembly;
    use golf_core::part::PlacedBody;
    use golf_spaces::typed::Isometry;

    let mut part = api::Part::cuboid(8., 2., 2., None)?;
    let mut cutter = api::Part::cuboid(1., 6., 6., None)?;
    let shift = part.centre()? - cutter.centre()?;
    cutter.move_by(
        &api::Location::translation(shift.x, shift.y, shift.z).expect("finite location"),
    )?;
    part.cut(&cutter)?;
    let bodies: Vec<_> = part.part().bodies().map(|(key, _)| key).collect();
    assert_eq!(bodies.len(), 2);
    let mut before = Assembly::new();
    let key = before.store_part(part.retained_part())?;
    let empty = before.clone();
    let leaf = before.place_body(
        before.root_key(),
        PlacedBody {
            part: key,
            owner: golf_core::part::Owner::Body(bodies[0]),
            placement: Isometry::identity(),
            name: "independent name".into(),
            colour: None,
        },
    )?;
    let mut after = before.clone();
    let owners = bodies
        .iter()
        .copied()
        .map(golf_core::part::Owner::Body)
        .collect::<Vec<_>>();
    let (_, first) = after.retarget_leaf(leaf, key, &owners)?;
    let (_, second) = after.retarget_leaf(first[0], key, &owners)?;
    let options = Options::default();
    let mut placed_then_split = Model::from_assembly(&empty, &options)?;
    placed_then_split.apply(&Change::between_assemblies(&empty, &after, &options)?)?;
    assert_eq!(
        File::Model {
            model: Box::new(placed_then_split)
        }
        .to_bytes()?,
        File::Model {
            model: Box::new(Model::from_assembly(&after, &options)?)
        }
        .to_bytes()?
    );
    let original = Model::from_assembly(&before, &options)?;
    let change = Change::between_assemblies(&before, &after, &options)?;
    let mut replay = original.clone();
    replay.apply(&change)?;
    let expected = Model::from_assembly(&after, &options)?;
    assert_eq!(
        File::Model {
            model: Box::new(replay.clone())
        }
        .to_bytes()?,
        File::Model {
            model: Box::new(expected)
        }
        .to_bytes()?
    );
    let loaded = replay.read_assembly()?.assembly;
    assert_eq!(loaded.split_replacements(leaf), Some(first.as_slice()));
    assert_eq!(loaded.split_replacements(first[0]), Some(second.as_slice()));
    let assembly = &original.assembly;
    for orphan in [false, true] {
        let mut bad = Change::between_assemblies(&before, &before, &options)?;
        let edits = bad.occurrences.as_mut().expect("assembly change");
        let root = assembly.nodes[0].clone();
        let mut node = root.clone();
        if orphan {
            node.id.index += 1;
            node.children.clear();
            edits.nodes.push((None, Some(node)));
        } else {
            node.children.push(node.children[0]);
            edits.nodes.push((Some(root), Some(node)));
        }
        let mut untouched = original.clone();
        assert!(untouched.apply(&bad).is_err());
        assert_eq!(untouched, original);
    }
    for case in 0..4 {
        let mut bad = Change::between_assemblies(&before, &before, &options)?;
        let edits = bad.occurrences.as_mut().expect("assembly change");
        let leaf = assembly.leaves[0].clone();
        match case {
            0 => {
                let mut changed = leaf.clone();
                changed.colour = Some(golf_transfer::Colour {
                    rgb: [2., 0., 0.],
                    alpha: None,
                });
                edits.leaves.push((Some(leaf), Some(changed)));
            }
            1 => {
                let mut child = assembly.nodes[0].clone();
                child.id = golf_transfer::Id {
                    index: 2,
                    version: 2,
                };
                child.children.clear();
                let mut root = assembly.nodes[0].clone();
                root.children.push(golf_transfer::Child::Node(child.id));
                edits
                    .nodes
                    .push((Some(assembly.nodes[0].clone()), Some(root)));
                edits.nodes.push((None, Some(child)));
            }
            _ => {
                let golf_transfer::LeafId::Assembly(mut id) = leaf.id else {
                    panic!("assembly leaf");
                };
                if case == 2 {
                    id.version += 2;
                } else {
                    id.index += 2;
                }
                edits.steps.push(golf_transfer::SuccessorStep {
                    created: vec![],
                    successors: vec![(golf_transfer::LeafId::Assembly(id), vec![])],
                });
            }
        }
        let mut untouched = original.clone();
        assert!(untouched.apply(&bad).is_err());
        assert_eq!(untouched, original);
        untouched.read_assembly()?;
        untouched.apply(&change)?;
        assert_eq!(untouched, replay);
    }
    Ok(())
}

#[test]
fn one_tool_cutting_two_targets_preserves_both_placed_owners() -> Result {
    use golf_core::geometry::Colour;
    use golf_core::part::Assembly;
    use golf_core::part::PlacedBody;
    use golf_spaces::typed::Isometry;
    let mut beam = api::Part::cuboid(4., 4., 4., None)?;
    let other = api::Part::cuboid(
        4.,
        4.,
        4.,
        Some(&api::Location::translation(10., 0., 0.).expect("finite location")),
    )?;
    beam.fuse(&other)?;
    let red = Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let blue = Colour {
        red: 0.,
        green: 0.,
        blue: 1.,
        alpha: None,
    };
    let mut part = beam.part().fork()?.0;
    let keys: Vec<_> = part.bodies().map(|(key, _)| key).collect();
    part.edit(
        |op| -> std::result::Result<(), golf_core::part::OperationError> {
            let mut batch = op.batch()?;
            for (&key, colour) in keys.iter().zip([red, blue]) {
                let body = batch.body(key)?;
                batch.set_body_colour(body, Some(colour))?;
            }
            batch.materialize()?;
            Ok(())
        },
    )?;
    let mut target = api::Part::from_part(part)?;
    let before = target.snapshot();
    let bar = api::Part::cuboid(
        30.,
        1.,
        1.,
        Some(&api::Location::translation(5., 0., 0.).expect("finite location")),
    )?;
    target.cut(&bar)?;
    let record = target.debug_record().expect("cut record");
    let mut source = Assembly::new();
    let source_key = source.store_part(before.retained_part())?;
    for (i, (old, body)) in before.part().bodies().enumerate() {
        let (next, successor) = target
            .part()
            .bodies()
            .find(|(key, _)| key.index() == old.index())
            .expect("revised body");
        assert!(record.changed_keys.contains(&next.into()));
        assert_eq!(successor.colour, body.colour);
        let sources = |operand: usize| {
            record.body_operands[operand]
                .iter()
                .filter(|s| s.entity == next.into())
                .map(|s| (s.part, s.from))
                .collect::<Vec<_>>()
        };
        assert_eq!(sources(0), [(before.part().key(), old.into())]);
        assert_eq!(
            sources(1),
            [(
                bar.part().key(),
                bar.part().bodies().next().expect("tool body").0.into()
            )]
        );
        source.place_body(
            source.root_key(),
            PlacedBody {
                owner: golf_core::part::Owner::Body(old),
                part: source_key,
                name: format!("use {i}"),
                colour: None,
                placement: Isometry::translation_by(0., 0., i as f64 * 7.)
                    .expect("finite fixture placement"),
            },
        )?;
    }
    let mut fresh = source.clone();
    let target_key = fresh.store_part(target.retained_part())?;
    for instance in source.body_instances() {
        let old = source
            .placed_body(instance.key)?
            .owner
            .body()
            .expect("a leaf of a body");
        let next = target
            .part()
            .bodies()
            .find(|(key, _)| key.index() == old.index())
            .expect("revised body")
            .0;
        fresh.retarget_leaf(
            instance.key,
            target_key,
            &[golf_core::part::Owner::Body(next)],
        )?;
    }
    let options = Options {
        meshes: Some(golf_core::mesh::Tolerance::new(0.1, 15_f64.to_radians())),
    };
    let mut model = Model::from_assembly(&source, &options)?;
    let File::Change { change } =
        File::from_bytes(&api::transfer_change(&before, &target, 0.1, 15.)?)?
    else {
        return Err("expected change".into());
    };
    model.apply(&change)?;
    assert_eq!(
        File::Model {
            model: Box::new(model)
        }
        .to_bytes()?,
        File::Model {
            model: Box::new(Model::from_assembly(&fresh, &options)?)
        }
        .to_bytes()?
    );
    Ok(())
}

#[test]
fn removed_placement_stays_retired_across_reload_and_another_split() -> Result {
    use golf_core::part::Assembly;
    use golf_core::part::PlacedBody;
    use golf_spaces::typed::Isometry;
    let mut part = api::Part::cuboid(8., 2., 2., None)?;
    let other = api::Part::cuboid(
        2.,
        2.,
        2.,
        Some(&api::Location::translation(20., 0., 0.).expect("finite location")),
    )?;
    part.fuse(&other)?;
    let before = part.snapshot();
    let mut assembly = Assembly::new();
    let key = assembly.store_part(before.retained_part())?;
    let mut ids = Vec::new();
    for (body, _) in before.part().bodies() {
        ids.push(assembly.place_body(
            assembly.root_key(),
            PlacedBody {
                part: key,
                owner: golf_core::part::Owner::Body(body),
                name: "placed".into(),
                colour: None,
                placement: Isometry::identity(),
            },
        )?);
    }
    let mut model = Model::from_assembly(
        &assembly,
        &Options {
            meshes: Some(golf_core::mesh::Tolerance::new(0.1, 15_f64.to_radians())),
        },
    )?;
    let enclosing = api::Part::cuboid(
        5.,
        5.,
        5.,
        Some(&api::Location::translation(20., 0., 0.).expect("finite location")),
    )?;
    part.cut(&enclosing)?;
    let alone = part.snapshot();
    let cutter = api::Part::cuboid(1., 6., 6., None)?;
    part.cut(&cutter)?;
    let mut removed = None;
    for (old, new) in [(&before, &alone), (&alone, &part)] {
        let File::Change { change } = File::from_bytes(&api::transfer_change(old, new, 0.1, 15.)?)?
        else {
            return Err("expected delta".into());
        };
        let changes = model.apply(&change)?;
        if removed.is_none() {
            removed = changes
                .iter()
                .find(|(_, next)| next.is_empty())
                .map(|(id, _)| *id);
            assert!(removed.is_some());
        }
        let bytes = File::Model {
            model: Box::new(model),
        }
        .to_bytes()?;
        let File::Model { model: next } = File::from_bytes(&bytes)? else {
            return Err("expected model".into());
        };
        model = *next;
        let restored = model.read_assembly()?.assembly;
        let old = ids
            .iter()
            .copied()
            .find(|id| Some((*id).into()) == removed)
            .expect("removed leaf");
        assert!(restored.placed_body(old).is_err());
        assert_eq!(restored.split_replacements(old), Some([].as_slice()));
        assert_eq!(restored.body_instances().len(), new.bodies().len());
    }
    Ok(())
}

#[test]
fn renaming_the_part_preserves_a_single_independently_named_leaf() -> Result {
    let mut part = api::Part::cuboid(1., 2., 3., None)?;
    let before = part.snapshot();
    let mut assembly = golf_core::part::Assembly::new();
    let key = assembly.store_part(before.retained_part())?;
    let body = before.part().bodies().next().expect("cuboid body").0;
    let leaf = assembly.place_body(
        assembly.root_key(),
        golf_core::part::PlacedBody {
            part: key,
            owner: golf_core::part::Owner::Body(body),
            name: "mounting plate".into(),
            placement: golf_spaces::typed::Isometry::identity(),
            colour: None,
        },
    )?;
    let options = Options {
        meshes: Some(golf_core::mesh::Tolerance::new(0.1, 15_f64.to_radians())),
    };
    let bytes = File::Model {
        model: Box::new(Model::from_assembly(&assembly, &options)?),
    }
    .to_bytes()?;
    part.set_name("stock")?;
    let target = assembly.store_part(part.retained_part())?;
    let body = part.part().bodies().next().expect("renamed cuboid body").0;
    assembly.retarget_leaf(leaf, target, &[golf_core::part::Owner::Body(body)])?;
    let replay =
        api::apply_transfer_change(&bytes, &api::transfer_change(&before, &part, 0.1, 15.)?)?;
    let expected = File::Model {
        model: Box::new(Model::from_assembly(&assembly, &options)?),
    }
    .to_bytes()?;
    assert_eq!(replay, expected);
    assert_eq!(assembly.placed_body(leaf)?.name, "mounting plate");
    Ok(())
}

#[test]
fn a_split_and_a_rename_compose_for_each_placed_use() -> Result {
    let options = Options {
        meshes: Some(golf_core::mesh::Tolerance::new(0.1, 15_f64.to_radians())),
    };
    for count in [1, 2] {
        let mut beam = api::Part::cuboid(8., 2., 2., None)?;
        let before = beam.snapshot();
        let mut assembly = golf_core::part::Assembly::new();
        let key = assembly.store_part(before.retained_part())?;
        let body = before.part().bodies().next().expect("beam body").0;
        let mut leaves = Vec::new();
        for i in 0..count {
            leaves.push(
                assembly.place_body(
                    assembly.root_key(),
                    golf_core::part::PlacedBody {
                        part: key,
                        owner: golf_core::part::Owner::Body(body),
                        name: format!("beam {i}"),
                        colour: None,
                        placement: golf_spaces::typed::Isometry::translation_by(
                            0.,
                            7. * f64::from(i),
                            0.,
                        )
                        .expect("finite fixture placement"),
                    },
                )?,
            );
        }
        let bytes = File::Model {
            model: Box::new(Model::from_assembly(&assembly, &options)?),
        }
        .to_bytes()?;
        beam.cut(&api::Part::cuboid(1., 6., 6., None)?)?;
        let split = beam.snapshot();
        let intermediate =
            api::apply_transfer_change(&bytes, &api::transfer_change(&before, &beam, 0.1, 15.)?)?;
        beam.set_name("beam")?;
        let staged = api::apply_transfer_change(
            &intermediate,
            &api::transfer_change(&split, &beam, 0.1, 15.)?,
        )?;
        let combined =
            api::apply_transfer_change(&bytes, &api::transfer_change(&before, &beam, 0.1, 15.)?)?;
        let target = assembly.store_part(beam.retained_part())?;
        let successors = beam
            .part()
            .bodies()
            .map(|(key, _)| golf_core::part::Owner::Body(key))
            .collect::<Vec<_>>();
        assert_eq!(successors.len(), 2);
        for leaf in leaves {
            assembly.retarget_leaf(leaf, target, &successors)?;
        }
        let expected = File::Model {
            model: Box::new(Model::from_assembly(&assembly, &options)?),
        }
        .to_bytes()?;
        assert_eq!(combined, staged);
        assert_eq!(combined, expected);
    }
    Ok(())
}

#[test]
fn missing_body_history_fails_before_writing_a_change() -> Result {
    let a = api::Part::cuboid(8., 2., 2., None)?;
    let b = api::Part::cuboid(8., 2., 2., None)?;
    let error = PartChange::between(a.part(), b.part(), &Options::default())
        .expect_err("independent streams");
    assert!(error.to_string().contains("missing body successor history"));
    Ok(())
}

#[test]
fn occurrence_fixtures_reject_invalid_changes_before_installation() -> Result {
    let source = include_bytes!("occurrences/two.golf");
    let placed =
        api::apply_transfer_change(source, include_bytes!("occurrences/place-and-split.golf"))?;
    assert_eq!(api::import_transfer(&placed)?.num_parts(), 4);
    for invalid in [
        include_bytes!("occurrences/mixed-0.golf").as_slice(),
        include_bytes!("occurrences/mixed-2.golf"),
        include_bytes!("occurrences/reuse.golf"),
        include_bytes!("occurrences/missing-retirement.golf"),
        include_bytes!("occurrences/adjacent.golf"),
    ] {
        assert!(api::apply_transfer_change(source, invalid).is_err());
        let valid = api::apply_transfer_change(source, include_bytes!("occurrences/delete.golf"))?;
        assert_eq!(api::import_transfer(&valid)?.num_parts(), 1);
    }
    let placed = api::apply_transfer_change(source, include_bytes!("occurrences/place.golf"))?;
    let removed = api::apply_transfer_change(&placed, include_bytes!("occurrences/remove.golf"))?;
    assert_eq!(
        removed,
        api::apply_transfer_change(source, include_bytes!("occurrences/place-remove.golf"))?
    );
    let start = include_bytes!("occurrences/start.golf");
    for bad in [
        include_bytes!("occurrences/even.golf").as_slice(),
        include_bytes!("occurrences/zero.golf"),
    ] {
        assert!(api::apply_transfer_change(start, bad).is_err());
    }
    let mid = api::apply_transfer_change(start, include_bytes!("occurrences/retarget.golf"))?;
    let File::Model { mut model } = File::from_bytes(include_bytes!("occurrences/beam.golf"))?
    else {
        panic!("beam model")
    };
    let original = model.clone();
    let File::Change { change: invalid } =
        File::from_bytes(include_bytes!("occurrences/bad-terminal.golf"))?
    else {
        panic!("invalid last step")
    };
    assert!(matches!(
        model.apply(&invalid),
        Err(golf_transfer::Error::Change(
            golf_transfer::ChangeError::MissingTerminalBody
        ))
    ));
    assert_eq!(model, original);
    let File::Change { change: valid } =
        File::from_bytes(include_bytes!("occurrences/two-cuts.golf"))?
    else {
        panic!("combined cuts")
    };
    model.apply(&valid)?;
    assert_eq!(model.read_assembly()?.assembly.body_instances().len(), 3);
    let end = api::apply_transfer_change(&mid, include_bytes!("occurrences/cut.golf"))?;
    let File::Model { model } = File::from_bytes(&end)? else {
        panic!("expected model")
    };
    model.read_assembly()?;
    let tree = model.assembly;
    let k = |index, version| golf_transfer::LeafId::Assembly(golf_transfer::Id { index, version });
    assert_eq!(
        tree.retired,
        vec![
            (k(1, 1), vec![k(1, 3), k(3, 1)]),
            (k(1, 3), vec![k(1, 5), k(4, 1)]),
            (k(2, 1), vec![k(2, 3), k(5, 1)])
        ]
    );
    Ok(())
}

#[test]
fn combined_cuts_preserve_every_intermediate_leaf_identity() -> Result {
    let mut beam = api::Part::cuboid(8., 2., 2., None)?;
    let original = beam.snapshot();
    let mut assembly = golf_core::part::Assembly::new();
    let part = assembly.store_part(beam.retained_part())?;
    let first = assembly.place_body(
        assembly.root_key(),
        golf_core::part::PlacedBody {
            part,
            owner: golf_core::part::Owner::Body(beam.part().bodies().next().expect("beam body").0),
            name: "beam".into(),
            colour: None,
            placement: golf_spaces::typed::Isometry::identity(),
        },
    )?;
    let source = File::Model {
        model: Box::new(Model::from_assembly(&assembly, &Options::default())?),
    }
    .to_bytes()?;
    beam.cut(&api::Part::cuboid(1., 6., 6., None)?)?;
    let middle = beam.snapshot();
    let once = api::apply_transfer_change(
        &source,
        &api::transfer_change(&original, &middle, 0.1, 15.)?,
    )?;
    beam.cut(&api::Part::cuboid(
        0.5,
        6.,
        6.,
        Some(&api::Location::translation(-2., 0., 0.).expect("finite location")),
    )?)?;
    let sequential =
        api::apply_transfer_change(&once, &api::transfer_change(&middle, &beam, 0.1, 15.)?)?;
    let combined =
        api::apply_transfer_change(&source, &api::transfer_change(&original, &beam, 0.1, 15.)?)?;
    assert_eq!(combined, sequential);
    let open = |bytes: &[u8]| -> std::result::Result<_, Box<dyn std::error::Error>> {
        let File::Model { model } = File::from_bytes(bytes)? else {
            panic!("model export")
        };
        Ok(model.read_assembly()?.assembly)
    };
    let (a, b) = (open(&combined)?, open(&sequential)?);
    assert_eq!(a.retired_leaves().count(), 2);
    let ids = std::iter::once(first).chain(
        b.retired_leaves()
            .flat_map(|(_, next)| next.iter().copied()),
    );
    for id in ids {
        assert_eq!(a.split_replacements(id), b.split_replacements(id));
        assert_eq!(
            a.placed_body(id).map(|l| l.owner),
            b.placed_body(id).map(|l| l.owner)
        );
    }
    Ok(())
}

#[test]
fn retained_materialized_versions_have_their_own_successor_intervals() -> Result {
    let input = api::Part::cuboid(1., 1., 1., None)?.part().fork()?.0;
    let before = input.snapshot()?;
    let mut op = golf_core::part::Operation::new(input)?;
    let mut current = before.bodies().next().expect("box body").0;
    let mut snapshots = Vec::new();
    for red in [0., 1.] {
        let mut batch = op.batch()?;
        let body = batch.body(current)?;
        batch.set_body_colour(
            body,
            Some(golf_core::geometry::Colour {
                red,
                green: 0.,
                blue: 0.,
                alpha: None,
            }),
        )?;
        current = batch.materialize()?.body(body)?;
        snapshots.push(op.snapshot()?);
    }
    let end = op.commit()?.0;
    let delta = |a: &Part, b: &Part| PartChange::between(a, b, &Options::default());
    let native = |a: &Part| -> std::result::Result<_, golf_transfer::Error> {
        let (mut change, warnings) = delta(a, &end)?;
        assert!(change.identity.take().is_some());
        Ok((change, warnings))
    };
    assert_eq!(delta(&before, &snapshots[1])?, native(&before)?);
    assert_eq!(delta(&snapshots[0], &snapshots[1])?, native(&snapshots[0])?);
    assert!(delta(&before, &snapshots[0]).is_ok());
    Ok(())
}

#[test]
fn allocation_history_is_independent_of_change_boundaries() -> Result {
    let source = include_bytes!("occurrences/two.golf");
    let apply = api::apply_transfer_change;
    let four = apply(source, include_bytes!("occurrences/four.golf"))?;
    assert!(apply(&four, include_bytes!("occurrences/three.golf")).is_err());
    assert!(apply(source, include_bytes!("occurrences/four-three.golf")).is_err());
    let removed = apply(&four, include_bytes!("occurrences/four-remove.golf"))?;
    assert!(apply(&removed, include_bytes!("occurrences/place.golf")).is_err());
    assert!(apply(source, include_bytes!("occurrences/four-remove-three.golf")).is_err());
    let third = apply(source, include_bytes!("occurrences/place.golf"))?;
    assert_eq!(
        apply(&third, include_bytes!("occurrences/place-four.golf"))?,
        apply(source, include_bytes!("occurrences/place-twice.golf"))?
    );
    Ok(())
}

#[test]
fn a_split_at_either_key_limit_preserves_the_model() -> Result {
    let File::Change { change } = File::from_bytes(include_bytes!("occurrences/two-cuts.golf"))?
    else {
        panic!("cut change")
    };
    for bytes in [
        include_bytes!("occurrences/last-slot.golf").as_slice(),
        include_bytes!("occurrences/last-generation.golf"),
    ] {
        let File::Model { mut model } = File::from_bytes(bytes)? else {
            panic!("beam model")
        };
        let old = model.clone();
        assert!(model.apply(&change).is_err());
        assert_eq!(model, old);
        assert_eq!(model.read_assembly()?.assembly.body_instances().len(), 1);
    }
    Ok(())
}

#[test]
fn a_change_from_a_version_the_model_lacks_or_moving_a_placed_product_needs_the_full_model()
-> Result {
    let mut part = api::Part::cuboid(1., 2., 3., None)?;
    let before = part.snapshot();
    let mut assembly = golf_core::part::Assembly::new();
    let key = assembly.store_part(before.retained_part())?;
    let body = before.part().bodies().next().expect("cuboid body").0;
    assembly.place_body(
        assembly.root_key(),
        golf_core::part::PlacedBody {
            part: key,
            owner: golf_core::part::Owner::Body(body),
            name: "block".into(),
            placement: golf_spaces::typed::Isometry::identity(),
            colour: None,
        },
    )?;
    let bytes = File::Model {
        model: Box::new(Model::from_assembly(&assembly, &Options::default())?),
    }
    .to_bytes()?;
    let kind = |result: api::Result<Vec<u8>>| result.map(|_| ()).map_err(|e| e.kind);

    // A second body joins the automatic product, which the tree's one leaf cannot follow.
    part.fuse(&api::Part::cuboid(
        1.,
        1.,
        1.,
        Some(&api::Location::translation(9., 0., 0.)?),
    )?)?;
    let grown = api::transfer_change(&before, &part, 0.1, 15.)?;
    assert_eq!(
        kind(api::apply_transfer_change(&bytes, &grown)),
        Err(api::ErrorKind::RefreshRequired)
    );
    // Choosing the first body alone keeps the product the leaf places.
    let first = part.bodies()[0];
    part.set_product(&[first], &[], &[])?;
    let chosen = api::transfer_change(&before, &part, 0.1, 15.)?;
    api::apply_transfer_change(&bytes, &chosen)?;

    // A change of another part, and one from a row of a view export, are from the wrong base.
    let other = api::Part::cuboid(4., 4., 4., None)?;
    let mut moved = other.fork()?;
    moved.move_by(&api::Location::translation(1., 0., 0.)?)?;
    let foreign = api::transfer_change(&other, &moved, 0.1, 15.)?;
    assert_eq!(
        kind(api::apply_transfer_change(&bytes, &foreign)),
        Err(api::ErrorKind::WrongBase)
    );
    let File::Change { mut change } = File::from_bytes(&chosen)? else {
        panic!("a part change");
    };
    change.parts[0].versions.source = golf_transfer::PartRevision::file_local(1);
    let local = File::Change { change }.to_bytes()?;
    assert_eq!(
        kind(api::apply_transfer_change(&bytes, &local)),
        Err(api::ErrorKind::WrongBase)
    );
    Ok(())
}

#[test]
fn a_view_replays_only_the_matching_definition_atomically() -> Result {
    let (before, after, _) = recoloured()?;
    let other = before.fork()?.0;
    let mut source = model(&before)?;
    source
        .parts
        .push(golf_transfer::Part::from_part(&other, &Options::default())?.0);
    source.identities = Some(vec![
        golf_transfer::DefinitionIds::from_part(&before, &source.parts[0])?,
        golf_transfer::DefinitionIds::from_part(&other, &source.parts[1])?,
    ]);
    for (i, part) in source.parts.iter_mut().enumerate() {
        part.ownership.part = golf_transfer::PartRevision::file_local(u64::try_from(i + 1)?);
    }
    let original = source.clone();
    let mut change = Change {
        parts: vec![PartChange::between(&before, &after, &Options::default())?.0],
        ..Default::default()
    };
    let identity = change.parts[0].identity.take();
    assert!(matches!(
        source.apply(&change),
        Err(golf_transfer::Error::Change(
            golf_transfer::ChangeError::RefreshRequired
        ))
    ));
    assert_eq!(source, original);
    change.parts[0].identity = identity;
    source.apply(&change)?;
    let updated = source.identities.as_ref().expect("view identities");
    assert_eq!(
        updated[0],
        golf_transfer::DefinitionIds::from_part(&after, &model(&after)?.parts[0])?
    );
    assert_eq!(updated[1], original.identities.expect("original")[1]);
    assert_eq!(source.parts[1], original.parts[1]);
    assert_eq!(
        source.parts[0].ownership.part,
        original.parts[0].ownership.part
    );
    Ok(())
}
