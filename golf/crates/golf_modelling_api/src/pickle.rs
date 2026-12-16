/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt::Display;
use std::sync::Arc;

use golf_spaces::RecordEventIndex;
use golf_spaces::RecordEventTable;
use golf_transfer::PartGeometrySnapshot;
use golf_transfer::PartQuerySnapshot;
use serde::Deserialize;
use serde::Serialize;

use crate::ErrorKind;
use crate::Group;
use crate::Member;
use crate::ModelError;
use crate::Part;
use crate::Result;
use crate::part::PickledPartReads;

const GROUP_PICKLE_HEADER: &[u8] = b"GOLFTREE\x03";

pub(crate) fn encode_error(error: impl Display) -> ModelError {
    ModelError::new(ErrorKind::Failed, "pickle", error.to_string())
}

pub(crate) fn decode_error(error: impl Display) -> ModelError {
    ModelError::new(ErrorKind::Io, "unpickle", error.to_string())
}

pub(crate) fn encode(magic: &[u8], snapshot: &impl Serialize) -> Result<Vec<u8>> {
    let bytes = bitcode::serialize(snapshot).map_err(encode_error)?;
    let mut output = Vec::with_capacity(magic.len() + bytes.len());
    output.extend_from_slice(magic);
    output.extend(bytes);
    Ok(output)
}

pub(crate) fn decode<T: serde::de::DeserializeOwned>(magic: &[u8], bytes: &[u8]) -> Result<T> {
    let bytes = bytes
        .strip_prefix(magic)
        .ok_or_else(|| decode_error("unsupported pickle format"))?;
    bitcode::deserialize(bytes).map_err(decode_error)
}

fn restore_geometry(geometry: Vec<PartGeometrySnapshot>) -> Result<Vec<golf_core::part::Part>> {
    geometry
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            let name = part.name().unwrap_or("unnamed part").to_owned();
            part.restore()
                .map_err(|error| decode_error(format!("definition {index} ({name}): {error}")))
        })
        .collect()
}

#[derive(Serialize, Deserialize)]
struct PickledGroup {
    occurrences: crate::io::TreeIds,
    geometry: Vec<PartGeometrySnapshot>,
    parts: Vec<PickledGroupPart>,
    events: RecordEventTable,
    root: PickledNode,
}

#[derive(Serialize, Deserialize)]
struct PickledGroupPart {
    definition: usize,
    queries: PartQuerySnapshot,
    reads: PickledPartReads,
}

impl PickledGroupPart {
    fn restore(
        self,
        geometry: &[golf_core::part::Part],
        events: &RecordEventTable,
    ) -> Result<Arc<Part>> {
        let definition = geometry
            .get(self.definition)
            .ok_or_else(|| decode_error("part definition index out of range"))?;
        let mut part = definition.snapshot().map_err(decode_error)?;
        self.queries
            .restore(&mut part, events)
            .map_err(decode_error)?;
        Part::with_pickle_reads(part, self.reads).map(Arc::new)
    }
}

#[derive(Serialize, Deserialize)]
struct PickledNode {
    name: String,
    members: Vec<PickledMember>,
}

#[derive(Serialize, Deserialize)]
enum PickledMember {
    Part(usize),
    Shown {
        part: usize,
        name: String,
        colour: Option<golf_transfer::Colour>,
    },
    Group(PickledNode),
}

#[derive(Default)]
struct PartDefinitions {
    kernel_indices: HashMap<golf_core::part::PartKey, usize>,
    geometry: Vec<PartGeometrySnapshot>,
    indices: HashMap<(golf_core::part::PartKey, *const ()), usize>,
    parts: Vec<PickledGroupPart>,
    events: RecordEventIndex,
}

impl PartDefinitions {
    fn index(&mut self, part: &Part) -> Result<usize> {
        let identity = part.pickle_identity();
        match self.indices.entry(identity) {
            Entry::Occupied(entry) => Ok(*entry.get()),
            Entry::Vacant(entry) => {
                let index = self.parts.len();
                let queries = PartQuerySnapshot::capture(part.part(), &mut self.events)
                    .map_err(encode_error)?;
                // Parts can share a kernel version without sharing their query caches.
                let definition = match self.kernel_indices.entry(identity.0) {
                    Entry::Occupied(kernel) => *kernel.get(),
                    Entry::Vacant(kernel) => {
                        let definition = self.geometry.len();
                        self.geometry
                            .push(PartGeometrySnapshot::capture(part.part()).map_err(|error| {
                                encode_error(format!(
                                    "definition {definition} ({}) cannot be saved: {error}",
                                    part.name().unwrap_or("unnamed part")
                                ))
                            })?);
                        kernel.insert(definition);
                        definition
                    }
                };
                self.parts.push(PickledGroupPart {
                    definition,
                    queries,
                    reads: part.pickle_reads(),
                });
                entry.insert(index);
                Ok(index)
            }
        }
    }
}

