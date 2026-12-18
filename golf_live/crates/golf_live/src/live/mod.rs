/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

mod call;
mod calls;
pub(crate) mod claude;
pub(crate) mod client;
pub(crate) mod codex;
mod dev;
pub(crate) mod explore;
pub(crate) mod harness;
pub(crate) mod headless;
pub(crate) mod http;
mod models;
pub(crate) use http::confined;

pub(crate) fn generation(project: &crate::project::Project) -> Option<String> {
    http::Status::read(&project.out()).map(|status| status.generation)
}
pub(crate) mod part_diff;
mod progress;
pub(crate) mod public_url;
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
/// The folder, in the live page's folder, of the placed parts' transfers that builds send while a
/// page watches. The page reads them at `files/<sha256>`, as it reads posted files.
pub(crate) const PARTS: &str = "parts";
/// The most UTF-8 bytes of a placed part's target or path.
const MAX_PART_NAME: usize = 512;
/// The most `part_shown` records of one build or analysis.
pub(crate) const MAX_PARTS: usize = 256;
/// The most targets the history records for one build or analysis.
pub(crate) const MAX_TARGETS: usize = 64;
/// How old a placed part's transfer that no build of this page server sent must be before it is
/// removed: one from an earlier page server.
const ORPHAN_PART_AGE: Duration = Duration::from_secs(60 * 60);
/// The most faces one `query` record names.
const MAX_QUERY_FACES: usize = 256;
/// The most UTF-8 bytes of a face id in a `query` record.
const MAX_FACE_ID: usize = 128;
/// The most UTF-8 bytes of a query's method.
const MAX_QUERY_CALL: usize = 64;
/// The most lines of a script's docstring that a command's record keeps.
const MAX_ABOUT_LINES: usize = 2;
/// The most characters of a script's docstring that a command's record keeps, `…` included.
const MAX_ABOUT_CHARS: usize = 200;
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

/// A part a command placed, as its `part_shown` record gives it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PartShown {
    /// The build or analysis that placed it, as `begin` gave it.
    pub entry: usize,
    pub target: String,
    pub part: String,
    /// Its order within the command.
    pub index: usize,
    /// The size of its transfer.
    pub bytes: u64,
    /// Its location in the outermost assembly known so far: a 4x4 matrix, column by column.
    pub location: [f64; 16],
    /// The path of the earlier record this one supersedes, as its assembly was placed into
    /// another.
    pub replaces: Option<String>,
    /// The input target whose saved model gave the part, where the command placed the part as that
    /// model gave it and the target's saved model was built from the same one: the part is as the
    /// saved model has it, so pages do not show it as being built.
    pub input: Option<String>,
    /// The SHA-256 of its transfer, in the parts folder.
    pub blob: Option<String>,
    /// Why its transfer is not sent: "too large".
    pub skipped: Option<String>,
}

/// The kinds of change a `part_diff` record gives (unchanged parts get no record).
const PART_DIFF_CHANGES: [&str; 5] = ["moved", "changed", "new", "removed", "failed"];
/// The most solids of a change whose faces a `part_diff` record hides, and the most face ids.
const MAX_HIDDEN_SOLIDS: usize = 256;
const MAX_HIDDEN_FACES: usize = 8192;
/// The most UTF-8 bytes of a `part_diff` record's reasons.
const MAX_REASON: usize = 400;
/// The most old part-to-world matrices a `moved` or `removed` record lists before `more`.
pub(super) const MAX_PLACEMENTS: usize = 256;
/// The most `[row, use]` entries a `part_diff` record lists.
pub(super) const MAX_USES: usize = 4096;
/// The most `[sha, bytes]` file entries a `part_diff` record names.
pub(super) const MAX_CHANGE_FILES: usize = 512;

fn valid_uses(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        items.len() <= MAX_USES
            && items.iter().all(|pair| {
                pair.as_array().is_some_and(|pair| {
                    pair.len() == 2 && pair[0].as_u64().is_some() && pair[1].as_u64().is_some()
                })
            })
    })
}

/// Checks a `part_diff` record's data (without its activity and target), as `part_diff` makes it.
pub(super) fn check_part_diff(target: &str, data: &Value) -> io::Result<()> {
    let bad = |what: &str| Err(invalid(format!("a part's diff {what}")));
    let Some(fields) = data.as_object() else {
        return bad("is not an object");
    };
    let text = |value: &Value, most: usize| {
        value
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= most)
    };
    let matrix = |value: &Value| {
        value.as_array().is_some_and(|items| {
            items.len() == 16 && items.iter().all(|v| v.as_f64().is_some_and(f64::is_finite))
        })
    };
    if target.is_empty() || target.len() > MAX_PART_NAME {
        return bad(&format!("names a target of 1 to {MAX_PART_NAME} bytes"));
    }
    if !data["fingerprint"]
        .as_str()
        .is_some_and(crate::page::valid_sha)
    {
        return bad("names a valid model fingerprint");
    }
    let Some(change) = data["change"]
        .as_str()
        .filter(|c| PART_DIFF_CHANGES.contains(c))
    else {
        return bad(&format!("is one of {}", PART_DIFF_CHANGES.join(", ")));
    };
    for (key, value) in fields {
        let fits = match key.as_str() {
            "fingerprint" | "change" => true,
            "old" | "new" | "blob" => value.as_str().is_some_and(crate::page::valid_sha),
            "uses" => valid_uses(value),
            "placements" => value
                .as_array()
                .is_some_and(|items| items.len() <= MAX_PLACEMENTS && items.iter().all(matrix)),
            "more" => value.as_u64().is_some_and(|n| n >= 1),
            "files" => value.as_array().is_some_and(|items| {
                !items.is_empty()
                    && items.len() <= MAX_CHANGE_FILES
                    && items.iter().all(|pair| {
                        pair.as_array().is_some_and(|pair| {
                            pair.len() == 2
                                && pair[0].as_str().is_some_and(crate::page::valid_sha)
                                && pair[1].as_u64().is_some()
                        })
                    })
            }),
            "ignored" => value.as_u64().is_some(),
            "added_mm3" | "removed_mm3" => value.as_f64().is_some_and(f64::is_finite),
            "method" => matches!(value.as_str(), Some("exact" | "mesh")),
            "reason" | "fallback" => text(value, MAX_REASON),
            "name" => text(value, MAX_PART_NAME),
            "hidden" => value.as_object().is_some_and(|solids| {
                solids.len() <= MAX_HIDDEN_SOLIDS
                    && solids
                        .iter()
                        .map(|(_, ids)| ids.as_array().map_or(0, Vec::len))
                        .sum::<usize>()
                        <= MAX_HIDDEN_FACES
                    && solids.iter().all(|(name, ids)| {
                        name.len() <= MAX_FACE_ID
                            && ids
                                .as_array()
                                .is_some_and(|ids| ids.iter().all(|id| text(id, MAX_FACE_ID)))
                    })
            }),
            _ => return bad(&format!("has no field {key}")),
        };
        if !fits {
            return bad(&format!("has a {key} that is not valid"));
        }
    }
    if data.get("more").is_some() && data.get("placements").is_none() {
        return bad("has more without placements");
    }
    match (data.get("blob").and_then(Value::as_str), data.get("files")) {
        (Some(blob), Some(files)) => {
            let names_blob = files
                .as_array()
                .is_some_and(|items| items.iter().any(|pair| pair[0].as_str() == Some(blob)));
            if !names_blob {
                return bad("has a blob not listed in files");
            }
        }
        (None, None) => {}
        _ => return bad("has both a blob and files, or neither"),
    }
    match change {
        "new" if data.get("old").is_some() || data.get("new").is_none() => {
            return bad("new must have new and no old");
        }
        "removed" if data.get("old").is_none() || data.get("new").is_some() => {
            return bad("removed must have old and no new");
        }
        "moved" | "changed" if data.get("old").is_none() || data.get("new").is_none() => {
            return bad("must have both old and new");
        }
        _ => {}
    }
    Ok(())
}

/// Checks a `part_diff_done` record's target and fingerprint.
pub(super) fn check_part_diff_done(target: &str, fingerprint: &str) -> io::Result<()> {
    if target.is_empty() || target.len() > MAX_PART_NAME {
        return Err(invalid(format!(
            "a part diff done record names a target of 1 to {MAX_PART_NAME} bytes"
        )));
    }
    if !crate::page::valid_sha(fingerprint) {
        return Err(invalid(
            "a part diff done record names a valid model fingerprint",
        ));
    }
    Ok(())
}

/// A geometry query a command made, as its `query` record gives it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    /// The build or analysis that made it, as `begin` gave it.
    pub entry: usize,
    pub target: String,
    /// The part's path as its `part_shown` record gives it, else its name.
    pub part: Option<String>,
    /// The ids of the faces it selected or measured.
    pub faces: Vec<String>,
    /// The method, as `Class.method`.
    pub call: String,
    /// The script's `file:line` that made it.
    pub line: String,
    /// Its order within the command.
    pub index: usize,
}

/// The activity ids of the `activity_finished` records among `records` (log records, each with
/// `type` and `data`).
pub(crate) fn finished_activities(records: &[Value]) -> std::collections::BTreeSet<u64> {
    records
        .iter()
        .filter(|record| record["type"] == "activity_finished")
        .filter_map(|record| record["data"]["activity"]["id"].as_u64())
        .collect()
}

/// Whether a record of `kind` with `data` is a `part_shown` or `query` record of an activity in
/// `finished`.
pub(crate) fn streamed_by(
    kind: &str,
    data: &Value,
    finished: &std::collections::BTreeSet<u64>,
) -> bool {
    matches!(kind, "part_shown" | "query")
        && data["activity"]
            .as_u64()
            .is_some_and(|id| finished.contains(&id))
}

/// The type of the record that takes the place of a `part_shown` or `query` record that a send or
/// a Site push leaves out. It keeps the left-out record's progress id, so pages see no gap in the
/// ids and do not report missing records; pages do nothing with it.
pub(crate) const LEFT_OUT: &str = "stream_left_out";

/// The data of the record that takes the place of a left-out record with `data`: its activity and
/// progress id.
pub(crate) fn left_out(data: &Value) -> Value {
    let mut out = json!({"activity": data["activity"]});
    if let Some(progress) = data.get("progress_id") {
        out["progress_id"] = progress.clone();
    }
    out
}

