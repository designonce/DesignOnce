/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::sync::Arc;

use golf_core::part::Assembly;
use golf_core::part::Child;
use golf_core::part::LeafKey;
use golf_core::part::NodeKey;
use golf_core::part::Owner;
use golf_core::part::PartKey;
use golf_core::part::Placement;
use golf_step_io::ProductOccurrence;
use golf_step_io::StepRead;
use golf_transfer::AssemblyDefinition;
use golf_transfer::AssemblyLayout;
use golf_transfer::Definition;
use golf_transfer::PlacementRecord;
use golf_transfer::geometry::Transform;

use crate::AssemblyModel;
use crate::ErrorKind;
use crate::ModelError;
use crate::Part;
use crate::ReadReport;
use crate::Result;

/// An assembly read from a file, each part definition read once, and what reading it found.
pub struct AssemblyImport {
    /// The part definitions and where the assembly places them.
    pub model: AssemblyModel,
    /// What the reader could not read or left out, each naming the instance or giving counts by
    /// reason.
    pub warnings: Vec<String>,
    /// The STEP reader's counts of what it read and skipped.
    pub report: ReadReport,
    /// Whether every face of the file was read, and, for a Parasolid file, the conversion kept
    /// every face and body.
    pub complete: bool,
}

impl AssemblyImport {
    /// The assembly of a STEP file, read with `options`.
    ///
    /// # Errors
    ///
    /// - [`Io`](ErrorKind::Io) where the bytes are not a STEP file that can be read.
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where its product tree cannot be read,
    ///   such as one nested more than 256 deep.
    pub fn from_step(bytes: &[u8], options: &golf_step_io::ReadOptions) -> Result<Self> {
        let read = golf_step_io::read(bytes, options)
            .map_err(|e| ModelError::new(ErrorKind::Io, "import_step", e.to_string()))?;
        Self::from_read(read)
    }

    /// The assembly of a file that another reader has read into a [`StepRead`].
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where its product tree cannot be read, such
    /// as one nested more than 256 deep.
    pub fn from_read(read: StepRead) -> Result<Self> {
        Ok(Self {
            model: AssemblyModel::from_body_tree(&read.assembly, &read.products)?,
            warnings: read.warnings.iter().map(ToString::to_string).collect(),
            complete: read.report.faces_skipped == 0,
            report: read.report,
        })
    }
}

const OP: &str = "import assembly";

struct Reader<'a> {
    source: &'a Assembly,
    products: &'a HashMap<NodeKey, ProductOccurrence>,
    definitions: HashMap<u64, Definition>,
    selections: HashMap<(PartKey, Owner), usize>,
    model: AssemblyModel,
}

impl AssemblyModel {
    /// The part definitions and layout of a kernel assembly, with each product's name and placement
    /// from `products` where it has an entry. Each distinct product, and each distinct body used,
    /// is one part.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the tree cannot be read, such as one
    /// nested more than 256 deep.
    pub fn from_body_tree(
        source: &Assembly,
        products: &HashMap<NodeKey, ProductOccurrence>,
    ) -> Result<Self> {
        let reader = Reader::read(source, products)?;
        Ok(reader.model)
    }
}

impl<'a> Reader<'a> {
    fn read(
        source: &'a Assembly,
        products: &'a HashMap<NodeKey, ProductOccurrence>,
    ) -> Result<Self> {
        let mut reader = Self {
            source,
            products,
            definitions: HashMap::new(),
            selections: HashMap::new(),
            model: AssemblyModel {
                parts: Vec::new(),
                layout: AssemblyLayout::default(),
            },
        };
        let root = reader.node(source.root_key(), 0)?;
        reader.model.layout.roots.push(root);
        reader
            .model
            .layout
            .validate(reader.model.parts.len())
            .map_err(|e| ModelError::invalid(OP, e.to_string()))?;
        Ok(reader)
    }
}

