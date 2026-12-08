/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The node sequence: flag sequence, embedded schemas, nodes and terminator.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

use crate::deltas::Delta;
use crate::deltas::NodeName;
use crate::error::Issue;
use crate::error::IssueKind;
use crate::error::ParseError;
use crate::error::StreamBreak;
use crate::file::Node;
use crate::file::XtFile;
use crate::header::Encoding;
use crate::header::Guise;
use crate::header::Header;
use crate::header::Keywords;
use crate::header::SchemaName;
use crate::input::Binary;
use crate::input::Fail;
use crate::input::Input;
use crate::input::Read;
use crate::input::Text;
use crate::known;
use crate::sch_13006::base_def;
use crate::schema::Count;
use crate::schema::FieldDef;
use crate::schema::FieldType;
use crate::schema::NodeDef;
use crate::value::Array;
use crate::value::Value;
use crate::value::latin1_fallback;

/// The most user field integers a node may have; the reference allows 0 to 16.
const MAX_USER_FIELD: u32 = 1024;
/// The first Parasolid version, 12.1, whose text files escape `\`, CR, LF and NUL.
const FIRST_ESCAPING_VERSION: u64 = 1_201_000;

pub(crate) fn read(bytes: &[u8]) -> Result<XtFile, ParseError> {
    let mut issues = Vec::new();
    let (keywords, data_start) = split_header(bytes, &mut issues)?;
    let data = bytes.get(data_start..).unwrap_or_default();
    if data.first() == Some(&b'T') {
        let mut text = Text::new(data.get(1..).unwrap_or_default());
        read_nodes(&mut text, Encoding::Text, keywords, issues)
    } else if data.starts_with(b"PS\0\0") {
        let mut binary = Binary::neutral(bytes, data_start + 4);
        read_nodes(&mut binary, Encoding::NeutralBinary, keywords, issues)
    } else if data.starts_with(b"PS") {
        Err(ParseError::Unsupported(
            "binary whose flag sequence is PS but not PS\\0\\0",
        ))
    } else if data.first() == Some(&b'B') {
        let mut binary = Binary::bare(bytes, data_start + 1);
        read_nodes(&mut binary, Encoding::BareBinary, keywords, issues)
    } else {
        Err(ParseError::NotXt(
            "the node data starts with neither T nor PS".to_string(),
        ))
    }
}

/// Reads the text header, when there is one, and finds where the node data starts.
fn split_header(
    bytes: &[u8],
    issues: &mut Vec<Issue>,
) -> Result<(Option<Keywords>, usize), ParseError> {
    let start = bytes.strip_prefix(b"\xEF\xBB\xBF").map_or(0, |_| 3);
    let skip_space = |from: usize| {
        bytes
            .get(from..)
            .unwrap_or_default()
            .iter()
            .position(|byte| !byte.is_ascii_whitespace())
            .map_or(bytes.len(), |offset| from + offset)
    };
    let start = skip_space(start);
    if !bytes.get(start..).unwrap_or_default().starts_with(b"**") {
        return Ok((None, start));
    }
    const MARKER: &[u8] = b"**END_OF_HEADER";
    let block = bytes.get(start..).unwrap_or_default();
    let Some(marker) = block
        .windows(MARKER.len())
        .position(|window| window == MARKER)
    else {
        return Err(ParseError::NotXt(
            "the text header has no **END_OF_HEADER".to_string(),
        ));
    };
    let keywords = crate::header::keywords(block.get(..marker).unwrap_or_default(), issues);
    let after_marker = start + marker;
    let line_end = bytes
        .get(after_marker..)
        .unwrap_or_default()
        .iter()
        .position(|&byte| byte == b'\n')
        .map_or(bytes.len(), |offset| after_marker + offset + 1);
    Ok((Some(keywords), skip_space(line_end)))
}

