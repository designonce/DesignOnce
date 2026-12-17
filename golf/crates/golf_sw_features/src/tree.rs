/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The feature tree in `Contents/Config-<n>` and `Config-<n>-ResolvedFeatures`.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_xt_extract::Extracted;

use crate::Certainty;
use crate::Issue;
use crate::KeywordList;
use crate::archive::ClassTable;
use crate::archive::Scan;
use crate::archive::TagKind;
use crate::archive::f64_at;
use crate::archive::i32_at;
use crate::archive::read_cstring;
use crate::archive::u16_at;
use crate::archive::u32_at;
use crate::holes::HoleWizard;
use crate::sketch;
use crate::sketch::Sketch;
use crate::threads::CosmeticThread;
use crate::topology;
use crate::topology::FaceRef;
use crate::walk::StreamRead;

/// Bytes between a record's name and its flag byte.
const NAME_PAD: usize = 7;

/// Most input pointers read from one feature block.
const MAX_INPUTS: usize = 64;

/// Largest parameter value accepted (metres or radians).
const MAX_PARAMETER: f64 = 1e6;

/// Classes of features that consume a sketch drawn before them.
const SKETCH_CONSUMERS: &[&str] = &[
    "moExtrusion_c",
    "moICE_c",
    "moCutThin_c",
    "moBossThin_c",
    "moExtruThin_c",
    "moCut_c",
    "moRevolution_c",
    "moRevCut_c",
    "moRevolutionThin_c",
    "moRevCutThin_c",
    "moBoss_c",
    "moSweep_c",
    "moSweepCut_c",
    "moLoft_c",
    "moLoftCut_c",
];

/// The stream of a configuration that a [`Record`] was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamName {
    /// `Contents/Config-<n>`: the part object.
    Configuration,
    /// `Contents/Config-<n>-ResolvedFeatures`.
    ResolvedFeatures,
}

/// How a record's class name was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassSource {
    /// The record starts with a new-class tag: certain.
    NewTag,
    /// The exact reader read the record's tag, or the scanner read it inside an object it read
    /// with its class's description: certain where the map's count is.
    Read,
    /// The class index was looked up in the map as counted by the scanner.
    /// Right when the count is right.
    Counted,
    /// From another record whose `KeyWords` entry has the same element and type.
    Keywords,
    /// Not found: only the index is known.
    Unknown,
}

impl ClassSource {
    /// Whether the class came from a tag the map's count does not decide or one the exact reader
    /// read: [`NewTag`](Self::NewTag) or [`Read`](Self::Read).
    pub fn is_certain(self) -> bool {
        matches!(self, Self::NewTag | Self::Read)
    }
}

/// The tree of one configuration.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeatureTree {
    /// The configuration id, as in `Contents/Config-<n>`.
    pub configuration: u32,
    /// Whether this is the configuration [`golf_xt_extract`] names active.
    pub active: bool,
    /// What the archive reader found in the configuration's two streams.
    pub archive: ArchiveInfo,
    /// Every object that owns a name (features, folders, sketches,
    /// parameters, dimensions), in stream order: `Configuration` first.
    pub records: Vec<Record>,
    /// The Hole Wizard features of the feature stream whose data block was read.
    pub hole_wizards: Vec<HoleWizard>,
    /// The cosmetic thread features of the feature stream whose data was read, inside Hole Wizard
    /// features or not.
    pub cosmetic_threads: Vec<CosmeticThread>,
}

