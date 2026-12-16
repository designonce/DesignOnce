/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md, on archives written here and on one real part.

use golf_sw_features::Certainty;
use golf_sw_features::ClassSource;
use golf_sw_features::Document;
use golf_sw_features::ParameterKind;
use golf_sw_features::Record;
use golf_sw_features::StreamName;
use golf_sw_features::ThreadEnd;
use golf_sw_features::archive::ClassTable;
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
        document_version: Some(9000),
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
        let doc = from_extracted(&extracted(config.clone(), features[..cut].to_vec()));
        let _ = to_json(&doc);
    }
    for at in 0..features.len() {
        let mut bad = features.clone();
        bad[at] ^= 0xA5;
        let doc = from_extracted(&extracted(config.clone(), bad));
        let _ = check(&doc);
    }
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
    assert_eq!((c.sketch_lines_checked, c.sketch_lines_on_edges), (4, 4));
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
    // In five configurations of the screw the count has drifted by `HAUTEUR_6PANS`, an extrusion,
    // and its tag's index lands on `moCosmeticThread_c`. `LONGUEUR`, an extrusion of the same
    // `KeyWords` element and type, has `moICE_c`'s new-class tag.
    let doc =
        read(&golf_test_data::CHC_SLDPRT.bytes()).expect("the screw is a SolidWorks 2023 file");
    let classes = doc
        .trees
        .iter()
        .flat_map(|t| &t.records)
        .filter(|r| r.name == "HAUTEUR_6PANS")
        .map(|r| r.class_name.as_deref())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!((doc.trees.len(), classes), (84, [Some("moICE_c")].into()));
}
