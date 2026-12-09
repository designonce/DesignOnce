/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;

use itertools::Itertools;
use serde::Deserialize;
use serde::Serialize;

use crate::Digests;
use crate::Energy;
use crate::EventRecord;
use crate::Metadata;
use crate::MonitorResult;

mod column;

/// Largest decimal exponent used when rounding values.
const MAX_DECIMALS: i32 = 300;
/// Number of significant digits needed for an f64 round trip.
const MAX_PRECISION: u32 = 17;

/// One recording interval of one variable, in the variable's declared unit; times in s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    /// The interval covers `[index · interval, (index + 1) · interval)`.
    pub index: u64,
    /// The value at the interval's last sample.
    pub last: f64,
    /// The smallest value sampled in the interval.
    pub min: f64,
    /// The time of `min`, to the timestep's resolution.
    pub min_time: f64,
    /// The largest value sampled in the interval.
    pub max: f64,
    /// The time of `max`, to the timestep's resolution.
    pub max_time: f64,
}

/// One variable's intervals, as runs of consecutive intervals.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Series {
    /// The variable's id.
    pub id: String,
    /// The variable's declared unit, which the values use.
    pub unit: String,
    /// In interval order; a segment ends only before an interval with no sample.
    pub segments: Vec<Segment>,
}

/// Consecutive intervals from `start`: entry `k` of each column is interval `start + k`. Every
/// column has one entry per interval.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    /// The index of the first interval.
    pub start: u64,
    /// The smallest value in each interval.
    #[serde(deserialize_with = "column::deserialize")]
    pub min: Vec<f64>,
    /// The largest value in each interval.
    #[serde(deserialize_with = "column::deserialize")]
    pub max: Vec<f64>,
    /// The value at each interval's last sample.
    #[serde(deserialize_with = "column::deserialize")]
    pub last: Vec<f64>,
    /// The minimum's time is `(start + k) · interval + min_step[k] · timestep`.
    pub min_step: Vec<u64>,
    /// The maximum's time is `(start + k) · interval + max_step[k] · timestep`.
    pub max_step: Vec<u64>,
}

/// One variable's value at every accepted step inside the full-rate windows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FullRateSeries {
    /// The variable's id.
    pub id: String,
    /// The variable's declared unit, which the values use.
    pub unit: String,
    /// One value per entry of [`Recording::full_rate_times`].
    #[serde(deserialize_with = "column::deserialize")]
    pub values: Vec<f64>,
}

/// What a run recorded, as [`Run::recording`](crate::Run::recording) gives it: the series and
/// full-rate series a [`RecordSpec`](crate::RecordSpec) asks for, and the fired events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recording {
    /// The length of one interval of the series, in s; the timestep when the model records
    /// nothing.
    pub interval: f64,
    /// The run's timestep in s, the unit of [`Segment::min_step`] and [`Segment::max_step`].
    pub timestep: f64,
    /// The run's time when the recording was taken, in s: the end of the final interval's span.
    pub end_time: f64,
    /// The variables recorded per interval.
    pub series: Vec<Series>,
    /// The time of every accepted step inside the full-rate windows, for the full-rate series.
    #[serde(deserialize_with = "column::deserialize")]
    pub full_rate_times: Vec<f64>,
    /// The `record.windows` of the spec as `[start, end]` in s; empty when full rate covers the run.
    #[serde(default)]
    pub full_rate_windows: Vec<[f64; 2]>,
    /// The variables recorded at full rate.
    pub full_rate: Vec<FullRateSeries>,
    /// Every event and timed event fired, and every delayed action applied, in order.
    pub events: Vec<EventRecord>,
    /// Whether the run had neither failed nor been cancelled during its last advance.
    pub complete: bool,
    /// The digests of the model and of the parameter values the run used.
    pub digests: Digests,
}

impl Series {
    pub(crate) fn new(id: String, unit: String) -> Series {
        Series {
            id,
            unit,
            ..Series::default()
        }
    }

    /// The number of intervals with a sample.
    pub fn len(&self) -> usize {
        self.segments.iter().map(|s| s.last.len()).sum()
    }

    /// Whether no interval has a sample.
    pub fn is_empty(&self) -> bool {
        self.segments.iter().all(|s| s.last.is_empty())
    }

