/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md.

use golf_test_data::sheet_annulus;
use golf_xt::Array;
use golf_xt::Encoding;
use golf_xt::FieldType;
use golf_xt::Guise;
use golf_xt::IssueKind;
use golf_xt::NULL_INT;
use golf_xt::NULL_REAL;
use golf_xt::Node;
use golf_xt::ParseError;
use golf_xt::Value;
use golf_xt::XtFile;

/// `stream` as Parasolid writes it: records of 80 characters, cut anywhere, with a space that
/// would end a record moved to the start of the next.
fn records(stream: &str, line_end: &str) -> String {
    let mut out = String::new();
    let mut line = String::new();
    for c in stream.chars() {
        if line.len() == 80 {
            let kept = line.trim_end_matches(' ');
            let moved = line.len() - kept.len();
            out.push_str(kept);
            out.push_str(line_end);
            line = " ".repeat(moved);
        }
        line.push(c);
    }
    out.push_str(&line);
    out.push_str(line_end);
    out
}

/// The sheet annulus with its keyword header, in records.
fn sheet_annulus_records() -> String {
    format!(
        "{}{}",
        sheet_annulus::HEADER,
        records(&sheet_annulus::nodes(), "\n")
    )
}

/// Every node of `file`, in file order.
fn nodes(file: &XtFile) -> Vec<Node> {
    file.nodes().map(|node| node.node.clone()).collect()
}

fn parse(text: &str) -> XtFile {
    XtFile::parse(text.as_bytes()).expect("the fixture reads to its terminator")
}

#[test]
fn the_sheet_annulus_reads_every_node_with_its_fields() {
    let file = parse(&sheet_annulus_records());
    assert_eq!(file.len(), 21);
    assert_eq!(file.issues, []);
    let root = file.root().expect("index 1 is the root");
    assert_eq!(root.type_name(), "BODY");
    assert_eq!(root.int("body_type"), Some(3));
    assert_eq!(root.target("region").map(|r| r.type_name()), Some("REGION"));
    let radii: Vec<_> = file
        .nodes_named("CIRCLE")
        .map(|circle| circle.real("radius"))
        .collect();
    assert_eq!(radii, [Some(3.0), Some(1.0)]);
    let circle = file.node(9).expect("node 9 is the outer circle");
    assert_eq!(circle.vector("centre"), Some([1.0, 2.0, 0.0]));
    assert_eq!(circle.vector("normal"), Some([0.0, 0.0, 1.0]));
    assert_eq!(circle.char("sense"), Some(b'+'));
    let edge = file.node(8).expect("node 8 is the edge");
    assert_eq!(edge.field("tolerance"), Some(&Value::Real(NULL_REAL)));
    assert_eq!(edge.real("tolerance"), None);
    let name = file.node(14).and_then(|id| {
        id.field("string")
            .and_then(Value::as_str)
            .map(|s| s.into_owned())
    });
    assert_eq!(name.as_deref(), Some("SDL/TYSA_COLOUR"));
    let values = file.node(16).and_then(|n| n.field("values").cloned());
    assert_eq!(
        values,
        Some(Value::Array(Array::Reals(vec![0.25, 0.75, 0.5])))
    );
    let list = file.node(11).expect("node 11 is the list");
    assert_eq!(list.logical("notransmit"), Some(true));
    assert_eq!(list.field_at(0), list.field("node_id"));
    assert!(
        file.check_pointers().passed(),
        "{:?}",
        file.check_pointers()
    );
}

#[test]
fn header_keywords_and_flag_sequence_are_read() {
    let file = parse(&sheet_annulus_records());
    let header = &file.header;
    let keywords = header
        .keywords
        .as_ref()
        .expect("the file has a keyword header");
    assert_eq!(keywords.get("OS_RELEASE"), Some("6.1"));
    assert_eq!(keywords.get("SITE"), Some("admix"));
    assert_eq!(keywords.get("USFLD_SIZE"), Some("0"));
    assert_eq!(keywords.part3, []);
    assert_eq!(header.encoding, Encoding::Text);
    assert_eq!(header.guise, Guise::Part);
    assert_eq!(header.modeller_version, Some(1_200_000));
    assert_eq!(header.schema, "SCH_1200000_12006");
    assert_eq!(header.node_type_count, None);
    assert_eq!(header.user_field_size, 0);
}

