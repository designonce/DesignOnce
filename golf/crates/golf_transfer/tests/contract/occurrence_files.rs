/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::Assembly;
use golf_core::part::PlacedBody;
use golf_modelling_api as api;
use golf_transfer::Change;
use golf_transfer::Child;
use golf_transfer::File;
use golf_transfer::Id;
use golf_transfer::LeafId;
use golf_transfer::Model;
use golf_transfer::Options;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn key(index: u32, version: u32) -> LeafId {
    LeafId::Assembly(Id { index, version })
}

fn rename(change: &mut Change, replace: impl Fn(LeafId) -> LeafId) {
    let rows = change.occurrences.as_mut().expect("assembly change");
    for (before, after) in &mut rows.leaves {
        for leaf in before.iter_mut().chain(after) {
            leaf.id = replace(leaf.id);
        }
    }
    for (before, after) in &mut rows.nodes {
        for node in before.iter_mut().chain(after) {
            for child in &mut node.children {
                if let Child::Leaf(id) = child {
                    *id = replace(*id);
                }
            }
        }
    }
    for step in &mut rows.steps {
        for id in &mut step.created {
            *id = replace(*id);
        }
        for (old, next) in &mut step.successors {
            *old = replace(*old);
            for id in next {
                *id = replace(*id);
            }
        }
    }
}

