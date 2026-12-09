/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which streams hold the part as the user last saw it.

use std::collections::HashMap;

use golf_xt::XtFile;

use crate::Extracted;
use crate::SectionKind;
use crate::StreamKind;
use crate::XtGuise;
use crate::XtStream;
use crate::xt::find;

/// The streams that hold the part as the user last saw it, why they were chosen, and every
/// stream that could have held it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartChoice {
    /// Where the part comes from, or why there is none.
    pub source: PartSource,
    /// The SolidWorks configuration whose streams were chosen from.
    pub configuration: Option<u32>,
    /// How [`configuration`](Self::configuration) was picked; `None` when it is `None`.
    pub configuration_basis: Option<ConfigurationBasis>,
    /// Indices into [`Extracted::streams`] of the streams that together hold the part, in stream
    /// order; empty for [`PartSource::NoBody`] and [`PartSource::NoPart`].
    pub streams: Vec<usize>,
    /// Every stream other than deltas, with its bodies.
    pub candidates: Vec<Candidate>,
}

/// Where the part comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PartSource {
    /// A plain XT file: the file itself.
    File,
    /// The partition of the configuration, or of a Solid Edge or NX model. Also chosen when the
    /// partition could not be read, so its bodies are unknown.
    Partition,
    /// The configuration's partition holds no face, and its feature bodies do: a part whose bodies
    /// were imported is saved this way. Every feature body stream of the configuration with a
    /// face is chosen.
    FeatureBodies,
    /// A whole model written as one part (Solid Edge's `STREAM<n>.X_B`, an NX part stream), where
    /// there is no partition with a face.
    Model,
    /// The streams that could hold the part were read and none has a face: a part with only
    /// sketches, a mesh or nothing in it.
    NoBody,
    /// No stream could hold a part, as in an assembly, whose geometry is in other files.
    NoPart,
}

/// How the configuration was picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConfigurationBasis {
    /// The file records it as last active.
    Active,
    /// No configuration with streams is recorded as active: the lowest id with a partition.
    Lowest,
}

/// A stream that could hold the part: any stream but deltas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Index into [`Extracted::streams`].
    pub stream: usize,
    /// `None` when the stream has no data or is not XT that [`golf_xt`] reads.
    pub bodies: Option<Bodies>,
}

/// The BODY nodes of a stream and the faces each has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bodies {
    /// Each BODY node, in the order the stream lists them.
    pub bodies: Vec<BodyFaces>,
    /// Faces whose shell reaches no body.
    pub loose_faces: usize,
    /// False when reading stopped before the terminator; the counts are of what was read.
    pub complete: bool,
}

/// A BODY node of a stream and the number of its faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyFaces {
    /// The node's index in the stream.
    pub index: u32,
    /// `body_type` as written: 1 solid, 2 wire, 3 sheet, 6 general; `None` when it is unset.
    pub body_type: Option<i64>,
    /// Faces whose shell belongs to this body.
    pub faces: usize,
}

impl Bodies {
    /// Reads `data` with `golf_xt`; `None` when it is not XT that can be read at all.
    pub(crate) fn of(data: &[u8]) -> Option<Bodies> {
        let file = XtFile::parse_partial(data).ok()?;
        let body_of_shell: HashMap<u32, u32> = file
            .nodes_named("SHELL")
            .filter_map(|shell| Some((shell.index(), shell.pointer("body")?)))
            .collect();
        let mut faces: HashMap<u32, usize> = HashMap::new();
        let mut loose_faces = 0;
        for face in file.nodes_named("FACE") {
            let body = face
                .pointer("shell")
                .and_then(|shell| body_of_shell.get(&shell))
                .filter(|body| file.node(**body).is_some_and(|n| n.type_name() == "BODY"));
            match body {
                Some(body) => *faces.entry(*body).or_default() += 1,
                None => loose_faces += 1,
            }
        }
        let bodies = file
            .nodes_named("BODY")
            .map(|body| BodyFaces {
                index: body.index(),
                body_type: body.int("body_type"),
                faces: faces.get(&body.index()).copied().unwrap_or(0),
            })
            .collect();
        Some(Bodies {
            bodies,
            loose_faces,
            complete: file.stopped().is_none(),
        })
    }

    /// The faces of every body.
    pub fn faces(&self) -> usize {
        self.bodies.iter().map(|body| body.faces).sum()
    }
}

/// Whether a stream is read and has a body with a face (`Some(true)`), is read and has none
/// (`Some(false)`), or could not be read (`None`).
fn has_faces(candidates: &[Candidate], stream: usize) -> Option<bool> {
    candidates
        .iter()
        .find(|candidate| candidate.stream == stream)
        .and_then(|candidate| candidate.bodies.as_ref())
        .map(|bodies| bodies.faces() > 0)
}

pub(crate) fn choose(extracted: &Extracted) -> PartChoice {
    let candidates: Vec<Candidate> = extracted
        .streams
        .iter()
        .enumerate()
        .filter(|(_, stream)| !matches!(stream.kind, StreamKind::Deltas | StreamKind::GhostDeltas))
        .map(|(at, stream)| Candidate {
            stream: at,
            bodies: stream.data.as_deref().and_then(Bodies::of),
        })
        .collect();
    let mut choice = PartChoice {
        source: PartSource::NoPart,
        configuration: None,
        configuration_basis: None,
        streams: Vec::new(),
        candidates,
    };
    let file = extracted
        .streams
        .iter()
        .position(|s| s.kind == StreamKind::File);
    if let Some(file) = file {
        choice.source = PartSource::File;
        choice.streams = vec![file];
    } else if extracted.configurations.is_empty() {
        choose_model(extracted, &mut choice);
    } else {
        choose_configuration(extracted, &mut choice);
    }
    choice
}

