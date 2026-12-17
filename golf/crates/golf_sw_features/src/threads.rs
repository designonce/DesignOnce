/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The data of each cosmetic thread feature: the cylinder it is on, its side, how far it runs,
//! and its standard and size.

use std::collections::BTreeSet;

use golf_xt_extract::Extracted;

use crate::ClassSource;
use crate::HoleThread;
use crate::HoleWizard;
use crate::KeywordList;
use crate::Record;
use crate::StreamName;
use crate::archive::ClassTable;
use crate::archive::Reader;
use crate::classes::ThreadData;
use crate::classes::ThreadHead;
use crate::classes::ThreadText;
use crate::holes::ThreadLength;
use crate::tree::StreamScan;

/// The classes of cosmetic thread features: one the user or a Hole Wizard hole adds
/// (`moCosmeticThread_c`), a copy a pattern or mirror makes (`moDerivedCosmeticThread_c`), and
/// `moCThreadInstanceId_c`, which 2014 files use for the threads of holes.
pub(crate) const COSMETIC_THREAD_CLASSES: [&str; 3] = [
    "moCosmeticThread_c",
    "moDerivedCosmeticThread_c",
    "moCThreadInstanceId_c",
];

/// A direction SolidWorks writes is a unit vector within this: it writes about 16 significant
/// digits.
const UNIT_TOLERANCE: f64 = 1e-9;

/// `5 * sqrt(3) / 8`: an ISO metric thread's minor diameter is its major diameter less this
/// times its pitch (ISO 68-1).
const ISO_MINOR_PER_PITCH: f64 = 1.082_531_754_730_548_4;

/// The coarse and fine pitches of ISO 261, in millimetres.
const ISO_PITCHES: [f64; 24] = [
    0.2, 0.25, 0.3, 0.35, 0.4, 0.45, 0.5, 0.6, 0.7, 0.75, 0.8, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
    3.5, 4.0, 4.5, 5.0, 5.5, 6.0,
];

/// How far a minor diameter SolidWorks shows may be from the value it stores, in millimetres:
/// half the last digit of a diameter shown to three decimals.
const MINOR_ROUNDING: f64 = 0.5e-3;

/// How far a major diameter may be from a whole tenth of a millimetre and still be read as one,
/// in millimetres: half the last digit of a radius written in metres to nine decimals.
const MAJOR_ROUNDING: f64 = 0.5e-6;

/// How far a cosmetic thread runs from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThreadEnd {
    /// This many metres.
    Blind(f64),
    /// To the end of the cylinder.
    Through,
    /// To the next face the thread meets; for one cylinder, its end.
    UpToNext,
}

/// One cosmetic thread feature's data.
#[derive(Clone, Debug, PartialEq)]
pub struct CosmeticThread {
    /// Index into [`FeatureTree::records`](crate::FeatureTree::records) of the feature.
    pub record: usize,
    /// Offset in the feature's stream of the data's header.
    pub offset: usize,
    /// How far the thread runs.
    pub end: ThreadEnd,
    /// The thread's depth across the axis, in metres: half the difference of its major and minor
    /// diameters.
    pub thread_depth: f64,
    /// Whether the thread is inside a hole; else it is on a shaft.
    pub internal: bool,
    /// The radius of the cylinder the thread is on, in metres.
    pub radius: f64,
    /// The point on the cylinder's axis where the thread starts, in metres.
    pub start: [f64; 3],
    /// The unit direction along the axis in which the thread runs.
    pub direction: [f64; 3],
    /// The standard, such as `ISO` or `ANSI Metric`; empty for a thread with no standard.
    pub standard: String,
    /// The thread type within the standard, in the language of the SolidWorks that wrote it, such
    /// as `Machine Threads` or `Makine Dişleri`.
    pub kind: String,
    /// The size, such as `M10`, `M4x0.7` or `G1/2`.
    pub size: String,
    /// What SolidWorks says of the thread, such as `M10 Machine Threads` or, for the thread of a
    /// Hole Wizard hole, the hole's description; may be empty.
    pub description: String,
}

