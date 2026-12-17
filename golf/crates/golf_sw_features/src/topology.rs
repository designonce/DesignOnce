/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! References from features to faces and edges, and the SolidWorks attributes
//! on the partition's faces and edges.

use golf_xt::NodeRef;
use golf_xt::Value;
use golf_xt::XtFile;

use crate::Issue;
use crate::archive::ClassTable;
use crate::archive::Scan;
use crate::archive::i32_at;
use crate::archive::u16_at;
use crate::archive::u32_at;

/// A face or edge named by the features and sketch entities that made it:
/// an `...IdRep_c` object and the `moFR_c` objects after it.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceRef {
    /// Offset of the `...IdRep_c` tag in the stream.
    pub offset: usize,
    /// Its class name, such as `moFromSktEntSurfIdRep_c` (a face swept from a
    /// sketch entity) or `moEndFaceSurfIdRep_c` (an end face).
    pub class: Option<String>,
    /// The `moFR_c` objects after it, in stream order.
    pub parts: Vec<FeatureEntity>,
}

/// One `moFR_c`: u16 (`0x010e` in every file seen), feature id, a time
/// stamp, an entity id.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureEntity {
    /// The id of the feature, as in [`Record::id`](crate::Record::id).
    pub feature_id: i32,
    /// The time stamp, as in [`FaceId::stamp`].
    pub stamp: u32,
    /// A sketch entity id of that feature's sketch for faces from sketch
    /// entities; 0 or a small number otherwise.
    pub entity: i32,
}

/// Groups the `moFR_c` objects of a scan under the `...IdRep_c` object
/// before them.
pub fn face_refs(data: &[u8], scan: &Scan, table: &ClassTable) -> Vec<FaceRef> {
    let mut out: Vec<FaceRef> = Vec::new();
    for object in &scan.objects {
        let name = table.class_name(object.class);
        match name {
            Some(n) if n.ends_with("IdRep_c") => out.push(FaceRef {
                offset: object.offset,
                class: Some(n.to_string()),
                parts: Vec::new(),
            }),
            Some("moFR_c") => {
                let part = (|| {
                    u16_at(data, object.data)?;
                    Some(FeatureEntity {
                        feature_id: i32_at(data, object.data + 2)?,
                        stamp: u32_at(data, object.data + 6)?,
                        entity: i32_at(data, object.data + 10)?,
                    })
                })();
                if let (Some(part), Some(last)) = (part, out.last_mut()) {
                    last.parts.push(part);
                }
            }
            _ => {}
        }
    }
    out
}

/// The SolidWorks attributes of the partition's faces and edges.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartitionTopology {
    /// The stream read, as [`golf_xt_extract`] names it.
    pub stream: String,
    /// The faces that have attributes, by increasing node index.
    pub faces: Vec<EntityAttributes>,
    /// The edges that have attributes, by increasing node index.
    pub edges: Vec<EntityAttributes>,
    /// Lengths of edges on straight lines, from their vertices, in metres.
    pub line_edge_lengths: Vec<f64>,
    /// Radii of the partition's circles, in metres.
    pub circle_radii: Vec<f64>,
    /// Whether every node up to the terminator was read.
    pub complete: bool,
}

/// The attributes of one face or edge node of an XT stream.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityAttributes {
    /// The node's index in the XT stream.
    pub node: u32,
    /// The node's `node_id` field; `None` when it is unset.
    pub node_id: Option<i64>,
    /// Its attributes, in stream order.
    pub attributes: Vec<XtAttribute>,
}

impl EntityAttributes {
    /// The first attribute whose definition is named `name`.
    pub fn attribute(&self, name: &str) -> Option<&XtAttribute> {
        self.attributes.iter().find(|a| a.name == name)
    }

    /// The face's name from `FACE_ID_2001`: its integers are a kind (40 and 74
    /// seen), the feature id, a time stamp, 0, and the entity, as in the
    /// `moFR_c` objects that name the same face.
    pub fn face_id(&self) -> Option<FaceId> {
        self.attribute("FACE_ID_2001")?.face_id()
    }
}

impl XtAttribute {
    pub(crate) fn face_id(&self) -> Option<FaceId> {
        let ints = self.ints();
        Some(FaceId {
            kind: *ints.first()?,
            feature_id: *ints.get(1)?,
            stamp: u32::from_le_bytes(ints.get(2)?.to_le_bytes()),
            entity: *ints.get(4)?,
        })
    }
}

/// The name SolidWorks gives a face in its `FACE_ID_2001` attribute, as
/// [`EntityAttributes::face_id`] reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceId {
    /// The identity kind. Examples include end planes (40) and swept walls (74).
    pub kind: i32,
    /// The id of the feature that made the face, as in [`Record::id`](crate::Record::id).
    pub feature_id: i32,
    /// A time stamp, the third integer read as unsigned.
    pub stamp: u32,
    /// The entity, as in [`FeatureEntity::entity`].
    pub entity: i32,
}