/// How node types are defined: by descriptions in the file, or by a schema known in advance.
enum Schema {
    Embedded,
    Fixed(Option<&'static [NodeDef]>),
}

fn read_nodes<I: Input>(
    input: &mut I,
    encoding: Encoding,
    keywords: Option<Keywords>,
    mut issues: Vec<Issue>,
) -> Result<XtFile, ParseError> {
    let header = read_flag_sequence(input, encoding, keywords)?;
    input.set_escapes(
        header
            .modeller_version
            .is_some_and(|version| version >= FIRST_ESCAPING_VERSION),
    );
    let schema = match header.schema_name {
        Some(SchemaName { base: Some(_), .. }) => Schema::Embedded,
        Some(SchemaName { schema: 13006, .. }) => Schema::Fixed(None),
        Some(SchemaName { schema, .. }) => {
            let known = known::schema(schema);
            if known.is_none() {
                issues.push(Issue {
                    kind: IssueKind::UnknownSchema,
                    index: None,
                    message: format!(
                        "schema {schema} is not known and not embedded; read with SCH_13006"
                    ),
                });
            }
            Schema::Fixed(known)
        }
        None => {
            issues.push(Issue {
                kind: IssueKind::UnknownSchema,
                index: None,
                message: format!(
                    "schema name {:?} is not SCH_<modeller>_<schema>; read with SCH_13006",
                    header.schema
                ),
            });
            Schema::Fixed(None)
        }
    };
    let layout = Layout {
        schema: &schema,
        user_field_size: header.user_field_size,
        deltas: header.guise == Guise::Deltas,
    };
    let mut nodes = Nodes::default();
    let mut deltas = Vec::new();
    let stopped = nodes.read_all(input, &layout, &mut issues).err();
    let mut trailing = input.remaining() > 0;
    if layout.deltas && stopped.is_none() {
        let start = input.offset();
        if let Err(stop) = read_deltas(input, &layout, &mut nodes, &mut deltas, &mut issues) {
            issues.push(Issue {
                kind: IssueKind::DeltasBreak,
                index: stop.index,
                message: format!(
                    "the deltas records from byte {start} stop at byte {} in record {}: {}",
                    stop.offset,
                    deltas.len(),
                    stop.message,
                ),
            });
        }
        trailing = false;
    }
    let unknown_escapes = input.take_unknown_escapes();
    if let Some(first) = unknown_escapes.first() {
        issues.push(Issue {
            kind: IssueKind::UnknownEscape,
            index: None,
            message: format!(
                "{} backslashes not followed by an escape character, the first at byte {first}",
                unknown_escapes.len()
            ),
        });
    }
    if stopped.is_none() && trailing {
        issues.push(Issue {
            kind: IssueKind::TrailingData,
            index: None,
            message: format!("{} bytes after the terminator", input.remaining()),
        });
    }
    issues.append(&mut nodes.issues);
    let by_type = nodes.nodes.iter().enumerate().fold(
        BTreeMap::<u16, Vec<usize>>::new(),
        |mut map, (at, node)| {
            map.entry(node.type_code).or_default().push(at);
            map
        },
    );
    Ok(XtFile {
        header,
        issues,
        defs: nodes.defs,
        def_by_code: nodes.def_by_code,
        nodes: nodes.nodes,
        by_index: nodes.by_index,
        by_type,
        stopped,
        deltas,
    })
}

/// Reads the sections of a deltas file after the first one's nodes, which are the file's nodes.
/// The sections read before a break are kept in `deltas`.
fn read_deltas<I: Input>(
    input: &mut I,
    layout: &Layout<'_>,
    nodes: &mut Nodes,
    deltas: &mut Vec<Delta>,
    issues: &mut Vec<Issue>,
) -> Result<(), StreamBreak> {
    let mut section = Delta {
        added: nodes.nodes.clone(),
        removed: Vec::new(),
        changed_count: None,
        changed: Vec::new(),
    };
    loop {
        let read =
            match input.remaining() {
                0 => Ok(None),
                _ => read_changes(input, layout, nodes, &mut section, issues).and_then(|()| {
                    match input.remaining() {
                        0 => Ok(None),
                        _ => nodes.read_section(input, layout, issues).map(Some),
                    }
                }),
            };
        let next = |added| Delta {
            added,
            removed: Vec::new(),
            changed_count: None,
            changed: Vec::new(),
        };
        match read {
            Ok(Some(added)) => deltas.push(std::mem::replace(&mut section, next(added))),
            Ok(None) => {
                deltas.push(section);
                return Ok(());
            }
            Err(stop) => {
                deltas.push(section);
                return Err(stop);
            }
        }
    }
}

/// A section's removed list, its changed count, and its changed nodes up to a terminator.
fn read_changes<I: Input>(
    input: &mut I,
    layout: &Layout<'_>,
    nodes: &mut Nodes,
    section: &mut Delta,
    issues: &mut Vec<Issue>,
) -> Result<(), StreamBreak> {
    let fail = |nodes: &Nodes, fail: Fail| nodes.stream_break(fail, Place::default());
    loop {
        let index = input.pointer().map_err(|f| fail(nodes, f))?;
        if index == 0 {
            break;
        }
        let offset = input.offset();
        let code = input.short().map_err(|f| fail(nodes, f))?;
        let type_code = u16::try_from(code).map_err(|_| {
            let message = format!("removed node {index} has type {code}");
            fail(nodes, Fail { offset, message })
        })?;
        section.removed.push(NodeName { index, type_code });
    }
    section.changed_count = Some(input.int().map_err(|f| fail(nodes, f))?);
    section.changed = nodes.read_section(input, layout, issues)?;
    Ok(())
}

fn read_flag_sequence<I: Input>(
    input: &mut I,
    encoding: Encoding,
    keywords: Option<Keywords>,
) -> Result<Header, ParseError> {
    let header_error = |fail: Fail| ParseError::Header {
        offset: fail.offset,
        message: fail.message,
    };
    let string = |input: &mut I, length: usize| -> Read<String> {
        if length > input.remaining() {
            return Err(Fail {
                offset: input.offset(),
                message: format!("a string of {length} characters runs past the end"),
            });
        }
        Ok(latin1_fallback(&input.chars(length)?).into_owned())
    };
    let version_length = input.version_length().map_err(header_error)?;
    let version_line = string(input, version_length).map_err(header_error)?;
    let schema_length = input.schema_length().map_err(header_error)?;
    let schema = string(input, schema_length).map_err(header_error)?;
    let schema_name = SchemaName::parse(&schema);
    let node_type_count = match schema_name {
        Some(SchemaName { base: Some(_), .. }) => {
            Some(input.node_type_count().map_err(header_error)?)
        }
        _ => None,
    };
    let offset = input.offset();
    let user_field_size = input.user_field_size().map_err(header_error)?;
    if user_field_size > MAX_USER_FIELD {
        return Err(ParseError::Header {
            offset,
            message: format!("user field size {user_field_size} is more than {MAX_USER_FIELD}"),
        });
    }
    let (guise, modeller_version, minimum_version) = crate::header::version_line(&version_line);
    Ok(Header {
        keywords,
        encoding,
        version_line,
        guise,
        modeller_version,
        minimum_version,
        schema,
        schema_name,
        node_type_count,
        user_field_size,
    })
}

#[derive(Default)]
struct Nodes {
    defs: Vec<Arc<NodeDef>>,
    def_by_code: HashMap<u16, usize>,
    nodes: Vec<Node>,
    by_index: HashMap<u32, usize>,
    issues: Vec<Issue>,
}

/// The node being read, for a [`StreamBreak`].
#[derive(Default)]
struct Place {
    node_type: Option<u16>,
    index: Option<u32>,
}

/// What reading a node needs besides the input.
struct Layout<'a> {
    schema: &'a Schema,
    user_field_size: u32,
    deltas: bool,
}