/// What the archive reader found in the two streams.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArchiveInfo {
    /// The name of the `Contents/Config-<n>` section, when there is one with data.
    pub configuration_section: Option<String>,
    /// The name of the `Contents/Config-<n>-ResolvedFeatures` section, when there is one with
    /// data.
    pub features_section: Option<String>,
    /// The size of the `Config-<n>` section's data, in bytes.
    pub configuration_bytes: usize,
    /// The size of the `ResolvedFeatures` section's data, in bytes.
    pub features_bytes: usize,
    /// The map's count after `Config-<n>` as the scanner counted it.
    pub configuration_count: u32,
    /// The u32 that starts `ResolvedFeatures` in 2015-and-later files: the
    /// index of its first class, one more than the count after `Config-<n>`.
    pub features_first_index: Option<u32>,
    /// The u16 count before the first object of `ResolvedFeatures`.
    pub top_level_count: Option<u16>,
    /// Whether `configuration_count + 1 == features_first_index`.
    pub count_confirmed: Option<bool>,
    /// How far the exact reader read `Config-<n>`; `None` without the section or the writer's
    /// document version.
    pub configuration_read: Option<StreamRead>,
    /// How far the exact reader read `ResolvedFeatures`; `None` without the section, the
    /// writer's document version or the top-level count.
    pub features_read: Option<StreamRead>,
    /// The map index of the name class (`moNodeName_c`), when it was found.
    pub name_class: Option<u32>,
    /// Tags of both streams found as new-class tags ([`TagKind::NewClass`]).
    pub new_class_tags: usize,
    /// Tags of both streams found as old-class tags ([`TagKind::OldClass`]).
    pub old_class_tags: usize,
    /// Map indices of both streams added as classes ([`TagKind::Pinned`]).
    pub pinned_tags: usize,
    /// Tag candidates of both streams rejected because they lie inside a double or a time stamp.
    pub rejected_candidates: usize,
    /// SolidWorks zlib blocks (feature bodies as XT) in both streams.
    pub xt_blocks: usize,
    /// Bytes of `ResolvedFeatures` in tags, record names and headers, XT
    /// blocks, and decoded parameters and sketch entities.
    pub features_bytes_structured: usize,
    /// Every class the map holds, with its index.
    pub classes: Vec<(u32, String)>,
}

/// One object that owns a name.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The stream it was read from.
    pub stream: StreamName,
    /// Offset in the stream of the record's tag.
    pub offset: usize,
    /// Offset in the stream of the next record's tag, or the end of the stream.
    pub end: usize,
    /// How the record's tag was found.
    pub tag: TagKind,
    /// The map index of the record's class.
    pub class_index: u32,
    /// The record's own index in the archive's map, as counted.
    pub object_index: u32,
    /// The object pointers at the head of a feature's block (its inputs),
    /// as map indices; an extrusion's one input is the sketch it extrudes.
    pub inputs: Vec<u32>,
    /// The class name, such as `moExtrusion_c`; `None` when it was not found.
    pub class_name: Option<String>,
    /// How [`class_name`](Self::class_name) was found.
    pub class_source: ClassSource,
    /// The name SolidWorks shows for the object.
    pub name: String,
    /// Offset of the name's `CString` in the stream.
    pub name_offset: usize,
    /// The feature id; `None` for objects whose id is -1 (parameters,
    /// dimensions, some planes).
    pub id: Option<i32>,
    /// The byte before the id: `0x40` or `0xc0` in files seen.
    pub flags: u8,
    /// Whether the seven bytes between name and flags were zero.
    pub header_ok: bool,
    /// The last record before this one in the stream that has an id, for
    /// records without one.
    pub owner: Option<usize>,
    /// Index of the joined `KeyWords` feature.
    pub keyword: Option<usize>,
    /// The value of a parameter record: one without an id whose class name contains `Parameter`,
    /// or did not come from a new-class tag. `None` when no finite value of magnitude at most 1e6
    /// is found where parameters keep theirs.
    pub parameter: Option<Parameter>,
    /// The entities of a sketch record: identified by class or `KeyWords`.
    pub sketch: Option<Sketch>,
    /// Indices into [`FeatureTree::records`] of the sketches this feature uses.
    pub profile: Vec<usize>,
    /// How [`profile`](Self::profile) was found: [`Certainty::Likely`] from the feature's input
    /// pointers or from the `DissectableChildren` of its `KeyWords` entry, [`Certainty::Guess`]
    /// from the sketch right before it.
    pub profile_source: Option<Certainty>,
    /// Whether `profile` comes from the input pointers.
    pub profile_from_inputs: bool,
    /// The faces and edges this record names.
    pub face_refs: Vec<FaceRef>,
    /// The record's bytes, `offset..end` of its stream.
    pub raw: Vec<u8>,
}

