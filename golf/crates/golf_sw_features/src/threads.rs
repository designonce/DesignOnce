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
use crate::archive::f64_at;
use crate::archive::i32_at;
use crate::archive::read_cstring;
use crate::archive::u32_at;
use crate::holes::ThreadLength;

/// The classes of cosmetic thread features: one the user or a Hole Wizard hole adds
/// (`moCosmeticThread_c`), a copy a pattern or mirror makes (`moDerivedCosmeticThread_c`), and
/// `moCThreadInstanceId_c`, which 2014 files use for the threads of holes.
pub(crate) const COSMETIC_THREAD_CLASSES: [&str; 3] = [
    "moCosmeticThread_c",
    "moDerivedCosmeticThread_c",
    "moCThreadInstanceId_c",
];

/// The class of the object that holds a cosmetic thread's data.
const DATA_CLASS: &[u8] = b"moCThreadData_c";

/// A direction SolidWorks writes is a unit vector within this: it writes about 16 significant
/// digits.
const UNIT_TOLERANCE: f64 = 1e-9;

/// Where the standard's strings may start after the data's header: after the radius, at the
/// first offset where they read. Files of 2012 to 2025 put them 258 to 298 bytes after it.
const STRINGS: [usize; 2] = [177, 420];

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
        .filter(|r| r.class_source == ClassSource::NewTag && named(r))
        .filter_map(key)
        .collect::<BTreeSet<_>>();
    records
        .iter()
        .map(|r| {
            r.stream == stream
                && r.id.is_some()
                && match r.class_source {
                    ClassSource::NewTag => named(r),
                    _ => named(r) || key(r).is_some_and(|k| keys.contains(&k)),
                }
        })
        .collect()
}

/// The data of the cosmetic thread features among `records` (`threads[i]` for each record), and
/// of the records of `stream` with an id and an unknown class, from the first header between the
/// record and the next record with an id.
pub(crate) fn cosmetic_threads(
    records: &[Record],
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
            // Records of one stream are contiguous, so their bytes are the stream's.
            let bytes = records[i..last]
                .iter()
                .flat_map(|r| r.raw.iter().copied())
                .collect::<Vec<_>>();
            let (at, mut thread) =
                (0..bytes.len()).find_map(|at| data(&bytes, at).map(|t| (at, t)))?;
            thread.record = i;
            thread.offset = record.offset + at;
            Some(thread)
        })
        .collect()
}

/// The data whose header is at `at`, after a `moCThreadData_c` tag: u32 1, u32 0 or 1, u32 0, the
/// end (u8: 0 blind, 1 through, 2 up to next), the thread depth, the length of a blind thread,
/// an f64, the side (u8: 1 internal), the face's length, two points on the face, the start twice,
/// the direction and the radius, as f64; then the standard's strings.
fn data(bytes: &[u8], at: usize) -> Option<CosmeticThread> {
    let tagged = bytes.get(..at).is_some_and(|before| {
        before.ends_with(DATA_CLASS) || before.last().is_some_and(|b| b & 0x80 != 0)
    });
    let header = (
        u32_at(bytes, at)?,
        u32_at(bytes, at + 4)?,
        u32_at(bytes, at + 8)?,
    );
    if !tagged || !matches!(header, (1, 0 | 1, 0)) {
        return None;
    }
    let f = |k: usize| f64_at(bytes, at + k).filter(|v| v.is_finite());
    let point = |k: usize| Some([f(k)?, f(k + 8)?, f(k + 16)?]);
    let length = f(21).filter(|l| *l >= 0.)?;
    let end = match *bytes.get(at + 12)? {
        0 => ThreadEnd::Blind(length),
        1 => ThreadEnd::Through,
        2 => ThreadEnd::UpToNext,
        _ => return None,
    };
    let internal = match *bytes.get(at + 37)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let thread_depth = f(13).filter(|d| *d > 0.)?;
    let radius = f(169).filter(|r| *r > 0.)?;
    let direction = point(145)?;
    let norm = direction.iter().map(|d| d * d).sum::<f64>().sqrt();
    if (norm - 1.).abs() > UNIT_TOLERANCE || (!internal && thread_depth >= radius) {
        return None;
    }
    let [standard, kind, size, description] = (STRINGS[0]..STRINGS[1])
        .find_map(|k| strings(bytes, at + k))
        .unwrap_or_default();
    Some(CosmeticThread {
        record: 0,
        offset: at,
        end,
        thread_depth,
        internal,
        radius,
        start: point(97)?,
        direction,
        standard,
        kind,
        size,
        description,
    })
}

