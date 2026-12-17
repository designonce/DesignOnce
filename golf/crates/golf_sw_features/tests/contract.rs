/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md, on archives written here and on one real part.

use golf_sw_features::Certainty;
use golf_sw_features::ClassSource;
use golf_sw_features::Document;
use golf_sw_features::ParameterKind;
use golf_sw_features::Record;
use golf_sw_features::StreamName;
use golf_sw_features::StreamRead;
use golf_sw_features::ThreadEnd;
use golf_sw_features::archive::ClassTable;
use golf_sw_features::archive::ReadError;
use golf_sw_features::archive::Reader;
use golf_sw_features::archive::ScanRules;
use golf_sw_features::archive::TagKind;
use golf_sw_features::archive::read_cstring;
use golf_sw_features::archive::scan;
use golf_sw_features::check;
use golf_sw_features::from_extracted;
use golf_sw_features::read;
use golf_sw_features::to_json;
use golf_xt_extract::Extracted;
use golf_xt_extract::Format;
use golf_xt_extract::PartChoice;
use golf_xt_extract::PartSource;
use golf_xt_extract::Section;
use golf_xt_extract::SectionEncoding;
use golf_xt_extract::SectionKind;

// --- Writers for test archives ----------------------------------------------

fn new_class(out: &mut Vec<u8>, name: &str) {
    out.extend([0xFF, 0xFF, 0x01, 0x00]);
    out.extend((name.len() as u16).to_le_bytes());
    out.extend(name.as_bytes());
}

fn old_class(out: &mut Vec<u8>, index: u16) {
    out.extend((0x8000 | index).to_le_bytes());
}

fn cstring(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.extend([0xFF, 0xFE, 0xFF, units.len() as u8]);
    units.iter().for_each(|u| out.extend(u.to_le_bytes()));
}

/// A name object's string and the named-object header: seven zero bytes, the
/// flag byte, the id, and the u32 after it.
fn name(out: &mut Vec<u8>, name_class: u16, text: &str, id: i32) {
    old_class(out, name_class);
    cstring(out, text);
    out.extend([0; 7]);
    out.push(0x40);
    out.extend(id.to_le_bytes());
    out.extend([0; 4]);
}

/// A sketch entity record: the id, the 64-byte head (common block, state at
/// +29, selector at +37, 1.0 at +48 with no eight zero bytes after it, as in
/// files before 11000), then `tail`.
fn entity(out: &mut Vec<u8>, id: i32, tail: &[u8]) {
    out.extend(id.to_le_bytes());
    let mut head = vec![0xFF, 0xFF, 0x1F, 0x00, 0x03];
    head.extend([0xFF; 8]);
    head.extend([0x00, 0x00, 0x80, 0xBF]);
    head.resize(48, 0);
    head[29] = 1;
    head[37] = 4;
    head.extend(1.0f64.to_le_bytes());
    out.extend(head);
    out.extend(tail);
}

fn point_tail(x: f64, y: f64) -> Vec<u8> {
    let mut t = 0x1Eu16.to_le_bytes().to_vec();
    t.extend(x.to_le_bytes());
    t.extend(y.to_le_bytes());
    t.extend([0, 0, 0, 0]);
    t
}

fn line_tail(start: u16, end: u16) -> Vec<u8> {
    let mut t = start.to_le_bytes().to_vec();
    t.extend(end.to_le_bytes());
    t.extend(1u32.to_le_bytes());
    t.extend((-1.0f64).to_le_bytes());
    t.extend([0, 0, 0, 0]);
    t
}

/// An arc's tail; `kind` is 1 for counterclockwise and 0xFFFF for clockwise, and the u16 after it
/// is 0.
fn arc_tail(start: u16, end: u16, kind: u16, center: u16) -> Vec<u8> {
    let mut t = start.to_le_bytes().to_vec();
    t.extend(end.to_le_bytes());
    t.extend(1u32.to_le_bytes());
    t.extend((-1.0f64).to_le_bytes());
    t.extend(kind.to_le_bytes());
    t.extend(0u16.to_le_bytes());
    t.extend(center.to_le_bytes());
    (0..4).for_each(|_| t.extend((-2i32).to_le_bytes()));
    t
}

/// `Contents/Config-0`: `moPart_c` (1, object 2), a hidden entry (3) since no
/// `moHeader_c` follows, `moNodeName_c` (4, object 5).
fn config_stream() -> Vec<u8> {
    let mut c = Vec::new();
    new_class(&mut c, "moPart_c");
    c.extend([0x10, 0x27, 0, 0]);
    new_class(&mut c, "moNodeName_c");
    cstring(&mut c, "part");
    c.extend([0; 12]);
    c
}

/// `Config-0-ResolvedFeatures` continuing that map at index 6.
fn features_stream() -> Vec<u8> {
    let mut r = 6u32.to_le_bytes().to_vec();
    r.extend(2u16.to_le_bytes());
    // moProfileFeature_c 6, object 7, name 8
    new_class(&mut r, "moProfileFeature_c");
    name(&mut r, 4, "Sketch1", 23);
    // sgSketch 9, object 10: three points, a line and a circle
    new_class(&mut r, "sgSketch");
    r.extend(3u32.to_le_bytes());
    r.extend([0; 6]);
    entity(&mut r, 1, &point_tail(0.0, 0.0));
    entity(&mut r, 2, &point_tail(0.05, 0.0));
    entity(&mut r, 3, &point_tail(0.05, 0.02));
    r.extend(0u32.to_le_bytes());
    entity(&mut r, 4, &line_tail(0, 1));
    entity(&mut r, 5, &arc_tail(2, 2, 0xFFFF, 1));
    // moExtrusion_c 11, object 12, name 13; one input: the sketch, object 7
    new_class(&mut r, "moExtrusion_c");
    name(&mut r, 4, "Boss-Extrude1", 33);
    r.extend([0, 0, 0, 0, 0, 0]);
    r.extend(1u16.to_le_bytes());
    r.extend(7u16.to_le_bytes());
    r.extend([0; 12]);
    // moLengthParameter_c 14, object 15, name 16
    new_class(&mut r, "moLengthParameter_c");
    name(&mut r, 4, "D1", -1);
    r.truncate(r.len() - 4);
    r.extend([0; 6]);
    r.extend(0.003175f64.to_le_bytes());
    r.extend([0; 8]);
    r
}

const KEYWORDS: &str = "\u{1}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<Keywords id=\"1\" Name=\"t\"><Configuration id=\"0\" Name=\"Default\" Type=\"ConfigurationManager\"/>\
<Sketch id=\"23\" Name=\"Sketch1\"><Dimension Name=\"D1\">50</Dimension></Sketch>\
<Extrusion id=\"33\" Name=\"Boss-Extrude1\" Type=\"Boss-Extrude\"><Dimension Name=\"D1\">3.175</Dimension></Extrusion>\
<Feature id=\"7\" Name=\"A &amp; B\" Type=\"Design Binder\"/></Keywords>";

fn section(name: &str, kind: SectionKind, data: Vec<u8>) -> Section {
    Section {
        name: name.to_string(),
        kind,
        configuration: Some(0),
        encoding: SectionEncoding::Deflate,
        offset: None,
        stored_size: data.len() as u64,
        size: data.len() as u64,
        data: Some(data),
    }
}

fn extracted(config: Vec<u8>, features: Vec<u8>) -> Extracted {
    // The part's fields above are not those of any release, so only the scanner reads them.
    extracted_as(config, features, None)
}

fn extracted_as(config: Vec<u8>, features: Vec<u8>, document_version: Option<u32>) -> Extracted {
    Extracted {
        format: Format::SolidWorks2015,
        sections: vec![
            section("Contents/Config-0", SectionKind::Configuration, config),
            section(
                "Contents/Config-0-ResolvedFeatures",
                SectionKind::ResolvedFeatures,
                features,
            ),
            section(
                "swXmlContents/KeyWords",
                SectionKind::FeatureList,
                KEYWORDS.as_bytes().to_vec(),
            ),
        ],
        streams: Vec::new(),
        configurations: Vec::new(),
        document_version,
        issues: Vec::new(),
        // What `extract` chooses for a file with no XT stream and no configuration.
        part: PartChoice {
            source: PartSource::NoPart,
            configuration: None,
            configuration_basis: None,
            streams: Vec::new(),
            candidates: Vec::new(),
        },
    }
}

