/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

mod call;
mod calls;
pub(crate) mod claude;
pub(crate) mod client;
pub(crate) mod codex;
mod dev;
pub(crate) mod harness;
pub(crate) mod headless;
pub(crate) mod http;
pub(crate) use http::confined;

pub(crate) fn generation(project: &crate::project::Project) -> Option<String> {
    http::Status::read(&project.out()).map(|status| status.generation)
}
mod progress;
pub(crate) mod queue;
pub(crate) mod site_push;
mod stream;
mod wake;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

use base64::Engine;
use golf_live_protocol::FeatureSelection;
use golf_live_protocol::View;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use crate::project::Project;
use crate::project::now;
use crate::server::Outcome;

/// How long a page counts as open after it last said so. Pages say so every 2 seconds.
const VIEWER_LEASE: Duration = Duration::from_secs(5);
/// The most pages open at once, and the longest name a page sends.
const MAX_PAGES: usize = 64;
const MAX_PAGE_NAME: usize = 64;
pub(crate) const MAX_TEXT: usize = 4000;
/// Maximum UTF-8 bytes in a one-line history heading.
pub(crate) const MAX_TITLE: usize = 120;
/// Maximum UTF-8 bytes in a compact history summary.
const MAX_HISTORY_SUMMARY: usize = 240;
const MAX_QUESTIONS: usize = 12;
const WAIT_POLL: Duration = Duration::from_millis(100);
/// How long a render waits for the page's capture. The page gives up after 20 seconds
/// (`SAVED_CAPTURE_LIMIT_MS` in Cinema JS's `render-capture.js`), so its reason arrives first.
const CAPTURE_WAIT: Duration = Duration::from_secs(25);
/// How long a render waits for a user's page to say it draws the render, before a headless page
/// draws it instead.
const ACK_WAIT: Duration = Duration::from_secs(3);
/// How long a render waits for golf's headless browser to open its page.
const HEADLESS_START: Duration = Duration::from_secs(30);
const HIDDEN_PAGE: &str = "the live page is hidden (a background tab or a minimised window)";
const NO_CAPTURE: &str = "no image came from the page within 25 seconds";
const NO_ACK: &str = "the live page did not start drawing within 3 seconds";
const PAGE_GONE: &str = "the live page closed or was hidden while it drew";
const OUTSIDE_PROJECT: &str = "the live page draws only saved models inside the project";
/// What `golf live open --no-browser` makes the headless live page's reason.
pub(crate) const NO_BROWSER: &str = "golf live open --no-browser turned it off";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Dimension {
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub label: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MeasurementSurface {
    pub part: String,
    pub face: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Measurement {
    pub surfaces: Vec<MeasurementSurface>,
    pub field: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum PresentationSection {
    Active(ActiveSection),
    Remove(RemoveSection),
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveSection {
    pub name: String,
    pub plane: [f64; 4],
    #[serde(default)]
    pub handle: SectionHandle,
    #[serde(default)]
    pub show: bool,
    #[serde(default)]
    pub ghost: bool,
    #[serde(default)]
    pub hatch: bool,
    #[serde(default)]
    pub union: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum SectionHandle {
    Enabled(bool),
    Mode(SectionHandleMode),
}

impl Default for SectionHandle {
    fn default() -> Self {
        Self::Enabled(false)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SectionHandleMode {
    Translate,
    Rotate,
    Both,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveSection {
    pub name: String,
    #[serde(deserialize_with = "RemoveSection::read_remove")]
    pub remove: bool,
}

impl RemoveSection {
    fn read_remove<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
        if bool::deserialize(deserializer)? {
            Ok(true)
        } else {
            Err(serde::de::Error::custom(SectionError::Remove))
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureSection {
    pub planes: Vec<[f64; 4]>,
    pub ghost: bool,
}

#[derive(Debug, thiserror::Error)]
enum SectionError {
    #[error("sections takes at most eight named entries")]
    TooMany,
    #[error("section names must contain 1–64 UTF-8 bytes and must not start with __")]
    Name,
    #[error("duplicate section name: {0}")]
    Duplicate(String),
    #[error("section {0} needs a finite plane with a nonzero normal")]
    Plane(String),
    #[error("section removal requires remove: true")]
    Remove,
    #[error("section models must be nonempty viewer model names, not CAD part names")]
    Models,
    #[error("show_features takes at most three planes")]
    FeatureLimit,
    #[error("feature_section is internal; use show_features or named sections")]
    Internal,
}

impl From<SectionError> for io::Error {
    fn from(error: SectionError) -> Self {
        Self::new(io::ErrorKind::InvalidInput, error)
    }
}

impl PresentationSection {
    fn name(&self) -> &str {
        match self {
            Self::Active(section) => &section.name,
            Self::Remove(section) => &section.name,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Presentation {
    #[serde(default)]
    pub parts: Vec<String>,
    #[serde(default)]
    pub faces: Vec<String>,
    pub view: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<PresentationSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_section: Option<FeatureSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub show_features: Vec<FeatureSelection>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub highlights: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_box: Option<[f64; 6]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_view: Option<View>,
    pub annotation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    // Retained when reading old logs; new calls use measurement.
    #[serde(default)]
    pub dimensions: Vec<Dimension>,
    pub measurement: Option<Measurement>,
}

impl Presentation {
    pub(crate) fn validate(&self) -> io::Result<()> {
        if !self.dimensions.is_empty() {
            return Err(invalid(
                "use measurement.surfaces with CAD face IDs instead of dimension endpoints",
            ));
        }
        if let Some(m) = &self.measurement {
            const MAX_SURFACES: usize = 2;
            if m.surfaces.is_empty()
                || m.surfaces.len() > MAX_SURFACES
                || m.surfaces
                    .iter()
                    .any(|s| s.part.trim().is_empty() || s.face.trim().is_empty())
            {
                return Err(invalid("measurement needs one or two named CAD surfaces"));
            }
        }
        if self.view.as_deref().is_some_and(|v| {
            !["front", "back", "left", "right", "top", "bottom", "iso"].contains(&v)
        }) {
            return Err(invalid(
                "view must be front, back, left, right, top, bottom or iso",
            ));
        }
        if !self.faces.is_empty() && self.parts.len() != 1 {
            return Err(invalid("face IDs require exactly one named part"));
        }
        if !self.frame.is_empty() && self.frame_box.is_some() {
            return Err(invalid("give frame or frame_box, not both"));
        }
        if self.show_features.len() > MAX_SECTION_PLANES
            || self
                .feature_section
                .as_ref()
                .is_some_and(|section| section.planes.len() > MAX_SECTION_PLANES)
        {
            return Err(SectionError::FeatureLimit.into());
        }
        let valid_plane = |plane: &[f64; 4]| {
            plane.iter().all(|value| value.is_finite())
                && plane[..3].iter().any(|&value| value != 0.0)
        };
        if self
            .feature_section
            .as_ref()
            .is_some_and(|section| section.planes.iter().any(|plane| !valid_plane(plane)))
        {
            return Err(SectionError::Plane("feature_section".into()).into());
        }
        if self.sections.len() > MAX_PRESENTATION_SECTIONS {
            return Err(SectionError::TooMany.into());
        }
        let mut names = std::collections::HashSet::new();
        self.sections.iter().try_for_each(|section| {
            let name = section.name();
            if name.is_empty() || name.len() > MAX_SECTION_NAME || name.starts_with("__") {
                return Err(SectionError::Name.into());
            }
            if !names.insert(name) {
                return Err(SectionError::Duplicate(name.into()).into());
            }
            match section {
                PresentationSection::Active(section) => {
                    if !valid_plane(&section.plane) {
                        return Err(SectionError::Plane(name.into()).into());
                    }
                    // Membership is checked against the viewer's shown models by the presenter.
                    if section
                        .models
                        .as_ref()
                        .is_some_and(|models| models.iter().any(String::is_empty))
                    {
                        return Err(SectionError::Models.into());
                    }
                }
                PresentationSection::Remove(section) if !section.remove => {
                    return Err(SectionError::Remove.into());
                }
                PresentationSection::Remove(_) => {}
            }
            Ok(())
        })
    }
}

const MAX_SECTION_PLANES: usize = 3;
const MAX_PRESENTATION_SECTIONS: usize = 8;
const MAX_SECTION_NAME: usize = 64;
/// Maximum size of one live selection record, in bytes.
const MAX_SELECTION_BYTES: usize = 1_048_576;
/// Maximum total selected targets, hidden targets, revision states, faces, references and sections.
const MAX_SELECTION_ENTRIES: usize = 4096;
const MAX_SELECTION_SECTIONS: usize = 8;
/// Rounding allowance for the squared length of a serialized unit normal.
const SELECTION_NORMAL_ROUNDING: f64 = 1e-12;

#[derive(Debug, thiserror::Error)]
enum SelectionError {
    #[error("golf selection requires format 5; reload the page to replace an older selection")]
    Format,
    #[error("selection requires a valid format 5 record or null")]
    Invalid,
    #[error("selection exceeds 1 MiB")]
    TooLarge,
}

fn validate_selection(selection: &Value) -> Result<(), SelectionError> {
    if selection.is_null() {
        return Ok(());
    }
    if selection["format"] != 5 {
        return Err(SelectionError::Format);
    }
    if !valid_selection(selection) {
        return Err(SelectionError::Invalid);
    }
    if selection.to_string().len() > MAX_SELECTION_BYTES {
        return Err(SelectionError::TooLarge);
    }
    Ok(())
}

fn valid_selection_sections(value: &Value) -> bool {
    let Some(sections) = value.as_array() else {
        return false;
    };
    let mut names = std::collections::HashSet::new();
    sections.len() <= MAX_SELECTION_SECTIONS
        && sections.iter().all(|section| {
            let Some(fields) = section.as_object() else {
                return false;
            };
            let Some(name) = section["name"].as_str() else {
                return false;
            };
            let Some(plane) = section["plane"].as_array() else {
                return false;
            };
            fields.len() == 4
                && !name.is_empty()
                && name.len() <= MAX_SECTION_NAME
                && !name.starts_with("__")
                && names.insert(name)
                && section["on"].is_boolean()
                && if name == "user" {
                    section["by"] == "user"
                } else {
                    section["by"] == "agent" && section["on"] == true
                }
                && plane.len() == 4
                && plane.iter().all(|n| n.as_f64().is_some_and(f64::is_finite))
                && (plane[..3]
                    .iter()
                    .map(|n| n.as_f64().unwrap_or_default().powi(2))
                    .sum::<f64>()
                    - 1.0)
                    .abs()
                    <= SELECTION_NORMAL_ROUNDING
        })
}

fn valid_tree_target(target: &Value) -> bool {
    let Some(fields) = target.as_object() else {
        return false;
    };
    if fields.keys().any(|key| {
        ![
            "artifact",
            "report",
            "overlay",
            "fingerprint",
            "model",
            "occurrence",
            "part",
            "instance",
        ]
        .contains(&key.as_str())
    }) {
        return false;
    }
    let text = |key| {
        fields
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    };
    let artifact = text("artifact");
    let overlay = text("report") && text("overlay");
    text("fingerprint")
        && text("model")
        && (artifact != overlay)
        && (!artifact || (!fields.contains_key("report") && !fields.contains_key("overlay")))
        && (!overlay || !fields.contains_key("artifact"))
        && ["occurrence", "part", "instance"]
            .iter()
            .all(|key| !fields.contains_key(*key) || text(key))
}

fn valid_reference(reference: &Value) -> bool {
    let kind = reference["kind"].as_str().unwrap_or_default();
    let vector = |key| {
        reference[key].as_array().is_some_and(|items| {
            items.len() == 3
                && items
                    .iter()
                    .all(|item| item.as_f64().is_some_and(f64::is_finite))
        })
    };
    let named = reference["name"].as_str().is_some_and(|s| !s.is_empty());
    let attached = reference.get("on").is_none_or(|on| {
        ["part", "id", "instance"]
            .iter()
            .all(|key| on[*key].as_str().is_some_and(|s| !s.is_empty()))
    });
    named
        && attached
        && match kind {
            "point" => vector("at"),
            "line" => ["from", "to"]
                .iter()
                .all(|key| reference[*key].as_str().is_some_and(|s| !s.is_empty())),
            "axis" => vector("anchor") && vector("direction"),
            "plane" => vector("origin") && vector("normal"),
            _ => false,
        }
}

fn valid_selection(selection: &Value) -> bool {
    const MAX_SAFE: u64 = 9_007_199_254_740_991;
    let Some(fields) = selection.as_object() else {
        return false;
    };
    if [
        "format",
        "generation",
        "version",
        "at",
        "groups",
        "tree",
        "revisions",
        "sections",
        "omitted",
        "unsupported",
    ]
    .iter()
    .any(|key| !fields.contains_key(*key))
        || fields.len() != 10
        || selection["format"] != 5
        || !valid_selection_sections(&selection["sections"])
        || selection["at"].as_u64().is_none_or(|n| n > MAX_SAFE)
        || !selection["version"].is_null()
            && selection["version"].as_u64().is_none_or(|n| n > MAX_SAFE)
        || selection["omitted"].as_u64().is_none_or(|n| n > MAX_SAFE)
        || selection["unsupported"]
            .as_u64()
            .is_none_or(|n| n > MAX_SAFE)
        || selection["generation"].as_str().is_none_or(str::is_empty)
        || !selection["groups"].is_array()
        || !selection["tree"].is_object()
        || !selection["tree"]["hidden"].is_array()
        || !selection["revisions"].is_null() && !selection["revisions"].is_object()
    {
        return false;
    }
    let tree = &selection["tree"];
    if tree
        .as_object()
        .is_none_or(|fields| fields.len() != 2 || !fields.contains_key("selected"))
        || !tree["selected"].is_null() && !valid_tree_target(&tree["selected"])
        || tree["hidden"]
            .as_array()
            .is_none_or(|hidden| !hidden.iter().all(valid_tree_target))
    {
        return false;
    }
    if let Some(revision) = selection["revisions"].as_object()
        && (revision.len() < 4
            || revision.len() > 5
            || revision.keys().any(|key| {
                !["report", "from", "to", "fraction", "faceSharing"].contains(&key.as_str())
            })
            || ["report", "from", "to"].iter().any(|key| {
                revision
                    .get(*key)
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
            })
            || revision
                .get("fraction")
                .and_then(Value::as_f64)
                .is_none_or(|n| !n.is_finite() || !(0.0..=1.0).contains(&n))
            || revision
                .get("faceSharing")
                .is_some_and(|value| value.as_str() != Some("unsupported"))
            || (revision["from"] == revision["to"]) != (revision["fraction"].as_f64() == Some(0.0))
            || revision["from"] != revision["to"] && revision["fraction"].as_f64() == Some(1.0))
    {
        return false;
    }
    let entry_count = usize::from(!tree["selected"].is_null())
        + usize::from(!selection["revisions"].is_null())
        + tree["hidden"].as_array().map_or(0, Vec::len)
        + selection["sections"].as_array().map_or(0, Vec::len)
        + selection["groups"].as_array().map_or(0, |groups| {
            groups
                .iter()
                .map(|group| {
                    group["faces"].as_array().map_or(0, |faces| {
                        faces
                            .iter()
                            .map(|face| face["ids"].as_array().map_or(0, Vec::len))
                            .sum()
                    }) + group["references"].as_array().map_or(0, Vec::len)
                })
                .sum::<usize>()
        });
    if entry_count > MAX_SELECTION_ENTRIES {
        return false;
    }
    selection["groups"].as_array().is_some_and(|groups| {
        groups.len() <= 3 && {
            let mut colours = std::collections::HashSet::new();
            groups.iter().all(|group| {
                let colour = group["colour"].as_str().unwrap_or_default();
                ["orange", "green", "blue"].contains(&colour)
                    && colours.insert(colour)
                    && group["faces"].as_array().is_some_and(|faces| {
                        faces.iter().all(|face| {
                            face.as_object().is_some_and(|fields| {
                                fields.keys().all(|key| {
                                    ["artifact", "fingerprint", "occurrence", "part", "ids"]
                                        .contains(&key.as_str())
                                })
                            }) && face["part"].as_str().is_some_and(|s| !s.is_empty())
                                && ["fingerprint", "occurrence"].iter().all(|key| {
                                    face.get("artifact").is_some() == face.get(*key).is_some()
                                })
                                && (face.get("artifact").is_none()
                                    || ["artifact", "fingerprint", "occurrence"].iter().all(
                                        |key| face[*key].as_str().is_some_and(|s| !s.is_empty()),
                                    ))
                                && face["ids"].as_array().is_some_and(|ids| {
                                    !ids.is_empty()
                                        && ids.iter().all(|pick| {
                                            pick.as_object().is_some_and(|fields| {
                                                fields.keys().all(|key| {
                                                    ["id", "instance"].contains(&key.as_str())
                                                })
                                            }) && pick["id"].as_str().is_some_and(|s| !s.is_empty())
                                                && pick.get("instance").is_none_or(|instance| {
                                                    instance.as_str().is_some_and(|s| !s.is_empty())
                                                })
                                        })
                                })
                        })
                    })
                    && group["references"]
                        .as_array()
                        .is_some_and(|references| references.iter().all(valid_reference))
            })
        }
    })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum QuestionOption {
    Text(String),
    Visual {
        label: String,
        presentation: Box<Presentation>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub title: Option<String>,
    pub text: String,
    #[serde(default)]
    pub links: BTreeMap<String, Presentation>,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    pub presentation: Option<Presentation>,
    #[serde(default)]
    pub answer: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Activity {
    pub id: usize,
    pub tool: String,
    pub started: u64,
    pub finished: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    pub arguments: Value,
    pub result: Option<Value>,
    pub error: bool,
    pub presentation: Presentation,
    /// Whether the render waits for the page's capture. A restored record never waits.
    #[serde(
        default,
        skip_deserializing,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub awaits_capture: bool,
    /// Whether a headless page draws the render: no page the user sees drew it.
    #[serde(
        default,
        skip_deserializing,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub headless_capture: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Thread {
    pub id: usize,
    /// The agent session that opened it, on the page `golf live` serves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub auto_opened: bool,
    pub history_summary: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask_in_chat: bool,
    #[serde(default)]
    pub links: BTreeMap<String, Presentation>,
    #[serde(default)]
    pub closing_links: BTreeMap<String, Presentation>,
    pub started: u64,
    pub closed: Option<u64>,
    pub presentation: Option<Presentation>,
    pub summary: Option<String>,
    pub closing_presentation: Option<Presentation>,
    pub questions: Vec<Question>,
    pub activity: Vec<Activity>,
}

/// An answer the user sent to a question on the page.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct PageAnswer {
    thread: usize,
    question: usize,
    question_text: String,
    option: Option<String>,
    answer: String,
}

/// What `live.jsonl` keeps: the threads, the answers, and the page's events for the agent.
#[derive(Clone, Deserialize, Serialize)]
struct Saved {
    threads: Vec<Thread>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    posts: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    events: Vec<wake::PageEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    confirmed: Vec<wake::Confirmation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    progress_id: Option<u64>,
}

/// When a page last said it is open, and whether it said it is hidden, where it draws nothing.
#[derive(Clone, Copy)]
struct Seen {
    at: Instant,
    hidden: bool,
    /// Whether a headless or automated browser shows the page. It draws renders, but is not the
    /// user viewing the page.
    headless: bool,
}

#[derive(Clone, Default)]
struct State {
    threads: Vec<Thread>,
    posts: Vec<Value>,
    active: Option<usize>,
    enabled: bool,
    /// When a page that is not headless last said it is open.
    ready: Option<Instant>,
    /// The pages open within [`VIEWER_LEASE`], by the name each sends with its readiness.
    pages: BTreeMap<String, Seen>,
    acknowledgements: Value,
    displayed_models: Option<BTreeMap<String, String>>,
    renderer_stage: Option<crate::renderer_stage::RendererStage>,
    renderer_revision: u64,
    renderer_delivered: BTreeMap<(String, String), u64>,
    /// The renders waiting for the page's capture, by thread and activity.
    awaited: std::collections::BTreeSet<(usize, usize)>,
    /// The captures that came for them.
    captures: BTreeMap<(usize, usize), Capture>,
    /// The page server `golf live` runs, where the agent is woken rather than waiting.
    wake: Option<wake::Wake>,
    /// golf's own headless browser.
    browser: HeadlessBrowser,
    selection: Option<Value>,
    selection_at: u64,
    selection_revision: u64,
    selection_delivered: BTreeMap<(String, String), u64>,
    /// Events and confirmations restored before the live process attaches.
    kept: (Vec<wake::PageEvent>, Vec<wake::Confirmation>),
}

#[derive(Clone, Default)]
struct Capture {
    /// The images of the first page that drew the render.
    drawn: Option<Drawn>,
    /// Why pages could not draw the render, by page name.
    errors: BTreeMap<String, String>,
    /// The pages that said they draw the render.
    drawing: std::collections::BTreeSet<String>,
}

#[derive(Clone)]
struct Drawn {
    images: Vec<std::path::PathBuf>,
    /// Whether a headless or automated browser drew them.
    headless: bool,
    /// `hardware` or `swiftshader`, where a headless page said which WebGL drew them.
    gpu: Option<String>,
}

/// golf's own headless browser, which draws the renders no page the user sees draws.
#[derive(Clone, Debug, Default)]
enum HeadlessBrowser {
    /// This page server started none.
    #[default]
    Unstarted,
    /// It runs or starts, and its page is named `page`.
    Running { page: String },
    /// It cannot run, for this reason.
    Unavailable(String),
}

pub struct Live {
    project: Project,
    state: Mutex<State>,
    log: Mutex<progress::Log>,
    changed: Condvar,
    endpoint: Mutex<Option<String>>,
    pub(super) generation: String,
    agent_token: String,
    assets: Mutex<Option<std::path::PathBuf>>,
    dev_assets: std::sync::OnceLock<dev::Assets>,
    /// The worker `golf live open` holds for calls from other `golf` processes.
    held: std::sync::OnceLock<call::Held>,
    pub stopped: AtomicBool,
    /// When the page server last took a request.
    last_request: Mutex<Instant>,
    /// The `golf` processes that began a command here and still run: each one's start time, as
    /// `claude::started_at` gives it, by its number.
    local: Mutex<BTreeMap<u32, i64>>,
    /// The outcomes of the latest requests that gave a `request_id`.
    requests: Mutex<wake::Requests>,
    #[cfg(test)]
    duplicate_waiting: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    /// Optional automatic event & blob pusher to the project's private ChatGPT Site.
    pub(crate) site_push: site_push::SitePush,
    /// The thread that runs golf's headless browser.
    browser_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

pub(crate) struct RuntimeAssets {
    pub folder: std::path::PathBuf,
}

/// The live page's own files beside `live.html`, which every copy of the page ships with the
/// runtime: `golf page prepare` and the ChatGPT Site install.
pub(crate) const PAGE_FILES: [&str; 8] = [
    "live.js",
    "live.css",
    "report-style.css",
    "revisions.js",
    "version-list.js",
    "system-playback.js",
    "selection.js",
    "render-capture.js",
];

pub(crate) fn runtime_file_names() -> impl Iterator<Item = &'static str> {
    golf_guidance::RUNTIME_FILES
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

pub(crate) fn page_assets() -> io::Result<std::path::PathBuf> {
    asset_folders()
        .into_iter()
        .find(|folder| folder.join("stage.js").is_file())
        .ok_or_else(|| {
            invalid("The live page files are missing; set GOLF_LIVE_ASSETS to their folder")
        })
}

pub(crate) fn runtime_assets() -> io::Result<RuntimeAssets> {
    Ok(RuntimeAssets {
        folder: crate::runtime::local_assets().map_err(io::Error::other)?,
    })
}

/// Reads the project's activity and posts for a static viewer snapshot.
pub(crate) fn static_snapshot(project: &Project) -> io::Result<Value> {
    let path = project.out().join("live.jsonl");
    let (saved, log) = match fs::read(&path) {
        Ok(bytes) => progress::Log::replay(&bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (None, progress::Log::default()),
        Err(e) => return Err(e),
    };
    let threads = saved.as_ref().map_or_else(Vec::new, |s| s.threads.clone());
    let posts = saved.as_ref().map_or_else(Vec::new, |s| s.posts.clone());
    Ok(json!({
        "threads": threads,
        "posts": posts,
        "events": [],
        "agent": null,
        "progress_id": log.id(),
    }))
}

/// Where the live page's files may be: `GOLF_LIVE_ASSETS`, then `live` beside the binary's
/// folder, as the wheel and `oss//golf_live:dist` lay them out, then beside the binary.
pub(crate) fn asset_folders() -> Vec<std::path::PathBuf> {
    let given = std::env::var_os("GOLF_LIVE_ASSETS").map(std::path::PathBuf::from);
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .map(|bin| [bin.join("../live"), bin.join("live")]);
    given
        .into_iter()
        .chain(beside.into_iter().flatten())
        .collect()
}

// Compare all bytes even when the lengths differ. Tokens are short, fixed-size strings.
fn constant_time_eq(a: &str, b: &str) -> bool {
    let mut difference = a.len() ^ b.len();
    for (index, byte) in a.bytes().enumerate() {
        difference |= usize::from(byte ^ b.as_bytes().get(index).copied().unwrap_or(0));
    }
    for byte in b.as_bytes().get(a.len()..).unwrap_or_default() {
        difference |= usize::from(*byte);
    }
    difference == 0
}

#[cfg(test)]
mod token_tests {
    use super::constant_time_eq;

    #[test]
    fn tokens_match_only_when_all_bytes_and_lengths_match() {
        assert!(constant_time_eq("abc123", "abc123"));
        assert!(!constant_time_eq("abc123", "abc124"));
        assert!(!constant_time_eq("abc123", "abc12"));
        assert!(!constant_time_eq("abc123", "abc1234"));
        assert!(!constant_time_eq("", "a"));
    }
}

/// Records loop pass counts and monotonic elapsed seconds when `GOLF_LIVE_TEST_LOOP_FILE` is set.
/// `at` is seconds since this loop started, not a system clock: compare it only with other `at`
/// values of the same loop, never with a test's `time.monotonic()`. `stops` counts the passes that
/// scheduled a stop of what the loop watches, such as an idle worker.
pub(super) struct LoopRecord {
    folder: std::path::PathBuf,
    name: String,
    started: Instant,
    passes: u64,
    stops: u64,
}

impl LoopRecord {
    pub(super) fn from_env(suffix: &str) -> Option<Self> {
        let base = std::env::var_os("GOLF_LIVE_TEST_LOOP_FILE").filter(|v| !v.is_empty())?;
        let mut path = base;
        path.push(".");
        path.push(suffix);
        let path = std::path::PathBuf::from(path);
        let name = path.file_name()?.to_str()?.to_owned();
        let folder = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."))
            .to_path_buf();
        Some(Self {
            folder,
            name,
            started: Instant::now(),
            passes: 0,
            stops: 0,
        })
    }

    pub(super) fn record(&mut self, now: Instant, stopped: bool) {
        self.passes += 1;
        self.stops += u64::from(stopped);
        let line = json!({
            "passes": self.passes,
            "stops": self.stops,
            "at": now.duration_since(self.started).as_secs_f64(),
        })
        .to_string();
        let _ = http::write_private(&self.folder, &self.name, line.as_bytes());
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

impl Live {
    pub fn new(project: Project) -> Arc<Self> {
        Arc::new(Self {
            project,
            state: Mutex::new(State::default()),
            log: Mutex::new(progress::Log::default()),
            changed: Condvar::new(),
            endpoint: Mutex::new(None),
            generation: http::random_hex(16),
            agent_token: http::random_hex(16),
            assets: Mutex::new(None),
            dev_assets: std::sync::OnceLock::new(),
            held: std::sync::OnceLock::new(),
            stopped: AtomicBool::new(false),
            last_request: Mutex::new(Instant::now()),
            local: Mutex::new(BTreeMap::new()),
            requests: Mutex::new(wake::Requests::default()),
            #[cfg(test)]
            duplicate_waiting: Mutex::new(None),
            site_push: site_push::SitePush::default(),
            browser_thread: Mutex::new(None),
        })
    }

    pub(super) fn check_agent_token(&self, body: &Value) -> io::Result<()> {
        let error = match body["token"].as_str() {
            None => {
                "The live process is from a different golf. Stop that process outside golf (stop --force cannot work), then run golf setup again."
            }
            Some(token) if !constant_time_eq(token, &self.agent_token) => {
                "The agent token belongs to an earlier live process. Run golf live status to reconnect; if it cannot connect, restart golf live open."
            }
            Some(_) => return Ok(()),
        };
        Err(io::Error::new(io::ErrorKind::PermissionDenied, error))
    }

    pub(super) fn requested(&self) {
        *calls::lock(&self.last_request) = Instant::now();
    }

    #[cfg(test)]
    pub(super) fn requested_at(&self, now: Instant) {
        *calls::lock(&self.last_request) = now;
    }

    /// How long the page has been unused at `now`: no request and no page open. `None` while a
    /// command runs or a page, headless or not, is open; golf's own headless page does not count.
    pub(crate) fn unused_for(&self, now: Instant) -> Option<Duration> {
        if self.working(now) || self.state().others_open(now) {
            return None;
        }
        Some(now.duration_since(*calls::lock(&self.last_request)))
    }

    /// Whether a command runs: a call not yet given its outcome, or a `golf` process that began a
    /// command here and still runs, until it has read its reply and exited.
    pub(crate) fn working(&self, now: Instant) -> bool {
        let mut local = calls::lock(&self.local);
        local.retain(|pid, started| claude::still_running(*pid, *started));
        !local.is_empty() || self.held.get().is_some_and(|held| held.unfinished(now))
    }

    /// Notes that process `pid` runs a command, recorded on the page or not.
    pub(super) fn begun_by(&self, pid: u32) {
        if let Some(started) = claude::started_at(pid) {
            calls::lock(&self.local).insert(pid, started);
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn saved(state: &State) -> Saved {
        let (events, confirmed) = state.wake.as_ref().map_or_else(
            || state.kept.clone(),
            |w| (w.events.clone(), w.confirmed.clone()),
        );
        Saved {
            threads: state.threads.clone(),
            posts: state.posts.clone(),
            events,
            confirmed,
            progress_id: None,
        }
    }

    fn save_events(
        &self,
        previous: &State,
        state: &State,
        mut events: Vec<(&'static str, Value)>,
    ) -> io::Result<()> {
        fs::create_dir_all(self.project.out())?;
        let path = self.project.out().join("live.jsonl");
        let mut log = calls::lock(&self.log);
        if log.id() == 0 {
            log.checkpoint(&path, Self::saved(previous))?;
        }
        events.extend(progress::changed_events(
            &Self::saved(previous),
            &Self::saved(state),
        ));
        log.append(&path, events, Self::saved(state))?;
        self.changed.notify_all();
        Ok(())
    }

    pub(crate) fn post(&self, data: Value) -> io::Result<Value> {
        let mut state = self.state();
        let previous = state.clone();
        let name = data["name"].clone();
        state.posts.retain(|post| post["name"] != name);
        if data["cleared"] != true {
            state.posts.push(data.clone());
        }
        if let Err(error) = self.save_events(&previous, &state, vec![("content_posted", data)]) {
            *state = previous;
            return Err(error);
        }
        Ok(json!({"posted":name,"progress_id":calls::lock(&self.log).id()}))
    }

    fn progress_after(&self, cursor: u64) -> Option<Vec<(u64, String)>> {
        calls::lock(&self.log).later(cursor)
    }

    fn publish_phase(&self, entry: (usize, usize), phase: &str) {
        let (thread, activity) = entry;
        let mut state = self.state();
        let Some(item) = state
            .threads
            .get_mut(thread)
            .and_then(|t| t.activity.get_mut(activity))
        else {
            return;
        };
        if item.finished.is_some() {
            return;
        }
        let phase: String = phase.chars().take(120).collect();
        if item.phase.as_deref() == Some(&phase) {
            return;
        }
        let previous = state.clone();
        state.threads[thread].activity[activity].phase = Some(phase.clone());
        if let Err(error) = self.save_events(
            &previous,
            &state,
            vec![(
                "activity_phase",
                json!({"thread":state.threads[thread].id,
                "activity":state.threads[thread].activity[activity].id,"phase":phase}),
            )],
        ) {
            state.threads[thread].activity[activity].phase =
                previous.threads[thread].activity[activity].phase.clone();
            eprintln!("golf live: recording phase: {error}");
        }
    }

    fn start(self: &Arc<Self>) -> io::Result<Option<String>> {
        let mut endpoint = self.endpoint.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(url) = &*endpoint {
            return Ok(Some(url.clone()));
        }
        let (assets, error) = match self.assets() {
            Ok(assets) => (Some(assets), None),
            Err(e) => (None, Some(e.to_string())),
        };
        self.start_with_assets(assets, error, &mut endpoint)
    }

    /// Starts the live page and gives its URL.
    pub fn open_page(self: &Arc<Self>) -> io::Result<Option<String>> {
        self.start()
    }

    pub fn assets(&self) -> io::Result<std::path::PathBuf> {
        if let Some(assets) = self
            .assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return Ok(assets);
        }
        let folder = runtime_assets()?.folder;
        if [
            "live.html",
            "stage.html",
            "stage.js",
            "components/viewer.js",
            "components/selection.js",
            "components/revisions.js",
        ]
        .iter()
        .all(|name| folder.join(name).is_file())
        {
            Ok(folder)
        } else {
            Err(invalid(
                "the live page's files are missing: install golf-live's wheel, or set GOLF_LIVE_ASSETS to a folder with live.html, stage.html and its viewer assets",
            ))
        }
    }

    pub(super) fn load_log(&self) -> io::Result<()> {
        let mut state = self.state();
        match progress::Log::read(&self.project.out().join("live.jsonl")) {
            Ok((text, folder)) => {
                let (saved, mut log) = progress::Log::replay(&text);
                log.set_folder(folder);
                if log.unreadable_tail(&self.project.out().join("live.jsonl"), &text)? {
                    log.checkpoint(
                        &self.project.out().join("live.jsonl"),
                        saved.clone().unwrap_or_else(|| Self::saved(&state)),
                    )?;
                    if let Some(notice) = &log.notice {
                        eprintln!("golf live: {notice}");
                    }
                }
                *calls::lock(&self.log) = log;
                if let Some(saved) = saved {
                    state.threads = saved.threads;
                    state.posts = saved.posts;
                    state.active = state.threads.iter().rposition(|t| t.closed.is_none());
                    match &mut state.wake {
                        Some(wake) => {
                            wake.events = saved.events;
                            wake.confirmed = saved.confirmed;
                        }
                        None => state.kept = (saved.events, saved.confirmed),
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        state.enabled = true;
        Ok(())
    }

    pub(super) fn start_with_assets(
        self: &Arc<Self>,
        assets: Option<std::path::PathBuf>,
        page_error: Option<String>,
        endpoint: &mut Option<String>,
    ) -> io::Result<Option<String>> {
        let lock = http::lock_for_start(&self.project.out())?;
        self.load_log()?;
        let mut state = self.state();
        {
            // Interrupted work stays visible, but does not resume timers or block the new session.
            let previous = state.clone();
            let mut events = Vec::new();
            for thread in state.threads.iter_mut().filter(|t| t.closed.is_none()) {
                let mut running = false;
                for activity in thread.activity.iter_mut().filter(|a| a.finished.is_none()) {
                    if headless::active(&self.project, (thread.id, activity.id))? {
                        running = true;
                        continue;
                    }
                    activity.finished = Some(now());
                    activity.phase = None;
                    activity.error = true;
                    activity.result = Some(
                        json!({"error":{"kind":"interrupted","message":"Session ended before this action finished."}}),
                    );
                    events.push(progress::activity("activity_finished", thread.id, activity));
                }
                if running {
                    continue;
                }
                thread.closed = Some(now());
                thread.summary = Some("Session ended before this thread was closed.".into());
                events.push(("thread_closed", json!(thread)));
            }
            if !events.is_empty()
                && let Err(error) = self.save_events(&previous, &state, events)
            {
                eprintln!("golf live: recording interrupted work: {error}");
            }
            state.active = state
                .threads
                .iter()
                .rposition(|thread| thread.closed.is_none());
        }
        let url = http::start_locked(self.clone(), assets.clone(), page_error, lock)?;
        *self.assets.lock().unwrap_or_else(|e| e.into_inner()) = assets;
        state.enabled = true;
        *endpoint = url.clone();
        Ok(url)
    }

    #[cfg(test)]
    fn command(
        self: &Arc<Self>,
        tool: &str,
        value: Value,
        cancel: &AtomicBool,
    ) -> io::Result<Value> {
        self.command_with_resolver(tool, value, cancel, &mut |_| {
            Err(invalid("no feature resolver"))
        })
    }

    fn command_with_resolver(
        self: &Arc<Self>,
        tool: &str,
        value: Value,
        _cancel: &AtomicBool,
        resolve: &mut dyn FnMut(Value) -> io::Result<Value>,
    ) -> io::Result<Value> {
        if !["live_message", "live_close"].contains(&tool) {
            return Err(invalid("unknown live tool"));
        }
        #[derive(Deserialize, Default)]
        #[serde(deny_unknown_fields)]
        struct Args {
            message: Option<String>,
            #[serde(default)]
            ask_in_chat: bool,
            title: Option<String>,
            history_summary: Option<String>,
            summary: Option<String>,
            presentation: Option<Presentation>,
            questions: Option<Vec<Question>>,
            #[serde(default)]
            links: BTreeMap<String, Presentation>,
        }
        let value = if value.is_null() { json!({}) } else { value };
        let mut args: Args = serde_json::from_value(value.clone())?;
        if args.ask_in_chat && tool != "live_message" {
            return Err(invalid("ask_in_chat belongs on a live message"));
        }
        validate_links(&args.links)?;
        for (name, value, limit) in [
            ("title", &args.title, MAX_TITLE),
            (
                "history_summary",
                &args.history_summary,
                MAX_HISTORY_SUMMARY,
            ),
        ] {
            if value
                .as_ref()
                .is_some_and(|v| v.trim().is_empty() || v.len() > limit || v.contains(['\n', '\r']))
            {
                return Err(invalid(format!(
                    "{name} must be one nonempty line of at most {limit} bytes"
                )));
            }
        }
        if let Some(p) = &args.presentation {
            p.validate()?;
        }
        if tool == "live_message" || tool == "live_close" {
            if !self.state().enabled {
                return Err(invalid("start golf live open first"));
            }
            // The CLI may already have resolved feature cuts before sending these arguments.
            let mut value = value;
            resolve_presentations(&mut value, resolve)?;
            args = serde_json::from_value(value)?;
            let mut state = self.state();
            if !state.enabled {
                return Err(invalid("start golf live open first"));
            }
            let previous = state.clone();
            if tool == "live_message" {
                let message = args
                    .message
                    .filter(|s| !s.trim().is_empty() && s.len() <= MAX_TEXT)
                    .ok_or_else(|| invalid("message must contain 1–4000 bytes"))?;
                if let Some(id) = state.active {
                    // In an open thread, the message is a progress note in it.
                    let thread = &mut state.threads[id];
                    let at = now();
                    let mut arguments = json!({"message": message, "links": args.links});
                    if args.ask_in_chat {
                        arguments["ask_in_chat"] = json!(true);
                    }
                    thread.activity.push(Activity {
                        id: thread.activity.len(),
                        tool: "note".to_owned(),
                        started: at,
                        finished: Some(at),
                        phase: None,
                        arguments,
                        result: None,
                        error: false,
                        presentation: args.presentation.unwrap_or_default(),
                        awaits_capture: false,
                        headless_capture: false,
                    });
                    let renamed = thread.auto_opened && args.title.is_some();
                    if renamed {
                        thread.title = args.title.clone();
                        thread.auto_opened = false;
                    }
                    let mut events = Vec::new();
                    if renamed {
                        events.push(("thread_updated", json!(&state.threads[id])));
                    }
                    events.push(progress::activity(
                        "note_added",
                        id,
                        state.threads[id]
                            .activity
                            .last()
                            .ok_or_else(|| invalid("missing note"))?,
                    ));
                    if let Err(error) = self.save_events(&previous, &state, events) {
                        *state = previous;
                        return Err(error);
                    }
                    self.changed.notify_all();
                    let mut reply = json!({"thread": id, "note": true});
                    if args.title.is_some() && !renamed {
                        reply["warnings"] = json!(["the thread is already open; title ignored"]);
                    }
                    return Ok(reply);
                }
                let id = state.threads.len();
                let session = wake::owner_id(&state);
                state.threads.push(Thread {
                    id,
                    session,
                    title: args.title,
                    auto_opened: false,
                    history_summary: None,
                    message,
                    ask_in_chat: args.ask_in_chat,
                    links: args.links,
                    closing_links: BTreeMap::new(),
                    started: now(),
                    closed: None,
                    presentation: args.presentation,
                    summary: None,
                    closing_presentation: None,
                    questions: vec![],
                    activity: vec![],
                });
                state.active = Some(id);
            } else {
                let summary = args
                    .summary
                    .filter(|s| !s.trim().is_empty() && s.len() <= MAX_TEXT)
                    .ok_or_else(|| invalid("summary must contain 1–4000 bytes"))?;
                let questions = args.questions.unwrap_or_default();
                if questions.len() > MAX_QUESTIONS {
                    return Err(invalid("at most 12 questions"));
                }
                for q in &questions {
                    validate_links(&q.links)?;
                    let mut labels = std::collections::BTreeSet::new();
                    for option in &q.options {
                        let label = match option {
                            QuestionOption::Text(label) => label,
                            QuestionOption::Visual {
                                label,
                                presentation,
                            } => {
                                presentation.validate()?;
                                label
                            }
                        };
                        if label.trim().is_empty()
                            || label.len() > MAX_TEXT
                            || !labels.insert(label)
                        {
                            return Err(invalid(
                                "option labels must be unique and contain 1–4000 bytes",
                            ));
                        }
                    }
                    if q.title.as_ref().is_some_and(|v| {
                        v.trim().is_empty() || v.len() > MAX_TITLE || v.contains(['\n', '\r'])
                    }) {
                        return Err(invalid(
                            "question title must be one nonempty line of at most 120 bytes",
                        ));
                    }
                    if q.text.trim().is_empty() || q.text.len() > MAX_TEXT || q.answer.is_some() {
                        return Err(invalid(
                            "questions need text and cannot supply their own answer",
                        ));
                    }
                    if let Some(p) = &q.presentation {
                        p.validate()?;
                    }
                }
                let id = state.active.ok_or_else(|| invalid("no active thread"))?;
                let thread = &mut state.threads[id];
                thread.summary = Some(summary);
                thread.history_summary = args.history_summary;
                thread.closing_links = args.links;
                thread.closed = Some(now());
                thread.questions = questions;
                thread.closing_presentation = args.presentation;
                state.active = None;
            }
            let id = if tool == "live_message" {
                state.active
            } else {
                previous.active
            };
            let event = id
                .and_then(|id| {
                    state.threads.get(id).map(|thread| {
                        (
                            if tool == "live_message" {
                                "thread_opened"
                            } else {
                                "thread_closed"
                            },
                            json!(thread),
                        )
                    })
                })
                .into_iter()
                .collect();
            if let Err(error) = self.save_events(&previous, &state, event) {
                *state = previous;
                return Err(error);
            }
            self.changed.notify_all();
            let id = id.ok_or_else(|| invalid("missing thread"))?;
            return if tool == "live_message" {
                Ok(json!({"thread": id, "note": false, "viewer_connected": state.connected()}))
            } else {
                Ok(json!({"thread": id,
                    "questions": (0..state.threads[id].questions.len()).collect::<Vec<_>>(),
                    "viewer_connected": state.connected(), "warnings": []}))
            };
        }
        Ok(self.snapshot())
    }

    pub fn snapshot(&self) -> Value {
        let endpoint = self
            .endpoint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let state = self.state();
        json!({"project":self.project.root,"generation":self.generation,"url":endpoint,"viewer_connected":state.connected(),"active_thread":state.active,"threads":state.threads,"posts":state.posts,
            "presentations":state.acknowledgements,
            "last_displayed_models":state.displayed_models,
            "renderer_stage":state.renderer_stage,
            "agent":state.wake.as_ref().map(wake::Wake::snapshot),
            "events":state.wake.as_ref().map(|w| &w.events),
            "progress_id":calls::lock(&self.log).id(),
            "progress_warning":calls::lock(&self.log).notice})
    }

    pub fn before(&self, tool: &str, arguments: &Value) -> io::Result<Option<(usize, usize)>> {
        if ![
            "build",
            "analyse",
            "inspect",
            "features",
            "validate",
            "contacts",
            "render",
            "export",
            "compare_assemblies",
        ]
        .contains(&tool)
        {
            return Ok(None);
        }
        let state = self.state();
        if !state.enabled {
            return Ok(None);
        }
        self.record_command(state, tool, arguments).map(Some)
    }

    pub fn after(&self, entry: Option<(usize, usize)>, outcome: &mut Outcome, cancel: &AtomicBool) {
        let Some((thread, activity)) = entry else {
            return;
        };
        let mut state = self.state();
        let previous = state.clone();
        let item = &mut state.threads[thread].activity[activity];
        item.finished = Some(now());
        item.phase = None;
        item.error = outcome.error;
        item.presentation = automatic(&item.tool, &item.arguments, &outcome.value);
        item.result = Some(outcome.value.clone());
        let render = item.tool == "render" && !item.error;
        // A saved model the page cannot read, one outside the project, is not sent to it.
        let readable =
            outcome.value["model_fingerprint"].is_null() || outcome.value["artifact"].is_string();
        let capture = render && readable && state.can_draw();
        if render && !capture {
            let reason = match readable {
                false => OUTSIDE_PROJECT,
                true => state.no_user_page(),
            };
            let mut skipped = vec![json!({"renderer": "live page", "reason": reason})];
            // Where golf's headless browser cannot run, nor can a one-off one.
            if let (true, HeadlessBrowser::Unavailable(reason)) = (readable, &state.browser) {
                skipped.push(json!({"renderer": "headless live page", "reason": reason}));
            }
            let renderer = &mut outcome.value["renderer"];
            if !renderer.is_object() {
                *renderer = json!({});
            }
            renderer["page_error"] = skipped[0]["reason"].clone();
            renderer["skipped"] = json!(skipped);
        }
        state.threads[thread].activity[activity].awaits_capture = capture;
        let message = state.threads[thread].message.clone();
        if state.threads[thread].activity[activity].tool == "compare_assemblies" {
            // Its result is the source report unchanged; activity is recorded only in live state.
            if let Err(error) = self.save_events(
                &previous,
                &state,
                vec![progress::activity(
                    "activity_finished",
                    thread,
                    &state.threads[thread].activity[activity],
                )],
            ) {
                eprintln!("golf: saving comparison activity: {error}");
            }
            return;
        }
        let mut events = vec![progress::activity(
            "activity_finished",
            thread,
            &state.threads[thread].activity[activity],
        )];
        events.extend(progress::outcome_events(
            thread,
            &state.threads[thread].activity[activity],
        ));
        if let Err(e) = self.save_events(&previous, &state, events) {
            outcome.value["live_warning"] = json!(e.to_string());
        }
        let reminder = if state.threads[thread].auto_opened {
            "golf opened a Commands thread. Name it with a title on your next golf live message."
        } else {
            "Use golf live message to show progress. When a decision is needed, show its geometry with ask_in_chat and ask one question in the main chat."
        };
        outcome.value["live"] = json!({"thread":thread,"message":message,"reminder":reminder});
        if capture {
            let drawn = std::mem::take(&mut outcome.images);
            let drawn_value = outcome.value.clone();
            let key = (thread, activity);
            state.awaited.insert(key);
            let (state_after, page, skipped) = self.await_capture(state, key, cancel);
            state = state_after;
            // A capture that comes later is for no one.
            state.awaited.remove(&key);
            state.captures.remove(&key);
            match page {
                Some(page) => {
                    outcome.images = page.images;
                    outcome.value["images"] = json!(
                        outcome
                            .images
                            .iter()
                            .map(|p| json!({"file":self.project.relative(p)}))
                            .collect::<Vec<_>>()
                    );
                    outcome.value["paths"] = json!(
                        outcome
                            .images
                            .iter()
                            .enumerate()
                            .map(|(i, p)| (format!("capture_{i}"), self.project.relative(p)))
                            .collect::<std::collections::BTreeMap<_, _>>()
                    );
                    let source = match page.headless {
                        true => "headless live page",
                        false => "live page",
                    };
                    let mut renderer = json!({"name":"cinema-js","source":source});
                    if let Some(gpu) = page.gpu {
                        renderer["gpu"] = json!(gpu);
                    }
                    if !skipped.is_empty() {
                        renderer["skipped"] = json!(skipped);
                    }
                    outcome.value["renderer"] = renderer;
                    // The worker's warnings are about the meshes it drew from, not the page's.
                    if let Some(value) = outcome.value.as_object_mut() {
                        value.remove("warnings");
                    }
                }
                None => {
                    // No page drew it: the reply says why each did not.
                    outcome.images = drawn;
                    outcome.value = drawn_value;
                    let renderer = &mut outcome.value["renderer"];
                    if !renderer.is_object() {
                        *renderer = json!({});
                    }
                    renderer["page_error"] = skipped
                        .first()
                        .map_or_else(|| json!(crate::render::NO_PAGE), |s| s["reason"].clone());
                    renderer["skipped"] = json!(skipped);
                }
            }
            let previous = state.clone();
            let item = &mut state.threads[thread].activity[activity];
            item.error = outcome.error;
            item.result = Some(outcome.value.clone());
            item.awaits_capture = false;
            item.headless_capture = false;
            if let Err(e) = self.save_events(
                &previous,
                &state,
                vec![progress::activity(
                    "activity_updated",
                    thread,
                    &state.threads[thread].activity[activity],
                )],
            ) {
                outcome.value["live_warning"] = json!(e.to_string());
            }
        }
    }

    /// Waits for a page to draw render `key`: a page the user sees first, then a headless page
    /// where none did. Gives the state, the images of the page that drew it, and why each page
    /// before it did not.
    fn await_capture<'a>(
        &'a self,
        mut state: MutexGuard<'a, State>,
        key: (usize, usize),
        cancel: &AtomicBool,
    ) -> (MutexGuard<'a, State>, Option<Drawn>, Vec<Value>) {
        let ended = || cancel.load(Ordering::SeqCst) || self.stopped.load(Ordering::SeqCst);
        let mut skipped = Vec::new();
        let drawn = |state: &State| {
            state
                .captures
                .get(&key)
                .and_then(|capture| capture.drawn.clone())
        };
        if state.pages_shown(false).is_empty() {
            skipped.push(json!({"renderer": "live page", "reason": state.no_user_page()}));
        } else {
            let start = Instant::now();
            let reason = loop {
                if drawn(&state).is_some() || ended() {
                    break None;
                }
                let pages = state.pages_shown(false);
                let capture = state.captures.get(&key).cloned().unwrap_or_default();
                let answered = pages.iter().any(|page| {
                    capture.drawing.contains(page) || capture.errors.contains_key(page)
                });
                if pages.is_empty() {
                    break Some(PAGE_GONE.to_owned());
                }
                if pages.iter().all(|page| capture.errors.contains_key(page)) {
                    let errors = pages
                        .iter()
                        .filter_map(|page| capture.errors.get(page).cloned())
                        .collect::<std::collections::BTreeSet<_>>();
                    break Some(format!(
                        "live page capture failed: {}",
                        errors.into_iter().collect::<Vec<_>>().join("; ")
                    ));
                }
                if !answered && start.elapsed() >= ACK_WAIT {
                    break Some(NO_ACK.to_owned());
                }
                if start.elapsed() >= CAPTURE_WAIT {
                    break Some(NO_CAPTURE.to_owned());
                }
                state = self
                    .changed
                    .wait_timeout(state, WAIT_POLL)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            };
            if let Some(reason) = reason {
                skipped.push(json!({"renderer": "live page", "reason": reason}));
            }
        }
        if let Some(page) = drawn(&state) {
            return (state, Some(page), skipped);
        }
        if ended() {
            return (state, None, skipped);
        }
        let starting = matches!(state.browser, HeadlessBrowser::Running { .. });
        if state.pages_shown(true).is_empty() && !starting {
            if let HeadlessBrowser::Unavailable(reason) = &state.browser {
                skipped.push(json!({"renderer": "headless live page", "reason": reason}));
            }
            return (state, None, skipped);
        }
        // Headless pages draw only the renders given to them.
        let previous = state.clone();
        state.threads[key.0].activity[key.1].headless_capture = true;
        if let Err(error) = self.save_events(
            &previous,
            &state,
            vec![progress::activity(
                "activity_updated",
                key.0,
                &state.threads[key.0].activity[key.1],
            )],
        ) {
            skipped.push(json!({"renderer": "headless live page", "reason": error.to_string()}));
            return (state, None, skipped);
        }
        let start = Instant::now();
        let mut opened = None;
        let reason = loop {
            if drawn(&state).is_some() || ended() {
                break None;
            }
            let pages = state.pages_shown(true);
            let capture = state.captures.get(&key).cloned().unwrap_or_default();
            if !pages.is_empty() {
                opened.get_or_insert_with(Instant::now);
                if pages.iter().all(|page| capture.errors.contains_key(page)) {
                    let errors = pages
                        .iter()
                        .filter_map(|page| capture.errors.get(page).cloned())
                        .collect::<std::collections::BTreeSet<_>>();
                    break Some(format!(
                        "capture failed: {}",
                        errors.into_iter().collect::<Vec<_>>().join("; ")
                    ));
                }
            } else if let HeadlessBrowser::Unavailable(reason) = &state.browser {
                break Some(reason.clone());
            } else if !matches!(state.browser, HeadlessBrowser::Running { .. }) {
                break Some("the headless page closed while it drew".to_owned());
            }
            match opened {
                Some(at) if at.elapsed() >= CAPTURE_WAIT => break Some(NO_CAPTURE.to_owned()),
                None if start.elapsed() >= HEADLESS_START => {
                    break Some(format!(
                        "golf's headless browser did not open its page within {} seconds",
                        HEADLESS_START.as_secs()
                    ));
                }
                _ => {}
            }
            state = self
                .changed
                .wait_timeout(state, WAIT_POLL)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        };
        if let Some(reason) = reason {
            skipped.push(json!({"renderer": "headless live page", "reason": reason}));
        }
        let page = drawn(&state);
        (state, page, skipped)
    }

    /// Starts golf's headless browser in the background on the page server at `url`, or, with
    /// `off`, records why it does not run. It stops when the page server does.
    pub(crate) fn start_browser(self: &Arc<Self>, url: Option<&str>, off: Option<String>) {
        let off = off.or_else(|| {
            url.is_none()
                .then(|| "the live page is unavailable".to_owned())
        });
        if let Some(reason) = off {
            return self.set_browser(HeadlessBrowser::Unavailable(reason));
        }
        let (live, url) = (self.clone(), url.unwrap_or_default().to_owned());
        self.set_browser(HeadlessBrowser::Running {
            page: String::new(),
        });
        let spawned = std::thread::Builder::new()
            .name("golf-live-browser".into())
            .spawn(move || live.run_browser(&url));
        match spawned {
            Ok(thread) => *calls::lock(&self.browser_thread) = Some(thread),
            Err(error) => self.set_browser(HeadlessBrowser::Unavailable(error.to_string())),
        }
    }

    /// Waits, once the page server has stopped, until golf's headless browser has exited and its
    /// profile folder is removed.
    pub(crate) fn browser_stopped(&self) {
        if let Some(thread) = calls::lock(&self.browser_thread).take() {
            let _ = thread.join();
        }
    }

    /// Runs golf's headless browser on its page until the page server stops, and starts it once
    /// more if it exits.
    fn run_browser(&self, url: &str) {
        use crate::render::browser;
        let found = browser::find(
            std::env::var_os(browser::BROWSER_VARIABLE),
            std::env::var_os("PATH"),
            &browser::installed(),
        );
        let browser = match found {
            Ok(browser) => browser,
            Err(error) => return self.set_browser(HeadlessBrowser::Unavailable(error.to_string())),
        };
        let mut reason = String::new();
        for _ in 0..2 {
            if self.stopped.load(Ordering::SeqCst) {
                return;
            }
            let page = format!("golf-headless-{}", http::random_hex(6));
            self.set_browser(HeadlessBrowser::Running { page: page.clone() });
            let address = format!("{url}{}?page={page}", http::HEADLESS_PAGE);
            match browser::run_page(&browser, &address, &self.stopped) {
                Ok(()) => return,
                Err(error) => reason = error.to_string(),
            }
        }
        self.set_browser(HeadlessBrowser::Unavailable(format!(
            "golf's headless browser stopped twice; the last time: {reason}"
        )));
    }

    fn set_browser(&self, browser: HeadlessBrowser) {
        self.state().browser = browser;
        self.changed.notify_all();
    }

    /// The transfer file of the saved model that render `name` (`<thread>-<activity>`) drew, while
    /// that render waits for the page's capture.
    fn render_model(&self, name: &str) -> io::Result<Vec<u8>> {
        let unknown = || io::Error::new(io::ErrorKind::NotFound, "no render waits for this model");
        let key = name
            .strip_suffix(".golf-transfer")
            .and_then(|name| name.split_once('-'))
            .and_then(|(thread, activity)| Some((thread.parse().ok()?, activity.parse().ok()?)))
            .ok_or_else(unknown)?;
        let (artifact, fingerprint) = {
            let state = self.state();
            let result = state
                .awaited
                .contains(&key)
                .then(|| {
                    state
                        .threads
                        .get(key.0)?
                        .activity
                        .get(key.1)?
                        .result
                        .as_ref()
                })
                .flatten()
                .ok_or_else(unknown)?;
            match (
                result["artifact"].as_str(),
                result["model_fingerprint"].as_str(),
            ) {
                (Some(artifact), Some(fingerprint)) => {
                    (artifact.to_owned(), fingerprint.to_owned())
                }
                _ => return Err(unknown()),
            }
        };
        crate::model_artifacts::saved_transfer(&self.project.root, &artifact, &fingerprint)
            .map_err(|error| io::Error::other(format!("{error:#}")))
    }

    fn browser(self: &Arc<Self>, value: Value) -> io::Result<()> {
        let mut state = self.state();
        // Whether there are events for the agent, sent once the state is unlocked.
        let mut woken = false;
        match value["action"].as_str() {
            Some("selection") => {
                let selection = value
                    .get("value")
                    .ok_or_else(|| invalid("selection value required"))?;
                validate_selection(selection)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
                if !selection.is_null()
                    && selection["generation"].as_str() != Some(self.generation.as_str())
                {
                    return Err(invalid(
                        "selection generation does not match the current page",
                    ));
                }
                state.selection = (!selection.is_null()).then(|| selection.clone());
                state.selection_at = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                state.selection_revision = state.selection_revision.wrapping_add(1);
            }
            Some("ready") => {
                let previous = state.clone();
                let was = (state.connected(), state.hidden());
                let page = value["page"].as_str().unwrap_or_default();
                if page.len() > MAX_PAGE_NAME {
                    return Err(invalid("a page name has at most 64 bytes"));
                }
                state
                    .pages
                    .retain(|_, seen| seen.at.elapsed() < VIEWER_LEASE);
                if state.pages.len() >= MAX_PAGES && !state.pages.contains_key(page) {
                    return Err(invalid("too many pages are open"));
                }
                let at = Instant::now();
                let hidden = value["hidden"].as_bool().unwrap_or(false);
                let headless = value["headless"].as_bool().unwrap_or(false);
                state.pages.insert(
                    page.to_owned(),
                    Seen {
                        at,
                        hidden,
                        headless,
                    },
                );
                // A headless browser is not the user, so it neither opens nor confirms the wake.
                if !headless {
                    state.ready = Some(at);
                    woken = wake::viewer_opened(&mut state);
                }
                if woken || was != (state.connected(), state.hidden()) {
                    let status =
                        json!({"viewer_connected":state.connected(),"hidden":state.hidden()});
                    self.save_events(&previous, &state, vec![("viewer_status", status)])?;
                }
            }
            Some("message") => {
                let text = value["text"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && s.len() <= MAX_TEXT)
                    .ok_or_else(|| invalid("message must contain 1–4000 bytes"))?;
                let previous = state.clone();
                wake::message(&mut state, text)?;
                woken = true;
                if let Err(error) = self.save_events(&previous, &state, Vec::new()) {
                    *state = previous;
                    return Err(error);
                }
            }
            Some("answer") => {
                let previous = state.clone();
                let thread = value["thread"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| invalid("thread is required"))?;
                let index = value["question"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| invalid("question is required"))?;
                let answer = value["answer"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && s.len() <= MAX_TEXT)
                    .ok_or_else(|| invalid("answer must contain 1–4000 bytes"))?;
                let closed = state
                    .threads
                    .iter_mut()
                    .find(|t| t.id == thread && t.closed.is_some())
                    .ok_or_else(|| {
                        invalid("this thread is not closed, so it has no questions to answer")
                    })?;
                let question = closed
                    .questions
                    .get_mut(index)
                    .ok_or_else(|| invalid("unknown question"))?;
                if question.answer.is_some() {
                    return Err(invalid("this question is already answered"));
                }
                question.answer = Some(answer.to_owned());
                let option = question.options.iter().find_map(|option| {
                    let label = match option {
                        QuestionOption::Text(label) | QuestionOption::Visual { label, .. } => label,
                    };
                    (label == answer).then(|| label.clone())
                });
                let answer = PageAnswer {
                    thread,
                    question: index,
                    question_text: question.text.clone(),
                    option,
                    answer: answer.to_owned(),
                };
                woken = wake::answer(&mut state, &answer);
                if let Err(error) = self.save_events(
                    &previous,
                    &state,
                    vec![(
                        "question_answered",
                        json!({"thread":thread,"question":index,"answer":answer.answer}),
                    )],
                ) {
                    *state = previous;
                    return Err(error);
                }
            }
            Some("capture") => {
                let thread = value["thread"]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| invalid("thread required"))?;
                let activity = value["activity"]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| invalid("activity required"))?;
                let item = state
                    .threads
                    .get(thread)
                    .and_then(|t| t.activity.get(activity))
                    .filter(|a| a.tool == "render" && a.finished.is_some() && !a.error)
                    .ok_or_else(|| invalid("unknown completed render"))?;
                // Only the render that waits for it takes a capture, and only the first images: a
                // late one is not read, so it cannot change images a reply already gave.
                let key = (thread, activity);
                if !state.awaited.contains(&key)
                    || state.captures.get(&key).is_some_and(|c| c.drawn.is_some())
                {
                    return Ok(());
                }
                let request = item
                    .result
                    .as_ref()
                    .and_then(|result| result.get("resolved_render"))
                    .unwrap_or(&item.arguments);
                let expected = if request["sheet"] == true {
                    1
                } else {
                    request["views"].as_array().map_or(1, Vec::len)
                };
                let error = value["error"].as_str().map(str::to_owned);
                let sent = match error {
                    Some(_) => &[][..],
                    None => value["images"]
                        .as_array()
                        .filter(|a| a.len() == expected)
                        .ok_or_else(|| invalid("capture count differs from render request"))?,
                };
                let data = sent
                    .iter()
                    .map(|image| {
                        let text = image
                            .as_str()
                            .and_then(|s| s.strip_prefix("data:image/png;base64,"))
                            .ok_or_else(|| invalid("capture must be a PNG"))?;
                        let bytes = base64::engine::general_purpose::STANDARD
                            .decode(text)
                            .map_err(|e| invalid(e.to_string()))?;
                        match bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                            true => Ok(bytes),
                            false => Err(invalid("invalid PNG capture")),
                        }
                    })
                    .collect::<io::Result<Vec<_>>>()?;
                let folder = self.project.out().join("live-captures");
                if !data.is_empty() {
                    fs::create_dir_all(&folder)?;
                }
                let images = data
                    .into_iter()
                    .enumerate()
                    .map(|(index, bytes)| {
                        let path = folder.join(format!("{thread}-{activity}-{index}.png"));
                        fs::write(&path, bytes)?;
                        Ok(path)
                    })
                    .collect::<io::Result<Vec<_>>>()?;
                let headless = value["headless"].as_bool().unwrap_or(false);
                let gpu = crate::render::browser::gpu(&value["gpu"]);
                let page = value["page"].as_str().unwrap_or_default();
                if page.len() > MAX_PAGE_NAME {
                    return Err(invalid("a page name has at most 64 bytes"));
                }
                let capture = state.captures.entry(key).or_default();
                match error {
                    Some(error) => {
                        capture.errors.insert(page.to_owned(), error);
                    }
                    None => {
                        capture.drawn = Some(Drawn {
                            images,
                            headless,
                            gpu,
                        })
                    }
                }
            }
            Some("drawing") => {
                let key = (
                    value["thread"]
                        .as_u64()
                        .and_then(|v| usize::try_from(v).ok()),
                    value["activity"]
                        .as_u64()
                        .and_then(|v| usize::try_from(v).ok()),
                );
                let page = value["page"].as_str().unwrap_or_default();
                if page.len() > MAX_PAGE_NAME {
                    return Err(invalid("a page name has at most 64 bytes"));
                }
                // Only a render that waits for a page takes its word.
                if let (Some(thread), Some(activity)) = key
                    && state.awaited.contains(&(thread, activity))
                {
                    let capture = state.captures.entry((thread, activity)).or_default();
                    if capture.drawing.len() < MAX_PAGES {
                        capture.drawing.insert(page.to_owned());
                    }
                }
            }
            Some("project_display") => {
                let report =
                    crate::renderer_stage::parse(&value, &self.generation, wake::now_ms())?;
                let models: BTreeMap<String, String> =
                    serde_json::from_value(value["models"].clone())?;
                if models
                    .values()
                    .any(|fingerprint| !crate::page::valid_sha(fingerprint))
                {
                    return Err(invalid(
                        "Expected a saved model fingerprint for each displayed artifact",
                    ));
                }
                state.displayed_models = Some(models);
                if state.renderer_stage.as_ref().is_none_or(|old| {
                    old.status != report.status
                        || old.error != report.error
                        || old.catalog_id != report.catalog_id
                        || old.page != report.page
                }) {
                    state.renderer_revision = state.renderer_revision.wrapping_add(1);
                }
                state.renderer_stage = Some(report);
            }
            Some("ack") => {
                state.acknowledgements = value;
            }
            _ => return Err(invalid("unknown browser action")),
        }
        self.changed.notify_all();
        drop(state);
        if woken {
            self.deliver();
        }
        Ok(())
    }
}

impl State {
    fn open(&self) -> impl Iterator<Item = &Seen> {
        self.pages
            .values()
            .filter(|seen| seen.at.elapsed() < VIEWER_LEASE)
    }

    /// The names of the open pages that are not hidden: the headless ones, or the others.
    fn pages_shown(&self, headless: bool) -> Vec<String> {
        self.pages
            .iter()
            .filter(|(_, seen)| {
                seen.at.elapsed() < VIEWER_LEASE && !seen.hidden && seen.headless == headless
            })
            .map(|(page, _)| page.clone())
            .collect()
    }

    /// Why no page the user sees draws a render: those open are hidden, or none is open.
    fn no_user_page(&self) -> &'static str {
        match self.open().any(|seen| !seen.headless) {
            true => HIDDEN_PAGE,
            false => crate::render::NO_PAGE,
        }
    }

    /// Whether a page can draw a render: one is open and not hidden, or golf's headless browser
    /// runs or starts.
    fn can_draw(&self) -> bool {
        self.open().any(|seen| !seen.hidden)
            || matches!(self.browser, HeadlessBrowser::Running { .. })
    }

    /// Whether a page other than golf's own headless page is open at `now`.
    fn others_open(&self, now: Instant) -> bool {
        self.pages.iter().any(|(page, seen)| {
            now.duration_since(seen.at) < VIEWER_LEASE
                && !matches!(&self.browser, HeadlessBrowser::Running { page: own } if own == page)
        })
    }

    /// Whether the user has a page open: one that is not headless.
    fn connected(&self) -> bool {
        self.open().any(|seen| !seen.headless)
    }

    /// Whether the user has pages open and all of them are hidden. Headless pages do not count.
    fn hidden(&self) -> bool {
        let mut user = self.open().filter(|seen| !seen.headless).peekable();
        user.peek().is_some() && user.all(|seen| seen.hidden)
    }
}

fn validate_links(links: &BTreeMap<String, Presentation>) -> io::Result<()> {
    const MAX_LINKS: usize = 32;
    if links.len() > MAX_LINKS
        || links.keys().any(|key| {
            key.is_empty()
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        })
    {
        return Err(invalid(
            "at most 32 links with alphanumeric, underscore or hyphen names",
        ));
    }
    links.values().try_for_each(Presentation::validate)
}

fn resolve_presentation(
    presentation: &mut Presentation,
    resolve: &mut dyn FnMut(Value) -> io::Result<Value>,
) -> io::Result<()> {
    // A presentation the CLI resolved already has its view.
    if presentation.show_features.is_empty() || presentation.resolved_view.is_some() {
        return Ok(());
    }
    let request = json!({
        "parts": if presentation.parts.is_empty() { Value::Null } else { json!(presentation.parts) },
        "artifact":presentation.artifact, "fingerprint":presentation.fingerprint,
        "section": [],
        "show_features": presentation.show_features,
        "frame": presentation.frame,
        "frame_box": presentation.frame_box,
        "views": presentation.view.as_ref().map(|view| vec![view]),
        "section_ghost": false,
    });
    let resolved = resolve(request)?;
    presentation.artifact = serde_json::from_value(resolved["artifact"].clone())?;
    presentation.fingerprint = serde_json::from_value(resolved["fingerprint"].clone())?;
    presentation.feature_section = Some(FeatureSection {
        planes: serde_json::from_value(resolved["section"].clone())?,
        ghost: resolved["section_ghost"] == true,
    });
    presentation.highlights = serde_json::from_value(resolved["highlight"].clone())?;
    presentation.frame_box = serde_json::from_value(resolved["frame_box"].clone())?;
    presentation.frame = serde_json::from_value(resolved["frame"].clone()).unwrap_or_default();
    presentation.resolved_view = serde_json::from_value(resolved["views"][0].clone())?;
    presentation.validate()
}

/// Resolves the features each presentation of `live_message` or `live_close` arguments shows,
/// using the configured default when the presentation omits its artifact.
pub(crate) fn resolve_features(
    arguments: &mut Value,
    resolve: &mut dyn FnMut(Value) -> io::Result<Value>,
) -> io::Result<()> {
    each_presentation(arguments, &mut |value| {
        if value.get("feature_section").is_some() {
            return Err(SectionError::Internal.into());
        }
        Ok(())
    })?;
    resolve_presentations(arguments, resolve)
}

fn each_presentation(
    value: &mut Value,
    f: &mut dyn FnMut(&mut Value) -> io::Result<()>,
) -> io::Result<()> {
    if let Some(presentation) = value.get_mut("presentation") {
        f(presentation)?;
    }
    if let Some(links) = value.get_mut("links").and_then(Value::as_object_mut) {
        links.values_mut().try_for_each(&mut *f)?;
    }
    if let Some(options) = value.get_mut("options").and_then(Value::as_array_mut) {
        options
            .iter_mut()
            .filter_map(|option| option.get_mut("presentation"))
            .try_for_each(&mut *f)?;
    }
    value
        .get_mut("questions")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .try_for_each(|question| each_presentation(question, f))
}

fn resolve_presentations(
    arguments: &mut Value,
    resolve: &mut dyn FnMut(Value) -> io::Result<Value>,
) -> io::Result<()> {
    each_presentation(arguments, &mut |value| {
        if ["version", "compare_version", "extras"]
            .iter()
            .any(|key| value.get(key).is_some())
        {
            return Err(invalid(
                "Use a named artifact and fingerprint for geometry. Publish analysis overlays with golf analyse.",
            ));
        }
        if value.is_null() {
            return Ok(());
        }
        let mut presentation: Presentation = serde_json::from_value(value.clone())?;
        presentation.validate()?;
        resolve_presentation(&mut presentation, resolve)?;
        *value = serde_json::to_value(presentation)?;
        Ok(())
    })
}

fn automatic(tool: &str, args: &Value, result: &Value) -> Presentation {
    let mut p = Presentation {
        artifact: result["artifact"].as_str().map(str::to_owned),
        fingerprint: result["model_fingerprint"]
            .as_str()
            .or_else(|| result["fingerprint"].as_str())
            .map(str::to_owned),
        parts: args["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        ..Presentation::default()
    };
    if let Some(part) = args["part"].as_str() {
        p.parts = vec![part.to_owned()];
    }
    if tool == "inspect" {
        p.faces = result["entities"]["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["id"].as_str())
            .map(str::to_owned)
            .collect();
        for edge in result["entities"]["edges"].as_array().into_iter().flatten() {
            p.faces.extend(
                edge["faces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
        }
    }
    if tool == "render" {
        if let Some(resolved) = result.get("resolved_render") {
            p.parts = serde_json::from_value(resolved["parts"].clone()).unwrap_or_default();
            let planes: Vec<[f64; 4]> =
                serde_json::from_value(resolved["section"].clone()).unwrap_or_default();
            p.sections = planes
                .into_iter()
                .enumerate()
                .map(|(index, plane)| {
                    PresentationSection::Active(ActiveSection {
                        name: format!("render-{}", index + 1),
                        plane,
                        union: true,
                        ghost: resolved["section_ghost"] == true,
                        ..ActiveSection::default()
                    })
                })
                .collect();
            p.highlights =
                serde_json::from_value(resolved["highlight"].clone()).unwrap_or_default();
            p.frame_box = serde_json::from_value(resolved["frame_box"].clone()).unwrap_or_default();
            p.frame = serde_json::from_value(resolved["frame"].clone()).unwrap_or_default();
            p.resolved_view = serde_json::from_value(resolved["views"][0].clone()).ok();
            p.show_features =
                serde_json::from_value(args["show_features"].clone()).unwrap_or_default();
        }
        p.view = args["views"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or(Some("iso".into()));
        p.faces = args["highlight"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| s.starts_with("Face("))
            .map(str::to_owned)
            .collect();
    }
    if tool == "contacts"
        && let Some(between) = args["between"].as_array()
    {
        p.parts = between
            .iter()
            .filter_map(|v| v["part"].as_str())
            .map(str::to_owned)
            .collect();
    }
    let mut seen = std::collections::HashSet::new();
    p.faces.retain(|face| seen.insert(face.clone()));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        live: Arc<Live>,
        folder: std::path::PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let folder = std::env::temp_dir().join(format!(
                "golf-live-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            fs::create_dir_all(&folder).expect("create test project");
            let live = Live::new(Project::new(&folder));
            live.serve_commands();
            live.state().enabled = true;
            Self { live, folder }
        }
        fn command(&self, tool: &str, value: Value) -> io::Result<Value> {
            self.live.command(tool, value, &AtomicBool::new(false))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.folder).expect("remove test project");
        }
    }

    #[test]
    fn selection_sections_require_unique_names_unit_planes_and_exact_fields() {
        let section = json!({"name":"user","plane":[0,0,1,12],"by":"user","on":false});
        let mut record = json!({"format":5,"generation":"g","version":null,"at":1,
            "groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,
            "sections":[section],"omitted":0,"unsupported":0});
        assert!(
            valid_selection(&record),
            "remembered off user is a complete record"
        );
        record["sections"][0]["on"] = json!(true);
        assert!(valid_selection(&record));
        for (key, values) in [
            (
                "name",
                vec![
                    json!(""),
                    json!("__internal"),
                    json!("é".repeat(33)),
                    json!(7),
                ],
            ),
            (
                "plane",
                vec![
                    json!([0, 0, 0, 1]),
                    json!([0, 0, 2, 1]),
                    json!([0, 0, 1]),
                    json!([0, 0, 1, 0, 0]),
                    json!([0, 0, 1, null]),
                    json!([0, 0, "1", 0]),
                    json!([1e308, 1e308, 0, 0]),
                    json!([0, 0, 1.0 + SELECTION_NORMAL_ROUNDING, 0]),
                ],
            ),
            ("by", vec![json!("agent"), json!("page"), json!(null)]),
            ("on", vec![json!(0), json!("false"), json!(null)]),
            ("extra", vec![json!(true)]),
        ] {
            for value in values {
                record["sections"] = json!([section]);
                record["sections"][0][key] = value;
                assert!(
                    !valid_selection(&record),
                    "invalid {key}: {}",
                    record["sections"]
                );
            }
        }
        for key in ["name", "plane", "by", "on"] {
            record["sections"] = json!([section]);
            record["sections"][0]
                .as_object_mut()
                .expect("section object")
                .remove(key);
            assert!(!valid_selection(&record), "missing {key}");
        }
        record["sections"] = json!([section, section]);
        assert!(!valid_selection(&record), "duplicate names");
        record["sections"] =
            json!([{"name":"é".repeat(32),"plane":[0,0,1,0],"by":"agent","on":true}]);
        assert!(valid_selection(&record), "64 UTF-8 bytes fit");
        record["sections"][0]["plane"] = json!([0, 0, 1.0 + SELECTION_NORMAL_ROUNDING / 4.0, 0]);
        assert!(
            valid_selection(&record),
            "unit normalization rounding is allowed"
        );
        record["sections"][0]["on"] = json!(false);
        assert!(!valid_selection(&record), "only user has an off state");
        record["sections"] = json!([]);
        assert!(valid_selection(&record), "sections can be empty");
        record["extra"] = json!(true);
        assert!(
            !valid_selection(&record),
            "unknown top-level fields refused"
        );
        record
            .as_object_mut()
            .expect("record object")
            .remove("extra");
        record
            .as_object_mut()
            .expect("record object")
            .remove("sections");
        assert!(!valid_selection(&record), "sections is required");
    }

    #[test]
    fn selection_sections_count_against_both_limits() {
        let sections = (0..8)
            .map(|i| {
                json!({"name":format!("cut-{i}"),
            "plane":[0,0,1,i],"by":"agent","on":true})
            })
            .collect::<Vec<_>>();
        let mut record = json!({"format":5,"generation":"g","version":null,"at":1,
            "groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,
            "sections":sections,"omitted":0,"unsupported":0});
        assert!(valid_selection(&record), "eight sections fit");
        record["sections"]
            .as_array_mut()
            .expect("sections array")
            .push(json!({"name":"ninth","plane":[0,0,1,9],"by":"agent","on":true}));
        assert!(!valid_selection(&record), "at most eight sections");
        record["sections"] = json!(sections);
        record["groups"] = json!([{"colour":"orange","references":[],"faces":[{
            "part":"plate","ids":(0..MAX_SELECTION_ENTRIES - 8)
                .map(|i| json!({"id":format!("Face({i}v1)")})).collect::<Vec<_>>()
        }]}]);
        assert!(
            valid_selection(&record),
            "4088 faces and eight sections fit"
        );
        record["groups"][0]["references"] = json!([{"kind":"point","name":"datum","at":[0,0,0]}]);
        assert!(
            !valid_selection(&record),
            "sections share the total entry limit"
        );
    }

    #[test]
    fn revision_state_counts_against_shared_selection_entry_limit() {
        let mut record = json!({"format":5,"generation":"g","version":null,"at":1,"sections":[],
            "groups":[],"tree":{"selected":null,"hidden":[]},
            "revisions":{"report":"history","from":"before","to":"after","fraction":0.5},
            "omitted":0,"unsupported":0});
        let hidden = (0..MAX_SELECTION_ENTRIES - 1)
            .map(|i| {
                json!({
                    "artifact":"bracket","fingerprint":"abc","model":"bracket",
                    "occurrence":format!("/{i}"),
                })
            })
            .collect::<Vec<_>>();
        record["tree"]["hidden"] = json!(hidden);
        assert!(valid_selection(&record), "revision and 4095 hides fit");
        record["tree"]["hidden"]
            .as_array_mut()
            .expect("hidden targets array")
            .push(json!({
                "artifact":"bracket","fingerprint":"abc","model":"bracket","occurrence":"/4095",
            }));
        assert!(!valid_selection(&record), "revision counts as one entry");
    }

    #[test]
    fn tree_targets_accept_paths_but_refuse_transfer_group_keys() {
        let mut record = json!({"format":5,"generation":"g","version":null,"at":1,"sections":[],
            "groups":[],"tree":{"selected":{"artifact":"bracket","fingerprint":"abc",
                "model":"assembly","occurrence":"/frame/bolt"},"hidden":[]},
            "revisions":null,"omitted":0,"unsupported":0});
        assert!(valid_selection(&record));
        record["tree"]["selected"]["group"] = json!("transfer:frame");
        assert!(!valid_selection(&record));
    }

    #[test]
    fn grouped_selection_counts_faces_not_sets_and_refuses_format_four() {
        let ids = (0..MAX_SELECTION_ENTRIES)
            .map(|i| json!({"id": format!("Face({i}v1)")}))
            .collect::<Vec<_>>();
        let mut record = json!({"format":5,"generation":"g","version":null,"at":1,"sections":[],
            "groups":[{"colour":"orange","faces":[{"artifact":"stand",
                "fingerprint":"a".repeat(64),"occurrence":"/plate","part":"plate",
                "ids":ids}],"references":[]}],
            "tree":{"selected":null,"hidden":[]},"revisions":null,"omitted":0,"unsupported":0});
        assert!(valid_selection(&record), "4096 faces in one set fit");
        record["format"] = json!(4);
        assert!(!valid_selection(&record), "older format refused");
        record["format"] = json!(5);
        record["groups"][0]["faces"][0]["ids"]
            .as_array_mut()
            .expect("face ids")
            .push(json!({"id":"Face(extra)"}));
        assert!(
            !valid_selection(&record),
            "4097 faces exceed the entry limit"
        );
    }

    #[test]
    fn attached_selection_references_require_a_complete_on_target() {
        let mut record = json!({"format":5,"generation":"g","version":null,"at":1,"sections":[],
            "groups":[{"colour":"orange","faces":[],"references":[
                {"kind":"point","name":"datum","at":[0,0,0],
                 "on":{"part":"plate","id":"Face(1v1)","instance":"/plate"}}
            ]}],"tree":{"selected":null,"hidden":[]},"revisions":null,
            "omitted":0,"unsupported":0});
        assert!(valid_selection(&record));
        for key in ["part", "id", "instance"] {
            record["groups"][0]["references"][0]["on"][key] = json!("");
            assert!(!valid_selection(&record), "empty {key} must be refused");
            record["groups"][0]["references"][0]["on"][key] = json!(42);
            assert!(
                !valid_selection(&record),
                "non-string {key} must be refused"
            );
            record["groups"][0]["references"][0]["on"][key] = json!(null);
            assert!(!valid_selection(&record), "missing {key} must be refused");
            record["groups"][0]["references"][0]["on"][key] = json!(match key {
                "part" => "plate",
                "id" => "Face(1v1)",
                _ => "/plate",
            });
        }
        record["groups"][0]["references"][0]
            .as_object_mut()
            .expect("point reference is an object")
            .remove("on");
        assert!(valid_selection(&record), "attachment is optional");
    }

    #[test]
    fn renderer_health_rejects_old_generations_and_tracks_recovery() {
        let f = Fixture::new();
        let report = |status: &str, error: Option<&str>| {
            json!({
                "action":"project_display", "generation": f.live.generation,
                "page":"stage", "catalog_id":null, "models":{},
                "renderer":{"status":status,"error":error},
            })
        };
        assert!(f.live.snapshot()["renderer_stage"].is_null());
        let mut old = report("failed", Some("WebGL context lost"));
        old["generation"] = json!("old");
        assert!(f.live.browser(old).is_err());
        assert!(f.live.snapshot()["renderer_stage"].is_null());
        f.live
            .browser(report("ready", None))
            .expect("ready report is valid");
        let ready = f.live.state().renderer_revision;
        f.live
            .browser(report("failed", Some("WebGL context lost")))
            .expect("first failure report is valid");
        let failed = f.live.state().renderer_revision;
        assert_eq!(failed, ready + 1);
        f.live
            .browser(report("failed", Some("WebGL context lost")))
            .expect("repeated failure report is valid");
        assert_eq!(f.live.state().renderer_revision, failed);
        f.live
            .browser(report("ready", None))
            .expect("recovery report is valid");
        f.live
            .browser(report("failed", Some("WebGL context lost")))
            .expect("failure after recovery is valid");
        assert_eq!(f.live.state().renderer_revision, failed + 2);
        assert_eq!(f.live.snapshot()["renderer_stage"]["status"], "failed");
    }

    #[test]
    fn repeated_ready_receipt_updates_time_without_advancing_failure_revision() {
        let f = Fixture::new();
        let ready = json!({
            "action":"project_display", "generation":f.live.generation,
            "page":"stage", "catalog_id":null, "models":{},
            "renderer":{"status":"ready","error":null},
        });
        f.live.browser(ready.clone()).expect("first ready report");
        let first_at = f.live.snapshot()["renderer_stage"]["at"]
            .as_u64()
            .expect("first receipt time");
        let revision = f.live.state().renderer_revision;
        std::thread::sleep(std::time::Duration::from_millis(5));
        f.live.browser(ready).expect("fresh ready report");
        assert!(
            f.live.snapshot()["renderer_stage"]["at"]
                .as_u64()
                .expect("new receipt time")
                > first_at
        );
        assert_eq!(f.live.state().renderer_revision, revision);
    }

    #[test]
    fn build_activity_keeps_the_logical_model_and_fingerprint() {
        let f = Fixture::new();
        let entry = f.live.before("build", &json!({})).expect("start build");
        let summary = json!({"artifact":"stand.model:build","fingerprint":"a".repeat(64)});
        let mut outcome = Outcome::ok(summary.clone());
        f.live.after(entry, &mut outcome, &AtomicBool::new(false));
        assert_eq!(
            f.live.snapshot()["threads"][0]["activity"][0]["result"],
            summary
        );
    }

    #[test]
    fn a_chat_question_can_open_or_continue_a_thread() {
        let f = Fixture::new();
        for text in ["Which face is the datum?", "Which bore needs clearance?"] {
            f.command("live_message", json!({"message":text,"ask_in_chat":true}))
                .expect("show question in the open thread");
        }
        f.command(
            "live_message",
            json!({"message":"Using the bore you selected."}),
        )
        .expect("continue after the chat reply");
        let thread = &f.live.snapshot()["threads"][0];
        assert_eq!(thread["ask_in_chat"], true);
        assert_eq!(thread["activity"][0]["arguments"]["ask_in_chat"], true);
        assert!(
            thread["activity"][1]["arguments"]
                .get("ask_in_chat")
                .is_none()
        );
        assert!(thread["closed"].is_null());
        assert_eq!(thread["questions"], json!([]));
    }

    #[test]
    fn title_on_a_note_warns_that_it_was_ignored() {
        let f = Fixture::new();
        let opened = f
            .command(
                "live_message",
                json!({"message":"First", "title":"Original"}),
            )
            .expect("open thread");
        assert_eq!(
            opened,
            json!({"thread":0,"note":false,"viewer_connected":false})
        );
        assert_eq!(f.live.snapshot()["threads"][0]["title"], "Original");
        let noted = f
            .command(
                "live_message",
                json!({"message":"Next", "title":"Replacement"}),
            )
            .expect("add note to open thread");
        assert_eq!(
            noted["warnings"],
            json!(["the thread is already open; title ignored"])
        );
        assert_eq!(f.live.snapshot()["threads"][0]["title"], "Original");
        assert_eq!(
            f.live.snapshot()["threads"][0]["activity"][0]["arguments"]["message"],
            "Next"
        );
    }

    #[test]
    fn first_title_names_an_auto_opened_thread_and_keeps_the_command() {
        let f = Fixture::new();
        let entry = f.live.before("build", &json!({})).expect("start command");
        assert_eq!(entry, Some((0, 0)));
        let untitled = f
            .command("live_message", json!({"message":"Working"}))
            .expect("add a note without a title");
        assert_eq!(untitled, json!({"thread":0,"note":true}));
        let named = f
            .command(
                "live_message",
                json!({"message":"Check the plate","title":"Plate"}),
            )
            .expect("name the auto-opened thread");
        assert_eq!(named, json!({"thread":0,"note":true}));
        let thread = &f.live.snapshot()["threads"][0];
        assert_eq!(thread["title"], "Plate");
        assert_eq!(
            thread["message"],
            "A command ran before a thread was named."
        );
        assert_eq!(thread["activity"][0]["tool"], "build");
        assert_eq!(
            thread["activity"][2]["arguments"]["message"],
            "Check the plate"
        );
        let warned = f
            .command(
                "live_message",
                json!({"message":"Again","title":"Different"}),
            )
            .expect("add a later note");
        assert_eq!(
            warned["warnings"],
            json!(["the thread is already open; title ignored"])
        );
        assert_eq!(f.live.snapshot()["threads"][0]["title"], "Plate");
    }

    #[test]
    fn closing_a_thread_does_not_return_its_activity() {
        let f = Fixture::new();
        f.command("live_message", json!({"message":"Start"}))
            .expect("open thread");
        f.command("live_message", json!({"message":"Progress"}))
            .expect("add note");
        let closed = f
            .command(
                "live_close",
                json!({"summary":"Done", "questions":[{"text":"Keep it?"}]}),
            )
            .expect("close thread");
        assert_eq!(
            closed,
            json!({"thread":0,"questions":[0],"viewer_connected":false,"warnings":[]})
        );
        assert_eq!(
            f.live.snapshot()["threads"][0]["activity"][0]["arguments"]["message"],
            "Progress"
        );
    }

    #[test]
    fn phases_are_bounded_deduplicated_and_ignored_after_finish() {
        let fixture = Fixture::new();
        let entry = fixture
            .live
            .before("build", &json!({}))
            .expect("start activity")
            .expect("run activity is recorded");
        let path = fixture.live.project.out().join("live.jsonl");
        let initial = calls::lock(&fixture.live.log).id();
        fixture.live.publish_phase(entry, &"x".repeat(200));
        fixture.live.publish_phase(entry, &"x".repeat(200));
        fixture.live.publish_phase((9, 0), "unknown thread");
        fixture.live.publish_phase((0, 9), "unknown activity");
        assert_eq!(calls::lock(&fixture.live.log).id(), initial + 1);
        let (saved, _) = progress::Log::replay(&fs::read(&path).expect("read phases"));
        assert_eq!(
            saved.expect("replay active phase").threads[0].activity[0].phase,
            Some("x".repeat(120))
        );
        let mut outcome = Outcome::from(golf_live_protocol::ErrorReply::new(
            golf_live_protocol::ErrorKind::Crashed,
            "test finish",
        ));
        fixture
            .live
            .after(Some(entry), &mut outcome, &AtomicBool::new(false));
        fixture.live.publish_phase(entry, "late");
        let (saved, log) = progress::Log::replay(&fs::read(&path).expect("read finished activity"));
        assert_eq!(log.id(), calls::lock(&fixture.live.log).id());
        assert_eq!(
            saved.expect("replay finished phase").threads[0].activity[0].phase,
            None
        );
    }

    #[test]
    fn a_restart_finishes_an_activity_left_running_in_the_log() {
        let fixture = Fixture::new();
        let entry = fixture
            .live
            .before("build", &json!({}))
            .expect("record command");
        assert_eq!(entry, Some((0, 0)));
        let path = fixture.live.project.out().join("live.jsonl");
        let (saved, _) = progress::Log::replay(&fs::read(&path).expect("read log"));
        let saved = saved.expect("replay unfinished command");
        assert_eq!(saved.threads[0].activity[0].finished, None);
        assert_eq!(saved.threads[0].closed, None);
        let restarted = Live::new(fixture.live.project.clone());
        restarted.serve_commands();
        restarted
            .start_with_assets(Some(fixture.folder.clone()), None, &mut None)
            .expect("restart page");
        let state = restarted.state();
        assert!(state.threads[0].closed.is_some());
        assert!(state.threads[0].activity[0].finished.is_some());
        assert_eq!(
            state.threads[0].activity[0]
                .result
                .as_ref()
                .expect("interrupted result")["error"]["kind"],
            "interrupted"
        );
        drop(state);
        let (saved, _) = progress::Log::replay(&fs::read(&path).expect("read after restart"));
        let saved = saved.expect("replay interrupted command");
        assert!(saved.threads[0].activity[0].error);
        assert_eq!(
            saved.threads[0].summary.as_deref(),
            Some("Session ended before this thread was closed.")
        );
        restarted.stopped.store(true, Ordering::SeqCst);
    }

    #[test]
    fn feature_presentations_resolve_in_messages_links_and_options() {
        let f = Fixture::new();
        let feature = json!({"parts":["plate"],"artifact":"plate",
            "show_features":[{"part":"plate","id":"Wall(1v1)"}]});
        let expected = json!({"artifact":"plate","fingerprint":"a".repeat(64),"section":[[0,0,-1,3]],"highlight":{"plate":["Face(2v1)"]},
            "frame_box":[-2,-2,-4,2,2,0],"views":[[0,0,-1]],"section_ghost":false});
        let calls = {
            let mut calls = Vec::new();
            let mut resolve = |request: Value| {
                calls.push(request);
                Ok(expected.clone())
            };
            f.live
                .command_with_resolver(
                    "live_message",
                    json!({"message":"Check wall",
            "presentation":feature,"links":{"wall":feature}}),
                    &AtomicBool::new(false),
                    &mut resolve,
                )
                .expect("resolve opening views");
            f.live
                .command_with_resolver(
                    "live_close",
                    json!({"summary":"Check wall",
            "questions":[{"text":"Keep it?","links":{"wall":feature},
                "presentation":feature,"options":[{"label":"Wall","presentation":feature}]}]}),
                    &AtomicBool::new(false),
                    &mut resolve,
                )
                .expect("resolve all question views");
            calls
        };
        assert_eq!(calls.len(), 5);
        assert!(calls.iter().all(|request| request["artifact"] == "plate"
            && request["show_features"] == feature["show_features"]));
        let snapshot = f.live.snapshot();
        for presentation in [
            &snapshot["threads"][0]["presentation"],
            &snapshot["threads"][0]["links"]["wall"],
            &snapshot["threads"][0]["questions"][0]["presentation"],
            &snapshot["threads"][0]["questions"][0]["links"]["wall"],
            &snapshot["threads"][0]["questions"][0]["options"][0]["presentation"],
        ] {
            assert_eq!(
                presentation["feature_section"],
                json!({
                    "planes": [[0., 0., -1., 3.]], "ghost": false
                })
            );
            assert!(presentation.get("section").is_none());
            assert!(presentation.get("section_ghost").is_none());
            assert_eq!(presentation["highlights"], json!({"plate":["Face(2v1)"]}));
            assert_eq!(
                presentation["frame_box"],
                json!([-2., -2., -4., 2., 2., 0.])
            );
            assert_eq!(presentation["resolved_view"], json!([0., 0., -1.]));
        }
        let mut current: Presentation = serde_json::from_value(json!({
            "show_features":[{"part":"plate","id":"Wall(1v1)"}]
        }))
        .expect("current version presentation");
        resolve_presentation(&mut current, &mut |request| {
            assert!(request["artifact"].is_null());
            Ok(expected.clone())
        })
        .expect("resolve using the selected version");
        assert_eq!(current.artifact.as_deref(), Some("plate"));
    }

    #[test]
    fn explicit_frame_survives_feature_resolution_and_saved_presentation_reuse() {
        let f = Fixture::new();
        let invalid_frame: Presentation = serde_json::from_value(json!({
            "frame":["plate"],"frame_box":[-5,-5,-5,5,5,5]
        }))
        .expect("presentation with both frame forms");
        assert!(invalid_frame.validate().is_err());
        let input = json!({"parts":["plate"],"artifact":"plate",
            "frame_box":[-5,-5,-5,5,5,5],
            "show_features":[{"part":"plate","id":"Wall(1v1)"},
                             {"part":"plate","id":"Wall(2v1)"}]});
        let resolved = json!({"section":[[0,0,1,0],[1,0,0,0]],
            "highlight":{"plate":["Face(1v1)"]},
            "frame_box":[-5,-5,-5,5,5,5],"views":[[0,0,-1]],
            "section_ghost":false});
        f.live
            .command_with_resolver(
                "live_message",
                json!({"message":"First","presentation":input}),
                &AtomicBool::new(false),
                &mut |request| {
                    assert_eq!(request["frame_box"], json!([-5., -5., -5., 5., 5., 5.]));
                    Ok(resolved.clone())
                },
            )
            .expect("resolve explicit frame");
        let saved = f.live.snapshot()["threads"][0]["presentation"].clone();
        f.live
            .command_with_resolver(
                "live_message",
                json!({"message":"Reuse","links":{"saved":saved}}),
                &AtomicBool::new(false),
                &mut |_| panic!("a saved feature view must not resolve again"),
            )
            .expect("reuse resolved feature view");
        assert_eq!(
            f.live.snapshot()["threads"][0]["activity"][0]["arguments"]["links"]["saved"]["feature_section"]
                ["planes"],
            json!([[0., 0., 1., 0.], [1., 0., 0., 0.]])
        );
    }

    #[test]
    fn stale_feature_presentation_is_not_recorded() {
        let f = Fixture::new();
        let result = f.live.command_with_resolver(
            "live_message",
            json!({"message":"Wall",
            "presentation":{"parts":["plate"],"artifact":"drill",
                "show_features":[{"part":"plate","id":"Wall(1v1)"}]}}),
            &AtomicBool::new(false),
            &mut |request| {
                assert_eq!(request["artifact"], "drill");
                Err(invalid(
                    "feature id belongs to version 1, not version 2; rerun features",
                ))
            },
        );
        assert!(
            result
                .expect_err("stale feature rejected")
                .to_string()
                .contains("rerun features")
        );
        assert!(
            f.live.snapshot()["threads"]
                .as_array()
                .expect("threads")
                .is_empty()
        );
    }

    #[test]
    fn render_activity_uses_the_resolved_request_and_its_version() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready","hidden":true}))
            .expect("hidden viewer");
        f.command("live_message", json!({"message":"Show the wall"}))
            .expect("thread");
        let entry = f
            .live
            .before(
                "render",
                &json!({"show_features":[{"part":"plate",
            "id":"Wall(1v2)"}],"views":["top"]}),
            )
            .expect("render activity");
        let mut outcome = Outcome {
            value: json!({"artifact":"plate","fingerprint":"b".repeat(64),"resolved_render":{"parts":["plate"],
                "views":[[0,0,-1],[0.5,0,-1]],"section":[[0,0,-1,3]],
                "highlight":{"plate":["Face(2v2)"]},"frame":["plate"],
                "frame_box":null,"section_ghost":false}}),
            images: vec![],
            error: false,
        };
        f.live.after(entry, &mut outcome, &AtomicBool::new(false));
        let snapshot = f.live.snapshot();
        let activity = &snapshot["threads"][0]["activity"][0];
        assert_eq!(activity["presentation"]["artifact"], "plate");
        assert_eq!(activity["presentation"]["fingerprint"], "b".repeat(64));
        assert_eq!(activity["presentation"]["frame"], json!(["plate"]));
        assert_eq!(
            activity["presentation"]["sections"],
            json!([{"name":"render-1", "plane":[0., 0., -1., 3.],
                "handle":false, "show":false, "ghost":false, "hatch":false, "union":true}])
        );
        assert_eq!(
            activity["presentation"]["highlights"],
            json!({"plate":["Face(2v2)"]})
        );
        assert_eq!(
            activity["presentation"]["resolved_view"],
            json!([0., 0., -1.])
        );
        assert_eq!(
            activity["presentation"]["show_features"],
            json!([{"part":"plate","id":"Wall(1v2)"}])
        );
        // No render waits for it, so a capture of the wrong count is not read.
        f.live
            .browser(json!({"action":"capture","thread":0,"activity":0,"images":["bad"]}))
            .expect("a late capture is not read");
    }

    #[test]
    fn renders_styled_by_the_script_take_the_page_capture() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready"}))
            .expect("visible page");
        f.command("live_message", json!({"message":"Look at the section"}))
            .expect("thread");
        let entry = f.live.before("render", &json!({})).expect("render");
        // The display record gave the section and its two views; the styles gave the rest.
        let mut outcome = Outcome {
            value: json!({"images":[{"file":"straight.png"},{"file":"angled.png"}],
                "renderer":{"name":"none"},"warnings":["Face(3v1) is not drawn"],
                "resolved_render":{"parts":["block","pin"],"views":[[0,0,1],[0.5,0.5,1]],
                    "section":[[0,0,1,0]],"faint":["block"],"hidden":["pin"],"opaque":[],
                    "highlight":{"block":["Face(2v1)"]},"sheet":false}}),
            images: vec![],
            error: false,
        };
        f.live.state().captures.insert(
            (0, 0),
            Capture {
                drawn: Some(Drawn {
                    images: vec!["page_straight.png".into(), "page_angled.png".into()],
                    headless: false,
                    gpu: None,
                }),
                ..Capture::default()
            },
        );
        f.live.after(entry, &mut outcome, &AtomicBool::new(false));
        assert_eq!(
            outcome.images,
            vec![
                std::path::PathBuf::from("page_straight.png"),
                std::path::PathBuf::from("page_angled.png")
            ]
        );
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"live page"})
        );
        // The worker's warnings are about its meshes, not the page's images.
        assert_eq!(outcome.value.get("warnings"), None);
    }

    #[test]
    fn a_render_of_a_model_outside_the_project_says_why_the_page_did_not_draw_it() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready"}))
            .expect("visible page");
        f.command("live_message", json!({"message":"Outside"}))
            .expect("thread");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("render");
        // `golf render --model ../elsewhere`: the model has no name in the project.
        let mut outcome = Outcome::ok(
            json!({"artifact":null,"model_fingerprint":"c".repeat(64),"renderer":{"name":"none"}}),
        );
        let start = Instant::now();
        f.live.after(entry, &mut outcome, &AtomicBool::new(false));
        assert!(start.elapsed() < CAPTURE_WAIT, "the render waited");
        assert!(f.live.state().awaited.is_empty());
        // A one-off browser, which reads the model itself, may still draw it.
        assert_eq!(
            outcome.value["renderer"],
            json!({"name": "none", "page_error": OUTSIDE_PROJECT,
                "skipped": [{"renderer": "live page", "reason": OUTSIDE_PROJECT}]})
        );
    }

    #[test]
    fn a_browser_capture_error_reaches_the_render_with_no_capture_folder() {
        let f = Fixture::new();
        // The folder for captures cannot be made: a file has its name.
        fs::create_dir_all(f.folder.join(".golf/live")).expect("create local host directory");
        fs::write(f.folder.join(".golf/live/live-captures"), "").expect("a file in its place");
        f.live
            .browser(json!({"action":"ready"}))
            .expect("visible page");
        f.command("live_message", json!({"message":"A render"}))
            .expect("thread");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("record the render");
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = Outcome {
                value: json!({"images":[{"file":"cinema.png"}]}),
                images: vec!["cinema.png".into()],
                error: false,
            };
            live.after(entry, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        let deadline = Instant::now() + CAPTURE_WAIT;
        while !f.live.state().awaited.contains(&(0, 0)) {
            assert!(Instant::now() < deadline, "the render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        f.live
            .browser(json!({"action":"capture","thread":0,"activity":0,"error":"no WebGL"}))
            .expect("the page's error");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.value["renderer"]["page_error"],
            json!("live page capture failed: no WebGL")
        );
    }

    #[test]
    fn one_page_error_does_not_end_the_wait_while_another_page_draws() {
        let f = Fixture::new();
        ["stage", "headless"].into_iter().for_each(|page| {
            f.live
                .browser(json!({"action":"ready","page":page}))
                .expect("an open page");
        });
        f.command("live_message", json!({"message":"A render"}))
            .expect("thread");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("record the render");
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = Outcome::ok(json!({"images":[{"file":"cinema.png"}]}));
            live.after(entry, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        let deadline = Instant::now() + CAPTURE_WAIT;
        while !f.live.state().awaited.contains(&(0, 0)) {
            assert!(Instant::now() < deadline, "the render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        f.live
            .browser(
                json!({"action":"capture","thread":0,"activity":0,"page":"headless",
                "error":"3D view unavailable in this browser."}),
            )
            .expect("the headless page's error");
        assert!(
            f.live.state().awaited.contains(&(0, 0)),
            "the render stopped waiting for the stage"
        );
        let png = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nimage")
        );
        f.live
            .browser(
                json!({"action":"capture","thread":0,"activity":0,"page":"stage",
                "images":[png]}),
            )
            .expect("the stage's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.images,
            vec![f.folder.join(".golf/live/live-captures/0-0-0.png")]
        );
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"live page"})
        );
    }

    #[test]
    fn a_render_takes_only_its_own_capture() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready"}))
            .expect("visible page");
        f.command("live_message", json!({"message":"Two renders"}))
            .expect("thread");
        // The worker names the images and draws none.
        let render = || Outcome::ok(json!({"images":[{"file":"cinema.png"}]}));
        let png = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nimage")
        );
        let first = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("record the first render");
        // The first render's wait ends at once; its capture comes later, and is for no one.
        let mut outcome = render();
        f.live.after(first, &mut outcome, &AtomicBool::new(true));
        assert!(outcome.images.is_empty());
        f.live
            .browser(json!({"action":"capture","thread":0,"activity":0,"images":[png]}))
            .expect("a late capture");
        assert!(f.live.state().captures.is_empty());
        assert!(!f.folder.join(".golf/live/live-captures/0-0-0.png").exists());
        // A late capture is not read, so a malformed one is no error.
        f.live
            .browser(json!({"action":"capture","thread":0,"activity":0,"images":["bad"]}))
            .expect("a malformed late capture");
        let second = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("record the second render");
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = render();
            live.after(second, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        let deadline = Instant::now() + CAPTURE_WAIT;
        while !f.live.state().awaited.contains(&(0, 1)) {
            assert!(Instant::now() < deadline, "the second render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        assert!(
            f.live
                .browser(json!({"action":"capture","thread":0,"activity":1,
                    "images":[png, png]}))
                .is_err(),
            "the waiting render takes one image"
        );
        f.live
            .browser(json!({"action":"capture","thread":0,"activity":1,"images":[png]}))
            .expect("the second render's capture");
        // A second viewer's capture of the same render changes nothing.
        let other = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nother")
        );
        f.live
            .browser(json!({"action":"capture","thread":0,"activity":1,"images":[other]}))
            .expect("another capture of the second render");
        let outcome = waiting.join().expect("the second render's wait ends");
        assert_eq!(
            fs::read(f.folder.join(".golf/live/live-captures/0-1-0.png")).expect("the capture"),
            b"\x89PNG\r\n\x1a\nimage"
        );
        assert_eq!(outcome.value["renderer"]["source"], "live page");
        assert_eq!(
            outcome.images,
            vec![f.folder.join(".golf/live/live-captures/0-1-0.png")]
        );
    }

    #[test]
    fn a_render_of_a_saved_model_sends_the_page_its_model_and_takes_the_capture() {
        use crate::model_artifacts::fixture;
        let f = Fixture::new();
        fixture::configure(&f.folder);
        let group = fixture::box_group("stand");
        let fingerprint = fixture::save(&f.folder.join("build/other"), &group, b"private");
        f.live
            .browser(json!({"action":"ready"}))
            .expect("visible page");
        f.command("live_message", json!({"message":"Another model"}))
            .expect("thread");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("render");
        // `golf render --model build/other`, as the command records it on the page.
        let value = json!({"artifact":"build/other","model_fingerprint":fingerprint,
            "resolved_render":{"parts":["box"],"views":["iso"],"sheet":false}});
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = Outcome {
                value,
                images: vec!["build/renders/other/view_1_iso.png".into()],
                error: false,
            };
            live.after(entry, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        let deadline = Instant::now() + CAPTURE_WAIT;
        while !f.live.state().awaited.contains(&(0, 0)) {
            assert!(Instant::now() < deadline, "the render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        // The page learns which render waits from the render's record.
        assert_eq!(
            f.live.snapshot()["threads"][0]["activity"][0]["awaits_capture"],
            true
        );
        assert_eq!(
            f.live.render_model("0-0.golf-transfer").expect("the model"),
            fixture::expected_transfer(&group)
        );
        assert_eq!(
            f.live
                .render_model("0-1.golf-transfer")
                .expect_err("no such render")
                .kind(),
            io::ErrorKind::NotFound
        );
        let png = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nother")
        );
        f.live
            .browser(json!({"action":"capture","thread":0,"activity":0,"images":[png]}))
            .expect("the page's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"live page"})
        );
        assert_eq!(
            outcome.images,
            vec![f.folder.join(".golf/live/live-captures/0-0-0.png")]
        );
        assert_eq!(
            f.live.snapshot()["threads"][0]["activity"][0].get("awaits_capture"),
            None
        );
        // Once the render has its images, the page cannot read the model through it.
        assert_eq!(
            f.live
                .render_model("0-0.golf-transfer")
                .expect_err("the render is done")
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_render_on_a_hidden_page_says_so_at_once() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready","hidden":true}))
            .expect("ready, hidden");
        f.command("live_message", json!({"message":"Look at the plate"}))
            .expect("open thread");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("record render");
        let mut outcome = Outcome::ok(json!({"renderer": {"name": "none"}}));
        let start = Instant::now();
        f.live.after(entry, &mut outcome, &AtomicBool::new(false));
        assert!(start.elapsed() < CAPTURE_WAIT);
        assert!(!outcome.error);
        assert!(outcome.images.is_empty());
        assert_eq!(
            outcome.value["renderer"],
            json!({"name": "none", "page_error": HIDDEN_PAGE,
                "skipped": [{"renderer": "live page", "reason": HIDDEN_PAGE}]})
        );
    }

    #[test]
    fn a_hidden_tab_leaves_renders_to_a_visible_page() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready","page":"stage","hidden":true}))
            .expect("the stage, in a background tab");
        f.live
            .browser(json!({"action":"ready","page":"live","hidden":false}))
            .expect("the full page, in front");
        // The stage says it is hidden again, after the full page.
        f.live
            .browser(json!({"action":"ready","page":"stage","hidden":true}))
            .expect("the stage again");
        assert!(f.live.state().connected());
        assert!(!f.live.state().hidden());
        f.command("live_message", json!({"message":"A render"}))
            .expect("thread");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("record the render");
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = Outcome::ok(json!({"images":[{"file":"cinema.png"}]}));
            live.after(entry, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        let deadline = Instant::now() + CAPTURE_WAIT;
        while !f.live.state().awaited.contains(&(0, 0)) {
            assert!(Instant::now() < deadline, "the render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        let png = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nimage")
        );
        f.live
            .browser(json!({"action":"capture","thread":0,"activity":0,"images":[png]}))
            .expect("the full page's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"live page"})
        );
        // A headless browser's page draws, and the reply says it was headless.
        f.command("live_message", json!({"message":"Another render"}))
            .expect("thread");
        f.live
            .browser(json!({"action":"ready","page":"bot","hidden":false,"headless":true}))
            .expect("a headless page");
        f.live
            .browser(json!({"action":"ready","page":"live","hidden":true}))
            .expect("the full page, hidden");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("record the render");
        let key = entry.expect("the render has an entry");
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = Outcome::ok(json!({"images":[{"file":"cinema.png"}]}));
            live.after(entry, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        while !f.live.state().awaited.contains(&key) {
            assert!(
                Instant::now() < deadline + CAPTURE_WAIT,
                "the render did not wait"
            );
            std::thread::sleep(WAIT_POLL);
        }
        f.live
            .browser(json!({"action":"capture","thread":key.0,"activity":key.1,
                "images":[png],"headless":true}))
            .expect("the headless page's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"headless live page",
                "skipped":[{"renderer":"live page","reason":HIDDEN_PAGE}]})
        );
        f.live
            .browser(json!({"action":"ready","page":"bot","hidden":true,"headless":true}))
            .expect("the headless page, hidden");
        // Once the full page is hidden too, no page draws.
        f.live
            .browser(json!({"action":"ready","page":"live","hidden":true}))
            .expect("the full page, hidden");
        assert!(f.live.state().hidden());
    }

    #[test]
    fn a_headless_page_does_not_keep_the_user_page_from_counting_as_hidden() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready","page":"bot","hidden":false,"headless":true}))
            .expect("golf's headless page");
        assert!(!f.live.state().hidden());
        f.live
            .browser(json!({"action":"ready","page":"stage","hidden":true}))
            .expect("the user's stage, in a background tab");
        assert!(f.live.state().hidden());
        let log = fs::read_to_string(f.live.project.out().join("live.jsonl")).expect("the log");
        let status = log
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("a JSON line"))
            .rfind(|record| record["type"] == "viewer_status")
            .expect("a viewer status");
        assert_eq!(
            status["data"],
            json!({"viewer_connected":true,"hidden":true})
        );
    }

    /// Starts `after` for a render recorded now, in another thread, once it waits for a page.
    fn waiting_render(f: &Fixture) -> std::thread::JoinHandle<Outcome> {
        f.command("live_message", json!({"message":"A render"}))
            .expect("thread");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("record the render");
        let key = entry.expect("the render has an entry");
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = Outcome::ok(json!({"images":[{"file":"cinema.png"}]}));
            live.after(entry, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        let deadline = Instant::now() + CAPTURE_WAIT;
        while !f.live.state().awaited.contains(&key) {
            assert!(Instant::now() < deadline, "the render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        waiting
    }

    fn png() -> String {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nimage")
        )
    }

    /// Waits until the render waiting in thread `thread` is given to headless pages.
    fn given_to_headless_pages(f: &Fixture, thread: usize) {
        let deadline = Instant::now() + CAPTURE_WAIT + ACK_WAIT;
        while f.live.snapshot()["threads"][thread]["activity"][0]["headless_capture"] != true {
            assert!(
                Instant::now() < deadline,
                "the render was not given to headless pages"
            );
            std::thread::sleep(WAIT_POLL);
        }
    }

    #[test]
    fn a_user_page_that_closes_while_it_draws_leaves_the_render_to_the_headless_page() {
        let f = Fixture::new();
        f.live.set_browser(HeadlessBrowser::Running {
            page: "golf-own".into(),
        });
        f.live
            .browser(json!({"action":"ready","page":"golf-own","headless":true}))
            .expect("golf's headless page");
        f.live
            .browser(json!({"action":"ready","page":"stage"}))
            .expect("the user's stage");
        let waiting = waiting_render(&f);
        f.live
            .browser(json!({"action":"drawing","page":"stage","thread":0,"activity":0}))
            .expect("the stage starts drawing");
        // The user closes the tab: the stage stops saying it is open.
        f.live
            .state()
            .pages
            .get_mut("stage")
            .expect("the stage is open")
            .at -= VIEWER_LEASE;
        given_to_headless_pages(&f, 0);
        f.live
            .browser(
                json!({"action":"capture","thread":0,"activity":0,"page":"golf-own",
                "images":[png()],"headless":true,"gpu":"swiftshader"}),
            )
            .expect("the headless page's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert!(!outcome.error);
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"headless live page","gpu":"swiftshader",
                "skipped":[{"renderer":"live page","reason":PAGE_GONE}]})
        );
        assert_eq!(outcome.value.get("live_warning"), None);
        assert_eq!(outcome.value.get("warnings"), None);
        assert_eq!(
            outcome.images,
            vec![f.folder.join(".golf/live/live-captures/0-0-0.png")]
        );
    }

    #[test]
    fn a_user_page_that_does_not_start_drawing_leaves_the_render_to_the_headless_page() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready","page":"stage"}))
            .expect("the user's stage, which draws nothing");
        // golf's browser starts, and its page opens only after the render is given to it.
        f.live.set_browser(HeadlessBrowser::Running {
            page: "golf-own".into(),
        });
        let start = Instant::now();
        let waiting = waiting_render(&f);
        given_to_headless_pages(&f, 0);
        assert!(
            start.elapsed() < CAPTURE_WAIT,
            "the render waited for the stage"
        );
        f.live
            .browser(json!({"action":"ready","page":"golf-own","headless":true}))
            .expect("golf's headless page opens");
        f.live
            .browser(
                json!({"action":"capture","thread":0,"activity":0,"page":"golf-own",
                "images":[png()],"headless":true}),
            )
            .expect("the headless page's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"headless live page",
                "skipped":[{"renderer":"live page","reason":NO_ACK}]})
        );
    }

    #[test]
    fn a_user_page_that_draws_wins_over_the_headless_page() {
        let f = Fixture::new();
        f.live.set_browser(HeadlessBrowser::Running {
            page: "golf-own".into(),
        });
        f.live
            .browser(json!({"action":"ready","page":"golf-own","headless":true}))
            .expect("golf's headless page");
        f.live
            .browser(json!({"action":"ready","page":"stage"}))
            .expect("the user's stage");
        let waiting = waiting_render(&f);
        assert_eq!(
            f.live.snapshot()["threads"][0]["activity"][0].get("headless_capture"),
            None,
            "the headless page waits while the user's page may draw"
        );
        // The stage says at once that it draws, then draws for longer than golf waits for that.
        f.live
            .browser(json!({"action":"drawing","page":"stage","thread":0,"activity":0}))
            .expect("the stage starts drawing");
        std::thread::sleep(ACK_WAIT + WAIT_POLL * 10);
        f.live
            .browser(json!({"action":"ready","page":"stage"}))
            .expect("the stage is still open");
        assert_eq!(
            f.live.snapshot()["threads"][0]["activity"][0].get("headless_capture"),
            None,
            "the headless page waits while the user's page draws"
        );
        f.live
            .browser(
                json!({"action":"capture","thread":0,"activity":0,"page":"stage",
                "images":[png()]}),
            )
            .expect("the stage's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"live page"})
        );
    }

    #[test]
    fn with_golf_browser_off_and_no_page_the_reply_says_why_each_did_not_draw() {
        let f = Fixture::new();
        f.live
            .set_browser(HeadlessBrowser::Unavailable(NO_BROWSER.into()));
        f.command("live_message", json!({"message":"A render"}))
            .expect("thread");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}))
            .expect("record the render");
        let mut outcome = Outcome::ok(json!({"renderer": {"name": "none"}}));
        f.live.after(entry, &mut outcome, &AtomicBool::new(false));
        assert!(f.live.state().awaited.is_empty());
        assert_eq!(
            outcome.value["renderer"],
            json!({"name": "none", "page_error": crate::render::NO_PAGE, "skipped": [
                {"renderer": "live page", "reason": crate::render::NO_PAGE},
                {"renderer": "headless live page", "reason": NO_BROWSER}]})
        );
    }

    #[test]
    fn golf_own_headless_page_keeps_the_server_neither_watched_nor_in_use() {
        let f = Fixture::new();
        f.live.set_browser(HeadlessBrowser::Running {
            page: "golf-own".into(),
        });
        f.live
            .browser(json!({"action":"ready","page":"golf-own","headless":true}))
            .expect("golf's headless page");
        assert!(!f.live.state().connected());
        assert!(f.live.unused_for(Instant::now()).is_some());
        f.live
            .browser(json!({"action":"ready","page":"stage"}))
            .expect("the user's stage");
        assert!(f.live.state().connected());
        assert_eq!(f.live.unused_for(Instant::now()), None);
    }

    #[test]
    fn a_page_with_too_long_a_name_is_refused() {
        let f = Fixture::new();
        let name = "p".repeat(MAX_PAGE_NAME + 1);
        assert_eq!(
            f.live
                .browser(json!({"action":"ready","page":name}))
                .expect_err("a long name")
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn rich_links_keep_each_message_context() {
        let f = Fixture::new();
        let opening = json!({"datum":{"parts":["plate"],"view":"top","artifact":"plate"}});
        let closing = json!({"width":{"measurement":{"surfaces":[{"part":"plate","face":"Face(1v1)"}],"field":"Diameter"},"artifact":"plate"}});
        f.command(
            "live_message",
            json!({"message":"Check [datum](geometry:datum)","links":opening}),
        )
        .expect("open rich message");
        f.command("live_close", json!({"summary":"**Valid** [width](geometry:width)","links":closing,"questions":[{"text":"Keep [datum](geometry:datum)?","links":opening,"options":["Neither",{"label":"Top datum","presentation":{"parts":["plate"],"view":"top","artifact":"plate"}}]}]})).expect("close with rich question");
        let restored = f.live.snapshot();
        assert_eq!(
            restored["threads"][0]["questions"][0]["options"][0],
            "Neither"
        );
        assert_eq!(
            restored["threads"][0]["questions"][0]["options"][1]["presentation"]["view"],
            "top"
        );
        assert_eq!(
            restored["threads"][0]["links"]["datum"]["artifact"],
            "plate"
        );
        assert_eq!(
            restored["threads"][0]["closing_links"]["width"]["measurement"]["field"],
            "Diameter"
        );
        assert_eq!(
            restored["threads"][0]["questions"][0]["links"]["datum"]["view"],
            "top"
        );
    }

    #[test]
    fn invalid_rich_presentations_do_not_close_the_thread() {
        let f = Fixture::new();
        f.command("live_message", json!({"message":"Check plate"}))
            .expect("open thread");
        for links in [
            json!({"bad name":{"view":"top"}}),
            json!({"face":{"faces":["Face(1v1)"]}}),
            json!({"old":{"version":0}}),
            json!({"width":{"dimensions":[{"start":[0,0,0],"end":[0,0,0],"label":"0 mm"}]}}),
        ] {
            assert!(
                f.command("live_close", json!({"summary":"Done","links":links}))
                    .is_err()
            );
            assert_eq!(f.live.snapshot()["active_thread"], 0);
        }
    }

    #[test]
    fn named_sections_round_trip_with_defaults_and_explicit_user_removal() {
        let sections = json!([
            {"name":"cut-a", "plane":[1., 0., 0., 2.], "handle":"both", "show":true,
                "ghost":true, "hatch":true, "union":true, "models":["viewer-model"]},
            {"name":"cut-b", "plane":[0., 1., 0., 3.]},
            {"name":"user", "remove":true}
        ]);
        let presentation: Presentation = serde_json::from_value(json!({"sections": sections}))
            .expect("active and removal entries parse");
        presentation
            .validate()
            .expect("two cuts and user removal are valid");
        let written = serde_json::to_value(presentation).expect("presentation writes");
        assert_eq!(written["sections"][0], sections[0]);
        assert_eq!(
            written["sections"][1],
            json!({
                "name":"cut-b", "plane":[0., 1., 0., 3.], "handle":false,
                "show":false, "ghost":false, "hatch":false, "union":false
            })
        );
        assert_eq!(written["sections"][2], sections[2]);
        let restored: Presentation =
            serde_json::from_value(written.clone()).expect("saved sections read back");
        restored.validate().expect("saved sections stay valid");
        assert_eq!(
            serde_json::to_value(restored).expect("restored sections write"),
            written
        );
        assert!(written.get("section").is_none());
        assert!(written.get("section_ghost").is_none());
    }

    #[test]
    fn section_schema_rejects_unknown_fields_and_legacy_presentations() {
        for value in [
            json!({"section":[0, 0, 1, 0]}),
            json!({"section":[[0, 0, 1, 0]]}),
            json!({"section_ghost":false}),
            json!({"unknown":true}),
            json!({"sections":[null]}),
            json!({"sections":[{"name":"a", "plane":[0, 0, 1, 0], "unknown":true}]}),
            json!({"sections":[{"name":"a", "remove":true, "ghost":false}]}),
            json!({"sections":[{"name":"a", "remove":true, "plane":[0, 0, 1, 0]}]}),
            json!({"sections":[{"name":"a", "remove":false}]}),
            json!({"sections":[{"name":"a", "plane":[0, 0, 1]}]}),
            json!({"sections":[{"name":"a", "plane":[0, 0, 1, 0], "handle":"spin"}]}),
            json!({"sections":[{"name":"a", "plane":[0, 0, 1, 0], "handle":1}]}),
        ] {
            assert!(
                serde_json::from_value::<Presentation>(value.clone()).is_err(),
                "{value}"
            );
        }
        for handle in [
            json!(false),
            json!(true),
            json!("translate"),
            json!("rotate"),
            json!("both"),
        ] {
            let p: Presentation = serde_json::from_value(json!({"sections":[
                {"name":"user", "plane":[0, 0, 1, 0], "handle":handle}
            ]}))
            .expect("documented handle value parses");
            p.validate().expect("user is a valid active name");
            assert_eq!(
                serde_json::to_value(p).expect("handle writes")["sections"][0]["handle"],
                handle
            );
        }
    }

    #[test]
    fn sections_validate_names_planes_and_the_eight_entry_limit() {
        let read = |sections: Value| {
            serde_json::from_value::<Presentation>(json!({"sections":sections}))
                .expect("section values have the right types")
        };
        for name in [
            String::new(),
            "__internal".into(),
            "x".repeat(65),
            "é".repeat(33),
        ] {
            for section in [
                json!({"name":name, "plane":[0, 0, 1, 0]}),
                json!({"name":name, "remove":true}),
            ] {
                assert!(read(json!([section])).validate().is_err(), "{name}");
            }
        }
        read(json!([{"name":"é".repeat(32), "plane":[0, 0, 1, 0]}]))
            .validate()
            .expect("the name limit counts UTF-8 bytes");
        for second in [
            json!({"name":"a", "plane":[1, 0, 0, 0]}),
            json!({"name":"a", "remove":true}),
        ] {
            assert!(
                read(json!([{"name":"a", "plane":[0, 0, 1, 0]}, second]))
                    .validate()
                    .is_err()
            );
        }
        let sections: Vec<_> = (0..8)
            .map(|index| json!({"name":format!("cut-{index}"), "remove":true}))
            .collect();
        let mut p = read(json!(sections));
        p.validate().expect("eight entries are valid");
        p.sections.push(PresentationSection::Remove(RemoveSection {
            name: "user".into(),
            remove: true,
        }));
        assert!(
            p.validate().is_err(),
            "removals count against the entry limit"
        );
        for plane in [
            [0., 0., 0., 1.],
            [f64::NAN, 0., 1., 0.],
            [0., f64::INFINITY, 1., 0.],
            [0., 0., 1., f64::NEG_INFINITY],
        ] {
            let p = Presentation {
                sections: vec![PresentationSection::Active(ActiveSection {
                    name: "cut".into(),
                    plane,
                    ..ActiveSection::default()
                })],
                ..Presentation::default()
            };
            assert!(p.validate().is_err(), "{plane:?}");
        }
        read(json!([{"name":"cut", "plane":[0, 0, 2, 4]}]))
            .validate()
            .expect("Cinema normalizes non-unit normals");
        assert!(
            read(json!([{"name":"cut", "plane":[0, 0, 1, 0], "models":[""]}]))
                .validate()
                .is_err()
        );
    }

    #[test]
    fn public_presentations_validate_every_message_link_and_question() {
        for presentation in [
            json!({"section":[0, 0, 1, 0]}),
            json!({"section_ghost":false}),
            json!({"feature_section":null}),
            json!({"feature_section":{"planes":[[0, 0, 1, 0]], "ghost":false}, "resolved_view":"top"}),
            json!({"sections":[{"name":"bad", "plane":[0, 0, 0, 1]}]}),
            json!({"sections":[{"name":"__private", "remove":true}]}),
            json!({"unknown":true}),
        ] {
            for mut arguments in [
                json!({"presentation":presentation}),
                json!({"links":{"cut":presentation}}),
                json!({"questions":[{"text":"Keep?", "presentation":presentation}]}),
                json!({"questions":[{"text":"Keep?", "links":{"cut":presentation}}]}),
                json!({"questions":[{"text":"Keep?", "options":[{"label":"Cut", "presentation":presentation}]}]}),
            ] {
                assert!(
                    resolve_features(&mut arguments, &mut |_| panic!(
                        "invalid input must not resolve"
                    ))
                    .is_err(),
                    "{arguments}"
                );
            }
        }
        let f = Fixture::new();
        f.command("live_message", json!({"message":"Start"}))
            .expect("open thread");
        for arguments in [
            json!({"summary":"Done", "presentation":{"sections":[{"name":"bad", "plane":[0, 0, 0, 1]}]}}),
            json!({"summary":"Done", "links":{"cut":{"sections":[{"name":"__bad", "remove":true}]}}}),
            json!({"summary":"Done", "questions":[{"text":"Keep?", "presentation":{"sections":[{"name":"__bad", "remove":true}]}}]}),
            json!({"summary":"Done", "questions":[{"text":"Keep?", "links":{"cut":{"sections":[{"name":"__bad", "remove":true}]}}}]}),
            json!({"summary":"Done", "questions":[{"text":"Keep?", "options":[{"label":"Cut", "presentation":{"sections":[{"name":"__bad", "remove":true}]}}]}]}),
        ] {
            assert!(f.command("live_close", arguments).is_err());
            assert_eq!(f.live.snapshot()["active_thread"], 0);
        }
    }

    #[test]
    fn feature_cuts_are_separate_from_named_sections_and_survive_transport() {
        let sections: Vec<_> = (0..8)
            .map(|index| json!({"name":format!("cut-{index}"), "plane":[1, 0, 0, 2]}))
            .collect();
        let features = vec![json!({"part":"plate", "id":"Hole(1v1)"}); 3];
        let mut arguments = json!({"message":"Look", "presentation":{
            "sections":sections, "show_features":features
        }});
        resolve_features(&mut arguments, &mut |request| {
            assert_eq!(request["section"], json!([]));
            assert_eq!(request["section_ghost"], false);
            Ok(json!({"section":[[0, 0, 1, 3]], "section_ghost":true,
                "highlight":{}, "frame_box":null, "views":["top"]}))
        })
        .expect("eight named sections do not consume the feature plane limit");
        let feature_section = json!({"planes":[[0., 0., 1., 3.]], "ghost":true});
        assert_eq!(
            arguments["presentation"]["feature_section"],
            feature_section
        );
        assert_eq!(
            arguments["presentation"]["sections"]
                .as_array()
                .expect("sections")
                .len(),
            8
        );
        let f = Fixture::new();
        f.command("live_message", arguments)
            .expect("CLI-resolved presentation reaches the server");
        assert_eq!(
            f.live.snapshot()["threads"][0]["presentation"]["feature_section"],
            feature_section
        );
        let mut too_many = json!({"presentation":{"show_features":[
            {"part":"plate", "id":"Hole(1v1)"}, {"part":"plate", "id":"Hole(2v1)"},
            {"part":"plate", "id":"Hole(3v1)"}, {"part":"plate", "id":"Hole(4v1)"}
        ]}});
        assert!(
            resolve_features(&mut too_many, &mut |_| panic!(
                "feature limit checked first"
            ))
            .is_err()
        );
    }

    #[test]
    fn automatic_render_sections_keep_union_and_ghost_without_changing_png_requests() {
        for ghost in [false, true] {
            let render = json!({"parts":["plate"], "section":[[1., 0., 0., 2.], [0., 1., 0., 3.], [0., 0., 1., 4.]],
                "section_ghost":ghost, "views":["top"]});
            let result = json!({"artifact":"plate", "resolved_render":render});
            let p = automatic("render", &json!({}), &result);
            p.validate()
                .expect("three automatic render planes are valid");
            let value = serde_json::to_value(p).expect("stage presentation writes");
            assert_eq!(
                value["sections"],
                json!([
                    {"name":"render-1", "plane":[1., 0., 0., 2.], "handle":false, "show":false, "ghost":ghost, "hatch":false, "union":true},
                    {"name":"render-2", "plane":[0., 1., 0., 3.], "handle":false, "show":false, "ghost":ghost, "hatch":false, "union":true},
                    {"name":"render-3", "plane":[0., 0., 1., 4.], "handle":false, "show":false, "ghost":ghost, "hatch":false, "union":true}
                ])
            );
            assert!(value.get("feature_section").is_none());
            assert!(value.get("section").is_none());
            assert!(value.get("section_ghost").is_none());
            assert_eq!(result["resolved_render"], render);
        }
    }
}