#[test]
fn keyword_escapes_are_undone() {
    let text = format!(
        "**PART1;APPL=a^_b^;c^^d^\nne;\n**PART2;SCH=SCH_1300000_13006;\n**PART3;X=1;\n**END_OF_HEADER**\n{}",
        "T51 : TRANSMIT FILE created by modeller version 130000017 SCH_1300000_130060 1 0 "
    );
    let file = parse(&text);
    let keywords = file.header.keywords.expect("a keyword header");
    assert_eq!(keywords.get("APPL"), Some("a b;c^d\ne"));
    assert_eq!(keywords.part3, [("X".to_string(), "1".to_string())]);
}

#[test]
fn line_breaks_carriage_returns_and_line_end_spaces_are_not_data() {
    let crlf = format!(
        "{}{}",
        sheet_annulus::HEADER,
        records(&sheet_annulus::nodes(), "  \r\n")
    );
    assert_eq!(
        nodes(&parse(&crlf)),
        nodes(&parse(&sheet_annulus_records()))
    );
    let unbroken = sheet_annulus::text();
    assert_eq!(
        nodes(&parse(&unbroken)),
        nodes(&parse(&sheet_annulus_records()))
    );
}

#[test]
fn a_file_without_keyword_header_reads() {
    let file = parse(&sheet_annulus::nodes());
    assert_eq!(file.header.keywords, None);
    assert_eq!(file.len(), 21);
}

/// A text file written by `version` with `schema`, then `nodes` and the terminator.
fn text_file(version: &str, schema: &str, nodes: &str) -> String {
    let version = format!(": TRANSMIT FILE created by modeller version {version}");
    format!(
        "T{} {version}{} {schema}{nodes}1 0 ",
        version.len(),
        schema.len()
    )
}

/// An embedded schema that keeps POINT, drops LINE's `pvec` and appends `length`, and describes a
/// new type 300, WIDGET.
const EMBEDDED_NODES: &str = concat!(
    "230 0 ",
    "29 255 1 7 0 0 0 0 1 2 3 ",
    "30 9 CCCCCCCDCA6 length0 0 1 fZ40000 8 0 0 0 0 0 +0 0 1 2.5 ",
    "300 3 6 WIDGET6 Widget5 label0 1 1 cT6 target29 0 5 flags0 3 1 l4 2 abcd1 TFT",
    "83 255 2 3 .5 -1e-3 ",
    "29 4 9 0 0 0 0 ?",
);

#[test]
fn embedded_schema_changes_base_types_and_describes_new_ones() {
    let file = parse(&text_file(
        "3000000",
        "SCH_3000000_30000_13006",
        EMBEDDED_NODES,
    ));
    assert_eq!(file.header.node_type_count, Some(230));
    let line = file.node(40000).expect("the line has index 40000");
    let names: Vec<&str> = line.fields().map(|(f, _)| f.name.as_ref()).collect();
    assert_eq!(
        names,
        [
            "node_id",
            "attributes_groups",
            "owner",
            "next",
            "previous",
            "geometric_owner",
            "sense",
            "direction",
            "length"
        ]
    );
    assert_eq!(line.real("length"), Some(2.5));
    let widget = file.node(2).expect("the widget has index 2");
    assert_eq!(widget.type_name(), "WIDGET");
    assert_eq!(widget.definition().description, "Widget");
    assert_eq!(
        widget.field("label").and_then(Value::as_str).as_deref(),
        Some("abcd")
    );
    assert_eq!(
        widget.target("target").map(|t| t.type_name()),
        Some("POINT")
    );
    assert_eq!(
        widget.field("flags").and_then(Value::as_logicals),
        Some(&[true, false, true][..])
    );
    let point = file.node(4).expect("the second point");
    assert_eq!(point.field("pvec"), Some(&Value::Vector([NULL_REAL; 3])));
    assert_eq!(point.vector("pvec"), None);
    assert_eq!(file.nodes_of_type(29).count(), 2);
    assert_eq!(
        file.definition(29),
        golf_xt::base_def(29),
        "POINT is unchanged"
    );
}

/// Neutral binary, big-endian, built field by field.
#[derive(Default)]
struct Binary(Vec<u8>);

