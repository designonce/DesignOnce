/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Attributes, attribute definitions and groups, read from the nodes on demand.

use std::collections::HashSet;

use crate::file::NodeRef;
use crate::model::Model;
use crate::model::build::int_array;
use crate::model::vec::Vec3;
use crate::value::NULL_INT;
use crate::value::Value;

/// The identifiers of Parasolid's system attribute definitions this model reads.
pub mod system {
    /// A name: characters or Unicode.
    pub const NAME: &str = "SDL/TYSA_NAME";
    /// A face's or edge's colour: red, green, blue from 0 to 1.
    pub const COLOUR: &str = "SDL/TYSA_COLOUR";
    /// A body's colour, as `COLOUR`.
    pub const COLOUR_2: &str = "SDL/TYSA_COLOUR_2";
    /// A face's transparency from 0 (opaque) to 1.
    pub const TRANSLUCENCY: &str = "SDL/TYSA_TRANSLUCENCY";
    /// A body's transparency, as `TRANSLUCENCY`.
    pub const TRANSLUCENCY_2: &str = "SDL/TYSA_TRANSLUCENCY_2";
    /// A body's density, then units.
    pub const DENSITY: &str = "SDL/TYSA_DENSITY";
    /// A region's density, as `DENSITY`.
    pub const REGION_DENSITY: &str = "SDL/TYSA_REGION_DENSITY";
    /// A face's density, as `DENSITY`.
    pub const FACE_DENSITY: &str = "SDL/TYSA_FACE_DENSITY";
    /// An edge's density, as `DENSITY`.
    pub const EDGE_DENSITY: &str = "SDL/TYSA_EDGE_DENSITY";
    /// A vertex's density, as `DENSITY`.
    pub const VERTEX_DENSITY: &str = "SDL/TYSA_VERTEX_DENSITY";
}

/// An ATTRIB_DEF: the identifier, field types and rules of one kind of attribute.
#[derive(Clone, Debug, PartialEq)]
pub struct AttributeDefinition {
    /// The ATTRIB_DEF node's index.
    pub index: u32,
    /// The identifier, such as `SDL/TYSA_COLOUR`; empty when the node has none.
    pub name: String,
    /// 8001 and up for system definitions, 9000 for those of applications.
    pub type_id: Option<i64>,
    /// Each field's type: 1 int, 2 real, 3 char, 4 point, 5 vector, 6 direction, 7 axis, 8
    /// tag, 9 pointer, 10 Unicode.
    pub field_types: Vec<i64>,
    /// Each field's name, from the `field_names` node; empty in schemas without it.
    pub field_names: Vec<String>,
    /// Which owner types may have the attribute, by the reference's owner order.
    pub legal_owners: Vec<bool>,
    /// `actions`, one integer each; empty when the node has none.
    pub actions: Vec<i64>,
}

/// One field of an attribute.
#[derive(Clone, Debug, PartialEq)]
pub enum AttributeValue {
    /// An INT_VALUES node's integers.
    Ints(Vec<i64>),
    /// A REAL_VALUES node's reals.
    Reals(Vec<f64>),
    /// A CHAR_VALUES node's text.
    Chars(String),
    /// A UNICODE_VALUES node's text.
    Unicode(String),
    /// A POINT_VALUES node's points, in metres.
    Points(Vec<Vec3>),
    /// A VECTOR_VALUES node's vectors.
    Vectors(Vec<Vec3>),
    /// A DIRECTION_VALUES node's directions.
    Directions(Vec<Vec3>),
    /// Two vectors per axis: a point and a direction.
    Axes(Vec<Vec3>),
    /// A TAG_VALUES node's integers.
    Tags(Vec<i64>),
    /// A null field, as pointer fields always are.
    Empty,
    /// A field node of a type the model does not read.
    Other {
        /// The field node's type code.
        type_code: u16,
    },
}

/// An ATTRIBUTE with its definition and field values.
#[derive(Clone, Debug, PartialEq)]
pub struct Attribute {
    /// The ATTRIBUTE node's index.
    pub index: u32,
    /// `node_id` as written; an unset one is [`NULL_INT`].
    pub node_id: Option<i64>,
    /// The index of the node the attribute is attached to.
    pub owner: Option<u32>,
    /// The definition the `definition` field names; `None` when it names no node.
    pub definition: Option<AttributeDefinition>,
    /// One value per entry of the node's `fields`, in order.
    pub fields: Vec<AttributeValue>,
}