impl Reader<'_> {
    fn part(&self, key: PartKey) -> Result<&golf_core::part::Part> {
        self.source
            .part(key)
            .map(Arc::as_ref)
            .ok_or_else(|| ModelError::invalid(OP, "missing source part"))
    }

    fn item_part(&mut self, product: &ProductOccurrence) -> Result<Definition> {
        let part = match product.items.as_slice() {
            [(key, placement)] if *placement == Placement::identity() => {
                self.part(*key)?
                    .fork()
                    .map_err(|e| ModelError::kernel(OP, e.into(), &[]))?
                    .0
            }
            items => {
                let operands = items
                    .iter()
                    .map(|(key, at)| Ok((self.part(*key)?, *at.raw())))
                    .collect::<Result<Vec<_>>>()?;
                golf_ops::combined_in_frames(&operands, None, Some(&product.name))
                    .map_err(|e| ModelError::kernel(OP, e, &[]))?
                    .0
            }
        };
        let mut part = Part::from_part(part)?;
        if part.name() != Some(product.name.as_str()) {
            part.set_name(product.name.clone())?;
        }
        let index = self.model.parts.len();
        self.model.parts.push(Arc::new(part));
        Ok(Definition::Part(index))
    }

    fn leaf(&mut self, key: LeafKey) -> Result<PlacementRecord> {
        let leaf = self
            .source
            .placed_body(key)
            .map_err(|e| ModelError::invalid(OP, e.to_string()))?;
        let selection = (leaf.part, leaf.owner);
        let index = match self.selections.get(&selection) {
            Some(&index) => index,
            None => {
                let index = self.model.parts.len();
                let (part, _) = self
                    .part(leaf.part)?
                    .fork_owners(&[leaf.owner])
                    .map_err(|e| ModelError::kernel(OP, e.into(), &[]))?;
                self.model.parts.push(Arc::new(Part::from_part(part)?));
                self.selections.insert(selection, index);
                index
            }
        };
        Ok(PlacementRecord {
            target: Definition::Part(index),
            location: Transform::from_kernel(leaf.placement.rigid()),
            name: Some(leaf.name.clone()),
            colour: leaf.colour.map(Into::into),
            bodies: None,
        })
    }

    fn node(&mut self, key: NodeKey, depth: usize) -> Result<PlacementRecord> {
        if depth >= 256 {
            return Err(ModelError::invalid(OP, "assembly nesting limit exceeded"));
        }
        let node = self
            .source
            .assembly_node(key)
            .map_err(|e| ModelError::invalid(OP, e.to_string()))?;
        let product = self.products.get(&key);
        let target = if let Some(cached) = product.and_then(|p| self.definitions.get(&p.definition))
        {
            *cached
        } else {
            let own_items = product
                .filter(|p| !p.items.is_empty())
                .map(|p| self.item_part(p))
                .transpose()?;
            let has_nodes = node
                .children()
                .iter()
                .any(|child| matches!(child, Child::Node(_)));
            let target = match own_items {
                Some(part) if !has_nodes => part,
                _ => {
                    let mut children = Vec::new();
                    if let Some(part) = own_items {
                        children.push(PlacementRecord {
                            target: part,
                            location: Transform::default(),
                            name: None,
                            colour: None,
                            bodies: None,
                        });
                    }
                    for child in node.children() {
                        match *child {
                            Child::Leaf(id) if product.is_none() => children.push(self.leaf(id)?),
                            Child::Leaf(_) => (),
                            Child::Node(id) => children.push(self.node(id, depth + 1)?),
                        }
                    }
                    let index = self.model.layout.assemblies.len();
                    self.model.layout.assemblies.push(AssemblyDefinition {
                        name: product.map_or(&node.name, |p| &p.name).clone(),
                        children,
                    });
                    Definition::Assembly(index)
                }
            };
            if let Some(product) = product {
                self.definitions.insert(product.definition, target);
            }
            target
        };
        Ok(PlacementRecord {
            target,
            location: Transform::from_kernel(node.placement.rigid()),
            name: product.map_or_else(|| Some(node.name.clone()), |p| p.instance_name.clone()),
            colour: product.map_or(node.colour, |p| p.colour).map(Into::into),
            bodies: None,
        })
    }
}

