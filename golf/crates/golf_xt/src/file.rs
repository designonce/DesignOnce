/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

use crate::deltas::Delta;
use crate::error::Issue;
use crate::error::ParseError;
use crate::error::StreamBreak;
use crate::header::Header;
use crate::schema::FieldDef;
use crate::schema::NodeDef;
use crate::value::Value;

/// A parsed XT file: its header, the definition of each node type it uses, and its nodes.
#[derive(Clone, Debug, PartialEq)]
pub struct XtFile {
    /// The text keyword header and the strings that start the node data.
    pub header: Header,
    /// What was read but not kept as written; see [`IssueKind`](crate::IssueKind).
    pub issues: Vec<Issue>,
    pub(crate) defs: Vec<Arc<NodeDef>>,
    pub(crate) def_by_code: HashMap<u16, usize>,
    pub(crate) nodes: Vec<Node>,
    pub(crate) by_index: HashMap<u32, usize>,
    pub(crate) by_type: BTreeMap<u16, Vec<usize>>,
    pub(crate) stopped: Option<StreamBreak>,
    pub(crate) deltas: Vec<Delta>,
}

/// One node: its index, its type, and a value for each transmitted field of its type.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// The index pointers use to reach this node; never 0 in an [`XtFile`].
    pub index: u32,
    /// The node type's code, as in [`NodeDef::code`].
    pub type_code: u16,
    /// The definition the file uses for this node type.
    pub definition: Arc<NodeDef>,
    /// One value for each of the definition's [`transmitted`](NodeDef::transmitted) fields, in
    /// order.
    pub values: Vec<Value>,
    /// The user field, empty unless the file has one.
    pub user_field: Vec<i32>,
    /// In a deltas file, the byte after each pointer of a node type the reference documents, in
    /// field order; empty otherwise.
    pub pointer_flags: Vec<u8>,
    /// In a deltas file, the eight numbers written after each hvec's position (two pairs of
    /// surface parameters, the tangent and the curve parameter), in field order; empty otherwise.
    pub hvec_rest: Vec<[f64; 8]>,
}

impl XtFile {
    /// Reads a text or binary transmit file, detected from its content. Fails when the data is
    /// not XT, its header cannot be read, or its nodes cannot be followed to the terminator.
    pub fn parse(bytes: &[u8]) -> Result<Self, ParseError> {
        let file = crate::read::read(bytes)?;
        match &file.stopped {
            Some(stopped) => Err(ParseError::Stream(stopped.clone())),
            None => Ok(file),
        }
    }

    /// Reads as [`XtFile::parse`] does, but keeps the nodes read before a break in the node
    /// sequence, with the break in [`XtFile::stopped`].
    pub fn parse_partial(bytes: &[u8]) -> Result<Self, ParseError> {
        crate::read::read(bytes)
    }

    /// The sections of a deltas file; empty for other files. The first section's
    /// [`added`](Delta::added) nodes are also the file's nodes.
    pub fn deltas(&self) -> &[Delta] {
        &self.deltas
    }

    /// Where reading stopped short of the terminator; `None` when every node was read.
    pub fn stopped(&self) -> Option<&StreamBreak> {
        self.stopped.as_ref()
    }

