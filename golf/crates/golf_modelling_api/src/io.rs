/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Parts to and from files, as bytes and text.

use std::collections::HashMap;
use std::sync::Arc;

use golf_core::part::Assembly;
use golf_step_io::ReadReport;
use golf_step_io::StepRead;

use crate::EntityId;
use crate::ErrorKind;
use crate::ModelError;
use crate::Part;
use crate::Result;

/// The parts of a STEP file, each placed where its instance is, and what reading it found.
/// Parasolid imports also return this result.
#[derive(Clone, Debug)]
pub struct StepImport {
    /// One read-only part for each placed instance, placed where the instance is; fork one to edit
    /// it.
    pub parts: Vec<Arc<Part>>,
    /// The file's named product tree, holding the same parts as [`parts`](Self::parts), in the same
    /// order.
    pub group: Group,
    /// What the reader could not read or left out. A STEP warning names its instance; where a
    /// Parasolid conversion is incomplete, the warnings give counts by reason.
    pub warnings: Vec<String>,
    /// The STEP reader's counts of what it read and skipped.
    pub report: ReadReport,
    /// Whether the reader kept all of the source geometry: every face of the STEP file and, for a
    /// Parasolid file, every face and body of the conversion.
    pub complete: bool,
}

/// The parts of a STEP file, one for each placed instance, named as the file names them, with their
/// part and face colours, read with `options`.
///
/// # Examples
///
/// ```
/// use golf_modelling_api::Part;
/// use golf_modelling_api::ReadOptions;
/// use golf_modelling_api::export_step;
/// use golf_modelling_api::import_step;
///
/// let block = Part::cuboid(10., 10., 10., None)?;
/// let text = export_step(&[&block])?;
/// let read = import_step(text.as_bytes(), &ReadOptions::default())?;
/// assert_eq!(read.num_parts(), 1);
/// assert!(read.complete);
/// let mut part = read.fork_part(0)?;
/// part.set_name("block")?;
/// # Ok::<(), golf_modelling_api::ModelError>(())
/// ```
///
/// # Errors
///
/// [`Io`](ErrorKind::Io) where the bytes are not a STEP file that can be read, and
/// [`InvalidArgument`](ErrorKind::InvalidArgument) or [`Failed`](ErrorKind::Failed) where an
/// instance cannot be placed.
pub fn import_step(bytes: &[u8], options: &golf_step_io::ReadOptions) -> Result<StepImport> {
    const OPERATION: &str = "import_step";
    let read = golf_step_io::read(bytes, options)
        .map_err(|e| ModelError::new(ErrorKind::Io, OPERATION, e.to_string()))?;
    placed_import(read, OPERATION)
}

/// The parts of a Parasolid (`.x_t`, `.x_b`, `.xmt_txt`, `.xmt_bin`), SolidWorks (`.sldprt`,
/// `.sldasm`), Solid Edge (`.par`, `.psm`) or NX (`.prt`) file, as [`import_step`] gives a STEP
/// file's. An assembly reads its components from its folder.
///
/// # Errors
///
/// [`Io`](ErrorKind::Io) where the file cannot be read, and the errors of [`import_step`].
pub fn import_parasolid_file(path: &std::path::Path) -> Result<StepImport> {
    let (step, complete, warnings) = read_parasolid(path)?;
    let mut imported = placed_import(step, "import_parasolid_file")?;
    imported.complete &= complete;
    imported.warnings.extend(warnings);
    Ok(imported)
}

impl crate::AssemblyImport {
    /// The assembly of a Parasolid, SolidWorks, Solid Edge or NX file, as
    /// [`import_parasolid_file`] reads it, each part definition read once.
    ///
    /// # Errors
    ///
    /// [`Io`](ErrorKind::Io) where the file cannot be read, and the errors of
    /// [`from_read`](Self::from_read).
    pub fn from_parasolid_file(path: &std::path::Path) -> Result<Self> {
        let (step, complete, warnings) = read_parasolid(path)?;
        let mut imported = Self::from_read(step)?;
        imported.complete &= complete;
        imported.warnings.extend(warnings);
        Ok(imported)
    }
}

fn read_parasolid(path: &std::path::Path) -> Result<(StepRead, bool, Vec<String>)> {
    const OPERATION: &str = "import_parasolid_file";
    let read = golf_xt_io::read_path(path, &Default::default())
        .map_err(|e| ModelError::new(ErrorKind::Io, OPERATION, e.to_string()))?;
    let complete = read.is_complete();
    let mut warnings = Vec::new();
    if !complete {
        warnings.extend(
            read.report
                .faces_left_out
                .iter()
                .map(|(reason, count)| {
                    format!("Parasolid faces left out due to {reason} ({count})")
                })
                .chain(read.report.bodies_skipped.iter().map(|(reason, count)| {
                    format!("Parasolid bodies skipped due to {reason} ({count})")
                })),
        );
    }
    if let Some(assembly) = read.report.solidworks_assembly {
        warnings.extend(assembly.warnings());
    }
    Ok((read.step, complete, warnings))
}

/// The parts of a file that another reader has read into a [`StepRead`], as [`import_step`] gives a
/// STEP file's. `operation` names the reader in errors.
///
/// # Errors
///
/// [`InvalidArgument`](ErrorKind::InvalidArgument) or [`Failed`](ErrorKind::Failed) where an
/// instance cannot be placed.
pub fn import_read(read: StepRead, operation: &'static str) -> Result<StepImport> {
    placed_import(read, operation)
}

fn placed_import(read: StepRead, operation: &'static str) -> Result<StepImport> {
    let assembly = &read.assembly;
    let mut by_leaf = HashMap::new();
    let mut parts = Vec::new();
    for instance in assembly.body_instances() {
        let (placed, _) = placed_copy(assembly, &instance, operation)?;
        let placed = Arc::new(placed);
        by_leaf.insert(instance.key, placed.clone());
        parts.push(placed);
    }
    Ok(StepImport {
        group: product_group(assembly, assembly.root_key(), &by_leaf, operation)?,
        parts,
        warnings: read.warnings.iter().map(ToString::to_string).collect(),
        complete: read.report.faces_skipped == 0,
        report: read.report,
    })
}

fn product_group(
    assembly: &Assembly,
    key: golf_core::part::NodeKey,
    parts: &HashMap<golf_core::part::LeafKey, Arc<Part>>,
    operation: &'static str,
) -> Result<Group> {
    let node = assembly
        .assembly_node(key)
        .map_err(|e| ModelError::invalid(operation, e.to_string()))?;
    let mut members = Vec::new();
    for &child in node.children() {
        match child {
            golf_core::part::Child::Node(key) => {
                let child = assembly
                    .assembly_node(key)
                    .map_err(|e| ModelError::invalid(operation, e.to_string()))?;
                if let [golf_core::part::Child::Leaf(id)] = child.children() {
                    let part = parts
                        .get(id)
                        .ok_or_else(|| ModelError::invalid(operation, "missing placed body"))?;
                    members.push(Member::Part(part.clone()));
                } else {
                    members.push(Member::Group(product_group(
                        assembly, key, parts, operation,
                    )?));
                }
            }
            golf_core::part::Child::Leaf(id) => members.push(Member::Part(
                parts
                    .get(&id)
                    .ok_or_else(|| ModelError::invalid(operation, "missing placed body"))?
                    .clone(),
            )),
        }
    }
    Ok(Group {
        name: node.name.clone(),
        members,
    })
}

fn placed_copy(
    assembly: &Assembly,
    instance: &golf_core::part::BodyInstance,
    operation: &'static str,
) -> Result<(Part, golf_core::part::ChangeMap)> {
    let leaf = assembly
        .placed_body(instance.key)
        .map_err(|e| ModelError::invalid(operation, e.to_string()))?;
    let source = assembly
        .part(leaf.part)
        .ok_or_else(|| ModelError::invalid(operation, "missing leaf part"))?;
    let failed = |e: golf_core::part::OperationError| ModelError::kernel(operation, e.into(), &[]);
    let key = leaf.owner;
    let own_colour = source
        .owner_colour(key)
        .map_err(golf_core::part::OperationError::from)
        .map_err(failed)?;
    let (mut copy, mut revisions) = source.fork_owners(&[key]).map_err(failed)?;
    let colour = leaf
        .colour
        .or(own_colour)
        .or(source.colour())
        .or(instance.ancestor_colour);
    let (_, movement) = copy
        .edit(|op| {
            let key = revisions
                .owner(key)?
                .ok_or(golf_core::part::OperationError::Removed)?;
            let mut batch = op.batch()?;
            batch.set_name(leaf.name.clone())?;
            batch.set_colour(colour)?;
            if leaf.colour.is_some() {
                let record = batch.owner(key)?;
                batch.set_owner_colour(record, leaf.colour)?;
            }
            batch.materialize()?;
            op.move_by(instance.placement.raw()).map(|_| ())
        })
        .map_err(failed)?;
    revisions.then(&movement).map_err(failed)?;
    Ok((Part::from_part(copy)?, revisions))
}