impl CosmeticThread {
    /// The major diameter, in metres: the cylinder's for a thread on a shaft, the cylinder's and
    /// twice the thread depth for one inside a hole.
    pub fn major_diameter(&self) -> f64 {
        match self.internal {
            true => 2. * (self.radius + self.thread_depth),
            false => 2. * self.radius,
        }
    }

    /// The minor diameter, in metres.
    pub fn minor_diameter(&self) -> f64 {
        self.major_diameter() - 2. * self.thread_depth
    }

    /// How far the thread runs, as a tapped hole's thread would: `None` for a blind thread of
    /// length 0, which SolidWorks cannot draw.
    pub fn length(&self) -> Option<ThreadLength> {
        match self.end {
            ThreadEnd::Blind(length) if length > 0. => Some(ThreadLength::Blind(length)),
            ThreadEnd::Blind(_) => None,
            ThreadEnd::Through | ThreadEnd::UpToNext => Some(ThreadLength::Through),
        }
    }

    /// The size the thread's standard gives it; `None` for a thread with no standard.
    pub fn designation(&self) -> Option<&str> {
        (!self.standard.is_empty() && !self.size.is_empty()).then_some(self.size.as_str())
    }

    /// An ISO metric designation, such as `M4x0.7`, for a thread with no standard whose major
    /// diameter is a whole tenth of a millimetre and whose minor diameter is the ISO 68-1 basic
    /// minor diameter of an ISO 261 pitch, to the three decimals SolidWorks shows.
    pub fn metric_designation(&self) -> Option<String> {
        if !self.standard.is_empty() {
            return None;
        }
        let major = self.major_diameter() * 1000.;
        let tenths = (major * 10.).round();
        if tenths <= 0. || (major - tenths / 10.).abs() > MAJOR_ROUNDING {
            return None;
        }
        let pitch = 2000. * self.thread_depth / ISO_MINOR_PER_PITCH;
        let iso = ISO_PITCHES
            .into_iter()
            .find(|p| (pitch - p).abs() * ISO_MINOR_PER_PITCH <= MINOR_ROUNDING)?;
        Some(format!("M{}x{iso}", tenths / 10.))
    }
}

/// A cosmetic thread outside a Hole Wizard feature, as golf needs it to put a thread on the
/// cylinder's faces.
#[derive(Clone, Debug, PartialEq)]
pub struct StandaloneThread {
    /// The cosmetic thread feature's id.
    pub feature_id: i32,
    /// The feature's name.
    pub name: String,
    /// The thread designation: [`CosmeticThread::designation`], else that of the tapped hole whose
    /// faces the feature names (as a pattern's copy of the hole's thread does), else
    /// [`CosmeticThread::metric_designation`]; `None` when none gives one.
    pub designation: Option<String>,
    /// What SolidWorks says of the thread, such as `M10 Machine Threads (ISO)`, or of that hole;
    /// the feature's name for a thread with neither.
    pub callout: String,
    /// The thread's data.
    pub thread: CosmeticThread,
    /// How far the thread runs; `None` for a blind thread of length 0.
    pub length: Option<ThreadLength>,
}

/// The threads of a part's active configuration.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartThreads {
    /// One for each tapped hole with a designation.
    pub holes: Vec<HoleThread>,
    /// One for each cosmetic thread outside a Hole Wizard feature.
    pub standalone: Vec<StandaloneThread>,
}

