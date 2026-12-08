/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Prints what `golf_xt` reads from XT files.
//!
//! `xt-dump [--nodes] [--check] [--attributes] [--schema] [--summary] FILE...`
//!
//! For each file: the header, whether every node was read, and the number of
//! nodes of each type. `--nodes` adds every node with its fields; `--check`
//! checks that pointers reach nodes of the types their class allows;
//! `--attributes` lists attribute definitions by name with their attributes
//! counted by owner type; `--schema` prints the definitions the file uses
//! that differ from the base schema, in the reference's schema file format.
//! `--summary` prints one tab-separated line per file instead: path, result
//! (`full`, `issues`, `stopped` or `error`), schema, encoding, node count,
//! issue count, pointer check (`pass`, `unresolved` when only pointers to
//! absent nodes fail, or `fail`) and the first message.
//!
//! `--harvest DIR` prints nothing per file: from every file read fully whose
//! schema is embedded, it collects the definitions that differ from the base
//! schema, and writes them to `DIR/sch_<schema>.txt`, the format of the
//! crate's `src/schemas/`. Files that disagree on a definition are reported.
//!
//! `--deltas` lists the sections of a deltas file: the number of nodes each
//! adds, removes and changes, and its TYPE_3 and TYPE_4 nodes; with `--nodes`,
//! every node.

use std::collections::BTreeMap;
use std::process::ExitCode;

use golf_xt::Array;
use golf_xt::NodeRef;
use golf_xt::Value;
use golf_xt::XtFile;

#[derive(Default)]
struct Options {
    nodes: bool,
    check: bool,
    attributes: bool,
    schema: bool,
    summary: bool,
    deltas: bool,
    harvest: Option<String>,
}