/// How an exported file gives the threads parts record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThreadOutput {
    /// The cylinders stay plain. A STEP file notes each thread on its faces, which
    /// [`import_step`] reads back: its designation, spec, side, hand, starts and where it runs.
    /// Circles at the other diameter at its ends show it in other programs.
    #[default]
    Cosmetic,
    /// Each thread's groove is cut, as [`Part::with_threads_modelled`] cuts it, and a STEP file
    /// holds no thread notes.
    Modelled,
}

/// How to write a STEP file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StepOptions {
    /// How the file gives the threads parts record.
    pub threads: ThreadOutput,
}

/// The text of a STEP file of the parts, each where it is, named by its name or else `part<i>`,
/// with their part and face colours, and their threads as notes, as [`export_step_with`] writes
/// them with the default options.
///
/// # Errors
///
/// [`Io`](ErrorKind::Io) where the STEP writer fails.
pub fn export_step(parts: &[&Part]) -> Result<String> {
    export_step_with(parts, &StepOptions::default())
}

/// The text of a STEP file of the parts, each where it is, named by its name or else `part<i>`,
/// with their part and face colours, and their threads as `options` asks.
///
/// # Errors
///
/// - [`Io`](ErrorKind::Io) where the STEP writer fails.
/// - The errors of [`Part::with_threads_modelled`] where `options` asks to model threads.
pub fn export_step_with(parts: &[&Part], options: &StepOptions) -> Result<String> {
    let root = Group {
        name: String::new(),
        members: parts
            .iter()
            .map(|p| Member::Part(Arc::new(p.snapshot())))
            .collect(),
    };
    written(&root, options, "export_step")
}

/// Parts and groups of parts under one name, as build123d's labelled compounds are.
#[derive(Clone, Debug)]
pub struct Group {
    /// The group's name.
    pub name: String,
    /// The parts and groups in the group, in order.
    pub members: Vec<Member>,
}

/// One member of a [`Group`].
#[derive(Clone, Debug)]
pub enum Member {
    /// A part, shown with its own name and colour.
    Part(Arc<Part>),
    /// A part shown under another name and colour.
    Shown {
        /// The part.
        part: Arc<Part>,
        /// The name to show it under.
        name: String,
        /// The colour to show it in, or `None` for its own.
        colour: Option<crate::Colour>,
    },
    /// A group nested in this one.
    Group(Group),
}

impl Group {
    fn direct_parts(&self) -> impl Iterator<Item = &Arc<Part>> {
        self.members.iter().filter_map(|member| match member {
            Member::Part(part) | Member::Shown { part, .. } => Some(part),
            Member::Group(_) => None,
        })
    }

    /// How many parts are members of this group, not counting those of nested groups.
    pub fn num_parts(&self) -> usize {
        self.direct_parts().count()
    }

    /// A new, editable copy of the part member at `index`, counting only parts.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where there is no part at `index`.
    pub fn fork_part(&self, index: usize) -> Result<Part> {
        self.direct_parts()
            .nth(index)
            .ok_or_else(|| ModelError::invalid("fork_part", "part index out of range"))?
            .fork()
    }

    /// A new, editable copy of each part member, in order, not counting those of nested groups.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where a part cannot be forked.
    pub fn fork_parts(&self) -> Result<Vec<Part>> {
        self.direct_parts().map(|part| part.fork()).collect()
    }
}

macro_rules! imported_parts {
    ($import:ty) => {
        impl $import {
            /// How many parts were read.
            pub fn num_parts(&self) -> usize {
                self.parts.len()
            }

            /// A new, editable copy of the part at `index`.
            ///
            /// # Errors
            ///
            /// [`InvalidArgument`](ErrorKind::InvalidArgument) where there is no part at `index`.
            pub fn fork_part(&self, index: usize) -> Result<Part> {
                self.parts
                    .get(index)
                    .ok_or_else(|| ModelError::invalid("fork_part", "part index out of range"))?
                    .fork()
            }

            /// A new, editable copy of each part, in order.
            ///
            /// # Errors
            ///
            /// [`Failed`](ErrorKind::Failed) where a part cannot be forked.
            pub fn fork_parts(&self) -> Result<Vec<Part>> {
                self.parts.iter().map(|part| part.fork()).collect()
            }
        }
    };
}

imported_parts!(StepImport);
imported_parts!(TransferImport);

/// The text of a STEP file of the group, as [`export_group_with`] writes it with the default
/// options.
///
/// # Errors
///
/// [`Io`](ErrorKind::Io) where the STEP writer fails, and
/// [`InvalidArgument`](ErrorKind::InvalidArgument) where the group cannot be made an assembly.
pub fn export_group(group: &Group) -> Result<String> {
    export_group_with(group, &StepOptions::default())
}

/// The text of a STEP file of the group: each group an assembly of its members, each part named
/// as [`export_step`] names it, by its place in its own group, and their threads as `options`
/// asks. A part that is a member several times is one product.
///
/// # Errors
///
/// - [`Io`](ErrorKind::Io) where the STEP writer fails.
/// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the group cannot be made an assembly.
/// - The errors of [`Part::with_threads_modelled`] where `options` asks to model threads.
pub fn export_group_with(group: &Group, options: &StepOptions) -> Result<String> {
    written(group, options, "export_group")
}

/// The STEP text of the group as the root assembly.
fn written(group: &Group, options: &StepOptions, operation: &'static str) -> Result<String> {
    let group = match options.threads {
        ThreadOutput::Cosmetic => std::borrow::Cow::Borrowed(group),
        ThreadOutput::Modelled => std::borrow::Cow::Owned(modelled(group, &mut HashMap::new())?),
    };
    write(&group_assembly(&group, operation, true)?.0, operation)
}

/// The group with each part's threads cut, a part that is a member several times cut once.
fn modelled(
    group: &Group,
    parts: &mut HashMap<golf_core::part::PartKey, Arc<Part>>,
) -> Result<Group> {
    let members = group
        .members
        .iter()
        .map(|member| {
            Ok(match member {
                Member::Part(shown) => Member::Part(modelled_part(shown, parts)?),
                Member::Shown {
                    part: shown,
                    name,
                    colour,
                } => Member::Shown {
                    part: modelled_part(shown, parts)?,
                    name: name.clone(),
                    colour: *colour,
                },
                Member::Group(nested) => Member::Group(modelled(nested, parts)?),
            })
        })
        .collect::<Result<_>>()?;
    Ok(Group {
        name: group.name.clone(),
        members,
    })
}

/// The part with its threads cut, kept in `parts` by the part's key.
fn modelled_part(
    part: &Arc<Part>,
    parts: &mut HashMap<golf_core::part::PartKey, Arc<Part>>,
) -> Result<Arc<Part>> {
    let key = part.part().key();
    if let Some(modelled) = parts.get(&key) {
        return Ok(modelled.clone());
    }
    let modelled = Arc::new(part.with_threads_modelled()?);
    parts.insert(key, modelled.clone());
    Ok(modelled)
}

type ScriptUses = Vec<(golf_transfer::ScriptUse, Vec<golf_core::part::LeafKey>)>;

fn group_assembly(
    group: &Group,
    operation: &'static str,
    name_products: bool,
) -> Result<(Assembly, ScriptUses)> {
    let mut assembly = Assembly::new();
    let root = assembly.root_key();
    let failed =
        |error: golf_core::part::AssemblyError| ModelError::invalid(operation, error.to_string());
    assembly
        .set_node_metadata(
            root,
            group.name.clone(),
            golf_spaces::typed::Isometry::identity(),
            None,
        )
        .map_err(failed)?;
    let mut uses = Vec::new();
    place_group(
        &mut assembly,
        root,
        group,
        &mut HashMap::new(),
        operation,
        name_products,
        &mut uses,
    )?;
    Ok((assembly, uses))
}