    /// Each interval with a sample, in order, given the recording's `interval` and `timestep`.
    pub fn intervals(&self, interval: f64, timestep: f64) -> impl Iterator<Item = Interval> + '_ {
        self.segments.iter().flat_map(move |s| {
            itertools::izip!(s.start.., &s.last, &s.min, &s.min_step, &s.max, &s.max_step).map(
                move |(index, &last, &min, &min_step, &max, &max_step)| {
                    let time = |step: u64| index as f64 * interval + step as f64 * timestep;
                    Interval {
                        index,
                        last,
                        min,
                        min_time: time(min_step),
                        max,
                        max_time: time(max_step),
                    }
                },
            )
        })
    }

    /// Adds a sample in interval `index`, `step` timesteps after the interval's start.
    pub(crate) fn sample(&mut self, index: u64, step: u64, value: f64) {
        match self.segments.last_mut() {
            Some(s) if s.end() == index + 1 => {
                let k = s.last.len() - 1;
                s.last[k] = value;
                if value < s.min[k] {
                    s.min[k] = value;
                    s.min_step[k] = step;
                }
                if value > s.max[k] {
                    s.max[k] = value;
                    s.max_step[k] = step;
                }
            }
            Some(s) if s.end() == index => s.push(value, step),
            _ => {
                let mut segment = Segment {
                    start: index,
                    ..Segment::default()
                };
                segment.push(value, step);
                self.segments.push(segment);
            }
        }
    }

    pub(crate) fn valid_history(
        &self,
        last_index: u64,
        end_time: f64,
        interval: f64,
        timestep: f64,
    ) -> bool {
        let mut next = 0;
        for s in &self.segments {
            let Some(end) = s.start.checked_add(s.last.len() as u64) else {
                return false;
            };
            if s.start < next
                || s.last.is_empty()
                || end - 1 > last_index
                || [s.min.len(), s.max.len(), s.min_step.len(), s.max_step.len()]
                    .iter()
                    .any(|&len| len != s.last.len())
            {
                return false;
            }
            next = end;
            if s.last.iter().enumerate().any(|(k, &last)| {
                let index = s.start + k as u64;
                let start = index as f64 * interval;
                // Extremum times are rounded to the nearest timestep by the recorder.
                let max_step = ((end_time.min((index + 1) as f64 * interval) - start) / timestep)
                    .round()
                    .max(0.) as u64;
                !last.is_finite()
                    || !s.min[k].is_finite()
                    || !s.max[k].is_finite()
                    || s.min[k] > last
                    || last > s.max[k]
                    || s.min_step[k] > max_step
                    || s.max_step[k] > max_step
            }) {
                return false;
            }
        }
        true
    }

    fn round(&mut self, digits: u32) {
        self.segments
            .iter_mut()
            .flat_map(|s| [&mut s.min, &mut s.max, &mut s.last])
            .flat_map(|column| column.iter_mut())
            .for_each(|v| *v = significant(*v, digits));
    }
}

impl Segment {
    /// The interval after the segment's last.
    fn end(&self) -> u64 {
        self.start + self.last.len() as u64
    }

    fn push(&mut self, value: f64, step: u64) {
        self.min.push(value);
        self.max.push(value);
        self.last.push(value);
        self.min_step.push(step);
        self.max_step.push(step);
    }
}

impl Recording {
    /// Rounds every value to `digits` significant figures, and every full-rate time and the end
    /// time to `time_decimals` decimal places.
    pub(crate) fn round(&mut self, digits: u32, time_decimals: i32) {
        self.end_time = round_decimals(self.end_time, time_decimals);
        self.series.iter_mut().for_each(|s| s.round(digits));
        self.full_rate_times
            .iter_mut()
            .for_each(|t| *t = round_decimals(*t, time_decimals));
        self.full_rate
            .iter_mut()
            .flat_map(|s| s.values.iter_mut())
            .for_each(|v| *v = significant(*v, digits));
    }
}

/// `value` to `digits` significant figures; zero and non-finite values are returned unchanged.
fn significant(value: f64, digits: u32) -> f64 {
    // The logarithm below needs a finite value other than zero.
    if value == 0. || !value.is_finite() {
        return value;
    }
    let magnitude = value.abs().log10().floor() as i32;
    round_decimals(value, digits as i32 - 1 - magnitude)
}

