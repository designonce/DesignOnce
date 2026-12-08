/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md, on containers written here and on one real
//! SolidWorks part.

use golf_xt_extract::Bodies;
use golf_xt_extract::BodyFaces;
use golf_xt_extract::ConfigurationBasis;
use golf_xt_extract::Extracted;
use golf_xt_extract::Format;
use golf_xt_extract::IssueKind;
use golf_xt_extract::Options;
use golf_xt_extract::PartSource;
use golf_xt_extract::SectionEncoding;
use golf_xt_extract::SectionKind;
use golf_xt_extract::StreamKind;
use golf_xt_extract::XtEncoding;
use golf_xt_extract::XtGuise;
use golf_xt_extract::extract;
use golf_xt_extract::extract_with;
use golf_xt_extract::sniff;

// --- Writers for the test containers -------------------------------------

/// A neutral binary XT stream with the given guise (`""`, `" (partition)"`
/// or `" (deltas)"`) and `body_len` bytes of body.
fn fake_xt(guise: &str, body_len: usize) -> Vec<u8> {
    let line = format!(": TRANSMIT FILE{guise} created by modeller version 2800209");
    let schema = b"SCH_2800209_28002_13006";
    let mut out = b"PS\0\0".to_vec();
    out.extend((line.len() as u16).to_be_bytes());
    out.extend(line.as_bytes());
    out.extend((schema.len() as u32).to_be_bytes());
    out.extend(schema);
    out.extend((0..body_len).map(|i| (i % 7) as u8));
    out
}

const BLOCK_ID: [u8; 16] = [
    0x23, 0x1D, 0xD5, 0x71, 0xDA, 0x81, 0x48, 0xA2, 0xA8, 0x58, 0x98, 0xB2, 0x1B, 0x89, 0xEF, 0x99,
];

/// The most a chunk of a SolidWorks zlib block inflates to.
const CHUNK: usize = 1 << 20;

/// A SolidWorks zlib block with no frame, as a `__ZLB` stream holds: the
/// identifier, a chunk per `chunk` bytes, and the closing chunk.
fn bare_block_in(inflated: &[u8], chunk: usize) -> Vec<u8> {
    let mut out = BLOCK_ID.to_vec();
    for piece in inflated.chunks(chunk) {
        let deflated = miniz_oxide::deflate::compress_to_vec_zlib(piece, 6);
        out.extend((piece.len() as u32).to_le_bytes());
        out.extend((deflated.len() as u32).to_le_bytes());
        out.extend(deflated);
    }
    out.extend([0u8; 8]);
    out
}

fn bare_block(inflated: &[u8]) -> Vec<u8> {
    bare_block_in(inflated, CHUNK)
}

/// A block as it sits inside a section: its length, then the block.
fn framed_block_in(inflated: &[u8], chunk: usize) -> Vec<u8> {
    let block = bare_block_in(inflated, chunk);
    let mut out = (block.len() as u32).to_le_bytes().to_vec();
    out.extend(block);
    out
}

fn framed_block(inflated: &[u8]) -> Vec<u8> {
    framed_block_in(inflated, CHUNK)
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |mut crc, &byte| {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
        crc
    })
}

fn nibble_swapped(name: &str) -> Vec<u8> {
    name.bytes().map(|byte| byte.rotate_left(4)).collect()
}

/// A 2015-format file: the 8-byte start, then for each section an unused
/// record (a real name, sizes in a 4:2:1 pattern, data that does not inflate)
/// and the section's record, then a central directory entry per section.
fn sw2015_file(sections: &[(&str, &[u8])]) -> Vec<u8> {
    let mut file = vec![0x32, 0x34, 0x09, 0x2c, 0x00, 0x00, 0x00, 0x04];
    let mut offsets = Vec::new();
    for (name, data) in sections {
        let encoded = nibble_swapped(name);
        file.extend([
            0xde, 0xad, 0xbe, 0xef, 0x14, 0, 6, 0, 8, 0, 0xc3, 0xf8, 0xf8, 0x33,
        ]);
        for word in [0x810u32, 0x204, 0x408] {
            file.extend(word.to_le_bytes());
        }
        file.extend((encoded.len() as u16).to_le_bytes());
        file.extend([0, 0]);
        file.extend(&encoded);
        file.extend([0xff; 24]);

        offsets.push(file.len() - 8);
        let deflated = miniz_oxide::deflate::compress_to_vec(data, 6);
        file.extend([
            0x17, 0x8f, 0x01, 0x4d, 0x14, 0, 6, 0, 8, 0, 0xc3, 0xf8, 0xf8, 0x33,
        ]);
        file.extend(crc32(data).to_le_bytes());
        file.extend((deflated.len() as u32).to_le_bytes());
        file.extend((data.len() as u32).to_le_bytes());
        file.extend((encoded.len() as u16).to_le_bytes());
        file.extend([0, 0]);
        file.extend(&encoded);
        file.extend(&deflated);
    }
    for ((name, data), offset) in sections.iter().zip(offsets) {
        let encoded = nibble_swapped(name);
        let deflated = miniz_oxide::deflate::compress_to_vec(data, 6);
        file.extend([
            0x9d, 0xdb, 0xc6, 0x56, 0, 0, 0x14, 0, 6, 0, 8, 0, 0xc3, 0xf8, 0xf8, 0x33,
        ]);
        file.extend(crc32(data).to_le_bytes());
        file.extend((deflated.len() as u32).to_le_bytes());
        file.extend((data.len() as u32).to_le_bytes());
        file.extend((encoded.len() as u16).to_le_bytes());
        file.extend([0u8; 12]);
        file.extend((offset as u32).to_le_bytes());
        file.extend(&encoded);
    }
    file
}

