/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reading XT files written by three CAD systems, from golf_test_data.

use golf_test_data::TestData;
use golf_xt::Encoding;
use golf_xt::XtFile;

const TOPOLOGY: [&str; 8] = [
    "BODY", "SHELL", "REGION", "FACE", "LOOP", "FIN", "EDGE", "VERTEX",
];

fn parse(data: &TestData) -> XtFile {
    XtFile::parse(&data.bytes()).unwrap_or_else(|e| panic!("{} does not read: {e}", data.file))
}

fn topology_counts(file: &XtFile) -> Vec<(&'static str, usize)> {
    TOPOLOGY
        .iter()
        .map(|&name| (name, file.nodes_named(name).count()))
        .collect()
}

/// The pointers that reach no node, as the type of the node holding each and its field. The
/// `next` of a BODY or an ATTRIB_DEF links it to the others of the writer's session; the writer
/// transmits only the ones in the part, and the format reads a pointer to a node not in the file
/// as null.
fn unresolved(file: &XtFile) -> Vec<(String, String)> {
    let check = file.check_pointers();
    assert_eq!(check.wrong_class, Vec::new());
    check
        .unresolved
        .iter()
        .map(|bad| {
            let holder = file
                .node(bad.node)
                .expect("a bad pointer's holder is a node of the file");
            (holder.type_name().to_owned(), bad.field.clone())
        })
        .collect()
}

fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|&(holder, field)| (holder.to_owned(), field.to_owned()))
        .collect()
}

#[test]
fn microstation_text_file_reads_with_its_topology() {
    let file = parse(&golf_test_data::NUT_X_T);
    assert_eq!(file.issues, Vec::new());
    assert_eq!(file.header.encoding, Encoding::Text);
    assert_eq!(file.header.schema, "SCH_901297_9008");
    assert_eq!(file.header.modeller_version, Some(901297));
    assert_eq!(file.len(), 37);
    // Two plane and two cylinder faces bounded by four circles, which are closed edges with no
    // vertex.
    assert_eq!(
        topology_counts(&file),
        [
            ("BODY", 1),
            ("SHELL", 2),
            ("REGION", 2),
            ("FACE", 4),
            ("LOOP", 8),
            ("FIN", 8),
            ("EDGE", 4),
            ("VERTEX", 0),
        ]
    );
    assert_eq!(unresolved(&file), owned(&[("BODY", "next")]));
}

#[test]
fn inventor_bare_binary_file_reads_with_its_topology() {
    let file = parse(&golf_test_data::SPINE_A_H_PLOS_X_B);
    assert_eq!(file.issues, Vec::new());
    assert_eq!(file.header.encoding, Encoding::BareBinary);
    // The keyword header names SCH_3800185_37102; the schema string of the node data names an
    // older one, which the file does not embed.
    assert_eq!(
        file.header.keywords.as_ref().and_then(|k| k.get("SCH")),
        Some("SCH_3800185_37102")
    );
    assert_eq!(file.header.schema, "SCH_3700000_36001");
    assert_eq!(file.header.modeller_version, Some(3800185));
    assert_eq!(file.len(), 282);
    assert_eq!(
        topology_counts(&file),
        [
            ("BODY", 1),
            ("SHELL", 4),
            ("REGION", 3),
            ("FACE", 8),
            ("LOOP", 10),
            ("FIN", 16),
            ("EDGE", 8),
            ("VERTEX", 6),
        ]
    );
    assert_eq!(
        unresolved(&file),
        owned(&[("ATTRIB_DEF", "next"), ("ATTRIB_DEF", "next")])
    );
}

#[test]
fn solidworks_neutral_binary_file_reads_with_its_topology() {
    let file = parse(&golf_test_data::BLOCK_X_B);
    assert_eq!(file.issues, Vec::new());
    assert_eq!(file.header.encoding, Encoding::NeutralBinary);
    assert_eq!(file.header.schema, "SCH_3601228_36001_13006");
    assert_eq!(file.header.modeller_version, Some(3601228));
    assert_eq!(file.len(), 158);
    // A box: six planes, twelve lines, eight points.
    assert_eq!(
        topology_counts(&file),
        [
            ("BODY", 1),
            ("SHELL", 2),
            ("REGION", 2),
            ("FACE", 6),
            ("LOOP", 6),
            ("FIN", 24),
            ("EDGE", 12),
            ("VERTEX", 8),
        ]
    );
    let mut expected = vec![("BODY", "next")];
    expected.extend([("ATTRIB_DEF", "next"); 9]);
    assert_eq!(unresolved(&file), owned(&expected));
}