impl Binary {
    fn byte(mut self, value: u8) -> Self {
        self.0.push(value);
        self
    }
    fn bytes(mut self, value: &[u8]) -> Self {
        self.0.extend_from_slice(value);
        self
    }
    fn short(self, value: i16) -> Self {
        self.bytes(&value.to_be_bytes())
    }
    fn int(self, value: i32) -> Self {
        self.bytes(&value.to_be_bytes())
    }
    fn real(self, value: f64) -> Self {
        self.bytes(&value.to_be_bytes())
    }
    fn vector(self, value: [f64; 3]) -> Self {
        self.real(value[0]).real(value[1]).real(value[2])
    }
    /// A node index or pointer: small ones as one short, others as two.
    fn index(self, value: i32) -> Self {
        match value < 32767 {
            true => self.short((value + 1) as i16),
            false => self
                .short(-((value % 32767 + 1) as i16))
                .short((value / 32767) as i16),
        }
    }
    fn string(self, value: &str) -> Self {
        self.byte(value.len() as u8).bytes(value.as_bytes())
    }
}

/// The nodes of `EMBEDDED_NODES` in neutral binary.
fn embedded_binary() -> Vec<u8> {
    let version = ": TRANSMIT FILE created by modeller version 3000000";
    let schema = "SCH_3000000_30000_13006";
    let null = |b: Binary| b.index(0);
    let b = Binary::default()
        .bytes(b"PS\0\0")
        .short(version.len() as i16)
        .bytes(version.as_bytes())
        .int(schema.len() as i32)
        .bytes(schema.as_bytes())
        .short(230)
        .int(0);
    // POINT, unchanged from the base.
    let b = b.short(29).byte(255).index(1).int(7);
    let b = null(null(null(null(b)))).vector([1.0, 2.0, 3.0]);
    // LINE, edited.
    let b = b.short(30).byte(9).bytes(b"CCCCCCCDCA");
    let b = b.string("length").short(0).index(0).string("f").byte(b'Z');
    let b = b.index(40000).int(8);
    let b = null(null(null(null(null(b)))))
        .byte(b'+')
        .vector([0.0, 0.0, 1.0])
        .real(2.5);
    // WIDGET, new.
    let b = b.short(300).byte(3).string("WIDGET").string("Widget");
    let b = b.string("label").short(0).index(1).string("c").byte(1);
    let b = b.string("target").short(29).index(0);
    let b = b.string("flags").short(0).index(3).string("l");
    let b = b.int(4).index(2).bytes(b"abcd").index(1).bytes(&[1, 0, 1]);
    // REAL_VALUES, unchanged.
    let b = b.short(83).byte(255).int(2).index(3).real(0.5).real(-1e-3);
    // The second POINT.
    let b = b.short(29).index(4).int(9);
    let b = null(null(null(null(b)))).vector([NULL_REAL; 3]);
    b.short(1).index(0).0
}

#[test]
fn neutral_binary_reads_as_the_same_text_does() {
    let text = parse(&text_file(
        "3000000",
        "SCH_3000000_30000_13006",
        EMBEDDED_NODES,
    ));
    let binary = XtFile::parse(&embedded_binary()).expect("the binary fixture reads");
    assert_eq!(binary.header.encoding, Encoding::NeutralBinary);
    assert_eq!(nodes(&binary), nodes(&text));
}

#[test]
fn bare_binary_reads_in_either_byte_order() {
    let neutral = embedded_binary();
    let version = ": TRANSMIT FILE created by modeller version 3000000";
    let schema = "SCH_3000000_30000_13006";
    // POINT 1 only, little-endian, with a 4-byte version length after `B`.
    let mut bare = vec![b'B'];
    bare.extend_from_slice(&(version.len() as i32).to_le_bytes());
    bare.extend_from_slice(version.as_bytes());
    bare.extend_from_slice(&(schema.len() as i32).to_le_bytes());
    bare.extend_from_slice(schema.as_bytes());
    bare.extend_from_slice(&230i16.to_le_bytes());
    bare.extend_from_slice(&0i32.to_le_bytes());
    bare.extend_from_slice(&29i16.to_le_bytes());
    bare.push(255);
    bare.extend_from_slice(&2i16.to_le_bytes());
    bare.extend_from_slice(&7i32.to_le_bytes());
    for _ in 0..4 {
        bare.extend_from_slice(&1i16.to_le_bytes());
    }
    for value in [1.0f64, 2.0, 3.0] {
        bare.extend_from_slice(&value.to_le_bytes());
    }
    bare.extend_from_slice(&1i16.to_le_bytes());
    bare.extend_from_slice(&1i16.to_le_bytes());
    let file = XtFile::parse(&bare).expect("little-endian bare binary reads");
    assert_eq!(file.header.encoding, Encoding::BareBinary);
    let first = XtFile::parse(&neutral).expect("neutral binary reads");
    assert_eq!(file.node(1).map(|n| n.node), first.node(1).map(|n| n.node));
}