impl Nodes {
    /// Reads nodes up to and including the terminator, keeping each in the node list.
    fn read_all<I: Input>(
        &mut self,
        input: &mut I,
        layout: &Layout<'_>,
        issues: &mut Vec<Issue>,
    ) -> Result<(), StreamBreak> {
        while let Some(node) = self.read_or_break(input, layout, issues)? {
            self.keep(node);
        }
        Ok(())
    }

    /// Reads nodes up to and including the terminator, returning them without keeping them.
    fn read_section<I: Input>(
        &mut self,
        input: &mut I,
        layout: &Layout<'_>,
        issues: &mut Vec<Issue>,
    ) -> Result<Vec<Node>, StreamBreak> {
        let mut section = Vec::new();
        while let Some(node) = self.read_or_break(input, layout, issues)? {
            section.push(node);
        }
        Ok(section)
    }

    fn read_or_break<I: Input>(
        &mut self,
        input: &mut I,
        layout: &Layout<'_>,
        issues: &mut Vec<Issue>,
    ) -> Result<Option<Node>, StreamBreak> {
        let mut place = Place::default();
        self.read_node(input, layout, issues, &mut place)
            .map_err(|fail| self.stream_break(fail, place))
    }

    fn stream_break(&self, fail: Fail, place: Place) -> StreamBreak {
        StreamBreak {
            offset: fail.offset,
            nodes_read: self.nodes.len(),
            index: place.index,
            node_type: place.node_type,
            message: fail.message,
        }
    }

