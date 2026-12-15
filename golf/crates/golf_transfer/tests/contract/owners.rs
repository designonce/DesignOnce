/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sheets and wireframes in transfer files.

use std::sync::Arc;

use golf_core::part::Assembly;
use golf_core::part::Owner;
use golf_core::part::PlacedBody;
use golf_modelling_api as api;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::typed::Isometry;
use golf_transfer::Change;
use golf_transfer::File;
use golf_transfer::Model;
use golf_transfer::OccurrenceChange;
use golf_transfer::Options;
use golf_transfer::PartChange;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

/// A cuboid's closed shell as a sheet, and a point as a wireframe.
pub(crate) fn sheet_and_point()
-> std::result::Result<golf_core::part::Part, Box<dyn std::error::Error>> {
    let mut part = api::Part::cuboid(2., 3., 4., None)?.part().fork()?.0;
    let (body, shell) = part
        .bodies()
        .next()
        .map(|(key, body)| (key, body.bounding))
        .expect("the cuboid's body");
    part.edit(|op| {
        let mut batch = op.batch()?;
        let old = batch.body(body)?;
        batch.remove_body(old)?;
        let shell = batch.shell(shell)?;
        batch.add_sheet(shell, None)?;
        let point = batch.add_vertex(Point3::new(5., 0., 0.), golf_core::part::BASE_TOLERANCE)?;
        let point = batch.add_shell_contents(golf_core::part::ShellContents::Point(point))?;
        batch.add_wireframe(point, None)?;
        batch.materialize().map(|_| ())
    })?;
    Ok(part)
}

/// An assembly with a leaf for each owner of the part, in the part's order.
pub(crate) fn placed(
    part: Arc<golf_core::part::Part>,
) -> std::result::Result<Assembly, golf_core::part::AssemblyError> {
    let mut assembly = Assembly::new();
    let owners = part.owners().collect::<Vec<_>>();
    let key = assembly.store_part(part)?;
    for owner in owners {
        assembly.place_body(
            assembly.root_key(),
            PlacedBody {
                part: key,
                owner,
                name: "use".into(),
                colour: None,
                placement: Isometry::identity(),
            },
        )?;
    }
    Ok(assembly)
}

#[test]
fn sheets_and_wireframes_round_trip() -> Result {
    let part = sheet_and_point()?;
    assert_eq!(part.validate(), []);
    let assembly = placed(Arc::new(part))?;
    let options = Options::default();
    let bytes = File::Model {
        model: Box::new(Model::from_assembly(&assembly, &options)?),
    }
    .to_bytes()?;
    let File::Model { model } = File::from_bytes(&bytes)? else {
        panic!("a model")
    };
    let read = model.read_assembly()?;
    let owners = read
        .assembly
        .body_instances()
        .iter()
        .map(|instance| {
            read.assembly
                .placed_body(instance.key)
                .map(|leaf| leaf.owner)
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let [Owner::Sheet(sheet), Owner::Wireframe(wireframe)] = owners[..] else {
        panic!("a sheet leaf and a wireframe leaf, not {owners:?}")
    };
    let leaf = read
        .assembly
        .placed_body(read.assembly.body_instances()[0].key)?;
    let rebuilt = read.assembly.part(leaf.part).expect("the stored part");
    assert_eq!(rebuilt.bodies().count(), 0);
    let shell = rebuilt.sheet(sheet)?.shell;
    assert_eq!(rebuilt.shell_record(shell)?.face_keys().count(), 6);
    assert!(rebuilt.shell_record(shell)?.closed_by_face_uses());
    let point = rebuilt.wireframe(wireframe)?.shell;
    assert!(matches!(
        rebuilt.shell_record(point)?.contents(),
        golf_core::part::ShellContents::Point(_)
    ));
    assert_eq!(rebuilt.validate(), []);
    let again = Model::from_assembly(&read.assembly, &options)?;
    let rows = again.parts[0]
        .ownership
        .sheets_and_wireframes
        .iter()
        .map(|row| row.kind)
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            golf_transfer::ShellOwner::Sheet,
            golf_transfer::ShellOwner::Wireframe
        ]
    );
    File::Model {
        model: Box::new(again),
    }
    .to_bytes()?;
    Ok(())
}

