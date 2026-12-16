/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The data block of each Hole Wizard feature: its standard, type, size, thread and depths.

use crate::KeywordList;
use crate::Record;
use crate::archive::f64_at;
use crate::archive::read_cstring;
use crate::archive::u32_at;
use crate::threads::CosmeticThread;

/// The hole type of a blind tapped hole.
const TAPPED_BLIND: u32 = 243;

/// The hole type of a tapped hole through the part.
const TAPPED_THROUGH: u32 = 254;

/// The hole family of tapped holes.
const TAPPED_FAMILY: u32 = 3;

/// The hole family of a simple hole (Insert > Features > Hole > Simple), named `Hole<n>`, whose
/// standard, fastener, size and description are empty.
const SIMPLE_FAMILY: u32 = 5;

/// Metres in an inch, for the tap drill diameters of inch standards.
const METRES_PER_INCH: f64 = 0.0254;

/// Metres in a millimetre, for the tap drill diameters of metric standards.
const METRES_PER_MM: f64 = 0.001;

/// One Hole Wizard feature's own data, which the file writes after the feature's sketches and
/// cosmetic threads.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleWizard {
    /// Index into [`FeatureTree::records`](crate::FeatureTree::records) of the feature.
    pub record: usize,
    /// Offset in the feature's stream of the block's first `CString`.
    pub offset: usize,
    /// The names of the hole sketch's diameter and depth dimensions, such as `Tap Drill Dia.` and
    /// `Tap Drill Depth`, as `KeyWords` lists them.
    pub dimension_names: [String; 2],
    /// The hole type: 243 for a blind tapped hole, 254 for one through the part; 220, 230, 210,
    /// 234 and others for plain, counterbored and countersunk holes.
    pub hole_type: u32,
    /// The hole family: 0 plain, 1 counterbored, 2 countersunk, 3 tapped, 5 a simple hole.
    pub family: u32,
    /// The u32 after the family: in the files seen, 3 for the inch standards (`ANSI Inch`,
    /// `Inch Taps - Coarse`) and 0 for the metric ones (`ANSI Metric`, `ISO`, `DIN`).
    pub standard_index: u32,
    /// The standard, such as `ANSI Metric`, `ANSI Inch` or `ISO`.
    pub standard: String,
    /// The fastener or hole type within the standard, such as `Tapped hole`.
    pub fastener: String,
    /// The size, such as `M4x0.7` or `#4-40`.
    pub size: String,
    /// Five doubles. For a tapped hole: the tap drill diameter in the standard's unit at 1, the
    /// cosmetic thread option at 2 (0 none, 1 or 2 a cosmetic thread), the thread depth in metres
    /// at 3.
    pub values: [f64; 5],
    /// The description SolidWorks names the feature by, such as `M4x0.7 Tapped Hole`.
    pub description: String,
    /// The thread, such as `M4x0.7` or `4-40 UNC`. Holes that are not tapped keep the last thread
    /// chosen.
    pub thread: String,
    /// Indices into [`FeatureTree::records`](crate::FeatureTree::records) of the cosmetic threads
    /// written inside the feature, between it and the block.
    pub cosmetic_threads: Vec<usize>,
}

/// How far a tapped hole's thread runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThreadLength {
    /// This many metres from the hole's entry.
    Blind(f64),
    /// Through the part.
    Through,
}

impl HoleWizard {
    /// Whether the hole is tapped: blind or through.
    pub fn is_tapped(&self) -> bool {
        self.family == TAPPED_FAMILY && matches!(self.hole_type, TAPPED_BLIND | TAPPED_THROUGH)
    }

    /// The tap drill diameter in metres, for a tapped hole: inches where the standard's name
    /// has `Inch`, else millimetres. On the corpus this agrees with
    /// [`standard_index`](Self::standard_index) and with the sketch's diameter dimension.
    pub fn tap_drill(&self) -> Option<f64> {
        let unit = match self.standard.contains("Inch") {
            true => METRES_PER_INCH,
            false => METRES_PER_MM,
        };
        self.is_tapped().then(|| self.values[1] * unit)
    }

    /// How far a tapped hole's thread runs.
    pub fn thread_length(&self) -> Option<ThreadLength> {
        match self.hole_type {
            TAPPED_BLIND if self.is_tapped() => Some(ThreadLength::Blind(self.values[3])),
            TAPPED_THROUGH if self.is_tapped() => Some(ThreadLength::Through),
            _ => None,
        }
    }

    /// Whether the hole is a simple hole, which has a diameter and a depth and no standard.
    pub fn is_simple(&self) -> bool {
        self.family == SIMPLE_FAMILY
    }

    /// Whether a tapped hole has the cosmetic thread option set.
    pub fn has_cosmetic_thread(&self) -> bool {
        self.is_tapped() && self.values[2] != 0.
    }