fn record<'a>(doc: &'a Document, name: &str) -> &'a Record {
    doc.trees[0]
        .records
        .iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no record named {name}"))
}

// --- Archive encoding -------------------------------------------------------

#[test]
fn cstrings_read_their_three_length_forms() {
    let mut short = Vec::new();
    cstring(&mut short, "ab");
    assert_eq!(read_cstring(&short, 0), Some(("ab".to_string(), 8)));
    let mut long = vec![0xFF, 0xFE, 0xFF, 0xFF, 0x01, 0x00];
    long.extend(u16::from(b'x').to_le_bytes());
    assert_eq!(read_cstring(&long, 0), Some(("x".to_string(), 8)));
    assert_eq!(read_cstring(&long[..7], 0), None);
    assert_eq!(
        read_cstring(
            &[0xFF, 0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F],
            0
        ),
        None
    );
}

#[test]
fn the_map_counts_classes_and_objects_together() {
    let mut data = Vec::new();
    new_class(&mut data, "moA_c"); // 1, object 2
    data.extend([0, 0]);
    new_class(&mut data, "moB_c"); // 3, object 4
    old_class(&mut data, 1); // object 5
    old_class(&mut data, 2); // an object index: not a tag
    let mut table = ClassTable::new();
    let s = scan(&data, &mut table, &ScanRules::default());
    let kinds: Vec<(TagKind, u32, u32)> = s
        .objects
        .iter()
        .map(|o| (o.kind, o.class, o.index))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (TagKind::NewClass, 1, 2),
            (TagKind::NewClass, 3, 4),
            (TagKind::OldClass, 1, 5)
        ]
    );
    assert_eq!(s.end_count, 5);
    assert_eq!(table.class_name(3), Some("moB_c"));
}

#[test]
fn a_tag_inside_a_double_is_not_counted() {
    let mut table = ClassTable::new();
    table.set_class(0x13F, "moX_c");
    // 0.001 ends in 0x3f; with 0x81 after it the u16 reads 0x813f.
    let mut data = 0.001f64.to_le_bytes().to_vec();
    data.push(0x81);
    // The same u16 after zero bytes is a tag.
    data.extend([0; 7]);
    data.extend([0x3F, 0x81]);
    let s = scan(&data, &mut table, &ScanRules::default());
    let at: Vec<usize> = s.objects.iter().map(|o| o.offset).collect();
    assert_eq!(at, vec![16]);
    assert_eq!(s.rejected, 1);
}

#[test]
fn feature_records_are_read_from_both_streams() {
    let doc = from_extracted(&extracted(config_stream(), features_stream()));
    let tree = &doc.trees[0];
    assert_eq!(tree.archive.configuration_count, 5);
    assert_eq!(tree.archive.features_first_index, Some(6));
    assert_eq!(tree.archive.count_confirmed, Some(true));
    assert_eq!(tree.archive.name_class, Some(4));
    let names: Vec<(&str, Option<i32>, Option<&str>)> = tree
        .records
        .iter()
        .map(|r| (r.name.as_str(), r.id, r.class_name.as_deref()))
        .collect();
    assert_eq!(
        names,
        vec![
            ("Sketch1", Some(23), Some("moProfileFeature_c")),
            ("Boss-Extrude1", Some(33), Some("moExtrusion_c")),
            ("D1", None, Some("moLengthParameter_c")),
        ]
    );
    let sketch = record(&doc, "Sketch1");
    assert_eq!(
        (sketch.object_index, sketch.class_source),
        (7, ClassSource::NewTag)
    );
    assert_eq!(sketch.stream, StreamName::ResolvedFeatures);
}

#[test]
fn parameters_sketches_and_inputs_decode() {
    let doc = from_extracted(&extracted(config_stream(), features_stream()));
    let d1 = record(&doc, "D1");
    let p = d1.parameter.as_ref().expect("D1 is a length parameter");
    assert_eq!((p.kind.clone(), p.value), (ParameterKind::Length, 0.003175));
    assert_eq!(d1.owner, Some(1));
    let s = record(&doc, "Sketch1")
        .sketch
        .as_ref()
        .expect("Sketch1 holds entity records");
    let points: Vec<(i32, f64, f64)> = s.points.iter().map(|p| (p.id, p.x, p.y)).collect();
    assert_eq!(points, vec![(1, 0.0, 0.0), (2, 0.05, 0.0), (3, 0.05, 0.02)]);
    let lines: Vec<(i32, usize, usize, bool, bool)> = s
        .lines
        .iter()
        .map(|l| (l.id, l.start, l.end, l.construction, l.in_profile))
        .collect();
    assert_eq!(lines, vec![(4, 0, 1, false, true)]);
    let arcs: Vec<(i32, usize, usize, usize, i32)> = s
        .arcs
        .iter()
        .map(|a| (a.id, a.start, a.end, a.center, a.sense))
        .collect();
    assert_eq!(arcs, vec![(5, 2, 2, 1, -1)]);
    assert_eq!(s.line_lengths(), vec![0.05]);
    assert_eq!(s.arc_radii(), vec![0.02]);
    let extrude = record(&doc, "Boss-Extrude1");
    assert_eq!(extrude.inputs, vec![7]);
    assert_eq!(extrude.profile, vec![0]);
    assert_eq!(
        (extrude.profile_source, extrude.profile_from_inputs),
        (Some(Certainty::Likely), true)
    );
}

#[test]
fn keywords_join_and_dimensions_match() {
    let doc = from_extracted(&extracted(config_stream(), features_stream()));
    let kw = doc
        .keywords
        .as_ref()
        .expect("KeyWords is XML after one byte");
    assert_eq!(kw.features.len(), 3);
    assert_eq!(kw.features[2].name, "A & B");
    assert_eq!(kw.configurations[0].name, "Default");
    assert_eq!(record(&doc, "Boss-Extrude1").keyword, Some(1));
    let c = check(&doc);
    assert_eq!((c.keyword_features, c.keyword_features_found), (3, 2));
    // The sketch's D1 (50) has no parameter here; the extrude's has.
    assert_eq!((c.dimensions, c.dimensions_matched), (2, 1));
    assert_eq!(c.length_unit, Some("mm"));
    // Arcs count without a partition to check them against.
    assert_eq!((c.sketch_lines, c.sketch_arcs), (1, 1));
}

#[test]
fn damaged_archives_never_panic() {
    let config = config_stream();
    let features = features_stream();
    for cut in 0..features.len() {
        let input = extracted(config.clone(), features[..cut].to_vec());
        let _ = golf_sw_features::operation_listing(&input);
        let doc = from_extracted(&input);
        let _ = to_json(&doc);
    }
    for at in 0..features.len() {
        let mut bad = features.clone();
        bad[at] ^= 0xA5;
        let input = extracted(config.clone(), bad);
        let _ = golf_sw_features::operation_listing(&input);
        let doc = from_extracted(&input);
        let _ = check(&doc);
    }
}

// --- Exact reading ----------------------------------------------------------

/// The fields a feature writes after its name, as document version 11000 writes them, with no
/// children.
fn feature_fields(out: &mut Vec<u8>, name_text: &str, id: i32) {
    cstring(out, name_text);
    out.extend([0; 7]);
    out.push(0x40);
    out.extend(id.to_le_bytes());
    out.extend([0; 4]);
    cstring(out, "");
    out.extend([0; 6]);
    out.extend(0u16.to_le_bytes());
    out.extend([0; 8]);
    out.extend([0; 4]);
    out.extend(0x65u32.to_le_bytes());
    out.extend([0; 4]);
    out.push(0);
    out.extend(11000u32.to_le_bytes());
    out.extend([0; 4]);
    out.extend(11000u32.to_le_bytes());
    out.extend([0; 12]);
    out.extend([0; 2]);
    cstring(out, "");
    out.push(0);
    out.extend(0xFFFF_0000u32.to_le_bytes());
    out.push(0);
    out.extend([0xFF; 8]);
    out.extend((-1.0f32).to_le_bytes());
    out.extend([0; 24]);
    out.extend(u32::MAX.to_le_bytes());
    out.extend([0; 8]);
    out.extend([0; 2]);
    out.extend([0; 4]);
    out.extend(1u32.to_le_bytes());
}