/// The area of each face of the part, in key order.
fn face_areas(
    part: &golf_core::part::Part,
) -> std::result::Result<Vec<f64>, Box<dyn std::error::Error>> {
    part.faces()
        .map(|(key, _)| Ok(part.face(key)?.area()?))
        .collect()
}

#[test]
fn a_face_from_a_sketch_round_trips_as_one_sheet_of_the_same_area() -> Result {
    let holed = api::Sketch::rectangle(4., 4.)?.cut(&api::Sketch::circle(1.)?)?;
    let part = holed.face()?.part().fork()?.0;
    let areas = face_areas(&part)?;
    assert_eq!(areas.len(), 1);
    let bytes = File::Model {
        model: Box::new(Model::from_assembly(
            &placed(Arc::new(part))?,
            &Options::default(),
        )?),
    }
    .to_bytes()?;
    let File::Model { model } = File::from_bytes(&bytes)? else {
        panic!("a model")
    };
    let read = model.read_assembly()?;
    let [instance] = &read.assembly.body_instances()[..] else {
        panic!("one leaf")
    };
    let leaf = read.assembly.placed_body(instance.key)?;
    assert!(matches!(leaf.owner, Owner::Sheet(_)), "{:?}", leaf.owner);
    let rebuilt = read.assembly.part(leaf.part).expect("the stored part");
    assert_eq!((rebuilt.bodies().count(), rebuilt.sheets().count()), (0, 1));
    assert_eq!(rebuilt.validate(), []);
    assert_eq!(face_areas(rebuilt)?, areas);
    Ok(())
}

/// The model of `part`, with each sheet and wireframe of its ownership table made a body.
fn as_bodies(part: golf_core::part::Part) -> std::result::Result<File, Box<dyn std::error::Error>> {
    let mut model = Model::from_assembly(&placed(Arc::new(part))?, &Options::default())?;
    let ownership = &mut model.parts[0].ownership;
    ownership
        .bodies
        .extend(
            ownership
                .sheets_and_wireframes
                .drain(..)
                .map(|row| golf_transfer::Body {
                    id: row.id,
                    first_key: row.first_key,
                    placement: row.placement,
                    colour: row.colour,
                    bounding: row.shell,
                    voids: Vec::new(),
                }),
        );
    for leaf in &mut model.assembly.leaves {
        if let golf_transfer::OwnerId::Other(_, id) = leaf.owner {
            leaf.owner = golf_transfer::OwnerId::Body(id);
        }
    }
    Ok(File::Model {
        model: Box::new(model),
    })
}

/// The bytes `File::to_bytes` writes for `file`, without its checks.
fn unchecked_bytes(file: &File) -> std::result::Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = b"GOLFTRNS".to_vec();
    bytes.extend(golf_transfer::VERSION.to_le_bytes());
    bytes.extend(rmp_serde::to_vec(file)?);
    Ok(bytes)
}

/// A cuboid with a line wireframe swept from one of its corners.
fn cuboid_and_line() -> std::result::Result<golf_core::part::Part, Box<dyn std::error::Error>> {
    let cuboid = api::Part::cuboid(2., 2., 2., None)?;
    let corner = *cuboid
        .vertices()
        .iter()
        .next()
        .expect("a cuboid has vertices");
    let swept = cuboid.extrude_entities(&[], &[], &[corner], Vector3::Z, 5.)?;
    Ok(swept.part.part().fork()?.0)
}