const FREE: u32 = 0xFFFF_FFFF;
const END: u32 = 0xFFFF_FFFE;
const FAT_SECTOR: u32 = 0xFFFF_FFFD;

struct Node {
    name: String,
    storage: bool,
    children: Vec<usize>,
    data: Vec<u8>,
    start: u32,
}

/// An OLE2 compound file of the given major version (3: 512-byte sectors, 4:
/// 4096-byte), holding the streams at the given `/`-separated paths. Streams
/// under 4096 bytes go in the mini stream.
fn ole_file(version: u16, streams: &[(&str, &[u8])]) -> Vec<u8> {
    let sector = if version == 3 { 512 } else { 4096 };
    let mut nodes = vec![Node {
        name: "Root Entry".into(),
        storage: true,
        children: Vec::new(),
        data: Vec::new(),
        start: END,
    }];
    for (path, data) in streams {
        let mut parent = 0;
        let parts: Vec<&str> = path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            let leaf = i + 1 == parts.len();
            let existing = nodes[parent]
                .children
                .iter()
                .copied()
                .find(|&c| nodes[c].name == *part);
            parent = match existing {
                Some(child) => child,
                None => {
                    nodes.push(Node {
                        name: part.to_string(),
                        storage: !leaf,
                        children: Vec::new(),
                        data: if leaf { data.to_vec() } else { Vec::new() },
                        start: END,
                    });
                    let child = nodes.len() - 1;
                    nodes[parent].children.push(child);
                    child
                }
            };
        }
    }

    let mut sectors: Vec<Vec<u8>> = Vec::new();
    let mut fat: Vec<u32> = Vec::new();
    let chain = |bytes: &[u8], sectors: &mut Vec<Vec<u8>>, fat: &mut Vec<u32>| -> u32 {
        if bytes.is_empty() {
            return END;
        }
        let start = sectors.len() as u32;
        let pieces: Vec<&[u8]> = bytes.chunks(sector).collect();
        for (i, piece) in pieces.iter().enumerate() {
            let mut padded = piece.to_vec();
            padded.resize(sector, 0);
            sectors.push(padded);
            fat.push(if i + 1 == pieces.len() {
                END
            } else {
                start + i as u32 + 1
            });
        }
        start
    };

    let mut mini_stream = Vec::new();
    let mut mini_fat: Vec<u32> = Vec::new();
    for node in nodes.iter_mut().filter(|node| !node.storage) {
        if node.data.is_empty() {
            node.start = END;
        } else if node.data.len() < 4096 {
            let start = mini_fat.len() as u32;
            let pieces = node.data.len().div_ceil(64);
            for i in 0..pieces {
                mini_fat.push(if i + 1 == pieces {
                    END
                } else {
                    start + i as u32 + 1
                });
            }
            mini_stream.extend(&node.data);
            mini_stream.resize(mini_fat.len() * 64, 0);
            node.start = start;
        } else {
            node.start = chain(&node.data, &mut sectors, &mut fat);
        }
    }
    nodes[0].start = chain(&mini_stream, &mut sectors, &mut fat);
    let mini_fat_bytes: Vec<u8> = mini_fat.iter().flat_map(|w| w.to_le_bytes()).collect();
    let mini_fat_start = chain(&mini_fat_bytes, &mut sectors, &mut fat);

    let mut directory = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let mut raw = vec![0u8; 128];
        let units: Vec<u16> = node.name.encode_utf16().chain([0]).collect();
        for (j, unit) in units.iter().enumerate() {
            raw[2 * j..2 * j + 2].copy_from_slice(&unit.to_le_bytes());
        }
        raw[64..66].copy_from_slice(&((units.len() * 2) as u16).to_le_bytes());
        raw[66] = if index == 0 {
            5
        } else if node.storage {
            1
        } else {
            2
        };
        raw[67] = 1;
        let right = nodes
            .iter()
            .find_map(|parent| {
                let at = parent.children.iter().position(|&c| c == index)?;
                Some(
                    parent
                        .children
                        .get(at + 1)
                        .map_or(FREE, |&next| next as u32),
                )
            })
            .unwrap_or(FREE);
        let child = node.children.first().map_or(FREE, |&c| c as u32);
        raw[68..72].copy_from_slice(&FREE.to_le_bytes());
        raw[72..76].copy_from_slice(&right.to_le_bytes());
        raw[76..80].copy_from_slice(&child.to_le_bytes());
        let size = if index == 0 {
            mini_stream.len()
        } else {
            node.data.len()
        };
        raw[116..120].copy_from_slice(&node.start.to_le_bytes());
        raw[120..128].copy_from_slice(&(size as u64).to_le_bytes());
        directory.extend(raw);
    }
    while directory.len() % sector != 0 {
        let mut empty = vec![0u8; 128];
        for at in [68, 72, 76] {
            empty[at..at + 4].copy_from_slice(&FREE.to_le_bytes());
        }
        directory.extend(empty);
    }
    let directory_start = chain(&directory, &mut sectors, &mut fat);

    let per_sector = sector / 4;
    let fat_count = (1..)
        .find(|n| sectors.len() + n <= n * per_sector)
        .expect("a FAT size fits");
    let fat_start = sectors.len() as u32;
    fat.extend(std::iter::repeat_n(FAT_SECTOR, fat_count));
    fat.resize(fat_count * per_sector, FREE);
    for words in fat.chunks(per_sector) {
        sectors.push(words.iter().flat_map(|w| w.to_le_bytes()).collect());
    }

    let mut header = vec![0u8; 512];
    header[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    let put16 = |header: &mut Vec<u8>, at: usize, v: u16| {
        header[at..at + 2].copy_from_slice(&v.to_le_bytes())
    };
    let put32 = |header: &mut Vec<u8>, at: usize, v: u32| {
        header[at..at + 4].copy_from_slice(&v.to_le_bytes())
    };
    put16(&mut header, 0x18, 0x3E);
    put16(&mut header, 0x1A, version);
    put16(&mut header, 0x1C, 0xFFFE);
    put16(&mut header, 0x1E, if version == 3 { 9 } else { 12 });
    put16(&mut header, 0x20, 6);
    put32(&mut header, 0x2C, fat_count as u32);
    put32(&mut header, 0x30, directory_start);
    put32(&mut header, 0x38, 4096);
    put32(&mut header, 0x3C, mini_fat_start);
    put32(
        &mut header,
        0x40,
        mini_fat.len().div_ceil(per_sector) as u32,
    );
    put32(&mut header, 0x44, END);
    for i in 0..109 {
        let value = if i < fat_count {
            fat_start + i as u32
        } else {
            FREE
        };
        put32(&mut header, 0x4C + 4 * i, value);
    }
    header.resize(sector, 0);
    sectors.into_iter().fold(header, |mut file, sector| {
        file.extend(sector);
        file
    })
}