/// A value decoded from a parameter record.
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    /// What the value measures, from the record's class.
    pub kind: ParameterKind,
    /// Metres for lengths, radians for angles.
    pub value: f64,
    /// Offset of the value in the stream.
    pub offset: usize,
    /// [`Certainty::Guess`] when the class is not known, else [`Certainty::Likely`].
    pub certainty: Certainty,
}

/// What a [`Parameter`] measures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParameterKind {
    /// A length in metres (`moLengthParameter_c`).
    Length,
    /// An angle in radians (`moAngleParameter_c`).
    Angle,
    /// Another `...Parameter...` class, by name.
    Other(String),
    /// Class not known; the value sits where parameters keep theirs.
    Unknown,
}

pub fn read_trees(
    extracted: &Extracted,
    keywords: Option<&KeywordList>,
    active: Option<u32>,
    issues: &mut Vec<Issue>,
) -> Vec<FeatureTree> {
    read_trees_where(extracted, keywords, active, issues, |_| true)
}

/// The tree of configuration `id`, read as [`read_trees`] reads each.
pub(crate) fn read_tree_of(
    extracted: &Extracted,
    keywords: Option<&KeywordList>,
    id: u32,
) -> Option<FeatureTree> {
    read_trees_where(extracted, keywords, Some(id), &mut Vec::new(), |c| c == id).pop()
}