/// Records a build in the live page's log at `root` that sends a `part_shown` record for each
/// of `parts` (path and transfer), and finishes where `finish`.
#[cfg(test)]
pub(crate) fn record_streamed_build(root: &std::path::Path, parts: &[(&str, &[u8])], finish: bool) {
    let live = Live::new(Project::new(root));
    live.load_log().expect("the log loads");
    let entry = live
        .before("build", &json!({}), None)
        .expect("begin")
        .expect("the build is recorded");
    let folder = live.project.out().join(PARTS);
    fs::create_dir_all(&folder).expect("parts folder");
    for (index, (path, transfer)) in parts.iter().enumerate() {
        let blob = site_push::sha256_hex(transfer);
        fs::write(folder.join(&blob), transfer).expect("store the transfer");
        let mut location = [0.0; 16];
        location[0] = 1.0;
        location[5] = 1.0;
        location[10] = 1.0;
        location[15] = 1.0;
        live.part_shown(PartShown {
            entry,
            target: "stand".into(),
            part: (*path).into(),
            index,
            bytes: transfer.len() as u64,
            location,
            replaces: None,
            input: None,
            blob: Some(blob),
            skipped: None,
        })
        .expect("the part is recorded");
    }
    if finish {
        let mut outcome = Outcome {
            value: json!({"artifact": "stand", "fingerprint": "f"}),
            images: vec![],
            error: false,
        };
        live.after(Some(entry), &mut outcome, &AtomicBool::new(false));
    }
}

/// The placed parts a build or analysis sent while it ran.
#[derive(Clone, Default)]
struct Streamed {
    /// How many `part_shown` records it has.
    parts: usize,
    /// How many `query` records it has.
    queries: usize,
    /// The transfers they name, in the parts folder.
    blobs: std::collections::BTreeSet<String>,
    /// The latest record of each part, in the order they came: a later record for the same part,
    /// or one that names it in `replaces`, takes the earlier one's place. At most [`MAX_PARTS`].
    shown: Vec<Value>,
}

/// A named cut of a command's view, as Cinema JS's presenter reads it: a render's section planes
/// are `render-1` to `render-3`, combined with `union`.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveSection {
    pub name: String,
    pub plane: [f64; 4],
    #[serde(default)]
    pub ghost: bool,
    #[serde(default)]
    pub union: bool,
}

/// What a command's record shows: the parts, faces and view that golf found for it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Presentation {
    #[serde(default)]
    pub parts: Vec<String>,
    #[serde(default)]
    pub faces: Vec<String>,
    pub view: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<ActiveSection>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// Maximum size of one live selection record, in bytes.
const MAX_SELECTION_BYTES: usize = 1_048_576;
/// Maximum total selected targets, hidden targets, revision states, faces, references and sections.
const MAX_SELECTION_ENTRIES: usize = 4096;
const MAX_SELECTION_SECTIONS: usize = 8;
/// Longest section name, in UTF-8 bytes.
const MAX_SECTION_NAME: usize = 64;
/// Rounding allowance for the squared length of a serialized unit normal.
const SELECTION_NORMAL_ROUNDING: f64 = 1e-12;

#[derive(Debug, thiserror::Error)]
enum SelectionError {
    #[error("golf selection requires format 6; reload the page to replace an older selection")]
    Format,
    #[error("selection requires a valid format 6 record or null")]
    Invalid,
    #[error("selection exceeds 1 MiB")]
    TooLarge,
}

fn valid_entity(placed: &Value, pick: &Value) -> bool {
    let Some(id) = pick["id"].as_str().filter(|id| !id.is_empty()) else {
        return false;
    };
    let Some(value) = pick.get("selection") else {
        return pick["scope"] == "local" || (pick.get("scope").is_none() && !id.contains('#'));
    };
    pick.get("scope").is_none()
        && serde_json::from_value::<golf_live_protocol::EntitySelection>(value.clone()).is_ok_and(
            |saved| {
                saved.id == id
                    && !saved.definition.is_empty()
                    && placed["artifact"] == saved.model
                    && placed["fingerprint"] == saved.fingerprint
            },
        )
}

fn validate_selection(selection: &Value) -> Result<(), SelectionError> {
    if selection.is_null() {
        return Ok(());
    }
    if selection["format"] != 6 {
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
        || selection["format"] != 6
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
                    group["entities"].as_array().map_or(0, |faces| {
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
                    && group["entities"].as_array().is_some_and(|faces| {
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
                                                    ["id", "instance", "scope", "selection"]
                                                        .contains(&key.as_str())
                                                })
                                            }) && valid_entity(face, pick)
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

/// A script's module docstring as a command's record keeps it: the lines of its first paragraph,
/// trimmed, at most [`MAX_ABOUT_LINES`] of them and [`MAX_ABOUT_CHARS`] characters, the last of
/// which is `…` where it was cut. `None` when nothing is left.
pub(crate) fn about(docstring: &str) -> Option<String> {
    let text = docstring
        .trim()
        .lines()
        .map(str::trim)
        .take_while(|line| !line.is_empty())
        .take(MAX_ABOUT_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        return None;
    }
    match text.char_indices().nth(MAX_ABOUT_CHARS) {
        Some(_) => {
            let end = text
                .char_indices()
                .nth(MAX_ABOUT_CHARS - 1)
                .map_or(text.len(), |(end, _)| end);
            Some(format!("{}…", text[..end].trim_end()))
        }
        None => Some(text),
    }
}

/// Whether a script's module docstring asks the user a question: its whole text, trimmed, ends with
/// `?`. The record keeps only [`about`] of it, which may be cut before the question mark.
pub(crate) fn asks(docstring: &str) -> bool {
    docstring.trim_end().ends_with('?')
}

/// Where a target of a build or analysis is.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TargetState {
    /// Not resolved yet.
    Queued,
    /// Resolving now.
    Building,
    /// Its saved value was valid, or no target that needs it had to run.
    Reused,
    /// Its script ran.
    Built,
    /// It was resolving when the run failed.
    Failed,
    /// The run failed before it was resolved.
    Skipped,
}

impl TargetState {
    /// Whether the target is done with: reused, built, failed or skipped.
    fn finished(self) -> bool {
        !matches!(self, TargetState::Queued | TargetState::Building)
    }
}

/// One target of a build or analysis in the history: [`MAX_TARGETS`] at most per run.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TargetProgress {
    pub target: String,
    pub state: TargetState,
    /// When it last started building, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
    /// When it was reused, built, failed or skipped, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<u64>,
}

/// A target that changed state, as the command that runs the build sends it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct TargetChange {
    pub target: String,
    pub state: TargetState,
}

/// Applies `changes` made at `time` to a run's targets, and gives the indexes of those that
/// changed. A new target past [`MAX_TARGETS`], or with a name longer than [`MAX_PART_NAME`], is
/// left out; a target built or failed keeps that state.
fn apply_targets(
    targets: &mut Vec<TargetProgress>,
    changes: &[TargetChange],
    time: u64,
) -> Vec<usize> {
    let mut changed = Vec::new();
    for change in changes {
        let index = match targets.iter().position(|t| t.target == change.target) {
            Some(index) => index,
            None if targets.len() < MAX_TARGETS && change.target.len() <= MAX_PART_NAME => {
                targets.push(TargetProgress {
                    target: change.target.clone(),
                    state: TargetState::Queued,
                    started: None,
                    finished: None,
                });
                changed.push(targets.len() - 1);
                targets.len() - 1
            }
            None => continue,
        };
        let target = &mut targets[index];
        if target.state == change.state
            || matches!(target.state, TargetState::Built | TargetState::Failed)
        {
            continue;
        }
        if !changed.contains(&index) {
            changed.push(index);
        }
        target.state = change.state;
        match change.state {
            TargetState::Queued => {
                target.started = None;
                target.finished = None;
            }
            TargetState::Building => {
                target.started = Some(time);
                target.finished = None;
            }
            TargetState::Reused
            | TargetState::Built
            | TargetState::Failed
            | TargetState::Skipped => {
                target.started.get_or_insert(time);
                target.finished = Some(time);
            }
        }
    }
    changed
}

/// Sets the targets of a finished build or analysis from its result, at `time`: the result's
/// `targets` (the worker's trace, `built` or `hit` for each target it resolved) decide the states,
/// also where the run reported none as it went. A target the trace leaves out that is still
/// queued or building is reused where the run succeeded; where it failed, the one building
/// failed and the ones queued were skipped.
fn finish_targets(targets: &mut Vec<TargetProgress>, result: &Value, error: bool, time: u64) {
    let traced: Vec<TargetChange> = result["targets"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| !name.starts_with("snapshot:"))
        .map(|(name, trace)| TargetChange {
            target: name.clone(),
            state: match trace["status"].as_str() {
                Some("built") => TargetState::Built,
                _ => TargetState::Reused,
            },
        })
        .collect();
    for change in &traced {
        // The trace says what happened, whatever the run reported as it went.
        if let Some(target) = targets
            .iter_mut()
            .find(|t| t.target == change.target && t.state != change.state)
        {
            target.state = TargetState::Queued;
        }
    }
    apply_targets(targets, &traced, time);
    let rest: Vec<_> = targets
        .iter()
        .filter(|t| !t.state.finished())
        .map(|t| TargetChange {
            target: t.target.clone(),
            state: match (error, t.state) {
                (false, _) => TargetState::Reused,
                (true, TargetState::Building) => TargetState::Failed,
                (true, _) => TargetState::Skipped,
            },
        })
        .collect();
    apply_targets(targets, &rest, time);
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Activity {
    pub id: usize,
    pub tool: String,
    pub started: u64,
    pub finished: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// What the command's script says it does: [`about`] of its module docstring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Whether the script's whole module docstring asks the user a question ([`asks`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks: bool,
    pub arguments: Value,
    pub result: Option<Value>,
    pub error: bool,
    pub presentation: Presentation,
    /// The targets a build or analysis resolved, in the order it named them, with their states.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<TargetProgress>,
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
    /// The whole resolved request of a render a page is to draw, placements included, which
    /// the page reads from `render-models/<id>.request.json`. It stays in memory: neither the
    /// session's record nor a published state holds it.
    #[serde(skip)]
    pub draw_request: Option<Value>,
}

/// What the session records and pages show of a command's result: all but the fields only
/// `golf render` and the page drawing it read, the cameras of a page's capture, the drawn parts'
/// keys and the placements and instance counts of a render's parts.
fn public_result(value: &Value) -> Value {
    let mut value = value.clone();
    if let Some(result) = value.as_object_mut() {
        result.remove("capture");
        result.remove("scene_parts");
    }
    if let Some(request) = value
        .get_mut("resolved_render")
        .and_then(Value::as_object_mut)
    {
        request.remove("occurrences");
        request.remove("owner_counts");
    }
    value
}

/// What `live.jsonl` keeps: the commands, oldest first, the posts, and the latest `part_diff`
/// records and `part_diff_done` state of each target's latest run.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    exploration: Vec<Value>,
    activities: Vec<Activity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    posts: Vec<Value>,
    /// Legacy field kept only to deserialize pre-PR-3 checkpoints; never written back.
    #[serde(rename = "part_changes", default, skip_serializing)]
    _part_changes: Vec<Value>,
    /// Each one's data, as [`progress::keep_part_diffs`] keeps them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    part_diffs: Vec<Value>,
    /// Latest `part_diff_done` record of each target's latest run (excluding `cut: true`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    part_diffs_done: Vec<Value>,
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
    pose: Option<Value>,
    pose_sequence: u64,
    exploration: Vec<Value>,
    /// The commands, oldest first; each one's id is its index.
    activities: Vec<Activity>,
    posts: Vec<Value>,
    enabled: bool,
    /// When a page that is not headless last said it is open.
    ready: Option<Instant>,
    /// The pages open within [`VIEWER_LEASE`], by the name each sends with its readiness.
    pages: BTreeMap<String, Seen>,
    displayed_models: Option<BTreeMap<String, String>>,
    renderer_stage: Option<crate::renderer_stage::RendererStage>,
    renderer_revision: u64,
    renderer_delivered: BTreeMap<(String, String), u64>,
    /// The renders waiting for the page's capture, by activity.
    awaited: std::collections::BTreeSet<usize>,
    /// The captures that came for them.
    captures: BTreeMap<usize, Capture>,
    /// The page server `golf live` runs, where the agent is woken rather than waiting.
    wake: Option<wake::Wake>,
    /// golf's own headless browser.
    browser: HeadlessBrowser,
    selection: Option<Value>,
    selection_at: u64,
    selection_revision: u64,
    selection_delivered: BTreeMap<(String, String), u64>,
    /// The placed parts each build or analysis sent, by activity.
    streamed: BTreeMap<usize, Streamed>,
    /// The latest `model_state` record of each saved model that is not current.
    model_states: BTreeMap<String, Value>,
    /// The targets whose last build, recorded here, failed or was not valid.
    model_problems: BTreeMap<String, models::Problem>,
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
    /// Where the images' tiles are and the cameras that drew them, where the page's Cinema JS
    /// says, as it sent it (`render::pick_meta::Drawn`).
    capture: Option<Value>,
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
    /// The address the user's browser uses, where a forwarder passes it on to `endpoint`.
    public_url: Mutex<Option<public_url::PublicUrl>>,
    pub(super) generation: String,
    explorers: Mutex<Vec<explore::Explorer>>,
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
    /// The comparisons of the parts builds change with the saved models before them.
    pub(crate) diffs: Arc<part_diff::Diffs>,
    /// The data of the `part_diff` records and done state the log keeps, as
    /// [`progress::keep_part_diffs`] keeps them. Locked after the state and the log.
    pub(super) part_diffs: Mutex<Vec<Value>>,
    pub(super) part_diffs_done: Mutex<Vec<Value>>,
    /// Wakes the thread that watches the saved models' files, while it runs.
    models_wake: Mutex<Option<std::sync::mpsc::Sender<models::Wake>>>,
}