/// `swXmlContents/Features` naming the configurations and the active one.
fn configuration_xml(configurations: &[(u32, &str, bool)]) -> Vec<u8> {
    let mut xml = String::from(r#"<?xml version="1.0"?><swSolidWorks><swConfigurationList>"#);
    for (id, name, active) in configurations {
        let recent = if *active { "YES" } else { "NO" };
        xml += &format!(r#"<swConfiguration id="9" swName="{name}" swID="{id}" "#,);
        xml += &format!(r#"swMostRecentConfiguration="{recent}"/>"#);
    }
    xml += "</swConfigurationList></swSolidWorks>";
    xml.into_bytes()
}

fn cstring(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = vec![0xff, 0xfe, 0xff, units.len() as u8];
    out.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    out
}

/// `Contents/CMgrHdr2` with a record per configuration: flag, name, id,
/// another number, name.
fn configuration_headers(configurations: &[(u32, &str, bool)]) -> Vec<u8> {
    let mut out = b"\xff\xff\x01\x00\x13\x00dmConfigMgrHeader_c".to_vec();
    out.extend((configurations.len() as u16).to_le_bytes());
    for (i, (id, name, active)) in configurations.iter().enumerate() {
        if i == 0 {
            out.extend(b"\xff\xff\x01\x00\x10\x00dmConfigHeader_c");
        } else {
            out.extend([0x03, 0x80]);
        }
        out.extend(u32::from(*active).to_le_bytes());
        out.extend(cstring(name));
        out.extend(id.to_le_bytes());
        out.extend(1000u32.to_le_bytes());
        out.extend(cstring(name));
        out.extend([0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    }
    out
}

/// The sections of a part with two configurations, 0 and 2, each with a
/// partition (and deltas), a ghost partition and one feature body.
fn part_sections(with_xml: bool, with_headers: bool) -> Vec<(String, Vec<u8>)> {
    let mut sections = Vec::new();
    let configurations = [(0, "Default", false), (2, "Long", true)];
    for (id, _, _) in configurations {
        let mut partition = framed_block(&fake_xt(" (partition)", 3000 + id as usize));
        partition.extend(framed_block(&fake_xt(" (deltas)", 500)));
        sections.push((format!("Contents/Config-{id}-Partition"), partition));
        sections.push((
            format!("Contents/Config-{id}-GhostPartition"),
            framed_block(&fake_xt(" (partition)", 40)),
        ));
        let mut features = b"\xff\xff\x01\x00\x11\x00moHistoryFolder_c".to_vec();
        features.extend(framed_block(&fake_xt("", 200)));
        features.extend(b"more records");
        sections.push((format!("Contents/Config-{id}-ResolvedFeatures"), features));
        sections.push((
            format!("Contents/Config-{id}"),
            b"\xff\xff\x01\x00\x08\x00moPart_c".to_vec(),
        ));
    }
    if with_headers {
        sections.push((
            "Contents/CMgrHdr2".into(),
            configuration_headers(&configurations),
        ));
    }
    if with_xml {
        sections.push((
            "swXmlContents/Features".into(),
            configuration_xml(&configurations),
        ));
    }
    sections.push((
        "_MO_VERSION_9000/History".into(),
        b"\xff\xff\x01\x00\x12\x00moVersionHistory_c".to_vec(),
    ));
    sections
}

fn borrowed(sections: &[(String, Vec<u8>)]) -> Vec<(&str, &[u8])> {
    sections
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect()
}

/// The streams' names and kinds.
fn streams(extracted: &Extracted) -> Vec<(String, StreamKind, Option<u32>)> {
    extracted
        .streams
        .iter()
        .map(|s| (s.name.clone(), s.kind, s.configuration))
        .collect()
}

fn expected_part_streams() -> Vec<(String, StreamKind, Option<u32>)> {
    [0, 2]
        .into_iter()
        .flat_map(|id| {
            [
                (
                    format!("Contents/Config-{id}-Partition#1"),
                    StreamKind::Partition,
                    Some(id),
                ),
                (
                    format!("Contents/Config-{id}-Partition#2"),
                    StreamKind::Deltas,
                    Some(id),
                ),
                (
                    format!("Contents/Config-{id}-GhostPartition"),
                    StreamKind::GhostPartition,
                    Some(id),
                ),
                (
                    format!("Contents/Config-{id}-ResolvedFeatures"),
                    StreamKind::FeatureBody,
                    Some(id),
                ),
            ]
        })
        .collect()
}

// --- sniff -------------------------------------------------------------

#[test]
fn sniff_names_each_format_from_its_start() {
    let text = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz***\n**END_OF_HEADER***\n\
T51 : TRANSMIT FILE created by modeller version 280020923 SCH_2800209_28002_130060 ";
    let part = part_sections(true, true);
    assert_eq!(sniff(text), Format::XtText);
    assert_eq!(sniff(&fake_xt("", 10)), Format::XtBinary);
    assert_eq!(sniff(&ole_file(3, &borrowed(&part))), Format::Ole);
    assert_eq!(
        sniff(&sw2015_file(&borrowed(&part))),
        Format::SolidWorks2015
    );
    assert_eq!(sniff(b"ISO-10303-21;"), Format::Unknown);
    assert_eq!(sniff(b""), Format::Unknown);
}

// --- plain XT files ------------------------------------------------------

#[test]
fn a_plain_xt_file_is_its_own_single_stream() {
    let bytes = fake_xt(" (partition)", 100);
    let extracted = extract(&bytes).expect("a binary XT file");
    assert_eq!(extracted.format, Format::XtBinary);
    assert_eq!(extracted.sections.len(), 1);
    assert_eq!(
        streams(&extracted),
        [("file".to_string(), StreamKind::File, None)]
    );
    let main = extracted
        .main_stream()
        .expect("the file is the main stream");
    assert_eq!(main.data.as_deref(), Some(bytes.as_slice()));
    assert_eq!(main.header.encoding, XtEncoding::NeutralBinary);
    assert_eq!(main.header.guise, XtGuise::Partition);
    assert_eq!(main.header.modeller_version.as_deref(), Some("2800209"));
    assert_eq!(
        main.header.schema.as_deref(),
        Some("SCH_2800209_28002_13006")
    );
}

#[test]
fn an_unknown_format_is_an_error() {
    assert_eq!(
        extract(b"not CAD at all").err(),
        Some(golf_xt_extract::ExtractError::UnknownFormat)
    );
}

#[test]
fn an_unusable_ole_header_is_an_error() {
    let mut file = ole_file(3, &[("A", b"a")]);
    file[0x1C] = 0;
    assert!(
        matches!(extract(&file), Err(golf_xt_extract::ExtractError::Ole(_))),
        "a wrong byte order mark"
    );
}

#[test]
fn a_release_is_given_only_for_known_document_versions() {
    for (version, release) in [
        (4400, None),
        (5000, Some(2012)),
        (12000, Some(2019)),
        (12500, None),
    ] {
        let name = format!("_MO_VERSION_{version}/History");
        let extracted = extract(&sw2015_file(&[(&name, b"x")])).expect("a 2015-format file");
        assert_eq!(extracted.document_version, Some(version));
        assert_eq!(extracted.solidworks_release(), release, "{version}");
    }
}

// --- the 2015 container --------------------------------------------------

#[test]
fn sw2015_sections_are_every_valid_record_with_its_name_decoded() {
    let part = part_sections(true, true);
    let file = sw2015_file(&borrowed(&part));
    let extracted = extract(&file).expect("a 2015-format file");
    assert_eq!(extracted.format, Format::SolidWorks2015);
    let names: Vec<&str> = extracted.sections.iter().map(|s| s.name.as_str()).collect();
    let written: Vec<&str> = part.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, written);
    for (section, (_, data)) in extracted.sections.iter().zip(&part) {
        assert_eq!(
            section.data.as_deref(),
            Some(data.as_slice()),
            "{}",
            section.name
        );
        assert_eq!(section.size, data.len() as u64);
        assert_eq!(section.encoding, SectionEncoding::Deflate);
        let offset = section.offset.expect("2015 sections have offsets") as usize;
        assert_eq!(&file[offset + 4..offset + 10], &[0x14, 0, 6, 0, 8, 0]);
    }
    assert_eq!(extracted.sections[0].kind, SectionKind::Partition);
    assert_eq!(extracted.sections[0].configuration, Some(0));
    assert_eq!(
        extracted
            .issues
            .iter()
            .map(|i| i.kind.clone())
            .collect::<Vec<_>>(),
        [IssueKind::UnusedRecords { count: part.len() }]
    );
    assert_eq!(streams(&extracted), expected_part_streams());
    assert_eq!(extracted.document_version, Some(9000));
    assert_eq!(extracted.solidworks_release(), Some(2016));
}

// --- OLE compound files ----------------------------------------------------

#[test]
fn ole_streams_are_sections_in_versions_3_and_4() {
    let big = vec![9u8; 5000];
    let mut part = part_sections(true, true);
    part.push(("Contents/Big".into(), big.clone()));
    part.push(("Empty".into(), Vec::new()));
    for version in [3, 4] {
        let extracted = extract(&ole_file(version, &borrowed(&part))).expect("an OLE file");
        assert_eq!(extracted.format, Format::Ole);
        let mut read: Vec<(String, Vec<u8>)> = extracted
            .sections
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    s.data.clone().expect("every stream is read"),
                )
            })
            .collect();
        read.sort();
        let mut written = part.clone();
        written.sort();
        assert_eq!(read, written, "version {version}");
        assert_eq!(extracted.issues, [], "version {version}");
        let mut found = streams(&extracted);
        found.sort_by(|a, b| a.0.cmp(&b.0));
        let mut expected = expected_part_streams();
        expected.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(found, expected, "version {version}");
    }
}

#[test]
fn a_zlb_stream_is_decoded_and_named_without_the_suffix() {
    let xml = configuration_xml(&[(0, "Default", true)]);
    let block = bare_block(&xml);
    let sections = [("swXmlContents/Features__ZLB", block.as_slice())];
    for file in [ole_file(3, &sections), sw2015_file(&sections)] {
        let extracted = extract(&file).expect("a container");
        let section = &extracted.sections[0];
        assert_eq!(section.name, "swXmlContents/Features");
        assert_eq!(section.kind, SectionKind::ConfigurationList);
        assert_eq!(section.encoding, SectionEncoding::SolidWorksZlib);
        assert_eq!(section.data.as_deref(), Some(xml.as_slice()));
        assert_eq!(section.size, xml.len() as u64);
        assert_eq!(extracted.active_configuration().map(|c| c.id), Some(0));
    }
}

// --- choosing the main stream ------------------------------------------------

#[test]
fn the_main_stream_is_the_active_configurations_partition() {
    let cases = [
        // The XML list names configuration 2 as last active.
        (true, true, Some(2)),
        // The configuration headers flag configuration 2.
        (false, true, Some(2)),
        // Nothing says which: the lowest id.
        (false, false, None),
    ];
    for (with_xml, with_headers, active) in cases {
        let part = part_sections(with_xml, with_headers);
        for file in [sw2015_file(&borrowed(&part)), ole_file(3, &borrowed(&part))] {
            let extracted = extract(&file).expect("a part");
            assert_eq!(
                extracted.active_configuration().map(|c| c.id),
                active,
                "xml {with_xml}, headers {with_headers}"
            );
            let main = extracted.main_stream().expect("a part has a main stream");
            assert_eq!(main.kind, StreamKind::Partition);
            assert_eq!(main.configuration, Some(active.unwrap_or(0)));
            let ids: Vec<u32> = extracted.configurations.iter().map(|c| c.id).collect();
            assert_eq!(ids, [0, 2]);
        }
    }
}

#[test]
fn a_file_with_no_partition_has_no_main_stream() {
    let mut mates = b"mates".to_vec();
    mates.extend(framed_block(&fake_xt("", 50)));
    let file = sw2015_file(&[("Contents/Config-0-MatesList", &mates)]);
    let extracted = extract(&file).expect("an assembly");
    assert_eq!(
        streams(&extracted),
        [(
            "Contents/Config-0-MatesList".to_string(),
            StreamKind::MateBody,
            Some(0)
        )]
    );
    assert_eq!(extracted.main_stream(), None);
}

// --- choosing the part's streams ----------------------------------------

/// A text XT stream: the guise (`""`, `" (partition)"`), the schema name and
/// the node data after the header.
fn text_xt(guise: &str, schema: &str, nodes: &str) -> Vec<u8> {
    let line = format!(": TRANSMIT FILE{guise} created by modeller version 2800209");
    format!(
        "T{} {line}{} {schema}0 {nodes}1 0 ",
        line.len(),
        schema.len()
    )
    .into_bytes()
}

/// A partition holding only its WORLD node, with no body.
fn empty_partition() -> Vec<u8> {
    text_xt(
        " (partition)",
        "SCH_2800209_13006",
        "101 1 0 0 0 0 0 0 0 T0 1 1 ",
    )
}

/// golf_test_data's sheet annulus as a body of the given type (1 solid, 3
/// sheet); one body with one face.
fn one_face_body(guise: &str, body_type: u8) -> Vec<u8> {
    use golf_test_data::sheet_annulus;
    let body = " 0 3 1 3 10 9 ";
    let topology = sheet_annulus::TOPOLOGY.concat();
    assert!(topology.contains(body), "the annulus has its body");
    let nodes = [
        topology.replace(body, &format!(" 0 {body_type} 1 3 10 9 ")),
        sheet_annulus::COLOUR.concat(),
    ]
    .concat();
    text_xt(guise, "SCH_1200000_12006", &nodes)
}

/// A wire body with no faces.
fn wire_body() -> Vec<u8> {
    text_xt(
        "",
        "SCH_1200000_12006",
        "12 1 12 0 0 0 0 0 0 1e3 1e-8 0 0 0 1 0 2 1 0 0 0 0 0 0 0 ",
    )
}

/// A one-configuration SolidWorks part whose partition and feature body
/// streams are given; `assembly` marks it an assembly in its XML.
fn part_with(partition: &[u8], feature_bodies: &[Vec<u8>], assembly: bool) -> Vec<u8> {
    let mut partition_section = framed_block(partition);
    partition_section.extend(framed_block(&fake_xt(" (deltas)", 100)));
    let mut features = b"\xff\xff\x01\x00\x11\x00moHistoryFolder_c".to_vec();
    for body in feature_bodies {
        features.extend(framed_block(body));
    }
    let mut xml = configuration_xml(&[(0, "Default", true)]);
    if assembly {
        let at = xml.len() - "</swSolidWorks>".len();
        xml.splice(at..at, *br#"<swFile swDocType="ASSEMBLY"/>"#);
    }
    sw2015_file(&[
        ("Contents/Config-0-Partition", &partition_section),
        ("Contents/Config-0-ResolvedFeatures", &features),
        ("swXmlContents/Features", &xml),
    ])
}

/// The part choice as source, configuration and chosen stream names.
fn chosen(extracted: &Extracted) -> (PartSource, Option<u32>, Vec<&str>) {
    (
        extracted.part.source,
        extracted.part.configuration,
        extracted.main_streams().map(|s| s.name.as_str()).collect(),
    )
}

#[test]
fn a_partition_with_a_body_is_the_part() {
    let file = part_with(&one_face_body(" (partition)", 1), &[wire_body()], false);
    let extracted = extract(&file).expect("a part");
    assert_eq!(
        chosen(&extracted),
        (
            PartSource::Partition,
            Some(0),
            vec!["Contents/Config-0-Partition#1"]
        )
    );
    assert_eq!(
        extracted.part.configuration_basis,
        Some(ConfigurationBasis::Active)
    );
    let candidates: Vec<(usize, Option<Bodies>)> = extracted
        .part
        .candidates
        .iter()
        .map(|c| (c.stream, c.bodies.clone()))
        .collect();
    let body = |body_type, faces| Bodies {
        bodies: vec![BodyFaces {
            index: 1,
            body_type: Some(body_type),
            faces,
        }],
        loose_faces: 0,
        complete: true,
    };
    // Stream 1 is the deltas, which is not a candidate.
    assert_eq!(candidates, [(0, Some(body(1, 1))), (2, Some(body(2, 0)))]);
}

#[test]
fn an_empty_partition_gives_the_feature_bodies_with_faces() {
    let bodies = [one_face_body("", 1), wire_body(), one_face_body("", 3)];
    let file = part_with(&empty_partition(), &bodies, false);
    let extracted = extract(&file).expect("a part");
    assert_eq!(
        chosen(&extracted),
        (
            PartSource::FeatureBodies,
            Some(0),
            vec![
                "Contents/Config-0-ResolvedFeatures#1",
                "Contents/Config-0-ResolvedFeatures#3"
            ]
        )
    );
    assert_eq!(
        extracted.main_stream().map(|s| s.name.as_str()),
        Some("Contents/Config-0-ResolvedFeatures#1")
    );
}

#[test]
fn a_part_with_no_face_anywhere_has_no_body() {
    let file = part_with(&empty_partition(), &[wire_body()], false);
    let extracted = extract(&file).expect("a part");
    assert_eq!(chosen(&extracted), (PartSource::NoBody, Some(0), vec![]));
    assert_eq!(extracted.main_stream(), None);
}

#[test]
fn an_assembly_does_not_take_its_feature_bodies() {
    let file = part_with(&empty_partition(), &[one_face_body("", 1)], true);
    let extracted = extract(&file).expect("an assembly");
    assert_eq!(chosen(&extracted), (PartSource::NoPart, Some(0), vec![]));
}

#[test]
fn an_nx_part_stream_is_the_model_and_a_sketch_is_never_taken() {
    let mut file = b"SPLMSSTR\x06\x1a\xf9\0\0\0\0\0HEADER".to_vec();
    file.extend(miniz_oxide::deflate::compress_to_vec_zlib(
        &one_face_body("", 1),
        6,
    ));
    let extracted = extract(&file).expect("an NX part");
    assert_eq!(chosen(&extracted), (PartSource::Model, None, vec!["file"]));

    let sketch = with_preamble(&one_face_body(" (partition)", 3));
    let file = ole_file(3, &[("PARASOLID/SKETCH.P_B", &sketch)]);
    let extracted = extract(&file).expect("a Solid Edge part");
    assert_eq!(chosen(&extracted), (PartSource::NoBody, None, vec![]));
}

#[test]
fn uncompressed_xt_streams_are_found_with_or_without_a_stored_length() {
    let first = fake_xt(" (partition)", 300);
    let second = fake_xt(" (deltas)", 100);
    let mut data = b"header bytes".to_vec();
    data.extend((first.len() as u32).to_le_bytes());
    data.extend(&first);
    data.extend(b"between");
    data.extend(&second);
    let file = ole_file(3, &[("UG_PART/UG_PART", &data)]);
    let extracted = extract(&file).expect("an OLE file");
    let found: Vec<(StreamKind, bool, Option<&[u8]>)> = extracted
        .streams
        .iter()
        .map(|s| (s.kind, s.length_known, s.data.as_deref()))
        .collect();
    assert_eq!(
        found,
        [
            (StreamKind::Partition, true, Some(first.as_slice())),
            (StreamKind::Deltas, false, Some(second.as_slice())),
        ]
    );
}

/// A text preamble as Parasolid writes before a transmit stream.
const PREAMBLE: &[u8] = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz****\n\
**PART1;MC=x;\n**PART2;SCH=SCH_2800209_28002_13006;USFLD_SIZE=0;\n**PART3;\n\
**END_OF_HEADER*****\n";

fn with_preamble(xt: &[u8]) -> Vec<u8> {
    [PREAMBLE, xt].concat()
}

#[test]
fn solid_edge_model_streams_are_found_and_the_partition_is_main() {
    let partition = with_preamble(&fake_xt(" (partition)", 400));
    let deltas = with_preamble(&fake_xt(" (deltas)", 100));
    let sketch = with_preamble(&fake_xt(" (partition)", 80));
    let file = ole_file(
        3,
        &[
            ("PARASOLID/SKETCH.P_B", &sketch),
            ("PARASOLID/STREAM0.P_B", &partition),
            ("PARASOLID/STREAM0.D_B", &deltas),
            ("PSMcluster0", b"objects"),
        ],
    );
    let extracted = extract(&file).expect("a Solid Edge part");
    let mut found: Vec<(String, StreamKind, Option<usize>)> = extracted
        .streams
        .iter()
        .map(|s| (s.name.clone(), s.kind, s.data.as_ref().map(Vec::len)))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        found,
        [
            (
                "PARASOLID/SKETCH.P_B".to_string(),
                StreamKind::Sketch,
                Some(sketch.len())
            ),
            (
                "PARASOLID/STREAM0.D_B".to_string(),
                StreamKind::Deltas,
                Some(deltas.len())
            ),
            (
                "PARASOLID/STREAM0.P_B".to_string(),
                StreamKind::Partition,
                Some(partition.len())
            ),
        ]
    );
    let main = extracted.main_stream().expect("a model");
    assert_eq!(main.name, "PARASOLID/STREAM0.P_B");

    let model = with_preamble(&fake_xt("", 300));
    let file = ole_file(3, &[("PARASOLID/STREAM0.X_B", &model)]);
    let extracted = extract(&file).expect("a Solid Edge part");
    let main = extracted.main_stream().expect("a model");
    assert_eq!(
        (main.kind, main.data.as_ref().map(Vec::len)),
        (StreamKind::Model, Some(model.len()))
    );
}

#[test]
fn a_preamble_followed_by_zlib_data_is_a_stream() {
    let xt = fake_xt(" (partition)", 2000);
    let mut data = b"NX part data".to_vec();
    data.extend(PREAMBLE);
    data.extend(miniz_oxide::deflate::compress_to_vec_zlib(&xt, 6));
    data.extend(b"more NX data");
    let file = ole_file(3, &[("UG_PART/UG_PART", &data)]);
    let extracted = extract(&file).expect("an NX part");
    let found: Vec<(StreamKind, Option<&[u8]>)> = extracted
        .streams
        .iter()
        .map(|s| (s.kind, s.data.as_deref()))
        .collect();
    assert_eq!(found, [(StreamKind::Partition, Some(xt.as_slice()))]);
    assert_eq!(extracted.streams[0].offset, b"NX part data".len());
}

#[test]
fn an_splmsstr_file_gives_its_zlib_xt_streams() {
    let xt = fake_xt(" (partition)", 1500);
    let mut file = b"SPLMSSTR\x06\x1a\xf9\0\0\0\0\0HEADER".to_vec();
    file.extend(miniz_oxide::deflate::compress_to_vec_zlib(
        b"not XT at all",
        6,
    ));
    file.extend(miniz_oxide::deflate::compress_to_vec_zlib(&xt, 6));
    file.extend(b"\x78\x9c broken");
    assert_eq!(sniff(&file), Format::Splmsstr);
    let extracted = extract(&file).expect("an NX part");
    let found: Vec<(StreamKind, Option<&[u8]>)> = extracted
        .streams
        .iter()
        .map(|s| (s.kind, s.data.as_deref()))
        .collect();
    assert_eq!(found, [(StreamKind::Partition, Some(xt.as_slice()))]);
    assert_eq!(
        extracted.main_stream().map(|s| s.kind),
        Some(StreamKind::Partition)
    );
}

#[test]
fn a_block_of_several_chunks_is_joined() {
    let xt = fake_xt(" (partition)", 2 * CHUNK + 1000);
    let mut partition = framed_block(&xt);
    partition.extend(framed_block(&fake_xt(" (deltas)", 100)));
    let features = [
        b"records".to_vec(),
        framed_block_in(&fake_xt("", 3000), 1024),
    ]
    .concat();
    let display = vec![3u8; 3 * 1000 + 7];
    let display_block = bare_block_in(&display, 1000);
    let sections = [
        ("Contents/Config-0-Partition", partition.as_slice()),
        ("Contents/Config-0-ResolvedFeatures", features.as_slice()),
        ("Contents/DisplayLists__ZLB", display_block.as_slice()),
    ];
    for file in [ole_file(3, &sections), sw2015_file(&sections)] {
        let extracted = extract(&file).expect("a part");
        let sizes: Vec<(&str, u64, Option<usize>)> = extracted
            .streams
            .iter()
            .map(|s| (s.name.as_str(), s.size, s.data.as_ref().map(Vec::len)))
            .collect();
        let feature_len = fake_xt("", 3000).len();
        let deltas_len = fake_xt(" (deltas)", 100).len();
        assert_eq!(
            sizes,
            [
                (
                    "Contents/Config-0-Partition#1",
                    xt.len() as u64,
                    Some(xt.len())
                ),
                (
                    "Contents/Config-0-Partition#2",
                    deltas_len as u64,
                    Some(deltas_len)
                ),
                (
                    "Contents/Config-0-ResolvedFeatures",
                    feature_len as u64,
                    Some(feature_len)
                ),
            ]
        );
        assert_eq!(
            extracted.main_stream().and_then(|s| s.data.as_deref()),
            Some(xt.as_slice())
        );
        let display_section = extracted.section("Contents/DisplayLists").expect("decoded");
        assert_eq!(display_section.data.as_deref(), Some(display.as_slice()));
    }
}

#[test]
fn a_block_without_its_closing_chunk_is_an_issue() {
    let xt = fake_xt(" (partition)", 3000);
    let mut partition = framed_block_in(&xt, 1024);
    partition.truncate(partition.len() - 8);
    let file = sw2015_file(&[("Contents/Config-0-Partition", &partition)]);
    let extracted = extract(&file).expect("a part");
    assert_eq!(extracted.streams.len(), 1);
    assert_eq!(extracted.streams[0].data, None);
    assert!(
        extracted.issues.iter().any(|issue| issue.kind
            == IssueKind::Damaged {
                reason: "the block ends without its closing chunk".to_string()
            }),
        "{:?}",
        extracted.issues
    );
}

// --- limits --------------------------------------------------------------------

#[test]
fn sections_and_streams_over_a_limit_are_listed_without_data() {
    let big_xt = fake_xt(" (partition)", 40_000);
    let small = b"small".to_vec();
    let file = sw2015_file(&[
        ("Contents/Config-0-Partition", &framed_block(&big_xt)),
        ("Header2", &small),
        ("Preview", &vec![1u8; 30_000]),
    ]);
    let options = Options {
        max_stream_bytes: 20_000,
        ..Options::default()
    };
    let extracted = extract_with(&file, &options).expect("a 2015-format file");
    let data: Vec<Option<usize>> = extracted
        .sections
        .iter()
        .map(|s| s.data.as_ref().map(Vec::len))
        .collect();
    let partition_len = framed_block(&big_xt).len();
    assert_eq!(data, [Some(partition_len), Some(small.len()), None]);
    assert_eq!(extracted.streams.len(), 1);
    assert_eq!(extracted.streams[0].data, None);
    assert_eq!(extracted.streams[0].size, big_xt.len() as u64);
    let over: Vec<u64> = extracted
        .issues
        .iter()
        .filter_map(|issue| match issue.kind {
            IssueKind::OverLimit { size } => Some(size),
            _ => None,
        })
        .collect();
    assert_eq!(over, [30_000, big_xt.len() as u64]);
}

#[test]
fn a_stated_size_over_the_limit_is_not_allocated() {
    // A record that states 4 GiB inflated from a few bytes.
    let mut file = sw2015_file(&[("Header2", b"x")]);
    let record = file
        .windows(4)
        .position(|w| w == [0x17, 0x8f, 0x01, 0x4d])
        .expect("the section's record");
    file[record + 22..record + 26].copy_from_slice(&u32::MAX.to_le_bytes());
    let extracted = extract(&file).expect("the record is still listed");
    assert_eq!(extracted.sections.len(), 1);
    assert_eq!(extracted.sections[0].data, None);
    assert!(
        extracted.issues.iter().any(|issue| issue.kind
            == IssueKind::OverLimit {
                size: u64::from(u32::MAX)
            }),
        "{:?}",
        extracted.issues
    );
}

// --- damaged input ---------------------------------------------------------------

/// Every input in `inputs` gives `Ok` or `Err` without panicking.
fn survives(inputs: impl Iterator<Item = Vec<u8>>) -> usize {
    inputs
        .map(|input| usize::from(extract(&input).is_ok()))
        .sum()
}

fn sample_files() -> Vec<Vec<u8>> {
    let part = part_sections(true, true);
    vec![
        sw2015_file(&borrowed(&part)),
        ole_file(3, &borrowed(&part)),
        ole_file(4, &borrowed(&part)),
        fake_xt(" (partition)", 64),
        [
            &b"SPLMSSTR"[..],
            &miniz_oxide::deflate::compress_to_vec_zlib(&fake_xt("", 64), 6),
        ]
        .concat(),
    ]
}

#[test]
fn truncated_files_never_panic() {
    for file in sample_files() {
        let step = (file.len() / 600).max(1);
        let cuts = (0..file.len())
            .step_by(step)
            .map(|len| file[..len].to_vec());
        survives(cuts);
    }
}

#[test]
fn corrupted_files_never_panic() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for file in sample_files() {
        let mut variants = Vec::new();
        for _ in 0..300 {
            let mut bytes = file.clone();
            for _ in 0..1 + next() % 8 {
                let at = (next() % bytes.len() as u64) as usize;
                bytes[at] = match next() % 4 {
                    0 => 0xFF,
                    1 => 0x00,
                    2 => 0xFE,
                    _ => next() as u8,
                };
            }
            variants.push(bytes);
        }
        survives(variants.into_iter());
    }
}