fn place_group(
    assembly: &mut Assembly,
    parent: golf_core::part::NodeKey,
    group: &Group,
    definitions: &mut HashMap<golf_core::part::PartKey, Arc<golf_core::part::Part>>,
    operation: &'static str,
    name_products: bool,
    uses: &mut ScriptUses,
) -> Result<()> {
    let failed =
        |error: golf_core::part::AssemblyError| ModelError::invalid(operation, error.to_string());
    let identity = golf_spaces::typed::Isometry::identity();
    for (i, member) in group.members.iter().enumerate() {
        match member {
            Member::Group(group) => {
                let node = assembly
                    .add_node(parent, group.name.clone(), identity, None)
                    .map_err(failed)?;
                place_group(
                    assembly,
                    node,
                    group,
                    definitions,
                    operation,
                    name_products,
                    uses,
                )?;
            }
            Member::Part(part) | Member::Shown { part, .. } => {
                let shown = match member {
                    Member::Shown { name, colour, .. } => Some((name.clone(), *colour)),
                    _ => None,
                };
                let name = shown
                    .as_ref()
                    .map(|(name, _)| name.as_str())
                    .or_else(|| part.name())
                    .filter(|name| !name_products || !name.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("part{i}"));
                let source = part.part().key();
                let definition = match definitions.entry(source) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let definition = if shown.is_none()
                            && name_products
                            && part.name().is_none_or(str::is_empty)
                        {
                            let mut named = part.fork()?;
                            named.set_name(name.clone())?;
                            named.retained_part()
                        } else {
                            part.retained_part()
                        };
                        assembly.store_part(definition.clone()).map_err(failed)?;
                        entry.insert(definition)
                    }
                };
                let mut leaves = Vec::new();
                for owner in crate::product::product_owners(definition, operation)? {
                    let id = assembly
                        .place_body(
                            parent,
                            golf_core::part::PlacedBody {
                                part: definition.key(),
                                owner,
                                name: name.clone(),
                                colour: shown.as_ref().and_then(|(_, colour)| *colour),
                                placement: identity,
                            },
                        )
                        .map_err(failed)?;
                    leaves.push(id);
                }
                if !name_products {
                    uses.push((
                        golf_transfer::ScriptUse {
                            occurrence_id: golf_transfer::OccurrenceId::new(),
                            parent: parent.into(),
                            position: u32::try_from(i).map_err(|_| {
                                ModelError::invalid(operation, "too many group members")
                            })?,
                            part: definition.key().into(),
                            fallback_name: format!("part{i}"),
                            location: Default::default(),
                            colour: shown.as_ref().and_then(|(_, c)| c.map(Into::into)),
                            name: shown.map(|(name, _)| name),
                            owners: None,
                        },
                        leaves,
                    ));
                }
            }
        }
    }
    Ok(())
}

fn write(assembly: &Assembly, operation: &'static str) -> Result<String> {
    golf_step_io::write(assembly, &Default::default()).map_err(|e| step_error(operation, e))
}

/// `Untracked` where a part's product could not be followed, `Failed` for another tracking error,
/// and `Io` otherwise.
fn step_error(operation: &'static str, error: golf_step_io::WriteError) -> ModelError {
    let kind = match &error {
        golf_step_io::WriteError::Tracking(golf_core::part::TrackingError::Unresolved {
            ..
        }) => ErrorKind::Untracked,
        golf_step_io::WriteError::Tracking(_) => ErrorKind::Failed,
        _ => ErrorKind::Io,
    };
    ModelError::new(kind, operation, error.to_string())
}

/// The entity a literal transfer file ID named at import time.
#[derive(Clone, Debug)]
pub struct TransferEntity {
    /// The ID from the file.
    pub file_id: String,
    /// The handle in the imported definition.
    pub entity: crate::EntityHandle,
}

/// The parts of a transfer file, each placed where its instance is, and for each part the entity
/// id in it of each id text the file names, such as `Face(3v1)`.
#[derive(Clone, Debug)]
pub struct TransferImport {
    /// One read-only part for each placed instance, placed where the instance is; fork one to edit
    /// it.
    pub parts: Vec<Arc<Part>>,
    /// For each part, each id text the file names, such as `Face(3v1)`, with the entity it names in
    /// that part.
    pub entities: Vec<Vec<TransferEntity>>,
    /// What the writer could not write, such as a face that did not mesh.
    pub warnings: Vec<String>,
    /// How the file says to show the model, where it says.
    pub display: Option<TransferDisplay>,
}

/// How a transfer file says to show its model: each part's display, the view, section planes and
/// frame.
pub type TransferDisplay = golf_transfer::Display;

impl TransferImport {
    /// The file IDs and tracked handles for part `part`, preserving all mappings.
    pub fn entity_rows(&self, part: usize) -> Result<&[TransferEntity]> {
        self.entities.get(part).map(Vec::as_slice).ok_or_else(|| {
            ModelError::invalid(
                "entity_rows",
                format!("part {part} of {}", self.entities.len()),
            )
        })
    }
}

/// A transfer file of the group, with each face's mesh and each edge's line within `chord`
/// millimetres and `angle` degrees.
///
/// # Errors
///
/// [`Failed`](ErrorKind::Failed) where the file cannot be written, and
/// [`InvalidArgument`](ErrorKind::InvalidArgument) where the group cannot be made an assembly.
pub fn export_transfer(group: &Group, chord: f64, angle: f64) -> Result<Vec<u8>> {
    group_transfer(group, chord, angle, None, TransferIdentity::Live)
}

/// A transfer file of the group, as [`export_transfer`] writes it, from which reading back gives
/// each face, edge and vertex the id it has here.
///
/// # Errors
///
/// The errors of [`export_transfer`].
pub fn export_transfer_snapshot(group: &Group, chord: f64, angle: f64) -> Result<Vec<u8>> {
    group_transfer(group, chord, angle, None, TransferIdentity::Snapshot)
}

/// A transfer file of the group, as [`export_transfer`] writes it, with how to show the model.
///
/// # Errors
///
/// The errors of [`export_transfer`].
pub fn export_transfer_with_display(
    group: &Group,
    chord: f64,
    angle: f64,
    display: Option<TransferDisplay>,
) -> Result<Vec<u8>> {
    group_transfer(group, chord, angle, display, TransferIdentity::Live)
}

pub(crate) type TreeIds = (
    Vec<golf_transfer::OccurrenceId>,
    Vec<golf_transfer::OccurrenceId>,
);

/// Occurrence identities for repeated exports of one script display tree.
#[derive(Clone, Debug, Default)]
pub struct GroupTransferOccurrences(pub(crate) std::sync::OnceLock<TreeIds>);

impl GroupTransferOccurrences {
    pub(crate) fn capture(group: &Group) -> TreeIds {
        fn visit(
            group: &Group,
            nodes: &mut Vec<golf_transfer::OccurrenceId>,
            members: &mut Vec<golf_transfer::OccurrenceId>,
        ) {
            nodes.push(golf_transfer::OccurrenceId::new());
            for member in &group.members {
                match member {
                    Member::Group(child) => visit(child, nodes, members),
                    Member::Part(_) | Member::Shown { .. } => {
                        members.push(golf_transfer::OccurrenceId::new())
                    }
                }
            }
        }
        let mut ids = (Vec::new(), Vec::new());
        visit(group, &mut ids.0, &mut ids.1);
        ids
    }

    /// Exports a group and retains its occurrence identities across repeated exports.
    ///
    /// # Errors
    ///
    /// The errors of [`export_transfer_with_display`]. Use a new value when the group tree changes.
    pub fn export(
        &self,
        group: &Group,
        chord: f64,
        angle: f64,
        display: Option<TransferDisplay>,
    ) -> Result<Vec<u8>> {
        self.bind(group_transfer_file(
            group,
            chord,
            angle,
            display,
            TransferIdentity::Live,
        )?)?
        .to_bytes()
        .map_err(transfer_export_error)
    }