/// An assembly read from a transfer file, each part definition read once.
///
/// Ids the file names refer to the faces, edges and vertices of a definition, not of a placed
/// instance.
pub struct AssemblyTransferImport {
    /// The part definitions and where the assembly places them.
    pub model: AssemblyModel,
    /// For each part of [`model`](Self::model), each id text the file names, such as `Face(3v1)`,
    /// with the entity it names in that part.
    pub ids: Vec<Vec<(String, crate::EntityId)>>,
    /// What the writer could not write, such as a face that did not mesh.
    pub warnings: Vec<String>,
    /// How the file says to show the model, where it says.
    pub display: Option<Box<crate::TransferDisplay>>,
}

fn entity_names(map: &golf_transfer::IdMap) -> Vec<(String, crate::EntityId)> {
    let mut names = Vec::new();
    for (id, keys) in &map.vertices {
        names.extend(keys.iter().map(|&key| (id.text("Vertex"), key.into())));
    }
    for (id, keys) in &map.edges {
        names.extend(keys.iter().map(|&key| (id.text("Edge"), key.into())));
    }
    for (id, keys) in &map.faces {
        names.extend(keys.iter().map(|&key| (id.text("Face"), key.into())));
    }
    names.sort_unstable();
    names
}

/// The Wasm group adapter already records where each whole part occurred, including empty parts.
/// Nodes in that tree are independent definitions. Only its part references encode sharing.
fn script_layout(file: &golf_transfer::Model) -> Result<(AssemblyLayout, UseOwners)> {
    use golf_transfer::Child;
    let op = "import_transfer";
    let invalid = || ModelError::invalid(op, "inconsistent script group members");
    let parts: HashMap<_, _> = file
        .parts
        .iter()
        .enumerate()
        .map(|(i, p)| (p.ownership.part, i))
        .collect();
    let nodes: HashMap<_, _> = file
        .assembly
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id, i))
        .collect();
    let mut members = HashMap::new();
    for use_ in file.script_uses.iter().flatten() {
        let part = *parts.get(&use_.part).ok_or_else(invalid)?;
        let placement = PlacementRecord {
            target: Definition::Part(part),
            name: use_.name.clone(),
            colour: use_.colour,
            location: use_.location.clone(),
            bodies: None,
        };
        let children = members.entry(use_.parent).or_insert_with(HashMap::new);
        if children
            .insert(use_.position as usize, (placement, use_.owners.clone()))
            .is_some()
        {
            return Err(invalid());
        }
    }
    let mut chosen = HashMap::new();
    let mut assemblies = Vec::new();
    for (at, node) in file.assembly.nodes.iter().enumerate() {
        let mut parts = members.remove(&node.id).unwrap_or_default();
        let mut nested = node.children.iter().filter_map(|child| match child {
            Child::Node(id) => Some(id),
            Child::Leaf(_) => None,
        });
        let count = parts.len() + nested.clone().count();
        let mut children = Vec::with_capacity(count);
        for i in 0..count {
            let placement = match parts.remove(&i) {
                Some((part, owners)) => {
                    if let Some(owners) = owners {
                        chosen.insert((Some(at), i), owners);
                    }
                    part
                }
                None => {
                    let id = nested.next().ok_or_else(invalid)?;
                    let index = *nodes.get(id).ok_or_else(invalid)?;
                    let child = &file.assembly.nodes[index];
                    PlacementRecord {
                        target: Definition::Assembly(index),
                        name: None,
                        location: child.placement.clone(),
                        colour: child.colour,
                        bodies: None,
                    }
                }
            };
            children.push(placement);
        }
        assemblies.push(AssemblyDefinition {
            name: node.name.clone(),
            children,
        });
    }
    if !members.is_empty() {
        return Err(invalid());
    }
    let index = *nodes.get(&file.assembly.root).ok_or_else(invalid)?;
    let root = &file.assembly.nodes[index];
    let layout = AssemblyLayout {
        assemblies,
        roots: vec![PlacementRecord {
            target: Definition::Assembly(index),
            name: None,
            colour: root.colour,
            location: root.placement.clone(),
            bodies: None,
        }],
    };
    Ok((layout, chosen))
}

/// The owners each placement of a part places where its use chose them, by the placement's
/// assembly definition (`None` for the roots) and position there.
type UseOwners = HashMap<(Option<usize>, usize), Vec<golf_transfer::OwnerId>>;