#[test]
fn a_known_schema_is_used_when_none_is_embedded() {
    // Schema 12006's ATTRIB_DEF has no field_names.
    let file = parse(&sheet_annulus::nodes());
    let def = file.definition(80).expect("the file has an ATTRIB_DEF");
    assert_eq!(def.transmitted().count(), 6);
    assert_eq!(file.issues, []);
    // An unknown schema is read with SCH_13006 and an issue.
    let unknown = parse(&text_file("9999999", "SCH_9999999_99999", "0 83 1 1 4 "));
    let kinds: Vec<IssueKind> = unknown.issues.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [IssueKind::UnknownSchema]);
    assert_eq!(
        unknown.node(1).and_then(|n| n.field("values").cloned()),
        Some(Value::Array(Array::Reals(vec![4.0])))
    );
}

#[test]
fn text_escapes_apply_from_parasolid_12_1() {
    // `a`, an escaped backslash, an escaped LF, `b` and nine spaces, eight characters as written.
    let new = parse(&text_file(
        "1201000",
        "SCH_1201000_13006",
        "0 84 13 1 a\\\\\\nb\\9",
    ));
    let chars = new
        .node(1)
        .and_then(|n| n.field("values").and_then(Value::as_str));
    assert_eq!(chars.as_deref(), Some("a\\\nb         "));
    let old = parse(&text_file(
        "1200000",
        "SCH_1200000_13006",
        "0 84 8 1 a\\\\\\nb\\9",
    ));
    let chars = old
        .node(1)
        .and_then(|n| n.field("values").and_then(Value::as_str));
    assert_eq!(chars.as_deref(), Some("a\\\\\\nb\\9"));
}

#[test]
fn unset_integers_and_unicode_values_read() {
    let nodes = "0 82 3 1 0 ?2147483647 98 2 2 72 105 ";
    let file = parse(&text_file("3000000", "SCH_3000000_13006", nodes));
    assert_eq!(
        file.node(1)
            .and_then(|n| n.field("values").and_then(Value::as_ints)),
        Some(&[0, NULL_INT, i32::MAX][..])
    );
    assert_eq!(Value::Int(NULL_INT).as_int(), None);
    assert_eq!(Value::Short(NULL_INT as i16).as_int(), None);
    assert_eq!(
        Value::Int(NULL_INT + 1).as_int(),
        Some(i64::from(NULL_INT) + 1)
    );
    assert_eq!(
        file.node(2)
            .and_then(|n| n.field("values").and_then(Value::as_unicode_string)),
        Some("Hi".to_string())
    );
}

#[test]
fn the_user_field_follows_every_node() {
    let version = ": TRANSMIT FILE created by modeller version 3000000";
    let text = format!(
        "T{} {version}17 SCH_3000000_130062 82 1 1 5 6 7 83 1 2 .5 8 9 1 0 ",
        version.len()
    );
    let file = parse(&text);
    assert_eq!(file.header.user_field_size, 2);
    assert_eq!(file.node(1).map(|n| n.user_field()), Some(&[6, 7][..]));
    assert_eq!(file.node(2).map(|n| n.user_field()), Some(&[8, 9][..]));
}