    fn bind(&self, mut file: golf_transfer::File) -> Result<golf_transfer::File> {
        let golf_transfer::File::Model { model } = &mut file else {
            return Err(ModelError::invalid(
                "export_transfer",
                "expected a complete model",
            ));
        };
        let uses = model
            .script_uses
            .as_mut()
            .ok_or_else(|| ModelError::invalid("export_transfer", "expected script uses"))?;
        let (nodes, members) = self.0.get_or_init(|| {
            (
                model
                    .assembly
                    .nodes
                    .iter()
                    .map(|node| node.occurrence_id)
                    .collect(),
                uses.iter().map(|row| row.occurrence_id).collect(),
            )
        });
        if nodes.len() != model.assembly.nodes.len() || members.len() != uses.len() {
            return Err(ModelError::invalid(
                "export_transfer",
                "display group structure changed",
            ));
        }
        for (row, &identity) in model.assembly.nodes.iter_mut().zip(nodes) {
            row.occurrence_id = identity;
        }
        for (row, &identity) in uses.iter_mut().zip(members) {
            row.occurrence_id = identity;
        }
        for leaf in &mut model.assembly.leaves {
            let golf_transfer::LeafId::Script(scope, _) = leaf.id else {
                return Err(ModelError::invalid(
                    "export_transfer",
                    "expected script leaves",
                ));
            };
            leaf.occurrence_id = members[scope as usize];
        }
        Ok(file)
    }
}

/// A view transfer split into an encoded index file and its distinct encoded part files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitTransfer {
    /// The encoded [`File::Index`](golf_transfer::File::Index) bytes.
    pub index: Vec<u8>,
    /// Each distinct [`File::Part`](golf_transfer::File::Part) file as `(sha256, bytes)` in
    /// first-seen row order, where `sha256` is the 64-digit lowercase hex SHA-256 digest of
    /// `bytes`.
    pub parts: Vec<(String, Vec<u8>)>,
}

fn split_transfer_file(file: golf_transfer::File) -> Result<SplitTransfer> {
    let golf_transfer::File::Model { model } = file else {
        return Err(ModelError::new(
            ErrorKind::Failed,
            "export_transfer",
            "expected a model transfer",
        ));
    };
    let (index, parts) = golf_transfer::split(*model).map_err(transfer_export_error)?;
    let index = golf_transfer::File::Index {
        index: Box::new(index),
    }
    .to_bytes()
    .map_err(transfer_export_error)?;
    Ok(SplitTransfer { index, parts })
}

impl crate::RestoredGroup {
    /// Writes a transfer file of the group for viewing to `output`, as
    /// [`export_transfer_snapshot`] writes one, with the parts numbered from 1 in the file's order.
    ///
    /// # Errors
    ///
    /// The errors of [`export_transfer`], and [`Failed`](ErrorKind::Failed) where `output` cannot
    /// be written.
    pub fn write_view_transfer(
        &self,
        output: &mut impl std::io::Write,
        chord: f64,
        angle: f64,
    ) -> Result<()> {
        self.occurrences
            .bind(group_transfer_file(
                self,
                chord,
                angle,
                None,
                TransferIdentity::View,
            )?)?
            .write_to(output)
            .map_err(transfer_export_error)
    }

    /// Writes a split view transfer of the group using the same identity rules and mesh options as
    /// [`write_view_transfer`](Self::write_view_transfer).
    ///
    /// # Errors
    ///
    /// The errors of [`export_transfer`], and [`Failed`](ErrorKind::Failed) where the transfer
    /// cannot be written.
    pub fn split_view_transfer(&self, chord: f64, angle: f64) -> Result<SplitTransfer> {
        split_transfer_file(self.occurrences.bind(group_transfer_file(
            self,
            chord,
            angle,
            None,
            TransferIdentity::View,
        )?)?)
    }
}

#[derive(Clone, Copy)]
enum TransferIdentity {
    Live,
    Snapshot,
    View,
}

fn use_file_local_part_ids(
    model: &mut golf_transfer::Model,
) -> std::result::Result<(), golf_transfer::Error> {
    let ids = model
        .parts
        .iter_mut()
        .enumerate()
        .map(|(row, part)| {
            let id = golf_transfer::PartRevision::file_local(u64::try_from(row + 1)?);
            Ok((std::mem::replace(&mut part.ownership.part, id), id))
        })
        .collect::<std::result::Result<HashMap<_, _>, golf_transfer::Error>>()?;
    let remap = |id: &mut golf_transfer::PartRevision| {
        *id = ids.get(id).copied().ok_or(golf_transfer::Error::Tree(
            golf_transfer::TreeError::MissingLeafPart,
        ))?;
        Ok(())
    };
    model
        .assembly
        .leaves
        .iter_mut()
        .try_for_each(|leaf| remap(&mut leaf.part))?;
    model
        .script_uses
        .iter_mut()
        .flatten()
        .try_for_each(|member| remap(&mut member.part))
}

fn group_transfer(
    group: &Group,
    chord: f64,
    angle: f64,
    display: Option<TransferDisplay>,
    identity: TransferIdentity,
) -> Result<Vec<u8>> {
    group_transfer_file(group, chord, angle, display, identity)?
        .to_bytes()
        .map_err(transfer_export_error)
}

fn transfer_export_error(error: golf_transfer::Error) -> ModelError {
    ModelError::new(ErrorKind::Failed, "export_transfer", error.to_string())
}

fn group_transfer_file(
    group: &Group,
    chord: f64,
    angle: f64,
    display: Option<TransferDisplay>,
    identity: TransferIdentity,
) -> Result<golf_transfer::File> {
    let (assembly, uses) = group_assembly(group, "export_transfer", false)?;
    transfer_file(&assembly, uses, None, chord, angle, display, identity)
}

fn transfer_file(
    assembly: &Assembly,
    uses: ScriptUses,
    layout: Option<golf_transfer::AssemblyLayout>,
    chord: f64,
    angle: f64,
    display: Option<TransferDisplay>,
    identity: TransferIdentity,
) -> Result<golf_transfer::File> {
    let options = golf_transfer::Options {
        meshes: Some(golf_core::mesh::Tolerance::new(chord, angle.to_radians())),
    };
    let mut model =
        golf_transfer::Model::from_assembly(assembly, &options).map_err(transfer_export_error)?;
    model.layout = layout;
    model.set_script_uses(uses).map_err(transfer_export_error)?;
    if !matches!(identity, TransferIdentity::Live) {
        model.script_slots = Some(
            assembly
                .parts()
                .map(|(_, part)| part.vacant_topology_slots())
                .collect(),
        );
    }
    if matches!(identity, TransferIdentity::View) {
        bind_view_ids(assembly, &mut model)?;
    }
    model.display = display.map(Box::new);
    Ok(golf_transfer::File::Model {
        model: Box::new(model),
    })
}

