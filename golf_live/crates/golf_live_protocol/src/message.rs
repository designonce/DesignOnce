/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::ErrorReply;
use crate::Phase;

/// A request to the worker, one JSON object per line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(flatten)]
    pub method: Method,
}

/// What the worker is asked to do, with its parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Method {
    /// The time limits, sent once when the worker starts.
    Configure(Configure),
    CompareAssemblies(crate::CompareAssemblies),
    RenderModel {
        model: std::path::PathBuf,
        render: InFolder<Render>,
    },
    RenderStill {
        source: std::path::PathBuf,
        overlay: bool,
        fingerprint: String,
        image: std::path::PathBuf,
    },
}

/// Geometry operations on an in-process session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum SessionMethod {
    Inspect(Inspect),
    Features(Features),
    Validate(Validate),
    Contacts(Contacts),
    Render(InFolder<Render>),
    Export(InFolder<Export>),
    /// The renderer in use and the session's parts.
    Describe,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Configure {
    /// Each phase's limit in seconds; the worker writes a traceback when one passes.
    pub limits: BTreeMap<Phase, f64>,
    /// The memory limit in bytes, where there is one.
    #[serde(default)]
    pub memory_limit: Option<u64>,
}

/// Parameters with the folder the outputs are written into.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InFolder<T> {
    #[serde(flatten)]
    pub params: T,
    pub folder: String,
}

fn yes() -> bool {
    true
}

/// A line from the worker: progress, or the reply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    #[serde(flatten)]
    pub body: ResponseBody,
    /// Whether the worker stops after this reply, so a new one must take the next request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restart: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseBody {
    /// A phase is starting.
    Progress(Phase),
    Ok(Value),
    Error(ErrorReply),
}

/// The tool `run`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    /// The script's path, relative to the project folder or absolute.
    pub script: String,
    /// A short name for the version, such as `wider_flange`.
    #[serde(default)]
    pub label: Option<String>,
    /// Values for the script's top-level parameters.
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
    #[serde(default = "yes")]
    pub preview: bool,
    /// The version a modifier reads in place of the one its `modifies` names.
    #[serde(default)]
    pub on: Option<On>,
}

/// The versions a modifier or an analysis reads in place of those the script names: one target,
/// or a target for each role. A target is `"current"`, a version's number, `v0003` or its folder
/// name, or a definition file's path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum On {
    Roles(BTreeMap<String, Value>),
    One(Value),
}

/// The tool `analyse`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Analyse {
    pub script: String,
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
    #[serde(default)]
    pub on: Option<On>,
}

/// The tool `test`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Test {
    #[serde(default)]
    pub folder: Option<String>,
}

/// The tool `inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inspect {
    pub part: String,
    /// Only these entities, by stable id such as `Face#3@<history>`. A record key is refused.
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    /// Only these entities, by record key such as `Face(3v1)` in the part as it is now: for
    /// diagnostics, never a saved reference.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub debug_record_keys: Vec<String>,
    /// Only these entities of the part, as `pick` and `inspect` give them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selections: Vec<crate::EntitySelection>,
    /// Counts grouped by surface and curve kind in place of the listing.
    #[serde(default)]
    pub summary: bool,
    /// The recorded version; default: current.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<serde_json::Value>,
}