#[test]
fn deltas_keep_the_byte_after_each_pointer() {
    let version = ": TRANSMIT FILE (deltas) created by modeller version 3000000";
    let text = format!(
        "T{} {version}17 SCH_3000000_130060 29 1 7 0 1 0 1 0 1 0 1 1 2 3 1 0 ",
        version.len()
    );
    let file = parse(&text);
    assert_eq!(file.header.guise, Guise::Deltas);
    let point = file.node(1).expect("the point");
    assert_eq!(point.node.pointer_flags, [1, 1, 1, 1]);
    assert_eq!(point.vector("pvec"), Some([1.0, 2.0, 3.0]));
}

#[test]
fn deltas_sections_after_the_first_are_read() {
    let version = ": TRANSMIT FILE (deltas) created by modeller version 3000000";
    let nodes = [
        // Section 0: TYPE_3, TYPE_4, terminator; removed BODY #2; one changed POINT.
        "3 5 6 5 ",
        "4 6 0 0 0 0 1 0 1 7 0 5 ",
        "1 0 ",
        "2 12 0 ",
        "1 ",
        "29 1 7 0 1 0 1 0 1 0 1 1 2 3 ",
        "1 0 ",
        // Section 1: an added LIMIT whose one hvec is written in full; nothing removed or changed.
        "41 1 7 L1 2 3 4 5 6 7 8 9 10 11 ",
        "1 0 ",
        "0 ",
        "0 ",
        "1 0 ",
        // Section 2: the last, with nodes only.
        "4 8 0 6 0 0 0 0 0 0 0 1 ",
        "1 0 ",
    ];
    let text = format!(
        "T{} {version}17 SCH_3000000_130060 {}",
        version.len(),
        nodes.concat()
    );
    let file = parse(&text);
    assert_eq!(file.issues, []);
    assert_eq!(file.len(), 2, "the file's nodes are the first section's");
    let sections = file.deltas();
    type Section = (Vec<u32>, Vec<(u32, u16)>, Option<i32>, Vec<u32>);
    let summary: Vec<Section> = sections
        .iter()
        .map(|delta| {
            (
                delta.added.iter().map(|node| node.index).collect(),
                delta
                    .removed
                    .iter()
                    .map(|removed| (removed.index, removed.type_code))
                    .collect(),
                delta.changed_count,
                delta.changed.iter().map(|node| node.index).collect(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (vec![5, 6], vec![(2, 12)], Some(1), vec![1]),
            (vec![7], vec![], Some(0), vec![]),
            (vec![8], vec![], None, vec![]),
        ]
    );
    assert_eq!(sections[0].changed[0].pointer_flags, [1, 1, 1, 1]);
    let limit = &sections[1].added[0];
    assert_eq!(
        limit.values[1],
        Value::Array(Array::Vectors(vec![[1.0, 2.0, 3.0]]))
    );
    assert_eq!(
        limit.hvec_rest,
        [[4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0]]
    );
}

#[test]
fn a_break_in_the_deltas_sections_keeps_the_sections_read() {
    let version = ": TRANSMIT FILE (deltas) created by modeller version 3000000";
    let text = format!(
        "T{} {version}17 SCH_3000000_130060 4 6 0 0 0 0 0 0 0 0 0 1 1 0 0 1 777 1 ",
        version.len()
    );
    let file = parse(&text);
    let kinds: Vec<IssueKind> = file.issues.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [IssueKind::DeltasBreak]);
    assert_eq!(file.deltas().len(), 1);
    assert_eq!(file.deltas()[0].changed_count, Some(1));
}

#[test]
fn partition_guise_and_minimum_version_are_read() {
    let partition = parse(&text_file("3000000", "SCH_3000000_13006", "0 "));
    assert_eq!(partition.header.guise, Guise::Part);
    let line =
        ": TRANSMIT FILE (partition) created by modeller version 3700209 minimum version 28010002";
    let text = format!("T{} {line}17 SCH_3700209_130060 1 0 ", line.len());
    let file = parse(&text);
    assert_eq!(file.header.guise, Guise::Partition);
    assert_eq!(file.header.modeller_version, Some(3_700_209));
    assert_eq!(file.header.minimum_version, Some(28_010_002));
}

#[test]
fn duplicate_indices_and_trailing_bytes_are_issues() {
    let mut text = text_file("3000000", "SCH_3000000_13006", "0 83 1 1 4 83 1 1 5 ");
    text.push_str("junk");
    let file = parse(&text);
    let kinds: Vec<IssueKind> = file.issues.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [IssueKind::TrailingData, IssueKind::DuplicateIndex]);
    assert_eq!(
        file.node(1).and_then(|n| n.field("values").cloned()),
        Some(Value::Array(Array::Reals(vec![4.0])))
    );
}