fn read_trees_where(
    extracted: &Extracted,
    keywords: Option<&KeywordList>,
    active: Option<u32>,
    issues: &mut Vec<Issue>,
    wanted: impl Fn(u32) -> bool,
) -> Vec<FeatureTree> {
    let mut by_config: BTreeMap<u32, [Option<usize>; 3]> = BTreeMap::new();
    for (i, section) in extracted.sections.iter().enumerate() {
        let lower = section.name.to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix("contents/config-") else {
            continue;
        };
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let Ok(id) = digits.parse::<u32>() else {
            continue;
        };
        let slot = match &rest[digits.len()..] {
            "" => 0,
            "-resolvedfeatures" => 1,
            "-modelheader" => 2,
            _ => continue,
        };
        by_config.entry(id).or_default()[slot] = Some(i);
    }
    // A file keeps the streams of configurations it no longer lists; `KeyWords` lists the others.
    let ids = keywords
        .map(|k| {
            k.configurations
                .iter()
                .filter_map(|c| c.id)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    let listed = |id: u32| ids.is_empty() || ids.contains(&i64::from(id));
    by_config
        .into_iter()
        .filter(|&(id, _)| wanted(id) && listed(id))
        .map(|(id, [config, features, model_header])| {
            let section = |i: Option<usize>| {
                i.and_then(|i| extracted.sections.get(i))
                    .and_then(|s| s.data.as_deref().map(|d| (s.name.clone(), d)))
            };
            let mut tree = read_tree(
                section(config),
                section(features),
                section(model_header).map(|(_, data)| data),
                extracted.document_version,
                keywords,
                issues,
            );
            tree.configuration = id;
            tree.active = active == Some(id);
            tree
        })
        .collect()
}

/// One stream with the objects read from it.
pub(crate) struct StreamScan<'a> {
    /// Which stream it is.
    pub name: StreamName,
    /// Its bytes.
    pub data: &'a [u8],
    /// Its objects in stream order.
    pub scan: Scan,
}

fn read_tree(
    config: Option<(String, &[u8])>,
    features: Option<(String, &[u8])>,
    model_header: Option<&[u8]>,
    version: Option<u32>,
    keywords: Option<&KeywordList>,
    issues: &mut Vec<Issue>,
) -> FeatureTree {
    let mut info = ArchiveInfo::default();
    let mut table = ClassTable::new();
    let mut streams: Vec<StreamScan<'_>> = Vec::new();
    let mut name_class = None;
    let mut has_trailer = false;
    if let Some((name, data)) = &config {
        info.configuration_section = Some(name.clone());
        info.configuration_bytes = data.len();
        let walked = crate::walk::configuration(
            data,
            model_header,
            version,
            &mut table,
            name_class_in(data, 0),
        );
        name_class = name_class_in(data, 0).or_else(|| table.index_of("moNodeName_c"));
        has_trailer =
            version.is_some_and(|v| crate::walk::feature_trailer(data, &walked.scan, &table, v));
        info.configuration_read = walked.read;
        streams.push(StreamScan {
            name: StreamName::Configuration,
            data,
            scan: walked.scan,
        });
    }
    info.configuration_count = table.count();
    if let Some((name, data)) = &features {
        info.features_section = Some(name.clone());
        info.features_bytes = data.len();
        let body = if data.get(6..8) == Some(&[0xFF, 0xFF][..]) {
            info.features_first_index = u32_at(data, 0);
            info.top_level_count = u16_at(data, 4);
            6
        } else if data.get(2..4) == Some(&[0xFF, 0xFF][..]) {
            info.top_level_count = u16_at(data, 0);
            2
        } else {
            0
        };
        if let Some(first) = info.features_first_index.filter(|f| *f > 0) {
            let confirmed = info.configuration_count + 1 == first;
            info.count_confirmed = Some(confirmed);
            if !confirmed {
                issues.push(Issue {
                    section: info.configuration_section.clone(),
                    message: format!(
                        "counted {} map entries, ResolvedFeatures starts at {first}",
                        info.configuration_count
                    ),
                });
            }
            let bound = info.configuration_count as usize + info.configuration_bytes / 2 + 16;
            if (first as usize) <= bound {
                table.resize_to(first - 1);
            }
        }
        let name_class = name_class
            .filter(|n| table.is_class(*n))
            .or_else(|| name_class_in(data, body));
        if let Some(n) = name_class {
            table.set_class(n, "moNodeName_c");
        }
        // Without the count's u16, the stream is not read exactly.
        let version = version.filter(|_| body > 0);
        let walked = crate::walk::features(
            data,
            body.saturating_sub(2),
            version,
            &mut table,
            name_class,
            has_trailer,
        );
        info.features_read = walked.read;
        streams.push(StreamScan {
            name: StreamName::ResolvedFeatures,
            data,
            scan: walked.scan,
        });
        info.name_class = name_class;
    }
    if info.name_class.is_none() {
        info.name_class = name_class;
    }
    for s in &streams {
        info.new_class_tags += s
            .scan
            .objects
            .iter()
            .filter(|o| o.kind == TagKind::NewClass)
            .count();
        info.old_class_tags += s
            .scan
            .objects
            .iter()
            .filter(|o| o.kind == TagKind::OldClass)
            .count();
        info.pinned_tags += s.scan.pinned;
        info.rejected_candidates += s.scan.rejected;
        info.xt_blocks += s.scan.blocks.len();
    }
    info.classes = (1..=table.count())
        .filter_map(|i| table.class_name(i).map(|n| (i, n.to_string())))
        .collect();
    let mut records = Vec::new();
    for s in &streams {
        records.extend(stream_records(s, &table, info.name_class, version));
    }
    resolve_owners(&mut records);
    join_keywords(&mut records, keywords);
    resolve_classes(&mut records, keywords);
    for r in records.iter_mut() {
        r.parameter = parameter(r, version);
    }
    decode_sketches(&mut records, &streams, version, keywords);
    attach_face_refs(&mut records, &streams, &table);
    infer_profiles(&mut records, keywords);
    info.features_bytes_structured = structured_bytes(&records, &streams);
    let stream = feature_stream(&records);
    let mut threads = crate::threads::cosmetic_thread_records(&records, stream, keywords);
    let cosmetic_threads =
        crate::threads::cosmetic_threads(&records, &streams, &table, version, stream, &threads);
    for thread in &cosmetic_threads {
        threads[thread.record] = true;
    }
    let hole_wizards =
        crate::holes::hole_wizards(&records, keywords, &threads, &streams, &table, version);
    FeatureTree {
        configuration: 0,
        active: false,
        archive: info,
        records,
        hole_wizards,
        cosmetic_threads,
    }
}

/// The index of the name class from the data alone: the commonest top-bit
/// u16 that follows a new-class tag and is followed by a `CString`.
fn name_class_in(data: &[u8], from: usize) -> Option<u32> {
    let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
    let mut pos = from;
    while pos + 6 < data.len() {
        let Some((_, _, end)) = crate::archive::new_class_tag(data, pos) else {
            pos += 1;
            continue;
        };
        if let Some(v) = u16_at(data, end).filter(|v| {
            v & 0x8000 != 0
                && *v != 0xFFFF
                && data.get(end + 2..end + 5) == Some(&[0xFF, 0xFE, 0xFF][..])
        }) {
            *counts.entry(u32::from(v & 0x7FFF)).or_default() += 1;
        }
        pos = end;
    }
    counts.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c)
}