/// The owners each placement of `layout` places where its script use chose them. `layout` is the
/// file's own layout, whose roots are the root node's children.
fn layout_owners(file: &golf_transfer::Model, layout: &AssemblyLayout) -> Result<UseOwners> {
    let invalid = || ModelError::invalid("import_transfer", "inconsistent script group members");
    let uses: HashMap<_, _> = file
        .script_uses
        .iter()
        .flatten()
        .map(|u| ((u.parent, u.position as usize), u))
        .collect();
    let nodes: HashMap<_, _> = file.assembly.nodes.iter().map(|n| (n.id, n)).collect();
    let mut chosen = UseOwners::new();
    let mut stack = vec![(file.assembly.root, None, layout.roots.as_slice())];
    while let Some((id, definition, rows)) = stack.pop() {
        let node = nodes.get(&id).ok_or_else(invalid)?;
        let mut nested = node.children.iter().filter_map(|child| match child {
            golf_transfer::Child::Node(id) => Some(*id),
            golf_transfer::Child::Leaf(_) => None,
        });
        for (position, row) in rows.iter().enumerate() {
            match row.target {
                Definition::Assembly(index) => {
                    let child = nested.next().ok_or_else(invalid)?;
                    let children = &layout.assemblies[index].children;
                    stack.push((child, Some(index), children.as_slice()));
                }
                Definition::Part(_) => {
                    let use_ = uses.get(&(id, position)).ok_or_else(invalid)?;
                    if let Some(owners) = &use_.owners {
                        chosen
                            .entry((definition, position))
                            .or_insert(owners.clone());
                    }
                }
            }
        }
    }
    Ok(chosen)
}

/// `part` with the product `product` chose, by the ids of the file the part was read from.
pub(crate) fn with_product(
    mut part: golf_core::part::Part,
    product: Option<&[golf_transfer::OwnerId]>,
    map: &golf_transfer::IdMap,
) -> Result<golf_core::part::Part> {
    const OP: &str = "import_transfer";
    let Some(product) = product else {
        return Ok(part);
    };
    let members = product
        .iter()
        .map(|id| {
            let owner = *map
                .owners
                .get(id)
                .ok_or_else(|| ModelError::invalid(OP, "a product owner the part does not have"))?;
            part.product_member(owner)
                .map_err(|e| ModelError::invalid(OP, e.to_string()))
        })
        .collect::<Result<_>>()?;
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        batch.set_product(golf_core::part::Product::Explicit(members))?;
        batch.materialize()?;
        Ok::<_, golf_core::part::OperationError>(())
    })
    .map_err(|e| ModelError::kernel(OP, e.into(), &[]))?;
    Ok(part)
}

/// The bodies `owners` names, by the ids of the file `part` was read from, as choices saved with
/// a placement.
fn chosen_bodies(
    part: &golf_core::part::Part,
    owners: &[golf_transfer::OwnerId],
    map: &golf_transfer::IdMap,
) -> Result<Vec<golf_transfer::ChosenBody>> {
    const OP: &str = "import_transfer";
    owners
        .iter()
        .map(|id| {
            let Some(&Owner::Body(key)) = map.owners.get(id) else {
                return Err(ModelError::invalid(
                    OP,
                    "a use chooses an owner that is not a body",
                ));
            };
            Ok(crate::ModellingBody::new(part, key)?.chosen())
        })
        .collect()
}