#[test]
fn a_break_fails_parse_and_parse_partial_keeps_what_was_read() {
    let text = text_file("3000000", "SCH_3000000_13006", "0 83 1 1 4 777 2 ");
    let Err(ParseError::Stream(stopped)) = XtFile::parse(text.as_bytes()) else {
        panic!("an unknown node type with no description breaks the stream");
    };
    assert_eq!(stopped.nodes_read, 1);
    assert_eq!(stopped.node_type, Some(777));
    let partial = XtFile::parse_partial(text.as_bytes()).expect("the header reads");
    assert_eq!(partial.len(), 1);
    assert_eq!(partial.stopped(), Some(&stopped));
}

#[test]
fn data_that_is_not_xt_is_an_error() {
    assert!(matches!(
        XtFile::parse(b"ISO-10303-21;"),
        Err(ParseError::NotXt(_))
    ));
    assert!(matches!(
        XtFile::parse(b"**ABC no end of header"),
        Err(ParseError::NotXt(_))
    ));
    assert!(matches!(
        XtFile::parse(b"T51 : TRANSMIT"),
        Err(ParseError::Header { .. })
    ));
}

#[test]
fn pointer_check_finds_missing_targets_and_wrong_types() {
    // A POINT whose owner is a REAL_VALUES node and whose next is a node that does not exist.
    let file = parse(&text_file(
        "3000000",
        "SCH_3000000_13006",
        "0 83 1 2 4 29 1 7 0 2 9 0 1 2 3 ",
    ));
    let check = file.check_pointers();
    assert_eq!(check.pointers, 2);
    assert_eq!(check.unresolved.len(), 1);
    assert_eq!(check.unresolved[0].field, "next");
    assert_eq!(check.wrong_class.len(), 1);
    assert_eq!(check.wrong_class[0].target_type, Some(83));
    assert_eq!(
        file.node(1)
            .and_then(|p| p.target("next"))
            .map(|n| n.index()),
        None
    );
}

#[test]
fn field_types_are_kept_with_each_definition() {
    let file = parse(&sheet_annulus_records());
    let def = file.definition(31).expect("the circle's definition");
    let types: Vec<FieldType> = def.transmitted().map(|f| f.ty).collect();
    assert_eq!(types.last(), Some(&FieldType::Real));
    assert_eq!(def.fields[2].class, 1010);
}

/// Every prefix and many single-byte changes of the fixtures read or fail without a panic.
#[test]
fn truncated_and_corrupted_files_never_panic() {
    let text = sheet_annulus_records().into_bytes();
    let embedded = text_file("3000000", "SCH_3000000_30000_13006", EMBEDDED_NODES).into_bytes();
    let binary = embedded_binary();
    for good in [&text, &embedded, &binary] {
        for end in 0..good.len() {
            let _ = XtFile::parse_partial(&good[..end]);
        }
        for at in 0..good.len() {
            for replacement in [0x00, 0xff, b'?', b'9', b' ', b'\\', 0x80] {
                let mut bad = good.clone();
                bad[at] = replacement;
                let _ = XtFile::parse_partial(&bad);
            }
        }
    }
}

#[test]
fn counts_from_the_file_do_not_size_allocations() {
    // A REAL_VALUES node claiming 2^31 - 1 values, and a binary one claiming the same.
    let text = text_file("3000000", "SCH_3000000_13006", "0 83 2147483647 1 4 ");
    assert!(matches!(
        XtFile::parse(text.as_bytes()),
        Err(ParseError::Stream(_))
    ));
    let version = ": TRANSMIT FILE created by modeller version 3000000";
    let binary = Binary::default()
        .bytes(b"PS\0\0")
        .short(version.len() as i16)
        .bytes(version.as_bytes())
        .int(17)
        .bytes(b"SCH_3000000_13006")
        .int(0)
        .short(83)
        .int(i32::MAX)
        .index(1)
        .real(1.0);
    assert!(matches!(
        XtFile::parse(&binary.0),
        Err(ParseError::Stream(_))
    ));
}