/// A model of `part` placed, a part-only change that adds it, and an occurrence change that adds
/// it.
fn files_with(
    model: Model,
    part: golf_transfer::Part,
) -> std::result::Result<[File; 3], Box<dyn std::error::Error>> {
    let solid = api::Part::cuboid(1., 1., 1., None)?.retained_part();
    let (template, _) = PartChange::between(&solid, &solid, &Options::default())?;
    let part_only = Change {
        parts: vec![PartChange {
            added: part.clone(),
            ..template
        }],
        ..Change::default()
    };
    let occurrence = Change {
        occurrences: Some(OccurrenceChange {
            source_root: model.assembly.nodes[0].occurrence_id,
            authoring: None,
            source_parts: Vec::new(),
            target_parts: Vec::new(),
            added_parts: vec![part],
            leaves: Vec::new(),
            nodes: Vec::new(),
            steps: Vec::new(),
        }),
        ..Change::default()
    };
    Ok([
        File::Model {
            model: Box::new(model),
        },
        File::Change {
            change: Box::new(part_only),
        },
        File::Change {
            change: Box::new(occurrence),
        },
    ])
}

#[test]
fn a_body_whose_bounding_shell_is_open_a_wire_or_a_point_is_refused() -> Result {
    let refused = |result: std::result::Result<(), golf_transfer::Error>| {
        matches!(
            result,
            Err(golf_transfer::Error::Records(
                golf_transfer::RecordError::OpenBody
            ))
        )
    };
    let mut malformed = Vec::new();
    let open = api::Sketch::rectangle(4., 4.)?.face()?.part().fork()?.0;
    for part in [open, cuboid_and_line()?, sheet_and_point()?] {
        let valid =
            Model::from_assembly(&placed(Arc::new(part.snapshot()?))?, &Options::default())?;
        File::from_bytes(
            &File::Model {
                model: Box::new(valid),
            }
            .to_bytes()?,
        )?;
        let File::Model { model } = as_bodies(part)? else {
            panic!("as_bodies gives a model")
        };
        malformed.push(*model);
    }
    // A closed solid whose bounding shell's closed flag alone is false.
    let cuboid = api::Part::cuboid(2., 3., 4., None)?.part().fork()?.0;
    let solid = Model::from_assembly(&placed(Arc::new(cuboid))?, &Options::default())?;
    for file in files_with(solid.clone(), solid.parts[0].clone())? {
        File::from_bytes(&file.to_bytes()?)?;
    }
    let mut unclosed = solid;
    unclosed.parts[0].ownership.bodies[0].bounding.closed = false;
    malformed.push(unclosed);
    for model in malformed {
        let part = model.parts[0].clone();
        for file in files_with(model, part)? {
            assert!(refused(file.to_bytes().map(|_| ())));
            assert!(refused(
                File::from_bytes(&unchecked_bytes(&file)?).map(|_| ())
            ));
        }
    }
    Ok(())
}

#[test]
fn a_change_moving_a_sheet_replays_its_successor() -> Result {
    let mut part = sheet_and_point()?;
    let before = placed(Arc::new(part.snapshot()?))?;
    let source = before.parts().next().expect("the stored part").0;
    let record = part.edit_with_report(|op| {
        op.move_by(&golf_spaces::Isometry3::translation(0., 0., 7.))
            .map(|_| ())
    })?;
    let mut after = before.clone();
    after.replace_part(source, Arc::new(part), &record.revisions)?;
    let options = Options::default();
    let change = Change::between_assemblies(&before, &after, &options)?;
    let change_bytes = File::Change {
        change: Box::new(change.clone()),
    }
    .to_bytes()?;
    let File::Change { change } = File::from_bytes(&change_bytes)? else {
        panic!("a change")
    };
    let mut replayed = Model::from_assembly(&before, &options)?;
    replayed.apply(&change)?;
    assert_eq!(
        File::Model {
            model: Box::new(replayed)
        }
        .to_bytes()?,
        File::Model {
            model: Box::new(Model::from_assembly(&after, &options)?),
        }
        .to_bytes()?
    );
    Ok(())
}