impl Attribute {
    /// The definition's identifier.
    pub fn name(&self) -> Option<&str> {
        self.definition.as_ref().map(|d| d.name.as_str())
    }

    /// The reals of the first field holding reals.
    pub fn reals(&self) -> Option<&[f64]> {
        self.fields.iter().find_map(|f| match f {
            AttributeValue::Reals(r) => Some(r.as_slice()),
            _ => None,
        })
    }

    /// The integers of the first field holding integers.
    pub fn ints(&self) -> Option<&[i64]> {
        self.fields.iter().find_map(|f| match f {
            AttributeValue::Ints(i) => Some(i.as_slice()),
            _ => None,
        })
    }

    /// The text of the first character or Unicode field.
    pub fn text(&self) -> Option<&str> {
        self.fields.iter().find_map(|f| match f {
            AttributeValue::Chars(s) | AttributeValue::Unicode(s) => Some(s.as_str()),
            _ => None,
        })
    }
}

/// A GROUP and its members.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// The GROUP node's index.
    pub index: u32,
    /// `node_id` as written; an unset one is [`NULL_INT`].
    pub node_id: Option<i64>,
    /// The index of the node the group's `owner` field names.
    pub owner: Option<u32>,
    /// `type`: 1 instance, 2 face, 3 loop, 4 edge, 5 vertex, 6 surface, 7 curve, 8 point, 9
    /// mixed, 10 region.
    pub group_type: Option<i64>,
    /// The member nodes, in chain order.
    pub members: Vec<u32>,
}

impl Model<'_> {
    /// Every ATTRIB_DEF in the file.
    pub fn attribute_definitions(&self) -> Vec<AttributeDefinition> {
        self.file()
            .nodes_named("ATTRIB_DEF")
            .map(definition)
            .collect()
    }

    /// The attributes of an entity, in its attribute chain's order.
    pub fn attributes(&self, entity: impl Into<u32>) -> Vec<Attribute> {
        self.attribute_chain(entity.into())
            .into_iter()
            .filter(|n| n.type_name() == "ATTRIBUTE")
            .map(attribute)
            .collect()
    }

    /// The attributes of an entity whose definition has this identifier.
    pub fn attributes_named(&self, entity: impl Into<u32>, name: &str) -> Vec<Attribute> {
        self.attributes(entity)
            .into_iter()
            .filter(|a| a.name() == Some(name))
            .collect()
    }

    /// The groups an entity is a member of.
    pub fn groups_of(&self, entity: impl Into<u32>) -> Vec<Group> {
        self.attribute_chain(entity.into())
            .into_iter()
            .filter(|n| n.type_name() == "MEMBER_OF_GROUP")
            .filter_map(|m| m.target("owning_group"))
            .map(|g| self.group(g))
            .collect()
    }

    /// Every GROUP in the file.
    pub fn groups(&self) -> Vec<Group> {
        self.file()
            .nodes_named("GROUP")
            .map(|g| self.group(g))
            .collect()
    }

    /// The entity's `SDL/TYSA_NAME`.
    pub fn name(&self, entity: impl Into<u32>) -> Option<String> {
        self.attributes_named(entity, system::NAME)
            .iter()
            .find_map(|a| a.text().map(str::to_owned))
    }

    /// The entity's colour: `SDL/TYSA_COLOUR`, else `SDL/TYSA_COLOUR_2`.
    pub fn colour(&self, entity: impl Into<u32>) -> Option<[f64; 3]> {
        let attributes = self.attributes(entity);
        [system::COLOUR, system::COLOUR_2].iter().find_map(|&name| {
            attributes
                .iter()
                .filter(|a| a.name() == Some(name))
                .find_map(|a| match a.reals()? {
                    &[r, g, b, ..] => Some([r, g, b]),
                    _ => None,
                })
        })
    }

    /// The entity's transparency: `SDL/TYSA_TRANSLUCENCY`, else `SDL/TYSA_TRANSLUCENCY_2`.
    pub fn translucency(&self, entity: impl Into<u32>) -> Option<f64> {
        let attributes = self.attributes(entity);
        [system::TRANSLUCENCY, system::TRANSLUCENCY_2]
            .iter()
            .find_map(|&name| {
                attributes
                    .iter()
                    .filter(|a| a.name() == Some(name))
                    .find_map(|a| a.reals()?.first().copied())
            })
    }

    /// The entity's density from whichever system density attribute it has.
    pub fn density(&self, entity: impl Into<u32>) -> Option<f64> {
        const NAMES: [&str; 5] = [
            system::DENSITY,
            system::REGION_DENSITY,
            system::FACE_DENSITY,
            system::EDGE_DENSITY,
            system::VERTEX_DENSITY,
        ];
        self.attributes(entity)
            .iter()
            .filter(|a| a.name().is_some_and(|n| NAMES.contains(&n)))
            .find_map(|a| a.reals()?.first().copied())
    }

    /// The entity's `node_id`; `None` for nodes without one, such as fins and bodies.
    pub fn node_id(&self, entity: impl Into<u32>) -> Option<i64> {
        self.node(entity)?
            .int("node_id")
            .filter(|&v| v != i64::from(NULL_INT))
    }

    /// The nodes of an entity's `attributes_groups` chain.
    fn attribute_chain(&self, entity: u32) -> Vec<NodeRef<'_>> {
        let mut out = Vec::new();
        let Some(node) = self.node(entity) else {
            return out;
        };
        let mut seen = HashSet::new();
        let mut at = node.target("attributes_groups");
        while let Some(n) = at {
            if !seen.insert(n.index()) {
                break;
            }
            out.push(n);
            at = n.target("next");
        }
        out
    }

    fn group(&self, node: NodeRef<'_>) -> Group {
        let mut members = Vec::new();
        let mut seen = HashSet::new();
        let mut at = node.target("first_member");
        while let Some(m) = at {
            if !seen.insert(m.index()) {
                break;
            }
            if let Some(owner) = m.pointer("owner") {
                members.push(owner);
            }
            at = m.target("next_member");
        }
        Group {
            index: node.index(),
            node_id: node.int("node_id"),
            owner: node.pointer("owner"),
            group_type: node.int("type"),
            members,
        }
    }
}

