/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use golf::modelling_api::AssemblyModel;
use golf::modelling_api::Location;
use golf::modelling_api::Part;
use golf::transfer::AssemblyLayout;
use golf::transfer::Definition;
use golf::transfer::PlacementRecord;
use golf::transfer::geometry::Transform;

fn placement(target: Definition, location: Location, name: &str) -> PlacementRecord {
    PlacementRecord {
        occurrence_id: Default::default(),
        target,
        location: Transform::from_kernel(location.pose()),
        name: Some(name.into()),
        colour: None,
        bodies: None,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args()
        .nth(1)
        .ok_or("usage: split_fixture OUT_JSON")?;

    let mut plate = Part::cuboid(20., 12., 4., None)?;
    plate.set_name("plate")?;
    let pin_a = Part::cylinder(2., 8., None)?;
    let pin_b = Part::cylinder(2., 8., None)?;
    let model = AssemblyModel {
        parts: vec![Arc::new(plate), Arc::new(pin_a), Arc::new(pin_b)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "fixture".into(),
            assemblies: Vec::new(),
            roots: vec![
                placement(Definition::Part(0), Location::IDENTITY, "plate"),
                placement(
                    Definition::Part(1),
                    Location::translation(10., 0., 0.)?,
                    "pin_a_1",
                ),
                placement(
                    Definition::Part(1),
                    Location::translation(20., 0., 0.)?,
                    "pin_a_2",
                ),
                placement(
                    Definition::Part(2),
                    Location::translation(30., 0., 0.)?,
                    "pin_b",
                ),
            ],
        },
    };

    let mut whole = Vec::new();
    model.write_view_transfer(&mut whole, 0.1, 15.)?;
    let split = model.split_view_transfer(0.1, 15.)?;

    let parts: serde_json::Map<String, serde_json::Value> = split
        .parts
        .into_iter()
        .map(|(sha, bytes)| (sha, serde_json::Value::String(STANDARD.encode(bytes))))
        .collect();
    let payload = serde_json::json!({
        "whole": STANDARD.encode(&whole),
        "index": STANDARD.encode(&split.index),
        "parts": parts,
    });
    std::fs::write(out, serde_json::to_vec(&payload)?)?;
    Ok(())
}