    /// The number of nodes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the file has no nodes.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Every node in file order.
    pub fn nodes(&self) -> impl Iterator<Item = NodeRef<'_>> {
        self.nodes.iter().map(|node| self.node_ref(node))
    }

    /// The node with this index, or `None` for 0 and for an index no node has, which the format
    /// reads as a null pointer.
    pub fn node(&self, index: u32) -> Option<NodeRef<'_>> {
        let at = *self.by_index.get(&index)?;
        self.nodes.get(at).map(|node| self.node_ref(node))
    }

    /// The node at index 1: a BODY, ASSEMBLY, POINTER_LIS_BLOCK of parts, or WORLD.
    pub fn root(&self) -> Option<NodeRef<'_>> {
        self.node(1)
    }

    /// The nodes of one type, in file order.
    pub fn nodes_of_type(&self, code: u16) -> impl Iterator<Item = NodeRef<'_>> {
        self.by_type
            .get(&code)
            .into_iter()
            .flatten()
            .filter_map(|&at| self.nodes.get(at))
            .map(|node| self.node_ref(node))
    }

    /// The nodes of the type with this name, such as `"FACE"`, in file order.
    pub fn nodes_named<'a>(&'a self, name: &str) -> impl Iterator<Item = NodeRef<'a>> {
        let code = self
            .defs
            .iter()
            .find(|def| def.name == name)
            .map(|def| def.code);
        code.into_iter().flat_map(|code| self.nodes_of_type(code))
    }

    /// The definition this file uses for a node type: the base schema's, or the embedded or known
    /// schema's when the file's schema differs.
    pub fn definition(&self, code: u16) -> Option<&NodeDef> {
        self.defs
            .get(*self.def_by_code.get(&code)?)
            .map(|def| &**def)
    }

    /// The definitions of the node types the file uses, in the order first met.
    pub fn definitions(&self) -> impl Iterator<Item = &NodeDef> {
        self.defs.iter().map(|def| &**def)
    }

    /// The number of nodes of each type, by increasing type code.
    pub fn type_counts(&self) -> impl Iterator<Item = (u16, usize)> + '_ {
        self.by_type
            .iter()
            .map(|(&code, positions)| (code, positions.len()))
    }

    fn node_ref<'a>(&'a self, node: &'a Node) -> NodeRef<'a> {
        NodeRef { file: self, node }
    }
}

/// A node with the file it belongs to, for reading fields by name and following pointers.
#[derive(Clone, Copy, Debug)]
pub struct NodeRef<'a> {
    /// The file the node is in.
    pub file: &'a XtFile,
    /// The node.
    pub node: &'a Node,
}

impl<'a> NodeRef<'a> {
    /// The node's index.
    pub fn index(&self) -> u32 {
        self.node.index
    }

    /// The node type's code.
    pub fn type_code(&self) -> u16 {
        self.node.type_code
    }

    /// The definition the file uses for the node's type.
    pub fn definition(&self) -> &'a NodeDef {
        &self.node.definition
    }

    /// The node type's name, such as `"FACE"`.
    pub fn type_name(&self) -> &'a str {
        &self.definition().name
    }

    /// The transmitted fields with their values, in file order.
    pub fn fields(&self) -> impl Iterator<Item = (&'a FieldDef, &'a Value)> {
        self.definition().transmitted().zip(&self.node.values)
    }

    /// The values of the transmitted fields, in file order.
    pub fn values(&self) -> &'a [Value] {
        &self.node.values
    }

    /// The value of the transmitted field with this name; `None` when the type has no such field
    /// or does not transmit it.
    pub fn field(&self, name: &str) -> Option<&'a Value> {
        let at = self.definition().position(name)?;
        self.node.values.get(at)
    }

    /// A field by position among the transmitted fields.
    pub fn field_at(&self, position: usize) -> Option<&'a Value> {
        self.node.values.get(position)
    }

    /// The node's user field; empty unless the header gives a user field size.
    pub fn user_field(&self) -> &'a [i32] {
        &self.node.user_field
    }

    /// The index a pointer field holds; `None` when the field is null, missing or not a pointer.
    pub fn pointer(&self, name: &str) -> Option<u32> {
        self.field(name)?.as_pointer()
    }

    /// The node a pointer field points to; `None` when it is null or points to no node.
    pub fn target(&self, name: &str) -> Option<NodeRef<'a>> {
        self.file.node(self.pointer(name)?)
    }

    /// A byte, short, Unicode or integer field as an `i64`, as [`Value::as_int`] gives it: an
    /// unset integer is [`NULL_INT`](crate::NULL_INT), not `None`.
    pub fn int(&self, name: &str) -> Option<i64> {
        self.field(name)?.as_int()
    }

    /// A real field; `None` when it is unset, missing or not a real.
    pub fn real(&self, name: &str) -> Option<f64> {
        self.field(name)?.as_real()
    }

    /// A vector or hvec field's position; `None` when it is unset, missing or not a vector.
    pub fn vector(&self, name: &str) -> Option<[f64; 3]> {
        self.field(name)?.as_vector()
    }

    /// A single-character field as its byte; `None` when it is missing or not a character.
    pub fn char(&self, name: &str) -> Option<u8> {
        self.field(name)?.as_char()
    }

    /// A logical field; `None` when it is missing or not a logical.
    pub fn logical(&self, name: &str) -> Option<bool> {
        self.field(name)?.as_logical()
    }
}