    /// A tapped hole's thread designation: [`thread`](Self::thread), with the `#` of a numbered
    /// size that the thread leaves out (`4-40 UNC` of size `#4-40` is `#4-40 UNC`).
    pub fn designation(&self) -> Option<String> {
        if !self.is_tapped() || self.thread.is_empty() {
            return None;
        }
        let numbered =
            self.size.starts_with('#') && self.thread.starts_with(|c: char| c.is_ascii_digit());
        Some(match numbered {
            true => format!("#{}", self.thread),
            false => self.thread.clone(),
        })
    }
}

/// Whether `record` is a Hole Wizard feature: its class or its `KeyWords` element says so.
fn is_hole_wizard(record: &Record, keywords: Option<&KeywordList>) -> bool {
    record.id.is_some()
        && (record.class_name.as_deref() == Some("moHoleWzd_c")
            || record
                .keyword
                .and_then(|k| keywords?.features.get(k))
                .is_some_and(|k| k.element == "HoleWizard"))
}

/// The Hole Wizard features of `records` whose data block is found: the first that reads, after
/// the feature and before the next Hole Wizard feature of the same stream.
pub(crate) fn hole_wizards(
    records: &[Record],
    keywords: Option<&KeywordList>,
    threads: &[bool],
) -> Vec<HoleWizard> {
    let stream = crate::tree::feature_stream(records);
    let features = records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.stream == stream && is_hole_wizard(r, keywords))
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    features
        .iter()
        .enumerate()
        .filter_map(|(k, &i)| {
            let last = features.get(k + 1).copied().unwrap_or_else(|| {
                records
                    .iter()
                    .rposition(|r| r.stream == stream)
                    .map_or(i, |last| last + 1)
            });
            // Records of one stream are contiguous, so their bytes are the stream's.
            let start = records[i].offset;
            let bytes = records[i..last]
                .iter()
                .flat_map(|r| r.raw.iter().copied())
                .collect::<Vec<_>>();
            let (at, mut hole) =
                (0..bytes.len()).find_map(|at| block(&bytes, at).map(|h| (at, h)))?;
            hole.record = i;
            hole.offset = start + at;
            hole.cosmetic_threads = (i + 1..last)
                .filter(|&j| records[j].offset < hole.offset && threads[j])
                .collect();
            Some(hole)
        })
        .collect()
}

/// The block at `at`: two dimension names, the hole type, family and standard index, the
/// standard, fastener and size, five doubles, a `CString`, two u32, the description and the
/// thread. `None` where the bytes do not have this layout, a dimension name is empty, or the
/// standard, fastener, size or description is empty in a hole that is not a simple hole.
fn block(data: &[u8], at: usize) -> Option<HoleWizard> {
    let (diameter, end) = read_cstring(data, at)?;
    let (depth, end) = read_cstring(data, end)?;
    let hole_type = u32_at(data, end)?;
    let family = u32_at(data, end + 4)?;
    let standard_index = u32_at(data, end + 8)?;
    let (standard, end) = read_cstring(data, end + 12)?;
    let (fastener, end) = read_cstring(data, end)?;
    let (size, end) = read_cstring(data, end)?;
    let values: [f64; 5] = (0..5)
        .map(|k| f64_at(data, end + 8 * k).filter(|v| v.is_finite()))
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let (_, end) = read_cstring(data, end + 40)?;
    let (description, end) = read_cstring(data, end + 8)?;
    let (thread, _) = read_cstring(data, end)?;
    let named = [&standard, &fastener, &size, &description];
    if diameter.is_empty()
        || depth.is_empty()
        || (family != SIMPLE_FAMILY && named.iter().any(|s| s.is_empty()))
    {
        return None;
    }
    Some(HoleWizard {
        record: 0,
        offset: at,
        dimension_names: [diameter, depth],
        hole_type,
        family,
        standard_index,
        standard,
        fastener,
        size,
        values,
        description,
        thread,
        cosmetic_threads: Vec::new(),
    })
}

/// A tapped hole's thread, as golf needs it to put a thread on the hole's faces.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleThread {
    /// The Hole Wizard feature's id, which the `FACE_ID_2001` of the faces it makes holds.
    pub feature_id: i32,
    /// The feature's name.
    pub name: String,
    /// The thread designation, from [`HoleWizard::designation`].
    pub designation: String,
    /// What the hole wizard says of the hole, such as `#4-40 Tapped Hole (ANSI Inch, 4-40 UNC)`.
    pub callout: String,
    /// The tap drill diameter, in metres.
    pub tap_drill: f64,
    /// How far the thread runs ([`HoleWizard::modelled_thread_length`]).
    pub length: ThreadLength,
}

impl HoleWizard {
    /// How far a tapped hole's thread runs in the part: as its cosmetic threads among `threads`
    /// say when those with a length ([`CosmeticThread::length`]) say one thing, else as its
    /// block says ([`thread_length`](Self::thread_length)). A thread edited after the hole keeps
    /// the hole's old value in the block.
    pub fn modelled_thread_length(&self, threads: &[CosmeticThread]) -> Option<ThreadLength> {
        let lengths = threads
            .iter()
            .filter(|t| self.cosmetic_threads.contains(&t.record))
            .filter_map(CosmeticThread::length)
            .collect::<Vec<_>>();
        match lengths.split_first() {
            Some((first, rest)) if rest.iter().all(|l| l == first) => Some(*first),
            _ => self.thread_length(),
        }
    }