/// An XT attribute of a face or edge.
#[derive(Clone, Debug, PartialEq)]
pub struct XtAttribute {
    /// The identifier of the attribute's definition; `?` when it cannot be read.
    pub name: String,
    /// One value per field of the attribute, in order.
    pub values: Vec<AttributeValue>,
}

/// The value of one field of an [`XtAttribute`].
#[derive(Clone, Debug, PartialEq)]
pub enum AttributeValue {
    /// The field's node is missing or holds no value.
    Null,
    /// Integers.
    Ints(Vec<i32>),
    /// Real numbers.
    Reals(Vec<f64>),
    /// A string.
    Text(String),
    /// Another kind of value, named by the type of its node.
    Other(String),
}

impl XtAttribute {
    /// The integers of all integer fields, in order.
    pub fn ints(&self) -> Vec<i32> {
        self.values
            .iter()
            .filter_map(|v| match v {
                AttributeValue::Ints(i) => Some(i.as_slice()),
                _ => None,
            })
            .flatten()
            .copied()
            .collect()
    }
}

pub fn read_partition(
    name: &str,
    data: &[u8],
    issues: &mut Vec<Issue>,
) -> Option<PartitionTopology> {
    let file = match XtFile::parse_partial(data) {
        Ok(f) => f,
        Err(e) => {
            issues.push(Issue {
                section: Some(name.to_string()),
                message: format!("partition not read: {e}"),
            });
            return None;
        }
    };
    let (faces, edges) = attributes(&file);
    let line_edge_lengths = file
        .nodes_named("EDGE")
        .filter(|e| is_line(e.target("curve")))
        .filter_map(|e| {
            let fin = e.target("fin")?;
            let a = fin.target("vertex")?.target("point")?.vector("pvec")?;
            let b = fin
                .target("other")?
                .target("vertex")?
                .target("point")?
                .vector("pvec")?;
            Some(((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt())
        })
        .collect();
    let circle_radii = file
        .nodes_named("CIRCLE")
        .filter_map(|c| c.real("radius"))
        .collect();
    Some(PartitionTopology {
        stream: name.to_string(),
        circle_radii,
        faces,
        edges,
        line_edge_lengths,
        complete: file.stopped().is_none(),
    })
}

fn is_line(curve: Option<NodeRef<'_>>) -> bool {
    match curve {
        Some(c) if c.type_name() == "LINE" => true,
        Some(c) if c.type_name() == "TRIMMED_CURVE" => c
            .target("basis_curve")
            .is_some_and(|b| b.type_name() == "LINE"),
        _ => false,
    }
}

fn field_value(node: NodeRef<'_>) -> AttributeValue {
    let Some(value) = node.field_at(0) else {
        return AttributeValue::Null;
    };
    if let Some(ints) = value.as_ints() {
        return AttributeValue::Ints(ints.to_vec());
    }
    if let Some(reals) = value.as_reals() {
        return AttributeValue::Reals(reals.to_vec());
    }
    if let Some(text) = value.as_str() {
        return AttributeValue::Text(text.into_owned());
    }
    if let Some(text) = value.as_unicode_string() {
        return AttributeValue::Text(text);
    }
    AttributeValue::Other(node.type_name().to_string())
}

pub(crate) fn attributes(file: &XtFile) -> (Vec<EntityAttributes>, Vec<EntityAttributes>) {
    let mut faces = Vec::new();
    let mut edges = Vec::new();
    let mut by_owner: std::collections::BTreeMap<u32, Vec<XtAttribute>> = Default::default();
    for attribute in file.nodes_named("ATTRIBUTE") {
        let Some(owner) = attribute.pointer("owner").filter(|o| *o != 0) else {
            continue;
        };
        let name = attribute
            .target("definition")
            .and_then(|d| d.target("identifier"))
            .and_then(|i| {
                i.field("string")
                    .and_then(Value::as_str)
                    .map(|s| s.into_owned())
            })
            .unwrap_or_else(|| "?".to_string());
        let values = attribute
            .field("fields")
            .and_then(Value::as_pointers)
            .unwrap_or_default()
            .iter()
            .map(|&i| file.node(i).map_or(AttributeValue::Null, field_value))
            .collect();
        by_owner
            .entry(owner)
            .or_default()
            .push(XtAttribute { name, values });
    }
    for (owner, attributes) in by_owner {
        let Some(node) = file.node(owner) else {
            continue;
        };
        let entry = EntityAttributes {
            node: owner,
            node_id: node.int("node_id"),
            attributes,
        };
        match node.type_name() {
            "FACE" => faces.push(entry),
            "EDGE" => edges.push(entry),
            _ => {}
        }
    }
    (faces, edges)
}