/// The group that [`export_transfer`] wrote, with its nested groups and member order, and parts
/// that hold no body. Each part keeps the product the file gives it. A use that chooses owners
/// gives a copy of its part with only them and the automatic product, empty where it chooses none;
/// uses of the same owners of a part share that copy.
///
/// # Errors
///
/// - [`Io`](ErrorKind::Io) where the bytes are not a transfer file that can be read.
/// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the file is a change, or does not hold
///   one whole group tree.
pub fn import_group_transfer(bytes: &[u8]) -> Result<Group> {
    use golf_transfer::Child;
    use golf_transfer::File;
    use golf_transfer::Id;

    const OP: &str = "import_group_transfer";
    let failed = |e: golf_transfer::Error| ModelError::new(ErrorKind::Io, OP, e.to_string());
    let invalid = |message| ModelError::invalid(OP, message);
    let File::Model { model } = File::from_bytes(bytes).map_err(failed)? else {
        return Err(invalid("expected a complete group transfer"));
    };
    let uses = model
        .script_uses
        .ok_or_else(|| invalid("missing script part uses"))?;
    let tree = model.assembly;
    let mut parts = HashMap::new();
    for (index, row) in model.parts.into_iter().enumerate() {
        let key = row.ownership.part;
        let (part, map) = match &model.script_slots {
            Some(slots) => row.to_part_with_slots(&slots[index], &[]),
            None => row.to_part(),
        }
        .map_err(failed)?;
        let part =
            crate::assembly_import::with_product(part, row.ownership.product.as_deref(), &map)?;
        if parts
            .insert(key, (Arc::new(Part::from_part(part)?), map))
            .is_some()
        {
            return Err(invalid("duplicate part definition"));
        }
    }
    // A use that chooses owners places a copy with only them; uses that choose the same owners of
    // a part share it.
    let mut chosen =
        HashMap::<(golf_transfer::PartRevision, Vec<golf_transfer::OwnerId>), Arc<Part>>::new();
    let mut members = HashMap::<(Id, usize), golf_transfer::ScriptUse>::new();
    for row in uses {
        if members
            .insert((row.parent, row.position as usize), row)
            .is_some()
        {
            return Err(invalid("duplicate group member position"));
        }
    }
    // Assemble children before their parent without recursing on a user-supplied tree.
    let mut nodes = HashMap::new();
    for node in tree.nodes {
        if nodes.insert(node.id, node).is_some() {
            return Err(invalid("duplicate group node"));
        }
    }
    let mut pending = vec![(tree.root, false, golf_spaces::Rigid::IDENTITY, None)];
    let compose = |parent: golf_spaces::Rigid<golf_spaces::Isometry3>,
                   local: &golf_transfer::geometry::Transform| {
        parent
            .compose(local.to_kernel().map_err(failed)?)
            .map_err(|error| ModelError::invalid(OP, error.to_string()))
    };
    let mut visited = std::collections::HashSet::new();
    let mut groups = HashMap::new();
    while let Some((id, loaded, placement, ancestor_colour)) = pending.pop() {
        let node = nodes
            .get(&id)
            .ok_or_else(|| invalid("missing group node"))?;
        if !loaded {
            if !visited.insert(id) {
                return Err(invalid("repeated group node"));
            }
            let placement = compose(placement, &node.placement)?;
            let ancestor_colour = node
                .colour
                .map(golf_transfer::Colour::to_kernel)
                .transpose()
                .map_err(failed)?
                .or(ancestor_colour);
            pending.push((id, true, placement, ancestor_colour));
            pending.extend(node.children.iter().filter_map(|child| match child {
                Child::Node(key) => Some((*key, false, placement, ancestor_colour)),
                Child::Leaf(_) => None,
            }));
            continue;
        }
        let mut children = node.children.iter().filter_map(|child| match child {
            Child::Node(key) => Some(key),
            Child::Leaf(_) => None,
        });
        let mut ordered = Vec::new();
        loop {
            if let Some(row) = members.remove(&(id, ordered.len())) {
                let (whole, map) = parts
                    .get(&row.part)
                    .ok_or_else(|| invalid("missing part definition"))?;
                let mut part = match row.owners {
                    None => Arc::clone(whole),
                    Some(owners) => match chosen.entry((row.part, owners)) {
                        std::collections::hash_map::Entry::Occupied(entry) => {
                            Arc::clone(entry.get())
                        }
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            let owners = entry
                                .key()
                                .1
                                .iter()
                                .map(|owner| {
                                    map.owners.get(owner).copied().ok_or_else(|| {
                                        invalid("a use chooses an owner the part does not have")
                                    })
                                })
                                .collect::<Result<Vec<_>>>()?;
                            let mut only = whole.retaining(&owners, OP)?;
                            only.set_automatic_product()?;
                            Arc::clone(entry.insert(Arc::new(only.snapshot())))
                        }
                    },
                };
                let placement = compose(placement, &row.location)?;
                let colour = row
                    .colour
                    .map(golf_transfer::Colour::to_kernel)
                    .transpose()
                    .map_err(failed)?;
                let fallback =
                    ancestor_colour.filter(|_| colour.is_none() && part.colour().is_none());
                if placement != golf_spaces::Rigid::IDENTITY || fallback.is_some() {
                    let mut placed = part.fork()?;
                    placed.move_by(&crate::Location::from_pose(*placement.raw())?)?;
                    if fallback.is_some() {
                        placed.set_colour(fallback)?;
                    }
                    part = Arc::new(placed);
                }
                let member = match (row.name, colour) {
                    (None, None) => Member::Part(part),
                    (name, colour) => Member::Shown {
                        name: name.unwrap_or_else(|| {
                            part.name()
                                .filter(|name| !name.is_empty())
                                .map_or(row.fallback_name, str::to_owned)
                        }),
                        part,
                        colour,
                    },
                };
                ordered.push(member);
            } else if let Some(key) = children.next() {
                ordered.push(Member::Group(
                    groups
                        .remove(key)
                        .ok_or_else(|| invalid("missing subgroup"))?,
                ));
            } else {
                break;
            }
        }
        groups.insert(
            id,
            Group {
                name: node.name.clone(),
                members: ordered,
            },
        );
    }
    if visited.len() != nodes.len() || !members.is_empty() {
        return Err(invalid("unreachable group or part use"));
    }
    groups
        .remove(&tree.root)
        .ok_or_else(|| invalid("missing root group"))
}

/// A transfer change file from `before` to `after`, with each face's mesh and each edge's line
/// within `chord` millimetres and `angle` degrees.
///
/// `after` must be a later version of `before`, or the result of an edit of a fork of it.
///
/// # Errors
///
/// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the edit history does not link the two
///   parts.
/// - [`Failed`](ErrorKind::Failed) where a part is not a committed version, or the file cannot be
///   written.
pub fn transfer_change(before: &Part, after: &Part, chord: f64, angle: f64) -> Result<Vec<u8>> {
    let source = before.part().key();
    let target = after.part().key();
    for part in [before, after] {
        part.part()
            .check_committed_source()
            .map_err(|error| ModelError::kernel("transfer_change", error.into(), &[]))?;
    }
    let record = after.operation_record();
    let related = if source.stream() == target.stream() {
        source.version() < target.version()
    } else {
        before.part().unedited_origin().is_some_and(|origin| {
            origin.stream() == target.stream() && origin.version() <= target.version()
        }) || record.is_some_and(|r| r.input == source && r.output == target)
            || after.part().descends_from(before.part())
    };
    if !related {
        return Err(ModelError::invalid(
            "transfer_change",
            "expected an earlier state linked to the result by its edit history",
        ));
    }
    let failed = |e: golf_transfer::Error| {
        ModelError::new(ErrorKind::Failed, "transfer_change", e.to_string())
    };
    let options = golf_transfer::Options {
        meshes: Some(golf_core::mesh::Tolerance::new(chord, angle.to_radians())),
    };
    let (part_change, _) =
        golf_transfer::PartChange::between_recorded(before.part(), after.part(), &options, record)
            .map_err(failed)?;
    let change = golf_transfer::Change {
        parts: vec![part_change],
        record: record.map(golf_transfer::Record::from_kernel),
        ..Default::default()
    };
    golf_transfer::File::Change {
        change: Box::new(change),
    }
    .to_bytes()
    .map_err(failed)
}

/// The transfer file of a whole model with a change file applied.
///
/// # Errors
///
/// - [`WrongBase`](ErrorKind::WrongBase) where the change is from a part version the model does
///   not have, including one that names only a row of a view export.
/// - [`RefreshRequired`](ErrorKind::RefreshRequired) where the change alters which owners make
///   up a part that the model places body by body.
/// - [`Io`](ErrorKind::Io) where a file cannot be read, or the change does not apply to the model.
/// - [`InvalidArgument`](ErrorKind::InvalidArgument) where `model` is not a model file or `change`
///   is not a change file.
pub fn apply_transfer_change(model: &[u8], change: &[u8]) -> Result<Vec<u8>> {
    let failed = |e: golf_transfer::Error| {
        let kind = match e {
            golf_transfer::Error::Change(golf_transfer::ChangeError::WrongBase) => {
                ErrorKind::WrongBase
            }
            golf_transfer::Error::Change(golf_transfer::ChangeError::RefreshRequired) => {
                ErrorKind::RefreshRequired
            }
            _ => ErrorKind::Io,
        };
        ModelError::new(kind, "apply_transfer_change", e.to_string())
    };
    let not = |what: &str| {
        ModelError::new(
            ErrorKind::InvalidArgument,
            "apply_transfer_change",
            format!("the {what} file is not a {what}"),
        )
    };
    let golf_transfer::File::Model { mut model } =
        golf_transfer::File::from_bytes(model).map_err(failed)?
    else {
        return Err(not("model"));
    };
    let golf_transfer::File::Change { change } =
        golf_transfer::File::from_bytes(change).map_err(failed)?
    else {
        return Err(not("change"));
    };
    model.apply(&change).map_err(failed)?;
    golf_transfer::File::Model { model }
        .to_bytes()
        .map_err(failed)
}