/// `value` rounded to `decimals` places after the point (before it when negative). Beyond 300
/// places either way, where 10^places leaves the range of f64, it is returned unchanged.
fn round_decimals(value: f64, decimals: i32) -> f64 {
    const MIN_DECIMALS: i32 = -MAX_DECIMALS;
    match decimals {
        0..=MAX_DECIMALS => {
            let scale = 10f64.powi(decimals);
            (value * scale).round() / scale
        }
        MIN_DECIMALS..0 => {
            let scale = 10f64.powi(-decimals);
            (value / scale).round() * scale
        }
        _ => value,
    }
}

/// The [`format`](SystemRecordingFile::format) of every system recording file.
pub const RECORDING_FILE_FORMAT: &str = "golf-system-recording";
/// The [`version`](SystemRecordingFile::version) of a file whose recording columns are compact
/// blocks.
pub const RECORDING_FILE_VERSION: u32 = 2;
/// The [`version`](SystemRecordingFile::version) of a file whose recording columns are plain
/// arrays.
pub const RECORDING_FILE_PLAIN_VERSION: u32 = 1;

fn read_format<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let format = String::deserialize(deserializer)?;
    match format == RECORDING_FILE_FORMAT {
        true => Ok(format),
        false => Err(serde::de::Error::custom(format!(
            "format {format:?} is not {RECORDING_FILE_FORMAT:?}"
        ))),
    }
}

fn read_version<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let version = u32::deserialize(deserializer)?;
    match version {
        RECORDING_FILE_PLAIN_VERSION | RECORDING_FILE_VERSION => Ok(version),
        _ => Err(serde::de::Error::custom(format!(
            "system recording version {version} is not {RECORDING_FILE_PLAIN_VERSION} or \
             {RECORDING_FILE_VERSION}"
        ))),
    }
}

/// A run's model, recording and results with the parts its variables move: the system recording
/// file a viewer reads.
///
/// Reading it refuses another [`format`](Self::format) or [`version`](Self::version), and so does
/// writing it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SystemRecordingFile {
    /// Always [`RECORDING_FILE_FORMAT`].
    #[serde(deserialize_with = "read_format")]
    pub format: String,
    /// [`RECORDING_FILE_VERSION`], or [`RECORDING_FILE_PLAIN_VERSION`] for a file written without
    /// compact columns.
    #[serde(deserialize_with = "read_version")]
    pub version: u32,
    /// The model's description for viewers.
    pub metadata: Metadata,
    /// What the run recorded.
    pub recording: Recording,
    /// The monitors' results at export.
    pub monitors: Vec<MonitorResult>,
    /// The network's energy terms at export.
    pub energy: Option<Energy>,
    /// The parts the bodies move.
    pub parts: Vec<RecordingPart>,
    /// How recorded variables place the parts.
    pub bodies: Vec<RecordingBody>,
    /// The scopes, measures, traces and exaggerations a viewer shows.
    #[serde(default)]
    pub views: Views,
}

/// Writes the recording's numeric columns as compact blocks, or as plain arrays when `version`
/// is [`RECORDING_FILE_PLAIN_VERSION`]. Fails on another format or version. Reading takes either
/// form of column.
impl Serialize for SystemRecordingFile {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::Error;
        use serde::ser::SerializeStruct;

        if self.format != RECORDING_FILE_FORMAT {
            return Err(S::Error::custom(format!(
                "format {:?} is not {RECORDING_FILE_FORMAT:?}",
                self.format
            )));
        }
        let compact = match self.version {
            RECORDING_FILE_PLAIN_VERSION => false,
            RECORDING_FILE_VERSION => true,
            version => {
                return Err(S::Error::custom(format!(
                    "system recording version {version} is not {RECORDING_FILE_PLAIN_VERSION} \
                     or {RECORDING_FILE_VERSION}"
                )));
            }
        };
        let mut out = serializer.serialize_struct("SystemRecordingFile", 9)?;
        out.serialize_field("format", &self.format)?;
        out.serialize_field("version", &self.version)?;
        out.serialize_field("metadata", &self.metadata)?;
        if compact {
            out.serialize_field("recording", &column::CompactRecording(&self.recording))?;
        } else {
            out.serialize_field("recording", &self.recording)?;
        }
        out.serialize_field("monitors", &self.monitors)?;
        out.serialize_field("energy", &self.energy)?;
        out.serialize_field("parts", &self.parts)?;
        out.serialize_field("bodies", &self.bodies)?;
        out.serialize_field("views", &self.views)?;
        out.end()
    }
}