fn stream_records(
    s: &StreamScan<'_>,
    table: &ClassTable,
    name_class: Option<u32>,
    version: Option<u32>,
) -> Vec<Record> {
    let Some(name_class) = name_class else {
        return Vec::new();
    };
    let objects = &s.scan.objects;
    let mut out: Vec<Record> = objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.class == name_class && o.kind != TagKind::NewClass)
        .filter_map(|(i, name_tag)| {
            let owner = objects.get(i.checked_sub(1)?)?;
            if owner.data != name_tag.offset {
                return None;
            }
            let (name, end) = read_cstring(s.data, name_tag.data)?;
            let header_ok = s
                .data
                .get(end..end + NAME_PAD)
                .is_some_and(|b| b.iter().all(|x| *x == 0));
            let flags = *s.data.get(end + NAME_PAD)?;
            let id = i32_at(s.data, end + NAME_PAD + 1)?;
            let class_name = table.class_name(owner.class).map(str::to_string);
            Some(Record {
                stream: s.name,
                offset: owner.offset,
                end: s.data.len(),
                tag: owner.kind,
                class_index: owner.class,
                object_index: owner.index,
                inputs: inputs(s.data, end, version),
                class_source: match (owner.kind, &class_name) {
                    (TagKind::NewClass, _) => ClassSource::NewTag,
                    (TagKind::Read, Some(_)) => ClassSource::Read,
                    (_, Some(_)) => ClassSource::Counted,
                    (_, None) => ClassSource::Unknown,
                },
                class_name,
                name,
                name_offset: name_tag.data,
                id: (id != -1).then_some(id),
                flags,
                header_ok,
                owner: None,
                keyword: None,
                parameter: None,
                sketch: None,
                profile: Vec::new(),
                profile_source: None,
                profile_from_inputs: false,
                face_refs: Vec::new(),
                raw: Vec::new(),
            })
        })
        .collect();
    let starts: Vec<usize> = out.iter().map(|r| r.offset).collect();
    for (k, r) in out.iter_mut().enumerate() {
        r.end = starts.get(k + 1).copied().unwrap_or(s.data.len());
        r.raw = s.data.get(r.offset..r.end).unwrap_or_default().to_vec();
    }
    out
}

/// `ResolvedFeatures` when it has records, else `Configuration` (files
/// before 2011 keep the tree there).
pub(crate) fn feature_stream(records: &[Record]) -> StreamName {
    match records
        .iter()
        .any(|r| r.stream == StreamName::ResolvedFeatures)
    {
        true => StreamName::ResolvedFeatures,
        false => StreamName::Configuration,
    }
}

impl FeatureTree {
    /// The stream that holds the feature tree: `ResolvedFeatures` when it has
    /// records, else `Configuration` (files before 2011).
    pub fn feature_stream(&self) -> StreamName {
        feature_stream(&self.records)
    }
}