/// The standard, type, size and description at `at`: four `CString`s with an i32 between each two.
/// Files of 2019 and later write an empty `CString` before the description, and those of 2021 and
/// later zero bytes between the two: 32 in 2021, 36 in 2023.
fn strings(bytes: &[u8], at: usize) -> Option<[String; 4]> {
    let (standard, end) = read_cstring(bytes, at)?;
    i32_at(bytes, end)?;
    let (kind, end) = read_cstring(bytes, end + 4)?;
    i32_at(bytes, end)?;
    let (size, end) = read_cstring(bytes, end + 4)?;
    i32_at(bytes, end)?;
    let (first, end) = read_cstring(bytes, end + 4)?;
    let description = match first.is_empty() {
        true => {
            let zeros = bytes.get(end..)?.iter().take_while(|&&b| b == 0).count();
            read_cstring(bytes, end + zeros).map_or(first, |(description, _)| description)
        }
        false => first,
    };
    Some([standard, kind, size, description])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The data of a thread `length` long on a shaft of `radius`, written as SolidWorks writes it
    /// after an old-class tag, with the four strings.
    fn written(end: u8, length: f64, radius: f64, depth: f64, strings: [&str; 4]) -> Vec<u8> {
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
        b.resize(2 + 282, 0);
        for (k, s) in strings.iter().enumerate() {
            if k > 0 {
                b.extend((-2i32).to_le_bytes());
            }
            b.extend(cstring(s));
        }
        b.resize(b.len() + 64, 0);
        b
    }

    /// `s` as a short `CString`.
    fn cstring(s: &str) -> Vec<u8> {
        let mut b = vec![0xFF, 0xFE, 0xFF, s.encode_utf16().count() as u8];
        b.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        b
    }

    #[test]
    fn newer_files_give_the_description_after_an_empty_string() {
        let separator = (-2i32).to_le_bytes().to_vec();
        let head = [
            cstring("ISO"),
            separator.clone(),
            cstring("Filetages mécaniques"),
            separator.clone(),
            cstring("M1.6"),
            separator,
            cstring(""),
        ]
        .concat();
        // 2019, 2021 and 2023.
        for gap in [0, 32, 36] {
            let bytes = [
                head.clone(),
                vec![0; gap],
                cstring("M1.6 Filetages mécaniques"),
                vec![0; 16],
            ]
            .concat();
            let [_, _, size, description] = strings(&bytes, 0).expect("the strings read");
            assert_eq!(
                (size.as_str(), description.as_str()),
                ("M1.6", "M1.6 Filetages mécaniques")
            );
        }
    }

    #[test]
    fn a_shaft_thread_reads_its_side_size_and_length() {
        let bytes = written(0, 0.008, 0.002, 0.000379, ["", "", "", ""]);
        let thread = data(&bytes, 2).expect("the data reads");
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
        let bytes = written(1, 0.034, 0.005, 0.000828, strings);
        let thread = data(&bytes, 2).expect("the data reads");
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
        let bytes = written(0, 0., 0.002, 0.0005, ["", "", "", ""]);
        let thread = data(&bytes, 2).expect("the data reads");
        assert_eq!((thread.end, thread.length()), (ThreadEnd::Blind(0.), None));
    }

    #[test]
    fn a_minor_diameter_off_every_iso_pitch_gives_no_metric_designation() {
        // 4 mm and 3 mm: a pitch of 0.92 mm.
        let bytes = written(0, 0.015, 0.002, 0.0005, ["", "", "", ""]);
        let thread = data(&bytes, 2).expect("the data reads");
        assert_eq!(thread.metric_designation(), None);
    }

    #[test]
    fn bytes_without_a_tag_or_the_header_are_not_data() {
        let mut bytes = written(0, 0.008, 0.002, 0.000379, ["", "", "", ""]);
        bytes[1] = 0x12;
        assert_eq!(data(&bytes, 2), None);
        let mut bytes = written(3, 0.008, 0.002, 0.000379, ["", "", "", ""]);
        assert_eq!(data(&bytes, 2), None);
        bytes[2 + 12] = 0;
        bytes[2 + 8] = 1;
        assert_eq!(data(&bytes, 2), None);
    }
}
