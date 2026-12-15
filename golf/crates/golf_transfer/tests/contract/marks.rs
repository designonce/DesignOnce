/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, marks.

use golf_modelling_api as api;
use golf_transfer::Change;
use golf_transfer::Error;
use golf_transfer::File;
use golf_transfer::Model;
use golf_transfer::Options;
use golf_transfer::PartChange;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn cuboid() -> api::Part {
    api::Part::cuboid(10., 20., 30., None).expect("a box")
}

/// Marks the top of `part`, at z = 15, from (-2, -3) to (3, 4).
fn mark_top(part: &mut api::Part) {
    let tops = part.faces().highest(part, &api::Axis::Z).expect("its top");
    let chain = api::Chain::polyline(&[api::Point2::new(-2., -3.), api::Point2::new(3., 4.)])
        .and_then(|c| c.moved(&api::Location::translation(0., 0., 15.)?))
        .expect("a placed line");
    part.add_mark(&tops[0], &chain)
        .expect("the line marks the top");
}

fn meshed() -> Options {
    Options {
        meshes: Some(golf_core::mesh::Tolerance::new(0.1, 15f64.to_radians())),
    }
}

fn model(part: &golf_core::part::Part, options: &Options) -> std::result::Result<Model, Error> {
    let (written, _) = golf_transfer::Part::from_part(part, options)?;
    Ok(Model {
        parts: vec![written],
        ..Model::default()
    })
}

fn ends(part: &api::Part) -> Vec<[api::Point3; 2]> {
    part.marks()
        .iter()
        .map(|mark| mark.ends(part).expect("a mark's ends"))
        .collect()
}

#[test]
fn a_marked_part_reads_back_with_the_same_marks() -> Result {
    let mut part = cuboid();
    mark_top(&mut part);
    let bytes = File::Model {
        model: Box::new(model(part.part(), &meshed())?),
    }
    .to_bytes()?;
    let File::Model { model } = File::from_bytes(&bytes)? else {
        return Err("not a model".into());
    };
    let [row] = model.parts[0].marks.as_slice() else {
        return Err("one face has marks".into());
    };
    let [mark] = row.marks.as_slice() else {
        return Err("the face has one mark".into());
    };
    assert!(mark.line.is_some());
    let (read, _) = model.parts[0].to_part()?;
    assert_eq!(
        read.marks().collect::<Vec<_>>(),
        part.part().marks().collect::<Vec<_>>()
    );
    let read = api::Part::from_part(read)?;
    assert_eq!(ends(&read), ends(&part));
    Ok(())
}

#[test]
fn a_change_that_adds_a_mark_gives_the_marked_model() -> Result {
    let mut part = cuboid();
    let before = part.retained_part();
    mark_top(&mut part);
    let after = part.retained_part();
    let (change, _) = PartChange::between(&before, &after, &Options::default())?;
    assert!(change.added.faces.is_empty());
    assert_eq!(change.added.marks.len(), 1);
    let bytes = File::Change {
        change: Box::new(Change {
            parts: vec![change],
            ..Default::default()
        }),
    }
    .to_bytes()?;
    let File::Change { change } = File::from_bytes(&bytes)? else {
        return Err("not a change".into());
    };
    let mut applied = model(&before, &Options::default())?;
    applied.apply(&change)?;
    let expected = Model {
        assembly: applied.assembly.clone(),
        ..model(&after, &Options::default())?
    };
    assert_eq!(applied, expected);
    Ok(())
}
