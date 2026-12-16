/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The tool a cut uses where its tool records threads: one that leaves the mating threads.

use golf_core::geometry::isometry_from_axes;
use golf_core::part::Entity;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::SourceEntity;
use golf_core::part::ThreadNote;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::BooleanOp;
use super::Copied;
use super::Mapping;
use super::ToolThreads;
use super::build_boolean;
use super::snap;
use crate::OpError;
use crate::threads::mating;

/// How far apart, in sketch units, the ends of a ring's circles can be and still join.
const JOIN: f64 = 1e-9;

/// `tool` with each thread's cylinder, over the thread's band, at the [blank
/// diameter](golf_threads::Spec::blank_diameter) of the thread that [mates](mating) with it, on
/// the same axis: a shaft cut down to the internal thread's, a hole opened out to the external
/// thread's. It records no threads. With each entity, the sources of the entity of `tool` it stands
/// for: those `sources` gives, or else `tool`'s own. A face on a mating cylinder stands for the
/// faces of the thread whose place it takes, so that `settle` finds the mating thread there.
///
/// # Errors
///
/// The errors of the Booleans that cut the tool.
pub(super) fn mated_tool(tool: &Part, sources: Option<&Copied>) -> Result<(Part, Copied), OpError> {
    let (fork, changes) = tool.fork()?;
    let fork_key = fork.key();
    let fork_sources = snap::sources(tool, &changes, sources)?;
    let threads = (fork.threads())
        .map(|(key, thread)| (key, thread.clone()))
        .collect::<Vec<_>>();
    let mut operation = Operation::new(fork)?;
    let mut rings = Vec::new();
    for (_, thread) in &threads {
        let Some(mate) = mating(thread) else {
            continue;
        };
        let ring = ring(thread, mate.radius)?;
        build_boolean(
            &mut operation,
            &ring,
            BooleanOp::Cut,
            Mapping::new(),
            None,
            &[],
            ToolThreads::Plain,
        )?;
        rings.push((thread, mate.radius, ring.key()));
    }
    let report = operation.report()?;
    let mut standing = Copied::new();
    for (thread, radius, ring) in rings {
        // The faces the ring cut on the mating cylinder, as seen from the tool's side.
        let probe = ThreadNote {
            radius,
            ..thread.clone()
        };
        let from = (thread.faces.iter())
            .filter_map(|&face| fork_sources.get(&Entity::Face(face)))
            .flatten();
        for (entity, source) in &report.sources {
            if let Entity::Face(face) = *entity
                && source.part == ring
                && crate::threads::on_cylinder(operation.part()?, face, &probe)?
            {
                standing
                    .entry(Entity::Face(face))
                    .or_default()
                    .extend(from.clone().cloned());
            }
        }
    }
    let mut batch = operation.batch()?;
    for (key, _) in &threads {
        batch.remove_thread(*key)?;
    }
    batch.materialize()?;
    let (mated, report) = operation.commit_report()?;
    let mut origins = standing;
    for (entity, original) in &fork_sources {
        if let Some(result) = report.revisions.entity(*entity)? {
            origins
                .entry(result)
                .or_default()
                .extend(original.iter().cloned());
        }
    }
    for (result, source) in &report.sources {
        if source.part == fork_key
            && let Some(original) = fork_sources.get(&source.key)
        {
            origins
                .entry(*result)
                .or_default()
                .extend(original.iter().cloned());
        }
    }
    for (&body, row) in &report.body_sources {
        let inputs = (row.targets.iter().chain(&row.tools))
            .filter(|&&(part, _)| part == fork_key)
            .filter_map(|&(_, key)| fork_sources.get(&Entity::Body(key)))
            .flatten()
            .cloned();
        origins
            .entry(Entity::Body(body))
            .or_default()
            .extend(inputs);
    }
    for row in origins.values_mut() {
        row.sort_by_key(SourceEntity::identity);
        row.dedup_by_key(|source| source.identity());
    }
    Ok((mated, origins))
}

/// What a cut takes from the tool over `thread`'s band so that the tool's cylinder there is at
/// `radius`: on a shaft, a ring from `radius` out as far past the cylinder as `radius` is inside
/// it; in a hole, a cylinder of `radius`.
fn ring(thread: &ThreadNote, radius: f64) -> Result<Part, OpError> {
    let centre = Point2::new(0., 0.);
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.circle(centre, radius);
    if thread.side == golf_threads::Side::External {
        sketch.circle(centre, 2. * thread.radius - radius);
    }
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, JOIN)?)
        .into_iter()
        .next()
        .ok_or(OpError::Invalid("a thread's ring bounds no region"))?;
    let [from, to] = thread.band.map(golf_core::part::ThreadBound::at);
    let (from, to) = (from.min(to), from.max(to));
    let plane = isometry_from_axes(
        thread.frame * Point3::new(0., 0., from),
        thread.frame.transform_vector(Vector3::Z),
        thread.frame.transform_vector(Vector3::X),
    )?;
    Ok(crate::extrude(&region, &plane, to - from)?.0)
}