    fn keep(&mut self, node: Node) {
        if node.index == 0 {
            self.issues.push(Issue {
                kind: IssueKind::ZeroIndex,
                index: Some(0),
                message: format!("a {} node has index 0", node.definition.name),
            });
        }
        if self.by_index.contains_key(&node.index) {
            self.issues.push(Issue {
                kind: IssueKind::DuplicateIndex,
                index: Some(node.index),
                message: format!("a second node with index {} is left out", node.index),
            });
            return;
        }
        self.by_index.insert(node.index, self.nodes.len());
        self.nodes.push(node);
    }

    /// Reads one node, or the terminator, for which it returns `None`.
    fn read_node<I: Input>(
        &mut self,
        input: &mut I,
        layout: &Layout<'_>,
        issues: &mut Vec<Issue>,
        place: &mut Place,
    ) -> Read<Option<Node>> {
        let code = input.node_type()?;
        place.node_type = Some(code);
        if code == 1 {
            let offset = input.offset();
            let index = input.pointer()?;
            return match index {
                0 => Ok(None),
                _ => Err(Fail {
                    offset,
                    message: format!("terminator has index {index}, not 0"),
                }),
            };
        }
        let definition = match self
            .def_by_code
            .get(&code)
            .and_then(|&at| self.defs.get(at))
        {
            Some(definition) => definition.clone(),
            None => {
                let definition = Arc::new(match layout.schema {
                    Schema::Embedded => describe(input, code, issues)?,
                    Schema::Fixed(known) => fixed_def(*known, code).ok_or_else(|| Fail {
                        offset: input.offset(),
                        message: format!("node type {code} is not in the file's schema"),
                    })?,
                });
                self.def_by_code.insert(code, self.defs.len());
                self.defs.push(definition.clone());
                definition
            }
        };
        let length = match definition.is_variable() {
            true => input.var_length()?,
            false => 0,
        };
        let index = input.pointer()?;
        place.index = Some(index);
        // In deltas, each pointer of a node type the reference documents has a byte after it,
        // and each hvec is written in full.
        let mut extra = Extra {
            pointer_flags: (layout.deltas && base_def(code).is_some()).then(Vec::new),
            hvec_rest: layout.deltas.then(Vec::new),
        };
        let values = definition
            .transmitted()
            .map(|field| value(input, field, length, &mut extra))
            .collect::<Read<Vec<_>>>()?;
        let user_field = match layout.user_field_size > 0 {
            true => (0..layout.user_field_size)
                .map(|_| input.int())
                .collect::<Read<Vec<_>>>()?,
            false => Vec::new(),
        };
        Ok(Some(Node {
            index,
            type_code: code,
            definition,
            values,
            user_field,
            pointer_flags: extra.pointer_flags.unwrap_or_default(),
            hvec_rest: extra.hvec_rest.unwrap_or_default(),
        }))
    }
}

/// A node type's definition in a schema that is not embedded: the known schema's, else the base
/// schema's, documented or not.
fn fixed_def(known: Option<&'static [NodeDef]>, code: u16) -> Option<NodeDef> {
    known
        .into_iter()
        .flatten()
        .find(|def| def.code == code)
        .or_else(|| base_def(code))
        .or_else(|| known::undocumented_base(code))
        .or_else(|| known::documented(code))
        .cloned()
}