// The named header gained one word in version 6000. Newer headers
// can also carry a CString before the input list.
fn input_count(data: &[u8], name_end: usize, version: Option<u32>) -> Option<usize> {
    let at = name_end
        + if version.is_some_and(|v| v < 6000) {
            12
        } else {
            16
        };
    let end = read_cstring(data, at).map_or(at, |(_, e)| e);
    (u32_at(data, end)? == 0).then_some(end + 6)
}

fn inputs(data: &[u8], name_end: usize, version: Option<u32>) -> Vec<u32> {
    let Some(count) = input_count(data, name_end, version) else {
        return Vec::new();
    };
    let n = usize::from(u16_at(data, count).unwrap_or(0));
    (0..n.min(MAX_INPUTS))
        .map_while(|k| u16_at(data, count + 2 + 2 * k))
        .take_while(|v| *v != 0 && v & 0x8000 == 0)
        .map(u32::from)
        .collect()
}

// An input may introduce an object. Its name ends the parent record
// before all input slots have been filled.
pub(crate) fn inline_input(r: &Record, version: Option<u32>) -> bool {
    let Some((_, end)) = read_cstring(&r.raw, r.name_offset.saturating_sub(r.offset)) else {
        return false;
    };
    let Some(at) = input_count(&r.raw, end, version) else {
        return false;
    };
    let filled = r.inputs.len();
    at + 2 + 2 * filled == r.raw.len()
        && u16_at(&r.raw, at).is_some_and(|n| usize::from(n) > filled)
}

fn resolve_owners(records: &mut [Record]) {
    let mut last: Option<(StreamName, usize)> = None;
    for (i, r) in records.iter_mut().enumerate() {
        let stream = r.stream;
        if r.id.is_some() {
            last = Some((stream, i));
        } else {
            r.owner = last.filter(|(s, _)| *s == stream).map(|(_, k)| k);
        }
    }
}

fn join_keywords(records: &mut [Record], keywords: Option<&KeywordList>) {
    let Some(keywords) = keywords else { return };
    let by_id: BTreeMap<i64, usize> = keywords
        .features
        .iter()
        .enumerate()
        .filter_map(|(i, f)| f.id.map(|id| (id, i)))
        .collect();
    for r in records
        .iter_mut()
        .filter(|r| r.stream == StreamName::ResolvedFeatures)
    {
        r.keyword = r.id.and_then(|id| by_id.get(&i64::from(id)).copied());
    }
    // Configuration-stream records with ids that ResolvedFeatures lacks.
    let seen: BTreeSet<i32> = records
        .iter()
        .filter(|r| r.stream == StreamName::ResolvedFeatures)
        .filter_map(|r| r.id)
        .collect();
    for r in records
        .iter_mut()
        .filter(|r| r.stream == StreamName::Configuration)
    {
        if r.id.is_some_and(|id| !seen.contains(&id)) {
            r.keyword = r.id.and_then(|id| by_id.get(&i64::from(id)).copied());
        }
    }
}

/// Names the classes the map could not, from other records with the same
/// `KeyWords` element and type. A counted class is dropped first where the
/// records with new-class tags give the record's element and type only other
/// classes: the count has drifted, and the tag's index, the writer's, lands on
/// another class.
fn resolve_classes(records: &mut [Record], keywords: Option<&KeywordList>) {
    let Some(keywords) = keywords else { return };
    let key = |r: &Record| {
        let f = keywords.features.get(r.keyword?)?;
        Some((f.element.clone(), f.feature_type.clone()))
    };
    let mut by_key: BTreeMap<(String, Option<String>), BTreeMap<String, usize>> = BTreeMap::new();
    for r in records.iter().filter(|r| r.class_source.is_certain()) {
        if let (Some(k), Some(n)) = (key(r), &r.class_name) {
            *by_key.entry(k).or_default().entry(n.clone()).or_default() += 1;
        }
    }
    for r in records
        .iter_mut()
        .filter(|r| r.class_source == ClassSource::Counted)
    {
        let contradicted = key(r).is_some_and(|k| {
            r.class_name
                .as_ref()
                .is_some_and(|n| by_key.get(&k).is_some_and(|names| !names.contains_key(n)))
        });
        if contradicted {
            r.class_name = None;
            r.class_source = ClassSource::Unknown;
        }
    }
    for r in records
        .iter_mut()
        .filter(|r| r.class_source == ClassSource::Unknown)
    {
        let found = key(r)
            .and_then(|k| by_key.get(&k))
            .filter(|names| names.len() == 1)
            .and_then(|names| names.keys().next().cloned());
        if let Some(name) = found {
            r.class_name = Some(name);
            r.class_source = ClassSource::Keywords;
        }
    }
}