#[test]
fn occurrence_writer_bytes() -> Result {
    // A fresh process starts the kernel's part-version allocator at a deterministic ID.
    if std::env::var_os("GOLF_OCCURRENCE_CHILD").is_none() {
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "occurrence_files::occurrence_writer_bytes",
                "--nocapture",
            ])
            .env("GOLF_OCCURRENCE_CHILD", "1")
            .status()?;
        assert!(status.success());
        return Ok(());
    }
    macro_rules! pin {
        ($name:literal,$bytes:expr) => {{
            let bytes = $bytes;
            if let Some(dir) = std::env::var_os("GOLF_OCCURRENCE_OUTPUT") {
                std::fs::write(
                    std::path::Path::new(&dir).join(concat!($name, ".golf")),
                    bytes,
                )?;
            } else {
                assert!(
                    bytes.as_slice() == include_bytes!(concat!("occurrences/", $name, ".golf")),
                    "writer differs for {}",
                    $name
                );
            }
        }};
    }
    let options = Options::default();
    let export = |assembly: &Assembly| {
        File::Model {
            model: Box::new(Model::from_assembly(assembly, &options)?),
        }
        .to_bytes()
    };
    let diff = |a: &Assembly, b: &Assembly| Change::between_assemblies(a, b, &options);
    let bytes = |change: Change| {
        File::Change {
            change: Box::new(change),
        }
        .to_bytes()
    };
    let mut beam = api::Part::cuboid(8., 2., 2., None)?;
    let original = beam.snapshot();
    let mut initial = Assembly::new();
    let part = initial.store_part(beam.retained_part())?;
    let placement = PlacedBody {
        part,
        owner: golf_core::part::Owner::Body(beam.part().bodies().next().expect("beam body").0),
        name: "beam".into(),
        placement: golf_spaces::typed::Isometry::identity(),
        colour: None,
    };
    initial.place_body(initial.root_key(), placement.clone())?;
    pin!("beam", export(&initial)?);
    for (slot, generation, name) in [
        (1, u32::MAX, "last-generation"),
        (u32::MAX - 1, 1, "last-slot"),
    ] {
        let mut model = Model::from_assembly(&initial, &options)?;
        let tree = &mut model.assembly;
        tree.leaves[0].id = key(slot, generation);
        tree.nodes[0].children[0] = Child::Leaf(key(slot, generation));
        let data = File::Model {
            model: Box::new(model),
        }
        .to_bytes()?;
        if name == "last-slot" {
            pin!("last-slot", data);
        } else {
            pin!("last-generation", data);
        }
    }
    beam.cut(&api::Part::cuboid(1., 6., 6., None)?)?;
    let middle = beam.snapshot();
    let mut start = Assembly::new();
    let part = start.store_part(beam.retained_part())?;
    let bodies = beam.part().bodies().map(|(id, _)| id).collect::<Vec<_>>();
    let leaf = PlacedBody {
        part,
        owner: golf_core::part::Owner::Body(bodies[0]),
        ..placement
    };
    let add = |a: &mut Assembly| a.place_body(a.root_key(), leaf.clone());
    let bodies = bodies
        .iter()
        .copied()
        .map(golf_core::part::Owner::Body)
        .collect::<Vec<_>>();
    let first = add(&mut start)?;
    add(&mut start)?;
    pin!("two", export(&start)?);
    pin!("start", export(&start)?);
    let mut retarget = start.clone();
    retarget.retarget_leaf(first, part, &bodies)?;
    let retarget = diff(&start, &retarget)?;
    pin!("retarget", bytes(retarget.clone())?);
    let mut deleted = start.clone();
    deleted.remove_leaf(first)?;
    assert!(deleted.remove_leaf(first).is_err());
    let mut delete = diff(&start, &deleted)?;
    pin!("delete", bytes(delete.clone())?);
    delete
        .occurrences
        .as_mut()
        .expect("assembly change")
        .steps
        .clear();
    pin!("missing-retirement", bytes(delete)?);
    let mut placed = start.clone();
    let third = add(&mut placed)?;
    let place = diff(&start, &placed)?;
    pin!("place", bytes(place.clone())?);
    let mut split = placed.clone();
    split.retarget_leaf(third, part, &bodies)?;
    pin!("place-and-split", bytes(diff(&start, &split)?)?);
    let mut twice = placed.clone();
    add(&mut twice)?;
    let swap = |id| {
        if id == key(3, 1) {
            key(4, 1)
        } else if id == key(4, 1) {
            key(3, 1)
        } else {
            id
        }
    };
    let mut both = diff(&start, &twice)?;
    pin!("place-twice", bytes(both.clone())?);
    rename(&mut both, swap);
    pin!("four-three", bytes(both)?);
    let mut fourth = diff(&placed, &twice)?;
    pin!("place-four", bytes(fourth.clone())?);
    rename(&mut fourth, swap);
    pin!("three", bytes(fourth)?);
    let mut four = start.clone();
    let fourth_key = golf_core::part::LeafKey::from_parts(4, 1).expect("fourth slot");
    four.install_leaf(four.root_key(), fourth_key, leaf.clone())?;
    pin!("four", bytes(diff(&start, &four)?)?);
    let mut four_removed = four.clone();
    four_removed.remove_leaf(fourth_key)?;
    pin!("four-remove", bytes(diff(&four, &four_removed)?)?);
    let mut removed = placed.clone();
    removed.remove_leaf(third)?;
    pin!("remove", bytes(diff(&placed, &removed)?)?);
    let mut interval = diff(&start, &removed)?;
    pin!("place-remove", bytes(interval.clone())?);
    interval
        .occurrences
        .as_mut()
        .expect("assembly change")
        .steps
        .remove(0);
    pin!("adjacent", bytes(interval)?);
    let mut recreated = removed.clone();
    add(&mut recreated)?;
    let mut bad = diff(&start, &recreated)?;
    rename(&mut bad, swap);
    pin!("four-remove-three", bytes(bad)?);
    let replace_third = |id| {
        let mut bad = place.clone();
        rename(&mut bad, |k| if k == key(3, 1) { id } else { k });
        bad
    };
    pin!("even", bytes(replace_third(key(4, 2)))?);
    pin!("zero", bytes(replace_third(key(0, 1)))?);
    let mut mixed = replace_third(LeafId::Script(
        0,
        golf_transfer::OwnerId::Body(Id {
            index: 1,
            version: 1,
        }),
    ));
    pin!("mixed-2", bytes(mixed.clone())?);
    mixed.occurrences.as_mut().expect("assembly change").nodes[0]
        .1
        .as_mut()
        .expect("edited root")
        .children
        .rotate_right(1);
    pin!("mixed-0", bytes(mixed)?);
    let mut reuse = retarget;
    let rows = reuse.occurrences.as_mut().expect("assembly change");
    rows.leaves
        .retain(|(_, new)| !new.as_ref().is_some_and(|leaf| leaf.id == key(3, 1)));
    rows.nodes[0]
        .1
        .as_mut()
        .expect("edited root")
        .children
        .retain(|c| *c != Child::Leaf(key(3, 1)));
    let step = &mut rows.steps[0];
    step.created.retain(|id| *id != key(3, 1));
    step.successors[0].1[1] = key(2, 1);
    pin!("reuse", bytes(reuse)?);
    beam.cut(&api::Part::cuboid(
        0.5,
        6.,
        6.,
        Some(&api::Location::translation(-2., 0., 0.).expect("finite location")),
    )?)?;
    pin!("cut", api::transfer_change(&middle, &beam, 0.1, 15.)?);
    let cuts = api::transfer_change(&original, &beam, 0.1, 15.)?;
    let File::Change { mut change } = File::from_bytes(&cuts)? else {
        panic!("two cuts")
    };
    pin!("two-cuts", cuts);
    let last = change.parts[0]
        .versions
        .steps
        .last_mut()
        .expect("second cut");
    let old = last.created[0];
    let golf_transfer::OwnerId::Body(created) = old else {
        panic!("a body created by the cut")
    };
    let missing = golf_transfer::OwnerId::Body(Id {
        index: created.index + 100,
        ..created
    });
    last.created[0] = missing;
    for (_, next) in &mut last.successors {
        for id in next {
            if *id == old {
                *id = missing;
            }
        }
    }
    pin!("bad-terminal", bytes(*change)?);
    let mut target = start.clone();
    target.retarget_leaf(first, part, &bodies)?;
    add(&mut target)?;
    let File::Model { model } = File::from_bytes(&export(&target)?)? else {
        panic!("target model")
    };
    let reopened = model.read_assembly()?.assembly;
    let expected = Model::from_assembly(&reopened, &options)?;
    assert_eq!(expected.assembly.retired, model.assembly.retired);
    let delta = diff(&start, &reopened)?;
    let mut replay = Model::from_assembly(&start, &options)?;
    replay.apply(&delta)?;
    assert_eq!(replay.assembly, expected.assembly);
    pin!(
        "split-place-target",
        File::Model {
            model: Box::new(expected)
        }
        .to_bytes()?
    );
    pin!("split-place", bytes(delta)?);
    let mut sheet = crate::owners::sheet_and_point()?;
    let before = crate::owners::placed(std::sync::Arc::new(sheet.snapshot()?))?;
    pin!("sheet-and-point", export(&before)?);
    let source = before.parts().next().expect("the stored part").0;
    let record = sheet.edit_with_report(|op| {
        op.move_by(&golf_spaces::Isometry3::translation(0., 0., 7.))
            .map(|_| ())
    })?;
    let mut after = before.clone();
    after.replace_part(source, std::sync::Arc::new(sheet), &record.revisions)?;
    pin!("sheet-moved", bytes(diff(&before, &after)?)?);
    let placement = |name: &str| golf_transfer::PlacementRecord {
        target: golf_transfer::Definition::Part(0),
        name: Some(name.to_owned()),
        colour: None,
        location: Default::default(),
    };
    let mut graph = api::AssemblyModel {
        parts: vec![std::sync::Arc::new(api::Part::cuboid(2., 3., 4., None)?)],
        layout: golf_transfer::AssemblyLayout {
            assemblies: Vec::new(),
            roots: vec![placement("left"), placement("right")],
        },
    };
    let start = graph.export_transfer(0.1, 15., false)?;
    graph.layout.roots[1].location = golf_transfer::geometry::Transform::from_kernel(
        api::Location::translation(12., 0., 0.)?.pose(),
    );
    let end = graph.export_transfer(0.1, 15., false)?;
    let File::Model { model: initial } = File::from_bytes(&start)? else {
        unreachable!()
    };
    let File::Model { model: final_model } = File::from_bytes(&end)? else {
        unreachable!()
    };
    pin!("authored-model", start);
    pin!("authored-moved", end);
    pin!(
        "authored-change",
        bytes(Change::between_authored_models(&initial, &final_model)?)?
    );
    Ok(())
}