fn main() -> ExitCode {
    let mut options = Options::default();
    let mut paths = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--harvest" => options.harvest = args.next(),
            "--nodes" => options.nodes = true,
            "--check" => options.check = true,
            "--attributes" => options.attributes = true,
            "--schema" => options.schema = true,
            "--summary" => options.summary = true,
            "--deltas" => options.deltas = true,
            _ if arg.starts_with("--") => {
                eprintln!("unknown option {arg}");
                return ExitCode::FAILURE;
            }
            _ => paths.push(arg),
        }
    }
    if paths.is_empty() {
        eprintln!(
            "usage: xt-dump [--nodes] [--check] [--attributes] [--schema] [--deltas] [--summary | --harvest DIR] FILE..."
        );
        return ExitCode::FAILURE;
    }
    let mut harvest = Harvest::default();
    for path in &paths {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("{path}: {error}");
                continue;
            }
        };
        let parsed = XtFile::parse_partial(&bytes);
        if options.harvest.is_some() {
            if let Ok(file) = &parsed {
                harvest.add(path, file);
            }
        } else if options.summary {
            summary(path, &parsed);
        } else {
            dump(path, &parsed, &options);
        }
    }
    if let Some(dir) = &options.harvest
        && let Err(error) = harvest.write(dir)
    {
        eprintln!("{dir}: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// The definitions differing from the base schema, by schema number and node type, each with the
/// first file that gave it.
#[derive(Default)]
struct Harvest {
    schemas: BTreeMap<u32, BTreeMap<u16, (String, String)>>,
}

impl Harvest {
    fn add(&mut self, path: &str, file: &XtFile) {
        let Some(golf_xt::SchemaName {
            schema,
            base: Some(_),
            ..
        }) = file.header.schema_name
        else {
            return;
        };
        if file.stopped().is_some() || file.header.guise == golf_xt::Guise::Deltas {
            return;
        }
        let defs = self.schemas.entry(schema).or_default();
        for def in file.definitions() {
            if golf_xt::base_def(def.code) == Some(def) {
                continue;
            }
            let text = schema_text(def);
            match defs.get(&def.code) {
                Some((known, first)) if *known != text => eprintln!(
                    "schema {schema}: {first} and {path} disagree on node type {}",
                    def.code
                ),
                Some(_) => {}
                None => {
                    defs.insert(def.code, (text, path.to_string()));
                }
            }
        }
    }

    fn write(&self, dir: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        for (schema, defs) in self.schemas.iter().filter(|(_, defs)| !defs.is_empty()) {
            let mut text = format!(
                "# @generated by xt-dump --harvest from the schemas embedded in files written with {schema}.\n"
            );
            for (definition, _) in defs.values() {
                text.push_str(definition);
            }
            std::fs::write(format!("{dir}/sch_{schema}.txt"), text)?;
        }
        Ok(())
    }
}

/// A definition in the reference's schema file format.
fn schema_text(def: &golf_xt::NodeDef) -> String {
    let mut text = format!(
        "{} {}; {}; 1 {} {}\n",
        def.code,
        def.name,
        def.description,
        def.fields.len(),
        u8::from(def.is_variable())
    );
    for field in def.fields.iter() {
        text.push_str(&format!(
            "{}; {}; {} {} {}\n",
            field.name,
            field.ty.code(),
            u8::from(field.transmit),
            field.class,
            field.n_elts
        ));
    }
    text
}

fn summary(path: &str, parsed: &Result<XtFile, golf_xt::ParseError>) {
    let file = match parsed {
        Ok(file) => file,
        Err(error) => {
            println!("{path}\terror\t-\t-\t0\t0\t-\t{error}");
            return;
        }
    };
    let (result, message) = match (file.stopped(), file.issues.first()) {
        (Some(stopped), _) => (
            "stopped",
            format!(
                "at byte {} in {} index {}: {}",
                stopped.offset,
                stopped
                    .node_type
                    .map_or("-".to_string(), |code| type_name(file, code)),
                stopped
                    .index
                    .map_or("-".to_string(), |index| index.to_string()),
                stopped.message
            ),
        ),
        (None, Some(issue)) => ("issues", format!("{:?}: {}", issue.kind, issue.message)),
        (None, None) => ("full", String::new()),
    };
    let message: String = message.chars().filter(|c| !c.is_control()).collect();
    let pointers = file.check_pointers();
    let check = match (
        pointers.unresolved.is_empty(),
        pointers.wrong_class.is_empty(),
    ) {
        (true, true) => "pass",
        (false, true) => "unresolved",
        _ => "fail",
    };
    println!(
        "{path}\t{result}\t{}\t{:?}\t{}\t{}\t{check}\t{message}",
        file.header.schema,
        file.header.encoding,
        file.len(),
        file.issues.len()
    );
}

fn type_name(file: &XtFile, code: u16) -> String {
    file.definition(code)
        .map_or_else(|| code.to_string(), |def| def.name.to_string())
}

fn dump(path: &str, parsed: &Result<XtFile, golf_xt::ParseError>, options: &Options) {
    println!("== {path}");
    let file = match parsed {
        Ok(file) => file,
        Err(error) => {
            println!("error: {error}");
            return;
        }
    };
    let header = &file.header;
    if let Some(keywords) = &header.keywords {
        for key in [
            "APPL",
            "FRU",
            "FORMAT",
            "GUISE",
            "SCH",
            "USFLD_SIZE",
            "DATE",
        ] {
            if let Some(value) = keywords.get(key) {
                println!("{key}: {value}");
            }
        }
    }
    println!("encoding: {:?}", header.encoding);
    println!("version: {:?} ({:?})", header.version_line, header.guise);
    println!("schema: {}", header.schema);
    if let Some(count) = header.node_type_count {
        println!("node types in writer's schema: {count}");
    }
    println!("user field size: {}", header.user_field_size);
    match file.stopped() {
        Some(stopped) => println!(
            "stopped after {} nodes at byte {} (type {:?}, index {:?}): {}",
            stopped.nodes_read, stopped.offset, stopped.node_type, stopped.index, stopped.message
        ),
        None => println!("read {} nodes and the terminator", file.len()),
    }
    for issue in &file.issues {
        println!("issue {:?}: {}", issue.kind, issue.message);
    }
    println!("nodes by type:");
    for (code, count) in file.type_counts() {
        println!("  {code:>4} {:<20} {count}", type_name(file, code));
    }
    if options.check {
        let check = file.check_pointers();
        println!(
            "pointers: {} non-null, {} unresolved, {} of a type their class does not allow, {} unchecked",
            check.pointers,
            check.unresolved.len(),
            check.wrong_class.len(),
            check.unchecked
        );
        for bad in check.unresolved.iter().chain(&check.wrong_class).take(20) {
            println!(
                "  #{} {} -> #{} ({}) class {}",
                bad.node,
                bad.field,
                bad.target,
                bad.target_type
                    .map_or("missing".to_string(), |code| type_name(file, code)),
                bad.class
            );
        }
    }
    if options.attributes {
        attributes(file);
    }
    if options.schema {
        for def in file.definitions() {
            if golf_xt::base_def(def.code) != Some(def) {
                print!("{}", schema_text(def));
            }
        }
    }
    if options.nodes {
        for node in file.nodes() {
            println!("{}", node_line(node.node));
        }
    }
    if options.deltas {
        for (at, delta) in file.deltas().iter().enumerate() {
            println!(
                "section {at}: added {} removed {} changed {} (count {:?})",
                delta.added.len(),
                delta.removed.len(),
                delta.changed.len(),
                delta.changed_count
            );
            for node in &delta.added {
                if options.nodes || matches!(node.type_code, 3 | 4) {
                    println!("  + {}", node_line(node));
                }
            }
            if options.nodes {
                for removed in &delta.removed {
                    println!(
                        "  - #{} {}",
                        removed.index,
                        type_name(file, removed.type_code)
                    );
                }
                for node in &delta.changed {
                    println!("  ~ {}", node_line(node));
                }
            }
        }
    }
}

/// A node's index, type name, fields, and the bytes and numbers deltas files add.
fn node_line(node: &golf_xt::Node) -> String {
    let fields: Vec<String> = node
        .definition
        .transmitted()
        .zip(&node.values)
        .map(|(field, value)| format!("{}={}", field.name, show(value)))
        .collect();
    let mut line = format!(
        "#{} {} {}",
        node.index,
        node.definition.name,
        fields.join(" ")
    );
    if !node.user_field.is_empty() {
        line += &format!(" user={:?}", node.user_field);
    }
    if node.pointer_flags.iter().any(|&flag| flag != 1) {
        line += &format!(" pointer_flags={:?}", node.pointer_flags);
    }
    if !node.hvec_rest.is_empty() {
        line += &format!(" hvec_rest={:?}", node.hvec_rest);
    }
    line
}

/// Lists attribute definitions by name, with field types and names, and their attributes counted
/// by owner type, with one attribute's values.
fn attributes(file: &XtFile) {
    let mut by_def: BTreeMap<u32, (BTreeMap<String, usize>, Option<NodeRef<'_>>)> = BTreeMap::new();
    for attribute in file.nodes_named("ATTRIBUTE") {
        let def = attribute.pointer("definition").unwrap_or(0);
        let owner = attribute
            .target("owner")
            .map_or("none".to_string(), |owner| owner.type_name().to_string());
        let entry = by_def.entry(def).or_default();
        *entry.0.entry(owner).or_default() += 1;
        entry.1.get_or_insert(attribute);
    }
    println!("attribute definitions:");
    for def in file.nodes_named("ATTRIB_DEF") {
        let name = def
            .target("identifier")
            .and_then(|identifier| identifier.field("string").and_then(Value::as_str))
            .map_or("?".to_string(), |name| name.into_owned());
        let field_types = def
            .field("fields")
            .and_then(Value::as_bytes)
            .map(|types| {
                types
                    .iter()
                    .map(|ty| field_type_name(*ty))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let field_names: Vec<String> = def
            .target("field_names")
            .and_then(|names| names.field("names").and_then(Value::as_pointers))
            .unwrap_or_default()
            .iter()
            .map(|&index| file.node(index).map_or("?".to_string(), string_of))
            .collect();
        let (owners, example) = by_def.remove(&def.index()).unwrap_or_default();
        println!(
            "  {name} type_id={} fields=[{}] names=[{}] attributes={:?}",
            def.int("type_id").unwrap_or(0),
            field_types.join(","),
            field_names.join(","),
            owners
        );
        if let Some(example) = example {
            let values: Vec<String> = example
                .field("fields")
                .and_then(Value::as_pointers)
                .unwrap_or_default()
                .iter()
                .map(|&index| {
                    file.node(index).map_or("null".to_string(), |node| {
                        format!(
                            "{}:{}",
                            node.type_name(),
                            node.field_at(0).map_or(String::new(), show)
                        )
                    })
                })
                .collect();
            println!("    e.g. #{} {}", example.index(), values.join(" "));
        }
    }
    for (def, (owners, _)) in by_def {
        println!("  attributes with definition #{def}, which is not an ATTRIB_DEF: {owners:?}");
    }
}

fn field_type_name(ty: u8) -> &'static str {
    match ty {
        1 => "int",
        2 => "real",
        3 => "char",
        4 => "point",
        5 => "vector",
        6 => "direction",
        7 => "axis",
        8 => "tag",
        9 => "pointer",
        10 => "unicode",
        _ => "?",
    }
}

fn string_of(node: NodeRef<'_>) -> String {
    let value = node.field_at(0);
    value
        .and_then(Value::as_str)
        .map(|text| text.into_owned())
        .or_else(|| value.and_then(Value::as_unicode_string))
        .unwrap_or_else(|| "?".to_string())
}

fn show(value: &Value) -> String {
    const MAX: usize = 12;
    fn list<T: std::fmt::Debug>(values: &[T]) -> String {
        let shown: Vec<String> = values.iter().take(MAX).map(|v| format!("{v:?}")).collect();
        let more = match values.len() > MAX {
            true => format!(",...{} more", values.len() - MAX),
            false => String::new(),
        };
        format!("[{}{more}]", shown.join(","))
    }
    match value {
        Value::Byte(v) => v.to_string(),
        Value::Char(v) => format!("{:?}", char::from(*v)),
        Value::Logical(v) => v.to_string(),
        Value::Short(v) => v.to_string(),
        Value::Unicode(v) => v.to_string(),
        Value::Int(v) => v.to_string(),
        Value::Pointer(v) => format!("#{v}"),
        Value::Real(v) => v.to_string(),
        Value::Interval(v) => format!("{v:?}"),
        Value::Vector(v) => format!("{v:?}"),
        Value::Box(v) => format!("{v:?}"),
        Value::Array(Array::Chars(_)) => format!("{:?}", value.as_str().unwrap_or_default()),
        Value::Array(Array::Unicode(_)) => {
            format!("u{:?}", value.as_unicode_string().unwrap_or_default())
        }
        Value::Array(Array::Bytes(v)) => list(v),
        Value::Array(Array::Logicals(v)) => list(v),
        Value::Array(Array::Shorts(v)) => list(v),
        Value::Array(Array::Ints(v)) => list(v),
        Value::Array(Array::Pointers(v)) => list(v),
        Value::Array(Array::Reals(v)) => list(v),
        Value::Array(Array::Intervals(v)) => list(v),
        Value::Array(Array::Vectors(v)) => list(v),
        Value::Array(Array::Boxes(v)) => list(v),
    }
}