pub(crate) struct RuntimeAssets {
    pub folder: std::path::PathBuf,
}

/// The page's own files beside `stage.html`, which every copy of the page ships with the runtime:
/// `golf page prepare` and the ChatGPT Site install.
pub(crate) const PAGE_FILES: [&str; 7] = [
    "selection.js",
    "render-capture.js",
    "camera-move.js",
    "live-scan.js",
    "follow.js",
    "history.js",
    "model-state.js",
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
    let activities = saved
        .as_ref()
        .map_or_else(Vec::new, |s| s.activities.clone());
    let posts = saved.as_ref().map_or_else(Vec::new, |s| s.posts.clone());
    let exploration = saved
        .as_ref()
        .map_or_else(Vec::new, |s| s.exploration.clone());
    let part_diffs = saved
        .as_ref()
        .map_or_else(Vec::new, |s| s.part_diffs.clone());
    let part_diffs_done = saved.map_or_else(Vec::new, |s| s.part_diffs_done);
    Ok(json!({
        "activities": activities,
        "exploration": exploration,
        "posts": posts,
        "part_diffs": part_diffs,
        "part_diffs_done": part_diffs_done,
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
        let diffs = Arc::new(part_diff::Diffs::new(project.clone()));
        Self::with_diffs(project, diffs)
    }

    /// A page server whose parts are compared by `diffs`.
    pub(crate) fn with_diffs(project: Project, diffs: Arc<part_diff::Diffs>) -> Arc<Self> {
        Arc::new(Self {
            diffs,
            part_diffs: Mutex::new(Vec::new()),
            part_diffs_done: Mutex::new(Vec::new()),
            project,
            state: Mutex::new(State::default()),
            log: Mutex::new(progress::Log::default()),
            changed: Condvar::new(),
            endpoint: Mutex::new(None),
            public_url: Mutex::new(None),
            generation: http::random_hex(16),
            explorers: Mutex::default(),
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
            models_wake: Mutex::new(None),
        })
    }

    #[cfg(test)]
    pub(crate) fn stop_for_test(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.changed.notify_all();
        self.diffs.stop();
        self.diffs.wait(part_diff::STOP_WAIT);
    }

    /// Connects this server's comparison runner so completed comparisons record `part_diff` and
    /// `part_diff_done` events on the log.
    pub(crate) fn compare_parts(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        self.diffs.connect(Arc::new(move |event| {
            let Some(live) = me.upgrade() else {
                return;
            };
            match event {
                part_diff::DiffEvent::Record { run, target, data } => {
                    if let Err(error) = live.part_diff(run, &target, data) {
                        eprintln!("golf live: recording a part's diff: {error}");
                    }
                }
                part_diff::DiffEvent::Done {
                    run,
                    target,
                    fingerprint,
                    cut,
                } => {
                    if let Err(error) = live.part_diff_done(run, &target, &fingerprint, cut) {
                        eprintln!("golf live: recording a part diff done: {error}");
                    }
                }
            }
        }));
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

    fn saved(state: &State, part_diffs: Vec<Value>, part_diffs_done: Vec<Value>) -> Saved {
        Saved {
            activities: state.activities.clone(),
            exploration: state.exploration.clone(),
            posts: state.posts.clone(),
            _part_changes: Vec::new(),
            part_diffs,
            part_diffs_done,
            progress_id: None,
        }
    }

    fn save_events(
        &self,
        previous: &State,
        state: &State,
        events: Vec<(&'static str, Value)>,
    ) -> io::Result<()> {
        fs::create_dir_all(self.project.out())?;
        let path = self.project.out().join("live.jsonl");
        let mut log = calls::lock(&self.log);
        let mut part_diffs = calls::lock(&self.part_diffs);
        let mut part_diffs_done = calls::lock(&self.part_diffs_done);
        if log.id() == 0 {
            log.checkpoint(
                &path,
                Self::saved(previous, part_diffs.clone(), part_diffs_done.clone()),
            )?;
        }
        let mut next_diffs = part_diffs.clone();
        let mut next_done = part_diffs_done.clone();
        for (kind, data) in &events {
            progress::keep_part_diffs(&mut next_diffs, &mut next_done, kind, data);
        }
        log.append(
            &path,
            events,
            Self::saved(state, next_diffs.clone(), next_done.clone()),
        )?;
        *part_diffs = next_diffs;
        *part_diffs_done = next_done;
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

    fn publish_phase(&self, entry: usize, phase: &str) {
        let mut state = self.state();
        let Some(item) = state.activities.get(entry) else {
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
        state.activities[entry].phase = Some(phase.clone());
        if let Err(error) = self.save_events(
            &previous,
            &state,
            vec![("activity_phase", json!({"activity":entry,"phase":phase}))],
        ) {
            state.activities[entry].phase = previous.activities[entry].phase.clone();
            eprintln!("golf live: recording phase: {error}");
        }
    }

    /// Records the targets of a build or analysis, run in its own process, that changed state,
    /// whether or not a page watches, on the activity: the history lists them after a reload too.
    /// The record, `activity_targets`, gives only the targets that changed.
    fn publish_targets(&self, entry: usize, changes: &[TargetChange]) {
        let mut state = self.state();
        let previous = state.clone();
        let Some(item) = state
            .activities
            .get_mut(entry)
            .filter(|item| item.finished.is_none())
        else {
            return;
        };
        let changed = apply_targets(&mut item.targets, changes, now());
        if changed.is_empty() {
            return;
        }
        let targets: Vec<_> = changed.iter().map(|&index| &item.targets[index]).collect();
        let event = (
            "activity_targets",
            json!({"activity":entry,"targets":targets}),
        );
        if let Err(error) = self.save_events(&previous, &state, vec![event]) {
            state.activities[entry].targets = previous.activities[entry].targets.clone();
            eprintln!("golf live: recording targets: {error}");
        }
        drop(state);
        for change in changes {
            if matches!(
                change.state,
                TargetState::Building | TargetState::Built | TargetState::Failed
            ) {
                self.cancel_older_diffs(&change.target, entry);
            }
        }
    }

    /// Records a part that a build or analysis, run in its own process, placed while a page
    /// watched. Its transfer must be in the parts folder already.
    fn part_shown(&self, shown: PartShown) -> io::Result<()> {
        let too_long = |text: &str| text.len() > MAX_PART_NAME;
        if too_long(&shown.target)
            || too_long(&shown.part)
            || shown.replaces.as_deref().is_some_and(too_long)
            || shown.input.as_deref().is_some_and(too_long)
        {
            return Err(invalid(format!(
                "a part's target, path, input and replaced path have at most {MAX_PART_NAME} bytes"
            )));
        }
        match (&shown.blob, &shown.skipped) {
            (Some(blob), None) => {
                let stored = crate::page::valid_sha(blob)
                    .then(|| fs::metadata(self.project.out().join(PARTS).join(blob)).ok())
                    .flatten();
                if !stored.is_some_and(|meta| meta.is_file() && meta.len() == shown.bytes) {
                    return Err(invalid(
                        "the part's transfer is not in the live page's parts folder",
                    ));
                }
            }
            (None, Some(skipped)) if skipped == "too large" => {}
            _ => return Err(invalid("a part has a blob, or is skipped as too large")),
        }
        let mut data = json!({"target": shown.target, "part": shown.part, "index": shown.index,
            "bytes": shown.bytes, "location": shown.location});
        if let Some(replaces) = &shown.replaces {
            data["replaces"] = json!(replaces);
        }
        if let Some(input) = &shown.input {
            data["input"] = json!(input);
        }
        match (&shown.blob, shown.skipped) {
            (Some(blob), _) => data["blob"] = json!(blob),
            (_, skipped) => data["skipped"] = json!(skipped),
        }
        let entry = shown.entry;
        self.record_streamed(entry, "part_shown", data, |state, record| {
            let streamed = state.streamed.entry(entry).or_default();
            if streamed.parts >= MAX_PARTS {
                return Err(invalid(format!(
                    "a build or analysis sends at most {MAX_PARTS} parts"
                )));
            }
            streamed.parts += 1;
            streamed.blobs.extend(shown.blob);
            streamed.shown.retain(|earlier| {
                earlier["part"] != record["part"]
                    && record
                        .get("replaces")
                        .is_none_or(|replaces| earlier["part"] != *replaces)
            });
            streamed.shown.push(record.clone());
            Ok(())
        })?;
        Ok(())
    }

    /// The newest build or analysis activity id that is building, built or failed `target`.
    pub(super) fn latest_building_activity(activities: &[Activity], target: &str) -> Option<usize> {
        activities
            .iter()
            .rev()
            .filter(|a| matches!(a.tool.as_str(), "build" | "analyse"))
            .find(|a| {
                a.targets.iter().any(|t| {
                    t.target == target
                        && matches!(
                            t.state,
                            TargetState::Building | TargetState::Built | TargetState::Failed
                        )
                }) || a.result.as_ref().and_then(|r| r["artifact"].as_str()) == Some(target)
            })
            .map(|a| a.id)
    }

    /// Cancels pending comparison jobs for `target` from activities older than `newer_run`.
    pub(super) fn cancel_older_diffs(&self, target: &str, newer_run: usize) {
        self.diffs.cancel_target(target, newer_run);
    }

    /// Records what a part of run `run` (its activity id) changed, as `part_diff` found. A record
    /// from an activity older than the target's latest building activity is refused. A change the
    /// record cannot hold is recorded as `failed` keeping `target`, `fingerprint` and valid `uses`.
    pub(crate) fn part_diff(&self, run: usize, target: &str, mut data: Value) -> io::Result<()> {
        if let Err(error) = check_part_diff(target, &data) {
            let reason = part_diff::cut(
                format!("the change does not fit its record: {error}"),
                MAX_REASON,
            );
            let mut failed = json!({
                "fingerprint": data["fingerprint"],
                "change": "failed",
                "reason": reason,
            });
            if let Some(uses) = data.get("uses").filter(|uses| valid_uses(uses)) {
                failed["uses"] = uses.clone();
            }
            if let Some(name) = data["name"]
                .as_str()
                .filter(|name| !name.is_empty() && name.len() <= MAX_PART_NAME)
            {
                failed["name"] = json!(name);
            }
            data = failed;
            check_part_diff(target, &data)?;
        }
        let mut state = self.state();
        let item = state
            .activities
            .get(run)
            .ok_or_else(|| invalid("the page has no such command"))?;
        if !matches!(item.tool.as_str(), "build" | "analyse") {
            return Err(invalid("only builds and analyses change parts"));
        }
        if Self::latest_building_activity(&state.activities, target) > Some(run) {
            return Err(invalid("a newer run builds this target"));
        }
        data["activity"] = json!(run);
        data["target"] = json!(target);
        let state = &mut *state;
        self.save_events(state, state, vec![("part_diff", data)])
    }

    /// Records that comparisons for `target` in run `run` ended. When `cut` is true, or a newer
    /// run already builds `target`, `cut: true` is recorded and never kept as done state.
    pub(crate) fn part_diff_done(
        &self,
        run: usize,
        target: &str,
        fingerprint: &str,
        mut cut: bool,
    ) -> io::Result<()> {
        check_part_diff_done(target, fingerprint)?;
        let mut state = self.state();
        let item = state
            .activities
            .get(run)
            .ok_or_else(|| invalid("the page has no such command"))?;
        if !matches!(item.tool.as_str(), "build" | "analyse") {
            return Err(invalid("only builds and analyses change parts"));
        }
        if Self::latest_building_activity(&state.activities, target) > Some(run) {
            cut = true;
        }
        let data = json!({
            "activity": run,
            "target": target,
            "fingerprint": fingerprint,
            "cut": cut,
        });
        let state = &mut *state;
        self.save_events(state, state, vec![("part_diff_done", data)])
    }

    /// Records pre-computed headless `part_diff` and `part_diff_done` events for `run`.
    pub(crate) fn record_diff_events(
        &self,
        run: usize,
        events: Vec<(String, Value)>,
    ) -> io::Result<()> {
        for (kind, mut data) in events {
            match kind.as_str() {
                "part_diff" => {
                    let Some(target) = data
                        .as_object_mut()
                        .and_then(|o| o.remove("target"))
                        .and_then(|v| v.as_str().map(str::to_owned))
                    else {
                        continue;
                    };
                    if let Some(o) = data.as_object_mut() {
                        o.remove("activity");
                    }
                    let _ = self.part_diff(run, &target, data);
                }
                "part_diff_done" => {
                    let (Some(target), Some(fingerprint), Some(cut)) = (
                        data["target"].as_str(),
                        data["fingerprint"].as_str(),
                        data["cut"].as_bool(),
                    ) else {
                        continue;
                    };
                    let _ = self.part_diff_done(run, target, fingerprint, cut);
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Records a geometry query that a build or analysis, run in its own process, made while a
    /// page watched.
    fn query(&self, query: Query) -> io::Result<()> {
        if query.target.len() > MAX_PART_NAME
            || query
                .part
                .as_ref()
                .is_some_and(|part| part.len() > MAX_PART_NAME)
            || query.line.len() > MAX_PART_NAME
        {
            return Err(invalid(format!(
                "a query's target, part and line have at most {MAX_PART_NAME} bytes"
            )));
        }
        if query.call.is_empty() || query.call.len() > MAX_QUERY_CALL {
            return Err(invalid(format!(
                "a query's call has 1 to {MAX_QUERY_CALL} bytes"
            )));
        }
        if query.faces.len() > MAX_QUERY_FACES
            || query
                .faces
                .iter()
                .any(|face| face.is_empty() || face.len() > MAX_FACE_ID)
        {
            return Err(invalid(format!(
                "a query has at most {MAX_QUERY_FACES} faces, each id of 1 to {MAX_FACE_ID} bytes"
            )));
        }
        let data = json!({"target": query.target, "part": query.part, "faces": query.faces,
            "call": query.call, "line": query.line, "index": query.index});
        self.record_streamed(query.entry, "query", data, |state, _| {
            state.streamed.entry(query.entry).or_default().queries += 1;
            Ok(())
        })
    }

    /// Removes the placed parts' transfers that only finished builds and analyses sent, and those
    /// no build of this page server sent that are older than [`ORPHAN_PART_AGE`].
    fn remove_finished_parts(&self) {
        let (finished, kept) = {
            let mut state = self.state();
            let done = |state: &State, entry: usize| {
                state
                    .activities
                    .get(entry)
                    .is_none_or(|item| item.finished.is_some())
            };
            let ended = state
                .streamed
                .keys()
                .copied()
                .filter(|&entry| done(&state, entry))
                .collect::<Vec<_>>();
            let finished = ended
                .iter()
                .filter_map(|entry| state.streamed.remove(entry))
                .flat_map(|streamed| streamed.blobs)
                .collect::<std::collections::BTreeSet<_>>();
            let kept = state
                .streamed
                .values()
                .flat_map(|streamed| streamed.blobs.iter().cloned())
                .collect::<std::collections::BTreeSet<_>>();
            (finished, kept)
        };
        let folder = self.project.out().join(PARTS);
        let Ok(entries) = fs::read_dir(&folder) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if kept.contains(&name) {
                continue;
            }
            let orphan = || {
                entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age > ORPHAN_PART_AGE)
            };
            if (finished.contains(&name) || orphan())
                && let Err(error) = fs::remove_file(entry.path())
            {
                eprintln!("golf live: could not remove the placed part {name}: {error}");
            }
        }
    }

    /// Records `data`, with the activity id of `entry` added, as a record of `kind` that a build
    /// or analysis run in its own process sends while it runs. One that arrives after its command
    /// finished is not recorded.
    fn record_streamed(
        &self,
        entry: usize,
        kind: &'static str,
        mut data: Value,
        count: impl FnOnce(&mut State, &Value) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut state = self.state();
        let item = state
            .activities
            .get(entry)
            .ok_or_else(|| invalid("the page has no such command"))?;
        if !matches!(item.tool.as_str(), "build" | "analyse") {
            return Err(invalid(
                "only builds and analyses send parts and queries while they run",
            ));
        }
        if item.finished.is_some() {
            return Ok(());
        }
        data["activity"] = json!(item.id);
        count(&mut state, &data)?;
        self.save_events(&state, &state, vec![(kind, data)])
    }

    /// Records a `model_state` record for each saved model in `next` (each model's record, as
    /// [`models::Watch::states`] gives them) whose state changed, and keeps the latest of each that
    /// is not current. A model that is gone gets a current record.
    fn publish_model_states(&self, next: BTreeMap<String, Value>) {
        let mut state = self.state();
        let mut events = Vec::new();
        let mut kept = BTreeMap::new();
        for (model, record) in next {
            let current = record["state"] == "current";
            let changed = match state.model_states.get(&model) {
                Some(before) => *before != record,
                None => !current,
            };
            if changed {
                events.push(("model_state", record.clone()));
            }
            if !current {
                kept.insert(model, record);
            }
        }
        for model in state.model_states.keys() {
            if !kept.contains_key(model) && !events.iter().any(|(_, r)| r["model"] == **model) {
                events.push((
                    "model_state",
                    json!({"model": model, "state": "current", "fingerprint": null}),
                ));
            }
        }
        if events.is_empty() {
            return;
        }
        state.model_states = kept;
        if let Err(error) = self.save_events(&state, &state, events) {
            eprintln!("golf live: recording model states: {error}");
        }
    }

    /// The `model_state` records kept: the latest of each saved model that is not current.
    #[cfg(test)]
    pub(crate) fn model_states(&self) -> Vec<Value> {
        self.state().model_states.values().cloned().collect()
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

    /// Starts the live page and gives its URL on 127.0.0.1.
    pub fn open_page(self: &Arc<Self>) -> io::Result<Option<String>> {
        self.start()
    }

    pub(crate) fn public_url(&self) -> Option<public_url::PublicUrl> {
        self.public_url
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Makes the page server also take browser requests for `url`, and publishes it with the
    /// routes once the server runs.
    pub(crate) fn set_public_url(&self, url: public_url::PublicUrl) -> io::Result<()> {
        *self.public_url.lock().unwrap_or_else(|e| e.into_inner()) = Some(url.clone());
        http::publish_public_url(&self.project.out(), &self.generation, url)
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
            "stage.html",
            "stage.js",
            "components/viewer.js",
            "components/selection.js",
            "components/revisions.js",
            "components/assembly-comparison.js",
        ]
        .iter()
        .all(|name| folder.join(name).is_file())
        {
            Ok(folder)
        } else {
            Err(invalid(
                "the live page's files are missing: install golf-live's wheel, or set GOLF_LIVE_ASSETS to a folder with stage.html and its viewer assets",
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
                        saved
                            .clone()
                            .unwrap_or_else(|| Self::saved(&state, Vec::new(), Vec::new())),
                    )?;
                    if let Some(notice) = &log.notice {
                        eprintln!("golf live: {notice}");
                    }
                }
                *calls::lock(&self.log) = log;
                if let Some(saved) = saved {
                    state.activities = saved.activities;
                    state.exploration = saved.exploration;
                    state.posts = saved.posts;
                    *calls::lock(&self.part_diffs) = saved.part_diffs;
                    *calls::lock(&self.part_diffs_done) = saved.part_diffs_done;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        state.enabled = true;
        Ok(())
    }

    pub(crate) fn start_with_assets(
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
            for activity in state.activities.iter_mut().filter(|a| a.finished.is_none()) {
                if headless::active(&self.project, activity.id)? {
                    continue;
                }
                let finished = now();
                activity.finished = Some(finished);
                activity.phase = None;
                activity.error = true;
                let result = json!({"error":{"kind":"interrupted","message":"Session ended before this action finished."}});
                finish_targets(&mut activity.targets, &result, true, finished);
                activity.result = Some(result);
                events.push(progress::activity("activity_finished", activity));
            }
            if !events.is_empty()
                && let Err(error) = self.save_events(&previous, &state, events)
            {
                eprintln!("golf live: recording interrupted work: {error}");
            }
        }
        // A new log starts with its checkpoint before a page opens. A page reads the log's id when
        // it opens and streams the records after it; a checkpoint the first record wrote would take
        // an id the page never gets, and the stream would start again from a snapshot, without the
        // record's change: the first render would not play.
        {
            let mut log = calls::lock(&self.log);
            if log.id() == 0 {
                fs::create_dir_all(self.project.out())?;
                let part_diffs = calls::lock(&self.part_diffs).clone();
                let part_diffs_done = calls::lock(&self.part_diffs_done).clone();
                log.checkpoint(
                    &self.project.out().join("live.jsonl"),
                    Self::saved(&state, part_diffs, part_diffs_done),
                )?;
            }
        }
        let url = http::start_locked(self.clone(), assets.clone(), page_error, lock)?;
        *self.assets.lock().unwrap_or_else(|e| e.into_inner()) = assets;
        state.enabled = true;
        let watching = self.clone();
        std::thread::Builder::new()
            .name("golf-live-models".into())
            .spawn(move || models::watch(watching, true))?;
        *endpoint = url.clone();
        Ok(url)
    }

    /// The latest `part_shown` record of each part that the running builds and analyses showed,
    /// with its activity. Finished commands give none.
    #[cfg(test)]
    pub(crate) fn parts_shown(&self) -> Vec<Value> {
        self.state().parts_shown()
    }

    pub fn snapshot(&self) -> Value {
        self.snapshot_with(false)
    }

    /// The snapshot a page reads, with `parts_shown`: the latest record of each part the running
    /// builds and analyses showed, so a page opened during a build shows the parts made so far.
    /// Both come from one look at the state, so the parts belong to the runs the snapshot gives
    /// as running.
    pub(crate) fn page_snapshot(&self) -> Value {
        self.snapshot_with(true)
    }

    fn snapshot_with(&self, parts: bool) -> Value {
        let endpoint = self
            .endpoint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let public = endpoint.as_ref().and(self.public_url());
        let url = public.as_ref().map_or_else(
            || endpoint.clone(),
            |public| Some(public.as_str().to_owned()),
        );
        let state = self.state();
        let mut snapshot = json!({"project":self.project.root,"generation":self.generation,"url":url,
            "local_url":endpoint,"public_url":public,"viewer_connected":state.connected(),"activities":state.activities,"posts":state.posts,"exploration":state.exploration,
            "last_displayed_models":state.displayed_models,
            "renderer_stage":state.renderer_stage,
            "agent":state.wake.as_ref().map(wake::Wake::snapshot),
            "progress_id":calls::lock(&self.log).id(),
            "progress_warning":calls::lock(&self.log).notice});
        if parts {
            snapshot["parts_shown"] = json!(state.parts_shown());
            snapshot["model_states"] = json!(state.model_states.values().collect::<Vec<_>>());
            snapshot["part_diffs"] = json!(*calls::lock(&self.part_diffs));
            snapshot["part_diffs_done"] = json!(*calls::lock(&self.part_diffs_done));
        }
        snapshot
    }

    /// Records a command's start; `about` is the module docstring of the script it runs.
    pub fn before(
        &self,
        tool: &str,
        arguments: &Value,
        about: Option<&str>,
    ) -> io::Result<Option<usize>> {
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
        self.remove_finished_parts();
        let state = self.state();
        if !state.enabled {
            return Ok(None);
        }
        self.record_command(state, tool, arguments, about).map(Some)
    }

    pub fn after(&self, entry: Option<usize>, outcome: &mut Outcome, cancel: &AtomicBool) {
        let Some(entry) = entry else {
            return;
        };
        let mut state = self.state();
        let previous = state.clone();
        let finished = now();
        let item = &mut state.activities[entry];
        item.finished = Some(finished);
        item.phase = None;
        item.error = outcome.error;
        if matches!(item.tool.as_str(), "build" | "analyse") {
            finish_targets(&mut item.targets, &outcome.value, item.error, finished);
        }
        item.presentation = automatic(&item.tool, &item.arguments, &outcome.value);
        item.result = Some(public_result(&outcome.value));
        item.draw_request = outcome.value.get("resolved_render").cloned();
        let problems = models::run_problems(item);
        if !problems.is_empty() {
            for (target, problem) in problems {
                match problem {
                    Some(problem)
                        if state.model_problems.len() < models::MAX_MODELS
                            || state.model_problems.contains_key(&target) =>
                    {
                        state.model_problems.insert(target, problem);
                    }
                    Some(_) => {}
                    None => {
                        state.model_problems.remove(&target);
                    }
                }
            }
            if let Some(wake) = calls::lock(&self.models_wake).as_ref() {
                let _ = wake.send(models::Wake::Recheck);
            }
        }
        let item = &mut state.activities[entry];
        // The page's history counts the parts and queries a run sent, after a reload too.
        if let (Some(streamed), Some(result)) = (
            previous.streamed.get(&entry),
            item.result.as_mut().and_then(Value::as_object_mut),
        ) {
            result.insert(
                "streamed".to_owned(),
                json!({"parts": streamed.shown.len(), "queries": streamed.queries}),
            );
        }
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
        state.activities[entry].awaits_capture = capture;
        if !capture {
            state.activities[entry].draw_request = None;
        }
        let item = &state.activities[entry];
        let mut events = vec![progress::activity("activity_finished", item)];
        // A comparison's result is the source report unchanged: nothing more is recorded of it.
        if item.tool != "compare_assemblies" {
            events.extend(progress::outcome_events(item));
        }
        if let Err(e) = self.save_events(&previous, &state, events) {
            outcome.value["live_warning"] = json!(e.to_string());
        }
        if capture {
            let drawn = std::mem::take(&mut outcome.images);
            let drawn_value = outcome.value.clone();
            state.awaited.insert(entry);
            let (state_after, page, skipped) = self.await_capture(state, entry, cancel);
            state = state_after;
            // A capture that comes later is for no one.
            state.awaited.remove(&entry);
            state.captures.remove(&entry);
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
                    if let Some(capture) = page.capture {
                        outcome.value["capture"] = capture;
                    }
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
            let item = &mut state.activities[entry];
            item.error = outcome.error;
            item.result = Some(public_result(&outcome.value));
            item.draw_request = None;
            item.awaits_capture = false;
            item.headless_capture = false;
            if let Err(e) = self.save_events(
                &previous,
                &state,
                vec![progress::activity(
                    "activity_updated",
                    &state.activities[entry],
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
        key: usize,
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
        state.activities[key].headless_capture = true;
        if let Err(error) = self.save_events(
            &previous,
            &state,
            vec![progress::activity(
                "activity_updated",
                &state.activities[key],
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

    /// The transfer file of the saved model that render `name` (`<activity>`) drew, while that
    /// render waits for the page's capture.
    /// The whole resolved request of render `name`, `<activity>.request.json`, while a page is
    /// to draw it.
    fn render_request(&self, name: &str) -> io::Result<Vec<u8>> {
        let unknown =
            || io::Error::new(io::ErrorKind::NotFound, "no render waits for this request");
        let key: usize = name
            .strip_suffix(".request.json")
            .and_then(|activity| activity.parse().ok())
            .ok_or_else(unknown)?;
        let state = self.state();
        let request = state
            .awaited
            .contains(&key)
            .then(|| state.activities.get(key)?.draw_request.as_ref())
            .flatten()
            .ok_or_else(unknown)?;
        Ok(serde_json::to_vec(request)?)
    }

    fn render_model(&self, name: &str) -> io::Result<Vec<u8>> {
        let unknown = || io::Error::new(io::ErrorKind::NotFound, "no render waits for this model");
        let key: usize = name
            .strip_suffix(".golf-transfer")
            .and_then(|activity| activity.parse().ok())
            .ok_or_else(unknown)?;
        let (artifact, fingerprint) = {
            let state = self.state();
            let result = state
                .awaited
                .contains(&key)
                .then(|| state.activities.get(key)?.result.as_ref())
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
            Some("capture") => {
                let activity = value["activity"]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| invalid("activity required"))?;
                let item = state
                    .activities
                    .get(activity)
                    .filter(|a| a.tool == "render" && a.finished.is_some() && !a.error)
                    .ok_or_else(|| invalid("unknown completed render"))?;
                // Only the render that waits for it takes a capture, and only the first images: a
                // late one is not read, so it cannot change images a reply already gave.
                let key = activity;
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
                // `golf render` reads it: a layout it cannot read sends the render to a one-off
                // browser, whose Cinema JS is this golf's own.
                let layout = value
                    .get("capture")
                    .filter(|layout| !layout.is_null())
                    .cloned();
                let folder = self.project.out().join("live-captures");
                if !data.is_empty() {
                    fs::create_dir_all(&folder)?;
                }
                let images = data
                    .into_iter()
                    .enumerate()
                    .map(|(index, bytes)| {
                        let path = folder.join(format!("{activity}-{index}.png"));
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
                            capture: layout,
                        })
                    }
                }
            }
            Some("drawing") => {
                let key = value["activity"]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok());
                let page = value["page"].as_str().unwrap_or_default();
                if page.len() > MAX_PAGE_NAME {
                    return Err(invalid("a page name has at most 64 bytes"));
                }
                // Only a render that waits for a page takes its word.
                if let Some(activity) = key
                    && state.awaited.contains(&activity)
                {
                    let capture = state.captures.entry(activity).or_default();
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
    /// The latest `part_shown` record of each part that the running builds and analyses showed,
    /// with its activity. Finished commands give none.
    fn parts_shown(&self) -> Vec<Value> {
        self.streamed
            .iter()
            .filter(|&(&activity, _)| {
                self.activities
                    .get(activity)
                    .is_some_and(|item| item.finished.is_none())
            })
            .flat_map(|(_, streamed)| streamed.shown.iter().cloned())
            .collect()
    }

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
            .filter_map(|v| v["debug_record"].as_str())
            .map(str::to_owned)
            .collect();
        // Entities are named by stable id; pages draw them by record.
        for edge in result["entities"]["edges"].as_array().into_iter().flatten() {
            p.faces.extend(
                edge["debug_face_records"]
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
                .map(|(index, plane)| ActiveSection {
                    name: format!("render-{}", index + 1),
                    plane,
                    union: true,
                    ghost: resolved["section_ghost"] == true,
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
    }
    if tool == "contacts"
        && let Some(between) = args["between"].as_array()
    {
        // A side given as selections names its part only in the result.
        p.parts = match result["parts"].as_array() {
            Some(parts) => parts
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            None => between
                .iter()
                .filter_map(|v| v["part"].as_str())
                .map(str::to_owned)
                .collect(),
        };
    }
    let mut seen = std::collections::HashSet::new();
    p.faces.retain(|face| seen.insert(face.clone()));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_keeps_the_first_paragraph_to_two_lines_and_200_characters() {
        assert_eq!(
            about("  Builds a bracket.  "),
            Some("Builds a bracket.".to_owned())
        );
        assert_eq!(
            about("Summary.\n\nDetails that the page leaves out."),
            Some("Summary.".to_owned())
        );
        assert_eq!(
            about("One.\n    Two.\nThree."),
            Some("One.\nTwo.".to_owned())
        );
        assert_eq!(about(" \n\t "), None);
        let exact = "é".repeat(MAX_ABOUT_CHARS);
        assert_eq!(about(&exact), Some(exact.clone()));
        let long = format!("{} {}", "word".repeat(49), "é".repeat(50));
        let cut = about(&long).expect("a long docstring is cut");
        assert_eq!(cut, format!("{} {}…", "word".repeat(49), "é".repeat(2)));
        assert_eq!(cut.chars().count(), MAX_ABOUT_CHARS);
        assert_eq!(about(&cut), Some(cut));
    }

    #[test]
    fn a_docstring_asks_when_its_whole_text_ends_with_a_question_mark() {
        assert!(asks("Is the hole wide enough?\n"));
        let long = format!(
            "{}\n\nShould the plate be 8 mm thick?",
            "Context. ".repeat(40)
        );
        assert!(asks(&long), "the question past the kept text still counts");
        assert!(!about(&long).expect("kept text").ends_with('?'));
        assert!(!asks("Builds a plate."));
        assert!(!asks("Is it? Builds a plate."));
    }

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
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.folder).expect("remove test project");
        }
    }

    #[test]
    fn selection_sections_require_unique_names_unit_planes_and_exact_fields() {
        let section = json!({"name":"user","plane":[0,0,1,12],"by":"user","on":false});
        let mut record = json!({"format":6,"generation":"g","version":null,"at":1,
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
        let mut record = json!({"format":6,"generation":"g","version":null,"at":1,
            "groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,
            "sections":sections,"omitted":0,"unsupported":0});
        assert!(valid_selection(&record), "eight sections fit");
        record["sections"]
            .as_array_mut()
            .expect("sections array")
            .push(json!({"name":"ninth","plane":[0,0,1,9],"by":"agent","on":true}));
        assert!(!valid_selection(&record), "at most eight sections");
        record["sections"] = json!(sections);
        record["groups"] = json!([{"colour":"orange","references":[],"entities":[{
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
        let mut record = json!({"format":6,"generation":"g","version":null,"at":1,"sections":[],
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
        let mut record = json!({"format":6,"generation":"g","version":null,"at":1,"sections":[],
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
        let mut record = json!({"format":6,"generation":"g","version":null,"at":1,"sections":[],
            "groups":[{"colour":"orange","entities":[{"artifact":"stand",
                "fingerprint":"a".repeat(64),"occurrence":"/plate","part":"plate",
                "ids":ids}],"references":[]}],
            "tree":{"selected":null,"hidden":[]},"revisions":null,"omitted":0,"unsupported":0});
        assert!(valid_selection(&record), "4096 faces in one set fit");
        record["format"] = json!(4);
        assert!(!valid_selection(&record), "older format refused");
        record["format"] = json!(6);
        record["groups"][0]["entities"][0]["ids"]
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
        let mut record = json!({"format":6,"generation":"g","version":null,"at":1,"sections":[],
            "groups":[{"colour":"orange","entities":[],"references":[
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
        let entry = f
            .live
            .before("build", &json!({}), None)
            .expect("start build");
        let summary = json!({"artifact":"stand.model:build","fingerprint":"a".repeat(64)});
        let mut outcome = Outcome::ok(summary.clone());
        f.live.after(entry, &mut outcome, &AtomicBool::new(false));
        assert_eq!(f.live.snapshot()["activities"][0]["result"], summary);
    }

    #[test]
    fn commands_are_one_flat_list_with_their_question_mark() {
        let f = Fixture::new();
        let first = f
            .live
            .before("build", &json!({}), Some("Builds a plate."))
            .expect("start a build");
        assert_eq!(first, Some(0));
        let second = f
            .live
            .before("analyse", &json!({}), Some("Is the hole wide enough?"))
            .expect("start an analysis");
        assert_eq!(second, Some(1));
        assert_eq!(
            f.live.before("note", &json!({}), None).expect("no record"),
            None
        );
        let snapshot = f.live.snapshot();
        assert!(snapshot.get("threads").is_none());
        let activities = snapshot["activities"].as_array().expect("activities");
        assert_eq!(activities.len(), 2);
        assert_eq!(activities[0]["id"], 0);
        assert!(activities[0].get("asks").is_none());
        assert_eq!(activities[1]["asks"], true);
        let path = f.live.project.out().join("live.jsonl");
        let text = fs::read_to_string(&path).expect("read log");
        assert!(!text.contains("thread"), "{text}");
        let (saved, _) = progress::Log::replay(text.as_bytes());
        assert_eq!(saved.expect("replayed").activities.len(), 2);
    }

    fn change(target: &str, state: TargetState) -> TargetChange {
        TargetChange {
            target: target.to_owned(),
            state,
        }
    }

    fn crashed() -> Outcome {
        Outcome::from(golf_live_protocol::ErrorReply::new(
            golf_live_protocol::ErrorKind::Crashed,
            "test finish",
        ))
    }

    /// The targets of the first activity as the log on disk replays them.
    fn saved_targets(f: &Fixture) -> Vec<TargetProgress> {
        let path = f.live.project.out().join("live.jsonl");
        let (saved, _) = progress::Log::replay(&fs::read(&path).expect("read the log"));
        saved.expect("replay targets").activities[0].targets.clone()
    }

    fn states(targets: &[TargetProgress]) -> Vec<(&str, TargetState)> {
        targets
            .iter()
            .map(|t| (t.target.as_str(), t.state))
            .collect()
    }

    #[test]
    fn targets_are_saved_with_the_activity_and_a_failed_run_fails_the_one_building() {
        let fixture = Fixture::new();
        let entry = fixture
            .live
            .before("build", &json!({}), None)
            .expect("start activity")
            .expect("run activity is recorded");
        fixture.live.publish_targets(
            entry,
            &[
                change("leg", TargetState::Queued),
                change("top", TargetState::Queued),
                change("stand", TargetState::Queued),
                change("leg", TargetState::Reused),
                change("top", TargetState::Building),
            ],
        );
        let saved = saved_targets(&fixture);
        assert_eq!(
            states(&saved),
            [
                ("leg", TargetState::Reused),
                ("top", TargetState::Building),
                ("stand", TargetState::Queued)
            ]
        );
        assert!(saved[1].started.is_some() && saved[1].finished.is_none());
        // Each step records only the targets that changed.
        fixture
            .live
            .publish_targets(entry, &[change("top", TargetState::Building)]);
        fixture.live.publish_targets(
            entry,
            &[
                change("leg", TargetState::Reused),
                change("top", TargetState::Built),
            ],
        );
        let path = fixture.live.project.out().join("live.jsonl");
        let deltas: Vec<Value> = fs::read_to_string(&path)
            .expect("read log")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("record"))
            .filter(|record| record["type"] == "activity_targets")
            .map(|record| record["data"]["targets"].clone())
            .collect();
        assert_eq!(deltas.len(), 2);
        assert_eq!(deltas[1].as_array().map(Vec::len), Some(1));
        assert_eq!(deltas[1][0]["target"], "top");
        assert_eq!(deltas[1][0]["state"], "built");
        // A built target keeps its state.
        fixture
            .live
            .publish_targets(entry, &[change("top", TargetState::Building)]);
        assert_eq!(saved_targets(&fixture)[1].state, TargetState::Built);
        fixture
            .live
            .publish_targets(entry, &[change("stand", TargetState::Building)]);
        fixture
            .live
            .after(Some(entry), &mut crashed(), &AtomicBool::new(false));
        // A late change to a finished run is ignored.
        fixture
            .live
            .publish_targets(entry, &[change("stand", TargetState::Built)]);
        let saved = saved_targets(&fixture);
        assert_eq!(
            states(&saved),
            [
                ("leg", TargetState::Reused),
                ("top", TargetState::Built),
                ("stand", TargetState::Failed)
            ]
        );
        assert!(saved[2].finished.is_some());
    }

    #[test]
    fn a_failed_run_skips_the_targets_it_never_reached() {
        let fixture = Fixture::new();
        let entry = fixture
            .live
            .before("build", &json!({}), None)
            .expect("start activity")
            .expect("run activity is recorded");
        fixture.live.publish_targets(
            entry,
            &[
                change("leg", TargetState::Queued),
                change("stand", TargetState::Queued),
                change("leg", TargetState::Building),
            ],
        );
        fixture
            .live
            .after(Some(entry), &mut crashed(), &AtomicBool::new(false));
        assert_eq!(
            states(&saved_targets(&fixture)),
            [
                ("leg", TargetState::Failed),
                ("stand", TargetState::Skipped)
            ]
        );
    }

    #[test]
    fn the_results_trace_decides_the_targets_also_where_the_run_reported_none() {
        let fixture = Fixture::new();
        // A warm build reports no targets as it goes: its trace gives them.
        let warm = fixture
            .live
            .before("build", &json!({}), None)
            .expect("start a warm build")
            .expect("recorded");
        let trace = json!({"artifact":"stand","fingerprint":"f","targets":{
            "stand":{"status":"hit"},"leg":{"status":"built"},"snapshot:base":{"status":"hit"}}});
        fixture
            .live
            .after(Some(warm), &mut Outcome::ok(trace), &AtomicBool::new(false));
        let saved = saved_targets(&fixture);
        let mut warm = states(&saved);
        warm.sort_by_key(|(name, _)| *name);
        assert_eq!(
            warm,
            [("leg", TargetState::Built), ("stand", TargetState::Reused)]
        );
        // The trace overrides what the run reported, and a target it leaves out is reused.
        let entry = fixture
            .live
            .before("build", &json!({}), None)
            .expect("start a build")
            .expect("recorded");
        fixture.live.publish_targets(
            entry,
            &[
                change("stand", TargetState::Queued),
                change("leg", TargetState::Queued),
                change("top", TargetState::Building),
            ],
        );
        let trace = json!({"artifact":"stand","fingerprint":"f","targets":{
            "stand":{"status":"built"},"leg":{"status":"hit"}}});
        fixture.live.after(
            Some(entry),
            &mut Outcome::ok(trace),
            &AtomicBool::new(false),
        );
        let path = fixture.live.project.out().join("live.jsonl");
        let (saved, _) = progress::Log::replay(&fs::read(&path).expect("read the log"));
        let saved = saved.expect("replayed").activities[1].targets.clone();
        assert_eq!(
            states(&saved),
            [
                ("stand", TargetState::Built),
                ("leg", TargetState::Reused),
                ("top", TargetState::Reused)
            ]
        );
        assert!(saved.iter().all(|t| t.finished.is_some()));
    }

    #[test]
    fn a_run_records_at_most_max_targets() {
        let mut targets = Vec::new();
        let changes: Vec<_> = (0..MAX_TARGETS + 5)
            .map(|i| change(&format!("t{i}"), TargetState::Queued))
            .collect();
        assert_eq!(apply_targets(&mut targets, &changes, 1).len(), MAX_TARGETS);
        assert_eq!(targets.len(), MAX_TARGETS);
        assert!(apply_targets(&mut targets, &changes, 2).is_empty());
    }

    #[test]
    fn phases_are_bounded_deduplicated_and_ignored_after_finish() {
        let fixture = Fixture::new();
        let entry = fixture
            .live
            .before("build", &json!({}), None)
            .expect("start activity")
            .expect("run activity is recorded");
        let path = fixture.live.project.out().join("live.jsonl");
        let initial = calls::lock(&fixture.live.log).id();
        fixture.live.publish_phase(entry, &"x".repeat(200));
        fixture.live.publish_phase(entry, &"x".repeat(200));
        fixture.live.publish_phase(9, "unknown activity");
        assert_eq!(calls::lock(&fixture.live.log).id(), initial + 1);
        let (saved, _) = progress::Log::replay(&fs::read(&path).expect("read phases"));
        assert_eq!(
            saved.expect("replay active phase").activities[0].phase,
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
            saved.expect("replay finished phase").activities[0].phase,
            None
        );
    }

    #[test]
    fn a_restart_finishes_an_activity_left_running_in_the_log() {
        let fixture = Fixture::new();
        let entry = fixture
            .live
            .before("build", &json!({}), None)
            .expect("record command");
        assert_eq!(entry, Some(0));
        fixture.live.publish_targets(
            0,
            &[
                change("leg", TargetState::Building),
                change("stand", TargetState::Queued),
            ],
        );
        let path = fixture.live.project.out().join("live.jsonl");
        let (saved, _) = progress::Log::replay(&fs::read(&path).expect("read log"));
        let saved = saved.expect("replay unfinished command");
        assert_eq!(saved.activities[0].finished, None);
        let restarted = Live::new(fixture.live.project.clone());
        restarted.serve_commands();
        restarted
            .start_with_assets(Some(fixture.folder.clone()), None, &mut None)
            .expect("restart page");
        let state = restarted.state();
        assert!(state.activities[0].finished.is_some());
        assert_eq!(
            state.activities[0]
                .result
                .as_ref()
                .expect("interrupted result")["error"]["kind"],
            "interrupted"
        );
        drop(state);
        let (saved, _) = progress::Log::replay(&fs::read(&path).expect("read after restart"));
        let saved = saved.expect("replay interrupted command");
        assert!(saved.activities[0].error);
        assert_eq!(
            states(&saved.activities[0].targets),
            [
                ("leg", TargetState::Failed),
                ("stand", TargetState::Skipped)
            ]
        );
        restarted.stopped.store(true, Ordering::SeqCst);
    }

    #[test]
    fn a_page_opened_on_a_new_log_streams_its_first_record() {
        let fixture = Fixture::new();
        let live = &fixture.live;
        live.start_with_assets(Some(fixture.folder.clone()), None, &mut None)
            .expect("start page");
        // The page opens before any command: it reads the log's id, then streams what follows.
        let opened = live.snapshot()["progress_id"]
            .as_u64()
            .expect("progress id");
        assert_eq!(opened, 1, "the new log starts with its checkpoint");
        live.before("render", &json!({"views":["iso"]}), None)
            .expect("record command");
        let records = live
            .progress_after(opened)
            .expect("the page's cursor is in the stream");
        assert_eq!(records.first().map(|(id, _)| *id), Some(opened + 1));
        assert!(records[0].1.contains("\"activity_started\""));
        live.stopped.store(true, Ordering::SeqCst);
    }

    #[test]
    fn render_activity_uses_the_resolved_request_and_its_version() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready","hidden":true}))
            .expect("hidden viewer");
        let entry = f
            .live
            .before(
                "render",
                &json!({"show_features":[{"part":"plate",
            "id":"Wall(1v2)"}],"views":["top"]}),
                None,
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
        let activity = &snapshot["activities"][0];
        assert_eq!(activity["presentation"]["artifact"], "plate");
        assert_eq!(activity["presentation"]["fingerprint"], "b".repeat(64));
        assert_eq!(activity["presentation"]["frame"], json!(["plate"]));
        assert_eq!(
            activity["presentation"]["sections"],
            json!([{"name":"render-1", "plane":[0., 0., -1., 3.], "ghost":false, "union":true}])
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
            .browser(json!({"action":"capture","activity":0,"images":["bad"]}))
            .expect("a late capture is not read");
    }

    #[test]
    fn a_render_s_record_leaves_out_what_only_golf_render_and_its_page_read() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready","hidden":true}))
            .expect("hidden viewer");
        let entry = f.live.before("render", &json!({}), None).expect("render");
        let mut outcome = Outcome::ok(
            json!({"artifact":"plate","model_fingerprint":"b".repeat(64),
            "scene_parts":[{"name":"plate","key":"0".repeat(32),"style":"normal"}],
            "capture":{"recipe":1,"samples":4,"tiles":[]},
            "resolved_render":{"parts":["plate"],"views":["iso"],
                "occurrences":{"plate":{"root":"r","path":["a"]}},"owner_counts":{"plate":1}}}),
        );
        f.live.after(entry, &mut outcome, &AtomicBool::new(false));
        // `golf render` still reads them from the outcome.
        assert!(outcome.value.get("scene_parts").is_some());
        let snapshot = f.live.snapshot();
        let result = &snapshot["activities"][0]["result"];
        assert_eq!(result.get("scene_parts"), None);
        assert_eq!(result.get("capture"), None);
        assert_eq!(
            result["resolved_render"],
            json!({"parts":["plate"],"views":["iso"]})
        );
        // No page waits to draw it, so its whole request is not kept either.
        assert!(f.live.state().activities[0].draw_request.is_none());
        assert!(f.live.render_request("0.request.json").is_err());
        assert_eq!(public_result(&json!({"ok": true})), json!({"ok": true}));
    }

    #[test]
    fn renders_styled_by_the_script_take_the_page_capture() {
        let f = Fixture::new();
        f.live
            .browser(json!({"action":"ready"}))
            .expect("visible page");
        let entry = f.live.before("render", &json!({}), None).expect("render");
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
            0,
            Capture {
                drawn: Some(Drawn {
                    images: vec!["page_straight.png".into(), "page_angled.png".into()],
                    headless: false,
                    gpu: None,
                    capture: None,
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
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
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
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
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
        while !f.live.state().awaited.contains(&0) {
            assert!(Instant::now() < deadline, "the render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        f.live
            .browser(json!({"action":"capture","activity":0,"error":"no WebGL"}))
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
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
            .expect("record the render");
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = Outcome::ok(json!({"images":[{"file":"cinema.png"}]}));
            live.after(entry, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        let deadline = Instant::now() + CAPTURE_WAIT;
        while !f.live.state().awaited.contains(&0) {
            assert!(Instant::now() < deadline, "the render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        f.live
            .browser(json!({"action":"capture","activity":0,"page":"headless",
                "error":"3D view unavailable in this browser."}))
            .expect("the headless page's error");
        assert!(
            f.live.state().awaited.contains(&0),
            "the render stopped waiting for the stage"
        );
        let png = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nimage")
        );
        f.live
            .browser(json!({"action":"capture","activity":0,"page":"stage",
                "images":[png]}))
            .expect("the stage's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.images,
            vec![f.folder.join(".golf/live/live-captures/0-0.png")]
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
        // The worker names the images and draws none.
        let render = || Outcome::ok(json!({"images":[{"file":"cinema.png"}]}));
        let png = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nimage")
        );
        let first = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
            .expect("record the first render");
        // The first render's wait ends at once; its capture comes later, and is for no one.
        let mut outcome = render();
        f.live.after(first, &mut outcome, &AtomicBool::new(true));
        assert!(outcome.images.is_empty());
        f.live
            .browser(json!({"action":"capture","activity":0,"images":[png]}))
            .expect("a late capture");
        assert!(f.live.state().captures.is_empty());
        assert!(!f.folder.join(".golf/live/live-captures/0-0.png").exists());
        // A late capture is not read, so a malformed one is no error.
        f.live
            .browser(json!({"action":"capture","activity":0,"images":["bad"]}))
            .expect("a malformed late capture");
        let second = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
            .expect("record the second render");
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = render();
            live.after(second, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        let deadline = Instant::now() + CAPTURE_WAIT;
        while !f.live.state().awaited.contains(&1) {
            assert!(Instant::now() < deadline, "the second render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        assert!(
            f.live
                .browser(json!({"action":"capture","activity":1,
                    "images":[png, png]}))
                .is_err(),
            "the waiting render takes one image"
        );
        f.live
            .browser(json!({"action":"capture","activity":1,"images":[png]}))
            .expect("the second render's capture");
        // A second viewer's capture of the same render changes nothing.
        let other = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nother")
        );
        f.live
            .browser(json!({"action":"capture","activity":1,"images":[other]}))
            .expect("another capture of the second render");
        let outcome = waiting.join().expect("the second render's wait ends");
        assert_eq!(
            fs::read(f.folder.join(".golf/live/live-captures/1-0.png")).expect("the capture"),
            b"\x89PNG\r\n\x1a\nimage"
        );
        assert_eq!(outcome.value["renderer"]["source"], "live page");
        assert_eq!(
            outcome.images,
            vec![f.folder.join(".golf/live/live-captures/1-0.png")]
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
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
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
        while !f.live.state().awaited.contains(&0) {
            assert!(Instant::now() < deadline, "the render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        // The page learns which render waits from the render's record.
        assert_eq!(f.live.snapshot()["activities"][0]["awaits_capture"], true);
        assert_eq!(
            f.live.render_model("0.golf-transfer").expect("the model"),
            fixture::expected_transfer(&group)
        );
        assert_eq!(
            f.live
                .render_model("1.golf-transfer")
                .expect_err("no such render")
                .kind(),
            io::ErrorKind::NotFound
        );
        let png = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nother")
        );
        f.live
            .browser(json!({"action":"capture","activity":0,"images":[png]}))
            .expect("the page's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"live page"})
        );
        assert_eq!(
            outcome.images,
            vec![f.folder.join(".golf/live/live-captures/0-0.png")]
        );
        assert_eq!(
            f.live.snapshot()["activities"][0].get("awaits_capture"),
            None
        );
        // Once the render has its images, the page cannot read the model through it.
        assert_eq!(
            f.live
                .render_model("0.golf-transfer")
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
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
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
            .browser(json!({"action":"ready","page":"other","hidden":false}))
            .expect("the other tab, in front");
        // The stage says it is hidden again, after the other tab.
        f.live
            .browser(json!({"action":"ready","page":"stage","hidden":true}))
            .expect("the stage again");
        assert!(f.live.state().connected());
        assert!(!f.live.state().hidden());
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
            .expect("record the render");
        let live = f.live.clone();
        let waiting = std::thread::spawn(move || {
            let mut outcome = Outcome::ok(json!({"images":[{"file":"cinema.png"}]}));
            live.after(entry, &mut outcome, &AtomicBool::new(false));
            outcome
        });
        let deadline = Instant::now() + CAPTURE_WAIT;
        while !f.live.state().awaited.contains(&0) {
            assert!(Instant::now() < deadline, "the render did not wait");
            std::thread::sleep(WAIT_POLL);
        }
        let png = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nimage")
        );
        f.live
            .browser(json!({"action":"capture","activity":0,"images":[png]}))
            .expect("the other tab's capture");
        let outcome = waiting.join().expect("the render's wait ends");
        assert_eq!(
            outcome.value["renderer"],
            json!({"name":"cinema-js","source":"live page"})
        );
        // A headless browser's page draws, and the reply says it was headless.
        f.live
            .browser(json!({"action":"ready","page":"bot","hidden":false,"headless":true}))
            .expect("a headless page");
        f.live
            .browser(json!({"action":"ready","page":"other","hidden":true}))
            .expect("the other tab, hidden");
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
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
            .browser(json!({"action":"capture","activity":key,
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
        // Once the other tab is hidden too, no page draws.
        f.live
            .browser(json!({"action":"ready","page":"other","hidden":true}))
            .expect("the other tab, hidden");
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
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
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

    /// Waits until the render `activity` is given to headless pages.
    fn given_to_headless_pages(f: &Fixture, activity: usize) {
        let deadline = Instant::now() + CAPTURE_WAIT + ACK_WAIT;
        while f.live.snapshot()["activities"][activity]["headless_capture"] != true {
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
            .browser(json!({"action":"drawing","page":"stage","activity":0}))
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
            .browser(json!({"action":"capture","activity":0,"page":"golf-own",
                "images":[png()],"headless":true,"gpu":"swiftshader"}))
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
            vec![f.folder.join(".golf/live/live-captures/0-0.png")]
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
            .browser(json!({"action":"capture","activity":0,"page":"golf-own",
                "images":[png()],"headless":true}))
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
            f.live.snapshot()["activities"][0].get("headless_capture"),
            None,
            "the headless page waits while the user's page may draw"
        );
        // The stage says at once that it draws, then draws for longer than golf waits for that.
        f.live
            .browser(json!({"action":"drawing","page":"stage","activity":0}))
            .expect("the stage starts drawing");
        std::thread::sleep(ACK_WAIT + WAIT_POLL * 10);
        f.live
            .browser(json!({"action":"ready","page":"stage"}))
            .expect("the stage is still open");
        assert_eq!(
            f.live.snapshot()["activities"][0].get("headless_capture"),
            None,
            "the headless page waits while the user's page draws"
        );
        f.live
            .browser(json!({"action":"capture","activity":0,"page":"stage",
                "images":[png()]}))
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
        let entry = f
            .live
            .before("render", &json!({"views":["iso"]}), None)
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
    fn automatic_presentations_of_saved_selections_draw_records_and_name_the_parts() {
        let inspected = json!({"entities": {
            "faces": [{"id": "Face#3@h", "debug_record": "Face(3v1)"},
                {"id": null, "debug_record": "Face(9v1)"}],
            "edges": [{"id": "Edge#1@h", "debug_record": "Edge(1v1)", "faces": ["Face#4@h"],
                "debug_face_records": ["Face(4v1)"]}],
        }});
        let p = automatic(
            "inspect",
            &json!({"part": "spacer"}),
            &crate::activity_reply("inspect", &inspected),
        );
        assert_eq!(p.faces, ["Face(3v1)", "Face(9v1)", "Face(4v1)"]);
        let between = json!({"between": [{"selections": [{}]}, {"part": "base"}]});
        let p = automatic(
            "contacts",
            &between,
            &crate::activity_reply("contacts", &json!({"parts": ["spacer_2", "base"]})),
        );
        assert_eq!(p.parts, ["spacer_2", "base"]);
    }

    #[test]
    fn automatic_render_sections_keep_union_and_ghost_without_changing_png_requests() {
        for ghost in [false, true] {
            let render = json!({"parts":["plate"], "section":[[1., 0., 0., 2.], [0., 1., 0., 3.], [0., 0., 1., 4.]],
                "section_ghost":ghost, "views":["top"]});
            let result = json!({"artifact":"plate", "resolved_render":render});
            let p = automatic("render", &json!({}), &result);
            let value = serde_json::to_value(p).expect("stage presentation writes");
            assert_eq!(
                value["sections"],
                json!([
                    {"name":"render-1", "plane":[1., 0., 0., 2.], "ghost":ghost, "union":true},
                    {"name":"render-2", "plane":[0., 1., 0., 3.], "ghost":ghost, "union":true},
                    {"name":"render-3", "plane":[0., 0., 1., 4.], "ghost":ghost, "union":true}
                ])
            );
            assert!(value.get("section").is_none());
            assert!(value.get("section_ghost").is_none());
            assert_eq!(result["resolved_render"], render);
        }
        assert_eq!(
            serde_json::to_value(Presentation::default()).expect("the presentation writes")["sections"],
            Value::Null
        );
        for removed in [
            json!({"annotation":"a"}),
            json!({"measurement":{"surfaces":[]}}),
            json!({"dimensions":[]}),
            json!({"section":[[0, 0, 1, 0]]}),
        ] {
            serde_json::from_value::<Presentation>(removed)
                .expect_err("agent presentations are gone");
        }
    }

    #[test]
    fn part_diffs_and_done_reach_late_pages_refuse_late_records_and_clear_on_newer_build() {
        let dir = tempfile::tempdir().expect("project");
        let project = Project::new(dir.path());
        let live = Live::new(project.clone());
        live.load_log().expect("the log loads");
        let first = live
            .before("build", &json!({}), None)
            .expect("begin")
            .expect("recorded");
        let fp = "f".repeat(64);
        let sha_a = "a".repeat(64);
        let sha_b = "b".repeat(64);
        live.part_diff(
            first,
            "stand",
            json!({"fingerprint": fp, "change": "new", "new": sha_a, "uses": [[0, 0]], "name": "stand.top"}),
        )
        .expect("recorded");
        live.part_diff(
            first,
            "plate",
            json!({"fingerprint": fp, "change": "new", "new": sha_b, "uses": [[0, 0]], "name": "plate"}),
        )
        .expect("recorded");
        // A change its record cannot hold arrives as a failure keeping target, fingerprint and uses.
        let too_big = json!({
            "fingerprint": fp,
            "change": "changed",
            "old": sha_a,
            "new": sha_b,
            "uses": [[1, 0]],
            "name": "stand.leg",
            "hidden": {"removed[0]": vec!["Face(1v1)"; MAX_HIDDEN_FACES + 1]},
        });
        live.part_diff(first, "stand", too_big).expect("recorded");
        live.part_diff_done(first, "stand", &fp, false)
            .expect("done stand");
        live.part_diff_done(first, "plate", &fp, false)
            .expect("done plate");
        let mut outcome = Outcome {
            value: json!({"artifact": "stand", "fingerprint": fp}),
            images: vec![],
            error: false,
        };
        live.after(Some(first), &mut outcome, &AtomicBool::new(false));
        let diffs_summary = |snapshot: &Value| {
            snapshot["part_diffs"]
                .as_array()
                .expect("part diffs")
                .iter()
                .map(|c| {
                    let text = |key: &str| c[key].as_str().unwrap_or_default().to_owned();
                    (text("target"), text("name"), text("change"))
                })
                .collect::<Vec<_>>()
        };
        let want = [
            ("stand".into(), "stand.top".into(), "new".into()),
            ("plate".into(), "plate".into(), "new".into()),
            ("stand".into(), "stand.leg".into(), "failed".into()),
        ];
        let snapshot = live.page_snapshot();
        assert_eq!(diffs_summary(&snapshot), want);
        assert_eq!(snapshot["part_diffs"][2]["activity"], first);
        assert_eq!(snapshot["part_diffs"][2]["fingerprint"], fp);
        assert_eq!(snapshot["part_diffs"][2]["uses"], json!([[1, 0]]));
        assert!(
            snapshot["part_diffs"][2]["reason"]
                .as_str()
                .is_some_and(|why| why.starts_with("the change does not fit its record")),
            "{snapshot}"
        );
        assert_eq!(
            snapshot["part_diffs_done"].as_array().expect("done").len(),
            2
        );

        // Reload and static_snapshot restore both part_diffs and part_diffs_done (even for a target
        // with no change records, like an unchanged target with only a done event).
        let third = live
            .before("build", &json!({}), None)
            .expect("begin")
            .expect("recorded");
        live.part_diff_done(third, "unchanged_target", &fp, false)
            .expect("done unchanged");
        let again = Live::new(project.clone());
        again.load_log().expect("the log loads");
        assert_eq!(diffs_summary(&again.page_snapshot()), want);
        let static_snap = static_snapshot(&project).expect("snapshot");
        assert_eq!(diffs_summary(&static_snap), want);
        assert!(
            static_snap["part_diffs_done"]
                .as_array()
                .expect("done")
                .iter()
                .any(|d| d["target"] == "unchanged_target" && d["cut"] == false)
        );

        // A newer build of stand clears stand's diffs and done state; a late record from `first`
        // is refused, and a `cut: true` done event from `first` is not kept as done state.
        let second = live
            .before("build", &json!({}), None)
            .expect("begin")
            .expect("recorded");
        live.publish_targets(
            second,
            &[TargetChange {
                target: "stand".into(),
                state: TargetState::Building,
            }],
        );
        let err = live
            .part_diff(
                first,
                "stand",
                json!({"fingerprint": fp, "change": "new", "new": sha_b, "uses": [[0, 0]]}),
            )
            .expect_err("late record refused");
        assert!(err.to_string().contains("newer run"), "{err}");
        live.part_diff_done(first, "stand", &fp, true)
            .expect("cut done logged");
        let snap_after = live.page_snapshot();
        let left = [("plate".into(), "plate".into(), "new".into())];
        assert_eq!(diffs_summary(&snap_after), left);
        assert!(
            !snap_after["part_diffs_done"]
                .as_array()
                .expect("done")
                .iter()
                .any(|d| d["target"] == "stand"),
            "stand is still not compared yet after older cut done"
        );
        let replayed = Live::new(project);
        replayed.load_log().expect("the log loads");
        assert_eq!(diffs_summary(&replayed.page_snapshot()), left);
        assert!(
            !replayed.page_snapshot()["part_diffs_done"]
                .as_array()
                .expect("done")
                .iter()
                .any(|d| d["target"] == "stand")
        );
    }
}