/// What [`crate::Run::export`] adds to the run: the parts, how variables move them, and views.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportSpec {
    /// The parts, each named once.
    #[serde(default)]
    pub parts: Vec<RecordingPart>,
    /// How recorded variables move the parts; at most one body per part.
    #[serde(default)]
    pub bodies: Vec<RecordingBody>,
    /// What a viewer shows beside the parts.
    #[serde(default)]
    pub views: Views,
    /// Significant figures (1 to 17) of the recorded values in the file; sample times are then
    /// rounded to the run's time resolution. `None` writes them unrounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<u32>,
    /// Whether to write the numeric columns as lossless compact blocks, in version 2; false
    /// writes version 1 arrays. Default true.
    #[serde(default = "compact_by_default")]
    pub compact: bool,
}

fn compact_by_default() -> bool {
    true
}

/// Nothing to add, with [`compact`](Self::compact) true.
impl Default for ExportSpec {
    fn default() -> Self {
        Self {
            parts: Vec::new(),
            bodies: Vec::new(),
            views: Views::default(),
            precision: None,
            compact: true,
        }
    }
}

/// A part and where its geometry is: exactly one of `transfer` and `transfer_url`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingPart {
    /// The name that bodies and traces give.
    pub name: String,
    /// The base64 text of the part's transfer file, as in the rigid-body recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer: Option<String>,
    /// The URL of the part's transfer file, relative to the recording file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer_url: Option<String>,
}

impl RecordingPart {
    /// The part `name` with its transfer file's base64 text in the recording file.
    pub fn inline(name: impl Into<String>, transfer: impl Into<String>) -> RecordingPart {
        RecordingPart {
            name: name.into(),
            transfer: Some(transfer.into()),
            transfer_url: None,
        }
    }

    /// The part `name` with its transfer file at `transfer_url`, relative to the recording
    /// file.
    pub fn linked(name: impl Into<String>, transfer_url: impl Into<String>) -> RecordingPart {
        RecordingPart {
            name: name.into(),
            transfer: None,
            transfer_url: Some(transfer_url.into()),
        }
    }
}

/// How recorded variables place one part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingBody {
    /// The name of the [`RecordingPart`] it places.
    pub part: String,
    /// An earlier body's part, whose placement applies before this body's motions.
    #[serde(default)]
    pub parent: Option<String>,
    /// Applied in order, in the parent's frame.
    pub motions: Vec<Motion>,
}

/// Whether a [`Motion`] moves along or about its axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionKind {
    /// Along the axis, by millimetres.
    Translate,
    /// About the axis, by radians.
    Rotate,
}

/// A translation along, or a rotation about, an axis by (value − `offset`) · `scale` mm or rad.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    /// A recorded variable: a series or a full-rate series.
    pub variable: String,
    /// Whether the motion translates or rotates.
    pub kind: MotionKind,
    /// A unit vector in the parent's frame; export normalizes it.
    pub axis: [f64; 3],
    /// Rotations only: a point on the axis, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_mm: Option<[f64; 3]>,
    /// Millimetres or radians per unit of the variable; finite.
    pub scale: f64,
    /// The variable's value at which the motion is zero, in the variable's unit; finite.
    #[serde(default)]
    pub offset: f64,
}

/// What a viewer shows beside the moving parts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Views {
    /// Plots of recorded variables over time.
    #[serde(default)]
    pub scopes: Vec<ScopeView>,
    /// Monitor results to show, with their limits.
    #[serde(default)]
    pub measures: Vec<MeasureView>,
    /// Paths of points on moving parts.
    #[serde(default)]
    pub traces: Vec<TraceView>,
    /// Motions a viewer can enlarge.
    #[serde(default)]
    pub exaggeration: Vec<ExaggerationView>,
}

/// A scope of recorded variables: `variables`, or `series` with their labels and styles, not both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeView {
    /// The scope's title, which errors also name it by.
    pub title: String,
    /// Recorded variables, plotted with default labels and styles.
    #[serde(default)]
    pub variables: Vec<String>,
    /// Recorded variables with their labels and styles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub series: Vec<ScopeSeries>,
    /// The unit a viewer plots the values in; the variables' own units when `None`.
    #[serde(default)]
    pub unit: Option<String>,
    /// Horizontal lines, in the scope's unit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<ScopeLimit>,
}