/// The parts of a transfer file of a whole model, each a read-only part placed where its instance
/// is, with the ids the file names.
///
/// # Errors
///
/// - [`Io`](ErrorKind::Io) where the bytes are not a model transfer file that can be read.
/// - [`InvalidArgument`](ErrorKind::InvalidArgument) or [`Failed`](ErrorKind::Failed) where an
///   instance cannot be placed.
pub fn import_transfer(bytes: &[u8]) -> Result<TransferImport> {
    let failed =
        |e: golf_transfer::Error| ModelError::new(ErrorKind::Io, "import_transfer", e.to_string());
    let golf_transfer::File::Model { model } =
        golf_transfer::File::from_bytes(bytes).map_err(failed)?
    else {
        return Err(ModelError::new(
            ErrorKind::Io,
            "import_transfer",
            "the file is a change, not a model".to_owned(),
        ));
    };
    let read = model.read_assembly().map_err(failed)?;
    let assembly = &read.assembly;
    let instances = assembly.body_instances();
    let (parts, entities) = instances
        .into_iter()
        .map(|instance| {
            let map = read
                .maps
                .get(&instance.key)
                .ok_or_else(|| ModelError::invalid("import_transfer", "missing leaf id map"))?;
            let failed = |error: golf_core::part::OperationError| {
                ModelError::kernel("import_transfer", error.into(), &[])
            };
            let (shared, revisions) = placed_copy(assembly, &instance, "import_transfer")?;
            let ids = map
                .vertices
                .iter()
                .flat_map(|(id, keys)| keys.iter().map(move |key| (id, key)))
                .map(|(id, &key)| {
                    Ok((
                        id.text("Vertex"),
                        EntityId::from(revisions.vertex(key).map_err(failed)?.ok_or_else(
                            || {
                                ModelError::invalid(
                                    "import_transfer",
                                    "a placed vertex was removed",
                                )
                            },
                        )?),
                    ))
                })
                .chain(
                    map.edges
                        .iter()
                        .flat_map(|(id, keys)| keys.iter().map(move |key| (id, key)))
                        .map(|(id, &key)| {
                            Ok((
                                id.text("Edge"),
                                EntityId::from(revisions.edge(key).map_err(failed)?.ok_or_else(
                                    || {
                                        ModelError::invalid(
                                            "import_transfer",
                                            "a placed edge was removed",
                                        )
                                    },
                                )?),
                            ))
                        }),
                )
                .chain(
                    map.faces
                        .iter()
                        .flat_map(|(id, keys)| keys.iter().map(move |key| (id, key)))
                        .map(|(id, &key)| {
                            Ok((
                                id.text("Face"),
                                EntityId::from(revisions.face(key).map_err(failed)?.ok_or_else(
                                    || {
                                        ModelError::invalid(
                                            "import_transfer",
                                            "a placed face was removed",
                                        )
                                    },
                                )?),
                            ))
                        }),
                )
                .collect::<Result<Vec<_>>>()?;
            let mut ids = ids;
            ids.sort_unstable();
            let rows = ids
                .into_iter()
                .map(|(file_id, key)| {
                    let entity = shared.debug_entity_by_record_key(key).ok_or_else(|| {
                        ModelError::invalid(
                            "import_transfer",
                            "transfer entity has no tracked identity",
                        )
                    })?;
                    Ok(TransferEntity { file_id, entity })
                })
                .collect::<Result<_>>()?;
            Ok((Arc::new(shared.snapshot()), rows))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .unzip();
    Ok(TransferImport {
        parts,
        entities,
        warnings: model.warnings,
        display: model.display.map(|display| *display),
    })
}

/// A part made of mesh faces from an STL file, text or binary. Triangles that meet at edges turning
/// by less than `angle` degrees are one face.
///
/// # Errors
///
/// [`Io`](ErrorKind::Io) where the bytes are not an STL file, or its triangles cannot make a part.
pub fn import_stl(bytes: &[u8], angle: f64) -> Result<Part> {
    let io =
        |e: &dyn std::fmt::Display| ModelError::new(ErrorKind::Io, "import_stl", e.to_string());
    let facets = golf_facets::read_stl(bytes).map_err(|e| io(&e))?;
    let part = golf_core::part::from_facets(&facets, angle.to_radians()).map_err(|e| io(&e))?;
    Part::from_part(part)
}

impl crate::AssemblyModel {
    fn transfer_definitions(&self) -> Result<(Vec<&Part>, golf_transfer::AssemblyLayout)> {
        use golf_transfer::AssemblyLayout;
        use golf_transfer::Definition;
        use golf_transfer::PlacementRecord;

        self.layout
            .validate(self.parts.len())
            .map_err(|e| ModelError::invalid("materialize assembly", e.to_string()))?;
        let mut used_parts = vec![false; self.parts.len()];
        let mut used_assemblies = vec![false; self.layout.assemblies.len()];
        let mut pending: Vec<_> = self.layout.roots.iter().map(|row| row.target).collect();
        while let Some(target) = pending.pop() {
            match target {
                Definition::Part(i) => used_parts[i] = true,
                Definition::Assembly(i) if !std::mem::replace(&mut used_assemblies[i], true) => {
                    pending.extend(
                        self.layout.assemblies[i]
                            .children
                            .iter()
                            .map(|row| row.target),
                    );
                }
                Definition::Assembly(_) => {}
            }
        }
        if used_parts.iter().all(|used| *used) && used_assemblies.iter().all(|used| *used) {
            return Ok((
                self.parts.iter().map(Arc::as_ref).collect(),
                self.layout.clone(),
            ));
        }

        let indices = |used: &[bool]| {
            used.iter()
                .scan(0, |next, &used| {
                    let index = *next;
                    *next += usize::from(used);
                    Some(index)
                })
                .collect::<Vec<_>>()
        };
        let part_indices = indices(&used_parts);
        let assembly_indices = indices(&used_assemblies);
        let remap = |row: &PlacementRecord| PlacementRecord {
            target: match row.target {
                Definition::Part(i) => Definition::Part(part_indices[i]),
                Definition::Assembly(i) => Definition::Assembly(assembly_indices[i]),
            },
            ..row.clone()
        };
        let parts = self
            .parts
            .iter()
            .zip(used_parts)
            .filter(|(_, used)| *used)
            .map(|(part, _)| part.as_ref())
            .collect();
        let assemblies = self
            .layout
            .assemblies
            .iter()
            .zip(used_assemblies)
            .filter(|(_, used)| *used)
            .map(|(definition, _)| golf_transfer::AssemblyDefinition {
                occurrence_id: definition.occurrence_id,
                name: definition.name.clone(),
                children: definition.children.iter().map(remap).collect(),
            })
            .collect();
        let roots = self.layout.roots.iter().map(remap).collect();
        Ok((
            parts,
            AssemblyLayout {
                assemblies,
                roots,
                ..self.layout.clone()
            },
        ))
    }

    fn native(&self) -> Result<(Assembly, ScriptUses, golf_transfer::AssemblyLayout)> {
        use golf_core::part::NodeKey;
        use golf_core::part::Owner;
        use golf_core::part::PlacedBody;
        use golf_core::part::Placement;
        use golf_transfer::Definition;
        use golf_transfer::PlacementRecord;

        const OP: &str = "materialize assembly";
        let failed = |e: golf_core::part::AssemblyError| ModelError::invalid(OP, e.to_string());
        let invalid = |e: golf_transfer::Error| ModelError::invalid(OP, e.to_string());
        let (definitions, layout) = self.transfer_definitions()?;
        let mut assembly = Assembly::new();
        let mut keys = Vec::with_capacity(definitions.len());
        for definition in &definitions {
            let mut part = definition.retained_part();
            if assembly.part(part.key()).is_some() {
                part = definition.fork()?.retained_part();
            }
            keys.push(assembly.store_part(part).map_err(failed)?);
        }
        let root = assembly.root_key();
        assembly
            .set_node_metadata(root, layout.name.clone(), Placement::identity(), None)
            .map_err(failed)?;
        assembly
            .set_node_occurrence(root, layout.occurrence_id)
            .map_err(failed)?;
        let mut uses = Vec::new();
        let mut stack: Vec<(NodeKey, usize, &PlacementRecord)> = layout
            .roots
            .iter()
            .enumerate()
            .rev()
            .map(|(index, row)| (root, index, row))
            .collect();
        while let Some((parent, index, row)) = stack.pop() {
            let at = Placement::from_rigid(row.location.to_kernel().map_err(invalid)?);
            let colour = row
                .colour
                .map(|c| c.to_kernel())
                .transpose()
                .map_err(invalid)?;
            match row.target {
                Definition::Assembly(target) => {
                    let child = &layout.assemblies[target];
                    let name = row.name.as_ref().unwrap_or(&child.name).clone();
                    let node = assembly
                        .add_node(parent, name, at, colour)
                        .map_err(failed)?;
                    assembly
                        .set_node_occurrence(node, row.occurrence_id)
                        .map_err(failed)?;
                    stack.extend(
                        child
                            .children
                            .iter()
                            .enumerate()
                            .rev()
                            .map(|(i, p)| (node, i, p)),
                    );
                }
                Definition::Part(target) => {
                    let part = keys[target];
                    let definition = definitions[target];
                    let fallback = format!("part{index}");
                    let name = row
                        .name
                        .as_deref()
                        .or(definition.name())
                        .unwrap_or(&fallback);
                    let placed = assembly
                        .part(part)
                        .ok_or_else(|| ModelError::invalid(OP, "missing part"))?;
                    let chosen = row
                        .bodies
                        .as_deref()
                        .map(|bodies| crate::product::chosen_bodies(placed, bodies, OP))
                        .transpose()?;
                    let owners = match &chosen {
                        Some(bodies) => bodies.iter().copied().map(Owner::Body).collect(),
                        None => crate::product::product_owners(placed, OP)?,
                    };
                    let leaves = owners
                        .into_iter()
                        .map(|owner| {
                            assembly
                                .place_body(
                                    parent,
                                    PlacedBody {
                                        part,
                                        owner,
                                        placement: at,
                                        name: name.to_owned(),
                                        colour,
                                    },
                                )
                                .map_err(failed)
                        })
                        .collect::<Result<_>>()?;
                    uses.push((
                        golf_transfer::ScriptUse {
                            occurrence_id: row.occurrence_id,
                            parent: parent.into(),
                            position: u32::try_from(index)
                                .map_err(|_| ModelError::invalid(OP, "too many placements"))?,
                            part: part.into(),
                            fallback_name: fallback,
                            name: row.name.clone(),
                            colour: row.colour,
                            location: row.location.clone(),
                            owners: chosen.map(|bodies| {
                                bodies
                                    .into_iter()
                                    .map(|key| golf_transfer::OwnerId::Body(key.into()))
                                    .collect()
                            }),
                        },
                        leaves,
                    ));
                }
            }
        }
        // A transfer file gives the owners each use places, not the handles that chose them.
        let mut layout = layout;
        for row in layout
            .assemblies
            .iter_mut()
            .flat_map(|a| &mut a.children)
            .chain(&mut layout.roots)
        {
            row.bodies = None;
        }
        Ok((assembly, uses, layout))
    }

    /// The STEP text of the assembly, with each part definition written once and placed where the
    /// layout places it. Placements of the same bodies of a part share one definition, and bodies
    /// that are the part's whole product share the part's.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the layout names a part or assembly
    ///   the model does not have, or a placement cannot be written.
    /// - [`Untracked`](ErrorKind::Untracked) where a part's product or a placement's bodies cannot
    ///   be followed.
    /// - [`Io`](ErrorKind::Io) where the STEP writer fails.
    pub fn export_step(&self) -> Result<String> {
        self.export_step_with(&StepOptions::default())
    }

    /// The STEP text of the assembly, as [`export_step`](Self::export_step) writes it, with the
    /// parts' threads as `options` asks.
    ///
    /// # Errors
    ///
    /// The errors of [`export_step`](Self::export_step), and of
    /// [`Part::with_threads_modelled`] where `options` asks to model threads.
    pub fn export_step_with(&self, options: &StepOptions) -> Result<String> {
        use golf_step_io::ProductDefinition;
        use golf_step_io::ProductUse;
        use golf_transfer::Definition;
        const OP: &str = "export_step";
        self.layout
            .validate(self.parts.len())
            .map_err(|e| ModelError::invalid(OP, e.to_string()))?;
        let modelled = match options.threads {
            ThreadOutput::Cosmetic => Vec::new(),
            ThreadOutput::Modelled => self
                .parts
                .iter()
                .map(|part| part.with_threads_modelled())
                .collect::<Result<Vec<_>>>()?,
        };
        let parts = match options.threads {
            ThreadOutput::Cosmetic => self.parts.iter().map(Arc::as_ref).collect::<Vec<_>>(),
            ThreadOutput::Modelled => modelled.iter().collect(),
        };
        // The owners a placement of one body places, for each such placement, and one product
        // for each part and set of owners.
        let rows = self
            .layout
            .assemblies
            .iter()
            .flat_map(|a| &a.children)
            .chain(&self.layout.roots);
        let mut chosen = HashMap::new();
        let mut subsets = Vec::new();
        for row in rows {
            let (Definition::Part(index), Some(bodies)) = (row.target, &row.bodies) else {
                continue;
            };
            let part = parts[index].part();
            let owners = crate::product::chosen_bodies(part, bodies, OP)?
                .into_iter()
                .map(golf_core::part::Owner::Body)
                .collect::<Vec<_>>();
            // Bodies that are the part's whole product place what a placement of the part does.
            if owners == crate::product::product_owners(part, OP)? {
                chosen.insert(std::ptr::from_ref(row), index);
                continue;
            }
            let at = match subsets
                .iter()
                .position(|(at, known)| *at == index && *known == owners)
            {
                Some(at) => at,
                None => {
                    subsets.push((index, owners.clone()));
                    subsets.len() - 1
                }
            };
            chosen.insert(std::ptr::from_ref(row), self.parts.len() + at);
        }
        let target = |row: &golf_transfer::PlacementRecord| match row.target {
            _ if row.bodies.is_some() => chosen[&std::ptr::from_ref(row)],
            Definition::Part(i) => i,
            Definition::Assembly(i) => self.parts.len() + subsets.len() + i,
        };
        let placement = |row: &golf_transfer::PlacementRecord| -> Result<ProductUse> {
            let name = row.name.as_deref().unwrap_or("");
            let failed = |e: golf_transfer::Error| ModelError::invalid(OP, e.to_string());
            Ok(ProductUse {
                definition: target(row),
                name: name.to_owned(),
                placement: row.location.to_kernel().map_err(failed)?,
                colour: row
                    .colour
                    .map(|c| c.to_kernel())
                    .transpose()
                    .map_err(failed)?,
            })
        };
        let mut definitions: Vec<_> = parts
            .iter()
            .map(|part| ProductDefinition::Part(part.part()))
            .chain(
                subsets
                    .iter()
                    .map(|(index, owners)| ProductDefinition::Owners {
                        part: parts[*index].part(),
                        owners: owners.clone(),
                    }),
            )
            .collect();
        for node in &self.layout.assemblies {
            definitions.push(ProductDefinition::Assembly {
                name: &node.name,
                uses: node
                    .children
                    .iter()
                    .map(&placement)
                    .collect::<Result<_>>()?,
            });
        }
        let root = match self.layout.roots.as_slice() {
            [only]
                if only.location == Default::default()
                    && only.name.is_none()
                    && only.colour.is_none() =>
            {
                target(only)
            }
            roots => {
                let index = definitions.len();
                definitions.push(ProductDefinition::Assembly {
                    name: "model",
                    uses: roots.iter().map(placement).collect::<Result<_>>()?,
                });
                index
            }
        };
        golf_step_io::write_products(&definitions, root, &Default::default())
            .map(|(text, _)| text)
            .map_err(|e| step_error("export_step", e))
    }

    /// A transfer file of the assembly, with each face's mesh and each edge's line within `chord`
    /// millimetres and `angle` degrees. Where `preserve_ids`, reading the file back gives each
    /// entity the id it has here.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the layout is not valid, and
    /// [`Failed`](ErrorKind::Failed) where the file cannot be written.
    pub fn export_transfer(&self, chord: f64, angle: f64, preserve_ids: bool) -> Result<Vec<u8>> {
        let (assembly, uses, layout) = self.native()?;
        let identity = if preserve_ids {
            TransferIdentity::Snapshot
        } else {
            TransferIdentity::Live
        };
        transfer_file(&assembly, uses, Some(layout), chord, angle, None, identity)?
            .to_bytes()
            .map_err(transfer_export_error)
    }

    /// Writes a transfer file of the assembly for viewing to `output`, as
    /// [`crate::RestoredGroup::write_view_transfer`] writes one.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the layout is not valid, and
    /// [`Failed`](ErrorKind::Failed) where the file cannot be written.
    pub fn write_view_transfer(
        &self,
        output: &mut impl std::io::Write,
        chord: f64,
        angle: f64,
    ) -> Result<()> {
        let (assembly, uses, layout) = self.native()?;
        transfer_file(
            &assembly,
            uses,
            Some(layout),
            chord,
            angle,
            None,
            TransferIdentity::View,
        )?
        .write_to(output)
        .map_err(transfer_export_error)
    }

    /// Writes a split view transfer of the assembly using the same identity rules and mesh options
    /// as [`write_view_transfer`](Self::write_view_transfer).
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the layout is not valid, and
    /// [`Failed`](ErrorKind::Failed) where the transfer cannot be written.
    pub fn split_view_transfer(&self, chord: f64, angle: f64) -> Result<SplitTransfer> {
        let (assembly, uses, layout) = self.native()?;
        split_transfer_file(transfer_file(
            &assembly,
            uses,
            Some(layout),
            chord,
            angle,
            None,
            TransferIdentity::View,
        )?)
    }
}

fn bind_view_ids(assembly: &Assembly, model: &mut golf_transfer::Model) -> Result<()> {
    model.identities = Some(
        assembly
            .parts()
            .zip(&model.parts)
            .map(|((_, part), row)| golf_transfer::DefinitionIds::from_part(part, row))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(transfer_export_error)?,
    );
    use_file_local_part_ids(model).map_err(transfer_export_error)?;
    Ok(())
}

/// Reads a browser import directly into a view, retaining shared STEP definitions before placement.
///
/// # Errors
///
/// Returns a model error when import or transfer encoding fails.
pub fn import_view(
    bytes: &[u8],
    stl_name: Option<&str>,
    chord: f64,
    angle: f64,
) -> Result<Vec<u8>> {
    if let Some(name) = stl_name {
        let mut part = import_stl(bytes, 10.)?;
        part.set_name(name)?;
        return group_transfer(
            &Group {
                name: name.into(),
                members: vec![Member::Part(Arc::new(part))],
            },
            chord,
            angle,
            None,
            TransferIdentity::View,
        );
    }
    let read = golf_step_io::read(bytes, &golf_step_io::ReadOptions::default())
        .map_err(|e| ModelError::new(ErrorKind::Io, "import_step", e.to_string()))?;
    let options = golf_transfer::Options {
        meshes: Some(golf_core::mesh::Tolerance::new(chord, angle.to_radians())),
    };
    let mut model = golf_transfer::Model::from_assembly(&read.assembly, &options)
        .map_err(transfer_export_error)?;
    bind_view_ids(&read.assembly, &mut model)?;
    model
        .warnings
        .extend(read.warnings.iter().map(ToString::to_string));
    golf_transfer::File::Model {
        model: Box::new(model),
    }
    .to_bytes()
    .map_err(transfer_export_error)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use golf_transfer::AssemblyLayout;
    use golf_transfer::Definition;
    use golf_transfer::File;
    use golf_transfer::PlacementRecord;
    use golf_transfer::geometry::Transform;

    use crate::AssemblyModel;
    use crate::Group;
    use crate::Location;
    use crate::Member;
    use crate::Part;

    fn placement(target: Definition, location: Location, name: Option<&str>) -> PlacementRecord {
        PlacementRecord {
            occurrence_id: Default::default(),
            target,
            location: Transform::from_kernel(location.pose()),
            name: name.map(str::to_owned),
            colour: None,
            bodies: None,
        }
    }

    #[test]
    fn assembly_split_view_transfer_joins_to_write_view_transfer() {
        let plate = Arc::new(Part::cuboid(20., 15., 4., None).expect("plate"));
        let pin_a = Arc::new(Part::cylinder(2., 8., None).expect("pin a"));
        let pin_b = Arc::new(Part::cylinder(2., 8., None).expect("pin b"));
        let model = AssemblyModel {
            parts: vec![plate.clone(), pin_a, pin_b],
            layout: AssemblyLayout {
                occurrence_id: Default::default(),
                name: "rig".into(),
                assemblies: Vec::new(),
                roots: vec![
                    placement(Definition::Part(0), Location::IDENTITY, Some("plate")),
                    placement(
                        Definition::Part(1),
                        Location::translation(10., 0., 0.).expect("x10"),
                        Some("pin_a"),
                    ),
                    placement(
                        Definition::Part(1),
                        Location::translation(20., 0., 0.).expect("x20"),
                        Some("pin_a_2"),
                    ),
                    placement(
                        Definition::Part(2),
                        Location::translation(30., 0., 0.).expect("x30"),
                        Some("pin_b"),
                    ),
                ],
            },
        };

        let mut whole = Vec::new();
        model
            .write_view_transfer(&mut whole, 0.1, 15.)
            .expect("whole view transfer");
        let split = model
            .split_view_transfer(0.1, 15.)
            .expect("split view transfer");
        assert_eq!(split.parts.len(), 2, "pin_a and pin_b share one part file");

        let File::Index { index } = File::from_bytes(&split.index).expect("decode index") else {
            panic!("split_view_transfer writes File::Index");
        };
        assert_eq!(index.parts.len(), 3);
        assert_eq!(index.parts[1].sha256, index.parts[2].sha256);
        let ids = index.identities.as_ref().expect("saved definitions");
        assert_ne!(ids[1].revision, ids[2].revision);
        assert_eq!(ids[1].numbers[3].len(), 3);

        let by_sha: HashMap<String, Vec<u8>> = split.parts.iter().cloned().collect();
        let joined = golf_transfer::join(&index, |sha| by_sha.get(sha)).expect("join");
        let joined_bytes = File::Model {
            model: Box::new(joined),
        }
        .to_bytes()
        .expect("encode joined");
        assert_eq!(joined_bytes, whole);

        // The plate written as its own model gives the same part file bytes.
        let standalone = AssemblyModel {
            parts: vec![plate],
            layout: AssemblyLayout {
                occurrence_id: Default::default(),
                name: "plate".into(),
                assemblies: Vec::new(),
                roots: vec![placement(
                    Definition::Part(0),
                    Location::IDENTITY,
                    Some("plate"),
                )],
            },
        };
        let standalone_split = standalone
            .split_view_transfer(0.1, 15.)
            .expect("standalone split");
        assert_eq!(standalone_split.parts.len(), 1);
        assert_eq!(standalone_split.parts[0], split.parts[0]);
    }

    #[test]
    fn restored_group_split_view_transfer_joins_to_write_view_transfer() {
        let block = Arc::new(Part::cuboid(3., 4., 5., None).expect("block"));
        let pin = Arc::new(Part::cylinder(1., 4., None).expect("pin"));
        let group = Group {
            name: "stand".into(),
            members: vec![
                Member::Part(block.clone()),
                Member::Group(Group {
                    name: "sub".into(),
                    members: vec![Member::Part(block), Member::Part(pin)],
                }),
            ],
        };
        let pickle = group.pickle_bytes().expect("pickle");
        let restored = Group::from_pickle_bytes(&pickle).expect("restore");

        let mut whole = Vec::new();
        restored
            .write_view_transfer(&mut whole, 0.1, 15.)
            .expect("whole transfer");
        let split = restored
            .split_view_transfer(0.1, 15.)
            .expect("split transfer");
        let File::Index { index } = File::from_bytes(&split.index).expect("decode index") else {
            panic!("split_view_transfer writes File::Index");
        };
        let by_sha: HashMap<String, Vec<u8>> = split.parts.into_iter().collect();
        let joined = golf_transfer::join(&index, |sha| by_sha.get(sha)).expect("join");
        let joined_bytes = File::Model {
            model: Box::new(joined),
        }
        .to_bytes()
        .expect("encode joined");
        assert_eq!(joined_bytes, whole);
    }
}
