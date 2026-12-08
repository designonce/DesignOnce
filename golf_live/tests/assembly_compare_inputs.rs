/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::path::PathBuf;

use golf::ops;
use golf::part;
use golf::spaces;
use golf::step_io;

fn step(
    name: &str,
    height: f64,
    repeated: bool,
    moved: bool,
) -> Result<String, Box<dyn std::error::Error>> {
    let mut assembly = part::Assembly::new();
    let mut solid = ops::cuboid(2., 3., height)?.0;
    solid.edit(|op| {
        let mut b = op.batch()?;
        b.set_name(name.into())?;
        b.materialize()
    })?;
    let body = solid.bodies().next().ok_or("missing box body")?.0;
    let part = assembly.store_part(solid.into())?;
    let leaf = part::PlacedBody {
        part,
        owner: part::Owner::Body(body),
        name: name.into(),
        colour: None,
        placement: spaces::typed::Isometry::identity(),
    };
    assembly.place_body(assembly.root_key(), leaf.clone())?;
    if repeated {
        assembly.place_body(
            assembly.root_key(),
            part::PlacedBody {
                name: "second".into(),
                placement: spaces::typed::Isometry::from_parts(
                    spaces::Vector3::new(if moved { 12. } else { 8. }, 1., 0.),
                    spaces::real::rotation3(spaces::Vector3::Z, if moved { 0.5 } else { 0.25 }),
                )
                .expect("finite fixture placement"),
                ..leaf
            },
        )?;
    }
    Ok(step_io::write(
        &assembly,
        &step_io::WriteOptions::default(),
    )?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directory = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or_else(|| std::io::Error::other("output directory is required"))?,
    );
    std::fs::create_dir_all(&directory)?;
    let identical = step("plate", 4., false, false)?;
    [
        ("identical-old.step", identical.clone()),
        ("identical-new.step", identical.clone()),
        ("resized-old.step", identical),
        ("resized-new.step", step("renamed", 5., false, false)?),
        ("repeated-old.step", step("bolt", 4., true, false)?),
        ("repeated-new.step", step("bolt", 4., true, true)?),
    ]
    .into_iter()
    .try_for_each(|(name, text)| std::fs::write(directory.join(name), text))?;
    Ok(())
}
