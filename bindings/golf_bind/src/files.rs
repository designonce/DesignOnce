/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_bind_macro::class;
use golf_bind_macro::function;

use crate::api;

#[cfg(feature = "python")]
fn io(operation: &'static str, e: std::io::Error) -> api::ModelError {
    api::ModelError::new(api::ErrorKind::Io, operation, e.to_string())
}

/// Parts and groups of parts under one name: an assembly in a STEP file.
#[class(wraps = api::Group)]
impl Group {
    #[bind(constructor)]
    fn new(name: String) -> api::Group {
        api::Group {
            name,
            members: Vec::new(),
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }

    /// Add a part. An optional instance name labels this placement and preserves the part's own name.
    fn with_part(&self, part: &api::Part, name: Option<String>) -> api::Group {
        let mut group = self.clone();
        let part = std::sync::Arc::new(part.snapshot());
        group.members.push(match name {
            Some(name) => api::Member::Shown {
                part,
                name,
                colour: None,
            },
            None => api::Member::Part(part),
        });
        group
    }

    /// The group with the other group added as its last member.
    fn with_group(&self, group: &api::Group) -> api::Group {
        let mut out = self.clone();
        out.members.push(api::Member::Group(group.clone()));
        out
    }

    /// Returns independently editable forks of the direct parts in order.
    fn fork_parts(&self) -> api::Result<Vec<api::Part>> {
        self.fork_parts()
    }

    /// An independent fork of the part at this position.
    fn fork_part(&self, index: usize) -> api::Result<api::Part> {
        self.fork_part(index)
    }

    fn num_parts(&self) -> usize {
        self.num_parts()
    }

    fn groups(&self) -> Vec<api::Group> {
        self.members
            .iter()
            .filter_map(|m| match m {
                api::Member::Group(group) => Some(group.clone()),
                api::Member::Part(_) | api::Member::Shown { .. } => None,
            })
            .collect()
    }
}

/// The parts of a STEP file's bytes, each placed where its instance is.
///
/// `max_length` is the largest length, radius or coordinate read, in millimetres: 10 km where it
/// is not given. `search_limit` is the most parts of a surface one search for a nearest point
/// examines when edges are measured against their faces: 100,000 where it is not given. Geometry
/// past either limit is left out with a warning, so that a file with absurd sizes reads in seconds.
#[function]
fn import_step(
    data: Vec<u8>,
    max_length: Option<f64>,
    search_limit: Option<usize>,
) -> api::Result<api::StepImport> {
    api::import_step(
        &data,
        &step_options("import_step", max_length, search_limit)?,
    )
}

/// The reader's options, each limit its default where it is `None`; an error names `operation`.
pub(crate) fn step_options(
    operation: &'static str,
    max_length: Option<f64>,
    search_limit: Option<usize>,
) -> api::Result<api::ReadOptions> {
    let defaults = api::ReadOptions::default();
    let max_length = max_length.unwrap_or(defaults.max_length);
    if max_length.is_nan() || max_length <= 0. {
        return Err(api::ModelError::new(
            api::ErrorKind::InvalidArgument,
            operation,
            format!("max_length must be positive, not {max_length}"),
        ));
    }
    Ok(api::ReadOptions {
        max_length,
        search_limit: search_limit.unwrap_or(defaults.search_limit),
        ..defaults
    })
}

/// The parts as one STEP file's text, each at its own place, named by its name or else `part<i>`,
/// with their cosmetic threads as `threads` asks: notes on plain cylinders by default.
#[function]
fn step_text(
    parts: Vec<&api::Part>,
    #[bind(default = api::ThreadOutput::Cosmetic)] threads: api::ThreadOutput,
) -> api::Result<String> {
    api::export_step_with(&parts, &api::StepOptions { threads })
}

/// The parts as one STEP file's bytes, with their cosmetic threads as `threads` asks.
#[function]
fn export_step(
    parts: Vec<&api::Part>,
    #[bind(default = api::ThreadOutput::Cosmetic)] threads: api::ThreadOutput,
) -> api::Result<Vec<u8>> {
    api::export_step_with(&parts, &api::StepOptions { threads }).map(String::into_bytes)
}

/// The group as one STEP file's bytes: each group an assembly of its members, with their
/// cosmetic threads as `threads` asks.
#[function]
fn export_group(
    group: &api::Group,
    #[bind(default = api::ThreadOutput::Cosmetic)] threads: api::ThreadOutput,
) -> api::Result<Vec<u8>> {
    api::export_group_with(group, &api::StepOptions { threads }).map(String::into_bytes)
}

/// The group as a transfer file's bytes, with each face's mesh and each edge's line within `chord`
/// and `angle` degrees.
#[function]
fn export_transfer(
    group: &api::Group,
    #[bind(default = 0.1)] chord: f64,
    #[bind(default = 15.)] angle: f64,
    #[bind(default = false)] preserve_ids: bool,
) -> api::Result<Vec<u8>> {
    if preserve_ids {
        api::export_transfer_snapshot(group, chord, angle)
    } else {
        api::export_transfer(group, chord, angle)
    }
}

/// The delta between ordered part versions, or from a Boolean's exact left operand to its result.
#[function]
fn transfer_change(
    before: &api::Part,
    after: &api::Part,
    #[bind(default = 0.1)] chord: f64,
    #[bind(default = 15.)] angle: f64,
) -> api::Result<Vec<u8>> {
    api::transfer_change(before, after, chord, angle)
}

/// A transfer file's bytes of a whole model with a change file applied.
#[function]
fn apply_transfer_change(model: Vec<u8>, change: Vec<u8>) -> api::Result<Vec<u8>> {
    api::apply_transfer_change(&model, &change)
}

/// The parts of a transfer file's bytes, each placed where its instance is.
#[function]
fn import_transfer(data: Vec<u8>) -> api::Result<api::TransferImport> {
    api::import_transfer(&data)
}

/// A part of mesh faces from an STL file's bytes: triangles that meet at edges turning by less
/// than `angle` degrees are one face.
#[function]
fn import_stl(data: Vec<u8>, #[bind(default = 10.)] angle: f64) -> api::Result<api::Part> {
    api::import_stl(&data, angle)
}

/// `import_stl` of the file at the path.
#[function(python_only)]
fn import_stl_file(path: String, #[bind(default = 10.)] angle: f64) -> api::Result<api::Part> {
    let data = std::fs::read(&path).map_err(|e| io("import_stl_file", e))?;
    api::import_stl(&data, angle)
}