fn parameter(r: &Record, version: Option<u32>) -> Option<Parameter> {
    if r.id.is_some() {
        return None;
    }
    let kind = match r.class_name.as_deref() {
        Some("moLengthParameter_c") => ParameterKind::Length,
        Some("moAngleParameter_c") => ParameterKind::Angle,
        Some(n) if n.contains("Parameter") => ParameterKind::Other(n.to_string()),
        // A counted class may be wrong when the count drifted.
        Some(_) if r.class_source.is_certain() => return None,
        _ => ParameterKind::Unknown,
    };
    let at = parameter_offset(r, version)?;
    let value = f64_at(&r.raw, at)?;
    if !value.is_finite() || value.abs() > MAX_PARAMETER {
        return None;
    }
    let certainty = match kind {
        ParameterKind::Unknown => Certainty::Guess,
        _ => Certainty::Likely,
    };
    Some(Parameter {
        kind,
        value,
        offset: r.offset + at,
        certainty,
    })
}

pub(crate) fn parameter_offset(r: &Record, version: Option<u32>) -> Option<usize> {
    let (_, end) = read_cstring(&r.raw, r.name_offset.checked_sub(r.offset)?)?;
    let after_id = end + NAME_PAD + 1 + 4;
    Some(match read_cstring(&r.raw, after_id + 4) {
        Some((_, e)) if r.raw.get(after_id..after_id + 4) == Some(&[0; 4][..]) => e + 2,
        _ if version.is_some_and(|v| v >= 6000) || version.is_none() => after_id + 6,
        _ => after_id + 2,
    })
}

pub(crate) fn is_sketch(r: &Record, keywords: Option<&KeywordList>) -> bool {
    r.class_name
        .as_deref()
        .is_some_and(|n| n.contains("ProfileFeature") && n != "moOriginProfileFeature_c")
        || keywords
            .and_then(|k| k.features.get(r.keyword?))
            .is_some_and(|f| {
                f.element == "Sketch" && r.class_name.as_deref() != Some("moOriginProfileFeature_c")
            })
}