/// `Contents/Config-0` as document version 11000 writes it: `moPart_c` (1, object 2), the map
/// entry of the header kept in `ModelHeader` (3), the name `moNodeName_c` (4, object 5), and no
/// visual properties.
fn described_config() -> Vec<u8> {
    let mut c = Vec::new();
    new_class(&mut c, "moPart_c");
    c.extend(0x2EE0u32.to_le_bytes());
    c.extend([0; 8]);
    new_class(&mut c, "moNodeName_c");
    cstring(&mut c, "Part1");
    c.extend([0; 7]);
    c.push(0x40);
    c.extend(0i32.to_le_bytes());
    c.extend([0; 4]);
    cstring(&mut c, "");
    c.extend([0; 4]);
    c.extend([0, 0]);
    c
}

/// `Config-0-ResolvedFeatures` continuing that map: the comments folder by its new-class tag (6,
/// object 7, name 8), and an equations folder of the same fields by its old-class tag (object 9,
/// name 10). `top` is the top-level count.
fn described_features(top: u16) -> Vec<u8> {
    let mut r = 6u32.to_le_bytes().to_vec();
    r.extend(top.to_le_bytes());
    new_class(&mut r, "moCommentsFolder_c");
    old_class(&mut r, 4);
    feature_fields(&mut r, "Comments", 8);
    r.extend([0; 8]);
    old_class(&mut r, 6);
    old_class(&mut r, 4);
    feature_fields(&mut r, "Notes", 9);
    r.extend(1u32.to_le_bytes());
    r.extend([0; 4]);
    r
}

#[test]
fn an_embedded_header_reads_shared_names_and_the_optional_list() {
    let mut c = Vec::new();
    new_class(&mut c, "moPart_c");
    c.extend(9000u32.to_le_bytes());
    new_class(&mut c, "moHeader_c");
    c.extend([0; 14]);
    new_class(&mut c, "moExtObjectList_c");
    c.extend(1u16.to_le_bytes());
    new_class(&mut c, "moExtObject_c");
    new_class(&mut c, "moCStringHandle_c");
    cstring(&mut c, "Part1.sldprt");
    old_class(&mut c, 9);
    cstring(&mut c, "Part1");
    c.extend([0; 7]);
    cstring(&mut c, "");
    c.extend([0; 17]);
    cstring(&mut c, "Default");
    c.extend([0; 12]);
    c.extend(42u32.to_le_bytes());
    old_class(&mut c, 7);
    c.extend(10u16.to_le_bytes());
    c.extend(11u16.to_le_bytes());
    c.extend([0; 7]);
    cstring(&mut c, "");
    c.extend([0; 17]);
    cstring(&mut c, "");
    c.extend([0; 12 + 42]);
    new_class(&mut c, "suObList");
    c.extend(0u16.to_le_bytes());
    c.extend([0; 8]);
    c.extend(1u32.to_le_bytes());
    c.extend([0; 80 + 8]);
    new_class(&mut c, "moNodeName_c");
    cstring(&mut c, "Part1");
    c.extend([0; 16 + 4 + 2]);
    let mut f = 17u32.to_le_bytes().to_vec();
    f.extend(1u16.to_le_bytes());
    new_class(&mut f, "su_CStringArray");
    f.extend(0u16.to_le_bytes());
    let doc = from_extracted(&extracted_as(c, f, Some(9000)));
    let a = &doc.trees[0].archive;
    assert_eq!(a.name_class, Some(15));
    assert_eq!(a.count_confirmed, Some(true));
    assert!(a.configuration_read.as_ref().is_some_and(|r| r.to_end));
}

#[test]
fn visual_properties_read_the_optional_image_and_render_material() {
    let mut b = 0x332211u32.to_le_bytes().to_vec();
    b.extend([0; 8]);
    cstring(&mut b, "");
    cstring(&mut b, "Steel");
    b.extend([0; 48]);
    b.extend(1u32.to_le_bytes());
    b.extend([0; 104]);
    cstring(&mut b, "metal.jpg");
    b.extend([0; 22 + 20]);
    cstring(&mut b, "");
    b.extend(1u32.to_le_bytes());
    b.extend([0; 12]);
    cstring(&mut b, "polishedsteel");
    b.push(3);
    b.extend(0x332211u32.to_le_bytes());
    b.extend([0; 76]);
    cstring(&mut b, "steel.p2m");
    b.extend([0; 12]);
    cstring(&mut b, "");
    b.extend([0; 76]);
    cstring(&mut b, "");
    b.extend([0; 8]);
    cstring(&mut b, "");
    b.extend([0; 8]);
    cstring(&mut b, "");
    b.extend([0; 20]);
    let mut r = Reader::new(
        &b,
        0,
        11000,
        ClassTable::new(),
        golf_sw_features::classes::describe,
    );
    let visual =
        golf_sw_features::classes::VisualProperties::read(&mut r).expect("valid appearance");
    assert!(r.at_end());
    assert_eq!(visual.texture.expect("texture map").path, "metal.jpg");
    let material = visual.render_material.expect("render material");
    assert_eq!(material.colour, visual.colour);
    assert_eq!(material.path.as_deref(), Some("steel.p2m"));
}