/// One plotted variable of a [`ScopeView`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeSeries {
    /// A recorded variable.
    pub variable: String,
    /// The name a viewer shows; the variable's id when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The line style; the viewer's default when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<LineStyle>,
    /// A CSS colour, such as `#336699`, `light-dark(#000, #fff)` or `var(--x)`; not empty and
    /// without `;`, `{` or `}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
}

/// How a [`ScopeSeries`] is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineStyle {
    /// A continuous line.
    Solid,
    /// A dashed line.
    Dashed,
}

/// A horizontal line on a [`ScopeView`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeLimit {
    /// Where the line is, in the scope's unit; finite.
    pub value: f64,
    /// The name a viewer shows beside the line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Which side of a [`MeasureView`]'s limit passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sense {
    /// The monitor's value must stay at or below the limit.
    Max,
    /// The monitor's value must stay at or above the limit.
    Min,
}

/// A monitor result a viewer shows, with an optional limit it is checked against.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasureView {
    /// The name a viewer shows, which errors also name the measure by.
    pub label: String,
    /// The id of a [`MonitorResult`] of the run.
    pub monitor: String,
    /// The limit, in the monitor's unit; finite.
    #[serde(default)]
    pub limit: Option<f64>,
    /// Which side of `limit` passes.
    #[serde(default)]
    pub sense: Option<Sense>,
}

/// The path of a point fixed in a body's part, drawn up to the playback time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TraceView {
    /// The part of a body.
    pub part: String,
    /// In the part's frame, before its body's motions.
    pub point_mm: [f64; 3],
    /// The name a viewer shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Motions whose values a viewer can scale about `about`, by `factor` at most: at factor `k` a
/// motion shows `about + (value − about) · k`, then applies its own offset and scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExaggerationView {
    /// The name a viewer shows, which errors also name it by.
    pub label: String,
    /// A body's part and the index of one of its motions.
    pub motions: Vec<(String, usize)>,
    /// Positive and finite.
    pub factor: f64,
    /// The value, in each listed motion's variable unit, that the scaling leaves in place, such
    /// as a spring's rest position. Finite; 0 when not given.
    #[serde(default)]
    pub about: f64,
}

