/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_modelling_api as api;
use golf_transfer::File;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn group() -> std::result::Result<api::Group, api::ModelError> {
    let mut cuboid = api::Part::cuboid(10., 8., 6., None)?;
    cuboid.set_name("block")?;
    let mut pin = api::Part::cylinder(2., 12., None)?;
    pin.set_name("pin")?;
    pin.move_by(&api::Location::translation(20., 0., 0.).expect("finite location"))?;
    Ok(api::Group {
        name: "assembly".into(),
        members: vec![
            api::Member::Part(Arc::new(cuboid.snapshot())),
            api::Member::Part(Arc::new(pin.snapshot())),
        ],
    })
}

// A fresh Group export starts a new assembly. Compare its geometry and placement data
// against replay after substituting the source assembly's independently checked identities.
fn same_group_export(base: &[u8], replay: &[u8], fresh: &[u8]) -> Result {
    let read = |bytes| match File::from_bytes(bytes)? {
        File::Model { model } => Ok(model),
        _ => Err(golf_transfer::Error::NotTransferFile),
    };
    let base = read(base)?;
    let replay = read(replay)?;
    let mut expected = read(fresh)?;
    let base_uses = base.script_uses.as_ref().expect("receiving group uses");
    let actual_uses = replay.script_uses.as_ref().expect("replayed group uses");
    let expected_uses = expected.script_uses.as_mut().expect("fresh group uses");
    assert_eq!(actual_uses.len(), base_uses.len());
    assert_eq!(actual_uses.len(), expected_uses.len());
    for ((base, actual), expected) in base_uses
        .iter()
        .zip(actual_uses)
        .zip(expected_uses.iter_mut())
    {
        assert_eq!(actual.occurrence_id, base.occurrence_id);
        assert_ne!(expected.occurrence_id, actual.occurrence_id);
        expected.occurrence_id = actual.occurrence_id;
    }
    assert_eq!(base.assembly.nodes.len(), replay.assembly.nodes.len());
    assert_eq!(replay.assembly.nodes.len(), expected.assembly.nodes.len());
    for ((base, actual), expected) in base
        .assembly
        .nodes
        .iter()
        .zip(&replay.assembly.nodes)
        .zip(&mut expected.assembly.nodes)
    {
        assert_eq!(actual.occurrence_id, base.occurrence_id);
        expected.occurrence_id = actual.occurrence_id;
    }
    for leaf in &mut expected.assembly.leaves {
        let golf_transfer::LeafId::Script(scope, _) = leaf.id else {
            panic!("expected a script leaf");
        };
        leaf.occurrence_id = expected_uses[scope as usize].occurrence_id;
    }
    assert_eq!(replay, expected);
    Ok(())
}