/// The threads of the active configuration's tapped holes and cosmetic threads.
pub fn threads(extracted: &Extracted) -> PartThreads {
    let keywords = extracted
        .sections
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case("swXmlContents/KeyWords"))
        .and_then(|s| s.data.as_deref())
        .and_then(crate::keywords::parse);
    let Some(active) = extracted.active_configuration().map(|c| c.id) else {
        return PartThreads::default();
    };
    let Some(tree) = crate::tree::read_tree_of(extracted, keywords.as_ref(), active) else {
        return PartThreads::default();
    };
    let holes = tree
        .hole_wizards
        .iter()
        .filter_map(|hole| hole.hole_thread(&tree.records, &tree.cosmetic_threads))
        .collect();
    let standalone = tree
        .cosmetic_threads
        .iter()
        .filter(|t| {
            !tree
                .hole_wizards
                .iter()
                .any(|h| h.cosmetic_threads.contains(&t.record))
        })
        .filter_map(|thread| {
            let record = &tree.records[thread.record];
            // A pattern or mirror copy of a hole's thread names the hole's faces.
            let hole = tree
                .hole_wizards
                .iter()
                .filter(|h| h.is_tapped())
                .find(|h| {
                    tree.records[h.record].id.is_some_and(|id| {
                        record
                            .face_refs
                            .iter()
                            .flat_map(|f| &f.parts)
                            .any(|p| p.feature_id == id)
                    })
                });
            let label = match thread.description.is_empty() {
                true => &thread.size,
                false => &thread.description,
            };
            let callout = match (thread.standard.is_empty(), hole) {
                (false, _) => format!("{label} ({})", thread.standard),
                (true, Some(h)) => format!("{} ({}, {})", h.description, h.standard, h.thread),
                (true, None) => record.name.clone(),
            };
            Some(StandaloneThread {
                feature_id: record.id?,
                name: record.name.clone(),
                designation: thread
                    .designation()
                    .map(str::to_owned)
                    .or_else(|| hole.and_then(HoleWizard::designation))
                    .or_else(|| thread.metric_designation()),
                callout,
                thread: thread.clone(),
                length: thread.length(),
            })
        })
        .collect();
    PartThreads { holes, standalone }
}

/// Whether each record is a cosmetic thread feature of `stream`: a record with an id whose class
/// is a cosmetic thread class, or whose class did not come from a new-class tag and whose
/// `KeyWords` element and type are those of a cosmetic thread whose class did. Records of unknown
/// class whose data reads ([`cosmetic_threads`]) are cosmetic threads too.
pub(crate) fn cosmetic_thread_records(
    records: &[Record],
    stream: StreamName,
    keywords: Option<&KeywordList>,
) -> Vec<bool> {
    let key = |r: &Record| {
        let f = keywords?.features.get(r.keyword?)?;
        Some((f.element.as_str(), f.feature_type.as_deref()))
    };
    let named = |r: &Record| {
        r.class_name
            .as_deref()
            .is_some_and(|c| COSMETIC_THREAD_CLASSES.contains(&c))
    };
    let keys = records
        .iter()
        .filter(|r| r.class_source.is_certain() && named(r))
        .filter_map(key)
        .collect::<BTreeSet<_>>();
    records
        .iter()
        .map(|r| {
            r.stream == stream
                && r.id.is_some()
                && match r.class_source {
                    ClassSource::NewTag | ClassSource::Read => named(r),
                    _ => named(r) || key(r).is_some_and(|k| keys.contains(&k)),
                }
        })
        .collect()
}