/// Why [`Run::export`](crate::Run::export) refuses an [`ExportSpec`]: a part, body, motion or
/// view that does not match the run or the other parts.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ExportError {
    /// The recording has two series, or two full-rate series, of the named variable.
    #[error("the recording has two series of {0}")]
    DuplicateSeries(String),
    /// [`ExportSpec::precision`] is outside 1 to 17.
    #[error("precision {0} is not between 1 and 17 significant figures")]
    BadPrecision(u32),
    /// Two parts have the named name.
    #[error("part {0} is given twice")]
    DuplicatePart(String),
    /// The named part gives both or neither of `transfer` and `transfer_url`, or an empty one.
    #[error("part {0} needs exactly one of transfer and transfer_url, not empty")]
    PartSource(String),
    /// A body names a part that is not in the parts.
    #[error("body {0} names no part in parts")]
    UnknownPart(String),
    /// Two bodies place the named part.
    #[error("part {0} has two bodies")]
    DuplicateBody(String),
    /// A body's parent is not the part of an earlier body.
    #[error("the parent {parent} of body {body} is not an earlier body")]
    UnknownParent {
        /// The body's part.
        body: String,
        /// The parent it names.
        parent: String,
    },
    /// A body or scope reads a variable that is neither a series nor a full-rate series.
    #[error(
        "{user} reads {variable}, which is not recorded (record it as a series or at full rate)"
    )]
    NotRecorded {
        /// The body or scope, such as `body arm`.
        user: String,
        /// The variable's id.
        variable: String,
    },
    /// A motion's axis has zero or non-finite length.
    #[error("motion of {variable} in body {body} has an axis of zero or non-finite length")]
    BadAxis {
        /// The body's part.
        body: String,
        /// The motion's variable.
        variable: String,
    },
    /// A rotation has no `origin_mm`.
    #[error("rotation by {variable} in body {body} needs origin_mm")]
    MissingOrigin {
        /// The body's part.
        body: String,
        /// The motion's variable.
        variable: String,
    },
    /// A translation has an `origin_mm`.
    #[error("translation by {variable} in body {body} has an origin_mm, which only rotations take")]
    UnusedOrigin {
        /// The body's part.
        body: String,
        /// The motion's variable.
        variable: String,
    },
    /// A motion's `scale`, `offset` or `origin_mm` is not finite.
    #[error("{field} of the motion of {variable} in body {body} is not finite")]
    NotFinite {
        /// The body's part.
        body: String,
        /// The motion's variable.
        variable: String,
        /// The field: `scale`, `offset` or `origin_mm`.
        field: &'static str,
    },
    /// The named scope gives both `variables` and `series`.
    #[error("scope {0} gives both variables and series")]
    ScopeSources(String),
    /// The named scope has a limit that is not finite.
    #[error("scope {0} has a limit that is not finite")]
    BadScopeLimit(String),
    /// A scope series has a colour that is empty or contains `;`, `{` or `}`.
    #[error("scope {scope} has colour {colour:?}, which is empty or has one of ; {{ }}")]
    BadColour {
        /// The scope's title.
        scope: String,
        /// The colour.
        colour: String,
    },
    /// A measure names a monitor the run does not have.
    #[error("measure {label} reads unknown monitor {monitor}")]
    UnknownMonitor {
        /// The measure's label.
        label: String,
        /// The monitor id it names.
        monitor: String,
    },
    /// The named measure has a limit that is not finite.
    #[error("measure {0} has a limit that is not finite")]
    BadLimit(String),
    /// A trace names a part that no body places.
    #[error("trace of part {0} names no body")]
    TraceBody(String),
    /// A trace of the named part has a point that is not finite.
    #[error("trace of part {0} has a point that is not finite")]
    TracePoint(String),
    /// An exaggeration names a motion index its body does not have, or a part with no body.
    #[error("exaggeration {label} names motion {index} of body {part}, which has no such motion")]
    UnknownMotion {
        /// The exaggeration's label.
        label: String,
        /// The body's part.
        part: String,
        /// The motion's index.
        index: usize,
    },
    /// The named exaggeration's factor is not positive and finite.
    #[error("exaggeration {0} needs a positive finite factor")]
    BadFactor(String),
    /// The named exaggeration's `about` is not finite.
    #[error("exaggeration {0} has an about value that is not finite")]
    BadAbout(String),
}