impl PickledNode {
    fn capture(group: &Group, definitions: &mut PartDefinitions) -> Result<Self> {
        let members = group
            .members
            .iter()
            .map(|member| {
                Ok(match member {
                    Member::Part(part) => PickledMember::Part(definitions.index(part)?),
                    Member::Shown { part, name, colour } => PickledMember::Shown {
                        part: definitions.index(part)?,
                        name: name.clone(),
                        colour: colour.map(Into::into),
                    },
                    Member::Group(child) => {
                        PickledMember::Group(Self::capture(child, definitions)?)
                    }
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            name: group.name.clone(),
            members,
        })
    }

    fn restore(self, parts: &[Arc<Part>]) -> Result<Group> {
        let part = |index| {
            parts
                .get(index)
                .cloned()
                .ok_or_else(|| decode_error("part index out of range"))
        };
        let members = self
            .members
            .into_iter()
            .map(|member| {
                Ok(match member {
                    PickledMember::Part(index) => Member::Part(part(index)?),
                    PickledMember::Shown {
                        part: index,
                        name,
                        colour,
                    } => Member::Shown {
                        part: part(index)?,
                        name,
                        colour: colour
                            .map(golf_transfer::Colour::to_kernel)
                            .transpose()
                            .map_err(decode_error)?,
                    },
                    PickledMember::Group(child) => Member::Group(child.restore(parts)?),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Group {
            name: self.name,
            members,
        })
    }
}

/// A restored, immutable display tree. Its occurrence identities belong to the snapshot,
/// so restoring the same bytes in another process produces the same public view.
#[derive(Debug)]
pub struct RestoredGroup {
    group: Group,
    pub(crate) occurrences: crate::GroupTransferOccurrences,
}

impl std::ops::Deref for RestoredGroup {
    type Target = Group;
    fn deref(&self) -> &Group {
        &self.group
    }
}

impl RestoredGroup {
    /// Saves this display tree again, retaining the identities of its occurrences.
    ///
    /// # Errors
    /// As for [`Group::pickle_bytes`].
    pub fn pickle_bytes(&self) -> Result<Vec<u8>> {
        self.group.save_tree(
            self.occurrences
                .0
                .get()
                .ok_or_else(|| decode_error("missing occurrence identities"))?
                .clone(),
        )
    }
}

impl Group {
    /// The group as bytes that [`from_pickle_bytes`](Self::from_pickle_bytes) reads back: its tree,
    /// and each part's geometry and measured values, a part shared by several members written once.
    ///
    /// Read the bytes with the same build of golf that wrote them.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where a part cannot be written.
    pub fn pickle_bytes(&self) -> Result<Vec<u8>> {
        self.save_tree(crate::GroupTransferOccurrences::capture(self))
    }

    fn save_tree(&self, occurrences: crate::io::TreeIds) -> Result<Vec<u8>> {
        let mut definitions = PartDefinitions::default();
        let root = PickledNode::capture(self, &mut definitions)?;
        encode(
            GROUP_PICKLE_HEADER,
            &PickledGroup {
                occurrences,
                geometry: definitions.geometry,
                parts: definitions.parts,
                events: definitions.events.into_table(),
                root,
            },
        )
    }

    /// A group from bytes that [`pickle_bytes`](Self::pickle_bytes) wrote, with the same tree,
    /// names and entity ids.
    ///
    /// # Errors
    ///
    /// [`Io`](ErrorKind::Io) where the bytes are not a group written by this version of the format,
    /// or cannot be read.
    pub fn from_pickle_bytes(bytes: &[u8]) -> Result<RestoredGroup> {
        let snapshot: PickledGroup = decode(GROUP_PICKLE_HEADER, bytes)?;
        let geometry = restore_geometry(snapshot.geometry)?;
        let parts = snapshot
            .parts
            .into_iter()
            .map(|part| part.restore(&geometry, &snapshot.events))
            .collect::<Result<Vec<_>>>()?;
        Ok(RestoredGroup {
            group: snapshot.root.restore(&parts)?,
            occurrences: crate::GroupTransferOccurrences(snapshot.occurrences.into()),
        })
    }
}

const ASSEMBLY_PICKLE_HEADER: &[u8] = b"GOLFGROUP\x06";

/// An assembly as part definitions and a layout that places them, each definition held once
/// however many times it is placed.
#[derive(Debug)]
pub struct AssemblyModel {
    /// The part definitions, each in its own coordinates.
    pub parts: Vec<Arc<Part>>,
    /// The assemblies and where each places the parts and the other assemblies, by index.
    pub layout: golf_transfer::AssemblyLayout,
}

#[derive(Serialize, Deserialize)]
struct PickledAssembly {
    geometry: Vec<PartGeometrySnapshot>,
    parts: Vec<PickledGroupPart>,
    events: RecordEventTable,
    layout: golf_transfer::AssemblyLayout,
}

impl AssemblyModel {
    /// The assembly as bytes that [`from_pickle_bytes`](Self::from_pickle_bytes) reads back: its
    /// layout, and each part's geometry and measured values.
    ///
    /// Read the bytes with the same build of golf that wrote them.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the layout is not valid or a part cannot be written.
    pub fn pickle_bytes(&self) -> Result<Vec<u8>> {
        self.layout
            .validate(self.parts.len())
            .map_err(encode_error)?;
        let mut definitions = PartDefinitions::default();
        // Each row denotes a distinct editable wrapper. Kernel geometry and event
        // sharing are independent of the wrapper's identity.
        for part in &self.parts {
            definitions.indices.clear();
            definitions.index(part)?;
        }
        encode(
            ASSEMBLY_PICKLE_HEADER,
            &PickledAssembly {
                geometry: definitions.geometry,
                parts: definitions.parts,
                events: definitions.events.into_table(),
                layout: self.layout.clone(),
            },
        )
    }

    /// An assembly from bytes that [`pickle_bytes`](Self::pickle_bytes) wrote, with the same layout
    /// and entity ids.
    ///
    /// # Errors
    ///
    /// [`Io`](ErrorKind::Io) where the bytes are not an assembly written by this version of the
    /// format, cannot be read, or hold a layout that is not valid.
    pub fn from_pickle_bytes(bytes: &[u8]) -> Result<Self> {
        let snapshot: PickledAssembly = decode(ASSEMBLY_PICKLE_HEADER, bytes)?;
        snapshot
            .layout
            .validate(snapshot.parts.len())
            .map_err(decode_error)?;
        let geometry = restore_geometry(snapshot.geometry)?;
        let parts = snapshot
            .parts
            .into_iter()
            .map(|part| part.restore(&geometry, &snapshot.events))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            parts,
            layout: snapshot.layout,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn damaged_geometry_error<T>(bytes: Vec<u8>, load: impl Fn(&[u8]) -> Result<T>) -> ModelError {
        for offset in 0..bytes.len() {
            for bit in 0..8 {
                let mut damaged = bytes.clone();
                damaged[offset] ^= 1 << bit;
                if let Err(error) = load(&damaged)
                    && error.kind == ErrorKind::Io
                    && error.message.starts_with("definition 0 (damaged):")
                {
                    return error;
                }
            }
        }
        panic!("a bitcode-valid damaged geometry record")
    }

    #[test]
    fn saved_geometry_errors_name_the_definition_in_groups_and_assemblies() -> Result<()> {
        let mut part = Part::cuboid(2., 3., 4., None)?;
        part.set_name("damaged")?;
        let part = Arc::new(part);
        let group = Group {
            name: String::new(),
            members: vec![Member::Part(part.clone())],
        };
        let model = AssemblyModel {
            parts: vec![part],
            layout: golf_transfer::AssemblyLayout {
                assemblies: Vec::new(),
                roots: Vec::new(),
                occurrence_id: Default::default(),
                name: "model".into(),
            },
        };

        for error in [
            damaged_geometry_error(group.pickle_bytes()?, Group::from_pickle_bytes),
            damaged_geometry_error(model.pickle_bytes()?, AssemblyModel::from_pickle_bytes),
        ] {
            assert_eq!(error.kind, ErrorKind::Io);
            assert!(error.message.starts_with("definition 0 (damaged):"));
        }
        Ok(())
    }

    #[test]
    fn group_pickle_rejects_unknown_version() -> Result<()> {
        let group = Group {
            name: String::new(),
            members: Vec::new(),
        };
        let mut bytes = group.pickle_bytes()?;
        bytes[GROUP_PICKLE_HEADER.len() - 1] += 1;
        let error = Group::from_pickle_bytes(&bytes).expect_err("unknown group version");
        assert_eq!(error.kind, ErrorKind::Io);
        assert_eq!(error.message, "unsupported pickle format");
        Ok(())
    }

    #[test]
    fn a_group_pickle_of_version_two_is_refused() -> Result<()> {
        const VERSION_TWO: &[u8] = b"GOLFTREE\x02";
        let group = Group {
            name: String::new(),
            members: vec![Member::Part(Arc::new(Part::cuboid(2., 3., 4., None)?))],
        };
        let bytes = group.pickle_bytes()?;
        let body = bytes
            .strip_prefix(GROUP_PICKLE_HEADER)
            .expect("a pickle starts with its header");
        let old = [VERSION_TWO, body].concat();
        let error = Group::from_pickle_bytes(&old).expect_err("a version 2 group pickle");
        assert_eq!(error.kind, ErrorKind::Io);
        assert_eq!(error.message, "unsupported pickle format");
        Ok(())
    }

    #[test]
    fn an_assembly_pickle_of_version_five_is_refused() -> Result<()> {
        const VERSION_FIVE: &[u8] = b"GOLFGROUP\x05";
        let model = AssemblyModel {
            parts: Vec::new(),
            layout: golf_transfer::AssemblyLayout {
                assemblies: Vec::new(),
                roots: Vec::new(),
                occurrence_id: Default::default(),
                name: "model".into(),
            },
        };
        let bytes = model.pickle_bytes()?;
        let body = bytes
            .strip_prefix(ASSEMBLY_PICKLE_HEADER)
            .expect("a pickle starts with its header");
        let old = [VERSION_FIVE, body].concat();
        let error = AssemblyModel::from_pickle_bytes(&old).expect_err("a version 5 pickle");
        assert_eq!(error.kind, ErrorKind::Io);
        assert_eq!(error.message, "unsupported pickle format");
        Ok(())
    }
}