#[test]
fn an_ole_chain_or_directory_that_loops_stops_with_an_issue() {
    let big = vec![5u8; 9000];
    let file = ole_file(3, &[("A", &big), ("B", b"b")]);
    // The FAT is the last sector: point A's third sector back to its first.
    let mut looped = file.clone();
    let fat = looped.len() - 512;
    looped[fat + 8..fat + 12].copy_from_slice(&0u32.to_le_bytes());
    let extracted = extract(&looped).expect("the directory is intact");
    let a = &extracted.sections[0];
    assert_eq!(
        (a.name.as_str(), a.data.as_ref().map(Vec::len)),
        ("A", Some(3 * 512))
    );
    assert!(
        extracted.issues.iter().any(|issue| issue.kind
            == IssueKind::Structure {
                reason: "the sector chain of A loops".to_string()
            }),
        "{:?}",
        extracted.issues
    );

    // Make A (directory entry 1) its own right sibling, which also leaves B
    // out of the tree, and B its own right sibling.
    let directory = file.len() - 1024;
    let mut cyclic = file.clone();
    cyclic[directory + 128 + 72..directory + 128 + 76].copy_from_slice(&1u32.to_le_bytes());
    cyclic[directory + 256 + 72..directory + 256 + 76].copy_from_slice(&2u32.to_le_bytes());
    let extracted = extract(&cyclic).expect("a directory with a loop still reads");
    let names: Vec<&str> = extracted.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["A"]);
}