/// Reads the description an embedded schema gives at a node type's first use.
fn describe<I: Input>(input: &mut I, code: u16, issues: &mut Vec<Issue>) -> Read<NodeDef> {
    let offset = input.offset();
    let count = input.byte()?;
    match base_def(code).or_else(|| known::undocumented_base(code)) {
        Some(base) if count == 255 => Ok(base.clone()),
        Some(base) => edit(input, base, count, issues),
        None if count == 255 => Err(Fail {
            offset,
            message: format!(
                "node type {code} is described as unchanged from the base schema, which lacks it"
            ),
        }),
        None => {
            let name = text(&input.short_string()?);
            let description = text(&input.short_string()?);
            let fields = (0..count)
                .map(|_| field_description(input))
                .collect::<Read<Vec<_>>>()?;
            Ok(NodeDef {
                code,
                name: Cow::Owned(name),
                description: Cow::Owned(description),
                fields: Cow::Owned(fields),
            })
        }
    }
}

/// Applies an edit sequence of `C`opy, `D`elete, `I`nsert and `A`ppend, ended by `Z`, to a base
/// definition. Base fields left when `Z` comes are dropped.
fn edit<I: Input>(
    input: &mut I,
    base: &NodeDef,
    count: u8,
    issues: &mut Vec<Issue>,
) -> Read<NodeDef> {
    let mut fields = Vec::with_capacity(count.into());
    let mut next_base = 0;
    loop {
        let offset = input.offset();
        let past_base = || Fail {
            offset,
            message: format!(
                "the edit sequence for {} goes past its {} base fields",
                base.name,
                base.fields.len()
            ),
        };
        match input.char()? {
            b'C' => {
                fields.push(base.fields.get(next_base).ok_or_else(past_base)?.clone());
                next_base += 1;
            }
            b'D' => {
                base.fields.get(next_base).ok_or_else(past_base)?;
                next_base += 1;
            }
            b'I' | b'A' => fields.push(field_description(input)?),
            b'Z' => break,
            other => {
                return Err(Fail {
                    offset,
                    message: format!(
                        "expected an edit C, D, I, A or Z for {}, found {:?}",
                        base.name,
                        char::from(other)
                    ),
                });
            }
        }
    }
    if fields.len() != usize::from(count) {
        issues.push(Issue {
            kind: IssueKind::SchemaCount,
            index: None,
            message: format!(
                "the embedded schema gives {} {} fields but declares {count}",
                fields.len(),
                base.name
            ),
        });
    }
    Ok(NodeDef {
        code: base.code,
        name: base.name.clone(),
        description: base.description.clone(),
        fields: Cow::Owned(fields),
    })
}

fn field_description<I: Input>(input: &mut I) -> Read<FieldDef> {
    let name = text(&input.short_string()?);
    let offset = input.offset();
    let class = input.short()?;
    let class = u16::try_from(class).map_err(|_| Fail {
        offset,
        message: format!("field {} has pointer class {class}", shown(&name)),
    })?;
    let n_elts = input.positive()?;
    let ty = match class {
        0 => {
            let offset = input.offset();
            let code = input.short_string()?;
            match code.as_slice() {
                [code] => FieldType::from_code(*code),
                _ => None,
            }
            .ok_or_else(|| Fail {
                offset,
                message: format!(
                    "field {} has type {}, which is not a field type",
                    shown(&name),
                    shown(&String::from_utf8_lossy(&code))
                ),
            })?
        }
        _ => FieldType::Pointer,
    };
    let transmit = match n_elts {
        1 => input.logical()?,
        _ => true,
    };
    Ok(FieldDef {
        name: Cow::Owned(name),
        ty,
        class,
        n_elts,
        transmit,
    })
}

/// Text from the file for a message: quoted, escaped, and cut to 40 characters.
fn shown(text: &str) -> String {
    let cut: String = text.chars().take(40).collect();
    match cut.len() < text.len() {
        true => format!("{cut:?}..."),
        false => format!("{cut:?}"),
    }
}

fn text(bytes: &[u8]) -> String {
    latin1_fallback(bytes).into_owned()
}