#[test]
fn a_later_step_of_one_change_that_alters_a_placed_product_needs_the_full_model() -> Result {
    // A beam placed body by body moves, keeping its product, then gains a second body.
    let mut beam = api::Part::cuboid(10., 1., 1., None)?;
    let first = beam.snapshot();
    beam.move_by(&api::Location::translation(0., 0., 2.)?)?;
    let moved = beam.snapshot();
    beam.fuse(&api::Part::cuboid(
        1.,
        1.,
        1.,
        Some(&api::Location::translation(0., 9., 0.)?),
    )?)?;
    let change = |before: &api::Part,
                  after: &api::Part|
     -> std::result::Result<Change, Box<dyn std::error::Error>> {
        let File::Change { change } =
            File::from_bytes(&api::transfer_change(before, after, 0.1, 15.)?)?
        else {
            panic!("a change")
        };
        Ok(*change)
    };
    let (mut both, grown) = (change(&first, &moved)?, change(&moved, &beam)?);
    both.parts.extend(grown.parts);
    let mut model = Model::from_assembly(
        &placed(Arc::new(first.part().snapshot()?))?,
        &Options::default(),
    )?;
    assert_eq!(
        model.apply(&both).map_err(|e| e.to_string()),
        Err(golf_transfer::Error::Change(golf_transfer::ChangeError::RefreshRequired).to_string())
    );
    Ok(())
}

#[test]
fn a_placement_of_an_assembly_that_chooses_bodies_is_refused() {
    let part = api::Part::cuboid(1., 1., 1., None).expect("a cube");
    let [body]: [_; 1] = part.bodies().try_into().expect("one body");
    let layout = golf_transfer::AssemblyLayout {
        occurrence_id: Default::default(),
        name: "model".into(),
        assemblies: vec![golf_transfer::AssemblyDefinition {
            occurrence_id: Default::default(),
            name: "inner".to_owned(),
            children: Vec::new(),
        }],
        roots: vec![golf_transfer::PlacementRecord {
            occurrence_id: Default::default(),
            target: golf_transfer::Definition::Assembly(0),
            name: None,
            colour: None,
            location: Default::default(),
            bodies: Some(vec![body.chosen()]),
        }],
    };
    assert_eq!(
        layout.validate(1).map_err(|e| e.to_string()),
        Err(
            golf_transfer::Error::Tree(golf_transfer::TreeError::ChosenBodiesOfAssembly)
                .to_string()
        )
    );
}

#[test]
fn a_use_of_a_part_the_file_lacks_is_refused_without_a_layout() -> Result {
    let model =
        |part: &api::Part, bodies| -> std::result::Result<Model, Box<dyn std::error::Error>> {
            let model = api::AssemblyModel {
                parts: vec![Arc::new(part.snapshot())],
                layout: golf_transfer::AssemblyLayout {
                    occurrence_id: Default::default(),
                    name: "model".into(),
                    assemblies: Vec::new(),
                    roots: vec![golf_transfer::PlacementRecord {
                        occurrence_id: Default::default(),
                        target: golf_transfer::Definition::Part(0),
                        name: None,
                        colour: None,
                        location: Default::default(),
                        bodies,
                    }],
                },
            };
            let File::Model { model } = File::from_bytes(&model.export_transfer(0.1, 15., false)?)?
            else {
                panic!("a model")
            };
            Ok(*model)
        };
    let other = model(&api::Part::cuboid(2., 2., 2., None)?, None)?;
    let mut dangling = model(&api::Part::cuboid(1., 1., 1., None)?, Some(Vec::new()))?;
    dangling.layout = None;
    let uses = dangling.script_uses.as_mut().expect("script uses");
    uses[0].part = other.parts[0].ownership.part;
    let bytes = unchecked_bytes(&File::Model {
        model: Box::new(dangling),
    })?;
    assert!(File::from_bytes(&bytes).is_err());
    Ok(())
}