fn text(node: NodeRef<'_>, field: &str) -> Option<String> {
    let value = node.field(field)?;
    value
        .as_str()
        .map(|s| s.into_owned())
        .or_else(|| value.as_unicode_string())
}

fn definition(node: NodeRef<'_>) -> AttributeDefinition {
    let names = node
        .target("field_names")
        .and_then(|f| f.field("names")?.as_pointers().map(<[_]>::to_vec))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| node.file.node(i))
        .filter_map(|n| text(n, "values"))
        .collect();
    AttributeDefinition {
        index: node.index(),
        name: node
            .target("identifier")
            .and_then(|i| text(i, "string"))
            .unwrap_or_default(),
        type_id: node.int("type_id"),
        field_types: node.field("fields").and_then(int_array).unwrap_or_default(),
        field_names: names,
        legal_owners: node
            .field("legal_owners")
            .and_then(Value::as_logicals)
            .map(<[_]>::to_vec)
            .unwrap_or_default(),
        actions: node
            .field("actions")
            .and_then(int_array)
            .unwrap_or_default(),
    }
}

fn attribute(node: NodeRef<'_>) -> Attribute {
    let fields = node
        .field("fields")
        .and_then(Value::as_pointers)
        .unwrap_or_default()
        .iter()
        .map(|&i| match node.file.node(i) {
            None => AttributeValue::Empty,
            Some(v) => field_value(v),
        })
        .collect();
    Attribute {
        index: node.index(),
        node_id: node.int("node_id"),
        owner: node.pointer("owner"),
        definition: node.target("definition").map(definition),
        fields,
    }
}

fn field_value(node: NodeRef<'_>) -> AttributeValue {
    let values = node.field("values");
    let vectors = || {
        values
            .and_then(Value::as_vectors)
            .map(<[_]>::to_vec)
            .unwrap_or_default()
    };
    match node.type_name() {
        "INT_VALUES" => AttributeValue::Ints(values.and_then(int_array).unwrap_or_default()),
        "TAG_VALUES" => AttributeValue::Tags(values.and_then(int_array).unwrap_or_default()),
        "REAL_VALUES" => AttributeValue::Reals(
            values
                .and_then(Value::as_reals)
                .map(<[_]>::to_vec)
                .unwrap_or_default(),
        ),
        "CHAR_VALUES" => AttributeValue::Chars(text(node, "values").unwrap_or_default()),
        "UNICODE_VALUES" => AttributeValue::Unicode(text(node, "values").unwrap_or_default()),
        "POINT_VALUES" => AttributeValue::Points(vectors()),
        "VECTOR_VALUES" => AttributeValue::Vectors(vectors()),
        "DIRECTION_VALUES" => AttributeValue::Directions(vectors()),
        "AXIS_VALUES" => AttributeValue::Axes(vectors()),
        _ => AttributeValue::Other {
            type_code: node.type_code(),
        },
    }
}
