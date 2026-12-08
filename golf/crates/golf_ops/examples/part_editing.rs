/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::hint::black_box;

use golf_core::part::Colour;
use golf_core::part::Operation;
use golf_core::part::OperationError;
use golf_core::part::Part;

/// The default number of two-phase edits of the same part.
const DEFAULT_EDITS: usize = 1024;
/// Dimensions in millimetres of the part whose geometry is retained through recolouring.
const DIMENSIONS: [f64; 3] = [10., 20., 30.];

fn recolour(operation: &mut Operation, colour: Option<Colour>) -> Result<(), OperationError> {
    let faces = operation
        .part()?
        .faces()
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    let mut batch = operation.batch()?;
    for face in faces {
        let reference = batch.face(face)?;
        batch.set_face_colour(reference, colour)?;
    }
    batch.materialize()?;
    Ok(())
}

fn warm(part: &Part) -> Result<(), OperationError> {
    let _ = black_box(part.bounds()?);
    part.shells().try_for_each(|(key, _)| {
        let _ = black_box(part.shell(key)?.face_tree_local()?);
        Ok(())
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let edits = std::env::args()
        .nth(1)
        .map(|value| value.parse::<usize>())
        .transpose()?
        .unwrap_or(DEFAULT_EDITS);
    let [x, y, z] = DIMENSIONS;
    let (part, _) = golf_ops::cuboid(x, y, z)?;
    let mut part = part;
    let colour = Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    warm(&part)?;
    for _ in 0..edits {
        part.edit(|working| {
            recolour(working, Some(colour))?;
            warm(working.part()?)?;
            recolour(working, None)?;
            warm(working.part()?)?;
            Ok::<_, OperationError>(())
        })?;
    }
    println!(
        "faces={} edges={} shells={} bounds={:?}",
        part.faces().count(),
        part.edges().count(),
        part.shells().count(),
        part.bounds()
    );
    Ok(())
}