// --- a real file ---------------------------------------------------------------

#[test]
fn a_solidworks_2016_part() {
    let bytes = golf_test_data::NIST_MTC_CRADA_POLYCARB_WINDOW_SLDPRT.bytes();
    let extracted = extract(&bytes).expect("a SolidWorks part");
    assert_eq!(extracted.format, Format::SolidWorks2015);
    assert_eq!(extracted.document_version, Some(9000));
    assert_eq!(extracted.solidworks_release(), Some(2016));
    assert_eq!(extracted.sections.len(), 48);
    assert!(extracted.sections.iter().all(|s| s.data.is_some()));
    assert_eq!(
        extracted
            .issues
            .iter()
            .map(|i| i.kind.clone())
            .collect::<Vec<_>>(),
        [IssueKind::UnusedRecords { count: 13 }]
    );
    let configurations: Vec<(u32, Option<&str>, bool)> = extracted
        .configurations
        .iter()
        .map(|c| (c.id, c.name.as_deref(), c.active))
        .collect();
    assert_eq!(configurations, [(0, Some("Default"), true)]);
    let found: Vec<(&str, StreamKind, u64)> = extracted
        .streams
        .iter()
        .map(|s| (s.name.as_str(), s.kind, s.size))
        .collect();
    assert_eq!(
        found,
        [
            (
                "Contents/Config-0-GhostPartition",
                StreamKind::GhostPartition,
                962
            ),
            (
                "Contents/Config-0-Partition#1",
                StreamKind::Partition,
                19992
            ),
            ("Contents/Config-0-Partition#2", StreamKind::Deltas, 6818),
        ]
    );
    let main = extracted.main_stream().expect("a part has a main stream");
    assert_eq!(main.name, "Contents/Config-0-Partition#1");
    assert_eq!(
        main.header.schema.as_deref(),
        Some("SCH_2800191_28002_13006")
    );
    assert_eq!(main.data.as_ref().map(Vec::len), Some(19992));
}