/// What a deltas file writes beside a node's values: the byte after each pointer, and the part of
/// each hvec after its position. `None` where the file has none.
struct Extra {
    pointer_flags: Option<Vec<u8>>,
    hvec_rest: Option<Vec<[f64; 8]>>,
}

fn value<I: Input>(input: &mut I, field: &FieldDef, length: u32, extra: &mut Extra) -> Read<Value> {
    match field.count() {
        Count::Scalar => scalar(input, field.ty, extra),
        Count::Variable => array(input, field.ty, length, extra),
        Count::Fixed(count) => array(input, field.ty, count, extra),
    }
}

fn flagged_pointer<I: Input>(input: &mut I, extra: &mut Extra) -> Read<u32> {
    let pointer = input.pointer()?;
    if let Some(flags) = &mut extra.pointer_flags {
        flags.push(input.byte()?);
    }
    Ok(pointer)
}

/// An hvec's position, keeping the parameters, tangent and curve parameter that follow it in a
/// deltas file.
fn hvec<I: Input>(input: &mut I, extra: &mut Extra) -> Read<[f64; 3]> {
    let position = input.vector()?;
    if let Some(rest) = &mut extra.hvec_rest {
        let mut values = [0.0; 8];
        for value in &mut values {
            *value = input.real()?;
        }
        rest.push(values);
    }
    Ok(position)
}

fn scalar<I: Input>(input: &mut I, ty: FieldType, extra: &mut Extra) -> Read<Value> {
    Ok(match ty {
        FieldType::Byte => Value::Byte(input.byte()?),
        FieldType::Char => Value::Char(input.char()?),
        FieldType::Logical => Value::Logical(input.logical()?),
        FieldType::Short => Value::Short(input.short()?),
        FieldType::Unicode => Value::Unicode(input.unicode()?),
        FieldType::Int | FieldType::Tag => Value::Int(input.int()?),
        FieldType::Pointer => Value::Pointer(flagged_pointer(input, extra)?),
        FieldType::Real => Value::Real(input.real()?),
        FieldType::Interval => Value::Interval(input.interval()?),
        FieldType::Vector => Value::Vector(input.vector()?),
        FieldType::Hvec => Value::Vector(hvec(input, extra)?),
        FieldType::Box => Value::Box(input.bbox()?),
    })
}

fn array<I: Input>(input: &mut I, ty: FieldType, count: u32, extra: &mut Extra) -> Read<Value> {
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    // Capacity is bounded by what the rest of the input could hold, not by the count read.
    let capacity = count.min(input.remaining() / input.min_size(ty).max(1));
    fn fill<I: Input, T>(
        input: &mut I,
        count: usize,
        capacity: usize,
        mut read: impl FnMut(&mut I) -> Read<T>,
    ) -> Read<Vec<T>> {
        let mut values = Vec::with_capacity(capacity);
        for _ in 0..count {
            values.push(read(input)?);
        }
        Ok(values)
    }
    let array = match ty {
        FieldType::Byte => Array::Bytes(fill(input, count, capacity, I::byte)?),
        FieldType::Char => Array::Chars(fill(input, count, capacity, I::char)?),
        FieldType::Logical => Array::Logicals(fill(input, count, capacity, I::logical)?),
        FieldType::Short => Array::Shorts(fill(input, count, capacity, I::short)?),
        FieldType::Unicode => Array::Unicode(fill(input, count, capacity, I::unicode)?),
        FieldType::Int | FieldType::Tag => Array::Ints(fill(input, count, capacity, I::int)?),
        FieldType::Pointer => Array::Pointers(fill(input, count, capacity, |input| {
            flagged_pointer(input, extra)
        })?),
        FieldType::Real => Array::Reals(fill(input, count, capacity, I::real)?),
        FieldType::Interval => Array::Intervals(fill(input, count, capacity, I::interval)?),
        FieldType::Vector => Array::Vectors(fill(input, count, capacity, I::vector)?),
        FieldType::Hvec => {
            Array::Vectors(fill(input, count, capacity, |input| hvec(input, extra))?)
        }
        FieldType::Box => Array::Boxes(fill(input, count, capacity, I::bbox)?),
    };
    Ok(Value::Array(array))
}