/// The tool `features`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Features {
    pub part: String,
    #[serde(default)]
    pub version: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FeatureAnalysis {
    pub part: String,
    pub version: u32,
    /// With a face's stable id, the selection of that face; for a part of a saved model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_context: Option<crate::SelectionContext>,
    pub holes: Vec<HoleInfo>,
    pub thin_walls: Vec<WallInfo>,
    pub skipped: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AxisInfo {
    pub origin: [f64; 3],
    pub direction: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleInfo {
    pub id: String,
    /// The faces' stable ids, such as `Face#3@<history>`.
    pub faces: Vec<String>,
    pub entry: [f64; 3],
    pub axis: AxisInfo,
    pub depth_mm: f64,
    pub diameter_mm: f64,
    pub kind: String,
    /// Null when the entry ray is inconclusive.
    #[serde(deserialize_with = "Option::<bool>::deserialize")]
    pub entry_occluded: Option<bool>,
    /// Null when the exit ray is inconclusive.
    #[serde(deserialize_with = "Option::<bool>::deserialize")]
    pub exit_occluded: Option<bool>,
    pub steps: Vec<HoleStep>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleStep {
    pub kind: String,
    /// The faces' stable ids, as in [`HoleInfo::faces`].
    pub faces: Vec<String>,
    pub start_mm: f64,
    pub length_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_radius_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_radius_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub half_angle_rad: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip_angle_rad: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallInfo {
    pub id: String,
    /// The faces' stable ids, such as `Face#3@<history>`.
    pub faces: [String; 2],
    pub thickness_mm: f64,
    pub nearest_points: [[f64; 3]; 2],
}

/// The tool `validate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Validate {
    pub part: String,
    /// The mesh's chord tolerance in millimetres, for a finer check than the run's.
    #[serde(default)]
    pub chord: Option<f64>,
}

/// The tool `contacts`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contacts {
    /// The parts to check against each other; all of them when left out.
    #[serde(default)]
    pub parts: Option<Vec<String>>,
    /// Two parts, or some of their faces, to measure between, in place of `parts`.
    #[serde(default)]
    pub between: Option<[Selection; 2]>,
    /// Also lists parts and faces this many millimetres apart or nearer.
    #[serde(default)]
    pub within: f64,
    /// Lists every pair of faces of each pair of parts, with their nearest points, in place of at
    /// most eight.
    #[serde(default)]
    pub all: bool,
}

/// A part, some of its faces, or faces of one drawn part given as selections.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    /// The part's name; left out with `selections`, which name it.
    #[serde(default)]
    pub part: Option<String>,
    /// Face ids, stable such as `Face#3@<history>`; every face of the part when left out. A record
    /// key is refused.
    #[serde(default)]
    pub faces: Option<Vec<String>>,
    /// Faces of one drawn part, as `pick` and `inspect` give them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selections: Vec<crate::EntitySelection>,
}

/// A face, edge or thread highlighted on one drawn placement, resolved from a selection before the request
/// is sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacedHighlight {
    /// The drawn part's opaque key, `golf_session::Shown::drawn_key`.
    pub part: String,
    /// The entity's record in the drawn part, such as `Face(3v1)`.
    pub id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Display {
    #[serde(default)]
    pub view: Option<View>,
    #[serde(default)]
    pub section: Vec<[f64; 4]>,
    #[serde(default)]
    pub section_ghost: bool,
    #[serde(default)]
    pub show_hidden_edges: bool,
    #[serde(default)]
    pub frame: Vec<String>,
    #[serde(default)]
    pub frame_box: Option<[f64; 6]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureSelection {
    pub part: String,
    pub id: String,
}

/// The tool `render`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Render {
    /// The parts to draw; all of them when left out.
    #[serde(default)]
    pub parts: Option<Vec<String>>,
    /// `front`, `back`, `left`, `right`, `top`, `bottom`, `iso`, or the direction the camera looks
    /// along as three numbers, not where it stands: `[0, 0, -1]` looks down from above. When left
    /// out, `iso`, or the four `SHEET_VIEWS` for a sheet.
    #[serde(default)]
    pub views: Option<Vec<View>>,
    /// Faces and edges drawn in the highlight colour, by stable id; a record key is refused. A part with
    /// highlighted faces is drawn faint, with those faces solid on both sides, unless it is in
    /// `opaque` or a section view clips it.
    #[serde(default)]
    pub highlight: Vec<String>,
    /// Faces, edges and threads highlighted on individual placements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placed_highlights: Vec<PlacedHighlight>,
    /// The saved model build `placed_highlights` were resolved on. The worker refuses to draw
    /// another build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_fingerprint: Option<Box<str>>,
    /// Parts drawn pale, by name.
    #[serde(default)]
    pub faint: Vec<String>,
    /// Parts not drawn, by name.
    #[serde(default)]
    pub hidden: Vec<String>,
    /// Parts drawn solid though some of their faces are highlighted, by name.
    #[serde(default)]
    pub opaque: Vec<String>,
    /// Edges behind faces drawn dashed, as hidden lines in an engineering drawing.
    #[serde(default)]
    pub show_hidden_edges: bool,
    /// Parts the image is framed on, by name. The other drawn parts are still drawn, and may fall
    /// outside the image. Default: every part that is not hidden.
    #[serde(default)]
    pub frame: Vec<String>,
    /// A box the image is framed on, as `[x_min, y_min, z_min, x_max, y_max, z_max]` in
    /// millimetres, in place of `frame`.
    #[serde(default)]
    pub frame_box: Option<[f64; 6]>,
    /// A section view: at most three planes [nx, ny, nz, d], each keeping the material where
    /// n·p ≥ d. The drawing leaves out the material below all of them and fills the opening in
    /// each closed part with a cap. The parts do not change.
    #[serde(default)]
    pub section: Vec<[f64; 4]>,
    /// Holes or walls returned by `features`, identified by part and versioned id.
    #[serde(default)]
    pub show_features: Vec<FeatureSelection>,
    /// Draws the material a section view leaves out, faint.
    #[serde(default)]
    pub section_ghost: bool,
    /// Each image's width and height in pixels.
    #[serde(default = "image_size")]
    pub size: [u32; 2],
    /// All the views tiled in one image.
    #[serde(default)]
    pub sheet: bool,
    /// The version to draw, by number or folder name, without making it current. Default: the
    /// current version. The server gives the worker the number of the version it holds.
    #[serde(default)]
    pub version: Option<Value>,
}

impl Default for Render {
    fn default() -> Self {
        Self {
            parts: None,
            views: None,
            highlight: Vec::new(),
            placed_highlights: Vec::new(),
            selection_fingerprint: None,
            faint: Vec::new(),
            hidden: Vec::new(),
            opaque: Vec::new(),
            show_hidden_edges: false,
            frame: Vec::new(),
            frame_box: None,
            section: Vec::new(),
            show_features: Vec::new(),
            section_ghost: false,
            size: DEFAULT_IMAGE_SIZE,
            sheet: false,
            version: None,
        }
    }
}

impl Render {
    /// The views to draw: those given, or else `iso`, or the four `SHEET_VIEWS` for a sheet.
    pub fn views(&self) -> Vec<View> {
        match (&self.views, self.sheet) {
            (Some(views), _) => views.clone(),
            (None, false) => vec![View::Named(NamedView::Iso)],
            (None, true) => SHEET_VIEWS.map(View::Named).to_vec(),
        }
    }
}

/// The views of a run's preview, and of a sheet given no views, tiled two by two.
pub const SHEET_VIEWS: [NamedView; 4] = [
    NamedView::Top,
    NamedView::Front,
    NamedView::Right,
    NamedView::Iso,
];

/// A direction to look along: a named view or a vector.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum View {
    Named(NamedView),
    Direction([f64; 3]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NamedView {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    Iso,
}

impl NamedView {
    pub const ALL: [NamedView; 7] = [
        NamedView::Front,
        NamedView::Back,
        NamedView::Left,
        NamedView::Right,
        NamedView::Top,
        NamedView::Bottom,
        NamedView::Iso,
    ];

    pub fn name(self) -> &'static str {
        match self {
            NamedView::Front => "front",
            NamedView::Back => "back",
            NamedView::Left => "left",
            NamedView::Right => "right",
            NamedView::Top => "top",
            NamedView::Bottom => "bottom",
            NamedView::Iso => "iso",
        }
    }
}

/// The widths and heights an image may have, in pixels.
pub const IMAGE_SIZES: RangeInclusive<u32> = 16..=4096;

/// An image's width and height where none is given.
pub const DEFAULT_IMAGE_SIZE: [u32; 2] = [800, 600];

/// The most views one `render` draws, and the most pixels of all its views together.
pub const MAX_VIEWS: usize = 16;
pub const MAX_PIXELS: u64 = 4096 * 4096 * 4;

fn image_size() -> [u32; 2] {
    DEFAULT_IMAGE_SIZE
}

/// The tool `export`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Export {
    /// The parts to export; all of them when left out.
    #[serde(default)]
    pub parts: Option<Vec<String>>,
    pub format: Format,
    /// How the files give the threads parts record: in STEP a note by default, in STL and GLB
    /// plain cylinders by default. A transfer file keeps each thread's record and takes neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<ThreadOutput>,
}