#[test]
fn exported_parts_import_with_their_ids() -> Result {
    let bytes = api::export_transfer(&group()?, 0.1, 15.)?;
    let read = api::import_transfer(&bytes)?;
    assert_eq!(
        read.parts
            .iter()
            .map(|p| p.name().map(str::to_owned))
            .collect::<Vec<_>>(),
        [Some("block".to_owned()), Some("pin".to_owned())]
    );
    for (i, part) in read.parts.iter().enumerate() {
        let faces = read
            .entity_rows(i)?
            .iter()
            .filter_map(|row| match row.entity {
                api::EntityHandle::Face(face) => Some(face.area(part)),
                _ => None,
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        assert_eq!(faces.len(), part.part().faces().count());
    }
    Ok(())
}

#[test]
fn a_recoloured_face_gives_a_change() -> Result {
    let mut after = api::Part::cuboid(10., 8., 6., None)?;
    let face = after.faces()[0];
    let before = after.snapshot();
    after.set_face_colour(
        &face,
        Some(golf_core::part::Colour {
            red: 1.,
            green: 0.,
            blue: 0.,
            alpha: None,
        }),
    )?;
    let bytes = api::transfer_change(&before, &after, 0.1, 15.)?;
    let File::Change { change } = File::from_bytes(&bytes)? else {
        panic!("a change was written");
    };
    let update = &change.parts[0];
    assert!(update.removed.faces.is_empty());
    assert!(update.added.faces.is_empty());
    assert_eq!(update.face_colours.len(), 1);
    assert_eq!(
        update.face_colours[0].0,
        golf_transfer::Id {
            index: face.debug_record_key().index,
            version: face.debug_record_key().version
        }
    );
    Ok(())
}

fn replay(before: &api::Part, after: &api::Part) -> Result {
    let group = api::Group {
        name: "model".into(),
        members: vec![api::Member::Part(Arc::new(before.snapshot()))],
    };
    let base = api::export_transfer(&group, 0.1, 15.)?;
    let change = api::transfer_change(before, after, 0.1, 15.)?;
    let result =
        api::import_transfer(&api::apply_transfer_change(&base, &change)?)?.fork_part(0)?;
    assert_eq!(result.bounding_box()?, after.bounding_box()?);
    assert_eq!(result.num_faces(), after.num_faces());
    assert!((result.volume()? - after.volume()?).abs() < 1e-9);
    Ok(())
}

#[test]
fn transfer_accepts_forward_versions_and_an_unedited_fork_of_the_source() -> Result {
    let mut part = api::Part::cuboid(2., 2., 2., None)?;
    let before = part.snapshot();
    let solid = part.solids()?.pop().expect("one solid");
    let mut fork = part.fork()?;
    fork.move_by(&api::Location::translation(0., 0., 0.).expect("finite location"))?;
    replay(&fork, &part)?;
    part.move_by(&api::Location::translation(1., 0., 0.).expect("finite location"))?;
    replay(&before, &part)?;
    replay(&fork, &part)?;
    replay(&solid, &part)?;
    fork.move_by(&api::Location::translation(0., 3., 0.).expect("finite location"))?;
    let unrelated = api::Part::cuboid(2., 2., 2., None)?;
    for (source, target) in [
        (&part, &before),
        (&fork, &part),
        (&part, &part),
        (&unrelated, &part),
    ] {
        let error = api::transfer_change(source, target, 0.1, 15.)
            .expect_err("these versions cannot describe a forward edit");
        assert_eq!(error.kind, api::ErrorKind::InvalidArgument);
        assert_eq!(error.operation, "transfer_change");
    }
    Ok(())
}

#[test]
fn a_repeated_part_exports_one_part_before_and_after_its_source_advances() -> Result {
    let mut source = api::Part::cuboid(1., 2., 3., None)?;
    let group = api::Group {
        name: String::new(),
        members: vec![
            api::Member::Part(Arc::new(source.snapshot())),
            api::Member::Part(Arc::new(source.snapshot())),
        ],
    };
    let check = || -> Result {
        let File::Model { model } = File::from_bytes(&api::export_transfer(&group, 0.1, 15.)?)?
        else {
            panic!("group exports a model")
        };
        assert_eq!(model.parts.len(), 1);
        assert_eq!(
            model
                .assembly
                .leaves
                .iter()
                .map(|p| p.part)
                .collect::<Vec<_>>(),
            [model.parts[0].ownership.part; 2]
        );
        Ok(())
    };
    check()?;
    source.move_by(&api::Location::translation(2., 0., 0.).expect("finite location"))?;
    check()
}

#[test]
fn a_forked_cut_accepts_only_its_recorded_operand_version() -> Result {
    let mut next = api::Part::cuboid(2., 2., 2., None)?;
    let before = next.snapshot();
    let tool = api::Part::cuboid(1., 1., 1., None)?;
    let mut after = api::Part::difference(&next, &[&tool])?;
    next.move_by(&api::Location::translation(10., 0., 0.).expect("finite location"))?;
    replay(&before, &after)?;
    for (source, target) in [(&next, &after), (&tool, &after), (&after, &before)] {
        let error = api::transfer_change(source, target, 0.1, 15.)
            .expect_err("the forked cut records the exact version of its left operand");
        assert_eq!(error.kind, api::ErrorKind::InvalidArgument);
    }
    after.set_name("cut")?;
    assert!(
        after
            .debug_record()
            .expect("the rename record")
            .made_keys
            .is_empty()
    );
    replay(&before, &after)?;
    assert_eq!(
        api::transfer_change(&next, &after, 0.1, 15.)
            .expect_err("different operand revision")
            .kind,
        api::ErrorKind::InvalidArgument
    );
    Ok(())
}

#[test]
fn transfer_rejects_an_uncommitted_or_revoked_candidate() -> Result {
    use golf_core::part::OperationError::IncompleteOwnership;
    use golf_transfer::Error::Operation;
    let mut incomplete = golf_core::part::Operation::construction()?;
    let mut batch = incomplete.batch()?;
    batch.add_vertex(golf_spaces::Point3::ZERO, golf_core::part::BASE_TOLERANCE)?;
    batch.materialize()?;
    let part = incomplete.part()?;
    assert!(
        matches!(golf_transfer::Part::from_part(part, &Default::default()),
        Err(Operation(IncompleteOwnership { part: key, .. })) if key == part.key())
    );
    let before = api::Part::cuboid(2., 2., 2., None)?;
    let mut operation = golf_core::part::Operation::new(before.part().fork()?.0)?;
    let mut batch = operation.batch()?;
    batch.set_colour(None)?;
    batch.materialize()?;
    let candidate = operation.snapshot()?;
    let first = candidate.snapshot()?;
    let second = candidate.snapshot()?;
    let check = |expected, saved| {
        assert!(
            matches!(golf_transfer::Part::from_part(&candidate, &Default::default()),
            Err(golf_transfer::Error::Operation(e)) if e == expected)
        );
        let error = api::Part::from_part(saved)
            .expect_err("a candidate cannot be exported as an accepted edit");
        assert_eq!(error.kind, api::ErrorKind::Failed);
        assert_eq!(error.operation, "from_part");
    };
    check(golf_core::part::OperationError::UnacceptedSource, first);
    drop(operation);
    check(golf_core::geometry::ContextError::Aborted.into(), second);
    Ok(())
}

#[test]
fn repeated_anonymous_and_already_updated_members_match_a_fresh_export() -> Result {
    let mut part = api::Part::cuboid(1., 2., 3., None)?;
    let before = part.snapshot();
    part.set_name("new")?;
    let group = |a: &api::Part, b: &api::Part| api::Group {
        name: "assembly".into(),
        members: [a, b]
            .into_iter()
            .map(|p| api::Member::Part(Arc::new(p.snapshot())))
            .collect(),
    };
    let change = api::transfer_change(&before, &part, 0.1, 15.)?;
    let fresh = api::export_transfer(&group(&part, &part), 0.1, 15.)?;
    for members in [
        group(&before, &before),
        group(&before, &part),
        group(&part, &before),
    ] {
        let initial = api::export_transfer(&members, 0.1, 15.)?;
        let replay = api::apply_transfer_change(&initial, &change)?;
        same_group_export(&initial, &replay, &fresh)?;
        assert_eq!(api::import_transfer(&replay)?.parts.len(), 2);
    }
    Ok(())
}

#[test]
fn replaying_cleared_colours_restores_inheritance() -> Result {
    let paint = golf_core::part::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let base = golf_core::part::Colour { green: 1., ..paint };
    let mut part = api::Part::cuboid(1., 2., 3., None)?;
    part.set_colour(Some(base))?;
    let face = part.faces()[0];
    let group = api::Group {
        name: String::new(),
        members: vec![api::Member::Part(Arc::new(part.snapshot()))],
    };
    let mut bytes = api::export_transfer(&group, 0.1, 15.)?;
    for (own, part_colour) in [(Some(paint), Some(base)), (None, Some(base)), (None, None)] {
        let before = part.snapshot();
        if part.colour() == part_colour {
            part.set_face_colour(&face, own)?;
        } else {
            part.set_colour(part_colour)?;
        }
        bytes =
            api::apply_transfer_change(&bytes, &api::transfer_change(&before, &part, 0.1, 15.)?)?;
        let read = api::import_transfer(&bytes)?;
        let restored = read.fork_part(0)?;
        let row = read
            .entity_rows(0)?
            .iter()
            .find(|row| row.file_id == face.debug_record_key().to_string())
            .expect("original face id");
        let api::EntityHandle::Face(face) = row.entity else {
            panic!("expected the original face");
        };
        let resolved = face.resolve(&restored)?;
        assert_eq!(resolved.len(), 1);
        let face = resolved[0];
        assert_eq!(restored.colour(), part_colour);
        assert_eq!(face.colour(&restored)?, own.or(part_colour));
    }
    Ok(())
}

#[test]
fn renames_update_hidden_highlighted_and_framed_instances() -> Result {
    let mut part = api::Part::cuboid(1., 2., 3., None)?;
    part.set_name("plate")?;
    let before = part.snapshot();
    let group = api::Group {
        name: String::new(),
        members: (0..2)
            .map(|_| api::Member::Part(Arc::new(before.snapshot())))
            .collect(),
    };
    let File::Model { mut model } = File::from_bytes(&api::export_transfer(&group, 0.1, 15.)?)?
    else {
        panic!("expected a model")
    };
    model.display = Some(Box::new(golf_transfer::Display {
        parts: vec![golf_transfer::PartDisplay {
            name: "plate_2".into(),
            hidden: true,
            highlight: vec!["Face(1v1)".into()],
            ..Default::default()
        }],
        frame: vec!["plate".into(), "plate_2".into()],
        ..Default::default()
    }));
    part.set_name("cover")?;
    let File::Change { change } =
        File::from_bytes(&api::transfer_change(&before, &part, 0.1, 15.)?)?
    else {
        panic!("expected a change")
    };
    model.apply(&change)?;
    let display = model.display.expect("saved display");
    assert_eq!(display.parts[0].name, "cover_2");
    assert_eq!(display.frame, ["cover", "cover_2"]);
    assert!(display.parts[0].hidden);
    assert_eq!(display.parts[0].highlight, ["Face(1v1)"]);
    Ok(())
}

#[test]
fn part_only_split_and_join_replay_against_each_receiving_group() -> Result {
    let mut part = api::Part::cuboid(8., 2., 2., None)?;
    part.set_name("beam")?;
    let before = part.snapshot();
    let mut tool = api::Part::cuboid(1., 6., 6., None)?;
    // Centre the cutter on the beam, independent of the primitive's alignment.
    let shift = part.centre()? - tool.centre()?;
    tool.move_by(&api::Location::translation(shift.x, shift.y, shift.z).expect("finite location"))?;
    part.cut(&tool)?;
    assert_eq!(part.bodies().len(), 2);
    let split = part.snapshot();
    part.fuse(&tool)?;
    assert_eq!(part.bodies().len(), 1);
    for (from, to) in [(&before, &split), (&split, &part)] {
        let File::Change { change } = File::from_bytes(&api::transfer_change(from, to, 0.1, 15.)?)?
        else {
            return Err("expected change".into());
        };
        for count in [1, 2] {
            let export = |part: &api::Part| {
                api::export_transfer(
                    &api::Group {
                        name: "uses".into(),
                        members: (0..count)
                            .map(|_| api::Member::Part(Arc::new(part.snapshot())))
                            .collect(),
                    },
                    0.1,
                    15.,
                )
            };
            let base = export(from)?;
            let File::Model { mut model } = File::from_bytes(&base)? else {
                return Err("expected model".into());
            };
            let map = model.apply(&change)?;
            assert_eq!(map.len(), count * from.bodies().len());
            for (old, new) in map {
                assert_eq!(new.len(), to.bodies().len());
                if new.len() > 1 {
                    assert!(!new.contains(&old));
                }
            }
            let actual = File::Model { model }.to_bytes()?;
            let expected = export(to)?;
            assert_eq!(actual.len(), expected.len());
            same_group_export(&base, &actual, &expected)?;
        }
    }
    Ok(())
}

#[test]
fn empty_script_members_return_to_their_positions_when_a_point_is_added() -> Result {
    let mut source = golf_core::part::Part::new()?;
    let before = api::Part::from_part(source.snapshot()?)?;
    let fixed = Arc::new(api::Part::cuboid(1., 1., 1., None)?);
    let group = |part: &api::Part| api::Group {
        name: "group".into(),
        members: vec![
            api::Member::Part(Arc::new(part.snapshot())),
            api::Member::Group(api::Group {
                name: "fixed".into(),
                members: vec![api::Member::Part(fixed.clone())],
            }),
            api::Member::Part(Arc::new(part.snapshot())),
        ],
    };
    let base = api::export_transfer(&group(&before), 0.1, 15.)?;
    source.edit(|op| {
        let mut b = op.batch()?;
        let point = b.add_vertex(golf_spaces::Point3::X, golf_core::part::BASE_TOLERANCE)?;
        let shell = b.add_shell_contents(golf_core::part::ShellInput::Point(point))?;
        b.add_wireframe(shell, None)?;
        b.materialize()
    })?;
    let after = api::Part::from_part(source)?;
    let expected = api::export_transfer(&group(&after), 0.1, 15.)?;
    let change = api::transfer_change(&before, &after, 0.1, 15.)?;
    let actual = api::apply_transfer_change(&base, &change)?;
    assert_eq!(actual.len(), expected.len());
    same_group_export(&base, &actual, &expected)?;
    Ok(())
}

#[test]
fn face_mesh_failure_and_repair_replay_the_full_named_warnings() -> Result {
    let mut part = api::Part::cuboid(2., 4., 6., None)?.part().fork()?.0;
    let ((), _) = part.edit(|op| {
        let mut batch = op.batch()?;
        batch.set_name("bracket".into())?;
        batch.materialize().map(|_| ())
    })?;
    let export = |p: &api::Part| {
        api::export_transfer(
            &api::Group {
                name: "parts".into(),
                members: vec![api::Member::Part(Arc::new(p.snapshot()))],
            },
            0.1,
            15.,
        )
    };
    let mut before = api::Part::from_part(part.snapshot()?)?;
    let mut face = part.faces().next().expect("box face").0;
    for fails in [true, false] {
        let rec = part.face_record(face)?;
        let (surface, pose, sense) = (rec.surface.key, rec.placement_local, rec.same_sense());
        (face, _) = part.edit(|op| {
            let mut batch = op.batch()?;
            let face = batch.face(face)?;
            let surface = batch.surface(surface)?;
            batch.set_face_surface(face, surface, pose, !sense)?;
            batch.materialize()?.face(face)
        })?;
        let after = api::Part::from_part(part.snapshot()?)?;
        let base = export(&before)?;
        let replay =
            api::apply_transfer_change(&base, &api::transfer_change(&before, &after, 0.1, 15.)?)?;
        same_group_export(&base, &replay, &export(&after)?)?;
        let File::Model { model } = File::from_bytes(&replay)? else {
            return Err("expected model".into());
        };
        assert_eq!(model.warnings.len(), usize::from(fails));
        assert!(model.warnings.iter().all(|s| s.starts_with("bracket: ")));
        before = after;
    }
    Ok(())
}

#[test]
fn scripted_group_places_whole_parts_and_keeps_an_unnamed_colour() -> Result {
    use golf_transfer::geometry::Transform;

    let cube = Arc::new(api::Part::cuboid(2., 2., 2., None)?);
    let origin = cube.bounding_box()?.centre();
    let group = api::Group {
        name: "root".into(),
        members: vec![
            api::Member::Part(cube.clone()),
            api::Member::Group(api::Group {
                name: "nested".into(),
                members: vec![api::Member::Part(cube)],
            }),
        ],
    };
    let File::Model { mut model } = File::from_bytes(&api::export_transfer(&group, 0.1, 15.)?)?
    else {
        panic!("expected a complete scripted group");
    };
    let uses = model
        .script_uses
        .as_mut()
        .expect("the file records both uses");
    let nested = &mut uses[1];
    let colour = api::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    nested.location = Transform::from_kernel(api::Location::translation(8., 0., 0.)?.pose());
    nested.colour = Some(colour.into());
    let node = model
        .assembly
        .nodes
        .iter_mut()
        .find(|node| node.id == nested.parent)
        .expect("the nested use belongs to a node");
    node.placement = Transform::from_kernel(api::Location::translation(0., 10., 0.)?.pose());
    let leaf = model
        .assembly
        .leaves
        .iter_mut()
        .find(|leaf| matches!(leaf.id, golf_transfer::LeafId::Script(1, _)))
        .expect("the nested use owns a leaf");
    leaf.placement = nested.location.clone();
    leaf.colour = nested.colour;

    let imported = api::import_group_transfer(&File::Model { model }.to_bytes()?)?;
    let [api::Member::Part(first), api::Member::Group(nested)] = imported.members.as_slice() else {
        panic!("expected the part and its nested reuse");
    };
    let [
        api::Member::Shown {
            part,
            colour: actual,
            ..
        },
    ] = nested.members.as_slice()
    else {
        panic!("the unnamed reuse must keep its colour override");
    };
    assert_eq!(*actual, Some(colour));
    assert_eq!(first.bounding_box()?.centre(), origin);
    let bounds = part.bounding_box()?;
    assert_eq!((bounds.centre() - origin).to_array(), [8., 10., 0.]);
    Ok(())
}

#[test]
fn scripted_group_ancestor_colour_is_a_fallback_for_each_body() -> Result {
    let colour = |red, green, blue| api::Colour {
        red,
        green,
        blue,
        alpha: None,
    };
    let red = colour(1., 0., 0.);
    let green = colour(0., 1., 0.);
    let blue = colour(0., 0., 1.);
    let white = colour(1., 1., 1.);
    let mut pair = api::Part::cuboid(2., 2., 2., None)?;
    let offset = api::Location::translation(10., 0., 0.)?;
    pair.fuse(&api::Part::cuboid(1., 1., 1., Some(&offset))?)?;
    let (mut pair, _) = pair.part().fork()?;
    let owner = pair.owners().next().expect("the painted body");
    pair.edit(
        |operation| -> std::result::Result<_, golf_core::part::OperationError> {
            let mut batch = operation.batch()?;
            let owner = batch.owner(owner)?;
            batch.set_owner_colour(owner, Some(red))?;
            batch.materialize()?;
            Ok(())
        },
    )?;
    let pair = Arc::new(api::Part::from_part(pair)?);
    let mut with_default = pair.fork()?;
    with_default.set_colour(Some(white))?;
    let group = api::Group {
        name: "root".into(),
        members: vec![
            api::Member::Part(pair.clone()),
            api::Member::Group(api::Group {
                name: "nested".into(),
                members: vec![
                    api::Member::Part(pair),
                    api::Member::Part(Arc::new(with_default)),
                ],
            }),
        ],
    };
    let File::Model { mut model } = File::from_bytes(&api::export_transfer(&group, 0.1, 15.)?)?
    else {
        panic!("expected a complete scripted group");
    };
    for node in &mut model.assembly.nodes {
        let tint = if node.id == model.assembly.root {
            blue
        } else {
            green
        };
        node.colour = Some(tint.into());
    }
    let imported = api::import_group_transfer(&File::Model { model }.to_bytes()?)?;
    let [api::Member::Part(root), api::Member::Group(nested)] = imported.members.as_slice() else {
        panic!("expected the root part and its nested group");
    };
    let [api::Member::Part(inner), api::Member::Part(with_default)] = nested.members.as_slice()
    else {
        panic!("expected the nested parts with and without a part default");
    };
    for (part, fallback) in [(root, blue), (inner, green), (with_default, white)] {
        assert_eq!(part.colour(), Some(fallback));
        let colours = part
            .faces()
            .into_iter()
            .map(|face| face.colour(part))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        assert_eq!(colours.len(), 12);
        assert_eq!(colours.iter().filter(|c| **c == Some(red)).count(), 6);
        assert_eq!(colours.iter().filter(|c| **c == Some(fallback)).count(), 6);
    }
    Ok(())
}

#[test]
fn step_preserves_shared_modules_and_multibody_products() -> Result {
    use golf_transfer::AssemblyDefinition;
    use golf_transfer::AssemblyLayout;
    use golf_transfer::Definition;
    use golf_transfer::PlacementRecord;
    use golf_transfer::geometry::Transform;
    let bolt = api::Part::cuboid(2., 2., 2., None)?;
    let spaced = api::Location::translation(8., 0., 0.)?;
    let mut pair = bolt.fork()?;
    let mut other = bolt.fork()?;
    other.move_by(&spaced)?;
    pair.fuse(&other)?;
    pair.set_name("pair")?;
    let placement = |target, name: &str, at: api::Location| PlacementRecord {
        occurrence_id: Default::default(),
        target,
        name: Some(name.into()),
        location: Transform::from_kernel(at.pose()),
        colour: None,
        bodies: None,
    };
    let model = api::AssemblyModel {
        parts: vec![Arc::new(pair)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: vec![
                AssemblyDefinition {
                    occurrence_id: Default::default(),
                    name: "wheel".into(),
                    children: vec![placement(Definition::Part(0), "axle", spaced)],
                },
                AssemblyDefinition {
                    occurrence_id: Default::default(),
                    name: "frame".into(),
                    children: vec![
                        placement(
                            Definition::Assembly(0),
                            "left",
                            api::Location::rotation(0., 0., 90.)?,
                        ),
                        placement(Definition::Assembly(0), "right", spaced),
                    ],
                },
            ],
            roots: vec![PlacementRecord {
                occurrence_id: Default::default(),
                target: Definition::Assembly(1),
                location: Transform::default(),
                name: None,
                colour: None,
                bodies: None,
            }],
        },
    };
    let text = model.export_step()?;
    assert_eq!(text.matches("=PRODUCT_DEFINITION(").count(), 3);
    assert_eq!(text.matches("=NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), 3);
    let imported = api::AssemblyImport::from_step(text.as_bytes(), &Default::default())?;
    assert!(imported.complete);
    assert_eq!(imported.model.parts.len(), 1);
    assert_eq!(imported.model.parts[0].num_solids(), 2);
    let layout = imported.model.layout;
    assert_eq!(layout.assemblies.len(), 2);
    let Definition::Assembly(root) = layout.roots[0].target else {
        panic!("expected frame");
    };
    let frame = &layout.assemblies[root];
    let [left, right] = frame.children.as_slice() else {
        panic!("expected two wheels");
    };
    assert_eq!(left.target, right.target);
    assert_eq!(left.name.as_deref(), Some("left"));
    assert_eq!(right.name.as_deref(), Some("right"));
    assert_eq!(right.location, Transform::from_kernel(spaced.pose()));
    let Definition::Assembly(wheel) = left.target else {
        panic!("expected a shared wheel definition");
    };
    let [axle] = layout.assemblies[wheel].children.as_slice() else {
        panic!("expected one axle in the wheel");
    };
    assert_eq!(axle.target, Definition::Part(0));
    let world = left
        .location
        .to_kernel()?
        .compose(axle.location.to_kernel()?)?;
    const POINT_ROUNDING: f64 = 1e-13;
    let [x, y, z] = world.translation().to_array();
    assert!(x.abs() <= POINT_ROUNDING);
    assert!((y - 8.).abs() <= POINT_ROUNDING);
    assert!(z.abs() <= POINT_ROUNDING);
    Ok(())
}

#[test]
fn authored_replay_distinguishes_an_unedited_fork() -> Result {
    use golf_transfer::AssemblyLayout;
    use golf_transfer::Change;
    use golf_transfer::Definition;
    use golf_transfer::PlacementRecord;

    let part = api::Part::cuboid(2., 3., 4., None)?;
    let fork = part.fork()?;
    let mut graph = api::AssemblyModel {
        parts: vec![Arc::new(part), Arc::new(fork)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: Vec::new(),
            roots: (0..2)
                .map(|index| PlacementRecord {
                    occurrence_id: Default::default(),
                    target: Definition::Part(index),
                    location: Default::default(),
                    name: None,
                    colour: None,
                    bodies: None,
                })
                .collect(),
        },
    };
    for preserve_ids in [true, false] {
        let read =
            |graph: &api::AssemblyModel| -> std::result::Result<_, Box<dyn std::error::Error>> {
                let File::Model { model } =
                    File::from_bytes(&graph.export_transfer(0.1, 15., preserve_ids)?)?
                else {
                    panic!("exported assembly")
                };
                Ok(model)
            };
        graph.layout.roots[1].location = Default::default();
        let before = read(&graph)?;
        assert_ne!(
            before.parts[0].ownership.part,
            before.parts[1].ownership.part
        );
        graph.layout.roots[1].location = golf_transfer::geometry::Transform::from_kernel(
            api::Location::translation(2., 0., 0.)?.pose(),
        );
        let after = read(&graph)?;
        let mut receiver = before.clone();
        receiver.apply(&Change::between_authored_models(&before, &after)?)?;
        assert_eq!(receiver, after);

        let mut invalid = after.clone();
        invalid.parts[1].ownership.part = invalid.parts[0].ownership.part;
        assert!(Change::between_authored_models(&before, &invalid).is_err());
    }
    Ok(())
}

#[test]
fn authored_changes_move_shared_parts_and_reject_stale_empty_definitions() -> Result {
    use golf_transfer::AssemblyDefinition;
    use golf_transfer::AssemblyLayout;
    use golf_transfer::Definition;
    use golf_transfer::PlacementRecord;
    use golf_transfer::geometry::Transform;
    let placement = |target, location: api::Location| PlacementRecord {
        occurrence_id: Default::default(),
        target,
        name: None,
        colour: None,
        location: Transform::from_kernel(location.pose()),
        bodies: None,
    };
    let mut graph = api::AssemblyModel {
        parts: vec![Arc::new(api::Part::cuboid(2., 3., 4., None)?)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: vec![AssemblyDefinition {
                occurrence_id: Default::default(),
                name: "empty".into(),
                children: vec![],
            }],
            roots: vec![
                placement(Definition::Part(0), api::Location::IDENTITY),
                placement(Definition::Part(0), api::Location::IDENTITY),
                placement(Definition::Assembly(0), api::Location::IDENTITY),
            ],
        },
    };
    let materialize =
        |graph: &api::AssemblyModel| -> std::result::Result<_, Box<dyn std::error::Error>> {
            let File::Model { model } = File::from_bytes(&graph.export_transfer(0.1, 15., false)?)?
            else {
                panic!("exported model");
            };
            Ok(model)
        };
    let before = materialize(&graph)?;
    graph.layout.roots[0].location =
        Transform::from_kernel(api::Location::translation(3., 2., 1.)?.pose());
    graph.layout.roots.swap(1, 2);
    let after = materialize(&graph)?;
    let change = golf_transfer::Change::between_authored_models(&before, &after)?;
    let mut receiver = before.clone();
    receiver.apply(&change)?;
    assert_eq!(receiver, after);
    graph.layout.assemblies[0].name = "different empty definition".into();
    let mut stale = materialize(&graph)?;
    let original = stale.clone();
    assert!(stale.apply(&change).is_err());
    assert_eq!(stale, original);

    let mut malformed = change.clone();
    malformed
        .occurrences
        .as_mut()
        .expect("assembly edit")
        .authoring
        .as_mut()
        .expect("definitions")[1]
        .layout
        .roots[0]
        .location = Transform::default();
    let mut receiver = before.clone();
    assert!(receiver.apply(&malformed).is_err());
    assert_eq!(receiver, before);
    malformed
        .occurrences
        .as_mut()
        .expect("assembly edit")
        .authoring = None;
    assert!(receiver.apply(&malformed).is_err());
    assert_eq!(receiver, before);
    Ok(())
}

#[test]
fn a_product_or_use_that_names_an_owner_its_part_lacks_twice_or_out_of_order_is_refused() -> Result
{
    use golf_transfer::Id;
    use golf_transfer::OwnerId;

    let mut pair = api::Part::cuboid(2., 2., 2., None)?;
    pair.fuse(&api::Part::cuboid(
        1.,
        1.,
        1.,
        Some(&api::Location::translation(5., 0., 0.)?),
    )?)?;
    let group = api::Group {
        name: "root".into(),
        members: vec![api::Member::Part(Arc::new(pair))],
    };
    let File::Model { model } = File::from_bytes(&api::export_transfer(&group, 0.1, 15.)?)? else {
        panic!("expected a complete scripted group");
    };
    let [first, second] = model.parts[0]
        .ownership
        .bodies
        .iter()
        .map(|body| OwnerId::Body(body.id))
        .collect::<Vec<_>>()[..]
    else {
        panic!("the part has two bodies");
    };
    let missing = OwnerId::Body(Id {
        index: 99,
        version: 1,
    });
    let chosen = |product: Option<Vec<OwnerId>>, owners: Option<Vec<OwnerId>>| {
        let mut changed = model.clone();
        changed.parts[0].ownership.product = product;
        changed.script_uses.as_mut().expect("the group's use")[0].owners = owners;
        File::Model { model: changed }.to_bytes().map(|_| ())
    };
    for list in [vec![], vec![second], vec![first, second]] {
        chosen(Some(list.clone()), None)?;
        chosen(None, Some(list))?;
    }
    for list in [vec![missing], vec![first, first], vec![second, first]] {
        for refused in [chosen(Some(list.clone()), None), chosen(None, Some(list))] {
            assert!(matches!(
                refused,
                Err(golf_transfer::Error::Records(
                    golf_transfer::RecordError::ChosenOwner
                ))
            ));
        }
    }
    Ok(())
}