/// The data of the cosmetic thread features among `records` (`threads[i]` for each record), and
/// of the records of `stream` with an id and an unknown class: from the first `moCThreadData_c`
/// object between the record and the next record with an id whose fields read and hold a thread.
/// Where no such object's tag names that class, as when the scanner's map count is wrong, the
/// fields are read after each byte that can end an old-class tag, in order.
pub(crate) fn cosmetic_threads(
    records: &[Record],
    streams: &[StreamScan<'_>],
    table: &ClassTable,
    version: Option<u32>,
    stream: StreamName,
    threads: &[bool],
) -> Vec<CosmeticThread> {
    records
        .iter()
        .enumerate()
        .filter(|&(i, r)| {
            threads[i]
                || (r.stream == stream && r.id.is_some() && r.class_source == ClassSource::Unknown)
        })
        .filter_map(|(i, record)| {
            let last = records[i + 1..]
                .iter()
                .position(|r| r.stream != record.stream || r.id.is_some())
                .map_or(records.len(), |k| i + 1 + k);
            // Records of one stream are contiguous.
            let end = records[last - 1].end;
            let s = streams.iter().find(|s| s.name == record.stream)?;
            let tagged = s
                .scan
                .objects
                .iter()
                .filter(|o| {
                    (record.offset..end).contains(&o.offset)
                        && table.class_name(o.class) == Some(ThreadData::CLASS)
                })
                .map(|o| o.data);
            // Where the scanner's count is wrong, the data's old-class tag names another class
            // or none: then each place after a tag-shaped u16 is tried.
            let untagged = (record.offset + 2..end).filter(|&at| {
                s.data[at - 1] & 0x80 != 0 || s.data[..at].ends_with(ThreadData::CLASS.as_bytes())
            });
            let mut thread = tagged
                .chain(untagged)
                .find_map(|at| data(s.data, at, version))?;
            thread.record = i;
            Some(thread)
        })
        .collect()
}

/// The data whose first field is at `at`, read with [`ThreadHead`] and, for a thread without
/// instances, [`ThreadText`]. `None` where the head does not read or does not hold a thread: an
/// end other than blind, through or up to next, a side other than 0 or 1, a negative length, a
/// depth or radius that is not positive, a direction that is not a unit vector, or a shaft
/// thread at least as deep as its radius. The strings are empty where the text does not read.
fn data(bytes: &[u8], at: usize, version: Option<u32>) -> Option<CosmeticThread> {
    let mut r = Reader::new(
        bytes,
        at,
        version.unwrap_or_default(),
        ClassTable::default(),
        crate::classes::describe,
    );
    let head = ThreadHead::read(&mut r).ok()?;
    let finite = |v: &f64| v.is_finite();
    let length = Some(head.length).filter(|l| finite(l) && *l >= 0.)?;
    let end = match head.end {
        0 => ThreadEnd::Blind(length),
        1 => ThreadEnd::Through,
        2 => ThreadEnd::UpToNext,
        _ => return None,
    };
    let internal = match head.internal {
        0 => false,
        1 => true,
        _ => return None,
    };
    let thread_depth = Some(head.depth).filter(|d| finite(d) && *d > 0.)?;
    let radius = Some(head.radius).filter(|r| finite(r) && *r > 0.)?;
    let [direction, start] = [head.direction, head.start[0]];
    let norm = direction.iter().map(|d| d * d).sum::<f64>().sqrt();
    if !start.iter().chain(&direction).all(finite)
        || (norm - 1.).abs() > UNIT_TOLERANCE
        || (!internal && thread_depth >= radius)
    {
        return None;
    }
    let text = (head.instances == 0 && version.is_some())
        .then(|| ThreadText::read(&mut r).ok())
        .flatten();
    let [standard, kind, size, description] = text
        .map(|t| [t.standard, t.kind, t.size, t.description])
        .unwrap_or_default();
    Some(CosmeticThread {
        record: 0,
        offset: at,
        end,
        thread_depth,
        internal,
        radius,
        start,
        direction,
        standard,
        kind,
        size,
        description,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Document versions of 2018, 2019, 2021 and 2022, which write the text differently.
    const VERSIONS: [u32; 4] = [11000, 12000, 14000, 15000];

    /// The data of a thread `length` long on a shaft of `radius`, after an old-class tag, written
    /// as document version `version` writes it, with the four strings.
    fn written(
        end: u8,
        length: f64,
        radius: f64,
        depth: f64,
        strings: [&str; 4],
        version: u32,
    ) -> Vec<u8> {
        let mut b = vec![0x12, 0x80];
        b.extend([1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, end]);
        for v in [depth, length, 0.006] {
            b.extend(v.to_le_bytes());
        }
        b.extend([0; 4]);
        let start = [length, 0., 0.];
        b.extend(length.to_le_bytes());
        for v in [
            [length, 0., -radius],
            [0., 0., -radius],
            start,
            start,
            [-1., 0., 0.],
        ]
        .into_iter()
        .flatten()
        .chain([radius])
        {
            b.extend(v.to_le_bytes());
        }
        b.extend([0; 12]);
        b.extend([1, 9, 3, 0]);
        b.extend([0; 40]);
        // No instances; then the text, with no extra values and one f64 after the flag.
        b.extend([0; 4]);
        b.extend([0; 4]);
        b.extend([0; 8]);
        b.push(0);
        b.extend([0; 8]);
        let [standard, kind, size, description] = strings;
        for s in [standard, kind, size] {
            b.extend(cstring(s));
            b.extend((-2i32).to_le_bytes());
        }
        if version >= 12000 {
            b.extend(cstring(""));
        }
        if version >= 14000 {
            b.extend([0; 32]);
        }
        if version >= 15000 {
            b.extend([0; 4]);
        }
        b.extend(cstring(description));
        b
    }

    /// `s` as a short `CString`.
    fn cstring(s: &str) -> Vec<u8> {
        let mut b = vec![0xFF, 0xFE, 0xFF, s.encode_utf16().count() as u8];
        b.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        b
    }

    #[test]
    fn the_description_reads_after_the_fields_each_version_adds() {
        let strings = [
            "ISO",
            "Filetages mécaniques",
            "M1.6",
            "M1.6 Filetages mécaniques",
        ];
        for version in VERSIONS {
            let bytes = written(1, 0.004, 0.0008, 0.0001, strings, version);
            let mut r = Reader::new(&bytes, 2, version, ClassTable::new(), |_| None);
            let thread = ThreadData::read(&mut r).expect("the data reads");
            assert!(r.at_end(), "version {version}");
            let text = thread
                .text
                .expect("a thread without instances has its text");
            assert_eq!(
                [text.standard, text.kind, text.size, text.description],
                strings
            );
        }
    }

    #[test]
    fn a_shaft_thread_reads_its_side_size_and_length() {
        let bytes = written(0, 0.008, 0.002, 0.000379, ["", "", "", ""], 11000);
        let thread = data(&bytes, 2, Some(11000)).expect("the data reads");
        assert_eq!(
            (thread.end, thread.internal, thread.radius, thread.direction),
            (ThreadEnd::Blind(0.008), false, 0.002, [-1., 0., 0.])
        );
        assert_eq!(thread.start, [0.008, 0., 0.]);
        assert_eq!(thread.designation(), None);
        assert_eq!(thread.metric_designation().as_deref(), Some("M4x0.7"));
        assert_eq!(thread.length(), Some(ThreadLength::Blind(0.008)));
    }

    #[test]
    fn a_thread_with_a_standard_is_named_by_its_size() {
        let strings = ["ISO", "Machine Threads", "M10", "M10 Machine Threads"];
        let bytes = written(1, 0.034, 0.005, 0.000828, strings, 16000);
        let thread = data(&bytes, 2, Some(16000)).expect("the data reads");
        assert_eq!(
            [
                &thread.standard,
                &thread.kind,
                &thread.size,
                &thread.description
            ],
            strings
        );
        assert_eq!(
            (
                thread.end,
                thread.designation(),
                thread.metric_designation()
            ),
            (ThreadEnd::Through, Some("M10"), None)
        );
    }

    #[test]
    fn a_blind_thread_of_length_0_has_no_length() {
        let bytes = written(0, 0., 0.002, 0.0005, ["", "", "", ""], 11000);
        let thread = data(&bytes, 2, Some(11000)).expect("the data reads");
        assert_eq!((thread.end, thread.length()), (ThreadEnd::Blind(0.), None));
    }

    #[test]
    fn a_minor_diameter_off_every_iso_pitch_gives_no_metric_designation() {
        // 4 mm and 3 mm: a pitch of 0.92 mm.
        let bytes = written(0, 0.015, 0.002, 0.0005, ["", "", "", ""], 11000);
        let thread = data(&bytes, 2, Some(11000)).expect("the data reads");
        assert_eq!(thread.metric_designation(), None);
    }

    #[test]
    fn data_with_another_header_or_end_is_not_a_thread() {
        let mut bytes = written(3, 0.008, 0.002, 0.000379, ["", "", "", ""], 11000);
        assert_eq!(data(&bytes, 2, Some(11000)), None);
        bytes[2 + 12] = 0;
        bytes[2 + 8] = 1;
        assert_eq!(data(&bytes, 2, Some(11000)), None);
    }
}