    /// The thread of a tapped hole.
    pub(crate) fn hole_thread(
        &self,
        records: &[Record],
        threads: &[CosmeticThread],
    ) -> Option<HoleThread> {
        let record = &records[self.record];
        Some(HoleThread {
            feature_id: record.id?,
            name: record.name.clone(),
            designation: self.designation()?,
            callout: format!("{} ({}, {})", self.description, self.standard, self.thread),
            tap_drill: self.tap_drill()?,
            length: self.modelled_thread_length(threads)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ThreadEnd;

    fn tapped(size: &str, thread: &str) -> HoleWizard {
        HoleWizard {
            record: 0,
            offset: 0,
            dimension_names: ["Tap Drill Dia.".to_owned(), "Tap Drill Depth".to_owned()],
            hole_type: TAPPED_BLIND,
            family: TAPPED_FAMILY,
            standard_index: 3,
            standard: "ANSI Inch".to_owned(),
            fastener: "Tapped hole".to_owned(),
            size: size.to_owned(),
            values: [0., 0.089, 1., 0.00635, 0.],
            description: format!("{size} Tapped Hole"),
            thread: thread.to_owned(),
            cosmetic_threads: Vec::new(),
        }
    }

    #[test]
    fn a_numbered_size_gives_its_thread_the_hash() {
        assert_eq!(
            tapped("#4-40", "4-40 UNC").designation().as_deref(),
            Some("#4-40 UNC")
        );
        assert_eq!(
            tapped("3/8-16", "3/8-16 UNC").designation().as_deref(),
            Some("3/8-16 UNC")
        );
        assert_eq!(
            tapped("#4-40", "#4-40 UNC").designation().as_deref(),
            Some("#4-40 UNC")
        );
    }

    #[test]
    fn a_hole_that_is_not_tapped_has_no_thread() {
        let hole = HoleWizard {
            hole_type: 210,
            family: 1,
            ..tapped("#4-40", "4-40 UNC")
        };
        assert_eq!(
            (
                hole.designation(),
                hole.tap_drill(),
                hole.thread_length(),
                hole.has_cosmetic_thread()
            ),
            (None, None, None, false)
        );
        assert_eq!(
            tapped("#4-40", "4-40 UNC").thread_length(),
            Some(ThreadLength::Blind(0.00635))
        );
    }

    /// A cosmetic thread of record `record` that runs to `end`.
    fn cosmetic(record: usize, end: ThreadEnd) -> CosmeticThread {
        CosmeticThread {
            record,
            offset: 0,
            end,
            thread_depth: 0.0004,
            internal: true,
            radius: 0.0017,
            start: [0.; 3],
            direction: [0., 0., -1.],
            standard: String::new(),
            kind: String::new(),
            size: String::new(),
            description: String::new(),
        }
    }

    #[test]
    fn a_thread_edited_after_its_hole_runs_as_the_cosmetic_threads_say() {
        let mut hole = tapped("#8-32", "8-32 UNC");
        hole.values[3] = 0.4 * 0.0254;
        hole.cosmetic_threads = vec![3, 4];
        let edited = 0.24754 * 0.0254;
        let threads = [
            cosmetic(3, ThreadEnd::Blind(edited)),
            cosmetic(4, ThreadEnd::Blind(edited)),
            cosmetic(5, ThreadEnd::Through),
        ];
        assert_eq!(
            hole.thread_length(),
            Some(ThreadLength::Blind(0.4 * 0.0254))
        );
        assert_eq!(
            hole.modelled_thread_length(&threads),
            Some(ThreadLength::Blind(edited))
        );
        let through = [
            cosmetic(3, ThreadEnd::UpToNext),
            cosmetic(4, ThreadEnd::Through),
        ];
        assert_eq!(
            hole.modelled_thread_length(&through),
            Some(ThreadLength::Through)
        );
    }

    #[test]
    fn a_hole_falls_back_to_its_block_without_one_cosmetic_thread_length() {
        let mut hole = tapped("#2-56", "2-56 UNC");
        hole.values[3] = 0.25 * 0.0254;
        hole.cosmetic_threads = vec![3, 4];
        let block = Some(ThreadLength::Blind(0.25 * 0.0254));
        // SolidWorks draws no thread of length 0.
        let empty = [
            cosmetic(3, ThreadEnd::Blind(0.)),
            cosmetic(4, ThreadEnd::Blind(0.)),
        ];
        assert_eq!(hole.modelled_thread_length(&empty), block);
        let differ = [
            cosmetic(3, ThreadEnd::Blind(0.005)),
            cosmetic(4, ThreadEnd::Through),
        ];
        assert_eq!(hole.modelled_thread_length(&differ), block);
        assert_eq!(hole.modelled_thread_length(&[]), block);
    }
}