fn decode_sketches(
    records: &mut [Record],
    streams: &[StreamScan<'_>],
    version: Option<u32>,
    keywords: Option<&KeywordList>,
) {
    let starts: Vec<(StreamName, usize, bool)> = records
        .iter()
        .map(|r| (r.stream, r.offset, r.id.is_some()))
        .collect();
    for (i, r) in records.iter_mut().enumerate() {
        if !is_sketch(r, keywords) && r.class_name.as_deref() != Some("moOriginProfileFeature_c") {
            continue;
        }
        let Some(s) = streams.iter().find(|s| s.name == r.stream) else {
            continue;
        };
        let end = starts
            .iter()
            .skip(i + 1)
            .find(|(st, _, has_id)| *st == r.stream && *has_id)
            .map_or(s.data.len(), |(_, o, _)| *o);
        r.sketch = sketch::decode(s.data, r.offset, end, version);
    }
}

fn attach_face_refs(records: &mut [Record], streams: &[StreamScan<'_>], table: &ClassTable) {
    for s in streams {
        for face in topology::face_refs(s.data, &s.scan, table) {
            let holder = records
                .iter()
                .rposition(|r| r.stream == s.name && r.offset <= face.offset && r.id.is_some());
            if let Some(h) = holder {
                records[h].face_refs.push(face);
            }
        }
    }
}

pub(crate) fn consumes_sketch(r: &Record, keywords: Option<&KeywordList>) -> bool {
    r.class_name
        .as_deref()
        .is_some_and(|n| SKETCH_CONSUMERS.contains(&n))
        || keywords
            .and_then(|k| k.features.get(r.keyword?))
            .is_some_and(|k| matches!(k.element.as_str(), "Extrusion" | "Cut"))
}

fn infer_profiles(records: &mut [Record], keywords: Option<&KeywordList>) {
    let stream = feature_stream(records);
    let features: Vec<usize> = (0..records.len())
        .filter(|&i| records[i].id.is_some() && records[i].stream == stream)
        .collect();
    let by_id: BTreeMap<i32, usize> = features
        .iter()
        .filter_map(|&i| Some((records[i].id?, i)))
        .collect();
    let mut used: BTreeSet<usize> = BTreeSet::new();
    for (k, &i) in features.iter().enumerate() {
        let children: Option<Vec<usize>> = keywords
            .and_then(|kw| kw.features.get(records[i].keyword?))
            .and_then(|f| {
                f.attributes
                    .iter()
                    .find(|(n, _)| n == "DissectableChildren")
            })
            .map(|(_, v)| {
                v.split(',')
                    .filter_map(|x| x.trim().parse::<i32>().ok())
                    .filter_map(|id| by_id.get(&id).copied())
                    .filter(|&c| is_sketch(&records[c], keywords))
                    .collect()
            });
        let from_inputs: Vec<usize> = records[i]
            .inputs
            .iter()
            .filter_map(|&p| {
                // An input is an object written before the feature.
                records[..i]
                    .iter()
                    .position(|r| r.object_index == p && is_sketch(r, keywords))
            })
            .collect();
        if !from_inputs.is_empty() {
            used.extend(from_inputs.iter().copied());
            records[i].profile = from_inputs;
            records[i].profile_source = Some(Certainty::Likely);
            records[i].profile_from_inputs = true;
            continue;
        }
        if let Some(children) = children.filter(|c| !c.is_empty()) {
            used.extend(children.iter().copied());
            records[i].profile = children;
            records[i].profile_source = Some(Certainty::Likely);
            continue;
        }
        let Some(&prev) = k.checked_sub(1).and_then(|p| features.get(p)) else {
            continue;
        };
        if consumes_sketch(&records[i], keywords)
            && is_sketch(&records[prev], keywords)
            && !used.contains(&prev)
        {
            used.insert(prev);
            records[i].profile = vec![prev];
            records[i].profile_source = Some(Certainty::Guess);
        }
    }
}

fn structured_bytes(records: &[Record], streams: &[StreamScan<'_>]) -> usize {
    let Some(s) = streams
        .iter()
        .find(|s| s.name == StreamName::ResolvedFeatures)
    else {
        return 0;
    };
    let tags: usize = s.scan.objects.iter().map(|o| o.data - o.offset).sum();
    let blocks: usize = s.scan.blocks.iter().map(|b| b.len() + 4).sum();
    let named: usize = records
        .iter()
        .filter(|r| r.stream == StreamName::ResolvedFeatures)
        .map(|r| {
            let at = r.name_offset - r.offset;
            let header = read_cstring(&r.raw, at).map_or(0, |(_, e)| e - at + NAME_PAD + 5);
            let parameter = r.parameter.as_ref().map_or(0, |_| 8);
            let sketch = r.sketch.as_ref().map_or(0, |sk| {
                // id, common block and the coordinates or indices
                (sk.points.len() + sk.lines.len()) * 4
                    + (sk.points.len() * 18)
                    + (sk.lines.len() * 6)
                    + (sk.points.len() + sk.lines.len()) * 66
            });
            header + parameter + sketch
        })
        .sum();
    (tags + blocks + named).min(s.data.len())
}