#[test]
fn described_streams_read_to_their_ends_and_the_count_carries_over() {
    let doc = from_extracted(&extracted_as(
        described_config(),
        described_features(2),
        Some(11000),
    ));
    let a = &doc.trees[0].archive;
    let ends = |r: Option<&StreamRead>| r.map(|r| (r.to_end, r.error.clone(), r.objects));
    assert_eq!(ends(a.configuration_read.as_ref()), Some((true, None, 2)));
    assert_eq!(ends(a.features_read.as_ref()), Some((true, None, 4)));
    assert_eq!(
        (
            a.configuration_count,
            a.features_first_index,
            a.count_confirmed
        ),
        (5, Some(6), Some(true))
    );
    let records = doc.trees[0]
        .records
        .iter()
        .map(|r| {
            (
                r.name.as_str(),
                r.id,
                r.class_name.as_deref(),
                r.class_source,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        records,
        [
            (
                "Comments",
                Some(8),
                Some("moCommentsFolder_c"),
                ClassSource::NewTag
            ),
            (
                "Notes",
                Some(9),
                Some("moCommentsFolder_c"),
                ClassSource::Read
            ),
        ]
    );
}

#[test]
fn a_partial_sketch_keeps_its_point_handles_and_stops_at_the_curve_count() {
    let mut f = 6_u32.to_le_bytes().to_vec();
    f.extend(1_u16.to_le_bytes());
    new_class(&mut f, "moProfileFeature_c");
    old_class(&mut f, 4);
    feature_fields(&mut f, "Sketch1", 42);
    f.extend([0; 14]);
    new_class(&mut f, "sgSketch");
    f.extend(1_u32.to_le_bytes());
    // Three shorts, the point including its extension, then two options.
    f.extend([0; 6 + 86 + 4]);
    new_class(&mut f, "sgLineHandle");
    f.extend([0; 10]);
    f.extend([0; 2 + 42]);
    let curves = f.len();
    f.extend(1_u32.to_le_bytes());
    let doc = from_extracted(&extracted_as(described_config(), f, Some(11000)));
    let read = doc.trees[0]
        .archive
        .features_read
        .as_ref()
        .expect("features");
    assert_eq!(read.stopped_at, curves);
    assert_eq!(read.stopped_class.as_deref(), Some("sgSketch"));
    assert_eq!(read.objects, 4);
    assert!(matches!(read.error, Some(ReadError::Incomplete { .. })));
    assert!(!read.to_end);
}

#[test]
fn a_pointer_to_no_object_stops_the_reader_and_the_scanner_reads_on() {
    // Three top-level objects; the third is a pointer to entry 3, which `Config-0` gave out
    // without an object, then to entry 11, which no stream gave out.
    let mut features = described_features(4);
    features.extend(3u16.to_le_bytes());
    let at = features.len();
    features.extend(11u16.to_le_bytes());
    let doc = from_extracted(&extracted_as(described_config(), features, Some(11000)));
    let read = doc.trees[0]
        .archive
        .features_read
        .as_ref()
        .expect("the stream is read");
    assert_eq!(
        (read.to_end, read.stopped_at, read.stopped_class.as_deref()),
        (false, at, None)
    );
    assert_eq!(
        read.error,
        Some(ReadError::Pointer {
            offset: at,
            index: 11
        })
    );
    assert_eq!(doc.trees[0].records.len(), 2);
}

#[test]
fn an_undescribed_class_stops_the_reader_at_its_first_field() {
    let mut features = described_features(3);
    new_class(&mut features, "moExtrusion_c");
    let body = features.len();
    name(&mut features, 4, "Boss-Extrude1", 33);
    features.extend([0; 16]);
    let doc = from_extracted(&extracted_as(described_config(), features, Some(11000)));
    let tree = &doc.trees[0];
    let read = tree
        .archive
        .features_read
        .as_ref()
        .expect("the stream is read");
    assert_eq!(
        (read.stopped_at, read.stopped_class.as_deref(), read.objects),
        (body, Some("moExtrusion_c"), 5)
    );
    // The scanner finds the extrusion's name from there.
    let extrusion = record(&doc, "Boss-Extrude1");
    assert_eq!(
        (extrusion.id, extrusion.class_source),
        (Some(33), ClassSource::NewTag)
    );
}

#[test]
fn history_and_annotations_follow_their_component_and_folder_pointers() {
    let mut f = 6u32.to_le_bytes().to_vec();
    f.extend(2u16.to_le_bytes());
    new_class(&mut f, "moHistoryFolder_c");
    old_class(&mut f, 4);
    feature_fields(&mut f, "History", 1);
    f.extend([0; 8]);
    f.extend(1u16.to_le_bytes());
    new_class(&mut f, "moHistoryFeatItemData_c");
    f.extend([0; 18]);
    cstring(&mut f, "");
    new_class(&mut f, "moCompFeature_c");
    new_class(&mut f, "moUnitComponent_c");
    f.extend(2u16.to_le_bytes());
    f.push(0);
    f.extend([0; 40]);
    f.extend([0xff; 16]);
    f.extend([0; 8]);
    f.extend(2u32.to_le_bytes());
    f.extend(1234u32.to_le_bytes());

    new_class(&mut f, "moDetailCabinet_c"); // class 15, object 16
    old_class(&mut f, 4);
    feature_fields(&mut f, "Annotations", 2);
    f.extend(0u32.to_le_bytes());
    f.extend(1u16.to_le_bytes());
    f.extend(12u16.to_le_bytes()); // The history item's component feature.
    f.extend(1.0f64.to_le_bytes());
    f.extend(2.0f64.to_le_bytes());
    f.extend([0; 6]);
    let doc = from_extracted(&extracted_as(described_config(), f, Some(11000)));
    let tree = &doc.trees[0];
    let read = tree.archive.features_read.as_ref().expect("feature stream");
    assert!(read.to_end, "{read:?}");
    assert_eq!(read.objects, 7);
    assert_eq!(record(&doc, "Annotations").object_index, 16);
}

#[test]
fn folders_read_the_objects_they_point_to() {
    // A selection-set folder with one set, and a solid-body folder with cut-list sort options:
    // each points to an object of a class without a description, where the reader stops.
    for (folder, list, pointed) in [
        (
            "moSelectionSetFolder_c",
            &1u16.to_le_bytes()[..],
            "moSelectionSetData_c",
        ),
        (
            "moSolidBodyFolder_c",
            &[0; 10][..],
            "moCutListSortOptions_c",
        ),
    ] {
        let mut features = 6u32.to_le_bytes().to_vec();
        features.extend(1u16.to_le_bytes());
        new_class(&mut features, folder);
        old_class(&mut features, 4);
        feature_fields(&mut features, "Folder", 8);
        features.extend([0; 8]);
        features.extend(list);
        new_class(&mut features, pointed);
        let body = features.len();
        features.extend([0; 8]);
        let doc = from_extracted(&extracted_as(described_config(), features, Some(11000)));
        let read = doc.trees[0]
            .archive
            .features_read
            .as_ref()
            .expect("the stream is read");
        assert_eq!(
            (read.stopped_at, read.stopped_class.as_deref(), read.objects),
            (body, Some(pointed), 3),
            "{folder}"
        );
    }
}

#[test]
fn big_tags_name_classes_and_objects_past_index_0x7ffe() {
    // A map of 0x8000 entries; then a new class (0x8001, object 0x8002), its second object by a
    // big class tag (0x8003), and a pointer to the first by a big object tag.
    let mut table = ClassTable::new();
    table.set_class(0x8000, "moFiller_c");
    let mut data = Vec::new();
    new_class(&mut data, "moX_c");
    data.extend([0; 4]);
    data.extend([0xFF, 0x7F]);
    data.extend((0x8000_0000u32 | 0x8001).to_le_bytes());
    data.extend([0; 4]);
    data.extend([0xFF, 0x7F]);
    data.extend(0x8002u32.to_le_bytes());
    let s = scan(&data, &mut table, &ScanRules::default());
    let objects = s
        .objects
        .iter()
        .map(|o| (o.offset, o.kind, o.class, o.index))
        .collect::<Vec<_>>();
    assert_eq!(
        objects,
        [
            (0, TagKind::NewClass, 0x8001, 0x8002),
            (15, TagKind::OldClass, 0x8001, 0x8003)
        ]
    );
    assert_eq!(s.end_count, 0x8003);
}

// --- The real part ----------------------------------------------------------

fn polycarb() -> Document {
    let bytes = golf_test_data::NIST_MTC_CRADA_POLYCARB_WINDOW_SLDPRT.bytes();
    read(&bytes).expect("the NIST part is a SolidWorks 2016 file")
}

#[test]
fn polycarb_window_tree() {
    let doc = polycarb();
    assert_eq!(
        (doc.document_version, doc.release),
        (Some(9000), Some(2016))
    );
    let tree = &doc.trees[0];
    assert!(tree.active);
    assert_eq!(tree.archive.count_confirmed, Some(true));
    assert_eq!(tree.archive.features_first_index, Some(605));
    let features: Vec<(i32, &str)> = tree
        .records
        .iter()
        .filter(|r| r.stream == StreamName::ResolvedFeatures)
        .filter_map(|r| Some((r.id?, r.name.as_str())))
        .skip(15)
        .collect();
    assert_eq!(
        features,
        vec![
            (2, "Top Plane"),
            (3, "Right Plane"),
            (4, "Front Plane"),
            (5, "Origin"),
            (23, "Sketch1"),
            (33, "Window, Polycarbonate"),
            (40, "10X, Clearance Hole, M4"),
            (38, "Sketch2"),
            (39, "Sketch3"),
        ]
    );
}

#[test]
fn polycarb_window_sketch_and_extrusion() {
    let doc = polycarb();
    let sketch = record(&doc, "Sketch1");
    let s = sketch.sketch.as_ref().expect("Sketch1 is decoded");
    let ends: Vec<Segment> = s
        .lines
        .iter()
        .filter(|l| l.in_profile)
        .map(|l| {
            (
                l.id,
                (s.points[l.start].x, s.points[l.start].y),
                (s.points[l.end].x, s.points[l.end].y),
            )
        })
        .map(|(id, a, b)| (id, (round(a.0), round(a.1)), (round(b.0), round(b.1))))
        .collect();
    assert_eq!(
        ends,
        vec![
            (1, (0.0, 0.0), (81.0, 0.0)),
            (2, (0.0, 0.0), (0.0, 68.2)),
            (3, (0.0, 68.2), (81.0, 68.2)),
            (4, (81.0, 0.0), (81.0, 68.2)),
        ]
    );
    let extrude = record(&doc, "Window, Polycarbonate");
    assert_eq!(extrude.class_name.as_deref(), Some("moExtrusion_c"));
    let names: Vec<&str> = extrude
        .profile
        .iter()
        .map(|&p| doc.trees[0].records[p].name.as_str())
        .collect();
    assert_eq!(names, vec!["Sketch1"]);
    let depth = doc.trees[0]
        .records
        .iter()
        .find(|r| {
            r.name == "D1"
                && r.owner
                    .is_some_and(|o| doc.trees[0].records[o].id == Some(33))
        })
        .and_then(|r| r.parameter.as_ref())
        .map(|p| p.value);
    assert_eq!(depth, Some(0.003175));
    let swept: Vec<i32> = extrude
        .face_refs
        .iter()
        .take(5)
        .flat_map(|f| f.parts.iter().map(|p| p.entity))
        .collect();
    assert_eq!(swept, vec![0, 4, 1, 3, 2]);
}

/// A line's id and end points.
type Segment = (i32, (f64, f64), (f64, f64));

/// Millimetres to 0.1 µm, for comparing decoded coordinates.
fn round(metres: f64) -> f64 {
    (metres * 1e7).round() / 1e4
}

#[test]
fn polycarb_window_checks() {
    let c = check(&polycarb());
    // Id 17, the exploded-views container, has no object in the tree.
    assert_eq!((c.keyword_features, c.keyword_features_found), (30, 29));
    assert_eq!(
        (
            c.dimensions,
            c.dimensions_matched,
            c.dimensions_matched_anywhere
        ),
        (12, 5, 12)
    );
    assert_eq!(c.length_unit, Some("mm"));
    // Four window edges and six lines of the Hole Wizard section.
    assert_eq!((c.sketch_lines_checked, c.sketch_lines_on_edges), (10, 6));
    assert_eq!(
        (
            c.partition_faces,
            c.faces_with_face_id,
            c.faces_face_id_known_feature
        ),
        (16, 16, 16)
    );
}

#[test]
fn the_component_tree_uses_the_saved_model_and_keeps_occurrence_data() {
    let mut input = extracted(Vec::new(), Vec::new());
    input.sections.push(section(
        "swXmlContents/COMPINSTANCETREE",
        SectionKind::Xml,
        br#"<swSolidWorks>
          <swHeader>
            <swFile id="a" swDocType="ASSEMBLY" swPath="branch.sldasm"/>
            <swFile id="p" swDocType="PART" swPath="C:\old\pin.sldprt"/>
          </swHeader>
          <swModelList>
            <swModel id="empty"/>
            <swModel id="root">
              <swReference swName="branch" swModelRef="branch"/>
            </swModel>
            <swModel id="branch" swFileRef="a">
              <swReference swName="pin" swReferenceNumber="2" swModelRef="pin"
                swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0.02 0 0 1"
                swHidden="YES" swExcludeFromBOM="YES"/>
              <swReference swName="pin" swReferenceNumber="3" swModelRef="pin"
                swSuppressed="YES" swTransform="NaN"/>
              <swReference swName="cycle" swModelRef="branch"/>
            </swModel>
            <swModel id="pin" swFileRef="p" swConfigurationName="Short" swConfigurationId="5"/>
          </swModelList>
          <swConfigurationList>
            <swConfiguration swName="Empty" swID="11" swModelRef="empty"/>
            <swConfiguration swName="Built" swID="12" swModelRef="root" swMostRecentConfiguration="YES"/>
          </swConfigurationList>
        </swSolidWorks>"#.to_vec(),
    ));
    let saved = golf_sw_features::read_assembly(&input, None).expect("a saved tree");
    assert_eq!(saved.configuration.as_deref(), Some("Built"));
    assert_eq!(saved.components.len(), 4);
    assert!(saved.truncated);
    let pin = &saved.components[1];
    assert_eq!(pin.instance, "pin-2");
    assert_eq!(pin.path, r"C:\old\pin.sldprt");
    assert_eq!(pin.parent, Some(0));
    assert_eq!(pin.configuration_name.as_deref(), Some("Short"));
    assert_eq!(pin.configuration_id, Some(5));
    assert!(pin.hidden && pin.exclude_from_bom && !pin.suppressed);
    assert_eq!(
        pin.transform.expect("the pin is placed")[12..15],
        [0.02, 0.0, 0.0]
    );
    assert!(saved.components[2].suppressed && saved.components[2].invalid_transform);
    assert!(!saved.components[0].invalid_transform && saved.components[0].transform.is_none());

    let named = golf_sw_features::read_assembly(&input, Some("empty")).expect("a named tree");
    assert_eq!(named.configuration.as_deref(), Some("Empty"));
    assert!(named.components.is_empty());
    assert_eq!(
        golf_sw_features::read_assembly_for_configuration(&input, None, Some(11)),
        Some((named, false))
    );
    assert_eq!(
        golf_sw_features::read_assembly_for_configuration(&input, None, Some(13)),
        Some((saved, true))
    );
}

/// A display state keyed `key` that gives the part a colour (`0x00BBGGRR` 0x00204080).
fn visual_states(key: &str) -> Vec<u8> {
    let mut out = Vec::new();
    new_class(&mut out, "visStateKeyData_c");
    cstring(&mut out, key);
    for class in ["moCompHolder_c", "moUnitComponent_c"] {
        new_class(&mut out, class);
        out.extend([0; 8]);
    }
    new_class(&mut out, "visStateVisualPropertiesAttribute_c");
    out.extend([1, 0, 0, 0]);
    new_class(&mut out, "moVisualProperties_c");
    out.extend(0x0020_4080_u32.to_le_bytes());
    out.extend([0; 4]);
    out.extend(0x0020_4080_u32.to_le_bytes());
    cstring(&mut out, "Shaded");
    cstring(&mut out, "ABS");
    out
}

#[test]
fn the_part_colour_comes_from_the_display_state_of_the_active_configuration() {
    let configuration = |id, name: &str, active| golf_xt_extract::Configuration {
        id,
        name: Some(name.to_owned()),
        active,
    };
    let with_key = |key: &str| {
        let mut input = extracted(config_stream(), features_stream());
        input.configurations = vec![
            configuration(0, "Default", true),
            configuration(1, "Long", false),
        ];
        input.sections.push(section(
            "ThirdPtyStore/VisualStates",
            SectionKind::ThirdParty,
            visual_states(key),
        ));
        from_extracted(&input).appearances
    };
    let part = golf_sw_features::Appearance {
        target: golf_sw_features::AppearanceTarget::Part,
        colour: [0x80, 0x40, 0x20],
    };
    assert_eq!(with_key("Default_<Display State-1>"), [part]);
    assert_eq!(with_key("<Default>_Display State-1"), [part]);
    // Another configuration's state, an unknown name, and a key with no state give nothing.
    assert_eq!(with_key("Long_<Display State-1>"), []);
    assert_eq!(with_key("Other_<Display State-1>"), []);
    assert_eq!(with_key("Default_"), []);
}

// --- Hole Wizard features ---------------------------------------------------

/// Each Hole Wizard feature of the active tree: its name, standard, fastener, size, thread, the
/// designation of a tapped hole, and the names of its cosmetic threads.
type Hole = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Vec<String>,
);

fn holes(doc: &Document) -> Vec<Hole> {
    let tree = doc
        .trees
        .iter()
        .find(|t| t.active)
        .expect("a tree is active");
    tree.hole_wizards
        .iter()
        .map(|h| {
            (
                tree.records[h.record].name.clone(),
                h.standard.clone(),
                h.fastener.clone(),
                h.size.clone(),
                h.thread.clone(),
                h.designation(),
                h.cosmetic_threads
                    .iter()
                    .map(|&i| tree.records[i].name.clone())
                    .collect(),
            )
        })
        .collect()
}

fn hole(
    name: &str,
    [standard, fastener, size, thread]: [&str; 4],
    designation: Option<&str>,
    threads: &[&str],
) -> Hole {
    (
        name.to_owned(),
        standard.to_owned(),
        fastener.to_owned(),
        size.to_owned(),
        thread.to_owned(),
        designation.map(str::to_owned),
        threads.iter().map(|&t| t.to_owned()).collect(),
    )
}

#[test]
fn hole_wizard_blocks_of_inch_tapped_holes_match_their_sketch_and_cosmetic_threads() {
    let bytes = golf_test_data::NIST_CTC_05_ASME1_RD_SW1802_SLDPRT.bytes();
    let doc = read(&bytes).expect("the NIST part is a SolidWorks 2018 file");
    let tapped = ["ANSI Inch", "Tapped hole"];
    assert_eq!(
        holes(&doc),
        [
            hole(
                "3/8-16 Tapped Hole1",
                [tapped[0], tapped[1], "3/8-16", "3/8-16 UNC"],
                Some("3/8-16 UNC"),
                &[
                    "Hole Thread1",
                    "Hole Thread2",
                    "Hole Thread3",
                    "Hole Thread4"
                ],
            ),
            // A counterbore keeps the thread last chosen, and has no designation.
            hole(
                "CBORE for #00 Binding Head Machine Screw1",
                ["ANSI Inch", "Binding Head Screw", "#00", "3/8-16 UNC"],
                None,
                &[],
            ),
            hole(
                "1/2-13 Tapped Hole1",
                [tapped[0], tapped[1], "1/2-13", "1/2-13 UNC"],
                Some("1/2-13 UNC"),
                &["Hole Thread5", "Hole Thread6", "Hole Thread7"],
            ),
        ]
    );
    let threads =
        golf_sw_features::threads(&golf_xt_extract::extract(&bytes).expect("the file extracts"));
    assert_eq!(threads.standalone, []);
    let lengths = threads
        .holes
        .iter()
        .map(|t| (t.feature_id, t.designation.as_str(), t.tap_drill, t.length))
        .collect::<Vec<_>>();
    assert_eq!(
        lengths,
        [
            (
                129,
                "3/8-16 UNC",
                0.3125 * 0.0254,
                golf_sw_features::ThreadLength::Blind(0.0254)
            ),
            (
                250,
                "1/2-13 UNC",
                0.4219 * 0.0254,
                golf_sw_features::ThreadLength::Blind(0.01905)
            ),
        ]
    );
    // The tap drills are the sketches' `Tap Drill Dia.`, and the depths the `D1` of each of the
    // seven cosmetic threads.
    let c = check(&doc);
    assert_eq!(
        (
            c.hole_wizard_features,
            c.hole_wizards_read,
            c.tapped_holes,
            c.tap_drills_checked,
            c.tap_drills_matched,
            c.thread_depths_checked,
            c.thread_depths_matched,
        ),
        (3, 3, 2, 2, 2, 7, 7)
    );
}

#[test]
fn the_cosmetic_threads_of_tapped_holes_decode_and_match_their_dimensions() {
    let bytes = golf_test_data::NIST_CTC_05_ASME1_RD_SW1802_SLDPRT.bytes();
    let doc = read(&bytes).expect("the NIST part is a SolidWorks 2018 file");
    let tree = &doc.trees[0];
    let threads = tree
        .cosmetic_threads
        .iter()
        .map(|t| {
            (
                tree.records[t.record].name.as_str(),
                t.end,
                t.internal,
                t.direction,
                t.description.as_str(),
            )
        })
        .collect::<Vec<_>>();
    // 1 in and 0.75 in, as the file writes them; the second hole's threads have no text.
    let (one, three_quarters) = (ThreadEnd::Blind(0.0254), ThreadEnd::Blind(0.01905));
    let (down, across) = ([0., 0., -1.], [-1., 0., 0.]);
    let small = "3/8-16 Tapped Hole";
    assert_eq!(
        threads,
        [
            ("Hole Thread1", one, true, down, small),
            ("Hole Thread2", one, true, down, small),
            ("Hole Thread3", one, true, down, small),
            ("Hole Thread4", one, true, down, small),
            ("Hole Thread5", three_quarters, true, across, ""),
            ("Hole Thread6", three_quarters, true, across, ""),
            ("Hole Thread7", three_quarters, true, across, ""),
        ]
    );
    // Each thread's `D1` shows its length, and its `D2` its major diameter.
    let c = check(&doc);
    assert_eq!(
        (
            c.cosmetic_thread_features,
            c.cosmetic_threads_read,
            c.standalone_threads,
            c.cosmetic_thread_ends_checked,
            c.cosmetic_thread_ends_matched,
            c.cosmetic_thread_lengths_checked,
            c.cosmetic_thread_lengths_matched,
            c.cosmetic_thread_diameters_checked,
            c.cosmetic_thread_diameters_matched,
        ),
        (7, 7, 0, 7, 7, 7, 7, 7, 7)
    );
}

#[test]
fn a_metric_tapped_hole_through_the_part_has_no_thread_depth() {
    let bytes = golf_test_data::GEAR_PLATE2_SLDPRT.bytes();
    let doc = read(&bytes).expect("the NIST part is a SolidWorks 2016 file");
    assert_eq!(
        holes(&doc),
        [hole(
            "M6x1.0 Tapped Hole1",
            ["ANSI Metric", "Tapped hole", "M6x1.0", "M6x1.0"],
            Some("M6x1.0"),
            &[
                "Hole Thread1",
                "Hole Thread2",
                "Hole Thread3",
                "Hole Thread4"
            ],
        )]
    );
    let tree = &doc.trees[0];
    let wizard = &tree.hole_wizards[0];
    assert_eq!(
        wizard.dimension_names,
        ["Thru Tap Drill Dia.", "Thru Tap Drill Depth"]
    );
    assert!(wizard.has_cosmetic_thread());
    assert_eq!(wizard.tap_drill(), Some(0.005));
    assert_eq!(
        wizard.thread_length(),
        Some(golf_sw_features::ThreadLength::Through)
    );
    // Its four threads run up to the next face: the far side of the plate.
    assert_eq!(
        tree.cosmetic_threads
            .iter()
            .map(|t| (t.end, t.internal, t.length()))
            .collect::<Vec<_>>(),
        [(
            ThreadEnd::UpToNext,
            true,
            Some(golf_sw_features::ThreadLength::Through)
        ); 4]
    );
    let c = check(&doc);
    assert_eq!((c.tap_drills_checked, c.tap_drills_matched), (1, 1));
    assert_eq!(
        (
            c.cosmetic_thread_diameters_checked,
            c.cosmetic_thread_diameters_matched
        ),
        (4, 4)
    );
}

#[test]
fn a_screws_cosmetic_thread_decodes_on_its_shank_in_the_active_configuration() {
    let bytes = golf_test_data::CHC_SLDPRT.bytes();
    let doc = read(&bytes).expect("the screw is a SolidWorks 2023 file");
    let tree = doc
        .trees
        .iter()
        .find(|t| t.active)
        .expect("a tree is active");
    let configuration = doc
        .keywords
        .as_ref()
        .and_then(|k| {
            k.configurations
                .iter()
                .find(|c| c.id == Some(i64::from(tree.configuration)))
        })
        .map(|c| c.name.as_str());
    assert_eq!(
        (tree.configuration, configuration),
        (370, Some("Vis CHC M3x10"))
    );
    let [thread] = tree.cosmetic_threads.as_slice() else {
        panic!("{:?}", tree.cosmetic_threads);
    };
    // The design table sets the shank's diameter and the thread's length, not the thread's size:
    // every configuration keeps `M1.6` and a minor diameter of 1.202 mm.
    assert_eq!(
        (
            tree.records[thread.record].name.as_str(),
            thread.end,
            thread.internal,
            thread.standard.as_str(),
            thread.kind.as_str(),
            thread.size.as_str(),
            thread.description.as_str(),
            thread.designation(),
        ),
        (
            "LONGUEUR_FILETAGE",
            ThreadEnd::Blind(0.01),
            false,
            "ISO",
            "Filetages mécaniques",
            "M1.6",
            "M1.6 Filetages mécaniques",
            Some("M1.6"),
        )
    );
    // The `DIAMETRE` sketch's 3 mm, from the tip's 0.25 mm chamfer towards the head.
    assert_eq!(
        (
            round(thread.major_diameter()),
            round(thread.minor_diameter()),
            thread.start.map(round),
            thread.direction,
        ),
        (3.0, 1.202, [0.0, -9.75, 0.0], [0.0, 1.0, 0.0])
    );
    let threads =
        golf_sw_features::threads(&golf_xt_extract::extract(&bytes).expect("the file extracts"));
    assert_eq!(threads.holes, []);
    assert_eq!(
        threads
            .standalone
            .iter()
            .map(|t| (
                t.feature_id,
                t.designation.as_deref(),
                t.callout.as_str(),
                t.length
            ))
            .collect::<Vec<_>>(),
        [(
            66,
            Some("M1.6"),
            "M1.6 Filetages mécaniques (ISO)",
            Some(golf_sw_features::ThreadLength::Blind(0.01))
        )]
    );
    // `HAUTEUR_FILETAGE` shows the length (10 mm), and `D2` the minor diameter (1.2 mm).
    let c = check(&doc);
    assert_eq!(
        (
            c.cosmetic_thread_features,
            c.cosmetic_threads_read,
            c.standalone_threads,
            c.cosmetic_thread_ends_checked,
            c.cosmetic_thread_ends_matched,
            c.cosmetic_thread_lengths_checked,
            c.cosmetic_thread_lengths_matched,
            c.cosmetic_thread_diameters_checked,
            c.cosmetic_thread_diameters_matched,
        ),
        (1, 1, 1, 1, 1, 1, 1, 1, 1)
    );
}

#[test]
fn a_counted_class_that_keywords_contradicts_is_replaced_by_the_keywords_class() {
    // In the five configurations `KeyWords` lists (of 84 with streams) the count has drifted by
    // `HAUTEUR_6PANS`, an extrusion, and its tag's index lands on `moCosmeticThread_c`.
    // `LONGUEUR`, an extrusion of the same `KeyWords` element and type, has `moICE_c`'s new-class
    // tag.
    let doc =
        read(&golf_test_data::CHC_SLDPRT.bytes()).expect("the screw is a SolidWorks 2023 file");
    let classes = doc
        .trees
        .iter()
        .flat_map(|t| &t.records)
        .filter(|r| r.name == "HAUTEUR_6PANS")
        .map(|r| r.class_name.as_deref())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!((doc.trees.len(), classes), (5, [Some("moICE_c")].into()));
}

#[test]
fn old_and_projected_entities_keep_their_slots_in_a_resaved_sketch() {
    let mut bytes = features_stream();
    let marker = [0xff, 0xff, 0x1f, 0, 3];
    let offsets: Vec<_> = bytes
        .windows(marker.len())
        .enumerate()
        .filter_map(|(i, b)| (b == marker).then_some(i))
        .collect();
    bytes[offsets[0] + 2..offsets[0] + 5].copy_from_slice(&[7, 0, 1]);
    bytes[offsets[1] + 4] = 1;
    let source = offsets[3] + 35;
    let mut projection = [0x81; 120];
    projection[40..48].copy_from_slice(&1_f64.to_le_bytes());
    bytes.splice(source..source + 2, projection);
    // The projected point contains an identity scale and a reversed axis.
    let mut transform = [0; 80];
    transform[16..24].copy_from_slice(&1_f64.to_le_bytes());
    transform[32..40].copy_from_slice(&(-1_f64).to_le_bytes());
    let point = offsets[1] + 35;
    bytes.splice(point..point + 2, transform);
    let doc = from_extracted(&extracted(config_stream(), bytes));
    let sketch = record(&doc, "Sketch1")
        .sketch
        .as_ref()
        .expect("resaved sketch");
    assert_eq!(sketch.line_lengths(), [0.05]);
    assert_eq!(
        sketch.points.iter().map(|p| p.id).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(sketch.arcs[0].center, 1);
}

#[test]
fn listing_binds_profiles_before_consumers_and_keeps_unknowns_explicit() {
    let input = extracted(config_stream(), features_stream());
    let listing = golf_sw_features::operation_listing(&input);
    let lines = listing
        .text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>();
    assert!(
        listing
            .text
            .starts_with("# Lengths in mm, angles in degrees.")
    );
    assert!(listing.text.contains("Only profile defines contours."));
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with(concat!(
        "sk1 = sketch(plane=TODO, open_lines=[line((0, 0), (50, 0))] [inferred from endpoints], ",
        "profile=[circle((50, 0), r=20)]"
    )), "{}", lines[0]);
    assert!(lines[1].contains("b1 = extrude(sketch=sk1"));
    assert!(lines[1].contains("depth=3.175"));
    assert_eq!(listing.counts["sketch"].complete, 0);
    assert_eq!(listing.counts["extrude"].emitted, 1);
}

#[test]
fn window_depth_and_direction_agree_with_its_own_faces() {
    let bytes = golf_test_data::NIST_MTC_CRADA_POLYCARB_WINDOW_SLDPRT.bytes();
    let file = golf_xt_extract::extract(&bytes).expect("NIST window container");
    let listing = golf_sw_features::operation_listing(&file);
    let window = listing
        .text
        .lines()
        .find(|l| l.contains("Window, Polycarbonate"))
        .expect("window extrusion");
    assert!(
        window.contains("end=blind, dir=+n, depth=3.175"),
        "{window}"
    );
    let counts = &listing.counts["extrude"];
    assert_eq!(
        (
            counts.emitted,
            counts.complete,
            counts.agreed,
            counts.compared
        ),
        (1, 1, 2, 2)
    );
    let profile = &listing.counts["sketch"];
    assert_eq!((profile.agreed, profile.compared), (4, 4));
}

#[test]
fn window_hole_positions_share_one_wizard_and_one_drill_diameter() {
    let bytes = golf_test_data::NIST_MTC_CRADA_POLYCARB_WINDOW_SLDPRT.bytes();
    let file = golf_xt_extract::extract(&bytes).expect("NIST window container");
    let listing = golf_sw_features::operation_listing(&file);
    let line = listing
        .text
        .lines()
        .find(|l| l.contains(" = hole("))
        .expect("window holes");
    assert!(line.contains("sketch=[sk2, sk3]"), "{line}");
    assert!(line.contains("end=through_all"), "{line}");
    assert!(line.contains("diameter=4.5"), "{line}");
    assert!(line.contains("(40.5, 62.7, 3.175)"), "{line}");
    assert_eq!(listing.counts["hole"].emitted, 1);
}

#[test]
fn the_parents_angle_cannot_replace_a_fillet_radius() {
    let mut bytes = features_stream();
    new_class(&mut bytes, "Fillet_c");
    name(&mut bytes, 4, "Fillet1", 34);
    for (class, key, value) in [
        ("moLengthParameter_c", "Radius", 0.0004),
        ("moAngleParameter_c", "D1", std::f64::consts::TAU),
    ] {
        new_class(&mut bytes, class);
        name(&mut bytes, 4, key, -1);
        bytes.truncate(bytes.len() - 4);
        bytes.extend([0; 6]);
        bytes.extend(value.to_le_bytes());
        bytes.extend([0; 8]);
    }
    let listing = golf_sw_features::operation_listing(&extracted(config_stream(), bytes));
    let fillet = listing
        .text
        .lines()
        .find(|l| l.contains(" = fillet("))
        .expect("fillet");
    assert!(fillet.contains("radius=0.4"), "{fillet}");
}

#[test]
fn a_text_entity_keeps_its_string_format_and_sketch_anchor() {
    let mut bytes = 6u32.to_le_bytes().to_vec();
    bytes.extend(1u16.to_le_bytes());
    new_class(&mut bytes, "moProfileFeature_c");
    name(&mut bytes, 4, "Label", 23);
    new_class(&mut bytes, "sgSketch");
    bytes.extend(1u32.to_le_bytes());
    entity(&mut bytes, 1, &point_tail(0., 0.));
    let mut tail = line_tail(0, 0);
    tail.truncate(16);
    new_class(&mut tail, "moDimText_c");
    cstring(&mut tail, "A1");
    tail.extend([0.001, -0.002, 0.].into_iter().flat_map(f64::to_le_bytes));
    tail.extend(1u32.to_le_bytes());
    new_class(&mut tail, "utCharFormat_c");
    cstring(&mut tail, "Arial");
    tail.extend(0.004f64.to_le_bytes());
    entity(&mut bytes, 2, &tail);
    let listing = golf_sw_features::operation_listing(&extracted(config_stream(), bytes));
    assert!(
        listing
            .text
            .contains(r#"profile=[text("A1", font="Arial", height=4, at=(1, -2))]"#),
        "{}",
        listing.text
    );
}

#[test]
fn elliptical_arcs_require_two_perpendicular_diameters_and_valid_endpoints() {
    let listing = |last: f64| {
        let mut bytes = 6u32.to_le_bytes().to_vec();
        bytes.extend(2u16.to_le_bytes());
        new_class(&mut bytes, "moProfileFeature_c");
        name(&mut bytes, 4, "Ellipse", 23);
        new_class(&mut bytes, "sgSketch");
        bytes.extend(5u32.to_le_bytes());
        for (id, x, y) in [
            (1, 0., 0.),
            (2, 0.02, 0.),
            (3, 0., 0.01),
            (4, -0.02, 0.),
            (5, 0., last),
        ] {
            entity(&mut bytes, id, &point_tail(x, y));
        }
        let mut tail = arc_tail(1, 2, 1, 0);
        tail.truncate(22);
        tail.extend([1_u16, 2, 3, 4].into_iter().flat_map(u16::to_le_bytes));
        entity(&mut bytes, 6, &tail);
        golf_sw_features::operation_listing(&extracted(config_stream(), bytes)).text
    };
    let arc = listing(-0.01);
    assert!(
        arc.contains(
            "elliptic_arc((20, 0), (0, 10), center=(0, 0), axis_ends=[(20, 0), (0, 10)], ccw)"
        ),
        "{arc}"
    );
    assert!(listing(-0.02).contains("other_curves=TODO"));
}

#[test]
fn the_wizard_uses_drill_points_and_keeps_the_sketch_origin_out_of_the_bore_list() {
    let bytes = golf_test_data::NIST_CTC_05_ASME1_RD_SW1802_SLDPRT.bytes();
    let file = golf_xt_extract::extract(&bytes).expect("NIST part container");
    let listing = golf_sw_features::operation_listing(&file);
    let hole = listing
        .text
        .lines()
        .find(|line| line.contains("3/8-16 Tapped Hole1"))
        .expect("tapped holes");
    let locations = concat!(
        "at=[(-203.2, 0, 45.72), (-234.95, 0, 45.72), ",
        "(203.2, 0, 45.72), (234.95, 0, 45.72)]"
    );
    assert!(hole.contains(locations), "{hole}");
    assert!(hole.contains("thread_depth=25.4"), "{hole}");
    assert!(
        hole.contains(
            "cut_tool=revolve(sk6.profile, axis=radius_zero, origin=each_at, positive_depth=dir)"
        ),
        "{hole}"
    );
    assert!(hole.contains("radius=3.96875 "), "{hole}");
    assert!(
        hole.contains("face_colour=(1, 0.909804, 0.470588)"),
        "{hole}"
    );
    assert!(
        hole.contains("F1674((0.792157, 0.819608, 0.933333), cylinder"),
        "{hole}"
    );
    assert!(hole.contains("depth_to_cylinder_end=30.48"), "{hole}");
    assert!(hole.contains("tip_included_angle=118"), "{hole}");
    assert!(
        hole.contains("tip_depth_beyond_cylinder=2.384666 "),
        "{hole}"
    );
    assert!(hole.contains("depth_to_point=32.864666 "), "{hole}");
    assert!(
        hole.contains("of=each_cut.tool_faces(), start=entry_rim, along=dir"),
        "{hole}"
    );
}

#[test]
fn a_trimmed_extrusion_keeps_its_dimension_and_a_surface_limit_names_an_earlier_face() {
    let bytes = golf_test_data::NIST_CTC_05_ASME1_RD_SW1802_SLDPRT.bytes();
    let file = golf_xt_extract::extract(&bytes).expect("NIST part container");
    let listing = golf_sw_features::operation_listing(&file);
    let mut bodies = listing.text.lines().filter(|line| line.starts_with('b'));
    let base = bodies.next().expect("base");
    assert!(
        base.starts_with("b1 = extrude(") && base.contains("F1750"),
        "{base}"
    );
    let boss = bodies.next().expect("trimmed boss");
    assert!(boss.contains("depth=101.6"), "{boss}");
    let limit = bodies.next().expect("third extrusion");
    assert!(limit.contains("end=up_to_surface"), "{limit}");
    assert!(limit.contains("limit=b1.F1750"), "{limit}");
    assert!(
        limit.contains("limit_surface=plane(point=(-263.525,"),
        "{limit}"
    );
    assert!(limit.contains("extent=527.05 "), "{limit}");
    assert!(
        limit.contains(concat!(
            "limit_travel=travel(from=(263.525, 0, 0), along=(-1, 0, 0), ",
            "distance=527.05, signed_along_sketch_n=-527.05)"
        )),
        "{limit}"
    );
}

#[test]
fn a_draft_mirror_and_blends_name_their_inputs_before_the_edits() {
    let bytes = golf_test_data::NIST_CTC_05_ASME1_RD_SW1802_SLDPRT.bytes();
    let file = golf_xt_extract::extract(&bytes).expect("NIST part container");
    let listing = golf_sw_features::operation_listing(&file);
    let line = |name: &str| {
        listing
            .text
            .lines()
            .find(|s| s.starts_with(name))
            .expect("binding")
    };
    assert!(
        listing.text.lines().all(|s| !s.contains("TODO")),
        "{}",
        listing.text
    );
    assert!(line("sk10 ").contains("open_lines=[line("));
    assert!(line("sk15 ").contains("sweep=161.9038768311"));
    let draft = line("b10 ");
    assert!(
        draft.contains("pull_dir=(0, 0, 1) [neutral plane normal], angle_from_pull=12.5")
            && draft.contains(concat!(
                "from=b8.walls(), before_normal=(0, -1, 0), fixed_point=(0, -84.582, 127), ",
                "lean_dir=(0, 1, 0), lean_along_pull=inward, signed_angle=12.5)]"
            )),
        "{draft}"
    );
    let mirror = line("b13 ");
    assert!(
        mirror.contains("seeds=[b11, b12], mode=features")
            && mirror.contains("plane=plane(point=(0, 0, 0), n=(1, 0, 0))")
            && mirror.contains(concat!(
                "repeat=[cut(reflect_tool(b11, plane), result=b13_from_b11), ",
                "drill(seed=b12, at=[(-88.9,"
            )),
        "{mirror}"
    );
    assert!(mirror.contains("dir=(1, 0, 0))]"), "{mirror}");
    // The cut and mirror also own the cap, but its first owner selects it.
    assert!(line("b14 ").contains("shared(part, b2.end_faces(), b2.walls(), count=1)"));
    assert!(line("b15 ").contains("shared(part, b1.start_faces(), b7.walls(), count=1)"));
    let fillet = line("b16 ");
    assert!(
        fillet.contains("shared(part, b2.walls(), b3.walls(), count=10)"),
        "{fillet}"
    );
    assert!(
        fillet.contains("shared(part, b13_from_b11.tool_faces(), b2.end_faces(), count=2)"),
        "{fillet}"
    );
    assert!(fillet.contains("support_pair_count=25 "), "{fillet}");
    assert!(fillet.contains("radius=6.35, support_pairs="), "{fillet}");
    assert!(fillet.contains(" + shared(part, b1.end_faces(), b3.walls(), count=4)"));
    assert!(fillet.contains("b2.F1262=cylinder("), "{fillet}");
    assert_eq!(fillet.matches("edge(").count(), 25);
}

#[test]
fn an_inline_profile_precedes_its_extrusion_even_without_keywords() {
    let mut bytes = 6u32.to_le_bytes().to_vec();
    bytes.extend(2u16.to_le_bytes());
    new_class(&mut bytes, "moExtrusion_c");
    name(&mut bytes, 4, "Base", 33);
    bytes.extend([0; 6]);
    bytes.extend(1u16.to_le_bytes());
    new_class(&mut bytes, "moProfileFeature_c");
    name(&mut bytes, 4, "Embedded", 23);
    bytes.extend([0; 16]);
    let mut input = extracted(config_stream(), bytes);
    input
        .sections
        .retain(|s| s.kind != SectionKind::FeatureList);
    let listing = golf_sw_features::operation_listing(&input);
    let lines = listing
        .text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("sk1 = sketch("), "{}", listing.text);
    assert!(
        lines[1].starts_with("b1 = extrude(sketch=sk1"),
        "{}",
        listing.text
    );
}

#[test]
fn a_sweep_can_reference_one_profile_and_introduce_another() {
    let mut bytes = features_stream();
    new_class(&mut bytes, "moSweepCut_c");
    name(&mut bytes, 4, "Sweep", 34);
    bytes.extend([0; 6]);
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(7u16.to_le_bytes());
    old_class(&mut bytes, 6);
    name(&mut bytes, 4, "Path", 35);
    bytes.extend([0; 16]);
    let listing = golf_sw_features::operation_listing(&extracted(config_stream(), bytes));
    let lines = listing
        .text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 4, "{}", listing.text);
    assert!(lines[2].starts_with("sk2 = sketch("), "{}", listing.text);
    assert!(lines[3].contains("sketch=[sk1, sk2]"), "{}", listing.text);
}