impl AssemblyTransferImport {
    /// The assembly of a transfer file of a whole model.
    ///
    /// # Errors
    ///
    /// - [`Io`](ErrorKind::Io) where the bytes are not a transfer file that can be read.
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the file is a change, not a model,
    ///   or its layout cannot be read.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        const OP: &str = "import_transfer";
        let failed = |e: golf_transfer::Error| ModelError::new(ErrorKind::Io, OP, e.to_string());
        let golf_transfer::File::Model { model: mut file } =
            golf_transfer::File::from_bytes(bytes).map_err(failed)?
        else {
            return Err(ModelError::invalid(
                OP,
                "expected a complete model transfer",
            ));
        };
        let layout = match file.layout.take() {
            Some(layout) => {
                let chosen = layout_owners(&file, &layout)?;
                Some((layout, chosen))
            }
            None if file.script_uses.is_some() => Some(script_layout(&file)?),
            None => None,
        };
        let (model, ids) = if let Some((mut layout, chosen)) = layout {
            layout.validate(file.parts.len()).map_err(failed)?;
            let mut parts = Vec::new();
            let mut maps = Vec::new();
            for (i, row) in file.parts.iter().enumerate() {
                let (part, map) = match &file.script_slots {
                    Some(slots) => row.to_part_with_slots(&slots[i], &[]),
                    None => row.to_part(),
                }
                .map_err(failed)?;
                let part = with_product(part, row.ownership.product.as_deref(), &map)?;
                parts.push(Arc::new(Part::from_part(part)?));
                maps.push(map);
            }
            let rows = layout
                .assemblies
                .iter_mut()
                .enumerate()
                .flat_map(|(at, a)| {
                    a.children
                        .iter_mut()
                        .enumerate()
                        .map(move |(i, row)| ((Some(at), i), row))
                })
                .chain(
                    layout
                        .roots
                        .iter_mut()
                        .enumerate()
                        .map(|(i, row)| ((None, i), row)),
                );
            for (place, row) in rows {
                if let (Definition::Part(index), Some(owners)) = (row.target, chosen.get(&place)) {
                    row.bodies = Some(chosen_bodies(parts[index].part(), owners, &maps[index])?);
                }
            }
            let ids = maps.iter().map(entity_names).collect();
            (AssemblyModel { parts, layout }, ids)
        } else {
            let native = file.read_assembly().map_err(failed)?;
            let products = HashMap::new();
            let reader = Reader::read(&native.assembly, &products)?;
            let mut ids = vec![Vec::new(); reader.model.parts.len()];
            // fork_owners retains each selected entity's local topology key.
            for (leaf, map) in &native.maps {
                let leaf = native
                    .assembly
                    .placed_body(*leaf)
                    .map_err(|e| ModelError::invalid(OP, e.to_string()))?;
                let index = reader
                    .selections
                    .get(&(leaf.part, leaf.owner))
                    .ok_or_else(|| ModelError::invalid(OP, "missing imported body definition"))?;
                if ids[*index].is_empty() {
                    ids[*index] = entity_names(map);
                }
            }
            (reader.model, ids)
        };
        Ok(Self {
            model,
            ids,
            warnings: file.warnings,
            display: file.display,
        })
    }
}

#[cfg(test)]
mod tests {
    use golf_core::part::PlacedBody;

    use super::*;
    use crate::Location;

    #[test]
    fn a_source_product_and_partial_owner_uses_have_independent_geometry() -> Result<()> {
        let mut housing = Part::cuboid(2., 2., 2., None)?;
        let offset = Location::translation(10., 0., 0.)?;
        let rotor = Part::cuboid(1., 1., 1., Some(&offset))?;
        housing.fuse(&rotor)?;
        let mut native = Assembly::new();
        let key = native
            .store_part(housing.retained_part())
            .expect("store motor");
        let root = native.root_key();
        let full = native
            .add_node(root, "motor".into(), Placement::identity(), None)
            .expect("motor");
        let mut owners = housing.part().owners();
        let body = owners.next().expect("housing");
        let other = owners.next().expect("rotor");
        let add = |native: &mut Assembly, parent, owner, placement, name: &str| {
            native
                .place_body(
                    parent,
                    PlacedBody {
                        part: key,
                        owner,
                        placement,
                        name: name.into(),
                        colour: None,
                    },
                )
                .expect("use")
        };
        add(&mut native, full, body, Placement::identity(), "housing");
        add(&mut native, full, other, Placement::identity(), "rotor");
        for pose in [
            Placement::identity(),
            Placement::identity(),
            Placement::from_rigid(offset.pose()),
        ] {
            add(&mut native, root, body, pose, "housing");
        }
        let products = HashMap::from([(
            full,
            ProductOccurrence {
                definition: 1,
                name: "motor".into(),
                instance_name: None,
                colour: None,
                items: vec![(key, Placement::identity())],
            },
        )]);
        let restored = AssemblyModel::from_body_tree(&native, &products)?;
        assert_eq!(restored.parts.len(), 2);
        assert_eq!(restored.parts[0].num_solids(), 2);
        assert_eq!(restored.parts[1].num_solids(), 1);
        let children = &restored.layout.assemblies.last().expect("root").children;
        assert_eq!(children.len(), 4);
        assert!(
            children[1..]
                .iter()
                .all(|p| p.target == Definition::Part(1))
        );
        assert_eq!(children[1].location, children[2].location);
        assert_ne!(children[2].location, children[3].location);
        let bytes = restored.export_transfer(0.1, 15., true)?;
        let imported = AssemblyTransferImport::read(&bytes)?;
        assert_eq!(imported.model.layout, restored.layout);
        assert_eq!(imported.ids.len(), 2);
        assert!(
            imported.ids[1]
                .iter()
                .any(|(id, key)| id.starts_with("Face(")
                    && imported.model.parts[1].face(key).is_ok())
        );
        Ok(())
    }