/// A SolidWorks part: the configuration's partition, else its feature bodies.
fn choose_configuration(extracted: &Extracted, choice: &mut PartChoice) {
    let active = extracted
        .active_configuration()
        .map(|c| c.id)
        .filter(|&id| {
            extracted.partition_of(id).is_some() || extracted.feature_bodies_of(id).next().is_some()
        });
    let picked = match active {
        Some(id) => Some((id, ConfigurationBasis::Active)),
        None => extracted
            .configurations
            .iter()
            .map(|c| c.id)
            .find(|&id| extracted.partition_of(id).is_some())
            .map(|id| (id, ConfigurationBasis::Lowest)),
    };
    let Some((id, basis)) = picked else {
        return;
    };
    choice.configuration = Some(id);
    choice.configuration_basis = Some(basis);
    (choice.source, choice.streams) = extracted.configuration_streams(id, &choice.candidates);
}

impl Extracted {
    /// Indices into [`streams`](Self::streams) of the streams that hold the part in the
    /// SolidWorks configuration `id`, chosen as [`part`](Self::part) chooses them for the
    /// configuration it picks. Empty when that configuration has no stream that holds a part.
    pub fn part_streams_for_configuration(&self, id: u32) -> Vec<usize> {
        self.configuration_streams(id, &self.part.candidates).1
    }

    fn partition_of(&self, id: u32) -> Option<usize> {
        self.streams.iter().position(|stream| {
            stream.kind == StreamKind::Partition
                && stream.configuration == Some(id)
                && self
                    .sections
                    .get(stream.section)
                    .is_some_and(|section| section.kind == SectionKind::Partition)
        })
    }

    fn feature_bodies_of(&self, id: u32) -> impl Iterator<Item = usize> + '_ {
        self.streams
            .iter()
            .enumerate()
            .filter(move |(_, s)| s.kind == StreamKind::FeatureBody && s.configuration == Some(id))
            .map(|(at, _)| at)
    }

    fn configuration_streams(&self, id: u32, candidates: &[Candidate]) -> (PartSource, Vec<usize>) {
        if let Some(at) = self.partition_of(id)
            && has_faces(candidates, at) != Some(false)
        {
            return (PartSource::Partition, vec![at]);
        }
        if self.is_solidworks_assembly() {
            return (PartSource::NoPart, Vec::new());
        }
        let bodies: Vec<usize> = self
            .feature_bodies_of(id)
            .filter(|&at| has_faces(candidates, at) == Some(true))
            .collect();
        if bodies.is_empty() {
            (PartSource::NoBody, bodies)
        } else {
            (PartSource::FeatureBodies, bodies)
        }
    }

    /// Whether the file is a SolidWorks assembly: it has a component tree section, or its
    /// configuration data says it is an assembly.
    pub fn is_solidworks_assembly(&self) -> bool {
        self.sections.iter().any(|section| {
            if section
                .name
                .eq_ignore_ascii_case("swXmlContents/COMPINSTANCETREE")
            {
                return true;
            }
            let data = section.data.as_deref().unwrap_or_default();
            match section.kind {
                SectionKind::ConfigurationList => find(data, b"swDocType=\"ASSEMBLY\"").is_some(),
                SectionKind::Configuration => find(data, b"moAssembly_c").is_some(),
                _ => false,
            }
        })
    }
}

/// A Solid Edge or NX part: the first model partition with a face, else the first whole-model
/// stream with a face; a stream that cannot be read is taken when no stream of its group has a
/// face. Sketch partitions are never taken.
fn choose_model(extracted: &Extracted, choice: &mut PartChoice) {
    let group = |member: &dyn Fn(&XtStream) -> bool| -> Vec<usize> {
        let streams = extracted.streams.iter().enumerate();
        streams
            .filter(|(_, s)| member(s))
            .map(|(at, _)| at)
            .collect()
    };
    let partitions = group(&|stream| {
        let section = extracted.sections.get(stream.section);
        stream.kind == StreamKind::Partition
            && section.is_none_or(|section| {
                section.kind == SectionKind::SolidEdgeModel
                    || !section.name.starts_with("PARASOLID/")
            })
    });
    let models = group(&|stream| {
        stream.kind == StreamKind::Model
            || (stream.kind == StreamKind::Other && stream.header.guise == XtGuise::Part)
    });
    for (source, group) in [
        (PartSource::Partition, partitions),
        (PartSource::Model, models),
    ] {
        let faced = group
            .iter()
            .find(|&&at| has_faces(&choice.candidates, at) == Some(true));
        let unread = group
            .iter()
            .find(|&&at| has_faces(&choice.candidates, at).is_none());
        if let Some(&at) = faced.or(unread) {
            choice.source = source;
            choice.streams = vec![at];
            return;
        }
    }
    if !choice.candidates.is_empty() {
        choice.source = PartSource::NoBody;
    }
}