/// How an export gives the threads parts record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadOutput {
    /// The cylinders stay plain; STEP notes each thread on its faces.
    Cosmetic,
    /// Each groove is cut into the part.
    Modelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Step,
    Stl,
    Glb,
    /// Golf's transfer file of every chosen part: exact geometry, ids and a mesh of each face.
    Transfer,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Step => "step",
            Format::Stl => "stl",
            Format::Glb => "glb",
            Format::Transfer => "golf-transfer",
        }
    }
}

/// Which copy of the golf WebAssembly to put in a bundle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BundleWasm {
    #[default]
    Both,
    Binary,
    Base64,
}

/// The tool `bundle`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    /// Saved model folder. Omit to use the configured project model.
    #[serde(default)]
    pub model: Option<String>,
    /// A new folder to write, relative to the project folder or absolute.
    pub out: String,
    /// both (default), binary (.wasm) or base64 (.js).
    #[serde(default)]
    pub wasm: BundleWasm,
}

/// The tool `recover`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recover {
    /// The version's number, such as `3`, or its folder name, such as `v0003_wider`.
    pub version: Value,
}

/// The tool `docs`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Docs {
    /// The section to read; the list of sections when left out.
    #[serde(default)]
    pub section: Option<String>,
}

/// The tool `context` takes nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {}