    /// A part of a housing and a rotor, with the housing alone as its product, placed whole, as
    /// the rotor alone and as no bodies at all.
    fn motor_placements() -> Result<(AssemblyModel, crate::ModellingBody)> {
        let mut motor = Part::cuboid(2., 2., 2., None)?;
        let offset = Location::translation(10., 0., 0.)?;
        motor.fuse(&Part::cuboid(1., 1., 1., Some(&offset))?)?;
        let [housing, rotor] = motor.bodies()[..] else {
            panic!("the fused cuboids are apart, so they stay two bodies");
        };
        motor.set_product(&[housing], &[], &[])?;
        let place = |target, bodies| PlacementRecord {
            target,
            name: None,
            colour: None,
            location: golf_transfer::geometry::Transform::default(),
            bodies,
        };
        let children = vec![
            place(Definition::Part(0), None),
            place(Definition::Part(0), Some(vec![rotor.chosen()])),
            place(Definition::Part(0), Some(Vec::new())),
        ];
        let model = AssemblyModel {
            parts: vec![Arc::new(motor)],
            layout: AssemblyLayout {
                assemblies: vec![AssemblyDefinition {
                    name: "motor".into(),
                    children,
                }],
                roots: vec![place(Definition::Assembly(0), None)],
            },
        };
        Ok((model, rotor))
    }

    #[test]
    fn a_transfer_keeps_the_product_and_the_bodies_each_placement_chose() -> Result<()> {
        let (model, _) = motor_placements()?;
        let imported = AssemblyTransferImport::read(&model.export_transfer(0.1, 15., true)?)?;
        let motor = &imported.model.parts[0];
        assert!(!motor.product_is_automatic());
        let [housing] = motor.product_bodies()?[..] else {
            panic!("the product is the housing alone");
        };
        let [first, second] = motor.bodies()[..] else {
            panic!("the imported part keeps both bodies");
        };
        let rotor = if housing == first { second } else { first };
        assert_ne!(housing, rotor);
        let chosen: Vec<_> = imported.model.layout.assemblies[0]
            .children
            .iter()
            .map(|row| {
                row.bodies
                    .as_ref()
                    .map(|bodies| {
                        bodies
                            .iter()
                            .map(|&body| Ok(crate::ModellingBody::from_chosen(body)?.id()))
                            .collect::<Result<Vec<_>>>()
                    })
                    .transpose()
            })
            .collect::<Result<_>>()?;
        assert_eq!(chosen, [None, Some(vec![rotor.id()]), Some(Vec::new())]);
        assert_eq!(imported.model.export_step()?, model.export_step()?);
        Ok(())
    }

    #[test]
    fn a_step_export_writes_a_product_for_each_set_of_chosen_bodies() -> Result<()> {
        let (model, _) = motor_placements()?;
        let step = model.export_step()?;
        // The housing as the product and the rotor alone, each used once; the empty choice writes
        // nothing.
        assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 2);
        assert_eq!(step.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), 2);
        Ok(())
    }
}
