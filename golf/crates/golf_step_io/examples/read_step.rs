/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reads STEP files and prints what came in: parts, instances and their placements, the read
//! report, warnings, and whether each part meshes with no open edges (which a part that is an open
//! sheet, with some edge used by one face only, can't).
//!
//! ```text
//! buck2 run -m release oss//golf/crates/golf_step_io:example-read_step -- part.step [more.step...]
//! buck2 run -m release oss//golf/crates/golf_step_io:example-read_step -- --quiet corpus/*.step
//! buck2 run -m release oss//golf/crates/golf_step_io:example-read_step -- --progress slow.step
//! ```

use std::error::Error;
use std::time::Instant;

use golf_core::mesh::Tolerance;
use golf_core::mesh::UvSource;
use golf_core::part::Assembly;
use golf_core::part::BodyInstance;
use golf_core::part::Colour;
use golf_core::part::Issue;
use golf_step_io::ReadOptions;

/// The mesh chord, as a share of each part's [`golf_core::mesh::size`].
const CHORD: f64 = 1e-3;

/// The mesh angle, in radians.
const ANGLE: f64 = 0.5;

/// The names of the nodes from the root's child down to `instance`, joined with `/`.
fn path_name(assembly: &Assembly, instance: &BodyInstance) -> String {
    (1..=instance.path.len())
        .filter_map(
            |length| match assembly.child_at(&instance.path[..length])? {
                golf_core::part::Child::Leaf(k) => {
                    Some(assembly.placed_body(k).ok()?.name.as_str())
                }
                golf_core::part::Child::Node(k) => {
                    Some(assembly.assembly_node(k).ok()?.name.as_str())
                }
            },
        )
        .collect::<Vec<_>>()
        .join("/")
}

fn colour_name(colour: Colour) -> String {
    let rgb = format!(
        "rgb({:.2}, {:.2}, {:.2})",
        colour.red, colour.green, colour.blue
    );
    match colour.alpha {
        Some(alpha) => format!("{rgb} alpha {alpha:.2}"),
        None => rgb,
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quiet = args.iter().any(|a| a == "--quiet");
    let progress = args.iter().any(|a| a == "--progress");
    let shown = if quiet { 3 } else { 20 };
    for path in args.iter().filter(|a| !a.starts_with("--")) {
        let bytes = std::fs::read(path)?;
        let start = Instant::now();
        let read = match golf_step_io::read(&bytes, &ReadOptions::default()) {
            Ok(read) => read,
            Err(e) => {
                println!("{path}: FAILED {e}");
                continue;
            }
        };
        let elapsed = start.elapsed();
        let assembly = &read.assembly;
        let instances = assembly.body_instances();
        let mut parts = 0;
        let mut meshed = 0;
        let mut closed = 0;
        // Parts that are open sheets, with some edge used other than twice.
        let mut open = 0;
        let mut failures = Vec::new();
        for (_, entry) in assembly.parts() {
            let part = &entry;
            parts += 1;
            if part
                .validate()
                .iter()
                .any(|issue| matches!(issue, Issue::Unpaired { .. }))
            {
                open += 1;
            }
            let size = golf_core::mesh::size(part);
            if progress {
                eprintln!(
                    "meshing {}: {} faces, size {size:.3}",
                    entry.name().unwrap_or(""),
                    part.faces().count()
                );
            }
            let tolerance = Tolerance::new(CHORD * size, ANGLE);
            // Whether every owner's mesh is whole and has no open edges, or the first owner's
            // error.
            let whole = part.owners().try_fold(true, |all_closed, owner| {
                let owner_mesh = golf_core::mesh::mesh(part, owner, &tolerance, UvSource::Pcurve)?;
                owner_mesh.whole()?;
                Ok::<_, golf_core::mesh::MeshError>(
                    all_closed && owner_mesh.mesh.open_edges().is_empty(),
                )
            });
            match whole {
                Ok(all_closed) => {
                    meshed += 1;
                    closed += usize::from(all_closed);
                }
                Err(e) => failures.push(format!("{}: {e}", entry.name().unwrap_or(""))),
            }
        }
        let report = &read.report;
        println!(
            "{path}: {parts} parts, {} instances, {} faces ({} skipped), {} edges in {:.0} ms; {} warnings",
            instances.len(),
            report.faces,
            report.faces_skipped,
            report.edges,
            elapsed.as_secs_f64() * 1e3,
            read.warnings.len(),
        );
        println!(
            "  recognised {} curves and {} surfaces (furthest {:.2e}); tolerances raised to vertices {} (largest {:.2e}), to faces {} (largest {:.2e})",
            report.recognised,
            report.surfaces_recognised,
            report.largest_recognised,
            report.tolerances_raised,
            report.largest_gap,
            report.tolerances_raised_to_faces,
            report.largest_face_gap,
        );
        println!("  meshed {meshed}/{parts} ({closed} with no open edges); {open} open sheets");
        if !quiet {
            for instance in &instances {
                let at = instance.placement.translation().raw();
                let leaf = assembly.placed_body(instance.key)?;
                let part = assembly
                    .part(leaf.part)
                    .ok_or(golf_core::part::AssemblyError::Part(leaf.part))?;
                let colour = leaf
                    .colour
                    .or(part.owner_colour(leaf.owner)?)
                    .or(part.colour())
                    .or(instance.ancestor_colour)
                    .map_or(String::new(), colour_name);
                println!(
                    "  {:<40} at ({:8.2}, {:8.2}, {:8.2}) {colour}",
                    path_name(assembly, instance),
                    at.x,
                    at.y,
                    at.z,
                );
            }
        }
        for warning in read.warnings.iter().take(shown) {
            eprintln!("  [READ] {warning}");
        }
        for failure in failures.iter().take(shown) {
            eprintln!("  [MESH] {failure}");
        }
    }
    Ok(())
}