impl ExportSpec {
    /// Checks the spec against the run's recording and monitors and normalizes each motion's
    /// axis.
    pub(crate) fn checked(
        mut self,
        recording: &Recording,
        monitors: &[MonitorResult],
    ) -> Result<ExportSpec, ExportError> {
        if let Some(digits) = self.precision
            && !(1..=MAX_PRECISION).contains(&digits)
        {
            return Err(ExportError::BadPrecision(digits));
        }
        if let Some(id) = (recording.series.iter().map(|s| &s.id).duplicates())
            .chain(recording.full_rate.iter().map(|s| &s.id).duplicates())
            .next()
        {
            return Err(ExportError::DuplicateSeries(id.clone()));
        }
        let recorded = recording
            .series
            .iter()
            .map(|s| s.id.as_str())
            .chain(recording.full_rate.iter().map(|s| s.id.as_str()))
            .collect::<HashSet<_>>();
        let must_be_recorded = |user: String, variable: &str| match recorded.contains(variable) {
            true => Ok(()),
            false => Err(ExportError::NotRecorded {
                user,
                variable: variable.to_string(),
            }),
        };
        let mut parts = HashSet::new();
        self.parts.iter().try_for_each(|p| {
            match (&p.transfer, &p.transfer_url) {
                (Some(source), None) | (None, Some(source)) if !source.is_empty() => {}
                _ => return Err(ExportError::PartSource(p.name.clone())),
            }
            match parts.insert(p.name.as_str()) {
                true => Ok(()),
                false => Err(ExportError::DuplicatePart(p.name.clone())),
            }
        })?;
        let mut bodies = HashSet::new();
        for body in &mut self.bodies {
            if !parts.contains(body.part.as_str()) {
                return Err(ExportError::UnknownPart(body.part.clone()));
            }
            if let Some(parent) = &body.parent
                && !bodies.contains(parent.as_str())
            {
                return Err(ExportError::UnknownParent {
                    body: body.part.clone(),
                    parent: parent.clone(),
                });
            }
            body.motions
                .iter_mut()
                .try_for_each(|m| m.check(&body.part, &must_be_recorded))?;
            if !bodies.insert(body.part.as_str()) {
                return Err(ExportError::DuplicateBody(body.part.clone()));
            }
        }
        let motions = self
            .bodies
            .iter()
            .map(|b| (b.part.as_str(), b.motions.len()))
            .collect::<HashMap<_, _>>();
        self.views.scopes.iter().try_for_each(|scope| {
            let user = || format!("scope {}", scope.title);
            if !scope.variables.is_empty() && !scope.series.is_empty() {
                return Err(ExportError::ScopeSources(scope.title.clone()));
            }
            scope
                .variables
                .iter()
                .chain(scope.series.iter().map(|s| &s.variable))
                .try_for_each(|v| must_be_recorded(user(), v))?;
            if let Some(colour) = scope
                .series
                .iter()
                .filter_map(|s| s.colour.as_ref())
                .find(|c| c.is_empty() || c.contains([';', '{', '}']))
            {
                return Err(ExportError::BadColour {
                    scope: scope.title.clone(),
                    colour: colour.clone(),
                });
            }
            match scope.limits.iter().all(|l| l.value.is_finite()) {
                true => Ok(()),
                false => Err(ExportError::BadScopeLimit(scope.title.clone())),
            }
        })?;
        self.views.measures.iter().try_for_each(|measure| {
            if !monitors.iter().any(|m| m.id == measure.monitor) {
                return Err(ExportError::UnknownMonitor {
                    label: measure.label.clone(),
                    monitor: measure.monitor.clone(),
                });
            }
            match measure.limit.is_none_or(f64::is_finite) {
                true => Ok(()),
                false => Err(ExportError::BadLimit(measure.label.clone())),
            }
        })?;
        self.views.traces.iter().try_for_each(|trace| {
            if !motions.contains_key(trace.part.as_str()) {
                return Err(ExportError::TraceBody(trace.part.clone()));
            }
            match trace.point_mm.iter().all(|x| x.is_finite()) {
                true => Ok(()),
                false => Err(ExportError::TracePoint(trace.part.clone())),
            }
        })?;
        self.views.exaggeration.iter().try_for_each(|e| {
            e.motions.iter().try_for_each(|(part, index)| {
                match motions.get(part.as_str()).is_some_and(|&n| *index < n) {
                    true => Ok(()),
                    false => Err(ExportError::UnknownMotion {
                        label: e.label.clone(),
                        part: part.clone(),
                        index: *index,
                    }),
                }
            })?;
            if !(e.factor.is_finite() && e.factor > 0.) {
                return Err(ExportError::BadFactor(e.label.clone()));
            }
            match e.about.is_finite() {
                true => Ok(()),
                false => Err(ExportError::BadAbout(e.label.clone())),
            }
        })?;
        Ok(self)
    }
}

impl Motion {
    fn check(
        &mut self,
        body: &str,
        must_be_recorded: &impl Fn(String, &str) -> Result<(), ExportError>,
    ) -> Result<(), ExportError> {
        must_be_recorded(format!("body {body}"), &self.variable)?;
        let at = |variable: &str| (body.to_string(), variable.to_string());
        let not_finite = |field| {
            let (body, variable) = at(&self.variable);
            ExportError::NotFinite {
                body,
                variable,
                field,
            }
        };
        if !self.scale.is_finite() {
            return Err(not_finite("scale"));
        }
        if !self.offset.is_finite() {
            return Err(not_finite("offset"));
        }
        match (self.kind, self.origin_mm) {
            (MotionKind::Rotate, None) => {
                let (body, variable) = at(&self.variable);
                return Err(ExportError::MissingOrigin { body, variable });
            }
            (MotionKind::Translate, Some(_)) => {
                let (body, variable) = at(&self.variable);
                return Err(ExportError::UnusedOrigin { body, variable });
            }
            (_, Some(origin)) if !origin.iter().all(|x| x.is_finite()) => {
                return Err(not_finite("origin_mm"));
            }
            _ => {}
        }
        let length = self.axis.iter().map(|x| x * x).sum::<f64>().sqrt();
        // Exactly zero is the only length the division below cannot use.
        if !length.is_finite() || length == 0. {
            let (body, variable) = at(&self.variable);
            return Err(ExportError::BadAxis { body, variable });
        }
        self.axis = self.axis.map(|x| x / length);
        Ok(())
    }
}
